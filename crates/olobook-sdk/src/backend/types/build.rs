//! A build's answer as the backend writes it (BACKEND_API 3.6; TRANSACTIONS 1, 3): its unsigned transactions, which the
//! checks before signing hold to the intent and the bounds the user confirmed (TRANSACTIONS 5), and beside them what
//! the backend says of them: `enforced`, `estimated`, `crosses`, `expectedOrder`, `expectedPair`, `simulation` and
//! `batch`. Those are shown, never trusted: no check reads one, and nothing here has compared one with the transactions.

use alloy_primitives::{Address, U256};
use olobook_core::engine::EstimatedTake;
use olobook_core::protocol::ids::Tick;
use olobook_core::protocol::verify::{TxKind, UnsignedTx};
use serde_json::Value;

use super::take::estimated_take;
use super::{
    BackendView, OrderName, amount_or_null, flag_or_null, or_null, owned, small, small_or_null,
};
use crate::wire::{self, WireError};

/// What the chain enforces of a build's calldata (BACKEND_API 3.6; TRANSACTIONS 1, 2), decoded from it; none where the
/// entry has none, all none for a ladder.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Enforced {
    /// The worst tick a take's entries name, or the tick an order rests at.
    pub limit_tick: Option<Tick>,
    /// The most of the input token spent, in wei.
    pub max_in: Option<U256>,
    /// The least of the output token received, in wei.
    pub min_out: Option<U256>,
    /// The router's deadline, unix seconds.
    pub deadline: Option<u64>,
}

impl Enforced {
    /// `enforced`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            limit_tick: small_or_null(v, "limitTick")?.map(Tick),
            max_in: amount_or_null(v, "maxIn")?,
            min_out: amount_or_null(v, "minOut")?,
            deadline: wire::number_or_null(v, "deadline")?,
        })
    }
}

/// A token of which the wallet holds less than the main can pull (BACKEND_API 3.6 `insufficientBalance`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct InsufficientBalance {
    /// The token; native ETH by the API's address of it (1.2).
    pub token: Address,
    /// What the wallet holds at the view, in wei.
    pub balance: U256,
    /// What the main can pull, in wei.
    pub required: U256,
}

impl InsufficientBalance {
    /// `{ token, balance, required }`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            token: wire::address(v, "token")?,
            balance: wire::amount(v, "balance")?,
            required: wire::amount(v, "required")?,
        })
    }
}

/// A build's simulation (BACKEND_API 3.6; TRANSACTIONS 3, "Simulation"): what its transactions did when all of them ran
/// in order on the state of the view's block. One that failed refuses nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Simulation {
    /// Every transaction succeeded.
    pub ok: bool,
    /// The block they ran at, the view's.
    pub block: u64,
    /// The index in `transactions` of the first that did not succeed; none when all did, or when none was run.
    pub failed: Option<usize>,
    /// That one's reason: `Error(string)`'s text, else the revert data in hex; none without either.
    pub revert_reason: Option<String>,
    /// The gas the main used, for comparing builds and no gas limit; none unless `ok`.
    pub gas_used: Option<u64>,
    /// When not `ok`, each token of which the wallet holds less than the main can pull; empty otherwise.
    pub insufficient_balance: Vec<InsufficientBalance>,
}

impl Simulation {
    /// `simulation`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            ok: wire::flag(v, "ok")?,
            block: wire::number(v, "block")?,
            failed: small_or_null(v, "failed")?,
            revert_reason: wire::text_or_null(v, "revertReason")?,
            gas_used: wire::number_or_null(v, "gasUsed")?,
            insufficient_balance: wire::list(v, "insufficientBalance")?
                .iter()
                .map(InsufficientBalance::read)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// The pair of an amended Flip to Make leg as the main would leave it at the view (BACKEND_API 3.6 `expectedPair`), its
/// fields those of a `pair_updated` of the history (4.4).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExpectedPair {
    /// The pair, `"<clone>:<pairId>"` (4.3).
    pub order_list_id: String,
    /// Its bid leg's tick.
    pub bid_tick: Tick,
    /// Its price (1.2).
    pub bid_price: Option<String>,
    /// What the bid leg would rest, base wei, as the book stores it: 0 for an empty one.
    pub bid_qty: U256,
    /// Its ask leg's tick.
    pub ask_tick: Tick,
    /// Its price.
    pub ask_price: Option<String>,
    /// What the ask leg would rest, likewise.
    pub ask_qty: U256,
}

impl ExpectedPair {
    /// `expectedPair`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            order_list_id: owned(v, "orderListId")?,
            bid_tick: Tick(small(v, "bidTick")?),
            bid_price: wire::text_or_null(v, "bidPrice")?,
            bid_qty: wire::amount(v, "bidQty")?,
            ask_tick: Tick(small(v, "askTick")?),
            ask_price: wire::text_or_null(v, "askPrice")?,
            ask_qty: wire::amount(v, "askQty")?,
        })
    }
}

/// A build's answer (BACKEND_API 3.6).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BuildResponse {
    /// Its view.
    pub view: BackendView,
    /// The transactions, `[approve_reset?, approve?]` for each token the main pulls from the wallet, base first, then
    /// the main: what the checks before signing take (TRANSACTIONS 5), and all they take.
    pub transactions: Vec<UnsignedTx>,
    /// The same transactions as the one EIP-5792 request a client hands to its wallet's `wallet_sendCalls`, as sent.
    /// The SDK neither reads nor signs it (TRANSACTIONS 5, "The whole response first"), so no check has held it to
    /// anything: a client that uses it compares its calls with the `transactions` that passed the checks, and sends one
    /// of the two, never both.
    pub batch: Value,
    /// What the backend says the chain enforces (TRANSACTIONS 1).
    pub enforced: Enforced,
    /// The take on the view, a crossing `LIMIT GTC`'s without its rest; none for a build that takes nothing.
    pub estimated: Option<EstimatedTake>,
    /// Whether a `LIMIT GTC` or a `LIMIT_MAKER` crosses at the view (TRANSACTIONS 3, "Crossing"); none for every other
    /// build.
    pub crosses: Option<bool>,
    /// The order a place would make at the view, no promise: the market's version and the position the backend picked;
    /// none for every other build.
    pub expected_order: Option<OrderName>,
    /// The pair of an amended Flip to Make leg as the main would leave it at the view, no promise either; none for every
    /// other build, and for every one where the API is from before the field.
    pub expected_pair: Option<ExpectedPair>,
    /// The simulation.
    pub simulation: Simulation,
}

fn tx_kind(s: &str) -> Result<TxKind, WireError> {
    match s {
        "approve_reset" => Ok(TxKind::ApproveReset),
        "approve" => Ok(TxKind::Approve),
        "main" => Ok(TxKind::Main),
        // Unlike an answer's other values (1.1), one a client signs is refused when it is unknown (TRANSACTIONS 5: a
        // form its checks do not know).
        _ => Err(WireError {
            field: "kind".into(),
            problem: "not a transaction kind",
        }),
    }
}

fn unsigned(v: &Value) -> Result<UnsignedTx, WireError> {
    let data = alloy_primitives::hex::decode(wire::text(v, "data")?).map_err(|_| WireError {
        field: "data".into(),
        problem: "not hex",
    })?;
    Ok(UnsignedTx {
        kind: tx_kind(wire::text(v, "kind")?)?,
        chain_id: wire::number(v, "chainId")?,
        from: wire::address(v, "from")?,
        to: wire::address(v, "to")?,
        value: wire::amount(v, "value")?,
        data,
    })
}

impl BuildResponse {
    /// A build's body.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            view: BackendView::read(wire::field(v, "view")?)?,
            transactions: wire::list(v, "transactions")?
                .iter()
                .map(unsigned)
                .collect::<Result<_, _>>()?,
            batch: wire::field(v, "batch")?.clone(),
            enforced: Enforced::read(wire::field(v, "enforced")?)?,
            estimated: or_null(wire::field(v, "estimated")?, estimated_take)?,
            crosses: flag_or_null(v, "crosses")?,
            expected_order: or_null(wire::field(v, "expectedOrder")?, OrderName::read)?,
            expected_pair: match v.get("expectedPair") {
                Some(pair) => or_null(pair, ExpectedPair::read)?,
                None => None,
            },
            simulation: Simulation::read(wire::field(v, "simulation")?)?,
        })
    }
}
