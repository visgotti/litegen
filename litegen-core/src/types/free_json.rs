//! JSON that callers fill as they like and litegen keeps as they sent it. How
//! much of it there may be stands in the API document, where every body is held
//! to it (`api::openapi::BodyFields`).

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use utoipa::openapi::extensions::Extensions;
use utoipa::openapi::schema::{Object, ObjectBuilder, SchemaType};

/// Such JSON as it is stored: a text, known to be JSON, that is handed on
/// unread. Read into values it can take ninety times the memory of the text,
/// and a list holds hundreds of them.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FreeJson(Box<RawValue>);

impl FreeJson {
    /// `text` as it was stored, if it is JSON.
    pub fn stored(text: String) -> Option<Self> {
        RawValue::from_string(text).ok().map(Self)
    }
}

impl From<&serde_json::Value> for FreeJson {
    fn from(value: &serde_json::Value) -> Self {
        Self(serde_json::value::to_raw_value(value).expect("a value is JSON"))
    }
}

impl PartialEq for FreeJson {
    fn eq(&self, other: &Self) -> bool {
        self.0.get() == other.0.get()
    }
}

/// The most bytes a field may have as JSON, by an extension's name: JSON Schema
/// has a word for a text's length (`maxLength`), and none for this.
pub const MOST: &str = "x-max-json-bytes";

fn any_json(most: u64, said: &str) -> Object {
    let most = Extensions::from_iter([(MOST, most)]);
    ObjectBuilder::new().schema_type(SchemaType::AnyValue).description(Some(said)).extensions(Some(most)).build()
}

/// The `metadata` of whatever somebody makes: hundreds of them are in a list.
pub fn notes() -> Object {
    any_json(16 * 1024, "Your own notes on it, as a JSON object of at most 16 KiB. litegen keeps them and reads nothing in them.")
}

/// A vendor's credentials.
pub fn credentials() -> Object {
    any_json(
        64 * 1024,
        "The provider's secret fields, as its entry in `GET /v1/providers` names them: a list under its `pool_field`, e.g. \
         `{\"api_keys\":[{\"key\":\"sk-…\"}]}`. One API key alone may be `{\"api_key\":\"sk-…\"}`. At most 64 KiB as JSON.",
    )
}

/// What an adapter reads beside a vendor's key and address.
pub fn options() -> Object {
    any_json(64 * 1024, "What the provider's adapter reads beside the key and the address, by name. At most 64 KiB as JSON.")
}
