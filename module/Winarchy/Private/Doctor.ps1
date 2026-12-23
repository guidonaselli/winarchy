# Doctor.ps1 — `winarchy doctor`: diagnóstico verde/rojo del stack con remediación

function Get-WinarchyConfigEnvironmentChecks {
    param(
        [Parameter(Mandatory)][string]$Root,
        [AllowNull()][AllowEmptyString()][string]$ProcessKomorebi = $env:KOMOREBI_CONFIG_HOME,
        [AllowNull()][AllowEmptyString()][string]$ProcessYasb = $env:YASB_CONFIG_HOME,
        [AllowNull()][AllowEmptyString()][string]$UserKomorebi = [Environment]::GetEnvironmentVariable('KOMOREBI_CONFIG_HOME', 'User'),
        [AllowNull()][AllowEmptyString()][string]$UserYasb = [Environment]::GetEnvironmentVariable('YASB_CONFIG_HOME', 'User'),
        [AllowNull()][AllowEmptyString()][string]$ProcessWezterm = $env:WEZTERM_CONFIG_FILE,
        [AllowNull()][AllowEmptyString()][string]$UserWezterm = [Environment]::GetEnvironmentVariable('WEZTERM_CONFIG_FILE', 'User')
    )
    $expectedKomorebi = Join-Path $Root 'config\komorebi'
    $expectedYasb = Join-Path $Root 'config\yasb'
    $expectedWezterm = Join-Path $Root 'config\wezterm\wezterm.lua'
    @(
        [pscustomobject]@{
            Name = 'config env vars in current process'
            Ok = $ProcessKomorebi -eq $expectedKomorebi -and $ProcessYasb -eq $expectedYasb -and $ProcessWezterm -eq $expectedWezterm
            Detail = "KOMOREBI_CONFIG_HOME=$ProcessKomorebi; YASB_CONFIG_HOME=$ProcessYasb; WEZTERM_CONFIG_FILE=$ProcessWezterm"
            Fix = 'reopen the terminal or run winarchy reload'
        },
        [pscustomobject]@{
            Name = 'config env vars registered for user'
            Ok = $UserKomorebi -eq $expectedKomorebi -and $UserYasb -eq $expectedYasb -and $UserWezterm -eq $expectedWezterm
            Detail = "KOMOREBI_CONFIG_HOME=$UserKomorebi; YASB_CONFIG_HOME=$UserYasb; WEZTERM_CONFIG_FILE=$UserWezterm"
            Fix = '.\install.ps1  (registers them for future processes)'
        }
    )
}

function Invoke-WinarchyDoctor {
    $root = Get-WinarchyRoot
    $checks = [System.Collections.Generic.List[object]]::new()
    function Add-Check {
        param([string]$Name, [bool]$Ok, [string]$Detail, [string]$Fix = '')
        $checks.Add([pscustomobject]@{ Name = $Name; Ok = $Ok; Detail = $Detail; Fix = $Fix })
    }

    # --- Procesos core vivos -------------------------------------------------
    Add-Check 'komorebi running' (Test-WinarchyProcess 'komorebi') `
        'tiling window manager' 'komorebic start'
    # Un solo proceso yasb: con >1 vivo, cada uno mantiene su suscripción al named pipe
    # de komorebi y las barras pelean el foco mandando FocusWorkspaceNumber(0) — el
    # sintoma es "salto al workspace 1" al minimizar o abrir un juego.
    if ((Get-WinarchyActiveBar) -eq 'yasb') {
        $yasbCount = @(Get-Process -Name 'yasb' -ErrorAction SilentlyContinue).Count
        Add-Check 'YASB running (single instance)' ($yasbCount -eq 1) `
            $(if ($yasbCount -eq 0) { 'status bar down' } elseif ($yasbCount -eq 1) { 'status bar' } else { "$yasbCount yasb processes — duplicate komorebi subscribers" }) `
            $(if ($yasbCount -gt 1) { 'winarchy reload  (kill+start leaves a single subscriber)' } else { 'yasbc start  (or launch YASB from the Start Menu)' })
    }
    else {
        $sessionId = [Diagnostics.Process]::GetCurrentProcess().SessionId
        $shellCount = @(Get-Process -Name 'winarchy-shell' -ErrorAction SilentlyContinue | Where-Object SessionId -eq $sessionId).Count
        Add-Check 'native shell running (single instance)' ($shellCount -eq 1) `
            $(if ($shellCount -eq 0) { 'status bar down' } elseif ($shellCount -eq 1) { 'status bar' } else { "$shellCount winarchy-shell processes" }) `
            'winarchy reload'
        $panics = @(Get-WinarchyShellFailures | Where-Object Time -gt ([DateTime]::UtcNow.AddDays(-1)))
        Add-Check 'no shell crashes in 24 h' ($panics.Count -eq 0) `
            $(if ($panics) { "$($panics.Count) crash(es), last: $($panics[-1].Signature)" } else { 'none in state\shell-boot.log' }) `
            'winarchy health  (failures by signature); details in state\shell-boot.log'
    }
    # Los cuelgues de programas ajenos quedan en el registro, pero no son un problema del stack.
    $news = @(Get-WinarchyHealthNews | Where-Object signature -notmatch '^hang (?!winarchy|komorebi)')
    Add-Check 'no new failures recorded' ($news.Count -eq 0) `
        $(if ($news) { @($news | ForEach-Object { "$($_.signature) (+$($_.count - $_.seen))" }) -join '; ' } else { 'nothing since the last winarchy health' }) `
        'winarchy health  (lists them and marks them as seen)'
    $uwp = Get-WinarchyUwphostState
    if ($uwp.State -ne 'off') {
        Add-Check 'UWP host (Store apps in the session shell)' ($uwp.State -in 'ready', 'starting' -or -not (Test-WinarchySessionShellMarker)) `
            "$($uwp.State): $($uwp.Detail)" $(if ($uwp.State -eq 'blocked') { 'winarchy uwphost retry, then sign out and back in' } else { 'sign out and back in; details in state\uwphost.log' })
    }
    if (Test-WinarchyBarDock) {
        $want = Get-WinarchyDockWorkAreaOffset
        $json = Join-Path (Get-WinarchyRoot) 'config\komorebi\komorebi.json'
        # un komorebi.json ausente o editado a mano se informa como chequeo fallido, no corta doctor
        $have = try {
            $cfg = Get-Content $json -Raw -ErrorAction Stop | ConvertFrom-Json
            $perMonitor = @($cfg.monitors | Where-Object { $_.PSObject.Properties['work_area_offset'] } | ForEach-Object work_area_offset) | Select-Object -First 1
            if ($perMonitor) { $perMonitor } else { $cfg.global_work_area_offset }
        }
        catch { $null }
        Add-Check 'native taskbar in auto-hide (dock on)' (Test-WinarchyTaskbarAutoHide) `
            'the dock draws over the taskbar strip otherwise' 'winarchy taskbar autohide'
        Add-Check 'dock reserved area in komorebi' ($have -and $have.top -eq $want.Top -and $have.bottom -eq $want.Bottom) `
            "dock on: komorebi reserves top=$($want.Top) bottom=$($want.Bottom)" 'winarchy bar dock on  (re-renders komorebi.json)'
    }
    if ((Test-WinarchyBarDock) -and (Get-WinarchyActiveBar) -ne 'yasb') {
        $hook = Get-WinarchyTrayHookPath
        Add-Check 'tray icons in the dock (YASB tray hook)' ([bool]$hook) `
            $(if ($hook) { $hook } else { 'not found: the dock tray button opens the native tray instead' }) `
            'winarchy bar use yasb; winarchy bar use native  (installs the pinned YASB, which ships the hook)'
    }
    if (Test-WinarchyProcess 'komorebi') {
        Add-Check 'komorebi sees every monitor' (Test-WinarchyMonitorHealth) `
            'one komorebi monitor per connected display' 'winarchy reload'
    }
    # Primero por PID file (winarchy.ahk lo escribe al arrancar; CommandLine depende
    # de WMI/CIM, que no está disponible en todos los entornos)
    $ahkAlive = $false
    $ahkPidFile = Join-Path $root 'state\ahk.pid'
    if (Test-Path $ahkPidFile) {
        $ahkPid = (Get-Content $ahkPidFile -Raw).Trim() -as [int]
        $ahkProc = if ($ahkPid) { Get-Process -Id $ahkPid -ErrorAction SilentlyContinue } else { $null }
        $ahkAlive = $ahkProc -and $ahkProc.ProcessName -like 'AutoHotkey*'
    }
    if (-not $ahkAlive) {
        $ahkAlive = $null -ne (Get-Process -Name 'AutoHotkey*' -ErrorAction SilentlyContinue |
            Where-Object { $_.CommandLine -like '*winarchy.ahk*' })
    }
    Add-Check 'AHK winarchy.ahk running' $ahkAlive `
        'sole hotkey owner' "AutoHotkey64.exe `"$root\config\ahk\winarchy.ahk`""
    Add-Check 'Flow Launcher running' (Test-WinarchyProcess 'Flow.Launcher') `
        'launcher' "& `"$env:LOCALAPPDATA\FlowLauncher\Flow.Launcher.exe`""
    # Solo importa si hay slots declarados: sin ellos el daemon no tendría nada que hacer.
    $slotPrefs = @(Import-WinarchyWindowPrefs | Where-Object { $null -ne $_.Slot })
    if ($slotPrefs.Count -gt 0) {
        Add-Check 'window slots daemon running' (Test-WinarchyWindowSlots) `
            "keeps $($slotPrefs.Count) window(s) in their tile position" `
            'winarchy reload   (or run scripts\Start-WindowSlots.ps1 hidden)'
    }

    # Opt-in: sin `assistant.enabled` el asistente no se espera.
    if (Test-Path (Join-Path $root 'state\assistant.enabled')) {
        Add-Check 'voice assistant running' (Test-WinarchyAssistantRunning) `
            'push-to-talk: hold SUPER+CapsLock' 'winarchy assistant on'
    }

    # --- Estado de sesión stale ------------------------------------------------
    # komorebi.sock es AF_UNIX: si komorebi crasheó, el archivo queda y el próximo
    # arranque no bindea hasta limpiarlo (komorebi "offline al boot, no levanta solo").
    $sock = Join-Path $env:LOCALAPPDATA 'komorebi\komorebi.sock'
    $staleSock = (Test-Path $sock) -and -not (Test-WinarchyProcess 'komorebi')
    Add-Check 'no stale komorebi socket' (-not $staleSock) `
        $(if ($staleSock) { "$sock left behind by a dirty exit" } else { 'clean' }) `
        'Remove-Item "$env:LOCALAPPDATA\komorebi\komorebi.sock"; then .\scripts\Start-Komorebi.ps1'

    # komorebi elevado no maneja bien las ventanas y rompe su pipe para el resto del stack.
    # Un proceso elevado niega MainModule a quien no lo está; si el doctor mismo corre
    # elevado no hay forma de distinguirlos, así que ahí no se chequea.
    $selfElevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    if (-not $selfElevated) {
        $komoProc = Get-Process -Name 'komorebi' -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($komoProc) {
            $komoElevated = try { $null = $komoProc.MainModule; $false } catch { $true }
            Add-Check 'komorebi not elevated' (-not $komoElevated) `
                $(if ($komoElevated) { 'komorebi runs as administrator' } else { 'normal user process' }) `
                'Stop-Process -Name komorebi; then relaunch it from a normal (non-admin) shell: .\scripts\Start-Komorebi.ps1'
        }
    }

    # Un TOML de usuario con un error de sintaxis rompe `theme set`, `game-mode` y `rules`.
    $badToml = foreach ($rel in 'games.toml', 'games.user.toml', 'config\windows.toml', 'config\komorebi\rules.toml') {
        $file = Join-Path $root $rel
        if (-not (Test-Path $file)) { continue }
        try { $null = Import-WinarchyToml -Path $file } catch { "$rel ($($_.Exception.Message))" }
    }
    Add-Check 'user TOML files parse' (-not $badToml) `
        $(if ($badToml) { @($badToml) -join '; ' } else { 'games, windows and rules files OK' }) `
        'fix the line the message points at (or delete the file if it is generated)'

    # game-mode.flag es estado de sesión: si sobrevive a un crash/reboot, AHK arranca
    # creyéndose en juego y deja el AccentWatch inerte sin ninguna señal visible.
    $gameFlag = (Test-Path (Get-WinarchyGameModeFlag)) -and -not (Test-WinarchyAutoGameFlag)
    $anyGameRunning = $false
    if ($gameFlag) {
        $running = (Get-Process -ErrorAction SilentlyContinue).ProcessName
        $anyGameRunning = $null -ne (Get-WinarchyGames | Where-Object { $running -contains ($_ -replace '\.exe$') })
    }
    Add-Check 'no orphan game-mode flag' (-not ($gameFlag -and -not $anyGameRunning)) `
        $(if (-not $gameFlag) { 'game-mode off' } elseif ($anyGameRunning) { 'game-mode on with a registered game running' } else { 'flag set but no games.toml process alive' }) `
        'winarchy game-mode off'

    # Una preferencia que apunta a un monitor desconectado no se aplica y hoy eso es mudo:
    # la app aparece donde cae y parece que el stack se olvidó de la preferencia.
    $prefs = @(Import-WinarchyWindowPrefs)
    $orphanPrefs = @()
    if ($prefs.Count -gt 0 -and (Test-WinarchyProcess 'komorebi')) {
        $monitorMap = Get-WinarchyMonitorIndexMap -State (Get-WinarchyKomorebiState)
        $orphanPrefs = @($prefs | Where-Object { -not $monitorMap.ContainsKey($_.Monitor) })
    }
    Add-Check 'window placements resolve' ($orphanPrefs.Count -eq 0) `
        $(if ($prefs.Count -eq 0) { 'none saved' } elseif ($orphanPrefs.Count -eq 0) { "$($prefs.Count) placement(s) OK" } else { "monitor missing for: $($orphanPrefs.Exe -join ', ')" }) `
        'winarchy layout list  (then re-save or: winarchy layout forget <exe>)'

    # --- Autostart (Scheduled Tasks At-LogOn) ----------------------------------
    $autostart = Get-WinarchyAutostartStatus
    $autoMissing = @($autostart.Keys | Where-Object { -not $autostart[$_] })
    Add-Check 'autostart registered' ($autoMissing.Count -eq 0) `
        $(if ($autoMissing) { "missing: $($autoMissing -join ', ')" } else { 'At-LogOn tasks present' }) `
        '.\install.ps1 -Activate  (registers the At-LogOn tasks)'

    # Mover el repo deja las tareas apuntando al lugar viejo: fallan en silencio en cada login.
    $staleTasks = foreach ($task in 'komorebi', 'yasb', 'shell', 'window-slots', 'net-icon', 'health', 'ahk') {
        $xml = & schtasks.exe /Query /TN "\Winarchy\$task" /XML 2>$null
        if ($LASTEXITCODE -eq 0 -and $xml -and "$xml" -notlike "*$root*") { $task }
    }
    Add-Check 'autostart tasks point at this repo' (-not $staleTasks) `
        $(if ($staleTasks) { "old path in: $(@($staleTasks) -join ', ')" } else { 'task paths match' }) `
        '.\install.ps1 -Activate  (re-registers them with the current path)'

    # --- Configs parseables ---------------------------------------------------
    $komorebiJson = Join-Path $root 'config\komorebi\komorebi.json'
    $komorebiOk = $false
    if (Test-Path $komorebiJson) {
        try { Get-Content $komorebiJson -Raw | ConvertFrom-Json | Out-Null; $komorebiOk = $true } catch { }
    }
    Add-Check 'komorebi.json valid' $komorebiOk `
        $komorebiJson 'winarchy theme set <theme>  (regenerates it)'

    # Las reglas de ASC que pierden contra una capa superior no son un error (para eso
    # existe la precedencia), pero tienen que ser visibles: si una ventana se porta raro,
    # esta lista es el primer lugar donde mirar.
    $ascPath = Get-WinarchyAscPath
    if (Test-Path $ascPath) {
        $lock = Import-WinarchyToml -Path (Join-Path $root 'versions.lock.toml')
        $pinned = $lock.ContainsKey('asc') -and (Get-FileHash $ascPath -Algorithm SHA256).Hash.ToLower() -eq $lock['asc']['sha256']
        $ascInfo = if ($lock.ContainsKey('asc')) { "pinned $($lock['asc']['date']) ($($lock['asc']['commit'].Substring(0, 7)))" } else { 'not pinned in versions.lock.toml' }
        Add-Check 'community app rules vendored' $pinned `
            "$(Get-WinarchyAscAppCount) community app rules, $ascInfo" `
            'winarchy rules sync --apply  (re-pins the vendored copy)'
        $collisions = @(Get-WinarchyAppRuleCollisions)
        Add-Check 'app rule collisions' $true `
            $(if ($collisions.Count -eq 0) { 'no ASC rule overridden' }
              else { "$($collisions.Count) ASC rule(s) overridden: $((($collisions | Select-Object -First 4).App | Sort-Object -Unique) -join ', ')" }) `
            'winarchy rules collisions  (full list)'
    }

    $themesOk = $true; $themesDetail = @()
    foreach ($t in Get-WinarchyThemes) {
        try {
            $data = Expand-WinarchyThemePalette -Theme (Import-WinarchyToml -Path (Join-Path (Get-WinarchyThemesDir) "$t\theme.toml"))
            $missing = @(Test-WinarchyThemeData -Theme $data)
            if ($missing.Count -gt 0) { $themesOk = $false; $themesDetail += "$t (missing: $($missing -join ','))" }
        }
        catch { $themesOk = $false; $themesDetail += "$t (does not parse)" }
    }
    Add-Check 'themes valid' $themesOk `
        ($(if ($themesDetail) { $themesDetail -join '; ' } else { "$((@(Get-WinarchyThemes)).Count) themes OK" })) `
        'fix the theme.toml listed above'

    # --- Enlaces / env vars ----------------------------------------------------
    foreach ($configCheck in Get-WinarchyConfigEnvironmentChecks -Root $root) {
        Add-Check $configCheck.Name $configCheck.Ok $configCheck.Detail $configCheck.Fix
    }

    # --- Versiones vs lockfile ---------------------------------------------------
    $lock = Import-WinarchyToml -Path (Join-Path $root 'versions.lock.toml')
    $komorebicCmd = Get-Command komorebic -ErrorAction SilentlyContinue
    $verOk = $false; $verDetail = 'komorebic is not on PATH'
    if ($komorebicCmd) {
        $installed = (& komorebic --version 2>$null | Select-Object -First 1) -replace '[^\d\.]', ''
        $verOk = $installed -eq $lock['core']['komorebi']
        $verDetail = "installed=$installed lockfile=$($lock['core']['komorebi'])"
    }
    Add-Check 'komorebi at lockfile version' $verOk $verDetail `
        'winarchy update --core  (or reinstall the pinned version)'

    # Todo lo pinneado se verifica. Antes solo se miraba komorebi, así que YASB se quedó
    # cuatro versiones atrás sin que nada lo dijera (winget oculta los paquetes pinneados).
    foreach ($pinned in @(
        @{ Name = 'YASB'; Key = 'yasb'; Path = (Get-Command yasb -ErrorAction SilentlyContinue)?.Source },
        @{ Name = 'Flow Launcher'; Key = 'flow'; Path = "$env:LOCALAPPDATA\FlowLauncher\Flow.Launcher.exe" },
        @{ Name = 'AutoHotkey v2'; Key = 'ahk'; Path = Get-WinarchyAhkExe },
        @{ Name = 'WezTerm'; Key = 'wezterm'; Path = Get-WinarchyWeztermExe },
        @{ Name = 'Everything'; Key = 'everything'; Path = "$env:ProgramFiles\Everything\Everything.exe" }
    )) {
        $found = $pinned.Path -and (Test-Path $pinned.Path)
        if (-not $found -and ($pinned.Key -eq 'everything' -or ($pinned.Key -eq 'yasb' -and (Get-WinarchyActiveBar) -ne 'yasb'))) { continue }   # opcionales
        $installed = if ($found) { (Get-Item $pinned.Path).VersionInfo.ProductVersion } else { $null }
        # Flow reporta 4 componentes (2.1.3.0) contra el 2.1.3 del lockfile
        $pin = $lock['core'][$pinned.Key]
        $matchesLock = $installed -and ($installed -eq $pin -or $installed.StartsWith("$pin."))
        if ($pinned.Key -eq 'wezterm' -and $found -and $pinned.Path.StartsWith((Get-WinarchyStateDir), [StringComparison]::OrdinalIgnoreCase)) {
            Add-Check 'WezTerm local override' $true "$($pinned.Path) wins over the pinned $pin; delete that folder to go back"
            continue
        }
        Add-Check "$($pinned.Name) at lockfile version" ([bool]$matchesLock) `
            $(if ($installed) { "installed=$installed lockfile=$($lock['core'][$pinned.Key])" } else { 'not found on disk' }) `
            'winarchy update --core  (or reinstall the pinned version)'
    }

    # Sin el wezterm.lua generado, WezTerm arranca con sus defaults: ni theme ni keybinds.
    $weztermConfig = Join-Path $root 'config\wezterm\wezterm.lua'
    Add-Check 'wezterm.lua generated' (Test-Path $weztermConfig) `
        $(if (Test-Path $weztermConfig) { $weztermConfig } else { 'missing: WezTerm would start with its own defaults' }) `
        'winarchy theme set <name>  (regenerates every managed config)'

    # ShareX no se verificaba y de él dependen cinco hotkeys, `winarchy screenshot` y la
    # creación de webapps: sin él esos atajos fallan en silencio.
    $sharex = Get-WinarchyShareXExe
    Add-Check 'ShareX installed' ([bool]$sharex) `
        $(if ($sharex) { "screenshots, screen recording and webapps — $((Get-Item $sharex).VersionInfo.ProductVersion)" } else { 'missing: SUPER+Shift+S/W/P/V/G and `winarchy screenshot` will fail' }) `
        'winget install ShareX.ShareX'

    $index = Get-WinarchyIndexState
    $indexChoice = Join-Path (Get-WinarchyStateDir) 'index'
    $indexUnwanted = $index.State -eq 'Off' -and (Test-Path -LiteralPath $indexChoice) -and (Get-Content -LiteralPath $indexChoice -Raw).Trim() -eq 'off'
    Add-Check 'file index answers' ($indexUnwanted -or $index.State -eq 'Reading' -or ($index.State -eq 'Ready' -and $index.Volumes.Health -contains 'ready')) `
        $(if ($indexUnwanted) { 'turned off: the menu finds no files and Files uses the Windows index' }
            elseif ($index.State -eq 'Reading') { 'still reading the disks' }
            elseif ($index.State -eq 'Ready') { ($index.Volumes | ForEach-Object { "$($_.Label) $($_.Health), $($_.Entries.ToString('N0'))" }) -join '; ' }
            else { "$($index.State.ToLower()): the menu finds no files" }) `
        'winarchy index on'

    if (@("$env:ProgramFiles\Everything\Everything.exe", "${env:ProgramFiles(x86)}\Everything\Everything.exe") | Where-Object { Test-Path $_ }) {
        $explorerSettings = Join-Path "$env:APPDATA\FlowLauncher" 'Settings\Plugins\Flow.Launcher.Plugin.Explorer\Settings.json'
        $explorer = if (Test-Path $explorerSettings) { Get-Content $explorerSettings -Raw | ConvertFrom-Json }
        $legacyPlugin = @(Get-ChildItem (Join-Path "$env:APPDATA\FlowLauncher" 'Plugins') -Directory -Filter 'Everything-*' -ErrorAction SilentlyContinue)
        $flowOnEverything = $explorer -and $explorer.IndexSearchEngine -eq 1 -and $explorer.FileSearchKeywordEnabled -and -not $legacyPlugin
        Add-Check 'Flow file search on Everything' $flowOnEverything `
            $(if ($flowOnEverything) { "Explorer plugin on the Everything index (SUPER+S → '$($explorer.FileSearchActionKeyword) ')" } elseif ($legacyPlugin) { 'legacy standalone Everything plugin still installed (archived upstream, fails on Flow 2.x)' } else { 'Explorer plugin not on the Everything engine / SUPER+S keyword off' }) `
            'winarchy update --self  (or .\install.ps1)'
    }

    # Defender escaneando en tiempo real cada captura de ShareX, o cada spawn de
    # pwsh.exe/komorebic.exe por hotkey, es la causa más probable del lag "solo la primera vez" que no se ve en ninguna config.
    if (-not $selfElevated) {
        Add-Check 'Defender exclusions (informational)' $true `
            'Windows only shows them to an elevated shell: run winarchy doctor as admin to verify' `
            '.\install.ps1  (from an elevated shell)'
    }
    elseif (Test-Path 'HKLM:\SOFTWARE\Microsoft\Windows Defender\Exclusions\Paths') {
        $defenderExclusions = @(Get-WinarchyDefenderExclusions)
        $wantExclusion = @(Get-WinarchyDefenderExclusionPaths)
        $missingExclusions = @($wantExclusion | Where-Object { $defenderExclusions -notcontains $_ })
        Add-Check 'Defender exclusions applied' ($missingExclusions.Count -eq 0) `
            $(if ($missingExclusions.Count -eq 0) { 'ShareX, pwsh, komorebic, shell tools, repo excluded from real-time scan' } else { "missing: $($missingExclusions -join ', ')" }) `
            '.\install.ps1  (from an elevated shell)'
    }

    # --- Dueños de hotkeys duplicados ----------------------------------------------
    $whkd = Test-WinarchyProcess 'whkd'
    Add-Check 'no duplicate hotkey owners (whkd)' (-not $whkd) `
        $(if ($whkd) { 'whkd is running — conflicts with AHK' } else { 'AHK is the sole owner' }) `
        'Stop-Process -Name whkd; remove its autostart'

    # Winarchy Files y el desktop de la shell dependen de pwsh 7, del runtime de VC++ y de Windows App Runtime >= 2.4.
    Add-Check 'PowerShell 7 available' ([bool](Get-Command pwsh -CommandType Application -ErrorAction SilentlyContinue)) `
        $(if (Get-Command pwsh -CommandType Application -ErrorAction SilentlyContinue) { (Get-Command pwsh -CommandType Application).Source } else { 'pwsh is not on PATH: the shell cannot open folders in Files' }) `
        'winget install Microsoft.PowerShell'
    Add-Check 'VC++ runtime installed' (Test-Path (Join-Path $env:WINDIR 'System32\VCRUNTIME140.dll')) `
        'VCRUNTIME140.dll' 'winget install Microsoft.VCRedist.2015+.x64'
    $appRuntime = @(Get-WinarchyFilesRuntime)
    Add-Check 'Windows App Runtime 2.4+ installed' ($appRuntime.Count -gt 0) `
        $(if ($appRuntime) { "Microsoft.WindowsAppRuntime.2 $($appRuntime[0].Version)" } else { 'Winarchy Files will not start' }) `
        '.\install.ps1 -SkipPackages  (winget alone may only download it)'

    # --- Terminal profile (informativo) -----------------------------------------------
    $shellTools = @('starship', 'fzf', 'zoxide', 'eza', 'bat')
    $missingTools = @($shellTools | Where-Object {
        -not (Get-Command $_ -CommandType Application -ErrorAction SilentlyContinue)
    })
    Add-Check 'shell tools installed' ($missingTools.Count -eq 0) `
        $(if ($missingTools) { "missing: $($missingTools -join ', ')" } else { ($shellTools -join ', ') + ' + PSFzf' }) `
        '.\install.ps1  (installs them via winget)'
    Add-Check 'pwsh profile hook installed' (Test-WinarchyShellProfileHook) `
        (Get-WinarchyShellProfilePath) '.\install.ps1  (adds the managed block to $PROFILE)'

    # --- Estado de migración Seelen ---------------------------------------------------
    $seelen = Test-WinarchyProcess 'seelen-ui'
    Add-Check 'Seelen UI inactive' (-not $seelen) `
        $(if ($seelen) { 'Seelen is still running (coexistence mode)' } else { 'migration complete or not installed' }) `
        '.\scripts\migrate-from-seelen.ps1'

    # --- Integración de menú contextual de WezTerm (informativo, opt-in) --------------
    $ctxMenu = Test-WinarchyWeztermContextMenuInstalled
    $ctxDetail = if (-not $ctxMenu.Installed) { 'not installed (opt-in: winarchy wezterm context-menu install)' }
                 elseif ($ctxMenu.Source -eq 'wezterm-installer') { "installed by WezTerm's own installer (Open WezTerm here)" }
                 elseif (-not $ctxMenu.TargetExists) { "installed but target missing: $($ctxMenu.TargetPath)" }
                 else { "installed -> $($ctxMenu.TargetPath)" }
    Add-Check 'WezTerm context menu (informational)' $true $ctxDetail `
        'winarchy wezterm context-menu install'


    # --- Versión de Winarchy mismo (informativo, best-effort) -------------------------
    $ver = Get-WinarchyVersion
    $verCheck = Test-WinarchyUpdateAvailable
    $verDetail = "installed=$($ver.Version)$(if ($ver.Describe) { " ($($ver.Describe))" })"
    if ($verCheck.Latest) {
        $verDetail += "; latest release=$($verCheck.Latest)"
        if ($verCheck.Available) { $verDetail += ' — run: winarchy update --self' }
    }
    Add-Check 'Winarchy up to date' (-not $verCheck.Available) $verDetail 'winarchy update --self'

    # --- Recordatorio permanente -----------------------------------------------------
    Write-Host ''
    Write-Host '  winarchy doctor' -ForegroundColor Cyan
    Write-Host '  ---------------'
    $failed = 0
    foreach ($c in $checks) {
        if ($c.Ok) { Write-Host ("  [OK] {0,-42} {1}" -f $c.Name, $c.Detail) -ForegroundColor Green }
        else {
            $failed++
            Write-Host ("  [XX] {0,-42} {1}" -f $c.Name, $c.Detail) -ForegroundColor Red
            if ($c.Fix) { Write-Host ("       fix: {0}" -f $c.Fix) -ForegroundColor Yellow }
        }
    }
    Write-Host ''
    Write-WinarchyInfo 'Reminder: komorebi does NOT manage elevated windows (by design; never run it elevated).'
    if ($failed -eq 0) { Write-WinarchyOk 'All green.' } else { Write-WinarchyErr "$failed check(s) failing." }
    $failed
}
