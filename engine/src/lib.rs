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

/// Returns milliseconds since boot using `CLOCK_BOOTTIME` on Linux/Android so suspend time
/// is accounted for consistently across telemetry sample boundaries.
/// Falls back to `monotonic_ms()` on non-Linux development hosts.
pub fn boottime_ms() -> u64 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        #[repr(C)]
        struct Timespec {
            tv_sec: i64,
            tv_nsec: i64,
        }
        const CLOCK_BOOTTIME: i32 = 7;
        extern "C" {
            fn clock_gettime(clk_id: i32, tp: *mut Timespec) -> i32;
        }
        let mut ts = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let rc = unsafe { clock_gettime(CLOCK_BOOTTIME, &mut ts) };
        if rc == 0 && ts.tv_sec >= 0 && ts.tv_nsec >= 0 {
            return (ts.tv_sec as u64)
                .saturating_mul(1000)
                .saturating_add((ts.tv_nsec as u64) / 1_000_000);
        }
    }
    monotonic_ms()
}
