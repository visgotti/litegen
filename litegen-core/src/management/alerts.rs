//! What the gateway's operator is told without asking. An alert is a `POST` of JSON to the gateway's
//! `alert_webhook_url`. It waits in the webhook outbox, so a restart loses none, and a receiver that was down gets it
//! once it is back ([`raise_alert`]).
//!
//! A budget is told of as it is reached, once a window. Whatever else goes on being wrong is told of once an hour
//! ([`tell_hourly`]): somebody who is told at every request stops reading.
//!
//! Most people read it in Slack or Discord, and those turn away a message without a text. So every alert says what
//! happened in a sentence, in `text`, where Slack looks, and in `content`, where Discord does. A program goes by `type`
//! and the fields beside it.

use std::sync::{Arc, Weak};

use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use super::types::{EntityLimits, EntityType};
use crate::access::present::Presenting;
use crate::api::middleware::AppState;
use crate::db::{DatabaseStore, OutboxAlert, OutboxDelivery};
use crate::providers::KeyTrouble;
use crate::proxy::router::{News, Operator, ProxyRouter};
use crate::proxy::webhook::{alert_url, raise_alert};

/// The most characters of an alert's sentence. Discord takes 2,000.
const LONGEST: usize = 1_900;

/// Tell of `event`, which `says` tells people in a sentence and `facts` a program, about the organization `org_id` where
/// it is about one.
pub(crate) async fn tell(presenting: Presenting, event: &str, org_id: Option<&str>, says: &str, facts: Value) {
    raise_alert(presenting, org_id, alert(event, says, facts), None).await;
}

/// [`tell`], once an hour of the same `subject`, however many replicas have it to tell: the hour's first makes the row, whose
/// id the others would have to give theirs too.
async fn tell_hourly(presenting: Presenting, event: &str, subject: &str, org_id: Option<&str>, says: &str, facts: Value) {
    let hour = chrono::Utc::now().timestamp() / 3600;
    let id = uuid::Uuid::from_slice(&Sha256::digest(format!("{event}\n{subject}\n{hour}"))[..16]).unwrap_or_default();
    raise_alert(presenting, org_id, alert(event, says, facts), Some(format!("whd-{id}"))).await;
}

fn alert(event: &str, says: &str, facts: Value) -> OutboxAlert {
    OutboxAlert { event: event.to_string(), payload_json: for_people(event, says, facts).to_string() }
}

/// An alert about nothing, for whoever wants to see one arrive.
pub(crate) fn a_test() -> OutboxAlert {
    let says = "this is a test alert. Whatever needs the operator of this gateway will be told here: a budget that is reached, a vendor that refuses its key or keeps failing.";
    alert("alert.test", says, json!({ "at": chrono::Utc::now() }))
}

// ─── What the router finds out ──────────────────────────────────────────────

/// Sends on what the router finds out ([`ProxyRouter::tells`]).
pub struct ToTheOperator {
    /// Weakly: the router holds this.
    router: Weak<ProxyRouter>,
    db: Arc<dyn DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    mode: crate::config::Mode,
}

impl ToTheOperator {
    pub fn of(state: &AppState) -> Arc<Self> {
        Arc::new(Self { router: Arc::downgrade(&state.router), db: state.db.clone(), secrets_key: state.secrets_key, mode: state.mode })
    }
}

impl Operator for ToTheOperator {
    fn hears(&self, news: News) {
        let Some(router) = self.router.upgrade().filter(|router| alert_url(router).is_some()) else { return };
        let presenting = Presenting { router, db: self.db.clone(), secrets_key: self.secrets_key, mode: self.mode };
        crate::shutdown::spawn_tracked(async move {
            let Telling { event, subject, says, facts } = telling(news);
            tell_hourly(presenting, event, &subject, None, &says, facts).await;
        });
    }
}

/// How a piece of news is told, and what about: the same `subject` is told of once an hour.
struct Telling {
    event: &'static str,
    subject: String,
    says: String,
    facts: Value,
}

fn telling(news: News) -> Telling {
    let at = chrono::Utc::now();
    // A vendor's words, short enough to be read beside ours.
    let short = |error: &str| crate::api::errors::repeated(error, 500).trim_end_matches('.').to_string();
    match news {
        News::KeyTrouble { provider, key, trouble, model, error } => {
            let error = short(&error);
            let otherwise = "unless the provider has another key that can serve them";
            let (event, says) = match (trouble, &model) {
                (KeyTrouble::NoCredit, _) => {
                    ("vendor.no_credit", format!("the gateway's account at {provider}, key {key}, can't pay ({error}). Requests there fail until it is topped up, {otherwise}."))
                }
                (_, Some(model)) => ("vendor.key_refused", format!("{provider} doesn't let the gateway's key {key} use {model} ({error}). Requests for it fail, {otherwise}.")),
                (_, None) => ("vendor.key_refused", format!("{provider} refuses the gateway's key {key} ({error}). Requests there fail until it is replaced, {otherwise}.")),
            };
            let subject = format!("{provider}\n{key}\n{}", model.as_deref().unwrap_or_default());
            Telling { event, subject, says, facts: json!({ "provider": provider, "key": key, "model": model, "error": error, "at": at }) }
        }
        News::Failing { provider, model, failures, for_seconds, error } => {
            let error = short(&error);
            let what = match &model {
                Some(model) => format!("{model} keeps failing at {provider}"),
                None => format!("{provider} takes no more requests on the gateway's own key for now"),
            };
            let says = format!("{what}: {failures} requests in a row, the last with: {error}. litegen leaves it alone for {for_seconds} s, and then tries it again.");
            let subject = format!("{provider}\n{}", model.as_deref().unwrap_or_default());
            let facts = json!({ "provider": provider, "model": model, "failures": failures, "for_seconds": for_seconds, "error": error, "at": at });
            Telling { event: "vendor.failing", subject, says, facts }
        }
        News::StoreFailing { error } => {
            let error = short(&error);
            let says = format!("litegen's own store takes no files ({error}). Until it does, results can't be kept: pictures are answered and can't be fetched again, and finished videos and 3D models wait.");
            Telling { event: "storage.failing", subject: String::new(), says, facts: json!({ "error": error, "at": at }) }
        }
    }
}

// ─── A receiver that never takes a job's webhook ────────────────────────────

/// Tell that `delivery`, a job's webhook, isn't sent again: its receiver at `host` never took it, and last it did `why`. Once
/// an hour for each organization.
pub(crate) async fn webhook_given_up(presenting: Presenting, delivery: &OutboxDelivery, host: &str, why: &str, attempts: i32) {
    if alert_url(&presenting.router).is_none() {
        return;
    }
    let db = presenting.db.clone();
    let key = match uuid::Uuid::parse_str(&delivery.key_id) {
        Ok(id) => db.get_api_key(&id).await.ok().flatten().map(|key| key.name),
        Err(_) => None,
    };
    let org = match &delivery.org_id {
        Some(id) => db.get_organization(id).await.ok().flatten().map(|org| format!(" of the organization '{}'", org.name)),
        None => None,
    };
    let (key, org) = (key.as_deref().unwrap_or(&delivery.key_id), org.unwrap_or_default());
    let tries = if attempts == 1 { "1 attempt".to_string() } else { format!("{attempts} attempts") };
    let says = format!(
        "the key '{key}'{org} gets no webhook for the job {}: {host} {why}, after {tries}, and it isn't sent again. What the job made can still be fetched.",
        delivery.generation_id
    );
    let facts = json!({
        "org_id": delivery.org_id, "key_id": delivery.key_id, "generation_id": delivery.generation_id, "delivery_id": delivery.id,
        "host": host, "error": why, "attempts": attempts, "at": chrono::Utc::now(),
    });
    let whose = delivery.org_id.clone().unwrap_or_default();
    tell_hourly(presenting, "webhook.failing", &whose, Some(whose.as_str()).filter(|org| !org.is_empty()), &says, facts).await;
}

// ─── What an alert says ─────────────────────────────────────────────────────

/// The JSON of an alert. What it says may have names in it that its customers chose, and those are to call nobody.
///
/// @see <https://docs.slack.dev/messaging/formatting-message-text> (2026-12-27) — "Slack uses `&`, `<`, and `>` as control
///   characters for special parsing in text objects, so they must be converted to HTML entities"
/// @see <https://docs.discord.com/developers/resources/message#allowed-mentions-object> (2026-12-27) — "If you want to
///   completely suppress all mentions in the message, you can configure the allowed_mentions field": `"parse": []`
fn for_people(event: &str, says: &str, mut facts: Value) -> Value {
    let line: String = format!("litegen: {says}").split_whitespace().collect::<Vec<_>>().join(" ");
    let line = crate::api::errors::repeated(&line, LONGEST).into_owned();
    facts["type"] = event.into();
    facts["text"] = line.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").into();
    facts["content"] = line.into();
    facts["allowed_mentions"] = json!({ "parse": [] });
    facts
}

/// `usd` as people write it: to the cent, and what is less than a dollar as exactly as it takes.
pub(super) fn dollars(usd: f64) -> String {
    if usd >= 1.0 {
        return format!("${usd:.2}");
    }
    let exact = format!("{usd:.4}");
    let short = exact.trim_end_matches('0');
    format!("${}", if short.len() < 4 { &exact[..4] } else { short })
}

/// What a budget of `limits` has come to, of which the principal has spent `spend`. `hard`: the one that refuses, else
/// the one that only alerts.
pub(super) async fn budget_reached(db: &dyn DatabaseStore, limits: &EntityLimits, hard: bool, spend: f64) -> String {
    let who = named(db, limits).await;
    let again = limits.budget_reset_at.map(|at| at.format("%Y-%m-%d %H:%M UTC").to_string());
    let spent = dollars(spend);
    if !hard {
        let threshold = dollars(limits.soft_budget_usd.unwrap_or_default());
        let most = limits.max_budget_usd.map(|max| format!(" Its budget is {}.", dollars(max))).unwrap_or_default();
        let again = again.map(|at| format!(" It starts again on {at}.")).unwrap_or_default();
        return format!("{who} has spent {spent} and reached its alert threshold of {threshold}.{most}{again}");
    }
    let max = limits.max_budget_usd.unwrap_or_default();
    let until = again.map(|at| format!(" until it starts again on {at}")).unwrap_or_default();
    let of = match limits.entity_type {
        EntityType::OrgCap => format!("used {spent} of the {} it may use of the gateway's vendor keys", dollars(max)),
        _ => format!("spent {spent} of its {} budget", dollars(max)),
    };
    let now = if spend >= max { "its requests are now refused" } else { "requests that cost more than is left are now refused" };
    format!("{who} has {of}; {now}{until}.")
}

/// Whose `limits` they are, as people know it: by its name, where it still has one.
async fn named(db: &dyn DatabaseStore, limits: &EntityLimits) -> String {
    let id = limits.entity_id.as_str();
    // A member's and an end user's row has the organization's id before its own.
    let org = limits.org_id.as_deref().unwrap_or_default();
    let own = id.strip_prefix(org).and_then(|rest| rest.strip_prefix(':')).unwrap_or(id);
    let (what, name) = match limits.entity_type {
        EntityType::Key => {
            let key = match uuid::Uuid::parse_str(id) {
                Ok(id) => db.get_api_key(&id).await.ok().flatten(),
                Err(_) => None,
            };
            ("key", key.map(|key| key.name))
        }
        EntityType::Org | EntityType::OrgCap => ("organization", db.get_organization(id).await.ok().flatten().map(|org| org.name)),
        EntityType::App => ("application", db.get_application(id).await.ok().flatten().map(|app| app.name)),
        EntityType::Member => ("member", db.get_user_by_id(own).await.ok().flatten().map(|user| user.email)),
        EntityType::EndUser => ("end user", None),
    };
    format!("the {what} '{}'", name.as_deref().unwrap_or(own))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alert_says_the_same_to_slack_and_to_discord_and_calls_nobody() {
        let alert = for_people("budget.soft_limit_reached", "the key 'Tom & <!channel>\n@here' has spent $1", json!({ "spend_usd": 1.0, "type": "x" }));
        assert_eq!(alert["text"], "litegen: the key 'Tom &amp; &lt;!channel&gt; @here' has spent $1");
        assert_eq!(alert["content"], "litegen: the key 'Tom & <!channel> @here' has spent $1");
        assert_eq!((&alert["type"], &alert["spend_usd"], &alert["allowed_mentions"]["parse"]), (&json!("budget.soft_limit_reached"), &json!(1.0), &json!([])));
        let long = for_people("x", &"é".repeat(9_000), json!({}));
        assert!(long["content"].as_str().unwrap().chars().count() <= LONGEST + 1);
    }

    /// Each piece of news in a sentence that says whose matter it is and what follows, with the same told a program.
    #[test]
    fn what_the_router_finds_out_is_told_in_a_sentence() {
        let key = |trouble, model: Option<&str>| News::KeyTrouble {
            provider: "openai".into(),
            key: "…7x9z".into(),
            trouble,
            model: model.map(str::to_string),
            error: "OpenAI answered HTTP 401: Incorrect API key provided.".into(),
        };
        let failing = |model: Option<&str>| News::Failing { provider: "fal".into(), model: model.map(str::to_string), failures: 5, for_seconds: 30, error: "overloaded.".into() };
        for (news, event, says) in [
            (key(KeyTrouble::Refused, None), "vendor.key_refused", "openai refuses the gateway's key …7x9z (OpenAI answered HTTP 401: Incorrect API key provided). Requests there fail until it is replaced"),
            (key(KeyTrouble::NoCredit, None), "vendor.no_credit", "the gateway's account at openai, key …7x9z, can't pay (OpenAI answered"),
            (key(KeyTrouble::NotAllowed, Some("openai/gpt-image-2")), "vendor.key_refused", "openai doesn't let the gateway's key …7x9z use openai/gpt-image-2 ("),
            (failing(Some("fal/flux-dev")), "vendor.failing", "fal/flux-dev keeps failing at fal: 5 requests in a row, the last with: overloaded. litegen leaves it alone for 30 s"),
            (failing(None), "vendor.failing", "fal takes no more requests on the gateway's own key for now: 5 requests in a row"),
            (News::StoreFailing { error: "the disk is full".into() }, "storage.failing", "litegen's own store takes no files (the disk is full). Until it does, results can't be kept"),
        ] {
            let told = telling(news);
            assert_eq!(told.event, event);
            assert!(told.says.starts_with(says), "{}", told.says);
            assert!(told.facts["error"].is_string() && told.facts["at"].is_string(), "{}", told.facts);
        }
        let subjects = [key(KeyTrouble::Refused, None), key(KeyTrouble::NotAllowed, Some("a")), key(KeyTrouble::NotAllowed, Some("b"))].map(|news| telling(news).subject);
        assert!(subjects[0] != subjects[1] && subjects[1] != subjects[2], "each is told of by itself: {subjects:?}");
    }

    #[test]
    fn money_is_written_as_people_write_it() {
        for (usd, written) in [(0.0, "$0.00"), (0.053, "$0.053"), (0.08, "$0.08"), (0.5, "$0.50"), (0.0004, "$0.0004"), (1.0, "$1.00"), (1234.567, "$1234.57")] {
            assert_eq!(dollars(usd), written);
        }
    }

    /// Each kind of budget, by the name of whoever it belongs to, and what comes of it.
    #[tokio::test]
    async fn a_budgets_alert_names_whose_it_is_and_what_follows() {
        let db = crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap();
        let org = crate::api::middleware::DEFAULT_ORG_ID;
        let name = crate::db::prelude::OrgStore::get_organization(&db, org).await.unwrap().unwrap().name;
        let at = chrono::DateTime::parse_from_rfc3339("2027-01-01T00:00:00Z").unwrap().to_utc();
        let limits = |entity_type: EntityType, id: &str, max: Option<f64>, soft: Option<f64>, reset: Option<chrono::DateTime<chrono::Utc>>| -> EntityLimits {
            serde_json::from_value(json!({
                "entity_type": entity_type, "entity_id": id, "org_id": org, "max_budget_usd": max, "soft_budget_usd": soft, "budget_reset_at": reset,
                "spend_usd": 0.0, "created_at": at, "updated_at": at,
            }))
            .unwrap()
        };
        for (limits, hard, spend, says) in [
            (limits(EntityType::Org, org, Some(50.0), Some(40.0), Some(at)), false, 41.0,
             format!("the organization '{name}' has spent $41.00 and reached its alert threshold of $40.00. Its budget is $50.00. It starts again on 2027-01-01 00:00 UTC.")),
            (limits(EntityType::OrgCap, org, Some(50.0), None, Some(at)), true, 50.0,
             format!("the organization '{name}' has used $50.00 of the $50.00 it may use of the gateway's vendor keys; its requests are now refused until it starts again on 2027-01-01 00:00 UTC.")),
            (limits(EntityType::EndUser, &format!("{org}:ann@example.com"), Some(2.0), None, None), true, 1.5,
             "the end user 'ann@example.com' has spent $1.50 of its $2.00 budget; requests that cost more than is left are now refused.".to_string()),
            (limits(EntityType::Key, "gone", Some(0.0), None, None), true, 0.0, "the key 'gone' has spent $0.00 of its $0.00 budget; its requests are now refused.".to_string()),
        ] {
            assert_eq!(budget_reached(&db, &limits, hard, spend).await, says);
        }
    }
}
