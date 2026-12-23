/// How long an `Idempotency-Key` record answers for its request.
pub const IDEMPOTENCY_TTL: chrono::Duration = chrono::Duration::hours(24);

/// How long a record may stay `in_progress` with no lease: one an older
/// replica made during a rolling upgrade, or one left from before migration
/// 030 (this version always writes a lease). A record still running past it
/// belongs to a process that died, and the key is free again. A leased record
/// ([`IdempotencyStore::idempotency_begin_held`]) is free once its lease lapses
/// instead, and held for as long as its request renews it.
pub const IDEMPOTENCY_IN_PROGRESS_STALE: chrono::Duration = chrono::Duration::minutes(15);

/// A response stored under an `Idempotency-Key`, replayed byte for byte.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What claiming an `Idempotency-Key` found.
#[derive(Debug, Clone, PartialEq)]
pub enum IdempotencyBegin {
    /// No live record: this request runs, and records its response.
    Started,
    /// The same request already finished: replay this.
    Replay(StoredResponse),
    /// The key was used for a different request.
    Conflict,
    /// The same request is still running.
    InProgress,
}
