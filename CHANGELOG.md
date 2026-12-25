# Changelog

What each release of this repository changes for a caller, newest first. Each release is the commit its tag
`v<version>` names. The versions follow semantic versioning; before 1.0, a new reducer version
(`olobook_core::REDUCER_VERSION`) or a change a caller's code must follow is a new minor version, and anything else a
new patch version.

## v0.8.1

No code of a caller changes.

- `BackendSource::depth` works against the hosted API again. 0.8.0 and older send the parameter `merged` with every
  query, which the hosted API refuses from its version 0.14.0 on (`-1100`), so that the call always fails there.
  `DepthQuery::merged` stays: `false`, its default, is no longer sent.
- The hosted API no longer joins the markets of a pair into one book, so `merged: true` is sent as before and answered
  with that refusal. For a pair's book, read each of its markets and join them by the price after each market's fee.

## v0.8.0

### Migrating from v0.7

- An amend of a Flip to Make leg through its Broker clone keeps the order in its pair: `engine::build` makes it the
  `amendPair` of the clone's FlipStrategy (`docs/spec/TRANSACTIONS.md` 3, "Amending a leg"), where it made it the
  clone's `amend`. The main transaction's target is then the strategy: a signer that keeps a list of the contracts it
  calls adds it. The approval's spender is the clone, as before.
- `ChainConfig` of `olobook-sdk` has a new field, `flip_factory`, the chain's FlipStrategyFactory: a caller that writes
  its `ChainConfig` itself adds it. `ChainConfig::from_source` fills it, `BackendSource::discover_contracts` finds it
  and checks it on the caller's node, and the `thin_contracts` and `thin_order` examples print it and read it as
  `OLO_FLIP_FACTORY`. A caller that amends through a Broker clone must set it: without it the checks cannot tell a leg
  from another order, and `facts::read` refuses every amend of a clone's pool order (`SdkError::MissingFact`), which
  v0.7 signed.
- From version 0.12 on, the hosted API refuses every build that an SDK below v0.8.0 asks for.
- The checks before signing (`docs/spec/TRANSACTIONS.md` 5) tell a leg by what the chain says of it. For an amend of a
  clone's pool order, `facts::read` reads on the caller's node the clone's strategy (`Rpc::strategy_of`), the pair that
  the strategy has the order's position bound to (`Rpc::leg_pair_of`), and that pair's positions and ticks
  (`Rpc::pair_of`). A leg is signed only as its strategy's `amendPair`, for its own pair, with the new tick and quantity
  of the intent, the other leg's tick as it is and its amount 0; any other order only as the clone's `amend`.
  `protocol::verify::Facts` has a new field, `hosting`: a caller that makes its own `Facts` fills it for such an amend,
  or the check refuses it (`Refusal::Unverifiable`).
- `Order::order_list_id` of `backend::types` is the Flip to Make pair the order was placed for, on a closed order as on
  an open one and whether or not the pair is still live, from version 0.11 of the hosted API on. It was the live pair
  that an open order was a leg of: a caller that told the legs by it reads `BackendSource::open_order_list`, which gives
  the legs of the live pairs.
- `protocol::calls::Call::Strategy` and `Target::Strategy` are new, for `AmendPair` with its encoding and its decoding:
  a match on either enum needs an arm more.
- `engine::flip::FlipRevert::NotOperator` holds an `engine::flip::CannotAct`, why the clone refuses its strategy, where
  it held nothing.
- `BuildError::Leg` is new, with why a leg is not amended (`engine::build::LegRefusal`): the pair's bid would not be
  below its ask, the quantity is more than an order holds, or the strategy cannot act on the clone.

### Changes

- `engine::build` refuses an amend, and `engine::ladder::plan` an order that its call would rest, at a tick that is no
  maker tick of the market (`EngineError::Refused` with `TakeRefusal::TickOutOfRange`, as a limit order's is), or of an
  amount worth less than `minQuote` there (`EngineError::BelowMinQuote`, as a ladder's order was already): the book
  reverts both (`docs/spec/TRANSACTIONS.md` 3, "What an amend or a ladder rests"). An amend that leaves
  the tick and the amount of an order worth less than `minQuote` as they are gets the second refusal too, though the
  book takes it when the order has fills to pay: a claim pays them.
- `engine::build::Build::expected_pair` is new: both legs of an amended leg's pair as the call would leave them, `None`
  for any other build. `backend::types::BuildResponse::expected_pair` is the same as the hosted API answers it, and
  `BackendChain::flip_factory` the FlipStrategyFactory it lists; both are `None` where the API is older than version
  0.12.
- `pending::outcome` reads an `amendPair` as `Outcome::Modified`, with the order at the position and the tick its pair
  has for it after the call, `PARTIALLY_FILLED` when the call paid fills of that order. `pending::Entry::AmendPair` is
  its entry.
- `derived::balances::leg_at` is new: the live pair that an order of a clone's is a leg of, and whether it is the bid.
- A `place`, and the rest of a `takeThenRest`, built through a Broker clone that has a FlipStrategy keeps clear of that
  strategy's live Flip to Make pairs: neither its position nor any of its probes is one that such a pair names in the
  market, a pair of an older version and an empty leg included (`docs/spec/TRANSACTIONS.md` 3, "Position"). The strategy
  could take an order there for its leg. `engine::positions::Picker` does this for a maker that is such a clone; every
  other maker's picks are the same, seed for seed.
- `order_list_id`, the Flip to Make pair an order was placed for, is new on `MakerFill` and on `HistoryEvent::Fill`,
  `HistoryEvent::Claim` and `HistoryEvent::Cancel` of `backend::types` (`docs/spec/BACKEND_API.md` 4.3, 4.4). It is
  `None` for an order of no pair, and for every order where the hosted API is older than version 0.11.

## v0.7.0

### Migrating from v0.6

- `derived::apr::apr` of `olobook-core` takes the scope and the owner's fills:
  `apr(state, &Scope, fills, &Coverage)`, where it took `apr(state, owner, &markets, rebate_24h)`. `Scope` is
  `derived::rebates::Scope`, and `fills` are the `fills` rows of the last 24 hours that the 24-hour rebate is summed
  from. It computes that rebate itself and returns it as `Apr::rebate_24h`. `Apr::mean` is `Apr::avg_liquidity_24h`.
- The APR divides by `L` (`docs/ALGORITHMS.md` 9.1 of the indexing service): the mean of 24 whole hours and now, as
  before, but never less than the value of the orders that earned the rebates. An order that rested only between two
  whole hours counts, for what it was worth before each take that filled it. A pair's `L` is not the sum of its
  markets', so each scope is computed on its own.
- `state::rows::RowOrder` is ordered (`PartialOrd`, `Ord`).
- `DeploymentState::set_token_metadata` of `olobook-core` takes the block it is a change of, first:
  `set_token_metadata(block, token_id, metadata)`, where it was always a change of the block that registered the token
  and was refused once that block was final. A token's metadata that became known later is a change of a later block,
  the state's last one for example, and is undone with it. The block must be one of the batch being made, neither
  committed nor published yet: the state refuses a block whose record it loaded, but does not know what the same process
  committed since, which is the caller's to leave out. `AmendError` has three refusals more: `BeforeRegistration`, for a
  block before the one that registered the token, `Committed`, for a block whose rows the state does not hold, and
  `ChangedLater`, for a block after which another one changed the token already. For the block that registered it, name
  `Token::registered_block`. A token id can name another token after a rollback: a caller that read the metadata
  earlier compares the token's address and registering block first.
- `SourceEvent::Reloading` of `olobook-sdk` says at which block reads stay meanwhile (`block`) and why the snapshot is
  loaded again (`reason`), beside `generation`. `indexer::ReloadReason`, new, is what the source met: the service asked
  for it, a rollback the state cannot make, a hash that differs, a message that cannot be applied, that cannot be read
  or that is past the size limit, or a stream that broke twice after the same block. Its text says it for a log.
- Keep `indexer::Timeouts::idle` well above the service's heartbeat of 10 s: two silences longer than it after the same
  block load the snapshot again, where each only opened the stream again.
- `SourceEvent`, `ReloadReason` and `IndexerError` are `#[non_exhaustive]`: a match on one keeps an arm for what a later
  minor version adds.
- A block's message names the tokens whose record the block changed (`BlockMessage::tokens`), not only those it
  registers: a token is sent again, in a later block, once its symbol, name and decimals are known.
  `TokenMessage::metadata_block` is an `Option`, none while they are not read; the state keeps 0 for it, as before. A
  caller that keeps a token's metadata aside reads it again from the state after each block. A service that names each
  token once, in the block that registers it, is followed as before.
- `ChainInfo::status` is a `ServiceStatus`, where it was the text.
- `EventsPage::rollback` is gone: an `/events` page has none, and a service that still writes the field, as null, is
  read as before.
- `DeploymentState::undo_record` returns `Result<UndoRecord, UndoError>` in place of an `Option`: `NotInJournal` where
  the journal holds no record of the block, and the new `UndoError::BrokenInvariant { block, what }` where a warm range
  list is shorter than the length the journal holds of it, which no reducer run makes. No record is given then.
- `state::RecordError::WarmRanges { block }` is new: `load_journal` and `adopt_for_writer` refuse undo records in which
  a version's warm range list before the block is empty, is no beginning of the state's list, or is shorter than the
  one in an older record (`Absent` counting as the list of length 0). Records the core writes always load. No bytes
  change.
- `state::Flow::add` returns nothing: a sum past 256 bits is held at 2^256 − 1 and leaves the flow `unknown`.
- A client that applies blocks itself on an older core refuses a block that only the new one applies, though the reducer
  version is the same, and loads a snapshot again. Upgrade the client first, then the indexing service it follows: a
  service after v0.13.0 no longer writes `rollback`, which a client before v0.7.0 requires.
- `protocol::intent::Intent` has two new fields, read by a wallet-funded take alone and refused by name (`Illegal`,
  `recipient` or `maxFlips`) on any other request. `recipient` is who receives the output, the user when it is `None`.
  `max_flips` is the most pending flips the take may carry; when it is `None` a build carries at most 64. A take with
  flips is built as a `swapRoute` of one hop; `Some(0)` keeps the call a `swap`. `Intent::unwrap_out` is `native_out`.
- What an intent names and its request does not read is refused by the builder and by the checks before signing, where
  it was ignored: `native_in` and `native_out` on any but a wallet-funded take (`Illegal`, `nativeIn` or `nativeOut`),
  and, without a clone, a `release` on any but a cancel or a claim (`release`).
- `Illegal::parameter` is the API's name: `nativeIn` or `nativeOut` where it was `native`, and `order.kind` where it was
  `kind`, or `index` for a sub-order's claim.
- `ConfirmedBounds::version` is a take's and a LIMIT GTC's alone: any other request, a LIMIT_MAKER too, never takes and
  is refused with one (`Illegal`, `version`), by the builder and by the checks before signing, where it was not read.
- `engine::build::BuildContext` has a new field `gas`, what a unit of gas costs in each token
  (`engine::gas::GasPrices`): `GasPrices::default()` counts no gas.
- A take is described by one type, `engine::EstimatedTake`, as the API's answers describe it (`docs/spec/BACKEND_API.md`
  3.3): its `fills` (`EstimatedFill`: a tick, base and quote), its `flips` (`EstimatedFlip`), `amount_in`, `amount_out`,
  `average_price`, `fee` and `gas`. `TakeQuote::estimated` makes it of a quote. `engine::build::Build::estimated` is
  `Option<EstimatedTake>`, `None` for a build that takes nothing, where it was `Estimated`, which is gone; what else
  that held is beside it, `Build::crosses` and `Build::expected_order`, the `OrderRef` of the order a place would make.
- `BuildError::Preview { missing }` is `BuildError::MissingBounds { missing }`: a build without a bound its request
  requires is refused, and shows no preview. A quote is what shows a take before its bounds are confirmed.
- `Fixed` is `protocol::intent::Fixed` alone; `engine::quote` no longer has it.
- `engine::quote::TakeRequest` has `gas`, `max_flips` and `auto`, which `TakeRequest::new` leaves at none, 0 and false,
  and no `pick_only`: a leg that a flip grows is never named as a spare. `BackupPolicy::max_bps` is an `Option`, `None`
  reaching as far as the request's limit, and `counts_partial` is new, true by default.
- `TakeQuote` has `flips`, `gas` and `amounts()`, what the take pays and gives, and no `worst_quote_amount` or
  `worst_base_amount`: `engine::quote::suggested_bounds` gives the bounds a build needs, `worst_of` the amounts at a
  tick.
- A `max_flips` above 64, the most a take carries, is refused by a build (`BuildError::Illegal`, `maxFlips`), a swap's
  too, and by a quote (`EngineError::TooManyFlips`). The checks before signing hold a call to the intent's number alone.
- `EngineError` has five new variants: `TooManyFlips`; `BelowUnit`, an amount less than one unit of the best order and
  of any at most 100 bps worse, which was `NothingExecutable`; and `NoMarket`, `InsufficientDepth { max_amount_in }`,
  its amount `None` where none that can be swapped was found, and `AutoExactOut`, a swap's. It is `#[non_exhaustive]`.
- `engine::jit::JitOrder` is a pending flip that a take may carry, with its `clone`, `tick` and `quantity` and without
  `probes`. `TakeRequest::max_flips` lets a quote carry flips, where `place_pending` and `keys` put them on the view and
  named them; both are gone. `flips_of` returns a `Result`.
- `engine::quote::Executable`, `engine::walk::walked_base` and `engine::walk::capacity` are gone.
- `derived::rebates::fill_amounts` fails with an `ArithmeticError`, the only failure it has, where it failed with a
  `DerivedError`.

`olobook-sdk` speaks the API as `docs/spec/BACKEND_API.md` and `docs/spec/TRANSACTIONS.md` now state it, and that alone:
it needs a hosted API of version 0.10.0 or later, which refuses the forms an older SDK sends.

- One function each, with a `min_block` (BACKEND_API 1.4): `Client::prepare(intent, bounds, min_block)` and
  `BackendSource::build(intent, bounds, min_block)`, where `prepare_at` and `build_at` stood beside them, and
  `Taker::quote(req, maker, funding, slippage_bps, min_block)`. `None` asks for no block.
- The lists of markets are read a page at a time (BACKEND_API 1.3, 2): `BackendSource::exchange_info(
  include_proprietary, page, min_block)`, `tickers_24hr` and `ticker_prices` take a `MarketPage`, whose `after` is a
  market id and `limit` 1 to 1,000. `MarketPage::default()` is the first page, up to 1,000 markets in market id order.
  `ExchangeInfo::next` is the `after` of the next page, `None` when no market follows, so a caller that wants every
  market asks until then. The two ticker lists answer a `Tickers`, its `tickers` and its `next`, where they answered a
  `Vec`.
- `BackendSource::account(address, tokens, min_block)` names up to 100 tokens by address and answers their rows alone;
  one that is neither a market's nor listed for the wallet is refused. With none (`&[]`) it answers every token the
  indexing service lists for the wallet and the markets' tokens, now the first 1,000 of these by token id
  (BACKEND_API 5.1).
- `Allowances` has the wallet's allowances for the book and the router alone; its `clones` is gone (BACKEND_API 5.1).
- `BackendSource::brokers(address, page, min_block)` reads a wallet's Broker clones a page at a time, by their addresses
  (BACKEND_API 5.3): it takes a `BrokerPage`, whose `after` is a clone's address and `limit` 1 to 1,000.
  `BrokerPage::default()` is the first page, up to 1,000 clones, and `Brokers::next` is the `after` of the next page,
  `None` when no clone follows.
- `BackendSource::quote` takes a typed `QuoteQuery` in place of pairs of strings, and `trade::quote_query` is gone.
  `QuoteMaker` is `backend::types::QuoteMaker`, still re-exported from `trade`.
- `Taker::market` and `Taker::limit` take what was quoted, `(maker, &req, funding)`, a `QuoteMaker` and a `TakeRequest`,
  so that a quote and its intent name the same wallet and the same clone (`Intent::via`), the same amount, the same time
  in force and the same most flips: `Intent::max_flips` is `req.max_flips` of a take from the wallet, 0 unless the
  caller raises it, and a thin quote and its build send the same number.
- A thin quote is refused, `SdkError::MissingFact` naming the field, when its `TakeRequest` says what no parameter of the
  API's quote does: a `crossing`, `absorbers`, `backups`, `max_orders`, `rests`, `gas` or `auto` other than
  `TakeRequest::new` gives, as a `limit_tick` and a `version` were.
- `trade::Quote::Engine` holds an `EngineQuote`: the `view`, the core's `take`, the take `estimated` as the API
  describes it, and `gas_price`, what a unit of gas was counted at. `Quote::estimated` and `Quote::version` read either
  mode's.
- A thick client counts gas (TRANSACTIONS 3, "What gas costs"): a quote, and a build of an `IOC` or `FOK` take, read
  `eth_gasPrice` on the client's node. Without a price, or without a USD price of the quote token or of the router's
  WETH, the orders are picked by price alone and `EngineQuote::gas_price` is `None`. `ThickOptions::usd` is new, what
  those USD prices are computed with: `None` is `trade::usd_settings` of the chain.
- `SdkError::Preview { missing }` is `SdkError::MissingBounds { missing }`, in both modes. A thin build without its
  bounds is the API's `400 -1100`, whose `details.missing` `BackendError::missing` reads.
- `BuildResponse` always has its `transactions`, `enforced` and `simulation`, and has no `missing` and no
  `simulation_skipped`. `estimated` is the core's `EstimatedTake`, `None` for a build that takes nothing; `crosses` and
  `expected_order` are beside it; `batch` is the EIP-5792 form of the transactions, as sent, which no check reads.
  `Simulation` has `failed`, `gas_used` and `insufficient_balance`. `BackendQuote` holds its take in `estimated` too,
  and `QuoteFill`, `Estimated` and `EstimatedFill` of `backend::types` are gone.
- An order is named by one type, `OrderName`: its `kind`, `version`, and `pos`, or `slot` and `index`. It is the `order`
  of `MakerFill`, `HistoryOrder`, `RebateRow` and `BatchSettle`, whose `slot` it replaces, and `FilledOrder` is gone.
  `OrderKind::Slot` is new. `OrderName::order` is the `OrderRef` a cancel, a claim or an amend takes.
- `orderId` is `0x` and 64 lowercase hex digits, where it was decimal. `OrderLookup::Id { order_id }` finds an order by
  it, which `OrderLookup::Pool { order_id }` did; `OrderLookup::Pool { version, pos }` finds a pool order by its place.
- `Trade::taker` is `taker_owner`, the wallet behind the take. `Order::update_time` is `closed_time`, `None` while the
  order is live. `Delegate::inflow` and `Inflow` are gone, and so are `Swap::native_in` and `native_out`: a side paid in
  native ETH names the API's address of it (BACKEND_API 1.2) as its token.
- The fields every answer has are no longer an `Option`: of `Trade`, `market_id`, `maker`, `maker_owner`, `rebate` and
  `version`; of `MakerFill` and `OwnTake`, `version`; of `Order`, `maker` and `flip_pending`; of `Balance`, `claimable`,
  `locked`, `flip_pending` and `accounts`; of `Market`, `versions` and `listed_time`; `Token::token_id`;
  `Ticker24h::quote_fee`; `Swap::flows_known`; and `Depth::jit_bids` and `jit_asks`. An answer without one is a
  `WireError`.
- The types that may grow are `#[non_exhaustive]`: every answer of `backend::types`, `BackendError`, `RpcError`,
  `SignError`, `TimedOut`, `StreamEvent` and its variants, `stream::Topic`, `trade::Quote`, `send::Outcome`,
  `DiscoveredContracts`, and what `pending` answers: `Status`, `Outcome`, `Entry`, `OrderStatus`, `Order`, `OrderId`,
  `TakeFills` and `SubResult`. A `match` on one of the enums keeps an arm for what a later version adds, a pattern on
  one of the structs or variants ends in `..`, and no struct of them is made by a literal outside the crate: a test
  reads an answer of the API from JSON, with its `read`. What a caller builds, a query, a request, an intent, a
  `PendingTx`, stays open.

### Changes

- `IndexerSource` takes messages of the stream of up to 128 MiB, a limit the SDK now sets itself. A larger one loads the
  snapshot again.
- `IndexerSource` has one rule for each failure of the stream, and its documentation lists them. A message it cannot
  read or apply loads the snapshot again. An open stream that breaks, in the middle of a message, by its silence or by a
  close 1009 (message too big), is resumed after the last applied block, and loads the snapshot the second time in a row
  after the same block; a stream that does not open, or that is closed with another code, is not counted. A reload asked
  for less than 30 s after the last one was swapped in waits first, `reconnect` and then twice as long each time, up to
  30 s.
- `IndexerOptions::reconnect` is at least 10 ms: a shorter one, zero too, is taken as 10 ms.
- `IndexerSource` sets a token's metadata only when the message's address for the token is the one the state holds for
  its id. Another address is a message it cannot apply (`IndexerError::TokenAddress`, new).
- `IndexerSource::connect` loads the snapshot once more for any page it cannot read or apply, and then fails. A page
  that says that more follow and has no block is an error (`IndexerError::Protocol`).
- `engine::swap::plan` is new: a swap of all of one token's amount for another (`docs/spec/BACKEND_API.md` 3.7), on the
  best market and version of the two tokens, with its slippage, at most 10,000 bps, made into an absolute `limitTick`
  and `minOut`. The call takes the router's auto amount, so that a caller can write other amounts over it, at
  `amounts_offset`. A swap weighs at most 16 takes, one a version of a market: of more versions with orders for it, the
  16 that a simple take of the amount, by price alone and with no flip, ranks first. A swap whose best take runs out of
  orders is refused with an amount that can be swapped, when one is found. `BackendSource` has no function for the API's
  `swap/build`, and the checks before signing refuse its transaction, whose bounds no user confirmed.
- A take can count gas (`docs/spec/TRANSACTIONS.md` 3, "Picking orders"): given a gas price, the orders are picked by
  what they cost with the gas each adds, the take that price alone picks is made beside it, and the better of the two
  stands. A build whose picked take misses a confirmed bound makes the take by price alone instead
  (`engine::quote::quote_by_price`).
- A wallet-funded take can carry the pending flips of its market's Flip to Make pairs, at most 64
  (`docs/spec/TRANSACTIONS.md` 3, "Flips"). The checks before signing sign a `swapRoute` in that one shape, a hop of the
  market's current version from the payer to the recipient that keeps nothing, with no more flips than the intent
  allows; any other route is refused as before (`Refusal::Entry`). They hold the recipient to the intent's.
- Between a market's versions a quote takes the one that fills more of the request when it also gives more, else the one
  that gives more for what it pays; it took the one that fills most.
- What an exact input leaves is dust, and its take complete, when it is less than one unit of an order at most twice as
  bad as the take's average price. Only an order at most 100 bps worse than that average takes dust up, a backup too,
  but for a swap's. An amount less than one unit of the best order goes on to the next at most 100 bps worse that can
  give one.
- `engine::quote::suggested_bounds` is new: the absolute bounds a quote suggests for its build
  (`docs/spec/BACKEND_API.md` 3.4), wide enough for the take quoted and for the one by price alone.
- The orders a take fills are listed best price first, pool orders and batch groups alike; pool orders came first.
- `RouterCall` has `amounts`, `with_amounts`, `amounts_offset` and `one_take`, which reads a `swap` and a `swapRoute` of
  one hop alike.
- `protocol::amount::held_add` is new: a sum of amounts no contract holds, held at 2^256 − 1. `derived::day`, `apr`,
  `balances` and `rebates` hold their sums so, and `derived::hosting::hosting_value` answers `None` for a value that
  does not fit 256 bits.
- The API's changelog is published beside its documents, `docs/spec/API_CHANGELOG.md`, and so is its OpenAPI 3.1
  document, `docs/spec/openapi.json`, for a client in another language to be generated from: the one a hosted API of
  0.10.0 serves at `GET /v1/openapi.json`.
- The gas limit of a transaction is the node's estimate and 20% over it, but no more than the chain lets one transaction
  use: 16,777,216 on Ethereum, Base and BSC, 32,000,000 on Robinhood Chain. A take with many flips can come close to it.
- A mined `swapRoute` of one hop, a take that carried flips, is read as a `swap` is: `FILLED` when its amount is filled
  to its unit, else `EXPIRED`, with its fills (`pending::outcome`).
- `Rpc::gas_price` is new: `eth_gasPrice`. `derived::prices::whole_price` and `average_price` are public: a price and a
  take's average in whole tokens, as the API writes them. `engine::EstimatedFlip::order_list_id` is its pair's id there.
- A block with `PoolWarmed` logs costs one hash of the version's list, however many logs it has.

The reducer is the same (version 5).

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
