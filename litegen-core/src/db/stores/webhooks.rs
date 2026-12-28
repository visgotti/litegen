//! Webhooks and their outbox, for both databases.

use super::*;

macro_rules! webhook_store {
    ($store:ty, now: $now:literal) => {
        #[async_trait]
        impl WebhookStore for $store {
            async fn insert_webhook_delivery(&self, delivery: &WebhookDelivery) -> Result<(), sqlx::Error> {
                sqlx::query(concat!(
                    r#"
                    INSERT INTO webhook_deliveries
                        (id, key_id, generation_id, url, attempt_number, status_code, success,
                         response_body, error_message, payload_json, created_at, delivery_id, org_id, app_id)
                    SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, "#,
                    $now,
                    r#", $11, k.org_id, k.app_id
                    FROM api_keys k WHERE k.id = $2
                    "#
                ))
                .bind(&delivery.id)
                .bind(&delivery.key_id)
                .bind(&delivery.generation_id)
                .bind(&delivery.url)
                .bind(delivery.attempt_number)
                .bind(delivery.status_code)
                .bind(delivery.success as i32)
                .bind(delivery.response_body.as_deref().map(storable))
                .bind(delivery.error_message.as_deref().map(storable))
                .bind(storable(&delivery.payload_json))
                .bind(&delivery.delivery_id)
                .execute(self.pool())
                .await?;
                Ok(())
            }

            async fn webhook_delivery(&self, key_id: &str, id: &str) -> Result<Option<WebhookDelivery>, sqlx::Error> {
                self.webhook_delivery_by_itself(key_id, id).await
            }

            async fn list_webhook_deliveries(&self, key_id: &str, page: u32, per_page: u32) -> Result<(Vec<WebhookDelivery>, i64), sqlx::Error> {
                self.webhook_deliveries_page(key_id, page, per_page).await
            }

            // ─── Webhook outbox (migration 029) ──────────────────────────────────
            // Every time is the database's (`now()`), as the poll claims' are.

            fn keeps_webhook_outbox(&self) -> bool {
                true
            }

            async fn queue_webhook_alert(
                &self,
                id: &str,
                org_id: Option<&str>,
                alert: &crate::db::OutboxAlert,
                after: chrono::Duration,
            ) -> Result<bool, sqlx::Error> {
                <$store>::queue_webhook_alert(self, id, org_id, alert, after).await
            }

            async fn webhook_outbox_of(&self, generation_id: &str) -> Result<Option<crate::db::OutboxRecord>, sqlx::Error> {
                let sql = format!("SELECT {} FROM webhook_outbox WHERE generation_id = $1", WEBHOOK_OUTBOX_COLS);
                let row = sqlx::query_as::<_, WebhookOutboxRow>(&sql).bind(generation_id).fetch_optional(self.pool()).await?;
                Ok(row.map(webhook_outbox_from_row))
            }

            async fn claim_webhook_delivery_of(
                &self,
                generation_id: &str,
                claimant: &str,
                hold: chrono::Duration,
            ) -> Result<Option<crate::db::OutboxDelivery>, sqlx::Error> {
                <$store>::claim_webhook_delivery_of(self, generation_id, claimant, hold).await
            }

            async fn claim_due_webhook_deliveries(
                &self,
                claimant: &str,
                limit: u32,
                per_org: u32,
                hold: chrono::Duration,
            ) -> Result<Vec<crate::db::OutboxDelivery>, sqlx::Error> {
                <$store>::claim_due_webhook_deliveries(self, claimant, limit, per_org, hold).await
            }

            async fn webhook_delivery_due(&self) -> Result<bool, sqlx::Error> {
                <$store>::webhook_delivery_due(self).await
            }

            async fn webhook_answered_for(&self, generation_id: &str) -> Result<bool, sqlx::Error> {
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM webhook_deliveries WHERE generation_id = $1 AND success = 1)")
                    .bind(generation_id)
                    .fetch_one(self.pool())
                    .await
            }

            async fn renew_webhook_claims(&self, claimant: &str, ids: &[String], hold: chrono::Duration) -> Result<u64, sqlx::Error> {
                <$store>::renew_webhook_claims(self, claimant, ids, hold).await
            }

            async fn release_webhook_claims(&self, claimant: &str, keep: &[String]) -> Result<u64, sqlx::Error> {
                <$store>::release_webhook_claims(self, claimant, keep).await
            }

            async fn finish_webhook_attempt(&self, id: &str, claimant: &str, attempt: &crate::db::OutboxAttempt<'_>) -> Result<bool, sqlx::Error> {
                <$store>::finish_webhook_attempt(self, id, claimant, attempt).await
            }

            async fn redeliver_webhook_delivery(
                &self,
                key_id: &str,
                delivery_id: &str,
                cooldown: chrono::Duration,
            ) -> Result<crate::db::Redelivery, sqlx::Error> {
                <$store>::redeliver_webhook_delivery(self, key_id, delivery_id, cooldown).await
            }

            async fn purge_webhook_log(&self, days: u32, limit: u32) -> Result<crate::db::WebhookLogPurged, sqlx::Error> {
                <$store>::purge_webhook_log(self, days, limit).await
            }
        }
    };
}

webhook_store!(SqliteDatabase, now: "datetime('now')");
webhook_store!(PostgresDatabase, now: "NOW()");
