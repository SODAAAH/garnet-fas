use crate::journal::{JournalKind, JournalManager};
use crate::types::{GlDriverMode, HwuiRendererMode};
use std::process::Command;

pub const ANGLE_PKGS_KEY: &str = "global:angle_gl_driver_selection_pkgs";
pub const ANGLE_VALS_KEY: &str = "global:angle_gl_driver_selection_values";
pub const ANGLE_GROUP_KEY: &str = "paired:angle_gl_driver_selection";
pub const HWUI_RENDERER_PROP: &str = "debug.hwui.renderer";
pub const UNSET_SENTINEL: &str = "__UNSET__";

pub const SYSTEM_ANGLE_EGL_LIB: &str = "/system/lib64/libEGL_angle.so";
pub const SYSTEM_ANGLE_GLES_LIB: &str = "/system/lib64/libGLESv2_angle.so";

/// Evaluates whether per-app ANGLE switching can operate safely on this ROM.
/// Blocks whenever `angle_gl_driver_all_angle == 1`. Accepts ONLY an exact ANGLE APK package
/// (`com.android.angle` / `org.chromium.angle`) OR Android 15/16 system ANGLE shared libraries.
pub fn evaluate_angle_probe_with_libs(
    all_angle_val: &str,
    angle_pkgs_out: &str,
    has_system_angle_libs: bool,
) -> (bool, String) {
    if all_angle_val.trim() == "1" {
        return (
            false,
            "Disabled: global angle_gl_driver_all_angle=1 overrides per-app selection".to_string(),
        );
    }
    let has_exact_angle_pkg = angle_pkgs_out.lines().any(|line| {
        let pkg = line
            .trim()
            .strip_prefix("package:")
            .unwrap_or(line.trim())
            .trim();
        matches!(pkg, "com.android.angle" | "org.chromium.angle")
    });
    if has_exact_angle_pkg {
        return (
            true,
            "Per-app ANGLE driver available via exact ANGLE package (next launch)".to_string(),
        );
    }
    if has_system_angle_libs {
        return (
            true,
            "Per-app ANGLE driver available via system libEGL_angle/libGLESv2_angle (next launch)"
                .to_string(),
        );
    }
    (
        false,
        "Unavailable: no exact ANGLE package (com.android.angle/org.chromium.angle) or system ANGLE libs detected"
            .to_string(),
    )
}

pub fn evaluate_angle_probe(all_angle_val: &str, angle_pkgs_out: &str) -> (bool, String) {
    evaluate_angle_probe_with_libs(all_angle_val, angle_pkgs_out, false)
}

pub fn probe_angle_availability() -> (bool, String) {
    let all_angle = Command::new("settings")
        .args(["get", "global", "angle_gl_driver_all_angle"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let pkgs = Command::new("pm")
        .args(["list", "packages"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    let has_libs = std::path::Path::new(SYSTEM_ANGLE_EGL_LIB).is_file()
        && std::path::Path::new(SYSTEM_ANGLE_GLES_LIB).is_file();
    evaluate_angle_probe_with_libs(&all_angle, &pkgs, has_libs)
}

/// Evaluates whether global `debug.hwui.renderer` override can safely restore original state.
/// When `resetprop` is unavailable and the property is currently unset, fail closed.
pub fn evaluate_hwui_probe(has_resetprop: bool, current_prop: Option<&str>) -> (bool, String) {
    if has_resetprop {
        return (
            true,
            "Global HWUI override available (resetprop --delete verified for unset restore)"
                .to_string(),
        );
    }
    if current_prop.is_some_and(|v| !v.trim().is_empty()) {
        return (
            true,
            "Global HWUI override available (property already set; resetprop unavailable)"
                .to_string(),
        );
    }
    (
        false,
        "Unavailable: resetprop missing and debug.hwui.renderer is unset (cannot restore exact absence)"
            .to_string(),
    )
}

pub fn probe_hwui_override() -> (bool, bool, String) {
    let has_resetprop = crate::journal::find_resetprop_binary().is_some();
    let cur = Command::new("getprop")
        .arg(HWUI_RENDERER_PROP)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());
    let (supported, reason) = evaluate_hwui_probe(has_resetprop, cur.as_deref());
    (supported, has_resetprop, reason)
}

/// Validates and merges a per-app ANGLE selection while preserving all non-target packages.
pub fn build_angle_pair_update(
    cur_pkgs_raw: &str,
    cur_vals_raw: &str,
    package: &str,
    mode: GlDriverMode,
) -> Result<(String, String), String> {
    let split_list = |raw: &str| -> Vec<String> {
        let t = raw.trim();
        if t.is_empty() || t == "null" {
            Vec::new()
        } else {
            t.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        }
    };
    let mut pkgs = split_list(cur_pkgs_raw);
    let mut vals = split_list(cur_vals_raw);
    if pkgs.len() != vals.len() {
        return Err(format!(
            "ANGLE selection mismatch: {} pkgs vs {} values",
            pkgs.len(),
            vals.len()
        ));
    }
    for v in &vals {
        if !matches!(v.as_str(), "default" | "angle" | "native") {
            return Err(format!("Unsupported existing ANGLE driver value '{}'", v));
        }
    }

    let desired = match mode {
        GlDriverMode::Default => None,
        GlDriverMode::Angle => Some("angle"),
        GlDriverMode::Native => Some("native"),
    };

    if let Some(pos) = pkgs.iter().position(|p| p == package) {
        if let Some(d) = desired {
            vals[pos] = d.to_string();
        } else {
            pkgs.remove(pos);
            vals.remove(pos);
        }
    } else if let Some(d) = desired {
        pkgs.push(package.to_string());
        vals.push(d.to_string());
    }

    let out_pkgs = if pkgs.is_empty() {
        "null".to_string()
    } else {
        pkgs.join(",")
    };
    let out_vals = if vals.is_empty() {
        "null".to_string()
    } else {
        vals.join(",")
    };
    Ok((out_pkgs, out_vals))
}

/// Applies per-app ANGLE driver via a single `PairedAndroidSetting` group transaction.
pub fn apply_per_app_angle_with_ops<FRead, FWrite>(
    journal: &mut JournalManager,
    package: &str,
    mode: GlDriverMode,
    mut read_fn: FRead,
    write_fn: FWrite,
) -> Result<(), String>
where
    FRead: FnMut(&str) -> Result<String, String>,
    FWrite: FnMut(&str, &str) -> Result<(), String>,
{
    let cur_pkgs = read_fn(ANGLE_PKGS_KEY)?;
    let cur_vals = read_fn(ANGLE_VALS_KEY)?;
    let (new_pkgs, new_vals) = build_angle_pair_update(&cur_pkgs, &cur_vals, package, mode)?;
    journal.write_paired_with_ops(
        ANGLE_GROUP_KEY,
        ANGLE_PKGS_KEY,
        ANGLE_VALS_KEY,
        &new_pkgs,
        &new_vals,
        read_fn,
        write_fn,
    )
}

/// Maps global HWUI renderer choice to Android `debug.hwui.renderer` string (or unset sentinel).
pub fn hwui_mode_to_prop(mode: HwuiRendererMode) -> &'static str {
    match mode {
        HwuiRendererMode::Default => UNSET_SENTINEL,
        HwuiRendererMode::SkiaGl => "skiagl",
        HwuiRendererMode::SkiaVk => "skiavk",
    }
}

/// Applies global launch-time `debug.hwui.renderer` override as `EphemeralProp`, distinguishing
/// an unset property (`__UNSET__`) from an explicitly set value. Refuses to write when `resetprop`
/// is unavailable and the property was originally unset.
pub fn apply_global_hwui_override_with_ops<FRead, FWrite>(
    journal: &mut JournalManager,
    mode: HwuiRendererMode,
    mut read_fn: FRead,
    mut write_fn: FWrite,
) -> Result<(), String>
where
    FRead: FnMut() -> Result<Option<String>, String>,
    FWrite: FnMut(Option<&str>) -> Result<(), String>,
{
    apply_global_hwui_override_checked_with_ops(journal, mode, true, &mut read_fn, &mut write_fn)
}

pub fn apply_global_hwui_override_checked_with_ops<FRead, FWrite>(
    journal: &mut JournalManager,
    mode: HwuiRendererMode,
    has_resetprop: bool,
    mut read_fn: FRead,
    mut write_fn: FWrite,
) -> Result<(), String>
where
    FRead: FnMut() -> Result<Option<String>, String>,
    FWrite: FnMut(Option<&str>) -> Result<(), String>,
{
    let live_opt = read_fn()?;
    let (allowed, reason) = evaluate_hwui_probe(has_resetprop, live_opt.as_deref());
    if !allowed {
        return Err(reason);
    }
    let target = hwui_mode_to_prop(mode);
    if target == UNSET_SENTINEL && !has_resetprop {
        return Err("Cannot delete debug.hwui.renderer: resetprop unavailable".to_string());
    }
    journal.write_controlled_with_ops(
        HWUI_RENDERER_PROP,
        JournalKind::EphemeralProp,
        target,
        None,
        || {
            Ok(read_fn()?
                .map(|s| if s.is_empty() { String::new() } else { s })
                .unwrap_or_else(|| UNSET_SENTINEL.to_string()))
        },
        |v| {
            if v == UNSET_SENTINEL {
                write_fn(None)
            } else {
                write_fn(Some(v))
            }
        },
    )
}
