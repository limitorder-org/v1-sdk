//! The stream's handshake (IS API 4.3, 1.9) as a local listener sees it: the `User-Agent` it names, and TLS for a
//! `wss` URL. The listener reads what arrives and closes, so every open here fails after the part checked.

use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

use super::*;

/// What a listener on 127.0.0.1 reads from the first connection while `open` tries `scheme://` its address: up to
/// the end of an HTTP head, or the first bytes of anything else.
async fn first_bytes(scheme: &str, agent: &str) -> Vec<u8> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!(
        "{scheme}://{}/v1/1/stream",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let agent = agent.to_owned();
    let client = tokio::spawn(async move { open(url, None, &agent, Duration::from_secs(5)).await });
    // A client that cannot connect at all (a wss URL without TLS compiled in) never reaches the listener.
    let (mut socket, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
        .await
        .expect("the client connected")
        .unwrap();
    let mut seen = Vec::new();
    let mut buffer = [0u8; 1024];
    while !seen.windows(4).any(|w| w == b"\r\n\r\n") && seen.len() < 5 {
        let n = socket.read(&mut buffer).await.unwrap();
        if n == 0 {
            break;
        }
        seen.extend_from_slice(&buffer[..n]);
    }
    drop(socket);
    assert!(
        client.await.unwrap().is_err(),
        "the listener answers nothing"
    );
    seen
}

/// Spec: IS API 4.3 (the stream is a WebSocket), 1.9 (headers on its handshake): the handshake names the SDK's user
/// agent unless the client names another
#[tokio::test]
async fn the_handshake_names_the_user_agent() {
    let head = String::from_utf8(first_bytes("ws", crate::http::USER_AGENT).await).unwrap();
    let wanted = format!("user-agent: {}\r\n", crate::http::USER_AGENT);
    assert!(head.to_lowercase().contains(&wanted), "{head}");
    let head = String::from_utf8(first_bytes("ws", "integrator/1.0").await).unwrap();
    assert!(
        head.to_lowercase()
            .contains("user-agent: integrator/1.0\r\n"),
        "{head}"
    );
}

/// Spec: IS API 4.3 (a service at an https address streams at wss): the client's first bytes are a TLS record of the
/// handshake type (22) at TLS's major version 3, its ClientHello, not "TLS support not compiled in". A full handshake
/// needs a certificate the system trusts, which a local listener does not have.
#[tokio::test]
async fn a_wss_stream_speaks_tls() {
    let bytes = first_bytes("wss", crate::http::USER_AGENT).await;
    assert_eq!(bytes.get(..2), Some(&[22u8, 3][..]), "{bytes:?}");
}

/// Spec: IS API 1.9 (header values): a user agent that is no header value is refused before any connection
#[tokio::test]
async fn a_user_agent_that_is_no_header_value_is_refused() {
    let url = Url::parse("ws://127.0.0.1:9/v1/1/stream").unwrap();
    let opened = open(url, None, "bad\nagent", Duration::from_secs(1)).await;
    assert!(matches!(opened, Err(IndexerError::Protocol(_))));
}
