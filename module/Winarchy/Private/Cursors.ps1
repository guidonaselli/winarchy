# Puntero Kite (Omarchy, assets/cursors/kite) redibujado con los colores del theme.

$script:WinarchyCursorKey = 'HKCU:\Control Panel\Cursors'

# Rol de Windows -> dibujo de Kite; vacío = el del sistema
$script:WinarchyCursorRoles = [ordered]@{
    Arrow = 'default'; Help = 'help'; AppStarting = 'progress'; Wait = 'wait'; Crosshair = 'crosshair'
    IBeam = 'text'; NWPen = ''; No = 'not-allowed'; SizeNS = 'ns-resize'; SizeWE = 'ew-resize'
    SizeNWSE = 'nwse-resize'; SizeNESW = 'nesw-resize'; SizeAll = 'move'; UpArrow = 'n-resize'
    Hand = 'pointer'; Pin = ''; Person = ''
}

function Get-WinarchyCursorPalette {
    param([Parameter(Mandatory)][hashtable]$Colors)
    $body = $Colors['foreground']; $edge = $Colors['background']; $accent = $Colors['accent']
    # el borde tiene que verse aun sobre una superficie del mismo color que el puntero
    if ((Get-WinarchyContrast $body $edge) -lt 7) {
        if ((Get-WinarchyContrast $body '#000000') -ge (Get-WinarchyContrast $edge '#000000')) { $body = '#ffffff'; $edge = '#101018' }
        else { $body = '#101018'; $edge = '#ffffff' }
    }
    foreach ($step in 1..8) {
        if ((Get-WinarchyContrast $accent $edge) -ge 4.5) { break }
        $accent = Get-WinarchyMixedHex -A $accent -B $body -Weight 0.5
    }
    @{ body = $body; edge = $edge; accent = $accent }
}

function ConvertTo-WinarchyCursorImage {
    <# Un SVG de Kite como .cur en memoria, con todos los tamaños. #>
    param([Parameter(Mandatory)][xml]$Svg, [Parameter(Mandatory)][int[]]$Hotspot)
    $converter = [Windows.Media.BrushConverter]::new()
    $images = foreach ($size in 32, 48, 64, 96) {
        $visual = [Windows.Media.DrawingVisual]::new()
        $dc = $visual.RenderOpen()
        # el dibujo de 24 unidades ocupa 3/4 del lienzo, como el puntero de Windows
        $dc.PushTransform([Windows.Media.ScaleTransform]::new($size / 32, $size / 32))
        foreach ($path in $Svg.DocumentElement.ChildNodes) {
            $paint = $path.GetAttribute('fill')
            $fill = if ($paint -ne 'none') { $converter.ConvertFromString($paint) }
            $pen = $null
            $line = $path.GetAttribute('stroke')
            if ($line -and $line -ne 'none') {
                $width = $path.GetAttribute('stroke-width')
                $pen = [Windows.Media.Pen]::new($converter.ConvertFromString($line), $(if ($width) { [double]$width } else { 1 }))
                $pen.LineJoin = 'Round'; $pen.StartLineCap = 'Round'; $pen.EndLineCap = 'Round'
            }
            $rotated = $path.GetAttribute('transform') -match 'rotate\((\d+) 12 12\)'
            if ($rotated) { $dc.PushTransform([Windows.Media.RotateTransform]::new([double]$Matches[1], 12, 12)) }
            # F1: relleno nonzero, el de SVG
            $dc.DrawGeometry($fill, $pen, [Windows.Media.Geometry]::Parse("F1 $($path.GetAttribute('d'))"))
            if ($rotated) { $dc.Pop() }
        }
        $dc.Close()
        $bitmap = [Windows.Media.Imaging.RenderTargetBitmap]::new($size, $size, 96, 96, [Windows.Media.PixelFormats]::Pbgra32)
        $bitmap.Render($visual)
        $straight = [Windows.Media.Imaging.FormatConvertedBitmap]::new($bitmap, [Windows.Media.PixelFormats]::Bgra32, $null, 0)
        $stride = $size * 4
        $pixels = [byte[]]::new($stride * $size)
        $straight.CopyPixels($pixels, $stride, 0)

        $dib = [IO.MemoryStream]::new()
        $w = [IO.BinaryWriter]::new($dib)
        $w.Write(40); $w.Write($size); $w.Write($size * 2); $w.Write([int16]1); $w.Write([int16]32)
        foreach ($zero in 1..6) { $w.Write(0) }
        for ($row = $size - 1; $row -ge 0; $row--) { $w.Write($pixels, $row * $stride, $stride) }
        $w.Write([byte[]]::new([Math]::Ceiling($size / 32) * 4 * $size))
        @{ Size = $size; Data = $dib.ToArray() }
    }

    $file = [IO.MemoryStream]::new()
    $w = [IO.BinaryWriter]::new($file)
    $w.Write([int16]0); $w.Write([int16]2); $w.Write([int16]$images.Count)
    $offset = 6 + 16 * $images.Count
    foreach ($image in $images) {
        $w.Write([byte]$image.Size); $w.Write([byte]$image.Size); $w.Write([int16]0)
        foreach ($axis in $Hotspot) { $w.Write([int16][Math]::Round($axis * $image.Size / 32)) }
        $w.Write($image.Data.Length); $w.Write($offset)
        $offset += $image.Data.Length
    }
    foreach ($image in $images) { $w.Write($image.Data) }
    , $file.ToArray()
}

function ConvertTo-WinarchyAnimatedCursor {
    param([Parameter(Mandatory)][object[]]$Frames, [Parameter(Mandatory)][int]$DelayMs)
    $list = [IO.MemoryStream]::new()
    $w = [IO.BinaryWriter]::new($list)
    $w.Write([Text.Encoding]::ASCII.GetBytes('fram'))
    foreach ($frame in $Frames) {
        $w.Write([Text.Encoding]::ASCII.GetBytes('icon')); $w.Write($frame.Length); $w.Write([byte[]]$frame)
        if ($frame.Length % 2) { $w.Write([byte]0) }
    }
    $file = [IO.MemoryStream]::new()
    $w = [IO.BinaryWriter]::new($file)
    $w.Write([Text.Encoding]::ASCII.GetBytes('RIFF')); $w.Write(4 + 44 + 8 + [int]$list.Length)
    $w.Write([Text.Encoding]::ASCII.GetBytes('ACONanih')); $w.Write(36)
    foreach ($value in 36, $Frames.Count, $Frames.Count, 0, 0, 0, 0, [int][Math]::Round($DelayMs * 60 / 1000), 1) { $w.Write([int]$value) }
    $w.Write([Text.Encoding]::ASCII.GetBytes('LIST')); $w.Write([int]$list.Length); $w.Write($list.ToArray())
    , $file.ToArray()
}

function Build-WinarchyCursorSet {
    <# Genera (o reusa) los .cur/.ani de una paleta y devuelve la ruta de cada dibujo. #>
    param([Parameter(Mandatory)][hashtable]$Colors, [string]$CacheDir = (Join-Path (Get-WinarchyStateDir) 'cursors'))
    $source = Join-Path (Get-WinarchyRoot) 'assets\cursors\kite'
    $palette = Get-WinarchyCursorPalette -Colors $Colors
    # `nombre = [x, y]` o `[x, y, ms, cuadros]`: el parser TOML propio no lee listas
    $spec = @{}
    foreach ($line in [IO.File]::ReadAllLines((Join-Path $source 'cursors.toml'))) {
        if ($line -match '^([\w-]+)\s*=\s*\[([\d, ]+)\]') { $spec[$Matches[1]] = [int[]]($Matches[2] -split ',') }
    }
    $seed = "$($palette.body)$($palette.edge)$($palette.accent)" + (Get-Item "$source\*", $PSCommandPath | ForEach-Object { "$($_.Length)/$($_.LastWriteTimeUtc.Ticks)" })
    $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($seed))).Substring(0, 12)
    $dir = Join-Path $CacheDir $hash
    $files = @{}
    foreach ($name in $script:WinarchyCursorRoles.Values | Where-Object { $_ }) {
        $extension = if (@($spec[$name]).Count -eq 4) { 'ani' } else { 'cur' }
        $files[$name] = Join-Path $dir "$name.$extension"
    }
    if (-not ($files.Values | Where-Object { -not (Test-Path -LiteralPath $_) })) { return $files }

    Add-Type -AssemblyName PresentationCore, WindowsBase
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
    foreach ($name in $files.Keys) {
        $x, $y, $delay, $count = @($spec[$name])
        $names = if ($count) { 0..($count - 1) | ForEach-Object { "$name-$_" } } else { $name }
        $frames = @(foreach ($n in $names) {
                $svg = [IO.File]::ReadAllText((Join-Path $source "$n.svg.tpl"))
                foreach ($role in $palette.Keys) { $svg = $svg.Replace("{{ $role }}", $palette[$role]) }
                , (ConvertTo-WinarchyCursorImage -Svg $svg -Hotspot $x, $y)
            })
        $bytes = if ($count) { ConvertTo-WinarchyAnimatedCursor -Frames $frames -DelayMs $delay } else { $frames[0] }
        # un archivo a medias quedaría en la caché para siempre
        [IO.File]::WriteAllBytes("$($files[$name]).tmp", $bytes)
        [IO.File]::Move("$($files[$name]).tmp", $files[$name], $true)
    }
    Get-ChildItem -LiteralPath $CacheDir -Directory | Where-Object Name -ne $hash |
        Sort-Object LastWriteTime -Descending | Select-Object -Skip 3 | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
    $files
}

function Update-WinarchyCursorScheme {
    <# Windows relee el puntero del registro sin cerrar sesión (SPI_SETCURSORS). #>
    Initialize-WinarchyDesktopApi
    $null = [Winarchy.Native.Desktop]::SystemParametersInfo(0x57, 0, $null, 0)
}

function Test-WinarchyCursorsEnabled {
    $flag = Join-Path (Get-WinarchyStateDir) 'cursor'
    -not ((Test-Path -LiteralPath $flag) -and (Get-Content -LiteralPath $flag -Raw).Trim() -eq 'off')
}

function Test-WinarchyCursorOwned {
    param([AllowEmptyString()][AllowNull()][string]$Value)
    [bool]$Value -and [Environment]::ExpandEnvironmentVariables($Value).StartsWith((Join-Path (Get-WinarchyStateDir) 'cursors\'), [StringComparison]::OrdinalIgnoreCase)
}

function Test-WinarchyCursorOurValue {
    <# Lo que Winarchy escribe en ese rol: su dibujo, o vacío solo donde no tiene uno. #>
    param([Parameter(Mandatory)][string]$Role, [AllowNull()][string]$Value)
    if ($Role -eq '(default)') { return $Value -eq 'Winarchy' }
    if ($script:WinarchyCursorRoles[$Role]) { Test-WinarchyCursorOwned $Value } else { -not $Value }
}

function Test-WinarchyCursorReplaceable {
    <# Un puntero elegido por la persona (accesibilidad u otro esquema) no se pisa solo. #>
    param([AllowEmptyString()][AllowNull()][string]$Arrow, [int]$BaseSize = 32, [switch]$Applied)
    if (Test-WinarchyCursorOwned $Arrow) { return $true }
    # ya aplicado y ahora hay otro: lo eligió la persona, aunque sea el de Windows
    if ($Applied -or $BaseSize -gt 32) { return $false }
    -not $Arrow -or [Environment]::ExpandEnvironmentVariables($Arrow) -eq (Join-Path $env:SystemRoot 'cursors\aero_arrow.cur')
}

function Set-WinarchyCursors {
    <# Best-effort: un puntero que no se pudo dibujar no deshace el theme. #>
    param([Parameter(Mandatory)][hashtable]$Colors, [switch]$Force)
    if (-not (Test-WinarchyCursorsEnabled)) { return }
    try {
        $key = Get-Item -LiteralPath $script:WinarchyCursorKey
        $arrow = $key.GetValue('Arrow', '', 'DoNotExpandEnvironmentNames')
        $record = Join-Path (Get-WinarchyStateDir) 'cursor-previous.json'
        $applied = Test-Path -LiteralPath $record
        if (-not $Force -and -not (Test-WinarchyCursorReplaceable -Arrow $arrow -BaseSize $key.GetValue('CursorBaseSize', 32) -Applied:$applied)) { return }
        $files = Build-WinarchyCursorSet -Colors $Colors
        if (-not $applied) { $null = Backup-WinarchyRegistryKey -Key 'HKCU\Control Panel\Cursors' -Label 'cursors' }
        $previous = if ($applied) { Get-Content -LiteralPath $record -Raw | ConvertFrom-Json -AsHashtable } else { @{} }
        # lo que haya que no sea nuestro es lo que `cursor off` tiene que devolver
        $mine = @{}
        foreach ($role in @('(default)') + @($script:WinarchyCursorRoles.Keys)) {
            $current = $key.GetValue($(if ($role -eq '(default)') { '' } else { $role }), $null, 'DoNotExpandEnvironmentNames')
            $mine[$role] = Test-WinarchyCursorOurValue -Role $role -Value $current
            if (-not $applied -or -not $mine[$role]) { $previous[$role] = if (Test-WinarchyCursorOwned $current) { '' } else { $current } }
        }
        Set-WinarchyFileAtomic -Path $record -Value ($previous | ConvertTo-Json)
        foreach ($role in $script:WinarchyCursorRoles.Keys) {
            # ya aplicado, un dibujo cambiado por la persona queda como está
            if ($applied -and -not $Force -and -not $mine[$role]) { continue }
            $name = $script:WinarchyCursorRoles[$role]
            Set-ItemProperty -LiteralPath $script:WinarchyCursorKey -Name $role -Value $(if ($name) { $files[$name] } else { '' }) -Type ExpandString
        }
        Set-ItemProperty -LiteralPath $script:WinarchyCursorKey -Name '(default)' -Value 'Winarchy'
        Update-WinarchyCursorScheme
    }
    catch { Write-WinarchyWarn "Cursor not applied: $($_.Exception.Message)" }
}

function Restore-WinarchyCursors {
    <# Devuelve el puntero que había antes de Winarchy. #>
    $record = Join-Path (Get-WinarchyStateDir) 'cursor-previous.json'
    if (-not (Test-Path -LiteralPath $record)) { return }
    $previous = Get-Content -LiteralPath $record -Raw | ConvertFrom-Json -AsHashtable
    $key = Get-Item -LiteralPath $script:WinarchyCursorKey
    foreach ($name in $previous.Keys) {
        # solo se devuelve lo que sigue siendo nuestro: lo cambiado después queda
        $current = $key.GetValue($(if ($name -eq '(default)') { '' } else { $name }), $null, 'DoNotExpandEnvironmentNames')
        if (-not (Test-WinarchyCursorOurValue -Role $name -Value $current)) { continue }
        if ($null -eq $previous[$name]) { Remove-ItemProperty -LiteralPath $script:WinarchyCursorKey -Name $name -ErrorAction SilentlyContinue }
        else { Set-ItemProperty -LiteralPath $script:WinarchyCursorKey -Name $name -Value $previous[$name] }
    }
    Update-WinarchyCursorScheme
    Remove-Item -LiteralPath $record -Force
}

function Set-WinarchyCursorMode {
    param([Parameter(Mandatory)][ValidateSet('on', 'off')][string]$Mode)
    Set-WinarchyFileAtomic -Path (Join-Path (Get-WinarchyStateDir) 'cursor') -Value $Mode
    if ($Mode -eq 'off') { Restore-WinarchyCursors; return }
    $theme = Get-WinarchyCurrentTheme
    if (-not $theme) { return }
    $data = Expand-WinarchyThemePalette -Theme (Import-WinarchyToml -Path (Join-Path (Get-WinarchyThemesDir) "$theme\theme.toml"))
    if ($data.ContainsKey('dynamic_accent') -and $data['dynamic_accent']) { $null = Set-WinarchyThemeLiveAccent -Theme $data }
    Set-WinarchyCursors -Colors $data['colors'] -Force
}
