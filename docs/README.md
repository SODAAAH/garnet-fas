# Garnet FAS Documentation Index

This index organizes every guide, reference, and historical record in the repository by audience.

> **Version Status:** Latest published GitHub release is **`v4.1.0`** (tag `v4.1.0`). The current working tree targets **`v4.2.0`** (`versionCode = 420`, unreleased local development build).

---

## For Users (POCO X6 5G Owners)

| Document | Version | Status | Purpose |
| :--- | :---: | :---: | :--- |
| [README](../README.md) | `v4.1.0` / `v4.2.0` dev | Current | Project overview, features, compatibility, quick start, and FAQ |
| [Installation & Setup](INSTALLATION.md) | `v4.1.0` / `v4.2.0` dev | Current | Step-by-step KernelSU install, upgrade migration, and safe defaults |
| [Recovery & Uninstall](RECOVERY_AND_UNINSTALL.md) | `v4.1.0` / `v4.2.0` dev | Current | Safe Disable, crash recovery, bootloop guard, and complete uninstall |
| [Known Limitations](KNOWN_LIMITATIONS.md) | `v4.1.0` / `v4.2.0` dev | Current | Honest limits, locked features, and pending real-device checks |
| [Safety Policy](../SAFETY.md) | `v4.2.0` dev | Current | Hard prohibitions, standalone guarantees, and recovery boundaries |
| [Changelog](../CHANGELOG.md) | All | Current | `Unreleased` development notes and published release history |
| [Wireless Debugging](WIRELESS_DEBUGGING.md) | Any | Current | Optional Windows ADB wireless connection steps |

---

## For Developers

| Document | Version | Status | Purpose |
| :--- | :---: | :---: | :--- |
| [Architecture Overview](../ARCHITECTURE.md) | `v4.2.0` dev | Current | Standalone daemon, eBPF observer, IPC, journal, and 5-tab Manager |
| [Development & Build Guide](../DEVELOPMENT.md) | `v4.2.0` dev | Current | Prerequisites, build/test commands, and offline release packaging |
| [Design System](DESIGN_SYSTEM.md) | Current | Current | Colors, typography, spacing, radii, and accessibility tokens |
| [Project Rules](../AGENTS.md) | Current | Current | Repository quality, documentation, changelog, and release rules |
| [v4.2.0 Benchmark Plans](V420_BENCHMARK_PLANS.md) | `v4.2.0` dev | Active Plan | Controlled CPU-bound, GPU-bound, and normal MLBB benchmark plans |
| [v4.1.0 Validation Checklist](STAGE_V410_HUMAN_VALIDATION.md) | `v4.1.0` | Active Checklist | 14-item real-device checklist (`#4–#8` and `#12` still pending) |

---

## For Technical Reviewers & Historical Records

Preserved for engineering traceability, audits, and empirical baselines. Historical documents are **not** current operating instructions.

| Document | Original Version / Date | Status | Purpose |
| :--- | :---: | :---: | :--- |
| [Benchmarks](../BENCHMARKS.md) | `v1.0.0` (2026-12-12) | Historical Data | Preserved empirical A/B/C/D benchmark baselines |
| [Stage 5B Validation Guide](STAGE_5B_HUMAN_VALIDATION.md) | `v4.0.0` (2026-12-23) | Historical | Earlier A/B/C/D human-operated validation guide |
| [v3.2.2 Engine & Telemetry Audit](V322_ENGINE_TELEMETRY_AUDIT.md) | `v3.2.2` (2026-12-20) | Historical Audit | Read-only audit of thermal, `ioprio`, GameManager, DND, and telemetry |
| [v3.2.1 UI Source Verification](V321_UI_SOURCE_VERIFICATION.md) | `v3.2.1` (2026-12-20) | Historical Audit | Manager UI state architecture and contrast verification |
| [Configuration Reference](GARNET_FAS_CONFIGURATION_REFERENCE.md) | `v3.2.0` (2026-12-20) | Historical Reference | Pre-`v4` TOML keys, ranges, and defaults (contains removed fields) |
| [Hardware Interface Reference](GARNET_FAS_HARDWARE_INTERFACE_REFERENCE.md) | `v3.2.0` (2026-12-20) | Historical Reference | Sysfs, procfs, cgroup, syscall, and Android interface inventory |
| [Master Technical Reference](GARNET_FAS_MASTER_TECHNICAL_REFERENCE.md) | `v3.1.2` (2026-12-19) | Historical Reference | Comprehensive pre-`v4` technical architecture baseline |
| [Mathematical & Control Laws](GARNET_FAS_MATH_AND_CONTROL_LAWS.md) | `v3.1.2` (2026-12-19) | Historical Reference | Frame-time, eBPF dedup, PID, OPP, and thermal math from `v3.1.2` |
| [Recovery & Ownership](GARNET_FAS_RECOVERY_AND_OWNERSHIP.md) | `v3.1.2` (2026-12-19) | Historical Reference | Pre-`v4` journal, ownership, and failure-mode analysis |
| [Test Traceability](GARNET_FAS_TEST_TRACEABILITY.md) | `v3.1.2` (2026-12-19) | Historical Reference | `v3.0.4`–`v3.1.2` test matrix (`#37–#48`) and Perf Lab coverage |
| [Implementation Audit](GARNET_FAS_IMPLEMENTATION_AUDIT.md) | `v3.1.2` (2026-12-19) | Historical Audit | Read-only file, security, and release audit at `v3.1.2` |
| [AZenith Integration Archive](../AZENITH_INTEGRATION.md) | `v3.2.0` (2026-12-20) | Archived / Removed | Removed in `v4.0.0`; Garnet FAS is now 100% standalone |
