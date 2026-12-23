//! What every example reads from its environment: the chain, the services' addresses and the optional values each
//! example names in its header. An example that sends also reads the key (`../orders/mod.rs`); nothing else is read.

use url::Url;

/// An example's error: whatever failed, printed by `main`.
pub(crate) type Error = Box<dyn std::error::Error + Send + Sync>;

/// `OLO_CHAIN`: the chain id, Ethereum (1) unless set. OloBook runs on Ethereum (1), BSC (56), Robinhood Chain (4663)
/// and Base (8453); a local devnet's id (31337) works with a self-hosted indexing service.
pub(crate) fn chain() -> Result<u64, Error> {
    Ok(var("OLO_CHAIN").unwrap_or_else(|| "1".to_owned()).parse()?)
}

/// The address in the variable `name`, or `default`.
pub(crate) fn url(name: &str, default: &str) -> Result<Url, Error> {
    Ok(Url::parse(
        &var(name).unwrap_or_else(|| default.to_owned()),
    )?)
}

/// The variable `name`, if set and not empty.
pub(crate) fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}
