//! Organizations and their apps, for both databases.

use super::*;

macro_rules! org_store {
    ($store:ty, now: $now:literal) => {
        #[async_trait]
        impl OrgStore for $store {
            // ─── Organizations ──────────────────────────────────────────────────

            async fn create_organization(&self, o: &Organization) -> Result<(), sqlx::Error> {
                Self::insert_organization(self.pool(), o).await
            }

            async fn create_org_with_owner(&self, org: &Organization, app: &Application, owner: crate::db::OrgOwner<'_>, cap_usd: Option<f64>) -> Result<(), sqlx::Error> {
                // One transaction: returning on an error before the commit rolls
                // back whatever was written.
                let mut tx = self.pool().begin().await?;
                if let crate::db::OrgOwner::New(user) = owner {
                    Self::insert_user(&mut *tx, user).await?;
                }
                Self::insert_organization(&mut *tx, org).await?;
                // Migrations 042/043's triggers delete unused reset links here (see 043's header).
                sqlx::query(
                    concat!("INSERT INTO organization_members (org_id, user_id, role, created_at) \
                     VALUES ($1, $2, $3, ", $now, ")"),
                )
                .bind(&org.id)
                .bind(owner.user_id())
                .bind(Role::Owner.as_str())
                .execute(&mut *tx)
                .await?;
                Self::insert_application(&mut *tx, app).await?;
                if let Some(usd) = cap_usd {
                    sqlx::query("INSERT INTO entity_limits (entity_type, entity_id, org_id, max_budget_usd, created_at, updated_at) VALUES ($1, $2, $2, $3, $4, $4)")
                        .bind(crate::management::types::EntityType::OrgCap.as_str())
                        .bind(&org.id)
                        .bind(usd)
                        .bind(org.created_at)
                        .execute(&mut *tx)
                        .await?;
                }
                tx.commit().await
            }

            async fn get_organization(&self, id: &str) -> Result<Option<Organization>, sqlx::Error> {
                let row = sqlx::query_as::<_, OrganizationRow>(
                    "SELECT id, name, slug, plan, status, created_at, updated_at FROM organizations WHERE id = $1",
                )
                .bind(id)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.map(organization_from_row))
            }

            async fn get_org_by_slug(&self, slug: &str) -> Result<Option<Organization>, sqlx::Error> {
                let row = sqlx::query_as::<_, OrganizationRow>(
                    "SELECT id, name, slug, plan, status, created_at, updated_at FROM organizations WHERE slug = $1",
                )
                .bind(slug)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.map(organization_from_row))
            }

            async fn list_orgs_for_user(
                &self,
                user_id: &str,
                org_id: Option<&str>,
                page: u32,
                per_page: u32,
            ) -> Result<(Vec<(Listed<Organization>, Role)>, u64), sqlx::Error> {
                let columns = listed(&[Col::As("o.id, o.plan, o.status, o.created_at, o.updated_at, m.role"), Col::name("o.name"), Col::name("o.slug")]);
                let of = "FROM organizations o JOIN organization_members m ON m.org_id = o.id WHERE m.user_id = $1 AND ($2 IS NULL OR o.id = $2)";
                Ok(page_of_rows!(self.pool(), OrgWithRoleRow => listed_org_with_role, columns, of, "o.created_at ASC, o.id ASC", page, per_page, user_id, org_id))
            }

            async fn names_of(&self, what: Named, ids: &[String], within: Option<&str>) -> Result<Vec<NameOf>, sqlx::Error> {
                self.named(what, ids, within).await
            }

            async fn memberships_of(&self, user_id: &str, most: u32) -> Result<Vec<(String, Role)>, sqlx::Error> {
                let rows: Vec<(String, String)> = sqlx::query_as(
                    "SELECT o.id, m.role FROM organizations o JOIN organization_members m ON m.org_id = o.id \
                     WHERE m.user_id = $1 ORDER BY o.created_at ASC, o.id ASC LIMIT $2",
                )
                .bind(user_id)
                .bind(i64::from(most))
                .fetch_all(self.pool())
                .await?;
                Ok(rows.into_iter().map(|(org, role)| (org, Role::parse(&role).unwrap_or(Role::Viewer))).collect())
            }

            async fn standing(&self, user_id: &str, org_id: Option<&str>) -> Result<Option<Standing>, sqlx::Error> {
                let row: Option<(String, String, Option<DateTime<Utc>>, Option<String>)> = sqlx::query_as(
                    "SELECT o.id, m.role, o.suspended_at, o.suspended_reason FROM organizations o JOIN organization_members m ON m.org_id = o.id \
                     WHERE m.user_id = $1 AND (CAST($2 AS TEXT) IS NULL OR o.id = $2) ORDER BY o.created_at ASC, o.id ASC LIMIT 1",
                )
                .bind(user_id)
                .bind(org_id)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.and_then(|(of, role, at, reason)| {
                    // A role nobody knows is no membership where it was asked for by name, and else reads at most.
                    let role = Role::parse(&role).or(org_id.is_none().then_some(Role::Viewer))?;
                    Some(Standing { org_id: of, role, suspended: suspension(at, reason) })
                }))
            }

            async fn suspend_organization(&self, id: &str, reason: Option<&str>) -> Result<Option<Suspension>, sqlx::Error> {
                sqlx::query(
                    concat!("UPDATE organizations SET status = 'suspended', suspended_at = COALESCE(suspended_at, ", $now, "), suspended_reason = $1, updated_at = ", $now, " WHERE id = $2"),
                )
                .bind(reason)
                .bind(id)
                .execute(self.pool())
                .await?;
                Ok(self.suspensions_of(&[id.to_string()]).await?.remove(id))
            }

            async fn resume_organization(&self, id: &str) -> Result<Option<Suspension>, sqlx::Error> {
                let was = self.suspensions_of(&[id.to_string()]).await?.remove(id);
                sqlx::query(
                    concat!("UPDATE organizations SET status = 'active', suspended_at = NULL, suspended_reason = NULL, updated_at = ", $now, " WHERE id = $1 AND suspended_at IS NOT NULL"),
                )
                .bind(id)
                .execute(self.pool())
                .await?;
                Ok(was)
            }

            async fn suspensions_of(&self, ids: &[String]) -> Result<std::collections::HashMap<String, Suspension>, sqlx::Error> {
                if ids.is_empty() {
                    return Ok(Default::default());
                }
                let mut sql = QueryBuilder::new("SELECT id, suspended_at, suspended_reason FROM organizations WHERE suspended_at IS NOT NULL AND id IN (");
                let mut each = sql.separated(", ");
                for id in ids {
                    each.push_bind(id.as_str());
                }
                sql.push(")");
                let rows: Vec<(String, Option<DateTime<Utc>>, Option<String>)> = sql.build_query_as().fetch_all(self.pool()).await?;
                Ok(rows.into_iter().filter_map(|(id, at, reason)| Some((id, suspension(at, reason)?))).collect())
            }

            async fn update_organization(
                &self,
                id: &str,
                name: Option<&str>,
            ) -> Result<Option<Organization>, sqlx::Error> {
                if let Some(n) = name {
                    let result = sqlx::query(
                        concat!("UPDATE organizations SET name = $1, updated_at = ", $now, " WHERE id = $2"),
                    )
                    .bind(n)
                    .bind(id)
                    .execute(self.pool())
                    .await?;
                    if result.rows_affected() == 0 {
                        return Ok(None);
                    }
                }
                self.get_organization(id).await
            }

            async fn delete_organization(&self, id: &str, entry: Option<&AuditLogEntry>) -> Result<bool, sqlx::Error> {
                <$store>::delete_organization(self, id, entry).await
            }

            // ─── Applications ───────────────────────────────────────────────────

            async fn create_application(&self, a: &Application) -> Result<(), sqlx::Error> {
                Self::insert_application(self.pool(), a).await
            }

            async fn get_application(&self, id: &str) -> Result<Option<Application>, sqlx::Error> {
                let row = sqlx::query_as::<_, ApplicationRow>(
                    "SELECT id, org_id, name, slug, status, created_at, updated_at FROM applications WHERE id = $1",
                )
                .bind(id)
                .fetch_optional(self.pool())
                .await?;
                Ok(row.map(application_from_row))
            }

            async fn list_apps_for_org(&self, org_id: &str, page: u32, per_page: u32) -> Result<(Vec<Listed<Application>>, u64), sqlx::Error> {
                let columns = listed(&[Col::As("id, org_id, status, created_at, updated_at"), Col::name("name"), Col::name("slug")]);
                let of = "FROM applications WHERE org_id = $1";
                Ok(page_of_rows!(self.pool(), ApplicationRow => listed_application, columns, of, "created_at ASC, id ASC", page, per_page, org_id))
            }

            async fn first_app_of(&self, org_id: &str) -> Result<Option<String>, sqlx::Error> {
                let sql = "SELECT id FROM applications WHERE org_id = $1 ORDER BY created_at ASC, id ASC LIMIT 1";
                sqlx::query_scalar(sql).bind(org_id).fetch_optional(self.pool()).await
            }

            async fn app_slugs(&self, org_id: &str, base: &str) -> Result<Vec<String>, sqlx::Error> {
                let sql = "SELECT slug FROM applications WHERE org_id = $1 AND substr(slug, 1, length($2)) = $2";
                sqlx::query_scalar(sql).bind(org_id).bind(base).fetch_all(self.pool()).await
            }

            async fn update_application(
                &self,
                id: &str,
                name: Option<&str>,
            ) -> Result<Option<Application>, sqlx::Error> {
                if let Some(n) = name {
                    let result = sqlx::query(
                        concat!("UPDATE applications SET name = $1, updated_at = ", $now, " WHERE id = $2"),
                    )
                    .bind(n)
                    .bind(id)
                    .execute(self.pool())
                    .await?;
                    if result.rows_affected() == 0 {
                        return Ok(None);
                    }
                }
                self.get_application(id).await
            }

            async fn delete_application(&self, id: &str) -> Result<Option<Vec<String>>, sqlx::Error> {
                <$store>::delete_application(self, id).await
            }

            // ─── Provider Credentials (org-scoped) ─────────────────────────────

            async fn upsert_org_provider_credential(
                &self,
                org_id: &str,
                provider: &str,
                ciphertext: &str,
                nonce: &str,
                display_hint: Option<&str>,
            ) -> Result<(), sqlx::Error> {
                let id = Uuid::new_v4();
                sqlx::query(
                    concat!("INSERT INTO org_provider_credentials \
                        (id, org_id, provider, ciphertext, nonce, display_hint, created_at, updated_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, ", $now, ", ", $now, ") \
                     ON CONFLICT (org_id, provider) DO UPDATE SET \
                        ciphertext = EXCLUDED.ciphertext, \
                        nonce = EXCLUDED.nonce, \
                        display_hint = EXCLUDED.display_hint, \
                        updated_at = ", $now),
                )
                .bind(id.to_string())
                .bind(org_id)
                .bind(provider)
                .bind(ciphertext)
                .bind(nonce)
                .bind(display_hint)
                .execute(self.pool())
                .await?;
                Ok(())
            }

            async fn get_org_provider_credential(
                &self,
                org_id: &str,
                provider: &str,
            ) -> Result<Option<(String, String)>, sqlx::Error> {
                let row: Option<(String, String)> = sqlx::query_as(
                    "SELECT ciphertext, nonce FROM org_provider_credentials WHERE org_id = $1 AND provider = $2",
                )
                .bind(org_id)
                .bind(provider)
                .fetch_optional(self.pool())
                .await?;
                Ok(row)
            }

            async fn list_org_provider_credentials(
                &self,
                org_id: &str,
            ) -> Result<Vec<ProviderCredentialInfo>, sqlx::Error> {
                let rows = sqlx::query_as::<_, ProviderCredentialRow>(
                    "SELECT provider, display_hint, created_at FROM org_provider_credentials \
                     WHERE org_id = $1 ORDER BY provider ASC",
                )
                .bind(org_id)
                .fetch_all(self.pool())
                .await?;
                Ok(rows.into_iter().map(provider_credential_from_row).collect())
            }

            async fn every_org_provider_credential(&self) -> Result<Vec<KeptCredential>, sqlx::Error> {
                sqlx::query_as("SELECT org_id, provider, ciphertext, nonce FROM org_provider_credentials ORDER BY org_id, provider").fetch_all(self.pool()).await
            }

            async fn delete_org_provider_credential(
                &self,
                org_id: &str,
                provider: &str,
            ) -> Result<bool, sqlx::Error> {
                let result =
                    sqlx::query(
                        "DELETE FROM org_provider_credentials WHERE org_id = $1 AND provider = $2",
                    )
                    .bind(org_id)
                    .bind(provider)
                    .execute(self.pool())
                    .await?;
                Ok(result.rows_affected() > 0)
            }

            // ─── Model Allowlists ───────────────────────────────────────────────────────

            async fn models_allowed(&self, org_id: Option<&str>, app_id: Option<&str>) -> Result<(OrgAllowedModels, AppModelAccess), sqlx::Error> {
                // One statement, asked for every generation. A row for each model that either names, or one
                // without a model.
                let rows: Vec<(bool, String, Option<String>)> = sqlx::query_as(
                    "SELECT TRUE, CASE WHEN o.allows_no_model OR m.model_id IS NOT NULL THEN 'select' ELSE 'all' END, m.model_id \
                     FROM organizations o LEFT JOIN org_allowed_models m ON m.org_id = o.id WHERE o.id = $1 \
                     UNION ALL \
                     SELECT FALSE, a.mode, i.model_id \
                     FROM app_model_access a LEFT JOIN app_model_access_ids i ON i.app_id = a.app_id WHERE a.app_id = $2 \
                     ORDER BY 3",
                )
                .bind(org_id)
                .bind(app_id)
                .fetch_all(self.pool())
                .await?;
                let (mut org, mut app) = (OrgAllowedModels::default(), AppModelAccess::default());
                for (of_the_org, mode, model) in rows {
                    let (its_mode, models) = if of_the_org { (&mut org.mode, &mut org.models) } else { (&mut app.mode, &mut app.models) };
                    *its_mode = mode;
                    models.extend(model);
                }
                Ok((org, app))
            }

            async fn set_org_model_pool(&self, org_id: &str, pool: &OrgAllowedModels) -> Result<(), sqlx::Error> {
                self.write_model_pool(org_id, pool).await
            }

            async fn set_app_model_access(
                &self,
                app_id: &str,
                mode: &str,
                models: &[String],
            ) -> Result<(), sqlx::Error> {
                let mut tx = self.pool().begin().await?;
                sqlx::query(
                    "INSERT INTO app_model_access (app_id, mode) VALUES ($1, $2) \
                     ON CONFLICT (app_id) DO UPDATE SET mode = EXCLUDED.mode",
                )
                .bind(app_id)
                .bind(mode)
                .execute(&mut *tx)
                .await?;
                sqlx::query("DELETE FROM app_model_access_ids WHERE app_id = $1")
                    .bind(app_id)
                    .execute(&mut *tx)
                    .await?;
                for model_id in models {
                    sqlx::query("INSERT INTO app_model_access_ids (app_id, model_id) VALUES ($1, $2)")
                        .bind(app_id)
                        .bind(model_id)
                        .execute(&mut *tx)
                        .await?;
                }
                tx.commit().await
            }
        }
    };
}

org_store!(SqliteDatabase, now: "datetime('now')");
org_store!(PostgresDatabase, now: "NOW()");
