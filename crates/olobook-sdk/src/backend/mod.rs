//! Thin mode (ARCHITECTURE.md, "The SDK's two modes"; BACKEND_API 1-6): the backend's typed client. What a build
//! returns is checked before signing (TRANSACTIONS 5, `crate::send`).

pub mod client;

pub use client::{BackendSource, BackendView, BuildResponse, SDK_VERSION, build_request};
