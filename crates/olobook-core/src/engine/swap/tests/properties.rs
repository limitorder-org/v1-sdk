//! What holds of every swap built, on books of any shape (`engine::fixtures::books`), when its caller writes other
//! amounts over the call's (BACKEND_API 3.7, "Changing the amounts at run time"): the calldata itself is changed, read
//! back and replayed by the router (OLO_ROUTER).

use alloy_primitives::U512;
use proptest::prelude::*;

use super::*;
use crate::engine::book::{SideFilter, side};
use crate::engine::fixtures::books::{Book, books_with_collisions, elsewhere, past_an_order};
use crate::engine::router::SwapOutcome;
use crate::engine::walk::TakeOutcome;
use crate::protocol::calls::{Target, decode_call, encode_call};
use crate::protocol::grid::{price, quote_up};

/// The plan's calldata with the word at its offset written over, run on the view.
fn patched(
    chain: &Chain,
    plan: &SwapPlan,
    amount_in: U256,
    min_out: U256,
) -> Result<SwapOutcome, RouterRefusal> {
    // Native ETH is sent with the call: the value is the input's (BACKEND_API 3.7).
    let value = if plan.build.value.is_zero() {
        U256::ZERO
    } else {
        amount_in
    };
    let mut data = encode_call(&plan.build.main).unwrap();
    let word: U256 = min_out << 128 | amount_in;
    let at = plan.amounts_offset;
    data[at..at + 32].copy_from_slice(&word.to_be_bytes::<32>());
    let Call::Router(call) = decode_call(Target::Router, &data).unwrap() else {
        panic!("a router call")
    };
    let router = RouterContext {
        router: ROUTER,
        book: book(),
        weth: Some(BASE),
        weth_address: Some(base_token()),
        sender: alice(),
        value,
        now: chain.state.book().cursor().time,
    };
    replay(&mut Overlay::new(&chain.state), &call, &router)
}

/// A swap of either token for a share of the side's depth, in 1/10,000.
#[derive(Clone, Copy, Debug)]
struct Asked {
    buy: bool,
    share: u64,
    /// Or what a few of the best orders hold, and a little more.
    past: Option<(usize, u64)>,
    max_flips: Option<u8>,
    slippage_bps: u32,
    gas: Option<(u64, u64)>,
    /// Native ETH for the market's base, the router's WETH.
    native: bool,
}

fn asked() -> impl Strategy<Value = Asked> {
    let share = prop_oneof![1u64..100, 100u64..10_500];
    let slippage = prop::sample::select(vec![0u32, 10, 50, 5_000, 10_000]);
    let gas = prop::option::weighted(0.9, (0u32..12).prop_map(|e| (10u64.pow(e), 100_000)));
    let max_flips = prop::option::of(0u8..4);
    let ways = (any::<bool>(), any::<bool>());
    let amount = (share, past_an_order());
    (ways, amount, max_flips, slippage, gas).prop_map(
        |((buy, native), (share, past), max_flips, slippage_bps, gas)| Asked {
            buy,
            share,
            past,
            max_flips,
            slippage_bps,
            gas,
            native,
        },
    )
}

/// Whether `left` of a swap's input is dust (BACKEND_API 3.7, TRANSACTIONS 3): less than one unit of an order the take
/// fills, used up or not, or of one that rests in its version, at a price at most twice as bad as the take's average.
fn is_dust(view: &Overlay<'_>, plan: &SwapPlan, take: &TakeOutcome, left: U256) -> bool {
    let buy = plan.side == Side::Buy;
    let version = (plan.market, plan.version);
    let fee = u(view.state().book().version(version).unwrap().fee_ppm.into());
    let unit = |q: u8| u(10).pow(u(q.into()));
    // What a unit of 10^q at a tick takes of the input: base, or its quote and its fee, each rounded up.
    let costs = |q: u8, tick: Tick| {
        if !buy {
            return unit(q);
        }
        let quote = quote_up(unit(q), tick).unwrap();
        quote + (quote * fee).div_ceil(u(1_000_000))
    };
    let price = |tick: Tick| {
        let p = price(tick);
        U512::from(p.mantissa) * U512::from(10u8).pow(U512::from(p.decade))
    };
    let fills = &take.fills;
    let (mut quote, mut base) = (U512::ZERO, U512::ZERO);
    for fill in fills {
        let filled = U512::from(fill.units) * U512::from(unit(fill.q));
        quote += filled * price(fill.tick);
        base += filled;
    }
    let tells = |tick: Tick| {
        if buy {
            price(tick) * base <= quote * U512::from(2u8)
        } else {
            price(tick) * base * U512::from(2u8) >= quote
        }
    };
    let resting = SideFilter {
        version: Some(plan.version),
        resting: true,
        crossing: false,
    };
    let open = side(view, plan.market, !buy, resting);
    let open = open.iter().map(|order| (order.order.q, order.order.tick));
    let filled = fills.iter().map(|fill| (fill.q, fill.tick));
    filled
        .chain(open)
        .any(|(q, tick)| tells(tick) && left < costs(q, tick))
}

/// Whether no amount is found that a refused swap can be sent with: each of the few tried, what the best take of the
/// one before spends, is refused in its turn. That takes a take of the whole amount, so an order: with none on offer
/// there is nothing to try.
fn none_is_found(view: &Overlay<'_>, req: &SwapRequest, members: &[Member]) -> bool {
    let mut amount_in = req.amount_in;
    for tried in 0..=HINTS {
        match best_take(view, &SwapRequest { amount_in, ..*req }, members) {
            Ok(best) if best.take.complete => return false,
            Ok(best) => (amount_in, _) = best.take.amounts(),
            Err(_) => return tried > 0,
        }
    }
    true
}

/// Whether no market of a refused swap has an order for it.
fn none_is_on_offer(view: &Overlay<'_>, req: &SwapRequest, members: &[Member]) -> bool {
    let nothing = EngineError::InsufficientDepth {
        max_amount_in: Some(U256::ZERO),
    };
    matches!(best_take(view, req, members), Err(BuildError::Engine(e)) if e == nothing)
}

/// Runs the plan at the amounts it was built with, and at the most it fills and past it.
fn as_planned(chain: &Chain, plan: &SwapPlan, built: U256) -> Result<SwapOutcome, TestCaseError> {
    let least = plan.build.enforced.min_out.unwrap();
    let out = patched(chain, plan, built, least).unwrap();
    prop_assert_eq!(out.charged + plan.unspent, built);
    let view = Overlay::new(&chain.state);
    let dust = plan.unspent.is_zero() || is_dust(&view, plan, &out.takes[0], plan.unspent);
    prop_assert!(dust, "{} unspent", plan.unspent);
    prop_assert_eq!(out.received, plan.amount_out);
    let estimated = plan.build.estimated.as_ref().unwrap();
    let taken = (plan.market, plan.side == Side::Buy);
    let ran = EstimatedTake::of(&view, taken, &out.takes[0], None).unwrap();
    // What the call does on the view, beside the flips and the gas its plan counts.
    let expected = EstimatedTake {
        flips: estimated.flips.clone(),
        gas: estimated.gas,
        ..ran
    };
    prop_assert_eq!(&expected, estimated);
    prop_assert_eq!(
        (estimated.amount_in, estimated.amount_out),
        (out.charged, plan.amount_out)
    );
    let most = plan.max_amount_in;
    prop_assert!(most >= built);
    // A call holds 2^112 − 1 at most, which a bid at no price can be for.
    let amounts = [most, most + u(1), most * u(2)];
    for amount_in in amounts.into_iter().filter(|a| *a <= MAX_AMOUNT) {
        let all = patched(chain, plan, amount_in, U256::ZERO).unwrap();
        // Every order filled, and no more spent: all of it, but for the dust of an amount no larger than was built.
        prop_assert!(all.charged == most || (most == built && all.charged <= built));
    }
    Ok(out)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Spec: BACKEND_API 3.7 ("What the chain holds the changed call to": it spends at most the new `amountIn` and
    /// gives at least the new least output or reverts; every order it fills is at `enforced.limitTick` or better; a
    /// smaller amount fills the best-priced of the same orders; a larger one up to `maxAmountIn`, past which the rest
    /// is not spent; "All of it, or a refusal": `maxAmountIn` of a refusal fills)
    #[test]
    fn a_swap_stays_within_its_bounds_at_any_amount(
        book in books_with_collisions(),
        asked in asked(),
        (down, up) in (1u64..10_000, 1u64..10_000),
    ) {
        let chain = book.chain();
        let view = Overlay::new(&chain.state);
        let base = match asked.past {
            Some((first, more)) => book.best(asked.buy, first) + more,
            None => book.depth(asked.buy) / 10_000 * asked.share + asked.share,
        };
        // About the worked market's price, 2.345 quote a base.
        let quote = base / 1_000 * 2_345 + asked.share;
        let (token_in, amount) = if asked.buy { (QUOTE, quote) } else { (BASE, base) };
        let req = SwapRequest {
            max_flips: asked.max_flips,
            slippage_bps: asked.slippage_bps,
            native_in: asked.native && !asked.buy,
            native_out: asked.native && asked.buy,
            ..swap(token_in, amount)
        };
        let context = BuildContext {
            weth: Some(BASE),
            ..ctx(asked.gas)
        };
        let plan = match plan(&view, &req, &context) {
            Ok(plan) => plan,
            Err(BuildError::Engine(EngineError::InsufficientDepth { max_amount_in: most })) => {
                let members = members(&view, &req, &context).unwrap();
                let filled = match most {
                    None => none_is_found(&view, &req, &members),
                    Some(U256::ZERO) => none_is_on_offer(&view, &req, &members),
                    Some(amount_in) => {
                        prop_assert!(amount_in < req.amount_in);
                        super::plan(&view, &SwapRequest { amount_in, ..req }, &context).is_ok()
                    }
                };
                prop_assert!(filled, "{most:?}");
                return Ok(());
            }
            Err(BuildError::Engine(EngineError::BelowUnit | EngineError::Refused(_))) => {
                return Ok(());
            }
            Err(e) => panic!("{e:?}"),
        };
        let (built, enforced) = (req.amount_in, plan.build.enforced);
        let (least, limit) = (enforced.min_out.unwrap(), enforced.limit_tick.unwrap());
        let whole = as_planned(&chain, &plan, built)?;

        let smaller = (built * u(down) / u(10_000)).max(u(1));
        let larger = built + (plan.max_amount_in - built) * u(up) / u(10_000);
        for amount_in in [built, smaller, larger, plan.max_amount_in] {
            // The least output scaled as the document has a caller do, rounded up.
            let min_out = (least * amount_in).div_ceil(built);
            match patched(&chain, &plan, amount_in, min_out) {
                Ok(out) => {
                    prop_assert!(out.charged <= amount_in && out.received >= min_out);
                    let mut fills = out.takes[0].fills.iter();
                    let within = |t: Tick| if asked.buy { t <= limit } else { t >= limit };
                    prop_assert!(fills.all(|f| within(f.tick)));
                }
                Err(RouterRefusal::InsufficientOutput { .. } | RouterRefusal::Take { .. }) => {
                    prop_assert!(amount_in != built);
                }
                Err(e) => panic!("{e:?}"),
            }
        }
        // A smaller amount fills the first of the same orders and the next in part, unless one of them has a unit too
        // large for it; then it does no worse a unit of input than the whole, but for the wei that each of its quote
        // and its fee rounds. An order not worth its gas is listed behind, and may take the whole's dust at a better
        // price than the orders before it: then the two do not compare.
        let whole_fills = &whole.takes[0].fills;
        let best_first = whole_fills.is_sorted_by(|a, b| {
            if asked.buy { a.tick <= b.tick } else { a.tick >= b.tick }
        });
        if best_first
            && let Ok(less) = patched(&chain, &plan, smaller, U256::ZERO)
            && let Some((last, before)) = less.takes[0].fills.split_last()
            && whole_fills.starts_with(before)
            && whole_fills.get(before.len()).is_some_and(|next| next.order == last.order)
        {
            let of_two_wei = u(2) * if asked.buy { whole.received } else { whole.charged };
            let ours = less.received * whole.charged + of_two_wei;
            prop_assert!(ours >= whole.received * less.charged);
        }
    }
}

/// The chain of `book`, and beside its market two more of the tokens: market 2, of the same base and quote, and market
/// 3, the other way round, with `orders` on the side that a swap of the base, or for a buy of the quote, takes.
fn with_other_markets(book: &Book, buy: bool, orders: &[(bool, u32, u64)]) -> Chain {
    let mut chain = book.chain();
    list(&mut chain, 2, 50, false);
    list(&mut chain, 3, 300, true);
    // 1 / 2.345, where a sale of the first's base buys and a buy sells.
    let turned_price = crate::protocol::grid::tick_at(426_440, -6).unwrap().0;
    for (pos, (turned, behind, amount)) in (1u32..).zip(orders) {
        let is_bid = buy == *turned;
        let best = match (turned, is_bid) {
            (true, _) => turned_price,
            (false, true) => BID,
            (false, false) => ASK,
        };
        let tick = if is_bid { best - behind } else { best + behind };
        let market = if *turned { 3 } else { 2 };
        // The furthest are worth a wei of quote at least.
        let amount = if *behind < 6_000_000 {
            *amount
        } else {
            amount.max(&1_000_000_000).to_owned()
        };
        rest_in(&mut chain, market, (tick, is_bid), u(amount), pos);
    }
    chain
}

/// What `left` of a take's input gives at the best price it fills, at most: the roundings of two takes with it.
fn worth_at_best(take: &TakeQuote, left: U256) -> U256 {
    let ticks = take.outcome.fills.iter().map(|fill| fill.tick);
    if take.params.buy_base {
        crate::protocol::grid::base_within(left + u(4), ticks.min().unwrap()).unwrap() + u(1)
    } else {
        quote_up(left, ticks.max().unwrap()).unwrap() + u(4)
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Spec: BACKEND_API 3.7 ("Which market", "All of it, or a refusal"); TRANSACTIONS 3 ("Swaps", "The market";
    /// "Better"): without gas, no take of any market gives more for as little, and one that spends the whole input and
    /// gives more than a refusal's is taken; a swap of what a refusal says is not refused for depth, and gives at least
    /// what the take refused did
    #[test]
    fn a_refusals_amount_is_swapped_for_no_less(
        book in books_with_collisions(),
        orders in elsewhere(),
        asked in asked(),
    ) {
        let chain = with_other_markets(&book, asked.buy, &orders);
        let view = Overlay::new(&chain.state);
        let more: u64 = orders.iter().map(|(_, _, amount)| amount).sum();
        let base = match asked.past {
            Some((first, more)) => book.best(asked.buy, first) + more,
            None => (book.depth(asked.buy) + more) / 10_000 * asked.share + asked.share,
        };
        let quote = base / 1_000 * 2_345 + asked.share;
        let (token_in, amount) = if asked.buy { (QUOTE, quote) } else { (BASE, base) };
        let req = SwapRequest {
            max_flips: asked.max_flips,
            slippage_bps: asked.slippage_bps,
            ..swap(token_in, amount)
        };
        // Market 3's quote is the base token, whose gas is not priced.
        let context = ctx(asked.gas);
        let members = members(&view, &req, &context).unwrap();
        let Ok(best) = best_take(&view, &req, &members) else {
            return Ok(());
        };
        let (paid, gives) = best.take.amounts();
        if asked.gas.is_none() {
            for member in &members {
                let whole = take_request(&req, *member);
                let Ok(take) = quote_version(&view, &whole, member.version) else {
                    continue;
                };
                let (pays, other) = take.amounts();
                // One that gives more spends more, and gives less for it than one that spends it all, dust aside.
                let worse = best.take.complete && pays > paid && other * paid <= gives * pays;
                let ok = other <= gives || worse;
                prop_assert!(ok, "{other} for {pays}, and {gives} for {paid}");
            }
        }
        let planned = plan(&view, &req, &context);
        if best.take.complete {
            let short = matches!(
                planned,
                Err(BuildError::Engine(EngineError::InsufficientDepth { .. }))
            );
            prop_assert!(!short);
            return Ok(());
        }
        let Err(BuildError::Engine(EngineError::InsufficientDepth { max_amount_in })) = planned else {
            return Err(TestCaseError::fail(format!("{planned:?}")));
        };
        let Some(max_amount_in) = max_amount_in else {
            prop_assert!(none_is_found(&view, &req, &members));
            return Ok(());
        };
        // An order was filled, so some amount can be.
        prop_assert!(!max_amount_in.is_zero() && max_amount_in <= paid);
        let again = SwapRequest { amount_in: max_amount_in, ..req };
        let whole = plan(&view, &again, &context);
        prop_assert!(whole.is_ok(), "{:?} {:?}", max_amount_in, whole);
        let whole = whole.unwrap();
        if max_amount_in < paid {
            // Another take is the best of what that one spends, and is short in its turn: rare, and it is less.
            return Ok(());
        }
        // Two things keep it from giving as much. What was filled past a coarse order's last unit can be dust to this
        // amount: it is left, and is worth no more than at the best price there is. And a take that gives less for less
        // gas can be the better: with no gas price, one without flips that gives less than 5 bps less.
        let left = whole.unspent;
        let ran = patched(&chain, &whole, max_amount_in, U256::ZERO).unwrap();
        prop_assert!(left.is_zero() || is_dust(&view, &whole, &ran.takes[0], left));
        let worth = if left.is_zero() {
            U256::ZERO
        } else {
            worth_at_best(&best.take, left)
        };
        let enough = whole.amount_out + worth >= gives;
        // The take chosen, before what it leaves goes to a backup.
        let chosen = best_take(&view, &again, &members).unwrap().take;
        let for_gas = chosen.gas < best.take.gas
            && (asked.gas.is_some() || whole.amount_out * u(10_005) >= gives * u(10_000));
        prop_assert!(enough || for_gas, "{} and {worth}, of {gives}", whole.amount_out);
    }
}
