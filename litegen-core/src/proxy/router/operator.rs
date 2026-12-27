//! What the router finds out that the gateway's operator has to see to, and that nobody would ask about: a key of the
//! gateway's own that can't be used, a model that keeps failing at its vendor, a store that takes no more files. It says so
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
    /// A vendor refuses the gateway's own key called `key`, its account there can't pay, or it may not use `model`.
    KeyTrouble { provider: String, key: String, trouble: KeyTrouble, model: Option<String>, error: String },
    /// `model` failed so often in a row at `provider` that it is left alone for a while. Without one it is the gateway's
    /// own key there, which was sent more than the vendor takes.
    Failing { provider: String, model: Option<String>, failures: u32, for_seconds: u64, error: String },
    /// litegen's own store didn't take a file.
    StoreFailing { error: String },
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
        if let (Err(error), Some(operator)) = (&put, self.operator.get()) {
            operator.hears(News::StoreFailing { error: error.to_string() });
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
