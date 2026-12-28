//! What the router finds out that the gateway's operator has to see to, and that nobody would ask about: a key of
//! theirs that can't be used, a model that keeps failing at its vendor, a store that takes no more files. It says so
//! in passing to whoever it was given ([`ProxyRouter::tells`]); the server sends it on (`management::alerts`).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use super::*;
use crate::providers::KeyTrouble;
use crate::store::{ByteRange, ImageStorage, ImageStoreError, LinkSigning, StoredFile};

/// Something its operator has to see to, or to know of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// A vendor refuses the key called `key`, its account there can't pay, or it may not use `model`. It is the gateway's own, or
    /// one that the operator's own organization `saved` ([`OrgCredentials::of_the_operator`]).
    KeyTrouble { provider: String, key: String, saved: bool, trouble: KeyTrouble, model: Option<String>, error: String },
    /// `model` failed so often in a row at `provider` that it is left alone for a while. Without one it is the gateway's
    /// own key there, which was sent more than the vendor takes. What the vendor said isn't here: it may repeat what one of
    /// the gateway's customers asked for.
    Failing { provider: String, model: Option<String>, failures: u32, for_seconds: u64, last: LastFailure },
    /// litegen's own store didn't take a file.
    StoreFailing { error: String },
}

/// How the last of several failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastFailure {
    /// What the vendor answered, if it did.
    pub status: Option<u16>,
    /// What litegen calls it (`docs/errors.md`).
    pub code: &'static str,
}

impl LastFailure {
    pub(super) const NOT_IN_TIME: Self = Self { status: None, code: "vendor_timeout" };

    pub(super) fn of(error: &ProviderError) -> Self {
        match error {
            ProviderError::Timeout { .. } => Self::NOT_IN_TIME,
            _ => Self { status: VendorError::from_provider(error).status, code: "vendor_error" },
        }
    }
}

/// Whoever hears of the news.
pub trait Operator: Send + Sync {
    /// Told by a request, which doesn't wait for what comes of it.
    fn hears(&self, news: News);
}

/// The one that the router tells, once there is one.
pub(super) type Listener = Arc<OnceLock<Arc<dyn Operator>>>;

impl ProxyRouter {
    /// Tell `operator` the news from now on. The first one given stays.
    pub fn tells(&self, operator: Arc<dyn Operator>) {
        let _ = self.operator.set(operator);
    }

    pub(super) fn tell(&self, news: News) {
        if let Some(operator) = self.operator.get() {
            operator.hears(news);
        }
    }
}

/// litegen's own store, which tells when it doesn't take a file. Whoever puts one there goes on as well as it can, so that a
/// full disk or a bucket whose key ran out would otherwise show in the log alone. It is `inner` in every other way, and so
/// it hands on every method of the trait, those with a default too.
pub(super) struct Watched {
    inner: Arc<dyn ImageStorage>,
    operator: Listener,
}

impl Watched {
    pub(super) fn new(inner: Arc<dyn ImageStorage>, operator: Listener) -> Self {
        Self { inner, operator }
    }

    fn taken(&self, put: Result<String, ImageStoreError>) -> Result<String, ImageStoreError> {
        if let Err(error) = &put {
            let error = error.in_full();
            tracing::warn!(%error, "litegen's own store took no file");
            if let Some(operator) = self.operator.get() {
                operator.hears(News::StoreFailing { error });
            }
        }
        put
    }
}

#[async_trait::async_trait]
impl ImageStorage for Watched {
    async fn put(&self, key: &str, bytes: &bytes::Bytes, content_type: &str) -> Result<String, ImageStoreError> {
        self.taken(self.inner.put(key, bytes, content_type).await)
    }
    async fn put_file(&self, key: &str, path: &Path, content_type: &str) -> Result<String, ImageStoreError> {
        self.taken(self.inner.put_file(key, path, content_type).await)
    }
    async fn delete(&self, key: &str) -> Result<(), ImageStoreError> {
        self.inner.delete(key).await
    }
    async fn get(&self, key: &str) -> Result<Option<(bytes::Bytes, String)>, ImageStoreError> {
        self.inner.get(key).await
    }
    async fn open(&self, key: &str, range: Option<ByteRange>) -> Result<Option<StoredFile>, ImageStoreError> {
        self.inner.open(key, range).await
    }
    async fn has(&self, key: &str) -> Result<bool, ImageStoreError> {
        self.inner.has(key).await
    }
    async fn is_there(&self) -> Result<(), ImageStoreError> {
        self.inner.is_there().await
    }
    fn answers_by_url(&self) -> bool {
        self.inner.answers_by_url()
    }
    fn spool_dir(&self) -> Option<PathBuf> {
        self.inner.spool_dir()
    }
    fn id(&self) -> Option<String> {
        self.inner.id()
    }
    fn url_of(&self, key: &str) -> Option<String> {
        self.inner.url_of(key)
    }
    fn key_of(&self, url: &str) -> Option<String> {
        self.inner.key_of(url)
    }
    async fn signed_url(&self, key: &str, ttl: Duration, signer: &dyn LinkSigning) -> Option<(String, chrono::DateTime<chrono::Utc>)> {
        self.inner.signed_url(key, ttl, signer).await
    }
}
