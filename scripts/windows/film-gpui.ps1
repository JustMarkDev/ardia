param(
  [Parameter(Mandatory = $true)][string]$App,
  [Parameter(Mandatory = $true)][string]$Plan,
  [Parameter(Mandatory = $true)][string]$Scenario,
  [Parameter(Mandatory = $true)][ValidateSet("before", "after")][string]$Side,
  [Parameter(Mandatory = $true)][string]$Out,
  [switch]$Live
)

$ErrorActionPreference = "Stop"
$exe = Join-Path (Resolve-Path -LiteralPath $App).Path "Ardia.exe"
$build = (Get-Content -LiteralPath $Plan -Raw | ConvertFrom-Json).$Side
$steps = @(Get-Content -LiteralPath $Scenario | Where-Object { $_.Trim() } | ForEach-Object { , ($_.Trim() -split "\s+", 2) })
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$outRoot = (Resolve-Path -LiteralPath $Out).Path
$dataDir = Join-Path ([System.IO.Path]::GetTempPath()) "ardia-film-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $dataDir | Out-Null
$utf8 = New-Object System.Text.UTF8Encoding $false
$log = [System.Collections.Generic.List[string]]::new()

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Threading;
public static class FilmInput {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct UNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public UNION u; }
  delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
  [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  public static IntPtr Window(int pid, out RECT rect) {
    IntPtr found = IntPtr.Zero; long most = 0; RECT best = new RECT();
    EnumWindows((h, _) => { uint owner; GetWindowThreadProcessId(h, out owner); RECT r; GetWindowRect(h, out r);
      long area = (long)(r.Right - r.Left) * (r.Bottom - r.Top);
      if (owner == pid && IsWindowVisible(h) && area > most) { most = area; found = h; best = r; } return true; }, IntPtr.Zero);
    rect = best; return found;
  }
  public static void Front(IntPtr hwnd) { SetForegroundWindow(hwnd); }
  static void Send(INPUT input) { if (SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT))) != 1) throw new Exception("SendInput was refused: " + Marshal.GetLastWin32Error()); Thread.Sleep(30); }
  static void Vk(ushort vk, bool up) { var i = new INPUT { type = 1 }; i.u.ki = new KEYBDINPUT { wVk = vk, dwFlags = up ? 2u : 0u }; Send(i); }
  public static void Chord(ushort[] keys) { foreach (var k in keys) Vk(k, false); for (int n = keys.Length - 1; n >= 0; n--) Vk(keys[n], true); }
  public static void Text(string text) { foreach (var c in text) foreach (var up in new[] { 4u, 6u }) { var i = new INPUT { type = 1 }; i.u.ki = new KEYBDINPUT { wScan = c, dwFlags = up }; Send(i); } }
  public static void Click(int x, int y, string button) {
    uint down = button == "middle" ? 0x20u : button == "right" ? 8u : 2u;
    SetCursorPos(x, y); Thread.Sleep(120);
    foreach (var flag in new[] { down, down * 2 }) { var i = new INPUT { type = 0 }; i.u.mi = new MOUSEINPUT { dwFlags = flag }; Send(i); Thread.Sleep(50); }
  }
}
"@
[void][FilmInput]::SetProcessDPIAware()

function Rest([int]$milliseconds) {
  $until = (Get-Date).AddMilliseconds($milliseconds)
  while ((Get-Date) -lt $until) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 20 }
}

(New-Object -ComObject Shell.Application).MinimizeAll()
Rest 800
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$strip = 64
$backdrop = New-Object System.Windows.Forms.Form -Property @{ FormBorderStyle = "None"; ShowInTaskbar = $false; StartPosition = "Manual"; BackColor = "SlateGray" }
$backdrop.SetBounds(0, 0, $screen.Width, $screen.Height - $strip)
$backdrop.Show()
$backdrop.Activate()
$note = New-Object System.Windows.Forms.Form -Property @{ FormBorderStyle = "None"; TopMost = $true; ShowInTaskbar = $false; StartPosition = "Manual"; BackColor = $(if ($Side -eq "before") { "Firebrick" } else { "DarkGreen" }) }
$note.SetBounds(0, $screen.Height - $strip, $screen.Width, $strip)
$label = New-Object System.Windows.Forms.Label -Property @{ Dock = "Fill"; ForeColor = "White"; TextAlign = "MiddleLeft"; Font = (New-Object System.Drawing.Font "Segoe UI", 12) }
$note.Controls.Add($label)
$note.Show()

function Say([string]$text) {
  $label.Text = "  $($Side.ToUpper()) $($build.sha.Substring(0, 10))   $text"
  $log.Add($text); Write-Host "[$Side] $text"; Rest 50
}
function State { if ($script:proc.HasExited) { "Ardia closed by itself (exit code 0x{0:X8})" -f $script:proc.ExitCode } else { "Ardia is still running" } }

$settings = @{ defaultProfileId = "default"; onboardingCompleted = $true; cliControl = $true; restoreSession = $true; warnBeforeQuitting = $false; warnBeforeClosingWindow = $false; warnBeforeClosingLastTab = $false }
foreach ($step in $steps | Where-Object { $_[0] -eq "setting" }) { $name, $json = $step[1] -split "\s+", 2; $settings[$name] = $json | ConvertFrom-Json -AsHashtable -NoEnumerate }
$seed = @{
  version = 2; profileOrder = @("default"); windowOrder = @("film-w1"); focusedWindowId = "film-w1"
  profiles = @{ default = @{ id = "default"; name = "Personal"; color = "#E8833A"; icon = $null; createdAt = 1 } }
  windows = @(@{ id = "film-w1"; profileId = "default"; incognito = $false; sidebarOpen = $true; frame = @(8, 8, ($screen.Width - 16), ($screen.Height - $strip - 16)); createdAt = 1; tabIds = @(); activeTabIds = @{} })
  tabs = @(); groups = @(); splits = @(); closedTabs = @(); closedWindows = @(); closedGroups = @(); cleanedTabs = @(); settings = $settings
}
[System.IO.File]::WriteAllText((Join-Path $dataDir "session.json"), ($seed | ConvertTo-Json -Depth 12), $utf8)

function Connect-Control {
  $sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
  $deadline = (Get-Date).AddSeconds(60)
  while ((Get-Date) -lt $deadline) {
    if ($script:proc.HasExited) { throw "Ardia exited with code $($script:proc.ExitCode) before it opened its control pipe" }
    $slot = Get-Content -LiteralPath (Join-Path $dataDir "ardia.pipes") -ErrorAction SilentlyContinue | Where-Object { $_.Trim().Length -eq 32 } | Select-Object -First 1
    if ($slot) {
      $path = [System.IO.Directory]::GetFiles("\\.\pipe\") | Where-Object { $_ -like "*ardia-control-$sid-*-$($slot.Trim())" } | Select-Object -First 1
      if ($path) {
        $script:pipe = New-Object System.IO.Pipes.NamedPipeClientStream ".", $path.Substring(9), "InOut", "Asynchronous"
        $script:pipe.Connect(10000)
        $script:writer = New-Object System.IO.StreamWriter $script:pipe, $utf8, 4096, $true
        $script:writer.NewLine = "`n"
        $script:reader = New-Object System.IO.StreamReader $script:pipe, $utf8, $false, 4096, $true
        return
      }
    }
    Rest 200
  }
  throw "Ardia opened no control pipe in 60 s"
}
function Ask([string]$method, $params) {
  $script:asked += 1
  $script:writer.WriteLine((@{ id = $script:asked; method = $method; params = $params } | ConvertTo-Json -Depth 10 -Compress)); $script:writer.Flush()
  $reply = $script:reader.ReadLineAsync()
  $deadline = (Get-Date).AddSeconds(20)
  while (-not $reply.IsCompleted) { if ((Get-Date) -gt $deadline) { throw "no reply to $method in 20 s" }; Rest 30 }
  $reply.Result | ConvertFrom-Json
}

$names = @{ ctrl = 0x11; shift = 0x10; alt = 0x12; win = 0x5B; enter = 0x0D; escape = 0x1B; tab = 0x09; space = 0x20; up = 0x26; down = 0x28; left = 0x25; right = 0x27; delete = 0x2E; backspace = 0x08; comma = 0xBC; period = 0xBE; slash = 0xBF }
1..12 | ForEach-Object { $names["f$_"] = 0x6F + $_ }
function Keys([string]$chord) { [uint16[]]@($chord.ToLower() -split "\+" | ForEach-Object { if ($names.ContainsKey($_)) { $names[$_] } elseif ($_ -match "^[a-z0-9]$") { [int][char]$_.ToUpper() } else { throw "no key called $_" } }) }
function Next-Step {
  $steps
  if (-not $Live) { return }
  $asked = New-Object System.IO.StreamReader ([Console]::OpenStandardInput()), $utf8
  while ($true) {
    $line = $asked.ReadLineAsync()
    while (-not $line.IsCompleted) { Rest 10 }
    if ($null -eq $line.Result -or $line.Result.Trim() -eq "stop") { return }
    , ($line.Result.Trim() -split "\s+", 2)
    Write-Host "step done"
  }
}
function Shot([string]$name) {
  $bitmap = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
  $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
  $graphics.CopyFromScreen(0, 0, 0, 0, $bitmap.Size); $graphics.Dispose()
  $bitmap.Save((Join-Path $outRoot "$name.png")); $bitmap.Dispose()
}

$recorder = $null
$failure = $null
try {
  $env:ARDIA_DATA_DIR = $dataDir; $env:RUST_LOG = "info"; $env:RUST_BACKTRACE = "1"
  $noInput = New-Item -ItemType File -Force -Path (Join-Path $dataDir "no-input")
  $script:proc = Start-Process $exe -RedirectStandardInput $noInput.FullName -ArgumentList "--no-onboarding" -WorkingDirectory (Split-Path $exe) -RedirectStandardOutput (Join-Path $outRoot "stdout.log") -RedirectStandardError (Join-Path $outRoot "stderr.log") -PassThru
  $null = $script:proc.Handle
  Say "starting"
  Connect-Control
  $null = Ask "hello" @{ protocol = 4 }
  $deadline = (Get-Date).AddSeconds(40)
  do { $status = (Ask "status" @{}).result; Rest 250 } while (-not ($status.started -and $status.windows -ge 1) -and (Get-Date) -lt $deadline)
  $rect = New-Object FilmInput+RECT
  $window = [FilmInput]::Window($script:proc.Id, [ref]$rect)
  if ($window -eq [IntPtr]::Zero) { throw "Ardia shows no window on this desktop" }
  [FilmInput]::Front($window)
  Say "window $($rect.Left),$($rect.Top) to $($rect.Right),$($rect.Bottom) on a $($screen.Width)x$($screen.Height) desktop, in front: $([FilmInput]::GetForegroundWindow() -eq $window)"
  Rest 2500
  $start = New-Object System.Diagnostics.ProcessStartInfo "ffmpeg", "-hide_banner -loglevel warning -y -f gdigrab -framerate 30 -draw_mouse 1 -i desktop -c:v libx264 -preset ultrafast -crf 18 -pix_fmt yuv420p `"$(Join-Path $outRoot "$Side.mp4")`""
  $start.UseShellExecute = $false; $start.RedirectStandardInput = $true
  $start.WorkingDirectory = $outRoot; $start.Environment["FFREPORT"] = "file=$Side-ffmpeg.log:level=32"
  $recorder = [System.Diagnostics.Process]::Start($start)
  Rest 1500
  Next-Step | ForEach-Object {
    $verb, $rest = $_
    switch ($verb) {
      "setting" { }
      "note" { Say $rest }
      "wait" { Rest ([int]([double]$rest * 1000)) }
      "open" { $reply = Ask "new_tab" @{ url = $rest }; if ($reply.error) { throw $reply.error.message } }
      "key" { [FilmInput]::Chord((Keys $rest)); Rest 150 }
      "type" { [FilmInput]::Text($rest); Rest 150 }
      "click" { $at, $button = $rest -split "\s+", 2; $x, $y = $at -split ","; [FilmInput]::Click([int]$x, [int]$y, $button); Rest 150 }
      "control" { $method, $json = $rest -split "\s+", 2; $reply = Ask $method ($json | ConvertFrom-Json -AsHashtable); Say "$method $json  ->  $(if ($reply.error) { "$($reply.error.code): $($reply.error.message)" } else { $reply.result | ConvertTo-Json -Depth 4 -Compress })" }
      "state" { Say "$rest  ->  $(State)" }
      "shot" { Shot $rest }
      default { throw "no step called $verb" }
    }
  }
} catch {
  $failure = "$_"
  Say "stopped: $failure"
  Shot "stopped"
} finally {
  if ($recorder) { Rest 800; $recorder.StandardInput.Write("q"); $recorder.StandardInput.Close(); if (-not $recorder.WaitForExit(20000)) { $recorder.Kill() } }
  if ($script:proc -and -not $script:proc.HasExited) { $script:proc.Kill($true) }
  $note.Close()
  $backdrop.Close()
  [System.IO.File]::WriteAllLines((Join-Path $outRoot "steps.txt"), $log, $utf8)
  Copy-Item (Join-Path $dataDir "logs") (Join-Path $outRoot "logs") -Recurse -ErrorAction SilentlyContinue
}
if ($failure) { throw $failure }
