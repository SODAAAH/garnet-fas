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

/// Applies GameManager downscale with lossless journaled `list-modes`/`list-configs` snapshot
/// and `--fps` preservation. Fails closed if the ROM output cannot be parsed cleanly.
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
    let (modes_out, configs_out) = list_fn(pkg)?;
    let snap = parse_gamemanager_snapshot(&modes_out, &configs_out)?;
    let existing_fps = snap
        .mode_configs
        .iter()
        .find(|m| m.mode == "custom" || m.mode == "4")
        .and_then(|m| m.fps.as_deref());
    let args = build_gamemanager_set_args(pkg, ratio, existing_fps)?;
    let snap_json = serde_json::to_string(&snap)
        .map_err(|e| format!("serialize GameManager snapshot: {}", e))?;
    let intended_json = format!("downscale:{:.2}", validate_downscale_ratio(ratio)?);
    let key = format!("gamemanager:{}", pkg);

    // Record exact pre-change snapshot via WAL before executing `cmd game set`.
    let applied_marker = std::cell::Cell::new(false);
    journal.write_controlled_with_ops(
        &key,
        JournalKind::PersistentAndroidSetting,
        &intended_json,
        None,
        || {
            if applied_marker.get() {
                Ok(intended_json.clone())
            } else {
                Ok(snap_json.clone())
            }
        },
        |_| {
            exec_cmd_fn(&args)?;
            applied_marker.set(true);
            Ok(())
        },
    )?;
    Ok(snap)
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
    restore_gamemanager_snapshot_with_ops(package, snap, |args| {
        let out = Command::new("cmd")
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
