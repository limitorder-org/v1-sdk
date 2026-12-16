//! Each checked account's flows in each token over a block (SYNC.md 5.4, "Account reconciliation"): the gross flow G
//! of the account's own book calls (EVENTS.md 7.4's callers), the external flow X the epilogue attributed to it
//! (EVENTS.md 7.3, 7.4), whether X is determined, and whether a call outside SYNC.md 5.4's table was seen. The checked
//! accounts are the registered clones (with the Broker source) and the router (with the Router source). A sum is kept
//! as its two sides, so the check `A1 − A0 = G + X` is `A1 + G.out + X.out = A0 + G.in + X.in`, exact and unsigned.

use alloy_primitives::{Address, U256};
use std::collections::BTreeMap;

use crate::protocol::error::ArithmeticError;
use crate::protocol::events::{Flash, Withdraw};
use crate::protocol::grid::quote_up;
use crate::protocol::ids::{MarketId, Ordinal, TokenId};
use crate::state::apply::context::{EventOut, LogAt, NewOrder};
use crate::state::deployment::DeploymentState;
use crate::state::error::{ApplyError, LogRef};
use crate::state::rows::{HistoryRows, TransferDirection};

/// One account's flows in one token (SYNC.md 5.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flow {
    /// G's credits: what the account's own calls pay it.
    pub gross_in: U256,
    /// G's debits: what its own calls take from it.
    pub gross_out: U256,
    /// X's inflow: pulled from wallets into its account.
    pub external_in: U256,
    /// X's outflow: pushed from its account to wallets.
    pub external_out: U256,
    /// X is not determined (`skipped_unknown`): a clone's broker transfer of the token not attributed, or a router
    /// take with unknown flows whose input or output is the token.
    pub unknown: bool,
    /// A call SYNC.md 5.4's table does not cover (`skipped_unexpected`): a Flash the account borrowed.
    pub unexpected: bool,
}

impl Flow {
    /// Adds another window's flows: a batch's are the sums of its blocks'.
    pub fn add(&mut self, other: &Self) -> Result<(), ArithmeticError> {
        let sum = |a: U256, b: U256| a.checked_add(b).ok_or(ArithmeticError { op: "a flow sum" });
        self.gross_in = sum(self.gross_in, other.gross_in)?;
        self.gross_out = sum(self.gross_out, other.gross_out)?;
        self.external_in = sum(self.external_in, other.external_in)?;
        self.external_out = sum(self.external_out, other.external_out)?;
        self.unknown |= other.unknown;
        self.unexpected |= other.unexpected;
        Ok(())
    }
}

/// Flows by account and token.
pub type Flows = BTreeMap<(Address, TokenId), Flow>;

/// Which of a flow's four sums an amount goes to.
#[derive(Clone, Copy)]
enum Sum {
    GrossIn,
    GrossOut,
    ExternalIn,
    ExternalOut,
}

/// Adds `amount` to one sum of `(account, token)`'s flow.
fn add(
    flows: &mut Flows,
    key: (Address, TokenId),
    sum: Sum,
    amount: U256,
    at: LogRef,
) -> Result<(), ApplyError> {
    let flow = flows.entry(key).or_default();
    let slot = match sum {
        Sum::GrossIn => &mut flow.gross_in,
        Sum::GrossOut => &mut flow.gross_out,
        Sum::ExternalIn => &mut flow.external_in,
        Sum::ExternalOut => &mut flow.external_out,
    };
    *slot = slot.checked_add(amount).ok_or(ApplyError::Arithmetic {
        at,
        source: ArithmeticError { op: "a flow sum" },
    })?;
    Ok(())
}

/// Adds every flow of `from` to `into`.
pub(crate) fn merge(into: &mut Flows, from: Flows, at: &LogAt) -> Result<(), ApplyError> {
    for (key, flow) in from {
        into.entry(key)
            .or_default()
            .add(&flow)
            .map_err(|e| at.arithmetic(e))?;
    }
    Ok(())
}

/// Whether `account`'s flows are checked: a registered clone with the Broker source, or the router with the Router
/// source (SYNC.md 5.4, "Accounts and windows").
fn checked(state: &DeploymentState, account: Address) -> bool {
    let config = state.config();
    (config.broker_factory.is_some() && state.book().broker(account).is_some())
        || Some(account) == config.router
}

/// A market's base and quote token ids.
fn tokens(state: &DeploymentState, market: MarketId) -> Option<(TokenId, TokenId)> {
    state
        .book()
        .market(market)
        .map(|market| (market.base_id, market.quote_id))
}

/// A side's escrow token: a bid escrows quote, an ask base.
fn escrow_token((base, quote): (TokenId, TokenId), is_bid: bool) -> TokenId {
    if is_bid { quote } else { base }
}

/// A new pool record of a checked maker (Placed, Ops PLACE): G − its escrow, an ask's stored amount in base, a bid's
/// `quoteUp(stored, tick)` in quote.
pub(crate) fn escrowed(
    state: &DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    order: &NewOrder,
) -> Result<(), ApplyError> {
    if !checked(state, order.maker) {
        return Ok(());
    }
    let pair = tokens(state, order.market_id).ok_or(at.state("a record of no market"))?;
    let escrow = if order.is_bid {
        quote_up(order.stored, order.tick).map_err(|e| at.arithmetic(e))?
    } else {
        order.stored
    };
    let key = (order.maker, escrow_token(pair, order.is_bid));
    add(&mut out.flows, key, Sum::GrossOut, escrow, at.log_ref())
}

/// A `Withdraw` by the router: X − its amount (its refunds and sweeps).
pub(crate) fn withdrawn(
    state: &DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    event: &Withdraw,
) -> Result<(), ApplyError> {
    let router = Some(event.user) == state.config().router;
    match state.token_id(event.token) {
        Some(token) if router => {
            let key = (event.user, token);
            add(
                &mut out.flows,
                key,
                Sum::ExternalOut,
                event.amount,
                at.log_ref(),
            )
        }
        Some(_) | None => Ok(()),
    }
}

/// A `Flash` a checked account borrowed: no deployed contract lets one, so its pair is `skipped_unexpected`.
pub(crate) fn flashed(state: &DeploymentState, out: &mut EventOut, event: &Flash) {
    if let Some(token) = state.token_id(event.token)
        && checked(state, event.borrower)
    {
        out.flows
            .entry((event.borrower, token))
            .or_default()
            .unexpected = true;
    }
}

/// The flows the block's rows carry: each checked taker's take (G − `paid`, + `got`; the router's X from `in_from`
/// and `out_to`), each checked maker's `order_events` rows, each clone's `broker_transfers` rows.
pub(crate) fn of_rows(
    state: &DeploymentState,
    rows: &HistoryRows,
    flows: &mut Flows,
) -> Result<(), ApplyError> {
    let router = state.config().router;
    for take in &rows.takes {
        let at = LogRef {
            ordinal: Ordinal {
                block: take.block_number,
                log_index: take.log_index,
                sub_index: 0,
            },
            tx: take.tx_hash,
        };
        let (base, quote) = tokens(state, take.market_id).ok_or(ApplyError::State {
            at,
            what: "a take of no market",
        })?;
        // EVENTS.md 7.3: a buy pays `quote + fee` and gets `base`, a sell pays `base` and gets `quote − fee`.
        let overflow = || ApplyError::Arithmetic {
            at,
            source: ArithmeticError {
                op: "a take's paid or got",
            },
        };
        let ((input, paid), (output, got)) = if take.is_buy {
            let paid = take.quote.checked_add(take.fee).ok_or_else(overflow)?;
            ((quote, paid), (base, take.base))
        } else {
            let got = take.quote.checked_sub(take.fee).ok_or_else(overflow)?;
            ((base, take.base), (quote, got))
        };
        if checked(state, take.taker) {
            add(flows, (take.taker, input), Sum::GrossOut, paid, at)?;
            add(flows, (take.taker, output), Sum::GrossIn, got, at)?;
        }
        if Some(take.taker) == router {
            if take.in_from.is_some() {
                add(flows, (take.taker, input), Sum::ExternalIn, paid, at)?;
            }
            if take.out_to.is_some() {
                add(flows, (take.taker, output), Sum::ExternalOut, got, at)?;
            }
            if take.flows_known == Some(false) {
                for token in [input, output] {
                    flows.entry((take.taker, token)).or_default().unknown = true;
                }
            }
        }
    }
    order_flows(state, rows, flows)?;
    for transfer in &rows.broker_transfers {
        let key = (transfer.clone, transfer.token_id);
        if !transfer.attributed {
            flows.entry(key).or_default().unknown = true;
            continue;
        }
        let at = LogRef {
            ordinal: Ordinal {
                block: transfer.block_number,
                log_index: transfer.log_index,
                sub_index: 0,
            },
            tx: transfer.tx_hash,
        };
        let sum = match transfer.direction {
            TransferDirection::Deposit => Sum::ExternalIn,
            TransferDirection::Withdrawal => Sum::ExternalOut,
        };
        add(flows, key, sum, transfer.amount, at)?;
    }
    Ok(())
}

/// Each `order_events` row of a checked maker's record: + `proceeds` (an ask's in quote, a bid's in base: the side
/// before), + `maker_part` in quote, + `refund` in the side before's escrow token, + `give_back` in quote, − `escrow`
/// in the side after's escrow token. An amount whose side the row does not give is a call the table does not cover.
fn order_flows(
    state: &DeploymentState,
    rows: &HistoryRows,
    flows: &mut Flows,
) -> Result<(), ApplyError> {
    for row in rows.order_events.iter().filter(|r| checked(state, r.maker)) {
        let at = LogRef {
            ordinal: Ordinal {
                block: row.block_number,
                log_index: row.log_index,
                sub_index: row.sub_index,
            },
            tx: row.tx_hash,
        };
        let pair = tokens(state, row.market_id).ok_or(ApplyError::State {
            at,
            what: "an order event of no market",
        })?;
        let (base, quote) = pair;
        let mut put = |token: Option<TokenId>, sum, amount: U256| {
            if amount.is_zero() {
                return Ok(());
            }
            match token {
                Some(token) => add(flows, (row.maker, token), sum, amount, at),
                None => {
                    for token in [base, quote] {
                        flows.entry((row.maker, token)).or_default().unexpected = true;
                    }
                    Ok(())
                }
            }
        };
        let (before, after) = (row.is_bid_before, row.is_bid_after);
        let proceeds = before.map(|is_bid| if is_bid { base } else { quote });
        put(proceeds, Sum::GrossIn, row.proceeds)?;
        put(Some(quote), Sum::GrossIn, row.maker_part)?;
        put(
            before.map(|b| escrow_token(pair, b)),
            Sum::GrossIn,
            row.refund,
        )?;
        put(Some(quote), Sum::GrossIn, row.give_back)?;
        put(
            after.map(|b| escrow_token(pair, b)),
            Sum::GrossOut,
            row.escrow,
        )?;
    }
    Ok(())
}
