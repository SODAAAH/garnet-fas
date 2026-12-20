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
pub const IOPRIO_CLASS_BE: i32 = 2;
pub const IOPRIO_PRIO_BE_0: i32 = IOPRIO_CLASS_BE << 13; // class=BE (2), data=0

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

/// Restores a snapshotted thread's exact original `(nice, ioprio)` ONLY after verifying
/// both `proc_start_ticks` and `tid_start_ticks` match (guards against PID/TID reuse).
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
        journal.mark_external_override(&key);
        return Ok(false);
    }
    set_nice_ioprio(snap.tid, snap.orig_nice, snap.orig_ioprio)?;
    let orig_str = format!("{}:{}", snap.orig_nice, snap.orig_ioprio);
    let _ = journal.restore_entry_with_ops(&key, |_, _| Ok(orig_str.clone()), |_, _, _| Ok(()));
    Ok(true)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn get_real_nice_ioprio(tid: i32) -> Result<(i32, i32), String> {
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
        if nice == -1 && err != 0 {
            return Err(format!("getpriority({}) errno={}", tid, err));
        }
        let ioprio = get_real_ioprio(tid)?;
        Ok((nice, ioprio))
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn set_real_nice_ioprio(tid: i32, nice: i32, ioprio: i32) -> Result<(), String> {
    const PRIO_PROCESS: i32 = 0;
    extern "C" {
        fn setpriority(which: i32, who: u32, prio: i32) -> i32;
    }
    let rc = unsafe { setpriority(PRIO_PROCESS, tid as u32, nice) };
    if rc != 0 {
        return Err(format!(
            "setpriority({}, {}) failed: {}",
            tid,
            nice,
            std::io::Error::last_os_error()
        ));
    }
    set_real_ioprio(tid, ioprio)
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
    let rc = unsafe {
        syscall(
            SYS_IOPRIO_SET,
            IOPRIO_WHO_PROCESS,
            tid as i64,
            ioprio as i64,
        )
    };
    if rc < 0 {
        Err(format!(
            "ioprio_set({}, {}) failed: {}",
            tid,
            ioprio,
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
