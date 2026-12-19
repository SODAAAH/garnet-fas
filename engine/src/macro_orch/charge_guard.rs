use crate::types::ChargeNodeStatus;
use std::path::Path;

pub const CHARGE_GUARD_STATUS_LOCKED: &str = "Unsupported / Not Device Validated";

const CANDIDATE_NODES: &[(&str, &str, &str)] = &[
    (
        "night_charging",
        "/sys/class/power_supply/battery/night_charging",
        "Unvalidated (Requires Device-Specific Validation)",
    ),
    (
        "charge_control_limit",
        "/sys/class/power_supply/battery/charge_control_limit",
        "ChargingCurrentLimitMicroAmps (NOT charger pass-through)",
    ),
    (
        "battery_charging_enabled",
        "/sys/class/power_supply/battery/battery_charging_enabled",
        "DoNotAutoTest (Unvalidated)",
    ),
    (
        "input_suspend",
        "/sys/class/power_supply/battery/input_suspend",
        "UnsafeForAutoBypass (Never automatically activate or test)",
    ),
];

#[derive(Debug, Clone)]
pub struct ChargeProbeReport {
    pub status: String,
    pub locked: bool,
    pub nodes: Vec<ChargeNodeStatus>,
}

/// Pure read-only discovery & safety classification of candidate charge nodes.
/// Never writes to any node and never implements an auto-authorizing bypass test.
pub fn probe_charge_nodes_from(battery_dir: &Path) -> ChargeProbeReport {
    let mut nodes = Vec::with_capacity(CANDIDATE_NODES.len());
    for &(name, full_path, classification) in CANDIDATE_NODES {
        let local_path = battery_dir.join(name);
        let present = local_path.exists();
        nodes.push(ChargeNodeStatus {
            name: name.to_string(),
            path: full_path.to_string(),
            classification: classification.to_string(),
            present,
        });
    }
    ChargeProbeReport {
        status: CHARGE_GUARD_STATUS_LOCKED.to_string(),
        locked: true,
        nodes,
    }
}

pub fn probe_charge_nodes() -> ChargeProbeReport {
    probe_charge_nodes_from(Path::new("/sys/class/power_supply/battery"))
}
