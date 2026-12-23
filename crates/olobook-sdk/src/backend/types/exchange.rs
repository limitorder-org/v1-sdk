//! `exchangeInfo` as the backend writes it (BACKEND_API 1.3): the book's listing settings and its markets, each with
//! its tokens and its versions.

use alloy_primitives::{Address, U256};
use olobook_core::protocol::ids::{MarketId, TokenId, VersionNo};
use serde_json::Value;

use super::{next_market, or_null, rows, small, small_or_null};
use crate::wire::{self, WireError};

/// A market's token (BACKEND_API 1.3): its symbol, name and decimals as the indexing service read them, null when
/// unreadable or not read yet (IS SYNC 5.3).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Token {
    /// The token's address.
    pub address: Address,
    /// Its registry id in the book.
    pub token_id: TokenId,
    /// Its symbol.
    pub symbol: Option<String>,
    /// Its name.
    pub name: Option<String>,
    /// Its decimals.
    pub decimals: Option<u8>,
}

impl Token {
    /// A `base` or `quote`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            address: wire::address(v, "address")?,
            token_id: TokenId(small(v, "tokenId")?),
            symbol: wire::text_or_null(v, "symbol")?,
            name: wire::text_or_null(v, "name")?,
            decimals: small_or_null(v, "decimals")?,
        })
    }
}

/// A version of a market (BACKEND_API 1.3 `versions`; OI 1.1): its terms for life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarketVersion {
    /// The version.
    pub version: VersionNo,
    /// Its taker fee, parts per million.
    pub fee_ppm: u32,
    /// The makers' share of the fee, basis points.
    pub maker_bps: u32,
    /// The block time of the log that made it, the listing or a change of fee or share, unix milliseconds.
    pub time: u64,
}

impl MarketVersion {
    /// A row of `versions`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            version: VersionNo(small(v, "version")?),
            fee_ppm: small(v, "feePpm")?,
            maker_bps: small(v, "makerBps")?,
            time: wire::number(v, "time")?,
        })
    }
}

/// A market of `exchangeInfo` (BACKEND_API 1.3).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Market {
    /// The market.
    pub market_id: MarketId,
    /// Its current version.
    pub version: VersionNo,
    /// The base token.
    pub base: Token,
    /// The quote token.
    pub quote: Token,
    /// The taker fee of the current version, parts per million.
    pub fee_ppm: u32,
    /// The makers' share of the fee, basis points.
    pub maker_bps: u32,
    /// The price's significant figures.
    pub sig_figs: u32,
    /// The least quote an order is worth, in wei.
    pub min_quote: U256,
    /// The maker tick spacing.
    pub tick_spacing: u32,
    /// Listed only with `includeProprietary=true`.
    pub proprietary: bool,
    /// `BASE-QUOTE` (1.3).
    pub symbol: String,
    /// The pair's default market: its non-proprietary market with the lowest id.
    pub default: bool,
    /// Every version of the market, oldest first.
    pub versions: Vec<MarketVersion>,
    /// The block time of its listing, unix milliseconds.
    pub listed_time: u64,
}

impl Market {
    /// A row of `markets`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            market_id: MarketId(small(v, "marketId")?),
            version: VersionNo(small(v, "version")?),
            base: Token::read(wire::field(v, "base")?)?,
            quote: Token::read(wire::field(v, "quote")?)?,
            fee_ppm: small(v, "feePpm")?,
            maker_bps: small(v, "makerBps")?,
            sig_figs: small(v, "sigFigs")?,
            min_quote: wire::amount(v, "minQuote")?,
            tick_spacing: small(v, "tickSpacing")?,
            proprietary: wire::flag(v, "proprietary")?,
            symbol: wire::text(v, "symbol")?.to_owned(),
            default: wire::flag(v, "default")?,
            versions: rows(v, "versions", MarketVersion::read)?,
            listed_time: wire::number(v, "listedTime")?,
        })
    }

    /// `exchangeInfo`'s `markets`, in market id order.
    pub fn read_all(v: &Value) -> Result<Vec<Self>, WireError> {
        wire::list(v, "markets")?.iter().map(Self::read).collect()
    }
}

/// A token pair with a fee floor or a maker share of its own (BACKEND_API 1.3 `listing.pairs`; OI 1.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListingPair {
    /// The lower address of the two.
    pub token0: Address,
    /// The higher.
    pub token1: Address,
    /// Its fee floor, parts per million; none where the pair sets none.
    pub fee_floor_ppm: Option<u32>,
    /// Its default maker share, basis points; none where the pair sets none.
    pub maker_bps: Option<u32>,
}

impl ListingPair {
    /// A row of `pairs`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            token0: wire::address(v, "token0")?,
            token1: wire::address(v, "token1")?,
            fee_floor_ppm: small_or_null(v, "feeFloorPpm")?,
            maker_bps: small_or_null(v, "makerBps")?,
        })
    }
}

/// The book's listing settings (BACKEND_API 1.3 `listing`; OI 1.7), as Binance's `exchangeFilters` hold its
/// exchange-wide rules.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Listing {
    /// What a listing pays now, native wei; a listing transaction reads it again when it is signed.
    pub fee: U256,
    /// The global fee floor, parts per million.
    pub fee_floor_ppm: u32,
    /// The default maker share, basis points.
    pub maker_bps: u32,
    /// The pairs with a floor or share of their own.
    pub pairs: Vec<ListingPair>,
}

impl Listing {
    /// `exchangeInfo`'s `listing`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            fee: wire::amount(v, "fee")?,
            fee_floor_ppm: small(v, "feeFloorPpm")?,
            maker_bps: small(v, "makerBps")?,
            pairs: wire::list(v, "pairs")?
                .iter()
                .map(ListingPair::read)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// Which page of the markets, for the three reads that list them (BACKEND_API 1.3, 2): `exchangeInfo`, and
/// `ticker/24hr` and `ticker/price` of every market. The default is the first page, of up to 1,000 markets. The next
/// page is the one `after` the answer's `next`; an answer without one is the last. A service from before the pages
/// answers every market to the default and does not know `after` and `limit`, which are sent only when given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarketPage {
    /// `after`, the previous page's `next`: the markets with an id above it.
    pub after: Option<MarketId>,
    /// `limit`, markets: 1 to 1,000; none is the backend's 1,000.
    pub limit: Option<u32>,
}

impl MarketPage {
    /// Its parameters, each when given.
    pub(crate) fn parameters(self) -> impl Iterator<Item = (&'static str, String)> {
        let after = self.after.map(|m| ("after", m.0.to_string()));
        let limit = self.limit.map(|l| ("limit", l.to_string()));
        after.into_iter().chain(limit)
    }
}

/// `exchangeInfo` (BACKEND_API 1.3): the book's listing settings and a page of the markets the backend serves.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExchangeInfo {
    /// The listing settings; none when the view holds none.
    pub listing: Option<Listing>,
    /// The page's markets, in market id order.
    pub markets: Vec<Market>,
    /// The next page's [`MarketPage::after`]; none when no market follows.
    pub next: Option<MarketId>,
}

impl ExchangeInfo {
    /// The body of `exchangeInfo`, its view apart.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            listing: or_null(wire::field(v, "listing")?, Listing::read)?,
            markets: Market::read_all(v)?,
            next: next_market(v)?,
        })
    }
}
