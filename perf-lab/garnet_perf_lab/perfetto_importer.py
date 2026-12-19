from __future__ import annotations

from dataclasses import dataclass
import json
import os
import sqlite3
from typing import Dict, List


@dataclass
class FrameTimelineEvent:
    token: int
    layer_or_process: str
    expected_start_ns: int
    expected_end_ns: int
    actual_start_ns: int
    actual_end_ns: int
    present_type: str
    jank_type: str

    @property
    def expected_dur_ms(self) -> float:
        return max(0.0, (self.expected_end_ns - self.expected_start_ns) / 1_000_000.0)

    @property
    def actual_dur_ms(self) -> float:
        return max(0.0, (self.actual_end_ns - self.actual_start_ns) / 1_000_000.0)

    @property
    def missed_deadline(self) -> bool:
        return self.actual_end_ns > self.expected_end_ns or "Late" in self.present_type or (
            self.jank_type not in ("None", "", "0")
        )


@dataclass
class PerfettoSummary:
    source_path: str
    total_frames: int
    missed_frames: int
    jank_pct: float
    avg_actual_ms: float
    p99_actual_ms: float
    jank_breakdown: Dict[str, int]
    events: List[FrameTimelineEvent]
    note: str


def import_perfetto_trace(path: str) -> PerfettoSummary:
    """
    Imports FrameTimeline data from:
    1. Exported SQLite / TraceProcessor DB (.db / .sqlite) containing expected/actual_frame_timeline_slice
    2. Structured Perfetto FrameTimeline JSON (.json)
    3. Raw .perfetto-trace binary (reports reference metadata cleanly if trace_processor is unavailable)
    """
    ext = os.path.splitext(path)[1].lower()
    if ext == ".json":
        return _parse_json_timeline(path)
    if ext in (".db", ".sqlite"):
        return _parse_sqlite_timeline(path)

    size_bytes = os.path.getsize(path) if os.path.exists(path) else 0
    return PerfettoSummary(
        source_path=path,
        total_frames=0,
        missed_frames=0,
        jank_pct=0.0,
        avg_actual_ms=0.0,
        p99_actual_ms=0.0,
        jank_breakdown={},
        events=[],
        note=(
            f"Binary Perfetto trace ({size_bytes} bytes) referenced. Export SQL/JSON FrameTimeline slices via "
            "Perfetto UI or trace_processor_shell (`expected_frame_timeline_slice` / `actual_frame_timeline_slice`) "
            "for direct timeline parsing."
        ),
    )


def _parse_json_timeline(path: str) -> PerfettoSummary:
    with open(path, "r", encoding="utf-8") as f:
        data = json.load(f)
    raw_events = data.get("frame_timeline", data if isinstance(data, list) else [])
    events: List[FrameTimelineEvent] = []
    for item in raw_events:
        events.append(
            FrameTimelineEvent(
                token=int(item.get("token", 0)),
                layer_or_process=str(item.get("layer", item.get("process", "unknown"))),
                expected_start_ns=int(item.get("expected_start_ns", 0)),
                expected_end_ns=int(item.get("expected_end_ns", 0)),
                actual_start_ns=int(item.get("actual_start_ns", 0)),
                actual_end_ns=int(item.get("actual_end_ns", 0)),
                present_type=str(item.get("present_type", "On time")),
                jank_type=str(item.get("jank_type", "None")),
            )
        )
    return _summarize_events(path, events, "Parsed Perfetto FrameTimeline JSON")


def _parse_sqlite_timeline(path: str) -> PerfettoSummary:
    conn = sqlite3.connect(path)
    try:
        cur = conn.cursor()
        cur.execute(
            """
            SELECT a.display_frame_token, COALESCE(a.layer_name, a.name, 'SurfaceFlinger'),
                   e.ts, e.ts + e.dur, a.ts, a.ts + a.dur,
                   COALESCE(a.present_type, 'Unknown'), COALESCE(a.jank_type, 'None')
            FROM actual_frame_timeline_slice a
            LEFT JOIN expected_frame_timeline_slice e
              ON a.display_frame_token = e.display_frame_token
            ORDER BY a.ts ASC
            LIMIT 20000
            """
        )
        events = [
            FrameTimelineEvent(
                token=int(r[0] or 0),
                layer_or_process=str(r[1]),
                expected_start_ns=int(r[2] or r[4] or 0),
                expected_end_ns=int(r[3] or r[5] or 0),
                actual_start_ns=int(r[4] or 0),
                actual_end_ns=int(r[5] or 0),
                present_type=str(r[6]),
                jank_type=str(r[7]),
            )
            for r in cur.fetchall()
        ]
        return _summarize_events(path, events, "Parsed TraceProcessor SQLite FrameTimeline")
    except sqlite3.Error as exc:
        return PerfettoSummary(
            source_path=path,
            total_frames=0,
            missed_frames=0,
            jank_pct=0.0,
            avg_actual_ms=0.0,
            p99_actual_ms=0.0,
            jank_breakdown={},
            events=[],
            note=f"SQLite query error: {exc}",
        )
    finally:
        conn.close()


def _summarize_events(path: str, events: List[FrameTimelineEvent], note: str) -> PerfettoSummary:
    if not events:
        return PerfettoSummary(path, 0, 0, 0.0, 0.0, 0.0, {}, [], f"{note}: 0 frame slices found")
    durs = sorted(e.actual_dur_ms for e in events)
    missed = [e for e in events if e.missed_deadline]
    breakdown: Dict[str, int] = {}
    for e in missed:
        breakdown[e.jank_type] = breakdown.get(e.jank_type, 0) + 1
    p99 = durs[int((len(durs) - 1) * 0.99)]
    return PerfettoSummary(
        source_path=path,
        total_frames=len(events),
        missed_frames=len(missed),
        jank_pct=(len(missed) / len(events)) * 100.0,
        avg_actual_ms=sum(durs) / len(durs),
        p99_actual_ms=p99,
        jank_breakdown=breakdown,
        events=events,
        note=note,
    )
