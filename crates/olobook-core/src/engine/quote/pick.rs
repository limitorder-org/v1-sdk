//! Picking the orders a take fills (TRANSACTIONS 3, "Picking orders", "Flips"), for each amount a request can fix
//! (BACKEND_API 3.2), in exact integers. An order fills whole units of its `10^q`: as many as the request still has
//! room for, one more than that for an exact output, whose last unit may pass its target.
//!
//! - **By price alone** (`price.rs`): in price order, until the request is met, dust aside.
//! - **With gas counted** ([`Picker::with_gas`]): one order at a time, the best price per unit with the gas it adds, at
//!   what the take still needs from it, until nothing more fits; once what is left of an exact input is dust
//!   (`dust.rs`), only an order worth more than its gas takes any of it. The orders picked then fill in price order.
//!
//! Every price is compared as its distance from the best one on offer, so that a buy's cost and a sale's shortfall, gas
//! added, are one number to keep low: no order behind can beat a pick whose cost per unit is within that order's own
//! distance, gas aside, and the search ends there.

mod need;
mod price;

use alloy_primitives::U512;
use std::collections::BTreeSet;

use super::dust::{Bound, Dust, Unit};
use crate::engine::book::BookOrder;
use crate::engine::error::EngineError;
use crate::engine::gas::{GasPrice, TakeGas};
use crate::engine::jit::{JitOrder, Pair};
use crate::protocol::amount::{add_wide, div_wide, mul_wide, pow10_wide};
use crate::protocol::error::ArithmeticError;
use crate::state::{OrderKey, SlotKey};
pub(super) use need::Need;
use need::ceil_div;

/// Each pick weighs at most this many orders, the best-priced; those past them follow by price (TRANSACTIONS 3, "The
/// work").
const WEIGHED: usize = 512;

/// An order a take may fill: one that rests, or what a pending flip would add to a leg.
#[derive(Clone, Copy, Debug)]
pub(super) struct Offer {
    pub(super) order: BookOrder,
    pub(super) flip: Option<JitOrder>,
}

/// An offer's terms, each worked out once: what the request's room holds of it, and what it costs.
#[derive(Clone, Copy, Debug)]
struct Terms {
    /// The units open.
    units: U512,
    /// Base wei a unit.
    base: U512,
    /// Its unit to the request: its price, and the room a unit uses.
    unit: Unit,
    /// The room all of them use.
    whole: U512,
    /// How far its price is from the best on offer.
    apart: U512,
}

impl Terms {
    /// The units a request with `room` left takes: whole ones, at most those open.
    fn take(&self, room: U512, up: bool) -> Result<U512, ArithmeticError> {
        if room >= self.whole {
            return Ok(self.units);
        }
        // Less room than all its units use: at most all of them, rounded up.
        if up {
            ceil_div(room, self.unit.size)
        } else {
            Ok(div_wide(room, self.unit.size)?.0)
        }
    }
}

/// A pick: an offer by its index, and the units of it the take fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Pick {
    pub(super) at: usize,
    pub(super) units: U512,
    /// Fewer than it has open.
    pub(super) partial: bool,
}

/// The orders a take fills, best price first.
#[derive(Clone, Debug, Default)]
pub(super) struct Picks {
    pub(super) picks: Vec<Pick>,
    /// The offers from this index on that are no pick are what absorbers and backups come from.
    pub(super) rest: usize,
}

/// One version's offers within a request's limit, best price first.
pub(super) struct Offers {
    offers: Vec<Offer>,
    terms: Vec<Terms>,
    /// The units of those that rest, the size of each the largest up to it.
    resting: Vec<Unit>,
    need: Need,
}

/// What a take may name.
#[derive(Clone, Copy)]
pub(super) struct Limits<'p> {
    /// The most orders it fills.
    pub(super) orders: usize,
    /// The most flips it carries.
    pub(super) flips: usize,
    /// The pairs whose flips are not on offer, found to do nothing.
    pub(super) idle: &'p BTreeSet<Pair>,
    /// What it does not fill rests at the limit: it fills all it can within it, near its other fills or not.
    pub(super) rests: bool,
}

impl Offers {
    pub(super) fn new(offers: Vec<Offer>, need: Need) -> Result<Self, ArithmeticError> {
        let mut best = None;
        let mut terms = Vec::with_capacity(offers.len());
        let mut resting: Vec<Unit> = Vec::with_capacity(offers.len());
        for offer in &offers {
            let order = &offer.order.order;
            let unit = need.unit(&offer.order)?;
            let units = U512::from(order.open);
            terms.push(Terms {
                units,
                base: pow10_wide(u32::from(order.q))?,
                unit,
                whole: mul_wide(unit.size, units)?,
                apart: unit.price.abs_diff(*best.get_or_insert(unit.price)),
            });
            if offer.flip.is_none() {
                let largest = resting
                    .last()
                    .map_or(unit.size, |last| last.size.max(unit.size));
                resting.push(Unit {
                    size: largest,
                    ..unit
                });
            }
        }
        Ok(Self {
            offers,
            terms,
            resting,
            need,
        })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.offers.is_empty()
    }

    pub(super) fn all(&self) -> &[Offer] {
        &self.offers
    }

    pub(super) fn need(&self) -> &Need {
        &self.need
    }

    /// What tells dust for a take of these offers, before its first fill.
    pub(super) fn dust(&self) -> Dust<'_> {
        self.dust_from(self.terms.first())
    }

    /// The same, `best` the best of those that are on offer.
    fn dust_from(&self, best: Option<&Terms>) -> Dust<'_> {
        let best = best.map_or(U512::ZERO, |terms| terms.unit.price);
        Dust::new(self.need.buy, &self.resting, best)
    }

    /// Every offer filled in turn, with what those before it left, one left nothing being no pick; and whether they
    /// meet the request, dust aside, which `dust` tells.
    pub(super) fn each_in_turn(
        &self,
        dust: Dust<'_>,
    ) -> Result<(Vec<Pick>, bool), ArithmeticError> {
        let taken = self.in_turn(dust, |_| true)?;
        let met = taken.left.is_zero() || taken.is_dust(&self.need)?;
        Ok((taken.picks, met))
    }

    fn in_turn<'d>(
        &self,
        dust: Dust<'d>,
        named: impl Fn(usize) -> bool,
    ) -> Result<Taken<'d>, ArithmeticError> {
        let mut taken = Taken::none(self, dust);
        let offers = self.offers.iter().zip(&self.terms).enumerate();
        for (at, (offer, terms)) in offers.filter(|(at, _)| named(*at)) {
            let units = terms.take(taken.left, self.need.up)?;
            if !units.is_zero() {
                taken.fill(&self.need, (at, units), (offer, terms))?;
            }
        }
        Ok(taken)
    }
}

/// What the take fills so far.
struct Taken<'o> {
    picks: Vec<Pick>,
    /// The offers picked, by index.
    named: BTreeSet<usize>,
    flips: usize,
    partial: bool,
    /// The room used, and what is left of it.
    used: U512,
    left: U512,
    dust: Dust<'o>,
}

impl<'o> Taken<'o> {
    fn none(offers: &Offers, dust: Dust<'o>) -> Self {
        Self {
            picks: Vec::new(),
            named: BTreeSet::new(),
            flips: 0,
            partial: false,
            used: U512::ZERO,
            left: offers.need.room,
            dust,
        }
    }

    /// Adds an offer's fill of `units`.
    fn fill(
        &mut self,
        need: &Need,
        (at, units): (usize, U512),
        (offer, terms): (&Offer, &Terms),
    ) -> Result<(), ArithmeticError> {
        let partial = units < terms.units;
        self.picks.push(Pick { at, units, partial });
        self.named.insert(at);
        self.partial |= partial;
        if offer.flip.is_some() {
            // At most as many as the limits allow.
            self.flips = self.flips.saturating_add(1);
            self.dust.carry(terms.unit);
        }
        self.used = add_wide(self.used, mul_wide(terms.unit.size, units)?)?;
        self.left = need.left(self.used)?;
        self.dust
            .fill(terms.unit.price, mul_wide(terms.base, units)?)
    }

    /// Whether what is left is dust: nothing an exact output still needs is.
    fn is_dust(&self, need: &Need) -> Result<bool, ArithmeticError> {
        Ok(!need.up && self.dust.is(self.left)?)
    }
}

/// The offers as a take within its limits picks among them.
pub(super) struct Picker<'p> {
    all: &'p Offers,
    limits: Limits<'p>,
}

impl<'p> Picker<'p> {
    pub(super) fn new(all: &'p Offers, limits: Limits<'p>) -> Self {
        Self { all, limits }
    }

    /// Those on offer, with their terms.
    fn on_offer(&self) -> impl Iterator<Item = (usize, &'p Offer, &'p Terms)> {
        let offers = self.all.offers.iter().zip(&self.all.terms).enumerate();
        let idle = self.limits.idle;
        offers
            .map(|(at, (offer, terms))| (at, offer, terms))
            .filter(|(_, offer, _)| offer.flip.is_none_or(|flip| !idle.contains(&flip.pair())))
    }

    fn carries(&self, taken: &Taken<'_>, offer: &Offer) -> bool {
        offer.flip.is_none() || taken.flips < self.limits.flips
    }

    /// Nothing taken yet of what is on offer.
    fn none_taken(&self) -> Taken<'p> {
        let best = self.on_offer().next().map(|(_, _, terms)| terms);
        Taken::none(self.all, self.all.dust_from(best))
    }

    /// The prices of the orders that may take any of what `taken` leaves once that is dust (`dust.rs`): any order's
    /// may, none here, while it is not, and in a take whose rest is to rest within the limit.
    fn near_alone(&self, taken: &Taken<'_>) -> Result<Option<Bound>, ArithmeticError> {
        if self.limits.rests || !taken.is_dust(&self.all.need)? {
            return Ok(None);
        }
        taken.dust.near().map(Some)
    }

    /// The pick with gas counted, `gas` what each order adds and `price` what a unit of it costs in quote.
    pub(super) fn with_gas(&self, gas: &TakeGas, price: GasPrice) -> Result<Picks, EngineError> {
        let need = &self.all.need;
        let mut taken = self.none_taken();
        let mut costs = Costs::new(gas, price);
        let mut offers = self.on_offer();
        let mut waiting: Vec<_> = offers.by_ref().take(WEIGHED).collect();
        while taken.picks.len() < self.limits.orders {
            let near = self.near_alone(&taken)?;
            // Dust is taken up only for more than its gas; an amount that nothing fills yet is none.
            let worth_it = near.is_some() && !taken.picks.is_empty();
            let mut best: Option<(usize, Weighed)> = None;
            for (i, (_, offer, terms)) in waiting.iter().enumerate() {
                // From here on each order's price alone is no better than the best pick's cost per unit.
                if let Some((_, best)) = &best
                    && best.cost <= mul_wide(terms.apart, best.base)?
                {
                    break;
                }
                if near.is_some_and(|near| !near.holds(terms.unit.price)) {
                    break;
                }
                if !self.carries(&taken, offer) {
                    continue;
                }
                let units = terms.take(taken.left, need.up)?;
                let Some(weighed) = costs.weigh(units, offer, terms, worth_it)? else {
                    continue;
                };
                if match &best {
                    Some((_, best)) => weighed.beats(best)?,
                    None => true,
                } {
                    best = Some((i, weighed));
                }
            }
            let Some((i, weighed)) = best else {
                break;
            };
            let (at, offer, terms) = waiting.remove(i);
            taken.fill(need, (at, weighed.units), (offer, terms))?;
            costs.open(offer);
        }
        // The orders past those weighed, each of them once, by price.
        for (at, offer, terms) in offers {
            let near = self.near_alone(&taken)?;
            if taken.picks.len() >= self.limits.orders
                || near.is_some_and(|near| !near.holds(terms.unit.price))
            {
                break;
            }
            if !self.carries(&taken, offer) {
                continue;
            }
            let units = terms.take(taken.left, need.up)?;
            let worth_it = near.is_some() && !taken.picks.is_empty();
            if let Some(weighed) = costs.weigh(units, offer, terms, worth_it)? {
                taken.fill(need, (at, weighed.units), (offer, terms))?;
                costs.open(offer);
            }
        }
        // Best price first: one that the others then leave nothing for is no pick.
        let picked = self
            .all
            .in_turn(self.all.dust(), |at| taken.named.contains(&at))?;
        Ok(Picks {
            picks: picked.picks,
            rest: 0,
        })
    }
}

/// What an order fills at what the take still needs, and what that costs past the best price on offer, its gas
/// included.
#[derive(Clone, Copy, Debug)]
struct Weighed {
    units: U512,
    base: U512,
    cost: U512,
}

impl Weighed {
    /// Whether it costs less a unit of base than `other`.
    fn beats(&self, other: &Self) -> Result<bool, ArithmeticError> {
        Ok(mul_wide(self.cost, other.base)? < mul_wide(other.cost, self.base)?)
    }
}

/// The gas each order adds to the picks so far.
struct Costs<'g> {
    gas: &'g TakeGas,
    price: GasPrice,
    /// The slots a pick opened.
    opened: BTreeSet<SlotKey>,
}

impl<'g> Costs<'g> {
    fn new(gas: &'g TakeGas, price: GasPrice) -> Self {
        Self {
            gas,
            price,
            opened: BTreeSet::new(),
        }
    }

    /// An offer's fill of `units` weighed; none for no unit, or with `only_worth_it` for one worth no more than its
    /// gas.
    fn weigh(
        &self,
        units: U512,
        offer: &Offer,
        terms: &Terms,
        only_worth_it: bool,
    ) -> Result<Option<Weighed>, ArithmeticError> {
        if units.is_zero() {
            return Ok(None);
        }
        let base = mul_wide(units, terms.base)?;
        // An order's gas and a flip's: far below u64::MAX.
        let gas = self
            .gas
            .order(offer.order.key, &self.opened)
            .saturating_add(offer.flip.as_ref().map_or(0, |flip| self.gas.flip(flip)));
        let gas = self.price.cost(gas)?;
        if only_worth_it && mul_wide(terms.unit.price, base)? <= gas {
            return Ok(None);
        }
        let cost = add_wide(mul_wide(terms.apart, base)?, gas)?;
        Ok(Some(Weighed { units, base, cost }))
    }

    fn open(&mut self, offer: &Offer) {
        if let OrderKey::Batch(slot, _) = offer.order.key {
            self.opened.insert(slot);
        }
    }
}
