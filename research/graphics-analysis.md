# Android Graphics & Frame Observation Analysis

**References:** Android Performance Docs, Perfetto FrameTimeline (`docs/data-sources/frametimeline.md`), SurfaceFlinger source conventions.

## 1. Frame Lifecycle Stages (Submission vs Presentation)

1. **Choreographer / App Frame Start:** VSync triggers `doFrame` / game tick.
2. **Rendering & Submission (`eglSwapBuffers` / `vkQueuePresentKHR` / `Surface::queueBuffer`):**
   - App/RenderThread finishes recording GPU commands and queues the buffer to `BufferQueueProducer`.
   - **What it measures:** App CPU/submission cadence. It **cannot** directly prove the GPU finished rendering on time or that SurfaceFlinger presented the frame on its target VSync!
3. **GPU Fence Completion (`frameReadyTime`):**
   - When the acquire fence signals and the GPU finishes rasterizing the frame for Adreno 710.
4. **Actual Presentation (`actualPresentTime` vs `desiredPresentTime`):**
   - SurfaceFlinger hardware composer (`HWC`) latches and displays the buffer on the 120 Hz panel ($8.333\text{ ms}$ VSync period).
   - **Missed deadline:** $\text{actualPresentTime} - \text{desiredPresentTime} > \text{threshold}$, or frame-to-frame delta $\Delta_{\text{present}} > 1.25 \times T_{\text{target}}$.

## 2. Selected Observation Pipeline for Garnet FAS

1. **Primary Live Source (`SurfaceFlinger --latency <active_layer>`):**
   - Queries SurfaceFlinger's 128-frame ring buffer directly for the active game surface (`SurfaceView` / game layer).
   - Provides exact nanoseconds: `refreshPeriod`, `desiredPresentTime`, `actualPresentTime`, `frameReadyTime`.
   - Allows computing true **observed presentation FPS**, **1% low**, **0.1% low**, **P95/P99 frame time**, **jank / missed-deadline count**, and **GPU-fence readiness delay** (`frameReadyTime - previousActualPresentTime`).
   - Polled at 250–333 ms intervals (covers 128 frames = >1s at 120Hz) with ~65 ms binder call duration and <1% CPU overhead.
2. **Optional High-Frequency Supplement (`ebpf/frame_uprobe.c`):**
   - Non-CO-RE eBPF uprobe on `libgui.so` (`BufferQueueProducer::queueBuffer`) streaming timestamps via `BPF_MAP_TYPE_RINGBUF` for sub-frame submission jitter inspection when enabled and verified at runtime.
3. **Benchmark Ground-Truth Source (`perfetto` `android.surfaceflinger.frametimeline`):**
   - Used in Phase 7 controlled benchmarks to cross-check Expected vs Actual Timeline, `PresentType` (`Late` vs `On time`), and `JankType` (`AppDeadlineMissed`, `SurfaceFlingerGpuDeadlineMissed`, etc.).
