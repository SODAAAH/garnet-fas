# Development & Build Guide — Garnet FAS (`v3.2.0`)

## Host Prerequisites (Verified on Windows 10 Pro)

- Rust stable (`rustc`, `cargo`) + `aarch64-linux-android` target (`rustup target add aarch64-linux-android`)
- Android SDK Platform 36 (`android-36`) & Android NDK `27.2.12479018`
- JDK 17+ (verified with Eclipse Adoptium JDK 25) & Gradle 9.1.0
- Python 3.10+ with `Pillow` (for icon resource processing and release packaging)

## `v3.2.0` Release Verification Workflow

### 1. Rust Engine & Static Checks
```powershell
cd engine
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release --target aarch64-linux-android
```

### 2. Optional Non-CO-RE eBPF Object
```powershell
clang -O2 -g -target bpf -c ebpf\frame_uprobe.c -o ebpf\frame_uprobe.o
```

### 3. Perf Lab Backward Compatibility
```powershell
cd perf-lab
.\.venv\Scripts\python.exe -m pytest -v tests/test_perf_lab.py
```

### 4. Android Manager APK (Offline Release Build)
```powershell
cd android
.\gradlew.bat clean assembleRelease --no-daemon --offline
```

### 5. Package Release Artifacts
```powershell
python tools\package_release.py
```

### 6. Additional Offline Verification Checks
- **`apkanalyzer` APK Inspection:** Verify `package="com.garnet.fas.manager"`, `versionCode="320"`, `versionName="3.2.0"`, `FasQuickTileService` with `BIND_QUICK_SETTINGS_TILE` and `ACTION_QS_TILE`, and **no** `ACTIVE_TILE` metadata.
- **Shell Script & Line-Ending Checks:** Validate LF-only line endings, shebangs, zero `system/app` references, and supervisor invariants across all 5 module scripts.
- **Supervisor Simulation Tests:** Test intentional exit, unexpected crash + recovery, failed recovery (`ErrorSafeMode`), stale `intentional_stop` clearing, and 5-crash/5-minute crash-loop halt.
- **Prohibited-Write Audit:** Verify zero executable writes to `scaling_max_freq`, thermal zones, cooling devices, `SIGSTOP`, `vm.drop_caches`, `iostats`, `wm size`, `setenforce 0`, or governor `performance` locks.
- **Archive & SHA-256 Audit:** Verify `0` `system/` entries in the KernelSU ZIP, `0` `.agents/`, `0` `android/local.properties`, `0` `*.pftrace`, and `0` third-party `.zip`/`.apk` archives (including `AZenith-*.zip`) in `GarnetFAS-Source.zip`, and compute fresh SHA-256 hashes.

## Offline Verification vs Physical-Device Validation

- **Offline Verification Proves:** Clean compilation, unit/integration test logic, synthetic sysfs & journal recovery behavior, APK manifest correctness, archive hygiene, and static prohibited-write safety.
- **Physical-Device Validation Required For:** Real KGSL OPP behavior, WALT tunable effects, Linux `5.10` eBPF uprobe attachment/ringbuf throughput, real thermal response, actual charging/power behavior, ROM-specific ANGLE/GameManager/HWUI behavior, and crash recovery on the target POCO X6 5G (`garnet`). Offline builds do **not** prove physical hardware compatibility.

## USB-C ADB Guide (Primary Connection)

1. Connect POCO X6 5G directly to the Windows PC using a USB-C data cable.
2. Enable **Settings > Developer options > USB debugging** and authorize the RSA prompt on the phone.
3. Verify USB transport with `adb devices -l` (expect hardware serial without `._adb-tls-connect._tcp` and `model:23122PCD1G device:garnet`).
4. Keep the same USB port, cable, and charging power condition across all A/B/C/D benchmark runs.

## Optional Wireless Debugging Fallback

Only when USB-C is unavailable:
1. Enable **Settings > Developer options > Wireless debugging** on POCO X6 5G.
2. Pair once: `adb pair <phone_ip>:<pairing_port> <6_digit_code>`.
3. Connect: `adb connect <phone_ip>:<connect_port>`, then explicitly pass `--allow-wireless` (or check **Allow Wireless Fallback** in Perf Lab). Never switch transports mid-benchmark.
