//! The pick by price alone (TRANSACTIONS 3, "Picking orders", "Flips", "When gas moves"): in price order, until the
//! request is met, dust aside. An order whose unit is more than what is left gives nothing: when what is left is dust
//! the take ends there, else it goes on to finer ones. Once dust is left, only an order near the take's average takes
//! any of it (`dust.rs`), and none past the one that it is left by. An order taken in part whose unit says nothing of
//! dust, far from that average, ends no take. What a take that rests at its limit leaves there is no dust: it goes on
//! to every order within it that can give a unit.
//!
//! When more flips wait than a take may carry, it goes down the prices to the first where the resting orders and the
//! flips it carries hold the request together. A flip past the limit takes the place of the carried one that gives the
//! least only when it gives more for what the resting orders and the others leave of the request: it is the worst
//! priced so far, and would be filled last, with just that. So each exchange raises what the take gives, and a flip
//! that is dear, however much it holds, takes no place of one that is not.

use alloy_primitives::U512;
use std::cmp::Reverse;
use std::collections::BTreeSet;

use super::{Picker, Picks};
use crate::protocol::amount::{add_wide, mul_wide};
use crate::protocol::error::ArithmeticError;

impl Picker<'_> {
    /// The pick by price alone.
    pub(in crate::engine::quote) fn by_price(&self) -> Result<Picks, ArithmeticError> {
        let need = &self.all.need;
        let flips = self.flips_by_price()?;
        let mut taken = self.none_taken();
        let mut rest = self.all.offers.len();
        for (at, offer, terms) in self.on_offer() {
            if offer.flip.is_some() && !flips.contains(&at) {
                continue;
            }
            let near = self.near_alone(&taken)?;
            let ends = taken.left.is_zero()
                || taken.picks.len() >= self.limits.orders
                || near.is_some_and(|near| taken.partial || !near.holds(terms.unit.price));
            let units = if ends {
                U512::ZERO
            } else {
                terms.take(taken.left, need.up)?
            };
            if !units.is_zero() {
                taken.fill(need, (at, units), (offer, terms))?;
            } else if ends || (near.is_some() && !taken.picks.is_empty()) {
                rest = at;
                break;
            }
        }
        Ok(Picks {
            picks: taken.picks,
            rest,
        })
    }

    /// The flips the take carries, as many as the limit allows, up to the first price where they and the resting orders
    /// hold the request together, dust aside.
    fn flips_by_price(&self) -> Result<BTreeSet<usize>, ArithmeticError> {
        let need = &self.all.need;
        // Those that give the least first, and of two alike the one at the worse price.
        let mut carried: BTreeSet<(U512, Reverse<usize>)> = BTreeSet::new();
        let mut filled = U512::ZERO;
        // The take of them all, each whole.
        let mut dust = self.none_taken().dust;
        for (at, offer, terms) in self.on_offer() {
            let left = need.left(filled)?;
            // They hold it, dust aside: nothing behind gives more for what one of them takes of it.
            if left.is_zero() || (!need.up && !filled.is_zero() && dust.is(left)?) {
                break;
            }
            let base = mul_wide(terms.base, terms.units)?;
            if offer.flip.is_none() {
                // One whose unit is more than what is left gives nothing.
                if need.up || terms.unit.size <= left {
                    filled = add_wide(filled, terms.whole)?;
                    dust.fill(terms.unit.price, base)?;
                }
                continue;
            }
            // The carried one that this would take the place of, once there is no more room.
            let least = if carried.len() < self.limits.flips {
                None
            } else if let Some((gives, Reverse(at))) = carried.first() {
                self.all.terms.get(*at).map(|terms| (*gives, terms))
            } else {
                // A take that carries none.
                break;
            };
            let (gives_least, whole) =
                least.map_or((U512::ZERO, U512::ZERO), |(g, t)| (g, t.whole));
            // What the others leave: the least was added below, whole.
            let others = filled.saturating_sub(whole);
            let units = terms.take(need.left(others)?, need.up)?;
            if need.gives(terms.unit.price, mul_wide(units, terms.base)?)? <= gives_least {
                continue;
            }
            if let Some((_, terms)) = least {
                carried.pop_first();
                dust.leave(terms.unit, mul_wide(terms.base, terms.units)?)?;
            }
            filled = add_wide(others, terms.whole)?;
            dust.fill(terms.unit.price, base)?;
            dust.carry(terms.unit);
            carried.insert((need.gives(terms.unit.price, base)?, Reverse(at)));
        }
        Ok(carried.into_iter().map(|(_, Reverse(at))| at).collect())
    }
}
