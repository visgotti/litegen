use super::*;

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
    one.skipped_unconfigured("fal");
    let e = one.into_error("m");
    assert!(matches!(&e, ProxyError::ProviderNotConfigured { provider, .. } if provider == "fal"), "{e:?}");
    assert_eq!((e.status_code(), e.retryable(), e.reached_vendor()), (400, false, false), "{e}");
    let mut two = Attempts::default();
    two.skipped_unconfigured("fal");
    two.skipped_unconfigured("replicate");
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
    a.skipped_open("fal", std::time::Duration::from_secs(30));
    a.skipped_open("replicate", std::time::Duration::from_millis(4200));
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
    skipped.skipped_open("fal", std::time::Duration::from_secs(10));
    skipped.failed("replicate", refusal());
    let e = skipped.into_error("m");
    assert_eq!((e.status_code(), e.retryable(), e.reached_vendor()), (502, true, false), "{e}");
    assert!(e.to_string().contains("fal: circuit open") && e.to_string().contains("cannot make 4K"), "{e}");
    let mut none_skipped = Attempts::default();
    none_skipped.failed("replicate", refusal());
    let e = none_skipped.into_error("m");
    assert!(matches!(e, ProxyError::Refused { .. }), "{e:?}");
    assert_eq!((e.status_code(), e.retryable()), (400, false), "{e}");
}

/// Skips of both kinds (one breaker open, one provider missing) answer
/// the retryable 502 that names each, as before.
#[test]
fn mixed_skips_answer_a_retryable_502_that_names_each() {
    let mut a = Attempts::default();
    a.skipped_open("fal", std::time::Duration::from_secs(10));
    a.skipped_unconfigured("replicate");
    let e = a.into_error("m");
    assert_eq!((e.status_code(), e.retryable(), e.reached_vendor()), (502, true, false), "{e}");
    assert!(e.to_string().contains("fal: circuit open") && e.to_string().contains("replicate: not configured"), "{e}");
}

/// A vendor attempt wins over any skip: it may have billed, so the
/// caller's key must record it (E9).
#[test]
fn a_vendor_attempt_wins_over_skips() {
    let mut a = Attempts::default();
    a.skipped_open("fal", std::time::Duration::from_secs(10));
    a.failed("replicate", ProviderError::RequestFailed { message: "boom".into(), status_code: Some(500), provider_error: None, retryable: true });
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
        let e = failure("m", "p", Some(err), None);
        assert!(!e.reached_vendor(), "{e}");
        assert_eq!(e.status_code(), 400, "{e}");
        assert!(!e.retryable(), "{e}");
    }
}

/// A job the vendor took can still bill: a refusal after it stays a
/// vendor attempt, and names the job.
#[test]
fn a_refusal_after_the_vendor_took_the_job_still_names_it() {
    let e = failure("m", "p", Some(ProviderError::InvalidRequest("x".into())), Some("job-1".into()));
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
    let e = failure("m", "kling", Some(ProviderError::NotConfigured(advice.into())), None);
    assert!(!e.reached_vendor(), "{e}");
    match e {
        ProxyError::ProviderNotConfigured { provider, detail } => assert_eq!((provider.as_str(), detail.as_deref()), ("kling", Some(advice))),
        other => panic!("not provider_not_configured: {other:?}"),
    }
}
