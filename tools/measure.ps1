# Measures the running widget: CPU share, memory, binary size, threads, handles (total/GDI/USER),
# and wakeups (context switches per second over all its threads). Same method before and after a
# change so the numbers compare cleanly.
#   powershell -File tools\measure.ps1 [-Seconds 30] [-Name strom-widget] [-CompareArgus]
param(
    [int]$Seconds = 30,
    [string]$Name = "strom-widget",
    [switch]$CompareArgus
)

if (-not ("GuiResNative" -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class GuiResNative {
    [DllImport("user32.dll")]
    public static extern uint GetGuiResources(IntPtr hProcess, uint uiFlags);
}
"@
}

function Get-Switches([int]$procId) {
    $sum = [uint64]0
    Get-CimInstance Win32_PerfRawData_PerfProc_Thread -Filter "IDProcess = $procId" -ErrorAction SilentlyContinue |
        ForEach-Object { $sum += [uint64]$_.ContextSwitchesPerSec }
    return $sum
}

function Get-GuiCounts($proc) {
    $gdi = 0
    $usr = 0
    try {
        $h = $proc.Handle
        if ($h -ne [IntPtr]::Zero) {
            $gdi = [GuiResNative]::GetGuiResources($h, 0)
            $usr = [GuiResNative]::GetGuiResources($h, 1)
        }
    } catch {
        # Access denied on elevated/system process handles falls back cleanly to 0
    }
    return @{ Gdi = [int]$gdi; User = [int]$usr }
}

function Get-BinarySizeMB($procs) {
    $paths = @{}
    $totalBytes = [int64]0
    foreach ($pr in $procs) {
        try {
            $path = $pr.Path
            if ($path -and (Test-Path -LiteralPath $path) -and -not $paths.ContainsKey($path)) {
                $paths[$path] = $true
                $totalBytes += (Get-Item -LiteralPath $path).Length
            }
        } catch {}
    }
    return [math]::Round($totalBytes / 1MB, 2)
}

function Capture-GroupSnapshot($procs, [System.Diagnostics.Stopwatch]$clock) {
    $cpuMs = 0.0
    $switches = [uint64]0
    foreach ($pr in $procs) {
        try {
            $pr.Refresh()
            $cpuMs += $pr.TotalProcessorTime.TotalMilliseconds
            $switches += Get-Switches $pr.Id
        } catch {}
    }
    return @{ CpuMs = $cpuMs; Switches = $switches; AtSec = $clock.Elapsed.TotalSeconds }
}

function Build-Report([string]$label, $procs, $snap0, $snap1, [int]$cores) {
    $wsBytes = [int64]0
    $privBytes = [int64]0
    $threads = 0
    $handles = 0
    $gdiTotal = 0
    $userTotal = 0
    foreach ($pr in $procs) {
        try {
            $pr.Refresh()
            $wsBytes += $pr.WorkingSet64
            $privBytes += $pr.PrivateMemorySize64
            $threads += $pr.Threads.Count
            $handles += $pr.HandleCount
            $gui = Get-GuiCounts $pr
            $gdiTotal += $gui.Gdi
            $userTotal += $gui.User
        } catch {}
    }
    $elapsedSec = [math]::Max(0.1, ($snap1.AtSec - $snap0.AtSec))
    $dCpu = [math]::Max(0.0, $snap1.CpuMs - $snap0.CpuMs)
    $dSw = if ($snap1.Switches -ge $snap0.Switches) { $snap1.Switches - $snap0.Switches } else { [uint64]0 }

    return [pscustomobject]@{
        Target        = $label
        Processes     = $procs.Count
        Seconds       = [math]::Round($elapsedSec, 2)
        BinarySizeMB  = Get-BinarySizeMB $procs
        CpuPercentAll = [math]::Round($dCpu / ($elapsedSec * 1000.0) * 100.0 / $cores, 3)
        WakeupsPerSec = [math]::Round($dSw / $elapsedSec, 1)
        WorkingSetMB  = [math]::Round($wsBytes / 1MB, 1)
        PrivateMB     = [math]::Round($privBytes / 1MB, 1)
        Threads       = $threads
        TotalHandles  = $handles
        GdiHandles    = $gdiTotal
        UserHandles   = $userTotal
    }
}

$targetProcs = @(Get-Process -Name $Name -ErrorAction SilentlyContinue)
if ($targetProcs.Count -eq 0) {
    Write-Output "Process '$Name' is not running."
    exit 1
}

$argusProcs = @()
if ($CompareArgus) {
    $argusProcs = @(Get-Process -Name "argus*" -ErrorAction SilentlyContinue)
}

$cores = [Environment]::ProcessorCount
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$t0 = Capture-GroupSnapshot $targetProcs $clock
$a0 = if ($CompareArgus -and $argusProcs.Count -gt 0) { Capture-GroupSnapshot $argusProcs $clock } else { $null }

Start-Sleep -Seconds $Seconds

$t1 = Capture-GroupSnapshot $targetProcs $clock
$a1 = if ($CompareArgus -and $argusProcs.Count -gt 0) { Capture-GroupSnapshot $argusProcs $clock } else { $null }

$mainReport = Build-Report $Name $targetProcs $t0 $t1 $cores

if ($CompareArgus) {
    $rows = @($mainReport)
    if ($argusProcs.Count -gt 0) {
        $rows += Build-Report "argus*" $argusProcs $a0 $a1 $cores
    } else {
        Write-Output "Note: No running 'argus*' processes found for -CompareArgus."
    }
    $rows | Format-Table -AutoSize
} else {
    $mainReport | Format-List
}
