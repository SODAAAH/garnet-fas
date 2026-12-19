use crate::journal::{JournalKind, JournalManager};
use serde::{Deserialize, Serialize};
use std::process::Command;

pub const LITE_MODE_UNSUPPORTED_REASON: &str =
    "Unsupported — Shared Thermal Control Node (scaling_max_freq never written)";

/// Strict AOSP-documented GameManager downscale ratios (rejects 0.95 and invalid values).
pub const ALLOWED_DOWNSCALE_RATIOS: &[f32] = &[0.60, 0.65, 0.70, 0.75, 0.80, 0.85, 0.90];
pub const ALLOWED_REFRESH_RATES_HZ: &[u32] = &[60, 90, 120];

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
            if let Some(rest) = t.strip_prefix("Current mode:") {
                Some(rest.trim().to_ascii_lowercase())
            } else if t.contains("active") {
                t.split_whitespace().next().map(|s| s.to_ascii_lowercase())
            } else {
                None
            }
        })
        .unwrap_or_else(|| "standard".to_string());

    let mut mode_configs = Vec::new();
    for line in list_configs_out.lines() {
        let t = line.trim();
        if t.is_empty() || !t.contains("mode=") {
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
    let help = Command::new("cmd")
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
    args.push(package.to_string());
    Ok(args)
}

/// Applies temporary foreground global display refresh override (`min_refresh_rate`/`peak_refresh_rate`).
pub fn apply_display_refresh_override_with_ops<FRead, FWrite>(
    journal: &mut JournalManager,
    target_hz: u32,
    mut read_fn: FRead,
    mut write_fn: FWrite,
) -> Result<(), String>
where
    FRead: FnMut(&str) -> Result<String, String>,
    FWrite: FnMut(&str, &str) -> Result<(), String>,
{
    let hz = validate_refresh_override(target_hz)?;
    let hz_s = hz.to_string();
    journal.write_controlled_with_ops(
        "system:min_refresh_rate",
        JournalKind::PersistentAndroidSetting,
        &hz_s,
        None,
        || read_fn("system:min_refresh_rate"),
        |v| write_fn("system:min_refresh_rate", v),
    )?;
    journal.write_controlled_with_ops(
        "system:peak_refresh_rate",
        JournalKind::PersistentAndroidSetting,
        &hz_s,
        None,
        || read_fn("system:peak_refresh_rate"),
        |v| write_fn("system:peak_refresh_rate", v),
    )
}

/// Enables priority DND (`zen_mode = 1`) only if currently `0`, journaled as `PersistentAndroidSetting`.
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
