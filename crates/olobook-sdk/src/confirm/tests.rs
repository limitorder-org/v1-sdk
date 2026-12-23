//! The confirmation's states (TRANSACTIONS 5, "One confirmation, one main transaction").

use alloy_primitives::{Address, U256};
use olobook_core::protocol::ids::MarketId;
use olobook_core::protocol::intent::{Action, Amount, ApprovalMode, Funding, OrderType, Side};

use super::*;

fn confirmation() -> Confirmation {
    let intent = Intent {
        chain_id: 1,
        from: Address::repeat_byte(0xaa),
        market: MarketId(1),
        action: Action::Order {
            side: Side::Buy,
            order_type: OrderType::Market,
            time_in_force: None,
            amount: Amount::Quantity(U256::from(1u8)),
        },
        funding: Funding::Wallet,
        via: None,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    };
    Confirmation::new(intent, ConfirmedBounds::default())
}

/// Spec: TRANSACTIONS 5 ("Reserve": unspent to reserved in one atomic compare-and-set; a main that finds it reserved or
/// spent is refused; "Spend": a signature or a hash spends it)
#[test]
fn one_reservation_at_a_time() {
    let c = confirmation();
    let first = c.reserve().unwrap();
    assert_eq!(c.state(), State::Reserved);
    assert!(matches!(
        c.reserve(),
        Err(SdkError::Confirmation("reserved"))
    ));
    first.spend();
    assert_eq!(c.state(), State::Spent);
    assert!(matches!(c.reserve(), Err(SdkError::Confirmation("spent"))));
}

/// Spec: TRANSACTIONS 5 ("Release": only a definite refusal returns it to unspent, the user's 4001 or a refusal before
/// signing; any other outcome makes it spent: a timeout, a lost connection, an error the SDK cannot place)
#[test]
fn only_a_definite_refusal_releases() {
    let c = confirmation();
    c.reserve().unwrap().settle(&SignError::Rejected);
    assert_eq!(c.state(), State::Unspent);
    c.reserve()
        .unwrap()
        .settle(&SignError::RefusedBeforeSigning("locked".into()));
    assert_eq!(c.state(), State::Unspent);
    c.reserve()
        .unwrap()
        .settle(&SignError::Unknown("timeout".into()));
    assert_eq!(c.state(), State::Spent);
    let dropped = confirmation();
    drop(dropped.reserve().unwrap());
    assert_eq!(dropped.state(), State::Spent);
}

/// Spec: TRANSACTIONS 5 ("at most one main per confirmation ever reaches a signature, however many builds run at once";
/// "Reserve": one atomic compare-and-set; the threads of each round start together at a barrier and hold what they
/// reserved until every one has tried)
#[test]
fn concurrent_reservations_let_one_through() {
    const THREADS: usize = 16;
    for round in 0..300 {
        let c = confirmation();
        let start = std::sync::Barrier::new(THREADS);
        let tried = std::sync::Barrier::new(THREADS);
        let winners: usize = std::thread::scope(|s| {
            let handles: Vec<_> = (0..THREADS)
                .map(|_| {
                    s.spawn(|| {
                        start.wait();
                        let reserved = c.reserve();
                        tried.wait();
                        reserved.map(Reservation::spend).is_ok()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| usize::from(h.join().unwrap()))
                .sum()
        });
        assert_eq!(winners, 1, "round {round}");
    }
}
