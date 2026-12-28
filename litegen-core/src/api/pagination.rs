//! Pagination helpers shared by the list endpoints.
//!
//! Client-supplied `page`/`per_page` reach these list handlers straight from the
//! query string. Two hazards must be neutralised before those values touch a SQL
//! `LIMIT`/`OFFSET` or an in-memory `.take()`:
//!
//! 1. An unbounded `per_page` (e.g. `per_page=4000000000`) asks the process to
//!    materialise an arbitrarily large result set into memory — an OOM DoS. We
//!    clamp it to [`MAX_PER_PAGE`].
//! 2. `(page - 1) * per_page` computed in `u32` wraps silently in release builds
//!    (`saturating_sub` guards only the subtraction, not the product), so a deep
//!    page can alias back to page 1 and return the wrong rows. We compute the
//!    offset in `u64` and saturate.

/// Largest page size any list endpoint will honour. Requests above this are
/// clamped down rather than rejected, so existing callers keep working.
/// [`PageQuery`] and the lists with a `per_page` of their own publish it.
pub const MAX_PER_PAGE: u32 = 500;

/// Default page size when the caller does not specify one.
pub const DEFAULT_PER_PAGE: u32 = 50;

/// The most rows of an export, and of a list of what nobody has many of: one
/// that is whole for nearly everybody, and still has an end. The next page has
/// more.
pub const MOST_ROWS: u32 = 10_000;

/// The most of a person's organizations that are named beside something else:
/// what they may do in each, or its applications. `GET /v1/orgs` has them all.
pub const ORGS_NAMED: u32 = 1000;

/// Which page of a list to answer.
#[derive(Debug, Clone, Copy, Default, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageQuery {
    /// Page number, from 1.
    #[param(minimum = 1, default = 1)]
    pub page: Option<u32>,
    /// Rows on a page, at most 500: a larger number gets 500, and the answer's
    /// `per_page` says how many it was.
    #[param(minimum = 1, maximum = 500, default = 50)]
    pub per_page: Option<u32>,
}

impl PageQuery {
    /// The page, and how many rows it holds.
    pub fn page(self) -> (u32, u32) {
        (clamp_page(self.page.unwrap_or(1)), clamp_per_page(self.per_page.unwrap_or(DEFAULT_PER_PAGE)))
    }
}

/// Which page of a list that is mostly read whole.
#[derive(Debug, Clone, Copy, Default, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RowsQuery {
    /// Page number, from 1.
    #[param(minimum = 1, default = 1)]
    pub page: Option<u32>,
    /// Rows on a page, at most 10,000. Left out, it is that many, so the first
    /// page is the whole list for nearly everybody. While there are later rows
    /// the answer says so, and how many there are in all: in the header
    /// `X-Litegen-Truncated: 10000 of 12345`, on MCP in a note.
    #[param(minimum = 1, maximum = 10000, default = 10000)]
    pub per_page: Option<u32>,
}

impl RowsQuery {
    /// The page, and how many rows it holds.
    pub fn page(self) -> (u32, u32) {
        let per_page = self.per_page.filter(|rows| *rows > 0).unwrap_or(MOST_ROWS);
        (clamp_page(self.page.unwrap_or(1)), per_page.min(MOST_ROWS))
    }
}

/// `answer`, which has `holds` of the `total` rows there are, from behind the
/// first `before`. While there are later ones it says so.
pub fn holding(mut answer: axum::response::Response, before: u64, holds: u64, total: u64) -> axum::response::Response {
    if before.saturating_add(holds) < total {
        if let Ok(kept) = axum::http::HeaderValue::from_str(&format!("{holds} of {total}")) {
            answer.headers_mut().insert(axum::http::HeaderName::from_static("x-litegen-truncated"), kept);
        }
    }
    answer
}

/// The `page`th `per_page` rows ([`RowsQuery::page`]) of a list that is mostly
/// read whole: the rows and nothing else.
pub fn rows_of<T: serde::Serialize>(rows: impl IntoIterator<Item = T>, total: u64, page: (u32, u32)) -> axum::response::Response {
    rows_between("", rows, "", total, page)
}

/// Such a page with `head` and `tail` around its rows.
pub fn rows_between<T: serde::Serialize>(
    head: &str,
    rows: impl IntoIterator<Item = T>,
    tail: &str,
    total: u64,
    (page, per_page): (u32, u32),
) -> axum::response::Response {
    let (mut written, mut holds) = (PageWriter::default(), 0);
    for row in rows {
        written.push(&row);
        holds += 1;
    }
    holding(written.between(head, tail), offset(page, per_page) as u64, holds, total)
}

/// Clamp a caller-supplied `per_page` into `1..=MAX_PER_PAGE`.
///
/// `0` (which would make `total_pages` divide-by-zero and return an empty page)
/// is treated as "unspecified" and mapped to [`DEFAULT_PER_PAGE`].
pub fn clamp_per_page(requested: u32) -> u32 {
    match requested {
        0 => DEFAULT_PER_PAGE,
        n => n.min(MAX_PER_PAGE),
    }
}

/// Normalise a `page` to be at least 1.
pub fn clamp_page(requested: u32) -> u32 {
    requested.max(1)
}

/// Overflow-safe zero-based offset for `page`/`per_page`.
///
/// Computed in `u64` so the product cannot wrap the way a `u32` multiply would;
/// the result is saturated into `usize`.
pub fn offset(page: u32, per_page: u32) -> usize {
    let page = clamp_page(page) as u64;
    let per_page = per_page as u64;
    let raw = (page - 1).saturating_mul(per_page);
    usize::try_from(raw).unwrap_or(usize::MAX)
}

/// Total number of pages for `total` items at `per_page` per page.
///
/// `per_page` is clamped first so a `0` can never divide-by-zero.
pub fn total_pages(total: u64, per_page: u32) -> u32 {
    let per_page = clamp_per_page(per_page) as u64;
    total.div_ceil(per_page) as u32
}

/// One page of `total` rows, as every list endpoint answers it
/// ([`PaginatedResponse`](crate::types::PaginatedResponse)).
pub fn page_of<T: serde::Serialize>(rows: impl IntoIterator<Item = T>, total: u64, page: u32, per_page: u32) -> axum::response::Response {
    let mut written = PageWriter::default();
    rows.into_iter().for_each(|row| written.push(&row));
    written.answer(total, page, per_page)
}

/// Such a page while it is written: a row at a time, so that each can be gone
/// before the next is made. What a row is read into may take many times the
/// memory of its text, and there are hundreds on a page.
#[derive(Default)]
pub struct PageWriter {
    rows: Vec<u8>,
    failed: Option<serde_json::Error>,
}

impl PageWriter {
    pub fn push(&mut self, row: &impl serde::Serialize) {
        self.rows.push(if self.rows.is_empty() { b'[' } else { b',' });
        if let Err(e) = serde_json::to_writer(&mut self.rows, row) {
            self.failed = Some(e);
        }
    }

    pub fn answer(self, total: u64, page: u32, per_page: u32) -> axum::response::Response {
        self.between(r#"{"data":"#, &format!(r#","total":{total},"page":{page},"per_page":{per_page},"total_pages":{}}}"#, total_pages(total, per_page)))
    }

    /// The rows as a JSON list, with `before` and `after` around it.
    fn between(mut self, before: &str, after: &str) -> axum::response::Response {
        use axum::response::IntoResponse;
        if let Some(e) = self.failed {
            return super::errors::internal(format!("a row of a list could not be written: {e}"));
        }
        if self.rows.is_empty() {
            self.rows.push(b'[');
        }
        self.rows.push(b']');
        self.rows.splice(..0, before.bytes());
        self.rows.extend_from_slice(after.as_bytes());
        ([(axum::http::header::CONTENT_TYPE, "application/json")], self.rows).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_per_page_caps_large_values() {
        assert_eq!(clamp_per_page(4_000_000_000), MAX_PER_PAGE);
        assert_eq!(clamp_per_page(MAX_PER_PAGE + 1), MAX_PER_PAGE);
    }

    #[test]
    fn clamp_per_page_passes_through_reasonable_values() {
        assert_eq!(clamp_per_page(50), 50);
        assert_eq!(clamp_per_page(MAX_PER_PAGE), MAX_PER_PAGE);
    }

    #[test]
    fn clamp_per_page_zero_becomes_default() {
        assert_eq!(clamp_per_page(0), DEFAULT_PER_PAGE);
    }

    #[test]
    fn offset_does_not_overflow_on_deep_pages() {
        // page=70000, per_page=70000: (page-1)*per_page = 4_899_930_000, which
        // exceeds u32::MAX and would wrap to 604_962_704 under a u32 multiply —
        // silently returning the wrong slice. u64 math must preserve the value.
        let off = offset(70_000, 70_000);
        assert_eq!(off, 69_999_usize * 70_000);
        assert_eq!(off, 4_899_930_000, "deep-page offset must not wrap in u32");
    }

    #[test]
    fn offset_first_page_is_zero() {
        assert_eq!(offset(1, 50), 0);
        assert_eq!(offset(0, 50), 0); // page 0 normalises to page 1
    }

    /// It is what the document says a page is, with rows and with none.
    #[tokio::test]
    async fn a_page_is_written_as_its_type_says() {
        for (rows, total) in [(vec!["a", "b"], 5), (vec![], 0)] {
            let answer = page_of(rows.clone(), total, 1, 2);
            assert_eq!(answer.headers()["content-type"], "application/json");
            let bytes = axum::body::to_bytes(answer.into_body(), 4096).await.unwrap();
            let page = crate::types::PaginatedResponse { data: rows, total, page: 1, per_page: 2, total_pages: total_pages(total, 2) };
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(), serde_json::to_value(&page).unwrap());
        }
    }

    #[test]
    fn total_pages_never_divides_by_zero() {
        assert_eq!(total_pages(100, 0), 2); // per_page 0 -> DEFAULT_PER_PAGE (50)
        assert_eq!(total_pages(0, 50), 0);
        assert_eq!(total_pages(101, 50), 3);
    }
}
