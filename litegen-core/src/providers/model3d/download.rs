//! How a 3D job ends: what every adapter does once its vendor says the job is
//! done. It lists the files the vendor names ([`ResultFile`]) and hands them to
//! [`ResultFiles::deliver`], which asks whose turn the job is and downloads
//! them, so the bytes can be re-hosted before the links expire (several
//! vendors' do within minutes). A job that keeps nothing
//! (`keep_outputs: false`) hands out the links themselves, so its files are not
//! downloaded: each link is checked instead ([`probe_asset`]).

use std::collections::HashMap;
use std::future::Future;

use crate::providers::vendor_call::{body_within, cause, passing};
use crate::providers::{Fetch, FetchGate, Model3dFile, Model3dGenerationPollResult, ProviderError, REFRESH_LINKS_AFTER};
use crate::types::{GenerationStatus, Model3dAssetKind, DEFAULT_MODEL3D_FORMAT};

// ─── The files a vendor names ────────────────────────────────────────────────

/// What a file is to its job, which decides what one that is gone costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// The mesh: a job without it has failed.
    Mesh,
    /// The vendor's own copy of another container. Litegen makes a missing one
    /// from the mesh; for a job that keeps nothing it makes none, so that job
    /// fails.
    Container,
    /// A texture map beside the mesh. The job is delivered without one that is
    /// gone, and says so on the mesh.
    Texture,
    /// A picture of the mesh, a courtesy: no job waits for it, or fails.
    Preview,
}

/// One file a finished job names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResultFile {
    pub(crate) part: Part,
    pub(crate) url: String,
    /// The container the vendor says it is; without one, its link says, or the
    /// type it comes as.
    pub(crate) format: Option<String>,
    /// The vendor's own name for it, which tells one texture from another.
    pub(crate) name: Option<String>,
    /// The type the vendor gives it, over the one it is served with: object
    /// storage calls every file `application/octet-stream`.
    pub(crate) content_type: Option<String>,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
}

impl ResultFile {
    pub(crate) fn new(part: Part, format: Option<&str>, url: &str) -> Self {
        let format = format.map(str::to_ascii_lowercase);
        Self { part, url: url.to_string(), format, name: None, content_type: None, width: None, height: None }
    }

    /// What it is called in an error. Never by its link, which is signed:
    /// whoever reads it can fetch the file.
    fn what(&self) -> String {
        match (self.part, &self.format, &self.name) {
            (Part::Mesh | Part::Container, Some(format), _) => format.clone(),
            (Part::Mesh | Part::Container, None, _) => "mesh".into(),
            (Part::Texture, _, Some(name)) => format!("texture {name}"),
            (Part::Texture, _, None) => "texture".into(),
            (Part::Preview, ..) => "preview".into(),
        }
    }

    /// The file as it is handed on, with what was fetched of it.
    fn holding(self, got: Fetched) -> Model3dFile {
        let served_as = self.content_type.filter(|ct| !ct.is_empty()).unwrap_or(got.content_type);
        let otherwise = if self.part == Part::Preview { "png" } else { DEFAULT_MODEL3D_FORMAT };
        let format = self.format.or_else(|| extension(&self.url)).unwrap_or_else(|| container_of(&served_as).unwrap_or(otherwise).to_string());
        Model3dFile {
            kind: match self.part {
                Part::Mesh | Part::Container => Model3dAssetKind::Mesh,
                Part::Texture => Model3dAssetKind::Texture,
                Part::Preview => Model3dAssetKind::Preview,
            },
            content_type: crate::store::model3d_content_type(&format, &served_as).to_string(),
            format,
            bytes: got.bytes,
            // No vendor counts the triangles it made, and the request's
            // `target_polycount` is the ask, not the result: delivery measures.
            polycount: None,
            width: self.width,
            height: self.height,
            manifest: None,
            source_url: Some(self.url),
            size_bytes: got.size_bytes,
        }
    }
}

/// The extension of the file a link names, in lower case.
fn extension(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let (_, ext) = path.rsplit('/').next()?.rsplit_once('.')?;
    (!ext.is_empty() && ext.len() <= 8 && ext.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| ext.to_ascii_lowercase())
}

/// The container a content type names.
fn container_of(content_type: &str) -> Option<&'static str> {
    Some(match content_type {
        "model/gltf-binary" => "glb",
        "model/gltf+json" => "gltf",
        "model/obj" => "obj",
        "model/stl" => "stl",
        "model/vnd.usdz+zip" => "usdz",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => return None,
    })
}

// ─── Whose turn it is ────────────────────────────────────────────────────────

/// What an observer whose turn it is does with a finished job's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turn {
    /// The job keeps nothing: check its links, download nothing.
    pub(crate) links_only: bool,
    /// It waited long enough for a signed link to have lapsed.
    late: bool,
}

/// Ask `gate` whose turn a finished job is: `None` when another observer
/// delivers it, and this one reports
/// [`standing_aside`](Model3dGenerationPollResult::standing_aside).
pub(crate) async fn turn(gate: &dyn FetchGate) -> Option<Turn> {
    let (links_only, waited) = match gate.ask().await {
        Fetch::StandAside => return None,
        Fetch::Go { waited } => (false, waited),
        Fetch::LinksOnly { waited } => (true, waited),
    };
    Some(Turn { links_only, late: waited >= REFRESH_LINKS_AFTER })
}

// ─── Fetching them ───────────────────────────────────────────────────────────

/// Where an adapter gets its vendor's result files: from public addresses
/// only, with no key, following no redirect, so a link that passed the check
/// can't bounce into a private address.
pub(crate) struct ResultFiles {
    /// As its messages name it.
    vendor: &'static str,
    client: reqwest::Client,
    /// The largest file it takes: litegen's mesh reader refuses more anyway.
    pub(crate) most: u64,
    /// Whether a link must resolve to a public address. A result naming
    /// `http://169.254.169.254/…` would otherwise be fetched from inside the
    /// deployment and served back as a mesh. Only the tests, whose mock vendor
    /// runs on loopback, turn it off.
    pub(crate) public_only: bool,
}

impl ResultFiles {
    pub(crate) fn of(vendor: &'static str) -> Self {
        // 600 s caps a large mesh's whole transfer; 60 s of silence fails a
        // stalled one early, which would hold up its poller's slot.
        let client = crate::util::ssrf::public_only_download_client(std::time::Duration::from_secs(600), std::time::Duration::from_secs(60));
        Self { vendor, client, most: crate::mesh::MAX_INPUT_BYTES as u64, public_only: true }
    }

    /// The poll of a job its vendor finished with the files `named`: they are
    /// fetched ([`finish`](Self::finish)) when `gate` says it is this
    /// observer's turn.
    ///
    /// `again` reads the job once more, for links that have not lapsed. It runs
    /// only when the turn was long in coming, and the links already named are
    /// used if it finds none.
    pub(crate) async fn deliver(
        &self,
        gate: &dyn FetchGate,
        named: Vec<ResultFile>,
        again: impl Future<Output = Result<Option<Vec<ResultFile>>, ProviderError>>,
        metadata: HashMap<String, serde_json::Value>,
    ) -> Result<Model3dGenerationPollResult, ProviderError> {
        let Some(turn) = turn(gate).await else {
            return Ok(Model3dGenerationPollResult::standing_aside(metadata));
        };
        let fresh = if turn.late { again.await? } else { None };
        self.finish(fresh.unwrap_or(named), turn.links_only, metadata).await
    }

    /// The poll that ends a finished job: with the files `named`, in that
    /// order, or the reason it can't be delivered. The vendor made it all the
    /// same, and bills it, which is what a failure says unless told otherwise.
    ///
    /// Each is downloaded or, with `links_only`, its link checked. `Err` for one
    /// that can't be had now and may be next time: the job is asked about again,
    /// whatever the file is but a preview, since the caller pays for them all.
    /// What one that is gone costs depends on its [`Part`].
    pub(crate) async fn finish(
        &self,
        named: Vec<ResultFile>,
        links_only: bool,
        metadata: HashMap<String, serde_json::Value>,
    ) -> Result<Model3dGenerationPollResult, ProviderError> {
        let mut done = Model3dGenerationPollResult::at(GenerationStatus::Completed, 100, metadata);
        for file in named {
            let why = match fetch_or_check(&self.client, &file.url, self.most, self.public_only, self.vendor, links_only).await {
                Ok(got) => {
                    done.files.push(file.holding(got));
                    continue;
                }
                Err(AssetError::Transient(e)) if file.part != Part::Preview => return Err(e),
                Err(AssetError::Transient(e)) => e.to_string(),
                Err(AssetError::Gone(why)) => why,
            };
            let gone = format!("{}'s {} could not be downloaded: {why}", self.vendor, file.what());
            match file.part {
                Part::Mesh => return Ok(Model3dGenerationPollResult::failed(gone, done.metadata)),
                Part::Container if links_only => {
                    let error = format!("{gone}; this generation keeps nothing (keep_outputs: false), so litegen can't make it from the mesh");
                    return Ok(Model3dGenerationPollResult::failed(error, done.metadata));
                }
                Part::Container | Part::Preview => tracing::warn!(reason = %gone, "a finished 3D job goes on without a vendor's file"),
                Part::Texture => done.notes.push(gone),
            }
        }
        Ok(done)
    }
}

/// Why an asset did not download, or its link did not check out.
pub(crate) enum AssetError {
    /// Asking again may work: the connection dropped, or the host answered
    /// 5xx / 408 / 429.
    Transient(ProviderError),
    /// It never will: the URL is gone, refused, private, or too large.
    Gone(String),
}

/// With `public_only`, refuse a URL that does not resolve to a public
/// address, before anything connects to it.
async fn check_public(url: &str, public_only: bool, vendor: &str) -> Result<(), AssetError> {
    if !public_only {
        return Ok(());
    }
    crate::util::ssrf::check_public_url(url).await.map_err(|why| match why {
        // A resolver blip is not a verdict on the URL.
        crate::util::ssrf::UrlCheckError::Lookup(e) => AssetError::Transient(ProviderError::RequestFailed {
            message: format!("the host of {vendor}'s file could not be looked up: {e}"),
            status_code: None,
            provider_error: None,
            retryable: true,
        }),
        crate::util::ssrf::UrlCheckError::Refused(e) => AssetError::Gone(format!("its link was refused: {e}")),
    })
}

/// A request that got no answer: asked again next time. It says what failed,
/// never at which link: whoever holds a signed one can fetch the file.
fn unanswered(vendor: &str, e: reqwest::Error) -> AssetError {
    AssetError::Transient(ProviderError::RequestFailed {
        message: format!("the host of {vendor}'s file gave no answer: {}", cause(e)),
        status_code: None,
        provider_error: None,
        retryable: true,
    })
}

/// A host's answer that is not the file: gone, or (5xx, 408, 429) a failure
/// that may pass.
fn refused(vendor: &str, status: reqwest::StatusCode) -> AssetError {
    if passing(status) {
        AssetError::Transient(ProviderError::RequestFailed {
            message: format!("the host of {vendor}'s file answered HTTP {}", status.as_u16()),
            status_code: Some(status.as_u16()),
            provider_error: None,
            retryable: true,
        })
    } else {
        AssetError::Gone(format!("its host answered HTTP {}", status.as_u16()))
    }
}

/// A file whose declared size is over `limit`.
fn over_limit(len: u64, limit: u64) -> AssetError {
    AssetError::Gone(format!("it is {len} bytes, over the {limit}-byte limit"))
}

/// An answer's content type without its parameters, else
/// `application/octet-stream`.
fn content_type_of(headers: &reqwest::header::HeaderMap) -> String {
    headers
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|ct| ct.split(';').next())
        .map(|ct| ct.trim().to_string())
        .filter(|ct| !ct.is_empty())
        .unwrap_or_else(|| "application/octet-stream".to_string())
}

/// Download one asset into memory, refusing anything over `limit` bytes
/// before buffering it, and — with `public_only` — anything that does not
/// resolve to a public address before connecting: a result naming
/// `http://169.254.169.254/…` would otherwise be fetched from inside the
/// deployment and served back as a mesh. No credentials are sent; result
/// URLs are signed or public, and a key must never reach another host.
/// `vendor` names it in the errors.
pub(crate) async fn fetch_asset(client: &reqwest::Client, url: &str, limit: u64, public_only: bool, vendor: &str) -> Result<(Vec<u8>, String), AssetError> {
    check_public(url, public_only, vendor).await?;
    let resp = client.get(url).send().await.map_err(|e| unanswered(vendor, e))?;
    if !resp.status().is_success() {
        return Err(refused(vendor, resp.status()));
    }
    if let Some(len) = resp.content_length().filter(|&l| l > limit) {
        return Err(over_limit(len, limit));
    }
    let content_type = content_type_of(resp.headers());
    // Counted as it arrives, so a missing or dishonest Content-Length cannot
    // make us buffer an arbitrarily large body.
    match body_within(resp, vendor, limit).await {
        Ok(bytes) => Ok((bytes, content_type)),
        Err(e) if e.is_retryable() => Err(AssetError::Transient(e)),
        Err(_) => Err(AssetError::Gone(format!("it is over the {limit}-byte limit"))),
    }
}

/// The whole file's size a `Content-Range` names (`bytes 0-0/1234`, or
/// `bytes */0` beside a 416); `None` when it is `*` or the header is missing.
fn range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers.get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?.rsplit_once('/')?.1.trim().parse().ok()
}

/// Check one asset's link without downloading it, for a job that keeps
/// nothing ([`Fetch::LinksOnly`](crate::providers::Fetch::LinksOnly)): one
/// GET of its first byte (`Range: bytes=0-0`). Never HEAD: a presigned link
/// refuses it, since its signature covers the method. The answer's body is
/// never read, so a host that ignores the range and sends the whole file is
/// hung up on after the head. [`fetch_asset`]'s rules hold: the
/// public-address check, `limit` against the size the host declares, and the
/// same split between a link that is gone and a failure that may pass.
/// Hands back the file's size, when the host says it, and its content type.
async fn probe_asset(client: &reqwest::Client, url: &str, limit: u64, public_only: bool, vendor: &str) -> Result<(Option<u64>, String), AssetError> {
    check_public(url, public_only, vendor).await?;
    let resp = client.get(url).header(reqwest::header::RANGE, "bytes=0-0").send().await.map_err(|e| unanswered(vendor, e))?;
    let (size, content_type) = match resp.status() {
        reqwest::StatusCode::PARTIAL_CONTENT => (range_total(resp.headers()), content_type_of(resp.headers())),
        // The first byte of an empty file is out of range: the file is there.
        reqwest::StatusCode::RANGE_NOT_SATISFIABLE => (range_total(resp.headers()), "application/octet-stream".to_string()),
        // The host ignored the range: the head names the whole file's size.
        status if status.is_success() => (resp.content_length(), content_type_of(resp.headers())),
        status => return Err(refused(vendor, status)),
    };
    // Unread: dropping the answer hangs up on whatever body follows its head.
    drop(resp);
    if let Some(len) = size.filter(|&l| l > limit) {
        return Err(over_limit(len, limit));
    }
    Ok((size, content_type))
}

/// What was fetched of a result file.
struct Fetched {
    /// The file; empty when only its link was checked.
    bytes: Vec<u8>,
    /// The size the host reported, when only the link was checked.
    size_bytes: Option<u64>,
    content_type: String,
}

/// Download one asset ([`fetch_asset`]), or, for a job that keeps nothing
/// (`links_only`, the gate's [`Fetch::LinksOnly`](crate::providers::Fetch::LinksOnly)),
/// only check its link ([`probe_asset`]). Either fails the same way.
async fn fetch_or_check(client: &reqwest::Client, url: &str, limit: u64, public_only: bool, vendor: &str, links_only: bool) -> Result<Fetched, AssetError> {
    if links_only {
        let (size_bytes, content_type) = probe_asset(client, url, limit, public_only, vendor).await?;
        Ok(Fetched { bytes: Vec::new(), size_bytes, content_type })
    } else {
        let (bytes, content_type) = fetch_asset(client, url, limit, public_only, vendor).await?;
        Ok(Fetched { bytes, size_bytes: None, content_type })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const MIB: u64 = 1024 * 1024;

    fn client() -> reqwest::Client {
        crate::util::ssrf::public_only_download_client(std::time::Duration::from_secs(600), std::time::Duration::from_secs(60))
    }

    /// A link check's answer, with a failure spelled out for the assertions.
    fn verdict(r: Result<(Option<u64>, String), AssetError>) -> Result<(Option<u64>, String), String> {
        r.map_err(|e| match e {
            AssetError::Gone(why) => format!("gone: {why}"),
            AssetError::Transient(e) => format!("transient: {e}"),
        })
    }

    /// A host that answers every request with `answer`, sent as it is, and
    /// then hangs up. It hands back the head of each request it read.
    async fn raw_host(answer: &'static [u8]) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match sock.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => head.extend_from_slice(&buf[..n]),
                        }
                    }
                    let _ = tx.send(String::from_utf8_lossy(&head).into_owned());
                    let _ = sock.write_all(answer).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        (url, rx)
    }

    /// A presigned GET link refuses HEAD (its signature covers the method),
    /// so a link is checked with a GET of its first byte, and the file's size
    /// is the total its range names.
    #[tokio::test]
    async fn a_link_check_gets_one_byte_and_reads_the_size_from_content_range() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/cdn/model.glb"))
            .and(header("range", "bytes=0-0"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 0-0/5000000")
                    .insert_header("content-type", "model/gltf-binary")
                    .set_body_bytes(b"g".to_vec()),
            )
            .mount(&server)
            .await;
        let url = format!("{}/cdn/model.glb", server.uri());
        let found = verdict(probe_asset(&client(), &url, 128 * MIB, false, "test").await);
        assert_eq!(found, Ok((Some(5_000_000), "model/gltf-binary".to_string())));
        let asked = server.received_requests().await.unwrap();
        assert_eq!(asked.iter().map(|r| r.method.as_str()).collect::<Vec<_>>(), ["GET"], "one GET per link");
    }

    /// The first bytes of a 100 MiB body, then the host hangs up: a client
    /// that read on would fail.
    const WHOLE_FILE: &[u8] =
        b"HTTP/1.1 200 OK\r\ncontent-type: model/gltf-binary\r\ncontent-length: 104857600\r\n\r\nglTF\x02\x00\x00\x00 the start of a big file";

    /// A host that ignores the range answers 200 with the whole file: litegen
    /// reads the answer's head, takes the size from its Content-Length, and
    /// drops the body unread.
    #[tokio::test]
    async fn a_link_check_reads_only_the_head_when_the_host_sends_the_whole_file() {
        let (base, mut heads) = raw_host(WHOLE_FILE).await;
        let found = verdict(probe_asset(&client(), &format!("{base}/cdn/model.glb"), 128 * MIB, false, "test").await);
        assert_eq!(found, Ok((Some(100 * MIB), "model/gltf-binary".to_string())), "the size from the head, the body unread");
        let head = heads.recv().await.expect("the request").to_ascii_lowercase();
        assert!(head.starts_with("get /cdn/model.glb "), "{head}");
        assert!(head.contains("\r\nrange: bytes=0-0\r\n"), "{head}");
    }

    /// The download's size limit holds for a link check, by the size the
    /// host declares.
    #[tokio::test]
    async fn a_link_check_refuses_a_file_over_the_limit_by_its_declared_size() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/cdn/huge.glb"))
            .and(header("range", "bytes=0-0"))
            .respond_with(ResponseTemplate::new(206).insert_header("content-range", format!("bytes 0-0/{}", 200 * MIB)).set_body_bytes(b"g".to_vec()))
            .mount(&server)
            .await;
        let found = verdict(probe_asset(&client(), &format!("{}/cdn/huge.glb", server.uri()), 128 * MIB, false, "test").await);
        let why = found.expect_err("a file over the limit");
        assert!(why.starts_with("gone: ") && why.contains("over the"), "{why}");
    }

    /// The first byte of an empty file is out of range (416, `bytes */0`):
    /// the link works, as a download of the empty file would.
    #[tokio::test]
    async fn a_link_check_finds_an_empty_file() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/cdn/empty.png"))
            .and(header("range", "bytes=0-0"))
            .respond_with(ResponseTemplate::new(416).insert_header("content-range", "bytes */0"))
            .mount(&server)
            .await;
        let found = verdict(probe_asset(&client(), &format!("{}/cdn/empty.png", server.uri()), MIB, false, "test").await);
        assert_eq!(found, Ok((Some(0), "application/octet-stream".to_string())));
    }

    /// A link check sorts a failure as a download does: a link that is gone
    /// fails the job, and one that may answer next time is asked again.
    #[tokio::test]
    async fn a_link_check_sorts_failures_as_a_download_does() {
        let server = MockServer::start().await;
        let cases = [("/gone", 404, true), ("/expired", 403, true), ("/busy", 503, false), ("/limited", 429, false)];
        for (at, status, _) in cases {
            Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(status)).mount(&server).await;
        }
        for (at, _, gone) in cases {
            match probe_asset(&client(), &format!("{}{at}", server.uri()), MIB, false, "test").await {
                Err(AssetError::Gone(why)) => assert!(gone, "{at}: a passing failure was taken as gone: {why}"),
                Err(AssetError::Transient(e)) => assert!(!gone && e.is_retryable(), "{at}: {e}"),
                Ok(found) => panic!("{at}: a failing link passed: {found:?}"),
            }
        }
    }

    /// A result link is signed, so whoever reads it can fetch the
    /// file. A failed download says what failed, never where: the message goes
    /// to the log, and for an image to the caller and the request log too.
    #[tokio::test]
    async fn a_failed_download_keeps_its_link_to_itself() {
        // The first host hangs up on half the file; nothing listens at the second.
        let (cut, _heads) = raw_host(b"HTTP/1.1 200 OK\r\ncontent-type: model/gltf-binary\r\ncontent-length: 4096\r\n\r\nglTF").await;
        let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        for (what, host) in [("a file cut off", cut), ("a host that is down", format!("http://{unused}"))] {
            let link = format!("{host}/outputs/secret-model.glb?X-Amz-Signature=5ec4e7");
            let mut said = vec![];
            match fetch_asset(&client(), &link, MIB, false, "test").await {
                Err(AssetError::Transient(e)) => said.push(e.to_string()),
                Err(AssetError::Gone(why)) => panic!("{what} was taken as gone: {why}"),
                Ok(_) => panic!("{what} was downloaded"),
            }
            if let Err(AssetError::Transient(e)) = probe_asset(&client(), &link, MIB, false, "test").await {
                said.push(e.to_string());
            }
            for message in said {
                assert!(!message.contains("X-Amz-Signature") && !message.contains("secret-model"), "{what}: {message}");
                assert!(message.contains("test's file") && message.contains(": "), "it still says what failed: {message}");
            }
        }
    }

    /// What a file that can't be had costs its job depends on what it is, on
    /// whether it may be had next time, and on whether the job keeps its files.
    #[tokio::test]
    async fn a_file_that_cannot_be_had_costs_its_job_what_it_is_worth() {
        let server = MockServer::start().await;
        for (at, status) in [("/there", 200), ("/gone", 404), ("/busy", 503)] {
            Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(status).set_body_bytes(b"bytes".to_vec())).mount(&server).await;
        }
        let mut files = ResultFiles::of("Acme");
        files.public_only = false;
        let at = |part, name: Option<&str>, at: &str| {
            let format = matches!(part, Part::Mesh | Part::Container).then_some("glb");
            ResultFile { name: name.map(str::to_string), ..ResultFile::new(part, format, &format!("{}{at}", server.uri())) }
        };
        let gone = "could not be downloaded: its host answered HTTP 404";
        for (part, name, link, links_only, want) in [
            (Part::Mesh, None, "/gone", false, format!("failed: Acme's glb {gone}")),
            (Part::Mesh, None, "/busy", false, "again: true".into()),
            (Part::Container, None, "/there", false, "2 files, notes []".into()),
            (Part::Container, None, "/gone", false, "1 files, notes []".into()),
            (Part::Container, None, "/busy", false, "again: true".into()),
            (
                Part::Container,
                None,
                "/gone",
                true,
                format!("failed: Acme's glb {gone}; this generation keeps nothing (keep_outputs: false), so litegen can't make it from the mesh"),
            ),
            (Part::Texture, None, "/gone", false, format!("1 files, notes [\"Acme's texture {gone}\"]")),
            (Part::Texture, Some("normal.png"), "/gone", true, format!("1 files, notes [\"Acme's texture normal.png {gone}\"]")),
            (Part::Texture, None, "/busy", false, "again: true".into()),
            (Part::Preview, None, "/gone", false, "1 files, notes []".into()),
            (Part::Preview, None, "/busy", false, "1 files, notes []".into()),
        ] {
            // The job's mesh, then the file in question, unless it is the mesh.
            let mut named = vec![at(part, name, link)];
            if part != Part::Mesh {
                named.insert(0, at(Part::Mesh, None, "/there"));
            }
            let got = match files.finish(named, links_only, HashMap::new()).await {
                Ok(r) if r.status == GenerationStatus::Failed => format!("failed: {}", r.error.unwrap()),
                Ok(r) => format!("{} files, notes {:?}", r.files.len(), r.notes),
                Err(e) => format!("again: {}", e.is_retryable()),
            };
            assert_eq!(got, want, "{part:?} {link}, links only: {links_only}");
        }
    }

    /// The container a file is delivered as: what the vendor says, else its
    /// link's extension, else the type it comes as.
    #[test]
    fn a_result_file_is_named_by_its_vendor_its_link_or_its_type() {
        let named = |part, format, url: &str, declared: &str, served: &str| {
            let got = Fetched { bytes: Vec::new(), size_bytes: None, content_type: served.into() };
            let file = ResultFile { content_type: Some(declared.to_string()), ..ResultFile::new(part, format, url) }.holding(got);
            (file.format, file.content_type)
        };
        let is = |format: &str, content_type: &str| (format.to_string(), content_type.to_string());
        let octets = "application/octet-stream";
        assert_eq!(named(Part::Mesh, Some("FBX"), "https://cdn.test/a.glb", "", octets), is("fbx", octets));
        assert_eq!(named(Part::Mesh, None, "https://cdn.test/a/model.GLB?Signature=x.y#z", "", octets), is("glb", "model/gltf-binary"));
        assert_eq!(named(Part::Mesh, None, "https://cdn.test/a.b/model", "", "model/obj"), is("obj", "model/obj"));
        assert_eq!(named(Part::Mesh, None, "https://cdn.test/model", "", octets), is("glb", "model/gltf-binary"));
        assert_eq!(named(Part::Texture, None, "https://cdn.test/t", "image/jpeg", octets), is("jpg", "image/jpeg"));
        assert_eq!(named(Part::Preview, None, "https://cdn.test/p", "", octets), is("png", "image/png"));
    }

    /// The public-address check runs before a link check connects.
    #[tokio::test]
    async fn a_link_check_never_reaches_a_private_address() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(206).insert_header("content-range", "bytes 0-0/10").set_body_bytes(b"g".to_vec()))
            .mount(&server)
            .await;
        let found = verdict(probe_asset(&client(), &format!("{}/cdn/model.glb", server.uri()), MIB, true, "test").await);
        let why = found.expect_err("a private address");
        assert!(why.starts_with("gone: ") && why.contains("refused"), "{why}");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent to a private address");
    }
}
