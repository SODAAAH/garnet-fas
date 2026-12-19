@echo off
setlocal
cd /d "%~dp0"
if exist ".venv\Scripts\python.exe" (
    ".venv\Scripts\python.exe" -m garnet_perf_lab.main %*
) else if exist "dist\GarnetFAS-PerfLab.exe" (
    "dist\GarnetFAS-PerfLab.exe" %*
) else (
    python -m garnet_perf_lab.main %*
)
