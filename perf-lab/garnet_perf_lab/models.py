from __future__ import annotations

from collections import deque
from dataclasses import dataclass, field
from typing import Any, Deque, Dict, List, Optional


@dataclass
class TelemetrySample:
    timestamp_ms: int
    source: str  # "daemon_ipc" | "adb_readonly_baseline" | "offline_replay"
    confidence: str  # "measured" | "calculated" | "estimated" | "unavailable"
    device_codename: str
    operating_mode: str
    profile: str
    controller_state: str
    bottleneck: str
    active_game: str
    target_fps: int
    current_fps: float
    avg_fps: float
    low_1pct_fps: float
    low_0_1pct_fps: float
    p50_ms: float
    p95_ms: float
    p99_ms: float
    variance_ms2: float
    missed_deadlines: int
    missed_ratio: float
    jank_events: int
    recent_frame_times_ms: List[float] = field(default_factory=list)
    new_frame_intervals_ms: List[float] = field(default_factory=list)
    recent_frame_seq_end: int = 0
    cpu_little_pct: float = 0.0
    cpu_big_pct: float = 0.0
    cpu_little_mhz: int = 0
    cpu_big_mhz: int = 0
    per_core_mhz: List[int] = field(default_factory=lambda: [0] * 8)
    big_active_cpus: int = 2
    gpu_util_pct: float = 0.0
    gpu_freq_mhz: int = 0
    cpu_temp_c: float = 0.0
    gpu_temp_c: float = 0.0
    skin_temp_c: float = 0.0
    battery_temp_c: float = 0.0
    battery_level_pct: Optional[int] = None
    battery_current_ma: Optional[float] = None
    thermal_throttling: bool = False
    daemon_rss_kb: int = 0
    daemon_cpu_pct: float = 0.0
    azenith_running: bool = False
    azenith_profile: str = "unknown"
    azenith_thermalcore: bool = False
    uclamp_min: int = 0
    big_min_cpus: int = 2
    gpu_floor_mhz: Optional[int] = None
    clamped_tids_count: int = 0
    clamped_thread_names: List[str] = field(default_factory=list)
    actual_top_app_uclamp_min_pct: Optional[float] = None
    actual_big_min_cpus: Optional[int] = None
    gpu_saturated: bool = False
    cpu_saturated: bool = False
    little_saturated: bool = False
    thermal_warning: bool = False
    hw_thermal_throttled: bool = False
    simultaneous_flags: List[str] = field(default_factory=list)
    transport_type: str = "unknown"  # "usb" | "wireless" | "unknown"
    usb_online: Optional[bool] = None
    battery_status: str = ""
    raw_snapshot: Dict[str, Any] = field(default_factory=dict)

    @classmethod
    def from_daemon_snapshot(
        cls,
        snap: Dict[str, Any],
        source: str = "daemon_ipc",
        transport_type: str = "unknown",
    ) -> "TelemetrySample":
        frame = snap.get("frame", {})
        cpu = snap.get("cpu", {})
        gpu = snap.get("gpu", {})
        thermal = snap.get("thermal", {})
        az = snap.get("azenith", {})
        act = snap.get("actuation", {})
        sigs = snap.get("bottleneck_signals") or {}
        game = snap.get("active_game") or {}
        per_core = [int(k // 1000) for k in cpu.get("per_core_khz", [0] * 8)]
        if len(per_core) < 8:
            per_core = per_core + [0] * (8 - len(per_core))
        batt_ua = thermal.get("battery_current_ua")
        batt_ma = (batt_ua / 1000.0) if batt_ua is not None else None
        gpu_floor = act.get("gpu_min_freq_hz")
        gpu_pct = float(gpu.get("util_pct", 0.0))
        gpu_cur = int(gpu.get("cur_freq_hz", 0))
        gpu_max = int(gpu.get("max_freq_hz", 0))
        cpu_big = float(cpu.get("big_util_pct", 0.0))
        cpu_lit = float(cpu.get("little_util_pct", 0.0))
        cpu_tot = float(cpu.get("total_util_pct", 0.0))
        cpu_c = float(thermal.get("cpu_max_c", 0.0))
        gpu_c = float(thermal.get("gpu_max_c", 0.0))
        skin_c = float(thermal.get("skin_c", 0.0))
        batt_c = float(thermal.get("battery_c", 0.0))
        hw_throt = bool(thermal.get("thermal_throttling_active", False)) or int(gpu.get("thermal_pwrlevel", 0)) > 0 or bool(thermal.get("vendor_cap_reasons"))
        if sigs:
            gpu_sat = bool(sigs.get("gpu_saturated", False))
            cpu_sat = bool(sigs.get("cpu_saturated", False))
            lit_sat = bool(sigs.get("little_saturated", False))
            therm_w = bool(sigs.get("thermal_warning", False))
            hw_t = bool(sigs.get("hw_thermal_throttled", False))
            sim_flags = list(sigs.get("simultaneous_flags") or [])
        else:
            gpu_sat = bool(gpu.get("available", False)) and (gpu_pct >= 76.0 or (gpu_max > 0 and gpu_cur >= (gpu_max * 90 // 100) and gpu_pct >= 62.0))
            cpu_sat = cpu_big >= 72.0 or cpu_tot >= 75.0
            lit_sat = cpu_lit >= 82.0
            therm_w = cpu_c >= 78.0 or gpu_c >= 74.0 or skin_c >= 46.5 or batt_c >= 44.5
            hw_t = hw_throt
            sim_flags = []
            if cpu_sat:
                sim_flags.append("cpu_saturated")
            if lit_sat:
                sim_flags.append("little_saturated")
            if gpu_sat:
                sim_flags.append("gpu_saturated")
            if therm_w:
                sim_flags.append("thermal_warning")
            if hw_t:
                sim_flags.append("hw_thermal_throttled")

        return cls(
            timestamp_ms=int(snap.get("timestamp_ms", 0)),
            source=source,
            confidence=str(frame.get("confidence", "unavailable")),
            device_codename=str(snap.get("device_codename", "garnet")),
            operating_mode=str(snap.get("operating_mode", "unknown")),
            profile=str(snap.get("profile", "unknown")),
            controller_state=str(snap.get("controller_state", "idle")),
            bottleneck=str(snap.get("bottleneck", "unknown")),
            active_game=str(game.get("display_name") or game.get("package") or "Idle"),
            target_fps=int(frame.get("target_fps", 120)),
            current_fps=float(frame.get("current_fps", 0.0)),
            avg_fps=float(frame.get("avg_fps", 0.0)),
            low_1pct_fps=float(frame.get("low_1pct_fps", 0.0)),
            low_0_1pct_fps=float(frame.get("low_0_1pct_fps", 0.0)),
            p50_ms=float(frame.get("p50_frame_time_ms", 0.0)),
            p95_ms=float(frame.get("p95_frame_time_ms", 0.0)),
            p99_ms=float(frame.get("p99_frame_time_ms", 0.0)),
            variance_ms2=float(frame.get("frame_time_variance_ms2", 0.0)),
            missed_deadlines=int(frame.get("missed_deadlines", 0)),
            missed_ratio=float(frame.get("missed_deadline_ratio", 0.0)),
            jank_events=int(frame.get("jank_events", 0)),
            recent_frame_times_ms=[float(x) for x in frame.get("recent_frame_times_ms", [])],
            recent_frame_seq_end=int(frame.get("recent_frame_seq_end", 0)),
            cpu_little_pct=cpu_lit,
            cpu_big_pct=cpu_big,
            cpu_little_mhz=int(cpu.get("little_cur_khz", 0)) // 1000,
            cpu_big_mhz=int(cpu.get("big_cur_khz", 0)) // 1000,
            per_core_mhz=per_core[:8],
            big_active_cpus=int(cpu.get("big_active_cpus", 2)),
            gpu_util_pct=gpu_pct,
            gpu_freq_mhz=gpu_cur // 1_000_000,
            cpu_temp_c=cpu_c,
            gpu_temp_c=gpu_c,
            skin_temp_c=skin_c,
            battery_temp_c=batt_c,
            battery_level_pct=thermal.get("battery_level_pct"),
            battery_current_ma=batt_ma,
            thermal_throttling=bool(thermal.get("thermal_throttling_active", False)),
            daemon_rss_kb=int(snap.get("daemon_rss_kb", 0)),
            daemon_cpu_pct=float(snap.get("daemon_cpu_pct", 0.0)),
            azenith_running=bool(az.get("running", False)),
            azenith_profile=str(az.get("profile", "unknown")),
            azenith_thermalcore=bool(az.get("thermalcore_enabled", False)),
            uclamp_min=int(act.get("target_uclamp_min", 0)),
            big_min_cpus=int(act.get("big_min_cpus", 2)),
            gpu_floor_mhz=(int(gpu_floor) // 1_000_000) if gpu_floor else None,
            clamped_tids_count=int(act.get("clamped_tids_count", 0)),
            clamped_thread_names=list(act.get("clamped_thread_names") or []),
            actual_top_app_uclamp_min_pct=act.get("actual_top_app_uclamp_min_pct"),
            actual_big_min_cpus=act.get("actual_big_min_cpus"),
            gpu_saturated=gpu_sat,
            cpu_saturated=cpu_sat,
            little_saturated=lit_sat,
            thermal_warning=therm_w,
            hw_thermal_throttled=hw_t,
            simultaneous_flags=sim_flags,
            transport_type=transport_type,
            usb_online=thermal.get("usb_online"),
            battery_status=str(thermal.get("battery_status", "")),
            raw_snapshot=snap,
        )


class TelemetryBuffer:
    """Bounded circular buffer holding recent live telemetry samples."""

    def __init__(self, max_samples: int = 1800) -> None:
        self.samples: Deque[TelemetrySample] = deque(maxlen=max_samples)

    def append(self, sample: TelemetrySample) -> None:
        self.samples.append(sample)

    def clear(self) -> None:
        self.samples.clear()

    def latest(self) -> Optional[TelemetrySample]:
        return self.samples[-1] if self.samples else None

    def as_list(self) -> List[TelemetrySample]:
        return list(self.samples)


@dataclass
class BenchmarkRunRecord:
    run_id: str
    condition: str  # "A_AZENITH_ONLY" | "B_MONITORING_ONLY" | "C_ADAPTIVE_CPU" | "D_COORDINATED"
    label: str
    started_ms: int
    ended_ms: int
    game_package: str
    azenith_profile: str
    target_fps: int
    notes: str
    samples: List[TelemetrySample]
    transport_type: str = "unknown"
    interrupted: bool = False
    interruption_reason: str = ""
    power_condition: str = ""
    raw_frame_intervals_ms: List[float] = field(default_factory=list)
