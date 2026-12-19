param(
  [Parameter(Mandatory = $true)][ValidateSet("x64", "arm64")][string]$Cpu,
  [string]$Out = "",
  [string]$CoreDir = ""
)

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$core = if ($CoreDir) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($CoreDir) } else { Join-Path $root "packages\core-rs" }
$resolvedOut = if ($Out) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out) } else { "" }
$targets = @{
  x64 = "x86_64-pc-windows-msvc"
  arm64 = "aarch64-pc-windows-msvc"
}
$target = $targets[$Cpu]

$separator = [System.IO.Path]::PathSeparator
$previousPath = $env:PATH

function Use-RustupToolchain([string]$Dir) {
  $named = @(& rustup which cargo)
  $code = $LASTEXITCODE
  $cargoBin = if ($named.Count) { "$($named[-1])".Trim() } else { "" }
  if ($code -ne 0) { throw "update-verify.ps1: rustup couldn't name the cargo of the toolchain pinned for $Dir (rustup which cargo exited $code)" }
  if (-not $cargoBin -or -not [System.IO.Path]::IsPathRooted($cargoBin) -or -not (Test-Path -LiteralPath $cargoBin -PathType Leaf)) {
    throw "update-verify.ps1: rustup which cargo gave '$cargoBin', not an executable"
  }
  $env:PATH = (Split-Path -Parent $cargoBin) + $separator + $env:PATH
}

Push-Location $core
try {
  if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
    $rustupDirs = @($(if ($env:CARGO_HOME) { Join-Path $env:CARGO_HOME "bin" }), $(if ($env:USERPROFILE) { Join-Path $env:USERPROFILE ".cargo\bin" })) | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Container) }
    foreach ($dir in $rustupDirs) {
      if (Get-Command rustup -ErrorAction SilentlyContinue) { break }
      $env:PATH = if ($env:PATH) { $env:PATH + $separator + $dir } else { $dir }
    }
  }
  if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
    throw "update-verify.ps1: rustup isn't on PATH, in `$env:CARGO_HOME\bin or ~\.cargo\bin; install Rust with rustup (https://rustup.rs)"
  }
  Use-RustupToolchain $core
  & rustup target add $target | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "update-verify.ps1: rustup target add $target failed with $LASTEXITCODE" }
  $previousFlags = $env:RUSTFLAGS
  $env:RUSTFLAGS = if ($previousFlags) { "$previousFlags -C target-feature=+crt-static" } else { "-C target-feature=+crt-static" }
  try {
    & cargo build --locked --release --quiet -p ardia-update-verify --target $target
    if ($LASTEXITCODE -ne 0) { throw "cargo build ardia-update-verify failed with $LASTEXITCODE" }
  } finally {
    $env:RUSTFLAGS = $previousFlags
  }
  $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $core "target" }
  if (-not [System.IO.Path]::IsPathRooted($targetDir)) { $targetDir = Join-Path $core $targetDir }
  $binary = Join-Path $targetDir "$target\release\ardia-update-verify.exe"
  if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { throw "update-verify.ps1: cargo built no $binary" }
  if ($resolvedOut) {
    New-Item -ItemType Directory -Force -Path $resolvedOut | Out-Null
    $dest = Join-Path (Resolve-Path -LiteralPath $resolvedOut).Path "ardia-update-verify.exe"
    Copy-Item -LiteralPath $binary -Destination $dest -Force
    $binary = $dest
  }
  Write-Output $binary
} finally {
  $env:PATH = $previousPath
  Pop-Location
}
