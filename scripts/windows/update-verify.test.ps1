$ErrorActionPreference = "Stop"

$failures = @()

function Check([string]$Name, $Expected, $Actual) {
  if ("$Expected" -eq "$Actual") { Write-Host "pass: $Name" } else { $script:failures += "$Name`: expected '$Expected', got '$Actual'" }
}

function Write-Cmd([string]$Path, [string[]]$Lines) {
  [System.IO.File]::WriteAllText($Path, ((@("@echo off") + $Lines) -join "`r`n") + "`r`n")
}

function Write-FakeRust([string]$Dir, [string]$Label, [string]$Log) {
  New-Item -ItemType Directory -Force -Path $Dir | Out-Null
  Write-Cmd (Join-Path $Dir "cargo.cmd") @(">>`"$Log`" echo $Label`:cargo %*", ">>`"$Log`" echo $Label`:strip=%CARGO_PROFILE_RELEASE_STRIP%", "exit /b 0")
  Join-Path $Dir "cargo.cmd"
}

function Write-FakeRustup([string]$Dir, [string]$WhichCargo, [int]$WhichExit, [string]$Log) {
  New-Item -ItemType Directory -Force -Path $Dir | Out-Null
  Write-Cmd (Join-Path $Dir "rustup.cmd") @(
    ">>`"$Log`" echo rustup %*",
    "if `"%1`"==`"which`" (",
    $(if ($WhichCargo) { "  echo $WhichCargo" } else { "  rem" }),
    "  exit /b $WhichExit",
    ")",
    "exit /b 0"
  )
}

function Read-Log([string]$Log) {
  if (Test-Path -LiteralPath $Log) { (Get-Content -LiteralPath $Log) -join "`n" } else { "" }
}

$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ("ardia-update-verify-test-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $scratch | Out-Null
$savedPath = $env:PATH
$savedTargetDir = $env:CARGO_TARGET_DIR
$savedCargoHome = $env:CARGO_HOME
$systemPath = Join-Path $env:SystemRoot "System32"
try {
  $caller = Join-Path $scratch "caller"
  $fakeCore = Join-Path $scratch "fake-core"
  $fakeTarget = Join-Path $fakeCore "target\x86_64-pc-windows-msvc\release"
  New-Item -ItemType Directory -Force -Path $caller, $fakeCore, $fakeTarget | Out-Null
  [System.IO.File]::WriteAllBytes((Join-Path $fakeTarget "ardia-update-verify.exe"), [byte[]](0x4d, 0x5a, 0x90, 0x00))
  [System.IO.File]::WriteAllBytes((Join-Path $fakeTarget "ardia_update_verify.pdb"), [byte[]](0x4d, 0x69, 0x63, 0x72))
  Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
  Remove-Item Env:CARGO_PROFILE_RELEASE_STRIP -ErrorAction SilentlyContinue

  $log = Join-Path $scratch "pinned.log"
  $toolchainCargo = Write-FakeRust (Join-Path $scratch "rustup-home\toolchains\pinned\bin") "toolchain" $log
  $rustupBin = Join-Path $scratch "rustup-bin"
  Write-FakeRustup $rustupBin $toolchainCargo 0 $log
  $standalone = Join-Path $scratch "standalone-bin"
  Write-FakeRust $standalone "standalone" $log | Out-Null
  $env:PATH = "$standalone;$rustupBin;$savedPath"
  $before = $env:PATH

  Push-Location $caller
  try {
    $relativeOut = "ArdiaGPUI\update-verify"
    $copied = & (Join-Path $PSScriptRoot "update-verify.ps1") -Cpu x64 -Out $relativeOut -CoreDir $fakeCore
    $expected = Join-Path $caller "$relativeOut\ardia-update-verify.exe"
    $wrong = Join-Path $fakeCore "$relativeOut\ardia-update-verify.exe"
    Check "relative -Out returns the caller-relative destination" $expected $copied
    Check "relative -Out copies ardia-update-verify.exe under the caller directory" $true (Test-Path -LiteralPath $expected -PathType Leaf)
    Check "relative -Out does not write under packages/core-rs" $false (Test-Path -LiteralPath $wrong -PathType Leaf)
    Check "relative -Out keeps ardia_update_verify.pdb beside the copied exe" $true (Test-Path -LiteralPath (Join-Path $caller "$relativeOut\ardia_update_verify.pdb") -PathType Leaf)
  } finally {
    Pop-Location
  }
  $calls = Read-Log $log
  Check "the pinned toolchain's cargo builds over a standalone cargo earlier on PATH" $true ($calls -match "(?m)^toolchain:cargo build --locked --release --quiet -p ardia-update-verify --target x86_64-pc-windows-msvc\s*$")
  Check "the standalone cargo earlier on PATH never runs" $false ($calls -match "(?m)^standalone:")
  Check "the verifier links with /DEBUG (CARGO_PROFILE_RELEASE_STRIP=none)" $true ($calls -match "(?m)^toolchain:strip=none\s*$")
  Check "the caller's CARGO_PROFILE_RELEASE_STRIP is restored" $true ($null -eq $env:CARGO_PROFILE_RELEASE_STRIP)
  Check "rustup names the pinned cargo before adding the target" $true ($calls -match "(?s)rustup which cargo.*rustup target add x86_64-pc-windows-msvc")
  Check "the caller's PATH is restored" $before $env:PATH

  $homeLog = Join-Path $scratch "cargo-home.log"
  $homeCargo = Write-FakeRust (Join-Path $scratch "home-toolchain\bin") "toolchain" $homeLog
  Write-FakeRustup (Join-Path $scratch "cargo-home\bin") $homeCargo 0 $homeLog
  $env:CARGO_HOME = Join-Path $scratch "cargo-home"
  $env:PATH = $systemPath
  $built = & (Join-Path $PSScriptRoot "update-verify.ps1") -Cpu x64 -CoreDir $fakeCore
  Check "rustup is found in CARGO_HOME\bin when PATH lacks it" (Join-Path $fakeTarget "ardia-update-verify.exe") $built
  Check "the CARGO_HOME rustup's pinned cargo builds" $true ((Read-Log $homeLog) -match "(?m)^toolchain:cargo build ")

  Remove-Item -LiteralPath (Join-Path $fakeTarget "ardia_update_verify.pdb") -Force
  $env:PATH = $systemPath
  $message = ""
  try { & (Join-Path $PSScriptRoot "update-verify.ps1") -Cpu x64 -CoreDir $fakeCore | Out-Null } catch { $message = "$_" }
  Check "a verifier built without its PDB stops with a clear error" $true ($message -like "*without /DEBUG*ardia_update_verify.pdb*")

  foreach ($case in @(
    @{ Name = "a failing rustup which cargo"; Cargo = $toolchainCargo; Exit = 1; Error = "rustup couldn't name the cargo" },
    @{ Name = "an empty rustup which cargo"; Cargo = ""; Exit = 0; Error = "not an executable" },
    @{ Name = "a rustup which cargo naming a missing file"; Cargo = (Join-Path $scratch "nowhere\cargo.exe"); Exit = 0; Error = "not an executable" }
  )) {
    $caseLog = Join-Path $scratch ("case-" + [guid]::NewGuid().ToString("N") + ".log")
    $caseBin = Join-Path $scratch ("case-bin-" + [guid]::NewGuid().ToString("N"))
    Write-FakeRustup $caseBin $case.Cargo $case.Exit $caseLog
    Write-FakeRust $standalone "standalone" $caseLog | Out-Null
    $env:PATH = "$standalone;$caseBin;$systemPath"
    $message = ""
    try { & (Join-Path $PSScriptRoot "update-verify.ps1") -Cpu x64 -CoreDir $fakeCore | Out-Null } catch { $message = "$_" }
    Check "$($case.Name) stops with a clear error" $true ($message -like "*$($case.Error)*")
    Check "$($case.Name) never builds with the standalone cargo" $false ((Read-Log $caseLog) -match "(?m)^standalone:")
  }
} finally {
  $env:PATH = $savedPath
  if ($null -eq $savedTargetDir) { Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue } else { $env:CARGO_TARGET_DIR = $savedTargetDir }
  if ($null -eq $savedCargoHome) { Remove-Item Env:CARGO_HOME -ErrorAction SilentlyContinue } else { $env:CARGO_HOME = $savedCargoHome }
  Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures.Count) {
  $failures | ForEach-Object { Write-Host "::error::$_" }
  exit 1
}
Write-Host "update-verify.ps1 path checks passed."
