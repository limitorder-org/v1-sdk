//! The user agent and an error body's start (BACKEND_API 1.5; IS API 1.5).

use super::*;

/// Spec: BACKEND_API 1.1 (the SDK's version, as builds name it): the user agent names the crate and that version
#[test]
fn the_user_agent_names_the_crate_and_its_version() {
    assert_eq!(
        USER_AGENT,
        format!("olobook-sdk/{}", crate::backend::SDK_VERSION)
    );
    assert!(agent(USER_AGENT).is_some());
    assert!(agent("bad\nagent").is_none());
}

/// Spec: BACKEND_API 1.5 (an error is its status and its body): a body is kept to its first 256 bytes, whitespace
/// collapsed, a character cut at the end replaced rather than refused
#[test]
fn a_snippet_is_bounded_and_one_line() {
    assert_eq!(
        snippet(b"<html>\r\n<head><title>403 Forbidden</title></head>\n</html>"),
        "<html> <head><title>403 Forbidden</title></head> </html>"
    );
    // One byte, then two-byte characters: the 256th byte is the first half of one.
    let long = format!("a{}", "é".repeat(200));
    let cut = snippet(long.as_bytes());
    assert_eq!(cut.chars().filter(|c| *c == 'é').count(), 127);
    assert!(cut.starts_with('a') && cut.ends_with('\u{fffd}'));
    assert_eq!(snippet(b""), "");
}
