# Changelog

What each release of this repository changes for a caller, newest first. Each release is the commit its tag
`v<version>` names. The versions follow semantic versioning; before 1.0, a new reducer version
(`olobook_core::REDUCER_VERSION`) or a change a caller's code must follow is a new minor version, and anything else a
new patch version.

## v0.5.2

- The builder and the checks before signing hold every bound the user confirmed to what the calldata enforces, on every
  request, as `docs/spec/TRANSACTIONS.md` 1's table of the bounds each request reads says: a book take's `maxIn` and
  `minOut`, a LIMIT's and a deposit's `maxIn`, whatever the funding, `book_only` included, to the unit. A bound the
  request does not read is refused, never built or signed as if it were absent: a deadline off the router, any bound
  on a cancel, a claim, a ladder or a withdrawal, a take's rounding bound of another request. The builder answers
  `BuildError::Unenforceable` naming it, the checks `Refusal::Bound`.
- A book take's `maxIn` holds what its entries' ticks bound: its amount at the worst tick its list names, backups
  included, and the fee. A caller that sets one for a take from the book account sets it at that bound, from the
  quote's worst tick and amount, not at what the quote fills for: a `maxIn` below it is refused even when the fills
  would cost less. A quote suggests no `maxIn` for the book's own funding, so a build of a quote's suggested bounds is
  unaffected.
- An amend requires `maxIn`: without it a build is a preview (`BuildError::Preview`), as the checks before signing
  already did not sign it.
- A claim with nothing to claim at the view is refused (`BuildError::NothingToDo`): the book would revert it.
- Through a Broker clone, only a cancel or a claim settles where its release asks; every other operation settles
  `Internal`, and a request that asks for its release to go to the wallet for one is refused (`Illegal`, `release`).
- A thin client's build bodies carry every bound the user confirmed; one without bounds is as before.
- `Refusal::Bound` names the bound a call goes past: `maxIn` and `minOut` where it said `amounts` or `the whole new
  escrow`.
- No change to the reducer, to the API's forms or to a type: no caller's code changes. An SDK of 0.5.1 signs what its
  own checks accept: it holds these bounds only once upgraded.

## v0.5.1

- `olobook-core` and `olobook-sdk` share the repository's version, 0.5.1; they were 0.1.0 and 0.4.0. A dependency that
  names a `version` beside its git source changes it. A build body's `sdkVersion` and the `User-Agent` say 0.5.1.
- No change to the API or to the reducer.

## v0.5.0

- Reducer version 5. The hourly values an owner's APR is computed from count the JIT orders of its flip-pending Flip to
  Make legs, at the other leg's tick (`v1-indexing-service` `docs/ALGORITHMS.md` 7.3, 9.2). The core reads the state of
  an indexing service of reducer version 5 only (`v1-indexing-service` v0.11.0 and later).
- The Flip to Make formulas moved to `state::formulas::flip`; they are re-exported where they were.
- This release's `Cargo.toml` still says `olobook-sdk` 0.4.0 and `olobook-core` 0.1.0.

## v0.4.0

- `trades` reads the fill feed. It takes a `TradesQuery` (a market, or none for every market's fills) and a `TradePage`
  (the newest fills, those before or after a page's `next`, or oldest first from a block) in place of a market,
  `before` and `limit`. Each `Trade` gains `market_id`, `maker`, `maker_owner` and `rebate`, none where a backend that
  predates them leaves them out; `@trade`'s messages carry them too.
- A level's orders: `DepthQuery` gains `orders`, and `Level` is generic over its orders, `Level<BookOrder>` for `bids`
  and `asks` and `Level<JitOrder>` for `jit_bids` and `jit_asks`. A level's `orders` is none unless asked.
- `thin_markets` and `thin_trades` follow the new types.

## v0.3.1

- `Balance` gains `flip_pending`: what claims of the wallet's flip-pending legs would pay now, none where the indexing
  service says null and from a backend that predates it. Code that builds a `Balance` by a struct literal names it.
- This release's `Cargo.toml` still says `olobook-sdk` 0.3.0.

## v0.3.0

- Reducer version 4. The core reads the state of an indexing service of reducer version 4 only (`v1-indexing-service`
  v0.10.0 and later).
- Typed market data: `info`, `exchange_info`, `depth`, `trades`, `klines` and the tickers return the types of
  `backend::types`, each with the view it was read at (`Viewed<T>`) and a `min_block`.
- Typed account, orders, quotes and builds: `account`, `open_orders`, `all_orders`, `order` and `my_trades`; a
  build's `enforced`, `estimated` and `simulation` are options, none in a preview.
- A thin-mode stream: `backend::BackendStream` follows the backend's WebSocket topics, reconnects by itself and gives
  `Reconnected` after it subscribes again.
- A wallet's history, Flip to Make pairs and rebates: `history`, `open_order_list` and `rebates`, and the fields the
  backend's `v1` added, each none where a backend that predates it leaves it out.

## v0.2.1

- Requests to a backend and an indexing service, and the stream's handshake, name the SDK as their `User-Agent`
  (`olobook-sdk/<version>`); `with_user_agent` on either client sets another.
- An indexing service at an `https` address streams over TLS (`wss`).
- An answer that is not a success is an error with its status: `BackendError` and `IndexerError` gain the variant
  `Status`, so a `match` that names every variant of either needs an arm for it.
- `crates/olobook-sdk/examples/`: one example per task, in each mode.
- This release's `Cargo.toml` still says `olobook-sdk` 0.2.0.

## v0.2.0

- The first public release: `olobook-core` (reducer version 3) and `olobook-sdk` 0.2.0.
