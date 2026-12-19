from __future__ import annotations

from dataclasses import asdict
import json
import os
import time
from typing import Dict, List, Optional

from PySide6.QtCore import QThread, QTimer, Signal
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QFileDialog,
    QGridLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QMainWindow,
    QMessageBox,
    QPushButton,
    QPlainTextEdit,
    QSpinBox,
    QTableWidget,
    QTableWidgetItem,
    QTabWidget,
    QVBoxLayout,
    QWidget,
)
import pyqtgraph.exporters

from .adb_bridge import AdbDeviceManager, AdbDisconnectedError, AdbTransportError
from .analyzer import compare_conditions, summarize_condition
from .ipc_client import DaemonIpcError, GarnetDaemonClient
from .models import BenchmarkRunRecord, TelemetryBuffer, TelemetrySample
from .perfetto_importer import import_perfetto_trace
from .report_generator import export_comparison_html, export_run_csv, export_run_json
from .widgets import FrameTimePlotWidget, MetricReadout, MultiSeriesPlotWidget


class TelemetryWorker(QThread):
    sample_ready = Signal(object)
    logs_ready = Signal(list)
    status_changed = Signal(str, bool)  # message, is_connected
    connection_lost = Signal(str)

    def __init__(
        self,
        adb_mgr: AdbDeviceManager,
        ipc: GarnetDaemonClient,
        serial: str,
        transport_type: str,
        use_adb_baseline: bool,
    ) -> None:
        super().__init__()
        self.adb_mgr = adb_mgr
        self.ipc = ipc
        self.serial = serial
        self.transport_type = transport_type
        self.use_adb_baseline = use_adb_baseline
        self._running = True

    def stop(self) -> None:
        self._running = False

    def run(self) -> None:
        forwarded = False
        had_disconnect = False
        next_tick = time.monotonic()
        while self._running:
            try:
                self.adb_mgr.check_connection_health(self.serial, self.transport_type)
                if had_disconnect:
                    self.adb_mgr.reset_observer_state()
                    forwarded = False
                    had_disconnect = False

                if self.use_adb_baseline:
                    sample = self.adb_mgr.collect_readonly_baseline_sample(
                        self.serial, transport_type=self.transport_type
                    )
                    self.status_changed.emit(
                        f"{self.transport_type.upper()} Read-Only Baseline · {self.serial}",
                        True,
                    )
                    self.sample_ready.emit(sample)
                else:
                    if not forwarded:
                        self.adb_mgr.setup_forward(self.serial, 47621, 47621)
                        tok = self.adb_mgr.read_daemon_token(self.serial)
                        if tok:
                            self.ipc.set_token(tok)
                        forwarded = True
                    snap = self.ipc.get_snapshot()
                    sample = TelemetrySample.from_daemon_snapshot(
                        snap, source="daemon_ipc", transport_type=self.transport_type
                    )
                    self.status_changed.emit(
                        f"Connected [{self.transport_type.upper()}] IPC · {self.serial}",
                        True,
                    )
                    self.sample_ready.emit(sample)
                    try:
                        logs = self.ipc.get_logs(120)
                        self.logs_ready.emit(logs)
                    except DaemonIpcError:
                        pass
            except Exception as exc:
                forwarded = False
                had_disconnect = True
                self.ipc.close()
                self.adb_mgr.close()
                self.adb_mgr.cleanup_forward(self.serial, 47621)
                msg = f"Disconnected [{self.transport_type.upper()}]: {exc}"
                self.status_changed.emit(msg, False)
                self.connection_lost.emit(str(exc))

            # Maintain consistent 750 ms deadline-paced collection cadence
            next_tick += 0.75
            now = time.monotonic()
            if next_tick < now:
                next_tick = now
            while self._running and time.monotonic() < next_tick:
                rem_ms = int((next_tick - time.monotonic()) * 1000.0)
                if rem_ms <= 0:
                    break
                self.msleep(min(100, rem_ms))

        self.ipc.close()
        self.adb_mgr.close()
        self.adb_mgr.cleanup_forward(self.serial, 47621)


class PerfLabMainWindow(QMainWindow):
    def __init__(self) -> None:
        super().__init__()
        self.setWindowTitle("Garnet FAS Performance Lab — POCO X6 5G Workstation")
        self.resize(1280, 820)

        self.adb_mgr = AdbDeviceManager()
        self.ipc = GarnetDaemonClient()
        self.buffer = TelemetryBuffer(max_samples=1800)
        self.worker: Optional[TelemetryWorker] = None

        self.runs_by_condition: Dict[str, List[BenchmarkRunRecord]] = {
            "A_AZENITH_ONLY": [],
            "B_MONITORING_ONLY": [],
            "C_ADAPTIVE_CPU": [],
            "D_COORDINATED": [],
        }
        self.perfetto_refs: List[str] = []
        self._active_bench_condition: Optional[str] = None
        self._active_bench_samples: List[TelemetrySample] = []
        self._active_bench_start_ms: int = 0
        self._active_transport: str = "usb"
        self.interrupted_runs: List[BenchmarkRunRecord] = []
        self._bench_timer = QTimer(self)
        self._bench_timer.setSingleShot(True)
        self._bench_timer.timeout.connect(self._finish_benchmark_run)
        self._all_logs: List[str] = []

        self._apply_dark_style()
        self._build_ui()
        self.refresh_adb_devices()

    def _apply_dark_style(self) -> None:
        self.setStyleSheet(
            """
            QMainWindow, QWidget { background-color:#0B0D11; color:#ECEFF4; font-family:'Segoe UI'; font-size:12px; }
            QTabWidget::pane { border:1px solid #242936; background:#0B0D11; }
            QTabBar::tab { background:#13161D; color:#9BA5B5; padding:8px 14px; border:1px solid #242936; }
            QTabBar::tab:selected { background:#1A1E28; color:#ECEFF4; border-bottom:2px solid #E03E4E; }
            QPushButton { background:#1A1E28; color:#ECEFF4; border:1px solid #2C3344; border-radius:6px; padding:6px 12px; }
            QPushButton:hover { border-color:#E03E4E; }
            QComboBox, QLineEdit, QSpinBox { background:#13161D; color:#ECEFF4; border:1px solid #242936; border-radius:6px; padding:5px; }
            QTableWidget { background:#13161D; gridline-color:#242936; border:1px solid #242936; }
            QHeaderView::section { background:#1A1E28; color:#9BA5B5; border:1px solid #242936; padding:5px; }
            QPlainTextEdit { background:#13161D; color:#CBD5E1; border:1px solid #242936; font-family:Consolas; font-size:11px; }
            """
        )

    def _build_ui(self) -> None:
        root = QWidget()
        self.setCentralWidget(root)
        main_layout = QVBoxLayout(root)
        main_layout.setContentsMargins(10, 10, 10, 10)
        main_layout.setSpacing(8)

        # Top connection toolbar
        bar = QHBoxLayout()
        self.device_combo = QComboBox()
        self.refresh_btn = QPushButton("Scan ADB")
        self.refresh_btn.clicked.connect(self.refresh_adb_devices)
        self.source_combo = QComboBox()
        self.source_combo.addItems(["Daemon IPC (ADB Forward)", "ADB Read-Only Baseline (Condition A)"])
        self.allow_wireless_chk = QCheckBox("Allow Wireless Fallback")
        self.allow_wireless_chk.setChecked(False)
        self.allow_wireless_chk.stateChanged.connect(lambda _s: self.refresh_adb_devices())
        self.connect_btn = QPushButton("Connect")
        self.connect_btn.setStyleSheet("background:#E03E4E; border:none; font-weight:600;")
        self.connect_btn.clicked.connect(self.toggle_connection)
        self.load_sample_btn = QPushButton("Load Sample Data")
        self.load_sample_btn.clicked.connect(self.load_bundled_sample_data)
        self.status_lbl = QLabel("USB-C Primary · Disconnected")
        self.status_lbl.setStyleSheet("color:#9BA5B5;")

        bar.addWidget(QLabel("Device:"))
        bar.addWidget(self.device_combo, 2)
        bar.addWidget(self.refresh_btn)
        bar.addWidget(self.allow_wireless_chk)
        bar.addWidget(QLabel("Source:"))
        bar.addWidget(self.source_combo, 2)
        bar.addWidget(self.connect_btn)
        bar.addWidget(self.load_sample_btn)
        bar.addWidget(self.status_lbl, 2)
        main_layout.addLayout(bar)

        self.tabs = QTabWidget()
        main_layout.addWidget(self.tabs)

        self._build_dashboard_tab()
        self._build_hardware_tab()
        self._build_fas_tab()
        self._build_azenith_tab()
        self._build_benchmark_tab()
        self._build_analyzer_tab()
        self._build_logs_tab()

    def _build_dashboard_tab(self) -> None:
        tab = QWidget()
        lay = QVBoxLayout(tab)
        grid = QGridLayout()

        self.m_cur_fps = MetricReadout("Instant FPS", "Measured")
        self.m_avg_fps = MetricReadout("Avg FPS", "Calculated")
        self.m_low1 = MetricReadout("1% Low", "Calculated")
        self.m_low01 = MetricReadout("0.1% Low", "Calculated")
        self.m_p50_95_99 = MetricReadout("P50 / P95 / P99", "ms")
        self.m_miss_jank = MetricReadout("Missed / Jank", "Deadlines")
        self.m_state = MetricReadout("FAS State", "Controller")
        self.m_source = MetricReadout("Data Source", "Confidence")

        cards = [
            self.m_cur_fps, self.m_avg_fps, self.m_low1, self.m_low01,
            self.m_p50_95_99, self.m_miss_jank, self.m_state, self.m_source,
        ]
        for idx, w in enumerate(cards):
            grid.addWidget(w, idx // 4, idx % 4)
        lay.addLayout(grid)

        plots = QHBoxLayout()
        self.frame_plot = FrameTimePlotWidget()
        self.fps_plot = MultiSeriesPlotWidget("FPS Timeline", "FPS", [("Avg FPS", "#2FB57D"), ("1% Low", "#E59A2E")])
        plots.addWidget(self.frame_plot, 1)
        plots.addWidget(self.fps_plot, 1)
        lay.addLayout(plots, 1)
        self.tabs.addTab(tab, "Dashboard")

    def _build_hardware_tab(self) -> None:
        tab = QWidget()
        lay = QVBoxLayout(tab)
        grid = QGridLayout()
        self.hw_a55 = MetricReadout("Cortex-A55 (0-3)", "Measured")
        self.hw_a78 = MetricReadout("Cortex-A78 (4-7)", "Measured")
        self.hw_gpu = MetricReadout("Adreno 710 GPU", "KGSL gpubusy")
        self.hw_therm = MetricReadout("Thermal Peak", "CPU / GPU / Skin")
        self.hw_batt = MetricReadout("Battery", "Temp / Current")
        self.hw_cores = MetricReadout("Per-Core MHz (0..7)", "Measured")
        for idx, w in enumerate([self.hw_a55, self.hw_a78, self.hw_gpu, self.hw_therm, self.hw_batt, self.hw_cores]):
            grid.addWidget(w, idx // 3, idx % 3)
        lay.addLayout(grid)

        self.hw_plot = MultiSeriesPlotWidget(
            "CPU / GPU / Thermal Timeline",
            "% / °C",
            [("A55 %", "#2FB57D"), ("A78 %", "#E03E4E"), ("GPU %", "#38BDF8"), ("CPU °C", "#E59A2E")],
        )
        lay.addWidget(self.hw_plot, 1)
        self.tabs.addTab(tab, "Hardware")

    def _build_fas_tab(self) -> None:
        tab = QWidget()
        lay = QVBoxLayout(tab)
        ctrl_row = QHBoxLayout()
        self.fas_mode_combo = QComboBox()
        self.fas_mode_combo.addItems(["monitoring_only", "adaptive", "disabled"])
        self.fas_prof_combo = QComboBox()
        self.fas_prof_combo.addItems(["balanced", "gaming", "competitive", "custom"])
        apply_btn = QPushButton("Apply via Authorized Daemon IPC")
        apply_btn.clicked.connect(self._apply_fas_via_ipc)
        ctrl_row.addWidget(QLabel("Authorized Mode:"))
        ctrl_row.addWidget(self.fas_mode_combo)
        ctrl_row.addWidget(QLabel("Profile:"))
        ctrl_row.addWidget(self.fas_prof_combo)
        ctrl_row.addWidget(apply_btn)
        ctrl_row.addStretch()
        lay.addLayout(ctrl_row)

        self.fas_info = QPlainTextEdit()
        self.fas_info.setReadOnly(True)
        lay.addWidget(self.fas_info, 1)
        self.tabs.addTab(tab, "FAS")

    def _build_azenith_tab(self) -> None:
        tab = QWidget()
        lay = QVBoxLayout(tab)
        self.az_info = QPlainTextEdit()
        self.az_info.setReadOnly(True)
        lay.addWidget(self.az_info)
        self.tabs.addTab(tab, "AZenith")

    def _build_benchmark_tab(self) -> None:
        tab = QWidget()
        lay = QVBoxLayout(tab)
        row = QHBoxLayout()
        self.bench_cond_combo = QComboBox()
        self.bench_cond_combo.addItems(["A_AZENITH_ONLY", "B_MONITORING_ONLY", "C_ADAPTIVE_CPU", "D_COORDINATED"])
        self.bench_dur_spin = QSpinBox()
        self.bench_dur_spin.setRange(10, 600)
        self.bench_dur_spin.setValue(45)
        self.bench_notes_edit = QLineEdit("MLBB 120Hz classic/teamfight scenario")
        self.bench_start_btn = QPushButton("Start Timed Run")
        self.bench_start_btn.setStyleSheet("background:#2FB57D; color:#000; font-weight:600; border:none;")
        self.bench_start_btn.clicked.connect(self._start_benchmark_run)
        self.bench_stop_btn = QPushButton("Stop & Save")
        self.bench_stop_btn.clicked.connect(self._finish_benchmark_run)
        export_graph_btn = QPushButton("Export Plot PNG")
        export_graph_btn.clicked.connect(self._export_plot_png)

        row.addWidget(QLabel("Condition:"))
        row.addWidget(self.bench_cond_combo)
        row.addWidget(QLabel("Sec:"))
        row.addWidget(self.bench_dur_spin)
        row.addWidget(self.bench_notes_edit, 1)
        row.addWidget(self.bench_start_btn)
        row.addWidget(self.bench_stop_btn)
        row.addWidget(export_graph_btn)
        lay.addLayout(row)

        self.bench_table = QTableWidget(0, 10)
        self.bench_table.setHorizontalHeaderLabels(
            ["Condition", "Runs", "Samples", "Avg FPS", "1% Low", "0.1% Low", "P95 ms", "P99 ms", "Missed %", "Daemon CPU / RSS"]
        )
        lay.addWidget(self.bench_table, 1)
        self.tabs.addTab(tab, "Benchmark")

    def _build_analyzer_tab(self) -> None:
        tab = QWidget()
        lay = QVBoxLayout(tab)
        row = QHBoxLayout()
        run_ana_btn = QPushButton("Run Statistical A/B/C/D Analysis")
        run_ana_btn.setStyleSheet("background:#E03E4E; border:none; font-weight:600;")
        run_ana_btn.clicked.connect(self._run_analysis)
        import_perf_btn = QPushButton("Import Perfetto Trace / FrameTimeline")
        import_perf_btn.clicked.connect(self._import_perfetto)
        export_html_btn = QPushButton("Export HTML + CSV/JSON Bundle")
        export_html_btn.clicked.connect(self._export_reports)

        row.addWidget(run_ana_btn)
        row.addWidget(import_perf_btn)
        row.addWidget(export_html_btn)
        row.addStretch()
        lay.addLayout(row)

        self.analyzer_out = QPlainTextEdit()
        self.analyzer_out.setReadOnly(True)
        lay.addWidget(self.analyzer_out, 1)
        self.tabs.addTab(tab, "Analyzer")

    def _build_logs_tab(self) -> None:
        tab = QWidget()
        lay = QVBoxLayout(tab)
        top = QHBoxLayout()
        self.log_search = QLineEdit()
        self.log_search.setPlaceholderText("Filter logs by keyword (e.g. WARN, game, arbiter)...")
        self.log_search.textChanged.connect(self._render_logs)
        top.addWidget(self.log_search)
        lay.addLayout(top)
        self.log_view = QPlainTextEdit()
        self.log_view.setReadOnly(True)
        lay.addWidget(self.log_view, 1)
        self.tabs.addTab(tab, "Logs")

    def refresh_adb_devices(self) -> None:
        self.device_combo.clear()
        allow_wl = self.allow_wireless_chk.isChecked() if hasattr(self, "allow_wireless_chk") else False
        try:
            devs = self.adb_mgr.list_devices(include_unauthorized=True)
            # USB devices first, garnet preferred
            devs.sort(
                key=lambda d: (
                    0 if d["transport_type"] == "usb" else 1,
                    0 if d["is_garnet"] else 1,
                    0 if d["authorized"] else 1,
                )
            )
            shown = 0
            for d in devs:
                if d["transport_type"] == "wireless" and not allow_wl:
                    continue
                t_tag = str(d["transport_type"]).upper()
                auth_tag = "AUTH" if d["authorized"] else "UNAUTH"
                label = f"[{t_tag}/{auth_tag}] {d['serial']} ({d.get('model') or d.get('device') or 'Android'})"
                self.device_combo.addItem(label, (d["serial"], d["transport_type"], d["authorized"]))
                shown += 1
            if shown == 0:
                if any(d["transport_type"] == "wireless" for d in devs) and not allow_wl:
                    self.device_combo.addItem("Wireless ADB seen (plug USB-C or check Wireless Fallback)", None)
                else:
                    self.device_combo.addItem("No USB ADB devices connected", None)
        except Exception as exc:
            self.device_combo.addItem(f"ADB error: {exc}", None)

    def toggle_connection(self) -> None:
        if self.worker is not None:
            self.worker.stop()
            self.worker.wait(2500)
            self.worker = None
            self.connect_btn.setText("Connect")
            self.status_lbl.setText("Disconnected")
            self.status_lbl.setStyleSheet("color:#9BA5B5;")
            return

        allow_wl = self.allow_wireless_chk.isChecked()
        data = self.device_combo.currentData()
        if not data:
            try:
                sel = self.adb_mgr.select_device(allow_wireless_fallback=allow_wl)
                serial = str(sel["serial"])
                t_type = str(sel["transport_type"])
            except (AdbTransportError, RuntimeError) as exc:
                QMessageBox.warning(self, "USB-C ADB Required", str(exc))
                return
        else:
            serial, t_type, authorized = data
            if not authorized:
                QMessageBox.warning(self, "Device Unauthorized", f"Unlock phone and accept USB Debugging prompt for {serial}.")
                return
            if t_type != "usb" and not allow_wl:
                QMessageBox.warning(self, "USB-C ADB Required", "USB-C ADB is primary; enable Wireless Fallback explicitly to use Wireless ADB.")
                return

        self._active_transport = str(t_type)
        use_baseline = self.source_combo.currentIndex() == 1
        self.worker = TelemetryWorker(self.adb_mgr, self.ipc, str(serial), str(t_type), use_baseline)
        self.worker.sample_ready.connect(self._on_sample)
        self.worker.logs_ready.connect(self._on_logs)
        self.worker.status_changed.connect(self._on_status)
        self.worker.connection_lost.connect(self._on_connection_lost)
        self.worker.start()
        self.connect_btn.setText("Disconnect")

    def _on_connection_lost(self, reason: str) -> None:
        if self._active_bench_condition is not None:
            self._bench_timer.stop()
            cond = self._active_bench_condition
            samples = list(self._active_bench_samples)
            self._active_bench_condition = None
            self.bench_start_btn.setText("Start Timed Run")
            self.bench_start_btn.setEnabled(True)
            rec = BenchmarkRunRecord(
                run_id=f"{cond}_INTERRUPTED_{int(time.time())}",
                condition=cond,
                label=f"{cond} (INTERRUPTED)",
                started_ms=self._active_bench_start_ms,
                ended_ms=int(time.time() * 1000),
                game_package="com.mobile.legends",
                azenith_profile=samples[-1].azenith_profile if samples else "unknown",
                target_fps=samples[-1].target_fps if samples else 120,
                notes=self.bench_notes_edit.text(),
                samples=samples,
                transport_type=self._active_transport,
                interrupted=True,
                interruption_reason=reason,
            )
            self.interrupted_runs.append(rec)
            QMessageBox.critical(
                self,
                "ADB Connection Lost During Benchmark",
                f"Run '{cond}' was marked INTERRUPTED ({len(samples)} captured samples preserved separately) because USB/ADB disconnected:\n{reason}\n\n"
                "Reconnect USB-C and start a fresh valid run.",
            )

    def closeEvent(self, event) -> None:
        if self.worker is not None:
            self.worker.stop()
            self.worker.wait(2500)
            self.worker = None
        super().closeEvent(event)

    def _on_status(self, msg: str, ok: bool) -> None:
        color = "#2FB57D" if ok else "#E03E4E"
        self.status_lbl.setText(msg)
        self.status_lbl.setStyleSheet(f"color:{color}; font-weight:600;")

    def _on_sample(self, s: TelemetrySample) -> None:
        self.buffer.append(s)
        if self._active_bench_condition is not None:
            self._active_bench_samples.append(s)

        measured = s.confidence == "measured"
        self.m_cur_fps.set_value(f"{s.current_fps:.1f}" if measured else "--", f"Target {s.target_fps}", "#E03E4E" if measured else "#697386")
        self.m_avg_fps.set_value(f"{s.avg_fps:.1f}" if measured else "--", "Rolling mean")
        self.m_low1.set_value(f"{s.low_1pct_fps:.1f}" if measured else "--", "Slowest 1%")
        self.m_low01.set_value(f"{s.low_0_1pct_fps:.1f}" if measured else "--", "Slowest 0.1%")
        self.m_p50_95_99.set_value(
            f"{s.p50_ms:.1f} / {s.p95_ms:.1f} / {s.p99_ms:.1f}" if measured else "--",
            "P50 / P95 / P99 ms",
        )
        self.m_miss_jank.set_value(f"{s.missed_ratio*100:.1f}% ({s.jank_events})" if measured else "--", "Missed / Jank")
        self.m_state.set_value(s.controller_state.upper(), f"Bottleneck: {s.bottleneck}")
        self.m_source.set_value(s.source, f"Confidence: {s.confidence}")

        self.frame_plot.update_frames(s.recent_frame_times_ms, s.target_fps)

        hist = self.buffer.as_list()[-180:]
        self.fps_plot.update_series({
            "Avg FPS": [x.avg_fps for x in hist],
            "1% Low": [x.low_1pct_fps for x in hist],
        })

        # Hardware tab
        self.hw_a55.set_value(f"{s.cpu_little_pct:.0f}%", f"{s.cpu_little_mhz} MHz")
        self.hw_a78.set_value(f"{s.cpu_big_pct:.0f}%", f"{s.cpu_big_mhz} MHz ({s.big_active_cpus}/4 online)")
        self.hw_gpu.set_value(f"{s.gpu_util_pct:.0f}%", f"{s.gpu_freq_mhz} MHz")
        self.hw_therm.set_value(
            f"{s.cpu_temp_c:.1f}° / {s.gpu_temp_c:.1f}°",
            f"Skin {s.skin_temp_c:.1f}°C · {'THROTTLING' if s.thermal_throttling else 'Nominal'}",
            "#E59A2E" if s.thermal_throttling else "#ECEFF4",
        )
        batt_cur = f"{s.battery_current_ma:.0f} mA" if s.battery_current_ma is not None else "N/A"
        usb_str = "USB ON" if s.usb_online is True else ("USB OFF" if s.usb_online is False else "USB ?")
        chg_str = f"{s.battery_status or 'Unknown'} ({usb_str})"
        self.hw_batt.set_value(f"{s.battery_temp_c:.1f}°C", f"Lvl {s.battery_level_pct or '--'}% · {batt_cur} · {chg_str}")
        self.hw_cores.set_value(" ".join(str(m) for m in s.per_core_mhz[:4]), "A78: " + " ".join(str(m) for m in s.per_core_mhz[4:8]))
        self.hw_plot.update_series({
            "A55 %": [x.cpu_little_pct for x in hist],
            "A78 %": [x.cpu_big_pct for x in hist],
            "GPU %": [x.gpu_util_pct for x in hist],
            "CPU °C": [x.cpu_temp_c for x in hist],
        })

        # FAS & AZenith tabs
        self.fas_info.setPlainText(
            f"Operating Mode: {s.operating_mode}\n"
            f"Profile: {s.profile}\n"
            f"Controller State: {s.controller_state}\n"
            f"Primary Bottleneck: {s.bottleneck}\n"
            f"Simultaneous Signals: {', '.join(s.simultaneous_flags) or 'none'}\n"
            f"Transport / Power: {s.transport_type} | usb_online={s.usb_online} | batt={s.battery_status}\n"
            f"Active Game: {s.active_game}\n"
            f"Requested Uclamp Min: {s.uclamp_min}/1024\n"
            f"Requested A78 Min CPUs: {s.big_min_cpus}\n"
            f"Requested GPU Floor: {s.gpu_floor_mhz or 'Unmodified'}\n"
            f"Daemon RSS: {s.daemon_rss_kb} KB\n"
            f"Daemon CPU%: {s.daemon_cpu_pct:.2f}%\n"
        )
        self.az_info.setPlainText(
            f"AZenith Running: {s.azenith_running}\n"
            f"AZenith Active Profile: {s.azenith_profile}\n"
            f"AZenith ThermalCore: {s.azenith_thermalcore}\n"
            "Resource Ownership:\n"
            "  - CPUFreq policy0/policy4 governors & max_freq -> AZenith / PowerHAL (Read-only for FAS)\n"
            "  - Per-Task Uclamp (sched_setattr) -> Garnet FAS\n"
            "  - Top-App Cgroup Uclamp -> Garnet FAS\n"
            "  - Big Cluster core_ctl min_cpus -> Garnet FAS\n"
            "  - Adreno 710 KGSL devfreq -> Blocked for FAS when AZenith running\n"
        )

    def _on_logs(self, logs: list) -> None:
        self._all_logs = [str(x) for x in logs]
        self._render_logs()

    def _render_logs(self) -> None:
        q = self.log_search.text().strip().lower()
        lines = [ln for ln in self._all_logs if not q or q in ln.lower()]
        self.log_view.setPlainText("\n".join(lines))

    def _apply_fas_via_ipc(self) -> None:
        if not self.ipc.connected:
            QMessageBox.warning(self, "IPC Disconnected", "Connect via Daemon IPC before changing FAS mode/profile.")
            return
        try:
            m = self.fas_mode_combo.currentText()
            p = self.fas_prof_combo.currentText()
            self.ipc.set_operating_mode(m)
            self.ipc.set_profile(p)
            self._all_logs.append(f"[PC-LAB][INFO] Applied mode={m} profile={p} via authorized IPC")
            self._render_logs()
        except DaemonIpcError as exc:
            QMessageBox.critical(self, "IPC Error", str(exc))

    def _start_benchmark_run(self) -> None:
        if self.worker is None:
            QMessageBox.warning(self, "Not Connected", "Connect to device telemetry first.")
            return
        cond = self.bench_cond_combo.currentText()
        dur_sec = self.bench_dur_spin.value()
        self._active_bench_condition = cond
        self._active_bench_samples = []
        self._active_bench_start_ms = int(time.time() * 1000)
        self._bench_timer.start(dur_sec * 1000)
        self.bench_start_btn.setText(f"Recording {cond} ({dur_sec}s)...")
        self.bench_start_btn.setEnabled(False)

    def _finish_benchmark_run(self) -> None:
        self._bench_timer.stop()
        cond = self._active_bench_condition
        if cond is None:
            return
        samples = list(self._active_bench_samples)
        self._active_bench_condition = None
        self.bench_start_btn.setText("Start Timed Run")
        self.bench_start_btn.setEnabled(True)

        az_prof = samples[-1].azenith_profile if samples else "unknown"
        tgt_fps = samples[-1].target_fps if samples else 120
        rec = BenchmarkRunRecord(
            run_id=f"{cond}_{int(time.time())}",
            condition=cond,
            label=cond,
            started_ms=self._active_bench_start_ms,
            ended_ms=int(time.time() * 1000),
            game_package="com.mobile.legends",
            azenith_profile=az_prof,
            target_fps=tgt_fps,
            notes=self.bench_notes_edit.text(),
            samples=samples,
            transport_type=self._active_transport,
            power_condition=f"usb_online={samples[-1].usb_online if samples else 'unknown'}, status={samples[-1].battery_status if samples else ''}",
        )
        self.runs_by_condition[cond].append(rec)
        self._refresh_benchmark_table()

    def _refresh_benchmark_table(self) -> None:
        self.bench_table.setRowCount(0)
        for cond, runs in self.runs_by_condition.items():
            s = summarize_condition(cond, runs)
            if s is None:
                continue
            r = self.bench_table.rowCount()
            self.bench_table.insertRow(r)
            vals = [
                cond, str(s.run_count), str(s.total_samples),
                f"{s.avg_fps:.2f}", f"{s.low_1pct_fps:.2f}", f"{s.low_0_1pct_fps:.2f}",
                f"{s.p95_ms:.2f}", f"{s.p99_ms:.2f}", f"{s.missed_deadline_pct:.2f}%",
                f"{s.avg_daemon_cpu_pct:.1f}% / {s.avg_daemon_rss_kb:.0f} KB",
            ]
            for c_idx, v in enumerate(vals):
                self.bench_table.setItem(r, c_idx, QTableWidgetItem(v))

    def _run_analysis(self) -> None:
        base = self.runs_by_condition["A_AZENITH_ONLY"]
        lines: List[str] = []
        for cand in ["B_MONITORING_ONLY", "C_ADAPTIVE_CPU", "D_COORDINATED"]:
            res = compare_conditions(base, self.runs_by_condition[cand], "A_AZENITH_ONLY", cand)
            lines.append(f"=== {cand} vs A_AZENITH_ONLY ===")
            lines.append(f"Verdict: {res.verdict} (Comparable: {res.comparable})")
            for w in res.comparability_warnings:
                lines.append(f"  [Comparability Warning] {w}")
            for f in res.findings:
                lines.append(f"  - {f}")
            lines.append("")
        self.analyzer_out.setPlainText("\n".join(lines))

    def _import_perfetto(self) -> None:
        path, _ = QFileDialog.getOpenFileName(
            self, "Import Perfetto Trace / FrameTimeline", "", "Perfetto Files (*.json *.db *.sqlite *.perfetto-trace);;All (*.*)"
        )
        if not path:
            return
        summary = import_perfetto_trace(path)
        self.perfetto_refs.append(path)
        msg = (
            f"\n=== Perfetto Import: {os.path.basename(path)} ===\n"
            f"Note: {summary.note}\n"
            f"Total Frames: {summary.total_frames} | Missed: {summary.missed_frames} ({summary.jank_pct:.2f}%)\n"
            f"Avg Actual Dur: {summary.avg_actual_ms:.2f} ms | P99 Actual Dur: {summary.p99_actual_ms:.2f} ms\n"
            f"Jank Breakdown: {json.dumps(summary.jank_breakdown)}\n"
        )
        self.analyzer_out.appendPlainText(msg)

    def _export_plot_png(self) -> None:
        out_dir = QFileDialog.getExistingDirectory(self, "Select Export Directory")
        if not out_dir:
            return
        exporter = pyqtgraph.exporters.ImageExporter(self.frame_plot.plotItem)
        out_file = os.path.join(out_dir, f"garnet_frametime_{int(time.time())}.png")
        exporter.export(out_file)
        QMessageBox.information(self, "Exported", f"Saved plot PNG to {out_file}")

    def _export_reports(self) -> None:
        out_dir = QFileDialog.getExistingDirectory(self, "Select Benchmark Report Directory")
        if not out_dir:
            return
        summaries = {cond: summarize_condition(cond, runs) for cond, runs in self.runs_by_condition.items()}
        base = self.runs_by_condition["A_AZENITH_ONLY"]
        comps = [
            compare_conditions(base, self.runs_by_condition[c], "A_AZENITH_ONLY", c)
            for c in ["B_MONITORING_ONLY", "C_ADAPTIVE_CPU", "D_COORDINATED"]
        ]
        html_path = export_comparison_html(
            summaries, comps, self.perfetto_refs, os.path.join(out_dir, "garnet_benchmark_report.html")
        )
        for cond, runs in self.runs_by_condition.items():
            for r in runs:
                export_run_csv(r, os.path.join(out_dir, f"{r.run_id}.csv"))
                export_run_json(r, os.path.join(out_dir, f"{r.run_id}.json"))
        QMessageBox.information(self, "Export Complete", f"Saved HTML & CSV/JSON bundle to:\n{html_path}")

    def load_bundled_sample_data(self) -> None:
        sample_dir = os.path.join(os.path.dirname(os.path.dirname(__file__)), "sample_data")
        loaded = 0
        for cond, fname in [
            ("A_AZENITH_ONLY", "condition_a_azenith_only.json"),
            ("B_MONITORING_ONLY", "condition_b_monitoring_only.json"),
            ("C_ADAPTIVE_CPU", "condition_c_adaptive_uclamp.json"),
            ("D_COORDINATED", "condition_d_coordinated.json"),
        ]:
            fpath = os.path.join(sample_dir, fname)
            if not os.path.exists(fpath):
                continue
            with open(fpath, "r", encoding="utf-8") as f:
                data = json.load(f)
            raw_runs = data.get("runs") or [data]
            self.runs_by_condition[cond] = [
                BenchmarkRunRecord(
                    run_id=r["run_id"],
                    condition=cond,
                    label=r["label"],
                    started_ms=r["started_ms"],
                    ended_ms=r["ended_ms"],
                    game_package=r["game_package"],
                    azenith_profile=r["azenith_profile"],
                    target_fps=r["target_fps"],
                    notes=r["notes"],
                    samples=[TelemetrySample(**s) for s in r["samples"]],
                )
                for r in raw_runs
            ]
            loaded += 1
        self._refresh_benchmark_table()
        self._run_analysis()
        if loaded:
            self.tabs.setCurrentIndex(5)  # Switch to Analyzer to inspect example findings
            self._on_sample(self.runs_by_condition["C_ADAPTIVE_CPU"][0].samples[-1])
