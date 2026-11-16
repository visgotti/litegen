use super::*;
use crate::management::settings::RetrySettings;
use std::time::Duration;

fn settings() -> RetrySettings {
    RetrySettings { max_retries: 5, backoff: Duration::from_millis(500), max_backoff: Duration::from_secs(3) }
}

fn refused() -> ProviderError {
    ProviderError::RequestFailed { message: "busy".into(), status_code: Some(503), provider_error: None, retryable: true }
}

fn limited(ms: u64) -> ProviderError {
    ProviderError::RateLimited { provider: "acme".into(), retry_after_ms: ms, message: "slow down".into(), provider_error: None }
}

#[test]
fn the_backoff_grows_with_full_jitter_up_to_the_ceiling() {
    let s = settings();
    // At full jitter the wait is the cap itself: the first backoff, doubled each retry, capped.
    let caps: Vec<_> = (1..=5).map(|n| retry_delay(n, &refused(), &s, 1.0)).collect();
    let ms = |v: u64| Some(Duration::from_millis(v));
    assert_eq!(caps, vec![ms(500), ms(1000), ms(2000), ms(3000), ms(3000)]);
    // Jitter spreads each wait over 0 to its cap.
    assert_eq!(retry_delay(2, &refused(), &s, 0.0), ms(0));
    assert_eq!(retry_delay(2, &refused(), &s, 0.5), ms(500));
    assert_eq!(retry_delay(40, &refused(), &s, 1.0), ms(3000), "no overflow far out");
}

#[test]
fn retry_after_is_a_floor_and_past_the_ceiling_ends_the_retries() {
    let s = settings();
    let ms = |v: u64| Some(Duration::from_millis(v));
    assert_eq!(retry_delay(1, &limited(1200), &s, 0.0), ms(1200), "the vendor's wait beats a short jitter");
    assert_eq!(retry_delay(3, &limited(100), &s, 1.0), ms(2000), "the backoff beats a short Retry-After");
    assert_eq!(retry_delay(1, &limited(3000), &s, 0.0), ms(3000), "exactly the ceiling is waited for");
    assert_eq!(retry_delay(1, &limited(3001), &s, 0.0), None, "longer than the ceiling: not retried");
}
