# Garnet FAS Performance Lab (Windows Workstation)

PySide6 + PyQtGraph + NumPy/Pandas desktop analyzer and A/B/C/D benchmark workstation for POCO X6 5G (`garnet`).

## Launch

- Double-click `launch_perf_lab.bat`, or run:
  ```powershell
  .\.venv\Scripts\python.exe -m garnet_perf_lab.main
  ```
- Or launch the built standalone Windows executable `dist\GarnetFAS-PerfLab.exe` (when built with PyInstaller).

## Connection & Safety (USB-C ADB Primary)

- **USB-C ADB is the primary connection:** Connect POCO X6 5G directly to the Windows PC with a USB-C data cable and USB Debugging enabled (`Allow Wireless Fallback` remains unchecked by default).
- Uses **ADB port forwarding** (`adb -s <DEVICE_SERIAL> forward tcp:47621 tcp:47621`) + authenticated `garnet-fasd` JSON-Lines IPC (`adb devices -l` resolves serial dynamically without hardcoding IPs or ports).
- For **Condition A (AZenith Alone)** when `garnet-fasd` is disabled/stopped, select **ADB Read-Only Baseline** to gather passive SurfaceFlinger & sysfs measurements via a persistent ADB shell session at the identical 750 ms deadline cadence without modifying phone state.
- **USB Power & Disconnect Safety:** Battery charging status, `usb_online`, and battery current/temperatures are recorded alongside CPU/GPU metrics so plugged-in runs are never miscompared against unplugged runs. Mid-benchmark cable disconnects immediately mark the active run interrupted and prevent silent fallback to Wireless ADB.
- **Offline Testing:** Click **Load Sample Data** in the toolbar to inspect synthetic offline A/B/C/D benchmark fixtures and run the statistical analyzer without a connected device.
