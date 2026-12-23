//! A fresh anvil on 127.0.0.1, for the tests that put a contract's code in place with `anvil_setCode`; missing, a test
//! is skipped, or fails under `OLOBOOK_REQUIRE_ANVIL=1` (CONTRIBUTING.md R28).

use alloy_primitives::{Address, hex};
use olobook_sdk::rpc::Rpc;
use serde_json::json;
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// A fresh anvil, stopped when dropped.
pub(crate) struct Node {
    child: Child,
    port: u16,
}

impl Drop for Node {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

/// A fresh anvil of chain `chain_id`, or `None` when anvil is missing (and `OLOBOOK_REQUIRE_ANVIL` is not 1).
pub(crate) fn start(chain_id: u64) -> Option<Node> {
    let found = Command::new("anvil")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !found {
        assert_ne!(
            std::env::var("OLOBOOK_REQUIRE_ANVIL").as_deref(),
            Ok("1"),
            "anvil is missing and OLOBOOK_REQUIRE_ANVIL=1"
        );
        return None;
    }
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let child = Command::new("anvil")
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args(["--chain-id", &chain_id.to_string(), "--silent"])
        .arg("--no-request-size-limit")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let node = Node { child, port };
    for _ in 0..600 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Some(node);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("anvil did not answer on port {port}");
}

pub(crate) fn rpc(node: &Node) -> Rpc {
    Rpc::new(url::Url::parse(&format!("http://127.0.0.1:{}", node.port)).unwrap()).unwrap()
}

/// Puts `code` at `address` on the node.
pub(crate) async fn set_code(rpc: &Rpc, address: Address, code: &[u8]) {
    let params = json!([format!("{address:#x}"), format!("0x{}", hex::encode(code))]);
    rpc.request("anvil_setCode", params).await.unwrap();
}

/// Runtime code that answers every call with the word of `address`: `PUSH32 word, PUSH1 0, MSTORE, PUSH1 32, PUSH1
/// 0, RETURN`.
pub(crate) fn answering(address: Address) -> Vec<u8> {
    let mut code = vec![0x7f];
    code.extend_from_slice(&[0u8; 12]);
    code.extend_from_slice(address.as_slice());
    code.extend_from_slice(&hex!("60005260206000f3"));
    code
}
