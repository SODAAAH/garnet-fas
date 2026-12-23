use crate::journal::{JournalKind, JournalManager};
use serde::{Deserialize, Serialize};
use std::process::Command;

pub const LITE_MODE_UNSUPPORTED_REASON: &str =
    "Unsupported — Shared Thermal Control Node (scaling_max_freq never written)";

/// Strict AOSP-documented GameManager downscale ratios (rejects 0.95 and invalid values).
pub const ALLOWED_DOWNSCALE_RATIOS: &[f32] = &[0.60, 0.65, 0.70, 0.75, 0.80, 0.85, 0.90];
pub const ALLOWED_REFRESH_RATES_HZ: &[u32] = &[60, 90, 120];
pub const REFRESH_PAIR_GROUP_KEY: &str = "paired:display_refresh_rate";

/// Validates an Android package name strictly (`[A-Za-z0-9._]+`, no leading `-`, no whitespace).
pub fn sanitize_package_name(pkg: &str) -> Result<&str, String> {
    if pkg.is_empty()
        || pkg.starts_with('-')
        || pkg.len() > 255
        || !pkg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
    {
        return Err(format!("Refusing unsafe Android package name '{}'", pkg));
    }
    Ok(pkg)
}

pub fn validate_downscale_ratio(ratio: f32) -> Result<f32, String> {
    if let Some(&matched) = ALLOWED_DOWNSCALE_RATIOS
        .iter()
        .find(|&&r| (r - ratio).abs() < 0.005)
    {
        Ok(matched)
    } else {
        Err(format!(
            "Unsupported GameManager downscale ratio {:.2} (allowed: 0.60..=0.90 step 0.05)",
            ratio
        ))
    }
}

pub fn validate_refresh_override(hz: u32) -> Result<u32, String> {
    if ALLOWED_REFRESH_RATES_HZ.contains(&hz) {
        Ok(hz)
    } else {
        Err(format!(
            "Unsupported display refresh override {} Hz (allowed: 60, 90, 120)",
            hz
        ))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameModeConfigSnapshot {
    pub active_mode: String,
    pub mode_configs: Vec<GameModeEntrySnapshot>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameModeEntrySnapshot {
    pub mode: String,
    pub downscale: Option<String>,
    pub fps: Option<String>,
}

pub fn resolve_cmd_binary() -> &'static str {
    if std::path::Path::new("/system/bin/cmd").is_file() {
        "/system/bin/cmd"
    } else {
        "cmd"
    }
}

pub fn normalize_gamemanager_mode(mode: &str) -> String {
    match mode.trim().to_ascii_lowercase().as_str() {
        "1" | "standard" => "standard".to_string(),
        "2" | "performance" => "performance".to_string(),
        "3" | "battery" => "battery".to_string(),
        "4" | "custom" => "custom".to_string(),
        other => other.to_string(),
    }
}

pub fn normalize_gamemanager_downscale(ds: Option<&str>) -> Option<String> {
    let raw = ds?.trim();
    if raw.is_empty()
        || raw.eq_ignore_ascii_case("none")
        || raw.eq_ignore_ascii_case("disable")
        || raw == "-1"
    {
        return None;
    }
    if let Ok(f) = raw.parse::<f32>() {
        if f.is_finite() && f > 0.0 {
            return Some(format!("{:.2}", f));
        }
    }
    Some(raw.to_ascii_lowercase())
}

impl GameModeConfigSnapshot {
    /// Returns a canonically normalized copy for semantic equality across ROM output formats
    /// (e.g. `"4"` == `"custom"`, `"0.9"` == `"0.90"`).
    pub fn normalized(&self) -> GameModeConfigSnapshot {
        let mut mode_configs: Vec<GameModeEntrySnapshot> = self
            .mode_configs
            .iter()
            .map(|m| GameModeEntrySnapshot {
                mode: normalize_gamemanager_mode(&m.mode),
                downscale: normalize_gamemanager_downscale(m.downscale.as_deref()),
                fps: m
                    .fps
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "0" && *s != "-1")
                    .map(str::to_string),
            })
            .collect();
        mode_configs.sort_by(|a, b| a.mode.cmp(&b.mode));
        GameModeConfigSnapshot {
            active_mode: normalize_gamemanager_mode(&self.active_mode),
            mode_configs,
        }
    }

    pub fn semantic_eq(&self, other: &GameModeConfigSnapshot) -> bool {
        self.normalized() == other.normalized()
    }

    /// Deterministically derives the expected semantic state after `cmd game set --downscale <ratio>`.
    pub fn with_downscale_applied(&self, ratio: f32) -> GameModeConfigSnapshot {
        let ds_str = format!("{:.2}", ratio);
        let mut next = self.normalized();
        next.active_mode = "custom".to_string();
        if let Some(custom) = next
            .mode_configs
            .iter_mut()
            .find(|m| normalize_gamemanager_mode(&m.mode) == "custom")
        {
            custom.downscale = Some(ds_str);
        } else {
            next.mode_configs.push(GameModeEntrySnapshot {
                mode: "custom".to_string(),
                downscale: Some(ds_str),
                fps: None,
            });
            next.mode_configs.sort_by(|a, b| a.mode.cmp(&b.mode));
        }
        next
    }
}

pub fn parse_legacy_downscale_marker(marker: &str) -> Option<f32> {
    let raw = marker.trim().strip_prefix("downscale:")?;
    let val = raw.trim().parse::<f32>().ok()?;
    if val.is_finite() && (0.1..=1.0).contains(&val) {
        Some(val)
    } else {
        None
    }
}

pub fn gm_list_real(package: &str) -> Result<(String, String), String> {
    let pkg = sanitize_package_name(package)?;
    let cmd = resolve_cmd_binary();
    let modes = Command::new(cmd)
        .args(["game", "list-modes", pkg])
        .output()
        .map_err(|e| format!("cmd game list-modes {}: {}", pkg, e))?;
    if !modes.status.success() {
        return Err(format!(
            "cmd game list-modes {} exited {}",
            pkg, modes.status
        ));
    }
    let cfgs = Command::new(cmd)
        .args(["game", "list-configs", pkg])
        .output()
        .map_err(|e| format!("cmd game list-configs {}: {}", pkg, e))?;
    if !cfgs.status.success() {
        return Err(format!(
            "cmd game list-configs {} exited {}",
            pkg, cfgs.status
        ));
    }
    Ok((
        String::from_utf8_lossy(&modes.stdout).to_string(),
        String::from_utf8_lossy(&cfgs.stdout).to_string(),
    ))
}

pub fn read_gamemanager_snapshot_real(package: &str) -> Result<GameModeConfigSnapshot, String> {
    let (modes, cfgs) = gm_list_real(package)?;
    parse_gamemanager_snapshot(&modes, &cfgs)
}

/// Parses `cmd game list-modes` and `cmd game list-configs` output into a lossless snapshot.
/// Returns `Err` when output cannot be parsed reliably so the caller fails closed.
pub fn parse_gamemanager_snapshot(
    list_modes_out: &str,
    list_configs_out: &str,
) -> Result<GameModeConfigSnapshot, String> {
    let modes_trim = list_modes_out.trim();
    if modes_trim.is_empty() || modes_trim.to_ascii_lowercase().contains("unknown command") {
        return Err("cmd game list-modes unavailable or unparseable".to_string());
    }
    let active_mode = list_modes_out
        .lines()
        .find_map(|line| {
            let t = line.trim();
            let lower = t.to_ascii_lowercase();
            if let Some(pos) = lower.find("current mode:") {
                let rest = &lower[pos + "current mode:".len()..];
                let val = rest.split([',', ' ']).find(|s| !s.is_empty())?;
                Some(val.trim().to_string())
            } else if lower.contains("active") {
                lower.split_whitespace().next().map(str::to_string)
            } else {
                None
            }
        })
        .ok_or_else(|| "cmd game list-modes output missing recognizable active mode".to_string())?;

    let mut mode_configs = Vec::new();
    for line in list_configs_out.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        // Format A (Android 14-16 AOSP):
        // [Name:<pkg> Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:false,Fps:60,Loading Boost Duration:-1]}]
        if lower.contains("game mode:") {
            let mut rest = t;
            while let Some(gm_idx) = rest.to_ascii_lowercase().find("game mode:") {
                let after = &rest[gm_idx..];
                let end = after.find(']').unwrap_or(after.len());
                let block = &after[..end];
                let mut mode = String::new();
                let mut downscale = None;
                let mut fps = None;
                for part in block.split(',') {
                    let p = part.trim();
                    let pl = p.to_ascii_lowercase();
                    if let Some(idx) = pl.strip_prefix("game mode:") {
                        mode = idx.trim().to_string();
                    } else if let Some(v) = p.get(8..).filter(|_| pl.starts_with("scaling:")) {
                        let v_clean = v.trim().to_string();
                        if !v_clean.is_empty() && v_clean != "none" && v_clean != "-1" {
                            downscale = Some(v_clean);
                        }
                    } else if let Some(v) = p.get(4..).filter(|_| pl.starts_with("fps:")) {
                        let v_clean = v.trim().to_string();
                        if !v_clean.is_empty() && v_clean != "0" && v_clean != "-1" {
                            fps = Some(v_clean);
                        }
                    }
                }
                if !mode.is_empty() {
                    mode_configs.push(GameModeEntrySnapshot {
                        mode,
                        downscale,
                        fps,
                    });
                }
                if end < after.len() {
                    rest = &after[end + 1..];
                } else {
                    break;
                }
            }
            continue;
        }
        // Format B (key=value legacy/mock): mode=custom, scaling=0.90, fps=60
        if !t.contains("mode=") {
            continue;
        }
        let mut mode = String::new();
        let mut downscale = None;
        let mut fps = None;
        for part in t.split([',', ' ']) {
            let p = part.trim();
            if let Some(v) = p.strip_prefix("mode=") {
                mode = v.trim().to_ascii_lowercase();
            } else if let Some(v) = p
                .strip_prefix("scaling=")
                .or_else(|| p.strip_prefix("downscale="))
            {
                let v_clean = v.trim().to_string();
                if !v_clean.is_empty() && v_clean != "none" && v_clean != "-1" {
                    downscale = Some(v_clean);
                }
            } else if let Some(v) = p.strip_prefix("fps=") {
                let v_clean = v.trim().to_string();
                if !v_clean.is_empty() && v_clean != "0" && v_clean != "-1" {
                    fps = Some(v_clean);
                }
            }
        }
        if !mode.is_empty() {
            mode_configs.push(GameModeEntrySnapshot {
                mode,
                downscale,
                fps,
            });
        }
    }

    Ok(GameModeConfigSnapshot {
        active_mode,
        mode_configs,
    })
}

pub fn probe_gamemanager_downscale() -> (bool, String) {
    let help = Command::new(resolve_cmd_binary())
        .args(["game", "help"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    if help.contains("list-modes") && help.contains("list-configs") && help.contains("--downscale")
    {
        (
            true,
            "GameManager round-trip downscale available (0.60..=0.90, next launch)".to_string(),
        )
    } else {
        (
            false,
            "Unavailable: ROM `cmd game` lacks verified list-modes/list-configs/--downscale"
                .to_string(),
        )
    }
}

/// Builds the exact `cmd game set` args preserving any pre-existing `--fps` on custom mode.
pub fn build_gamemanager_set_args(
    package: &str,
    ratio: f32,
    existing_custom_fps: Option<&str>,
) -> Result<Vec<String>, String> {
    let pkg = sanitize_package_name(package)?;
    let r = validate_downscale_ratio(ratio)?;
    let mut args = vec![
        "game".to_string(),
        "set".to_string(),
        "--downscale".to_string(),
        format!("{:.2}", r),
    ];
    if let Some(fps) = existing_custom_fps {
        if !fps.is_empty() {
            args.push("--fps".to_string());
            args.push(fps.to_string());
        }
    }
    args.push(pkg.to_string());
    Ok(args)
}

/// Applies GameManager downscale with typed semantic snapshot comparison (`original` vs
/// `applied`), lossless `list-modes`/`list-configs` read-back, and `--fps` preservation.
/// Fails closed if live ROM state cannot be parsed or was externally modified.
pub fn apply_gamemanager_downscale_with_ops<FList, FExec>(
    journal: &mut JournalManager,
    package: &str,
    ratio: f32,
    mut list_fn: FList,
    mut exec_cmd_fn: FExec,
) -> Result<GameModeConfigSnapshot, String>
where
    FList: FnMut(&str) -> Result<(String, String), String>,
    FExec: FnMut(&[String]) -> Result<(), String>,
{
    let pkg = sanitize_package_name(package)?;
    let r = validate_downscale_ratio(ratio)?;
    let key = format!("gamemanager:{}", pkg);
    if journal.entry_ownership_state(&key) == Some(crate::journal::OwnershipState::ExternalOverride)
    {
        return Err(format!(
            "Target {} relinquished due to ExternalOverride",
            key
        ));
    }
    let (modes_out, configs_out) = list_fn(pkg)?;
    let live_snap = parse_gamemanager_snapshot(&modes_out, &configs_out)?;
    let existing_fps = live_snap
        .mode_configs
        .iter()
        .find(|m| normalize_gamemanager_mode(&m.mode) == "custom")
        .and_then(|m| m.fps.as_deref());
    let args = build_gamemanager_set_args(pkg, r, existing_fps)?;
    let expected_applied = live_snap.with_downscale_applied(r);
    let marker = format!("downscale:{:.2}", r);
    let ratio_hundredths = (r * 100.0).round() as u32;

    journal.apply_gamemanager_with_ops(
        &key,
        &live_snap,
        &expected_applied,
        ratio_hundredths,
        &marker,
        || {
            let (m, c) = list_fn(pkg)?;
            parse_gamemanager_snapshot(&m, &c)
        },
        || exec_cmd_fn(&args),
    )
}

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const GM_TX_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_GM_TX_DIR: &str = "/data/adb/garnet-fas/run/gm_transactions";

/// Parsed state for a single GameManager mode block (keyed by normalized mode ID).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpsysModeEntry {
    pub mode: String,
    pub downscale: Option<String>,
    pub fps: Option<String>,
    pub use_angle: Option<bool>,
    pub loading_boost_duration: Option<i64>,
    pub unpreservable_fields: Vec<String>,
}

/// Complete parsed custom GameManager state from `dumpsys game` for a single package.
/// Individual mode blocks are stored separately in `modes` so a clean mode never hides
/// an active downscale or unrelated setting in another mode.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpsysCustomGameState {
    pub active_mode: Option<String>,
    pub modes: BTreeMap<String, DumpsysModeEntry>,
    /// Legacy flat convenience mirror when a package section has top-level fields without a mode ID.
    pub downscale: Option<String>,
    pub fps: Option<String>,
    pub use_angle: Option<bool>,
    pub loading_boost_duration: Option<i64>,
    /// Any unrelated custom fields that are unknown, malformed, or lack a verified reapply flag.
    pub unpreservable_fields: Vec<String>,
}

impl DumpsysCustomGameState {
    pub fn has_active_downscale(&self) -> bool {
        self.downscale.is_some() || self.modes.values().any(|m| m.downscale.is_some())
    }

    pub fn effective_fps(&self) -> Option<&str> {
        if let Some(m) = self.modes.get("custom").and_then(|m| m.fps.as_deref()) {
            return Some(m);
        }
        if let Some(f) = self.fps.as_deref() {
            return Some(f);
        }
        self.modes.values().find_map(|m| m.fps.as_deref())
    }

    pub fn has_unpreservable_settings(&self) -> bool {
        if !self.unpreservable_fields.is_empty()
            || self.use_angle.is_some()
            || self.loading_boost_duration.is_some()
        {
            return true;
        }
        // If mode entries or flat overrides exist without an affirmatively identified active mode,
        // broad reset cannot guarantee preserving whichever mode is active.
        if self.active_mode.is_none() && self.has_any_non_clean_content() {
            return true;
        }
        if matches!(
            self.active_mode.as_deref(),
            Some(m) if !matches!(m, "standard" | "performance" | "battery" | "custom")
        ) {
            return true;
        }
        for (mode_id, entry) in &self.modes {
            if !matches!(
                mode_id.as_str(),
                "standard" | "performance" | "battery" | "custom"
            ) {
                return true;
            }
            if !entry.unpreservable_fields.is_empty()
                || entry.use_angle.is_some()
                || entry.loading_boost_duration.is_some()
            {
                return true;
            }
            // If multiple distinct modes carry FPS overrides, broad reset cannot reapply per-mode FPS unambiguously.
            if entry.fps.is_some() && mode_id != "custom" {
                return true;
            }
        }
        false
    }

    pub fn unpreservable_summary(&self) -> Vec<String> {
        let mut out = self.unpreservable_fields.clone();
        if let Some(ua) = self.use_angle {
            out.push(format!("useAngle={}", ua));
        }
        if let Some(d) = self.loading_boost_duration {
            out.push(format!("loadingBoostDuration={}", d));
        }
        if self.active_mode.is_none() && self.has_any_non_clean_content() {
            out.push("active_mode=unknown".to_string());
        } else if let Some(ref m) = self.active_mode {
            if !matches!(m.as_str(), "standard" | "performance" | "battery" | "custom") {
                out.push(format!("active_mode={}", m));
            }
        }
        for (mode_id, entry) in &self.modes {
            if !matches!(
                mode_id.as_str(),
                "standard" | "performance" | "battery" | "custom"
            ) {
                out.push(format!("mode={}", mode_id));
            }
            for f in &entry.unpreservable_fields {
                out.push(format!("{}:{}", mode_id, f));
            }
            if let Some(ua) = entry.use_angle {
                out.push(format!("{}:useAngle={}", mode_id, ua));
            }
            if let Some(d) = entry.loading_boost_duration {
                out.push(format!("{}:loadingBoostDuration={}", mode_id, d));
            }
            if entry.fps.is_some() && mode_id != "custom" {
                out.push(format!("{}:fps={}", mode_id, entry.fps.as_deref().unwrap_or("")));
            }
        }
        out
    }

    fn has_any_non_clean_content(&self) -> bool {
        self.has_active_downscale()
            || self.effective_fps().is_some()
            || self.use_angle.is_some()
            || self.loading_boost_duration.is_some()
            || !self.unpreservable_fields.is_empty()
            || !matches!(self.active_mode.as_deref(), None | Some("standard"))
            || self.modes.iter().any(|(id, m)| {
                id != "standard"
                    || m.downscale.is_some()
                    || m.fps.is_some()
                    || m.use_angle.is_some()
                    || m.loading_boost_duration.is_some()
                    || !m.unpreservable_fields.is_empty()
            })
    }
}

/// 3-way readback classification for live `dumpsys game` inspection.
/// Only `KnownClean` permits clean-state caching; `Unknown` must never be treated as clean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameManagerReadback {
    KnownClean,
    KnownOverride(DumpsysCustomGameState),
    Unknown(String),
}

/// Durable transaction phase persisted BEFORE executing any GameManager mutation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GmTxPhase {
    PendingReset,
    NarrowDisabling,
    FallbackResetting,
    VerifyingPreservation,
    UnknownCorrupt,
}

/// Crash-durable per-package GameManager reset transaction record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameManagerTxRecord {
    pub schema_version: u32,
    pub package: String,
    pub phase: GmTxPhase,
    pub expected_snapshot: Option<DumpsysCustomGameState>,
    #[serde(default)]
    pub last_reason: Option<String>,
}

/// Outcome of reverting a package's GameManager downscale back to `100%` (native).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownscaleRevertOutcome {
    CleanVerified,
    BlockedUnpreservable {
        reason: String,
        fields: Vec<String>,
        expected: Option<DumpsysCustomGameState>,
    },
    PendingRetry {
        reason: String,
        expected: Option<DumpsysCustomGameState>,
    },
}

/// Injectable durability seam for per-package GameManager transaction files.
pub trait GmTxOps {
    fn write_atomic_tx(
        &mut self,
        dir: &Path,
        pkg: &str,
        record: &GameManagerTxRecord,
    ) -> Result<(), String>;
    fn load_tx(&mut self, dir: &Path, pkg: &str) -> Result<Option<GameManagerTxRecord>, String>;
    fn list_tx_packages(&mut self, dir: &Path) -> Result<Vec<String>, String>;
    fn remove_tx(&mut self, dir: &Path, pkg: &str) -> Result<(), String>;
}

pub fn sync_parent_dir(dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        let df = File::open(dir).map_err(|e| format!("open dir {} for fsync: {}", dir.display(), e))?;
        df.sync_all()
            .map_err(|e| format!("fsync dir {}: {}", dir.display(), e))?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

pub fn gm_tx_file_path(dir: &Path, pkg: &str) -> PathBuf {
    dir.join(format!("{}.tx.json", pkg))
}

/// Creates every missing directory component of `dir` top-down, syncing each component's
/// parent directory on Unix (`#[cfg(unix)]`) so newly created directory entries survive power loss.
/// On Windows, directory sync is a documented no-op for host `cargo test` compatibility.
pub fn ensure_dir_durable(dir: &Path) -> Result<(), String> {
    if dir.as_os_str().is_empty() {
        return Err("empty transaction directory path".to_string());
    }
    let mut missing = Vec::new();
    let mut cur = dir;
    while !cur.exists() {
        missing.push(cur.to_path_buf());
        match cur.parent() {
            Some(p) if !p.as_os_str().is_empty() && p != cur => cur = p,
            _ => break,
        }
    }
    for d in missing.into_iter().rev() {
        match fs::create_dir(&d) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("mkdir {}: {}", d.display(), e)),
        }
        if let Some(parent) = d.parent() {
            if !parent.as_os_str().is_empty() {
                sync_parent_dir(parent)?;
            }
        }
    }
    sync_parent_dir(dir)
}

/// Production filesystem implementation of `GmTxOps` with:
/// durable directory establishment -> temp write -> file `sync_all()` -> atomic rename -> tx dir sync.
#[derive(Debug, Default)]
pub struct RealGmTxOps;

impl GmTxOps for RealGmTxOps {
    fn write_atomic_tx(
        &mut self,
        dir: &Path,
        pkg: &str,
        record: &GameManagerTxRecord,
    ) -> Result<(), String> {
        let safe_pkg = sanitize_package_name(pkg)?;
        if record.schema_version != GM_TX_SCHEMA_VERSION || record.package != safe_pkg {
            return Err(format!(
                "Refusing invalid GameManager tx record (schema={}, pkg={})",
                record.schema_version, record.package
            ));
        }
        ensure_dir_durable(dir)?;
        let final_path = gm_tx_file_path(dir, safe_pkg);
        let tmp_path = dir.join(format!("{}.tx.tmp.{}", safe_pkg, std::process::id()));
        let bytes = serde_json::to_vec_pretty(record)
            .map_err(|e| format!("serialize tx {}: {}", safe_pkg, e))?;
        {
            let mut f = File::create(&tmp_path)
                .map_err(|e| format!("create tmp tx {}: {}", tmp_path.display(), e))?;
            f.write_all(&bytes)
                .map_err(|e| format!("write tmp tx {}: {}", tmp_path.display(), e))?;
            f.sync_all()
                .map_err(|e| format!("sync tmp tx {}: {}", tmp_path.display(), e))?;
        }
        fs::rename(&tmp_path, &final_path).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            format!(
                "rename tx {} -> {}: {}",
                tmp_path.display(),
                final_path.display(),
                e
            )
        })?;
        sync_parent_dir(dir)?;
        Ok(())
    }

    fn load_tx(&mut self, dir: &Path, pkg: &str) -> Result<Option<GameManagerTxRecord>, String> {
        let safe_pkg = sanitize_package_name(pkg)?;
        let path = gm_tx_file_path(dir, safe_pkg);
        let raw = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("read tx {}: {}", path.display(), e)),
        };
        let rec: GameManagerTxRecord = serde_json::from_str(&raw)
            .map_err(|e| format!("corrupt tx {}: {}", path.display(), e))?;
        if rec.schema_version != GM_TX_SCHEMA_VERSION {
            return Err(format!(
                "unsupported tx schema_version {} (expected {}) in {}",
                rec.schema_version,
                GM_TX_SCHEMA_VERSION,
                path.display()
            ));
        }
        if rec.package != safe_pkg {
            return Err(format!(
                "mismatched tx package '{}' (expected '{}') in {}",
                rec.package,
                safe_pkg,
                path.display()
            ));
        }
        if rec.phase == GmTxPhase::UnknownCorrupt || rec.expected_snapshot.is_none() {
            return Err(format!(
                "tx {} has no recoverable expected snapshot (phase={:?})",
                path.display(),
                rec.phase
            ));
        }
        Ok(Some(rec))
    }

    fn list_tx_packages(&mut self, dir: &Path) -> Result<Vec<String>, String> {
        let entries = match fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("read_dir {}: {}", dir.display(), e)),
        };
        let mut pkgs = Vec::new();
        for ent in entries.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if let Some(pkg) = name.strip_suffix(".tx.json") {
                if !pkg.is_empty() {
                    pkgs.push(pkg.to_string());
                }
            }
        }
        pkgs.sort();
        Ok(pkgs)
    }

    fn remove_tx(&mut self, dir: &Path, pkg: &str) -> Result<(), String> {
        let safe_pkg = sanitize_package_name(pkg)?;
        let path = gm_tx_file_path(dir, safe_pkg);
        match fs::remove_file(&path) {
            Ok(()) => {
                sync_parent_dir(dir)?;
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("remove tx {}: {}", path.display(), e)),
        }
    }
}

/// Read-only live `dumpsys game` query. Never calls `wm size`, `wm density`, or `am force-stop`.
pub fn gm_dump_real(package: &str) -> Result<String, String> {
    let _ = sanitize_package_name(package)?;
    let out = Command::new("dumpsys")
        .arg("game")
        .output()
        .map_err(|e| format!("dumpsys game failed: {}", e))?;
    if !out.status.success() {
        return Err(format!("dumpsys game exited {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn is_exact_pkg_match(candidate: &str, target_pkg: &str) -> bool {
    candidate
        .trim()
        .trim_matches(|c| c == '[' || c == ']' || c == ',' || c == ':')
        == target_pkg
}

fn parse_normalized_downscale_field(val: &str) -> Result<Option<String>, String> {
    let raw = val.trim();
    if raw.is_empty()
        || raw.eq_ignore_ascii_case("none")
        || raw.eq_ignore_ascii_case("disable")
        || raw == "-1"
    {
        return Ok(None);
    }
    let f = raw
        .parse::<f32>()
        .map_err(|_| format!("malformed downscaleFactor '{}'", raw))?;
    if !f.is_finite() || f <= 0.0 || f > 1.0 {
        return Err(format!("out-of-range downscaleFactor '{}'", raw));
    }
    if (f - 1.0).abs() < 0.005 {
        Ok(None)
    } else {
        Ok(Some(format!("{:.2}", f)))
    }
}

fn set_checked<T: PartialEq + std::fmt::Debug>(
    slot: &mut Option<T>,
    seen: &mut HashSet<String>,
    key: &str,
    new_val: Option<T>,
) -> Result<(), String> {
    if !seen.insert(key.to_string()) && *slot != new_val {
        return Err(format!(
            "conflicting duplicate field '{}' (existing={:?}, new={:?})",
            key, slot, new_val
        ));
    }
    *slot = new_val;
    Ok(())
}

fn parse_dumpsys_kv_into_mode(
    entry: &mut DumpsysModeEntry,
    seen: &mut HashSet<String>,
    raw_key: &str,
    raw_val: &str,
) -> Result<(), String> {
    let k = raw_key.trim().to_ascii_lowercase();
    let v = raw_val.trim();
    match k.as_str() {
        "game mode" | "mode" => {
            let norm = normalize_gamemanager_mode(v);
            if norm.is_empty() {
                return Err("malformed empty mode field".to_string());
            }
            let mut opt = if entry.mode.is_empty() {
                None
            } else {
                Some(entry.mode.clone())
            };
            set_checked(&mut opt, seen, "mode", Some(norm.clone()))?;
            entry.mode = norm;
        }
        "scaling" | "downscale" | "downscalefactor" => {
            let parsed = parse_normalized_downscale_field(v)?;
            set_checked(&mut entry.downscale, seen, "scaling", parsed)?;
        }
        "fps" => {
            let parsed = if v.is_empty() || v == "0" || v == "-1" || v.eq_ignore_ascii_case("none") {
                None
            } else {
                let n = v
                    .parse::<u32>()
                    .map_err(|_| format!("malformed fps field '{}'", v))?;
                if n == 0 || n > 240 {
                    return Err(format!("out-of-range fps field '{}'", v));
                }
                Some(n.to_string())
            };
            set_checked(&mut entry.fps, seen, "fps", parsed)?;
        }
        "use angle" | "useangle" => {
            let parsed = if v.eq_ignore_ascii_case("true") {
                Some(true)
            } else if v.eq_ignore_ascii_case("false") {
                Some(false)
            } else {
                return Err(format!("malformed useAngle field '{}'", v));
            };
            set_checked(&mut entry.use_angle, seen, "use_angle", parsed)?;
        }
        "loading boost duration" | "loadingboostduration" => {
            let n = v
                .parse::<i64>()
                .map_err(|_| format!("malformed loadingBoostDuration '{}'", v))?;
            let parsed = (n > 0).then_some(n);
            set_checked(
                &mut entry.loading_boost_duration,
                seen,
                "loading_boost_duration",
                parsed,
            )?;
        }
        other => {
            if !other.is_empty() {
                let pair = format!("{}={}", raw_key.trim(), v);
                if !entry.unpreservable_fields.contains(&pair) {
                    entry.unpreservable_fields.push(pair);
                }
            }
        }
    }
    Ok(())
}

/// Strictly parses every byte of the inner AOSP `Modes: { ... }` body:
/// `<modeId>=[...], <modeId>=[...]`
/// Rejects unexpected prefixes, suffixes, trailing commas, garbage, or unsupported separators.
fn parse_modes_body_strict<'a>(inner: &'a str, package: &str) -> Result<Vec<(String, &'a str)>, String> {
    let mut entries = Vec::new();
    let mut pos = 0usize;
    let len = inner.len();

    while pos < len {
        // Skip leading whitespace.
        let ws = inner[pos..].len() - inner[pos..].trim_start().len();
        pos += ws;
        if pos >= len {
            break;
        }
        let rest = &inner[pos..];
        // Parse external mode ID up to '=' (must be pure non-empty ASCII alphanumeric token).
        let Some(eq_rel) = rest.find('=') else {
            return Err(format!(
                "unexpected content '{}' in Modes body for '{}' (expected <modeId>=[...])",
                rest, package
            ));
        };
        let ext_id = rest[..eq_rel].trim();
        if ext_id.is_empty() || !ext_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(format!(
                "invalid mode ID prefix '{}' in Modes body for '{}'",
                ext_id, package
            ));
        }
        pos += eq_rel + 1;
        let ws2 = inner[pos..].len() - inner[pos..].trim_start().len();
        pos += ws2;
        if pos >= len || !inner[pos..].starts_with('[') {
            return Err(format!(
                "missing '[' after mode ID '{}' in Modes body for '{}'",
                ext_id, package
            ));
        }
        let open_abs = pos;
        let mut depth = 0usize;
        let mut close_abs: Option<usize> = None;
        for (rel, ch) in inner[open_abs..].char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        close_abs = Some(open_abs + rel);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(cb) = close_abs else {
            return Err(format!(
                "truncated/unclosed '[' for mode ID '{}' in '{}'",
                ext_id, package
            ));
        };
        let block_inner = &inner[open_abs + 1..cb];
        if block_inner.contains('[') || block_inner.contains(']') {
            return Err(format!(
                "unexpected nested bracket in mode '{}' for '{}'",
                ext_id, package
            ));
        }
        entries.push((normalize_gamemanager_mode(ext_id), block_inner));
        pos = cb + 1;

        let ws3 = inner[pos..].len() - inner[pos..].trim_start().len();
        pos += ws3;
        if pos < len {
            if !inner[pos..].starts_with(',') {
                return Err(format!(
                    "unexpected trailing content or unsupported separator '{}' in Modes body for '{}'",
                    &inner[pos..],
                    package
                ));
            }
            pos += 1;
            let ws4 = inner[pos..].len() - inner[pos..].trim_start().len();
            pos += ws4;
            if pos >= len {
                return Err(format!(
                    "trailing comma in Modes body for '{}'",
                    package
                ));
            }
        }
    }

    Ok(entries)
}

/// Validates the complete outer AOSP `[Name:<pkg> ... Modes: {...}]` package wrapper:
/// - Must start with `[` and end at the matching outer `]` with zero trailing characters.
/// - Balanced `[...]` and `{...}` delimiters throughout the entire section.
/// - Only recognized sibling fields (`Name:<pkg>`, optional `Current mode:<mode>`, required `Modes:{...}`)
///   are allowed; any trailing garbage or unrecognized sibling field returns `Err`.
fn validate_and_parse_aosp_wrapper<'a>(
    section: &'a str,
    package: &str,
) -> Result<(Option<String>, &'a str), String> {
    let s = section.trim();
    if !s.starts_with('[') {
        return Err("missing outer '['".to_string());
    }
    let mut sq_depth = 0usize;
    let mut br_depth = 0usize;
    let mut outer_close_idx: Option<usize> = None;
    for (idx, ch) in s.char_indices() {
        match ch {
            '[' => sq_depth += 1,
            ']' => {
                if sq_depth == 0 {
                    return Err("unmatched extra ']'".to_string());
                }
                sq_depth -= 1;
                if sq_depth == 0 && outer_close_idx.is_none() {
                    outer_close_idx = Some(idx);
                } else if sq_depth == 0 {
                    return Err("unexpected content after outer ']'".to_string());
                }
            }
            '{' => br_depth += 1,
            '}' => {
                if br_depth == 0 {
                    return Err("unmatched extra '}'".to_string());
                }
                br_depth -= 1;
            }
            _ => {}
        }
    }
    if sq_depth != 0 {
        return Err("truncated/unclosed outer '['".to_string());
    }
    if br_depth != 0 {
        return Err("truncated/unclosed '{'".to_string());
    }
    let Some(close_idx) = outer_close_idx else {
        return Err("missing outer closing ']'".to_string());
    };
    if !s[close_idx + 1..].trim().is_empty() {
        return Err(format!(
            "unexpected trailing content '{}' after outer ']'",
            s[close_idx + 1..].trim()
        ));
    }

    let inner = s[1..close_idx].trim();
    let il = inner.to_ascii_lowercase();
    if !il.starts_with("name:") {
        return Err("AOSP wrapper missing leading Name: field".to_string());
    }
    let after_name = &inner[5..];
    let name_end = after_name
        .find(|c: char| c.is_whitespace())
        .unwrap_or(after_name.len());
    let parsed_pkg = &after_name[..name_end];
    if parsed_pkg != package {
        return Err(format!(
            "AOSP wrapper package '{}' does not match '{}'",
            parsed_pkg, package
        ));
    }

    let mut cursor = after_name[name_end..].trim_start();
    let mut active_mode: Option<String> = None;
    let mut modes_inner: Option<&'a str> = None;

    // Map cursor back onto original slice lifetime for zero-copy return.
    let inner_base = &s[1..close_idx];
    let offset_from_inner = inner_base.len() - inner_base.trim_start().len();
    let mut abs_pos = 1 + offset_from_inner + 5 + name_end;

    while !cursor.is_empty() {
        let ws_skip = s[abs_pos..close_idx].len() - s[abs_pos..close_idx].trim_start().len();
        abs_pos += ws_skip;
        cursor = s[abs_pos..close_idx].trim_end();
        if cursor.is_empty() {
            break;
        }
        let cl = cursor.to_ascii_lowercase();
        if cl.starts_with("current mode:") {
            if active_mode.is_some() {
                return Err("duplicate Current mode field".to_string());
            }
            let val_start = abs_pos + "current mode:".len();
            let after_cm = s[val_start..close_idx].trim_start();
            let lead_ws = s[val_start..close_idx].len() - after_cm.len();
            let tok_end = after_cm
                .find(|c: char| c.is_whitespace() || c == ',')
                .unwrap_or(after_cm.len());
            let tok = &after_cm[..tok_end];
            if tok.is_empty() {
                return Err("malformed empty Current mode".to_string());
            }
            active_mode = Some(normalize_gamemanager_mode(tok));
            abs_pos = val_start + lead_ws + tok_end;
            // Allow optional trailing comma between sibling fields.
            let rem = s[abs_pos..close_idx].trim_start();
            let rem_ws = s[abs_pos..close_idx].len() - rem.len();
            abs_pos += rem_ws;
            if s[abs_pos..close_idx].starts_with(',') {
                abs_pos += 1;
            }
            cursor = &s[abs_pos..close_idx];
        } else if cl.starts_with("modes:") {
            if modes_inner.is_some() {
                return Err("duplicate Modes field".to_string());
            }
            let after_modes_pos = abs_pos + "modes:".len();
            let after_modes = s[after_modes_pos..close_idx].trim_start();
            let lead_ws = s[after_modes_pos..close_idx].len() - after_modes.len();
            if !after_modes.starts_with('{') {
                return Err("Modes field must begin with '{'".to_string());
            }
            let brace_open_abs = after_modes_pos + lead_ws;
            let mut depth = 0usize;
            let mut brace_close_abs: Option<usize> = None;
            for (rel, ch) in s[brace_open_abs..close_idx].char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            brace_close_abs = Some(brace_open_abs + rel);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(bc) = brace_close_abs else {
                return Err("truncated/unclosed Modes '{' block".to_string());
            };
            modes_inner = Some(s[brace_open_abs + 1..bc].trim());
            abs_pos = bc + 1;
            let rem = s[abs_pos..close_idx].trim_start();
            let rem_ws = s[abs_pos..close_idx].len() - rem.len();
            abs_pos += rem_ws;
            if s[abs_pos..close_idx].starts_with(',') {
                abs_pos += 1;
            }
            cursor = &s[abs_pos..close_idx];
        } else {
            return Err(format!(
                "unrecognized sibling field or trailing content '{}'",
                cursor
            ));
        }
    }

    let Some(mi) = modes_inner else {
        return Err("AOSP wrapper missing Modes field".to_string());
    };
    Ok((active_mode, mi))
}

/// Parses live `dumpsys game` output strictly for `package` into `KnownClean` / `KnownOverride` / `Unknown`.
/// - Validates complete outer AOSP `[Name:<pkg> ... Modes: {...}]` wrapper (balanced delimiters, no trailing garbage).
/// - Captures complete multiline indented package sections (`<pkg>:` followed by indented lines).
/// - Never treats a bare header-only `<pkg>:` line as `KnownClean`.
/// - Requires strictly balanced `{...}` and `[...]` delimiters.
/// - Rejects duplicate/conflicting fields within the same entry.
/// - Stores each `Modes` block independently keyed by mode ID so no mode hides another's downscale.
pub fn parse_dumpsys_game_readback(package: &str, raw_output: &str) -> GameManagerReadback {
    let trimmed = raw_output.trim();
    if trimmed.is_empty() {
        return GameManagerReadback::Unknown("empty dumpsys game output".to_string());
    }
    let lower_all = trimmed.to_ascii_lowercase();
    if lower_all.contains("unknown command")
        || lower_all.contains("permission denial")
        || lower_all.contains("can't find service")
    {
        return GameManagerReadback::Unknown(format!(
            "unsupported or failed dumpsys game output: {}",
            trimmed.lines().next().unwrap_or("")
        ));
    }

    // Collect complete package sections (header line + any following indented continuation lines).
    let lines: Vec<&str> = raw_output.lines().collect();
    let mut sections: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let raw_line = lines[i];
        let line = raw_line.trim();
        let ll = line.to_ascii_lowercase();
        let is_indented = raw_line.starts_with(' ') || raw_line.starts_with('\t');
        let is_aosp_name = if let Some(idx) = ll.find("name:") {
            let rest = &line[idx + 5..];
            let pkg_tok = rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c| c == '[' || c == ']' || c == ',');
            is_exact_pkg_match(pkg_tok, package)
        } else {
            false
        };
        let is_header = !is_indented
            && (is_aosp_name
                || (line.starts_with(package)
                    && line[package.len()..]
                        .chars()
                        .next()
                        .is_some_and(|c| c == ':' || c == ' ' || c == ']' || c == '\t')))
            || (is_indented && is_aosp_name);

        if is_header {
            let base_indent = raw_line.len() - raw_line.trim_start().len();
            let mut sec_lines = vec![line.to_string()];
            let mut j = i + 1;
            while j < lines.len() {
                let next_raw = lines[j];
                let next_trim = next_raw.trim();
                if next_trim.is_empty() {
                    break;
                }
                let next_indent = next_raw.len() - next_raw.trim_start().len();
                if next_indent > base_indent {
                    sec_lines.push(next_trim.to_string());
                    j += 1;
                } else {
                    break;
                }
            }
            sections.push(sec_lines.join("\n"));
            i = j;
            continue;
        }
        i += 1;
    }

    if sections.is_empty() {
        return GameManagerReadback::Unknown(format!(
            "missing package section for '{}' in dumpsys game output",
            package
        ));
    }
    if sections.len() > 1 {
        return GameManagerReadback::Unknown(format!(
            "ambiguous duplicate sections ({}) for '{}' in dumpsys game output",
            sections.len(),
            package
        ));
    }

    let section = &sections[0];
    let mut state = DumpsysCustomGameState::default();
    let sl = section.to_ascii_lowercase();

    // Parse AOSP `[Name:<pkg> ... Modes: { ... }]` format with full outer wrapper validation FIRST.
    if section.trim_start().starts_with('[') || sl.contains("modes:") {
        let (active_mode, inner) = match validate_and_parse_aosp_wrapper(section, package) {
            Ok(v) => v,
            Err(e) => {
                return GameManagerReadback::Unknown(format!(
                    "malformed AOSP package section for '{}': {}",
                    package, e
                ))
            }
        };
        state.active_mode = active_mode;
        if inner.is_empty() {
            if matches!(state.active_mode.as_deref(), None | Some("standard")) {
                return GameManagerReadback::KnownClean;
            }
            return GameManagerReadback::KnownOverride(state);
        }
        let mode_blocks = match parse_modes_body_strict(inner, package) {
            Ok(b) => b,
            Err(e) => {
                return GameManagerReadback::Unknown(format!(
                    "malformed Modes body for '{}': {}",
                    package, e
                ))
            }
        };
        if mode_blocks.is_empty() {
            return GameManagerReadback::Unknown(format!(
                "unrecognized non-empty Modes block for '{}'",
                package
            ));
        }
        for (ext_mode_norm, block) in mode_blocks {
            let mut mode_entry = DumpsysModeEntry::default();
            let mut seen = HashSet::new();
            for part in block.split(',') {
                let p = part.trim();
                if p.is_empty() {
                    continue;
                }
                let Some((k, v)) = p.split_once(':').or_else(|| p.split_once('=')) else {
                    return GameManagerReadback::Unknown(format!(
                        "malformed field '{}' in dumpsys game output for '{}'",
                        p, package
                    ));
                };
                if let Err(e) = parse_dumpsys_kv_into_mode(&mut mode_entry, &mut seen, k, v) {
                    return GameManagerReadback::Unknown(e);
                }
            }
            if mode_entry.mode.is_empty() {
                return GameManagerReadback::Unknown(format!(
                    "mode entry missing Game Mode id for '{}'",
                    package
                ));
            }
            if mode_entry.mode != ext_mode_norm {
                return GameManagerReadback::Unknown(format!(
                    "mode ID mismatch for '{}': external='{}', internal='{}'",
                    package, ext_mode_norm, mode_entry.mode
                ));
            }
            let key = mode_entry.mode.clone();
            if let Some(existing) = state.modes.get(&key) {
                if existing != &mode_entry {
                    return GameManagerReadback::Unknown(format!(
                        "conflicting duplicate mode entry '{}' for '{}'",
                        key, package
                    ));
                }
            } else {
                state.modes.insert(key, mode_entry);
            }
        }

        // Mirror custom/single-mode convenience fields cleanly (without hiding other modes!).
        if let Some(custom) = state.modes.get("custom") {
            state.downscale = custom.downscale.clone();
            state.fps = custom.fps.clone();
            state.use_angle = custom.use_angle;
            state.loading_boost_duration = custom.loading_boost_duration;
            state.unpreservable_fields = custom.unpreservable_fields.clone();
        }
        return if state.has_any_non_clean_content() {
            GameManagerReadback::KnownOverride(state)
        } else {
            GameManagerReadback::KnownClean
        };
    }

    // Multiline or flat `<pkg>: ...` format (reject bare header-only `<pkg>:`!).
    if section.contains('{') || section.contains('}') {
        return GameManagerReadback::Unknown(format!(
            "unrecognized braced dumpsys game format for '{}'",
            package
        ));
    }
    let body_raw = if let Some(after_colon) = section
        .strip_prefix(package)
        .and_then(|s| s.strip_prefix(':'))
    {
        after_colon.trim()
    } else {
        section.trim()
    };
    if body_raw.is_empty() {
        return GameManagerReadback::Unknown(format!(
            "header-only incomplete package section for '{}'",
            package
        ));
    }
    let bl = body_raw.to_ascii_lowercase();
    if bl == "none" || bl == "no overrides" || bl == "default" || bl == "clean" {
        return GameManagerReadback::KnownClean;
    }

    let mut flat_entry = DumpsysModeEntry::default();
    let mut seen = HashSet::new();
    let mut parsed_any = false;
    for raw_line in body_raw.lines() {
        for part in raw_line.split(',') {
            let p = part.trim().trim_matches(|c| c == '[' || c == ']');
            if p.is_empty() {
                continue;
            }
            let pl = p.to_ascii_lowercase();
            if pl.starts_with("name:") {
                continue;
            }
            let Some((k, v)) = p.split_once('=').or_else(|| p.split_once(':')) else {
                return GameManagerReadback::Unknown(format!(
                    "unsupported or malformed field '{}' in dumpsys game output for '{}'",
                    p, package
                ));
            };
            if k.trim().eq_ignore_ascii_case("current mode") {
                let v_trim = v.trim();
                if v_trim.is_empty() {
                    return GameManagerReadback::Unknown(
                        "malformed empty Current mode in flat section".to_string(),
                    );
                }
                let norm = normalize_gamemanager_mode(v_trim);
                if let Err(e) = set_checked(&mut state.active_mode, &mut seen, "current_mode", Some(norm)) {
                    return GameManagerReadback::Unknown(e);
                }
                parsed_any = true;
                continue;
            }
            if let Err(e) = parse_dumpsys_kv_into_mode(&mut flat_entry, &mut seen, k, v) {
                return GameManagerReadback::Unknown(e);
            }
            parsed_any = true;
        }
    }
    if !parsed_any && state.active_mode.is_none() {
        return GameManagerReadback::Unknown(format!(
            "unrecognized dumpsys game format for '{}'",
            package
        ));
    }
    if !flat_entry.mode.is_empty() {
        if state.active_mode.is_none() {
            state.active_mode = Some(flat_entry.mode.clone());
        }
        state.modes.insert(flat_entry.mode.clone(), flat_entry.clone());
    }
    state.downscale = flat_entry.downscale;
    state.fps = flat_entry.fps;
    state.use_angle = flat_entry.use_angle;
    state.loading_boost_duration = flat_entry.loading_boost_duration;
    state.unpreservable_fields = flat_entry.unpreservable_fields;

    if state.has_any_non_clean_content() {
        GameManagerReadback::KnownOverride(state)
    } else {
        GameManagerReadback::KnownClean
    }
}

/// Builds narrow `cmd game set --downscale disable [--fps <fps>] <pkg>` args.
pub fn build_gamemanager_disable_downscale_args(
    package: &str,
    preserved_fps: Option<&str>,
) -> Result<Vec<String>, String> {
    let pkg = sanitize_package_name(package)?;
    let mut args = vec![
        "game".to_string(),
        "set".to_string(),
        "--downscale".to_string(),
        "disable".to_string(),
    ];
    if let Some(fps) = preserved_fps {
        if !fps.is_empty() {
            args.push("--fps".to_string());
            args.push(fps.to_string());
        }
    }
    args.push(pkg.to_string());
    Ok(args)
}

/// Builds `cmd game set --fps <fps> <pkg>` args (WITHOUT `--downscale disable`) for fallback reapply.
pub fn build_gamemanager_reapply_fps_args(package: &str, fps: &str) -> Result<Vec<String>, String> {
    let pkg = sanitize_package_name(package)?;
    if fps.trim().is_empty() {
        return Err("empty preserved fps value".to_string());
    }
    Ok(vec![
        "game".to_string(),
        "set".to_string(),
        "--fps".to_string(),
        fps.trim().to_string(),
        pkg.to_string(),
    ])
}

/// Checks whether `post` confirms native downscale (`None`) AND preserves EVERY field from `orig`
/// (including `active_mode` for `standard`, `performance`, `battery`, and `custom` across BOTH
/// `KnownClean` and `KnownOverride` branches).
pub fn verify_preserved_after_disable(
    orig: &DumpsysCustomGameState,
    post: &GameManagerReadback,
) -> Result<(), String> {
    if orig.active_mode.is_none() && orig.has_any_non_clean_content() {
        return Err(
            "cannot verify preservation: original active_mode was unknown".to_string(),
        );
    }

    let check_mode = |post_mode: Option<&str>| -> Result<(), String> {
        if let Some(ref exp_m) = orig.active_mode {
            match post_mode {
                Some(got) if got == exp_m.as_str() => Ok(()),
                Some(got) => Err(format!(
                    "preserved active_mode mismatch (expected '{}', live '{}')",
                    exp_m, got
                )),
                None if exp_m == "standard" => Ok(()),
                None => Err(format!(
                    "preserved active_mode '{}' missing after reset",
                    exp_m
                )),
            }
        } else {
            Ok(())
        }
    };

    match post {
        GameManagerReadback::KnownClean => {
            // Do NOT silently treat an explicit Use Angle value (including `false`) as absent
            // in an empty `Modes: {}` / `KnownClean` readback.
            if orig.use_angle.is_some()
                || orig.modes.values().any(|m| m.use_angle.is_some())
            {
                return Err(
                    "explicit Use Angle setting missing from clean readback (refusing to assume equivalence)"
                        .to_string(),
                );
            }
            if orig.effective_fps().is_some()
                || orig.loading_boost_duration.is_some()
                || !orig.unpreservable_fields.is_empty()
                || orig.modes.values().any(|m| {
                    m.fps.is_some()
                        || m.loading_boost_duration.is_some()
                        || !m.unpreservable_fields.is_empty()
                })
            {
                return Err("preserved unrelated GameManager setting vanished after reset".to_string());
            }
            check_mode(Some("standard"))
        }
        GameManagerReadback::KnownOverride(p) => {
            if p.has_active_downscale() {
                return Err(format!(
                    "downscaleFactor still active after reset ({:?})",
                    p.downscale
                        .as_deref()
                        .or_else(|| p.modes.values().find_map(|m| m.downscale.as_deref()))
                ));
            }
            check_mode(p.active_mode.as_deref())?;
            if p.effective_fps() != orig.effective_fps() {
                return Err(format!(
                    "preserved fps mismatch (expected {:?}, live {:?})",
                    orig.effective_fps(),
                    p.effective_fps()
                ));
            }
            // Exact boolean preservation: explicit `Some(false)` or `Some(true)` must match identically.
            if orig.use_angle.is_some() && p.use_angle != orig.use_angle {
                return Err(format!(
                    "preserved useAngle mismatch (expected {:?}, live {:?})",
                    orig.use_angle, p.use_angle
                ));
            }
            if orig.loading_boost_duration.is_some()
                && p.loading_boost_duration != orig.loading_boost_duration
            {
                return Err("preserved loadingBoostDuration missing after reset".to_string());
            }
            if !orig.unpreservable_fields.is_empty()
                && p.unpreservable_fields != orig.unpreservable_fields
            {
                return Err("preserved custom field mismatch after reset".to_string());
            }
            // Verify every unrelated mode entry with explicit settings (including Use Angle:false) survived intact.
            for (mode_id, exp_entry) in &orig.modes {
                if exp_entry.fps.is_some()
                    || exp_entry.use_angle.is_some()
                    || exp_entry.loading_boost_duration.is_some()
                    || !exp_entry.unpreservable_fields.is_empty()
                {
                    let Some(got_entry) = p.modes.get(mode_id) else {
                        return Err(format!(
                            "preserved mode entry '{}' missing after reset",
                            mode_id
                        ));
                    };
                    if got_entry.fps != exp_entry.fps
                        || got_entry.use_angle != exp_entry.use_angle
                        || got_entry.loading_boost_duration != exp_entry.loading_boost_duration
                        || got_entry.unpreservable_fields != exp_entry.unpreservable_fields
                    {
                        return Err(format!(
                            "preserved mode '{}' fields mismatch after reset",
                            mode_id
                        ));
                    }
                }
            }
            Ok(())
        }
        GameManagerReadback::Unknown(r) => Err(format!("readback Unknown: {}", r)),
    }
}

fn preserved_fields_still_intact(
    orig: &DumpsysCustomGameState,
    post: &GameManagerReadback,
) -> bool {
    let GameManagerReadback::KnownOverride(p) = post else {
        return false;
    };
    if p.effective_fps() != orig.effective_fps() {
        return false;
    }
    if orig.active_mode.is_none() && orig.has_any_non_clean_content() {
        return false;
    }
    if orig.active_mode.is_some() && p.active_mode != orig.active_mode {
        return false;
    }
    if orig.use_angle.is_some() && p.use_angle != orig.use_angle {
        return false;
    }
    if orig.loading_boost_duration.is_some()
        && p.loading_boost_duration != orig.loading_boost_duration
    {
        return false;
    }
    if !orig.unpreservable_fields.is_empty() && p.unpreservable_fields != orig.unpreservable_fields
    {
        return false;
    }
    for (mode_id, exp_entry) in &orig.modes {
        if exp_entry.fps.is_some()
            || exp_entry.use_angle.is_some()
            || exp_entry.loading_boost_duration.is_some()
            || !exp_entry.unpreservable_fields.is_empty()
        {
            let Some(got_entry) = p.modes.get(mode_id) else {
                return false;
            };
            if got_entry.fps != exp_entry.fps
                || got_entry.use_angle != exp_entry.use_angle
                || got_entry.loading_boost_duration != exp_entry.loading_boost_duration
                || got_entry.unpreservable_fields != exp_entry.unpreservable_fields
            {
                return false;
            }
        }
    }
    true
}

/// Crash-durable, preservation-checked GameManager `100%` revert procedure:
/// - **Invariant:** NO GameManager mutation command executes until the durable transaction record
///   containing `expected_snapshot` is atomically written + synced to `tx_dir`.
/// - Retries with an existing `expected_snapshot` NEVER short-circuit to `CleanVerified` merely
///   because downscale is gone — every preserved field (`fps`, `active_mode`, etc.) is verified.
/// - If narrow `cmd game set --downscale disable` exits `0` but readback still shows active
///   downscale (with preserved fields intact), falls through to Safe Fallback Preconditions +
///   `cmd game reset <pkg>` + `cmd game set --fps <fps>` (no `--downscale disable`) + mode reapply.
/// - Removes the transaction record ONLY after full readback verification succeeds; if removal
///   fails, returns `PendingRetry` so the record is safely re-verified next startup.
#[allow(clippy::too_many_arguments)]
pub fn revert_gamemanager_downscale_to_native_with_tx<FDump, FExec>(
    package: &str,
    tx_dir: &Path,
    tx_ops: &mut dyn GmTxOps,
    in_memory_expected: Option<&DumpsysCustomGameState>,
    mut dump_game_fn: FDump,
    mut exec_cmd_fn: FExec,
) -> DownscaleRevertOutcome
where
    FDump: FnMut(&str) -> Result<String, String>,
    FExec: FnMut(&[String]) -> Result<(), String>,
{
    let pkg = match sanitize_package_name(package) {
        Ok(p) => p,
        Err(e) => {
            return DownscaleRevertOutcome::PendingRetry {
                reason: e,
                expected: in_memory_expected.cloned(),
            }
        }
    };

    // 0. Load any persisted crash-recovery transaction record BEFORE inspecting/mutating live state.
    let durable_tx = match tx_ops.load_tx(tx_dir, pkg) {
        Ok(opt) => opt,
        Err(e) => {
            // Corrupt / unsupported schema / mismatched package -> Unknown, NO reset, NO clean cache.
            return DownscaleRevertOutcome::PendingRetry {
                reason: format!("Unknown/corrupt GameManager tx for {}: {}", pkg, e),
                expected: None,
            };
        }
    };

    let live_raw = match dump_game_fn(pkg) {
        Ok(s) => s,
        Err(e) => {
            let exp = durable_tx
                .and_then(|t| t.expected_snapshot)
                .or_else(|| in_memory_expected.cloned());
            return DownscaleRevertOutcome::PendingRetry {
                reason: format!("dumpsys game failed for {}: {}", pkg, e),
                expected: exp,
            };
        }
    };
    let live_rb = parse_dumpsys_game_readback(pkg, &live_raw);

    let finish_verified = |tx_ops: &mut dyn GmTxOps, exp: DumpsysCustomGameState| {
        if let Err(e) = tx_ops.remove_tx(tx_dir, pkg) {
            return DownscaleRevertOutcome::PendingRetry {
                reason: format!("tx removal failed after verification on {}: {}", pkg, e),
                expected: Some(exp),
            };
        }
        DownscaleRevertOutcome::CleanVerified
    };

    // Resolve authoritative expected snapshot: durable tx -> in-memory expected -> live readback.
    let had_prior_expected = durable_tx.is_some() || in_memory_expected.is_some();
    let orig = if let Some(tx) = durable_tx {
        match tx.expected_snapshot {
            Some(s) => s,
            None => {
                return DownscaleRevertOutcome::PendingRetry {
                    reason: format!("durable tx missing expected_snapshot for {}", pkg),
                    expected: None,
                }
            }
        }
    } else if let Some(mem) = in_memory_expected {
        mem.clone()
    } else {
        match &live_rb {
            GameManagerReadback::KnownClean => return DownscaleRevertOutcome::CleanVerified,
            GameManagerReadback::Unknown(reason) => {
                return DownscaleRevertOutcome::PendingRetry {
                    reason: reason.clone(),
                    expected: None,
                }
            }
            GameManagerReadback::KnownOverride(st) => {
                if !st.has_active_downscale() {
                    return DownscaleRevertOutcome::CleanVerified;
                }
                st.clone()
            }
        }
    };

    // If resuming a pending transaction and live already shows no active downscale:
    // NEVER short-circuit to CleanVerified — verify EVERY preserved field first!
    if had_prior_expected {
        match &live_rb {
            GameManagerReadback::Unknown(r) => {
                return DownscaleRevertOutcome::PendingRetry {
                    reason: format!("live readback Unknown while verifying tx: {}", r),
                    expected: Some(orig),
                }
            }
            GameManagerReadback::KnownClean => {
                if verify_preserved_after_disable(&orig, &live_rb).is_ok() {
                    return finish_verified(tx_ops, orig);
                }
                // Try restoring missing preservable fields only (no downscale disable needed).
                let can_reapply = !orig.has_unpreservable_settings();
                if can_reapply {
                    if let Some(fps) = orig.effective_fps() {
                        if let Ok(args) = build_gamemanager_reapply_fps_args(pkg, fps) {
                            let _ = exec_cmd_fn(&args);
                        }
                    }
                    if let Some(ref mode) = orig.active_mode {
                        if mode != "standard" {
                            let _ = exec_cmd_fn(&[
                                "game".to_string(),
                                "mode".to_string(),
                                mode.clone(),
                                pkg.to_string(),
                            ]);
                        }
                    }
                    if let Ok(post_raw) = dump_game_fn(pkg) {
                        let post_rb = parse_dumpsys_game_readback(pkg, &post_raw);
                        if verify_preserved_after_disable(&orig, &post_rb).is_ok() {
                            return finish_verified(tx_ops, orig);
                        }
                    }
                }
                return DownscaleRevertOutcome::PendingRetry {
                    reason: "preserved GameManager setting missing after prior reset".to_string(),
                    expected: Some(orig),
                };
            }
            GameManagerReadback::KnownOverride(st) if !st.has_active_downscale() => {
                if verify_preserved_after_disable(&orig, &live_rb).is_ok() {
                    return finish_verified(tx_ops, orig);
                }
                let reason = verify_preserved_after_disable(&orig, &live_rb)
                    .err()
                    .unwrap_or_else(|| "preservation mismatch".to_string());
                return DownscaleRevertOutcome::PendingRetry {
                    reason,
                    expected: Some(orig),
                };
            }
            GameManagerReadback::KnownOverride(_) => {
                // Downscale still active; proceed to durable narrow/fallback flow below.
            }
        }
    }

    // Core invariant: persist durable transaction record BEFORE ANY GameManager mutation command!
    let pre_tx = GameManagerTxRecord {
        schema_version: GM_TX_SCHEMA_VERSION,
        package: pkg.to_string(),
        phase: GmTxPhase::NarrowDisabling,
        expected_snapshot: Some(orig.clone()),
        last_reason: None,
    };
    if let Err(e) = tx_ops.write_atomic_tx(tx_dir, pkg, &pre_tx) {
        return DownscaleRevertOutcome::PendingRetry {
            reason: format!(
                "durable tx persist failed before mutation on {}: {}",
                pkg, e
            ),
            expected: Some(orig),
        };
    }

    // 1. Narrow reset first (preserves unrelated settings).
    let narrow_args = match build_gamemanager_disable_downscale_args(pkg, orig.effective_fps()) {
        Ok(a) => a,
        Err(e) => {
            return DownscaleRevertOutcome::PendingRetry {
                reason: e,
                expected: Some(orig),
            }
        }
    };
    let fallback_trigger_reason = match exec_cmd_fn(&narrow_args) {
        Ok(()) => {
            let post_raw = match dump_game_fn(pkg) {
                Ok(s) => s,
                Err(e) => {
                    return DownscaleRevertOutcome::PendingRetry {
                        reason: format!("post-disable dumpsys game failed: {}", e),
                        expected: Some(orig),
                    }
                }
            };
            let post = parse_dumpsys_game_readback(pkg, &post_raw);
            match verify_preserved_after_disable(&orig, &post) {
                Ok(()) => return finish_verified(tx_ops, orig),
                Err(reason) => {
                    // Only fall through to broad fallback if stale downscale remained active AND
                    // all preserved fields are still intact. Never blindly reset on Unknown or lost fields.
                    let stale_downscale_intact = matches!(&post, GameManagerReadback::KnownOverride(p) if p.has_active_downscale())
                        && preserved_fields_still_intact(&orig, &post);
                    if stale_downscale_intact {
                        reason
                    } else {
                        return DownscaleRevertOutcome::PendingRetry {
                            reason,
                            expected: Some(orig),
                        };
                    }
                }
            }
        }
        Err(narrow_err) => narrow_err,
    };

    // 2. Safe Fallback Preconditions before broad `cmd game reset <pkg>`.
    if orig.has_unpreservable_settings() {
        return DownscaleRevertOutcome::BlockedUnpreservable {
            reason: format!(
                "narrow disable ineffective ({}); broad reset blocked to preserve unrelated settings on {}",
                fallback_trigger_reason, pkg
            ),
            fields: orig.unpreservable_summary(),
            expected: Some(orig),
        };
    }

    // Persist FallbackResetting phase before broad reset.
    let fb_tx = GameManagerTxRecord {
        schema_version: GM_TX_SCHEMA_VERSION,
        package: pkg.to_string(),
        phase: GmTxPhase::FallbackResetting,
        expected_snapshot: Some(orig.clone()),
        last_reason: Some(fallback_trigger_reason),
    };
    if let Err(e) = tx_ops.write_atomic_tx(tx_dir, pkg, &fb_tx) {
        return DownscaleRevertOutcome::PendingRetry {
            reason: format!("durable tx persist failed before broad reset on {}: {}", pkg, e),
            expected: Some(orig),
        };
    }

    // 3. Broad fallback reset (only reachable when every unrelated setting can be safely reapplied).
    let reset_args = vec!["game".to_string(), "reset".to_string(), pkg.to_string()];
    if let Err(e) = exec_cmd_fn(&reset_args) {
        return DownscaleRevertOutcome::PendingRetry {
            reason: format!("cmd game reset {} failed: {}", pkg, e),
            expected: Some(orig),
        };
    }

    // Reapply preserved FPS override using `cmd game set --fps <fps> <pkg>` (NO `--downscale disable`).
    if let Some(fps) = orig.effective_fps() {
        let reapply_fps = match build_gamemanager_reapply_fps_args(pkg, fps) {
            Ok(a) => a,
            Err(e) => {
                return DownscaleRevertOutcome::PendingRetry {
                    reason: e,
                    expected: Some(orig),
                }
            }
        };
        if let Err(e) = exec_cmd_fn(&reapply_fps) {
            return DownscaleRevertOutcome::PendingRetry {
                reason: format!("failed reapplying preserved fps on {}: {}", pkg, e),
                expected: Some(orig),
            };
        }
    }
    // Explicitly reapply preserved non-standard active mode (including `custom`!).
    if let Some(ref mode) = orig.active_mode {
        if mode != "standard" {
            let mode_args = vec![
                "game".to_string(),
                "mode".to_string(),
                mode.clone(),
                pkg.to_string(),
            ];
            if let Err(e) = exec_cmd_fn(&mode_args) {
                return DownscaleRevertOutcome::PendingRetry {
                    reason: format!(
                        "failed reapplying preserved mode '{}' on {}: {}",
                        mode, pkg, e
                    ),
                    expected: Some(orig),
                };
            }
        }
    }

    // Persist VerifyingPreservation phase before readback.
    let ver_tx = GameManagerTxRecord {
        schema_version: GM_TX_SCHEMA_VERSION,
        package: pkg.to_string(),
        phase: GmTxPhase::VerifyingPreservation,
        expected_snapshot: Some(orig.clone()),
        last_reason: None,
    };
    let _ = tx_ops.write_atomic_tx(tx_dir, pkg, &ver_tx);

    // 4. Full readback verification of clean downscale AND every preserved setting (including active_mode).
    let post_raw = match dump_game_fn(pkg) {
        Ok(s) => s,
        Err(e) => {
            return DownscaleRevertOutcome::PendingRetry {
                reason: format!("post-reset dumpsys game failed: {}", e),
                expected: Some(orig),
            }
        }
    };
    let post = parse_dumpsys_game_readback(pkg, &post_raw);
    match verify_preserved_after_disable(&orig, &post) {
        Ok(()) => finish_verified(tx_ops, orig),
        Err(reason) => DownscaleRevertOutcome::PendingRetry {
            reason,
            expected: Some(orig),
        },
    }
}

/// Convenience wrapper for pure unit tests using a temporary transaction directory.
pub fn revert_gamemanager_downscale_to_native_with_ops<FDump, FExec>(
    package: &str,
    dump_game_fn: FDump,
    exec_cmd_fn: FExec,
) -> DownscaleRevertOutcome
where
    FDump: FnMut(&str) -> Result<String, String>,
    FExec: FnMut(&[String]) -> Result<(), String>,
{
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir().join(format!(
        "garnet_gm_tx_helper_{}_{}_{}",
        std::process::id(),
        seq,
        package.replace('.', "_")
    ));
    let mut tx_ops = RealGmTxOps;
    let out = revert_gamemanager_downscale_to_native_with_tx(
        package,
        &tmp_dir,
        &mut tx_ops,
        None,
        dump_game_fn,
        exec_cmd_fn,
    );
    let _ = fs::remove_dir_all(&tmp_dir);
    out
}

/// Restores a previously snapshotted GameManager mode/config via `cmd game` calls.
pub fn restore_gamemanager_snapshot_with_ops<FExec>(
    package: &str,
    snap: &GameModeConfigSnapshot,
    mut exec_cmd_fn: FExec,
) -> Result<(), String>
where
    FExec: FnMut(&[String]) -> Result<(), String>,
{
    let pkg = sanitize_package_name(package)?;
    if let Some(custom) = snap
        .mode_configs
        .iter()
        .find(|m| m.mode == "custom" || m.mode == "4")
    {
        let mut args = vec!["game".to_string(), "set".to_string()];
        if let Some(ref ds) = custom.downscale {
            args.push("--downscale".to_string());
            args.push(ds.clone());
        } else {
            args.push("--downscale".to_string());
            args.push("disable".to_string());
        }
        if let Some(ref fps) = custom.fps {
            args.push("--fps".to_string());
            args.push(fps.clone());
        }
        args.push(pkg.to_string());
        exec_cmd_fn(&args)?;
    } else {
        let reset_args = vec!["game".to_string(), "reset".to_string(), pkg.to_string()];
        exec_cmd_fn(&reset_args)?;
    }
    if !snap.active_mode.is_empty() && snap.active_mode != "standard" && snap.active_mode != "1" {
        let mode_args = vec![
            "game".to_string(),
            "mode".to_string(),
            snap.active_mode.clone(),
            pkg.to_string(),
        ];
        exec_cmd_fn(&mode_args)?;
    }
    Ok(())
}

pub fn restore_gamemanager_snapshot_real(
    package: &str,
    snap: &GameModeConfigSnapshot,
) -> Result<(), String> {
    let cmd = resolve_cmd_binary();
    restore_gamemanager_snapshot_with_ops(package, snap, |args| {
        let out = Command::new(cmd)
            .args(args)
            .output()
            .map_err(|e| format!("cmd {:?}: {}", args, e))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!("cmd {:?} exited {}", args, out.status))
        }
    })
}

/// Applies temporary foreground global display refresh override (`min_refresh_rate`/`peak_refresh_rate`)
/// as a coupled `PairedAndroidSetting` transaction via `JournalManager`.
pub fn apply_display_refresh_override_with_ops<FRead, FWrite>(
    journal: &mut JournalManager,
    target_hz: u32,
    read_fn: FRead,
    write_fn: FWrite,
) -> Result<(), String>
where
    FRead: FnMut(&str) -> Result<String, String>,
    FWrite: FnMut(&str, &str) -> Result<(), String>,
{
    let hz = validate_refresh_override(target_hz)?;
    let hz_s = hz.to_string();
    journal.write_paired_with_ops(
        REFRESH_PAIR_GROUP_KEY,
        "system:min_refresh_rate",
        "system:peak_refresh_rate",
        &hz_s,
        &hz_s,
        read_fn,
        write_fn,
    )
}

pub fn is_valid_zen_mode(raw: &str) -> bool {
    matches!(raw.trim(), "0" | "1" | "2" | "3")
}

/// Builds the Android 16 `cmd notification set_dnd` arguments for `global:zen_mode`.
/// `"1"` -> `priority` (`ZEN_MODE_IMPORTANT_INTERRUPTIONS`), `"0"` -> `off` (`ZEN_MODE_OFF`).
pub fn build_dnd_set_args(value: &str) -> Result<Vec<String>, String> {
    let mode = match value.trim() {
        "1" => "priority",
        "0" => "off",
        other => {
            return Err(format!(
                "Unsupported DND zen_mode target '{}' (allowed: '0', '1')",
                other
            ))
        }
    };
    Ok(vec![
        "notification".to_string(),
        "set_dnd".to_string(),
        mode.to_string(),
    ])
}

pub fn write_dnd_mode_real(value: &str) -> Result<(), String> {
    let args = build_dnd_set_args(value)?;
    let cmd = resolve_cmd_binary();
    let out = Command::new(cmd)
        .args(&args)
        .output()
        .map_err(|e| format!("cmd {:?}: {}", args, e))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("cmd {:?} exited {}", args, out.status))
    }
}

/// Enables priority DND (`zen_mode = 1` via `cmd notification set_dnd priority`) only if
/// currently `0` (`ZEN_MODE_OFF`), journaled as `PersistentAndroidSetting`.
pub fn apply_dnd_during_game_with_ops<FRead, FWrite>(
    journal: &mut JournalManager,
    mut read_fn: FRead,
    mut write_fn: FWrite,
) -> Result<bool, String>
where
    FRead: FnMut() -> Result<String, String>,
    FWrite: FnMut(&str) -> Result<(), String>,
{
    let cur = read_fn()?;
    if cur.trim() != "0" {
        return Ok(false);
    }
    journal.write_controlled_with_ops(
        "global:zen_mode",
        JournalKind::PersistentAndroidSetting,
        "1",
        None,
        read_fn,
        |v| write_fn(v),
    )?;
    Ok(true)
}
