# Graphics & Frame Observation Audit — POCO X6 5G (`garnet`)

**Classification:** VERIFIED

## 1. Display & Refresh Modes

- **Resolution:** `1220 x 2712` (`442.685 x 447.303 dpi`, density `480`)
- **Supported Modes (`DisplayDeviceInfo`):**
  - Mode 1: `60.000004 Hz` (`16.6667 ms`)
  - Mode 3: `90.0 Hz` (`11.1111 ms`)
  - Mode 2: `120.00001 Hz` (`8.3333 ms`)
- **Active SurfaceFlinger Mode:** `120.00001 Hz` (`vsyncRate=120.00001`, `appVsyncOffsetNanos=7333333`, `presentationDeadlineNanos=13333333`)
- **Adaptive Refresh Rate (ARR):** `hasArrSupport = false` (discrete 60/90/120 Hz mode switching)

## 2. Target Game Rendering Path (`com.mobile.legends`)

- **Package:** `com.mobile.legends` (`versionName=2.2.25.12357`, `arm64-v8a`)
- **AZenith Configuration:** `"renderer": "skiavkthreaded"` in `/data/adb/.config/AZenith/gamelist/azenithApplist.json`
- **System Libraries & Verified Exported Symbols:**
  - `/system/lib64/libgui.so`:
    - `_ZN7android7Surface11queueBufferERKNS_2spINS_13GraphicBufferEEERKNS1_INS_5FenceEEEPNS_24SurfaceQueueBufferOutputE` (app frame submission)
    - `_ZN7android19BufferQueueProducer11queueBufferEiRKNS_22IGraphicBufferProducer16QueueBufferInputEPNS1_17QueueBufferOutputE` (offset `0xe3e04`, size `5104`)
  - `/system/lib64/libvulkan.so`: `vkQueuePresentKHR`
  - `/system/lib64/libEGL.so`: `eglSwapBuffers`, `eglSwapBuffersWithDamageKHR`

## 3. Frame Observation Sources Evaluated

| Source | What It Measures | Latency / Overhead | Status |
|---|---|---|---|
| `dumpsys SurfaceFlinger --latency <layer>` | Refresh period + last 128 frames (`desiredPresentTime`, `actualPresentTime`, `frameReadyTime` in ns) — **actual presentation & deadline misses** | Measured ~64.7 ms per call; at 4 Hz (250 ms) covers 128 frames (>1 s at 120 FPS) with <1% single-core overhead | VERIFIED |
| `perfetto` (`android.surfaceflinger.frametimeline`) | Full `Expected` vs `Actual` FrameTimeline, `PresentType`, `JankType` | Heavy trace stream; ideal for **controlled benchmark runs** rather than 24/7 daemon | VERIFIED |
| eBPF Uprobe (`libgui.so` `queueBuffer` / `vkQueuePresentKHR`) | **Frame submission** timestamp per thread/PID via BPF ringbuf | Ultra-low (<0.1% CPU); requires runtime test on 5.10.272 without BTF | NOT TESTED (Phase 5) |
| AZenith `API/gameinfo` & `app_status` | Active game package/PID/UID, screen state, display refresh rate | ~0% overhead (file watch / fast poll) | VERIFIED |
