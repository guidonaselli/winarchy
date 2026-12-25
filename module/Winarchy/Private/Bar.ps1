# Bar.ps1 — geometría de la barra que el usuario decide, no el theme

function Get-WinarchyBarPositionPath { Join-Path (Get-WinarchyStateDir) 'bar-position' }

function Get-WinarchyBarPosition {
    $path = Get-WinarchyBarPositionPath
    if (Test-Path $path) {
        $value = (Get-Content $path -Raw).Trim()
        if ($value -in @('top', 'bottom')) { return $value }
    }
    'top'
}

function Get-WinarchyBarTransparentPath { Join-Path (Get-WinarchyStateDir) 'bar-transparent' }

function Test-WinarchyBarTransparent { Test-Path (Get-WinarchyBarTransparentPath) }

function Get-WinarchyBarBackground {
    param([Parameter(Mandatory)][string]$Hex)
    if (-not (Test-WinarchyBarTransparent)) { return $Hex }
    $h = $Hex.TrimStart('#')
    $parts = 0, 2, 4 | ForEach-Object { [Convert]::ToInt32($h.Substring($_, 2), 16) }
    "rgba($($parts -join ', '), 0.72)"
}

function Set-WinarchyBarTransparent {
    param([Parameter(Mandatory)][ValidateSet('on', 'off', 'toggle')][string]$Mode)
    $path = Get-WinarchyBarTransparentPath
    $wanted = switch ($Mode) {
        'on' { $true }
        'off' { $false }
        'toggle' { -not (Test-WinarchyBarTransparent) }
    }
    if ($wanted) { Set-Content -Path $path -Value '' -NoNewline }
    elseif (Test-Path $path) { Remove-Item $path -Force }

    $theme = Get-WinarchyCurrentTheme
    if ($theme) { Set-WinarchyTheme -Name $theme -KeepRunning }
    else { Write-WinarchyOk "Bar transparency: $(if ($wanted) { 'on' } else { 'off' })" }
}

function Set-WinarchyBarPosition {
    param([Parameter(Mandatory)][ValidateSet('top', 'bottom')][string]$Position)
    Set-Content -Path (Get-WinarchyBarPositionPath) -Value $Position -Encoding UTF8 -NoNewline
    $theme = Get-WinarchyCurrentTheme
    if ($theme) { Set-WinarchyTheme -Name $theme -KeepRunning }
    else { Write-WinarchyOk "Bar position: $Position (applies on the next `winarchy theme set`)." }
}

function Get-WinarchyBarDockPath { Join-Path (Get-WinarchyStateDir) 'bar-dock' }

function Test-WinarchyBarDock {
    <# El dock es de la shell nativa: con YASB no hay dock aunque el interruptor esté prendido. #>
    (Get-WinarchyActiveBar) -eq 'native' -and (Test-Path (Get-WinarchyBarDockPath))
}

function Get-WinarchyDockMode {
    <# off | reserve (komorebi deja libre el área del dock) | float (flota sobre las ventanas, sin reservar) | hide (como float, y se esconde hasta llevar el mouse al borde) | auto (como hide salvo en un workspace floating, donde se ve). #>
    if (-not (Test-WinarchyBarDock)) { return 'off' }
    $raw = Get-Content (Get-WinarchyBarDockPath) -Raw -ErrorAction SilentlyContinue
    if ($raw -match 'auto') { 'auto' } elseif ($raw -match 'hide') { 'hide' } elseif ($raw -match 'float') { 'float' } else { 'reserve' }
}

function Get-WinarchyClusterMonitorPath { Join-Path (Get-WinarchyStateDir) 'bar-cluster' }

function Get-WinarchyClusterMonitor {
    <# Dock que lleva el cluster del sistema: primary (monitor con origen 0,0), off o la posicion 1-based entre los docks. #>
    $raw = (Get-Content (Get-WinarchyClusterMonitorPath) -Raw -ErrorAction SilentlyContinue)
    if ($raw -and $raw.Trim() -match '^(primary|off|[1-9]\d*)$') { $Matches[1].ToLower() } else { 'primary' }
}

function Set-WinarchyClusterMonitor {
    param([Parameter(Mandatory)][ValidatePattern('^(primary|off|[1-9]\d*)$')][string]$Value)
    Set-WinarchyFileAtomic -Path (Get-WinarchyClusterMonitorPath) -Value $Value
    $theme = Get-WinarchyCurrentTheme
    if ($theme) { Set-WinarchyTheme -Name $theme -KeepRunning }
    else { Write-WinarchyOk "Cluster: $Value (applies on the next `winarchy theme set`)." }
}

function Get-WinarchyTaskbarHiddenPath { Join-Path (Get-WinarchyStateDir) 'taskbar-hidden' }

function Test-WinarchyTaskbarHidden { Test-Path (Get-WinarchyTaskbarHiddenPath) }

function Get-WinarchyDockWorkAreaOffset {
    <# Lo que komorebi reserva para el dock, en px. Espeja BAR_DIP + MARGIN_DIP (+2 de la franja de la taskbar nativa, solo abajo) de shell/src/dock.rs. En float y hide no reserva nada. #>
    if ((Get-WinarchyDockMode) -in 'float', 'hide', 'auto') { return [pscustomobject]@{ Top = 0; Bottom = if (Test-WinarchyTaskbarHidden) { 0 } else { 2 } } }
    $dockEdge = if ((Get-WinarchyBarPosition) -eq 'top') { 'bottom' } else { 'top' }
    # Por dip y luego suma, como shell/src/dock.rs: redondear el total difiere hasta 1 px.
    $dock = (ConvertTo-WinarchyPx 48) + (ConvertTo-WinarchyPx 6)
    [pscustomobject]@{
        Top    = if ($dockEdge -eq 'top') { $dock } else { 0 }
        # komorebi resta `bottom` al alto: reservar arriba también va acá
        Bottom = if ($dockEdge -eq 'top') { $dock + 2 } else { $dock + (ConvertTo-WinarchyPx 2) }
    }
}

function ConvertTo-WinarchyPx {
    <# DIP a px con el DPI del sistema y el redondeo de `px()` de shell/src/layout.rs (mitad hacia afuera de cero). #>
    param([Parameter(Mandatory)][int]$Dip)
    $dpi = (Get-ItemProperty 'HKCU:\Control Panel\Desktop\WindowMetrics' -ErrorAction SilentlyContinue).AppliedDPI
    if (-not $dpi) { $dpi = 96 }
    [int][math]::Round($Dip * $dpi / 96, [MidpointRounding]::AwayFromZero)
}

function Get-WinarchyIslandPath { Join-Path (Get-WinarchyStateDir) 'island' }

function Get-WinarchyIslandMode {
    <# dynamic (píldora, o línea si hay una ventana debajo; no reserva) | fixed (siempre visible sobre una franja que komorebi deja libre). #>
    $raw = Get-Content (Get-WinarchyIslandPath) -Raw -ErrorAction SilentlyContinue
    if ($raw -and $raw.Trim() -eq 'fixed') { 'fixed' } else { 'dynamic' }
}

function Set-WinarchyIslandMode {
    param([Parameter(Mandatory)][ValidateSet('dynamic', 'fixed')][string]$Mode)
    Set-WinarchyFileAtomic -Path (Get-WinarchyIslandPath) -Value $Mode
    # La shell lee el archivo sola; solo cambia lo que komorebi reserva.
    Update-WinarchyKomorebiRules
    if ((Get-WinarchyActiveBar) -ne 'native') { Write-WinarchyWarn 'The island needs the native shell: run `winarchy bar use native`.' }
    Write-WinarchyOk "Island: $Mode"
}

function Get-WinarchyWorkAreaOffset {
    <# `global_work_area_offset` de komorebi: el dock más la franja de la isla fija (BAR_DIP de shell/src/layout.rs). komorebi suma `top` al origen y resta `bottom` al alto, así que reservar arriba va en los dos. #>
    $offset = if (Test-WinarchyBarDock) { Get-WinarchyDockWorkAreaOffset } else { [pscustomobject]@{ Top = 0; Bottom = 2 } }
    if ((Get-WinarchyIslandMode) -ne 'fixed' -or (Get-WinarchyActiveBar) -ne 'native') { return $offset }
    $island = ConvertTo-WinarchyPx 24
    [pscustomobject]@{
        Top    = $offset.Top + $(if ((Get-WinarchyBarPosition) -eq 'top') { $island } else { 0 })
        Bottom = $offset.Bottom + $island
    }
}

function Set-WinarchyBarDock {
    param([Parameter(Mandatory)][ValidateSet('on', 'float', 'hide', 'auto', 'off')][string]$Mode)
    $path = Get-WinarchyBarDockPath
    if ($Mode -ne 'off') { Set-WinarchyFileAtomic -Path $path -Value $(if ($Mode -in 'float', 'hide', 'auto') { $Mode } else { 'on' }) }
    elseif (Test-Path $path) { Remove-Item $path -Force; if (Test-WinarchyTaskbarHidden) { Restore-WinarchyNativeTaskbar } }
    if ($Mode -ne 'off' -and (Get-WinarchyActiveBar) -ne 'native') { Write-WinarchyWarn 'The dock needs the native shell: run `winarchy bar use native`.' }
    $theme = Get-WinarchyCurrentTheme
    if ($theme) { Set-WinarchyTheme -Name $theme -KeepRunning }
    else { Write-WinarchyOk "Dock: $Mode (applies on the next `winarchy theme set`)." }
}
