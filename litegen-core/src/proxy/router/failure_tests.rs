use super::*;
use crate::providers::KeyTrouble;

/// E8: a provider with no usable credential is the documented 400
/// `provider_not_configured` (README, the BYO contract), wherever it is
/// noticed: the router used to answer 424.
#[test]
fn provider_not_configured_is_the_documented_400() {
    assert_eq!(ProxyError::not_configured("x").status_code(), 400);
}

/// Handlers review #5: a route none of whose deployments is configured
/// answers as a direct request to its provider would: 400
/// `provider_not_configured`, not retryable, no vendor reached. It
/// answered a retryable 502, though no retry can help.
#[test]
fn a_route_with_no_configured_deployment_answers_as_a_direct_request() {
    let mut one = Attempts::default();
    one.passed_over("fal", Skip::NotConfigured(None));
    let e = one.into_error("m");
    assert!(matches!(&e, ProxyError::ProviderNotConfigured { provider, .. } if provider == "fal"), "{e:?}");
    assert_eq!((e.status_code(), e.retryable(), e.reached_vendor()), (400, false, false), "{e}");
    let mut two = Attempts::default();
    two.passed_over("fal", Skip::NotConfigured(None));
    two.passed_over("replicate", Skip::NotConfigured(None));
    let e = two.into_error("m");
    assert!(matches!(&e, ProxyError::ProviderNotConfigured { .. }), "{e:?}");
    assert_eq!((e.status_code(), e.retryable()), (400, false), "{e}");
    assert!(e.to_string().contains("fal") && e.to_string().contains("replicate"), "names both: {e}");
}

/// Handlers review #5: a route whose every deployment's breaker is open
/// answers 503, retryable, after the shortest wait left (`Retry-After`,
/// whole seconds rounded up): when the first deployment is back. It
/// answered a 502 that said nothing of when to retry.
#[test]
fn a_route_whose_every_breaker_is_open_answers_503_after_the_shortest_wait() {
    let mut a = Attempts::default();
    a.passed_over("fal", Skip::Open(std::time::Duration::from_secs(30)));
    a.passed_over("replicate", Skip::Open(std::time::Duration::from_millis(4200)));
    let e = a.into_error("m");
    assert_eq!((e.status_code(), e.retryable(), e.reached_vendor()), (503, true, false), "{e}");
    assert_eq!(e.retry_after_secs(), Some(5), "{e}");
    assert!(e.to_string().contains("fal") && e.to_string().contains("replicate"), "{e}");
}

/// Handlers review #4: a refusal after a skipped deployment is no
/// reason to give up: the skipped one may serve the request once its
/// breaker closes. The answer is the retryable 502 that names the skip
/// and the refusal. With nothing skipped, the refusal stands (E9).
#[test]
fn a_refusal_wins_only_when_nothing_was_skipped() {
    let refusal = || ProviderError::InvalidRequest("cannot make 4K".into());
    let mut skipped = Attempts::default();
    skipped.passed_over("fal", Skip::Open(std::time::Duration::from_secs(10)));
    skipped.failed("replicate", refusal(), None);
    let e = skipped.into_error("m");
    assert_eq!((e.status_code(), e.retryable(), e.reached_vendor()), (502, true, false), "{e}");
    assert!(e.to_string().contains("fal: circuit open") && e.to_string().contains("cannot make 4K"), "{e}");
    let mut none_skipped = Attempts::default();
    none_skipped.failed("replicate", refusal(), None);
    let e = none_skipped.into_error("m");
    assert!(matches!(e, ProxyError::Refused { .. }), "{e:?}");
    assert_eq!((e.status_code(), e.retryable()), (400, false), "{e}");
}

/// Skips of both kinds (one breaker open, one provider missing) answer
/// the retryable 502 that names each, as before.
#[test]
fn mixed_skips_answer_a_retryable_502_that_names_each() {
    let mut a = Attempts::default();
    a.passed_over("fal", Skip::Open(std::time::Duration::from_secs(10)));
    a.passed_over("replicate", Skip::NotConfigured(None));
    let e = a.into_error("m");
    assert_eq!((e.status_code(), e.retryable(), e.reached_vendor()), (502, true, false), "{e}");
    assert!(e.to_string().contains("fal: circuit open") && e.to_string().contains("replicate: not configured"), "{e}");
}

/// A deployment whose row can't make what was asked for never will, so it
/// neither keeps the request retryable nor hides what the others say.
#[test]
fn a_row_that_cannot_make_the_request_leaves_the_answer_to_the_others() {
    let answer = |others: Vec<(&str, Skip)>| {
        let mut a = Attempts::default();
        a.passed_over("bfl", Skip::CannotRun("size must be a multiple of 32".into()));
        others.into_iter().for_each(|(provider, why)| a.passed_over(provider, why));
        a.into_error("m")
    };
    let secs = std::time::Duration::from_secs;
    let alone = answer(vec![]);
    assert!(matches!(&alone, ProxyError::Refused { .. }), "{alone:?}");
    assert_eq!((alone.status_code(), alone.retryable()), (400, false), "{alone}");
    assert!(alone.to_string().contains("bfl: size must be a multiple of 32"), "{alone}");
    let missing = answer(vec![("fal", Skip::NotConfigured(None))]);
    assert!(matches!(&missing, ProxyError::ProviderNotConfigured { provider, .. } if provider == "fal"), "{missing:?}");
    let open = answer(vec![("fal", Skip::Open(secs(9))), ("replicate", Skip::AtItsLimit(secs(4)))]);
    assert!(matches!(&open, ProxyError::CoolingDown { why: LeftAlone::Failing, retry_after_secs: 4, .. }), "{open:?}");
    let limited = answer(vec![("fal", Skip::AtItsLimit(secs(12)))]);
    assert!(matches!(&limited, ProxyError::CoolingDown { why: LeftAlone::AtTheirLimits, retry_after_secs: 12, .. }), "{limited:?}");
}

/// A refusal stays one, and no wait sets a provider up. So when that is all
/// there is, the caller isn't told to try again, but what was refused, and
/// which provider wasn't asked.
#[test]
fn a_refusal_beside_a_provider_nobody_set_up_is_no_reason_to_try_again() {
    let answer = |others: Vec<(&str, Skip)>| {
        let mut a = Attempts::default();
        others.into_iter().for_each(|(provider, why)| a.passed_over(provider, why));
        a.failed("fal", ProviderError::InvalidRequest("a loop can't end on a last frame".into()), None);
        a.into_error("m")
    };
    let e = answer(vec![("bedrock", Skip::NotConfigured(Some("it needs a bucket".into()))), ("bfl", Skip::CannotRun("too wide".into()))]);
    assert!(matches!(&e, ProxyError::Refused { provider, .. } if provider == "fal"), "{e:?}");
    assert_eq!((e.status_code(), e.retryable(), e.reached_vendor()), (400, false, false), "{e}");
    assert!(e.to_string().contains("a loop can't end on a last frame") && e.to_string().contains("it needs a bucket"), "{e}");
    // One that is only left alone for now may still serve it.
    let e = answer(vec![("bedrock", Skip::NotConfigured(None)), ("bfl", Skip::Open(std::time::Duration::from_secs(9)))]);
    assert_eq!((e.status_code(), e.retryable()), (502, true), "{e}");
}

/// A deployment whose row finds no room for the request's images may be asked
/// in a moment, whatever holds the others up.
#[test]
fn a_deployment_the_request_is_not_ready_for_may_be_asked_in_a_moment() {
    let answer = |others: Vec<(&str, Skip)>| {
        let mut a = Attempts::default();
        a.passed_over("fal", NotReady::Now(LeftAlone::NoRoom, "litegen is full".into()).into());
        others.into_iter().for_each(|(provider, why)| a.passed_over(provider, why));
        a.into_error("m")
    };
    for others in [vec![], vec![("bfl", Skip::CannotRun("too wide".into()))], vec![("replicate", Skip::Open(std::time::Duration::from_secs(9)))]] {
        let e = answer(others);
        assert!(matches!(&e, ProxyError::CoolingDown { why: LeftAlone::NoRoom, retry_after_secs: 1, .. }), "{e:?}");
        assert!(e.to_string().contains("fal: litegen is full"), "{e}");
    }
    let mixed = answer(vec![("replicate", Skip::NotConfigured(None))]);
    assert_eq!((mixed.status_code(), mixed.retryable()), (502, true), "{mixed}");
}

/// A vendor attempt wins over any skip: it may have billed, so the
/// caller's key must record it (E9).
#[test]
fn a_vendor_attempt_wins_over_skips() {
    let mut a = Attempts::default();
    a.passed_over("fal", Skip::Open(std::time::Duration::from_secs(10)));
    a.failed("replicate", ProviderError::RequestFailed { message: "boom".into(), status_code: Some(500), provider_error: None, retryable: true }, None);
    let e = a.into_error("m");
    assert!(e.reached_vendor(), "{e:?}");
    assert!(matches!(&e, ProxyError::VendorFailed { provider, .. } if provider == "replicate"), "{e:?}");
}

/// Handlers review #7: what a failed request's tenant-readable records
/// (its log row, a segmentation's row, the error artifact) keep of an
/// error: an internal error's fixed text, any other error's own. The
/// segmentation row and `log_failed_generation` both read it here.
#[test]
fn a_record_keeps_an_internal_errors_fixed_text_and_any_other_errors_own() {
    let internal = ProxyError::Internal("preservation stopped: task 3 panicked at src/proxy/preserve.rs:40".into());
    assert_eq!(internal.logged_message(), "internal server error");
    let refused = ProxyError::Refused { model: "m".into(), provider: "p".into(), message: "cannot make 4K".into() };
    assert_eq!(refused.logged_message(), refused.to_string());
}

/// E9: an adapter's refusal before any call is the caller's to fix: a
/// 400 that reached no vendor, so it spends no `Idempotency-Key`.
#[test]
fn a_refusal_before_any_call_is_not_a_vendor_attempt() {
    for err in [ProviderError::InvalidRequest("x".into()), ProviderError::ModelNotSupported { model: "m".into(), provider: "p".into() }] {
        let e = failure("m", "p", Some(err), None, false);
        assert!(!e.reached_vendor(), "{e}");
        assert_eq!(e.status_code(), 400, "{e}");
        assert!(!e.retryable(), "{e}");
    }
}

/// A job the vendor took can still bill: a refusal after it stays a
/// vendor attempt, and names the job.
#[test]
fn a_refusal_after_the_vendor_took_the_job_still_names_it() {
    let e = failure("m", "p", Some(ProviderError::InvalidRequest("x".into())), Some("job-1".into()), false);
    assert!(e.reached_vendor(), "{e}");
    assert!(e.to_string().contains("job-1"), "{e}");
}

/// E9: an adapter that finds no usable credential at call time is the
/// provider's `provider_not_configured`, naming the provider and keeping
/// the adapter's advice. It used to be a 400 `invalid_request_error`
/// that spent the key.
#[test]
fn a_missing_credential_is_provider_not_configured() {
    let advice = "kling: this credential is an access/secret key pair, which works only on Kling's legacy API; store a Kling API key instead";
    let e = failure("m", "kling", Some(ProviderError::NotConfigured(advice.into())), None, false);
    assert!(!e.reached_vendor(), "{e}");
    match e {
        ProxyError::ProviderNotConfigured { provider, detail } => assert_eq!((provider.as_str(), detail.as_deref()), ("kling", Some(advice))),
        other => panic!("not provider_not_configured: {other:?}"),
    }
}

/// An error says what the vendor made, which is what the gateway's operator
/// pays for. A refusal says that it made nothing, until the vendor has taken the
/// work: from then on its own word on that work does, and nothing else.
#[test]
fn an_error_says_what_its_vendor_made() {
    use crate::providers::Made::{Maybe, Nothing};
    let refused = |status_code| ProviderError::RequestFailed { message: "no".into(), status_code, provider_error: None, retryable: false };
    let verdict = |status_code| ProviderError::Verdict { message: "no".into(), status_code, provider_error: None };
    let limited = || ProviderError::RateLimited { provider: "p".into(), retry_after_ms: 1, message: "slow down".into(), provider_error: None };
    for (err, job, taken, made, status) in [
        (refused(Some(422)), None, false, Nothing, 400),
        (limited(), None, false, Nothing, 429),
        (ProviderError::InvalidRequest("x".into()), None, false, Nothing, 400),
        // A question about its job that was refused, a file that is gone.
        (refused(Some(404)), Some("j1"), false, Maybe, 400),
        (limited(), Some("j1"), false, Maybe, 429),
        (refused(None), None, true, Maybe, 502),
        (ProviderError::InvalidRequest("x".into()), None, true, Maybe, 400),
        (verdict(Some(422)), Some("j1"), true, Nothing, 400),
        (verdict(None), Some("j1"), true, Nothing, 502),
        (ProviderError::Lost { message: "gone".into(), provider_error: None, unwell: false }, None, false, Maybe, 502),
        (ProviderError::Timeout { timeout_ms: 1 }, None, false, Maybe, 504),
    ] {
        let shown = format!("{err:?}, job {job:?}, taken: {taken}");
        let e = failure("m", "p", Some(err), job.map(String::from), taken);
        assert_eq!((e.made(), e.status_code()), (made, status), "{shown}: {e:?}");
        assert!(e.reached_vendor() || !(taken || job.is_some()), "{shown}: a caller that sends it again pays twice");
    }
    assert_eq!(ProxyError::Internal("preservation stopped".into()).made(), Maybe, "litegen stopped at what the vendor had handed over");
    assert_eq!(ProxyError::not_configured("p").made(), Nothing);
}

/// Nobody is told to send again what a vendor may have made, whatever ended it. And a key keeps the answer that is the
/// last word on its request: the vendor's no, or a failure that may have been billed.
#[test]
fn a_key_keeps_what_may_have_been_billed_and_lets_go_of_what_may_pass() {
    let failed = |status_code, retryable| ProviderError::RequestFailed { message: "no".into(), status_code, provider_error: None, retryable };
    let limited = || ProviderError::RateLimited { provider: "p".into(), retry_after_ms: 1, message: "slow down".into(), provider_error: None };
    for (error, job, again, kept) in [
        (failed(Some(503), true), None, true, false),
        (failed(None, true), None, true, false),
        (limited(), None, true, false),
        // The job it had taken runs on.
        (limited(), Some("j1"), false, true),
        (failed(Some(422), false), None, false, true),
        (ProviderError::Timeout { timeout_ms: 1 }, None, false, true),
        (ProviderError::Timeout { timeout_ms: 1 }, Some("j1"), false, true),
        (ProviderError::Lost { message: "gone".into(), provider_error: None, unwell: true }, None, false, true),
        (ProviderError::InvalidRequest("too wide".into()), None, false, false),
    ] {
        let shown = format!("{error:?}, job {job:?}");
        let e = failure("m", "p", Some(error), job.map(String::from), false);
        assert_eq!((e.retryable(), e.is_the_last_word()), (again, kept), "{shown}: {e:?}");
    }
    let stopped = ProxyError::Internal("preservation stopped".into());
    assert_eq!((stopped.retryable(), stopped.is_the_last_word()), (false, true));
}

/// What a vendor says of the account it was called on is nothing the caller can change, whatever status it comes with. The
/// request keeps its `Idempotency-Key`, for when the account is put right.
#[test]
fn an_account_in_trouble_is_not_the_callers_to_fix() {
    let said = |code: &str| Some(serde_json::json!({ "error": { "message": "m", "type": code, "code": code } }));
    let failed = |status: u16, code: &str| ProviderError::RequestFailed {
        message: "no".into(),
        status_code: Some(status),
        provider_error: said(code),
        retryable: status == 429,
    };
    let limited =
        |ms: u64, code: &str| ProviderError::RateLimited { provider: "openai".into(), retry_after_ms: ms, message: "no".into(), provider_error: said(code) };
    for (error, trouble, status, again, wait) in [
        (failed(401, "invalid_api_key"), KeyTrouble::Refused, 424, false, None),
        (failed(400, "billing_hard_limit_reached"), KeyTrouble::NoCredit, 424, false, None),
        (limited(1000, "insufficient_quota"), KeyTrouble::NoCredit, 424, false, None),
        (failed(404, "model_not_found"), KeyTrouble::NotAllowed, 424, false, None),
        (failed(429, "rate_limit_exceeded"), KeyTrouble::Busy, 429, true, None),
        (limited(1200, "rate_limit_exceeded"), KeyTrouble::Busy, 429, true, Some(2)),
    ] {
        let shown = format!("{error:?}");
        let e = failure("m", "openai", Some(error), None, false).on(OnKey::Gateways);
        assert_eq!(e.account(), Some(&Account { trouble, on: OnKey::Gateways }), "{shown}");
        assert_eq!((e.status_code(), e.retryable(), e.retry_after_secs(), e.is_the_last_word()), (status, again, wait, false), "{shown}: {e:?}");
        let theirs = e.for_a_customer().expect("the gateway's account");
        assert!(theirs.to_string().contains("the gateway's account at openai") && !theirs.to_string().contains(": m"), "{theirs}");
        assert_eq!((theirs.status_code(), theirs.code(), theirs.retry_after_secs()), (status, e.code(), wait), "{theirs:?}");
    }
    // An org's own key is the org's to read about, and so is a request that was refused.
    let own = failure("m", "openai", Some(failed(401, "invalid_api_key")), None, false).on(OnKey::Saved("…dkey".into()));
    assert!(own.for_a_customer().is_none(), "{own:?}");
    assert_eq!(own.logged_message(), "openai rejected the request for model m: m. The request ran on the key saved under Providers (…dkey)");
    assert!(!own.to_string().contains("dkey"), "the server's log prints this: {own}");
    let refused = failure("m", "openai", Some(failed(400, "moderation_blocked")), None, false).on(OnKey::Saved("…dkey".into()));
    assert!(!refused.logged_message().contains("Providers"), "it says nothing of the key: {}", refused.logged_message());
    let refused = failure("m", "openai", Some(failed(400, "moderation_blocked")), None, false).on(OnKey::Gateways);
    assert!(refused.account().is_none() && refused.for_a_customer().is_none() && refused.is_the_last_word(), "{refused:?}");
    // Asked about a job it had taken, a vendor may have made it all the same.
    let taken = failure("m", "openai", Some(failed(401, "invalid_api_key")), Some("j1".into()), false).on(OnKey::Gateways);
    assert!(taken.account().is_none() && taken.is_the_last_word(), "{taken:?}");
}
