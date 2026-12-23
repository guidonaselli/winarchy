# ThemeEngine.ps1 — paleta TOML + templates → generación atómica con rollback
# Superficies: komorebi (bordes), YASB (css), Windows Terminal (scheme), Flow Launcher
# (xaml + Settings.json), neovim, btop, wallpaper, dark/light + accent de Windows.

$script:ThemeRequiredColorKeys = @(
    'background', 'foreground', 'accent', 'cursor',
    'selection_background', 'selection_foreground'
) + (0..15 | ForEach-Object { "color$_" })
$script:ThemeRequiredBorderKeys = @('focused', 'unfocused', 'urgent', 'monocle', 'stack')
$script:ThemeHexPattern = '^#[0-9a-fA-F]{6}$'
$script:ThemeFontPattern = '^[A-Za-z0-9 .\-]{1,64}$'
$script:VSCodeExtensionPattern = '^[A-Za-z0-9][A-Za-z0-9\-]*\.[A-Za-z0-9][A-Za-z0-9\-]*$'

# Secciones opcionales del theme: el theme que no las declara hereda estos valores,
# así los 23 themes existentes siguen renderizando sin tocar su theme.toml.
$script:ThemeDefaults = @{
    bar = @{
        height      = 34
        font_family = 'JetBrainsMono NF'
        font_size   = 13
        padding     = 8
    }
}

function Get-WinarchyThemesDir { Join-Path (Get-WinarchyRoot) 'themes' }

function Get-WinarchyThemes {
    <# Lista los themes drop-in válidos (carpeta con theme.toml). #>
    Get-ChildItem -Path (Get-WinarchyThemesDir) -Directory -ErrorAction SilentlyContinue |
        Where-Object { Test-Path (Join-Path $_.FullName 'theme.toml') } |
        Sort-Object Name |
        ForEach-Object { $_.Name }
}

function Get-WinarchyCurrentTheme {
    $file = Join-Path (Get-WinarchyStateDir) 'current-theme'
    if (Test-Path $file) { (Get-Content $file -Raw).Trim() } else { $null }
}

function Test-WinarchyThemeData {
    <# Valida claves obligatorias. Devuelve lista de faltantes (vacía = válido). #>
    param([Parameter(Mandatory)][hashtable]$Theme)
    $missing = [System.Collections.Generic.List[string]]::new()
    foreach ($k in @('name', 'mode')) {
        if (-not $Theme.ContainsKey($k)) { $missing.Add($k) }
    }
    if ($Theme.ContainsKey('mode') -and $Theme['mode'] -notin @('dark', 'light')) {
        $missing.Add("mode (must be 'dark' or 'light')")
    }
    # Los valores se sustituyen textualmente en JSON/CSS/YAML/XAML/INI/TOML/Lua generados:
    # el formato se valida acá, en el boundary, y no se escapa por destino.
    if (-not $Theme.ContainsKey('colors')) { $missing.Add('[colors]') }
    else {
        foreach ($k in $script:ThemeRequiredColorKeys) {
            if (-not $Theme['colors'].ContainsKey($k)) { $missing.Add("colors.$k") }
            elseif ($Theme['colors'][$k] -notmatch $script:ThemeHexPattern) { $missing.Add("colors.$k (must be #rrggbb)") }
        }
    }
    if (-not $Theme.ContainsKey('borders')) { $missing.Add('[borders]') }
    else {
        foreach ($k in $script:ThemeRequiredBorderKeys) {
            if (-not $Theme['borders'].ContainsKey($k)) { $missing.Add("borders.$k") }
            elseif ($Theme['borders'][$k] -notmatch $script:ThemeHexPattern) { $missing.Add("borders.$k (must be #rrggbb)") }
        }
    }
    # [ui] desacopla los colores de la barra de la paleta ANSI (ver Build-WinarchyThemeContext).
    if ($Theme.ContainsKey('ui')) {
        foreach ($k in $Theme['ui'].Keys) {
            if ($k -notin @('system', 'media', 'net')) { $missing.Add("ui.$k (unknown key)") }
            elseif ($Theme['ui'][$k] -notmatch $script:ThemeHexPattern) { $missing.Add("ui.$k (must be #rrggbb)") }
        }
    }
    # [bar] es opcional (hereda ThemeDefaults), pero si el theme la declara sus medidas
    # entran en el YAML/CSS generado: un valor no numerico rompe la barra entera.
    if ($Theme.ContainsKey('bar')) {
        foreach ($k in @('height', 'font_size', 'padding')) {
            if ($Theme['bar'].ContainsKey($k) -and $Theme['bar'][$k] -isnot [int64]) {
                $missing.Add("bar.$k (must be an integer)")
            }
        }
        if ($Theme['bar'].ContainsKey('font_family') -and $Theme['bar']['font_family'] -notmatch $script:ThemeFontPattern) {
            $missing.Add('bar.font_family (must be a font name)')
        }
    }
    # Sin la coma: envuelta, `@(Test-WinarchyThemeData ...)` daba un array con la List
    # adentro y .Count siempre valía 1. Los llamadores envuelven con @().
    $missing
}

$script:SemanticToAnsi = [ordered]@{
    color0 = 'darker_background'; color1 = 'red';            color2 = 'green'
    color3 = 'yellow';            color4 = 'blue';           color5 = 'magenta'
    color6 = 'cyan';              color7 = 'light_foreground'
    color8 = 'muted';             color9 = 'bright_red';     color10 = 'bright_green'
    color11 = 'bright_yellow';    color12 = 'bright_blue';   color13 = 'bright_magenta'
    color14 = 'bright_cyan';      color15 = 'bright_foreground'
}

function Expand-WinarchyThemePalette {
    <# Completa los slots ANSI y los bordes desde una paleta con nombres semánticos.
       Lo ya declarado nunca se pisa. #>
    param([Parameter(Mandatory)][hashtable]$Theme)
    if (-not $Theme.ContainsKey('colors')) { return $Theme }
    $c = $Theme['colors']

    foreach ($slot in $script:SemanticToAnsi.Keys) {
        $from = $script:SemanticToAnsi[$slot]
        if (-not $c.ContainsKey($slot) -and $c.ContainsKey($from)) { $c[$slot] = $c[$from] }
    }
    if (-not $c.ContainsKey('cursor') -and $c.ContainsKey('foreground')) { $c['cursor'] = $c['foreground'] }
    if (-not $c.ContainsKey('selection_background') -and $c.ContainsKey('selection')) { $c['selection_background'] = $c['selection'] }
    if (-not $c.ContainsKey('selection_foreground') -and $c.ContainsKey('background')) { $c['selection_foreground'] = $c['background'] }

    if (-not $Theme.ContainsKey('borders')) {
        $derived = @{
            focused = 'accent'; unfocused = 'darker_background'; urgent = 'red'
            monocle = 'magenta'; stack = 'cyan'
        }
        $borders = @{}
        foreach ($k in $derived.Keys) {
            if ($c.ContainsKey($derived[$k])) { $borders[$k] = $c[$derived[$k]] }
        }
        if ($borders.Count -eq $derived.Count) { $Theme['borders'] = $borders }
    }
    $Theme
}

function Get-WinarchyGameIgnoreRulesJson {
    <# Fragmento JSON de ignore-rules de komorebi generado desde games.toml. #>
    $fragment = ''
    foreach ($exe in (Get-WinarchyGames)) {
        $fragment += ",`n    { `"kind`": `"Exe`", `"id`": `"$exe`", `"matching_strategy`": `"Equals`" }"
    }
    $fragment
}

function Build-WinarchyThemeContext {
    param([Parameter(Mandatory)][hashtable]$Theme, [Parameter(Mandatory)][string]$ThemeDir)
    $ctx = ConvertTo-WinarchyFlatContext -Data $script:ThemeDefaults
    foreach ($kv in (ConvertTo-WinarchyFlatContext -Data $Theme).GetEnumerator()) { $ctx[$kv.Key] = $kv.Value }
    $ctx['computed.theme_dir'] = Split-Path $ThemeDir -Leaf
    # Raíz del repo con forward slashes: apto para rutas dentro de JSON generado
    $ctx['computed.root'] = (Get-WinarchyRoot) -replace '\\', '/'
    $ctx['computed.ui_language'] = Get-WinarchyUiLanguage -Language (Get-UICulture).Name
    $ctx['computed.game_ignore_rules'] = Get-WinarchyGameIgnoreRulesJson
    $ctx['computed.bar_position'] = Get-WinarchyBarPosition
    $ctx['computed.bar_background'] = Get-WinarchyBarBackground -Hex $Theme['colors']['background']
    $ctx['computed.bar_opacity'] = if (Test-WinarchyBarTransparent) { '0.72' } else { '1' }
    $dockOn = Test-WinarchyBarDock
    $offset = if ($dockOn) { Get-WinarchyDockWorkAreaOffset }
    # Cloak usa el COM de Explorer (ImmersiveShell): sin Explorer komorebi aborta al mover un contenedor (verificado, 0x80040154), así que con la shell de sesión se esconde con Hide
    $ctx['computed.window_hiding'] = if ((Get-WinarchyCustomShellStatus).State -eq 'Installed') { 'Hide' } else { 'Cloak' }
    $ctx['computed.dock'] = if ($dockOn) { 'true' } else { 'false' }
    $ctx['computed.dock_float'] = if ((Get-WinarchyDockMode) -eq 'float') { 'true' } else { 'false' }
    $ctx['computed.dock_hide'] = if ((Get-WinarchyDockMode) -eq 'hide') { 'true' } else { 'false' }
    $ctx['computed.cluster_monitor'] = Get-WinarchyClusterMonitor
    $ctx['computed.dock_auto'] = if ((Get-WinarchyDockMode) -eq 'auto') { 'true' } else { 'false' }
    $ctx['computed.hide_native'] = if ($dockOn -and (Test-WinarchyTaskbarHidden)) { 'true' } else { 'false' }
    $ctx['computed.work_top'] = if ($offset) { $offset.Top } else { 0 }
    $ctx['computed.work_bottom'] = if ($offset) { $offset.Bottom } else { 2 }
    # La traslucidez sobre fondo claro degrada la legibilidad: solo los themes oscuros.
    $ctx['computed.terminal_opacity'] = if ($Theme['mode'] -eq 'light') { '1.0' } else { '0.95' }
    # auto-accent puede traer un accent tan oscuro (o claro) como el background:
    # accent_ui es el accent corregido para usarse como texto/superficie dentro de
    # apps con fondo del theme, y on_accent el texto legible sobre ese accent_ui.
    $ctx['colors.accent_ui'] = Get-WinarchyReadableAccentHex -Accent $Theme['colors']['accent'] -Background $Theme['colors']['background']
    $ctx['colors.on_accent'] = Get-WinarchyOnAccentHex -Hex $ctx['colors.accent_ui']
    $urgent = if ($Theme.ContainsKey('borders') -and $Theme['borders'].ContainsKey('urgent')) { $Theme['borders']['urgent'] } else { $Theme['colors']['accent'] }
    $ctx['colors.urgent_ui'] = Get-WinarchyReadableAccentHex -Accent $urgent -Background $Theme['colors']['background']
    # Colores semanticos de la barra. color0-15 son la paleta ANSI (terminal, btop,
    # nvim), donde el rojo tiene que ser rojo; la barra los reusaba como colores de UI.
    # Por default siguen cayendo en los mismos slots, pero un theme puede declarar [ui]
    # aparte cuando su accent es dinamico y una paleta fija choca (ver auto-accent).
    foreach ($pair in @(@('system', 'color6'), @('media', 'color5'), @('net', 'color4'))) {
        if (-not $ctx.ContainsKey("ui.$($pair[0])")) { $ctx["ui.$($pair[0])"] = $ctx["colors.$($pair[1])"] }
    }
    # Sobre fondo claro esos slots se pierden contra la barra.
    if ($Theme['mode'] -eq 'light') {
        foreach ($k in 'system', 'media', 'net') {
            if ($ctx["ui.$k"]) {
                $ctx["ui.$k"] = Get-WinarchyReadableAccentHex -Accent $ctx["ui.$k"] -Background $Theme['colors']['background'] -MinDiff 130
            }
        }
    }
    # Texto secundario y de acento: 4,5:1 sobre el fondo y sobre la superficie elevada (color0).
    $grounds = @($Theme['colors']['background'], $Theme['colors']['color0']) | Where-Object { $_ }
    foreach ($pair in @(@('muted', 'color8'), @('accent', 'accent_ui'))) {
        $value = $ctx["colors.$($pair[1])"]
        $ctx["ui.$($pair[0])"] = if ($value) { Get-WinarchyReadableTextHex -Color $value -Grounds $grounds } else { $value }
    }
    # Accent como "R;G;B" decimal, para escapes ANSI truecolor (fastfetch usa "38;2;R;G;B")
    $accentHex = $ctx['colors.accent_ui'].TrimStart('#')
    $ctx['colors.accent_ansi_rgb'] = (0, 2, 4 | ForEach-Object {
            [Convert]::ToInt32($accentHex.Substring($_, 2), 16) }) -join ';'

    # Tokens del esquema de JetBrains: hex sin '#' y mezclas de la paleta.
    foreach ($kv in @($ctx.GetEnumerator() | Where-Object { $_.Key -like 'colors.*' })) {
        if ($kv.Value -is [string] -and $kv.Value -match '^#[0-9a-fA-F]{6}$') {
            $ctx["$($kv.Key)_bare"] = $kv.Value.TrimStart('#')
        }
    }
    $c = $Theme['colors']
    $mixes = if (@($script:ThemeRequiredColorKeys | Where-Object { -not $c.ContainsKey($_) }).Count) { @{} } else { @{
        icls_caret_row   = @($c['background'], $c['color8'], 0.25)
        icls_surface     = @($c['background'], $c['foreground'], 0.10)
        icls_guide       = @($c['color0'], $c['color8'], 0.15)
        icls_guide_active = @($c['color8'], $c['color15'], 0.80)
        icls_line_numbers = @($c['foreground'], $c['color0'], 0.70)
        icls_selection   = @($c['background'], $ctx['colors.accent_ui'], 0.35)
        icls_search      = @($c['background'], $ctx['colors.accent_ui'], 0.20)
        icls_vcs_added   = @($c['background'], $c['color2'], 0.20)
        icls_vcs_deleted = @($c['background'], $c['color1'], 0.20)
        icls_vcs_modified = @($c['background'], $ctx['colors.accent_ui'], 0.15)
        icls_warning     = @($c['background'], $c['color3'], 0.30)
        files_surface    = @($c['background'], $c['foreground'], 0.06)
        files_selection  = @($c['background'], $ctx['colors.accent_ui'], 0.28)
    } }
    foreach ($k in $mixes.Keys) {
        $ctx["computed.$k"] = (Get-WinarchyMixedHex -A $mixes[$k][0] -B $mixes[$k][1] -Weight $mixes[$k][2]).TrimStart('#')
    }
    $ctx
}

function Get-WinarchyRenderTargets {
    <# Mapa template → archivo generado dentro del repo. #>
    $root = Get-WinarchyRoot
    @(
        @{ Template = 'komorebi.json.tpl';                Output = Join-Path $root 'config\komorebi\komorebi.json';      Validate = 'json' }
        @{ Template = 'yasb-styles.css.tpl';              Output = Join-Path $root 'config\yasb\styles.css';             Validate = $null }
        @{ Template = 'yasb-config.yaml.tpl';             Output = Join-Path $root 'config\yasb\config.yaml';            Validate = $null }
        @{ Template = 'wezterm.lua.tpl';                  Output = Join-Path $root 'config\wezterm\wezterm.lua';        Validate = 'lua' }
        @{ Template = 'windows-terminal-scheme.json.tpl'; Output = Join-Path $root 'config\terminal\winarchy-scheme.json'; Validate = 'json' }
        @{ Template = 'flow-theme.xaml.tpl';              Output = Join-Path $root 'config\flow\Winarchy.xaml';          Validate = 'xml' }
        @{ Template = 'btop.theme.tpl';                   Output = Join-Path $root 'config\btop\winarchy.theme';         Validate = $null }
        @{ Template = 'nvim-theme.lua.tpl';               Output = Join-Path $root 'config\nvim\winarchy-theme.lua';     Validate = $null }
        @{ Template = 'shell-theme.json.tpl';             Output = Join-Path $root 'config\shell\theme.json';           Validate = 'json' }
        @{ Template = 'files-theme.json.tpl';             Output = Join-Path $root 'config\files\theme.json';           Validate = 'json' }
        @{ Template = 'ahk-theme.ini.tpl';                Output = Join-Path $root 'config\ahk\theme.ini';               Validate = $null }
        @{ Template = 'obsidian.css.tpl';                 Output = Join-Path $root 'config\obsidian\winarchy-theme.css'; Validate = $null }
        @{ Template = 'starship.toml.tpl';                Output = Join-Path $root 'config\pwsh\starship.toml';          Validate = $null }
        @{ Template = 'jetbrains.icls.tpl';               Output = Join-Path $root 'config\jetbrains\winarchy.icls';    Validate = 'xml' }
    )
}

function Assert-WinarchyWeztermConfig {
    <#
      Valida el wezterm.lua staged con el propio WezTerm. `ls-fonts` es el único
      subcomando que reporta el error de Lua (show-keys cae en silencio a los defaults),
      y su exit code no sirve para nada en la build pinneada: se mira la salida.
      Sin WezTerm instalado no hay validación posible y no es motivo para abortar.
    #>
    param([Parameter(Mandatory)][string]$Path)
    $exe = Get-Command 'wezterm' -ErrorAction SilentlyContinue
    if (-not $exe) { return }
    $out = & $exe.Source --config-file $Path ls-fonts 2>&1 | Out-String
    if ($out -match 'syntax error|Error in lua') {
        throw "wezterm.lua is invalid: $(($out -split "`n" | Where-Object { $_ -match 'error' } | Select-Object -First 1).Trim())"
    }
}

function Get-WinarchyTerminalSettingsPath {
    $candidates = @(
        "$env:LOCALAPPDATA\Packages\Microsoft.WindowsTerminal_8wekyb3d8bbwe\LocalState\settings.json",
        "$env:LOCALAPPDATA\Microsoft\Windows Terminal\settings.json"
    )
    $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}

function Merge-WinarchyTerminalScheme {
    <# Merge quirúrgico: el scheme "Winarchy", el theme "Winarchy" (barra de pestañas,
       que es una superficie aparte del color scheme) y la fuente del profile default. #>
    param(
        [Parameter(Mandatory)][string]$SchemeJsonPath,
        [string]$FontFamily,
        [string]$TabBackground,
        [ValidateSet('dark', 'light')][string]$Mode
    )
    $settingsPath = Get-WinarchyTerminalSettingsPath
    if (-not $settingsPath) {
        Write-WinarchyWarn 'Windows Terminal settings.json not found; scheme not applied.'
        return $null
    }
    $settings = Get-Content $settingsPath -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable
    $scheme = Get-Content $SchemeJsonPath -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable

    if (-not $settings.ContainsKey('schemes')) { $settings['schemes'] = @() }
    $settings['schemes'] = @($settings['schemes'] | Where-Object { $_['name'] -ne 'Winarchy' }) + @($scheme)

    if (-not $settings.ContainsKey('profiles')) { $settings['profiles'] = @{} }
    if ($settings['profiles'] -is [hashtable]) {
        if (-not $settings['profiles'].ContainsKey('defaults') -or $null -eq $settings['profiles']['defaults']) {
            $settings['profiles']['defaults'] = @{}
        }
        $settings['profiles']['defaults']['colorScheme'] = 'Winarchy'
        if ($FontFamily) {
            if (-not $settings['profiles']['defaults'].ContainsKey('font') -or $settings['profiles']['defaults']['font'] -isnot [hashtable]) {
                $settings['profiles']['defaults']['font'] = @{}
            }
            $settings['profiles']['defaults']['font']['face'] = $FontFamily
        }
    }

    if ($TabBackground -and $Mode) {
        $theme = @{
            name   = 'Winarchy'
            tabRow = @{ background = $TabBackground; unfocusedBackground = $TabBackground }
            window = @{ applicationTheme = $Mode }
        }
        if (-not $settings.ContainsKey('themes')) { $settings['themes'] = @() }
        $settings['themes'] = @($settings['themes'] | Where-Object { $_['name'] -ne 'Winarchy' }) + @($theme)
        $settings['theme'] = 'Winarchy'
    }

    if ($settings['profiles'] -isnot [hashtable]) {
        Write-WinarchyWarn 'Windows Terminal profiles use the legacy list format; the Winarchy color scheme was added but not set as default.'
    }
    Set-WinarchyFileAtomic -Path $settingsPath -Value ($settings | ConvertTo-Json -Depth 50)
    $settingsPath
}

function Set-WinarchyFlowTheme {
    <# Copia el xaml al dir de themes de Flow y apunta Settings.json a "Winarchy". #>
    param([Parameter(Mandatory)][string]$XamlPath, [string]$FontFamily)
    $flowDir = "$env:APPDATA\FlowLauncher"
    if (-not (Test-Path $flowDir)) {
        Write-WinarchyWarn 'Flow Launcher not found; Flow theme not applied.'
        return
    }
    $themesDir = Join-Path $flowDir 'Themes'
    if (-not (Test-Path $themesDir)) { New-Item -ItemType Directory -Path $themesDir -Force | Out-Null }
    $target = Join-Path $themesDir 'Winarchy.xaml'
    # Flow vigila el archivo y lo abre al cambiar: sin cambio no se toca, y un bloqueo breve se reintenta.
    for ($try = 1; ; $try++) {
        try {
            if ((Test-Path $target) -and (Get-FileHash $XamlPath -ErrorAction Stop).Hash -eq (Get-FileHash $target -ErrorAction Stop).Hash) { break }
            Copy-Item $XamlPath $target -Force -ErrorAction Stop
            break
        }
        catch [System.IO.IOException] { if ($try -ge 5) { throw }; Start-Sleep -Milliseconds 300 }
    }

    $settingsPath = Join-Path $flowDir 'Settings\Settings.json'
    if (Test-Path $settingsPath) {
        $settings = Get-Content $settingsPath -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable
        $settings['Theme'] = 'Winarchy'
        if ($FontFamily) {
            foreach ($k in @('QueryBoxFont', 'ResultFont', 'ResultSubFont')) { $settings[$k] = $FontFamily }
        }
        # Flow toma el escritorio de la shell por una app a pantalla completa; el silencio sobre juegos lo decide AHK
        $settings['IgnoreHotkeysOnFullscreen'] = $false
        # acrylic y sombra pintan fuera del borde del theme: un halo mas grande que la ventana
        $settings['BackdropType'] = 0
        $settings['UseDropShadowEffect'] = $false
        Set-WinarchyFileAtomic -Path $settingsPath -Value ($settings | ConvertTo-Json -Depth 50)
    }
}

function Get-WinarchyVSCodeEditors {
    <# Editores familia VS Code soportados: CLI para extensiones + path del settings.json. #>
    @(
        @{ Id = 'code';   Cli = 'code';   Settings = "$env:APPDATA\Code\User\settings.json" }
        @{ Id = 'cursor'; Cli = 'cursor'; Settings = "$env:APPDATA\Cursor\User\settings.json" }
    )
}

function Get-WinarchyVSCodeSettingsFiles {
    <# settings.json raíz + el de cada perfil de usuario existente (un perfil activo
       pisa al settings raíz, así que el theme debe escribirse en ambos niveles). #>
    param([Parameter(Mandatory)][hashtable]$Editor)
    $files = [System.Collections.Generic.List[string]]::new()
    $files.Add($Editor.Settings)
    $profiles = Join-Path (Split-Path $Editor.Settings -Parent) 'profiles'
    if (Test-Path $profiles) {
        foreach ($p in Get-ChildItem $profiles -Directory -ErrorAction SilentlyContinue) {
            $s = Join-Path $p.FullName 'settings.json'
            if (Test-Path $s) { $files.Add($s) }
        }
    }
    $files
}

function Get-WinarchyVSCodeProfileNames {
    <# Nombres de los perfiles de usuario del editor (registro en
       globalStorage\storage.json bajo userDataProfiles). Best-effort: vacío si no hay. #>
    param([Parameter(Mandatory)][hashtable]$Editor)
    $storage = Join-Path (Split-Path $Editor.Settings -Parent) 'globalStorage\storage.json'
    if (-not (Test-Path $storage)) { return @() }
    try {
        $data = Get-Content $storage -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable
        @($data['userDataProfiles'] | Where-Object { $_ -and $_['name'] } | ForEach-Object { $_['name'] })
    }
    catch { @() }
}

function Set-WinarchyThemeLiveAccent {
    <# Pisa el accent placeholder de un theme dinámico con el de Windows; devuelve el hex, o $null si no se pudo leer. #>
    param([Parameter(Mandatory)][hashtable]$Theme)
    $liveAccent = Get-WinarchyWindowsAccent
    if ($liveAccent) {
        $Theme['colors']['accent'] = $liveAccent
        $Theme['borders']['focused'] = $liveAccent
        $Theme['borders']['monocle'] = Get-WinarchyShadedHex -Hex $liveAccent -Factor 0.25
        $Theme['borders']['stack'] = Get-WinarchyShadedHex -Hex $liveAccent -Factor -0.2
    }
    $liveAccent
}

function Set-WinarchyJsonSetting {
    <# Setea una clave string editando solo ese valor en el texto: los settings de estas
       apps son JSONC (comentarios, trailing commas) y un parse/re-serialize los
       destruiría. Valida que el resultado siga parseando antes de escribir. #>
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$Key,
        [Parameter(Mandatory)][string]$Value
    )
    $json = ConvertTo-Json $Value -Compress   # escapa comillas, barras y control chars
    $raw = if (Test-Path $Path) { Get-Content $Path -Raw -Encoding UTF8 } else { '' }
    if (-not $raw -or -not $raw.Trim()) {
        Set-WinarchyFileAtomic -Path $Path -Value "{`n  `"$Key`": $json`n}"
        return
    }
    $pattern = [regex]("(`"$([regex]::Escape($Key))`"\s*:\s*)`"(?:[^`"\\]|\\.)*`"")
    if ($pattern.IsMatch($raw)) {
        $updated = $pattern.Replace($raw, { param($m) $m.Groups[1].Value + $json }, 1)
    }
    else {
        $brace = $raw.IndexOf('{')
        if ($brace -lt 0) { throw "no root JSON object: $Path" }
        $rest = $raw.Substring($brace + 1)
        $comma = if ($rest -match '^\s*\}') { '' } else { ',' }
        $updated = $raw.Substring(0, $brace + 1) + "`n  `"$Key`": $json$comma" + $rest
    }
    $null = $updated | ConvertFrom-Json -AsHashtable   # sanity: sigue siendo JSON(C) válido
    Set-WinarchyFileAtomic -Path $Path -Value $updated
}

function Get-WinarchyObsidianVaults {
    <# Vaults registrados en el índice de Obsidian que tienen carpeta .obsidian\. #>
    $index = "$env:APPDATA\obsidian\obsidian.json"
    if (-not (Test-Path $index)) { return @() }
    try { $data = Get-Content $index -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable }
    catch { return @() }
    if (-not $data -or -not $data.ContainsKey('vaults')) { return @() }
    @($data['vaults'].Values | ForEach-Object { $_['path'] } | Where-Object {
            $_ -and (Test-Path -LiteralPath "$_\.obsidian")
        })
}

function Sync-WinarchyJetBrains {
    <# Copia el jetbrains.icls del theme a cada IDE bajo %APPDATA%\JetBrains y apunta
       el scheme global. Sin drop-in: limpia el Winarchy.icls previo (colors.scheme.xml
       queda como esté, igual que omarchy). El IDE abierto recoge el scheme al reiniciar. #>
    param([Parameter(Mandatory)][string]$ThemeDir)
    $jbRoot = "$env:APPDATA\JetBrains"
    if (-not (Test-Path $jbRoot)) { return }

    $icls = Join-Path $ThemeDir 'jetbrains.icls'
    if (-not (Test-Path $icls)) { $icls = Join-Path (Get-WinarchyRoot) 'config\jetbrains\winarchy.icls' }
    $schemeName = $null
    if (Test-Path $icls) {
        try { $schemeName = ([xml](Get-Content $icls -Raw -Encoding UTF8)).scheme.name }
        catch { Write-WinarchyWarn "Theme's jetbrains.icls does not parse as XML; JetBrains skipped." ; return }
    }

    foreach ($product in Get-ChildItem $jbRoot -Directory -ErrorAction SilentlyContinue) {
        if (-not (Test-Path (Join-Path $product.FullName 'options'))) { continue }
        $target = Join-Path $product.FullName 'colors\Winarchy.icls'

        if (-not $schemeName) {
            if (Test-Path $target) { Remove-Item $target -Force }
            continue
        }

        $colorsDir = Split-Path $target -Parent
        if (-not (Test-Path $colorsDir)) { New-Item -ItemType Directory -Path $colorsDir -Force | Out-Null }
        Copy-Item $icls $target -Force

        $schemeXmlPath = Join-Path $product.FullName 'options\colors.scheme.xml'
        if (Test-Path $schemeXmlPath) {
            try { $doc = [xml](Get-Content $schemeXmlPath -Raw -Encoding UTF8) }
            catch {
                Write-WinarchyWarn "colors.scheme.xml of $($product.Name) does not parse; global scheme not pointed."
                continue
            }
        }
        else {
            $doc = [xml]'<application />'
        }
        $component = $doc.SelectSingleNode("//component[@name='EditorColorsManagerImpl']")
        if (-not $component) {
            $component = $doc.CreateElement('component')
            $component.SetAttribute('name', 'EditorColorsManagerImpl')
            $doc.DocumentElement.AppendChild($component) | Out-Null
        }
        $node = $component.SelectSingleNode('global_color_scheme')
        if (-not $node) {
            $node = $doc.CreateElement('global_color_scheme')
            $component.AppendChild($node) | Out-Null
        }
        $node.SetAttribute('name', $schemeName)
        $doc.Save($schemeXmlPath)
    }
}

function Sync-WinarchyVSCode {
    <# Merge quirúrgico de workbench.colorTheme en VS Code/Cursor según vscode.json del
       theme; instala la extensión si falta. Sin drop-in: no toca settings. #>
    param([Parameter(Mandatory)][string]$ThemeDir)
    $dropin = Join-Path $ThemeDir 'vscode.json'
    if (-not (Test-Path $dropin)) { return }
    try { $spec = Get-Content $dropin -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable }
    catch { Write-WinarchyWarn "Theme's vscode.json does not parse; VS Code skipped."; return }
    if (-not $spec -or -not $spec['name']) { return }
    if ($spec['extension'] -and $spec['extension'] -notmatch $script:VSCodeExtensionPattern) {
        Write-WinarchyWarn "Theme's vscode.json declares an extension that is not publisher.name; not installed."
        $spec['extension'] = $null
    }

    foreach ($editor in Get-WinarchyVSCodeEditors) {
        $cli = Get-Command $editor.Cli -ErrorAction SilentlyContinue
        if (-not $cli) { continue }

        if ($spec['extension']) {
            # Las extensiones son por perfil: el default (sin flag) + cada perfil de usuario.
            $scopes = @(, @()) + @(Get-WinarchyVSCodeProfileNames $editor | ForEach-Object { , @('--profile', $_) })
            foreach ($scopeArgs in $scopes) {
                try {
                    $installed = @(& $cli.Source --list-extensions @scopeArgs 2>$null)
                    if ($installed -notcontains $spec['extension']) {
                        & $cli.Source --install-extension $spec['extension'] @scopeArgs 2>$null | Out-Null
                    }
                }
                catch { Write-WinarchyWarn "Extension $($spec['extension']) not installed in $($editor.Id); the theme will resolve once it shows up." }
            }
        }

        $dir = Split-Path $editor.Settings -Parent
        if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
        foreach ($settingsPath in Get-WinarchyVSCodeSettingsFiles $editor) {
            try { Set-WinarchyJsonSetting -Path $settingsPath -Key 'workbench.colorTheme' -Value $spec['name'] }
            catch { Write-WinarchyWarn "$($editor.Id) settings not updatable ($settingsPath); colorTheme not applied there." }
        }
    }
}

function Sync-WinarchyClaudeCode {
    <# Alinea el theme de Claude Code con el dark/light del theme activo. #>
    param([Parameter(Mandatory)][ValidateSet('dark', 'light')][string]$Mode)
    $settings = Join-Path ([Environment]::GetFolderPath('UserProfile')) '.claude\settings.json'
    if (-not (Test-Path $settings)) { return }
    try { Set-WinarchyJsonSetting -Path $settings -Key 'theme' -Value $Mode }
    catch { Write-WinarchyWarn "Claude Code settings not updatable ($settings); theme not applied there." }
}

function Sync-WinarchyObsidian {
    <# Copia el CSS renderizado a .obsidian\themes\Winarchy\ de cada vault registrado.
       manifest.json solo se crea si falta; appearance.json no se toca (activación manual). #>
    param([Parameter(Mandatory)][string]$CssPath)
    if (-not (Test-Path $CssPath)) { return }
    foreach ($vault in Get-WinarchyObsidianVaults) {
        try {
            $themeDir = Join-Path $vault '.obsidian\themes\Winarchy'
            if (-not (Test-Path $themeDir)) { New-Item -ItemType Directory -Path $themeDir -Force | Out-Null }
            Copy-Item $CssPath (Join-Path $themeDir 'theme.css') -Force
            $manifest = Join-Path $themeDir 'manifest.json'
            if (-not (Test-Path $manifest)) {
                @'
{
  "name": "Winarchy",
  "version": "1.0.0",
  "minAppVersion": "0.16.0",
  "description": "Synced with the active Winarchy theme",
  "author": "Winarchy"
}
'@ | Set-Content -Path $manifest -Encoding UTF8
            }
        }
        catch { Write-WinarchyWarn "Obsidian vault not writable, skipped: $vault" }
    }
}

function Get-WinarchyAdapterBackupTargets {
    <# Archivos externos que los adapters pueden tocar, con subruta relativa única dentro
       del snapshot (evita colisión entre settings.json / colors.scheme.xml homónimos). #>
    $targets = [System.Collections.Generic.List[hashtable]]::new()
    $jbRoot = "$env:APPDATA\JetBrains"
    if (Test-Path $jbRoot) {
        foreach ($product in Get-ChildItem $jbRoot -Directory -ErrorAction SilentlyContinue) {
            if (-not (Test-Path (Join-Path $product.FullName 'options'))) { continue }
            $targets.Add(@{ Path = Join-Path $product.FullName 'colors\Winarchy.icls';      Rel = "jetbrains\$($product.Name)\Winarchy.icls" })
            $targets.Add(@{ Path = Join-Path $product.FullName 'options\colors.scheme.xml'; Rel = "jetbrains\$($product.Name)\colors.scheme.xml" })
        }
    }
    foreach ($editor in Get-WinarchyVSCodeEditors) {
        $userDir = Split-Path $editor.Settings -Parent
        foreach ($file in Get-WinarchyVSCodeSettingsFiles $editor) {
            $targets.Add(@{ Path = $file; Rel = "vscode\$($editor.Id)\$($file.Substring($userDir.Length + 1))" })
        }
    }
    $i = 0
    foreach ($vault in Get-WinarchyObsidianVaults) {
        $targets.Add(@{ Path = Join-Path $vault '.obsidian\themes\Winarchy\theme.css'; Rel = "obsidian\$i\theme.css" })
        $i++
    }
    , $targets
}

function Get-WinarchyWindowsAccent {
    <# Accent vivo de Windows (DWORD ABGR del registry → '#rrggbb'); $null si no es legible. #>
    foreach ($probe in @(
            @{ Path = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Accent'; Name = 'AccentColorMenu' },
            @{ Path = 'HKCU:\SOFTWARE\Microsoft\Windows\DWM'; Name = 'AccentColor' }
        )) {
        $item = Get-ItemProperty -Path $probe.Path -Name $probe.Name -ErrorAction SilentlyContinue
        if ($item) {
            $v = $item.($probe.Name)
            return ('#{0:x2}{1:x2}{2:x2}' -f ($v -band 0xFF), (($v -shr 8) -band 0xFF), (($v -shr 16) -band 0xFF))
        }
    }
    $null
}

function Get-WinarchyShadedHex {
    <# Lerp de '#rrggbb' hacia blanco (Factor > 0) o hacia negro (Factor < 0). #>
    param([Parameter(Mandatory)][string]$Hex, [Parameter(Mandatory)][double]$Factor)
    $target = if ($Factor -ge 0) { 255 } else { 0 }
    $f = [Math]::Abs($Factor)
    $rgb = foreach ($i in @(1, 3, 5)) {
        $c = [Convert]::ToInt32($Hex.Substring($i, 2), 16)
        [int][Math]::Round($c + ($target - $c) * $f)
    }
    '#{0:x2}{1:x2}{2:x2}' -f $rgb[0], $rgb[1], $rgb[2]
}

function Get-WinarchyMixedHex {
    <# Interpola dos colores: Weight 0 devuelve A, 1 devuelve B. #>
    param(
        [Parameter(Mandatory)][string]$A,
        [Parameter(Mandatory)][string]$B,
        [Parameter(Mandatory)][double]$Weight
    )
    $ha = $A.TrimStart('#'); $hb = $B.TrimStart('#')
    $parts = 0, 2, 4 | ForEach-Object {
        $x = [Convert]::ToInt32($ha.Substring($_, 2), 16)
        $y = [Convert]::ToInt32($hb.Substring($_, 2), 16)
        '{0:x2}' -f [int][Math]::Round($x + ($y - $x) * $Weight)
    }
    '#' + ($parts -join '')
}

function Get-WinarchyYiqLuminance {
    <# Luminancia YIQ (0-255) de un '#rrggbb'. #>
    param([Parameter(Mandatory)][string]$Hex)
    $r = [Convert]::ToInt32($Hex.Substring(1, 2), 16)
    $g = [Convert]::ToInt32($Hex.Substring(3, 2), 16)
    $b = [Convert]::ToInt32($Hex.Substring(5, 2), 16)
    (($r * 299) + ($g * 587) + ($b * 114)) / 1000
}

function Get-WinarchyOnAccentHex {
    <# Blanco o negro, el que más contrasta (WCAG) con el color dado. #>
    param([Parameter(Mandatory)][string]$Hex)
    if ((Get-WinarchyContrast '#000000' $Hex) -ge (Get-WinarchyContrast '#ffffff' $Hex)) { '#000000' } else { '#ffffff' }
}

function Get-WinarchyContrast {
    <# Relación de contraste WCAG entre dos '#rrggbb', de 1 a 21. #>
    param([Parameter(Mandatory)][string]$A, [Parameter(Mandatory)][string]$B)
    $lum = foreach ($hex in $A, $B) {
        $rgb = foreach ($i in 1, 3, 5) {
            $c = [Convert]::ToInt32($hex.Substring($i, 2), 16) / 255
            if ($c -le 0.04045) { $c / 12.92 } else { [Math]::Pow(($c + 0.055) / 1.055, 2.4) }
        }
        0.2126 * $rgb[0] + 0.7152 * $rgb[1] + 0.0722 * $rgb[2]
    }
    ([Math]::Max($lum[0], $lum[1]) + 0.05) / ([Math]::Min($lum[0], $lum[1]) + 0.05)
}

function Get-WinarchyReadableTextHex {
    <# Acerca Color a blanco o negro lo justo para llegar a Min contra todos los fondos; mismo criterio que `readable` de la shell. #>
    param([Parameter(Mandatory)][string]$Color, [Parameter(Mandatory)][string[]]$Grounds, [double]$Min = 4.5)
    $worst = { param($hex) ($Grounds | ForEach-Object { Get-WinarchyContrast $hex $_ } | Measure-Object -Minimum).Minimum }
    $end = if ((& $worst '#ffffff') -ge (& $worst '#000000')) { '#ffffff' } else { '#000000' }
    foreach ($step in 0..20) {
        $hex = Get-WinarchyMixedHex -A $Color -B $end -Weight ($step / 20)
        if ((& $worst $hex) -ge $Min) { return $hex }
    }
    $end
}

function Get-WinarchyReadableAccentHex {
    <# Accent apto como texto/superficie sobre el background del theme: si el
       contraste YIQ es bajo, lo acerca a blanco (fondo oscuro) o negro (fondo
       claro) lo justo para que se distinga. Themes curados quedan intactos. #>
    param([Parameter(Mandatory)][string]$Accent, [Parameter(Mandatory)][string]$Background, [double]$MinDiff = 80)
    $bgYiq = Get-WinarchyYiqLuminance -Hex $Background
    $direction = if ($bgYiq -lt 128) { 1.0 } else { -1.0 }
    $hex = $Accent
    for ($f = 0.0; $f -le 1.0; $f += 0.1) {
        $hex = Get-WinarchyShadedHex -Hex $Accent -Factor ($direction * $f)
        if ([Math]::Abs((Get-WinarchyYiqLuminance -Hex $hex) - $bgYiq) -ge $MinDiff) { break }
    }
    $hex
}

function Get-WinarchyAccentPalette {
    <# AccentPalette de Windows 11: 8 colores RGBA (tres claros, el accent, tres oscuros y el magenta fijo que escribe Windows). Quick Settings, Ajustes y la taskbar leen esto y no AccentColorMenu. #>
    param([Parameter(Mandatory)][string]$Hex)
    $shades = @(
        (Get-WinarchyShadedHex -Hex $Hex -Factor 0.75), (Get-WinarchyShadedHex -Hex $Hex -Factor 0.5), (Get-WinarchyShadedHex -Hex $Hex -Factor 0.13),
        $Hex,
        (Get-WinarchyShadedHex -Hex $Hex -Factor -0.2), (Get-WinarchyShadedHex -Hex $Hex -Factor -0.46), (Get-WinarchyShadedHex -Hex $Hex -Factor -0.77)
    )
    $bytes = foreach ($c in $shades) { foreach ($i in 1, 3, 5) { [Convert]::ToByte($c.Substring($i, 2), 16) }; [byte]0 }
    [byte[]]($bytes + @(0x88, 0x17, 0x98, 0x00))
}

function Set-WinarchyWindowsAppearance {
    <# Dark/light + accent de Windows vía registry (best-effort, revertible). #>
    param(
        [Parameter(Mandatory)][string]$Mode,
        [Parameter(Mandatory)][string]$AccentHex,
        # themes dinámicos: Windows es el dueño del accent y no se le escribe encima
        [switch]$SkipAccent
    )
    $personalize = 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize'
    $light = if ($Mode -eq 'light') { 1 } else { 0 }
    Set-ItemProperty -Path $personalize -Name 'AppsUseLightTheme' -Value $light -Type DWord
    Set-ItemProperty -Path $personalize -Name 'SystemUsesLightTheme' -Value $light -Type DWord
    # ColorPrevalence = accent sobre taskbar/Start/bordes de ventana. Se activa siempre
    # (incluso en themes dinámicos: el hue lo pone Windows, pero la barra igual reacciona).
    Set-ItemProperty -Path $personalize -Name 'ColorPrevalence' -Value 1 -Type DWord
    Set-ItemProperty -Path 'HKCU:\SOFTWARE\Microsoft\Windows\DWM' -Name 'ColorPrevalence' -Value 1 -Type DWord
    if (-not $SkipAccent) {
        $null = Backup-WinarchyRegistryKey -Key 'HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Accent' -Label 'theme-accent'
        $null = Backup-WinarchyRegistryKey -Key 'HKCU\SOFTWARE\Microsoft\Windows\DWM' -Label 'theme-accent'
        try {
            $r = [Convert]::ToInt32($AccentHex.Substring(1, 2), 16)
            $g = [Convert]::ToInt32($AccentHex.Substring(3, 2), 16)
            $b = [Convert]::ToInt32($AccentHex.Substring(5, 2), 16)
            $abgr = (0xFF -shl 24) -bor ($b -shl 16) -bor ($g -shl 8) -bor $r
            # int32 negativo a propósito: DWord toma el patrón de bits; [uint32] valida rango y revienta
            $explorerAccent = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Accent'
            if (-not (Test-Path $explorerAccent)) { New-Item -Path $explorerAccent -Force | Out-Null }
            Set-ItemProperty -Path $explorerAccent -Name 'AccentColorMenu' -Value $abgr -Type DWord
            Set-ItemProperty -Path $explorerAccent -Name 'StartColorMenu' -Value $abgr -Type DWord
            Set-ItemProperty -Path $explorerAccent -Name 'AccentPalette' -Value (Get-WinarchyAccentPalette -Hex $AccentHex) -Type Binary
            Set-ItemProperty -Path 'HKCU:\SOFTWARE\Microsoft\Windows\DWM' -Name 'AccentColor' -Value $abgr -Type DWord
            Set-ItemProperty -Path 'HKCU:\SOFTWARE\Microsoft\Windows\DWM' -Name 'ColorizationColor' -Value $abgr -Type DWord
            Update-WinarchyShellAccent -Abgr $abgr
        }
        catch { Write-WinarchyWarn "Accent not applied: $($_.Exception.Message)" }
    }
    Send-WinarchyColorSetChange
}

function Update-WinarchyShellAccent {
    <# La shell de Windows 11 cachea el accent: sin esto Quick Settings sigue con el color viejo hasta reiniciar sesion. Ordinal #122 de uxtheme (SetUserColorPreference), no documentado. #>
    param([Parameter(Mandatory)][int]$Abgr)
    try {
        if (-not ('Winarchy.Native.UxColor' -as [type])) {
            Add-Type -TypeDefinition @'
using System.Runtime.InteropServices;
namespace Winarchy.Native {
    [StructLayout(LayoutKind.Sequential)] public struct UxColorPref { public int Start; public int Accent; }
    public static class UxColor {
        [DllImport("uxtheme.dll", EntryPoint = "#122")] public static extern int SetUserColorPreference(ref UxColorPref pref, bool forceReload);
    }
}
'@
        }
        $pref = New-Object Winarchy.Native.UxColorPref
        $pref.Start = $Abgr; $pref.Accent = $Abgr
        $null = [Winarchy.Native.UxColor]::SetUserColorPreference([ref]$pref, $true)
    }
    catch { Write-WinarchyWarn "Shell accent cache not refreshed: $($_.Exception.Message)" }
}

function Send-WinarchyColorSetChange {
    <# WM_SETTINGCHANGE "ImmersiveColorSet": taskbar y apps releen modo/accent sin reiniciar explorer. #>
    if (-not ('Winarchy.Native.SettingChange' -as [type])) {
        Add-Type -Namespace Winarchy.Native -Name SettingChange -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint Msg, UIntPtr wParam, string lParam, uint fuFlags, uint uTimeout, out UIntPtr lpdwResult);
'@
    }
    $result = [UIntPtr]::Zero
    # HWND_BROADCAST, WM_SETTINGCHANGE, SMTO_ABORTIFHUNG
    [Winarchy.Native.SettingChange]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, 'ImmersiveColorSet', 2, 1000, [ref]$result) | Out-Null
}

function Set-WinarchyWallpaper {
    <# Wallpaper Engine si el theme trae perfil; si no, wallpaper estático nativo. #>
    param([Parameter(Mandatory)][string]$ThemeDir)
    $weProfile = Join-Path $ThemeDir 'wallpaper-engine.txt'
    if (Test-Path $weProfile) {
        $we = @(
            "$env:ProgramFiles (x86)\Steam\steamapps\common\wallpaper_engine\wallpaper64.exe",
            "$env:ProgramFiles\Steam\steamapps\common\wallpaper_engine\wallpaper64.exe"
        ) | Where-Object { Test-Path $_ } | Select-Object -First 1
        if ($we) {
            $profileName = (Get-Content $weProfile -Raw).Trim()
            & $we -control openProfile -profile $profileName
            return
        }
    }
    $chosen = Get-WinarchyBackground -Name (Split-Path $ThemeDir -Leaf)
    if ($chosen) {
        $wallpaper = Join-Path $ThemeDir "backgrounds\$chosen"
        if (-not ('Winarchy.Native.Wallpaper' -as [type])) {
            Add-Type -Namespace Winarchy.Native -Name Wallpaper -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Auto, SetLastError = true)]
public static extern int SystemParametersInfo(int uAction, int uParam, string lpvParam, int fuWinIni);
'@
        }
        if ([Winarchy.Native.Wallpaper]::SystemParametersInfo(20, 0, $wallpaper, 3)) { Write-WinarchyLog "wallpaper $wallpaper" }
        else { Write-WinarchyWarn "Wallpaper not applied (error $([Runtime.InteropServices.Marshal]::GetLastWin32Error())): $wallpaper" }
        return
    }
    Write-WinarchyLog "wallpaper unchanged: no background for $(Split-Path $ThemeDir -Leaf)"
}

function Set-WinarchyLockScreen {
    <# Fija la imagen de lock/login vía WinRT (per-user, sin admin). Best-effort: warning si falla. #>
    param([Parameter(Mandatory)][string]$ImagePath)
    $script = @'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
$null = [Windows.System.UserProfile.LockScreen, Windows.System.UserProfile, ContentType = WindowsRuntime]
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
$read = $asTask.MakeGenericMethod([Windows.Storage.StorageFile]).Invoke($null, @([Windows.Storage.StorageFile]::GetFileFromPathAsync($env:WINARCHY_LOCK_IMAGE)))
if (-not $read.Wait(20000)) { throw 'Windows did not open the image in 20 s' }
$file = $read.Result
$asAction = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' })[0]
if (-not $asAction.Invoke($null, @([Windows.System.UserProfile.LockScreen]::SetImageFileAsync($file))).Wait(20000)) { throw 'Windows did not set the lock screen in 20 s' }
'@
    $env:WINARCHY_LOCK_IMAGE = $ImagePath
    $out = & powershell.exe -NoProfile -NonInteractive -Command $script 2>&1
    Remove-Item Env:WINARCHY_LOCK_IMAGE
    if ($LASTEXITCODE -ne 0) { Write-WinarchyWarn "Lock screen image not applied: $($out | Select-Object -First 1)"; return }
    Disable-WinarchyLockSpotlight
}

function Disable-WinarchyLockSpotlight {
    <# LogonUI guarda su propia marca de Spotlight; si queda encendida ignora la imagen fijada. #>
    param([string]$Key = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\LogonUI\Creative\$([Security.Principal.WindowsIdentity]::GetCurrent().User.Value)")
    try {
        $flags = Get-ItemProperty -LiteralPath $Key -ErrorAction SilentlyContinue
        if ($flags -and $flags.PSObject.Properties['RotatingLockScreenEnabled'] -and $flags.RotatingLockScreenEnabled) {
            $null = Backup-WinarchyRegistryKey -Key ($Key -replace '^HKLM:', 'HKLM') -Label 'lockscreen'
            $record = Join-Path (Get-WinarchyStateDir) 'lockscreen-spotlight'
            Set-WinarchyFileAtomic -Path $record -Value $Key
            try { Set-ItemProperty -LiteralPath $Key -Name RotatingLockScreenEnabled -Value 0 }
            catch { Remove-Item -LiteralPath $record -Force; throw }
        }
    }
    catch { Write-WinarchyInfo "Windows Spotlight stays on for the lock screen: $($_.Exception.Message)" }
}

function Restore-WinarchyLockSpotlight {
    <# Devuelve la marca de Spotlight solo si fue Winarchy quien la apagó. #>
    $record = Join-Path (Get-WinarchyStateDir) 'lockscreen-spotlight'
    if (-not (Test-Path -LiteralPath $record)) { return }
    $key = (Get-Content -LiteralPath $record -Raw).Trim()
    if (Test-Path -LiteralPath $key) { Set-ItemProperty -LiteralPath $key -Name RotatingLockScreenEnabled -Value 1 }
    Remove-Item -LiteralPath $record -Force
}

function Invoke-WinarchyReload {
    <# Recarga komorebi, YASB, AHK y Flow para reflejar configs nuevas.
       -Light: solo komorebi y la barra (sync de accent: no matar AHK/Flow por un color).
       -KeepRunning: la shell y AHK que ya corren toman el tema, la barra y el dock solos; reiniciarlos deja unos segundos sin barra ni atajos. #>
    param([switch]$Light, [switch]$KeepRunning)
    $root = Get-WinarchyRoot
    $env:KOMOREBI_CONFIG_HOME = Join-Path $root 'config\komorebi'
    $env:YASB_CONFIG_HOME = Join-Path $root 'config\yasb'
    if (-not (Test-WinarchyProcess 'komorebi')) {
        Start-WinarchyKomorebi
        Start-Sleep -Seconds 4
        Restore-WinarchyFloatingApps -ConfigPath (Join-Path $env:KOMOREBI_CONFIG_HOME 'komorebi.json')
    }
    # -Light corre solo (sync de accent, cambio de barra): ahí nunca se reinicia komorebi
    elseif ($Light -or -not (Repair-WinarchyKomorebiMonitors)) {
        Invoke-WinarchyKomorebiStaticReload -ConfigPath (Join-Path $env:KOMOREBI_CONFIG_HOME 'komorebi.json')
    }
    # YASB: reinicio limpio (kill + start) en vez de `yasbc reload`. El hot-reload de
    # YASB re-suscribe su widget de komorebi al named pipe pero deja viva la suscripción
    # anterior; con >1 reactor vivo las barras pelean el foco y mandan FocusWorkspaceNumber(0),
    # que te tira al workspace 1 al minimizar/maximizar o abrir un juego. Un kill+start deja
    # un único suscriptor y elimina la pelea. (Investigación 2026-06-28; ver también
    # watch_config/watch_stylesheet apagados en config/yasb/config.yaml.)
    if ((Get-WinarchyActiveBar) -eq 'yasb') {
        if (Test-WinarchyProcess 'yasb') {
            Stop-Process -Name 'yasb' -Force -ErrorAction SilentlyContinue
            Start-Sleep -Milliseconds 300
        }
        if (Get-Command yasbc -ErrorAction SilentlyContinue) { Start-Process 'yasbc' -ArgumentList 'start' -WindowStyle Hidden }
        else {
            $yasbExe = Get-Command yasb -ErrorAction SilentlyContinue
            if ($yasbExe) { Start-Process $yasbExe.Source }
        }
    }
    if ((Get-WinarchyActiveBar) -eq 'native') {
        Stop-Process -Name 'yasb' -Force -ErrorAction SilentlyContinue
        if (-not $KeepRunning -or -not (Get-WinarchyShellProcess)) {
            $shellRelaunchAllowed = if ($Light) { -not (Test-WinarchyShellRelaunchInhibited) } else { Clear-WinarchyShellRelaunchInhibit }
            if (-not (Stop-WinarchyShell -Restart)) { throw 'The shell could not reload; Winarchy reload stopped.' }
            $sessionShell = Test-WinarchySessionShellMarker
            $shellArgs = Get-WinarchyShellArguments
            $shellExe = Get-WinarchyShellExe
            if (-not $sessionShell -and $shellExe -and $shellRelaunchAllowed) { Start-Process $shellExe -ArgumentList $shellArgs -WindowStyle Hidden }
        }
    }
    else {
        if (-not (Stop-WinarchyShell -Restart)) { throw 'The shell could not reload; Winarchy reload stopped.' }
        if (Test-WinarchyTaskbarHidden) { Restore-WinarchyNativeTaskbar }
    }
    if ($Light) { return }
    Start-WinarchyWindowSlots
    $ahk = Join-Path (Get-WinarchyRoot) 'config\ahk\winarchy.ahk'
    $ahkExe = Get-WinarchyAhkExe
    if ($ahkExe -and -not ($KeepRunning -and (Test-WinarchyAhk))) {
        Remove-Item Env:CLAUDE_CODE_CHILD_SESSION, Env:CLAUDECODE -ErrorAction SilentlyContinue
        Start-Process $ahkExe -ArgumentList "/restart `"$ahk`""
    }
    if (Test-WinarchyProcess 'Flow.Launcher') {
        Stop-Process -Name 'Flow.Launcher' -Force -ErrorAction SilentlyContinue
        Start-WinarchyFlow
    }
}

function Set-WinarchyTheme {
    <#
      Aplica un theme de punta a punta: validación → staging → snapshot → apply
      atómico → superficies externas → recarga. Si algo falla, rollback completo.
    #>
    param(
        [Parameter(Mandatory)][string]$Name,
        [switch]$StageOnly,
        # sync de accent dinámico: sin snapshot timestampeado, sin registry/wallpaper,
        # recarga solo komorebi+YASB (ver Update-WinarchyAccent)
        [switch]$LightRefresh,
        # la shell y AHK que ya corren no se reinician (ver Invoke-WinarchyReload)
        [switch]$KeepRunning
    )
    $root = Get-WinarchyRoot
    $themeDir = Join-Path (Get-WinarchyThemesDir) $Name
    $themeToml = Join-Path $themeDir 'theme.toml'
    if (-not (Test-Path $themeToml)) {
        $available = (Get-WinarchyThemes) -join ', '
        throw "Theme '$Name' does not exist. Available: $available"
    }

    # 1. Validación — falla ANTES de modificar nada
    $theme = Expand-WinarchyThemePalette -Theme (Import-WinarchyToml -Path $themeToml)
    $missing = @(Test-WinarchyThemeData -Theme $theme)
    if ($missing.Count -gt 0) {
        throw "Invalid theme.toml for '$Name'. Missing keys: $($missing -join ', ')"
    }

    # 1b. Theme dinámico: el accent vivo de Windows pisa el placeholder de la paleta
    $dynamicAccent = $theme.ContainsKey('dynamic_accent') -and $theme['dynamic_accent']
    if ($LightRefresh -and -not $dynamicAccent) {
        throw "-LightRefresh only applies to dynamic themes and '$Name' is not one."
    }
    $liveAccent = $null
    if ($dynamicAccent) {
        $liveAccent = Set-WinarchyThemeLiveAccent -Theme $theme
        if (-not $liveAccent) { Write-WinarchyWarn 'Windows accent unreadable; using the theme base palette.' }
    }

    # 2. Render a staging
    $staging = Join-Path (Get-WinarchyStateDir) 'staging'
    if (Test-Path $staging) { Remove-Item $staging -Recurse -Force }
    New-Item -ItemType Directory -Path $staging -Force | Out-Null

    $ctx = Build-WinarchyThemeContext -Theme $theme -ThemeDir $themeDir
    $targets = Get-WinarchyRenderTargets
    foreach ($t in $targets) {
        $tpl = Join-Path $root "templates\$($t.Template)"
        $rendered = Invoke-WinarchyTemplate -TemplatePath $tpl -Context $ctx
        # Las preferencias de ubicación van dentro del config: por runtime no sobreviven al reload.
        if ($t.Template -eq 'komorebi.json.tpl') {
            $rendered = Add-WinarchyAppRulesToKomorebiJson -Json $rendered
            $rendered = Add-WinarchyWindowRulesToKomorebiJson -Json $rendered
            if (-not $rendered) { continue }
        }
        $stagedFile = Join-Path $staging ([IO.Path]::GetRelativePath($root, $t.Output))
        New-Item -ItemType Directory -Path (Split-Path $stagedFile -Parent) -Force | Out-Null
        Set-Content -Path $stagedFile -Value $rendered -Encoding UTF8 -NoNewline
        switch ($t.Validate) {
            'json' { Get-Content $stagedFile -Raw | ConvertFrom-Json | Out-Null }
            'xml'  { [xml](Get-Content $stagedFile -Raw) | Out-Null }
            'lua'  { Assert-WinarchyWeztermConfig -Path $stagedFile }
        }
        $t['Staged'] = $stagedFile
    }
    if ($StageOnly) {
        Write-WinarchyOk "Theme '$Name' validated and rendered to staging: $staging"
        return
    }

    # 3. Snapshot para rollback (archivos generados + settings externos + registry)
    $terminalSettings = Get-WinarchyTerminalSettingsPath
    $flowSettings = "$env:APPDATA\FlowLauncher\Settings\Settings.json"
    $snapshotPaths = @($targets.Output | Where-Object { $_ -and (Test-Path $_) })
    if ($LightRefresh) {
        # respaldo fijo y pisable: la rotación de wallpapers no debe engordar backups\
        $snapshot = Join-Path (Get-WinarchyStateDir) 'accent-prev'
        if (Test-Path $snapshot) { Remove-Item $snapshot -Recurse -Force }
        New-Item -ItemType Directory -Path $snapshot -Force | Out-Null
        foreach ($p in $snapshotPaths) {
            $relative = [IO.Path]::GetRelativePath($root, $p)
            $target = Join-Path $snapshot $relative
            New-Item -ItemType Directory -Path (Split-Path $target -Parent) -Force | Out-Null
            Copy-Item $p $target -Force
        }
    }
    else {
        $snapshot = New-WinarchySnapshot -Path $snapshotPaths -Label "theme-rollback" -RelativeRoot $root
    }
    # Settings externos: subruta relativa por superficie/adapter para que los homónimos
    # no se pisen dentro del snapshot (en NTFS case-insensitive, Settings.json de Flow
    # pisa a settings.json de Terminal si se aplanan por leaf name)
    $adapterBackups = @()
    if ($terminalSettings) { $adapterBackups += , @{ Path = $terminalSettings; Rel = 'terminal\settings.json' } }
    $adapterBackups += , @{ Path = $flowSettings; Rel = 'flow\Settings.json' }
    if (-not $LightRefresh) { $adapterBackups += Get-WinarchyAdapterBackupTargets }
    foreach ($b in $adapterBackups) {
        if (Test-Path $b.Path) {
            $dest = Join-Path $snapshot $b.Rel
            New-Item -ItemType Directory -Path (Split-Path $dest -Parent) -Force | Out-Null
            Copy-Item $b.Path $dest -Force
        }
    }
    $personalize = 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize'
    $personalizeBackup = Get-ItemProperty -Path $personalize -ErrorAction SilentlyContinue
    $prevLight = $personalizeBackup.PSObject.Properties['AppsUseLightTheme']?.Value
    $prevPrevalence = $personalizeBackup.PSObject.Properties['ColorPrevalence']?.Value
    $currentFile = Join-Path (Get-WinarchyStateDir) 'current-theme'
    $marker = Join-Path (Get-WinarchyStateDir) 'dynamic-accent'
    $prevCurrent = if (Test-Path $currentFile) { Get-Content $currentFile -Raw -Encoding UTF8 }
    $prevMarker = if (Test-Path $marker) { Get-Content $marker -Raw -Encoding UTF8 }

    try {
        # 4. Apply atómico de los generados (move desde staging)
        foreach ($t in $targets) {
            if (-not $t['Staged']) { continue }
            $destDir = Split-Path $t.Output -Parent
            if (-not (Test-Path $destDir)) { New-Item -ItemType Directory -Path $destDir -Force | Out-Null }
            Move-Item -Path $t.Staged -Destination $t.Output -Force
        }
        Write-WinarchyPlacementIndex

        # 5. Superficies externas
        Merge-WinarchyTerminalScheme -SchemeJsonPath (Join-Path $root 'config\terminal\winarchy-scheme.json') `
            -FontFamily $ctx['bar.font_family'] -TabBackground $theme['colors']['background'] -Mode $theme['mode'] | Out-Null
        Set-WinarchyFlowTheme -XamlPath (Join-Path $root 'config\flow\Winarchy.xaml') -FontFamily $ctx['bar.font_family']
        $btopThemes = "$env:USERPROFILE\.config\btop\themes"
        if (Test-Path (Split-Path $btopThemes -Parent)) {
            if (-not (Test-Path $btopThemes)) { New-Item -ItemType Directory -Path $btopThemes -Force | Out-Null }
            Copy-Item (Join-Path $root 'config\btop\winarchy.theme') (Join-Path $btopThemes 'winarchy.theme') -Force
        }
        if (-not $LightRefresh -and -not $dynamicAccent) { Set-WinarchyWallpaper -ThemeDir $themeDir }

        # 6. Persistencia + recarga de servicios
        Set-Content -Path $currentFile -Value $Name -Encoding UTF8 -NoNewline
        # recién acá: un `mode save` anterior a esta línea todavía rinde el tema viejo, y por fecha ganaría en el próximo arranque
        $targets | Where-Object { $_['Staged'] -and $_.Output -like '*\komorebi.json' } | ForEach-Object {
            Remove-Item (Join-Path (Split-Path $_.Output) 'komorebi.next.json') -Force -ErrorAction SilentlyContinue
        }
        # marker del watcher AccentWatch (AHK): existe = theme dinámico activo + hex aplicado
        if ($dynamicAccent -and $liveAccent) {
            # sin komorebi.json publicado el accent queda pendiente y AccentWatch lo reintenta
            $applied = if ($targets | Where-Object { -not $_['Staged'] }) { 'pending' } else { $liveAccent }
            Set-Content -Path $marker -Value $applied -Encoding UTF8 -NoNewline
        }
        elseif (-not $dynamicAccent -and (Test-Path $marker)) { Remove-Item $marker -Force }
        Invoke-WinarchyReload -Light:$LightRefresh -KeepRunning:($KeepRunning -or $LightRefresh)

        # Lo lento (Windows, editores, pantalla de bloqueo) va después: la barra y los bordes no lo esperan.
        if (-not $LightRefresh) {
            Set-WinarchyWindowsAppearance -Mode $theme['mode'] -AccentHex $theme['colors']['accent'] -SkipAccent:$dynamicAccent
            Sync-WinarchyJetBrains -ThemeDir $themeDir
            Sync-WinarchyVSCode -ThemeDir $themeDir
            Sync-WinarchyObsidian -CssPath (Join-Path $root 'config\obsidian\winarchy-theme.css')
            Sync-WinarchyClaudeCode -Mode $theme['mode']
        }
        if (-not $LightRefresh -or $dynamicAccent) {
            Update-WinarchyLockScreen -ThemeDir $themeDir -Colors $theme['colors'] -Dynamic:$dynamicAccent
        }

        if ($LightRefresh) { Write-WinarchyOk "Accent synced: $($theme['colors']['accent'])." }
        else { Write-WinarchyOk "Theme '$($theme['name'])' applied across all surfaces." }
    }
    catch {
        Write-WinarchyErr "Failed to apply theme: $($_.Exception.Message) — starting rollback."
        foreach ($t in $targets) {
            if (-not $t['Staged']) { continue }
            $relative = [IO.Path]::GetRelativePath($root, $t.Output)
            $bak = Join-Path $snapshot $relative
            if (Test-Path $bak) { Copy-Item $bak $t.Output -Force }
        }
        foreach ($b in $adapterBackups) {
            $bak = Join-Path $snapshot $b.Rel
            if (Test-Path $bak) { Copy-Item $bak $b.Path -Force }
        }
        if (-not $LightRefresh -and $null -ne $prevLight) {
            Set-ItemProperty -Path $personalize -Name 'AppsUseLightTheme' -Value $prevLight -Type DWord
            Set-ItemProperty -Path $personalize -Name 'SystemUsesLightTheme' -Value $prevLight -Type DWord
        }
        if (-not $LightRefresh -and $null -ne $prevPrevalence) {
            Set-ItemProperty -Path $personalize -Name 'ColorPrevalence' -Value $prevPrevalence -Type DWord
            Set-ItemProperty -Path 'HKCU:\SOFTWARE\Microsoft\Windows\DWM' -Name 'ColorPrevalence' -Value $prevPrevalence -Type DWord
        }
        if ($null -ne $prevCurrent) { Set-Content -Path $currentFile -Value $prevCurrent -Encoding UTF8 -NoNewline }
        if ($null -ne $prevMarker) { Set-Content -Path $marker -Value $prevMarker -Encoding UTF8 -NoNewline }
        elseif (Test-Path $marker) { Remove-Item $marker -Force }
        try { Invoke-WinarchyReload -Light:$LightRefresh -KeepRunning:($KeepRunning -or $LightRefresh) }
        catch { Write-WinarchyErr "Reload after rollback also failed: $($_.Exception.Message)" }
        throw "Theme '$Name' NOT applied; previous state restored (snapshot: $snapshot)."
    }
}

function Set-WinarchyNextTheme {
    <# Cicla alfabéticamente al siguiente theme instalado. #>
    $themes = @(Get-WinarchyThemes)
    if ($themes.Count -eq 0) { throw 'No themes installed.' }
    $current = Get-WinarchyCurrentTheme
    $idx = [array]::IndexOf($themes, $current)
    $next = $themes[(($idx + 1) % $themes.Count)]
    Set-WinarchyTheme -Name $next -KeepRunning
}

function Test-WinarchyDynamicTheme {
    <# ¿El theme dado (default: el activo) tiene dynamic_accent = true? #>
    param([string]$Name)
    if (-not $Name) { $Name = Get-WinarchyCurrentTheme }
    if (-not $Name) { return $false }
    $toml = Join-Path (Join-Path (Get-WinarchyThemesDir) $Name) 'theme.toml'
    if (-not (Test-Path $toml)) { return $false }
    $theme = Import-WinarchyToml -Path $toml
    [bool]($theme.ContainsKey('dynamic_accent') -and $theme['dynamic_accent'])
}

function Update-WinarchyAccent {
    <# Sync del accent dinámico (lo dispara AccentWatch desde AHK al cambiar el wallpaper).
       No-op si el theme activo no es dinámico o el accent no cambió. #>
    param([switch]$Force)
    $marker = Join-Path (Get-WinarchyStateDir) 'dynamic-accent'
    $current = Get-WinarchyCurrentTheme
    if (-not (Test-WinarchyDynamicTheme -Name $current)) {
        # marker huérfano (theme estático aplicado por fuera): limpiarlo apaga el watcher
        if (Test-Path $marker) { Remove-Item $marker -Force }
        Write-WinarchyInfo 'Active theme is not dynamic; nothing to sync.'
        return
    }
    $live = Get-WinarchyWindowsAccent
    if (-not $live) {
        Write-WinarchyWarn 'Windows accent unreadable; sync skipped.'
        return
    }
    $applied = if (Test-Path $marker) { (Get-Content $marker -Raw).Trim() } else { $null }
    if (-not $Force -and $live -eq $applied) {
        Write-WinarchyOk "Accent unchanged ($live)."
        return
    }
    Set-WinarchyTheme -Name $current -LightRefresh
}

function Get-WinarchyAccentStatus {
    <# Accent vivo vs aplicado y estado del modo dinámico. #>
    $current = Get-WinarchyCurrentTheme
    $live = Get-WinarchyWindowsAccent
    $marker = Join-Path (Get-WinarchyStateDir) 'dynamic-accent'
    $applied = if (Test-Path $marker) { (Get-Content $marker -Raw).Trim() } else { $null }
    $dynamic = Test-WinarchyDynamicTheme -Name $current
    Write-Host "  Active theme:    $(if ($current) { $current } else { '(none)' })$(if ($dynamic) { ' [dynamic]' })"
    Write-Host "  System accent:   $(if ($live) { $live } else { '(unreadable)' })"
    Write-Host "  Applied accent:  $(if ($applied) { $applied } else { '(n/a — watcher inactive)' })"
    if ($dynamic -and $live -and $applied -and $live -ne $applied) {
        Write-WinarchyInfo "Out of sync: run 'winarchy accent sync'."
    }
}
