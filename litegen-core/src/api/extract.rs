//! What a route reads from a request: its JSON body ([`ApiJson`], or
//! [`ApiChange`] where an answer can come back as one), its path ([`ApiPath`])
//! and its query ([`ApiQuery`]).
//!
//! axum's own extractors tell a caller what they can't read in a line of plain
//! text. These answer in the API's error shape, with the same statuses, and
//! name the field at fault in `param`: 400 for what is malformed, 413 for a
//! body that is too large, 415 for one that isn't sent as JSON, and 422 for
//! JSON that isn't what the route takes. A text longer than the API document
//! lets its field be is a 400 too, whichever route it is sent to: what is
//! stored goes into lists that everybody's requests share the memory with.
//! And a name in a query that its route doesn't take is one ([`known_names_only`]).
//! Every handler takes its input through
//! them (`error_text_scan_tests.rs`); the generation routes read their own
//! requests (`middleware::validator`). A body shares the memory for requests with
//! theirs, and has as long to arrive (`middleware::body`): 503 and 408.

use std::sync::Arc;

use axum::extract::path::ErrorKind;
use axum::extract::rejection::PathRejection;
use axum::extract::{FromRequest, FromRequestParts, OptionalFromRequest, Path, Query, Request};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::errors::{error, field_error, internal};
use super::middleware::body::{BodyError, UntilAnswered};
use super::middleware::validator::{and_more, shown, MAX_NAMED_FIELDS};
use super::middleware::AppState;
use super::openapi::{BodyFields, QueryNames, LEFT_OUT};
use crate::types::is_same_moment;

/// Carried by the requests of the routes whose JSON bodies may hold only the
/// fields they have (an `Extension` layer): any other is a 400
/// `unknown_field`. A management `PUT` clears every field left out, so a
/// misspelt one would take a budget off and be answered 200, and a key made
/// with a misspelt limit would have none.
#[derive(Clone, Copy)]
pub(crate) struct KnownFieldsOnly;

/// The most a JSON body may be, of a route that doesn't say otherwise
/// ([`MostBytes`]): room for a list of some 2,000 models.
const MOST_BYTES: usize = 128 * 1024;

/// Carried by the requests of the routes whose JSON bodies may be no larger than
/// this (an `Extension` layer).
#[derive(Clone, Copy)]
pub(crate) struct MostBytes(pub usize);

impl MostBytes {
    /// For the documents that whoever runs the gateway sends whole: its routes,
    /// a model's row, its vendors' keys, its settings.
    pub(crate) const OF_A_DOCUMENT: Self = Self(2 * 1024 * 1024);
}

/// The request's JSON body.
pub struct ApiJson<T>(pub T);

impl<T: DeserializeOwned> FromRequest<Arc<AppState>> for ApiJson<T> {
    type Rejection = Response;

    async fn from_request(req: Request, state: &Arc<AppState>) -> Result<Self, Response> {
        let (json, _) = body_of(req, state).await?;
        typed(json).map(Self)
    }
}

/// The request's JSON body, where that can be an answer which comes back changed: what the request takes of it, and the rest.
pub struct ApiChange<T>(pub T, pub SentBack);

impl<T: DeserializeOwned> FromRequest<Arc<AppState>> for ApiChange<T> {
    type Rejection = Response;

    async fn from_request(req: Request, state: &Arc<AppState>) -> Result<Self, Response> {
        let (mut json, takes) = body_of(req, state).await?;
        let rest = takes.as_ref().map(|takes| takes.beside(&mut json)).unwrap_or_default();
        Ok(Self(typed(json)?, SentBack { takes, rest }))
    }
}

/// The JSON that `req` brings, and what its route takes of it by the document: nothing else, where the route has [`KnownFieldsOnly`].
async fn body_of(req: Request, state: &AppState) -> Result<(Value, Option<BodyFields>), Response> {
    if !sent_as_json(req.headers()) {
        let message = "send the body as JSON, with the header Content-Type: application/json";
        return Err(error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type", message));
    }
    let fields = BodyFields::of(req.method(), super::requests::route_of(&req));
    let known_only = req.extensions().get::<KnownFieldsOnly>().is_some();
    let most = req.extensions().get::<MostBytes>().map_or(MOST_BYTES, |most| most.0);
    let until_answered = req.extensions().get::<UntilAnswered>().cloned();
    let (_, body) = state.in_flight.body().read_request(req, most).await.map_err(IntoResponse::into_response)?;
    if let Some(held) = until_answered {
        held.keep(body.charged());
    }
    let json = body.json(&body.bytes).map_err(|_| BodyError::Busy.into_response())?;
    let json = json.map_err(|why| field_error(why.status(), why.code(), &why.message(), why.param()))?;
    if let Some(fields) = &fields {
        let unknown = if known_only { unknown_field(fields, &json) } else { None };
        if let Some(refused) = unknown.or_else(|| too_long(fields, &json)) {
            return Err(refused);
        }
    }
    Ok((json, fields))
}

/// `json` as what its handler asks for.
fn typed<T: DeserializeOwned>(json: Value) -> Result<T, Response> {
    serde_path_to_error::deserialize(json).map_err(|e| {
        let path = Some(e.path().to_string()).filter(|path| path != ".");
        let message = match &path {
            Some(path) => format!("{path}: {}", e.inner()),
            None => e.inner().to_string(),
        };
        field_error(StatusCode::UNPROCESSABLE_ENTITY, "malformed_request", &message, path.as_deref())
    })
}

/// What a body has beside the fields that its request takes: the rest of an answer that comes back. The request sets nothing of it, so what
/// somebody changed there came to nothing, with a 200: a budget, lowered in the `limits` of a key that is sent to be renamed. The handler says
/// what of it has to be [`still`](Self::still) as it is.
pub struct SentBack {
    takes: Option<BodyFields>,
    rest: Map<String, Value>,
}

impl SentBack {
    /// What came back as `field`.
    pub(crate) fn get(&self, field: &str) -> Option<&Value> {
        self.rest.get(field)
    }

    /// Refuses what came back otherwise than it is `now`: a 400 `unknown_field` that names it, and the route that sets it, if one does. `now` has
    /// what stays as it is until somebody sets it. What moves by itself is left out of it (what is spent, when a thing was used last), and so is
    /// what follows from this very request: an answer may be older than either, or come back twice.
    pub(crate) fn still(&self, now: Value) -> Result<(), Response> {
        let (Some(takes), Value::Object(now)) = (&self.takes, now) else { return Ok(()) };
        let mut others = Vec::new();
        for (field, now) in &now {
            let Some(sent) = self.rest.get(field) else { continue };
            let set_by = takes.set_by(field);
            // Of a field that a route of its own sets, what that takes counts: not what is spent of a budget, but how much it is. A name
            // it doesn't have is somebody's own.
            let same = match &set_by {
                None => is_same(sent, now),
                Some((_, its)) => {
                    (sent.is_null() || sent.is_object() && !its.has_a_stranger(sent))
                        && its.names().into_iter().filter(|name| !is_left_out(sent, name)).all(|name| is_same(&sent[name], &now[name]))
                }
            };
            if !same {
                others.push((field, set_by.map(|(route, _)| route)));
            }
        }
        let Some((first, _)) = others.first() else { return Ok(()) };
        let named: Vec<String> = others
            .iter()
            .map(|(field, set_by)| format!("`{field}`{}", set_by.as_ref().map(|route| format!(" (set with {route})")).unwrap_or_default()))
            .collect();
        let message = format!("not a field of this request, and not as it is now: {}. It takes: {}", named.join(", "), takes.names().join(", "));
        Err(field_error(StatusCode::BAD_REQUEST, "unknown_field", &message, Some(first.as_str())))
    }
}

/// Whether `row`, which a list showed, says that it is without `name`.
fn is_left_out(row: &Value, name: &str) -> bool {
    row[LEFT_OUT].as_array().is_some_and(|names| names.iter().any(|left_out| left_out == name))
}

/// Whether an answer that says `sent` may have been the one that says `now`. A program that reads it may write a number or a time in another way,
/// and leave out what is null.
fn is_same(sent: &Value, now: &Value) -> bool {
    let moment = |text: &str| chrono::DateTime::parse_from_rfc3339(text).ok().map(|at| at.to_utc());
    match (sent, now) {
        (Value::Number(sent), Value::Number(now)) => sent.as_f64() == now.as_f64(),
        (Value::String(sent), Value::String(now)) => sent == now || moment(sent).zip(moment(now)).is_some_and(|(sent, now)| is_same_moment(sent, now)),
        (Value::Array(sent), Value::Array(now)) => sent.len() == now.len() && sent.iter().zip(now).all(|(sent, now)| is_same(sent, now)),
        (Value::Object(sent), Value::Object(now)) => {
            sent.keys().chain(now.keys()).all(|name| is_same(sent.get(name).unwrap_or(&Value::Null), now.get(name).unwrap_or(&Value::Null)))
        }
        _ => sent == now,
    }
}

/// A body that may be left out: `None` where nothing was sent.
impl<T: DeserializeOwned> OptionalFromRequest<Arc<AppState>> for ApiJson<T> {
    type Rejection = Response;

    async fn from_request(req: Request, state: &Arc<AppState>) -> Result<Option<Self>, Response> {
        if axum::body::HttpBody::is_end_stream(req.body()) {
            return Ok(None);
        }
        <Self as FromRequest<_>>::from_request(req, state).await.map(Some)
    }
}

/// Whether `headers` say that the body is JSON: `application/json`, or a kind
/// of it such as `application/merge-patch+json`.
fn sent_as_json(headers: &HeaderMap) -> bool {
    let content_type = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let kind = content_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    kind.strip_prefix("application/").is_some_and(|kind| kind == "json" || kind.ends_with("+json"))
}

/// The refusal of `json` for what `takes` has no field for, if there is any:
/// it names them as a generation route's does, the first few and each cut
/// short, and says what the request does take.
fn unknown_field(takes: &BodyFields, json: &serde_json::Value) -> Option<Response> {
    let unknown = takes.unknown(json);
    let first = shown(&unknown.first()?.path);
    let named: Vec<String> = unknown.iter().take(MAX_NAMED_FIELDS).map(|field| format!("`{}`", shown(&field.path))).collect();
    let mut message = format!("not a field of this request: {}{}", named.join(", "), and_more(unknown.len()));
    if unknown.iter().all(|field| field.top_level) {
        message.push_str(&format!(". It takes: {}", takes.names().join(", ")));
    }
    if unknown.iter().any(|field| field.path == LEFT_OUT) {
        message.push_str(&format!(". This is a row of a list, without what its `{LEFT_OUT}` names: read that one by itself, and send it back"));
    }
    Some(field_error(StatusCode::BAD_REQUEST, "unknown_field", &message, Some(&first)))
}

/// The refusal of `json` for a text that is longer than its field may be, if
/// there is one: which it is, and how much it may have.
fn too_long(takes: &BodyFields, json: &serde_json::Value) -> Option<Response> {
    let field = takes.too_long(json)?;
    let path = shown(&field.path);
    Some(field_error(StatusCode::BAD_REQUEST, "param_too_long", &format!("{path} is too long: it may have at most {}", field.most), Some(&path)))
}

/// What the request's path names.
pub struct ApiPath<T>(pub T);

impl<T, S> FromRequestParts<S> for ApiPath<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Response> {
        let e = match Path::from_request_parts(parts, state).await {
            Ok(Path(value)) => return Ok(Self(value)),
            Err(e) => e,
        };
        match &e {
            PathRejection::FailedToDeserializePathParams(e) if e.status().is_client_error() => {
                let param = match e.kind() {
                    ErrorKind::ParseErrorAtKey { key, .. } | ErrorKind::DeserializeError { key, .. } | ErrorKind::InvalidUtf8InPathParam { key } => {
                        Some(key.as_str())
                    }
                    _ => None,
                };
                Err(field_error(StatusCode::BAD_REQUEST, "malformed_request", &e.body_text(), param))
            }
            // The handler asks for what its route doesn't have.
            _ => Err(internal(e.body_text())),
        }
    }
}

/// Around the routes: 400 `unknown_field` for a query with a name that its route doesn't take. A list would bring everything,
/// as if every row matched a filter that was only misspelt.
pub(crate) async fn known_names_only(request: Request, next: Next) -> Response {
    let asked = request.uri().query().is_some_and(|query| !query.is_empty());
    let takes = if asked { QueryNames::of(request.method(), super::requests::route_of(&request)) } else { None };
    match takes.and_then(|takes| unknown_name(request.uri(), &takes)) {
        Some(refused) => refused,
        None => next.run(request).await,
    }
}

/// The refusal of a query with a name that isn't one of those it `takes`.
pub(crate) fn unknown_name(uri: &Uri, takes: &QueryNames) -> Option<Response> {
    let Query(sent) = Query::<Vec<(String, String)>>::try_from_uri(uri).ok()?;
    let unknown: Vec<String> = sent.iter().filter(|(name, _)| !takes.has(name)).map(|(name, _)| shown(name)).collect();
    let first = unknown.first()?;
    let named: Vec<String> = unknown.iter().take(MAX_NAMED_FIELDS).map(|name| format!("`{name}`")).collect();
    let message = format!("not a parameter of this request: {}{}. {}", named.join(", "), and_more(unknown.len()), takes.told());
    Some(field_error(StatusCode::BAD_REQUEST, "unknown_field", &message, Some(first)))
}

/// The key of `map` that `name` gives a value to in a query: `metadata[project]`, or `metadata.project`.
pub(crate) fn key_in<'a>(map: &str, name: &'a str) -> Option<&'a str> {
    let key = name.strip_prefix(map)?;
    key.strip_prefix('.').or_else(|| key.strip_prefix('[')?.strip_suffix(']'))
}

/// The request's query.
pub struct ApiQuery<T>(pub T);

impl<T, S> FromRequestParts<S> for ApiQuery<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Response> {
        let e = match Query::from_request_parts(parts, state).await {
            Ok(Query(value)) => return Ok(Self(value)),
            Err(e) => e,
        };
        // Where it stopped reading is in one of the error's causes.
        let causes = std::iter::successors(Some(&e as &(dyn std::error::Error + 'static)), |e| e.source());
        let at = causes.filter_map(|e| e.downcast_ref::<serde_path_to_error::Error<serde::de::value::Error>>()).map(|e| e.path().to_string()).next();
        Err(field_error(e.status(), "malformed_request", &e.body_text(), at.as_deref().filter(|path| *path != ".")))
    }
}
