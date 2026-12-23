//! A take's list from the orders it names (OLO_INDEXING 3.1, 6 "Building a take"; TRANSACTIONS 3, "Picking orders":
//! "named best price first"): each at the tick it was seen, in the order given, which is the order the book fills them
//! in. A pool order is an entry of its own; sub-orders of one slot that follow each other in index order share a group,
//! which the book walks in that order.

use crate::engine::book::BookOrder;
use crate::protocol::take_list::{BatchGroup, ListItem, PoolEntry, TakeList, TakeListError};
use crate::state::OrderKey;

/// The list naming `orders`.
pub(super) fn build<'o>(
    orders: impl IntoIterator<Item = &'o BookOrder>,
) -> Result<TakeList, TakeListError> {
    let mut items: Vec<ListItem> = Vec::new();
    for order in orders {
        let tick = order.order.tick.0;
        match order.key {
            OrderKey::Pool((_, _, pos)) => items.push(ListItem::Pool(PoolEntry { pos, tick })),
            OrderKey::Batch((_, _, maker, slot), index) => {
                // Indices are 0 to 3 (OLO_INDEXING 1.5).
                let bit = 1u8.checked_shl(u32::from(index)).unwrap_or(0);
                match items.last_mut() {
                    // Every index named so far is below this one.
                    Some(ListItem::Batch(group))
                        if (group.maker, group.slot) == (maker, slot) && group.mask < bit =>
                    {
                        group.mask |= bit;
                        group.ticks.push(tick);
                    }
                    Some(_) | None => items.push(ListItem::Batch(BatchGroup {
                        maker,
                        slot,
                        mask: bit,
                        ticks: vec![tick],
                    })),
                }
            }
        }
    }
    TakeList::of(items)
}
