use super::*;

/// Resolve the calling app's BYO image store, if configured & usable. Returns
/// `None` (→ caller uses the global store) on any miss or, for a configured-but-
/// broken row, after logging a warning (fail-open — never breaks a generation).
pub(super) async fn resolve_app_image_store(
    state: &AppState,
    key_ctx: &Option<KeyContext>,
) -> Option<std::sync::Arc<dyn crate::proxy::storage::ImageStore>> {
    let app_id = key_ctx.as_ref().and_then(|c| c.app_id.as_deref())?;
    let inline = || Some(std::sync::Arc::new(crate::proxy::storage::LocalStore) as std::sync::Arc<dyn crate::proxy::storage::ImageStore>);
    let tenant = tenant_bucket_of(state);
    match app_bucket(&state.db, state.secrets_key, &state.router.config.aws, tenant, app_id).await {
        AppBucket::None => None,
        AppBucket::Ready { config, fallback, .. } => match bucket_image_store(&config, tenant) {
            Ok(store) => Some(std::sync::Arc::new(store) as std::sync::Arc<dyn crate::proxy::storage::ImageStore>),
            Err(e) => {
                tracing::warn!(app_id, error = %e, "byo storage: build failed");
                if fallback { None } else { inline() }
            }
        },
        // litegen's own S3 image store may stand in...
        AppBucket::Unavailable { reason, fallback: true } => {
            tracing::warn!(app_id, reason = %reason, "byo storage unavailable, using the global store");
            None
        }
        // ...or not: the image goes back inline and nothing is uploaded.
        AppBucket::Unavailable { reason, fallback: false } => {
            tracing::warn!(app_id, reason = %reason, "byo storage unavailable, and the app keeps nothing in litegen's store");
            inline()
        }
    }
}

/// What an app's own bucket is right now.
// Built once per request and matched at once, so the large `Ready` variant
// costs a move, not memory; boxing it would add an allocation.
#[allow(clippy::large_enum_variant)]
pub(crate) enum AppBucket {
    /// It has none: litegen's store holds its files.
    None,
    /// Built from its storage settings (an assumed role's session included).
    Ready { config: crate::config::ImageStorageConfig, prefix: Option<String>, fallback: bool },
    /// Configured but unusable now: a decrypt, build or role failure.
    /// `fallback`: may litegen's own store stand in (`fallback_to_litegen_store`)?
    Unavailable { reason: String, fallback: bool },
}

/// Whose an app's own bucket is, and so how litegen reaches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TenantBucket {
    /// Single-tenant: the operator's own settings, used as written; an
    /// internal store is fine, as with webhooks.
    Operator,
    /// Hosted: a tenant names it (`PUT /v1/apps/{app_id}/storage`) and litegen
    /// sends it signed requests from inside the deployment (SSRF). Its host
    /// must be public (checked at every use), and its requests go out
    /// presigned through the guarded client (`S3Storage::guarded`), so a name
    /// that rebinds after the check still reaches nothing inside.
    Hosted,
    /// Tests only (`storage_access.unchecked_app_storage_hosts`): `Hosted`
    /// without the address check, so wiremock on 127.0.0.1 can stand in. The
    /// guarded client still refuses a *name* that resolves inside.
    HostedUncheckedHosts,
}

impl TenantBucket {
    /// Whether the bucket's host is checked before each use.
    pub(crate) fn checks_hosts(self) -> bool {
        self == Self::Hosted
    }

    /// Whether its requests go through the guarded client.
    pub(crate) fn guarded(self) -> bool {
        self != Self::Operator
    }
}

/// The deployment's [`TenantBucket`]: by its mode, with the tests' switch
/// from `config` when there is one.
pub(crate) fn tenant_bucket(mode: crate::config::Mode, config: Option<&crate::config::AppConfig>) -> TenantBucket {
    match mode {
        crate::config::Mode::SingleTenant => TenantBucket::Operator,
        crate::config::Mode::Hosted if config.is_some_and(|c| c.storage_access.unchecked_app_storage_hosts) => {
            TenantBucket::HostedUncheckedHosts
        }
        crate::config::Mode::Hosted => TenantBucket::Hosted,
    }
}

/// [`tenant_bucket`] for a request's state.
pub(super) fn tenant_bucket_of(state: &AppState) -> TenantBucket {
    tenant_bucket(state.mode, Some(state.router.config.as_ref()))
}

/// The app's bucket as a file store: guarded when it's a tenant's.
fn bucket_storage(config: &crate::config::ImageStorageConfig, tenant: TenantBucket) -> Result<crate::proxy::storage::S3Storage, crate::proxy::storage::ImageStoreError> {
    crate::proxy::storage::S3Storage::from_config(config).map(|s| if tenant.guarded() { s.guarded() } else { s })
}

/// The app's bucket as an image store: guarded when it's a tenant's.
fn bucket_image_store(config: &crate::config::ImageStorageConfig, tenant: TenantBucket) -> Result<crate::proxy::storage::S3Store, crate::proxy::storage::ImageStoreError> {
    crate::proxy::storage::S3Store::from_config(config).map(|s| if tenant.guarded() { s.guarded() } else { s })
}

/// The app's own bucket, as its storage row says: its key pair decrypted, or
/// its role assumed (`credential_mode: assume_role`, docs/storage-access.md).
/// For a tenant's bucket ([`TenantBucket::checks_hosts`]), one whose requests
/// would go inside the deployment is unavailable, whenever its row was saved.
pub(crate) async fn app_bucket(
    db: &std::sync::Arc<dyn crate::db::DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    aws: &crate::config::AwsConfig,
    tenant: TenantBucket,
    app_id: &str,
) -> AppBucket {
    let row = match db.get_app_storage(app_id).await {
        Ok(Some(r)) => r,
        Ok(None) => return AppBucket::None,
        // The row says whether litegen's store may stand in, and it can't be
        // read: nothing goes anywhere until it can. The reason can end up on
        // a reaped generation, so the database's text stays in the log.
        Err(e) => {
            tracing::error!(app_id, error = %e, "the app's storage settings could not be read");
            return AppBucket::Unavailable { reason: "the app's storage settings could not be read".into(), fallback: false };
        }
    };
    let fallback = row.fallback_to_litegen_store.unwrap_or(true);
    let unavailable = |reason: String| AppBucket::Unavailable { reason, fallback };
    // Checked at every use, before a secret is decrypted or a role assumed,
    // so a row saved before the save-time check existed, or a host whose
    // answer has since moved inside the deployment, gets no request.
    if tenant.checks_hosts() {
        match crate::proxy::storage::check_tenant_bucket(&row.bucket_name, &row.region, row.endpoint_url.as_deref()).await {
            // A name that didn't resolve just now isn't a verdict: the guarded
            // client judges every address it connects to anyway, and the
            // request fails on its own if the name stays bad.
            Ok(()) | Err(crate::proxy::storage::TenantBucketError::Lookup(_)) => {}
            Err(why) => return unavailable(format!("the app's bucket may not be used: {why}")),
        }
    }
    let Some(secrets_key) = secrets_key else {
        return unavailable("litegen has no secrets key to read the app's storage settings with".into());
    };
    let (access_key_id, secret_access_key, session_token, credentials_expire_at) = if row.credential_mode.as_deref() == Some("assume_role") {
        let Some(role) = row.role_arn.as_deref() else { return unavailable("the app's storage names no role".into()) };
        let external = crate::proxy::aws_sts::external_id(&secrets_key, app_id);
        match crate::proxy::aws_sts::assumed_credentials(aws, role, &external, &crate::proxy::aws_sts::session_name(app_id)).await {
            Ok(c) => (c.access_key_id, c.secret_access_key, Some(c.session_token), Some(c.expiration)),
            Err(e) => return unavailable(format!("could not assume {role}: {e}")),
        }
    } else {
        #[derive(serde::Deserialize)]
        struct StorageSecret {
            access_key_id: String,
            secret_access_key: String,
        }
        let plaintext = match crate::auth::secrets::decrypt(&secrets_key, &row.secret_ciphertext, &row.secret_nonce) {
            Ok(p) => p,
            Err(e) => return unavailable(format!("the app's storage secret could not be decrypted: {e}")),
        };
        match serde_json::from_slice::<StorageSecret>(&plaintext) {
            Ok(s) => (s.access_key_id, s.secret_access_key, None, None),
            Err(e) => return unavailable(format!("the app's storage secret is corrupt: {e}")),
        }
    };
    AppBucket::Ready {
        config: crate::config::ImageStorageConfig {
            backend: row.backend.clone(),
            path_prefix: row.path_prefix.clone(),
            s3: Some(crate::config::S3StorageConfig {
                bucket_name: row.bucket_name.clone(),
                region: row.region.clone(),
                access_key_id: Some(access_key_id),
                secret_access_key: Some(secret_access_key),
                endpoint_url: row.endpoint_url.clone(),
                custom_public_url: row.custom_public_url.clone(),
                session_token,
                credentials_expire_at,
            }),
            ..Default::default()
        },
        prefix: row.path_prefix.clone(),
        fallback,
    }
}

/// The app's own bucket for reading its files and presenting their links,
/// with its path prefix: `None` when it has none or it can't be reached now
/// (litegen's store is then read). Never fails a request.
pub(crate) async fn resolve_app_model3d_store(
    db: &std::sync::Arc<dyn crate::db::DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    aws: &crate::config::AwsConfig,
    tenant: TenantBucket,
    app_id: &str,
) -> Option<(std::sync::Arc<dyn crate::proxy::storage::ImageStorage>, Option<String>)> {
    match app_bucket(db, secrets_key, aws, tenant, app_id).await {
        AppBucket::None => None,
        AppBucket::Ready { config, prefix, .. } => match bucket_storage(&config, tenant) {
            Ok(store) => Some((std::sync::Arc::new(store), prefix)),
            Err(e) => {
                tracing::warn!(app_id, error = %e, "byo 3d storage: build failed, using global store");
                None
            }
        },
        AppBucket::Unavailable { reason, .. } => {
            tracing::warn!(app_id, reason = %reason, "byo 3d storage unavailable, reading the global store");
            None
        }
    }
}

/// The app's own bucket for reading or deleting its files: `Ok(None)` when it
/// has none, `Err` when it has one that can't be used now, whatever
/// `fallback_to_litegen_store` says. A delete that passed over the bucket
/// would mark files deleted that are still in it, and a read would send the
/// caller to the bucket's own URL.
pub(crate) async fn app_store_for_files(
    db: &std::sync::Arc<dyn crate::db::DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    aws: &crate::config::AwsConfig,
    tenant: TenantBucket,
    app_id: &str,
) -> Result<Option<std::sync::Arc<dyn crate::proxy::storage::ImageStorage>>, String> {
    match app_bucket(db, secrets_key, aws, tenant, app_id).await {
        AppBucket::None => Ok(None),
        AppBucket::Ready { config, .. } => bucket_storage(&config, tenant)
            .map(|store| Some(std::sync::Arc::new(store) as std::sync::Arc<dyn crate::proxy::storage::ImageStorage>))
            .map_err(|e| format!("the app's bucket could not be used: {e}")),
        AppBucket::Unavailable { reason, .. } => Err(reason),
    }
}

/// Where to keep a file of the app: its own bucket; `Ok(None)` for litegen's
/// store (it has none, or its bucket is down and it falls back); `Err` when
/// its bucket is down and it keeps nothing in litegen's store, so the caller
/// waits for the bucket (`fallback_to_litegen_store: false`).
pub(crate) async fn app_store_for_writing(
    db: &std::sync::Arc<dyn crate::db::DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    aws: &crate::config::AwsConfig,
    tenant: TenantBucket,
    app_id: &str,
) -> Result<Option<(std::sync::Arc<dyn crate::proxy::storage::ImageStorage>, Option<String>)>, String> {
    match app_bucket(db, secrets_key, aws, tenant, app_id).await {
        AppBucket::None => Ok(None),
        AppBucket::Ready { config, prefix, fallback } => match bucket_storage(&config, tenant) {
            Ok(store) => Ok(Some((std::sync::Arc::new(store), prefix))),
            Err(e) if fallback => {
                tracing::warn!(app_id, error = %e, "byo storage: build failed, keeping in the global store");
                Ok(None)
            }
            Err(e) => Err(format!("the app's bucket could not be used: {e}")),
        },
        AppBucket::Unavailable { reason, fallback: true } => {
            tracing::warn!(app_id, reason = %reason, "byo storage unavailable, keeping in the global store");
            Ok(None)
        }
        AppBucket::Unavailable { reason, fallback: false } => Err(reason),
    }
}

#[cfg(test)]
mod app_bucket_error_tests {
    use super::*;
    use crate::db::sqlite::SqliteDatabase;

    /// SEC-DBERR: an app's storage row that can't be read makes the bucket
    /// unavailable with a reason that names no database text. The poller
    /// stores that reason as the generation's `error_message` when it reaps
    /// an over-age job, and clients read it back.
    #[tokio::test]
    async fn an_unreadable_storage_row_gives_a_reason_without_the_database_text() {
        let raw = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        sqlx::query("ALTER TABLE app_storage_credentials RENAME TO app_storage_away").execute(raw.pool()).await.unwrap();
        let db: Arc<dyn crate::db::DatabaseStore> = raw;
        match app_bucket(&db, None, &crate::config::AwsConfig::default(), TenantBucket::Operator, "app-1").await {
            AppBucket::Unavailable { reason, fallback } => {
                assert!(!fallback, "an unreadable row lets nothing stand in");
                assert!(!reason.contains("no such table") && !reason.contains("database"), "{reason}");
            }
            _ => panic!("an unreadable storage row must make the bucket unavailable"),
        }
    }
}
