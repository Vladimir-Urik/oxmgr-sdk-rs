//! Retry policy with capped exponential backoff and full jitter.

use std::time::Duration;

/// How the client retries a request that failed **before it reached the daemon**.
///
/// The IPC protocol sends a request only after the daemon has authenticated
/// itself, so a failure while connecting or during the handshake proves the
/// daemon never saw the request. Retrying those failures is safe for every
/// command, including non-idempotent ones like `start` or `delete`. Failures
/// after the request was sent are never retried automatically, because the
/// daemon may already have acted on it.
///
/// Delays follow the "full jitter" strategy: a random duration between zero
/// and `min(max_backoff, initial_backoff * 2^attempt)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RetryPolicy {
    /// Retries after the first attempt (`0` disables retries).
    pub max_retries: u32,
    /// Upper bound of the first delay.
    pub initial_backoff: Duration,
    /// Upper bound of any delay.
    pub max_backoff: Duration,
}

impl Default for RetryPolicy {
    /// Two retries, 100 ms initial backoff, 2 s cap.
    fn default() -> Self {
        Self {
            max_retries: 2,
            initial_backoff: Duration::from_millis(100),
            max_backoff: Duration::from_secs(2),
        }
    }
}

impl RetryPolicy {
    /// Never retry.
    pub const fn none() -> Self {
        Self {
            max_retries: 0,
            initial_backoff: Duration::ZERO,
            max_backoff: Duration::ZERO,
        }
    }

    /// Custom policy.
    pub const fn new(max_retries: u32, initial_backoff: Duration, max_backoff: Duration) -> Self {
        Self {
            max_retries,
            initial_backoff,
            max_backoff,
        }
    }

    /// Upper bound of the delay before retry number `attempt` (0-based).
    pub fn ceiling(&self, attempt: u32) -> Duration {
        let factor = 1_u32.checked_shl(attempt.min(31)).unwrap_or(u32::MAX);
        self.initial_backoff
            .saturating_mul(factor)
            .min(self.max_backoff)
    }

    /// Jittered delay before retry number `attempt` (0-based).
    pub fn delay(&self, attempt: u32) -> Duration {
        let ceiling = self.ceiling(attempt);
        let nanos = u64::try_from(ceiling.as_nanos()).unwrap_or(u64::MAX);
        if nanos == 0 {
            return Duration::ZERO;
        }
        Duration::from_nanos(random_u64() % (nanos + 1))
    }
}

fn random_u64() -> u64 {
    let mut bytes = [0_u8; 8];
    // Jitter does not need cryptographic quality; fall back to the clock.
    if getrandom::fill(&mut bytes).is_err() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        return u64::from(now.subsec_nanos());
    }
    u64::from_le_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ceiling_grows_exponentially_and_caps() {
        let policy = RetryPolicy::new(5, Duration::from_millis(100), Duration::from_millis(500));
        assert_eq!(policy.ceiling(0), Duration::from_millis(100));
        assert_eq!(policy.ceiling(1), Duration::from_millis(200));
        assert_eq!(policy.ceiling(2), Duration::from_millis(400));
        assert_eq!(policy.ceiling(3), Duration::from_millis(500));
        assert_eq!(policy.ceiling(60), Duration::from_millis(500));
    }

    #[test]
    fn delay_stays_within_ceiling() {
        let policy = RetryPolicy::default();
        for attempt in 0..10 {
            assert!(policy.delay(attempt) <= policy.ceiling(attempt));
        }
        assert_eq!(RetryPolicy::none().delay(3), Duration::ZERO);
    }
}
