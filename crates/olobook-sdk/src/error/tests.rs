//! The SDK's reading of the build rules' errors (TRANSACTIONS 1; BACKEND_API 3.6, `missing`).

use olobook_core::engine::build::BuildError;

use super::*;

/// Spec: BACKEND_API 3.6 ("A bound left out": a build without a bound its request requires builds nothing, and names
/// every bound it lacks in `missing`, in TRANSACTIONS 1's order): a thick build's refusal is the SDK's own error, as a
/// thin one's is, its bounds in the core's order; every other refusal of the build rules stays theirs
#[test]
fn a_thick_build_without_its_bounds_is_the_sdks_error() {
    let lacking = SdkError::from(BuildError::MissingBounds {
        missing: vec!["limitTick", "maxIn", "minOut", "maxExtraOut", "version"],
    });
    assert!(
        matches!(&lacking, SdkError::MissingBounds { missing }
            if missing == &["limitTick", "maxIn", "minOut", "maxExtraOut", "version"]),
        "{lacking:?}"
    );
    let other = SdkError::from(BuildError::NothingToDo);
    assert!(
        matches!(other, SdkError::Build(BuildError::NothingToDo)),
        "{other:?}"
    );
}
