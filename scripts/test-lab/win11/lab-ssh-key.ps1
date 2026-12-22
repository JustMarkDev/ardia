$ErrorActionPreference = 'Stop'
$keys = Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) 'authorized_keys'
if (-not (Test-Path $keys)) { throw "no authorized_keys on the unattend disc at $keys" }
$target = 'C:\ProgramData\ssh\administrators_authorized_keys'
Copy-Item $keys $target -Force
icacls.exe $target /inheritance:r /grant 'Administrators:F' /grant 'SYSTEM:F' | Out-Null
if ($LASTEXITCODE -ne 0) { throw "icacls couldn't restrict $target" }
if ((Get-Content $target -Raw).Trim() -ne (Get-Content $keys -Raw).Trim()) { throw "$target doesn't hold the lab key" }
