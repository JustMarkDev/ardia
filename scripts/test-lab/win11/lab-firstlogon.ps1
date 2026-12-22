$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$ready = 'C:\ardia-lab-ready'
$failed = 'C:\ardia-lab-failed'
Start-Transcript -Path 'C:\ardia-lab-firstlogon.log' -Append
Remove-Item -Force -ErrorAction SilentlyContinue $ready, $failed
try {
  try { Set-ExecutionPolicy -ExecutionPolicy RemoteSigned -Scope LocalMachine -Force } catch { Write-Output "Set-ExecutionPolicy: $_" }
  if ((Get-ExecutionPolicy -Scope LocalMachine) -ne 'RemoteSigned') { throw 'the LocalMachine execution policy is not RemoteSigned' }
  foreach ($change in @(@('/change', 'monitor-timeout-ac', '0'), @('/change', 'standby-timeout-ac', '0'))) {
    powercfg @change
    if ($LASTEXITCODE -ne 0) { throw "powercfg $($change -join ' ') exited $LASTEXITCODE" }
  }
  reg add 'HKCU\Control Panel\Desktop' /v ScreenSaveActive /t REG_SZ /d 0 /f | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "reg add ScreenSaveActive exited $LASTEXITCODE" }
  Get-PSDrive -PSProvider FileSystem | ForEach-Object {
    $inf = Join-Path $_.Root 'NetKVM\w11\ARM64'
    if (Test-Path $inf) { pnputil /add-driver (Join-Path $inf '*.inf') /install | Out-Null }
  }
  $capability = Get-WindowsCapability -Online -Name 'OpenSSH.Server*' | Select-Object -First 1
  if (-not $capability) { throw 'this Windows image offers no OpenSSH.Server capability' }
  $lastError = $null
  for ($attempt = 1; $attempt -le 10 -and (Get-WindowsCapability -Online -Name $capability.Name).State -ne 'Installed'; $attempt++) {
    try { Add-WindowsCapability -Online -Name $capability.Name | Out-Null } catch { $lastError = $_; Start-Sleep -Seconds 30 }
  }
  if ((Get-WindowsCapability -Online -Name $capability.Name).State -ne 'Installed') { throw "OpenSSH Server didn't install after 10 attempts: $lastError" }
  Set-Service -Name sshd -StartupType Automatic
  Start-Service sshd
  if ((Get-Service sshd).Status -ne 'Running') { throw 'sshd is installed but not running' }
  if (-not (Get-NetFirewallRule -Name 'ArdiaLabSSH' -ErrorAction SilentlyContinue)) {
    New-NetFirewallRule -Name 'ArdiaLabSSH' -DisplayName 'Ardia test lab SSH' -Enabled True -Direction Inbound -Protocol TCP -Action Allow -LocalPort 22 | Out-Null
  }
  New-ItemProperty -Path 'HKLM:\SOFTWARE\OpenSSH' -Name DefaultShell -Value 'C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe' -PropertyType String -Force | Out-Null
  & (Join-Path $root 'lab-ssh-key.ps1')
  $setup = Get-ChildItem -Path $root -Filter 'Ardia*Setup*arm64*.exe' -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
  if ($setup) {
    $install = Start-Process -FilePath $setup.FullName -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER' -Wait -PassThru
    if ($install.ExitCode -ne 0) { throw "$($setup.Name) exited $($install.ExitCode)" }
  }
  New-Item -ItemType File -Force -Path $ready | Out-Null
} catch {
  Set-Content -Path $failed -Value "$_"
  Write-Error "ardia lab first logon failed: $_" -ErrorAction Continue
  Stop-Transcript
  exit 1
}
Stop-Transcript
