# Development & Build Guide — Garnet FAS (`v4.2.0` dev)

> **Version note:** Covers the current `v4.2.0` working tree (`versionCode = 420`, unreleased local development build; latest published GitHub release is `v4.1.0`). Documentation index: [docs/README.md](docs/README.md).

## Host Prerequisites

- Rust stable (`rustc`, `cargo`) + `aarch64-linux-android` target
- Android SDK Platform 36 (`android-36`) & Android NDK `27.2.12479018`
- JDK 17+ & Gradle 9.1.0
- Python 3.10+

## `v4.2.0` Release Verification Workflow

### 1. Rust Engine & Static Checks
```powershell
cd engine
cargo fmt --check
cargo check --all-targets
cargo test
cargo build --release --target aarch64-linux-android
```

### 2. Optional Non-CO-RE eBPF Object
```powershell
clang -O2 -g -target bpf -c ebpf\frame_uprobe.c -o ebpf\frame_uprobe.o
```

### 3. Android Manager Unit Tests, UI Tests & Offline Release APK
```powershell
cd android
.\gradlew.bat testDebugUnitTest assembleRelease --no-daemon --offline
```

### 4. Packaging Unit Tests & Release Artifacts
```powershell
cd ..
python -m unittest tools/test_package_release.py
python tools/package_release.py
```

Outputs are generated in `releases/` (gitignored, published via GitHub Releases):
- `GarnetFAS-Manager-v4.2.0.apk`
- `GarnetFAS-KernelSU-v4.2.0.zip`
- `GarnetFAS-Source.zip`
- `manifest-v4.2.0.json`
- `SHA256SUMS-v4.2.0.txt`

`tools/package_release.py` automatically verifies:
- Matching `version` / `versionCode` across `module/module.prop` and `android/app/build.gradle.kts` (`420`).
- Valid ELF `e_machine` headers (`0xB7` AArch64 for `bin/garnet-fasd`, `0xF7` BPF for `ebpf/frame_uprobe.o`).
- Clean source archive hygiene (excludes `.git`, `.agents`, `target`, `build`, `releases`, `backups`, `benchmarks`, `*.log`, `*.patch`, `*.apk`, `*.zip`, `*.pftrace`, `local.properties`).
- Git provenance (`git_head`, `git_dirty`) and SHA-256 checksums.

## Offline Verification vs Physical-Device Validation

- **Host / Offline Verification Proves:** Clean compilation, Rust/Android unit & Robolectric UI tests, synthetic sysfs/journal/GameManager recovery logic, APK manifest/signature integrity, ELF architecture checks, and archive hygiene.
- **Physical-Device Validation Required For:** Real eBPF uprobe attachment/throughput, thermal response, HyperOS `FileProvider` sharing, GameManager behavior, and live gameplay recording qualification on POCO X6 5G (`garnet`).
