//! Publishing uploaded references for vendors that fetch inputs only by URL
//! (PixelGenie L4).
//!
//! A caller with no public host sends its reference images as base64. Most
//! URL-taking vendors accept those inline as `data:` URIs; a few do not (Luma:
//! "You should upload and use your own cdn image urls, currently this is the
//! only way to pass an image"). For those, litegen stores the bytes and serves
//! them at `{public_base_url}/v1/refs/{token}`: unguessable, answering for an
//! hour at most, and kept past the submit — an asynchronous vendor fetches its
//! inputs once a runner picks the job up, not when litegen's request returns.
//! They are the caller's pictures, in whichever store litegen has, and no row
//! names them: so each is noted as a file to delete before it is stored.

use base64::Engine;
use moka::future::Cache;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;

use crate::store::{ByteRange, DeleteLater, ImageStorage, ImageStoreError, KeptFile, StoredFile};

/// How long a published reference answers: past any vendor's fetch of a
/// queued job's input, and never more than an hour (L4).
pub const REF_URL_TTL: Duration = Duration::from_secs(3600);

/// How long an image that is named again is given the URL it has. Whoever gets
/// one so has the rest of its hour to fetch it.
const REUSED_FOR: Duration = Duration::from_secs(900);

const _: () = assert!(REUSED_FOR.as_secs() * 4 <= REF_URL_TTL.as_secs(), "the rest of the hour is most of it");

/// Where published references live in the asset store.
pub const REFS_PREFIX: &str = "litegen/refs";

/// Why an image has no URL a vendor can fetch it at.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PublishError {
    /// It gets none, for a reason its caller or the operator can change.
    #[error("{0}")]
    Refused(String),
    /// The store that is to keep it, or the database that is to note it, can't
    /// take it just now.
    #[error("litegen could not store the image for its vendor to fetch; try again")]
    NotNow,
}

/// Publishes reference bytes at litegen's own URLs, and serves them back.
pub struct RefPublisher {
    store: Arc<dyn ImageStorage>,
    base_url: String,
    /// What deletes them, once they no longer answer.
    later: Arc<dyn DeleteLater>,
    ttl: Duration,
    /// The URL of each image published within [`REUSED_FOR`], by its SHA-256.
    lately: Cache<[u8; 32], String>,
}

impl RefPublisher {
    pub fn new(store: Arc<dyn ImageStorage>, base_url: String, later: Arc<dyn DeleteLater>) -> Self {
        let lately = Cache::builder().time_to_live(REUSED_FOR).build();
        Self { store, base_url: base_url.trim_end_matches('/').to_string(), later, ttl: REF_URL_TTL, lately }
    }

    /// The same publisher with another lifetime.
    #[cfg(test)]
    fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// The URL a vendor fetches `bytes` at. An image is stored once, however
    /// often it is named in a quarter of an hour ([`REUSED_FOR`]): it takes
    /// disk that nobody pays for. Whoever names it while it is being stored
    /// waits for that one try, and is told what comes of it, a failure too:
    /// were each to try in turn, a store that hangs would hold the last of them
    /// for as long as all the others together. Refused when litegen's public
    /// address is not one the internet can reach: a vendor would fail to fetch
    /// it, after the submit.
    pub async fn publish(&self, bytes: &[u8], content_type: &str) -> Result<String, PublishError> {
        // Served on litegen's own origin, so only an image, typed by what its
        // bytes are — never the type a caller's `data:` prefix claimed.
        let _ = content_type;
        let Some(content_type) = crate::proxy::materializer::sniff_image_mime(bytes) else {
            return Err(PublishError::Refused("a reference published for a vendor must be a PNG, JPEG, WebP or GIF image".into()));
        };
        if !is_public_origin(&self.base_url) {
            return Err(PublishError::Refused(format!(
                "this model fetches its references by URL, and litegen has no public address to publish one at \
                 (server.public_base_url is {}); set it to litegen's public HTTPS origin, or send a public image URL",
                self.base_url
            )));
        }
        let digest: [u8; 32] = crate::util::blocking::cpu_heavy(bytes.len(), || Sha256::digest(bytes).into());
        self.lately.try_get_with(digest, self.store(bytes, content_type)).await.map_err(Arc::unwrap_or_clone)
    }

    /// Store `bytes` under a new token, and answer its URL.
    async fn store(&self, bytes: &[u8], content_type: &str) -> Result<String, PublishError> {
        let expiry = chrono::Utc::now().timestamp() + self.ttl.as_secs() as i64;
        let mut random = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut random);
        let ext = crate::store::image_format(content_type);
        let token = format!("{expiry}-{}.{ext}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random));
        let key = format!("{REFS_PREFIX}/{token}");
        let not_stored = |why: String| {
            tracing::warn!(error = %why, "a reference image could not be stored for its vendor");
            PublishError::NotNow
        };
        let file = KeptFile::at(&*self.store, &key, &self.store.url_of(&key).unwrap_or_else(|| key.clone()));
        self.later.delete_later(&file, self.ttl).await.map_err(not_stored)?;
        self.store.put(&key, &bytes::Bytes::copy_from_slice(bytes), content_type).await.map_err(|e| not_stored(e.to_string()))?;
        Ok(format!("{}/v1/refs/{token}", self.base_url))
    }

    /// The image behind a token, or the part of it that is asked for, opened
    /// as any stored file is, while the token has not expired.
    pub async fn open(&self, token: &str, range: Option<ByteRange>) -> Result<Option<StoredFile>, ImageStoreError> {
        let live = expiry_of(token).is_some_and(|expiry| chrono::Utc::now().timestamp() < expiry);
        if !live {
            return Ok(None);
        }
        let key = format!("{REFS_PREFIX}/{token}");
        match self.store.open(&key, range).await {
            // A bucket whose key may not list it calls a file that isn't there forbidden.
            Err(_) if matches!(self.store.has(&key).await, Ok(false)) => Ok(None),
            found => found,
        }
    }
}

/// When `token` stops working, if it is one that [`RefPublisher::store`] may
/// have made: seconds, 32 random bytes and an image's ending. Anybody may ask
/// for any other, which no store has.
fn expiry_of(token: &str) -> Option<i64> {
    let (expiry, (random, ext)) = token.split_once('-').and_then(|(expiry, rest)| Some((expiry, rest.rsplit_once('.')?)))?;
    let ours = expiry.len() <= 12
        && random.len() == 43
        && random.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && ["png", "jpg", "webp", "gif"].contains(&ext);
    ours.then(|| expiry.parse().ok()).flatten()
}

/// Whether a vendor on the internet could reach `base` over HTTPS (L4): an
/// `https` origin, not a loopback, private, link-local or carrier-grade NAT
/// address, not a single-label or `.local` name.
fn is_public_origin(base: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base) else { return false };
    if url.scheme() != "https" {
        return false;
    }
    let Some(host) = url.host_str() else { return false };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return !crate::util::ssrf::is_disallowed_ip(ip);
    }
    host.contains('.') && !(host.ends_with(".localhost") || host.ends_with(".local") || host.ends_with(".internal"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The queue of files to delete: what was noted, or `refuses` to note any.
    #[derive(Default)]
    struct Queue {
        noted: std::sync::Mutex<Vec<(KeptFile, Duration)>>,
        refuses: bool,
    }

    #[async_trait::async_trait]
    impl DeleteLater for Queue {
        async fn delete_later(&self, file: &KeptFile, after: Duration) -> Result<(), String> {
            if self.refuses {
                return Err("the database can't be written".into());
            }
            self.noted.lock().unwrap().push((file.clone(), after));
            Ok(())
        }
    }

    fn publisher(ttl: std::time::Duration) -> RefPublisher {
        let dir = crate::util::test_folders::a_folder();
        let store: std::sync::Arc<dyn crate::store::ImageStorage> =
            std::sync::Arc::new(crate::store::LocalModel3dStorage::new(dir, "https://litegen.example.com".into()));
        RefPublisher::new(store, "https://litegen.example.com".into(), Arc::new(Queue::default())).with_ttl(ttl)
    }

    #[tokio::test]
    async fn only_an_image_is_published_and_it_is_typed_by_its_bytes() {
        let p = publisher(REF_URL_TTL);
        assert!(p.publish(b"<html><script>alert(1)</script></html>", "text/html").await.is_err(), "not an image");
        let png = crate::providers::image::mock::MockProvider::placeholder_png();
        let url = p.publish(&png, "text/html").await.unwrap();
        let file = p.open(url.rsplit('/').next().unwrap(), None).await.unwrap().unwrap();
        assert_eq!(file.content_type, "image/png", "the type its bytes are, whatever the caller said");
    }

    #[tokio::test]
    async fn a_reference_is_published_only_at_a_public_https_origin() {
        let png = crate::providers::image::mock::MockProvider::placeholder_png();
        for base in ["http://litegen.example.com", "https://100.64.0.7", "https://127.0.0.1", "https://localhost"] {
            let dir = crate::util::test_folders::a_folder();
            let store: std::sync::Arc<dyn crate::store::ImageStorage> = std::sync::Arc::new(crate::store::LocalModel3dStorage::new(dir, base.into()));
            assert!(RefPublisher::new(store, base.into(), Arc::new(Queue::default())).publish(&png, "image/png").await.is_err(), "{base}");
        }
    }

    #[tokio::test]
    async fn a_published_ref_expires_within_the_hour() {
        let p = publisher(REF_URL_TTL);
        let url = p.publish(&crate::providers::image::mock::MockProvider::placeholder_png(), "image/png").await.unwrap();
        let token = url.rsplit('/').next().unwrap();
        let expiry: i64 = token.split('-').next().unwrap().parse().unwrap();
        let now = chrono::Utc::now().timestamp();
        assert!(expiry > now && expiry <= now + 3600, "{expiry} vs {now}");
        assert!(p.open(token, None).await.unwrap().is_some());
    }

    /// One image is published once, however often a request names it, and
    /// the next one: each copy would be a file on litegen's own disk for an
    /// hour, which nobody pays for. Named again later, it is another file: the
    /// first one's hour is running out.
    #[tokio::test]
    async fn an_image_is_published_once_however_often_it_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(crate::store::LocalModel3dStorage::new(dir.path(), "https://litegen.example.com".into()));
        let mut p = RefPublisher::new(store, "https://litegen.example.com".into(), Arc::new(Queue::default()));
        let png = crate::providers::image::mock::MockProvider::placeholder_png();
        let another = [&png[..], &[0]].concat();
        let urls = futures::future::join_all((0..14).map(|_| p.publish(&png, "image/png"))).await;
        let url = urls[0].clone().unwrap();
        assert!(urls.iter().all(|again| again.as_ref() == Ok(&url)), "{urls:?}");
        assert_ne!(p.publish(&another, "image/png").await.unwrap(), url);
        assert_eq!(std::fs::read_dir(dir.path().join(REFS_PREFIX)).unwrap().count(), 2);
        p.lately = Cache::builder().time_to_live(Duration::from_millis(1)).build();
        let url = p.publish(&png, "image/png").await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_ne!(p.publish(&png, "image/png").await.unwrap(), url, "its time is over");
    }

    /// A store that is out: whoever puts a file waits a minute, and is refused
    /// until it is `back`.
    #[derive(Default)]
    struct Out {
        asked: std::sync::atomic::AtomicUsize,
        back: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl ImageStorage for Out {
        async fn put(&self, key: &str, _: &bytes::Bytes, _: &str) -> Result<String, ImageStoreError> {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            tokio::time::sleep(Duration::from_secs(60)).await;
            if self.back.load(std::sync::atomic::Ordering::SeqCst) {
                Ok(key.into())
            } else {
                Err(ImageStoreError::UploadFailed("S3 PUT stalled".into()))
            }
        }
        async fn delete(&self, _: &str) -> Result<(), ImageStoreError> {
            Ok(())
        }
    }

    /// Whoever waits for an image that another request stores is told what that
    /// one is, a failure too: trying one after the other while the store hangs,
    /// the sixtieth would wait an hour, with its slot. The next request tries
    /// afresh.
    #[tokio::test(start_paused = true)]
    async fn a_store_that_is_out_is_asked_once_for_all_that_wait() {
        use std::sync::atomic::Ordering;
        let store = Arc::new(Out::default());
        let p = RefPublisher::new(store.clone(), "https://litegen.example.com".into(), Arc::new(Queue::default()));
        let png = crate::providers::image::mock::MockProvider::placeholder_png();
        let began = tokio::time::Instant::now();
        let waited = futures::future::join_all((0..5).map(|_| p.publish(&png, "image/png"))).await;
        assert!(waited.iter().all(|told| *told == Err(PublishError::NotNow)), "{waited:?}");
        assert_eq!((store.asked.load(Ordering::SeqCst), began.elapsed()), (1, Duration::from_secs(60)));
        store.back.store(true, Ordering::SeqCst);
        assert!(p.publish(&png, "image/png").await.is_ok());
        assert_eq!(store.asked.load(Ordering::SeqCst), 2);
    }

    /// A published reference is the caller's picture, and nothing else names it. It is noted as a file to delete
    /// when it stops answering, before it is stored: one that can't be noted isn't, and one that is noted and not stored is
    /// nothing to delete.
    #[tokio::test]
    async fn a_published_ref_is_noted_for_deletion_before_it_is_stored() {
        let png = crate::providers::image::mock::MockProvider::placeholder_png();
        for refuses in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let store = Arc::new(crate::store::LocalModel3dStorage::new(dir.path(), "https://litegen.example.com".into()));
            let queue = Arc::new(Queue { refuses, ..Default::default() });
            let published = RefPublisher::new(store, "https://litegen.example.com".into(), queue.clone()).publish(&png, "image/png").await;
            let stored: Vec<String> =
                std::fs::read_dir(dir.path().join(REFS_PREFIX)).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
            if refuses {
                assert_eq!((published, stored.is_empty()), (Err(PublishError::NotNow), true));
                continue;
            }
            let token = published.unwrap().rsplit('/').next().unwrap().to_string();
            assert_eq!(stored, std::slice::from_ref(&token));
            let noted = queue.noted.lock().unwrap();
            let [(file, after)] = noted.as_slice() else { panic!("{noted:?}") };
            let place = file.place.as_ref().expect("where it is");
            assert_eq!((place.store.as_str(), place.key.clone(), *after), ("local", format!("{REFS_PREFIX}/{token}"), REF_URL_TTL));
        }
    }

    #[tokio::test]
    async fn an_expired_or_unknown_token_is_not_served() {
        let p = publisher(std::time::Duration::ZERO);
        let url = p.publish(&crate::providers::image::mock::MockProvider::placeholder_png(), "image/png").await.unwrap();
        let token = url.rsplit('/').next().unwrap();
        assert!(p.open(token, None).await.unwrap().is_none(), "expired");
        let live = publisher(REF_URL_TTL);
        // A name longer than a disk takes was an error of the store's: a 503, and a line in the log, for anybody who asks.
        live.publish(&crate::providers::image::mock::MockProvider::placeholder_png(), "image/png").await.unwrap();
        let long = [format!("9999999999-{}", "a".repeat(300)), format!("{}9999999999-{}.png", "0".repeat(300), "a".repeat(43))];
        for bad in ["9999999999-nope", "../../etc/passwd", "abc", "", &long[0], &long[1]] {
            assert!(matches!(live.open(bad, None).await, Ok(None)), "{bad}");
        }
    }

    /// A bucket whose key may not list it, as many are, answers 403 for a file
    /// that isn't there, and so for every token anybody makes up.
    #[tokio::test]
    async fn a_token_of_nothing_is_not_there_whatever_its_store_calls_that() {
        struct Forbids(Option<bool>);
        #[async_trait::async_trait]
        impl ImageStorage for Forbids {
            async fn put(&self, key: &str, _: &bytes::Bytes, _: &str) -> Result<String, ImageStoreError> {
                Ok(key.into())
            }
            async fn delete(&self, _: &str) -> Result<(), ImageStoreError> {
                Ok(())
            }
            async fn open(&self, _: &str, _: Option<ByteRange>) -> Result<Option<StoredFile>, ImageStoreError> {
                Err(ImageStoreError::UploadFailed("S3 GET returned HTTP 403".into()))
            }
            async fn has(&self, _: &str) -> Result<bool, ImageStoreError> {
                self.0.ok_or_else(|| ImageStoreError::UploadFailed("no answer".into()))
            }
        }
        let token = format!("9999999999-{}.png", "a".repeat(43));
        for (has, is_not_there) in [(Some(false), true), (Some(true), false), (None, false)] {
            let p = RefPublisher::new(Arc::new(Forbids(has)), "https://litegen.example.com".into(), Arc::new(Queue::default()));
            assert_eq!(matches!(p.open(&token, None).await, Ok(None)), is_not_there, "{has:?}");
        }
    }
}
