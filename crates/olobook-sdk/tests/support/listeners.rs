//! Listeners on 127.0.0.1 that never answer (CONTRIBUTING.md R28), for the tests of a client's time limits (IS API 7;
//! BACKEND_API 7): one that takes every connection and answers none, and one whose backlog is full, so a connect waits.

use std::time::Duration;

/// A listener on 127.0.0.1 that takes every connection and never answers; its base URL.
pub(crate) async fn unanswering() -> url::Url {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });
    url::Url::parse(&format!("http://{addr}")).unwrap()
}

/// A listener on 127.0.0.1 that takes no connection, its backlog filled, so that a connect to it waits: its base URL,
/// with the listener and the connections that fill it, to be kept.
pub(crate) async fn full_backlog() -> (url::Url, tokio::net::TcpListener, Vec<std::net::TcpStream>)
{
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(1).unwrap();
    let addr = listener.local_addr().unwrap();
    let mut held = Vec::new();
    for _ in 0..64 {
        match std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            Ok(stream) => held.push(stream),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                let base = url::Url::parse(&format!("http://{addr}")).unwrap();
                return (base, listener, held);
            }
            Err(e) => panic!("filling the backlog: {e}"),
        }
    }
    panic!("the backlog never filled");
}
