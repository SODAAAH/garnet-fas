# GARNET FAS v4.0.0 — Stage 5B Human-Operated Validation Guide

> **HISTORICAL DOCUMENT — Original version: `v4.0.0` (2026-12-23).** Superseded for live testing by [STAGE_V410_HUMAN_VALIDATION.md](STAGE_V410_HUMAN_VALIDATION.md) and [V420_BENCHMARK_PLANS.md](V420_BENCHMARK_PLANS.md). Preserved for traceability only.

This guide covers the **human-operated** POCO X6 5G (`garnet`) validation sequence for **Mobile Legends: Bang Bang (MLBB)** Training/custom sessions. No Stage 5B gameplay results are included or claimed in Stage 5A.

## Prerequisites
- Install the verified `v4.0.0` module ZIP and Manager APK manually (only after final independent review of Stage 5A).
- Confirm daemon version reports `4.0.0` (`versionCode = 400`) and standalone mode.
- Verify config migration disabled optional D+ controls (`allow_core_ctl_min_cpus = false`, `allow_gpu_min_freq = false`, `enable_walt_tuning = false`, `enable_ufs_tuning = false`, `enable_thread_priority = false`).

## Counterbalanced A/B/C/D Test Sequence
Match starting battery level, charger state, screen brightness, ambient temperature, graphics preset, and match duration across all runs:

1. **Condition A — Stock Android:** `operating_mode = "disabled"`, `activation_tier = "monitor_only"`. Zero GARNET intervention.
2. **Condition B — Monitoring Only:** `operating_mode = "monitoring_only"`, `activation_tier = "monitor_only"`. Telemetry recorded; zero hardware writes.
3. **Condition C1 — Verified Per-Task `uclamp.min` Only (Default):** `operating_mode = "adaptive"`, `activation_tier = "autonomous"`, all optional D+ flags `false`.
4. **Condition D+ — Optional Actuators (Evaluated Separately Only After C1 Review):** Enable one flag at a time behind thermal warning block.

## Recording & Export
- Enable `record_sessions = true` in `/data/adb/garnet-fas/config/garnet-fas.toml`.
- Export session CSVs and scorecards from `/data/adb/garnet-fas/diagnostics/sessions/` (or via Manager **Diagnostics → Export**).
- Keep full-session metrics alongside active-play metrics; record `dropped_events`, `excluded_gap_count`, `scene_state`, and `thermal_zone` distribution.

## Comparison Report Template
| Metric | Stock A | Monitor B | Condition C1 | Delta (C1 vs A) |
|---|---|---|---|---|
| Active-play 1% low FPS | _pending_ | _pending_ | _pending_ | _pending_ |
| Active-play P99 frame time (ms) | _pending_ | _pending_ | _pending_ | _pending_ |
| Active-play P95 frame time (ms) | _pending_ | _pending_ | _pending_ | _pending_ |
| Avg FPS (reference only) | _pending_ | _pending_ | _pending_ | _pending_ |
| `dropped_events` cumulative | _pending_ | _pending_ | _pending_ | _pending_ |
| Peak CPU / GPU / skin / batt (°C) | _pending_ | _pending_ | _pending_ | _pending_ |
| Emergency Brake count / duration | _pending_ | _pending_ | _pending_ | _pending_ |
| Restoration integrity | _pending_ | _pending_ | _pending_ | _pending_ |

**Promotion Gate:** Condition C1 must beat Stock A on **active-play 1% low FPS and P99 frame time** across repeated counterbalanced sessions (avg FPS or lower `ThermalLimited%` alone is insufficient).
