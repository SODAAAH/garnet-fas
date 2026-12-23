# GARNET FAS — Mathematical Reference & Control Laws (v3.1.2)

> **HISTORICAL DOCUMENT — Original version: `v3.1.2` (2026-12-19).** Preserved for technical review of the `v3.1.2` equations only. Do **not** treat as current operating instructions or assume every threshold matches `v4.1.0` / `v4.2.0`. See [docs/README.md](README.md) for current guides.

> Every equation below is transcribed from executable source code in `garnet-fas/engine/src/` and `perf-lab/garnet_perf_lab/` at **v3.1.2** (`9cd9323`). Textbook formulas **not** used by the code are excluded or contrasted. Worked examples use SM7435 (`garnet`) defaults; assumed inputs are labeled `[assumed]`.

---

## 1. Frame-Time, eBPF Fast Plane & Statistical Equations (`observer/stats.rs`, `ebpf_uprobe.rs`, `surfaceflinger.rs`)

### 1.1 Target Frame Interval, Deadline & Tolerance
- **Source:** `engine/src/observer/stats.rs` (`compute_frame_metrics`), `surfaceflinger.rs:475-476` (TimeStats).
  \[
  T_{\text{target}} = \frac{1000}{\max(1, \text{FPS}_{\text{target}})} \ [\text{ms}], \quad T_{\text{deadline}} = T_{\text{target}}\!\left(1 + \frac{\text{tol}_{\%}}{100}\right), \quad \Delta_{\text{tol,ns}} = \left\lfloor \max(1.0,\; T_{\text{deadline}} - T_{\text{target}}) \cdot 10^6 \right\rfloor
  \]
- Default `missed_deadline_tolerance_pct = 12.0`. At 120 FPS: $T_{\text{target}} = 8.333\text{ ms}$, $T_{\text{deadline}} = 9.333\text{ ms}$, $\Delta_{\text{tol,ns}} = 1{,}000{,}000\text{ ns}$.

### 1.2 Frame Interval, eBPF Deduplication & Producer Isolation (v3.1.1 / v3.1.2)
- **eBPF deduplication (`ebpf_uprobe.rs:388, 510-548`, `stats.rs:117-143`):**
  - `EBPF_MIN_FRAME_GAP_NS = 1_000_000` (`1.0 ms`). Incoming event timestamp $t_k$ is accepted iff $t_k > 0$ and either window is empty or $t_k - t_{\text{prev}} \ge 1{,}000{,}000\text{ ns}$. Removes ~8× duplicate `BufferQueueProducer::queueBuffer` calls/frame (so 120 FPS fills `120` timestamps → `119` intervals, `fast_sample_count = 28`).
  - `push_ebpf_timestamps_deduped` clamps timestamps to `i64::MAX`, keeps `window_cap.max(2)`, feeds `compute_frame_metrics_from_timestamps` (`desired_present_ns = 0`, `frame_ready_ns = 0`).
- **Dominant Producer Tracker (`ebpf_uprobe.rs:395-496`):**
  - Rolling window `2.0 s` (capped at `1024` entries). Runs **before** `1.0 ms` dedup.
  - Stale re-lock: if silence since last locked-producer event $\ge 1.5\text{ s}$, clears lock and locks onto the next incoming producer (`461-466`).
  - Switchover (`clearly_dominant`): switches to candidate producer $p^*$ iff `count(p*) >= 10 && count(p*) >= 2 * count(current)` (`468`).
- **Interval & Jank (`stats.rs`):** Kept iff `0.1 < dt_ms <= idle_gap_threshold_ms` (`250.0 ms`; TimeStats hardcodes `<= 250.0`). Missed: `dt_ms > T_deadline`. Jank event: `dt_ms > 1.5 * T_target` (raw count only; no `jank_ratio` in Rust).

### 1.3 Render-to-Present & Late-Fence Ratio (BLAST-Aware)
- From SF `--latency` samples (`frame_ready_ns > 1e6 && desired_present_ns > 1e6`):
  \[
  o_i = t^{\text{ready}}_i - t^{\text{desired}}_i, \quad b = o_{\lfloor \operatorname{round}((m-1)\cdot 0.15) \rfloor}^{\text{sorted}}, \quad r_{\text{late}} = \frac{|\{i : o_i - b > \Delta_{\text{tol,ns}}\}|}{m}
  \]
- Overlaid onto eBPF-derived `FrameMetrics` from `cached_sf_metrics` (`main.rs`).

### 1.4 Mean, FPS, Variance, Percentiles & Lows (`stats.rs`)
- Window: `frame_window_size = 120`, fast window `FAST_CONTROL_WINDOW = 28`, recent slice max `90`.
  \[
  \text{FPS}_{\text{avg}} = \frac{1000}{\mu}, \quad \text{FPS}_{\text{cur}} = \frac{1000}{\operatorname{mean}(\text{last }\min(n,6))}, \quad \sigma^2 = \frac{1}{n}\sum (\Delta t_i - \mu)^2 \ (\text{no std\_dev})
  \]
  \[
  P_p = s\!\left[\min(n-1, \operatorname{round}((n-1)p))\right] \ (p \in \{0.50, 0.95, 0.99\},\ \text{no } P_{90}), \quad \text{Low}_f = \frac{1000}{\operatorname{mean}(\text{top } \max(1, \lceil n f \rceil))}
  \]
- `samples.len() == 1` still returns `MetricConfidence::Measured` with `sample_count == 0` (`stats.rs:186-203`).

### 1.5 Dynamic FPS Target Ladder (`stats.rs:4, 38-107`)
- Steps: `[30, 45, 60, 90, 120]`.
- `effective_base = max(30, base_target)` capped by `round(display_refresh_hz).max(30)` when `display_refresh_valid && refresh_hz > 0` (note: `+inf` casts to `u32::MAX` at `:50`).
- **Lock:** $|P_{50} - 1000/\text{cap}| \le 1.2\text{ ms} \land \sigma^2 \le 1.8\text{ ms}^2 \land \text{duration} \ge 2500\text{ ms}$ (using `monotonic_ms()` in v3.1.0).
- **1-tick unlock (v3.1.0 `NaN`-guarded at `stats.rs:71-75`):** `!p50.is_finite() || !variance.is_finite() || cap >= effective_base || p50 < (1000/cap)*0.82 || variance > 4.0`.

### 1.6 Truth-Gated eBPF Watchdog (`ebpf_uprobe.rs:17-19, 817-845`, `main.rs:719-725`)
\[
\text{sf\_active} = (\text{sf\_observed\_fps} \ge 15.0) \;\lor\; (\text{sf\_new\_frames} \ge 8)
\]
- `main.rs:719-725` passes `(sf_fps, sf_new)` only when `sf_new_frames_this_tick >= 8 || (sf_new_frames_this_tick > 0 && sf_corrob_fps >= 15.0)`, else `(0.0, 0)`.
- Trips when `active_since_ms > 0 && sf_active && mono_now - corroborated_zero_since_ms >= 2500 ms`. (`has_proven_events()` is **not** read by `check_corroborated_fallback`.)

---

## 2. Bottleneck Classification (`controller/classifier.rs:28-141`)

With $s = \operatorname{clamp}(\text{sensitivity}, 0.1, 1.0)$:
\[
r_{\text{miss,thr}} = 0.08 - 0.05\,s \in [0.030, 0.075], \qquad T_{P95,\text{lim}} = T_{\text{target}}(1.28 - 0.14\,s) \in [1.140, 1.266]\,T_{\text{target}}
\]
- `balanced` (`0.45`): `5.75%`, `10.14 ms`@120; `gaming`/`custom` (`0.70`): `4.50%`, `9.85 ms`; `competitive` (`0.88`): `3.60%`, `9.64 ms`.
- Flags: `cpu_sat` (`big>=72 || total>=75 || max_big>=single_core_sat_pct(88)`), `little_sat` (`>=82`, unused in primary), `gpu_sat` (`available && (util>=76 || (cur>=0.9*max && util>=62))`), `thermal_warning`, `hw_thermal_throttled`.
- Fallback GPU late-fence: `gpu.available && late_fence >= 0.25 && gpu.util >= 58 && max_big < 65 → GpuBound`.

---

## 3. ADPF PID Controller & Heuristics (`controller/state_machine.rs`)

> `AdpfPidController` includes **P + I + D** (unfiltered `d_err`, no `dt`), asymmetric gain switching across $e_k = 0$, and a separate 2-tick-gated nonlinear `jank_surge`.

### 3.1 Exact `AdpfPidController` Law (`state_machine.rs:51-130`)
1. `frame_ms` (`542-548`): `fast_p95` if `fast_sample_count > 0 && fast_p95 > 0`, else `avg_frame_time_ms` (note: still differs from `classifier.rs`, which uses `p95_frame_time_ms`!).
2. **Error & deadband (`67`):** $d_k = \text{frame\_ms} - \max(1.0, T_{\text{target}})$; $e_k = 0$ if $|d_k| \le 0.35$, else $d_k / \max(1.0, T_{\text{target}})$.
3. **Asymmetric gains (`74-81`):** Base $(K_{p0}, K_{i0}, K_{d0}) = (340s, 140s, 90s)$. Attack ($e_k > 0$): $(K_{p0}, K_{i0}, K_{d0})$. Decay ($e_k \le 0$): $(K_{p0}/3.5, K_{i0}/4.0, K_{d0}/3.0)$.
4. **Derivative:** $D_k = K_d (e_k - e_{k-1})$.
5. **Integral & anti-windup (`87-98`):** In deadband with `good_streak >= recover_windows`: $I_k = 0.90\,I_{k-1}$ (`<24 → 0`). Else clamp `[0, max_u]`, freezing positive $\Delta I$ when `at_ceiling || gpu_bound`.
6. **Jank Surge (`101-114`, v3.1.0 `!gpu_bound` gate fixed):**
   \[
   \text{severe} = (r_{\text{miss,fast}} \ge 2.5\,r_{\text{miss,thr}}) \lor (P_{99,\text{fast}} \ge 1.35\,T_{\text{target}})
   \]
   If `severe && !gpu_bound` (`gpu_tdp_conserve` passed at `571`): `streak += 1`; if `streak >= 2`: $J_k = \min(240.0, J_{k-1} + 180.0\,s)$. Else `streak = 0`, $J_k = 0.85\,J_{k-1}$ (`<12 → 0`).
7. **Output, OPP snap & derived tier:** $u_{\text{raw}} = \operatorname{round}(\operatorname{clamp}(I_k + K_p e_k + D_k + J_k, 0, \text{max\_u}))$, $u_k = \text{snap\_to\_opp}(u_{\text{raw}}, u_{k-1}, \text{max\_u})$.
8. **GPU step decay in `AdpfPid` (v3.1.0, H-6 FIXED at `618-633`):** Decrements `gpu_opp_boost_steps` by 1 whenever `good_streak > 0 && good_streak.is_multiple_of(recover_windows.max(1))`; enters `Stable` only when `snapped == 0 && gpu_opp_boost_steps == 0`.
9. **Cadence cap (v3.1.0 FIXED at `516, 822`):** Uses `effective_target <= 60` (`cadence_cap = 384`, `cadence_big_cap = min(3, max_big)`), **not** static `tuning.target_fps`.
10. **Anti-Bounce Hold:** `placement_hold_ms = 8000` (clamped `[1000, 30_000]`), Tier 1 only at `migration_floor`, Tier 2/3 capped `0`, `big_min_cpus = 2`.
11. **`applied <= requested` invariant (`851-868, 905-906`):** Enforced inside `build_plan()` (`requested` = pre-taper post-snap target). *(Note: `arbiter.rs:525, 594` can still overwrite `plan.applied_uclamp_min` with a higher cached `last_min` after `EPERM`/error.)*

---

## 4. OPP Calibration, Thread Weighting & `HotTidTracker` (`cpu/core_ctl.rs`, `cpu/uclamp.rs`)

- **Big migration floor (`core_ctl.rs:100`):** $u_{\text{mig}} = \operatorname{clamp}(\lceil c_{\text{little}} \cdot 0.82 \rceil, 256, 512)$. SM7435 (`448`): **`368`**.
- **OPP normalization & snap (`core_ctl.rs:105-163`):** $c(f) = \operatorname{round}((f / f_{\max}) \cdot c_{\text{big}})$, filtered $[u_{\text{mig}}, c_{\text{big}}]$; `±24` hysteresis band (`target.abs_diff(last_snapped) <= 24`).
- **Thread weighting (`uclamp.rs`):** $u_{\text{tid}} = \min(\text{tier\_cap}, \operatorname{clamp}(\operatorname{round}(\min(u_{\text{plan}}, 1024) \cdot w_{\text{tier}}), 1, 1024))$, defaults `1.00 / 0.75 / 0.40`.
- **`HotTidTracker` (`uclamp.rs:239-292, 948`):** `4 s` window, `cpu% = (d_ticks * 10.0 / dt_ms) * 100.0` (hardcoded `USER_HZ = 100`), Tier 1 `>= 12%`, Tier 2 `>= 7%`, 2-window streak, `MAX_PROMOTED_HOT_TIDS = 4` (max 2 T1 + 2 T2).
- **`EPERM` backoff (`uclamp.rs:1038`):** `15_000 ms` per TID. Periodic read-back every 8 ticks (`982`). Rediscovery every `10_000 ms` (`871`).

---

## 5. Thermal EMA, Staleness & Battery Power (`thermal/monitor.rs`)

- **EMA heating slope (`8-9, 69`):** `SLOPE_EMA_ALPHA = 0.35`, `SLOPE_CLAMP_C_PER_S = 5.0`, `dt` window `50..=60_000 ms`:
  \[
  \dot T_k = 0.35 \cdot \operatorname{clamp}\!\left(\frac{T_k - T_{k-1}}{\Delta t_{\text{ms}}/1000}, -5, +5\right) + 0.65\,\dot T_{k-1}
  \]
- **Lookahead & taper (`528-534`):** $\hat T_d = T_d + L \cdot \max(0, \dot T_d)$ ($L = 4.0\text{ s}$ clamped `[0, 15]`, $M = 3.5^\circ\text{C}$ min `0.5`); $p = \operatorname{clamp}((\hat T_d - (T_{\text{warn},d} - M))/M, 0, 1)$; $\alpha_{\text{taper}} = \operatorname{clamp}(1.0 - 0.65 \max_d p_d, 0.35, 1.0)$. `Unavailable → 0.35`; `Estimated → min(0.75)`.
- **Example (CPU `70.0→73.0°C` in `1.5 s`, warn `78.0°C`):** $\dot T_1 = 0.70^\circ\text{C/s}$, $\hat T = 75.8^\circ\text{C}$, $p_{\text{pred}} = 0.3714$, $\alpha_{\text{taper}} = \mathbf{0.759}$.
- **v3.1.0 Non-Staleness Rule (`11-13, 47-61`):** Sensor marked stale iff unchanged for **`>= 120_000 ms`** AND either CPU-temp swing **`>= 8.0 °C`** or power swing **`>= 3.0 W`**.
- **Whole-Device Battery Power (`100-178`):** $P_{\text{battery}} = V_{\text{battery}} \cdot I_{\text{battery}}$ clamped `[0.0, 45.0] W` (whole-device discharge, **not** SoC TDP; not coupled to KGSL). Sticky `current_is_ua` latches `true` once `|I| > 20_000` (per-sample heuristic threshold `10_000.0`). **Residual bug (`143-149`):** `if is_charging_label && !pct_dropping && curr > 0 { return 0.0; }` returns `0.0 W` on gauges reporting positive `current_now` while discharging under `"Charging"` until `%` drops 1 integer point.

---

## 6. Library-Only Macro Formulas, Scorecard & Perf Lab

- **Preload budget (`macro_orch/preload.rs:14-43`, library-only):** $B = \min(256\text{ MiB}, \lfloor 0.15 \cdot \text{MemAvailable} \rfloor)$ for `MemAvailable >= 1024 MiB`; abort if `< 1024 MiB` or `>= 15%` drop; `4 MiB` batches.
- **BG cgroup reduction (`macro_orch/containment.rs:8-27`, library-only):** $\text{target} = \max(c_{\min}, \lfloor 0.5\,c_{\text{cur}} \rfloor)$ strictly iff `target < cur` (`V1 min=2`, `V2 min=1, max=10_000`).
- **Session Scorecard (`diagnostics/recorder.rs:278-382`):** Pooled `avg_fps`, `p95`, `p99`, `low_1pct_fps`; `avg_watts = mean(>0)`; `fps_per_watt = avg_fps/avg_watts` (`>0.05 W`); `taper_active_pct`, `tdp_conserve_pct`.
- **Perf Lab Welch's $t$ (`analyzer.py:590-598`):** $(\bar x_b - \bar x_a)/\sqrt{s_a^2/n_a + s_b^2/n_b}$; hardcodes `|t|>=2.0`, `|ΔP99|>=0.8 ms`, `|Δ1% low|>=2.0 FPS` (no df/p-value). Perfetto importer (`155`) truncates `int((n-1)*0.99)`.
