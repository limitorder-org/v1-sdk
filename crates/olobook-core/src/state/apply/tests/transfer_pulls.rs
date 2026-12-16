//! One pull per token (EVENTS.md 7.4), worked by hand: a registered clone's call and the router's pull each token
//! once (VERIFICATION.md 1, A11), so another Transfer into the book of the token from the same sender, of a value above
//! 0, between the call and a Transfer makes that Transfer not the call's; and a router take is never a candidate of the
//! Transfers after it. Two hostile cases keep every true call: a recipient's token hook paying the book inside a router
//! take, and a co-pulled token's hook paying it inside a clone's batch.

use alloy_primitives::{Address, U256};

use super::logs::*;
use super::periphery::{clone, deployed, factory, owner, router, router_buy};
use super::periphery_logs::*;
use super::pool::{P1, P2};
use super::transfer_candidates::{Shape, shapes, unknown};
use crate::protocol::ids::TokenId;
use crate::state::rows::TransferDirection;

/// A second clone of O, C2.
fn second_clone() -> Address {
    Address::repeat_byte(0xc2)
}

/// The router's buyer in the router tests below, and the recipient whose token hook pays the book.
fn recipient() -> Address {
    Address::repeat_byte(0x5e)
}

/// Clone C of O and market 1 (`deployed`), C's bid of 1,000,000 at P = 1 at position 5, and Alice's ask of 2,000,000
/// at P = 1 at position 1.
pub(super) fn bidding() -> Chain {
    let mut chain = deployed();
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 2_000_000, 1).word()),
        placed(clone(), Word::new(P1, true, 1_000_000, 5).word()),
    ]]);
    chain
}

/// C's bid at position 5 grown to 1,001,000 at its tick: its escrow grows by 1,000 quote, which AUTO pulls from O.
pub(super) fn grown_by(maker: Address) -> Ev {
    modified(
        maker,
        Word {
            old_tick: P1,
            ..Word::new(P1, true, 1_001_000, 5)
        }
        .word(),
    )
}

fn row(clone: Address, log_index: u32, token: u32, amount: u64, attributed: bool) -> Shape {
    (
        clone,
        log_index,
        TokenId(token),
        U256::from(amount),
        TransferDirection::Deposit,
        attributed,
    )
}

/// Spec: EVENTS 7.4 (one pull per token, VERIFICATION 1 A11: C's Modified pulls its 1,000 quote once, the first
/// Transfer of quote from O after it; the plain transfer of 400 that O's wallet sends next is no book call's, so it has
/// no candidate and no row); SYNC 5.4 (C's X: + 1,000 quote alone)
#[test]
fn a_plain_transfer_after_the_clones_pull_is_not_its() {
    let mut chain = bidding();
    let out = chain
        .block_from(&[vec![
            by(book(), grown_by(clone())),
            by(quote_token(), transfer(owner(), book(), 1_000)),
            by(quote_token(), transfer(owner(), book(), 400)),
        ]])
        .unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![row(clone(), 1, 2, 1_000, true)]
    );
    assert_eq!(
        out.flows[&(clone(), TokenId(2))].external_in,
        U256::from(1_000u32)
    );
}

/// Spec: EVENTS 7.4 (one pull per token: C's Placed of a bid of 1,000,000 at P = 1 pulls its escrow of 1,000,000 quote
/// once, the last Transfer of quote from O before it; the plain transfer of 400 before that is no book call's)
#[test]
fn a_plain_transfer_before_the_clones_pull_is_not_its() {
    let mut chain = bidding();
    let out = chain
        .block_from(&[vec![
            by(quote_token(), transfer(owner(), book(), 400)),
            by(quote_token(), transfer(owner(), book(), 1_000_000)),
            by(
                book(),
                placed(clone(), Word::new(P1, true, 1_000_000, 6).word()),
            ),
        ]])
        .unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![row(clone(), 1, 2, 1_000_000, true)]
    );
}

/// Spec: EVENTS 7.4 (one pull per token tells apart two clones of one owner: C's Modified pulls the first Transfer of
/// quote from O after it, C2's Placed the last before it, so each Transfer has one candidate and each row is
/// attributed); VERIFICATION 2 (S3)
#[test]
fn two_clones_pulls_of_one_token_are_told_apart() {
    let mut chain = bidding();
    chain
        .block_from(&[vec![
            by(second_clone(), clone_initialized(owner())),
            by(factory(), broker_created(owner(), second_clone())),
        ]])
        .unwrap();
    let out = chain
        .block_from(&[vec![
            by(book(), grown_by(clone())),
            by(quote_token(), transfer(owner(), book(), 1_000)),
            by(quote_token(), transfer(owner(), book(), 1_000_000)),
            by(
                book(),
                placed(second_clone(), Word::new(P1, true, 1_000_000, 6).word()),
            ),
        ]])
        .unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![
            row(clone(), 1, 2, 1_000, true),
            row(second_clone(), 2, 2, 1_000_000, true)
        ]
    );
    assert_eq!(
        (unknown(&chain, clone()), unknown(&chain, second_clone())),
        (0, 0)
    );
}

/// Spec: EVENTS 7.4 (one pull per token counts only the other Transfers into the book of T's token from T's `from`:
/// in C's batch that posts an ask and a bid, the pull of base comes first, a hostile base token's hook sends 7 quote
/// of its own to the book, then the pull of quote; neither the base pull nor the hook's quote is another pull of the
/// quote, so the quote pull keeps C's BatchUpdated and both rows are attributed; the hook's Transfer is no owner's)
#[test]
fn a_co_pulled_tokens_hook_does_not_narrow() {
    let mut chain = bidding();
    let hook = Address::repeat_byte(0x40);
    // Slot 3: an ask of 500,000 at P = 2 (escrow 500,000 base) and a bid of 1,000,000 at P = 1 (escrow 1,000,000
    // quote).
    let word = main_word(&[(0, P2, 0, 500_000, false), (1, P1, 0, 1_000_000, true)]);
    let set = settlement_word(&[(0, 500_000), (1, 1_000_000)]);
    let out = chain
        .block_from(&[vec![
            by(
                book(),
                batch_updated(clone(), batch_packed(0, 0b0011, 3, 1, 1), word, set),
            ),
            by(base_token(), transfer(owner(), book(), 500_000)),
            by(quote_token(), transfer(hook, book(), 7)),
            by(quote_token(), transfer(owner(), book(), 1_000_000)),
        ]])
        .unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![
            row(clone(), 1, 1, 500_000, true),
            row(clone(), 3, 2, 1_000_000, true)
        ]
    );
}

/// Spec: EVENTS 7.4 (one pull per token is not applied to a caller that is neither a registered clone nor the router:
/// O's own Modified stays a candidate of both Transfers; C's Placed is dropped from the first, whose `from` pays the
/// second before C's Placed, so the first has O's call alone and no row, and the second both, a row not attributed)
#[test]
fn the_owners_own_call_is_not_narrowed() {
    let mut chain = bidding();
    chain.ok(&[vec![placed(
        owner(),
        Word::new(P1, true, 1_000_000, 7).word(),
    )]]);
    let owners = modified(
        owner(),
        Word {
            old_tick: P1,
            ..Word::new(P1, true, 1_001_000, 7)
        }
        .word(),
    );
    let out = chain
        .block_from(&[vec![
            by(book(), owners),
            by(quote_token(), transfer(owner(), book(), 1_000)),
            by(quote_token(), transfer(owner(), book(), 1_000_000)),
            by(
                book(),
                placed(clone(), Word::new(P1, true, 1_000_000, 6).word()),
            ),
        ]])
        .unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![row(clone(), 2, 2, 1_000_000, false)]
    );
}

/// A router take's Transfers and Take: the router buys 500,000 base at P = 1 from position 1 for `payer`, and pushes
/// it to `to` (EVENTS.md 7.3); `paid_by` is the input Transfer's `from`.
fn routed(paid_by: Address, to: Address) -> Vec<(Address, Ev)> {
    vec![
        by(quote_token(), transfer(paid_by, book(), 500_150)),
        by(base_token(), transfer(book(), to, 500_000)),
        by(book(), router_buy()),
    ]
}

/// Spec: EVENTS 7.4 (one pull per token on the router's side: the router's pull of 500,150 quote from O is the last
/// Transfer of quote from O before its Take, so C's pull before it is not the router's and has C's Modified alone; the
/// router's pull has the router alone; its push matches the Take exactly), 7.3 (the take's two Transfers end its
/// window after a post-settle log: known, from O and to O)
#[test]
fn the_routers_pull_tells_the_clones_apart() {
    let mut chain = bidding();
    let next = chain.number + 1;
    chain.senders.insert(Chain::tx(next, 0), owner());
    let mut tx = vec![
        by(book(), grown_by(clone())),
        by(quote_token(), transfer(owner(), book(), 1_000)),
    ];
    tx.extend(routed(owner(), owner()));
    let out = chain.block_from(&[tx]).unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![row(clone(), 1, 2, 1_000, true)]
    );
    let take = &out.rows.takes[0];
    assert_eq!(
        (take.flows_known, take.in_from, take.out_to),
        (Some(true), Some(owner()), Some(owner()))
    );
}

/// Spec: EVENTS 7.4 (for the router, another pull also counts a Transfer from the router itself: native ETH in, the
/// router pays the book WETH of its own, so C's pull of the same token before it is not the router's)
#[test]
fn the_routers_native_pull_tells_the_clones_apart() {
    let mut chain = bidding();
    let next = chain.number + 1;
    chain.senders.insert(Chain::tx(next, 0), owner());
    let mut tx = vec![
        by(book(), grown_by(clone())),
        by(quote_token(), transfer(owner(), book(), 1_000)),
    ];
    tx.extend(routed(router(), owner()));
    let out = chain.block_from(&[tx]).unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![row(clone(), 1, 2, 1_000, true)]
    );
}

/// Spec: EVENTS 7.4 (one pull per token counts only Transfers from T's `from`: the recipient R of the router's output,
/// whose token hook sends 5 quote to the book before the Take, is not O, so the router stays a candidate of O's pull
/// beside C's Modified, and the row is not attributed; no true call is dropped), 7.3 (the hook's Transfer ends the
/// window, so the take's flows are unknown)
#[test]
fn a_recipients_hook_does_not_narrow_the_router() {
    let mut chain = bidding();
    let next = chain.number + 1;
    chain.senders.insert(Chain::tx(next, 0), owner());
    let out = chain
        .block_from(&[vec![
            by(book(), grown_by(clone())),
            by(quote_token(), transfer(owner(), book(), 500_150)),
            by(base_token(), transfer(book(), recipient(), 500_000)),
            by(quote_token(), transfer(recipient(), book(), 5)),
            by(book(), router_buy()),
        ]])
        .unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![row(clone(), 1, 2, 500_150, false)]
    );
    assert_eq!(unknown(&chain, clone()), 1);
    let take = &out.rows.takes[0];
    assert_eq!(
        (take.flows_known, take.in_from, take.out_to),
        (Some(false), None, None)
    );
}

/// Spec: EVENTS 7.4 (a Take whose taker is the router is never `b`: it settles before it logs, 7.3; so O's pull of
/// 1,000,000 quote after the router's take has C's Placed alone, and is attributed)
#[test]
fn a_router_take_is_never_b() {
    let mut chain = bidding();
    let next = chain.number + 1;
    chain.senders.insert(Chain::tx(next, 0), owner());
    let mut tx = routed(owner(), owner());
    tx.extend([
        by(quote_token(), transfer(owner(), book(), 1_000_000)),
        by(
            book(),
            placed(clone(), Word::new(P1, true, 1_000_000, 6).word()),
        ),
    ]);
    let out = chain.block_from(&[tx]).unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![row(clone(), 3, 2, 1_000_000, true)]
    );
}

/// Spec: EVENTS 7.4 (another pull is of a value above 0: a Transfer of 0 from O that a hook logs between C's Modified
/// and C's pull narrows nothing, so C's pull keeps its candidate)
#[test]
fn a_zero_transfer_does_not_narrow() {
    let mut chain = bidding();
    let out = chain
        .block_from(&[vec![
            by(book(), grown_by(clone())),
            by(quote_token(), transfer(owner(), book(), 0)),
            by(quote_token(), transfer(owner(), book(), 1_000)),
        ]])
        .unwrap();
    let pull: Vec<Shape> = shapes(&out.rows.broker_transfers)
        .into_iter()
        .filter(|row| row.1 == 2)
        .collect();
    assert_eq!(pull, vec![row(clone(), 2, 2, 1_000, true)]);
}

/// Spec: EVENTS 7.4 (the residual of one pull per token, VERIFICATION 2, S8: a Placed may end a multicall stream that
/// settles after it, A10, so it stays `b` of what follows; C's Placed pulled its escrow of 1,000,000 quote before its
/// log, as a single call does, and the plain transfer of 400 that O's wallet sends after it is read as C's too, both
/// rows attributed; reconciliation reports it, SYNC 5.4)
#[test]
fn a_plain_transfer_after_the_clones_placed_reads_as_its() {
    let mut chain = bidding();
    let out = chain
        .block_from(&[vec![
            by(quote_token(), transfer(owner(), book(), 1_000_000)),
            by(
                book(),
                placed(clone(), Word::new(P1, true, 1_000_000, 6).word()),
            ),
            by(quote_token(), transfer(owner(), book(), 400)),
        ]])
        .unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![
            row(clone(), 0, 2, 1_000_000, true),
            row(clone(), 2, 2, 400, true)
        ]
    );
}

/// Spec: EVENTS 7.4 (a Transfer from the router itself is another pull for the router alone: one of 5 quote between O's
/// pull and C's Placed narrows nothing for C, whose pull is from O)
#[test]
fn only_the_router_counts_its_own_transfers() {
    let mut chain = bidding();
    let out = chain
        .block_from(&[vec![
            by(quote_token(), transfer(owner(), book(), 1_000_000)),
            by(quote_token(), transfer(router(), book(), 5)),
            by(
                book(),
                placed(clone(), Word::new(P1, true, 1_000_000, 6).word()),
            ),
        ]])
        .unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![row(clone(), 0, 2, 1_000_000, true)]
    );
}
