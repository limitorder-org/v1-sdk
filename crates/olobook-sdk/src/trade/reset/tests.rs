//! Which tokens a thick client resets before it approves them (TRANSACTIONS 4, "Reset first"): only a token whose
//! allowance is above 0 and below its need is considered, a probe's refusal is kept for the client's life, and what a
//! simulated approve's outcome says.

use alloy_primitives::address;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

const TOKEN: Address = address!("00000000000000000000000000000000000000aa");
const OTHER: Address = address!("00000000000000000000000000000000000000bb");

/// A probe that answers `refuses`, counted in `probes` when it runs.
async fn probe(probes: &AtomicU32, refuses: bool) -> Result<bool, SdkError> {
    probes.fetch_add(1, Ordering::Relaxed);
    Ok(refuses)
}

/// Spec: TRANSACTIONS 4 ("Reset first": tokens that refuse to change a non-zero allowance get `approve(spender, 0)` right
/// before their approval; "Below the need": no approval at or above it): no token is reset or probed at an allowance of
/// 0 or at or above its need; a token whose probe refuses is reset and kept, and is reset again with no second probe,
/// even where a probe would now pass; a token whose probe passes is not kept, and is probed again
#[tokio::test]
async fn a_token_found_to_refuse_is_kept_and_not_probed_again() {
    let known = ResetTokens::new();
    let probes = AtomicU32::new(0);
    let ten = U256::from(10u8);
    let five = U256::from(5u8);
    let at = |allowance| (allowance, ten);
    assert!(
        !needs_reset(&known, TOKEN, at(U256::ZERO), probe(&probes, true))
            .await
            .unwrap()
    );
    assert!(
        !needs_reset(&known, TOKEN, at(ten), probe(&probes, true))
            .await
            .unwrap()
    );
    assert_eq!(probes.load(Ordering::Relaxed), 0);
    assert!(
        needs_reset(&known, TOKEN, at(five), probe(&probes, true))
            .await
            .unwrap()
    );
    assert_eq!(probes.load(Ordering::Relaxed), 1);
    assert!(known.contains(TOKEN));
    // Known to refuse: reset, with no probe, though this one would pass.
    assert!(
        needs_reset(&known, TOKEN, at(five), probe(&probes, false))
            .await
            .unwrap()
    );
    assert_eq!(probes.load(Ordering::Relaxed), 1);
    // Known, but at an allowance of 0: no reset.
    assert!(
        !needs_reset(&known, TOKEN, at(U256::ZERO), probe(&probes, true))
            .await
            .unwrap()
    );
    // A token whose probe passes is probed each time.
    assert!(
        !needs_reset(&known, OTHER, at(five), probe(&probes, false))
            .await
            .unwrap()
    );
    assert!(
        !needs_reset(&known, OTHER, at(five), probe(&probes, false))
            .await
            .unwrap()
    );
    assert_eq!(probes.load(Ordering::Relaxed), 3);
    assert!(!known.contains(OTHER));
}

/// Spec: TRANSACTIONS 4 ("Reset first"); ERC-20 (`approve` returns a bool; USDT's returns nothing): a simulated approve
/// that reverts or returns `false` refuses; one that returns `true` or nothing takes it; a node that fails gives no
/// answer
#[test]
fn a_simulated_approves_outcome_says_whether_the_token_refuses() {
    let mut yes = vec![0u8; 32];
    yes[31] = 1;
    assert!(!refused(Ok(yes)).unwrap());
    assert!(!refused(Ok(Vec::new())).unwrap());
    assert!(refused(Ok(vec![0u8; 32])).unwrap());
    let revert = RpcError::Rpc {
        code: 3,
        message: "execution reverted".into(),
        data: None,
    };
    assert!(refused(Err(revert)).unwrap());
    assert!(matches!(
        refused(Err(RpcError::Http("no answer".into()))),
        Err(SdkError::Rpc(RpcError::Http(_)))
    ));
}
