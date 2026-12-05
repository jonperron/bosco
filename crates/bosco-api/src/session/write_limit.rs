//! Per-account write limit: a port of `apps/api/src/auth/write-limit.ts`. The same window, keyed
//! by client IP, limits the public module routes.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use uuid::Uuid;

/// Fixed on purpose (no knob): writes one account may send per window. Far above what a manager
/// types, low enough that one account cannot keep the database pool busy.
pub const WRITE_LIMIT: u32 = 60;
pub const WRITE_WINDOW: Duration = Duration::from_secs(60);

struct Window {
    start: Instant,
    count: u32,
    logged: bool,
}

/// What a limiter counts writes by.
pub trait LimitKey: Copy + Eq + Hash {
    /// Who reached the limit, for the warning: never personal data (an IP is).
    fn describe(&self) -> String;
}

impl LimitKey for Uuid {
    fn describe(&self) -> String {
        format!("account {self}")
    }
}

struct Windows<K> {
    by_account: HashMap<K, Window>,
    last_sweep: Option<Instant>,
}

/// Fixed window on write requests, keyed by account id (not IP: local mode and proxies share
/// one). The clock is monotonic: a wall-clock step back must not stretch a window.
/// shortcut: in memory, one API instance per install; a multi-instance deploy needs a shared
/// store (Postgres) so the limit holds across instances.
pub struct WriteLimiter<K = Uuid> {
    windows: Mutex<Windows<K>>,
}

impl<K> Default for WriteLimiter<K> {
    fn default() -> Self {
        Self {
            windows: Mutex::new(Windows {
                by_account: HashMap::new(),
                last_sweep: None,
            }),
        }
    }
}

impl<K: LimitKey> WriteLimiter<K> {
    /// Counts one write: `None` if allowed, else the whole seconds until the account may write
    /// again.
    pub fn hit(&self, account: K, now: Instant) -> Option<u64> {
        // A panic elsewhere while holding the lock leaves counters that are still valid.
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        windows.evict_idle(now);
        let window = match windows.by_account.get_mut(&account) {
            Some(window) if now.duration_since(window.start) < WRITE_WINDOW => window,
            _ => {
                let fresh = Window {
                    start: now,
                    count: 1,
                    logged: false,
                };
                windows.by_account.insert(account, fresh);
                return None;
            }
        };
        if window.count < WRITE_LIMIT {
            window.count += 1;
            return None;
        }
        // Once per window, so an operator sees a flood without one line per refused request.
        if !window.logged {
            tracing::warn!("Write limit reached by {}", account.describe());
            window.logged = true;
        }
        let remaining = (window.start + WRITE_WINDOW).saturating_duration_since(now);
        Some(remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0))
    }

    /// Accounts tracked; for tests.
    pub fn len(&self) -> usize {
        self.windows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .by_account
            .len()
    }

    /// No account tracked; for tests.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<K> Windows<K> {
    /// At most once per window: drops every account whose window has passed.
    fn evict_idle(&mut self, now: Instant) {
        if self
            .last_sweep
            .is_some_and(|last| now.duration_since(last) < WRITE_WINDOW)
        {
            return;
        }
        self.last_sweep = Some(now);
        self.by_account
            .retain(|_, window| now.duration_since(window.start) < WRITE_WINDOW);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALICE: Uuid = Uuid::from_u128(1);
    const BOB: Uuid = Uuid::from_u128(2);

    #[test]
    fn allows_the_limit_then_refuses_with_the_seconds_left() {
        let limiter = WriteLimiter::default();
        let start = Instant::now();
        for write in 0..WRITE_LIMIT {
            assert_eq!(limiter.hit(ALICE, start), None, "write {write}");
        }
        assert_eq!(limiter.hit(ALICE, start), Some(60));
        assert_eq!(
            limiter.hit(ALICE, start + Duration::from_millis(59_001)),
            Some(1),
            "a partial second rounds up"
        );
        assert_eq!(
            limiter.hit(ALICE, start + Duration::from_millis(30_000)),
            Some(30)
        );
    }

    #[test]
    fn counts_each_account_apart() {
        let limiter = WriteLimiter::default();
        let now = Instant::now();
        for _ in 0..WRITE_LIMIT {
            limiter.hit(ALICE, now);
        }
        assert_eq!(limiter.hit(BOB, now), None);
        assert!(limiter.hit(ALICE, now).is_some());
    }

    #[test]
    fn opens_a_new_window_once_the_old_one_passed() {
        let limiter = WriteLimiter::default();
        let start = Instant::now();
        for _ in 0..=WRITE_LIMIT {
            limiter.hit(ALICE, start);
        }
        assert_eq!(limiter.hit(ALICE, start + WRITE_WINDOW), None);
    }

    #[test]
    fn evicts_idle_accounts_at_most_once_per_window() {
        let limiter = WriteLimiter::default();
        let start = Instant::now();
        limiter.hit(ALICE, start);
        limiter.hit(BOB, start + Duration::from_secs(30));
        assert_eq!(limiter.len(), 2);
        // Alice's window passed, but the last sweep (at the first hit) is under a window old.
        limiter.hit(BOB, start + Duration::from_secs(59));
        assert_eq!(limiter.len(), 2);
        limiter.hit(BOB, start + Duration::from_secs(61));
        assert_eq!(limiter.len(), 1, "Alice dropped, Bob kept");
        assert!(!limiter.is_empty());
    }
}
