param(
  [Parameter(Mandatory = $true)][string]$Source,
  [Parameter(Mandatory = $true)][string]$Out,
  [Parameter(Mandatory = $true)][ValidateSet("x64", "arm64")][string]$Cpu,
  [string]$Version = "",
  [switch]$FastCompression
)

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "gpui-layout.ps1")
. (Join-Path $PSScriptRoot "inno-compiler.ps1")

$compiler = @{
  Version = "6.7.4"
  Url = "https://github.com/jrsoftware/issrc/releases/download/is-6_7_4/innosetup-6.7.4.exe"
  Sha256 = "a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c"
}
$allowed = @{ x64 = "x64compatible"; arm64 = "arm64" }
$repository = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)

function Install-Compiler([string]$installed, [string]$scratch) {
  $setup = Join-Path $scratch "innosetup.exe"
  Invoke-WebRequest -UseBasicParsing -Uri $compiler.Url -OutFile $setup
  $hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($hash -ne $compiler.Sha256) { throw "Inno Setup $($compiler.Version) has SHA-256 $hash, not $($compiler.Sha256)" }
  $run = Start-Process -FilePath $setup -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER", "/NOICONS", "/PORTABLE=1", "/DIR=`"$installed`"" -Wait -PassThru
  if ($run.ExitCode -ne 0) { throw "Inno Setup's installer exited with $($run.ExitCode)" }
}

if (-not (Test-Path -LiteralPath (Join-Path $Source "Ardia.exe") -PathType Leaf)) { throw "'$Source' has no Ardia.exe" }
if (-not (Test-Path -LiteralPath (Join-Path $Source "ArdiaApp.dll") -PathType Leaf)) { throw "'$Source' has no ArdiaApp.dll" }
if (-not (Test-Path -LiteralPath (Join-Path $Source "chrome.dll") -PathType Leaf)) { throw "'$Source' has no chrome.dll: the installer ships the app assembled with the engine" }
$sourceRoot = (Resolve-Path -LiteralPath $Source).Path
if (Get-ChildItem -LiteralPath $sourceRoot -Recurse -File -Force -Filter "Ardia.test-build" | Select-Object -First 1) { throw "'$Source' holds an Ardia.test-build marker" }
$problems = Get-GpuiLayoutProblems $sourceRoot
if ($problems.Count) { throw "'$Source' is not a shippable GPUI build: $($problems -join '; ')" }
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$outRoot = (Resolve-Path -LiteralPath $Out).Path
if (-not $Version) { $Version = & (Join-Path $PSScriptRoot "project-version.ps1") }
$icon = Join-Path $repository "scripts\windows\engine\inputs\Ardia.ico"
$script = Join-Path $PSScriptRoot "installer\Ardia.iss"

$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ("ardia-installer-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $scratch | Out-Null
try {
  $installed = Join-Path $scratch "inno"
  $supports = { param($candidate) Test-InnoCompiler $candidate $scratch }
  $iscc = Find-InnoCompiler (Get-InnoCandidates $installed) $supports
  if (-not $iscc) {
    Install-Compiler $installed $scratch
    $iscc = Join-Path $installed "ISCC.exe"
    if (-not (Test-Path -LiteralPath $iscc -PathType Leaf)) { throw "Inno Setup $($compiler.Version) installed without an ISCC.exe" }
  }
  Write-Host "make-installer: using $iscc"
  $retired = Join-Path $scratch "retired-shell.txt"
  Write-RetiredLegacyList $retired
  $kept = Join-Path $scratch "kept-files.txt"
  Write-KeptFileList $kept
  $manifest = Join-Path $scratch $GpuiLayout.Manifest
  Write-GpuiManifest $sourceRoot $manifest
  Write-Host "make-installer: GPUI ships $(@(Get-Content -LiteralPath $manifest | Where-Object { $_ }).Count) files of its own, listed in $($GpuiLayout.Manifest)"
  $isccArgs = @("/Q", "/DSource=$sourceRoot", "/DOut=$outRoot", "/DCpu=$Cpu", "/DAllowed=$($allowed[$Cpu])", "/DVersion=$Version", "/DIcon=$icon", "/DRetiredList=$retired", "/DKeptList=$kept", "/DShellManifest=$manifest")
  if ($FastCompression) { $isccArgs += @("/DCompressionLevel=zip/1", "/DSolidCompressionMode=no", "/DNoLzmaThreads") }
  $isccArgs += $script
  & $iscc @isccArgs
  if ($LASTEXITCODE -ne 0) { throw "ISCC exited with $LASTEXITCODE" }
  $setup = Join-Path $outRoot "Ardia-Setup-$Cpu.exe"
  if (-not (Test-Path -LiteralPath $setup -PathType Leaf)) { throw "ISCC wrote no $setup" }
  $size = [Math]::Round((Get-Item -LiteralPath $setup).Length / 1MB)
  Write-Host "make-installer: Ardia $Version for $Cpu (GPUI) is $setup ($size MB)"
} finally {
  Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
