//! What litegen asks of its database, written once and expanded for both: one file for each trait of `db::traits`.
//!
//! A query is spelled as Postgres has it, which SQLite reads as well: numbered parameters (`$1`), `TRUE`, `EXCLUDED`. Only the
//! clock has a name of its own in each (`now`). Where the two differ in more, the method here calls the store's own by the
//! same name, in `db/sqlite` and `db/postgres`: those are the queries to read, and to change, side by side.
//!
//! Other statements that are one for both have their own files beside this folder: `db::accounts` and `db::lists`,
//! `management::sql`, `management::job_rows` and `mcp::oauth::sql`.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::QueryBuilder;
use uuid::Uuid;

use super::listed::{listed, page_of_rows, Col, Listed};
use super::rows::*;
use super::traits::*;
use super::{PostgresDatabase, SqliteDatabase};
use crate::auth::lockout::PasswordCheck;
use crate::store::KeptFile;
use crate::types::*;

mod generations;
mod idempotency;
mod request_logs;
mod stats;
mod audit;
mod api_keys;
mod webhooks;
mod accounts;
mod orgs;
mod files;
mod database;
mod inserts;
