param(
  [Parameter(Mandatory = $true)][string]$App,
  [Parameter(Mandatory = $true)][string]$Out,
  [string]$ExpectedVersion = "",
  [int]$TimeoutSeconds = 90,
  [switch]$NoFeatures,
  [string[]]$FeaturesKnown = @(),
  [string]$ReadyFile = ""
)

$ErrorActionPreference = "Stop"

$exe = Join-Path (Resolve-Path -LiteralPath $App).Path "Ardia.exe"
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "'$App' has no Ardia.exe" }
if (-not (Test-Path -LiteralPath (Join-Path (Split-Path -Parent $exe) "ArdiaApp.dll") -PathType Leaf)) { throw "'$App' has no ArdiaApp.dll" }

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$outRoot = (Resolve-Path -LiteralPath $Out).Path
$testCopy = $null
if (-not $NoFeatures) {
  . (Join-Path $PSScriptRoot "gpui-layout.ps1")
  if (Test-PathInside $outRoot (Split-Path -Parent $exe)) { throw "-Out '$outRoot' is inside -App, so the test copy's marker would land in the build the installer packs" }
  $testCopy = New-GpuiTestCopy (Split-Path -Parent $exe) (Join-Path $outRoot "test-build") -Replace
  $exe = Join-Path $testCopy "Ardia.exe"
}
$dataDir = Join-Path $outRoot "scratch-data"
New-Item -ItemType Directory -Force -Path $dataDir | Out-Null

$utf8 = New-Object System.Text.UTF8Encoding $false
$seedSession = [ordered]@{
  version = 2
  profiles = @{
    default = @{
      id = "default"
      name = "Personal"
      color = "#007AFF"
      icon = $null
      createdAt = 1
    }
  }
  profileOrder = @("default")
  windows = @(
    @{
      id = "smoke-w1"
      profileId = "default"
      incognito = $false
      sidebarOpen = $true
      frame = @(80, 80, 1080, 720)
      createdAt = 1
      tabIds = @()
      activeTabIds = @{}
    }
  )
  windowOrder = @("smoke-w1")
  focusedWindowId = "smoke-w1"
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
    restoreSession = $true
    warnBeforeQuitting = $false
    warnBeforeClosingWindow = $false
    warnBeforeClosingLastTab = $false
  }
} | ConvertTo-Json -Depth 10
[System.IO.File]::WriteAllText((Join-Path $dataDir "session.json"), $seedSession, $utf8)

function Get-FreePort {
  $probe = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 0)
  $probe.Start()
  $free = ([System.Net.IPEndPoint]$probe.LocalEndpoint).Port
  $probe.Stop()
  return $free
}

$httpPort = Get-FreePort
$cdpPort = Get-FreePort

$http = New-Object System.Net.HttpListener
$http.Prefixes.Add("http://127.0.0.1:$httpPort/")
$http.Start()
$httpTask = $http.GetContextAsync()
$smokeUrl = "http://127.0.0.1:$httpPort/smoke"
$smokeHits = 0

function Pump-Http {
  while ($script:httpTask -and $script:httpTask.IsCompleted) {
    try {
      $ctx = $script:httpTask.GetAwaiter().GetResult()
      if ($ctx.Request.Url.AbsolutePath -eq "/smoke") {
        $script:smokeHits += 1
      }
      $body = [System.Text.Encoding]::UTF8.GetBytes("<!doctype html><html><head><title>Ardia GPUI Smoke</title></head><body>ok</body></html>")
      $ctx.Response.StatusCode = 200
      $ctx.Response.ContentType = "text/html; charset=utf-8"
      $ctx.Response.ContentLength64 = $body.Length
      $ctx.Response.OutputStream.Write($body, 0, $body.Length)
      $ctx.Response.OutputStream.Close()
    } catch {}
    if ($script:http.IsListening) {
      $script:httpTask = $script:http.GetContextAsync()
    } else {
      $script:httpTask = $null
    }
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

function Invoke-PipeRequest([System.IO.StreamWriter]$writer, [System.IO.StreamReader]$reader, [int]$id, [string]$method, [hashtable]$params) {
  $req = [ordered]@{ id = $id; method = $method; params = $params } | ConvertTo-Json -Depth 10 -Compress
  $writer.WriteLine($req)
  $writer.Flush()
  $readTask = $reader.ReadLineAsync()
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

$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$stdoutPath = Join-Path $outRoot "stdout.log"
$stderrPath = Join-Path $outRoot "stderr.log"

$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $exe
$psi.Arguments = "--no-onboarding"
$psi.WorkingDirectory = Split-Path -Parent $exe
$psi.UseShellExecute = $false
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.EnvironmentVariables["ARDIA_BACKGROUND"] = "1"
$psi.EnvironmentVariables["ARDIA_DATA_DIR"] = $dataDir
$psi.EnvironmentVariables["RUST_LOG"] = "info,ardia_app=debug"
if (-not $NoFeatures) { $psi.EnvironmentVariables["ARDIA_REMOTE_DEBUGGING_PORT"] = "$cdpPort" }

$proc = New-Object System.Diagnostics.Process
$proc.StartInfo = $psi
$started = $proc.Start()
if (-not $started) { throw "could not start $exe" }
$stdoutTask = $proc.StandardOutput.ReadToEndAsync()
$stderrTask = $proc.StandardError.ReadToEndAsync()

$results = [System.Collections.Generic.List[string]]::new()
$pipe = $null
$writer = $null
$reader = $null

try {
  $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
  $pipeName = $null
  while ((Get-Date) -lt $deadline) {
    Pump-Http
    if ($proc.HasExited) { throw "Ardia.exe exited early with code $($proc.ExitCode) before opening its GPUI control pipe" }
    $pipeName = Find-ControlPipe $dataDir $sid
    if ($pipeName) { break }
    Start-Sleep -Milliseconds 250
  }
  if (-not $pipeName) { throw "Ardia.exe did not expose a GPUI control pipe within $TimeoutSeconds s" }
  $results.Add("PASS  GPUI ArdiaApp.dll loaded and bound control pipe ($pipeName)")

  $pipe = New-Object System.IO.Pipes.NamedPipeClientStream(".", $pipeName, [System.IO.Pipes.PipeDirection]::InOut, [System.IO.Pipes.PipeOptions]::Asynchronous)
  $pipe.Connect(10000)
  $writer = New-Object System.IO.StreamWriter($pipe, $utf8, 4096, $true)
  $writer.NewLine = "`n"
  $reader = New-Object System.IO.StreamReader($pipe, $utf8, $false, 4096, $true)

  $hello = $null
  while (-not $hello) {
    try { $hello = Invoke-PipeRequest $writer $reader 1 "hello" @{ protocol = 4 } } catch { if ("$_" -notmatch "Ardia didn't answer in time" -or (Get-Date) -ge $deadline) { throw } }
  }
  if ($hello.app -ne "Ardia") { throw "hello returned app='$($hello.app)', expected Ardia" }
  if ($hello.protocol -ne 4) { throw "hello returned protocol=$($hello.protocol), expected 4" }
  if ($ExpectedVersion -and $hello.version -ne $ExpectedVersion) { throw "hello returned version='$($hello.version)', expected '$ExpectedVersion'" }
  $results.Add("PASS  hello -> Ardia $($hello.version) (protocol $($hello.protocol))")

  $status = $null
  $statusDeadline = (Get-Date).AddSeconds(30)
  while ((Get-Date) -lt $statusDeadline) {
    Pump-Http
    try { $status = Invoke-PipeRequest $writer $reader 2 "status" @{} } catch { if ("$_" -notmatch "Ardia didn't answer in time") { throw } }
    if ($status.started -and $status.windows -ge 1) { break }
    Start-Sleep -Milliseconds 250
  }
  if (-not $status -or -not $status.started -or $status.windows -lt 1) {
    throw "status did not report a started window: $($status | ConvertTo-Json -Compress)"
  }
  $results.Add("PASS  status -> started=$($status.started), windows=$($status.windows), engine=$($status.engine)")

  $opened = Invoke-PipeRequest $writer $reader 3 "new_tab" @{ url = $smokeUrl }
  if (-not $opened.tab) { throw "new_tab returned no tab id" }
  $loadDeadline = (Get-Date).AddSeconds(30)
  $loadedTab = $null
  $tabs = @()
  $reqId = 4
  while ((Get-Date) -lt $loadDeadline) {
    Pump-Http
    if ($proc.HasExited) { throw "Ardia.exe exited early with code $($proc.ExitCode) while waiting for $smokeUrl to load" }
    $tabs = @(Invoke-PipeRequest $writer $reader $reqId "list_tabs" @{})
    $reqId += 1
    $tab = $tabs | Where-Object { $_.id -eq $opened.tab } | Select-Object -First 1
    if ($tab -and $script:smokeHits -ge 1 -and $tab.title -eq "Ardia GPUI Smoke" -and -not $tab.loading) {
      $loadedTab = $tab
      break
    }
    Start-Sleep -Milliseconds 150
  }
  if (-not $loadedTab) {
    $lastTab = if ($tabs.Count) { ($tabs | Where-Object { $_.id -eq $opened.tab } | Select-Object -First 1) | ConvertTo-Json -Compress } else { "none" }
    throw "tab $($opened.tab) did not finish loading $smokeUrl (hits=$($script:smokeHits), tab=$lastTab)"
  }
  $results.Add("PASS  new_tab + list_tabs -> loaded $($loadedTab.id) ($($loadedTab.url), title='$($loadedTab.title)', hits=$($script:smokeHits), total tabs=$($tabs.Count))")

  if ($ReadyFile) { [System.IO.File]::WriteAllText($ReadyFile, "") }
  if (-not $NoFeatures) {
    $verifier = Join-Path (Split-Path -Parent $PSScriptRoot) "verify-packaged-features.mjs"
    $featuresOut = Join-Path $outRoot "features"
    $featureArgs = @($verifier, "--attach-data", $dataDir, "--cdp-port", "$cdpPort", "--platform", "windows", "--app", (Split-Path -Parent $exe), "--out", $featuresOut)
    if ($ExpectedVersion) { $featureArgs += @("--expected-version", $ExpectedVersion) }
    foreach ($id in $FeaturesKnown) { $featureArgs += @("--known", $id) }
    $savedSummary = $env:GITHUB_STEP_SUMMARY
    $env:GITHUB_STEP_SUMMARY = ""
    try {
      & node @featureArgs | ForEach-Object { Write-Host $_ }
      $featureCode = $LASTEXITCODE
    } finally {
      $env:GITHUB_STEP_SUMMARY = $savedSummary
    }
    $featureReport = Join-Path $featuresOut "features.json"
    if (Test-Path -LiteralPath $featureReport -PathType Leaf) {
      $report = Get-Content -LiteralPath $featureReport -Raw | ConvertFrom-Json
      foreach ($result in $report.results) { $results.Add(("{0,-5} feature {1}: {2}" -f $result.status, $result.id, $result.detail)) }
    }
    if ($proc.HasExited) { throw "Ardia.exe exited early with code $($proc.ExitCode) during the packaged feature checks" }
    if ($featureCode -ne 0) { throw "packaged feature checks failed (exit $featureCode, features\features.md)" }
  }

  $quit = Invoke-PipeRequest $writer $reader $reqId "quit" @{}
  if (-not $quit.quitting) { throw "quit did not return quitting=true" }
  $exitDeadline = (Get-Date).AddSeconds(30)
  while (-not $proc.HasExited -and (Get-Date) -lt $exitDeadline) {
    Pump-Http
    Start-Sleep -Milliseconds 200
  }
  if (-not $proc.HasExited) { throw "Ardia.exe did not exit within 30 s after quit" }
  if ($proc.ExitCode -ne 0) { throw "Ardia.exe exited with code $($proc.ExitCode) after quit" }
  $results.Add("PASS  quit -> exited cleanly with code 0")

  $launchLog = Join-Path $dataDir "logs\launch.log"
  if (Test-Path -LiteralPath $launchLog -PathType Leaf) {
    $logText = Get-Content -LiteralPath $launchLog -Raw
    if ($logText -match "app start failed") { throw "launch.log recorded an app start failure" }
  }
  $results.Add("PASS  no app start failure in launch.log")
} catch {
  $results.Add("FAIL  $($_.Exception.Message)")
  throw
} finally {
  if ($writer) { try { $writer.Dispose() } catch {} }
  if ($reader) { try { $reader.Dispose() } catch {} }
  if ($pipe) { try { $pipe.Dispose() } catch {} }
  if ($http -and $http.IsListening) { try { $http.Stop(); $http.Close() } catch {} }
  if ($proc -and -not $proc.HasExited) {
    try { $proc.Kill($true) } catch {}
    try { $proc.WaitForExit(5000) | Out-Null } catch {}
  }
  try {
    if ($stdoutTask.Wait(3000)) { [System.IO.File]::WriteAllText($stdoutPath, $stdoutTask.Result, $utf8) }
    if ($stderrTask.Wait(3000)) { [System.IO.File]::WriteAllText($stderrPath, $stderrTask.Result, $utf8) }
  } catch {}
  if ($testCopy) {
    $removed = $false
    for ($attempt = 0; $attempt -lt 20 -and -not $removed; $attempt++) {
      try { Remove-GpuiTestCopy $testCopy; $removed = $true } catch { Start-Sleep -Milliseconds 500 }
    }
    if (-not $removed) { $results.Add("INFO  the test copy at $testCopy stays: a process still holds it") }
  }
  $sessionPath = Join-Path $dataDir "session.json"
  if (Test-Path -LiteralPath $sessionPath -PathType Leaf) {
    try {
      $saved = Get-Content -LiteralPath $sessionPath -Raw | ConvertFrom-Json
      $results.Add("INFO  session after the run: cliControl=$($saved.settings.cliControl), chosen=$(@($saved.settingsMeta.chosen) -join ','), inferred=$(@($saved.settingsMeta.inferred) -join ',')")
    } catch {
      $results.Add("INFO  session after the run is unreadable: $($_.Exception.Message)")
    }
  }
  $summary = @("### Windows GPUI smoke", '```') + $results + @('```')
  [System.IO.File]::WriteAllText((Join-Path $outRoot "smoke-gpui.md"), ($summary -join "`n") + "`n", $utf8)
  foreach ($line in $results) { Write-Host $line }
  $launchLog = Join-Path $dataDir "logs\launch.log"
  if (Test-Path -LiteralPath $launchLog -PathType Leaf) {
    Write-Host "--- launch.log ---"
    Get-Content -LiteralPath $launchLog | Select-Object -Last 60 | ForEach-Object { Write-Host $_ }
  }
  if (Test-Path -LiteralPath $stderrPath -PathType Leaf) {
    $errLines = @(Get-Content -LiteralPath $stderrPath | Select-Object -Last 60)
    if ($errLines.Count) {
      Write-Host "--- stderr (tail) ---"
      $errLines | ForEach-Object { Write-Host $_ }
    }
  }
}
