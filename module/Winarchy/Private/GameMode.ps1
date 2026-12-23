# GameMode.ps1 — modo juego: flota solo la ventana del juego (NO pausa el tiling).
# El game-mode.flag lo vigila AHK para el estado/indicador; el accent-watcher queda inerte.

function Get-WinarchyGameModeFlag { Join-Path (Get-WinarchyStateDir) 'game-mode.flag' }
# AHK escribe `auto` mientras un juego registrado está al frente: no es un modo que el usuario haya activado
function Test-WinarchyAutoGameFlag {
    $flag = Get-WinarchyGameModeFlag
    (Test-Path $flag) -and ([string](Get-Content $flag -Raw)).Trim() -eq 'auto'
}
function Get-WinarchyFloatedMarker { Join-Path (Get-WinarchyStateDir) 'game-mode-floated' }

function Enable-WinarchyGameMode {
    param([int]$Delay)
    $flag = Get-WinarchyGameModeFlag
    if ((Test-Path $flag) -and -not (Test-WinarchyAutoGameFlag)) { Write-WinarchyInfo 'Game-mode was already active.'; return }
    if ($Delay -gt 0) {
        Write-WinarchyInfo "Switch to the game now; enabling game mode in $Delay s..."
        Start-Sleep -Seconds $Delay
    }

    # `session-float-rule` flota CIEGAMENTE la ventana en primer plano por título: si se
    # activa game-mode con un navegador/editor en foco (no el juego), esa ventana queda
    # flotada y "no seleccionable" hasta apagar game-mode. Guard: solo flotamos si el
    # exe en primer plano está registrado en games.toml.
    $fgExe = Get-WinarchyForegroundExe
    $games = @(Get-WinarchyGames)
    $isGame = $fgExe -and ($games | Where-Object { $_ -ieq $fgExe })
    if (-not $isGame) {
        Write-WinarchyWarn "Game mode NOT enabled: the foreground window ('$fgExe') is not in games.toml. Enable game mode with the game focused, or register it with ``winarchy game-mode add $fgExe``."
        return
    }

    Set-Content -Path $flag -Value (Get-Date -Format 'o') -Encoding UTF8 -NoNewline

    # NO se pausa komorebi: se flota SOLO la ventana del juego en primer plano con la
    # primitiva `session-float-rule` de komorebi (scope de sesión, sin tocar
    # komorebi.json ni des-manejar globalmente el exe). El resto del tiling y los
    # hotkeys SUPER (incl. SUPER+1/2) siguen activos.
    if (Test-WinarchyProcess 'komorebi') {
        komorebic session-float-rule 2>$null | Out-Null
        Set-Content -Path (Get-WinarchyFloatedMarker) -Value (Get-Date -Format 'o') -Encoding UTF8 -NoNewline
    }
    Write-WinarchyOk "Game-mode ON: '$fgExe' flota fuera del tiling; el resto del tiling y los hotkeys SUPER siguen activos."
}

function Disable-WinarchyGameMode {
    $flag = Get-WinarchyGameModeFlag
    if (-not (Test-Path $flag)) { Write-WinarchyInfo 'Game-mode was already inactive.'; return }
    Remove-Item $flag -Force

    # Limpiar la(s) regla(s) de floteo de sesión y re-tilear para que la ventana
    # vuelva al layout. komorebi nunca estuvo pausado.
    $marker = Get-WinarchyFloatedMarker
    if (Test-Path $marker) {
        if (Test-WinarchyProcess 'komorebi') {
            komorebic clear-session-float-rules 2>$null | Out-Null
            komorebic retile 2>$null | Out-Null
        }
        Remove-Item $marker -Force
    }
    Write-WinarchyOk 'Game mode OFF: session float rules cleared and windows retiled; tiling was never paused.'
}

function Get-WinarchyGameModeStatus {
    $flag = Test-Path (Get-WinarchyGameModeFlag)
    $games = @(Get-WinarchyGames)
    [pscustomobject]@{
        Active     = $flag
        GamesCount = $games.Count
        Games      = $games
    } | Format-List
    Write-WinarchyInfo 'Note: games.toml entries are left untiled; hotkeys stay active in game mode.'
}

function Get-WinarchyGamesPaths {
    <# games.toml es el catálogo versionado; games.user.toml (gitignored) es lo que el usuario
       registra con `game-mode add`, así un update por git nunca choca con él. #>
    $root = Get-WinarchyRoot
    @{ Shipped = Join-Path $root 'games.toml'; User = Join-Path $root 'games.user.toml' }
}

function Get-WinarchyGames {
    <# Exes de games.toml + games.user.toml, normalizados con .exe y sin duplicados. Incluye
       [[launchers]]: para komorebi y AHK las dos secciones significan lo mismo (no tilear +
       estado de game-mode), la separación es solo documental. #>
    param([string[]]$Paths = @((Get-WinarchyGamesPaths).Shipped, (Get-WinarchyGamesPaths).User))
    $list = @(
        foreach ($path in $Paths) {
            if (-not (Test-Path $path)) { continue }
            $data = Import-WinarchyToml -Path $path
            foreach ($section in @('games', 'launchers')) {
                if ($data.ContainsKey($section)) {
                    foreach ($entry in $data[$section]) {
                        $exe = $entry['exe']
                        if (-not $exe -or $exe -like '*`**') { continue }
                        if ($exe -notlike '*.exe') { $exe = "$exe.exe" }
                        $exe
                    }
                }
            }
        }
    ) | Sort-Object -Unique
    # Sin `, @(...)`: eso preserva el array al asignar pero lo emite como UN objeto al
    # pipear, así que `@(Get-WinarchyGames).Count` daba 1 en vez de la cantidad real.
    # Los llamadores envuelven con @().
    $list
}

function Update-WinarchyKomorebiRules {
    <# Re-renderiza komorebi.json (con las ignore-rules nuevas); el watcher de komorebi lo recarga solo.
       -NextStart lo deja para el próximo arranque de komorebi, sin recargar el que corre; -SkipLiveView deja ganar a lo guardado sobre lo vivo.
       -PassThru dice si komorebi.json se escribió. #>
    param([switch]$NextStart, [switch]$SkipLiveView, [switch]$PassThru)
    $current = Get-WinarchyCurrentTheme
    if (-not $current) {
        Write-WinarchyWarn 'No active theme yet; the rules will apply with the first `winarchy theme set`.'
        if ($PassThru) { return $false }
        return
    }
    $root = Get-WinarchyRoot
    $themeDir = Join-Path (Get-WinarchyThemesDir) $current
    $theme = Expand-WinarchyThemePalette -Theme (Import-WinarchyToml -Path (Join-Path $themeDir 'theme.toml'))
    if ($theme.ContainsKey('dynamic_accent') -and $theme['dynamic_accent']) { $null = Set-WinarchyThemeLiveAccent -Theme $theme }
    $ctx = Build-WinarchyThemeContext -Theme $theme -ThemeDir $themeDir
    $rendered = Invoke-WinarchyTemplate -TemplatePath (Join-Path $root 'templates\komorebi.json.tpl') -Context $ctx
    $rendered = Add-WinarchyAppRulesToKomorebiJson -Json $rendered
    $rendered = Add-WinarchyWindowRulesToKomorebiJson -Json $rendered -SkipLiveView:$SkipLiveView
    if (-not $rendered) {
        if ($PassThru) { return $false }
        return
    }
    $rendered | ConvertFrom-Json | Out-Null
    Set-WinarchyFileAtomic -Path (Join-Path $root "config\komorebi\komorebi$(if ($NextStart) { '.next' }).json") -Value $rendered
    Write-WinarchyPlacementIndex
    if (-not $NextStart -and (Test-WinarchyProcess 'komorebi')) {
        $config = Join-Path $root 'config\komorebi\komorebi.json'
        Restore-WinarchyFloatingApps -ConfigPath $config
        Write-WinarchyStaleIgnoreWarning -ConfigPath $config
    }
    if ($PassThru) { return $true }
}

function Restart-WinarchyPowerToys {
    <# Reinicia PowerToys (si está corriendo) para que recargue settings.json del disco.
       PowerToys NO relee excluded_apps en caliente: mantiene la lista en memoria y
       pisa el archivo en su próximo guardado. Reiniciarlo es la única forma de que
       tome los cambios que escribimos por disco sin perderlos. No-op si no corre. #>
    $procs = @(Get-Process PowerToys -ErrorAction SilentlyContinue)
    if ($procs.Count -eq 0) { return }
    $exe = $procs | Where-Object { $_.Path } | Select-Object -First 1 -ExpandProperty Path
    if (-not $exe) {
        $exe = @(
            "$env:LOCALAPPDATA\PowerToys\PowerToys.exe",
            "$env:ProgramFiles\PowerToys\PowerToys.exe"
        ) | Where-Object { Test-Path $_ } | Select-Object -First 1
    }
    Get-Process PowerToys* -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    if ($exe -and (Test-Path $exe)) {
        Start-Sleep -Milliseconds 500
        Start-Process $exe
    }
    else {
        Write-WinarchyWarn 'PowerToys.exe not found to restart it; restart PowerToys yourself to apply the exclusions.'
    }
}

function Update-WinarchyQuickAccentExclusion {
    <# Merge quirúrgico de excluded_apps en el settings.json de PowerToys Quick Accent.
       Si PowerToys/Quick Accent no está instalado (no existe el archivo), no hace nada. #>
    param(
        [Parameter(Mandatory)][string]$Exe,
        [switch]$Remove
    )
    $path = Join-Path $env:LOCALAPPDATA 'Microsoft\PowerToys\QuickAccent\settings.json'
    if (-not (Test-Path $path)) { return }
    try {
        $json = Get-Content $path -Raw -Encoding UTF8 | ConvertFrom-Json
        if (-not $json.properties.PSObject.Properties['excluded_apps']) {
            $json.properties | Add-Member -NotePropertyName excluded_apps -NotePropertyValue ([pscustomobject]@{ value = '' })
        }
        $apps = @($json.properties.excluded_apps.value -split '[\r\n]+' | Where-Object { $_ })
        if ($Remove) {
            if ($apps -notcontains $Exe) { return }
            $apps = @($apps | Where-Object { $_ -ne $Exe })
        }
        else {
            if ($apps -contains $Exe) { return }
            $apps += $Exe
        }
        $json.properties.excluded_apps.value = if ($apps.Count) { ($apps -join "`r") + "`r" } else { '' }
        Set-Content -Path $path -Value ($json | ConvertTo-Json -Depth 10 -Compress) -Encoding UTF8 -NoNewline
        # PowerToys mantiene excluded_apps en memoria y pisaría el archivo en su próximo
        # guardado: hay que reiniciarlo para que recargue del disco lo que acabamos de escribir.
        Restart-WinarchyPowerToys
        $verb = if ($Remove) { 'removed from' } else { 'added to' }
        Write-WinarchyInfo "Quick Accent: '$Exe' $verb exclusions (PowerToys restarted to reload them)."
    }
    catch {
        Write-WinarchyWarn "Could not update Quick Accent exclusions: $_"
    }
}

function Add-WinarchyGame {
    param([Parameter(Mandatory)][string]$Exe)
    if ($Exe -notlike '*.exe') { $Exe = "$Exe.exe" }
    if ($Exe -match '["\\/]') { throw "Invalid exe name '$Exe': pass the process file name only (e.g. `"My Game.exe`")." }
    $gamesToml = (Get-WinarchyGamesPaths).User
    $existing = @(Get-WinarchyGames)
    $alreadyRegistered = $existing -contains $Exe
    if (-not $alreadyRegistered) {
        $raw = if (Test-Path $gamesToml) { Get-Content $gamesToml -Raw -Encoding UTF8 } else { '' }
        $nl = if ($raw -match "`r`n") { "`r`n" } else { "`n" }
        $lead = if ($raw -and -not $raw.EndsWith("`n")) { $nl } else { '' }
        $gap = if ($raw) { $nl } else { '' }
        Add-Content -Path $gamesToml -Value "$lead$gap[[games]]$($nl)exe = `"$Exe`"$nl" -Encoding UTF8 -NoNewline
    }
    Update-WinarchyKomorebiRules
    Update-WinarchyQuickAccentExclusion -Exe $Exe
    if ($alreadyRegistered) {
        Write-WinarchyInfo "'$Exe' was already registered; exclusions reapplied."
        return
    }
    Write-WinarchyOk "'$Exe' added: excluded from tiling; hotkeys stay active."
}

function Remove-WinarchyGame {
    <# Solo toca games.user.toml: editar el catálogo versionado ensucia el árbol y rompe `update --self`. #>
    param([Parameter(Mandatory)][string]$Exe)
    if ($Exe -notlike '*.exe') { $Exe = "$Exe.exe" }
    $paths = Get-WinarchyGamesPaths
    $content = if (Test-Path $paths.User) { [string](Get-Content $paths.User -Raw -Encoding UTF8) } else { '' }
    $updated = Remove-WinarchyTomlBlock -Content $content -Name 'games', 'launchers' -Where {
        param($entry)
        ([string]$entry['exe'] -replace '(?i)\.exe$') -eq ($Exe -replace '(?i)\.exe$')
    }
    $removed = $updated -cne $content
    if ($removed) {
        Set-Content -Path $paths.User -Value $updated -Encoding UTF8 -NoNewline
        Update-WinarchyKomorebiRules
    }
    if (@(Get-WinarchyGames -Paths $paths.Shipped) -contains $Exe) {
        Write-WinarchyWarn "'$Exe' comes from the Winarchy catalog (games.toml), so it stays registered."
        return
    }
    if (-not $removed) {
        Write-WinarchyWarn "'$Exe' was not registered."
        return
    }
    Update-WinarchyQuickAccentExclusion -Exe $Exe -Remove
    Write-WinarchyOk "'$Exe' removed from games.user.toml."
}
