//! A wallet's account as the backend writes it (BACKEND_API 5.1): per token, the wallet's balance and allowances read on
//! the chain, each anchored at the block it was read at, and the book's balances the indexing service holds, with each
//! account's part of them, the wallet's and each of its Broker clones'.

use alloy_primitives::{Address, B256, U256};
use olobook_core::protocol::ids::TokenId;
use serde_json::Value;
use std::collections::BTreeMap;

use super::{amount_or_null, later_field, or_null, small};
use crate::wire::{self, WireError};

/// A value read on the chain (BACKEND_API 5.1, 5.2): at a block, by its hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchored {
    /// The value, in wei.
    pub amount: U256,
    /// The block it was read at.
    pub block: u64,
    /// That block's hash.
    pub hash: B256,
}

impl Anchored {
    /// `{ amount, block, hash }`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            amount: wire::amount(v, "amount")?,
            block: wire::number(v, "block")?,
            hash: wire::hash(v, "hash")?,
        })
    }

    /// The field `name`: `{ amount, block, hash }`, or none for `null` (the providers do not agree).
    fn field(v: &Value, name: &str) -> Result<Option<Self>, WireError> {
        or_null(wire::field(v, name)?, Self::read)
    }
}

/// A token's allowances (BACKEND_API 5.1): for the book, the router and each of the wallet's Broker clones, each
/// anchored, none where the providers do not agree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowances {
    /// For the book.
    pub book: Option<Anchored>,
    /// For the router.
    pub router: Option<Anchored>,
    /// For each clone (IS API 6.5).
    pub clones: BTreeMap<Address, Option<Anchored>>,
}

impl Allowances {
    /// `{ book, router, clones: { "<clone>": … } }`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let clones = wire::field(v, "clones")?
            .as_object()
            .ok_or_else(|| WireError {
                field: "clones".to_owned(),
                problem: "not an object",
            })?
            .iter()
            .map(|(clone, allowance)| {
                let at = wire::parse_address(clone).ok_or_else(|| WireError {
                    field: "clones".to_owned(),
                    problem: "a key that is not a lowercase address",
                })?;
                Ok((at, or_null(allowance, Anchored::read)?))
            })
            .collect::<Result<_, WireError>>()?;
        Ok(Self {
            book: Anchored::field(v, "book")?,
            router: Anchored::field(v, "router")?,
            clones,
        })
    }
}

/// An account's part of a token's balances (BACKEND_API 5.1 `accounts`): the wallet's, or one of its Broker clones'.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountPart {
    /// The account.
    pub address: Address,
    /// Its book balance; none when the indexing service's is not current (never an old value).
    pub book: Option<U256>,
    /// What a claim of its own records would pay: the accounts' parts add up to the row's `claimable`.
    pub claimable: U256,
}

impl AccountPart {
    /// `{ address, book, claimable }`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            address: wire::address(v, "address")?,
            book: amount_or_null(v, "book")?,
            claimable: wire::amount(v, "claimable")?,
        })
    }
}

/// A token's row of `account` (BACKEND_API 5.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Balance {
    /// The token's registry id.
    pub token_id: TokenId,
    /// Its address.
    pub token: Address,
    /// Its symbol (1.3), null when unknown.
    pub symbol: Option<String>,
    /// The wallet's ERC-20 balance; none where the providers do not agree.
    pub wallet: Option<Anchored>,
    /// The chain's native balance, on WETH's row alone; none on every other row and where the providers do not agree.
    pub native: Option<Anchored>,
    /// The book balance (IS API 6.1); null where the indexing service says null.
    pub book: Option<U256>,
    /// The base filled and not claimed.
    pub claimable: Option<U256>,
    /// What the wallet's orders hold.
    pub locked: Option<U256>,
    /// Its clones' internal balances.
    pub internal: Option<U256>,
    /// What claims of the wallet's flip-pending legs would pay now, the maker part included (IS ALGORITHMS 7.2, 7.3):
    /// the fills of its Flip to Make legs that a flip of their pair would claim and move to its other leg, which are in
    /// neither `claimable` nor `locked`. None where the indexing service says null, and from a backend that predates it
    /// (1.1).
    pub flip_pending: Option<U256>,
    /// Each account's part, as the indexing service lists them (IS API 6.1 `accounts[]`), empty for a token it does not
    /// list; none from a backend that predates it (1.1).
    pub accounts: Option<Vec<AccountPart>>,
    /// Its allowances.
    pub allowances: Allowances,
}

impl Balance {
    /// A row of `balances`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        // `native` is a field of WETH's row only (5.1): absent from the others.
        let native = match v.get("native") {
            None => None,
            Some(n) => or_null(n, Anchored::read)?,
        };
        Ok(Self {
            token_id: TokenId(small(v, "tokenId")?),
            token: wire::address(v, "token")?,
            symbol: wire::text_or_null(v, "symbol")?,
            wallet: Anchored::field(v, "wallet")?,
            native,
            book: amount_or_null(v, "book")?,
            claimable: amount_or_null(v, "claimable")?,
            locked: amount_or_null(v, "locked")?,
            internal: amount_or_null(v, "internal")?,
            flip_pending: later_field(v, "flipPending", wire::amount)?,
            accounts: later_field(v, "accounts", |v, name| {
                wire::list(v, name)?.iter().map(AccountPart::read).collect()
            })?,
            allowances: Allowances::read(wire::field(v, "allowances")?)?,
        })
    }
}

/// A wallet's account (BACKEND_API 5.1): one row per token it holds anywhere or has orders in, by token id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    /// The wallet.
    pub address: Address,
    /// The block the indexing service's balances were read at.
    pub as_of_block: u64,
    /// The rows.
    pub balances: Vec<Balance>,
}

impl Account {
    /// The body of `account`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            address: wire::address(v, "address")?,
            as_of_block: wire::number(v, "asOfBlock")?,
            balances: wire::list(v, "balances")?
                .iter()
                .map(Balance::read)
                .collect::<Result<_, _>>()?,
        })
    }
}
