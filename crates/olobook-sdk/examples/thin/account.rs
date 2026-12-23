//! Thin mode, an address's account (BACKEND_API 4.3-4.5, 5.1, 5.3, 5.4): `account`, its balances per token (the
//! wallet's, the book's, what it can claim and what its orders lock) and each account's part, the wallet's and each
//! Broker clone's; `openOrders`, each order's remaining amount, the account holding it and its Flip to Make pair;
//! `brokers`, its Broker clones, page after page; `openOrderList`, its live Flip to Make pairs; `history`, its latest
//! history; and `rebates`, its maker rebates in one market.
//!
//! ```text
//! OLO_ADDRESS=0x… cargo run -p olobook-sdk --example thin_account
//! ```
//!
//! Environment: `OLO_ADDRESS` (required: any address), `OLO_API` (default `https://api.limitorder.org`), `OLO_CHAIN`
//! (1, 56, 4663 or 8453; default 1), `OLO_MARKET` (the market of the rebates; default 1).

#![expect(clippy::print_stdout, reason = "an example prints what it reads")]

#[path = "../endpoints/mod.rs"]
mod endpoints;

use alloy_primitives::{Address, U256};
use endpoints::Error;
use olobook_core::protocol::ids::MarketId;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::backend::types::{
    Anchored, Broker, BrokerPage, HistoryEvent, HistoryQuery, MarketScope, Order, OrderPage,
};

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let api = BackendSource::new(
        endpoints::url("OLO_API", "https://api.limitorder.org")?,
        chain.to_string(),
    )?;
    let address: Address = endpoints::var("OLO_ADDRESS")
        .ok_or("set OLO_ADDRESS")?
        .parse()?;
    let market = MarketId(
        endpoints::var("OLO_MARKET")
            .unwrap_or_else(|| "1".to_owned())
            .parse()?,
    );
    run(&api, address, market).await
}

/// An amount, or `-` where there is none.
fn shown(amount: Option<U256>) -> String {
    amount.map_or_else(|| "-".to_owned(), |a| a.to_string())
}

/// An order's line: what still rests of it (`origQty − executedQty`, BACKEND_API 4.3), the account holding it, and its
/// Flip to Make pair when it is a leg of one.
fn order_line(o: &Order) -> String {
    let rests = o.orig_qty.and_then(|q| q.checked_sub(o.executed_qty));
    let pair = o
        .order_list_id
        .as_ref()
        .map_or_else(String::new, |p| format!(", leg of Flip to Make pair {p}"));
    let pending = if o.flip_pending {
        ", a flip would claim its fill now"
    } else {
        ""
    };
    format!(
        "market {} {:?} {} of {} base wei resting at {} (tick {}), {} filled, {:?}, held by {}{pair}{pending}",
        o.market_id,
        o.side,
        shown(rests),
        shown(o.orig_qty),
        o.price.as_deref().unwrap_or("-"),
        o.tick,
        o.executed_qty,
        o.status,
        o.maker
    )
}

/// A history row's kind and what it moved, in short.
fn event_line(event: &HistoryEvent) -> String {
    match event {
        HistoryEvent::Fill { order, base, .. } => {
            format!("fill {:?} {} base wei", order.side, shown(*base))
        }
        HistoryEvent::Claim {
            order, base, quote, ..
        } => format!(
            "claim {:?}, {} base wei and {} quote wei received",
            order.side,
            shown(*base),
            shown(*quote)
        ),
        HistoryEvent::Cancel { order, .. } => format!("cancel {:?}", order.side),
        HistoryEvent::Market { side, base, .. } => {
            format!("market order {side:?} {} base wei", shown(*base))
        }
        HistoryEvent::Swap(swap) => format!("swap of {} takes", swap.takes.len()),
        HistoryEvent::Flip(flip) => format!(
            "flip of {} adding {} base wei",
            flip.order_list_id, flip.quantity
        ),
        HistoryEvent::BatchSettle(settle) => format!(
            "batch settle of slot {}, {} orders",
            settle
                .order
                .slot
                .map_or_else(|| "-".to_owned(), |s| s.0.to_string()),
            settle.orders
        ),
        HistoryEvent::Pair { change, pair, .. } => {
            format!("Flip to Make pair {} {change:?}", pair.order_list_id)
        }
        HistoryEvent::Other(kind) => format!("{kind} (a kind this version does not know)"),
        // A kind a later version of the SDK reads.
        _ => "another kind".to_owned(),
    }
}

/// Shows the address's balances, each with each account's part.
async fn balances(api: &BackendSource, address: Address) -> Result<(), Error> {
    let account = api.account(address, &[], None).await?;
    println!("{address} at block {}", account.view.block);
    for b in &account.value.balances {
        println!(
            "  {:<8} wallet {:>26}  book {:>26}  claimable {:>22}  locked {:>22}",
            b.symbol.as_deref().unwrap_or("-"),
            shown(b.wallet.map(|w: Anchored| w.amount)),
            shown(b.book),
            b.claimable,
            b.locked
        );
        for part in &b.accounts {
            println!(
                "    {} book {:>26}  claimable {:>22}",
                part.address,
                shown(part.book),
                part.claimable
            );
        }
    }
    Ok(())
}

/// The address's Broker clones from `page` on: the page after the one read is the one `after` its `next`, until a page
/// has none.
pub(crate) async fn clones(
    api: &BackendSource,
    address: Address,
    mut page: BrokerPage,
) -> Result<Vec<Broker>, Error> {
    let mut clones = Vec::new();
    loop {
        let read = api.brokers(address, page, None).await?.value;
        clones.extend(read.brokers);
        if read.next.is_none() {
            return Ok(clones);
        }
        page.after = read.next;
    }
}

/// Shows the address's open orders (the first 100) and its Broker clones.
async fn orders_and_clones(api: &BackendSource, address: Address) -> Result<(), Error> {
    let open = api.open_orders(address, OrderPage::default(), None).await?;
    println!(
        "{} open orders as of block {}",
        open.orders.len(),
        open.as_of_block
    );
    for o in &open.orders {
        println!("  {}", order_line(o));
    }
    let clones = clones(api, address, BrokerPage::default()).await?;
    println!("{} Broker clones", clones.len());
    for b in &clones {
        println!(
            "  {} {}, {} delegates, flip strategy {}",
            b.clone,
            if b.paused { "paused" } else { "active" },
            b.delegates.len(),
            b.strategy
                .map_or_else(|| "none".to_owned(), |s| s.address.to_string())
        );
    }
    Ok(())
}

/// Shows the address's live Flip to Make pairs, their legs and the orders a flip would add now.
async fn pairs(api: &BackendSource, address: Address) -> Result<(), Error> {
    let pairs = api.open_order_list(address, None, None).await?.value;
    println!(
        "{} Flip to Make pairs as of block {}",
        pairs.order_lists.len(),
        pairs.as_of_block
    );
    for p in &pairs.order_lists {
        println!(
            "  {} market {}: bid at {} (tick {}), ask at {} (tick {}), {} round trips",
            p.order_list_id,
            p.market_id,
            p.bid_price.as_deref().unwrap_or("-"),
            p.bid_tick,
            p.ask_price.as_deref().unwrap_or("-"),
            p.ask_tick,
            p.round_trips
        );
        for leg in &p.orders {
            println!(
                "    {}, {} stored",
                order_line(&leg.order),
                shown(leg.stored_qty)
            );
        }
        for jit in &p.pending {
            println!(
                "    a flip would add {:?} {} base wei at {} (tick {})",
                jit.side,
                jit.quantity,
                jit.price.as_deref().unwrap_or("-"),
                jit.tick
            );
        }
    }
    Ok(())
}

/// Shows the address's five latest history rows.
async fn history(api: &BackendSource, address: Address) -> Result<(), Error> {
    let latest = HistoryQuery {
        limit: Some(5),
        ..HistoryQuery::default()
    };
    let history = api.history(address, latest, None).await?.value;
    println!("latest history as of block {}", history.as_of_block);
    for row in &history.rows {
        println!("  {} at {}: {}", row.id, row.time, event_line(&row.event));
    }
    Ok(())
}

/// Shows the address's maker rebates in `market`: the last 24 hours, its open orders, and what was paid and is owed.
async fn rebates(api: &BackendSource, address: Address, market: MarketId) -> Result<(), Error> {
    let rebates = api
        .rebates(address, MarketScope::Market(market), None, None, None)
        .await?;
    println!(
        "market #{market}: maker rebates as of block {}",
        rebates.as_of_block
    );
    if rebates.covered_24h {
        println!(
            "  last 24 hours: {} quote wei, APR {}",
            shown(rebates.rebate_24h),
            rebates.apr.as_deref().unwrap_or("-")
        );
    } else {
        println!(
            "  last 24 hours not covered: {}",
            rebates.uncovered_reason.as_deref().unwrap_or("-")
        );
    }
    println!(
        "  {} open orders worth {} quote wei; {} quote wei paid, {} owed now; {} unclaimed and {} settled rows",
        rebates.open_orders,
        rebates.open_value,
        shown(rebates.lifetime.paid),
        rebates.lifetime.unclaimed,
        rebates.unclaimed.as_ref().map_or(0, Vec::len),
        rebates.rows.len()
    );
    Ok(())
}

/// Shows the address's balances, its open orders (the first 100), its Broker clones and Flip to Make pairs, its five
/// latest history rows, and its maker rebates in `market`.
pub(crate) async fn run(
    api: &BackendSource,
    address: Address,
    market: MarketId,
) -> Result<(), Error> {
    balances(api, address).await?;
    orders_and_clones(api, address).await?;
    pairs(api, address).await?;
    history(api, address).await?;
    rebates(api, address, market).await
}
