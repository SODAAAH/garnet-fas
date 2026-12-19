# Architecture Comparison — Garnet FAS

## Evaluated Strategies

### Strategy 1: Direct Port / Fork of `shadow3aaa/fas-rs`
- **How `fas-rs` works:** Uses `frame-analyzer-ebpf` (`aya` + Rust nightly + eBPF uprobes on `libgui.so` `Surface::queueBuffer` / `BufferQueueProducer::queueBuffer`) and writes directly to `/sys/devices/system/cpu/cpufreq/policy*/scaling_max_freq` & `scaling_min_freq` (and optionally extensions via Lua) to clamp CPU frequencies down when frametimes are ahead of target, or raise them when behind.
- **Pros:** Proven FAS control loop concepts (target FPS margin, rolling frame windows, game list matching).
- **Cons on `garnet` + AZenith + LunarisAOSP:**
  1. `fas-rs` directly overwrites `policy*/scaling_max_freq` and `scaling_min_freq`, which **collides directly** with AZenith (`sys.azenith-profilesettings`) and `libperfmgr` (`powerhint.json`).
  2. `fas-rs` relies on `frame-analyzer-ebpf` (`aya` Rust Nightly + eBPF uprobes), which only measures **buffer submission** (`queueBuffer`), not **actual presentation** (`FrameTimeline` / `SurfaceFlinger --latency`), and fails to start if kernel BTF / `aya` uprobe loading hits an incompatibility on custom GKI kernels (`5.10.272` without `CONFIG_DEBUG_INFO_BTF`).
  3. `fas-rs` lacks GPU (`kgsl-3d0`) bottleneck awareness, thermal-zone/cooling-device awareness for `garnet`, AZenith IPC/telemetry integration, and a typed local IPC for a companion Android app.

### Strategy 2: Pure Custom Rust Engine Built From Scratch
- **Pros:** Zero legacy MediaTek/generic assumptions; clean typed IPC; full resource ownership with AZenith; deterministic state machine.
- **Cons:** Must carefully validate frame timing math, hysteresis, and anti-oscillation instead of inheriting battle-tested frame-window logic blindly.

### Strategy 3: Hybrid Device-Specific Architecture (SELECTED)
- **Design:** Build a dedicated, Rust-stable (`no-nightly`) single daemon (`garnet-fasd`) tailored for Snapdragon 7s Gen 2 (`garnet`) + Adreno 710 + Android 16 + AZenith 5.3:
  1. **Borrow proven FAS principles from `fas-rs`:** Rolling frame-interval buffers, target-FPS budget margin, asymmetric ramp-up / gradual decay, per-game profiles, and strict hysteresis/cooldowns.
  2. **Fix `fas-rs` weaknesses for `garnet`:**
     - **Dual-source Frame Observer:** SurfaceFlinger `--latency <layer>` (verified actual presentation + readiness + `8.333ms` VSync alignment) as guaranteed primary source, plus optional non-CO-RE eBPF uprobe (`ebpf/frame_uprobe.c`) when verified at runtime.
     - **Non-conflicting Control Arbiter:** Use **per-task Uclamp (`sched_setattr`)** + **`top-app` cgroup Uclamp** + **`cpu4/core_ctl/min_cpus`** (zero overlap with AZenith's `scaling_governor`/`scaling_max_freq`!) and optional coordinated **KGSL `devfreq/min_freq`** only when GPU-bound and thermally uncapped (`thermal_pwrlevel == 0`).
     - **Native AZenith Telemetry Consumer:** Read `/data/adb/.config/AZenith/API/*`, `app_status`, and `azenithApplist.json` without duplicating game-detection or thermal daemons.
     - **Typed Unix Domain Socket IPC:** Clean JSON-lines over `/dev/socket/garnet_fas.sock` (or `/data/adb/garnet-fas/run/fas.sock` with peer UID/root verification) for `Garnet FAS Manager` APK.

## Decision Matrix

| Criterion | `fas-rs` Fork | Pure Scratch | Hybrid `garnet-fas` (Selected) |
|---|---|---|---|
| Rust Stable Compatibility | No (Nightly for Aya eBPF) | Yes | **Yes** |
| AZenith Coexistence (Zero Dual Writers) | Poor (fights `cpufreq`) | Good | **Optimal** |
| Actual Presentation vs Submission Awareness | Submission only | Configurable | **Both (SF Presentation + Optional eBPF)** |
| Adreno 710 + WALT + Uclamp Specialization | Generic | Custom | **Tailored for `garnet`** |
| Maintainability & Testability | Medium | High | **High** |
