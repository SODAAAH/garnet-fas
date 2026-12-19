param(
    [string]$DeviceSerial = "192.168.254.189:40399",
    [string]$AdbPath = "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe",
    [string]$Label = "run_a_azenith_only",
    [int]$DurationSeconds = 60,
    [string]$OutDir = "$PSScriptRoot\..\benchmarks"
)

$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$timestamp = Get-Date -Format "yyyyMMdd_HHmmss"
$outCsv = Join-Path $OutDir "${Label}_${timestamp}.csv"
$outSummary = Join-Path $OutDir "${Label}_${timestamp}_summary.txt"

Write-Host "=== Garnet FAS Benchmark: $Label ($DurationSeconds s) ==="
"sample_ts_ms,avg_fps,low_1pct_fps,p95_ms,p99_ms,cpu_temp_c,gpu_temp_c,gpu_util_pct,gpu_freq_mhz" | Out-File -FilePath $outCsv -Encoding utf8

$layer = & $AdbPath -s $DeviceSerial shell "dumpsys SurfaceFlinger --list | grep -m1 'SurfaceView\[com.mobile.legends'"
$layer = ($layer | Out-String).Trim()
if (-not $layer) {
    Write-Warning "MLBB SurfaceView layer not active. Start Mobile Legends in-match before running."
    exit 1
}
Write-Host "Tracking SurfaceFlinger layer: $layer"

$end = (Get-Date).AddSeconds($DurationSeconds)
while ((Get-Date) -lt $end) {
    $raw = & $AdbPath -s $DeviceSerial shell "dumpsys SurfaceFlinger --latency '$layer'; cat /sys/class/thermal/thermal_zone21/temp /sys/class/thermal/thermal_zone31/temp /sys/class/kgsl/kgsl-3d0/gpu_busy_percentage /sys/class/kgsl/kgsl-3d0/devfreq/cur_freq"
    # Log raw telemetry snapshot or analyze offline
    $nowMs = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $lines = $raw -split "`n"
    $tail = $lines[-4..-1]
    $cpuC = [double]$tail[0] / 1000.0
    $gpuC = [double]$tail[1] / 1000.0
    $gpuUtil = ($tail[2] -replace '[^0-9.]', '')
    $gpuMhz = [double]$tail[3] / 1000000.0

    $intervals = @()
    $prevNs = 0L
    foreach ($ln in $lines[1..($lines.Length - 5)]) {
        $parts = $ln.Trim() -split "\s+"
        if ($parts.Length -ge 3) {
            [long]$actual = 0
            if ([long]::TryParse($parts[1], [ref]$actual) -and $actual -gt 0 -and $actual -lt [long]::MaxValue) {
                if ($prevNs -gt 0 -and $actual -gt $prevNs) {
                    $dt = ($actual - $prevNs) / 1000000.0
                    if ($dt -gt 0.5 -and $dt -lt 250.0) { $intervals += $dt }
                }
                $prevNs = $actual
            }
        }
    }

    if ($intervals.Count -gt 5) {
        $avgFt = ($intervals | Measure-Object -Average).Average
        $avgFps = 1000.0 / $avgFt
        $sorted = $intervals | Sort-Object
        $p95 = $sorted[[int](($sorted.Count - 1) * 0.95)]
        $p99 = $sorted[[int](($sorted.Count - 1) * 0.99)]
        $n1 = [Math]::Max(1, [int][Math]::Ceiling($sorted.Count * 0.01))
        $low1Ft = ($sorted[($sorted.Count - $n1)..($sorted.Count - 1)] | Measure-Object -Average).Average
        $low1Fps = 1000.0 / $low1Ft
        "$nowMs,$('{0:F2}' -f $avgFps),$('{0:F2}' -f $low1Fps),$('{0:F2}' -f $p95),$('{0:F2}' -f $p99),$('{0:F1}' -f $cpuC),$('{0:F1}' -f $gpuC),$gpuUtil,$('{0:F0}' -f $gpuMhz)" | Out-File -FilePath $outCsv -Append -Encoding utf8
    }
    Start-Sleep -Milliseconds 500
}

Write-Host "Saved benchmark CSV: $outCsv"
