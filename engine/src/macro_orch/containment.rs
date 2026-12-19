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
