//! The JSON conventions of the indexing service's API (IS API 1.2) and the backend's (BACKEND_API 1.2): amounts as
//! decimal strings, addresses lowercase `0x` + 40 hex, hashes and words `0x` + 64 hex, small integers as numbers,
//! `null` for unknown; a field is never omitted. Each reader names the field it fails on.

use alloy_primitives::{Address, B256, U256};
use serde_json::Value;
use std::str::FromStr;

/// A JSON field that is not what the API says.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("field {field}: {problem}")]
pub struct WireError {
    /// The field.
    pub field: String,
    /// What is wrong.
    pub problem: &'static str,
}

fn wrong(field: &str, problem: &'static str) -> WireError {
    WireError {
        field: field.to_owned(),
        problem,
    }
}

/// A field, present (it may be `null`).
pub fn field<'a>(v: &'a Value, name: &str) -> Result<&'a Value, WireError> {
    v.get(name).ok_or_else(|| wrong(name, "missing"))
}

/// A string field.
pub fn text<'a>(v: &'a Value, name: &str) -> Result<&'a str, WireError> {
    field(v, name)?
        .as_str()
        .ok_or_else(|| wrong(name, "not a string"))
}

/// An unsigned number field: any JSON number of 64 bits, though the indexing service writes none of 2^53 or more (IS
/// API 1.2). The backend writes a seat without an end as `u64::MAX` (BACKEND_API 5.3).
pub fn number(v: &Value, name: &str) -> Result<u64, WireError> {
    field(v, name)?
        .as_u64()
        .ok_or_else(|| wrong(name, "not an unsigned number"))
}

/// A boolean field.
pub fn flag(v: &Value, name: &str) -> Result<bool, WireError> {
    field(v, name)?
        .as_bool()
        .ok_or_else(|| wrong(name, "not a boolean"))
}

/// A number field that is `null` or a number.
pub fn number_or_null(v: &Value, name: &str) -> Result<Option<u64>, WireError> {
    let f = field(v, name)?;
    if f.is_null() {
        Ok(None)
    } else {
        f.as_u64()
            .map(Some)
            .ok_or_else(|| wrong(name, "not a number or null"))
    }
}

/// A decimal-string amount: no sign, no leading zeros (`"0"`).
pub fn amount(v: &Value, name: &str) -> Result<U256, WireError> {
    let s = text(v, name)?;
    let canonical =
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'));
    if !canonical {
        return Err(wrong(name, "not a decimal amount"));
    }
    U256::from_str_radix(s, 10).map_err(|_| wrong(name, "past 256 bits"))
}

/// A lowercase `0x` address.
pub fn address(v: &Value, name: &str) -> Result<Address, WireError> {
    parse_address(text(v, name)?).ok_or_else(|| wrong(name, "not a lowercase address"))
}

/// An address or `null`.
pub fn address_or_null(v: &Value, name: &str) -> Result<Option<Address>, WireError> {
    let f = field(v, name)?;
    if f.is_null() {
        return Ok(None);
    }
    f.as_str()
        .and_then(parse_address)
        .map(Some)
        .ok_or_else(|| wrong(name, "not an address or null"))
}

/// A lowercase `0x` address string.
pub fn parse_address(s: &str) -> Option<Address> {
    (s.len() == 42 && s.starts_with("0x") && s == s.to_ascii_lowercase())
        .then(|| Address::from_str(s).ok())
        .flatten()
}

/// A `0x` + 64 hex hash or word.
pub fn hash(v: &Value, name: &str) -> Result<B256, WireError> {
    parse_hash(text(v, name)?).ok_or_else(|| wrong(name, "not a 32-byte hex word"))
}

/// A hash or `null`.
pub fn hash_or_null(v: &Value, name: &str) -> Result<Option<B256>, WireError> {
    let f = field(v, name)?;
    if f.is_null() {
        return Ok(None);
    }
    f.as_str()
        .and_then(parse_hash)
        .map(Some)
        .ok_or_else(|| wrong(name, "not a hash or null"))
}

/// A `0x` + 64 hex string.
pub fn parse_hash(s: &str) -> Option<B256> {
    (s.len() == 66 && s.starts_with("0x"))
        .then(|| B256::from_str(s).ok())
        .flatten()
}

/// A word of 256 bits, 64 hex digits (STATE.md 9.1's hashes, BACKEND_API 1.2's `orderId`).
pub fn word(v: &Value, name: &str) -> Result<U256, WireError> {
    Ok(U256::from_be_bytes(hash(v, name)?.0))
}

/// A string or `null`.
pub fn text_or_null(v: &Value, name: &str) -> Result<Option<String>, WireError> {
    let f = field(v, name)?;
    if f.is_null() {
        Ok(None)
    } else {
        f.as_str()
            .map(|s| Some(s.to_owned()))
            .ok_or_else(|| wrong(name, "not a string or null"))
    }
}

/// A list field.
pub fn list<'a>(v: &'a Value, name: &str) -> Result<&'a [Value], WireError> {
    field(v, name)?
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| wrong(name, "not a list"))
}

/// An amount as the API writes it.
pub fn write_amount(v: U256) -> String {
    v.to_string()
}

/// An address as the API writes it.
pub fn write_address(a: Address) -> String {
    format!("{a:#x}")
}

/// A hash as the API writes it.
pub fn write_hash(h: B256) -> String {
    format!("{h:#x}")
}

/// A word of 256 bits as the API writes it, 64 hex digits: a pool order's `orderId` (BACKEND_API 1.2).
pub fn write_word(v: U256) -> String {
    write_hash(B256::from(v))
}

#[cfg(test)]
mod tests;
