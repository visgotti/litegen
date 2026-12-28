//! A list as a CSV file: a page of its own, of up to [`MOST_ROWS`] rows, the
//! newest first.
//!
//! It is read and sent a batch at a time. So however long it is, and however
//! slowly somebody takes it, litegen holds one batch of it, and no connection
//! to the database between two of them. What is written meanwhile neither
//! shifts its rows nor comes twice, since each batch goes on behind the last
//! row of the one before.

use std::future::Future;

use axum::body::Body;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use futures::StreamExt as _;

use super::errors::{internal, Cause};
use super::pagination::{holding, offset, MOST_ROWS};
use crate::db::{ExportBatch, ExportFrom};

/// `cell` as a spreadsheet shows it and doesn't compute it. To one a cell that begins with `=`, `+`, `-` or `@` is a formula,
/// which can read the others and send them somewhere, and what stands in these was chosen by somebody else: what they call a
/// key, whom a request was for, what a vendor said. An apostrophe before it makes it text. Where semicolons part the cells, as
/// in much of Europe, one begins behind each of them, and to a program that doesn't heed the quotes behind a tab and a line
/// break too. A number stays a number.
///
/// @see <https://owasp.org/www-community/attacks/CSV_Injection>
fn as_text(cell: String) -> String {
    let formula = |c: char| matches!(c, '=' | '+' | '-' | '@');
    if !cell.contains(formula) || cell.parse::<f64>().is_ok() {
        return cell;
    }
    let (mut text, mut begins) = (String::with_capacity(cell.len() + 1), true);
    for c in cell.chars() {
        if begins && formula(c) {
            text.push('\'');
        }
        begins = matches!(c, ';' | '\t' | '\n' | '\r');
        text.push(c);
    }
    text
}

/// What a file is called and how a row of it is written.
pub(crate) struct Csv<T> {
    pub name: &'static str,
    pub columns: &'static [&'static str],
    pub record: fn(&T) -> Vec<String>,
}

impl<T> Csv<T> {
    /// `rows` as lines of the file, behind the names of the columns where it `begins`.
    fn lines(&self, rows: &[T], begins: bool) -> Vec<u8> {
        let mut written = csv::Writer::from_writer(Vec::new());
        if begins {
            let _ = written.write_record(self.columns);
        }
        for row in rows {
            let _ = written.write_record((self.record)(row).into_iter().map(as_text));
        }
        written.into_inner().unwrap_or_default()
    }

    /// The `page`th file of the rows that `read` brings: behind where it is
    /// told to begin, and no more than it is told. While there are later rows it
    /// says so in `X-Litegen-Truncated`: they are on its next pages.
    pub(crate) async fn answer<Read>(self, page: u32, read: impl Fn(ExportFrom, u32) -> Read + Send + 'static) -> Response
    where
        T: Send + 'static,
        Read: Future<Output = Result<ExportBatch<T>, sqlx::Error>> + Send + 'static,
    {
        let before = offset(page, MOST_ROWS) as u64;
        let ExportBatch { rows, total, last } = match read(ExportFrom::Offset(before), MOST_ROWS).await {
            Ok(first) => first,
            Err(e) => return internal(Cause::from(e).of("an export could not be read")),
        };
        let filename = format!("{}-{}.csv", self.name, chrono::Utc::now().format("%Y%m%d"));
        let begins = self.lines(&rows, true);
        let left = MOST_ROWS - rows.len() as u32;
        let rest = futures::stream::try_unfold((last, left), move |(last, left)| {
            let next = last.filter(|_| left > 0).map(|last| read(ExportFrom::After(last), left));
            let lines = move |rows: &[T]| self.lines(rows, false);
            async move {
                let Some(next) = next else { return Ok(None) };
                let batch = next.await.inspect_err(|e| tracing::error!(error = %e, "an export broke off: its next rows could not be read"))?;
                Ok::<_, sqlx::Error>(Some((lines(&batch.rows), (batch.last, left - batch.rows.len() as u32))))
            }
        });
        let file = Body::from_stream(futures::stream::once(std::future::ready(Ok(begins))).chain(rest));
        let answer = (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\"")),
            ],
            super::paced::as_it_comes(file, ()),
        )
            .into_response();
        holding(answer, before, total.saturating_sub(before).min(MOST_ROWS.into()), total)
    }
}

impl<T> Clone for Csv<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Csv<T> {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_that_would_be_a_formula_is_text() {
        for (cell, written) in [
            ("=1+1", "'=1+1"),
            ("+cmd|' /C calc'!A0", "'+cmd|' /C calc'!A0"),
            ("-2+3", "'-2+3"),
            ("@SUM(1+1)", "'@SUM(1+1)"),
            ("a;=1+1;@x", "a;'=1+1;'@x"),
            ("\t=1", "\t'=1"),
            ("a\r\n-b", "a\r\n'-b"),
        ] {
            assert_eq!(as_text(cell.to_string()), written, "{cell:?}");
        }
        for plain in ["", "a=b", "0.0435", "-0.5", "+1", "2026-12-27T07:42:00+00:00", "ann@example.com", "gen-1", "a; b", "'=quoted"] {
            assert_eq!(as_text(plain.to_string()), plain);
        }
    }
}
