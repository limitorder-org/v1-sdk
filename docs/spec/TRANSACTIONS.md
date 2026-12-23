# Transaction building

What the backend builds for each request, what the chain enforces once the transaction is included, which approvals
it needs, and what a thin SDK checks before it signs. The backend builds with `olobook-sdk`'s engine (the same code a
thick SDK runs), so these rules are the engine's, and a thick SDK that builds for itself follows them too. Documents
of this repository are named bare (BACKEND_API.md); `IS X.md` names `v1-indexing-service/docs/X.md`.
Contract behaviour is that of v1-core `8ae05c4`, the book's contracts, which "core" before a contract or a function
names, and of v1-periphery, whose `docs/` hold the book's specification, OLO_INDEXING (OI), the router's,
OLO_ROUTER, and the Broker clones', BROKER_HOSTING.

## 1. Requests and hard constraints

A build request carries the user's intent: the market, side, order type, amounts and limit price. It also carries:

- **`funding`**, where the input may come from:
  - `wallet` (the default): the wallet only;
  - `book_only`: the user's book account only. The transaction reverts if the account is short at inclusion;
  - `book_then_wallet`: the book account first, then the wallet for what it lacks.

  A cancel and a claim pay nothing in and take none (BACKEND_API 3.6).
- **Hard constraints**:
  - `limitTick` (or `price`): the worst price, every list entry's tick within it, and an order's own price;
  - `maxIn`: the most of the input token spent, from every source the funding allows: the wallet and the book account
    alike, so `book_only` too. It holds whether or not the build needs an approval (4). What an `amendPair` spends to
    put the other side's tick back is not in it (2, "Through a Broker clone");
  - `minOut`: the least of the output token received;
  - `deadline`: unix seconds after which the transaction must not run;
  - the rounding the user accepts, `maxExtraOut`, `maxUnspent` or `maxUnsold`, where BACKEND_API 3.5 requires one: the
    orders' `q` is not in the calldata, so the SDK cannot judge a list's rounding on its own.

  The user confirms these as absolute values after seeing a quote (BACKEND_API 3.5). The SDK keeps them and checks the
  calldata against them (5).
- **`recipient`**, who receives the output of a router take: the user unless it names another address. It is the user's
  own word, as the bounds are, and the SDK holds the calldata to it (5).
- **`maxFlips`**, the most flips a router take may carry (3, "Flips"). It too is the user's own word, held in the same
  way.

**Slippage.** A relative setting is no constraint: what it allows depends on a price the user has not seen. In a quote
`slippageBps` only suggests the bounds above, and no build that a user confirms bounds for takes one. The swap build
(BACKEND_API 3.7) does, for callers that confirm nothing beforehand: it turns `slippageBps` into an absolute `limitTick` and
`minOut` once, at its view (3, "Swaps"), and answers them as `enforced` with the calldata that holds them. The caller
judges those numbers, not the percentage, against a price of its own, and sends the calldata or drops it. Nothing
relative reaches the chain. Its `slippageBps` is at most 10,000, a quote's too. At 10,000 an exact input's least output
is 0, a sale's `limitTick` is the lowest maker tick and a buy's is about twice its average price, so nothing holds what
the caller receives: a sale may fill at any price an order it names has, and a take that finds fewer orders on the chain
fills in part, the rest staying with the payer. It is for a caller that checks the result itself, as a contract can in
the same call. A `minOut` of 0 is a bound that was given, not one that is missing.

**The bounds each request reads.** "Required": a build without it is refused (`-1100`), `details.missing` naming every
one the request lacks (BACKEND_API 3.6). "Optional": held when given. "—": the request does not read it, and a build that
is given it is refused with `unenforceable`, naming it, never built as if it were not given. That refusal comes first,
before a required bound missing and before anything of the request is read at the view (its order, what it would
fill), and a rounding bound past what the call does is refused by its own name (`maxExtraOut`, `maxUnspent` or
`maxUnsold`).

| Request (BACKEND_API 3.1, 3.6) | `limitTick` | `maxIn` | `minOut` | `deadline` | Rounding |
| --- | --- | --- | --- | --- | --- |
| MARKET or LIMIT with IOC or FOK, `funding = wallet` (the router rows) | required | required | required | optional | the one BACKEND_API 3.5 names for the request: required; the other two: — |
| MARKET or LIMIT with IOC or FOK, book funding (book `take`) | required | optional | optional | — | as the router's |
| LIMIT GTC, LIMIT_MAKER | required: the order's price | optional | — | — | — |
| amend | —: its `tick` is its price | required | — | — | — |
| cancel, claim | — | — | — | — | — |
| ladder | — | —: its orders escrow each token on its own (2) | — | — | — |
| deposit | — | optional | — | — | — |
| withdrawal | — | — | — | — | — |
| swap (BACKEND_API 3.7) | —: from `slippageBps` | —: `amountIn` | —: from `slippageBps` | optional | — |

`version` is no constraint on what the chain does: it names the version a take fills (BACKEND_API 3.4), so every take and a
LIMIT GTC that crosses at the view require it. A LIMIT GTC that does not cross takes nothing and leaves it unread, since
only the view tells which of the two it is. Any other request never takes, and is refused with one (`-1100`, `version`),
a LIMIT_MAKER too. The version an order rests in is part of the order's name, `order.version` (BACKEND_API 1.2), and never
this field. A swap's body names none of the constraints it does not read: such a field is unknown there. `recipient` and
`maxFlips` are read by the router rows and a swap, `nativeIn` and `nativeOut` by the router rows alone, since a swap
names native ETH by its address (BACKEND_API 3.7); each is refused on any other request (`-1100`, naming the one given).

A hard constraint is met only by a bound **the chain enforces** at inclusion (2). The builder picks, among the entries
section 2 allows for the intent, one that enforces every constraint given, and holds each to what section 2 derives
from the calldata it builds: the most it can spend within `maxIn`, the least it receives at or above `minOut`, every
tick within `limitTick`. When no entry does, it refuses the build with `unenforceable`, naming the constraint, even when
the difference is one unit of the token. An estimate (fills, average price, simulation) never stands in for a
constraint.

A build response keeps two things apart:

- what the chain enforces: `enforced`, the bounds of section 2 that hold for this calldata, decoded from it;
- what the build read at its `view`, which the chain may have left by inclusion: `estimated`, the take on that view
  (its fills, flips, amounts, average price, fee and gas: BACKEND_API 3.3); `crosses`, whether a `LIMIT GTC` or a
  `LIMIT_MAKER` crosses there; `expectedOrder`, where a place would rest; and `simulation` (3).

No field says what a modify pays net of its refund, which fills before inclusion change (2).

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
| MARKET or LIMIT with IOC or FOK, `funding = wallet`; a swap (BACKEND_API 3.7) | router `swap`, one take (no permit entry in v1, 4) | the router's (WALLET \| CALLBACK) | `amountIn` (`HopOverspent`); native ETH in: `msg.value = amountIn` exactly, the unspent part sent back | `amountOut` (`InsufficientOutput`), on the amount the book sent | the deadline in `dest` (`Expired`) | the recipient's net receipt of an output token that takes a fee on transfer |
| the same, its take filling flipped legs (3, "Flips") | router `swapRoute` of one hop | as `swap` | as `swap` | as `swap` | as `swap` | as `swap`; that a flip runs: one that fails is skipped |
| the same, over several markets or through an intermediate token: a thick SDK's preview, built and signed by none in v1 (BACKEND_API 3.3) | router `swapRoute` of more hops | as `swap` | as `swap` | as `swap` | as `swap` | as `swap` |
| MARKET or LIMIT with IOC or FOK, `funding = book_only` | book `take` | none: the account alone | the amount in the input's unit, or ticks | FOK in the output's unit, or ticks; with IOC, 0 | none | the fills |
| the same, `book_then_wallet` | book `take` | AUTO | as `book_only` | as `book_only` | none | how much comes from the wallet |
| LIMIT GTC that crosses at the view (3, "Crossing") | book `takeThenRest` | none, AUTO or WALLET by `funding` | a sell: `amount` base. A buy: at most `ceil(A × P(limitTick)) + ceil(A × P(limitTick) × f) + 1`, `f` the fee rate: the fills F at the limit or better and a rest of at most A − F together | none: what does not fill rests | none | how much fills |
| LIMIT GTC that does not cross; LIMIT_MAKER (GTC only) | book `place` | as above | its escrow: an ask's stored amount of base, a bid's `quoteUp(stored, tick)` | none | none | that it rests uncrossed (3) |
| amend | book `modify` | as above | the **whole new escrow**: an ask's `stored` base, a bid's `quoteUp(stored, newTick)` | none | none | the net payment: the refund is of what is still open at inclusion, and fills before then can shrink it to 0 (core `OloBookOrders`, `_modifyOp`) |
| cancel, claim | book `cancel`, `claim` | none (into the book account) or WALLET (to the wallet) | nothing is paid | none | none | the amounts: they depend on fills before inclusion |
| ladder | book `manageBatchSubs` | as LIMIT | none as one amount: each token's new escrows, each whole as for amend, which the approvals name per token (4) | none | none | the net payment |
| several operations (not in v1): takes first, then orders | book `multicall`, its TAKE ops before its other ops | as LIMIT | each TAKE op as the `take` or `takeThenRest` it runs, plus the PLACE escrows, plus the MODIFY escrows each whole, plus the DEPOSITs | each TAKE op as the `take` or `takeThenRest` it runs | none | the net payment: what a CLAIM or CANCEL releases pays for an earlier TAKE |

**What a router take pays, and to whom.** The book sends the output straight to the recipient, or for native ETH out to
the router, which unwraps it and sends it on: a recipient that refuses ETH reverts the call (`EthTransferFailed`). All
else is the sender's, whoever the recipient is. ERC-20 input the take does not spend never leaves the sender's wallet;
native ETH it does not spend is sent back to the sender, which must accept it. A route of one hop leaves nothing in the
router: its whole output goes to the recipient.

**Through a Broker clone.** A clone is the maker, so its owner's intents go to the clone's own entries, all but an amend
of a Flip to Make leg, which goes to the clone's FlipStrategy. They are not the book's names, and some take a
`Settlement` (IBroker):

| Intent | Clone entry |
| --- | --- |
| LIMIT (rest) | `place(k, params)` |
| amend, an order that is no leg of a live Flip to Make pair | `amend(k, params)` |
| amend, a leg of a live Flip to Make pair (3, "Amending a leg") | the FlipStrategy's `amendPair(c, pairId, bidTick, bidAmount, askTick, askAmount, flags)`: the order's side with its new tick and amount, the other side with the pair's own tick and amount 0, which keeps what rests there |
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
  first, then the owner's wallet through the clone. `wallet` alone is not available. `amendPair`'s `flags` take the
  same.
- **Payouts.** A take's output stays in the clone's account. A claim's or cancel's release, a batch cancel's or claim's
  included, goes by `Settlement`, which the request's `release` picks (BACKEND_API 3.6): `book` is `Internal`, into the
  clone's account, and `wallet` is `OwnerWallet`, to the owner. Every other operation settles `Internal`: `place`,
  `amend`, `amendPair`, `take` and `takeThenRest` take no `Settlement`, and the clone settles a batch post, replace or
  modify `Internal` whatever `manageBatch` names (Broker `_exec`). So those are built with `Internal`, and a request
  through a clone that asks for the release to go to the wallet for one of them is refused (`-1100`, `release`): the
  chain would put it in the clone's account.
- **Bounds.** As the book entry each wraps. An `amendPair` spends at most the amended side's whole new escrow, as an
  `amend` of that order does: its flip pays from the pair's own fills, and the other side, its tick and amount kept,
  pays nothing. When another transaction has changed that side's tick by inclusion, the call puts it back, which can
  spend its token too: from the clone's account, and with AUTO then from the wallet, up to the wallet's allowance to the
  clone (3, "Amending a leg"). There is no deadline, except `relayBulk`'s signed `deadline`.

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
  by the address each order's word holds, as Crossing counts them; the wallet's other clones are other makers. A swap's
  maker is its `from`.
- **Amounts.** The encoded amount, FOK and `maxLeft` follow BACKEND_API 3.2 (OLO_INDEXING 6, "Building a take"), since the
  book and the router never adjust an amount: an exact-out buy encodes the smallest executable amount at or above its
  target with `maxLeft` the difference; an exact-in sell encodes what its list fills in whole units, with `maxLeft` 0;
  an exact-out sell encodes a budget at or above its target with `maxLeft` at most the difference. Every rounding stays
  within the bound the user confirmed for it. `A` is never 0: the router reads 0 as all of `amountIn` (BACKEND_API 3.2). Only
  a swap sends it, on purpose ("Swaps"). A take whose list fills nothing at the view is not built.
- **One take in v1.** The backend builds one take of one version of one market: router `swap`, router `swapRoute` of one
  hop when the take carries flips, or a book or clone entry (BACKEND_API 3.3). It builds no `swapRoute` of more hops, and a
  thin SDK refuses one.
- **Picking orders.** A take pays gas for every order it fills, large or small, so a small order at the best price can
  cost more than a larger one behind it. The builder picks one order at a time, each time the one with the best price
  per unit once the gas it adds is counted, at the amount the take still needs from it, until the request is filled.
  What is then left is **dust** when it is less than one unit of an order whose price is at most twice as bad as the
  take's average (its quote / base before the fee: a buy's at most 2 × it, a sale's at least half of it), be it one that
  the take fills, used up or not, or one still open within its limit. Anything more is missing depth: an order past that
  says nothing about dust, even one that the take fills, nor does a flip that the take does not carry. Dust is taken up
  only by an order at most 100 bps worse than the average, and in this pick by one worth more than its gas; but a swap's
  call walks its whole list for `amountIn`, where a backup within `limitTick` may take it up too ("Swaps"). Elsewhere no
  order further away fills on the view: a backup that the amount sent would reach is not listed, and the raise of an
  exact quote budget that OI 6 makes is not taken when it would reach one. Before the first fill the best price on offer
  stands for the average, and an order need not be worth its gas. The orders picked are named best price first. The take
  that price alone picks, whatever gas costs, is made beside it, and the better of the two stands. It goes down the
  prices, past any order that can give no unit. Once it has filled something and what is left is dust, it ends there if
  it filled an order in part, and else before the first order that takes none of that dust up; what it leaves goes to
  the absorbers that OI 6 names, each as near as any order that takes up dust.
  - **Better**, here, between versions and between a swap's markets, is the take that fills more of the request, dust
    aside, unless it gives no more than the other: then, and of two that fill as much, the one that gives more for what
    it pays, gas counted, then the one with fewer flips, the lower market id, the higher version. What a take gives is
    its own output, before gas. Among more than two, one that a less full take is better than is left out, and the best
    of the fullest others stands, in whatever order they come.
  - **What an order adds:** 6,200 gas for a pool order; 7,800 for a batch slot, once, and 1,000 for each of its orders;
    for an order that a flip brings, 70,000 more, or 142,000 when its pair is of an older version. They are OLO_ROUTER's
    figures ("Gas") rounded, the same on every chain: what differs there is the tokens' transfers, which every take of a
    pair pays alike.
  - **What gas costs** is an amount of the market's quote token, added to what a buy pays and taken off what a sale
    receives: the gas × the chain's gas price × the native token's USD price ÷ the quote token's, both the view's (IS
    ALGORITHMS.md 4; the native token's is the router's WETH's). A WETH quote needs no USD price.
  - **Without a gas price**, none read lately or no USD price, orders are picked by price alone, and a take with flips
    stands only if it fills more than the one without, dust aside, and gives more, or gives 5 basis points more for what
    it pays.
  - **When gas moves** between a quote and its build, they can pick other orders. A build whose picked take misses a
    confirmed bound, in what the chain holds of it (2) or in what it does on the view, makes the take by price alone
    instead. So saving gas never fails a bound, and one is refused only when the best prices do not meet it.
  - **Which takes.** Every `IOC` and `FOK` take, the book account's too, since an order adds the same gas there. A
    `LIMIT GTC` that crosses is picked by price alone, and takes every order within its limit that can give a unit,
    whatever its distance from the average: an order passed over would lie crossed behind its rest.
  - **The work.** A pick weighs the 512 best-priced orders left, and any past them follow by price: at most 131,328
    weighings, and for the take by price alone one walk. When a flip that it picked finds no place, it is made again at
    most 9 times, and each of these takes once more when a leg that its flip changed leaves it short ("Flips").
- **Flips.** A take from the wallet may fill the JIT orders of its market (IS ALGORITHMS.md 7.3): the legs of Flip to
  Make pairs that a flip would grow, on the side the take consumes. The router runs flips in a hop of the market's
  current version alone (OLO_ROUTER, "Flips"), so a take of an older version has none. To the pick above, what a flip
  adds to its leg is an order of its own, at the leg's price, with the flip's gas; what already rests there is another.
  A pair of an older version brings its whole leg, what rested in the older one included, since nothing of it is in the
  version the take fills. A flip that adds less than one unit to its leg is not on offer. A take carries at most 64
  flips, or the request's `maxFlips` when that is less: once that many are picked, no further one can be. The take by
  price alone goes down the prices to the first where the resting orders and the flips it carries hold the request
  together, and is made of those. What a flip gives the taker is all that it adds to its leg, base to a buy and its
  quote to a sale. A flip past the limit takes the place of the carried one that gives the least, the worse priced of
  two that give alike, only when it gives more than that for what the resting orders and the other carried flips so far
  leave of the request; else it is left out. A leg is never named as a spare, since its flip would run whether or not
  the take reaches it.

  The flips picked are replayed together on the view before the list is written, by strategy address, then pair id,
  which is also their order in the call: one can change where a later one's leg lands. The positions, the fills and
  the `entry` offsets are those of that replay. When it leaves a leg with a little more or less than was picked of it,
  and the take short, the take is picked once more from the book as its flips leave it.

  When a flip finds no place in the replay, its position and every probe past it busy, the take is picked again among
  the flips that have one, and the best of the takes made stands. The places are given out in three orders: first to the
  flips that were picked, then to the others, the one that gives the taker the most before the rest in each; to the one
  that gives the most, picked or not; and to the best priced. A flip has its place when it and those before it all land
  in the call's order; past the first 64 the rest have theirs together, or none when that would take one from the 64. A
  place that a flip frees, its pair's own leg leaving it, is given out three ways: to the flips given theirs after it,
  which find it only when the take carries both; to those turned away before it too; and to none.

  The call is then `swapRoute` of one hop, `FROM_PAYER | TO_RECIPIENT | FLIPS` with a `keep` of 0: the take and list
  `swap` would carry, each leg an ordinary pool entry at its tick, then the flips, the `entry` of each the offset of its
  leg's entry in the list. With no flip it is `swap`.

  The dearest call, 64 flips of older versions' pairs and 1,000 orders, the most a take fills, uses about 15.6 million
  gas, below what one transaction may use: 16,777,216 on Ethereum and Base (EIP-7825) and on BSC (BEP-652), 32,000,000
  on Robinhood Chain (its `ArbGasInfo.getMaxTxGasLimit()`, 2026-12-21).

  A flip that fails by inclusion is skipped. Its entry still names the leg, which fills with what it holds then, and the
  take goes on down its list to the backups. So an exact input may fill less, above its `amountOut` or not at all, and
  an exact output that the list no longer meets reverts (`FokNotFilled`). No bound is loosened for a flip.
- **Swaps.** The swap build (BACKEND_API 3.7) makes one input-sized take of the router's **auto** amount: a sell in base
  mode, or a buy in quote mode, of amount 0, without FOK, `amountIn` the request's. The router writes into the take
  whatever `amountIn` holds when the call runs, which is why a caller can change it, and `amountOut` alone decides
  whether the result stands.
  - **The market.** The best take ("Better") of every version with orders on the side taken, of each market of the two
    tokens that is not proprietary, or of the one the request names, one that runs out of orders before `amountIn` is
    spent among them. The takes of the markets whose gas is priced are compared net of it, the others before it, and the
    best of each before it. When the best take of all runs out of orders, but for dust, the swap is refused (`-2020`),
    even where another market would spend all of `amountIn`: that one gives no more for more, once gas is counted. The
    refusal's `maxAmountIn` is what that take spends, or, when a swap of as much would be refused in its turn, what the
    best take of that spends, and so on, 4 amounts at most: null when a swap of each would be refused, and `"0"` when no
    market has an order.
  - **At most 16 takes.** The takes weighed are 16 at most, one a version of a market. A version counts when an order
    rests in it on the side taken or, for the market's current one, when a flip would bring an order there; those of the
    request's own maker do not count ("Own orders"). When more than 16 count, over all the markets the swap may take,
    each is first ranked by a simple take of `amountIn`: its best-priced orders one after the other, at most 1,000 as in
    any take, none passed over for its gas, no flip carried and no backup named. The simple takes are compared by the
    same rule ("Better", net of gas where the market's gas is priced, the same ties). That rule finds the best of some
    takes and puts them in no order by itself, so the 16 are the best of the simple takes, then the best of the others,
    and so on; where the gas of some of the markets is priced and that of others is not, the best left of each kind are
    compared before gas. The versions whose simple take fills nothing come last, by the lower market id, then the higher
    version. The 16 are weighed as above. Each amount tried for `maxAmountIn` is ranked anew, so that a swap of it
    weighs the same takes.
  - **Bounds.** `limitTick` as a quote suggests it for `slippageBps` (BACKEND_API 3.4), so never tighter than the worst fill;
    `minOut` the output × (10,000 − `slippageBps`) / 10,000, rounded up, as a quote suggests it too.
  - **The list.** The orders of the take chosen, best price first, then backups by price until they cover the base it
    fills once more, at most 16: none past `limitTick`. The estimate is the walk of that whole list, and `maxAmountIn`
    the input that fills every order in it.
- **Recipient.** The router's recipient is the request's, written as 0, the sender, when that is the sender itself. An
  address the router refuses (`BadRecipient`: the router, the book, its WETH) is refused by the build, and so is the
  zero address, which the router would read as the sender and a client more likely left unset (`-1100`, `recipient`).
  Any other address is taken as given: whether it can receive the token is the user's to know.
- **Deadline.** The book's own entries have none. A book transaction that waits in the mempool runs whenever it is
  included, inside its bounds. A request with `deadline` is therefore built only through the router: a `MARKET` or a
  `LIMIT` with `IOC` or `FOK` and `funding = wallet`, or a swap. Any other intent with a `deadline` is refused
  (`unenforceable`). A deadline at or before the time of the view's block is refused too (`-1100`, `deadline`): the
  router would revert the swap (`Expired`) wherever it is included.
- **LIMIT_MAKER.**
  - Enforced: a `place` never takes; the order only rests.
  - Not enforced: that it rests uncrossed. The API refuses a LIMIT_MAKER that would cross at the view. If the book
    moves before inclusion, the order rests crossed: it fills only at its own tick, as a maker. A bid can thus buy at
    its own price while lower asks rest, and IS STATE.md 5's crossing classes mark it.
- **Position.** A `place` lands at the build's `pos` or one of the next `probes` positions (at most 15), and reverts
  (`SlotBusy`) when all are busy by then. The rest of a `takeThenRest` lands the same way (at most 7), and its revert
  undoes the fills too.
  - **A clone's Flip to Make pairs.** When the maker is a Broker clone with a FlipStrategy, the build picks no position,
    and no probe, that a live pair of that strategy names in the market at the view: its `bidPos` and its `askPos`, an
    empty leg's too, and those of a pair of an older version, which a flip moves into the current one at the same
    positions. The strategy knows a leg by its position (BROKER_HOSTING, "FlipStrategy"): it can take a plain order
    there for the leg, so that a flip claims the order's fills and a cancel of the pair cancels it, and otherwise the
    order holds the leg's place. The rule covers every order that a build rests at a position it picks, the clone's
    `place` and the rest of its `takeThenRest`; the router rests none, an amend stays where the order is, and a ladder's
    slot is no position. A leg that its `amendPair` has to rest again ("Amending a leg") goes back to its own position,
    or past it when another order holds it: the strategy picks that, not the build.
  - **The probes** end before the first position so named, down to none. The book tries nothing past them, so the order
    rests at none of those positions, whatever is busy by then. When no other position is free, the build is refused as
    any without a free one is (`503`, `-1001`, BACKEND_API 1.5).
  - **By inclusion.** The rule reads the view alone. It does not cover a position that a pair comes to name between the
    build and its inclusion: a pair hosted or relocated by then, or a leg that landed past a busy position.
- **What an amend or a ladder rests.** An amend's new tick, and the tick of each order a ladder rests, must be a maker
  tick of the market, and the amount worth at least `minQuote` there. Any other is refused at the view (`-1100`, BACKEND_API
  1.5), since the book reverts it (`TickOutOfRange`, `SizeOutOfRange`); so is an amend that keeps an order worth less
  than `minQuote` as it is, though the book takes that one when it has fills to pay.
- **Amending a leg.** An amend of a Flip to Make leg is the strategy's `amendPair`, also when only the amount changes:
  the clone's `amend` would leave the pair at its old tick, where its next flip rests another order, and would pay the
  leg's fills out of the pair.
  - **A leg** is what the strategy takes for one at the view (IS EVENTS.md 5.6): the clone's live pool order at a live
    pair's position for its side, on that side, at the pair's tick for it, in the market's current version, where the
    last leg that the strategy rested was this pair's. What decides is that the strategy takes the order for the leg,
    however it was placed: one that the clone placed itself where the leg had rested and left, on its side at its tick,
    is the leg, and its amend moves the pair. The order's `orderListId`, the pair it was placed for (BACKEND_API 4.3), does
    not decide: an order whose pair is gone, or that has left its pair's tick, is no leg and gets the clone's `amend`,
    whatever its `orderListId`, and one in the leg's place is the leg without one.
  - **The call.** The pair's fills flip first, whatever the policy's minimum, and under a disabled policy too. The
    order's amount is always written, never 0, so that the calldata holds what it spends. The probes are 7, for a leg to
    be placed again.
  - **Refused at the view** (`-1100`, BACKEND_API 1.5), beside what every amend is (above): a tick that leaves the bid not
    below the ask (`BadPair`), naming the tick or the price given; an amount above 2^112 − 1, naming `quantity`; a
    strategy that cannot act on the clone, naming `via`. The build never falls back to the clone's `amend`.
  - **By inclusion.** A leg that has filled whole, flipped already or not, or that another transaction cancelled or
    moved away from the pair's tick, is rested again with the amount written, paid as a new order. A pair cancelled by
    then (`NoPair`), or a market moved to a new version (`UnknownMarket`), reverts the call. Nothing holds the other
    leg's tick to what the build read: when another transaction has changed it, the call sets it back (BACKEND_API 3.6), and
    `maxIn` does not count what that can spend (2, "Through a Broker clone").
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
  modify's changed indices. A modify requires it: without one the build is refused (`-1100`, `details.missing`
  `["mask"]`, BACKEND_API 3.6); a mask that is not the call's indices is refused (`-1100`, `mask`), never corrected. v1
  builds no `replace`: it settles every live sub-order and rests them all again, each losing its place in its tick's
  queue, which no request confirms. A slot that rests in an older version, a sub-order there with open units, needs
  two transactions, a cancel there and the ladder in the current one, and is refused (`-1100`, `type`) whatever the
  request: the older version's sub-orders are cancelled first, each by its own cancel, then the ladder is built again.
  Sub-orders filled whole in an older version do not rest there and hold nothing of the current one: the book keys each
  version's slot by its own market word (core `OloSlots.batchSlot`), and their fills are paid by that version's batch
  claim.
- **Nothing to claim.** The book reverts a claim that pays nothing (`NothingToClaim`): a pool order's claim when it has
  no unclaimed fill, a batch claim when no sub-order of its slot has one, since the book claims a slot's every filled
  sub-order at once (core `OloBookBatches`). A claim with nothing to claim at the view is refused (`-2011`, BACKEND_API
  1.5).
- **A batch claim names its slot.** Since the book claims a slot's every filled sub-order, a batch claim's request
  names the slot and its version, never one sub-order (an `order` of `kind` `"slot"`, BACKEND_API 1.2, 3.6). One that names a
  sub-order is refused (`-1100`, `order.kind`).
- **Simulation.** The build's transactions, all of them in order, by one `eth_simulateV1` on the state of the view's
  block, named by its hash. Each runs on what the ones before it left, so `main` runs with its approvals given. They run
  in one block after the view's, a second later, sent by `from` whether or not it has code, with no nonce and no fee
  checked (`validation` false). A success says that this calldata would have run on that state, nothing more, and a
  failure refuses nothing: the build is answered all the same (BACKEND_API 3.6). After a failure the build reads what the
  wallet holds of each token `main` pulls and names those that fall short, leaving out one whose balance it cannot read.
  Two builds are not run at all, and only name what is short: one whose wallet holds less native ETH than `main`'s
  value, since nodes differ on such a call, and a swap whose payer holds less than `amountIn`, which its take would pull
  whole. An order's `maxIn` can be more than its take pulls, so an order is run whatever the wallet holds.

## 4. Approvals

| Pays through | Spender | Allowance needed |
| --- | --- | --- |
| a book entry with WALLET or AUTO | the book | the entry's maxIn (2). AUTO takes the account first, but the account may hold less by inclusion |
| a book entry without a settle flag | none: the account alone pays, and the entry reverts when it is short | none |
| the router | the router | `amountIn` |
| a Broker clone's entry, or its strategy's `amendPair`, with AUTO | the clone, never the strategy: it pulls from the owner for the book | the entry's maxIn |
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
- **Approvals first.** A thin SDK sends the approvals, waits until they are included and builds again: prices move
  meanwhile, and the `main` it signs is then of a view that has them. A wallet that takes a batch (BACKEND_API 3.6, `batch`)
  sends them with their `main` in one request.

## 5. Checks before signing

A thin SDK (BackendSource) checks every transaction the backend returns against the user's own intent, held locally,
before it signs. A failed check refuses to sign. The check uses the SDK's own configuration (chain id, contract
addresses, the token list) and the bounds the user confirmed (1, BACKEND_API 3.5), never values from the response. The
contracts `/v1/info` lists (BACKEND_API 1.1) are for writing that configuration once; a check never reads them. Without a
bound its request requires (1), it does not sign. A form its checks do not know is refused too; the backend refuses to
build for an SDK older than the forms it builds (BACKEND_API 1.1).

**Facts read on the chain.** What the configuration does not hold, the SDK reads on its own RPC provider:

- `configOf(marketId)`: the market's K and its current version's tag;
- `tokenAddr(id)`: an approval's target;
- a clone's code and its `owner()`;
- for an amend, the order's side: `orderOf(C, pos)`'s, or the side bit of `batchOf(C, maker, slot)` for a sub-order;
- for an amend of a pool order through a clone, whether it is a Flip to Make leg (3, "Amending a leg"): the clone's
  strategy, `strategyOf(clone)` on the configured FlipStrategyFactory, and on it `legPairOf(C, pos)` and that pair's
  `pairOf(C, pairId)`, held against the order `orderOf` gives;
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

`batch` repeats the transactions for another kind of wallet (BACKEND_API 3.6): an SDK neither reads it nor signs it. Nor does
it sign a swap build (BACKEND_API 3.7), whose bounds no user confirmed: its take's amount of 0 fails check 6.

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
`main` was never handed to the wallet (a refused response, one that waited for an approval to land) leaves
the confirmation as it was. Without this, two main transactions that each kept within `maxIn` could together spend
twice what the user allowed. The checks:

1. **Chain and sender.** `chainId` is the configured chain's; `from` is the user's address.
2. **Target.** `to` is one of:
   - the configured book;
   - the configured router;
   - the user's Broker clone. Its code must be the configured BrokerFactory's clone of the factory's
     `implementation()`, and its `owner()` must be `from`;
   - for an amend of a Flip to Make leg, and nothing else, the clone's FlipStrategy, the `strategyOf(clone)` read above.
     Without a configured FlipStrategyFactory a leg cannot be told, and every amend of a pool order through a clone is
     refused;
   - for an approval, the address of the token that the intent pays, taken from the market's token ids;
3. **Value.** 0, except a router call of native ETH in, whose `value` is its `amountIn`.
4. **Entry.** The selector is an entry section 2 allows for the intent, with that entry's exact ABI (the clone's own
   names and `Settlement` included). A deposit's entry is the book's `deposit` (no `via`) or the clone's `depositToBook`
   (`via`), a withdrawal's the book's `withdraw` or the clone's `withdraw`; `withdrawTo`, a `multicall`'s DEPOSIT or
   WITHDRAW op and every other entry are refused for them. An amend's entry is the strategy's `amendPair` when the order
   is a Flip to Make leg by the facts above, and the clone's `amend` only when it is none. A `swapRoute` is an entry of
   the router rows in one shape alone, a hop with flips (check 5).
5. **Parameters.** Every parameter is decoded:
   - the market word names the request's market, with the tag of the `version` the user confirmed (BACKEND_API 3.4, 3.5);
   - side, amounts, ticks within the limit, the mode bits, FOK and `maxLeft`;
   - a `swapRoute`'s: exactly one hop, its router bits `FROM_PAYER`, `TO_RECIPIENT` and `FLIPS`, all three, and its
     `keep` 0; its take word and list held as a `swap`'s are; its version the market's current one (`configOf`), the
     only one whose hop runs flips; at least one flip, the `entry` of each the byte offset at which a pool entry of one
     of the list's kind-0 segments starts, so that what the router rewrites is that entry's position and never a tick.
     The flip's strategy, pair, `restPos`, probes and version tag are not checked, since no bound rests on them: the
     router calls the strategy under the swap's lock, with none of the user's funds or approvals in its reach, and a
     wrong one wastes gas or leaves its leg as it was;
   - how many flips it carries: no more than the intent's `maxFlips`, when it names one (an intent that names one for a
     request that reads none (1) is not signed). The most a builder puts in a call (3, "Flips") is its own choice, and
     no check knows it;
   - an `amendPair`'s: the pair is the order's; the order's side has the intent's tick and amount; the other side has
     the pair's own tick, as read above, and amount 0, which keeps the amount it has; its probes are not checked;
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
     modify's whole new escrow, an `amendPair`'s that of the order's side, without what putting the other side's tick
     back can spend (2); a deposit's `amount`;
   - the least it receives `≥ minOut`: a router call's `amountOut`, a book take's FOK in the output's unit or the
     ticks' bound; and on a router call `amountOut ≥` the target of an exact-out request;
   - the encoded amount `A > 0`, and `A` and FOK's `maxLeft` within the confirmed rounding: `maxExtraOut`,
     `maxUnspent` or `maxUnsold`, as the request's row says;
   - the deadline in the future and at most the user's;
   - on a router call, a `minOut` above 0 on an output token the SDK's own list flags as taking a fee on transfer is
     refused, since only its nominal amount is enforced (2).

   A bound the request requires (1) that the user did not confirm, a bound the user confirmed that the request does
   not read (1, "—"), or a check the SDK cannot make from the calldata, means it does not sign.
7. **Recipient.** A router call's recipient is the one the intent names, and without one the user (or 0, which is the
   sender); an intent that names one for a request that reads none (1) is not signed. Its unwrap bit is as the user
   asked, and an intent that asks for native ETH in or out of a request that reads neither `nativeIn` nor `nativeOut`
   (1) is not signed either. A withdrawal names no recipient: its entry pays the wallet itself, the book's `withdraw`
   `msg.sender`, which check 1 holds to `from`, and the clone's its `owner()`, which check 2 holds to `from`.
8. **Approvals.**
   - **An `approve`.** Its target is the token, its spender the expected contract (4: an `amendPair`'s is the clone),
     and its amount at most the need (unlimited only when the user asked).
   - **A deposit's** one group is for its `token`, the spender the book or the clone, the amount at most the intent's
     `amount` (all ones only when the user asked for unlimited); a withdrawal has none.
   - **A permit entry** (`swapWithPermit`, `swapRouteWithPermit`) is refused: v1 builds and signs none (4).
9. **Simulation, last**, on the SDK's own RPC provider when it has one, so that the amounts it shows come from a
   source the backend does not control. It shows only that the calldata ran at the block it read, never that a bound
   holds.

Only then does the SDK sign. A compromised backend can then at worst serve a worse but valid price inside the user's
bounds, or a call that wastes its gas. It cannot make the user sign a transaction outside the bounds the user set, or
one that pays another recipient than the user named.
