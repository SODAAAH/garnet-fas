use crate::config::{HardwareConfig, ThreadClassificationConfig};
use crate::cpu::core_ctl::apply_big_core_floor_at;
use crate::cpu::uclamp::{
    apply_task_uclamp_cached_with_caps, apply_top_app_cgroup_uclamp, restore_task_uclamp_tids,
    restore_task_uclamp_tracked, write_backup_atomic, CachedGameTids, SysfsSnapshotGuard,
    TaskUclampOutcome, TrackedTidMap,
};
use crate::gpu::kgsl::apply_gpu_min_freq;
use crate::journal::{read_real_target, write_real_target, JournalKind, JournalManager};
use crate::types::{
    ActuationPlan, AzProfile, AzState, ControllerState, CpuTopologyInfo, GpuTelemetry,
    OperatingMode, OwnershipMode,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverrideBackup {
    pub nodes: HashMap<String, String>,
    #[serde(default)]
    pub tids: Vec<i32>,
}

/// Abstract backend so HardwareArbiter is 100% unit-testable without real sysfs.
pub trait HardwareBackend {
    fn apply_task_uclamp(&mut self, pid: u32, threads: &[String], min: u32, max: u32) -> usize;
    fn apply_task_uclamp_v2(
        &mut self,
        pid: u32,
        _now_ms: u64,
        threads: &[String],
        _rules: &ThreadClassificationConfig,
        min: u32,
        max: u32,
    ) -> TaskUclampOutcome {
        let count = self.apply_task_uclamp(pid, threads, min, max);
        TaskUclampOutcome {
            syscalls_updated: count,
            clamped_tids_count: count,
            clamped_thread_names: Vec::new(),
            effective_uclamp_min: if count > 0 { min } else { 0 },
            write_failed: false,
            thread_stats: Vec::new(),
            warnings: Vec::new(),
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn apply_task_uclamp_v3(
        &mut self,
        pid: u32,
        now_ms: u64,
        threads: &[String],
        rules: &ThreadClassificationConfig,
        min: u32,
        max: u32,
        _tier2_cap: Option<u32>,
        _tier3_cap: Option<u32>,
    ) -> TaskUclampOutcome {
        self.apply_task_uclamp_v2(pid, now_ms, threads, rules, min, max)
    }
    fn restore_task_uclamp(&mut self) {}
    fn apply_cgroup_uclamp(&mut self, min: u32, latency_sensitive: bool) -> Result<(), String>;
    fn apply_big_core_floor(&mut self, min_cpus: u32) -> Result<(), String>;
    fn apply_big_core_floor_with_topology(
        &mut self,
        min_cpus: u32,
        _topology: &CpuTopologyInfo,
    ) -> Result<(), String> {
        self.apply_big_core_floor(min_cpus)
    }
    fn apply_gpu_min_freq(
        &mut self,
        min_hz: u64,
        thermal_pwrlevel: u32,
        max_hz: u64,
    ) -> Result<(), String>;
    fn readback_controls(&self) -> (Option<f32>, Option<u32>) {
        (None, None)
    }
    fn readback_controls_with_topology(
        &self,
        _topology: &CpuTopologyInfo,
    ) -> (Option<f32>, Option<u32>) {
        self.readback_controls()
    }
    fn restore_all(&mut self) -> Vec<String>;
    fn has_active_overrides(&self) -> bool;

    fn apply_cgroup_uclamp_journaled(
        &mut self,
        _journal: &mut JournalManager,
        min: u32,
        latency_sensitive: bool,
    ) -> Result<(), String> {
        self.apply_cgroup_uclamp(min, latency_sensitive)
    }

    fn apply_big_core_floor_journaled(
        &mut self,
        _journal: &mut JournalManager,
        min_cpus: u32,
        topology: &CpuTopologyInfo,
    ) -> Result<(), String> {
        self.apply_big_core_floor_with_topology(min_cpus, topology)
    }

    fn apply_gpu_min_freq_journaled(
        &mut self,
        _journal: &mut JournalManager,
        min_hz: u64,
        thermal_pwrlevel: u32,
        max_hz: u64,
    ) -> Result<(), String> {
        self.apply_gpu_min_freq(min_hz, thermal_pwrlevel, max_hz)
    }

    fn restore_all_journaled(&mut self, _journal: &mut JournalManager) -> Vec<String> {
        self.restore_all()
    }
}

pub struct SysfsHardwareBackend {
    guard: SysfsSnapshotGuard,
    backup_path: Option<String>,
    tracked_tids: TrackedTidMap,
    tid_cache: CachedGameTids,
    journaled_paths: HashSet<String>,
    last_written_journaled: HashMap<String, String>,
}

impl SysfsHardwareBackend {
    pub fn new(backup_path: Option<String>) -> Self {
        Self {
            guard: SysfsSnapshotGuard::default(),
            backup_path,
            tracked_tids: HashMap::new(),
            tid_cache: CachedGameTids::default(),
            journaled_paths: HashSet::new(),
            last_written_journaled: HashMap::new(),
        }
    }

    fn write_sysfs_journaled(
        &mut self,
        journal: &mut JournalManager,
        path: &str,
        value: &str,
    ) -> Result<(), String> {
        if !Path::new(path).exists() {
            return Ok(());
        }
        if self.last_written_journaled.get(path).map(String::as_str) == Some(value) {
            return Ok(());
        }
        journal.write_controlled_with_ops(
            path,
            JournalKind::EphemeralSysfs,
            value,
            None,
            || {
                fs::read_to_string(path)
                    .map(|s| s.trim().to_string())
                    .map_err(|e| format!("read {}: {}", path, e))
            },
            |v| fs::write(path, v).map_err(|e| format!("write {}: {}", path, e)),
        )?;
        self.journaled_paths.insert(path.to_string());
        self.last_written_journaled
            .insert(path.to_string(), value.to_string());
        Ok(())
    }

    fn restore_sysfs_path_journaled(
        &mut self,
        journal: &mut JournalManager,
        path: &str,
    ) -> Result<(), String> {
        if !self.journaled_paths.remove(path) {
            return Ok(());
        }
        self.last_written_journaled.remove(path);
        journal
            .restore_entry_with_ops(
                path,
                |entry, target| read_real_target(entry.kind, target),
                |entry, target, val| write_real_target(entry.kind, target, val),
            )
            .map(|_| ())
    }

    fn persist_backup(&self) {
        if let Some(ref bp) = self.backup_path {
            if let Ok(json) = serde_json::to_string(&OverrideBackup {
                nodes: self.guard.snapshot_map(),
                tids: self.tracked_tids.keys().copied().collect(),
            }) {
                let _ = write_backup_atomic(Path::new(bp), json.as_bytes());
            }
        }
    }

    fn clear_backup(&self) {
        if let Some(ref bp) = self.backup_path {
            let _ = fs::remove_file(bp);
        }
    }

    pub const ALLOWED_SYSFS_PREFIXES: &'static [&'static str] = &[
        "/sys/devices/system/cpu/",
        "/sys/class/kgsl/kgsl-3d0/",
        "/dev/cpuctl/",
    ];

    /// Recovers stale overrides left on disk if a previous daemon process was killed via SIGKILL
    /// or during uninstallation without relying on hardcoded defaults.
    /// Validates every path against `ALLOWED_SYSFS_PREFIXES` and preserves the backup file on error.
    pub fn recover_from_crash_backup(backup_path: &Path) -> Vec<String> {
        Self::recover_from_crash_backup_with_allowlist(backup_path, Self::ALLOWED_SYSFS_PREFIXES)
    }

    pub fn recover_from_crash_backup_with_allowlist(
        backup_path: &Path,
        allowed_prefixes: &[&str],
    ) -> Vec<String> {
        let mut errs = Vec::new();
        let Ok(raw) = fs::read_to_string(backup_path) else {
            return errs;
        };
        if let Ok(backup) = serde_json::from_str::<OverrideBackup>(&raw) {
            for (path, orig) in backup.nodes {
                let is_allowed = !path.contains("..")
                    && !path.contains('\0')
                    && allowed_prefixes.iter().any(|p| path.starts_with(p));
                if !is_allowed {
                    errs.push(format!(
                        "refused crash restore for disallowed path: {}",
                        path
                    ));
                    continue;
                }
                if Path::new(&path).exists() {
                    if let Err(e) = fs::write(&path, &orig) {
                        errs.push(format!("crash restore {}={}: {}", path, orig, e));
                    }
                }
            }
            if !backup.tids.is_empty() {
                let _ = restore_task_uclamp_tids(&backup.tids);
            }
        } else {
            errs.push(format!(
                "malformed crash backup JSON at {}; preserving file for inspection",
                backup_path.display()
            ));
        }
        if errs.is_empty() {
            let _ = fs::remove_file(backup_path);
        }
        errs
    }
}

impl HardwareBackend for SysfsHardwareBackend {
    fn apply_task_uclamp(&mut self, pid: u32, threads: &[String], min: u32, max: u32) -> usize {
        self.apply_task_uclamp_v2(
            pid,
            0,
            threads,
            &ThreadClassificationConfig::default(),
            min,
            max,
        )
        .syscalls_updated
    }

    fn apply_task_uclamp_v2(
        &mut self,
        pid: u32,
        now_ms: u64,
        threads: &[String],
        rules: &ThreadClassificationConfig,
        min: u32,
        max: u32,
    ) -> TaskUclampOutcome {
        self.apply_task_uclamp_v3(pid, now_ms, threads, rules, min, max, None, None)
    }

    fn apply_task_uclamp_v3(
        &mut self,
        pid: u32,
        now_ms: u64,
        threads: &[String],
        rules: &ThreadClassificationConfig,
        min: u32,
        _max: u32,
        tier2_cap: Option<u32>,
        tier3_cap: Option<u32>,
    ) -> TaskUclampOutcome {
        let outcome = apply_task_uclamp_cached_with_caps(
            pid,
            now_ms,
            threads,
            rules,
            min,
            tier2_cap,
            tier3_cap,
            &mut self.tid_cache,
            &mut self.tracked_tids,
        );
        if outcome.syscalls_updated > 0 {
            self.persist_backup();
        }
        outcome
    }

    fn restore_task_uclamp(&mut self) {
        if !self.tracked_tids.is_empty() {
            let _ = restore_task_uclamp_tracked(&mut self.tracked_tids);
            if self.guard.has_active_overrides() {
                self.persist_backup();
            } else {
                self.clear_backup();
            }
        }
    }

    fn apply_cgroup_uclamp(&mut self, min: u32, latency_sensitive: bool) -> Result<(), String> {
        let res = apply_top_app_cgroup_uclamp(&mut self.guard, min, latency_sensitive);
        if self.guard.take_backup_dirty() {
            self.persist_backup();
        }
        res
    }

    fn apply_big_core_floor(&mut self, min_cpus: u32) -> Result<(), String> {
        self.apply_big_core_floor_with_topology(min_cpus, &CpuTopologyInfo::default())
    }

    fn apply_big_core_floor_with_topology(
        &mut self,
        min_cpus: u32,
        topology: &CpuTopologyInfo,
    ) -> Result<(), String> {
        let path_opt = if topology.core_ctl_path.is_empty() {
            None
        } else {
            Some(topology.core_ctl_path.as_str())
        };
        let res = apply_big_core_floor_at(&mut self.guard, min_cpus, path_opt);
        if self.guard.take_backup_dirty() {
            self.persist_backup();
        }
        res
    }

    fn apply_gpu_min_freq(
        &mut self,
        min_hz: u64,
        thermal_pwrlevel: u32,
        max_hz: u64,
    ) -> Result<(), String> {
        let res = apply_gpu_min_freq(&mut self.guard, min_hz, thermal_pwrlevel, max_hz);
        if self.guard.take_backup_dirty() {
            self.persist_backup();
        }
        res
    }

    fn readback_controls(&self) -> (Option<f32>, Option<u32>) {
        self.readback_controls_with_topology(&CpuTopologyInfo::default())
    }

    fn readback_controls_with_topology(
        &self,
        topology: &CpuTopologyInfo,
    ) -> (Option<f32>, Option<u32>) {
        let uclamp_pct = fs::read_to_string("/dev/cpuctl/top-app/cpu.uclamp.min")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok());
        let core_ctl_path = if topology.core_ctl_path.is_empty() {
            "/sys/devices/system/cpu/cpu4/core_ctl/min_cpus"
        } else {
            topology.core_ctl_path.as_str()
        };
        let big_min = fs::read_to_string(core_ctl_path)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok());
        (uclamp_pct, big_min)
    }

    fn restore_all(&mut self) -> Vec<String> {
        let _ = restore_task_uclamp_tracked(&mut self.tracked_tids);
        self.tid_cache = CachedGameTids::default();
        let errs = self.guard.restore_all();
        if errs.is_empty() {
            self.clear_backup();
        }
        errs
    }

    fn has_active_overrides(&self) -> bool {
        self.guard.has_active_overrides()
            || !self.tracked_tids.is_empty()
            || !self.journaled_paths.is_empty()
    }

    fn apply_cgroup_uclamp_journaled(
        &mut self,
        journal: &mut JournalManager,
        min: u32,
        latency_sensitive: bool,
    ) -> Result<(), String> {
        let min_pct = format!("{:.2}", (min.min(1024) as f64 / 1024.0) * 100.0);
        let lat = if latency_sensitive { "1" } else { "0" };
        self.write_sysfs_journaled(journal, "/dev/cpuctl/top-app/cpu.uclamp.min", &min_pct)?;
        self.write_sysfs_journaled(
            journal,
            "/dev/cpuctl/top-app/cpu.uclamp.latency_sensitive",
            lat,
        )
    }

    fn apply_big_core_floor_journaled(
        &mut self,
        journal: &mut JournalManager,
        min_cpus: u32,
        topology: &CpuTopologyInfo,
    ) -> Result<(), String> {
        let path = if topology.core_ctl_path.is_empty() {
            "/sys/devices/system/cpu/cpu4/core_ctl/min_cpus"
        } else {
            topology.core_ctl_path.as_str()
        };
        let clamped = min_cpus.clamp(2, 4).to_string();
        self.write_sysfs_journaled(journal, path, &clamped)
    }

    fn apply_gpu_min_freq_journaled(
        &mut self,
        journal: &mut JournalManager,
        min_hz: u64,
        thermal_pwrlevel: u32,
        max_hz: u64,
    ) -> Result<(), String> {
        let path = "/sys/class/kgsl/kgsl-3d0/devfreq/min_freq";
        if thermal_pwrlevel > 0 {
            return self.restore_sysfs_path_journaled(journal, path);
        }
        let capped = if max_hz > 0 {
            min_hz.min(max_hz)
        } else {
            min_hz
        };
        self.write_sysfs_journaled(journal, path, &capped.to_string())
    }

    fn restore_all_journaled(&mut self, journal: &mut JournalManager) -> Vec<String> {
        let _ = restore_task_uclamp_tracked(&mut self.tracked_tids);
        self.tid_cache = CachedGameTids::default();
        let mut errs = self.guard.restore_all();
        let paths: Vec<String> = self.journaled_paths.drain().collect();
        self.last_written_journaled.clear();
        for p in paths {
            if let Err(e) = journal.restore_entry_with_ops(
                &p,
                |entry, target| read_real_target(entry.kind, target),
                |entry, target, val| write_real_target(entry.kind, target, val),
            ) {
                errs.push(e);
            }
        }
        if errs.is_empty() {
            self.clear_backup();
        }
        errs
    }
}

/// Validates every resource decision against operating mode, AZenith ownership,
/// observer health, and thermal state before touching hardware.
pub struct HardwareArbiter {
    last_az_profile: Option<AzProfile>,
}

impl Default for HardwareArbiter {
    fn default() -> Self {
        Self::new()
    }
}

impl HardwareArbiter {
    pub fn new() -> Self {
        Self {
            last_az_profile: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply(
        &mut self,
        backend: &mut dyn HardwareBackend,
        mode: OperatingMode,
        game_monitoring_only: bool,
        observer_healthy: bool,
        state: ControllerState,
        plan: &ActuationPlan,
        hw_cfg: &HardwareConfig,
        az_state: &AzState,
        gpu_tel: &GpuTelemetry,
        game_pid: Option<u32>,
        critical_threads: &[String],
    ) -> Vec<String> {
        let mut plan_copy = plan.clone();
        self.apply_with_readback(
            backend,
            mode,
            game_monitoring_only,
            observer_healthy,
            state,
            &mut plan_copy,
            hw_cfg,
            az_state,
            gpu_tel,
            game_pid,
            critical_threads,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_with_readback(
        &mut self,
        backend: &mut dyn HardwareBackend,
        mode: OperatingMode,
        game_monitoring_only: bool,
        observer_healthy: bool,
        state: ControllerState,
        plan: &mut ActuationPlan,
        hw_cfg: &HardwareConfig,
        az_state: &AzState,
        gpu_tel: &GpuTelemetry,
        game_pid: Option<u32>,
        critical_threads: &[String],
    ) -> Vec<String> {
        self.apply_v2(
            backend,
            0,
            mode,
            game_monitoring_only,
            observer_healthy,
            state,
            plan,
            hw_cfg,
            &ThreadClassificationConfig::default(),
            &CpuTopologyInfo::default(),
            az_state,
            gpu_tel,
            game_pid,
            critical_threads,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_v2(
        &mut self,
        backend: &mut dyn HardwareBackend,
        now_ms: u64,
        mode: OperatingMode,
        game_monitoring_only: bool,
        observer_healthy: bool,
        state: ControllerState,
        plan: &mut ActuationPlan,
        hw_cfg: &HardwareConfig,
        thread_rules: &ThreadClassificationConfig,
        topology: &CpuTopologyInfo,
        az_state: &AzState,
        gpu_tel: &GpuTelemetry,
        game_pid: Option<u32>,
        critical_threads: &[String],
    ) -> Vec<String> {
        let inferred_ownership = if az_state.running {
            OwnershipMode::Coexistence
        } else {
            OwnershipMode::Standalone
        };
        self.apply_v3(
            backend,
            now_ms,
            mode,
            game_monitoring_only,
            observer_healthy,
            inferred_ownership,
            state,
            plan,
            hw_cfg,
            thread_rules,
            topology,
            az_state,
            gpu_tel,
            game_pid,
            critical_threads,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_v3(
        &mut self,
        backend: &mut dyn HardwareBackend,
        now_ms: u64,
        mode: OperatingMode,
        game_monitoring_only: bool,
        observer_healthy: bool,
        ownership_mode: OwnershipMode,
        state: ControllerState,
        plan: &mut ActuationPlan,
        hw_cfg: &HardwareConfig,
        thread_rules: &ThreadClassificationConfig,
        topology: &CpuTopologyInfo,
        az_state: &AzState,
        gpu_tel: &GpuTelemetry,
        game_pid: Option<u32>,
        critical_threads: &[String],
    ) -> Vec<String> {
        self.apply_v3_inner(
            backend,
            None,
            now_ms,
            mode,
            game_monitoring_only,
            observer_healthy,
            ownership_mode,
            state,
            plan,
            hw_cfg,
            thread_rules,
            topology,
            az_state,
            gpu_tel,
            game_pid,
            critical_threads,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_v3_with_journal(
        &mut self,
        backend: &mut dyn HardwareBackend,
        journal: &mut JournalManager,
        now_ms: u64,
        mode: OperatingMode,
        game_monitoring_only: bool,
        observer_healthy: bool,
        ownership_mode: OwnershipMode,
        state: ControllerState,
        plan: &mut ActuationPlan,
        hw_cfg: &HardwareConfig,
        thread_rules: &ThreadClassificationConfig,
        topology: &CpuTopologyInfo,
        az_state: &AzState,
        gpu_tel: &GpuTelemetry,
        game_pid: Option<u32>,
        critical_threads: &[String],
    ) -> Vec<String> {
        self.apply_v3_inner(
            backend,
            Some(journal),
            now_ms,
            mode,
            game_monitoring_only,
            observer_healthy,
            ownership_mode,
            state,
            plan,
            hw_cfg,
            thread_rules,
            topology,
            az_state,
            gpu_tel,
            game_pid,
            critical_threads,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_v3_inner(
        &mut self,
        backend: &mut dyn HardwareBackend,
        mut journal: Option<&mut JournalManager>,
        now_ms: u64,
        mode: OperatingMode,
        game_monitoring_only: bool,
        observer_healthy: bool,
        ownership_mode: OwnershipMode,
        state: ControllerState,
        plan: &mut ActuationPlan,
        hw_cfg: &HardwareConfig,
        thread_rules: &ThreadClassificationConfig,
        topology: &CpuTopologyInfo,
        az_state: &AzState,
        gpu_tel: &GpuTelemetry,
        game_pid: Option<u32>,
        critical_threads: &[String],
    ) -> Vec<String> {
        let mut errors = Vec::new();
        // Reset per-tick post-arbitration telemetry signals before every decision path.
        plan.final_target_uclamp_min = 0;
        plan.last_write_succeeded = false;

        // If AZenith changed profile mid-session, release any prior overrides so snapshots never go stale.
        if let Some(prev) = self.last_az_profile {
            if prev != az_state.profile && backend.has_active_overrides() {
                if let Some(ref mut j) = journal {
                    errors.extend(backend.restore_all_journaled(j));
                } else {
                    errors.extend(backend.restore_all());
                }
            }
        }
        self.last_az_profile = Some(az_state.profile);

        let allow_state = matches!(
            state,
            ControllerState::CpuRequest
                | ControllerState::GpuRequest
                | ControllerState::BalancedRequest
                | ControllerState::Recovery
                | ControllerState::Stable
        );

        // Hard safety gate: never write anything in MonitoringOnly, Disabled, Idle,
        // Observing, ThermalLimited, ErrorSafeMode, or when observer is unhealthy.
        if mode != OperatingMode::Adaptive
            || game_monitoring_only
            || !observer_healthy
            || !allow_state
            || game_pid.is_none()
        {
            if backend.has_active_overrides() {
                if let Some(ref mut j) = journal {
                    errors.extend(backend.restore_all_journaled(j));
                } else {
                    errors.extend(backend.restore_all());
                }
            }
            plan.clamped_tids_count = 0;
            plan.clamped_thread_names.clear();
            plan.applied_uclamp_min = 0;
            plan.final_target_uclamp_min = 0;
            plan.last_write_succeeded = errors.is_empty();
            plan.critical_thread_stats.clear();
            let (actual_uclamp, actual_big) = backend.readback_controls_with_topology(topology);
            plan.actual_top_app_uclamp_min_pct = actual_uclamp;
            plan.actual_big_min_cpus = actual_big;
            return errors;
        }

        let pid = game_pid.unwrap();
        let mut clamped_tids_count = 0usize;
        let mut clamped_thread_names = Vec::new();
        let mut applied_uclamp = 0u32;
        let mut final_target_uclamp = 0u32;
        let mut uclamp_write_ok = true;

        if hw_cfg.allow_task_uclamp {
            if plan.target_uclamp_min > 0 {
                final_target_uclamp = plan.target_uclamp_min;
                let outcome = backend.apply_task_uclamp_v3(
                    pid,
                    now_ms,
                    critical_threads,
                    thread_rules,
                    plan.target_uclamp_min,
                    plan.target_uclamp_max,
                    plan.tier2_uclamp_cap,
                    plan.tier3_uclamp_cap,
                );
                clamped_tids_count = outcome.clamped_tids_count;
                clamped_thread_names = outcome.clamped_thread_names;
                applied_uclamp = outcome.effective_uclamp_min;
                uclamp_write_ok = !outcome.write_failed && clamped_tids_count > 0;
                plan.critical_thread_stats = outcome.thread_stats;
                errors.extend(outcome.warnings);
            } else {
                backend.restore_task_uclamp();
                plan.critical_thread_stats.clear();
            }
        }

        // Part 7.5: If boosting was requested via per-task uclamp but zero critical TIDs matched,
        // enter a visible degraded state and NEVER compensate by boosting all top-app threads.
        if hw_cfg.allow_task_uclamp && plan.target_uclamp_min > 0 && clamped_tids_count == 0 {
            if backend.has_active_overrides() {
                if let Some(ref mut j) = journal {
                    errors.extend(backend.restore_all_journaled(j));
                } else {
                    errors.extend(backend.restore_all());
                }
            }
            plan.degraded_reason = Some(
                "Critical game threads were not identified; broad top-app fallback disabled"
                    .to_string(),
            );
            plan.explanation =
                "Critical game threads were not identified (degraded monitor-only)".to_string();
            plan.applied_uclamp_min = 0;
            plan.final_target_uclamp_min = 0;
            plan.last_write_succeeded = false;
            plan.clamped_tids_count = 0;
            plan.clamped_thread_names.clear();
            let (actual_uclamp, actual_big) = backend.readback_controls_with_topology(topology);
            plan.actual_top_app_uclamp_min_pct = actual_uclamp;
            plan.actual_big_min_cpus = actual_big;
            return errors;
        }

        // Broad top-app cgroup floor stays disabled by default; when explicitly enabled, cap conservatively.
        if hw_cfg.allow_cgroup_uclamp && hw_cfg.top_app_uclamp_cap > 0 {
            let cgroup_min = if plan.target_uclamp_min == 0 {
                0
            } else {
                plan.target_uclamp_min.min(hw_cfg.top_app_uclamp_cap)
            };
            let res = if let Some(ref mut j) = journal {
                backend.apply_cgroup_uclamp_journaled(j, cgroup_min, plan.latency_sensitive)
            } else {
                backend.apply_cgroup_uclamp(cgroup_min, plan.latency_sensitive)
            };
            if !hw_cfg.allow_task_uclamp {
                final_target_uclamp = cgroup_min;
                uclamp_write_ok = res.is_ok();
            } else if res.is_err() {
                uclamp_write_ok = false;
            }
            if let Err(e) = res {
                errors.push(e);
            }
        }

        if hw_cfg.allow_core_ctl_min_cpus
            && (topology.core_ctl_available || topology.topology_confidence == "fallback_default")
        {
            let res = if let Some(ref mut j) = journal {
                backend.apply_big_core_floor_journaled(j, plan.big_min_cpus, topology)
            } else {
                backend.apply_big_core_floor_with_topology(plan.big_min_cpus, topology)
            };
            if let Err(e) = res {
                errors.push(e);
            }
        }

        // Strict single-writer rule: never write KGSL devfreq/min_freq unless Standalone
        // (both Coexistence and UnknownOwnership fail closed identically).
        if hw_cfg.allow_gpu_min_freq
            && ownership_mode == OwnershipMode::Standalone
            && !az_state.running
        {
            if let Some(gpu_floor) = plan.gpu_min_freq_hz {
                let res = if let Some(ref mut j) = journal {
                    backend.apply_gpu_min_freq_journaled(
                        j,
                        gpu_floor,
                        gpu_tel.thermal_pwrlevel,
                        gpu_tel.max_freq_hz,
                    )
                } else {
                    backend.apply_gpu_min_freq(
                        gpu_floor,
                        gpu_tel.thermal_pwrlevel,
                        gpu_tel.max_freq_hz,
                    )
                };
                if let Err(e) = res {
                    errors.push(e);
                }
            }
        }

        plan.degraded_reason = None;
        plan.applied_uclamp_min = applied_uclamp;
        plan.final_target_uclamp_min = final_target_uclamp;
        plan.last_write_succeeded = uclamp_write_ok;
        plan.clamped_tids_count = clamped_tids_count;
        plan.clamped_thread_names = clamped_thread_names;
        let (actual_uclamp, actual_big) = backend.readback_controls_with_topology(topology);
        plan.actual_top_app_uclamp_min_pct = actual_uclamp;
        plan.actual_big_min_cpus = actual_big;

        errors
    }
}
