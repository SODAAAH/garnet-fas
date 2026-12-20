use crate::journal::{JournalKind, JournalManager};
use crate::types::CpuPolicyInfo;
use std::fs;
use std::path::Path;

/// Discovers real writable `/sys/block/sd*/queue/read_ahead_kb` paths (skipping virtual devices).
/// Never touches `iostats`.
pub fn discover_ufs_read_ahead_paths_from(block_root: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(block_root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("sd") {
            continue;
        }
        let dev_link = entry.path().join("device");
        if !dev_link.exists() {
            continue;
        }
        let ra_path = entry.path().join("queue/read_ahead_kb");
        if ra_path.is_file() && fs::metadata(&ra_path).is_ok_and(|m| !m.permissions().readonly()) {
            out.push(ra_path.to_string_lossy().to_string());
        }
    }
    out.sort();
    out
}

pub fn discover_ufs_read_ahead_paths() -> Vec<String> {
    discover_ufs_read_ahead_paths_from(Path::new("/sys/block"))
}

/// Strict allowlist of writable Qualcomm WALT tunables managed by Garnet FAS.
/// No other discovered `walt/*` node is ever written.
pub const ALLOWED_WALT_KEYS: &[&str] = &[
    "up_rate_limit_us",
    "down_rate_limit_us",
    "hispeed_load",
    "hispeed_freq",
    "pl",
];

/// Applies a probed WALT tunable strictly on policies confirmed to run governor `walt`,
/// journaled via the 7-step two-phase protocol.
pub fn apply_walt_tunable_with_ops<FRead, FWrite>(
    journal: &mut JournalManager,
    policy: &CpuPolicyInfo,
    tunable_name: &str,
    target_value: &str,
    read_fn: FRead,
    write_fn: FWrite,
) -> Result<(), String>
where
    FRead: FnMut() -> Result<String, String>,
    FWrite: FnMut(&str) -> Result<(), String>,
{
    if !ALLOWED_WALT_KEYS.contains(&tunable_name) {
        return Err(format!(
            "Refusing non-allowlisted WALT tunable '{}'",
            tunable_name
        ));
    }
    if policy.governor != "walt" {
        return Err(format!(
            "Policy {} governor is '{}' (not walt)",
            policy.name, policy.governor
        ));
    }
    if !policy.walt_tunables.iter().any(|t| t == tunable_name) {
        return Err(format!(
            "Tunable '{}' not discovered/writable on {}",
            tunable_name, policy.name
        ));
    }
    let key = format!(
        "/sys/devices/system/cpu/cpufreq/{}/walt/{}",
        policy.name, tunable_name
    );
    let res = journal.write_controlled_with_ops(
        &key,
        JournalKind::EphemeralSysfs,
        target_value,
        None,
        read_fn,
        write_fn,
    );
    if let Err(ref e) = res {
        if e.contains("No such file") || e.contains("ENOENT") {
            journal.mark_external_override(&key);
        }
    }
    res
}

/// Applies UFS `read_ahead_kb` via the 7-step two-phase journal protocol. Never modifies `iostats`.
pub fn apply_ufs_read_ahead_with_ops<FRead, FWrite>(
    journal: &mut JournalManager,
    path: &str,
    kb: u32,
    read_fn: FRead,
    write_fn: FWrite,
) -> Result<(), String>
where
    FRead: FnMut() -> Result<String, String>,
    FWrite: FnMut(&str) -> Result<(), String>,
{
    if path.contains("iostats") || !path.ends_with("read_ahead_kb") {
        return Err(format!("Refusing non-read_ahead_kb path {}", path));
    }
    let clamped = kb.clamp(128, 2048).to_string();
    journal.write_controlled_with_ops(
        path,
        JournalKind::EphemeralSysfs,
        &clamped,
        None,
        read_fn,
        write_fn,
    )
}
