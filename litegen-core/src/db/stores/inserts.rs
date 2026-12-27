//! The rows that more than one statement inserts, for both databases: through the pool or in a transaction.

use super::*;

macro_rules! inserts {
    ($store:ty, $db:ty, now: $now:literal) => {
        impl $store {
            /// Insert `user` through `executor`: the pool (`create_user`) or the first
            /// signup's transaction (`create_first_owner`).
            pub(crate) async fn insert_user<'e, E: sqlx::Executor<'e, Database = $db>>(executor: E, user: &User) -> Result<(), sqlx::Error> {
                sqlx::query(
                    r#"
                    INSERT INTO users
                        (id, email, password_hash, role, oauth_github_id, oauth_google_id,
                         created_at, updated_at, last_login_at, is_active)
                    VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                    "#,
                )
                .bind(&user.id)
                .bind(&user.email)
                .bind(&user.password_hash)
                .bind(user.role.as_str())
                .bind(&user.oauth_github_id)
                .bind(&user.oauth_google_id)
                .bind(user.created_at)
                .bind(user.updated_at)
                .bind(user.last_login_at)
                .bind(user.is_active)
                .execute(executor)
                .await?;
                Ok(())
            }

            /// Insert `o` through `executor`: the pool (`create_organization`) or a
            /// transaction (`create_org_with_owner`).
            pub(crate) async fn insert_organization<'e, E: sqlx::Executor<'e, Database = $db>>(executor: E, o: &Organization) -> Result<(), sqlx::Error> {
                sqlx::query(
                    "INSERT INTO organizations (id, name, slug, plan, status, created_at, updated_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7)",
                )
                .bind(&o.id)
                .bind(&o.name)
                .bind(&o.slug)
                .bind(&o.plan)
                .bind(&o.status)
                .bind(o.created_at)
                .bind(o.updated_at)
                .execute(executor)
                .await?;
                Ok(())
            }

            /// Insert `a` through `executor`: the pool (`create_application`) or a
            /// transaction (`create_org_with_owner`).
            pub(crate) async fn insert_application<'e, E: sqlx::Executor<'e, Database = $db>>(executor: E, a: &Application) -> Result<(), sqlx::Error> {
                sqlx::query(
                    "INSERT INTO applications (id, org_id, name, slug, status, created_at, updated_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7)",
                )
                .bind(&a.id)
                .bind(&a.org_id)
                .bind(&a.name)
                .bind(&a.slug)
                .bind(&a.status)
                .bind(a.created_at)
                .bind(a.updated_at)
                .execute(executor)
                .await?;
                Ok(())
            }

            /// Insert `request`'s row in the log, through the pool
            /// (`RequestLogStore::log`) or a transaction, in which its tags
            /// follow ([`Self::insert_tags`]).
            pub(crate) async fn insert_logged_request<'e, E: sqlx::Executor<'e, Database = $db>>(executor: E, request: &crate::db::LoggedRequest<'_>) -> Result<(), sqlx::Error> {
                let whose = request.attributed;
                sqlx::query(
                    concat!("INSERT INTO request_logs \
                         (id, model, provider, status, media_type, cost_usd, latency_ms, error, metadata, org_id, app_id, key_id, user_id, end_user, cache_hit, created_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, ", $now, ")"),
                )
                .bind(request.id)
                .bind(request.model)
                .bind(request.provider)
                .bind(request.status)
                .bind(request.media_type)
                .bind(request.cost_usd)
                .bind(request.latency_ms)
                .bind(request.error.map(storable))
                .bind(request.metadata.map(|m| m.to_string()))
                .bind(request.org_id.unwrap_or(crate::api::middleware::DEFAULT_ORG_ID))
                .bind(request.app_id.unwrap_or(crate::api::middleware::DEFAULT_APP_ID))
                .bind(whose.and_then(|w| w.key_id.as_deref()))
                .bind(whose.and_then(|w| w.user_id.as_deref()))
                .bind(whose.and_then(|w| w.end_user.as_deref()))
                .bind(request.cache_hit)
                .execute(executor)
                .await?;
                Ok(())
            }

            /// Insert `tags`, those of request `id`, in the transaction that
            /// writes its row: on Postgres they reference it (migration 037).
            pub(crate) async fn insert_tags<'e, E: sqlx::Executor<'e, Database = $db>>(executor: E, id: &str, tags: &[String]) -> Result<(), sqlx::Error> {
                if tags.is_empty() {
                    return Ok(());
                }
                let mut insert = QueryBuilder::<$db>::new("INSERT INTO request_log_tags (request_id, tag) ");
                insert.push_values(tags, |mut row, tag| {
                    row.push_bind(id).push_bind(tag.as_str());
                });
                insert.push(" ON CONFLICT (request_id, tag) DO NOTHING").build().execute(executor).await?;
                Ok(())
            }

            /// Insert an audit entry, through the pool or a transaction. `org_id` as the
            /// server filed it (`api::audit::audit_org`): NULL is no org.
            pub(crate) async fn insert_audit_entry<'e>(executor: impl sqlx::Executor<'e, Database = $db>, entry: &AuditLogEntry) -> Result<(), sqlx::Error> {
                sqlx::query(
                    concat!("INSERT INTO audit_log \
                         (id, actor_key_id, actor_label, action, target_type, target_id, before_json, after_json, org_id, actor_user_id, created_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, ", $now, ")"),
                )
                .bind(&entry.id)
                .bind(&entry.actor_key_id)
                .bind(&entry.actor_label)
                .bind(&entry.action)
                .bind(&entry.target_type)
                .bind(&entry.target_id)
                .bind(&entry.before_json)
                .bind(&entry.after_json)
                .bind(&entry.org_id)
                .bind(&entry.actor_user_id)
                .execute(executor)
                .await?;
                Ok(())
            }
        }
    };
}

inserts!(SqliteDatabase, sqlx::Sqlite, now: "datetime('now')");
inserts!(PostgresDatabase, sqlx::Postgres, now: "NOW()");
