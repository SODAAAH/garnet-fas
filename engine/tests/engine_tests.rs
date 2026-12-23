use garnet_fas::arbiter::{build_resource_ownership, HardwareArbiter, HardwareBackend, SysfsHardwareBackend};
use garnet_fas::config::{
    load_config, FasConfig, GameProfileEntry, GamesConfig, ThreadClassificationConfig,
};
use garnet_fas::controller::classifier::{classify_bottleneck, evaluate_bottleneck_signals};
use garnet_fas::controller::state_machine::FasController;
use garnet_fas::cpu::uclamp::SysfsSnapshotGuard;
use garnet_fas::diagnostics::hardware_audit::HardwareCapabilitiesReport;
use garnet_fas::diagnostics::logger::RingLogger;
use garnet_fas::game_detection::detector::{
    detect_from_top_app_cgroup, parse_dumpsys_focus_output,
};
use garnet_fas::ipc::protocol::{IpcRequest, IpcResponse, PROTOCOL_VERSION};
use garnet_fas::ipc::server::{dispatch_request, SharedDaemonState};
use garnet_fas::observer::stats::compute_frame_metrics;
use garnet_fas::observer::surfaceflinger::{parse_sf_latency_output, select_best_layer};
use garnet_fas::thermal::monitor::{
    should_include_cooling_device, should_include_thermal_zone, ThermalMonitor,
};
use garnet_fas::types::{
    ActivationTier, ActuationPlan, BottleneckClass, BottleneckSignals, ControllerState,
    CpuTelemetry, CpuTopologyInfo, DaemonSnapshot, FasProfile, FrameMetrics, FrameSample,
    FrameSourceKind, GpuTelemetry, MetricConfidence, OperatingMode, ThermalTelemetry,
};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct MockHardwareBackend {
    task_uclamp_calls: usize,
    cgroup_uclamp_calls: usize,
    core_ctl_calls: usize,
    gpu_floor_calls: usize,
    restore_calls: usize,
    active_overrides: bool,
    last_gpu_hz: Option<u64>,
    last_uclamp_min: u32,
}

impl HardwareBackend for MockHardwareBackend {
    fn apply_task_uclamp(&mut self, _pid: u32, _threads: &[String], min: u32, _max: u32) -> usize {
        self.task_uclamp_calls += 1;
        self.last_uclamp_min = min;
        if min > 0 {
            self.active_overrides = true;
        }
        1
    }

    fn apply_cgroup_uclamp(&mut self, min: u32, _latency_sensitive: bool) -> Result<(), String> {
        self.cgroup_uclamp_calls += 1;
        self.last_uclamp_min = min;
        self.active_overrides = true;
        Ok(())
    }

    fn apply_big_core_floor(&mut self, _min_cpus: u32) -> Result<(), String> {
        self.core_ctl_calls += 1;
        self.active_overrides = true;
        Ok(())
    }

    fn apply_gpu_min_freq(
        &mut self,
        min_hz: u64,
        _thermal_pwrlevel: u32,
        _max_hz: u64,
    ) -> Result<(), String> {
        self.gpu_floor_calls += 1;
        self.last_gpu_hz = Some(min_hz);
        self.active_overrides = true;
        Ok(())
    }

    fn restore_all(&mut self) -> Vec<String> {
        self.restore_calls += 1;
        self.active_overrides = false;
        self.last_gpu_hz = None;
        self.last_uclamp_min = 0;
        Vec::new()
    }

    fn has_active_overrides(&self) -> bool {
        self.active_overrides
    }
}

fn steady_samples(count: usize, period_ns: u64) -> Vec<FrameSample> {
    (0..count)
        .map(|i| {
            let t = 1_000_000_000 + (i as u64) * period_ns;
            FrameSample {
                desired_present_ns: t,
                actual_present_ns: t,
                frame_ready_ns: t.saturating_sub(1_000_000),
            }
        })
        .collect()
}

#[test]
fn test_safe_defaults_are_monitoring_only_and_gpu_safe() {
    let cfg = FasConfig::default();
    assert_eq!(cfg.general.operating_mode, OperatingMode::MonitoringOnly);
    assert!(!cfg.hardware.allow_gpu_min_freq);

    let repo_toml = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("config")
        .join("garnet-fas.toml");
    let parsed = load_config(&repo_toml).expect("config/garnet-fas.toml must parse cleanly");
    assert_eq!(parsed.general.operating_mode, OperatingMode::MonitoringOnly);
    assert!(!parsed.hardware.allow_gpu_min_freq);
}

#[test]
fn test_frame_metrics_steady_120fps() {
    let samples = steady_samples(120, 8_333_333);
    let m = compute_frame_metrics(
        &samples,
        120,
        120.0,
        250.0,
        12.0,
        FrameSourceKind::SurfaceFlingerPresentation,
        5000,
    );
    assert_eq!(m.confidence, MetricConfidence::Measured);
    assert!((m.avg_fps - 120.0).abs() < 0.2, "avg_fps={}", m.avg_fps);
    assert_eq!(m.missed_deadlines, 0);
    assert_eq!(m.jank_events, 0);
    assert!(m.p99_frame_time_ms < 8.5);
}

#[test]
fn test_frame_metrics_drops_and_idle_gap_filtered() {
    let mut samples = steady_samples(50, 8_333_333);
    let pause_base = samples.last().unwrap().actual_present_ns + 500_000_000;
    for i in 0..50 {
        let dt = if i % 10 == 5 { 16_666_666 } else { 8_333_333 };
        let prev = samples.last().unwrap().actual_present_ns;
        let t = if i == 0 { pause_base } else { prev + dt };
        samples.push(FrameSample {
            desired_present_ns: t,
            actual_present_ns: t,
            frame_ready_ns: t,
        });
    }
    let m = compute_frame_metrics(
        &samples,
        120,
        120.0,
        250.0,
        12.0,
        FrameSourceKind::SurfaceFlingerPresentation,
        9000,
    );
    assert!(m.avg_fps > 100.0 && m.avg_fps < 120.0);
    assert!(m.missed_deadlines >= 4);
    assert!(m.low_1pct_fps < 70.0);
}

#[test]
fn test_sf_latency_parser_ignores_pending_int64_max() {
    let raw = "8333333\n\
        1000000000\t1000000000\t999000000\n\
        1008333333\t1008333333\t1007000000\n\
        1016666666\t9223372036854775807\t9223372036854775807\n";
    let parsed = parse_sf_latency_output(raw);
    assert_eq!(parsed.refresh_period_ns, 8_333_333);
    assert_eq!(parsed.samples.len(), 2);
}

#[test]
fn test_sf_layer_selection_prefers_surfaceview() {
    let list = "StatusBar#0\n\
        RequestedLayerState{7f849b7 ActivityRecordInputSink com.mobile.legends/com.moba.unityplugin.MobaGameUnityActivity#7438 parentId=7430 z=-2147483648}\n\
        RequestedLayerState{ActivityRecord{95900964 u0 com.mobile.legends/com.moba.unityplugin.MobaGameUnityActivity#7430 parentId=7429}\n\
        RequestedLayerState{a126fc7 SurfaceView[com.mobile.legends/com.moba.unityplugin.MobaGameUnityActivity](BLAST)#7693 parentId=7692}\n\
        RequestedLayerState{a126fc7 SurfaceView[com.mobile.legends/com.moba.unityplugin.MobaGameUnityActivity]#7692 parentId=7691 relativeParentId=7688 z=-2}\n";
    let picked = select_best_layer(list, "com.mobile.legends");
    assert_eq!(
        picked.as_deref(),
        Some("a126fc7 SurfaceView[com.mobile.legends/com.moba.unityplugin.MobaGameUnityActivity](BLAST)#7693")
    );
}

#[test]
fn test_classifier_distinguishes_cpu_gpu_and_thermal() {
    let cfg = FasConfig::default();
    let frame_stressed = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        target_fps: 120,
        missed_deadline_ratio: 0.18,
        p95_frame_time_ms: 14.0,
        ..Default::default()
    };
    let cpu_hot = CpuTelemetry {
        big_util_pct: 85.0,
        total_util_pct: 70.0,
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 10,
        schedstat_available: true,
        schedstat_wait_delta_ns: 20_000_000,
        schedstat_run_delta_ns: 80_000_000,
        ..Default::default()
    };
    let gpu_cool = GpuTelemetry {
        available: true,
        util_pct: 42.0,
        max_freq_hz: 940_000_000,
        cur_freq_hz: 500_000_000,
        ..Default::default()
    };
    let thermal_ok = ThermalTelemetry {
        cpu_max_c: 62.0,
        gpu_max_c: 58.0,
        skin_c: 39.0,
        battery_c: 36.0,
        ..Default::default()
    };

    assert_eq!(
        classify_bottleneck(
            &frame_stressed,
            &cpu_hot,
            &gpu_cool,
            &thermal_ok,
            &cfg.thermal,
            0.7
        ),
        BottleneckClass::CpuBound
    );

    let cpu_cool = CpuTelemetry {
        big_util_pct: 40.0,
        total_util_pct: 35.0,
        ..Default::default()
    };
    let gpu_hot = GpuTelemetry {
        available: true,
        util_pct: 88.0,
        max_freq_hz: 940_000_000,
        cur_freq_hz: 734_000_000,
        ..Default::default()
    };
    assert_eq!(
        classify_bottleneck(
            &frame_stressed,
            &cpu_cool,
            &gpu_hot,
            &thermal_ok,
            &cfg.thermal,
            0.7
        ),
        BottleneckClass::GpuBound
    );

    let thermal_hot = ThermalTelemetry {
        cpu_max_c: 81.0,
        thermal_throttling_active: true,
        ..thermal_ok
    };
    assert_eq!(
        classify_bottleneck(
            &frame_stressed,
            &cpu_hot,
            &gpu_hot,
            &thermal_hot,
            &cfg.thermal,
            0.7
        ),
        BottleneckClass::ThermalLimited
    );
}

#[test]
fn test_controller_hysteresis_thermal_and_observer_failure_decay() {
    let cfg = FasConfig::default();
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);
    let mut ctrl = FasController::default();

    let stressed = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        target_fps: 120,
        missed_deadline_ratio: 0.22,
        p95_frame_time_ms: 15.0,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        ..Default::default()
    };
    let cpu_hot = CpuTelemetry {
        big_util_pct: 84.0,
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 10,
        schedstat_available: true,
        schedstat_wait_delta_ns: 25_000_000,
        schedstat_run_delta_ns: 75_000_000,
        ..Default::default()
    };
    let gpu_ok = GpuTelemetry {
        available: true,
        util_pct: 45.0,
        ..Default::default()
    };
    let thermal_ok = ThermalTelemetry {
        cpu_max_c: 60.0,
        gpu_max_c: 55.0,
        skin_c: 38.0,
        battery_c: 35.0,
        ..Default::default()
    };

    // Single slow window must NOT trigger actuation
    let d1 = ctrl.step(
        1000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &cpu_hot,
        &gpu_ok,
        &thermal_ok,
    );
    assert_eq!(d1.actuation.target_uclamp_min, 0);

    // Second consecutive window triggers CpuRequest
    let d2 = ctrl.step(
        1250,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &cpu_hot,
        &gpu_ok,
        &thermal_ok,
    );
    assert_eq!(d2.state, ControllerState::CpuRequest);
    assert!(d2.actuation.target_uclamp_min > 0);

    // Observer becomes unavailable: actuation must immediately drop to 0
    let unavail = FrameMetrics::default();
    let d_obs = ctrl.step(
        1500,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &unavail,
        &cpu_hot,
        &gpu_ok,
        &thermal_ok,
    );
    assert_eq!(d_obs.state, ControllerState::Observing);
    assert_eq!(d_obs.actuation.target_uclamp_min, 0);
    assert_eq!(d_obs.actuation.big_min_cpus, 2);

    // Thermal spike releases boosts and holds hysteresis
    let thermal_hot = ThermalTelemetry {
        cpu_max_c: 82.0,
        thermal_throttling_active: true,
        ..thermal_ok
    };
    let d3 = ctrl.step(
        2000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &cpu_hot,
        &gpu_ok,
        &thermal_hot,
    );
    assert_eq!(d3.state, ControllerState::ThermalLimited);
    assert_eq!(d3.actuation.target_uclamp_min, 0);
}

#[test]
fn test_arbiter_strictly_blocks_writes_in_monitoring_only_and_observer_failure() {
    let mut arbiter = HardwareArbiter::new();
    let mut backend = MockHardwareBackend::default();
    let mut cfg = FasConfig::default();
    cfg.hardware.allow_gpu_min_freq = true;
    cfg.hardware.allow_core_ctl_min_cpus = true;
    cfg.hardware.allow_cgroup_uclamp = true;
    cfg.hardware.top_app_uclamp_cap = 192;

    let plan = ActuationPlan {
        target_uclamp_min: 512,
        target_uclamp_max: 1024,
        latency_sensitive: true,
        big_min_cpus: 4,
        gpu_min_freq_hz: Some(500_000_000),
        reason: "test".to_string(),
        ..Default::default()
    };
    let gpu = GpuTelemetry {
        available: true,
        max_freq_hz: 940_000_000,
        thermal_pwrlevel: 0,
        ..Default::default()
    };
    let threads = vec!["UnityMain".to_string()];

    // 1. MonitoringOnly MUST make zero hardware writes
    arbiter.apply(
        &mut backend,
        OperatingMode::MonitoringOnly,
        false,
        true,
        ControllerState::CpuRequest,
        &plan,
        &cfg.hardware,
        &gpu,
        Some(1234),
        &threads,
    );
    assert_eq!(backend.task_uclamp_calls, 0);
    assert_eq!(backend.cgroup_uclamp_calls, 0);
    assert_eq!(backend.core_ctl_calls, 0);
    assert_eq!(backend.gpu_floor_calls, 0);

    // 2. Adaptive + healthy observer applies Uclamp/core_ctl (+ GPU when enabled)
    arbiter.apply(
        &mut backend,
        OperatingMode::Adaptive,
        false,
        true,
        ControllerState::BalancedRequest,
        &plan,
        &cfg.hardware,
        &gpu,
        Some(1234),
        &threads,
    );
    assert_eq!(backend.task_uclamp_calls, 1);
    assert_eq!(backend.cgroup_uclamp_calls, 1);
    assert_eq!(backend.core_ctl_calls, 1);
    assert_eq!(backend.gpu_floor_calls, 1);
    assert!(backend.has_active_overrides());

    // 3. Unhealthy observer immediately restores all overrides
    arbiter.apply(
        &mut backend,
        OperatingMode::Adaptive,
        false,
        false,
        ControllerState::CpuRequest,
        &plan,
        &cfg.hardware,
        &gpu,
        Some(1234),
        &threads,
    );
    assert!(!backend.has_active_overrides());
    assert_eq!(backend.restore_calls, 1);
}

#[test]
fn test_standalone_resource_ownership_table() {
    let ro = build_resource_ownership(false);
    assert!(ro
        .iter()
        .any(|o| o.resource.contains("KGSL") && o.fas_access.contains("Read-only")));
    let rw = build_resource_ownership(true);
    assert!(rw
        .iter()
        .any(|o| o.resource.contains("KGSL") && o.fas_access.contains("Conditional floor")));
    assert!(ro
        .iter()
        .all(|o| !o.owner.contains("AZenith") && !o.notes.contains("AZenith")));
}

#[test]
fn test_snapshot_guard_and_crash_backup_recovery() {
    let tmp = std::env::temp_dir().join("garnet_fas_test_guard.txt");
    let backup = std::env::temp_dir().join("garnet_fas_test_backup.json");
    std::fs::write(&tmp, "2\n").unwrap();
    let p = tmp.to_string_lossy().to_string();

    {
        let mut guard = SysfsSnapshotGuard::default();
        guard.write_with_backup(&p, "4").unwrap();
        assert_eq!(std::fs::read_to_string(&tmp).unwrap().trim(), "4");
    }
    assert_eq!(std::fs::read_to_string(&tmp).unwrap().trim(), "2");

    // Simulate SIGKILL crash leaving backup file behind with node still at 4
    std::fs::write(&tmp, "4").unwrap();
    let backup_json = serde_json::json!({ "nodes": { p.clone(): "2" } }).to_string();
    std::fs::write(&backup, backup_json).unwrap();
    let tmp_prefix = std::env::temp_dir().to_string_lossy().to_string();
    let errs = SysfsHardwareBackend::recover_from_crash_backup_with_allowlist(
        &backup,
        &[tmp_prefix.as_str()],
    );
    assert!(errs.is_empty());
    assert_eq!(std::fs::read_to_string(&tmp).unwrap().trim(), "2");
    assert!(!backup.exists());

    let _ = std::fs::remove_file(&tmp);
}


#[test]
fn test_ipc_dispatch_protocol_and_safe_disable() {
    let tmp_dir = std::env::temp_dir().join("garnet_fas_ipc_test");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let cfg_path = tmp_dir.join("garnet-fas.toml");
    let games_path = tmp_dir.join("games.toml");

    let shared = Arc::new(Mutex::new(SharedDaemonState {
        config: FasConfig::default(),
        games: GamesConfig {
            games: vec![GameProfileEntry {
                package: "com.mobile.legends".to_string(),
                display_name: "Mobile Legends: Bang Bang".to_string(),
                enabled: true,
                target_fps: 120,
                profile: FasProfile::Gaming,
                monitoring_only: true,
                renderer_hint: "skiavkthreaded".to_string(),
                critical_threads: vec!["UnityMain".to_string()],
                last_benchmark_avg_fps: 0.0,
                last_benchmark_1pct_low: 0.0,
                gl_driver: Default::default(),
                lite_mode: false,
                dnd_during_game: false,
                display_refresh_override_hz: None,
                gamemanager_downscale: None,
            }],
        },
        config_path: cfg_path,
        games_path,
        snapshot: DaemonSnapshot {
            engine_version: "1.0.0".to_string(),
            protocol_version: PROTOCOL_VERSION,
            timestamp_ms: 1000,
            elapsed_realtime_ms: 1000,
            device_codename: "garnet".to_string(),
            device_model: "23122PCD1G".to_string(),
            operating_mode: OperatingMode::MonitoringOnly,
            profile: FasProfile::Gaming,
            controller_state: ControllerState::Idle,
            bottleneck: BottleneckClass::Unknown,
            bottleneck_signals: BottleneckSignals::default(),
            active_game: None,
            frame: FrameMetrics::default(),
            cpu: CpuTelemetry::default(),
            gpu: GpuTelemetry::default(),
            thermal: ThermalTelemetry::default(),
            actuation: Default::default(),
            resource_ownership: Vec::new(),
            observer_status: "idle".to_string(),
            ebpf_status: "disabled".to_string(),
            daemon_rss_kb: 0,
            daemon_cpu_pct: 0.0,
            daemon_affinity: None,
            session_recording: false,
            last_error: None,
            observer_backend: "surfaceflinger_latency".to_string(),
            ebpf_fallback_reason: None,
            activation_tier: Default::default(),
            system_profile_mode: Default::default(),
            active_system_profile: Default::default(),
            disable_all_tweaks: false,
            screen_state: Default::default(),
            journal_summary: Default::default(),
            macro_caps: Default::default(),
            thermal_zone: Default::default(),
            session_recording_mode: Default::default(),
        },
        hardware: HardwareCapabilitiesReport {
            codename: "garnet".to_string(),
            model: "23122PCD1G".to_string(),
            android_version: "16".to_string(),
            kernel_version: "5.10.272".to_string(),
            is_garnet_verified: true,
            policy0_available: true,
            policy4_available: true,
            uclamp_supported: true,
            core_ctl_supported: true,
            kgsl_available: true,
            surfaceflinger_available: true,
            ebpf_uprobe_prereqs: true,
            btf_available: false,
            selinux_mode: "Enforcing".to_string(),
            cpu_topology: CpuTopologyInfo::default(),
        },
        sessions: Vec::new(),
        scorecards: Vec::new(),
        config_dirty: false,
        pending_downscale_resets: Vec::new(),
        force_restore_overrides: false,
        active_session: Default::default(),
        pending_manual_start_pkg: None,
        pending_manual_stop_id: None,
    }));

    let logger = RingLogger::new(None, 50);

    // Protocol mismatch must fail
    let bad_ping = dispatch_request(
        IpcRequest::Ping {
            client_protocol: 99,
        },
        &shared,
        &logger,
    );
    assert!(matches!(bad_ping, IpcResponse::Err { .. }));

    let resp = dispatch_request(
        IpcRequest::SetProfile {
            profile: FasProfile::Competitive,
        },
        &shared,
        &logger,
    );
    assert!(matches!(resp, IpcResponse::Ok { .. }));
    assert_eq!(
        shared.lock().unwrap().config.general.profile,
        FasProfile::Competitive
    );

    let resp2 = dispatch_request(IpcRequest::SafeDisable, &shared, &logger);
    assert!(matches!(resp2, IpcResponse::Ok { .. }));
    assert_eq!(
        shared.lock().unwrap().config.general.operating_mode,
        OperatingMode::Disabled
    );
    assert!(shared.lock().unwrap().force_restore_overrides);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_crash_and_uninstall_backup_restores_exact_captured_sentinels() {
    use garnet_fas::arbiter::OverrideBackup;
    use std::collections::HashMap;

    let tmp_dir = std::env::temp_dir().join("garnet_fas_sentinel_restore");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    let n1 = tmp_dir.join("uclamp_min");
    let n2 = tmp_dir.join("min_cpus");
    // Simulate modified runtime values before uninstall/recovery
    std::fs::write(&n1, "62.50").unwrap();
    std::fs::write(&n2, "4").unwrap();

    let mut captured = HashMap::new();
    // Custom non-default captured originals (NOT 0.00 / 2)
    captured.insert(n1.to_string_lossy().to_string(), "18.75".to_string());
    captured.insert(n2.to_string_lossy().to_string(), "1".to_string());

    let backup_file = tmp_dir.join("overrides_backup.json");
    std::fs::write(
        &backup_file,
        serde_json::to_string(&OverrideBackup {
            nodes: captured,
            tids: vec![],
        })
        .unwrap(),
    )
    .unwrap();

    let tmp_prefix = tmp_dir.to_string_lossy().to_string();
    let errs = SysfsHardwareBackend::recover_from_crash_backup_with_allowlist(
        &backup_file,
        &[tmp_prefix.as_str()],
    );
    assert!(errs.is_empty());
    assert_eq!(std::fs::read_to_string(&n1).unwrap(), "18.75");
    assert_eq!(std::fs::read_to_string(&n2).unwrap(), "1");
    assert!(!backup_file.exists());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_simultaneous_gpu_saturation_and_thermal_warning_not_hidden() {
    let cfg = FasConfig::default();
    let frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 80,
        target_fps: 120,
        missed_deadline_ratio: 0.90,
        p95_frame_time_ms: 25.0,
        ..Default::default()
    };
    let cpu = CpuTelemetry {
        little_util_pct: 42.0,
        big_util_pct: 58.0,
        total_util_pct: 50.0,
        ..Default::default()
    };
    let gpu = GpuTelemetry {
        available: true,
        util_pct: 98.8,
        cur_freq_hz: 940_000_000,
        max_freq_hz: 940_000_000,
        thermal_pwrlevel: 0,
        ..Default::default()
    };
    let thermal = ThermalTelemetry {
        cpu_max_c: 68.0,
        gpu_max_c: 77.6,
        skin_c: 41.0,
        battery_c: 37.5,
        ..Default::default()
    };

    let (primary, signals) =
        evaluate_bottleneck_signals(&frame, &cpu, &gpu, &thermal, &cfg.thermal, 0.70);
    // v3.2.3: gpu_max_c = 77.6 is warning-level (>= 74.0, < 82.0 critical), so it must NOT
    // produce BottleneckClass::ThermalLimited; it enters Zone 1 ThermalGuard while preserving GPU classification.
    assert_eq!(primary, BottleneckClass::GpuBound);
    assert!(signals.gpu_saturated);
    assert!(signals.thermal_warning);
    assert!(!signals.cpu_saturated);
    assert!(signals
        .simultaneous_flags
        .contains(&"gpu_saturated".to_string()));
    assert!(signals
        .simultaneous_flags
        .contains(&"thermal_warning".to_string()));

    let mut ctrl = FasController::default();
    let decision = ctrl.step(
        5000,
        OperatingMode::Adaptive,
        true,
        false,
        &cfg.profiles.gaming,
        &cfg.thermal,
        &cfg.hardware,
        &frame,
        &cpu,
        &gpu,
        &thermal,
    );
    assert_ne!(decision.state, ControllerState::ThermalLimited);
    assert_eq!(
        decision.actuation.thermal_zone,
        garnet_fas::types::ThermalZone::ThermalGuard
    );
    assert_eq!(decision.actuation.big_min_cpus, 2);
    assert!(decision.bottleneck_signals.gpu_saturated);
    assert!(decision.bottleneck_signals.thermal_warning);
}

#[test]
fn test_snapshot_guard_deduplicates_writes_and_tracks_dirty() {
    let tmp_dir = std::env::temp_dir().join(format!("garnet_fas_guard_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let node = tmp_dir.join("min_cpus");
    std::fs::write(&node, "2").unwrap();
    let node_s = node.to_string_lossy().to_string();

    let mut guard = SysfsSnapshotGuard::default();
    assert!(!guard.take_backup_dirty());

    guard.write_with_backup(&node_s, "4").unwrap();
    assert!(guard.take_backup_dirty());
    assert_eq!(std::fs::read_to_string(&node).unwrap(), "4");

    // Repeated write of identical value must be skipped without re-marking dirty.
    guard.write_with_backup(&node_s, "4").unwrap();
    assert!(!guard.take_backup_dirty());

    let errs = guard.restore_all();
    assert!(errs.is_empty());
    assert_eq!(std::fs::read_to_string(&node).unwrap(), "2");
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_thermal_monitor_filters_disabled_zones_and_garnet_cdevs() {
    assert!(!should_include_thermal_zone("battery", Some("disabled\n")));
    assert!(should_include_thermal_zone("batt_therm", Some("enabled\n")));
    assert!(should_include_cooling_device("gpu"));
    assert!(!should_include_cooling_device("ddr-cdev"));
    assert!(!should_include_cooling_device("display-fps"));
    assert!(should_include_cooling_device("pause-cpu7"));
    assert!(should_include_cooling_device("thermal-pause-0F"));
    assert!(!should_include_cooling_device("panel0-backlight"));

    let tmp_dir = std::env::temp_dir().join(format!("garnet_fas_therm_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(tmp_dir.join("thermal_zone74")).unwrap();
    std::fs::write(tmp_dir.join("thermal_zone74/type"), "battery\n").unwrap();
    std::fs::write(tmp_dir.join("thermal_zone74/mode"), "disabled\n").unwrap();
    std::fs::write(tmp_dir.join("thermal_zone74/temp"), "31900\n").unwrap();

    std::fs::create_dir_all(tmp_dir.join("thermal_zone71")).unwrap();
    std::fs::write(tmp_dir.join("thermal_zone71/type"), "batt_therm\n").unwrap();
    std::fs::write(tmp_dir.join("thermal_zone71/mode"), "enabled\n").unwrap();
    std::fs::write(tmp_dir.join("thermal_zone71/temp"), "36500\n").unwrap();

    std::fs::create_dir_all(tmp_dir.join("thermal_zone65")).unwrap();
    std::fs::write(tmp_dir.join("thermal_zone65/type"), "quiet_therm\n").unwrap();
    std::fs::write(tmp_dir.join("thermal_zone65/mode"), "enabled\n").unwrap();
    std::fs::write(tmp_dir.join("thermal_zone65/temp"), "38200\n").unwrap();

    std::fs::create_dir_all(tmp_dir.join("thermal_zone35")).unwrap();
    std::fs::write(tmp_dir.join("thermal_zone35/type"), "cpu-0-0\n").unwrap();
    std::fs::write(tmp_dir.join("thermal_zone35/mode"), "enabled\n").unwrap();
    std::fs::write(tmp_dir.join("thermal_zone35/temp"), "61000\n").unwrap();

    std::fs::create_dir_all(tmp_dir.join("cooling_device27")).unwrap();
    std::fs::write(tmp_dir.join("cooling_device27/type"), "gpu\n").unwrap();
    std::fs::write(tmp_dir.join("cooling_device27/cur_state"), "2\n").unwrap();

    std::fs::create_dir_all(tmp_dir.join("cooling_device29")).unwrap();
    std::fs::write(tmp_dir.join("cooling_device29/type"), "ddr-cdev\n").unwrap();
    std::fs::write(tmp_dir.join("cooling_device29/cur_state"), "1\n").unwrap();

    std::fs::create_dir_all(tmp_dir.join("cooling_device11")).unwrap();
    std::fs::write(tmp_dir.join("cooling_device11/type"), "pause-cpu7\n").unwrap();
    std::fs::write(tmp_dir.join("cooling_device11/cur_state"), "1\n").unwrap();

    std::fs::create_dir_all(tmp_dir.join("cooling_device33")).unwrap();
    std::fs::write(tmp_dir.join("cooling_device33/type"), "panel0-backlight\n").unwrap();
    std::fs::write(tmp_dir.join("cooling_device33/cur_state"), "200\n").unwrap();

    let mon = ThermalMonitor::from_base_dir(&tmp_dir);
    assert!(!mon.zone_types().contains(&"battery"));
    assert!(mon.zone_types().contains(&"batt_therm"));
    assert!(!mon.cooling_device_types().contains(&"panel0-backlight"));

    let tel = mon.read_with_battery_temp_path(0, None);
    assert!((tel.battery_c - 36.5).abs() < 0.01);
    assert!((tel.skin_c - 38.2).abs() < 0.01);
    assert!((tel.cpu_max_c - 61.0).abs() < 0.01);
    assert!(tel.thermal_throttling_active);
    assert!(tel.active_cooling_reasons.contains(&"gpu=2".to_string()));
    assert!(!tel
        .active_cooling_reasons
        .contains(&"ddr-cdev=1".to_string()));
    assert!(tel
        .active_cooling_reasons
        .contains(&"pause-cpu7=1".to_string()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_top_app_cgroup_game_detection_prefers_main_pid_and_ignores_cached() {
    let tmp_dir = std::env::temp_dir().join(format!("garnet_fas_det_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let proc_root = tmp_dir.join("proc");
    std::fs::create_dir_all(proc_root.join("4000")).unwrap();
    std::fs::write(proc_root.join("4000/oom_score_adj"), "900\n").unwrap();
    std::fs::write(proc_root.join("4000/cmdline"), b"com.mobile.legends\0").unwrap();

    std::fs::create_dir_all(proc_root.join("4001")).unwrap();
    std::fs::write(proc_root.join("4001/oom_score_adj"), "0\n").unwrap();
    std::fs::write(
        proc_root.join("4001/cmdline"),
        b"com.mobile.legends:UnityKillsMe\0",
    )
    .unwrap();

    std::fs::create_dir_all(proc_root.join("4002")).unwrap();
    std::fs::write(proc_root.join("4002/oom_score_adj"), "0\n").unwrap();
    std::fs::write(proc_root.join("4002/cmdline"), b"com.mobile.legends\0").unwrap();

    let cgroup_procs = tmp_dir.join("cgroup.procs");
    std::fs::write(&cgroup_procs, "4000\n4001\n4002\n").unwrap();

    let games = GamesConfig {
        games: vec![GameProfileEntry {
            package: "com.mobile.legends".to_string(),
            display_name: "Mobile Legends".to_string(),
            profile: FasProfile::Gaming,
            target_fps: 120,
            enabled: true,
            monitoring_only: false,
            renderer_hint: "unity".to_string(),
            critical_threads: vec!["UnityMain".to_string()],
            last_benchmark_avg_fps: 0.0,
            last_benchmark_1pct_low: 0.0,
            gl_driver: Default::default(),
            lite_mode: false,
            dnd_during_game: false,
            display_refresh_override_hz: None,
            gamemanager_downscale: None,
        }],
    };

    let detected = detect_from_top_app_cgroup(&games, &cgroup_procs, &proc_root).unwrap();
    assert_eq!(detected.package, "com.mobile.legends");
    assert_eq!(detected.pid, 4002);

    assert_eq!(
        parse_dumpsys_focus_output(
            "  topResumedActivity=ActivityRecord{abc u0 com.HoYoverse.hkrpgoversea/.MainActivity t12}"
        )
        .as_deref(),
        Some("com.HoYoverse.hkrpgoversea")
    );
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_single_big_core_saturation_classifies_cpu_bound() {
    let cfg = FasConfig::default();
    let frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        target_fps: 120,
        missed_deadline_ratio: 0.14,
        p95_frame_time_ms: 13.0,
        ..Default::default()
    };
    // Cluster big_util_pct is only 44%, but one A78 core (UnityMain) is pegged at 94%.
    let cpu = CpuTelemetry {
        little_util_pct: 32.0,
        big_util_pct: 44.0,
        max_big_core_util_pct: 94.0,
        total_util_pct: 38.0,
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 12,
        schedstat_available: true,
        schedstat_wait_delta_ns: 25_000_000,
        schedstat_run_delta_ns: 75_000_000,
        ..Default::default()
    };
    let gpu = GpuTelemetry {
        available: true,
        util_pct: 45.0,
        ..Default::default()
    };
    let thermal = ThermalTelemetry {
        cpu_max_c: 62.0,
        gpu_max_c: 58.0,
        skin_c: 39.0,
        battery_c: 36.0,
        ..Default::default()
    };

    let (class, signals) =
        evaluate_bottleneck_signals(&frame, &cpu, &gpu, &thermal, &cfg.thermal, 0.70);
    assert!(signals.cpu_saturated);
    assert_eq!(class, BottleneckClass::CpuBound);

    // Even with elevated late_fence_ratio and gpu.util_pct just below 60%, single-core CPU stall MUST stay CpuBound
    let frame_with_late_fence = FrameMetrics {
        late_fence_ratio: 0.60,
        ..frame
    };
    let gpu_under_60 = GpuTelemetry {
        available: true,
        util_pct: 59.0,
        ..Default::default()
    };
    let (class2, signals2) = evaluate_bottleneck_signals(
        &frame_with_late_fence,
        &cpu,
        &gpu_under_60,
        &thermal,
        &cfg.thermal,
        0.70,
    );
    assert!(signals2.cpu_saturated);
    assert!(!signals2.gpu_saturated);
    assert_eq!(class2, BottleneckClass::CpuBound);
}

#[test]
fn test_thermal_hysteresis_holds_for_skin_and_battery_domains() {
    let cfg = FasConfig::default();
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);
    let mut ctrl = FasController::default();

    let stressed = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        target_fps: 120,
        missed_deadline_ratio: 0.15,
        p95_frame_time_ms: 13.0,
        ..Default::default()
    };
    let cpu_hot = CpuTelemetry {
        big_util_pct: 82.0,
        ..Default::default()
    };
    let gpu_ok = GpuTelemetry {
        available: true,
        util_pct: 40.0,
        ..Default::default()
    };

    // Skin temp triggers Zone 2 ThermalLimited (crit=47.5, crit_hyst=1.5 -> exit at <= 46.0)
    // and drops into Zone 1 ThermalGuard (warn=45.5, hyst=1.0 -> exit at <= 44.5)
    let skin_hot = ThermalTelemetry {
        cpu_max_c: 65.0,
        gpu_max_c: 60.0,
        skin_c: 47.7,
        battery_c: 39.0,
        ..Default::default()
    };
    let d1 = ctrl.step(
        1000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &cpu_hot,
        &gpu_ok,
        &skin_hot,
    );
    assert_eq!(d1.state, ControllerState::ThermalLimited);
    assert_eq!(
        d1.actuation.thermal_zone,
        garnet_fas::types::ThermalZone::ThermalLimited
    );

    // Skin drops to 46.5 (> 46.0) while CPU/GPU are cool -> MUST stay Zone 2 ThermalLimited
    let skin_warm = ThermalTelemetry {
        skin_c: 46.5,
        ..skin_hot.clone()
    };
    let d2 = ctrl.step(
        2000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &cpu_hot,
        &gpu_ok,
        &skin_warm,
    );
    assert_eq!(d2.state, ControllerState::ThermalLimited);
    assert_eq!(d2.actuation.reason, "thermal_hysteresis_hold");

    // Skin drops to 45.8 (<= 46.0), battery is 43.5 (> 44.5 - 1.5 = 43.0) -> STILL hold Zone 2
    let batt_warm = ThermalTelemetry {
        skin_c: 45.8,
        battery_c: 43.5,
        ..skin_hot.clone()
    };
    let d3 = ctrl.step(
        3000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &cpu_hot,
        &gpu_ok,
        &batt_warm,
    );
    assert_eq!(d3.state, ControllerState::ThermalLimited);

    // Battery drops to 42.9 (<= 43.0) while skin is still 45.8 -> exits Zone 2 directly into Zone 1
    let to_guard = ThermalTelemetry {
        skin_c: 45.8,
        battery_c: 42.9,
        ..skin_hot.clone()
    };
    let d4 = ctrl.step(
        4000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &cpu_hot,
        &gpu_ok,
        &to_guard,
    );
    assert_ne!(d4.state, ControllerState::ThermalLimited);
    assert_eq!(
        d4.actuation.thermal_zone,
        garnet_fas::types::ThermalZone::ThermalGuard
    );

    // All 4 domains <= warn - split_hyst (skin <= 44.5, battery <= 41.5) -> exits Zone 1 to Normal
    let all_cool = ThermalTelemetry {
        skin_c: 44.0,
        battery_c: 41.0,
        ..skin_hot
    };
    let d5 = ctrl.step(
        5000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &cpu_hot,
        &gpu_ok,
        &all_cool,
    );
    assert_eq!(
        d5.actuation.thermal_zone,
        garnet_fas::types::ThermalZone::Normal
    );
}

#[test]
fn test_severity_escalation_gradual_core_ctl_recovery_and_eco_respect() {
    let mut cfg = FasConfig::default();
    cfg.hardware.allow_core_ctl_min_cpus = true;
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);
    let mut ctrl = FasController::default();

    let severe_frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 100,
        target_fps: 120,
        missed_deadline_ratio: 0.08,
        p95_frame_time_ms: 10.0,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        fast_sample_count: 28,
        fast_missed_deadline_ratio: 0.30, // >= 0.045 * 2.5 = 0.1125 -> +2 tier escalation!
        fast_p95_frame_time_ms: 14.5,
        fast_p99_frame_time_ms: 16.0,
        ..Default::default()
    };
    let stable_frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 100,
        target_fps: 120,
        missed_deadline_ratio: 0.0,
        p95_frame_time_ms: 8.35,
        fast_sample_count: 28,
        fast_missed_deadline_ratio: 0.0,
        fast_p95_frame_time_ms: 8.35,
        fast_p99_frame_time_ms: 8.40,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        ..Default::default()
    };
    let cpu_hot = CpuTelemetry {
        big_util_pct: 85.0,
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 12,
        schedstat_available: true,
        schedstat_wait_delta_ns: 25_000_000,
        schedstat_run_delta_ns: 75_000_000,
        ..Default::default()
    };
    let gpu_ok = GpuTelemetry {
        available: true,
        util_pct: 40.0,
        ..Default::default()
    };
    let thermal_ok = ThermalTelemetry {
        cpu_max_c: 60.0,
        gpu_max_c: 55.0,
        skin_c: 38.0,
        battery_c: 35.0,
        ..Default::default()
    };

    // Trigger 1 & 2 -> jumps straight to Tier 2 (uclamp 320, big_min_cpus 3)
    let mut t = 1000u64;
    for _ in 0..2 {
        ctrl.step(
            t,
            OperatingMode::Adaptive,
            true,
            false,
            tuning,
            &cfg.thermal,
            &cfg.hardware,
            &severe_frame,
            &cpu_hot,
            &gpu_ok,
            &thermal_ok,
        );
        t += 800;
    }
    // Two more severe ticks -> jumps Tier 2 -> Tier 4 (uclamp 640, big_min_cpus 4)
    for _ in 0..2 {
        t += 800;
        let d = ctrl.step(
            t,
            OperatingMode::Adaptive,
            true,
            false,
            tuning,
            &cfg.thermal,
            &cfg.hardware,
            &severe_frame,
            &cpu_hot,
            &gpu_ok,
            &thermal_ok,
        );
        if d.actuation.target_uclamp_min == 640 {
            assert_eq!(d.actuation.big_min_cpus, 4);
        }
    }

    ctrl.set_anti_bounce_hold(false); // Verify pure 0-decay path when placement hold is disabled

    // Gradual recovery step-down: Tier 4 (big=4) -> Tier 3 (big=3) -> Tier 2 (big=3) -> Tier 1 (big=2) -> Tier 0 (Stable)
    let mut saw_big_3 = false;
    let mut saw_recovery = false;
    let mut saw_clean_stable = false;
    for _ in 0..30 {
        t += 800;
        let d = ctrl.step(
            t,
            OperatingMode::Adaptive,
            true,
            false,
            tuning,
            &cfg.thermal,
            &cfg.hardware,
            &stable_frame,
            &cpu_hot,
            &gpu_ok,
            &thermal_ok,
        );
        if d.state == ControllerState::Recovery {
            saw_recovery = true;
            if d.actuation.big_min_cpus == 3 {
                saw_big_3 = true;
            }
            assert!(
                d.actuation.target_uclamp_min > 0 || d.actuation.big_min_cpus > 2,
                "Recovery must not emit zero-boost state"
            );
        }
        if d.state == ControllerState::Stable {
            saw_clean_stable = true;
            assert_eq!(d.actuation.target_uclamp_min, 0);
            assert_eq!(d.actuation.big_min_cpus, 2);
            break;
        }
    }
    assert!(saw_recovery && saw_big_3 && saw_clean_stable);
}

#[test]
fn test_weighted_uclamp_scoped_cgroup_and_dual_window_blast_fence() {
    use garnet_fas::cpu::uclamp::compute_thread_uclamp_min;

    assert_eq!(compute_thread_uclamp_min("UnityMain", 640), 640);
    assert_eq!(compute_thread_uclamp_min("RenderThread", 640), 640);
    assert_eq!(compute_thread_uclamp_min("UnityGfxDeviceW", 640), 480);
    assert_eq!(compute_thread_uclamp_min("Job.Worker 0", 640), 256);
    assert_eq!(compute_thread_uclamp_min("UnityMain", 0), 0);

    // Default v1.2.0 policy: per-task uclamp succeeded, so broad top-app cgroup uclamp stays disabled.
    let mut arbiter = HardwareArbiter::new();
    let mut backend = MockHardwareBackend::default();
    let mut cfg = FasConfig::default();
    let mut plan = ActuationPlan {
        target_uclamp_min: 640,
        target_uclamp_max: 1024,
        latency_sensitive: true,
        big_min_cpus: 3,
        gpu_min_freq_hz: None,
        reason: "test".to_string(),
        ..Default::default()
    };
    arbiter.apply_with_readback(
        &mut backend,
        OperatingMode::Adaptive,
        false,
        true,
        ControllerState::CpuRequest,
        &mut plan,
        &cfg.hardware,
        &GpuTelemetry::default(),
        Some(1234),
        &["UnityMain".to_string()],
    );
    assert_eq!(plan.clamped_tids_count, 1);
    assert_eq!(backend.cgroup_uclamp_calls, 0);

    // When explicit top-app cgroup floor is enabled, cap to min(640/3, 192)=192.
    cfg.hardware.allow_cgroup_uclamp = true;
    cfg.hardware.top_app_uclamp_cap = 192;
    arbiter.apply_with_readback(
        &mut backend,
        OperatingMode::Adaptive,
        false,
        true,
        ControllerState::CpuRequest,
        &mut plan,
        &cfg.hardware,
        &GpuTelemetry::default(),
        Some(1234),
        &["UnityMain".to_string()],
    );
    assert_eq!(backend.last_uclamp_min, 192);

    // Dual-window stats + BLAST constant swapchain queue offset (25ms offset must give 0 late_fence_ratio)
    let mut samples: Vec<FrameSample> = (0..120)
        .map(|i| {
            let actual = 1_000_000_000 + (i as u64) * 8_333_333;
            let desired = actual - 25_000_000; // constant 25ms BLAST queue lead
            let ready = actual - 1_500_000;
            // Last 10 frames spike to 16.6ms (only ~8% of 120-frame display window, ~35% of 28-frame fast window)
            let extra = if i >= 110 {
                (i - 109) as u64 * 8_333_333
            } else {
                0
            };
            FrameSample {
                desired_present_ns: desired + extra,
                actual_present_ns: actual + extra,
                frame_ready_ns: ready + extra,
            }
        })
        .collect();
    let m = compute_frame_metrics(
        &samples,
        120,
        120.0,
        250.0,
        12.0,
        FrameSourceKind::SurfaceFlingerPresentation,
        7777,
    );
    assert_eq!(m.fast_sample_count, 28);
    assert!(m.fast_missed_deadline_ratio > m.missed_deadline_ratio * 2.0);
    assert!(
        m.late_fence_ratio < 0.05,
        "constant BLAST offset caused false late fence: {}",
        m.late_fence_ratio
    );

    // Inject delayed frame_ready_ns on last 10 frames -> late_fence_ratio must rise
    for s in samples.iter_mut().skip(110) {
        s.frame_ready_ns += 6_000_000;
    }
    let m2 = compute_frame_metrics(
        &samples,
        120,
        120.0,
        250.0,
        12.0,
        FrameSourceKind::SurfaceFlingerPresentation,
        7778,
    );
    assert!(m2.late_fence_ratio > 0.05);
}

#[test]
fn test_v120_config_migration_and_invalid_preservation() {
    use garnet_fas::config::{merge_config_file, merge_games_file};

    let tmp_dir = std::env::temp_dir().join(format!("garnet_v120_cfg_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    let cfg_path = tmp_dir.join("garnet-fas.toml");
    let v110_toml = r#"
[general]
operating_mode = "adaptive"
profile = "competitive"
[thermal]
cpu_warn_temp_c = 82.0
[azenith]
respect_thermalcore = false
respect_azenith_profile = true
"#;
    std::fs::write(&cfg_path, v110_toml).unwrap();
    let merged = merge_config_file(&cfg_path, None).unwrap();
    // Legacy pre-v4 configs must migrate into Monitoring Only / Monitor Only.
    assert_eq!(merged.general.operating_mode, OperatingMode::MonitoringOnly);
    assert_eq!(merged.general.activation_tier, ActivationTier::MonitorOnly);
    assert_eq!(merged.general.profile, FasProfile::Competitive);
    assert!((merged.thermal.cpu_warn_temp_c - 82.0).abs() < 0.01);
    assert!((merged.thermal.taper_margin_c - 3.5).abs() < 0.01);
    assert!(!merged.hardware.allow_cgroup_uclamp);
    assert!(std::fs::read_dir(&tmp_dir)
        .unwrap()
        .filter_map(Result::ok)
        .any(|e| e
            .file_name()
            .to_string_lossy()
            .starts_with("garnet-fas.toml.bak.")));

    // Invalid TOML must return error and leave the user file intact.
    let bad_path = tmp_dir.join("broken.toml");
    std::fs::write(&bad_path, "not valid [[ toml").unwrap();
    assert!(merge_config_file(&bad_path, None).is_err());
    assert_eq!(
        std::fs::read_to_string(&bad_path).unwrap(),
        "not valid [[ toml"
    );

    // Existing custom games must survive merge while shipped defaults append.
    let games_path = tmp_dir.join("games.toml");
    let shipped_games_path = tmp_dir.join("shipped_games.toml");
    let user_games = r#"
[[games]]
package = "com.custom.game"
display_name = "Custom Game"
profile = "competitive"
target_fps = 90
enabled = true
monitoring_only = false
renderer_hint = "unity"
"#;
    let shipped_games = r#"
[[games]]
package = "com.mobile.legends"
display_name = "Mobile Legends"
profile = "gaming"
target_fps = 120
enabled = true
monitoring_only = true
renderer_hint = "unity"
"#;
    std::fs::write(&games_path, user_games).unwrap();
    std::fs::write(&shipped_games_path, shipped_games).unwrap();
    let merged_games = merge_games_file(&games_path, Some(&shipped_games_path)).unwrap();
    assert!(merged_games
        .games
        .iter()
        .any(|g| g.package == "com.custom.game"));
    assert!(merged_games
        .games
        .iter()
        .any(|g| g.package == "com.mobile.legends"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v120_thermal_taper_and_invalid_sensor_safety() {
    let mut cfg = FasConfig::default();
    cfg.thermal.taper_margin_c = 3.5;

    let tmp_dir =
        std::env::temp_dir().join(format!("garnet_v120_therm_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let zones = [
        ("thermal_zone0", "cpuss-0", "65000"),
        ("thermal_zone1", "gpuss-0", "60000"),
        ("thermal_zone2", "quiet_therm", "38000"),
        ("thermal_zone3", "battery", "36000"),
    ];
    for (zn, kind, temp) in zones {
        let z = tmp_dir.join(zn);
        std::fs::create_dir_all(&z).unwrap();
        std::fs::write(z.join("type"), format!("{}\n", kind)).unwrap();
        std::fs::write(z.join("temp"), format!("{}\n", temp)).unwrap();
    }

    let mon = ThermalMonitor::from_base_dir(&tmp_dir);
    // During 3s startup grace -> Observing / Estimated, taper removed (always 1.0).
    let grace = mon.read_with_battery_temp_path_and_config_at_ms(0, None, &cfg.thermal, 1_000);
    assert!(grace.startup_grace_active);
    assert_eq!(grace.sensor_confidence, MetricConfidence::Estimated);
    assert!((grace.thermal_taper_scale - 1.0).abs() < 0.001);
    assert!(!grace.emergency_brake_active);

    // Past 3s startup grace with all 4 mandatory domains fresh -> Measured, taper still 1.0.
    let cool = mon.read_with_battery_temp_path_and_config_at_ms(0, None, &cfg.thermal, 4_100);
    assert!(!cool.startup_grace_active);
    assert_eq!(cool.sensor_confidence, MetricConfidence::Measured);
    assert!((cool.thermal_taper_scale - 1.0).abs() < 0.001);
    assert!(!cool.predictive_taper_active);

    // At skin warning threshold (45.5C) -> diagnostic Warning only, no Emergency Brake, no taper.
    std::fs::write(tmp_dir.join("thermal_zone2/temp"), "45500\n").unwrap();
    let at_warn = mon.read_with_battery_temp_path_and_config_at_ms(0, None, &cfg.thermal, 4_900);
    assert!((at_warn.thermal_taper_scale - 1.0).abs() < 0.001);
    assert!(!at_warn.emergency_brake_active);
    assert!(at_warn.optional_dplus_blocked);
    assert!(!at_warn.boost_escalation_frozen);

    // Missing/unavailable thermal sensors past startup grace -> Unavailable + Emergency Brake.
    let empty_dir = tmp_dir.join("empty_thermal");
    std::fs::create_dir_all(&empty_dir).unwrap();
    let missing_mon = ThermalMonitor::from_base_dir(&empty_dir);
    let in_grace =
        missing_mon.read_with_battery_temp_path_and_config_at_ms(0, None, &cfg.thermal, 1_000);
    assert!(!in_grace.emergency_brake_active);
    assert!(in_grace.startup_grace_active);
    let unavailable =
        missing_mon.read_with_battery_temp_path_and_config_at_ms(0, None, &cfg.thermal, 4_100);
    assert_eq!(unavailable.sensor_confidence, MetricConfidence::Unavailable);
    assert!(unavailable.emergency_brake_active);
    assert!((unavailable.thermal_taper_scale - 1.0).abs() < 0.001);

    // Verify controller does NOT taper Condition C uclamp.min on warning temperature alone.
    let mut ctrl = FasController::default();
    let tuning = cfg.profiles.for_profile(cfg.general.profile);
    let frame_bad = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        avg_fps: 100.0,
        missed_deadline_ratio: 0.25,
        fast_missed_deadline_ratio: 0.35,
        p95_frame_time_ms: 15.0,
        fast_p95_frame_time_ms: 16.0,
        p99_frame_time_ms: 19.0,
        fast_p99_frame_time_ms: 21.0,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        ..Default::default()
    };
    let cpu_hot = CpuTelemetry {
        little_util_pct: 40.0,
        big_util_pct: 78.0,
        max_big_core_util_pct: 92.0,
        single_core_saturated: true,
        total_util_pct: 59.0,
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 15,
        schedstat_available: true,
        schedstat_wait_delta_ns: 25_000_000,
        schedstat_run_delta_ns: 75_000_000,
        ..Default::default()
    };
    let gpu_ok = GpuTelemetry {
        available: true,
        util_pct: 50.0,
        ..Default::default()
    };
    let mut d_warm = ctrl.step(
        10_000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &frame_bad,
        &cpu_hot,
        &gpu_ok,
        &at_warn,
    );
    for i in 1..=(tuning.trigger_windows + 2) {
        d_warm = ctrl.step(
            10_000 + (i as u64) * (tuning.cooldown_ms + 100),
            OperatingMode::Adaptive,
            true,
            false,
            tuning,
            &cfg.thermal,
            &cfg.hardware,
            &frame_bad,
            &cpu_hot,
            &gpu_ok,
            &at_warn,
        );
    }
    assert!(d_warm.actuation.requested_uclamp_min > 0);
    // Untapered on warning temp (OPP snap may differ by <= 1 unit from raw ceiling).
    assert!(d_warm.actuation.target_uclamp_min + 2 >= d_warm.actuation.requested_uclamp_min);
    assert!((d_warm.actuation.thermal_taper_scale - 1.0).abs() < 0.001);
    assert!(d_warm.actuation.optional_dplus_blocked);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v120_cpu_topology_discovery_and_sched_hardening() {
    use garnet_fas::cpu::core_ctl::{discover_cpu_topology_from, parse_cpulist};
    use garnet_fas::cpu::uclamp::{apply_uclamp_min_with_einval_policy, classify_thread_tier};

    assert_eq!(parse_cpulist("0-3,6-7"), vec![0, 1, 2, 3, 6, 7]);

    let tmp_dir =
        std::env::temp_dir().join(format!("garnet_v120_topo_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    for c in 0..8u32 {
        let cap = if c < 4 { "461" } else { "1024" };
        let freq = if c < 4 { "1958400" } else { "2400000" };
        let online_dir = tmp_dir.join(format!("sys/devices/system/cpu/cpu{}", c));
        std::fs::create_dir_all(online_dir.join("cpufreq")).unwrap();
        std::fs::write(online_dir.join("online"), "1\n").unwrap();
        std::fs::write(online_dir.join("cpu_capacity"), format!("{}\n", cap)).unwrap();
        std::fs::write(
            online_dir.join("cpufreq/cpuinfo_max_freq"),
            format!("{}\n", freq),
        )
        .unwrap();
    }
    let topo = discover_cpu_topology_from(
        &tmp_dir.join("sys/devices/system/cpu"),
        Some(&tmp_dir.join("dev/cpuset/top-app/cpus")),
    );
    assert_eq!(topo.little_cores, vec![0, 1, 2, 3]);
    assert_eq!(topo.big_cores, vec![4, 5, 6, 7]);
    assert_eq!(topo.little_capacity, 461);
    assert_eq!(topo.big_capacity, 1024);
    assert_eq!(topo.topology_confidence, "verified_sysfs");

    // Thread classification: reject generic MainThread/Godot when experimental is false.
    let mut tcfg = ThreadClassificationConfig::default();
    assert_eq!(
        classify_thread_tier("UnityMain", &[], &tcfg).map(|t| t.0),
        Some(1)
    );
    assert_eq!(
        classify_thread_tier("UnityGfxDeviceW", &[], &tcfg).map(|t| t.0),
        Some(2)
    );
    assert_eq!(
        classify_thread_tier("Job.Worker 3", &[], &tcfg).map(|t| t.0),
        Some(3)
    );
    assert_eq!(classify_thread_tier("MainThread", &[], &tcfg), None);
    assert_eq!(
        classify_thread_tier("Godot", &[], &tcfg).map(|t| t.0),
        Some(1)
    );
    assert_eq!(
        classify_thread_tier("Vulkan", &[], &tcfg).map(|t| t.0),
        Some(2)
    );
    assert_eq!(
        classify_thread_tier("WorkerThread", &[], &tcfg).map(|t| t.0),
        Some(3)
    );
    assert_eq!(classify_thread_tier("NativeThread", &[], &tcfg), None);
    tcfg.enable_experimental_engines = true;
    assert_eq!(
        classify_thread_tier("GameThread", &[], &tcfg).map(|t| t.0),
        Some(1)
    );

    // EINVAL recovery policy: conflict against sched_getattr.sched_util_max retries once capped.
    let mut calls = Vec::new();
    let res = apply_uclamp_min_with_einval_policy(
        600,
        || Ok((0, 450)),
        |u| {
            calls.push(u);
            if u > 450 {
                Err(22) // EINVAL
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(res.unwrap(), 450);
    assert_eq!(calls, vec![600, 450]);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v120_static_session_decay_cadence_guard_and_malformed_backup() {
    let parsed_sf = parse_sf_latency_output("8333333\n1000\t2000\t1500\n");
    assert_eq!(parsed_sf.refresh_period_ns, 8_333_333);
    assert_eq!(parsed_sf.samples.len(), 1);

    // Controller releases active boost on static session and caps explicit <= 60 FPS target.
    let cfg = FasConfig::default();
    let mut ctrl = FasController::default();
    let tuning = cfg.profiles.for_profile(cfg.general.profile);
    let static_frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        target_fps: 60,
        avg_fps: 60.0,
        static_session: true,
        stale_duration_ms: 2400,
        ..Default::default()
    };
    let d_static = ctrl.step(
        5_000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &static_frame,
        &CpuTelemetry::default(),
        &GpuTelemetry::default(),
        &ThermalTelemetry::default(),
    );
    assert_eq!(d_static.actuation.target_uclamp_min, 0);
    assert_eq!(d_static.actuation.big_min_cpus, 2);

    // StableTargetCadenceGuard holds conservative floor when explicit target_fps <= 60 is met
    // and caps boost ceiling <= 384 / big_min_cpus <= 3 even if drops occur.
    let mut low_target_tuning = tuning.clone();
    low_target_tuning.target_fps = 30;
    let guard_frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 24,
        target_fps: 30,
        avg_fps: 30.0,
        missed_deadline_ratio: 0.0,
        fast_missed_deadline_ratio: 0.0,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        ..Default::default()
    };
    let d_guard = ctrl.step(
        6_000,
        OperatingMode::Adaptive,
        true,
        false,
        &low_target_tuning,
        &cfg.thermal,
        &cfg.hardware,
        &guard_frame,
        &CpuTelemetry::default(),
        &GpuTelemetry::default(),
        &ThermalTelemetry::default(),
    );
    assert_eq!(d_guard.actuation.target_uclamp_min, 0);
    assert!(d_guard
        .actuation
        .explanation
        .contains("Frame pacing is currently stable"));

    let stressed_30 = FrameMetrics {
        target_fps: 30,
        missed_deadline_ratio: 0.30,
        fast_missed_deadline_ratio: 0.35,
        p95_frame_time_ms: 42.0,
        fast_p95_frame_time_ms: 45.0,
        ..guard_frame
    };
    let cpu_30 = CpuTelemetry {
        big_util_pct: 80.0,
        max_big_core_util_pct: 92.0,
        single_core_saturated: true,
        ..Default::default()
    };
    let mut d_capped = d_guard;
    for i in 1..=10u64 {
        d_capped = ctrl.step(
            6_000 + i * 1_500,
            OperatingMode::Adaptive,
            true,
            false,
            &low_target_tuning,
            &cfg.thermal,
            &cfg.hardware,
            &stressed_30,
            &cpu_30,
            &GpuTelemetry::default(),
            &ThermalTelemetry::default(),
        );
    }
    assert!(d_capped.actuation.requested_uclamp_min <= 384);
    assert!(d_capped.actuation.big_min_cpus <= 3);

    // Malformed backup file restoration must report an error and clean up stale file.
    let tmp_dir = std::env::temp_dir().join(format!("garnet_v120_bak_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let bad_backup = tmp_dir.join("overrides_backup.json");
    std::fs::write(&bad_backup, "{corrupt json").unwrap();
    let errs = SysfsHardwareBackend::recover_from_crash_backup(&bad_backup);
    assert!(
        errs.iter()
            .any(|e| e.contains("malformed crash backup JSON")),
        "expected malformed backup error, got {:?}",
        errs
    );
    // Hardened contract: preserve malformed backup file on disk for inspection
    assert!(bad_backup.exists());

    let mut mock = MockHardwareBackend::default();
    let _ = mock.restore_all();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v200_silicon_opp_calibration_and_hysteresis_snap() {
    use garnet_fas::cpu::core_ctl::{discover_cpu_topology_from, SiliconOppCalibration};

    let tmp_dir = std::env::temp_dir().join(format!("garnet_v200_opp_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    for c in 0..8u32 {
        let cap = if c < 4 { "448" } else { "1024" };
        let freq = if c < 4 { "1958400" } else { "2400000" };
        let cpu_dir = tmp_dir.join(format!("sys/devices/system/cpu/cpu{}", c));
        std::fs::create_dir_all(cpu_dir.join("cpufreq")).unwrap();
        std::fs::write(cpu_dir.join("online"), "1\n").unwrap();
        std::fs::write(cpu_dir.join("cpu_capacity"), format!("{}\n", cap)).unwrap();
        std::fs::write(
            cpu_dir.join("cpufreq/cpuinfo_max_freq"),
            format!("{}\n", freq),
        )
        .unwrap();
    }
    let pol4 = tmp_dir.join("sys/devices/system/cpu/cpufreq/policy4");
    std::fs::create_dir_all(&pol4).unwrap();
    std::fs::write(
        pol4.join("scaling_available_frequencies"),
        "691200 940800 1324800 1651200 1958400 2208000 2400000\n",
    )
    .unwrap();

    let topo = discover_cpu_topology_from(&tmp_dir.join("sys/devices/system/cpu"), None);
    assert_eq!(topo.big_migration_floor, 368); // ceil(448 * 0.82)
    assert!(topo.opp_steps_count >= 5);

    let opp = SiliconOppCalibration::from_capacities_and_freqs(
        448,
        1024,
        &[
            691_200, 940_800, 1_324_800, 1_651_200, 1_958_400, 2_208_000, 2_400_000,
        ],
    );
    assert_eq!(opp.big_migration_floor, 368);
    assert!(opp
        .a78_opp_capacities
        .iter()
        .all(|&c| (368..=1024).contains(&c)));
    assert_eq!(opp.snap_to_opp(0, 0, 640), 0);
    let s1 = opp.snap_to_opp(400, 0, 640);
    assert!((400..=640).contains(&s1));
    // ±24 hysteresis band keeps last_snapped steady (zero redundant syscalls)
    assert_eq!(opp.snap_to_opp(s1.saturating_sub(20), s1, 640), s1);
    assert_eq!(opp.snap_to_opp(s1.saturating_add(20), s1, 640), s1);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v200_adpf_pid_asymmetry_anti_windup_jank_surge_and_hold() {
    use garnet_fas::controller::state_machine::AdpfPidController;
    use garnet_fas::cpu::core_ctl::SiliconOppCalibration;

    let opp = SiliconOppCalibration::default();
    let mut pid = AdpfPidController::default();

    // Deadband silence (±0.35ms around 8.333ms budget)
    let (snapped_db, raw_db, tier_db) = pid.step(
        1_000, 8.60, 8.333, 0.0, 8.6, 0.045, 0.70, 640, 640, 10, 5, false, &opp,
    );
    assert_eq!((snapped_db, raw_db, tier_db), (0, 0, 0));

    // Fast attack on late frames vs gentle bleed on early frames
    let (up_snapped, _, _) = pid.step(
        1_500, 11.5, 8.333, 0.12, 11.5, 0.045, 0.70, 640, 640, 0, 5, false, &opp,
    );
    assert!(up_snapped > 0);
    let integral_after_attack = pid.integral;
    let (_, _, _) = pid.step(
        2_000, 7.0, 8.333, 0.0, 7.0, 0.045, 0.70, 640, 640, 1, 5, false, &opp,
    );
    let attack_delta = integral_after_attack;
    let bleed_delta = (integral_after_attack - pid.integral).abs();
    assert!(attack_delta > bleed_delta);

    // Conditional anti-windup: GPU-bound freezes positive integral accumulation
    let frozen_i = pid.integral;
    pid.step(
        2_500, 12.0, 8.333, 0.2, 12.0, 0.045, 0.70, 640, 640, 0, 5, true, &opp,
    );
    assert!((pid.integral - frozen_i).abs() < 1e-3);

    // Decoupled Teamfight Jank Surge: activates on 2 severe drops and decays smoothly outside integral
    let mut pid2 = AdpfPidController::default();
    pid2.step(
        1_000, 12.5, 8.333, 0.30, 12.5, 0.045, 0.70, 640, 640, 0, 5, false, &opp,
    );
    assert_eq!(pid2.jank_surge, 0.0);
    pid2.step(
        1_500, 12.5, 8.333, 0.30, 12.5, 0.045, 0.70, 640, 640, 0, 5, false, &opp,
    );
    let surge_peak = pid2.jank_surge;
    assert!(surge_peak > 100.0 && surge_peak <= 240.0);
    pid2.step(
        2_000, 8.33, 8.333, 0.0, 8.33, 0.045, 0.70, 640, 640, 1, 5, false, &opp,
    );
    assert!(pid2.jank_surge < surge_peak);

    // Anti-bounce placement hold activation & ThermalLimited cancellation in FasController
    let cfg = FasConfig::default();
    let mut ctrl = FasController::default();
    ctrl.set_opp_calibration(opp.clone());
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);
    let bad_frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        effective_target_fps: 120,
        avg_frame_time_ms: 11.5,
        fast_p95_frame_time_ms: 12.5,
        fast_p99_frame_time_ms: 15.0,
        fast_missed_deadline_ratio: 0.35,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        ..Default::default()
    };
    let stable_frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        effective_target_fps: 120,
        avg_frame_time_ms: 8.33,
        fast_p95_frame_time_ms: 8.33,
        fast_p99_frame_time_ms: 8.40,
        fast_missed_deadline_ratio: 0.0,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        ..Default::default()
    };
    let cpu_ok = CpuTelemetry {
        big_util_pct: 55.0,
        max_big_core_util_pct: 90.0,
        single_core_saturated: true,
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 12,
        schedstat_available: true,
        schedstat_wait_delta_ns: 25_000_000,
        schedstat_run_delta_ns: 75_000_000,
        ..Default::default()
    };
    let mut t = 1_000u64;
    for _ in 0..3 {
        t += 500;
        let _ = ctrl.step(
            t,
            OperatingMode::Adaptive,
            true,
            false,
            tuning,
            &cfg.thermal,
            &cfg.hardware,
            &bad_frame,
            &cpu_ok,
            &GpuTelemetry::default(),
            &ThermalTelemetry::default(),
        );
    }
    let mut saw_hold = false;
    for _ in 0..35 {
        t += 500;
        let d = ctrl.step(
            t,
            OperatingMode::Adaptive,
            true,
            false,
            tuning,
            &cfg.thermal,
            &cfg.hardware,
            &stable_frame,
            &CpuTelemetry::default(),
            &GpuTelemetry::default(),
            &ThermalTelemetry::default(),
        );
        if d.actuation.anti_bounce_hold_active {
            saw_hold = true;
            assert_eq!(d.actuation.target_uclamp_min, opp.big_migration_floor);
            assert_eq!(d.actuation.tier2_uclamp_cap, Some(0));
            assert_eq!(d.actuation.tier3_uclamp_cap, Some(0));
            assert_eq!(d.actuation.big_min_cpus, 2);
            break;
        }
    }
    assert!(saw_hold, "expected anti-bounce placement hold after decay");

    // Cancel immediately on Zone 2 ThermalLimited (>= 86.0 C cpu critical)
    let hot = ThermalTelemetry {
        cpu_max_c: 86.5,
        ..Default::default()
    };
    let d_hot = ctrl.step(
        t + 500,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stable_frame,
        &CpuTelemetry::default(),
        &GpuTelemetry::default(),
        &hot,
    );
    assert!(!d_hot.actuation.anti_bounce_hold_active);
    assert_eq!(d_hot.actuation.target_uclamp_min, 0);
}

#[test]
fn test_v200_predictive_thermal_mpc_and_tdp_routing() {
    let tmp_dir = std::env::temp_dir().join(format!("garnet_v200_mpc_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    for (idx, (kind, temp)) in [
        (0, ("cpu0", "70000")),
        (1, ("gpuss-0", "60000")),
        (2, ("quiet_therm", "38000")),
        (3, ("battery", "36000")),
    ] {
        let z = tmp_dir.join(format!("thermal_zone{}", idx));
        std::fs::create_dir_all(&z).unwrap();
        std::fs::write(z.join("type"), format!("{}\n", kind)).unwrap();
        std::fs::write(z.join("temp"), format!("{}\n", temp)).unwrap();
    }

    let cfg = FasConfig::default();
    let mon = ThermalMonitor::from_base_dir(&tmp_dir);
    // Flat at 70°C (below warn 78 - margin 3.5 = 74.5): no taper
    let t0 = mon.read_with_battery_temp_path_and_config_at_ms(0, None, &cfg.thermal, 1_000);
    assert!((t0.thermal_taper_scale - 1.0).abs() < 1e-3);
    assert!(!t0.predictive_taper_active);

    // Jump +3.0°C in 1.5s: slope still tracked diagnostically, 35% predictive taper removed.
    std::fs::write(tmp_dir.join("thermal_zone0/temp"), "73000\n").unwrap();
    let t1 = mon.read_with_battery_temp_path_and_config_at_ms(0, None, &cfg.thermal, 2_500);
    assert!(t1.max_heating_rate_c_per_s > 0.5);
    assert!(!t1.predictive_taper_active);
    assert!((t1.thermal_taper_scale - 1.0).abs() < 1e-3);
    assert!(!t1.thermal_throttling_active);

    // Cross-domain SM7435 TDP routing: single-core concentration vs pure GPU TDP conservation
    let mut ctrl = FasController::default();
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);
    let stressed = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        effective_target_fps: 120,
        avg_frame_time_ms: 11.5,
        fast_p95_frame_time_ms: 12.0,
        fast_p99_frame_time_ms: 13.5,
        fast_missed_deadline_ratio: 0.25,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        ..Default::default()
    };
    let single_cpu = CpuTelemetry {
        big_util_pct: 48.0,
        max_big_core_util_pct: 94.0,
        single_core_saturated: true,
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 12,
        schedstat_available: true,
        schedstat_wait_delta_ns: 25_000_000,
        schedstat_run_delta_ns: 75_000_000,
        ..Default::default()
    };
    let gpu_idle = GpuTelemetry {
        available: true,
        util_pct: 40.0,
        ..Default::default()
    };
    let d_sc = ctrl.step(
        10_000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &single_cpu,
        &gpu_idle,
        &ThermalTelemetry::default(),
    );
    assert_eq!(d_sc.actuation.big_min_cpus, 2);
    assert!(d_sc.actuation.tier3_uclamp_cap.unwrap_or(999) < 368);
    assert!(!d_sc.actuation.tdp_conservation_active);

    let gpu_sat = GpuTelemetry {
        available: true,
        util_pct: 95.0,
        cur_freq_hz: 940_000_000,
        max_freq_hz: 940_000_000,
        ..Default::default()
    };
    let cpu_light = CpuTelemetry {
        big_util_pct: 35.0,
        max_big_core_util_pct: 52.0,
        single_core_saturated: false,
        ..Default::default()
    };
    let d_gpu = ctrl.step(
        10_500,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &cpu_light,
        &gpu_sat,
        &ThermalTelemetry::default(),
    );
    assert!(!d_gpu.actuation.tdp_conservation_active);
    assert_eq!(d_gpu.bottleneck, BottleneckClass::GpuBound);
    // Pure GPU stall must NOT escalate CPU uclamp.min.
    assert!(d_gpu.actuation.target_uclamp_min <= d_sc.actuation.target_uclamp_min);
    assert_eq!(d_gpu.actuation.tier2_uclamp_cap, None);
    assert_eq!(d_gpu.actuation.tier3_uclamp_cap, None);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v200_dynamic_target_ladder_and_hot_tid_tracker() {
    use garnet_fas::cpu::uclamp::HotTidTracker;
    use garnet_fas::observer::stats::DynamicTargetLadder;

    let mut ladder = DynamicTargetLadder::new();
    // Steady 60 FPS inside 120 Hz base target: must NOT lock before 2500ms
    let (fps0, locked0) = ladder.update(120, 120.0, true, 16.66, 0.3, 60, 1_000);
    assert_eq!((fps0, locked0), (120, false));
    let (fps1, locked1) = ladder.update(120, 120.0, true, 16.70, 0.5, 60, 2_500);
    assert_eq!((fps1, locked1), (120, false));
    // After >= 2500ms consecutive low-variance windows -> locks to 60
    let (fps2, locked2) = ladder.update(120, 120.0, true, 16.65, 0.4, 60, 3_600);
    assert_eq!((fps2, locked2), (60, true));
    // 1-tick instant unlock on speedup (< 16.67 * 0.82 = 13.67ms)
    let (fps3, locked3) = ladder.update(120, 120.0, true, 10.5, 0.4, 60, 4_000);
    assert_eq!((fps3, locked3), (120, false));

    // Re-lock and verify 1-tick unlock on variance spike (> 4.0)
    let _ = ladder.update(120, 120.0, true, 16.66, 0.3, 60, 5_000);
    let (fps4, locked4) = ladder.update(120, 120.0, true, 16.66, 0.3, 60, 7_600);
    assert_eq!((fps4, locked4), (60, true));
    let (fps5, locked5) = ladder.update(120, 120.0, true, 16.66, 5.2, 60, 8_000);
    assert_eq!((fps5, locked5), (120, false));

    // Cadence-filtered Hot-TID discovery
    let mut tracker = HotTidTracker::default();
    // Window 0 baseline
    let p0 = tracker.ingest_window(
        0,
        &[
            (101, "EngineLoop".to_string(), 0),
            (102, "BurstGC".to_string(), 0),
            (103, "HeapTaskDaemon".to_string(), 0),
        ],
    );
    assert!(p0.is_empty());
    // Window 1 (4s): EngineLoop = 20% (80 ticks * 10ms / 4000ms), BurstGC = 30% (120 ticks)
    let p1 = tracker.ingest_window(
        4_000,
        &[
            (101, "EngineLoop".to_string(), 80),
            (102, "BurstGC".to_string(), 120),
            (103, "HeapTaskDaemon".to_string(), 200),
        ],
    );
    assert!(p1.is_empty(), "must not promote after only 1 window");
    // Window 2 (8s): EngineLoop sustains 20%, BurstGC drops to 1%
    let p2 = tracker.ingest_window(
        8_000,
        &[
            (101, "EngineLoop".to_string(), 160),
            (102, "BurstGC".to_string(), 124),
            (103, "HeapTaskDaemon".to_string(), 400),
        ],
    );
    assert_eq!(p2, vec![(101, 1, "EngineLoop".to_string())]);
}

#[test]
fn test_v200_ebpf_elf_resolver_real_object_and_watchdog() {
    use garnet_fas::observer::ebpf_uprobe::{
        build_bpf_map_create_attr, parse_bpf_object, patch_bpf_lddw_reloc,
        resolve_elf_symbol_file_offset, sanitize_bpf_map_name, EbpfWatchdog,
        BPF_MAP_CREATE_ATTR_SIZE, BPF_MAP_TYPE_HASH, BPF_MAP_TYPE_RINGBUF,
    };

    // 1. Parse real compiled ebpf/frame_uprobe.o
    let obj_path = std::path::Path::new("../ebpf/frame_uprobe.o");
    let obj_bytes = std::fs::read(obj_path).expect("ebpf/frame_uprobe.o must exist");
    let mut parsed = parse_bpf_object(&obj_bytes).expect("parse real BPF object");
    assert_eq!(parsed.prog_section, "uprobe/queue_buffer");
    assert_eq!(parsed.maps.len(), 3);
    assert!(parsed.maps.iter().any(|m| m.map_type == BPF_MAP_TYPE_HASH));
    assert!(parsed
        .maps
        .iter()
        .any(|m| m.map_type == BPF_MAP_TYPE_RINGBUF));
    assert!(parsed
        .maps
        .iter()
        .any(|m| m.name == "dropped_events" && m.map_type == 2));

    // Verify exact Linux 5.10 BPF_MAP_CREATE attribute layout (regression test for map_name offset 28 EINVAL)
    let pid_map = parsed
        .maps
        .iter()
        .find(|m| m.name == "target_pid_map")
        .expect("target_pid_map must exist in frame_uprobe.o");
    assert_eq!(pid_map.map_type, BPF_MAP_TYPE_HASH);
    assert_eq!(pid_map.key_size, 4);
    assert_eq!(pid_map.value_size, 4);
    assert_eq!(pid_map.max_entries, 32);
    assert_eq!(pid_map.map_flags, 0);
    let pid_attr = build_bpf_map_create_attr(pid_map, pid_map.max_entries);
    assert_eq!(pid_attr.len(), BPF_MAP_CREATE_ATTR_SIZE);
    assert_eq!(BPF_MAP_CREATE_ATTR_SIZE, 64);
    assert_eq!(
        u32::from_le_bytes(pid_attr[0..4].try_into().unwrap()),
        BPF_MAP_TYPE_HASH
    );
    assert_eq!(u32::from_le_bytes(pid_attr[4..8].try_into().unwrap()), 4);
    assert_eq!(u32::from_le_bytes(pid_attr[8..12].try_into().unwrap()), 4);
    assert_eq!(u32::from_le_bytes(pid_attr[12..16].try_into().unwrap()), 32);
    assert_eq!(u32::from_le_bytes(pid_attr[16..20].try_into().unwrap()), 0);
    assert_eq!(&pid_attr[28..44], b"target_pid_map\0\0");
    assert!(
        pid_attr[44..64].iter().all(|&b| b == 0),
        "map_ifindex and btf_* fields must remain zero"
    );

    let ring_map = parsed
        .maps
        .iter()
        .find(|m| m.name == "frame_events")
        .expect("frame_events must exist in frame_uprobe.o");
    assert_eq!(ring_map.map_type, BPF_MAP_TYPE_RINGBUF);
    assert_eq!(ring_map.key_size, 0);
    assert_eq!(ring_map.value_size, 0);
    assert_eq!(ring_map.max_entries, 16_384);
    assert_eq!(ring_map.map_flags, 0);
    let ring_attr = build_bpf_map_create_attr(ring_map, ring_map.max_entries);
    assert_eq!(
        u32::from_le_bytes(ring_attr[0..4].try_into().unwrap()),
        BPF_MAP_TYPE_RINGBUF
    );
    assert_eq!(
        u32::from_le_bytes(ring_attr[12..16].try_into().unwrap()),
        16_384
    );
    assert_eq!(&ring_attr[28..44], b"frame_events\0\0\0\0");
    assert!(ring_attr[44..64].iter().all(|&b| b == 0));

    let bad_name = sanitize_bpf_map_name("very_long_map-name!123456");
    assert_eq!(&bad_name[..15], b"very_long_mapna");
    assert_eq!(bad_name[15], 0);
    assert_eq!(parsed.relocs.len(), 3);
    for rel in &parsed.relocs {
        patch_bpf_lddw_reloc(&mut parsed.insns, rel.offset as usize, 42).unwrap();
        assert_eq!(parsed.insns[rel.offset as usize + 1] >> 4, 1); // BPF_PSEUDO_MAP_FD
        let patched_fd = i32::from_le_bytes([
            parsed.insns[rel.offset as usize + 4],
            parsed.insns[rel.offset as usize + 5],
            parsed.insns[rel.offset as usize + 6],
            parsed.insns[rel.offset as usize + 7],
        ]);
        assert_eq!(patched_fd, 42);
    }

    // 2. Synthetic ELF64 with non-zero (p_vaddr - p_offset = 0x10000) to verify PT_LOAD math
    let sym_name = b"_ZN7android19BufferQueueProducer11queueBufferEi\0";
    let mut elf = vec![0u8; 512];
    elf[0..4].copy_from_slice(b"\x7fELF");
    elf[4] = 2; // ELFCLASS64
    elf[5] = 1; // ELFDATA2LSB
    elf[18..20].copy_from_slice(&183u16.to_le_bytes()); // EM_AARCH64
    elf[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
    elf[40..48].copy_from_slice(&128u64.to_le_bytes()); // e_shoff
    elf[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
    elf[56..58].copy_from_slice(&1u16.to_le_bytes()); // e_phnum
    elf[58..60].copy_from_slice(&64u16.to_le_bytes()); // e_shentsize
    elf[60..62].copy_from_slice(&3u16.to_le_bytes()); // e_shnum (NULL, .dynsym, .dynstr)
    elf[62..64].copy_from_slice(&2u16.to_le_bytes()); // e_shstrndx

    // PT_LOAD: p_flags=PF_X(1), p_offset=0x1000, p_vaddr=0x11000, p_filesz=0x5000
    elf[64..68].copy_from_slice(&1u32.to_le_bytes());
    elf[68..72].copy_from_slice(&1u32.to_le_bytes()); // PF_X
    elf[72..80].copy_from_slice(&0x1000u64.to_le_bytes());
    elf[80..88].copy_from_slice(&0x11000u64.to_le_bytes());
    elf[96..104].copy_from_slice(&0x5000u64.to_le_bytes());

    // Section 1 (.dynsym @ 320, 24 bytes) linked to section 2 (.dynstr @ 360)
    let sh1 = 128 + 64;
    elf[sh1 + 4..sh1 + 8].copy_from_slice(&11u32.to_le_bytes()); // SHT_DYNSYM
    elf[sh1 + 24..sh1 + 32].copy_from_slice(&320u64.to_le_bytes());
    elf[sh1 + 32..sh1 + 40].copy_from_slice(&24u64.to_le_bytes());
    elf[sh1 + 40..sh1 + 44].copy_from_slice(&2u32.to_le_bytes()); // sh_link = 2
    elf[sh1 + 56..sh1 + 64].copy_from_slice(&24u64.to_le_bytes());

    // Section 2 (.dynstr @ 360)
    let sh2 = 128 + 128;
    elf[sh2 + 4..sh2 + 8].copy_from_slice(&3u32.to_le_bytes()); // SHT_STRTAB
    elf[sh2 + 24..sh2 + 32].copy_from_slice(&360u64.to_le_bytes());
    elf[sh2 + 32..sh2 + 40].copy_from_slice(&(sym_name.len() as u64).to_le_bytes());

    // Symbol entry: st_name=0, st_info=STB_GLOBAL|STT_FUNC(0x12), st_value=0x12340 -> expected file_offset = 0x2340
    elf[320..324].copy_from_slice(&0u32.to_le_bytes());
    elf[324] = 0x12;
    elf[328..336].copy_from_slice(&0x12340u64.to_le_bytes());
    elf[360..360 + sym_name.len()].copy_from_slice(sym_name);

    let (resolved, off) = resolve_elf_symbol_file_offset(&elf).expect("resolve symbol");
    assert!(resolved.contains("BufferQueueProducer"));
    assert_eq!(off, 0x2340);

    // 3. 2500ms watchdog fallback test
    let mut wd = EbpfWatchdog::default();
    wd.record_game_active(10_000);
    assert_eq!(wd.check_fallback(12_400), None);
    assert_eq!(
        wd.check_fallback(12_500),
        Some("ebpf_watchdog_zero_events_sf_active_2500ms")
    );
    wd.record_events(2, 12_500);
    assert_eq!(wd.check_fallback(14_000), None);
}

#[test]
fn test_v200_timestats_parser_and_session_scorecard_watts() {
    use garnet_fas::diagnostics::recorder::SessionRecorder;
    use garnet_fas::observer::surfaceflinger::parse_sf_timestats_output;
    use garnet_fas::thermal::monitor::compute_battery_watts;

    let sample_ts = r#"
layerName = com.mobile.legends/com.moba.MainActivity#1
totalFrames = 20
averageFPS = 58.0
presentToPresent
16ms: 20

layerName = SurfaceView[com.mobile.legends/com.moba.Unity](BLAST)#42
totalFrames = 100
averageFPS = 114.5
presentToPresent
8ms: 85, 9ms: 10, 16ms: 4, 24ms: 1
"#;
    let m = parse_sf_timestats_output(sample_ts, "com.mobile.legends", 120, 12.0, 9_000)
        .expect("parse timestats BLAST layer");
    assert_eq!(m.observer_backend, "surfaceflinger_timestats");
    assert!((m.avg_fps - 114.5).abs() < 0.2);
    assert!(m.p95_frame_time_ms >= 9.0);
    assert!(m.p99_frame_time_ms >= 16.0);
    assert!(m.low_1pct_fps > 0.0 && m.low_1pct_fps < m.avg_fps);

    // Battery wattage deterministic uA/uV scaling & status-aware polarity
    assert!(
        (compute_battery_watts("Discharging", Some(-1_200_000), Some(4_000_000)) - 4.8).abs()
            < 0.05
    );
    // Low current (1_000 uA = 1 mA) stays inside zero-current deadband -> 0.0 W (no 1000x spike)
    assert_eq!(
        compute_battery_watts("Discharging", Some(1_000), Some(4_000_000)),
        0.0
    );
    // Charging magnitude is preserved regardless of sign (direction carries polarity)
    assert!(
        (compute_battery_watts("Charging", Some(2_000_000), Some(4_200_000)) - 8.4).abs() < 0.05
    );

    // SessionScorecard FPS/W persistence
    let tmp_dir =
        std::env::temp_dir().join(format!("garnet_v200_scorecard_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut rec = SessionRecorder::new(tmp_dir.join("sessions"));
    rec.start("com.mobile.legends", "MLBB", 1_000, "Adaptive", "Gaming")
        .unwrap();
    let snap = DaemonSnapshot {
        engine_version: "2.0.0".to_string(),
        protocol_version: PROTOCOL_VERSION,
        timestamp_ms: 10_000,
        elapsed_realtime_ms: 10_000,
        device_codename: "garnet".to_string(),
        device_model: "23122PCD1G".to_string(),
        operating_mode: OperatingMode::Adaptive,
        profile: FasProfile::Gaming,
        controller_state: ControllerState::CpuRequest,
        bottleneck: BottleneckClass::CpuBound,
        bottleneck_signals: BottleneckSignals::default(),
        active_game: None,
        frame: FrameMetrics {
            sample_count: 60,
            target_fps: 120,
            avg_fps: 116.0,
            low_1pct_fps: 88.0,
            p99_frame_time_ms: 12.5,
            ..Default::default()
        },
        cpu: CpuTelemetry::default(),
        gpu: GpuTelemetry::default(),
        thermal: ThermalTelemetry {
            cpu_max_c: 68.0,
            skin_c: 41.5,
            battery_watts: 4.0,
            battery_power_dir: garnet_fas::types::BatteryPowerDirection::Discharging,
            ..Default::default()
        },
        actuation: garnet_fas::types::ActuationPlan {
            tdp_conservation_active: true,
            ..Default::default()
        },
        resource_ownership: Vec::new(),
        observer_status: "active".to_string(),
        ebpf_status: "active".to_string(),
        daemon_rss_kb: 2048,
        daemon_cpu_pct: 0.3,
        daemon_affinity: Some("0,1,2,3".to_string()),
        session_recording: true,
        last_error: None,
        observer_backend: "dual_plane_ebpf".to_string(),
        ebpf_fallback_reason: None,
        activation_tier: Default::default(),
        system_profile_mode: Default::default(),
        active_system_profile: Default::default(),
        disable_all_tweaks: false,
        screen_state: Default::default(),
        journal_summary: Default::default(),
        macro_caps: Default::default(),
        thermal_zone: Default::default(),
        session_recording_mode: Default::default(),
    };
    rec.record_tick_with_intervals(&snap, &[8.3, 8.5, 9.0]);
    let (_, card) = rec
        .stop_with_scorecard(11_000)
        .expect("scorecard generated");
    assert_eq!(card.duration_s, 10);
    assert!((card.avg_watts - 4.0).abs() < 0.05);
    assert!(card.fps_per_watt > 20.0);
    assert_eq!(card.observer_backend, "dual_plane_ebpf");
    assert_eq!(card.tdp_conserve_pct, 100.0);
    assert_eq!(rec.load_scorecards().len(), 1);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v300_two_phase_journal_recovery_paired_and_cross_boot() {
    use garnet_fas::journal::{JournalKind, JournalManager, OwnershipState, ThreadIdentity};
    use garnet_fas::macro_orch::graphics_api::{
        apply_per_app_angle_with_ops, ANGLE_GROUP_KEY, ANGLE_PKGS_KEY, ANGLE_VALS_KEY,
    };
    use garnet_fas::types::GlDriverMode;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    let tmp_dir =
        std::env::temp_dir().join(format!("garnet_v300_journal_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let jpath = tmp_dir.join("recovery_journal.json");

    // 1. Interrupted write BEFORE target write (live == pending.previous_value) -> restores cleanly
    let store = Rc::new(RefCell::new(HashMap::from([(
        "node_a".to_string(),
        "100".to_string(),
    )])));
    {
        let mut jm = JournalManager::open(&jpath).unwrap();
        jm.journal.boot_id = "boot-1".to_string();
        let s = Rc::clone(&store);
        let s2 = Rc::clone(&store);
        let err = jm.write_controlled_with_ops(
            "node_a",
            JournalKind::EphemeralSysfs,
            "500",
            None,
            move || Ok(s.borrow().get("node_a").cloned().unwrap()),
            move |_| Err("simulated SIGKILL before write".to_string()),
        );
        assert!(err.is_err());
        assert_eq!(s2.borrow().get("node_a").unwrap(), "100");
    }
    {
        let mut jm = JournalManager::open(&jpath).unwrap();
        let s = Rc::clone(&store);
        let s2 = Rc::clone(&store);
        let rep = jm.recover_all_with_ops(
            "boot-1",
            move |_, k| Ok(s.borrow().get(k).cloned().unwrap()),
            move |_, k, v| {
                s2.borrow_mut().insert(k.to_string(), v.to_string());
                Ok(())
            },
            |_| true,
        );
        assert!(rep.is_ok());
        assert_eq!(rep.external_overrides, 0);
        assert_eq!(store.borrow().get("node_a").unwrap(), "100");
    }

    // 2. Interrupted write AFTER target write (live == pending.intended_value) -> restores original
    {
        let mut jm = JournalManager::open(&jpath).unwrap();
        let s = Rc::clone(&store);
        let s2 = Rc::clone(&store);
        let _ = jm.write_controlled_with_ops(
            "node_a",
            JournalKind::EphemeralSysfs,
            "600",
            None,
            move || Ok(s.borrow().get("node_a").cloned().unwrap()),
            move |v| {
                s2.borrow_mut().insert("node_a".to_string(), v.to_string());
                Ok(())
            },
        );
        // Simulate crash leaving pending_write with intended=600
        jm.journal.entries.get_mut("node_a").unwrap().pending_write =
            Some(garnet_fas::journal::PendingWrite {
                previous_value: "100".to_string(),
                intended_value: "600".to_string(),
                generation: 99,
            });
        jm.save().unwrap();
    }
    {
        let mut jm = JournalManager::open(&jpath).unwrap();
        let s = Rc::clone(&store);
        let s2 = Rc::clone(&store);
        let rep = jm.recover_all_with_ops(
            "boot-1",
            move |_, k| Ok(s.borrow().get(k).cloned().unwrap()),
            move |_, k, v| {
                s2.borrow_mut().insert(k.to_string(), v.to_string());
                Ok(())
            },
            |_| true,
        );
        assert!(rep.is_ok());
        assert_eq!(store.borrow().get("node_a").unwrap(), "100");
        // Idempotent second restore
        let s3 = Rc::clone(&store);
        let s4 = Rc::clone(&store);
        let rep2 = jm.recover_all_with_ops(
            "boot-1",
            move |_, k| Ok(s3.borrow().get(k).cloned().unwrap()),
            move |_, k, v| {
                s4.borrow_mut().insert(k.to_string(), v.to_string());
                Ok(())
            },
            |_| true,
        );
        assert!(rep2.is_ok());
    }

    // 3. True ExternalOverride leaves external value untouched
    {
        let mut jm = JournalManager::open(&jpath).unwrap();
        let s = Rc::clone(&store);
        let s2 = Rc::clone(&store);
        jm.write_controlled_with_ops(
            "node_a",
            JournalKind::EphemeralSysfs,
            "400",
            None,
            move || Ok(s.borrow().get("node_a").cloned().unwrap()),
            move |v| {
                s2.borrow_mut().insert("node_a".to_string(), v.to_string());
                Ok(())
            },
        )
        .unwrap();
        store
            .borrow_mut()
            .insert("node_a".to_string(), "999".to_string());
        let s3 = Rc::clone(&store);
        let s4 = Rc::clone(&store);
        let rep = jm.recover_all_with_ops(
            "boot-1",
            move |_, k| Ok(s3.borrow().get(k).cloned().unwrap()),
            move |_, k, v| {
                s4.borrow_mut().insert(k.to_string(), v.to_string());
                Ok(())
            },
            |_| true,
        );
        assert_eq!(rep.external_overrides, 1);
        assert_eq!(store.borrow().get("node_a").unwrap(), "999");
        assert_eq!(
            jm.journal.entries.get("node_a").unwrap().ownership_state,
            OwnershipState::ExternalOverride
        );
    }

    // 4. Coupled ANGLE group transaction interrupted between setting 1 and setting 2
    let angle_store = Rc::new(RefCell::new(HashMap::from([
        (ANGLE_PKGS_KEY.to_string(), "com.other.app".to_string()),
        (ANGLE_VALS_KEY.to_string(), "native".to_string()),
    ])));
    let jpath2 = tmp_dir.join("angle_journal.json");
    {
        let mut jm = JournalManager::open(&jpath2).unwrap();
        jm.journal.boot_id = "boot-1".to_string();
        let s = Rc::clone(&angle_store);
        let s2 = Rc::clone(&angle_store);
        let err = apply_per_app_angle_with_ops(
            &mut jm,
            "com.mobile.legends",
            GlDriverMode::Angle,
            move |k| Ok(s.borrow().get(k).cloned().unwrap()),
            move |k, v| {
                if k == ANGLE_PKGS_KEY {
                    s2.borrow_mut().insert(k.to_string(), v.to_string());
                    Ok(())
                } else {
                    Err("crash between ANGLE pair writes".to_string())
                }
            },
        );
        assert!(err.is_err());
        // Simulate intermediate state: pkgs updated, values untouched
        assert_eq!(
            angle_store.borrow().get(ANGLE_PKGS_KEY).unwrap(),
            "com.other.app,com.mobile.legends"
        );
        assert_eq!(angle_store.borrow().get(ANGLE_VALS_KEY).unwrap(), "native");
    }
    {
        let mut jm = JournalManager::open(&jpath2).unwrap();
        let s = Rc::clone(&angle_store);
        let s2 = Rc::clone(&angle_store);
        let rep = jm.recover_all_with_ops(
            "boot-1",
            move |_, k| Ok(s.borrow().get(k).cloned().unwrap()),
            move |_, k, v| {
                s2.borrow_mut().insert(k.to_string(), v.to_string());
                Ok(())
            },
            |_| true,
        );
        assert!(rep.is_ok());
        assert_eq!(rep.external_overrides, 0);
        assert_eq!(
            angle_store.borrow().get(ANGLE_PKGS_KEY).unwrap(),
            "com.other.app"
        );
        assert_eq!(angle_store.borrow().get(ANGLE_VALS_KEY).unwrap(), "native");
        assert!(jm.journal.entries.contains_key(ANGLE_GROUP_KEY));
    }

    // 5. Cross-boot recovery: restores PersistentProp, discards EphemeralSysfs/Thread
    let jpath3 = tmp_dir.join("xboot_journal.json");
    let xstore = Rc::new(RefCell::new(HashMap::from([
        (
            "persist.sys.sf.color_saturation".to_string(),
            "1.15".to_string(),
        ),
        ("/sys/fake/ephemeral".to_string(), "2".to_string()),
    ])));
    {
        let mut jm = JournalManager::open(&jpath3).unwrap();
        jm.journal.boot_id = "boot-OLD".to_string();
        let s = Rc::clone(&xstore);
        let s2 = Rc::clone(&xstore);
        jm.write_controlled_with_ops(
            "persist.sys.sf.color_saturation",
            JournalKind::PersistentProp,
            "1.30",
            None,
            move || {
                Ok(s.borrow()
                    .get("persist.sys.sf.color_saturation")
                    .cloned()
                    .unwrap())
            },
            move |v| {
                s2.borrow_mut()
                    .insert("persist.sys.sf.color_saturation".to_string(), v.to_string());
                Ok(())
            },
        )
        .unwrap();
        let s3 = Rc::clone(&xstore);
        let s4 = Rc::clone(&xstore);
        jm.write_controlled_with_ops(
            "/sys/fake/ephemeral",
            JournalKind::EphemeralSysfs,
            "4",
            None,
            move || Ok(s3.borrow().get("/sys/fake/ephemeral").cloned().unwrap()),
            move |v| {
                s4.borrow_mut()
                    .insert("/sys/fake/ephemeral".to_string(), v.to_string());
                Ok(())
            },
        )
        .unwrap();
        // Also insert an ephemeral thread entry
        jm.journal.entries.insert(
            "tid:42".to_string(),
            garnet_fas::journal::JournalEntry {
                target: "tid:42".to_string(),
                kind: JournalKind::EphemeralThread,
                boot_id: "boot-OLD".to_string(),
                daemon_instance_id: None,
                original_value: "0".to_string(),
                confirmed_value: Some("384".to_string()),
                last_live_value: None,
                pending_write: None,
                ownership_state: OwnershipState::Owned,
                thread_identity: Some(ThreadIdentity {
                    pid: 100,
                    tid: 42,
                    proc_start_ticks: 10,
                    tid_start_ticks: 11,
                }),
                paired: None,
                gamemanager: None,
            },
        );
        jm.save().unwrap();
    }
    {
        let mut jm = JournalManager::open(&jpath3).unwrap();
        let s = Rc::clone(&xstore);
        let s2 = Rc::clone(&xstore);
        let rep = jm.recover_all_with_ops(
            "boot-NEW",
            move |_, k| Ok(s.borrow().get(k).cloned().unwrap()),
            move |_, k, v| {
                s2.borrow_mut().insert(k.to_string(), v.to_string());
                Ok(())
            },
            |_| false,
        );
        assert!(rep.is_ok());
        assert_eq!(rep.discarded_ephemeral, 2);
        assert_eq!(
            xstore
                .borrow()
                .get("persist.sys.sf.color_saturation")
                .unwrap(),
            "1.15"
        );
        assert!(!jm.journal.entries.contains_key("/sys/fake/ephemeral"));
        assert!(!jm.journal.entries.contains_key("tid:42"));
    }

    // 6. Failed recovery blocks actuation via ErrorSafeMode
    {
        let mut jm = JournalManager::open(&jpath3).unwrap();
        jm.journal
            .entries
            .get_mut("persist.sys.sf.color_saturation")
            .unwrap()
            .ownership_state = OwnershipState::Owned;
        jm.journal
            .entries
            .get_mut("persist.sys.sf.color_saturation")
            .unwrap()
            .confirmed_value = Some("1.30".to_string());
        let rep = jm.recover_all_with_ops(
            "boot-NEW",
            |_, _| Err("read denied".to_string()),
            |_, _, _| Ok(()),
            |_| true,
        );
        assert!(!rep.is_ok());
        assert!(jm.journal.error_safe_mode);
        let blocked = jm.write_controlled_with_ops(
            "any",
            JournalKind::EphemeralSysfs,
            "1",
            None,
            || Ok("0".to_string()),
            |_| Ok(()),
        );
        assert!(blocked.is_err());
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v300_two_axis_activation_fsm_screen_state_and_thermal_safety() {
    use garnet_fas::controller::profile_fsm::AutoProfileFsm;
    use garnet_fas::game_detection::detector::parse_authoritative_screen_state;
    use garnet_fas::types::{
        ActivationTier, ScreenState, SystemProfileMode, ThermalStage,
    };

    // Authoritative screen state never guesses Off from brightness
    assert_eq!(
        parse_authoritative_screen_state("brightness=0"),
        ScreenState::Unknown
    );
    assert_eq!(
        parse_authoritative_screen_state("mWakefulness=Awake"),
        ScreenState::On
    );
    assert_eq!(
        parse_authoritative_screen_state("mWakefulness=Asleep"),
        ScreenState::Off
    );
    assert_eq!(
        parse_authoritative_screen_state("Display Power: state=OFF"),
        ScreenState::Off
    );

    let mut fsm = AutoProfileFsm::default();
    // MonitorOnly blocks actuation
    let r_mon = fsm.evaluate(
        1_000,
        ActivationTier::MonitorOnly,
        SystemProfileMode::Gaming,
        false,
        true,
        ScreenState::On,
        Some(80),
        false,
        false,
    );
    assert!(!r_mon.actuation_allowed);

    // Master kill switch blocks actuation
    let r_kill = fsm.evaluate(
        1_000,
        ActivationTier::Autonomous,
        SystemProfileMode::Gaming,
        true,
        true,
        ScreenState::On,
        Some(80),
        false,
        false,
    );
    assert!(!r_kill.actuation_allowed);

    // Controlled + Auto does NOT run automatic context transitions
    let r_ctrl_auto = fsm.evaluate(
        1_000,
        ActivationTier::Controlled,
        SystemProfileMode::Auto,
        false,
        true,
        ScreenState::On,
        Some(80),
        false,
        false,
    );
    assert!(!r_ctrl_auto.actuation_allowed);

    // Controlled + manual Gaming works without promoting to Autonomous
    let r_ctrl_game = fsm.evaluate(
        1_000,
        ActivationTier::Controlled,
        SystemProfileMode::Gaming,
        false,
        true,
        ScreenState::On,
        Some(80),
        false,
        false,
    );
    assert!(r_ctrl_game.actuation_allowed);
    assert!(!r_ctrl_game.coupled_gpu_eligible);

    // Autonomous + Auto: ScreenState::Unknown never enters Idle
    let r_unk = fsm.evaluate(
        1_000,
        ActivationTier::Autonomous,
        SystemProfileMode::Auto,
        false,
        true,
        ScreenState::On,
        Some(80),
        false,
        false,
    );
    assert_eq!(r_unk.active_profile, SystemProfileMode::Gaming);
    let r_unk2 = fsm.evaluate(
        50_000,
        ActivationTier::Autonomous,
        SystemProfileMode::Auto,
        false,
        false,
        ScreenState::Unknown,
        Some(80),
        false,
        false,
    );
    // Holds Gaming macro during 20s app-switch grace while releasing micro boosts immediately
    assert_eq!(r_unk2.active_profile, SystemProfileMode::Gaming);
    assert!(r_unk2.release_micro_boosts);
    let r_unk3 = fsm.evaluate(
        70_500,
        ActivationTier::Autonomous,
        SystemProfileMode::Auto,
        false,
        false,
        ScreenState::Unknown,
        Some(80),
        false,
        false,
    );
    assert_eq!(r_unk3.active_profile, SystemProfileMode::Balanced);
    assert!(r_unk3.release_micro_boosts);

    // Confirmed ScreenState::Off >= 10s -> Idle
    let _ = fsm.evaluate(
        80_000,
        ActivationTier::Autonomous,
        SystemProfileMode::Auto,
        false,
        false,
        ScreenState::Off,
        Some(80),
        false,
        false,
    );
    let r_idle = fsm.evaluate(
        90_500,
        ActivationTier::Autonomous,
        SystemProfileMode::Auto,
        false,
        false,
        ScreenState::Off,
        Some(80),
        false,
        false,
    );
    assert_eq!(r_idle.active_profile, SystemProfileMode::Disabled);

    // Low-Boost Lite Mode caps uclamp without touching cpufreq; Coupled GPU gated strictly
    let mut cfg = FasConfig::default();
    cfg.hardware.allow_gpu_min_freq = true;
    let mut ctrl = FasController::default();
    ctrl.set_lite_mode(true);
    ctrl.set_coupled_gpu_context(
        true,
        true,
        vec![295_000_000, 500_000_000, 650_000_000],
    );
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);
    let stressed = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        effective_target_fps: 120,
        avg_frame_time_ms: 12.0,
        fast_p95_frame_time_ms: 13.0,
        fast_p99_frame_time_ms: 15.0,
        fast_missed_deadline_ratio: 0.3,
        ..Default::default()
    };
    let d_lite = ctrl.step(
        1_000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &stressed,
        &CpuTelemetry {
            big_util_pct: 80.0,
            max_big_core_util_pct: 95.0,
            single_core_saturated: true,
            ..Default::default()
        },
        &GpuTelemetry {
            available: true,
            util_pct: 85.0,
            ..Default::default()
        },
        &ThermalTelemetry {
            thermal_stage: ThermalStage::Nominal,
            stage2_supported: false,
            gpu_max_c: 55.0,
            ..Default::default()
        },
    );
    assert!(d_lite.actuation.target_uclamp_min <= 320); // 0.5 * 640
    assert_eq!(d_lite.actuation.big_min_cpus, 2);
    assert_eq!(d_lite.actuation.gpu_min_freq_hz, None);
}

#[test]
fn test_v300_macro_orch_probes_contention_preload_and_full_ladder() {
    use garnet_fas::cpu::core_ctl::discover_cpu_policies_from;
    use garnet_fas::game_detection::detector::{
        parse_mountinfo_cgroups, resolve_process_cgroup_path,
    };
    use garnet_fas::gpu::kgsl::discover_kgsl_capabilities_from;
    use garnet_fas::macro_orch::charge_guard::probe_charge_nodes_from;
    use garnet_fas::macro_orch::containment::compute_proportional_bg_target;
    use garnet_fas::macro_orch::graphics_api::{
        apply_global_hwui_override_with_ops, evaluate_angle_probe, UNSET_SENTINEL,
    };
    use garnet_fas::macro_orch::per_app::{parse_gamemanager_snapshot, validate_downscale_ratio};
    use garnet_fas::macro_orch::preload::{compute_preload_budget, run_advisory_preload_batches};
    use garnet_fas::macro_orch::saturation::evaluate_saturation_probe;
    use garnet_fas::observer::stats::TARGET_LADDER_STEPS;
    use garnet_fas::types::{CgroupVersion, HwuiRendererMode};

    // Full FPS ladder includes 120
    assert_eq!(TARGET_LADDER_STEPS, &[30, 45, 60, 90, 120]);


    // GameManager strict ratios (rejects 0.95) & snapshot parser
    assert!(validate_downscale_ratio(0.75).is_ok());
    assert!(validate_downscale_ratio(0.95).is_err());
    let gm_snap = parse_gamemanager_snapshot(
        "Current mode: standard\n",
        "mode=custom, scaling=0.80, fps=60\n",
    )
    .unwrap();
    assert_eq!(gm_snap.active_mode, "standard");
    assert_eq!(gm_snap.mode_configs[0].fps.as_deref(), Some("60"));
    assert!(parse_gamemanager_snapshot("unknown command", "").is_err());

    // ANGLE global override blocks per-app
    assert!(!evaluate_angle_probe("1", "package:com.android.angle").0);
    assert!(evaluate_angle_probe("0", "package:com.android.angle").0);

    // Saturation fails closed without runtime SF read-back
    assert!(!evaluate_saturation_probe(true, false).0);

    // Charge Guard classifies nodes read-only and stays locked
    let tmp_dir = std::env::temp_dir().join(format!("garnet_v300_probe_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    std::fs::write(tmp_dir.join("charge_control_limit"), "1500000").unwrap();
    std::fs::write(tmp_dir.join("input_suspend"), "0").unwrap();
    let charge_rep = probe_charge_nodes_from(&tmp_dir);
    assert!(charge_rep.locked);
    assert!(charge_rep
        .nodes
        .iter()
        .any(|n| n.name == "charge_control_limit" && n.classification.contains("MicroAmps")));
    assert!(charge_rep
        .nodes
        .iter()
        .any(|n| n.name == "input_suspend" && n.classification.contains("UnsafeForAutoBypass")));

    // Missing KGSL available_frequencies fails closed
    let empty_kgsl = tmp_dir.join("kgsl_empty");
    std::fs::create_dir_all(empty_kgsl.join("devfreq")).unwrap();
    let kgsl_caps = discover_kgsl_capabilities_from(&empty_kgsl);
    assert!(!kgsl_caps.kgsl_floor_available);

    // Dynamic policy discovery
    let cpu_root = tmp_dir.join("cpu");
    let p2 = cpu_root.join("cpufreq/policy2/walt");
    std::fs::create_dir_all(&p2).unwrap();
    std::fs::write(cpu_root.join("cpufreq/policy2/related_cpus"), "2 3\n").unwrap();
    std::fs::write(cpu_root.join("cpufreq/policy2/scaling_governor"), "walt\n").unwrap();
    std::fs::write(p2.join("up_rate_limit_us"), "500\n").unwrap();
    let pols = discover_cpu_policies_from(&cpu_root);
    assert_eq!(pols[0].name, "policy2");
    assert_eq!(pols[0].related_cpus, vec![2, 3]);
    assert!(pols[0]
        .walt_tunables
        .contains(&"up_rate_limit_us".to_string()));

    // Proportional cgroup v1/v2 contention management strictly enforces target < current
    assert_eq!(
        compute_proportional_bg_target(CgroupVersion::V1, 1024),
        Some(512)
    );
    assert_eq!(
        compute_proportional_bg_target(CgroupVersion::V1, 128),
        Some(64)
    );
    assert_eq!(compute_proportional_bg_target(CgroupVersion::V1, 2), None);
    assert_eq!(
        compute_proportional_bg_target(CgroupVersion::V2, 100),
        Some(50)
    );
    assert_eq!(compute_proportional_bg_target(CgroupVersion::V2, 1), None);

    // mountinfo + /proc/<pid>/cgroup resolution
    let mi = "36 25 0:30 / /sys/fs/cgroup rw - cgroup2 none rw\n";
    let cg = parse_mountinfo_cgroups(mi);
    assert_eq!(cg.version, CgroupVersion::V2);
    let resolved = resolve_process_cgroup_path("0::/apps/game\n", &cg, "cpu").unwrap();
    assert!(resolved.to_string_lossy().contains("apps"));

    // Advisory preload budget & pressure abort
    assert!(!compute_preload_budget(800).allowed);
    let mut mem_calls = 0u64;
    let (advised, reason) = run_advisory_preload_batches(
        64 * 1024 * 1024,
        || {
            mem_calls += 1;
            if mem_calls >= 3 {
                1200
            } else {
                2000
            } // >15% drop triggers abort
        },
        |_, _| true,
        || false,
    );
    assert!(advised < 64);
    assert!(reason.unwrap().contains("memory pressure"));

    // Global HWUI distinguishes unset property from empty/set
    let jpath = tmp_dir.join("hwui_journal.json");
    let mut jm = garnet_fas::journal::JournalManager::open(&jpath).unwrap();
    let prop_state: std::rc::Rc<std::cell::RefCell<Option<String>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let ps = std::rc::Rc::clone(&prop_state);
    let ps2 = std::rc::Rc::clone(&prop_state);
    apply_global_hwui_override_with_ops(
        &mut jm,
        HwuiRendererMode::SkiaVk,
        move || Ok(ps.borrow().clone()),
        move |v| {
            *ps2.borrow_mut() = v.map(|s| s.to_string());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(
        jm.journal
            .entries
            .get("debug.hwui.renderer")
            .unwrap()
            .original_value,
        UNSET_SENTINEL
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v300_audit_journal_value_corrupt_preserve_and_paired_relinquish() {
    use garnet_fas::journal::{
        recover_journal_file, JournalKind, JournalManager, JournalValue, OwnershipState,
        ThreadIdentity,
    };
    use garnet_fas::macro_orch::graphics_api::{
        apply_per_app_angle_with_ops, ANGLE_GROUP_KEY, ANGLE_PKGS_KEY, ANGLE_VALS_KEY,
    };
    use garnet_fas::types::GlDriverMode;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    assert!(JournalValue::parse_android_setting_output("null\n").is_absent());
    assert!(JournalValue::parse_android_setting_output("\n").is_present_empty());
    assert_eq!(
        JournalValue::parse_android_setting_output("angle\n"),
        JournalValue::Present("angle".to_string())
    );
    assert!(!JournalValue::android_prop_supports_exact_absence());

    let tmp_dir =
        std::env::temp_dir().join(format!("garnet_v300_audit_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // Corrupt journal preserved on disk (never deleted) and returns error
    let corrupt_path = tmp_dir.join("recovery_journal.json");
    std::fs::write(&corrupt_path, "{corrupt json").unwrap();
    let rep = recover_journal_file(&corrupt_path);
    assert!(!rep.is_ok());
    assert!(corrupt_path.exists());

    // Unknown external edit on ONE member of ANGLE pair relinquishes ENTIRE pair
    let angle_store = Rc::new(RefCell::new(HashMap::from([
        (ANGLE_PKGS_KEY.to_string(), "com.other".to_string()),
        (ANGLE_VALS_KEY.to_string(), "native".to_string()),
    ])));
    let jpath = tmp_dir.join("pair_relinquish.json");
    let mut jm = JournalManager::open(&jpath).unwrap();
    jm.journal.boot_id = "b1".to_string();
    let s = Rc::clone(&angle_store);
    let s2 = Rc::clone(&angle_store);
    apply_per_app_angle_with_ops(
        &mut jm,
        "com.mobile.legends",
        GlDriverMode::Angle,
        move |k| Ok(s.borrow().get(k).cloned().unwrap()),
        move |k, v| {
            s2.borrow_mut().insert(k.to_string(), v.to_string());
            Ok(())
        },
    )
    .unwrap();
    angle_store
        .borrow_mut()
        .insert(ANGLE_PKGS_KEY.to_string(), "com.user.override".to_string());
    let s3 = Rc::clone(&angle_store);
    let wrote = Rc::new(RefCell::new(0usize));
    let w2 = Rc::clone(&wrote);
    let rec = jm.recover_all_with_ops(
        "b1",
        move |_, k| Ok(s3.borrow().get(k).cloned().unwrap()),
        move |_, _, _| {
            *w2.borrow_mut() += 1;
            Ok(())
        },
        |_| true,
    );
    assert_eq!(rec.external_overrides, 1);
    assert_eq!(*wrote.borrow(), 0);
    assert_eq!(
        jm.journal
            .entries
            .get(ANGLE_GROUP_KEY)
            .unwrap()
            .ownership_state,
        OwnershipState::ExternalOverride
    );

    // Reused TID on same-boot recovery is never modified
    let jpath2 = tmp_dir.join("tid_reuse.json");
    let mut jm2 = JournalManager::open(&jpath2).unwrap();
    jm2.journal.boot_id = "b1".to_string();
    jm2.journal.entries.insert(
        "tid:777".to_string(),
        garnet_fas::journal::JournalEntry {
            target: "tid:777".to_string(),
            kind: JournalKind::EphemeralThread,
            boot_id: "b1".to_string(),
            daemon_instance_id: None,
            original_value: "0".to_string(),
            confirmed_value: Some("384".to_string()),
            last_live_value: None,
            pending_write: None,
            ownership_state: OwnershipState::Owned,
            thread_identity: Some(ThreadIdentity {
                pid: 100,
                tid: 777,
                proc_start_ticks: 10,
                tid_start_ticks: 20,
            }),
            paired: None,
            gamemanager: None,
        },
    );
    let mut tid_writes = 0usize;
    let rep_tid = jm2.recover_all_with_ops(
        "b1",
        |_, _| Ok("384".to_string()),
        |_, _, _| {
            tid_writes += 1;
            Ok(())
        },
        |_| false,
    );
    assert_eq!(tid_writes, 0);
    assert_eq!(rep_tid.discarded_ephemeral, 1);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v302_dynamic_walt_policy_reprobe() {
    use garnet_fas::macro_orch::refresh_cpu_policy_caps_from;
    use garnet_fas::types::MacroCapabilities;

    let tmp_dir = std::env::temp_dir().join(format!(
        "gfas_v302_walt_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let pol0 = tmp_dir.join("cpufreq/policy0");
    let pol4 = tmp_dir.join("cpufreq/policy4");
    std::fs::create_dir_all(&pol0).unwrap();
    std::fs::create_dir_all(&pol4).unwrap();
    std::fs::write(pol0.join("related_cpus"), "0 1 2 3\n").unwrap();
    std::fs::write(pol4.join("related_cpus"), "4 5 6 7\n").unwrap();
    std::fs::write(pol0.join("scaling_governor"), "performance\n").unwrap();
    std::fs::write(pol4.join("scaling_governor"), "performance\n").unwrap();

    // Boot state: `performance` governor without walt/ directory
    let mut caps = MacroCapabilities::default();
    assert!(refresh_cpu_policy_caps_from(&mut caps, &tmp_dir));
    assert!(!caps.walt_available);
    assert!(caps.walt_tunables.is_empty());
    assert!(!refresh_cpu_policy_caps_from(&mut caps, &tmp_dir));

    // Post-boot switch to `walt` with writable tunables
    std::fs::write(pol0.join("scaling_governor"), "walt\n").unwrap();
    std::fs::write(pol4.join("scaling_governor"), "walt\n").unwrap();
    std::fs::create_dir_all(pol0.join("walt")).unwrap();
    std::fs::create_dir_all(pol4.join("walt")).unwrap();
    std::fs::write(pol0.join("walt/up_rate_limit_us"), "500\n").unwrap();
    std::fs::write(pol4.join("walt/hispeed_load"), "90\n").unwrap();
    std::fs::write(pol4.join("walt/up_rate_limit_us"), "500\n").unwrap();

    assert!(refresh_cpu_policy_caps_from(&mut caps, &tmp_dir));
    assert!(caps.walt_available);
    assert_eq!(caps.walt_tunables, vec!["hispeed_load", "up_rate_limit_us"]);
    assert!(caps.cpu_policies.iter().all(|p| p.governor == "walt"));
    assert!(!refresh_cpu_policy_caps_from(&mut caps, &tmp_dir));

    // Switching away from `walt` clears availability cleanly
    std::fs::write(pol0.join("scaling_governor"), "schedutil\n").unwrap();
    std::fs::write(pol4.join("scaling_governor"), "schedutil\n").unwrap();
    assert!(refresh_cpu_policy_caps_from(&mut caps, &tmp_dir));
    assert!(!caps.walt_available);
    assert!(caps.walt_tunables.is_empty());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v304_multi_pid_ebpf_tracking_and_pruning() {
    use garnet_fas::cpu::uclamp::{discover_package_pids_in_proc, matches_package_argv0};
    use garnet_fas::observer::ebpf_uprobe::{
        diff_pid_sets, parse_online_cpus_list, resolve_elf_symbol_candidates, EbpfFrameObserver,
    };
    use std::collections::HashSet;

    assert!(matches_package_argv0(
        b"com.mobile.legends\0",
        "com.mobile.legends"
    ));
    assert!(matches_package_argv0(
        b"com.mobile.legends:UnityKillsMe\0",
        "com.mobile.legends"
    ));
    assert!(matches_package_argv0(
        b"com.mobile.legends:player\0",
        "com.mobile.legends"
    ));
    assert!(!matches_package_argv0(
        b"com.mobile.legends.clone\0",
        "com.mobile.legends"
    ));
    assert!(!matches_package_argv0(
        b"com.android.systemui\0",
        "com.mobile.legends"
    ));

    let tmp_proc = std::env::temp_dir().join(format!(
        "garnet_v304_proc_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&tmp_proc);
    for (pid, cmd) in [
        ("32545", b"com.mobile.legends\0".as_slice()),
        ("10076", b"com.mobile.legends:UnityKillsMe\0".as_slice()),
        ("25479", b"com.mobile.legends:player\0".as_slice()),
        ("9999", b"com.mobile.legends.helper\0".as_slice()),
        ("1234", b"com.android.systemui\0".as_slice()),
    ] {
        let dir = tmp_proc.join(pid);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cmdline"), cmd).unwrap();
    }

    let discovered = discover_package_pids_in_proc(&tmp_proc, "com.mobile.legends", 32545);
    assert_eq!(discovered, HashSet::from([32545, 10076, 25479]));

    let mut obs = EbpfFrameObserver::inactive("test");
    let (added, removed) = obs.set_target_pids(discovered.clone());
    assert_eq!(added, vec![10076, 25479, 32545]);
    assert!(removed.is_empty());
    assert_eq!(obs.active_target_pids(), discovered);

    // Simulate :player exit and new subprocess 41000 spawn
    let next = HashSet::from([32545, 10076, 41000]);
    let (diff_add, diff_del) = diff_pid_sets(&discovered, &next);
    assert_eq!(diff_add, vec![41000]);
    assert_eq!(diff_del, vec![25479]);
    let (added2, removed2) = obs.set_target_pids(next.clone());
    assert_eq!(added2, vec![41000]);
    assert_eq!(removed2, vec![25479]);
    assert_eq!(obs.active_target_pids(), next);

    // Game exit clears all tracked PIDs cleanly
    let (added3, removed3) = obs.set_target_pids(HashSet::new());
    assert!(added3.is_empty());
    assert_eq!(removed3, vec![10076, 32545, 41000]);
    assert!(obs.active_target_pids().is_empty());

    assert_eq!(
        parse_online_cpus_list("0-7\n"),
        vec![0, 1, 2, 3, 4, 5, 6, 7]
    );
    assert_eq!(parse_online_cpus_list("0-3,5,7"), vec![0, 1, 2, 3, 5, 7]);
    assert_eq!(parse_online_cpus_list(""), vec![0]);

    // Verify ELF candidate ordering: BufferQueueProducer primary, Surface::queueBuffer secondary
    let sym1 = b"_ZN7android19BufferQueueProducer11queueBufferEi\0";
    let sym2 = b"_ZN7android7Surface11queueBufferEONS_2spINS_13GraphicBufferEEE\0";
    let mut strtab = Vec::new();
    strtab.extend_from_slice(sym1);
    let sym2_off = strtab.len() as u32;
    strtab.extend_from_slice(sym2);

    let mut elf = vec![0u8; 512];
    elf[0..4].copy_from_slice(b"\x7fELF");
    elf[4] = 2;
    elf[5] = 1;
    elf[18..20].copy_from_slice(&183u16.to_le_bytes());
    elf[32..40].copy_from_slice(&64u64.to_le_bytes());
    elf[40..48].copy_from_slice(&128u64.to_le_bytes());
    elf[54..56].copy_from_slice(&56u16.to_le_bytes());
    elf[56..58].copy_from_slice(&1u16.to_le_bytes());
    elf[58..60].copy_from_slice(&64u16.to_le_bytes());
    elf[60..62].copy_from_slice(&3u16.to_le_bytes());
    elf[62..64].copy_from_slice(&2u16.to_le_bytes());
    // PT_LOAD: p_flags=PF_X(1), p_offset=0x1000, p_vaddr=0x11000, p_filesz=0x5000
    elf[64..68].copy_from_slice(&1u32.to_le_bytes());
    elf[68..72].copy_from_slice(&1u32.to_le_bytes()); // PF_X
    elf[72..80].copy_from_slice(&0x1000u64.to_le_bytes());
    elf[80..88].copy_from_slice(&0x11000u64.to_le_bytes());
    elf[96..104].copy_from_slice(&0x5000u64.to_le_bytes());
    // .dynsym @ 320 (2 entries * 24 = 48 bytes)
    let sh1 = 128 + 64;
    elf[sh1 + 4..sh1 + 8].copy_from_slice(&11u32.to_le_bytes());
    elf[sh1 + 24..sh1 + 32].copy_from_slice(&320u64.to_le_bytes());
    elf[sh1 + 32..sh1 + 40].copy_from_slice(&48u64.to_le_bytes());
    elf[sh1 + 40..sh1 + 44].copy_from_slice(&2u32.to_le_bytes());
    elf[sh1 + 56..sh1 + 64].copy_from_slice(&24u64.to_le_bytes());
    // .dynstr @ 368
    let sh2 = 128 + 128;
    elf[sh2 + 4..sh2 + 8].copy_from_slice(&3u32.to_le_bytes());
    elf[sh2 + 24..sh2 + 32].copy_from_slice(&368u64.to_le_bytes());
    elf[sh2 + 32..sh2 + 40].copy_from_slice(&(strtab.len() as u64).to_le_bytes());
    // Entry 0: Surface (listed first to prove priority ordering still puts BufferQueueProducer first)
    elf[320..324].copy_from_slice(&sym2_off.to_le_bytes());
    elf[324] = 0x12; // STB_GLOBAL | STT_FUNC
    elf[328..336].copy_from_slice(&0x12800u64.to_le_bytes());
    // Entry 1: BufferQueueProducer
    elf[344..348].copy_from_slice(&0u32.to_le_bytes());
    elf[348] = 0x12; // STB_GLOBAL | STT_FUNC
    elf[352..360].copy_from_slice(&0x12340u64.to_le_bytes());
    elf[368..368 + strtab.len()].copy_from_slice(&strtab);

    let cands = resolve_elf_symbol_candidates(&elf).expect("resolve candidates");
    assert_eq!(cands.len(), 2);
    assert!(cands[0].0.contains("BufferQueueProducer"));
    assert_eq!(cands[0].1, 0x2340);
    assert!(cands[1].0.contains("Surface11queueBuffer"));
    assert_eq!(cands[1].1, 0x2800);

    let _ = std::fs::remove_dir_all(&tmp_proc);
}

#[test]
fn test_v304_ringbuf_accepts_secondary_subprocess_and_rejects_background() {
    use garnet_fas::observer::ebpf_uprobe::{
        format_watchdog_timeout_details, ingest_ringbuf_event, should_accept_event_pid,
        FrameSubmitEvent,
    };
    use std::collections::{HashSet, VecDeque};

    let active = HashSet::from([32545u32, 10076u32]); // main + :UnityKillsMe
    let mut queue = VecDeque::new();

    // Unrelated background app rejected
    let bg_ev = FrameSubmitEvent {
        timestamp_ns: 1_000_000_000,
        producer_ptr: 0x1000,
        pid: 9999,
        tid: 9999,
    };
    assert!(!should_accept_event_pid(&active, bg_ev.pid));
    assert!(!ingest_ringbuf_event(&active, &mut queue, &bg_ev));

    // Secondary Unity render subprocess accepted
    let unity_ev1 = FrameSubmitEvent {
        timestamp_ns: 1_008_333_333,
        producer_ptr: 0x2000,
        pid: 10076,
        tid: 10366,
    };
    let unity_ev2 = FrameSubmitEvent {
        timestamp_ns: 1_016_666_666,
        producer_ptr: 0x2000,
        pid: 10076,
        tid: 10366,
    };
    assert!(ingest_ringbuf_event(&active, &mut queue, &unity_ev1));
    assert!(ingest_ringbuf_event(&active, &mut queue, &unity_ev2));

    // Primary activity PID accepted
    let main_ev = FrameSubmitEvent {
        timestamp_ns: 1_025_000_000,
        producer_ptr: 0x2000,
        pid: 32545,
        tid: 32545,
    };
    assert!(ingest_ringbuf_event(&active, &mut queue, &main_ev));
    assert_eq!(
        queue.into_iter().collect::<Vec<_>>(),
        vec![1_008_333_333, 1_016_666_666, 1_025_000_000]
    );

    // Empty active set (Idle / game exit) rejects all events
    let mut empty_q = VecDeque::new();
    assert!(!ingest_ringbuf_event(
        &HashSet::new(),
        &mut empty_q,
        &unity_ev1
    ));
    assert!(empty_q.is_empty());

    let msg = format_watchdog_timeout_details(
        Some("_ZN7android19BufferQueueProducer11queueBufferEi"),
        Some(0xd2d8c),
        &active,
        0,
        "ebpf_watchdog_zero_events_1500ms",
        "trying secondary symbol fallback",
    );
    assert!(msg.contains("0xd2d8c"));
    assert!(msg.contains("[10076, 32545]"));
    assert!(msg.contains("events=0"));
}

#[test]
fn test_v304_thermal_retention_log_deduplication() {
    use garnet_fas::controller::state_machine::{
        ControllerLogDeduplicator, CONTROLLER_LOG_HEARTBEAT_MS,
    };
    use garnet_fas::types::ControllerState;

    let mut dedup = ControllerLogDeduplicator::default();
    let mut emitted = 0usize;
    for i in 0..100u64 {
        let now = i * 500; // 0..49.5s (< 60s heartbeat)
        let reason = if i % 2 == 0 {
            "thermal_limited_release"
        } else {
            "thermal_hysteresis_hold"
        };
        if dedup.should_log(ControllerState::ThermalLimited, reason, now) {
            emitted += 1;
        }
    }
    assert_eq!(
        emitted, 1,
        "100 consecutive ThermalLimited ticks must emit only 1 entry log"
    );

    // Heartbeat fires once after 60s while still unchanged
    assert!(dedup.should_log(
        ControllerState::ThermalLimited,
        "thermal_hysteresis_hold",
        CONTROLLER_LOG_HEARTBEAT_MS
    ));
    assert!(!dedup.should_log(
        ControllerState::ThermalLimited,
        "thermal_limited_release",
        CONTROLLER_LOG_HEARTBEAT_MS + 1_000
    ));

    // Exiting ThermalLimited logs immediately
    assert!(dedup.should_log(
        ControllerState::Observing,
        "observing",
        CONTROLLER_LOG_HEARTBEAT_MS + 2_000
    ));
}

#[test]
fn test_v305_cold_launch_splash_pause_never_trips_watchdog() {
    use garnet_fas::observer::ebpf_uprobe::EbpfWatchdog;

    let mut wd = EbpfWatchdog::default();
    wd.record_game_active(10_000);
    // Primary BufferQueueProducer::queueBuffer delivers 8 valid splash events
    wd.record_events(8, 10_500);
    assert!(wd.has_proven_events());

    // 5000 ms loading/splash pause where SF reports < 15 FPS and < 8 new frames
    for step in 1..=10u64 {
        let now = 10_500 + step * 500;
        assert_eq!(wd.check_corroborated_fallback(now, 8.0, 3), None);
    }
    assert!(wd.has_proven_events());
    // Even if SF briefly reports idle 0 FPS during shader compile, still immune
    assert_eq!(wd.check_corroborated_fallback(18_000, 0.0, 0), None);
}

#[test]
fn test_v305_late_subprocess_spawn_resets_watchdog_grace() {
    use garnet_fas::observer::ebpf_uprobe::EbpfFrameObserver;
    use std::collections::HashSet;

    let mut obs = EbpfFrameObserver::inactive("test");
    obs.active = true;
    obs.set_target_pids_at(HashSet::from([11846u32]), 10_000);
    obs.watchdog.record_game_active(10_000);
    obs.watchdog.record_events(8, 10_200);

    // SF proves active rendering starting at t=10_500 for 2000 ms (still < 2500 ms)
    assert_eq!(
        obs.watchdog.check_corroborated_fallback(10_500, 60.0, 20),
        None
    );
    assert_eq!(
        obs.watchdog.check_corroborated_fallback(12_500, 60.0, 20),
        None
    );

    // Late :UnityKillsMe (11847) spawns at t=12_600 -> resets grace clock, keeps events_seen
    let (added, removed) = obs.set_target_pids_at(HashSet::from([11846u32, 11847u32]), 12_600);
    assert_eq!(added, vec![11847]);
    assert!(removed.is_empty());
    assert!(obs.watchdog.has_proven_events());

    // Previously accumulated corroborated timer MUST be cleared, so t=13_000 starts a fresh 2500 ms window
    assert_eq!(
        obs.watchdog.check_corroborated_fallback(13_000, 60.0, 20),
        None
    );
    assert_eq!(
        obs.watchdog.check_corroborated_fallback(15_400, 60.0, 20),
        None
    );
    assert_eq!(
        obs.watchdog.check_corroborated_fallback(15_500, 60.0, 20),
        Some("ebpf_watchdog_zero_events_sf_active_2500ms")
    );
}

#[test]
fn test_v305_silent_uprobe_under_active_sf_trips_and_auto_rearms() {
    use garnet_fas::observer::ebpf_uprobe::{EbpfFrameObserver, EbpfWatchdog};

    // 1. Silent uprobe while SurfaceFlinger proves continuous 60 FPS rendering >= 2500 ms
    let mut wd = EbpfWatchdog::default();
    wd.record_game_active(20_000);
    assert_eq!(wd.check_corroborated_fallback(20_000, 60.0, 24), None);
    assert_eq!(wd.check_corroborated_fallback(21_000, 60.0, 24), None);
    assert_eq!(wd.check_corroborated_fallback(22_400, 60.0, 24), None);
    assert_eq!(
        wd.check_corroborated_fallback(22_500, 60.0, 24),
        Some("ebpf_watchdog_zero_events_sf_active_2500ms")
    );

    // 2. Session A watchdog fallback marks auto re-arm eligible for Session B
    let mut obs = EbpfFrameObserver::inactive("kernel rejected");
    assert!(!obs.should_rearm_next_session(true)); // permanent load error must NOT auto re-arm
    obs.active = true;
    obs.deactivate_for_watchdog("ebpf_watchdog_zero_events_sf_active_2500ms");
    assert!(obs.fallback_was_watchdog);
    assert!(obs.should_rearm_next_session(true));
    assert!(!obs.should_rearm_next_session(false)); // user disabled eBPF

    // Manual/user disable clears watchdog re-arm flag
    obs.deactivate("disabled by user");
    assert!(!obs.fallback_was_watchdog);
    assert!(!obs.should_rearm_next_session(true));
}

#[test]
fn test_v310_ebpf_fast_plane_metrics_and_32_pid_cap() {
    use garnet_fas::cpu::uclamp::{discover_package_pids_in_proc, MAX_EBPF_TARGET_PIDS};
    use garnet_fas::observer::stats::compute_frame_metrics_from_timestamps;

    // 1. Real eBPF submission timestamps drive metrics independently from SF samples (~120 FPS)
    let ts_120hz: Vec<i64> = (0..20)
        .map(|i| 1_000_000_000i64 + i * 8_333_333i64)
        .collect();
    let m = compute_frame_metrics_from_timestamps(
        &ts_120hz,
        120,
        120.0,
        250.0,
        12.0,
        FrameSourceKind::EbpfQueueBufferSubmission,
        5_000,
    );
    assert_eq!(m.source, FrameSourceKind::EbpfQueueBufferSubmission);
    assert_eq!(m.sample_count, 19);
    assert!(m.avg_fps > 118.0 && m.avg_fps < 122.0);
    assert!(m.current_fps > 118.0 && m.current_fps < 122.0);

    // 2. Discover > 32 PIDs: excludes webview/push/remote/sandboxed, prioritizes primary + Unity/render
    let tmp_proc = std::env::temp_dir().join(format!("garnet_v310_proc_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_proc);
    std::fs::create_dir_all(&tmp_proc).unwrap();

    let mk_pid = |pid: u32, cmd: &str| {
        let dir = tmp_proc.join(pid.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cmdline"), format!("{}\0", cmd)).unwrap();
    };
    mk_pid(100, "com.example.game:push");
    mk_pid(101, "com.example.game:remote");
    mk_pid(102, "com.example.game:sandboxed_process0");
    mk_pid(103, "com.example.game:webview");
    for pid in 200..240 {
        mk_pid(pid, &format!("com.example.game:worker{}", pid));
    }
    mk_pid(9000, "com.example.game:UnityKillsMe");
    mk_pid(9001, "com.example.game:render");
    mk_pid(9500, "com.example.game");

    let discovered = discover_package_pids_in_proc(&tmp_proc, "com.example.game", 9500);
    assert_eq!(discovered.len(), MAX_EBPF_TARGET_PIDS);
    assert!(discovered.contains(&9500));
    assert!(discovered.contains(&9000));
    assert!(discovered.contains(&9001));
    assert!(!discovered.contains(&100));
    assert!(!discovered.contains(&101));
    assert!(!discovered.contains(&102));
    assert!(!discovered.contains(&103));

    let _ = std::fs::remove_dir_all(&tmp_proc);
}

#[test]
fn test_v310_monotonic_clock_and_stale_sf_rejection() {
    use garnet_fas::controller::state_machine::{
        ControllerLogDeduplicator, CONTROLLER_LOG_HEARTBEAT_MS,
    };
    use garnet_fas::monotonic_ms;
    use garnet_fas::observer::ebpf_uprobe::EbpfWatchdog;

    let t1 = monotonic_ms();
    assert!(t1 >= 1);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let t2 = monotonic_ms();
    assert!(t2 >= t1);

    let mut wd = EbpfWatchdog::default();
    wd.record_game_active(10_000);
    // Stale SF poll (0 new frames) must NEVER trigger fallback even with high cached FPS
    assert_eq!(wd.check_corroborated_fallback(10_000, 0.0, 0), None);
    assert_eq!(wd.check_corroborated_fallback(15_000, 0.0, 0), None);

    let mut dedup = ControllerLogDeduplicator::default();
    assert!(dedup.should_log(
        ControllerState::ThermalLimited,
        "thermal_limited_release",
        10_000
    ));
    assert!(!dedup.should_log(
        ControllerState::ThermalLimited,
        "thermal_hysteresis_hold",
        10_000 + CONTROLLER_LOG_HEARTBEAT_MS - 1
    ));
    assert!(dedup.should_log(
        ControllerState::ThermalLimited,
        "thermal_hysteresis_hold",
        10_000 + CONTROLLER_LOG_HEARTBEAT_MS
    ));
}

#[test]
fn test_v310_gpu_decay_hot_tid_cap_start_ticks_app_le_req_and_thermal_battery() {
    use garnet_fas::cpu::core_ctl::SiliconOppCalibration;
    use garnet_fas::cpu::uclamp::{
        classify_thread_tier, should_restore_tracked_tid, HotTidTracker, ProcStatSnapshot,
        TrackedTidState,
    };
    use garnet_fas::thermal::monitor::{compute_battery_watts_with_context, ThermalMonitor};
    use garnet_fas::types::ControlLawMode;

    // 1. AdpfPid decays gpu_opp_boost_steps on sustained Stable windows (H-6)
    let mut ctrl = FasController::default();
    ctrl.set_control_mode(ControlLawMode::AdpfPid);
    ctrl.set_opp_calibration(SiliconOppCalibration {
        little_capacity: 400,
        big_capacity: 1024,
        big_migration_floor: 410,
        a78_opp_capacities: vec![410, 512, 640, 768, 1024],
    });
    let base_cfg = FasConfig::default();
    let mut tuning = base_cfg.profiles.gaming.clone();
    tuning.target_fps = 120;
    tuning.recover_windows = 2;
    tuning.cooldown_ms = 0;
    tuning.max_uclamp_min = 768;
    tuning.max_big_min_cpus = 4;
    let thermal_cfg = base_cfg.thermal.clone();
    let hw_cfg = base_cfg.hardware.clone();
    let gpu_heavy_frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        effective_target_fps: 120,
        avg_frame_time_ms: 12.0,
        fast_p95_frame_time_ms: 13.0,
        fast_p99_frame_time_ms: 15.0,
        missed_deadline_ratio: 0.45,
        fast_missed_deadline_ratio: 0.45,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        ..Default::default()
    };
    let gpu_busy = GpuTelemetry {
        available: true,
        util_pct: 96.0,
        cur_freq_hz: 940_000_000,
        max_freq_hz: 940_000_000,
        ..Default::default()
    };
    let cpu_light = CpuTelemetry {
        total_util_pct: 35.0,
        big_util_pct: 40.0,
        little_util_pct: 30.0,
        ..Default::default()
    };
    let nominal_thermal = ThermalTelemetry {
        cpu_max_c: 55.0,
        gpu_max_c: 52.0,
        skin_c: 36.0,
        battery_c: 34.0,
        sensor_confidence: MetricConfidence::Measured,
        thermal_taper_scale: 0.81,
        ..Default::default()
    };
    let d_gpu = ctrl.step(
        1_000,
        OperatingMode::Adaptive,
        true,
        false,
        &tuning,
        &thermal_cfg,
        &hw_cfg,
        &gpu_heavy_frame,
        &cpu_light,
        &gpu_busy,
        &nominal_thermal,
    );
    assert!(d_gpu.actuation.reason.contains("_gpu1_"));
    // Verify app <= req invariant even under thermal taper + OPP snap
    assert!(
        d_gpu.actuation.applied_uclamp_min <= d_gpu.actuation.requested_uclamp_min,
        "app={} > req={}",
        d_gpu.actuation.applied_uclamp_min,
        d_gpu.actuation.requested_uclamp_min
    );

    let stable_frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        effective_target_fps: 120,
        avg_frame_time_ms: 8.3,
        fast_p95_frame_time_ms: 8.3,
        fast_p99_frame_time_ms: 8.5,
        missed_deadline_ratio: 0.0,
        fast_missed_deadline_ratio: 0.0,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        ..Default::default()
    };
    let gpu_idle = GpuTelemetry {
        available: true,
        util_pct: 40.0,
        ..Default::default()
    };
    let mut last_reason = String::new();
    for i in 0..4 {
        let d = ctrl.step(
            2_000 + i * 500,
            OperatingMode::Adaptive,
            true,
            false,
            &tuning,
            &thermal_cfg,
            &hw_cfg,
            &stable_frame,
            &cpu_light,
            &gpu_idle,
            &nominal_thermal,
        );
        last_reason = d.actuation.reason;
    }
    assert!(
        last_reason.contains("_gpu0_"),
        "expected gpu_opp_boost_steps to decay to 0, got {}",
        last_reason
    );

    // 2. Empty patterns ignored and per_game_critical precedes Tier 2/3
    let rules = ThreadClassificationConfig {
        tier1_patterns: vec!["".to_string(), "  ".to_string()],
        tier2_patterns: vec!["CustomWorker".to_string()],
        ..Default::default()
    };
    assert_eq!(classify_thread_tier("random_thread", &[], &rules), None);
    assert_eq!(
        classify_thread_tier("CustomWorker", &["CustomWorker".to_string()], &rules).map(|(t, _)| t),
        Some(1)
    );

    // 3. HotTidTracker retains already-promoted TIDs and enforces 2 Tier-1 cap (H-7)
    let mut ht = HotTidTracker::default();
    let w0 = vec![
        (1, "hotA".to_string(), 0),
        (2, "hotB".to_string(), 0),
        (3, "hotC".to_string(), 0),
    ];
    let w1 = vec![
        (1, "hotA".to_string(), 200),
        (2, "hotB".to_string(), 200),
        (3, "hotC".to_string(), 200),
    ];
    let w2 = vec![
        (1, "hotA".to_string(), 400),
        (2, "hotB".to_string(), 400),
        (3, "hotC".to_string(), 400),
    ];
    assert!(ht.ingest_window(0, &w0).is_empty());
    assert!(ht.ingest_window(4_000, &w1).is_empty());
    let p = ht.ingest_window(8_000, &w2);
    assert_eq!(p.len(), 2);
    let w3 = vec![
        (1, "hotA".to_string(), 600),
        (2, "hotB".to_string(), 600),
        (3, "hotC".to_string(), 600),
    ];
    assert!(ht.ingest_window(12_000, &w3).is_empty());
    assert_eq!(ht.promoted.len(), 2);

    // 4. Restore guard rejects reused TID with mismatched start_ticks (H-8)
    let tracked = TrackedTidState {
        pid: 100,
        proc_start_ticks: 10,
        thread_start_ticks: 555,
        orig_min: 0,
        orig_max: 1024,
        last_min: 410,
        tier: 1,
        comm: "UnityMain".to_string(),
        prev_cpu_ticks: 0,
    };
    let reused = ProcStatSnapshot {
        state: "R".to_string(),
        cpu_ticks: 1,
        start_ticks: 999,
    };
    let matching = ProcStatSnapshot {
        state: "R".to_string(),
        cpu_ticks: 1,
        start_ticks: 555,
    };
    assert!(!should_restore_tracked_tid(&tracked, Some(&reused)));
    assert!(should_restore_tracked_tid(&tracked, Some(&matching)));
    assert!(!should_restore_tracked_tid(&tracked, None));

    // 5. Quantized steady thermal sensor stays Measured past 10s (no false stale)
    let tmp_th = std::env::temp_dir().join(format!("garnet_v310_th_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_th);
    for (idx, (kind, temp)) in [
        ("cpu-0-0", "55000"),
        ("gpuss-0-0", "52000"),
        ("quiet_therm", "36000"),
        ("battery", "34000"),
    ]
    .iter()
    .enumerate()
    {
        let z = tmp_th.join(format!("thermal_zone{}", idx));
        std::fs::create_dir_all(&z).unwrap();
        std::fs::write(z.join("type"), format!("{}\n", kind)).unwrap();
        std::fs::write(z.join("temp"), format!("{}\n", temp)).unwrap();
    }
    let tmon = ThermalMonitor::from_base_dir(&tmp_th);
    let mut last_tel = ThermalTelemetry::default();
    for i in 0..20u64 {
        last_tel = tmon.read_with_config_at_ms(0, &thermal_cfg, 1_000 + i * 1_000);
    }
    assert_eq!(last_tel.stale_sensor_count, 0);
    assert_eq!(last_tel.sensor_confidence, MetricConfidence::Measured);
    let _ = std::fs::remove_dir_all(&tmp_th);

    // 6. Battery wattage draining while "Charging" + sticky uA unit scaling
    let drain_w = compute_battery_watts_with_context(
        "Charging",
        Some(1_050_000),
        Some(3_700_000),
        true,
        true,
    );
    assert!((drain_w - 3.885).abs() < 0.05);
    let neg_drain_w = compute_battery_watts_with_context(
        "Charging",
        Some(-1_000_000),
        Some(3_700_000),
        false,
        true,
    );
    assert!((neg_drain_w - 3.7).abs() < 0.05);
    // Low sample 5_000 with sticky_ua=true scales as 0.005 A, NOT 5.0 A
    let sticky_low_w = compute_battery_watts_with_context(
        "Discharging",
        Some(5_000),
        Some(4_000_000),
        false,
        true,
    );
    assert!(
        sticky_low_w < 0.05,
        "expected ~0.02 W, got {}",
        sticky_low_w
    );
}

#[test]
fn test_v310_paired_recovery_intermediate_and_ipc_security() {
    use garnet_fas::ipc::server::{
        generate_random_token, is_loopback_bind, read_bounded_line, validate_package_name,
    };
    use garnet_fas::journal::{
        JournalEntry, JournalKind, JournalManager, OwnershipState, PairedTransaction,
    };
    use std::io::{BufReader, Cursor};

    // 1. Mid-recovery crash of a confirmed paired ANGLE transaction (H-3)
    let tmp_dir = std::env::temp_dir().join(format!("garnet_v310_jrn_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let jpath = tmp_dir.join("journal.json");
    let mut jm = JournalManager::open(&jpath).unwrap();
    jm.journal.entries.insert(
        "angle:com.example.game".to_string(),
        JournalEntry {
            target: "angle:com.example.game".to_string(),
            kind: JournalKind::PairedAndroidSetting,
            boot_id: "boot-1".to_string(),
            daemon_instance_id: None,
            original_value: "null||null".to_string(),
            confirmed_value: Some("com.example.game||angle".to_string()),
            last_live_value: None,
            pending_write: None,
            ownership_state: OwnershipState::Recovering,
            thread_identity: None,
            paired: Some(PairedTransaction {
                target_a: "global:angle_gl_driver_selection_pkgs".to_string(),
                target_b: "global:angle_gl_driver_selection_values".to_string(),
                orig_a: "null".to_string(),
                orig_b: "null".to_string(),
                confirmed_a: Some("com.example.game".to_string()),
                confirmed_b: Some("angle".to_string()),
                intended_a: None,
                intended_b: None,
                valid_intermediates: Vec::new(),
                pending_gen: None,
            }),
            gamemanager: None,
        },
    );
    jm.save().unwrap();
    // Simulate live state (orig_a, confirmed_b) after crash mid-restore
    let live_a = std::cell::RefCell::new("null".to_string());
    let live_b = std::cell::RefCell::new("angle".to_string());
    let report = jm.recover_all_with_ops(
        "boot-1",
        |_, t| {
            if t.ends_with("pkgs") {
                Ok(live_a.borrow().clone())
            } else {
                Ok(live_b.borrow().clone())
            }
        },
        |_, t, v| {
            if t.ends_with("pkgs") {
                *live_a.borrow_mut() = v.to_string();
            } else {
                *live_b.borrow_mut() = v.to_string();
            }
            Ok(())
        },
        |_| true,
    );
    assert!(report.errors.is_empty());
    assert_eq!(report.external_overrides, 0);
    assert_eq!(report.restored, 1);
    assert_eq!(live_a.borrow().as_str(), "null");
    assert_eq!(live_b.borrow().as_str(), "null");
    let _ = std::fs::remove_dir_all(&tmp_dir);

    // 2. IPC security helpers (H-1 / H-2)
    assert!(is_loopback_bind("127.0.0.1:47621"));
    assert!(is_loopback_bind("[::1]:47621"));
    assert!(!is_loopback_bind("0.0.0.0:47621"));
    assert!(!is_loopback_bind("192.168.1.5:47621"));

    #[cfg(unix)]
    {
        let tok = generate_random_token().expect("urandom token");
        assert!(tok.starts_with("gfas_"));
        assert_eq!(tok.len(), 5 + 64);
    }
    #[cfg(not(unix))]
    {
        assert!(generate_random_token().is_err());
    }

    let mut small = BufReader::new(Cursor::new(b"{\"cmd\":\"ping\"}\n".to_vec()));
    assert!(read_bounded_line(&mut small, 64).unwrap().is_some());
    let mut oversized = BufReader::new(Cursor::new(vec![b'a'; 128]));
    assert!(read_bounded_line(&mut oversized, 64).is_err());

    assert!(validate_package_name("com.mobile.legends").is_ok());
    assert!(validate_package_name("-bad").is_err());
    assert!(validate_package_name("a,b").is_err());
    assert!(validate_package_name("a/b").is_err());
    assert!(validate_package_name("a..b").is_err());
}

#[test]
fn test_v311_ebpf_dedup_fills_119_intervals_and_28_fast_window() {
    use garnet_fas::observer::ebpf_uprobe::{
        ingest_ringbuf_event_deduped, FrameSubmitEvent, EBPF_MIN_FRAME_GAP_NS,
    };
    use garnet_fas::observer::stats::{
        compute_frame_metrics_from_timestamps, push_ebpf_timestamps_deduped,
    };
    use std::collections::{HashSet, VecDeque};

    let active = HashSet::from([9482u32]);
    let mut ring_q: VecDeque<u64> = VecDeque::with_capacity(512);
    let mut ebpf_window: VecDeque<i64> = VecDeque::with_capacity(120);
    let frame_period_ns: u64 = 8_333_333; // 120 FPS
    let mut metrics = FrameMetrics::default();

    // Simulate 3 consecutive 750 ms ticks at 120 FPS (90 frames/tick), each emitting 8 duplicate
    // BufferQueueProducer::queueBuffer calls within 70 µs (matching live garnet ebpf_diag).
    for tick in 0..3u64 {
        for f in 0..90u64 {
            let base_ts = 10_000_000_000u64 + (tick * 90 + f) * frame_period_ns;
            for dup in 0..8u64 {
                let ev = FrameSubmitEvent {
                    timestamp_ns: base_ts + dup * 10_000,
                    producer_ptr: 0x7a12_3400,
                    pid: 9482,
                    tid: 9500,
                };
                ingest_ringbuf_event_deduped(&active, &mut ring_q, &ev, EBPF_MIN_FRAME_GAP_NS);
            }
        }
        // Queue must hold only 90 unique frames (never overflowing 512 with 720 raw bursts).
        assert_eq!(ring_q.len(), 90);
        let drained: Vec<u64> = ring_q.drain(..).collect();
        let accepted = push_ebpf_timestamps_deduped(
            &mut ebpf_window,
            &drained,
            120,
            EBPF_MIN_FRAME_GAP_NS as i64,
        );
        assert_eq!(accepted, 90);
        let ts_slice: Vec<i64> = ebpf_window.iter().copied().collect();
        metrics = compute_frame_metrics_from_timestamps(
            &ts_slice,
            120,
            120.0,
            250.0,
            12.0,
            FrameSourceKind::EbpfQueueBufferSubmission,
            10_000 + tick * 750,
        );
    }

    assert_eq!(ebpf_window.len(), 120);
    assert_eq!(metrics.sample_count, 119);
    assert_eq!(metrics.fast_sample_count, 28);
    assert!(metrics.avg_fps > 119.0 && metrics.avg_fps < 121.0);
    assert!(metrics.low_1pct_fps > 118.0);
}

#[test]
fn test_v312_producer_isolation_120hz_vs_20hz_ui() {
    use garnet_fas::observer::ebpf_uprobe::{
        ingest_ringbuf_event_with_producer, select_single_uprobe_cpu, DominantProducerTracker,
        FrameSubmitEvent, EBPF_MIN_FRAME_GAP_NS, EBPF_PRODUCER_STALE_NS,
    };
    use garnet_fas::observer::stats::{
        compute_frame_metrics_from_timestamps, push_ebpf_timestamps_deduped,
    };
    use std::collections::{HashSet, VecDeque};

    // Single-FD CPU selection always picks 0 if online, otherwise first online CPU.
    assert_eq!(select_single_uprobe_cpu(&[0, 1, 2, 3, 4, 5, 6, 7]), 0);
    assert_eq!(select_single_uprobe_cpu(&[2, 3, 4, 5]), 2);
    assert_eq!(select_single_uprobe_cpu(&[]), 0);
    assert_eq!(std::mem::size_of::<FrameSubmitEvent>(), 24);

    let active = HashSet::from([12000u32]);
    let mut tracker = DominantProducerTracker::default();
    let mut ring_q: VecDeque<u64> = VecDeque::with_capacity(512);
    let mut ebpf_window: VecDeque<i64> = VecDeque::with_capacity(120);

    let primary_ptr: u64 = 0x7b00_1111_0000;
    let ui_ptr: u64 = 0x7b00_2222_0000;
    let start_ns: u64 = 10_000_000_000;
    let duration_ns: u64 = 2_000_000_000; // 2 s

    // Build interleaved stream: 120 Hz primary game producer + 20 Hz secondary UI overlay
    // (offset by 2 ms so naive 1 ms dedup alone would NOT collapse them and would report ~140 FPS).
    let mut raw_events: Vec<FrameSubmitEvent> = Vec::new();
    let mut t = start_ns;
    while t < start_ns + duration_ns {
        raw_events.push(FrameSubmitEvent {
            timestamp_ns: t,
            producer_ptr: primary_ptr,
            pid: 12000,
            tid: 12050,
        });
        t += 8_333_333; // 120 Hz
    }
    let mut u = start_ns + 2_000_000; // interleaved 2 ms after game frames
    while u < start_ns + duration_ns {
        raw_events.push(FrameSubmitEvent {
            timestamp_ns: u,
            producer_ptr: ui_ptr,
            pid: 12000,
            tid: 12000,
        });
        u += 50_000_000; // 20 Hz
    }
    raw_events.sort_by_key(|e| e.timestamp_ns);

    // Also include a UI frame arriving 0.2 ms right BEFORE a game frame to verify
    // DominantProducerTracker filters BEFORE min_gap_ns dedup.
    let early_ui_ts = start_ns + 1_000_000_000 - 200_000;
    let mut events_with_collision = raw_events;
    events_with_collision.push(FrameSubmitEvent {
        timestamp_ns: early_ui_ts,
        producer_ptr: ui_ptr,
        pid: 12000,
        tid: 12000,
    });
    events_with_collision.sort_by_key(|e| e.timestamp_ns);

    for ev in &events_with_collision {
        ingest_ringbuf_event_with_producer(
            &active,
            &mut tracker,
            &mut ring_q,
            ev,
            EBPF_MIN_FRAME_GAP_NS,
        );
    }

    assert_eq!(tracker.locked_producer(), Some(primary_ptr));
    let drained: Vec<u64> = ring_q.drain(..).collect();
    push_ebpf_timestamps_deduped(
        &mut ebpf_window,
        &drained,
        120,
        EBPF_MIN_FRAME_GAP_NS as i64,
    );
    let ts_slice: Vec<i64> = ebpf_window.iter().copied().collect();
    let metrics = compute_frame_metrics_from_timestamps(
        &ts_slice,
        120,
        120.0,
        250.0,
        12.0,
        FrameSourceKind::EbpfQueueBufferSubmission,
        12_000,
    );

    assert_eq!(metrics.sample_count, 119);
    assert!(
        metrics.avg_fps > 119.0 && metrics.avg_fps < 121.0,
        "expected ~120 FPS isolated from 20 Hz UI overlay, got {}",
        metrics.avg_fps
    );

    // Verify stale producer re-lock after >= 1.5 s silence while another producer stays active.
    let new_primary_ptr: u64 = 0x7b00_3333_0000;
    let after_silence_ns = start_ns + duration_ns + EBPF_PRODUCER_STALE_NS + 100_000_000;
    for i in 0..4u64 {
        let ev = FrameSubmitEvent {
            timestamp_ns: after_silence_ns + i * 16_666_666,
            producer_ptr: new_primary_ptr,
            pid: 12000,
            tid: 12050,
        };
        let _ = ingest_ringbuf_event_with_producer(
            &active,
            &mut tracker,
            &mut ring_q,
            &ev,
            EBPF_MIN_FRAME_GAP_NS,
        );
    }
    assert_eq!(tracker.locked_producer(), Some(new_primary_ptr));

    // Verify reset clears locked producer cleanly on game exit.
    tracker.reset();
    assert_eq!(tracker.locked_producer(), None);
}

#[test]
fn test_v313_adpf_pid_cadence_invariance_and_no_target_kick() {
    use garnet_fas::controller::state_machine::AdpfPidController;
    use garnet_fas::cpu::core_ctl::SiliconOppCalibration;

    let opp = SiliconOppCalibration::default();
    let frame_ms = 10.0;
    let target_fps = 120u32;
    let budget_ms = (1000.0 / target_fps.max(1) as f64).max(1.0);
    let sens = 0.70;

    // 1. Constant above-deadband error over 3.0 s simulated wall time: 300 ms vs 750 ms steps
    let mut pid_fast = AdpfPidController::default();
    let mut pid_slow = AdpfPidController::default();
    for t in (0..=3_000).step_by(300) {
        pid_fast.step(
            t, frame_ms, budget_ms, 0.0, frame_ms, 0.045, sens, 640, 640, 0, 5, false, &opp,
        );
    }
    for t in (0..=3_000).step_by(750) {
        pid_slow.step(
            t, frame_ms, budget_ms, 0.0, frame_ms, 0.045, sens, 640, 640, 0, 5, false, &opp,
        );
    }
    assert!(
        (pid_fast.integral - pid_slow.integral).abs() < 0.5,
        "integral should match across cadences: 300ms={} vs 750ms={}",
        pid_fast.integral,
        pid_slow.integral
    );

    // 2. Long pause (> 5_000 ms) must not cause a 2.5x integral jump
    let before_pause = pid_fast.integral;
    let mut pid_nom = AdpfPidController::default();
    pid_nom.step(
        0, frame_ms, budget_ms, 0.0, frame_ms, 0.045, sens, 640, 640, 0, 5, false, &opp,
    );
    let nominal_delta_i = pid_nom.integral;
    pid_fast.step(
        10_000, frame_ms, budget_ms, 0.0, frame_ms, 0.045, sens, 640, 640, 0, 5, false, &opp,
    );
    let resume_delta_i = pid_fast.integral - before_pause;
    assert!(
        (resume_delta_i - nominal_delta_i).abs() < 1e-3,
        "resume after >5s pause should use r_k=1.0: got {} vs nominal {}",
        resume_delta_i,
        nominal_delta_i
    );

    // 3. Stepping FasController while in Idle never invokes AdpfPidController::step
    let cfg = FasConfig::default();
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);
    let mut ctrl = FasController::default();
    let idle_d = ctrl.step(
        1_000,
        OperatingMode::Adaptive,
        false,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &FrameMetrics::default(),
        &CpuTelemetry::default(),
        &GpuTelemetry::default(),
        &ThermalTelemetry::default(),
    );
    assert_eq!(idle_d.state, ControllerState::Idle);
    assert_eq!(ctrl.pid_state().integral, 0.0);
    assert_eq!(ctrl.pid_state().last_tick_ms, None);
    assert_eq!(ctrl.pid_state().filtered_deriv, 0.0);

    // 4. Target switch with constant frame_ms produces zero derivative kick (d_term == 0.0)
    pid_fast.reset();
    assert_eq!(pid_fast.last_tick_ms, None);
    assert_eq!(pid_fast.last_frame_ms, None);
    assert_eq!(pid_fast.filtered_deriv, 0.0);
    for i in 0..3u64 {
        pid_fast.step(
            i * 500,
            10.0,
            budget_ms,
            0.0,
            10.0,
            0.045,
            sens,
            640,
            640,
            0,
            5,
            false,
            &opp,
        );
    }
    assert_eq!(pid_fast.filtered_deriv, 0.0);
    let budget_60_ms = (1000.0 / 60.0_f64).max(1.0);
    let (_, raw_after_switch, _) = pid_fast.step(
        1_500,
        10.0,
        budget_60_ms,
        0.0,
        10.0,
        0.045,
        sens,
        640,
        640,
        0,
        5,
        false,
        &opp,
    );
    assert_eq!(pid_fast.filtered_deriv, 0.0);
    let d_raw_60 = 10.0 - budget_60_ms;
    let d_eff_60 = d_raw_60.signum() * (d_raw_60.abs() - 0.35);
    let e_k_60 = d_eff_60 / budget_60_ms;
    let kp_60 = (340.0 * sens) / 3.5; // negative error uses bleed gain
    let expected_raw_no_d = (pid_fast.integral as f64 + kp_60 * e_k_60)
        .clamp(0.0, 640.0)
        .round() as u32;
    assert_eq!(raw_after_switch, expected_raw_no_d);
}

#[test]
fn test_v313_thermal_ema_cadence_invariance() {
    let setup = |label: &str| {
        let dir = std::env::temp_dir().join(format!(
            "garnet_v313_therm_ema_{}_{}",
            label,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let z = dir.join("thermal_zone0");
        std::fs::create_dir_all(&z).unwrap();
        std::fs::write(z.join("type"), "cpu0\n").unwrap();
        std::fs::write(z.join("temp"), "50000\n").unwrap();
        dir
    };

    let cfg = FasConfig::default();
    let dir_fast = setup("300ms");
    let dir_slow = setup("1000ms");
    let mon_fast = ThermalMonitor::from_base_dir(&dir_fast);
    let mon_slow = ThermalMonitor::from_base_dir(&dir_slow);

    // Constant +1.0 °C/s ramp from 50.0 °C over 3.0 s
    let mut slope_fast = 0.0_f32;
    for t_ms in (0..=3_000u64).step_by(300) {
        let temp_mc = 50_000 + t_ms; // +1 °C per 1000 ms
        std::fs::write(
            dir_fast.join("thermal_zone0/temp"),
            format!("{}\n", temp_mc),
        )
        .unwrap();
        let tel = mon_fast.read_with_battery_temp_path_and_config_at_ms(
            0,
            None,
            &cfg.thermal,
            1_000 + t_ms,
        );
        slope_fast = tel.max_heating_rate_c_per_s;
    }

    let mut slope_slow = 0.0_f32;
    for t_ms in (0..=3_000u64).step_by(1_000) {
        let temp_mc = 50_000 + t_ms;
        std::fs::write(
            dir_slow.join("thermal_zone0/temp"),
            format!("{}\n", temp_mc),
        )
        .unwrap();
        let tel = mon_slow.read_with_battery_temp_path_and_config_at_ms(
            0,
            None,
            &cfg.thermal,
            1_000 + t_ms,
        );
        slope_slow = tel.max_heating_rate_c_per_s;
    }

    let _ = std::fs::remove_dir_all(&dir_fast);
    let _ = std::fs::remove_dir_all(&dir_slow);

    let expected = (1.0 - (-3.0_f64 / 1.2).exp()) as f32;
    assert!(
        (slope_fast - slope_slow).abs() < 0.02,
        "EMA slope should match across cadences: 300ms={} vs 1000ms={}",
        slope_fast,
        slope_slow
    );
    assert!(
        (slope_fast - expected).abs() < 0.02,
        "EMA slope should track 1 - exp(-3/1.2)={}: got {}",
        expected,
        slope_fast
    );
}

#[derive(Default)]
struct MockMacroOps {
    sysfs: std::collections::HashMap<String, String>,
    settings: std::collections::HashMap<String, String>,
    props: std::collections::HashMap<String, String>,
    missing_sysfs: std::collections::HashSet<String>,
    nice_ioprio: std::collections::HashMap<i32, (i32, i32)>,
    valid_threads: std::collections::HashSet<(u32, i32, u64, u64)>,
    gm_modes_out: String,
    gm_configs_out: String,
    gm_cmds: Vec<Vec<String>>,
    gm_restored: Vec<(
        String,
        garnet_fas::macro_orch::per_app::GameModeConfigSnapshot,
    )>,
    write_count: usize,
}

impl garnet_fas::macro_orch::MacroOps for MockMacroOps {
    fn read_sysfs(&mut self, path: &str) -> Result<String, String> {
        if self.missing_sysfs.contains(path) {
            return Err(format!("read {}: No such file or directory (ENOENT)", path));
        }
        self.sysfs
            .get(path)
            .cloned()
            .ok_or_else(|| format!("read {}: No such file or directory (ENOENT)", path))
    }

    fn write_sysfs(&mut self, path: &str, value: &str) -> Result<(), String> {
        if self.missing_sysfs.contains(path) {
            return Err(format!(
                "write {}: No such file or directory (ENOENT)",
                path
            ));
        }
        self.write_count += 1;
        self.sysfs.insert(path.to_string(), value.to_string());
        Ok(())
    }

    fn read_setting(&mut self, ns_key: &str) -> Result<String, String> {
        Ok(self
            .settings
            .get(ns_key)
            .cloned()
            .unwrap_or_else(|| "null".to_string()))
    }

    fn write_setting(&mut self, ns_key: &str, value: &str) -> Result<(), String> {
        self.write_count += 1;
        if value == "null" || value == "__UNSET__" {
            self.settings.remove(ns_key);
        } else {
            self.settings.insert(ns_key.to_string(), value.to_string());
        }
        Ok(())
    }

    fn read_prop(&mut self, key: &str) -> Result<Option<String>, String> {
        Ok(self.props.get(key).cloned())
    }

    fn write_prop(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
        self.write_count += 1;
        match value {
            Some(v) => {
                self.props.insert(key.to_string(), v.to_string());
            }
            None => {
                self.props.remove(key);
            }
        }
        Ok(())
    }

    fn gm_list(&mut self, _pkg: &str) -> Result<(String, String), String> {
        Ok((self.gm_modes_out.clone(), self.gm_configs_out.clone()))
    }

    fn gm_exec(&mut self, args: &[String]) -> Result<(), String> {
        self.write_count += 1;
        self.gm_cmds.push(args.to_vec());
        Ok(())
    }

    fn gm_restore(
        &mut self,
        pkg: &str,
        snap: &garnet_fas::macro_orch::per_app::GameModeConfigSnapshot,
    ) -> Result<(), String> {
        self.gm_restored.push((pkg.to_string(), snap.clone()));
        Ok(())
    }

    fn get_nice_ioprio(&mut self, tid: i32) -> Result<(i32, i32), String> {
        self.nice_ioprio
            .get(&tid)
            .copied()
            .ok_or_else(|| format!("missing tid {}", tid))
    }

    fn set_nice_ioprio(&mut self, tid: i32, nice: i32, ioprio: i32) -> Result<(), String> {
        self.write_count += 1;
        self.nice_ioprio.insert(tid, (nice, ioprio));
        Ok(())
    }

    fn verify_thread_ticks(
        &mut self,
        pid: u32,
        tid: i32,
        proc_start_ticks: u64,
        tid_start_ticks: u64,
    ) -> bool {
        self.valid_threads
            .contains(&(pid, tid, proc_start_ticks, tid_start_ticks))
    }
}

fn make_temp_journal(tag: &str) -> (std::path::PathBuf, garnet_fas::journal::JournalManager) {
    let dir = std::env::temp_dir().join(format!("garnet_v320_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let jpath = dir.join("recovery_journal.json");
    let jm = garnet_fas::journal::JournalManager::open_or_safe_mode(&jpath);
    (dir, jm)
}

#[test]
fn test_v320_macro_orchestrator_gates_thermal_and_teardown() {
    use garnet_fas::config::GameProfileEntry;
    use garnet_fas::macro_orch::{MacroOrchestrator, MacroReconcileContext};
    use garnet_fas::types::{
        ActivationTier, CpuPolicyInfo, GlDriverMode, MacroCapabilities,
        SystemProfileMode,
    };

    let (dir, mut jm) = make_temp_journal("orch_gates");
    let mut orch = MacroOrchestrator::new();
    let mut ops = MockMacroOps::default();
    let walt_key = "/sys/devices/system/cpu/cpufreq/policy4/walt/up_rate_limit_us".to_string();
    let ufs_key = "/sys/block/sda/queue/read_ahead_kb".to_string();
    ops.sysfs.insert(walt_key.clone(), "2000".to_string());
    ops.sysfs.insert(ufs_key.clone(), "128".to_string());
    ops.settings
        .insert("global:zen_mode".to_string(), "0".to_string());

    let mut caps = MacroCapabilities {
        walt_available: true,
        walt_tunables: vec!["up_rate_limit_us".to_string()],
        cpu_policies: vec![CpuPolicyInfo {
            name: "policy4".to_string(),
            related_cpus: vec![4, 5, 6, 7],
            governor: "walt".to_string(),
            available_frequencies_khz: vec![],
            walt_tunables: vec!["up_rate_limit_us".to_string()],
        }],
        ufs_read_ahead_paths: vec![ufs_key.clone()],
        ..Default::default()
    };
    let mut cfg = FasConfig::default().macro_orch;
    cfg.enable_walt_tuning = true;
    cfg.enable_ufs_tuning = true;
    cfg.ufs_read_ahead_kb = 512;

    let game = GameProfileEntry {
        package: "com.example.game".to_string(),
        display_name: "Game".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: String::new(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: GlDriverMode::Default,
        lite_mode: false,
        dnd_during_game: true,
        display_refresh_override_hz: None,
        gamemanager_downscale: None,
    };

    // Strict gate: MonitorOnly, disable_all_tweaks => ZERO writes
    for (tier, kill) in [
        (ActivationTier::MonitorOnly, false),
        (ActivationTier::Autonomous, true),
    ] {
        let mut ctx = MacroReconcileContext {
            disable_all_tweaks: kill,
            tier,
            error_safe_mode: false,
            active_system_profile: SystemProfileMode::Gaming,
            thermal_limited: false,
            active_game: Some((&game, 1000)),
            tier1_tids: vec![],
            macro_cfg: &cfg,
            macro_caps: &mut caps,
        };
        let errs = orch.reconcile(&mut jm, &mut ops, &mut ctx);
        assert!(errs.is_empty());
        assert_eq!(ops.write_count, 0);
    }

    // Standalone + Autonomous + Gaming => applies WALT, UFS, DND
    let mut ctx = MacroReconcileContext {
        disable_all_tweaks: false,
        tier: ActivationTier::Autonomous,
        error_safe_mode: false,
        active_system_profile: SystemProfileMode::Gaming,
        thermal_limited: false,
        active_game: Some((&game, 1000)),
        tier1_tids: vec![],
        macro_cfg: &cfg,
        macro_caps: &mut caps,
    };
    let errs = orch.reconcile(&mut jm, &mut ops, &mut ctx);
    assert!(errs.is_empty(), "errors: {:?}", errs);
    assert_eq!(ops.sysfs.get(&walt_key).map(String::as_str), Some("500"));
    assert_eq!(ops.sysfs.get(&ufs_key).map(String::as_str), Some("512"));
    assert_eq!(
        ops.settings.get("global:zen_mode").map(String::as_str),
        Some("1")
    );
    assert!(jm.summary().owned_count >= 3);

    // ThermalLimited releases WALT tunables cleanly
    let mut ctx_t = MacroReconcileContext {
        disable_all_tweaks: false,
        tier: ActivationTier::Autonomous,
        error_safe_mode: false,
        active_system_profile: SystemProfileMode::Gaming,
        thermal_limited: true,
        active_game: Some((&game, 1000)),
        tier1_tids: vec![],
        macro_cfg: &cfg,
        macro_caps: &mut caps,
    };
    let errs_t = orch.reconcile(&mut jm, &mut ops, &mut ctx_t);
    assert!(errs_t.is_empty(), "thermal errs: {:?}", errs_t);
    assert_eq!(ops.sysfs.get(&walt_key).map(String::as_str), Some("2000"));

    // disable_all_tweaks triggers full teardown restoring exact originals
    let mut ctx_off = MacroReconcileContext {
        disable_all_tweaks: true,
        tier: ActivationTier::Autonomous,
        error_safe_mode: false,
        active_system_profile: SystemProfileMode::Gaming,
        thermal_limited: false,
        active_game: None,
        tier1_tids: vec![],
        macro_cfg: &cfg,
        macro_caps: &mut caps,
    };
    let errs_off = orch.reconcile(&mut jm, &mut ops, &mut ctx_off);
    assert!(errs_off.is_empty(), "teardown errs: {:?}", errs_off);
    assert_eq!(ops.sysfs.get(&ufs_key).map(String::as_str), Some("128"));
    assert_eq!(
        ops.settings.get("global:zen_mode").map(String::as_str),
        Some("0")
    );
    assert_eq!(jm.summary().owned_count, 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_v320_walt_enoent_external_override_and_ufs_iostats_reject() {
    use garnet_fas::journal::OwnershipState;
    use garnet_fas::macro_orch::walt_io::{
        apply_ufs_read_ahead_with_ops, apply_walt_tunable_with_ops,
    };
    use garnet_fas::types::CpuPolicyInfo;

    let (dir, mut jm) = make_temp_journal("walt_enoent");
    let pol = CpuPolicyInfo {
        name: "policy4".to_string(),
        related_cpus: vec![4, 5, 6, 7],
        governor: "walt".to_string(),
        available_frequencies_khz: vec![],
        walt_tunables: vec!["up_rate_limit_us".to_string()],
    };
    let key = "/sys/devices/system/cpu/cpufreq/policy4/walt/up_rate_limit_us";

    // Reject non-allowlisted WALT key
    assert!(apply_walt_tunable_with_ops(
        &mut jm,
        &pol,
        "arbitrary_kernel_key",
        "1",
        || Ok("0".to_string()),
        |_| Ok(()),
    )
    .is_err());

    // Apply WALT key cleanly
    let live = std::cell::RefCell::new("2000".to_string());
    apply_walt_tunable_with_ops(
        &mut jm,
        &pol,
        "up_rate_limit_us",
        "500",
        || Ok(live.borrow().clone()),
        |v| {
            *live.borrow_mut() = v.to_string();
            Ok(())
        },
    )
    .unwrap();

    // Simulate external governor switch causing ENOENT on restore -> ExternalOverride, NOT ErrorSafeMode
    let rep = jm.recover_all_with_ops(
        &jm.journal.boot_id.clone(),
        |_, _| Err("read: No such file or directory (ENOENT)".to_string()),
        |_, _, _| Ok(()),
        |_| true,
    );
    assert!(rep.is_ok());
    assert!(!jm.journal.error_safe_mode);
    assert_eq!(
        jm.journal.entries.get(key).unwrap().ownership_state,
        OwnershipState::ExternalOverride
    );

    // UFS rejects iostats strictly, accepts read_ahead_kb clamped 128..=2048
    assert!(apply_ufs_read_ahead_with_ops(
        &mut jm,
        "/sys/block/sda/queue/iostats",
        0,
        || Ok("1".to_string()),
        |_| Ok(()),
    )
    .is_err());
    let ufs_val = std::cell::RefCell::new("128".to_string());
    apply_ufs_read_ahead_with_ops(
        &mut jm,
        "/sys/block/sda/queue/read_ahead_kb",
        4096, // clamped to 2048
        || Ok(ufs_val.borrow().clone()),
        |v| {
            *ufs_val.borrow_mut() = v.to_string();
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(*ufs_val.borrow(), "2048");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_v320_preload_mem_pressure_and_cancel_abort() {
    use garnet_fas::macro_orch::preload::{
        parse_mem_available_mib, run_advisory_preload_batches, PRELOAD_BATCH_BYTES,
    };

    assert_eq!(
        parse_mem_available_mib("MemTotal: 8000000 kB\nMemAvailable: 2048000 kB\n"),
        2000
    );

    // Low free memory (< 1024 MiB) aborts immediately
    let (mib_low, reason_low) =
        run_advisory_preload_batches(64 * 1024 * 1024, || 900, |_, _| true, || false);
    assert_eq!(mib_low, 0);
    assert!(reason_low.unwrap().contains("1024"));

    // Mid-run >= 15% memory drop aborts cleanly
    let mut call = 0u32;
    let (mib_drop, reason_drop) = run_advisory_preload_batches(
        64 * 1024 * 1024,
        || {
            call += 1;
            if call <= 3 {
                2000
            } else {
                1650 // 17.5% drop
            }
        },
        |_, _| true,
        || false,
    );
    assert!(mib_drop > 0 && mib_drop < 64);
    assert!(reason_drop.unwrap().contains("memory pressure"));

    // Game exit cancellation halts immediately
    let batches = std::cell::Cell::new(0u32);
    let (mib_cancel, reason_cancel) = run_advisory_preload_batches(
        10 * PRELOAD_BATCH_BYTES,
        || 4096,
        |_, _| {
            batches.set(batches.get() + 1);
            true
        },
        || batches.get() >= 2,
    );
    assert_eq!(mib_cancel, 8);
    assert!(reason_cancel.unwrap().contains("foreground"));
}

#[test]
fn test_v320_tier1_priority_sched_fifo_skip_and_start_ticks_guard() {
    use garnet_fas::macro_orch::containment::{
        apply_tier1_priority_with_ops, restore_tier1_priority_with_ops, IOPRIO_PRIO_BE_0,
        TIER1_TARGET_NICE,
    };

    let (dir, mut jm) = make_temp_journal("tier1_prio");
    let cur = std::cell::Cell::new((0i32, 0x4004i32));

    // SCHED_FIFO (policy=1) is strictly skipped
    let skipped = apply_tier1_priority_with_ops(
        &mut jm,
        1234,
        1235,
        1,
        100,
        101,
        |_| Ok(cur.get()),
        |_, n, io| {
            cur.set((n, io));
            Ok(())
        },
    )
    .unwrap();
    assert!(skipped.is_none());
    assert_eq!(cur.get(), (0, 0x4004));

    // SCHED_OTHER (policy=0) applies nice=-6 & BE/0 and snapshots exact original
    let snap = apply_tier1_priority_with_ops(
        &mut jm,
        1234,
        1236,
        0,
        100,
        102,
        |_| Ok(cur.get()),
        |_, n, io| {
            cur.set((n, io));
            Ok(())
        },
    )
    .unwrap()
    .expect("should apply SCHED_OTHER");
    assert_eq!(cur.get(), (TIER1_TARGET_NICE, IOPRIO_PRIO_BE_0));

    // start_ticks mismatch skips restore without touching the reused TID
    let mut restore_called = false;
    let restored_bad = restore_tier1_priority_with_ops(
        &mut jm,
        &snap,
        |_, _, _, _| false,
        |_, _, _| {
            restore_called = true;
            Ok(())
        },
    )
    .unwrap();
    assert!(!restored_bad);
    assert!(!restore_called);

    // Matching start_ticks restores exact original (nice, ioprio)
    let restored_ok = restore_tier1_priority_with_ops(
        &mut jm,
        &snap,
        |p, t, pt, tt| (p, t, pt, tt) == (1234, 1236, 100, 102),
        |_, n, io| {
            cur.set((n, io));
            Ok(())
        },
    )
    .unwrap();
    assert!(restored_ok);
    assert_eq!(cur.get(), (0, 0x4004));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_v320_coupled_refresh_pair_and_angle_system_libs_probe() {
    use garnet_fas::macro_orch::graphics_api::evaluate_angle_probe_with_libs;
    use garnet_fas::macro_orch::per_app::apply_display_refresh_override_with_ops;

    // Loose "contains(angle)" package must NOT pass; exact package or system .so libs DO pass
    assert!(!evaluate_angle_probe_with_libs("0", "package:com.example.triangle\n", false).0);
    assert!(evaluate_angle_probe_with_libs("0", "", true).0);
    assert!(evaluate_angle_probe_with_libs("0", "package:com.android.angle\n", false).0);
    // Global angle_gl_driver_all_angle=1 strictly blocks per-app ANGLE
    assert!(!evaluate_angle_probe_with_libs("1", "package:com.android.angle\n", true).0);

    // Coupled refresh override: min absent ("null"), peak present ("120") -> exact restore
    let (dir, mut jm) = make_temp_journal("refresh_pair");
    let store = std::cell::RefCell::new(std::collections::HashMap::from([(
        "system:peak_refresh_rate".to_string(),
        "120".to_string(),
    )]));
    apply_display_refresh_override_with_ops(
        &mut jm,
        90,
        |k| {
            Ok(store
                .borrow()
                .get(k)
                .cloned()
                .unwrap_or_else(|| "null".to_string()))
        },
        |k, v| {
            if v == "null" {
                store.borrow_mut().remove(k);
            } else {
                store.borrow_mut().insert(k.to_string(), v.to_string());
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(
        store
            .borrow()
            .get("system:min_refresh_rate")
            .map(String::as_str),
        Some("90")
    );
    assert_eq!(
        store
            .borrow()
            .get("system:peak_refresh_rate")
            .map(String::as_str),
        Some("90")
    );

    let rep = jm.recover_all_with_ops(
        &jm.journal.boot_id.clone(),
        |_, t| {
            Ok(store
                .borrow()
                .get(t)
                .cloned()
                .unwrap_or_else(|| "null".to_string()))
        },
        |_, t, v| {
            if v == "null" {
                store.borrow_mut().remove(t);
            } else {
                store.borrow_mut().insert(t.to_string(), v.to_string());
            }
            Ok(())
        },
        |_| true,
    );
    assert!(rep.is_ok());
    assert!(!store.borrow().contains_key("system:min_refresh_rate")); // Absent restored via delete
    assert_eq!(
        store
            .borrow()
            .get("system:peak_refresh_rate")
            .map(String::as_str),
        Some("120")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_v320_gamemanager_roundtrip_and_sanitization() {
    use garnet_fas::macro_orch::per_app::{
        apply_gamemanager_downscale_with_ops, restore_gamemanager_snapshot_with_ops,
        sanitize_package_name,
    };

    assert!(sanitize_package_name("com.miHoYo.GenshinImpact").is_ok());
    assert!(sanitize_package_name("-rf").is_err());
    assert!(sanitize_package_name("com.bad;rm").is_err());
    assert!(sanitize_package_name("com.bad pkg").is_err());

    let (dir, mut jm) = make_temp_journal("gm_roundtrip");
    // Unparseable list-modes fails closed
    assert!(apply_gamemanager_downscale_with_ops(
        &mut jm,
        "com.example.game",
        0.80,
        |_| Ok(("garbled output".to_string(), "".to_string())),
        |_| Ok(()),
    )
    .is_err());

    let mut exec_log: Vec<Vec<String>> = Vec::new();
    let applied_flag = std::cell::Cell::new(false);
    let snap = apply_gamemanager_downscale_with_ops(
        &mut jm,
        "com.example.game",
        0.80,
        |_| {
            if applied_flag.get() {
                Ok((
                    "Current mode: custom\nSupported modes: standard, custom\n".to_string(),
                    "mode=custom, scaling=0.80, fps=60\n".to_string(),
                ))
            } else {
                Ok((
                    "Current mode: standard\nSupported modes: standard, custom\n".to_string(),
                    "mode=custom, scaling=0.90, fps=60\n".to_string(),
                ))
            }
        },
        |args| {
            exec_log.push(args.to_vec());
            applied_flag.set(true);
            Ok(())
        },
    )
    .unwrap();
    // Preserves pre-existing --fps 60
    assert_eq!(
        exec_log[0],
        vec![
            "game",
            "set",
            "--downscale",
            "0.80",
            "--fps",
            "60",
            "com.example.game"
        ]
    );

    let mut restore_log: Vec<Vec<String>> = Vec::new();
    restore_gamemanager_snapshot_with_ops("com.example.game", &snap, |args| {
        restore_log.push(args.to_vec());
        Ok(())
    })
    .unwrap();
    assert_eq!(
        restore_log[0],
        vec![
            "game",
            "set",
            "--downscale",
            "0.90",
            "--fps",
            "60",
            "com.example.game"
        ]
    );

    // Real Android 16 LunarisAOSP format captured on garnet (list-modes + list-configs)
    let a16_modes =
        "com.mobile.legends current mode: custom, available game modes: [standard,custom]\n";
    let a16_cfgs = "com.mobile.legends interventions: \n[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:false,Fps:120,Loading Boost Duration:-1]}]\n";
    let a16_snap = garnet_fas::macro_orch::per_app::parse_gamemanager_snapshot(a16_modes, a16_cfgs)
        .expect("should parse Android 16 cmd game output");
    assert_eq!(a16_snap.active_mode, "custom");
    assert_eq!(a16_snap.mode_configs.len(), 1);
    assert_eq!(a16_snap.mode_configs[0].mode, "4");
    assert_eq!(a16_snap.mode_configs[0].downscale.as_deref(), Some("0.9"));
    assert_eq!(a16_snap.mode_configs[0].fps.as_deref(), Some("120"));

    // Standard mode with no interventions
    let a16_empty =
        "com.mobile.legends current mode: standard, available game modes: [standard,custom]\n";
    let a16_none =
        "com.mobile.legends interventions: \n No intervention found for package com.mobile.legends\n";
    let a16_empty_snap =
        garnet_fas::macro_orch::per_app::parse_gamemanager_snapshot(a16_empty, a16_none)
            .expect("should parse Android 16 standard/empty output");
    assert_eq!(a16_empty_snap.active_mode, "standard");
    assert!(a16_empty_snap.mode_configs.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_v320_hwui_resetprop_delete_vs_fail_closed() {
    use garnet_fas::macro_orch::graphics_api::{
        apply_global_hwui_override_checked_with_ops, evaluate_hwui_probe,
    };
    use garnet_fas::types::HwuiRendererMode;

    // Unset property without resetprop fails closed
    assert!(!evaluate_hwui_probe(false, None).0);
    // Unset property WITH resetprop is supported
    assert!(evaluate_hwui_probe(true, None).0);

    let (dir, mut jm) = make_temp_journal("hwui_resetprop");
    let prop: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);

    // Without resetprop on unset prop -> refuses write
    assert!(apply_global_hwui_override_checked_with_ops(
        &mut jm,
        HwuiRendererMode::SkiaVk,
        false,
        || Ok(prop.borrow().clone()),
        |v| {
            *prop.borrow_mut() = v.map(str::to_string);
            Ok(())
        },
    )
    .is_err());
    assert!(prop.borrow().is_none());

    // With resetprop -> sets skiavk and restores exact None (__UNSET__ -> delete)
    apply_global_hwui_override_checked_with_ops(
        &mut jm,
        HwuiRendererMode::SkiaVk,
        true,
        || Ok(prop.borrow().clone()),
        |v| {
            *prop.borrow_mut() = v.map(str::to_string);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(prop.borrow().as_deref(), Some("skiavk"));

    let rep = jm.recover_all_with_ops(
        &jm.journal.boot_id.clone(),
        |_, _| {
            Ok(prop
                .borrow()
                .clone()
                .unwrap_or_else(|| "__UNSET__".to_string()))
        },
        |_, _, v| {
            *prop.borrow_mut() = if v == "__UNSET__" {
                None
            } else {
                Some(v.to_string())
            };
            Ok(())
        },
        |_| true,
    );
    assert!(rep.is_ok());
    assert!(prop.borrow().is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_v320_battery_saver_monitor_and_live_journal_summary() {
    use garnet_fas::controller::profile_fsm::AutoProfileFsm;
    use garnet_fas::game_detection::detector::BatterySaverMonitor;
    use garnet_fas::types::{ActivationTier, ScreenState, SystemProfileMode};

    let mut mon = BatterySaverMonitor::default();
    let mut calls = 0u32;
    let first = mon.query_with_fn(1_000, || {
        calls += 1;
        Some("1\n".to_string())
    });
    assert!(first);
    assert_eq!(calls, 1);

    // Cached within 10 s window
    let second = mon.query_with_fn(5_000, || {
        calls += 1;
        Some("0\n".to_string())
    });
    assert!(second);
    assert_eq!(calls, 1);

    // Refreshes after 10 s, fails closed to false on error
    let third = mon.query_with_fn(12_000, || {
        calls += 1;
        None
    });
    assert!(!third);
    assert_eq!(calls, 2);

    // AutoProfileFsm honors real battery_saver=true in Autonomous + Auto
    let mut fsm = AutoProfileFsm::default();
    let res = fsm.evaluate(
        10_000,
        ActivationTier::Autonomous,
        SystemProfileMode::Auto,
        false,
        true,
        ScreenState::On,
        Some(80),
        false,
        true,
    );
    assert_eq!(res.active_profile, SystemProfileMode::Eco);

    // Live journal_summary reflects owned -> restored mutations
    let (dir, mut jm) = make_temp_journal("journal_summary_live");
    let v = std::cell::RefCell::new("100".to_string());
    jm.write_controlled_with_ops(
        "/sys/test/node",
        garnet_fas::journal::JournalKind::EphemeralSysfs,
        "200",
        None,
        || Ok(v.borrow().clone()),
        |nv| {
            *v.borrow_mut() = nv.to_string();
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(jm.summary().owned_count, 1);
    assert_eq!(jm.summary().restored_count, 0);
    let _ = jm.recover_all_with_ops(
        &jm.journal.boot_id.clone(),
        |_, _| Ok(v.borrow().clone()),
        |_, _, nv| {
            *v.borrow_mut() = nv.to_string();
            Ok(())
        },
        |_| true,
    );
    assert_eq!(jm.summary().owned_count, 0);
    assert_eq!(jm.summary().restored_count, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_v322_stage1_ioprio_normalization_and_canonical_compare() {
    use garnet_fas::journal::{JournalManager, OwnershipState};
    use garnet_fas::macro_orch::containment::{
        apply_tier1_priority_with_ops, ioprio_matches, normalize_ioprio_for_set,
        restore_tier1_priority_checked_with_ops, IOPRIO_PRIO_BE_0, TIER1_TARGET_NICE,
    };

    assert_eq!(normalize_ioprio_for_set(0), 0);
    assert_eq!(normalize_ioprio_for_set(4), 0); // IOPRIO_CLASS_NONE | 4 -> 0
    assert_eq!(normalize_ioprio_for_set(16384), 16384); // BE/0 preserved
    assert_eq!(normalize_ioprio_for_set(16388), 16388); // BE/4 preserved
    assert!(ioprio_matches(0, 4));
    assert!(ioprio_matches(4, 0));
    assert!(!ioprio_matches(16384, 16388));

    // Cases: orig=4 (NONE|4), orig=16384 (BE|0), orig=16388 (BE|4)
    for (tid, orig_nice, orig_io, expected_set_io, readback_io) in [
        (5001, 0, 4, 0, 4), // kernel reads back 4 after set(0)
        (5002, -2, 16384, 16384, 16384),
        (5003, -10, 16388, 16388, 16388),
    ] {
        let (dir, mut jm) = make_temp_journal(&format!("s1_ioprio_{}", tid));
        let live = std::cell::Cell::new((orig_nice, orig_io));
        let recorded_set = std::cell::Cell::new(None::<(i32, i32)>);

        let snap = apply_tier1_priority_with_ops(
            &mut jm,
            900,
            tid,
            0,
            1000,
            2000 + tid as u64,
            |_| Ok(live.get()),
            |_, n, io| {
                live.set((n, io));
                Ok(())
            },
        )
        .unwrap()
        .expect("should apply SCHED_OTHER");
        assert_eq!(live.get(), (TIER1_TARGET_NICE, IOPRIO_PRIO_BE_0));

        let restored = restore_tier1_priority_checked_with_ops(
            &mut jm,
            &snap,
            |_, _, _, _| true,
            |_| Ok((orig_nice, readback_io)),
            |_, n, io| {
                recorded_set.set(Some((n, io)));
                live.set((n, readback_io));
                Ok(())
            },
        )
        .unwrap();
        assert!(restored);
        assert_eq!(recorded_set.get(), Some((orig_nice, expected_set_io)));
        let key = format!("thread_prio:{}", tid);
        let entry = jm.journal.entries.get(&key).unwrap();
        assert_eq!(entry.ownership_state, OwnershipState::Restored);
        assert_ne!(entry.ownership_state, OwnershipState::ExternalOverride);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Silence unused import warning
    let _ = std::any::type_name::<JournalManager>();
}

#[test]
fn test_v322_stage1_partial_restore_retains_snapshot_and_retries_without_external_override() {
    use garnet_fas::config::{GameProfileEntry, MacroConfig};
    use garnet_fas::journal::OwnershipState;
    use garnet_fas::macro_orch::{MacroOrchestrator, MacroReconcileContext};
    use garnet_fas::types::{ActivationTier, MacroCapabilities, SystemProfileMode};

    let (dir, mut jm) = make_temp_journal("s1_partial_restore");
    let mut ops = MockMacroOps::default();
    ops.nice_ioprio.insert(7001, (0, 16384));
    ops.valid_threads.insert((4242, 7001, 50, 51));

    let game = GameProfileEntry {
        package: "com.mobile.legends".to_string(),
        display_name: "MLBB".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: String::new(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: garnet_fas::types::GlDriverMode::Default,
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: None,
    };
    let mut macro_cfg = MacroConfig {
        enable_thread_priority: true,
        ..Default::default()
    };
    let mut macro_caps = MacroCapabilities::default();
    let mut orch = MacroOrchestrator::new();

    // 1. Apply priority on non-thermal tick
    let mut ctx = MacroReconcileContext {
        disable_all_tweaks: false,
        tier: ActivationTier::Controlled,
        error_safe_mode: false,
        active_system_profile: SystemProfileMode::Gaming,
        thermal_limited: false,
        active_game: Some((&game, 4242)),
        tier1_tids: vec![(7001, 0, 50, 51)],
        macro_cfg: &macro_cfg,
        macro_caps: &mut macro_caps,
    };
    let errs = orch.reconcile(&mut jm, &mut ops, &mut ctx);
    assert!(errs.is_empty(), "apply errs: {:?}", errs);
    assert_eq!(ops.nice_ioprio.get(&7001), Some(&(-6, 16384)));

    // 2. Inject partial restore failure (nice restored to 0, ioprio_set fails leaving 16384)
    let mut fail_ops = PartialFailNiceIoOps {
        inner: &mut ops,
        fail_next_set: true,
    };
    let mut ctx_thermal = MacroReconcileContext {
        disable_all_tweaks: false,
        tier: ActivationTier::Controlled,
        error_safe_mode: false,
        active_system_profile: SystemProfileMode::Gaming,
        thermal_limited: true,
        active_game: Some((&game, 4242)),
        tier1_tids: vec![(7001, 0, 50, 51)],
        macro_cfg: &macro_cfg,
        macro_caps: &mut macro_caps,
    };
    let errs2 = orch.reconcile(&mut jm, &mut fail_ops, &mut ctx_thermal);
    assert_eq!(errs2.len(), 1);
    let ent = jm.journal.entries.get("thread_prio:7001").unwrap();
    assert_eq!(ent.ownership_state, OwnershipState::RestorePending);
    assert_eq!(ent.last_live_value.as_deref(), Some("0:16384"));

    // 3. Subsequent non-thermal tick retries restore cleanly and NEVER marks ExternalOverride
    macro_cfg.enable_thread_priority = true;
    let mut ctx_recover = MacroReconcileContext {
        disable_all_tweaks: false,
        tier: ActivationTier::Controlled,
        error_safe_mode: false,
        active_system_profile: SystemProfileMode::Gaming,
        thermal_limited: false,
        active_game: Some((&game, 4242)),
        tier1_tids: vec![(7001, 0, 50, 51)],
        macro_cfg: &macro_cfg,
        macro_caps: &mut macro_caps,
    };
    let errs3 = orch.reconcile(&mut jm, &mut fail_ops, &mut ctx_recover);
    assert!(errs3.is_empty(), "retry errs: {:?}", errs3);
    assert_eq!(
        jm.journal
            .entries
            .get("thread_prio:7001")
            .unwrap()
            .ownership_state,
        OwnershipState::Restored
    );
    let _ = std::fs::remove_dir_all(&dir);

    struct PartialFailNiceIoOps<'a> {
        inner: &'a mut MockMacroOps,
        fail_next_set: bool,
    }
    impl<'a> garnet_fas::macro_orch::MacroOps for PartialFailNiceIoOps<'a> {
        fn read_sysfs(&mut self, path: &str) -> Result<String, String> {
            self.inner.read_sysfs(path)
        }
        fn write_sysfs(&mut self, path: &str, value: &str) -> Result<(), String> {
            self.inner.write_sysfs(path, value)
        }
        fn read_setting(&mut self, ns_key: &str) -> Result<String, String> {
            self.inner.read_setting(ns_key)
        }
        fn write_setting(&mut self, ns_key: &str, value: &str) -> Result<(), String> {
            self.inner.write_setting(ns_key, value)
        }
        fn read_prop(&mut self, key: &str) -> Result<Option<String>, String> {
            self.inner.read_prop(key)
        }
        fn write_prop(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
            self.inner.write_prop(key, value)
        }
        fn gm_list(&mut self, pkg: &str) -> Result<(String, String), String> {
            self.inner.gm_list(pkg)
        }
        fn gm_exec(&mut self, args: &[String]) -> Result<(), String> {
            self.inner.gm_exec(args)
        }
        fn gm_restore(
            &mut self,
            pkg: &str,
            snap: &garnet_fas::macro_orch::per_app::GameModeConfigSnapshot,
        ) -> Result<(), String> {
            self.inner.gm_restore(pkg, snap)
        }
        fn get_nice_ioprio(&mut self, tid: i32) -> Result<(i32, i32), String> {
            self.inner.get_nice_ioprio(tid)
        }
        fn set_nice_ioprio(&mut self, tid: i32, nice: i32, ioprio: i32) -> Result<(), String> {
            if self.fail_next_set {
                self.fail_next_set = false;
                // Simulate nice restored before ioprio_set EINVAL
                self.inner.nice_ioprio.insert(tid, (nice, 16384));
                return Err("ioprio_set EINVAL".to_string());
            }
            self.inner.set_nice_ioprio(tid, nice, ioprio)
        }
        fn verify_thread_ticks(&mut self, pid: u32, tid: i32, pt: u64, tt: u64) -> bool {
            self.inner.verify_thread_ticks(pid, tid, pt, tt)
        }
    }
}

#[test]
fn test_v322_stage1_single_daemon_lifetime_ephemeral_thread_and_reused_tid() {
    use garnet_fas::journal::{
        JournalEntry, JournalKind, JournalManager, OwnershipState, ThreadIdentity,
    };
    use garnet_fas::macro_orch::containment::restore_tier1_priority_checked_with_ops;

    let (dir, mut jm1) = make_temp_journal("s1_instance_lifetime");
    let jpath = jm1.path().to_path_buf();
    let boot = "same-boot-id";
    jm1.journal.boot_id = boot.to_string();

    // Seed old ephemeral thread, persistent setting, and gamemanager entry
    jm1.journal.entries.insert(
        "thread_prio:888".to_string(),
        JournalEntry {
            target: "thread_prio:888".to_string(),
            kind: JournalKind::EphemeralThread,
            boot_id: boot.to_string(),
            daemon_instance_id: Some("old-instance-1".to_string()),
            original_value: "0:4".to_string(),
            confirmed_value: Some("-6:16384".to_string()),
            last_live_value: None,
            pending_write: None,
            ownership_state: OwnershipState::Owned,
            thread_identity: Some(ThreadIdentity {
                pid: 100,
                tid: 888,
                proc_start_ticks: 10,
                tid_start_ticks: 11,
            }),
            paired: None,
            gamemanager: None,
        },
    );
    jm1.journal.entries.insert(
        "thread_prio:889".to_string(),
        JournalEntry {
            target: "thread_prio:889".to_string(),
            kind: JournalKind::EphemeralThread,
            boot_id: "prior-boot-id".to_string(),
            daemon_instance_id: None,
            original_value: "0:0".to_string(),
            confirmed_value: Some("-6:16384".to_string()),
            last_live_value: None,
            pending_write: None,
            ownership_state: OwnershipState::Owned,
            thread_identity: Some(ThreadIdentity {
                pid: 101,
                tid: 889,
                proc_start_ticks: 10,
                tid_start_ticks: 12,
            }),
            paired: None,
            gamemanager: None,
        },
    );
    jm1.journal.entries.insert(
        "global:zen_mode".to_string(),
        JournalEntry {
            target: "global:zen_mode".to_string(),
            kind: JournalKind::PersistentAndroidSetting,
            boot_id: "prior-boot-id".to_string(),
            daemon_instance_id: None,
            original_value: "0".to_string(),
            confirmed_value: Some("1".to_string()),
            last_live_value: None,
            pending_write: None,
            ownership_state: OwnershipState::Owned,
            thread_identity: None,
            paired: None,
            gamemanager: None,
        },
    );
    jm1.journal.entries.insert(
        "gamemanager:com.mobile.legends".to_string(),
        JournalEntry {
            target: "gamemanager:com.mobile.legends".to_string(),
            kind: JournalKind::PersistentAndroidSetting,
            boot_id: "prior-boot-id".to_string(),
            daemon_instance_id: None,
            original_value: "{\"active_mode\":\"standard\",\"mode_configs\":[]}".to_string(),
            confirmed_value: Some("downscale:0.90".to_string()),
            last_live_value: None,
            pending_write: None,
            ownership_state: OwnershipState::Owned,
            thread_identity: None,
            paired: None,
            gamemanager: None,
        },
    );
    jm1.save().unwrap();

    // Same-boot, different-daemon_instance_id restart retires BOTH ephemeral threads
    // while preserving persistent and gamemanager entries and performing zero writes.
    let mut jm2 = JournalManager::open_with_instance_id(&jpath, boot, "new-instance-2").unwrap();
    assert_eq!(jm2.retired_ephemeral_threads, 2);
    assert!(!jm2.journal.entries.contains_key("thread_prio:888"));
    assert!(!jm2.journal.entries.contains_key("thread_prio:889"));
    assert!(jm2.journal.entries.contains_key("global:zen_mode"));
    assert!(jm2
        .journal
        .entries
        .contains_key("gamemanager:com.mobile.legends"));

    // Reused-TID mismatch skips writes safely and retires the stale entry.
    let snap = garnet_fas::macro_orch::containment::ThreadPrioritySnapshot {
        pid: 200,
        tid: 900,
        proc_start_ticks: 50,
        tid_start_ticks: 51,
        orig_nice: 0,
        orig_ioprio: 4,
    };
    let mut writes = 0usize;
    jm2.journal.entries.insert(
        "thread_prio:900".to_string(),
        JournalEntry {
            target: "thread_prio:900".to_string(),
            kind: JournalKind::EphemeralThread,
            boot_id: boot.to_string(),
            daemon_instance_id: Some("new-instance-2".to_string()),
            original_value: "0:4".to_string(),
            confirmed_value: Some("-6:16384".to_string()),
            last_live_value: None,
            pending_write: None,
            ownership_state: OwnershipState::Owned,
            thread_identity: Some(ThreadIdentity {
                pid: 200,
                tid: 900,
                proc_start_ticks: 50,
                tid_start_ticks: 51,
            }),
            paired: None,
            gamemanager: None,
        },
    );
    let ok = restore_tier1_priority_checked_with_ops(
        &mut jm2,
        &snap,
        |_, _, _, _| false,
        |_| Ok((0, 0)),
        |_, _, _| {
            writes += 1;
            Ok(())
        },
    )
    .unwrap();
    assert!(!ok);
    assert_eq!(writes, 0);
    assert!(!jm2.journal.entries.contains_key("thread_prio:900"));

    let _ = std::fs::remove_dir_all(&dir);
}

fn gm_test_game(pkg: &str, downscale: Option<f32>) -> garnet_fas::config::GameProfileEntry {
    garnet_fas::config::GameProfileEntry {
        package: pkg.to_string(),
        display_name: pkg.to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: String::new(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: garnet_fas::types::GlDriverMode::Default,
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: downscale,
    }
}

struct StatefulGmOps {
    modes_out: String,
    configs_out: String,
    list_calls: usize,
    exec_calls: Vec<Vec<String>>,
    fail_list: bool,
    fail_exec: bool,
}

impl StatefulGmOps {
    fn new(modes: &str, cfgs: &str) -> Self {
        Self {
            modes_out: modes.to_string(),
            configs_out: cfgs.to_string(),
            list_calls: 0,
            exec_calls: Vec::new(),
            fail_list: false,
            fail_exec: false,
        }
    }
}

impl garnet_fas::macro_orch::MacroOps for StatefulGmOps {
    fn read_sysfs(&mut self, _: &str) -> Result<String, String> {
        Err("unused".to_string())
    }
    fn write_sysfs(&mut self, _: &str, _: &str) -> Result<(), String> {
        Err("unused".to_string())
    }
    fn read_setting(&mut self, _: &str) -> Result<String, String> {
        Ok("0".to_string())
    }
    fn write_setting(&mut self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn read_prop(&mut self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn write_prop(&mut self, _: &str, _: Option<&str>) -> Result<(), String> {
        Ok(())
    }
    fn gm_list(&mut self, _: &str) -> Result<(String, String), String> {
        self.list_calls += 1;
        if self.fail_list {
            return Err("cmd game unavailable".to_string());
        }
        Ok((self.modes_out.clone(), self.configs_out.clone()))
    }
    fn gm_exec(&mut self, args: &[String]) -> Result<(), String> {
        if self.fail_exec {
            return Err("cmd game failed".to_string());
        }
        self.exec_calls.push(args.to_vec());
        if args.get(1).map(String::as_str) == Some("set") {
            let ds = args
                .windows(2)
                .find(|w| w[0] == "--downscale")
                .map(|w| w[1].clone())
                .unwrap_or_default();
            self.modes_out =
                "com.mobile.legends current mode: custom, available game modes: [standard,custom]\n"
                    .to_string();
            if ds == "disable" {
                self.configs_out =
                    "com.mobile.legends interventions: \n No intervention found\n".to_string();
            } else {
                self.configs_out = format!(
                    "com.mobile.legends interventions: \n[Name:com.mobile.legends Modes: {{4=[Game Mode:4,Scaling:{},Use Angle:false,Fps:-1,Loading Boost Duration:-1]}}]\n",
                    ds
                );
            }
        } else if args.get(1).map(String::as_str) == Some("reset") {
            self.modes_out =
                "com.mobile.legends current mode: standard, available game modes: [standard,custom]\n"
                    .to_string();
            self.configs_out =
                "com.mobile.legends interventions: \n No intervention found\n".to_string();
        }
        Ok(())
    }
    fn gm_restore(
        &mut self,
        _: &str,
        _: &garnet_fas::macro_orch::per_app::GameModeConfigSnapshot,
    ) -> Result<(), String> {
        panic!("direct gm_restore() bypass must never be called!");
    }
    fn get_nice_ioprio(&mut self, _: i32) -> Result<(i32, i32), String> {
        Err("unused".to_string())
    }
    fn set_nice_ioprio(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> {
        Err("unused".to_string())
    }
    fn verify_thread_ticks(&mut self, _: u32, _: i32, _: u64, _: u64) -> bool {
        false
    }
}

#[test]
fn test_v322_stage2_gamemanager_restart_and_no_double_restore() {
    use garnet_fas::config::MacroConfig;
    use garnet_fas::journal::OwnershipState;
    use garnet_fas::macro_orch::{MacroOrchestrator, MacroReconcileContext};
    use garnet_fas::types::{ActivationTier, MacroCapabilities, SystemProfileMode};

    let (dir, mut jm) = make_temp_journal("s2_gm_restart");
    let mut ops = StatefulGmOps::new(
        "com.mobile.legends current mode: standard, available game modes: [standard,custom]\n",
        "com.mobile.legends interventions: \n No intervention found\n",
    );
    let game = gm_test_game("com.mobile.legends", Some(0.85));
    let macro_cfg = MacroConfig::default();
    let mut caps = MacroCapabilities {
        gamemanager_downscale_available: true,
        ..Default::default()
    };

    let mut orch1 = MacroOrchestrator::new();
    let mut ctx = MacroReconcileContext {
        disable_all_tweaks: false,
        tier: ActivationTier::Controlled,
        error_safe_mode: false,
        active_system_profile: SystemProfileMode::Gaming,
        thermal_limited: false,
        active_game: Some((&game, 1000)),
        tier1_tids: vec![],
        macro_cfg: &macro_cfg,
        macro_caps: &mut caps,
    };
    let e1 = orch1.reconcile(&mut jm, &mut ops, &mut ctx);
    assert!(e1.is_empty(), "apply errs: {:?}", e1);
    assert_eq!(
        jm.entry_ownership_state("gamemanager:com.mobile.legends"),
        Some(OwnershipState::Owned)
    );

    // restore_all_with_ops goes through journal (NOT direct gm_restore) and marks Restored
    let r_errs = orch1.restore_all_with_ops(&mut jm, &mut ops);
    assert!(r_errs.is_empty(), "restore errs: {:?}", r_errs);
    assert_eq!(
        jm.entry_ownership_state("gamemanager:com.mobile.legends"),
        Some(OwnershipState::Restored)
    );
    assert_eq!(ops.exec_calls.len(), 2); // set + reset

    // Restart: new MacroOrchestrator on same journal re-applies cleanly with ZERO false ExternalOverride
    let mut orch2 = MacroOrchestrator::new();
    let startup_errs = orch2.reconcile_persistent_on_startup(&mut jm, &mut ops);
    assert!(startup_errs.is_empty());
    let mut ctx2 = MacroReconcileContext {
        disable_all_tweaks: false,
        tier: ActivationTier::Controlled,
        error_safe_mode: false,
        active_system_profile: SystemProfileMode::Gaming,
        thermal_limited: false,
        active_game: Some((&game, 1001)),
        tier1_tids: vec![],
        macro_cfg: &macro_cfg,
        macro_caps: &mut caps,
    };
    let e2 = orch2.reconcile(&mut jm, &mut ops, &mut ctx2);
    assert!(e2.is_empty(), "restart errs: {:?}", e2);
    assert_eq!(
        jm.entry_ownership_state("gamemanager:com.mobile.legends"),
        Some(OwnershipState::Owned)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_v322_stage2_v3_to_v4_migration_backup_and_four_branches() {
    use garnet_fas::journal::{
        JournalManager, OwnershipState, JOURNAL_SCHEMA_VERSION, JOURNAL_V3_BACKUP_FILENAME,
    };

    let dir = std::env::temp_dir().join(format!(
        "garnet_fas_s2_mig_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let jpath = dir.join("recovery_journal.json");

    let v3_raw = serde_json::json!({
        "schema_version": 3,
        "boot_id": "old-boot",
        "next_generation": 5,
        "error_safe_mode": false,
        "error_safe_reason": null,
        "entries": {
            "gamemanager:com.mobile.legends": {
                "target": "gamemanager:com.mobile.legends",
                "kind": "persistent_android_setting",
                "boot_id": "old-boot",
                "original_value": "{\"active_mode\":\"standard\",\"mode_configs\":[]}",
                "confirmed_value": "downscale:0.90",
                "pending_write": null,
                "ownership_state": "owned",
                "thread_identity": null,
                "paired": null
            }
        }
    });
    std::fs::write(&jpath, serde_json::to_vec_pretty(&v3_raw).unwrap()).unwrap();

    // Load triggers backup + atomic migration v3 -> v4
    let jm = JournalManager::open(&jpath).unwrap();
    assert_eq!(jm.journal.schema_version, JOURNAL_SCHEMA_VERSION);
    let bak = dir.join(JOURNAL_V3_BACKUP_FILENAME);
    assert!(bak.exists(), "v3 backup must be preserved");
    let bak_val: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&bak).unwrap()).unwrap();
    assert_eq!(bak_val["schema_version"], 3);
    let gm_state = jm
        .gamemanager_state("gamemanager:com.mobile.legends")
        .expect("typed GameManager state migrated");
    assert_eq!(gm_state.requested_ratio_hundredths, 90);
    assert_eq!(gm_state.applied.active_mode, "custom");

    // Branch 1: matches original -> Restored (zero exec writes)
    {
        let mut jm1 = JournalManager::open(&jpath).unwrap();
        let mut execs = 0usize;
        let ok = jm1
            .restore_gamemanager_entry_with_ops(
                "gamemanager:com.mobile.legends",
                |_| {
                    Ok((
                        "com.mobile.legends current mode: standard, available game modes: [standard,custom]".to_string(),
                        "No intervention found".to_string(),
                    ))
                },
                |_| {
                    execs += 1;
                    Ok(())
                },
            )
            .unwrap();
        assert!(ok);
        assert_eq!(execs, 0);
        assert_eq!(
            jm1.entry_ownership_state("gamemanager:com.mobile.legends"),
            Some(OwnershipState::Restored)
        );
    }

    // Branch 2: matches applied -> restores original
    {
        std::fs::write(&jpath, serde_json::to_vec_pretty(&v3_raw).unwrap()).unwrap();
        let mut jm2 = JournalManager::open(&jpath).unwrap();
        let ops_cell = std::cell::RefCell::new(StatefulGmOps::new(
            "com.mobile.legends current mode: custom, available game modes: [standard,custom]",
            "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:false,Fps:-1,Loading Boost Duration:-1]}]",
        ));
        let ok = jm2
            .restore_gamemanager_entry_with_ops(
                "gamemanager:com.mobile.legends",
                |p| garnet_fas::macro_orch::MacroOps::gm_list(&mut *ops_cell.borrow_mut(), p),
                |a| garnet_fas::macro_orch::MacroOps::gm_exec(&mut *ops_cell.borrow_mut(), a),
            )
            .unwrap();
        assert!(ok);
        assert_eq!(ops_cell.borrow().exec_calls.len(), 1);
        assert_eq!(
            jm2.entry_ownership_state("gamemanager:com.mobile.legends"),
            Some(OwnershipState::Restored)
        );
    }

    // Branch 3: external change -> ExternalOverride (zero writes)
    {
        std::fs::write(&jpath, serde_json::to_vec_pretty(&v3_raw).unwrap()).unwrap();
        let mut jm3 = JournalManager::open(&jpath).unwrap();
        let mut execs = 0usize;
        let ok = jm3
            .restore_gamemanager_entry_with_ops(
                "gamemanager:com.mobile.legends",
                |_| {
                    Ok((
                        "com.mobile.legends current mode: custom, available game modes: [standard,custom]".to_string(),
                        "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.75,Use Angle:false,Fps:60,Loading Boost Duration:-1]}]".to_string(),
                    ))
                },
                |_| {
                    execs += 1;
                    Ok(())
                },
            )
            .unwrap();
        assert!(!ok);
        assert_eq!(execs, 0);
        assert_eq!(
            jm3.entry_ownership_state("gamemanager:com.mobile.legends"),
            Some(OwnershipState::ExternalOverride)
        );
    }

    // Branch 4: unreadable -> Unresolved (NOT ExternalOverride)
    {
        std::fs::write(&jpath, serde_json::to_vec_pretty(&v3_raw).unwrap()).unwrap();
        let mut jm4 = JournalManager::open(&jpath).unwrap();
        let err = jm4.restore_gamemanager_entry_with_ops(
            "gamemanager:com.mobile.legends",
            |_| Ok(("garbled garbage".to_string(), "".to_string())),
            |_| Ok(()),
        );
        assert!(err.is_err());
        assert_eq!(
            jm4.entry_ownership_state("gamemanager:com.mobile.legends"),
            Some(OwnershipState::Unresolved)
        );
    }

    // Future schema version 99 refuses to load without mutating file
    let v99 = dir.join("future_journal.json");
    let v99_bytes = br#"{"schema_version":99,"boot_id":"b","entries":{}}"#;
    std::fs::write(&v99, v99_bytes).unwrap();
    assert!(JournalManager::open(&v99).is_err());
    assert_eq!(std::fs::read(&v99).unwrap(), v99_bytes);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_v322_stage2_external_override_suppression_unresolved_backoff_and_restore_backup() {
    use garnet_fas::config::MacroConfig;
    use garnet_fas::journal::{JournalEntry, JournalKind, OwnershipState};
    use garnet_fas::macro_orch::{MacroOrchestrator, MacroReconcileContext};
    use garnet_fas::types::{ActivationTier, MacroCapabilities, SystemProfileMode};

    // G-3: Genuine ExternalOverride -> zero gm_list calls on subsequent ticks, single transition WARN
    let (dir, mut jm) = make_temp_journal("s2_g3_suppress");
    let mut ops = StatefulGmOps::new(
        "com.mobile.legends current mode: standard, available game modes: [standard,custom]",
        "No intervention found",
    );
    let game = gm_test_game("com.mobile.legends", Some(0.85));
    let macro_cfg = MacroConfig::default();
    let mut caps = MacroCapabilities {
        gamemanager_downscale_available: true,
        ..Default::default()
    };
    let mut orch = MacroOrchestrator::new();
    let mut ctx = MacroReconcileContext {
        disable_all_tweaks: false,
        tier: ActivationTier::Controlled,
        error_safe_mode: false,
        active_system_profile: SystemProfileMode::Gaming,
        thermal_limited: false,
        active_game: Some((&game, 1000)),
        tier1_tids: vec![],
        macro_cfg: &macro_cfg,
        macro_caps: &mut caps,
    };
    assert!(orch.reconcile(&mut jm, &mut ops, &mut ctx).is_empty());

    // Simulate external change + fresh restart
    ops.modes_out =
        "com.mobile.legends current mode: custom, available game modes: [standard,custom]"
            .to_string();
    ops.configs_out =
        "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.7,Use Angle:false,Fps:60,Loading Boost Duration:-1]}]"
            .to_string();
    ops.list_calls = 0;

    let mut orch_re = MacroOrchestrator::new();
    let s_errs = orch_re.reconcile_persistent_on_startup(&mut jm, &mut ops);
    assert_eq!(s_errs.len(), 1); // single transition WARN
    assert!(s_errs[0].contains("ExternalOverride"));
    let calls_after_detect = ops.list_calls;

    for _ in 0..5 {
        let mut ctx_n = MacroReconcileContext {
            disable_all_tweaks: false,
            tier: ActivationTier::Controlled,
            error_safe_mode: false,
            active_system_profile: SystemProfileMode::Gaming,
            thermal_limited: false,
            active_game: Some((&game, 1001)),
            tier1_tids: vec![],
            macro_cfg: &macro_cfg,
            macro_caps: &mut caps,
        };
        let en = orch_re.reconcile(&mut jm, &mut ops, &mut ctx_n);
        assert!(en.is_empty(), "must not spam WARN per tick: {:?}", en);
    }
    assert_eq!(
        ops.list_calls, calls_after_detect,
        "must make zero gm_list calls after ExternalOverride"
    );

    // Bounded backoff for Unresolved GameManager state
    let (dir_u, mut jm_u) = make_temp_journal("s2_unresolved_backoff");
    let mut ops_u = StatefulGmOps::new("", "");
    ops_u.fail_list = true;
    let mut orch_u = MacroOrchestrator::new();
    for _ in 0..20 {
        let mut ctx_u = MacroReconcileContext {
            disable_all_tweaks: false,
            tier: ActivationTier::Controlled,
            error_safe_mode: false,
            active_system_profile: SystemProfileMode::Gaming,
            thermal_limited: false,
            active_game: Some((&game, 1002)),
            tier1_tids: vec![],
            macro_cfg: &macro_cfg,
            macro_caps: &mut caps,
        };
        let _ = orch_u.reconcile(&mut jm_u, &mut ops_u, &mut ctx_u);
    }
    assert!(
        ops_u.list_calls <= 5,
        "Unresolved backoff must cap gm_list retries: got {}",
        ops_u.list_calls
    );

    // G-4: recover_all_with_ops restores GameManager + non-GameManager entry cleanly without __GAMEMANAGER_SNAP__
    let (dir_r, mut jm_r) = make_temp_journal("s2_g4_recover");
    let orig = garnet_fas::macro_orch::per_app::GameModeConfigSnapshot {
        active_mode: "standard".to_string(),
        mode_configs: vec![],
    };
    let applied = orig.with_downscale_applied(0.85);
    jm_r.journal.entries.insert(
        "gamemanager:com.mobile.legends".to_string(),
        JournalEntry {
            target: "gamemanager:com.mobile.legends".to_string(),
            kind: JournalKind::PersistentAndroidSetting,
            boot_id: "b1".to_string(),
            daemon_instance_id: None,
            original_value: serde_json::to_string(&orig).unwrap(),
            confirmed_value: Some("downscale:0.85".to_string()),
            last_live_value: None,
            pending_write: None,
            ownership_state: OwnershipState::Owned,
            thread_identity: None,
            paired: None,
            gamemanager: Some(garnet_fas::journal::GameManagerJournalState {
                original: orig.clone(),
                applied: applied.clone(),
                requested_ratio_hundredths: 85,
            }),
        },
    );
    jm_r.journal.entries.insert(
        "/sys/devices/system/cpu/cpufreq/policy4/walt/up_rate_limit_us".to_string(),
        JournalEntry {
            target: "/sys/devices/system/cpu/cpufreq/policy4/walt/up_rate_limit_us".to_string(),
            kind: JournalKind::EphemeralSysfs,
            boot_id: "b1".to_string(),
            daemon_instance_id: None,
            original_value: "2000".to_string(),
            confirmed_value: Some("500".to_string()),
            last_live_value: None,
            pending_write: None,
            ownership_state: OwnershipState::Owned,
            thread_identity: None,
            paired: None,
            gamemanager: None,
        },
    );
    let mut writes: Vec<(String, String)> = Vec::new();
    let rep = jm_r.recover_all_with_ops(
        "b1",
        |_, t| {
            if t.starts_with("gamemanager:") {
                Ok(serde_json::to_string(&applied).unwrap())
            } else {
                Ok("500".to_string())
            }
        },
        |_, t, v| {
            assert_ne!(v, "__GAMEMANAGER_SNAP__");
            writes.push((t.to_string(), v.to_string()));
            Ok(())
        },
        |_| true,
    );
    assert!(rep.is_ok(), "recover errs: {:?}", rep.errors);
    assert_eq!(rep.restored, 2);
    assert_eq!(
        jm_r.entry_ownership_state("gamemanager:com.mobile.legends"),
        Some(OwnershipState::Restored)
    );
    assert_eq!(
        jm_r.entry_ownership_state("/sys/devices/system/cpu/cpufreq/policy4/walt/up_rate_limit_us"),
        Some(OwnershipState::Restored)
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir_u);
    let _ = std::fs::remove_dir_all(&dir_r);
}

#[test]
fn test_v322_stage3_apply_and_restore_decision_tables() {
    use garnet_fas::journal::{
        classify_apply_readback, classify_restore_readback, ApplyReadbackOutcome,
        RestoreReadbackOutcome,
    };

    // Generic Apply decision table (all 4 branches)
    assert_eq!(
        classify_apply_readback(Ok("0"), "0", "1", &[]),
        ApplyReadbackOutcome::RevertedToOriginal
    );
    assert_eq!(
        classify_apply_readback(Ok("1"), "0", "1", &[]),
        ApplyReadbackOutcome::ConfirmedApplied
    );
    assert_eq!(
        classify_apply_readback(Ok("2"), "0", "1", &[]),
        ApplyReadbackOutcome::ExternalOverride
    );
    assert_eq!(
        classify_apply_readback(Err("read failed"), "0", "1", &[]),
        ApplyReadbackOutcome::Unresolved
    );
    // Recorded apply intermediate stays Unresolved (not ExternalOverride)
    assert_eq!(
        classify_apply_readback(Ok("partial"), "orig", "done", &["partial"]),
        ApplyReadbackOutcome::Unresolved
    );

    // Generic Restore decision table (all branches including recorded partial-restore intermediate)
    assert_eq!(
        classify_restore_readback(Ok("0"), "0", Some("1"), &[]),
        RestoreReadbackOutcome::RestoredToOriginal
    );
    assert_eq!(
        classify_restore_readback(Ok("1"), "0", Some("1"), &[]),
        RestoreReadbackOutcome::RestorePending
    );
    assert_eq!(
        classify_restore_readback(Ok("60||120"), "60||60", Some("120||120"), &["60||120"]),
        RestoreReadbackOutcome::RestorePending
    );
    assert_eq!(
        classify_restore_readback(Ok("90||90"), "60||60", Some("120||120"), &["60||120"]),
        RestoreReadbackOutcome::ExternalOverride
    );
    assert_eq!(
        classify_restore_readback(Err("io error"), "0", Some("1"), &[]),
        RestoreReadbackOutcome::Unresolved
    );
}

#[test]
fn test_v322_stage3_dnd_set_dnd_args_precondition_and_restore_table() {
    use garnet_fas::config::MacroConfig;
    use garnet_fas::journal::OwnershipState;
    use garnet_fas::macro_orch::per_app::{apply_dnd_during_game_with_ops, build_dnd_set_args};
    use garnet_fas::macro_orch::{MacroOrchestrator, MacroReconcileContext};
    use garnet_fas::types::{ActivationTier, MacroCapabilities, SystemProfileMode};

    assert_eq!(
        build_dnd_set_args("1").unwrap(),
        vec!["notification", "set_dnd", "priority"]
    );
    assert_eq!(
        build_dnd_set_args("0").unwrap(),
        vec!["notification", "set_dnd", "off"]
    );
    assert!(build_dnd_set_args("2").is_err());

    // 1. Happy path: 0 -> priority (1) -> off (0) -> Restored, active_dnd cleared
    {
        let (dir, mut jm) = make_temp_journal("s3_dnd_happy");
        let mut ops = MockMacroOps::default();
        ops.settings
            .insert("global:zen_mode".to_string(), "0".to_string());
        let mut orch = MacroOrchestrator::new();
        let mut game = gm_test_game("com.example.dnd", None);
        game.dnd_during_game = true;
        let macro_cfg = MacroConfig::default();
        let mut caps = MacroCapabilities::default();
        let mut ctx = MacroReconcileContext {
            disable_all_tweaks: false,
            tier: ActivationTier::Controlled,
            error_safe_mode: false,
            active_system_profile: SystemProfileMode::Gaming,
            thermal_limited: false,
            active_game: Some((&game, 1000)),
            tier1_tids: vec![],
            macro_cfg: &macro_cfg,
            macro_caps: &mut caps,
        };
        assert!(orch.reconcile(&mut jm, &mut ops, &mut ctx).is_empty());
        assert_eq!(
            ops.settings.get("global:zen_mode").map(String::as_str),
            Some("1")
        );
        assert!(orch.active_macro_labels().iter().any(|l| l == "dnd"));

        let r_errs = orch.restore_all_with_ops(&mut jm, &mut ops);
        assert!(r_errs.is_empty());
        assert_eq!(
            ops.settings.get("global:zen_mode").map(String::as_str),
            Some("0")
        );
        assert_eq!(
            jm.entry_ownership_state("global:zen_mode"),
            Some(OwnershipState::Restored)
        );
        assert!(!orch.active_macro_labels().iter().any(|l| l == "dnd"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 2. Non-zero initial state (2 / 3) is strict no-op (zero writes)
    for initial in ["2", "3"] {
        let (dir, mut jm) = make_temp_journal(&format!("s3_dnd_noop_{}", initial));
        let mut writes = 0usize;
        let applied = apply_dnd_during_game_with_ops(
            &mut jm,
            || Ok(initial.to_string()),
            |_| {
                writes += 1;
                Ok(())
            },
        )
        .unwrap();
        assert!(!applied);
        assert_eq!(writes, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 3. Apply read-back mismatch (stays "0") -> Restored/abort with ZERO dangling pending_write
    {
        let (dir, mut jm) = make_temp_journal("s3_dnd_apply_mismatch");
        let res = apply_dnd_during_game_with_ops(
            &mut jm,
            || Ok("0".to_string()),
            |_| Ok(()), // ROM silently ignores write
        );
        assert!(res.is_err());
        let ent = jm.journal.entries.get("global:zen_mode").unwrap();
        assert_eq!(ent.ownership_state, OwnershipState::Restored);
        assert!(ent.pending_write.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 4. Restore when live is already "0" -> ZERO writes, Restored (NOT ExternalOverride), active_dnd=false
    {
        let (dir, mut jm) = make_temp_journal("s3_dnd_restore_already0");
        let mut ops = MockMacroOps::default();
        ops.settings
            .insert("global:zen_mode".to_string(), "0".to_string());
        let mut orch = MacroOrchestrator::new();
        let mut game = gm_test_game("com.example.dnd", None);
        game.dnd_during_game = true;
        let macro_cfg = MacroConfig::default();
        let mut caps = MacroCapabilities::default();
        let mut ctx = MacroReconcileContext {
            disable_all_tweaks: false,
            tier: ActivationTier::Controlled,
            error_safe_mode: false,
            active_system_profile: SystemProfileMode::Gaming,
            thermal_limited: false,
            active_game: Some((&game, 1000)),
            tier1_tids: vec![],
            macro_cfg: &macro_cfg,
            macro_caps: &mut caps,
        };
        assert!(orch.reconcile(&mut jm, &mut ops, &mut ctx).is_empty());
        ops.settings
            .insert("global:zen_mode".to_string(), "0".to_string());
        let before = ops.write_count;
        assert!(orch.restore_all_with_ops(&mut jm, &mut ops).is_empty());
        assert_eq!(ops.write_count, before);
        assert_eq!(
            jm.entry_ownership_state("global:zen_mode"),
            Some(OwnershipState::Restored)
        );
        assert!(!orch.active_macro_labels().iter().any(|l| l == "dnd"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 5. Restore when live is "2" or "3" -> ZERO writes, ExternalOverride, active_dnd=false
    for ext in ["2", "3"] {
        let (dir, mut jm) = make_temp_journal(&format!("s3_dnd_ext_{}", ext));
        let mut ops = MockMacroOps::default();
        ops.settings
            .insert("global:zen_mode".to_string(), "0".to_string());
        let mut orch = MacroOrchestrator::new();
        let mut game = gm_test_game("com.example.dnd", None);
        game.dnd_during_game = true;
        let macro_cfg = MacroConfig::default();
        let mut caps = MacroCapabilities::default();
        let mut ctx = MacroReconcileContext {
            disable_all_tweaks: false,
            tier: ActivationTier::Controlled,
            error_safe_mode: false,
            active_system_profile: SystemProfileMode::Gaming,
            thermal_limited: false,
            active_game: Some((&game, 1000)),
            tier1_tids: vec![],
            macro_cfg: &macro_cfg,
            macro_caps: &mut caps,
        };
        assert!(orch.reconcile(&mut jm, &mut ops, &mut ctx).is_empty());
        ops.settings
            .insert("global:zen_mode".to_string(), ext.to_string());
        let before = ops.write_count;
        assert!(orch.restore_all_with_ops(&mut jm, &mut ops).is_empty());
        assert_eq!(ops.write_count, before);
        assert_eq!(
            jm.entry_ownership_state("global:zen_mode"),
            Some(OwnershipState::ExternalOverride)
        );
        assert!(!orch.active_macro_labels().iter().any(|l| l == "dnd"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 6. Failed set_dnd off leaving live "1" -> RestorePending + active_dnd retained;
    //    unreadable -> Unresolved + active_dnd retained.
    {
        struct FailDndOps {
            mode: u8, // 0 = fail write leaving "1", 1 = fail read
        }
        impl garnet_fas::macro_orch::MacroOps for FailDndOps {
            fn read_sysfs(&mut self, _: &str) -> Result<String, String> {
                Err("unused".to_string())
            }
            fn write_sysfs(&mut self, _: &str, _: &str) -> Result<(), String> {
                Err("unused".to_string())
            }
            fn read_setting(&mut self, _: &str) -> Result<String, String> {
                if self.mode == 1 {
                    Err("settings unreadable".to_string())
                } else {
                    Ok("1".to_string())
                }
            }
            fn write_setting(&mut self, _: &str, _: &str) -> Result<(), String> {
                Err("cmd notification set_dnd off failed".to_string())
            }
            fn read_prop(&mut self, _: &str) -> Result<Option<String>, String> {
                Ok(None)
            }
            fn write_prop(&mut self, _: &str, _: Option<&str>) -> Result<(), String> {
                Ok(())
            }
            fn gm_list(&mut self, _: &str) -> Result<(String, String), String> {
                Err("unused".to_string())
            }
            fn gm_exec(&mut self, _: &[String]) -> Result<(), String> {
                Err("unused".to_string())
            }
            fn gm_restore(
                &mut self,
                _: &str,
                _: &garnet_fas::macro_orch::per_app::GameModeConfigSnapshot,
            ) -> Result<(), String> {
                Ok(())
            }
            fn get_nice_ioprio(&mut self, _: i32) -> Result<(i32, i32), String> {
                Err("unused".to_string())
            }
            fn set_nice_ioprio(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> {
                Err("unused".to_string())
            }
            fn verify_thread_ticks(&mut self, _: u32, _: i32, _: u64, _: u64) -> bool {
                false
            }
        }

        let (dir, mut jm) = make_temp_journal("s3_dnd_fail_restore");
        let mut ops = MockMacroOps::default();
        ops.settings
            .insert("global:zen_mode".to_string(), "0".to_string());
        let mut orch = MacroOrchestrator::new();
        let mut game = gm_test_game("com.example.dnd", None);
        game.dnd_during_game = true;
        let macro_cfg = MacroConfig::default();
        let mut caps = MacroCapabilities::default();
        let mut ctx = MacroReconcileContext {
            disable_all_tweaks: false,
            tier: ActivationTier::Controlled,
            error_safe_mode: false,
            active_system_profile: SystemProfileMode::Gaming,
            thermal_limited: false,
            active_game: Some((&game, 1000)),
            tier1_tids: vec![],
            macro_cfg: &macro_cfg,
            macro_caps: &mut caps,
        };
        assert!(orch.reconcile(&mut jm, &mut ops, &mut ctx).is_empty());

        let mut fail_write = FailDndOps { mode: 0 };
        let e1 = orch.restore_all_with_ops(&mut jm, &mut fail_write);
        assert!(!e1.is_empty());
        assert_eq!(
            jm.entry_ownership_state("global:zen_mode"),
            Some(OwnershipState::RestorePending)
        );
        assert!(orch.active_macro_labels().iter().any(|l| l == "dnd"));

        let mut fail_read = FailDndOps { mode: 1 };
        let e2 = orch.restore_all_with_ops(&mut jm, &mut fail_read);
        assert!(!e2.is_empty());
        assert_eq!(
            jm.entry_ownership_state("global:zen_mode"),
            Some(OwnershipState::Unresolved)
        );
        assert!(orch.active_macro_labels().iter().any(|l| l == "dnd"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn test_v322_stage4_battery_polarity_deadband_and_ipc_json() {
    use garnet_fas::thermal::monitor::{compute_battery_power, BATTERY_ZERO_CURRENT_DEADBAND_UA};
    use garnet_fas::types::{BatteryPowerDirection, ThermalTelemetry};

    // Negative current (-5.66 A) -> Charging (sign-derived, never from status string)
    let (w_chg_neg, d_chg_neg) =
        compute_battery_power("Charging", Some(-5_660_000), Some(4_200_000));
    assert_eq!(d_chg_neg, BatteryPowerDirection::Charging);
    assert!((w_chg_neg - 23.772).abs() < 0.05);

    // Positive current (+2.0 A) -> Discharging even if status string claims "Charging"
    let (w_chg_pos, d_chg_pos) =
        compute_battery_power("Charging", Some(2_000_000), Some(4_200_000));
    assert_eq!(d_chg_pos, BatteryPowerDirection::Discharging);
    assert!((w_chg_pos - 8.4).abs() < 0.05);

    // Negative current (-1.2 A) -> Charging even if status string claims "Discharging"
    let (w_dis, d_dis) = compute_battery_power("Discharging", Some(-1_200_000), Some(4_000_000));
    assert_eq!(d_dis, BatteryPowerDirection::Charging);
    assert!((w_dis - 4.8).abs() < 0.05);

    // Deadband boundaries: deadband-1, exact deadband, deadband+1
    assert_eq!(
        compute_battery_power(
            "Charging",
            Some(BATTERY_ZERO_CURRENT_DEADBAND_UA - 1),
            Some(4_000_000)
        ),
        (0.0, BatteryPowerDirection::Zero)
    );
    assert_eq!(
        compute_battery_power(
            "Discharging",
            Some(-BATTERY_ZERO_CURRENT_DEADBAND_UA),
            Some(4_000_000)
        ),
        (0.0, BatteryPowerDirection::Zero)
    );
    let (w_above, d_above) = compute_battery_power(
        "Discharging",
        Some(-(BATTERY_ZERO_CURRENT_DEADBAND_UA + 1)),
        Some(4_000_000),
    );
    assert_eq!(d_above, BatteryPowerDirection::Charging);
    assert!(w_above > 0.0 && w_above < 0.1);

    // "Not charging": below deadband -> Zero, above -> sign-derived Discharging
    assert_eq!(
        compute_battery_power("Not charging", Some(5_000), Some(4_000_000)),
        (0.0, BatteryPowerDirection::Zero)
    );
    let (w_nc, d_nc) = compute_battery_power("Not charging", Some(500_000), Some(4_000_000));
    assert_eq!(d_nc, BatteryPowerDirection::Discharging);
    assert!(w_nc > 1.9);

    // "Full": below deadband -> Zero; above deadband -> sign-derived Discharging
    assert_eq!(
        compute_battery_power("Full", Some(2_000), Some(4_300_000)),
        (0.0, BatteryPowerDirection::Zero)
    );
    let (w_full, d_full) = compute_battery_power("Full", Some(300_000), Some(4_300_000));
    assert_eq!(d_full, BatteryPowerDirection::Discharging);
    assert!(w_full > 1.0);

    // Missing current -> Unavailable; valid current with missing voltage -> sign-derived direction, 0.0 W
    assert_eq!(
        compute_battery_power("Discharging", None, Some(4_000_000)),
        (0.0, BatteryPowerDirection::Unavailable)
    );
    assert_eq!(
        compute_battery_power("Charging", Some(-1_000_000), Some(0)),
        (0.0, BatteryPowerDirection::Charging)
    );

    // IPC JSON wire serialization values
    for (dir, wire) in [
        (BatteryPowerDirection::Charging, "charging"),
        (BatteryPowerDirection::Discharging, "discharging"),
        (BatteryPowerDirection::Zero, "zero"),
        (BatteryPowerDirection::Unavailable, "unavailable"),
    ] {
        let t = ThermalTelemetry {
            battery_power_dir: dir,
            ..Default::default()
        };
        let v: serde_json::Value = serde_json::to_value(&t).unwrap();
        assert_eq!(v["battery_power_dir"], wire);
    }
}

#[test]
fn test_v322_stage5_csv_schema_blockers_effective_uclamp_and_zoh() {
    use garnet_fas::config::ThermalConfig;
    use garnet_fas::controller::state_machine::evaluate_thermal_recovery_blockers;
    use garnet_fas::diagnostics::recorder::{
        SessionRecorder, CSV_HEADER_PREFIX_20, CSV_HEADER_V322, MAX_SAMPLE_DT_MS,
    };
    use garnet_fas::types::{
        ActivationTier, ActuationPlan, BatteryPowerDirection, BottleneckClass, BottleneckSignals,
        ControllerState, CpuTelemetry, DaemonSnapshot, FrameMetrics, GpuTelemetry,
        MetricConfidence, OperatingMode, ScreenState, SystemProfileMode,
        ThermalTelemetry,
    };

    // 1. Prefix-20 verbatim compatibility + 18 appended columns (38 total)
    assert!(CSV_HEADER_V322.starts_with(CSV_HEADER_PREFIX_20));
    assert_eq!(CSV_HEADER_PREFIX_20.split(',').count(), 20);
    assert_eq!(CSV_HEADER_V322.split(',').count(), 38);
    assert_eq!(MAX_SAMPLE_DT_MS, 3_000);

    // 2. Shared thermal_recovery_blockers helper parity (each gate independently + combined)
    let tcfg = FasConfig::default().thermal;
    let _ = std::any::type_name::<ThermalConfig>();
    let cool_th = ThermalTelemetry {
        cpu_max_c: tcfg.cpu_critical_temp_c - tcfg.silicon_critical_hysteresis_c,
        gpu_max_c: tcfg.gpu_critical_temp_c - tcfg.silicon_critical_hysteresis_c,
        skin_c: tcfg.skin_critical_temp_c - tcfg.chassis_critical_hysteresis_c,
        battery_c: tcfg.battery_critical_temp_c - tcfg.chassis_critical_hysteresis_c,
        thermal_throttling_active: false,
        sensor_confidence: MetricConfidence::Measured,
        ..Default::default()
    };
    let cool_gpu = GpuTelemetry {
        thermal_pwrlevel: 0,
        ..Default::default()
    };
    assert!(evaluate_thermal_recovery_blockers(&cool_th, &cool_gpu, &tcfg).is_empty());
    assert_eq!(
        evaluate_thermal_recovery_blockers(
            &ThermalTelemetry {
                cpu_max_c: tcfg.cpu_critical_temp_c - tcfg.silicon_critical_hysteresis_c + 0.1,
                ..cool_th.clone()
            },
            &cool_gpu,
            &tcfg
        ),
        vec!["cpu"]
    );
    assert_eq!(
        evaluate_thermal_recovery_blockers(
            &ThermalTelemetry {
                gpu_max_c: tcfg.gpu_critical_temp_c - tcfg.silicon_critical_hysteresis_c + 0.1,
                ..cool_th.clone()
            },
            &cool_gpu,
            &tcfg
        ),
        vec!["gpu"]
    );
    assert_eq!(
        evaluate_thermal_recovery_blockers(
            &ThermalTelemetry {
                skin_c: tcfg.skin_critical_temp_c - tcfg.chassis_critical_hysteresis_c + 0.1,
                ..cool_th.clone()
            },
            &cool_gpu,
            &tcfg
        ),
        vec!["skin"]
    );
    assert_eq!(
        evaluate_thermal_recovery_blockers(
            &ThermalTelemetry {
                battery_c: tcfg.battery_critical_temp_c - tcfg.chassis_critical_hysteresis_c + 0.1,
                ..cool_th.clone()
            },
            &cool_gpu,
            &tcfg
        ),
        vec!["battery"]
    );
    assert_eq!(
        evaluate_thermal_recovery_blockers(
            &ThermalTelemetry {
                thermal_throttling_active: true,
                ..cool_th.clone()
            },
            &cool_gpu,
            &tcfg
        ),
        vec!["thermal_throttling_active"]
    );
    assert_eq!(
        evaluate_thermal_recovery_blockers(
            &cool_th,
            &GpuTelemetry {
                thermal_pwrlevel: 2,
                ..cool_gpu.clone()
            },
            &tcfg
        ),
        vec!["gpu_thermal_pwrlevel"]
    );
    assert_eq!(
        evaluate_thermal_recovery_blockers(
            &ThermalTelemetry {
                sensor_confidence: MetricConfidence::Unavailable,
                ..cool_th.clone()
            },
            &cool_gpu,
            &tcfg
        ),
        vec!["sensor_confidence_unavailable"]
    );

    // 3. effective_uclamp_active truth table (a-d)
    let ok_write = ActuationPlan {
        final_target_uclamp_min: 384,
        last_write_succeeded: true,
        applied_uclamp_min: 384,
        ..Default::default()
    };
    assert!(ok_write.effective_uclamp_active());
    let fail_write_stale_applied = ActuationPlan {
        final_target_uclamp_min: 384,
        last_write_succeeded: false,
        applied_uclamp_min: 384, // stale non-zero retained on error
        thermal_taper_scale: 0.7,
        ..Default::default()
    };
    assert!(!fail_write_stale_applied.effective_uclamp_active());
    let safety_gated_zero = ActuationPlan {
        requested_uclamp_min: 512,
        final_target_uclamp_min: 0,
        last_write_succeeded: true,
        ..Default::default()
    };
    assert!(!safety_gated_zero.effective_uclamp_active());

    // 4. CLOCK_BOOTTIME variable-cadence ZOH + leading gap + long gap cap + valid 0.0 W vs Unavailable
    let tmp = std::env::temp_dir().join(format!(
        "garnet_v322_s5_zoh_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut rec = SessionRecorder::new(tmp.join("sessions"));
    // Session starts at boottime 10_000; first sample at 10_500 -> 500ms leading gap -> unobserved
    rec.start_at_boottime(
        "com.mobile.legends",
        "MLBB",
        1_000_000,
        10_000,
        "Adaptive",
        "Gaming",
    )
    .unwrap();

    let make_snap = |wall: u64,
                     boot: u64,
                     watts: f32,
                     dir: BatteryPowerDirection,
                     taper: f64,
                     act: ActuationPlan| {
        DaemonSnapshot {
            engine_version: "3.2.2".to_string(),
            protocol_version: PROTOCOL_VERSION,
            timestamp_ms: wall,
            elapsed_realtime_ms: boot,
            device_codename: "garnet".to_string(),
            device_model: "23122PCD1G".to_string(),
            operating_mode: OperatingMode::Adaptive,
            profile: FasProfile::Gaming,
            controller_state: ControllerState::ThermalLimited,
            bottleneck: BottleneckClass::ThermalLimited,
            bottleneck_signals: BottleneckSignals {
                gpu_saturated: true,
                simultaneous_flags: vec![
                    "gpu_saturated".to_string(),
                    "thermal_warning".to_string(),
                ],
                ..Default::default()
            },
            active_game: None,
            frame: FrameMetrics {
                sample_count: 60,
                target_fps: 120,
                avg_fps: 110.0,
                low_1pct_fps: 80.0,
                ..Default::default()
            },
            cpu: CpuTelemetry::default(),
            gpu: GpuTelemetry {
                thermal_pwrlevel: 1,
                ..Default::default()
            },
            thermal: ThermalTelemetry {
                cpu_max_c: 76.0,
                cpu_max_sensor: "cpu-0-1".to_string(),
                skin_c: 44.0,
                battery_c: 41.0,
                thermal_throttling_active: true,
                active_cooling_reasons: vec!["cpu-cluster1=1".to_string()],
                thermal_taper_scale: taper,
                battery_watts: watts,
                battery_power_dir: dir,
                battery_status: "Charging, fast".to_string(), // comma tests CSV escaping
                battery_current_ua: Some(-2_000_000),
                battery_voltage_uv: Some(4_000_000),
                usb_online: Some(true),
                ..Default::default()
            },
            actuation: act,
            resource_ownership: vec![],
            observer_status: "active".to_string(),
            ebpf_status: "active".to_string(),
            daemon_rss_kb: 2048,
            daemon_cpu_pct: 0.4,
            daemon_affinity: None,
            session_recording: true,
            last_error: None,
            observer_backend: "dual_plane_ebpf".to_string(),
            ebpf_fallback_reason: None,
            activation_tier: ActivationTier::Controlled,
            system_profile_mode: SystemProfileMode::Gaming,
            active_system_profile: SystemProfileMode::Gaming,
            disable_all_tweaks: false,
            screen_state: ScreenState::On,
            journal_summary: Default::default(),
            macro_caps: Default::default(),
            thermal_zone: Default::default(),
            session_recording_mode: Default::default(),
        }
    };

    // Sample 1 at 10_500 -> owns 557 ms (until 11_057): valid 0.0 W (Zero), taper active
    rec.record_tick_with_intervals(
        &make_snap(
            1_000_500,
            10_500,
            0.0,
            BatteryPowerDirection::Zero,
            0.70,
            ActuationPlan {
                thermal_taper_scale: 0.70,
                final_target_uclamp_min: 384,
                last_write_succeeded: true,
                thermal_recovery_blockers: vec!["skin".to_string(), "cpu".to_string()],
                ..Default::default()
            },
        ),
        &[8.3, 8.4, 300.0], // 300ms excluded frame interval
    );
    // Sample 2 at 11_057 -> owns 915 ms (until 11_972): 10.0 W (Charging), taper inactive
    rec.record_tick_with_intervals(
        &make_snap(
            1_001_057,
            11_057,
            10.0,
            BatteryPowerDirection::Charging,
            1.0,
            ActuationPlan {
                thermal_taper_scale: 1.0,
                final_target_uclamp_min: 384,
                last_write_succeeded: false, // write failed -> effective_uclamp_active = 0
                applied_uclamp_min: 384,
                ..Default::default()
            },
        ),
        &[8.5],
    );
    // Sample 3 at 11_972 -> gap to 16_972 is 5_000 ms (> 3_000 cap -> 3_000 attributed, 2_000 unobserved)
    rec.record_tick_with_intervals(
        &make_snap(
            1_001_972,
            11_972,
            99.0,
            BatteryPowerDirection::Unavailable, // excluded from avg_watts
            1.0,
            ActuationPlan {
                thermal_taper_scale: 1.0,
                ..Default::default()
            },
        ),
        &[],
    );
    // Sample 4 at 16_972 -> trailing boundary at 17_472 -> owns 500 ms
    rec.record_tick_with_intervals(
        &make_snap(
            1_006_972,
            16_972,
            5.0,
            BatteryPowerDirection::Discharging,
            1.0,
            ActuationPlan::default(),
        ),
        &[],
    );

    let (summary, card) = rec
        .stop_with_scorecard_at_boottime(1_007_472, 17_472)
        .expect("scorecard produced");

    // Unobserved = 500ms leading + 2000ms excess polling gap = 2.5s (separate from 0.3s frame exclusion!)
    assert!(
        (card.unobserved_s - 2.5).abs() < 0.01,
        "unobserved_s={}",
        card.unobserved_s
    );
    assert!(
        (card.excluded_frame_interval_s - 0.3).abs() < 0.01,
        "excluded_frame_interval_s={}",
        card.excluded_frame_interval_s
    );
    // Time-weighted avg_watts includes valid 0.0 W (557ms * 0 + 915ms * 10 + 500ms * 5) / (557 + 915 + 500)
    let expected_w = (915.0 * 10.0 + 500.0 * 5.0) / (557.0 + 915.0 + 500.0);
    assert!(
        (card.avg_watts as f64 - expected_w).abs() < 0.05,
        "expected avg_watts={}, got {}",
        expected_w,
        card.avg_watts
    );
    // Time-weighted taper_active_pct = 557 / (557 + 915 + 3000 + 500)
    let expected_taper = (557.0 / (557.0 + 915.0 + 3000.0 + 500.0)) * 100.0;
    assert!(
        (card.taper_active_pct as f64 - expected_taper).abs() < 0.2,
        "expected taper_pct={}, got {}",
        expected_taper,
        card.taper_active_pct
    );

    // Verify CSV header + 4 rows + escaped quoted field + empty watts on Unavailable
    let csv = std::fs::read_to_string(&summary.csv_path).unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines[0], garnet_fas::diagnostics::recorder::CSV_HEADER_V410);
    assert!(lines[0].starts_with(garnet_fas::diagnostics::recorder::CSV_HEADER_V323));
    assert!(lines[0].starts_with(CSV_HEADER_V322));
    assert_eq!(lines[0].split(',').count(), 53);
    assert_eq!(lines.len(), 5);
    assert!(lines[1].contains("\"Charging, fast\""));
    assert!(lines[1].contains(",zero,"));
    assert!(lines[2].contains(",0,gpu_saturated|thermal_warning,")); // effective_uclamp_active=0
    assert!(lines[3].contains(",,unavailable,")); // empty watts when Unavailable

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v323_stage1_thermal_defaults_legacy_toml_and_validation() {
    use garnet_fas::config::{merge_config_file, ThermalConfig, BATTERY_CRITICAL_MAX_TEMP_C};

    // 1. Shipped config/garnet-fas.toml and FasConfig::default() expose exact 3-zone values.
    let repo_toml = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("config")
        .join("garnet-fas.toml");
    let loaded = load_config(&repo_toml).expect("v3.2.3 config/garnet-fas.toml must validate");
    let def = FasConfig::default();
    for t in [&loaded.thermal, &def.thermal] {
        assert_eq!(t.cpu_warn_temp_c, 78.0);
        assert_eq!(t.cpu_critical_temp_c, 86.0);
        assert_eq!(t.gpu_warn_temp_c, 74.0);
        assert_eq!(t.gpu_critical_temp_c, 82.0);
        assert_eq!(t.skin_warn_temp_c, 45.5);
        assert_eq!(t.skin_critical_temp_c, 47.5);
        assert_eq!(t.battery_warn_temp_c, 42.5);
        assert_eq!(t.battery_critical_temp_c, 44.5);
        assert_eq!(t.cpu_taper_ref_temp_c, 78.0);
        assert_eq!(t.gpu_taper_ref_temp_c, 74.0);
        assert_eq!(t.skin_taper_ref_temp_c, 46.5);
        assert_eq!(t.battery_taper_ref_temp_c, 44.5);
        assert_eq!(t.taper_margin_c, 3.5);
        assert_eq!(t.thermal_lookahead_s, 4.0);
        assert_eq!(t.silicon_hysteresis_c, 3.0);
        assert_eq!(t.silicon_critical_hysteresis_c, 5.0);
        assert_eq!(t.chassis_hysteresis_c, 1.0);
        assert_eq!(t.chassis_critical_hysteresis_c, 1.5);
        assert_eq!(t.recovery_hysteresis_c, 3.0);
        assert_eq!(t.thermal_guard_max_uclamp, 320);
        assert_eq!(t.thermal_guard_min_uclamp, 160);
        assert_eq!(t.thermal_guard_big_min_cpus, 2);
        t.validate().unwrap();
    }
    assert_eq!(BATTERY_CRITICAL_MAX_TEMP_C, 44.5);

    // 2. Legacy v3.2.2 TOML without new keys deserializes cleanly and migrates via merge_config_file.
    let legacy_thermal_toml = r#"
cpu_warn_temp_c = 78.0
cpu_critical_temp_c = 86.0
gpu_warn_temp_c = 74.0
gpu_critical_temp_c = 82.0
skin_warn_temp_c = 46.5
battery_warn_temp_c = 44.5
recovery_hysteresis_c = 3.0
taper_margin_c = 3.5
thermal_lookahead_s = 4.0
"#;
    let legacy_parsed: ThermalConfig =
        toml::from_str(legacy_thermal_toml).expect("legacy ThermalConfig must deserialize");
    assert_eq!(legacy_parsed.skin_critical_temp_c, 47.5);
    assert_eq!(legacy_parsed.battery_critical_temp_c, 44.5);
    assert_eq!(legacy_parsed.skin_taper_ref_temp_c, 46.5);
    assert_eq!(legacy_parsed.battery_taper_ref_temp_c, 44.5);
    assert_eq!(legacy_parsed.silicon_hysteresis_c, 3.0);
    assert_eq!(legacy_parsed.chassis_hysteresis_c, 1.0);
    assert_eq!(legacy_parsed.thermal_guard_max_uclamp, 320);
    assert_eq!(legacy_parsed.thermal_guard_min_uclamp, 160);
    assert_eq!(legacy_parsed.thermal_guard_big_min_cpus, 2);

    let tmp_dir = std::env::temp_dir().join(format!("garnet_v323_s1_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let cfg_path = tmp_dir.join("garnet-fas.toml");
    std::fs::write(
        &cfg_path,
        format!("[thermal]\n{}", legacy_thermal_toml),
    )
    .unwrap();
    let merged = merge_config_file(&cfg_path, None).expect("v3.2.2 upgrade merge must succeed");
    assert_eq!(merged.thermal.battery_warn_temp_c, 42.5);
    assert_eq!(merged.thermal.battery_critical_temp_c, 44.5);
    merged.thermal.validate().unwrap();
    let _ = std::fs::remove_dir_all(&tmp_dir);

    // 3. Invalid configs fail validation explicitly.
    let mut bad = def.thermal.clone();
    bad.battery_critical_temp_c = 46.0;
    assert!(bad.validate().is_err(), "battery_critical > 44.5 must fail");

    let mut bad = def.thermal.clone();
    bad.skin_warn_temp_c = 47.5;
    assert!(bad.validate().is_err(), "skin_warn >= skin_crit must fail");

    let mut bad = def.thermal.clone();
    bad.thermal_guard_min_uclamp = 400;
    bad.thermal_guard_max_uclamp = 320;
    assert!(bad.validate().is_err(), "guard_min > guard_max must fail");

    let mut bad = def.thermal.clone();
    bad.thermal_guard_min_uclamp = 0;
    assert!(bad.validate().is_err(), "guard_min == 0 must fail");

    let mut bad = def.thermal.clone();
    bad.thermal_guard_big_min_cpus = 5;
    assert!(bad.validate().is_err(), "big_min_cpus == 5 must fail");

    let mut bad = def.thermal.clone();
    bad.chassis_hysteresis_c = -1.0;
    assert!(bad.validate().is_err(), "negative hysteresis must fail");

    let mut bad = def.thermal.clone();
    bad.silicon_critical_hysteresis_c = 15.0; // exit 71.0 < warn exit 75.0
    assert!(bad.validate().is_err(), "inverted exit ordering must fail");

    let mut bad = def.thermal.clone();
    bad.taper_margin_c = 0.2;
    assert!(bad.validate().is_err(), "taper_margin < 0.5 must fail");

    let mut bad = def.thermal.clone();
    bad.thermal_lookahead_s = 20.0;
    assert!(bad.validate().is_err(), "lookahead > 15 must fail");
}

#[test]
fn test_v323_stage2_3zone_policy_decoupled_taper_and_blocker_parity() {
    use garnet_fas::controller::state_machine::{
        compute_thermal_guard_cap, evaluate_thermal_guard_blockers,
        evaluate_thermal_recovery_blockers,
    };
    use garnet_fas::thermal::monitor::ThermalMonitor;
    use garnet_fas::types::ThermalZone;

    let cfg = FasConfig::default();
    let tcfg = &cfg.thermal;
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);

    // 1. Decoupled predictive taper: skin=44.83, battery=40.5 -> ~0.66 (NOT 0.47), battery contributes 0.0
    let tmp = std::env::temp_dir().join(format!("garnet_v323_s2_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    for (idx, (kind, temp)) in [
        (0, ("cpuss-0", "65000")),
        (1, ("gpuss-0", "60000")),
        (2, ("quiet_therm", "44830")),
        (3, ("battery", "40500")),
    ] {
        let z = tmp.join(format!("thermal_zone{}", idx));
        std::fs::create_dir_all(&z).unwrap();
        std::fs::write(z.join("type"), format!("{}\n", kind)).unwrap();
        std::fs::write(z.join("temp"), format!("{}\n", temp)).unwrap();
    }
    let mon = ThermalMonitor::from_base_dir(&tmp);
    let _g = mon.read_with_battery_temp_path_and_config_at_ms(0, None, tcfg, 1_000);
    let r = mon.read_with_battery_temp_path_and_config_at_ms(0, None, tcfg, 4_100);
    assert_eq!(r.sensor_confidence, MetricConfidence::Measured);
    assert!((r.thermal_taper_scale - 1.0).abs() < 0.001);
    assert!(!r.predictive_taper_active);
    let _ = std::fs::remove_dir_all(&tmp);

    // 2. GPU warning regression: gpu=74.0, skin=43.29, cpu=70.3, battery=38.0 -> ThermalGuard (NOT ThermalLimited)
    let stressed = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        avg_fps: 98.0,
        missed_deadline_ratio: 0.20,
        fast_missed_deadline_ratio: 0.25,
        p95_frame_time_ms: 14.0,
        fast_p95_frame_time_ms: 14.0,
        scene_state: garnet_fas::types::SceneState::ActiveGameplay,
        ..Default::default()
    };
    let cpu_load = CpuTelemetry {
        big_util_pct: 80.0,
        max_big_core_util_pct: 90.0,
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 15,
        schedstat_available: true,
        schedstat_wait_delta_ns: 25_000_000,
        schedstat_run_delta_ns: 75_000_000,
        ..Default::default()
    };
    let gpu_ok = GpuTelemetry {
        available: true,
        util_pct: 55.0,
        thermal_pwrlevel: 0,
        ..Default::default()
    };
    let gpu_warn_th = ThermalTelemetry {
        cpu_max_c: 70.3,
        gpu_max_c: 74.0,
        skin_c: 43.29,
        battery_c: 38.0,
        thermal_taper_scale: 1.0,
        sensor_confidence: MetricConfidence::Measured,
        ..Default::default()
    };
    let mut ctrl = FasController::default();
    let d_warn = ctrl.step(
        1000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        tcfg,
        &cfg.hardware,
        &stressed,
        &cpu_load,
        &gpu_ok,
        &gpu_warn_th,
    );
    assert_ne!(d_warn.bottleneck, BottleneckClass::ThermalLimited);
    assert_ne!(d_warn.state, ControllerState::ThermalLimited);
    assert_eq!(d_warn.actuation.thermal_zone, ThermalZone::ThermalGuard);
    assert!(d_warn.actuation.target_uclamp_min > 0);
    assert_eq!(d_warn.actuation.big_min_cpus, 2);
    assert_eq!(d_warn.actuation.thermal_guard_blockers, vec!["gpu"]);

    // Verify Zone 1 exits cleanly to Normal once gpu <= 71.0
    let gpu_cool_th = ThermalTelemetry {
        gpu_max_c: 71.0,
        ..gpu_warn_th.clone()
    };
    let d_norm = ctrl.step(
        2000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        tcfg,
        &cfg.hardware,
        &stressed,
        &cpu_load,
        &gpu_ok,
        &gpu_cool_th,
    );
    assert_eq!(d_norm.actuation.thermal_zone, ThermalZone::Normal);
    assert!(d_norm.actuation.thermal_guard_blockers.is_empty());

    // 3. GPU critical via Emergency Brake flag -> BottleneckClass/ControllerState/ThermalZone::ThermalLimited
    let gpu_crit_th = ThermalTelemetry {
        gpu_max_c: 82.0,
        emergency_brake_active: true,
        thermal_stage: garnet_fas::types::ThermalStage::HardThermalLimited,
        ..gpu_warn_th.clone()
    };
    let d_crit = ctrl.step(
        3000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        tcfg,
        &cfg.hardware,
        &stressed,
        &cpu_load,
        &gpu_ok,
        &gpu_crit_th,
    );
    assert_eq!(d_crit.bottleneck, BottleneckClass::ThermalLimited);
    assert_eq!(d_crit.state, ControllerState::ThermalLimited);
    assert_eq!(d_crit.actuation.thermal_zone, ThermalZone::ThermalLimited);
    assert_eq!(d_crit.actuation.target_uclamp_min, 0);

    // 4. Arbiter !allow_state restores baselines when ControllerState::ThermalLimited
    let mut arbiter = HardwareArbiter::new();
    let mut backend = MockHardwareBackend::default();
    let mut hw_with_core_ctl = cfg.hardware.clone();
    hw_with_core_ctl.allow_core_ctl_min_cpus = true;
    let mut plan_on = d_warn.actuation.clone();
    let _ = arbiter.apply_with_readback(
        &mut backend,
        OperatingMode::Adaptive,
        false,
        true,
        d_warn.state,
        &mut plan_on,
        &hw_with_core_ctl,
        &gpu_ok,
        Some(1234),
        &["UnityMain".to_string()],
    );
    assert!(backend.has_active_overrides());
    assert!(plan_on.effective_uclamp_active());
    assert_eq!(plan_on.big_min_cpus, 2);

    let mut plan_off = d_crit.actuation.clone();
    let _ = arbiter.apply_with_readback(
        &mut backend,
        OperatingMode::Adaptive,
        false,
        true,
        d_crit.state,
        &mut plan_off,
        &cfg.hardware,
        &gpu_ok,
        Some(1234),
        &["UnityMain".to_string()],
    );
    assert!(!backend.has_active_overrides());
    assert!(!plan_off.effective_uclamp_active());

    // 5. Zone 1 linear guard_cap formula and zero-floor invariant
    let th_for_skin = |skin_c: f64| ThermalTelemetry {
        cpu_max_c: 55.0,
        gpu_max_c: 50.0,
        skin_c,
        battery_c: 35.0,
        ..Default::default()
    };
    assert_eq!(compute_thermal_guard_cap(&th_for_skin(45.5), tcfg), 320);
    assert_eq!(compute_thermal_guard_cap(&th_for_skin(46.5), tcfg), 240);
    assert_eq!(compute_thermal_guard_cap(&th_for_skin(47.0), tcfg), 200);
    assert_eq!(compute_thermal_guard_cap(&th_for_skin(47.49), tcfg), 161);

    let stable_frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        target_fps: 120,
        avg_fps: 120.0,
        p95_frame_time_ms: 8.3,
        ..Default::default()
    };
    let mut ctrl_zero = FasController::default();
    let d_zero = ctrl_zero.step(
        1000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        tcfg,
        &cfg.hardware,
        &stable_frame,
        &CpuTelemetry::default(),
        &gpu_ok,
        &th_for_skin(47.0),
    );
    assert_eq!(d_zero.actuation.thermal_zone, ThermalZone::ThermalGuard);
    assert_eq!(d_zero.actuation.target_uclamp_min, 0);
    assert_eq!(d_zero.actuation.big_min_cpus, 2);

    // 6. Zone 2 critical entry: skin=47.5 & battery=44.5 are immediate; CPU requires supervisor emergency_brake_active
    for th in [
        ThermalTelemetry {
            cpu_max_c: 86.9,
            emergency_brake_active: true,
            thermal_stage: garnet_fas::types::ThermalStage::HardThermalLimited,
            ..Default::default()
        },
        ThermalTelemetry {
            skin_c: 47.5,
            ..Default::default()
        },
        ThermalTelemetry {
            battery_c: 44.5,
            ..Default::default()
        },
    ] {
        let mut c = FasController::default();
        let d = c.step(
            1000,
            OperatingMode::Adaptive,
            true,
            false,
            tuning,
            tcfg,
            &cfg.hardware,
            &stressed,
            &cpu_load,
            &gpu_ok,
            &th,
        );
        assert_eq!(d.actuation.thermal_zone, ThermalZone::ThermalLimited);
        assert_eq!(d.state, ControllerState::ThermalLimited);
    }

    let mut c_exit = FasController::default();
    let _ = c_exit.step(
        1000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        tcfg,
        &cfg.hardware,
        &stressed,
        &cpu_load,
        &gpu_ok,
        &ThermalTelemetry {
            cpu_max_c: 86.9,
            gpu_max_c: 82.0,
            skin_c: 47.5,
            battery_c: 44.5,
            ..Default::default()
        },
    );
    let d_to_z1 = c_exit.step(
        2000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        tcfg,
        &cfg.hardware,
        &stressed,
        &cpu_load,
        &gpu_ok,
        &ThermalTelemetry {
            cpu_max_c: 81.0,
            gpu_max_c: 77.0,
            skin_c: 45.8,
            battery_c: 43.0,
            ..Default::default()
        },
    );
    assert_eq!(d_to_z1.actuation.thermal_zone, ThermalZone::ThermalGuard);
    assert_ne!(d_to_z1.state, ControllerState::ThermalLimited);
    assert!(d_to_z1.actuation.optional_dplus_blocked);
    assert_eq!(d_to_z1.actuation.big_min_cpus, 2);

    // 7. Unconditional HW/sensor gates force Zone 2; vendor_cap_reasons alone does NOT
    for (th, gp) in [
        (
            ThermalTelemetry {
                thermal_throttling_active: true,
                ..Default::default()
            },
            gpu_ok.clone(),
        ),
        (
            ThermalTelemetry::default(),
            GpuTelemetry {
                thermal_pwrlevel: 1,
                ..gpu_ok.clone()
            },
        ),
        (
            ThermalTelemetry {
                sensor_confidence: MetricConfidence::Unavailable,
                ..Default::default()
            },
            gpu_ok.clone(),
        ),
    ] {
        let mut c = FasController::default();
        let d = c.step(
            1000,
            OperatingMode::Adaptive,
            true,
            false,
            tuning,
            tcfg,
            &cfg.hardware,
            &stressed,
            &cpu_load,
            &gp,
            &th,
        );
        assert_eq!(d.actuation.thermal_zone, ThermalZone::ThermalLimited);
        assert_eq!(d.bottleneck, BottleneckClass::ThermalLimited);
    }

    let vendor_only = ThermalTelemetry {
        cpu_max_c: 65.0,
        gpu_max_c: 60.0,
        skin_c: 39.0,
        battery_c: 36.0,
        vendor_cap_reasons: vec!["big_max_capped=1497MHz/2400MHz".to_string()],
        ..Default::default()
    };
    let mut c_vc = FasController::default();
    let d_vc = c_vc.step(
        1000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        tcfg,
        &cfg.hardware,
        &stressed,
        &cpu_load,
        &gpu_ok,
        &vendor_only,
    );
    assert_eq!(d_vc.actuation.thermal_zone, ThermalZone::Normal);
    assert_ne!(d_vc.bottleneck, BottleneckClass::ThermalLimited);
    assert!(d_vc.bottleneck_signals.hw_thermal_throttled);

    // 8. Shared blocker helper parity across all domains
    assert_eq!(
        evaluate_thermal_guard_blockers(
            &ThermalTelemetry {
                cpu_max_c: 75.1,
                gpu_max_c: 71.1,
                skin_c: 44.6,
                battery_c: 41.6,
                ..Default::default()
            },
            tcfg
        ),
        vec!["cpu", "gpu", "skin", "battery"]
    );
    assert_eq!(
        evaluate_thermal_recovery_blockers(
            &ThermalTelemetry {
                cpu_max_c: 81.1,
                gpu_max_c: 77.1,
                skin_c: 46.1,
                battery_c: 43.1,
                thermal_throttling_active: true,
                sensor_confidence: MetricConfidence::Unavailable,
                ..Default::default()
            },
            &GpuTelemetry {
                thermal_pwrlevel: 1,
                ..Default::default()
            },
            tcfg
        ),
        vec![
            "thermal_throttling_active",
            "gpu_thermal_pwrlevel",
            "sensor_confidence_unavailable",
            "cpu",
            "gpu",
            "skin",
            "battery"
        ]
    );
}

#[test]
fn test_v323_stage3_csv_41_columns_vendor_cap_and_thermal_guard_pct() {
    use garnet_fas::diagnostics::recorder::{SessionRecorder, CSV_HEADER_V322, CSV_HEADER_V323};
    use garnet_fas::types::{
        ActivationTier, ActuationPlan, ScreenState, SystemProfileMode, ThermalZone,
    };

    assert!(CSV_HEADER_V323.starts_with(CSV_HEADER_V322));
    assert_eq!(CSV_HEADER_V322.split(',').count(), 38);
    assert_eq!(CSV_HEADER_V323.split(',').count(), 41);
    assert!(CSV_HEADER_V323.ends_with(",thermal_zone,thermal_guard_blockers,vendor_cap_reasons"));

    let tmp = std::env::temp_dir().join(format!("garnet_v323_s3_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let mut rec = SessionRecorder::new(tmp.clone());
    rec.start_at_boottime(
        "com.mobile.legends",
        "MLBB",
        10_000,
        10_000,
        "Adaptive",
        "Gaming",
    )
    .unwrap();

    let mk_snap = |boot: u64,
                   zone: ThermalZone,
                   guard_blockers: Vec<&str>,
                   cooling: Vec<&str>,
                   vendor_caps: Vec<&str>| DaemonSnapshot {
        engine_version: "3.2.3".to_string(),
        protocol_version: PROTOCOL_VERSION,
        timestamp_ms: boot,
        elapsed_realtime_ms: boot,
        device_codename: "garnet".to_string(),
        device_model: "23122PCD1G".to_string(),
        operating_mode: OperatingMode::Adaptive,
        profile: FasProfile::Gaming,
        controller_state: ControllerState::CpuRequest,
        bottleneck: BottleneckClass::CpuBound,
        bottleneck_signals: BottleneckSignals::default(),
        active_game: None,
        frame: FrameMetrics {
            sample_count: 60,
            target_fps: 120,
            avg_fps: 112.0,
            low_1pct_fps: 84.0,
            ..Default::default()
        },
        cpu: CpuTelemetry::default(),
        gpu: GpuTelemetry::default(),
        thermal: ThermalTelemetry {
            cpu_max_c: 76.0,
            gpu_max_c: 74.0,
            skin_c: 44.0,
            battery_c: 39.0,
            thermal_throttling_active: !cooling.is_empty(),
            active_cooling_reasons: cooling.into_iter().map(str::to_string).collect(),
            vendor_cap_reasons: vendor_caps.into_iter().map(str::to_string).collect(),
            ..Default::default()
        },
        actuation: ActuationPlan {
            thermal_zone: zone,
            thermal_guard_blockers: guard_blockers.into_iter().map(str::to_string).collect(),
            ..Default::default()
        },
        resource_ownership: vec![],
        observer_status: "active".to_string(),
        ebpf_status: "active".to_string(),
        daemon_rss_kb: 2048,
        daemon_cpu_pct: 0.4,
        daemon_affinity: None,
        session_recording: true,
        last_error: None,
        observer_backend: "dual_plane_ebpf".to_string(),
        ebpf_fallback_reason: None,
        activation_tier: ActivationTier::Controlled,
        system_profile_mode: SystemProfileMode::Gaming,
        active_system_profile: SystemProfileMode::Gaming,
        disable_all_tweaks: false,
        screen_state: ScreenState::On,
        journal_summary: Default::default(),
        macro_caps: Default::default(),
        thermal_zone: zone,
        session_recording_mode: Default::default(),
    };

    // Sample 1 owns 1000 ms (ThermalGuard with empty cooling_reasons and raw vendor_cap_reasons)
    rec.record_tick_with_intervals(
        &mk_snap(
            10_000,
            ThermalZone::ThermalGuard,
            vec!["gpu", "skin"],
            vec![],
            vec!["big_max_capped=1497MHz/2400MHz"],
        ),
        &[8.3, 8.4],
    );
    // Sample 2 owns 1000 ms (Normal)
    rec.record_tick_with_intervals(
        &mk_snap(11_000, ThermalZone::Normal, vec![], vec![], vec![]),
        &[8.3, 8.4],
    );
    let (summary, card) = rec.stop_with_scorecard_at_boottime(12_000, 12_000).unwrap();
    assert!(
        (card.thermal_guard_pct - 50.0).abs() < 0.1,
        "expected thermal_guard_pct ~50.0, got {}",
        card.thermal_guard_pct
    );

    let csv = std::fs::read_to_string(&summary.csv_path).unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines[0], garnet_fas::diagnostics::recorder::CSV_HEADER_V410);
    assert!(lines[0].starts_with(CSV_HEADER_V323));
    assert_eq!(lines.len(), 3);
    let row1_cols: Vec<&str> = lines[1].split(',').collect();
    assert_eq!(row1_cols.len(), 53);
    assert_eq!(row1_cols[24], "0"); // thermal_throttling_active == 0
    assert_eq!(row1_cols[25], ""); // cooling_reasons untouched / empty
    assert_eq!(row1_cols[38], "thermal_guard");
    assert_eq!(row1_cols[39], "gpu|skin");
    assert_eq!(row1_cols[40], "big_max_capped=1497MHz/2400MHz");

    let row2_cols: Vec<&str> = lines[2].split(',').collect();
    assert_eq!(row2_cols.len(), 53);
    assert_eq!(row2_cols[38], "normal");
    assert_eq!(row2_cols[39], "");
    assert_eq!(row2_cols[40], "");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_stage1a_read_proc_stat_error_discrimination() {
    use garnet_fas::cpu::uclamp::read_proc_stat_with_reader;

    let valid = "1234 (UnityMain) R 100 100 100 0 -1 4194304 0 0 0 0 12 34 0 0 20 0 10 0 98765 0 0";
    let ok = read_proc_stat_with_reader("/proc/1/task/1234/stat", |_| Ok(valid.to_string()))
        .expect("valid stat should succeed");
    assert_eq!(ok.unwrap().start_ticks, 98765);

    let not_found = read_proc_stat_with_reader("/proc/1/task/1234/stat", |_| {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "gone",
        ))
    })
    .expect("NotFound must map to Ok(None)");
    assert!(not_found.is_none());

    let esrch = read_proc_stat_with_reader("/proc/1/task/1234/stat", |_| {
        Err(std::io::Error::from_raw_os_error(3))
    })
    .expect("ESRCH must map to Ok(None)");
    assert!(esrch.is_none());

    let eacces = read_proc_stat_with_reader("/proc/1/task/1234/stat", |_| {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        ))
    });
    assert!(eacces.is_err(), "EACCES must stay Err (UnverifiedIdentity)");

    let malformed =
        read_proc_stat_with_reader("/proc/1/task/1234/stat", |_| Ok("corrupt".to_string()));
    assert!(
        malformed.is_err(),
        "malformed stat must stay Err (UnverifiedIdentity)"
    );
}

#[test]
fn test_stage1a_restore_task_uclamp_compare_before_restore_5way() {
    use garnet_fas::cpu::uclamp::{
        restore_task_uclamp_tracked_with_ops, ProcStatSnapshot, TrackedTidMap, TrackedTidState,
    };
    use std::cell::RefCell;

    let mk = |pid: u32, start: u64, orig: u32, last: u32| TrackedTidState {
        pid,
        proc_start_ticks: 100,
        thread_start_ticks: start,
        orig_min: orig,
        orig_max: 1024,
        last_min: last,
        tier: 1,
        comm: "UnityMain".to_string(),
        prev_cpu_ticks: 0,
    };
    let alive = |start: u64| {
        Ok(Some(ProcStatSnapshot {
            state: "R".to_string(),
            cpu_ticks: 10,
            start_ticks: start,
        }))
    };

    // 1. current == orig_min -> Restored, zero writes
    let mut map = TrackedTidMap::new();
    map.insert(10, mk(100, 1000, 64, 512));
    let writes = RefCell::new(Vec::<(i32, u32)>::new());
    let s = restore_task_uclamp_tracked_with_ops(
        &mut map,
        |_, _| alive(1000),
        |_| Ok((64, 1024)),
        |t, v| {
            writes.borrow_mut().push((t, v));
            Ok(())
        },
    );
    assert_eq!(s.restored, 1);
    assert!(writes.borrow().is_empty());
    assert!(map.is_empty());

    // 2. current == last_applied -> writes orig_min, verifies readback, retires
    let mut map = TrackedTidMap::new();
    map.insert(11, mk(100, 1000, 64, 512));
    let live = RefCell::new(512u32);
    let writes = RefCell::new(Vec::<(i32, u32)>::new());
    let s = restore_task_uclamp_tracked_with_ops(
        &mut map,
        |_, _| alive(1000),
        |_| Ok((*live.borrow(), 1024)),
        |t, v| {
            writes.borrow_mut().push((t, v));
            *live.borrow_mut() = v;
            Ok(())
        },
    );
    assert_eq!(s.restored, 1);
    assert_eq!(*writes.borrow(), vec![(11, 64)]);
    assert!(map.is_empty());

    // 3. current differs from both -> ExternalOverride, relinquishes without writing
    let mut map = TrackedTidMap::new();
    map.insert(12, mk(100, 1000, 64, 512));
    let writes = RefCell::new(Vec::<(i32, u32)>::new());
    let s = restore_task_uclamp_tracked_with_ops(
        &mut map,
        |_, _| alive(1000),
        |_| Ok((256, 1024)),
        |t, v| {
            writes.borrow_mut().push((t, v));
            Ok(())
        },
    );
    assert_eq!(s.relinquished_external, 1);
    assert!(writes.borrow().is_empty());
    assert!(map.is_empty());

    // 4. Exited (NotFound or start_ticks mismatch) -> retires cleanly without writing
    let mut map = TrackedTidMap::new();
    map.insert(13, mk(100, 1000, 64, 512));
    map.insert(14, mk(100, 1000, 64, 512));
    let writes = RefCell::new(Vec::<(i32, u32)>::new());
    let s = restore_task_uclamp_tracked_with_ops(
        &mut map,
        |_, tid| if tid == 13 { Ok(None) } else { alive(9999) },
        |_| Ok((512, 1024)),
        |t, v| {
            writes.borrow_mut().push((t, v));
            Ok(())
        },
    );
    assert_eq!(s.exited, 2);
    assert!(writes.borrow().is_empty());
    assert!(map.is_empty());

    // 5. TransientIoError (non-ESRCH write failure & readback mismatch) -> retained with orig_min
    let mut map = TrackedTidMap::new();
    map.insert(15, mk(100, 1000, 64, 512));
    map.insert(16, mk(100, 1000, 64, 512));
    let s = restore_task_uclamp_tracked_with_ops(
        &mut map,
        |_, _| alive(1000),
        |_| Ok((512, 1024)),
        |tid, _| if tid == 15 { Err(1) } else { Ok(()) }, // tid 16 readback stays 512
    );
    assert_eq!(s.unresolved_transient, 2);
    assert_eq!(map.len(), 2);
    assert_eq!(map[&15].orig_min, 64);
    assert_eq!(map[&16].thread_start_ticks, 1000);

    // 6. UnverifiedIdentity (stat error or get_uclamp error) -> zero writes, retained
    let mut map = TrackedTidMap::new();
    map.insert(17, mk(100, 1000, 64, 512));
    map.insert(18, mk(100, 1000, 64, 512));
    let writes = RefCell::new(Vec::<(i32, u32)>::new());
    let s = restore_task_uclamp_tracked_with_ops(
        &mut map,
        |_, tid| {
            if tid == 17 {
                Err("EACCES".to_string())
            } else {
                alive(1000)
            }
        },
        |tid| if tid == 18 { Err(5) } else { Ok((512, 1024)) },
        |t, v| {
            writes.borrow_mut().push((t, v));
            Ok(())
        },
    );
    assert_eq!(s.unresolved_unverified, 2);
    assert!(writes.borrow().is_empty());
    assert_eq!(map.len(), 2);
}

#[test]
fn test_stage1a_restore_journaled_paths_retains_failures_and_relinquishes_external() {
    use garnet_fas::arbiter::restore_journaled_paths_with_ops;
    use garnet_fas::journal::{JournalKind, JournalManager};
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet};

    let tmp_dir =
        std::env::temp_dir().join(format!("garnet_s1a_jrestore_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let jpath = tmp_dir.join("journal.json");
    let mut jm = JournalManager::open_or_safe_mode(&jpath);

    let p_ext = "/sys/fake/ext";
    let p_fail = "/sys/fake/fail";
    let p_ok = "/sys/fake/ok";
    let live = RefCell::new(HashMap::from([
        (p_ext.to_string(), "2".to_string()),
        (p_fail.to_string(), "2".to_string()),
        (p_ok.to_string(), "2".to_string()),
    ]));

    for p in [p_ext, p_fail, p_ok] {
        jm.write_controlled_with_ops(
            p,
            JournalKind::EphemeralSysfs,
            "4",
            None,
            || Ok(live.borrow()[p].clone()),
            |v| {
                live.borrow_mut().insert(p.to_string(), v.to_string());
                Ok(())
            },
        )
        .unwrap();
    }
    // External owner modifies p_ext to "9"
    live.borrow_mut().insert(p_ext.to_string(), "9".to_string());

    let mut journaled_paths: HashSet<String> =
        [p_ext, p_fail, p_ok].into_iter().map(String::from).collect();
    let mut last_written: HashMap<String, String> = [p_ext, p_fail, p_ok]
        .into_iter()
        .map(|p| (p.to_string(), "4".to_string()))
        .collect();

    let errs = restore_journaled_paths_with_ops(
        &mut journaled_paths,
        &mut last_written,
        &mut jm,
        |_, t| Ok(live.borrow()[t].clone()),
        |_, t, v| {
            if t == p_fail {
                Err("transient EIO".to_string())
            } else {
                live.borrow_mut().insert(t.to_string(), v.to_string());
                Ok(())
            }
        },
    );

    assert_eq!(errs.len(), 1);
    assert_eq!(live.borrow()[p_ext], "9", "ExternalOverride must NOT be overwritten");
    assert_eq!(live.borrow()[p_ok], "2");
    assert!(!journaled_paths.contains(p_ext), "relinquished path must leave journaled_paths");
    assert!(!journaled_paths.contains(p_ok), "restored path must leave journaled_paths");
    assert!(journaled_paths.contains(p_fail), "failed path MUST remain in journaled_paths");

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1a_config_exact_legacy_migration_custom_preserve_and_condition_c_defaults() {
    use garnet_fas::config::merge_config_file;

    // Condition C off-by-default flags + v4 thermal defaults
    let def = FasConfig::default();
    assert!(!def.hardware.allow_core_ctl_min_cpus);
    assert!(!def.hardware.allow_gpu_min_freq);
    assert!(!def.macro_orch.enable_walt_tuning);
    assert!(!def.macro_orch.enable_ufs_tuning);
    assert!(!def.macro_orch.enable_thread_priority);
    assert_eq!(def.thermal.cpu_warn_temp_c, 78.0);
    assert_eq!(def.thermal.cpu_critical_temp_c, 86.0);
    assert_eq!(def.thermal.gpu_warn_temp_c, 74.0);
    assert_eq!(def.thermal.gpu_critical_temp_c, 82.0);
    assert_eq!(def.thermal.skin_warn_temp_c, 45.5);
    assert_eq!(def.thermal.skin_critical_temp_c, 47.5);
    assert_eq!(def.thermal.battery_warn_temp_c, 42.5);
    assert_eq!(def.thermal.battery_critical_temp_c, 44.5);

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1a_cfg_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // Known shipped legacy defaults (46.5 / 44.5) migrate when critical keys absent + [azenith] tolerated
    let legacy_path = tmp_dir.join("legacy.toml");
    std::fs::write(
        &legacy_path,
        r#"
[azenith]
enabled = true
respect_azenith_profile = true
[thermal]
skin_warn_temp_c = 46.5
battery_warn_temp_c = 44.5
"#,
    )
    .unwrap();
    let migrated = merge_config_file(&legacy_path, None).unwrap();
    assert_eq!(migrated.thermal.skin_warn_temp_c, 45.5);
    assert_eq!(migrated.thermal.battery_warn_temp_c, 42.5);
    assert!(!migrated.hardware.allow_core_ctl_min_cpus);

    // Custom warning value >= critical (e.g. 48.0) must NOT be silently overwritten; returns explicit Err
    let custom_path = tmp_dir.join("custom.toml");
    std::fs::write(
        &custom_path,
        r#"
[thermal]
skin_warn_temp_c = 48.0
"#,
    )
    .unwrap();
    let err = merge_config_file(&custom_path, None).unwrap_err();
    assert!(
        err.contains("skin_warn_temp_c"),
        "expected explicit validation error for custom skin_warn_temp_c=48.0, got: {}",
        err
    );

    // Loading a config with legacy [azenith] section directly succeeds cleanly
    let raw_legacy_path = tmp_dir.join("direct_legacy.toml");
    let base_toml = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("config")
            .join("garnet-fas.toml"),
    )
    .unwrap();
    std::fs::write(
        &raw_legacy_path,
        format!("{}\n[azenith]\nenabled = true\n", base_toml),
    )
    .unwrap();
    assert!(load_config(&raw_legacy_path).is_ok());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1a_containment_errno_cleared_getpriority_and_esrch() {
    use garnet_fas::journal::{JournalKind, JournalManager, OwnershipState, ThreadIdentity};
    use garnet_fas::macro_orch::containment::{
        parse_getpriority_result, parse_setpriority_result, restore_tier1_priority_with_typed_ops,
        PriorityOpError, ThreadPrioritySnapshot,
    };

    // Legitimate nice == -1 with errno == 0 MUST succeed
    assert_eq!(parse_getpriority_result(123, -1, 0), Ok(-1));
    assert_eq!(
        parse_getpriority_result(123, -1, 3),
        Err(PriorityOpError::Esrch(123))
    );
    assert!(matches!(
        parse_getpriority_result(123, -1, 13),
        Err(PriorityOpError::Other(ref m)) if m.contains("errno=13")
    ));
    assert!(matches!(
        parse_setpriority_result(123, 0, -1, 3),
        Err(PriorityOpError::Esrch(123))
    ));
    assert!(matches!(
        parse_setpriority_result(123, 0, -1, 30),
        Err(PriorityOpError::Other(ref m)) if m.contains("errno=30")
    ));

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1a_prio_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let mut jm = JournalManager::open_or_safe_mode(&tmp_dir.join("journal.json"));

    let seed = |jm: &mut JournalManager, tid: i32| {
        let live = std::cell::RefCell::new("0:0".to_string());
        jm.write_controlled_with_ops(
            &format!("thread_prio:{}", tid),
            JournalKind::EphemeralThread,
            "-6:8192",
            Some(ThreadIdentity {
                pid: 100,
                tid,
                proc_start_ticks: 10,
                tid_start_ticks: 20,
            }),
            || Ok(live.borrow().clone()),
            |v| {
                *live.borrow_mut() = v.to_string();
                Ok(())
            },
        )
        .unwrap();
        ThreadPrioritySnapshot {
            pid: 100,
            tid,
            proc_start_ticks: 10,
            tid_start_ticks: 20,
            orig_nice: 0,
            orig_ioprio: 0,
        }
    };

    // setpriority ESRCH retires cleanly with Ok(false)
    let snap1 = seed(&mut jm, 501);
    let r1 = restore_tier1_priority_with_typed_ops(
        &mut jm,
        &snap1,
        |_, _, _, _| true,
        |_| Ok((0, 0)),
        |_, _, _| Err(PriorityOpError::Esrch(501)),
    );
    assert_eq!(r1, Ok(false));
    assert_eq!(jm.entry_ownership_state("thread_prio:501"), None);

    // getpriority ESRCH on read-back retires cleanly with Ok(false)
    let snap2 = seed(&mut jm, 502);
    let r2 = restore_tier1_priority_with_typed_ops(
        &mut jm,
        &snap2,
        |_, _, _, _| true,
        |_| Err(PriorityOpError::Esrch(502)),
        |_, _, _| Ok(()),
    );
    assert_eq!(r2, Ok(false));
    assert_eq!(jm.entry_ownership_state("thread_prio:502"), None);

    // Non-ESRCH errno=30 MUST NOT be swallowed as ESRCH
    let snap3 = seed(&mut jm, 503);
    let r3 = restore_tier1_priority_with_typed_ops(
        &mut jm,
        &snap3,
        |_, _, _, _| true,
        |_| Err(PriorityOpError::Other("getpriority(503) errno=30".to_string())),
        |_, _, _| Err(PriorityOpError::Other("setpriority(503, 0) errno=30".to_string())),
    );
    assert!(r3.is_err());
    assert_eq!(
        jm.entry_ownership_state("thread_prio:503"),
        Some(OwnershipState::RestorePending)
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b_startup_and_explicit_100pct_revert_clears_external_override() {
    use garnet_fas::journal::{JournalKind, JournalManager, OwnershipState};
    use garnet_fas::macro_orch::{MacroOps, MacroOrchestrator, MacroReconcileContext};
    use garnet_fas::types::{ActivationTier, GlDriverMode, MacroCapabilities, SystemProfileMode};
    use garnet_fas::macro_orch::per_app::GameModeConfigSnapshot;

    #[derive(Default)]
    struct MockGmOps {
        dump_outputs: std::collections::VecDeque<Result<String, String>>,
        dump_calls: usize,
        exec_calls: Vec<Vec<String>>,
        fail_narrow_disable: bool,
    }

    impl MacroOps for MockGmOps {
        fn read_sysfs(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_sysfs(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_setting(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_setting(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_prop(&mut self, _: &str) -> Result<Option<String>, String> { Ok(None) }
        fn write_prop(&mut self, _: &str, _: Option<&str>) -> Result<(), String> { Ok(()) }
        fn gm_list(&mut self, _: &str) -> Result<(String, String), String> {
            Ok((
                "Current mode: custom\n".to_string(),
                "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:false,Fps:60,Loading Boost Duration:-1]}]".to_string(),
            ))
        }
        fn gm_dump(&mut self, _: &str) -> Result<String, String> {
            self.dump_calls += 1;
            self.dump_outputs.pop_front().unwrap_or_else(|| {
                Ok("[Name:com.mobile.legends Modes: {}]".to_string())
            })
        }
        fn gm_exec(&mut self, args: &[String]) -> Result<(), String> {
            self.exec_calls.push(args.to_vec());
            if self.fail_narrow_disable && args.iter().any(|a| a == "disable") {
                return Err("narrow disable unsupported".to_string());
            }
            Ok(())
        }
        fn gm_restore(&mut self, _: &str, _: &GameModeConfigSnapshot) -> Result<(), String> { Ok(()) }
        fn get_nice_ioprio(&mut self, _: i32) -> Result<(i32, i32), String> { Ok((0, 0)) }
        fn set_nice_ioprio(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> { Ok(()) }
        fn verify_thread_ticks(&mut self, _: u32, _: i32, _: u64, _: u64) -> bool { true }
    }

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b_start_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let mut jm = JournalManager::open_or_safe_mode(&tmp_dir.join("journal.json"));

    // Seed a stale ExternalOverride journal entry for gamemanager:com.mobile.legends
    let gm_live = std::cell::RefCell::new("original".to_string());
    jm.write_controlled_with_ops(
        "gamemanager:com.mobile.legends",
        JournalKind::PersistentAndroidSetting,
        "downscale:0.90",
        None,
        || Ok(gm_live.borrow().clone()),
        |v| {
            *gm_live.borrow_mut() = v.to_string();
            Ok(())
        },
    )
    .unwrap();
    jm.mark_external_override("gamemanager:com.mobile.legends");
    assert_eq!(
        jm.entry_ownership_state("gamemanager:com.mobile.legends"),
        Some(OwnershipState::ExternalOverride)
    );

    let game = GameProfileEntry {
        package: "com.mobile.legends".to_string(),
        display_name: "MLBB".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: "unity".to_string(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: GlDriverMode::Default,
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: None, // Desired 100% native
    };

    // Simulated restart: fresh MacroOrchestrator (empty active_downscale!)
    let mut orch = MacroOrchestrator::with_tx_dir(tmp_dir.join("gm_tx"));
    let mut ops = MockGmOps::default();
    ops.dump_outputs.push_back(Ok(
        "[Name:com.mobile.legends Current mode: standard Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:false,Fps:-1,Loading Boost Duration:-1]}]".to_string(),
    ));
    ops.dump_outputs.push_back(Ok(
        "[Name:com.mobile.legends Current mode: standard Modes: {4=[Game Mode:4,Scaling:1.0,Use Angle:false,Fps:-1,Loading Boost Duration:-1]}]".to_string(),
    ));
    let errs = orch.reconcile_persistent_on_startup_with_games(&mut jm, &[game.clone()], &mut ops);
    assert!(errs.is_empty(), "expected clean startup revert, got {:?}", errs);
    assert!(orch.is_downscale_clean_cached("com.mobile.legends"));
    assert_eq!(ops.exec_calls.len(), 1);
    assert_eq!(
        ops.exec_calls[0],
        vec!["game", "set", "--downscale", "disable", "com.mobile.legends"]
    );

    // Ordinary reconcile ticks after KnownClean cache MUST NOT re-invoke dumpsys game
    let dumps_after_clean = ops.dump_calls;
    let mut caps = MacroCapabilities {
        gamemanager_downscale_available: true,
        ..Default::default()
    };
    let mcfg = garnet_fas::config::MacroConfig::default();
    for _ in 0..3 {
        let mut ctx = MacroReconcileContext {
            disable_all_tweaks: false,
            tier: ActivationTier::Autonomous,
            error_safe_mode: false,
            active_system_profile: SystemProfileMode::Gaming,
            thermal_limited: false,
            active_game: Some((&game, 1000)),
            tier1_tids: vec![],
            macro_cfg: &mcfg,
            macro_caps: &mut caps,
        };
        let _ = orch.reconcile(&mut jm, &mut ops, &mut ctx);
    }
    assert_eq!(ops.dump_calls, dumps_after_clean, "clean cache must suppress dumpsys game");

    // Explicit 100% profile update invalidates clean cache & clears stale ExternalOverride suppression
    orch.invalidate_downscale_clean_cache("com.mobile.legends");
    assert!(!orch.is_downscale_clean_cached("com.mobile.legends"));
    ops.dump_outputs.push_back(Ok(
        "[Name:com.mobile.legends Current mode: standard Modes: {4=[Game Mode:4,Scaling:1.0,Use Angle:false,Fps:-1,Loading Boost Duration:-1]}]".to_string(),
    ));
    let errs2 = orch.reconcile_native_downscale_games(&[game], &mut ops);
    assert!(errs2.is_empty());
    assert_eq!(ops.dump_calls, dumps_after_clean + 1);
    assert!(orch.is_downscale_clean_cached("com.mobile.legends"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b_preserves_unrelated_settings_on_narrow_and_fallback_reset() {
    use garnet_fas::macro_orch::per_app::{
        revert_gamemanager_downscale_to_native_with_ops, DownscaleRevertOutcome,
    };
    use std::cell::RefCell;

    // 1. Narrow reset preserves fps=60 and verifies readback
    let dumps = RefCell::new(std::collections::VecDeque::from([
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:false,Fps:60,Loading Boost Duration:-1]}]".to_string()),
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Use Angle:false,Fps:60,Loading Boost Duration:-1]}]".to_string()),
    ]));
    let cmds = RefCell::new(Vec::<Vec<String>>::new());
    let out = revert_gamemanager_downscale_to_native_with_ops(
        "com.mobile.legends",
        |_| dumps.borrow_mut().pop_front().unwrap(),
        |args| {
            cmds.borrow_mut().push(args.to_vec());
            Ok(())
        },
    );
    assert_eq!(out, DownscaleRevertOutcome::CleanVerified);
    assert_eq!(
        *cmds.borrow(),
        vec![vec!["game", "set", "--downscale", "disable", "--fps", "60", "com.mobile.legends"]]
    );

    // 2. Narrow reset fails -> safe fallback preconditions pass -> reset + reapply fps + full readback
    //    (No unpreservable explicit Use Angle key in this fallback-eligible snapshot.)
    let dumps = RefCell::new(std::collections::VecDeque::from([
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60,Loading Boost Duration:-1]}]".to_string()),
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:60,Loading Boost Duration:-1]}]".to_string()),
    ]));
    let cmds = RefCell::new(Vec::<Vec<String>>::new());
    let out = revert_gamemanager_downscale_to_native_with_ops(
        "com.mobile.legends",
        |_| dumps.borrow_mut().pop_front().unwrap(),
        |args| {
            cmds.borrow_mut().push(args.to_vec());
            if cmds.borrow().len() == 1 {
                Err("narrow disable unsupported".to_string())
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(out, DownscaleRevertOutcome::CleanVerified);
    assert_eq!(
        *cmds.borrow(),
        vec![
            vec!["game", "set", "--downscale", "disable", "--fps", "60", "com.mobile.legends"],
            vec!["game", "reset", "com.mobile.legends"],
            vec!["game", "set", "--fps", "60", "com.mobile.legends"],
            vec!["game", "mode", "custom", "com.mobile.legends"],
        ]
    );
}

#[test]
fn test_stage1b_blocks_broad_reset_when_unrelated_setting_unpreservable() {
    use garnet_fas::macro_orch::per_app::{
        revert_gamemanager_downscale_to_native_with_ops, DownscaleRevertOutcome,
    };
    use std::cell::RefCell;

    let cmds = RefCell::new(Vec::<Vec<String>>::new());
    let out = revert_gamemanager_downscale_to_native_with_ops(
        "com.mobile.legends",
        |_| {
            Ok("[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:true,Fps:60,Loading Boost Duration:5000,CustomVendorFlag:xyz]}]".to_string())
        },
        |args| {
            cmds.borrow_mut().push(args.to_vec());
            Err("narrow disable failed".to_string())
        },
    );
    match out {
        DownscaleRevertOutcome::BlockedUnpreservable { fields, .. } => {
            assert!(fields.iter().any(|f| f.contains("useAngle=true")));
            assert!(fields.iter().any(|f| f.contains("loadingBoostDuration=5000")));
            assert!(fields.iter().any(|f| f.contains("CustomVendorFlag=xyz")));
        }
        other => panic!("expected BlockedUnpreservable, got {:?}", other),
    }
    assert!(
        cmds.borrow().iter().all(|c| !c.iter().any(|a| a == "reset")),
        "broad `cmd game reset` MUST NOT execute when unpreservable settings exist"
    );
}

#[test]
fn test_stage1b_readback_classification_unknown_never_cached_and_backoff() {
    use garnet_fas::macro_orch::per_app::{parse_dumpsys_game_readback, GameManagerReadback};
    use garnet_fas::macro_orch::{MacroOps, MacroOrchestrator};
    use garnet_fas::macro_orch::per_app::GameModeConfigSnapshot;
    use garnet_fas::types::GlDriverMode;

    // Classification checks
    assert_eq!(
        parse_dumpsys_game_readback("com.mobile.legends", "[Name:com.mobile.legends Modes: {}]"),
        GameManagerReadback::KnownClean
    );
    assert!(matches!(
        parse_dumpsys_game_readback(
            "com.mobile.legends",
            "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]"
        ),
        GameManagerReadback::KnownOverride(_)
    ));
    assert!(matches!(
        parse_dumpsys_game_readback("com.mobile.legends", ""),
        GameManagerReadback::Unknown(_)
    ));
    assert!(matches!(
        parse_dumpsys_game_readback("com.mobile.legends", "[Name:com.other.game Modes: {}]"),
        GameManagerReadback::Unknown(_)
    ));
    assert!(matches!(
        parse_dumpsys_game_readback(
            "com.mobile.legends",
            "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:notanumber]}]"
        ),
        GameManagerReadback::Unknown(_)
    ));

    // Bounded backoff & never caching Unknown as clean
    struct SeqDumpOps {
        seq: std::collections::VecDeque<Result<String, String>>,
        calls: usize,
    }
    impl MacroOps for SeqDumpOps {
        fn read_sysfs(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_sysfs(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_setting(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_setting(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_prop(&mut self, _: &str) -> Result<Option<String>, String> { Ok(None) }
        fn write_prop(&mut self, _: &str, _: Option<&str>) -> Result<(), String> { Ok(()) }
        fn gm_list(&mut self, _: &str) -> Result<(String, String), String> { Err("unused".into()) }
        fn gm_dump(&mut self, _: &str) -> Result<String, String> {
            self.calls += 1;
            self.seq.pop_front().unwrap_or_else(|| Err("dumpsys failed".into()))
        }
        fn gm_exec(&mut self, _: &[String]) -> Result<(), String> { Ok(()) }
        fn gm_restore(&mut self, _: &str, _: &GameModeConfigSnapshot) -> Result<(), String> { Ok(()) }
        fn get_nice_ioprio(&mut self, _: i32) -> Result<(i32, i32), String> { Ok((0, 0)) }
        fn set_nice_ioprio(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> { Ok(()) }
        fn verify_thread_ticks(&mut self, _: u32, _: i32, _: u64, _: u64) -> bool { true }
    }

    let game = GameProfileEntry {
        package: "com.mobile.legends".to_string(),
        display_name: "MLBB".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: "unity".to_string(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: GlDriverMode::Default,
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: None,
    };

    let tmp_s1b1 = std::env::temp_dir().join(format!("garnet_s1b_backoff_tx_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_s1b1);
    let mut orch = MacroOrchestrator::with_tx_dir(tmp_s1b1.clone());
    let mut ops = SeqDumpOps {
        seq: std::collections::VecDeque::from([
            Err("dumpsys error".to_string()),
            Ok("[Name:com.mobile.legends Modes: {}]".to_string()),
        ]),
        calls: 0,
    };
    let _ = orch.reconcile_native_downscale_games(&[game.clone()], &mut ops);
    assert_eq!(ops.calls, 1);
    assert!(!orch.is_downscale_clean_cached("com.mobile.legends"));
    assert!(orch.is_downscale_reset_pending("com.mobile.legends"));

    // Next immediate tick is cooled down by bounded backoff (no subprocess call)
    let _ = orch.reconcile_native_downscale_games(&[game.clone()], &mut ops);
    assert_eq!(ops.calls, 1, "backoff must suppress immediate retry");

    // Following tick succeeds with KnownClean and caches clean state
    let _ = orch.reconcile_native_downscale_games(&[game], &mut ops);
    assert_eq!(ops.calls, 2);
    assert!(orch.is_downscale_clean_cached("com.mobile.legends"));
    assert!(!orch.is_downscale_reset_pending("com.mobile.legends"));
    let _ = std::fs::remove_dir_all(&tmp_s1b1);
}

#[test]
fn test_stage1b1_parser_multiline_delimiters_conflicts_and_multi_modes() {
    use garnet_fas::macro_orch::per_app::{parse_dumpsys_game_readback, GameManagerReadback};

    // 1. Multiline indented package section parses as KnownOverride (not KnownClean)
    let multiline = "com.mobile.legends:\n  downscaleFactor: 0.90\n  fps: 60\ncom.other.app:\n  downscaleFactor: 0.60\n";
    match parse_dumpsys_game_readback("com.mobile.legends", multiline) {
        GameManagerReadback::KnownOverride(st) => {
            assert_eq!(st.downscale.as_deref(), Some("0.90"));
            assert_eq!(st.effective_fps(), Some("60"));
        }
        other => panic!("expected KnownOverride for multiline section, got {:?}", other),
    }

    // Bare header-only line MUST return Unknown (never KnownClean!)
    assert!(matches!(
        parse_dumpsys_game_readback("com.mobile.legends", "com.mobile.legends:\n"),
        GameManagerReadback::Unknown(_)
    ));

    // 2. Truncated / unbalanced delimiters MUST return Unknown
    assert!(matches!(
        parse_dumpsys_game_readback(
            "com.mobile.legends",
            "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9]"
        ),
        GameManagerReadback::Unknown(_)
    ));
    assert!(matches!(
        parse_dumpsys_game_readback(
            "com.mobile.legends",
            "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9}"
        ),
        GameManagerReadback::Unknown(_)
    ));

    // 3. Conflicting duplicate Scaling fields MUST return Unknown
    assert!(matches!(
        parse_dumpsys_game_readback(
            "com.mobile.legends",
            "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9,Scaling:1.0]}]"
        ),
        GameManagerReadback::Unknown(_)
    ));

    // 4. Multiple Modes entries stored separately so clean mode 2 does NOT hide mode 4 downscale
    let multi = "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60], 2=[Game Mode:2,Scaling:1.0]}]";
    match parse_dumpsys_game_readback("com.mobile.legends", multi) {
        GameManagerReadback::KnownOverride(st) => {
            assert!(st.has_active_downscale(), "mode 4 downscale must NOT be hidden by mode 2");
            assert_eq!(st.modes.len(), 2);
            assert_eq!(st.modes["custom"].downscale.as_deref(), Some("0.90"));
            assert_eq!(st.modes["custom"].fps.as_deref(), Some("60"));
            assert_eq!(st.modes["performance"].downscale, None);
        }
        other => panic!("expected KnownOverride for multi-mode, got {:?}", other),
    }
    let multi_rev = "[Name:com.mobile.legends Modes: {2=[Game Mode:2,Scaling:1.0], 4=[Game Mode:4,Scaling:0.9]}]";
    match parse_dumpsys_game_readback("com.mobile.legends", multi_rev) {
        GameManagerReadback::KnownOverride(st) => {
            assert!(st.has_active_downscale());
            assert_eq!(st.modes["custom"].downscale.as_deref(), Some("0.90"));
        }
        other => panic!("expected KnownOverride for reversed multi-mode, got {:?}", other),
    }
}

#[test]
fn test_stage1b1_preservation_mismatch_retained_across_retries() {
    use garnet_fas::macro_orch::per_app::{
        revert_gamemanager_downscale_to_native_with_tx, DownscaleRevertOutcome, RealGmTxOps,
    };
    use std::cell::RefCell;

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_retain_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut tx_ops = RealGmTxOps;

    // Attempt 1: narrow clears downscale but drops fps=60 -> PendingRetry retaining expected snapshot
    let dumps1 = RefCell::new(std::collections::VecDeque::from([
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]".to_string()),
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:-1]}]".to_string()),
    ]));
    let out1 = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir,
        &mut tx_ops,
        None,
        |_| dumps1.borrow_mut().pop_front().unwrap(),
        |_| Ok(()),
    );
    let saved_exp = match out1 {
        DownscaleRevertOutcome::PendingRetry { expected: Some(e), .. } => e,
        other => panic!("expected PendingRetry with saved snapshot, got {:?}", other),
    };
    assert_eq!(saved_exp.effective_fps(), Some("60"));

    // Attempt 2: live still shows NO downscale AND missing fps=60 (and reapply fails to restore it)
    // MUST NOT short-circuit to CleanVerified!
    let out2 = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir,
        &mut tx_ops,
        Some(&saved_exp),
        |_| Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:-1]}]".to_string()),
        |_| Err("reapply failed".to_string()),
    );
    assert!(
        matches!(out2, DownscaleRevertOutcome::PendingRetry { expected: Some(_), .. }),
        "retry with missing preserved fps MUST stay PendingRetry, got {:?}",
        out2
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_durable_tx_fail_before_write_crash_recovery_corrupt_and_delete_fail() {
    use garnet_fas::macro_orch::per_app::{
        gm_tx_file_path, revert_gamemanager_downscale_to_native_with_tx, DownscaleRevertOutcome,
        GameManagerTxRecord, GmTxOps, RealGmTxOps, GM_TX_SCHEMA_VERSION,
    };
    use garnet_fas::macro_orch::{MacroOps, MacroOrchestrator};
    use garnet_fas::macro_orch::per_app::GameModeConfigSnapshot;
    use garnet_fas::types::GlDriverMode;
    use std::cell::RefCell;

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_tx_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // A. Transaction write failure BEFORE mutation -> ZERO GameManager commands execute!
    struct FailWriteTxOps;
    impl GmTxOps for FailWriteTxOps {
        fn write_atomic_tx(&mut self, _: &std::path::Path, _: &str, _: &GameManagerTxRecord) -> Result<(), String> {
            Err("simulated fsync/rename failure".to_string())
        }
        fn load_tx(&mut self, _: &std::path::Path, _: &str) -> Result<Option<GameManagerTxRecord>, String> {
            Ok(None)
        }
        fn list_tx_packages(&mut self, _: &std::path::Path) -> Result<Vec<String>, String> { Ok(vec![]) }
        fn remove_tx(&mut self, _: &std::path::Path, _: &str) -> Result<(), String> { Ok(()) }
    }
    let cmds = RefCell::new(Vec::<Vec<String>>::new());
    let mut fail_tx = FailWriteTxOps;
    let out_fail = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir,
        &mut fail_tx,
        None,
        |_| Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]".to_string()),
        |args| {
            cmds.borrow_mut().push(args.to_vec());
            Ok(())
        },
    );
    assert!(matches!(out_fail, DownscaleRevertOutcome::PendingRetry { .. }));
    assert!(cmds.borrow().is_empty(), "NO GameManager command may execute if durable tx write fails!");

    // B. Crash/restart recovery: persist tx during attempt 1 (fps lost), then fresh MacroOrchestrator
    //    reloads tx from disk and refuses CleanVerified until fps=60 + mode=custom verify clean.
    let mut real_tx = RealGmTxOps;
    let dumps_crash = RefCell::new(std::collections::VecDeque::from([
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]".to_string()),
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:-1]}]".to_string()),
    ]));
    let out_pre_crash = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir,
        &mut real_tx,
        None,
        |_| dumps_crash.borrow_mut().pop_front().unwrap(),
        |_| Ok(()),
    );
    assert!(matches!(out_pre_crash, DownscaleRevertOutcome::PendingRetry { .. }));
    assert!(gm_tx_file_path(&tmp_dir, "com.mobile.legends").exists());

    struct RecoveryOps {
        dumps: std::collections::VecDeque<Result<String, String>>,
        cmds: Vec<Vec<String>>,
    }
    impl MacroOps for RecoveryOps {
        fn read_sysfs(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_sysfs(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_setting(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_setting(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_prop(&mut self, _: &str) -> Result<Option<String>, String> { Ok(None) }
        fn write_prop(&mut self, _: &str, _: Option<&str>) -> Result<(), String> { Ok(()) }
        fn gm_list(&mut self, _: &str) -> Result<(String, String), String> { Err("unused".into()) }
        fn gm_dump(&mut self, _: &str) -> Result<String, String> {
            self.dumps.pop_front().unwrap_or_else(|| Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:60]}]".to_string()))
        }
        fn gm_exec(&mut self, args: &[String]) -> Result<(), String> {
            self.cmds.push(args.to_vec());
            Ok(())
        }
        fn gm_restore(&mut self, _: &str, _: &GameModeConfigSnapshot) -> Result<(), String> { Ok(()) }
        fn get_nice_ioprio(&mut self, _: i32) -> Result<(i32, i32), String> { Ok((0, 0)) }
        fn set_nice_ioprio(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> { Ok(()) }
        fn verify_thread_ticks(&mut self, _: u32, _: i32, _: u64, _: u64) -> bool { true }
    }

    let game = GameProfileEntry {
        package: "com.mobile.legends".to_string(),
        display_name: "MLBB".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: "unity".to_string(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: GlDriverMode::Default,
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: None,
    };

    let mut restarted = MacroOrchestrator::with_tx_dir(tmp_dir.clone());
    let mut jm = garnet_fas::journal::JournalManager::open_or_safe_mode(&tmp_dir.join("j.json"));
    let mut rec_ops = RecoveryOps {
        dumps: std::collections::VecDeque::from([
            Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:-1]}]".to_string()),
        ]),
        cmds: vec![],
    };
    let errs = restarted.reconcile_persistent_on_startup_with_games(&mut jm, &[game.clone()], &mut rec_ops);
    assert!(!errs.is_empty());
    assert!(!restarted.is_downscale_clean_cached("com.mobile.legends"));
    assert!(gm_tx_file_path(&tmp_dir, "com.mobile.legends").exists());

    // Now post-restart live readback restores fps=60 + mode=custom -> tx deleted & cached clean!
    let mut rec_ops_ok = RecoveryOps {
        dumps: std::collections::VecDeque::from([
            Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:60]}]".to_string()),
        ]),
        cmds: vec![],
    };
    let _ = restarted.reconcile_native_downscale_games(&[game.clone()], &mut rec_ops_ok); // backoff tick
    let errs_ok = restarted.reconcile_native_downscale_games(&[game.clone()], &mut rec_ops_ok);
    assert!(errs_ok.is_empty(), "got {:?}", errs_ok);
    assert!(restarted.is_downscale_clean_cached("com.mobile.legends"));
    assert!(!gm_tx_file_path(&tmp_dir, "com.mobile.legends").exists());

    // C. Corrupt / unsupported schema / mismatched package tx -> Unknown, NO clean cache, NO broad reset
    let bad_dir = tmp_dir.join("bad_tx");
    std::fs::create_dir_all(&bad_dir).unwrap();
    for (name, content) in [
        ("com.corrupt.game.tx.json", "{not valid json"),
        (
            "com.badver.game.tx.json",
            r#"{"schema_version":99,"package":"com.badver.game","phase":"narrow_disabling","expected_snapshot":null}"#,
        ),
        (
            "com.mismatch.game.tx.json",
            &format!(
                r#"{{"schema_version":{},"package":"com.other.game","phase":"narrow_disabling","expected_snapshot":null}}"#,
                GM_TX_SCHEMA_VERSION
            ),
        ),
    ] {
        std::fs::write(bad_dir.join(name), content).unwrap();
    }
    let mut bad_orch = MacroOrchestrator::with_tx_dir(bad_dir.clone());
    let mut bad_ops = RecoveryOps { dumps: Default::default(), cmds: vec![] };
    let bad_errs = bad_orch.load_pending_downscale_transactions_with_ops(&mut real_tx);
    assert_eq!(bad_errs.len(), 3);
    for pkg in ["com.corrupt.game", "com.badver.game", "com.mismatch.game"] {
        let g = GameProfileEntry { package: pkg.to_string(), ..game.clone() };
        let _ = bad_orch.reconcile_native_downscale_games(&[g], &mut bad_ops);
        assert!(!bad_orch.is_downscale_clean_cached(pkg));
    }
    assert!(bad_ops.cmds.iter().all(|c| !c.iter().any(|a| a == "reset")));

    // D. Delete failure after verification -> returns PendingRetry and retains record
    struct FailRemoveTxOps(RealGmTxOps);
    impl GmTxOps for FailRemoveTxOps {
        fn write_atomic_tx(&mut self, d: &std::path::Path, p: &str, r: &GameManagerTxRecord) -> Result<(), String> {
            self.0.write_atomic_tx(d, p, r)
        }
        fn load_tx(&mut self, d: &std::path::Path, p: &str) -> Result<Option<GameManagerTxRecord>, String> {
            self.0.load_tx(d, p)
        }
        fn list_tx_packages(&mut self, d: &std::path::Path) -> Result<Vec<String>, String> {
            self.0.list_tx_packages(d)
        }
        fn remove_tx(&mut self, _: &std::path::Path, _: &str) -> Result<(), String> {
            Err("simulated unlink EPERM".to_string())
        }
    }
    let del_dir = tmp_dir.join("del_fail");
    let mut del_tx = FailRemoveTxOps(RealGmTxOps);
    let dumps_del = RefCell::new(std::collections::VecDeque::from([
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]".to_string()),
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:60]}]".to_string()),
    ]));
    let out_del = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &del_dir,
        &mut del_tx,
        None,
        |_| dumps_del.borrow_mut().pop_front().unwrap(),
        |_| Ok(()),
    );
    assert!(matches!(out_del, DownscaleRevertOutcome::PendingRetry { .. }));
    assert!(gm_tx_file_path(&del_dir, "com.mobile.legends").exists());

    // After deletion failure, a fresh MacroOrchestrator using the same transaction dir MUST
    // load the retained record, safely re-verify it, delete it, and cache clean!
    let mut del_restarted = MacroOrchestrator::with_tx_dir(del_dir.clone());
    let mut jm_del = garnet_fas::journal::JournalManager::open_or_safe_mode(&tmp_dir.join("j_del.json"));
    let mut del_reverify_ops = RecoveryOps {
        dumps: std::collections::VecDeque::from([
            Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:60]}]".to_string()),
        ]),
        cmds: vec![],
    };
    let del_errs = del_restarted.reconcile_persistent_on_startup_with_games(
        &mut jm_del,
        &[game.clone()],
        &mut del_reverify_ops,
    );
    assert!(del_errs.is_empty(), "expected clean re-verification after delete fail, got {:?}", del_errs);
    assert!(del_restarted.is_downscale_clean_cached("com.mobile.legends"));
    assert!(!gm_tx_file_path(&del_dir, "com.mobile.legends").exists());
    assert!(del_reverify_ops.cmds.is_empty());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_final_aosp_outer_wrapper_validation() {
    use garnet_fas::macro_orch::per_app::{parse_dumpsys_game_readback, GameManagerReadback};
    use garnet_fas::macro_orch::{MacroOps, MacroOrchestrator};
    use garnet_fas::macro_orch::per_app::GameModeConfigSnapshot;
    use garnet_fas::types::GlDriverMode;

    let bad_inputs = [
        "[Name:com.mobile.legends Modes: {}",
        "[Name:com.mobile.legends Modes: {}]]",
        "[Name:com.mobile.legends Modes: {} garbage]",
        "[Name:com.mobile.legends Modes: {}] trailing",
        "[Name:com.mobile.legends UnknownField:123 Modes: {}]",
    ];

    struct StaticDumpOps(&'static str);
    impl MacroOps for StaticDumpOps {
        fn read_sysfs(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_sysfs(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_setting(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_setting(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_prop(&mut self, _: &str) -> Result<Option<String>, String> { Ok(None) }
        fn write_prop(&mut self, _: &str, _: Option<&str>) -> Result<(), String> { Ok(()) }
        fn gm_list(&mut self, _: &str) -> Result<(String, String), String> { Err("unused".into()) }
        fn gm_dump(&mut self, _: &str) -> Result<String, String> { Ok(self.0.to_string()) }
        fn gm_exec(&mut self, _: &[String]) -> Result<(), String> { Ok(()) }
        fn gm_restore(&mut self, _: &str, _: &GameModeConfigSnapshot) -> Result<(), String> { Ok(()) }
        fn get_nice_ioprio(&mut self, _: i32) -> Result<(i32, i32), String> { Ok((0, 0)) }
        fn set_nice_ioprio(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> { Ok(()) }
        fn verify_thread_ticks(&mut self, _: u32, _: i32, _: u64, _: u64) -> bool { true }
    }

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_aosp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let game = GameProfileEntry {
        package: "com.mobile.legends".to_string(),
        display_name: "MLBB".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: "unity".to_string(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: GlDriverMode::Default,
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: None,
    };

    for (idx, raw) in bad_inputs.iter().enumerate() {
        assert!(
            matches!(
                parse_dumpsys_game_readback("com.mobile.legends", raw),
                GameManagerReadback::Unknown(_)
            ),
            "malformed AOSP wrapper '{}' MUST return Unknown",
            raw
        );
        let mut orch = MacroOrchestrator::with_tx_dir(tmp_dir.join(format!("case_{}", idx)));
        let mut ops = StaticDumpOps(raw);
        let _ = orch.reconcile_native_downscale_games(&[game.clone()], &mut ops);
        assert!(
            !orch.is_downscale_clean_cached("com.mobile.legends"),
            "malformed AOSP wrapper '{}' MUST NOT enter clean cache",
            raw
        );
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_final_unknown_active_mode_blocks_broad_reset_and_mode_loss_after_reset() {
    use garnet_fas::macro_orch::per_app::{
        revert_gamemanager_downscale_to_native_with_tx, DownscaleRevertOutcome, RealGmTxOps,
    };
    use std::cell::RefCell;

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_unkmode_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut tx_ops = RealGmTxOps;

    // 1. Absent `Current mode` with `custom` and `performance` mode entries:
    //    narrow disable may run, broad `cmd game reset` MUST return BlockedUnpreservable (0 reset cmds)!
    for (idx, raw) in [
        "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]",
        "[Name:com.mobile.legends Modes: {2=[Game Mode:2,Scaling:0.9]}]",
    ]
    .iter()
    .enumerate()
    {
        let cmds = RefCell::new(Vec::<Vec<String>>::new());
        let out = revert_gamemanager_downscale_to_native_with_tx(
            "com.mobile.legends",
            &tmp_dir.join(format!("unk_fail_{}", idx)),
            &mut tx_ops,
            None,
            |_| Ok((*raw).to_string()),
            |args| {
                cmds.borrow_mut().push(args.to_vec());
                Err("narrow disable failed".to_string())
            },
        );
        assert!(
            matches!(
                out,
                DownscaleRevertOutcome::BlockedUnpreservable { ref fields, .. }
                    if fields.iter().any(|f| f == "active_mode=unknown")
            ),
            "expected BlockedUnpreservable for unknown active_mode on '{}', got {:?}",
            raw,
            out
        );
        assert!(
            cmds.borrow().iter().all(|c| !c.iter().any(|a| a == "reset")),
            "broad `cmd game reset` MUST NOT execute when active_mode is unknown"
        );
    }

    // 2. Narrow exit-0 leaving stale downscale with unknown active_mode MUST NOT trigger broad reset
    let cmds_stale = RefCell::new(Vec::<Vec<String>>::new());
    let out_stale = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir.join("unk_stale"),
        &mut tx_ops,
        None,
        |_| Ok("[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]".to_string()),
        |args| {
            cmds_stale.borrow_mut().push(args.to_vec());
            Ok(())
        },
    );
    assert!(matches!(out_stale, DownscaleRevertOutcome::PendingRetry { .. }));
    assert!(
        cmds_stale.borrow().iter().all(|c| !c.iter().any(|a| a == "reset")),
        "preserved_fields_still_intact must NOT pass unknown active_mode into broad reset"
    );

    // 3. Losing `performance` mode after broad reset MUST NOT return CleanVerified
    let dumps_perf_lost = RefCell::new(std::collections::VecDeque::from([
        Ok("[Name:com.mobile.legends Current mode: performance Modes: {2=[Game Mode:2,Scaling:0.9]}]".to_string()),
        Ok("[Name:com.mobile.legends Current mode: performance Modes: {2=[Game Mode:2,Scaling:0.9]}]".to_string()),
        Ok("[Name:com.mobile.legends Modes: {}]".to_string()),
    ]));
    let out_perf_lost = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir.join("perf_lost"),
        &mut tx_ops,
        None,
        |_| dumps_perf_lost.borrow_mut().pop_front().unwrap(),
        |_| Ok(()),
    );
    assert!(matches!(out_perf_lost, DownscaleRevertOutcome::PendingRetry { .. }));

    // 4. Losing `custom` mode after broad reset MUST NOT return CleanVerified
    let dumps_custom_lost = RefCell::new(std::collections::VecDeque::from([
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]".to_string()),
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]".to_string()),
        Ok("[Name:com.mobile.legends Current mode: standard Modes: {4=[Game Mode:4,Scaling:1.0,Fps:60]}]".to_string()),
    ]));
    let out_custom_lost = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir.join("custom_lost"),
        &mut tx_ops,
        None,
        |_| dumps_custom_lost.borrow_mut().pop_front().unwrap(),
        |_| Ok(()),
    );
    assert!(matches!(out_custom_lost, DownscaleRevertOutcome::PendingRetry { .. }));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_final_flat_current_mode_and_preservation() {
    use garnet_fas::macro_orch::per_app::{
        parse_dumpsys_game_readback, revert_gamemanager_downscale_to_native_with_tx,
        DownscaleRevertOutcome, GameManagerReadback, RealGmTxOps,
    };
    use std::cell::RefCell;

    let flat_perf = "com.mobile.legends:\n  Current mode: performance\n  downscaleFactor: 0.90\n  fps: 60\n";
    match parse_dumpsys_game_readback("com.mobile.legends", flat_perf) {
        GameManagerReadback::KnownOverride(st) => {
            assert_eq!(st.active_mode.as_deref(), Some("performance"));
            assert_eq!(st.downscale.as_deref(), Some("0.90"));
            assert_eq!(st.effective_fps(), Some("60"));
        }
        other => panic!("expected KnownOverride for flat Current mode, got {:?}", other),
    }

    // Duplicate/conflicting and empty Current mode in flat format MUST return Unknown
    assert!(matches!(
        parse_dumpsys_game_readback(
            "com.mobile.legends",
            "com.mobile.legends:\n  Current mode: performance\n  Current mode: custom\n  downscaleFactor: 0.90\n"
        ),
        GameManagerReadback::Unknown(_)
    ));
    assert!(matches!(
        parse_dumpsys_game_readback(
            "com.mobile.legends",
            "com.mobile.legends:\n  Current mode:\n  downscaleFactor: 0.90\n"
        ),
        GameManagerReadback::Unknown(_)
    ));

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_flat_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut tx_ops = RealGmTxOps;
    let flat_clean = "com.mobile.legends:\n  Current mode: performance\n  downscaleFactor: 1.00\n  fps: 60\n";

    // 1. Failed narrow -> broad reset + reapply fps (no disable) + reapply mode performance
    let dumps_fail = RefCell::new(std::collections::VecDeque::from([
        Ok(flat_perf.to_string()),
        Ok(flat_clean.to_string()),
    ]));
    let cmds_fail = RefCell::new(Vec::<Vec<String>>::new());
    let out_fail = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir.join("flat_fail"),
        &mut tx_ops,
        None,
        |_| dumps_fail.borrow_mut().pop_front().unwrap(),
        |args| {
            let idx = cmds_fail.borrow().len();
            cmds_fail.borrow_mut().push(args.to_vec());
            if idx == 0 {
                Err("narrow disable unsupported".to_string())
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(out_fail, DownscaleRevertOutcome::CleanVerified);
    assert_eq!(
        *cmds_fail.borrow(),
        vec![
            vec!["game", "set", "--downscale", "disable", "--fps", "60", "com.mobile.legends"],
            vec!["game", "reset", "com.mobile.legends"],
            vec!["game", "set", "--fps", "60", "com.mobile.legends"],
            vec!["game", "mode", "performance", "com.mobile.legends"],
        ]
    );

    // 2. Exit-0 stale downscale -> broad reset + reapply fps (no disable) + reapply mode performance
    let dumps_stale = RefCell::new(std::collections::VecDeque::from([
        Ok(flat_perf.to_string()),
        Ok(flat_perf.to_string()),
        Ok(flat_clean.to_string()),
    ]));
    let cmds_stale = RefCell::new(Vec::<Vec<String>>::new());
    let out_stale = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir.join("flat_stale"),
        &mut tx_ops,
        None,
        |_| dumps_stale.borrow_mut().pop_front().unwrap(),
        |args| {
            cmds_stale.borrow_mut().push(args.to_vec());
            Ok(())
        },
    );
    assert_eq!(out_stale, DownscaleRevertOutcome::CleanVerified);
    assert_eq!(
        *cmds_stale.borrow(),
        vec![
            vec!["game", "set", "--downscale", "disable", "--fps", "60", "com.mobile.legends"],
            vec!["game", "reset", "com.mobile.legends"],
            vec!["game", "set", "--fps", "60", "com.mobile.legends"],
            vec!["game", "mode", "performance", "com.mobile.legends"],
        ]
    );

    // 3. Flat overrides with absent Current mode (unknown active mode) -> blocks broad reset
    let cmds_nomode = RefCell::new(Vec::<Vec<String>>::new());
    let out_nomode = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir.join("flat_nomode"),
        &mut tx_ops,
        None,
        |_| Ok("com.mobile.legends:\n  downscaleFactor: 0.90\n  fps: 60\n".to_string()),
        |args| {
            cmds_nomode.borrow_mut().push(args.to_vec());
            Err("narrow failed".to_string())
        },
    );
    assert!(matches!(
        out_nomode,
        DownscaleRevertOutcome::BlockedUnpreservable { ref fields, .. }
            if fields.iter().any(|f| f == "active_mode=unknown")
    ));
    assert!(cmds_nomode.borrow().iter().all(|c| !c.iter().any(|a| a == "reset")));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_final_strict_modes_body_parsing() {
    use garnet_fas::macro_orch::per_app::{parse_dumpsys_game_readback, GameManagerReadback};
    use garnet_fas::macro_orch::{MacroOps, MacroOrchestrator};
    use garnet_fas::macro_orch::per_app::GameModeConfigSnapshot;
    use garnet_fas::types::GlDriverMode;

    let bad_bodies = [
        "[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9] garbage}]",
        "[Name:com.mobile.legends Current mode: custom Modes: {garbage 4=[Game Mode:4,Scaling:0.9]}]",
        "[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9]; 2=[Game Mode:2]}]",
        "[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9],}]",
        "[Name:com.mobile.legends Current mode: custom Modes: {2=[Game Mode:4,Scaling:0.9]}]",
        "[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9], unexpected}]",
    ];

    struct BadOps(&'static str, Vec<Vec<String>>);
    impl MacroOps for BadOps {
        fn read_sysfs(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_sysfs(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_setting(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_setting(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_prop(&mut self, _: &str) -> Result<Option<String>, String> { Ok(None) }
        fn write_prop(&mut self, _: &str, _: Option<&str>) -> Result<(), String> { Ok(()) }
        fn gm_list(&mut self, _: &str) -> Result<(String, String), String> { Err("unused".into()) }
        fn gm_dump(&mut self, _: &str) -> Result<String, String> { Ok(self.0.to_string()) }
        fn gm_exec(&mut self, args: &[String]) -> Result<(), String> {
            self.1.push(args.to_vec());
            Ok(())
        }
        fn gm_restore(&mut self, _: &str, _: &GameModeConfigSnapshot) -> Result<(), String> { Ok(()) }
        fn get_nice_ioprio(&mut self, _: i32) -> Result<(i32, i32), String> { Ok((0, 0)) }
        fn set_nice_ioprio(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> { Ok(()) }
        fn verify_thread_ticks(&mut self, _: u32, _: i32, _: u64, _: u64) -> bool { true }
    }

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_mbody_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let game = GameProfileEntry {
        package: "com.mobile.legends".to_string(),
        display_name: "MLBB".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: "unity".to_string(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: GlDriverMode::Default,
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: None,
    };

    for (idx, raw) in bad_bodies.iter().enumerate() {
        assert!(
            matches!(
                parse_dumpsys_game_readback("com.mobile.legends", raw),
                GameManagerReadback::Unknown(_)
            ),
            "invalid Modes body '{}' MUST return Unknown",
            raw
        );
        let mut orch = MacroOrchestrator::with_tx_dir(tmp_dir.join(format!("mb_{}", idx)));
        let mut ops = BadOps(raw, vec![]);
        let _ = orch.reconcile_native_downscale_games(&[game.clone()], &mut ops);
        assert!(!orch.is_downscale_clean_cached("com.mobile.legends"));
        assert!(ops.1.is_empty(), "Unknown Modes body MUST execute zero commands");
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_final_explicit_use_angle_boolean_preservation() {
    use garnet_fas::macro_orch::per_app::{
        parse_dumpsys_game_readback, verify_preserved_after_disable, GameManagerReadback,
    };

    let orig_rb = parse_dumpsys_game_readback(
        "com.mobile.legends",
        "[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:false,Fps:60]}]",
    );
    let GameManagerReadback::KnownOverride(orig) = orig_rb else {
        panic!("expected KnownOverride");
    };
    assert_eq!(orig.use_angle, Some(false));
    assert_eq!(orig.modes["custom"].use_angle, Some(false));

    // Exact preservation (`Use Angle:false` present) passes
    let post_ok = parse_dumpsys_game_readback(
        "com.mobile.legends",
        "[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Use Angle:false,Fps:60]}]",
    );
    assert!(verify_preserved_after_disable(&orig, &post_ok).is_ok());

    // Omitting explicit `Use Angle:false` MUST FAIL verification (do not treat explicit false as absent!)
    let post_absent = parse_dumpsys_game_readback(
        "com.mobile.legends",
        "[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:60]}]",
    );
    assert!(verify_preserved_after_disable(&orig, &post_absent).is_err());

    // Flipping `false` -> `true` MUST FAIL verification
    let post_flipped = parse_dumpsys_game_readback(
        "com.mobile.legends",
        "[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Use Angle:true,Fps:60]}]",
    );
    assert!(verify_preserved_after_disable(&orig, &post_flipped).is_err());

    // Empty `Modes: {}` (`KnownClean`) MUST NOT silently treat explicit `Use Angle:false` as equivalent
    assert!(verify_preserved_after_disable(&orig, &GameManagerReadback::KnownClean).is_err());

    // Flat `Use Angle:false` alone MUST NEVER return KnownClean
    let flat_ua_false = parse_dumpsys_game_readback(
        "com.mobile.legends",
        "com.mobile.legends:\n  Use Angle: false\n",
    );
    assert!(
        matches!(flat_ua_false, GameManagerReadback::KnownOverride(ref s) if s.use_angle == Some(false)),
        "flat Use Angle:false alone must be KnownOverride, got {:?}",
        flat_ua_false
    );

    // Standard mode with explicit `Use Angle:false` MUST NEVER return KnownClean
    let std_ua_false = parse_dumpsys_game_readback(
        "com.mobile.legends",
        "[Name:com.mobile.legends Current mode: standard Modes: {1=[Game Mode:1,Use Angle:false]}]",
    );
    assert!(
        matches!(
            std_ua_false,
            GameManagerReadback::KnownOverride(ref s)
                if s.modes.get("standard").and_then(|m| m.use_angle) == Some(false)
        ),
        "standard mode with explicit Use Angle:false must be KnownOverride, got {:?}",
        std_ua_false
    );

    // Explicit `Use Angle:false` followed by failed narrow reset MUST block broad `cmd game reset`
    // and MUST NOT enter clean cache.
    use garnet_fas::macro_orch::per_app::{
        revert_gamemanager_downscale_to_native_with_tx, DownscaleRevertOutcome, RealGmTxOps,
    };
    use garnet_fas::macro_orch::{MacroOps, MacroOrchestrator};
    use garnet_fas::macro_orch::per_app::GameModeConfigSnapshot;
    use garnet_fas::types::GlDriverMode;
    use std::cell::RefCell;

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_uafalse_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut tx_ops = RealGmTxOps;
    let cmds = RefCell::new(Vec::<Vec<String>>::new());
    let out = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir.join("tx"),
        &mut tx_ops,
        None,
        |_| {
            Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:false,Fps:60]}]".to_string())
        },
        |args| {
            cmds.borrow_mut().push(args.to_vec());
            Err("narrow disable failed".to_string())
        },
    );
    match out {
        DownscaleRevertOutcome::BlockedUnpreservable { fields, .. } => {
            assert!(
                fields.iter().any(|f| f.contains("useAngle=false")),
                "expected useAngle=false in unpreservable summary, got {:?}",
                fields
            );
        }
        other => panic!("expected BlockedUnpreservable for Use Angle:false, got {:?}", other),
    }
    assert!(
        cmds.borrow().iter().all(|c| !c.iter().any(|a| a == "reset")),
        "broad `cmd game reset` MUST NOT execute when explicit Use Angle:false is present"
    );

    struct BlockUaOps(&'static str, Vec<Vec<String>>);
    impl MacroOps for BlockUaOps {
        fn read_sysfs(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_sysfs(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_setting(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_setting(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_prop(&mut self, _: &str) -> Result<Option<String>, String> { Ok(None) }
        fn write_prop(&mut self, _: &str, _: Option<&str>) -> Result<(), String> { Ok(()) }
        fn gm_list(&mut self, _: &str) -> Result<(String, String), String> { Err("unused".into()) }
        fn gm_dump(&mut self, _: &str) -> Result<String, String> { Ok(self.0.to_string()) }
        fn gm_exec(&mut self, args: &[String]) -> Result<(), String> {
            self.1.push(args.to_vec());
            Err("narrow failed".to_string())
        }
        fn gm_restore(&mut self, _: &str, _: &GameModeConfigSnapshot) -> Result<(), String> { Ok(()) }
        fn get_nice_ioprio(&mut self, _: i32) -> Result<(i32, i32), String> { Ok((0, 0)) }
        fn set_nice_ioprio(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> { Ok(()) }
        fn verify_thread_ticks(&mut self, _: u32, _: i32, _: u64, _: u64) -> bool { true }
    }
    let game = GameProfileEntry {
        package: "com.mobile.legends".to_string(),
        display_name: "MLBB".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: "unity".to_string(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: GlDriverMode::Default,
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: None,
    };
    let mut orch = MacroOrchestrator::with_tx_dir(tmp_dir.join("orch_tx"));
    let mut bops = BlockUaOps(
        "[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Use Angle:false,Fps:60]}]",
        vec![],
    );
    let _ = orch.reconcile_native_downscale_games(&[game], &mut bops);
    assert!(!orch.is_downscale_clean_cached("com.mobile.legends"));
    assert!(bops.1.iter().all(|c| !c.iter().any(|a| a == "reset")));
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_final_durable_tx_dir_creation_and_failure_blocks_mutation() {
    use garnet_fas::macro_orch::per_app::{
        ensure_dir_durable, gm_tx_file_path, revert_gamemanager_downscale_to_native_with_tx,
        DownscaleRevertOutcome, GameManagerTxRecord, GmTxPhase, GmTxOps, RealGmTxOps,
        GM_TX_SCHEMA_VERSION,
    };
    use std::cell::RefCell;

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_txdir_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // 1. Nested non-existent tx dir is created top-down cleanly and atomic tx write leaves no tmp files
    let nested = tmp_dir.join("a").join("b").join("gm_tx");
    ensure_dir_durable(&nested).unwrap();
    assert!(nested.is_dir());

    let mut real_tx = RealGmTxOps;
    let rec = GameManagerTxRecord {
        schema_version: GM_TX_SCHEMA_VERSION,
        package: "com.mobile.legends".to_string(),
        phase: GmTxPhase::PendingReset,
        expected_snapshot: Some(Default::default()),
        last_reason: None,
    };
    real_tx.write_atomic_tx(&nested, "com.mobile.legends", &rec).unwrap();
    assert!(gm_tx_file_path(&nested, "com.mobile.legends").exists());
    let has_tmp = std::fs::read_dir(&nested)
        .unwrap()
        .filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().contains(".tmp."));
    assert!(!has_tmp, "atomic rename must leave no .tmp file");

    // 2. If tx dir establishment fails (path is an existing regular file), ZERO GameManager mutations run
    let file_blocker = tmp_dir.join("not_a_dir");
    std::fs::write(&file_blocker, "blocker").unwrap();
    let cmds = RefCell::new(Vec::<Vec<String>>::new());
    let out = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &file_blocker.join("child"),
        &mut real_tx,
        None,
        |_| Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]".to_string()),
        |args| {
            cmds.borrow_mut().push(args.to_vec());
            Ok(())
        },
    );
    assert!(matches!(out, DownscaleRevertOutcome::PendingRetry { .. }));
    assert!(cmds.borrow().is_empty(), "NO GameManager command may execute if tx dir establishment fails!");

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_active_mode_verification_and_stale_narrow_fallback_reapply() {
    use garnet_fas::macro_orch::per_app::{
        revert_gamemanager_downscale_to_native_with_tx, DownscaleRevertOutcome, RealGmTxOps,
    };
    use std::cell::RefCell;

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_mode_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut tx_ops = RealGmTxOps;

    // 1. Losing `custom` mode (KnownClean or mode=standard) after narrow reset MUST NOT return CleanVerified
    let dumps_lost_mode = RefCell::new(std::collections::VecDeque::from([
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:-1]}]".to_string()),
        Ok("[Name:com.mobile.legends Modes: {}]".to_string()),
    ]));
    let out_lost = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir,
        &mut tx_ops,
        None,
        |_| dumps_lost_mode.borrow_mut().pop_front().unwrap(),
        |_| Ok(()),
    );
    assert!(matches!(out_lost, DownscaleRevertOutcome::PendingRetry { .. }));

    // 2. Narrow exit-0 leaves stale Scaling:0.9 (with preserved fields intact) -> falls through
    //    to `cmd game reset`, reapplies `cmd game set --fps 60` (NO `--downscale disable`),
    //    reapplies `cmd game mode custom`, and verifies full readback!
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let dumps_stale = RefCell::new(std::collections::VecDeque::from([
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]".to_string()),
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]".to_string()),
        Ok("[Name:com.mobile.legends Current mode: custom Modes: {4=[Game Mode:4,Scaling:1.0,Fps:60]}]".to_string()),
    ]));
    let cmds = RefCell::new(Vec::<Vec<String>>::new());
    let out_fb = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tmp_dir,
        &mut tx_ops,
        None,
        |_| dumps_stale.borrow_mut().pop_front().unwrap(),
        |args| {
            let idx = cmds.borrow().len();
            cmds.borrow_mut().push(args.to_vec());
            // Reject `--downscale disable` on the FPS reapply step (cmd index >= 2)!
            if idx >= 2 && args.iter().any(|a| a == "disable") {
                return Err("reapply must NOT re-send --downscale disable".to_string());
            }
            Ok(())
        },
    );
    assert_eq!(out_fb, DownscaleRevertOutcome::CleanVerified);
    assert_eq!(
        *cmds.borrow(),
        vec![
            vec!["game", "set", "--downscale", "disable", "--fps", "60", "com.mobile.legends"],
            vec!["game", "reset", "com.mobile.legends"],
            vec!["game", "set", "--fps", "60", "com.mobile.legends"],
            vec!["game", "mode", "custom", "com.mobile.legends"],
        ]
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_ipc_upsert_persist_failure_rolls_back_and_queues_no_reset() {
    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_ipc_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    // Point games_path to an existing directory so atomic write/rename fails cleanly on all OSes.
    let bad_games_path = tmp_dir.join("games_is_dir");
    std::fs::create_dir_all(&bad_games_path).unwrap();

    let orig_game = GameProfileEntry {
        package: "com.mobile.legends".to_string(),
        display_name: "MLBB".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: "unity".to_string(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: Default::default(),
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: Some(0.90),
    };
    let shared = Arc::new(Mutex::new(SharedDaemonState {
        config: FasConfig::default(),
        games: GamesConfig {
            games: vec![orig_game.clone()],
        },
        config_path: tmp_dir.join("cfg.toml"),
        games_path: bad_games_path,
        snapshot: DaemonSnapshot {
            engine_version: "3.2.3".to_string(),
            protocol_version: PROTOCOL_VERSION,
            timestamp_ms: 0,
            elapsed_realtime_ms: 0,
            device_codename: "garnet".to_string(),
            device_model: "23122PCD1G".to_string(),
            operating_mode: OperatingMode::MonitoringOnly,
            profile: FasProfile::Gaming,
            controller_state: ControllerState::Idle,
            bottleneck: BottleneckClass::Unknown,
            bottleneck_signals: BottleneckSignals::default(),
            active_game: None,
            frame: FrameMetrics::default(),
            cpu: CpuTelemetry::default(),
            gpu: GpuTelemetry::default(),
            thermal: ThermalTelemetry::default(),
            actuation: ActuationPlan::default(),
            resource_ownership: vec![],
            observer_status: String::new(),
            ebpf_status: String::new(),
            daemon_rss_kb: 0,
            daemon_cpu_pct: 0.0,
            daemon_affinity: None,
            session_recording: false,
            last_error: None,
            observer_backend: String::new(),
            ebpf_fallback_reason: None,
            activation_tier: Default::default(),
            system_profile_mode: Default::default(),
            active_system_profile: Default::default(),
            disable_all_tweaks: false,
            screen_state: Default::default(),
            journal_summary: Default::default(),
            macro_caps: Default::default(),
            thermal_zone: Default::default(),
            session_recording_mode: Default::default(),
        },
        hardware: HardwareCapabilitiesReport {
            codename: "garnet".to_string(),
            model: "23122PCD1G".to_string(),
            android_version: "16".to_string(),
            kernel_version: "5.10.272".to_string(),
            is_garnet_verified: true,
            policy0_available: false,
            policy4_available: false,
            uclamp_supported: false,
            core_ctl_supported: false,
            kgsl_available: false,
            surfaceflinger_available: false,
            ebpf_uprobe_prereqs: false,
            btf_available: false,
            selinux_mode: "Enforcing".to_string(),
            cpu_topology: CpuTopologyInfo::default(),
        },
        sessions: Vec::new(),
        scorecards: Vec::new(),
        config_dirty: false,
        pending_downscale_resets: Vec::new(),
        force_restore_overrides: false,
        active_session: Default::default(),
        pending_manual_start_pkg: None,
        pending_manual_stop_id: None,
    }));
    let logger = RingLogger::new(None, 20);
    let updated = GameProfileEntry {
        gamemanager_downscale: None,
        ..orig_game.clone()
    };
    let resp = dispatch_request(IpcRequest::UpsertGame { game: updated }, &shared, &logger);
    assert!(matches!(resp, IpcResponse::Err { code, .. } if code == "persist_failed"));

    let st = shared.lock().unwrap();
    assert_eq!(st.games.games[0].gamemanager_downscale, Some(0.90));
    assert!(!st.config_dirty);
    assert!(st.pending_downscale_resets.is_empty());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_pre_launch_idle_retry_under_backoff() {
    use garnet_fas::macro_orch::{MacroOps, MacroOrchestrator, MacroReconcileContext};
    use garnet_fas::macro_orch::per_app::GameModeConfigSnapshot;
    use garnet_fas::types::{ActivationTier, GlDriverMode, MacroCapabilities, SystemProfileMode};

    struct IdleOps {
        dumps: std::collections::VecDeque<Result<String, String>>,
        calls: usize,
    }
    impl MacroOps for IdleOps {
        fn read_sysfs(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_sysfs(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_setting(&mut self, _: &str) -> Result<String, String> { Err("unused".into()) }
        fn write_setting(&mut self, _: &str, _: &str) -> Result<(), String> { Err("unused".into()) }
        fn read_prop(&mut self, _: &str) -> Result<Option<String>, String> { Ok(None) }
        fn write_prop(&mut self, _: &str, _: Option<&str>) -> Result<(), String> { Ok(()) }
        fn gm_list(&mut self, _: &str) -> Result<(String, String), String> { Err("unused".into()) }
        fn gm_dump(&mut self, _: &str) -> Result<String, String> {
            self.calls += 1;
            self.dumps.pop_front().unwrap_or_else(|| Ok("[Name:com.mobile.legends Modes: {}]".to_string()))
        }
        fn gm_exec(&mut self, _: &[String]) -> Result<(), String> { Ok(()) }
        fn gm_restore(&mut self, _: &str, _: &GameModeConfigSnapshot) -> Result<(), String> { Ok(()) }
        fn get_nice_ioprio(&mut self, _: i32) -> Result<(i32, i32), String> { Ok((0, 0)) }
        fn set_nice_ioprio(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> { Ok(()) }
        fn verify_thread_ticks(&mut self, _: u32, _: i32, _: u64, _: u64) -> bool { true }
    }

    let tmp_dir = std::env::temp_dir().join(format!("garnet_s1b1_idle_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut jm = garnet_fas::journal::JournalManager::open_or_safe_mode(&tmp_dir.join("j.json"));
    let mut orch = MacroOrchestrator::with_tx_dir(tmp_dir.join("tx"));
    let game = GameProfileEntry {
        package: "com.mobile.legends".to_string(),
        display_name: "MLBB".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Gaming,
        monitoring_only: false,
        renderer_hint: "unity".to_string(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: GlDriverMode::Default,
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: None,
    };
    let mut ops = IdleOps {
        dumps: std::collections::VecDeque::from([
            Err("early-boot dumpsys unavailable".to_string()),
            Ok("[Name:com.mobile.legends Modes: {}]".to_string()),
        ]),
        calls: 0,
    };
    let _ = orch.reconcile_persistent_on_startup_with_games(&mut jm, &[game], &mut ops);
    assert_eq!(ops.calls, 1);
    assert!(orch.is_downscale_reset_pending("com.mobile.legends"));

    // Idle reconcile (active_game = None): first tick suppressed by backoff, second tick retries & clears!
    let mcfg = garnet_fas::config::MacroConfig::default();
    let mut caps = MacroCapabilities { gamemanager_downscale_available: true, ..Default::default() };
    let mut ctx = MacroReconcileContext {
        disable_all_tweaks: false,
        tier: ActivationTier::Autonomous,
        error_safe_mode: false,
        active_system_profile: SystemProfileMode::Balanced,
        thermal_limited: false,
        active_game: None,
        tier1_tids: vec![],
        macro_cfg: &mcfg,
        macro_caps: &mut caps,
    };
    let _ = orch.reconcile(&mut jm, &mut ops, &mut ctx);
    assert_eq!(ops.calls, 1, "backoff must apply during idle retry");
    let _ = orch.reconcile(&mut jm, &mut ops, &mut ctx);
    assert_eq!(ops.calls, 2, "pre-launch idle reconcile must retry pending reset");
    assert!(orch.is_downscale_clean_cached("com.mobile.legends"));
    assert!(!orch.is_downscale_reset_pending("com.mobile.legends"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_final_unknown_orig_active_mode_aosp_never_passes_post_standard() {
    use garnet_fas::macro_orch::per_app::{
        gm_tx_file_path, revert_gamemanager_downscale_to_native_with_tx, DownscaleRevertOutcome,
        RealGmTxOps,
    };
    use std::cell::RefCell;

    let tmp_dir =
        std::env::temp_dir().join(format!("garnet_s1b1_unk_aosp_std_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let tx_dir = tmp_dir.join("tx");
    let mut tx_ops = RealGmTxOps;

    let orig_dump = "[Name:com.mobile.legends Modes: {4=[Game Mode:4,Scaling:0.9,Fps:60]}]";
    let post_dump = "[Name:com.mobile.legends Current mode: standard Modes: {4=[Game Mode:4,Scaling:1.0,Fps:60]}]";
    let dumps = RefCell::new(std::collections::VecDeque::from([
        Ok(orig_dump.to_string()),
        Ok(post_dump.to_string()),
    ]));
    let cmds = RefCell::new(Vec::<Vec<String>>::new());

    let out = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tx_dir,
        &mut tx_ops,
        None,
        |_| dumps.borrow_mut().pop_front().unwrap(),
        |args| {
            cmds.borrow_mut().push(args.to_vec());
            Ok(())
        },
    );

    match out {
        DownscaleRevertOutcome::PendingRetry {
            reason,
            expected: Some(exp),
        } => {
            assert!(
                reason.contains("original active_mode was unknown"),
                "unexpected reason: {}",
                reason
            );
            assert_eq!(exp.active_mode, None);
            assert_eq!(exp.effective_fps(), Some("60"));
        }
        other => panic!("expected PendingRetry with retained expected snapshot, got {:?}", other),
    }
    assert!(
        gm_tx_file_path(&tx_dir, "com.mobile.legends").exists(),
        "durable tx file MUST remain after failed preservation verification"
    );
    assert!(
        cmds.borrow().iter().all(|c| !c.iter().any(|a| a == "reset")),
        "broad `cmd game reset` MUST NOT execute"
    );
    assert_eq!(cmds.borrow().len(), 1);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage1b1_final_unknown_orig_active_mode_flat_never_passes_post_standard() {
    use garnet_fas::macro_orch::per_app::{
        gm_tx_file_path, revert_gamemanager_downscale_to_native_with_tx, DownscaleRevertOutcome,
        RealGmTxOps,
    };
    use std::cell::RefCell;

    let tmp_dir =
        std::env::temp_dir().join(format!("garnet_s1b1_unk_flat_std_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let tx_dir = tmp_dir.join("tx");
    let mut tx_ops = RealGmTxOps;

    let orig_dump = "com.mobile.legends:\n  downscaleFactor: 0.90\n  fps: 60\n";
    let post_dump = "com.mobile.legends:\n  Current mode: standard\n  downscaleFactor: 1.00\n  fps: 60\n";
    let dumps = RefCell::new(std::collections::VecDeque::from([
        Ok(orig_dump.to_string()),
        Ok(post_dump.to_string()),
    ]));
    let cmds = RefCell::new(Vec::<Vec<String>>::new());

    let out = revert_gamemanager_downscale_to_native_with_tx(
        "com.mobile.legends",
        &tx_dir,
        &mut tx_ops,
        None,
        |_| dumps.borrow_mut().pop_front().unwrap(),
        |args| {
            cmds.borrow_mut().push(args.to_vec());
            Ok(())
        },
    );

    match out {
        DownscaleRevertOutcome::PendingRetry {
            reason,
            expected: Some(exp),
        } => {
            assert!(
                reason.contains("original active_mode was unknown"),
                "unexpected reason: {}",
                reason
            );
            assert_eq!(exp.active_mode, None);
            assert_eq!(exp.effective_fps(), Some("60"));
        }
        other => panic!("expected PendingRetry with retained expected snapshot, got {:?}", other),
    }
    assert!(
        gm_tx_file_path(&tx_dir, "com.mobile.legends").exists(),
        "durable tx file MUST remain after failed preservation verification"
    );
    assert!(
        cmds.borrow().iter().all(|c| !c.iter().any(|a| a == "reset")),
        "broad `cmd game reset` MUST NOT execute"
    );
    assert_eq!(cmds.borrow().len(), 1);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_stage2a_cooling_device_strict_compute_allowlist() {
    // Exact allowed names
    for name in [
        "thermal-cpufreq-0",
        "thermal-cpufreq-1",
        "thermal-devfreq-0",
        "gpu",
        "cpu-cluster0",
        "cpu-cluster1",
    ] {
        assert!(should_include_cooling_device(name), "must allow {}", name);
    }
    // pause-cpu<0-7> and cpu-hotplug<0-7>
    for d in '0'..='7' {
        assert!(should_include_cooling_device(&format!("pause-cpu{}", d)));
        assert!(should_include_cooling_device(&format!("cpu-hotplug{}", d)));
    }
    // thermal-pause-<1-2 uppercase hex>
    for h in ["0", "7", "9", "A", "F", "00", "0F", "1A", "FF"] {
        assert!(
            should_include_cooling_device(&format!("thermal-pause-{}", h)),
            "must allow thermal-pause-{}",
            h
        );
    }
    // Excluded non-compute devices, near matches, malformed suffixes, lowercase hex
    for bad in [
        "ddr-cdev",
        "display-fps",
        "panel0-backlight",
        "battery",
        "ufs",
        "cx",
        "cdsp",
        "modem",
        "sdr",
        "pa",
        "mmw",
        "wlan",
        "pause-cpu8",
        "pause-cpu",
        "pause-cpu01",
        "cpu-hotplug8",
        "cpu-hotplug",
        "cpu-hotplug00",
        "thermal-pause-",
        "thermal-pause-0a",
        "thermal-pause-ff",
        "thermal-pause-100",
        "thermal-pause-GG",
        "thermal-cpufreq-2",
        "thermal-devfreq-1",
        "GPU",
        "gpu0",
        "unknown-cdev",
    ] {
        assert!(!should_include_cooling_device(bad), "must exclude {}", bad);
    }
}

#[test]
fn test_stage2a_supervisor_freshness_grace_and_120s_unchanged_diag() {
    use garnet_fas::thermal::supervisor::{SupervisorInput, ThermalSupervisor};
    use garnet_fas::types::{SensorFreshnessState, ThermalSupervisorState};

    let cfg = FasConfig::default().thermal;
    let mut sup = ThermalSupervisor::new();
    let base = |now_ms, cv, cc, gv, gc, sv, sc, bv, bc| SupervisorInput {
        now_ms,
        cpu_valid: cv,
        cpu_c: cc,
        gpu_valid: gv,
        gpu_c: gc,
        skin_valid: sv,
        skin_c: sc,
        battery_valid: bv,
        battery_c: bc,
        compute_cooling_active: false,
        gpu_thermal_pwrlevel: 0,
    };

    // During 3000ms startup grace, missing first samples stay Observing (no Emergency Brake).
    let d0 = sup.evaluate(base(0, false, 0.0, false, 0.0, false, 0.0, false, 0.0), &cfg);
    assert_eq!(d0.supervisor_state, ThermalSupervisorState::Observing);
    assert!(d0.startup_grace_active);
    assert!(!d0.emergency_brake_active);
    assert!(d0.boost_escalation_frozen);
    assert!(d0.optional_dplus_blocked);
    assert!(d0
        .domain_freshness
        .iter()
        .all(|f| f.state == SensorFreshnessState::Observing));

    // Immediate chassis emergency (skin >= 47.5) STILL fires during startup grace.
    let mut sup_grace_em = ThermalSupervisor::new();
    let dg = sup_grace_em.evaluate(
        base(100, false, 0.0, false, 0.0, true, 47.5, false, 0.0),
        &cfg,
    );
    assert!(dg.emergency_brake_active);
    assert_eq!(dg.supervisor_state, ThermalSupervisorState::EmergencyBrake);

    // After startup grace with no valid first sample -> Unavailable + Emergency Brake.
    let d_unavail = sup.evaluate(
        base(3_000, false, 0.0, false, 0.0, false, 0.0, false, 0.0),
        &cfg,
    );
    assert!(d_unavail.emergency_brake_active);
    assert_eq!(d_unavail.unavailable_domains.len(), 4);

    // Freshness bands: Fresh -> Estimated (1-2 fail) -> Stale (3-5s) -> Unavailable (>5s or 3 fails)
    let mut s = ThermalSupervisor::new();
    let _ = s.evaluate(base(0, true, 55.0, true, 50.0, true, 38.0, true, 35.0), &cfg);
    let df = s.evaluate(
        base(3_000, true, 55.0, true, 50.0, true, 38.0, true, 35.0),
        &cfg,
    );
    assert_eq!(df.supervisor_state, ThermalSupervisorState::Normal);
    assert!(df
        .domain_freshness
        .iter()
        .all(|f| f.state == SensorFreshnessState::Fresh));

    // 1 transient failure within 3s -> Estimated (last_valid_ms unchanged)
    let de1 = s.evaluate(
        base(3_800, false, 0.0, true, 50.0, true, 38.0, true, 35.0),
        &cfg,
    );
    let cpu_f = de1.domain_freshness.iter().find(|f| f.domain == "cpu").unwrap();
    assert_eq!(cpu_f.state, SensorFreshnessState::Estimated);
    assert_eq!(cpu_f.last_valid_ms, Some(3_000));
    assert_eq!(cpu_f.consecutive_failures, 1);
    assert!(!de1.emergency_brake_active);

    // Age > 3000ms and <= 5000ms with < 3 failures -> Stale (freezes escalation, no Emergency Brake)
    let ds = s.evaluate(
        base(6_500, false, 0.0, true, 50.0, true, 38.0, true, 35.0),
        &cfg,
    );
    let cpu_s = ds.domain_freshness.iter().find(|f| f.domain == "cpu").unwrap();
    assert_eq!(cpu_s.state, SensorFreshnessState::Stale);
    assert_eq!(cpu_s.consecutive_failures, 2);
    assert!(!ds.emergency_brake_active);
    assert!(ds.boost_escalation_frozen);
    assert!(ds.optional_dplus_blocked);
    assert_eq!(ds.supervisor_state, ThermalSupervisorState::StaleHold);

    // 3rd consecutive failure -> Unavailable + immediate Emergency Brake
    let du = s.evaluate(
        base(7_000, false, 0.0, true, 50.0, true, 38.0, true, 35.0),
        &cfg,
    );
    let cpu_u = du.domain_freshness.iter().find(|f| f.domain == "cpu").unwrap();
    assert_eq!(cpu_u.state, SensorFreshnessState::Unavailable);
    assert_eq!(cpu_u.consecutive_failures, 3);
    assert!(du.emergency_brake_active);

    // Recovery resets failure counter and updates last_valid_ms
    let dr = s.evaluate(
        base(7_500, true, 55.0, true, 50.0, true, 38.0, true, 35.0),
        &cfg,
    );
    let cpu_r = dr.domain_freshness.iter().find(|f| f.domain == "cpu").unwrap();
    assert_eq!(cpu_r.state, SensorFreshnessState::Fresh);
    assert_eq!(cpu_r.consecutive_failures, 0);
    assert_eq!(cpu_r.last_valid_ms, Some(7_500));

    // 120s unchanged reading -> diagnostic Estimated ONLY, never Stale or Emergency Brake
    let mut s120 = ThermalSupervisor::new();
    let _ = s120.evaluate(base(0, true, 55.0, true, 50.0, true, 38.0, true, 35.0), &cfg);
    for t in (2_000..=124_000).step_by(2_000) {
        let d = s120.evaluate(base(t, true, 55.0, true, 50.0, true, 38.0, true, 35.0), &cfg);
        assert!(!d.emergency_brake_active);
        assert!(d.stale_domains.is_empty());
        if t >= 120_000 {
            assert!(d.unchanged_diagnostic_count >= 1);
            assert!(d
                .domain_freshness
                .iter()
                .all(|f| f.state == SensorFreshnessState::Fresh));
        }
    }
}

#[test]
fn test_stage2a_immediate_triggers_independent_persistence_and_release_dwell() {
    use garnet_fas::thermal::supervisor::{SupervisorInput, ThermalSupervisor};

    let cfg = FasConfig::default().thermal;
    let ok = |now_ms| SupervisorInput {
        now_ms,
        cpu_valid: true,
        cpu_c: 60.0,
        gpu_valid: true,
        gpu_c: 55.0,
        skin_valid: true,
        skin_c: 40.0,
        battery_valid: true,
        battery_c: 36.0,
        compute_cooling_active: false,
        gpu_thermal_pwrlevel: 0,
    };

    // 1. All immediate undebounced triggers fire on first poll
    for mut inp in [
        { let mut i = ok(4_000); i.compute_cooling_active = true; i },
        { let mut i = ok(4_000); i.gpu_thermal_pwrlevel = 1; i },
        { let mut i = ok(4_000); i.skin_c = 47.5; i },
        { let mut i = ok(4_000); i.battery_c = 44.5; i },
    ] {
        let mut s = ThermalSupervisor::new();
        let _ = s.evaluate(ok(0), &cfg);
        inp.now_ms = 4_000;
        assert!(s.evaluate(inp, &cfg).emergency_brake_active);
    }

    // 2. CPU/GPU temp-only critical requires independent >=3 polls AND >=1500ms
    let mut s = ThermalSupervisor::new();
    let _ = s.evaluate(ok(0), &cfg);
    let _ = s.evaluate(ok(3_100), &cfg);
    // Alternating CPU and GPU spikes must NOT combine
    let mut c1 = ok(4_000); c1.cpu_c = 86.0;
    assert!(!s.evaluate(c1, &cfg).emergency_brake_active);
    let mut g1 = ok(4_800); g1.gpu_c = 82.0;
    assert!(!s.evaluate(g1, &cfg).emergency_brake_active);
    let mut c2 = ok(5_600); c2.cpu_c = 87.0;
    assert!(!s.evaluate(c2, &cfg).emergency_brake_active);

    // 3 valid GPU polls across only 1000ms (< 1500ms) -> still NOT triggered
    let mut s_gpu = ThermalSupervisor::new();
    let _ = s_gpu.evaluate(ok(0), &cfg);
    let _ = s_gpu.evaluate(ok(3_100), &cfg);
    for t in [4_000, 4_500, 5_000] {
        let mut g = ok(t); g.gpu_c = 83.0;
        assert!(!s_gpu.evaluate(g, &cfg).emergency_brake_active);
    }
    // 4th poll at 5_500 (elapsed 1500ms, polls 4 >= 3) -> TRIGGERS!
    let mut g4 = ok(5_500); g4.gpu_c = 83.0;
    assert!(s_gpu.evaluate(g4, &cfg).emergency_brake_active);

    // 3. Emergency release dwell: >=3 valid polls AND >=3000ms with all domains <= release thresholds
    let mut cool = ok(6_500); cool.gpu_c = 77.0; // exact GPU release threshold
    assert!(s_gpu.evaluate(cool, &cfg).emergency_brake_active); // poll 1/3, 0ms
    cool.now_ms = 8_000;
    assert!(s_gpu.evaluate(cool, &cfg).emergency_brake_active); // poll 2/3, 1500ms
    // Spike above release resets dwell
    let mut blip = ok(9_000); blip.gpu_c = 77.1;
    assert!(s_gpu.evaluate(blip, &cfg).emergency_brake_active);
    // Restart dwell from 10_000 -> 13_000
    for (t, expect_em) in [(10_000, true), (11_500, true), (12_999, true), (13_000, false)] {
        let mut c = ok(t); c.gpu_c = 77.0;
        assert_eq!(
            s_gpu.evaluate(c, &cfg).emergency_brake_active,
            expect_em,
            "at t={}",
            t
        );
    }
}

#[test]
fn test_stage2a_unknown_and_memory_never_escalate_cpu_uclamp() {
    use garnet_fas::controller::classifier::evaluate_bottleneck_signals;

    let cfg = FasConfig::default();
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);
    let frame_stressed = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        avg_fps: 95.0,
        missed_deadline_ratio: 0.25,
        fast_missed_deadline_ratio: 0.30,
        p95_frame_time_ms: 14.0,
        fast_p95_frame_time_ms: 14.0,
        frame_time_variance_ms2: 9.0,
        ..Default::default()
    };
    let cpu_uncorroborated = CpuTelemetry {
        big_util_pct: 52.0,
        total_util_pct: 48.0,
        max_big_core_util_pct: 60.0,
        single_core_saturated: false,
        ..Default::default()
    };
    let gpu_idle = GpuTelemetry {
        available: true,
        util_pct: 40.0,
        ..Default::default()
    };
    let th_ok = ThermalTelemetry {
        cpu_max_c: 60.0,
        gpu_max_c: 55.0,
        skin_c: 39.0,
        battery_c: 35.0,
        sensor_confidence: MetricConfidence::Measured,
        ..Default::default()
    };

    // Uncorroborated residual stall MUST classify as Unknown (not MemoryOrBandwidthLimited or CpuBound)
    let (cls, _) = evaluate_bottleneck_signals(
        &frame_stressed,
        &cpu_uncorroborated,
        &gpu_idle,
        &th_ok,
        &cfg.thermal,
        tuning.sensitivity,
    );
    assert_eq!(cls, BottleneckClass::Unknown);

    // Neither AdpfPid nor DiscreteTiers may escalate CPU uclamp on Unknown
    use garnet_fas::types::ControlLawMode;
    for mode in [ControlLawMode::AdpfPid, ControlLawMode::DiscreteTiers] {
        let mut ctrl = FasController::default();
        ctrl.set_control_mode(mode);
        for i in 0..8 {
            let d = ctrl.step(
                10_000 + i * 1_000,
                OperatingMode::Adaptive,
                true,
                false,
                tuning,
                &cfg.thermal,
                &cfg.hardware,
                &frame_stressed,
                &cpu_uncorroborated,
                &gpu_idle,
                &th_ok,
            );
            assert_eq!(
                d.actuation.target_uclamp_min, 0,
                "mode {:?} escalated uclamp on Unknown",
                mode
            );
        }
    }
}

#[test]
fn test_stage2b_compiled_ebpf_object_has_dropped_events_map_and_relocs() {
    use garnet_fas::observer::ebpf_uprobe::{
        build_bpf_map_lookup_attr, parse_bpf_object, validate_dropped_events_map_spec,
        DroppedEventsTracker,
    };

    let obj_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("ebpf")
        .join("frame_uprobe.o");
    let bytes = std::fs::read(&obj_path).expect("ebpf/frame_uprobe.o must exist");
    let parsed = parse_bpf_object(&bytes).expect("parse_bpf_object must parse compiled ELF");
    assert!(parsed.prog_section.starts_with("uprobe/"));

    let drop_spec = parsed
        .maps
        .iter()
        .find(|m| m.name == "dropped_events")
        .expect("dropped_events map must be present in ELF");
    validate_dropped_events_map_spec(drop_spec).expect("dropped_events layout must be ARRAY(2),4,8,1");

    assert!(
        parsed
            .relocs
            .iter()
            .any(|r| r.sym_index as usize == drop_spec.sym_index),
        "dropped_events must have an R_BPF_64_64 relocation in uprobe section"
    );

    let attr = build_bpf_map_lookup_attr(42, 0x1000, 0x2000);
    assert_eq!(u32::from_le_bytes(attr[0..4].try_into().unwrap()), 42);
    assert_eq!(u64::from_le_bytes(attr[8..16].try_into().unwrap()), 0x1000);
    assert_eq!(u64::from_le_bytes(attr[16..24].try_into().unwrap()), 0x2000);

    let mut tracker = DroppedEventsTracker::default();
    assert_eq!(tracker.record_cumulative(0), (0, 0, false));
    assert_eq!(tracker.record_cumulative(5), (5, 5, true));
    assert_eq!(tracker.record_cumulative(5), (5, 0, false));
    assert_eq!(tracker.record_cumulative(8), (8, 3, true));
    // Cumulative never regresses on transient 0
    assert_eq!(tracker.record_cumulative(3), (8, 0, false));
}

#[test]
fn test_stage2b_cross_batch_gap_accounting_scene_state_and_sf_limiter() {
    use garnet_fas::observer::stats::{
        CrossBatchGapAccountant, SceneStateTracker, SfAnchorRateLimiter,
    };
    use garnet_fas::types::SceneState;

    let mut acc = CrossBatchGapAccountant::default();
    // Batch 1: 3 frames at 8.33ms
    let b1 = acc.ingest_batch(&[10_000_000, 18_330_000, 26_660_000], 250.0, 0);
    assert_eq!(b1.len(), 2);
    assert_eq!(acc.accepted_count, 2);
    assert_eq!(acc.excluded_gap_count, 0);
    // Empty batch
    assert!(acc.ingest_batch(&[], 250.0, 0).is_empty());
    assert_eq!(acc.empty_batch_count, 1);
    // Batch 2: 500ms cross-batch gap (>250ms threshold) + drop spike -> counted explicitly, never interpolated
    let b2 = acc.ingest_batch(&[526_660_000, 535_000_000], 250.0, 4);
    assert_eq!(b2.len(), 1);
    assert_eq!(acc.excluded_gap_count, 1);
    assert!((acc.excluded_gap_total_ms - 500.0).abs() < 0.01);
    assert!(acc.batch_incomplete);
    assert_eq!(acc.dropped_cumulative, 4);
    assert_eq!(acc.dropped_interval_delta, 4);
    // Timestamp discontinuity
    let _ = acc.ingest_batch(&[100_000_000], 250.0, 4);
    assert_eq!(acc.discontinuity_count, 1);
    // PID change / observer restart reset continuity cleanly
    acc.on_pid_change();
    assert_eq!(acc.last_ts_ns, None);
    acc.on_observer_restart();
    assert!(acc.batch_incomplete);

    // 3-state SceneState: never reaches ActiveGameplay on 1 tick, static, or incomplete batch
    let mut scene = SceneStateTracker::new(3);
    assert_eq!(scene.update(true, false, false, 30, true, false), SceneState::Unknown);
    assert_eq!(scene.update(true, true, true, 30, true, false), SceneState::Transitioning);
    assert_eq!(scene.update(true, true, false, 30, false, false), SceneState::Transitioning);
    assert_eq!(scene.update(true, true, false, 30, true, false), SceneState::Transitioning);
    assert_eq!(scene.update(true, true, false, 30, true, false), SceneState::Transitioning);
    assert_eq!(scene.update(true, true, false, 30, true, false), SceneState::ActiveGameplay);
    // Drop spike demotes back to Unknown
    assert_eq!(scene.update(true, true, false, 30, true, true), SceneState::Unknown);

    // SF anchor rate limiter: 7.5s healthy, 5.0s minimum cooldown on failure (no tight loop)
    let mut rl = SfAnchorRateLimiter::default();
    assert!(rl.should_query(1_000, true));
    rl.record_query(1_000);
    assert!(!rl.should_query(5_000, true));
    assert!(rl.should_query(8_500, true));
    assert!(!rl.should_query(5_999, false));
    assert!(rl.should_query(6_000, false));
}

#[test]
fn test_stage2b_multi_pid_family_preservation_on_primary_flip() {
    use garnet_fas::cpu::uclamp::{preserve_cache_on_primary_pid_change, CachedGameTids};

    let mut cache = CachedGameTids::default();
    cache.primary_pid = 1001;
    cache.primary_start_ticks = 55_000;
    cache.verified_pids.insert(1001, 55_000);
    cache.verified_pids.insert(1002, 55_120);

    // Flip to sibling :UnityKillsMe while original PID 1001 is STILL alive with same start_ticks -> preserve!
    assert!(preserve_cache_on_primary_pid_change(&cache, 1002, 55_120, Some(55_000)));
    // Original PID exited (None) -> do NOT preserve as identical primary
    assert!(!preserve_cache_on_primary_pid_change(&cache, 1002, 55_120, None));
    // Original PID reused with different start_ticks -> do NOT preserve!
    assert!(!preserve_cache_on_primary_pid_change(&cache, 1002, 55_120, Some(99_999)));
}

#[test]
fn test_stage2b_tier_a_and_tier_b_cpu_bound_evidence() {
    use garnet_fas::controller::classifier::{
        evaluate_bottleneck_signals, evaluate_cpu_bound_evidence,
    };
    use garnet_fas::types::CpuBoundEvidenceKind;

    let cfg = FasConfig::default();
    let frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        avg_fps: 92.0,
        missed_deadline_ratio: 0.25,
        fast_missed_deadline_ratio: 0.30,
        p95_frame_time_ms: 14.0,
        fast_p95_frame_time_ms: 14.0,
        ..Default::default()
    };
    let gpu_idle = GpuTelemetry {
        available: true,
        util_pct: 40.0,
        ..Default::default()
    };
    let th_ok = ThermalTelemetry {
        cpu_max_c: 60.0,
        gpu_max_c: 55.0,
        skin_c: 39.0,
        battery_c: 35.0,
        sensor_confidence: MetricConfidence::Measured,
        ..Default::default()
    };

    // Aggregate /proc/stat CPU% alone (no verified runtime ticks) -> Unknown
    let agg_only = CpuTelemetry {
        pressure_evidence_populated: true,
        big_util_pct: 85.0,
        total_util_pct: 80.0,
        max_big_core_util_pct: 95.0,
        single_core_saturated: true,
        verified_game_thread_runtime_delta_ticks: 0,
        ..Default::default()
    };
    assert_eq!(
        evaluate_cpu_bound_evidence(&frame, &agg_only, &gpu_idle, 88.0),
        CpuBoundEvidenceKind::None
    );
    assert_eq!(
        evaluate_bottleneck_signals(&frame, &agg_only, &gpu_idle, &th_ok, &cfg.thermal, 0.5).0,
        BottleneckClass::Unknown
    );

    // Tier A: schedstat runqueue wait ratio >= 0.15 with active game-thread runtime -> CpuBound
    let tier_a_sched = CpuTelemetry {
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 12,
        schedstat_available: true,
        schedstat_wait_delta_ns: 20_000_000,
        schedstat_run_delta_ns: 80_000_000,
        ..Default::default()
    };
    assert_eq!(
        evaluate_cpu_bound_evidence(&frame, &tier_a_sched, &gpu_idle, 88.0),
        CpuBoundEvidenceKind::TierASchedstat
    );
    assert_eq!(
        evaluate_bottleneck_signals(&frame, &tier_a_sched, &gpu_idle, &th_ok, &cfg.thermal, 0.5).0,
        BottleneckClass::CpuBound
    );

    // Tier A: PSI some delta >= 15ms concurrent with game-thread demand -> CpuBound
    let tier_a_psi = CpuTelemetry {
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 8,
        psi_available: true,
        psi_cpu_some_delta_us: 18_000,
        ..Default::default()
    };
    assert_eq!(
        evaluate_cpu_bound_evidence(&frame, &tier_a_psi, &gpu_idle, 88.0),
        CpuBoundEvidenceKind::TierAPsiWithDemand
    );

    // Tier B: single field-39 LITTLE observation is NOT enough; 3 consecutive observations qualify
    let one_little = CpuTelemetry {
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 5,
        tier1_little_core_streak: 1,
        ..Default::default()
    };
    assert_eq!(
        evaluate_cpu_bound_evidence(&frame, &one_little, &gpu_idle, 88.0),
        CpuBoundEvidenceKind::None
    );
    let sustained_little = CpuTelemetry {
        tier1_little_core_streak: 3,
        tier1_little_core_sustained: true,
        ..one_little
    };
    assert_eq!(
        evaluate_cpu_bound_evidence(&frame, &sustained_little, &gpu_idle, 88.0),
        CpuBoundEvidenceKind::TierBLittleCoreSustained
    );

    // Ring-buffer drop spike invalidates CPU-bound classification
    let mut dropped_frame = frame.clone();
    dropped_frame.batch_incomplete = true;
    assert_eq!(
        evaluate_cpu_bound_evidence(&dropped_frame, &tier_a_sched, &gpu_idle, 88.0),
        CpuBoundEvidenceKind::None
    );
}

#[test]
fn test_stage3_obs_seq_ts_dedup_scene_gate_and_display_hz_cap() {
    use garnet_fas::types::SceneState;

    let cfg = FasConfig::default();
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);
    let mut ctrl = FasController::default();

    let cpu_ok = CpuTelemetry {
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 15,
        schedstat_available: true,
        schedstat_wait_delta_ns: 25_000_000,
        schedstat_run_delta_ns: 75_000_000,
        big_util_pct: 80.0,
        max_big_core_util_pct: 90.0,
        ..Default::default()
    };
    let gpu_ok = GpuTelemetry {
        available: true,
        util_pct: 45.0,
        ..Default::default()
    };
    let th_ok = ThermalTelemetry {
        cpu_max_c: 60.0,
        gpu_max_c: 55.0,
        skin_c: 39.0,
        battery_c: 35.0,
        sensor_confidence: MetricConfidence::Measured,
        ..Default::default()
    };

    // Valid obs seq=10, ts=10_000
    let f1 = FrameMetrics {
        timestamp_ms: 10_000,
        recent_frame_seq_end: 10,
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        effective_target_fps: 120,
        display_refresh_valid: true,
        display_refresh_hz: 120.0,
        fast_p95_frame_time_ms: 13.0,
        fast_missed_deadline_ratio: 0.25,
        scene_state: SceneState::ActiveGameplay,
        ..Default::default()
    };
    let d1 = ctrl.step(
        10_000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &f1,
        &cpu_ok,
        &gpu_ok,
        &th_ok,
    );
    assert!(d1.actuation.target_uclamp_min > 0);
    let integral_after_1 = ctrl.pid_state().integral;

    // Duplicate obs.seq=10 MUST be rejected without integrating twice
    let d_dup = ctrl.step(
        10_250,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &f1,
        &cpu_ok,
        &gpu_ok,
        &th_ok,
    );
    assert_eq!(d_dup.actuation.reason, "stale_duplicate_obs_seq");
    assert_eq!(ctrl.duplicate_obs_rejected_count, 1);
    assert!((ctrl.pid_state().integral - integral_after_1).abs() < 1e-6);

    // Out-of-order obs.ts_ms=9_500 (< 10_000) with newer seq=11 MUST also be rejected
    let mut f_ooo = f1.clone();
    f_ooo.recent_frame_seq_end = 11;
    f_ooo.timestamp_ms = 9_500;
    let d_ooo = ctrl.step(
        10_500,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &f_ooo,
        &cpu_ok,
        &gpu_ok,
        &th_ok,
    );
    assert_eq!(d_ooo.actuation.reason, "out_of_order_obs_ts");
    assert_eq!(ctrl.out_of_order_obs_rejected_count, 1);

    // Transitioning scene releases boost and refuses escalation
    let mut f_trans = f1.clone();
    f_trans.recent_frame_seq_end = 12;
    f_trans.timestamp_ms = 11_000;
    f_trans.scene_state = SceneState::Transitioning;
    let d_trans = ctrl.step(
        11_000,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &f_trans,
        &cpu_ok,
        &gpu_ok,
        &th_ok,
    );
    assert_eq!(d_trans.actuation.reason, "scene_transitioning");
    assert_eq!(d_trans.actuation.target_uclamp_min, 0);

    // Actual 60 Hz display caps 120 Hz target so 16.0 ms frame is Stable (NOT stressed against 8.33 ms!)
    let mut f60 = f1.clone();
    f60.recent_frame_seq_end = 13;
    f60.timestamp_ms = 11_500;
    f60.display_refresh_valid = true;
    f60.display_refresh_hz = 60.0;
    f60.fast_p95_frame_time_ms = 16.0;
    f60.fast_missed_deadline_ratio = 0.0;
    let d60 = ctrl.step(
        11_500,
        OperatingMode::Adaptive,
        true,
        false,
        tuning,
        &cfg.thermal,
        &cfg.hardware,
        &f60,
        &cpu_ok,
        &gpu_ok,
        &th_ok,
    );
    assert_eq!(d60.bottleneck, BottleneckClass::Stable);
    assert_eq!(d60.actuation.target_uclamp_min, 0);
}

#[test]
fn test_stage4_centralized_actuator_emergency_gate_dplus_block_and_abi() {
    use garnet_fas::cpu::uclamp::{sched_attr_abi_size, EXPECTED_SCHED_ATTR_SIZE};

    // 1. Linux 5.10 sched_attr ABI size must remain 0x38 (56 bytes)
    assert_eq!(sched_attr_abi_size(), EXPECTED_SCHED_ATTR_SIZE);
    assert_eq!(EXPECTED_SCHED_ATTR_SIZE, 0x38);

    // 2. Default config keeps all optional D+ actuators disabled
    let cfg = FasConfig::default();
    assert!(!cfg.hardware.allow_core_ctl_min_cpus);
    assert!(!cfg.hardware.allow_gpu_min_freq);
    assert!(!cfg.macro_orch.enable_walt_tuning);
    assert!(!cfg.macro_orch.enable_ufs_tuning);
    assert!(!cfg.macro_orch.enable_thread_priority);

    // 3. Emergency Brake flag forces immediate restore even if state wasn't ThermalLimited
    let mut arbiter = HardwareArbiter::new();
    let mut backend = MockHardwareBackend::default();
    let gpu = GpuTelemetry {
        available: true,
        max_freq_hz: 940_000_000,
        ..Default::default()
    };
    let mut plan_on = ActuationPlan {
        target_uclamp_min: 320,
        applied_uclamp_min: 320,
        ..Default::default()
    };
    let _ = arbiter.apply_with_readback(
        &mut backend,
        OperatingMode::Adaptive,
        false,
        true,
        ControllerState::CpuRequest,
        &mut plan_on,
        &cfg.hardware,
        &gpu,
        Some(1234),
        &["UnityMain".to_string()],
    );
    assert!(backend.has_active_overrides());

    let mut plan_em = ActuationPlan {
        target_uclamp_min: 512,
        emergency_brake_active: true,
        ..Default::default()
    };
    let errs = arbiter.apply_with_readback(
        &mut backend,
        OperatingMode::Adaptive,
        false,
        true,
        ControllerState::CpuRequest,
        &mut plan_em,
        &cfg.hardware,
        &gpu,
        Some(1234),
        &["UnityMain".to_string()],
    );
    assert!(errs.is_empty());
    assert!(!backend.has_active_overrides());
    assert_eq!(plan_em.final_target_uclamp_min, 0);

    // 4. optional_dplus_blocked suppresses core_ctl & GPU min_freq even if user opted in
    let mut hw_dplus = cfg.hardware.clone();
    hw_dplus.allow_core_ctl_min_cpus = true;
    hw_dplus.allow_gpu_min_freq = true;
    let mut plan_blocked = ActuationPlan {
        target_uclamp_min: 320,
        big_min_cpus: 4,
        gpu_min_freq_hz: Some(500_000_000),
        optional_dplus_blocked: true,
        ..Default::default()
    };
    let _ = arbiter.apply_with_readback(
        &mut backend,
        OperatingMode::Adaptive,
        false,
        true,
        ControllerState::CpuRequest,
        &mut plan_blocked,
        &hw_dplus,
        &gpu,
        Some(1234),
        &["UnityMain".to_string()],
    );
    assert_eq!(backend.gpu_floor_calls, 0);
    assert_eq!(backend.core_ctl_calls, 0);

    // 5. Idle (no active game PID) triggers zero writes and restores cleanly
    let mut plan_idle = ActuationPlan::default();
    let errs_idle = arbiter.apply_with_readback(
        &mut backend,
        OperatingMode::Adaptive,
        false,
        true,
        ControllerState::Idle,
        &mut plan_idle,
        &cfg.hardware,
        &gpu,
        None,
        &[],
    );
    assert!(errs_idle.is_empty());
    assert!(!backend.has_active_overrides());
}

#[test]
fn test_remediation_fail_closed_unverified_cpu_pressure_never_escalates() {
    use garnet_fas::controller::classifier::evaluate_bottleneck_signals;
    use garnet_fas::types::SceneState;

    let cfg = FasConfig::default();
    let tuning = cfg.profiles.for_profile(FasProfile::Gaming);
    let frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        missed_deadline_ratio: 0.30,
        fast_missed_deadline_ratio: 0.35,
        p95_frame_time_ms: 15.0,
        fast_p95_frame_time_ms: 15.0,
        scene_state: SceneState::ActiveGameplay,
        ..Default::default()
    };
    let cpu_coarse_sat = CpuTelemetry {
        big_util_pct: 92.0,
        total_util_pct: 88.0,
        max_big_core_util_pct: 99.0,
        single_core_saturated: true,
        pressure_evidence_populated: false, // unverified!
        ..Default::default()
    };
    let gpu_idle = GpuTelemetry {
        available: true,
        util_pct: 30.0,
        ..Default::default()
    };
    let th_ok = ThermalTelemetry {
        cpu_max_c: 55.0,
        gpu_max_c: 50.0,
        skin_c: 38.0,
        battery_c: 34.0,
        sensor_confidence: MetricConfidence::Measured,
        ..Default::default()
    };

    let (cls, sigs) =
        evaluate_bottleneck_signals(&frame, &cpu_coarse_sat, &gpu_idle, &th_ok, &cfg.thermal, 0.7);
    assert!(sigs.cpu_saturated);
    assert_eq!(cls, BottleneckClass::Unknown);

    let mut ctrl = FasController::default();
    for i in 0..5 {
        let d = ctrl.step(
            1_000 + i * 750,
            OperatingMode::Adaptive,
            true,
            false,
            tuning,
            &cfg.thermal,
            &cfg.hardware,
            &frame,
            &cpu_coarse_sat,
            &gpu_idle,
            &th_ok,
        );
        assert_eq!(d.actuation.target_uclamp_min, 0);
    }
}

#[test]
fn test_remediation_cpu_pressure_collector_parsers_identity_and_integration() {
    use garnet_fas::controller::classifier::{
        evaluate_bottleneck_signals, evaluate_cpu_bound_evidence,
    };
    use garnet_fas::cpu::pressure::{
        parse_proc_pressure_cpu_some_total_us, parse_proc_schedstat, parse_proc_stat_pressure,
        resolve_app_uid_from_packages_list, CpuPressureCollector, VerifiedThreadTarget,
    };
    use garnet_fas::types::{CpuBoundEvidenceKind, SceneState};

    fn make_stat(pid: u32, comm: &str, utime: u64, stime: u64, start: u64, cpu: u32) -> String {
        // fields 3..=39 (37 fields after ') ')
        let mut f = vec!["R".to_string()];
        for _ in 4..=13 {
            f.push("0".to_string());
        }
        f.push(utime.to_string()); // 14 (idx 11)
        f.push(stime.to_string()); // 15 (idx 12)
        for _ in 16..=21 {
            f.push("0".to_string());
        }
        f.push(start.to_string()); // 22 (idx 19)
        for _ in 23..=38 {
            f.push("0".to_string());
        }
        f.push(cpu.to_string()); // 39 (idx 36)
        format!("{} ({}) {}", pid, comm, f.join(" "))
    }

    // Comm containing spaces AND nested parentheses
    let weird = make_stat(4242, "Unity Main (Render 1)", 100, 25, 55_555, 2);
    let parsed = parse_proc_stat_pressure(&weird).expect("parse weird comm");
    assert_eq!(parsed.pid, 4242);
    assert_eq!(parsed.comm, "Unity Main (Render 1)");
    assert_eq!(parsed.total_runtime_ticks(), 125);
    assert_eq!(parsed.start_ticks, 55_555);
    assert_eq!(parsed.processor, 2);

    assert_eq!(
        parse_proc_schedstat("1000 250 7").unwrap().wait_ns,
        250
    );
    assert_eq!(
        parse_proc_pressure_cpu_some_total_us("some avg10=1.20 avg60=0.80 avg300=0.40 total=12345678\n").unwrap(),
        12_345_678
    );
    assert_eq!(
        resolve_app_uid_from_packages_list("com.other.app 10111 0\ncom.mobile.legends 10428 0 /data/user/0/com.mobile.legends\n", "com.mobile.legends"),
        Some(10428)
    );

    let mut collector = CpuPressureCollector::new(750);
    let target = [VerifiedThreadTarget {
        pid: 1000,
        tid: 1010,
        start_ticks: 90_000,
    }];

    // Sample 1: establishes baseline -> pressure_evidence_populated is still false
    let r1 = collector.sample_with_readers(
        1_000,
        &target,
        |_, _| Some(make_stat(1010, "UnityMain", 100, 20, 90_000, 1)),
        |_, _| Some("1000000 200000 5".to_string()),
        || Some("some avg10=1.0 avg60=1.0 avg300=1.0 total=100000\n".to_string()),
    );
    assert!(!r1.pressure_evidence_populated);

    // Sample 2: valid runtime + schedstat (wait ratio 0.25) + PSI delta (20ms) -> integrated into classifier!
    let r2 = collector.sample_with_readers(
        1_750,
        &target,
        |_, _| Some(make_stat(1010, "UnityMain", 115, 25, 90_000, 1)),
        |_, _| Some("76000000 25200000 12".to_string()),
        || Some("some avg10=2.0 avg60=1.0 avg300=1.0 total=120000\n".to_string()),
    );
    assert!(r2.pressure_evidence_populated);
    assert_eq!(r2.verified_game_thread_runtime_delta_ticks, 20);
    assert!(r2.schedstat_available);
    assert_eq!(r2.schedstat_wait_delta_ns, 25_000_000);
    assert_eq!(r2.schedstat_run_delta_ns, 75_000_000);
    assert_eq!(r2.psi_cpu_some_delta_us, 20_000);
    assert_eq!(r2.tier1_little_core_streak, 2);
    assert!(!r2.tier1_little_core_sustained);

    let mut cpu_tel = CpuTelemetry::default();
    r2.apply_to_telemetry(&mut cpu_tel);
    let frame = FrameMetrics {
        confidence: MetricConfidence::Measured,
        sample_count: 60,
        fast_sample_count: 28,
        target_fps: 120,
        missed_deadline_ratio: 0.25,
        fast_missed_deadline_ratio: 0.30,
        p95_frame_time_ms: 14.0,
        fast_p95_frame_time_ms: 14.0,
        scene_state: SceneState::ActiveGameplay,
        ..Default::default()
    };
    let gpu_idle = GpuTelemetry {
        available: true,
        util_pct: 35.0,
        ..Default::default()
    };
    let th_ok = ThermalTelemetry {
        cpu_max_c: 60.0,
        gpu_max_c: 55.0,
        skin_c: 39.0,
        battery_c: 35.0,
        sensor_confidence: MetricConfidence::Measured,
        ..Default::default()
    };
    let cfg = FasConfig::default();
    assert_eq!(
        evaluate_cpu_bound_evidence(&frame, &cpu_tel, &gpu_idle, 88.0),
        CpuBoundEvidenceKind::TierASchedstat
    );
    assert_eq!(
        evaluate_bottleneck_signals(&frame, &cpu_tel, &gpu_idle, &th_ok, &cfg.thermal, 0.7).0,
        BottleneckClass::CpuBound
    );

    // Sample 3: 3rd consecutive LITTLE core -> sustained = true; schedstat zero-denominator safe
    let r3 = collector.sample_with_readers(
        2_500,
        &target,
        |_, _| Some(make_stat(1010, "UnityMain", 130, 30, 90_000, 2)),
        |_, _| Some("76000000 25200000 12".to_string()),
        || None, // missing PSI
    );
    assert!(r3.tier1_little_core_sustained);
    assert_eq!(r3.tier1_little_core_streak, 3);
    assert!(!r3.psi_available);
    r3.apply_to_telemetry(&mut cpu_tel);
    assert_eq!(
        evaluate_cpu_bound_evidence(&frame, &cpu_tel, &gpu_idle, 88.0),
        CpuBoundEvidenceKind::TierBLittleCoreSustained
    );

    // Moving to BIG core (4) resets LITTLE streak
    let r4 = collector.sample_with_readers(
        3_250,
        &target,
        |_, _| Some(make_stat(1010, "UnityMain", 145, 35, 90_000, 4)),
        |_, _| Some("76000000 25200000 12".to_string()),
        || Some("some total=500000\n".to_string()),
    );
    assert_eq!(r4.tier1_little_core_streak, 0);
    assert!(!r4.tier1_little_core_sustained);

    // Counter regression resets baseline & streak
    let r_reg = collector.sample_with_readers(
        4_000,
        &target,
        |_, _| Some(make_stat(1010, "UnityMain", 10, 5, 90_000, 1)),
        |_, _| None,
        || None,
    );
    assert!(!r_reg.pressure_evidence_populated);
    assert_eq!(r_reg.tier1_little_core_streak, 0);

    // TID reuse (different start_ticks) rejected & cleared
    let r_reuse = collector.sample_with_readers(
        4_750,
        &target,
        |_, _| Some(make_stat(1010, "UnityMain", 500, 100, 99_999, 1)),
        |_, _| None,
        || None,
    );
    assert!(!r_reuse.pressure_evidence_populated);

    // Failed read (thread exit) clears state
    let r_exit = collector.sample_with_readers(5_500, &target, |_, _| None, |_, _| None, || None);
    assert!(!r_exit.pressure_evidence_populated);
    assert_eq!(r_exit.tier1_little_core_streak, 0);

    // PSI without concurrent game runtime demand -> NEVER qualifies for CpuBound
    let psi_no_demand = CpuTelemetry {
        pressure_evidence_populated: true,
        verified_game_thread_runtime_delta_ticks: 0,
        psi_available: true,
        psi_cpu_some_delta_us: 50_000,
        ..Default::default()
    };
    assert_eq!(
        evaluate_cpu_bound_evidence(&frame, &psi_no_demand, &gpu_idle, 88.0),
        CpuBoundEvidenceKind::None
    );
}

#[test]
fn test_remediation_unified_verified_family_uid_and_primary_flip_lifecycle() {
    use garnet_fas::cpu::uclamp::{
        discover_verified_game_family_in_proc, reconcile_primary_pid_transition_with_ops,
        CachedGameTids, TaskRestoreSummary, TrackedTidMap, TrackedTidState,
    };
    use std::collections::{HashMap, HashSet};

    let tmp = std::env::temp_dir().join(format!("garnet_v4_family_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let write_proc = |pid: u32, cmd: &str, uid: u32, start: u64| {
        let d = tmp.join(pid.to_string());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("cmdline"), format!("{}\0", cmd)).unwrap();
        std::fs::write(d.join("status"), format!("Name:\ttest\nUid:\t{}\t{}\t{}\t{}\n", uid, uid, uid, uid)).unwrap();
        let mut f = vec!["S".to_string()];
        for _ in 4..=21 { f.push("0".to_string()); }
        f.push(start.to_string());
        for _ in 23..=39 { f.push("0".to_string()); }
        std::fs::write(d.join("stat"), format!("{} (proc) {}", pid, f.join(" "))).unwrap();
    };

    write_proc(1001, "com.mobile.legends", 10428, 1111);
    write_proc(1002, "com.mobile.legends:UnityKillsMe", 10428, 2222); // outside top-app!
    write_proc(1003, "com.mobile.legends:push", 10428, 3333);         // excluded suffix
    write_proc(1004, "com.mobile.legends:remote", 10428, 4444);       // excluded suffix
    write_proc(1005, "com.mobile.legends:sandboxed_process0", 10428, 5555);
    write_proc(1006, "com.mobile.legends:webview", 10428, 6666);
    write_proc(1007, "com.mobile.legends:UnitySpoof", 99999, 7777);   // spoofed wrong UID!
    write_proc(1008, "com.mobile.legends.clone", 10428, 8888);        // invalid suffix

    let top_app: HashSet<u32> = [1001].into_iter().collect();

    // Missing authoritative UID -> fail closed (empty family)
    let closed = discover_verified_game_family_in_proc(&tmp, "com.mobile.legends", 1001, None, &top_app);
    assert!(closed.verified_pids.is_empty());

    // Authoritative UID present -> accepts ONLY 1001 & 1002 (even though 1002 is outside top-app)
    let fam = discover_verified_game_family_in_proc(&tmp, "com.mobile.legends", 1001, Some(10428), &top_app);
    assert_eq!(fam.pid_set(), [1001, 1002].into_iter().collect::<HashSet<_>>());
    assert_eq!(fam.top_app_pids, [1001].into_iter().collect::<HashSet<_>>());
    assert_eq!(fam.verified_pids.get(&1001), Some(&1111));
    assert_eq!(fam.verified_pids.get(&1002), Some(&2222));

    // Actual primary-PID flip reconciliation: preserve live sibling TID & ownership when old primary stays alive
    let mut cache = CachedGameTids::default();
    cache.primary_pid = 1001;
    cache.primary_start_ticks = 1111;
    cache.verified_pids.insert(1001, 1111);
    cache.verified_pids.insert(1002, 2222);
    cache.last_applied_uclamp.insert(5001, 320);
    cache.last_applied_uclamp.insert(5002, 320);
    let mut tracked: TrackedTidMap = HashMap::new();
    tracked.insert(5001, TrackedTidState {
        pid: 1001,
        comm: "Main".to_string(),
        proc_start_ticks: 1111,
        orig_min: 0,
        orig_max: 1024,
        last_min: 320,
        tier: 1,
        prev_cpu_ticks: 10,
        thread_start_ticks: 1111,
    });
    tracked.insert(5002, TrackedTidState {
        pid: 1002,
        comm: "UnityMain".to_string(),
        proc_start_ticks: 2222,
        orig_min: 0,
        orig_max: 1024,
        last_min: 320,
        tier: 1,
        prev_cpu_ticks: 20,
        thread_start_ticks: 2222,
    });

    let mut restore_calls = 0usize;
    // Flip 1001 -> 1002 while 1001 is still alive with matching start_ticks (1111)
    reconcile_primary_pid_transition_with_ops(
        &mut cache,
        &mut tracked,
        1002,
        2222,
        &fam.verified_pids,
        |pid| (pid == 1001).then_some(1111),
        |_| {
            restore_calls += 1;
            TaskRestoreSummary::default()
        },
    );
    assert_eq!(restore_calls, 0);
    assert_eq!(cache.primary_pid, 1002);
    assert!(tracked.contains_key(&5001) && tracked.contains_key(&5002));
    assert_eq!(cache.last_applied_uclamp.get(&5001), Some(&320));
    assert_eq!(cache.last_applied_uclamp.get(&5002), Some(&320));

    // Now 1002 exits (removed from new family, primary flips back to 1001): ONLY 5002 pruned & restored!
    let mut only_1001 = HashMap::new();
    only_1001.insert(1001, 1111);
    let mut pruned_tids = Vec::new();
    reconcile_primary_pid_transition_with_ops(
        &mut cache,
        &mut tracked,
        1001,
        1111,
        &only_1001,
        |_| None, // 1002 exited
        |subset| {
            pruned_tids.extend(subset.keys().copied());
            subset.clear();
            TaskRestoreSummary {
                exited: 1,
                ..Default::default()
            }
        },
    );
    assert_eq!(pruned_tids, vec![5002]);
    assert!(tracked.contains_key(&5001));
    assert!(!tracked.contains_key(&5002));
    assert_eq!(cache.last_applied_uclamp.get(&5001), Some(&320));
    assert!(!cache.last_applied_uclamp.contains_key(&5002));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_stage5a_legacy_garnet_device_config_migration_disables_dplus() {
    use garnet_fas::config::merge_config_file;

    let tmp = std::env::temp_dir().join(format!("garnet_s5a_mig_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let cfg_path = tmp.join("garnet-fas.toml");
    // Mirrors exact legacy pre-v4 config observed read-only on connected garnet device.
    let legacy = r#"
[general]
operating_mode = "adaptive"
profile = "competitive"
poll_interval_ms = 750

[observer]
use_surfaceflinger = true
use_ebpf_uprobe = true

[azenith]
enabled = true
config_dir = "/data/adb/.config/AZenith"
respect_azenith_profile = true
respect_thermalcore = true

[thermal]
cpu_warn_temp_c = 78.0
cpu_critical_temp_c = 86.0
gpu_warn_temp_c = 74.0
gpu_critical_temp_c = 82.0
skin_warn_temp_c = 46.5
battery_warn_temp_c = 44.5

[hardware]
allow_task_uclamp = true
allow_cgroup_uclamp = false
allow_core_ctl_min_cpus = true
allow_gpu_min_freq = false

[macro_orch]
enable_walt_tuning = true
enable_ufs_tuning = true
enable_thread_priority = true
"#;
    std::fs::write(&cfg_path, legacy).unwrap();

    let migrated = merge_config_file(&cfg_path, None).expect("merge legacy config");
    // Legacy chassis warning defaults migrated cleanly
    assert!((migrated.thermal.skin_warn_temp_c - 45.5).abs() < 1e-6);
    assert!((migrated.thermal.battery_warn_temp_c - 42.5).abs() < 1e-6);
    // Optional D+ flags forced OFF on migration from legacy pre-v4 config
    assert!(!migrated.hardware.allow_core_ctl_min_cpus);
    assert!(!migrated.hardware.allow_gpu_min_freq);
    assert!(!migrated.macro_orch.enable_walt_tuning);
    assert!(!migrated.macro_orch.enable_ufs_tuning);
    assert!(!migrated.macro_orch.enable_thread_priority);
    // Condition C per-task uclamp and non-safety user preference preserved
    assert!(migrated.hardware.allow_task_uclamp);
    assert_eq!(migrated.general.profile, FasProfile::Competitive);
    // Legacy [azenith] section stripped from persisted file and forced to Monitoring Only
    assert_eq!(migrated.general.operating_mode, OperatingMode::MonitoringOnly);
    assert_eq!(migrated.general.activation_tier, ActivationTier::MonitorOnly);
    assert_eq!(migrated.config_schema_version, garnet_fas::config::CURRENT_CONFIG_SCHEMA_VERSION);
    let saved = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(!saved.contains("[azenith]"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_stage5b02_exact_v322_device_config_migration_and_idempotence() {
    use garnet_fas::config::{load_config, merge_config_file, CURRENT_CONFIG_SCHEMA_VERSION};
    use garnet_fas::types::{HwuiRendererMode, SystemProfileMode};

    let tmp = std::env::temp_dir().join(format!("garnet_s5b02_exact_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let cfg_path = tmp.join("garnet-fas.toml");

    // Exact captured live v3.2.2 config shape from POCO X6 5G (garnet).
    let live_v322 = r#"
[general]
operating_mode = "adaptive"
profile = "competitive"
activation_tier = "autonomous"
system_profile_mode = "gaming"
disable_all_tweaks = false
enable_profile_notifications = false
daemon_little_affinity = true
daemon_nice_10 = true

[observer]
use_surfaceflinger = true
use_ebpf_uprobe = true
frame_window_size = 120
idle_gap_threshold_ms = 250.0
missed_deadline_tolerance_pct = 12.0

[azenith]
enabled = true
config_dir = "/data/adb/.config/AZenith"

[thermal]
cpu_warn_temp_c = 78.0
cpu_critical_temp_c = 86.0
gpu_warn_temp_c = 74.0
gpu_critical_temp_c = 82.0
skin_warn_temp_c = 46.5
battery_warn_temp_c = 44.5

[hardware]
allow_task_uclamp = true
allow_cgroup_uclamp = true
allow_core_ctl_min_cpus = true
allow_gpu_min_freq = true
enable_anti_bounce_hold = true

[threads]
enable_experimental_engines = true

[macro_orch]
enable_walt_tuning = true
enable_ufs_tuning = true
enable_game_preload = true
enable_thread_priority = true
enable_bg_contention_mgmt = true
enable_hwui_renderer_override = true
hwui_renderer = "skiavk"
enable_saturation_override = true
saturation_multiplier = 1.25
charge_hold_enabled = true
"#;
    std::fs::write(&cfg_path, live_v322).unwrap();

    let migrated = merge_config_file(&cfg_path, None).expect("v3.2.2 migration must succeed");
    assert_eq!(migrated.config_schema_version, CURRENT_CONFIG_SCHEMA_VERSION);
    assert_eq!(migrated.general.operating_mode, OperatingMode::MonitoringOnly);
    assert_eq!(migrated.general.activation_tier, ActivationTier::MonitorOnly);
    assert!(!migrated.general.daemon_little_affinity);
    assert!(!migrated.general.daemon_nice_10);

    // Harmless preferences preserved safely
    assert_eq!(migrated.general.profile, FasProfile::Competitive);
    assert_eq!(migrated.general.system_profile_mode, SystemProfileMode::Gaming);

    // EVERY optional performance/actuation flag forced off
    assert!(!migrated.hardware.allow_cgroup_uclamp);
    assert!(!migrated.hardware.allow_core_ctl_min_cpus);
    assert!(!migrated.hardware.allow_gpu_min_freq);
    assert!(!migrated.threads.enable_experimental_engines);
    assert!(!migrated.macro_orch.enable_walt_tuning);
    assert!(!migrated.macro_orch.enable_ufs_tuning);
    assert!(!migrated.macro_orch.enable_game_preload);
    assert!(!migrated.macro_orch.enable_thread_priority);
    assert!(!migrated.macro_orch.enable_bg_contention_mgmt);
    assert!(!migrated.macro_orch.enable_hwui_renderer_override);
    assert_eq!(migrated.macro_orch.hwui_renderer, HwuiRendererMode::Default);
    assert!(!migrated.macro_orch.enable_saturation_override);
    assert!((migrated.macro_orch.saturation_multiplier - 1.0).abs() < 1e-6);
    assert!(!migrated.macro_orch.charge_hold_enabled);

    // Legacy thermal thresholds migrated and [azenith] stripped
    assert!((migrated.thermal.skin_warn_temp_c - 45.5).abs() < 1e-6);
    assert!((migrated.thermal.battery_warn_temp_c - 42.5).abs() < 1e-6);
    assert!((migrated.thermal.skin_critical_temp_c - 47.5).abs() < 1e-6);
    assert!((migrated.thermal.battery_critical_temp_c - 44.5).abs() < 1e-6);

    let first_bytes = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(!first_bytes.contains("[azenith]"));
    let bak_count_1 = std::fs::read_dir(&tmp)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".bak."))
        .count();
    assert_eq!(bak_count_1, 1);

    // Idempotence: second merge is a byte-for-byte no-op and creates zero extra backups
    let second = merge_config_file(&cfg_path, None).expect("second merge must succeed");
    let second_bytes = std::fs::read_to_string(&cfg_path).unwrap();
    assert_eq!(first_bytes, second_bytes);
    assert_eq!(second.config_schema_version, CURRENT_CONFIG_SCHEMA_VERSION);
    let bak_count_2 = std::fs::read_dir(&tmp)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".bak."))
        .count();
    assert_eq!(bak_count_2, 1);

    // Reloaded file validates cleanly via load_config
    let reloaded = load_config(&cfg_path).unwrap();
    assert_eq!(reloaded.general.operating_mode, OperatingMode::MonitoringOnly);
    assert_eq!(reloaded.general.activation_tier, ActivationTier::MonitorOnly);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_stage5b02_existing_v4_config_preserved_and_fresh_install_safe() {
    use garnet_fas::config::{load_config, merge_config_file, CURRENT_CONFIG_SCHEMA_VERSION};
    use garnet_fas::types::SystemProfileMode;

    let tmp = std::env::temp_dir().join(format!("garnet_s5b02_v4_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Fresh install initializes safely in Monitoring Only with schema v4
    let fresh_path = tmp.join("fresh.toml");
    let fresh = merge_config_file(&fresh_path, None).expect("fresh init");
    assert_eq!(fresh.config_schema_version, CURRENT_CONFIG_SCHEMA_VERSION);
    assert_eq!(fresh.general.operating_mode, OperatingMode::MonitoringOnly);
    assert_eq!(fresh.general.activation_tier, ActivationTier::MonitorOnly);
    assert!(!fresh.macro_orch.enable_game_preload);
    assert!(!fresh.macro_orch.enable_bg_contention_mgmt);
    assert!(!fresh.macro_orch.enable_hwui_renderer_override);

    // 2. Existing valid v4 config where user explicitly opted into Adaptive/Autonomous is NOT reset
    let v4_path = tmp.join("v4_optin.toml");
    let mut opted_in = FasConfig::default();
    opted_in.config_schema_version = CURRENT_CONFIG_SCHEMA_VERSION;
    opted_in.general.operating_mode = OperatingMode::Adaptive;
    opted_in.general.activation_tier = ActivationTier::Autonomous;
    opted_in.general.system_profile_mode = SystemProfileMode::Gaming;
    opted_in.general.profile = FasProfile::Competitive;
    opted_in.macro_orch.enable_game_preload = true;
    garnet_fas::config::save_config_atomic(&v4_path, &opted_in).unwrap();

    let after = merge_config_file(&v4_path, None).expect("v4 re-merge");
    assert_eq!(after.config_schema_version, CURRENT_CONFIG_SCHEMA_VERSION);
    assert_eq!(after.general.operating_mode, OperatingMode::Adaptive);
    assert_eq!(after.general.activation_tier, ActivationTier::Autonomous);
    assert!(after.macro_orch.enable_game_preload);
    assert_eq!(after.general.profile, FasProfile::Competitive);

    // 3. Shipped config/garnet-fas.toml default template loads at schema v4 in Monitoring Only
    let template = load_config(std::path::Path::new("../config/garnet-fas.toml"))
        .or_else(|_| load_config(std::path::Path::new("config/garnet-fas.toml")))
        .expect("shipped template must load");
    assert_eq!(template.config_schema_version, CURRENT_CONFIG_SCHEMA_VERSION);
    assert_eq!(template.general.operating_mode, OperatingMode::MonitoringOnly);
    assert_eq!(template.general.activation_tier, ActivationTier::MonitorOnly);
    assert!(!template.macro_orch.enable_walt_tuning);
    assert!(!template.macro_orch.enable_ufs_tuning);
    assert!(!template.macro_orch.enable_game_preload);
    assert!(!template.macro_orch.enable_thread_priority);
    assert!(!template.macro_orch.enable_bg_contention_mgmt);
    assert!(!template.macro_orch.enable_hwui_renderer_override);
    assert!(!template.macro_orch.enable_saturation_override);
    assert!(!template.macro_orch.charge_hold_enabled);
    assert!(!template.hardware.allow_cgroup_uclamp);
    assert!(!template.hardware.allow_core_ctl_min_cpus);
    assert!(!template.hardware.allow_gpu_min_freq);
    assert!(!template.threads.enable_experimental_engines);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_stage5b02_malformed_legacy_and_runtime_monitoring_only_gates() {
    use garnet_fas::config::merge_config_file;
    use garnet_fas::controller::profile_fsm::AutoProfileFsm;
    use garnet_fas::macro_orch::orchestrator::macro_gate_allows;
    use garnet_fas::types::{ScreenState, SystemProfileMode};

    let tmp = std::env::temp_dir().join(format!("garnet_s5b02_bad_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Malformed legacy TOML returns Err and leaves file byte-identical (zero partial writes)
    let bad = tmp.join("bad.toml");
    let raw = "[general]\noperating_mode = \"adaptive\"\n[thermal\nbroken";
    std::fs::write(&bad, raw).unwrap();
    assert!(merge_config_file(&bad, None).is_err());
    assert_eq!(std::fs::read_to_string(&bad).unwrap(), raw);
    assert_eq!(
        std::fs::read_dir(&tmp)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .count(),
        0
    );

    // 2. Preserving system_profile_mode=Gaming NEVER allows actuation while MonitorOnly
    let mut fsm = AutoProfileFsm::default();
    let res = fsm.evaluate(
        10_000,
        ActivationTier::MonitorOnly,
        SystemProfileMode::Gaming,
        false,
        true,
        ScreenState::On,
        Some(80),
        false,
        false,
    );
    assert!(!res.actuation_allowed);
    assert!(res.release_micro_boosts);
    assert!(!res.coupled_gpu_eligible);

    // 3. Macro orchestration gate blocks MonitorOnly AND disable_all_tweaks (incl. non-Adaptive)
    assert!(!macro_gate_allows(
        false,
        ActivationTier::MonitorOnly,
        false,
        SystemProfileMode::Gaming
    ));
    assert!(!macro_gate_allows(
        true,
        ActivationTier::Autonomous,
        false,
        SystemProfileMode::Gaming
    ));

    // 4. HardwareArbiter hard gate refuses actuation in MonitoringOnly even with active game PID
    let cfg = FasConfig::default();
    let mut arbiter = HardwareArbiter::new();
    let mut backend = MockHardwareBackend::default();
    let mut journal = garnet_fas::journal::JournalManager::open_or_safe_mode(tmp.join("j.json"));
    let mut plan = ActuationPlan::default();
    plan.target_uclamp_min = 640;
    let errs = arbiter.apply_v3_with_journal(
        &mut backend,
        &mut journal,
        1_000,
        OperatingMode::MonitoringOnly,
        false,
        true,
        ControllerState::CpuRequest,
        &mut plan,
        &cfg.hardware,
        &cfg.threads,
        &CpuTopologyInfo::default(),
        &GpuTelemetry::default(),
        Some(1234),
        &[],
    );
    assert!(errs.is_empty());
    assert_eq!(plan.applied_uclamp_min, 0);
    assert_eq!(plan.clamped_tids_count, 0);
    assert_eq!(backend.task_uclamp_calls, 0);
    assert!(!backend.has_active_overrides());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v410_schema5_recording_mode_migration_and_explicit_disable() {
    use garnet_fas::config::{merge_config_file, save_config_atomic, CURRENT_CONFIG_SCHEMA_VERSION};
    use garnet_fas::types::SessionRecordingMode;

    let tmp = std::env::temp_dir().join(format!("garnet_v410_s5_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Valid v4 config (schema=4, adaptive/autonomous) upgraded to schema=5 preserves mode/tier
    //    but defaults session_recording_mode to ManualMatch (never silently AutoActiveGameUse).
    let p_v4 = tmp.join("v4.toml");
    let mut v4_cfg = FasConfig::default();
    v4_cfg.config_schema_version = 4;
    v4_cfg.general.operating_mode = OperatingMode::Adaptive;
    v4_cfg.general.activation_tier = ActivationTier::Autonomous;
    v4_cfg.general.record_sessions = true;
    v4_cfg.general.session_recording_mode = SessionRecordingMode::AutoActiveGameUse;
    save_config_atomic(&p_v4, &v4_cfg).unwrap();
    let migrated = merge_config_file(&p_v4, None).unwrap();
    assert_eq!(migrated.config_schema_version, CURRENT_CONFIG_SCHEMA_VERSION);
    assert_eq!(migrated.general.operating_mode, OperatingMode::Adaptive);
    assert_eq!(migrated.general.activation_tier, ActivationTier::Autonomous);
    assert_eq!(migrated.general.session_recording_mode, SessionRecordingMode::ManualMatch);

    // 2. Explicit record_sessions = false migrates to Disabled.
    let p_dis = tmp.join("dis.toml");
    let mut dis_cfg = FasConfig::default();
    dis_cfg.config_schema_version = 4;
    dis_cfg.general.record_sessions = false;
    save_config_atomic(&p_dis, &dis_cfg).unwrap();
    let m_dis = merge_config_file(&p_dis, None).unwrap();
    assert!(!m_dis.general.record_sessions);
    assert_eq!(m_dis.general.session_recording_mode, SessionRecordingMode::Disabled);

    // 3. Schema 5 user opt-in to AutoActiveGameUse is preserved idempotently.
    let p_v5 = tmp.join("v5.toml");
    let mut v5_cfg = FasConfig::default();
    v5_cfg.config_schema_version = CURRENT_CONFIG_SCHEMA_VERSION;
    v5_cfg.general.session_recording_mode = SessionRecordingMode::AutoActiveGameUse;
    save_config_atomic(&p_v5, &v5_cfg).unwrap();
    let m_v5 = merge_config_file(&p_v5, None).unwrap();
    assert_eq!(m_v5.general.session_recording_mode, SessionRecordingMode::AutoActiveGameUse);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v410_interaction_parsers_real_garnet_outputs() {
    use garnet_fas::diagnostics::qualification::{
        parse_dumpsys_current_focus, parse_dumpsys_power_activity, parse_dumpsys_window_keyguard,
    };

    // Real Test 8A lock output: excl jumped to 1935330 while lastUserActivityTime stayed 1881385!
    let power_locked = "\
  mWakefulness=Dozing\n\
  mLastSleepTime=1934260\n\
 mLastUserActivityTime(excludingAttention)=1935330\n\
lastUserActivityTime=1881385 (54100 ms ago)\n";
    let (ua, awake) = parse_dumpsys_power_activity(power_locked);
    assert_eq!(ua, Some(1881385)); // MUST ignore excludingAttention!
    assert_eq!(awake, Some(false));

    let power_awake = "  mWakefulness=Awake\nlastUserActivityTime=1698347 (12 ms ago)\n";
    assert_eq!(parse_dumpsys_power_activity(power_awake), (Some(1698347), Some(true)));

    assert_eq!(parse_dumpsys_window_keyguard("      showing=true\n"), Some(true));
    assert_eq!(parse_dumpsys_window_keyguard("      showing=false\n"), Some(false));

    // Real Test 6 NotificationShade vs MLBB focus
    assert_eq!(
        parse_dumpsys_current_focus("  mCurrentFocus=Window{a1b2 u0 NotificationShade}\n"),
        (None, Some("NotificationShade".to_string()))
    );
    assert_eq!(
        parse_dumpsys_current_focus(
            "  mCurrentFocus=Window{c3d4 u0 com.mobile.legends/com.moba.unityplugin.MobaGameUnityActivity}\n"
        ),
        (
            Some("com.mobile.legends".to_string()),
            Some("com.mobile.legends/com.moba.unityplugin.MobaGameUnityActivity".to_string())
        )
    );
}

#[test]
fn test_v410_qualification_fsm_auto_manual_shade_and_preroll() {
    use garnet_fas::diagnostics::qualification::{
        CandidatePreRoll, InteractionSnapshot, QualificationAction, QualificationConfig,
        QualificationFsm, QualificationInput, QualificationState,
    };
    use garnet_fas::types::SessionRecordingMode;

    let make_snap = |now: u64, ua: u64, awake: bool, kg: bool, foc: Option<&str>| InteractionSnapshot {
        observed_at_mono_ms: now,
        power_observed_at_mono_ms: now,
        window_observed_at_mono_ms: now,
        last_user_activity_ms: Some(ua),
        wakefulness_awake: Some(awake),
        keyguard_showing: Some(kg),
        focused_pkg: foc.map(str::to_string),
        focused_window: foc.map(|p| format!("{}/Act", p)),
        clock_reset_epoch: 0,
        clock_reset_detected: false,
        last_error: None,
    };

    // 1. Unattended 120 FPS lobby MUST stay Candidate and discard after timeout (never persist!).
    let mut fsm = QualificationFsm::new(QualificationConfig::default());
    let s0 = make_snap(1000, 1428808, true, false, Some("com.mobile.legends"));
    assert_eq!(
        fsm.step(&QualificationInput {
            now_mono_ms: 1000,
            recording_enabled: true,
            mode: SessionRecordingMode::AutoActiveGameUse,
            game_pkg: Some("com.mobile.legends"),
            game_display_name: Some("MLBB"),
            game_pid_verified: true,
            rendering_measured: true,
            frame_sample_count: 119,
            cpu_runtime_delta_ticks: 27,
            interaction: Some(&s0),
        }),
        QualificationAction::BufferCandidate
    );
    let s_later = make_snap(50_000, 1428808, true, false, Some("com.mobile.legends"));
    assert!(matches!(
        fsm.step(&QualificationInput {
            now_mono_ms: 50_000,
            recording_enabled: true,
            mode: SessionRecordingMode::AutoActiveGameUse,
            game_pkg: Some("com.mobile.legends"),
            game_display_name: Some("MLBB"),
            game_pid_verified: true,
            rendering_measured: true,
            frame_sample_count: 119,
            cpu_runtime_delta_ticks: 25,
            interaction: Some(&s_later),
        }),
        QualificationAction::DiscardCandidate { .. }
    ));

    // 2. NotificationShade focus MUST block qualification even when UA advances.
    let mut fsm2 = QualificationFsm::new(QualificationConfig::default());
    for (t, ua) in [(1000, 1000), (8000, 2000), (18_000, 3000)] {
        let sn = make_snap(t, ua, true, false, None); // NotificationShade -> focused_pkg = None
        let act = fsm2.step(&QualificationInput {
            now_mono_ms: t,
            recording_enabled: true,
            mode: SessionRecordingMode::AutoActiveGameUse,
            game_pkg: Some("com.mobile.legends"),
            game_display_name: Some("MLBB"),
            game_pid_verified: true,
            rendering_measured: true,
            frame_sample_count: 119,
            cpu_runtime_delta_ticks: 40,
            interaction: Some(&sn),
        });
        assert!(!matches!(act, QualificationAction::StartAutoSession { .. }));
    }

    // 3. Sustained focused + awake + unlocked + rendering + CPU + >=2 UA advances qualifies!
    let mut fsm3 = QualificationFsm::new(QualificationConfig::default());
    let mut started = false;
    for (t, ua) in [(1000, 1000), (8000, 5000), (17_000, 12_000)] {
        let sn = make_snap(t, ua, true, false, Some("com.mobile.legends"));
        if matches!(
            fsm3.step(&QualificationInput {
                now_mono_ms: t,
                recording_enabled: true,
                mode: SessionRecordingMode::AutoActiveGameUse,
                game_pkg: Some("com.mobile.legends"),
                game_display_name: Some("MLBB"),
                game_pid_verified: true,
                rendering_measured: true,
                frame_sample_count: 119,
                cpu_runtime_delta_ticks: 45,
                interaction: Some(&sn),
            }),
            QualificationAction::StartAutoSession { .. }
        ) {
            started = true;
        }
    }
    assert!(started);
    assert_eq!(fsm3.state(), QualificationState::QualifiedActive);

    // 4. Manual match MUST NOT pause on frozen UA (e.g., respawn timer), ONLY on lock/bg/exit!
    let mut fm = QualificationFsm::new(QualificationConfig::default());
    let sn_m = make_snap(1000, 500, true, false, Some("com.mobile.legends"));
    fm.start_manual("com.mobile.legends", "MLBB", 1000, true, true, Some(&sn_m))
        .unwrap();
    let sn_quiet = make_snap(40_000, 500, true, false, Some("com.mobile.legends"));
    assert_eq!(
        fm.step(&QualificationInput {
            now_mono_ms: 40_000,
            recording_enabled: true,
            mode: SessionRecordingMode::ManualMatch,
            game_pkg: Some("com.mobile.legends"),
            game_display_name: Some("MLBB"),
            game_pid_verified: true,
            rendering_measured: true,
            frame_sample_count: 60,
            cpu_runtime_delta_ticks: 20,
            interaction: Some(&sn_quiet),
        }),
        QualificationAction::RecordActive
    );
    // Lock pauses manual recording immediately.
    let sn_lock = make_snap(42_000, 500, false, true, None);
    assert!(matches!(
        fm.step(&QualificationInput {
            now_mono_ms: 42_000,
            recording_enabled: true,
            mode: SessionRecordingMode::ManualMatch,
            game_pkg: Some("com.mobile.legends"),
            game_display_name: Some("MLBB"),
            game_pid_verified: true,
            rendering_measured: true,
            frame_sample_count: 60,
            cpu_runtime_delta_ticks: 20,
            interaction: Some(&sn_lock),
        }),
        QualificationAction::PauseInactive { .. }
    ));

    // 5. Bounded CandidatePreRoll respects row & byte limits.
    let mut pr: CandidatePreRoll<u32> = CandidatePreRoll::default();
    for i in 0..50 {
        pr.push(i, 1000, 30, 64 * 1024);
    }
    assert_eq!(pr.len(), 30);
    assert_eq!(pr.approx_bytes(), 30_000);
    pr.clear();
    assert!(pr.is_empty());
}

#[test]
fn test_v410_recorder_recovery_storage_rotation_and_ipc_security() {
    use garnet_fas::diagnostics::logger::RingLogger;
    use garnet_fas::diagnostics::recorder::{
        check_storage_status, parse_csv_header_schema, validate_session_id, SessionRecorder,
        CSV_HEADER_PREFIX_20, CSV_HEADER_V322, CSV_HEADER_V323, CSV_HEADER_V410,
    };

    let tmp = std::env::temp_dir().join(format!("garnet_v410_rec_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let sess_dir = tmp.join("sessions");
    std::fs::create_dir_all(&sess_dir).unwrap();

    // Header detection across all 4 historical/current formats
    assert_eq!(parse_csv_header_schema(CSV_HEADER_PREFIX_20), ("legacy_20", 20));
    assert_eq!(parse_csv_header_schema(CSV_HEADER_V322), ("v3.2.2", 38));
    assert_eq!(parse_csv_header_schema(CSV_HEADER_V323), ("v4.0.0", 41));
    assert_eq!(parse_csv_header_schema(CSV_HEADER_V410), ("v4.1.0", 53));

    // Strict session_id validation blocks traversal
    assert!(validate_session_id("session_com_mobile_legends_1797999735117"));
    assert!(!validate_session_id("../etc/passwd"));
    assert!(!validate_session_id("session_foo/../bar"));
    assert!(!validate_session_id("session_foo/bar"));
    assert!(!validate_session_id("scorecards"));

    // Orphan CSV & in_progress JSON recovery
    let orphan_csv = sess_dir.join("session_com_mobile_legends_1000.csv");
    std::fs::write(&orphan_csv, format!("{}\n1000,Idle,Unknown,60\n", CSV_HEADER_V322)).unwrap();
    let rec = SessionRecorder::new(sess_dir.clone());
    assert_eq!(rec.recover_unfinished_sessions(), 1);
    let detail = rec.get_session_detail("session_com_mobile_legends_1000").unwrap();
    assert_eq!(detail.status, "recovered");
    assert_eq!(detail.samples, 1);
    // Second recovery scan is idempotent
    assert_eq!(rec.recover_unfinished_sessions(), 0);

    // Non-destructive storage quota check blocks new recordings when full
    let st_low = check_storage_status(&sess_dir, 100 * 1024 * 1024, 256 * 1024 * 1024, Some(10 * 1024 * 1024));
    assert!(st_low.low_disk_space);
    assert!(!st_low.recording_allowed);
    assert!(st_low.warning.is_some());

    // Log rotation creates .log.1 when crossing cap without truncating active lines before rotation
    let log_path = tmp.join("garnet-fasd.log");
    let logger = RingLogger::with_max_bytes(Some(log_path.clone()), 50, 120);
    for i in 0..8 {
        logger.log("INFO", "test", &format!("entry number {}", i));
    }
    assert!(tmp.join("garnet-fasd.log.1").exists());
    assert!(log_path.exists());

    // IPC path-traversal rejection + mode independence check
    let mut cfg = FasConfig::default();
    cfg.general.diagnostics_dir = tmp.to_string_lossy().to_string();
    let shared = Arc::new(Mutex::new(SharedDaemonState {
        config: cfg,
        games: GamesConfig::default(),
        config_path: tmp.join("cfg.toml"),
        games_path: tmp.join("games.toml"),
        snapshot: DaemonSnapshot {
            engine_version: "4.1.0".to_string(),
            protocol_version: PROTOCOL_VERSION,
            timestamp_ms: 0,
            elapsed_realtime_ms: 0,
            device_codename: "garnet".to_string(),
            device_model: "23122PCD1G".to_string(),
            operating_mode: OperatingMode::MonitoringOnly,
            profile: FasProfile::Gaming,
            controller_state: ControllerState::Idle,
            bottleneck: BottleneckClass::Unknown,
            bottleneck_signals: BottleneckSignals::default(),
            active_game: None,
            frame: FrameMetrics::default(),
            cpu: CpuTelemetry::default(),
            gpu: GpuTelemetry::default(),
            thermal: ThermalTelemetry::default(),
            actuation: ActuationPlan::default(),
            resource_ownership: vec![],
            observer_status: String::new(),
            ebpf_status: String::new(),
            daemon_rss_kb: 0,
            daemon_cpu_pct: 0.0,
            daemon_affinity: None,
            session_recording: false,
            last_error: None,
            observer_backend: String::new(),
            ebpf_fallback_reason: None,
            activation_tier: ActivationTier::MonitorOnly,
            system_profile_mode: Default::default(),
            active_system_profile: Default::default(),
            disable_all_tweaks: false,
            screen_state: Default::default(),
            journal_summary: Default::default(),
            macro_caps: Default::default(),
            thermal_zone: Default::default(),
            session_recording_mode: garnet_fas::types::SessionRecordingMode::ManualMatch,
        },
        hardware: HardwareCapabilitiesReport {
            codename: "garnet".to_string(),
            model: "23122PCD1G".to_string(),
            android_version: "16".to_string(),
            kernel_version: "5.10.272".to_string(),
            is_garnet_verified: true,
            policy0_available: false,
            policy4_available: false,
            uclamp_supported: false,
            core_ctl_supported: false,
            kgsl_available: false,
            surfaceflinger_available: false,
            ebpf_uprobe_prereqs: false,
            btf_available: false,
            selinux_mode: "Enforcing".to_string(),
            cpu_topology: CpuTopologyInfo::default(),
        },
        sessions: Vec::new(),
        scorecards: Vec::new(),
        config_dirty: false,
        pending_downscale_resets: Vec::new(),
        force_restore_overrides: false,
        active_session: Default::default(),
        pending_manual_start_pkg: None,
        pending_manual_stop_id: None,
    }));
    let r = dispatch_request(
        IpcRequest::ReadSessionChunk {
            session_id: "../etc/passwd".to_string(),
            file_kind: "csv".to_string(),
            offset: 0,
            max_bytes: 1024,
        },
        &shared,
        &logger,
    );
    assert!(matches!(r, IpcResponse::Err { ref code, .. } if code == "invalid_session_id"));

    let r_page = dispatch_request(
        IpcRequest::ListSessionsPaged {
            offset: 0,
            limit: 10,
            before_started_ms: None,
            before_session_id: None,
            snapshot_max_started_ms: None,
            snapshot_max_session_id: None,
        },
        &shared,
        &logger,
    );
    assert!(matches!(r_page, IpcResponse::Ok { total_sessions: Some(1), .. }));

    // Changing recording mode NEVER changes operating_mode or activation_tier
    let r_mode = dispatch_request(
        IpcRequest::SetSessionRecordingMode {
            record_sessions: true,
            mode: garnet_fas::types::SessionRecordingMode::AutoActiveGameUse,
        },
        &shared,
        &logger,
    );
    assert!(matches!(r_mode, IpcResponse::Ok { .. }));
    let g = shared.lock().unwrap();
    assert_eq!(g.config.general.operating_mode, OperatingMode::MonitoringOnly);
    assert_eq!(g.config.general.activation_tier, ActivationTier::MonitorOnly);
    drop(g);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_remediation_d4_bounded_observer_shutdown_and_timeout() {
    use garnet_fas::diagnostics::qualification::{run_command_bounded, InteractionObserver};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    // 1. Subprocess timeout kills and reaps a slow child promptly (host-safe).
    let stop = AtomicBool::new(false);
    let t0 = Instant::now();
    #[cfg(windows)]
    let res = run_command_bounded(
        "cmd",
        &["/C", "ping -n 6 127.0.0.1 >nul"],
        Duration::from_millis(180),
        4096,
        &stop,
    );
    #[cfg(not(windows))]
    let res = run_command_bounded(
        "sh",
        &["-c", "sleep 5"],
        Duration::from_millis(180),
        4096,
        &stop,
    );
    assert_eq!(res, Err("timeout"));
    assert!(t0.elapsed() < Duration::from_secs(2));

    // 2. Observer failure marks state stale/unavailable and join_bounded returns promptly.
    let obs = InteractionObserver::spawn_with_runner(
        Box::new(|_prog, _args, _stop| Err("timeout")),
        Duration::from_millis(40),
        Duration::from_millis(40),
    );
    std::thread::sleep(Duration::from_millis(80));
    let snap = obs.try_read().unwrap();
    assert_eq!(snap.power_observed_at_mono_ms, 0);
    assert_eq!(snap.window_observed_at_mono_ms, 0);
    assert_eq!(snap.last_error.as_deref(), Some("timeout"));
    let t_join = Instant::now();
    assert!(obs.join_bounded(Duration::from_millis(500)));
    assert!(t_join.elapsed() < Duration::from_millis(500));

    // 3. Even if a fake runner ignores stop longer than timeout, join_bounded never hangs.
    let stall_flag = Arc::new(AtomicBool::new(false));
    let stall_bg = Arc::clone(&stall_flag);
    let stalled_obs = InteractionObserver::spawn_with_runner(
        Box::new(move |_prog, _args, _stop| {
            std::thread::sleep(Duration::from_millis(400));
            stall_bg.store(true, Ordering::Relaxed);
            Ok(String::new())
        }),
        Duration::from_millis(50),
        Duration::from_millis(50),
    );
    std::thread::sleep(Duration::from_millis(40));
    let t_s = Instant::now();
    let joined = stalled_obs.join_bounded(Duration::from_millis(120));
    assert!(!joined);
    assert!(t_s.elapsed() < Duration::from_millis(350));
}

#[test]
fn test_remediation_d5_clock_reset_recovers_automatically() {
    use garnet_fas::diagnostics::qualification::{
        InteractionSnapshot, QualificationAction, QualificationConfig, QualificationFsm,
        QualificationInput,
    };
    use garnet_fas::types::SessionRecordingMode;

    let mut cfg = QualificationConfig::default();
    cfg.qualify_duration_ms = 2_000;
    cfg.qualify_min_advances = 2;
    let mut fsm = QualificationFsm::new(cfg);

    let make_snap = |now: u64, ua: u64, epoch: u64, regressed: bool| InteractionSnapshot {
        observed_at_mono_ms: now,
        power_observed_at_mono_ms: now,
        window_observed_at_mono_ms: now,
        last_user_activity_ms: Some(ua),
        wakefulness_awake: Some(true),
        keyguard_showing: Some(false),
        focused_pkg: Some("com.mobile.legends".to_string()),
        focused_window: Some("com.mobile.legends/Activity".to_string()),
        clock_reset_epoch: epoch,
        clock_reset_detected: regressed,
        last_error: None,
    };
    let step = |fsm: &mut QualificationFsm, now: u64, snap: &InteractionSnapshot| {
        fsm.step(&QualificationInput {
            now_mono_ms: now,
            recording_enabled: true,
            mode: SessionRecordingMode::AutoActiveGameUse,
            game_pkg: Some("com.mobile.legends"),
            game_display_name: Some("MLBB"),
            game_pid_verified: true,
            rendering_measured: true,
            frame_sample_count: 16,
            cpu_runtime_delta_ticks: 100,
            interaction: Some(snap),
        })
    };

    // Baseline + 1 advance before reset
    assert_eq!(step(&mut fsm, 1000, &make_snap(1000, 50_000, 0, false)), QualificationAction::BufferCandidate);
    assert_eq!(step(&mut fsm, 2000, &make_snap(2000, 51_000, 0, false)), QualificationAction::BufferCandidate);
    assert_eq!(fsm.ua_advance_count(), 1);

    // Regression (clock_reset_epoch increments to 1): must clear count, NOT count as advance.
    assert_eq!(step(&mut fsm, 3000, &make_snap(3000, 1_000, 1, true)), QualificationAction::BufferCandidate);
    assert_eq!(fsm.ua_advance_count(), 0);

    // Fresh advancing timestamps AFTER reset recover automatically without daemon restart!
    assert_eq!(step(&mut fsm, 4000, &make_snap(4000, 2_000, 1, false)), QualificationAction::BufferCandidate);
    assert_eq!(fsm.ua_advance_count(), 1);
    let final_action = step(&mut fsm, 5000, &make_snap(5000, 3_000, 1, false));
    assert!(matches!(final_action, QualificationAction::StartAutoSession { .. }));
}

#[test]
fn test_remediation_d6_manual_pending_conflict_and_stop_semantics() {
    use garnet_fas::diagnostics::logger::RingLogger;
    use garnet_fas::ipc::protocol::{ActiveSessionStatus, IpcRequest, IpcResponse, PROTOCOL_VERSION};
    use garnet_fas::ipc::server::{dispatch_request, SharedDaemonState};
    use garnet_fas::types::SessionRecordingMode;
    use std::sync::{Arc, Mutex};

    let tmp = std::env::temp_dir().join(format!("garnet_d6_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let logger = RingLogger::new(None, 20);
    let mut games = GamesConfig::default();
    games.games.push(GameProfileEntry {
        package: "com.mobile.legends".to_string(),
        display_name: "MLBB".to_string(),
        enabled: true,
        target_fps: 120,
        profile: FasProfile::Competitive,
        monitoring_only: true,
        renderer_hint: String::new(),
        critical_threads: vec![],
        last_benchmark_avg_fps: 0.0,
        last_benchmark_1pct_low: 0.0,
        gl_driver: Default::default(),
        lite_mode: false,
        dnd_during_game: false,
        display_refresh_override_hz: None,
        gamemanager_downscale: None,
    });
    let mut cfg = FasConfig::default();
    cfg.general.diagnostics_dir = tmp.to_string_lossy().to_string();
    let shared = Arc::new(Mutex::new(SharedDaemonState {
        config: cfg,
        games,
        config_path: tmp.join("cfg.toml"),
        games_path: tmp.join("games.toml"),
        snapshot: DaemonSnapshot {
            engine_version: "4.1.0".to_string(),
            protocol_version: PROTOCOL_VERSION,
            timestamp_ms: 0,
            elapsed_realtime_ms: 0,
            device_codename: "garnet".to_string(),
            device_model: "23122PCD1G".to_string(),
            operating_mode: OperatingMode::MonitoringOnly,
            profile: FasProfile::Gaming,
            controller_state: ControllerState::Idle,
            bottleneck: BottleneckClass::Unknown,
            bottleneck_signals: BottleneckSignals::default(),
            active_game: None,
            frame: FrameMetrics::default(),
            cpu: CpuTelemetry::default(),
            gpu: GpuTelemetry::default(),
            thermal: ThermalTelemetry::default(),
            actuation: ActuationPlan::default(),
            resource_ownership: vec![],
            observer_status: String::new(),
            ebpf_status: String::new(),
            daemon_rss_kb: 0,
            daemon_cpu_pct: 0.0,
            daemon_affinity: None,
            session_recording: false,
            last_error: None,
            observer_backend: String::new(),
            ebpf_fallback_reason: None,
            activation_tier: ActivationTier::MonitorOnly,
            system_profile_mode: Default::default(),
            active_system_profile: Default::default(),
            disable_all_tweaks: false,
            screen_state: Default::default(),
            journal_summary: Default::default(),
            macro_caps: Default::default(),
            thermal_zone: Default::default(),
            session_recording_mode: SessionRecordingMode::ManualMatch,
        },
        hardware: HardwareCapabilitiesReport {
            codename: "garnet".to_string(),
            model: "23122PCD1G".to_string(),
            android_version: "16".to_string(),
            kernel_version: "5.10.272".to_string(),
            is_garnet_verified: true,
            policy0_available: false,
            policy4_available: false,
            uclamp_supported: false,
            core_ctl_supported: false,
            kgsl_available: false,
            surfaceflinger_available: false,
            ebpf_uprobe_prereqs: false,
            btf_available: false,
            selinux_mode: "Enforcing".to_string(),
            cpu_topology: CpuTopologyInfo::default(),
        },
        sessions: Vec::new(),
        scorecards: Vec::new(),
        config_dirty: false,
        pending_downscale_resets: Vec::new(),
        force_restore_overrides: false,
        active_session: ActiveSessionStatus::default(),
        pending_manual_start_pkg: None,
        pending_manual_stop_id: None,
    }));

    // 1. First start returns manual_start_pending (NOT active yet).
    let s1 = dispatch_request(
        IpcRequest::StartManualSession { package: "com.mobile.legends".to_string() },
        &shared,
        &logger,
    );
    assert!(matches!(s1, IpcResponse::Ok { message: Some(ref m), .. } if m == "manual_start_pending"));

    // 2. Duplicate/conflicting start while pending is rejected safely (does not overwrite).
    let s2 = dispatch_request(
        IpcRequest::StartManualSession { package: "com.mobile.legends".to_string() },
        &shared,
        &logger,
    );
    assert!(matches!(s2, IpcResponse::Err { ref code, .. } if code == "start_already_pending"));

    // 3. Stop when idle is idempotent OK ("already_stopped").
    let st_idle = dispatch_request(IpcRequest::StopManualSession { session_id: None }, &shared, &logger);
    assert!(matches!(st_idle, IpcResponse::Ok { message: Some(ref m), .. } if m == "already_stopped"));

    // 4. Stop against an automatic session is rejected explicitly.
    {
        let mut g = shared.lock().unwrap();
        g.pending_manual_start_pkg = None;
        g.active_session.session_id = Some("session_com_mobile_legends_555".to_string());
        g.active_session.qualification_source = Some("active_game_use_auto".to_string());
        g.active_session.state = "recording_auto".to_string();
    }
    let st_auto = dispatch_request(IpcRequest::StopManualSession { session_id: None }, &shared, &logger);
    assert!(matches!(st_auto, IpcResponse::Err { ref code, .. } if code == "not_manual_session"));

    // 5. Stop on manual session returns manual_stop_pending, duplicate returns already_stopping.
    {
        let mut g = shared.lock().unwrap();
        g.active_session.qualification_source = Some("user_declared_match".to_string());
        g.active_session.state = "recording_manual".to_string();
    }
    let st_m1 = dispatch_request(IpcRequest::StopManualSession { session_id: None }, &shared, &logger);
    assert!(matches!(st_m1, IpcResponse::Ok { message: Some(ref m), .. } if m == "manual_stop_pending"));
    let st_m2 = dispatch_request(IpcRequest::StopManualSession { session_id: None }, &shared, &logger);
    assert!(matches!(st_m2, IpcResponse::Ok { message: Some(ref m), .. } if m == "already_stopping"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_final_d3_cursor_pagination_snapshot_and_ties() {
    use garnet_fas::diagnostics::recorder::{SessionRecorder, SessionSummary};
    use std::collections::HashSet;

    let tmp = std::env::temp_dir().join(format!("garnet_final_d3_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let sess_dir = tmp.join("sessions");
    std::fs::create_dir_all(&sess_dir).unwrap();
    let rec = SessionRecorder::new(sess_dir.clone());

    // Empty history
    let (p0, t0, m0, bt0, bs0) = rec.list_sessions_cursor(0, 50, None, None);
    assert!(p0.is_empty());
    assert_eq!(t0, 0);
    assert!(!m0);
    assert!(bt0.is_none() && bs0.is_none());

    let write_sess = |id: &str, started_ms: u64| {
        let sum = SessionSummary {
            session_id: id.to_string(),
            package: "com.mobile.legends".to_string(),
            display_name: "MLBB".to_string(),
            started_ms,
            ended_ms: started_ms + 1000,
            samples: 1,
            avg_fps: 120.0,
            low_1pct_fps: 100.0,
            p95_frame_time_ms: 8.5,
            p99_frame_time_ms: 9.0,
            max_cpu_c: 60.0,
            max_gpu_c: 55.0,
            mode: "monitoring_only".to_string(),
            profile: "competitive".to_string(),
            csv_path: sess_dir.join(format!("{}.csv", id)).to_string_lossy().to_string(),
            intervals_path: None,
            schema_version: 0,
            status: "legacy".to_string(),
            completion_reason: String::new(),
            recording_mode: "legacy_foreground".to_string(),
            qualification_source: "legacy_unverified".to_string(),
            active_duration_s: 0.0,
            inactive_duration_s: 0.0,
            unobserved_duration_s: 0.0,
            wall_duration_s: 1.0,
            dropped_rows: 0,
            engine_version: String::new(),
            android_version: String::new(),
            kernel_version: String::new(),
            config_schema_version: 0,
            activation_tier: String::new(),
            effective_mode: String::new(),
            observer_backend: String::new(),
        };
        std::fs::write(
            sess_dir.join(format!("{}.json", id)),
            serde_json::to_string(&sum).unwrap(),
        )
        .unwrap();
    };

    // Create 67 sessions including 3 tied at started_ms = 5000 (deterministic session_id DESC order).
    let mut original_ids = HashSet::new();
    for i in 1..=64u64 {
        let id = format!("session_com_mobile_legends_{:05}", i);
        write_sess(&id, i * 100);
        original_ids.insert(id);
    }
    for suffix in ["a", "b", "c"] {
        let id = format!("session_tie_{}", suffix);
        write_sess(&id, 5000);
        original_ids.insert(id);
    }
    assert_eq!(original_ids.len(), 67);

    // Page 1 establishes snapshot boundary.
    let (p1, total1, more1, max_ts, max_sid) = rec.list_sessions_cursor(0, 50, None, None);
    assert_eq!(p1.len(), 50);
    assert_eq!(total1, 67);
    assert!(more1);
    let max_ts = max_ts.unwrap();
    let max_sid = max_sid.unwrap();

    // Concurrent prepend: insert 2 NEW newest sessions AFTER page 1.
    write_sess("session_com_mobile_legends_99998", 99_998);
    write_sess("session_com_mobile_legends_99999", 99_999);

    // Page 2 uses snapshot boundary + cursor from last item of page 1.
    let last1 = p1.last().unwrap();
    let (p2, total2, more2, _, _) = rec.list_sessions_cursor(
        0,
        50,
        Some((max_ts, max_sid.as_str())),
        Some((last1.started_ms, last1.session_id.as_str())),
    );
    assert_eq!(p2.len(), 17);
    assert_eq!(total2, 67);
    assert!(!more2);

    let combined: Vec<SessionSummary> = p1.into_iter().chain(p2).collect();
    let got_ids: HashSet<String> = combined.iter().map(|s| s.session_id.clone()).collect();
    assert_eq!(combined.len(), 67);
    assert_eq!(got_ids, original_ids);
    assert!(!got_ids.contains("session_com_mobile_legends_99998"));
    assert!(!got_ids.contains("session_com_mobile_legends_99999"));

    // Verify deterministic tie-breaker order: session_tie_c > b > a > session_com_mobile_legends_00050.
    let tie_order: Vec<&str> = combined
        .iter()
        .filter(|s| s.started_ms == 5000)
        .map(|s| s.session_id.as_str())
        .collect();
    assert_eq!(
        tie_order,
        vec![
            "session_tie_c",
            "session_tie_b",
            "session_tie_a",
            "session_com_mobile_legends_00050"
        ]
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_final_d4_output_cap_stop_signal_and_grandchild_stdout() {
    use garnet_fas::diagnostics::qualification::run_command_bounded;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let stop = AtomicBool::new(false);

    // 1. Normal small stdout succeeds.
    #[cfg(windows)]
    let ok = run_command_bounded("cmd", &["/C", "echo hello_garnet"], Duration::from_secs(2), 1024, &stop);
    #[cfg(not(windows))]
    let ok = run_command_bounded("sh", &["-c", "echo hello_garnet"], Duration::from_secs(2), 1024, &stop);
    assert!(ok.unwrap().contains("hello_garnet"));

    // 2. Output exceeding cap is truncated cleanly to max_bytes.
    #[cfg(windows)]
    let big = run_command_bounded(
        "cmd",
        &["/C", "for /L %i in (1,1,200) do @echo 0123456789abcdef"],
        Duration::from_secs(3),
        128,
        &stop,
    );
    #[cfg(not(windows))]
    let big = run_command_bounded(
        "sh",
        &["-c", "seq 1 200 | sed 's/.*/0123456789abcdef/'"],
        Duration::from_secs(3),
        128,
        &stop,
    );
    assert_eq!(big.unwrap().len(), 128);

    // 3. Shutdown signal interrupts an active slow subprocess promptly.
    let stop_sig = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop_sig);
    let flipper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        stop_bg.store(true, Ordering::Relaxed);
    });
    let t_stop = Instant::now();
    #[cfg(windows)]
    let stopped = run_command_bounded(
        "cmd",
        &["/C", "ping -n 6 127.0.0.1 >nul"],
        Duration::from_secs(5),
        1024,
        &stop_sig,
    );
    #[cfg(not(windows))]
    let stopped = run_command_bounded(
        "sh",
        &["-c", "sleep 5"],
        Duration::from_secs(5),
        1024,
        &stop_sig,
    );
    flipper.join().unwrap();
    assert_eq!(stopped, Err("stopped"));
    assert!(t_stop.elapsed() < Duration::from_secs(2));

    // 4. Grandchild inherits stdout while direct child exits immediately: MUST NOT hang!
    let t_gc = Instant::now();
    #[cfg(windows)]
    let _gc = run_command_bounded(
        "cmd",
        &["/C", "start /B ping -n 3 127.0.0.1 >nul & exit /b 0"],
        Duration::from_secs(2),
        1024,
        &stop,
    );
    #[cfg(not(windows))]
    let _gc = run_command_bounded(
        "sh",
        &["-c", "sleep 5 & exit 0"],
        Duration::from_secs(2),
        1024,
        &stop,
    );
    assert!(t_gc.elapsed() < Duration::from_millis(1500));
}

#[test]
fn test_d4_hardening_fcntl_and_waitid_ordering() {
    use garnet_fas::diagnostics::qualification::{
        configure_nonblocking_with, run_bounded_unix_loop,
    };
    use std::cell::RefCell;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    const O_NONBLOCK: i32 = 0o4000;

    // 1. configure_nonblocking_with preserves existing flags and handles F_GETFL / F_SETFL errors.
    let mut captured_flags = 0;
    assert_eq!(
        configure_nonblocking_with(
            O_NONBLOCK,
            || 0o2,
            |next| {
                captured_flags = next;
                0
            },
        ),
        Ok(())
    );
    assert_eq!(captured_flags, 0o2 | O_NONBLOCK);

    let mut set_called = false;
    assert_eq!(
        configure_nonblocking_with(
            O_NONBLOCK,
            || -1,
            |_| {
                set_called = true;
                0
            },
        ),
        Err("fcntl_getfl_failed")
    );
    assert!(!set_called);

    assert_eq!(
        configure_nonblocking_with(O_NONBLOCK, || 0o2, |_| -1),
        Err("fcntl_setfl_failed")
    );

    // 2. Normal exit: drain -> kill_group (WHILE leader unreaped!) -> reap exactly once.
    let stop = AtomicBool::new(false);
    let trace = RefCell::new(Vec::<&'static str>::new());
    let mut reap_count = 0usize;
    let res_ok = run_bounded_unix_loop(
        Duration::from_secs(1),
        &stop,
        || Ok(()),
        || trace.borrow_mut().push("drain"),
        || {
            trace.borrow_mut().push("poll_nowait");
            Ok(true)
        },
        || trace.borrow_mut().push("kill_group"),
        || trace.borrow_mut().push("kill_child"),
        || {
            trace.borrow_mut().push("reap");
            reap_count += 1;
            Ok(true)
        },
    );
    assert_eq!(res_ok, Ok(()));
    assert_eq!(reap_count, 1);
    assert_eq!(
        *trace.borrow(),
        vec!["drain", "poll_nowait", "drain", "kill_group", "reap"]
    );

    // 3. Nonzero exit still cleans up process group before single reap.
    let trace_nz = RefCell::new(Vec::<&'static str>::new());
    let res_nz = run_bounded_unix_loop(
        Duration::from_secs(1),
        &stop,
        || Ok(()),
        || {},
        || Ok(true),
        || trace_nz.borrow_mut().push("kill_group"),
        || trace_nz.borrow_mut().push("kill_child"),
        || {
            trace_nz.borrow_mut().push("reap");
            Ok(false)
        },
    );
    assert_eq!(res_nz, Err("nonzero_exit"));
    assert_eq!(*trace_nz.borrow(), vec!["kill_group", "reap"]);

    // 4. Timeout cleans up group -> kills child -> reaps once.
    let trace_to = RefCell::new(Vec::<&'static str>::new());
    let res_to = run_bounded_unix_loop(
        Duration::from_millis(25),
        &stop,
        || Ok(()),
        || {},
        || Ok(false),
        || trace_to.borrow_mut().push("kill_group"),
        || trace_to.borrow_mut().push("kill_child"),
        || {
            trace_to.borrow_mut().push("reap");
            Ok(false)
        },
    );
    assert_eq!(res_to, Err("timeout"));
    assert_eq!(*trace_to.borrow(), vec!["kill_group", "kill_child", "reap"]);

    // 5. Stop signal cleans up group -> kills child -> reaps once.
    let stop_now = AtomicBool::new(true);
    let trace_st = RefCell::new(Vec::<&'static str>::new());
    let res_st = run_bounded_unix_loop(
        Duration::from_secs(1),
        &stop_now,
        || Ok(()),
        || {},
        || Ok(false),
        || trace_st.borrow_mut().push("kill_group"),
        || trace_st.borrow_mut().push("kill_child"),
        || {
            trace_st.borrow_mut().push("reap");
            Ok(false)
        },
    );
    assert_eq!(res_st, Err("stopped"));
    assert_eq!(*trace_st.borrow(), vec!["kill_group", "kill_child", "reap"]);

    // 6. fcntl F_GETFL and F_SETFL failures: ZERO reads (no blocking fallback!), group killed & reaped.
    for err_code in ["fcntl_getfl_failed", "fcntl_setfl_failed"] {
        let trace_fc = RefCell::new(Vec::<&'static str>::new());
        let res_fc = run_bounded_unix_loop(
            Duration::from_secs(1),
            &stop,
            || Err(err_code),
            || trace_fc.borrow_mut().push("drain"),
            || Ok(false),
            || trace_fc.borrow_mut().push("kill_group"),
            || trace_fc.borrow_mut().push("kill_child"),
            || {
                trace_fc.borrow_mut().push("reap");
                Ok(false)
            },
        );
        assert_eq!(res_fc, Err(err_code));
        assert_eq!(*trace_fc.borrow(), vec!["kill_group", "kill_child", "reap"]);
    }

    // 7. waitid error cleans up group -> kills child -> reaps once.
    let trace_we = RefCell::new(Vec::<&'static str>::new());
    let res_we = run_bounded_unix_loop(
        Duration::from_secs(1),
        &stop,
        || Ok(()),
        || {},
        || Err(()),
        || trace_we.borrow_mut().push("kill_group"),
        || trace_we.borrow_mut().push("kill_child"),
        || {
            trace_we.borrow_mut().push("reap");
            Ok(false)
        },
    );
    assert_eq!(res_we, Err("wait_failed"));
    assert_eq!(*trace_we.borrow(), vec!["kill_group", "kill_child", "reap"]);
}
