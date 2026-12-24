# Measure-LoadTimes.ps1 — cuánto tardan la terminal, la CLI, las superficies y el último inicio de sesión.
# Solo mide: la mediana de -Runs corridas, en milisegundos. -Windows además abre y cierra Files y WezTerm.
param([int]$Runs = 9, [switch]$Windows, [string]$Files, [string]$Json)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$pwsh = (Get-Process -Id $PID).Path

function Measure-Median([string]$Name, [scriptblock]$Action) {
    # la primera calienta el caché de disco y no cuenta
    & $Action | Out-Null
    $times = @(foreach ($i in 1..$Runs) { $w = [Diagnostics.Stopwatch]::StartNew(); & $Action | Out-Null; $w.Elapsed.TotalMilliseconds }) | Sort-Object
    [pscustomobject]@{ Name = $Name; Median = [math]::Round($times[[math]::Floor($Runs / 2)]); Min = [math]::Round($times[0]); Max = [math]::Round($times[-1]) }
}

# desde que se pide hasta que la ventana se ve; se cierra solo lo que abrió esta medición
function Open-Window([string]$Exe, [string[]]$Arguments) {
    $process = Start-Process $Exe -ArgumentList $Arguments -PassThru
    try {
        $limit = [Diagnostics.Stopwatch]::StartNew()
        while ($process.MainWindowHandle -eq 0) {
            if ($limit.Elapsed.TotalSeconds -gt 20 -or $process.HasExited) { throw "$Exe showed no window" }
            Start-Sleep -Milliseconds 5
            $process.Refresh()
        }
    }
    finally { if (-not $process.HasExited) { $process.Kill() } }
}

$results = @(
    Measure-Median 'pwsh without profile' { & $pwsh -NoLogo -NoProfile -Command exit }
    Measure-Median 'pwsh with profile' { & $pwsh -NoLogo -Command 'prompt | Out-Null' }
    Measure-Median 'import the module' { & $pwsh -NoLogo -NoProfile -Command "Import-Module '$root\module\Winarchy'" }
    Measure-Median 'winarchy theme list' { & "$root\bin\winarchy.cmd" theme list }
    if (Test-Path "$root\bin\winarchy.exe") { Measure-Median 'winarchy theme list (exe)' { & "$root\bin\winarchy.exe" theme list } }
    Measure-Median 'winarchy doctor' { & "$root\bin\winarchy.cmd" doctor }
    if ($Windows) {
        if (-not $Files) { $Files = "$root\files\target\release\winarchy-files.exe" }
        Measure-Median 'Files window' { Open-Window $Files "`"$env:SystemRoot`"" }
        $wezterm = "$root\state\bin\wezterm\wezterm-gui.exe"
        if (-not (Test-Path $wezterm)) { $wezterm = "$env:ProgramFiles\WezTerm\wezterm-gui.exe" }
        Measure-Median 'WezTerm window' { Open-Window $wezterm @('--config-file', "`"$root\config\wezterm\wezterm.lua`"", 'start', '--always-new-process') }
    }
)
$results | Format-Table -AutoSize | Out-Host

$session = (Get-Process -Id $PID).SessionId
$all = Get-Process | Where-Object { $_.SessionId -eq $session -and $_.StartTime }
$logon = ($all | Where-Object ProcessName -eq 'sihost' | Sort-Object StartTime | Select-Object -First 1).StartTime
$marks = [ordered]@{}
function Add-Mark([string]$Name, $At) { if ($At -and $At -ge $logon.AddSeconds(-1) -and $At -lt $logon.AddMinutes(5)) { $marks[$Name] = [math]::Round(($At - $logon).TotalSeconds, 1) } }
$first = foreach ($log in 'shell-boot.log.1', 'shell-boot.log') {
    Get-Content (Join-Path $root "state\$log") -ErrorAction SilentlyContinue | Where-Object { $_ -match '^t=(\d+) .* start session_shell' } |
        ForEach-Object { [DateTimeOffset]::FromUnixTimeSeconds([long]$matches[1]).LocalDateTime }
}
Add-Mark 'shell' ($first | Where-Object { $_ -ge $logon.AddSeconds(-1) } | Select-Object -First 1)
foreach ($name in 'AutoHotkey64', 'winarchy-assistant', 'komorebi') { Add-Mark $name ($all | Where-Object ProcessName -eq $name | Sort-Object StartTime | Select-Object -First 1).StartTime }
$started = Get-Content (Join-Path $root 'state\session-autostart.log') -ErrorAction SilentlyContinue | Where-Object { $_ -match '^(\S+) started:' } | ForEach-Object { [datetime]$matches[1] } | Where-Object { $_ -ge $logon -and $_ -lt $logon.AddMinutes(5) }
Add-Mark 'first startup app' ($started | Select-Object -First 1)
Add-Mark 'last startup app' ($started | Select-Object -Last 1)
"Last sign-in ($($logon.ToString('s'))), seconds after it:"
$marks.GetEnumerator() | ForEach-Object { '  {0,-20} {1,6}' -f $_.Key, $_.Value }
if ($Json) { [ordered]@{ times = $results; signIn = $marks } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $Json }
