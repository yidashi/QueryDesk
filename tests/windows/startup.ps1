param([Parameter(Mandatory = $true)][string]$Exe, [switch]$Software)
$ErrorActionPreference = "Stop"

# IsZoomed alone can be true even after a DPI resize overwrote the maximized bounds.
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class QWindow {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect {
        public int Left, Top, Right, Bottom;
        public override string ToString() { return Left+","+Top+".."+Right+","+Bottom; }
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct MonitorInfo {
        public int size;
        public Rect monitor, work;
        public int flags;
    }
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr window, int flags);
    [DllImport("user32.dll")] static extern bool GetMonitorInfoW(IntPtr monitor, ref MonitorInfo info);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr window, int attr, out Rect rect, int size);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr window);
    [DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr window, int index);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr window, int action);

    public static bool FillsWorkArea(IntPtr window) {
        var previous = SetThreadDpiAwarenessContext((IntPtr)(-4)); // Per-monitor DPI aware v2
        try {
            MonitorInfo info = new MonitorInfo();
            info.size = Marshal.SizeOf(info);
            if (!GetMonitorInfoW(MonitorFromWindow(window, 2), ref info)) throw new Exception("No monitor");
            Rect visible;
            // DWMWA_EXTENDED_FRAME_BOUNDS excludes the invisible resize border.
            Marshal.ThrowExceptionForHR(DwmGetWindowAttribute(window, 9, out visible, 16));
            Rect work = info.work;
            Console.WriteLine("monitor="+info.monitor+" work="+work+" visible="+visible+" zoomed="+IsZoomed(window));
            return Math.Abs(visible.Left-work.Left)<=2 && Math.Abs(visible.Top-work.Top)<=2
                && Math.Abs(visible.Right-work.Right)<=2 && Math.Abs(visible.Bottom-work.Bottom)<=2;
        } finally {
            SetThreadDpiAwarenessContext(previous);
        }
    }
}
"@

$exe = (Resolve-Path -LiteralPath $Exe).ProviderPath
$startInfo = [Diagnostics.ProcessStartInfo]::new($exe)
$startInfo.UseShellExecute = $false
if ($Software) { $startInfo.Arguments = "--software" }
$startInfo.WorkingDirectory = Split-Path -Parent $exe
$process = [Diagnostics.Process]::Start($startInfo)
try {
    Start-Sleep -Seconds 3
    $process.Refresh()
    $handle = $process.MainWindowHandle
    if (!$handle.ToInt64() -or !$process.Responding) { throw "No responsive window" }
    if ($Software -and ($process.MainWindowTitle -notmatch 'WARP' -or !($process.Modules.ModuleName -contains 'd3d10warp.dll'))) {
        throw "WARP was not loaded"
    }
    $log = Join-Path $env:LOCALAPPDATA 'QueryDesk\startup.log'
    $driver = if ($Software) { "Warp" } else { "(Hardware|Warp)" }
    if (!(Select-String -LiteralPath $log -Pattern "pid=$($process.Id) frame presented $driver$" -Quiet)) {
        throw "No successful first frame recorded"
    }
    Write-Host $process.MainWindowTitle
    $style = [QWindow]::GetWindowLongW($handle, -16)
    $caption = ($style -band 0x00c00000) -eq 0x00c00000
    $resizable = ($style -band 0x00040000) -ne 0
    if (![QWindow]::FillsWorkArea($handle) -or ![QWindow]::IsZoomed($handle) -or !$caption -or !$resizable) {
        throw "Expected a maximized, resizable window with a title bar"
    }
    [void][QWindow]::ShowWindowAsync($handle, 9)
    Start-Sleep -Milliseconds 900
    if ([QWindow]::IsZoomed($handle)) { throw "Restore failed" }
    "Restored successfully"
} finally {
    if (!$process.HasExited) {
        [void]$process.CloseMainWindow()
        if (!$process.WaitForExit(4000)) { throw "Test window did not close" }
    }
}
