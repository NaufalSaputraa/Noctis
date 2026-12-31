param(
    [int]$DurationMinutes = 2,
    [int]$SampleIntervalSeconds = 5,
    [string]$BinaryPath = "D:\.cargo-target\release\pet-daemon.exe",
    [string]$OutputCsv = "soak_test_report.csv",
    [double]$MaxRamGrowthMB = 15.0,
    [int]$MaxGdiGrowth = 4,
    [int]$MaxHandleGrowth = 40
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path $BinaryPath)) {
    Write-Error "Binary not found: $BinaryPath"
    exit 1
}

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class GuiRes {
    [DllImport("user32.dll")]
    public static extern uint GetGuiResources(IntPtr hProcess, uint uiFlags);
}
"@ -ErrorAction SilentlyContinue

Get-Process pet-daemon -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 300

Write-Host "Starting soak test: Duration=${DurationMinutes}m, Interval=${SampleIntervalSeconds}s, Binary=$BinaryPath"
$procInfo = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = $BinaryPath }
$targetPid = [int]$procInfo.ProcessId
Start-Sleep -Seconds 3

$csvDir = Split-Path -Parent $OutputCsv
if ($csvDir -and -not (Test-Path $csvDir)) {
    New-Item -ItemType Directory -Path $csvDir -Force | Out-Null
}
"Timestamp,WorkingSetMB,CPUSeconds,GdiObjects,UserObjects,HandleCount" | Set-Content -Path $OutputCsv -Encoding UTF8

$totalSeconds = [Math]::Max(10, $DurationMinutes * 60)
$endTime = (Get-Date).AddSeconds($totalSeconds)
$samples = @()

try {
    while ((Get-Date) -lt $endTime) {
        $p = Get-Process -Id $targetPid -ErrorAction Stop
        $wsMb = [Math]::Round($p.WorkingSet64 / 1MB, 2)
        $cpuSec = [Math]::Round($p.CPU, 3)
        $gdi = [int][GuiRes]::GetGuiResources($p.Handle, 0)
        $usr = [int][GuiRes]::GetGuiResources($p.Handle, 1)
        $handles = [int]$p.HandleCount
        $ts = (Get-Date).ToString("o")

        "$ts,$wsMb,$cpuSec,$gdi,$usr,$handles" | Add-Content -Path $OutputCsv -Encoding UTF8
        $samples += [PSCustomObject]@{
            WorkingSetMB = $wsMb
            CPUSeconds   = $cpuSec
            GdiObjects   = $gdi
            UserObjects  = $usr
            HandleCount  = $handles
        }
        Start-Sleep -Seconds $SampleIntervalSeconds
    }
}
finally {
    Stop-Process -Id $targetPid -Force -ErrorAction SilentlyContinue
}

if ($samples.Count -lt 2) {
    Write-Host "SOAK_VERDICT=FAIL (insufficient samples)"
    exit 1
}

$first = $samples[0]
$last = $samples[-1]
$ramGrowth = [Math]::Round($last.WorkingSetMB - $first.WorkingSetMB, 2)
$gdiDelta = $last.GdiObjects - $first.GdiObjects
$usrDelta = $last.UserObjects - $first.UserObjects
$handleDelta = $last.HandleCount - $first.HandleCount
$maxRam = ($samples | Measure-Object -Property WorkingSetMB -Maximum).Maximum
$minRam = ($samples | Measure-Object -Property WorkingSetMB -Minimum).Minimum

$pass = ($ramGrowth -le $MaxRamGrowthMB) -and ($gdiDelta -le $MaxGdiGrowth) -and ($handleDelta -le $MaxHandleGrowth)
$verdict = if ($pass) { "PASS" } else { "FAIL" }

Write-Host "SOAK_CSV=$OutputCsv"
Write-Host "SAMPLES=$($samples.Count)"
Write-Host "RAM_START_MB=$($first.WorkingSetMB) RAM_END_MB=$($last.WorkingSetMB) RAM_DELTA_MB=$ramGrowth (MIN=$minRam MAX=$maxRam)"
Write-Host "GDI_START=$($first.GdiObjects) GDI_END=$($last.GdiObjects) GDI_DELTA=$gdiDelta"
Write-Host "USER_START=$($first.UserObjects) USER_END=$($last.UserObjects) USER_DELTA=$usrDelta"
Write-Host "HANDLES_START=$($first.HandleCount) HANDLES_END=$($last.HandleCount) HANDLES_DELTA=$handleDelta"
Write-Host "SOAK_VERDICT=$verdict"

if (-not $pass) { exit 1 }
exit 0
