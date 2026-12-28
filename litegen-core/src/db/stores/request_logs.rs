//! The request log, for both databases.

use super::*;

macro_rules! request_log_store {
    ($store:ty) => {
        #[async_trait]
        impl RequestLogStore for $store {
            async fn log(&self, request: &crate::db::LoggedRequest<'_>) -> Result<(), sqlx::Error> {
                let tags = request.attributed.map_or(&[][..], |whose| &whose.tags);
                let written = async {
                    if tags.is_empty() {
                        return Self::insert_logged_request(self.pool(), request).await;
                    }
                    let mut tx = self.pool().begin().await?;
                    Self::insert_logged_request(&mut *tx, request).await?;
                    Self::insert_tags(&mut *tx, request.id, tags).await?;
                    tx.commit().await
                };
                match written.await {
                    // SQLite takes the row, and `forget_request_rows` adds it up.
                    Err(sqlx::Error::Database(e)) if e.is_foreign_key_violation() => match self.add_up_one(request).await {
                        // In the sums nobody can tell it from the others, so asked for again it might be counted twice.
                        Err(e) if crate::db::may_have_landed(&e) => {
                            tracing::warn!(request_id = request.id, cost_usd = request.cost_usd, error = %e, "nobody knows whether a request of a deleted application was added to the sums, so the reports may lack it");
                            Ok(())
                        }
                        added => added,
                    },
                    written => written,
                }
            }

            async fn update_request_log_status(
                &self,
                id: &str,
                status: &str,
                error: Option<&str>,
            ) -> Result<(), sqlx::Error> {
                <$store>::update_request_log_status(self, id, status, error).await
            }

            async fn purge_request_artifacts(&self, before: chrono::DateTime<chrono::Utc>, limit: u32) -> Result<u64, sqlx::Error> {
                <$store>::purge_request_artifacts(self, before, limit).await
            }

            async fn purge_request_logs(&self, before: chrono::DateTime<chrono::Utc>, limit: u32) -> Result<u64, sqlx::Error> {
                <$store>::purge_request_logs(self, before, limit).await
            }

            async fn insert_request_artifact(&self, a: &RequestArtifact) -> Result<(), sqlx::Error> {
                <$store>::insert_request_artifact(self, a).await
            }

            async fn get_request_artifact(&self, request_id: &str) -> Result<Option<RequestArtifact>, sqlx::Error> {
                let row = sqlx::query_as::<_, RequestArtifactRow>(
                    "SELECT request_id, media_type, prompt, negative_prompt, params_json, refs_meta_json, \
                     output_kind, output_value, output_mime, output_truncated, \
                     error_message, created_at, org_id, app_id \
                     FROM request_artifacts WHERE request_id = $1"
                )
                .bind(request_id)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.map(artifact_from_row))
            }

            async fn get_request_logs_for_tenant_filtered(
                &self,
                org_id: &str,
                app_id: Option<&str>,
                filter: &crate::db::RequestLogFilter<'_>,
                page: u32,
                per_page: u32,
            ) -> Result<(Vec<RequestLog>, u64), sqlx::Error> {
                self.request_logs_page(org_id, app_id, filter, page, per_page).await
            }

            async fn export_request_logs(
                &self,
                org_id: &str,
                app_id: Option<&str>,
                filter: &crate::db::RequestLogFilter<'_>,
                from: &crate::db::ExportFrom,
                most: u32,
            ) -> Result<crate::db::ExportBatch<RequestLog>, sqlx::Error> {
                self.request_logs_batch(org_id, app_id, filter, from, most).await
            }

            async fn request_made_by(&self, id: &str, user_id: &str) -> Result<bool, sqlx::Error> {
                self.request_is_by(id, user_id).await
            }
        }
    };
}

request_log_store!(SqliteDatabase);
request_log_store!(PostgresDatabase);
