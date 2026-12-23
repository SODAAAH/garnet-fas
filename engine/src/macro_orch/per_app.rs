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

/// Complete parsed custom GameManager state from `dumpsys game` for a single package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DumpsysCustomGameState {
    pub active_mode: Option<String>,
    pub downscale: Option<String>,
    pub fps: Option<String>,
    pub use_angle: Option<bool>,
    pub loading_boost_duration: Option<i64>,
    /// Any unrelated custom fields that are unknown, malformed, or lack a verified reapply flag.
    pub unpreservable_fields: Vec<String>,
}

impl DumpsysCustomGameState {
    pub fn has_active_downscale(&self) -> bool {
        self.downscale.is_some()
    }

    pub fn has_unpreservable_settings(&self) -> bool {
        !self.unpreservable_fields.is_empty()
            || self.use_angle == Some(true)
            || self.loading_boost_duration.is_some()
            || matches!(
                self.active_mode.as_deref(),
                Some(m) if !matches!(m, "standard" | "performance" | "battery" | "custom")
            )
    }

    pub fn unpreservable_summary(&self) -> Vec<String> {
        let mut out = self.unpreservable_fields.clone();
        if self.use_angle == Some(true) {
            out.push("useAngle=true".to_string());
        }
        if let Some(d) = self.loading_boost_duration {
            out.push(format!("loadingBoostDuration={}", d));
        }
        if let Some(ref m) = self.active_mode {
            if !matches!(m.as_str(), "standard" | "performance" | "battery" | "custom") {
                out.push(format!("active_mode={}", m));
            }
        }
        out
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

/// Outcome of reverting a package's GameManager downscale back to `100%` (native).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownscaleRevertOutcome {
    CleanVerified,
    BlockedUnpreservable {
        reason: String,
        fields: Vec<String>,
    },
    PendingRetry {
        reason: String,
    },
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
    candidate.trim().trim_matches(|c| c == '[' || c == ']' || c == ',' || c == ':') == target_pkg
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

fn parse_dumpsys_kv_entry(
    state: &mut DumpsysCustomGameState,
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
            if state.active_mode.is_none() || norm == "custom" {
                state.active_mode = Some(norm);
            }
        }
        "scaling" | "downscale" | "downscalefactor" => {
            state.downscale = parse_normalized_downscale_field(v)?;
        }
        "fps" => {
            if v.is_empty() || v == "0" || v == "-1" || v.eq_ignore_ascii_case("none") {
                state.fps = None;
            } else {
                let n = v
                    .parse::<u32>()
                    .map_err(|_| format!("malformed fps field '{}'", v))?;
                if n == 0 || n > 240 {
                    return Err(format!("out-of-range fps field '{}'", v));
                }
                state.fps = Some(n.to_string());
            }
        }
        "use angle" | "useangle" => {
            if v.eq_ignore_ascii_case("true") {
                state.use_angle = Some(true);
            } else if v.eq_ignore_ascii_case("false") {
                state.use_angle = Some(false);
            } else {
                return Err(format!("malformed useAngle field '{}'", v));
            }
        }
        "loading boost duration" | "loadingboostduration" => {
            let n = v
                .parse::<i64>()
                .map_err(|_| format!("malformed loadingBoostDuration '{}'", v))?;
            if n > 0 {
                state.loading_boost_duration = Some(n);
            }
        }
        other => {
            if !other.is_empty() {
                state
                    .unpreservable_fields
                    .push(format!("{}={}", raw_key.trim(), v));
            }
        }
    }
    Ok(())
}

/// Parses live `dumpsys game` output strictly for `package` into `KnownClean` / `KnownOverride` / `Unknown`.
/// Supports Android 14–16 AOSP `[Name:<pkg> ... Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:false,Fps:60,Loading Boost Duration:-1]}]`
/// and structured `pkg` sections with `key: value` / `key=value` fields.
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

    // Collect exact package sections.
    let mut matched_lines: Vec<&str> = Vec::new();
    let lines: Vec<&str> = raw_output.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        let ll = line.to_ascii_lowercase();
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
        let is_header = is_aosp_name
            || (line.starts_with(package)
                && line[package.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c == ':' || c == ' ' || c == ']' || c == '\t'));
        if is_header {
            matched_lines.push(line);
        }
        i += 1;
    }

    if matched_lines.is_empty() {
        return GameManagerReadback::Unknown(format!(
            "missing package section for '{}' in dumpsys game output",
            package
        ));
    }
    if matched_lines.len() > 1 {
        return GameManagerReadback::Unknown(format!(
            "ambiguous duplicate sections ({}) for '{}' in dumpsys game output",
            matched_lines.len(),
            package
        ));
    }

    let section = matched_lines[0];
    let mut state = DumpsysCustomGameState::default();

    // Parse active mode if present before Modes: {...}
    let sl = section.to_ascii_lowercase();
    if let Some(cm_idx) = sl.find("current mode:") {
        let rest = &section[cm_idx + "current mode:".len()..];
        let tok = rest
            .split([',', ' ', ']'])
            .find(|s| !s.is_empty())
            .unwrap_or("");
        if !tok.is_empty() {
            state.active_mode = Some(normalize_gamemanager_mode(tok));
        }
    }

    // Extract inner mode config block if `Modes:` is present
    let config_slice = if let Some(m_idx) = sl.find("modes:") {
        let after = &section[m_idx + 6..].trim();
        if let Some(b_start) = after.find('{') {
            let b_end = after.rfind('}').unwrap_or(after.len());
            after[b_start + 1..b_end].trim()
        } else {
            after
        }
    } else {
        section
    };

    // If `Modes: {}` (empty) or explicit `no override` / `none`, it is KnownClean.
    let cl = config_slice.to_ascii_lowercase();
    if config_slice.is_empty() || cl == "none" || cl == "no overrides" || cl == "default" {
        return GameManagerReadback::KnownClean;
    }

    // Parse any `[...]` mode entry blocks (AOSP format) or flat comma-separated key:val / key=val.
    let mut parsed_any_field = false;
    let mut rest = config_slice;
    let mut saw_bracket_blocks = false;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']') else {
            return GameManagerReadback::Unknown(format!(
                "malformed unclosed '[' in dumpsys game output for '{}'",
                package
            ));
        };
        saw_bracket_blocks = true;
        let inner = &rest[open + 1..open + close];
        for part in inner.split(',') {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            let kv = p.split_once(':').or_else(|| p.split_once('='));
            let Some((k, v)) = kv else {
                return GameManagerReadback::Unknown(format!(
                    "malformed field '{}' in dumpsys game output for '{}'",
                    p, package
                ));
            };
            if let Err(e) = parse_dumpsys_kv_entry(&mut state, k, v) {
                return GameManagerReadback::Unknown(e);
            }
            parsed_any_field = true;
        }
        rest = &rest[open + close + 1..];
    }

    if !saw_bracket_blocks {
        // Strip leading `[Name:<pkg>` / `<pkg>:` prefix when parsing flat format
        let flat = if let Some(after_colon) = config_slice
            .strip_prefix(package)
            .and_then(|s| s.strip_prefix(':'))
        {
            after_colon.trim()
        } else {
            config_slice.trim()
        };
        let fl = flat.to_ascii_lowercase();
        if flat.is_empty() || fl == "none" || fl == "clean" || fl == "default" {
            return GameManagerReadback::KnownClean;
        }
        for part in flat.split(',') {
            let p = part.trim().trim_matches(|c| c == '[' || c == ']');
            if p.is_empty() {
                continue;
            }
            let pl = p.to_ascii_lowercase();
            if pl.starts_with("name:") || pl.starts_with("current mode:") {
                continue;
            }
            let kv = p.split_once('=').or_else(|| p.split_once(':'));
            let Some((k, v)) = kv else {
                return GameManagerReadback::Unknown(format!(
                    "unsupported or malformed field '{}' in dumpsys game output for '{}'",
                    p, package
                ));
            };
            if let Err(e) = parse_dumpsys_kv_entry(&mut state, k, v) {
                return GameManagerReadback::Unknown(e);
            }
            parsed_any_field = true;
        }
    }

    if !parsed_any_field && state.active_mode.is_none() {
        return GameManagerReadback::Unknown(format!(
            "unrecognized dumpsys game format for '{}'",
            package
        ));
    }

    if state.downscale.is_none()
        && state.fps.is_none()
        && state.use_angle != Some(true)
        && state.loading_boost_duration.is_none()
        && state.unpreservable_fields.is_empty()
        && matches!(state.active_mode.as_deref(), None | Some("standard"))
    {
        GameManagerReadback::KnownClean
    } else {
        GameManagerReadback::KnownOverride(state)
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

fn verify_preserved_after_disable(
    orig: &DumpsysCustomGameState,
    post: &GameManagerReadback,
) -> Result<(), String> {
    match post {
        GameManagerReadback::KnownClean => {
            if orig.fps.is_some()
                || orig.use_angle == Some(true)
                || orig.loading_boost_duration.is_some()
                || !orig.unpreservable_fields.is_empty()
            {
                Err("preserved unrelated GameManager setting vanished after reset".to_string())
            } else {
                Ok(())
            }
        }
        GameManagerReadback::KnownOverride(p) => {
            if p.has_active_downscale() {
                return Err(format!(
                    "downscaleFactor still active after reset ({:?})",
                    p.downscale
                ));
            }
            if p.fps != orig.fps {
                return Err(format!(
                    "preserved fps mismatch (expected {:?}, live {:?})",
                    orig.fps, p.fps
                ));
            }
            if orig.use_angle == Some(true) && p.use_angle != Some(true) {
                return Err("preserved useAngle=true missing after reset".to_string());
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
            if let Some(ref m) = orig.active_mode {
                if m != "standard" && m != "custom" && p.active_mode.as_deref() != Some(m.as_str())
                {
                    return Err(format!(
                        "preserved game mode mismatch (expected '{}', live {:?})",
                        m, p.active_mode
                    ));
                }
            }
            Ok(())
        }
        GameManagerReadback::Unknown(r) => Err(format!("readback Unknown: {}", r)),
    }
}

/// Safely reverts `package` downscale back to `100%` native:
/// - `KnownClean` -> `CleanVerified` (zero writes).
/// - `Unknown` -> `PendingRetry` (never treated as clean!).
/// - Narrow `cmd game set --downscale disable [--fps <fps>] <pkg>` tried first with readback verify.
/// - Fallback `cmd game reset <pkg>` ONLY runs if all unrelated custom settings can be safely
///   reapplied and verified via readback; otherwise returns `BlockedUnpreservable` without resetting.
pub fn revert_gamemanager_downscale_to_native_with_ops<FDump, FExec>(
    package: &str,
    mut dump_game_fn: FDump,
    mut exec_cmd_fn: FExec,
) -> DownscaleRevertOutcome
where
    FDump: FnMut(&str) -> Result<String, String>,
    FExec: FnMut(&[String]) -> Result<(), String>,
{
    let pkg = match sanitize_package_name(package) {
        Ok(p) => p,
        Err(e) => return DownscaleRevertOutcome::PendingRetry { reason: e },
    };

    let raw = match dump_game_fn(pkg) {
        Ok(s) => s,
        Err(e) => {
            return DownscaleRevertOutcome::PendingRetry {
                reason: format!("dumpsys game failed for {}: {}", pkg, e),
            }
        }
    };

    let orig = match parse_dumpsys_game_readback(pkg, &raw) {
        GameManagerReadback::KnownClean => return DownscaleRevertOutcome::CleanVerified,
        GameManagerReadback::Unknown(reason) => {
            return DownscaleRevertOutcome::PendingRetry { reason }
        }
        GameManagerReadback::KnownOverride(st) => {
            if !st.has_active_downscale() {
                return DownscaleRevertOutcome::CleanVerified;
            }
            st
        }
    };

    // 1. Narrow reset first (preserves unrelated settings).
    let narrow_args = match build_gamemanager_disable_downscale_args(pkg, orig.fps.as_deref()) {
        Ok(a) => a,
        Err(e) => return DownscaleRevertOutcome::PendingRetry { reason: e },
    };
    match exec_cmd_fn(&narrow_args) {
        Ok(()) => {
            let post_raw = match dump_game_fn(pkg) {
                Ok(s) => s,
                Err(e) => {
                    return DownscaleRevertOutcome::PendingRetry {
                        reason: format!("post-disable dumpsys game failed: {}", e),
                    }
                }
            };
            let post = parse_dumpsys_game_readback(pkg, &post_raw);
            return match verify_preserved_after_disable(&orig, &post) {
                Ok(()) => DownscaleRevertOutcome::CleanVerified,
                Err(reason) => DownscaleRevertOutcome::PendingRetry { reason },
            };
        }
        Err(narrow_err) => {
            // 2. Safe Fallback Preconditions before broad `cmd game reset <pkg>`.
            if orig.has_unpreservable_settings() {
                return DownscaleRevertOutcome::BlockedUnpreservable {
                    reason: format!(
                        "narrow disable failed ({}); broad reset blocked to preserve unrelated settings on {}",
                        narrow_err, pkg
                    ),
                    fields: orig.unpreservable_summary(),
                };
            }
        }
    }

    // 3. Broad fallback reset (only reachable when every unrelated setting is safely reapplyable).
    let reset_args = vec!["game".to_string(), "reset".to_string(), pkg.to_string()];
    if let Err(e) = exec_cmd_fn(&reset_args) {
        return DownscaleRevertOutcome::PendingRetry {
            reason: format!("cmd game reset {} failed: {}", pkg, e),
        };
    }

    // Reapply preserved FPS override if present.
    if orig.fps.is_some() {
        let reapply_fps = match build_gamemanager_disable_downscale_args(pkg, orig.fps.as_deref()) {
            Ok(a) => a,
            Err(e) => return DownscaleRevertOutcome::PendingRetry { reason: e },
        };
        if let Err(e) = exec_cmd_fn(&reapply_fps) {
            return DownscaleRevertOutcome::PendingRetry {
                reason: format!("failed reapplying preserved fps on {}: {}", pkg, e),
            };
        }
    }
    // Reapply preserved non-standard active mode if present.
    if let Some(ref mode) = orig.active_mode {
        if mode != "standard" && !(mode == "custom" && orig.fps.is_some()) {
            let mode_args = vec![
                "game".to_string(),
                "mode".to_string(),
                mode.clone(),
                pkg.to_string(),
            ];
            if let Err(e) = exec_cmd_fn(&mode_args) {
                return DownscaleRevertOutcome::PendingRetry {
                    reason: format!("failed reapplying preserved mode '{}' on {}: {}", mode, pkg, e),
                };
            }
        }
    }

    // 4. Full readback verification of clean downscale AND every preserved setting.
    let post_raw = match dump_game_fn(pkg) {
        Ok(s) => s,
        Err(e) => {
            return DownscaleRevertOutcome::PendingRetry {
                reason: format!("post-reset dumpsys game failed: {}", e),
            }
        }
    };
    let post = parse_dumpsys_game_readback(pkg, &post_raw);
    match verify_preserved_after_disable(&orig, &post) {
        Ok(()) => DownscaleRevertOutcome::CleanVerified,
        Err(reason) => DownscaleRevertOutcome::PendingRetry { reason },
    }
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
