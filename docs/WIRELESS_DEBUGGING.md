# Wireless Debugging & ADB Guide

## Connecting from Windows

1. On the phone, enable **Settings → Developer options → Wireless debugging**.
2. Tap **Pair device with pairing code** (first time only) and run:
   ```powershell
   adb pair <PHONE_IP>:<PAIRING_PORT> <6_DIGIT_CODE>
   ```
3. Connect to the main Wireless Debugging port shown on the Wireless debugging screen:
   ```powershell
   adb connect <PHONE_IP>:<CONNECT_PORT>
   adb devices -l
   ```
4. If the phone switches Wi-Fi networks or reboots, re-run `adb connect <PHONE_IP>:<NEW_PORT>` (no re-pairing required on the same PC).
