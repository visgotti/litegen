//! The one check of an account's password, behind every request that sends one: signing in, accepting an invitation as
//! an existing account, and changing one's own password. Each check is counted (`auth::lockout`) before it runs, so
//! guesses stop after a few wherever they are sent, and checks made side by side get no more of them.

use std::net::IpAddr;

use chrono::{Duration, Utc};

use super::lockout::{self, PasswordCheck};
use super::password::{verify_dummy_async, verify_password_async, PasswordError};
use crate::db::DatabaseStore;

/// Why a password wasn't checked.
#[derive(Debug, thiserror::Error)]
pub enum NotChecked {
    #[error("too many wrong passwords: the next is checked in {}s", .retry_after.num_seconds())]
    LockedOut { retry_after: Duration },
    #[error(transparent)]
    Password(#[from] PasswordError),
    #[error(transparent)]
    Store(#[from] sqlx::Error),
}

/// Whether `password` is the one `hash` was made from. `hash` is that of `email`'s account, or `None` when no one can
/// sign in as it (there is none, it is deactivated, or it has no password), which takes as long to answer as a wrong
/// password does. `address` is where the request came from.
pub async fn check_password(
    db: &dyn DatabaseStore,
    email: &str,
    address: Option<IpAddr>,
    password: String,
    hash: Option<String>,
) -> Result<bool, NotChecked> {
    let now = Utc::now();
    let address = address.map(|ip| ip.to_string());
    let check = PasswordCheck { id: uuid::Uuid::new_v4().to_string(), email: email.to_string(), address, at: now, passed: false };
    let others = db.record_password_check(&check, now - lockout::WINDOW).await?;
    if let Some(retry_after) = lockout::wait(&others, check.address.as_deref(), now) {
        db.forget_password_check(&check.id).await?;
        return Err(NotChecked::LockedOut { retry_after });
    }
    let right = match hash {
        Some(hash) => verify_password_async(password, hash).await,
        None => verify_dummy_async(password).await.map(|()| false),
    };
    let right = match right {
        Ok(right) => right,
        // It never ran, so it counts for nothing.
        Err(e) => {
            db.forget_password_check(&check.id).await?;
            return Err(e.into());
        }
    };
    // A wrong one counts already: its row says so until told otherwise.
    if right {
        db.password_check_passed(&check.id).await?;
    }
    Ok(right)
}
