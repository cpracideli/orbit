//! Per-connection token bucket rate limiter.

use tokio::time::Instant;

/// Simple token bucket rate limiter enforcing a sustained `rate_per_sec` with
/// bounded burst capacity.
#[derive(Debug, Clone)]
pub struct TokenBucket {
    capacity: f64,
    tokens: f64,
    refill_per_sec: f64,
    last_refill: Instant,
}

impl TokenBucket {
    /// Creates a token bucket refilling at `rate_per_sec` with a burst capacity
    /// of `max(rate_per_sec * 2, 20)`.
    pub fn new(rate_per_sec: u32) -> Self {
        let rate = rate_per_sec.max(1);
        let burst = rate.saturating_mul(2).max(20);
        Self::with_capacity(rate, burst, Instant::now())
    }

    /// Creates a token bucket with explicit capacity and initial timestamp.
    pub fn with_capacity(rate_per_sec: u32, capacity: u32, now: Instant) -> Self {
        let cap = f64::from(capacity.max(1));
        Self {
            capacity: cap,
            tokens: cap,
            refill_per_sec: f64::from(rate_per_sec.max(1)),
            last_refill: now,
        }
    }

    /// Attempts to consume one token at the current instant.
    pub fn try_consume(&mut self) -> bool {
        self.try_consume_at(Instant::now())
    }

    /// Attempts to consume one token at an explicit timestamp (for testing).
    pub fn try_consume_at(&mut self, now: Instant) -> bool {
        if now > self.last_refill {
            let elapsed = now.duration_since(self.last_refill).as_secs_f64();
            self.tokens = (self.tokens + elapsed * self.refill_per_sec).min(self.capacity);
            self.last_refill = now;
        }
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn token_bucket_limits_burst_and_refills_over_time() {
        let t0 = Instant::now();
        let mut bucket = TokenBucket::with_capacity(10, 3, t0);

        assert!(bucket.try_consume_at(t0));
        assert!(bucket.try_consume_at(t0));
        assert!(bucket.try_consume_at(t0));
        assert!(!bucket.try_consume_at(t0));

        // After 100ms at 10/s, exactly 1 token is refilled.
        let t1 = t0 + Duration::from_millis(100);
        assert!(bucket.try_consume_at(t1));
        assert!(!bucket.try_consume_at(t1));

        // After 1s, capped at capacity 3.
        let t2 = t1 + Duration::from_secs(1);
        assert!(bucket.try_consume_at(t2));
        assert!(bucket.try_consume_at(t2));
        assert!(bucket.try_consume_at(t2));
        assert!(!bucket.try_consume_at(t2));
    }
}
