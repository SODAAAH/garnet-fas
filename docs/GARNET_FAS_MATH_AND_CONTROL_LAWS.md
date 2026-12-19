# GARNET FAS — Mathematical Reference & Control Laws

> Every equation below is transcribed directly from executable source code in `garnet-fas/engine/src/` and `perf-lab/garnet_perf_lab/`. Textbook formulas **not** used by the code are explicitly excluded or contrasted. Worked examples use SM7435 (`garnet`) defaults; assumed inputs are labeled `[assumed]`.

---

## 1. Frame-Time & Statistical Equations (`engine/src/observer/stats.rs`, `surfaceflinger.rs`)

### 1.1 Target Frame Interval, Deadline & Tolerance
- **Source:** `engine/src/observer/stats.rs:139-142` (`compute_frame_metrics`), `surfaceflinger.rs:475-476` (TimeStats).
- **Equations:**
  \[
  T_{\text{target}} = \frac{1000}{\max(1, \text{FPS}_{\text{target}})} \quad [\text{ms}]
  \]
  \[
  T_{\text{deadline}} = T_{\text{target}} \cdot \left(1 + \frac{\text{tol}_{\%}}{100}\right) \quad [\text{ms}]
  \]
  \[
  \Delta_{\text{tol,ns}} = \left\lfloor \max\!\left(1.0,\; T_{\text{deadline}} - T_{\text{target}}\right) \cdot 10^{6} \right\rfloor \quad [\text{ns}]
  \]
- **Config / Default:** `observer.missed_deadline_tolerance_pct = 12.0` (`config.rs:324`).
- **Worked Example (120 FPS):** $T_{\text{target}} = 1000/120 = 8.333\text{ ms}$, $T_{\text{deadline}} = 8.333 \times 1.12 = 9.333\text{ ms}$, $\Delta_{\text{tol,ns}} = 1{,}000{,}000\text{ ns}$ (floored at 1 ms; note at 120 FPS $T_{\text{deadline}}-T_{\text{target}} = 1.000\text{ ms}$).
- **Edge cases:** `target_fps = 0` clamped to `1`. No `is_finite()` check on `missed_tolerance_pct`.

### 1.2 Frame Interval, Idle-Gap Filter & Jank Classification
- **Source:** `stats.rs:151-172`
- **Equations:**
  \[
  \Delta t_i = \frac{t^{\text{actual}}_i - t^{\text{actual}}_{i-1}}{10^{6}} \quad [\text{ms}], \quad \text{kept iff } 0.1 < \Delta t_i \le T_{\text{idle}}
  \]
  - Missed deadline: $\Delta t_i > T_{\text{deadline}}$; `missed_deadline_ratio` $= N_{\text{missed}} / n$ (`stats.rs:295`).
  - Jank event: $\Delta t_i > 1.5 \cdot T_{\text{target}}$ (`stats.rs:170-172`). **Note:** Raw count `jank_events` only — **no `jank_ratio`** is computed in Rust (`analyzer.py:217` computes `jank_rate_per_window` separately in Python).
- **Config / Default:** `observer.idle_gap_threshold_ms = 250.0` (`config.rs:323`). TimeStats hardcodes `<= 250.0` (`surfaceflinger.rs:410`), ignoring config.
- **Worked Example (120 FPS):** Jank threshold = $1.5 \times 8.333 = 12.50\text{ ms}$.

### 1.3 Render-to-Present & Late-Fence Ratio (BLAST-Aware)
- **Source:** `stats.rs:174-186, 202-219`
- **Conditions:** `frame_ready_ns > 1_000_000 && desired_present_ns > 1_000_000`.
- **Equations:**
  \[
  \text{RTP}_i = \frac{t^{\text{actual}}_i - t^{\text{ready}}_i}{10^6} \quad (\text{kept if } t^{\text{actual}}_i \ge t^{\text{ready}}_i \text{ and } \text{RTP}_i \le T_{\text{idle}})
  \]
  \[
  o_i = t^{\text{ready}}_i - t^{\text{desired}}_i, \quad b = o_{\lfloor \operatorname{round}((m-1)\cdot 0.15) \rfloor}^{\text{sorted}}, \quad r_{\text{late}} = \frac{|\{i : o_i - b > \Delta_{\text{tol,ns}}\}|}{m}
  \]
- **Rationale:** Subtracting the P15 offset baseline $b$ cancels constant multi-buffered BLAST pipeline offsets (e.g., constant +25 ms) so only *relative* queueing spikes trigger `late_fence_ratio`.

### 1.4 Mean, FPS, Variance, Percentiles & Lows
- **Source:** `stats.rs:221-276, 316-337` (window `observer.frame_window_size = 120`, fast window `FAST_CONTROL_WINDOW = 28`, recent slice max `90`).
- **Equations:**
  \[
  \mu = \frac{1}{n}\sum_{i=1}^{n} \Delta t_i, \qquad \text{FPS}_{\text{avg}} = \frac{1000}{\mu}, \qquad \text{FPS}_{\text{cur}} = \frac{1000}{\frac{1}{k}\sum_{i=n-k+1}^{n} \Delta t_i}\;(k=\min(n,6))
  \]
  \[
  \sigma^2 = \frac{1}{n}\sum_{i=1}^{n} (\Delta t_i - \mu)^2 \quad (\text{population variance; \textbf{no} std\_dev computed})
  \]
  \[
  P_p = s\!\left[\min\!\left(n-1,\;\operatorname{round}((n-1)p)\right)\right] \quad \text{for } p \in \{0.50, 0.95, 0.99\} \quad (\text{\textbf{no} } P_{90})
  \]
  \[
  \text{Low}_{f} = \frac{1000}{\frac{1}{c}\sum_{j=n-c}^{n-1} s[j]}, \quad c = \min\!\left(n,\;\max\!\left(1,\;\lceil n\cdot f\rceil\right)\right), \quad f \in \{0.01, 0.001\}
  \]
- **Edge cases:** For $n < 100$, $c = 1$ for both 1% and 0.1% lows (identical `1000 / max(dt)`). TimeStats (`surfaceflinger.rs:494`) explicitly aliases `low_0_1pct_fps = low_1pct_fps`. `samples.len() == 1` returns `confidence = Measured` with zeroed stats (`stats.rs:128-132`). No EMA smoothing is applied to frame stats.

### 1.5 Dynamic FPS Target Ladder
- **Source:** `stats.rs:4, 38-107`
- **Ladder steps:** `[30, 45, 60, 90, 120]` (`TARGET_LADDER_STEPS`).
- **Effective base:** $\text{FPS}_{\text{base}} = \max(30, \text{configured\_target})$; if `display_refresh_valid && display_refresh_hz > 0`, capped to $\min(\text{FPS}_{\text{base}}, \max(30, \operatorname{round}(\text{refresh\_hz})))$.
- **Lock condition** (first `cap < effective_base` matching all three):
  \[
  \left|P_{50} - \frac{1000}{\text{cap}}\right| \le 1.2\text{ ms} \quad \land \quad \sigma^2 \le 1.8\text{ ms}^2 \quad \land \quad \text{duration} \ge 2500\text{ ms}
  \]
- **Instant 1-tick unlock condition:**
  \[
  \text{cap} \ge \text{FPS}_{\text{base}} \quad \lor \quad P_{50} < \frac{1000}{\text{cap}} \cdot 0.82 \quad \lor \quad \sigma^2 > 4.0\text{ ms}^2
  \]
- **Example (`effective_base = 120`, game capped at 60 FPS `[assumed]`):** Target `60` gives $16.667\text{ ms}$. If $P_{50} \in [15.467, 17.867]\text{ ms}$ and $\sigma^2 \le 1.8$ for `2500 ms`, locks at `60` (`cap_locked = true`). Unlocks immediately if $P_{50} < 13.667\text{ ms}$ or $\sigma^2 > 4.0$.
- **Edge case:** `NaN` in `p50` or `variance` evaluates `<`/`>` as `false`, preventing unlock (`stats.rs:71`).

### 1.6 Observer Confidence, Truth-Gated eBPF Watchdog & Static Session
- `stats.rs`: Binary only (`Unavailable` when `< 1` valid interval, else `Measured`).
- `surfaceflinger.rs:164-186`: `static_session = (now - first_check >= 2000 ms) && (arrivals_in_2000ms < 3)`.
- **v3.0.5 `EbpfWatchdog::check_corroborated_fallback` (`ebpf_uprobe.rs:17-19, 642-670`):**
  \[
  \text{sf\_active} = (\text{sf\_observed\_fps} \ge 15.0) \;\lor\; (\text{sf\_new\_frames} \ge 8)
  \]
  Trips when `active_since_ms > 0`, `sf_active == true`, and `now_ms - corroborated_zero_since_ms >= 2500 ms` (resets `corroborated_zero_since_ms = 0` when `!sf_active` or `last_event_ms >= now_ms`; `reset_grace` resets `active_since_ms = now_ms` on late subprocess PID spawn while keeping `events_seen`). Note: `has_proven_events()` is **not** read by `check_corroborated_fallback`, and `NaN` FPS evaluates `false`.

---

## 2. Bottleneck Classification Thresholds (`engine/src/controller/classifier.rs:28-141`)

- Sensitivity clamp: $s = \operatorname{clamp}(\text{sensitivity}, 0.1, 1.0)$.
- Adaptive stress thresholds (`classifier.rs:94-95`):
  \[
  r_{\text{miss,thr}} = 0.08 - 0.05\,s \in [0.030, 0.075]
  \]
  \[
  T_{P95,\text{lim}} = T_{\text{target}} \cdot (1.28 - 0.14\,s) \in [1.140, 1.266]\cdot T_{\text{target}}
  \]
- **Worked Examples:**

| Profile | $s$ | $r_{\text{miss,thr}}$ | $T_{P95,\text{lim}}$ @ 120 FPS ($8.333\text{ ms}$) |
|---|---|---|---|
| `balanced` | `0.45` | `5.75%` | `10.14 ms` (`1.217×`) |
| `gaming` / `custom` | `0.70` | `4.50%` | `9.85 ms` (`1.182×`) |
| `competitive` | `0.88` | `3.60%` | `9.64 ms` (`1.157×`) |

- **GPU-near-cap (`classifier.rs:156-158`):** `max_freq_hz > 0 && cur_freq_hz >= (max_freq_hz * 90 / 100) && util_pct >= 62.0`.
- **Saturation flags:** `big >= 72.0 || total >= 75.0 || max_big >= single_core_sat_pct (88.0)`; `little >= 82.0` (flag only); `gpu >= 76.0 || gpu_near_cap`.
- **Fallback GPU late-fence heuristic (`classifier.rs:122-127`):** `gpu.available && late_fence_ratio >= 0.25 && gpu.util_pct >= 58.0 && max_big < 65.0 → GpuBound`.

---

## 3. ADPF PID Controller & Heuristics (`engine/src/controller/state_machine.rs`)

> **Important correction vs typical textbook PID:** `AdpfPidController` **does** have a Derivative term `D`, does **not** divide/multiply by $\Delta t$ (gains assume fixed tick cadence), uses asymmetric gain switching across $e_k = 0$, and adds a separate 2-tick-gated nonlinear `jank_surge`.

### 3.1 Exact `AdpfPidController` Control Law (`state_machine.rs:51-130`)
Input frame time `frame_ms` (`state_machine.rs:540-546`): `fast_p95` if `fast_sample_count > 0 && fast_p95 > 0`, else `avg_frame_time_ms` if `> 0`, else $T_{\text{target}}$ (note: differs from `classifier.rs:103-107`, which falls back to `p95_frame_time_ms`!).

1. **Normalized error with deadband (`61, 66-71`):**
   \[
   d_k = \text{frame\_ms} - \max(1.0, T_{\text{target}})
   \]
   \[
   e_k = \begin{cases} 0 & |d_k| \le 0.35\text{ ms} \\ \dfrac{d_k}{\max(1.0, T_{\text{target}})} & |d_k| > 0.35\text{ ms} \end{cases}
   \]
2. **Asymmetric gains (`74-81`):**
   With $s = \operatorname{clamp}(\text{sensitivity}, 0.1, 1.0)$:
   - Base: $K_{p0} = 340s$, $K_{i0} = 140s$, $K_{d0} = 90s$.
   - Attack ($e_k > 0$): $(K_p, K_i, K_d) = (K_{p0}, K_{i0}, K_{d0})$.
   - Decay / deadband ($e_k \le 0$): $(K_p, K_i, K_d) = \left(\dfrac{K_{p0}}{3.5},\; \dfrac{K_{i0}}{4.0},\; \dfrac{K_{d0}}{3.0}\right)$.
   - At `gaming` ($s = 0.70$): attack $(238.0, 98.0, 63.0)$, decay $(68.0, 24.5, 21.0)$.
3. **Unfiltered derivative (`83-84`):**
   \[
   \Delta e_k = e_k - e_{k-1}, \qquad D_k = K_d \cdot \Delta e_k
   \]
4. **Integral & conditional anti-windup (`87-98`):**
   - If $e_k = 0 \land \text{good\_streak} \ge \text{recover\_windows}$:
     \[
     I_k = 0.90\,I_{k-1}, \quad \text{then if } I_k < 24.0 \Rightarrow I_k = 0
     \]
   - Else let $\text{at\_ceiling} = (\text{max\_u} > 0 \land u_{k-1}^{\text{snap}} \ge \text{max\_u})$, $\Delta I = K_i e_k$:
     \[
     I_k = \begin{cases} I_{k-1} & \Delta I > 0 \land (\text{at\_ceiling} \lor \text{gpu\_bound}) \\ \operatorname{clamp}(I_{k-1} + \Delta I,\; 0,\; \text{max\_u}) & \text{otherwise} \end{cases}
     \]
5. **Jank Surge (`101-114`):** — *verifies v2.0.0 values (`+180×s`, cap `240`, decay `0.85`), plus 2-tick streak gate*:
   \[
   \text{severe} = \left(r_{\text{miss,fast}} \ge 2.5\,r_{\text{miss,thr}}\right) \;\lor\; \left(P_{99,\text{fast}} \ge 1.35\,T_{\text{target}}\right)
   \]
   - If `severe`: `streak += 1`; if `streak >= 2`: $J_k = \min(240.0,\; J_{k-1} + 180.0\,s)$. *(Not gated on `!gpu_bound`!)*
   - Else: `streak = 0`; $J_k = 0.85\,J_{k-1}$; if $J_k < 12.0 \Rightarrow J_k = 0$.
6. **Raw output, saturation, OPP snap & derived tier (`116-129`):**
   \[
   u_{\text{raw}} = \operatorname{round}\!\left(\operatorname{clamp}\!\left(I_k + K_p e_k + D_k + J_k,\; 0,\; \text{max\_u}\right)\right)
   \]
   \[
   u_k = \text{snap\_to\_opp}(u_{\text{raw}}, u_{k-1}^{\text{snap}}, \text{max\_u})
   \]
   \[
   \text{tier}_k = \begin{cases} 0 & u_k = 0 \\ \operatorname{clamp}\!\left(\left\lceil \dfrac{u_k}{\max(1, \text{max\_u\_tier})} \cdot 4 \right\rceil,\; 1,\; 4\right) & u_k > 0 \end{cases}
   \]

**Worked Example (`gaming`, $s=0.70$, 120 FPS, `max_u=640`, $I_0=0, e_0=0, J_0=0, u_0=0$ `[assumed]`):**
- Tick 1: `frame_ms = 10.0 ms`, `fast_p99 = 12.0 ms`, `fast_missed = 0.12` (severe: $0.12 \ge 2.5 \times 0.045 = 0.1125$).
  - $d_1 = 10.0 - 8.333 = 1.667\text{ ms} > 0.35 \Rightarrow e_1 = 1.667/8.333 = 0.200$.
  - Attack gains $(238.0, 98.0, 63.0)$: $P = 47.6$, $I = 19.6$, $D = 63 \times 0.200 = 12.6$.
  - `streak = 1 < 2` $\Rightarrow J_1 = 0$.
  - $u_{\text{raw}} = \operatorname{round}(79.8) = 80$.
  - `snap_to_opp(80, 0, 640)`: `80 > 0` snaps up to SM7435 `big_migration_floor = 368`!
- Tick 2 (same load `[assumed]`): $e_2 = 0.200$, $\Delta e_2 = 0 \Rightarrow D = 0$, $I_2 = 39.2$, $P = 47.6$, `streak = 2` $\Rightarrow J_2 = 180 \times 0.70 = 126.0$. $u_{\text{raw}} = \operatorname{round}(212.8) = 213$ → still snaps to `368`.

### 3.2 Legacy `DiscreteTiers` (`state_machine.rs:632-747`)
- Cooldown: `now_ms - last_step_ms >= tuning.cooldown_ms`.
- Severe drop threshold here is **`1.6 × budget_ms`** (`700`, vs `1.35×` in `AdpfPid`!).
- Steps `uclamp_tier` (`0..=4`) by `+2` (if severe & taper `>= 0.70` & `Measured`) or `+1`, or `-1` on `Stable`.
- Requested uclamp: `(max_uclamp * uclamp_tier) / 4`; applied: `round(requested * taper).clamp(1, 1024)`.

### 3.3 Anti-Bounce Placement Hold (`state_machine.rs:577-589, 864-879`)
- Default `placement_hold_ms = 8000` (setter clamps `[1000, 30_000]`), `enable_anti_bounce_hold = true`.
- Triggers when previous boost drops to `0` (`!eco_active && !cap_locked`), holds Tier 1 only at `migration_floor`, forces `tier2_uclamp_cap = Some(0)`, `tier3_uclamp_cap = Some(0)`, `big_min_cpus = 2`.

### 3.4 Big-Cluster Floor & TDP Conservation (`state_machine.rs:493-501, 597-613, 852-896`)
- `cadence_cap = if cap_locked || tuning.target_fps <= 60 { 384 } else { max_uclamp_min }`; `cadence_big_cap = min(3, max_big)` under same check (bug: checks static `tuning.target_fps`, not `effective_target`).
- `eco_cap_factor = if eco_active || lite_mode { 0.5 } else { 1.0 }`.
- `effective_max_uclamp = round(min(tuning.max_uclamp_min, cadence_cap) * eco_cap_factor * thermal_taper_scale).clamp(0, 1024)`.
- Multi-core stall (`AdpfPid`): `ratio = snapped / max_uclamp` → `>= 0.78 ⇒ 4`, `>= 0.45 ⇒ 3`, else `2` (clamped `[2, cadence_big_cap]`).
- `single_core_stall`: `big_min_cpus = 2`, `tier3_cap = max(0, big_migration_floor - 16)`.
- `gpu_tdp_conserve` (`GpuBound && !single_core_saturated`): Tier 1 capped to `min(big_migration_floor, effective_max_uclamp)`, Tier 2/3 capped `0`, `big_min_cpus = 2`.

---

## 4. CPU OPP Calibration & Thread Uclamp Weighting (`cpu/core_ctl.rs`, `cpu/uclamp.rs`)

### 4.1 `SiliconOppCalibration` (`core_ctl.rs:68-163`)
Verifies v2.0.0 constants **still active in v3.0.3**:
- Defaults when unverified: `little_capacity = 448`, `big_capacity = max(1024, little_capacity)`.
- **Big migration floor:**
  \[
  u_{\text{mig}} = \operatorname{clamp}\!\left(\lceil c_{\text{little}} \cdot 0.82 \rceil,\; 256,\; 512\right)
  \]
  SM7435 (`c_little = 448`): $\lceil 448 \times 0.82 \rceil = \lceil 367.36 \rceil = \mathbf{368}$.
- **OPP normalization:** for each frequency $f \in F_{\text{big}}$ (fallback 13 A78 OPPs `691.2–2400 MHz`):
  \[
  c(f) = \operatorname{round}\!\left(\frac{f}{f_{\max}} \cdot c_{\text{big}}\right), \quad \text{kept iff } u_{\text{mig}} \le c(f) \le c_{\text{big}}
  \]
  deduplicated & sorted ascending. (Example: `691.2 MHz → 295` dropped; `940.8 MHz → 401` `[assumed]` kept; `2400 MHz → 1024` kept.)
- **OPP snap with `±24` hysteresis (`core_ctl.rs:147-163`):**
  - If `raw == 0 || max_cap == 0` → `0`.
  - `target = min(raw, min(max_cap, c_big))`.
  - If `last_snapped > 0 && |target - last_snapped| <= 24` → hold `min(last_snapped, ceiling)`.
  - Else first step `s >= target`, else `ceiling`.

### 4.2 Per-Thread Uclamp Weighting (`uclamp.rs:878-892` — v3.0.5)
\[
u_{\text{tid}} = \begin{cases} 0 & u_{\text{plan}} = 0 \\ \min\!\left(\text{tier\_cap},\; \operatorname{clamp}\!\left(\operatorname{round}\!\left(\min(u_{\text{plan}}, 1024) \cdot w_{\text{tier}}\right),\; 1,\; 1024\right)\right) & u_{\text{plan}} > 0 \end{cases}
\]
Default weights: Tier 1 = `1.00`, Tier 2 = `0.75`, Tier 3 = `0.40` (each clamped `[0.1, 1.0]`).

### 4.3 `HotTidTracker` CPU Utilization (`uclamp.rs:231-232`)
\[
\text{cpu}_{\%} = \frac{\Delta\text{ticks} \cdot 10.0}{\Delta t_{\text{ms}}} \cdot 100.0 \quad (\text{assumes } \text{USER\_HZ}=100 \text{ i.e. } 10\text{ ms/tick})
\]
Cadence `>= 4000 ms`; Tier 1 `>= 12.0%` (2 windows), Tier 2 `>= 7.0%` (2 windows).

### 4.4 `SelfCpuSampler` (`diagnostics/hardware_audit.rs:113`)
Same hardcoded `USER_HZ = 100` assumption, clamped `[0.0, 800.0]` (assumes 8 cores).

---

## 5. Thermal Prediction, Taper & Battery Power (`engine/src/thermal/monitor.rs`)

### 5.1 Four-Domain EMA Heating Slope & Lookahead (`monitor.rs:8-9, 41-55, 381-415`)
Verifies v2.0.0 constants **still active in v3.0.3**: `SLOPE_EMA_ALPHA = 0.35`, `SLOPE_CLAMP_C_PER_S = 5.0`, `thermal_lookahead_s = 4.0`, `taper_margin_c = 3.5`.

- **Per-domain EMA slope** (updated iff `50 <= dt_ms <= 60_000`; reset to `0.0` if `dt_ms > 60_000`; unchanged if `dt_ms < 50`):
  \[
  r_{\text{raw}} = \operatorname{clamp}\!\left(\frac{T_k - T_{k-1}}{\Delta t_{\text{ms}} / 1000},\; -5.0,\; +5.0\right)
  \]
  \[
  \dot T_k = 0.35\,r_{\text{raw}} + 0.65\,\dot T_{k-1} \quad [^\circ\text{C/s}]
  \]
- **Lookahead prediction** ($L = \operatorname{clamp}(\text{lookahead\_s}, 0, 15)$, $M = \max(0.5, \text{taper\_margin\_c})$):
  \[
  \hat T_d(t+L) = T_d(t) + L \cdot \max(0,\; \dot T_d(t))
  \]
- **Normalized thermal pressure & taper scale:**
  \[
  p_{\text{actual},d} = \operatorname{clamp}\!\left(\frac{T_d - (T_{\text{warn},d} - M)}{M},\; 0,\; 1\right), \qquad p_{\text{pred},d} = \operatorname{clamp}\!\left(\frac{\hat T_d - (T_{\text{warn},d} - M)}{M},\; 0,\; 1\right)
  \]
  \[
  \text{predictive\_taper\_active} = \left(\max_d p_{\text{pred},d} > \max_d p_{\text{actual},d} + 0.01\right) \land \left(\max_d p_{\text{pred},d} > 0\right)
  \]
  \[
  \alpha_{\text{taper}} = \operatorname{clamp}\!\left(1.0 - 0.65 \cdot \max_d p_{\text{pred},d},\; 0.35,\; 1.0\right)
  \]
- **Confidence overrides (`408-415`):** `Unavailable ⇒ 0.35`; `Estimated ⇒ min(α_taper, 0.75)`.

**Worked Example (CPU `70.0 → 73.0 °C` in `1.5 s`, warn `78.0 °C`, $M=3.5, L=4.0$):**
- $r_{\text{raw}} = (73 - 70)/1.5 = +2.0^\circ\text{C/s}$; from $\dot T_0 = 0$: $\dot T_1 = 0.35 \times 2.0 = 0.70^\circ\text{C/s}$.
- $\hat T = 73.0 + 4.0 \times 0.70 = 75.8^\circ\text{C}$.
- Start of taper band: $78.0 - 3.5 = 74.5^\circ\text{C}$.
- $p_{\text{actual}} = \operatorname{clamp}((73.0 - 74.5)/3.5, 0, 1) = 0.0$.
- $p_{\text{pred}} = \operatorname{clamp}((75.8 - 74.5)/3.5, 0, 1) = 0.3714$.
- $\alpha_{\text{taper}} = 1.0 - 0.65 \times 0.3714 = \mathbf{0.759}$, `predictive_taper_active = true`, stage = `PredictiveSoftTaper` (before actual `78.0 °C` warning!).

### 5.2 Whole-Device Battery Power (`monitor.rs:67-104`)
\[
P_{\text{battery}} = V_{\text{battery}} \cdot I_{\text{battery}} \quad [\text{W}]
\]
- Returns `0.0` if status contains `"charging"` (and not `"discharging"`) or `"full"`, or missing/zero current, or `volt <= 0`, or result outside `[0.0, 45.0] W` / non-finite.
- Sign: `unsigned_abs()` on both voltage and current.
- Unit heuristic: `|V| > 100_000 → /1e6` (µV), `> 100 → /1e3` (mV), else V; **`|I| > 10_000 → /1e6` (µA), else `/1e3` (mA)** *(bug: `< 10 mA` reported in µA is inflated 1000×!)*.
- **Distinction:** $P_{\text{battery}}$ measures **whole-device discharge** (display, modem, PMIC losses, RAM, SoC), **not** SM7435 CPU/GPU package TDP. **No battery-wattage feedback loop exists** in `kgsl.rs` or `state_machine.rs`.

---

## 6. Macro Orchestration, Session Scorecard & Perf Lab Equations

### 6.1 Advisory Preload Budget (`macro_orch/preload.rs:14-43`) — *library-only, no live caller*
- Minimum memory gate: `MemAvailable >= 1024 MiB`.
- Budget (integer floor):
  \[
  B = \min\!\left(256\text{ MiB},\; \left\lfloor \frac{\text{MemAvailable}_{\text{MiB}} \cdot 1024^2 \cdot 15}{100} \right\rfloor\right)
  \]
- Abort check (`should_abort_preload`): `cur < 1024 MiB` OR `start == 0` OR $\left\lfloor \frac{(\text{start} - \text{cur}) \cdot 100}{\text{start}} \right\rfloor \ge 15$ (14.9% drop does **not** abort).
- Batch size: `4 MiB` (`PRELOAD_BATCH_BYTES`).
- **Worked Example (`MemAvailable = 2048 MiB` `[assumed]`):** $0.15 \times 2048 = 307.2\text{ MiB} > 256\text{ MiB} \Rightarrow B = 256\text{ MiB}$ (64 batches). At `1200 MiB`: $B = 180\text{ MiB}$ (45 batches).

### 6.2 Background Cgroup Proportional Reduction (`macro_orch/containment.rs:8-27`) — *library-only*
- `V1` (`cpu.shares`): $c_{\min} = 2$. `V2` (`cpu.weight`): $c_{\min} = 1$, input capped at `10_000`.
- \[
  \text{target} = \max\!\left(c_{\min},\; \left\lfloor \frac{50 \cdot c_{\text{cur}}}{100} \right\rfloor\right), \quad \text{applied strictly iff } \text{target} < c_{\text{cur}}
  \]
- **Example:** V1 `1024 → 512`; V1 `2 → None` (skip); V2 `100 → 50`; V2 `1 → None` (skip). Does **not** guarantee Cortex-A55 placement.

### 6.3 Session Scorecard (`diagnostics/recorder.rs:278-327, 356-382`)
No weighted composite "efficiency score" exists; emits raw metrics + ratios:
- Run-wide `avg_fps`, `p95_ms`, `p99_ms`, `low_1pct_fps` from pooled `_intervals.csv` (`0.1 < v <= 250.0`, if `>= 2` values; else mean of per-tick rolling values).
- `avg_watts = mean(battery_watts > 0.0)` (else `0.0`).
- `fps_per_watt = avg_fps / avg_watts` if `avg_watts > 0.05`, else `0.0`.
- `taper_active_pct = 100.0 * count(taper < 0.99 || predictive_taper) / max(1, samples)`.
- `tdp_conserve_pct = 100.0 * count(tdp_conservation_active) / max(1, samples)`.

### 6.4 Perf Lab Statistical Analyzer (`perf-lab/garnet_perf_lab/analyzer.py:186-225, 402-598`)
- Run-wide pooling uses exact same `avg_fps`, `ddof=0` variance, rounded-index `P50/P95/P99`, ceiling-count `1%/0.1%` lows, `budget * 1.12` missed%, `jank_rate_per_window = count(x > 1.5*budget) / max(1.0, n/120.0)`.
- Across runs: unweighted mean, sample SD (`ddof=1`).
- **Welch's $t$ (`analyzer.py:590-598`):**
  \[
  t = \frac{\bar x_b - \bar x_a}{\sqrt{s_a^2 / n_a + s_b^2 / n_b}} \quad (0.0 \text{ if denom} \le 10^{-9})
  \]
  *(No degrees-of-freedom or p-value computed; verdict hardcodes `|t| >= 2.0`, `|ΔP99| >= 0.8 ms`, `|Δ1% low| >= 2.0 FPS` — under-conservative at $N=2$ where $df=2, t_{0.975}=4.303$!)*
- Perfetto importer (`perfetto_importer.py:155`): uses **truncating** `int((n-1)*0.99)` rather than `round((n-1)*0.99)`.
