//! A user's intent and the bounds the user confirmed (TRANSACTIONS 1; BACKEND_API 3.1, 3.2, 3.5, 3.6): what the
//! engine builds from (`engine::build`) and what a thin SDK checks calldata against (`protocol::verify`), held by the
//! SDK and never taken from a response. [`Intent::row`] is BACKEND_API 3.1's table of legal requests: the entry family
//! each row allows, every other combination refused naming the parameter. Through a Broker clone, the `Settlement` an
//! operation carries is the release's for a cancel or a claim and `Internal` for any other (TRANSACTIONS 2, "Payouts").

use alloy_primitives::{Address, U256};

use crate::protocol::batch_word::BatchKind;
use crate::protocol::calls::Settlement;
use crate::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use crate::protocol::market_op::MarketOp;

/// A take's or an order's side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Buy base.
    Buy,
    /// Sell base.
    Sell,
}

/// The order type (BACKEND_API 3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderType {
    /// A take with the user's confirmed limit.
    Market,
    /// A take within the limit (IOC, FOK) or a resting order (GTC).
    Limit,
    /// A resting order that never takes.
    LimitMaker,
}

/// Time in force (BACKEND_API 3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeInForce {
    /// Good till cancelled: what does not fill rests.
    Gtc,
    /// Immediate or cancel.
    Ioc,
    /// Fill or kill.
    Fok,
}

/// A request's one amount (BACKEND_API 3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Amount {
    /// Base wei.
    Quantity(U256),
    /// Quote wei.
    QuoteOrderQty(U256),
}

/// Where the input may come from (TRANSACTIONS 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Funding {
    /// The wallet only.
    Wallet,
    /// The user's book account only.
    BookOnly,
    /// The book account first, then the wallet.
    BookThenWallet,
}

/// Where a cancel's or claim's release goes (BACKEND_API 3.6: `book` or `wallet`; a clone's `Internal` or
/// `OwnerWallet`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// The book account (a clone's `Internal`).
    Book,
    /// The wallet (a clone's `OwnerWallet`).
    Wallet,
}

/// The approval a build may return (TRANSACTIONS 4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ApprovalMode {
    /// Exactly the need.
    #[default]
    Exact,
    /// An unlimited amount, only when the user asks.
    Unlimited,
}

/// An order the user names (BACKEND_API 3.6: an order id, or market, kind, position or slot and index).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderRef {
    /// A pool order: its version and position.
    Pool {
        /// Its version.
        version: VersionNo,
        /// Its position.
        pos: Pos,
    },
    /// A batch sub-order: its version, slot and index.
    Batch {
        /// Its version.
        version: VersionNo,
        /// The slot.
        slot: Slot,
        /// The index, 0 to 3.
        index: u8,
    },
    /// A batch slot: its version and slot, a claim's alone (TRANSACTIONS 3, "A batch claim names its slot": the book
    /// claims a slot's every filled sub-order).
    Slot {
        /// Its version.
        version: VersionNo,
        /// The slot.
        slot: Slot,
    },
}

/// One order of a ladder's slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LadderOrder {
    /// A bid.
    pub is_bid: bool,
    /// The tick.
    pub tick: Tick,
    /// The amount, base wei.
    pub amount: U256,
}

/// What the user asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// A take or an order (`POST order/build`).
    Order {
        /// The side.
        side: Side,
        /// The type.
        order_type: OrderType,
        /// The time in force; `None` is MARKET's default (IOC exact in, FOK exact out).
        time_in_force: Option<TimeInForce>,
        /// The amount.
        amount: Amount,
    },
    /// A new tick or size for an order (`POST order/amend/build`).
    Amend {
        /// The order.
        order: OrderRef,
        /// The new tick.
        new_tick: Tick,
        /// The new amount, base wei.
        new_quantity: U256,
    },
    /// A cancel (`POST order/cancel/build`).
    Cancel {
        /// The order.
        order: OrderRef,
    },
    /// A claim (`POST order/claim/build`).
    Claim {
        /// The order.
        order: OrderRef,
    },
    /// A slot's whole new content (`POST ladder/build`): up to four orders by index, and the mask of the indices its
    /// call acts on, a post's orders, a cancel's sub-orders or a modify's changed indices (TRANSACTIONS 3, "Ladders": a
    /// modify requires it; TRANSACTIONS 5: a thin SDK signs a modify only for an intent that names its mask).
    Ladder {
        /// The slot.
        slot: Slot,
        /// The orders by index.
        orders: [Option<LadderOrder>; 4],
        /// The indices the call acts on.
        mask: Option<u8>,
    },
    /// A deposit of `amount` of `token` from the wallet into the book account, the clone's through `via`
    /// (`POST account/deposit/build`; TRANSACTIONS 2, "Deposits and withdrawals").
    Deposit {
        /// The token's address.
        token: Address,
        /// The amount, above 0.
        amount: U256,
    },
    /// A withdrawal of `amount` of `token` from the book account to the wallet, the clone's to its owner through `via`
    /// (`POST account/withdraw/build`).
    Withdraw {
        /// The token's address.
        token: Address,
        /// The amount, above 0.
        amount: U256,
    },
}

/// A request, as the user made it and the SDK holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Intent {
    /// The configured chain.
    pub chain_id: u64,
    /// The user.
    pub from: Address,
    /// The market; not read for a deposit or a withdrawal, which an account of a token makes.
    pub market: MarketId,
    /// What the user asks for.
    pub action: Action,
    /// Where the input may come from.
    pub funding: Funding,
    /// The user's Broker clone, when the user trades through one.
    pub via: Option<Address>,
    /// Where a cancel's or claim's release goes. Without a clone any other request is refused with one; through a clone,
    /// with one to the wallet (TRANSACTIONS 2, "Payouts").
    pub release: Option<Release>,
    /// The approval mode.
    pub approval: ApprovalMode,
    /// `nativeIn`: a router take pays native ETH (its input is WETH). Any other request is refused with it.
    pub native_in: bool,
    /// `nativeOut`: a router take delivers native ETH (its output is WETH, UNWRAP_OUT). Any other request is refused
    /// with it.
    pub native_out: bool,
    /// Who receives a router take's output (TRANSACTIONS 1, `recipient`): the user when none is named.
    pub recipient: Option<Address>,
    /// The most flips a router take may carry (TRANSACTIONS 1, `maxFlips`): any number when none is named. A build is
    /// refused above `engine::quote::MAX_FLIPS`; the checks before signing hold the call to the number alone.
    pub max_flips: Option<u8>,
}

/// The absolute bounds the user confirmed (TRANSACTIONS 1; BACKEND_API 3.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConfirmedBounds {
    /// The worst tick: every list entry's tick within it, a rest at it.
    pub limit_tick: Option<Tick>,
    /// The version a take fills: every take's, and a LIMIT GTC's, read when it crosses. A request that never takes, a
    /// LIMIT_MAKER too, is refused with one (TRANSACTIONS 1).
    pub version: Option<VersionNo>,
    /// The most of the input token spent.
    pub max_in: Option<U256>,
    /// The least of the output token received.
    pub min_out: Option<U256>,
    /// Exact out: the extra output accepted.
    pub max_extra_out: Option<U256>,
    /// Exact in, a buy of quote: the quote left unspent accepted.
    pub max_unspent: Option<U256>,
    /// Exact in, a sell of base: the base left unsold accepted.
    pub max_unsold: Option<U256>,
    /// Unix seconds after which the transaction must not run (router rows only).
    pub deadline: Option<u64>,
}

/// Which amount a take fixes (BACKEND_API 3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exact {
    /// Exact in: a buy of `quoteOrderQty`, a sell of `quantity`.
    In,
    /// Exact out: a buy of `quantity`, a sell of `quoteOrderQty`.
    Out,
}

/// The amount a take request fixes (BACKEND_API 3.2), and so the one rounding bound it reads (3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixed {
    /// A sell of `quantity` base: exact in, `maxUnsold`.
    BaseIn(U256),
    /// A buy of `quantity` base: exact out, `maxExtraOut`.
    BaseOut(U256),
    /// A buy for `quoteOrderQty` quote: exact in, `maxUnspent`.
    QuoteIn(U256),
    /// A sell for `quoteOrderQty` quote: exact out, `maxExtraOut`.
    QuoteOut(U256),
}

impl Fixed {
    /// The amount a request of `side` fixes.
    pub fn of(side: Side, amount: Amount) -> Self {
        match (side, amount) {
            (Side::Buy, Amount::Quantity(x)) => Self::BaseOut(x),
            (Side::Buy, Amount::QuoteOrderQty(q)) => Self::QuoteIn(q),
            (Side::Sell, Amount::Quantity(x)) => Self::BaseIn(x),
            (Side::Sell, Amount::QuoteOrderQty(x)) => Self::QuoteOut(x),
        }
    }

    /// A buy of base.
    pub fn buy(self) -> bool {
        matches!(self, Self::BaseOut(_) | Self::QuoteIn(_))
    }

    /// Quote mode.
    pub fn quote_mode(self) -> bool {
        matches!(self, Self::QuoteIn(_) | Self::QuoteOut(_))
    }

    /// Exact out.
    pub fn exact_out(self) -> bool {
        matches!(self, Self::BaseOut(_) | Self::QuoteOut(_))
    }

    /// The amount.
    pub fn amount(self) -> U256 {
        match self {
            Self::BaseIn(a) | Self::BaseOut(a) | Self::QuoteIn(a) | Self::QuoteOut(a) => a,
        }
    }

    /// The rounding bound its take reads (BACKEND_API 3.5's table): an exact output's extra, a quote buy's unspent
    /// quote, a base sell's unsold base.
    pub fn rounding_bound(self) -> &'static str {
        match self {
            Self::BaseOut(_) | Self::QuoteOut(_) => "maxExtraOut",
            Self::QuoteIn(_) => "maxUnspent",
            Self::BaseIn(_) => "maxUnsold",
        }
    }
}

/// The entry family a legal request is built as (BACKEND_API 3.1, the table's "Entry" column).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// Router `swap`, or `swapRoute` of one hop when the take carries flips: a take, `funding = wallet`, no clone.
    RouterSwap {
        /// What the take fixes.
        exact: Exact,
        /// Fill or kill.
        fok: bool,
    },
    /// Book (or clone) `take`.
    BookTake {
        /// What the take fixes.
        exact: Exact,
        /// Fill or kill.
        fok: bool,
    },
    /// LIMIT GTC: `place` when it does not cross at the view, `takeThenRest` when it does.
    LimitGtc,
    /// LIMIT_MAKER: `place`, refused when it would cross at the view.
    LimitMaker,
    /// Amend: book `modify`, clone `amend`; a batch sub-order's `manageBatchSubs` modify.
    Amend,
    /// Cancel or claim.
    Settle,
    /// A ladder: `manageBatchSubs`.
    Ladder,
    /// A deposit: book `deposit`, clone `depositToBook`.
    Deposit,
    /// A withdrawal: book `withdraw`, clone `withdraw`.
    Withdraw,
}

/// A request no row of BACKEND_API 3.1 allows (-1100, naming the parameter).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("an illegal request: {parameter}")]
pub struct Illegal {
    /// The parameter.
    pub parameter: &'static str,
}

fn illegal(parameter: &'static str) -> Illegal {
    Illegal { parameter }
}

impl Intent {
    /// The row of BACKEND_API 3.1 this request is, or the parameter that makes it none: MARKET with GTC, LIMIT_MAKER
    /// with IOC or FOK, an exact-out take with IOC, `funding = wallet` with a clone, LIMIT GTC or LIMIT_MAKER with
    /// `quoteOrderQty`, a LIMIT without a time in force.
    pub fn row(&self) -> Result<Row, Illegal> {
        let wallet_through_clone = self.via.is_some() && self.funding == Funding::Wallet;
        let (side, order_type, time_in_force, amount) = match self.action {
            Action::Order {
                side,
                order_type,
                time_in_force,
                amount,
            } => (side, order_type, time_in_force, amount),
            // A cancel or a claim pays nothing: its funding is not read.
            Action::Cancel { .. } | Action::Claim { .. } => return Ok(Row::Settle),
            // An account's deposit always pulls from the wallet and a withdrawal pays it: funding and market are not
            // read.
            Action::Deposit { .. } => return Ok(Row::Deposit),
            Action::Withdraw { .. } => return Ok(Row::Withdraw),
            Action::Amend { .. } | Action::Ladder { .. } if wallet_through_clone => {
                return Err(illegal("funding"));
            }
            Action::Amend { .. } => return Ok(Row::Amend),
            Action::Ladder { .. } => return Ok(Row::Ladder),
        };
        if wallet_through_clone {
            return Err(illegal("funding"));
        }
        let exact = match (side, amount) {
            (Side::Buy, Amount::QuoteOrderQty(_)) | (Side::Sell, Amount::Quantity(_)) => Exact::In,
            (Side::Buy, Amount::Quantity(_)) | (Side::Sell, Amount::QuoteOrderQty(_)) => Exact::Out,
        };
        let tif = match (order_type, time_in_force) {
            (OrderType::Market, None) => match exact {
                Exact::In => TimeInForce::Ioc,
                Exact::Out => TimeInForce::Fok,
            },
            (OrderType::LimitMaker, None) => TimeInForce::Gtc,
            (_, Some(tif)) => tif,
            (OrderType::Limit, None) => return Err(illegal("timeInForce")),
        };
        let quote_amount = matches!(amount, Amount::QuoteOrderQty(_));
        match (order_type, tif) {
            (OrderType::Market, TimeInForce::Gtc)
            | (OrderType::LimitMaker, TimeInForce::Ioc | TimeInForce::Fok) => {
                Err(illegal("timeInForce"))
            }
            (OrderType::Limit | OrderType::LimitMaker, TimeInForce::Gtc) if quote_amount => {
                Err(illegal("quoteOrderQty"))
            }
            (OrderType::Limit, TimeInForce::Gtc) => Ok(Row::LimitGtc),
            (OrderType::LimitMaker, TimeInForce::Gtc) => Ok(Row::LimitMaker),
            (OrderType::Market | OrderType::Limit, TimeInForce::Ioc | TimeInForce::Fok) => {
                let fok = tif == TimeInForce::Fok;
                if exact == Exact::Out && !fok {
                    return Err(illegal("timeInForce"));
                }
                Ok(if self.funding == Funding::Wallet {
                    Row::RouterSwap { exact, fok }
                } else {
                    Row::BookTake { exact, fok }
                })
            }
        }
    }
}

impl Intent {
    /// The `Settlement` the clone's entry of `op` carries (TRANSACTIONS 2, "Through a Broker clone", "Payouts"): none
    /// without a clone, or for a `place`, an `amend`, a `take` or a `takeThenRest`, which take none; for a cancel or a
    /// claim, a batch's included, where the release asks; `Internal` for a batch post, replace or modify, which the
    /// clone settles `Internal` whatever it is named (Broker `_exec`). Through a clone, a request that asks for its
    /// release to go to the wallet for any operation but a cancel or a claim is refused: the chain would keep it in the
    /// clone's account.
    pub(crate) fn clone_settlement(&self, op: &MarketOp) -> Result<Option<Settlement>, Illegal> {
        if self.via.is_none() {
            return Ok(None);
        }
        let (releases, carries) = match op {
            MarketOp::Cancel { .. } | MarketOp::Claim { .. } => (true, true),
            MarketOp::Batch { p, .. } => {
                (matches!(p.kind, BatchKind::Cancel | BatchKind::Claim), true)
            }
            MarketOp::Place { .. }
            | MarketOp::Modify { .. }
            | MarketOp::Take { .. }
            | MarketOp::TakeThenRest { .. } => (false, false),
        };
        let settlement = match (self.release.unwrap_or(Release::Book), releases) {
            (Release::Book, _) => Settlement::Internal,
            (Release::Wallet, true) => Settlement::OwnerWallet,
            (Release::Wallet, false) => return Err(illegal("release")),
        };
        Ok(carries.then_some(settlement))
    }
}

#[cfg(test)]
mod tests;
