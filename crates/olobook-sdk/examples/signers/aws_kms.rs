//! Thin mode, `thin_order`'s order with its key in AWS KMS: alloy's `AwsSigner` (`alloy-signer-aws`) as the SDK's
//! signer through `olobook_sdk::signer::alloy::AlloySigner`, which the `alloy` feature adds. Any alloy transaction
//! signer plugs in the same way: GCP KMS (`alloy-signer-gcp`), a Ledger (`alloy-signer-ledger`) or a Trezor
//! (`alloy-signer-trezor`), from your own dependencies at alloy 2.x.
//!
//! ```text
//! export OLO_BOOK=0x… OLO_ROUTER=0x… RPC_URL=https://…
//! cargo run -p olobook-sdk --features alloy --example aws_kms                                  # build and check only
//! AWS_KMS_KEY_ID=… cargo run -p olobook-sdk --features alloy --example aws_kms -- --send
//! ```
//!
//! The key never leaves KMS: `AwsSigner` reads its public key, and so its address, and has KMS sign each transaction's
//! hash; the SDK holds the signature to that address before anything is sent. The AWS SDK finds the credentials and the
//! region where it always does (the environment, the shared configuration files, single sign-on).
//!
//! Without `--send` this is `thin_order`: nothing is signed. With it, the order is placed from the key's address on the
//! chain (mainnet: real funds, its approval first if the wallet needs one) and cancelled right after, back to the
//! wallet.
//!
//! Environment: `thin_order`'s, with `AWS_KMS_KEY_ID` (with `--send` only: the key's id, ARN or alias, an
//! `ECC_SECG_P256K1` signing key) in place of `PRIVATE_KEY`.

#![expect(clippy::print_stdout, reason = "an example prints what it does")]
#![expect(
    clippy::duplicate_mod,
    reason = "thin_order, which this example runs, includes the shared modules it uses, as it is built alone"
)]

#[path = "../endpoints/mod.rs"]
mod endpoints;
#[expect(
    dead_code,
    reason = "this example runs thin_order's order with its own signer; thin_order's main and key are its own"
)]
#[path = "../thin/order.rs"]
mod thin_order;

use alloy_signer_aws::{AwsSigner, aws_config, aws_sdk_kms};
use endpoints::Error;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::rpc::Rpc;
use olobook_sdk::signer::Signer;
use olobook_sdk::signer::alloy::AlloySigner;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let api = BackendSource::new(
        endpoints::url("OLO_API", "https://api.limitorder.org")?,
        chain.to_string(),
    )?;
    let node = endpoints::var("RPC_URL").ok_or("set RPC_URL: the checks read the chain")?;
    let rpc = Rpc::new(url::Url::parse(&node)?)?;
    let market = endpoints::var("OLO_MARKET")
        .map(|m| m.parse())
        .transpose()?;
    let config = thin_order::contracts(chain, endpoints::var)?;
    thin_order::run(api, rpc, config, market, kms(chain).await?).await
}

/// `--send` on the command line: the signer of the KMS key in `AWS_KMS_KEY_ID`, its address printed. Without
/// `--send`, none: the example builds and checks only.
async fn kms(chain: u64) -> Result<Option<AlloySigner<AwsSigner>>, Error> {
    if !std::env::args().any(|a| a == "--send") {
        return Ok(None);
    }
    let key_id = endpoints::var("AWS_KMS_KEY_ID").ok_or("--send needs AWS_KMS_KEY_ID")?;
    let aws = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
    let kms = AwsSigner::new(aws_sdk_kms::Client::new(&aws), key_id, Some(chain)).await?;
    let signer = AlloySigner::new(kms);
    println!("--send: signing as {} (AWS KMS)", signer.address());
    Ok(Some(signer))
}
