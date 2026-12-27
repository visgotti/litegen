//! The audit log, for both databases.

use super::*;

macro_rules! audit_store {
    ($store:ty, $db:ty) => {
        #[async_trait]
        impl AuditStore for $store {
            async fn insert_audit_log(&self, entry: &AuditLogEntry) -> Result<(), sqlx::Error> {
                Self::insert_audit_entry(self.pool(), entry).await
            }

            async fn move_master_key_audit_entries_to_no_org(&self, org_id: &str, actions: &[&str]) -> Result<u64, sqlx::Error> {
                if actions.is_empty() {
                    return Ok(0);
                }
                // The master key's entries: no key, and the label every writer gives it.
                let mut qb = QueryBuilder::<$db>::new(
                    "UPDATE audit_log SET org_id = NULL WHERE actor_key_id IS NULL AND actor_label = 'master-key' AND org_id = ",
                );
                qb.push_bind(org_id.to_string());
                qb.push(" AND action IN (");
                let mut listed = qb.separated(", ");
                for action in actions {
                    listed.push_bind(action.to_string());
                }
                listed.push_unseparated(")");
                Ok(qb.build().execute(self.pool()).await?.rows_affected())
            }

            async fn list_audit_log_for_tenant_filtered(
                &self,
                org: crate::db::AuditLogOrg<'_>,
                filter: &crate::db::TenantAuditFilter<'_>,
                page: u32,
                per_page: u32,
            ) -> Result<(Vec<AuditLogEntry>, u64), sqlx::Error> {
                self.audit_log_page(org, filter, page, per_page).await
            }

            async fn export_audit_log(
                &self,
                org: crate::db::AuditLogOrg<'_>,
                filter: &crate::db::TenantAuditFilter<'_>,
                from: &crate::db::ExportFrom,
                most: u32,
            ) -> Result<crate::db::ExportBatch<AuditLogEntry>, sqlx::Error> {
                self.audit_log_batch(org, filter, from, most).await
            }
        }
    };
}

audit_store!(SqliteDatabase, sqlx::Sqlite);
audit_store!(PostgresDatabase, sqlx::Postgres);
