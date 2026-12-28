//! Idempotency-Key records, for both databases.

use super::*;

macro_rules! idempotency_store {
    ($store:ty) => {
        #[async_trait]
        impl IdempotencyStore for $store {
            async fn idempotency_begin_held(
                &self,
                scope: &str,
                key: &str,
                request_hash: &str,
                held_by: &str,
                lease: chrono::Duration,
            ) -> Result<crate::db::IdempotencyBegin, sqlx::Error> {
                <$store>::idempotency_begin_held(self, scope, key, request_hash, held_by, lease).await
            }

            async fn purge_idempotency_keys(&self, limit: u32) -> Result<u64, sqlx::Error> {
                <$store>::purge_idempotency_keys(self, limit).await
            }

            async fn idempotency_complete_held(&self, scope: &str, key: &str, held_by: &str, response: &crate::db::StoredResponse) -> Result<(), sqlx::Error> {
                // Only the record this request holds: after its lease lapsed, a
                // retry's record has another holder.
                sqlx::query(
                    "UPDATE idempotency_keys SET state = $7, response_status = $1, response_headers = $2, response_body = $3 \
                     WHERE scope = $4 AND idem_key = $5 AND held_by = $6",
                )
                .bind(i32::from(response.status))
                .bind(serde_json::to_string(&response.headers).unwrap_or_else(|_| "[]".into()))
                .bind(&response.body)
                .bind(scope)
                .bind(key)
                .bind(held_by)
                .bind(if response.in_files { IN_FILES } else { "completed" })
                .execute(self.pool())
                .await?;
                Ok(())
            }

            async fn idempotency_release_held(&self, scope: &str, key: &str, held_by: &str) -> Result<(), sqlx::Error> {
                sqlx::query("DELETE FROM idempotency_keys WHERE scope = $1 AND idem_key = $2 AND state = 'in_progress' AND held_by = $3")
                    .bind(scope)
                    .bind(key)
                    .bind(held_by)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }
        }
    };
}

idempotency_store!(SqliteDatabase);
idempotency_store!(PostgresDatabase);
