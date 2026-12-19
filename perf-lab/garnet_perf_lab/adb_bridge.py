from __future__ import annotations

from collections import deque
import os
import shutil
import subprocess
import time
from typing import Deque, Dict, List, Optional, Tuple

from .models import TelemetrySample


class AdbTransportError(RuntimeError):
    pass


class AdbDisconnectedError(AdbTransportError):
    pass


def find_adb_executable() -> Optional[str]:
    in_path = shutil.which("adb")
    if in_path:
        return in_path
    candidates = [
        os.path.join(os.environ.get("LOCALAPPDATA", ""), "Android", "Sdk", "platform-tools", "adb.exe"),
        os.path.join(os.environ.get("USERPROFILE", ""), "AppData", "Local", "Android", "Sdk", "platform-tools", "adb.exe"),
        r"C:\platform-tools\adb.exe",
    ]
    for c in candidates:
        if c and os.path.isfile(c):
            return c
    return None


def classify_transport(serial: str, raw_line: str = "") -> str:
    """Distinguishes physical USB ADB transport from Wireless/TCP ADB."""
    s = serial.strip().lower()
    r = raw_line.strip().lower()
    if (
        "_adb-tls-connect" in s
        or "_adb._tcp" in s
        or ":" in s
        or s.endswith("._tcp")
        or "_adb-tls-connect" in r
        or "usb:" not in r and "." in s
    ):
        return "wireless"
    return "usb"


def is_garnet_device(meta: Dict[str, str]) -> bool:
    return (
        meta.get("device") == "garnet"
        or meta.get("model") == "23122PCD1G"
        or str(meta.get("product", "")).startswith("garnet")
    )


class _PersistentShell:
    """Single long-lived `adb -s <serial> shell` pipe to prevent per-tick fork overhead."""

    def __init__(self, adb_path: str, serial: str) -> None:
        self.adb_path = adb_path
        self.serial = serial
        self._proc: Optional[subprocess.Popen[str]] = None
        self.cached_zones: List[Tuple[str, str]] = []

    @property
    def alive(self) -> bool:
        return self._proc is not None and self._proc.poll() is None

    def open(self) -> None:
        self.close()
        self._proc = subprocess.Popen(
            [self.adb_path, "-s", self.serial, "shell"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        # Cache filtered thermal zones once on session open (eliminates 76-zone loops per tick)
        discover = (
            'for z in /sys/class/thermal/thermal_zone*; do '
            'tp=$(head -n 1 "$z/type" 2>/dev/null); '
            'case "$tp" in cpuss*|cpu-0-*|cpu-1-*|gpuss*|quiet_therm|battery) '
            'echo "$z|$tp";; esac; done; echo "__GFAS_END__"\n'
        )
        lines = self.exec_block(discover, timeout=6.0)
        zones: List[Tuple[str, str]] = []
        for ln in lines:
            if "|" in ln:
                zp, zt = ln.split("|", 1)
                zones.append((zp.strip(), zt.strip()))
        self.cached_zones = zones

    def exec_block(self, script_with_end_sentinel: str, timeout: float = 4.0) -> List[str]:
        if not self.alive or self._proc is None or self._proc.stdin is None or self._proc.stdout is None:
            raise AdbDisconnectedError(f"Persistent ADB shell closed for {self.serial}")
        try:
            self._proc.stdin.write(script_with_end_sentinel)
            if not script_with_end_sentinel.endswith("\n"):
                self._proc.stdin.write("\n")
            self._proc.stdin.flush()
        except OSError as exc:
            self.close()
            raise AdbDisconnectedError(f"ADB shell write error on {self.serial}: {exc}") from exc

        out: List[str] = []
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            ln = self._proc.stdout.readline()
            if not ln:
                self.close()
                raise AdbDisconnectedError(f"ADB USB/transport EOF on {self.serial}")
            s = ln.rstrip("\r\n")
            if s == "__GFAS_END__":
                return out
            out.append(s)
        self.close()
        raise AdbDisconnectedError(f"ADB persistent shell timeout on {self.serial}")

    def close(self) -> None:
        proc = self._proc
        self._proc = None
        self.cached_zones = []
        if proc is None:
            return
        try:
            if proc.stdin:
                proc.stdin.write("exit\n")
                proc.stdin.flush()
        except OSError:
            pass
        try:
            proc.terminate()
            proc.wait(timeout=1.5)
        except (OSError, subprocess.TimeoutExpired):
            try:
                proc.kill()
            except OSError:
                pass


class AdbDeviceManager:
    """
    USB-first ADB transport manager for POCO X6 5G (garnet / 23122PCD1G).
    Uses a persistent ADB shell session and SurfaceFlinger ring-buffer deduplication
    matching engine/src/observer/surfaceflinger.rs & stats.rs without modifying device controls.
    """

    def __init__(self, adb_path: Optional[str] = None) -> None:
        self.adb_path = adb_path or find_adb_executable() or "adb"
        self._prev_cpu_stats: Optional[List[Tuple[int, int]]] = None
        self._cached_layer: Optional[str] = None
        self._last_present_ns: int = 0
        self._sf_ring: Deque[int] = deque(maxlen=120)
        self._new_intervals_ms: List[float] = []
        self._refresh_period_ns: int = 8_333_333
        self._shell: Optional[_PersistentShell] = None

    def close(self) -> None:
        if self._shell is not None:
            self._shell.close()
            self._shell = None

    def reset_observer_state(self) -> None:
        self._cached_layer = None
        self._last_present_ns = 0
        self._sf_ring.clear()
        self._new_intervals_ms.clear()
        self._prev_cpu_stats = None

    def list_devices(self, include_unauthorized: bool = False) -> List[Dict[str, object]]:
        out = self._run_adb(["devices", "-l"])
        devices: List[Dict[str, object]] = []
        for line in out.splitlines()[1:]:
            parts = line.strip().split()
            if len(parts) < 2:
                continue
            serial, state = parts[0], parts[1]
            if state == "device":
                authorized = True
            elif state == "unauthorized" and include_unauthorized:
                authorized = False
            else:
                continue
            meta: Dict[str, object] = {
                "serial": serial,
                "state": state,
                "authorized": authorized,
                "model": "",
                "device": "",
                "product": "",
                "transport_id": "",
                "raw": line.strip(),
            }
            for tok in parts[2:]:
                if ":" in tok:
                    k, v = tok.split(":", 1)
                    meta[k] = v
            meta["transport_type"] = classify_transport(serial, line)
            meta["is_garnet"] = is_garnet_device({k: str(v) for k, v in meta.items()})
            devices.append(meta)
        return devices

    def select_device(
        self,
        preferred_serial: Optional[str] = None,
        allow_wireless_fallback: bool = False,
    ) -> Dict[str, object]:
        """
        Selects an authorized POCO X6 5G device with strict USB-first priority.
        Never defaults to Wireless ADB unless allow_wireless_fallback=True and explicitly allowed.
        Requires explicit serial if multiple matching devices are attached.
        """
        all_seen = self.list_devices(include_unauthorized=True)
        authorized = [d for d in all_seen if d["authorized"]]
        unauth = [d for d in all_seen if not d["authorized"]]

        if not authorized:
            if unauth:
                s = unauth[0]["serial"]
                raise AdbTransportError(
                    f"Device {s} is unauthorized. Unlock phone and accept USB Debugging RSA prompt."
                )
            raise AdbDisconnectedError(
                "No authorized ADB device detected. Connect POCO X6 5G via USB-C cable with USB Debugging enabled."
            )

        if preferred_serial:
            for d in authorized:
                if d["serial"] == preferred_serial:
                    if d["transport_type"] != "usb" and not allow_wireless_fallback:
                        raise AdbTransportError(
                            f"Selected device {preferred_serial} uses Wireless ADB; USB-C ADB is required."
                        )
                    return d
            raise AdbDisconnectedError(f"Selected ADB device {preferred_serial} is no longer connected.")

        usb_devs = [d for d in authorized if d["transport_type"] == "usb"]
        usb_garnet = [d for d in usb_devs if d["is_garnet"]]
        if len(usb_garnet) == 1:
            return usb_garnet[0]
        if len(usb_garnet) > 1:
            serials = ", ".join(str(d["serial"]) for d in usb_garnet)
            raise AdbTransportError(
                f"Multiple USB garnet devices connected ({serials}); explicit device selection required."
            )
        if len(usb_devs) == 1:
            return usb_devs[0]
        if len(usb_devs) > 1:
            serials = ", ".join(str(d["serial"]) for d in usb_devs)
            raise AdbTransportError(
                f"Multiple USB Android devices connected ({serials}); explicit device selection required."
            )

        if not allow_wireless_fallback:
            wireless_list = ", ".join(str(d["serial"]) for d in authorized)
            raise AdbTransportError(
                f"Only Wireless ADB detected ({wireless_list}), and USB-C ADB is configured as mandatory primary. "
                "Plug in USB-C data cable or explicitly enable Wireless fallback."
            )

        wl_garnet = [d for d in authorized if d["is_garnet"]]
        candidates = wl_garnet if wl_garnet else authorized
        if len(candidates) > 1:
            serials = ", ".join(str(d["serial"]) for d in candidates)
            raise AdbTransportError(
                f"Multiple Wireless ADB devices detected ({serials}); explicit device selection required."
            )
        return candidates[0]

    def check_connection_health(self, serial: str, expected_transport: str) -> Dict[str, object]:
        """Ensures device remains online on the exact expected transport (prevents silent USB->Wireless fallback)."""
        devs = self.list_devices(include_unauthorized=True)
        for d in devs:
            if d["serial"] == serial:
                if not d["authorized"]:
                    raise AdbDisconnectedError(f"Device {serial} became unauthorized.")
                if d["transport_type"] != expected_transport:
                    raise AdbDisconnectedError(
                        f"Transport changed on {serial} ({expected_transport} -> {d['transport_type']}); aborting silent fallback."
                    )
                return d
        raise AdbDisconnectedError(f"{expected_transport.upper()} ADB connection lost for {serial}")

    def setup_forward(self, serial: str, local_port: int = 47621, remote_port: int = 47621) -> None:
        self._run_adb(["-s", serial, "forward", f"tcp:{local_port}", f"tcp:{remote_port}"])

    def cleanup_forward(self, serial: Optional[str], local_port: int = 47621) -> None:
        if not serial:
            return
        try:
            self._run_adb(["-s", serial, "forward", "--remove", f"tcp:{local_port}"], timeout=3.0)
        except RuntimeError:
            pass

    def read_daemon_token(self, serial: str, token_path: str = "/data/adb/garnet-fas/run/ipc.token") -> Optional[str]:
        try:
            out = self._run_adb(["-s", serial, "shell", f"su -c 'head -n 1 {token_path} 2>/dev/null'"])
            tok = out.strip()
            return tok if tok.startswith("gfas_") else None
        except RuntimeError:
            return None

    def _ensure_shell(self, serial: str) -> _PersistentShell:
        if self._shell is not None and (not self._shell.alive or self._shell.serial != serial):
            self._shell.close()
            self._shell = None
        if self._shell is None:
            sh = _PersistentShell(self.adb_path, serial)
            sh.open()
            self._shell = sh
        return self._shell

    def collect_readonly_baseline_sample(
        self,
        serial: str,
        target_package: str = "com.mobile.legends",
        target_fps: int = 120,
        transport_type: str = "usb",
        sensitivity: float = 0.70,
    ) -> TelemetrySample:
        """
        Read-only Condition A collector using ONE persistent ADB shell session,
        pre-cached thermal zone paths, USB/battery state, and a SurfaceFlinger
        presentation-timestamp ring buffer matching engine/src/observer/surfaceflinger.rs.
        Never modifies any CPU, GPU, thermal, or charging control node.
        """
        now_ms = int(time.time() * 1000)
        sh = self._ensure_shell(serial)

        if not self._cached_layer:
            self._cached_layer = self._discover_layer_via_shell(sh, target_package)

        layer_arg = f"'{self._cached_layer}'" if self._cached_layer else ""
        therm_cmds = "\n".join(
            f'echo "{zt}=$(head -n 1 {zp}/temp 2>/dev/null)"' for zp, zt in sh.cached_zones
        )
        script = (
            'echo "===SF==="\n'
            + (f'dumpsys SurfaceFlinger --latency {layer_arg} 2>/dev/null | head -n 132\n' if layer_arg else "")
            + 'echo "===STAT==="\n'
            + 'head -n 9 /proc/stat\n'
            + 'echo "===CPUFREQ==="\n'
            + 'head -n 1 /sys/devices/system/cpu/cpu[0-7]/cpufreq/scaling_cur_freq 2>/dev/null\n'
            + 'echo "===CPUCAP==="\n'
            + 'for p in '
            + '/sys/devices/system/cpu/cpufreq/policy0/cpuinfo_max_freq '
            + '/sys/devices/system/cpu/cpufreq/policy0/scaling_max_freq '
            + '/sys/devices/system/cpu/cpufreq/policy4/cpuinfo_max_freq '
            + '/sys/devices/system/cpu/cpufreq/policy4/scaling_max_freq '
            + '/sys/devices/system/cpu/cpu4/core_ctl/active_cpus '
            + '/sys/devices/system/cpu/cpu4/core_ctl/min_cpus; do head -n 1 "$p" 2>/dev/null || echo 0; done\n'
            + 'echo "===GPU==="\n'
            + 'head -n 1 /sys/class/kgsl/kgsl-3d0/gpu_busy_percentage 2>/dev/null || echo "0 %"\n'
            + 'head -n 1 /sys/class/kgsl/kgsl-3d0/gpubusy 2>/dev/null || echo "0 0"\n'
            + 'head -n 1 /sys/class/kgsl/kgsl-3d0/devfreq/cur_freq 2>/dev/null || echo 0\n'
            + 'head -n 1 /sys/class/kgsl/kgsl-3d0/devfreq/max_freq 2>/dev/null || echo 940000000\n'
            + 'head -n 1 /sys/class/kgsl/kgsl-3d0/thermal_pwrlevel 2>/dev/null || echo 0\n'
            + 'echo "===THERM==="\n'
            + (therm_cmds + "\n" if therm_cmds else "")
            + 'echo "===BATT==="\n'
            + 'head -n 1 /sys/class/power_supply/battery/temp 2>/dev/null || echo 0\n'
            + 'head -n 1 /sys/class/power_supply/battery/capacity 2>/dev/null || echo 0\n'
            + 'head -n 1 /sys/class/power_supply/battery/current_now 2>/dev/null || echo 0\n'
            + 'head -n 1 /sys/class/power_supply/battery/status 2>/dev/null || echo Unknown\n'
            + 'head -n 1 /sys/class/power_supply/usb/online 2>/dev/null || echo -1\n'
            + 'echo "===AZ==="\n'
            + 'head -n 1 /data/adb/.config/AZenith/API/current_profile 2>/dev/null || echo 0\n'
            + 'getprop persist.sys.azenith.state 2>/dev/null\n'
            + 'echo "__GFAS_END__"\n'
        )
        lines = sh.exec_block(script, timeout=5.0)
        return self._parse_readonly_lines(
            lines,
            now_ms,
            target_package,
            target_fps,
            transport_type,
            sensitivity=sensitivity,
        )

    def _discover_layer_via_shell(self, sh: _PersistentShell, package: str) -> Optional[str]:
        lines = sh.exec_block('dumpsys SurfaceFlinger --list 2>/dev/null; echo "__GFAS_END__"\n', timeout=5.0)
        return _select_best_layer(lines, package)

    def _parse_readonly_lines(
        self,
        raw_lines: List[str],
        now_ms: int,
        target_package: str,
        target_fps: int,
        transport_type: str = "usb",
        sensitivity: float = 0.70,
    ) -> TelemetrySample:
        sections: Dict[str, List[str]] = {}
        cur_sec = ""
        for raw in raw_lines:
            line = raw.strip()
            if line.startswith("===") and line.endswith("==="):
                cur_sec = line.strip("=")
                sections[cur_sec] = []
            elif cur_sec:
                sections[cur_sec].append(line)

        # SurfaceFlinger presentation-timestamp ring buffer matching engine/src/observer/surfaceflinger.rs
        sf_lines = sections.get("SF", [])
        if sf_lines and sf_lines[0].isdigit() and int(sf_lines[0]) > 0:
            self._refresh_period_ns = int(sf_lines[0])

        parsed_rows = 0
        self._new_intervals_ms.clear()
        for ln in sf_lines[1:]:
            parts = ln.split()
            if len(parts) < 3:
                continue
            try:
                actual = int(parts[1])
            except ValueError:
                continue
            if actual <= 0 or actual >= 9223372036854775807:
                continue
            parsed_rows += 1
            if actual > self._last_present_ns:
                if self._last_present_ns > 0:
                    dt_ms = (actual - self._last_present_ns) / 1_000_000.0
                    if 0.1 < dt_ms <= 250.0:
                        self._new_intervals_ms.append(round(dt_ms, 3))
                self._last_present_ns = actual
                self._sf_ring.append(actual)

        if parsed_rows == 0 and len(sf_lines) <= 1:
            self._cached_layer = None

        intervals: List[float] = []
        ring_list = list(self._sf_ring)
        for prev_ns, cur_ns in zip(ring_list[:-1], ring_list[1:]):
            if cur_ns <= prev_ns:
                continue
            dt_ms = (cur_ns - prev_ns) / 1_000_000.0
            if 0.1 < dt_ms <= 250.0:
                intervals.append(dt_ms)

        budget = 1000.0 / max(target_fps, 1)
        if len(intervals) >= 2:
            avg_ft = sum(intervals) / len(intervals)
            avg_fps = 1000.0 / avg_ft if avg_ft > 0.0 else 0.0
            cur_tail = intervals[-min(6, len(intervals)):]
            cur_fps = 1000.0 / (sum(cur_tail) / len(cur_tail))
            srt = sorted(intervals)
            p50 = srt[int((len(srt) - 1) * 0.50)]
            p95 = srt[int((len(srt) - 1) * 0.95)]
            p99 = srt[int((len(srt) - 1) * 0.99)]
            n1 = max(1, int(len(srt) * 0.01 + 0.999))
            n01 = max(1, int(len(srt) * 0.001 + 0.999))
            low1 = 1000.0 / (sum(srt[-n1:]) / n1)
            low01 = 1000.0 / (sum(srt[-n01:]) / n01)
            var = sum((x - avg_ft) ** 2 for x in intervals) / len(intervals)
            missed = sum(1 for x in intervals if x > budget * 1.12)
            jank = sum(1 for x in intervals if x > budget * 1.5)
            conf = "measured"
        else:
            avg_fps = cur_fps = low1 = low01 = p50 = p95 = p99 = var = 0.0
            missed = jank = 0
            conf = "unavailable"

        # CPU /proc/stat delta
        little_pct = big_pct = total_pct = 0.0
        cur_stats: List[Tuple[int, int]] = []
        for ln in sections.get("STAT", []):
            if ln.startswith("cpu") and not ln.startswith("cpu "):
                nums = [int(x) for x in ln.split()[1:] if x.isdigit()]
                if len(nums) >= 4:
                    idle = nums[3] + (nums[4] if len(nums) > 4 else 0)
                    tot = sum(nums)
                    cur_stats.append((tot - idle, tot))
        if self._prev_cpu_stats and len(cur_stats) >= 8 and len(self._prev_cpu_stats) >= 8:
            utils = []
            for (pa, pt), (ca, ct) in zip(self._prev_cpu_stats[:8], cur_stats[:8]):
                dt = max(1, ct - pt)
                utils.append(max(0.0, min(100.0, ((ca - pa) / dt) * 100.0)))
            little_pct = sum(utils[:4]) / 4.0
            big_pct = sum(utils[4:8]) / 4.0
            total_pct = sum(utils[:8]) / 8.0
        if len(cur_stats) >= 8:
            self._prev_cpu_stats = cur_stats

        # head -n 1 across multiple files prints ==> headers; extract numeric lines cleanly
        freqs = [int(x) // 1000 for x in sections.get("CPUFREQ", []) if x.isdigit()]
        while len(freqs) < 8:
            freqs.append(0)

        gpu_lines = [ln for ln in sections.get("GPU", []) if not ln.startswith("==>")]
        gpu_pct = 0.0
        gpu_mhz = 0
        gpu_max_mhz = 940
        gpu_pwrlevel = 0
        if len(gpu_lines) >= 1 and "%" in gpu_lines[0]:
            try:
                gpu_pct = max(0.0, min(100.0, float(gpu_lines[0].replace("%", "").strip())))
            except ValueError:
                gpu_pct = 0.0
        if gpu_pct == 0.0 and len(gpu_lines) >= 2 and " " in gpu_lines[1]:
            parts = gpu_lines[1].split()
            if len(parts) >= 2 and parts[0].isdigit() and parts[1].isdigit() and int(parts[1]) > 0:
                gpu_pct = max(0.0, min(100.0, (int(parts[0]) / int(parts[1])) * 100.0))
        if len(gpu_lines) >= 3 and gpu_lines[2].isdigit():
            gpu_mhz = int(gpu_lines[2]) // 1_000_000
        if len(gpu_lines) >= 4 and gpu_lines[3].isdigit():
            gpu_max_mhz = max(1, int(gpu_lines[3]) // 1_000_000)
        if len(gpu_lines) >= 5 and gpu_lines[4].isdigit():
            gpu_pwrlevel = int(gpu_lines[4])

        cap_lines = [ln for ln in sections.get("CPUCAP", []) if ln.isdigit()]
        vendor_caps: List[str] = []
        big_max_khz = 2400000
        big_active_cpus = 2
        big_min_cpus = 2
        if len(cap_lines) >= 4:
            p0_info, p0_scal, p4_info, p4_scal = (int(x) for x in cap_lines[:4])
            big_max_khz = p4_scal if p4_scal > 0 else p4_info
            if p0_info > 0 and 0 < p0_scal < p0_info:
                vendor_caps.append(f"little_max_capped={p0_scal // 1000}MHz/{p0_info // 1000}MHz")
            if p4_info > 0 and 0 < p4_scal < p4_info:
                vendor_caps.append(f"big_max_capped={p4_scal // 1000}MHz/{p4_info // 1000}MHz")
        if len(cap_lines) >= 5:
            big_active_cpus = int(cap_lines[4])
        if len(cap_lines) >= 6:
            big_min_cpus = int(cap_lines[5])

        cpu_c = gpu_c = skin_c = batt_c = 0.0
        cpu_sensor = "cpuss"
        for ln in sections.get("THERM", []):
            if "=" not in ln:
                continue
            zt, raw_v = ln.split("=", 1)
            raw_v = raw_v.strip()
            if not raw_v.lstrip("-").isdigit():
                continue
            val = int(raw_v)
            if val <= -100_000 or val > 200_000:
                continue
            deg = val / 1000.0
            if zt.startswith("cpu") and zt != "cpu_therm":
                if deg > cpu_c:
                    cpu_c = deg
                    cpu_sensor = zt
            elif zt.startswith("gpuss"):
                gpu_c = max(gpu_c, deg)
            elif zt == "quiet_therm":
                skin_c = max(skin_c, deg)
            elif zt == "battery":
                batt_c = max(batt_c, deg)

        batt_lines = sections.get("BATT", [])
        if len(batt_lines) > 0 and batt_lines[0].lstrip("-").isdigit():
            t = int(batt_lines[0])
            if 0 < t < 1000:
                batt_c = t / 10.0
        batt_lvl = int(batt_lines[1]) if len(batt_lines) > 1 and batt_lines[1].isdigit() else None
        batt_ma = int(batt_lines[2]) / 1000.0 if len(batt_lines) > 2 and batt_lines[2].lstrip("-").isdigit() else None
        batt_status = batt_lines[3] if len(batt_lines) > 3 else ""
        usb_online: Optional[bool] = None
        if len(batt_lines) > 4 and batt_lines[4] in ("0", "1"):
            usb_online = batt_lines[4] == "1"

        az_lines = sections.get("AZ", [])
        az_prof_num = int(az_lines[0]) if len(az_lines) > 0 and az_lines[0].isdigit() else 0
        az_prof = {1: "performance", 2: "balanced", 3: "eco"}.get(az_prof_num, "unknown")
        az_running = len(az_lines) > 1 and az_lines[1] == "running"

        # Simultaneous non-exclusive bottleneck signals (mirrors engine/src/controller/classifier.rs)
        cpu_sat = big_pct >= 72.0 or total_pct >= 75.0
        lit_sat = little_pct >= 82.0
        gpu_sat = gpu_pct >= 76.0 or (gpu_max_mhz > 0 and gpu_mhz >= int(gpu_max_mhz * 0.90) and gpu_pct >= 62.0)
        therm_warn = cpu_c >= 78.0 or gpu_c >= 74.0 or skin_c >= 46.5 or batt_c >= 44.5
        hw_throt = gpu_pwrlevel > 0 or len(vendor_caps) > 0
        sim_flags: List[str] = []
        if cpu_sat:
            sim_flags.append("cpu_saturated")
        if lit_sat:
            sim_flags.append("little_saturated")
        if gpu_sat:
            sim_flags.append("gpu_saturated")
        if therm_warn:
            sim_flags.append("thermal_warning")
        if hw_throt:
            sim_flags.append("hw_thermal_throttled")

        missed_ratio = (missed / len(intervals)) if intervals else 0.0
        sens = max(0.1, min(1.0, float(sensitivity)))
        miss_threshold = 0.08 - (sens * 0.05)
        p95_limit_ms = budget * (1.28 - sens * 0.14)
        if conf == "unavailable" or len(self._sf_ring) < 8:
            bottleneck = "unknown"
        elif gpu_pwrlevel > 0 or therm_warn:
            bottleneck = "thermal_limited"
        elif missed_ratio <= miss_threshold and (not intervals or p95 <= p95_limit_ms):
            bottleneck = "stable"
        elif cpu_sat and gpu_sat:
            bottleneck = "combined_cpu_gpu"
        elif cpu_sat:
            bottleneck = "cpu_bound"
        elif gpu_sat:
            bottleneck = "gpu_bound"
        elif big_pct >= 45.0 or var > 4.0:
            bottleneck = "memory_or_bandwidth"
        else:
            bottleneck = "cpu_bound"

        return TelemetrySample(
            timestamp_ms=now_ms,
            source="adb_readonly_baseline",
            confidence=conf,
            device_codename="garnet",
            operating_mode="azenith_only",
            profile="baseline",
            controller_state="azenith_only",
            bottleneck=bottleneck,
            active_game=target_package if intervals else "Idle",
            target_fps=target_fps,
            current_fps=cur_fps,
            avg_fps=avg_fps,
            low_1pct_fps=low1,
            low_0_1pct_fps=low01,
            p50_ms=p50,
            p95_ms=p95,
            p99_ms=p99,
            variance_ms2=var,
            missed_deadlines=missed,
            missed_ratio=missed_ratio,
            jank_events=jank,
            recent_frame_times_ms=intervals[-90:],
            new_frame_intervals_ms=list(self._new_intervals_ms),
            cpu_little_pct=little_pct,
            cpu_big_pct=big_pct,
            cpu_little_mhz=freqs[0],
            cpu_big_mhz=freqs[4],
            per_core_mhz=freqs[:8],
            big_active_cpus=big_active_cpus,
            gpu_util_pct=gpu_pct,
            gpu_freq_mhz=gpu_mhz,
            cpu_temp_c=cpu_c,
            gpu_temp_c=gpu_c,
            skin_temp_c=skin_c,
            battery_temp_c=batt_c,
            battery_level_pct=batt_lvl,
            battery_current_ma=batt_ma,
            thermal_throttling=(gpu_pwrlevel > 0),
            azenith_running=az_running,
            azenith_profile=az_prof,
            big_min_cpus=big_min_cpus,
            gpu_saturated=gpu_sat,
            cpu_saturated=cpu_sat,
            little_saturated=lit_sat,
            thermal_warning=therm_warn,
            hw_thermal_throttled=hw_throt,
            simultaneous_flags=sim_flags,
            transport_type=transport_type,
            usb_online=usb_online,
            battery_status=batt_status,
            raw_snapshot={
                "cpu": {"big_max_khz": big_max_khz},
                "gpu": {"thermal_pwrlevel": gpu_pwrlevel, "cur_freq_hz": gpu_mhz * 1_000_000},
                "thermal": {
                    "cpu_max_sensor": cpu_sensor,
                    "vendor_cap_reasons": vendor_caps,
                    "usb_online": usb_online,
                    "battery_status": batt_status,
                },
            },
        )

    def _run_adb(self, args: List[str], timeout: float = 6.0) -> str:
        try:
            proc = subprocess.run(
                [self.adb_path] + args,
                capture_output=True,
                text=True,
                timeout=timeout,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            raise RuntimeError(f"ADB command failed: {exc}") from exc
        if proc.returncode != 0:
            raise RuntimeError(proc.stderr.strip() or f"ADB exited {proc.returncode}")
        return proc.stdout


def _select_best_layer(lines: List[str], package: str) -> Optional[str]:
    plain_sv: Optional[str] = None
    fallback: Optional[str] = None
    for line in lines:
        s = line.strip()
        if "layer=" in s:
            s = s.split("layer=", 1)[1]
            for marker in (" parentId=", " relativeParentId=", " z="):
                idx = s.find(marker)
                if idx != -1:
                    s = s[:idx]
            s = s.strip()
        if package not in s:
            continue
        if (
            s.startswith("ActivityRecord")
            or "ActivityRecordInputSink" in s
            or s.startswith("Background for ")
            or s.startswith("Bounds for ")
        ):
            continue
        if "SurfaceView[" in s:
            if "(BLAST)" in s:
                return s
            if plain_sv is None:
                plain_sv = s
        elif fallback is None:
            fallback = s
    return plain_sv or fallback
