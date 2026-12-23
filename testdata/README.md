# testdata

Frozen conformance data for `olobook-core`: event streams of a local devnet, the oracle's book hash after every block
of them, the chain's own words after every block, the core contracts' own values, and the oracle's takes. The oracle is
a reference reducer, not published, and so are the tools that made this data, which run scenario scripts on the
periphery's contracts. Everything here was made once and is never edited by hand: a file that changes is made again,
and this README says why.

Some fixtures are not published with this repository, and neither are the tests that read them.

A name such as `devnet-cf530eb`, `ts-a89514f` or `solidity-f223b4e` carries, as a version label, the commit of the
contracts or of the oracle it was made with; those commits are internal. `devnet-cf530eb` labels the core whose code
v1-core `8ae05c4` publishes.

The tests hold the core to three things:

- **The oracle.** The book hash (STATE.md 9.1, tags 0 to 9) of the core's state after each block equals the one the
  oracle gives for the same block.
- **The chain.** On the devnet streams, every word the core keeps (positions, slots, configs, fee pots, settings, pair
  defaults, the native balance) equals what the book returned for `eth_call` at that block. These values owe nothing
  to the oracle.
- **The clones and strategies.** On `devnet-c82f40b`, at every block with a log of a clone, a strategy or a factory,
  the clones, seats, strategies, live pairs and leg bindings the core keeps equal what those contracts answer for
  `eth_call` at that block (`hosting-words.jsonl`). The keys come from the stream's logs and the values from the
  chain.

## Layout

```text
testdata/
  streams/<name>/
    meta.json                     the deployment, the block range, the counts, how it was fetched
    blocks.jsonl                  one line per block with a log, and one for the last block
    ts-book-hashes.jsonl          the oracle's book hash after each of those blocks
    oracle.json                   how ts-book-hashes.jsonl was made: oracle commit, node, script, inputs' sha256,
                                  normalizations
  streams/devnet-full/            also:
    chain-words.jsonl             the book's own words after each block, read with eth_call at that block
    orphan.jsonl                  block X as first mined, before the reorg replaced it
    reorg.json                    the reorg: X, its parent, both hashes
    ts-book-hashes-orphan.jsonl   the oracle's book hash after X as first mined
    oracle-orphan.json            how that hash was made
  streams/devnet-cf530eb/         the same as devnet-full's but the oracle's files (the oracle follows no TAKE op), and:
    chain-words-orphan.jsonl      the book's own words at X as first mined, read before the reorg replaced it
  streams/devnet-c82f40b/         chain words as devnet-cf530eb's, the oracle's files to its first TAKE op, and:
    hosting-words.jsonl           the clones' and strategies' own words at each block with a log of theirs
    scenario.json                 the scenario's actors and salts, and the factory's answers for its CREATE2 clones
  anvil/devnet-cf530eb.state.json.gz  the anvil node that made devnet-cf530eb, dumped at its last block
  vectors/solidity-f223b4e.jsonl  values the core contracts' own libraries and encoders computed (Vectors below)
  engine/ts-a89514f.jsonl         the oracle's takes on devnet-full's last state (Engine vectors below)
  engine/ts-a89514f.json          how they were made: oracle commit, the stream's sha256, the options, the script
  engine/app-takes.txt            takes with gas counted, as OloBook's app picks them and as the rule does (App takes
                                  below)
```

## Formats

`blocks.jsonl`, one JSON object per line, in block order:

```json
{
  "number": 587,
  "hash": "0x…",
  "parentHash": "0x…",
  "time": 1795600000,
  "logs": [{ "address": "0x…", "topics": ["0x…"], "data": "0x…", "logIndex": 0, "txHash": "0x…", "txIndex": 0 }],
  "senders": { "0x<tx hash>": "0x<from>" }
}
```

- `logs` are every log of the block that the indexing service's filters return (EVENTS.md 2: F1 to F9), deduplicated
  by position and in log order. Addresses are lowercase. A stream whose `meta.json` names an Uncross contract,
  `devnet-full`, was fetched from an earlier periphery build while F3 read that contract; Uncross is not a source
  (EVENTS.md 2, 3.3), so `olobook-conformance` reads it without that contract's logs, as the filters fetch it. That
  build's FlipStrategyFactory is older than the pair model's and never configured (CONFIG.md 5; EVENTS.md 3.5: its
  strategies log `Flipped` under the same topic 0 with another meaning), so `olobook-conformance` configures no flip
  factory for such a stream and reads it without the logs of that factory and of the strategies it made (F6, F7).
- `senders` holds the `from` of the transactions the reducer needed when the stream was fetched: those of a router or
  Uncross take, and the one of the book's first log (the deployer, SYNC.md 2.4). Uncross not being a source, the
  reducer reads only the router takes' (EVENTS.md 7.1).
- A block with no log is absent, except the stream's last block, present with `"logs": []`.
- Above 4 MB the file would be kept as `blocks.jsonl.gz` (gzip at level 9); `olobook-conformance` reads either, and
  `oracle.json` records the sha256 of the uncompressed text. No published stream is that large.

`ts-book-hashes.jsonl`: `{"block", "hash", "bookHash"}` per line of `blocks.jsonl`, the hash as a 0x-prefixed 32-byte
word.

`chain-words.jsonl`: one line per line of `blocks.jsonl`, read with `eth_call` at that block.

| Field                              | Reads                                                                                                                                      |
| ---------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| `positions`                        | `[marketId, version, pos, word]`: `orderWord(C, pos)` for every position the block touched, C its version's config word                    |
| `slots`                            | `[marketId, version, maker, slot, word, settlement]`: `batchOf(C, maker, slot)` for every slot the block touched                           |
| `configs`                          | `[marketId, C]`: `configOf(marketId)` for every listed market                                                                              |
| `pots`                             | `[tokenId, amount]`: `balanceOf(tokenId, address(0))` for every registered token                                                           |
| `owner`, `pendingOwner`            | `owner()`, `pendingOwner()`                                                                                                                |
| `feeRecipient`, `listingFee`       | `feeRecipient()`, `listingFeeCurrent()`                                                                                                    |
| `globalFloorPpm`, `globalMakerBps` | the global values `pairDefaultsOf` returns                                                                                                 |
| `pairs`                            | `[token0, token1, floorPpm, floorSet, makerBps, shareSet]`: `pairDefaultsOf(token0, token1)` for every pair the stream has set defaults of |
| `native`                           | `eth_getBalance(book)`                                                                                                                     |

The keys to read come from a replay of the stream; every value is the chain's.

`hosting-words.jsonl`: one line per block of `blocks.jsonl` with a log of a clone, a
strategy or a factory, or a book log naming a clone in its topics, and one for the last block, read with `eth_call` at
that block. Its keys come from the stream's logs alone: the configured factories' `BrokerCreated` and
`StrategyCreated`, the clones' `DelegateAdded`, the strategies' `PairSet`, `PairCancelled` and `Flipped`, the book's
`MarketListed` and `MarketConfigSet`.

| Field        | Reads                                                                                                                                                                          |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `clones`     | `[clone, owner, paused]`: `owner()`, `paused()` of every clone the BrokerFactory's logs name                                                                                   |
| `seats`      | `[clone, who, expiry, generation, actions, active, allMarkets]`: `delegateOf(who)` of every `who` a clone's `DelegateAdded` names                                              |
| `strategies` | `[strategy, broker, enabled, minEligibleFilled, nextPairId]`: `broker()`, `policy()`, `nextPairId()` of every strategy the FlipStrategyFactory's logs name                     |
| `pairs`      | `[strategy, marketId, version, pairId, bidPos, askPos, bidTick, askTick, live]`: `pairOf(C, pairId)` of every id below `nextPairId`, in every version the strategy's logs name |
| `legs`       | `[strategy, marketId, version, pos, bound, pairId]`: `legPairOf(C, pos)` of every position the strategy's logs name                                                            |
| `accounts`   | `[clone, tokenId, balance]`: `balanceOf(tokenId, clone)`, every clone's book account of every registered token                                                                 |

## Streams

| Name             | Chain       | Blocks   | Lines | Logs | Clones | Strategies | Fetched from          | Fetched    |   Size |
| ---------------- | ----------- | -------- | ----: | ---: | -----: | ---------: | --------------------- | ---------- | -----: |
| `devnet-full`    | anvil 31337 | 1 to 587 |   445 |  540 |      2 |          3 | anvil (Foundry 1.8.5) | 2026-11-25 | 1.1 MB |
| `devnet-cf530eb` | anvil 31337 | 1 to 604 |   459 |  591 |      2 |          2 | anvil (Foundry 1.8.5) | 2026-12-02 | 4.1 MB |
| `devnet-c82f40b` | anvil 31337 | 1 to 59  |    29 |   86 |      3 |          2 | anvil (Foundry 1.8.5) | 2026-12-13 | 0.1 MB |

With `anvil/` (9.3 MB), the published test data holds 15 MB. Only the anvil dump is gzipped (40 MB as anvil writes
it). `devnet-cf530eb`'s size counts its chain words (3.6 MB): every word the state holds, after every block.

### devnet-full

A fresh anvil (Foundry 1.8.5) with the core and an earlier periphery build, then:

1. the periphery's own devnet scenario of that version, `script/devnet.sh --random 200 --seed 7`: every book event of
   OLO_INDEXING 4.2 through every call path of 4.3, several market versions, the sentinel, Flip to Make;
2. a scenario script of ours, the events that scenario does not emit: a proprietary listing and its lister, a
   crossed market and three uncrosses (two in one transaction) with their sweep, a router swap of tokens that log
   their Transfers, a clone's delegate, inflow, deposit, withdrawal, rescue, nonces and pause events, strategies of a
   known and of a self-built broker, and a plain transfer to the book;
3. a reorg of the last block: block 587 (X) was mined with a place at position 20 and a take of it, fetched into
   `orphan.jsonl`, then replaced through `anvil_reorg` by X', a place at another tick that nobody takes.

Every topic0 of the sources it was fetched with appears in it at least once; the Uncross contract's `Uncrossed` and the
earlier build's strategies' events are not read (Uncross is not a source, EVENTS.md 2, 3.3; that FlipStrategyFactory is
not configured, CONFIG.md 5).

The reorg is tested as STATE.md 6 describes it: apply the stream before X and then X as first mined, compare with
`ts-book-hashes-orphan.jsonl`, roll back to the fork parent (586), compare with the line for block 586 of
`ts-book-hashes.jsonl`, apply X', compare with the line for block 587.

### devnet-cf530eb

A fresh anvil (Foundry 1.8.5) with the core whose code v1-core `8ae05c4` publishes and an earlier periphery whose
FlipStrategy has v1-periphery's pair model, then:

1. the periphery's own devnet scenario of that version, `script/devnet.sh --random 200 --seed 7`: every book event
   through every call path, several market versions, the sentinel, multicall streams led by TAKE ops (a TAKE then a
   PLACE, a TAKE with REST then a CANCEL), modifies that keep an order, and Flip to Make pairs (hosted by a Stream,
   flipped by FLIPS hops and directly, a pair moved out of an older version, a pair cancelled and one amended);
2. a scenario script of ours, the events that scenario does not emit: an uncross as the caller's multicall of two
   TAKE ops (two Takes, no Ops), a TAKE with REST whose rest a later stream's CANCEL ends, orders kept below minQuote
   by `modify`, a MODIFY op and a batch modify (v1-core `8ae05c4` lets a kept order stay below minQuote; the scenario
   keeps orders of a market whose minQuote is 1 wei), a clone's bulks with a Stream operation of a TAKE and a PLACE
   and of a TAKE alone, a proprietary listing, a router swap of tokens that log their Transfers, every clone event, a
   strategy and its PolicySet, and a plain transfer to the book;
3. a reorg of the last block: block 604 (X) was mined with a place at position 20 and a multicall of a TAKE of it
   and a PLACE, fetched into `orphan.jsonl` with the chain's words at X (`chain-words-orphan.jsonl`), then replaced
   through `anvil_reorg` by X', a place at another tick that nobody takes.

The oracle follows no TAKE op, so this stream has no `ts-book-hashes.jsonl`. Its chain words come from
`olobook-conformance`'s ignored test `record_chain_words`, run by the generator against the node: after each block the
core applies, every word its state holds (every position, slot, market, fee pot and pair default it knows, the
settings and the native balance), read with `eth_call` at that block. The core only chooses which keys to read; every
value is the chain's, and the comparison covers every known word at every block, not only the block's own.

The pair strategies' events (the Flip to Make pairs' `PolicySet`, `PairSet`, `PairCancelled` and
`Flipped`, a move's included) all apply with no anomaly, and the live pairs the logs leave are the state's (EVENTS.md
5.6). The reorg is tested with chain words at each step: the parent's, X's as first mined, and X''s.

### devnet-c82f40b

The contracts of v1-core `8ae05c4` and v1-periphery: a fresh anvil (Foundry 1.8.5) on which a scenario script of ours
deploys the book and its extension of v1-core `8ae05c4` and the BrokerFactory and FlipStrategyFactory of v1-periphery,
from their `script/build.sh` builds, lists one market of two tokens that log their Transfers, and runs what this
periphery adds, one transaction a block:

1. clones made by CREATE2: `createAt`, sent by a third party for an owner who approved its tokens to the clone's address
   before the clone existed, and `createWithAt` with a delegate and a FlipStrategyFactory module; beside them a clone
   made by `create`, whose owner makes its strategy with `FlipStrategyFactory.create` and seats it;
2. a bulk's Flip operations (IBroker `runBulk`, OpKind 8), each flipping another clone's Flip to Make pair just in time
   for the take after it: a typed Take whose entry the flip patches to the position it probed to (block 42); a
   delegate's TakeAndRest whose stale entry it patches (45); a bulk of the clone whose own pair it flips, which the
   clone's lock skips (49); two flips before one take, the second naming no pair and no entry, the take that of the
   leg of the same owner's other clone, a self-trade (50); a Stream whose TAKE op the flip patches (54);
3. whole-balance withdrawals (`type(uint256).max`): `withdraw` (55), an `ownerSeries` of two, the second finding
   nothing (56), `rescueToken` (58), and last a `withdraw` of an empty account, which logs nothing (59, the stream's
   last block).

There is no router and no reorg: devnet-cf530eb holds those. The oracle follows no TAKE op, so `ts-book-hashes.jsonl`
runs to block 53, the block before the Stream (the oracle's last block). The chain words are `record_chain_words`'s,
every word the state holds after every block, as devnet-cf530eb's; `hosting-words.jsonl` holds the clones' and
strategies' own words; `scenario.json` the scenario's actors and salts, the BrokerFactory's implementation and its
`cloneAddress` answers. No anvil dump is kept: no test reads the node again.

### The anvil dump

`anvil --load-state` of `anvil/devnet-cf530eb.state.json.gz` (gunzipped) serves the stream's blocks and logs as they
were made: fetching it again gives a `blocks.jsonl` identical byte for byte to the frozen one. It keeps the state of the
last block only: `eth_call` at an earlier block is refused (`BlockOutOfRangeError`). A test that reads the chain through
it therefore reads at the last block (604), and the earlier blocks' words are those of `chain-words.jsonl`, read while
the node that made them ran.

## Vectors

`vectors/solidity-f223b4e.jsonl` holds values the core contracts' own libraries computed: each line is a value the
core's own `PriceGrid`, `OloMath` and `OloOps` encoders, or a deployed book, returned, so it owes nothing to any SDK.
They were made by the core's Solidity vectors test at the commit the file's name labels. `olobook-conformance` reads
them (`tests/vectors.rs`).

Read, each value the one v1-core `8ae05c4` gives for the same inputs: `price`, `toUnits`, `money`, `worthMin`, `snap`,
`tickAt`, `tickAtOrBelow`, `placeW`, `posW`, `modifyW`, `takeW`, `restW`, `tag`, `poolEntry`, `slotGroup`, the amount
words of `batchW`, and by the engine's walk (in `olobook-core`, `engine/walk/vectors.rs`) every `take`, `rest` and
`quoteBudget`. Not read: the params words of `batchW` and every `slotOp`, and the vectors of listings, admin logs and
the fee cap, which do not follow v1-core `8ae05c4`.

## Engine vectors

`engine/ts-a89514f.jsonl` holds what the oracle sends for a take, on devnet-full's state after its last block: for every
market, version and side with resting orders, a sell of base, a buy of base, a buy for quote and a sell for quote, each
at six sizes from one wei to half again past the side's depth (359 cases). Each line is the request and the oracle's
quote: the amount, FOK's maxLeft, the mode, the list, the base and quote amounts on the quoted book, the residual and
whether it is complete, or the refusal. The options are those the engine's defaults match: the honest book (crossed
orders left out), absorbers and backups as `AbsorberPolicy::default()` and `BackupPolicy::default()` bound them, no
selection by gas, no slippage, no snap amounts, the version named. `olobook-conformance` (`tests/engine_vectors.rs`)
quotes each case with the engine by price alone and requires every field to be the oracle's, but for the order of the
list: TRANSACTIONS 3 names the orders picked best price first, where the oracle lists pool orders before batch groups,
so the test compares the orders each list names, with their ticks.

The vectors do not exercise what else the documents set otherwise than the oracle: BACKEND_API 3.4 compares versions
by what their takes give net of gas, where the oracle ranks by price, so each case names its version; and no case counts
gas.

## App takes

`engine/app-takes.txt` holds takes picked with the gas of each order counted (TRANSACTIONS 3, "Picking orders") by two
implementations that are not the core's: the functions of OloBook's app, whose behaviour the rule follows, and the rule
written a second time, in TypeScript, from the document. Neither is part of this repository. The books are a snapshot of
2026-12-21 of every live book with a gas price in its quote token (Ethereum and Robinhood Chain), and made-up ones of
what a live book has little of: dust at the best prices, many small flips, more flips than a take may carry with little
that rests behind them, a last order filled in part, batch slots, orders far from the best price, flips at very low
prices, and orders in units of 1.5 to 150 USD, 1.5% to 150% behind small ones, which say what is dust or do not. Each
book is asked for 10 to 20,000 USD, at the gas price it was read with, at a hundred times that and, when it has flips on
offer, with no gas price: 1,575 takes. Both implementations count the gas of TRANSACTIONS 3, "What an order adds", for a
call, a pool order, a slot, its orders and a flip. One line each, fields by spaces:

| Line                                                        | Holds                                                                                               |
| ----------------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
| `book <name> <side> <feePpm>`                               | a side of one version, `sell` or `buy` the taker's                                                  |
| `order <kind> <tick> <q> <units> <slot> <index>`            | its orders, best price first, by index from 0: `pool`, `batch` or `flip`, what a pending flip adds   |
| `gas <num> <den>`                                           | what a unit of gas costs, quote wei, or `gas none`: the price of the takes below it                 |
| `take <kind> <amount>`                                      | a request: `baseIn` and `baseOut` base wei, `quoteIn` a budget                                      |
| `app <base> <quote> <gas> <order>=<base>,…`                 | what the app's functions make of it, with their limit of 24 flips; `quote` with the fee             |
| `rule <base> <quote> <gas> <by> <order>=<base>,…`           | what the rule makes of it, and whether the pick with `gas` counted or the one by `price` stands      |

A bid that a flip adds is sized at what whole quote wei pay for, as the proceeds of a pair's sold leg are.

`olobook-core`'s tests (`engine/quote/tests/app.rs`) build each book through the reducer and require the engine's own
take to be the rule's to the wei, and say what each difference from the app's is for. One is for the limit on flips:
when more wait than a take may carry, the app keeps the first ones by price and the rule those that give the most for
what the others leave of the request. A take that fills more is the better only when it gives more.

## The oracle

The oracle is a reference reducer, not published. It is handed the book's logs only, block by block, with strict
decoding, and after each block the state is encoded as STATE.md 8.1 says and the terms of tags 0 to 9 of STATE.md 9.1
summed.

The reducer keeps less than the book hash covers, or keeps it differently. These are the normalizations, also listed
in each `oracle.json`:

- **owner**: the state starts with the deployer as its owner (the reducer's initial state), as STATE.md 2 and
  EVENTS.md 4.16 do.
- **pending_owner**: an undefined or zero `pendingOwner` is None (STATE.md 8.1).
- **fee_recipient**: undefined before the first `FeeRecipientSet` is the zero address. It is never undefined at a
  block boundary after the deployment block.
- **fee pots**: a pot of 0 has no term (STATE.md 8.1, 9.1).
- **positions and slots**: each one's latest word as the reducer's listener reported it. The reducer drops an older
  version's maps once it has no live order; the word is kept, since such a version never changes again.
- **warm ranges**: each version's ranges as the reducer appended them, captured after each `PoolWarmed`. A range that
  wraps past 2^32 − 1 has its part from 0 first (STATE.md 2).

## Known limits

- The devnet's mock tokens of `script/devnet.sh` log no Transfer. The Transfers of `devnet-full` come from the
  `EventfulToken` markets of our scenario script.
- There is no separate stream replaying ACCEPTANCE.md 2's steps A1 to A17 one transaction per block. Their events
  are all in `devnet-full`, and the reorg of ACCEPTANCE.md 3 is its last block.
