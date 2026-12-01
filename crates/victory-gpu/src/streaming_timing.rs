//! Opt-in wall-clock samples for correlating streaming with slow presents.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

const SLOW: Duration = Duration::from_millis(20);
static CLOCK: OnceLock<Option<Instant>> = OnceLock::new();

fn origin() -> Option<Instant> {
    *CLOCK.get_or_init(|| {
        (std::env::var_os("FOXHOUND_STREAMING_TIMING").is_some_and(|value| value == "1"))
            .then(Instant::now)
    })
}

pub fn enabled() -> bool {
    origin().is_some()
}

pub fn start() -> Option<Instant> {
    enabled().then(Instant::now)
}

pub(crate) fn since_origin(at: Instant) -> u64 {
    origin().map_or(0, |origin| {
        at.saturating_duration_since(origin).as_micros() as u64
    })
}

pub struct Slow {
    pub start_us: u64,
    pub elapsed_us: u64,
}

pub fn slow(started: Option<Instant>) -> Option<Slow> {
    let started = started?;
    interval(started, Instant::now())
}

pub fn interval(started: Instant, ended: Instant) -> Option<Slow> {
    let elapsed = ended.saturating_duration_since(started);
    (elapsed >= SLOW && enabled()).then(|| Slow {
        start_us: since_origin(started),
        elapsed_us: elapsed.as_micros() as u64,
    })
}

/// Allow at most one sample per stage per 100 ms end-time bucket.
pub struct Limiter(AtomicU64);

impl Limiter {
    pub const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    pub fn allow(&self, sample: &Slow) -> bool {
        let bucket = (sample.start_us + sample.elapsed_us) / 100_000 + 1;
        self.0.fetch_max(bucket, Relaxed) < bucket
    }
}

impl Default for Limiter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
pub fn thread_id() -> u32 {
    crate::host::thread_id()
}

#[cfg(windows)]
pub(crate) fn record(stage: &'static str, started: Instant, ended: Instant) {
    if let Some(sample) = interval(started, ended) {
        tracing::info!(
            target: "victory_gpu::streaming_timing",
            stage,
            start_us = sample.start_us,
            elapsed_us = sample.elapsed_us,
            tid = thread_id(),
            "streaming timing"
        );
    }
}
