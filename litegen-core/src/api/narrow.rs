//! What narrows a list: the values that several lists take, read in one place. A value that nothing can have is refused,
//! with those there are: a list that came back empty would say that nothing failed to whoever misspelt `failed`.

use axum::http::StatusCode;
use axum::response::Response;

use super::errors::field_error;
use super::handlers::management::limits::known_model;
use super::middleware::AppState;
use crate::management::runtime::{all_provider_names, known_provider};
use crate::management::types::SpendFilter;
use crate::types::{GenerationStatus, KeyStatus, MediaType};
use crate::util::words::listed;

fn refused(code: &str, message: &str, param: &str) -> Response {
    field_error(StatusCode::BAD_REQUEST, code, message, Some(param))
}

/// What a query's parameter says, if anything: a field somebody left empty narrows nothing.
pub(crate) fn said(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|value| !value.is_empty())
}

/// The statuses a logged request has, for the document. (One that runs is `pending` there until it ends.)
#[derive(utoipa::ToSchema)]
#[schema(rename_all = "lowercase")]
#[allow(dead_code)] // The document reads it.
pub(crate) enum LoggedStatus {
    Pending,
    Completed,
    Failed,
    Cancelled,
}

/// The same, to read one by.
pub(crate) const LOGGED: [GenerationStatus; 4] = [GenerationStatus::Pending, GenerationStatus::Completed, GenerationStatus::Failed, GenerationStatus::Cancelled];

/// The statuses a generation has.
pub(crate) const GENERATED: [GenerationStatus; 5] =
    [GenerationStatus::Pending, GenerationStatus::Processing, GenerationStatus::Completed, GenerationStatus::Failed, GenerationStatus::Cancelled];

/// `status`, in any case, as one of `known`.
pub(crate) fn status(status: Option<&str>, known: &[GenerationStatus]) -> Result<Option<String>, Response> {
    let Some(asked) = status else { return Ok(None) };
    let known: Vec<String> = known.iter().map(GenerationStatus::to_string).collect();
    match known.iter().find(|known| known.eq_ignore_ascii_case(asked)) {
        Some(known) => Ok(Some(known.clone())),
        None => Err(refused("invalid_status", &format!("status must be {}", listed(&known, "or")), "status")),
    }
}

/// The words a key's status is told in.
const KEY_STATUSES: [(&str, KeyStatus); 4] =
    [("active", KeyStatus::Active), ("blocked", KeyStatus::Blocked), ("expired", KeyStatus::Expired), ("revoked", KeyStatus::Revoked)];

/// A key's `status`, in any case.
pub(crate) fn key_status(status: Option<&str>) -> Result<Option<KeyStatus>, Response> {
    let Some(asked) = status else { return Ok(None) };
    match KEY_STATUSES.iter().find(|(word, _)| word.eq_ignore_ascii_case(asked)) {
        Some((_, status)) => Ok(Some(*status)),
        None => Err(refused("invalid_status", &format!("status must be {}", listed(KEY_STATUSES.map(|(word, _)| word), "or")), "status")),
    }
}

/// `media_type`, in any case.
pub(crate) fn media_type(media_type: Option<&str>) -> Result<Option<MediaType>, Response> {
    let Some(asked) = media_type else { return Ok(None) };
    match serde_json::from_value(asked.to_ascii_lowercase().into()) {
        Ok(known) => Ok(Some(known)),
        Err(_) => Err(refused("invalid_media_type", "media_type must be image, video or model3d", "media_type")),
    }
}

/// How a medium is written in the database.
pub(crate) fn stored(media_type: MediaType) -> &'static str {
    match media_type {
        MediaType::Image => "image",
        MediaType::Video => "video",
        MediaType::Model3d => "model3d",
    }
}

/// The refusal of a provider that litegen doesn't have.
pub(crate) fn no_such_provider(name: &str) -> Response {
    refused("unknown_provider", &format!("litegen has no provider '{name}'. It has: {}", all_provider_names().join(", ")), "provider")
}

/// `provider` as a list of providers' own things is narrowed by it.
pub(crate) fn provider(provider: Option<&str>) -> Result<Option<String>, Response> {
    match provider.map(str::to_ascii_lowercase) {
        Some(name) if !known_provider(&name) => Err(no_such_provider(&name)),
        name => Ok(name),
    }
}

/// `key_id`, which is a key's `id`. People hold its public id, and one of those would find nothing.
pub(crate) fn key_id(key_id: Option<&str>) -> Result<Option<String>, Response> {
    let Some(asked) = key_id else { return Ok(None) };
    let message = "key_id is a key's id, a UUID, as its requests name it: GET /v1/keys?q= finds a key by its name or its public id";
    uuid::Uuid::parse_str(asked).map(|id| Some(id.to_string())).map_err(|_| refused("invalid_key_id", message, "key_id"))
}

/// `user_id`, which is an account's `id`, for the same reason.
pub(crate) fn user_id(user_id: Option<&str>) -> Result<Option<String>, Response> {
    let message = "user_id is an account's id, as its requests name it beside user_email, and not an e-mail address";
    match user_id {
        Some(asked) if asked.contains('@') => Err(refused("invalid_user_id", message, "user_id")),
        asked => Ok(asked.map(str::to_string)),
    }
}

/// The refusal of a model that litegen doesn't have, and that nothing in the list is of.
pub(crate) fn no_such_model(id: &str) -> Response {
    let message = format!("no model '{id}' is here, and nothing was made with one. An id begins with its provider, as in openai/gpt-image-2.6-flare: GET /v1/models lists them");
    refused("unknown_model", &message, "model")
}

/// Refuse a `provider` or a `model` that litegen doesn't have and that no request of `org_id` (none: of any organization)
/// was for. What it no longer has is in old rows.
pub(crate) async fn asked_for(state: &AppState, org_id: Option<&str>, provider: Option<&str>, model: Option<&str>) -> Result<(), Response> {
    let filter = SpendFilter { org_id: org_id.map(str::to_string), ..Default::default() };
    if let Some(name) = provider.filter(|name| !known_provider(name)) {
        if !logged(state, SpendFilter { provider: Some(name.to_string()), ..filter.clone() }).await? {
            return Err(no_such_provider(name));
        }
    }
    if let Some(id) = model.filter(|id| !known_model(state, id)) {
        if !logged(state, SpendFilter { model: Some(id.to_string()), ..filter }).await? {
            return Err(no_such_model(id));
        }
    }
    Ok(())
}

/// Whether the log has a request that `filter` leaves.
async fn logged(state: &AppState, filter: SpendFilter) -> Result<bool, Response> {
    let Some(store) = state.db.management() else { return Ok(false) };
    store.spend_totals(&filter).await.map(|(requests, _)| requests > 0).map_err(super::errors::internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the document says a filter takes is what it takes.
    #[test]
    fn the_document_has_every_value_a_filter_takes() {
        fn documented<T: utoipa::PartialSchema>() -> Vec<String> {
            serde_json::from_value(serde_json::to_value(T::schema()).unwrap()["enum"].clone()).unwrap()
        }
        let words = |known: &[GenerationStatus]| known.iter().map(GenerationStatus::to_string).collect::<Vec<_>>();
        assert_eq!((documented::<LoggedStatus>(), documented::<GenerationStatus>()), (words(&LOGGED), words(&GENERATED)));
        assert_eq!(documented::<KeyStatus>(), KEY_STATUSES.map(|(word, _)| word));
        assert!(documented::<MediaType>().iter().all(|word| media_type(Some(word)).is_ok()));
    }

    #[test]
    fn a_key_and_a_person_are_named_by_their_ids() {
        let id = "0B3D1A52-6B0E-4C1B-9B1E-5A0D3C2E4F60";
        assert_eq!((key_id(Some(id)).ok(), key_id(None).ok()), (Some(Some(id.to_lowercase())), Some(None)));
        assert_eq!(user_id(Some("user-1")).ok(), Some(Some("user-1".into())));
        assert!(key_id(Some("pk_live_dbf1d606")).is_err() && user_id(Some("ann@example.com")).is_err());
    }

    #[test]
    fn a_status_is_read_in_any_case_and_refused_with_those_there_are() {
        assert_eq!(status(Some("FAILED"), &LOGGED).ok(), Some(Some("failed".to_string())));
        assert_eq!(status(None, &LOGGED).ok(), Some(None));
        assert!(status(Some("processing"), &LOGGED).is_err() && status(Some("processing"), &GENERATED).is_ok());
        assert_eq!((said(&Some(" x ".into())), said(&Some(" ".into())), said(&None)), (Some("x"), None, None));
    }
}
