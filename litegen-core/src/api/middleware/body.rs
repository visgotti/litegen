//! Request bodies, read within a budget of bytes and a deadline.
//!
//! A generation slot (`backpressure::InFlightLimit`) used to be taken before
//! the body was read, so a client that sent its body slowly, or not at all,
//! held a slot for as long as it liked: one such client per slot answered
//! everyone else 503. Bodies are now read first, each byte charged to a
//! budget as it arrives, and only a body that is all there takes a slot. How
//! much the budget is, `config::RequestMemory` says: a client that has sent
//! 10 bytes holds 1 KiB of it, and no slot. Each body has a deadline too
//! (408 `body_timeout`).
//!
//! A body is charged once. A layer that reads it before the handler (the
//! hook layer, the idempotency middleware) hands the request on carrying
//! [`BodyCharged`], and a later reader takes the bytes from memory without
//! charging them again. The charge lasts until the bytes and every request
//! carrying them are gone. A hook that replaces a body with a larger one is
//! not charged for the growth.
//!
//! What a request only names (an upload, a stored generation, a URL) is
//! charged to the same budget ([`Buffered::room`]): litegen holds it in memory
//! as it does a body, once for each time it is named. A request holds that
//! share beside its body's, and as long.
//!
//! What a body says is read here too ([`read_json`], [`Multipart`]), for
//! every layer that looks inside one: a hook is shown the request the
//! validator goes on to run, and an `Idempotency-Key` names it, so all of
//! them must read the same bytes the same way. `api::extract` reads the JSON
//! of every other route with it. The MCP endpoints hand their bodies to a
//! reader of their own, once they have passed the same count ([`survey`]).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes, HttpBody as _};
use axum::extract::Request;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures::StreamExt as _;
use serde_json::Value;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::api::errors::{error, error_body, retry_later};
use crate::api::middleware::validator::{err_body, shown};
use crate::shared::Throttle;
use crate::util::room::{NoRoom, Room};

/// The most a generation, quote or segmentation body may be.
pub const MAX_GENERATION_BODY: usize = 25 * 1024 * 1024;

/// The budget's unit: one permit is one KiB of body.
const KIB: usize = 1024;

/// The bytes request bodies may hold in memory at once, and how long one body
/// may take to arrive.
pub struct BodyBudget {
    all: Arc<Pool>,
    /// What the files that requests name may take of it: three quarters. So
    /// they never turn everybody's bodies away.
    files: Arc<Pool>,
    timeout: Duration,
}

/// Room in memory, counted in KiB.
struct Pool {
    /// What it is for, as the log says it.
    of: &'static str,
    kib: Arc<Semaphore>,
    /// How many KiB it is in all.
    size: usize,
    /// Lets the log say that it is full.
    said: Throttle,
}

impl Pool {
    fn new(of: &'static str, kib: usize) -> Arc<Self> {
        Arc::new(Self { of, kib: Arc::new(Semaphore::new(kib)), size: kib, said: Throttle::new() })
    }

    /// Room for `more` KiB, or none: which the log says, once a minute.
    fn take(&self, more: usize) -> Result<OwnedSemaphorePermit, BodyError> {
        let taken = u32::try_from(more).ok().and_then(|more| self.kib.clone().try_acquire_many_owned(more).ok());
        taken.ok_or_else(|| {
            if self.said.due(Instant::now()) {
                let (held, of) = ((self.size - self.kib.available_permits()) / KIB, self.size / KIB);
                tracing::warn!(held_mib = held, of_mib = of, "no room for more {}: answering 503 server_at_capacity (docs/RUNBOOK.md)", self.of);
            }
            BodyError::Busy
        })
    }
}

/// A share of a [`Pool`], which grows with what it is held for: a body as it
/// arrives, or the files a request names.
struct Charge {
    pool: Arc<Pool>,
    /// The most it holds, in KiB, whatever it is asked for.
    most: usize,
    held: Option<OwnedSemaphorePermit>,
}

impl Charge {
    /// Hold room for `bytes` in all, before they are read.
    fn grow_to(&mut self, bytes: u64) -> Result<(), BodyError> {
        let needed = usize::try_from(bytes.div_ceil(KIB as u64)).unwrap_or(usize::MAX).min(self.most);
        let more = needed.saturating_sub(self.held());
        if more == 0 {
            return Ok(());
        }
        let grown = self.pool.take(more)?;
        match self.held.as_mut() {
            Some(held) => held.merge(grown),
            None => self.held = Some(grown),
        }
        Ok(())
    }

    /// How many KiB it holds.
    fn held(&self) -> usize {
        self.held.as_ref().map_or(0, |held| held.num_permits())
    }
}

/// Room of a budget's for something that litegen made.
pub struct Held(Charge);

impl Held {
    /// Room for `bytes` from here on, more or less than there was.
    pub fn fit(&mut self, bytes: usize) -> Result<(), BodyError> {
        let over = self.0.held().saturating_sub(bytes.div_ceil(KIB));
        if let Some(held) = self.0.held.as_mut() {
            drop(held.split(over));
        }
        self.0.grow_to(bytes as u64)
    }
}

/// What litegen holds for a request beside its body: the files it names, and
/// what its JSON was parsed into or it is answered with. Both take a share of
/// the budget; the files one of their part of it too, so that they never turn a
/// prompt away.
struct Named {
    /// The files' bytes, in all.
    bytes: u64,
    /// The most its JSON takes parsed, and what it is answered with.
    parsed: u64,
    /// What its vendor's request holds of the files once more.
    copies: u64,
    charge: Charge,
    of_files: Charge,
}

impl Named {
    /// Hold `to` bytes of a file of which `from` are held. Once the share is
    /// full no other file is begun. One that has begun is held whole, however
    /// large it is, or a small server could take no large file at all.
    fn grow(&mut self, from: u64, to: u64) -> Result<(), NoRoom> {
        // Whatever copies there are of them, and whatever the JSON holds.
        if from == 0 && self.bytes > 0 && self.bytes.div_ceil(KIB as u64) >= self.charge.most as u64 {
            return Err(NoRoom::ForOneRequest { most: (self.charge.most as u64).saturating_mul(KIB as u64) });
        }
        self.hold(self.bytes.saturating_add(to.saturating_sub(from)), self.copies)
    }

    /// Hold `more` bytes of copies of the files, or of an image in the body.
    /// They share the files' part of the budget.
    fn copy(&mut self, more: u64) -> Result<(), NoRoom> {
        self.hold(self.bytes, self.copies.saturating_add(more))
    }

    /// Hold `bytes` of files and `copies` of them, in all.
    fn hold(&mut self, bytes: u64, copies: u64) -> Result<(), NoRoom> {
        let files = bytes.saturating_add(copies);
        self.of_files.grow_to(files).and_then(|()| self.charge.grow_to(files.saturating_add(self.parsed))).map_err(|_| NoRoom::Now)?;
        (self.bytes, self.copies) = (bytes, copies);
        Ok(())
    }

    /// Hold `more` bytes of what its JSON is parsed into, or of its answer.
    fn parse(&mut self, more: u64) -> Result<(), NoRoom> {
        let parsed = self.parsed.saturating_add(more);
        self.charge.grow_to(self.bytes.saturating_add(self.copies).saturating_add(parsed)).map_err(|_| NoRoom::Now)?;
        self.parsed = parsed;
        Ok(())
    }
}

/// The room for the files a request names.
struct Files(Arc<Mutex<Named>>);

impl crate::util::room::Holder for Files {
    fn grow(&self, from: u64, to: u64) -> Result<(), NoRoom> {
        crate::util::locked(&self.0).grow(from, to)
    }

    fn copy(&self, bytes: u64) -> Result<(), NoRoom> {
        crate::util::locked(&self.0).copy(bytes)
    }
}

/// What a request holds of its budget, for its body and for what it names,
/// until the bytes and every request carrying them are gone. A request that
/// carries one has had its body read and charged; a later reader takes it from
/// memory without charging again.
#[derive(Clone)]
pub struct BodyCharged {
    /// Never read: held so the charge lasts as long as any holder.
    _body: Arc<Charge>,
    named: Arc<Mutex<Named>>,
}

/// The share of the budget that a request's body has until the request is
/// answered, for a reader that hands on only what the body says
/// ([`crate::api::extract::ApiJson`]). [`until_answered`] gives it to a request.
#[derive(Clone, Default)]
pub(crate) struct UntilAnswered(Arc<Mutex<Option<BodyCharged>>>);

impl UntilAnswered {
    pub(crate) fn keep(&self, charged: BodyCharged) {
        *crate::util::locked(&self.0) = Some(charged);
    }
}

/// Answer `req`, and give back what its body holds of the budget then.
pub(crate) async fn until_answered(mut req: Request, next: axum::middleware::Next) -> Response {
    let held = UntilAnswered::default();
    req.extensions_mut().insert(held.clone());
    let answer = next.run(req).await;
    drop(held);
    answer
}

/// A body read in full, with its share of the budget.
pub struct Buffered {
    pub bytes: Bytes,
    charged: BodyCharged,
}

impl std::fmt::Debug for Buffered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Buffered({} bytes)", self.bytes.len())
    }
}

/// Why a body was not read.
#[derive(Debug)]
pub enum BodyError {
    /// Over the limit, as declared or as sent: 413 `body_too_large`.
    TooLarge { limit: usize },
    /// Not all there within the deadline: 408 `body_timeout`.
    TimedOut(Duration),
    /// The budget is spent: 503 `server_at_capacity`, with `Retry-After`.
    Busy,
    /// It broke off, or its framing was bad: 400 `body_unreadable`.
    Unreadable(String),
}

impl BodyError {
    pub fn status(&self) -> StatusCode {
        match self {
            BodyError::TooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            BodyError::TimedOut(_) => StatusCode::REQUEST_TIMEOUT,
            BodyError::Busy => StatusCode::SERVICE_UNAVAILABLE,
            BodyError::Unreadable(_) => StatusCode::BAD_REQUEST,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            BodyError::TooLarge { .. } => "body_too_large",
            BodyError::TimedOut(_) => "body_timeout",
            BodyError::Busy => "server_at_capacity",
            BodyError::Unreadable(_) => "body_unreadable",
        }
    }

    pub fn message(&self) -> String {
        match self {
            BodyError::TooLarge { limit } => format!("body is over the {limit}-byte limit"),
            BodyError::TimedOut(d) => format!("the request body did not arrive within {} s", d.as_secs_f64()),
            BodyError::Busy => "server at capacity, retry shortly".to_string(),
            BodyError::Unreadable(why) => format!("the request body could not be read: {why}"),
        }
    }
}

/// The API's error shape, with `Retry-After: 1` on a 503.
impl IntoResponse for BodyError {
    fn into_response(self) -> Response {
        match self {
            BodyError::Busy => retry_later(self.status(), self.code(), &self.message(), 1),
            _ => error(self.status(), self.code(), &self.message()),
        }
    }
}

impl BodyBudget {
    /// Room for `bodies` bodies of up to `per_body` bytes each. At least one
    /// always fits.
    #[cfg(test)]
    pub(crate) fn new(bodies: usize, per_body: usize, timeout: Duration) -> Self {
        Self::of_bytes("request bodies", bodies.max(1).saturating_mul(per_body) as u64, timeout)
    }

    /// Room for `bytes` in all of `what`, as the log names them when there is
    /// none, each body to arrive within `timeout`. A budget past what a
    /// semaphore can count is clamped to the most it can.
    pub fn of_bytes(what: &'static str, bytes: u64, timeout: Duration) -> Self {
        let kib = usize::try_from(bytes.div_ceil(KIB as u64)).unwrap_or(usize::MAX).min(Semaphore::MAX_PERMITS);
        Self { all: Pool::new(what, kib), files: Pool::new("files that requests name", kib / 4 * 3 + kib % 4), timeout }
    }

    /// The same, for requests whose files nobody else's are among: the log
    /// names those `files`.
    pub fn with_files_of_its_own(mut self, files: &'static str) -> Self {
        self.files = Pool::new(files, self.files.size);
        self
    }

    /// Room for `bytes` that are in memory already, or will be, for as long as
    /// what is answered lives.
    pub fn hold(&self, bytes: usize) -> Result<Held, BodyError> {
        let mut held = Held(Charge { pool: self.all.clone(), most: self.all.size, held: None });
        held.fit(bytes)?;
        Ok(held)
    }

    /// How long one body may take to arrive.
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Read `body` in full, up to `limit` bytes, within the deadline, charging
    /// each byte to the budget as it arrives. A body that declares more than
    /// `limit` is refused before a byte is read.
    pub async fn read(&self, body: Body, limit: usize) -> Result<Buffered, BodyError> {
        if body.size_hint().lower() > limit as u64 {
            return Err(BodyError::TooLarge { limit });
        }
        let read = async move {
            let mut stream = body.into_data_stream();
            // One buffer, never the chunks as they came: a chunk of one byte
            // is charged as one and held as far more.
            let mut arrived: Vec<u8> = Vec::new();
            let size = self.all.size;
            let mut charge = Charge { pool: self.all.clone(), most: size, held: None };
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|e| BodyError::Unreadable(e.to_string()))?;
                let total = arrived.len().saturating_add(chunk.len());
                if total > limit {
                    return Err(BodyError::TooLarge { limit });
                }
                charge.grow_to(total as u64)?;
                arrived.extend_from_slice(&chunk);
            }
            // The files its request names may take half the budget, so that
            // one request leaves room for others, and no more than its body
            // has left of it: an idle server always has room for both.
            let most = (size / 2).min(size - charge.held());
            let share = |pool: &Arc<Pool>| Charge { pool: pool.clone(), most, held: None };
            let named = Named { bytes: 0, parsed: 0, copies: 0, charge: share(&self.all), of_files: share(&self.files) };
            // It grew by doubling, so half of it may be empty, and uncounted.
            arrived.shrink_to_fit();
            Ok(Buffered { bytes: arrived.into(), charged: BodyCharged { _body: Arc::new(charge), named: Arc::new(Mutex::new(named)) } })
        };
        match tokio::time::timeout(self.timeout, read).await {
            Ok(read) => read,
            // What had arrived goes back to the budget with the dropped read.
            Err(_) => Err(BodyError::TimedOut(self.timeout)),
        }
    }

    /// Read `req`'s body in full, up to `limit` bytes. One that an earlier
    /// reader charged (it carries [`BodyCharged`]) is in memory already: it is
    /// read without charging again, and the bytes keep that charge.
    pub async fn read_request(&self, req: Request, limit: usize) -> Result<(Parts, Buffered), BodyError> {
        let (parts, body) = req.into_parts();
        let read = match parts.extensions.get::<BodyCharged>().cloned() {
            Some(charged) => {
                let bytes = axum::body::to_bytes(body, limit).await.map_err(|_| BodyError::TooLarge { limit })?;
                Buffered { bytes, charged }
            }
            None => self.read(body, limit).await?,
        };
        Ok((parts, read))
    }
}

impl Buffered {
    /// Its share of the budget, for a request that carries these bytes on.
    pub fn charged(&self) -> BodyCharged {
        self.charged.clone()
    }

    /// Room for the files its request names, in the same budget, held until
    /// the request ends.
    pub fn room(&self) -> Room {
        Room::new(Files(self.charged.named.clone()))
    }

    /// Room for what litegen itself answers its request with, held until the
    /// request ends. It is the body's own, so it needs none of the room for
    /// files.
    pub fn own_room(&self) -> Room {
        let named = self.charged.named.clone();
        Room::new(move |from, to| crate::util::locked(&named).parse(to - from))
    }

    /// Room for what its JSON is parsed into, which takes far more memory than
    /// its text ([`Survey::parsed`]) and lives as long as the request. It is
    /// the body's own, so it needs none of the room for files.
    pub fn hold_parsed(&self, bytes: u64) -> Result<(), NoRoom> {
        crate::util::locked(&self.charged.named).parse(bytes)
    }

    /// `text`, the body or a part of it, as [`read_json`] reads it, with room
    /// for what it is parsed into.
    pub fn json(&self, text: &[u8]) -> Result<Result<Value, UnreadableBody>, NoRoom> {
        crate::util::blocking::cpu_heavy(text.len(), || match survey(text) {
            Ok(found) => self.hold_parsed(found.parsed()).map(|()| found.read(text)),
            Err(why) => Ok(Err(why)),
        })
    }

    /// The request again, carrying these bytes and their charge.
    pub fn into_request(self, mut parts: Parts) -> Request {
        parts.extensions.insert(self.charged);
        Request::from_parts(parts, Body::from(self.bytes))
    }
}

// ─── What a body says ─────────────────────────────────────────────────────────

/// The most values a JSON body may hold: each object, list, string, number,
/// `true`, `false` and `null` in it is one. Parsed, a value takes far more
/// memory than its text: `{"":0}` is 6 bytes in a body and over 600 as a
/// [`Value`], so 25 MiB of them took 2.4 GiB. A real request holds some tens
/// of values, and one with a long list some hundreds.
pub const MAX_JSON_VALUES: usize = 50_000;

/// The most parts a multipart request may have. The model that takes the most
/// references takes a few tens.
const MAX_PARTS: usize = 256;

/// The most memory a value of a JSON body takes once it is parsed: what
/// `{"":0}` does.
const BYTES_A_VALUE: u64 = 640;

/// Why a body that arrived whole is no request litegen can run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnreadableBody {
    /// 400 `malformed_request`.
    NotJson(String),
    /// 400 `malformed_multipart`.
    NotMultipart(String),
    /// More than [`MAX_JSON_VALUES`]: 413 `too_many_values`.
    TooManyValues,
    /// A string with U+0000 in it, which Postgres can't store: 400
    /// `nul_character`, naming the field that holds it.
    Nul { field: String },
}

impl UnreadableBody {
    pub fn status(&self) -> StatusCode {
        match self {
            UnreadableBody::TooManyValues => StatusCode::PAYLOAD_TOO_LARGE,
            _ => StatusCode::BAD_REQUEST,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            UnreadableBody::NotJson(_) => "malformed_request",
            UnreadableBody::NotMultipart(_) => "malformed_multipart",
            UnreadableBody::TooManyValues => "too_many_values",
            UnreadableBody::Nul { .. } => "nul_character",
        }
    }

    pub fn message(&self) -> String {
        match self {
            UnreadableBody::NotJson(why) | UnreadableBody::NotMultipart(why) => why.clone(),
            UnreadableBody::TooManyValues => format!("the request holds more than {MAX_JSON_VALUES} JSON values"),
            UnreadableBody::Nul { field } if field.is_empty() => "a field's name holds the character U+0000, which litegen can't store".into(),
            UnreadableBody::Nul { field } => format!("{field} holds the character U+0000, which litegen can't store"),
        }
    }

    /// The field at fault, by its path in the request.
    pub fn param(&self) -> Option<&str> {
        match self {
            UnreadableBody::Nul { field } => Some(field.as_str()).filter(|f| !f.is_empty()),
            _ => None,
        }
    }

    /// The error body of a generation route: the validator's, but where only
    /// the request's size is wrong with it.
    pub fn body(&self) -> Value {
        match self {
            UnreadableBody::TooManyValues => error_body(self.status(), self.code(), &self.message()),
            _ => err_body(self.code(), &self.message(), self.param(), ""),
        }
    }
}

impl IntoResponse for UnreadableBody {
    fn into_response(self) -> Response {
        (self.status(), axum::Json(self.body())).into_response()
    }
}

/// `text` as JSON, once it is known to hold no more values than a request may
/// ([`MAX_JSON_VALUES`]) and no U+0000. Off the async workers when it is
/// large.
pub fn read_json(text: &[u8]) -> Result<Value, UnreadableBody> {
    crate::util::blocking::cpu_heavy(text.len(), || survey(text)?.read(text))
}

/// What [`survey`] found in a JSON body.
pub struct Survey {
    /// How many values it has, at most.
    values: usize,
    /// Whether it has `\u0000` anywhere.
    escaped_nul: bool,
}

impl Survey {
    /// The most memory it takes parsed, beside the length of its text.
    pub fn parsed(&self) -> u64 {
        self.values as u64 * BYTES_A_VALUE
    }

    /// `text`, which it was made of, as JSON with no U+0000 in it.
    fn read(&self, text: &[u8]) -> Result<Value, UnreadableBody> {
        let json: Value = serde_json::from_slice(text).map_err(|e| UnreadableBody::NotJson(e.to_string()))?;
        // The bare byte is no JSON, so only the escape can bring one in.
        if self.escaped_nul {
            if let Some(path) = nul_in(&json) {
                return Err(UnreadableBody::Nul { field: path.strip_prefix('.').unwrap_or(&path).to_string() });
            }
        }
        Ok(json)
    }
}

/// Refuses `text` if it is JSON of more values than a request may hold
/// ([`MAX_JSON_VALUES`]), and says what else it found, from one
/// pass that builds nothing: what a body goes through before any reader of
/// JSON is handed it. A list or an object opens with a bracket and parts its
/// entries with commas, so what stands outside the strings bounds the count.
pub fn survey(text: &[u8]) -> Result<Survey, UnreadableBody> {
    let (mut values, mut escaped_nul) = (1usize, false);
    let mut rest = text.iter();
    while let Some(byte) = rest.next() {
        match byte {
            b',' | b'[' | b'{' => {
                values += 1;
                if values > MAX_JSON_VALUES {
                    return Err(UnreadableBody::TooManyValues);
                }
            }
            // Through the string, past what its backslashes escape.
            b'"' => {
                while let Some(byte) = rest.find(|b| matches!(b, b'"' | b'\\')) {
                    if *byte == b'"' {
                        break;
                    }
                    escaped_nul |= rest.as_slice().starts_with(b"u0000");
                    rest.next();
                }
            }
            _ => {}
        }
    }
    Ok(Survey { values, escaped_nul })
}

/// The path from `value` to a string in it with U+0000 in it: `.extra.list[1]`.
/// A key that has one is named by the object it is in. Nothing is written
/// until the string is found, and then on the way back from it, once, with a
/// long name cut as the validator cuts one.
fn nul_in(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => text.contains('\0').then(String::new),
        Value::Array(items) => items.iter().enumerate().find_map(|(i, item)| Some(format!("[{i}]{}", nul_in(item)?))),
        Value::Object(fields) => fields.iter().find_map(|(key, value)| {
            if key.contains('\0') {
                return Some(String::new());
            }
            let rest = nul_in(value)?;
            Some(format!(".{}{rest}", shown(key)))
        }),
        _ => None,
    }
}

/// One part of a multipart request.
#[derive(Debug, Clone)]
pub struct Part {
    pub name: String,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub data: Bytes,
}

/// A multipart request (`multipart/form-data`), its parts in order.
#[derive(Debug, Clone)]
pub struct Multipart {
    pub boundary: String,
    pub parts: Vec<Part>,
}

impl Multipart {
    /// Whether a `Content-Type` announces one.
    pub fn is(content_type: &str) -> bool {
        const FORM: &str = "multipart/form-data";
        content_type.trim_start().get(..FORM.len()).is_some_and(|kind| kind.eq_ignore_ascii_case(FORM))
    }

    /// The boundary a form's `Content-Type` gives. One with a character such
    /// as `=` in it has to be quoted, and clients send it bare all the same:
    /// it is taken as it stands, up to the next `;`.
    pub fn boundary(content_type: &str) -> Result<String, UnreadableBody> {
        let bare = || {
            let mut params = content_type.split(';').skip(1).filter_map(|param| param.split_once('='));
            params.find(|(name, _)| name.trim().eq_ignore_ascii_case("boundary")).map(|(_, value)| value.trim().trim_matches('"').to_string())
        };
        let given = multer::parse_boundary(content_type).ok().or_else(bare);
        given.filter(|boundary| !boundary.is_empty()).ok_or_else(|| UnreadableBody::NotMultipart("missing boundary".into()))
    }

    /// The whole of `body`, in parts, which share one copy of it.
    pub async fn read(content_type: &str, body: Bytes) -> Result<Self, UnreadableBody> {
        let unreadable = |e: multer::Error| UnreadableBody::NotMultipart(e.to_string());
        let boundary = Self::boundary(content_type)?;
        let stream = futures::stream::once(async move { Ok::<_, std::convert::Infallible>(body) });
        let mut fields = multer::Multipart::new(stream, boundary.clone());
        let mut parts = Vec::new();
        while let Some(field) = fields.next_field().await.map_err(unreadable)? {
            if parts.len() == MAX_PARTS {
                return Err(UnreadableBody::NotMultipart(format!("a multipart request has at most {MAX_PARTS} parts")));
            }
            let name = field.name().unwrap_or("").to_string();
            let filename = field.file_name().map(str::to_string);
            let content_type = field.content_type().map(|m| m.to_string());
            let data = field.bytes().await.map_err(unreadable)?;
            parts.push(Part { name, filename, content_type, data });
        }
        Ok(Self { boundary, parts })
    }

    /// Its `request` part, the request itself, as JSON. Of several, the last.
    pub fn request(&self) -> Result<Value, UnreadableBody> {
        read_json(self.request_text()?)
    }

    /// Its text, before it is read.
    pub fn request_text(&self) -> Result<&[u8], UnreadableBody> {
        let part = self.parts.iter().rev().find(|part| part.name == "request");
        Ok(&part.ok_or_else(|| UnreadableBody::NotMultipart("missing 'request' part".into()))?.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::task::{Context, Poll};

    use futures::StreamExt;
    use hyper::body::{Frame, SizeHint};

    const MIB: usize = 1024 * 1024;
    const LONG: Duration = Duration::from_secs(60);

    /// A body that sends `first`, and then nothing more, ever.
    fn stalled(first: Bytes) -> Body {
        Body::from_stream(futures::stream::once(async move { Ok::<_, std::io::Error>(first) }).chain(futures::stream::pending()))
    }

    /// A body that says it is `declared` bytes long, sends `first` and ends
    /// (or stalls, when `then_stall`). `polled` says whether it was read at all.
    struct Declared {
        declared: u64,
        first: Option<Bytes>,
        then_stall: bool,
        polled: Arc<AtomicBool>,
    }

    impl hyper::body::Body for Declared {
        type Data = Bytes;
        type Error = std::io::Error;

        fn poll_frame(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
            self.polled.store(true, Ordering::SeqCst);
            match self.first.take() {
                Some(bytes) => Poll::Ready(Some(Ok(Frame::data(bytes)))),
                None if self.then_stall => Poll::Pending,
                None => Poll::Ready(None),
            }
        }

        fn size_hint(&self) -> SizeHint {
            SizeHint::with_exact(self.declared)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_that_stalls_past_its_deadline_is_408_and_gives_back_its_bytes() {
        let budget = BodyBudget::new(1, 20 * MIB, Duration::from_secs(2));
        let read = tokio::time::timeout(LONG, budget.read(stalled(Bytes::from(vec![b'x'; 10 * MIB])), 20 * MIB)).await;
        let Ok(read) = read else { panic!("the stalled read was never answered") };
        assert!(matches!(read, Err(BodyError::TimedOut(d)) if d == Duration::from_secs(2)), "{read:?}");
        let again = budget.read(Body::from(vec![b'y'; 20 * MIB]), 20 * MIB).await;
        assert!(again.is_ok(), "the 10 MiB that arrived went back to the budget: {again:?}");
    }

    /// A guard: green before and after the budget, since a body that has
    /// sent 10 bytes must never stand for the 25 MiB it declared.
    #[tokio::test]
    async fn the_budget_counts_the_bytes_that_arrived_not_the_declared_length() {
        let budget = Arc::new(BodyBudget::new(1, MAX_GENERATION_BODY, LONG));
        let polled = Arc::new(AtomicBool::new(false));
        let declared = Declared { declared: MAX_GENERATION_BODY as u64, first: Some(Bytes::from_static(b"0123456789")), then_stall: true, polled: polled.clone() };
        let stalled_read = {
            let budget = budget.clone();
            tokio::spawn(async move { budget.read(Body::new(declared), MAX_GENERATION_BODY).await })
        };
        while !polled.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
        let second = budget.read(Body::from(vec![b'x'; 20 * MIB]), MAX_GENERATION_BODY).await;
        stalled_read.abort();
        assert!(second.is_ok(), "{second:?}");
    }

    #[tokio::test]
    async fn a_body_declared_over_the_limit_is_413_before_a_byte_is_read() {
        let budget = BodyBudget::new(1, MAX_GENERATION_BODY, LONG);
        let polled = Arc::new(AtomicBool::new(false));
        let declared = Declared { declared: MAX_GENERATION_BODY as u64 + 1, first: Some(Bytes::from_static(b"x")), then_stall: false, polled: polled.clone() };
        let read = budget.read(Body::new(declared), MAX_GENERATION_BODY).await;
        assert!(matches!(read, Err(BodyError::TooLarge { limit: MAX_GENERATION_BODY })), "{read:?}");
        assert!(!polled.load(Ordering::SeqCst), "the body was read");
    }

    #[tokio::test]
    async fn when_the_budget_is_spent_a_read_answers_503() {
        let budget = BodyBudget::new(1, MAX_GENERATION_BODY, LONG);
        let first = budget.read(Body::from(vec![b'x'; 20 * MIB]), MAX_GENERATION_BODY).await.expect("the first body fits");
        let second = budget.read(Body::from(vec![b'y'; 20 * MIB]), MAX_GENERATION_BODY).await;
        assert!(matches!(second, Err(BodyError::Busy)), "{second:?}");
        drop(first);
        let third = budget.read(Body::from(vec![b'z'; 20 * MIB]), MAX_GENERATION_BODY).await;
        assert!(third.is_ok(), "the first body's bytes went back to the budget: {third:?}");
    }

    #[tokio::test]
    async fn a_body_that_breaks_off_is_400_body_unreadable() {
        let budget = BodyBudget::new(1, MAX_GENERATION_BODY, LONG);
        let chunks = vec![
            Ok(Bytes::from_static(b"{\"model\":")),
            Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "the client went away")),
        ];
        let read = budget.read(Body::from_stream(futures::stream::iter(chunks)), MAX_GENERATION_BODY).await;
        assert!(matches!(&read, Err(BodyError::Unreadable(why)) if why.contains("the client went away")), "{read:?}");
    }

    /// A body a layer read and handed on (the hook layer, the idempotency
    /// middleware) is charged once, and stays charged until the last holder of
    /// its bytes is gone.
    #[tokio::test]
    async fn a_request_read_twice_is_charged_once_until_its_bytes_are_gone() {
        let budget = BodyBudget::new(1, MAX_GENERATION_BODY, LONG);
        let req = Request::post("/v1/images/generations").body(Body::from(vec![b'x'; 20 * MIB])).unwrap();
        let (parts, first) = budget.read_request(req, MAX_GENERATION_BODY).await.unwrap();
        let handed_on = first.into_request(parts);
        let (_, again) = budget.read_request(handed_on, MAX_GENERATION_BODY).await.expect("read from memory, not charged again");
        assert_eq!(again.bytes.len(), 20 * MIB);
        let other = budget.read(Body::from(vec![b'y'; 20 * MIB]), MAX_GENERATION_BODY).await;
        assert!(matches!(other, Err(BodyError::Busy)), "the bytes handed on are still charged: {other:?}");
        drop(again);
        let other = budget.read(Body::from(vec![b'y'; 20 * MIB]), MAX_GENERATION_BODY).await;
        assert!(other.is_ok(), "and given back once they are gone: {other:?}");
    }

    /// A guard: a `max_in_flight` far past what a semaphore can count is a
    /// budget of the most it can, never a panic at startup.
    #[test]
    fn a_budget_past_what_a_semaphore_holds_is_clamped() {
        let _ = BodyBudget::new(usize::MAX, MAX_GENERATION_BODY, LONG);
        let _ = BodyBudget::new(0, MAX_GENERATION_BODY, LONG);
    }

    /// A request with a body of one KiB, read within `budget`.
    async fn a_request(budget: &BodyBudget) -> Buffered {
        budget.read(Body::from(vec![b'x'; KIB]), KIB).await.unwrap()
    }

    /// What a request names is held
    /// in memory like its body, so it is charged alike, each file and each copy
    /// of one, and the share goes back when the request ends: not when a file
    /// has been read, for a copy of it lives on.
    #[tokio::test]
    async fn what_a_request_names_holds_its_share_until_the_request_ends() {
        let budget = BodyBudget::new(4, MIB, LONG);
        let free = || budget.all.kib.available_permits();
        let request = a_request(&budget).await;
        assert_eq!(free(), 4 * KIB - 1);
        let (room, mib) = (request.room(), MIB as u64);
        room.grow(0, mib + 1).unwrap();
        assert_eq!(free(), 3 * KIB - 2, "a part of a KiB is a whole one");
        room.grow(mib + 1, mib + KIB as u64).unwrap();
        room.grow(5, 4).unwrap();
        assert_eq!(free(), 3 * KIB - 2, "it is counted in bytes, and never given back early");
        request.room().grow(0, 10).unwrap();
        assert_eq!(free(), 3 * KIB - 3, "a request has one share, whoever asks for it");
        // Handed on, as the hook layer hands a request on, and read again, it
        // has the share it had.
        let (parts, _) = Request::new(Body::empty()).into_parts();
        let (_, again) = budget.read_request(request.into_request(parts), KIB).await.unwrap();
        drop(room);
        again.room().grow(0, KIB as u64).unwrap();
        assert_eq!(free(), 3 * KIB - 4);
        drop(again);
        assert_eq!(free(), 4 * KIB);
    }

    /// Two reasons there is no room, and only one of them passes.
    #[tokio::test]
    async fn no_file_is_begun_past_a_requests_share_and_a_large_one_is_never_locked_out() {
        let budget = BodyBudget::new(4, MIB, LONG);
        let (a, b, c) = (a_request(&budget).await, a_request(&budget).await, a_request(&budget).await);
        // Larger than the whole budget, and it arrives in pieces: it is taken
        // whole, for half the budget. A second file of its request isn't.
        let (large, mib) = (a.room(), MIB as u64);
        for (from, to) in [(0, mib), (mib, 3 * mib), (3 * mib, 100 * mib)] {
            large.grow(from, to).unwrap();
        }
        assert_eq!(budget.all.kib.available_permits(), 2 * KIB - 3);
        assert_eq!(large.grow(0, 1), Err(NoRoom::ForOneRequest { most: 2 * mib }));
        // What is left for files is another request's, and then there is none.
        b.room().grow(0, mib).unwrap();
        assert_eq!(c.room().grow(0, 1), Err(NoRoom::Now));
        drop((a, large));
        c.room().grow(0, mib).unwrap();
    }

    /// What a vendor's request copies of a request's images counts in the
    /// budget everybody shares, and makes no file one too many: another may
    /// still be named beside them.
    #[tokio::test]
    async fn copies_of_a_requests_files_count_and_refuse_no_other_file() {
        let budget = BodyBudget::new(4, MIB, LONG);
        let (a, b, mib) = (a_request(&budget).await, a_request(&budget).await, MIB as u64);
        let room = a.room();
        room.grow(0, mib / 2).unwrap();
        room.copy(3 * mib).unwrap();
        assert_eq!(b.room().grow(0, 2 * mib), Err(NoRoom::Now), "what a request holds of copies, nobody else has");
        assert_eq!((room.grow(0, mib / 2), room.grow(0, mib)), (Ok(()), Ok(())), "two more files, below what one request may name");
        assert_eq!(room.grow(0, 1), Err(NoRoom::ForOneRequest { most: 2 * mib }));
        drop((a, room));
        assert_eq!(b.room().grow(0, 2 * mib), Ok(()));
    }

    /// The files that requests name leave a quarter of the budget to bodies:
    /// two requests that name one upload thirty times would have turned away
    /// everybody's, a prompt of 200 bytes too.
    #[tokio::test]
    async fn the_files_requests_name_leave_room_for_everybodys_bodies() {
        let budget = BodyBudget::new(4, MIB, LONG);
        let (a, b, c) = (a_request(&budget).await, a_request(&budget).await, a_request(&budget).await);
        a.room().grow(0, 2 * MIB as u64).unwrap();
        b.room().grow(0, MIB as u64).unwrap();
        assert_eq!(c.room().grow(0, 1), Err(NoRoom::Now));
        let body = budget.read(Body::from(vec![b'x'; MIB - 3 * KIB]), MIB).await;
        assert!(body.is_ok(), "{body:?}");
        drop(b);
        c.room().grow(0, 1).unwrap();
    }

    /// What litegen itself answers a request with is the request's own, as what
    /// its JSON is parsed into is: with the room for files gone, it is answered
    /// all the same.
    #[tokio::test]
    async fn what_a_request_is_answered_with_needs_none_of_the_room_for_files() {
        let budget = BodyBudget::new(4, MIB, LONG);
        let (a, b, c) = (a_request(&budget).await, a_request(&budget).await, a_request(&budget).await);
        a.room().grow(0, 2 * MIB as u64).unwrap();
        b.room().grow(0, MIB as u64).unwrap();
        assert_eq!(c.room().grow(0, 1), Err(NoRoom::Now));
        assert_eq!(c.own_room().grow(0, 100 * KIB as u64), Ok(()));
        assert_eq!(budget.all.kib.available_permits(), KIB - 3 - 100);
        drop(c);
        assert_eq!(budget.all.kib.available_permits(), KIB - 2, "until it ends");
    }

    /// The files a request names and its own body fit into the budget
    /// together: were the first told to try again shortly, it would be told so
    /// for ever by the smallest server, with nothing else in hand.
    #[tokio::test]
    async fn an_idle_server_has_room_for_a_large_body_and_a_file_it_names() {
        let budget = BodyBudget::new(1, MIB, LONG);
        for (body, most) in [(MIB - 100 * KIB, 100), (MIB, 0)] {
            let request = budget.read(Body::from(vec![b'x'; body]), MIB).await.unwrap();
            let room = request.room();
            room.grow(0, 2 * MIB as u64).unwrap();
            assert_eq!(room.grow(0, 1), Err(NoRoom::ForOneRequest { most: most * KIB as u64 }));
        }
        assert_eq!(budget.all.kib.available_permits(), KIB);
    }
}
