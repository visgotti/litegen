//! Stored files, for both databases.

use super::*;

/// `text`, a generation's metadata or a whole generation as JSON, without what was asked for (`request`). `None` when there is
/// nothing of it in there.
fn without_request(text: &str) -> Option<String> {
    let mut json: serde_json::Value = serde_json::from_str(text).ok()?;
    let own = json.as_object_mut()?.remove("request").is_some();
    let within = json.get_mut("metadata").and_then(|m| m.as_object_mut()).is_some_and(|m| m.remove("request").is_some());
    (own || within).then(|| json.to_string())
}

macro_rules! file_store {
    ($store:ty, now: $now:literal, files: $files:ident, before: $before:literal, ended: $ended:literal) => {
        #[async_trait]
        impl FileStore for $store {
            // ─── A deleted org's or app's files (migration 031) ──────────────────

            async fn claim_tenant_file_deletions(
                &self,
                of: Option<(&str, &str)>,
                limit: u32,
                hold: chrono::Duration,
            ) -> Result<Vec<crate::db::TenantFileDeletion>, sqlx::Error> {
                <$store>::claim_tenant_file_deletions(self, of, limit, hold).await
            }

            async fn finish_tenant_file_deletion(&self, id: i64) -> Result<bool, sqlx::Error> {
                let done = sqlx::query("DELETE FROM tenant_file_deletions WHERE id = $1").bind(id).execute(self.pool()).await?;
                Ok(done.rows_affected() > 0)
            }

            async fn retry_tenant_file_deletion(&self, id: i64, attempts: i32, after: chrono::Duration, error: &str) -> Result<bool, sqlx::Error> {
                <$store>::retry_tenant_file_deletion(self, id, attempts, after, error).await
            }

            async fn record_tenant_file_deletions(
                &self,
                scope: &str,
                tenant_id: &str,
                generation_id: &str,
                files: &[KeptFile],
                after: chrono::Duration,
            ) -> Result<Vec<crate::db::TenantFileDeletion>, sqlx::Error> {
                <$store>::record_tenant_file_deletions(self, scope, tenant_id, generation_id, files, after).await
            }

            async fn reserve_upload(
                &self,
                scope: &str,
                tenant_id: &str,
                upload_id: &str,
                file: &KeptFile,
                size: i64,
                keep: chrono::Duration,
                cap: i64,
            ) -> Result<UploadReservation, sqlx::Error> {
                <$store>::reserve_upload(self, scope, tenant_id, upload_id, file, size, keep, cap).await
            }

            async fn settle_upload(&self, id: i64, size: i64) -> Result<bool, sqlx::Error> {
                <$store>::settle_upload(self, id, size).await
            }

            async fn forget_request_rows(&self, generation_id: Option<&str>, request_id: &str) -> Result<(), sqlx::Error> {
                let mut tx = self.pool().begin().await?;
                sqlx::query("DELETE FROM request_artifacts WHERE request_id = $1").bind(request_id).execute(&mut *tx).await?;
                let mut jobs = Vec::new();
                if let Some(generation_id) = generation_id {
                    jobs = Self::cancel_jobs(&mut tx, "id = $1", &[generation_id]).await?;
                    sqlx::query("DELETE FROM generations WHERE id = $1").bind(generation_id).execute(&mut *tx).await?;
                }
                Self::delete_log(&mut tx, request_id).await?;
                Self::give_back_jobs(&mut tx, &jobs).await?;
                tx.commit().await
            }

            fn request_rows_reference_their_tenant(&self) -> bool {
                <$store>::request_rows_reference_their_tenant(self)
            }

            async fn upsert_app_storage(&self, input: &AppStorageUpsert) -> Result<(), sqlx::Error> {
                sqlx::query(
                    concat!("INSERT INTO app_storage_credentials \
                        (app_id, backend, bucket_name, region, endpoint_url, custom_public_url, \
                         path_prefix, access_key_id_hint, secret_ciphertext, secret_nonce, \
                         credential_mode, role_arn, fallback_to_litegen_store, \
                         created_at, updated_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, ", $now, ", ", $now, ") \
                     ON CONFLICT (app_id) DO UPDATE SET \
                        backend = EXCLUDED.backend, \
                        bucket_name = EXCLUDED.bucket_name, \
                        region = EXCLUDED.region, \
                        endpoint_url = EXCLUDED.endpoint_url, \
                        custom_public_url = EXCLUDED.custom_public_url, \
                        path_prefix = EXCLUDED.path_prefix, \
                        access_key_id_hint = EXCLUDED.access_key_id_hint, \
                        secret_ciphertext = EXCLUDED.secret_ciphertext, \
                        secret_nonce = EXCLUDED.secret_nonce, \
                        credential_mode = EXCLUDED.credential_mode, \
                        role_arn = EXCLUDED.role_arn, \
                        fallback_to_litegen_store = EXCLUDED.fallback_to_litegen_store, \
                        updated_at = ", $now),
                )
                .bind(&input.app_id)
                .bind(&input.backend)
                .bind(&input.bucket_name)
                .bind(&input.region)
                .bind(&input.endpoint_url)
                .bind(&input.custom_public_url)
                .bind(&input.path_prefix)
                .bind(&input.access_key_id_hint)
                .bind(&input.secret_ciphertext)
                .bind(&input.secret_nonce)
                .bind(&input.credential_mode)
                .bind(&input.role_arn)
                .bind(input.fallback_to_litegen_store)
                .execute(self.pool())
                .await?;
                Ok(())
            }

            async fn get_app_storage(&self, app_id: &str) -> Result<Option<AppStorageRow>, sqlx::Error> {
                let row = sqlx::query_as::<_, AppStorageRow>(
                    "SELECT backend, bucket_name, region, endpoint_url, custom_public_url, \
                            path_prefix, access_key_id_hint, secret_ciphertext, secret_nonce, updated_at, \
                            credential_mode, role_arn, fallback_to_litegen_store \
                     FROM app_storage_credentials WHERE app_id = $1",
                )
                .bind(app_id)
                .fetch_optional(self.pool())
                .await?;
                Ok(row)
            }

            async fn delete_app_storage(&self, app_id: &str) -> Result<bool, sqlx::Error> {
                let result = sqlx::query("DELETE FROM app_storage_credentials WHERE app_id = $1")
                    .bind(app_id)
                    .execute(self.pool())
                    .await?;
                Ok(result.rows_affected() > 0)
            }

            async fn get_app_file_access(&self, app_id: &str) -> Result<Option<crate::types::AppFileAccessRow>, sqlx::Error> {
                sqlx::query_as::<_, crate::types::AppFileAccessRow>(
                    "SELECT app_id, mode, owner_scope, signed_url_ttl_seconds, keep_outputs, retention_days, signed_links, updated_at FROM app_file_access WHERE app_id = $1",
                )
                .bind(app_id)
                .fetch_optional(self.pool())
                .await
            }

            async fn generation_file_access(&self, id: &str) -> Result<Option<crate::db::FileAccess>, sqlx::Error> {
                let sql = format!("SELECT {GENERATION_ACCESS_COLS} FROM generations g LEFT JOIN app_file_access a ON a.app_id = g.app_id WHERE g.id = $1");
                let row = sqlx::query_as::<_, GenerationAccessRow>(&sql).bind(id).fetch_optional(self.pool()).await?;
                Ok(row.map(generation_access_from_row))
            }

            async fn put_app_file_access(&self, input: &crate::types::AppFileAccessUpsert) -> Result<(), sqlx::Error> {
                sqlx::query(
                    concat!("INSERT INTO app_file_access (app_id, mode, owner_scope, signed_url_ttl_seconds, keep_outputs, retention_days, signed_links, updated_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, ", $now, ") \
                     ON CONFLICT (app_id) DO UPDATE SET \
                        mode = excluded.mode, \
                        owner_scope = excluded.owner_scope, \
                        signed_url_ttl_seconds = excluded.signed_url_ttl_seconds, \
                        keep_outputs = excluded.keep_outputs, \
                        retention_days = excluded.retention_days, \
                        signed_links = excluded.signed_links, \
                        updated_at = ", $now),
                )
                .bind(&input.app_id)
                .bind(&input.mode)
                .bind(&input.owner_scope)
                .bind(input.signed_url_ttl_seconds)
                .bind(input.keep_outputs)
                .bind(input.retention_days)
                .bind(&input.signed_links)
                .execute(self.pool())
                .await?;
                Ok(())
            }

            async fn apps_with_retention(&self) -> Result<Vec<(String, i64)>, sqlx::Error> {
                sqlx::query_as("SELECT app_id, retention_days FROM app_file_access WHERE retention_days IS NOT NULL")
                    .fetch_all(self.pool())
                    .await
            }

            async fn generations_due_for_retention(
                &self,
                app_id: Option<&str>,
                cutoff: chrono::DateTime<chrono::Utc>,
                limit: i64,
            ) -> Result<Vec<crate::db::FilesDue>, sqlx::Error> {
                <$store>::generations_due_for_retention(self, app_id, cutoff, limit).await
            }

            async fn generations_without_a_retention(&self, after: &str, cutoff: chrono::DateTime<chrono::Utc>, limit: i64) -> Result<Vec<crate::db::FilesDue>, sqlx::Error> {
                // Read by a partial index of the rows whose files are kept (migration 063), which the first line is for. Many never
                // leave it: what failed, what kept nothing, what an application keeps in a bucket of its own.
                let sql = format!(
                    concat!("SELECT id, app_id, result_url, {files} AS metadata FROM generations WHERE files_deleted_at IS NULL AND id > $1 \
                     AND ", $ended, " AND ", $before, " \
                     AND (app_id IS NULL OR app_id NOT IN (SELECT app_id FROM app_file_access WHERE retention_days IS NOT NULL)) \
                     ORDER BY id LIMIT $3"),
                    files = $files
                );
                let rows = sqlx::query_as::<_, FilesDueRow>(&sql).bind(after).bind(cutoff).bind(limit).fetch_all(self.pool()).await?;
                Ok(rows.into_iter().map(Into::into).collect())
            }

            async fn files_named_by(&self, ids: &[String]) -> Result<Vec<(String, Vec<KeptFile>)>, sqlx::Error> {
                if ids.is_empty() {
                    return Ok(Vec::new());
                }
                let mut sql = sqlx::QueryBuilder::new(format!("SELECT id, app_id, result_url, {} AS metadata, files_deleted_at IS NOT NULL AS deleted FROM generations WHERE id IN (", $files));
                let mut each = sql.separated(", ");
                for id in ids {
                    each.push_bind(id.as_str());
                }
                sql.push(")");
                let rows: Vec<FilesNamedRow> = sql.build_query_as().fetch_all(self.pool()).await?;
                Ok(rows.into_iter().map(Into::into).collect())
            }

            async fn first_generation_at(&self) -> Result<Option<chrono::DateTime<chrono::Utc>>, sqlx::Error> {
                sqlx::query_scalar("SELECT created_at FROM generations ORDER BY created_at LIMIT 1").fetch_optional(self.pool()).await
            }

            async fn mark_files_deleted(&self, id: &str, at: chrono::DateTime<chrono::Utc>, reason: &str, left: usize) -> Result<(), sqlx::Error> {
                sqlx::query(
                    "UPDATE generations SET files_deleted_at = COALESCE(files_deleted_at, $1), files_deleted_reason = $2, files_left = NULLIF($3, 0) \
                     WHERE id = $4 AND (files_deleted_at IS NULL OR files_deleted_reason = 'local_store')",
                )
                    .bind(at)
                    .bind(reason)
                    .bind(left as i32)
                    .bind(id)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }

            async fn clear_artifact_output(&self, request_id: &str) -> Result<(), sqlx::Error> {
                sqlx::query(
                    "UPDATE request_artifacts SET output_kind = 'deleted', output_value = NULL, output_truncated = FALSE \
                     WHERE request_id = $1 AND output_kind IN ('b64', 'url')",
                )
                .bind(request_id)
                .execute(self.pool())
                .await?;
                Ok(())
            }

            async fn note_files_delete_failed(&self, id: &str) -> Result<(), sqlx::Error> {
                <$store>::note_files_delete_failed(self, id).await
            }

            async fn redact_generation_request(&self, id: &str) -> Result<(), sqlx::Error> {
                // The row's own, and each copy of the generation that its webhook's delivery and attempts sent.
                for (table, column, names) in [("generations", "metadata", "id"), ("webhook_outbox", "payload_json", "generation_id"), ("webhook_deliveries", "payload_json", "generation_id")] {
                    let held: Vec<(String, String)> = sqlx::query_as(&format!("SELECT id, {column} FROM {table} WHERE {names} = $1 AND {column} IS NOT NULL"))
                        .bind(id)
                        .fetch_all(self.pool())
                        .await?;
                    for (row, text) in held {
                        let Some(without) = without_request(&text) else { continue };
                        // Only over what was read: a write in between keeps its own.
                        sqlx::query(&format!("UPDATE {table} SET {column} = $1 WHERE id = $2 AND {column} = $3"))
                            .bind(without)
                            .bind(row)
                            .bind(&text)
                            .execute(self.pool())
                            .await?;
                    }
                }
                sqlx::query("DELETE FROM request_artifacts WHERE request_id = $1").bind(id).execute(self.pool()).await?;
                // The artifacts of the cache hits it answered name it, and carry its
                // prompt and params: the same request.
                sqlx::query("DELETE FROM request_artifacts WHERE output_kind = 'generation' AND output_value = $1")
                    .bind(id)
                    .execute(self.pool())
                    .await?;
                Ok(())
            }

            async fn revoke_links(&self, scope: &str, scope_id: &str, at: chrono::DateTime<chrono::Utc>) -> Result<(), sqlx::Error> {
                <$store>::revoke_links(self, scope, scope_id, at).await
            }

            async fn links_revoked_at(&self, app_id: Option<&str>, generation_id: &str) -> Result<Option<chrono::DateTime<chrono::Utc>>, sqlx::Error> {
                // At most three rows; the latest is taken here rather than by the
                // database, so stored timestamp text is never compared as text.
                let times: Vec<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar("SELECT revoked_at FROM link_revocations WHERE (scope = 'gateway' AND scope_id = '') OR (scope = 'app' AND scope_id = $1) OR (scope = 'generation' AND scope_id = $2)")
                    .bind(app_id.unwrap_or(""))
                    .bind(generation_id)
                    .fetch_all(self.pool())
                    .await?;
                Ok(times.into_iter().max())
            }

            async fn delete_app_file_access(&self, app_id: &str) -> Result<bool, sqlx::Error> {
                let result = sqlx::query("DELETE FROM app_file_access WHERE app_id = $1")
                    .bind(app_id)
                    .execute(self.pool())
                    .await?;
                Ok(result.rows_affected() > 0)
            }
        }
    };
}

// Before a column with a `+` SQLite takes no index of it. It would take the one on the status, and read every generation there is
// for each batch.
file_store!(SqliteDatabase, now: "datetime('now')", files: SQLITE_FILES, before: "julianday(created_at) < julianday($2)", ended: "+status IN ('completed', 'failed', 'cancelled')");
file_store!(PostgresDatabase, now: "NOW()", files: PG_FILES, before: "created_at < $2", ended: "status IN ('completed', 'failed', 'cancelled')");
