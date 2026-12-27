use crate::management::types::Attribution;

/// A request as its row in the log has it ([`RequestLogStore::log`](super::RequestLogStore::log)): whole from the start.
#[derive(Debug, Clone, Copy, Default)]
pub struct LoggedRequest<'a> {
    pub id: &'a str,
    pub model: &'a str,
    pub provider: &'a str,
    /// `pending`, `completed`, `failed` or `cancelled`.
    pub status: &'a str,
    pub media_type: &'a str,
    pub cost_usd: f64,
    pub latency_ms: i64,
    pub error: Option<&'a str>,
    pub metadata: Option<&'a serde_json::Value>,
    /// `None` is the default org, as `app_id`'s is the default app.
    pub org_id: Option<&'a str>,
    pub app_id: Option<&'a str>,
    /// Who made it and for whom, and its tags.
    pub attributed: Option<&'a Attribution>,
    /// Whether the cache answered it (migration 036).
    pub cache_hit: bool,
}

/// Optional filters for a tenant-scoped request-log query. Any `None` field is
/// ignored. `from`/`to` bound the `created_at` range (inclusive).
#[derive(Debug, Default)]
pub struct RequestLogFilter<'a> {
    /// One request, by its id.
    pub id: Option<&'a str>,
    /// Only what this person made: signed in, or with an API key they own.
    pub made_by: Option<&'a str>,
    pub model: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub status: Option<&'a str>,
    pub media_type: Option<&'a str>,
    /// Only what was asked for with this key, by this person, for this end
    /// user, or under this tag, as the request was attributed then.
    pub key_id: Option<&'a str>,
    pub user_id: Option<&'a str>,
    pub end_user: Option<&'a str>,
    pub tag: Option<&'a str>,
    pub from: Option<chrono::DateTime<chrono::Utc>>,
    pub to: Option<chrono::DateTime<chrono::Utc>>,
    /// `(key, value)` pairs the request's `metadata` must all hold (L17).
    pub metadata: &'a [(String, String)],
}
