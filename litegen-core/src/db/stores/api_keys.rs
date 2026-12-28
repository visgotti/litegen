//! API keys, for both databases.

use super::*;
use crate::management::set_by_others::SetByOthers;
use crate::management::types::EntityType;

macro_rules! api_key_store {
    ($store:ty, now: $now:literal) => {
        #[async_trait]
        impl ApiKeyStore for $store {
            async fn get_api_key(&self, id: &Uuid) -> Result<Option<ApiKey>, sqlx::Error> {
                let sql = format!("SELECT {} FROM api_keys WHERE id = $1", API_KEY_COLS);
                let row = sqlx::query_as::<_, ApiKeyRow>(&sql)
                    .bind(id.to_string())
                    .fetch_optional(self.pool())
                    .await?;
                Ok(row.map(api_key_from_row))
            }

            async fn update_api_key(&self, id: &Uuid, req: &UpdateApiKeyRequest, by: KeyWriter<'_>) -> Result<Option<ApiKey>, KeyRefusal> {
                self.write_key(id, req, by).await
            }

            async fn lookup_api_key_by_hash(&self, key_hash: &str) -> Result<Option<ApiKey>, sqlx::Error> {
                let sql = format!(
                    "SELECT {} FROM api_keys WHERE key_hash = $1 AND is_active = TRUE AND revoked_at IS NULL",
                    API_KEY_COLS
                );
                let row = sqlx::query_as::<_, ApiKeyRow>(&sql)
                    .bind(key_hash)
                    .fetch_optional(self.pool())
                    .await?;
                Ok(row.map(api_key_from_row))
            }

            async fn atomic_charge_tokens(
                &self,
                id: &Uuid,
                cost_usd: f64,
            ) -> Result<f64, sqlx::Error> {
                <$store>::atomic_charge_tokens(self, id, cost_usd).await
            }

            async fn reserve_tokens(&self, id: &Uuid, amount: f64) -> Result<bool, sqlx::Error> {
                let result = sqlx::query(
                    "UPDATE api_keys SET tokens_used = tokens_used + $1 \
                     WHERE id = $2 AND (token_quota IS NULL OR tokens_used + $1 <= token_quota)",
                )
                .bind(amount)
                .bind(id.to_string())
                .execute(self.pool())
                .await?;
                Ok(result.rows_affected() > 0)
            }

            async fn list_api_keys(&self) -> Result<Vec<ApiKey>, sqlx::Error> {
                let sql = format!(
                    "SELECT {} FROM api_keys ORDER BY created_at DESC",
                    API_KEY_COLS
                );
                let rows = sqlx::query_as::<_, ApiKeyRow>(&sql)
                    .fetch_all(self.pool())
                    .await?;
                Ok(rows.into_iter().map(api_key_from_row).collect())
            }

            async fn revoke_api_key(&self, id: &Uuid) -> Result<bool, sqlx::Error> {
                self.write_key_revocation(id).await
            }

            async fn switch_api_key(&self, id: &Uuid, on: bool, by: &str, any: bool) -> Result<Option<crate::db::KeySwitch>, sqlx::Error> {
                self.write_key_switch(id, on, KeyWriter { by, any }).await
            }

            async fn rotate_api_key(
                &self,
                id: &Uuid,
                public_id: &str,
                key_hash: &str,
                key_prefix: &str,
                owner: Option<&str>,
            ) -> Result<Option<ApiKey>, sqlx::Error> {
                let result = sqlx::query(
                    "UPDATE api_keys SET public_id = $1, key_hash = $2, key_prefix = $3, \
                     owner_user_id = COALESCE($4, owner_user_id) WHERE id = $5 AND revoked_at IS NULL",
                )
                .bind(public_id)
                .bind(key_hash)
                .bind(key_prefix)
                .bind(owner)
                .bind(id.to_string())
                .execute(self.pool())
                .await?;
                if result.rows_affected() == 0 {
                    return Ok(None);
                }
                self.get_api_key(id).await
            }

            // ─── API Keys (tenant-scoped) ───────────────────────────────────────

            async fn make_api_key(&self, key: &NewApiKey<'_>) -> Result<ApiKey, sqlx::Error> {
                let id = Uuid::new_v4();
                let mut tx = self.pool().begin().await?;
                sqlx::query(
                    concat!("INSERT INTO api_keys \
                        (id, org_id, app_id, public_id, name, key_hash, key_prefix, is_active, \
                         tokens_used, token_quota, rpm_limit, scopes, webhook_url, expires_at, owner_user_id, set_by_others, created_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, TRUE, 0, $8, $9, $10, $11, $12, $13, $14, ", $now, ")"),
                )
                .bind(id.to_string())
                .bind(key.org_id)
                .bind(key.app_id)
                .bind(key.public_id)
                .bind(key.name)
                .bind(key.key_hash)
                .bind(key.key_prefix)
                .bind(key.token_quota)
                .bind(key.rpm_limit.map(|v| v as i32))
                .bind(key.scopes)
                .bind(key.webhook_url.filter(|url| !url.is_empty()))
                .bind(key.expires_at)
                .bind(key.owner_user_id)
                .bind(SetByOthers::of(key).stored())
                .execute(&mut *tx)
                .await?;
                if let Some((limits, ends)) = key.limits {
                    Self::write_limits(&mut *tx, (EntityType::Key, &id.to_string(), Some(key.org_id)), limits, ends, Utc::now()).await?;
                }
                tx.commit().await?;
                self.get_api_key(&id).await?.ok_or(sqlx::Error::RowNotFound)
            }

            async fn list_api_keys_for_app(&self, app_id: &str, filter: &crate::db::ApiKeyFilter<'_>, page: u32, per_page: u32) -> Result<(Vec<ListedApiKey>, u64), sqlx::Error> {
                self.api_keys_page(app_id, filter, page, per_page).await
            }
        }
    };
}

api_key_store!(SqliteDatabase, now: "datetime('now')");
api_key_store!(PostgresDatabase, now: "NOW()");
