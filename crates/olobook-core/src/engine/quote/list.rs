//! A take's list from the orders a quote names (OLO_INDEXING 3.1, 6 "Building a take"): the orders filled whole first
//! (pool entries, then one group per slot in index order), the one filled in part last (a pool entry after them, or the
//! highest index of its slot's group, else a trailing group of its own), then the absorbers, each its own entry or
//! group, then the backups. Each order is named at its entry tick. The order is the reference implementation's
//! convention; the document fixes only that a list names one version's orders, best price first.

use crate::engine::book::BookOrder;
use crate::protocol::take_list::{BatchGroup, ListItem, PoolEntry, TakeList, TakeListError};
use crate::state::OrderKey;

/// An order the list names: the order, the base it takes (0 for an absorber or a backup) and its entry tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) order: BookOrder,
    pub(crate) entry_tick: u32,
    pub(crate) partial: bool,
    /// The base the request takes of it (0 for an absorber or a backup).
    pub(crate) taken: alloy_primitives::U256,
}

/// Whether `b` continues `a`'s group: the same slot at a higher index.
fn same_group(a: &Named, b: &Named) -> bool {
    match (a.order.key, b.order.key) {
        (OrderKey::Batch(sa, ia), OrderKey::Batch(sb, ib)) => sa == sb && ib > ia,
        (OrderKey::Pool(_), _) | (_, OrderKey::Pool(_)) => false,
    }
}

/// The items of a sequence: pool entries, and consecutive sub-orders of one slot in increasing index order as one
/// group (each its own group when `single`).
fn emit(seq: &[Named], single: bool, out: &mut Vec<ListItem>) {
    let mut i = 0;
    while let Some(first) = seq.get(i) {
        match first.order.key {
            OrderKey::Pool((_, _, pos)) => {
                out.push(ListItem::Pool(PoolEntry {
                    pos,
                    tick: first.entry_tick,
                }));
                // i < seq.len(): the increment stays in range.
                i = i.saturating_add(1);
            }
            OrderKey::Batch((_, _, maker, slot), _) => {
                let mut members = vec![*first];
                let mut j = i.saturating_add(1);
                while let Some(next) = seq.get(j) {
                    let Some(prev) = members.last() else { break };
                    if single || !same_group(prev, next) {
                        break;
                    }
                    members.push(*next);
                    // j < seq.len(): the increment stays in range.
                    j = j.saturating_add(1);
                }
                let mask = members.iter().fold(0u8, |m, n| match n.order.key {
                    OrderKey::Batch(_, idx) => m | 1u8.checked_shl(u32::from(idx)).unwrap_or(0),
                    OrderKey::Pool(_) => m,
                });
                out.push(ListItem::Batch(BatchGroup {
                    maker,
                    slot,
                    mask,
                    ticks: members.iter().map(|n| n.entry_tick).collect(),
                }));
                i = j;
            }
        }
    }
}

/// The batch fills grouped by slot in first appearance, each group in index order.
fn slot_groups(fills: &[Named]) -> Vec<Vec<Named>> {
    let mut groups: Vec<Vec<Named>> = Vec::new();
    for f in fills {
        let OrderKey::Batch(slot, _) = f.order.key else {
            continue;
        };
        match groups.iter_mut().find(|g| {
            g.first()
                .is_some_and(|h| matches!(h.order.key, OrderKey::Batch(s, _) if s == slot))
        }) {
            Some(group) => group.push(*f),
            None => groups.push(vec![*f]),
        }
    }
    for group in &mut groups {
        group.sort_by_key(|n| match n.order.key {
            OrderKey::Batch(_, idx) => idx,
            OrderKey::Pool(_) => 0,
        });
    }
    groups
}

fn index_of(n: &Named) -> u8 {
    match n.order.key {
        OrderKey::Batch(_, idx) => idx,
        OrderKey::Pool(_) => 0,
    }
}

/// The picks in list order: whole ones first, the partial one last.
pub(crate) fn ordered(picks: &[Named]) -> Vec<Named> {
    let partial = picks.iter().find(|n| n.partial).copied();
    let full: Vec<Named> = picks.iter().filter(|n| !n.partial).copied().collect();
    let pool: Vec<Named> = full
        .iter()
        .filter(|n| matches!(n.order.key, OrderKey::Pool(_)))
        .copied()
        .collect();
    let mut groups = slot_groups(&full);
    let mut out = Vec::new();
    match partial {
        Some(p) if matches!(p.order.key, OrderKey::Batch(..)) => {
            let OrderKey::Batch(slot, _) = p.order.key else {
                return out;
            };
            let at = groups.iter().position(|g| {
                g.first()
                    .is_some_and(|h| matches!(h.order.key, OrderKey::Batch(s, _) if s == slot))
            });
            let own = match at {
                Some(at)
                    if groups
                        .get(at)
                        .and_then(|g| g.last())
                        .is_some_and(|l| index_of(l) < index_of(&p)) =>
                {
                    groups.remove(at)
                }
                Some(_) | None => Vec::new(),
            };
            let mut last = own;
            last.push(p);
            groups.push(last);
            out.extend(pool);
            out.extend(groups.into_iter().flatten());
        }
        Some(p) => {
            out.extend(groups.into_iter().flatten());
            out.extend(pool);
            out.push(p);
        }
        None => {
            out.extend(pool);
            out.extend(groups.into_iter().flatten());
        }
    }
    out
}

/// The list of the picks, the absorbers and the backups.
pub(crate) fn build(
    picks: &[Named],
    absorbers: &[Named],
    backups: &[Named],
) -> Result<TakeList, TakeListError> {
    let mut items = Vec::new();
    emit(&ordered(picks), false, &mut items);
    emit(absorbers, true, &mut items);
    emit(backups, false, &mut items);
    TakeList::of(items)
}
