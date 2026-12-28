//! What a list reads of a row. Hundreds of its rows are in memory together,
//! people store what they like, and there are rows from before anything had a
//! length. So each text of a row has an end here, in the query: what is larger
//! never comes to litegen. Whoever reads that one row gets all of it.

use futures::stream::{BoxStream, TryStreamExt as _};

pub use crate::types::Listed;

/// The most bytes a text has in a row of a list. A larger one is left out, and
/// the row says so (`left_out`).
pub(crate) const MOST_LISTED: usize = 16 * 1024;

/// The most bytes that such texts of a page have together, but for the list of
/// models that a limits row allows, which is always there. The rows of a page
/// have room for theirs unless many are asked for at once, and a few lists that
/// are made at the same time are no weight.
pub(crate) const MOST_OF_A_PAGE: usize = 4 * 1024 * 1024;

/// The most characters a name has in one: as many as anybody may give it now.
const MOST_OF_A_NAME: usize = 256;

/// A column of a list's rows.
pub(crate) enum Col {
    /// As it is stored: an id, a number, a time, a word of a few.
    As(&'static str),
    /// What a row is known by, so it is never left out: a longer one is cut to
    /// so many characters, the last of them `…`, and named with what is left out.
    Cut(&'static str, usize),
    /// A list, as JSON, that a row without it would say something else by. One
    /// that is larger than so many bytes reads `[]`, and is named.
    List(&'static str, usize),
    /// A text that is left out when it is larger than so many bytes: under its
    /// name, the SQL it is read with.
    Text(&'static str, &'static str, usize),
    /// One whose SQL says itself what is left out, and under which name.
    Own { read: String, left_out: String },
}

impl Col {
    pub(crate) const fn name(column: &'static str) -> Self {
        Self::Cut(column, MOST_OF_A_NAME)
    }

    pub(crate) const fn url(column: &'static str) -> Self {
        Self::Cut(column, 2048)
    }

    pub(crate) const fn text(column: &'static str) -> Self {
        Self::Text(column, column, MOST_LISTED)
    }
}

/// `columns` as a `SELECT` lists them, with a `left_out` after them for those
/// that may be: the names of the texts that aren't there, or not whole, a space
/// behind each.
pub(crate) fn listed(columns: &[Col]) -> String {
    // `octet_length` knows a text's size without reading it, in both databases.
    let mut read = Vec::with_capacity(columns.len() + 1);
    let mut left_out = Vec::new();
    for column in columns {
        read.push(match column {
            Col::As(column) => column.to_string(),
            Col::Cut(column, most) => {
                let name = column.rsplit('.').next().unwrap_or(column);
                left_out.push(format!("CASE WHEN length({column}) > {most} THEN '{name} ' ELSE '' END"));
                format!("CASE WHEN length({column}) > {most} THEN substr({column}, 1, {}) || '…' ELSE {column} END AS {name}", most - 1)
            }
            Col::List(name, most) => {
                left_out.push(format!("CASE WHEN octet_length({name}) > {most} THEN '{name} ' ELSE '' END"));
                format!("CASE WHEN octet_length({name}) > {most} THEN '[]' ELSE {name} END AS {name}")
            }
            Col::Text(name, sql, most) => {
                left_out.push(format!("CASE WHEN octet_length({sql}) > {most} THEN '{name} ' ELSE '' END"));
                format!("CASE WHEN octet_length({sql}) <= {most} THEN {sql} END AS {name}")
            }
            Col::Own { read, left_out: own } => {
                left_out.push(own.clone());
                read.clone()
            }
        });
    }
    if !left_out.is_empty() {
        read.push(format!("{} AS left_out", left_out.join(" || ")));
    }
    read.join(", ")
}

/// The `page`th `per_page` rows of a list, and how many it has in all: `$of` is
/// its `FROM` and `WHERE`, with `$value`s for its placeholders. A first page that
/// isn't full is the whole list, so nothing else is counted then. Planned each
/// time for whom it is asked ([`lists`](super::lists)).
macro_rules! page_of_rows {
    ($pool:expr, $row:ty => $made:path, $columns:expr, $of:expr, $order:literal, $page:expr, $per_page:expr $(, $value:expr)*) => {{
        let (page, per_page): (u32, u32) = ($page, $per_page);
        let before = crate::api::pagination::offset(page, per_page);
        let sql = format!("SELECT {} {} ORDER BY {} LIMIT {per_page} OFFSET {before}", $columns, $of, $order);
        let rows = sqlx::query_as::<_, $row>(&sql)$(.bind($value))*.persistent(false).fetch_all($pool).await?;
        let total = if before == 0 && rows.len() < per_page as usize {
            rows.len() as u64
        } else {
            let sql = format!("SELECT COUNT(*) {}", $of);
            sqlx::query_scalar::<_, i64>(&sql)$(.bind($value))*.persistent(false).fetch_one($pool).await? as u64
        };
        (rows.into_iter().map($made).collect::<Vec<_>>(), total)
    }};
}
pub(crate) use page_of_rows;

/// `text`, or its beginning with `…` behind it where it has more than so many
/// bytes.
pub(crate) fn beginning(mut text: String, most: usize) -> String {
    if text.len() > most {
        text.truncate(text.floor_char_boundary(most - '…'.len_utf8()));
        text.push('…');
    }
    text
}

/// How a query comes to the rows that carry a tag, or that are an end user's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// From the few that do to the rest of each. What counts them or adds them up goes this way, and a page of few.
    FromTheFew,
    /// Back in time, with a look at each row: a page has its rows soon where many carry it, and so has a batch of an export.
    BackInTime,
}

impl Way {
    /// So many aren't few any more.
    pub(crate) const MANY: i64 = 5_000;

    /// To a page of the `total` rows that a list finds. On a log of 200,000 requests, a page of a tag that every one of
    /// them carries takes a second from the tag and no time from the newest, and one of a rare tag the other way round.
    pub(crate) fn to_a_page_of(total: i64) -> Self {
        if total < Self::MANY {
            Self::FromTheFew
        } else {
            Self::BackInTime
        }
    }
}

/// What a list says to each database in words of its own.
pub(crate) trait Dialect {
    /// Before a filter that it isn't to begin with.
    const ASIDE: &'static str;

    /// The column that tells the rows of one moment apart. The later of two has the larger, where the database knows.
    const IN_TURN: &'static str;

    /// The function that says where in its first text its second begins, from 1, and 0 for nowhere.
    const WITHIN: &'static str;

    /// What stands before each further filter of a query. `led`: one of them is to be begun with.
    fn and(led: bool) -> &'static str {
        if led {
            Self::ASIDE
        } else {
            " AND "
        }
    }
}

/// SQLite would begin with an index on the organization or on the model, and read all the rows of that for the few. It
/// uses none on a column behind a `+`.
///
/// It keeps the second in which a row came, and numbers the rows of a table as they come.
impl Dialect for sqlx::Sqlite {
    const ASIDE: &'static str = " AND +";
    const IN_TURN: &'static str = "rowid";
    const WITHIN: &'static str = "instr";
}

/// Postgres knows from its statistics which are fewer. It keeps the microsecond, which hardly two rows share.
impl Dialect for sqlx::Postgres {
    const ASIDE: &'static str = " AND ";
    const IN_TURN: &'static str = "id";
    const WITHIN: &'static str = "strpos";
}

/// The names in a row's `left_out`.
pub(crate) fn names(left_out: Option<String>) -> Vec<String> {
    let mut names: Vec<String> = left_out.iter().flat_map(|names| names.split_whitespace()).map(str::to_string).collect();
    names.sort_unstable();
    // Where all of a field was left out, a part of it needs no name.
    names.dedup_by(|part, whole| part.strip_prefix(whole.as_str()).is_some_and(|rest| rest.starts_with('.')));
    names
}

/// A row with texts that it may leave out.
pub(crate) trait Texts {
    /// How many bytes they have.
    fn bytes(&self) -> usize;
    /// Takes them out, and has the row's `left_out` name those there were.
    fn leave_out(&mut self);
}

/// Which texts of a row those are.
macro_rules! texts {
    ($($row:ty: $($text:ident),+;)+) => {$(
        impl crate::db::listed::Texts for $row {
            fn bytes(&self) -> usize {
                [$(&self.$text),+].into_iter().flatten().map(String::len).sum()
            }

            fn leave_out(&mut self) {
                let left_out = self.left_out.get_or_insert_default();
                $(if self.$text.take().is_some() {
                    left_out.push_str(concat!(stringify!($text), " "));
                })+
            }
        }
    )+};
}
pub(crate) use texts;

/// The rows of a page, as `found` brings them, with up to `most` bytes of such
/// texts. One whose texts find no room leaves them out.
pub(crate) async fn page_rows<T: Texts>(mut found: BoxStream<'_, Result<T, sqlx::Error>>, most: usize) -> Result<Vec<T>, sqlx::Error> {
    let (mut rows, mut held) = (Vec::new(), 0);
    while let Some(mut row) = found.try_next().await? {
        if held + row.bytes() > most {
            row.leave_out();
        }
        held += row.bytes();
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_says_in_sql_what_it_leaves_out() {
        assert_eq!(listed(&[Col::As("o.id"), Col::As("plan")]), "o.id, plan");
        assert_eq!(
            listed(&[Col::name("o.name"), Col::text("error"), Col::Text("payload", "COALESCE(a, b)", 5)]),
            "CASE WHEN length(o.name) > 256 THEN substr(o.name, 1, 255) || '…' ELSE o.name END AS name, \
             CASE WHEN octet_length(error) <= 16384 THEN error END AS error, \
             CASE WHEN octet_length(COALESCE(a, b)) <= 5 THEN COALESCE(a, b) END AS payload, \
             CASE WHEN length(o.name) > 256 THEN 'name ' ELSE '' END || CASE WHEN octet_length(error) > 16384 THEN 'error ' ELSE '' END \
             || CASE WHEN octet_length(COALESCE(a, b)) > 5 THEN 'payload ' ELSE '' END AS left_out"
        );
        assert_eq!(
            listed(&[Col::List("allowed", 9)]),
            "CASE WHEN octet_length(allowed) > 9 THEN '[]' ELSE allowed END AS allowed, CASE WHEN octet_length(allowed) > 9 THEN 'allowed ' ELSE '' END AS left_out"
        );
        assert_eq!(names(Some("payload error ".into())), ["error", "payload"]);
        assert_eq!(names(Some("metadata.request metadata_url metadata ".into())), ["metadata", "metadata_url"]);
        assert!(names(Some(String::new())).is_empty() && names(None).is_empty());
    }

    #[test]
    fn a_text_is_cut_between_two_characters() {
        assert_eq!(beginning("a fox".into(), 5), "a fox");
        assert_eq!(beginning("a red fox".into(), 5), "a …");
        assert_eq!(beginning("\u{e9}\u{e9}\u{e9}\u{e9}".into(), 6), "\u{e9}…");
    }
}
