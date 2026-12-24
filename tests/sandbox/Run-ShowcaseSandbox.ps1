<#
.SYNOPSIS
  Screenshots and clips for the README and the site, taken in a disposable Windows Sandbox so nothing of this PC shows up.
.DESCRIPTION
  Maps the working tree, the given shell build, Files, the index, AutoHotkey, komorebi, WezTerm, YASB (its tray hook) and ffmpeg (read-only).
  Results land in <Out>\<timestamp>-showcase\.
#>
[CmdletBinding()]
param(
    [string]$Shell = (Join-Path (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent) 'shell\target\release\winarchy-shell.exe'),
    [string]$Scenes = 'all',
    [switch]$Keep,   # leaves the sandbox open, to run the probe again by hand
    [string]$Out = (Join-Path $env:TEMP 'winarchy-sandbox')
)
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$wsb = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\wsb.exe'
if (-not (Test-Path $wsb)) { throw 'wsb.exe not found: enable Windows Sandbox.' }
$ahk = @("$env:LOCALAPPDATA\Programs\AutoHotkey\v2", "$env:ProgramFiles\AutoHotkey\v2") | Where-Object { Test-Path "$_\AutoHotkey64.exe" } | Select-Object -First 1
if (-not $ahk) { throw 'AutoHotkey v2 not found.' }
$ffmpeg = (Get-Command ffmpeg -ErrorAction Stop).Source
$real = scoop prefix ffmpeg 2>$null
if ($real) { $ffmpeg = Join-Path $real 'bin\ffmpeg.exe' }
$runtimes = Join-Path $Out 'files-runtimes'
if (-not (Get-ChildItem $runtimes -Recurse -Filter *.exe -ErrorAction SilentlyContinue)) { throw 'Run Run-FilesUiSandbox.ps1 once: it downloads the runtimes Files needs.' }
$run = Join-Path $Out "$(Get-Date -Format 'yyyyMMdd-HHmmss')-showcase"
New-Item -ItemType Directory -Path "$run\bin" -Force | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'Probe-Showcase.ps1'), (Join-Path $PSScriptRoot 'Menu-Keys.ps1'), "$root\versions.lock.toml", "$root\games.toml" $run
Copy-Item $Shell "$run\bin\winarchy-shell.exe"
Copy-Item "$root\files\target\release\winarchy-files.exe", "$root\index\target\release\winarchy-index.exe", $ffmpeg "$run\bin"
$maps = [ordered]@{ $PSHOME = 'C:\pwsh'; $runtimes = 'C:\runtimes'; $ahk = 'C:\Program Files\AutoHotkey\v2' }
foreach ($part in 'config', 'assets', 'themes', 'module', 'bin', 'scripts', 'templates', 'vendor') { $maps["$root\$part"] = "C:\src\$part" }
foreach ($tool in 'komorebi', 'WezTerm', 'YASB') { $maps["$env:ProgramFiles\$tool"] = "C:\Program Files\$tool" }
$folders = $maps.GetEnumerator() | ForEach-Object { "<MappedFolder><HostFolder>$($_.Key)</HostFolder><SandboxFolder>$($_.Value)</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>" }
$config = "<Configuration><ClipboardRedirection>Disable</ClipboardRedirection><vGPU>Disable</vGPU><Networking>Disable</Networking><MemoryInMB>8192</MemoryInMB><MappedFolders><MappedFolder><HostFolder>$run</HostFolder><SandboxFolder>C:\sandbox</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>$(-join $folders)</MappedFolders></Configuration>"
$id = ((& $wsb start --raw -c $config | Out-String) | ConvertFrom-Json).Id
if (-not $id) { throw 'Windows Sandbox did not start: only one can run at a time, and one may be open already.' }
Write-Host "Sandbox $id, results in $run"
function Invoke-Guest([string]$As, [string]$Command) {
    $result = & $wsb exec --raw --id $id -r $As -c $Command 2>&1 | Out-String
    try { ($result | ConvertFrom-Json).ExitCode } catch { throw "wsb exec failed: $result" }
}
function Connect-Guest {
    Start-Process $wsb -ArgumentList 'connect', '--id', $id -WindowStyle Minimized   # the user session only exists while a client is connected
    foreach ($try in 1..60) {
        try { if ((Invoke-Guest ExistingLogin 'cmd /c exit 0') -eq 0) { return } } catch { $last = $_ }
        Start-Sleep 5
    }
    throw "The sandbox user session did not come up: $last"
}
try {
    Connect-Guest
    foreach ($setup in Get-ChildItem $runtimes -Recurse -Filter *.exe) {
        $as, $quiet = if ($setup.FullName -like '*WindowsAppRuntime*') { 'ExistingLogin', '--quiet' } else { 'System', '/install /quiet /norestart' }
        $null = Invoke-Guest $as "`"$($setup.FullName.Replace($runtimes, 'C:\runtimes'))`" $quiet"
    }
    $null = Invoke-Guest System 'reg add "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon" /v AutoRestartShell /t REG_DWORD /d 0 /f'
    $code = Invoke-Guest ExistingLogin "powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\sandbox\Probe-Showcase.ps1 -Scenes $Scenes"
    Get-Content (Join-Path $run 'showcase.log') -ErrorAction SilentlyContinue
    if ($code -ne 0) { throw "showcase probe exited $code; see $run" }
}
finally { if (-not $Keep) { & $wsb stop --id $id 2>&1 | Out-Null } }
