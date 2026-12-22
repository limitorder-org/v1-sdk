# Changelog

What each release of this repository changes for a caller, newest first. Each release is the commit its tag
`v<version>` names. The versions follow semantic versioning; before 1.0, a new reducer version
(`olobook_core::REDUCER_VERSION`) or a change a caller's code must follow is a new minor version, and anything else a
new patch version.

## v0.6.1

- The minimum Rust version is declared as it is: 1.94.1 for `olobook-core` and `olobook-sdk` (`rust-version`), with or
  without the `alloy` feature, where it said 1.100, the version the repository is developed with. A caller on a
  compiler from 1.94.1 up can now depend on them, and cargo no longer refuses them below 1.100. 1.94.1 is what alloy
  2.8.0 declares and cargo enforces on a caller of the `alloy` feature; the code itself builds on somewhat older
  compilers, but is declared at the one version the repository builds and checks with. A later release that raises it
  says so here.
- No change to the reducer, to the API's forms or to a type: no caller's code changes.

## v0.6.0

### Migrating from v0.5

Every change a caller's code must follow:

- A batch claim names its slot: `OrderRef::Slot { version, slot }`, new, for `Action::Claim`. The book claims a slot's
  every filled sub-order at once, so a claim by a sub-order's index (`OrderRef::Batch`) is refused, by the builder
  (`BuildError::Illegal`, `index`) and by the checks before signing (`Refusal::Illegal`, `index`); a cancel of a slot
  is refused alike (`kind`). An amend of a slot is refused by the builder (`BuildError::Illegal`, `kind`; a build
  without `maxIn` answers a preview first) and by the checks before signing before its kind is read, since they read
  no order's side for a slot (`Refusal::Unverifiable`). A match on `OrderRef` needs an arm for `Slot`. The backend's
  body for it is `kind` `"slot"` with `version` and `slot` (`docs/spec/BACKEND_API.md` 3.6). A thin 0.6.0 client
  claims a batch slot only through a hosted API that accepts claims of `kind` `"slot"`; an older hosted API refuses its
  batch claims.
- `BuildError::Preview { bound }` is `BuildError::Preview { missing }`: every bound the request requires and the user
  did not confirm, at once, in `docs/spec/TRANSACTIONS.md` 1's order (`limitTick`, `maxIn`, `minOut`, the rounding
  bound, then `version`), or a ladder's `mask`. `BuildError` is no longer `Copy`.
- `SdkError::Preview { missing }` is a build without transactions, thick or thin: a thick build's preview, which was
  `SdkError::Build(BuildError::Preview { .. })`, and a thin one's, which was `SdkError::MissingFact("a build without
  transactions")`, its bounds the backend's `missing`. `BuildResponse` reads that field as `missing`, empty for a
  build and from a backend that predates it.
- `BuildError`, `Refusal` and `SdkError` are `#[non_exhaustive]`: a match on one keeps an arm for refusals a later
  minor version adds.
- The output tokens known to take a fee on transfer are `ChainConfig::fee_on_transfer`, the one list for a thick build
  and for the checks before signing; `ThickOptions::fee_on_transfer` is gone, and `ChainConfig` is no longer `Copy`.
  The checks before signing now refuse a router swap with a hard `minOut` (above 0) on such an output token
  (`Refusal::Bound`, `minOut`), as the builder does (`BuildError::Unenforceable`): only its nominal amount is enforced.
  `ChainConfig::from_source` lists none, since only the caller knows them. `Facts` carries the list
  (`fee_on_transfer`) and is no longer `Copy`.
- `OrderLookup::Batch { slot, index }` is `OrderLookup::Batch { version, maker, slot, index }`, the two new fields
  required: a batch sub-order is its maker's in its version, so the wallet and its Broker clones, or two versions of a
  market, can each hold one at the same slot and index, and `BackendSource::order` (`GET order`) names which. `maker`
  is the account holding it, the wallet or one of its Broker clones (`Order::maker`); another answers `400 -1100`, as
  does a lookup that more than one order matches (`docs/spec/BACKEND_API.md` 4.3). `BackendSource::order` sends
  `version` and `maker` with `slot` and `index`, so it needs a hosted API that accepts them; an older one refuses
  them. A lookup of a pool order, `OrderLookup::Pool { order_id }`, is as before.

### Changes

- A ladder's call is TRANSACTIONS 3's "Ladders": a modify of exactly the changed levels, a change of side among them,
  and never a replace, which cost every live sub-order its place in its queue; a cancel of exactly the dropped
  levels, the others left as they are; changes together with drops refused as two transactions
  (`BuildError::TwoTransactions`). The intent's `mask` is the indices the call acts on: a modify requires it, a
  preview without one (`BuildError::Preview`, `mask`), and another is refused (`Illegal`, `mask`). Only the orders a
  call rests are escrowed and held to minQuote, so a kept sub-order below minQuote no longer refuses a cancel of its
  neighbour.
- A ladder of a slot that rests in an older version, a sub-order there with open units, is refused whatever the
  request (`BuildError::TwoTransactions`), its sub-orders there cancelled first, each by its own cancel, where the
  builder made a cancel in the older version that the checks before signing refused. Sub-orders filled whole in an
  older version no longer count as resting there, so they hold up no ladder of the current version; in the current
  version a slot whose sub-orders are all filled whole is not empty, and a ladder of it is a modify, which requires its
  mask.
- The checks before signing sign a cancel of the slot's resting sub-orders less those the intent keeps, and no
  replace (`Refusal::Entry`).
- A thin client refuses a quote within a limit or of one version before it asks (`SdkError::MissingFact`): the
  backend's quote takes neither, picking its version and suggesting its limit. A thick client's is as before.
- A bound a request does not read is refused before anything else of the request: a cancel's or a claim's deadline
  whatever its order, an amend's though its maxIn is missing (`BuildError::Unenforceable`, where it answered
  `NothingToDo` or a preview). A rounding bound past what the call does is refused by its name, `maxExtraOut`,
  `maxUnspent` or `maxUnsold`, where it said `rounding`, by the builder and the checks alike. A router swap's deadline
  at or before the time of the view's block is refused (`Illegal`, `deadline`): the router would revert it.
- The bounds a limit order's and a ladder's plans report, `LimitPlan::Place`'s `escrow`, `RestPlan`'s `max_in` (a
  buy's is `engine::limit::buy_max_in`) and a `SlotPlan`'s `escrow_base` and `escrow_quote`, are the ones the builder
  and the checks hold the call to, from one place.
- `Fixed`, the amount a take request fixes, is `protocol::intent::Fixed`, still at `engine::quote::Fixed`, with
  `Fixed::of(side, amount)` and `Fixed::rounding_bound()`, the name of the rounding bound its take reads.
- `send` (and `Client::submit`) takes each transaction's nonce from the node's count at `pending`, and the sends through
  one `PendingTxs` (one `Client`) never hand two transactions of one sender on one chain the same nonce, nor one below
  the highest count the node gave, so a lower count from a node behind another at the same address hands no nonce out
  again. A nonce is given back when no signature comes of it (the signer refused, its outcome is unknown, or the send
  was dropped while it had the transaction; the confirmation stays spent but for a refusal) and when the node answers a
  signed transaction with an error; the sender's next transaction takes it. A signed transaction whose broadcast had no
  answer keeps its nonce until it is forgotten. Nothing is coordinated across processes or `PendingTxs`, and no gap
  fills itself.
- `PendingTxs::forget` also gives back the nonce the forgotten transaction holds. No status proves that a transaction
  whose broadcast had no answer will not land: forgotten, its nonce goes to the sender's next transaction, and the two
  replace each other if both reach a node.
- A send dropped while it reads the node (the simulation, the gas estimate, the fees, the nonce) leaves its confirmation
  unspent and can be sent again: the confirmation is reserved only right before the wallet is called.
- A token's `[approve_reset, approve]` group goes by the allowance the SDK's node gives at its latest block: at or above
  the approve's amount neither is signed, and with no approval left the main is sent; at 0 the approve goes alone; in
  between the reset goes alone, in `Outcome::Approvals`, and the caller builds again once it lands. Before, the approve
  after a reset was estimated at the latest block without the reset, and the send failed for a token such as USDT; and a
  backend view behind the node could reset an allowance that already covered the need. A caller that builds again before
  the approvals land spends for nothing: another reset and its nonce, or an approve sent again that reverts on chain.
- `OrderBook::current` reads the depth and its view under one lock: the view's generation is always that of the state
  the depth was read from.
- No change to the reducer.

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
