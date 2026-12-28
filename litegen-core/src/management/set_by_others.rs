//! What somebody else set of an API key, which holds the person it belongs to.
//!
//! People manage the keys they own, so whoever had a budget, a model list or a quota put on their key by the Owner or an Admin of their
//! organization could take it off again. So litegen keeps beside each key what others set of it (`api_keys.set_by_others`). Whoever may
//! write no keys but their own may make that tighter, and go back up to it, and no further. What was set is kept, and not by whom:
//! nobody loses the way back by tightening it.
//!
//! Only what somebody changes is theirs. An answer may come back whole, and a `PUT` clears what it leaves out, so whoever renames a key, or
//! notes something beside its limits, sends all the rest along as it is. That stays whose it was.
//!
//! The write judges it, in the transaction that holds the key's row (`db::accounts`), so that nothing comes between.

use std::collections::BTreeSet;
use std::fmt::Display;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::types::{EntityLimits, LimitsInput};
use crate::db::NewApiKey;
use crate::types::{is_same_moment, ApiKey, UpdateApiKeyRequest};

/// How whoever changes a key stands to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setter {
    /// It isn't theirs: what they set holds its person from then on.
    Another,
    /// It is theirs, and they may write every key of its organization: what they set is theirs, whoever set it before.
    Freely,
    /// It is theirs, and they may write no others.
    Held,
}

/// What a key has of all this when somebody asks for something else.
#[derive(Debug, Clone, Default)]
pub(crate) struct Has {
    token_quota: Option<f64>,
    rpm_limit: Option<u32>,
    expires_at: Option<DateTime<Utc>>,
    scopes: String,
    limits: LimitsInput,
}

impl Has {
    /// What `key` has, whose limits are `limits`: read where others are asked for.
    pub(crate) fn of(key: &ApiKey, limits: Option<EntityLimits>) -> Self {
        let limits = limits.map(|l| LimitsInput {
            max_budget_usd: Some(l.max_budget_usd),
            soft_budget_usd: l.soft_budget_usd,
            budget_duration: l.budget_duration,
            allowed_models: l.allowed_models,
            max_parallel_requests: l.max_parallel_requests,
            rpm_limit: l.rpm_limit,
            metadata: None,
        });
        Self {
            token_quota: key.token_quota,
            rpm_limit: key.rpm_limit,
            expires_at: key.expires_at,
            scopes: key.scopes.clone(),
            limits: limits.unwrap_or_default(),
        }
    }
}

/// What is asked of a key, as far as it may loosen what holds it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Asked<'a> {
    Settings(&'a UpdateApiKeyRequest),
    Limits(&'a LimitsInput),
    /// Its limits taken off.
    NoLimits,
    /// What it spent of its budget counted from nothing again.
    SpendFromNothing,
}

/// A change that would have loosened what somebody else set. The key is as it was.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Somebody else set {what} yourself: ask the Owner or an Admin of its organization")]
pub struct Loosens {
    /// The field of the request that would have.
    pub field: Option<&'static str>,
    what: String,
}

/// What others set of a key. A `None` holds nobody.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SetByOthers {
    #[serde(skip_serializing_if = "Option::is_none")]
    token_quota: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rpm_limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scopes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limits: Option<LimitsInput>,
}

impl SetByOthers {
    pub(crate) fn read(stored: Option<&str>) -> Self {
        stored.and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default()
    }

    pub(crate) fn stored(&self) -> Option<String> {
        (*self != Self::default()).then(|| serde_json::to_string(self).ok()).flatten()
    }

    /// What is set of a new key by whoever makes it for its organization, and for no person: rotating it gives it one.
    pub(crate) fn of(key: &NewApiKey<'_>) -> Self {
        if key.owner_user_id.is_some() {
            return Self::default();
        }
        Self {
            token_quota: key.token_quota,
            rpm_limit: key.rpm_limit,
            expires_at: key.expires_at,
            scopes: Some(key.scopes.to_string()),
            limits: key.limits.and_then(|(limits, _)| what_holds(limits)),
        }
    }

    /// This, once `who` has done what is `asked` of a key that `has` so much, if they may.
    pub(crate) fn after(&self, who: Setter, asked: Asked<'_>, has: &Has) -> Result<Self, Loosens> {
        if who == Setter::Held {
            return self.loosened_by(asked, has).map_or_else(|| Ok(self.clone()), Err);
        }
        let another = who == Setter::Another;
        let mut now = self.clone();
        match asked {
            Asked::Settings(req) => {
                now_whose(&mut now.token_quota, changed(req.token_quota, has.token_quota), another);
                now_whose(&mut now.rpm_limit, changed(req.rpm_limit, has.rpm_limit), another);
                now_whose(&mut now.expires_at, other_expiry(req, has), another);
                now_whose(&mut now.scopes, other_scopes(req, has).map(|scopes| Some(scopes.to_string())), another);
            }
            Asked::Limits(input) => {
                let (mut held, had) = (now.limits.take().unwrap_or_default(), &has.limits);
                // An amount goes with its window: the same in another window is another budget.
                let window = input.budget_duration != had.budget_duration;
                let of_the_budget = |asked: Option<f64>, was: Option<f64>| (window || asked != was).then_some(asked);
                let mut max = held.max_budget_usd.flatten();
                now_whose(&mut max, of_the_budget(input.max_budget_usd.flatten(), had.max_budget_usd.flatten()), another);
                held.max_budget_usd = max.map(Some);
                now_whose(&mut held.soft_budget_usd, of_the_budget(input.soft_budget_usd, had.soft_budget_usd), another);
                held.budget_duration = input.budget_duration.clone().filter(|_| has_a_budget(&held));
                now_whose(&mut held.allowed_models, other_models(input, has).then(|| input.allowed_models.clone()), another);
                now_whose(&mut held.rpm_limit, changed(Some(input.rpm_limit), had.rpm_limit), another);
                now_whose(&mut held.max_parallel_requests, changed(Some(input.max_parallel_requests), had.max_parallel_requests), another);
                now.limits = what_holds(&held);
            }
            Asked::NoLimits => now.limits = None,
            Asked::SpendFromNothing => {}
        }
        Ok(now)
    }

    /// What of `asked` goes past this. What the key `has` already goes past nothing.
    fn loosened_by(&self, asked: Asked<'_>, has: &Has) -> Option<Loosens> {
        match asked {
            Asked::Settings(req) => past("token_quota", changed(req.token_quota, has.token_quota), self.token_quota)
                .or_else(|| past("rpm_limit", changed(req.rpm_limit, has.rpm_limit), self.rpm_limit))
                .or_else(|| past("expires_at", other_expiry(req, has), self.expires_at))
                .or_else(|| {
                    let (asked, held) = (other_scopes(req, has)?, self.scopes.as_deref()?);
                    (!each(asked).is_subset(&each(held))).then(|| tighter("scopes", held))
                }),
            Asked::Limits(input) => {
                let (held, had) = (self.limits.as_ref()?, &has.limits);
                past("max_budget_usd", changed(Some(input.max_budget_usd.flatten()), had.max_budget_usd.flatten()), held.max_budget_usd.flatten())
                    .or_else(|| past("soft_budget_usd", changed(Some(input.soft_budget_usd), had.soft_budget_usd), held.soft_budget_usd))
                    .or_else(|| {
                        let window = held.budget_duration.as_deref().unwrap_or("none");
                        (has_a_budget(held) && ![&held.budget_duration, &had.budget_duration].contains(&&input.budget_duration)).then(|| Loosens {
                            field: Some("budget_duration"),
                            what: format!(
                                "your key's budget_duration to {window}, and with another its spend would count from nothing again, so you can't change it"
                            ),
                        })
                    })
                    .or_else(|| {
                        let models = held.allowed_models.as_ref().filter(|_| other_models(input, has))?;
                        let within = input.allowed_models.as_ref().is_some_and(|asked| asked.iter().all(|model| models.contains(model)));
                        (!within).then(|| Loosens {
                            field: Some("allowed_models"),
                            what: "your key's allowed_models, so you can take models off the list, but not add any or drop it,".into(),
                        })
                    })
                    .or_else(|| past("rpm_limit", changed(Some(input.rpm_limit), had.rpm_limit), held.rpm_limit))
                    .or_else(|| {
                        past("max_parallel_requests", changed(Some(input.max_parallel_requests), had.max_parallel_requests), held.max_parallel_requests)
                    })
            }
            Asked::NoLimits => self.limits.as_ref().map(|_| Loosens { field: None, what: "your key's limits, so you can't take them off".into() }),
            Asked::SpendFromNothing => self
                .limits
                .as_ref()
                .filter(|held| has_a_budget(held))
                .map(|_| Loosens { field: None, what: "your key's budget, so you can't start it anew".into() }),
        }
    }
}

/// What is `asked` of a field, unless the key `has` just that.
fn changed<T: PartialEq>(asked: Option<T>, has: T) -> Option<T> {
    asked.filter(|asked| *asked != has)
}

/// The expiry that `req` gives, unless the key `has` just that.
fn other_expiry(req: &UpdateApiKeyRequest, has: &Has) -> Option<Option<DateTime<Utc>>> {
    changed(req.expires_at, has.expires_at).filter(|asked| !asked.zip(has.expires_at).is_some_and(|(asked, has)| is_same_moment(asked, has)))
}

/// The scopes that `req` gives, unless the key `has` just those.
fn other_scopes<'a>(req: &'a UpdateApiKeyRequest, has: &Has) -> Option<&'a str> {
    req.scopes.as_deref().filter(|asked| each(asked) != each(&has.scopes))
}

fn each(scopes: &str) -> BTreeSet<&str> {
    scopes.split(',').map(str::trim).filter(|scope| !scope.is_empty()).collect()
}

/// Whether `input` lets a key that `has` its models use others, in whichever order it names them.
fn other_models(input: &LimitsInput, has: &Has) -> bool {
    fn named(limits: &LimitsInput) -> Option<BTreeSet<&String>> {
        limits.allowed_models.as_ref().map(|models| models.iter().collect())
    }
    named(input) != named(&has.limits)
}

/// Keeps beside a key what of one field is others': the value `another` changed it to, and nothing once its own person, who may write
/// every key, has changed it. What nobody `changed` stays whose it was.
fn now_whose<T>(others: &mut Option<T>, changed: Option<Option<T>>, another: bool) {
    if let Some(value) = changed {
        *others = value.filter(|_| another);
    }
}

/// `asked`, if it is more than others `set` of `field`, or takes that off.
fn past<T: PartialOrd + Display>(field: &'static str, asked: Option<Option<T>>, set: Option<T>) -> Option<Loosens> {
    let (asked, set) = (asked?, set?);
    asked.as_ref().is_none_or(|asked| *asked > set).then(|| tighter(field, set))
}

fn tighter(field: &'static str, set: impl Display) -> Loosens {
    Loosens { field: Some(field), what: format!("your key's {field} to {set}, so you can only tighten it") }
}

fn has_a_budget(limits: &LimitsInput) -> bool {
    limits.max_budget_usd.flatten().is_some() || limits.soft_budget_usd.is_some()
}

/// `limits` as far as they hold anybody: what is noted beside them doesn't.
fn what_holds(limits: &LimitsInput) -> Option<LimitsInput> {
    let holds = has_a_budget(limits) || limits.allowed_models.is_some() || limits.rpm_limit.is_some() || limits.max_parallel_requests.is_some();
    holds.then(|| LimitsInput { metadata: None, ..limits.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(json: serde_json::Value) -> LimitsInput {
        serde_json::from_value(json).unwrap()
    }

    fn settings(json: serde_json::Value) -> UpdateApiKeyRequest {
        serde_json::from_value(json).unwrap()
    }

    /// What is kept beside a key is read back as it was, and nothing at all where nothing holds.
    #[test]
    fn what_others_set_is_kept_as_far_as_it_holds() {
        let (none, has) = (SetByOthers::default(), Has::default());
        let req = settings(serde_json::json!({ "token_quota": 5, "rpm_limit": 4294967295u32, "expires_at": "2099-01-01T00:00:00Z", "scopes": "read" }));
        let set = none.after(Setter::Another, Asked::Settings(&req), &has).unwrap();
        let input = limits(serde_json::json!({ "max_budget_usd": 5, "metadata": { "for": "the shop" } }));
        let set = set.after(Setter::Another, Asked::Limits(&input), &has).unwrap();
        let stored = set.stored().unwrap();
        assert_eq!(SetByOthers::read(Some(&stored)), set);
        assert!(!stored.contains("the shop"), "{stored}");
        assert_eq!((none.stored(), SetByOthers::read(None), SetByOthers::read(Some("no JSON"))), (None, none.clone(), none.clone()));

        // A row that sets nothing holds nobody, and neither does what its person set who may write every key.
        assert_eq!(
            none.after(Setter::Another, Asked::Limits(&limits(serde_json::json!({ "budget_duration": "1mo", "max_budget_usd": null }))), &has).unwrap(),
            none
        );
        let has = Has { token_quota: Some(5.0), rpm_limit: Some(u32::MAX), expires_at: set.expires_at, scopes: "read".into(), limits: input.clone() };
        let cleared = settings(serde_json::json!({ "token_quota": null, "rpm_limit": 7, "expires_at": null, "scopes": "generate" }));
        let more = limits(serde_json::json!({ "max_budget_usd": 6 }));
        let theirs = set.after(Setter::Freely, Asked::Settings(&cleared), &has).unwrap().after(Setter::Freely, Asked::Limits(&more), &has).unwrap();
        assert_eq!(theirs, none);
        assert_eq!(set.after(Setter::Another, Asked::NoLimits, &has).unwrap().limits, None);
        assert_eq!(set.after(Setter::Another, Asked::SpendFromNothing, &has).unwrap(), set);
    }

    /// What somebody sends as the key has it is changed by nobody, whoever sends it: it holds as far as others had set it, or it doesn't. So it is
    /// refused to nobody either, where the key has more than others are known to have set: an old server beside this one keeps no note of that.
    #[test]
    fn what_a_key_has_already_is_nobodys_change() {
        let has = Has {
            token_quota: Some(10.0),
            rpm_limit: Some(60),
            expires_at: Some("2099-01-01T00:00:00Z".parse().unwrap()),
            scopes: "generate, read".into(),
            limits: limits(
                serde_json::json!({ "max_budget_usd": 3, "soft_budget_usd": 2, "budget_duration": "1mo", "allowed_models": ["a/b", "c/d"], "rpm_limit": 9, "max_parallel_requests": 2 }),
            ),
        };
        let req = settings(
            serde_json::json!({ "name": "renamed", "token_quota": 10, "rpm_limit": 60, "expires_at": "2099-01-01T01:00:00+01:00", "scopes": "read,generate" }),
        );
        let input = LimitsInput {
            allowed_models: Some(vec!["c/d".into(), "a/b".into()]),
            metadata: Some(serde_json::json!({ "for": "the shop" })),
            ..has.limits.clone()
        };
        let tighter = SetByOthers {
            token_quota: Some(5.0),
            rpm_limit: Some(1),
            expires_at: Some("2030-01-01T00:00:00Z".parse().unwrap()),
            scopes: Some("read".into()),
            limits: Some(limits(
                serde_json::json!({ "max_budget_usd": 1, "soft_budget_usd": 1, "budget_duration": "1d", "allowed_models": ["a/b"], "rpm_limit": 1, "max_parallel_requests": 1 }),
            )),
        };
        for others in [SetByOthers::default(), tighter] {
            for who in [Setter::Another, Setter::Freely, Setter::Held] {
                let then = others.after(who, Asked::Settings(&req), &has).unwrap().after(who, Asked::Limits(&input), &has).unwrap();
                let budget = |set: &SetByOthers| set.limits.clone().map(|limits| LimitsInput { budget_duration: None, ..limits });
                assert_eq!(
                    (SetByOthers { limits: None, ..then.clone() }, budget(&then)),
                    (SetByOthers { limits: None, ..others.clone() }, budget(&others)),
                    "{who:?}"
                );
            }
        }
    }

    /// Of a budget, what is changed goes with its window, and another window with both amounts.
    #[test]
    fn an_amount_is_held_with_its_window() {
        let has = Has { limits: limits(serde_json::json!({ "max_budget_usd": 5, "soft_budget_usd": 4, "budget_duration": "1mo" })), ..Default::default() };
        for (asked, held) in [
            (
                serde_json::json!({ "max_budget_usd": 3, "soft_budget_usd": 4, "budget_duration": "1mo" }),
                serde_json::json!({ "max_budget_usd": 3, "budget_duration": "1mo" }),
            ),
            (
                serde_json::json!({ "max_budget_usd": 5, "soft_budget_usd": 1, "budget_duration": "1mo" }),
                serde_json::json!({ "soft_budget_usd": 1, "budget_duration": "1mo" }),
            ),
            (
                serde_json::json!({ "max_budget_usd": 5, "soft_budget_usd": 4, "budget_duration": "1w" }),
                serde_json::json!({ "max_budget_usd": 5, "soft_budget_usd": 4, "budget_duration": "1w" }),
            ),
            // One that is taken off holds nobody, and the other is the key's person's own.
            (serde_json::json!({ "soft_budget_usd": 4, "budget_duration": "1mo" }), serde_json::json!({})),
        ] {
            let set = SetByOthers::default().after(Setter::Another, Asked::Limits(&limits(asked.clone())), &has).unwrap();
            assert_eq!(set.limits.unwrap_or_default(), limits(held), "{asked}");
        }
    }

    #[test]
    fn who_is_held_is_told_by_what() {
        let set = SetByOthers {
            token_quota: Some(20.0),
            expires_at: Some("2099-01-01T00:00:00Z".parse().unwrap()),
            scopes: Some("generate, read".into()),
            limits: Some(limits(serde_json::json!({ "max_budget_usd": 5, "allowed_models": ["a/b"] }))),
            ..Default::default()
        };
        let has =
            Has { token_quota: set.token_quota, expires_at: set.expires_at, scopes: "read".into(), limits: set.limits.clone().unwrap(), ..Default::default() };
        let held = |asked: Asked<'_>| set.after(Setter::Held, asked, &has).map(|_| ()).map_err(|why| (why.field, why.to_string()));
        let ask = "yourself: ask the Owner or an Admin of its organization";
        for (req, field, says) in [
            (serde_json::json!({ "token_quota": 21 }), "token_quota", "Somebody else set your key's token_quota to 20, so you can only tighten it"),
            (
                serde_json::json!({ "expires_at": null }),
                "expires_at",
                "Somebody else set your key's expires_at to 2099-01-01 00:00:00 UTC, so you can only tighten it",
            ),
            (serde_json::json!({ "scopes": "read,admin" }), "scopes", "Somebody else set your key's scopes to generate, read, so you can only tighten it"),
        ] {
            assert_eq!(held(Asked::Settings(&settings(req))), Err((Some(field), format!("{says} {ask}"))));
        }
        for (input, field) in [
            (serde_json::json!({ "max_budget_usd": 5, "budget_duration": "1d", "allowed_models": [] }), "budget_duration"),
            (serde_json::json!({ "max_budget_usd": 5 }), "allowed_models"),
        ] {
            let (named, says) = held(Asked::Limits(&limits(input))).unwrap_err();
            assert_eq!(named, Some(field));
            assert!(says.starts_with("Somebody else set your key's ") && says.ends_with(ask), "{says}");
        }
        for asked in [Asked::NoLimits, Asked::SpendFromNothing] {
            assert_eq!(held(asked).unwrap_err().0, None);
        }
        // What nobody else set is theirs.
        for (quota, rpm) in [(serde_json::json!(20), serde_json::json!(1_000_000)), (serde_json::json!(0), serde_json::Value::Null)] {
            assert_eq!(held(Asked::Settings(&settings(serde_json::json!({ "token_quota": quota, "rpm_limit": rpm, "scopes": "", "name": "x" })))), Ok(()));
        }
        assert_eq!(
            held(Asked::Limits(&limits(serde_json::json!({ "max_budget_usd": 0, "soft_budget_usd": 0, "allowed_models": ["a/b"], "rpm_limit": 9 })))),
            Ok(())
        );
    }
}
