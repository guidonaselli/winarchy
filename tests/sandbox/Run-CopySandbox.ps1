<#
.SYNOPSIS
  Files' own copy engine against a full disk and a disk that is pulled out, on a virtual disk inside a disposable Windows Sandbox.
.DESCRIPTION
  Builds the test binary of files/ and runs Probe-Copy.ps1 with it. Results land in <Out>\<timestamp>-copy\.
#>
[CmdletBinding()]
param([string]$Out = (Join-Path $env:TEMP 'winarchy-sandbox'))
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$wsb = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\wsb.exe'
if (-not (Test-Path $wsb)) { throw 'wsb.exe not found: enable Windows Sandbox.' }
$env:RUSTFLAGS = '-C target-feature=+crt-static'   # the Sandbox has no Visual C++ runtime
$built = cargo test --no-run --message-format=json --target-dir "$root\state\copy-test" --manifest-path "$root\files\Cargo.toml" 2>$null | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.executable -and $_.profile.test }
if (-not $built) { throw 'the test binary did not build' }
$run = Join-Path $Out "$(Get-Date -Format 'yyyyMMdd-HHmmss')-copy"
New-Item -ItemType Directory -Path $run -Force | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'Probe-Copy.ps1') $run
Copy-Item @($built)[-1].executable "$run\files-tests.exe"
$config = "<Configuration><ClipboardRedirection>Disable</ClipboardRedirection><vGPU>Disable</vGPU><Networking>Disable</Networking><MemoryInMB>4096</MemoryInMB><MappedFolders><MappedFolder><HostFolder>$run</HostFolder><SandboxFolder>C:\sandbox</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder></MappedFolders></Configuration>"
$id = ((& $wsb start --raw -c $config | Out-String) | ConvertFrom-Json).Id
if (-not $id) { throw 'Windows Sandbox did not start: only one can run at a time, and one may be open already.' }
Write-Host "Sandbox $id, results in $run"
try {
    Start-Process $wsb -ArgumentList 'connect', '--id', $id -WindowStyle Minimized   # the user session only exists while a client is connected
    foreach ($try in 1..60) {
        try { if ((((& $wsb exec --raw --id $id -r ExistingLogin -c 'cmd /c exit 0' 2>&1 | Out-String) | ConvertFrom-Json).ExitCode) -eq 0) { break } } catch { }
        Start-Sleep 5
    }
    $result = & $wsb exec --raw --id $id -r ExistingLogin -c 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\sandbox\Probe-Copy.ps1' 2>&1 | Out-String
    try { $code = ($result | ConvertFrom-Json).ExitCode } catch { throw "wsb exec failed: $result" }
    Get-Content (Join-Path $run 'copy.log') -ErrorAction SilentlyContinue
    if ($code -ne 0) { throw "copy probe exited $code; see $run" }
    Write-Host 'PASS: copy' -ForegroundColor Green
} finally {
    & $wsb stop --id $id | Out-Null
}
