//! A thick build's response (TRANSACTIONS 4; BACKEND_API 3.6): a group per token the main pulls from the wallet below
//! its need, base first, then the main.

use alloy_primitives::{Address, U256};
use olobook_core::protocol::calls::{Call, Target, decode_call};
use olobook_core::protocol::ids::{MarketId, Pos, VersionNo};
use olobook_core::protocol::intent::{Action, ApprovalMode, Funding, Intent, OrderRef};
use olobook_core::protocol::verify::{TxKind, UnsignedTx};

use super::{Pulled, with_approvals};

const BASE: Address = Address::repeat_byte(0x01);
const QUOTE: Address = Address::repeat_byte(0x02);
const BOOK: Address = Address::repeat_byte(0xb0);

fn intent(approval: ApprovalMode) -> Intent {
    Intent {
        chain_id: 31_337,
        from: Address::repeat_byte(0xaa),
        market: MarketId(1),
        action: Action::Cancel {
            order: OrderRef::Pool {
                version: VersionNo(1),
                pos: Pos(0),
            },
        },
        funding: Funding::Wallet,
        via: None,
        release: None,
        approval,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    }
}

fn main_tx() -> UnsignedTx {
    UnsignedTx {
        kind: TxKind::Main,
        chain_id: 31_337,
        from: Address::repeat_byte(0xaa),
        to: BOOK,
        value: U256::ZERO,
        data: vec![0x01],
    }
}

fn pulled(token: Address, need: u64, allowance: u64, base: bool, reset: bool) -> Pulled {
    Pulled {
        token,
        spender: BOOK,
        need: U256::from(need),
        allowance: U256::from(allowance),
        base,
        reset,
    }
}

/// Each transaction as (kind, token, spender, amount), the main's as (Main, its target, nobody, 0).
fn read(txs: &[UnsignedTx]) -> Vec<(TxKind, Address, Address, U256)> {
    txs.iter()
        .map(|tx| match decode_call(Target::Token, &tx.data) {
            Ok(Call::Approve { spender, amount }) if tx.kind != TxKind::Main => {
                (tx.kind, tx.to, spender, amount)
            }
            _ => (tx.kind, tx.to, Address::ZERO, U256::ZERO),
        })
        .collect()
}

/// Spec: TRANSACTIONS 4 ("Below the need": approve(spender, need) first, sent to the token's own address, exactly the
/// need; "Reset first": approve(spender, 0) before it for a token of the approve_reset list; a token at or above its
/// need gets none) and BACKEND_API 3.6 (a group per token, the base token's first, the main last)
#[test]
fn each_short_token_gets_its_group_base_first() {
    let exact = intent(ApprovalMode::Exact);
    let both = [
        pulled(QUOTE, 2_344_670, 0, false, false),
        pulled(BASE, 1_000_000, 5, true, false),
    ];
    let (b, q) = (U256::from(1_000_000u64), U256::from(2_344_670u64));
    assert_eq!(
        read(&with_approvals(&exact, &both, main_tx()).unwrap()),
        vec![
            (TxKind::Approve, BASE, BOOK, b),
            (TxKind::Approve, QUOTE, BOOK, q),
            (TxKind::Main, BOOK, Address::ZERO, U256::ZERO),
        ]
    );
    let base_covered = [
        pulled(QUOTE, 2_344_670, 0, false, true),
        pulled(BASE, 1_000_000, 1_000_000, true, true),
    ];
    assert_eq!(
        read(&with_approvals(&exact, &base_covered, main_tx()).unwrap()),
        vec![
            (TxKind::ApproveReset, QUOTE, BOOK, U256::ZERO),
            (TxKind::Approve, QUOTE, BOOK, q),
            (TxKind::Main, BOOK, Address::ZERO, U256::ZERO),
        ]
    );
    let both_reset = [
        pulled(BASE, 1_000_000, 0, true, true),
        pulled(QUOTE, 2_344_670, 2_344_669, false, true),
    ];
    assert_eq!(
        read(&with_approvals(&intent(ApprovalMode::Unlimited), &both_reset, main_tx()).unwrap()),
        vec![
            (TxKind::ApproveReset, BASE, BOOK, U256::ZERO),
            (TxKind::Approve, BASE, BOOK, U256::MAX),
            (TxKind::ApproveReset, QUOTE, BOOK, U256::ZERO),
            (TxKind::Approve, QUOTE, BOOK, U256::MAX),
            (TxKind::Main, BOOK, Address::ZERO, U256::ZERO),
        ]
    );
    assert_eq!(
        read(&with_approvals(&exact, &[], main_tx()).unwrap()),
        vec![(TxKind::Main, BOOK, Address::ZERO, U256::ZERO)]
    );
}

/// Spec: BACKEND_API 3.6 (the base token's group first: which token is a market's base is its listing's, OLO_INDEXING
/// 1.1's C: base id at bits 0-31, quote id at 32-63; a deposit or a withdrawal names a token, no market);
/// testdata/README.md (devnet-full)
#[test]
fn a_markets_base_token_is_its_listings() {
    let meta = olobook_conformance::meta("devnet-full").unwrap();
    let mut state = olobook_conformance::initial_state(&meta);
    for block in olobook_conformance::blocks("devnet-full", "blocks.jsonl").unwrap() {
        let input = olobook_core::state::BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        state.apply_block(&input).unwrap();
    }
    let (id, market) = state.book().markets().next().unwrap();
    let c = olobook_core::protocol::config_word::ConfigWord::decode(market.key);
    let address = |t| state.book().token(t).unwrap().address;
    assert_eq!(
        super::token_of(&state, *id, c.base_id),
        Some((address(c.base_id), true))
    );
    assert_eq!(
        super::token_of(&state, *id, c.quote_id),
        Some((address(c.quote_id), false))
    );
    // A deposit's or a withdrawal's intent names no market: its token is still found, as no market's base.
    let no_market = olobook_core::protocol::ids::MarketId(u32::MAX);
    assert_eq!(
        super::token_of(&state, no_market, c.base_id),
        Some((address(c.base_id), false))
    );
}
