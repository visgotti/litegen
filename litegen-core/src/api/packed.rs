//! Answers sent compressed, and answers not sent again to whoever has them.
//!
//! Litegen does it itself, since many run it with no web server in front: the
//! catalog alone is 1.4 MB of JSON, and a tenth of that compressed. It is done
//! before an answer waits for its reader (`api::unread`), so what waits is short.
//!
//! None of them repeats what a request sent beside a secret, so the length of
//! an answer tells nobody what is in it.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hasher};
use std::sync::{Mutex, OnceLock};

use axum::body::{Body, Bytes, HttpBody as _};
use axum::extract::{MatchedPath, Request};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::util::locked;

/// For what is compressed once and sent often.
const SMALL: u8 = 9;
/// For what is compressed for one caller. Of 1.3 MB of models it leaves 122 KB in 6 ms; level 1 leaves 204 KB, and level 6
/// takes twice as long for 8 KB less.
const QUICK: u8 = 3;

/// The least worth it, in bytes: a shorter answer fits in one packet as it is.
const WORTH_IT: u64 = 1024;
/// From here on it is work for another thread than the one that answers everybody.
const LONG: usize = 64 << 10;

/// The reads of the catalog: long, seldom changed, and nobody's in particular, so a browser may keep them. It asks each
/// time whether they have changed.
const CATALOG: [&str; 4] = ["/v1/models", "/v1/models/{*id}", "/v1/providers", "/v1/utils/models3d/formats"];

/// A text that is the same for everybody, such as a file of the dashboard.
pub(crate) struct Kept {
    bytes: Bytes,
    /// The same compressed, made when somebody first asks for it: `None` for a kind that is compressed as it is.
    packed: OnceLock<Option<Bytes>>,
    pub(crate) kind: &'static str,
    tag: HeaderValue,
}

impl Kept {
    pub(crate) fn new(bytes: impl Into<Bytes>, kind: &'static str) -> Self {
        let bytes = bytes.into();
        Self { packed: OnceLock::new(), kind, tag: tag_of(&bytes), bytes }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The answer to a request with the headers `asked`. `kept` says how long a browser may go on using it.
    pub(crate) fn answer(&self, asked: &HeaderMap, kept: &'static str) -> Response {
        let packed = || self.packed.get_or_init(|| shrinks(self.kind).then(|| gzip(&self.bytes, SMALL).into()).filter(|p: &Bytes| p.len() < self.bytes.len()));
        let mut answer = if still_has(asked, &self.tag) {
            StatusCode::NOT_MODIFIED.into_response()
        } else {
            let packed = takes_gzip(asked).then(|| packed().clone()).flatten();
            let is_packed = packed.is_some();
            let mut answer = Response::new(Body::from(packed.unwrap_or_else(|| self.bytes.clone())));
            if is_packed {
                answer.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            }
            answer.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(self.kind));
            answer
        };
        let headers = answer.headers_mut();
        headers.insert(header::ETAG, self.tag.clone());
        headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(kept));
        answer
    }
}

/// Send what a read answers compressed to whoever takes that, and one of the [`CATALOG`] only to whoever doesn't have it.
pub(crate) async fn reads(route: Option<MatchedPath>, request: Request, next: Next) -> Response {
    if request.method() != Method::GET {
        return next.run(request).await;
    }
    let takes_gzip = takes_gzip(request.headers());
    let had = route
        .is_some_and(|r| CATALOG.contains(&r.as_str()))
        .then(|| request.headers().get_all(header::IF_NONE_MATCH).iter().map(|v| (header::IF_NONE_MATCH, v.clone())).collect::<HeaderMap>());
    let answer = next.run(request).await;
    let kind = answer.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let whole = answer.body().size_hint().exact().is_some_and(|len| len >= WORTH_IT);
    if answer.status() != StatusCode::OK || !whole || !shrinks(kind) || answer.headers().contains_key(header::CONTENT_ENCODING) {
        return answer;
    }
    let (mut parts, body) = answer.into_parts();
    let mut bytes = match axum::body::to_bytes(body, usize::MAX).await {
        Ok(bytes) => bytes,
        Err(e) => return super::errors::internal(e),
    };
    let is_catalog = had.is_some();
    if let Some(had) = had {
        let tag = tag_of(&bytes);
        let has_it = still_has(&had, &tag);
        parts.headers.insert(header::ETAG, tag);
        parts.headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
        if has_it {
            parts.status = StatusCode::NOT_MODIFIED;
            parts.headers.remove(header::CONTENT_LENGTH);
            return Response::from_parts(parts, Body::empty());
        }
    }
    parts.headers.append(header::VARY, HeaderValue::from_static("accept-encoding"));
    if takes_gzip {
        let pack = move |bytes: Bytes| if is_catalog { packed_once(bytes) } else { gzip(&bytes, QUICK).into() };
        bytes = if bytes.len() < LONG {
            pack(bytes)
        } else {
            match tokio::task::spawn_blocking(move || pack(bytes)).await {
                Ok(packed) => packed,
                Err(e) => return super::errors::internal(e),
            }
        };
        parts.headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        parts.headers.insert(header::CONTENT_LENGTH, HeaderValue::from(bytes.len()));
    }
    Response::from_parts(parts, Body::from(bytes))
}

/// Lists of the catalog and the same compressed, the newest first: nearly everybody gets the same one, so it is
/// compressed once. Each is compared whole, so nobody is sent a list that isn't theirs.
static LATEST: Mutex<VecDeque<(Bytes, Bytes)>> = Mutex::new(VecDeque::new());
/// How many of them are kept: 1.4 MB each.
const KEPT: usize = 4;

fn packed_once(bytes: Bytes) -> Bytes {
    if let Some((_, packed)) = locked(&LATEST).iter().find(|(plain, _)| *plain == bytes) {
        return packed.clone();
    }
    let packed: Bytes = gzip(&bytes, SMALL).into();
    let mut latest = locked(&LATEST);
    latest.push_front((bytes, packed.clone()));
    latest.truncate(KEPT);
    packed
}

/// Names a version of a text: another when it changes, and the same on every server of one build.
fn tag_of(bytes: &[u8]) -> HeaderValue {
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    // Weak: it names the text, however it is sent.
    HeaderValue::try_from(format!("W/\"{:x}-{:016x}\"", bytes.len(), hasher.finish())).expect("hex in quotes is a header value")
}

/// `bytes` as a gzip file (RFC 1952), at `level`: 1 is quick, 9 is small.
fn gzip(bytes: &[u8], level: u8) -> Vec<u8> {
    // Deflated, no name, no time, nothing said about the level, and no system in particular.
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    out.extend(miniz_oxide::deflate::compress_to_vec(bytes, level));
    out.extend(crate::mesh::zip::crc32(bytes).to_le_bytes());
    out.extend((bytes.len() as u32).to_le_bytes());
    out
}

/// Whether `asked` says that its client reads gzip.
fn takes_gzip(asked: &HeaderMap) -> bool {
    asked.get_all(header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|one| {
        let (name, quality) = one.split_once(';').unwrap_or((one, ""));
        let refused = quality.trim().strip_prefix("q=").is_some_and(|q| q.trim().parse() == Ok(0.0));
        matches!(name.trim(), "gzip" | "*") && !refused
    })
}

/// Whether what is sent as `kind` shrinks: a text does, a picture is compressed as it is.
fn shrinks(kind: &str) -> bool {
    let kind = kind.split(';').next().unwrap_or_default().trim();
    kind.starts_with("text/") || matches!(kind, "application/json" | "application/wasm" | "image/svg+xml" | "image/x-icon")
}

/// Whether whoever asks has the version `tag` names already.
fn still_has(asked: &HeaderMap, tag: &HeaderValue) -> bool {
    let bare = |tag: &str| tag.trim().trim_start_matches("W/").to_string();
    let tag = tag.to_str().map(bare).unwrap_or_default();
    asked.get_all(header::IF_NONE_MATCH).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|one| one.trim() == "*" || bare(one) == tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asking(name: header::HeaderName, value: &str) -> HeaderMap {
        HeaderMap::from_iter([(name, HeaderValue::from_str(value).unwrap())])
    }

    #[test]
    fn a_client_that_reads_gzip_says_so() {
        for (value, yes) in [
            ("gzip", true),
            ("gzip, deflate, br, zstd", true),
            ("br;q=1.0, gzip;q=0.8, *;q=0.1", true),
            ("*", true),
            ("gzip;q=0", false),
            ("gzip; q=0.0", false),
            ("br", false),
            ("identity", false),
        ] {
            assert_eq!(takes_gzip(&asking(header::ACCEPT_ENCODING, value)), yes, "{value}");
        }
        assert!(!takes_gzip(&HeaderMap::new()));
    }

    #[test]
    fn a_version_is_known_again() {
        let tag = HeaderValue::from_static("\"abc\"");
        for (value, yes) in [("\"abc\"", true), ("W/\"abc\"", true), ("\"x\", \"abc\"", true), ("*", true), ("\"ab\"", false), ("abc", false)] {
            assert_eq!(still_has(&asking(header::IF_NONE_MATCH, value), &tag), yes, "{value}");
        }
    }

    #[test]
    fn each_caller_gets_their_own_list_compressed() {
        let lists: Vec<Bytes> = (0..KEPT + 2).map(|i| format!("list {i} {}", "of models ".repeat(500)).into()).collect();
        for list in lists.iter().chain(&lists) {
            let packed = packed_once(list.clone());
            assert_eq!(miniz_oxide::inflate::decompress_to_vec(&packed[10..packed.len() - 8]).unwrap(), list[..]);
        }
        assert!(locked(&LATEST).len() <= KEPT);
    }

    #[test]
    fn a_gzip_file_reads_back() {
        for text in ["", "a", &"the same again ".repeat(10_000)] {
            for level in [1, SMALL] {
                let packed = gzip(text.as_bytes(), level);
                assert_eq!(miniz_oxide::inflate::decompress_to_vec(&packed[10..packed.len() - 8]).unwrap(), text.as_bytes());
                assert_eq!(packed[packed.len() - 4..], (text.len() as u32).to_le_bytes());
            }
        }
    }
}
