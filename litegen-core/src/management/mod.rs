//! LiteLLM-parity management: budgets and limits for every principal, end-user
//! tracking, spend attribution and reports, and runtime model / provider /
//! routing configuration. HTTP handlers live in `api::handlers::management`.

pub(crate) mod alerts;
pub mod budget;
pub mod enforce;
mod job_rows;
pub mod key_import;
pub mod reservations;
mod reservations_sql;
pub mod runtime;
pub mod saved_over;
pub(crate) mod set_by_others;
pub mod settings;
pub mod slots;
pub mod slug;
pub mod sql;
pub mod store;
pub mod stored_keys;
pub mod types;
#[cfg(test)]
pub(crate) mod reservations_tests;
#[cfg(test)]
mod deleted_app_tests;
#[cfg(test)]
mod store_tests;
