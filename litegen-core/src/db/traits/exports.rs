/// The most rows a batch of an export has, and about how many bytes of text: no
/// more than any answer has on its way to a slow reader. A single row may be
/// larger.
pub(crate) const EXPORT_BATCH_ROWS: u32 = 250;
pub(crate) const EXPORT_BATCH_BYTES: usize = 64 * 1024;

/// A row of an export that has been read, by what orders it: the next batch
/// begins behind it, whatever is written meanwhile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowAfter {
    /// Its `created_at`, as the database writes and reads it.
    pub(crate) at: String,
    /// What tells it from the others of that moment (`db::listed::Dialect::IN_TURN`).
    pub(crate) in_turn: String,
}

/// Where a batch of an export begins.
#[derive(Clone, Debug)]
pub enum ExportFrom {
    /// Behind so many of the rows: the first batch.
    Offset(u64),
    /// Behind this one.
    After(RowAfter),
}

/// Some of an export's rows, in the order of its list.
pub struct ExportBatch<T> {
    pub rows: Vec<T>,
    /// How many there are in all, read together with the first batch: none of
    /// the others says.
    pub total: u64,
    /// The last of `rows`, unless there are none behind it.
    pub last: Option<RowAfter>,
}

impl<T> Default for ExportBatch<T> {
    fn default() -> Self {
        Self { rows: Vec::new(), total: 0, last: None }
    }
}
