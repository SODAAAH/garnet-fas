use crate::config::{write_atomic, ThreadClassificationConfig};
use crate::types::CriticalThreadStat;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedTidState {
    pub pid: u32,
    pub proc_start_ticks: u64,
    pub thread_start_ticks: u64,
    pub orig_min: u32,
    pub orig_max: u32,
    pub last_min: u32,
    pub tier: u8,
    pub comm: String,
    pub prev_cpu_ticks: u64,
}

pub type TrackedTidMap = HashMap<i32, TrackedTidState>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreOutcome {
    Restored,
    Exited,
    ExternalOverride,
    TransientIoError,
    UnverifiedIdentity,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskRestoreSummary {
    pub restored: usize,
    pub exited: usize,
    pub relinquished_external: usize,
    pub unresolved_transient: usize,
    pub unresolved_unverified: usize,
    pub errors: Vec<String>,
}

impl TaskRestoreSummary {
    pub fn total_retired(&self) -> usize {
        self.restored + self.exited + self.relinquished_external
    }

    pub fn total_unresolved(&self) -> usize {
        self.unresolved_transient + self.unresolved_unverified
    }

    pub fn is_clean(&self) -> bool {
        self.total_unresolved() == 0 && self.errors.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct TaskUclampOutcome {
    pub syscalls_updated: usize,
    pub clamped_tids_count: usize,
    pub clamped_thread_names: Vec<String>,
    pub effective_uclamp_min: u32,
    pub write_failed: bool,
    pub thread_stats: Vec<CriticalThreadStat>,
    pub warnings: Vec<String>,
}

const GENERIC_UNVERIFIED_NAMES: &[&str] = &["MainThread", "NativeThread"];

const NOISE_THREAD_PATTERNS: &[&str] = &[
    "Binder:",
    "HeapTaskDaemon",
    "Finalizer",
    "ReferenceQueue",
    "Signal Catcher",
    "Profile Saver",
    "Jit thread",
    "AsyncTask",
    "OkHttp",
    "AudioTrack",
    "MediaCodec",
    "kworker",
];

const STATIC_TIER1_ANCHORS: &[&str] = &[
    "UnityMain",
    "RenderThread",
    "GameThread",
    "RHIThread",
    "FEngineLoop",
    "Godot",
    "SDLThread",
];

const STATIC_TIER2_ANCHORS: &[&str] = &[
    "UnityGfxDeviceW",
    "RenderWorker",
    "GLThread",
    "Vulkan",
    "HWUI",
];

const STATIC_TIER3_ANCHORS: &[&str] = &["Job.Worker", "TaskGraph", "WorkerThread"];

pub fn is_noise_thread(comm: &str) -> bool {
    let trimmed = comm.trim();
    NOISE_THREAD_PATTERNS
        .iter()
        .any(|pat| trimmed.starts_with(pat) || trimmed.contains(pat))
}

/// Classifies a thread `comm` (respecting Linux 15-char truncation) against engine-agnostic anchors
/// and configured rules. Generic cross-app names (`MainThread`, `NativeThread`) are rejected unless
/// `enable_experimental_engines` is explicitly enabled.
pub fn classify_thread_tier(
    comm: &str,
    per_game_critical: &[String],
    rules: &ThreadClassificationConfig,
) -> Option<(u8, f64)> {
    let trimmed = comm.trim();
    if trimmed.is_empty() || is_noise_thread(trimmed) {
        return None;
    }

    if !rules.enable_experimental_engines && GENERIC_UNVERIFIED_NAMES.contains(&trimmed) {
        return None;
    }

    if STATIC_TIER1_ANCHORS
        .iter()
        .any(|p| trimmed.starts_with(p) || trimmed.contains(p))
        || rules
            .tier1_patterns
            .iter()
            .any(|p| !p.trim().is_empty() && (trimmed.starts_with(p) || trimmed.contains(p)))
    {
        return Some((1, rules.tier1_weight.clamp(0.1, 1.0)));
    }
    // Check explicit per-game critical_threads BEFORE generic Tier 2/3 patterns
    if per_game_critical
        .iter()
        .any(|p| !p.trim().is_empty() && (trimmed.starts_with(p) || trimmed.contains(p)))
    {
        return Some((1, rules.tier1_weight.clamp(0.1, 1.0)));
    }
    if STATIC_TIER2_ANCHORS
        .iter()
        .any(|p| trimmed.starts_with(p) || trimmed.contains(p))
        || rules
            .tier2_patterns
            .iter()
            .any(|p| !p.trim().is_empty() && (trimmed.starts_with(p) || trimmed.contains(p)))
    {
        return Some((2, rules.tier2_weight.clamp(0.1, 1.0)));
    }
    if STATIC_TIER3_ANCHORS
        .iter()
        .any(|p| trimmed.starts_with(p) || trimmed.contains(p))
        || rules
            .tier3_patterns
            .iter()
            .any(|p| !p.trim().is_empty() && (trimmed.starts_with(p) || trimmed.contains(p)))
    {
        return Some((3, rules.tier3_weight.clamp(0.1, 1.0)));
    }

    None
}

/// Applies optional per-tier caps (used for SM7435 TDP conservation and single-core concentration).
pub fn apply_tier_cap(
    tier: u8,
    base_val: u32,
    tier2_cap: Option<u32>,
    tier3_cap: Option<u32>,
) -> u32 {
    match tier {
        2 => match tier2_cap {
            Some(cap) => base_val.min(cap),
            None => base_val,
        },
        3 => match tier3_cap {
            Some(cap) => base_val.min(cap),
            None => base_val,
        },
        _ => base_val,
    }
}

#[derive(Debug, Clone, Default)]
struct HotCandidate {
    prev_ticks: u64,
    t1_streak: u32,
    t2_streak: u32,
    last_pct: f64,
}

/// Cadence-filtered dynamic hot-TID tracker.
/// Promotes up to 2 sustained Tier 1 threads (`>= 12%` of one core) and up to 2 Tier 2 threads
/// (`>= 7%`) only after 2 consecutive 4-second windows, rejecting 1-tick GC/network/unzip bursts.
#[derive(Debug, Clone, Default)]
pub struct HotTidTracker {
    last_sample_ms: Option<u64>,
    candidates: HashMap<i32, HotCandidate>,
    pub promoted: HashMap<i32, (u8, String)>,
}

impl HotTidTracker {
    pub fn reset(&mut self) {
        self.last_sample_ms = None;
        self.candidates.clear();
        self.promoted.clear();
    }

    pub fn should_sample(&self, now_ms: u64) -> bool {
        match self.last_sample_ms {
            None => true,
            Some(prev) => now_ms.saturating_sub(prev) >= 4_000,
        }
    }

    /// Marks currently alive already-promoted TIDs so `ingest_window` retains them
    /// instead of dropping them when callers skip already-tracked TIDs.
    pub fn retain_alive_promoted(&mut self, alive_tids: &HashSet<i32>) {
        self.promoted.retain(|tid, _| alive_tids.contains(tid));
    }

    /// Ingests `(tid, comm, cpu_ticks)` for unmatched non-anchor threads and returns newly promoted
    /// `(tid, tier, comm)` entries.
    pub fn ingest_window(
        &mut self,
        now_ms: u64,
        samples: &[(i32, String, u64)],
    ) -> Vec<(i32, u8, String)> {
        let Some(prev_ms) = self.last_sample_ms else {
            self.last_sample_ms = Some(now_ms);
            for (tid, comm, ticks) in samples {
                if !is_noise_thread(comm) {
                    self.candidates.insert(
                        *tid,
                        HotCandidate {
                            prev_ticks: *ticks,
                            ..Default::default()
                        },
                    );
                }
            }
            return Vec::new();
        };

        let dt_ms = now_ms.saturating_sub(prev_ms);
        if dt_ms < 4_000 {
            return Vec::new();
        }
        self.last_sample_ms = Some(now_ms);

        let mut seen = std::collections::HashSet::new();
        let mut t1_candidates: Vec<(i32, String, f64)> = Vec::new();
        let mut t2_candidates: Vec<(i32, String, f64)> = Vec::new();

        for (tid, comm, ticks) in samples {
            if is_noise_thread(comm) {
                continue;
            }
            seen.insert(*tid);
            if self.promoted.contains_key(tid) {
                continue;
            }
            let entry = self.candidates.entry(*tid).or_insert(HotCandidate {
                prev_ticks: *ticks,
                ..Default::default()
            });
            let d_ticks = ticks.saturating_sub(entry.prev_ticks);
            entry.prev_ticks = *ticks;
            // Linux USER_HZ = 100 -> 10ms per tick
            let cpu_pct = ((d_ticks as f64 * 10.0) / dt_ms as f64) * 100.0;
            entry.last_pct = cpu_pct;

            if cpu_pct >= 12.0 {
                entry.t1_streak = entry.t1_streak.saturating_add(1);
                entry.t2_streak = entry.t2_streak.saturating_add(1);
            } else if cpu_pct >= 7.0 {
                entry.t1_streak = 0;
                entry.t2_streak = entry.t2_streak.saturating_add(1);
            } else {
                entry.t1_streak = 0;
                entry.t2_streak = 0;
            }

            if entry.t1_streak >= 2 {
                t1_candidates.push((*tid, comm.clone(), cpu_pct));
            } else if entry.t2_streak >= 2 {
                t2_candidates.push((*tid, comm.clone(), cpu_pct));
            }
        }

        // Keep already-promoted TIDs in `promoted` when they were included in `seen`.
        // Also prune candidates no longer seen.
        self.candidates.retain(|tid, _| seen.contains(tid));
        self.promoted.retain(|tid, _| seen.contains(tid));

        t1_candidates.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
        t2_candidates.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

        let mut promoted_out = Vec::new();
        let mut t1_count = self.promoted.values().filter(|(t, _)| *t == 1).count();
        let mut t2_count = self.promoted.values().filter(|(t, _)| *t == 2).count();

        for (tid, comm, _) in t1_candidates {
            if t1_count >= 2 {
                break;
            }
            if self.promoted.get(&tid).map(|(t, _)| *t) != Some(1) {
                self.promoted.insert(tid, (1, comm.clone()));
                promoted_out.push((tid, 1, comm));
                t1_count += 1;
            }
        }
        for (tid, comm, _) in t2_candidates {
            if t2_count >= 2 {
                break;
            }
            if let std::collections::hash_map::Entry::Vacant(e) = self.promoted.entry(tid) {
                e.insert((2, comm.clone()));
                promoted_out.push((tid, 2, comm));
                t2_count += 1;
            }
        }
        promoted_out
    }
}

/// Computes tiered per-thread `uclamp_min` weights relative to `base_uclamp_min`.
pub fn compute_thread_uclamp_min(comm: &str, base_uclamp_min: u32) -> u32 {
    compute_thread_uclamp_min_with_rules(
        comm,
        base_uclamp_min,
        &[],
        &ThreadClassificationConfig::default(),
    )
}

pub fn compute_thread_uclamp_min_with_rules(
    comm: &str,
    base_uclamp_min: u32,
    per_game_critical: &[String],
    rules: &ThreadClassificationConfig,
) -> u32 {
    if base_uclamp_min == 0 {
        return 0;
    }
    let factor = classify_thread_tier(comm, per_game_critical, rules)
        .map(|(_, w)| w)
        .unwrap_or(1.0);
    ((base_uclamp_min as f64) * factor)
        .round()
        .clamp(1.0, 1024.0) as u32
}

/// Snapshot & restore guard for sysfs / cgroup nodes so every write can be cleanly reverted.
#[derive(Default)]
pub struct SysfsSnapshotGuard {
    originals: HashMap<String, String>,
    last_written: HashMap<String, String>,
    backup_dirty: bool,
}

impl SysfsSnapshotGuard {
    pub fn write_with_backup(&mut self, path: &str, value: &str) -> Result<(), String> {
        if self.last_written.get(path).map(String::as_str) == Some(value) {
            return Ok(());
        }
        if !self.originals.contains_key(path) {
            let orig = fs::read_to_string(path)
                .map_err(|e| format!("Failed reading original {}: {}", path, e))?;
            let orig_trim = orig.trim().to_string();
            self.originals.insert(path.to_string(), orig_trim.clone());
            self.backup_dirty = true;
            if orig_trim == value {
                self.last_written
                    .insert(path.to_string(), value.to_string());
                return Ok(());
            }
        }
        fs::write(path, value).map_err(|e| format!("Failed writing {}={}: {}", path, value, e))?;
        self.last_written
            .insert(path.to_string(), value.to_string());
        Ok(())
    }

    pub fn restore_path(&mut self, path: &str) -> Result<(), String> {
        let Some(orig) = self.originals.remove(path) else {
            return Ok(());
        };
        self.last_written.remove(path);
        if Path::new(path).exists() {
            fs::write(path, &orig).map_err(|e| format!("restore {}={}: {}", path, orig, e))?;
        }
        Ok(())
    }

    pub fn take_backup_dirty(&mut self) -> bool {
        let dirty = self.backup_dirty;
        self.backup_dirty = false;
        dirty
    }

    pub fn restore_all(&mut self) -> Vec<String> {
        let mut errs = Vec::new();
        self.last_written.clear();
        self.backup_dirty = false;
        for (path, orig) in self.originals.drain() {
            if Path::new(&path).exists() {
                if let Err(e) = fs::write(&path, &orig) {
                    errs.push(format!("restore {}={}: {}", path, orig, e));
                }
            }
        }
        errs
    }

    pub fn snapshot_map(&self) -> HashMap<String, String> {
        self.originals.clone()
    }

    pub fn has_active_overrides(&self) -> bool {
        !self.originals.is_empty()
    }
}

impl Drop for SysfsSnapshotGuard {
    fn drop(&mut self) {
        let _ = self.restore_all();
    }
}

pub fn write_backup_atomic(path: &Path, json_bytes: &[u8]) -> Result<(), String> {
    write_atomic(path, json_bytes)
}

#[derive(Debug, Clone, Default)]
pub struct ProcStatSnapshot {
    pub state: String,
    pub cpu_ticks: u64,
    pub start_ticks: u64,
}

pub fn parse_proc_stat_str(raw: &str) -> Option<ProcStatSnapshot> {
    let rparen = raw.rfind(')')?;
    let fields: Vec<&str> = raw[rparen + 1..].split_whitespace().collect();
    // After ')': index 0 is state, index 11 is utime (field 14), 12 is stime (field 15), 19 is starttime (field 22)
    let state = fields.first().copied().unwrap_or("?").to_string();
    let utime = fields
        .get(11)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let stime = fields
        .get(12)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let start_ticks = fields
        .get(19)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    Some(ProcStatSnapshot {
        state,
        cpu_ticks: utime.saturating_add(stime),
        start_ticks,
    })
}

/// Maps a `/proc/<pid>/task/<tid>/stat` read result into:
/// - `Ok(None)`: confirmed gone (`NotFound` / `ESRCH`) — safe to retire.
/// - `Ok(Some(snap))`: valid parsed snapshot.
/// - `Err(reason)`: transient I/O or malformed parse (`UnverifiedIdentity`) — retain & retry.
pub fn read_proc_stat_with_reader<F>(
    stat_path: &str,
    mut read_fn: F,
) -> Result<Option<ProcStatSnapshot>, String>
where
    F: FnMut(&str) -> std::io::Result<String>,
{
    match read_fn(stat_path) {
        Ok(raw) => parse_proc_stat_str(&raw)
            .map(Some)
            .ok_or_else(|| format!("unparseable proc stat at {}", stat_path)),
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(3) {
                Ok(None)
            } else {
                Err(format!("read {}: {}", stat_path, e))
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn read_proc_stat_result(stat_path: &str) -> Result<Option<ProcStatSnapshot>, String> {
    read_proc_stat_with_reader(stat_path, |p| fs::read_to_string(p))
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn read_proc_stat_result(stat_path: &str) -> Result<Option<ProcStatSnapshot>, String> {
    read_proc_stat_with_reader(stat_path, |p| fs::read_to_string(p))
}

/// Finds the primary PID plus any child/multiprocess sub-processes sharing the same
/// Android package prefix (e.g., `com.mobile.legends:UnityKillsMe` alongside `com.mobile.legends`).
/// Fast-paths through `/dev/cpuset/top-app/cgroup.procs` on garnet Android 16 before falling back to `/proc`.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn find_related_game_pids(primary_pid: u32) -> Vec<u32> {
    let mut pids = vec![primary_pid];
    let Ok(raw_cmd) = fs::read(format!("/proc/{}/cmdline", primary_pid)) else {
        return pids;
    };
    let primary_cmd = String::from_utf8_lossy(&raw_cmd);
    let base_pkg = primary_cmd
        .split('\0')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim();
    if base_pkg.is_empty() {
        return pids;
    }

    let colon_prefix = format!("{}:", base_pkg);
    let mut scanned_top_app = false;
    if let Ok(top_procs) = fs::read_to_string("/dev/cpuset/top-app/cgroup.procs") {
        scanned_top_app = true;
        for line in top_procs.lines() {
            let Ok(pid) = line.trim().parse::<u32>() else {
                continue;
            };
            if pid == primary_pid || pids.contains(&pid) {
                continue;
            }
            if matches_proc_package(pid, base_pkg, &colon_prefix) {
                pids.push(pid);
            }
        }
    }

    if !scanned_top_app {
        if let Ok(proc_entries) = fs::read_dir("/proc") {
            for entry in proc_entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let Ok(pid) = name.parse::<u32>() else {
                    continue;
                };
                if pid == primary_pid || pids.contains(&pid) {
                    continue;
                }
                if matches_proc_package(pid, base_pkg, &colon_prefix) {
                    pids.push(pid);
                }
            }
        }
    }
    pids
}

/// Matches `/proc/<pid>/cmdline` argv0 against exact `<package>` or `<package>:*`.
pub fn matches_package_argv0(raw_cmdline: &[u8], base_pkg: &str) -> bool {
    if base_pkg.is_empty() {
        return false;
    }
    let cmd = String::from_utf8_lossy(raw_cmdline);
    let argv0 = cmd.split('\0').next().unwrap_or("").trim();
    if argv0 == base_pkg {
        return true;
    }
    argv0
        .strip_prefix(base_pkg)
        .is_some_and(|rest| rest.starts_with(':'))
}

pub const MAX_EBPF_TARGET_PIDS: usize = 32;

fn pid_priority_rank(argv0: &str, base_pkg: &str, pid: u32, primary_pid: u32) -> Option<u8> {
    if pid == primary_pid && primary_pid > 0 {
        return Some(0);
    }
    if argv0 == base_pkg {
        return Some(1);
    }
    if let Some(suffix) = argv0.strip_prefix(base_pkg) {
        if let Some(sub) = suffix.strip_prefix(':') {
            let sub_low = sub.to_ascii_lowercase();
            if sub_low.starts_with("push")
                || sub_low.starts_with("remote")
                || sub_low.starts_with("sandboxed_process")
                || sub_low.starts_with("webview")
            {
                return None;
            }
            if sub_low.starts_with("unity")
                || sub_low.starts_with("game")
                || sub_low.starts_with("render")
            {
                return Some(2);
            }
            return Some(3);
        }
    }
    None
}

/// Discovers active PIDs belonging to `base_pkg` (`<pkg>` and `<pkg>:*`) inside a `/proc`-style directory.
/// Excludes non-rendering helper suffixes (`:push*`, `:remote*`, `:sandboxed_process*`, `:webview*`),
/// prioritizes `primary_pid` and render subprocesses (`:Unity*`, `:game*`, `:render*`),
/// and caps the returned set at `MAX_EBPF_TARGET_PIDS` (32, matching `target_pid_map`).
pub fn discover_package_pids_in_proc(
    proc_root: &Path,
    base_pkg: &str,
    primary_pid: u32,
) -> HashSet<u32> {
    let mut ranked: Vec<(u8, u32)> = Vec::new();
    let mut seen_pids: HashSet<u32> = HashSet::new();
    if primary_pid > 0 {
        ranked.push((0, primary_pid));
        seen_pids.insert(primary_pid);
    }
    let normalized = base_pkg.split(':').next().unwrap_or("").trim();
    if normalized.is_empty() {
        return seen_pids;
    }
    if let Ok(entries) = fs::read_dir(proc_root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(pid) = name.parse::<u32>() else {
                continue;
            };
            if pid == 0 || seen_pids.contains(&pid) {
                continue;
            }
            if let Ok(cmd_bytes) = fs::read(entry.path().join("cmdline")) {
                let cmd = String::from_utf8_lossy(&cmd_bytes);
                let argv0 = cmd.split('\0').next().unwrap_or("").trim();
                if let Some(rank) = pid_priority_rank(argv0, normalized, pid, primary_pid) {
                    ranked.push((rank, pid));
                    seen_pids.insert(pid);
                }
            }
        }
    }
    ranked.sort_unstable_by_key(|&(rank, pid)| (rank, pid));
    ranked
        .into_iter()
        .take(MAX_EBPF_TARGET_PIDS)
        .map(|(_, pid)| pid)
        .collect()
}

/// Discovers all active PIDs belonging to the foreground package (`<pkg>` and `<pkg>:*`).
/// Scans `/proc` directly so subprocesses outside `top-app` (e.g., main activity, `:UnityKillsMe`,
/// `:player`) are never missed.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn find_all_package_pids(package: &str, primary_pid: u32) -> HashSet<u32> {
    discover_package_pids_in_proc(Path::new("/proc"), package, primary_pid)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn matches_proc_package(pid: u32, base_pkg: &str, _colon_prefix: &str) -> bool {
    let Ok(cmd_bytes) = fs::read(format!("/proc/{}/cmdline", pid)) else {
        return false;
    };
    matches_package_argv0(&cmd_bytes, base_pkg)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[repr(C)]
struct SchedAttr {
    size: u32,
    sched_policy: u32,
    sched_flags: u64,
    sched_nice: i32,
    sched_priority: u32,
    sched_runtime: u64,
    sched_deadline: u64,
    sched_period: u64,
    sched_util_min: u32,
    sched_util_max: u32,
}

#[cfg(any(target_os = "linux", target_os = "android"))]
const _: () = assert!(std::mem::size_of::<SchedAttr>() == 56);

#[cfg(any(target_os = "linux", target_os = "android"))]
fn get_tid_sched_info(tid: i32) -> Result<(u32, u32, u32), i32> {
    #[cfg(target_arch = "aarch64")]
    {
        const SYS_SCHED_GETATTR: i64 = 275; // aarch64 __NR_sched_getattr

        extern "C" {
            fn syscall(num: i64, ...) -> i64;
        }

        let size = std::mem::size_of::<SchedAttr>() as u32;
        let mut attr = SchedAttr {
            size,
            sched_policy: 0,
            sched_flags: 0,
            sched_nice: 0,
            sched_priority: 0,
            sched_runtime: 0,
            sched_deadline: 0,
            sched_period: 0,
            sched_util_min: 0,
            sched_util_max: 1024,
        };
        let res = unsafe {
            syscall(
                SYS_SCHED_GETATTR,
                tid as i64,
                &mut attr as *mut SchedAttr,
                size as i64,
                0u64,
            )
        };
        if res == 0 {
            let orig_min = attr.sched_util_min.min(1024);
            let orig_max = if attr.sched_util_max == 0 && orig_min == 0 {
                1024
            } else {
                attr.sched_util_max.clamp(orig_min, 1024)
            };
            Ok((orig_min, orig_max, attr.sched_policy))
        } else {
            Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(-1))
        }
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = tid;
        Err(38) // ENOSYS on non-aarch64 hosts
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn get_tid_uclamp(tid: i32) -> Result<(u32, u32), i32> {
    get_tid_sched_info(tid).map(|(min, max, _)| (min, max))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn is_rt_policy(sched_policy: u32) -> bool {
    const SCHED_FIFO: u32 = 1;
    const SCHED_RR: u32 = 2;
    let base = sched_policy & !0x4000_0000; // mask SCHED_RESET_ON_FORK
    base == SCHED_FIFO || base == SCHED_RR
}

/// Hardened `sched_setattr` modifying ONLY `sched_util_min` (`SCHED_FLAG_UTIL_CLAMP_MIN`),
/// preserving existing scheduling policy, nice/RT parameters, and `uclamp.max`.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn set_tid_uclamp_min_only(tid: i32, uclamp_min: u32) -> Result<(), i32> {
    #[cfg(target_arch = "aarch64")]
    {
        const SYS_SCHED_SETATTR: i64 = 274; // aarch64 __NR_sched_setattr
        const SCHED_FLAG_KEEP_POLICY: u64 = 0x08;
        const SCHED_FLAG_KEEP_PARAMS: u64 = 0x10;
        const SCHED_FLAG_UTIL_CLAMP_MIN: u64 = 0x20;

        extern "C" {
            fn syscall(num: i64, ...) -> i64;
        }

        let min_val = uclamp_min.min(1024);
        let attr = SchedAttr {
            size: std::mem::size_of::<SchedAttr>() as u32,
            sched_policy: 0,
            sched_flags: SCHED_FLAG_KEEP_POLICY
                | SCHED_FLAG_KEEP_PARAMS
                | SCHED_FLAG_UTIL_CLAMP_MIN,
            sched_nice: 0,
            sched_priority: 0,
            sched_runtime: 0,
            sched_deadline: 0,
            sched_period: 0,
            sched_util_min: min_val,
            sched_util_max: 1024,
        };
        let res = unsafe {
            syscall(
                SYS_SCHED_SETATTR,
                tid as i64,
                &attr as *const SchedAttr,
                0u64,
            )
        };
        if res == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(-1))
        }
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = (tid, uclamp_min);
        Err(38) // ENOSYS on non-aarch64 hosts
    }
}

/// Applies `sched_setattr` with explicit `EINVAL` max-conflict single retry and `ESRCH` handling.
/// Returns `Ok(actual_applied_min)` or `Err((errno, reason))`.
pub fn apply_uclamp_min_with_einval_policy<FGet, FSet>(
    requested_min: u32,
    mut getter: FGet,
    mut setter: FSet,
) -> Result<u32, (i32, String)>
where
    FGet: FnMut() -> Result<(u32, u32), i32>,
    FSet: FnMut(u32) -> Result<(), i32>,
{
    const EINVAL: i32 = 22;
    const ESRCH: i32 = 3;

    let min_val = requested_min.min(1024);
    match setter(min_val) {
        Ok(()) => Ok(min_val),
        Err(ESRCH) => Err((ESRCH, "ESRCH: thread exited".to_string())),
        Err(EINVAL) => {
            let Ok((_, cur_max)) = getter() else {
                return Err((EINVAL, "EINVAL: sched_getattr unavailable".to_string()));
            };
            if cur_max > 0 && min_val > cur_max {
                let capped = min_val.min(cur_max);
                match setter(capped) {
                    Ok(()) => Ok(capped),
                    Err(e2) => Err((
                        e2,
                        format!(
                            "EINVAL retry at uclamp_max={} failed (errno={})",
                            capped, e2
                        ),
                    )),
                }
            } else {
                Err((
                    EINVAL,
                    format!(
                        "EINVAL with no min/max conflict (req={}, cur_max={})",
                        min_val, cur_max
                    ),
                ))
            }
        }
        Err(e) => Err((e, format!("sched_setattr failed (errno={})", e))),
    }
}

#[derive(Default)]
pub struct CachedGameTids {
    pub primary_pid: u32,
    pub primary_start_ticks: u64,
    pub pids: Vec<u32>,
    pub last_scan_ms: u64,
    pub verify_counter: u32,
    pub hot_tracker: HotTidTracker,
    pub last_applied_uclamp: HashMap<i32, u32>,
    pub eperm_backoff_until_ms: HashMap<i32, u64>,
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn apply_task_uclamp_cached(
    primary_pid: u32,
    now_ms: u64,
    critical_thread_prefixes: &[String],
    rules: &ThreadClassificationConfig,
    uclamp_min: u32,
    cache: &mut CachedGameTids,
    tracked_tids: &mut TrackedTidMap,
) -> TaskUclampOutcome {
    apply_task_uclamp_cached_with_caps(
        primary_pid,
        now_ms,
        critical_thread_prefixes,
        rules,
        uclamp_min,
        None,
        None,
        cache,
        tracked_tids,
    )
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[allow(clippy::too_many_arguments)]
pub fn apply_task_uclamp_cached_with_caps(
    primary_pid: u32,
    now_ms: u64,
    critical_thread_prefixes: &[String],
    rules: &ThreadClassificationConfig,
    uclamp_min: u32,
    tier2_uclamp_cap: Option<u32>,
    tier3_uclamp_cap: Option<u32>,
    cache: &mut CachedGameTids,
    tracked_tids: &mut TrackedTidMap,
) -> TaskUclampOutcome {
    const ESRCH: i32 = 3;

    let cur_proc_stat = read_proc_stat_result(&format!("/proc/{}/stat", primary_pid))
        .ok()
        .flatten();
    let cur_proc_start = cur_proc_stat.as_ref().map(|s| s.start_ticks).unwrap_or(0);

    // Prune ONLY confirmed exited or reused TIDs (`Ok(None)` or `start_ticks` mismatch).
    // Never retire on transient I/O or parse errors (`Err`).
    tracked_tids.retain(|&tid, st| {
        let alive = match read_proc_stat_result(&format!("/proc/{}/task/{}/stat", st.pid, tid)) {
            Ok(Some(tstat)) => {
                st.thread_start_ticks == 0 || tstat.start_ticks == st.thread_start_ticks
            }
            Ok(None) => false,
            Err(_) => true,
        };
        if !alive {
            cache.last_applied_uclamp.remove(&tid);
        }
        alive
    });

    if cache.primary_pid != primary_pid || cache.primary_start_ticks != cur_proc_start {
        if !tracked_tids.is_empty() {
            let _ = restore_task_uclamp_tracked(tracked_tids);
        }
        cache.hot_tracker.reset();
        cache.last_applied_uclamp.clear();
        cache.eperm_backoff_until_ms.clear();
    }

    let has_tier1 = tracked_tids.values().any(|s| s.tier == 1);
    let need_rediscover = cache.primary_pid != primary_pid
        || cache.primary_start_ticks != cur_proc_start
        || cache.pids.is_empty()
        || tracked_tids.is_empty()
        || !has_tier1
        || now_ms.saturating_sub(cache.last_scan_ms) >= 10_000;

    let need_hot_sample = rules.auto_discover_hot_tids && cache.hot_tracker.should_sample(now_ms);
    if need_rediscover || need_hot_sample {
        let mut hot_samples: Vec<(i32, String, u64)> = Vec::new();
        let mut meta_by_tid: HashMap<i32, (u32, u64, u64, u64)> = HashMap::new();
        if need_rediscover {
            cache.primary_pid = primary_pid;
            cache.primary_start_ticks = cur_proc_start;
            cache.pids = find_related_game_pids(primary_pid);
            cache.last_scan_ms = now_ms;
        }

        for &target_pid in &cache.pids {
            let p_start = read_proc_stat_result(&format!("/proc/{}/stat", target_pid))
                .ok()
                .flatten()
                .map(|s| s.start_ticks)
                .unwrap_or(0);
            let task_dir = format!("/proc/{}/task", target_pid);
            let Ok(entries) = fs::read_dir(&task_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let tid_str = entry.file_name().to_string_lossy().to_string();
                let Ok(tid) = tid_str.parse::<i32>() else {
                    continue;
                };
                if tracked_tids.contains_key(&tid) {
                    if need_hot_sample && cache.hot_tracker.promoted.contains_key(&tid) {
                        if let Some(st) = tracked_tids.get(&tid) {
                            hot_samples.push((tid, st.comm.clone(), st.prev_cpu_ticks));
                        }
                    }
                    continue;
                }
                let comm_path = entry.path().join("comm");
                let Ok(comm) = fs::read_to_string(&comm_path) else {
                    continue;
                };
                let comm_trim = comm.trim();
                let tstat = read_proc_stat_result(&format!("/proc/{}/task/{}/stat", target_pid, tid))
                    .ok()
                    .flatten();
                let t_start = tstat.as_ref().map(|s| s.start_ticks).unwrap_or(0);
                let t_ticks = tstat.as_ref().map(|s| s.cpu_ticks).unwrap_or(0);

                if need_rediscover {
                    if let Some((tier, _)) =
                        classify_thread_tier(comm_trim, critical_thread_prefixes, rules)
                    {
                        if let Ok((orig_min, orig_max, sched_policy)) = get_tid_sched_info(tid) {
                            if is_rt_policy(sched_policy) {
                                continue;
                            }
                            tracked_tids.insert(
                                tid,
                                TrackedTidState {
                                    pid: target_pid,
                                    proc_start_ticks: p_start,
                                    thread_start_ticks: t_start,
                                    orig_min,
                                    orig_max,
                                    last_min: orig_min,
                                    tier,
                                    comm: comm_trim.to_string(),
                                    prev_cpu_ticks: t_ticks,
                                },
                            );
                        }
                        continue;
                    }
                }
                if need_hot_sample && !is_noise_thread(comm_trim) {
                    hot_samples.push((tid, comm_trim.to_string(), t_ticks));
                    meta_by_tid.insert(tid, (target_pid, p_start, t_start, t_ticks));
                }
            }
        }

        if need_hot_sample && !hot_samples.is_empty() {
            const MAX_PROMOTED_HOT_TIDS: usize = 4;
            for (tid, tier, comm) in cache.hot_tracker.ingest_window(now_ms, &hot_samples) {
                if tracked_tids.contains_key(&tid) {
                    continue;
                }
                if cache.hot_tracker.promoted.len() > MAX_PROMOTED_HOT_TIDS {
                    break;
                }
                if let Some(&(target_pid, p_start, t_start, t_ticks)) = meta_by_tid.get(&tid) {
                    if let Ok((orig_min, orig_max, sched_policy)) = get_tid_sched_info(tid) {
                        if is_rt_policy(sched_policy) {
                            continue;
                        }
                        tracked_tids.insert(
                            tid,
                            TrackedTidState {
                                pid: target_pid,
                                proc_start_ticks: p_start,
                                thread_start_ticks: t_start,
                                orig_min,
                                orig_max,
                                last_min: orig_min,
                                tier,
                                comm,
                                prev_cpu_ticks: t_ticks,
                            },
                        );
                    }
                }
            }
        }
    }

    cache.verify_counter = cache.verify_counter.wrapping_add(1);
    let do_periodic_verify = cache.verify_counter.is_multiple_of(8);

    let mut outcome = TaskUclampOutcome::default();
    let mut to_remove: Vec<i32> = Vec::new();
    let tids: Vec<i32> = tracked_tids.keys().copied().collect();

    for tid in tids {
        let Some(state) = tracked_tids.get_mut(&tid) else {
            continue;
        };
        let base_for_tier = if uclamp_min == 0 {
            0
        } else {
            let weight = match state.tier {
                1 => rules.tier1_weight.clamp(0.1, 1.0),
                2 => rules.tier2_weight.clamp(0.1, 1.0),
                _ => rules.tier3_weight.clamp(0.1, 1.0),
            };
            ((uclamp_min.min(1024) as f64) * weight)
                .round()
                .clamp(1.0, 1024.0) as u32
        };
        let requested_min = apply_tier_cap(
            state.tier,
            base_for_tier,
            tier2_uclamp_cap,
            tier3_uclamp_cap,
        );

        let mut verified_min = state.last_min;
        let cached_min = cache.last_applied_uclamp.get(&tid).copied();
        let backed_off = cache
            .eperm_backoff_until_ms
            .get(&tid)
            .is_some_and(|&until| now_ms < until);
        if !backed_off && cached_min != Some(requested_min) && state.last_min != requested_min {
            match apply_uclamp_min_with_einval_policy(
                requested_min,
                || get_tid_uclamp(tid),
                |v| set_tid_uclamp_min_only(tid, v),
            ) {
                Ok(applied) => {
                    state.last_min = applied;
                    cache.last_applied_uclamp.insert(tid, applied);
                    verified_min = applied;
                    outcome.syscalls_updated += 1;
                }
                Err((errno, msg)) => {
                    const EPERM: i32 = 1;
                    if errno == ESRCH {
                        to_remove.push(tid);
                        continue;
                    }
                    if errno == EPERM {
                        cache
                            .eperm_backoff_until_ms
                            .insert(tid, now_ms.saturating_add(15_000));
                    }
                    outcome.write_failed = true;
                    outcome
                        .warnings
                        .push(format!("tid {} ({}): {}", tid, state.comm, msg));
                }
            }
        } else if backed_off && state.last_min != requested_min {
            outcome.write_failed = true;
        } else if do_periodic_verify {
            match get_tid_uclamp(tid) {
                Ok((actual_k_min, _)) => {
                    verified_min = actual_k_min;
                    state.last_min = actual_k_min;
                    cache.last_applied_uclamp.insert(tid, actual_k_min);
                }
                Err(_) => {
                    outcome.write_failed = true;
                }
            }
        }

        let mut runtime_ms = 0u64;
        let mut sched_state = "?".to_string();
        if let Ok(Some(tstat)) =
            read_proc_stat_result(&format!("/proc/{}/task/{}/stat", state.pid, tid))
        {
            let d_ticks = tstat.cpu_ticks.saturating_sub(state.prev_cpu_ticks);
            state.prev_cpu_ticks = tstat.cpu_ticks;
            runtime_ms = d_ticks * 10; // USER_HZ=100 -> 10ms/tick
            sched_state = tstat.state;
        }

        outcome.clamped_tids_count += 1;
        if state.tier == 1 || outcome.effective_uclamp_min == 0 {
            outcome.effective_uclamp_min = outcome.effective_uclamp_min.max(verified_min);
        }
        if outcome.clamped_thread_names.len() < 8
            && !outcome
                .clamped_thread_names
                .iter()
                .any(|n| n == &state.comm)
        {
            outcome.clamped_thread_names.push(state.comm.clone());
        }
        if outcome.thread_stats.len() < 8 {
            outcome.thread_stats.push(CriticalThreadStat {
                tid,
                pid: state.pid,
                comm: state.comm.clone(),
                tier: state.tier,
                uclamp_min: verified_min,
                uclamp_max: state.orig_max,
                cpu_runtime_ms: runtime_ms,
                sched_state,
            });
        }
    }

    for tid in to_remove {
        tracked_tids.remove(&tid);
        cache.last_applied_uclamp.remove(&tid);
    }

    outcome
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn apply_task_uclamp_for_pids_detailed(
    pids: &[u32],
    critical_thread_prefixes: &[String],
    uclamp_min: u32,
    _uclamp_max: u32,
    tracked_tids: &mut TrackedTidMap,
) -> TaskUclampOutcome {
    let Some(&primary_pid) = pids.first() else {
        return TaskUclampOutcome::default();
    };
    let mut cache = CachedGameTids {
        primary_pid,
        pids: pids.to_vec(),
        ..Default::default()
    };
    apply_task_uclamp_cached(
        primary_pid,
        0,
        critical_thread_prefixes,
        &ThreadClassificationConfig::default(),
        uclamp_min,
        &mut cache,
        tracked_tids,
    )
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn apply_task_uclamp_for_pids(
    pids: &[u32],
    critical_thread_prefixes: &[String],
    uclamp_min: u32,
    uclamp_max: u32,
    tracked_tids: &mut TrackedTidMap,
) -> usize {
    apply_task_uclamp_for_pids_detailed(
        pids,
        critical_thread_prefixes,
        uclamp_min,
        uclamp_max,
        tracked_tids,
    )
    .syscalls_updated
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn apply_task_uclamp_tracked(
    pid: u32,
    critical_thread_prefixes: &[String],
    uclamp_min: u32,
    uclamp_max: u32,
    tracked_tids: &mut TrackedTidMap,
) -> usize {
    let pids = find_related_game_pids(pid);
    apply_task_uclamp_for_pids(
        &pids,
        critical_thread_prefixes,
        uclamp_min,
        uclamp_max,
        tracked_tids,
    )
}

/// Verifies `(pid, tid, thread_start_ticks)` matches the tracked entry before restoring `orig_min`
/// so a reused TID is never modified.
pub fn should_restore_tracked_tid(
    state: &TrackedTidState,
    live_tid_stat: Option<&ProcStatSnapshot>,
) -> bool {
    let Some(tstat) = live_tid_stat else {
        return false;
    };
    state.thread_start_ticks == 0 || tstat.start_ticks == state.thread_start_ticks
}

/// Evaluates and executes compare-before-restore ownership rules for tracked TIDs:
/// - `Ok(None)` or `start_ticks` mismatch -> `Exited` (retire, no write).
/// - Identity read error or current `uclamp.min` read error -> `UnverifiedIdentity` (retain, no write).
/// - `current == orig_min` -> `Restored` (retire, no write).
/// - `current == last_min` -> write `orig_min` + verify readback (`Restored` / `Exited` / `TransientIoError`).
/// - `current` differs from both `orig_min` and `last_min` -> `ExternalOverride` (relinquish, no write).
/// Never clears unresolved entries from `tracked_tids`.
#[must_use]
pub fn restore_task_uclamp_tracked_with_ops<FStat, FGet, FSet>(
    tracked_tids: &mut TrackedTidMap,
    mut read_stat: FStat,
    mut get_uclamp: FGet,
    mut set_uclamp: FSet,
) -> TaskRestoreSummary
where
    FStat: FnMut(u32, i32) -> Result<Option<ProcStatSnapshot>, String>,
    FGet: FnMut(i32) -> Result<(u32, u32), i32>,
    FSet: FnMut(i32, u32) -> Result<(), i32>,
{
    const ESRCH: i32 = 3;
    let mut summary = TaskRestoreSummary::default();
    if tracked_tids.is_empty() {
        return summary;
    }

    let tids: Vec<i32> = tracked_tids.keys().copied().collect();
    let mut to_retire: Vec<i32> = Vec::new();

    for tid in tids {
        let Some(state) = tracked_tids.get(&tid).cloned() else {
            continue;
        };

        // 1. Verify identity via PID/TID + start_ticks
        let live_stat = match read_stat(state.pid, tid) {
            Ok(Some(s)) => s,
            Ok(None) => {
                summary.exited += 1;
                to_retire.push(tid);
                continue;
            }
            Err(e) => {
                summary.unresolved_unverified += 1;
                summary
                    .errors
                    .push(format!("tid {} ({}) unverified identity: {}", tid, state.comm, e));
                continue;
            }
        };
        if state.thread_start_ticks != 0 && live_stat.start_ticks != state.thread_start_ticks {
            summary.exited += 1;
            to_retire.push(tid);
            continue;
        }

        // 2. Read current uclamp.min before deciding whether to write
        let current_min = match get_uclamp(tid) {
            Ok((min_v, _)) => min_v,
            Err(ESRCH) => {
                summary.exited += 1;
                to_retire.push(tid);
                continue;
            }
            Err(errno) => {
                summary.unresolved_unverified += 1;
                summary.errors.push(format!(
                    "tid {} ({}) unverified current uclamp (errno={})",
                    tid, state.comm, errno
                ));
                continue;
            }
        };

        if current_min == state.orig_min {
            summary.restored += 1;
            to_retire.push(tid);
            continue;
        }

        if current_min != state.last_min {
            // External owner modified target; relinquish cleanly without overwriting.
            summary.relinquished_external += 1;
            to_retire.push(tid);
            continue;
        }

        // 3. current == last_applied: write orig_min and verify readback.
        match set_uclamp(tid, state.orig_min) {
            Ok(()) => match get_uclamp(tid) {
                Ok((post_min, _)) if post_min == state.orig_min => {
                    summary.restored += 1;
                    to_retire.push(tid);
                }
                Err(ESRCH) => {
                    summary.exited += 1;
                    to_retire.push(tid);
                }
                Ok((post_min, _)) => {
                    summary.unresolved_transient += 1;
                    summary.errors.push(format!(
                        "tid {} ({}) restore readback mismatch (expected={}, live={})",
                        tid, state.comm, state.orig_min, post_min
                    ));
                }
                Err(errno) => {
                    summary.unresolved_transient += 1;
                    summary.errors.push(format!(
                        "tid {} ({}) restore readback failed (errno={})",
                        tid, state.comm, errno
                    ));
                }
            },
            Err(ESRCH) => {
                summary.exited += 1;
                to_retire.push(tid);
            }
            Err(errno) => {
                summary.unresolved_transient += 1;
                summary.errors.push(format!(
                    "tid {} ({}) restore sched_setattr failed (errno={})",
                    tid, state.comm, errno
                ));
            }
        }
    }

    for tid in to_retire {
        tracked_tids.remove(&tid);
    }
    summary
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[must_use]
pub fn restore_task_uclamp_tracked(tracked_tids: &mut TrackedTidMap) -> TaskRestoreSummary {
    restore_task_uclamp_tracked_with_ops(
        tracked_tids,
        |pid, tid| read_proc_stat_result(&format!("/proc/{}/task/{}/stat", pid, tid)),
        get_tid_uclamp,
        set_tid_uclamp_min_only,
    )
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn restore_task_uclamp_tids(tids: &[i32]) -> usize {
    let mut restored = 0;
    for &tid in tids {
        if Path::new(&format!("/proc/{}", tid)).exists() && set_tid_uclamp_min_only(tid, 0).is_ok()
        {
            restored += 1;
        }
    }
    restored
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn apply_task_uclamp(
    pid: u32,
    critical_thread_prefixes: &[String],
    uclamp_min: u32,
    uclamp_max: u32,
) -> usize {
    let mut sink = TrackedTidMap::new();
    apply_task_uclamp_tracked(
        pid,
        critical_thread_prefixes,
        uclamp_min,
        uclamp_max,
        &mut sink,
    )
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn find_related_game_pids(primary_pid: u32) -> Vec<u32> {
    vec![primary_pid]
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn find_all_package_pids(_package: &str, primary_pid: u32) -> HashSet<u32> {
    let mut set = HashSet::new();
    if primary_pid > 0 {
        set.insert(primary_pid);
    }
    set
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn apply_task_uclamp_cached(
    _primary_pid: u32,
    _now_ms: u64,
    _critical_thread_prefixes: &[String],
    _rules: &ThreadClassificationConfig,
    _uclamp_min: u32,
    _cache: &mut CachedGameTids,
    _tracked_tids: &mut TrackedTidMap,
) -> TaskUclampOutcome {
    TaskUclampOutcome::default()
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
#[allow(clippy::too_many_arguments)]
pub fn apply_task_uclamp_cached_with_caps(
    _primary_pid: u32,
    _now_ms: u64,
    _critical_thread_prefixes: &[String],
    _rules: &ThreadClassificationConfig,
    _uclamp_min: u32,
    _tier2_uclamp_cap: Option<u32>,
    _tier3_uclamp_cap: Option<u32>,
    _cache: &mut CachedGameTids,
    _tracked_tids: &mut TrackedTidMap,
) -> TaskUclampOutcome {
    TaskUclampOutcome::default()
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn apply_task_uclamp_for_pids_detailed(
    _pids: &[u32],
    _critical_thread_prefixes: &[String],
    _uclamp_min: u32,
    _uclamp_max: u32,
    _tracked_tids: &mut TrackedTidMap,
) -> TaskUclampOutcome {
    TaskUclampOutcome::default()
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn apply_task_uclamp_for_pids(
    _pids: &[u32],
    _critical_thread_prefixes: &[String],
    _uclamp_min: u32,
    _uclamp_max: u32,
    _tracked_tids: &mut TrackedTidMap,
) -> usize {
    0
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn apply_task_uclamp_tracked(
    _pid: u32,
    _critical_thread_prefixes: &[String],
    _uclamp_min: u32,
    _uclamp_max: u32,
    _tracked_tids: &mut TrackedTidMap,
) -> usize {
    0
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
#[must_use]
pub fn restore_task_uclamp_tracked(_tracked_tids: &mut TrackedTidMap) -> TaskRestoreSummary {
    TaskRestoreSummary::default()
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn restore_task_uclamp_tids(_tids: &[i32]) -> usize {
    0
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn apply_task_uclamp(
    _pid: u32,
    _critical_thread_prefixes: &[String],
    _uclamp_min: u32,
    _uclamp_max: u32,
) -> usize {
    0
}

pub fn apply_top_app_cgroup_uclamp(
    guard: &mut SysfsSnapshotGuard,
    uclamp_min: u32,
    latency_sensitive: bool,
) -> Result<(), String> {
    let min_pct = format!("{:.2}", (uclamp_min.min(1024) as f64 / 1024.0) * 100.0);
    let lat = if latency_sensitive { "1" } else { "0" };

    let min_path = "/dev/cpuctl/top-app/cpu.uclamp.min";
    if Path::new(min_path).exists() {
        guard.write_with_backup(min_path, &min_pct)?;
    }
    let lat_path = "/dev/cpuctl/top-app/cpu.uclamp.latency_sensitive";
    if Path::new(lat_path).exists() {
        guard.write_with_backup(lat_path, lat)?;
    }
    Ok(())
}
