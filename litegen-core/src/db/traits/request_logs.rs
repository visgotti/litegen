/// Optional filters for a tenant-scoped request-log query. Any `None` field is
/// ignored. `from`/`to` bound the `created_at` range (inclusive).
#[derive(Default)]
pub struct RequestLogFilter<'a> {
    pub model: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub status: Option<&'a str>,
    pub from: Option<chrono::DateTime<chrono::Utc>>,
    pub to: Option<chrono::DateTime<chrono::Utc>>,
    /// `(key, value)` pairs the request's `metadata` must all hold (L17).
    pub metadata: &'a [(String, String)],
}
