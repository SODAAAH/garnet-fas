use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

pub const PRELOAD_BATCH_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB
pub const PRELOAD_HARD_CAP_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB
pub const PRELOAD_MIN_MEM_AVAILABLE_MIB: u64 = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreloadPlan {
    pub allowed: bool,
    pub max_bytes: u64,
    pub abort_reason: Option<String>,
}

/// Parses `MemAvailable` in MiB from `/proc/meminfo` text.
pub fn parse_mem_available_mib(meminfo: &str) -> u64 {
    meminfo
        .lines()
        .find_map(|line| {
            let rest = line.strip_prefix("MemAvailable:")?;
            let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            Some(kb / 1024)
        })
        .unwrap_or(0)
}

pub fn read_mem_available_mib() -> u64 {
    fs::read_to_string("/proc/meminfo")
        .map(|raw| parse_mem_available_mib(&raw))
        .unwrap_or(0)
}

/// Discovers readable APK and OBB asset files for a sanitized package name.
pub fn discover_game_preload_files(package: &str) -> Vec<PathBuf> {
    let Ok(pkg) = crate::macro_orch::per_app::sanitize_package_name(package) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    if let Ok(out) = Command::new("pm").args(["path", pkg]).output() {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                if let Some(path_s) = line.trim().strip_prefix("package:") {
                    let p = PathBuf::from(path_s.trim());
                    if p.is_file() {
                        files.push(p);
                    }
                }
            }
        }
    }
    let obb_dir = Path::new("/sdcard/Android/obb").join(pkg);
    if let Ok(entries) = fs::read_dir(&obb_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("obb")) {
                files.push(p);
            }
        }
    }
    // Prioritize largest APK/OBB assets first within the 256 MiB / 15% cap.
    files.sort_by_key(|p| std::cmp::Reverse(fs::metadata(p).map(|m| m.len()).unwrap_or(0)));
    files
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn posix_fadvise_willneed(file: &fs::File, offset: u64, len: u64) -> bool {
    use std::os::unix::io::AsRawFd;
    const POSIX_FADV_WILLNEED: i32 = 3;
    extern "C" {
        fn posix_fadvise(fd: i32, offset: i64, len: i64, advice: i32) -> i32;
    }
    let Ok(off) = i64::try_from(offset) else {
        return false;
    };
    let Ok(l) = i64::try_from(len) else {
        return false;
    };
    unsafe { posix_fadvise(file.as_raw_fd(), off, l, POSIX_FADV_WILLNEED) == 0 }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn posix_fadvise_willneed(_file: &fs::File, _offset: u64, _len: u64) -> bool {
    false
}

/// Cancellable background handle for advisory page-cache game preloading.
/// Reports `advised_mib` (never claims guaranteed resident RAM).
pub struct PreloadHandle {
    pub package: String,
    cancel: Arc<AtomicBool>,
    advised_mib: Arc<AtomicU64>,
    finished: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl PreloadHandle {
    pub fn start(package: String) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let advised_mib = Arc::new(AtomicU64::new(0));
        let finished = Arc::new(AtomicBool::new(false));

        let c_flag = Arc::clone(&cancel);
        let a_counter = Arc::clone(&advised_mib);
        let f_flag = Arc::clone(&finished);
        let pkg_clone = package.clone();

        let join = thread::spawn(move || {
            let start_mem = read_mem_available_mib();
            let plan = compute_preload_budget(start_mem);
            if plan.allowed {
                let mut remaining = plan.max_bytes;
                let mut total_advised_bytes = 0u64;
                for path in discover_game_preload_files(&pkg_clone) {
                    if remaining == 0 || c_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(file) = fs::File::open(&path) else {
                        continue;
                    };
                    let Ok(meta) = file.metadata() else {
                        continue;
                    };
                    let file_len = meta.len().min(remaining);
                    if file_len == 0 {
                        continue;
                    }
                    let (mib, abort) = run_advisory_preload_batches(
                        file_len,
                        read_mem_available_mib,
                        |off, len| posix_fadvise_willneed(&file, off, len),
                        || c_flag.load(Ordering::Relaxed),
                    );
                    total_advised_bytes = total_advised_bytes.saturating_add(mib * 1024 * 1024);
                    remaining = remaining.saturating_sub(mib * 1024 * 1024);
                    a_counter.store(total_advised_bytes / (1024 * 1024), Ordering::Relaxed);
                    if abort.is_some() {
                        break;
                    }
                }
            }
            f_flag.store(true, Ordering::Release);
        });

        Self {
            package,
            cancel,
            advised_mib,
            finished,
            join: Some(join),
        }
    }

    pub fn advised_mib(&self) -> u64 {
        self.advised_mib.load(Ordering::Relaxed)
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for PreloadHandle {
    fn drop(&mut self) {
        self.cancel();
    }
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
