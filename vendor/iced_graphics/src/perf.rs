//! tmp
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
pub static SLOTS: [(AtomicU64, AtomicU64); 6] = [const { (AtomicU64::new(0), AtomicU64::new(0)) }; 6];
pub const NAMES: [&str; 6] = ["espera_vsync", "texto", "preparar", "desenhar", "enviar", "apresentar"];
/// tmp
pub fn add(i: usize, t: std::time::Instant) {
    let us = t.elapsed().as_micros() as u64;
    let _ = SLOTS[i].0.fetch_add(us, Relaxed);
    let _ = SLOTS[i].1.fetch_max(us, Relaxed);
}
/// tmp
pub fn take(frames: u32) -> String {
    let mut o = String::new();
    for (i, n) in NAMES.iter().enumerate() {
        let (a, b) = (SLOTS[i].0.swap(0, Relaxed), SLOTS[i].1.swap(0, Relaxed));
        o += &format!(" {n}={:.1}/{:.1}", a as f64 / 1000.0 / frames.max(1) as f64, b as f64 / 1000.0);
    }
    o
}
