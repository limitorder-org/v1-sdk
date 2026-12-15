//! Settings, fee collection and touched accounts (EVENTS.md 4.14 to 4.16, 1.6; STATE.md 8.1: a pot of 0 and a pair
//! default with nothing set do not exist; a proposal of 0 is no pending owner).

use alloy_primitives::{Address, U256};

use super::logs::*;
use super::market::listed;
use super::pool::{P1, buy};
use crate::protocol::ids::TokenId;
use crate::state::types::PairDefaults;

/// Spec: EVENTS 4.16 (FeeRecipientSet, OwnerProposed of 0 stored as none, OwnerSet clears the proposal); STATE 8.1
#[test]
fn owner_and_recipient() {
    let mut chain = Chain::new();
    let next = Address::repeat_byte(0x0e);
    chain.ok(&[vec![fee_recipient_set(alice()), owner_proposed(next)]]);
    let settings = chain.state.book().settings().unwrap().clone();
    assert_eq!(
        (
            settings.owner,
            settings.pending_owner,
            settings.fee_recipient
        ),
        (deployer(), Some(next), alice())
    );
    chain.ok(&[vec![owner_proposed(Address::ZERO)]]);
    assert_eq!(chain.state.book().settings().unwrap().pending_owner, None);
    chain.ok(&[vec![owner_proposed(next), owner_set(next)]]);
    let settings = chain.state.book().settings().unwrap();
    assert_eq!((settings.owner, settings.pending_owner), (next, None));
}

/// Spec: EVENTS 4.16 (a pair's floor and share each set or lifted, the other kept; the entry removed when neither is
/// set); STATE 8.1
#[test]
fn pair_defaults_set_and_lifted() {
    let mut chain = Chain::new();
    let pair = (base_token(), quote_token());
    chain.ok(&[vec![
        pair_fee_floor_set(pair.0, pair.1, 400),
        pair_maker_share_set(pair.0, pair.1, 0),
    ]]);
    let set = PairDefaults {
        floor_ppm: 400,
        floor_set: true,
        maker_bps: 0,
        share_set: true,
    };
    assert_eq!(chain.state.book().pair_default(pair), Some(&set));
    chain.ok(&[vec![pair_fee_floor_lifted(pair.0, pair.1)]]);
    let share_only = PairDefaults {
        floor_ppm: 0,
        floor_set: false,
        ..set
    };
    assert_eq!(chain.state.book().pair_default(pair), Some(&share_only));
    chain.ok(&[vec![pair_maker_share_lifted(pair.0, pair.1)]]);
    assert_eq!(chain.state.book().pair_default(pair), None);
    assert_eq!(chain.state.book().pair_defaults().count(), 0);
    assert_eq!(chain.state.recompute_hashes(), Ok(chain.state.hashes()));
}

/// Spec: EVENTS 4.15 (a token's pot emptied and removed; token 0 the native fees); STATE 8.1
#[test]
fn pots_and_native_fees_collected() {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    chain.ok(&[vec![buy(1, 500_000)]]);
    chain.ok(&[vec![claimed(
        alice(),
        Word::new(P1, false, 500_000, 1).word(),
        U256::from(500_000u32),
    )]]);
    assert_eq!(chain.state.book().fee_pot(TokenId(2)), U256::from(75u8));
    chain.ok(&[vec![
        fees_collected(quote_token(), deployer(), 75),
        fees_collected(Address::ZERO, deployer(), 10_000_000_000_000_000),
    ]]);
    assert_eq!(chain.state.book().fee_pots().count(), 0);
    assert_eq!(
        chain.state.book().settings().unwrap().native_fees,
        U256::ZERO
    );
}

/// Spec: EVENTS 1.6, 4.14 (a Deposit touches (user, token) when the token is registered; touched_block is the block)
#[test]
fn deposits_touch_registered_tokens() {
    let mut chain = listed();
    let out = chain.ok(&[vec![
        deposit(alice(), quote_token(), 5),
        deposit(alice(), Address::repeat_byte(0x99), 5),
    ]]);
    assert_eq!(
        out.touched.into_iter().collect::<Vec<_>>(),
        vec![(alice(), TokenId(2))]
    );
    let account = chain.state.account((alice(), TokenId(2))).unwrap();
    assert_eq!(
        (account.touched_block, account.balance, account.read_block),
        (101, None, None)
    );
}

/// Spec: EVENTS 4.15, 1.5; OI 3 (collectFees of a token the registry does not know reverts UnknownToken: such a log
/// is inconsistent)
#[test]
fn fees_of_an_unknown_token_are_refused() {
    let mut chain = listed();
    let unknown = Address::repeat_byte(0x99);
    assert_eq!(
        super::market::check(chain.refused(&[vec![fees_collected(unknown, deployer(), 0)]])),
        crate::state::error::Check::UnregisteredToken { token: unknown }
    );
}
