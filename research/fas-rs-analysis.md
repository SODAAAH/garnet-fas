# `fas-rs` Technical Analysis & Attribution

**Reference:** `https://github.com/shadow3aaa/fas-rs` and `https://github.com/shadow3aaa/frame-analyzer-ebpf`

## 1. Core Mechanisms Studied

1. **Frame-Aware Paradigm:**
   Instead of reacting solely to CPU utilization (`schedutil`/`walt` load), `fas-rs` computes the delta between observed frame intervals and the target frame period ($T_{\text{target}} = 1 / \text{FPS}_{\text{target}}$, e.g., $8.333\text{ ms}$ at 120 FPS).
2. **eBPF Uprobe Frame Tracking (`frame-analyzer-ebpf`):**
   - Hooks `libgui.so` (`Surface::queueBuffer` / `BufferQueueProducer::queueBuffer`) via `uprobe` + `BPF_MAP_TYPE_RINGBUF`.
   - Filters events by target game PID/TID and emits nanosecond timestamps to userspace.
   - **Limitation identified:** `queueBuffer` measures *app buffer submission*, not *actual display presentation*. Under triple-buffering or SurfaceFlinger composition delays, submission intervals can look smoother or earlier than actual screen presentation. Also requires Rust Nightly (`bpf-linker`) when built via Aya.
3. **Frequency Scaling Loop:**
   - Maintains a target frame buffer and computes capacity adjustments to `scaling_min_freq` / `scaling_max_freq` per policy cluster.
   - **Limitation identified on `garnet`:** Directly writing `cpufreq/policy*/scaling_max_freq` conflicts with AZenith (`sys.azenith-profilesettings`), PowerHAL (`libperfmgr`), and `mi_thermald`.

## 2. Concepts Adopted in `garnet-fas` (Reimplemented Cleanly)

- Target frame-period budget with margin/slack tolerance (`target_period_ns = 1e9 / target_fps`).
- Rolling frame-time window for P95, P99, 1% low, 0.1% low, and missed-deadline ratio rather than reacting to single outliers.
- Asymmetric control: faster response to sustained missed deadlines (`N` consecutive windows), conservative gradual relaxation once frames stabilize.
- Per-package target FPS configuration (`games.toml`).

## 3. Licensing & Attribution

`fas-rs` is open-source (GPL-3.0 / MIT depending on subcrate). `garnet-fas` does **not** copy `fas-rs` source code; it is an independent clean-room Rust implementation informed by `fas-rs` design principles, explicitly documented and attributed here.
