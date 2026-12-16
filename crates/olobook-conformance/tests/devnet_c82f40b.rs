//! The devnet stream of the contracts of v1-core 8ae05c4 and v1-periphery
//! (testdata/README.md, "devnet-c82f40b"): what that periphery adds, each held to what owes nothing to
//! the core. After every block, every word the core keeps equals the book's at that block, and its clones, seats,
//! strategies, live pairs and bindings equal the clones' and strategies' own (STATE.md 9.2's reads; OLO_INDEXING 5.2;
//! EVENTS.md 5.3 to 5.6); the book hash is the oracle's up to the stream's multicall TAKE op; the CREATE2 clones are
//! registered where EIP-1014 puts them; a bulk's Flip operations write their flips rows and feed their takes, whose
//! pulls are the bulk's clone's; the pair logs' `flip_pair_events` rows are the logs'; and the whole-balance
//! withdrawals are counted as the book paid them.

#![cfg(test)]

mod chain_words;
mod hosting_words;
#[path = "replay/pair_events.rs"]
mod pair_events;

use alloy_primitives::{Address, B256, U256, keccak256};
use olobook_conformance::{
    Block, blocks, initial_state, meta, oracle_hashes, read_text, stream_dir,
};
use olobook_core::state::rows::{HistoryRows, RowOrder, TransferDirection};
use olobook_core::state::{BlockInput, DeploymentState};
use serde_json::Value;
use std::collections::BTreeMap;
use std::str::FromStr;

const NAME: &str = "devnet-c82f40b";

/// `Flipped(address indexed caller, uint32 indexed pairId, uint256 leg)` (EVENTS.md 3.5).
const FLIPPED: B256 =
    alloy_primitives::b256!("0x0ec7138e88e68ca5b520eee64b1a9486e8ba2e0fd025abdb339d15070783429a");
/// `Placed(address indexed maker, uint256 packed)` (EVENTS.md 3.1).
const PLACED: B256 =
    alloy_primitives::b256!("0x7f83844ee16ab57c95950569409b49b833951c60a7115c84e39987ff2e753728");

/// The stored amount of the order `maker` placed at `pos` in block `number`, read from its `Placed` log in
/// `blocks.jsonl`: the maker packed word's amount, bits 32-143, its position bits 144-175 (EVENTS.md 3.1.1).
fn placed_amount(number: u64, maker: Address, pos: u32) -> U256 {
    let blocks = blocks(NAME, "blocks.jsonl").unwrap();
    let block = blocks.iter().find(|b| b.number == number).unwrap();
    let field = |word: U256, from: usize, bits: usize| {
        (word >> from) & ((U256::from(1u8) << bits) - U256::from(1u8))
    };
    let amounts: Vec<U256> = (block.logs.iter())
        .filter(|log| log.topics.first() == Some(&PLACED))
        .filter(|log| {
            log.topics
                .get(1)
                .is_some_and(|t| Address::from_slice(&t[12..]) == maker)
        })
        .map(|log| U256::from_be_slice(&log.data[..32]))
        .filter(|word| field(*word, 144, 32) == U256::from(pos))
        .map(|word| field(word, 32, 112))
        .collect();
    let [amount] = amounts.as_slice() else {
        panic!("block {number}: one Placed of {maker} at {pos}");
    };
    *amount
}

fn lines(file: &str) -> Vec<Value> {
    read_text(&stream_dir(NAME).join(file))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn scenario() -> Value {
    serde_json::from_str(&read_text(&stream_dir(NAME).join("scenario.json")).unwrap()).unwrap()
}

fn address(value: &Value) -> Address {
    Address::from_str(value.as_str().unwrap()).unwrap()
}

/// What a line of `hosting-words.jsonl` read of a clone's book account of a token: `balanceOf(tokenId, clone)`.
fn account(line: &Value, clone: Address, token: u32) -> U256 {
    let found = line["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| address(&a[0]) == clone && a[1].as_u64() == Some(u64::from(token)));
    U256::from_str(found.unwrap()[2].as_str().unwrap()).unwrap()
}

/// Applies a block; a log that fails a check would be an anomaly, and none does.
fn apply(state: &mut DeploymentState, block: &Block) -> HistoryRows {
    let input = BlockInput {
        number: block.number,
        hash: block.hash,
        time: block.time,
        logs: &block.logs,
        senders: &block.senders,
    };
    let out = state
        .apply_block(&input)
        .unwrap_or_else(|error| panic!("block {}: {error}", block.number));
    assert_eq!(out.rows.anomalies, vec![], "block {}", block.number);
    out.rows
}

/// The stream replayed: each block's rows, by block.
fn replay() -> (DeploymentState, BTreeMap<u64, HistoryRows>) {
    let meta = meta(NAME).unwrap();
    let mut state = initial_state(&meta);
    let mut rows = BTreeMap::new();
    for block in blocks(NAME, "blocks.jsonl").unwrap() {
        rows.insert(block.number, apply(&mut state, &block));
    }
    (state, rows)
}

/// Spec: STATE 9.2; OI 5.2 (the transitions rebuild every word the book holds, block by block: a bulk's Flip operations
/// and the takes they feed, the TAKE op of a Stream they feed, the withdrawals of whole balances); EVENTS 2.1, 5.3, 5.4,
/// 5.5, 5.6 (the clones of createAt, createWithAt and create, their seats, the strategies, the pairs and the bindings
/// their logs leave equal `owner`, `paused`, `delegateOf`, `broker`, `policy`, `pairOf` and `legPairOf` at each block;
/// every log applies with no anomaly, each `Flipped` one flips row)
#[test]
fn the_chains_words_after_every_block() {
    let meta = meta(NAME).unwrap();
    let blocks = blocks(NAME, "blocks.jsonl").unwrap();
    let words = lines("chain-words.jsonl");
    let hosting = lines("hosting-words.jsonl");
    assert_eq!(words.len(), blocks.len());
    let mut hosting = hosting.iter().peekable();
    let mut state = initial_state(&meta);
    let (mut flips, mut flipped, mut compared) = (0, 0, 0);
    for (block, line) in blocks.iter().zip(&words) {
        assert_eq!(block.number, chain_words::int(&line["block"]));
        flips += apply(&mut state, block).flips.len();
        flipped += (block.logs.iter())
            .filter(|log| log.topics.first() == Some(&FLIPPED))
            .count();
        chain_words::compare(&state, line);
        if let Some(h) = hosting.next_if(|h| hosting_words::block(h) == block.number) {
            hosting_words::compare(&state, h);
            compared += 1;
        }
    }
    assert!(hosting.next().is_none(), "a hosting line of no block");
    assert_eq!(
        compared, 20,
        "every block with a clone's or a strategy's log, and the last"
    );
    assert_eq!((flips, flipped), (4, 4));
}

/// Spec: STATE 9.1 (the book hash, tags 0 to 9, after each block equals the oracle's: up to the block before the
/// stream's Stream with a TAKE op, the oracle following no TAKE op, testdata/README.md)
#[test]
fn book_hashes_to_the_streams_take_op() {
    let meta = meta(NAME).unwrap();
    let blocks = blocks(NAME, "blocks.jsonl").unwrap();
    let oracle = oracle_hashes(NAME, "ts-book-hashes.jsonl").unwrap();
    assert_eq!(oracle.last().unwrap().block, 53);
    let mut state = initial_state(&meta);
    for (block, expected) in blocks.iter().zip(&oracle) {
        assert_eq!((block.number, block.hash), (expected.block, expected.hash));
        apply(&mut state, block);
        assert_eq!(
            state.hashes().book,
            expected.book_hash,
            "the book hash after block {}",
            block.number
        );
    }
}

/// The address of `creator`'s CREATE2 clone of `owner` with `salt` (v1-periphery, BrokerFactory `cloneAddress`
/// and CloneFactory `_cloneOwnedAddress`; EIP-1014): keccak256(0xff | factory | keccak256(abi.encode(creator, salt)) |
/// keccak256(code))[12:], `code` the 75 bytes of the clone's creation code, the implementation and the owner in it.
fn clone_address(
    factory: Address,
    implementation: Address,
    (creator, owner, salt): (Address, Address, B256),
) -> Address {
    let code = [
        alloy_primitives::hex!("3d604180600a3d3981f3363d3d373d3d3d363d73").as_slice(),
        implementation.as_slice(),
        alloy_primitives::hex!("5af43d82803e903d91602b57fd5bf3").as_slice(),
        owner.as_slice(),
    ]
    .concat();
    let salt = keccak256([creator.into_word().as_slice(), salt.as_slice()].concat());
    let preimage = [
        &[0xff][..],
        factory.as_slice(),
        salt.as_slice(),
        keccak256(&code).as_slice(),
    ]
    .concat();
    Address::from_slice(&keccak256(preimage)[12..])
}

/// The address of the contract `factory` made with CREATE at `nonce` below 128: keccak256(rlp([factory, nonce]))[12:].
fn create_address(factory: Address, nonce: u8) -> Address {
    let rlp = [&[0xd6, 0x94][..], factory.as_slice(), &[nonce]].concat();
    Address::from_slice(&keccak256(rlp)[12..])
}

/// Spec: EVENTS 2.1, 5.3 (`createAt` and `createWithAt` log what `create` and `createWith` log; the prologue registers
/// the clone its BrokerCreated names, with its owner, and the strategy of its module), 5.4, 5.5; IBrokerFactory
/// `createAt`, `createWithAt` and `cloneAddress` in v1-periphery (CREATE2, the salt `keccak256(abi.encode(creator,
/// salt))`, the owner in the clone's code). The expected addresses are worked out here, by EIP-1014, from the factory,
/// its implementation (its first CREATE), the scenario's creators, owners and salts; the chain's `cloneAddress` gave
/// the same.
#[test]
fn create2_clones_are_registered_where_eip1014_puts_them() {
    let meta = meta(NAME).unwrap();
    let factory = meta.config.broker_factory.unwrap();
    let s = scenario();
    let implementation = address(&s["implementation"]);
    assert_eq!(implementation, create_address(factory, 1));
    let (state, _) = replay();
    for (call, owner, strategy) in [("createAt", "Q", None), ("createWithAt", "P", Some("S"))] {
        let c = &s[call];
        let key = (
            address(&c["creator"]),
            address(&c["owner"]),
            B256::from_str(c["salt"].as_str().unwrap()).unwrap(),
        );
        let clone = clone_address(factory, implementation, key);
        assert_eq!(
            clone,
            address(&c["cloneAddress"]),
            "{call}: the chain's cloneAddress"
        );
        let broker = state
            .book()
            .broker(clone)
            .unwrap_or_else(|| panic!("{call}: {clone} is not registered"));
        assert_eq!(broker.owner, address(&s["actors"][owner]), "{call}");
        assert_eq!(
            broker.strategy,
            strategy.map(|name| address(&s["strategies"][name])),
            "{call}"
        );
    }
    let made: Vec<Address> = state.book().brokers().map(|(clone, _)| *clone).collect();
    assert_eq!(made.len(), 3);
    // The clone `create` made is the factory's second CREATE: its two CREATE2 clones came first (nonces 2 and 3).
    assert_eq!(address(&s["clones"]["C"]), create_address(factory, 4));
    assert!(made.contains(&create_address(factory, 4)));
}

/// Spec: EVENTS 5.6 (a `Flipped` whose caller is the clone running the bulk, IBroker `runBulk`'s Flip operation in
/// v1-periphery, writes a flips row: its caller the clone, its leg the record the flip rested, its amount and
/// `grown_by` the amount the leg's `Placed` in the same transaction stored, since a `Placed` made the record (its open
/// before the flip 0), no round trip on a pair's first flip), 3.1.1 (the Placed word's amount and position), 7.2 (a
/// take's owner is its taker's attribution, a fill a self-trade when its owner is the take's: clone A's take of the leg
/// of Q's other clone C), 1.4. The flips, legs and fills are the scenario's (testdata/README.md, "devnet-c82f40b"), the
/// positions the chain's `Flipped` logs and `legPairOf` gave; a flip skipped (the bulk's own clone's pair, Locked; a
/// pair never hosted) writes nothing.
#[test]
fn flip_operations_feed_their_takes() {
    let s = scenario();
    let actor = |name: &str| address(&s["actors"][name]);
    let clone = |name: &str| address(&s["clones"][name]);
    let strategy = |name: &str| address(&s["strategies"][name]);
    let (_, rows) = replay();
    // Each bulk with a Flip operation that flipped: (block, strategy, pair, leg position, a bid, the leg's maker).
    let jit = [
        (42, strategy("S"), 0, 102, true, clone("B")),
        (45, strategy("S"), 1, 111, false, clone("B")),
        (50, strategy("S2"), 0, 201, true, clone("C")),
        (54, strategy("S"), 2, 132, true, clone("B")),
    ];
    let flips: Vec<_> = rows.values().flat_map(|r| &r.flips).collect();
    assert_eq!(flips.len(), jit.len());
    for (flip, (block, s, pair, pos, bid, maker)) in flips.iter().zip(jit) {
        assert_eq!(
            (
                flip.block_number,
                flip.strategy,
                flip.pair_id,
                flip.leg_pos.0,
                flip.leg_is_bid
            ),
            (block, s, pair, pos, bid)
        );
        assert_eq!(
            flip.caller,
            clone("A"),
            "block {block}: the bulk's clone flipped"
        );
        let placed = placed_amount(block, maker, pos);
        assert_eq!(
            (flip.leg_amount, flip.grown_by),
            (placed, placed),
            "block {block}: the leg's Placed amount"
        );
        assert!(!flip.round_trip, "block {block}");
    }
    for (block, _, _, pos, _, maker) in jit {
        let r = &rows[&block];
        let [take] = r.takes.as_slice() else {
            panic!("block {block}: one take");
        };
        assert_eq!(
            (take.taker, take.owner),
            (clone("A"), actor("Q")),
            "block {block}"
        );
        let fill = (r.fills.iter())
            .find(|f| matches!(f.order, RowOrder::Pool { pos: p } if p.0 == pos))
            .unwrap_or_else(|| panic!("block {block}: the take reached the leg at {pos}"));
        assert_eq!(fill.maker, maker, "block {block}");
        assert_eq!(fill.self_trade, maker == clone("C"), "block {block}");
    }
    // C's bulk flipped its own clone's pair (Locked, skipped) and took M's ask: its take is Q's, no flip.
    let r = &rows[&49];
    assert!(r.flips.is_empty());
    assert_eq!(r.takes.len(), 1);
    assert_eq!(
        (r.takes[0].taker, r.takes[0].owner),
        (clone("C"), actor("Q"))
    );
}

/// Spec: EVENTS 7.4 (a registered clone's call moves money only with its owner, VERIFICATION 1 A8: in blocks 42 and 45
/// a bulk's Flip operation on S, the strategy of P's clone B, logs B's Claimed and Placed before A's take, and B cannot
/// have moved Q's pull, so A's Take is its one candidate and the row is attributed: A's sell of 500,000 base from Q's
/// wallet, and the TakeAndRest of A's delegate G with 724,956 quote from it; no other Transfer of that token from Q
/// lies between, one pull per token; every other pull comes right before a clone's own Placed or Take, its only
/// candidate: B's in blocks 39, 43 and 51, C's in 46 and 49), ALGORITHMS 11.2 (A's deposits). Every row is a Transfer
/// log of the stream with an owner as its
/// counterparty; the bulks of blocks 50 and 54 pulled nothing, logging no Transfer; X's and M's Transfers are no
/// owner's, and no clone has an unknown transfer.
#[test]
fn flip_operations_pulls_are_the_bulks_clones() {
    let s = scenario();
    let actor = |name: &str| address(&s["actors"][name]);
    let clone = |name: &str| address(&s["clones"][name]);
    let (state, rows) = replay();
    let market = state.book().markets().next().unwrap().1;
    let (base, quote) = (market.base_id, market.quote_id);
    let (deposit, withdrawal) = (TransferDirection::Deposit, TransferDirection::Withdrawal);
    let row = |block: u64, c: &str, o: &str, token, direction, amount: u64| {
        (
            block,
            clone(c),
            actor(o),
            token,
            direction,
            U256::from(amount),
            true,
        )
    };
    let expected = vec![
        row(39, "B", "P", base, deposit, 2_000_000),
        row(42, "A", "Q", base, deposit, 500_000),
        row(43, "B", "P", quote, deposit, 998_000),
        row(45, "A", "Q", quote, deposit, 724_956),
        row(46, "C", "Q", base, deposit, 1_000_000),
        row(49, "C", "Q", quote, deposit, 105_032),
        row(51, "B", "P", base, deposit, 1_000_000),
        row(55, "A", "Q", quote, withdrawal, 698_690),
        row(56, "A", "Q", base, withdrawal, 200_000),
    ];
    let ours: Vec<_> = rows
        .iter()
        .flat_map(|(block, r)| {
            r.broker_transfers.iter().map(move |t| {
                (
                    *block,
                    t.clone,
                    t.owner,
                    t.token_id,
                    t.direction,
                    t.amount,
                    t.attributed,
                )
            })
        })
        .collect();
    assert_eq!(ours, expected);
    for name in ["A", "B", "C"] {
        let broker = state.book().broker(clone(name)).unwrap();
        assert_eq!(broker.unknown_transfers, 0, "clone {name}");
    }
    let deposited = |token| {
        state
            .book()
            .hosting_total((clone("A"), token))
            .unwrap()
            .deposited
    };
    assert_eq!(
        (deposited(base), deposited(quote)),
        (U256::from(500_000u32), U256::from(724_956u32))
    );
}

/// Spec: EVENTS 7.4 (a Withdraw's Transfer to the owner is the clone's, its only candidate; a withdrawal row and the
/// Hosting total), 5.4 (`Withdrew` and `Rescued` change nothing: the money is the Transfer's); IBroker `withdraw` and
/// `rescueToken` in v1-periphery (`type(uint256).max` is the whole balance read when the call runs; nothing to pay
/// logs nothing); STATE 9.1 (a block that changes nothing leaves both hashes). Each amount is the chain's: the clone's
/// book account (`balanceOf`) before and after each withdrawal.
#[test]
fn whole_balance_withdrawals_are_what_the_book_held() {
    let s = scenario();
    let (a, q) = (address(&s["clones"]["A"]), address(&s["actors"]["Q"]));
    let hosting = lines("hosting-words.jsonl");
    let at = |block: u64| {
        hosting
            .iter()
            .find(|h| hosting_words::block(h) == block)
            .unwrap()
    };
    let meta = meta(NAME).unwrap();
    let mut state = initial_state(&meta);
    let mut rows = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    for block in blocks(NAME, "blocks.jsonl").unwrap() {
        let before = state.hashes();
        rows.insert(block.number, apply(&mut state, &block));
        hashes.insert(block.number, (before, state.hashes()));
    }
    let market = state.book().markets().next().unwrap().1;
    let (base, quote) = (market.base_id, market.quote_id);
    // Block 55: withdraw(quote, max); block 56: an ownerSeries of withdraw(base, max) and withdraw(quote, max), the
    // second finding nothing.
    for (block, token, before) in [(55, quote, 54), (56, base, 55)] {
        let held = account(at(before), a, token.0);
        assert!(held > U256::ZERO);
        assert_eq!(account(at(block), a, token.0), U256::ZERO);
        let [row] = rows[&block].broker_transfers.as_slice() else {
            panic!("block {block}: one withdrawal");
        };
        let ours = (
            row.clone,
            row.owner,
            row.token_id,
            row.direction,
            row.amount,
            row.attributed,
        );
        assert_eq!(
            ours,
            (a, q, token, TransferDirection::Withdrawal, held, true),
            "block {block}"
        );
        let total = state.book().hosting_total((a, token)).unwrap();
        assert_eq!(total.withdrawn, held, "block {block}: the Hosting total");
    }
    assert_eq!(account(at(56), a, quote.0), U256::ZERO);
    // Block 58: rescueToken(base, max) of 5 base at the clone's address; block 59: withdraw(base, max) of an empty
    // account, a transaction with no log, the stream's last block.
    for block in [58, 59] {
        let (before, after) = hashes[&block];
        assert_eq!(before, after, "block {block} changes nothing");
        assert!(rows[&block].broker_transfers.is_empty());
    }
    assert_eq!(meta.to_block, 59);
}

/// Spec: EVENTS 5.6; SCHEMA 4.9 (each pair log one `flip_pair_events` row held to the logs, as `replay/pair_events.rs`
/// says: of the six `PairSet`s, four pairs hosted and two set again in their version, ten of their legs with an
/// amount in the logs)
#[test]
fn pair_events_are_the_logs() {
    assert_eq!(pair_events::pair_events(NAME), ([4, 2, 0, 0], 10));
}
