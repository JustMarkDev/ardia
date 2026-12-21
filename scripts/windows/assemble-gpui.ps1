param(
  [Parameter(Mandatory = $true)][string]$Engine,
  [Parameter(Mandatory = $true)][string]$AppDll,
  [Parameter(Mandatory = $true)][string]$Out,
  [string]$UpdateVerify = "",
  [string]$UboDir = "",
  [switch]$NoUboSeed,
  [switch]$TestBuild,
  [switch]$Shippable,
  [string]$LauncherName = "",
  [string]$Version = "",
  [int]$Build = 0,
  [string]$VcRedist = "",
  [string]$AppIcon = ""
)

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "gpui-layout.ps1")

$engineLauncher = $GpuiLayout.EngineLauncher
$engineNotes = "RUN.txt"
$appLibrary = $GpuiLayout.AppLibrary
$verifierName = $GpuiLayout.UpdateVerifier
$keyName = $GpuiLayout.UpdateKey
$pinnedKey = Join-Path $PSScriptRoot $keyName
$testMarker = $GpuiLayout.TestMarker
$repository = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)

function Resolve-Folder([string]$path, [string]$what, [string]$marker) {
  if (-not (Test-Path -LiteralPath $path -PathType Container)) { throw "$what '$path' is not a folder" }
  $resolved = (Resolve-Path -LiteralPath $path).Path
  if (-not (Test-Path -LiteralPath (Join-Path $resolved $marker) -PathType Leaf)) { throw "$what '$path' has no $marker" }
  return $resolved
}

function Copy-TreeFast([string]$source, [string]$dest) {
  if (-not (Test-Path -LiteralPath $dest -PathType Container)) {
    New-Item -ItemType Directory -Path $dest -Force | Out-Null
  }
  $robocopy = Get-Command robocopy -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($robocopy) {
    $srcArg = if ($source -match '^[A-Za-z]:\\$') { $source } else { $source.TrimEnd('\') }
    $dstArg = if ($dest -match '^[A-Za-z]:\\$') { $dest } else { $dest.TrimEnd('\') }
    & $robocopy.Source $srcArg $dstArg /E /MT:16 /R:2 /W:1 /NFL /NDL /NJH /NJS /NC /NS /NP | Out-Null
    $code = $LASTEXITCODE
    $global:LASTEXITCODE = 0
    if ($code -ge 8) { throw "robocopy failed ($code) copying '$source' to '$dest'" }
    return
  }
  Get-ChildItem -LiteralPath $source -Force | ForEach-Object {
    Copy-Item -LiteralPath $_.FullName -Destination $dest -Recurse
  }
}

function Write-UboFingerprint([string]$extRoot, [string]$dest) {
  $sha = [System.Security.Cryptography.SHA256]::Create()
  try {
    $files = @(Get-ChildItem -LiteralPath $extRoot -Recurse -File | Where-Object {
      $rel = $_.FullName.Substring($extRoot.Length + 1).Replace('\', '/')
      -not $rel.StartsWith("_metadata/")
    } | Sort-Object { $_.FullName.Substring($extRoot.Length + 1).Replace('\', '/') })
    $lines = [System.Collections.Generic.List[string]]::new()
    foreach ($file in $files) {
      $rel = "./" + $file.FullName.Substring($extRoot.Length + 1).Replace('\', '/')
      $stream = [System.IO.File]::OpenRead($file.FullName)
      try {
        $h = ([BitConverter]::ToString($sha.ComputeHash($stream)) -replace '-', '').ToLowerInvariant()
      } finally {
        $stream.Dispose()
      }
      $lines.Add("$h  $rel")
    }
    $text = ($lines -join "`n") + "`n"
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($text)
    $digest = ([BitConverter]::ToString($sha.ComputeHash($bytes)) -replace '-', '').ToLowerInvariant()
    [System.IO.File]::WriteAllText($dest, "$digest`n", (New-Object System.Text.UTF8Encoding $false))
  } finally {
    $sha.Dispose()
  }
}

if (-not $LauncherName) { $LauncherName = if ($Shippable) { $GpuiLayout.Launcher } else { $engineLauncher } }
if ($LauncherName -notmatch '^[A-Za-z0-9][A-Za-z0-9._-]{0,63}\.exe$') { throw "-LauncherName '$LauncherName' is not a plain .exe name" }
if ($Shippable -and $LauncherName -ine $GpuiLayout.Launcher) { throw "a shippable GPUI build starts from $($GpuiLayout.Launcher), not ${LauncherName}" }
$renamed = $LauncherName -ine $engineLauncher
$branded = $Shippable -or ($LauncherName -ieq $GpuiLayout.Launcher) -or [bool]$AppIcon
if (-not $AppIcon) { $AppIcon = Join-Path $repository "scripts\windows\engine\inputs\Ardia.ico" }

$engineRoot = Resolve-Folder $Engine "The engine" $engineLauncher
if (-not (Test-Path -LiteralPath $AppDll -PathType Leaf)) { throw "The GPUI app library '$AppDll' was not found" }
$appDllSource = (Resolve-Path -LiteralPath $AppDll).Path
if (Test-Path -LiteralPath (Join-Path $engineRoot $appLibrary)) { throw "The engine '$Engine' already holds $appLibrary; assemble from a bare engine" }
if (Test-Path -LiteralPath (Join-Path $engineRoot $GpuiLayout.LegacyUiFolder)) { throw "The engine '$Engine' holds a retired $($GpuiLayout.LegacyUiFolder) folder" }
if ($Shippable -and $TestBuild) { throw "a shippable GPUI build never carries ${testMarker}" }
if ($Shippable -and $Build -le 0) { throw "a shippable GPUI build needs -Build above 0" }
if ($Shippable -and (Find-TestMarkers $engineRoot).Count) { throw "the engine '$Engine' carries $testMarker" }
if ($Shippable -and -not $UpdateVerify) { throw "a shippable GPUI build needs -UpdateVerify" }
if ($branded -and -not (Test-Path -LiteralPath $AppIcon -PathType Leaf)) { throw "the app icon '$AppIcon' is not a file" }

$verifierSource = $null
if ($PSBoundParameters.ContainsKey('UpdateVerify') -or $UpdateVerify) {
  if ([string]::IsNullOrWhiteSpace($UpdateVerify) -or -not (Test-Path -LiteralPath $UpdateVerify -PathType Leaf)) {
    throw "The update verifier '$UpdateVerify' was not found"
  }
  if (-not (Test-Path -LiteralPath $pinnedKey -PathType Leaf)) { throw "the pinned update key $pinnedKey is missing" }
  $verifierSource = (Resolve-Path -LiteralPath $UpdateVerify).Path
}

$uboSource = $null
if ($UboDir) {
  $uboSource = Resolve-Folder $UboDir "uBlock Origin" "manifest.json"
}

if (Test-Path -LiteralPath $Out) {
  if (Get-ChildItem -LiteralPath $Out -Force | Select-Object -First 1) { throw "'$Out' is not empty" }
} else {
  New-Item -ItemType Directory -Path $Out -Force | Out-Null
}
$outRoot = (Resolve-Path -LiteralPath $Out).Path

Copy-TreeFast $engineRoot $outRoot
foreach ($skip in @($engineNotes, $testMarker)) {
  $skipPath = Join-Path $outRoot $skip
  if (Test-Path -LiteralPath $skipPath) { Remove-Item -LiteralPath $skipPath -Recurse -Force }
}
if (-not $TestBuild) {
  foreach ($marker in (Find-TestMarkers $outRoot)) { Remove-Item -LiteralPath $marker -Force }
}

Copy-Item -LiteralPath $appDllSource -Destination (Join-Path $outRoot $appLibrary) -Force
if ($verifierSource) {
  Copy-Item -LiteralPath $verifierSource -Destination (Join-Path $outRoot $verifierName) -Force
  Copy-Item -LiteralPath $pinnedKey -Destination (Join-Path $outRoot $keyName) -Force
}

if ($uboSource) {
  $extensionsDir = Join-Path $outRoot "Resources\Extensions"
  $ublockDest = Join-Path $extensionsDir "ublock"
  New-Item -ItemType Directory -Path $extensionsDir -Force | Out-Null
  Copy-TreeFast $uboSource $ublockDest
  if (-not $NoUboSeed) {
    $node = Get-Command node -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $node) { throw "precompiling uBlock Origin needs node on PATH (or pass -NoUboSeed)" }
    & $node.Source (Join-Path $repository "scripts\ubo\seed.mjs") --if-unseeded --chrome (Join-Path $outRoot $engineLauncher) --blocker $ublockDest
    if ($LASTEXITCODE -ne 0) { throw "precompiling uBlock Origin failed ($LASTEXITCODE); see scripts/ubo/seed.mjs above" }
  }
  Write-UboFingerprint $ublockDest (Join-Path $extensionsDir "ublock.fingerprint")
  $uboSettings = Join-Path $repository "crates\ardia-app\resources\extensions\ublock-lite-settings"
  if (Test-Path -LiteralPath $uboSettings -PathType Container) {
    Copy-TreeFast $uboSettings (Join-Path $extensionsDir "ublock-lite-settings")
  }
}

$launcherPath = Join-Path $outRoot $LauncherName
if ($renamed) {
  Move-Item -LiteralPath (Join-Path $outRoot $engineLauncher) -Destination $launcherPath
}
if ($branded) {
  Copy-Item -LiteralPath $AppIcon -Destination (Join-Path $outRoot "Ardia.ico") -Force
  & (Join-Path $PSScriptRoot "launcher-identity.ps1") -Icon $AppIcon -To $launcherPath
  if ($LASTEXITCODE -ne 0) { throw "$LauncherName did not get Ardia's icon and name" }
}

. (Join-Path $PSScriptRoot "vc-runtime.ps1")
$launcherImage = Read-PeFile $launcherPath
if (-not $launcherImage -or @("x64", "arm64") -notcontains $launcherImage.Cpu) { throw "$LauncherName is not an x64 or ARM64 program" }
$appImage = Read-PeFile (Join-Path $outRoot $appLibrary)
if (-not $appImage -or $appImage.Cpu -ne $launcherImage.Cpu) { throw "$appLibrary is not a $($launcherImage.Cpu) DLL like $LauncherName" }
if ($verifierSource) {
  $verifierImage = Read-PeFile (Join-Path $outRoot $verifierName)
  if (-not $verifierImage -or $verifierImage.Cpu -ne $launcherImage.Cpu) { throw "$verifierName is not a $($launcherImage.Cpu) program like $LauncherName" }
}
if ($Shippable -or $VcRedist) {
  Add-VcRuntime $outRoot $launcherImage.Cpu $VcRedist
}

if ($Build -gt 0) {
  if (-not $Version) { $Version = & (Join-Path $PSScriptRoot "project-version.ps1") }
  $identity = [ordered]@{ version = $Version; build = $Build; cpu = $launcherImage.Cpu; shell = "gpui" } | ConvertTo-Json -Compress
  [System.IO.File]::WriteAllText((Join-Path $outRoot $GpuiLayout.BuildIdentity), $identity, (New-Object System.Text.UTF8Encoding $false))
  Write-Output "assemble-gpui: this is Ardia $Version, build $Build ($($launcherImage.Cpu))"
}
if ($TestBuild) { New-Item -ItemType File -Path (Join-Path $outRoot $testMarker) -Force | Out-Null }

if ($Shippable) {
  $problems = Get-GpuiLayoutProblems $outRoot
  if ($problems.Count) { throw "the assembled GPUI build in $outRoot is not shippable: $($problems -join '; ')" }
} elseif (-not $TestBuild -and (Find-TestMarkers $outRoot).Count) {
  throw "the assembled GPUI build in $outRoot carries a $testMarker marker without -TestBuild"
}

$notes = @("bundled $appLibrary ($($launcherImage.Cpu))")
if ($verifierSource) { $notes += "bundled $verifierName and $keyName" }
if ($uboSource) { $notes += $(if ($NoUboSeed) { "bundled uBlock Origin" } else { "bundled, precompiled uBlock Origin" }) }
$kind = if ($Shippable) { "shippable " } else { "" }
Write-Output "GPUI app assembled ${kind}in $outRoot ($($notes -join ', '))"
