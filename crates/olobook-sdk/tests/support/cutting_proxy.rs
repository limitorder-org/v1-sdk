//! A proxy in front of a mock service that plays a script on its stream's connections (IS API 4.3), one step a
//! connection, frame by frame, and passes everything else through: a connection refused before its handshake, closed
//! right after it, cut in the middle of a message, or left silent there, its connection held open.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What the proxy does with one connection of the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Drops it before the handshake is answered.
    Refuse,
    /// Closes it with this code once the handshake is answered.
    Close(u16),
    /// Passes this many messages whole and half of the next, then drops it without a close.
    Cut(usize),
    /// Passes this many messages whole and half of the next, then nothing, the connection held open.
    Stall(usize),
}

/// Reads up to the end of an HTTP head.
async fn head(socket: &mut TcpStream) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(socket.read_u8().await.ok()?);
    }
    Some(head)
}

/// One frame of a server, unmasked (RFC 6455, 5.2): its header and its payload.
async fn frame(socket: &mut TcpStream) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut header = vec![0u8; 2];
    socket.read_exact(&mut header).await.ok()?;
    let extended = match header[1] {
        126 => 2,
        127 => 8,
        _ => 0,
    };
    let mut length = vec![0u8; extended];
    socket.read_exact(&mut length).await.ok()?;
    let size = match extended {
        0 => usize::from(header[1]),
        _ => length.iter().fold(0, |size, b| size << 8 | usize::from(*b)),
    };
    header.extend(length);
    let mut payload = vec![0u8; size];
    socket.read_exact(&mut payload).await.ok()?;
    Some((header, payload))
}

/// One connection, by the next step of the script if it is the stream's.
async fn pass(mut client: TcpStream, to: String, script: Arc<Mutex<VecDeque<Step>>>) -> Option<()> {
    let request = head(&mut client).await?;
    let is_stream = String::from_utf8_lossy(&request)
        .lines()
        .next()?
        .contains("/stream?");
    let step = is_stream
        .then(|| script.lock().unwrap().pop_front())
        .flatten();
    if step == Some(Step::Refuse) {
        return None;
    }
    let mut server = TcpStream::connect(to).await.ok()?;
    server.write_all(&request).await.ok()?;
    if let Some(Step::Cut(whole) | Step::Stall(whole)) = step {
        let answer = head(&mut server).await?;
        client.write_all(&answer).await.ok()?;
        for i in 0..=whole {
            let (header, payload) = frame(&mut server).await?;
            let shown = if i == whole {
                payload.len() / 2
            } else {
                payload.len()
            };
            client.write_all(&header).await.ok()?;
            client.write_all(&payload[..shown]).await.ok()?;
        }
        if matches!(step, Some(Step::Stall(_))) {
            // Until the client goes.
            while client.read_u8().await.is_ok() {}
        }
        return None;
    }
    if let Some(Step::Close(code)) = step {
        let answer = head(&mut server).await?;
        client.write_all(&answer).await.ok()?;
        // A close frame (RFC 6455, 5.5.1): the opcode, two bytes of payload, the code; then its answer is read.
        let [high, low] = code.to_be_bytes();
        client.write_all(&[0x88, 2, high, low]).await.ok()?;
        while client.read_u8().await.is_ok() {}
        return None;
    }
    tokio::io::copy_bidirectional(&mut client, &mut server)
        .await
        .ok()?;
    None
}

/// A proxy of `to` on 127.0.0.1 at a free port that plays `script`; its URL.
pub(crate) async fn proxy(to: &url::Url, script: &[Step]) -> url::Url {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = url::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let to = format!("127.0.0.1:{}", to.port().unwrap());
    let script = Arc::new(Mutex::new(script.iter().copied().collect::<VecDeque<_>>()));
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(pass(client, to.clone(), script.clone()));
        }
    });
    url
}
