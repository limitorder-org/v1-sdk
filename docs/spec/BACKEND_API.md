# API

The backend's public API: market data, quotes, transaction builds, orders, account reads and a WebSocket. It
follows Binance spot's shape where the chain allows, and says where it cannot. Documents of this repository are named
bare (TRANSACTIONS.md); `IS X.md` names `v1-indexing-service/docs/X.md`, and OI is OLO_INDEXING, the book's
specification, `v1-periphery/docs/OLO_INDEXING.md`. "core" before a function is the book's contracts, v1-core;
olobook-core is the SDK's library of the book's rules. A **task** is one running instance of the backend: when several
serve the API behind its one address, two requests of a client can reach two of them.

## 1. Conventions

### 1.1 Transport and versions

- HTTPS JSON under `/v1/{chain}/…`, where `{chain}` is the chain id (`56`), or `{chainId}:{book}` when the backend
  serves more than one book on that chain. `GET /v1/info` names each chain by its `chainId`, its `book` (the book's
  address) and its `path`, what a request writes as `{chain}`. WebSocket at `/v1/{chain}/ws`.
- **`v1` is not final.** A release may add, change or remove an endpoint, a parameter, a field or a form of build.
  Every change a client can see is in the changelog, `API_CHANGELOG.md` beside this document, under the release that
  brings it; `GET /v1/info` gives the backend's version, the chains, and each chain's indexing service `generation`
  and `reducerVersion`. A client MUST accept a field and an enumeration value it does not know.
- **The OpenAPI document.** `GET /v1/openapi.json` answers this API's OpenAPI 3.1 document, `openapi.json` beside this
  one, of the version that serves it: every path with its parameters, its body, its answers and its errors, for client
  generators and request checks. It gives their forms and this document their meaning; tests hold the two forms, the
  document's and the server's, equal in both directions. A WebSocket's messages are in 6 alone.
- **Contracts, for discovery.** Each chain of `/v1/info` also lists the contracts its deployment follows: `router`,
  `brokerFactory` and `flipFactory`, the FlipStrategyFactory (addresses), and `weth`, `{ address, tokenId }`: the
  router's WETH and the book's id of it. Each is null until the chain's state is loaded, as `generation` is, and where
  the deployment has none (`weth` also while the book has not registered the router's WETH). They are for an SDK's own
  configuration, which its caller writes once and checks against the published addresses: an SDK's checks before signing
  hold every build to the addresses its caller configured, never to this answer (TRANSACTIONS.md 5).
- **The backend's version**, `version` in `/v1/info`, is the release that answers: `X.Y.Z`, or `X.Y.Z-PRE` for a
  pre-release. A build that is no release says `0.0.0-dev`, alone or with `+` and its commit's first 7 hex digits.
- No API keys: reads and builds use public chain data. Rate limits per source IP, stricter on builds.
- **Builds are for current SDKs.** A thin SDK refuses to sign what its checks do not know (TRANSACTIONS.md 5), so a
  build in a form newer than the SDK that asked would stop at its signature. Every build body but a swap's, which no
  SDK signs (3.7), may carry `sdkVersion`, the SDK's version as `major.minor.patch`; one below **0.8.0** is refused,
  whatever the build (`400`, `-1100`, `details.param` `sdkVersion`), and its client upgrades. A body without
  `sdkVersion` comes from no SDK and gets the builds a current one gets. Reads take no version. A form that an SDK's
  checks must learn ships in the SDK first and in the backend after, whose lowest version then becomes that SDK's.

### 1.2 Encoding

| Value | JSON |
| --- | --- |
| token amounts | decimal string of the token's smallest unit (wei), no sign: `"1500000"` |
| prices | `tick` (number, OI 1.2) and `price`: a decimal string of whole quote tokens per whole base token, `P(tick) × 10^(decimals(base) − decimals(quote))`, rounded down to 18 places and written with exactly 18 (`"2.503000000000000000"`); null when either token's decimals are unknown (IS SYNC.md 5.3) |
| addresses, hashes | lowercase `0x` hex. A request's address is lowercase, or as its EIP-55 checksum writes it; any other mix of cases is refused |
| `orderId`, a pool order's id | `pos \| tag << 206` (OI 1.4) as `0x` and 64 lowercase hex digits, the same in an answer, a body and a query: `0x0001000c80000000000000000000000000000000000000000000000000000007`. A request's in any other form is refused |
| the native token, where a field may name it (3.6 `insufficientBalance`, 3.7, 4.4 `swap`) | `0xeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee`, ERC-7528's address, read in any case. The zero address names no token |
| times | unix milliseconds (as Binance) |
| block numbers | JSON numbers |

A request names a price by `tick`, or by `price`, a decimal string above 0 in the unit above, which the backend turns
into the tick **not better for the user**: a buy's limit rounds down to a maker tick, a sell's up (olobook-core
`engine::ladder::limit_tick`). A buy priced above the highest maker price gets the highest maker tick, and a sell priced
below the lowest maker price the lowest, each better for the user than the price; a buy priced below the lowest maker
price, or a sell above the highest, has no maker tick on the user's side of the price and is refused with `-1100`
(`details.param` `price`), never moved past it. A build shows the tick it holds in `enforced.limitTick` (3.6).

**An order's name.** An answer and a body name an order by one object, `order`, beside its market: `{ kind, version,
pos, slot, index }`, `version` the version of the market it rests in. `kind` is `"pool"` with `pos`, its position;
`"batch"`, a sub-order, with `slot` and `index`; or `"slot"`, a slot whole, with `slot`. The fields its kind does not
have are null in an answer, and null or left out in a body, so an `order` read in an answer goes into a body as it is.
A sub-order and a slot are their maker's (OI 5.3): in a build, the wallet's or, with `via`, the clone's. Where a row is
itself an order (4.3, a level's orders in 2), the five fields are the row's own, and `GET order` (4.3) takes them, but
for `kind`, as parameters of its own.

A pool order also has an id, `orderId` (above), which a request may give in place of its name. The id does not say its
market, which the request names, and one whose tag is none of that market's versions' at the view is refused (`400
-1100`, `details.param` `orderId`). That does not catch every id of another market: the tag is a version's number, fee
and maker share, so two markets can have equal ids (OI 1.4). Such an id, sent with the wrong market, names the order at
its position in that market, which can be another order of the caller's. A client keeps an order's `marketId` with its
`orderId`.

### 1.3 Markets and symbols

`GET /v1/{chain}/exchangeInfo` lists the markets the backend serves, `{ view, listing, markets: [...], next }`, in
market id order, a page at a time: up to `limit` markets (1 to 1,000, default 1,000), those with an id above `after`
when it is given. `next` is the `after` of the next page, or null when no market follows. Each has:

- `marketId`, `version` (current), `base` and `quote` (address, `tokenId`, the book's registry id of the token, symbol,
  `name`, decimals; the last three as the indexing service read them from the token, each null when unreadable or not
  read yet, IS SYNC.md 5.3: one not read when the token was registered can come with a later block, and once read it
  does not change);
- `feePpm`, `makerBps`, `sigFigs`, `minQuote`, `tickSpacing`, `proprietary`: the current version's terms;
- `symbol`, and `default` (boolean);
- `versions`: every version of the market, oldest first, `{ version, feePpm, makerBps, time }`, its fee and maker share
  for life (OI 1.1) and the block time of the log that made it, the listing or a change of fee or share. A row's
  `version` below the market's names an older version, whose terms are here;
- `listedTime`: the block time of its listing.

`listing` holds the book's listing settings (OI 1.7), as Binance's `exchangeFilters` hold its exchange-wide rules:
`{ fee, feeFloorPpm, makerBps, pairs }`, the listing fee (native wei, what a listing pays now; a listing transaction
reads it again when it is signed), the global fee floor and default maker share, and `pairs`, the token pairs with a
floor or share of their own, `[{ token0, token1, feeFloorPpm, makerBps }]`, the two addresses in ascending order and
each value null where the pair sets none. `listing` is null when the view holds no book settings (olobook-core's
`BookState::settings`); a loaded state starts with the book constructor's (IS SYNC.md 7.1, the first start's
`book_settings` row), so a loaded chain's `exchangeInfo` gives the object.

A **symbol** is `BASE-QUOTE`, from the tokens' symbols in upper case. When two of the chain's tokens share a symbol,
each of them is written `SYMBOL.0xabcd`, with the first two bytes of its address; a token whose symbol is null is
written by its whole address. So a market's `symbol` is never null, but it can change: when a token's symbol is read
after the market was listed, and when a later token has the same symbol. A client keeps a market by its `marketId`. A
symbol is a name for people, not an identity: two pairs can still be written alike, by tokens of one
symbol whose addresses begin with the same two bytes. A **pair** is its base token's address and its quote token's, in
that order, and its **default market** is its non-proprietary market with the lowest id. A request's `symbol` names the
pair whose markets are written with it, and that pair's default market; when the markets written with it are of more
than one pair, the request is refused (`400 -1100`, `details.param` `marketId`), never read as one of them, and the
client names the market by its id. Every request that takes `symbol` also takes `marketId`, and names its market by one
of the two: both together are refused (`400 -1100`, `details.param` `symbol`).
Proprietary markets appear only with `includeProprietary=true`: a request that does not say gets `false`, whatever
the indexing service's own `include_proprietary` (IS CONFIG.md 4), and a read the backend passes on to the indexing
service names `includeProprietary` explicitly, so that its default is this one.

### 1.4 Views and consistency

The backend serves from its SDK's state, which follows the indexing service's stream. A response carries
`view: { generation, block, hash, time }`, the state it was read from, except these, which carry none:

- `trades` and `klines` (2), `order`, `openOrders`, `allOrders` and `myTrades` (4.3), and `rebates` (5.4) carry
  `asOfBlock` in its place: their rows are the indexing service's at the block it read them at (or, for `klines`, the
  backend's own candles, complete up to that block, which can stay below the newest block its fills job read while
  the job catches up), which places them; the view's block only bounds the indexing service's read from below
  (`minBlock` below; IS API.md 1.4);
- `/v1/info`, `/v1/openapi.json` (1.1) and `/v1/ready` (1.7) are the task's, not one chain's state, and the
  Telegram alerts' paths (`POST /v1/alerts/tg` and `POST /v1/alerts/tg/unlink`, 5.5) the bot's;
- an error's body (1.5).

A WebSocket message carries its own `view` (6).

- **`minBlock`.** Any request may carry it. A view below it answers `409 not_synced`. Each task follows the stream on
  its own, so two tasks may answer from different blocks and a client's next request may reach one that is behind; a
  client that must not see its views go back passes the last `view.block` it saw. The Telegram alerts' paths read no
  view and ignore `minBlock`.
- **Generations.** When the indexing service's `generation` changes (a resync or a rebuild, IS SYNC.md 7.7), each task
  reloads, answering reads from its previous view until the new one is ready. A response carries
  the generation of the view it was read from; once a task has switched, cursors of the old one are refused with
  `410 stale` (1.6).

### 1.5 Errors

Body: `{ "code": number, "msg": string, "details": object | null }`, as Binance's. `msg` is words for a person;
`details` is null unless its row names its fields.

| HTTP | code | When |
| --- | --- | --- |
| 400 | -1100 | a malformed or out-of-range parameter, a required one left out, or an unknown or repeated one (a query parameter or a body field; `details.param`, below); a build without a bound its request requires (3.6; `details.missing`); a request that names its market or its order twice, or by a symbol written for markets of more than one pair (1.3), `details.param` a field that names one |
| 400 | -1100 | a `via` that the view does not know as a clone of `from`, in any build and in a quote (3.1); `details.param` `via` |
| 400 | -1013 | `unenforceable`: a bound the request does not read, or one the chain would not hold for the calldata built (TRANSACTIONS.md 1; `details.constraint`) |
| 400 | -2010 | a LIMIT_MAKER that would cross at the view's block (TRANSACTIONS.md 3, "Crossing") |
| 400 | -2011 | nothing to cancel, amend or claim: the order is not the user's, not live, or has nothing to claim |
| 400 | -2020 | the book cannot fill the request: nothing of it, or not the whole of an amount that must fill whole (an exact output, a swap's `amountIn`); `details.param` the amount, and for a swap `details.maxAmountIn` (3.7) |
| 404 | -1121 | an unknown market or symbol; an unknown chain or path |
| 404 | -2013 | no order of the address matches `GET order` (4.3) |
| 405 | -1020 | a method the path does not take: a build (3.6, 3.7) asked with `GET`, or another path with `POST` |
| 409 | -1007 | `not_synced`: the view is below `minBlock` (`details.syncedBlock`, the view's block) |
| 410 | -1008 | `stale`: a cursor or order reference of an older generation |
| 429 | -1003 | over the rate limit |
| 413 | -1100 | a request body above 16 KiB (7; `details.param = "body"`) |
| 500 | -1000 | an internal error |
| 503 | -1001 | a request to a chain whose state the task has not loaded yet; a build while the task reloads that chain, or on a chain that is not ready, `details.reason` naming its reason of 1.7 (`the chain is not ready: indexer_paused`); an RPC read with no agreement (too few of the chain's RPC providers return the same answer); a read that needs the indexing service (`trades`, the order reads of 4.3, `history` 4.4, `openOrderList` 4.5, `account` 5.1, `brokers` 5.3, `rebates` 5.4) when it cannot be read. A read of the task's view is never refused because its chain is not ready or the indexing service is unreachable or paused: it answers from the view. `details.reason` says which, in words |

`details.param` is a field's name as the request writes it. A field inside `order` is named by its path, `order.index`,
and anything wrong in a ladder's `orders` as `orders`.

`GET /v1/info`, `GET /v1/ready` and `GET /v1/openapi.json` read no query.

**The engine's refusals.** A build the engine refuses (olobook-core's `BuildError` and `EngineError`; the book's
refusals of a take, OI 3) answers as follows. `the amount` is the request's amount parameter, `quantity` or
`quoteOrderQty` (3.2), or a swap's `amountIn` (3.7).

| Refusal | Answer |
| --- | --- |
| a request no row of 3.1 allows | 400 -1100, `details.param` the parameter that makes it none |
| a request that needs two main transactions (a ladder that changes some sub-orders and drops others, or one of a slot that rests in an older version, TRANSACTIONS.md 3, "Ladders") | 400 -1100, `details.param` `type` |
| a ladder's `mask` that is not the indices its call acts on | 400 -1100, `details.param` `mask` |
| a build without a bound its request requires (TRANSACTIONS.md 1: a take's, an amend's `maxIn`), or a ladder's modify without its `mask` | 400 -1100, `details.missing` every one it lacks, `details.param` the first of them (3.6, "A bound left out") |
| a bound the request does not read (refused first: TRANSACTIONS.md 1); a hard constraint no allowed entry enforces | 400 -1013, `details.constraint` |
| a deadline at or before the time of the view's block (TRANSACTIONS.md 3, "Deadline") | 400 -1100, `details.param` `deadline` |
| nothing to cancel, amend or claim | 400 -2011 |
| an order of a kind the request does not take: a sub-order for a claim (TRANSACTIONS.md 3, "A batch claim names its slot"), a slot for an amend or a cancel | 400 -1100, `details.param` `order.kind` |
| an amend (3.6) to a tick that is no maker tick; of a Flip to Make leg, to one that leaves its pair's bid not below its ask | 400 -1100, `details.param` `tick` or `price`, the one given |
| an amend to a `quantity` worth less than `minQuote` at its new tick, be it what the order rests already; of a Flip to Make leg, to one above 2^112 − 1 | 400 -1100, `details.param` `quantity` |
| an amend of a Flip to Make leg whose strategy cannot act: the clone is paused, or the strategy's seat on it is missing, expired, or without an action or the market the call needs; `msg` says which | 400 -1100, `details.param` `via` |
| a `recipient` on a request that reads none, or one the router refuses (TRANSACTIONS.md 3, "Recipient") | 400 -1100, `details.param` `recipient` |
| a `maxFlips` on a request that reads none, or one above 64 (3.3) | 400 -1100, `details.param` `maxFlips` |
| a `version` on a LIMIT_MAKER, which never takes (3.6) | 400 -1100, `details.param` `version` |
| a LIMIT_MAKER that would cross | 400 -2010 |
| a market the view does not hold | 404 -1121 |
| a version the view does not hold; an amend of an order whose version is not the market's current one (`MarketFrozen`); a rest whose market word is not its market's current one (`UnknownMarket`) | 400 -1100, `details.param` `version`; for an order's version `order.version`, or `orderId` when that names it, its tag none of the market's versions' (1.2) |
| no order the request could fill; an exact output the book cannot meet, the book's `FokNotFilled`; a swap's `amountIn` that the best take does not spend (3.7) | 400 -2020, `details.param` the amount |
| an order that a ladder rests at a tick that is no maker tick, or whose `quantity` is worth less than `minQuote` there | 400 -1100, `details.param` `orders` |
| an amount worth less than `minQuote` at its tick, or less than one whole unit of the best order it could fill and of those at most 100 bps worse; FOK's tolerance past 2^77 − 1; an amount at the `AmountOverflow` threshold; the book's `ZeroSize`, `AmountOverflow` and `SellBelowFee` | 400 -1100, `details.param` the amount |
| an `order/build` that rests at a tick that is no maker tick (`TickOutOfRange`) | 400 -1100, `details.param` `limitTick` |
| no free position for a place; every position a rest probes busy (`SlotBusy`): the view's state, which a later block may change | 503 -1001 |
| arithmetic past the book's bounds; a mode bit the entry does not take (`BadFlags`): the backend's fault | 500 -1000 |

A `503` names its cause in `details.reason`; a `500` names none, and its `details` is null. The backend logs both with
their chain, their block and their cause.

### 1.6 Lists

Lists page by the indexing service's opaque cursors where they come from it (IS API.md 1.6), and by the backend's own
opaque cursors otherwise, with the same bindings: the list, the filters and the generation. `exchangeInfo` and the
tickers page by market id (1.3, 2) and `brokers` by a clone's address (5.3), which are bound to none of them.

### 1.7 Readiness

`GET /v1/ready` is the task's readiness and each chain's, which the load balancer's health check
asks. It answers `{ "ok", "chains": [{ "chainId", "book", "ok", "reason" }] }`, one entry per configured chain in the
configuration's order: `ok` true and `reason` null for a chain that is ready, else `ok` false and `reason` one of:

| `reason` | When |
| --- | --- |
| `loading` | the chain's state is not loaded yet |
| `reload_too_long` | a reload has run longer than its grace, a configured time |
| `indexer_unreachable` | the task has not heard from the chain's indexing service in the last 30 seconds; not while the chain reloads |
| `indexer_paused` | the last `status` its indexing service told is `paused` (IS API.md 1.3, 4.3), and it streamed no block since; not while the chain reloads |
| `lagging` | its view is more than a configured number of blocks, set per chain, behind the chain's head: the newest of the indexing service's `chainHead` and `syncedBlock` and of the highest block that as many of the chain's healthy RPC providers as an agreement needs (1.5) reached at the last health check, within the last 15 seconds; not while the chain reloads |

A chain gets one reason, the first in this order that holds; while a reload runs, only its grace is checked. The answer
is `200` with `"ok": true` while at least one chain is ready, and `503` with `"ok": false` while none is. On a chain
that is not ready, reads answer from its view and builds answer `503` (`-1001`, 1.5).

It takes no parameter, carries no `view`, and is not rate limited.

## 2. Market data

Depth and tickers read the backend's state at its view, so one response is one block. Trades and klines are read
where their rows say.

| Endpoint | Parameters | Answers |
| --- | --- | --- |
| `GET depth` | `symbol` or `marketId`; `limit` (5 to 1,000, default 100); `merged` (default false: the pair's markets merged into one book); `version` (one market's version, not with `merged`; `-1100` for one the market does not have); `crossing` (default false: orders that cross the opposite side are included); `orders` (default false: each level with its orders, below) | `{ view, bids: [[price, tick, baseAmount]], asks: [...], jitBids, jitAsks }`: resting orders of every version, or of `version` alone (the levels a take of that version can reach, 3.4), at their ticks before fees, levels best first. Crossing orders are left out unless `crossing=true` (IS STATE.md 5). `jitBids` and `jitAsks`, levels as `bids`', are the JIT orders of the market's (or the pair's) Flip to Make pairs: each flip-pending leg's fill shown on its pair's other side at that leg's tick, of what a flip would add to it (IS ALGORITHMS.md 7.3), best first, up to `limit` a side. They are in no book: neither in `bids` and `asks` nor in any top, mid or USD price (IS ALGORITHMS.md 2), since a take on the book cannot fill them, only a take from the wallet that carries the flip, as quotes and builds do where it pays (3.3). They rest in the market's current version: with `version` an older one, they are empty. With `orders=true`, each level carries its orders (below) |
| `GET trades` | market or none; `includeProprietary` (1.3); `before` (a page's `next`), or `after` (an oldest-first page's `next`) or `fromBlock`, at most one of them; `limit` (1 to 1,000, default 500) | `{ asOfBlock, trades, next }`: fills, the market's or every market's, a page at a time, from the indexing service's fill list (below); each `{ id: "<block>.<logIndex>.<subIndex>", marketId, price, tick, base, quote, time, isBuyerMaker, tx, takerOwner, maker, makerOwner, rebate, version }`, `isBuyerMaker` true when the order filled is a bid, `takerOwner` the wallet behind the take, the take's owner (IS API.md 3.3 `takerOwner`; IS EVENTS.md 7.2: a router take's sender, else the taker's attribution, a Broker clone's owner), `maker` the account whose order filled, the wallet or one of its Broker clones (4.3; IS API.md 3.3 `maker`), `makerOwner` the wallet behind it (IS API.md 3.3 `owner`; IS EVENTS.md 1.4: a Broker clone's owner, else the account itself), `rebate` the fill's maker rebate, quote wei (IS ALGORITHMS.md 6, per fill), and `version` the market's version the fill took |
| `GET klines` | market; `interval` (required: `1m`, `5m`, `15m`, `1h`, `4h`, `1d`); `startTime`, `endTime` (unix milliseconds); `limit` (1 to 1,000, default 500) | `{ asOfBlock, klines }`, each candle Binance's array form `[openTime, open, high, low, close, baseVolume, closeTime, quoteVolume, trades]`, from fills: price `P(tick)` written as 1.2's `price`, base `units × 10^q`, quote `quoteDown(base, tick)`, in wei; `closeTime = openTime + interval − 1` ms |
| `GET ticker/24hr` | market or none; `includeProprietary` (1.3) | a market's `{ view, symbol, marketId, lastPrice, bestBid, bestBidTick, bestAsk, bestAskTick, mid, priceChangePercent, count, quoteVolume, quoteVolumeUsd, quoteFee, baseUsdPrice, quoteUsdPrice }`, or `{ view, tickers, next }` of every market when none is named, a proprietary one only with `includeProprietary=true` (1.3). Without a market, `after`, `limit` and `next` page the list as `exchangeInfo`'s (1.3); beside one, `after` and `limit` are refused (`-1100`). A ticker holds IS ALGORITHMS.md 2's prices (best bid and ask with crossing orders), written as 1.2's `price`, and 3's numbers, `priceChangePercent` the change × 100 and `quoteVolumeUsd` the volume in USD (null without a USD price) floored to 8 and 2 places (IS ALGORITHMS.md 1.4), `count` the takes and `quoteVolume` their quote before fees, in wei; `quoteFee` their fees, the maker's and the protocol's parts together, in quote wei (IS ALGORITHMS.md 3); `baseUsdPrice` and `quoteUsdPrice` the tokens' USD prices per whole token (IS ALGORITHMS.md 4), floored to 18 places, null without one |
| `GET ticker/price` | market or none; `includeProprietary` (1.3) | `{ view, symbol, marketId, price }`: the last price; or `{ view, tickers, next }` of every market, a proprietary one only with `includeProprietary=true`. Without a market, `after`, `limit` and `next` page the list as `exchangeInfo`'s (1.3); beside one, `after` and `limit` are refused (`-1100`) |

**Trades** are the indexing service's fill list (IS API.md 5.2): the market's, or without one its fill feed, every
market's, a proprietary market's fills only with `includeProprietary=true` (1.3); a fill of a market the task's view
does not hold yet is listed, its market not yet known to be proprietary. It is read at or above the task's view
(`minBlock`, IS API.md 1.4), `asOfBlock` the block it read it at, and its cursors are the service's, passed on as they
are (1.6), as `openOrders`' (4.3). Without `after` and `fromBlock` a page is the newest fills, below `before` when
given, and `next` is null at the oldest. With `fromBlock` it is the oldest fills from that block on, and with `after`
those above that cursor, up to `asOfBlock`; its `next` is its last row's cursor; on an empty page, the request's own
`after`, or null for a `fromBlock` request, which a client asks again. Asking again with `next` follows the fills as
they come, as Binance's `historicalTrades` does from a `fromId`. The fills of the newest blocks can change with a reorg
(IS API.md 1.6, "Reorgs"): a client that keeps them reads the last blocks again. `limit` counts the service's fills, so
a page without a market holds fewer when it leaves a proprietary market's out, `next` standing past them.

**A level's orders.** With `orders=true`, each level of `bids`, `asks`, `jitBids` and `jitAsks` carries a fourth
element, the orders that make it up, whose `quantity` sum to its `baseAmount`: `[price, tick, baseAmount, orders]`. A
level of `bids` or `asks` holds its resting orders, each `{ marketId, version, kind, pos, slot, index, maker, owner,
quantity }`: `kind`, `pos`, `slot` and `index` as an order's (4.3), `maker` the account holding it, the wallet or one of
its Broker clones (4.3), `owner` the wallet behind it (IS EVENTS.md 1.4: a Broker clone's owner, else the account
itself), and `quantity` its open amount, base wei; by market, version and kind (pool orders first), then position
(`pos`, or `slot`, `index`, then `maker`). A JIT level holds its JIT orders, each `{ marketId, maker, owner,
orderListId, quantity }`: `maker` the clone whose leg is flip-pending, `owner` its owner, `orderListId` its pair
(`"<clone>:<pairId>"`, 4.3) and `quantity` `n − o` (IS ALGORITHMS.md 7.3); by market, clone, then pair id. A side lists
at most 5,000 orders: its levels end before the first whose orders would pass that. `@depth` and `@depth@crossing` carry
levels alone.

**Klines** come from the backend's database only: the candles of the final fills, and those of the fills above the final
watermark, both written by the backend's fills job from the indexing service's fill feed (IS API.md 5.2). They carry
`asOfBlock`, the block the candles are complete up to, in place of the task's view; while the job catches up, it can
stay below the newest block the job read, and the candles of later blocks come once it has read them all. It is null
before the job has started the deployment's watermark, and the first block of the indexing service's history (its fill
feed's `meta.historyFrom.block`, IS API.md 1.3) − 1 from then until its first pass. Spans are aligned to the unix epoch
(UTC): a `5m` span starts at a multiple of 300 seconds. With `startTime`, the candles are the first `limit` from the
first span starting at or after it; without, the latest `limit`; either way up to the span holding `endTime`, by default
the latest candle (now in block time, IS ALGORITHMS.md 1.2, never the wall clock: no candle is later than `asOfBlock`).
A longer interval is built from 1-minute candles: the first open, the last close, the highest high, the lowest low, and
summed volumes and trade counts. A minute with no fill has no candle; clients carry the previous close. A candle's
`trades` counts fills, as `trades` lists them, and its `quoteVolume` sums their quotes, each `quoteDown(base, tick)`.
`ticker/24hr` counts takes and sums their quotes before fees, each rounded once over the take (IS ALGORITHMS.md 3): over
the same takes, its `count` is at most the candles' `trades`, and its `quoteVolume` at least theirs, by at most a wei a
fill.

## 3. Quotes and builds

### 3.1 Legal requests

Every take or order request of `GET quote` and `POST order/build` is one row of this table (a swap by its tokens is
3.7's). Any other combination is refused with `-1100`, naming the parameter. "Book entries" means the book's own entry
for a wallet (`via` none), or the clone's entry of the same intent for `via` a clone (TRANSACTIONS.md 2).

| `type` | `timeInForce` | `funding` | `via` | Market | Entry | Can rest |
| --- | --- | --- | --- | --- | --- | --- |
| `MARKET` or `LIMIT` | `IOC` or `FOK` | `wallet` | none | one market (3.3) | router `swap`, or `swapRoute` of one hop when the take carries flips (3.3): the **router rows** | never |
| `MARKET` or `LIMIT` | `IOC` or `FOK` | `book_only`, `book_then_wallet` | none or a clone | one market | book `take` | never |
| `LIMIT` | `GTC` | `wallet`, `book_only`, `book_then_wallet` (a clone: not `wallet`) | none or a clone | one market | `place` when it does not cross at the view, `takeThenRest` when it does (TRANSACTIONS.md 3, "Crossing") | yes: what does not fill rests at the limit |
| `LIMIT_MAKER` | `GTC` | as `LIMIT GTC` | none or a clone | one market | `place`; refused with `-2010` when it would cross at the view (TRANSACTIONS.md 3, "Crossing") | yes: all of it |

- **`MARKET`** is a take with the user's confirmed limit (3.5).
- **Without `timeInForce`**, a `MARKET` is `IOC` for an exact-in request and `FOK` for an exact-out one (3.2), and a
  `LIMIT_MAKER` is `GTC`, the only one it takes. A `LIMIT` has no default: without it, it is refused (`400 -1100`,
  `details.param` `timeInForce`).
- **Exact out is `FOK`.** A take that fixes its output (buy `quantity`, sell `quoteOrderQty`) is built only with
  `FOK`: with `IOC` a partial fill delivers less than the target, which the router's `amountOut ≥ X` refuses (3.5).
- **`IOC` and `FOK` never rest.** A `LIMIT` with `IOC` or `FOK` is a take whose every list entry is within the limit
  price; it is never built as `place` or `takeThenRest`.
- **Refused combinations.** `MARKET` with `GTC`; `LIMIT_MAKER` with `IOC` or `FOK`; an exact-out take with `IOC`;
  `funding = wallet` with a clone (the clone rejects WALLET); `LIMIT GTC` or `LIMIT_MAKER` with `quoteOrderQty`, since
  `place` and `takeThenRest` take a base amount only (core `takeThenRest`: base mode only).
- **Clones.** `via` is an address that the view knows as a clone of `from`; any other is refused (1.5). The view knows a
  clone from the block it was made in on, so a client that has just made one sends that block as `minBlock` (1.4).
- **Deadline.** `deadline` is accepted only on the router rows (TRANSACTIONS.md 3).
- **Recipient.** `recipient`, who receives the output, is accepted only on the router rows: every other entry pays the
  wallet that sends it, or its account (TRANSACTIONS.md 3, "Recipient"). Without it the output goes to `from`.

### 3.2 Amounts: exact in or exact out

A take names one amount, `quantity` (base) or `quoteOrderQty` (quote), and what it fixes. An order fills whole units of
`10^q` of its own `q` (OI 1.2), and neither the book nor the router adjusts an amount: a base-mode take fills at most
its encoded amount `A` of base, and a quote-mode take pays or receives at most `A` of quote (core `_finishTake`). The
engine therefore encodes `A` and FOK's `maxLeft` itself, at the view, by OLO_INDEXING 6 "Building a take" (periphery
`docs/OLO_INDEXING.md`):

| Request | Exact | Mode, encoded `A` | FOK `maxLeft` | With FOK, the chain guarantees | Rounding the user accepts |
| --- | --- | --- | --- | --- | --- |
| buy `quantity` = X | out | base mode. `A = B'`: the smallest amount `≥ X` the list's orders fill in whole units, which they then fill exactly | `A − X` | base received `≥ X` | **extra base** `A − X` |
| buy `quoteOrderQty` = Q | in | quote mode, `A = Q` | the larger of `Q − paid` and the list's largest stop bound | quote paid `≥ Q − maxLeft`, and `≤ Q` | **unspent quote**, at most `maxLeft` |
| sell `quantity` = X | in | base mode. `A = E ≤ X`: what the list's orders fill of `X` in whole units; `X − E` is not sold | 0 | base sold `= A` | **unsold base** `X − A` |
| sell `quoteOrderQty` = X | out | quote mode. `A` = a budget `≥ X` whose walk receives at least `X` | at most `A − X` | quote received `≥ X`, and `≤ A` | **extra quote** up to `A − X`, for the extra base it sells |

- **Dust.** What an exact input leaves is dust when it is less than one unit of an order whose price is at most twice as
  bad as the take's `averagePrice`, a buy's at most 2 × it and a sale's at least half of it: an order the take fills,
  used up or not, or one still open within its limit. An order past that says nothing about dust, even one the take
  fills. Anything more is missing depth: the book ran out of orders. Dust is taken up only by an order at most 100 bps
  worse than that average, so `unspent`, `maxUnspent` and `maxUnsold` can be what a finer order further away would fill.
- Prices are bounded by the entries' ticks in every row.
- With `IOC` (exact in only, 3.1), there is no FOK, so nothing guarantees a least amount: the take may fill less. Its
  `A` is encoded the same way.
- **`A > 0`.** The router reads an amount of 0 as "all of `amountIn`" (periphery `_takeParams`), so a sell encoded with
  `A = 0` would sell up to `amountIn`, not up to `X`. Every take of these rows is built with `A > 0`, one that carries
  flips too. The swap build alone sends 0, since all of `amountIn` is what it sells (3.7).
- `maxLeft` and the stop bounds are computed at the view. A book that moved so that the take cannot meet its guarantee
  makes a `FOK` take revert (`FokNotFilled`); the user's bounds are never loosened to let it through.
- On the router, `amountOut` is at least the guaranteed output of an exact-out request (`X`), and the user's `minOut`
  otherwise. `amountIn` is at most the user's `maxIn`.

### 3.3 One market, its gas, the flips of its pairs, and the take in an answer

The backend builds every request on **one market**, one version of it (3.4), as one take: the request's market, or the
pair's default (1.3), or for a swap the one with the best take (3.7). It splits no request across a pair's markets or
versions and routes none through an intermediate token: a thick SDK may search such routes as a preview, and no SDK
signs one. A pair with no market answers `-1121`.

**Gas counts.** A take pays gas for every order it fills. A quote, a take build and a swap build pick the orders to fill
with that gas counted: a small order is passed over when its better price saves less than its gas costs. They compare a
market's versions, and a swap its markets, net of gas in the same way (TRANSACTIONS.md 3, "Picking orders"). The amounts
in an answer are the tokens' alone, with no gas taken off. Beside them, `estimated.gas` (below) is what the router call
is estimated to use: 72,600, and what its orders and flips add. A leg and what its flip adds are one order. To compare
an answer with another venue's, price the gas of both. A token whose transfers do more work than a plain ERC-20's adds
to it, which `simulation.gasUsed` (3.6) shows.

**Flips.** A filled leg of a Flip to Make pair waits for a flip, which moves its fill to the pair's other leg. Anyone
may run it, and the router can run it right before the take that fills that leg: these are the JIT orders of `GET
depth` (2). A take from the wallet picks them as it picks any order, the flip's gas counted with the order's, with no
parameter to ask for it, in `GET quote`, on the router rows of `order/build` and in the swap build alike:

- **The caller's limit.** `maxFlips`, 0 to 64, by default 64, is the most flips the take may carry; with 0 it carries
  none and is router `swap`. It is read where a take can carry flips: `GET quote` with `funding` `wallet`, the router
  rows of `order/build`, and `swap/build`. A build is given the `maxFlips` its quote was given: with another one its
  take may not meet the bounds the quote suggested.
- **What it changes.** The main transaction is router `swapRoute` with one hop in place of `swap`. Its bounds, its
  approval and its `enforced` are the same.
- **What an answer says.** `estimated.flips` (below) lists them, and a build's `simulation.gasUsed` counts their gas.
- **When one fails.** By inclusion another taker may have flipped the pair, or its owner moved or cancelled it. The
  router skips that flip, and the take goes on down its list, inside the same bounds: an exact input fills from the
  other orders it names, or less; an exact output that they do not meet reverts whole.

A take on the book itself (`funding` `book_only` or `book_then_wallet`, a clone's, a `LIMIT GTC` that crosses) carries
no flip: only the router runs one.

**The take in an answer.** A quote (3.4), an `order/build` that takes (3.6) and a swap build (3.7) describe their take
on the view by one object, `estimated`. It is an estimate: the chain may have moved by inclusion, and what holds the
call then is a build's `enforced` (3.6).

| Field | Value |
| --- | --- |
| `fills` | the orders it fills, in that order, each `{ tick, base, quote }`: the order's tick, the base filled in whole units of its `10^q` (OI 1.2), and `quote = quoteDown(base, tick)`, before the fee, as IS API.md 3.3's fill. They may sum to a little less than the take's quote, which rounds their exact sum once (OI 3) |
| `flips` | the flips it carries, each `{ orderListId, strategy, tick, quantity }`: the pair (`"<clone>:<pairId>"`, 4.3), the FlipStrategy the router calls, the leg's tick, where it fills, and what the flip adds to the leg, base wei; `[]` when it carries none |
| `amountIn` | what the taker pays, wei: a buy's quote **with the fee in it**, a sale's base |
| `amountOut` | what the taker receives, wei: a buy's base, a sale's quote **with the fee taken off** |
| `averagePrice` | the take's quote / base **before the fee** (IS ALGORITHMS.md 2), as a `price` (1.2); null when nothing fills or a token's decimals are unknown |
| `fee` | the take's fee, quote wei (OI 3) |
| `gas` | what the router call is estimated to use (above), a number; null for a take on the book itself |

A buy's quote before the fee is thus `amountIn − fee`, and a sale's `amountOut + fee`. Gas is in none of the amounts.

### 3.4 GET quote: a preview

Parameters: market or pair, `side`, `quantity` or `quoteOrderQty`, `timeInForce` (`FOK` for an exact output; for
an exact input `IOC`, the default, or `FOK`), `funding` (default `wallet`), and optionally `slippageBps` (0 to 10,000,
default a configured value, 50 unless set), `maxFlips` (3.3), and `from` and `via` (a clone of `from`; `via` only with
`from`). With `from`, the quote leaves out the orders of the request's maker, the wallet or the clone it goes `via`,
as its build does (TRANSACTIONS.md 3, "Own orders"), so that its fills are the build's at the same view. Without it the
quote is of every order, and may hold the caller's own, which its build then leaves out: their results can differ.
A quote takes no limit and no version: it walks to the depth the request needs and picks its version itself (below),
and suggests the limit (`suggestedBounds`). A quote within a limit, or of one version, is a thick SDK's to make on its
own book; a thin SDK refuses one before it asks, never sending a quote that would ignore them.

Answers:

- `view`;
- `marketId` (3.3) and `version` (below);
- `estimated`: the take (3.3, "The take in an answer");
- `suggestedBounds`: absolute bounds for 3.5, each computed at the view. Each is wide enough for the take quoted and for
  the one that price alone picks, so that the build of the same request at the same view passes them whatever gas costs
  by then (TRANSACTIONS.md 3, "Picking orders"):
  - `limitTick`: the maker tick of the average price moved by `slippageBps` against the user, `averagePrice × (10,000
    + slippageBps) / 10,000` for a buy and `× (10,000 − slippageBps) / 10,000` for a sell, rounded as 1.2 rounds a
    `price`; never tighter than either take's worst fill, a buy's highest tick or a sell's lowest; null when nothing
    fills;
  - for `funding = wallet`, the router's `maxIn` and `minOut`; null for the book's own funding. For an exact input
    `minOut` is the smaller `amountOut` of the two takes × (10,000 − `slippageBps`) / 10,000, rounded up, and `maxIn`
    the most that either pays at that `limitTick` with its own amount. For an exact output `maxIn` is the larger
    `amountIn` of the two × (10,000 + `slippageBps`) / 10,000, rounded up, and `minOut` its amount, its tolerance being
    `A − X`. They hold the take as a whole, where `limitTick` holds each fill: a build encodes them as the router's
    `amountIn` and `amountOut`, though every fill at `limitTick` would pay more or give less;
  - at a `slippageBps` of 10,000 they hold nothing of what an exact input receives (TRANSACTIONS.md 1, "Slippage");
  - the rounding the request needs (`maxExtraOut`, `maxUnspent` or `maxUnsold`, 3.2), the larger of the two takes':
    `A − X`, `A` the amount encoded; the unspent quote, or with `FOK` the encoded `maxLeft`, which the build's check of
    `A − maxLeft ≥ Q − maxUnspent` needs; `X − A`.

**One version.** A take fills the orders of one version of its market (OI 6, "Building a take"); another version's
orders, at their own fee, need a take of their own, which v1 does not add. The quote walks each version with live orders
on the side it takes, the flips it may carry counted in the market's current version, and keeps the best take: the one
that fills more of the request's amount, dust aside (3.2), unless it gives no more than the other; then the one that
gives more for what it pays, net of gas, then the one with fewer flips, then the higher version (TRANSACTIONS.md 3,
"Better"). So a version that fills less can be the one quoted, when it gives as much. An amount less than one unit of
the best order goes on to the next at most 100 bps worse that can give one. `fills` are that version's only, so a quote
can fill less than `GET depth` shows: depth is the market's book, every version's resting orders (IS ALGORITHMS.md 1.3).

A quote is a **preview**: an estimate at its view, made by the backend. Its `slippageBps` exists only to suggest bounds;
a build of 3.6 takes none. Such a build refers to no quote: it computes again at its own view, from the request and the
bounds the user confirmed (3.5), so its fills may differ from the quote's while staying inside those bounds.

### 3.5 Absolute bounds, confirmed by the user

A thin SDK holds no book, so it cannot check a backend's price, nor how much rounding a list needs: the orders' `q` is
not in the calldata. It can check that what it signs stays inside bounds the user saw and accepted. So every take build
(the `IOC` and `FOK` rows, and a `LIMIT GTC` that crosses) carries **absolute bounds**, each a number the user
confirmed. Every other build reads the bounds TRANSACTIONS.md 1's table gives its request (an amend's `maxIn`, for one),
and refuses a bound it does not read (`-1013`), never builds as if it were not given:

| Bound | Rows | What the SDK checks in the calldata |
| --- | --- | --- |
| `limitTick` (or `price`) | every take | every list entry's tick within it; a rest at it |
| `maxIn` (token wei) | required on the router rows and an amend; optional on a book take, a `LIMIT` and a deposit (TRANSACTIONS.md 1) | the most the call can spend, from the wallet and the book account alike, `≤ maxIn`: the router's `amountIn`, else the bound TRANSACTIONS.md 2 derives from the calldata; not in it: a Flip to Make pair's other leg put back at its tick by an amend (3.6) |
| `minOut` (token wei) | required on the router rows; optional on a book take | the least the call receives `≥ minOut`: the router's `amountOut`, and `≥ X` for an exact-out request; a book take's FOK in the output's unit or the ticks' bound (TRANSACTIONS.md 2) |
| `deadline` (unix seconds) | optional, the router rows only | the router's deadline in the future and at most it |
| `maxExtraOut` | exact out: buy `quantity`, sell `quoteOrderQty` (FOK, 3.1) | `X ≤ A ≤ X + maxExtraOut` and `maxLeft ≤ A − X` (a buy's `maxLeft = A − X`) |
| `maxUnspent` | exact in, buy `quoteOrderQty` | `A ≤ Q`, and `amountIn ≤ Q` on the router; with FOK, `A − maxLeft ≥ Q − maxUnspent` |
| `maxUnsold` | exact in, sell `quantity` | `A ≤ X` and `X − A ≤ maxUnsold`; with FOK, `maxLeft = 0` |
| `version` | every take, and a `LIMIT GTC` that crosses at the view (its fills are a take) | the take's market word names the request's market, with that version's tag (3.4) |
| `recipient` (an address) | optional, the router rows only | the router's recipient is this address; without it, the user |
| `maxFlips` (a number) | optional, the router rows only | the call carries no more flips than this; without it, any number (3.3) |
| (none: fixed) | every take | `A > 0` (3.2); the main transaction is router `swap`, router `swapRoute` of one hop with its flips (3.3), or a book or clone entry |

The quote (3.4) gives the `version` and suggests each of the others from the engine's encoding at its view
(`suggestedBounds`), as absolute amounts. The flow:

1. The client asks for a quote and shows it, with its version and its suggested bounds: the price limit, and the
   rounding (extra, unspent or unsold) the request needs.
2. The user confirms or edits those bounds. The SDK keeps the confirmed values locally, apart from anything a response
   later says.
3. The client builds with exactly those bounds, every one the user confirmed. A build without a bound its request
   requires is refused, naming every one it lacks (3.6, "A bound left out"): the numbers come first, from the quote.
4. Before signing, the SDK recomputes every check of the table from the calldata, against the bounds it kept, not
   against the response's `enforced` (TRANSACTIONS.md 5). A bound it was not given, or a check it cannot make, means
   it does not sign.

A dishonest backend can still quote a poor price, or ask for more rounding than a list needs. But the user sees both
before confirming, and what is signed cannot be worse than what the user confirmed. A client that has its own RPC
provider can also run the simulation of TRANSACTIONS.md 5 there, to see the amounts the calldata gives at that block
from a source the backend does not control.

### 3.6 POST order/build and the other builds

What a user builds after confirming the bounds of 3.5: every build but the swap build (3.7).

| Endpoint | Body |
| --- | --- |
| `POST order/build` | `from`, the market, `side`, `type`, `timeInForce` (required for a `LIMIT`; the others' defaults: 3.1), the amount (`quantity` or `quoteOrderQty`, 3.2), `limitTick` or `price` (required for every take and every `LIMIT`), `version` (required for every take, and for a `LIMIT GTC` that crosses at the view, whose fills are a take: the quote's, 3.4; refused on a `LIMIT_MAKER`), `maxIn` and `minOut` (required on the router rows), `maxExtraOut`, `maxUnspent` or `maxUnsold` (required where 3.5 lists them), `funding`, `deadline`, `via` (a clone of `from`, or none), `approval` (`exact` or `unlimited`); on the router rows only, `recipient` (an address, default `from`: who receives the output, 3.1), `maxFlips` (3.3), `nativeIn` and `nativeOut` (booleans, default false: the WETH side paid in as native ETH, `msg.value` the router's `amountIn`, or paid out as native ETH, TRANSACTIONS.md 2, 5) |
| `POST order/amend/build` | `from`, the market, the order, its new `tick` or `price`, `quantity` (what it rests after the amend, not its total: below), `funding`, `maxIn` (required), `via` |
| `POST order/cancel/build`, `POST order/claim/build` | `from`, the market, the order, `release` (where what it frees goes: `book`, the default, the book account, which is the clone's with `via`; or `wallet`), `via` |
| `POST ladder/build` | `from`, the market, `slot`, `orders` (four entries by index, each `{ side, tick, quantity }` or null), `mask` (a number 0 to 15, bit i is index i: the indices the ladder's call acts on, required for a modify: TRANSACTIONS.md 3, "Ladders"), `funding`, `via` |
| `POST account/deposit/build` | `from`, `token` (the token's address), `amount` (above 0), `via` (a clone of `from`, or none), `approval` (`exact` or `unlimited`) |
| `POST account/withdraw/build` | `from`, `token`, `amount` (above 0 and below 2^256 − 1, TRANSACTIONS.md 2), `via` |

Every body may carry `sdkVersion` (1.1), and carries every bound of 3.5 the user confirmed: besides the order build's
own, `limitTick`, `maxIn`, `minOut`, `maxExtraOut`, `maxUnspent`, `maxUnsold` and `deadline` may be in any body of the
table, each held or refused as TRANSACTIONS.md 1's table says for the request. The market is `marketId`, or `symbol`,
whose default market it names, never both (1.3).

**The order** that an amend, a cancel or a claim is for is `order`, or for a pool order its `orderId`, whose tag gives
its version, never both (`400 -1100`, `details.param` `orderId`; 1.2). An amend and a cancel name one order, a claim a
pool order or a whole slot, never a sub-order (TRANSACTIONS.md 3, "A batch claim names its slot"). A cancel of a
sub-order, paid to the wallet:

```json
{
  "from": "0x1111111111111111111111111111111111111111",
  "marketId": 9,
  "order": { "kind": "batch", "version": 1, "slot": 4, "index": 2 },
  "release": "wallet"
}
```

A body's own `version` is in `order/build` alone, the version its take fills: an order's is inside `order`. So a
`LIMIT_MAKER`, which never takes, is refused with one (`400 -1100`, `details.param` `version`). A `LIMIT GTC` may give
one whether or not it crosses, since only the view tells, and it is read when it does. An amend's `price` is its new
price.

**An amend's `quantity`** is what the order rests after the amend, base wei, and not its total. Unlike the new quantity
of Binance's amend, it does not count what has filled: an order of 10 that has filled 4, amended to `quantity` 8, rests
8, and its `origQty` is then 12 (4.3). It rests that much whatever has filled by inclusion, so what fills between the
view and the amend's inclusion comes on top.

**What rests is rounded down.** The book stores a resting amount below 2^30 base wei as it is, and of a larger one the
first 9 or 10 significant digits (`toUnits`, OI 1.2); it takes nothing for what it drops. So an order, an amend or a
ladder can rest a little less than the `quantity` sent, and an `origQty` be below it.

**An amend that changes nothing**, its tick and stored amount the order's own and no unclaimed fill left for it to pay,
is built and reverts on the chain (`NoChange`), as `simulation` tells. A Flip to Make leg's with `quantity` exactly what
the leg rests succeeds: the strategy makes no call to the book for it.

**An amend of a Flip to Make leg** keeps the order in its pair (4.5). The request is the same; `main` calls `amendPair`
on the FlipStrategy of the clone `via`. An order is a leg when that strategy takes it for one at the view, however it
was placed (TRANSACTIONS.md 3, "Amending a leg"). `openOrderList` lists each live pair's legs (4.5); an order's own
`orderListId` does not tell (4.3). Any other order is amended alone, also one whose `orderListId` names an ended pair.

- `main` first flips the pair's unclaimed fills, at the pair's ticks as they are, then rests the order at its new tick
  with `quantity`, rounded down as any resting amount is (above). The other leg keeps its tick, and rests what it holds
  after the flip. A fill too small to add a stored unit to the leg it would flip into, or to rest there, does not flip:
  the order's own such fill is paid to the clone's book account.
- Fills of the other leg flip into the order, and `quantity` counts them: what they bring above it goes to the clone's
  book account and leaves the pair. To keep it all in the pair, send what the order rests (`origQty − executedQty`,
  4.3) and what the flip adds, the `quantity` of the pair's `pending` on the order's side (4.5). An amend also flips
  fills that `pending` leaves out, those below the policy's minimum or of a disabled policy: they are in the other
  leg's `claimable` (4.3).
- An order that has filled whole by inclusion, or that another transaction cancelled or moved out of the pair, is
  rested again with `quantity`, paid as a new order is, within `maxIn`.
- The pair's bid stays below its ask (1.5). To move both legs up, amend the ask first; to move both down, the bid.
- Amend one leg of a pair at a time. `main` names both of the pair's ticks, so an amend built before another of the
  same pair is included can put the other leg back at its old tick: build the next once the last is included. Putting it
  back can take its token from the clone's book account and then, with `book_then_wallet`, from the wallet, up to the
  wallet's allowance to the clone, and `maxIn` does not count it.

A cancel or a claim of a leg acts on that order alone, and its pair stays live. After a cancel, the next flip of the
other leg's fills rests the leg again at the pair's tick. Claimed fills do not flip.

**A ladder's** `side` is `BUY` or `SELL`, its `quantity` an amount (1.2). The backend picks its call (post, modify or
cancel) from the slot's state at the view, as TRANSACTIONS.md 3, "Ladders", says: a modify only for a request whose
`mask` names exactly the indices it changes, never a replace, and a request that both changes and drops sub-orders
refused.

**A deposit or a withdrawal** carries no market: an account is per token. Their answers are those of every build: a
deposit has its token's approval group (TRANSACTIONS.md 4), a withdrawal none; `enforced.maxIn` is a deposit's `amount`
(TRANSACTIONS.md 2, "Deposits and withdrawals").

Each answers:

- `view`;
- `transactions`: in order, each `{ kind: "approve_reset" | "approve" | "main", chainId, from, to, value, data }`:
  - exactly one `main`, last;
  - before it, one **group** `[approve_reset?, approve]` for each token that `main` pulls from the wallet and whose
    allowance for the spender `main` pays through is below that token's need (TRANSACTIONS.md 4). A token `main` does
    not pull from the wallet has no group, nor does a token whose allowance suffices;
  - the base token's group before the quote token's;
  - a group's `approve` names that token and spender; its `approve_reset`, only right before that `approve`, names
    the same token and spender with amount 0.

  No transaction is a permit: v1 builds none (TRANSACTIONS.md 4). One build is one order: a request that would need
  two main transactions is refused (`-1100`), never split across them. The backend may answer several builds for one
  confirmation; the SDK lets at most one `main` reach a signature (TRANSACTIONS.md 5). No `nonce` and no gas fields:
  the wallet sets them;
- `batch`: the same `transactions`, in the same order, as one EIP-5792 request: the object a client passes to its
  wallet's `wallet_sendCalls` as it is, `{ version, chainId, from, atomicRequired, calls: [{ to, value, data }] }`, in
  that standard's encoding, not 1.2's (`chainId` and `value` in hex). `version` is `"2.0.0"`. `atomicRequired` is false:
  the calls sent one by one are the transactions sent one by one, so a wallet without atomic batches takes it too, and
  a client that wants all or nothing sets it to true. A client sends `transactions` or `batch`, never both;
- `enforced` (TRANSACTIONS.md 1, 2): what the chain enforces of this calldata, decoded from it, `{ limitTick, maxIn,
  minOut, deadline }`: the worst tick a take's entries name or the tick an order rests at, the most of the input token
  spent and the least of the output token received (wei, 1.2), and the router's deadline (unix seconds); each null
  where the entry has none. A ladder's is all null: it pulls its escrows per token, each whole (TRANSACTIONS.md 2),
  which no one `maxIn` holds and its approval groups name (TRANSACTIONS.md 4);
- `estimated`: the take on the view (3.3, "The take in an answer"), for a `LIMIT GTC` that crosses its take alone and
  not its rest; null for a build that takes nothing;
- `crosses`: for a `LIMIT GTC` or a `LIMIT_MAKER`, whether it crosses at the view (TRANSACTIONS.md 3, "Crossing"), so
  false in any answer to a `LIMIT_MAKER`, which crossing refuses (`-2010`); null for every other build;
- `expectedOrder`: for a `place`, the name (1.2) of the order it would make at the view: the market's current version
  and the position the build picked (OI 6, "Picking a position"), neither a promise (below); null for every other build;
- `expectedPair`: for an amend of a Flip to Make leg, its pair as `main` would leave it at the view, no promise either:
  `{ orderListId, bidTick, bidPrice, bidQty, askTick, askPrice, askQty }`, as a `pair_updated` of `GET history` names
  them (4.4), `bidQty` and `askQty` what each leg would rest, `"0"` for an empty one; null for every other build;
- `simulation` (TRANSACTIONS.md 3, "Simulation"): what `transactions` did when all of them ran in order, each on what
  the ones before it left, on the state of the view's block. An approval still to be sent therefore does not keep
  `main` from being tried. `{ ok, block, failed, revertReason, gasUsed, insufficientBalance }`:
  - `ok`: whether every transaction succeeded; `block`: the view's;
  - `failed`: the index in `transactions` of the first that did not succeed; null when all did, or when none was run;
  - `revertReason`: that one's reason, `Error(string)`'s text, else the revert data in hex; null without either. It is
    cut at 1,024 bytes: of the text in UTF-8, a character cut in two left out, or of the revert data;
  - `gasUsed`: the gas `main` used, a JSON number; null unless `ok`. An estimate at that state, for comparing builds and
    not a gas limit;
  - `insufficientBalance`: when not `ok`, each token of which `from` holds less than `main` can pull, its balance at the
    view: `[{ token, balance, required }]`, native ETH by its address (1.2); `[]` otherwise. A token whose balance the
    backend cannot read once the simulation failed is left out.

  A failed simulation refuses nothing: `transactions` are what they would be had it passed.

**A bound left out.** A build without a bound its request requires (3.5; TRANSACTIONS.md 1) is refused: `400 -1100`,
`details.missing` every one it lacks, in TRANSACTIONS.md 1's order (`limitTick`, `maxIn`, `minOut`, the rounding bound,
then `version`), or a ladder's `mask` (TRANSACTIONS.md 3, "Ladders"), and `details.param` the first of them. So an
answer always holds a whole build.

```json
{
  "code": -1100,
  "msg": "maxIn, minOut and version are required",
  "details": { "param": "maxIn", "missing": ["maxIn", "minOut", "version"] }
}
```

A client that wants a take's numbers before it confirms anything asks `GET quote` (3.4): its `estimated` is the take,
and its `version` and `suggestedBounds` are what `order/build` requires of it. An amend has no quote, and needs none:
its `maxIn` is enough at its new `quantity` for a sale, and for a buy at that × its new price, rounded up, in quote wei
(TRANSACTIONS.md 2).

**Which version an order lands in.** A `place`, and the rest of a `takeThenRest`, land in the market's version current
**at inclusion** (core `_checkCurrent`, `takeThenRest`'s `_current`). When the market moves to a new version between
the build and inclusion, the order rests there, with that version's fee and share. Its order id (`pos | tag`, OI 1.4)
is then known only from its `Placed`. A take fills the orders of the version its params name (the request's
`version`, 3.4), old versions included.
A place's `expectedOrder` names the version and the position at the view; neither is a promise.

### 3.7 POST swap/build

A swap of one token for another by their addresses, for a caller that is no OloBook SDK: an aggregator, a solver, a
wallet's own swap screen. It needs no quote first and no market. The backend picks the market, turns the slippage into
absolute bounds at its view, and answers them with the calldata that holds the chain to them; the caller takes that
answer or leaves it (TRANSACTIONS.md 1, "Slippage"). It is an exact input from the caller's wallet, always through the
router; an exact output is `order/build`'s.

| Field | Given | What |
| --- | --- | --- |
| `from` | required | who pays the input and sends `main`: a wallet, or a contract that calls the router itself |
| `tokenIn`, `tokenOut` | required | the tokens' addresses, either one the native token's (1.2) |
| `amountIn` | required | what to sell, wei: above 0 and below 2^112 |
| `marketId` | optional | this market alone, one of the two tokens' |
| `slippageBps` | optional | 0 to 10,000, by default `GET quote`'s (3.4): how far below `estimated.amountOut` the least output may be |
| `recipient` | optional | who receives the output, by default `from` (3.1) |
| `maxFlips` | optional | the most flips the take may carry, 0 to 64, by default 64 (3.3) |
| `deadline`, `approval` | optional | as `order/build`'s (3.6) |

```json
{
  "from": "0x1111111111111111111111111111111111111111",
  "tokenIn": "0x2222222222222222222222222222222222222222",
  "tokenOut": "0x3333333333333333333333333333333333333333",
  "amountIn": "1111000",
  "slippageBps": 50
}
```

**Which market.** Without `marketId` the backend compares every market of the two tokens, whichever of them is its base,
but the proprietary ones, and every version of each. It takes the best take of `amountIn`, as a quote does a version's
(3.4): the one that spends more of it, unless it gives no more `tokenOut` than another; then the one that gives more for
what it spends, after fees and net of gas (3.3); on a tie the one with fewer flips, the lower market id, the higher
version. A market whose gas is not priced is compared before gas. With `marketId` it compares that market's
versions alone; a proprietary market is used only when it is named. The swap is one take there: never split.

At most 16 takes are compared so, one a version of a market. A version counts when it has an order for the swap: one
that rests there and is not the sender's, or one that a flip would bring. When more than 16 count, over all the markets
the swap may take, each is first ranked by a simple take of `amountIn`: its best-priced orders one after the other, none
passed over for its gas and no flip carried. The simple takes are compared by the rule above, net of gas where the
market's gas is priced and with the same ties: the best of them comes first, then the best of the others, and so on, and
a version whose simple take fills nothing comes last. The first 16 have their whole takes compared. Each amount tried
for `maxAmountIn` (below) is ranked anew, so that a swap of it compares the same takes.

**All of it, or a refusal.** When the best take runs out of orders before `amountIn` is spent, the answer is `400 -2020`
with `details.maxAmountIn`, what that take spends, or less when a swap of as much would be refused in its turn: an
amount whose swap at that view is not refused. It is `"0"` when no market has an order, so that nothing can be swapped,
and null when a few tries find no such amount. The answer is so even where another market would spend all of `amountIn`,
since that one gives no more `tokenOut` for it, once gas is counted. A swap of what the refused take spends gives what
that take would have: less only by dust, or by what a take that uses less gas gives less. A swap that is built thus
never hides missing depth. What it can leave is **dust** (3.2): `unspent` is the part of `amountIn` that is less than
one unit of an order at most twice as bad as the take's average price, filled or still open, and that no order at most
100 bps worse than that average takes up. A finer order further away is left alone, but for one that the call lists
behind the others within `limitTick`, which fills with what is left. It stays with the payer.

The answer has `view`, `transactions`, `batch`, `enforced`, `estimated` and `simulation` as 3.6's builds do, and:

- `marketId`, `version`, and `side`, `BUY` or `SELL` of the market's base;
- `unspent`, above: the request's `amountIn` less `estimated.amountIn`, which is what the take spends of it.
  `estimated.amountOut` is what the take gives, the fee taken off. `enforced.maxIn` is the request's `amountIn`,
  `enforced.minOut` is `estimated.amountOut × (10,000 − slippageBps) / 10,000`, rounded up, and `enforced.limitTick` is
  the tick that `GET quote` suggests for the same slippage (3.4);
- `maxAmountIn`, the most `tokenIn` this calldata fills at the view, at least `amountIn`; and `amountsOffset`, where its
  amounts are: both for a caller that changes them (below).

```json
{
  "view": { "generation": 7, "block": 26590000, "hash": "0x9f…c4", "time": 1797811200000 },
  "marketId": 9,
  "version": 1,
  "side": "SELL",
  "unspent": "1000",
  "maxAmountIn": "5000000000000",
  "amountsOffset": 68,
  "transactions": [
    { "kind": "approve", "chainId": 8453, "from": "0x1111…1111", "to": "0x2222…2222", "value": "0", "data": "0x095ea7b3…" },
    { "kind": "main", "chainId": 8453, "from": "0x1111…1111", "to": "0x4444…4444", "value": "0", "data": "0x08f82c1a…" }
  ],
  "batch": {
    "version": "2.0.0", "chainId": "0x2105", "from": "0x1111…1111", "atomicRequired": false,
    "calls": [
      { "to": "0x2222…2222", "value": "0x0", "data": "0x095ea7b3…" },
      { "to": "0x4444…4444", "value": "0x0", "data": "0x08f82c1a…" }
    ]
  },
  "enforced": { "limitTick": 34333295, "maxIn": "1111000", "minOut": "2589440", "deadline": null },
  "estimated": {
    "fills": [{ "tick": 34334467, "base": "1110000", "quote": "2602583" }], "flips": [],
    "amountIn": "1110000", "amountOut": "2602452", "averagePrice": "2.344669369369369369", "fee": "131", "gas": 78800
  },
  "simulation": {
    "ok": true, "block": 26590000, "failed": null, "revertReason": null, "gasUsed": 78775, "insufficientBalance": []
  }
}
```

**Changing the amounts at run time.** A contract may learn its input only when it runs. The take sells whatever
`amountIn` its calldata holds then, so such a contract writes one word of `main`'s `data` and calls. The word is the 32
bytes at `amountsOffset`, counted from the first byte of `data`, its selector included: the least output in the upper 16
bytes, `amountIn` in the lower 16, each big-endian. The offset depends on the call built (68 in `swap`, 4 in
`swapRoute`), so it is read from the answer, never assumed.

```solidity
// minOut0 and amountIn0 are the answer's enforced.minOut and enforced.maxIn; amountIn is what the contract holds now.
uint256 minOut = (minOut0 * amountIn + amountIn0 - 1) / amountIn0;
assembly ("memory-safe") {
    mstore(add(add(data, 32), amountsOffset), or(shl(128, minOut), amountIn))
}
```

What the chain holds the changed call to:

- it spends at most the new `amountIn`, and gives at least the new least output or reverts. The least output does not
  follow `amountIn` by itself: left as built, it makes a smaller swap revert and lets a larger one do worse;
- every order it fills is at `enforced.limitTick` or better, whatever the word says;
- **a smaller amount** fills the best-priced of the same orders. Dust weighs more in it, so an amount near one unit
  may miss its least output;
- **a larger amount** fills on through the orders listed behind the first ones, up to `maxAmountIn` at the view. Past
  that the rest is not spent, and a least output scaled to the whole reverts the call.

The new `amountIn` is above 0 and below 2^112, as a built one is. The approval in `transactions` is for the `amountIn`
built: a larger one needs its own. With a native `tokenIn` the call's value MUST equal the new `amountIn` (`BadValue`
otherwise), and the router returns what is not spent to the caller, which must accept it.

**A payer that holds too little.** When `from` holds less than `amountIn` at the view, as an executor funded in the same
call does, the answer is the same and nothing is simulated: `simulation.ok` is false, `failed` null, and
`insufficientBalance` names `tokenIn` (3.6). The caller simulates the call that funds it on its own node.

**At inclusion.** The book may have moved. The take then fills from the other orders it lists, may spend less than
`amountIn`, and reverts when its output is below the least; it is not all or nothing on the input. An unspent ERC-20
never leaves the payer; unspent native ETH goes back to it, whoever the recipient is. At a `slippageBps` of 10,000
(TRANSACTIONS.md 1, "Slippage") `enforced.minOut` is `"0"`: the call succeeds whatever it received, even nothing, and
only the caller's own check can revert it. Its list can end in a bid at next to no price, which `maxAmountIn` counts, so
that a larger `amountIn` can sell the rest for nothing.

**Refusals of its own**, besides 1.5's:

| Refusal | Answer |
| --- | --- |
| no market of the two tokens, or a token the book has not registered | 404 -1121 |
| `tokenIn` and `tokenOut` the same, or the native token and the router's WETH: that is a wrap, which WETH's own `deposit` and `withdraw` make | 400 -1100, `details.param` `tokenOut` |
| a `marketId` that is not a market of the two tokens | 400 -1100, `details.param` `marketId` |
| a `tokenOut` known to take a fee on transfer, whose least output the chain would hold only nominally (TRANSACTIONS.md 2) | 400 -1013, `details.constraint` `minOut` |

## 4. Orders and transactions

The backend never sends a transaction and keeps no record of one. Until a transaction lands, it is the client's: the
wallet and the SDK hold it (4.1). Once its logs reach the indexing service, its orders are in the account reads (4.3).

### 4.1 Pending transactions, on the client

The SDK keeps each transaction it handed to the wallet on the device: its hash, its nonce and the request it was built
for, as the user made it.
It follows it with the wallet's own provider (EIP-1193), once per block:

| Status | When |
| --- | --- |
| `PENDING_TX` | no receipt yet |
| `FAILED` | a receipt with `status = 0` |
| `MINED` | a receipt with `status = 1`; its result is read (4.2) |
| `DROPPED` | no receipt, and `eth_getTransactionCount(from)` at the head is past the nonce: another transaction used it, so this one can never land |

- A receipt that a reorg removes is gone at the next read: the transaction is `PENDING_TX` again.
- To read the orders a `MINED` transaction made, the client passes the receipt's block as `minBlock` (1.4).
- A pending transaction is seen only on the device that sent it: another device sees its orders once they land.

### 4.2 A transaction's result, per entry

The SDK parses its own receipt with the user's logs of that transaction (IS EVENTS.md 3, in `olobook-core`), per the
entry it called:

| Entry | Logs | Order status |
| --- | --- | --- |
| `place`, clone `place` | `Placed` | `NEW`, with its order id from the log (version and position as they landed) |
| book `take`, router `swap`, router `swapRoute` of one hop (3.3) | `Take`s, none when nothing filled | `FILLED` when the amount is filled to its unit, else `EXPIRED` (IOC: the rest was not taken), with the fills. The amount is filled to its unit when what the take left, in the amount's unit, is at most its `maxLeft` (0 without FOK); in quote mode what it left is the budget not spent, and it is filled to its unit when one more unit of the last order it filled would pass the budget |
| `takeThenRest` | `Take` (none when nothing filled), then `Placed` when a rest was placed | `PARTIALLY_FILLED` with a rest order id; `NEW` with a `Placed` and no `Take` (nothing filled, all of it rests); `FILLED` with no `Placed`; `EXPIRED` with no `Placed` when the remainder was worth less than `minQuote` at the limit and stayed with the user (core `takeThenRest`, `_restsAt`) |
| `modify`, clone `amend` | `Claimed` (when fills were paid), `Modified` | `PARTIALLY_FILLED` when the call paid fills (a `Claimed`), else `NEW`; the order as modified |
| strategy `amendPair` | per leg whose fills flip, its `Claimed`, then the other leg's `Modified` or `Placed` and a `Flipped`; the order's `Modified`, or its `Placed` when the leg was empty, neither when it rests as asked already; `PairSet`, last | `PARTIALLY_FILLED` when the call paid fills of the order (a `Claimed` of it), else `NEW`; the order at the position and tick `PairSet` gives its side, resting the call's quantity as the book stores it. A leg placed again may take another position, and has then another order id |
| `cancel`, `claim` | `Claimed`, `Cancelled` | `CANCELED`, or the order as claimed |
| `manageBatchSubs`, clone `manageBatch` | `BatchUpdated` | each sub-order by its index (IS EVENTS.md 4.12) |
| `multicall`, clone `runBulk` | not read in v1 | none: v1 builds no `multicall` or `runBulk` and reads no outcome of one, as an SDK signs neither (TRANSACTIONS.md 2, "Not built in v1"); a clone's `depositToBook`, which calls the book's `multicall`, is read below |
| book `deposit` | `Deposit(user = from)` | `DEPOSITED { token, amount }`, the event's |
| clone `depositToBook` | `Ops(maker = clone)`, its `DEPOSIT` op (the clone calls the book's `multicall`; IS EVENTS.md 7.4) | `DEPOSITED { token, amount }`: the op's amount, and the request's token, whose registry id the SDK checks the op names |
| book `withdraw` | `Withdraw(user = from, to = from)` | `WITHDRAWN { token, amount }`, the event's |
| clone `withdraw` | `Withdraw(user = clone, to = the clone's owner)` (the clone calls the book's `withdrawTo`) | `WITHDRAWN { token, amount }`, the event's |

A successful receipt without the logs its entry must emit can only follow a contract change: it is reported as
`UNKNOWN_RESULT`.

### 4.3 GET order, openOrders, allOrders, myTrades

From the indexing service's account reads (IS API.md 6.2, 6.3): orders that landed. A client shows its own pending
transactions (4.1) beside them. Each read takes `address` (a wallet), reads the indexing service at or above the task's
view (`minBlock`, IS API.md 1.4), and carries `asOfBlock`, the block it read at.

- `openOrders`: the wallet's open orders (open, partially filled, and filled but not claimed), newest first;
  `allOrders`: its closed ones (claimed, settled, cancelled), newest closed first. Each takes a market (`marketId` or
  `symbol`, optional), `before` (a page's `next`) and `limit` (1 to 1,000, default 100) and answers `{ asOfBlock,
  orders, next }`, its cursors the indexing service's (1.6). The two lists together hold every order of the wallet:
  unlike Binance's, `allOrders` holds no open order.
- `order`: a market, and one order of it: `{ asOfBlock, order }`. A pool order is named by its `orderId`, or by
  `version` and `pos`, as a fill's `order` gives them (1.2); a batch sub-order by all four of `version`, `slot`, `index`
  and `maker`. A position holds one order at a time (OI 1.4). A sub-order is its maker's in its version (OI 5.3), so the
  wallet and its Broker clones, or two versions of the market, can each hold one at the same slot and index: `maker` is
  the account holding it, the wallet or one of its Broker clones at the view (an order's `maker`, below).

  Each of these is refused with `400 -1100`: `orderId` with any other of these fields (`details.param` `orderId`);
  `pos` with `slot`, `index` or `maker` (`pos`); a field left out of the name given, or no name (that field, or
  `orderId`); a `version` the market does not have at the view (`version`), or an `orderId` with the tag of none (1.2);
  a `maker` that is another account (`maker`).

  The order is looked for among the wallet's open orders of the market, up to 10,000 of them, then among its latest
  1,000 closed ones of the market; an order outside them answers `404 -2013`, as does none. Of the orders that rested
  in the place named, one after another, the latest found is the answer: the open one, else the latest closed.
- `myTrades`: the wallet's trades newest first, from its history's fills, market orders and swaps (IS API.md 6.3,
  `kinds=fill,market,swap`), with the same market, `before` and `limit` as `openOrders` and the same answer, `{
  asOfBlock, trades, next }`. `limit` counts the indexing service's history rows: a swap's row is one trade per take
  (below), so a page may hold more than `limit` trades; `next` is the service's cursor, passed on as it is. A fill of
  its order is `{ id: "<block>.<logIndex>.<subIndex>", isMaker: true, isBuyer (its order is a bid), marketId, price,
  tick, base, quote, rebate, time, tx, order, orderListId, version }`, `order` the order's name (1.2) and `orderListId`
  the order's, as below; a take of its own, a market order or each of a swap's takes (of the market, when one is
  named), is `{ id: "<block>.<logIndex>", isMaker: false, isBuyer, marketId, averagePrice (its quote / base before the
  fee, 1.2), firstPrice, firstTick, lastPrice, lastTick, base, quote, fee, time, tx, version }`. `version` is the
  market's version the fill or the take filled (IS API.md 6.3).

An order's fields follow Binance's where they exist:

| Field | Value |
| --- | --- |
| `orderId` | a pool order's id (1.2); null for a sub-order |
| `marketId` | its market |
| `kind`, `version`, `pos`, `slot`, `index` | its name's five fields (1.2): `pool` or `batch`, the version it rests in, a pool order's position, a sub-order's slot and index, null where they do not apply |
| `side` | `BUY` for a bid, `SELL` for an ask |
| `type`, `timeInForce` | `LIMIT` and `GTC`, a resting order's, whatever request placed it: the chain does not say whether a place was a `LIMIT_MAKER` |
| `price`, `tick` | its current tick and its price (1.2) |
| `origQty`, `executedQty` | its filled total and the amount it holds open (now while it is open; just before it closed once closed), and its filled total, base wei: `origQty − executedQty` is what still rests, as the book stores it (3.6, "What rests is rounded down"), after an amend too: it leaves `executedQty` as it is, and `origQty` becomes that and what the order now rests (3.6, "An amend's `quantity`"). `origQty` is null for a closed order that closed before the indexing service's history begins (`meta.historyFrom`, IS API.md 1.3) or in a month of history it has dropped: it no longer holds the row that closed the order, so the open amount then is not known (IS API.md 3.1 `closed.open`), and no other amount stands in for it |
| `status` | `NEW` (open), `PARTIALLY_FILLED`, `FILLED` (filled, claimed or settled), `CANCELED` |
| `claimable` | the base filled and not claimed yet (IS API.md 3.1 `unclaimed`) |
| `time`, `closedTime` | its creation's block time; its close's, null while it is open |
| `tx` | its creation's transaction |
| `maker` | the account holding it: the wallet or one of its Broker clones (IS API.md 3.1) |
| `flipPending` | a flip of its pair would claim its fill now (IS ALGORITHMS.md 7.3); false for an order that is no Flip to Make leg |
| `orderListId` | the Flip to Make pair the order was placed for, `"<clone>:<pairId>"` (IS API.md 3.1 `pair`), whether the order is open or closed and whether the pair is still live; null for any other order. The legs of the live pairs are the `orders` of `openOrderList` (4.5) |

### 4.4 GET history

`address` (a wallet); `kinds`, a comma list of the kinds below (default all; an unknown or repeated kind answers `400
-1100`, `details.param` `kinds`); a market (`marketId` or `symbol`) or a pair (`base` and `quote`, its tokens'
addresses: the pair's markets), at most one of them (`400 -1100` otherwise); `before` (a page's `next`) and `limit` (1
to 1,000, default 100). Answers `{ view, asOfBlock, rows, next }`: the wallet's history newest first, the indexing
service's merged list (IS API.md 6.3, IS ALGORITHMS.md 10) read at or above the task's view (IS API.md 1.4),
`asOfBlock` the block it read it at, with this API's encodings (1.2: times in unix milliseconds, `BUY` and `SELL`, a
price beside each tick) and its cursors the indexing service's (1.6). A row of a market matches the market or the pair
when its market does, a swap when one of its takes does.

Every row has `kind`, `id` (`"<block>.<logIndex>.<subIndex>.<seq>"`, its key in the indexing service's list), `time`,
`tx` (its log's), `marketId` and `version` (the market's version it is in; both null for a swap), and the fields of its
kind; an amount is wei, base or quote as named; `base` and `quote` are null where the indexing service gives none:

| `kind` | What | Its fields |
| --- | --- | --- |
| `fill` | a fill of one of its orders | `order` (its name, 1.2), `orderListId` (the order's, 4.3), `side`, `tick`, `price`, `base`, `quote`, `rebate` (this fill's, quote wei) |
| `claim` | a claim of one of its orders | `order`, `orderListId`, `side`, `tick`, `price`, `base` and `quote` (what it received), `rebate` (the maker part it was paid) |
| `cancel` | a cancel of one of its orders | `order`, `orderListId`, `side`, `tick`, `price`, `base` and `quote` (what it refunded) |
| `market` | a take of its own, not through the router | `side` (the take's), `base`, `quote`, `fee`, `take`: the take as `myTrades` writes one (4.3) |
| `swap` | a swap of its own through the router, at its last take | `swap: { sender, flowsKnown, tokenIn, amountIn, payer, tokenOut, amountOut, recipient, takes }`, the indexing service's (each side's fields null when not determined), `takes` each as `myTrades` writes a take. A side paid in native ETH has the native token's address (1.2) as its token, and its `payer` or `recipient` is null, since no log names it |
| `flip` | a flip that grew a leg of one of its Flip to Make pairs | `order` (the leg), `orderListId` (`"<clone>:<pairId>"`, 4.3), `side`, `tick` and `price` (the leg's), `fromVersion` (the version its fills were in), `quantity` (what the flip added to the leg, base), `legQty` (the leg's stored amount after it, base), `roundTrip` |
| `batch_settle` | a batch call that settled fills of its sub-orders | `order` (its slot, `kind` `slot`), `orders` (its sub-orders with fills settled), `base` (received by its bids), `quote` (by its asks), `fee` and `rebate` (the call's settled fees and maker part, quote) |
| `pair_hosted`, `pair_updated`, `pair_moved`, `pair_cancelled` | a Flip to Make pair hosted, amended or relocated in its version, moved to a newer version, or cancelled (IS EVENTS.md 5.6) | `orderListId`, `clone`, `pairId`, `bidTick`, `bidPrice`, `askTick`, `askPrice`, `bidQty` and `askQty` (its legs' stored amounts after the change; for a cancel, what each leg's cancel returned; base) |

When the indexing service cannot be read, the request answers `503 -1001` (1.5), `details.reason` `the indexing
service's history could not be read`; its cursors are refused as 1.6 says.

### 4.5 GET openOrderList

`address` (a wallet); a market (`marketId` or `symbol`, optional). Answers `{ view, asOfBlock, orderLists }`: the
wallet's live Flip to Make pairs, the live pairs of its Broker clones' strategies (IS EVENTS.md 5.6), by clone, then pair
id, as the indexing service holds them (IS API.md 6.7) at or above the task's view (IS API.md 1.4), `asOfBlock` the
block it read them at; not paged. As Binance's `openOrderList` lists an order list's linked orders, a pair is an order
list of its two legs:

- `orderListId` (`"<clone>:<pairId>"`, 4.3), `contingencyType` `"FTM"`, `clone`, `strategy`, `pairId`, `marketId`
  and `version` (the version the pair lives in);
- `bidTick`, `bidPrice`, `askTick`, `askPrice`: its legs' ticks and their prices (1.2);
- `orders`: its legs that hold an order, the bid's first, each an order of 4.3 with `storedQty`, the amount its latest
  placement, modify or flip stored, base wei (IS ALGORITHMS.md 11.5: `storedQty − (origQty − executedQty)` is what its
  fills took since it last grew), null when the indexing service no longer holds that row; an empty leg is absent, its
  tick still given above. An order the clone placed itself where a leg had rested and left, on its side at its tick, is
  listed as that leg, with its own `orderListId` null (4.3);
- `flips: { bid, ask }`, the flips that grew each leg over the pair's life, and `roundTrips` (IS ALGORITHMS.md 11.4);
  `roundTrips24h`, its round trips of the last 24 hours, null when the indexing service's history does not cover them;
- `hostedTime`, `hostedTx` and `hostedQty: { bid, ask }`: its hosting, and its legs' amounts right after it (base wei),
  each null when the indexing service holds no hosting row (a deployment it imported from a snapshot taken after the
  hosting); `updatedTime`, its last amend or relocation in its version, or null (IS ALGORITHMS.md 11.5);
- `pending`: the JIT orders a flip of the pair would add now, one per flip-pending leg (IS ALGORITHMS.md 7.3: a pair
  whose two legs both filled can have two), the bid leg's first, each `{ side, tick, price, quantity }`: on the other
  leg's side at its tick, in the market's current version, `quantity` `n − o`, what the flip adds to that leg, base wei;
  `[]` when neither leg is flip-pending. They are olobook-core's (`derived::balances::flip_pending`) at the task's view
  (`view`), the pair's legs as the view holds them.

When the indexing service cannot be read, the request answers `503 -1001` (1.5), `details.reason` `the indexing
service's Flip to Make pairs could not be read`.

## 5. Account

### 5.1 GET account

`address` (a wallet); `tokens` (optional): 1 to 100 token addresses, separated by commas. Answers `{ view, address,
asOfBlock, balances }`, one row per token, by token id. Without `tokens`, the rows are every token the indexing service
lists for the wallet (IS API.md 6.1), and the tokens of the deployment's markets, the first 1,000 by token id. The
indexing service lists the tokens in which the wallet or one of its Broker clones has a book account, at a balance of 0
too, and both tokens of the market of each order of theirs that is open or has fills to claim. A token that the wallet
holds and no market trades has no row. With `tokens`, the rows are the tokens named; one that is neither a market's nor
listed for the wallet is refused (`400 -1100`, `details.param` `tokens`). A row:

- `tokenId`, `token`, `symbol` (1.3);
- `wallet`: the ERC-20 `balanceOf`, `{ amount, block, hash }`, read through the agreeing providers at the view's block
  by its hash or served from the cache (5.2) with the block it was read at; null when no amount could be agreed on.
  WETH's row also has `native`, the chain's native balance, the same way;
- `book`, `claimable`, `locked`, `internal`, `flipPending`: the indexing service's (IS API.md 6.1), `asOfBlock` the
  block it read them at; `"0"` for a token it does not list; `book` and `internal` null while the indexing service's
  balance is not current (never an old value). `flipPending` is what claims of the wallet's flip-pending legs would pay
  now, the maker part included (IS ALGORITHMS.md 7.2, 7.3): the fills of Flip to Make legs that a flip of their pair
  would claim and move to its other leg, which are in neither `claimable` nor `locked`;
- `accounts`: the wallet's and each of its Broker clones' part, as the indexing service lists them (IS API.md 6.1
  `accounts[]`), `[{ address, book, claimable }]`: `book` the account's book balance, null when the indexing
  service's is not current (never an old value), and `claimable` what a claim of the account's own records would
  pay, so that the accounts' claimables add up to `claimable`; `[]` for a token it does not list;
- `allowances`: `{ book, router }`, each as `wallet`, for the book and the router. A build that pays through a Broker
  clone, as a deposit into its account does, reads the clone's allowance itself and brings the approval it needs (3.6,
  `transactions`).

When the indexing service cannot be read, the request answers `503 -1001` (1.5), `details.reason` `the indexing
service's balances could not be read`.

### 5.2 Wallet balance and allowance cache

The backend cannot see every wallet transfer (the indexing service reads only Transfers to and from the book), so its
cache of wallet balances and allowances is anchored and short-lived:

- an entry is `{ value, block, hash }`, read with `eth_call` at that block by its hash;
- an account read serves an entry while it is at most a configured number of blocks, set per chain (default 2), behind
  the view and its block is still on the chain. A task knows the chain by the blocks its state applies, by their hashes,
  as its WebSocket hub follows them (6): an entry serves only when the view's block and the entry's own are those
  blocks. A `rollback` below it drops it;
- the book's Transfers of the address, as their sender or recipient (the stream's logs), drop the entry for that token
  at once, and a read begun at a block before such a Transfer is not kept;
- a task that missed some of its state's events (its hub fell behind them) or swapped in a reloaded state empties its
  cache: it no longer knows which of its entries are on the chain;
- **a build never uses the cache**: it reads the balance and the allowance it needs at its own view's block, so its
  approvals and `estimated` match that block.

### 5.3 GET brokers

`address` (a wallet). Answers `{ view, asOfBlock, brokers, next }`: the wallet's Broker clones, its one-click accounts
and hostings, as the indexing service holds them (IS API.md 6.5) at or above the task's view (`minBlock`, IS API.md
1.4), `asOfBlock` the block it read them at. They are in the order of their addresses, a page at a time: up to `limit`
clones (1 to 1,000, default 1,000), those with an address above `after` when it is given. `next` is the `after` of the
next page, or null when no clone follows. A clone created between the reads of two pages may have an address below
`after`, and is then on none of the pages that follow. As Binance lists an account's sub-accounts, each clone is a row:

- `clone`, `paused`, `createdTime` (its creation's block time), `homeMarketId` (IS EVENTS.md 7.5; null before its
  first order);
- `strategy`: its FlipStrategy, `{ address, enabled, minEligibleFilled }` (the policy's switch and the least fill a
  flip takes, base wei), or null;
- `delegates`: each seat, `{ who, expiry, actions, allMarkets, retired, markets }`: when the seat ends (unix
  milliseconds, an unsigned 64-bit integer; a seat ends once the block time reaches it, so `view.time` tells whether it
  has; an expiry past 2^64 − 1 milliseconds, as a seat that never ends has at 2^64 − 1 seconds, is written as 2^64 − 1,
  `18446744073709551615`, which neither a signed 64-bit integer nor a JavaScript number holds), its action bits, whether
  it acts in every market, whether it was retired, and the markets it is allowed or refused (`{ "<marketId>": bool }`).

When the indexing service cannot be read, the request answers `503 -1001` (1.5), `details.reason` `the indexing
service's Broker clones could not be read`.

### 5.4 GET rebates

`address` (a wallet); a market (`marketId` or `symbol`) or a pair (`base` and `quote`, its tokens' addresses: the
pair's markets), one of them and not both (`400 -1100` otherwise); `before` (a page's `next`) and `limit` (1 to 1,000,
default 100), over the settled rows. Answers the maker rebates of the wallet and its Broker clones in that scope, the
indexing service's (IS API.md 6.4), read at or above the task's view (IS API.md 1.4), with this API's encodings
(1.2: times in unix milliseconds, `BUY` and `SELL`, a price beside each tick):

`{ asOfBlock, apr, rebate24h, covered24h, uncoveredReason, avgLiquidity24h, markets, cells, savedVsTaking24h,
openOrders, openValue, summary, lifetime, unclaimed, unclaimedComplete, rows, next }`

- **The last 24 hours** (IS ALGORITHMS.md 6, 8, 9): `apr`, `rebate24h` × 365 over `avgLiquidity24h`, a decimal string
  of 8 places, null when not computed; `rebate24h`, quote wei; `avgLiquidity24h`, whole quote wei, the mean value of its
  book orders and its JIT orders (IS ALGORITHMS.md 9: a whole hour `H`'s JIT orders are those of its legs flip-pending
  at `H`, 7.3's "now" being `H`), and never less than the value of the orders that earned those rebates, as it was right
  before each take, weighted by the rebates (IS ALGORITHMS.md 9.1); `markets`, the same per market of the scope,
  `[{ marketId, apr, rebate24h, avgLiquidity24h }]`, each computed over its market alone, so that the scope's
  `avgLiquidity24h` is not the sum of theirs; `cells`, the 96 15-minute cells oldest first,
  `{ rebate, fills, volume }`; `savedVsTaking24h`. When the indexing service's history does not cover the last 24
  hours, `covered24h` is false, `uncoveredReason` says why (`history_incomplete`), and `apr`, `rebate24h`, `cells` and
  `savedVsTaking24h` are null; `avgLiquidity24h` is then the mean alone.
- `openOrders`, `openValue`: the wallet's live orders in the scope, and the value now of those and of its JIT orders
  (IS ALGORITHMS.md 9.2), quote wei.
- `lifetime`: `{ paid, unclaimed }`, quote wei: the rebates the scope's orders were ever paid, null when the indexing
  service imported its deployment from a snapshot, whose tables lack the orders that ended before the import; and what
  claims of its live orders would pay now.
- `summary`: `{ savedVsTaking, rebate, orders }` over this page's rows.
- `unclaimed`: one row per order with fills not claimed, newest last fill first, the whole group on the first page (no
  `before`) and null on later ones; `unclaimedComplete` false when only its first 10,000 rows are given, and null on
  later pages, as `unclaimed` is. `rows`: one
  page of the settled rows, claims and batch settles that paid fills, newest first; `next` the cursor of its last
  (1.6).
- A row: `{ kind, block, logIndex, subIndex, time, tx, marketId, version, order, side, tick, price, filled, orders,
  rebate, call, savedVsTaking }`. `kind` is `unclaimed`, `claim` or `batch_settle`; its log is the order's last fill for
  an unclaimed row and the settle's for the others; `order` is the order's name (1.2); `filled` is base wei, `orders` 1
  or a batch settle's sub-orders, `rebate` quote wei. A batch settle's `order` is its slot (`kind` `slot`), its `side`,
  `tick` and `price` null, and `call` its `BatchUpdated`, `{ block, logIndex }`.
- A `savedVsTaking` is the indexing service's (IS API.md 3.2): `{ spread, slippage, fee, total, throughBest,
  excluded }`, signed quote wei.

When the indexing service cannot be read, the request answers `503 -1001` (1.5), `details.reason` `the indexing
service's rebates could not be read`; its cursors are refused as 1.6 says.

### 5.5 Telegram alerts

`POST /v1/alerts/tg` and `POST /v1/alerts/tg/unlink` serve the OloBook app's Telegram alerts, messages to a chat when a
wallet's orders fill or flip. The first tells the app whether the key it made for a wallet is linked to a chat, and the
bot to link it with; the second removes the link. A program reads a wallet's fills from `@user` (6) or `myTrades` (4.3).

## 6. WebSocket

`/v1/{chain}/ws`. Messages are JSON text frames. A client subscribes with `{ "method": "SUBSCRIBE", "params": [...],
"id": n }`, and unsubscribes with `"UNSUBSCRIBE"`, as Binance's. The reply is `{ "result": null, "id": n }`, or
`{ "error": { "code", "msg" }, "id": n }` with 1.5's codes, the request changing nothing: `-1121` for an unknown
market, `-1100` for a stream of no form below, an unknown method or field, or more than 200 subscriptions on the
connection (7). A stream is named `<marketId>@depth`, `<marketId>@depth@crossing`, `<marketId>@trade`,
`<marketId>@kline_<interval>` (2's intervals) or `<address>@user`, and written back with its address lowercase.

| Stream | Messages |
| --- | --- |
| `<marketId>@depth` | the levels a block changed against the levels last read: `{ bids, asks, jitBids, jitAsks }`, each level `[price, tick, baseAmount]` as in `GET depth` (its JIT levels apart, as there), `baseAmount` the level's new total, `"0"` for a level that emptied, best first; its view the view the levels were read at, the levels and the view of one read of the state. After a rollback, the changes are against the levels at the rollback message's view |
| `<marketId>@depth@crossing` | as `@depth`, of the levels `GET depth?crossing=true` reads: crossing orders included (IS STATE.md 5), so that a client can keep a crossed book as the block changes it |
| `<marketId>@trade` | one message per fill of the market, as a row of `trades`, from the blocks the task applies from its stream (their `Take` logs and fill rows: `takerOwner` the take's owner, and `maker` and `makerOwner` the fill's, as its state's rows carry them, IS EVENTS.md 7.2, 1.4; `rebate` olobook-core's per fill, IS ALGORITHMS.md 6); its view the fill's block's |
| `<marketId>@kline_<interval>` | `{ asOfBlock, kline }`: the newest candle, read as `GET klines` reads it, when it changed; the task looks after each block of its view and every second whether the fills job moved `asOfBlock` on, since the candles follow the view a little behind it. A candle read at an `asOfBlock` below the highest the stream read is older than one it may have sent: while the fills job catches up, nothing is sent until `asOfBlock` is back |
| `<address>@user` | `{ orders, account, trades, tradesComplete }`: the wallet's open orders (`openOrders`' rows, the first 1,000), its `GET account` answer without `tokens` (5.1), and its trades, `myTrades`' rows (4.3, of every market) of the blocks above the view of the wallet's previous message and up to this message's view, newest first, at most 100, from one page of 100 rows of its history: the stream's first message of the wallet, or its first after the wallet had no subscriber, from the first block that named it, and after a `rollback` above its `toBlock` at most. `tradesComplete` is false when that page may not hold them all, and the client reads them with `myTrades`. Each of `orders`, `account` and `trades` is null (and `tradesComplete` false) when the indexing service could not be read for it; trades not read come with the wallet's next message. All are read again at the view after each block that names the wallet: as a fill's, an order event's, a batch call's or a take's owner, maker or taker (a trade of the wallet names it so), as an address whose book balance it may have changed, or as a book Transfer's sender or recipient. A wallet named again while its read is in flight is read once more after it, at the view then |

A stream's message is `{ stream, view, data }`. A rollback is one message on every connection that has a
subscription, `{ rollback: { toBlock, toHash }, view }`, and precedes the messages of a replaced block; a client drops
what it holds above `toBlock`. The `@depth` and `@depth@crossing` messages after it are against the levels at its
`view`. `@user` and
`@kline` read the indexing service, the providers and the database: a task reads them apart from the other streams,
so a slow read holds none of them back.

**Heartbeat.** A task sends a WebSocket ping frame on every connection every 30 seconds, as Binance does; a client
answers with a pong, as WebSocket libraries do by themselves. The load balancer's idle timeout is four times this
interval, so it never closes a connection that is alive.

**Closes.** A connection that stays open has missed none of its streams' messages and no rollback: a task that cannot
send it one closes it instead. A task closes its connections with code 1012 when it stops, with 4410 when it switches
to a new generation, and with 1013 a connection that fell behind its messages (a task holds a bounded number of
messages for each), and every connection of a chain with 1013 when it could not make a message of one of its
streams. It also closes every connection of a chain with 1013 when it fell behind the events of the
chain's state itself (it holds a bounded number of those too), since an event it missed may have been any stream's
message, a rollback or a switch; with 4410 when the state switched to a new generation meanwhile. The load balancer
may also close a connection. A client treats any close the same way: it reconnects, to whichever task the load
balancer picks, subscribes again, and re-aligns each stream:

- **`@depth`.** It reads `GET depth` and applies only the messages whose `view.block` is above the answer's. A
  `rollback` message is handled the same way, since a level's change cannot be undone from the messages alone.
  `@depth@crossing` is re-aligned the same way with `GET depth?crossing=true`.
- **`@user`.** It reads `GET account`, `openOrders` and `myTrades` again, and applies only the messages above their
  views (`myTrades`' `asOfBlock`).
- **`@trade`, `@kline`.** Nothing to re-align: a `@kline` message is the whole candle, and the trades missed while away
  are in `GET trades`.

Every read after a reconnect passes `minBlock` = the last `view.block` the client applied (1.4). A task whose view is
behind answers `409 not_synced` instead of an older book, and the client retries. After a 4410, the client drops its
cursors of the old generation (1.6).

## 7. Limits

| Limit | Value |
| --- | --- |
| request body | 16 KiB (builds only) |
| response | 16 MiB; a response above it is not sent and answers `500 -1000` (every list is bounded well below it) |
| WebSocket | 200 subscriptions per connection |
| rate | per source IP: reads and builds apart, higher for the sources of an allowlist, set in the backend's configuration |

**Rate.** A source IP has two buckets, its reads' and its builds', each refilled at its configured rate and holding a
second's worth; a request past its bucket answers `429 -1003`. A source IP in the configured allowlist (addresses and
networks) has its two buckets at the allowlist's own configured rates instead, and the same `429 -1003` past them. The
builds are 3.6's and 3.7's `POST`s; every other request is a read, any other `POST` and a WebSocket's upgrade among
them, but `GET /v1/ready`, which is never limited (1.7), and a preflight from an app origin, which CORS answers before
the limit (below). The source IP is the last address of `X-Forwarded-For`, the one the load balancer appended, else
the connection's peer; nothing else names it, so an address a client writes earlier in `X-Forwarded-For` puts it
neither in another bucket nor in the allowlist.

**CORS.** Every HTTP route allows the app's configured origins, and no other origin. A request
whose `Origin` is one of them gets `Access-Control-Allow-Origin` naming it on every answer, a refusal or a `429`
included; its preflight, an `OPTIONS`, is answered `200` by CORS alone, before any route or rate limit, allowing `GET`,
`POST` and `content-type`. A request from another origin, or without one, gets no CORS header, and its `OPTIONS`
reaches the routes, which take none (`405 -1020`, 1.5). A WebSocket needs none: a browser applies no CORS to its
upgrade.
