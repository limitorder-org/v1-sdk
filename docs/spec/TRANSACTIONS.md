# Transaction building

What the backend builds for each request, what the chain enforces once the transaction is included, which approvals
it needs, and what a thin SDK checks before it signs. The backend builds with `olobook-sdk`'s engine (the same code a
thick SDK runs), so these rules are the engine's, and a thick SDK that builds for itself follows them too. Documents
of this repository are named bare (BACKEND_API.md); `IS X.md` names `v1-indexing-service/docs/X.md`.
Contract behaviour is that of v1-core `8ae05c4` and v1-periphery.

## 1. Requests and hard constraints

A build request carries the user's intent: the market, side, order type, amounts and limit price. It also carries:

- **`funding`**, where the input may come from:
  - `wallet` (the default): the wallet only;
  - `book_only`: the user's book account only. The transaction reverts if the account is short at inclusion;
  - `book_then_wallet`: the book account first, then the wallet for what it lacks.
- **Hard constraints**:
  - `limitTick` (or `price`): the worst price, every list entry's tick within it, and an order's own price;
  - `maxIn`: the most of the input token spent, from every source the funding allows: the wallet and the book account
    alike, so `book_only` too. It holds whether or not the build needs an approval (4);
  - `minOut`: the least of the output token received;
  - `deadline`: unix seconds after which the transaction must not run;
  - the rounding the user accepts, `maxExtraOut`, `maxUnspent` or `maxUnsold`, where BACKEND_API 3.5 requires one: the
    orders' `q` is not in the calldata, so the SDK cannot judge a list's rounding on its own.

  The user confirms these as absolute values after seeing a quote (BACKEND_API 3.5). The SDK keeps them and checks the
  calldata against them (5). A relative setting such as `slippageBps` only suggests them in a quote and never reaches a
  build.

**The bounds each request reads.** "Required": a build without it answers a preview, with no transactions. "Optional":
held when given. "—": the request does not read it, and a build that is given it is refused with `unenforceable`,
naming it, never built as if it were not given. That refusal comes first, before a required bound missing and before
anything of the request is read at the view (its order, what it would fill), and a rounding bound past what the call
does is refused by its own name (`maxExtraOut`, `maxUnspent` or `maxUnsold`).

| Request (BACKEND_API 3.1, 3.6) | `limitTick` | `maxIn` | `minOut` | `deadline` | Rounding |
| --- | --- | --- | --- | --- | --- |
| MARKET or LIMIT with IOC or FOK, `funding = wallet` (router `swap`) | required | required | required | optional | the one BACKEND_API 3.5 names for the request: required; the other two: — |
| MARKET or LIMIT with IOC or FOK, book funding (book `take`) | required | optional | optional | — | as the router's |
| LIMIT GTC, LIMIT_MAKER | required: the order's price | optional | — | — | — |
| amend | —: its `tick` is its price | required | — | — | — |
| cancel, claim | — | — | — | — | — |
| ladder | — | —: its orders escrow each token on its own (2) | — | — | — |
| deposit | — | optional | — | — | — |
| withdrawal | — | — | — | — | — |

`version` is no constraint on what the chain does: it names the version a take fills (BACKEND_API 3.4), so every take and a
LIMIT GTC that crosses at the view require it, and a request that takes nothing does not read it.

A hard constraint is met only by a bound **the chain enforces** at inclusion (2). The builder picks, among the entries
section 2 allows for the intent, one that enforces every constraint given, and holds each to what section 2 derives
from the calldata it builds: the most it can spend within `maxIn`, the least it receives at or above `minOut`, every
tick within `limitTick`. When no entry does, it refuses the build with `unenforceable`, naming the constraint, even when
the difference is one unit of the token. An estimate (fills, average price, simulation) never stands in for a
constraint.

A build response keeps two things apart:

- `enforced`: the bounds of section 2 that hold for this calldata, decoded from it;
- `estimated`: what the build read at `asOfBlock` and the chain may have left by then: the fills, the average price,
  a modify's net payment, whether a LIMIT_MAKER would cross, and the simulation.

## 2. Intents, entries and what the chain enforces

**Price.** A take's list names a tick for each entry, and the book skips an order that now rests at a worse tick than
its entry names. Every fill is thus at or better than its entry's tick. A bound **derived from the ticks** is enforced
too: for example, a buy of `x` base pays at most `x × P(worst entry tick)` plus the fee, rounded up. The builder
computes such bounds and compares them with the user's constraints.

**A take's amount and FOK.** A book take's amount is in one unit, and FOK bounds what is left of it in that unit:
`left ≤ maxLeft` (core `OloBookTakes`, `_finishTake`). Which side that bounds depends on the unit:

| Take | Amount's unit is | The amount bounds | FOK bounds |
| --- | --- | --- | --- |
| buy, base mode | the output (base) | base received `≤ amount` | base received `≥ amount − maxLeft`: a `minOut` |
| sell, quote mode | the output (quote, after fee) | quote received `≤ amount` | quote received `≥ amount − maxLeft`: a `minOut` |
| buy, quote mode | the input (quote and fee) | quote paid `≤ amount`: a `maxIn` | quote paid `≥ amount − maxLeft`: a least input spent, not a `minOut` |
| sell, base mode | the input (base) | base paid `≤ amount`: a `maxIn` | base paid `≥ amount − maxLeft`: a least input spent, not a `minOut` |

In the last two rows, a `minOut` can only be derived from the ticks and the least input spent.

**The table.** Each row is an intent, the entries allowed for it, and what each enforces. "Ticks" means the derived
bounds above.

| Intent | Entry | Settle flags | maxIn enforced | minOut enforced | Deadline | Not enforced |
| --- | --- | --- | --- | --- | --- | --- |
| MARKET or LIMIT with IOC or FOK, `funding = wallet` | router `swap`, one take (no permit entry in v1, 4) | the router's (WALLET \| CALLBACK) | `amountIn` (`HopOverspent`); native ETH in: `msg.value = amountIn` exactly, the unspent part sent back | `amountOut` (`InsufficientOutput`), on the amount the book sent | the deadline in `dest` (`Expired`) | the recipient's net receipt of an output token that takes a fee on transfer |
| the same, over several markets or through an intermediate token: thick SDKs only, the backend builds none in v1 (BACKEND_API 3.3) | router `swapRoute` | as `swap` | as `swap` | as `swap` | as `swap` | as `swap` |
| MARKET or LIMIT with IOC or FOK, `funding = book_only` | book `take` | none: the account alone | the amount in the input's unit, or ticks | FOK in the output's unit, or ticks; with IOC, 0 | none | the fills |
| the same, `book_then_wallet` | book `take` | AUTO | as `book_only` | as `book_only` | none | how much comes from the wallet |
| LIMIT GTC that crosses at `asOfBlock` (3, "Crossing") | book `takeThenRest` | none, AUTO or WALLET by `funding` | a sell: `amount` base. A buy: at most `ceil(A × P(limitTick)) + ceil(A × P(limitTick) × f) + 1`, `f` the fee rate: the fills F at the limit or better and a rest of at most A − F together | none: what does not fill rests | none | how much fills |
| LIMIT GTC that does not cross; LIMIT_MAKER (GTC only) | book `place` | as above | its escrow: an ask's stored amount of base, a bid's `quoteUp(stored, tick)` | none | none | that it rests uncrossed (3) |
| amend | book `modify` | as above | the **whole new escrow**: an ask's `stored` base, a bid's `quoteUp(stored, newTick)` | none | none | the net payment: the refund is of what is still open at inclusion, and fills before then can shrink it to 0 (core `OloBookOrders`, `_modifyOp`) |
| cancel, claim | book `cancel`, `claim` | none (into the book account) or WALLET (to the wallet) | nothing is paid | none | none | the amounts: they depend on fills before inclusion |
| ladder | book `manageBatchSubs` | as LIMIT | none as one amount: each token's new escrows, each whole as for amend, which the approvals name per token (4) | none | none | the net payment |
| several operations (not in v1): takes first, then orders | book `multicall`, its TAKE ops before its other ops | as LIMIT | each TAKE op as the `take` or `takeThenRest` it runs, plus the PLACE escrows, plus the MODIFY escrows each whole, plus the DEPOSITs | each TAKE op as the `take` or `takeThenRest` it runs | none | the net payment: what a CLAIM or CANCEL releases pays for an earlier TAKE |

**Through a Broker clone.** A clone is the maker, so its owner's intents go to the clone's own entries. They are not
the book's names, and some take a `Settlement` (IBroker):

| Intent | Clone entry |
| --- | --- |
| LIMIT (rest) | `place(k, params)` |
| amend | `amend(k, params)` |
| cancel | `cancel(k, params, Settlement)` |
| claim | `claim(k, params, Settlement)` |
| claim, then rest the proceeds (not in v1) | `claimToPlace(k, claimParams, placeParams)` |
| MARKET or LIMIT with IOC or FOK | `take(k, list, params)` |
| LIMIT GTC that crosses | `takeThenRest(k, list, params)` |
| ladder | `manageBatch(k, params, amountWords, Settlement)` |
| claim into the clone's account, then modify (a FlipStrategy's flip; not built) | `claimToAmendRest(k, claimParams, modifyParams)` |
| several operations (not in v1) | `runBulk(Settlement, ops)`, a `Stream` operation carrying the book's `multicall` data |
| deposit into the book, withdraw from it | `depositToBook(token, amount)`, `withdraw(token, amount)` |

- **Settle flags.** A clone's params carry AUTO at most; the clone adds CALLBACK, and rejects WALLET
  (`SettleFlagRejected`). So `funding = book_only` is no flag, and `book_then_wallet` is AUTO: the clone's account
  first, then the owner's wallet through the clone. `wallet` alone is not available.
- **Payouts.** A take's output stays in the clone's account. A claim's or cancel's release, a batch cancel's or claim's
  included, goes by `Settlement`: `Internal` into the clone's account, `OwnerWallet` to the owner. Every other
  operation settles `Internal`: `place`, `amend`, `take` and `takeThenRest` take no `Settlement`, and the clone settles
  a batch post, replace or modify `Internal` whatever `manageBatch` names (Broker `_exec`). So those are built with
  `Internal`, and a request through a clone that asks for the release to go to the wallet for one of them is refused
  (`-1100`, `release`): the chain would put it in the clone's account.
- **Bounds.** As the book entry each wraps. There is no deadline, except `relayBulk`'s signed `deadline`.

**Deposits and withdrawals.** A request that moves a token between the wallet and its book account is one entry:

| Intent | Entry, no `via` | Entry through a clone | What the chain enforces |
| --- | --- | --- | --- |
| deposit `amount` of `token` | book `deposit(token, amount)` | clone `depositToBook(token, amount)` | exactly `amount` leaves the wallet into the book account (the wallet's; through a clone, the clone's: the book asks the clone for it and the clone pulls it from its owner); a pull delivers exactly, and the call reverts when the wallet or its allowance is short |
| withdraw `amount` of `token` | book `withdraw(token, amount)` | clone `withdraw(token, amount)` | exactly `amount` leaves the book account to the wallet: the book's `withdraw` pays `msg.sender`, the clone's pays its owner through the book's `withdrawTo`; the call reverts when the account holds less. The clone's `withdraw(token, type(uint256).max)` is the exception: it moves the clone's whole balance, read when the call runs, and does not revert at 0, where it calls nothing and logs nothing |

A deposit pulls `amount` of `token` from the wallet, so it has that token's approval group (4), whose spender is the
book, or the clone through `via`. A withdrawal pulls nothing. Neither takes a settle flag, a deadline or a market. The
backend refuses first (`-1100` naming `token` or `amount`): a token the book has not registered (UnknownToken); an
amount of 0, which the request does not allow (for a deposit also the chain's ZeroSize); for a deposit, an amount above
2^255 − 1, or of 2^128 or more through a clone (AmountOverflow); and, for a withdrawal, an amount of 2^256 − 1.
Builders always name an amount below 2^256 − 1, so exactly `amount` leaves the account.

**Not built in v1:** `claimToPlace`, `claimToAmendRest`, `multicall`, `runBulk`, `ownerSeries`, `takeAndPay` and
`withdrawTo` (a recipient other than the wallet). No request of BACKEND_API 3.6 names them, and an SDK refuses them (5: a
form its checks do not know).

**Output tokens that take a fee on transfer.** The book refuses such a token as input: a pull must deliver exactly. As
output it delivers less than the amount the book sent, which is what `amountOut`, FOK and the ticks bound. The
backend's token list flags tokens known to take a fee. A hard `minOut` on a flagged output token is refused
(`unenforceable`), since only its nominal amount is enforced.

## 3. Builder rules

- **Ticks.** Every list entry names a tick within the confirmed `limitTick` (1). No entry names a worse one.
- **Crossing.** A LIMIT crosses at a block when an opposite order of another maker rests at its limit tick or better
  for the user: an ask at or below a bid's limit, a bid at or above an ask's limit. Another maker is anyone but the
  request's maker (the wallet, or the clone it goes `via`); the order may be of any version, with `open > 0`. Unlike
  IS STATE.md 5.2's classes, an equal tick crosses here: `takeThenRest` fills at it. A crossing `LIMIT GTC` is built
  as `takeThenRest` (2), a crossing `LIMIT_MAKER` is refused (`-2010`, BACKEND_API 1.5).
- **Own orders.** A take's list leaves out the orders of the request's maker (the wallet, or the clone it goes `via`),
  by the address each order's word holds, as Crossing counts them; the wallet's other clones are other makers.
- **Amounts.** The encoded amount, FOK and `maxLeft` follow BACKEND_API 3.2 (OLO_INDEXING 6, "Building a take"), since the
  book and the router never adjust an amount: an exact-out buy encodes the smallest executable amount at or above its
  target with `maxLeft` the difference; an exact-in sell encodes what its list fills in whole units, with `maxLeft` 0;
  an exact-out sell encodes a budget at or above its target with `maxLeft` at most the difference. Every rounding stays
  within the bound the user confirmed for it. `A` is never 0: router `swap` reads 0 as all of `amountIn` (BACKEND_API
  3.2), so a take whose list fills nothing at the view is not built.
- **One market in v1.** The backend builds router `swap` or a book or clone entry, never `swapRoute` (BACKEND_API 3.3),
  and a thin SDK refuses a `swapRoute`. A route's hops add checks of their own, on totals and on FLIPS rewrites, that v1
  leaves out.
- **Deadline.** The book's own entries have none. A book transaction that waits in the mempool runs whenever it is
  included, inside its bounds. A request with `deadline` is therefore built only as a router swap: a `MARKET` or a
  `LIMIT` with `IOC` or `FOK` and `funding = wallet`. Any other intent with a `deadline` is refused (`unenforceable`).
  A deadline at or before the time of the view's block is refused too (`-1100`, `deadline`): the router would revert
  the swap (`Expired`) wherever it is included.
- **LIMIT_MAKER.**
  - Enforced: a `place` never takes; the order only rests.
  - Not enforced: that it rests uncrossed. The API refuses a LIMIT_MAKER that would cross at `asOfBlock`. If the book
    moves before inclusion, the order rests crossed: it fills only at its own tick, as a maker. A bid can thus buy at
    its own price while lower asks rest, and IS STATE.md 5's crossing classes mark it.
- **Position.** A `place` lands at the build's `pos` or one of the next `probes` positions (at most 15), and reverts
  (`SlotBusy`) when all are busy by then.
- **Ladders.** A ladder's call is picked from the slot's state at the view, its request's four orders against the
  slot's sub-orders index by index; an index is changed when the order it names differs from the sub-order resting
  there (with open units) in tick, amount or side, or names one where none rests, and dropped when it names none where
  one rests. A sub-order filled whole rests nowhere, yet it holds its index until a claim pays its fills: the book
  counts it live, so a `post` beside it reverts (`SlotBusy`, core `OloBookBatches`). An order named at its index
  changes it, and the modify settles it, its fills paid; one not named is left as it is, its fills waiting for a
  claim, which no ladder makes:
  - the slot empty in the market's current version, no sub-order there resting or filled whole: a `post` of the
    orders; a slot whose sub-orders there are all filled whole is not empty, and an order named is a `modify`;
  - the request names no order: a `cancel` of every resting sub-order;
  - indices dropped and none changed: a `cancel` of exactly the dropped ones, the others left as they are;
  - indices changed and none dropped: a `modify` of exactly the changed ones. A modify rests each order it names on
    that order's side, a live sub-order turned to the other side settled on its old one first (core
    `OloBookBatches`), so a change of side is a modify too;
  - indices changed and others dropped: refused as two transactions (`-1100`, `type`): the drops are cancelled first,
    then the rest changed by a second request;
  - nothing changed or dropped: refused (`-2011`, nothing to do).

  The request's `mask`, when given, is the indices its call acts on: a post's orders, a cancel's sub-orders, a
  modify's changed indices. A modify requires it: without one the answer is a preview, with no transactions; a mask
  that is not the call's indices is refused (`-1100`, `mask`), never corrected. v1 builds no `replace`: it settles
  every live sub-order and rests them all again, each losing its place in its tick's queue, which no request
  confirms. A slot that rests in an older version, a sub-order there with open units, needs two transactions, a
  cancel there and the ladder in the current one, and is refused (`-1100`, `type`) whatever the request: the older
  version's sub-orders are cancelled first, each by its own cancel, then the ladder is built again. Sub-orders filled
  whole in an older version do not rest there and hold nothing of the current one: the book keys each version's slot
  by its own market word (core `OloSlots.batchSlot`), and their fills are paid by that version's batch claim.
- **Nothing to claim.** The book reverts a claim that pays nothing (`NothingToClaim`): a pool order's claim when it has
  no unclaimed fill, a batch claim when no sub-order of its slot has one, since the book claims a slot's every filled
  sub-order at once (core `OloBookBatches`). A claim with nothing to claim at the view is refused (`-2011`, BACKEND_API
  1.5).
- **A batch claim names its slot.** Since the book claims a slot's every filled sub-order, a batch claim's request
  names the slot and its version, never one sub-order (BACKEND_API 3.6, `kind` `"slot"`). One that names a sub-order by its
  index is refused (`-1100`, `index`), save from an SDK before 0.6.0, whose checks know no other form: for it, a claim
  by index is built as its slot's (BACKEND_API 1.1).
- **Simulation.** An `eth_call` at `asOfBlock`, with the user as `from`. A success says that this calldata would have
  run at that block, nothing more.

## 4. Approvals

| Pays through | Spender | Allowance needed |
| --- | --- | --- |
| a book entry with WALLET or AUTO | the book | the entry's maxIn (2). AUTO takes the account first, but the account may hold less by inclusion |
| a book entry without a settle flag | none: the account alone pays, and the entry reverts when it is short | none |
| the router | the router | `amountIn` |
| a Broker clone's entry with AUTO | the clone, which pulls from the owner for the book | the entry's maxIn |
| a deposit | the book, or the clone through `via` | `amount` |

- **Per token.** The need is per token: for each token `main` pulls from the wallet, the allowance its spender holds
  is compared with that token's need. A two-sided ladder may pull both of a market's tokens; each then has a need of
  its own.
- **Below the need.** When a token's allowance is below its need, the build returns `approve(spender, need)` before
  `main`, sent to the token's own address. It approves exactly the need, never an unlimited amount unless the request
  asks (`approval=unlimited`). The base token's approval comes before the quote token's (BACKEND_API 3.6).
- **Reset first.** A token on the backend's `approve_reset` list gets `approve(spender, 0)` right before its approval.
  These are tokens that refuse to change a non-zero allowance, as USDT on Ethereum does. A thick SDK, which builds its
  approvals itself, holds the same list in its own configuration (per chain), or detects such a token: when the
  allowance is above 0 and below the need, it simulates the `approve` from the user, and a revert or a returned
  `false` gets the reset. The SDK sends a token's group by the allowance its spender holds at the node's latest block,
  which the build's view may trail (BACKEND_API 1.4): at or above the approve's amount neither; at 0 the approve alone, the
  reset left out; between, the reset alone, the last approval sent, the approve left to the build made once the reset
  lands, since an approve estimated before the reset is in a block would revert.
- **No permits in v1.** The backend builds no `swapWithPermit` or `swapRouteWithPermit`: an allowance below the need
  gets an `approve` as above, never an EIP-2612 permit, and an SDK refuses both entries (5).
- **No simulation yet.** While an approval is outstanding, the main transaction is not simulated (`simulation: null`,
  reason `needs_approval`). The client builds again once the approval is included.

## 5. Checks before signing

A thin SDK (BackendSource) checks every transaction the backend returns against the user's own intent, held locally,
before it signs. A failed check refuses to sign. The check uses the SDK's own configuration (chain id, contract
addresses, the token list) and the bounds the user confirmed (1, BACKEND_API 3.5), never values from the response. The
contracts `/v1/info` lists (BACKEND_API 1.1) are for writing that configuration once; a check never reads them. Without a
bound its request requires (1), it does not sign. A form its checks do not know is refused too; the backend sends each
SDK only the forms its version checks (BACKEND_API 1.1).

**Facts read on the chain.** What the configuration does not hold, the SDK reads on its own RPC provider:

- `configOf(marketId)`: the market's K and its current version's tag;
- `tokenAddr(id)`: an approval's target;
- a clone's code and its `owner()`;
- for an amend, the order's side: `orderOf(C, pos)`'s, or the side bit of `batchOf(C, maker, slot)` for a sub-order;
- for a ladder that cancels, the slot's resting sub-orders, those with open units (`batchOf(C, maker, slot)`).

The SDK's own configuration also lists the output tokens its caller knows to take a fee on transfer (2, "Output tokens
that take a fee on transfer"), empty unless the caller gives one: check 6 refuses a hard `minOut` on one, as the
builder does, so the protection is as good as the list the caller keeps.

A thin SDK therefore needs an RPC provider; without one it does not sign. An older confirmed version's tag, which no
view returns, is proved by the book's storage: the SDK reads, at `K | tag`, the position or the slot the main
transaction names (`orderWord(C, pos)`, `batchOf(C, maker, slot)`). A non-zero word proves the tag, since the book keys
a version's storage by its whole C; a zero word does not, and the SDK does not sign.

**The whole response first.** Before it checks or signs any transaction, the SDK accepts the `transactions` array as a
whole, or none of it:

- its shape is BACKEND_API 3.6's: one `main`, last, and before it one group `[approve_reset?, approve]` per token. The SDK
  computes from the calldata the tokens `main` pulls from the wallet and each one's need, and refuses the whole
  response on a second `main`, a group for a token `main` does not pull, two groups for one token, groups out of
  order (the quote token's before the base token's), a group whose spender is not the one `main` pays through or whose
  amount is above that token's need (all ones only when the user asked for unlimited), or an `approve_reset` that is not right before its `approve` or whose amount
  is not 0;
- every transaction then passes the checks below, the approvals against the `main` they serve.

**One confirmation, one main transaction.** The user's confirmed bounds authorize one `main`. Builds under them may
run concurrently, so the SDK decides which one signs **before** any wallet sees a `main`, never after. A confirmation
has an id and one of three states, held by the one SDK instance where the user confirmed it:

| State | Meaning |
| --- | --- |
| `unspent` | no `main` under it has gone to the wallet |
| `reserved` | one `main` under it is with the wallet now |
| `spent` | a `main` under it may have been signed |

1. **Reserve.** After a response passes every check, and before its `main` is handed to the wallet, the SDK moves the
   confirmation from `unspent` to `reserved` in one atomic compare-and-set. A `main` that finds it `reserved` or
   `spent` is refused, and the user is asked to confirm again. Approvals before the `main` do not need it: they spend
   nothing by themselves.
2. **Spend.** When the wallet returns a signature or a transaction hash, the confirmation becomes `spent`.
3. **Release.** Only a definite refusal returns it to `unspent`: the user rejected the request (EIP-1193 error 4001),
   or the wallet refused it before signing. Any other outcome makes it `spent`: a timeout, a lost connection, an error
   the SDK cannot place. The wallet may have signed and broadcast it.

So at most one `main` per confirmation ever reaches a signature, however many builds run at once. A build whose
`main` was never handed to the wallet (a preview, a refused response, one that waited for an approval to land) leaves
the confirmation as it was. Without this, two main transactions that each kept within `maxIn` could together spend
twice what the user allowed. The checks:

1. **Chain and sender.** `chainId` is the configured chain's; `from` is the user's address.
2. **Target.** `to` is one of:
   - the configured book;
   - the configured router;
   - the user's Broker clone. Its code must be the configured BrokerFactory's clone of the factory's
     `implementation()`, and its `owner()` must be `from`.
   - for an approval, the address of the token that the intent pays, taken from the market's token ids;
3. **Value.** 0, except a router swap of native ETH in, whose `value` is its `amountIn`.
4. **Entry.** The selector is an entry section 2 allows for the intent, with that entry's exact ABI (the clone's own
   names and `Settlement` included). A deposit's entry is the book's `deposit` (no `via`) or the clone's
   `depositToBook` (`via`), a withdrawal's the book's `withdraw` or the clone's `withdraw`; `withdrawTo`, a
   `multicall`'s DEPOSIT or WITHDRAW op and every other entry are refused for them.
5. **Parameters.** Every parameter is decoded:
   - the market word names the request's market, with the tag of the `version` the user confirmed (BACKEND_API 3.4, 3.5);
   - side, amounts, ticks within the limit, the mode bits, FOK and `maxLeft`;
   - settle flags matching `funding`;
   - a `Settlement`: a cancel's or a claim's (a batch's included) where the user asked the release to go, and
     `Internal` for every other operation (2, "Through a Broker clone");
   - a batch claim's: the intent's slot and version, a claim of the slot's every filled sub-order (3, "A batch claim
     names its slot"); an intent that names a sub-order's index for a claim is refused;
   - a deposit's or a withdrawal's `token` the intent's, and its `amount` exactly the intent's;
   - a ladder's (3, "Ladders"): its intent is the slot's whole new content, up to four sub-orders by index, each a
     side, a tick and an amount, or none, and its `mask` when it names one. A `post` names exactly those orders, its
     orders the intent's mask when it names one. A `modify` is signed only when the intent names its `mask`, the
     calldata's mask equals it, and every index in it matches the intent: an index outside the mask stays as it is on
     chain, which the SDK does not see. A `cancel` is signed only when its mask is the slot's resting sub-orders less
     the indices the intent keeps, every index it keeps resting, and the intent's mask when it names one: an intent that
     names no order cancels them all. A kept sub-order's tick and amount the SDK does not see; the cancel leaves them
     as they are on chain, as a modify leaves an index outside its mask. A `replace` is not signed.

   The same check would run on every operation nested in a call, a `multicall`'s ops or a clone's `runBulk`
   operations; v1 signs neither (4, and 2's "Not built in v1"), so no call it signs nests one.
6. **Bounds.** Recomputed from the calldata and the facts above, as the builder derives them (1, 2), every check of
   BACKEND_API 3.5's table holds against the confirmed bounds:
   - every list entry's tick within `limitTick`, and a rest at `limitTick`;
   - the most the main can spend, from the wallet and the book account alike, `≤ maxIn`: a router call's `amountIn`;
     a book take's amount in the input's unit or the ticks' bound; a `takeThenRest`'s or an order's bound of 2; a
     modify's whole new escrow; a deposit's `amount`;
   - the least it receives `≥ minOut`: a router call's `amountOut`, a book take's FOK in the output's unit or the
     ticks' bound; and on a router call `amountOut ≥` the target of an exact-out request;
   - the encoded amount `A > 0`, and `A` and FOK's `maxLeft` within the confirmed rounding: `maxExtraOut`,
     `maxUnspent` or `maxUnsold`, as the request's row says;
   - the deadline in the future and at most the user's;
   - on a router call, a `minOut` above 0 on an output token the SDK's own list flags as taking a fee on transfer is
     refused, since only its nominal amount is enforced (2).

   A bound the request requires (1) that the user did not confirm, a bound the user confirmed that the request does
   not read (1, "—"), or a check the SDK cannot make from the calldata, means it does not sign.
7. **Recipient.** A router call's recipient is the user (or 0, which is the sender), and its unwrap bit is as the user
   asked. A withdrawal names no recipient: its entry pays the wallet itself, the book's `withdraw` `msg.sender`,
   which check 1 holds to `from`, and the clone's its `owner()`, which check 2 holds to `from`.
8. **Approvals.**
   - **An `approve`.** Its target is the token, its spender the expected contract, and its amount at most the need
     (unlimited only when the user asked).
   - **A deposit's** one group is for its `token`, the spender the book or the clone, the amount at most the intent's
     `amount` (all ones only when the user asked for unlimited); a withdrawal has none.
   - **A permit entry** (`swapWithPermit`, `swapRouteWithPermit`) is refused: v1 builds and signs none (4).
9. **Simulation, last**, on the SDK's own RPC provider when it has one, so that the amounts it shows come from a
   source the backend does not control. It shows only that the calldata ran at the block it read, never that a bound
   holds.

Only then does the SDK sign. A compromised backend can then at worst serve a worse but valid price inside the user's
bounds. It cannot make the user sign a transaction outside the bounds the user set.
