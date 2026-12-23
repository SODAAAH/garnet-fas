use crate::journal::{JournalKind, JournalManager};
use crate::types::CgroupVersion;

/// Computes proportional Background CPU Contention Management target strictly enforcing
/// `target < current` (never increases a lower existing value via any fixed floor).
/// - cgroup v1 (`cpu.shares`): `controller_min = 2`
/// - cgroup v2 (`cpu.weight`): `controller_min = 1`, range `1..=10000`
pub fn compute_proportional_bg_target(version: CgroupVersion, current: u64) -> Option<u64> {
    let controller_min = match version {
        CgroupVersion::V1 => 2,
        CgroupVersion::V2 => 1,
        CgroupVersion::Unknown => return None,
    };
    let clamped_cur = match version {
        CgroupVersion::V2 => current.min(10_000),
        _ => current,
    };
    if clamped_cur <= controller_min {
        return None;
    }
    let target = ((clamped_cur * 50) / 100).max(controller_min);
    if target < clamped_cur {
        Some(target)
    } else {
        None
    }
}

/// Applies proportional Background CPU Contention Management via the 7-step two-phase journal.
/// Skips silently (returns `Ok(false)`) when `target >= current`.
pub fn apply_bg_contention_with_ops<FRead, FWrite>(
    journal: &mut JournalManager,
    path: &str,
    version: CgroupVersion,
    mut read_fn: FRead,
    write_fn: FWrite,
) -> Result<bool, String>
where
    FRead: FnMut() -> Result<String, String>,
    FWrite: FnMut(&str) -> Result<(), String>,
{
    let cur_str = read_fn()?;
    let cur_val = cur_str
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("Invalid cgroup weight/shares '{}' on {}", cur_str, path))?;
    let Some(target) = compute_proportional_bg_target(version, cur_val) else {
        return Ok(false);
    };
    let target_s = target.to_string();
    journal.write_controlled_with_ops(
        path,
        JournalKind::EphemeralSysfs,
        &target_s,
        None,
        read_fn,
        write_fn,
    )?;
    Ok(true)
}

/// Checks whether a thread scheduling policy is eligible for Tier 1 nice/ioprio tuning
/// (`SCHED_OTHER = 0` only; strictly skips `SCHED_FIFO = 1`, `SCHED_RR = 2`, etc.).
pub fn is_sched_other_policy(policy: u32) -> bool {
    policy == 0
}

pub const TIER1_TARGET_NICE: i32 = -6;
pub const IOPRIO_CLASS_NONE: i32 = 0;
pub const IOPRIO_CLASS_BE: i32 = 2;
pub const IOPRIO_CLASS_SHIFT: i32 = 13;
pub const IOPRIO_PRIO_BE_0: i32 = IOPRIO_CLASS_BE << IOPRIO_CLASS_SHIFT; // class=BE (2), data=0

/// Normalizes captured `ioprio` values before passing to `SYS_IOPRIO_SET`.
/// Linux 5.10 returns `IOPRIO_CLASS_NONE | IOPRIO_NORM` (`4`) for threads with no explicit
/// I/O priority, which `ioprio_set` rejects with `EINVAL`; passing `0` resets to default.
/// Explicit classes (e.g., `BE/0 = 16384`, `BE/4 = 16388`) are preserved unchanged.
pub fn normalize_ioprio_for_set(ioprio: i32) -> i32 {
    if (ioprio >> IOPRIO_CLASS_SHIFT) == IOPRIO_CLASS_NONE {
        0
    } else {
        ioprio
    }
}

/// Canonicalizes `ioprio` for read-back equality so class `NONE` values (`0`, `4`) compare
/// equivalent without altering explicit classes.
pub fn canonical_ioprio(ioprio: i32) -> i32 {
    normalize_ioprio_for_set(ioprio)
}

pub fn ioprio_matches(actual: i32, expected: i32) -> bool {
    canonical_ioprio(actual) == canonical_ioprio(expected)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ThreadPrioritySnapshot {
    pub pid: u32,
    pub tid: i32,
    pub proc_start_ticks: u64,
    pub tid_start_ticks: u64,
    pub orig_nice: i32,
    pub orig_ioprio: i32,
}

/// Applies Tier 1 `SCHED_OTHER` nice (`-6`) and I/O priority (`BE/0`) once per thread,
/// recording the exact original `(nice, ioprio)` and `(proc_start_ticks, tid_start_ticks)` in
/// the journal (keyed by `thread_prio:<tid>`). Skips any non-`SCHED_OTHER` (`FIFO`/`RR`) thread.
#[allow(clippy::too_many_arguments)]
pub fn apply_tier1_priority_with_ops<FGet, FSet>(
    journal: &mut JournalManager,
    pid: u32,
    tid: i32,
    policy: u32,
    proc_start_ticks: u64,
    tid_start_ticks: u64,
    mut get_nice_ioprio: FGet,
    mut set_nice_ioprio: FSet,
) -> Result<Option<ThreadPrioritySnapshot>, String>
where
    FGet: FnMut(i32) -> Result<(i32, i32), String>,
    FSet: FnMut(i32, i32, i32) -> Result<(), String>,
{
    if !is_sched_other_policy(policy) {
        return Ok(None);
    }
    let (orig_nice, orig_ioprio) = get_nice_ioprio(tid)?;
    let snap = ThreadPrioritySnapshot {
        pid,
        tid,
        proc_start_ticks,
        tid_start_ticks,
        orig_nice,
        orig_ioprio,
    };
    let key = format!("thread_prio:{}", tid);
    let target_str = format!("{}:{}", TIER1_TARGET_NICE, IOPRIO_PRIO_BE_0);
    let ident = crate::journal::ThreadIdentity {
        pid,
        tid,
        proc_start_ticks,
        tid_start_ticks,
    };
    journal.write_controlled_with_ops(
        &key,
        JournalKind::EphemeralThread,
        &target_str,
        Some(ident),
        || {
            let (n, io) = get_nice_ioprio(tid)?;
            Ok(format!("{}:{}", n, io))
        },
        |v| {
            let (n_s, io_s) = v
                .split_once(':')
                .ok_or_else(|| format!("Invalid nice:ioprio '{}'", v))?;
            let n = n_s
                .parse::<i32>()
                .map_err(|_| format!("Invalid nice '{}'", n_s))?;
            let io = io_s
                .parse::<i32>()
                .map_err(|_| format!("Invalid ioprio '{}'", io_s))?;
            set_nice_ioprio(tid, n, io)
        },
    )?;
    Ok(Some(snap))
}

/// Restores a snapshotted thread's original `(nice, ioprio)` ONLY after verifying
/// both `proc_start_ticks` and `tid_start_ticks` match (guards against PID/TID reuse).
/// Normalizes class `NONE` (`0` / `4`) to `0` for `SYS_IOPRIO_SET` while preserving explicit classes.
pub fn restore_tier1_priority_with_ops<FVerify, FSet>(
    journal: &mut JournalManager,
    snap: &ThreadPrioritySnapshot,
    mut verify_ticks: FVerify,
    mut set_nice_ioprio: FSet,
) -> Result<bool, String>
where
    FVerify: FnMut(u32, i32, u64, u64) -> bool,
    FSet: FnMut(i32, i32, i32) -> Result<(), String>,
{
    let key = format!("thread_prio:{}", snap.tid);
    if !verify_ticks(
        snap.pid,
        snap.tid,
        snap.proc_start_ticks,
        snap.tid_start_ticks,
    ) {
        journal.retire_ephemeral_entry(&key);
        return Ok(false);
    }
    let set_ioprio = normalize_ioprio_for_set(snap.orig_ioprio);
    set_nice_ioprio(snap.tid, snap.orig_nice, set_ioprio)?;
    journal.mark_entry_restored(&key);
    Ok(true)
}

fn is_exact_esrch_message(msg: &str) -> bool {
    if msg.contains("ESRCH") {
        return true;
    }
    let mut rest = msg;
    while let Some(idx) = rest.find("errno=") {
        let after = &rest[idx + "errno=".len()..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits == "3" {
            return true;
        }
        rest = after;
    }
    false
}

/// Restores a snapshotted thread's original `(nice, ioprio)` with canonical read-back verification
/// and transactional partial-restore handling:
/// - Skips writes and retires the stale entry when thread identity mismatches (dead/reused TID).
/// - Normalizes class `NONE` (`{0, 4}`) to `0` for `SYS_IOPRIO_SET` and canonicalizes read-back.
/// - On write or read-back failure, records actual live state in `OwnershipState::RestorePending`
///   and returns `Err` so the caller retains the snapshot for safe retry.
pub fn restore_tier1_priority_checked_with_ops<FVerify, FGet, FSet>(
    journal: &mut JournalManager,
    snap: &ThreadPrioritySnapshot,
    mut verify_ticks: FVerify,
    mut get_nice_ioprio: FGet,
    mut set_nice_ioprio: FSet,
) -> Result<bool, String>
where
    FVerify: FnMut(u32, i32, u64, u64) -> bool,
    FGet: FnMut(i32) -> Result<(i32, i32), String>,
    FSet: FnMut(i32, i32, i32) -> Result<(), String>,
{
    let key = format!("thread_prio:{}", snap.tid);
    if !verify_ticks(
        snap.pid,
        snap.tid,
        snap.proc_start_ticks,
        snap.tid_start_ticks,
    ) {
        journal.retire_ephemeral_entry(&key);
        return Ok(false);
    }
    let set_ioprio = normalize_ioprio_for_set(snap.orig_ioprio);
    if let Err(err) = set_nice_ioprio(snap.tid, snap.orig_nice, set_ioprio) {
        if is_exact_esrch_message(&err) {
            journal.retire_ephemeral_entry(&key);
            return Ok(false);
        }
        let live = get_nice_ioprio(snap.tid)
            .ok()
            .map(|(n, io)| format!("{}:{}", n, io));
        journal.record_partial_restore(&key, live.as_deref());
        return Err(err);
    }
    match get_nice_ioprio(snap.tid) {
        Ok((live_nice, live_io)) => {
            if live_nice == snap.orig_nice && ioprio_matches(live_io, snap.orig_ioprio) {
                journal.mark_entry_restored(&key);
                Ok(true)
            } else {
                let live_str = format!("{}:{}", live_nice, live_io);
                journal.record_partial_restore(&key, Some(&live_str));
                Err(format!(
                    "thread_prio:{} read-back mismatch (expected '{}:{}', live '{}')",
                    snap.tid,
                    snap.orig_nice,
                    canonical_ioprio(snap.orig_ioprio),
                    live_str
                ))
            }
        }
        Err(e) => {
            if is_exact_esrch_message(&e) {
                journal.retire_ephemeral_entry(&key);
                return Ok(false);
            }
            journal.record_partial_restore(&key, None);
            Err(format!("thread_prio:{} read-back failed: {}", snap.tid, e))
        }
    }
}

pub const ESRCH_ERRNO: i32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PriorityOpError {
    Esrch(i32),
    Other(String),
}

impl std::fmt::Display for PriorityOpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PriorityOpError::Esrch(tid) => write!(f, "ESRCH: thread {} exited", tid),
            PriorityOpError::Other(msg) => write!(f, "{}", msg),
        }
    }
}

/// Evaluates POSIX `getpriority(PRIO_PROCESS, tid)` after caller cleared `errno = 0`.
/// Legitimate `nice == -1` with `errno == 0` succeeds; `errno == ESRCH` retires stale TID.
pub fn parse_getpriority_result(tid: i32, nice: i32, errno: i32) -> Result<i32, PriorityOpError> {
    if nice == -1 && errno != 0 {
        if errno == ESRCH_ERRNO {
            Err(PriorityOpError::Esrch(tid))
        } else {
            Err(PriorityOpError::Other(format!(
                "getpriority({}) errno={}",
                tid, errno
            )))
        }
    } else {
        Ok(nice)
    }
}

/// Evaluates POSIX `setpriority(PRIO_PROCESS, tid, nice)` return code + errno.
pub fn parse_setpriority_result(
    tid: i32,
    nice: i32,
    rc: i32,
    errno: i32,
) -> Result<(), PriorityOpError> {
    if rc == 0 {
        Ok(())
    } else if errno == ESRCH_ERRNO {
        Err(PriorityOpError::Esrch(tid))
    } else {
        Err(PriorityOpError::Other(format!(
            "setpriority({}, {}) errno={}",
            tid, nice, errno
        )))
    }
}

/// Restores a snapshotted thread's original `(nice, ioprio)` with explicit typed `ESRCH` handling:
/// - `ESRCH` (`errno=3`) from either `getpriority` or `setpriority` retires the stale TID cleanly
///   (`Ok(false)`) without emitting error logs.
/// - Non-`ESRCH` errors propagate explicitly as `Err` and retain `RestorePending` for retry.
pub fn restore_tier1_priority_with_typed_ops<FVerify, FGet, FSet>(
    journal: &mut JournalManager,
    snap: &ThreadPrioritySnapshot,
    mut verify_ticks: FVerify,
    mut get_nice_ioprio: FGet,
    mut set_nice_ioprio: FSet,
) -> Result<bool, String>
where
    FVerify: FnMut(u32, i32, u64, u64) -> bool,
    FGet: FnMut(i32) -> Result<(i32, i32), PriorityOpError>,
    FSet: FnMut(i32, i32, i32) -> Result<(), PriorityOpError>,
{
    let key = format!("thread_prio:{}", snap.tid);
    if !verify_ticks(
        snap.pid,
        snap.tid,
        snap.proc_start_ticks,
        snap.tid_start_ticks,
    ) {
        journal.retire_ephemeral_entry(&key);
        return Ok(false);
    }
    let set_ioprio = normalize_ioprio_for_set(snap.orig_ioprio);
    match set_nice_ioprio(snap.tid, snap.orig_nice, set_ioprio) {
        Ok(()) => {}
        Err(PriorityOpError::Esrch(_)) => {
            journal.retire_ephemeral_entry(&key);
            return Ok(false);
        }
        Err(PriorityOpError::Other(err)) => {
            let live = get_nice_ioprio(snap.tid)
                .ok()
                .map(|(n, io)| format!("{}:{}", n, io));
            journal.record_partial_restore(&key, live.as_deref());
            return Err(err);
        }
    }
    match get_nice_ioprio(snap.tid) {
        Ok((live_nice, live_io)) => {
            if live_nice == snap.orig_nice && ioprio_matches(live_io, snap.orig_ioprio) {
                journal.mark_entry_restored(&key);
                Ok(true)
            } else {
                let live_str = format!("{}:{}", live_nice, live_io);
                journal.record_partial_restore(&key, Some(&live_str));
                Err(format!(
                    "thread_prio:{} read-back mismatch (expected '{}:{}', live '{}')",
                    snap.tid,
                    snap.orig_nice,
                    canonical_ioprio(snap.orig_ioprio),
                    live_str
                ))
            }
        }
        Err(PriorityOpError::Esrch(_)) => {
            journal.retire_ephemeral_entry(&key);
            Ok(false)
        }
        Err(PriorityOpError::Other(e)) => {
            journal.record_partial_restore(&key, None);
            Err(format!("thread_prio:{} read-back failed: {}", snap.tid, e))
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn get_real_nice_ioprio_typed(tid: i32) -> Result<(i32, i32), PriorityOpError> {
    const PRIO_PROCESS: i32 = 0;
    extern "C" {
        fn getpriority(which: i32, who: u32) -> i32;
        fn __errno() -> *mut i32;
    }
    unsafe {
        let ep = __errno();
        if !ep.is_null() {
            *ep = 0;
        }
        let nice = getpriority(PRIO_PROCESS, tid as u32);
        let err = if !ep.is_null() { *ep } else { 0 };
        let nice = parse_getpriority_result(tid, nice, err)?;
        let ioprio = get_real_ioprio(tid).map_err(PriorityOpError::Other)?;
        Ok((nice, ioprio))
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn get_real_nice_ioprio(tid: i32) -> Result<(i32, i32), String> {
    get_real_nice_ioprio_typed(tid).map_err(|e| e.to_string())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn set_real_nice_ioprio_typed(tid: i32, nice: i32, ioprio: i32) -> Result<(), PriorityOpError> {
    const PRIO_PROCESS: i32 = 0;
    extern "C" {
        fn setpriority(which: i32, who: u32, prio: i32) -> i32;
        fn __errno() -> *mut i32;
    }
    unsafe {
        let ep = __errno();
        if !ep.is_null() {
            *ep = 0;
        }
        let rc = setpriority(PRIO_PROCESS, tid as u32, nice);
        let err = if !ep.is_null() { *ep } else { 0 };
        parse_setpriority_result(tid, nice, rc, err)?;
    }
    set_real_ioprio(tid, ioprio).map_err(PriorityOpError::Other)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn set_real_nice_ioprio(tid: i32, nice: i32, ioprio: i32) -> Result<(), String> {
    set_real_nice_ioprio_typed(tid, nice, ioprio).map_err(|e| e.to_string())
}

#[cfg(target_arch = "aarch64")]
fn get_real_ioprio(tid: i32) -> Result<i32, String> {
    const SYS_IOPRIO_GET: i64 = 31;
    const IOPRIO_WHO_PROCESS: i64 = 1;
    extern "C" {
        fn syscall(num: i64, ...) -> i64;
    }
    let rc = unsafe { syscall(SYS_IOPRIO_GET, IOPRIO_WHO_PROCESS, tid as i64) };
    if rc < 0 {
        Err(format!(
            "ioprio_get({}) failed: {}",
            tid,
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(rc as i32)
    }
}

#[cfg(target_arch = "aarch64")]
fn set_real_ioprio(tid: i32, ioprio: i32) -> Result<(), String> {
    const SYS_IOPRIO_SET: i64 = 30;
    const IOPRIO_WHO_PROCESS: i64 = 1;
    extern "C" {
        fn syscall(num: i64, ...) -> i64;
    }
    let normalized = normalize_ioprio_for_set(ioprio);
    let rc = unsafe {
        syscall(
            SYS_IOPRIO_SET,
            IOPRIO_WHO_PROCESS,
            tid as i64,
            normalized as i64,
        )
    };
    if rc < 0 {
        Err(format!(
            "ioprio_set({}, {}) failed: {}",
            tid,
            normalized,
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(())
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(target_arch = "aarch64")
))]
fn get_real_ioprio(_tid: i32) -> Result<i32, String> {
    Ok(IOPRIO_PRIO_BE_0)
}

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(target_arch = "aarch64")
))]
fn set_real_ioprio(_tid: i32, _ioprio: i32) -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn get_real_nice_ioprio(_tid: i32) -> Result<(i32, i32), String> {
    Err("nice/ioprio unsupported on non-linux host".to_string())
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn set_real_nice_ioprio(_tid: i32, _nice: i32, _ioprio: i32) -> Result<(), String> {
    Err("nice/ioprio unsupported on non-linux host".to_string())
}
