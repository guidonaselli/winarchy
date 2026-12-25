# Measure-LoadTimes.ps1 — cuánto tardan la terminal, la CLI, las superficies y el último inicio de sesión.
# Solo mide: la mediana de -Runs corridas, en milisegundos. -Windows además abre y cierra Files y WezTerm;
# -Theme reaplica el tema puesto; -Keys aprieta Win+Espacio y Esc, así que no hay que tocar el teclado.
param([int]$Runs = 9, [switch]$Windows, [switch]$Theme, [switch]$Keys, [string]$Files, [string]$Json)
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

# del atajo al menú a la vista: teclas de verdad, así entra también lo que tarda AHK
function Measure-Menu {
    Add-Type -Namespace Measure -Name Native -MemberDefinition @'
[DllImport("user32")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
[DllImport("user32", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, IntPtr title);
[DllImport("user32")] public static extern bool IsWindowVisible(IntPtr window);
'@
    $send = { param([int[]]$Codes) foreach ($c in $Codes) { [Measure.Native]::keybd_event($c, 0, 0, 0) }; [array]::Reverse($Codes); foreach ($c in $Codes) { [Measure.Native]::keybd_event($c, 0, 2, 0) } }
    $wait = {
        param([bool]$Shown)
        $limit = [Diagnostics.Stopwatch]::StartNew()
        while ([Measure.Native]::IsWindowVisible([Measure.Native]::FindWindow('WinarchyShellMenu', 0)) -ne $Shown) {
            if ($limit.Elapsed.TotalSeconds -gt 3) { throw "the menu did not $(if ($Shown) { 'open' } else { 'close' })" }
            Start-Sleep -Milliseconds 1
        }
        $limit.Elapsed.TotalMilliseconds
    }
    $times = @(foreach ($i in 0..$Runs) { & $send 0x5B, 0x20; & $wait $true; Start-Sleep -Milliseconds 300; & $send 0x1B; $null = & $wait $false; Start-Sleep -Milliseconds 300 }) | Select-Object -Skip 1 | Sort-Object
    [pscustomobject]@{ Name = 'Win+Space to menu'; Median = [math]::Round($times[[math]::Floor($Runs / 2)]); Min = [math]::Round($times[0]); Max = [math]::Round($times[-1]) }
}

# lo que corre quien escribe winarchy; sin el .exe, cada comando arranca un PowerShell
$cli = @("$root\bin\winarchy.exe", "$root\bin\winarchy.cmd") | Where-Object { Test-Path $_ } | Select-Object -First 1
$results = @(
    Measure-Median 'pwsh without profile' { & $pwsh -NoLogo -NoProfile -Command exit }
    Measure-Median 'pwsh -Command with profile' { & $pwsh -NoLogo -Command exit }
    # con consola propia y oculta: sin ella PowerShell no carga PSReadLine ni el prompt
    Measure-Median 'terminal to first prompt' {
        $terminal = Start-Process $pwsh '-NoLogo -NoExit -Command "$null = prompt; [Environment]::Exit(0)"' -WindowStyle Hidden -PassThru
        if (-not $terminal.WaitForExit(20000)) { $terminal.Kill(); throw 'the terminal showed no prompt' }
    }
    Measure-Median 'import the module' { & $pwsh -NoLogo -NoProfile -Command "Import-Module '$root\module\Winarchy'" }
    Measure-Median 'theme list, new PowerShell' { & "$root\bin\winarchy.cmd" theme list }
    Measure-Median 'winarchy theme list' { & $cli theme list }
    Measure-Median 'winarchy doctor' { & $cli doctor }
    if ($Theme) {
        $current = (Get-Content "$root\state\current-theme" -Raw).Trim()
        Measure-Median 'winarchy theme set' { & $cli theme set $current }
    }
    if ($Keys) { Measure-Menu }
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
foreach ($name in 'AutoHotkey64', 'komorebi') { Add-Mark $name ($all | Where-Object ProcessName -eq $name | Sort-Object StartTime | Select-Object -First 1).StartTime }
$started = Get-Content (Join-Path $root 'state\session-autostart.log') -ErrorAction SilentlyContinue | Where-Object { $_ -match '^(\S+) started:' } | ForEach-Object { [datetime]$matches[1] } | Where-Object { $_ -ge $logon -and $_ -lt $logon.AddMinutes(5) }
Add-Mark 'first startup app' ($started | Select-Object -First 1)
Add-Mark 'last startup app' ($started | Select-Object -Last 1)
"Last sign-in ($($logon.ToString('s'))), seconds after it:"
$marks.GetEnumerator() | ForEach-Object { '  {0,-20} {1,6}' -f $_.Key, $_.Value }
if ($Json) { [ordered]@{ times = $results; signIn = $marks } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $Json }
