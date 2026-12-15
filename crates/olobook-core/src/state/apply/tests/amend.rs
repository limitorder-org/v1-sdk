//! The writer's changes to blocks it has applied (SYNC.md 5.1, 5.3; STATE.md 6.1): balances read at the batch's last
//! block, and a token's metadata in the block that registered it, each recorded in that block's undo record and rows.

use alloy_primitives::{B256, U256};

use super::logs::*;
use super::market::{config, listed};
use super::pool::P1;
use super::table_rows::{memory, undo_rows, written};
use crate::protocol::ids::TokenId;
use crate::state::encoding::{decode, encode};
use crate::state::tables::Table;
use crate::state::tables::rows::{AccountRow, TokenRow};
use crate::state::types::Account;
use crate::state::{AmendError, BalanceRead, TokenMetadata};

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
        .set_token_metadata(TokenId(1), metadata.clone())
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
        chain.state.set_token_metadata(TokenId(9), metadata.clone()),
        Err(AmendError::NoToken {
            token_id: TokenId(9)
        })
    );
    chain
        .state
        .finalize(100, B256::from(U256::from(100u8)))
        .unwrap();
    assert_eq!(
        chain.state.set_token_metadata(TokenId(2), metadata),
        Err(AmendError::NotInJournal { block: 100 })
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
