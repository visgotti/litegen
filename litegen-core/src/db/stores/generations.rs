//! Generations, for both databases.

use super::*;

macro_rules! generation_store {
    ($store:ty, now: $now:literal, unasked: $unasked:expr) => {
        #[async_trait]
        impl GenerationStore for $store {
            // ─── Generations ────────────────────────────────────────────────────────────

            async fn insert_generation(
                &self,
                id: &str,
                key_id: Option<&Uuid>,
                model: &str,
                provider: &str,
                media_type: &str,
                provider_job_id: Option<&str>,
                cost_usd: f64,
                org_id: Option<&str>,
                app_id: Option<&str>,
            ) -> Result<(), sqlx::Error> {
                sqlx::query(
                    concat!(r#"
                    INSERT INTO generations
                        (id, key_id, model, provider, media_type, status, progress,
                         provider_job_id, cost_usd, org_id, app_id, created_at)
                    VALUES ($1, $2, $3, $4, $5, 'pending', 0, $6, $7, COALESCE($8, $9), COALESCE($10, $11), "#, $now, r#")
                    "#),
                )
                .bind(id)
                .bind(key_id.map(|u| u.to_string()))
                .bind(model)
                .bind(provider)
                .bind(media_type)
                .bind(provider_job_id)
                .bind(cost_usd)
                .bind(org_id)
                .bind(crate::api::middleware::DEFAULT_ORG_ID)
                .bind(app_id)
                .bind(crate::api::middleware::DEFAULT_APP_ID)
                .execute(self.pool())
                .await?;
                Ok(())
            }

            async fn update_generation_status(
                &self,
                id: &str,
                status: &str,
                progress: i32,
                result_url: Option<&str>,
                error: Option<&str>,
                completed_at: Option<chrono::DateTime<chrono::Utc>>,
            ) -> Result<(), sqlx::Error> {
                sqlx::query(
                    r#"
                    UPDATE generations
                    SET status = $1, progress = $2, result_url = $3,
                        error_message = $4, completed_at = $5
                    WHERE id = $6
                    "#,
                )
                .bind(status)
                .bind(progress)
                .bind(result_url)
                .bind(error.map(storable))
                .bind(completed_at)
                .bind(id)
                .execute(self.pool())
                .await?;
                Ok(())
            }

            async fn update_generation_metadata(
                &self,
                id: &str,
                metadata: &serde_json::Value,
            ) -> Result<(), sqlx::Error> {
                sqlx::query("UPDATE generations SET metadata = $1 WHERE id = $2")
                    .bind(serde_json::to_string(metadata).unwrap_or_else(|_| "null".into()))
                    .bind(id)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }

            async fn lease_generation_work(&self, id: &str, work: &str, claimant: &str, ttl: chrono::Duration) -> Result<bool, sqlx::Error> {
                <$store>::lease_generation_work(self, id, work, claimant, ttl).await
            }

            async fn release_generation_work(&self, id: &str, work: &str, claimant: &str) -> Result<(), sqlx::Error> {
                <$store>::release_generation_work(self, id, work, claimant).await
            }

            async fn update_generation_if_active(
                &self,
                id: &str,
                status: &str,
                progress: i32,
                result_url: Option<&str>,
                error: Option<&str>,
                completed_at: Option<chrono::DateTime<chrono::Utc>>,
                metadata: Option<&serde_json::Value>,
            ) -> Result<crate::db::GenerationWrite, sqlx::Error> {
                <$store>::update_generation_if_active(self, id, status, progress, result_url, error, completed_at, metadata).await
            }

            async fn get_generation(&self, id: &str) -> Result<Option<Generation>, sqlx::Error> {
                let sql = format!("SELECT {} FROM generations WHERE id = $1", GENERATION_COLS);
                let row = sqlx::query_as::<_, GenerationRow>(&sql)
                    .bind(id)
                    .fetch_optional(self.pool())
                    .await?;
                Ok(row.map(generation_from_row))
            }

            async fn generation_owner(&self, id: &str) -> Result<Option<crate::access::present::FileOwner>, sqlx::Error> {
                let row: Option<(String, Option<String>, Option<String>, Option<String>)> =
                    sqlx::query_as("SELECT id, key_id, app_id, org_id FROM generations WHERE id = $1").bind(id).fetch_optional(self.pool()).await?;
                Ok(row.map(|(generation_id, key_id, app_id, org_id)| crate::access::present::FileOwner {
                    generation_id,
                    key_id: key_id.and_then(|id| Uuid::parse_str(&id).ok()),
                    app_id,
                    org_id,
                }))
            }

            async fn generation_without_request(&self, id: &str) -> Result<Option<Generation>, sqlx::Error> {
                let sql = format!("SELECT {} FROM generations WHERE id = $1", unasked_generation_cols($unasked));
                let row = sqlx::query_as::<_, GenerationRow>(&sql).bind(id).fetch_optional(self.pool()).await?;
                Ok(row.map(unasked_from_row))
            }

            async fn list_active_generations(&self, limit: u32) -> Result<Vec<Generation>, sqlx::Error> {
                let sql = format!(
                    "SELECT {} FROM generations WHERE status IN ('pending', 'processing') \
                     ORDER BY created_at ASC LIMIT $1",
                    GENERATION_COLS
                );
                let rows = sqlx::query_as::<_, GenerationRow>(&sql)
                    .bind(limit as i64)
                    .fetch_all(self.pool())
                    .await?;
                Ok(rows.into_iter().map(generation_from_row).collect())
            }

            async fn claim_active_generations(
                &self,
                limit: u32,
                claimant: &str,
                hold: chrono::Duration,
                pass_over: &crate::db::PassOver,
            ) -> Result<Vec<Generation>, sqlx::Error> {
                <$store>::claim_active_generations(self, limit, claimant, hold, pass_over).await
            }

            async fn release_poll_claims(&self, claimant: &str) -> Result<u64, sqlx::Error> {
                // Only active rows: a claim is never cleared when its row turns
                // terminal, so without the status clause every finished row this
                // process ever polled would be rewritten and counted, after a
                // sequential scan. With it Postgres can use `idx_generations_status`.
                let freed = sqlx::query(
                    "UPDATE generations SET poll_claimed_by = NULL, poll_claimed_until = NULL \
                     WHERE poll_claimed_by = $1 AND status IN ('pending', 'processing')",
                )
                    .bind(claimant)
                    .execute(self.pool())
                    .await?;
                Ok(freed.rows_affected())
            }

            async fn renew_poll_claims(&self, claimant: &str, ids: &[String], hold: chrono::Duration) -> Result<u64, sqlx::Error> {
                <$store>::renew_poll_claims(self, claimant, ids, hold).await
            }

            async fn note_poll_skip_warning(&self, id: &str, mark: i64) -> Result<bool, sqlx::Error> {
                // One guarded statement: of pollers racing at one mark, the row lock
                // lets one change it; the others see the mark and change nothing.
                let noted = sqlx::query(
                    "UPDATE generations SET poll_skip_warned_mark = $2 \
                     WHERE id = $1 AND status IN ('pending', 'processing') \
                       AND (poll_skip_warned_mark IS NULL OR poll_skip_warned_mark < $2)",
                )
                    .bind(id)
                    .bind(mark)
                    .execute(self.pool())
                    .await?;
                Ok(noted.rows_affected() > 0)
            }

            async fn clock_now(&self) -> Result<chrono::DateTime<chrono::Utc>, sqlx::Error> {
                <$store>::clock_now(self).await
            }

            // ─── Tenant-scoped reads ────────────────────────────────────────────

            async fn list_active_generations_for_tenant(&self, org_id: &str, app_id: Option<&str>) -> Result<Vec<Generation>, sqlx::Error> {
                <$store>::list_active_generations_for_tenant(self, org_id, app_id).await
            }

            async fn list_generations_page(
                &self,
                org_id: &str,
                app_id: Option<&str>,
                filter: &crate::db::GenerationFilter<'_>,
                page: u32,
                per_page: u32,
            ) -> Result<(Vec<crate::db::GenerationText>, u64), sqlx::Error> {
                self.generations_page(org_id, app_id, filter, page, per_page).await
            }

            async fn listed_generations(&self, ids: &[String]) -> Result<Vec<crate::db::GenerationText>, sqlx::Error> {
                self.generations_named(ids).await
            }

            async fn generation_made_by(&self, id: &str, user_id: &str) -> Result<bool, sqlx::Error> {
                self.generation_is_by(id, user_id).await
            }
        }
    };
}

generation_store!(SqliteDatabase, now: "datetime('now')", unasked: SQLITE_UNASKED);
generation_store!(PostgresDatabase, now: "NOW()", unasked: PG_UNASKED);
