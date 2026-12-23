# Runs in the sandbox: the Files UI suite next to a Files window that is not its own.
param([string]$Only = 'views,instance,bin,commands,copy,thumbs,handler,keys')
$log = 'C:\sandbox\files-ui.log'
$theirs = Start-Process 'C:\repo\files\target\release\winarchy-files.exe' -ArgumentList 'C:\Users' -PassThru
Start-Sleep 5
$failed = $theirs.HasExited
& C:\pwsh\pwsh.exe -NoProfile -ExecutionPolicy Bypass -File C:\repo\files\tools\uitest.ps1 -Only $Only *>&1 | Out-String -Width 220 | Set-Content $log
$failed = $failed -or $LASTEXITCODE -ne 0
$alive = -not $theirs.HasExited
Add-Content $log "window opened by someone else still running: $alive"
Copy-Item "$env:TEMP\uitest-*.png" C:\sandbox -ErrorAction SilentlyContinue
Copy-Item "$env:LOCALAPPDATA\winarchy\files.log" C:\sandbox -ErrorAction SilentlyContinue
exit [int]($failed -or -not $alive)
