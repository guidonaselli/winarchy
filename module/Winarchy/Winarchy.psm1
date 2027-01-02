# Winarchy.psm1 — módulo CLI: carga Private/ y expone el dispatcher `Invoke-Winarchy`

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# parsear y ejecutar evita ~150 ms de dot-sourcear 34 archivos; conserva archivo, línea y $PSScriptRoot
foreach ($file in [IO.Directory]::GetFiles((Join-Path $PSScriptRoot 'Private'), '*.ps1')) {
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile($file, [ref]$null, [ref]$errors)
    if ($errors) { throw "${file}:$($errors[0].Extent.StartLineNumber): $($errors[0].Message)" }
    . $ast.GetScriptBlock()
}

function Show-WinarchyHelp {
    Write-Host @'

  winarchy — Omarchy-style integration layer for Windows 11

  USAGE: winarchy <subcommand> [args]

    theme set <name>          Apply a theme to every surface
    theme next                Cycle to the next theme (alphabetical)
    theme list                List installed themes (* = active)
    theme preview [name]      Render synthetic preview cards (all themes by default)
    theme gallery             Theme picker with previews (Winarchy menu)
    theme add <git-url> [name]  Install a theme from a repository
    theme new <name> [from]     Copy a theme (the active one) to edit it
    style [name]              Look of shell, terminal and Files: island terminal glass liquid-glass retro
                              (glass ones use the GPU more; no arg: show current)
    files [folder]              Open the Rust file manager
    clean                       Open FluentCleaner (offers to install it)
    disk                        Open WinDirStat, disk space analyzer (offers to install it)
    pdf [file]                  Fill in and sign PDFs with PDF4QT (offers to install it)
    share                       Send files to other devices with LocalSend (offers to install it)
    background list           Backgrounds shipped by the active theme (* = applied)
    background gallery        Wallpaper picker for the active theme (Winarchy menu)
    background set <file>     Apply one of them
    background next           Cycle to the next background
    bar position [top|bottom] Where the bar sits (no arg: show current)
    bar cluster <primary|off|N>         Dock that carries the system cluster (clock, notifications, quick settings): primary monitor, off, or the Nth dock
    bar dock <on|float|hide|auto|off>   Dock of open apps on every monitor (float: no reserved area; hide: also auto-hides; auto: shown only in floating workspaces)
    bar transparent [on|off]  See through the bar (no arg: toggle)
    bar island [dynamic|fixed]  Island: shrinks to a line over windows, or stays on a reserved strip (no arg: show current)
    lang [auto|es|en]         Language of every Winarchy surface (auto: the Windows display language)
    agent list                Known coding agents (* = preferred, marks what is installed)
    agent set <id>            Pick the coding agent SUPER+Shift+Ctrl+A launches
    agent launch              Open it in WezTerm
    wezterm context-menu install|remove|status
                              "Open in WezTerm" in Explorer's right-click menu (HKCU only)
    update [--core]           Update the packages Winarchy declares (+ scoop)
                              --core: the pinned ones (komorebi/YASB/AHK/WezTerm)
                              (único canal de updates: YASB tiene su auto-update off)
    update --self             Update Winarchy itself (git pull release + migration)
    menu                      Open the Winarchy menu
    webapp install <n> <url>  Create a webapp as a dedicated window
    webapp remove <n>         Remove a webapp
    webapp list               List installed webapps
    screenshot [kind]         Capture via ShareX: region window full last scrolling
                              record record-gif stop ocr qr color ruler pin
    game-mode on|off|status   Manual game mode (AHK also enables it on its own)
                              on needs the registered game focused: from a terminal use
                              `game-mode on --delay 5` and switch to the game
    layout save [exe]         Remember where each app currently lives (monitor+workspace+slot)
                              (one exe if given; --dry-run to preview without saving)
    layout apply              Re-apply the saved placement rules to komorebi
    layout order              Move every window to its saved slot (tile position)
    layout list               Show saved placements (* = monitor not connected)
    layout forget <exe>       Drop a saved placement
    mode [list]               Show each workspace's mode (tiling, scrolling or floating)
    mode save                 Remember the live mode of every workspace (survives reload and restart)
    mode default [mode]       Show or set the mode of workspaces with no saved mode
    game-mode add <exe>       Register a game (no tiling, excluded from Quick Accent)
    game-mode remove <exe>    Unregister a game you added (catalog games stay)
    accent sync [--force]     Re-sync the dynamic theme with the Windows accent
    accent status             Show system accent vs applied accent
    rules add <cat> <field> <value> [strategy]
                              Append a rule to rules.toml and apply it immediately
                              (recompiles komorebi.json + reload, no theme set needed)
                              cat: ignore|manage|floating|layered|object_name_change|
                                   tray_and_multi_window|slow_application|
                                   transparency_ignore|disable
                              field: exe|class|title (asc for disable)
    rules remove <cat> <field> <value>
                              Drop one of your rules from rules.toml and apply it
    rules explain <text>      Which app rule applies to a window, and which layer won
    window place <exe> <default|tile|float|ignore>
                              How an app's windows open (your one placement rule for it)
    rules collisions          ASC rules dropped because a higher layer decided otherwise
    rules sync [--apply]      Refresh the vendored community ASC (shows the diff first;
                              never touches your config/komorebi/rules.toml)
    shell <status|activate|deactivate>   Replace Explorer with the Winarchy shell at next sign-in (opt-in, reversible; activate needs --yes)
    uwphost [status|on|off|retry]   Open Store apps inside the Winarchy session shell (on by default with
                              shell activate; next sign-in; retry: try again after it gave up)
    index [status|on|off]     File search service behind the menu and Files (on and off ask for UAC)
    cursor <on|off>           Theme-colored mouse pointer (off: the one you had before)
    taskbar <hide|autohide|show>   Native Windows taskbar mode (hide: gone, dock only)
    harden [--revert]         Turn off Bing search, ads, suggestions, widgets and tips (HKCU)
    reload                    Reload komorebi, YASB and AHK
    heal-monitors             Restart komorebi if it lost track of a monitor (runs by itself
                              when a display is plugged, unplugged or powered back on)
    doctor                    Stack diagnostics (green/red + suggested fix)
    health [scan|review]      Crashes and hangs by signature (marks them as seen); review writes a proposal
    logs [n]                  Last n lines of every Winarchy log (default 20)

'@
}

function Invoke-Winarchy {
    <# Dispatcher de la CLI `winarchy`. #>
    param([Parameter(ValueFromRemainingArguments)][string[]]$Arguments)

    # lo agrega AHK: sin consola a la vista, los avisos y errores van a state\notice.txt
    $script:WinarchyNotify = $Arguments -contains '--notify'
    $Arguments = @($Arguments | Where-Object { $_ -ne '--notify' })

    $cmd = if ($Arguments -and $Arguments.Count -ge 1) { $Arguments[0].ToLower() } else { '' }
    # @(): la asignación desde un statement `if` desenrolla arrays de 1 elemento a escalar
    $rest = @(if ($Arguments -and $Arguments.Count -gt 1) { $Arguments[1..($Arguments.Count - 1)] } else { @() })

    if ($rest -contains '-?' -or $rest -contains '--help' -or $cmd -in @('', 'help', '-?', '--help')) {
        Show-WinarchyHelp
        return
    }

    switch ($cmd) {
        'theme' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'list' }
            switch ($sub) {
                'set' {
                    if ($rest.Count -lt 2) { throw 'Usage: winarchy theme set <name> [-StageOnly]' }
                    Set-WinarchyTheme -Name $rest[1] -KeepRunning -StageOnly:($rest -contains '-StageOnly' -or $rest -contains '--stage-only')
                }
                'next' { Set-WinarchyNextTheme }
                'list' {
                    $current = Get-WinarchyCurrentTheme
                    foreach ($t in Get-WinarchyThemes) {
                        $mark = if ($t -eq $current) { '*' } else { ' ' }
                        Write-Host "  $mark $t"
                    }
                }
                'preview' {
                    if ($rest.Count -ge 2) { Update-WinarchyThemePreviews -Name $rest[1] }
                    else { Update-WinarchyThemePreviews }
                }
                'gallery' { Show-WinarchyPicker -Kind theme }
                'add' {
                    if ($rest.Count -lt 2) { throw 'Usage: winarchy theme add <git-url> [name]' }
                    Add-WinarchyTheme -Url $rest[1] -Name $(if ($rest.Count -ge 3) { $rest[2] } else { '' })
                }
                'new' {
                    if ($rest.Count -lt 2) { throw 'Usage: winarchy theme new <name> [from]' }
                    New-WinarchyTheme -Name $rest[1] -From $(if ($rest.Count -ge 3) { $rest[2] } else { '' })
                }
                default { throw "Unknown subcommand: theme $sub (set|next|list|preview|gallery|add|new)" }
            }
        }
        'style' {
            if ($rest.Count -lt 1) { Write-WinarchyInfo "Style: $(Get-WinarchyStyle)"; break }
            Set-WinarchyStyle -Name $rest[0].ToLower()
            Write-WinarchyOk "Style: $($rest[0].ToLower())"
        }
        'update' {
            if ($rest | Where-Object { $_ -notin '--core', '-core', '--self', '-self', '--all', '-all' }) { throw 'Usage: winarchy update [--all | --core | --self]' }
            Invoke-WinarchyUpdate `
                -Core:($rest -contains '--core' -or $rest -contains '-core') `
                -Self:($rest -contains '--self' -or $rest -contains '-self') `
                -All:($rest -contains '--all' -or $rest -contains '-all')
        }
        'menu' { Send-WinarchyAhkRequest -Flag 'show-menu.flag' }
        'files' {
            if ($rest -contains '--rollback') { Restore-WinarchyFilesPrevious }
            else { Start-WinarchyFiles -Path ($rest -join ' ') }
        }
        'index' {
            switch ($(if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'status' })) {
                'on' { Enable-WinarchyIndex; Write-WinarchyOk 'File index on. The first reading takes a few seconds.' }
                'off' { Disable-WinarchyIndex; Write-WinarchyOk 'File index off: service, program and data removed.' }
                'status' {
                    $index = Get-WinarchyIndexState
                    Write-WinarchyInfo "File index: $($index.State.ToLower())"
                    foreach ($v in $index.Volumes) { Write-WinarchyInfo "  $($v.Label) $($v.Health), $($v.Entries.ToString('N0')) files and folders" }
                }
                default { throw 'Usage: winarchy index [status|on|off]' }
            }
        }
        'clean' { Start-WinarchyTool -Name clean }
        'disk' { Start-WinarchyTool -Name disk }
        'pdf' { Start-WinarchyTool -Name pdf -Path ($rest -join ' ') }
        'share' { Start-WinarchyTool -Name share }
        'webapp' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'list' }
            switch ($sub) {
                'install' {
                    if ($rest.Count -lt 3) { throw 'Usage: winarchy webapp install <name> <url>' }
                    Install-WinarchyWebapp -Name ($rest[1..($rest.Count - 2)] -join ' ') -Url $rest[-1]
                }
                'remove' {
                    if ($rest.Count -lt 2) { throw 'Usage: winarchy webapp remove <name>' }
                    Remove-WinarchyWebapp -Name $rest[1]
                }
                'list' { Get-WinarchyWebapps }
                default { throw "Unknown subcommand: webapp $sub (install|remove|list)" }
            }
        }
        'screenshot' {
            $kind = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'region' }
            Invoke-WinarchyScreenshot -Kind $kind
        }
        'game-mode' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'status' }
            switch ($sub) {
                'on' {
                    $i = [array]::IndexOf($rest, '--delay')
                    if ($i -ge 0 -and ($i + 1 -ge $rest.Count -or $rest[$i + 1] -notmatch '^\d+$')) { throw 'Usage: winarchy game-mode on [--delay <seconds>]' }
                    Enable-WinarchyGameMode -Delay $(if ($i -ge 0) { [int]$rest[$i + 1] } else { 0 })
                }
                'off' { Disable-WinarchyGameMode }
                'status' { Get-WinarchyGameModeStatus }
                'add' {
                    if ($rest.Count -lt 2) { throw 'Usage: winarchy game-mode add <exe>' }
                    Add-WinarchyGame -Exe ($rest[1..($rest.Count - 1)] -join ' ')
                }
                'remove' {
                    if ($rest.Count -lt 2) { throw 'Usage: winarchy game-mode remove <exe>' }
                    Remove-WinarchyGame -Exe ($rest[1..($rest.Count - 1)] -join ' ')
                }
                default { throw "Unknown subcommand: game-mode $sub (on|off|status|add|remove)" }
            }
        }
        'mode' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'list' }
            switch ($sub) {
                'list' { Get-WinarchyWorkspaceModes | Format-Table -AutoSize }
                'save' { Save-WinarchyWorkspaceModes }
                'default' {
                    if ($rest.Count -ge 2) { Set-WinarchyDefaultMode -Mode $rest[1].ToLower() }
                    else { Import-WinarchyDefaultMode }
                }
                default { throw "Unknown subcommand: mode $sub (list|save|default)" }
            }
        }
        'layout' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'list' }
            switch ($sub) {
                'save' {
                    $target = @($rest | Select-Object -Skip 1 | Where-Object { $_ -notlike '-*' }) -join ' '
                    $hwnd = [long]($rest -match '^--hwnd=\d+$' -replace '^--hwnd=' | Select-Object -First 1)
                    Save-WinarchyWindowLayout -Exe $target -Hwnd $hwnd `
                        -WhatIf:($rest -contains '--dry-run' -or $rest -contains '-WhatIf')
                }
                'apply' { Invoke-WinarchyLayoutApply }
                'order' { $null = Invoke-WinarchySlotReconcile }
                'list' { Get-WinarchyWindowLayout }
                'forget' {
                    if ($rest.Count -lt 2) { throw 'Usage: winarchy layout forget <exe>' }
                    Remove-WinarchyWindowPref -Exe ($rest[1..($rest.Count - 1)] -join ' ')
                }
                default { throw "Unknown subcommand: layout $sub (save|apply|order|list|forget)" }
            }
        }
        'accent' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'status' }
            switch ($sub) {
                'sync' { Update-WinarchyAccent -Force:($rest -contains '--force' -or $rest -contains '-force') }
                'status' { Get-WinarchyAccentStatus }
                default { throw "Unknown subcommand: accent $sub (sync|status)" }
            }
        }
        'bar' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'position' }
            switch ($sub) {
                'position' {
                    if ($rest.Count -lt 2) { Write-Host "  bar position: $(Get-WinarchyBarPosition)"; break }
                    Set-WinarchyBarPosition -Position $rest[1].ToLower()
                }
                'transparent' {
                    $mode = if ($rest.Count -ge 2) { $rest[1].ToLower() } else { 'toggle' }
                    Set-WinarchyBarTransparent -Mode $mode
                }
                'use' {
                    $which = if ($rest.Count -ge 2) { $rest[1].ToLower() } else { '' }
                    if ($which -notin 'yasb', 'native') { throw 'Usage: winarchy bar use <yasb|native>' }
                    Set-WinarchyBar -Name $which
                }
                'dock' {
                    $mode = if ($rest.Count -ge 2) { $rest[1].ToLower() } else { '' }
                    if ($mode -notin 'on', 'float', 'hide', 'auto', 'off') { throw 'Usage: winarchy bar dock <on|float|hide|auto|off>' }
                    Set-WinarchyBarDock -Mode $mode
                }
                'cluster' {
                    $value = if ($rest.Count -ge 2) { $rest[1].ToLower() } else { '' }
                    if ($value -notmatch '^(primary|off|[1-9]\d*)$') { throw 'Usage: winarchy bar cluster <primary|off|N>' }
                    Set-WinarchyClusterMonitor -Value $value
                }
                'island' {
                    if ($rest.Count -lt 2) { Write-Host "  island: $(Get-WinarchyIslandMode)"; break }
                    $mode = $rest[1].ToLower()
                    if ($mode -notin 'dynamic', 'fixed') { throw 'Usage: winarchy bar island <dynamic|fixed>' }
                    Set-WinarchyIslandMode -Mode $mode
                }
                default { throw "Unknown subcommand: bar $sub (position|transparent|use|dock|cluster|island)" }
            }
        }
        'agent' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'list' }
            switch ($sub) {
                'list' { Get-WinarchyCodingAgentStatus }
                'launch' { Start-WinarchyCodingAgent }
                'set' {
                    if ($rest.Count -lt 2) { throw 'Usage: winarchy agent set <id>' }
                    Set-WinarchyCodingAgent -Id $rest[1].ToLower()
                }
                default { throw "Unknown subcommand: agent $sub (list|set|launch)" }
            }
        }
        'background' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'list' }
            switch ($sub) {
                'list' { Get-WinarchyBackgroundStatus }
                'gallery' { Show-WinarchyPicker -Kind background }
                'thumbs' { if ($rest.Count -ge 2) { Update-WinarchyBackgroundThumbs -Name $rest[1] } else { Update-WinarchyBackgroundThumbs } }
                'next' { Set-WinarchyBackground -Next }
                'set' {
                    if ($rest.Count -lt 2) { throw 'Usage: winarchy background set <file>' }
                    Set-WinarchyBackground -File ($rest[1..($rest.Count - 1)] -join ' ')
                }
                default { throw "Unknown subcommand: background $sub (list|gallery|set|next|thumbs)" }
            }
        }
        'rules' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'collisions' }
            switch ($sub) {
                'add' {
                    if ($rest.Count -lt 4) { throw 'Usage: winarchy rules add <category> <exe|class|title|asc> <value> [matching_strategy]' }
                    $strategies = 'Legacy', 'Equals', 'StartsWith', 'EndsWith', 'Contains', 'Regex',
                    'DoesNotEqual', 'DoesNotStartWith', 'DoesNotEndWith', 'DoesNotContain'
                    $hasStrategy = $rest.Count -ge 5 -and $rest[-1] -in $strategies
                    $valueEnd = if ($hasStrategy) { $rest.Count - 2 } else { $rest.Count - 1 }
                    Add-WinarchyUserRule -Category $rest[1].ToLower() -Field $rest[2].ToLower() `
                        -Value ($rest[3..$valueEnd] -join ' ') -MatchingStrategy $(if ($hasStrategy) { $rest[-1] } else { '' })
                }
                'explain' {
                    if ($rest.Count -lt 2) { throw 'Usage: winarchy rules explain <exe|class|title fragment>' }
                    $fragment = $rest[1..($rest.Count - 1)] -join ' '
                    $report = @(Get-WinarchyAppRuleReport -Match $fragment)
                    if ($report.Count -eq 0) { Write-WinarchyInfo "No app rule matches '$fragment'."; break }
                    $report | Format-Table Layer, Category, Rule, Applied, Source -AutoSize
                }
                'collisions' {
                    $coll = @(Get-WinarchyAppRuleCollisions)
                    if ($coll.Count -eq 0) { Write-WinarchyOk 'No ASC rule is being overridden.'; break }
                    $coll | Format-Table App, Rule, AscSaid, Winner -AutoSize
                }
                'sync' { Sync-WinarchyAsc -Apply:($rest -contains '--apply' -or $rest -contains '-apply') }
                'remove' {
                    if ($rest.Count -lt 4) { throw 'Usage: winarchy rules remove <category> <exe|class|title|asc> <value>' }
                    Remove-WinarchyUserRule -Category $rest[1].ToLower() -Field $rest[2].ToLower() -Value ($rest[3..($rest.Count - 1)] -join ' ')
                }
                default { throw "Unknown subcommand: rules $sub (add|remove|explain|collisions|sync)" }
            }
        }
        'window' {
            $usage = 'Usage: winarchy window place <exe> <default|tile|float|ignore>'
            if ($rest.Count -lt 3 -or $rest[0] -ne 'place' -or $rest[-1] -notin 'default', 'tile', 'float', 'ignore') { throw $usage }
            Set-WinarchyWindowPlacement -Exe ($rest[1..($rest.Count - 2)] -join ' ') -Placement $rest[-1].ToLower()
        }
        'wezterm' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { '' }
            if ($sub -ne 'context-menu') { throw "Unknown subcommand: wezterm $sub (context-menu)" }
            $action = if ($rest.Count -ge 2) { $rest[1].ToLower() } else { 'status' }
            switch ($action) {
                'install' { Install-WinarchyWeztermContextMenu }
                'remove' { Remove-WinarchyWeztermContextMenu }
                'status' { Get-WinarchyWeztermContextMenuStatus }
                default { throw "Unknown subcommand: wezterm context-menu $action (install|remove|status)" }
            }
        }
        'shell' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'status' }
            switch ($sub) {
                'status' {
                    $status = Get-WinarchyCustomShellStatus
                    Write-WinarchyInfo "CustomShell policy: $($status.State) (Installed = Winarchy replaces Explorer at next sign-in; Inactive = Explorer)"
                    if ($status.Record) { Write-WinarchyInfo "command: $($status.Record.Command)" }
                }
                'activate' {
                    if ($rest -notcontains '--yes') {
                        Write-WinarchyWarn 'This replaces Explorer with the Winarchy shell at your NEXT sign-in (per-user policy; Windows asks for admin approval once; no reboot).'
                        Write-WinarchyInfo 'Undo: `winarchy shell deactivate`, or without Winarchy: Ctrl+Alt+Del > Task Manager > Run new task > scripts\Restore-Explorer.cmd'
                        Write-WinarchyInfo 'It also turns on the UWP host (Store apps; experimental, downloads Microsoft symbols). Turn it off with `winarchy uwphost off`.'
                        Write-WinarchyInfo 'Run `winarchy shell activate --yes` to proceed.'
                        break
                    }
                    $status = Invoke-WinarchyCustomShellChange -Action activate
                    try { Set-WinarchyUwphost -Action on }
                    catch { Write-WinarchyWarn "Store apps will not open in the session shell: $($_.Exception.Message) Retry with: winarchy uwphost on" }
                    $theme = Get-WinarchyCurrentTheme; if ($theme) { Set-WinarchyTheme -Name $theme }
                    Write-WinarchyOk "CustomShell policy $($status.State). Sign out and back in to use the Winarchy shell."
                }
                'deactivate' {
                    $status = Invoke-WinarchyCustomShellChange -Action deactivate
                    $theme = Get-WinarchyCurrentTheme; if ($theme) { Set-WinarchyTheme -Name $theme }
                    Write-WinarchyOk "CustomShell policy $($status.State): Explorer returns at next sign-in."
                }
                default { throw "Unknown subcommand: shell $sub (status|activate|deactivate)" }
            }
        }
        'uwphost' {
            $sub = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { 'status' }
            if ($sub -eq 'status') {
                $uwp = Get-WinarchyUwphostState
                Write-WinarchyInfo "UWP host: $($uwp.State) ($($uwp.Detail))"
            }
            elseif ($sub -in 'on', 'off', 'retry') {
                Set-WinarchyUwphost -Action $sub
                Write-WinarchyOk "UWP host: $sub. It takes effect at your next sign-in."
            }
            else { throw "Unknown subcommand: uwphost $sub (status|on|off|retry)" }
        }
        'cursor' {
            $mode = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { '' }
            if ($mode -notin 'on', 'off') { throw 'Usage: winarchy cursor <on|off>' }
            Set-WinarchyCursorMode -Mode $mode
            Write-WinarchyOk "Cursor: $mode"
        }
        'taskbar' {
            $mode = if ($rest.Count -ge 1) { $rest[0].ToLower() } else { '' }
            if ($mode -notin 'hide', 'autohide', 'show') { throw 'Usage: winarchy taskbar <hide|autohide|show>' }
            Set-WinarchyTaskbarHidden -Mode $mode
            Write-WinarchyOk "Taskbar: $mode"
        }
        'lang' {
            if ($rest.Count -lt 1) { Write-WinarchyInfo "Language: $(Get-WinarchyLanguageSetting) (showing $(Get-WinarchyUiLanguage))" }
            elseif ($rest[0] -notin 'auto', 'es', 'en') { throw 'Usage: winarchy lang [auto|es|en]' }
            else {
                Set-WinarchyLanguage -Language $rest[0].ToLower()
                Write-WinarchyOk "Language: $($rest[0].ToLower()). Files uses it the next time it opens."
            }
        }
        'harden' {
            $revert = $rest -contains '--revert'
            $n = Set-WinarchyWindowsHardening -Revert:$revert
            Write-WinarchyOk "$n Windows setting(s) $(if ($revert) { 'reverted' } else { 'applied' })."
        }
        'reload' { Invoke-WinarchyReload; Write-WinarchyOk 'Stack reloaded.' }
        'heal-monitors' {
            # la barra se suscribe al komorebi que acaba de morir: se la relanza
            if (Repair-WinarchyKomorebiMonitors -Throttled) {
                Invoke-WinarchyReload -Light
                exit 3   # AHK avisa por el tray
            }
        }
        'doctor' { exit (Invoke-WinarchyDoctor) }
        'health' { Invoke-WinarchyHealth -Action $(if ($rest.Count -ge 1) { $rest[0].ToLower() } else { '' }) }
        'logs' { Show-WinarchyLogs -Lines $(if ($rest.Count -ge 1) { [int]$rest[0] } else { 20 }) }
        default {
            Write-WinarchyErr "Unknown subcommand: $cmd"
            Show-WinarchyHelp
            exit 1
        }
    }
}
