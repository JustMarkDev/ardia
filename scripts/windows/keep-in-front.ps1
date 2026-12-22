param([Parameter(Mandatory = $true)][int]$Recorder, [Parameter(Mandatory = $true)][string]$App)

$ErrorActionPreference = "Stop"
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class Front {
  delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out int pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr hwnd, int index);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);
  public static void Raise(int[] pids) {
    EnumWindows((hwnd, _) => { int pid; GetWindowThreadProcessId(hwnd, out pid);
      if (Array.IndexOf(pids, pid) >= 0 && IsWindowVisible(hwnd) && (GetWindowLong(hwnd, -20) & 8) == 0) SetWindowPos(hwnd, new IntPtr(-1), 0, 0, 0, 0, 0x13);
      return true; }, IntPtr.Zero);
  }
}
"@
$recording = Get-Process -Id $Recorder
$pids = @()
while (-not $recording.WaitForExit(100)) {
  if (-not $pids.Count) { $pids = [int[]]@(Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith("$App\", "OrdinalIgnoreCase") } | ForEach-Object Id) }
  if ($pids.Count) { [Front]::Raise($pids) }
}
