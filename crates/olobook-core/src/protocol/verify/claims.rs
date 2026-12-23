//! The version tag a main names, and where the book's storage proves it (TRANSACTIONS 5): the
//! book keys a version's positions by `keccak256(C | pos | 0x01)` and its batch slots by `keccak256(C | maker | slot |
//! 0x02)` (v1-core `OloTypes.sol`, `orderSlot`, `batchSlot`), the whole C with its fee and maker share. A tag that
//! is not the version's own names storage the book never wrote: `orderWord(C, pos)` and `batchOf(C, maker, slot)` read
//! zero there. So a non-zero read at the probe proves the tag; the SDK makes it on its own node.

use alloy_primitives::Address;

use crate::protocol::calls::{BrokerCall, Call, RouterCall};
use crate::protocol::ids::{Pos, Slot};
use crate::protocol::market_op::MarketOp;
use crate::protocol::params::Tag;
use crate::protocol::take_list::{ListItem, TakeList};

/// Where a version's storage is read: a pool position (`orderWord(C, pos)`) or a maker's batch slot (`batchOf(C, maker,
/// slot)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    /// A pool position.
    Pool(Pos),
    /// A maker's batch slot.
    Batch {
        /// The slot's maker.
        maker: Address,
        /// The slot.
        slot: Slot,
    },
}

/// A list's first item, as a probe.
fn first_of(list: &TakeList) -> Option<Probe> {
    list.items().next().map(|item| match item {
        ListItem::Pool(e) => Probe::Pool(e.pos),
        ListItem::Batch(g) => Probe::Batch {
            maker: g.maker,
            slot: g.slot,
        },
    })
}

fn of_op(op: &MarketOp, maker: Address) -> Option<(Tag, Probe)> {
    match op {
        MarketOp::Place { .. } => None,
        MarketOp::Modify { p, .. } => Some((p.tag, Probe::Pool(p.pos))),
        MarketOp::Cancel { p, .. } | MarketOp::Claim { p, .. } => Some((p.tag, Probe::Pool(p.pos))),
        MarketOp::Take { list, p, .. } => first_of(list).map(|probe| (p.tag, probe)),
        MarketOp::TakeThenRest { list, p, .. } => first_of(list).map(|probe| (p.tag, probe)),
        MarketOp::Batch { p, .. } => Some((
            p.tag,
            Probe::Batch {
                maker,
                slot: p.slot,
            },
        )),
    }
}

/// The tag a decoded main names and its probe; `maker` is who acts on the book (the user, or the user's clone). None
/// for an entry that names no tag (a place), a route and an `amendPair`, which are signed at the current version's tag
/// alone (check 5), or a form the checks refuse anyway.
pub fn tag_claim(call: &Call, maker: Address) -> Option<(Tag, Probe)> {
    match call {
        Call::Book(crate::protocol::calls::BookCall::Op(op))
        | Call::Broker(BrokerCall::Op { op, .. }) => of_op(op, maker),
        Call::Router(RouterCall::Swap(s)) => {
            first_of(&s.list).map(|probe| (Tag::of_config(s.c), probe))
        }
        Call::Book(_)
        | Call::Broker(_)
        | Call::Router(_)
        | Call::Strategy(_)
        | Call::Approve { .. } => None,
    }
}
