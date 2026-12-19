pub mod arbiter;
pub mod az_enith;
pub mod config;
pub mod controller;
pub mod cpu;
pub mod diagnostics;
pub mod game_detection;
pub mod gpu;
pub mod ipc;
pub mod journal;
pub mod macro_orch;
pub mod observer;
pub mod thermal;
pub mod types;

use std::sync::OnceLock;
use std::time::Instant;

/// Returns a strictly monotonic millisecond counter anchored to process startup (`>= 1`).
/// Immune to wall-clock / NTP jumps.
pub fn monotonic_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let start = START.get_or_init(Instant::now);
    (start.elapsed().as_millis() as u64).saturating_add(1)
}
