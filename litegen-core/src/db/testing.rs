//! What tests ask of a store beyond what litegen does. Each method goes through the statements that serve requests, so a test
//! that uses one tests those as well; it acts in the deployment's own org and app unless it says otherwise. The lib tests and
//! the integration tests share them. Production never calls this module.

use serde_json::Value;

use super::{Accepted, AuditLogOrg, DatabaseStore, GenerationFilter, GenerationWrite, LoggedRequest, NewApiKey, RequestLogFilter, TenantAuditFilter};
use crate::api::middleware::{DEFAULT_APP_ID, DEFAULT_ORG_ID};
use crate::types::*;

#[async_trait::async_trait]
pub trait TestStore: DatabaseStore {
    #[allow(clippy::too_many_arguments)]
    async fn create_api_key(
        &self,
        name: &str,
        key_hash: &str,
        key_prefix: &str,
        token_quota: Option<f64>,
        rpm_limit: Option<u32>,
        scopes: &str,
        webhook_url: Option<&str>,
    ) -> Result<ApiKey, sqlx::Error> {
        let public_id = uuid::Uuid::new_v4().simple().to_string();
        self.create_api_key_scoped(DEFAULT_ORG_ID, DEFAULT_APP_ID, &public_id, name, key_hash, key_prefix, token_quota, rpm_limit, scopes, webhook_url, None)
            .await
    }

    /// A row of the request log that counts for nobody.
    #[allow(clippy::too_many_arguments)]
    async fn log_request(
        &self,
        id: &str,
        model: &str,
        provider: &str,
        status: &str,
        media_type: &str,
        cost_usd: f64,
        latency_ms: i64,
        error: Option<&str>,
        metadata: Option<&Value>,
        org_id: Option<&str>,
        app_id: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        self.log(&LoggedRequest { id, model, provider, status, media_type, cost_usd, latency_ms, error, metadata, org_id, app_id, ..Default::default() }).await
    }

    /// A key of `org_id`'s own, in `app_id`, with no limits.
    #[allow(clippy::too_many_arguments)]
    async fn create_api_key_scoped(
        &self,
        org_id: &str,
        app_id: &str,
        public_id: &str,
        name: &str,
        key_hash: &str,
        key_prefix: &str,
        token_quota: Option<f64>,
        rpm_limit: Option<u32>,
        scopes: &str,
        webhook_url: Option<&str>,
        expires_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<ApiKey, sqlx::Error> {
        self.make_api_key(&NewApiKey {
            org_id,
            app_id,
            public_id,
            name,
            key_hash,
            key_prefix,
            token_quota,
            rpm_limit,
            scopes,
            webhook_url,
            expires_at,
            owner_user_id: None,
            limits: None,
        })
        .await
    }

    /// Give the key `id` to a person, as rotating it does, with the secret it has.
    async fn set_api_key_owner(&self, id: &uuid::Uuid, owner_user_id: &str) -> Result<(), sqlx::Error> {
        let key = self.get_api_key(id).await?.ok_or(sqlx::Error::RowNotFound)?;
        self.rotate_api_key(id, key.public_id.as_deref().unwrap_or_default(), &key.key_hash, &key.key_prefix, Some(owner_user_id)).await?;
        Ok(())
    }

    /// A page of the request log, newest first, and how many rows there are.
    async fn get_request_logs(&self, page: u32, per_page: u32) -> Result<(Vec<RequestLog>, u64), sqlx::Error> {
        self.get_request_logs_for_tenant_filtered(DEFAULT_ORG_ID, None, &RequestLogFilter::default(), page, per_page).await
    }

    async fn count_generations(&self) -> Result<u64, sqlx::Error> {
        Ok(self.list_generations_page(DEFAULT_ORG_ID, None, &GenerationFilter::default(), 1, 1).await?.1)
    }

    /// End a job in flight as `cancelled`: its row, or `None` when it isn't in flight.
    async fn cancel_generation(&self, id: &str) -> Result<Option<Generation>, sqlx::Error> {
        let Some(g) = self.get_generation(id).await? else { return Ok(None) };
        match self.update_generation_if_active(id, "cancelled", g.progress, None, None, Some(chrono::Utc::now()), None).await? {
            GenerationWrite::Written => self.get_generation(id).await,
            _ => Ok(None),
        }
    }

    /// Merge `patch` into the metadata of a job in flight, and leave the rest of it as it is.
    async fn merge_generation_metadata_if_active(&self, id: &str, patch: &Value) -> Result<GenerationWrite, sqlx::Error> {
        let Some(g) = self.get_generation(id).await? else { return Ok(GenerationWrite::Missing) };
        let status = if g.status == GenerationStatus::Pending { "pending" } else { "processing" };
        self.update_generation_if_active(id, status, g.progress, g.result_url.as_deref(), None, None, Some(patch)).await
    }

    /// Accept the invitation of `token`, for a new account.
    async fn accept_for_a_new_account(&self, token: &str) -> Result<Accepted, sqlx::Error> {
        let now = chrono::Utc::now();
        let user = User {
            id: uuid::Uuid::new_v4().to_string(),
            email: format!("{}@accepts.test", uuid::Uuid::new_v4().simple()),
            password_hash: None,
            role: Role::Member,
            oauth_github_id: None,
            oauth_google_id: None,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            is_active: true,
            sign_in_epoch: 0,
        };
        self.accept_invitation(token, Some(&user), &user.id).await
    }

    /// The audit entries filed under `org`, and those under no org, newest first of each.
    async fn audit_log(&self, org: &str) -> Vec<AuditLogEntry> {
        let mut entries = Vec::new();
        for org in [AuditLogOrg::Org(org), AuditLogOrg::NoOrg] {
            entries.extend(self.list_audit_log_for_tenant_filtered(org, &TenantAuditFilter::default(), 1, 500).await.expect("the audit log").0);
        }
        entries
    }

    /// Those of [`Self::audit_log`] that say `action`, once there are `wanted`: some are written in the background.
    async fn audited(&self, org: &str, action: &str, wanted: usize) -> Vec<AuditLogEntry> {
        for _ in 0..200 {
            let mut entries = self.audit_log(org).await;
            entries.retain(|e| e.action == action);
            if entries.len() >= wanted {
                return entries;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("not {wanted} audit entries of {action}")
    }
}

impl<S: DatabaseStore + ?Sized> TestStore for S {}
