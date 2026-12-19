pub const PRELOAD_BATCH_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB
pub const PRELOAD_HARD_CAP_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB
pub const PRELOAD_MIN_MEM_AVAILABLE_MIB: u64 = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreloadPlan {
    pub allowed: bool,
    pub max_bytes: u64,
    pub abort_reason: Option<String>,
}

/// Computes the safe advisory page-cache preload budget:
/// `min(256 MiB, 15% of MemAvailable)`, aborting if `MemAvailable < 1024 MiB`.
pub fn compute_preload_budget(mem_available_mib: u64) -> PreloadPlan {
    if mem_available_mib < PRELOAD_MIN_MEM_AVAILABLE_MIB {
        return PreloadPlan {
            allowed: false,
            max_bytes: 0,
            abort_reason: Some(format!(
                "MemAvailable {} MiB < {} MiB safety floor",
                mem_available_mib, PRELOAD_MIN_MEM_AVAILABLE_MIB
            )),
        };
    }
    let fifteen_pct_bytes = (mem_available_mib * 1024 * 1024 * 15) / 100;
    PreloadPlan {
        allowed: true,
        max_bytes: PRELOAD_HARD_CAP_BYTES.min(fifteen_pct_bytes),
        abort_reason: None,
    }
}

/// Checks mid-preload pressure abort: returns true if memory dropped `>= 15%` or below `1024 MiB`.
pub fn should_abort_preload(start_mem_mib: u64, cur_mem_mib: u64) -> bool {
    if cur_mem_mib < PRELOAD_MIN_MEM_AVAILABLE_MIB {
        return true;
    }
    if start_mem_mib == 0 {
        return true;
    }
    let drop_pct = (start_mem_mib.saturating_sub(cur_mem_mib) * 100) / start_mem_mib;
    drop_pct >= 15
}

/// Runs advisory preload batches via `advise_fn(offset, len)`, returning `advised_mib`
/// (distinct from guaranteed resident memory).
pub fn run_advisory_preload_batches<FMem, FAdvise, FAbort>(
    file_size_bytes: u64,
    mut read_mem_mib: FMem,
    mut advise_fn: FAdvise,
    mut game_exited: FAbort,
) -> (u64, Option<String>)
where
    FMem: FnMut() -> u64,
    FAdvise: FnMut(u64, u64) -> bool,
    FAbort: FnMut() -> bool,
{
    let start_mem = read_mem_mib();
    let plan = compute_preload_budget(start_mem);
    if !plan.allowed {
        return (0, plan.abort_reason);
    }
    let target_total = file_size_bytes.min(plan.max_bytes);
    let mut offset = 0u64;
    let mut advised = 0u64;
    while offset < target_total {
        if game_exited() {
            return (
                advised / (1024 * 1024),
                Some("aborted: game left foreground".to_string()),
            );
        }
        let cur_mem = read_mem_mib();
        if should_abort_preload(start_mem, cur_mem) {
            return (
                advised / (1024 * 1024),
                Some(format!(
                    "aborted: memory pressure (start={} MiB, cur={} MiB)",
                    start_mem, cur_mem
                )),
            );
        }
        let chunk = (target_total - offset).min(PRELOAD_BATCH_BYTES);
        if !advise_fn(offset, chunk) {
            return (
                advised / (1024 * 1024),
                Some("aborted: posix_fadvise failed".to_string()),
            );
        }
        advised += chunk;
        offset += chunk;
    }
    (advised / (1024 * 1024), None)
}
