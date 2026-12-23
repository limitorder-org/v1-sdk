//! The order the order examples build, the same in both modes: a LIMIT_MAKER bid at half the best bid's price, worth
//! twice the market's minQuote, so small and far from any trade (TRANSACTIONS 1-5; BACKEND_API 3.6, 4.1, 4.2). It is
//! built, then checked against the bounds the user confirmed on facts the SDK reads from its own node. Only with
//! `--send` is anything signed: the order is then placed, its approval first if the wallet needs one, and cancelled
//! at once, its funds back in the wallet. Each build after a transaction landed is made from a view at or above that
//! transaction's block (`Client::prepare`; BACKEND_API 1.4, 4.1), so the cancel's build sees the order it names.

use std::time::Duration;

use alloy_primitives::{Address, U256, address, hex};
use olobook_core::engine::ladder::maker_tick;
use olobook_core::protocol::grid::{base_within, price};
use olobook_core::protocol::ids::Tick;
use olobook_core::protocol::intent::{ConfirmedBounds, Intent, OrderRef, Release};
use olobook_core::protocol::verify::{UnsignedTx, verify_response};
use olobook_sdk::confirm::Confirmation;
use olobook_sdk::error::SdkError;
use olobook_sdk::facts;
use olobook_sdk::pending::{self, Outcome, PendingTx, Status};
use olobook_sdk::rpc::{BlockRef, Receipt, Rpc};
use olobook_sdk::send;
use olobook_sdk::signer::{LocalSigner, Signer};
use olobook_sdk::trade::{Client, Mode};

use super::endpoints::{self, Error};

/// The `from` of a build that is never signed: anvil's first published development account, a well-known address
/// that holds nothing on a real chain. With `--send`, the key's own address is used instead.
pub(crate) const BUILD_ONLY_FROM: Address = address!("f39fd6e51aad88f6f4ce6ab8827279cfffb92266");

/// Between two reads of a pending transaction, and two tries of a build the service's view cannot make yet.
const POLL: Duration = Duration::from_secs(2);
/// How many reads a transaction is waited for: five minutes.
const WAITS: u32 = 150;
/// How many times a build is tried while its view is below the block it must see: a view reaches a transaction's
/// block a few blocks after the transaction lands.
const BUILDS: u32 = 30;

/// `--send` on the command line: the signer of the key in `PRIVATE_KEY` (32 bytes of hex), which is never printed;
/// its address is. Without `--send`, none: the example builds and checks only.
pub(crate) fn sender() -> Result<Option<LocalSigner>, Error> {
    if !std::env::args().any(|a| a == "--send") {
        return Ok(None);
    }
    let key = endpoints::var("PRIVATE_KEY").ok_or("--send needs PRIVATE_KEY")?;
    let bytes: [u8; 32] = hex::decode(key.trim())?
        .try_into()
        .map_err(|_| "PRIVATE_KEY is not 32 bytes")?;
    let signer = LocalSigner::from_bytes(bytes)?;
    println!("--send: signing as {}", signer.address());
    Ok(Some(signer))
}

/// A maker tick at about half the price of `best`, at or below it (OLO_INDEXING 1.2: `P(t) = mantissa × 10^(decade −
/// 43)`, the mantissa 100,000 to 999,999).
pub(crate) fn far_below(best: Tick, spacing: u32) -> Tick {
    let p = price(best);
    let (mantissa, decade) = if p.mantissa / 2 >= 100_000 {
        (p.mantissa / 2, p.decade)
    } else {
        (p.mantissa * 5, p.decade.saturating_sub(1))
    };
    maker_tick(Tick(decade * 900_000 + mantissa - 100_000), spacing, true)
}

/// A bid's size at `tick` worth about twice `min_quote` (and at least two quote wei).
pub(crate) fn size(min_quote: U256, tick: Tick) -> Result<U256, Error> {
    Ok(base_within(
        min_quote.max(U256::from(1)) * U256::from(2),
        tick,
    )?)
}

/// The checks before signing (TRANSACTIONS 5, checks 1-8) on facts read from the client's node, then the same
/// transactions against a limit one tick higher, which the user did not confirm: refused.
pub(crate) async fn check(
    client: &Client,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    txs: &[UnsignedTx],
) -> Result<(), Error> {
    let rpc = client.rpc();
    let (_, _, now) = rpc.latest().await?;
    let facts = facts::read(rpc, client.config(), intent, txs, BlockRef::Latest, now).await?;
    let verified = verify_response(intent, bounds, &facts, txs)?;
    for need in &verified.needs {
        println!(
            "  checks pass: the main pulls at most {} of {} (spender {})",
            need.amount, need.token, need.spender
        );
    }
    let limit = bounds.limit_tick.ok_or("no limit to vary")?;
    let other = ConfirmedBounds {
        limit_tick: Some(Tick(limit.0 + 1)),
        ..*bounds
    };
    match verify_response(intent, &other, &facts, txs) {
        Err(refusal) => println!("  against a limit one tick higher: refused ({refusal})"),
        Ok(_) => return Err("a limit the user did not confirm passed the checks".into()),
    }
    Ok(())
}

/// With `--send`: places the order, then cancels it to the wallet, signed by `signer` (a local key, or a KMS's or a
/// hardware wallet's through the `alloy` feature).
pub(crate) async fn place_and_cancel<S: Signer>(
    client: &Client,
    signer: &S,
    place: Intent,
    bounds: ConfirmedBounds,
) -> Result<(), Error> {
    let (placed, block) = land(client, signer, &Confirmation::new(place, bounds), 0).await?;
    let Outcome::New { order } = placed else {
        return Err(format!("the order did not rest: {placed:?}").into());
    };
    println!(
        "  placed: market {} version {} position {}, {} base wei at tick {}",
        order.id.market, order.id.version, order.id.pos, order.amount, order.tick
    );
    let at = OrderRef::Pool {
        version: order.id.version,
        pos: order.id.pos,
    };
    let cancel = client
        .maker()
        .cancel(place.from, place.market, at, Release::Wallet);
    // The cancel names the order the place made: its build is made from a view at or above the place's block.
    let (cancelled, _) = land(
        client,
        signer,
        &Confirmation::new(cancel, ConfirmedBounds::default()),
        block,
    )
    .await?;
    println!("  cancelled: {cancelled:?}");
    Ok(())
}

/// Builds, checks, signs and sends a confirmation's transactions until its main lands, and reads its result and the
/// block it landed in (BACKEND_API 4.2). Every build is made from a view at or above `after`, and above each approval
/// once it lands; approvals go first, each awaited, and the build is then made again (TRANSACTIONS 4). A thick
/// client waits for its own state to get there; a thin one asks again while the backend's view is below it.
async fn land<S: Signer>(
    client: &Client,
    signer: &S,
    confirmation: &Confirmation,
    after: u64,
) -> Result<(Outcome, u64), Error> {
    let mut after = after;
    for attempt in 1..=BUILDS {
        if let Mode::Thick { source, .. } = client.mode() {
            source.wait_for_block(after, POLL).await?;
        }
        let txs = match client
            .prepare(&confirmation.intent, &confirmation.bounds, Some(after))
            .await
        {
            Ok(txs) => txs,
            Err(SdkError::NotSynced { view, .. }) if attempt < BUILDS => {
                println!("  the view is at block {view}, below {after}; built again");
                if matches!(client.mode(), Mode::Thin { .. }) {
                    tokio::time::sleep(POLL).await;
                }
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        match client.submit(signer, confirmation, &txs).await? {
            send::Outcome::Approvals(sent) => {
                for tx in &sent {
                    println!("  approval sent: {}", tx.hash);
                    after = after.max(wait(client.rpc(), tx).await?.block_number);
                }
            }
            send::Outcome::Sent(main) => {
                println!("  sent: {}", main.hash);
                let receipt = wait(client.rpc(), &main).await?;
                let config = client.config();
                let result =
                    pending::result(client.rpc(), &main, config.book, config.router, &receipt)
                        .await?;
                return Ok((result, receipt.block_number));
            }
            // What a later version of the SDK tells apart.
            _ => return Err("sent, but not as this example knows it".into()),
        }
    }
    Err("no build".into())
}

/// The transaction's receipt once it is mined (BACKEND_API 4.1).
async fn wait(rpc: &Rpc, tx: &PendingTx) -> Result<Receipt, Error> {
    for _ in 0..WAITS {
        match pending::status(rpc, tx).await? {
            Status::Mined(receipt) => return Ok(receipt),
            Status::Failed(receipt) => {
                return Err(format!("{} failed in block {}", tx.hash, receipt.block_number).into());
            }
            Status::Dropped => return Err(format!("{} was dropped", tx.hash).into()),
            // Pending, or a state a later version of the SDK tells apart.
            _ => tokio::time::sleep(POLL).await,
        }
    }
    Err(format!("{} is still pending", tx.hash).into())
}
