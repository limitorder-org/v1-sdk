# API changelog

What each release of the backend changes for a client of its API, newest first. A release is the `version` that
`GET /v1/info` gives. The API is not final: a release may change or remove what an earlier one had, and this page says
so under **Removed** and **Changed**. It begins with 0.10.0. `BACKEND_API.md` is the API as it is now.

## 0.12.0

### Added

- **`expectedPair`** in a build's answer: for an amend of a Flip to Make leg, both legs as it would leave them (BACKEND_API
  3.6).
- **`flipFactory`** in each chain of `GET /v1/info`: the FlipStrategyFactory (BACKEND_API 1.1).

### Changed

- **An amend of a Flip to Make leg** keeps the order in its pair. The request is as it was. The main transaction calls
  `amendPair` on the clone's FlipStrategy, where it called the clone's `amend`. A client that keeps a list of the
  contracts it calls adds the strategy. The pair's unclaimed fills flip first, and `quantity` counts what they add to
  the order. A price that leaves the pair's bid not below its ask is refused, as is an amend while the clone is paused
  or its strategy has no seat (BACKEND_API 1.5, 3.6).
- **`sdkVersion`** below 0.8.0 is refused on every build (`-1100`, `sdkVersion`): upgrade the SDK (BACKEND_API 1.1).
- **What an amend or a ladder rests** is held to the market's terms, as an order's rest is: a tick that is no maker tick
  is refused, and so is an amend to a `quantity` worth less than `minQuote` (`-1100`, BACKEND_API 1.5). The refusal names an
  amend's `tick`, `price` or `quantity`, and a ladder's `orders`. A tick above the grid's highest, 66,599,999, is a
  malformed field in every build that takes one.

## 0.11.0

### Added

- **`orderListId`** on closed orders (`allOrders`, `GET order`), on the maker fills of `myTrades` and of `@user`, and on
  the `fill`, `claim` and `cancel` rows of `history`: the Flip to Make pair the order was placed for (BACKEND_API 4.3).

### Changed

- **`orderListId`** of an open order is the pair it was placed for, no longer the live pair whose leg it is now. An
  order left behind by a cancelled pair keeps its id; a plain order placed where a pair's empty leg would rest has none.
  Which orders are the legs of a live pair now is what `openOrderList` answers, not this field (BACKEND_API 4.3, 4.5).
- **An order built through a Broker clone that has a FlipStrategy** rests at no position that a live Flip to Make pair
  of the clone names at the view, nor does one of its probes, so that no pair takes it for its leg. A position was
  picked without regard to the pairs (TRANSACTIONS.md 3, "Position").

### Clarified

The API answers as it did; its documents now say what they left out or said wrongly.

- **An amend's `quantity`** is what the order rests after the amend, not its total as in Binance's amend: what has
  filled is not counted in it. A resting amount of 2^30 base wei or more keeps its first 9 or 10 significant digits, so
  `origQty` can be a little below the `quantity` sent (BACKEND_API 3.6, 4.3).
- **`timeInForce`** is required for a `LIMIT`; a `LIMIT_MAKER` without it is `GTC` (BACKEND_API 3.1).
- **A token's `symbol`, `name` and `decimals`** are null when not read yet, not only when unreadable, and can come with
  a later block. A market's `symbol` then changes: keep a market by its `marketId` (BACKEND_API 1.3).
- **`avgLiquidity24h`** of `GET rebates` is a whole number of quote wei: `Amount` in the OpenAPI document, which had
  `Decimal` (BACKEND_API 5.4).
- **`expiry`** of a delegate in `GET brokers` is an unsigned 64-bit integer, up to 2^64 − 1: the OpenAPI document gives
  its `format`, `uint64` (BACKEND_API 5.3).

## 0.10.0

### Added

- **`POST /v1/{chain}/swap/build`**: a swap of one token for another by their addresses, exact input. It needs no market
  and no quote: it compares the pair's markets and versions, turns `slippageBps` into absolute bounds, and answers the
  calldata with where its amounts are, so that a contract can change them when it runs (BACKEND_API 3.7). An amount that the
  best market does not hold is refused with `details.maxAmountIn`, one that can be swapped.
- **`recipient`** on `POST order/build`, for the takes that go through the router: who receives the output (BACKEND_API 3.1).
- **Flips in takes from the wallet.** `GET quote`, `order/build` and `swap/build` pick the JIT orders of Flip to Make
  pairs as they pick any order, at most 64 in a call. `estimated.flips` lists them, and the main transaction of such a
  take is the router's `swapRoute` with one hop. `maxFlips` sets a lower limit, 0 for a take without flips (BACKEND_API 3.3).
- **`estimated.gas`** in a quote and in a build that takes: what the router call is estimated to use (BACKEND_API 3.3).
- **`batch`** in every build: its transactions as one EIP-5792 request, ready for `wallet_sendCalls` (BACKEND_API 3.6).
- **`GET order`** finds a pool order by `version` and `pos` too, as a fill's `order` gives them (BACKEND_API 4.3).
- **`tokens`** on `GET account`: the rows of the tokens named, up to 100, instead of the default ones (BACKEND_API 5.1).
- **`GET /v1/openapi.json`**: the OpenAPI 3.1 document of the version running (BACKEND_API 1.1).
- Error `-2020`: the book cannot fill the request (BACKEND_API 1.5).

### Renamed and reshaped

One thing now has one name, one unit and one shape in every answer and every request, so that what a client reads in
one it can send in another. The old form of each is gone: a body or a query that still has it is refused (`-1100`).

| Where | 0.9.1 | 0.10.0 |
| --- | --- | --- |
| a pool order's id, `orderId`, in the bodies of `order/amend`, `order/cancel` and `order/claim/build` | a decimal string, though every answer writes hex | `0x` and 64 lowercase hex digits, as every answer writes it (BACKEND_API 1.2) |
| `orderId` in the query of `GET order` | the hex of an answer, in any letter case | the same hex, in lowercase alone (BACKEND_API 1.2) |
| an `orderId` whose tag is none of the market's versions' | a body read its version and its position alone; `GET order` answered `404 -2013` | refused, `details.param` `orderId` (BACKEND_API 1.2) |
| the order in the bodies of `order/amend`, `order/cancel` and `order/claim/build` | fields of the body: `"kind": "pool", "version": 1, "position": 7`, or `"kind": "batch", "version": 1, "slot": 4, "index": 2`, or `"kind": "slot", "version": 1, "slot": 4` | one object: `"order": { "kind": "pool", "version": 1, "pos": 7 }`, or `"order": { "kind": "batch", "version": 1, "slot": 4, "index": 2 }`, or, for a claim, `"order": { "kind": "slot", "version": 1, "slot": 4 }`; or `orderId`, never both (BACKEND_API 1.2, 3.6) |
| `order` in `GET history`, `myTrades`, `GET rebates` and `@user`'s trades | `{ kind, pos, slot, index }` | `{ kind, version, pos, slot, index }`, which a body takes as it is (BACKEND_API 1.2) |
| a batch settle in `GET history` | `"slot": 4` | `"order": { "kind": "slot", "version": 1, "pos": null, "slot": 4, "index": null }` (BACKEND_API 4.4) |
| a batch settle in `GET rebates` | `"order"` with `"kind": "batch"` and `"index": null` | `"order"` with `"kind": "slot"` (BACKEND_API 5.4) |
| `release` of a cancel or a claim through a clone | `"Internal"`, `"OwnerWallet"` | `"book"`, `"wallet"`, as without a clone (BACKEND_API 3.6) |
| `funding` on a cancel or a claim | taken and not read | refused: it is no field of theirs (BACKEND_API 3.6) |
| `version` on a `LIMIT_MAKER` | taken and not read | refused, `details.param` `version`: it never takes (BACKEND_API 3.6) |
| the native ETH output of `order/build` | `unwrapOut` | `nativeOut`, beside `nativeIn` (BACKEND_API 3.6) |
| `symbol` and `marketId` in one request | `marketId` was read and `symbol` was not | refused, `details.param` `symbol`: send one (BACKEND_API 1.3) |
| the take in `GET quote` | `fills`, `amountIn`, `amountOut`, `averagePrice` and `fee`, fields of the answer | the same fields inside `estimated` (BACKEND_API 3.3, 3.4) |
| the take in a build's `estimated` | `{ fills: [{ tick, q, units }], base, quote, fee, averagePrice }`, `quote` before the fee | the quote's: `{ fills: [{ tick, base, quote }], flips, amountIn, amountOut, averagePrice, fee, gas }`, the fee in `amountIn` of a buy and off `amountOut` of a sale (BACKEND_API 3.3) |
| `estimated` of a build that takes nothing | `fills` `[]`, `base`, `quote` and `fee` null | null (BACKEND_API 3.6) |
| whether an order crosses at the view | `estimated.crosses` | `crosses`, beside `estimated` (BACKEND_API 3.6) |
| the order a place would make | `estimated.expectedVersion`, `estimated.expectedPosition` | `"expectedOrder": { "kind": "pool", "version": 1, "pos": 7, "slot": null, "index": null }`, beside `estimated` (BACKEND_API 3.6) |
| a build without a bound it requires, or a ladder's modify without its `mask` | `200`, `transactions` null and `missing` the bounds | `400 -1100`, `details.missing` the bounds, `details.param` the first; a take's numbers come from `GET quote` (BACKEND_API 3.6) |
| a sub-order in the query of `GET order` | `slot` and `index`; `version` and `maker` when more than one matched | `version`, `slot`, `index` and `maker`, all four (BACKEND_API 4.3) |
| when an order closed, in `GET order`, `openOrders`, `allOrders` and `@user` | `updateTime`, its creation's time while it was open | `closedTime`, null while it is open (BACKEND_API 4.3) |
| the wallet behind a take, in `GET trades` and `@trade` | `taker` | `takerOwner` (BACKEND_API 2, 6) |
| a side paid in native ETH, in a `swap` of `GET history` | `nativeIn` or `nativeOut` true, the token WETH's address | `tokenIn` or `tokenOut` the native token's address, `0xeeee…eeee`; no flag (BACKEND_API 1.2, 4.4) |

### Changed

- **`simulation`** runs all of a build's transactions in order, the approvals before the main one, so it is there while
  an approval is still to be sent. It has three more fields, `failed`, `gasUsed` and `insufficientBalance`. A payer that
  holds too little gets its build with `ok` false and what it lacks. `revertReason` is cut at 1,024 bytes (BACKEND_API 3.6).
- **`via`** is a clone of `from` that the view knows, in every build and in `GET quote`; any other address is refused
  (`-1100`, `details.param` `via`), where it was taken as it was (BACKEND_API 3.1).
- **`sdkVersion`** below 0.7.0 is refused on every build (`-1100`, `sdkVersion`): upgrade the SDK. A body without it,
  which was read as the oldest SDK's, gets the current builds (BACKEND_API 1.1).
- A request that no order can fill, and an exact output the book cannot meet, answer `-2020`; they answered `-1100`
  (BACKEND_API 1.5).
- **Takes count gas.** A quote and a take build pick the orders to fill with the gas of each counted: they picked by
  price alone. Between a market's versions, the one that fills more is taken when it also gives more; else the one that
  gives more for what it pays, net of gas. The version that filled more was taken before, and the higher of two that
  filled alike (BACKEND_API 3.3, 3.4).
- **`suggestedBounds` of a quote from the wallet.** An exact input's `minOut` and an exact output's `maxIn` are what the
  take gives or pays, moved by `slippageBps`: they were what every fill at `limitTick` would give or pay. The other
  bounds are as they were, and all of them leave room for the take by price alone (BACKEND_API 3.4).
- An amount less than one unit of the best order is filled by the next at most 100 bps worse that can give one; it is
  refused, `-1100`, only when none can (BACKEND_API 1.5, 3.4).
- **Dust.** An exact input's take is whole when what it leaves is less than one unit of an order at most twice as bad as
  its average price, and dust goes only to an order at most 100 bps worse than that (BACKEND_API 3.2).
- A `slippageBps` of 10,000 in a sale's quote suggests bounds that a build takes, `minOut` `"0"` and the lowest maker
  tick: it suggested none (BACKEND_API 3.4).
- **`apr` and `avgLiquidity24h`** of `GET rebates`: the liquidity that `apr` divides by, which `avgLiquidity24h` gives,
  is still the mean of 24 whole hours and now, but never less than the value of the orders that earned the last 24
  hours' rebates; it was the mean alone. So an order that rested only between two whole hours counts. A pair's
  `avgLiquidity24h` is not the sum of its markets' (BACKEND_API 5.4).
- **`GET exchangeInfo`**, and **`GET ticker/24hr`** and **`GET ticker/price`** without a market, answer at most 1,000
  markets, the lowest ids first, and `next`: pass it as `after` for the markets that follow. It is null when there are
  none, and `limit` asks for a smaller page (BACKEND_API 1.3, 2).
- **`GET account`** answers the tokens the wallet has in the book and the first 1,000 tokens of the markets, by token
  id. It answered the tokens of every market (BACKEND_API 5.1).
- **`GET brokers`** answers at most 1,000 Broker clones, in the order of their addresses, and `next`: pass it as `after`
  for the clones that follow. It is null when there are none, and `limit` asks for a smaller page (BACKEND_API 5.3).

### Removed

- **`intent`** and **`missing`** of a build's answer: what a client asked for is its own to keep, and a build that lacks
  a bound is refused (above).
- **`clones`** in the `allowances` of `GET account` and of `@user`: a build that pays through a Broker clone reads the
  clone's allowance itself and brings the approval it needs (BACKEND_API 5.1).
- **`inflow`** of a delegate in `GET brokers`: the Broker sets no such allowance, so it was always `{}` (BACKEND_API 5.3).
- `simulationSkipped`, with its only value `needs_approval`: nothing is skipped now.
- A batch claim that names a sub-order: name its slot, an `order` of `kind` `"slot"` (BACKEND_API 3.6).
