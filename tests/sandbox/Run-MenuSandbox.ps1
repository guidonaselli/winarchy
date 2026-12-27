<#
.SYNOPSIS
  The shell's menu driven by real keys in a disposable Windows Sandbox: keys -> AutoHotkey -> shell -> action, and its fallbacks.
.DESCRIPTION
  Maps the working tree's config, the given shell build, AutoHotkey and this PC's PowerShell 7 (read-only).
  -Entries tries every entry of the Winarchy menu instead, against the full stack: it also maps this PC's komorebi, WezTerm, ShareX and YASB (its tray hook),
  and ends with the ones that lock, sign out, restart and shut down, checked in the guest's event log.
  -Only <regex> tries just the entries whose path matches (Tiling > Layout), without the power ones.
  -Notifications opens a controlled toast from its popup and from the Win+N panel instead.
  -Insert picks emojis and clipboard history items without Explorer and checks what gets written in an editor and in this PC's WezTerm.
  Results and screenshots land in <Out>\<timestamp>-menu\.
#>
[CmdletBinding()]
param(
    [string]$Shell = (Join-Path (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent) 'shell\target\release\winarchy-shell.exe'),
    [string]$Index = (Join-Path (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent) 'index\target\release\winarchy-index.exe'),
    [string]$Out = (Join-Path $env:TEMP 'winarchy-sandbox'),
    [switch]$Entries,
    [string]$Only,
    [switch]$Notifications,
    [switch]$Insert
)
$ErrorActionPreference = 'Stop'
if ($Only) { $Entries = $true }
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$wsb = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\wsb.exe'
if (-not (Test-Path $wsb)) { throw 'wsb.exe not found: enable Windows Sandbox.' }
$ahk = @("$env:LOCALAPPDATA\Programs\AutoHotkey\v2", "$env:ProgramFiles\AutoHotkey\v2") | Where-Object { Test-Path "$_\AutoHotkey64.exe" } | Select-Object -First 1
if (-not $ahk) { throw 'AutoHotkey v2 not found.' }
$run = Join-Path $Out "$(Get-Date -Format 'yyyyMMdd-HHmmss')-menu"
New-Item -ItemType Directory -Path "$run\bin" -Force | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'Probe-Menu*.ps1'), (Join-Path $PSScriptRoot 'Probe-Insert.ps1'), (Join-Path $PSScriptRoot 'Menu-Keys.ps1'), "$root\versions.lock.toml", "$root\games.toml" $run
Copy-Item $Shell "$run\bin\winarchy-shell.exe"
Copy-Item $Index "$run\bin\winarchy-index.exe"
# el theme.ini de esta PC puede ser anterior a la plantilla
& (Import-Module "$root\module\Winarchy" -Force -PassThru) {
    $dir = Join-Path (Get-WinarchyThemesDir) 'gruvbox'
    $theme = Expand-WinarchyThemePalette -Theme (Import-WinarchyToml (Join-Path $dir 'theme.toml'))
    Invoke-WinarchyTemplate "$(Get-WinarchyRoot)\templates\ahk-theme.ini.tpl" (Build-WinarchyThemeContext -Theme $theme -ThemeDir $dir)
} | Set-Content "$run\theme.ini"
$maps = [ordered]@{ "$root\config" = 'C:\src\config'; "$root\assets" = 'C:\src\assets'; "$root\themes" = 'C:\src\themes'; "$root\module" = 'C:\src\module'; "$root\bin" = 'C:\src\bin'; "$root\scripts" = 'C:\src\scripts'; $ahk = 'C:\ahk'; $PSHOME = 'C:\pwsh' }
if ($Entries) {
    $maps["$root\templates"] = 'C:\src\templates'; $maps["$root\vendor"] = 'C:\src\vendor'; $maps[$ahk] = 'C:\Program Files\AutoHotkey\v2'
    foreach ($tool in 'komorebi', 'WezTerm', 'ShareX', 'YASB') {
        if (-not (Test-Path "$env:ProgramFiles\$tool")) { throw "$tool is not installed in $env:ProgramFiles." }
        $maps["$env:ProgramFiles\$tool"] = "C:\Program Files\$tool"
    }
}
if ($Insert -and (Test-Path "$env:ProgramFiles\WezTerm")) { $maps["$env:ProgramFiles\WezTerm"] = 'C:\Program Files\WezTerm' }
$folders = $maps.GetEnumerator() | ForEach-Object { "<MappedFolder><HostFolder>$($_.Key)</HostFolder><SandboxFolder>$($_.Value)</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>" }
$config = "<Configuration><ClipboardRedirection>Disable</ClipboardRedirection><vGPU>Disable</vGPU><Networking>Disable</Networking><MemoryInMB>4096</MemoryInMB><MappedFolders><MappedFolder><HostFolder>$run</HostFolder><SandboxFolder>C:\sandbox</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>$(-join $folders)</MappedFolders></Configuration>"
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
        try { if ((Invoke-Guest ExistingLogin 'cmd /c exit 0') -eq 0) { return } } catch { }
        Start-Sleep 5
    }
    throw 'The sandbox user session did not come up.'
}
# lo que Windows anotó desde $Since sobre la entrada elegida; 0 = pasó
function Test-Power([string]$Entry, [string]$Test) {
    $code = Invoke-Guest ExistingLogin "powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\sandbox\Probe-MenuEntries.ps1 -Power `"$Entry`""
    if (-not $Test) { return }
    Start-Sleep 20
    foreach ($try in 1..12) { try { $seen = Invoke-Guest System "powershell.exe -NoProfile -Command `"if ($Test) { exit 0 } else { exit 1 }`""; break } catch { Start-Sleep 5 } }
    if ($seen -eq 0) { Write-Host "ok   System > $Entry" } else { Write-Host "FAIL System > $Entry (probe $code, check $seen)"; $script:bad++ }
}
$bad = 0
try {
    Connect-Guest
    $probe = if ($Entries) { 'Probe-MenuEntries.ps1' } elseif ($Notifications) { 'Probe-MenuNotifications.ps1' } elseif ($Insert) { 'Probe-Insert.ps1' } else { 'Probe-Menu.ps1' }
    $filter = if ($Only) { " -Only `"$Only`"" }
    $code = Invoke-Guest ExistingLogin "powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\sandbox\$probe$filter"
    Get-Content (Join-Path $run $(if ($Entries) { 'entries.log' } else { 'menu.log' })) -ErrorAction SilentlyContinue
    if ($Entries -and -not $Only) {
        Test-Power 'Lock' 'Get-Process LogonUI -ErrorAction SilentlyContinue'
        $null = Invoke-Guest System 'shutdown /r /t 0'; Start-Sleep 20; Connect-Guest
        Test-Power 'Switch user' '(quser | Out-String) -match ''Disc'''
        $null = Invoke-Guest System 'shutdown /r /t 0'; Start-Sleep 20; Connect-Guest
        Test-Power 'Restart' '(Get-WinEvent -MaxEvents 1 -FilterHashtable @{LogName=''System'';Id=1074}).Message -match ''AutoHotkey'''
        Connect-Guest
        Test-Power 'Sign out' '(Get-WinEvent -MaxEvents 1 -FilterHashtable @{LogName=''System'';Id=7002}).TimeCreated -gt (Get-Date).AddMinutes(-2)'
        $null = Invoke-Guest System 'shutdown /r /t 0'; Start-Sleep 20; Connect-Guest
        Test-Power 'Shut down'
        foreach ($try in 1..24) { Start-Sleep 5; $alive = (& $wsb list | Out-String) -match $id; if (-not $alive) { break } }
        if ($alive) { Write-Host 'FAIL System > Shut down: still running'; $bad++ } else { Write-Host 'ok   System > Shut down' }
    }
    if ($code -ne 0 -or $bad) { throw "menu probe exited $code, power $bad; see $run" }
    Write-Host 'PASS: menu' -ForegroundColor Green
}
finally { & $wsb stop --id $id 2>&1 | Out-Null }
