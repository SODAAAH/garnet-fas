use crate::journal::{JournalKind, JournalManager};
use std::process::Command;

pub const SATURATION_PROP: &str = "persist.sys.sf.color_saturation";
pub const SATURATION_RUNTIME_KEY: &str = "sf_runtime:transaction_1022_saturation";
pub const SATURATION_PRESETS: &[f32] = &[0.90, 1.00, 1.15, 1.30];

pub fn validate_saturation_multiplier(val: f32) -> Result<f32, String> {
    if val.is_finite() && (0.70..=1.50).contains(&val) {
        Ok((val * 100.0).round() / 100.0)
    } else {
        Err(format!(
            "Display saturation multiplier {:.2} outside allowed range 0.70..=1.50",
            val
        ))
    }
}

/// Evaluates whether BOTH persistent property and runtime SurfaceFlinger saturation read-back
/// are supported. If either cannot be read back reliably, returns unavailable (fails closed).
pub fn evaluate_saturation_probe(
    prop_readable: bool,
    runtime_readback_supported: bool,
) -> (bool, String) {
    if !prop_readable {
        return (
            false,
            "Locked: persist.sys.sf.color_saturation unavailable".to_string(),
        );
    }
    if !runtime_readback_supported {
        return (
            false,
            "Locked: runtime SurfaceFlinger transaction 1022 read-back unavailable (cannot guarantee exact restore)".to_string(),
        );
    }
    (
        true,
        "Display Saturation Override available (custom global multiplier)".to_string(),
    )
}

pub fn probe_saturation_override() -> (bool, String) {
    let prop_ok = Command::new("getprop")
        .arg(SATURATION_PROP)
        .output()
        .is_ok_and(|o| o.status.success());
    // Without a verified runtime read-back mechanism for SurfaceFlinger tx 1022, fail closed
    evaluate_saturation_probe(prop_ok, false)
}

/// Applies Display Saturation Override journaling `persist.sys.sf.color_saturation` as
/// `PersistentProp` (restored across reboot!) and runtime SF tx 1022 separately as `EphemeralProp`.
/// Never assumes original saturation is `1.00`.
pub fn apply_saturation_override_with_ops<FReadP, FWriteP, FReadR, FWriteR>(
    journal: &mut JournalManager,
    multiplier: f32,
    read_prop: FReadP,
    write_prop: FWriteP,
    read_runtime: FReadR,
    write_runtime: FWriteR,
) -> Result<(), String>
where
    FReadP: FnMut() -> Result<String, String>,
    FWriteP: FnMut(&str) -> Result<(), String>,
    FReadR: FnMut() -> Result<String, String>,
    FWriteR: FnMut(&str) -> Result<(), String>,
{
    let m = validate_saturation_multiplier(multiplier)?;
    let target = format!("{:.2}", m);
    journal.write_controlled_with_ops(
        SATURATION_PROP,
        JournalKind::PersistentProp,
        &target,
        None,
        read_prop,
        write_prop,
    )?;
    journal.write_controlled_with_ops(
        SATURATION_RUNTIME_KEY,
        JournalKind::EphemeralProp,
        &target,
        None,
        read_runtime,
        write_runtime,
    )
}
