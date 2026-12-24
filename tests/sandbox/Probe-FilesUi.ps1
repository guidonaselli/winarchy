# Runs in the sandbox: the Files UI suite next to a Files window that is not its own.
param([string]$Only = 'views,instance,bin,commands,copy,thumbs,handler,keys,archives,strip,inside,edit,outside,places', [switch]$Light)
$log = 'C:\sandbox\files-ui.log'
# the RAR reader needs a program whose permissions it can change, and a mapped folder is read-only
foreach ($part in 'files\target\release\winarchy-files.exe', 'files\tools', 'config\files', 'archive\tests\fixtures') {
    $to = Join-Path 'C:\winarchy' $part
    New-Item -ItemType Directory -Force (Split-Path $to) | Out-Null
    Copy-Item (Join-Path 'C:\repo' $part) $to -Recurse
}
if ($Light) {
    $theme = Get-Content C:\winarchy\config\files\theme.json -Raw | ConvertFrom-Json
    $look = @{ mode = 'light'; background = '#FFFCF0'; surface = '#F2F0E5'; selection = '#C6DDE8'; foreground = '#100F0F'; accent = '#205EA6'; urgent = '#AF3029'; muted = '#6F6E69' }
    foreach ($key in $look.Keys) { $theme.$key = $look[$key] }
    $theme | ConvertTo-Json | Set-Content C:\winarchy\config\files\theme.json
}
$theirs = Start-Process 'C:\winarchy\files\target\release\winarchy-files.exe' -ArgumentList 'C:\Users' -PassThru
Start-Sleep 5
$failed = $theirs.HasExited
& C:\pwsh\pwsh.exe -NoProfile -ExecutionPolicy Bypass -File C:\winarchy\files\tools\uitest.ps1 -Only $Only *>&1 | Out-String -Width 220 | Set-Content $log
$failed = $failed -or $LASTEXITCODE -ne 0
$alive = -not $theirs.HasExited
Add-Content $log "window opened by someone else still running: $alive"
Copy-Item "$env:TEMP\uitest-*.png" C:\sandbox -ErrorAction SilentlyContinue
Copy-Item "$env:LOCALAPPDATA\winarchy\files.log" C:\sandbox -ErrorAction SilentlyContinue
exit [int]($failed -or -not $alive)
