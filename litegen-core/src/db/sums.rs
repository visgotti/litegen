//! What stays of the log of a deleted application: what its requests add up to (migration 067), and nothing of who asked for
//! what. The spend reports (`management::sql`) and the statistics (`db::lists`) add these sums to what the log still has.

use chrono::{DateTime, Duration, Utc};

use super::{LoggedRequest, PostgresDatabase, SqliteDatabase};
use crate::api::middleware::DEFAULT_ORG_ID;

/// What the requests of one sum have in common.
const ALIKE: &str = "org_id, day, model, provider, media_type, status";

/// The columns of a request that a sum is made of.
pub(super) const SUMMED: &str = "org_id, created_at, model, provider, media_type, status, cost_usd, latency_ms";

/// Whoever has to have a request written asks for it until it stands, and in the sums nobody can tell it from the others. So those that are
/// there are remembered by their ids for a day, among the answered `Idempotency-Key`s, which are deleted by then: in a scope of their own,
/// which no caller's key has (`api::middleware::idempotency::scope_of`).
const ADDED_UP: &str = "request_log_sums";

/// The statement that remembers the requests of `rows`, which a delete puts into the sums on Postgres: the row of one may stand though its
/// answer was lost, and then its application is gone when it is asked for again. That is a moment later, or as soon as the database is
/// back, so it is those of the last hour.
pub(super) fn remember(rows: &str) -> String {
    format!(
        "INSERT INTO idempotency_keys (scope, idem_key, request_hash, state, created_at) \
         SELECT '{ADDED_UP}', id, '', 'completed', now() FROM {rows} WHERE created_at > now() - interval '1 hour' ON CONFLICT DO NOTHING"
    )
}

/// The statement that adds the requests of `rows`, a table or a query with the columns of the log, to the sums. `day` reads
/// the day of one.
///
/// It takes the sums in one order, so that two deletes in one organization wait for each other and never both.
pub(super) fn add_up(rows: &str, day: &str) -> String {
    format!(
        "INSERT INTO request_log_sums AS kept ({ALIKE}, requests, cost_usd, latency_ms) \
         SELECT COALESCE(org_id, '{DEFAULT_ORG_ID}'), {day}, model, provider, media_type, status, COUNT(*), SUM(cost_usd), CAST(SUM(latency_ms) AS BIGINT) \
         FROM {rows} GROUP BY 1, 2, 3, 4, 5, 6 ORDER BY 1, 2, 3, 4, 5, 6 \
         ON CONFLICT ({ALIKE}) DO UPDATE SET \
             requests = kept.requests + excluded.requests, cost_usd = kept.cost_usd + excluded.cost_usd, latency_ms = kept.latency_ms + excluded.latency_ms"
    )
}

/// The first and the last day whose sums count between `from` and `to`. The day is all that is known of when, so a sum counts
/// where its day has its noon: of days, weeks and months that follow each other, wherever on earth they begin, each sum is in one.
pub(crate) fn days(from: Option<DateTime<Utc>>, to: Option<DateTime<Utc>>) -> (Option<String>, Option<String>) {
    let half_a_day = Duration::hours(12);
    let day = |at: DateTime<Utc>| day_of(at);
    (from.map(|from| day(from + half_a_day - Duration::nanoseconds(1))), to.map(|to| day(to - half_a_day)))
}

/// The day of `at`, as a sum has it.
pub(super) fn day_of(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%d").to_string()
}

macro_rules! sums {
    ($store:ty, today: $today:literal) => {
        impl $store {
            /// Add `request` to the sums, which can't have a row: its application was deleted while it ran. Once, however often this is asked
            /// for, and not at all where the delete has done it ([`remember`]).
            pub(super) async fn add_up_one(&self, request: &LoggedRequest<'_>) -> Result<(), sqlx::Error> {
                let now = self.clock_now().await?;
                let mut tx = self.pool().begin().await?;
                let remembered = sqlx::query(
                    "INSERT INTO idempotency_keys (scope, idem_key, request_hash, state, created_at) VALUES ($1, $2, '', 'completed', $3) \
                     ON CONFLICT DO NOTHING",
                )
                .bind(ADDED_UP)
                .bind(request.id)
                .bind(now)
                .execute(&mut *tx)
                .await?;
                if remembered.rows_affected() == 0 {
                    return Ok(());
                }
                let row = "(SELECT CAST($1 AS TEXT) AS org_id, CAST($2 AS TEXT) AS model, CAST($3 AS TEXT) AS provider, CAST($4 AS TEXT) AS media_type, \
                                   CAST($5 AS TEXT) AS status, CAST($6 AS DOUBLE PRECISION) AS cost_usd, CAST($7 AS BIGINT) AS latency_ms) AS one";
                sqlx::query(&add_up(row, $today))
                    .bind(request.org_id)
                    .bind(request.model)
                    .bind(request.provider)
                    .bind(request.media_type)
                    .bind(request.status)
                    .bind(request.cost_usd)
                    .bind(request.latency_ms)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await
            }
        }
    };
}
sums!(SqliteDatabase, today: "strftime('%Y-%m-%d', 'now')");
sums!(PostgresDatabase, today: "to_char(NOW() AT TIME ZONE 'UTC', 'YYYY-MM-DD')");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sum_counts_where_its_day_has_its_noon() {
        let at = |time: &str| Some(time.parse::<DateTime<Utc>>().unwrap());
        for (from, to, first, last) in [
            ("2026-10-01T00:00:00Z", "2026-10-31T23:59:59.999Z", "2026-10-01", "2026-10-31"),
            // October in New York, and in Tokyo.
            ("2026-10-01T04:00:00Z", "2026-11-01T03:59:59Z", "2026-10-01", "2026-10-31"),
            ("2026-09-30T15:00:00Z", "2026-10-31T14:59:59Z", "2026-10-01", "2026-10-31"),
            // What ends at noon has its day, and so has what begins there.
            ("2026-10-01T12:00:00Z", "2026-10-02T12:00:00Z", "2026-10-01", "2026-10-02"),
            ("2026-10-01T12:00:01Z", "2026-10-02T11:59:59Z", "2026-10-02", "2026-10-01"),
        ] {
            assert_eq!(days(at(from), at(to)), (Some(first.to_string()), Some(last.to_string())), "{from} to {to}");
        }
        assert_eq!(days(None, None), (None, None));
    }
}
