//! The changes made to blocks already applied (SYNC.md 5.1, 5.3; STATE.md 6.1): balances read at the batch's last
//! block, and a token's metadata in the block that registered it or in a later one, each recorded in that block's undo
//! record and rows.

use alloy_primitives::{B256, U256};

use super::logs::*;
use super::market::{config, listed};
use super::pool::P1;
use super::table_rows::{memory, undo_rows, written};
use crate::protocol::ids::TokenId;
use crate::state::encoding::{decode, encode};
use crate::state::tables::Table;
use crate::state::tables::rows::{AccountRow, TokenRow};
use crate::state::types::{Account, Token};
use crate::state::undo::UndoRecord;
use crate::state::{AmendError, BalanceRead, DeploymentState, TokenMetadata};

fn ask(amount: u64) -> U256 {
    Word::new(P1, false, amount, 1).word()
}

/// Spec: SYNC 5.1 (step 4: a pair's balance and read block written as changes of the batch's last block); STATE 6.1
/// (`book_accounts` rows of the balance reads; an entity recorded once per block, with its value before the block)
#[test]
fn balances_are_changes_of_the_last_block() {
    let mut chain = listed();
    let out = chain.ok(&[vec![placed(alice(), ask(2_000_000))]]);
    let (owner, token_id) = *out.touched.iter().next().unwrap();
    let key = (owner, token_id);
    let hashes = chain.state.hashes();
    let read = |balance: u64| BalanceRead {
        owner,
        token_id,
        balance: U256::from(balance),
    };
    chain.state.set_balances(&[read(7)]).unwrap();
    assert_eq!(
        chain.state.account(key),
        Some(&Account {
            balance: Some(U256::from(7u8)),
            read_block: Some(101),
            touched_block: 101
        })
    );
    // Balances are not hashed (STATE.md 9.1).
    assert_eq!(chain.state.hashes(), hashes);
    let entity = encode(&key);
    let changes = memory(&chain.state, 101, 13);
    assert_eq!(changes.iter().filter(|c| c.key == entity).count(), 1);
    assert_eq!(
        undo_rows(&chain.state, 101, Table::BookAccounts)
            .iter()
            .filter(|(k, _)| *k == entity)
            .collect::<Vec<_>>(),
        vec![&(entity.clone(), None)]
    );
    let row: AccountRow = decode(
        written(&chain.state, 100, Table::BookAccounts)
            .iter()
            .find(|(k, _)| *k == entity)
            .and_then(|(_, row)| row.as_ref())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        (row.balance, row.read_block),
        (Some(U256::from(7u8)), Some(101))
    );

    chain.ok(&[]);
    let stranger = BalanceRead {
        owner: bob(),
        ..read(1)
    };
    let before = chain.state.clone();
    assert_eq!(
        chain.state.set_balances(&[read(9), stranger]),
        Err(AmendError::NoAccount {
            owner: bob(),
            token_id
        })
    );
    assert_eq!(chain.state.to_rows(), before.to_rows());
    assert_eq!(chain.state.undo_record(102), before.undo_record(102));
    chain.state.set_balances(&[read(9)]).unwrap();
    let changes = memory(&chain.state, 102, 13);
    let previous: Account = decode(changes[0].previous.as_ref().unwrap()).unwrap();
    assert_eq!(
        (changes.len(), previous.balance, previous.read_block),
        (1, Some(U256::from(7u8)), Some(101))
    );
    chain.state.rollback_to(101).unwrap();
    assert_eq!(
        chain.state.account(key).and_then(|a| a.balance),
        Some(U256::from(7u8))
    );
    chain.state.rollback_to(100).unwrap();
    assert_eq!(chain.state.account(key), None);
}

/// Spec: SYNC 5.3 (a token's metadata set as a change of the block that registered it, not hashed); STATE 6.1 (the
/// token recorded once there, `Absent`)
#[test]
fn metadata_is_a_change_of_the_registering_block() {
    let mut chain = listed();
    chain.ok(&[]);
    let hashes = chain.state.hashes();
    let metadata = TokenMetadata {
        symbol: Some("BASE".to_owned()),
        name: None,
        decimals: Some(18),
        block: 101,
    };
    chain
        .state
        .set_token_metadata(100, TokenId(1), metadata.clone())
        .unwrap();
    assert_eq!(chain.state.hashes(), hashes);
    let token = chain.state.book().token(TokenId(1)).unwrap();
    assert_eq!(
        (
            token.symbol.as_deref(),
            token.decimals,
            token.metadata_block
        ),
        (Some("BASE"), Some(18), 101)
    );
    let changes = memory(&chain.state, 100, 3);
    assert_eq!(
        changes
            .iter()
            .filter(|c| c.key == encode(&TokenId(1)))
            .map(|c| c.previous.clone())
            .collect::<Vec<_>>(),
        vec![None]
    );
    assert_eq!(memory(&chain.state, 101, 3), vec![]);
    let rows = written(&chain.state, 99, Table::Tokens);
    let row: TokenRow = decode(rows[0].1.as_ref().unwrap()).unwrap();
    assert_eq!(
        (row.token_id, row.symbol, row.name, row.metadata_block),
        (TokenId(1), Some("BASE".to_owned()), None, 101)
    );
    assert_eq!(
        chain
            .state
            .set_token_metadata(100, TokenId(9), metadata.clone()),
        Err(AmendError::NoToken {
            token_id: TokenId(9)
        })
    );
    chain
        .state
        .finalize(100, B256::from(U256::from(100u8)))
        .unwrap();
    assert_eq!(
        chain.state.set_token_metadata(100, TokenId(2), metadata),
        Err(AmendError::NotInJournal { block: 100 })
    );
}

/// The metadata of `symbol`, decimals 18, as read at `block`.
fn metadata(symbol: &str, block: u64) -> TokenMetadata {
    TokenMetadata {
        symbol: Some(symbol.to_owned()),
        name: None,
        decimals: Some(18),
        block,
    }
}

/// The token's symbol, decimals and the block its metadata was read at.
fn known(state: &DeploymentState, token_id: TokenId) -> (Option<&str>, Option<u8>, u64) {
    let token = state.book().token(token_id).unwrap();
    (
        token.symbol.as_deref(),
        token.decimals,
        token.metadata_block,
    )
}

/// Spec: SYNC 5.3 (a token's metadata, not hashed); STATE 6.1 (a change recorded in its block with the value before
/// the block, its row beside it), 6.3 (undone with the block)
#[test]
fn metadata_known_later_is_a_change_of_the_later_block() {
    let mut chain = listed();
    chain.ok(&[]);
    // The registering block is final and out of the journal, as for a token whose metadata is known hours later.
    chain
        .state
        .finalize(100, B256::from(U256::from(100u8)))
        .unwrap();
    chain.ok(&[]);
    let before = chain.state.clone();
    let not_read = (None, None, 0);
    assert_eq!(known(&chain.state, TokenId(1)), not_read);
    chain
        .state
        .set_token_metadata(102, TokenId(1), metadata("BASE", 102))
        .unwrap();
    assert_eq!(
        known(&chain.state, TokenId(1)),
        (Some("BASE"), Some(18), 102)
    );
    assert_eq!(chain.state.hashes(), before.hashes());
    // Its record holds the token as it was, registered and not read, and its row is written with the block's.
    let changes = memory(&chain.state, 102, 3);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].key, encode(&TokenId(1)));
    let previous: Token = decode(changes[0].previous.as_ref().unwrap()).unwrap();
    assert_eq!(Some(&previous), before.book().token(TokenId(1)));
    let undone = undo_rows(&chain.state, 102, Table::Tokens);
    assert_eq!(undone.len(), 1);
    let row: TokenRow = decode(undone[0].1.as_ref().unwrap()).unwrap();
    assert_eq!((row.symbol, row.metadata_block), (None, 0));
    let rows = written(&chain.state, 101, Table::Tokens);
    assert_eq!(rows.len(), 1);
    let row: TokenRow = decode(rows[0].1.as_ref().unwrap()).unwrap();
    assert_eq!(
        (row.token_id, row.symbol, row.metadata_block),
        (TokenId(1), Some("BASE".to_owned()), 102)
    );
    assert_eq!(memory(&chain.state, 101, 3), vec![]);
    // Undone with that block, the token is registered and not read again.
    let mut without = before;
    without.rollback_to(101).unwrap();
    chain.state.rollback_to(101).unwrap();
    assert_eq!(known(&chain.state, TokenId(1)), not_read);
    assert_eq!(chain.state.to_rows(), without.to_rows());
}

/// Spec: SYNC 5.3 (metadata set in a block already applied, blocks after it applied too); STATE 6.1, 6.3 (undone with
/// that block, not with one after it)
#[test]
fn metadata_can_be_a_change_of_a_block_before_the_cursor() {
    let mut chain = listed();
    chain.ok(&[]);
    chain.ok(&[]);
    chain
        .state
        .set_token_metadata(101, TokenId(1), metadata("BASE", 102))
        .unwrap();
    assert_eq!(memory(&chain.state, 101, 3).len(), 1);
    assert_eq!(memory(&chain.state, 102, 3), vec![]);
    chain.state.rollback_to(101).unwrap();
    assert_eq!(
        known(&chain.state, TokenId(1)),
        (Some("BASE"), Some(18), 102)
    );
    chain.state.rollback_to(100).unwrap();
    assert_eq!(known(&chain.state, TokenId(1)), (None, None, 0));
}

/// Spec: STATE 6.1 (a block's record holds a value as the block before left it), 6.3 (a rollback puts those values
/// back, newest block first): a change that would break the chain of values is refused and changes nothing
#[test]
fn metadata_is_refused_where_the_records_would_not_chain() {
    let mut chain = Chain::new();
    chain.ok(&[]);
    chain.ok(&[vec![
        global_fee_floor_set(50),
        global_maker_share_set(5_000),
        listing_fee_set(10_000_000_000_000_000),
        market_listed(1, base_token(), quote_token(), config(1, 1).word()),
    ]]);
    chain.ok(&[]);
    let registered = chain.state.book().token(TokenId(1)).unwrap();
    assert_eq!(registered.registered_block, 101);
    let before = chain.state.clone();
    // Block 100 did not have the token: undoing it would leave one no block registered.
    assert_eq!(
        chain
            .state
            .set_token_metadata(100, TokenId(1), metadata("BASE", 102)),
        Err(AmendError::BeforeRegistration {
            token_id: TokenId(1),
            block: 100,
            registered: 101
        })
    );
    // A block the state has not applied has no record.
    assert_eq!(
        chain
            .state
            .set_token_metadata(103, TokenId(1), metadata("BASE", 102)),
        Err(AmendError::NotInJournal { block: 103 })
    );
    assert_eq!(chain.state.to_rows(), before.to_rows());
    chain
        .state
        .set_token_metadata(102, TokenId(1), metadata("BASE", 102))
        .unwrap();
    let before = chain.state.clone();
    // Block 102's record holds the token as block 101 left it: 101 cannot change it any more.
    assert_eq!(
        chain
            .state
            .set_token_metadata(101, TokenId(1), metadata("OTHER", 101)),
        Err(AmendError::ChangedLater {
            token_id: TokenId(1),
            block: 101,
            later: 102
        })
    );
    assert_eq!(chain.state.to_rows(), before.to_rows());
    for block in [101, 102] {
        assert_eq!(chain.state.undo_record(block), before.undo_record(block));
    }
    // The other token was changed in no later block, and a block changes a token of its own again.
    chain
        .state
        .set_token_metadata(101, TokenId(2), metadata("QUOTE", 102))
        .unwrap();
    chain
        .state
        .set_token_metadata(102, TokenId(1), metadata("BASE2", 102))
        .unwrap();
    assert_eq!(memory(&chain.state, 102, 3).len(), 1);
    chain.state.rollback_to(101).unwrap();
    assert_eq!(known(&chain.state, TokenId(1)), (None, None, 0));
    assert_eq!(
        known(&chain.state, TokenId(2)),
        (Some("QUOTE"), Some(18), 102)
    );
}

/// `state` as a start makes it (STATE.md 7): from its rows, its journal from the undo records of its blocks.
fn loaded(state: &DeploymentState) -> DeploymentState {
    let book = state.book();
    let cursor = *book.cursor();
    let windows = book.windows().map(|(m, w)| (*m, w.clone())).collect();
    let mut loaded =
        DeploymentState::from_rows(*state.config(), cursor, &state.to_rows(), windows).unwrap();
    let records: Vec<(u64, UndoRecord)> = (cursor.finalized_block + 1..=cursor.block)
        .map(|block| (block, state.undo_record(block).unwrap()))
        .collect();
    loaded.load_journal(&records).unwrap();
    loaded
}

/// Spec: STATE 7 (step 6: the records loaded at a start are those stored with their blocks), 6.2; SCHEMA 6 (steps 3 to
/// 5: a batch writes the rows of its own blocks): a block committed already takes no metadata, and the state stays as
/// it was; a block applied since does, and its batch writes the row
#[test]
fn metadata_is_refused_in_a_block_committed_already() {
    let mut chain = listed();
    chain.ok(&[]);
    chain.ok(&[]);
    chain.state = loaded(&chain.state);
    let refused = |state: &mut DeploymentState, blocks: std::ops::RangeInclusive<u64>, through| {
        let before = state.clone();
        for block in blocks {
            assert_eq!(
                state.set_token_metadata(block, TokenId(1), metadata("BASE", 102)),
                Err(AmendError::Committed { block, through })
            );
        }
        assert_eq!(state.to_rows(), before.to_rows());
        for block in 100..=before.book().cursor().block {
            assert_eq!(state.undo_record(block), before.undo_record(block));
        }
    };
    refused(&mut chain.state, 100..=102, 102);
    chain.ok(&[]);
    refused(&mut chain.state, 100..=102, 102);
    chain
        .state
        .set_token_metadata(103, TokenId(1), metadata("BASE", 103))
        .unwrap();
    assert_eq!(written(&chain.state, 102, Table::Tokens).len(), 1);
    // Rolled back below the blocks loaded, the state holds the rows of the ones applied again.
    chain.state.rollback_to(101).unwrap();
    chain.number = 101;
    chain.ok(&[]);
    refused(&mut chain.state, 100..=101, 101);
    chain
        .state
        .set_token_metadata(102, TokenId(1), metadata("BASE", 102))
        .unwrap();
    assert_eq!(written(&chain.state, 101, Table::Tokens).len(), 1);
}

/// Spec: STATE 6.1 (the first block after another that changes an entity records it as that block left it), 6.3: the
/// refusal names the first later block that changed the token, however many blocks are between and after, in a state
/// whose older records were loaded; a change to the same values is one too, though it writes no row
#[test]
fn the_first_later_change_of_a_token_is_named() {
    let mut chain = listed();
    chain.ok(&[]);
    chain.state = loaded(&chain.state);
    for _ in 102..=106 {
        chain.ok(&[]);
    }
    for block in [104, 105] {
        let read = metadata(&format!("BASE{block}"), block);
        chain
            .state
            .set_token_metadata(block, TokenId(1), read)
            .unwrap();
    }
    let unread = TokenMetadata {
        symbol: None,
        name: None,
        decimals: None,
        block: 0,
    };
    chain
        .state
        .set_token_metadata(103, TokenId(2), unread)
        .unwrap();
    assert_eq!(memory(&chain.state, 103, 3).len(), 1);
    assert_eq!(undo_rows(&chain.state, 103, Table::Tokens), vec![]);
    for (token_id, later) in [(TokenId(1), 104), (TokenId(2), 103)] {
        let before = chain.state.clone();
        assert_eq!(
            chain
                .state
                .set_token_metadata(102, token_id, metadata("OTHER", 102)),
            Err(AmendError::ChangedLater {
                token_id,
                block: 102,
                later
            })
        );
        assert_eq!(chain.state.to_rows(), before.to_rows());
        assert_eq!(chain.state.undo_record(102), before.undo_record(102));
    }
    // After the last change, any block takes one.
    chain
        .state
        .set_token_metadata(106, TokenId(1), metadata("BASE", 106))
        .unwrap();
}

/// Spec: SCHEMA 6 (steps 3 to 5: a batch writes each row once, with its image after its last block), 3.3; SYNC 5.3;
/// STATE 6.1, 6.2: a batch whose first block registers a token and whose second sets its metadata, its name included,
/// writes the token's row as the second left it, and each block's undo record holds the row before that block
#[test]
fn a_batch_that_registers_a_token_and_then_sets_its_metadata_writes_the_last_row() {
    let mut chain = Chain::new();
    chain.ok(&[]);
    chain.ok(&[vec![
        global_fee_floor_set(50),
        global_maker_share_set(5_000),
        listing_fee_set(10_000_000_000_000_000),
        market_listed(1, base_token(), quote_token(), config(1, 1).word()),
    ]]);
    chain.ok(&[]);
    let read = TokenMetadata {
        symbol: Some("BASE".to_owned()),
        name: Some("Base Token".to_owned()),
        decimals: Some(18),
        block: 102,
    };
    chain
        .state
        .set_token_metadata(102, TokenId(1), read)
        .unwrap();
    let unread = |id: u32, address| TokenRow {
        token_id: TokenId(id),
        address,
        symbol: None,
        name: None,
        decimals: None,
        registered_block: 101,
        metadata_block: 0,
    };
    let base = TokenRow {
        symbol: Some("BASE".to_owned()),
        name: Some("Base Token".to_owned()),
        decimals: Some(18),
        metadata_block: 102,
        ..unread(1, base_token())
    };
    let rows = |state: &DeploymentState, after: u64| -> Vec<TokenRow> {
        let written = written(state, after, Table::Tokens);
        let row = |(_, row): &(Vec<u8>, Option<Vec<u8>>)| decode(row.as_ref().unwrap()).unwrap();
        written.iter().map(row).collect()
    };
    // The batch of both blocks, then the second block's alone.
    let quote = unread(2, quote_token());
    assert_eq!(rows(&chain.state, 100), vec![base.clone(), quote.clone()]);
    assert_eq!(rows(&chain.state, 101), vec![base]);
    let absent: Vec<_> = undo_rows(&chain.state, 101, Table::Tokens)
        .into_iter()
        .map(|(_, previous)| previous)
        .collect();
    assert_eq!(absent, vec![None, None]);
    let undone = undo_rows(&chain.state, 102, Table::Tokens);
    assert_eq!(undone.len(), 1);
    let before: TokenRow = decode(undone[0].1.as_ref().unwrap()).unwrap();
    assert_eq!(before, unread(1, base_token()));
    // With the second block undone, the batch is the first block's: both tokens registered and not read.
    chain.state.rollback_to(101).unwrap();
    assert_eq!(
        rows(&chain.state, 100),
        vec![unread(1, base_token()), quote]
    );
}

/// Spec: SYNC 5.3 (a block names the tokens it registers, whose metadata is read for it); EVENTS 4.1 (base, then quote)
#[test]
fn a_block_names_the_tokens_it_registers() {
    let mut chain = Chain::new();
    let out = chain.ok(&[vec![
        global_fee_floor_set(50),
        global_maker_share_set(5_000),
        listing_fee_set(10_000_000_000_000_000),
        market_listed(1, base_token(), quote_token(), config(1, 1).word()),
    ]]);
    assert_eq!(
        out.registered,
        vec![(TokenId(1), base_token()), (TokenId(2), quote_token())]
    );
    assert_eq!(chain.ok(&[]).registered, vec![]);
}
