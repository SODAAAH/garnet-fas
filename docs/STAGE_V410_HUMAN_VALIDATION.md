# GARNET FAS v4.1.0 — Human-Operated Real-Device Validation Checklist

Target device: POCO X6 5G (`garnet`, `23122PCD1G`), Android 16 / SDK 36, KernelSU Next 3.4.2, SELinux Enforcing, `mi_thermald` enabled.

> **Prerequisite:** Do NOT install automatically during automated implementation. Install `GarnetFAS-Manager-v4.1.0.apk` and `GarnetFAS-KernelSU-v4.1.0.zip` only after independent review and backup verification.

## Safety Baseline (Must Stay True Throughout)
- `operating_mode = "monitoring_only"` and `activation_tier = "monitor_only"` preserved across upgrade from v4.0.0.
- `config_schema_version = 5`, `session_recording_mode = "manual_match"`.
- Zero hardware actuation writes (`owned_count = 0`, `applied_uclamp_min = 0`).
- `mi_thermald` running, SELinux `Enforcing`, `Fast_Charging` absent.

## 14-Item Validation Checklist

1. **First Boot After Upgrade (v4.0.0 → v4.1.0)**
   - Confirm exactly one `garnet-fasd` v4.1.0 PID running and Manager reports `4.1.0` (`versionCode 410`).
   - Verify `garnet-fas.toml` migrated cleanly to `config_schema_version = 5` with `session_recording_mode = "manual_match"` and did NOT reset `operating_mode`/`activation_tier`.
2. **Legacy History Preservation**
   - Open Manager **History** tab.
   - Verify all pre-existing v3.2.2/v4.0.0 sessions appear paginated newest-first with badge `Legacy — gameplay not verified`.
3. **Legacy Session Detail Honesty**
   - Open one 20-col legacy session and one 38-col v3.2.2 session.
   - Confirm absent v4.1.0 columns display `Unavailable` (never fabricated `0.0`).
4. **Manual Match Recording — Start & Disclosure**
   - Tap **Start Match Recording** and confirm user-declaration dialog appears.
   - Confirm badge switches to `Recording` and `active_session` increments samples.
5. **Manual Match Recording — Quiet Touch Period**
   - Enter MLBB practice mode, stop touching screen for 60 s while awake & focused.
   - Confirm manual recording does **NOT** pause or discard due to quiet touch.
6. **Manual Match Recording — Lock / Background Pause**
   - Lock the screen for 15 s, unlock, return to MLBB.
   - Confirm recording transitions to `Paused` while locked/away and resumes on return within the 120 s recovery window.
7. **Manual Match Recording — Stop & Persist**
   - Tap **Stop Match Recording**.
   - Confirm new session appears at top of **History** labeled `User-Declared Match`, schema `v4.1.0` (53 columns).
8. **53-Column Telemetry Integrity**
   - Open the newly recorded v4.1.0 session detail screen.
   - Verify all 10 sections render cleanly with gap-aware FPS/CPU temp Canvas timelines.
9. **Single-Session Share Export (No ADB)**
   - Tap **Share ZIP** from Session Detail.
   - Verify Android share sheet opens with `application/zip` via `FileProvider` and ZIP contains `manifest.json`, `telemetry.csv`, `intervals.csv`, `session-summary.json`, `diagnostics.log`, `metadata/schema-info.json`, `metadata/data-quality.json`.
10. **SAF Save All & Standalone Log Export**
    - Tap **Save All** and save to local Downloads via system picker.
    - Tap **Share Log** and verify `garnet_logs_*.zip` opens with valid `manifest.json` + SHA-256 parity.
11. **Opt-In Automatic Active Game Use Disclosure**
    - Select **Auto (Opt-in)** in Recording Mode.
    - Confirm disclosure dialog explains menu browsing cannot be distinguished from live matches and auto sessions are labeled `Active Game Use (Auto-Qualified)` (never `Confirmed Match`).
12. **Auto Qualification — Notification Shade & Lock Gate**
    - In Auto mode, sit in unattended MLBB lobby (expect no auto-recording), pull down Notification Shade and swipe repeatedly (expect `mCurrentFocus` gate prevents false start), then lock screen (expect no lock-triggered false start).
13. **Recording Mode Safety Neutrality**
    - Toggle between `Off`, `Manual`, and `Auto (Opt-in)`.
    - Verify `operating_mode` and `activation_tier` remain `monitoring_only` / `monitor_only` and `owned_count == 0`.
14. **Log Rotation & Storage Guard Readout**
    - Confirm History storage banner reports session count, used MiB / 100 MiB quota, and free MiB without deleting any legacy session.
    - Confirm `garnet-fasd.log` rotates at 2 MiB to `garnet-fasd.log.1` when threshold is crossed.
