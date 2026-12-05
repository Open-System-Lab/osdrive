//! Retry policy (plan §6.2): exponential backoff with full jitter, `Retry-After` honored.
//!
//! Retry only what `ProviderError::is_retryable()` admits; the attempt counter resets as soon as
//! a chunk makes forward progress.

use crate::provider::ProviderError;
use std::time::Duration;

pub const MAX_ATTEMPTS: u32 = 6;
const BASE_MS: u64 = 500;
const CAP_MS: u64 = 60_000;

/// `rng` returns a uniform sample in `[0, 1)`; injected so tests are deterministic.
pub fn backoff_delay(attempt: u32, rng: impl Fn() -> f64) -> Duration {
    let ceiling = BASE_MS.saturating_mul(1u64 << attempt.min(20)).min(CAP_MS);
    let jittered = (rng().clamp(0.0, 1.0) * ceiling as f64) as u64;
    Duration::from_millis(jittered.min(CAP_MS))
}

/// `Retry-After` is either delta-seconds or an HTTP-date. `now_unix` disambiguates the two.
pub fn parse_retry_after(value: Option<&str>, now_unix: i64) -> Option<Duration> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(secs) = raw.parse::<u64>() {
        return Some(Duration::from_secs(secs.min(86_400)));
    }
    let target = chrono::DateTime::parse_from_rfc2822(raw)
        .or_else(|_| chrono::DateTime::parse_from_rfc3339(raw))
        .ok()?
        .timestamp();
    Some(Duration::from_secs((target - now_unix).max(0) as u64))
}

/// Wait before attempt `attempt` (0-based). `Retry-After` wins when it is longer.
pub fn wait_for(attempt: u32, retry_after: Option<Duration>, rng: impl Fn() -> f64) -> Duration {
    let backoff = backoff_delay(attempt, rng);
    match retry_after {
        Some(ra) if ra > backoff => ra.min(Duration::from_secs(86_400)),
        _ => backoff,
    }
}

pub fn should_retry(err: &ProviderError, attempt: u32) -> bool {
    err.is_retryable() && attempt + 1 < MAX_ATTEMPTS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_jitter_stays_within_exponential_ceiling() {
        for attempt in 0..12u32 {
            let ceiling = (BASE_MS * (1u64 << attempt.min(20))).min(CAP_MS);
            let low = backoff_delay(attempt, || 0.0);
            let high = backoff_delay(attempt, || 0.999_999);
            assert_eq!(low, Duration::ZERO, "jitter lower bound is zero");
            assert!(high.as_millis() as u64 <= ceiling, "attempt {attempt}: {high:?} > {ceiling}ms");
            // attempt 0 is the only one whose ceiling is below the cap
            if attempt >= 7 {
                assert!(low <= Duration::from_millis(CAP_MS));
            }
        }
        // Cap holds even when the exponent runs away.
        assert_eq!(backoff_delay(40, || 1.0), Duration::from_millis(CAP_MS));
    }

    #[test]
    fn backoff_grows_with_attempt_and_is_monotonic_at_fixed_jitter() {
        let mid = |a| backoff_delay(a, || 0.5);
        assert!(mid(1) >= mid(0));
        assert!(mid(2) > mid(1));
        assert!(mid(3) > mid(2));
    }

    #[test]
    fn retry_after_parses_seconds_and_http_dates() {
        let now = 1_700_000_000;
        assert_eq!(parse_retry_after(Some("7"), now), Some(Duration::from_secs(7)));
        assert_eq!(parse_retry_after(Some("  30 "), now), Some(Duration::from_secs(30)));
        // Absurd values clamp instead of stalling for days.
        assert_eq!(parse_retry_after(Some("999999999"), now), Some(Duration::from_secs(86_400)));
        let date = chrono::DateTime::from_timestamp(now + 42, 0).expect("ts").to_rfc2822();
        assert_eq!(parse_retry_after(Some(&date), now), Some(Duration::from_secs(42)));
        // A date in the past means "now", never a negative sleep.
        let past = chrono::DateTime::from_timestamp(now - 500, 0).expect("ts").to_rfc2822();
        assert_eq!(parse_retry_after(Some(&past), now), Some(Duration::ZERO));
        assert_eq!(parse_retry_after(Some("not-a-date"), now), None);
        assert_eq!(parse_retry_after(None, now), None);
        assert_eq!(parse_retry_after(Some(""), now), None);
    }

    #[test]
    fn retry_after_overrides_shorter_backoff() {
        let ra = Some(Duration::from_secs(5));
        assert_eq!(wait_for(0, ra, || 0.0), Duration::from_secs(5));
        // A huge backoff wins when it is longer than Retry-After.
        assert_eq!(wait_for(9, Some(Duration::from_millis(10)), || 1.0), Duration::from_millis(CAP_MS));
    }

    #[test]
    fn only_retryable_errors_and_only_under_the_attempt_cap_retry() {
        assert!(should_retry(&ProviderError::Backend { status: Some(503), message: "x".into() }, 0));
        assert!(!should_retry(&ProviderError::NotFound("gone".into()), 0));
        assert!(!should_retry(&ProviderError::Unauthorized, 0));
        assert!(!should_retry(
            &ProviderError::Backend { status: Some(503), message: "x".into() },
            MAX_ATTEMPTS - 1
        ));
    }
}
