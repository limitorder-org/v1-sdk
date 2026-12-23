//! A node's JSON-RPC (TRANSACTIONS 3, "Simulation", 5, checks 2 and 9; BACKEND_API 4.1): `eth_call` at a block by
//! number or by hash (EIP-1898, `requireCanonical`), code, nonces, fees, sending a signed transaction and reading its
//! receipt, with the receipt's logs as the core's `RawLog`s; and the view calls the checks before signing read for
//! themselves (TRANSACTIONS 5): `configOf`, `tokenAddr`, `orderOf`, an ERC-20's `allowance`, a clone's `owner()`, a
//! factory's `implementation()`, the FlipStrategyFactory's `strategyOf` and a FlipStrategy's `legPairOf` and `pairOf`.
//! Every request names the SDK as its `User-Agent` ([`crate::http::USER_AGENT`]) unless the caller sets another, since
//! some public nodes refuse a request that names none. Every request has a time limit, its connect one of its own, and
//! a request past its limit fails as a timeout ([`Timeouts`]); what waits longer, a transaction until it is mined,
//! polls with requests of its own ([`crate::pending::status`]). A node client is cheap to clone, and its clones share
//! one counter of request ids, so the ids of its requests stay distinct across them.

use alloy_primitives::{Address, B256, U256, hex};
use olobook_core::protocol::events::RawLog;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use url::Url;

use crate::error::RpcError;
use crate::wire;

/// Which block a call reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockRef {
    /// The latest block.
    Latest,
    /// A block by number.
    Number(u64),
    /// A block by hash, required canonical (EIP-1898).
    Hash(B256),
}

impl BlockRef {
    fn param(self) -> Value {
        match self {
            Self::Latest => json!("latest"),
            Self::Number(n) => json!(format!("{n:#x}")),
            Self::Hash(h) => json!({ "blockHash": wire::write_hash(h), "requireCanonical": true }),
        }
    }
}

/// A transaction's receipt, the fields the SDK reads (BACKEND_API 4.1, 4.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// `status`: 1 success, 0 failure.
    pub success: bool,
    /// The block.
    pub block_number: u64,
    /// Its hash.
    pub block_hash: B256,
    /// The transaction's logs.
    pub logs: Vec<RawLog>,
}

/// How long the SDK waits on a node. No document sets a node's limits; these are the SDK's own. A connect waits 10 s, as
/// a backend's and an indexing service's do; a request, from its connect to the end of its body, 30 s, since every
/// call the SDK makes (a fact the checks read, a simulation, a send, a receipt or a nonce) is one request a node
/// answers well within it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    /// A connect: 10 s.
    pub connect: Duration,
    /// A request, from its connect to the end of its body: 30 s.
    pub request: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            request: Duration::from_secs(30),
        }
    }
}

/// A node at `url`. Its clones, and the clients `with_timeouts` and `with_user_agent` make of it, share its counter of
/// request ids.
#[derive(Clone, Debug)]
pub struct Rpc {
    http: reqwest::Client,
    url: Url,
    id: Arc<AtomicU64>,
    timeouts: Timeouts,
    /// The `User-Agent` its requests name.
    user_agent: String,
}

fn quantity(v: &Value) -> Result<U256, RpcError> {
    let s = v
        .as_str()
        .ok_or_else(|| RpcError::Result("not a quantity".into()))?;
    U256::from_str_radix(s.trim_start_matches("0x"), 16)
        .map_err(|_| RpcError::Result(format!("not a quantity: {s}")))
}

fn small(v: &Value) -> Result<u64, RpcError> {
    u64::try_from(quantity(v)?).map_err(|_| RpcError::Result("a quantity past u64".into()))
}

fn bytes(v: &Value) -> Result<Vec<u8>, RpcError> {
    let s = v
        .as_str()
        .ok_or_else(|| RpcError::Result("not data".into()))?;
    hex::decode(s).map_err(|_| RpcError::Result("not hex data".into()))
}

fn word_at(data: &[u8], i: usize) -> Result<U256, RpcError> {
    let at = i
        .checked_mul(32)
        .ok_or_else(|| RpcError::Result("offset".into()))?;
    data.get(at..at.saturating_add(32))
        .map(U256::from_be_slice)
        .ok_or_else(|| RpcError::Result("a short return".into()))
}

/// Word `i` as a `uint32`.
fn small_word(data: &[u8], i: usize, name: &str) -> Result<u32, RpcError> {
    u32::try_from(word_at(data, i)?).map_err(|_| RpcError::Result(name.into()))
}

fn address_word(data: &[u8], i: usize) -> Result<Address, RpcError> {
    let w = word_at(data, i)?.to_be_bytes::<32>();
    Ok(Address::from_slice(w.get(12..).unwrap_or(&[0; 20])))
}

fn log(v: &Value) -> Result<RawLog, RpcError> {
    let field = |name: &str| {
        v.get(name)
            .ok_or_else(|| RpcError::Result(format!("a log without {name}")))
    };
    let topics = field("topics")?
        .as_array()
        .ok_or_else(|| RpcError::Result("topics".into()))?
        .iter()
        .map(|t| {
            t.as_str()
                .and_then(wire::parse_hash)
                .ok_or_else(|| RpcError::Result("a topic".into()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let address = field("address")?
        .as_str()
        .and_then(|a| a.to_ascii_lowercase().parse::<Address>().ok());
    Ok(RawLog {
        address: address.ok_or_else(|| RpcError::Result("a log's address".into()))?,
        topics,
        data: bytes(field("data")?)?,
        log_index: u32::try_from(small(field("logIndex")?)?)
            .map_err(|_| RpcError::Result("logIndex".into()))?,
        tx_hash: field("transactionHash")?
            .as_str()
            .and_then(wire::parse_hash)
            .ok_or_else(|| RpcError::Result("txHash".into()))?,
        tx_index: u32::try_from(small(field("transactionIndex")?)?)
            .map_err(|_| RpcError::Result("txIndex".into()))?,
    })
}

/// A call's calldata: a selector and static words.
fn calldata(selector: [u8; 4], words: &[U256]) -> Vec<u8> {
    let mut data = selector.to_vec();
    for w in words {
        data.extend_from_slice(&w.to_be_bytes::<32>());
    }
    data
}

fn address_arg(a: Address) -> U256 {
    U256::from_be_slice(a.as_slice())
}

/// An HTTP client whose connects wait at most `timeouts.connect`, whose requests end within `timeouts.request`, and
/// whose requests name `agent` as their `User-Agent`.
fn http(timeouts: &Timeouts, agent: &str) -> Result<reqwest::Client, RpcError> {
    let agent = crate::http::agent(agent)
        .ok_or_else(|| RpcError::Http("a user agent that is no header value".into()))?;
    reqwest::Client::builder()
        .connect_timeout(timeouts.connect)
        .timeout(timeouts.request)
        .user_agent(agent)
        .build()
        .map_err(|e| RpcError::Http(e.to_string()))
}

impl Rpc {
    /// A node at `url`, waiting as [`Timeouts::default`] says, its requests naming [`crate::http::USER_AGENT`].
    pub fn new(url: Url) -> Result<Self, RpcError> {
        crate::indexer::client::tls_provider();
        let timeouts = Timeouts::default();
        let user_agent = crate::http::USER_AGENT.to_owned();
        Ok(Self {
            http: http(&timeouts, &user_agent)?,
            url,
            id: Arc::new(AtomicU64::new(1)),
            timeouts,
            user_agent,
        })
    }

    /// This node with `http`, waiting as `timeouts` says and naming `user_agent`, its requests' ids drawn from this
    /// one's counter.
    fn with(&self, http: reqwest::Client, timeouts: Timeouts, user_agent: String) -> Self {
        Self {
            http,
            url: self.url.clone(),
            id: Arc::clone(&self.id),
            timeouts,
            user_agent,
        }
    }

    /// This node waiting as `timeouts` says.
    pub fn with_timeouts(&self, timeouts: Timeouts) -> Result<Self, RpcError> {
        let http = http(&timeouts, &self.user_agent)?;
        Ok(self.with(http, timeouts, self.user_agent.clone()))
    }

    /// This node with its requests naming `agent` as their `User-Agent` instead.
    pub fn with_user_agent(&self, agent: &str) -> Result<Self, RpcError> {
        let http = http(&self.timeouts, agent)?;
        Ok(self.with(http, self.timeouts, agent.to_owned()))
    }

    /// How long it waits.
    pub fn timeouts(&self) -> Timeouts {
        self.timeouts
    }

    /// A transport error, a timeout told apart.
    fn transport(&self, e: &reqwest::Error) -> RpcError {
        match crate::http::timed_out(e, self.timeouts.connect, self.timeouts.request) {
            Some((what, after)) => RpcError::Timeout { what, after },
            None => RpcError::Http(e.to_string()),
        }
    }

    /// One request.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.id.fetch_add(1, Ordering::Relaxed);
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let response = self
            .http
            .post(self.url.clone())
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| self.transport(&e))?;
        let bytes = response.bytes().await.map_err(|e| self.transport(&e))?;
        let answer: Value =
            serde_json::from_slice(&bytes).map_err(|e| RpcError::Result(e.to_string()))?;
        if let Some(error) = answer.get("error") {
            let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let data = error
                .get("data")
                .and_then(|d| d.as_str())
                .and_then(|d| hex::decode(d).ok());
            return Err(RpcError::Rpc {
                code,
                message,
                data,
            });
        }
        answer
            .get("result")
            .cloned()
            .ok_or_else(|| RpcError::Result("no result".into()))
    }

    /// `eth_chainId`.
    pub async fn chain_id(&self) -> Result<u64, RpcError> {
        small(&self.request("eth_chainId", json!([])).await?)
    }

    /// `eth_blockNumber`.
    pub async fn block_number(&self) -> Result<u64, RpcError> {
        small(&self.request("eth_blockNumber", json!([])).await?)
    }

    /// The latest block's number, hash and time.
    pub async fn latest(&self) -> Result<(u64, B256, u64), RpcError> {
        let block = self
            .request("eth_getBlockByNumber", json!(["latest", false]))
            .await?;
        let field = |name: &str| {
            block
                .get(name)
                .ok_or_else(|| RpcError::Result(format!("a block without {name}")))
        };
        let hash = field("hash")?
            .as_str()
            .and_then(wire::parse_hash)
            .ok_or_else(|| RpcError::Result("hash".into()))?;
        Ok((small(field("number")?)?, hash, small(field("timestamp")?)?))
    }

    /// `eth_call` of `data` on `to` from `from` at `block`.
    pub async fn call(
        &self,
        from: Option<Address>,
        to: Address,
        data: &[u8],
        value: U256,
        block: BlockRef,
    ) -> Result<Vec<u8>, RpcError> {
        let mut tx = json!({ "to": wire::write_address(to), "data": format!("0x{}", hex::encode(data)), "value": format!("{value:#x}") });
        if let Some(from) = from {
            tx["from"] = json!(wire::write_address(from));
        }
        bytes(&self.request("eth_call", json!([tx, block.param()])).await?)
    }

    /// `eth_estimateGas`.
    pub async fn estimate_gas(
        &self,
        from: Address,
        to: Address,
        data: &[u8],
        value: U256,
    ) -> Result<u64, RpcError> {
        let tx = json!({ "from": wire::write_address(from), "to": wire::write_address(to), "data": format!("0x{}", hex::encode(data)), "value": format!("{value:#x}") });
        small(&self.request("eth_estimateGas", json!([tx])).await?)
    }

    /// `eth_getCode`.
    pub async fn code(&self, address: Address, block: BlockRef) -> Result<Vec<u8>, RpcError> {
        bytes(
            &self
                .request(
                    "eth_getCode",
                    json!([wire::write_address(address), block.param()]),
                )
                .await?,
        )
    }

    /// `eth_getTransactionCount`.
    pub async fn nonce(&self, address: Address, block: BlockRef) -> Result<u64, RpcError> {
        small(
            &self
                .request(
                    "eth_getTransactionCount",
                    json!([wire::write_address(address), block.param()]),
                )
                .await?,
        )
    }

    /// `eth_getTransactionCount` at `pending`: the sender's transactions the node knows of, mined or in its pool.
    pub(crate) async fn pending_nonce(&self, address: Address) -> Result<u64, RpcError> {
        small(
            &self
                .request(
                    "eth_getTransactionCount",
                    json!([wire::write_address(address), "pending"]),
                )
                .await?,
        )
    }

    /// `eth_gasPrice`: what a unit of gas costs now, in wei of the native token.
    pub async fn gas_price(&self) -> Result<u128, RpcError> {
        self.fee("eth_gasPrice").await
    }

    /// `eth_gasPrice` and `eth_maxPriorityFeePerGas`.
    pub async fn fees(&self) -> Result<(u128, u128), RpcError> {
        let price = self.gas_price().await?;
        Ok((price, self.fee("eth_maxPriorityFeePerGas").await?))
    }

    async fn fee(&self, method: &str) -> Result<u128, RpcError> {
        u128::try_from(quantity(&self.request(method, json!([])).await?)?)
            .map_err(|_| RpcError::Result("a fee past u128".into()))
    }

    /// `eth_sendRawTransaction`.
    pub async fn send_raw(&self, raw: &[u8]) -> Result<B256, RpcError> {
        let answer = self
            .request(
                "eth_sendRawTransaction",
                json!([format!("0x{}", hex::encode(raw))]),
            )
            .await?;
        answer
            .as_str()
            .and_then(wire::parse_hash)
            .ok_or_else(|| RpcError::Result("not a hash".into()))
    }

    /// `eth_getTransactionReceipt`: none while the transaction is pending.
    pub async fn receipt(&self, hash: B256) -> Result<Option<Receipt>, RpcError> {
        let r = self
            .request("eth_getTransactionReceipt", json!([wire::write_hash(hash)]))
            .await?;
        if r.is_null() {
            return Ok(None);
        }
        let field = |name: &str| {
            r.get(name)
                .ok_or_else(|| RpcError::Result(format!("a receipt without {name}")))
        };
        let logs = field("logs")?
            .as_array()
            .ok_or_else(|| RpcError::Result("logs".into()))?
            .iter()
            .map(log)
            .collect::<Result<_, _>>()?;
        Ok(Some(Receipt {
            success: small(field("status")?)? == 1,
            block_number: small(field("blockNumber")?)?,
            block_hash: field("blockHash")?
                .as_str()
                .and_then(wire::parse_hash)
                .ok_or_else(|| RpcError::Result("blockHash".into()))?,
            logs,
        }))
    }

    /// The book's `configOf(marketId)`: the market's current C (OLO_INDEXING 1.1).
    pub async fn config_of(
        &self,
        book: Address,
        market: u32,
        block: BlockRef,
    ) -> Result<U256, RpcError> {
        let out = self
            .call(
                None,
                book,
                &calldata([0x74, 0x6d, 0x0e, 0x06], &[U256::from(market)]),
                U256::ZERO,
                block,
            )
            .await?;
        word_at(&out, 0)
    }

    /// The book's `tokenAddr(id)` (OLO_INDEXING 1.3).
    pub async fn token_addr(
        &self,
        book: Address,
        id: u32,
        block: BlockRef,
    ) -> Result<Address, RpcError> {
        let out = self
            .call(
                None,
                book,
                &calldata([0x6a, 0xaf, 0xca, 0xa9], &[U256::from(id)]),
                U256::ZERO,
                block,
            )
            .await?;
        address_word(&out, 0)
    }

    /// The book's `orderOf(C, pos)`: tick, open, filled, isBid, owner.
    pub async fn order_of(
        &self,
        book: Address,
        c: U256,
        pos: u32,
        block: BlockRef,
    ) -> Result<(u32, U256, U256, bool, Address), RpcError> {
        let out = self
            .call(
                None,
                book,
                &calldata([0x2d, 0x61, 0xa2, 0xf7], &[c, U256::from(pos)]),
                U256::ZERO,
                block,
            )
            .await?;
        let tick = u32::try_from(word_at(&out, 0)?).map_err(|_| RpcError::Result("tick".into()))?;
        Ok((
            tick,
            word_at(&out, 1)?,
            word_at(&out, 2)?,
            !word_at(&out, 3)?.is_zero(),
            address_word(&out, 4)?,
        ))
    }

    /// The book's `orderWord(C, pos)`: a position's raw word under a version's C, zero where the book never wrote
    /// (v1-core `OloSlots.orderSlot` keys it by the whole C).
    pub async fn order_word(
        &self,
        book: Address,
        c: U256,
        pos: u32,
        block: BlockRef,
    ) -> Result<U256, RpcError> {
        let data = calldata([0xd5, 0x32, 0xe8, 0x77], &[c, U256::from(pos)]);
        word_at(&self.call(None, book, &data, U256::ZERO, block).await?, 0)
    }

    /// The book's `batchOf(C, maker, slot)`: a maker's slot under a version's C, its main word and settlement word.
    pub async fn batch_of(
        &self,
        book: Address,
        c: U256,
        maker: Address,
        slot: u16,
        block: BlockRef,
    ) -> Result<(U256, U256), RpcError> {
        let data = calldata(
            [0xf4, 0xf7, 0xab, 0x2f],
            &[c, address_arg(maker), U256::from(slot)],
        );
        let out = self.call(None, book, &data, U256::ZERO, block).await?;
        Ok((word_at(&out, 0)?, word_at(&out, 1)?))
    }

    /// An ERC-20's `allowance(owner, spender)`.
    pub async fn allowance(
        &self,
        token: Address,
        owner: Address,
        spender: Address,
        block: BlockRef,
    ) -> Result<U256, RpcError> {
        let data = calldata(
            [0xdd, 0x62, 0xed, 0x3e],
            &[address_arg(owner), address_arg(spender)],
        );
        word_at(&self.call(None, token, &data, U256::ZERO, block).await?, 0)
    }

    /// A clone's `owner()`.
    pub async fn owner(&self, clone: Address, block: BlockRef) -> Result<Address, RpcError> {
        address_word(
            &self
                .call(None, clone, &[0x8d, 0xa5, 0xcb, 0x5b], U256::ZERO, block)
                .await?,
            0,
        )
    }

    /// A clone factory's `implementation()`.
    pub async fn implementation(
        &self,
        factory: Address,
        block: BlockRef,
    ) -> Result<Address, RpcError> {
        address_word(
            &self
                .call(None, factory, &[0x5c, 0x60, 0xda, 0x1b], U256::ZERO, block)
                .await?,
            0,
        )
    }

    /// The FlipStrategyFactory's `strategyOf(clone)` (BROKER_HOSTING "FlipStrategy"): the clone's strategy, zero for none.
    pub async fn strategy_of(
        &self,
        factory: Address,
        clone: Address,
        block: BlockRef,
    ) -> Result<Address, RpcError> {
        let data = calldata([0x12, 0x0b, 0x19, 0x12], &[address_arg(clone)]);
        address_word(
            &self.call(None, factory, &data, U256::ZERO, block).await?,
            0,
        )
    }

    /// A FlipStrategy's `legPairOf(C, pos)`: the pair whose leg it last rested at the position, none for none.
    pub async fn leg_pair_of(
        &self,
        strategy: Address,
        c: U256,
        pos: u32,
        block: BlockRef,
    ) -> Result<Option<u32>, RpcError> {
        let data = calldata([0x25, 0x81, 0x16, 0xe2], &[c, U256::from(pos)]);
        let out = self.call(None, strategy, &data, U256::ZERO, block).await?;
        let pair_id = small_word(&out, 1, "pairId")?;
        Ok((!word_at(&out, 0)?.is_zero()).then_some(pair_id))
    }

    /// A FlipStrategy's `pairOf(C, pairId)`: the pair's bidPos, askPos, bidTick and askTick, and whether it is live in
    /// C's version.
    pub async fn pair_of(
        &self,
        strategy: Address,
        c: U256,
        pair_id: u32,
        block: BlockRef,
    ) -> Result<([u32; 4], bool), RpcError> {
        let data = calldata([0x88, 0x02, 0x02, 0xae], &[c, U256::from(pair_id)]);
        let out = self.call(None, strategy, &data, U256::ZERO, block).await?;
        let pair = [
            small_word(&out, 0, "bidPos")?,
            small_word(&out, 1, "askPos")?,
            small_word(&out, 2, "bidTick")?,
            small_word(&out, 3, "askTick")?,
        ];
        Ok((pair, !word_at(&out, 4)?.is_zero()))
    }

    /// A periphery contract's `book()` (OLO_ROUTER; IBROKER): the book it serves.
    pub async fn book_of(&self, contract: Address, block: BlockRef) -> Result<Address, RpcError> {
        address_word(
            &self
                .call(None, contract, &[0x05, 0xa8, 0xda, 0x72], U256::ZERO, block)
                .await?,
            0,
        )
    }

    /// A router's `weth()` (OLO_ROUTER): the WETH its swaps wrap and unwrap.
    pub async fn weth_of(&self, router: Address, block: BlockRef) -> Result<Address, RpcError> {
        address_word(
            &self
                .call(None, router, &[0x3f, 0xc8, 0xce, 0xf3], U256::ZERO, block)
                .await?,
            0,
        )
    }
}

/// A clone's runtime code (periphery `CloneFactory`): an EIP-1167 proxy of `implementation` with `owner` after it, 65
/// bytes.
pub fn clone_code(implementation: Address, owner: Address) -> Vec<u8> {
    let mut code = hex::decode("363d3d373d3d3d363d73").unwrap_or_default();
    code.extend_from_slice(implementation.as_slice());
    code.extend_from_slice(&hex::decode("5af43d82803e903d91602b57fd5bf3").unwrap_or_default());
    code.extend_from_slice(owner.as_slice());
    code
}
