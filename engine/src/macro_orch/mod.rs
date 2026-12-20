pub mod charge_guard;
pub mod containment;
pub mod graphics_api;
pub mod orchestrator;
pub mod per_app;
pub mod preload;
pub mod saturation;
pub mod walt_io;

pub use orchestrator::{
    macro_gate_allows, MacroOps, MacroOrchestrator, MacroReconcileContext, SystemMacroOps,
};

use crate::cpu::core_ctl::discover_cpu_policies;
use crate::game_detection::detector::discover_cgroup_mounts;
use crate::gpu::kgsl::discover_kgsl_capabilities;
use crate::types::MacroCapabilities;

/// Re-probes dynamic CPU policies (`cpufreq/policy*`, `scaling_governor`, and writable `walt/*`
/// tunables) and updates `caps` in place. Returns `true` if governors or tunable sets changed.
pub fn refresh_cpu_policy_caps(caps: &mut MacroCapabilities) -> bool {
    refresh_cpu_policy_caps_from(caps, std::path::Path::new("/sys/devices/system/cpu"))
}

pub fn refresh_cpu_policy_caps_from(
    caps: &mut MacroCapabilities,
    cpu_root: &std::path::Path,
) -> bool {
    let cpu_policies = crate::cpu::core_ctl::discover_cpu_policies_from(cpu_root);
    let mut walt_tunables = Vec::new();
    for pol in &cpu_policies {
        if pol.governor == "walt" {
            for t in &pol.walt_tunables {
                if !walt_tunables.contains(t) {
                    walt_tunables.push(t.clone());
                }
            }
        }
    }
    walt_tunables.sort();
    let walt_available = !walt_tunables.is_empty();
    let changed = caps.cpu_policies != cpu_policies
        || caps.walt_tunables != walt_tunables
        || caps.walt_available != walt_available;
    if changed {
        caps.cpu_policies = cpu_policies;
        caps.walt_tunables = walt_tunables;
        caps.walt_available = walt_available;
    }
    changed
}

/// Probes all standalone macro-orchestration subsystems strictly read-only at startup.
/// Any subsystem whose ROM interface or exact restoration path cannot be verified is reported
/// unavailable rather than forced onto incompatible interfaces.
pub fn probe_macro_capabilities() -> MacroCapabilities {
    let cpu_policies = discover_cpu_policies();
    let kgsl = discover_kgsl_capabilities();
    let cgroup_info = discover_cgroup_mounts();
    let (angle_ok, angle_reason) = graphics_api::probe_angle_availability();
    let (hwui_ok, resetprop_ok, hwui_reason) = graphics_api::probe_hwui_override();
    let (gm_ok, gm_reason) = per_app::probe_gamemanager_downscale();
    let (sat_ok, sat_reason) = saturation::probe_saturation_override();
    let charge = charge_guard::probe_charge_nodes();
    let ufs_read_ahead_paths = walt_io::discover_ufs_read_ahead_paths();

    let mut walt_tunables = Vec::new();
    for pol in &cpu_policies {
        if pol.governor == "walt" {
            for t in &pol.walt_tunables {
                if !walt_tunables.contains(t) {
                    walt_tunables.push(t.clone());
                }
            }
        }
    }
    walt_tunables.sort();

    MacroCapabilities {
        angle_driver_available: angle_ok,
        angle_reason,
        hwui_override_supported: hwui_ok,
        hwui_reason,
        resetprop_available: resetprop_ok,
        gamemanager_downscale_available: gm_ok,
        gamemanager_reason: gm_reason,
        saturation_override_available: sat_ok,
        saturation_reason: sat_reason,
        charge_guard_status: charge.status,
        charge_guard_locked: true,
        charge_nodes: charge.nodes,
        lite_mode_freq_cap_status: per_app::LITE_MODE_UNSUPPORTED_REASON.to_string(),
        stage2_supported: false,
        walt_available: !walt_tunables.is_empty(),
        walt_tunables,
        ufs_read_ahead_paths,
        bg_contention_file: cgroup_info.bg_cgroup_file.clone(),
        bg_contention_version: cgroup_info.version,
        cgroup_info,
        cpu_policies,
        kgsl,
        advised_preload_mib: 0,
        active_macros: Vec::new(),
    }
}
