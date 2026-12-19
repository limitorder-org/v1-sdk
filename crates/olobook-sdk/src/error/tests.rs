//! The SDK's reading of the build rules' errors (TRANSACTIONS 1; BACKEND_API 3.6, `missing`).

use olobook_core::engine::build::BuildError;

use super::*;

/// Spec: TRANSACTIONS 1 (a build without a bound its request requires is a preview only); BACKEND_API 3.6 (`missing`:
/// every bound it lacks, in TRANSACTIONS 1's order): a thick build's preview is the SDK's preview, as a thin one's is,
/// its bounds in the core's order; every other refusal of the build rules stays theirs
#[test]
fn a_thick_preview_is_the_sdks_preview() {
    let preview = SdkError::from(BuildError::Preview {
        missing: vec!["limitTick", "maxIn", "minOut", "maxExtraOut", "version"],
    });
    assert!(
        matches!(&preview, SdkError::Preview { missing }
            if missing == &["limitTick", "maxIn", "minOut", "maxExtraOut", "version"]),
        "{preview:?}"
    );
    let other = SdkError::from(BuildError::NothingToDo);
    assert!(
        matches!(other, SdkError::Build(BuildError::NothingToDo)),
        "{other:?}"
    );
}
