//! The store as a whole, for both databases.

use super::*;

macro_rules! database_store {
    ($store:ty) => {
        #[async_trait]
        impl DatabaseStore for $store {
            fn management(&self) -> Option<&dyn crate::management::store::ManagementStore> {
                Some(self)
            }

            fn mcp_oauth(&self) -> Option<&dyn crate::mcp::oauth::store::McpOAuthStore> {
                Some(self)
            }

            fn reservations(&self) -> Option<&dyn crate::management::reservations::ReservationStore> {
                Some(self)
            }

            async fn record_job(&self, job: &crate::db::NewJob<'_>) -> Result<(), sqlx::Error> {
                self.insert_job(job).await
            }

            async fn end_job(&self, id: &str, end: &crate::db::JobEnd<'_>) -> Result<crate::db::JobEnded, sqlx::Error> {
                self.finish_job(id, end).await
            }

            /// One statement: the key, its maker's `is_active`, the maker's role
            /// in the key's org (`null_org` for a key with none), and whether
            /// that org is suspended.
            async fn lookup_api_key_with_owner(&self, key_hash: &str, null_org: Option<&str>) -> Result<Option<crate::db::FoundKey>, sqlx::Error> {
                let sql = format!(
                    "SELECT {}, u.is_active AS owner_active, m.role AS owner_role, o.suspended_at, o.suspended_reason FROM api_keys k \
                     LEFT JOIN organizations o ON o.id = k.org_id \
                     LEFT JOIN users u ON u.id = k.owner_user_id \
                     LEFT JOIN organization_members m ON m.user_id = k.owner_user_id AND m.org_id = COALESCE(k.org_id, $2) \
                     WHERE k.key_hash = $1 AND k.is_active = TRUE AND k.revoked_at IS NULL",
                    key_cols_of_k()
                );
                let row = sqlx::query_as::<_, ApiKeyOwnerRow>(&sql)
                    .bind(key_hash)
                    .bind(null_org)
                    .fetch_optional(self.pool())
                    .await?;
                Ok(row.map(api_key_owner_from_row))
            }

            fn connections(&self) -> crate::db::PoolUse {
                self.pool().in_use()
            }

            async fn close(&self) {
                self.pool().close().await
            }

            async fn ping(&self) -> Result<(), sqlx::Error> {
                sqlx::query("SELECT 1").execute(self.pool()).await?;
                Ok(())
            }

            // ─── Server secrets ─────────────────────────────────────────────────

            async fn server_secret(&self, name: &str, generate: &(dyn Fn() -> String + Send + Sync)) -> Result<String, sqlx::Error> {
                // The insert keeps the first value ever stored, whoever races for it;
                // the select then reads that value, which is the caller's own only if
                // its insert won.
                sqlx::query("INSERT INTO server_secrets (name, value) VALUES ($1, $2) ON CONFLICT (name) DO NOTHING")
                    .bind(name)
                    .bind(generate())
                    .execute(self.pool())
                    .await?;
                sqlx::query_scalar("SELECT value FROM server_secrets WHERE name = $1")
                    .bind(name)
                    .fetch_one(self.pool())
                    .await
            }

            fn single_writer(&self) -> bool {
                <$store>::single_writer(self)
            }
        }
    };
}

database_store!(SqliteDatabase);
database_store!(PostgresDatabase);
