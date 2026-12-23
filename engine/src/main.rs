use garnet_fas::arbiter::{HardwareArbiter, HardwareBackend, SysfsHardwareBackend};
use garnet_fas::az_enith::adapter::{build_resource_ownership, AzenithAdapter};
use garnet_fas::config::{load_config, load_games, merge_config_file, merge_games_file, FasConfig};
use garnet_fas::controller::profile_fsm::AutoProfileFsm;
use garnet_fas::controller::state_machine::{ControllerLogDeduplicator, FasController};
use garnet_fas::cpu::core_ctl::{apply_daemon_little_affinity, CpuMonitor};
use garnet_fas::cpu::uclamp::find_all_package_pids;
use garnet_fas::diagnostics::hardware_audit::{
    probe_hardware_capabilities, read_self_rss_kb, SelfCpuSampler,
};
use garnet_fas::diagnostics::logger::RingLogger;
use garnet_fas::diagnostics::recorder::SessionRecorder;
use garnet_fas::game_detection::detector::{
    detect_active_game_with_az_dir, BatterySaverMonitor, DisplayStateMonitor,
};
use garnet_fas::gpu::kgsl::GpuMonitor;
use garnet_fas::ipc::protocol::PROTOCOL_VERSION;
use garnet_fas::ipc::server::{
    generate_or_load_token, provision_app_token_if_present, spawn_ipc_servers, SharedDaemonState,
};
use garnet_fas::journal::{
    cleanup_legacy_backup, recover_journal_file, JournalManager, DEFAULT_JOURNAL_PATH,
    LEGACY_BACKUP_PATH,
};
use garnet_fas::macro_orch::{
    probe_macro_capabilities, refresh_cpu_policy_caps, MacroOrchestrator, MacroReconcileContext,
    SystemMacroOps,
};
use garnet_fas::monotonic_ms;
use garnet_fas::observer::ebpf_uprobe::{
    format_watchdog_timeout_details, EbpfCapability, EbpfFrameObserver, EBPF_MIN_FRAME_GAP_NS,
};
use garnet_fas::observer::stats::{
    compute_frame_metrics, compute_frame_metrics_from_timestamps, push_ebpf_timestamps_deduped,
    DynamicTargetLadder,
};
use garnet_fas::observer::surfaceflinger::{SurfaceFlingerObserver, TimeStatsFallback};
use garnet_fas::thermal::monitor::ThermalMonitor;
use garnet_fas::types::{
    ActivationTier, ActiveGameInfo, BottleneckClass, BottleneckSignals, ControllerState,
    DaemonSnapshot, FrameMetrics, FrameSourceKind, OperatingMode, OwnershipMode, ScreenState,
    SystemProfileMode,
};
use std::collections::{HashSet, VecDeque};
use std::env;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ENGINE_VERSION: &str = "3.2.3";
const CRASH_BACKUP_PATH: &str = LEGACY_BACKUP_PATH;
const INTENTIONAL_STOP_PATH: &str = "/data/adb/garnet-fas/run/intentional_stop";
const EBPF_OBJECT_PATH: &str = "/data/adb/modules/garnet_fas/ebpf/frame_uprobe.o";

static SIGNAL_SHUTDOWN: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn handle_posix_signal(_sig: i32) {
    SIGNAL_SHUTDOWN.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
fn install_signal_handlers() {
    extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    }
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    unsafe {
        signal(SIGINT, handle_posix_signal);
        signal(SIGTERM, handle_posix_signal);
    }
}

#[cfg(not(unix))]
fn install_signal_handlers() {}

fn main() {
    install_signal_handlers();

    let args: Vec<String> = env::args().collect();
    let config_path = parse_arg(&args, "--config")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/data/adb/garnet-fas/config/garnet-fas.toml"));
    let games_path = parse_arg(&args, "--games")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/data/adb/garnet-fas/config/games.toml"));

    if args.iter().any(|a| a == "--restore-backup") {
        let journal_path = parse_arg(&args, "--journal-path")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_JOURNAL_PATH));
        let legacy_backup = parse_arg(&args, "--backup-path")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(CRASH_BACKUP_PATH));
        let mut errs = SysfsHardwareBackend::recover_from_crash_backup(&legacy_backup);
        if journal_path.exists() {
            let report = recover_journal_file(&journal_path);
            errs.extend(report.errors);
        }
        cleanup_legacy_backup(&legacy_backup);
        if errs.is_empty() {
            return;
        }
        eprintln!("Restore errors: {}", errs.join("; "));
        std::process::exit(1);
    }

    if args.iter().any(|a| a == "--merge-config") {
        let def_cfg = parse_arg(&args, "--defaults-config").map(PathBuf::from);
        let def_games = parse_arg(&args, "--defaults-games").map(PathBuf::from);
        if let Err(e) = merge_config_file(&config_path, def_cfg.as_deref()) {
            eprintln!("Config merge failed: {}", e);
            std::process::exit(1);
        }
        if let Err(e) = merge_games_file(&games_path, def_games.as_deref()) {
            eprintln!("Games merge failed: {}", e);
            std::process::exit(1);
        }
        println!("Merged config and games successfully.");
        return;
    }

    if args.iter().any(|a| a == "--check") {
        let hw = probe_hardware_capabilities();
        println!(
            "{}",
            serde_json::to_string_pretty(&hw).unwrap_or_else(|_| "{}".to_string())
        );
        return;
    }

    let cfg = load_config(&config_path).unwrap_or_else(|_| FasConfig::default());
    let games = load_games(&games_path).unwrap_or_default();

    let logger = RingLogger::new(
        Some(PathBuf::from(&cfg.general.diagnostics_dir).join("garnet-fasd.log")),
        400,
    );
    logger.log(
        "INFO",
        "daemon",
        &format!(
            "garnet-fasd v{} starting (mode={:?})",
            ENGINE_VERSION, cfg.general.operating_mode
        ),
    );

    // Restore any stale overrides from legacy backup or two-phase recovery journal
    let crash_errs =
        SysfsHardwareBackend::recover_from_crash_backup(&PathBuf::from(CRASH_BACKUP_PATH));
    if !crash_errs.is_empty() {
        logger.log("WARN", "recovery", &crash_errs.join("; "));
    }
    let mut journal_mgr = JournalManager::open_or_safe_mode(DEFAULT_JOURNAL_PATH);
    if journal_mgr.retired_ephemeral_threads > 0 {
        logger.log(
            "INFO",
            "recovery",
            &format!(
                "Retired {} stale prior-boot/prior-instance ephemeral_thread journal entries without writes (daemon_instance_id={})",
                journal_mgr.retired_ephemeral_threads,
                journal_mgr.daemon_instance_id()
            ),
        );
    }
    let initial_journal_summary = journal_mgr.summary();
    let mut macro_caps = probe_macro_capabilities();
    let azenith_adapter_init = AzenithAdapter::new(cfg.azenith.config_dir.clone());
    let initial_ownership = azenith_adapter_init.ownership_mode();

    let hardware = probe_hardware_capabilities();
    let ebpf_cap = EbpfCapability::probe(Path::new(EBPF_OBJECT_PATH));
    logger.log("INFO", "ebpf", &ebpf_cap.status_summary);

    let token: Option<String> =
        match generate_or_load_token(&PathBuf::from(&cfg.general.ipc_token_path)) {
            Ok(t) => Some(t),
            Err(e) => {
                logger.log(
                    "ERROR",
                    "ipc",
                    &format!("{} — TCP IPC disabled (fail-closed)", e),
                );
                None
            }
        };

    let shutdown = Arc::new(AtomicBool::new(false));
    if let Some(ref tk) = token {
        if !provision_app_token_if_present(tk) {
            let retry_token = tk.clone();
            let retry_shutdown = Arc::clone(&shutdown);
            thread::spawn(move || {
                for _ in 0..30 {
                    if retry_shutdown.load(Ordering::Relaxed) {
                        break;
                    }
                    thread::sleep(Duration::from_secs(2));
                    if provision_app_token_if_present(&retry_token) {
                        break;
                    }
                }
            });
        }
    }
    let mut cpu_mon = CpuMonitor::default();
    let daemon_affinity = if cfg.general.daemon_little_affinity {
        let topo = cpu_mon.topology().clone();
        let aff = apply_daemon_little_affinity(&topo);
        if let Some(ref a) = aff {
            logger.log(
                "INFO",
                "daemon",
                &format!(
                    "Requested little CPUs {:?}; applied affinity={}",
                    topo.little_cores, a
                ),
            );
        } else {
            logger.log(
                "WARN",
                "daemon",
                &format!(
                    "Requested little CPUs {:?} (confidence={}); affinity skipped/failed, using default scheduling",
                    topo.little_cores, topo.topology_confidence
                ),
            );
        }
        aff
    } else {
        None
    };
    if cfg.general.daemon_nice_10 {
        apply_daemon_nice_10(&logger);
    }

    let initial_snapshot = DaemonSnapshot {
        engine_version: ENGINE_VERSION.to_string(),
        protocol_version: PROTOCOL_VERSION,
        timestamp_ms: now_ms(),
        elapsed_realtime_ms: garnet_fas::boottime_ms(),
        device_codename: hardware.codename.clone(),
        device_model: hardware.model.clone(),
        operating_mode: cfg.general.operating_mode,
        profile: cfg.general.profile,
        controller_state: ControllerState::Idle,
        bottleneck: BottleneckClass::Unknown,
        bottleneck_signals: BottleneckSignals::default(),
        active_game: None,
        frame: FrameMetrics::default(),
        cpu: Default::default(),
        gpu: Default::default(),
        thermal: Default::default(),
        azenith: Default::default(),
        actuation: Default::default(),
        resource_ownership: build_resource_ownership(false, cfg.hardware.allow_gpu_min_freq),
        observer_status: "initializing".to_string(),
        ebpf_status: ebpf_cap.status_summary.clone(),
        daemon_rss_kb: read_self_rss_kb(),
        daemon_cpu_pct: 0.0,
        session_recording: false,
        last_error: None,
        daemon_affinity: daemon_affinity.clone(),
        observer_backend: "surfaceflinger_latency".to_string(),
        ebpf_fallback_reason: None,
        activation_tier: cfg.general.activation_tier,
        system_profile_mode: cfg.general.system_profile_mode,
        active_system_profile: cfg.general.system_profile_mode,
        disable_all_tweaks: cfg.general.disable_all_tweaks,
        ownership_mode: initial_ownership,
        screen_state: ScreenState::Unknown,
        journal_summary: initial_journal_summary,
        macro_caps: macro_caps.clone(),
        thermal_zone: garnet_fas::types::ThermalZone::Normal,
    };

    let tcp_bind = cfg.general.ipc_tcp_bind.clone();
    let unix_path = cfg.general.ipc_socket_path.clone();

    let shared = Arc::new(Mutex::new(SharedDaemonState {
        config: cfg.clone(),
        games,
        config_path,
        games_path,
        snapshot: initial_snapshot,
        hardware,
        sessions: Vec::new(),
        scorecards: Vec::new(),
        config_dirty: false,
        force_restore_overrides: false,
    }));

    spawn_ipc_servers(
        Arc::clone(&shared),
        logger.clone(),
        Arc::clone(&shutdown),
        tcp_bind,
        unix_path.clone(),
        token.clone(),
    );

    let mut sf_observer = SurfaceFlingerObserver::new(cfg.observer.frame_window_size);
    let mut timestats_fallback = TimeStatsFallback::default();
    let mut target_ladder = DynamicTargetLadder::new();
    let opp_calibration = cpu_mon.opp_calibration();
    let mut ebpf_obs = if cfg.observer.use_ebpf_uprobe {
        let obs = EbpfFrameObserver::try_attach(Path::new(EBPF_OBJECT_PATH), cpu_mon.topology());
        if obs.active {
            logger.log(
                "INFO",
                "ebpf",
                &format!(
                    "Attached dual-plane uprobe to {:?} (offset={:#x}, cpus={:?})",
                    obs.resolved_symbol,
                    obs.resolved_offset.unwrap_or(0),
                    obs.attached_cpus
                ),
            );
        } else {
            logger.log(
                "WARN",
                "ebpf",
                &format!(
                    "eBPF attach failed; falling back to SurfaceFlinger: {:?}",
                    obs.fallback_reason
                ),
            );
        }
        obs
    } else {
        EbpfFrameObserver::inactive("disabled by config")
    };
    let mut last_sf_anchor_ms: u64 = 0;
    let mut ebpf_enabled_cfg = cfg.observer.use_ebpf_uprobe;
    let mut gpu_mon = GpuMonitor;
    let thermal_mon = ThermalMonitor::new();
    let azenith_adapter = AzenithAdapter::new(cfg.azenith.config_dir.clone());
    let mut controller = FasController::default();
    controller.set_opp_calibration(opp_calibration);
    controller.set_error_safe_mode(journal_mgr.journal.error_safe_mode);
    let mut profile_fsm = AutoProfileFsm::default();
    let mut display_mon = DisplayStateMonitor::default();
    let mut battery_saver_mon = BatterySaverMonitor::default();
    let mut macro_orch = MacroOrchestrator::new();
    {
        let mut startup_macro_ops = garnet_fas::macro_orch::SystemMacroOps;
        let startup_errs =
            macro_orch.reconcile_persistent_on_startup(&mut journal_mgr, &mut startup_macro_ops);
        if !startup_errs.is_empty() {
            logger.log("WARN", "recovery", &startup_errs.join("; "));
        }
    }
    let mut macro_ops = SystemMacroOps;
    let mut arbiter = HardwareArbiter::new();
    // v3.2.0 retires overrides_backup.json for new writes (all slow-changing baselines go to recovery_journal.json)
    let mut backend = SysfsHardwareBackend::new(None);
    let mut recorder =
        SessionRecorder::new(PathBuf::from(&cfg.general.diagnostics_dir).join("sessions"));
    let mut self_cpu = SelfCpuSampler::default();
    let az_watcher = AzInotifyWaiter::new(&cfg.azenith.config_dir);
    let mut prev_game_pkg: Option<String> = None;
    let mut prev_game_pid: Option<u32> = None;
    let mut ebpf_window: VecDeque<i64> =
        VecDeque::with_capacity(cfg.observer.frame_window_size.max(64));
    let mut last_logged_producer: Option<u64> = None;
    let mut cached_sf_late_fence_ratio: f64 = 0.0;
    let mut cached_sf_rtp_ms: f64 = 0.0;
    let mut controller_log_dedup = ControllerLogDeduplicator::default();
    let mut last_ebpf_pid_refresh_ms: u64 = 0;
    let mut ebpf_fast_pid_recheck_done = false;
    let mut observer_error_streak: u32 = 0;
    let mut tick_count: u64 = 0;
    let start_mono_ms = monotonic_ms();
    let mut last_policy_probe_ms = start_mono_ms;

    if let Ok(mut st) = shared.lock() {
        st.sessions = recorder.list_sessions(25);
        st.scorecards = recorder.load_scorecards();
    }

    while !shutdown.load(Ordering::Relaxed) && !SIGNAL_SHUTDOWN.load(Ordering::Relaxed) {
        let loop_start = now_ms();
        let mono_now = monotonic_ms();
        let boot_now = garnet_fas::boottime_ms();
        tick_count = tick_count.wrapping_add(1);

        // Periodically refresh sandboxed app token in case Manager APK was installed/reinstalled after boot
        if tick_count.is_multiple_of(40) {
            if let Some(ref tk) = token {
                let _ = provision_app_token_if_present(tk);
            }
        }

        // Dynamically re-probe CPU policies/WALT tunables (handles ROMs that switch from `performance`
        // to `walt` after late-start boot completes). Probe every 5s during first 120s or while WALT is
        // unavailable early, then every 30s thereafter.
        let probe_interval_ms =
            if mono_now.saturating_sub(start_mono_ms) < 120_000 || !macro_caps.walt_available {
                5_000
            } else {
                30_000
            };
        if mono_now.saturating_sub(last_policy_probe_ms) >= probe_interval_ms {
            last_policy_probe_ms = mono_now;
            if refresh_cpu_policy_caps(&mut macro_caps) {
                let govs: Vec<String> = macro_caps
                    .cpu_policies
                    .iter()
                    .map(|p| format!("{}={}", p.name, p.governor))
                    .collect();
                logger.log(
                    "INFO",
                    "macro",
                    &format!(
                        "CPU policy/WALT re-probed: walt_available={} ({} tunables) [{}]",
                        macro_caps.walt_available,
                        macro_caps.walt_tunables.len(),
                        govs.join(", ")
                    ),
                );
            }
        }

        let (cur_cfg, cur_games, force_restore) = {
            let mut st = shared.lock().expect("state lock");
            let fr = st.force_restore_overrides;
            st.force_restore_overrides = false;
            st.config_dirty = false;
            (st.config.clone(), st.games.clone(), fr)
        };

        if force_restore {
            if backend.has_active_overrides() {
                let errs = backend.restore_all_journaled(&mut journal_mgr);
                if !errs.is_empty() {
                    logger.log("WARN", "arbiter", &errs.join("; "));
                }
            }
            let m_errs = macro_orch.restore_all(&mut journal_mgr);
            if !m_errs.is_empty() {
                logger.log("WARN", "macro", &m_errs.join("; "));
            }
            let rep = journal_mgr.recover_all_real();
            if !rep.errors.is_empty() {
                logger.log("WARN", "journal", &rep.errors.join("; "));
            }
            controller.set_error_safe_mode(journal_mgr.journal.error_safe_mode);
            if let Ok(mut st) = shared.lock() {
                st.snapshot.journal_summary = journal_mgr.summary();
            }
        }

        if cur_cfg.observer.use_ebpf_uprobe != ebpf_enabled_cfg {
            ebpf_enabled_cfg = cur_cfg.observer.use_ebpf_uprobe;
            ebpf_window.clear();
            if ebpf_enabled_cfg {
                ebpf_obs =
                    EbpfFrameObserver::try_attach(Path::new(EBPF_OBJECT_PATH), cpu_mon.topology());
                last_ebpf_pid_refresh_ms = 0;
                ebpf_fast_pid_recheck_done = false;
                if ebpf_obs.active {
                    logger.log(
                        "INFO",
                        "ebpf",
                        &format!(
                            "Attached dual-plane uprobe to {:?} (offset={:#x}, cpus={:?})",
                            ebpf_obs.resolved_symbol,
                            ebpf_obs.resolved_offset.unwrap_or(0),
                            ebpf_obs.attached_cpus
                        ),
                    );
                } else {
                    logger.log(
                        "WARN",
                        "ebpf",
                        &format!(
                            "eBPF enable failed; using SurfaceFlinger: {:?}",
                            ebpf_obs.fallback_reason
                        ),
                    );
                }
            } else {
                ebpf_obs.deactivate("disabled by user");
            }
        }

        let az_state = if cur_cfg.azenith.enabled {
            azenith_adapter.read_state()
        } else {
            Default::default()
        };
        let cpu_tel = cpu_mon.read_with_threshold(cur_cfg.hardware.single_core_saturation_pct);
        let gpu_tel = gpu_mon.read();
        let thermal_tel = thermal_mon.read_with_config_at_ms(
            gpu_tel.thermal_pwrlevel,
            &cur_cfg.thermal,
            mono_now,
        );

        let detected = if cur_cfg.general.operating_mode == OperatingMode::Disabled {
            None
        } else {
            detect_active_game_with_az_dir(
                &cur_games,
                &az_state,
                cur_cfg.azenith.fallback_foreground_poll,
                &cur_cfg.azenith.config_dir,
            )
        };

        let mut last_error: Option<String> = None;
        let mut new_intervals_ms: Vec<f64> = Vec::new();
        let mut active_backend_name = if ebpf_obs.active {
            "dual_plane_ebpf".to_string()
        } else {
            "surfaceflinger_latency".to_string()
        };
        let (active_game_info, frame_metrics, observer_status) = match &detected {
            Some(game) => {
                if prev_game_pkg.as_deref() != Some(&game.package) {
                    sf_observer.reset();
                    ebpf_window.clear();
                    cached_sf_late_fence_ratio = 0.0;
                    cached_sf_rtp_ms = 0.0;
                    timestats_fallback.disable();
                    target_ladder.reset();
                    controller_log_dedup.reset();
                    if ebpf_obs.should_rearm_next_session(cur_cfg.observer.use_ebpf_uprobe) {
                        ebpf_obs = EbpfFrameObserver::try_attach(
                            Path::new(EBPF_OBJECT_PATH),
                            cpu_mon.topology(),
                        );
                        if ebpf_obs.active {
                            logger.log(
                                "INFO",
                                "ebpf",
                                &format!(
                                    "Auto re-armed dual-plane uprobe for new session {} on {:?} (offset={:#x}, cpus={:?})",
                                    game.package,
                                    ebpf_obs.resolved_symbol,
                                    ebpf_obs.resolved_offset.unwrap_or(0),
                                    ebpf_obs.attached_cpus
                                ),
                            );
                        } else {
                            logger.log(
                                "WARN",
                                "ebpf",
                                &format!(
                                    "Auto re-arm eBPF failed for {}: {:?}",
                                    game.package, ebpf_obs.fallback_reason
                                ),
                            );
                        }
                    }
                    let pkg_pids = find_all_package_pids(&game.package, game.pid);
                    ebpf_obs.set_target_pids_at(HashSet::new(), mono_now);
                    ebpf_obs.set_target_pids_at(pkg_pids.clone(), mono_now);
                    last_ebpf_pid_refresh_ms = mono_now;
                    ebpf_fast_pid_recheck_done = false;
                    last_sf_anchor_ms = 0;
                    observer_error_streak = 0;
                    prev_game_pkg = Some(game.package.clone());
                    prev_game_pid = Some(game.pid);
                    let mut sorted_pids: Vec<u32> = pkg_pids.into_iter().collect();
                    sorted_pids.sort_unstable();
                    logger.log(
                        "INFO",
                        "game",
                        &format!(
                            "Detected foreground game {} (pid={}, tracked_pids={:?})",
                            game.package, game.pid, sorted_pids
                        ),
                    );
                    if cur_cfg.general.record_sessions {
                        let _ = recorder.start_at_boottime(
                            &game.package,
                            &game.profile_entry.display_name,
                            loop_start,
                            boot_now,
                            &format!("{:?}", cur_cfg.general.operating_mode),
                            &format!("{:?}", game.profile_entry.profile),
                        );
                    }
                } else if prev_game_pid != Some(game.pid) {
                    // Same-package foreground PID flip (observed in live soak 23154 <-> 23155):
                    // refresh target_pid_map immediately instead of waiting for periodic refresh.
                    prev_game_pid = Some(game.pid);
                    ebpf_window.clear();
                    last_ebpf_pid_refresh_ms = mono_now;
                    ebpf_fast_pid_recheck_done = false;
                    if ebpf_obs.active {
                        let pkg_pids = find_all_package_pids(&game.package, game.pid);
                        let (added, removed) = ebpf_obs.set_target_pids_at(pkg_pids, mono_now);
                        logger.log(
                            "INFO",
                            "ebpf",
                            &format!(
                                "Foreground PID changed for {} (pid={}); refreshed target_pid_map (+{:?} -{:?})",
                                game.package, game.pid, added, removed
                            ),
                        );
                    }
                }

                // 3-Tier Self-Healing Observer Cascade
                let ebpf_window_cap = cur_cfg.observer.frame_window_size.max(64);
                let mut ebpf_intervals_ms: Vec<f64> = Vec::new();
                let mut ebpf_ts_accepted: usize = 0;
                let ebpf_healthy_active = ebpf_obs.active
                    && ebpf_obs.watchdog.events_seen > 0
                    && !ebpf_obs.watchdog.is_quiet_since(mono_now, 900);
                if ebpf_obs.active {
                    let since_refresh = mono_now.saturating_sub(last_ebpf_pid_refresh_ms);
                    let need_fast_recheck = !ebpf_fast_pid_recheck_done
                        && ebpf_obs.watchdog.events_seen == 0
                        && since_refresh >= 500;
                    // Relax /proc/<pid>/cmdline rescan from 1000ms -> 3000ms while eBPF is actively
                    // delivering frames; keep 1000ms during startup/silence or after a PID flip.
                    let pid_refresh_cadence_ms = if ebpf_healthy_active { 3_000 } else { 1_000 };
                    let need_periodic_refresh = since_refresh >= pid_refresh_cadence_ms;
                    if need_fast_recheck || need_periodic_refresh {
                        if need_fast_recheck {
                            ebpf_fast_pid_recheck_done = true;
                        }
                        last_ebpf_pid_refresh_ms = mono_now;
                        let pkg_pids = find_all_package_pids(&game.package, game.pid);
                        let (added, removed) = ebpf_obs.set_target_pids_at(pkg_pids, mono_now);
                        if !added.is_empty() || !removed.is_empty() {
                            logger.log(
                                "INFO",
                                "ebpf",
                                &format!(
                                    "Updated eBPF target_pid_map for {} (+{:?} -{:?})",
                                    game.package, added, removed
                                ),
                            );
                        }
                    }

                    ebpf_obs.watchdog.record_game_active(mono_now);
                    let (ts_ns, ivs) = ebpf_obs.drain_timestamps_and_intervals(
                        cur_cfg.observer.idle_gap_threshold_ms,
                        mono_now,
                    );
                    ebpf_ts_accepted = push_ebpf_timestamps_deduped(
                        &mut ebpf_window,
                        &ts_ns,
                        ebpf_window_cap,
                        EBPF_MIN_FRAME_GAP_NS as i64,
                    );
                    ebpf_intervals_ms = ivs;
                    let cur_prod = ebpf_obs.locked_producer_ptr();
                    if cur_prod != last_logged_producer {
                        if let Some(ptr) = cur_prod {
                            logger.log(
                                "INFO",
                                "ebpf",
                                &format!(
                                    "Locked primary BufferQueueProducer={:#x} (pkg={}, pid={}, ts_accepted={})",
                                    ptr, game.package, game.pid, ebpf_ts_accepted
                                ),
                            );
                        }
                        last_logged_producer = cur_prod;
                    }
                }

                // Relax SF truth-anchor dumpsys from 1800ms -> 4500ms when eBPF is healthy & steady;
                // keep 900ms during startup/silence.
                let sf_anchor_interval_ms = if ebpf_healthy_active { 4_500 } else { 900 };
                let should_poll_sf = if ebpf_obs.active {
                    last_sf_anchor_ms == 0
                        || mono_now.saturating_sub(last_sf_anchor_ms) >= sf_anchor_interval_ms
                } else {
                    true
                };

                let mut use_timestats_now = false;
                let mut sf_new_frames_this_tick: usize = 0;
                let mut sf_poll_succeeded = false;
                let poll_res = if cur_cfg.observer.use_surfaceflinger && should_poll_sf {
                    last_sf_anchor_ms = mono_now;
                    sf_observer.poll_package_with_pid(&game.package, game.pid, mono_now)
                } else {
                    Ok(0)
                };

                match poll_res {
                    Err(e) => {
                        observer_error_streak = observer_error_streak.saturating_add(1);
                        if !ebpf_obs.active {
                            timestats_fallback.latency_fail_streak =
                                timestats_fallback.latency_fail_streak.saturating_add(1);
                        }
                        last_error = Some(e);
                    }
                    Ok(added) => {
                        observer_error_streak = 0;
                        sf_poll_succeeded = should_poll_sf && cur_cfg.observer.use_surfaceflinger;
                        sf_new_frames_this_tick = added;
                        if should_poll_sf && added == 0 && !ebpf_obs.active {
                            timestats_fallback.latency_fail_streak =
                                timestats_fallback.latency_fail_streak.saturating_add(1);
                        } else if added > 0 {
                            timestats_fallback.latency_fail_streak = 0;
                            if timestats_fallback.enabled {
                                timestats_fallback.disable();
                            }
                        }
                    }
                }

                let refresh_hz = sf_observer.display_refresh_hz();
                let refresh_valid = sf_observer.is_refresh_valid();
                let mut base_target_fps = game.profile_entry.target_fps.max(30);
                if refresh_valid {
                    let cap_hz = refresh_hz.round().max(30.0) as u32;
                    base_target_fps = base_target_fps.min(cap_hz);
                }

                // Compute SF metrics AT MOST ONCE per tick (either when fresh anchor poll succeeded
                // or when we actually need SF samples as the primary fallback).
                let mut cached_sf_metrics: Option<FrameMetrics> = None;
                let ebpf_valid_intervals = ebpf_window
                    .iter()
                    .copied()
                    .collect::<Vec<i64>>()
                    .windows(2)
                    .filter(|w| {
                        let dt_ms = (w[1] - w[0]) as f64 / 1_000_000.0;
                        dt_ms > 0.1 && dt_ms <= cur_cfg.observer.idle_gap_threshold_ms
                    })
                    .count();
                let use_ebpf_metrics = ebpf_obs.active && ebpf_valid_intervals >= 4;

                if ebpf_obs.active && sf_poll_succeeded {
                    let pre_static = if observer_error_streak == 0 {
                        sf_observer.check_static_session(mono_now).0
                    } else {
                        false
                    };
                    let pre_samples = sf_observer.samples();
                    let sf_corrob_fps = if pre_static || pre_samples.is_empty() {
                        0.0
                    } else {
                        let m = compute_frame_metrics(
                            &pre_samples,
                            base_target_fps,
                            refresh_hz,
                            cur_cfg.observer.idle_gap_threshold_ms,
                            cur_cfg.observer.missed_deadline_tolerance_pct,
                            FrameSourceKind::SurfaceFlingerPresentation,
                            loop_start,
                        );
                        cached_sf_late_fence_ratio = m.late_fence_ratio;
                        cached_sf_rtp_ms = m.avg_render_to_present_ms;
                        let fps = m.avg_fps;
                        cached_sf_metrics = Some(m);
                        fps
                    };
                    // Gate watchdog corroboration on fresh SF poll frames (M-N3)
                    let sf_fresh_active = sf_new_frames_this_tick >= 8
                        || (sf_new_frames_this_tick > 0 && sf_corrob_fps >= 15.0);
                    let (corrob_fps_arg, corrob_frames_arg) = if sf_fresh_active {
                        (sf_corrob_fps, sf_new_frames_this_tick)
                    } else {
                        (0.0, 0)
                    };
                    if let Some(reason) = ebpf_obs.watchdog.check_corroborated_fallback(
                        mono_now,
                        corrob_fps_arg,
                        corrob_frames_arg,
                    ) {
                        let active_pids = ebpf_obs.active_target_pids();
                        let sf_detail = format!(
                            "sf_fps={:.1} sf_new_frames={}",
                            sf_corrob_fps, sf_new_frames_this_tick
                        );
                        if ebpf_obs.has_fallback_symbol() {
                            logger.log(
                                "WARN",
                                "ebpf",
                                &format_watchdog_timeout_details(
                                    ebpf_obs.resolved_symbol.as_deref(),
                                    ebpf_obs.resolved_offset,
                                    &active_pids,
                                    ebpf_obs.watchdog.events_seen,
                                    reason,
                                    &format!("{} -> trying secondary symbol fallback", sf_detail),
                                ),
                            );
                            match ebpf_obs.try_fallback_symbol() {
                                Ok(Some((next_sym, next_off))) => {
                                    ebpf_window.clear();
                                    logger.log(
                                        "INFO",
                                        "ebpf",
                                        &format!(
                                            "Switched eBPF uprobe to secondary symbol {} (offset={:#x}, cpus={:?}, pids={:?})",
                                            next_sym,
                                            next_off,
                                            ebpf_obs.attached_cpus,
                                            {
                                                let mut v: Vec<u32> = active_pids.into_iter().collect();
                                                v.sort_unstable();
                                                v
                                            }
                                        ),
                                    );
                                }
                                Ok(None) => {
                                    ebpf_window.clear();
                                    ebpf_obs.deactivate_for_watchdog(reason);
                                }
                                Err(err) => {
                                    // Preserve real attach error and fallback_was_watchdog = true
                                    ebpf_window.clear();
                                    let detail = format!("{}: {}", reason, err);
                                    logger.log(
                                        "WARN",
                                        "ebpf",
                                        &format!(
                                            "Secondary eBPF symbol attach failed ({}); promoting SurfaceFlinger",
                                            err
                                        ),
                                    );
                                    ebpf_obs.deactivate_for_watchdog(detail);
                                }
                            }
                        } else {
                            ebpf_window.clear();
                            logger.log(
                                "WARN",
                                "ebpf",
                                &format_watchdog_timeout_details(
                                    ebpf_obs.resolved_symbol.as_deref(),
                                    ebpf_obs.resolved_offset,
                                    &active_pids,
                                    ebpf_obs.watchdog.events_seen,
                                    reason,
                                    &format!(
                                        "{} -> promoting SurfaceFlinger (will auto re-arm next session)",
                                        sf_detail
                                    ),
                                ),
                            );
                            ebpf_obs.deactivate_for_watchdog(reason);
                        }
                    }
                }

                if !ebpf_obs.active && timestats_fallback.latency_fail_streak >= 3 {
                    if timestats_fallback.should_reprobe_latency(mono_now) {
                        if let Ok(added) =
                            sf_observer.poll_package_with_pid(&game.package, game.pid, mono_now)
                        {
                            if added > 0 {
                                timestats_fallback.disable();
                            } else {
                                use_timestats_now = true;
                            }
                        } else {
                            use_timestats_now = true;
                        }
                    } else {
                        use_timestats_now = true;
                    }
                }

                let (drained_intervals, seq_end) = if cur_cfg.observer.use_surfaceflinger {
                    sf_observer.drain_new_intervals_ms(cur_cfg.observer.idle_gap_threshold_ms)
                } else {
                    (Vec::new(), 0)
                };
                new_intervals_ms = if ebpf_obs.active && !ebpf_intervals_ms.is_empty() {
                    ebpf_intervals_ms
                } else {
                    drained_intervals
                };

                let (static_session, stale_duration_ms) = if use_ebpf_metrics
                    && ebpf_obs.active
                    && (ebpf_ts_accepted >= 2 || ebpf_healthy_active)
                {
                    // Never let a relaxed 4.5s SF truth-anchor falsely mark an active eBPF session static.
                    (false, 0)
                } else if observer_error_streak == 0 {
                    sf_observer.check_static_session(mono_now)
                } else {
                    (false, 0)
                };

                let mut metrics = if use_timestats_now {
                    active_backend_name = "surfaceflinger_timestats".to_string();
                    match timestats_fallback.poll(
                        &game.package,
                        base_target_fps,
                        cur_cfg.observer.missed_deadline_tolerance_pct,
                        loop_start,
                    ) {
                        Ok(Some(ts_metrics)) => {
                            observer_error_streak = 0;
                            ts_metrics
                        }
                        Ok(None) => cached_sf_metrics.take().unwrap_or_else(|| {
                            let samples = sf_observer.samples();
                            compute_frame_metrics(
                                &samples,
                                base_target_fps,
                                refresh_hz,
                                cur_cfg.observer.idle_gap_threshold_ms,
                                cur_cfg.observer.missed_deadline_tolerance_pct,
                                FrameSourceKind::SurfaceFlingerPresentation,
                                loop_start,
                            )
                        }),
                        Err(e) => {
                            last_error = Some(e);
                            cached_sf_metrics.take().unwrap_or_else(|| {
                                let samples = sf_observer.samples();
                                compute_frame_metrics(
                                    &samples,
                                    base_target_fps,
                                    refresh_hz,
                                    cur_cfg.observer.idle_gap_threshold_ms,
                                    cur_cfg.observer.missed_deadline_tolerance_pct,
                                    FrameSourceKind::SurfaceFlingerPresentation,
                                    loop_start,
                                )
                            })
                        }
                    }
                } else if use_ebpf_metrics && ebpf_obs.active {
                    // C-3: Real eBPF fast-plane window drives all frame timing metrics.
                    active_backend_name = "dual_plane_ebpf".to_string();
                    let ts_slice: Vec<i64> = ebpf_window.iter().copied().collect();
                    let mut m = compute_frame_metrics_from_timestamps(
                        &ts_slice,
                        base_target_fps,
                        refresh_hz,
                        cur_cfg.observer.idle_gap_threshold_ms,
                        cur_cfg.observer.missed_deadline_tolerance_pct,
                        FrameSourceKind::EbpfQueueBufferSubmission,
                        loop_start,
                    );
                    // Overlay SF truth-anchor metadata without overwriting eBPF frame intervals.
                    m.late_fence_ratio = cached_sf_late_fence_ratio;
                    m.avg_render_to_present_ms = cached_sf_rtp_ms;
                    m
                } else {
                    active_backend_name = "surfaceflinger_latency".to_string();
                    cached_sf_metrics.take().unwrap_or_else(|| {
                        let samples = sf_observer.samples();
                        compute_frame_metrics(
                            &samples,
                            base_target_fps,
                            refresh_hz,
                            cur_cfg.observer.idle_gap_threshold_ms,
                            cur_cfg.observer.missed_deadline_tolerance_pct,
                            FrameSourceKind::SurfaceFlingerPresentation,
                            loop_start,
                        )
                    })
                };

                let (effective_target_fps, cap_locked) = target_ladder.update(
                    base_target_fps,
                    refresh_hz,
                    refresh_valid,
                    metrics.p50_frame_time_ms,
                    metrics.frame_time_variance_ms2,
                    metrics.sample_count,
                    mono_now,
                );
                metrics.recent_frame_seq_end = seq_end;
                metrics.display_refresh_valid = refresh_valid;
                metrics.static_session = static_session;
                metrics.static_screen = static_session;
                metrics.stale_duration_ms = stale_duration_ms;
                metrics.effective_target_fps = effective_target_fps;
                metrics.cap_locked = cap_locked;
                metrics.observer_backend = active_backend_name.clone();
                metrics.ebpf_fallback_reason = ebpf_obs.fallback_reason.clone();

                let obs_status = if active_backend_name == "surfaceflinger_timestats" {
                    "active: SurfaceFlinger --timestats (BLAST fallback)".to_string()
                } else if active_backend_name == "dual_plane_ebpf" {
                    format!(
                        "dual-plane eBPF + SF anchor: {}",
                        sf_observer.active_layer().unwrap_or("probing")
                    )
                } else {
                    match sf_observer.active_layer() {
                        Some(layer) => format!("active: {}", layer),
                        None => "searching game SurfaceFlinger layer".to_string(),
                    }
                };
                let info = ActiveGameInfo {
                    package: game.package.clone(),
                    display_name: game.profile_entry.display_name.clone(),
                    pid: game.pid,
                    target_fps: base_target_fps,
                    profile: game.profile_entry.profile,
                    monitoring_only: game.profile_entry.monitoring_only,
                    layer_name: sf_observer.active_layer().map(|s| s.to_string()),
                };
                (Some(info), metrics, obs_status)
            }
            None => {
                if prev_game_pkg.is_some() {
                    logger.log("INFO", "game", "Game left foreground; restoring baselines");
                    prev_game_pkg = None;
                    prev_game_pid = None;
                    observer_error_streak = 0;
                    sf_observer.reset();
                    ebpf_window.clear();
                    cached_sf_late_fence_ratio = 0.0;
                    cached_sf_rtp_ms = 0.0;
                    timestats_fallback.disable();
                    target_ladder.reset();
                    controller_log_dedup.reset();
                    ebpf_obs.set_target_pids_at(HashSet::new(), mono_now);
                    last_ebpf_pid_refresh_ms = 0;
                    ebpf_fast_pid_recheck_done = false;
                    if let Some((summary, scorecard)) =
                        recorder.stop_with_scorecard_at_boottime(loop_start, boot_now)
                    {
                        if let Ok(mut st) = shared.lock() {
                            st.sessions.insert(0, summary);
                            st.sessions.truncate(50);
                            st.scorecards.insert(0, scorecard);
                            st.scorecards.truncate(20);
                        }
                    }
                    let _ = backend.restore_all_journaled(&mut journal_mgr);
                }
                (
                    None,
                    FrameMetrics::default(),
                    "idle (no configured game active)".to_string(),
                )
            }
        };

        let effective_profile = active_game_info
            .as_ref()
            .map(|g| g.profile)
            .unwrap_or(cur_cfg.general.profile);
        let per_game_override_active = active_game_info
            .as_ref()
            .map(|g| g.monitoring_only || g.profile != cur_cfg.general.profile)
            .unwrap_or(false);
        let mut tuning = cur_cfg.profiles.for_profile(effective_profile).clone();
        if let Some(ref g) = active_game_info {
            tuning.target_fps = g.target_fps;
        }

        let ownership_mode = if cur_cfg.azenith.enabled {
            azenith_adapter.ownership_mode()
        } else {
            OwnershipMode::Standalone
        };
        let screen_state = display_mon.query(loop_start);
        let battery_saver = battery_saver_mon.query(mono_now);
        let is_charging = thermal_tel.usb_online.unwrap_or(false)
            || thermal_tel.battery_status.eq_ignore_ascii_case("Charging");
        let resolved_prof = profile_fsm.evaluate(
            loop_start,
            cur_cfg.general.activation_tier,
            cur_cfg.general.system_profile_mode,
            cur_cfg.general.disable_all_tweaks,
            detected.is_some(),
            screen_state,
            thermal_tel.battery_level_pct,
            is_charging,
            battery_saver,
        );
        let effective_operating_mode = if cur_cfg.general.disable_all_tweaks
            || cur_cfg.general.activation_tier == ActivationTier::MonitorOnly
            || cur_cfg.general.operating_mode == OperatingMode::Disabled
            || !resolved_prof.actuation_allowed
            || resolved_prof.release_micro_boosts
        {
            OperatingMode::MonitoringOnly
        } else {
            cur_cfg.general.operating_mode
        };
        let active_lite_mode = detected.as_ref().is_some_and(|g| g.profile_entry.lite_mode);

        controller.set_respect_azenith_profile(cur_cfg.azenith.respect_azenith_profile);
        controller.set_single_core_sat_pct(cur_cfg.hardware.single_core_saturation_pct);
        controller.set_anti_bounce_hold(cur_cfg.hardware.enable_anti_bounce_hold);
        controller.set_placement_hold_ms(cur_cfg.hardware.placement_hold_ms);
        controller.set_control_mode(cur_cfg.general.control_mode);
        controller.set_lite_mode(active_lite_mode);
        controller.set_coupled_gpu_context(
            resolved_prof.coupled_gpu_eligible,
            ownership_mode,
            macro_caps.kgsl.kgsl_floor_available,
            macro_caps.kgsl.available_frequencies_hz.clone(),
        );
        controller.set_effective_context(effective_profile, per_game_override_active);

        let mut decision = controller.step(
            loop_start,
            effective_operating_mode,
            detected.is_some(),
            active_game_info
                .as_ref()
                .map(|g| g.monitoring_only)
                .unwrap_or(false),
            &tuning,
            &cur_cfg.thermal,
            &cur_cfg.hardware,
            &frame_metrics,
            &cpu_tel,
            &gpu_tel,
            &thermal_tel,
            &az_state,
        );

        let observer_healthy = observer_error_streak < 2;
        let arbiter_errs = arbiter.apply_v3_with_journal(
            &mut backend,
            &mut journal_mgr,
            mono_now,
            effective_operating_mode,
            active_game_info
                .as_ref()
                .map(|g| g.monitoring_only)
                .unwrap_or(false),
            observer_healthy,
            ownership_mode,
            decision.state,
            &mut decision.actuation,
            &cur_cfg.hardware,
            &cur_cfg.threads,
            &cpu_tel.topology,
            &az_state,
            &gpu_tel,
            detected.as_ref().map(|g| g.pid),
            detected
                .as_ref()
                .map(|g| g.profile_entry.critical_threads.as_slice())
                .unwrap_or(&[]),
        );
        if !arbiter_errs.is_empty() {
            last_error = Some(arbiter_errs.join("; "));
        }

        // Reconcile standalone macro_orch/ engines through JournalManager
        let tier1_tids = if cur_cfg.macro_orch.enable_thread_priority
            && decision.state != ControllerState::ThermalLimited
        {
            detected
                .as_ref()
                .map(|g| {
                    collect_tier1_sched_other_tids(
                        g.pid,
                        &g.profile_entry.critical_threads,
                        &cur_cfg.threads.tier1_patterns,
                    )
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut macro_ctx = MacroReconcileContext {
            ownership: ownership_mode,
            disable_all_tweaks: cur_cfg.general.disable_all_tweaks,
            tier: cur_cfg.general.activation_tier,
            error_safe_mode: journal_mgr.journal.error_safe_mode,
            active_system_profile: resolved_prof.active_profile,
            thermal_limited: decision.state == ControllerState::ThermalLimited,
            active_game: detected.as_ref().map(|g| (&g.profile_entry, g.pid)),
            tier1_tids,
            macro_cfg: &cur_cfg.macro_orch,
            macro_caps: &mut macro_caps,
        };
        let macro_errs = macro_orch.reconcile(&mut journal_mgr, &mut macro_ops, &mut macro_ctx);
        if !macro_errs.is_empty() {
            let joined = macro_errs.join("; ");
            logger.log("WARN", "macro", &joined);
            last_error = Some(match last_error {
                Some(prev) => format!("{}; {}", prev, joined),
                None => joined,
            });
        }
        // When exiting to MonitorOnly / disable_all_tweaks / Idle post-grace, ensure clean recovery
        if (cur_cfg.general.disable_all_tweaks
            || cur_cfg.general.activation_tier == ActivationTier::MonitorOnly
            || (detected.is_none() && resolved_prof.active_profile != SystemProfileMode::Gaming))
            && journal_mgr.summary().owned_count > 0
            && !backend.has_active_overrides()
            && !macro_orch.has_active_state()
        {
            let _ = journal_mgr.recover_all_real();
        }
        controller.set_error_safe_mode(journal_mgr.journal.error_safe_mode);
        if detected.is_some()
            && controller_log_dedup.should_log(decision.state, &decision.actuation.reason, mono_now)
        {
            logger.log(
                "INFO",
                "controller",
                &format!(
                    "{} ({}; req={} app={} tids={})",
                    decision.actuation.explanation,
                    decision.actuation.reason,
                    decision.actuation.requested_uclamp_min,
                    decision.actuation.applied_uclamp_min,
                    decision.actuation.clamped_tids_count
                ),
            );
        }

        let thermal_zone = decision.actuation.thermal_zone;
        let snap = DaemonSnapshot {
            engine_version: ENGINE_VERSION.to_string(),
            protocol_version: PROTOCOL_VERSION,
            timestamp_ms: loop_start,
            elapsed_realtime_ms: boot_now,
            device_codename: if hardware_codename_cached(&shared).is_empty() {
                "garnet".to_string()
            } else {
                hardware_codename_cached(&shared)
            },
            device_model: "23122PCD1G".to_string(),
            operating_mode: cur_cfg.general.operating_mode,
            profile: effective_profile,
            controller_state: decision.state,
            bottleneck: decision.bottleneck,
            bottleneck_signals: decision.bottleneck_signals,
            active_game: active_game_info,
            frame: frame_metrics,
            cpu: cpu_tel,
            gpu: gpu_tel,
            thermal: thermal_tel,
            azenith: az_state.clone(),
            actuation: decision.actuation,
            resource_ownership: build_resource_ownership(
                az_state.running,
                cur_cfg.hardware.allow_gpu_min_freq && !az_state.running,
            ),
            observer_status,
            ebpf_status: if ebpf_obs.active {
                format!(
                    "active: {} (offset {:#x})",
                    ebpf_obs.resolved_symbol.as_deref().unwrap_or("queueBuffer"),
                    ebpf_obs.resolved_offset.unwrap_or(0)
                )
            } else {
                ebpf_obs
                    .fallback_reason
                    .clone()
                    .unwrap_or_else(|| ebpf_cap.status_summary.clone())
            },
            daemon_rss_kb: read_self_rss_kb(),
            daemon_cpu_pct: self_cpu.sample_pct(loop_start),
            session_recording: recorder.is_recording(),
            last_error,
            daemon_affinity: daemon_affinity.clone(),
            observer_backend: active_backend_name,
            ebpf_fallback_reason: ebpf_obs.fallback_reason.clone(),
            activation_tier: cur_cfg.general.activation_tier,
            system_profile_mode: cur_cfg.general.system_profile_mode,
            active_system_profile: resolved_prof.active_profile,
            disable_all_tweaks: cur_cfg.general.disable_all_tweaks,
            ownership_mode,
            screen_state,
            journal_summary: journal_mgr.summary(),
            macro_caps: macro_caps.clone(),
            thermal_zone,
        };

        recorder.record_tick_with_intervals(&snap, &new_intervals_ms);

        let is_static = snap.frame.static_session;
        let explicit_low_cadence = snap.frame.cap_locked
            || snap
                .active_game
                .as_ref()
                .map(|g| g.target_fps <= 60)
                .unwrap_or(false);
        let base_poll = cur_cfg.general.poll_interval_ms.clamp(100, 2000);
        let mut sleep_ms = match snap.controller_state {
            ControllerState::Idle => 2500,
            _ if is_static || explicit_low_cadence => 1000,
            ControllerState::CpuRequest
            | ControllerState::GpuRequest
            | ControllerState::BalancedRequest
            | ControllerState::Recovery => base_poll.clamp(300, 400),
            ControllerState::ThermalLimited => 750,
            ControllerState::Stable | ControllerState::Observing => base_poll.clamp(500, 750),
            ControllerState::ErrorSafeMode => 1000,
        };
        if detected.is_some()
            && ebpf_obs.active
            && (ebpf_obs.watchdog.events_seen == 0
                || ebpf_obs.watchdog.is_quiet_since(mono_now, 900))
        {
            sleep_ms = sleep_ms.min(500);
        }
        let state_for_wait = snap.controller_state;
        if let Ok(mut st) = shared.lock() {
            st.snapshot = snap;
        }

        if state_for_wait == ControllerState::Idle {
            az_watcher.wait_or_sleep(sleep_ms, &shutdown, &SIGNAL_SHUTDOWN);
        } else {
            thread::sleep(Duration::from_millis(sleep_ms));
        }
    }

    // Clean shutdown path (SIGTERM / SIGINT)
    shutdown.store(true, Ordering::SeqCst);
    logger.log(
        "INFO",
        "daemon",
        "Shutdown requested; restoring all hardware overrides",
    );
    timestats_fallback.disable();
    ebpf_obs.deactivate("shutdown");
    let _ = recorder.stop_with_scorecard_at_boottime(now_ms(), garnet_fas::boottime_ms());
    let _ = macro_orch.restore_all(&mut journal_mgr);
    let _ = backend.restore_all_journaled(&mut journal_mgr);
    let _ = journal_mgr.recover_all_real();
    let _ = std::fs::write(INTENTIONAL_STOP_PATH, "1\n");
    let _ = std::fs::remove_file(&unix_path);
    let _ = std::fs::remove_file("/data/adb/garnet-fas/run/garnet-fasd.pid");
}

fn collect_tier1_sched_other_tids(
    pid: u32,
    critical_threads: &[String],
    tier1_patterns: &[String],
) -> Vec<(i32, u32, u64, u64)> {
    let mut out = Vec::new();
    let proc_stat = match std::fs::read_to_string(format!("/proc/{}/stat", pid)) {
        Ok(s) => s,
        Err(_) => return out,
    };
    let Some(p_snap) = garnet_fas::cpu::uclamp::parse_proc_stat_str(&proc_stat) else {
        return out;
    };
    let Ok(entries) = std::fs::read_dir(format!("/proc/{}/task", pid)) else {
        return out;
    };
    for entry in entries.flatten() {
        let Ok(tid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let Ok(comm) = std::fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        let name = comm.trim();
        let is_tier1 = critical_threads
            .iter()
            .any(|p| !p.is_empty() && name.starts_with(p))
            || tier1_patterns
                .iter()
                .any(|p| !p.is_empty() && name.starts_with(p));
        if !is_tier1 {
            continue;
        }
        let Ok(t_stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(t_snap) = garnet_fas::cpu::uclamp::parse_proc_stat_str(&t_stat) else {
            continue;
        };
        let policy = get_tid_sched_policy(tid);
        if garnet_fas::macro_orch::containment::is_sched_other_policy(policy) {
            out.push((tid, policy, p_snap.start_ticks, t_snap.start_ticks));
        }
    }
    out
}

#[cfg(target_arch = "aarch64")]
fn get_tid_sched_policy(tid: i32) -> u32 {
    const SYS_SCHED_GETSCHEDULER: i64 = 120;
    extern "C" {
        fn syscall(num: i64, ...) -> i64;
    }
    let rc = unsafe { syscall(SYS_SCHED_GETSCHEDULER, tid as i64) };
    if rc >= 0 {
        rc as u32
    } else {
        u32::MAX
    }
}

#[cfg(not(target_arch = "aarch64"))]
fn get_tid_sched_policy(_tid: i32) -> u32 {
    u32::MAX
}

fn hardware_codename_cached(shared: &Arc<Mutex<SharedDaemonState>>) -> String {
    shared
        .lock()
        .map(|s| s.hardware.codename.clone())
        .unwrap_or_default()
}

fn parse_arg(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn apply_daemon_nice_10(logger: &RingLogger) {
    extern "C" {
        fn setpriority(which: i32, who: u32, prio: i32) -> i32;
    }
    const PRIO_PROCESS: i32 = 0;
    let rc = unsafe { setpriority(PRIO_PROCESS, 0, 10) };
    if rc == 0 {
        logger.log("INFO", "daemon", "Applied nice +10 to garnet-fasd");
    } else {
        logger.log(
            "WARN",
            "daemon",
            &format!(
                "Failed applying nice +10 (errno={})",
                std::io::Error::last_os_error().raw_os_error().unwrap_or(-1)
            ),
        );
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn apply_daemon_nice_10(_logger: &RingLogger) {}

/// Event-driven inotify waiter on AZenith API/state files with clean fallback timeout.
struct AzInotifyWaiter {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    fd: i32,
}

impl AzInotifyWaiter {
    fn new(az_config_dir: &str) -> Self {
        #[cfg(all(
            any(target_os = "linux", target_os = "android"),
            target_arch = "aarch64"
        ))]
        {
            const SYS_INOTIFY_INIT1: i64 = 26;
            const SYS_INOTIFY_ADD_WATCH: i64 = 27;
            const IN_NONBLOCK: i64 = 0o4000;
            const IN_CLOEXEC: i64 = 0o2000000;
            const IN_WATCH_MASK: u32 = 0x0000_0008 | 0x0000_0080 | 0x0000_0100;

            extern "C" {
                fn syscall(num: i64, ...) -> i64;
            }

            let fd = unsafe { syscall(SYS_INOTIFY_INIT1, IN_NONBLOCK | IN_CLOEXEC) } as i32;
            if fd >= 0 {
                for sub in [az_config_dir, &format!("{}/API", az_config_dir)] {
                    if Path::new(sub).exists() {
                        if let Ok(c_path) = std::ffi::CString::new(sub) {
                            unsafe {
                                syscall(
                                    SYS_INOTIFY_ADD_WATCH,
                                    fd as i64,
                                    c_path.as_ptr(),
                                    IN_WATCH_MASK as i64,
                                );
                            }
                        }
                    }
                }
            }
            Self { fd }
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "android"),
            not(target_arch = "aarch64")
        ))]
        {
            let _ = az_config_dir;
            Self { fd: -1 }
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        {
            let _ = az_config_dir;
            Self {}
        }
    }

    fn wait_or_sleep(&self, timeout_ms: u64, shutdown: &AtomicBool, sig_shutdown: &AtomicBool) {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if self.fd >= 0 {
            #[repr(C)]
            struct PollFd {
                fd: i32,
                events: i16,
                revents: i16,
            }
            extern "C" {
                fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
                fn read(fd: i32, buf: *mut std::ffi::c_void, count: usize) -> isize;
            }
            let step_ms = 500i32;
            let mut remaining = timeout_ms.min(5000) as i32;
            let mut buf = [0u8; 512];
            while remaining > 0
                && !shutdown.load(Ordering::Relaxed)
                && !sig_shutdown.load(Ordering::Relaxed)
            {
                let mut pfd = PollFd {
                    fd: self.fd,
                    events: 0x0001,
                    revents: 0,
                };
                let wait = remaining.min(step_ms);
                let rc = unsafe { poll(&mut pfd as *mut PollFd, 1, wait) };
                if rc > 0 && (pfd.revents & 0x0001) != 0 {
                    while unsafe {
                        read(
                            self.fd,
                            buf.as_mut_ptr() as *mut std::ffi::c_void,
                            buf.len(),
                        )
                    } > 0
                    {}
                    break;
                }
                remaining -= wait;
            }
            return;
        }
        let mut rem = timeout_ms.min(5000);
        while rem > 0 && !shutdown.load(Ordering::Relaxed) && !sig_shutdown.load(Ordering::Relaxed)
        {
            let slice = rem.min(500);
            thread::sleep(Duration::from_millis(slice));
            rem -= slice;
        }
        let _ = Path::new(".");
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
impl Drop for AzInotifyWaiter {
    fn drop(&mut self) {
        if self.fd >= 0 {
            extern "C" {
                fn close(fd: i32) -> i32;
            }
            unsafe {
                close(self.fd);
            }
        }
    }
}
