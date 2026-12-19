# Kernel & eBPF Audit Report — POCO X6 5G (`garnet`)

**Classification:** PARTIALLY VERIFIED (kernel config & sysfs verified; runtime uprobe attachment `NOT TESTED` until Phase 5 device authorization)

## 1. Kernel & Tracing Configuration (`/proc/config.gz`)

- **Kernel:** `Linux 5.10.272-gki-gdac2fc1bc2d1 #2 SMP PREEMPT aarch64`
- **SELinux:** `Enforcing` (root daemon runs in KernelSU context `u:r:ksu:s0`)

| Feature / Config | Value | Implication |
|---|---|---|
| `CONFIG_BPF` / `CONFIG_BPF_SYSCALL` | `y` | `bpf()` syscall available |
| `CONFIG_BPF_JIT` / `CONFIG_BPF_JIT_ALWAYS_ON` | `y` (`bpf_jit_enable=1`) | Native ARM64 JIT enabled |
| `CONFIG_UPROBES` / `CONFIG_UPROBE_EVENTS` | `y` | Userspace uprobes supported |
| `CONFIG_BPF_EVENTS` / `CONFIG_PERF_EVENTS` | `y` | `perf_event_open` BPF attachment supported |
| `CONFIG_TRACING` / `CONFIG_TRACING_MAP` | `y` | Tracefs `/sys/kernel/tracing` active |
| `CONFIG_DEBUG_INFO_BTF` | **NOT SET** | `/sys/kernel/btf/` does **not** exist |
| `CONFIG_UCLAMP_TASK` / `CONFIG_UCLAMP_TASK_GROUP` | `y` (`20` buckets) | Per-task & cgroup uclamp fully supported |
| `/proc/sys/kernel/unprivileged_bpf_disabled` | `0` | Unprivileged BPF not globally disabled |
| `/sys/fs/bpf` | Mounted (`uprobestats`, `loader`, `map_gpuMem_gpu_mem_total_map`) | Android eBPF infra active |

## 2. Critical Finding: Missing Kernel BTF

Because `CONFIG_DEBUG_INFO_BTF` is unset, CO-RE (`Compile Once - Run Everywhere`) programs that rely on `vmlinux.h` kernel struct relocations cannot resolve kernel type IDs via `/sys/kernel/btf/vmlinux`.

**Engineering Decision:**
1. Any Garnet FAS eBPF uprobe program (`ebpf/frame_uprobe.c`) **must be non-CO-RE** and avoid reading kernel struct internals; it only needs `bpf_ktime_get_ns()`, `bpf_get_current_pid_tgid()`, and `BPF_MAP_TYPE_RINGBUF` (supported in Linux 5.8+, kernel is 5.10.272).
2. Because runtime `perf_event_open` uprobe attachment + SELinux `u:r:ksu:s0` interaction is `NOT TESTED` during the read-only phase, the Garnet FAS engine implements **SurfaceFlinger Frame Latency (`dumpsys SurfaceFlinger --latency`) as the guaranteed primary presentation observer**, with **eBPF Uprobe (`libgui.so`) as an optional acceleration/submission observer** that activates only if runtime self-check passes in Phase 5.
