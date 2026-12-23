//! The result of a FlipStrategy's `amendPair` that amended one leg (BACKEND_API 4.2).

use alloy_primitives::U256;
use olobook_core::protocol::events::{BookEvent, RawLog, StrategyEvent, decode_strategy};
use olobook_core::protocol::grid::Stored;
use olobook_core::protocol::intent::{Action, Intent, OrderRef};

use super::{Order, OrderId, OrderStatus, Outcome, claimed_word};

/// The result of an `amendPair` for an amend of one leg (BACKEND_API 4.2): the receipt's last `PairSet` is the strategy's,
/// which logs it when all else is done. The order may rest where it was, unlogged, so what it rests is the call's amount
/// as the book stores it (OLO_INDEXING 1.5).
pub(super) fn outcome(
    intent: &Intent,
    (pair_id, is_bid, amount): (u32, bool, U256),
    logs: &[RawLog],
    events: &[BookEvent],
) -> Outcome {
    let set = logs
        .iter()
        .rev()
        .find_map(|log| match decode_strategy(log) {
            Ok(StrategyEvent::PairSet { pair_id, pair }) => Some((pair_id, pair)),
            _ => None,
        });
    let stored = Stored::of(amount).and_then(|stored| stored.amount());
    let (Some((id, pair)), Ok(amount)) = (set, stored) else {
        return Outcome::UnknownResult;
    };
    if (id, pair.market_id) != (pair_id, intent.market) {
        return Outcome::UnknownResult;
    }
    let (pos, tick) = if is_bid {
        (pair.bid_pos, pair.bid_tick)
    } else {
        (pair.ask_pos, pair.ask_tick)
    };
    let paid = events.iter().filter_map(claimed_word).any(|claimed| {
        let order = OrderRef::Pool {
            version: claimed.version,
            pos: claimed.pos,
        };
        matches!(intent.action, Action::Amend { order: amended, .. } if amended == order)
    });
    Outcome::Modified {
        status: if paid {
            OrderStatus::PartiallyFilled
        } else {
            OrderStatus::New
        },
        order: Order {
            id: OrderId {
                market: pair.market_id,
                version: pair.version,
                pos,
            },
            tick,
            is_bid,
            amount,
        },
    }
}
