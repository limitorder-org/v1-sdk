//! The snapshot manifest, `latest.json` (STATE.md 8.5): its members, its canonical JSON, and the bytes its signature
//! covers: the canonical JSON without `signature` (RFC 8785: members sorted by key, no whitespace, each string and
//! number in its one form). The SHA-256 of those bytes and the KMS key's signature over it are the writer's (STATE.md
//! 8.2): the core computes no digest and holds no key.

use alloy_primitives::hex;
use alloy_primitives::{Address, B256};

/// A source of the deployment that made the snapshot: its address and start block (STATE.md 8.5, `sources`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    /// `address`.
    pub address: Address,
    /// `startBlock`.
    pub start_block: u64,
}

/// The deployment's configured sources; an unconfigured one is absent (STATE.md 8.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sources {
    /// `book`.
    pub book: Source,
    /// `router`.
    pub router: Option<Source>,
    /// `brokerFactory`.
    pub broker_factory: Option<Source>,
    /// `flipFactory`.
    pub flip_factory: Option<Source>,
}

/// The manifest's members (STATE.md 8.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// `format`: the snapshot file's (8.4).
    pub format: u16,
    /// `reducerVersion`.
    pub reducer_version: u32,
    /// `chainId`.
    pub chain_id: u64,
    /// `book`.
    pub book: Address,
    /// `block`.
    pub block: u64,
    /// `blockHash`.
    pub block_hash: B256,
    /// `blockTime`, unix seconds.
    pub block_time: u64,
    /// `stateHash`: the full hash at the block (9.1).
    pub state_hash: B256,
    /// `sources`.
    pub sources: Sources,
    /// `historyFrom`: the block and time of the making deployment's coverage (SCHEMA.md 2.1).
    pub history_from: (u64, u64),
    /// `stack` (CONFIG.md 3.3).
    pub stack: String,
    /// `object`: the snapshot object's key (8.2).
    pub object: String,
    /// `size`: the object's bytes.
    pub size: u64,
    /// `sha256`: the object's.
    pub sha256: B256,
    /// `createdAt`, as written (RFC 3339).
    pub created_at: String,
    /// `signature`: the DER bytes; none before it is signed.
    pub signature: Option<Vec<u8>>,
}

/// Why a manifest has no canonical JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    /// A number above 2^53 − 1: a JSON number is an IEEE 754 double (RFC 8785 3.2.2.3), which holds no larger
    /// integer exactly.
    #[error("{member} = {value} is above 2^53 − 1")]
    Number {
        /// The member.
        member: &'static str,
        /// Its value.
        value: u64,
    },
}

/// The largest integer a JSON number holds exactly.
const MAX_SAFE: u64 = (1 << 53) - 1;

/// A JSON value of a manifest.
enum Json {
    Number(&'static str, u64),
    String(String),
    Object(Vec<(&'static str, Json)>),
}

fn hex_string(bytes: &[u8]) -> Json {
    Json::String(hex::encode_prefixed(bytes))
}

fn source(source: Source) -> Json {
    Json::Object(vec![
        ("address", hex_string(source.address.as_slice())),
        ("startBlock", Json::Number("startBlock", source.start_block)),
    ])
}

/// A string as RFC 8785 3.2.2.2 writes it: `"` and `\` escaped, the control characters as `\b`, `\t`, `\n`, `\f`,
/// `\r` or `\u00xx` (lowercase hex), everything else as it is.
fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Writes a value: an object's members sorted by key (RFC 8785 3.2.3; the keys are ASCII, so their UTF-16 order is
/// their byte order), no whitespace.
fn write(json: Json, out: &mut String) -> Result<(), ManifestError> {
    match json {
        Json::Number(member, value) => {
            if value > MAX_SAFE {
                return Err(ManifestError::Number { member, value });
            }
            out.push_str(&value.to_string());
        }
        Json::String(text) => write_string(&text, out),
        Json::Object(mut members) => {
            members.sort_by_key(|(key, _)| *key);
            out.push('{');
            for (i, (key, value)) in members.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write(value, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

impl Manifest {
    /// The bytes the signature covers: the canonical JSON without `signature` (STATE.md 8.5).
    pub fn signing_bytes(&self) -> Result<Vec<u8>, ManifestError> {
        self.json(None)
    }

    /// `latest.json`: the canonical JSON, with `signature` (hex of its DER bytes) when the manifest has one.
    pub fn to_json(&self) -> Result<Vec<u8>, ManifestError> {
        self.json(self.signature.as_deref())
    }

    fn json(&self, signature: Option<&[u8]>) -> Result<Vec<u8>, ManifestError> {
        let s = &self.sources;
        let mut sources = vec![("book", source(s.book))];
        let optional = [
            ("router", s.router),
            ("brokerFactory", s.broker_factory),
            ("flipFactory", s.flip_factory),
        ];
        sources.extend(
            optional
                .into_iter()
                .filter_map(|(k, v)| Some((k, source(v?)))),
        );
        let (from_block, from_time) = self.history_from;
        let mut members = vec![
            ("format", Json::Number("format", self.format.into())),
            (
                "reducerVersion",
                Json::Number("reducerVersion", self.reducer_version.into()),
            ),
            ("chainId", Json::Number("chainId", self.chain_id)),
            ("book", hex_string(self.book.as_slice())),
            ("block", Json::Number("block", self.block)),
            ("blockHash", hex_string(self.block_hash.as_slice())),
            ("blockTime", Json::Number("blockTime", self.block_time)),
            ("stateHash", hex_string(self.state_hash.as_slice())),
            ("sources", Json::Object(sources)),
            (
                "historyFrom",
                Json::Object(vec![
                    ("block", Json::Number("historyFrom.block", from_block)),
                    ("time", Json::Number("historyFrom.time", from_time)),
                ]),
            ),
            ("stack", Json::String(self.stack.clone())),
            ("object", Json::String(self.object.clone())),
            ("size", Json::Number("size", self.size)),
            ("sha256", hex_string(self.sha256.as_slice())),
            ("createdAt", Json::String(self.created_at.clone())),
        ];
        if let Some(signature) = signature {
            members.push(("signature", hex_string(signature)));
        }
        let mut out = String::new();
        write(Json::Object(members), &mut out)?;
        Ok(out.into_bytes())
    }
}
