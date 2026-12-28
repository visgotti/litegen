//! Where the engine puts files and how it names them: the store traits,
//! their error, the local stores (no config needed), the key layout and the
//! content types. The server's S3 stores and the wiring from config stay in
//! proxy/storage.rs, which re-exports this module at its old paths
//! (docs/superpowers/specs/2026-11-07-engine-boundary-design.md D2).

mod kept;
pub(crate) use kept::{hand_out, hand_out_sent};
pub use kept::{keep_image, kept_files, locate, record_places, KeptFile, Place};

/// What a store needs to sign a link to a file it serves itself: the query
/// string for `key`, and the time to stamp it with. The server's `access::signing::LinkSigner` implements
/// it; the engine never holds the signing secret.
pub trait LinkSigning: Send + Sync {
    fn local_query(&self, key: &str, issued: i64, expires: i64) -> String;

    /// The tag in the names of generation `generation_id`'s files ([`FileNames`]): the same each time, and nothing that
    /// whoever knows the id can work out.
    fn file_tag(&self, generation_id: &str) -> String;

    /// Now, by the clock a link's times are judged by.
    fn now(&self) -> chrono::DateTime<chrono::Utc>;
}

/// Where a file is noted that goes later, whatever becomes of the process: the
/// server's queue of files to delete (`proxy::tenant_files`) implements it.
#[async_trait::async_trait]
pub trait DeleteLater: Send + Sync {
    /// Note `file` as one to delete `after` from now. The error is one a
    /// caller may read.
    async fn delete_later(&self, file: &KeptFile, after: std::time::Duration) -> Result<(), String>;
}

#[derive(Debug, thiserror::Error)]
pub enum ImageStoreError {
    #[error("the file store failed: {0}")]
    UploadFailed(String),
    /// A bucket turned a request down, or wasn't reached. `said` can become a
    /// generation's error, which its caller reads; `of` is the bucket, where
    /// litegen looks for it and what the network says of that, for the log and
    /// for litegen's operator ([`Self::in_full`]).
    #[error("the file store failed: {said}")]
    Bucket { said: String, of: String },
    #[error("Storage not configured")]
    NotConfigured,
    /// A bucket was given no key, and none was found where AWS's own tools
    /// look for one: with why each role gave none that was set up to, if any.
    #[error("no key for the bucket was found{}", if .0.is_empty() { String::new() } else { format!(" ({})", .0) })]
    NoKey(String),
}

impl ImageStoreError {
    /// The error with all that is known of it: never for a caller.
    pub fn in_full(&self) -> String {
        match self {
            Self::Bucket { of, .. } => format!("{self}, {of}"),
            _ => self.to_string(),
        }
    }
}

/// One byte range a reader asked for (an HTTP `Range: bytes=…` with a single
/// range). Ends are inclusive, as in HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRange {
    /// `bytes=a-b`: from `a` to `b`.
    FromTo(u64, u64),
    /// `bytes=a-`: from `a` to the end.
    From(u64),
    /// `bytes=-n`: the last `n` bytes.
    Last(u64),
}

impl ByteRange {
    /// The first and last byte this range picks out of a file of `len`
    /// bytes, or `None` when it picks none (HTTP 416).
    pub fn resolve(&self, len: u64) -> Option<(u64, u64)> {
        match *self {
            ByteRange::FromTo(a, b) if a <= b && a < len => Some((a, b.min(len - 1))),
            ByteRange::From(a) if a < len => Some((a, len - 1)),
            ByteRange::Last(n) if n > 0 && len > 0 => Some((len.saturating_sub(n), len - 1)),
            _ => None,
        }
    }

    /// The `Range` header that asks a server for this range.
    pub fn header_value(&self) -> String {
        match *self {
            ByteRange::FromTo(a, b) => format!("bytes={a}-{b}"),
            ByteRange::From(a) => format!("bytes={a}-"),
            ByteRange::Last(n) => format!("bytes=-{n}"),
        }
    }
}

/// Which part of a stored file a read returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Served {
    /// All of it (no range was asked, or the store ignores ranges).
    Whole,
    /// The bytes from `start` to `end`, both included.
    Part { start: u64, end: u64 },
    /// The range asked for lies outside the file: no bytes.
    Unsatisfiable,
}

/// A stored file opened for reading: its bytes arrive as a stream, so a
/// reader never holds the whole file ([`ImageStorage::open`]).
pub struct StoredFile {
    pub content_type: String,
    /// The whole file's length, when the store knows it.
    pub len: Option<u64>,
    pub served: Served,
    /// Whether this store reads just the range asked for (`Accept-Ranges`).
    pub accepts_ranges: bool,
    pub body: futures::stream::BoxStream<'static, std::io::Result<bytes::Bytes>>,
}

/// How much of a file a stream reads at a time.
pub const STREAM_CHUNK: usize = 128 * 1024;

/// `reader`'s bytes as a stream, [`STREAM_CHUNK`] at a time.
pub fn read_chunks(reader: impl tokio::io::AsyncRead + Unpin + Send + 'static) -> futures::stream::BoxStream<'static, std::io::Result<bytes::Bytes>> {
    use futures::StreamExt;
    use tokio::io::AsyncReadExt;
    futures::stream::try_unfold(reader, |mut reader| async move {
        let mut buf = bytes::BytesMut::with_capacity(STREAM_CHUNK);
        Ok(match reader.read_buf(&mut buf).await? {
            0 => None,
            _ => Some((buf.freeze(), reader)),
        })
    })
    .boxed()
}

/// Where files are kept: litegen's own disk or bucket, or an app's bucket.
#[async_trait::async_trait]
pub trait ImageStorage: Send + Sync {
    /// Put bytes at a key and return a public URL.
    async fn put(&self, key: &str, bytes: &bytes::Bytes, content_type: &str) -> Result<String, ImageStoreError>;
    /// Delete an object by key.
    async fn delete(&self, key: &str) -> Result<(), ImageStoreError>;
    /// The bytes stored at `key` and their content type, or `None` when there
    /// is nothing there. Chaining reads a stored source back through this.
    /// Stores that cannot read answer `None`.
    async fn get(&self, _key: &str) -> Result<Option<(bytes::Bytes, String)>, ImageStoreError> {
        Ok(None)
    }
    /// The file stored at `key`, opened as a stream of its bytes, or `None`
    /// when there is nothing there: what serving a file to a caller reads,
    /// so it never holds the whole file. With `range`, a store that can
    /// reads only those bytes. This default reads the whole file through
    /// [`ImageStorage::get`] and ignores the range.
    async fn open(&self, key: &str, _range: Option<ByteRange>) -> Result<Option<StoredFile>, ImageStoreError> {
        use futures::StreamExt;
        Ok(self.get(key).await?.map(|(bytes, content_type)| StoredFile {
            content_type,
            len: Some(bytes.len() as u64),
            served: Served::Whole,
            accepts_ranges: false,
            body: futures::stream::once(async move { Ok(bytes) }).boxed(),
        }))
    }
    /// Put the file at `path` at `key` and return its URL, as [`put`](Self::put)
    /// does with bytes: for a file too large to hold in memory (a kept
    /// video). The file is the caller's to remove afterwards, if still there.
    /// This default reads it whole and puts the bytes.
    async fn put_file(&self, key: &str, path: &std::path::Path, content_type: &str) -> Result<String, ImageStoreError> {
        // The path is the log's: this text can end up as a generation's
        // stored error, which its caller reads (payloads review #3).
        let bytes = tokio::fs::read(path).await.map_err(|e| {
            tracing::warn!(path = %path.display(), error = %e, "could not read a file to upload");
            ImageStoreError::UploadFailed("could not read the file to upload".into())
        })?;
        self.put(key, &bytes::Bytes::from(bytes), content_type).await
    }
    /// Whether an image kept here is answered by its URL alone, as a bucket's
    /// is, unless its caller asked for the bytes.
    fn answers_by_url(&self) -> bool {
        false
    }
    /// Where a file bound for this store may wait on disk before
    /// [`put_file`](Self::put_file), when the store has a place of its own
    /// (the local store: beside its files, so the put is a rename).
    fn spool_dir(&self) -> Option<std::path::PathBuf> {
        None
    }
    /// This store's name, told from every other's: beside a file's key
    /// ([`Place`]) it finds the file again once the address in the file's URL
    /// has changed. `None` for a store that has no name of its own, whose files
    /// are found by their URLs.
    fn id(&self) -> Option<String> {
        None
    }
    /// Asks the store whether it is there and knows litegen, as far as that can
    /// be told without writing into it.
    async fn is_there(&self) -> Result<(), ImageStoreError> {
        Ok(())
    }
    /// Whether a file litegen can reach is at `key`.
    async fn has(&self, key: &str) -> Result<bool, ImageStoreError> {
        Ok(self.open(key, Some(ByteRange::FromTo(0, 0))).await?.is_some())
    }
    /// The URL a file put at `key` gets, before it is there: the inverse of
    /// [`key_of`](Self::key_of), so a record can name a file first. `None`
    /// when this store can't say.
    fn url_of(&self, _key: &str) -> Option<String> {
        None
    }
    /// The key a URL this store minted was put under, or `None` for a URL it
    /// did not mint. Lets a stored asset be read back from the URL its
    /// generation row records.
    fn key_of(&self, _url: &str) -> Option<String> {
        None
    }
    /// A link to `key` that works without credentials until `ttl` passes,
    /// and when it expires; `None` when this store cannot make one.
    async fn signed_url(&self, _key: &str, _ttl: std::time::Duration, _signer: &dyn LinkSigning) -> Option<(String, chrono::DateTime<chrono::Utc>)> {
        None
    }
}

/// Default key prefix for 3D outputs. Each modality has its own, so a shared
/// bucket keeps them apart.
pub const MODEL3D_PATH_PREFIX: &str = "litegen/3d";

/// Default key prefix for re-hosted videos.
pub const VIDEO_PATH_PREFIX: &str = "litegen/video";

/// Default key prefix for images.
pub const IMAGE_PATH_PREFIX: &str = "litegen/images";

/// Where earlier versions kept images on litegen's own disk, and those a vendor
/// delivered late. Rows still name files there.
pub const EARLIER_IMAGE_PATH_PREFIX: &str = "litegen/image-results";

/// Where litegen keeps the files of generations, each generation's in a folder
/// called by its id. Beside them in the same store are uploads and published
/// references, which have a time and a way out of their own.
pub const RESULT_PREFIXES: [&str; 4] = [MODEL3D_PATH_PREFIX, VIDEO_PATH_PREFIX, IMAGE_PATH_PREFIX, EARLIER_IMAGE_PATH_PREFIX];

/// The generation whose file is at `key`. `None` for whatever else a store holds.
pub fn generation_of(key: &str) -> Option<&str> {
    let in_its_folder = RESULT_PREFIXES.into_iter().find_map(|prefix| key.strip_prefix(prefix)?.strip_prefix('/'))?;
    in_its_folder.split('/').next().filter(|id| !id.is_empty())
}

/// What a generation's files are called in a store: in a folder of their own,
/// called by its id, each with a tag in its name that nobody can work out from
/// the id. Ids stand in logs and reports, which more people read than may open
/// the files, and in the `public` mode whoever has a file's address opens it.
/// The tag is the same each time, so a delivery that is made again puts its
/// files where they were.
#[derive(Debug, Clone)]
pub struct FileNames {
    folder: String,
    tag: String,
}

impl FileNames {
    /// For the files of `generation_id`, under an app's own `path_prefix`, else
    /// under `medium` ([`IMAGE_PATH_PREFIX`] and the like).
    pub fn of(generation_id: &str, medium: &str, path_prefix: Option<&str>, signer: &dyn LinkSigning) -> Self {
        let prefix = path_prefix.unwrap_or(medium).trim_matches('/');
        Self { folder: format!("{prefix}/{generation_id}"), tag: signer.file_tag(generation_id) }
    }

    /// Test only: names in `folder` with the tag `t`.
    #[cfg(test)]
    pub(crate) fn tagged_t(folder: &str) -> Self {
        Self { folder: folder.into(), tag: "t".into() }
    }

    /// The key of the file `name`. Its extension comes from the caller, never
    /// from a content type.
    pub fn key(&self, name: &str, ext: &str) -> String {
        format!("{}/{name}-{}.{}", self.folder, self.tag, sanitize_model3d_format(ext))
    }
}

/// Normalise a provider-supplied container name into something safe to put in a
/// storage key and a public URL.
///
/// `Model3dFile.format` is a free-form string filled in by each adapter from
/// whatever the vendor said, and it is interpolated straight into an object key
/// — so a value containing `/` or `..` would rewrite the key's path. Lowercases
/// (vendors are inconsistent about `GLB` vs `glb`, and a case difference would
/// otherwise read as a second distinct container), and keeps only
/// `[a-z0-9]`. An empty or fully-rejected value becomes `bin`, which is wrong
/// but inert, rather than producing a key that ends in a bare dot.
pub fn sanitize_model3d_format(format: &str) -> String {
    let cleaned: String = format.trim().to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect();
    if cleaned.is_empty() {
        "bin".to_string()
    } else {
        cleaned
    }
}

/// The extension, and the `format` an asset reports, for an image of
/// `content_type`: png, jpg, webp, gif or svg, else png. Parameters
/// (`; charset=…`) and case are ignored.
pub fn image_format(content_type: &str) -> &'static str {
    match content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        _ => "png",
    }
}

/// The content type of an image whose asset says `format`: [`image_format`],
/// the other way round.
pub fn image_content_type(format: &str) -> &'static str {
    match format {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        _ => "image/png",
    }
}

/// The content type to store a 3D asset under.
///
/// Derived from the container rather than taken from the adapter, so two
/// adapters cannot tag the same format differently — the browser viewer and any
/// CDN in front of the bucket both key off this. The provider's own value is
/// the fallback for formats not listed here (textures and previews, mostly).
///
/// `fbx` and `ply` are deliberately absent: neither has an IANA registration,
/// and inventing one would be worse than `application/octet-stream`. `usdc` is
/// the same case, but listed: the IANA model registry (`model.csv`, checked
/// 2026-11-10) holds `vnd.usda` and `vnd.usdz+zip` and no type for a binary
/// USD crate, so it is `application/octet-stream` whatever the provider says.
pub fn model3d_content_type<'a>(format: &str, provider_value: &'a str) -> &'a str {
    match format {
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        "obj" => "model/obj",
        "mtl" => "model/mtl",
        "stl" => "model/stl",
        "3mf" => "model/3mf",
        "dae" => "model/vnd.collada+xml",
        "usdz" => "model/vnd.usdz+zip",
        "usda" => "model/vnd.usda",
        "usdc" => "application/octet-stream",
        "zip" => "application/zip",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        _ => provider_value,
    }
}

/// A file that is there for a while: a download on its way to a store, or a
/// write that is renamed into place once it is whole. Removed when dropped, on
/// every path, a failure included; after the rename there is nothing left to
/// remove.
#[derive(Debug)]
pub(crate) struct TempFile(std::path::PathBuf);

/// How the name of a file in the spool starts and ends: `sweep_spool` removes
/// only these.
pub const SPOOL_FILE_PREFIX: &str = "litegen-video-";
pub const SPOOL_FILE_SUFFIX: &str = ".part";

impl TempFile {
    pub(crate) fn at(path: std::path::PathBuf) -> Self {
        Self(path)
    }

    /// A new one in `dir`, open for writing, where bytes wait between their
    /// arrival and their store. A crash leaves it to `sweep_spool`.
    pub(crate) async fn spool(dir: &std::path::Path) -> std::io::Result<(Self, tokio::fs::File)> {
        let spool = Self::at(dir.join(format!("{SPOOL_FILE_PREFIX}{}{SPOOL_FILE_SUFFIX}", uuid::Uuid::new_v4().simple())));
        tokio::fs::create_dir_all(dir).await?;
        let file = tokio::fs::File::create(spool.path()).await?;
        Ok((spool, file))
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// What a file is called while [`write_whole`] writes it, after its own name.
const BEING_WRITTEN: &str = "tmp-";

/// Whether `name` is a file's that was being written: only a crash leaves one.
pub(crate) fn is_being_written(name: &str) -> bool {
    let id = name.rsplit_once('.').and_then(|(_, ext)| ext.strip_prefix(BEING_WRITTEN));
    id.is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Write `target` whole: `write` fills a file beside it, which goes in its
/// place once it is on disk. A reader never sees half a file, a power cut
/// leaves none, and a write that fails leaves nothing behind.
fn write_whole(target: &std::path::Path, write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> std::io::Result<()> {
    let aside = TempFile::at(target.with_extension(format!("{BEING_WRITTEN}{}", uuid::Uuid::new_v4().simple())));
    let mut file = std::fs::File::create(aside.path())?;
    write(&mut file)?;
    file.sync_all()?;
    drop(file);
    put_in_place(aside.path(), target)
}

/// Rename `from`, which is on disk, to `target`, and flush the directory: the
/// new name outlives a power cut as the bytes do.
fn put_in_place(from: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    std::fs::rename(from, target)?;
    // Not every filesystem flushes a directory; the file is there all the same.
    if let Some(dir) = target.parent().and_then(|dir| std::fs::File::open(dir).ok()) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Local (no-S3) asset store, on disk.
///
/// It writes the bytes under `root` and hands back an ABSOLUTE URL served by
/// `GET /v1/models3d/assets/{key}`. Clients fetch mesh URLs from their own
/// workers, where a relative path is indistinguishable from an outage.
///
/// On disk rather than in memory: chaining operations by generation id reads
/// stored sources back, and a restart between two steps must not lose them.
/// `proxy::retention` deletes what has had its time, and what nobody names.
pub struct LocalModel3dStorage {
    root: std::path::PathBuf,
    public_base_url: String,
}

impl LocalModel3dStorage {
    pub fn new(root: impl Into<std::path::PathBuf>, public_base_url: String) -> Self {
        Self { root: root.into(), public_base_url: public_base_url.trim_end_matches('/').to_string() }
    }

    /// Run `write`, which may take a while, on a thread for it.
    async fn writing(write: impl FnOnce() -> std::io::Result<()> + Send + 'static) -> Result<(), ImageStoreError> {
        tokio::task::spawn_blocking(write)
            .await
            .map_err(|e| ImageStoreError::UploadFailed(format!("local write task failed: {e}")))?
            .map_err(|e| ImageStoreError::UploadFailed(format!("local write failed: {e}")))
    }

    /// The file a key lives in, or an error for a key that is empty, absolute,
    /// or would leave `root` (`..`, `.`, empty segments, backslashes). Keys are
    /// minted by litegen, but an app's configured path prefix flows into them.
    fn path_for(&self, key: &str) -> Result<std::path::PathBuf, ImageStoreError> {
        let bad = || ImageStoreError::UploadFailed(format!("refusing storage key {key:?}"));
        if key.is_empty() || key.starts_with('/') || key.contains('\\') || key.contains('\0') {
            return Err(bad());
        }
        let mut path = self.root.clone();
        for seg in key.split('/') {
            if seg.is_empty() || seg == "." || seg == ".." {
                return Err(bad());
            }
            path.push(seg);
        }
        Ok(path)
    }
}

#[async_trait::async_trait]
impl ImageStorage for LocalModel3dStorage {
    async fn put(&self, key: &str, bytes: &bytes::Bytes, _content_type: &str) -> Result<String, ImageStoreError> {
        let path = self.path_for(key)?;
        let bytes = bytes.clone();
        Self::writing(move || {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            write_whole(&path, |file| std::io::Write::write_all(file, &bytes))
        })
        .await?;
        Ok(format!("{}/v1/models3d/assets/{}", self.public_base_url, key))
    }
    async fn delete(&self, key: &str) -> Result<(), ImageStoreError> {
        let path = self.path_for(key)?;
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(ImageStoreError::UploadFailed(format!("local delete failed: {e}"))),
        }
    }
    async fn get(&self, key: &str) -> Result<Option<(bytes::Bytes, String)>, ImageStoreError> {
        let path = self.path_for(key)?;
        match tokio::fs::read(&path).await {
            Ok(bytes) => {
                let ext = key.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
                let ct = model3d_content_type(ext, "application/octet-stream").to_string();
                Ok(Some((bytes::Bytes::from(bytes), ct)))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(ImageStoreError::UploadFailed(format!("local read failed: {e}"))),
        }
    }
    /// The file streamed from disk, [`STREAM_CHUNK`] at a time; a range is
    /// read by seeking, so only its bytes are read.
    async fn open(&self, key: &str, range: Option<ByteRange>) -> Result<Option<StoredFile>, ImageStoreError> {
        use futures::StreamExt;
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let failed = |e: std::io::Error| ImageStoreError::UploadFailed(format!("local read failed: {e}"));
        let path = self.path_for(key)?;
        let mut file = match tokio::fs::File::open(&path).await {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(failed(e)),
        };
        let meta = file.metadata().await.map_err(failed)?;
        if !meta.is_file() {
            return Err(failed(std::io::Error::other("not a regular file")));
        }
        let len = meta.len();
        let ext = key.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        let content_type = model3d_content_type(ext, "application/octet-stream").to_string();
        let (served, start, count) = match range.map(|r| r.resolve(len)) {
            None => (Served::Whole, 0, len),
            Some(Some((start, end))) => (Served::Part { start, end }, start, end - start + 1),
            Some(None) => {
                let body = futures::stream::empty().boxed();
                return Ok(Some(StoredFile { content_type, len: Some(len), served: Served::Unsatisfiable, accepts_ranges: true, body }));
            }
        };
        if start > 0 {
            file.seek(std::io::SeekFrom::Start(start)).await.map_err(failed)?;
        }
        let body = read_chunks(file.take(count));
        Ok(Some(StoredFile { content_type, len: Some(len), served, accepts_ranges: true, body }))
    }
    /// Moved into place by a rename (the spool is beside the files, on the
    /// same filesystem), else copied: a reader never sees a half-written file.
    async fn put_file(&self, key: &str, path: &std::path::Path, _content_type: &str) -> Result<String, ImageStoreError> {
        let (spooled, target) = (path.to_path_buf(), self.path_for(key)?);
        Self::writing(move || {
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut file = std::fs::File::open(&spooled)?;
            file.sync_all()?;
            // On another filesystem it can't be renamed: copied, then.
            put_in_place(&spooled, &target).or_else(|_| write_whole(&target, |copy| std::io::copy(&mut file, copy).map(|_| ())))
        })
        .await?;
        Ok(format!("{}/v1/models3d/assets/{}", self.public_base_url, key))
    }
    /// The files on this deployment's disk, wherever it is served from.
    fn id(&self) -> Option<String> {
        Some("local".into())
    }
    /// `<root>/litegen/.spool`: beside the files, never served (the asset
    /// route serves only result prefixes), and swept with them.
    fn spool_dir(&self) -> Option<std::path::PathBuf> {
        Some(self.root.join("litegen").join(".spool"))
    }
    fn url_of(&self, key: &str) -> Option<String> {
        self.path_for(key).ok()?;
        Some(format!("{}/v1/models3d/assets/{}", self.public_base_url, key))
    }
    /// The route is litegen's own, whatever address was in front of it when
    /// the URL was given: `server.public_base_url` may have changed since.
    fn key_of(&self, url: &str) -> Option<String> {
        let (_, key) = url.split_once("/v1/models3d/assets/")?;
        self.path_for(key).is_ok().then(|| key.to_string())
    }
    /// litegen's own asset route with an expiry and an HMAC over the key and
    /// that expiry, which the route checks before serving.
    async fn signed_url(&self, key: &str, ttl: std::time::Duration, signer: &dyn LinkSigning) -> Option<(String, chrono::DateTime<chrono::Utc>)> {
        self.path_for(key).ok()?;
        // Issued now, so a revocation (docs/storage-access.md) can end it.
        let issued = signer.now();
        let expires = issued + chrono::Duration::seconds(i64::try_from(ttl.as_secs()).ok()?);
        let expires = chrono::DateTime::from_timestamp(expires.timestamp(), 0)?;
        let query = signer.local_query(key, issued.timestamp_millis(), expires.timestamp());
        Some((format!("{}/v1/models3d/assets/{key}?{query}", self.public_base_url), expires))
    }
}
