//! The writes that decide who may do what: password checks and their count, members and their roles, ownership,
//! accounts, reset links and invitations, sign-ins ended, what is set of an API key, and an org's model pool. One
//! body for both databases, expanded twice by `account_writes!` as `mcp::oauth::sql` is.
//!
//! **What was judged still holds.** A handler reads, judges by the rules in `auth::permissions`, then asks for the
//! change, and someone else's change may commit in between. So each write here either holds only while what was judged
//! is still so (the member's role), or judges again inside its own transaction (an invitation's sender, a link's
//! issuer, whether an account is active). What a change takes with it, the pending invitations of someone who leaves
//! or may no longer invite, goes in that transaction too, and is handed back for the audit log.
//!
//! **One order of locks.** On Postgres every transaction here locks the org first, then the accounts it concerns in the
//! order of their ids, then their memberships, links, sessions, OAuth grants and those grants' tokens. Migrations 042
//! and 043's triggers delete reset links inside the statement that changes a role, a membership or an account's
//! active flag, which is why the accounts are locked before it. An org's delete (`delete_organization`) keeps to the
//! same order. A key's row is taken before its limits', as a request's reservations have them. On SQLite, `BEGIN IMMEDIATE`
//! takes the one write lock.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::rows::{api_key_from_row, invitation_from_row, user_from_row, ApiKeyRow, InvitationRow, UserRow, API_KEY_COLS};
use super::traits::{Accepted, AccountChange, ApiKeyStore, Disconnected, KeyRefusal, KeySwitch, KeyWriter, OwnChange, ResetConfirm, SignIn, SignInWays};
use super::{PostgresDatabase, SqliteDatabase};
use crate::auth::lockout::PasswordCheck;
use crate::auth::permissions::{issuer_may_still_issue, may_act_on, role_may_invite};
use crate::auth::tokens::token_hash;
use crate::management::set_by_others::{Asked, Has, SetByOthers};
use crate::management::sql::{identity_sql, pg_sql};
use crate::management::types::EntityType;
use crate::types::{ApiKey, Invitation, OrgAllowedModels, PasswordReset, Role, Session, UpdateApiKeyRequest, User};

const INVITATION_COLS: &str = "id, email, role, token, invited_by, org_id, expires_at, used_at, created_at";
const USER_COLS: &str =
    "id, email, password_hash, role, oauth_github_id, oauth_google_id, created_at, updated_at, last_login_at, is_active, sign_in_epoch";

#[derive(sqlx::FromRow)]
struct PasswordCheckRow {
    id: Option<String>,
    address: Option<String>,
    attempted_at: DateTime<Utc>,
    success: bool,
}

/// A key, and what others set of it.
#[derive(sqlx::FromRow)]
struct HeldKeyRow {
    #[sqlx(flatten)]
    key: ApiKeyRow,
    set_by_others: Option<String>,
}

/// The roles a query read as `(org, role)`, those litegen knows.
fn roles_of(rows: Vec<(String, String)>) -> Vec<(String, Role)> {
    rows.into_iter().filter_map(|(org, role)| Role::parse(&role).map(|r| (org, r))).collect()
}

macro_rules! account_writes {
    ($ty:ty, $db:ty, $sql:path, begin: $begin:literal, lock: $lock:literal, skip: $skip:literal, now: $now:literal) => {
        impl $ty {
            // ─── Locks ──────────────────────────────────────────────────

            /// Locks `accounts`, in the order of their ids, until `tx` ends.
            async fn lock_accounts(tx: &mut crate::db::Transaction<$db>, accounts: &[&str]) -> Result<(), sqlx::Error> {
                let mut ids = accounts.to_vec();
                ids.sort_unstable();
                ids.dedup();
                let sql = $sql(concat!("SELECT 1 FROM users WHERE id = ?", $lock));
                for id in ids {
                    sqlx::query(&sql).bind(id).execute(&mut **tx).await?;
                }
                Ok(())
            }

            /// Locks `org`: its roles and its Owner change one at a time.
            async fn lock_org(tx: &mut crate::db::Transaction<$db>, org: &str) -> Result<(), sqlx::Error> {
                let sql = $sql(concat!("SELECT 1 FROM organizations WHERE id = ?", $lock));
                sqlx::query(&sql).bind(org).execute(&mut **tx).await?;
                Ok(())
            }

            // ─── Password checks ────────────────────────────────────────

            pub(super) async fn write_password_check(&self, check: &PasswordCheck, since: DateTime<Utc>) -> Result<Vec<PasswordCheck>, sqlx::Error> {
                // Committed before the others are read: of checks made side by
                // side, each sees every one recorded before it.
                let sql = $sql("INSERT INTO login_attempts (id, email, address, attempted_at, success) VALUES (?, ?, ?, ?, ?)");
                sqlx::query(&sql).bind(&check.id).bind(&check.email).bind(&check.address).bind(check.at).bind(check.passed).execute(self.pool()).await?;
                let sql = $sql("DELETE FROM login_attempts WHERE attempted_at < ?");
                sqlx::query(&sql).bind(since).execute(self.pool()).await?;
                let sql = $sql("SELECT id, address, attempted_at, success FROM login_attempts WHERE email = ? AND attempted_at >= ?");
                let rows: Vec<PasswordCheckRow> = sqlx::query_as(&sql).bind(&check.email).bind(since).fetch_all(self.pool()).await?;
                Ok(rows
                    .into_iter()
                    .filter(|r| r.id.as_ref() != Some(&check.id))
                    .map(|r| PasswordCheck { id: r.id.unwrap_or_default(), email: check.email.clone(), address: r.address, at: r.attempted_at, passed: r.success })
                    .collect())
            }

            pub(super) async fn mark_password_check_passed(&self, id: &str) -> Result<(), sqlx::Error> {
                let sql = $sql("UPDATE login_attempts SET success = ? WHERE id = ?");
                sqlx::query(&sql).bind(true).bind(id).execute(self.pool()).await?;
                Ok(())
            }

            pub(super) async fn delete_password_check(&self, id: &str) -> Result<(), sqlx::Error> {
                let sql = $sql("DELETE FROM login_attempts WHERE id = ?");
                sqlx::query(&sql).bind(id).execute(self.pool()).await?;
                Ok(())
            }

            // ─── API keys: what is set of them, on and off ──────────────

            /// A transaction for what `by` asks of the key `id`, once what others
            /// set of it lets them, with what they set themselves remembered, and
            /// the key as it is before that. It holds the key's row, so that whoever
            /// else changes the key, or its limits, waits for its end.
            pub(crate) async fn key_change(&self, id: &str, by: KeyWriter<'_>, asked: Asked<'_>) -> Result<(crate::db::Transaction<$db>, Option<ApiKey>), KeyRefusal> {
                let mut tx = self.pool().begin_with($begin).await?;
                let sql = $sql(&format!(concat!("SELECT {}, set_by_others FROM api_keys WHERE id = ?", $lock), API_KEY_COLS));
                let Some(HeldKeyRow { key, set_by_others }) = sqlx::query_as(&sql).bind(id).fetch_optional(&mut *tx).await? else { return Ok((tx, None)) };
                let key = api_key_from_row(key);
                let limits = match asked {
                    Asked::Limits(_) => Self::read_limits(&mut *tx, EntityType::Key, id).await?,
                    _ => None,
                };
                let before = SetByOthers::read(set_by_others.as_deref());
                let after = before.after(by.stands_to(key.owner_user_id.as_deref()), asked, &Has::of(&key, limits))?;
                if after != before {
                    let sql = $sql("UPDATE api_keys SET set_by_others = ? WHERE id = ?");
                    sqlx::query(&sql).bind(after.stored()).bind(id).execute(&mut *tx).await?;
                }
                Ok((tx, Some(key)))
            }

            pub(super) async fn write_key(&self, key: &Uuid, req: &UpdateApiKeyRequest, by: KeyWriter<'_>) -> Result<Option<ApiKey>, KeyRefusal> {
                let id = key.to_string();
                let (mut tx, Some(was)) = self.key_change(&id, by, Asked::Settings(req)).await? else { return Ok(None) };
                // A block that comes back as it is, with another name beside it, is no new one, and stays its maker's.
                match req.is_active.filter(|on| *on != was.is_active) {
                    None => {}
                    Some(on) => match Self::switch_key(&mut tx, &id, on, by).await? {
                        Some(KeySwitch::Done) => {}
                        Some(why) => return Err(KeyRefusal::StaysOff(why)),
                        None => return Ok(None),
                    },
                }
                let sql = $sql(
                    "UPDATE api_keys SET name = COALESCE(?, name), scopes = COALESCE(?, scopes), \
                         token_quota = CASE WHEN ? THEN ? ELSE token_quota END, rpm_limit = CASE WHEN ? THEN ? ELSE rpm_limit END, \
                         webhook_url = CASE WHEN ? THEN ? ELSE webhook_url END, expires_at = CASE WHEN ? THEN ? ELSE expires_at END \
                     WHERE id = ?",
                );
                sqlx::query(&sql)
                    .bind(&req.name)
                    .bind(&req.scopes)
                    .bind(req.token_quota.is_some())
                    .bind(req.token_quota.flatten())
                    .bind(req.rpm_limit.is_some())
                    .bind(req.rpm_limit.flatten().map(|rpm| rpm as i32))
                    .bind(req.webhook_url.is_some())
                    .bind(req.webhook_url.as_ref().and_then(|url| url.as_deref()).filter(|url| !url.is_empty()))
                    .bind(req.expires_at.is_some())
                    .bind(req.expires_at.flatten())
                    .bind(&id)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
                Ok(self.get_api_key(key).await?)
            }

            pub(super) async fn write_key_switch(&self, id: &Uuid, on: bool, by: KeyWriter<'_>) -> Result<Option<KeySwitch>, sqlx::Error> {
                let mut tx = self.pool().begin_with($begin).await?;
                let done = Self::switch_key(&mut tx, &id.to_string(), on, by).await?;
                tx.commit().await?;
                Ok(done)
            }

            async fn switch_key(tx: &mut crate::db::Transaction<$db>, id: &str, on: bool, KeyWriter { by, any }: KeyWriter<'_>) -> Result<Option<KeySwitch>, sqlx::Error> {
                if !on {
                    // The owner blocking a key somebody else has blocked
                    // leaves that block somebody else's.
                    let sql = $sql(
                        "UPDATE api_keys SET is_active = ?, \
                         blocked_by = CASE WHEN is_active OR owner_user_id IS NULL OR owner_user_id <> ? THEN ? ELSE blocked_by END \
                         WHERE id = ?",
                    );
                    let blocked = sqlx::query(&sql).bind(false).bind(by).bind(by).bind(id).execute(&mut **tx).await?.rows_affected();
                    return Ok((blocked > 0).then_some(KeySwitch::Done));
                }
                // On their own key a person lifts only a block of their own,
                // unless they are its org's Owner, whom nobody there outranks.
                // Nobody is recorded for a block from before migration 046.
                let sql = $sql(
                    "UPDATE api_keys SET is_active = ?, blocked_by = NULL WHERE id = ? AND revoked_at IS NULL \
                     AND (is_active OR owner_user_id IS NULL OR owner_user_id <> ? OR blocked_by = ? OR (blocked_by IS NULL AND ?) \
                     OR EXISTS (SELECT 1 FROM organization_members m \
                     WHERE m.org_id = COALESCE(api_keys.org_id, ?) AND m.user_id = api_keys.owner_user_id AND m.role = 'owner'))",
                );
                let default_org = crate::api::middleware::DEFAULT_ORG_ID;
                let lifted = sqlx::query(&sql).bind(true).bind(id).bind(by).bind(by).bind(any).bind(default_org).execute(&mut **tx).await?.rows_affected();
                if lifted > 0 {
                    return Ok(Some(KeySwitch::Done));
                }
                let sql = $sql("SELECT revoked_at IS NOT NULL FROM api_keys WHERE id = ?");
                let revoked: Option<bool> = sqlx::query_scalar(&sql).bind(id).fetch_optional(&mut **tx).await?;
                Ok(revoked.map(|revoked| if revoked { KeySwitch::Revoked } else { KeySwitch::BlockedByAnother }))
            }

            pub(super) async fn write_key_revocation(&self, id: &Uuid) -> Result<bool, sqlx::Error> {
                let sql = $sql("UPDATE api_keys SET revoked_at = COALESCE(revoked_at, ?), is_active = ? WHERE id = ?");
                let revoked = sqlx::query(&sql).bind(Utc::now()).bind(false).bind(id.to_string()).execute(self.pool()).await?;
                Ok(revoked.rows_affected() > 0)
            }

            // ─── Members and ownership ──────────────────────────────────

            pub(super) async fn write_member_role(&self, org_id: &str, user_id: &str, from: Role, to: Role) -> Result<Option<Vec<Invitation>>, sqlx::Error> {
                let mut tx = self.pool().begin_with($begin).await?;
                Self::lock_accounts(&mut tx, &[user_id]).await?;
                let sql = $sql("UPDATE organization_members SET role = ? WHERE org_id = ? AND user_id = ? AND role = ? AND role <> 'owner'");
                if sqlx::query(&sql).bind(to.as_str()).bind(org_id).bind(user_id).bind(from.as_str()).execute(&mut *tx).await?.rows_affected() == 0 {
                    return Ok(None);
                }
                let revoked = Self::invitations_a_role_loses(&mut tx, org_id, user_id, to).await?;
                tx.commit().await?;
                Ok(Some(revoked))
            }

            /// The pending invitations `user_id` sent in `org_id`, deleted
            /// when `role`, theirs there from now on, may send none: one to
            /// their own second address would give the old role back.
            async fn invitations_a_role_loses(tx: &mut crate::db::Transaction<$db>, org_id: &str, user_id: &str, role: Role) -> Result<Vec<Invitation>, sqlx::Error> {
                if role_may_invite(role) {
                    return Ok(Vec::new());
                }
                Self::delete_pending_invitations(tx, Some(org_id), None, Some(user_id)).await
            }

            pub(super) async fn delete_member(&self, org_id: &str, user_id: &str, role: Role) -> Result<Option<Vec<Invitation>>, sqlx::Error> {
                let mut tx = self.pool().begin_with($begin).await?;
                Self::lock_accounts(&mut tx, &[user_id]).await?;
                let sql = $sql("DELETE FROM organization_members WHERE org_id = ? AND user_id = ? AND role = ? AND role <> 'owner'");
                if sqlx::query(&sql).bind(org_id).bind(user_id).bind(role.as_str()).execute(&mut *tx).await?.rows_affected() == 0 {
                    return Ok(None);
                }
                // The pending ones to them and from them: either would let
                // them back in. Invitations keep the email in lower case.
                let sql = $sql("SELECT email FROM users WHERE id = ?");
                let email = sqlx::query_scalar::<_, String>(&sql).bind(user_id).fetch_optional(&mut *tx).await?.map(|e| e.to_lowercase());
                let revoked = Self::delete_pending_invitations(&mut tx, Some(org_id), email.as_deref(), Some(user_id)).await?;
                tx.commit().await?;
                Ok(Some(revoked))
            }

            /// Hands `org_id` to `new_owner`, and with `deployment` the
            /// account role that records a single-tenant deployment's Owner too.
            pub(super) async fn write_ownership(&self, org_id: &str, new_owner: &str, deployment: bool) -> Result<bool, sqlx::Error> {
                let mut tx = self.pool().begin_with($begin).await?;
                // Two transfers at once queue on the org: otherwise the
                // second's demotion wouldn't see the Owner the first made,
                // and would leave two.
                Self::lock_org(&mut tx, org_id).await?;
                let sql = $sql("SELECT user_id FROM organization_members WHERE org_id = ? AND role = 'owner'");
                let mut accounts: Vec<String> = sqlx::query_scalar(&sql).bind(org_id).fetch_all(&mut *tx).await?;
                if deployment {
                    accounts.extend(sqlx::query_scalar::<_, String>("SELECT id FROM users WHERE role = 'owner'").fetch_all(&mut *tx).await?);
                }
                accounts.push(new_owner.to_string());
                Self::lock_accounts(&mut tx, &accounts.iter().map(String::as_str).collect::<Vec<_>>()).await?;

                let sql = $sql("UPDATE organization_members SET role = 'admin' WHERE org_id = ? AND role = 'owner'");
                sqlx::query(&sql).bind(org_id).execute(&mut *tx).await?;
                let sql = $sql("UPDATE organization_members SET role = 'owner' WHERE org_id = ? AND user_id = ?");
                if sqlx::query(&sql).bind(org_id).bind(new_owner).execute(&mut *tx).await?.rows_affected() == 0 {
                    // Not a member: dropping the transaction undoes the demotion.
                    return Err(sqlx::Error::RowNotFound);
                }
                let sql = $sql("SELECT is_active FROM users WHERE id = ?");
                if sqlx::query_scalar::<_, bool>(&sql).bind(new_owner).fetch_optional(&mut *tx).await? != Some(true) {
                    return Ok(false);
                }
                if deployment {
                    let sql = $sql(concat!("UPDATE users SET role = 'admin', updated_at = ", $now, " WHERE role = 'owner' AND id <> ?"));
                    sqlx::query(&sql).bind(new_owner).execute(&mut *tx).await?;
                    let sql = $sql(concat!("UPDATE users SET role = 'owner', updated_at = ", $now, " WHERE id = ?"));
                    sqlx::query(&sql).bind(new_owner).execute(&mut *tx).await?;
                }
                tx.commit().await?;
                Ok(true)
            }

            // ─── Accounts ───────────────────────────────────────────────

            pub(super) async fn write_account(
                &self,
                id: &str,
                AccountChange { role, is_active, password_hash, email }: AccountChange<'_>,
                judged: Option<(&str, Option<Role>)>,
            ) -> Result<Option<(User, Vec<Invitation>)>, sqlx::Error> {
                let mut tx = self.pool().begin_with($begin).await?;
                Self::lock_accounts(&mut tx, &[id]).await?;
                let mut revoked = Vec::new();
                if let Some((org, seen)) = judged {
                    let sql = $sql("SELECT role FROM organization_members WHERE org_id = ? AND user_id = ?");
                    let now: Option<String> = sqlx::query_scalar(&sql).bind(org).bind(id).fetch_optional(&mut *tx).await?;
                    let takes_an_owner = now.as_deref() == Some("owner") && (role.is_some() || is_active == Some(false));
                    if takes_an_owner || now.as_deref() != seen.map(|r| r.as_str()) {
                        return Err(sqlx::Error::RowNotFound);
                    }
                    if let (Some(role), Some(_)) = (role, seen) {
                        let sql = $sql("UPDATE organization_members SET role = ? WHERE org_id = ? AND user_id = ?");
                        sqlx::query(&sql).bind(role.as_str()).bind(org).bind(id).execute(&mut *tx).await?;
                        revoked = Self::invitations_a_role_loses(&mut tx, org, id, role).await?;
                    }
                }
                let mut sets = vec![concat!("updated_at = ", $now)];
                if role.is_some() {
                    sets.push("role = ?");
                }
                if is_active.is_some() {
                    sets.push("is_active = ?");
                }
                if password_hash.is_some() {
                    sets.push("password_hash = ?");
                }
                if email.is_some() {
                    sets.push("email = ?");
                }
                // Reactivating moves the sign-in epoch on: a session stamped
                // while the account was deactivated doesn't come back with it.
                // (The right side reads the row before the write.)
                if is_active == Some(true) {
                    sets.push("sign_in_epoch = CASE WHEN is_active THEN sign_in_epoch ELSE sign_in_epoch + 1 END");
                }
                let sql = $sql(&format!("UPDATE users SET {} WHERE id = ?", sets.join(", ")));
                let mut update = sqlx::query(&sql);
                if let Some(role) = role {
                    update = update.bind(role.as_str());
                }
                if let Some(active) = is_active {
                    update = update.bind(active);
                }
                if let Some(hash) = password_hash {
                    update = update.bind(hash);
                }
                if let Some(email) = email {
                    update = update.bind(email);
                }
                if update.bind(id).execute(&mut *tx).await?.rows_affected() == 0 {
                    return Ok(None);
                }
                // Deactivating ends what the account is signed in with and
                // revokes the invitations it sent, in every org: a deactivated
                // Admin's invitation would let them back in.
                if is_active == Some(false) || email.is_some() {
                    Self::end_sign_ins(&mut tx, id, None).await?;
                }
                if email.is_some() || password_hash.is_some() {
                    Self::delete_reset_links_for(&mut tx, id).await?;
                }
                if is_active == Some(false) {
                    revoked.extend(Self::delete_pending_invitations(&mut tx, None, None, Some(id)).await?);
                }
                // Read back before the commit: after it nothing can fail and
                // leave the revokes without their audit entries.
                let sql = $sql(&format!("SELECT {USER_COLS} FROM users WHERE id = ?"));
                let row: UserRow = sqlx::query_as(&sql).bind(id).fetch_one(&mut *tx).await?;
                tx.commit().await?;
                Ok(Some((user_from_row(row), revoked)))
            }

            pub(super) async fn write_own_account(&self, user_id: &str, password_hash: Option<&str>, email: Option<&str>, verified_hash: &str, keep_session: &str) -> Result<OwnChange, sqlx::Error> {
                let mut tx = self.pool().begin_with($begin).await?;
                // Only while nothing moved since the current password was
                // checked, all in this one statement: a reset, a deactivation
                // or another change that committed meanwhile makes it write
                // nothing.
                let sql = $sql(concat!(
                    "UPDATE users SET password_hash = COALESCE(?, password_hash), email = COALESCE(?, email), updated_at = ",
                    $now,
                    " WHERE id = ? AND password_hash = ? AND is_active \
                     AND sign_in_epoch = (SELECT sign_in_epoch FROM sessions WHERE id = ? AND user_id = ?)"
                ));
                let written = sqlx::query(&sql).bind(password_hash).bind(email).bind(user_id).bind(verified_hash).bind(keep_session).bind(user_id).execute(&mut *tx).await;
                match written {
                    Ok(changed) if changed.rows_affected() == 0 => return Ok(OwnChange::SignInEnded),
                    Ok(_) => {}
                    Err(e) if email.is_some() && e.as_database_error().is_some_and(|e| e.is_unique_violation()) => return Ok(OwnChange::EmailTaken),
                    Err(e) => return Err(e),
                }
                Self::end_sign_ins(&mut tx, user_id, Some(keep_session)).await?;
                Self::delete_reset_links_for(&mut tx, user_id).await?;
                tx.commit().await?;
                Ok(OwnChange::Done)
            }

            /// Deletes the unused reset links for an account that gets another
            /// address or password: they were handed to whoever has the old one,
            /// and would set aside what its owner has just chosen.
            async fn delete_reset_links_for(tx: &mut crate::db::Transaction<$db>, user_id: &str) -> Result<(), sqlx::Error> {
                let sql = $sql("DELETE FROM password_resets WHERE user_id = ? AND used_at IS NULL");
                sqlx::query(&sql).bind(user_id).execute(&mut **tx).await?;
                Ok(())
            }

            pub(super) async fn delete_connection(&self, user_id: &str, provider: &str, ways: SignInWays, asking: &str) -> Result<Disconnected, sqlx::Error> {
                let mut tx = self.pool().begin_with($begin).await?;
                // Two at once queue here, so the second sees what the first left.
                Self::lock_accounts(&mut tx, &[user_id]).await?;
                if !Self::sign_in_is_live(&mut tx, SignIn::Session(asking)).await? {
                    return Ok(Disconnected::SignInEnded);
                }
                let sql = $sql("SELECT password_hash IS NOT NULL, oauth_github_id IS NOT NULL, oauth_google_id IS NOT NULL FROM users WHERE id = ?");
                let (password, github, google): (bool, bool, bool) = sqlx::query_as(&sql).bind(user_id).fetch_one(&mut *tx).await?;
                let (connected, the_other, sql) = match provider {
                    "github" => (github, google && ways.google, concat!("UPDATE users SET oauth_github_id = NULL, updated_at = ", $now, " WHERE id = ?")),
                    "google" => (google, github && ways.github, concat!("UPDATE users SET oauth_google_id = NULL, updated_at = ", $now, " WHERE id = ?")),
                    _ => return Ok(Disconnected::NotConnected),
                };
                if !connected {
                    return Ok(Disconnected::NotConnected);
                }
                if !the_other && !(password && ways.password) {
                    return Ok(Disconnected::LastWayIn);
                }
                sqlx::query(&$sql(sql)).bind(user_id).execute(&mut *tx).await?;
                Self::end_sign_ins(&mut tx, user_id, Some(asking)).await?;
                tx.commit().await?;
                Ok(Disconnected::Done)
            }

            /// Ends every sign-in `user_id` has: its sessions (all but
            /// `keep_session`), its OAuth grants with their tokens, and its
            /// OAuth codes not yet redeemed. Its sign-in epoch moves on too, so
            /// a sign-in begun before and landing after is refused;
            /// `keep_session` is stamped with the new one. And the unused reset
            /// links it issued go, which a stolen session may have made.
            async fn end_sign_ins(tx: &mut crate::db::Transaction<$db>, user_id: &str, keep_session: Option<&str>) -> Result<(), sqlx::Error> {
                let now = Utc::now();
                let sql = $sql("UPDATE users SET sign_in_epoch = sign_in_epoch + 1 WHERE id = ?");
                sqlx::query(&sql).bind(user_id).execute(&mut **tx).await?;
                let sql = $sql("DELETE FROM sessions WHERE user_id = ? AND id <> ?");
                sqlx::query(&sql).bind(user_id).bind(keep_session.unwrap_or("")).execute(&mut **tx).await?;
                if let Some(keep) = keep_session {
                    let sql = $sql("UPDATE sessions SET sign_in_epoch = (SELECT sign_in_epoch FROM users WHERE id = ?) WHERE id = ? AND user_id = ?");
                    sqlx::query(&sql).bind(user_id).bind(keep).bind(user_id).execute(&mut **tx).await?;
                }
                // The grants before their tokens, as `revoke_grant` has them.
                let sql = $sql("UPDATE mcp_oauth_grants SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL");
                sqlx::query(&sql).bind(now).bind(user_id).execute(&mut **tx).await?;
                let sql = $sql(
                    "UPDATE mcp_oauth_tokens SET revoked_at = ? WHERE revoked_at IS NULL AND grant_id IN (SELECT id FROM mcp_oauth_grants WHERE user_id = ?)",
                );
                sqlx::query(&sql).bind(now).bind(user_id).execute(&mut **tx).await?;
                for sql in [
                    "DELETE FROM mcp_oauth_requests WHERE user_id = ? AND consumed_at IS NULL",
                    "DELETE FROM password_resets WHERE issued_by = ? AND used_at IS NULL",
                ] {
                    sqlx::query(&$sql(sql)).bind(user_id).execute(&mut **tx).await?;
                }
                Ok(())
            }

            /// Whether the sign-in `from` is live. The caller holds the lock on
            /// its account's row, which a reset, a deactivation and a password
            /// change all write first, so the answer stays true until `tx` ends.
            async fn sign_in_is_live(tx: &mut crate::db::Transaction<$db>, from: SignIn<'_>) -> Result<bool, sqlx::Error> {
                let (sql, id) = match from {
                    SignIn::MasterKey => return Ok(true),
                    SignIn::Session(id) => (
                        "SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.id = ? AND u.is_active AND s.sign_in_epoch = u.sign_in_epoch",
                        id,
                    ),
                    SignIn::Grant(id) => (
                        "SELECT 1 FROM mcp_oauth_grants g JOIN users u ON u.id = g.user_id \
                         WHERE g.id = ? AND g.revoked_at IS NULL AND u.is_active AND g.sign_in_epoch = u.sign_in_epoch",
                        id,
                    ),
                };
                Ok(sqlx::query(&$sql(sql)).bind(id).fetch_optional(&mut **tx).await?.is_some())
            }

            /// Stores `s` by its token's hash (migration 044), stamped with the sign-in `epoch` its sign-in began under
            /// (migration 043), or with the one its account has now. Every session that has run out goes with it: a row
            /// says where somebody was and in which browser, and nothing else deletes it.
            pub(super) async fn write_session(&self, s: &Session, epoch: Option<i64>) -> Result<(), sqlx::Error> {
                let sql = $sql(concat!("DELETE FROM sessions WHERE id IN (SELECT id FROM sessions WHERE expires_at <= ?", $skip, ")"));
                sqlx::query(&sql).bind(Utc::now()).execute(self.pool()).await?;
                let sql = $sql(
                    "INSERT INTO sessions (id, user_id, created_at, expires_at, ip, user_agent, csrf_token, sign_in_epoch) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, COALESCE(?, (SELECT sign_in_epoch FROM users WHERE id = ?), 0))",
                );
                sqlx::query(&sql)
                    .bind(token_hash(&s.id))
                    .bind(&s.user_id)
                    .bind(s.created_at)
                    .bind(s.expires_at)
                    .bind(&s.ip)
                    .bind(&s.user_agent)
                    .bind(&s.csrf_token)
                    .bind(epoch)
                    .bind(&s.user_id)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }

            // ─── Reset links ────────────────────────────────────────────

            pub(super) async fn write_reset_link(&self, r: &PasswordReset, from: SignIn<'_>) -> Result<bool, sqlx::Error> {
                let mut tx = self.pool().begin_with($begin).await?;
                // Two links issued at once for one account queue here, so the
                // second voids the first and one of them works.
                let accounts: Vec<&str> = [Some(r.user_id.as_str()), r.issued_by.as_deref()].into_iter().flatten().collect();
                Self::lock_accounts(&mut tx, &accounts).await?;
                if !Self::sign_in_is_live(&mut tx, from).await? {
                    return Ok(false);
                }
                let sql = $sql("DELETE FROM password_resets WHERE user_id = ? AND used_at IS NULL");
                sqlx::query(&sql).bind(&r.user_id).execute(&mut *tx).await?;
                // Only the token's hash is kept.
                let sql = $sql("INSERT INTO password_resets (token, user_id, expires_at, used_at, created_at, issued_by) VALUES (?, ?, ?, ?, ?, ?)");
                sqlx::query(&sql)
                    .bind(token_hash(&r.token))
                    .bind(&r.user_id)
                    .bind(r.expires_at)
                    .bind(r.used_at)
                    .bind(r.created_at)
                    .bind(&r.issued_by)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
                Ok(true)
            }

            pub(super) async fn use_reset_link(&self, token: &str, password_hash: &str, mode: crate::config::Mode) -> Result<ResetConfirm, sqlx::Error> {
                let hash = token_hash(token);
                let mut tx = self.pool().begin_with($begin).await?;
                let sql = $sql("SELECT user_id FROM password_resets WHERE token = ? AND used_at IS NULL");
                let Some(user_id) = sqlx::query_scalar::<_, String>(&sql).bind(&hash).fetch_optional(&mut *tx).await? else {
                    return Ok(ResetConfirm::Unusable);
                };
                Self::lock_accounts(&mut tx, &[&user_id]).await?;
                let sql = $sql("SELECT is_active FROM users WHERE id = ?");
                let Some(active) = sqlx::query_scalar::<_, bool>(&sql).bind(&user_id).fetch_optional(&mut *tx).await? else {
                    return Ok(ResetConfirm::Unusable);
                };
                // Used up once, and only before it expires. Returning before
                // the commit undoes it.
                let sql = $sql(concat!(
                    "UPDATE password_resets SET used_at = ",
                    $now,
                    " WHERE token = ? AND used_at IS NULL AND user_id = ? AND expires_at > ? RETURNING issued_by"
                ));
                let claimed: Option<(Option<String>,)> = sqlx::query_as(&sql).bind(&hash).bind(&user_id).bind(Utc::now()).fetch_optional(&mut *tx).await?;
                let Some((issued_by,)) = claimed else { return Ok(ResetConfirm::Unusable) };
                // Whoever issued the link may still issue it, now. The master
                // key's links name no issuer.
                if let Some(issuer) = issued_by {
                    let sql = $sql("SELECT is_active FROM users WHERE id = ?");
                    let issuer_active = sqlx::query_scalar::<_, bool>(&sql).bind(&issuer).fetch_optional(&mut *tx).await?;
                    let sql = $sql("SELECT org_id, role FROM organization_members WHERE user_id = ?");
                    let issuer_roles = roles_of(sqlx::query_as(&sql).bind(&issuer).fetch_all(&mut *tx).await?);
                    let account_roles = roles_of(sqlx::query_as(&sql).bind(&user_id).fetch_all(&mut *tx).await?);
                    let default_org = crate::api::middleware::DEFAULT_ORG_ID;
                    if !issuer_may_still_issue(issuer_active == Some(true), &issuer_roles, &account_roles, active, mode, default_org) {
                        return Ok(ResetConfirm::IssuerRevoked);
                    }
                }
                // A deactivated account is reactivated: its deactivation
                // deleted the links issued before it, so this one came from
                // someone who may reactivate it.
                let sql = $sql(concat!("UPDATE users SET password_hash = ?, is_active = ?, updated_at = ", $now, " WHERE id = ?"));
                sqlx::query(&sql).bind(password_hash).bind(true).bind(&user_id).execute(&mut *tx).await?;
                // Whoever held the old password, or a session, an app or a code
                // it signed in, is out, and so are the invitations they may
                // have sent. A failure leaves the link usable.
                Self::end_sign_ins(&mut tx, &user_id, None).await?;
                let revoked_invitations = Self::delete_pending_invitations(&mut tx, None, None, Some(&user_id)).await?;
                tx.commit().await?;
                Ok(ResetConfirm::Done { user_id, reactivated: !active, revoked_invitations })
            }

            // ─── Invitations ────────────────────────────────────────────

            /// Deletes the pending invitations, in `org_id` or every org, that
            /// go to `email` or that `invited_by` sent, and returns them for
            /// the audit log.
            async fn delete_pending_invitations(
                conn: &mut crate::db::Held<$db>,
                org_id: Option<&str>,
                email: Option<&str>,
                invited_by: Option<&str>,
            ) -> Result<Vec<Invitation>, sqlx::Error> {
                let sql = $sql(&format!(
                    "DELETE FROM invitations WHERE used_at IS NULL AND (CAST(? AS TEXT) IS NULL OR org_id = ?) AND (email = ? OR invited_by = ?) \
                     RETURNING {INVITATION_COLS}"
                ));
                let rows: Vec<InvitationRow> = sqlx::query_as(&sql).bind(org_id).bind(org_id).bind(email).bind(invited_by).fetch_all(conn).await?;
                Ok(rows.into_iter().map(invitation_from_row).collect())
            }

            pub(super) async fn use_invitation(&self, token: &str, new_user: Option<&User>, user_id: &str) -> Result<Accepted, sqlx::Error> {
                let mut tx = self.pool().begin_with($begin).await?;
                if new_user.is_none() {
                    Self::lock_accounts(&mut tx, &[user_id]).await?;
                }
                // Consumed first: a revoke or another acceptance waits on the
                // row and then finds it consumed, or ran before and left
                // nothing. Returning before the commit undoes it.
                let sql = $sql(&format!(
                    "UPDATE invitations SET used_at = {} WHERE (token_hash = ? OR (token_hash IS NULL AND token = ?)) AND used_at IS NULL RETURNING {INVITATION_COLS}",
                    $now
                ));
                let row: Option<InvitationRow> = sqlx::query_as(&sql).bind(token_hash(token)).bind(token).fetch_optional(&mut *tx).await?;
                let Some(invitation) = row.map(invitation_from_row) else { return Ok(Accepted::Unusable) };
                if invitation.expires_at <= Utc::now() {
                    return Ok(Accepted::Expired);
                }
                // Whoever sent it may still send it: an active member whose
                // role there may act on the invited one. The master key's
                // invitations name no sender.
                if let Some(sender) = invitation.invited_by.as_deref() {
                    let sql = $sql(
                        "SELECT m.role FROM organization_members m JOIN users u ON u.id = m.user_id WHERE m.org_id = ? AND m.user_id = ? AND u.is_active",
                    );
                    let role: Option<String> = sqlx::query_scalar(&sql).bind(&invitation.org_id).bind(sender).fetch_optional(&mut *tx).await?;
                    if !role.as_deref().and_then(Role::parse).is_some_and(|theirs| may_act_on(theirs, invitation.role)) {
                        return Ok(Accepted::SenderRevoked);
                    }
                }
                match new_user {
                    Some(user) => <$ty>::insert_user(&mut *tx, user).await?,
                    None => {
                        let sql = $sql("SELECT is_active FROM users WHERE id = ?");
                        if sqlx::query_scalar::<_, bool>(&sql).bind(user_id).fetch_optional(&mut *tx).await? != Some(true) {
                            return Ok(Accepted::AccountInactive);
                        }
                    }
                }
                let sql = $sql(concat!(
                    "INSERT INTO organization_members (org_id, user_id, role, created_at) VALUES (?, ?, ?, ",
                    $now,
                    ") ON CONFLICT (org_id, user_id) DO NOTHING"
                ));
                sqlx::query(&sql).bind(&invitation.org_id).bind(user_id).bind(invitation.role.as_str()).execute(&mut *tx).await?;
                tx.commit().await?;
                Ok(Accepted::Joined)
            }

            // ─── An org's model pool ────────────────────────────────────

            pub(super) async fn write_model_pool(&self, org_id: &str, pool: &OrgAllowedModels) -> Result<(), sqlx::Error> {
                let mut tx = self.pool().begin_with($begin).await?;
                let sql = $sql("UPDATE organizations SET allows_no_model = ? WHERE id = ?");
                sqlx::query(&sql).bind(pool.limits() && pool.models.is_empty()).bind(org_id).execute(&mut *tx).await?;
                let sql = $sql("DELETE FROM org_allowed_models WHERE org_id = ?");
                sqlx::query(&sql).bind(org_id).execute(&mut *tx).await?;
                let sql = $sql("INSERT INTO org_allowed_models (org_id, model_id) VALUES (?, ?) ON CONFLICT DO NOTHING");
                for model in &pool.models {
                    sqlx::query(&sql).bind(org_id).bind(model).execute(&mut *tx).await?;
                }
                tx.commit().await
            }
        }
    };
}

account_writes!(SqliteDatabase, sqlx::Sqlite, identity_sql, begin: "BEGIN IMMEDIATE", lock: "", skip: "", now: "datetime('now')");
account_writes!(PostgresDatabase, sqlx::Postgres, pg_sql, begin: "BEGIN", lock: " FOR NO KEY UPDATE", skip: " FOR UPDATE SKIP LOCKED", now: "NOW()");
