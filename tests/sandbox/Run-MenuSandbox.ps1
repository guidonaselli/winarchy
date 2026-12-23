<#
.SYNOPSIS
  The shell's menu driven by real keys in a disposable Windows Sandbox: keys -> AutoHotkey -> shell -> action, and its fallbacks.
.DESCRIPTION
  Maps the working tree's config, the given shell build, AutoHotkey and this PC's PowerShell 7 (read-only).
  Results and screenshots land in <Out>\<timestamp>-menu\.
#>
[CmdletBinding()]
param(
    [string]$Shell = (Join-Path (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent) 'shell\target\release\winarchy-shell.exe'),
    [string]$Index = (Join-Path (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent) 'index\target\release\winarchy-index.exe'),
    [string]$Out = (Join-Path $env:TEMP 'winarchy-sandbox')
)
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$wsb = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\wsb.exe'
if (-not (Test-Path $wsb)) { throw 'wsb.exe not found: enable Windows Sandbox.' }
$ahk = @("$env:LOCALAPPDATA\Programs\AutoHotkey\v2", "$env:ProgramFiles\AutoHotkey\v2") | Where-Object { Test-Path "$_\AutoHotkey64.exe" } | Select-Object -First 1
if (-not $ahk) { throw 'AutoHotkey v2 not found.' }
$run = Join-Path $Out "$(Get-Date -Format 'yyyyMMdd-HHmmss')-menu"
New-Item -ItemType Directory -Path "$run\bin" -Force | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'Probe-Menu.ps1') $run
Copy-Item $Shell "$run\bin\winarchy-shell.exe"
Copy-Item $Index "$run\bin\winarchy-index.exe"
$maps = [ordered]@{ "$root\config" = 'C:\src\config'; "$root\assets" = 'C:\src\assets'; "$root\themes" = 'C:\src\themes'; "$root\module" = 'C:\src\module'; "$root\bin" = 'C:\src\bin'; "$root\scripts" = 'C:\src\scripts'; $ahk = 'C:\ahk'; $PSHOME = 'C:\pwsh' }
$folders = $maps.GetEnumerator() | ForEach-Object { "<MappedFolder><HostFolder>$($_.Key)</HostFolder><SandboxFolder>$($_.Value)</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>" }
$config = "<Configuration><vGPU>Disable</vGPU><Networking>Disable</Networking><MemoryInMB>4096</MemoryInMB><MappedFolders><MappedFolder><HostFolder>$run</HostFolder><SandboxFolder>C:\sandbox</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>$(-join $folders)</MappedFolders></Configuration>"
$id = ((& $wsb start --raw -c $config | Out-String) | ConvertFrom-Json).Id
if (-not $id) { throw 'Windows Sandbox did not start: only one can run at a time, and one may be open already.' }
Write-Host "Sandbox $id, results in $run"
try {
    Start-Process $wsb -ArgumentList 'connect', '--id', $id -WindowStyle Minimized   # the user session only exists while a client is connected
    foreach ($try in 1..60) {
        try { if ((((& $wsb exec --raw --id $id -r ExistingLogin -c 'cmd /c exit 0' 2>&1 | Out-String) | ConvertFrom-Json).ExitCode) -eq 0) { break } } catch { }
        Start-Sleep 5
    }
    $result = & $wsb exec --raw --id $id -r ExistingLogin -c 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\sandbox\Probe-Menu.ps1' 2>&1 | Out-String
    try { $code = ($result | ConvertFrom-Json).ExitCode } catch { throw "wsb exec failed: $result" }
    Get-Content (Join-Path $run 'menu.log') -ErrorAction SilentlyContinue
    if ($code -ne 0) { throw "menu probe exited $code; see $run" }
    Write-Host 'PASS: menu' -ForegroundColor Green
}
finally { & $wsb stop --id $id | Out-Null }
