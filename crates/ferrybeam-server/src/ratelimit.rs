//! In-memory token-bucket rate limiter keyed by an arbitrary key.
//!
//! State is per process and is lost on restart, which is fine for abuse
//! damping. Time comes from the caller so that tests can control it.

use std::{collections::HashMap, hash::Hash, net::IpAddr, sync::Mutex};

/// Hard cap on tracked keys; when reached, idle keys are pruned and, if that
/// is not enough, the whole table is reset (failing open rather than growing
/// without bound).
const MAX_KEYS: usize = 200_000;

/// Token amounts are stored in units of 1/60000 token so that a rate given
/// per minute refills an exact integer amount per millisecond.
const TOKEN: u64 = 60_000;

#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: u64,
    updated_ms: u64,
}

/// A token bucket per key: `burst` tokens capacity, refilled at
/// `per_minute` tokens per minute. Each request costs one token.
#[derive(Debug)]
pub struct RateLimiter<K> {
    /// Refill per millisecond, in 1/60000 tokens (numerically = per minute).
    refill_per_ms: u64,
    capacity: u64,
    buckets: Mutex<HashMap<K, Bucket>>,
}

impl<K: Hash + Eq> RateLimiter<K> {
    /// Creates a limiter. `per_minute == 0` disables it (everything passes).
    pub fn new(per_minute: u32, burst: u32) -> Self {
        RateLimiter {
            refill_per_ms: u64::from(per_minute),
            capacity: u64::from(burst.max(1)) * TOKEN,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Whether the limiter is switched off.
    pub fn is_disabled(&self) -> bool {
        self.refill_per_ms == 0
    }

    fn refilled(&self, bucket: &Bucket, now_ms: u64) -> u64 {
        let elapsed = now_ms.saturating_sub(bucket.updated_ms);
        bucket
            .tokens
            .saturating_add(elapsed.saturating_mul(self.refill_per_ms))
            .min(self.capacity)
    }

    /// Takes one token for `key`.
    ///
    /// `Err(seconds)` means the request must be rejected; the value is how
    /// long until a token is available (at least 1).
    pub fn check(&self, key: K, now_ms: u64) -> Result<(), u64> {
        if self.is_disabled() {
            return Ok(());
        }
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if buckets.len() >= MAX_KEYS && !buckets.contains_key(&key) {
            buckets.retain(|_, b| self.refilled(b, now_ms) < self.capacity);
            if buckets.len() >= MAX_KEYS {
                buckets.clear();
            }
        }
        let bucket = buckets.entry(key).or_insert(Bucket {
            tokens: self.capacity,
            updated_ms: now_ms,
        });
        bucket.tokens = self.refilled(bucket, now_ms);
        // Never move backwards, so a clock step back cannot mint tokens.
        bucket.updated_ms = bucket.updated_ms.max(now_ms);
        if bucket.tokens >= TOKEN {
            bucket.tokens -= TOKEN;
            Ok(())
        } else {
            let wait_ms = (TOKEN - bucket.tokens).div_ceil(self.refill_per_ms);
            Err(wait_ms.div_ceil(1000).max(1))
        }
    }

    /// Drops buckets that have refilled completely (idle keys).
    pub fn prune(&self, now_ms: u64) {
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        buckets.retain(|_, b| self.refilled(b, now_ms) < self.capacity);
    }

    /// Number of tracked keys.
    pub fn len(&self) -> usize {
        self.buckets.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Whether no key is tracked.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The key used for per-IP limiting: the address itself for IPv4, the /64
/// prefix for IPv6 (one subscriber typically controls a whole /64).
pub fn ip_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let mut segments = v6.segments();
                segments[4..].fill(0);
                IpAddr::V6(segments.into())
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_then_steady_refill() {
        // 60 per minute = one token per second, burst of 3.
        let rl = RateLimiter::new(60, 3);
        for _ in 0..3 {
            assert!(rl.check("a", 0).is_ok());
        }
        assert_eq!(rl.check("a", 0), Err(1));
        assert_eq!(rl.check("a", 500), Err(1));
        assert!(rl.check("a", 1000).is_ok());
        assert!(rl.check("a", 1000).is_err());
        // Other keys are unaffected.
        assert!(rl.check("b", 1000).is_ok());
        // A long pause refills only up to the burst.
        for _ in 0..3 {
            assert!(rl.check("a", 1_000_000).is_ok());
        }
        assert!(rl.check("a", 1_000_000).is_err());
    }

    #[test]
    fn retry_after_reflects_the_refill_rate() {
        // 6 per minute = one token every 10 seconds.
        let rl = RateLimiter::new(6, 1);
        assert!(rl.check(1u8, 0).is_ok());
        assert_eq!(rl.check(1u8, 0), Err(10));
        assert_eq!(rl.check(1u8, 4_000), Err(6));
        assert!(rl.check(1u8, 10_000).is_ok());
    }

    #[test]
    fn disabled_limiter_passes_everything() {
        let rl = RateLimiter::new(0, 0);
        assert!(rl.is_disabled());
        for _ in 0..10_000 {
            assert!(rl.check((), 0).is_ok());
        }
        assert!(rl.is_empty());
    }

    #[test]
    fn prune_drops_idle_keys() {
        let rl = RateLimiter::new(60, 2);
        rl.check("a", 0).unwrap();
        rl.check("b", 0).unwrap();
        rl.check("b", 0).unwrap();
        assert_eq!(rl.len(), 2);
        rl.prune(1_000); // "a" is full again, "b" still one short
        assert_eq!(rl.len(), 1);
        rl.prune(2_000);
        assert!(rl.is_empty());
    }

    #[test]
    fn clock_going_backwards_does_not_mint_tokens() {
        let rl = RateLimiter::new(60, 1);
        assert!(rl.check("a", 10_000).is_ok());
        assert!(rl.check("a", 5_000).is_err());
        assert!(rl.check("a", 10_500).is_err());
        assert!(rl.check("a", 11_000).is_ok());
    }

    #[test]
    fn ipv6_is_keyed_by_slash_64() {
        let a: IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2:bbbb::2".parse().unwrap();
        let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert_eq!(ip_key(a), ip_key(b));
        assert_ne!(ip_key(a), ip_key(c));
        assert_eq!(ip_key(a), "2001:db8:1:2::".parse::<IpAddr>().unwrap());

        let v4: IpAddr = "203.0.113.7".parse().unwrap();
        assert_eq!(ip_key(v4), v4);
        let mapped: IpAddr = "::ffff:203.0.113.7".parse().unwrap();
        assert_eq!(ip_key(mapped), v4);
    }
}
