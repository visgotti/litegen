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

use super::errors::internal;
use super::pagination::{holding, offset, MOST_ROWS};
use crate::db::{ExportBatch, ExportFrom};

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
            let _ = written.write_record((self.record)(row));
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
            Err(e) => return internal(format!("an export could not be read: {e}")),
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
