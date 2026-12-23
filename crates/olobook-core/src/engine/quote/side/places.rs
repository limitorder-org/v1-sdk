//! Which of the waiting flips have a place (TRANSACTIONS 3, "Flips"): a flip lands its leg at the leg's position or on
//! one of the probes past it, and does nothing when all are busy. A take that picked one without a place is picked
//! again among those that have one, the places given out in three orders.
//!
//! A flip frees the places of its own pair's legs, and another can land there when the take carries both; one that it
//! does not carry frees none. So the places are given out three ways ([`Freed`]): those that a flip frees open to the
//! flips given theirs after it; open to those turned away before it too; and busy still. The last way each has its
//! place whichever of the others the take carries (`jit::run_apart`), so that none of them does nothing: pairs that
//! wait for each other's places refuse no take. A flip more with a place can make the take by price alone give less, so
//! the first way stays beside the second.

use alloy_primitives::U512;
use std::cell::OnceCell;
use std::cmp::Reverse;
use std::collections::BTreeSet;

use super::VersionSide;
use crate::engine::error::EngineError;
use crate::engine::jit::{self, JitOrder, Pair};
use crate::engine::overlay::Overlay;
use crate::engine::quote::MAX_FLIPS;
use crate::engine::quote::pick::Picks;
use crate::protocol::ids::MarketId;

/// A flip that may contend for a place with another: its offer, what it gives the taker, and the flip.
type Contending = (usize, U512, JitOrder);

/// What a place is to the others once a pair's own flip has left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Freed {
    /// Open to the flips given their places after it.
    Open,
    /// Open to those turned away before it too.
    Reopened,
    /// Busy still.
    Busy,
}

/// The pairs without a place for two orders that the places are given out in, whatever a take picks.
type Placeless = [BTreeSet<Pair>; 2];

/// The waiting flips by their legs' places.
#[derive(Debug)]
struct Flips {
    /// Those that may contend for a place with another, best price first.
    contending: Vec<Contending>,
    /// Whether the flip of one of them may free a place for another.
    frees: bool,
    /// The pairs that find no place, though none contends for it with them.
    landless: BTreeSet<Pair>,
}

/// The waiting flips and their places, worked out once a take finds one without.
#[derive(Debug, Default)]
pub(super) struct Waiting {
    flips: OnceCell<Flips>,
    open: OnceCell<Placeless>,
    reopened: OnceCell<Placeless>,
    busy: OnceCell<Placeless>,
}

/// The cell's value, worked out the first time.
fn once<T>(
    cell: &OnceCell<T>,
    work: impl FnOnce() -> Result<T, EngineError>,
) -> Result<&T, EngineError> {
    if let Some(value) = cell.get() {
        return Ok(value);
    }
    let value = work()?;
    Ok(cell.get_or_init(|| value))
}

/// The flips given their places, in the call's order, and the view once each number of them has run, from none to as
/// many as a try has needed since the last flip placed before them.
struct Placed<'v> {
    flips: Vec<JitOrder>,
    views: Vec<Overlay<'v>>,
}

impl<'v> Placed<'v> {
    fn new(view: &Overlay<'v>) -> Self {
        Self {
            flips: Vec::new(),
            views: vec![view.clone()],
        }
    }

    /// Whether `flip` lands with those placed, in the call's order, and all of them with it; then it is one of them.
    /// Those before it in the call's order run as they did, so it runs on the view they leave, and only the others
    /// after it: as `step`, given the view that the flips before have run on, runs the next.
    fn lands(
        &mut self,
        market: MarketId,
        flip: JitOrder,
        step: &impl Fn(&mut Overlay<'v>, &[JitOrder]) -> Result<Vec<JitOrder>, EngineError>,
    ) -> Result<bool, EngineError> {
        let at = self
            .flips
            .partition_point(|other| other.pair() < flip.pair());
        let Some(before) = self.view_after(at, step)? else {
            return Ok(false);
        };
        // Most that are tried find no place even there: they cost no copy of the view.
        if !jit::lands_alone(before, market, &flip)? {
            return Ok(false);
        }
        let mut running = before.clone();
        for next in std::iter::once(&flip).chain(self.flips.iter().skip(at)) {
            if step(&mut running, std::slice::from_ref(next))?.is_empty() {
                return Ok(false);
            }
        }
        self.flips.insert(at, flip);
        // At most 64 flips: no saturation.
        self.views.truncate(at.saturating_add(1));
        Ok(true)
    }

    /// The view once the first `count` flips placed have run, those not kept run again from the last kept.
    fn view_after(
        &mut self,
        count: usize,
        step: &impl Fn(&mut Overlay<'v>, &[JitOrder]) -> Result<Vec<JitOrder>, EngineError>,
    ) -> Result<Option<&mut Overlay<'v>>, EngineError> {
        while self.views.len() <= count {
            // The view before any flip is always kept: the last kept is that after as many as one fewer.
            let ran = self.views.len().saturating_sub(1);
            let (Some(last), Some(next)) = (self.views.last(), self.flips.get(ran)) else {
                return Ok(None);
            };
            let mut view = last.clone();
            step(&mut view, std::slice::from_ref(next))?;
            self.views.push(view);
        }
        Ok(self.views.get_mut(count))
    }
}

/// Runs the flips given on a copy of `view` that those before them have run on, as the way `freed` gives out places.
fn stepper<'s, 'a>(
    view: &'s Overlay<'a>,
    market: MarketId,
    freed: Freed,
) -> impl Fn(&mut Overlay<'a>, &[JitOrder]) -> Result<Vec<JitOrder>, EngineError> + 's {
    move |running, flips| match freed {
        Freed::Open | Freed::Reopened => jit::run(running, market, flips),
        Freed::Busy => jit::run_apart(view, running, market, flips),
    }
}

impl VersionSide<'_, '_, '_> {
    fn flips(&self) -> Result<&Flips, EngineError> {
        once(&self.waiting.flips, || {
            let offers = self.offers.all().iter().enumerate();
            let flips: Vec<JitOrder> = offers.clone().filter_map(|(_, o)| o.flip).collect();
            let (contend, frees) = jit::contending(self.view, &flips);
            let alone: Vec<JitOrder> = flips
                .into_iter()
                .filter(|flip| !contend.contains(&flip.pair()))
                .collect();
            let mut contending = Vec::new();
            for (at, offer) in offers {
                if let Some(flip) = offer.flip.filter(|flip| contend.contains(&flip.pair())) {
                    let gives = self.offers.need().gives_whole(&offer.order)?;
                    contending.push((at, gives, flip));
                }
            }
            Ok(Flips {
                contending,
                frees,
                landless: jit::landless(self.view, self.req.market, &alone)?,
            })
        })
    }

    /// The pairs that find no place when the contending `flips` are given theirs in this order: its position and every
    /// probe past it busy, or taken by one before it; and those that find none anyway.
    ///
    /// The call runs the flips in an order of its own. So each of the first, as many as a take may carry, has its place
    /// only when it and all that have theirs before it land in the call's order, and, the places that flips free
    /// open to those turned away too, one turned away has it once a flip given its place later frees one; of the others
    /// as many as leave those theirs, or none.
    fn without_a_place(
        &self,
        flips: &[Contending],
        freed: Freed,
    ) -> Result<BTreeSet<Pair>, EngineError> {
        let flips: Vec<JitOrder> = flips.iter().map(|(_, _, flip)| *flip).collect();
        let market = self.req.market;
        let step = stepper(self.view, market, freed);
        let first = flips.len().min(usize::from(MAX_FLIPS));
        let (first, others) = flips.split_at(first);
        let retried = freed == Freed::Reopened;
        let mut placed = Placed::new(self.view);
        let mut turned_away: Vec<JitOrder> = Vec::new();
        for flip in first {
            if !placed.lands(market, *flip, &step)? {
                turned_away.push(*flip);
                continue;
            }
            // A place that it frees can be one that a flip turned away waits for, and so on.
            let mut again = retried;
            while again {
                again = false;
                let mut still = Vec::new();
                for other in turned_away {
                    if placed.lands(market, other, &step)? {
                        again = true;
                    } else {
                        still.push(other);
                    }
                }
                turned_away = still;
            }
        }
        let mut placed: Vec<JitOrder> = placed.flips;
        if !others.is_empty() {
            let run = |flips: &[JitOrder]| step(&mut self.view.clone(), flips);
            let mut all = placed.clone();
            all.extend(others);
            let mut all = run(&all)?;
            all.sort_by_key(JitOrder::pair);
            let all = run(&all)?;
            let is_placed = |flip: &JitOrder| all.iter().any(|other| other.pair() == flip.pair());
            if placed.iter().all(is_placed) {
                placed = all;
            }
        }
        let placed: BTreeSet<Pair> = placed.iter().map(JitOrder::pair).collect();
        let pairs = flips.iter().map(JitOrder::pair);
        let placeless = pairs.filter(|pair| !placed.contains(pair));
        Ok(placeless
            .chain(self.flips()?.landless.iter().copied())
            .collect())
    }

    /// The ways that the places which flips free are given out in: one, when no flip frees any for another.
    pub(super) fn ways(&self) -> Result<&'static [Freed], EngineError> {
        Ok(if self.flips()?.frees {
            &[Freed::Open, Freed::Reopened, Freed::Busy]
        } else {
            &[Freed::Open]
        })
    }

    /// The waiting pairs whose flip finds no place, however many wait for one, in each order that the places are given
    /// out in: first to those that `picks` carries, the one that gives the taker the most before the others, then to
    /// the rest, so that a pair that gives next to nothing keeps no other from landing, nor does a large one too dear
    /// to be picked; to the one that gives the most, picked or not, since those picked can be too small for the
    /// request; and to the best priced, since the one that gives the most can be dearer than others together.
    pub(super) fn placeless(
        &self,
        picks: &Picks,
        freed: Freed,
    ) -> Result<[BTreeSet<Pair>; 3], EngineError> {
        let contending = &self.flips()?.contending;
        let picked: BTreeSet<usize> = picks.picks.iter().map(|pick| pick.at).collect();
        // Stable: of two alike the better priced.
        let mut picked_first = contending.clone();
        picked_first.sort_by_key(|(at, gives, _)| Reverse((picked.contains(at), *gives)));
        let cell = match freed {
            Freed::Open => &self.waiting.open,
            Freed::Reopened => &self.waiting.reopened,
            Freed::Busy => &self.waiting.busy,
        };
        let [most_first, best_priced_first] = once(cell, || {
            let mut most_first = contending.clone();
            most_first.sort_by_key(|(_, gives, _)| Reverse(*gives));
            Ok([
                self.without_a_place(&most_first, freed)?,
                self.without_a_place(contending, freed)?,
            ])
        })?;
        Ok([
            self.without_a_place(&picked_first, freed)?,
            most_first.clone(),
            best_priced_first.clone(),
        ])
    }
}
