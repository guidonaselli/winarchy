# Util.ps1 — paths, logging, backups y motor de templates de Winarchy

$script:WinarchySnapshotKeep = 10

function Get-WinarchyRoot {
    # Private/ -> Winarchy/ -> module/ -> <repo>
    (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
}

function Get-WinarchyStateDir {
    $dir = Join-Path (Get-WinarchyRoot) 'state'
    if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
    $dir
}

function Get-WinarchyActiveBar {
    # 'native' o 'yasb' lo fija `winarchy bar use`; ausente, gana la shell nativa salvo en máquinas que
    # ya tenían YASB (un update no les cambia la barra).
    $file = Join-Path (Join-Path (Get-WinarchyRoot) 'state') 'bar'
    $value = if (Test-Path $file) { (Get-Content $file -Raw).Trim() }
    if ($value -in 'native', 'yasb') { return $value }
    if (Get-Command yasbc -ErrorAction SilentlyContinue) { 'yasb' } else { 'native' }
}

function Set-WinarchyFileAtomic {
    <# Escribe a un temporal y lo mueve encima: un lector concurrente ve el archivo viejo o el
       nuevo entero, nunca uno truncado. #>
    param([Parameter(Mandatory)][string]$Path, [Parameter(Mandatory)][string]$Value)
    $tmp = "$Path.tmp"
    Set-Content -Path $tmp -Value $Value -Encoding UTF8 -NoNewline
    Move-Item -Path $tmp -Destination $Path -Force
}

function Get-WinarchyPriorState {
    <# Lo que había en el sistema antes de que Winarchy lo tocara (clave -> valor; $null = no existía). #>
    $file = Join-Path (Get-WinarchyStateDir) 'system-prior.json'
    if (Test-Path $file) { Get-Content $file -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable } else { @{} }
}

function Save-WinarchyPriorState {
    <# Solo la primera vez por clave: un reinstall no debe pisar el original con un valor ya modificado. #>
    param([Parameter(Mandatory)][string]$Key, $Value)
    $state = Get-WinarchyPriorState
    if ($state.ContainsKey($Key)) { return }
    $state[$Key] = $Value
    Set-WinarchyFileAtomic -Path (Join-Path (Get-WinarchyStateDir) 'system-prior.json') -Value ($state | ConvertTo-Json)
}

function Get-WinarchyBackupsDir {
    $dir = Join-Path (Get-WinarchyRoot) 'backups'
    if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
    $dir
}

function Get-WinarchyAhkExe {
    <# AutoHotkey v2 per-machine o per-user; $null si no está instalado. #>
    $found = @(
        "$env:ProgramFiles\AutoHotkey\v2\AutoHotkey64.exe",
        "$env:LOCALAPPDATA\Programs\AutoHotkey\v2\AutoHotkey64.exe"
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $found) { $found = (Get-Command AutoHotkey64.exe -ErrorAction SilentlyContinue)?.Source }
    $found
}

function Get-WinarchyWeztermExe {
    <# wezterm-gui.exe (la GUI; wezterm.exe es el CLI y no abre ventana); $null si falta. #>
    # state\bin\wezterm es un override de esta máquina (p. ej. una nightly): gana al instalado.
    $found = @(
        (Join-Path (Get-WinarchyStateDir) 'bin\wezterm\wezterm-gui.exe'),
        "$env:ProgramFiles\WezTerm\wezterm-gui.exe",
        "$env:LOCALAPPDATA\Programs\WezTerm\wezterm-gui.exe"
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $found) { $found = (Get-Command wezterm-gui.exe -ErrorAction SilentlyContinue)?.Source }
    $found
}

function Get-WinarchyKomorebiExe {
    <# komorebi.exe vía PATH o instalación estándar; $null si no está. #>
    $found = (Get-Command komorebi.exe -ErrorAction SilentlyContinue)?.Source
    if (-not $found) {
        $found = @("$env:ProgramFiles\komorebi\bin\komorebi.exe") |
            Where-Object { Test-Path $_ } | Select-Object -First 1
    }
    $found
}

function Get-WinarchyShareXExe {
    <# ShareX.exe en su ubicación estándar (Program Files o x86); $null si no está. #>
    @("$env:ProgramFiles\ShareX\ShareX.exe", "${env:ProgramFiles(x86)}\ShareX\ShareX.exe") |
        Where-Object { Test-Path $_ } | Select-Object -First 1
}

function Start-WinarchyKomorebi {
    <#
      Arranca komorebi de forma robusta e instantánea. `komorebic start` es flaky en
      algunas máquinas (os error 1920: reintenta y puede colgarse varios segundos), así
      que lanzamos komorebi.exe directo, que arranca al toque y hereda KOMOREBI_CONFIG_HOME
      del entorno (User var que registra install.ps1). No-op si ya está corriendo.
      -Resilient: lo delega en scripts/Start-Komorebi.ps1 (limpia el socket stale, reintenta
      si otra app retiene el foreground y deja log); para reinicios desatendidos, donde un
      arranque fallido pasaba sin rastro.
    #>
    param([switch]$Resilient)
    if (Test-WinarchyProcess 'komorebi') { return }
    if ($Resilient) {
        $launcher = Join-Path (Get-WinarchyRoot) 'scripts\Start-Komorebi.ps1'
        Start-Process powershell.exe -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $launcher
        return
    }
    $exe = Get-WinarchyKomorebiExe
    if (-not $exe) { Write-WinarchyWarn 'komorebi.exe not found; tiling not started.'; return }
    Use-WinarchyNextKomorebiConfig -Directory (Join-Path (Get-WinarchyRoot) 'config\komorebi')
    Start-Process $exe -ArgumentList '--log-level', 'warn' -WindowStyle Hidden
}

function Test-WinarchyAhk {
    <# winarchy.ahk escribe su PID al arrancar: leerlo evita la línea de comando, que depende de WMI. #>
    $path = Join-Path (Get-WinarchyStateDir) 'ahk.pid'
    $ahkPid = if (Test-Path $path) { "$(Get-Content $path -Raw)".Trim() -as [int] }
    [bool]($ahkPid -and (Get-Process -Id $ahkPid -ErrorAction SilentlyContinue)?.ProcessName -like 'AutoHotkey*')
}

function Use-WinarchyNextKomorebiConfig {
    <# Publica lo que `mode save` dejó para este arranque, salvo que komorebi.json se haya escrito después. #>
    param([Parameter(Mandatory)][string]$Directory)
    $next = Get-Item -LiteralPath "$Directory\komorebi.next.json" -ErrorAction SilentlyContinue
    if (-not $next) { return }
    $current = Get-Item -LiteralPath "$Directory\komorebi.json" -ErrorAction SilentlyContinue
    if ($current -and $current.LastWriteTimeUtc -gt $next.LastWriteTimeUtc) { Remove-Item -LiteralPath $next.FullName -Force }
    else { Move-Item -LiteralPath $next.FullName -Destination "$Directory\komorebi.json" -Force }
}

function Write-WinarchyInfo { param([string]$Message) Write-Host "  $Message" }
function Write-WinarchyOk   { param([string]$Message) Write-Host "  [OK] $Message" -ForegroundColor Green }
function Write-WinarchyWarn { param([string]$Message) Write-Host "  [!!] $Message" -ForegroundColor Yellow; Write-WinarchyLog "WARN $Message"; Send-WinarchyNotice $Message }
function Write-WinarchyErr  { param([string]$Message) Write-Host "  [XX] $Message" -ForegroundColor Red; Write-WinarchyLog "ERROR $Message"; Send-WinarchyNotice $Message }

$script:WinarchyNotify = $false

function Send-WinarchyNotice {
    param([string]$Message)
    if (-not $script:WinarchyNotify) { return }
    try { Set-Content -Path (Join-Path (Get-WinarchyStateDir) 'notice.txt') -Value (Get-WinarchyNoticeText $Message) -Encoding UTF8 -NoNewline }
    catch { Write-WinarchyLog "notice not written: $_" }
}

function Write-WinarchyLog {
    <# Una línea de evento en state\winarchy.log (la comparten CLI y AHK). Nunca falla al llamador. #>
    param([string]$Message)
    try {
        # los tests apuntan acá para no ensuciar el log de la máquina
        $path = if ($env:WINARCHY_TEST_LOG) { $env:WINARCHY_TEST_LOG } else { Join-Path (Get-WinarchyStateDir) 'winarchy.log' }
        if ((Test-Path $path) -and (Get-Item $path).Length -gt 512KB) { Move-Item $path "$path.1" -Force }
        Add-Content -Path $path -Value "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss.fff') cli[$PID] $($Message -replace '\r?\n', ' | ')" -Encoding UTF8
    }
    catch { Write-Debug "log: $_" }
}

function Show-WinarchyLogs {
    <# Cola de todos los logs del stack, para diagnosticar sin saber dónde escribe cada uno. #>
    param([int]$Lines = 20)
    $state = Get-WinarchyStateDir
    $paths = @(
        'winarchy.log', 'shell-boot.log', 'uwphost.log', 'proc-exits.log', 'session-autostart.log' | ForEach-Object { Join-Path $state $_ }
        Get-ChildItem "$env:LOCALAPPDATA\winarchy\*.log", "$env:LOCALAPPDATA\komorebi\komorebi*.log" -ErrorAction SilentlyContinue | ForEach-Object FullName
    )
    foreach ($path in $paths | Where-Object { Test-Path $_ }) {
        Write-Host "`n== $path ($((Get-Item $path).LastWriteTime.ToString('yyyy-MM-dd HH:mm:ss')))" -ForegroundColor Cyan
        Get-Content $path -Tail $Lines | ForEach-Object { $_ -replace '\x1b\[[0-9;]*m' } | ForEach-Object {
            # la shell fecha en segundos Unix
            if ($_ -match '^t=(\d+) (.*)$') { "$([DateTimeOffset]::FromUnixTimeSeconds([long]$Matches[1]).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss')) $($Matches[2])" } else { $_ }
        }
    }
}

function New-WinarchySnapshot {
    <# Copia los paths dados a backups/<timestamp>/ antes de tocar nada. Devuelve el dir del snapshot. #>
    param([string[]]$Path = @(), [string]$Label = 'snapshot', [string]$RelativeRoot)
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $dest = Join-Path (Get-WinarchyBackupsDir) "$stamp-$Label"
    New-Item -ItemType Directory -Path $dest -Force | Out-Null
    foreach ($p in $Path) {
        if (Test-Path $p) {
            $relative = if ($RelativeRoot) {
                [IO.Path]::GetRelativePath($RelativeRoot, $p)
            }
            else {
                Split-Path $p -Leaf
            }
            $target = Join-Path $dest $relative
            New-Item -ItemType Directory -Path (Split-Path $target -Parent) -Force | Out-Null
            Copy-Item -Path $p -Destination $target -Recurse -Force
        }
    }
    # Poda por label: `theme set` (y `theme next` en hotkey) crea un snapshot por
    # invocación. Se conservan los N más recientes de ESTE label para que una ráfaga
    # de cambios de theme no desaloje snapshots de otra clase (ej. los de install).
    Get-ChildItem -Path (Get-WinarchyBackupsDir) -Directory -Filter "*-$Label" |
        Sort-Object Name -Descending |
        Select-Object -Skip $script:WinarchySnapshotKeep |
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
    $dest
}

function Backup-WinarchyRegistryKey {
    <# Exporta una clave del registro (formato `reg export`) a backups/<timestamp>-<label>/. #>
    param([Parameter(Mandatory)][string]$Key, [string]$Label = 'registry')
    $dest = Join-Path (Get-WinarchyBackupsDir) "$(Get-Date -Format 'yyyyMMdd-HHmmss')-$Label"
    New-Item -ItemType Directory -Path $dest -Force | Out-Null
    $file = Join-Path $dest (($Key -replace '[\\:]', '_') + '.reg')
    $null = reg.exe export $Key $file /y 2>&1
    if ($LASTEXITCODE -ne 0) { Remove-Item $dest -Recurse -Force -ErrorAction SilentlyContinue; return }
    $dest
}

function ConvertTo-WinarchyFlatContext {
    <# Aplana hashtable anidada a claves "seccion.clave" para el renderer. #>
    param([Parameter(Mandatory)][hashtable]$Data, [string]$Prefix = '')
    $flat = @{}
    foreach ($key in $Data.Keys) {
        $name = if ($Prefix) { "$Prefix.$key" } else { "$key" }
        $value = $Data[$key]
        if ($value -is [hashtable]) {
            $nested = ConvertTo-WinarchyFlatContext -Data $value -Prefix $name
            foreach ($nk in $nested.Keys) { $flat[$nk] = $nested[$nk] }
        }
        else {
            $flat[$name] = $value
        }
    }
    $flat
}

function Invoke-WinarchyTemplate {
    <#
      Renderiza un template reemplazando tokens {{clave}} / {{seccion.clave}}.
      Falla si queda algún token sin resolver (theme incompleto = error temprano).
    #>
    param(
        [Parameter(Mandatory)][string]$TemplatePath,
        [Parameter(Mandatory)][hashtable]$Context
    )
    if (-not (Test-Path $TemplatePath)) { throw "Template not found: $TemplatePath" }
    $content = Get-Content -Path $TemplatePath -Raw -Encoding UTF8
    $rendered = [regex]::Replace($content, '\{\{\s*([\w\.\-]+)\s*\}\}', {
        param($m)
        $token = $m.Groups[1].Value
        if ($Context.ContainsKey($token)) { [string]$Context[$token] }
        else { throw "Unresolved token in $(Split-Path $TemplatePath -Leaf): {{$token}}" }
    })
    $rendered
}

function Test-WinarchyProcess {
    param([Parameter(Mandatory)][string]$Name)
    $null -ne (Get-Process -Name $Name -ErrorAction SilentlyContinue)
}

function Disable-WinarchyXMouse {
    <#
      Apaga el focus-follows-mouse a nivel SO (SPI_SETACTIVEWINDOWTRACKING).
      El modo "Windows" de komorebi enciende este flag y PERSISTE después de
      cerrar komorebi: todo camino de salida (uninstall, rollback) debe llamarlo.
    #>
    if (-not ('WinarchyNative.XMouse' -as [type])) {
        Add-Type -Namespace WinarchyNative -Name XMouse -MemberDefinition @'
[DllImport("user32.dll", SetLastError = true)]
public static extern bool SystemParametersInfo(uint uiAction, uint uiParam, IntPtr pvParam, uint fWinIni);
'@
    }
    # 0x1001 = SPI_SETACTIVEWINDOWTRACKING; 0x03 = SPIF_UPDATEINIFILE | SPIF_SENDCHANGE
    [void][WinarchyNative.XMouse]::SystemParametersInfo(0x1001, 0, [IntPtr]::Zero, 0x03)
}

function Get-WinarchyForegroundExe {
    <#
      Devuelve el nombre del exe (con .exe) de la ventana en primer plano, o $null.
      Se usa para no flotar la ventana equivocada al activar game-mode.
    #>
    if (-not ('WinarchyNative.Fg' -as [type])) {
        Add-Type -Namespace WinarchyNative -Name Fg -MemberDefinition @'
[DllImport("user32.dll")]
public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll", SetLastError = true)]
public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
'@
    }
    $hwnd = [WinarchyNative.Fg]::GetForegroundWindow()
    if ($hwnd -eq [IntPtr]::Zero) { return $null }
    $pid32 = 0
    [void][WinarchyNative.Fg]::GetWindowThreadProcessId($hwnd, [ref]$pid32)
    if ($pid32 -eq 0) { return $null }
    $proc = Get-Process -Id $pid32 -ErrorAction SilentlyContinue
    if (-not $proc) { return $null }
    "$($proc.ProcessName).exe"
}

function Get-WinarchyKomorebiJson {
    <# $null si komorebi no está o no contesta. #>
    param([Parameter(Mandatory)][string]$Query)
    try { Invoke-WinarchyKomorebic $Query | ConvertFrom-Json -ErrorAction SilentlyContinue } catch { }
}

$script:WinarchyKomorebicTimeoutMs = 15000
$script:KomorebiQueries = @{ 'state' = 'State'; 'global-state' = 'GlobalState'; 'monitor-information' = 'MonitorInformation' }

function Read-WinarchyKomorebiSocket {
    <# Manda mensajes JSON (uno por línea) sin arrancar komorebic (3 ms contra 55) y espera a que komorebi los termine.
       Devuelve lo que contestó; $null si no se pudo. #>
    param([Parameter(Mandatory)][string]$Message)
    if ($env:WINARCHY_TEST_LOG) { return $null }   # una prueba nunca le habla al komorebi del escritorio
    $sent = $false
    $socket = [Net.Sockets.Socket]::new([Net.Sockets.AddressFamily]::Unix, [Net.Sockets.SocketType]::Stream, [Net.Sockets.ProtocolType]::Unspecified)
    try {
        $socket.ReceiveTimeout = $script:WinarchyKomorebicTimeoutMs
        $socket.Connect([Net.Sockets.UnixDomainSocketEndPoint]::new("$env:LOCALAPPDATA\komorebi\komorebi.sock"))
        $null = $socket.Send([Text.Encoding]::UTF8.GetBytes($Message))
        $sent = $true
        $socket.Shutdown([Net.Sockets.SocketShutdown]::Send)
        $reply = [IO.MemoryStream]::new()
        $buffer = [byte[]]::new(65536)
        while (($read = $socket.Receive($buffer)) -gt 0) { $reply.Write($buffer, 0, $read) }
        [Text.Encoding]::UTF8.GetString($reply.ToArray())
    }
    catch [Net.Sockets.SocketException] {
        if ($_.Exception.SocketErrorCode -eq 'TimedOut') { throw "komorebi did not answer in $($script:WinarchyKomorebicTimeoutMs / 1000) s." }
        if ($sent) { '' }   # ya entregado: con $null, quien llama repetiría los movimientos
    }
    finally { $socket.Dispose() }
}

function Invoke-WinarchyKomorebiSequence {
    <# Una secuencia de foco y movimientos por una sola conexión: komorebi atiende cada conexión en su propio hilo y entre dos no hay orden. #>
    param([Parameter(Mandatory)][object[]]$Commands)
    $messages = foreach ($command in $Commands) {
        switch ($command[0]) {
            'focus-monitor-workspace' { "{`"type`":`"FocusMonitorWorkspaceNumber`",`"content`":[$($command[1]),$($command[2])]}" }
            'cycle-focus' { "{`"type`":`"CycleFocusWindow`",`"content`":`"$((Get-Culture).TextInfo.ToTitleCase($command[1]))`"}" }
            'cycle-move' { "{`"type`":`"CycleMoveWindow`",`"content`":`"$((Get-Culture).TextInfo.ToTitleCase($command[1]))`"}" }
            default { throw "komorebi sequence: unknown command '$_'." }
        }
    }
    if ($null -ne (Read-WinarchyKomorebiSocket -Message ($messages -join "`n"))) { return }
    foreach ($command in $Commands) { $null = Invoke-WinarchyKomorebic @command }
}

function Invoke-WinarchyKomorebic {
    <#
      Corre komorebic sin abrir una ventana de consola y devuelve su stdout.

      `& komorebic ...` desde un proceso sin consola propia (el daemon de slots corre oculto)
      hace que Windows le asigne una consola nueva a cada invocación: una ventana que komorebi
      tilea por un instante. Para el reconciliador eso es una realimentación —ve aparecer una
      ventana, reconcilia, y al reconciliar abre otra—, así que acá se lanza el proceso con
      CreateNoWindow y stdout redirigido.
    #>
    param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Arguments)
    if ($Arguments.Count -eq 1 -and $script:KomorebiQueries.ContainsKey($Arguments[0])) {
        $reply = Read-WinarchyKomorebiSocket -Message "{`"type`":`"$($script:KomorebiQueries[$Arguments[0]])`"}"
        if ("$reply".Trim()) { return $reply }
    }
    $exe = (Get-Command komorebic -ErrorAction SilentlyContinue)?.Source
    if (-not $exe) { throw 'komorebic not found in PATH.' }
    # una prueba sin mock falla acá en vez de mover las ventanas del escritorio
    if ($env:WINARCHY_TEST_LOG -and $exe -like '*.exe' -and -not $script:KomorebiQueries.ContainsKey($Arguments[0])) { throw "komorebic $($Arguments -join ' ') reached from a test." }
    $info = [System.Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $exe
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $process = [System.Diagnostics.Process]::Start($info)
    # leer en paralelo: un stderr lleno no puede trabar a komorebic
    $out = $process.StandardOutput.ReadToEndAsync()
    $errors = $process.StandardError.ReadToEndAsync()
    $timeout = $script:WinarchyKomorebicTimeoutMs
    if (-not [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($process.WaitForExitAsync(), $out, $errors), $timeout)) {
        # solo el cliente: sin el árbol, que incluiría a un komorebi recién lanzado
        try { $process.Kill() } catch { }
        throw "komorebic $($Arguments -join ' ') did not answer in $($timeout / 1000) s."
    }
    $out.Result
}
