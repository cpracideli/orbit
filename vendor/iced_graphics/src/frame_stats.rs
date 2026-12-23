//! Where the time of a frame goes, for Orbit's `ORBIT_PERF` report.
//!
//! Orbit patch: the renderer waits for the screen and shapes text while it
//! presents, after the application has already handed the frame over, so the
//! application cannot time those steps by itself.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::Instant;

/// A step of presenting a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Waiting for the previous frame to leave the screen queue.
    Wait,
    /// Shaping text that was not in the cache, font fallback included.
    Shape,
}

static LONGEST: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static TOTAL: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static ADAPTER: OnceLock<String> = OnceLock::new();

/// Adds the time since `started` to the given [`Step`].
pub fn record(step: Step, started: Instant) {
    let micros = started.elapsed().as_micros() as u64;
    let _ = TOTAL[step as usize].fetch_add(micros, Relaxed);
    let _ = LONGEST[step as usize].fetch_max(micros, Relaxed);
}

/// Returns the total and the longest time of a [`Step`], in microseconds,
/// since the last call.
pub fn take(step: Step) -> (u64, u64) {
    (
        TOTAL[step as usize].swap(0, Relaxed),
        LONGEST[step as usize].swap(0, Relaxed),
    )
}

/// Remembers the graphics adapter that draws the windows.
pub fn set_adapter(name: String) {
    let _ = ADAPTER.set(name);
}

/// The graphics adapter that draws the windows; `None` with the software
/// renderer.
pub fn adapter() -> Option<&'static str> {
    ADAPTER.get().map(String::as_str)
}
