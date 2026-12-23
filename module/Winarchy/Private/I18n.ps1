function Get-WinarchyLanguageSetting {
    $path = Join-Path (Get-WinarchyStateDir) 'lang'
    $saved = if (Test-Path -LiteralPath $path) { ([IO.File]::ReadAllText($path)).Trim() } else { '' }
    if ($saved -cin 'es', 'en') { $saved } else { 'auto' }
}

function Get-WinarchyUiLanguage {
    param([string]$Language)

    if (-not $Language) {
        $saved = Get-WinarchyLanguageSetting
        $Language = if ($env:WINARCHY_LANG) { $env:WINARCHY_LANG } elseif ($saved -ne 'auto') { $saved } else { (Get-UICulture).Name }
    }
    if ($Language -match '^es(?:[-_]|$)') { 'es' } else { 'en' }
}

function Set-WinarchyLanguage {
    <# Único que escribe state/lang. La shell y AHK lo releen solos; Files, al abrirse. #>
    param([Parameter(Mandatory)][ValidateSet('auto', 'es', 'en')][string]$Language)
    $path = Join-Path (Get-WinarchyStateDir) 'lang'
    $before = Get-WinarchyUiLanguage
    if ($Language -eq 'auto') { Remove-Item -LiteralPath $path -Force -ErrorAction Ignore }
    else { Set-WinarchyFileAtomic -Path $path -Value $Language }
    if ($env:WINARCHY_LANG) { Write-WinarchyWarn "The WINARCHY_LANG environment variable ($env:WINARCHY_LANG) wins over this setting; remove it to use this one." }
    Sync-WinarchyPalette
    if ((Get-WinarchyUiLanguage) -ne $before) { Update-WinarchyAssistantLanguage }
}

# Los avisos que el CLI manda a la isla; la terminal queda en inglés. `*` es lo variable, `$1`, `$2`… en el mismo orden.
$script:WinarchyNoticesEs = [ordered]@{
    'komorebi keeps ignoring removed rules until it restarts (details: winarchy logs).' = 'komorebi sigue ignorando las reglas quitadas hasta que se reinicie (detalle: winarchy logs).'
    'No [[*]] * = "*" in rules.toml.' = 'No hay [[$1]] $2 = "$3" en rules.toml.'
    'Could not write the placement index: *' = 'No se pudo escribir el índice de ubicaciones: $1'
    'Could not fetch ASC: *' = 'No se pudieron descargar las reglas de la comunidad: $1'
    'The assistant was updated and stopped. Start it from a non-admin terminal: winarchy assistant on' = 'El asistente se actualizó y quedó detenido. Inicialo desde una terminal sin administrador: winarchy assistant on'
    'Could not update the assistant (*). Retry later with: winarchy assistant on' = 'No se pudo actualizar el asistente ($1). Reintentá con: winarchy assistant on'
    'The assistant keeps its previous language (*). Retry with: winarchy assistant on' = 'El asistente sigue en el idioma anterior ($1). Reintentá con: winarchy assistant on'
    'No preview for ''*'': *' = 'Sin vista previa de «$1»: $2'
    'Theme ''*'' ships no backgrounds.' = 'El tema «$1» no incluye fondos.'
    'No theme applied yet.' = 'Todavía no hay un tema aplicado.'
    'The dock needs the native shell: run `winarchy bar use native`.' = 'El dock necesita la shell nativa: ejecutá winarchy bar use native.'
    '''*'' is not on PATH; install it to launch it.' = '«$1» no está instalado o no está en el PATH.'
    'No coding agent found on PATH. `winarchy agent list` shows the known ones.' = 'No hay ningún agente de código en el PATH. Los conocidos: winarchy agent list'
    'Game mode NOT enabled: the foreground window (''*'') is not in games.toml. Enable game mode with the game focused, or register it with `winarchy game-mode add *`.' = 'El modo juego no se activó: «$1» no está registrado como juego. Activalo con el juego al frente, o registralo con: winarchy game-mode add $2'
    'No active theme yet; the rules will apply with the first `winarchy theme set`.' = 'Todavía no hay un tema activo; las reglas se aplican con el primero.'
    'PowerToys.exe not found to restart it; restart PowerToys yourself to apply the exclusions.' = 'No se encontró PowerToys para reiniciarlo; reinicialo vos para aplicar las exclusiones.'
    'Could not update Quick Accent exclusions: *' = 'No se pudieron actualizar las exclusiones de Quick Accent: $1'
    '''*'' comes from the Winarchy catalog (games.toml), so it stays registered.' = '«$1» viene del catálogo de Winarchy, así que sigue registrado.'
    '''*'' was not registered.' = '«$1» no estaba registrado.'
    'The WINARCHY_LANG environment variable (*) wins over this setting; remove it to use this one.' = 'La variable de entorno WINARCHY_LANG ($1) le gana a este ajuste; quitala para usarlo.'
    'Lock screen image not generated: *' = 'No se generó la imagen de bloqueo: $1'
    'komorebi lost track of a monitor; not restarting it while game mode is on. Run: winarchy reload' = 'komorebi perdió un monitor; no se reinicia con el modo juego activado. Ejecutá: winarchy reload'
    'The taskman window could not be released: *' = 'No se pudo soltar la ventana de tareas: $1'
    'Another shell lifecycle operation is running; retry later.' = 'Ya hay otra operación sobre la shell en curso; reintentá después.'
    'Explorer could not be restored; Winarchy services are still running.' = 'No se pudo volver a Explorer; los servicios de Winarchy siguen activos.'
    'A Winarchy shell is still running after Explorer was restored.' = 'Quedó una shell de Winarchy corriendo después de volver a Explorer.'
    'The session shell could not reload its theme; leaving it running.' = 'La shell no pudo recargar el tema; sigue corriendo con el anterior.'
    'Explorer could not be restored; Winarchy is still running.' = 'No se pudo volver a Explorer; Winarchy sigue activo.'
    'The session shell could not be stopped after Explorer was restored.' = 'No se pudo cerrar la shell después de volver a Explorer.'
    'The Winarchy shell is still running after it was stopped.' = 'La shell de Winarchy sigue corriendo después de cerrarla.'
    'Could not install the native shell (*). Retry later with: winarchy bar use native' = 'No se pudo instalar la shell nativa ($1). Reintentá con: winarchy bar use native'
    'Could not update the native shell (*); using the installed one.' = 'No se pudo actualizar la shell nativa ($1); se usa la instalada.'
    'Windows Terminal settings.json not found; scheme not applied.' = 'No se encontró la configuración de Windows Terminal; no se aplicaron sus colores.'
    'Windows Terminal profiles use the legacy list format; the Winarchy color scheme was added but not set as default.' = 'Los perfiles de Windows Terminal usan el formato viejo; los colores se agregaron, pero no como predeterminados.'
    'Flow Launcher not found; Flow theme not applied.' = 'No se encontró Flow Launcher; no se aplicó su tema.'
    'Theme''s jetbrains.icls does not parse as XML; JetBrains skipped.' = 'El archivo jetbrains.icls del tema no es válido; se omitió JetBrains.'
    'colors.scheme.xml of * does not parse; global scheme not pointed.' = 'El archivo colors.scheme.xml de $1 no es válido; no se cambió su esquema.'
    'Theme''s vscode.json does not parse; VS Code skipped.' = 'El archivo vscode.json del tema no es válido; se omitió VS Code.'
    'Theme''s vscode.json declares an extension that is not publisher.name; not installed.' = 'El archivo vscode.json del tema pide una extensión con nombre inválido; no se instaló.'
    'Extension * not installed in *; the theme will resolve once it shows up.' = 'La extensión $1 no está en $2; el tema se aplica cuando la instales.'
    '* settings not updatable (*); colorTheme not applied there.' = 'No se pudo cambiar la configuración de $1 ($2); no se aplicó el tema ahí.'
    'Claude Code settings not updatable (*); theme not applied there.' = 'No se pudo cambiar la configuración de Claude Code ($1); no se aplicó el tema ahí.'
    'Obsidian vault not writable, skipped: *' = 'No se puede escribir en la bóveda de Obsidian; se omitió: $1'
    'Accent not applied: *' = 'No se aplicó el color de énfasis: $1'
    'Shell accent cache not refreshed: *' = 'No se actualizó el color de énfasis de la shell: $1'
    'Wallpaper not applied (error *): *' = 'No se aplicó el fondo (error $1): $2'
    'Lock screen image not applied: *' = 'No se aplicó la imagen de bloqueo: $1'
    'Windows accent unreadable; using the theme base palette.' = 'No se pudo leer el color de énfasis de Windows; se usa el del tema.'
    'Failed to apply theme: * — starting rollback.' = 'No se pudo aplicar el tema: $1. Se vuelve al anterior.'
    'Reload after rollback also failed: *' = 'También falló la recarga después de volver al anterior: $1'
    'Windows accent unreadable; sync skipped.' = 'No se pudo leer el color de énfasis de Windows; no se sincronizó.'
    'komorebi.exe not found; tiling not started.' = 'No se encontró komorebi; el mosaico no arrancó.'
    'Skipping unreadable *: *' = 'No se pudo leer $1: $2'
    'komorebi.json not rewritten (winarchy theme set applies it later): *' = 'No se reescribió komorebi.json; se aplica con el próximo cambio de tema: $1'
    'komorebi config not reloaded: *' = 'komorebi no recargó su configuración: $1'
    '''*'' is not a managed window right now.' = 'komorebi no gestiona «$1» en este momento.'
    '''*'' is not a tiled window right now; its place was not saved.' = '«$1» no está en mosaico en este momento; no se guardó su lugar.'
    'No managed windows to capture.' = 'No hay ventanas gestionadas para guardar.'
    'komorebi is not running; preferences not applied.' = 'komorebi no está corriendo; no se aplicaron las preferencias.'
    '''*'': monitor ''*'' not connected; rule skipped.' = '«$1»: el monitor «$2» no está conectado; se omitió la regla.'
    '''*'' has no saved preference.' = '«$1» no tiene un lugar guardado.'
    'komorebi is not running; nothing to order.' = 'komorebi no está corriendo; no hay nada que ordenar.'
    'The shell could not reload; Winarchy reload stopped.' = 'La shell no pudo recargarse; se detuvo la recarga de Winarchy.'
    'Theme ''*'' does not exist. Available: *' = 'El tema «$1» no existe. Disponibles: $2'
    'Invalid theme.toml for ''*''. Missing keys: *' = 'El theme.toml de «$1» no es válido. Faltan: $2'
    'Theme ''*'' NOT applied; previous state restored (snapshot: *).' = 'No se aplicó el tema «$1»; se volvió al estado anterior (copia: $2).'
    'No themes installed.' = 'No hay temas instalados.'
    'No theme applied yet; run `winarchy theme set <name>` first.' = 'Todavía no hay un tema aplicado; elegí uno primero.'
    'Theme ''*'' has no background ''*''. Available: *' = 'El tema «$1» no tiene el fondo «$2». Disponibles: $3'
    'komorebi is not running; there is no live state to read.' = 'komorebi no está corriendo; no hay estado para leer.'
    'komorebic state returned nothing after 3 attempts.' = 'komorebi no contestó después de 3 intentos.'
    'komorebi.json not generated yet. Run: winarchy theme set <name>' = 'Todavía no se generó komorebi.json. Elegí un tema primero.'
}

function Get-WinarchyNoticeText {
    param([string]$Message)
    if ((Get-WinarchyUiLanguage) -ne 'es') { return $Message }
    foreach ($entry in $script:WinarchyNoticesEs.GetEnumerator()) {
        $pattern = '(?s)^' + [regex]::Escape($entry.Key).Replace('\*', '(.*?)') + '$'
        if ($Message -cmatch $pattern) { return [regex]::Replace($Message, $pattern, $entry.Value) }
    }
    $Message
}
