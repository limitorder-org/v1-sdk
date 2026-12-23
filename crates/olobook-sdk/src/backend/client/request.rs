//! What a quote and a build ask (BACKEND_API 1.1, 1.2, 3.4, 3.6): `GET quote`'s parameters from a [`QuoteQuery`], and a
//! build's endpoint and body from the user's intent and the bounds they confirmed. A body carries what the user gave
//! and nothing else: a field without a value is left out, and one the request does not read is sent all the same, so
//! that the backend refuses it and never builds as if it had not been given (TRANSACTIONS 1). `funding` and `approval`
//! alone are values every intent has, so only the bodies that read them carry them: an amend's and a ladder's have no
//! `approval`, and theirs is `exact` whatever the intent says.

use alloy_primitives::{Address, U256};
use olobook_core::protocol::intent::{
    Action, Amount, ApprovalMode, ConfirmedBounds, Funding, Intent, LadderOrder, OrderRef,
    OrderType, Release, Side, TimeInForce,
};
use serde_json::{Map, Value, json};

use super::SDK_VERSION;
use crate::backend::types::QuoteQuery;
use crate::wire;

/// A build's body in the making.
#[derive(Default)]
struct Body(Map<String, Value>);

impl Body {
    /// `name` as `value`.
    fn set(&mut self, name: &str, value: impl Into<Value>) {
        self.0.insert(name.to_owned(), value.into());
    }

    /// `name` as `value`, left out without one.
    fn set_some(&mut self, name: &str, value: Option<impl Into<Value>>) {
        if let Some(value) = value {
            self.set(name, value);
        }
    }
}

fn side(s: Side) -> &'static str {
    match s {
        Side::Buy => "BUY",
        Side::Sell => "SELL",
    }
}

fn funding(f: Funding) -> &'static str {
    match f {
        Funding::Wallet => "wallet",
        Funding::BookOnly => "book_only",
        Funding::BookThenWallet => "book_then_wallet",
    }
}

fn time_in_force(t: TimeInForce) -> &'static str {
    match t {
        TimeInForce::Gtc => "GTC",
        TimeInForce::Ioc => "IOC",
        TimeInForce::Fok => "FOK",
    }
}

/// An amount's parameter and value (3.2).
fn amount(a: Amount) -> (&'static str, String) {
    match a {
        Amount::Quantity(x) => ("quantity", wire::write_amount(x)),
        Amount::QuoteOrderQty(q) => ("quoteOrderQty", wire::write_amount(q)),
    }
}

/// `GET quote`'s parameters (BACKEND_API 3.4), those without a value left out for the backend's default.
pub(super) fn quote_query(query: &QuoteQuery) -> Vec<(&'static str, String)> {
    let mut q = vec![
        ("marketId", query.market.0.to_string()),
        ("side", side(query.side).to_owned()),
        amount(query.amount),
        ("funding", funding(query.funding).to_owned()),
    ];
    q.extend(
        query
            .time_in_force
            .map(|t| ("timeInForce", time_in_force(t).to_owned())),
    );
    q.extend(query.slippage_bps.map(|b| ("slippageBps", b.to_string())));
    q.extend(query.max_flips.map(|n| ("maxFlips", n.to_string())));
    if let Some(m) = query.maker {
        q.push(("from", wire::write_address(m.from)));
        q.extend(m.via.map(|via| ("via", wire::write_address(via))));
    }
    q
}

/// An order's name as a body writes it (1.2, "An order's name"): the fields its kind does not have left out.
fn order_name(order: OrderRef) -> Value {
    match order {
        OrderRef::Pool { version, pos } => {
            json!({ "kind": "pool", "version": version.0, "pos": pos.0 })
        }
        OrderRef::Batch {
            version,
            slot,
            index,
        } => json!({ "kind": "batch", "version": version.0, "slot": slot.0, "index": index }),
        OrderRef::Slot { version, slot } => {
            json!({ "kind": "slot", "version": version.0, "slot": slot.0 })
        }
    }
}

/// `approval` as the user chose it.
fn approval(mode: ApprovalMode) -> &'static str {
    match mode {
        ApprovalMode::Exact => "exact",
        ApprovalMode::Unlimited => "unlimited",
    }
}

/// What every body carries of an intent: who asks, through which clone, the SDK's version, and what the user named that
/// only some requests read, the release and the router rows' four fields (3.6), and every bound they confirmed.
fn common(intent: &Intent, bounds: &ConfirmedBounds) -> Body {
    let mut b = Body::default();
    b.set("from", wire::write_address(intent.from));
    b.set("sdkVersion", SDK_VERSION);
    b.set_some("via", intent.via.map(wire::write_address));
    b.set_some(
        "release",
        intent.release.map(|r| match r {
            Release::Book => "book",
            Release::Wallet => "wallet",
        }),
    );
    b.set_some("recipient", intent.recipient.map(wire::write_address));
    b.set_some("maxFlips", intent.max_flips);
    b.set_some("nativeIn", intent.native_in.then_some(true));
    b.set_some("nativeOut", intent.native_out.then_some(true));
    b.set_some("limitTick", bounds.limit_tick.map(|t| t.0));
    b.set_some("maxIn", bounds.max_in.map(wire::write_amount));
    b.set_some("minOut", bounds.min_out.map(wire::write_amount));
    b.set_some("maxExtraOut", bounds.max_extra_out.map(wire::write_amount));
    b.set_some("maxUnspent", bounds.max_unspent.map(wire::write_amount));
    b.set_some("maxUnsold", bounds.max_unsold.map(wire::write_amount));
    b.set_some("version", bounds.version.map(|v| v.0));
    b.set_some("deadline", bounds.deadline);
    b
}

/// A ladder's order at an index (3.6 "A ladder's"), or null for none.
fn ladder_order(order: Option<LadderOrder>) -> Value {
    order.map_or(Value::Null, |o| {
        let side = side(if o.is_bid { Side::Buy } else { Side::Sell });
        json!({ "side": side, "tick": o.tick.0, "quantity": wire::write_amount(o.amount) })
    })
}

/// A deposit's or a withdrawal's token and amount: an account is per token, so its body names no market.
fn account(b: &mut Body, token: Address, amount: U256) {
    b.set("token", wire::write_address(token));
    b.set("amount", wire::write_amount(amount));
}

/// The endpoint and body of a build for an intent under the bounds the user confirmed (BACKEND_API 3.6).
pub fn build_request(intent: &Intent, bounds: &ConfirmedBounds) -> (&'static str, Value) {
    let mut b = common(intent, bounds);
    if !matches!(
        intent.action,
        Action::Deposit { .. } | Action::Withdraw { .. }
    ) {
        b.set("marketId", intent.market.0);
    }
    let endpoint = match intent.action {
        Action::Order {
            side: s,
            order_type,
            time_in_force: tif,
            amount: a,
        } => {
            b.set("side", side(s));
            b.set(
                "type",
                match order_type {
                    OrderType::Market => "MARKET",
                    OrderType::Limit => "LIMIT",
                    OrderType::LimitMaker => "LIMIT_MAKER",
                },
            );
            b.set_some("timeInForce", tif.map(time_in_force));
            let (name, value) = amount(a);
            b.set(name, value);
            b.set("funding", funding(intent.funding));
            b.set("approval", approval(intent.approval));
            "order/build"
        }
        Action::Amend {
            order,
            new_tick,
            new_quantity,
        } => {
            b.set("order", order_name(order));
            b.set("tick", new_tick.0);
            b.set("quantity", wire::write_amount(new_quantity));
            b.set("funding", funding(intent.funding));
            "order/amend/build"
        }
        Action::Cancel { order } => {
            b.set("order", order_name(order));
            "order/cancel/build"
        }
        Action::Claim { order } => {
            b.set("order", order_name(order));
            "order/claim/build"
        }
        Action::Ladder { slot, orders, mask } => {
            b.set("slot", slot.0);
            b.set("orders", orders.map(ladder_order).to_vec());
            b.set_some("mask", mask);
            b.set("funding", funding(intent.funding));
            "ladder/build"
        }
        Action::Deposit { token, amount } => {
            account(&mut b, token, amount);
            b.set("approval", approval(intent.approval));
            "account/deposit/build"
        }
        Action::Withdraw { token, amount } => {
            account(&mut b, token, amount);
            "account/withdraw/build"
        }
    };
    (endpoint, Value::Object(b.0))
}
