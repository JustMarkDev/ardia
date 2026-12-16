$InnoProbeScript = @"
[Setup]
AppName=Ardia compiler probe
AppVersion=1
DefaultDirName={tmp}\ArdiaCompilerProbe
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Output=no
"@

function Get-InnoCandidates([string]$installed) {
  $candidates = @()
  if ($env:ARDIA_INNO_DIR) { $candidates += (Join-Path $env:ARDIA_INNO_DIR "ISCC.exe") }
  $onPath = Get-Command ISCC.exe -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($onPath) { $candidates += $onPath.Source }
  $folders = @($installed)
  foreach ($programs in ${env:ProgramFiles(x86)}, $env:ProgramFiles) {
    if ($programs) { $folders += (Join-Path $programs "Inno Setup 6") }
  }
  if ($env:LOCALAPPDATA) { $folders += (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6") }
  foreach ($folder in $folders) { $candidates += (Join-Path $folder "ISCC.exe") }
  return $candidates
}

function Test-InnoCompiler([string]$compiler, [string]$scratch) {
  $probe = Join-Path $scratch ("compiler-probe-" + [guid]::NewGuid().ToString("N") + ".iss")
  [System.IO.File]::WriteAllText($probe, $InnoProbeScript, (New-Object System.Text.UTF8Encoding $false))
  try {
    & $compiler "/Q" $probe *> $null
    return $LASTEXITCODE -eq 0
  } catch {
    return $false
  } finally {
    Remove-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue
  }
}

function Find-InnoCompiler([string[]]$candidates, [scriptblock]$supports) {
  foreach ($candidate in $candidates) {
    if (-not $candidate -or -not (Test-Path -LiteralPath $candidate -PathType Leaf)) { continue }
    if (& $supports $candidate) { return $candidate }
    Write-Host "make-installer: skipping $candidate, which can't compile a script that allows x64compatible (Inno Setup 6.3 or later can)"
  }
  return $null
}
