from __future__ import annotations

from typing import List
from PySide6.QtWidgets import QFrame, QLabel, QVBoxLayout
import pyqtgraph as pg

pg.setConfigOption("background", "#0B0D11")
pg.setConfigOption("foreground", "#9BA5B5")
pg.setConfigOptions(antialias=True)


class MetricReadout(QFrame):
    def __init__(self, title: str, unit: str = "", parent=None) -> None:
        super().__init__(parent)
        self.setStyleSheet(
            "QFrame { background:#13161D; border:1px solid #242936; border-radius:8px; }"
            "QLabel { border:none; }"
        )
        layout = QVBoxLayout(self)
        layout.setContentsMargins(10, 8, 10, 8)
        layout.setSpacing(2)

        self.title_lbl = QLabel(title)
        self.title_lbl.setStyleSheet("color:#697386; font-size:11px;")
        self.value_lbl = QLabel("--")
        self.value_lbl.setStyleSheet("color:#ECEFF4; font-size:19px; font-weight:600;")
        self.meta_lbl = QLabel(unit)
        self.meta_lbl.setStyleSheet("color:#9BA5B5; font-size:10px;")

        layout.addWidget(self.title_lbl)
        layout.addWidget(self.value_lbl)
        layout.addWidget(self.meta_lbl)

    def set_value(self, value: str, meta: str = "", color: str = "#ECEFF4") -> None:
        self.value_lbl.setText(value)
        self.value_lbl.setStyleSheet(f"color:{color}; font-size:19px; font-weight:600;")
        if meta:
            self.meta_lbl.setText(meta)


class FrameTimePlotWidget(pg.PlotWidget):
    def __init__(self, parent=None) -> None:
        super().__init__(parent=parent, title="Frame Intervals (ms) vs Target Budget")
        self.setLabel("left", "Frame Time", units="ms")
        self.setLabel("bottom", "Recent Frames")
        self.showGrid(x=True, y=True, alpha=0.25)
        self.setYRange(0, 25)
        self.curve = self.plot(pen=pg.mkPen("#E03E4E", width=2))
        self.line_120 = pg.InfiniteLine(pos=8.33, angle=0, pen=pg.mkPen("#2FB57D", style=pg.QtCore.Qt.DashLine))
        self.line_60 = pg.InfiniteLine(pos=16.67, angle=0, pen=pg.mkPen("#E59A2E", style=pg.QtCore.Qt.DashLine))
        self.addItem(self.line_120)
        self.addItem(self.line_60)

    def update_frames(self, frame_times_ms: List[float], target_fps: int) -> None:
        budget = 1000.0 / max(target_fps, 1)
        self.line_120.setPos(budget)
        if frame_times_ms:
            self.curve.setData(list(range(len(frame_times_ms))), frame_times_ms)
        else:
            self.curve.setData([], [])


class MultiSeriesPlotWidget(pg.PlotWidget):
    def __init__(self, title: str, y_label: str, series_specs: List[tuple[str, str]], parent=None) -> None:
        super().__init__(parent=parent, title=title)
        self.setLabel("left", y_label)
        self.setLabel("bottom", "Sample Window")
        self.showGrid(x=True, y=True, alpha=0.25)
        self.addLegend(offset=(10, 10))
        self.curves = {
            name: self.plot(name=name, pen=pg.mkPen(color, width=2))
            for name, color in series_specs
        }

    def update_series(self, data_map: dict[str, List[float]]) -> None:
        for name, vals in data_map.items():
            if name in self.curves:
                self.curves[name].setData(list(range(len(vals))), vals)
