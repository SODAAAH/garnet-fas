use crate::types::CpuTelemetry;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// Minimum consecutive verified field-39 LITTLE-core (CPU 0..=3) slow-poll observations
/// required for Tier B evidence.
pub const LITTLE_CORE_STREAK_REQUIRED: u32 = 3;
/// Default slow-poll cadence for CPU-pressure collection (750 ms; never runs every 250 ms).
pub const DEFAULT_PRESSURE_POLL_INTERVAL_MS: u64 = 750;
/// Maximum age between consecutive samples before resetting deltas and streaks as stale.
pub const MAX_PRESSURE_SAMPLE_AGE_MS: u64 = 3_000;

/// Parsed fields from `/proc/<pid>/task/<tid>/stat` or `/proc/<pid>/stat`,
/// safely handling `comm` strings containing spaces and parentheses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcStatPressure {
    pub pid: u32,
    pub comm: String,
    pub state: char,
    pub utime_ticks: u64,
    pub stime_ticks: u64,
    pub start_ticks: u64,
    pub processor: u32,
}

impl ProcStatPressure {
    pub fn total_runtime_ticks(&self) -> u64 {
        self.utime_ticks.saturating_add(self.stime_ticks)
    }
}

/// Parses Linux `/proc/<pid>[/task/<tid>]/stat` safely with `find('(')` / `rfind(')')`.
pub fn parse_proc_stat_pressure(raw: &str) -> Result<ProcStatPressure, String> {
    let trimmed = raw.trim();
    let open = trimmed
        .find('(')
        .ok_or_else(|| "missing '(' in proc stat".to_string())?;
    let close = trimmed
        .rfind(')')
        .ok_or_else(|| "missing ')' in proc stat".to_string())?;
    if close <= open {
        return Err("malformed comm delimiters in proc stat".to_string());
    }
    let pid: u32 = trimmed[..open]
        .trim()
        .parse()
        .map_err(|e| format!("invalid pid in proc stat: {}", e))?;
    let comm = trimmed[open + 1..close].to_string();
    let after: Vec<&str> = trimmed[close + 1..].split_whitespace().collect();
    // Fields after ') ' start at field 3 (state -> index 0).
    // field 14 utime -> index 11, field 15 stime -> index 12,
    // field 22 starttime -> index 19, field 39 processor -> index 36.
    if after.len() <= 36 {
        return Err(format!(
            "proc stat truncated: {} fields after comm (need >= 37)",
            after.len()
        ));
    }
    let state = after[0].chars().next().unwrap_or('?');
    let utime_ticks = after[11]
        .parse::<u64>()
        .map_err(|e| format!("invalid utime: {}", e))?;
    let stime_ticks = after[12]
        .parse::<u64>()
        .map_err(|e| format!("invalid stime: {}", e))?;
    let start_ticks = after[19]
        .parse::<u64>()
        .map_err(|e| format!("invalid start_ticks: {}", e))?;
    let processor = after[36]
        .parse::<u32>()
        .map_err(|e| format!("invalid processor field 39: {}", e))?;
    Ok(ProcStatPressure {
        pid,
        comm,
        state,
        utime_ticks,
        stime_ticks,
        start_ticks,
        processor,
    })
}

/// Parsed fields from `/proc/<pid>/task/<tid>/schedstat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcSchedstat {
    pub run_ns: u64,
    pub wait_ns: u64,
    pub timeslices: u64,
}

pub fn parse_proc_schedstat(raw: &str) -> Result<ProcSchedstat, String> {
    let mut parts = raw.split_whitespace();
    let run_ns = parts
        .next()
        .ok_or_else(|| "missing run_ns in schedstat".to_string())?
        .parse::<u64>()
        .map_err(|e| format!("invalid run_ns: {}", e))?;
    let wait_ns = parts
        .next()
        .ok_or_else(|| "missing wait_ns in schedstat".to_string())?
        .parse::<u64>()
        .map_err(|e| format!("invalid wait_ns: {}", e))?;
    let timeslices = parts
        .next()
        .ok_or_else(|| "missing timeslices in schedstat".to_string())?
        .parse::<u64>()
        .map_err(|e| format!("invalid timeslices: {}", e))?;
    Ok(ProcSchedstat {
        run_ns,
        wait_ns,
        timeslices,
    })
}

/// Parses `total=<us>` from the `some ` line of `/proc/pressure/cpu`.
pub fn parse_proc_pressure_cpu_some_total_us(raw: &str) -> Result<u64, String> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("some ") {
            for tok in rest.split_whitespace() {
                if let Some(val) = tok.strip_prefix("total=") {
                    return val
                        .parse::<u64>()
                        .map_err(|e| format!("invalid psi some total: {}", e));
                }
            }
            return Err("missing total= token on psi some line".to_string());
        }
    }
    Err("missing 'some ' line in /proc/pressure/cpu".to_string())
}

/// Parses effective/real UID from `/proc/<pid>/status` `Uid:` line.
pub fn parse_proc_status_uid(raw: &str) -> Option<u32> {
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let mut toks = rest.split_whitespace();
            let real = toks.next()?.parse::<u32>().ok()?;
            let eff = toks.next().and_then(|s| s.parse::<u32>().ok());
            return Some(eff.unwrap_or(real));
        }
    }
    None
}

/// Parses the application UID for `package` from Android's `/data/system/packages.list`
/// (format: `<package> <uid> <debuggable> ...`).
pub fn resolve_app_uid_from_packages_list(raw: &str, package: &str) -> Option<u32> {
    let base_pkg = package.split(':').next().unwrap_or("").trim();
    if base_pkg.is_empty() {
        return None;
    }
    for line in raw.lines() {
        let mut cols = line.split_whitespace();
        let Some(pkg) = cols.next() else {
            continue;
        };
        if pkg == base_pkg {
            return cols.next()?.parse::<u32>().ok();
        }
    }
    None
}

/// Verified thread target passed into `CpuPressureCollector`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VerifiedThreadTarget {
    pub pid: u32,
    pub tid: i32,
    pub start_ticks: u64,
}

#[derive(Debug, Clone, Copy)]
struct ThreadPressurePrev {
    start_ticks: u64,
    runtime_ticks: u64,
    sched: Option<ProcSchedstat>,
    little_core_streak: u32,
    last_sample_ms: u64,
}

/// Result of one validated slow-poll CPU-pressure collection pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuPressureReading {
    pub verified_game_thread_runtime_delta_ticks: u64,
    pub schedstat_available: bool,
    pub schedstat_wait_delta_ns: u64,
    pub schedstat_run_delta_ns: u64,
    pub psi_available: bool,
    pub psi_cpu_some_delta_us: u64,
    pub tier1_little_core_streak: u32,
    pub tier1_little_core_sustained: bool,
    pub pressure_evidence_populated: bool,
    pub sample_ms: u64,
}

impl CpuPressureReading {
    pub fn clear_telemetry(tel: &mut CpuTelemetry) {
        tel.verified_game_thread_runtime_delta_ticks = 0;
        tel.schedstat_available = false;
        tel.schedstat_wait_delta_ns = 0;
        tel.schedstat_run_delta_ns = 0;
        tel.psi_available = false;
        tel.psi_cpu_some_delta_us = 0;
        tel.tier1_little_core_streak = 0;
        tel.tier1_little_core_sustained = false;
        tel.pressure_evidence_populated = false;
    }

    pub fn apply_to_telemetry(&self, tel: &mut CpuTelemetry) {
        tel.verified_game_thread_runtime_delta_ticks = self.verified_game_thread_runtime_delta_ticks;
        tel.schedstat_available = self.schedstat_available;
        tel.schedstat_wait_delta_ns = self.schedstat_wait_delta_ns;
        tel.schedstat_run_delta_ns = self.schedstat_run_delta_ns;
        tel.psi_available = self.psi_available;
        tel.psi_cpu_some_delta_us = self.psi_cpu_some_delta_us;
        tel.tier1_little_core_streak = self.tier1_little_core_streak;
        tel.tier1_little_core_sustained = self.tier1_little_core_sustained;
        tel.pressure_evidence_populated = self.pressure_evidence_populated;
    }
}

/// Slow-poll collector for verified game-thread runtime deltas, `/proc/<pid>/task/<tid>/schedstat`,
/// `/proc/pressure/cpu` PSI `some total=` deltas, and consecutive field-39 LITTLE-core placement.
#[derive(Debug, Clone)]
pub struct CpuPressureCollector {
    pub slow_poll_interval_ms: u64,
    pub stale_max_ms: u64,
    threads: HashMap<(u32, i32), ThreadPressurePrev>,
    prev_psi_some_total_us: Option<u64>,
    prev_psi_sample_ms: Option<u64>,
    last_poll_ms: Option<u64>,
    last_reading: Option<CpuPressureReading>,
}

impl Default for CpuPressureCollector {
    fn default() -> Self {
        Self::new(DEFAULT_PRESSURE_POLL_INTERVAL_MS)
    }
}

impl CpuPressureCollector {
    pub fn new(slow_poll_interval_ms: u64) -> Self {
        Self {
            slow_poll_interval_ms: slow_poll_interval_ms.clamp(750, 1_500),
            stale_max_ms: MAX_PRESSURE_SAMPLE_AGE_MS,
            threads: HashMap::new(),
            prev_psi_some_total_us: None,
            prev_psi_sample_ms: None,
            last_poll_ms: None,
            last_reading: None,
        }
    }

    pub fn reset(&mut self) {
        self.threads.clear();
        self.prev_psi_some_total_us = None;
        self.prev_psi_sample_ms = None;
        self.last_poll_ms = None;
        self.last_reading = None;
    }

    pub fn should_poll(&self, now_ms: u64) -> bool {
        match self.last_poll_ms {
            None => true,
            Some(prev) => now_ms.saturating_sub(prev) >= self.slow_poll_interval_ms,
        }
    }

    pub fn prune_to_verified_pids(&mut self, verified_pids: &HashMap<u32, u64>) {
        self.threads
            .retain(|(pid, _), _| verified_pids.contains_key(pid));
    }

    /// Returns the most recent fresh reading, or `None` if expired/absent.
    pub fn cached_fresh(&self, now_ms: u64) -> Option<CpuPressureReading> {
        self.last_reading.filter(|r| {
            now_ms >= r.sample_ms && now_ms.saturating_sub(r.sample_ms) <= self.stale_max_ms
        })
    }

    /// Samples verified threads using injectable readers for deterministic host unit testing.
    ///
    /// Enforces PID/TID/`start_ticks` identity, monotonic delta calculation, counter-regression
    /// rejection, stale-gap resets, and consecutive field-39 LITTLE-core streak resets.
    pub fn sample_with_readers<FStat, FSched, FPsi>(
        &mut self,
        now_ms: u64,
        targets: &[VerifiedThreadTarget],
        mut read_stat: FStat,
        mut read_schedstat: FSched,
        mut read_psi: FPsi,
    ) -> CpuPressureReading
    where
        FStat: FnMut(u32, i32) -> Option<String>,
        FSched: FnMut(u32, i32) -> Option<String>,
        FPsi: FnMut() -> Option<String>,
    {
        self.last_poll_ms = Some(now_ms);
        if targets.is_empty() {
            self.threads.clear();
            self.prev_psi_some_total_us = None;
            self.prev_psi_sample_ms = None;
            self.last_reading = None;
            return CpuPressureReading::default();
        }

        // Remove threads no longer present in the verified target set.
        let target_keys: std::collections::HashSet<(u32, i32)> =
            targets.iter().map(|t| (t.pid, t.tid)).collect();
        self.threads.retain(|k, _| target_keys.contains(k));

        let mut runtime_delta_total = 0u64;
        let mut sched_run_delta_total = 0u64;
        let mut sched_wait_delta_total = 0u64;
        let mut sched_any_valid = false;
        let mut max_little_streak = 0u32;
        let mut valid_delta_threads = 0u32;

        for target in targets {
            let key = (target.pid, target.tid);
            let Some(stat_raw) = read_stat(target.pid, target.tid) else {
                // Failed read / thread exit: drop baseline & reset LITTLE streak.
                self.threads.remove(&key);
                continue;
            };
            let Ok(stat) = parse_proc_stat_pressure(&stat_raw) else {
                self.threads.remove(&key);
                continue;
            };
            // Verify PID/TID/start_ticks identity strictly (defends against PID/TID reuse).
            if target.start_ticks == 0 || stat.start_ticks != target.start_ticks {
                self.threads.remove(&key);
                continue;
            }

            let cur_runtime = stat.total_runtime_ticks();
            let cur_sched = read_schedstat(target.pid, target.tid)
                .and_then(|raw| parse_proc_schedstat(&raw).ok());
            let on_little_core = stat.processor <= 3;

            let next_prev = match self.threads.get(&key).copied() {
                Some(prev)
                    if prev.start_ticks == stat.start_ticks
                        && now_ms > prev.last_sample_ms
                        && now_ms.saturating_sub(prev.last_sample_ms) <= self.stale_max_ms =>
                {
                    let next_streak = if on_little_core {
                        prev.little_core_streak.saturating_add(1)
                    } else {
                        0
                    };
                    // Counter regression check on runtime ticks.
                    if cur_runtime >= prev.runtime_ticks {
                        runtime_delta_total = runtime_delta_total
                            .saturating_add(cur_runtime - prev.runtime_ticks);
                        valid_delta_threads = valid_delta_threads.saturating_add(1);
                    } else {
                        // Regression resets baseline & streak.
                        self.threads.insert(
                            key,
                            ThreadPressurePrev {
                                start_ticks: stat.start_ticks,
                                runtime_ticks: cur_runtime,
                                sched: cur_sched,
                                little_core_streak: 0,
                                last_sample_ms: now_ms,
                            },
                        );
                        continue;
                    }

                    // Schedstat deltas (only when both prev and cur exist and do not regress).
                    if let (Some(ps), Some(cs)) = (prev.sched, cur_sched) {
                        if cs.run_ns >= ps.run_ns && cs.wait_ns >= ps.wait_ns {
                            sched_run_delta_total =
                                sched_run_delta_total.saturating_add(cs.run_ns - ps.run_ns);
                            sched_wait_delta_total =
                                sched_wait_delta_total.saturating_add(cs.wait_ns - ps.wait_ns);
                            sched_any_valid = true;
                        }
                    }

                    max_little_streak = max_little_streak.max(next_streak);
                    ThreadPressurePrev {
                        start_ticks: stat.start_ticks,
                        runtime_ticks: cur_runtime,
                        sched: cur_sched,
                        little_core_streak: next_streak,
                        last_sample_ms: now_ms,
                    }
                }
                _ => {
                    // First sample, identity mismatch (PID/TID reuse), or stale gap:
                    // establish fresh baseline without emitting deltas.
                    let init_streak = if on_little_core { 1 } else { 0 };
                    ThreadPressurePrev {
                        start_ticks: stat.start_ticks,
                        runtime_ticks: cur_runtime,
                        sched: cur_sched,
                        little_core_streak: init_streak,
                        last_sample_ms: now_ms,
                    }
                }
            };
            self.threads.insert(key, next_prev);
        }

        // Parse system-wide CPU PSI `some total=<us>` delta.
        let mut psi_available = false;
        let mut psi_delta_us = 0u64;
        if let Some(psi_raw) = read_psi() {
            if let Ok(cur_total) = parse_proc_pressure_cpu_some_total_us(&psi_raw) {
                if let (Some(prev_total), Some(prev_ms)) =
                    (self.prev_psi_some_total_us, self.prev_psi_sample_ms)
                {
                    if now_ms > prev_ms
                        && now_ms.saturating_sub(prev_ms) <= self.stale_max_ms
                        && cur_total >= prev_total
                    {
                        psi_delta_us = cur_total - prev_total;
                        psi_available = true;
                    }
                }
                self.prev_psi_some_total_us = Some(cur_total);
                self.prev_psi_sample_ms = Some(now_ms);
            } else {
                self.prev_psi_some_total_us = None;
                self.prev_psi_sample_ms = None;
            }
        } else {
            self.prev_psi_some_total_us = None;
            self.prev_psi_sample_ms = None;
        }

        let pressure_evidence_populated = valid_delta_threads > 0;
        let reading = CpuPressureReading {
            verified_game_thread_runtime_delta_ticks: if pressure_evidence_populated {
                runtime_delta_total
            } else {
                0
            },
            schedstat_available: pressure_evidence_populated && sched_any_valid,
            schedstat_wait_delta_ns: if pressure_evidence_populated && sched_any_valid {
                sched_wait_delta_total
            } else {
                0
            },
            schedstat_run_delta_ns: if pressure_evidence_populated && sched_any_valid {
                sched_run_delta_total
            } else {
                0
            },
            psi_available: pressure_evidence_populated && psi_available,
            psi_cpu_some_delta_us: if pressure_evidence_populated && psi_available {
                psi_delta_us
            } else {
                0
            },
            tier1_little_core_streak: if pressure_evidence_populated {
                max_little_streak
            } else {
                0
            },
            tier1_little_core_sustained: pressure_evidence_populated
                && max_little_streak >= LITTLE_CORE_STREAK_REQUIRED,
            pressure_evidence_populated,
            sample_ms: now_ms,
        };
        self.last_reading = pressure_evidence_populated.then_some(reading);
        reading
    }

    /// Samples verified threads from real `/proc` (Linux/Android).
    pub fn sample_procfs(
        &mut self,
        proc_root: &Path,
        now_ms: u64,
        targets: &[VerifiedThreadTarget],
    ) -> CpuPressureReading {
        self.sample_with_readers(
            now_ms,
            targets,
            |pid, tid| fs::read_to_string(proc_root.join(pid.to_string()).join("task").join(tid.to_string()).join("stat")).ok(),
            |pid, tid| fs::read_to_string(proc_root.join(pid.to_string()).join("task").join(tid.to_string()).join("schedstat")).ok(),
            || fs::read_to_string(proc_root.join("pressure").join("cpu")).ok(),
        )
    }
}

/// Discovers verified Tier-1 game threads `(pid, tid, start_ticks)` across the verified game
/// process family inside `proc_root`.
pub fn discover_verified_tier1_threads(
    proc_root: &Path,
    verified_pids: &HashMap<u32, u64>,
    tier1_patterns: &[String],
) -> Vec<VerifiedThreadTarget> {
    let mut out = Vec::new();
    let mut pids: Vec<u32> = verified_pids.keys().copied().collect();
    pids.sort_unstable();
    for pid in pids {
        let Some(&expected_pstart) = verified_pids.get(&pid) else {
            continue;
        };
        if expected_pstart == 0 {
            continue;
        }
        // Re-verify process identity against start_ticks before enumerating threads.
        let Ok(pstat_raw) = fs::read_to_string(proc_root.join(pid.to_string()).join("stat")) else {
            continue;
        };
        let Ok(pstat) = parse_proc_stat_pressure(&pstat_raw) else {
            continue;
        };
        if pstat.start_ticks != expected_pstart {
            continue;
        }
        let task_dir = proc_root.join(pid.to_string()).join("task");
        let Ok(entries) = fs::read_dir(&task_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let tid_str = entry.file_name().to_string_lossy().to_string();
            let Ok(tid) = tid_str.parse::<i32>() else {
                continue;
            };
            let Ok(comm_raw) = fs::read_to_string(entry.path().join("comm")) else {
                continue;
            };
            let comm = comm_raw.trim();
            let is_tier1 = tier1_patterns
                .iter()
                .any(|p| !p.is_empty() && comm.contains(p.as_str()));
            if !is_tier1 {
                continue;
            }
            let Ok(tstat_raw) = fs::read_to_string(entry.path().join("stat")) else {
                continue;
            };
            let Ok(tstat) = parse_proc_stat_pressure(&tstat_raw) else {
                continue;
            };
            if tstat.start_ticks > 0 {
                out.push(VerifiedThreadTarget {
                    pid,
                    tid,
                    start_ticks: tstat.start_ticks,
                });
            }
        }
    }
    out
}
