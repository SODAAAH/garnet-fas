use crate::config::{GameProfileEntry, MacroConfig};
use crate::journal::{read_real_target, write_real_target, JournalKind, JournalManager};
use crate::macro_orch::containment::{
    apply_bg_contention_with_ops, apply_tier1_priority_with_ops, get_real_nice_ioprio,
    restore_tier1_priority_with_ops, set_real_nice_ioprio, ThreadPrioritySnapshot,
};
use crate::macro_orch::graphics_api::{
    apply_global_hwui_override_checked_with_ops, apply_per_app_angle_with_ops, ANGLE_GROUP_KEY,
    HWUI_RENDERER_PROP,
};
use crate::macro_orch::per_app::{
    apply_display_refresh_override_with_ops, apply_dnd_during_game_with_ops,
    apply_gamemanager_downscale_with_ops, restore_gamemanager_snapshot_real,
    GameModeConfigSnapshot, REFRESH_PAIR_GROUP_KEY,
};
use crate::macro_orch::preload::PreloadHandle;
use crate::macro_orch::walt_io::{apply_ufs_read_ahead_with_ops, apply_walt_tunable_with_ops};
use crate::types::{
    ActivationTier, HwuiRendererMode, MacroCapabilities, OwnershipMode, SystemProfileMode,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;

/// Non-negotiable strict macro orchestration gate:
/// Requires `OwnershipMode::Standalone`, `!disable_all_tweaks`, `ActivationTier >= Controlled`,
/// `!error_safe_mode`, and `active_system_profile != SystemProfileMode::Disabled`.
pub fn macro_gate_allows(
    ownership: OwnershipMode,
    disable_all_tweaks: bool,
    tier: ActivationTier,
    error_safe_mode: bool,
    active_system_profile: SystemProfileMode,
) -> bool {
    ownership == OwnershipMode::Standalone
        && !disable_all_tweaks
        && matches!(
            tier,
            ActivationTier::Controlled | ActivationTier::Autonomous
        )
        && !error_safe_mode
        && active_system_profile != SystemProfileMode::Disabled
}

#[derive(Debug)]
pub struct MacroReconcileContext<'a> {
    pub ownership: OwnershipMode,
    pub disable_all_tweaks: bool,
    pub tier: ActivationTier,
    pub error_safe_mode: bool,
    pub active_system_profile: SystemProfileMode,
    pub thermal_limited: bool,
    pub active_game: Option<(&'a GameProfileEntry, u32)>,
    pub tier1_tids: Vec<(i32, u32, u64, u64)>, // (tid, policy, proc_start_ticks, tid_start_ticks)
    pub macro_cfg: &'a MacroConfig,
    pub macro_caps: &'a mut MacroCapabilities,
}

/// Abstract system-ops seam so `MacroOrchestrator` is 100% integration-testable without real
/// Android sysfs, `settings`, `cmd game`, or `resetprop` binaries.
pub trait MacroOps {
    fn read_sysfs(&mut self, path: &str) -> Result<String, String>;
    fn write_sysfs(&mut self, path: &str, value: &str) -> Result<(), String>;
    fn read_setting(&mut self, ns_key: &str) -> Result<String, String>;
    fn write_setting(&mut self, ns_key: &str, value: &str) -> Result<(), String>;
    fn read_prop(&mut self, key: &str) -> Result<Option<String>, String>;
    fn write_prop(&mut self, key: &str, value: Option<&str>) -> Result<(), String>;
    fn gm_list(&mut self, pkg: &str) -> Result<(String, String), String>;
    fn gm_exec(&mut self, args: &[String]) -> Result<(), String>;
    fn gm_restore(&mut self, pkg: &str, snap: &GameModeConfigSnapshot) -> Result<(), String>;
    fn get_nice_ioprio(&mut self, tid: i32) -> Result<(i32, i32), String>;
    fn set_nice_ioprio(&mut self, tid: i32, nice: i32, ioprio: i32) -> Result<(), String>;
    fn verify_thread_ticks(
        &mut self,
        pid: u32,
        tid: i32,
        proc_start_ticks: u64,
        tid_start_ticks: u64,
    ) -> bool;
    fn start_preload(&mut self, _pkg: &str) -> Option<PreloadHandle> {
        None
    }
}

/// Live Android/Linux implementation of `MacroOps`.
pub struct SystemMacroOps;

impl MacroOps for SystemMacroOps {
    fn read_sysfs(&mut self, path: &str) -> Result<String, String> {
        read_real_target(JournalKind::EphemeralSysfs, path)
    }

    fn write_sysfs(&mut self, path: &str, value: &str) -> Result<(), String> {
        fs::write(path, value).map_err(|e| format!("write {}: {}", path, e))
    }

    fn read_setting(&mut self, ns_key: &str) -> Result<String, String> {
        read_real_target(JournalKind::PersistentAndroidSetting, ns_key)
    }

    fn write_setting(&mut self, ns_key: &str, value: &str) -> Result<(), String> {
        write_real_target(JournalKind::PersistentAndroidSetting, ns_key, value)
    }

    fn read_prop(&mut self, key: &str) -> Result<Option<String>, String> {
        let out = Command::new("getprop")
            .arg(key)
            .output()
            .map_err(|e| format!("getprop {}: {}", key, e))?;
        if !out.status.success() {
            return Err(format!("getprop {} exited {}", key, out.status));
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if s.is_empty() {
            Ok(None)
        } else {
            Ok(Some(s))
        }
    }

    fn write_prop(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
        match value {
            Some(v) => write_real_target(JournalKind::EphemeralProp, key, v),
            None => write_real_target(JournalKind::EphemeralProp, key, "__UNSET__"),
        }
    }

    fn gm_list(&mut self, pkg: &str) -> Result<(String, String), String> {
        let modes = Command::new("cmd")
            .args(["game", "list-modes", pkg])
            .output()
            .map_err(|e| format!("cmd game list-modes {}: {}", pkg, e))?;
        let cfgs = Command::new("cmd")
            .args(["game", "list-configs", pkg])
            .output()
            .map_err(|e| format!("cmd game list-configs {}: {}", pkg, e))?;
        Ok((
            String::from_utf8_lossy(&modes.stdout).to_string(),
            String::from_utf8_lossy(&cfgs.stdout).to_string(),
        ))
    }

    fn gm_exec(&mut self, args: &[String]) -> Result<(), String> {
        let out = Command::new("cmd")
            .args(args)
            .output()
            .map_err(|e| format!("cmd {:?}: {}", args, e))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!("cmd {:?} exited {}", args, out.status))
        }
    }

    fn gm_restore(&mut self, pkg: &str, snap: &GameModeConfigSnapshot) -> Result<(), String> {
        restore_gamemanager_snapshot_real(pkg, snap)
    }

    fn get_nice_ioprio(&mut self, tid: i32) -> Result<(i32, i32), String> {
        get_real_nice_ioprio(tid)
    }

    fn set_nice_ioprio(&mut self, tid: i32, nice: i32, ioprio: i32) -> Result<(), String> {
        set_real_nice_ioprio(tid, nice, ioprio)
    }

    fn verify_thread_ticks(
        &mut self,
        pid: u32,
        tid: i32,
        proc_start_ticks: u64,
        tid_start_ticks: u64,
    ) -> bool {
        let p_raw = fs::read_to_string(format!("/proc/{}/stat", pid)).ok();
        let t_raw = fs::read_to_string(format!("/proc/{}/task/{}/stat", pid, tid)).ok();
        let (Some(pr), Some(tr)) = (p_raw, t_raw) else {
            return false;
        };
        let p_ok = crate::cpu::uclamp::parse_proc_stat_str(&pr)
            .is_some_and(|s| s.start_ticks == proc_start_ticks);
        let t_ok = crate::cpu::uclamp::parse_proc_stat_str(&tr)
            .is_some_and(|s| s.start_ticks == tid_start_ticks);
        p_ok && t_ok
    }

    fn start_preload(&mut self, pkg: &str) -> Option<PreloadHandle> {
        Some(PreloadHandle::start(pkg.to_string()))
    }
}

/// Coordinates all safe standalone `macro_orch/` runtime engines through `JournalManager`.
#[derive(Default)]
pub struct MacroOrchestrator {
    active_walt_profile: Option<SystemProfileMode>,
    owned_walt_keys: HashSet<String>,
    active_ufs_kb: Option<u32>,
    owned_ufs_paths: HashSet<String>,
    active_bg_path: Option<String>,
    priority_snapshots: HashMap<i32, ThreadPrioritySnapshot>,
    active_preload: Option<PreloadHandle>,
    preload_launched_pkg: Option<String>,
    active_dnd: bool,
    active_refresh_hz: Option<u32>,
    active_hwui_mode: Option<HwuiRendererMode>,
    active_angle_pkg: Option<String>,
    active_downscale: HashMap<String, GameModeConfigSnapshot>,
    pub advised_preload_mib: u64,
}

impl MacroOrchestrator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_macro_labels(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(p) = self.active_walt_profile {
            out.push(format!("walt:{:?}", p));
        }
        if let Some(kb) = self.active_ufs_kb {
            out.push(format!("ufs:{}kb", kb));
        }
        if self.active_bg_path.is_some() {
            out.push("bg_contention".to_string());
        }
        if !self.priority_snapshots.is_empty() {
            out.push(format!("tier1_prio:{}", self.priority_snapshots.len()));
        }
        if self.active_preload.is_some() || self.advised_preload_mib > 0 {
            out.push(format!("preload:{}mib", self.advised_preload_mib));
        }
        if self.active_dnd {
            out.push("dnd".to_string());
        }
        if let Some(hz) = self.active_refresh_hz {
            out.push(format!("refresh:{}hz", hz));
        }
        if let Some(m) = self.active_hwui_mode {
            out.push(format!("hwui:{:?}", m));
        }
        if self.active_angle_pkg.is_some() {
            out.push("angle".to_string());
        }
        if !self.active_downscale.is_empty() {
            out.push(format!("downscale:{}", self.active_downscale.len()));
        }
        out
    }

    pub fn has_active_state(&self) -> bool {
        !self.owned_walt_keys.is_empty()
            || !self.owned_ufs_paths.is_empty()
            || self.active_bg_path.is_some()
            || !self.priority_snapshots.is_empty()
            || self.active_preload.is_some()
            || self.active_dnd
            || self.active_refresh_hz.is_some()
            || self.active_hwui_mode.is_some()
            || self.active_angle_pkg.is_some()
            || !self.active_downscale.is_empty()
    }

    pub fn reconcile(
        &mut self,
        journal: &mut JournalManager,
        ops: &mut dyn MacroOps,
        ctx: &mut MacroReconcileContext<'_>,
    ) -> Vec<String> {
        let mut errs = Vec::new();
        let allowed = macro_gate_allows(
            ctx.ownership,
            ctx.disable_all_tweaks,
            ctx.tier,
            ctx.error_safe_mode,
            ctx.active_system_profile,
        );

        if let Some(ref handle) = self.active_preload {
            self.advised_preload_mib = handle.advised_mib();
        }
        ctx.macro_caps.advised_preload_mib = self.advised_preload_mib;

        if !allowed {
            if self.has_active_state() {
                errs.extend(self.restore_all_with_ops(journal, ops));
            }
            self.advised_preload_mib = 0;
            ctx.macro_caps.advised_preload_mib = 0;
            ctx.macro_caps.active_macros.clear();
            return errs;
        }

        let gaming_profile = ctx.active_system_profile == SystemProfileMode::Gaming;
        let game_active = ctx.active_game.is_some();

        let ops_cell = std::cell::RefCell::new(ops);
        // 1. WALT presets (release aggressive Gaming tunables on ThermalLimited or exit)
        let desired_walt_profile = if ctx.macro_cfg.enable_walt_tuning
            && ctx.macro_caps.walt_available
            && !ctx.thermal_limited
        {
            match ctx.active_system_profile {
                SystemProfileMode::Gaming => Some(SystemProfileMode::Gaming),
                SystemProfileMode::Balanced => Some(SystemProfileMode::Balanced),
                SystemProfileMode::Eco => Some(SystemProfileMode::Eco),
                _ => None,
            }
        } else {
            None
        };
        if self.active_walt_profile != desired_walt_profile {
            if let Some(prof) = desired_walt_profile {
                let preset = match prof {
                    SystemProfileMode::Gaming => &ctx.macro_cfg.walt_presets.gaming,
                    SystemProfileMode::Eco => &ctx.macro_cfg.walt_presets.eco,
                    _ => &ctx.macro_cfg.walt_presets.balanced,
                };
                for pol in &ctx.macro_caps.cpu_policies {
                    if pol.governor != "walt" {
                        continue;
                    }
                    for (k, val) in preset.entries() {
                        if !pol.walt_tunables.iter().any(|t| t == k) {
                            continue;
                        }
                        let key =
                            format!("/sys/devices/system/cpu/cpufreq/{}/walt/{}", pol.name, k);
                        match apply_walt_tunable_with_ops(
                            journal,
                            pol,
                            k,
                            &val,
                            || ops_cell.borrow_mut().read_sysfs(&key),
                            |v| ops_cell.borrow_mut().write_sysfs(&key, v),
                        ) {
                            Ok(()) => {
                                self.owned_walt_keys.insert(key);
                            }
                            Err(e) => {
                                if e.contains("No such file") || e.contains("ENOENT") {
                                    journal.mark_external_override(&key);
                                    self.owned_walt_keys.remove(&key);
                                } else {
                                    errs.push(e);
                                }
                            }
                        }
                    }
                }
                self.active_walt_profile = if self.owned_walt_keys.is_empty() {
                    None
                } else {
                    Some(prof)
                };
            } else {
                errs.extend(self.restore_walt(journal, *ops_cell.borrow_mut()));
            }
        }

        // 2. Opt-in UFS read_ahead_kb (Gaming only)
        let desired_ufs = if ctx.macro_cfg.enable_ufs_tuning
            && gaming_profile
            && !ctx.macro_caps.ufs_read_ahead_paths.is_empty()
        {
            Some(ctx.macro_cfg.ufs_read_ahead_kb.clamp(128, 2048))
        } else {
            None
        };
        if self.active_ufs_kb != desired_ufs {
            if let Some(kb) = desired_ufs {
                for p in &ctx.macro_caps.ufs_read_ahead_paths {
                    match apply_ufs_read_ahead_with_ops(
                        journal,
                        p,
                        kb,
                        || ops_cell.borrow_mut().read_sysfs(p),
                        |v| ops_cell.borrow_mut().write_sysfs(p, v),
                    ) {
                        Ok(()) => {
                            self.owned_ufs_paths.insert(p.clone());
                        }
                        Err(e) => errs.push(e),
                    }
                }
                self.active_ufs_kb = if self.owned_ufs_paths.is_empty() {
                    None
                } else {
                    Some(kb)
                };
            } else {
                errs.extend(self.restore_ufs(journal, *ops_cell.borrow_mut()));
            }
        }

        // 3. Proportional Background CPU Contention Management (Gaming only)
        let desired_bg = if ctx.macro_cfg.enable_bg_contention_mgmt && gaming_profile {
            ctx.macro_caps.bg_contention_file.clone()
        } else {
            None
        };
        if self.active_bg_path != desired_bg {
            if let Some(ref bg_path) = desired_bg {
                match apply_bg_contention_with_ops(
                    journal,
                    bg_path,
                    ctx.macro_caps.bg_contention_version,
                    || ops_cell.borrow_mut().read_sysfs(bg_path),
                    |v| ops_cell.borrow_mut().write_sysfs(bg_path, v),
                ) {
                    Ok(true) => self.active_bg_path = Some(bg_path.clone()),
                    Ok(false) => {}
                    Err(e) => errs.push(e),
                }
            } else {
                errs.extend(self.restore_bg_contention(journal, *ops_cell.borrow_mut()));
            }
        }

        // 4. Advisory Page-Cache Preload (once per game session)
        if let Some((game, _pid)) = ctx.active_game {
            if ctx.macro_cfg.enable_game_preload && gaming_profile {
                if self.preload_launched_pkg.as_deref() != Some(&game.package) {
                    if let Some(mut old) = self.active_preload.take() {
                        old.cancel();
                    }
                    self.advised_preload_mib = 0;
                    self.preload_launched_pkg = Some(game.package.clone());
                    self.active_preload = ops_cell.borrow_mut().start_preload(&game.package);
                }
            } else if let Some(mut h) = self.active_preload.take() {
                h.cancel();
            }
        } else {
            if let Some(mut h) = self.active_preload.take() {
                h.cancel();
            }
            self.preload_launched_pkg = None;
            self.advised_preload_mib = 0;
        }

        // 5. Tier 1 SCHED_OTHER Thread Priority & I/O Priority
        if ctx.macro_cfg.enable_thread_priority && game_active && !ctx.thermal_limited {
            let pid = ctx.active_game.map(|(_, p)| p).unwrap_or(0);
            for &(tid, policy, p_ticks, t_ticks) in &ctx.tier1_tids {
                if self.priority_snapshots.contains_key(&tid) {
                    continue;
                }
                match apply_tier1_priority_with_ops(
                    journal,
                    pid,
                    tid,
                    policy,
                    p_ticks,
                    t_ticks,
                    |t| ops_cell.borrow_mut().get_nice_ioprio(t),
                    |t, n, io| ops_cell.borrow_mut().set_nice_ioprio(t, n, io),
                ) {
                    Ok(Some(snap)) => {
                        self.priority_snapshots.insert(tid, snap);
                    }
                    Ok(None) => {}
                    Err(e) => errs.push(e),
                }
            }
        } else if !self.priority_snapshots.is_empty() {
            errs.extend(self.restore_priorities(journal, *ops_cell.borrow_mut()));
        }

        // 6. Global Launch-Time HWUI Override
        let desired_hwui = if ctx.macro_cfg.enable_hwui_renderer_override
            && ctx.macro_caps.hwui_override_supported
            && ctx.macro_cfg.hwui_renderer != HwuiRendererMode::Default
        {
            Some(ctx.macro_cfg.hwui_renderer)
        } else {
            None
        };
        if self.active_hwui_mode != desired_hwui {
            if let Some(mode) = desired_hwui {
                match apply_global_hwui_override_checked_with_ops(
                    journal,
                    mode,
                    ctx.macro_caps.resetprop_available,
                    || ops_cell.borrow_mut().read_prop(HWUI_RENDERER_PROP),
                    |v| ops_cell.borrow_mut().write_prop(HWUI_RENDERER_PROP, v),
                ) {
                    Ok(()) => self.active_hwui_mode = Some(mode),
                    Err(e) => errs.push(e),
                }
            } else if self.active_hwui_mode.is_some() {
                if let Err(e) = journal.restore_entry_with_ops(
                    HWUI_RENDERER_PROP,
                    |_, t| {
                        ops_cell
                            .borrow_mut()
                            .read_prop(t)
                            .map(|o| o.unwrap_or_else(|| "__UNSET__".to_string()))
                    },
                    |_, t, v| {
                        ops_cell
                            .borrow_mut()
                            .write_prop(t, if v == "__UNSET__" { None } else { Some(v) })
                    },
                ) {
                    errs.push(e);
                }
                self.active_hwui_mode = None;
            }
        }

        // 7. Foreground Per-App DND, Coupled Refresh Override, ANGLE, and GameManager Downscale
        if let Some((game, _pid)) = ctx.active_game {
            // DND
            if game.dnd_during_game && gaming_profile {
                if !self.active_dnd {
                    match apply_dnd_during_game_with_ops(
                        journal,
                        || ops_cell.borrow_mut().read_setting("global:zen_mode"),
                        |v| ops_cell.borrow_mut().write_setting("global:zen_mode", v),
                    ) {
                        Ok(true) => self.active_dnd = true,
                        Ok(false) => {}
                        Err(e) => errs.push(e),
                    }
                }
            } else if self.active_dnd {
                errs.extend(self.restore_dnd(journal, *ops_cell.borrow_mut()));
            }

            // Coupled Display Refresh Override
            if let Some(hz) = game.display_refresh_override_hz {
                if self.active_refresh_hz != Some(hz) {
                    match apply_display_refresh_override_with_ops(
                        journal,
                        hz,
                        |k| ops_cell.borrow_mut().read_setting(k),
                        |k, v| ops_cell.borrow_mut().write_setting(k, v),
                    ) {
                        Ok(()) => self.active_refresh_hz = Some(hz),
                        Err(e) => errs.push(e),
                    }
                }
            } else if self.active_refresh_hz.is_some() {
                errs.extend(self.restore_refresh(journal, *ops_cell.borrow_mut()));
            }

            // Per-App Paired ANGLE Driver
            if ctx.macro_caps.angle_driver_available
                && game.gl_driver != crate::types::GlDriverMode::Default
            {
                if self.active_angle_pkg.as_deref() != Some(&game.package) {
                    match apply_per_app_angle_with_ops(
                        journal,
                        &game.package,
                        game.gl_driver,
                        |k| ops_cell.borrow_mut().read_setting(k),
                        |k, v| ops_cell.borrow_mut().write_setting(k, v),
                    ) {
                        Ok(()) => self.active_angle_pkg = Some(game.package.clone()),
                        Err(e) => errs.push(e),
                    }
                }
            } else if self.active_angle_pkg.as_deref() == Some(&game.package)
                && game.gl_driver == crate::types::GlDriverMode::Default
            {
                errs.extend(self.restore_angle(journal, *ops_cell.borrow_mut()));
            }

            // Lossless GameManager Downscale
            if ctx.macro_caps.gamemanager_downscale_available {
                if let Some(ratio) = game.gamemanager_downscale {
                    if !self.active_downscale.contains_key(&game.package) {
                        match apply_gamemanager_downscale_with_ops(
                            journal,
                            &game.package,
                            ratio,
                            |p| ops_cell.borrow_mut().gm_list(p),
                            |args| ops_cell.borrow_mut().gm_exec(args),
                        ) {
                            Ok(snap) => {
                                self.active_downscale.insert(game.package.clone(), snap);
                            }
                            Err(e) => errs.push(e),
                        }
                    }
                } else if let Some(snap) = self.active_downscale.remove(&game.package) {
                    if let Err(e) = ops_cell.borrow_mut().gm_restore(&game.package, &snap) {
                        errs.push(e);
                    }
                }
            }
        } else {
            // Immediate focus loss: restore DND and Display Refresh Override right away
            if self.active_dnd {
                errs.extend(self.restore_dnd(journal, *ops_cell.borrow_mut()));
            }
            if self.active_refresh_hz.is_some() {
                errs.extend(self.restore_refresh(journal, *ops_cell.borrow_mut()));
            }
        }

        if let Some(ref handle) = self.active_preload {
            self.advised_preload_mib = handle.advised_mib();
        }
        ctx.macro_caps.advised_preload_mib = self.advised_preload_mib;
        ctx.macro_caps.active_macros = self.active_macro_labels();
        errs
    }

    pub fn restore_all(&mut self, journal: &mut JournalManager) -> Vec<String> {
        let mut ops = SystemMacroOps;
        self.restore_all_with_ops(journal, &mut ops)
    }

    pub fn restore_all_with_ops(
        &mut self,
        journal: &mut JournalManager,
        ops: &mut dyn MacroOps,
    ) -> Vec<String> {
        let mut errs = Vec::new();
        if let Some(mut h) = self.active_preload.take() {
            h.cancel();
        }
        self.preload_launched_pkg = None;
        self.advised_preload_mib = 0;

        errs.extend(self.restore_priorities(journal, ops));
        errs.extend(self.restore_dnd(journal, ops));
        errs.extend(self.restore_refresh(journal, ops));
        errs.extend(self.restore_walt(journal, ops));
        errs.extend(self.restore_ufs(journal, ops));
        errs.extend(self.restore_bg_contention(journal, ops));
        errs.extend(self.restore_angle(journal, ops));
        if self.active_hwui_mode.is_some() {
            let ops_cell = std::cell::RefCell::new(ops);
            if let Err(e) = journal.restore_entry_with_ops(
                HWUI_RENDERER_PROP,
                |_, t| {
                    ops_cell
                        .borrow_mut()
                        .read_prop(t)
                        .map(|o| o.unwrap_or_else(|| "__UNSET__".to_string()))
                },
                |_, t, v| {
                    ops_cell
                        .borrow_mut()
                        .write_prop(t, if v == "__UNSET__" { None } else { Some(v) })
                },
            ) {
                errs.push(e);
            }
            let ds_items: Vec<(String, GameModeConfigSnapshot)> =
                self.active_downscale.drain().collect();
            for (pkg, snap) in ds_items {
                if let Err(e) = ops_cell.borrow_mut().gm_restore(&pkg, &snap) {
                    errs.push(e);
                }
            }
            self.active_hwui_mode = None;
            return errs;
        }
        let ds_items: Vec<(String, GameModeConfigSnapshot)> =
            self.active_downscale.drain().collect();
        for (pkg, snap) in ds_items {
            if let Err(e) = ops.gm_restore(&pkg, &snap) {
                errs.push(e);
            }
        }
        errs
    }

    fn restore_walt(
        &mut self,
        journal: &mut JournalManager,
        ops: &mut dyn MacroOps,
    ) -> Vec<String> {
        let mut errs = Vec::new();
        let ops_cell = std::cell::RefCell::new(ops);
        let keys: Vec<String> = self.owned_walt_keys.drain().collect();
        for k in keys {
            if !Path::new(&k).exists() && cfg!(any(target_os = "linux", target_os = "android")) {
                journal.mark_external_override(&k);
                continue;
            }
            if let Err(e) = journal.restore_entry_with_ops(
                &k,
                |_, t| ops_cell.borrow_mut().read_sysfs(t),
                |_, t, v| ops_cell.borrow_mut().write_sysfs(t, v),
            ) {
                errs.push(e);
            }
        }
        self.active_walt_profile = None;
        errs
    }

    fn restore_ufs(&mut self, journal: &mut JournalManager, ops: &mut dyn MacroOps) -> Vec<String> {
        let mut errs = Vec::new();
        let ops_cell = std::cell::RefCell::new(ops);
        let paths: Vec<String> = self.owned_ufs_paths.drain().collect();
        for p in paths {
            if let Err(e) = journal.restore_entry_with_ops(
                &p,
                |_, t| ops_cell.borrow_mut().read_sysfs(t),
                |_, t, v| ops_cell.borrow_mut().write_sysfs(t, v),
            ) {
                errs.push(e);
            }
        }
        self.active_ufs_kb = None;
        errs
    }

    fn restore_bg_contention(
        &mut self,
        journal: &mut JournalManager,
        ops: &mut dyn MacroOps,
    ) -> Vec<String> {
        let mut errs = Vec::new();
        let ops_cell = std::cell::RefCell::new(ops);
        if let Some(p) = self.active_bg_path.take() {
            if let Err(e) = journal.restore_entry_with_ops(
                &p,
                |_, t| ops_cell.borrow_mut().read_sysfs(t),
                |_, t, v| ops_cell.borrow_mut().write_sysfs(t, v),
            ) {
                errs.push(e);
            }
        }
        errs
    }

    fn restore_priorities(
        &mut self,
        journal: &mut JournalManager,
        ops: &mut dyn MacroOps,
    ) -> Vec<String> {
        let mut errs = Vec::new();
        let ops_cell = std::cell::RefCell::new(ops);
        let snaps: Vec<ThreadPrioritySnapshot> =
            self.priority_snapshots.drain().map(|(_, s)| s).collect();
        for snap in snaps {
            if let Err(e) = restore_tier1_priority_with_ops(
                journal,
                &snap,
                |pid, tid, pt, tt| ops_cell.borrow_mut().verify_thread_ticks(pid, tid, pt, tt),
                |tid, n, io| ops_cell.borrow_mut().set_nice_ioprio(tid, n, io),
            ) {
                errs.push(e);
            }
        }
        errs
    }

    fn restore_dnd(&mut self, journal: &mut JournalManager, ops: &mut dyn MacroOps) -> Vec<String> {
        let mut errs = Vec::new();
        let ops_cell = std::cell::RefCell::new(ops);
        if let Err(e) = journal.restore_entry_with_ops(
            "global:zen_mode",
            |_, t| ops_cell.borrow_mut().read_setting(t),
            |_, t, v| ops_cell.borrow_mut().write_setting(t, v),
        ) {
            errs.push(e);
        }
        self.active_dnd = false;
        errs
    }

    fn restore_refresh(
        &mut self,
        journal: &mut JournalManager,
        ops: &mut dyn MacroOps,
    ) -> Vec<String> {
        let mut errs = Vec::new();
        let ops_cell = std::cell::RefCell::new(ops);
        if let Err(e) = journal.restore_entry_with_ops(
            REFRESH_PAIR_GROUP_KEY,
            |_, t| ops_cell.borrow_mut().read_setting(t),
            |_, t, v| ops_cell.borrow_mut().write_setting(t, v),
        ) {
            errs.push(e);
        }
        self.active_refresh_hz = None;
        errs
    }

    fn restore_angle(
        &mut self,
        journal: &mut JournalManager,
        ops: &mut dyn MacroOps,
    ) -> Vec<String> {
        let mut errs = Vec::new();
        if self.active_angle_pkg.is_some() {
            let ops_cell = std::cell::RefCell::new(ops);
            if let Err(e) = journal.restore_entry_with_ops(
                ANGLE_GROUP_KEY,
                |_, t| ops_cell.borrow_mut().read_setting(t),
                |_, t, v| ops_cell.borrow_mut().write_setting(t, v),
            ) {
                errs.push(e);
            }
            self.active_angle_pkg = None;
        }
        errs
    }
}
