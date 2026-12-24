<#
.SYNOPSIS
  The file index service against the disk in a disposable Windows Sandbox: stopped, killed, damaged photo, no journal, disk removed, other user, hostile clients.
.DESCRIPTION
  Maps the working tree's scripts, the given index build and this PC's PowerShell 7 (read-only).
  Results land in <Out>\<timestamp>-index\.
#>
[CmdletBinding()]
param(
    [string]$Index = (Join-Path (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent) 'index\target\release\winarchy-index.exe'),
    [string]$Out = (Join-Path $env:TEMP 'winarchy-sandbox')
)
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$wsb = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\wsb.exe'
if (-not (Test-Path $wsb)) { throw 'wsb.exe not found: enable Windows Sandbox.' }
$run = Join-Path $Out "$(Get-Date -Format 'yyyyMMdd-HHmmss')-index"
New-Item -ItemType Directory -Path "$run\bin" -Force | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'Probe-Index.ps1') $run
Copy-Item $Index "$run\bin\winarchy-index.exe"
$maps = [ordered]@{ "$root\scripts" = 'C:\src\scripts'; $PSHOME = 'C:\pwsh' }
$folders = $maps.GetEnumerator() | ForEach-Object { "<MappedFolder><HostFolder>$($_.Key)</HostFolder><SandboxFolder>$($_.Value)</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>" }
$config = "<Configuration><ClipboardRedirection>Disable</ClipboardRedirection><vGPU>Disable</vGPU><Networking>Disable</Networking><MemoryInMB>4096</MemoryInMB><MappedFolders><MappedFolder><HostFolder>$run</HostFolder><SandboxFolder>C:\sandbox</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>$(-join $folders)</MappedFolders></Configuration>"
$id = ((& $wsb start --raw -c $config | Out-String) | ConvertFrom-Json).Id
if (-not $id) { throw 'Windows Sandbox did not start: only one can run at a time, and one may be open already.' }
Write-Host "Sandbox $id, results in $run"
try {
    Start-Process $wsb -ArgumentList 'connect', '--id', $id -WindowStyle Minimized   # the user session only exists while a client is connected
    foreach ($try in 1..60) {
        try { if ((((& $wsb exec --raw --id $id -r ExistingLogin -c 'cmd /c exit 0' 2>&1 | Out-String) | ConvertFrom-Json).ExitCode) -eq 0) { break } } catch { }
        Start-Sleep 5
    }
    & $wsb exec --raw --id $id -r ExistingLogin -c 'cmd /c whoami /user /fo csv /nh > C:\sandbox\user.csv' | Out-Null
    $sid = (Get-Content (Join-Path $run 'user.csv') | ConvertFrom-Csv -Header Name, Sid).Sid
    $result = & $wsb exec --raw --id $id -r System -c "C:\pwsh\pwsh.exe -NoProfile -ExecutionPolicy Bypass -File C:\sandbox\Probe-Index.ps1 -Sid $sid" 2>&1 | Out-String
    try { $code = ($result | ConvertFrom-Json).ExitCode } catch { throw "wsb exec failed: $result" }
    Get-Content (Join-Path $run 'index.log') -ErrorAction SilentlyContinue
    if ($code -ne 0) { throw "index probe exited $code; see $run" }
    Write-Host 'PASS: index' -ForegroundColor Green
}
finally { & $wsb stop --id $id | Out-Null }
