param(
    [string] $Executable = (Join-Path $PSScriptRoot '../target/release/nieoland.exe'),
    [int] $IdleSeconds = 15,
    [string] $OutputDirectory = (Join-Path $PSScriptRoot '../verification'),
    [ValidateRange(0.1, 0.9)] [double] $DockRatio = 0.5
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NieoLandMeasurement {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32")] public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32")] public static extern bool GetCursorPos(out Point point);
    [DllImport("user32")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32")] public static extern int GetSystemMetrics(int index);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd, System.Text.StringBuilder text, int n);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out int processId);
    public static int WindowProcessId(IntPtr hwnd) {
        int processId;
        GetWindowThreadProcessId(hwnd, out processId);
        return processId;
    }
    [DllImport("user32")] static extern bool EnumWindows(EnumProc callback, IntPtr lparam);
    [DllImport("user32")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
    [DllImport("user32")] static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32")] static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
    [DllImport("gdi32")] static extern uint GetPixel(IntPtr dc, int x, int y);
    delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    public static uint ScreenPixel(int x, int y) {
        IntPtr dc = GetDC(IntPtr.Zero);
        uint pixel = GetPixel(dc, x, y);
        ReleaseDC(IntPtr.Zero, dc);
        return pixel;
    }
    public static IntPtr Find(int processId) {
        IntPtr result = IntPtr.Zero;
        int width = 0;
        EnumWindows((hwnd, ignored) => {
            if (!IsWindowVisible(hwnd)) return true;
            if (processId != 0) {
                int owner;
                GetWindowThreadProcessId(hwnd, out owner);
                if (owner != processId) return true;
            }
            var text = new System.Text.StringBuilder(32);
            Rect r;
            if (GetWindowText(hwnd, text, 32) != 7 || text.ToString() != "NieoLand"
                || !GetWindowRect(hwnd, out r) || r.R - r.L <= width) return true;
            result = hwnd;
            width = r.R - r.L;
            return true;
        }, IntPtr.Zero);
        return result;
    }
}
'@

[void][NieoLandMeasurement]::SetProcessDpiAwarenessContext([IntPtr](-4))
$output = New-Item -ItemType Directory -Path $OutputDirectory -Force
$runRoot = Join-Path ([IO.Path]::GetTempPath()) ('nieoland-measure-' + [Guid]::NewGuid())
[void](New-Item -ItemType Directory -Path $runRoot)
if ($DockRatio -ne 0.5) {
    $profilePath = New-Item -ItemType Directory -Path (Join-Path $runRoot 'NieoLand')
    @{ island = @{ pos = $DockRatio } } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $profilePath.FullName 'config.json') -Encoding utf8NoBOM
}
$start = [Diagnostics.ProcessStartInfo]::new((Resolve-Path -LiteralPath $Executable).Path)
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.Environment['LOCALAPPDATA'] = $runRoot
$start.Environment['NIEOLAND_DATA_DIR'] = Join-Path $runRoot 'NieoLand'
$sizeX = [NieoLandMeasurement]::GetSystemMetrics(0)
$sizeY = [NieoLandMeasurement]::GetSystemMetrics(1)
$initialPointer = [NieoLandMeasurement+Point]::new()
[void][NieoLandMeasurement]::GetCursorPos([ref] $initialPointer)
[void][NieoLandMeasurement]::SetCursorPos(($sizeX - 50), ($sizeY / 2))
$sampleX = [int]($sizeX * $DockRatio)
$sampleY = 12
$before = [NieoLandMeasurement]::ScreenPixel($sampleX, $sampleY)
$timer = [Diagnostics.Stopwatch]::StartNew()
$process = [Diagnostics.Process]::Start($start)

function Save-NieoLandScreenshot($Window, [string] $Name) {
    $rect = [NieoLandMeasurement+Rect]::new()
    if (-not [NieoLandMeasurement]::GetWindowRect($Window, [ref] $rect)) { return }
    $left = [Math]::Max($rect.L - 35, [NieoLandMeasurement]::GetSystemMetrics(76))
    $top = [Math]::Max($rect.T - 10, [NieoLandMeasurement]::GetSystemMetrics(77))
    $right = [Math]::Min($rect.R + 35, [NieoLandMeasurement]::GetSystemMetrics(76) + [NieoLandMeasurement]::GetSystemMetrics(78))
    $bottom = [Math]::Min($rect.B + 28, [NieoLandMeasurement]::GetSystemMetrics(77) + [NieoLandMeasurement]::GetSystemMetrics(79))
    $bitmap = [Drawing.Bitmap]::new(($right - $left), ($bottom - $top))
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.CopyFromScreen($left, $top, 0, 0, $bitmap.Size)
        $bitmap.Save((Join-Path $output.FullName $Name), [Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $graphics.Dispose()
        $bitmap.Dispose()
    }
}

try {
    $visiblePixelsMs = $null
    $startupMs = $null
    do {
        $process.Refresh()
        if ($process.HasExited) {
            $log = Join-Path $runRoot 'NieoLand/startup.log'
            if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log }
            throw "NieoLand exited during startup with code $($process.ExitCode)."
        }
        $window = [NieoLandMeasurement]::Find($process.Id)
        if ($window -ne [IntPtr]::Zero) {
            if ($null -eq $startupMs) { $startupMs = $timer.ElapsedMilliseconds }
            if ($before -ne [NieoLandMeasurement]::ScreenPixel($sampleX, $sampleY)) {
                $visiblePixelsMs = $timer.ElapsedMilliseconds
                break
            }
        }
        Start-Sleep -Milliseconds 10
    } while ($timer.Elapsed.TotalSeconds -lt 10)
    if ($window -eq [IntPtr]::Zero) { throw 'NieoLand HWND was not found within 10 seconds.' }
    Start-Sleep -Seconds 5
    Save-NieoLandScreenshot $window 'clock.png'
    $first = Get-Process -Id $process.Id
    $firstWorkingSet = $first.WorkingSet64
    $firstCpu = $first.CPU
    $peakWorkingSet = $firstWorkingSet
    $endWorkingSet = $firstWorkingSet
    $endCpu = $firstCpu
    $elapsed = [Diagnostics.Stopwatch]::StartNew()
    for ($i = 0; $i -lt $IdleSeconds; $i++) {
        Start-Sleep -Seconds 1
        $sample = Get-Process -Id $process.Id
        $endCpu = $sample.CPU
        $endWorkingSet = $sample.WorkingSet64
        $peakWorkingSet = [Math]::Max($peakWorkingSet, $endWorkingSet)
    }
    $seconds = $elapsed.Elapsed.TotalSeconds
    $rect = [NieoLandMeasurement+Rect]::new()
    [void][NieoLandMeasurement]::GetWindowRect($window, [ref] $rect)
    $snapshot = [pscustomobject]@{
        VisibleHwndMs = $startupMs
        VisiblePixelsMs = $visiblePixelsMs
        IdleSeconds = [Math]::Round($seconds, 3)
        WorkingSetStartBytes = $firstWorkingSet
        WorkingSetEndBytes = $endWorkingSet
        WorkingSetPeakBytes = $peakWorkingSet
        CpuSeconds = [Math]::Round(($endCpu - $firstCpu), 5)
        CpuPercentSingleCore = [Math]::Round((($endCpu - $firstCpu) / $seconds * 100), 3)
        ShaderCompilerLoaded = $first.Modules.ModuleName -contains 'd3dcompiler_47.dll'
        Sha256 = (Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash.ToLowerInvariant()
        WindowWidth = $rect.R - $rect.L
        WindowHeight = $rect.B - $rect.T
        MonitorCount = [NieoLandMeasurement]::GetSystemMetrics(80)
        DockRatio = $DockRatio
    }
    $snapshot | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output.FullName 'resources.json')
    $snapshot
    [void][NieoLandMeasurement]::SetCursorPos((($rect.L + $rect.R) / 2), (($rect.T + $rect.B) / 2))
    Start-Sleep -Milliseconds 1800
    $expanded = [NieoLandMeasurement]::Find(0)
    if ($expanded -ne [IntPtr]::Zero -and $expanded -ne $window) {
        $rendererId = [NieoLandMeasurement]::WindowProcessId($expanded)
        Save-NieoLandScreenshot $expanded 'home.png'
        [void][NieoLandMeasurement]::SetCursorPos(($sizeX - 50), ($sizeY / 2))
        $collapse = [Diagnostics.Stopwatch]::StartNew()
        while (-not [NieoLandMeasurement]::IsWindowVisible($window) -and $collapse.Elapsed.TotalSeconds -lt 5) {
            Start-Sleep -Milliseconds 25
        }
        if ([NieoLandMeasurement]::IsWindowVisible($window)) {
            Start-Sleep -Seconds 2
            $after = Get-Process -Id $process.Id
            [pscustomobject]@{
                Sha256 = $snapshot.Sha256
                WorkingSetBytes = $after.WorkingSet64
                RendererExited = $rendererId -gt 0 -and -not (Get-Process -Id $rendererId -ErrorAction SilentlyContinue)
            } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output.FullName 'post-collapse.json')
        }
    }
} finally {
    if (-not $process.HasExited) {
        if ($window -ne [IntPtr]::Zero) {
            [void][NieoLandMeasurement]::PostMessage($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
        }
        if (-not $process.WaitForExit(2000)) { $process.Kill() }
    }
    $process.Dispose()
    [void][NieoLandMeasurement]::SetCursorPos($initialPointer.X, $initialPointer.Y)
}
