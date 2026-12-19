# API

The backend's public API: market data, quotes, transaction builds, orders, account reads and a WebSocket. It
follows Binance spot's shape where the chain allows, and says where it cannot. Documents of this repository are named
bare (TRANSACTIONS.md); `IS X.md` names `v1-indexing-service/docs/X.md`.

## 1. Conventions

### 1.1 Transport and versions

- HTTPS JSON under `/v1/{chain}/…`, where `{chain}` is the chain id (`56`), or `{chainId}:{book}` when the backend
  serves more than one book on that chain. WebSocket at `/v1/{chain}/ws`.
- `v1` only grows: new endpoints, new fields, new enumeration values (clients MUST accept unknown ones). Anything
  else is `v2`. `GET /v1/info` gives the backend's version, the chains, and each chain's indexing service
  `generation` and `reducerVersion`.
- **Contracts, for discovery.** Each chain of `/v1/info` also lists the contracts its deployment follows: `router` and
  `brokerFactory` (addresses), and `weth`, `{ address, tokenId }`: the router's WETH and the book's id of it. Each is
  null until the chain's state is loaded, as `generation` is, and where the deployment has none (`weth` also while the
  book has not registered the router's WETH). They are for an SDK's own configuration, which its caller writes once
  and checks against the published addresses: an SDK's checks before signing hold every build to the addresses its
  caller configured, never to this answer (TRANSACTIONS.md 5).
- **The backend's version** in `/v1/info` is the release this task is: a variable of the image's environment, which
  the image's build sets in its last step, so that every deployment of the image by its digest keeps it. A value that
  is not a version refuses the start. The binary's `--version` prints the same.

  | The task | `version` |
  | --- | --- |
  | a release's image, tag `vX.Y.Z` or `vX.Y.Z-PRE` | `X.Y.Z` or `X.Y.Z-PRE` |
  | an image no release names (built on a pull request or `main`) | `0.0.0-dev+` and the commit's first 7 hex digits |
  | an image built by hand without the version, or the binary run outside an image (`cargo run`, tests) | `0.0.0-dev` |
- No API keys: reads and builds use public chain data. Rate limits per source IP, stricter on builds.
- **Builds follow the SDK's version.** A thin SDK refuses to sign what its checks do not know (TRANSACTIONS.md 5), so
  a new build form (a new entry, parameter, flag or transaction shape) would stop older SDKs from trading if the
  backend sent it to them. Every build body carries `sdkVersion`, the SDK's version; a body without it counts as from
  the oldest SDK. The backend sends a form only to the SDK versions that check it, as its own code lists them. An
  older SDK gets the form it knows while the request has one, and otherwise `400` (`-1100`, `details.param =
  "sdkVersion"`), asking it to upgrade. A new form thus ships in the SDK first and in the backend
  after, and an old form is dropped only in a later backend release.

### 1.2 Encoding

| Value | JSON |
| --- | --- |
| token amounts | decimal string of the token's smallest unit (wei), no sign: `"1500000"` |
| prices | `tick` (number, OI 1.2) and `price`: a decimal string of whole quote tokens per whole base token, `P(tick) × 10^(decimals(base) − decimals(quote))`, rounded down to 18 places and written with exactly 18 (`"2.503000000000000000"`); null when either token's decimals are unknown (IS SYNC.md 5.3) |
| addresses, hashes | lowercase `0x` hex |
| times | unix milliseconds (as Binance) |
| block numbers | JSON numbers |

A request names a price by `tick`, or by `price`, a decimal string above 0 in the unit above, which the backend turns
into the tick **not better for the user**: a buy's limit rounds down to a maker tick, a sell's up (olobook-core
`engine::ladder::limit_tick`). A buy priced above the highest maker price gets the highest maker tick, and a sell priced
below the lowest maker price the lowest, each better for the user than the price; a buy priced below the lowest maker
price, or a sell above the highest, has no maker tick on the user's side of the price and is refused with `-1100`
(`details.param` `price`), never moved past it. The response echoes the tick used.

### 1.3 Markets and symbols

`GET /v1/{chain}/exchangeInfo` lists every market the backend serves, `{ view, listing, markets: [...] }`, in market
id order. Each has:

- `marketId`, `version` (current), `base` and `quote` (address, `tokenId`, the book's registry id of the token, symbol,
  `name`, decimals; the name and symbol as the indexing service read them at the token's registration, null when
  unreadable, IS SYNC.md 5.3);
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
each of them is written `SYMBOL.0xabcd`, with the first two bytes of its address; a token whose symbol is unknown
(IS SYNC.md 5.3) is written by its whole address. A symbol is a name for people, not an identity: two pairs can still
be written alike, by tokens of one symbol whose addresses begin with the same two bytes. A **pair** is its base token's
address and its quote token's, in that order, and its **default market** is its non-proprietary market with the lowest
id. A request's `symbol` names the pair whose markets are written with it, and that pair's default market; when the
markets written with it are of more than one pair, the request is refused (`400 -1100`, `details.param` `marketId`),
never read as one of them, and the client names the market by its id. Every request that takes `symbol` also takes
`marketId`, which wins: a request with both reads `marketId` alone.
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
- `/v1/info` (1.1) and `/v1/ready` (1.7) are the task's, of every chain at once, not one chain's state, and the
  Telegram alerts' paths (`POST /v1/alerts/tg` and `POST /v1/alerts/tg/unlink`) the bot's;
- an error's body (1.5).

A WebSocket message carries its own `view` (6).

- **`minBlock`.** Any request may carry it. A view below it answers `409 not_synced`. Each task follows the stream on
  its own, so two tasks may answer from different blocks and a client's next request may reach one that is behind; a
  client that must not see its views go back passes the last `view.block` it saw.
- **Generations.** When the indexing service's `generation` changes (a resync or a rebuild, IS SYNC.md 7.7), each task
  reloads, answering reads from its previous view until the new one is ready. A response carries
  the generation of the view it was read from; once a task has switched, cursors of the old one are refused with
  `410 stale` (1.6).

### 1.5 Errors

Body: `{ "code": number, "msg": string, "details": object | null }`, as Binance's. `msg` is words for a person;
`details` is null unless its row names its fields.

| HTTP | code | When |
| --- | --- | --- |
| 400 | -1100 | a malformed or out-of-range parameter, or an unknown or repeated one (a query parameter or a body field; `details.param`); a request that names more than one market or order, a symbol written for markets of more than one pair (1.3) or a sub-order that orders of more than one version or maker match (4.3), `details.param` a field that would name one |
| 400 | -1013 | `unenforceable`: a bound the request does not read, or one the chain would not hold for the calldata built (TRANSACTIONS.md 1; `details.constraint`) |
| 400 | -2010 | a LIMIT_MAKER that would cross at the view's block (TRANSACTIONS.md 3, "Crossing") |
| 400 | -2011 | nothing to cancel, amend or claim: the order is not the user's, not live, or has nothing to claim |
| 404 | -1121 | an unknown market or symbol; an unknown chain or path |
| 404 | -2013 | no order of the address matches `GET order` (4.3) |
| 405 | -1020 | a method the path does not take: a path of 3.6 asked with `GET`, or another with `POST` |
| 409 | -1007 | `not_synced`: the view is below `minBlock` (`details.syncedBlock`, the view's block) |
| 410 | -1008 | `stale`: a cursor or order reference of an older generation |
| 429 | -1003 | over the rate limit |
| 413 | -1100 | a request body above 16 KiB (7; `details.param = "body"`) |
| 500 | -1000 | an internal error |
| 503 | -1001 | a request to a chain whose state the task has not loaded yet; a build while the task reloads that chain, or on a chain that is not ready, `details.reason` naming its reason of 1.7 (`the chain is not ready: indexer_paused`); an RPC read with no agreement (too few of the chain's RPC providers return the same answer); a read that needs the indexing service (`trades`, the order reads of 4.3, `history` 4.4, `openOrderList` 4.5, `account` 5.1, `brokers` 5.3, `rebates` 5.4) when it cannot be read. A read of the task's view is never refused because its chain is not ready or the indexing service is unreachable or paused: it answers from the view. `details.reason` says which, in words |

**The engine's refusals.** A build the engine refuses (olobook-core's `BuildError` and `EngineError`; the book's
refusals of a take, OI 3) answers as follows. `the amount` is the request's amount parameter, `quantity` or
`quoteOrderQty` (3.2).

| Refusal | Answer |
| --- | --- |
| a request no row of 3.1 allows | 400 -1100, `details.param` the parameter that makes it none |
| a request that needs two main transactions (a ladder that changes some sub-orders and drops others, or one of a slot that rests in an older version, TRANSACTIONS.md 3, "Ladders") | 400 -1100, `details.param` `type` |
| a ladder's modify without its `mask` | 200, a preview (3.6) |
| a ladder's `mask` that is not the indices its call acts on | 400 -1100, `details.param` `mask` |
| a build without a bound its request requires (TRANSACTIONS.md 1: a take's, an amend's `maxIn`) | 200, a preview (3.6) |
| a bound the request does not read (refused first: TRANSACTIONS.md 1); a hard constraint no allowed entry enforces | 400 -1013, `details.constraint` |
| a deadline at or before the time of the view's block (TRANSACTIONS.md 3, "Deadline") | 400 -1100, `details.param` `deadline` |
| nothing to cancel, amend or claim | 400 -2011 |
| a batch claim that names a sub-order's index, from an SDK of 0.6.0 or later (TRANSACTIONS.md 3, "A batch claim names its slot") | 400 -1100, `details.param` `index` |
| a LIMIT_MAKER that would cross | 400 -2010 |
| a market the view does not hold | 404 -1121 |
| a version the view does not hold; an amend of an order whose version is not the market's current one (`MarketFrozen`); a rest whose market word is not its market's current one (`UnknownMarket`) | 400 -1100, `details.param` `version` |
| an amount worth less than `minQuote` at its tick; nothing the request could fill; an exact output the book cannot meet; FOK's tolerance past 2^77 − 1; an amount at the `AmountOverflow` threshold; the book's `ZeroSize`, `AmountOverflow`, `FokNotFilled` and `SellBelowFee` | 400 -1100, `details.param` the amount |
| a rest at a tick that is no maker tick (`TickOutOfRange`) | 400 -1100, `details.param` `limitTick` |
| no free position for a place; every position a rest probes busy (`SlotBusy`): the view's state, which a later block may change | 503 -1001 |
| arithmetic past the book's bounds; a mode bit the entry does not take (`BadFlags`): the backend's fault | 500 -1000 |

A `500` or a `503` is logged with its chain, its block and its cause; the response carries none of them.

### 1.6 Lists

Lists page by the indexing service's opaque cursors where they come from it (IS API.md 1.6), and by the backend's own
opaque cursors otherwise, with the same bindings: the list, the filters and the generation.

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
| `GET depth` | `symbol` or `marketId`; `limit` (5 to 1,000, default 100); `merged` (default false: the pair's markets merged into one book); `version` (one market's version, not with `merged`; `-1100` for one the market does not have); `orders` (default false: each level with its orders, below) | `{ view, bids: [[price, tick, baseAmount]], asks: [...], jitBids, jitAsks }`: resting orders of every version, or of `version` alone (the levels a take of that version can reach, 3.4), at their ticks before fees, levels best first. Crossing orders are left out unless `crossing=true` (IS STATE.md 5). `jitBids` and `jitAsks`, levels as `bids`', are the JIT orders of the market's (or the pair's) Flip to Make pairs: each flip-pending leg's fill shown on its pair's other side at that leg's tick, of what a flip would add to it (IS ALGORITHMS.md 7.3), best first, up to `limit` a side. They are in no book: neither in `bids` and `asks` nor in any top, mid or USD price (IS ALGORITHMS.md 2), since a take on the book cannot fill them, only a route's hop that carries the flip (OLO_ROUTER, "Flips"), which v1 does not build (3.3). They rest in the market's current version: with `version` an older one, they are empty. With `orders=true`, each level carries its orders (below) |
| `GET trades` | market or none; `includeProprietary` (1.3); `before` (a page's `next`), or `after` (an oldest-first page's `next`) or `fromBlock`, at most one of them; `limit` (1 to 1,000, default 500) | `{ asOfBlock, trades, next }`: fills, the market's or every market's, a page at a time, from the indexing service's fill list (below); each `{ id: "<block>.<logIndex>.<subIndex>", marketId, price, tick, base, quote, time, isBuyerMaker, tx, taker, maker, makerOwner, rebate, version }`, `isBuyerMaker` true when the order filled is a bid, `taker` the wallet behind the take, the take's owner (IS API.md 3.3 `takerOwner`; IS EVENTS.md 7.2: a router take's sender, else the taker's attribution, a Broker clone's owner), `maker` the account whose order filled, the wallet or one of its Broker clones (4.3; IS API.md 3.3 `maker`), `makerOwner` the wallet behind it (IS API.md 3.3 `owner`; IS EVENTS.md 1.4: a Broker clone's owner, else the account itself), `rebate` the fill's maker rebate, quote wei (IS ALGORITHMS.md 6, per fill), and `version` the market's version the fill took |
| `GET klines` | market; `interval` (`1m`, `5m`, `15m`, `1h`, `4h`, `1d`); `startTime`, `endTime` (unix milliseconds); `limit` (1 to 1,000, default 500) | `{ asOfBlock, klines }`, each candle Binance's array form `[openTime, open, high, low, close, baseVolume, closeTime, quoteVolume, trades]`, from fills: price `P(tick)` written as 1.2's `price`, base `units × 10^q`, quote `quoteDown(base, tick)`, in wei; `closeTime = openTime + interval − 1` ms |
| `GET ticker/24hr` | market or none; `includeProprietary` (1.3) | a market's `{ view, symbol, marketId, lastPrice, bestBid, bestBidTick, bestAsk, bestAskTick, mid, priceChangePercent, count, quoteVolume, quoteVolumeUsd, quoteFee, baseUsdPrice, quoteUsdPrice }`, or `{ view, tickers }` of every market when none is named, a proprietary one only with `includeProprietary=true` (1.3): IS ALGORITHMS.md 2's prices (best bid and ask with crossing orders), written as 1.2's `price`, and 3's numbers, `priceChangePercent` the change × 100 and `quoteVolumeUsd` the volume in USD (null without a USD price) floored to 8 and 2 places (IS ALGORITHMS.md 1.4), `count` the takes and `quoteVolume` their quote before fees, in wei; `quoteFee` their fees, the maker's and the protocol's parts together, in quote wei (IS ALGORITHMS.md 3); `baseUsdPrice` and `quoteUsdPrice` the tokens' USD prices per whole token (IS ALGORITHMS.md 4), floored to 18 places, null without one |
| `GET ticker/price` | market or none; `includeProprietary` (1.3) | `{ view, symbol, marketId, price }`: the last price; or `{ view, tickers }` of every market, a proprietary one only with `includeProprietary=true` |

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
before the job has started the deployment's watermark, and the first block of the indexing service's history (its fill feed's `meta.historyFrom.block`,
IS API.md 1.3) − 1 from then until its first pass. Spans are aligned to the unix epoch (UTC): a `5m` span starts at a
multiple of 300 seconds. With `startTime`, the candles are the first `limit` from the first span starting at or after
it; without, the latest `limit`; either way up to the span holding `endTime`, by default the latest candle (now in block
time, IS ALGORITHMS.md 1.2, never the wall clock: no candle is later than `asOfBlock`). A longer interval is built from
1-minute candles: the first open, the last close, the highest high, the lowest low, and summed volumes and trade counts.
A minute with no fill has no candle; clients carry the previous close. A candle's `trades` counts fills, as `trades`
lists them, and its `quoteVolume` sums their quotes, each `quoteDown(base, tick)`. `ticker/24hr` counts takes and sums
their quotes before fees, each rounded once over the take (IS ALGORITHMS.md 3): over the same takes, its `count` is at
most the candles' `trades`, and its `quoteVolume` at least theirs, by at most a wei a fill.

## 3. Quotes and builds

### 3.1 Legal requests

Every take or order request is one row of this table. Any other combination is refused with `-1100`, naming the
parameter. "Book entries" means the book's own entry for a wallet (`via` none), or the clone's entry of the same intent
for `via` a clone (TRANSACTIONS.md 2).

| `type` | `timeInForce` | `funding` | `via` | Market | Entry | Can rest |
| --- | --- | --- | --- | --- | --- | --- |
| `MARKET` or `LIMIT` | `IOC` or `FOK` | `wallet` | none | one market (3.3) | router `swap` | never |
| `MARKET` or `LIMIT` | `IOC` or `FOK` | `book_only`, `book_then_wallet` | none or a clone | one market | book `take` | never |
| `LIMIT` | `GTC` | `wallet`, `book_only`, `book_then_wallet` (a clone: not `wallet`) | none or a clone | one market | `place` when it does not cross at the view, `takeThenRest` when it does (TRANSACTIONS.md 3, "Crossing") | yes: what does not fill rests at the limit |
| `LIMIT_MAKER` | `GTC` | as `LIMIT GTC` | none or a clone | one market | `place`; refused with `-2010` when it would cross at the view (TRANSACTIONS.md 3, "Crossing") | yes: all of it |

- **`MARKET`** is a take with the user's confirmed limit (3.5); without `timeInForce` it is `IOC` for an exact-in
  request and `FOK` for an exact-out one (3.2).
- **Exact out is `FOK`.** A take that fixes its output (buy `quantity`, sell `quoteOrderQty`) is built only with
  `FOK`: with `IOC` a partial fill delivers less than the target, which the router's `amountOut ≥ X` refuses (3.5).
- **`IOC` and `FOK` never rest.** A `LIMIT` with `IOC` or `FOK` is a take whose every list entry is within the limit
  price; it is never built as `place` or `takeThenRest`.
- **Refused combinations.** `MARKET` with `GTC`; `LIMIT_MAKER` with `IOC` or `FOK`; an exact-out take with `IOC`;
  `funding = wallet` with a clone (the clone rejects WALLET); `LIMIT GTC` or `LIMIT_MAKER` with `quoteOrderQty`, since
  `place` and `takeThenRest` take a base amount only (core `takeThenRest`: base mode only).
- **Deadline.** `deadline` is accepted only on the router rows (TRANSACTIONS.md 3).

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

- Prices are bounded by the entries' ticks in every row.
- With `IOC` (exact in only, 3.1), there is no FOK, so nothing guarantees a least amount: the take may fill less. Its
  `A` is encoded the same way.
- **`A > 0`, always.** Router `swap` reads an amount of 0 as "all of `amountIn`" (periphery `_takeParams`), so a sell
  encoded with `A = 0` would sell up to `amountIn`, not up to `X`. Every take is built with `A > 0`. When its list
  fills nothing in whole units at the view (a sell's `E = 0`), the build answers a preview only, `transactions: null`.
- `maxLeft` and the stop bounds are computed at the view. A book that moved so that the take cannot meet its guarantee
  makes a `FOK` take revert (`FokNotFilled`); the user's bounds are never loosened to let it through.
- On the router, `amountOut` is at least the guaranteed output of an exact-out request (`X`), and the user's `minOut`
  otherwise. `amountIn` is at most the user's `maxIn`.

### 3.3 Routes

In v1 the backend builds every request on **one market**: the request's, or the pair's default market (1.3), through
router `swap` (wallet funding) or the book's own entry. It builds no `swapRoute`. Splitting an order across a pair's
markets, and routing a pair without a market through an intermediate token, are left to thick SDKs, which may search
routes as a preview; v1 SDKs, thick or thin, sign no `swapRoute`. A pair with no market answers `-1121`.

### 3.4 GET quote: a preview

Parameters: market or pair, `side`, `quantity` or `quoteOrderQty`, `timeInForce` (`FOK` for an exact output; for
an exact input `IOC`, the default, or `FOK`), `funding` (default `wallet`), and optionally `slippageBps` (0 to 10,000,
default a configured value, 50 unless set) and `from` and `via` (a clone of `from`; `via` only with
`from`). With `from`, the quote leaves out the orders of the request's maker, the wallet or the clone it goes `via`,
as its build does (TRANSACTIONS.md 3, "Own orders"), so that its fills are the build's at the same view. Without it the
quote is of every order, and may hold the caller's own, which its build then leaves out: their results can differ.
A quote takes no limit and no version: it walks to the depth the request needs and picks its version itself (below),
and suggests the limit (`suggestedBounds`). A quote within a limit, or of one version, is a thick SDK's to make on its
own book; a thin SDK refuses one before it asks, never sending a quote that would ignore them.

Answers:

- `view`;
- `marketId` (3.3) and `version` (below), `fills` (each `{ tick, base, quote }`, `base` the units of `10^q` filled and
  `quote = quoteDown(base, tick)`, as IS API.md 3.3's fill; the fills' quotes may sum to less than the take's, which
  rounds their exact sum once, OI 3), `amountIn`, `amountOut`, `averagePrice` (the take's `quote / base` before the
  fee, as 3.6's), `fee`;
- `suggestedBounds`: absolute bounds for 3.5, each computed at the view:
  - `limitTick`: the maker tick of the average price moved by `slippageBps` against the user, `averagePrice × (10,000
    + slippageBps) / 10,000` for a buy and `× (10,000 − slippageBps) / 10,000` for a sell, rounded as 1.2 rounds a
    `price`; never tighter than the quote's own worst fill, a buy's highest tick or a sell's lowest; null when nothing
    fills;
  - for `funding = wallet`, the router's: `maxIn` and `minOut`, the most the take pays and the least it gives at that
    `limitTick` with the quote's own amount and FOK tolerance (olobook-core `worst_of`); an exact output's `minOut` is
    its amount, its tolerance being `A − X`; null for the book's own funding;
  - the rounding the request needs (`maxExtraOut`, `maxUnspent` or `maxUnsold`, 3.2), the quote's own: `A − X`, `A`
    the amount encoded; the unspent quote, or with `FOK` the encoded `maxLeft`, which the build's check of
    `A − maxLeft ≥ Q − maxUnspent` needs; `X − A`. Each suggested bound passes the build of the same request at the
    same view;

**One version.** A take fills the orders of one version of its market (OI 6, "Building a take"); another version's
orders, at their own fee, need a take of their own, which v1 does not add. The quote walks each version with live
orders on the side it takes and keeps the one whose walk fills most of the request's amount, the higher version on a
tie. `fills` are that version's only, so a quote can fill less than `GET depth` shows: depth is the market's book,
every version's resting orders (IS ALGORITHMS.md 1.3).

A quote is a **preview**: an estimate at its view, made by the backend. `slippageBps` exists only to suggest bounds;
it is never sent to a build. A build refers to no quote: it computes again at its own view, from the request and the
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
| `maxIn` (token wei) | required on the router rows and an amend; optional on a book take, a `LIMIT` and a deposit (TRANSACTIONS.md 1) | the most the call can spend, from the wallet and the book account alike, `≤ maxIn`: the router's `amountIn`, else the bound TRANSACTIONS.md 2 derives from the calldata |
| `minOut` (token wei) | required on the router rows; optional on a book take | the least the call receives `≥ minOut`: the router's `amountOut`, and `≥ X` for an exact-out request; a book take's FOK in the output's unit or the ticks' bound (TRANSACTIONS.md 2) |
| `deadline` (unix seconds) | optional, the router rows only | the router's deadline in the future and at most it |
| `maxExtraOut` | exact out: buy `quantity`, sell `quoteOrderQty` (FOK, 3.1) | `X ≤ A ≤ X + maxExtraOut` and `maxLeft ≤ A − X` (a buy's `maxLeft = A − X`) |
| `maxUnspent` | exact in, buy `quoteOrderQty` | `A ≤ Q`, and `amountIn ≤ Q` on the router; with FOK, `A − maxLeft ≥ Q − maxUnspent` |
| `maxUnsold` | exact in, sell `quantity` | `A ≤ X` and `X − A ≤ maxUnsold`; with FOK, `maxLeft = 0` |
| `version` | every take, and a `LIMIT GTC` that crosses at the view (its fills are a take) | the take's market word names the request's market, with that version's tag (3.4) |
| (none: fixed) | every take | `A > 0` (3.2); the main transaction is router `swap` or a book or clone entry, never `swapRoute` (3.3) |

The quote (3.4) gives the `version` and suggests each of the others from the engine's encoding at its view
(`suggestedBounds`), as absolute amounts. The flow:

1. The client asks for a quote and shows it, with its version and its suggested bounds: the price limit, and the
   rounding (extra, unspent or unsold) the request needs.
2. The user confirms or edits those bounds. The SDK keeps the confirmed values locally, apart from anything a response
   later says.
3. The client builds with exactly those bounds, every one the user confirmed. A build without a bound its request
   requires is answered as a preview only, with `transactions: null`.
4. Before signing, the SDK recomputes every check of the table from the calldata, against the bounds it kept, not
   against the response's `enforced` (TRANSACTIONS.md 5). A bound it was not given, or a check it cannot make, means
   it does not sign.

A dishonest backend can still quote a poor price, or ask for more rounding than a list needs. But the user sees both
before confirming, and what is signed cannot be worse than what the user confirmed. A client that has its own RPC
provider can also run the simulation of TRANSACTIONS.md 5 there, to see the amounts the calldata gives at that block
from a source the backend does not control.

### 3.6 POST order/build and the other builds

| Endpoint | Body |
| --- | --- |
| `POST order/build` | `from`, the market, `side`, `type`, `timeInForce`, the amount (`quantity` or `quoteOrderQty`, 3.2), `limitTick` or `price` (required for every take and every `LIMIT`), `version` (required for every take, and for a `LIMIT GTC` that crosses at the view, whose fills are a take: the quote's, 3.4), `maxIn` and `minOut` (required on the router rows), `maxExtraOut`, `maxUnspent` or `maxUnsold` (required where 3.5 lists them), `funding`, `deadline`, `via` (a clone of `from`, or none), `approval` (`exact` or `unlimited`); on the router rows only, `nativeIn` and `unwrapOut` (booleans, default false: native ETH in, `msg.value = amountIn`, and the WETH out unwrapped to ETH, TRANSACTIONS.md 2, 5) |
| `POST order/amend/build` | `from`, the market, the order, new `tick` or `price`, new `quantity`, `funding`, `maxIn` (required: without it, a preview), `via` |
| `POST order/cancel/build`, `POST order/claim/build` | `from`, the market, the order, `release` (`book` or `wallet`; for a clone, `Internal` or `OwnerWallet`; default `book`), `via`; `funding` is accepted and not read |
| `POST ladder/build` | `from`, the market, `slot`, `orders` (four entries by index, each `{ side, tick, quantity }` or null), `mask` (the indices the ladder's call acts on, required for a modify: TRANSACTIONS.md 3, "Ladders"), `funding`, `via` |
| `POST account/deposit/build` | `from`, `token` (the token's address), `amount` (above 0), `via` (a clone of `from`, or none), `approval` (`exact` or `unlimited`) |
| `POST account/withdraw/build` | `from`, `token`, `amount` (above 0 and below 2^256 − 1, TRANSACTIONS.md 2), `via` |

Every body also carries `sdkVersion` (1.1), and every bound of 3.5 the user confirmed: besides the order build's own,
`limitTick`, `maxIn`, `minOut`, `maxExtraOut`, `maxUnspent`, `maxUnsold` and `deadline` may be in any body of the table,
each held or refused as TRANSACTIONS.md 1's table says for the request (an amend's, a cancel's and a claim's `version`
is the order's, and an amend's `price` its new price). The market is `marketId`, or `symbol`, whose default market it
names (1.3); `marketId` wins. The order is `kind` `"pool"` with `version` and `position`, or `kind` `"batch"` with
`version`, `slot` and `index`, all fields of the body; a claim names a batch slot as `kind` `"slot"` with `version` and
`slot`, and a sub-order by its `index` only from an SDK before 0.6.0, for which it is its slot's (TRANSACTIONS.md 3, "A
batch claim names its slot"); a pool order may be named by its `orderId` instead (`pos | tag`, OI 1.4), whose tag gives
its version. A ladder's `side` is `BUY` or `SELL`, its `quantity` an amount (1.2). The backend picks a ladder's call
(post, modify or cancel) from the slot's state at the view, as TRANSACTIONS.md 3, "Ladders", says: a modify only for a
request whose `mask` names exactly the indices it changes, never a replace, and a request that both changes and drops
sub-orders refused. A deposit or a withdrawal carries no market: an account is per token. Their answers are those of
every build: a deposit has its token's approval group (TRANSACTIONS.md 4), a withdrawal none; `enforced.maxIn` is a
deposit's `amount` (TRANSACTIONS.md 2, "Deposits and withdrawals").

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
- `enforced` (TRANSACTIONS.md 1, 2): what the chain enforces of this calldata, decoded from it, `{ limitTick, maxIn,
  minOut, deadline }`: the worst tick a take's entries name or the tick an order rests at, the most of the input token
  spent and the least of the output token received (wei, 1.2), and the router's deadline (unix seconds); each null
  where the entry has none. A ladder's is all null: it pulls its escrows per token, each whole (TRANSACTIONS.md 2),
  which no one `maxIn` holds and its approval groups name (TRANSACTIONS.md 4);
- `estimated` (TRANSACTIONS.md 1): what the build read at its view and the chain may have left by inclusion,
  `{ fills, base, quote, fee, averagePrice, crosses, expectedVersion, expectedPosition }`:
  - `fills`: a take's fills on the view in the order it fills them, each `{ tick, q, units }` of the order filled
    (`units × 10^q` of its base, OI 1.2); `[]` without a take;
  - `base`, `quote`, `fee`: the take's totals as its `Take` would log them (OI 3: the base filled, the quote before the
    fee, the fee; wei); null without a take;
  - `averagePrice`: the take's `quote / base` before the fee (IS ALGORITHMS.md 2), written as a `price` (1.2); null
    when nothing fills or a token's decimals are unknown;
  - `crosses`: for a `LIMIT GTC` or a `LIMIT_MAKER`, whether it crosses at the view (TRANSACTIONS.md 3, "Crossing"), so
    false in any answer to a `LIMIT_MAKER`, which crossing refuses (`-2010`); null for a take;
  - `expectedVersion`, `expectedPosition`: for a place, the market's current version at the view and the position
    the build picked (OI 6, "Picking a position"), neither a promise (below); null otherwise;
- `simulation` (TRANSACTIONS.md 3): `{ ok, block, revertReason }`, whether `main` ran at the view's block `block`,
  and a revert's reason: `Error(string)`'s text, else the revert data in hex, null for a revert without data and for a
  success; null while an approval is outstanding;
- `simulationSkipped`: `"needs_approval"` when `simulation` is null because an approval is outstanding, else null;
- `intent` (TRANSACTIONS.md 5): the request as the backend read it, for the SDK's checks, every field with its
  default filled in: `from`, `marketId`, `funding`, `via`, `approval`, `sdkVersion`, the bounds `limitTick`,
  `version`, `maxIn`, `minOut`, `maxExtraOut`, `maxUnspent`, `maxUnsold` and `deadline` (null when not given), and
  the action's own fields: an order's `side`, `type`, `timeInForce`, its amount, `quantity` or `quoteOrderQty`, and
  `nativeIn` and `unwrapOut` (false unless given);
  an amend's `order` (`{ kind, version, position }` or `{ kind, version, slot, index }`, an `orderId` read into its
  version and position), `tick` and `quantity`; a cancel's or a claim's `order` and `release`, a batch claim's order
  `{ kind: "slot", version, slot }`; a ladder's `slot`,
  `orders` and `mask`; a deposit's or a withdrawal's `token` and `amount`, with `marketId` and `funding` null;
- `missing`: `[]`, the bounds a build lacks, which only a preview has (below).

A build without a bound its request requires (3.5; TRANSACTIONS.md 1) is a preview: `200` with `view`, `intent` and
`missing`, the bounds it lacks, every one at once, in TRANSACTIONS.md 1's order (`limitTick`, `maxIn`, `minOut`, the
rounding bound, then `version`), or a ladder's `mask` (TRANSACTIONS.md 3, "Ladders"), and every other field null.

**Which version an order lands in.** A `place`, and the rest of a `takeThenRest`, land in the market's version current
**at inclusion** (core `_checkCurrent`, `takeThenRest`'s `_current`). When the market moves to a new version between
the build and inclusion, the order rests there, with that version's fee and share. Its order id (`pos | tag`, OI 1.4)
is then known only from its `Placed`. A take fills the orders of the version its params name (the request's
`version`, 3.4), old versions included.
A place's `estimated` names `expectedVersion` and `expectedPosition`; neither is a promise.

## 4. Orders and transactions

The backend never sends a transaction and keeps no record of one. Until a transaction lands, it is the client's: the
wallet and the SDK hold it (4.1). Once its logs reach the indexing service, its orders are in the account reads (4.3).

### 4.1 Pending transactions, on the client

The SDK keeps each transaction it handed to the wallet on the device: its hash, its nonce and the build's `intent`.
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
| book `take`, router `swap` | `Take`s, none when nothing filled | `FILLED` when the amount is filled to its unit, else `EXPIRED` (IOC: the rest was not taken), with the fills. The amount is filled to its unit when what the take left, in the amount's unit, is at most its `maxLeft` (0 without FOK); in quote mode what it left is the budget not spent, and it is filled to its unit when one more unit of the last order it filled would pass the budget |
| `takeThenRest` | `Take` (none when nothing filled), then `Placed` when a rest was placed | `PARTIALLY_FILLED` with a rest order id; `NEW` with a `Placed` and no `Take` (nothing filled, all of it rests); `FILLED` with no `Placed`; `EXPIRED` with no `Placed` when the remainder was worth less than `minQuote` at the limit and stayed with the user (core `takeThenRest`, `_restsAt`) |
| `modify`, clone `amend` | `Claimed` (when fills were paid), `Modified` | `PARTIALLY_FILLED` when the call paid fills (a `Claimed`), else `NEW`; the order as modified |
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
- `order`: a market, and `orderId` (a pool order) or `slot`, `index`, `version` and `maker` (a batch sub-order):
  `{ asOfBlock, order }`. A pool order's id names its version, and its position holds one order at a time (OI 1.4); a
  sub-order is its maker's in its version (OI 5.3), so the wallet and its Broker clones, or two versions of the
  market, can each hold one at the same slot and index. `maker` is the account holding it, the wallet or one of its
  Broker clones at the view (an order's `maker`, below); another answers `400 -1100` (`details.param` `maker`). The
  order is looked for among the wallet's open orders of the market, every page of them up to 10,000, then among its
  latest 1,000 closed ones of the market; an order outside them answers `404 -2013`, as does none. Of a sub-order's
  incarnations, the latest found is the answer: the open one, else the latest closed. A sub-order named without its
  `version` or its `maker` is looked for in both lists whole, and when the orders that match are of more than one
  version or maker, the request is refused (`400 -1100`, `details.param` the first of `version` and `maker` they
  differ in), never answered with one of them. It is refused the same way when the wallet's open orders in the market
  run past 10,000, the most the backend reads, since an order beyond them may match (`details.param` names the first
  of `version` and `maker` the query lacks).
- `myTrades`: the wallet's trades newest first, from its history's fills, market orders and swaps (IS API.md 6.3,
  `kinds=fill,market,swap`), with the same market, `before` and `limit` as `openOrders` and the same answer, `{
  asOfBlock, trades, next }`. `limit` counts the indexing service's history rows: a swap's row is one trade per take
  (below), so a page may hold more than `limit` trades; `next` is the service's cursor, passed on as it is. A fill of its order is `{ id: "<block>.<logIndex>.<subIndex>", isMaker: true, isBuyer
  (its order is a bid), marketId, price, tick, base, quote, rebate, time, tx, order: { kind, pos, slot, index },
  version }`; a take of its own, a market order or each of a swap's takes (of the market, when one is named), is `{ id:
  "<block>.<logIndex>", isMaker: false, isBuyer, marketId, averagePrice (its quote / base before the fee, 1.2),
  firstPrice, firstTick, lastPrice, lastTick, base, quote, fee, time, tx, version }`. `version` is the market's version
  the fill or the take filled (IS API.md 6.3).

An order's fields follow Binance's where they exist:

| Field | Value |
| --- | --- |
| `orderId` | a pool order's id, `pos \| tag << 206` (OI 1.4); null for a sub-order |
| `marketId`, `version`, `kind` | its market and version; `pool` or `batch` |
| `pos`, `slot`, `index` | a pool order's position; a sub-order's slot and index; null where they do not apply |
| `side` | `BUY` for a bid, `SELL` for an ask |
| `type`, `timeInForce` | `LIMIT` and `GTC`, a resting order's, whatever request placed it: the chain does not say whether a place was a `LIMIT_MAKER` |
| `price`, `tick` | its current tick and its price (1.2) |
| `origQty`, `executedQty` | its filled total and the amount it holds open (now while it is open; just before it closed once closed), and its filled total, base wei: `origQty − executedQty` is what still rests, after a modify too, as Binance's amend sets `origQty`. `origQty` is null for a closed order that closed before the indexing service's history begins (`meta.historyFrom`, IS API.md 1.3) or in a month of history it has dropped: it no longer holds the row that closed the order, so the open amount then is not known (IS API.md 3.1 `closed.open`), and no other amount stands in for it |
| `status` | `NEW` (open), `PARTIALLY_FILLED`, `FILLED` (filled, claimed or settled), `CANCELED` |
| `claimable` | the base filled and not claimed yet (IS API.md 3.1 `unclaimed`) |
| `time`, `updateTime` | its creation's block time; its close's, or its creation's while it is open |
| `tx` | its creation's transaction |
| `maker` | the account holding it: the wallet or one of its Broker clones (IS API.md 3.1) |
| `flipPending` | a flip of its pair would claim its fill now (IS ALGORITHMS.md 7.3); false for an order that is no Flip to Make leg |
| `orderListId` | a live Flip to Make pair's leg's pair, `"<clone>:<pairId>"` (IS API.md 3.1 `pair`); null for any other order |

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
kind; an amount is wei, base or quote as named, and null where the indexing service gives none:

| `kind` | What | Its fields |
| --- | --- | --- |
| `fill` | a fill of one of its orders | `order: { kind, pos, slot, index }`, `side`, `tick`, `price`, `base`, `quote`, `rebate` (this fill's, quote wei) |
| `claim` | a claim of one of its orders | `order`, `side`, `tick`, `price`, `base` and `quote` (what it received), `rebate` (the maker part it was paid) |
| `cancel` | a cancel of one of its orders | `order`, `side`, `tick`, `price`, `base` and `quote` (what it refunded) |
| `market` | a take of its own, not through the router | `side` (the take's), `base`, `quote`, `fee`, `take`: the take as `myTrades` writes one (4.3) |
| `swap` | a swap of its own through the router, at its last take | `swap: { sender, flowsKnown, tokenIn, amountIn, payer, nativeIn, tokenOut, amountOut, recipient, nativeOut, takes }`, the indexing service's (each side's fields null when not determined), `takes` each as `myTrades` writes a take |
| `flip` | a flip that grew a leg of one of its Flip to Make pairs | `order` (the leg), `orderListId` (`"<clone>:<pairId>"`, 4.3), `side`, `tick` and `price` (the leg's), `fromVersion` (the version its fills were in), `quantity` (what the flip added to the leg, base), `legQty` (the leg's stored amount after it, base), `roundTrip` |
| `batch_settle` | a batch call that settled fills of its sub-orders | `slot`, `orders` (its sub-orders with fills settled), `base` (received by its bids), `quote` (by its asks), `fee` and `rebate` (the call's settled fees and maker part, quote) |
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
  tick still given above;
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

`address` (a wallet). Answers `{ view, address, asOfBlock, balances }`: one row per token the user holds anywhere or
has orders in, which are the tokens of the deployment's markets and those the indexing service lists for the wallet
(IS API.md 6.1), by token id. A row:

- `tokenId`, `token`, `symbol` (1.3);
- `wallet`: the ERC-20 `balanceOf`, `{ amount, block, hash }`, read through the agreeing providers at the view's block
  by its hash or served from the cache (5.2) with the block it was read at; null when the providers do not agree.
  WETH's row also has `native`, the chain's native balance, the same way;
- `book`, `claimable`, `locked`, `internal`, `flipPending`: the indexing service's (IS API.md 6.1), `asOfBlock` the
  block it read them at; `"0"` for a token it does not list; null where it says null. `flipPending` is what claims of
  the wallet's flip-pending legs would pay now, the maker part included (IS ALGORITHMS.md 7.2, 7.3): the fills of Flip
  to Make legs that a flip of their pair would claim and move to its other leg, which are in neither `claimable` nor
  `locked`;
- `accounts`: the wallet's and each of its Broker clones' part, as the indexing service lists them (IS API.md 6.1
  `accounts[]`), `[{ address, book, claimable }]`: `book` the account's book balance, null when the indexing
  service's is not current (never an old value), and `claimable` what a claim of the account's own records would
  pay, so that the accounts' claimables add up to `claimable`; `[]` for a token it does not list;
- `allowances`: `{ book, router, clones: { "<clone>": … } }`, each as `wallet`, for the book, the router and each of
  the wallet's Broker clones (IS API.md 6.5).

When the indexing service cannot be read, for the balances or for the clones, the request answers `503 -1001` (1.5),
`details.reason` `the indexing service's balances could not be read` or `the indexing service's
Broker clones could not be read`, the balances' when both fail.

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

`address` (a wallet). Answers `{ view, asOfBlock, brokers }`: the wallet's Broker clones, its one-click accounts and
hostings, as the indexing service holds them (IS API.md 6.5) at or above the task's view (`minBlock`, IS API.md 1.4),
`asOfBlock` the block it read them at. As Binance lists an account's sub-accounts, each clone is a row:

- `clone`, `paused`, `createdTime` (its creation's block time), `homeMarketId` (IS EVENTS.md 7.5; null before its
  first order);
- `strategy`: its FlipStrategy, `{ address, enabled, minEligibleFilled }` (the policy's switch and the least fill a
  flip takes, base wei), or null;
- `delegates`: each seat, `{ who, expiry, actions, allMarkets, retired, markets, inflow }`: when the seat ends (unix
  milliseconds; a seat ends once the block time reaches it, so `view.time` tells whether it has; an expiry past u64::MAX
  milliseconds, as a seat that never ends has at 2^64 − 1 seconds, is written as u64::MAX, `18446744073709551615`), its
  action bits, whether it acts in every market, whether it was retired, the markets it is allowed or refused
  (`{ "<marketId>": bool }`), and its inflow allowances, `{ "<token>": { remaining, set } }`: `remaining` the amount of
  the token the seat may still deposit, wei, and `set` a boolean, true when the seat has a cap for the token, which its
  deposits spend, and false when it has none (IS EVENTS.md 5.4, `DelegateInflowSet`); `{}` for a seat of today's
  Broker, which logs no such event (IS EVENTS.md 3.4).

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

- **The last 24 hours** (IS ALGORITHMS.md 6, 8, 9): `apr`, a decimal string of 8 places, null when not computed;
  `rebate24h`, quote wei; `avgLiquidity24h`, quote wei, the mean value of its book orders and its JIT orders (IS
  ALGORITHMS.md 9: a whole hour `H`'s JIT orders are those of its legs flip-pending at `H`, 7.3's "now" being `H`);
  `markets`, the same per market of the scope, `[{ marketId, apr, rebate24h, avgLiquidity24h }]`; `cells`, the 96
  15-minute cells oldest first, `{ rebate, fills, volume }`; `savedVsTaking24h`. When the indexing service's history
  does not cover the last 24 hours, `covered24h` is false, `uncoveredReason` says why (`history_incomplete`), and
  `apr`, `rebate24h`, `cells` and `savedVsTaking24h` are null.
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
- A row: `{ kind, block, logIndex, subIndex, time, tx, marketId, version, order: { kind, pos, slot, index }, side,
  tick, price, filled, orders, rebate, call, savedVsTaking }`. `kind` is `unclaimed`, `claim` or `batch_settle`; its
  log is the order's last fill for an unclaimed row and the settle's for the others; `filled` is base wei, `orders` 1
  or a batch settle's sub-orders, `rebate` quote wei. A batch settle's `order` is its slot alone, its `side`, `tick` and
  `price` null, and `call` its `BatchUpdated`, `{ block, logIndex }`.
- A `savedVsTaking` is the indexing service's (IS API.md 3.2): `{ spread, slippage, fee, total, throughBest,
  excluded }`, signed quote wei.

When the indexing service cannot be read, the request answers `503 -1001` (1.5), `details.reason` `the indexing
service's rebates could not be read`; its cursors are refused as 1.6 says.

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
| `<marketId>@trade` | one message per fill of the market, as a row of `trades`, from the blocks the task applies from its stream (their `Take` logs and fill rows: `taker` the take's owner, and `maker` and `makerOwner` the fill's, as its state's rows carry them, IS EVENTS.md 7.2, 1.4; `rebate` olobook-core's per fill, IS ALGORITHMS.md 6); its view the fill's block's |
| `<marketId>@kline_<interval>` | `{ asOfBlock, kline }`: the newest candle, read as `GET klines` reads it, when it changed; the task looks after each block of its view and every second whether the fills job moved `asOfBlock` on, since the candles follow the view a little behind it. A candle read at an `asOfBlock` below the highest the stream read is older than one it may have sent: while the fills job catches up, nothing is sent until `asOfBlock` is back |
| `<address>@user` | `{ orders, account, trades, tradesComplete }`: the wallet's open orders (`openOrders`' rows, the first 1,000), its `GET account` answer (5.1), and its trades, `myTrades`' rows (4.3, of every market) of the blocks above the view of the wallet's previous message and up to this message's view, newest first, at most 100, from one page of 100 rows of its history: the stream's first message of the wallet, or its first after the wallet had no subscriber, from the first block that named it, and after a `rollback` above its `toBlock` at most. `tradesComplete` is false when that page may not hold them all, and the client reads them with `myTrades`. Each of `orders`, `account` and `trades` is null (and `tradesComplete` false) when the indexing service could not be read for it; trades not read come with the wallet's next message. All are read again at the view after each block that names the wallet: as a fill's, an order event's, a batch call's or a take's owner, maker or taker (a trade of the wallet names it so), as an address whose book balance it may have changed, or as a book Transfer's sender or recipient. A wallet named again while its read is in flight is read once more after it, at the view then |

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
builds are 3.6's `POST`s; every other request is a read, any other `POST` and a WebSocket's upgrade among them, but
`GET /v1/ready`, which is never limited (1.7), and a preflight from an app origin, which CORS answers before the limit
(below). The source IP is the last address of `X-Forwarded-For`, the one the load balancer appended, else the
connection's peer; nothing else names it, so an address a client writes earlier in `X-Forwarded-For` puts it neither in
another bucket nor in the allowlist.

**CORS.** Every HTTP route allows the app's configured origins, and no other origin. A request
whose `Origin` is one of them gets `Access-Control-Allow-Origin` naming it on every answer, a refusal or a `429`
included; its preflight, an `OPTIONS`, is answered `200` by CORS alone, before any route or rate limit, allowing `GET`,
`POST` and `content-type`. A request from another origin, or without one, gets no CORS header, and its `OPTIONS`
reaches the routes, which take none (`405 -1020`, 1.5). A WebSocket needs none: a browser applies no CORS to its
upgrade.
