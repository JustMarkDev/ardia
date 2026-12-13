use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::{Duration, Instant};

struct Bucket {
    tokens: f64,
    last: Instant,
}

pub struct RateLimiter {
    capacity: f64,
    refill_per_sec: f64,
    buckets: Mutex<HashMap<String, Bucket>>,
}

impl RateLimiter {
    pub fn per_minute(limit: u32) -> Self {
        let cap = f64::from(limit.max(1));
        RateLimiter {
            capacity: cap,
            refill_per_sec: cap / 60.0,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn allow(&self, key: &str) -> Result<(), Duration> {
        let now = Instant::now();
        let mut guard = self.buckets.lock();
        if guard.len() > 20_000 {
            guard.retain(|_, b| now.duration_since(b.last) < Duration::from_secs(300));
        }
        let bucket = guard.entry(key.to_owned()).or_insert(Bucket {
            tokens: self.capacity,
            last: now,
        });
        let elapsed = now.duration_since(bucket.last).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * self.refill_per_sec).min(self.capacity);
        bucket.last = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            Ok(())
        } else {
            let needed = (1.0 - bucket.tokens) / self.refill_per_sec;
            Err(Duration::from_secs_f64(needed.max(1.0)))
        }
    }
}
