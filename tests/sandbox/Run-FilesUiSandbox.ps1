<#
.SYNOPSIS
  files/tools/uitest.ps1 in a disposable Windows Sandbox, so it does not take the mouse and the focus of this PC.
.DESCRIPTION
  Maps the release build of Files, its tools, its theme and this PC's PowerShell 7 (read-only). A Files window the
  suite did not open is left running first and must still be there at the end. Results land in <Out>\<timestamp>-files-ui\.
  -Light runs it with a light theme. -Network gives it a network: without one Windows does not open even its own shares.
#>
[CmdletBinding()]
param([string]$Only, [switch]$Light, [switch]$Network, [string]$Out = (Join-Path $env:TEMP 'winarchy-sandbox'))
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$wsb = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\wsb.exe'
if (-not (Test-Path $wsb)) { throw 'wsb.exe not found: enable Windows Sandbox.' }
$run = Join-Path $Out "$(Get-Date -Format 'yyyyMMdd-HHmmss')-files-ui"
New-Item -ItemType Directory -Path $run -Force | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'Probe-FilesUi.ps1') $run
$runtimes = Join-Path $Out 'files-runtimes'
foreach ($package in 'Microsoft.VCRedist.2015+.x64', 'Microsoft.WindowsAppRuntime.2') {
    $folder = Join-Path $runtimes $package
    if (Get-ChildItem $folder -Filter *.exe -ErrorAction SilentlyContinue) { continue }
    winget download --id $package --exact --source winget --architecture x64 --download-directory $folder --accept-package-agreements --accept-source-agreements | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "winget download $package exited $LASTEXITCODE" }
}
$maps = [ordered]@{
    "$root\files\target\release" = 'C:\repo\files\target\release'
    "$root\files\tools"          = 'C:\repo\files\tools'
    "$root\config\files"         = 'C:\repo\config\files'
    "$root\archive\tests\fixtures" = 'C:\repo\archive\tests\fixtures'
    $PSHOME                      = 'C:\pwsh'
    $runtimes                    = 'C:\runtimes'
}
$folders = $maps.GetEnumerator() | ForEach-Object { "<MappedFolder><HostFolder>$($_.Key)</HostFolder><SandboxFolder>$($_.Value)</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>" }
$config = "<Configuration><ClipboardRedirection>Disable</ClipboardRedirection><vGPU>Disable</vGPU><Networking>$(if ($Network) { 'Default' } else { 'Disable' })</Networking><MemoryInMB>4096</MemoryInMB><MappedFolders><MappedFolder><HostFolder>$run</HostFolder><SandboxFolder>C:\sandbox</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>$(-join $folders)</MappedFolders></Configuration>"
$id = ((& $wsb start --raw -c $config | Out-String) | ConvertFrom-Json).Id
if (-not $id) { throw 'Windows Sandbox did not start: only one can run at a time, and one may be open already.' }
Write-Host "Sandbox $id, results in $run"
try {
    Start-Process $wsb -ArgumentList 'connect', '--id', $id -WindowStyle Minimized   # the user session only exists while a client is connected
    foreach ($try in 1..60) {
        try { if ((((& $wsb exec --raw --id $id -r ExistingLogin -c 'cmd /c exit 0' 2>&1 | Out-String) | ConvertFrom-Json).ExitCode) -eq 0) { break } } catch { }
        Start-Sleep 5
    }
    foreach ($setup in Get-ChildItem $runtimes -Recurse -Filter *.exe) {
        $as, $quiet = if ($setup.Name -like '*WindowsAppRuntime*' -or $setup.Directory.Name -like '*WindowsAppRuntime*') { 'ExistingLogin', '--quiet' } else { 'System', '/install /quiet /norestart' }
        $inside = $setup.FullName.Replace($runtimes, 'C:\runtimes')
        $installed = & $wsb exec --raw --id $id -r $as -c "`"$inside`" $quiet" 2>&1 | Out-String
        Write-Host "$($setup.Name): $($installed.Trim())"
    }
    $result = & $wsb exec --raw --id $id -r ExistingLogin -c "C:\pwsh\pwsh.exe -NoProfile -ExecutionPolicy Bypass -File C:\sandbox\Probe-FilesUi.ps1 $(if ($Only) { "-Only $Only" }) $(if ($Light) { '-Light' })" 2>&1 | Out-String
    try { $code = ($result | ConvertFrom-Json).ExitCode } catch { throw "wsb exec failed: $result" }
    Get-Content (Join-Path $run 'files-ui.log') -ErrorAction SilentlyContinue
    if ($code -ne 0) { throw "files UI probe exited $code; see $run" }
    Write-Host 'PASS: files UI' -ForegroundColor Green
}
finally { & $wsb stop --id $id | Out-Null }
