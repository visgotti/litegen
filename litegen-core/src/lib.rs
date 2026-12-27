// Handlers and their helpers return `Result<_, axum::response::Response>`, so
// every early return carries a 128-byte `Response`; boxing them all would be
// noise for no measurable gain.
#![allow(clippy::result_large_err)]
// A bare `unwrap` doesn't say why it can't fail. Shipped code answers with an
// error, or says why in an `expect`; tests may unwrap. CI refuses warnings.
#![cfg_attr(not(test), warn(clippy::unwrap_used))]

pub mod api;
pub mod auth;
pub mod background;
pub mod capabilities;
pub mod access;
pub mod config;
pub mod hooks;
pub mod db;
pub mod management;
pub mod mcp;
pub mod measures;
/// Reading, writing and converting 3D files: `src/mesh/`, a crate of its own
/// (`packages/3d-converter/mesh`), which knows nothing of litegen
/// (.claude/rules/mesh-standalone.md).
pub use litegen_mesh as mesh;
pub mod observability;
pub mod providers;
pub mod proxy;
pub mod serve;
pub mod shared;
pub mod shutdown;
pub mod start;
pub mod store;
pub mod supervise;
pub mod types;
pub mod util;
pub mod version;

/// The engine names no server module (.claude/rules/engine-boundary.md).
#[cfg(test)]
mod engine_boundary_tests;
