/// A delivery of the durable webhook outbox (migration 029), as a dispatcher
/// claims it (`proxy::webhook::Outbox`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxDelivery {
    /// The delivery id, `whd-` and a UUID: `X-Litegen-Delivery-Id` on every
    /// attempt of this delivery.
    pub id: String,
    pub generation_id: String,
    pub key_id: String,
    pub org_id: Option<String>,
    /// The attempts sent before this claim.
    pub attempts: i32,
    /// Whether a redeliver made it due again (`redelivered_at` is set): its
    /// series was asked for, so it is sent even when an earlier attempt for
    /// its job was answered 2xx.
    pub redelivered: bool,
    /// What it sends when it is a gateway alert and not a job's webhook. It
    /// has no key then, and `generation_id` is its own id.
    pub alert: Option<OutboxAlert>,
}

/// A gateway alert of the outbox (migration 050).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxAlert {
    /// What it tells of, `budget.soft_limit_reached` say: `X-Litegen-Event`.
    pub event: String,
    /// Its body, as it was raised.
    pub payload_json: String,
}

/// A delivery of the outbox as stored: where it stands and when its next
/// attempt is due. Times are the database's.
#[derive(Debug, Clone, PartialEq)]
pub struct OutboxRecord {
    pub id: String,
    pub generation_id: String,
    pub key_id: String,
    pub org_id: Option<String>,
    pub app_id: Option<String>,
    /// `pending`, `delivered` or `failed`.
    pub status: String,
    /// The attempts sent so far.
    pub attempts: i32,
    pub next_attempt_at: chrono::DateTime<chrono::Utc>,
    pub claimed_by: Option<String>,
    pub claimed_until: Option<chrono::DateTime<chrono::Utc>>,
    pub last_status_code: Option<i32>,
    pub last_error: Option<String>,
    /// The payload of the latest attempt: stored once per delivery, not on
    /// each attempt's row.
    pub payload_json: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub finished_at: Option<chrono::DateTime<chrono::Utc>>,
    /// When a redeliver last made it due again (migration 032).
    pub redelivered_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// What one attempt of an outbox delivery decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboxOutcome {
    /// Answered 2xx: the delivery is done.
    Delivered,
    /// Failed: the next attempt is due `after` from now, on the database's clock.
    Retry { after: chrono::Duration },
    /// Done without a 2xx: answered 410 Gone, its last attempt failed, or it
    /// can't be sent (the key or its webhook_url is gone, the URL is refused).
    Failed,
}

impl OutboxOutcome {
    /// The delivery's status after this outcome: `pending` while another
    /// attempt is to come.
    pub fn status(self) -> &'static str {
        match self {
            OutboxOutcome::Delivered => "delivered",
            OutboxOutcome::Retry { .. } => "pending",
            OutboxOutcome::Failed => "failed",
        }
    }

    /// How long from now the next attempt is due: for a retry only.
    pub fn retry_after(self) -> Option<chrono::Duration> {
        match self {
            OutboxOutcome::Retry { after } => Some(after),
            _ => None,
        }
    }
}

/// An attempt of an outbox delivery, as [`WebhookStore::finish_webhook_attempt`]
/// records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxAttempt<'a> {
    /// The attempts sent, this one included (unchanged when nothing was sent).
    pub attempts: i32,
    pub outcome: OutboxOutcome,
    pub status_code: Option<i32>,
    pub error: Option<&'a str>,
    /// The payload this attempt sent; `None` keeps the stored one.
    pub payload_json: Option<&'a str>,
}

/// What asking for a delivery to be sent again found
/// ([`WebhookStore::redeliver_webhook_delivery`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Redelivery {
    /// It had ended (`delivered` or `failed`): it is due again now, a fresh
    /// series of attempts under the same id. Its state now.
    Redelivered(OutboxRecord),
    /// It is still being sent: nothing changed.
    Pending(OutboxRecord),
    /// It was redelivered less than the cooldown ago: nothing changed. It
    /// may be asked for again at `retry_at`, on the database's clock.
    TooSoon { record: OutboxRecord, retry_at: chrono::DateTime<chrono::Utc> },
    /// The key has no delivery with that id.
    NotFound,
}

/// What a redeliver that changed nothing found, from `record` as stored now
/// (`None`: the key has no such delivery): still being sent, or ended and
/// redelivered less than `cooldown` ago.
pub(crate) fn redelivery_refused(record: Option<OutboxRecord>, cooldown: chrono::Duration) -> Redelivery {
    match record {
        None => Redelivery::NotFound,
        Some(record) if record.status == "pending" => Redelivery::Pending(record),
        Some(record) => {
            let retry_at = match record.redelivered_at {
                Some(at) => at + cooldown,
                // Ended and never redelivered: a race with another change; ask again at once.
                None => record.finished_at.unwrap_or(record.next_attempt_at),
            };
            Redelivery::TooSoon { record, retry_at }
        }
    }
}

/// What one purge of the webhook log deleted
/// ([`WebhookStore::purge_webhook_log`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WebhookLogPurged {
    /// Outbox deliveries that had ended.
    pub deliveries: u64,
    /// Attempt rows (`webhook_deliveries`).
    pub attempts: u64,
}
