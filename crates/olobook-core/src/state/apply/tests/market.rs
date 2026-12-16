//! Market events (EVENTS.md 4.1 to 4.5, 7.6): listings and their tokens, proprietary listings, new versions, warmed
//! positions. Every expected value is worked out from those sections and OLO_INDEXING 1.1, 1.3, 1.7, by hand.

use alloy_primitives::{Address, U256};

use super::logs::*;
use crate::protocol::error::ConfigFault;
use crate::protocol::ids::{MarketId, Ordinal, Pos, TokenId, VersionNo};
use crate::protocol::position_word::USED;
use crate::state::error::{ApplyError, Check};
use crate::state::types::{VersionCause, WarmRange};

/// The test market's C at `version`: tokens 1 and 2, spacing 1, minQuote 1e6, share 5,000 bps, fee 300 ppm.
pub(super) fn config(market: u32, version: u16) -> Config {
    Config {
        base_id: 1,
        quote_id: 2,
        spacing: 1,
        min_quote: 1_000_000,
        proprietary: false,
        maker_bps: 5_000,
        fee_ppm: 300,
        version,
        market_id: market,
    }
}

/// The settings the test market lists under, then its listing, in one transaction (block 100).
pub(super) fn listed() -> Chain {
    let mut chain = Chain::new();
    chain.ok(&[vec![
        global_fee_floor_set(50),
        global_maker_share_set(5_000),
        listing_fee_set(10_000_000_000_000_000),
        market_listed(1, base_token(), quote_token(), config(1, 1).word()),
    ]]);
    chain
}

/// The check an inconsistent log failed.
pub(super) fn check(error: ApplyError) -> Check {
    if let ApplyError::Inconsistent { check, .. } = &error {
        **check
    } else {
        panic!("not an inconsistent log: {error}")
    }
}

/// Spec: EVENTS 4.1 (tokens registered base then quote, the market, version 1, nativeFees += listingFee); OI 1.1, 1.3
#[test]
fn a_listing_registers_its_tokens_market_and_version() {
    let chain = listed();
    let book = chain.state.book();
    let token = |id| book.token(TokenId(id)).unwrap();
    assert_eq!(
        (token(1).address, token(1).registered_block),
        (base_token(), 100)
    );
    assert_eq!(
        (token(2).address, token(2).registered_block),
        (quote_token(), 100)
    );
    assert_eq!(chain.state.token_id(quote_token()), Some(TokenId(2)));
    let market = book.market(MarketId(1)).unwrap();
    // K: C with the tag (bits 174-223) cleared (OI 1.1).
    let key = Config {
        maker_bps: 0,
        fee_ppm: 0,
        version: 0,
        ..config(1, 1)
    };
    assert_eq!(market.key, key.word());
    assert_eq!((market.base_id, market.quote_id), (TokenId(1), TokenId(2)));
    assert_eq!(
        (market.spacing, market.min_quote),
        (1, U256::from(1_000_000u32))
    );
    assert_eq!(market.current_version, VersionNo(1));
    assert_eq!(
        market.listing_fee_paid,
        U256::from(10_000_000_000_000_000u64)
    );
    let listed_at = Ordinal {
        block: 100,
        log_index: 3,
        sub_index: 0,
    };
    assert_eq!((market.listed, market.listed_time), (listed_at, T0 + 12));
    let version = book.version((MarketId(1), VersionNo(1))).unwrap();
    assert_eq!((version.fee_ppm, version.maker_bps), (300, 5_000));
    assert_eq!(
        (version.cause, version.made),
        (VersionCause::Listing, listed_at)
    );
    let settings = book.settings().unwrap();
    assert_eq!(settings.native_fees, U256::from(10_000_000_000_000_000u64));
    assert_eq!(settings.owner, deployer());
    // configOf: the registry holds the current C (OI 2).
    assert_eq!(book.config_word(MarketId(1)), Some(config(1, 1).word()));
}

/// Spec: EVENTS 4.1; OI 1.3 (a known token keeps its id; a new one takes the next)
#[test]
fn a_second_listing_reuses_known_tokens() {
    let mut chain = listed();
    let third = Address::repeat_byte(0xc3);
    let c = Config {
        base_id: 3,
        quote_id: 2,
        ..config(2, 1)
    };
    chain.ok(&[vec![market_listed(2, third, quote_token(), c.word())]]);
    assert_eq!(chain.state.token_id(third), Some(TokenId(3)));
    let settings = chain.state.book().settings().unwrap();
    assert_eq!(settings.native_fees, U256::from(20_000_000_000_000_000u64));
}

/// A listing refused under the global floor 50 and share 5,000: the check it failed.
fn refuse_listing(listing: Ev) -> Check {
    let mut chain = Chain::new();
    chain.ok(&[vec![
        global_fee_floor_set(50),
        global_maker_share_set(5_000),
    ]]);
    check(chain.refused(&[vec![listing]]))
}

/// Spec: EVENTS 4.1 (checks: the next id, C's structure, version 1 and its id)
#[test]
fn listing_identity_checks() {
    let listing = |c: Config| market_listed(1, base_token(), quote_token(), c.word());
    assert_eq!(
        refuse_listing(market_listed(
            2,
            base_token(),
            quote_token(),
            config(2, 1).word()
        )),
        Check::MarketIdNotNext {
            market_id: MarketId(2),
            expected: MarketId(1)
        }
    );
    assert_eq!(
        refuse_listing(listing(Config {
            spacing: 3,
            ..config(1, 1)
        })),
        Check::ConfigStructure {
            fault: ConfigFault::Spacing { spacing: 3 }
        }
    );
    assert_eq!(
        refuse_listing(listing(config(1, 2))),
        Check::ConfigIdentity {
            market_id: MarketId(1),
            version: VersionNo(2)
        }
    );
}

/// Spec: EVENTS 4.1 (checks: the registry's ids, the fee at least the floor, the share the pair's); OI 1.3, 1.7
#[test]
fn listing_term_checks() {
    let listing = |c: Config| market_listed(1, base_token(), quote_token(), c.word());
    let c = config(1, 1);
    assert_eq!(
        refuse_listing(listing(Config {
            base_id: 2,
            quote_id: 1,
            ..c
        })),
        Check::TokenIds {
            base_id: TokenId(2),
            quote_id: TokenId(1),
            expected_base: TokenId(1),
            expected_quote: TokenId(2)
        }
    );
    assert_eq!(
        refuse_listing(listing(Config { fee_ppm: 40, ..c })),
        Check::BelowFeeFloor {
            fee_ppm: 40,
            floor_ppm: 50
        }
    );
    assert_eq!(
        refuse_listing(listing(Config {
            maker_bps: 4_000,
            ..c
        })),
        Check::ShareNotPairs {
            maker_bps: 4_000,
            share_bps: 5_000
        }
    );
}

/// Spec: EVENTS 4.1 (the pair's own floor and share, when set, instead of the global ones); OI 1.7
#[test]
fn a_pairs_own_floor_and_share_rule_its_listings() {
    let mut chain = Chain::new();
    chain.ok(&[vec![
        global_fee_floor_set(50),
        global_maker_share_set(5_000),
        pair_fee_floor_set(base_token(), quote_token(), 400),
        pair_maker_share_set(base_token(), quote_token(), 0),
    ]]);
    let listing = |c: Config| vec![market_listed(1, base_token(), quote_token(), c.word())];
    assert_eq!(
        check(chain.refused(&[listing(config(1, 1))])),
        Check::BelowFeeFloor {
            fee_ppm: 300,
            floor_ppm: 400
        }
    );
    let at_floor = Config {
        fee_ppm: 400,
        ..config(1, 1)
    };
    assert_eq!(
        check(chain.refused(&[listing(at_floor)])),
        Check::ShareNotPairs {
            maker_bps: 5_000,
            share_bps: 0
        }
    );
    chain.ok(&[listing(Config {
        maker_bps: 0,
        ..at_floor
    })]);
}

/// Spec: EVENTS 4.2, 7.6 (a proprietary listing and its lister in one transaction; each check)
#[test]
fn proprietary_listings() {
    let lister = Address::repeat_byte(0x7a);
    let policy = Address::repeat_byte(0x7b);
    let own = Config {
        proprietary: true,
        ..config(1, 1)
    };
    let mut chain = Chain::new();
    chain.ok(&[vec![global_maker_share_set(5_000)]]);
    let listing = market_listed(1, base_token(), quote_token(), own.word());
    // 7.6: the transaction ends without the announcement.
    assert_eq!(
        check(chain.refused(&[vec![listing.clone()]])),
        Check::ProprietaryUnannounced {
            market_id: MarketId(1)
        }
    );
    // 4.2: the announcement in another transaction.
    assert_eq!(
        check(chain.refused(&[
            vec![listing.clone()],
            vec![proprietary_market_listed(1, lister, policy)]
        ])),
        Check::ProprietaryUnannounced {
            market_id: MarketId(1)
        }
    );
    chain.ok(&[vec![listing, proprietary_market_listed(1, lister, policy)]]);
    let market = chain.state.book().market(MarketId(1)).unwrap();
    assert!(market.proprietary);
    assert_eq!(
        (market.proprietary_lister, market.proprietary_policy),
        (Some(lister), Some(policy))
    );
    assert_eq!(
        check(chain.refused(&[vec![proprietary_market_listed(1, lister, policy)]])),
        Check::NotListedInTransaction {
            market_id: MarketId(1)
        }
    );
    let open = market_listed(2, base_token(), quote_token(), config(2, 1).word());
    assert_eq!(
        check(chain.refused(&[vec![open, proprietary_market_listed(2, lister, policy)]])),
        Check::NotProprietary {
            market_id: MarketId(2)
        }
    );
    let second = market_listed(
        2,
        base_token(),
        quote_token(),
        Config {
            market_id: 2,
            ..own
        }
        .word(),
    );
    let announce = proprietary_market_listed(2, lister, policy);
    assert_eq!(
        check(chain.refused(&[vec![second, announce.clone(), announce]])),
        Check::ListerAlreadySet {
            market_id: MarketId(2)
        }
    );
}

/// The fee change to 500 ppm that makes version 2.
fn fee_change() -> Config {
    Config {
        fee_ppm: 500,
        ..config(1, 2)
    }
}

/// Spec: EVENTS 4.4 (a fee change makes version 2 with cause fee, a share change version 3 with cause share; the
/// registry holds the current C); OI 1.1, 2
#[test]
fn new_versions() {
    let mut chain = listed();
    chain.ok(&[vec![market_config_set(1, 2, fee_change().word())]]);
    let book = chain.state.book();
    assert_eq!(
        book.market(MarketId(1)).unwrap().current_version,
        VersionNo(2)
    );
    let v2 = book.version((MarketId(1), VersionNo(2))).unwrap();
    assert_eq!(
        (v2.fee_ppm, v2.maker_bps, v2.cause),
        (500, 5_000, VersionCause::Fee)
    );
    assert_eq!(book.config_word(MarketId(1)), Some(fee_change().word()));
    let share = Config {
        maker_bps: 6_000,
        version: 3,
        ..fee_change()
    };
    chain.ok(&[vec![market_config_set(1, 3, share.word())]]);
    let v3 = chain
        .state
        .book()
        .version((MarketId(1), VersionNo(3)))
        .unwrap();
    assert_eq!(
        (v3.fee_ppm, v3.maker_bps, v3.cause),
        (500, 6_000, VersionCause::Share)
    );
}

/// Spec: EVENTS 4.4 (checks: the next version, C's version field, C's K, exactly one of the fee and the share changed)
#[test]
fn version_checks() {
    let mut chain = listed();
    chain.ok(&[vec![market_config_set(1, 2, fee_change().word())]]);
    let share = Config {
        maker_bps: 6_000,
        version: 3,
        ..fee_change()
    };
    let mut refuse = |c: Config, version: u16| {
        check(chain.refused(&[vec![market_config_set(1, version, c.word())]]))
    };
    assert_eq!(
        refuse(
            Config {
                version: 4,
                ..share
            },
            4
        ),
        Check::VersionNotNext {
            version: VersionNo(4),
            expected: VersionNo(3)
        }
    );
    assert_eq!(
        refuse(
            Config {
                version: 2,
                ..share
            },
            3
        ),
        Check::ConfigIdentity {
            market_id: MarketId(1),
            version: VersionNo(2)
        }
    );
    assert_eq!(
        refuse(
            Config {
                spacing: 10,
                ..share
            },
            3
        ),
        Check::ConfigKey {
            market_id: MarketId(1)
        }
    );
    assert_eq!(
        refuse(
            Config {
                fee_ppm: 600,
                ..share
            },
            3
        ),
        Check::NotOneChange {
            version: VersionNo(3)
        }
    );
    assert_eq!(
        refuse(
            Config {
                maker_bps: 5_000,
                ..share
            },
            3
        ),
        Check::NotOneChange {
            version: VersionNo(3)
        }
    );
}

/// Spec: EVENTS 4.5 (n' = min(n, 2^32); a range past 2^32 − 1 stored as two, the one from 0 first); OI 2 (a warmed
/// position's word is exactly USED)
#[test]
fn warmed_positions() {
    let mut chain = listed();
    let key = market_key(1, 1);
    let top = u32::MAX - 1;
    chain.ok(&[vec![
        pool_warmed(key, 7, 3),
        pool_warmed(key, top, 5),
        pool_warmed(key, 5, (1 << 32) + 9),
    ]]);
    let made = |log_index| Ordinal {
        block: 101,
        log_index,
        sub_index: 0,
    };
    let range = |from, n, log_index| WarmRange {
        from,
        n,
        made: made(log_index),
    };
    assert_eq!(
        chain.state.book().warm_ranges((MarketId(1), VersionNo(1))),
        &[
            range(7, 3, 0),
            range(0, 3, 1),
            range(top, 2, 1),
            range(0, 5, 2),
            range(5, (1 << 32) - 5, 2),
        ]
    );
    let word = |pos| {
        chain
            .state
            .position_word((MarketId(1), VersionNo(1), Pos(pos)))
            .unwrap()
    };
    assert_eq!((word(7), word(9), word(u32::MAX)), (USED, USED, USED));
    let mut fresh = listed();
    fresh.ok(&[vec![pool_warmed(key, 7, 3)]]);
    assert_eq!(
        fresh
            .state
            .position_word((MarketId(1), VersionNo(1), Pos(10)))
            .unwrap(),
        U256::ZERO
    );
    assert_eq!(
        check(fresh.refused(&[vec![pool_warmed(market_key(1, 2), 0, 1)]])),
        Check::UnknownVersion {
            market_id: MarketId(1),
            version: VersionNo(2)
        }
    );
}
