//! Statistics, for both databases.

use super::*;

macro_rules! stats_store {
    ($store:ty) => {
        #[async_trait]
        impl StatsStore for $store {
            async fn backlog(&self) -> Result<Backlog, sqlx::Error> {
                let now = self.clock_now().await?;
                let since = |then: DateTime<Utc>| (now - then).as_seconds_f64().max(0.0);
                let jobs: Vec<(String, i64, DateTime<Utc>)> = sqlx::query_as(
                    "SELECT media_type, COUNT(*), MIN(created_at) FROM generations WHERE status IN ('pending', 'processing') GROUP BY media_type",
                )
                .fetch_all(self.pool())
                .await?;
                let (webhooks, due): (i64, Option<DateTime<Utc>>) =
                    sqlx::query_as("SELECT COUNT(*), MIN(next_attempt_at) FROM webhook_outbox WHERE status = 'pending'").fetch_one(self.pool()).await?;
                Ok(Backlog {
                    jobs: jobs.into_iter().map(|(media, count, oldest)| JobsUnderWay { media, count, oldest_secs: since(oldest) }).collect(),
                    webhooks,
                    webhooks_overdue_secs: due.map_or(0.0, since),
                })
            }

            async fn recent_requests(&self, minutes: u32) -> Result<Vec<RecentOf>, sqlx::Error> {
                self.requests_since(minutes).await
            }

            async fn get_stats_for_tenant(
                &self,
                org_id: &str,
                app_id: Option<&str>,
                made_by: Option<&str>,
                metadata: &[(String, String)],
                days: u32,
            ) -> Result<ProxyStats, sqlx::Error> {
                self.stats_since(org_id, app_id, made_by, metadata, days).await
            }
        }
    };
}

stats_store!(SqliteDatabase);
stats_store!(PostgresDatabase);
