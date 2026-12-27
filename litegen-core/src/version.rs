//! Which litegen this is.

/// The crate's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The commit it was built from, or "unknown" (`build.rs`).
pub const COMMIT: &str = match option_env!("LITEGEN_BUILT_FROM") {
    Some(commit) => commit,
    None => "unknown",
};

/// Both, for a person: `0.1.0 (b18f578)`.
pub fn both() -> String {
    format!("{VERSION} ({COMMIT})")
}
