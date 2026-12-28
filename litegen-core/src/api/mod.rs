pub(crate) mod addresses;
pub mod audit;
pub mod cors;
pub mod dashboard;
pub mod date_range;
#[cfg(test)]
mod documented_answers_tests;
#[cfg(test)]
mod error_text_scan_tests;
#[cfg(test)]
mod error_codes_tests;
pub mod errors;
mod export;
pub mod extract;
pub mod handlers;
pub(crate) mod keyless;
pub mod metrics;
pub mod middleware;
pub(crate) mod names;
pub(crate) mod near;
pub(crate) mod narrow;
pub mod openapi;
pub(crate) mod paced;
pub(crate) mod packed;
pub mod pagination;
pub mod requests;
pub mod unread;
pub(crate) mod unrouted;

pub use handlers::{create_router, create_router_with_hooks};
pub use metrics::init_prometheus;
