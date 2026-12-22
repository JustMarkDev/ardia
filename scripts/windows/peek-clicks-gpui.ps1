param(
  [Parameter(Mandatory = $true)][string]$App,
  [Parameter(Mandatory = $true)][string]$Out,
  [int]$TimeoutSeconds = 90
)

$ErrorActionPreference = "Stop"

$exe = Join-Path (Resolve-Path -LiteralPath $App).Path "Ardia.exe"
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "'$App' has no Ardia.exe" }

Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class PeekInput {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct INPUTUNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public INPUTUNION u; }
  delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);

  [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumProc proc, IntPtr lparam);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder name, int size);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
  [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hwnd);
  [DllImport("user32.dll")] static extern bool SetProcessDPIAware();

  static readonly ushort[] Modifiers = { 0x10, 0x11, 0x12 };

  public static void DpiAware() { SetProcessDPIAware(); }

  public static RECT PageRect(int pid) {
    var best = new RECT();
    long bestArea = 0;
    var found = IntPtr.Zero;
    EnumWindows((top, _) => {
      uint owner;
      GetWindowThreadProcessId(top, out owner);
      if (owner != pid || !IsWindowVisible(top)) return true;
      EnumChildWindows(top, (child, __) => {
        var name = new StringBuilder(64);
        GetClassNameW(child, name, name.Capacity);
        if (name.ToString() != "Chrome_RenderWidgetHostHWND" || !IsWindowVisible(child)) return true;
        RECT rect;
        GetWindowRect(child, out rect);
        long area = (long)(rect.Right - rect.Left) * (rect.Bottom - rect.Top);
        if (area > bestArea) { bestArea = area; best = rect; found = child; }
        return true;
      }, IntPtr.Zero);
      return true;
    }, IntPtr.Zero);
    if (found != IntPtr.Zero) SetForegroundWindow(GetAncestor(found, 3));
    return best;
  }

  static INPUT Key(ushort vk, bool up) {
    var input = new INPUT { type = 1 };
    input.u.ki = new KEYBDINPUT { wVk = vk, dwFlags = up ? 2u : 0u };
    return input;
  }

  static INPUT Button(bool up) {
    var input = new INPUT { type = 0 };
    input.u.mi = new MOUSEINPUT { dwFlags = up ? 4u : 2u };
    return input;
  }

  static uint Send(INPUT input) {
    uint sent = SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT)));
    System.Threading.Thread.Sleep(25);
    return sent;
  }

  public static void ReleaseAll() {
    Send(Button(true));
    foreach (var key in Modifiers) Send(Key(key, true));
  }

  public static uint Click(int x, int y, ushort[] keys) {
    SetCursorPos(x, y);
    System.Threading.Thread.Sleep(30);
    uint sent = 0;
    try {
      foreach (var key in keys) sent += Send(Key(key, false));
      sent += Send(Button(false));
      sent += Send(Button(true));
      for (int i = keys.Length - 1; i >= 0; i--) sent += Send(Key(keys[i], true));
    } finally {
      ReleaseAll();
    }
    return sent;
  }
}
"@

[PeekInput]::DpiAware()

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$outRoot = (Resolve-Path -LiteralPath $Out).Path
$dataDir = Join-Path ([System.IO.Path]::GetTempPath()) "ardia-peek-$([guid]::NewGuid().ToString('N'))"
$utf8 = New-Object System.Text.UTF8Encoding $false
$downloads = Join-Path $env:USERPROFILE "Downloads"

$linksPage = "<!doctype html><html><head><title>Peek Links</title><style>html,body{margin:0;height:100%;background:#fff}a{display:block;height:50vh;background:#cde}</style></head><body><a href=`"/target`">target</a></body></html>"
$targetPage = "<!doctype html><html><head><title>Peek Target</title></head><body>target</body></html>"
$keyCodes = @{ shift = [uint16]0x10; ctrl = [uint16]0x11; alt = [uint16]0x12 }

$script:http = $null
$script:httpTask = $null
$script:proc = $null
$script:writer = $null
$script:reader = $null
$script:requestId = 0
$pipe = $null
$stdoutTask = $null
$stderrTask = $null
$results = [System.Collections.Generic.List[string]]::new()

function Pump-Http {
  while ($script:httpTask -and $script:httpTask.IsCompleted) {
    try {
      $ctx = $script:httpTask.GetAwaiter().GetResult()
      $page = switch ($ctx.Request.Url.AbsolutePath) {
        "/target" { $targetPage }
        "/links-elsewhere" { $linksPage.Replace("/target", "$elsewhere/target") }
        default { $linksPage }
      }
      $body = [System.Text.Encoding]::UTF8.GetBytes($page)
      $ctx.Response.StatusCode = 200
      $ctx.Response.ContentType = "text/html; charset=utf-8"
      $ctx.Response.ContentLength64 = $body.Length
      $ctx.Response.OutputStream.Write($body, 0, $body.Length)
      $ctx.Response.OutputStream.Close()
    } catch {}
    $script:httpTask = if ($script:http.IsListening) { $script:http.GetContextAsync() } else { $null }
  }
}

function Wait-Pumping([int]$milliseconds) {
  $until = (Get-Date).AddMilliseconds($milliseconds)
  while ((Get-Date) -lt $until) {
    Pump-Http
    Start-Sleep -Milliseconds 25
  }
}

function Find-ControlPipe([string]$dir, [string]$sid) {
  $pipesFile = Join-Path $dir "ardia.pipes"
  if (-not (Test-Path -LiteralPath $pipesFile -PathType Leaf)) { return $null }
  $slot = (Get-Content -LiteralPath $pipesFile -ErrorAction SilentlyContinue | Where-Object { $_.Trim().Length -eq 32 } | Select-Object -First 1)
  if (-not $slot) { return $null }
  $slot = $slot.Trim()
  $prefix = "\\.\pipe\ardia-control-$sid-"
  $suffix = "-$slot"
  $match = [System.IO.Directory]::GetFiles("\\.\pipe\") | Where-Object {
    $_.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase) -and $_.EndsWith($suffix, [System.StringComparison]::OrdinalIgnoreCase)
  } | Select-Object -First 1
  if (-not $match) { return $null }
  return $match.Substring("\\.\pipe\".Length)
}

function Invoke-Control([string]$method, [hashtable]$params) {
  $script:requestId += 1
  $req = [ordered]@{ id = $script:requestId; method = $method; params = $params } | ConvertTo-Json -Depth 10 -Compress
  $script:writer.WriteLine($req)
  $script:writer.Flush()
  $readTask = $script:reader.ReadLineAsync()
  $deadline = (Get-Date).AddSeconds(20)
  while (-not $readTask.IsCompleted) {
    Pump-Http
    if ((Get-Date) -gt $deadline) { throw "control pipe timed out waiting for reply to $method" }
    $null = $readTask.Wait(50)
  }
  $line = $readTask.GetAwaiter().GetResult()
  if (-not $line) { throw "control pipe closed while waiting for reply to $method" }
  $reply = $line | ConvertFrom-Json
  if ($reply.error) { throw "control method $method failed: $($reply.error.code) - $($reply.error.message)" }
  return $reply.result
}

function All-Tabs { return @(Invoke-Control "list_tabs" @{}) }

function Find-Tab([string]$id) {
  return All-Tabs | Where-Object { $_.id -eq $id } | Select-Object -First 1
}

function Peek-Over([string]$tab) {
  return @(Invoke-Control "peek.list" @{}) | Where-Object { $_.source -eq $tab } | Select-Object -First 1
}

function Downloaded-Targets {
  if (-not (Test-Path -LiteralPath $downloads -PathType Container)) { return @() }
  return @(Get-ChildItem -LiteralPath $downloads -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -like "target*" } | ForEach-Object { $_.FullName })
}

function Open-Links([string]$path) {
  $opened = Invoke-Control "new_tab" @{ url = "$base/$($path)?n=$([guid]::NewGuid().ToString('N'))" }
  if (-not $opened.tab) { throw "new_tab returned no tab id" }
  $deadline = (Get-Date).AddSeconds(30)
  while ((Get-Date) -lt $deadline) {
    if ($script:proc.HasExited) { throw "Ardia.exe exited with code $($script:proc.ExitCode)" }
    $tab = Find-Tab $opened.tab
    if ($tab -and $tab.title -eq "Peek Links" -and -not $tab.loading) {
      $rect = [PeekInput]::PageRect($script:proc.Id)
      if (($rect.Right - $rect.Left) -ge 100 -and ($rect.Bottom - $rect.Top) -ge 100) {
        Wait-Pumping 250
        return $opened.tab
      }
    }
    Wait-Pumping 80
  }
  throw "tab $($opened.tab) did not load the links page"
}

function Send-Click([string[]]$keys, [string]$where) {
  $rect = [PeekInput]::PageRect($script:proc.Id)
  $width = $rect.Right - $rect.Left
  $height = $rect.Bottom - $rect.Top
  if ($width -lt 100 -or $height -lt 100) { throw "no visible page to click (page rect $($rect.Left),$($rect.Top),$($rect.Right),$($rect.Bottom))" }
  $x = $rect.Left + [int]($width / 2)
  $y = if ($where -eq "link") { $rect.Top + [int]($height / 4) } else { $rect.Top + [int]($height * 0.85) }
  $codes = [uint16[]]@($keys | ForEach-Object { $keyCodes[$_] })
  $sent = [PeekInput]::Click($x, $y, $codes)
  $expected = 2 + 2 * $codes.Count
  if ($sent -ne $expected) { throw "SendInput sent $sent of $expected events" }
}

function Run-Case([string]$modifier, [string[]]$keys, [string]$expect, [switch]$OtherSite, [switch]$Pinned) {
  $label = "peek=$modifier, $(if ($keys.Count) { $keys -join '+' } else { 'plain' }) click$(if ($OtherSite) { ' to another site' })$(if ($Pinned) { ' in a pinned tab' })"
  Invoke-Control "settings.set" @{ values = @{ peekModifier = $modifier } } | Out-Null
  $target = "$(if ($OtherSite) { $elsewhere } else { $base })/target"
  $tab = Open-Links $(if ($OtherSite) { "links-elsewhere" } else { "links" })
  if ($Pinned) {
    Invoke-Control "run" @{ command = "togglePinnedRow" } | Out-Null
    $pinDeadline = (Get-Date).AddSeconds(5)
    while (-not (Find-Tab $tab).pinned -and (Get-Date) -lt $pinDeadline) { Wait-Pumping 80 }
    if (-not (Find-Tab $tab).pinned) { throw "$label could not pin the tab" }
    Wait-Pumping 300
  }
  Send-Click @() "blank"
  Wait-Pumping 150
  $tabsBefore = (All-Tabs).Count
  $downloadsBefore = Downloaded-Targets
  Send-Click $keys "link"
  $negative = $expect -eq "stay" -or $expect -eq "noPeek"
  $deadline = if ($negative) { (Get-Date).AddMilliseconds(1500) } else { (Get-Date).AddSeconds(10) }
  $peek = $null
  $page = $null
  $tabsNow = $tabsBefore
  while ((Get-Date) -lt $deadline) {
    $peek = Peek-Over $tab
    $page = Find-Tab $tab
    $tabsNow = (All-Tabs).Count
    if ($expect -eq "peek" -and $peek) { break }
    if ($expect -eq "navigate" -and $page -and $page.url -eq $target) { break }
    if ($expect -eq "newTab" -and $tabsNow -gt $tabsBefore) { break }
    if ($negative -and ($peek -or ($page -and $page.url -notlike "*/links*") -or ($expect -eq "stay" -and $tabsNow -ne $tabsBefore))) { break }
    Wait-Pumping 80
  }
  if (-not $negative) { Wait-Pumping 150 }
  $peek = Peek-Over $tab
  $page = Find-Tab $tab
  $tabsNow = (All-Tabs).Count
  $newDownloads = @(Downloaded-Targets | Where-Object { $downloadsBefore -notcontains $_ })
  $shown = "peek=$(if ($peek) { $peek.url } else { 'none' }), tab url=$(if ($page) { $page.url } else { 'gone' }), tabs $tabsBefore->$tabsNow, downloads=$($newDownloads.Count)"
  $stayed = $page -and $page.url -like "*/links*"
  switch ($expect) {
    "peek" {
      if (-not $peek -or $peek.url -ne $target) { throw "$label opened no peek of $target ($shown)" }
      if (-not $stayed) { throw "$label moved the page as well as peeking ($shown)" }
      if ($tabsNow -ne $tabsBefore) { throw "$label opened a tab as well as peeking ($shown)" }
    }
    "navigate" {
      if ($peek) { throw "$label opened a peek ($shown)" }
      if (-not $page -or $page.url -ne $target) { throw "$label did not follow the link, so the click never landed ($shown)" }
    }
    "newTab" {
      if ($peek) { throw "$label opened a peek ($shown)" }
      if (-not $stayed) { throw "$label moved the page instead of opening the link elsewhere ($shown)" }
      if ($tabsNow -le $tabsBefore) { throw "$label opened no new tab or window ($shown)" }
    }
    "noPeek" {
      if ($peek) { throw "$label opened a peek ($shown)" }
      if (-not $stayed) { throw "$label moved the page ($shown)" }
    }
    "stay" {
      if ($peek) { throw "$label opened a peek ($shown)" }
      if (-not $stayed) { throw "$label moved the page ($shown)" }
      if ($tabsNow -ne $tabsBefore) { throw "$label opened a tab ($shown)" }
    }
  }
  $results.Add("PASS  $label -> $expect ($shown)")
  if ($peek) { Invoke-Control "peek.close" @{ tab = $tab } | Out-Null }
  if (Find-Tab $tab) { Invoke-Control "close_tab" @{ tab = $tab } | Out-Null }
  Wait-Pumping 100
}

try {
  New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
  $seedSession = [ordered]@{
    version = 2
    profiles = @{ default = @{ id = "default"; name = "Personal"; color = "#007AFF"; icon = $null; createdAt = 1 } }
    profileOrder = @("default")
    windows = @(
      @{
        id = "peek-w1"
        profileId = "default"
        incognito = $false
        sidebarOpen = $true
        frame = @(0, 0, 1000, 700)
        createdAt = 1
        tabIds = @()
        activeTabIds = @{}
      }
    )
    windowOrder = @("peek-w1")
    focusedWindowId = "peek-w1"
    tabs = @()
    groups = @()
    splits = @()
    closedTabs = @()
    closedWindows = @()
    closedGroups = @()
    cleanedTabs = @()
    settings = @{
      defaultProfileId = "default"
      onboardingCompleted = $true
      cliControl = $true
      restoreSession = $false
      warnBeforeQuitting = $false
      warnBeforeClosingWindow = $false
      warnBeforeClosingLastTab = $false
    }
  } | ConvertTo-Json -Depth 10
  [System.IO.File]::WriteAllText((Join-Path $dataDir "session.json"), $seedSession, $utf8)

  $listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 0)
  $listener.Start()
  $httpPort = ([System.Net.IPEndPoint]$listener.LocalEndpoint).Port
  $listener.Stop()
  $base = "http://127.0.0.1:$httpPort"
  $elsewhere = "http://localhost:$httpPort"
  $script:http = New-Object System.Net.HttpListener
  $script:http.Prefixes.Add("$base/")
  $script:http.Prefixes.Add("$elsewhere/")
  $script:http.Start()
  $script:httpTask = $script:http.GetContextAsync()

  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $exe
  $psi.Arguments = "--no-onboarding"
  $psi.WorkingDirectory = Split-Path -Parent $exe
  $psi.UseShellExecute = $false
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $psi.EnvironmentVariables["ARDIA_DATA_DIR"] = $dataDir
  $psi.EnvironmentVariables["RUST_LOG"] = "info,ardia_app=debug"
  $psi.EnvironmentVariables.Remove("ARDIA_BACKGROUND")
  $psi.EnvironmentVariables.Remove("ARDIA_TEST_INPUT")
  $script:proc = New-Object System.Diagnostics.Process
  $script:proc.StartInfo = $psi
  if (-not $script:proc.Start()) { throw "could not start $exe" }
  $stdoutTask = $script:proc.StandardOutput.ReadToEndAsync()
  $stderrTask = $script:proc.StandardError.ReadToEndAsync()

  $sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
  $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
  $pipeName = $null
  while ((Get-Date) -lt $deadline) {
    Pump-Http
    if ($script:proc.HasExited) { throw "Ardia.exe exited early with code $($script:proc.ExitCode)" }
    $pipeName = Find-ControlPipe $dataDir $sid
    if ($pipeName) { break }
    Start-Sleep -Milliseconds 100
  }
  if (-not $pipeName) { throw "Ardia.exe did not expose a control pipe within $TimeoutSeconds s" }

  $pipe = New-Object System.IO.Pipes.NamedPipeClientStream(".", $pipeName, [System.IO.Pipes.PipeDirection]::InOut, [System.IO.Pipes.PipeOptions]::Asynchronous)
  $pipe.Connect(10000)
  $script:writer = New-Object System.IO.StreamWriter($pipe, $utf8, 4096, $true)
  $script:writer.NewLine = "`n"
  $script:reader = New-Object System.IO.StreamReader($pipe, $utf8, $false, 4096, $true)

  $hello = $null
  while (-not $hello) {
    try { $hello = Invoke-Control "hello" @{ protocol = 4 } } catch { if ("$_" -notmatch "Ardia didn't answer in time" -or (Get-Date) -ge $deadline) { throw } }
  }
  if ($hello.app -ne "Ardia") { throw "hello returned app='$($hello.app)'" }
  $statusDeadline = (Get-Date).AddSeconds(30)
  $status = $null
  while ((Get-Date) -lt $statusDeadline) {
    try { $status = Invoke-Control "status" @{} } catch { if ("$_" -notmatch "Ardia didn't answer in time") { throw } }
    if ($status.started -and $status.windows -ge 1) { break }
    Wait-Pumping 100
  }
  if (-not $status.started) { throw "status did not report a started window" }

  Run-Case "shift" @() "navigate"
  Run-Case "shift" @("shift") "peek"
  Run-Case "shift" @("ctrl") "noPeek"
  Run-Case "shift" @() "navigate" -OtherSite
  Run-Case "shift" @() "peek" -OtherSite -Pinned
  Run-Case "shift" @() "navigate" -Pinned
  Run-Case "alt" @() "navigate"
  Run-Case "alt" @("alt") "peek"
  Run-Case "off" @() "navigate"
  Run-Case "off" @("ctrl") "noPeek"
  Run-Case "off" @("alt") "stay"
  Run-Case "off" @("shift") "noPeek"

  Invoke-Control "quit" @{} | Out-Null
  $exitDeadline = (Get-Date).AddSeconds(30)
  while (-not $script:proc.HasExited -and (Get-Date) -lt $exitDeadline) { Wait-Pumping 100 }
} catch {
  $results.Add("FAIL  $($_.Exception.Message)")
  throw
} finally {
  try {
    try { [PeekInput]::ReleaseAll() } catch {}
    if ($script:writer) { try { $script:writer.Dispose() } catch {} }
    if ($script:reader) { try { $script:reader.Dispose() } catch {} }
    if ($pipe) { try { $pipe.Dispose() } catch {} }
    if ($script:http -and $script:http.IsListening) { try { $script:http.Stop(); $script:http.Close() } catch {} }
    try {
      if ($script:proc -and -not $script:proc.HasExited) {
        $script:proc.Kill($true)
        $script:proc.WaitForExit(5000) | Out-Null
      }
    } catch {}
    try {
      if ($stdoutTask -and $stdoutTask.Wait(3000)) { [System.IO.File]::WriteAllText((Join-Path $outRoot "stdout.log"), $stdoutTask.Result, $utf8) }
      if ($stderrTask -and $stderrTask.Wait(3000)) { [System.IO.File]::WriteAllText((Join-Path $outRoot "stderr.log"), $stderrTask.Result, $utf8) }
    } catch {}
    try {
      $launchLog = Join-Path $dataDir "logs\launch.log"
      if (Test-Path -LiteralPath $launchLog -PathType Leaf) { Copy-Item -LiteralPath $launchLog -Destination (Join-Path $outRoot "launch.log") -Force }
    } catch {}
    try {
      $summary = @("### Windows GPUI Peek clicks", '```') + $results + @('```')
      [System.IO.File]::WriteAllText((Join-Path $outRoot "peek-clicks.md"), ($summary -join "`n") + "`n", $utf8)
    } catch {}
    foreach ($line in $results) { Write-Host $line }
    foreach ($log in @((Join-Path $outRoot "stderr.log"), (Join-Path $outRoot "launch.log"))) {
      try {
        if (Test-Path -LiteralPath $log -PathType Leaf) {
          $linkLines = @(Get-Content -LiteralPath $log | Where-Object { $_ -match "peek|openWindow|ardia links|link" } | Select-Object -Last 60)
          if ($linkLines.Count) {
            Write-Host "--- link lines in $(Split-Path -Leaf $log) ---"
            $linkLines | ForEach-Object { Write-Host $_ }
          }
        }
      } catch {}
    }
  } finally {
    $removeDeadline = (Get-Date).AddSeconds(5)
    while ((Test-Path -LiteralPath $dataDir) -and (Get-Date) -lt $removeDeadline) {
      Remove-Item -LiteralPath $dataDir -Recurse -Force -ErrorAction SilentlyContinue
      if (Test-Path -LiteralPath $dataDir) { Start-Sleep -Milliseconds 200 }
    }
  }
}
