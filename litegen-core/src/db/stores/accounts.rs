//! Accounts, sessions, invitations and members, for both databases.

use super::*;

macro_rules! account_store {
    ($store:ty, now: $now:literal) => {
        #[async_trait]
        impl AccountStore for $store {
            // ─── Users ──────────────────────────────────────────────────────────

            async fn create_user(&self, user: &User) -> Result<(), sqlx::Error> {
                Self::insert_user(self.pool(), user).await
            }

            async fn get_user_by_email(&self, email: &str) -> Result<Option<User>, sqlx::Error> {
                let row = sqlx::query_as::<_, UserRow>(
                    "SELECT id, email, password_hash, role, oauth_github_id, oauth_google_id, \
                     created_at, updated_at, last_login_at, is_active, sign_in_epoch \
                     FROM users WHERE email = $1"
                )
                .bind(email)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.map(user_from_row))
            }

            async fn get_user_by_id(&self, id: &str) -> Result<Option<User>, sqlx::Error> {
                let row = sqlx::query_as::<_, UserRow>(
                    "SELECT id, email, password_hash, role, oauth_github_id, oauth_google_id, \
                     created_at, updated_at, last_login_at, is_active, sign_in_epoch \
                     FROM users WHERE id = $1",
                )
                .bind(id)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.map(user_from_row))
            }

            async fn get_user_by_oauth(&self, provider: &str, oauth_id: &str) -> Result<Option<User>, sqlx::Error> {
                let col = match provider {
                    "github" => "oauth_github_id",
                    "google" => "oauth_google_id",
                    _ => return Ok(None),
                };
                let sql = format!(
                    "SELECT id, email, password_hash, role, oauth_github_id, oauth_google_id, \
                     created_at, updated_at, last_login_at, is_active, sign_in_epoch \
                     FROM users WHERE {} = $1",
                    col
                );
                let row = sqlx::query_as::<_, UserRow>(&sql)
                    .bind(oauth_id)
                    .fetch_optional(self.pool())
                    .await?;
                Ok(row.map(user_from_row))
            }

            async fn update_user(
                &self,
                id: &str,
                role: Option<Role>,
                is_active: Option<bool>,
                password_hash: Option<&str>,
            ) -> Result<Option<User>, sqlx::Error> {
                Ok(self.update_user_with_revoked(id, role, is_active, password_hash, None).await?.map(|(user, _)| user))
            }

            async fn update_account(&self, id: &str, change: AccountChange<'_>, judged: Option<(&str, Option<Role>)>) -> Result<Option<(User, Vec<Invitation>)>, sqlx::Error> {
                self.write_account(id, change, judged).await
            }

            async fn touch_last_login(&self, id: &str) -> Result<(), sqlx::Error> {
                sqlx::query(concat!("UPDATE users SET last_login_at = ", $now, ", updated_at = ", $now, " WHERE id = $1"))
                    .bind(id)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }

            async fn count_users(&self) -> Result<i64, sqlx::Error> {
                let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
                    .fetch_one(self.pool())
                    .await?;
                Ok(row.0)
            }

            async fn create_first_owner(&self, user: &User, org_id: &str) -> Result<bool, sqlx::Error> {
                let mut tx = self.pool().begin().await?;
                // Under READ COMMITTED two first signups would each count no
                // account, so the claim on the one `first_owner` row (migration 034)
                // decides: the second's insert waits for the first's transaction,
                // then conflicts (under a stricter isolation, it fails instead).
                // Returning before the commit rolls everything back.
                let claimed = sqlx::query("INSERT INTO first_owner (id, user_id) VALUES (1, $1) ON CONFLICT (id) DO NOTHING")
                    .bind(&user.id)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                if claimed == 0 {
                    return Ok(false);
                }
                // Accounts made before the claim existed close the signup too.
                let (accounts,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users").fetch_one(&mut *tx).await?;
                if accounts > 0 {
                    return Ok(false);
                }
                Self::insert_user(&mut *tx, user).await?;
                // Migrations 042/043's triggers delete unused reset links here (see 043's header).
                sqlx::query(
                    concat!("INSERT INTO organization_members (org_id, user_id, role, created_at) \
                     VALUES ($1, $2, $3, ", $now, ")"),
                )
                .bind(org_id)
                .bind(&user.id)
                .bind(Role::Owner.as_str())
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                Ok(true)
            }

            async fn list_users(&self, page: u32, per_page: u32) -> Result<(Vec<Listed<User>>, u64), sqlx::Error> {
                let columns = listed(&[
                    Col::As("id, password_hash, role, oauth_github_id, oauth_google_id, created_at, updated_at, last_login_at, is_active, sign_in_epoch"),
                    Col::name("email"),
                ]);
                Ok(page_of_rows!(self.pool(), UserRow => listed_user, columns, "FROM users", "created_at DESC, id DESC", page, per_page))
            }

            async fn owners_of(&self, org_id: &str) -> Result<(Vec<String>, Vec<String>), sqlx::Error> {
                let owner = Role::Owner.as_str();
                let members = "SELECT user_id FROM organization_members WHERE org_id = $1 AND role = $2 ORDER BY user_id";
                let by_membership = sqlx::query_scalar(members).bind(org_id).bind(owner).fetch_all(self.pool()).await?;
                let by_account = sqlx::query_scalar("SELECT id FROM users WHERE role = $1 ORDER BY id").bind(owner).fetch_all(self.pool()).await?;
                Ok((by_membership, by_account))
            }

            async fn link_oauth(&self, user_id: &str, provider: &str, oauth_id: &str) -> Result<(), sqlx::Error> {
                let col = match provider {
                    "github" => "oauth_github_id",
                    "google" => "oauth_google_id",
                    _ => return Ok(()),
                };
                let sql = format!(concat!("UPDATE users SET {} = $1, updated_at = ", $now, " WHERE id = $2"), col);
                sqlx::query(&sql)
                    .bind(oauth_id)
                    .bind(user_id)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }

            async fn disconnect_oauth(&self, user_id: &str, provider: &str, ways: crate::db::SignInWays, asking: &str) -> Result<crate::db::Disconnected, sqlx::Error> {
                self.delete_connection(user_id, provider, ways, asking).await
            }

            // ─── Sessions ───────────────────────────────────────────────────────

            async fn create_session(&self, s: &Session) -> Result<(), sqlx::Error> {
                self.write_session(s, None).await
            }

            async fn create_session_at_epoch(&self, s: &Session, epoch: i64) -> Result<(), sqlx::Error> {
                self.write_session(s, Some(epoch)).await
            }

            async fn sign_in_epoch(&self, user_id: &str) -> Result<Option<i64>, sqlx::Error> {
                sqlx::query_scalar("SELECT sign_in_epoch FROM users WHERE id = $1").bind(user_id).fetch_optional(self.pool()).await
            }

            async fn session_epoch(&self, id: &str) -> Result<Option<i64>, sqlx::Error> {
                sqlx::query_scalar("SELECT sign_in_epoch FROM sessions WHERE id = $1").bind(id).fetch_optional(self.pool()).await
            }

            async fn change_own_account(&self, user_id: &str, password_hash: Option<&str>, email: Option<&str>, verified_hash: &str, keep_session: &str) -> Result<OwnChange, sqlx::Error> {
                self.write_own_account(user_id, password_hash, email, verified_hash, keep_session).await
            }

            async fn get_session(&self, id: &str) -> Result<Option<Session>, sqlx::Error> {
                let row = sqlx::query_as::<_, SessionRow>(
                    "SELECT id, user_id, created_at, expires_at, ip, user_agent, csrf_token \
                     FROM sessions WHERE id = $1"
                )
                .bind(id)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.map(session_from_row))
            }

            async fn get_session_with_user(&self, cookie: &str) -> Result<Option<(Session, Option<User>)>, sqlx::Error> {
                // Found by the cookie's hash, never the cookie itself (migration
                // 044). A session stamped with an epoch the account has moved past (a
                // reset, deactivation or password change committed after its sign-in
                // began) is no session (review round 4, finding 2).
                let sql = format!(
                    "SELECT {SESSION_USER_COLS} FROM sessions s LEFT JOIN users u ON u.id = s.user_id \
                     WHERE s.id = $1 AND (u.id IS NULL OR u.sign_in_epoch = s.sign_in_epoch)"
                );
                let row = sqlx::query_as::<_, SessionUserRow>(&sql).bind(crate::auth::tokens::token_hash(cookie)).fetch_optional(self.pool()).await?;
                Ok(row.map(session_user_from_row))
            }

            async fn delete_session(&self, id: &str) -> Result<(), sqlx::Error> {
                sqlx::query("DELETE FROM sessions WHERE id = $1")
                    .bind(id)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }

            async fn delete_user_sessions(&self, user_id: &str, except_id: Option<&str>) -> Result<u64, sqlx::Error> {
                let result = if let Some(exc) = except_id {
                    sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND id != $2")
                        .bind(user_id)
                        .bind(exc)
                        .execute(self.pool())
                        .await?
                } else {
                    sqlx::query("DELETE FROM sessions WHERE user_id = $1")
                        .bind(user_id)
                        .execute(self.pool())
                        .await?
                };
                Ok(result.rows_affected())
            }

            async fn list_user_sessions(&self, user_id: &str, page: u32, per_page: u32) -> Result<(Vec<Session>, u64), sqlx::Error> {
                let columns = "s.id, s.user_id, s.created_at, s.expires_at, s.ip, s.user_agent, s.csrf_token";
                let of = "FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.user_id = $1 AND s.sign_in_epoch = u.sign_in_epoch AND s.expires_at > $2";
                let now = Utc::now();
                Ok(page_of_rows!(self.pool(), SessionRow => session_from_row, columns, of, "s.created_at DESC, s.id DESC", page, per_page, user_id, now))
            }

            async fn bump_session_expiry(
                &self,
                id: &str,
                new_expires_at: chrono::DateTime<chrono::Utc>,
            ) -> Result<(), sqlx::Error> {
                sqlx::query("UPDATE sessions SET expires_at = $1 WHERE id = $2")
                    .bind(new_expires_at)
                    .bind(id)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }

            // ─── Invitations ────────────────────────────────────────────────────

            async fn create_invitation(&self, inv: &Invitation) -> Result<(), sqlx::Error> {
                self.create_invitation_from(inv, crate::db::SignIn::MasterKey).await.map(|_| ())
            }

            async fn create_invitation_from(&self, inv: &Invitation, from: crate::db::SignIn<'_>) -> Result<bool, sqlx::Error> {
                <$store>::create_invitation_from(self, inv, from).await
            }

            async fn get_invitation(&self, token: &str) -> Result<Option<Invitation>, sqlx::Error> {
                let row = sqlx::query_as::<_, InvitationRow>(
                    "SELECT id, email, role, token, invited_by, org_id, expires_at, used_at, created_at \
                     FROM invitations WHERE token_hash = $1 OR (token_hash IS NULL AND token = $2)"
                )
                .bind(crate::auth::tokens::token_hash(token))
                .bind(token)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.map(invitation_from_row))
            }

            async fn invitation_accepted(&self, org_id: &str, id: &str) -> Result<bool, sqlx::Error> {
                let row: Option<(i32,)> = sqlx::query_as("SELECT 1 FROM invitations WHERE id = $1 AND org_id = $2 AND used_at IS NOT NULL")
                    .bind(id)
                    .bind(org_id)
                    .fetch_optional(self.pool())
                    .await?;
                Ok(row.is_some())
            }

            async fn accept_invitation(&self, token: &str, new_user: Option<&User>, user_id: &str) -> Result<crate::db::Accepted, sqlx::Error> {
                self.use_invitation(token, new_user, user_id).await
            }

            async fn list_unused_invitations(&self, org_id: &str, now: DateTime<Utc>, page: u32, per_page: u32) -> Result<(Vec<Listed<Invitation>>, u64), sqlx::Error> {
                let columns = listed(&[Col::As("id, role, token, invited_by, org_id, expires_at, used_at, created_at"), Col::name("email")]);
                let of = "FROM invitations WHERE org_id = $1 AND used_at IS NULL AND expires_at > $2";
                Ok(page_of_rows!(self.pool(), InvitationRow => listed_invitation, columns, of, "created_at DESC, id DESC", page, per_page, org_id, now))
            }

            async fn revoke_invitation(&self, org_id: &str, id: &str) -> Result<Option<Invitation>, sqlx::Error> {
                let row = sqlx::query_as::<_, InvitationRow>(
                    "DELETE FROM invitations WHERE id = $1 AND org_id = $2 AND used_at IS NULL \
                     RETURNING id, email, role, token, invited_by, org_id, expires_at, used_at, created_at"
                )
                .bind(id)
                .bind(org_id)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.map(invitation_from_row))
            }

            // ─── Password Resets ────────────────────────────────────────────────

            async fn create_password_reset(&self, r: &PasswordReset) -> Result<(), sqlx::Error> {
                self.create_password_reset_from(r, crate::db::SignIn::MasterKey).await.map(|_| ())
            }

            async fn create_password_reset_from(&self, r: &PasswordReset, from: crate::db::SignIn<'_>) -> Result<bool, sqlx::Error> {
                self.write_reset_link(r, from).await
            }

            async fn get_password_reset(&self, token: &str) -> Result<Option<PasswordReset>, sqlx::Error> {
                let row = sqlx::query_as::<_, PasswordResetRow>(
                    "SELECT token, user_id, expires_at, used_at, created_at, issued_by \
                     FROM password_resets WHERE token = $1"
                )
                .bind(crate::auth::tokens::token_hash(token))
                .fetch_optional(self.pool())
                .await?;
                Ok(row.map(password_reset_from_row))
            }

            async fn confirm_password_reset(&self, token: &str, password_hash: &str, mode: crate::config::Mode) -> Result<crate::db::ResetConfirm, sqlx::Error> {
                self.use_reset_link(token, password_hash, mode).await
            }

            async fn mark_password_reset_used(&self, token: &str) -> Result<bool, sqlx::Error> {
                // CAS: only the first caller transitions used_at; concurrent confirms
                // with the same token can't both win (single-use guarantee).
                let res = sqlx::query(
                    concat!("UPDATE password_resets SET used_at = ", $now, " WHERE token = $1 AND used_at IS NULL"),
                )
                .bind(crate::auth::tokens::token_hash(token))
                .execute(self.pool())
                .await?;
                Ok(res.rows_affected() > 0)
            }

            // ─── Password checks ────────────────────────────────────────────────

            async fn record_password_check(&self, check: &PasswordCheck, since: DateTime<Utc>) -> Result<Vec<PasswordCheck>, sqlx::Error> {
                self.write_password_check(check, since).await
            }

            async fn password_check_passed(&self, id: &str) -> Result<(), sqlx::Error> {
                self.mark_password_check_passed(id).await
            }

            async fn forget_password_check(&self, id: &str) -> Result<(), sqlx::Error> {
                self.delete_password_check(id).await
            }

            // ─── Members ────────────────────────────────────────────────────────

            async fn add_org_member(
                &self,
                org_id: &str,
                user_id: &str,
                role: Role,
            ) -> Result<(), sqlx::Error> {
                // Migrations 042/043's triggers delete unused reset links here (see 043's header).
                sqlx::query(
                    concat!("INSERT INTO organization_members (org_id, user_id, role, created_at) \
                     VALUES ($1, $2, $3, ", $now, ")"),
                )
                .bind(org_id)
                .bind(user_id)
                .bind(role.as_str())
                .execute(self.pool())
                .await?;
                Ok(())
            }

            async fn get_membership(
                &self,
                org_id: &str,
                user_id: &str,
            ) -> Result<Option<Role>, sqlx::Error> {
                let row: Option<(String,)> = sqlx::query_as(
                    "SELECT role FROM organization_members WHERE org_id = $1 AND user_id = $2",
                )
                .bind(org_id)
                .bind(user_id)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.and_then(|(r,)| Role::parse(&r)))
            }

            async fn list_org_members(&self, org_id: &str, page: u32, per_page: u32) -> Result<(Vec<Listed<OrganizationMember>>, u64), sqlx::Error> {
                let columns = listed(&[Col::As("m.org_id, m.user_id, m.role, m.created_at"), Col::name("u.email")]);
                let of = "FROM organization_members m JOIN users u ON u.id = m.user_id WHERE m.org_id = $1";
                Ok(page_of_rows!(self.pool(), OrgMemberRow => listed_org_member, columns, of, "m.created_at ASC, m.user_id ASC", page, per_page, org_id))
            }

            async fn change_member_role(&self, org_id: &str, user_id: &str, from: Role, to: Role) -> Result<Option<Vec<Invitation>>, sqlx::Error> {
                self.write_member_role(org_id, user_id, from, to).await
            }

            async fn remove_org_member(&self, org_id: &str, user_id: &str, role: Role) -> Result<Option<Vec<Invitation>>, sqlx::Error> {
                self.delete_member(org_id, user_id, role).await
            }

            async fn transfer_org_owner(&self, org_id: &str, new_owner_user_id: &str) -> Result<bool, sqlx::Error> {
                self.write_ownership(org_id, new_owner_user_id, false).await
            }

            async fn transfer_deployment_owner(&self, org_id: &str, new_owner_user_id: &str) -> Result<bool, sqlx::Error> {
                self.write_ownership(org_id, new_owner_user_id, true).await
            }
        }
    };
}

account_store!(SqliteDatabase, now: "datetime('now')");
account_store!(PostgresDatabase, now: "NOW()");
