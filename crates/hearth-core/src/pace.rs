//! How fast and how hard game downloads go: pieces at once, one speed limit
//! shared by every download, and how often written data is pushed to disk
//! (`[downloads]` in the config). The downloaders (Steam, Epic) ask
//! [`RateLimit::delay`] how long to wait after each piece of data they
//! receive; nothing here sleeps or does I/O itself.

use crate::config::DownloadsConfig;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Bytes after which a file's written data is pushed to disk ("gentle on
/// slow disks").
pub const SYNC_EVERY: u64 = 64 << 20;

/// What may burst through at once after an idle moment (keeps short
/// pauses from costing speed without letting the limit be exceeded for long).
const BURST: Duration = Duration::from_millis(250);

/// A speed limit shared by every download (a token bucket kept as "the
/// time the next byte may pass"). The rate can change while downloads run.
#[derive(Debug)]
pub struct RateLimit {
    /// Bytes per second; 0 = no limit.
    rate: AtomicU64,
    next: Mutex<Instant>,
}

impl Default for RateLimit {
    fn default() -> Self {
        Self::new(0)
    }
}

impl RateLimit {
    pub fn new(bytes_per_sec: u64) -> Self {
        Self { rate: AtomicU64::new(bytes_per_sec), next: Mutex::new(Instant::now()) }
    }

    /// From a limit in MB/s (0 = none).
    pub fn from_mb(mb: u32) -> Self {
        Self::new(mb as u64 * 1_000_000)
    }

    pub fn set_mb(&self, mb: u32) {
        self.rate.store(mb as u64 * 1_000_000, Ordering::Relaxed);
    }

    pub fn bytes_per_sec(&self) -> u64 {
        self.rate.load(Ordering::Relaxed)
    }

    /// `n` bytes just arrived: how long to wait before taking more.
    pub fn delay(&self, n: usize) -> Duration {
        self.delay_at(n, Instant::now())
    }

    fn delay_at(&self, n: usize, now: Instant) -> Duration {
        let rate = self.bytes_per_sec();
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        if rate == 0 {
            // No debt carried over to a limit set later.
            *next = (*next).min(now);
            return Duration::ZERO;
        }
        // Idle time builds up credit, but at most BURST of it.
        let start = (*next).max(now.checked_sub(BURST).unwrap_or(now));
        *next = start + Duration::from_secs_f64(n as f64 / rate as f64);
        next.saturating_duration_since(now)
    }
}

/// The settings one download runs with.
#[derive(Debug, Clone)]
pub struct Pace {
    /// Pieces fetched at the same time (at least 1).
    pub parallel: usize,
    /// Shared with every other download (and with the settings screen, so
    /// a new limit applies at once).
    pub limit: Arc<RateLimit>,
    /// Push written data to disk every this many bytes per file.
    pub sync_every: Option<u64>,
}

impl Pace {
    /// From the config, sharing `limit` (whose rate is set from it too).
    pub fn new(cfg: &DownloadsConfig, limit: Arc<RateLimit>) -> Self {
        limit.set_mb(cfg.limit_mb);
        Self { parallel: cfg.parallel(), limit, sync_every: cfg.gentle_disk.then_some(SYNC_EVERY) }
    }

    /// From the config with a limiter of its own (command line installs).
    pub fn from_config(cfg: &DownloadsConfig) -> Self {
        Self::new(cfg, Arc::new(RateLimit::default()))
    }

    /// No limit, no syncing (tests, tools).
    pub fn unlimited(parallel: usize) -> Self {
        Self { parallel: parallel.max(1), limit: Arc::new(RateLimit::default()), sync_every: None }
    }

    /// After writing `len` bytes that bring a file's total to `total`: is a
    /// push to disk due now?
    pub fn sync_due(&self, total: u64, len: u64) -> bool {
        self.sync_every.is_some_and(|every| every > 0 && total / every != total.saturating_sub(len) / every)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_limit_never_waits() {
        let l = RateLimit::new(0);
        assert_eq!(l.delay(100 << 20), Duration::ZERO);
    }

    #[test]
    fn limit_spreads_bytes_over_time() {
        let l = RateLimit::new(1_000_000);
        let t = Instant::now() + Duration::from_secs(10);
        // The first second's worth fits in the burst credit plus its own time.
        let mut waited = Duration::ZERO;
        for _ in 0..10 {
            waited = l.delay_at(100_000, t);
        }
        // 1 MB at 1 MB/s with 250 ms of credit: about 750 ms left to wait.
        assert!((700..=800).contains(&waited.as_millis()), "{waited:?}");
        // 10 more MB: about 10.75 s from t.
        for _ in 0..100 {
            waited = l.delay_at(100_000, t);
        }
        assert!((10_700..=10_800).contains(&waited.as_millis()), "{waited:?}");
    }

    #[test]
    fn idle_credit_is_capped() {
        let l = RateLimit::new(1_000_000);
        let later = Instant::now() + Duration::from_secs(60);
        // A minute idle gives only BURST of credit: 2 MB still waits ~1.75 s.
        let w = l.delay_at(2_000_000, later);
        assert!((1_700..=1_800).contains(&w.as_millis()), "{w:?}");
    }

    #[test]
    fn rate_changes_apply_to_the_next_piece() {
        let l = RateLimit::new(1_000_000);
        let t = Instant::now() + Duration::from_secs(10);
        l.set_mb(0);
        assert_eq!(l.delay_at(50_000_000, t), Duration::ZERO);
        l.set_mb(10);
        let w = l.delay_at(10_000_000, t);
        assert!((700..=800).contains(&w.as_millis()), "{w:?}");
    }

    #[test]
    fn pace_from_config() {
        let cfg = DownloadsConfig { parallel: 0, limit_mb: 5, gentle_disk: true };
        let shared = Arc::new(RateLimit::default());
        let p = Pace::new(&cfg, shared.clone());
        assert_eq!(p.parallel, 1, "0 is clamped");
        assert_eq!(shared.bytes_per_sec(), 5_000_000, "the shared limiter takes the config's rate");
        assert_eq!(p.sync_every, Some(SYNC_EVERY));
        let p = Pace::new(&DownloadsConfig { parallel: 200, limit_mb: 0, gentle_disk: false }, shared);
        assert_eq!(p.parallel, 32);
        assert_eq!(p.sync_every, None);
    }

    #[test]
    fn sync_due_when_crossing_a_boundary() {
        let p = Pace { sync_every: Some(100), ..Pace::unlimited(1) };
        assert!(!p.sync_due(50, 50));
        assert!(!p.sync_due(99, 49));
        assert!(p.sync_due(100, 1));
        assert!(p.sync_due(130, 40));
        assert!(!p.sync_due(150, 20));
        assert!(p.sync_due(1000, 1000));
        assert!(!Pace::unlimited(1).sync_due(1 << 40, 1 << 40));
    }
}
