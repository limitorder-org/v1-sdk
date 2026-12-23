//! The walk of OLO_INDEXING 3 over the orders a take's list names, each once and at the tick it was seen, read from the
//! view a single time: a build tries many amounts on one list, and only the arithmetic changes with the amount. A walk
//! at any amount from some least one up fills the same first orders whole, so it starts after them ([`Tail`]).

use alloy_primitives::{U256, U512};

use super::running::{Walk, add};
use super::{SimFill, TakeOutcome};
use crate::engine::book::BookOrder;
use crate::engine::error::TakeRefusal;
use crate::protocol::params::mode;

/// The orders a list names, in its order, all on the side the take consumes and none twice.
#[derive(Clone, Debug)]
pub(crate) struct Listed {
    orders: Vec<BookOrder>,
    buy: bool,
    fee_ppm: u32,
}

impl Listed {
    /// `orders` as a take of side `buy` at `fee_ppm` walks them.
    pub(crate) fn new(
        orders: impl IntoIterator<Item = BookOrder>,
        buy: bool,
        fee_ppm: u32,
    ) -> Self {
        Self {
            orders: orders.into_iter().collect(),
            buy,
            fee_ppm,
        }
    }

    /// The orders, in the list's order.
    pub(crate) fn orders(&self) -> &[BookOrder] {
        &self.orders
    }

    /// The version's taker fee.
    pub(crate) fn fee_ppm(&self) -> u32 {
        self.fee_ppm
    }

    /// The base of every order filled whole.
    pub(crate) fn capacity(&self) -> Result<U256, TakeRefusal> {
        self.orders
            .iter()
            .try_fold(U256::ZERO, |sum, order| add(sum, order.open_base()?))
    }

    /// `take(k, list, p)` of these orders, as `engine::walk::take` runs it on the view.
    pub(crate) fn take(
        &self,
        amount: U256,
        mode_byte: u8,
        max_left: U256,
    ) -> Result<TakeOutcome, TakeRefusal> {
        if amount.is_zero() {
            return Err(TakeRefusal::ZeroSize);
        }
        let mut walk = Walk::new(self.buy, self.fee_ppm, amount, mode_byte, max_left);
        let mut fills = Vec::new();
        for order in &self.orders {
            if walk.remaining.is_zero() {
                break;
            }
            let units = walk.reach(order.order, order.order.tick.0)?;
            if units != 0 {
                fills.push(SimFill::of(order.key, order.order, units));
            }
        }
        walk.finish(fills)
    }

    /// The walk past the orders that a take of `least`, and so of any amount above it, fills whole: base wei, or quote
    /// wei when `quote`.
    pub(crate) fn from(&self, least: U256, quote: bool) -> Result<Tail<'_>, TakeRefusal> {
        let mode_byte = if quote { mode::QUOTE } else { 0 };
        let mut walk = Walk::new(self.buy, self.fee_ppm, least, mode_byte, U256::ZERO);
        let mut orders = self.orders.as_slice();
        while let Some((order, rest)) = orders.split_first() {
            let mut next = walk;
            if next.reach(order.order, order.order.tick.0)? != order.order.open {
                break;
            }
            (walk, orders) = (next, rest);
        }
        Ok(Tail { orders, walk })
    }
}

/// What a walk reaches past the orders filled whole at every amount it is asked for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tail<'l> {
    orders: &'l [BookOrder],
    walk: Walk,
}

/// Where a walk of some amount ended.
#[derive(Clone, Debug)]
pub(crate) struct End {
    walk: Walk,
    /// The units each order of the tail filled.
    pub(crate) units: Vec<u32>,
}

impl Tail<'_> {
    /// The walk of `amount`, at least the amount the tail was made for.
    pub(crate) fn at(&self, amount: U256) -> Result<End, TakeRefusal> {
        let mut walk = self.walk.resized(amount)?;
        let mut units = Vec::with_capacity(self.orders.len());
        for order in self.orders {
            if walk.remaining.is_zero() {
                break;
            }
            units.push(walk.reach(order.order, order.order.tick.0)?);
        }
        Ok(End { walk, units })
    }
}

impl End {
    /// The base filled, whether or not the take then reverts.
    pub(crate) fn base(&self) -> Result<U256, TakeRefusal> {
        self.walk.base()
    }

    /// What a buy pays or a sell receives: 0 when nothing filled.
    pub(crate) fn quote_amount(&self) -> Result<U256, TakeRefusal> {
        if self.walk.base()?.is_zero() {
            return Ok(U256::ZERO);
        }
        self.walk.amounts().map(|(_, _, quote_amount)| quote_amount)
    }

    /// What the walk leaves of its amount: base, or for a budget exact quote × 10^43, each wei weighing the budget's
    /// `y` (OLO_INDEXING 3, `Q* = n / y`).
    pub(crate) fn left(&self) -> Result<U512, TakeRefusal> {
        self.walk.left()
    }

    /// Whether the walk, going on to `next`, would fill none of it.
    pub(crate) fn stops_at(&self, next: &BookOrder) -> bool {
        let mut walk = self.walk;
        walk.reach(next.order, next.order.tick.0) == Ok(0)
    }
}
