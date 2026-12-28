//! The URLs litegen hands out for stored files, minted when it answers
//! (`docs/storage-access.md`). Rows keep the URL the file was stored at;
//! every answer and webhook passes it through a [`Presenter`], so a change of
//! mode applies to files made before it, and signed links are fresh on every
//! read.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::{resolve_policy, AccessMode, AccessPolicy, Keeping, OwnerScope, SignedLinks};
use crate::access::signing::LinkSigner;
use crate::api::middleware::{AppState, KeyContext};
use crate::db::DatabaseStore;
use crate::proxy::router::ProxyRouter;
use crate::proxy::storage::ImageStorage;
use crate::store::{kept_files, KeptFile};
use crate::types::{Generation, GenerationAsset, Model3dGenerationResponse, VideoGenerationResponse};

/// Who made a stored file: its generation, and that generation's key, app and org.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileOwner {
    pub generation_id: String,
    pub key_id: Option<Uuid>,
    pub app_id: Option<String>,
    pub org_id: Option<String>,
}

impl FileOwner {
    pub fn of(gen: &Generation) -> Self {
        Self { generation_id: gen.id.clone(), key_id: gen.key_id, app_id: gen.app_id.clone(), org_id: gen.org_id.clone() }
    }

    /// A generation the caller of this request is making.
    pub fn made_by(generation_id: &str, ctx: Option<&KeyContext>) -> Self {
        Self {
            generation_id: generation_id.to_string(),
            key_id: ctx.and_then(|c| c.key_id),
            app_id: ctx.and_then(|c| c.app_id.clone()),
            org_id: ctx.and_then(|c| c.org_id.clone()),
        }
    }
}

/// Whether `viewer` passes the owner check for `owner`'s files.
///
/// The master key (and no auth at all) always does. So does a dashboard
/// session: the route has already held it to its `generation:read` rights.
/// An API key passes when it is the key that made the file (`key`), or of the
/// same app (`app`) or org (`org`).
pub fn in_owner_scope(scope: OwnerScope, viewer: Option<&KeyContext>, owner: &FileOwner) -> bool {
    let Some(ctx) = viewer else { return true };
    if ctx.user.is_some() || crate::api::middleware::is_platform_admin(ctx) {
        return true;
    }
    match scope {
        OwnerScope::Key => ctx.key_id.is_some() && ctx.key_id == owner.key_id,
        OwnerScope::App => ctx.app_id.is_some() && ctx.app_id == owner.app_id,
        OwnerScope::Org => ctx.org_id.is_some() && ctx.org_id == owner.org_id,
    }
}

/// Who an answer is for.
#[derive(Debug, Clone, Copy)]
pub enum Viewer<'a> {
    /// The caller of this request.
    Caller(Option<&'a KeyContext>),
    /// The generation's own key: its webhook.
    Owner,
}

/// How long a page of rows waits, for all of its apps together, until their own
/// buckets can sign the links to their files: AWS may take its time to hand out
/// a role, and a list has one of the few turns there are meanwhile
/// (`middleware::turns`).
const WAIT_FOR_BUCKETS: Duration = Duration::from_secs(2);

/// What presenting needs. Built from the request state, or handed to the
/// poller, which has none.
#[derive(Clone)]
pub struct Presenting {
    pub router: Arc<ProxyRouter>,
    pub db: Arc<dyn DatabaseStore>,
    pub secrets_key: Option<[u8; 32]>,
    /// The deployment's tenancy: in hosted mode an app's own bucket is a
    /// tenant's (`handlers::TenantBucket`).
    pub mode: crate::config::Mode,
}

impl Presenting {
    pub fn of(state: &AppState) -> Self {
        Self { router: state.router.clone(), db: state.db.clone(), secrets_key: state.secrets_key, mode: state.mode }
    }

    /// Whose this deployment's app buckets are.
    pub(crate) fn tenant_bucket(&self) -> crate::api::handlers::TenantBucket {
        crate::api::handlers::tenant_bucket(self.mode, Some(self.router.config.as_ref()))
    }

    /// How `owner`'s files are handed to `viewer`.
    pub async fn presenter(&self, owner: &FileOwner, viewer: Viewer<'_>) -> Presenter {
        self.presenter_cached(owner, viewer, &mut PresenterCache::default()).await
    }

    /// What `app_id` says of its files, read once across the calls that share
    /// `cache`.
    pub async fn policy_cached(&self, app_id: Option<&str>, cache: &mut PresenterCache) -> AccessPolicy {
        self.resolved(app_id, &mut cache.apps).await.policy
    }

    async fn resolved<'c>(&self, app_id: Option<&str>, apps: &'c mut std::collections::HashMap<Option<String>, AppPresenting>) -> &'c mut AppPresenting {
        match apps.entry(app_id.map(str::to_string)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => {
                let policy = resolve_policy(&*self.db, &self.router.config.storage_access, &self.router.overrides().gateway, app_id).await;
                v.insert(AppPresenting { policy, stores: None })
            }
        }
    }

    /// [`presenter`](Self::presenter), with each app's policy and stores
    /// resolved once across the calls that share `cache` (a page of rows).
    pub async fn presenter_cached(&self, owner: &FileOwner, viewer: Viewer<'_>, cache: &mut PresenterCache) -> Presenter {
        let entry = self.resolved(owner.app_id.as_deref(), &mut cache.apps).await;
        let policy = entry.policy;
        let in_scope = match viewer {
            Viewer::Owner => true,
            Viewer::Caller(ctx) => in_owner_scope(policy.owner_scope, ctx, owner),
        };
        // Only a link that the store signs needs the one that holds the file.
        let stores = if policy.mode == AccessMode::Signed && policy.signed_links == SignedLinks::Store && in_scope {
            if entry.stores.is_none() {
                let began = Instant::now();
                entry.stores = Some(self.stores(owner.app_id.as_deref(), WAIT_FOR_BUCKETS.saturating_sub(cache.waited)).await);
                cache.waited += began.elapsed();
            }
            entry.stores.clone().unwrap_or_default()
        } else {
            Vec::new()
        };
        Presenter {
            policy,
            keeping: policy.keeping(&self.router.config.image_storage),
            in_scope,
            stores,
            own: self.router.model3d_store.clone(),
            signer: self.router.link_signer.clone(),
            base_url: self.router.config.server.public_base_url(),
            generation_id: owner.generation_id.clone(),
        }
    }

    /// The stores that sign links to this app's files: its own bucket first,
    /// then litegen's. A bucket that can't be used now signs none, nor does one
    /// that isn't there within `wait`: litegen does ([`Presenter::litegen_link`]).
    async fn stores(&self, app_id: Option<&str>, wait: Duration) -> Vec<Arc<dyn ImageStorage>> {
        let ours = self.router.model3d_store.clone();
        let Some(app) = app_id else { return vec![ours] };
        // On a task of its own: what AWS answers too late for this page is there
        // for the next.
        let (this, app_id) = (self.clone(), app.to_string());
        let opening = tokio::spawn(async move {
            crate::api::handlers::app_store_for_links(&this.db, this.secrets_key, &this.router.config.aws, this.tenant_bucket(), &app_id).await
        });
        let reason = match tokio::time::timeout(wait, opening).await {
            Ok(Ok(Ok(Some(own)))) => return vec![own, ours],
            Ok(Ok(Ok(None))) => return vec![ours],
            Ok(Ok(Err(why))) => why,
            Ok(Err(e)) => e.to_string(),
            Err(_) => format!("it isn't there within the {} seconds that an answer waits for the buckets of its files", WAIT_FOR_BUCKETS.as_secs()),
        };
        tracing::warn!(app_id = app, reason = %reason, "the app's bucket can't be used now, so it signs no links to its files");
        vec![ours]
    }
}

/// What presenting a page of rows resolves once per app.
#[derive(Default)]
pub struct PresenterCache {
    apps: std::collections::HashMap<Option<String>, AppPresenting>,
    /// How long it has waited for their buckets ([`WAIT_FOR_BUCKETS`]).
    waited: Duration,
}

impl PresenterCache {
    /// One that knows what `app_id` says of its files, which its request has read.
    pub fn knowing(app_id: Option<String>, policy: AccessPolicy) -> Self {
        Self { apps: [(app_id, AppPresenting { policy, stores: None })].into(), waited: Duration::ZERO }
    }
}

struct AppPresenting {
    policy: AccessPolicy,
    stores: Option<Vec<Arc<dyn ImageStorage>>>,
}

/// Turns the URLs one generation's files were stored at into the ones handed out, and says until when the files are there.
pub struct Presenter {
    policy: AccessPolicy,
    keeping: Keeping,
    in_scope: bool,
    stores: Vec<Arc<dyn ImageStorage>>,
    /// litegen's own store.
    own: Arc<dyn ImageStorage>,
    signer: Arc<LinkSigner>,
    base_url: String,
    generation_id: String,
}

impl Presenter {
    pub fn policy(&self) -> AccessPolicy {
        self.policy
    }

    /// litegen's file route for the generation's file at `index`.
    pub fn file_route(&self, index: usize) -> String {
        format!("{}/v1/generations/{}/assets/{index}", self.base_url, self.generation_id)
    }

    /// litegen's own signed link to the file at `index`, which works without
    /// credentials until it expires and can be revoked.
    pub fn litegen_link(&self, index: usize) -> (String, DateTime<Utc>) {
        let now = self.signer.now();
        let expires = now + chrono::Duration::from_std(self.policy.ttl).unwrap_or_else(|_| chrono::Duration::hours(1));
        let query = self.signer.file_route_query(&self.generation_id, index, now.timestamp_millis(), expires.timestamp());
        (format!("{}/v1/generations/{}/assets/{index}/signed?{query}", self.base_url, self.generation_id), expires)
    }

    /// [`kept_until`](crate::proxy::retention::kept_until), of this generation's `files`.
    async fn kept_until(&self, made: DateTime<Utc>, files: &[KeptFile]) -> Option<DateTime<Utc>> {
        crate::proxy::retention::kept_until(self.keeping, &*self.own, &self.generation_id, made, files).await
    }

    /// The same of the files that an answer names by the URLs they were stored at. It has the second its generation was `made` in.
    async fn kept_until_at<'u>(&self, made: i64, urls: impl Iterator<Item = &'u String>) -> Option<DateTime<Utc>> {
        let files: Vec<KeptFile> = urls.map(|url| KeptFile { url: url.clone(), place: None }).collect();
        self.kept_until(DateTime::from_timestamp(made, 0)?, &files).await
    }

    /// The same of the files that the row `gen` names, once its job has ended and while they are there.
    pub async fn row_kept_until(&self, gen: &Generation) -> Option<DateTime<Utc>> {
        if !gen.status.is_terminal() || gen.files_deleted_at.is_some() {
            return None;
        }
        self.kept_until(gen.created_at, &kept_files(gen.result_url.as_deref(), gen.metadata.as_ref())).await
    }

    /// The address the file stored at `stored` has now, when it is in
    /// litegen's own store: `server.public_base_url`, or the bucket's CDN, may
    /// have changed since.
    fn todays(&self, stored: &str) -> String {
        self.own.key_of(stored).and_then(|key| self.own.url_of(&key)).unwrap_or_else(|| stored.to_string())
    }

    /// The URL to hand out for the file stored at `stored`, which
    /// `GET /v1/generations/{id}/assets/{index}` streams, and when it stops
    /// working (signed links only).
    ///
    /// - `public`: the stored URL, or in litegen's own store the one the file
    ///   has today.
    /// - `private`, or `signed` for a caller outside the owner scope: the file
    ///   route, which checks who is asking.
    /// - `signed`: a link signed by the store that holds the file, or by
    ///   litegen (`signed_links: litegen`, or a file no store can sign, such as
    ///   a vendor's own file).
    ///
    /// A URL with no index is not one the file route serves, and is handed
    /// out as stored: in a non-public mode the bucket is private and the
    /// asset route refuses it, so it opens nothing.
    pub async fn url(&self, index: Option<usize>, stored: &str) -> (String, Option<DateTime<Utc>>) {
        let route = || index.map_or_else(|| stored.to_string(), |i| self.file_route(i));
        match self.policy.mode {
            AccessMode::Public => (self.todays(stored), None),
            AccessMode::Private => (route(), None),
            AccessMode::Signed if !self.in_scope => (route(), None),
            AccessMode::Signed => {
                if self.policy.signed_links == SignedLinks::Store {
                    for store in &self.stores {
                        if let Some(key) = store.key_of(stored) {
                            if let Some((url, expires)) = store.signed_url(&key, self.policy.ttl, &*self.signer).await {
                                return (url, Some(expires));
                            }
                        }
                    }
                }
                match index {
                    Some(i) => {
                        let (url, expires) = self.litegen_link(i);
                        (url, Some(expires))
                    }
                    None => (stored.to_string(), None),
                }
            }
        }
    }

    /// A generation row as handed out: `metadata.assets[].url` (with
    /// `expires_at` on signed links) and `result_url`, and until when the files
    /// are kept. Each file's index is its position in what
    /// `GET /v1/generations/{id}/assets` lists.
    pub async fn present_row(&self, gen: &mut Generation) {
        // Which files were kept stands in the metadata, and a list leaves out what is large.
        if gen.left_out.iter().any(|name| name == "metadata") {
            if self.keeping != Keeping::UntilDeleted && gen.status.is_terminal() && gen.files_deleted_at.is_none() {
                gen.left_out.push("files_kept_until".into());
                gen.left_out.sort_unstable();
            }
        } else {
            gen.files_kept_until = self.row_kept_until(gen).await;
        }
        let served = crate::api::handlers::generation_assets(gen);
        let index_of = |url: &str| served.iter().position(|a| a.url == url);
        if let Some(assets) = gen.metadata.as_mut().and_then(|m| m.get_mut("assets")).and_then(|a| a.as_array_mut()) {
            for asset in assets.iter_mut() {
                let Some(stored) = asset.get("url").and_then(|u| u.as_str()).map(str::to_string) else { continue };
                let (url, expires) = self.url(index_of(&stored), &stored).await;
                if let Some(obj) = asset.as_object_mut() {
                    obj.insert("url".into(), url.into());
                    match expires {
                        Some(at) => obj.insert("expires_at".into(), serde_json::to_value(at).unwrap_or_default()),
                        None => obj.remove("expires_at"),
                    };
                }
            }
        }
        if let Some(stored) = gen.result_url.clone() {
            gen.result_url = Some(self.url(index_of(&stored), &stored).await.0);
        }
    }

    /// A 3D answer's assets as handed out, and until when they are kept; each
    /// one's index is its position.
    pub async fn present_3d(&self, resp: &mut Model3dGenerationResponse) {
        if resp.files_deleted_at.is_none() {
            resp.files_kept_until = self.kept_until_at(resp.created, resp.assets.iter().filter(|a| a.kept).map(|a| &a.url)).await;
        }
        for (i, asset) in resp.assets.iter_mut().enumerate() {
            let (url, expires) = self.url(Some(i), &asset.url).await;
            asset.url = url;
            asset.expires_at = expires;
        }
    }

    /// A list of a generation's files as handed out.
    pub async fn present_assets(&self, assets: &mut [GenerationAsset]) {
        for asset in assets.iter_mut() {
            let (url, expires) = self.url(Some(asset.index as usize), &asset.url).await;
            asset.url = url;
            asset.expires_at = expires;
        }
    }

    /// A video answer's `video_url` as handed out, and until when the video is
    /// kept. A video generation keeps one file, its video: the file at `index`
    /// among `assets`, when it is listed there, else the first.
    pub async fn present_video(&self, resp: &mut VideoGenerationResponse, assets: &[GenerationAsset]) {
        let Some(stored) = resp.video_url.clone() else { return };
        if resp.files_deleted_at.is_none() {
            resp.files_kept_until = self.kept_until_at(resp.created, assets.iter().filter(|a| a.kept).map(|a| &a.url)).await;
        }
        let index = assets.iter().position(|a| a.url == stored).unwrap_or(0);
        let (url, expires) = self.url(Some(index), &stored).await;
        resp.video_url = Some(url);
        resp.video_url_expires_at = expires;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::GenerationStatus;

    fn ctx(key: Option<Uuid>, app: Option<&str>, org: Option<&str>) -> KeyContext {
        KeyContext {
            key_id: key,
            scopes: Vec::new(),
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: None,
            permissions: Vec::new(),
            session_id: None,
            org_id: org.map(str::to_string),
            app_id: app.map(str::to_string),
            oauth_grant_id: None,
            owner: None,
        }
    }

    #[test]
    fn the_owner_scope_decides_which_keys_pass() {
        let (maker, sibling, stranger) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let owner = FileOwner { generation_id: "g".into(), key_id: Some(maker), app_id: Some("a".into()), org_id: Some("o".into()) };
        let maker_ctx = ctx(Some(maker), Some("a"), Some("o"));
        let same_app = ctx(Some(sibling), Some("a"), Some("o"));
        let same_org = ctx(Some(stranger), Some("b"), Some("o"));
        let other_org = ctx(Some(stranger), Some("c"), Some("p"));
        for (scope, expect) in [
            (OwnerScope::Key, [true, false, false, false]),
            (OwnerScope::App, [true, true, false, false]),
            (OwnerScope::Org, [true, true, true, false]),
        ] {
            let got = [&maker_ctx, &same_app, &same_org, &other_org].map(|c| in_owner_scope(scope, Some(c), &owner));
            assert_eq!(got, expect, "{scope:?}");
        }
        // The master key (no key, no session) and no auth at all always pass.
        assert!(in_owner_scope(OwnerScope::Key, Some(&ctx(None, None, None)), &owner));
        assert!(in_owner_scope(OwnerScope::Key, None, &owner));
        // A dashboard session: the route already held it to its read rights.
        let session = KeyContext {
            user: Some(crate::api::middleware::UserContext {
                user_id: "u".into(),
                email: "u@example.com".into(),
                role: crate::types::Role::Viewer,
            }),
            session_id: Some("s".into()),
            ..ctx(None, None, Some("o"))
        };
        for scope in [OwnerScope::Key, OwnerScope::App, OwnerScope::Org] {
            assert!(in_owner_scope(scope, Some(&session), &owner), "{scope:?}");
        }
        // A file made through the dashboard (no key) is no API key's under `key`.
        let session_made = FileOwner { key_id: None, ..owner.clone() };
        assert!(!in_owner_scope(OwnerScope::Key, Some(&maker_ctx), &session_made));
    }

    fn presenter(mode: AccessMode) -> Presenter {
        Presenter {
            keeping: Keeping::DaysOnOurDisk(7),
            policy: AccessPolicy {
                mode,
                owner_scope: OwnerScope::Key,
                ttl: std::time::Duration::from_secs(60),
                keep_outputs: true,
                retention_days: None,
                signed_links: crate::access::SignedLinks::Store,
            },
            in_scope: true,
            stores: Vec::new(),
            own: Arc::new(crate::proxy::storage::LocalModel3dStorage::new("unused", "https://now.example".into())),
            signer: Arc::new(LinkSigner::from_secrets_key(None)),
            base_url: "https://gw.example".into(),
            generation_id: "g1".into(),
        }
    }

    #[tokio::test]
    async fn the_file_route_index_is_the_position_the_assets_route_streams() {
        // An image result whose second image could not be kept: the recorded
        // entries carry the indexes 0 and 2, and the file route serves them as
        // positions 0 and 1.
        let mut gen = Generation {
            id: "g1".into(),
            key_id: None,
            model: "m".into(),
            provider: "p".into(),
            media_type: "image".into(),
            status: GenerationStatus::Completed,
            progress: 100,
            provider_job_id: None,
            result_url: Some("https://b.example/c.png".into()),
            error_message: None,
            cost_usd: 0.0,
            created_at: Utc::now(),
            completed_at: None,
            metadata: Some(serde_json::json!({ "assets": [
                { "index": 0, "kind": "image", "format": "png", "url": "https://b.example/a.png" },
                { "index": 2, "kind": "image", "format": "png", "url": "https://b.example/c.png" },
            ]})),
            org_id: None,
            app_id: None,
            files_kept_until: None,
            files_deleted_at: None,
            files_deleted_reason: None,
            files_left: None,
            left_out: Vec::new(),
        };
        presenter(AccessMode::Private).present_row(&mut gen).await;
        let assets = gen.metadata.as_ref().unwrap()["assets"].as_array().unwrap();
        assert_eq!(assets[0]["url"], "https://gw.example/v1/generations/g1/assets/0");
        assert_eq!(assets[1]["url"], "https://gw.example/v1/generations/g1/assets/1");
        assert_eq!(gen.result_url.as_deref(), Some("https://gw.example/v1/generations/g1/assets/1"));
    }

    /// A list leaves out metadata that is large, and with it which files were kept. Its row says that it can't tell, and doesn't
    /// read as if they stayed for good.
    #[tokio::test]
    async fn a_row_without_its_metadata_says_that_it_cannot_tell_until_when() {
        let kept = |left_out: &[&str]| Generation {
            result_url: Some("http://old.example/v1/models3d/assets/litegen/3d/g1/model.glb".into()),
            left_out: left_out.iter().map(|name| name.to_string()).collect(),
            ..serde_json::from_value(serde_json::json!({
                "id": "g1", "model": "m", "provider": "p", "media_type": "model3d", "status": "completed", "progress": 100, "cost_usd": 0.0, "created_at": "2026-12-27T10:00:00.5Z",
            }))
            .unwrap()
        };
        let presented = async |keeping: Keeping, mut gen: Generation| {
            Presenter { keeping, ..presenter(AccessMode::Public) }.present_row(&mut gen).await;
            (gen.files_kept_until.map(|at| at.to_rfc3339()), gen.left_out)
        };
        let until = |at: &str| Some(at.to_string());
        assert_eq!(presented(Keeping::DaysOnOurDisk(7), kept(&[])).await, (until("2027-01-03T10:00:00+00:00"), vec![]), "it is on our own disk by its address");
        assert_eq!(presented(Keeping::Days(30), kept(&["error_message"])).await, (until("2027-01-26T10:00:00+00:00"), vec!["error_message".to_string()]));
        assert_eq!(presented(Keeping::DaysOnOurDisk(7), kept(&["metadata"])).await, (None, vec!["files_kept_until".to_string(), "metadata".to_string()]));
        assert_eq!(presented(Keeping::UntilDeleted, kept(&["metadata"])).await, (None, vec!["metadata".to_string()]), "nothing deletes them");
        let running = Generation { status: GenerationStatus::Processing, ..kept(&["metadata"]) };
        assert_eq!(presented(Keeping::Days(30), running).await, (None, vec!["metadata".to_string()]));
    }

    #[tokio::test]
    async fn presenting_many_rows_of_one_app_reads_its_policy_once() {
        let db: Arc<dyn DatabaseStore> = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let config = Arc::new(crate::config::AppConfig::default());
        let router = Arc::new(ProxyRouter::new(
            Arc::new(crate::proxy::registry::ProviderRegistry::new()),
            Arc::new(crate::proxy::cache::GenerationCache::new(&Default::default())),
            config,
        ));
        let presenting = Presenting { router, db, secrets_key: None, mode: crate::config::Mode::default() };
        let rows: Vec<FileOwner> = (0..10)
            .map(|i| FileOwner { generation_id: format!("g{i}"), key_id: None, app_id: Some("app-1".into()), org_id: Some("org".into()) })
            .collect();
        let before = super::super::policy_lookups();
        let mut cache = PresenterCache::default();
        for owner in &rows {
            presenting.presenter_cached(owner, Viewer::Owner, &mut cache).await;
        }
        assert_eq!(super::super::policy_lookups() - before, 1, "one app, one read of its policy");
    }

    /// Once litegen's address has changed, the URL a public file was stored at is a dead link.
    #[tokio::test]
    async fn a_public_file_goes_out_at_the_address_it_has_now() {
        let key = "v1/models3d/assets/litegen/3d/g1/model.glb";
        let (url, _) = presenter(AccessMode::Public).url(Some(0), &format!("http://127.0.0.1:4000/{key}")).await;
        assert_eq!(url, format!("https://now.example/{key}"));
    }

    #[tokio::test]
    async fn a_signed_link_no_store_can_make_is_litegens_own() {
        // A URL no configured store minted (a vendor's, or a bucket since
        // removed) can't be signed by a store: litegen signs a link to it,
        // which works without credentials as a signed link should.
        let (url, expires) = presenter(AccessMode::Signed).url(Some(3), "https://vendor.example/x.glb").await;
        assert!(url.starts_with("https://gw.example/v1/generations/g1/assets/3/signed?expires="), "{url}");
        assert!(expires.is_some_and(|e| e > Utc::now()), "it says when it stops working");
        let (url, expires) = presenter(AccessMode::Signed).url(None, "https://vendor.example/x.glb").await;
        assert_eq!((url.as_str(), expires), ("https://vendor.example/x.glb", None), "no index: as stored");
        let (url, _) = presenter(AccessMode::Public).url(Some(3), "https://vendor.example/x.glb").await;
        assert_eq!(url, "https://vendor.example/x.glb");
    }

    const KEY: [u8; 32] = [7; 32];

    /// The bucket `b` of an app: with keys of its own, or a role to take.
    fn bucket_of(app: &str, endpoint: Option<&str>, role: Option<&str>) -> crate::types::AppStorageUpsert {
        let (secret_ciphertext, secret_nonce) = crate::auth::secrets::encrypt(&KEY, br#"{"access_key_id":"AKIATEST","secret_access_key":"secret"}"#).unwrap();
        crate::types::AppStorageUpsert {
            app_id: app.into(),
            backend: "s3".into(),
            bucket_name: "b".into(),
            region: "us-east-1".into(),
            endpoint_url: endpoint.map(str::to_string),
            custom_public_url: None,
            path_prefix: None,
            access_key_id_hint: None,
            secret_ciphertext,
            secret_nonce,
            credential_mode: role.map(|_| "assume_role".to_string()),
            role_arn: role.map(str::to_string),
            fallback_to_litegen_store: None,
        }
    }

    /// A hosted gateway of these apps, each with a bucket of its own, whose files
    /// go out by signed links.
    async fn hosted(buckets: &[crate::types::AppStorageUpsert], sts: Option<String>) -> Presenting {
        let db: Arc<dyn DatabaseStore> = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        for bucket in buckets {
            let now = Utc::now();
            let app = crate::types::Application {
                id: bucket.app_id.clone(),
                org_id: crate::api::middleware::DEFAULT_ORG_ID.into(),
                name: bucket.app_id.clone(),
                slug: bucket.app_id.clone(),
                status: "active".into(),
                created_at: now,
                updated_at: now,
            };
            db.create_application(&app).await.unwrap();
            db.upsert_app_storage(bucket).await.unwrap();
        }
        let mut config = crate::config::AppConfig::default();
        config.storage_access.mode = AccessMode::Signed;
        config.aws.access_key_id = Some("AKIDLITEGEN".into());
        config.aws.secret_access_key = Some("secret".into());
        config.aws.sts_endpoint = sts;
        let router = Arc::new(ProxyRouter::new(
            Arc::new(crate::proxy::registry::ProviderRegistry::new()),
            Arc::new(crate::proxy::cache::GenerationCache::new(&Default::default())),
            Arc::new(config),
        ));
        Presenting { router, db, secrets_key: Some(KEY), mode: crate::config::Mode::Hosted }
    }

    /// The links to a file of each app that a page of them has: of the file `x.png`
    /// in its bucket at `at`.
    async fn links(presenting: &Presenting, files: &[(&str, &str)]) -> Vec<String> {
        let (mut cache, mut links) = (PresenterCache::default(), Vec::new());
        for (app, at) in files {
            let owner = FileOwner { generation_id: "g1".into(), key_id: None, app_id: Some(app.to_string()), org_id: None };
            let presenter = presenting.presenter_cached(&owner, Viewer::Owner, &mut cache).await;
            links.push(presenter.url(Some(0), &format!("{at}/x.png")).await.0);
        }
        links
    }

    /// A signed link sends nothing, so making one looks no name up: whoever runs a
    /// name's DNS says how long that takes, and a list would wait for it. A name
    /// that is inside the deployment is refused where a request would go to it.
    /// What can be told of a bucket without asking anybody still holds.
    #[tokio::test]
    async fn a_link_is_signed_without_looking_up_where_its_bucket_is() {
        let presenting = hosted(&[bucket_of("app-1", Some("https://localhost:9000"), None)], None).await;
        let [link] = &links(&presenting, &[("app-1", "https://localhost:9000/b")]).await[..] else { panic!() };
        assert!(link.starts_with("https://localhost:9000/b/x.png?") && link.contains("X-Amz-Signature="), "{link}");
        let reads = crate::proxy::retention::stores_for(&presenting, Some("app-1")).await;
        assert!(reads.unavailable.is_some_and(|why| why.contains("may not be used")), "a request is sent there never");

        for endpoint in ["http://169.254.169.254", "https://[::1]:9000", "https://ann:pw@files.example"] {
            let presenting = hosted(&[bucket_of("app-1", Some(endpoint), None)], None).await;
            let [link] = &links(&presenting, &[("app-1", &format!("{endpoint}/b"))]).await[..] else { panic!() };
            assert!(link.contains("/v1/generations/g1/assets/0/signed?"), "{endpoint}: {link}");
        }
    }

    /// AWS may take its time to hand out the role an app's bucket is reached with.
    /// A page waits two seconds for that, for all of its apps together, and litegen
    /// signs the links that aren't there by then, as those of a bucket that is
    /// down. What AWS answers later is there for the next page.
    #[tokio::test]
    async fn a_page_waits_two_seconds_in_all_for_the_buckets_that_sign_its_links() {
        use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
        let sts = MockServer::start().await;
        let session = format!(
            "<R><AccessKeyId>ASIA1</AccessKeyId><SecretAccessKey>s</SecretAccessKey><SessionToken>t</SessionToken><Expiration>{}</Expiration></R>",
            (Utc::now() + chrono::Duration::hours(12)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        );
        let slow = std::time::Duration::from_secs(4);
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_string(session).set_delay(slow)).mount(&sts).await;
        let role = Some("arn:aws:iam::123456789012:role/files");
        let presenting = hosted(&[bucket_of("app-1", None, role), bucket_of("app-2", None, role)], Some(sts.uri())).await;
        let files = [("app-1", "https://b.s3.us-east-1.amazonaws.com"), ("app-2", "https://b.s3.us-east-1.amazonaws.com")];

        let began = std::time::Instant::now();
        let page = links(&presenting, &files).await;
        // For each of them it would be four, and AWS answers after as many.
        assert!(began.elapsed() < std::time::Duration::from_millis(3500), "it took {:?}", began.elapsed());
        assert!(page.iter().all(|link| link.contains("/v1/generations/g1/assets/0/signed?")), "{page:?}");
        tokio::time::sleep(slow).await;
        let page = links(&presenting, &files).await;
        assert!(page.iter().all(|link| link.contains("X-Amz-Signature=")), "{page:?}");
        assert_eq!(sts.received_requests().await.unwrap().len(), 2, "each role was asked for once");
    }

    /// A role that AWS doesn't let litegen take is asked for once a minute, not by
    /// every page of rows. Whoever reads or writes a file, or saves the role again,
    /// has AWS asked at once.
    #[tokio::test]
    async fn a_role_that_aws_refused_is_not_asked_for_by_every_page() {
        use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
        let sts = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(403)).mount(&sts).await;
        let role = "arn:aws:iam::123456789012:role/refused";
        let presenting = hosted(&[bucket_of("app-1", None, Some(role))], Some(sts.uri())).await;
        for _ in 0..3 {
            let page = links(&presenting, &[("app-1", "https://b.s3.us-east-1.amazonaws.com")]).await;
            assert!(page[0].contains("/v1/generations/g1/assets/0/signed?"), "{page:?}");
        }
        assert_eq!(sts.received_requests().await.unwrap().len(), 1);
        assert!(crate::proxy::retention::stores_for(&presenting, Some("app-1")).await.unavailable.is_some());
        assert_eq!(sts.received_requests().await.unwrap().len(), 2);
    }
}
