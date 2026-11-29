# Backgrounds.ps1 — elección del fondo dentro de los que trae el theme activo

$script:BackgroundExtensions = @('.jpg', '.jpeg', '.png', '.bmp')

function Get-WinarchyBackgroundPrefsPath { Join-Path (Get-WinarchyStateDir) 'backgrounds.toml' }

function Get-WinarchyBackgrounds {
    <# Fondos que trae un theme, en orden alfabético. Vacío = el theme no trae. #>
    param([Parameter(Mandatory)][string]$Name)
    $dir = Join-Path (Get-WinarchyThemesDir) "$Name\backgrounds"
    if (-not (Test-Path $dir)) { return @() }
    $names = [string[]]@(Get-ChildItem -Path $dir -File |
        Where-Object { $script:BackgroundExtensions -contains $_.Extension.ToLower() } |
        ForEach-Object { $_.Name })
    # ordinal en minúsculas: el selector de AHK ordena igual y los dos marcan el mismo primero
    $keys = [string[]]@($names | ForEach-Object { $_.ToLowerInvariant() })
    [Array]::Sort($keys, $names, [StringComparer]::Ordinal)
    $names
}

function Get-WinarchyBackground {
    <# El fondo elegido para el theme, o el primero. $null si el theme no trae fondos. #>
    param([Parameter(Mandatory)][string]$Name)
    $available = @(Get-WinarchyBackgrounds -Name $Name)
    if ($available.Count -eq 0) { return $null }

    $path = Get-WinarchyBackgroundPrefsPath
    if (Test-Path $path) {
        $chosen = (Import-WinarchyToml -Path $path)[$Name]
        if ($chosen -and $available -contains $chosen) { return $chosen }
    }
    $available[0]
}

function Update-WinarchyBackgroundThumbs {
    <# Miniaturas 640x360 (recorte centrado) para el selector; solo las que faltan o quedaron viejas. #>
    param([string]$Name = (Get-WinarchyCurrentTheme))
    if (-not $Name) { return }
    Add-Type -AssemblyName System.Drawing
    $dir = Join-Path (Get-WinarchyStateDir) "thumbs\$Name"
    $null = New-Item -ItemType Directory -Force -Path $dir
    foreach ($file in Get-WinarchyBackgrounds -Name $Name) {
        $source = Join-Path (Get-WinarchyThemesDir) "$Name\backgrounds\$file"
        $thumb = Join-Path $dir "$file.png"
        if ((Test-Path -LiteralPath $thumb) -and
            (Get-Item -LiteralPath $thumb).LastWriteTimeUtc -ge (Get-Item -LiteralPath $source).LastWriteTimeUtc) { continue }
        $sourceTime = (Get-Item -LiteralPath $source).LastWriteTimeUtc
        $image = $bitmap = $graphics = $temp = $null
        try {
            $image = [System.Drawing.Image]::FromFile($source)
            $bitmap = [System.Drawing.Bitmap]::new(640, 360)
            $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
            $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
            $scale = [Math]::Max(640 / $image.Width, 360 / $image.Height)
            $width = [int][Math]::Ceiling($image.Width * $scale)
            $height = [int][Math]::Ceiling($image.Height * $scale)
            $graphics.DrawImage($image, [int]((640 - $width) / 2), [int]((360 - $height) / 2), $width, $height)
            # el selector sondea el destino: nunca debe ver un PNG a medio escribir
            $temp = "$thumb.$PID.tmp"
            $bitmap.Save($temp, [System.Drawing.Imaging.ImageFormat]::Png)
            Move-Item -LiteralPath $temp -Destination $thumb -Force
            (Get-Item -LiteralPath $thumb).LastWriteTimeUtc = $sourceTime
        }
        catch { Write-WinarchyWarn "No preview for '$file': $($_.Exception.Message)" }
        finally {
            foreach ($item in $graphics, $bitmap, $image) { if ($item) { $item.Dispose() } }
            if ($temp) { Remove-Item -LiteralPath $temp -Force -ErrorAction SilentlyContinue }
        }
    }
}

function Send-WinarchyAhkRequest {
    <# La paleta es de AHK: se le pide por flag, y solo si está vivo para leerlo. #>
    param([Parameter(Mandatory)][string]$Flag, [string]$Value = '1')
    $state = Get-WinarchyStateDir
    $pidPath = Join-Path $state 'ahk.pid'
    $ahkPid = if (Test-Path $pidPath) { (Get-Content $pidPath -Raw).Trim() -as [int] } else { $null }
    $ahk = if ($ahkPid) { Get-Process -Id $ahkPid -ErrorAction SilentlyContinue } else { $null }
    if (-not $ahk -or $ahk.ProcessName -notlike 'AutoHotkey*') {
        throw 'The menu needs the Winarchy hotkeys (AutoHotkey) running; run `winarchy reload`.'
    }
    Set-Content -LiteralPath (Join-Path $state $Flag) -Value $Value -NoNewline
}

function Show-WinarchyPicker {
    param([Parameter(Mandatory)][ValidateSet('theme', 'background')][string]$Kind)
    Send-WinarchyAhkRequest -Flag 'show-picker.flag' -Value $Kind
}

function Get-WinarchyLockScreenImage {
    <# Imagen de lock/login: lockscreen.* del theme; si no, el fondo activo salvo theme dinámico o con Wallpaper Engine. $null = no tocar. #>
    param([Parameter(Mandatory)][string]$ThemeDir, [switch]$Dynamic)
    foreach ($ext in 'png', 'jpg', 'jpeg') {
        $own = Join-Path $ThemeDir "lockscreen.$ext"
        if (Test-Path $own) { return $own }
    }
    if ($Dynamic -or (Test-Path (Join-Path $ThemeDir 'wallpaper-engine.txt'))) { return $null }
    $chosen = Get-WinarchyBackground -Name (Split-Path $ThemeDir -Leaf)
    if ($chosen) { Join-Path $ThemeDir "backgrounds\$chosen" }
}

function Set-WinarchyBackground {
    <# Fija el fondo del theme y lo aplica. Sin -File cicla al siguiente. #>
    param([string]$File, [switch]$Next)
    $theme = Get-WinarchyCurrentTheme
    if (-not $theme) { throw 'No theme applied yet; run `winarchy theme set <name>` first.' }

    $available = @(Get-WinarchyBackgrounds -Name $theme)
    if ($available.Count -eq 0) { Write-WinarchyWarn "Theme '$theme' ships no backgrounds."; return }

    if ($Next) {
        $current = Get-WinarchyBackground -Name $theme
        $File = $available[(([array]::IndexOf($available, $current) + 1) % $available.Count)]
    }
    elseif ($available -notcontains $File) {
        throw "Theme '$theme' has no background '$File'. Available: $($available -join ', ')"
    }

    $prefs = if (Test-Path (Get-WinarchyBackgroundPrefsPath)) { Import-WinarchyToml -Path (Get-WinarchyBackgroundPrefsPath) } else { @{} }
    $prefs[$theme] = $File
    Export-WinarchyBackgroundPrefs -Pref $prefs

    $themeDir = Join-Path (Get-WinarchyThemesDir) $theme
    Set-WinarchyWallpaper -ThemeDir $themeDir
    $lockImage = Get-WinarchyLockScreenImage -ThemeDir $themeDir
    if ($lockImage) { Set-WinarchyLockScreen -ImagePath $lockImage }
    Write-WinarchyOk "Background: $File"
}

function Export-WinarchyBackgroundPrefs {
    param([Parameter(Mandatory)][hashtable]$Pref)
    $lines = @('# Fondo elegido por theme. Lo escribe `winarchy background`.')
    $lines += ($Pref.Keys | Sort-Object | ForEach-Object { "`"$_`" = `"$($Pref[$_])`"" })
    Set-WinarchyFileAtomic -Path (Get-WinarchyBackgroundPrefsPath) -Value ($lines -join "`r`n")
}

function Get-WinarchyBackgroundStatus {
    <# Fondos del theme activo, marcando el aplicado. #>
    $theme = Get-WinarchyCurrentTheme
    if (-not $theme) { Write-WinarchyWarn 'No theme applied yet.'; return }
    $available = @(Get-WinarchyBackgrounds -Name $theme)
    if ($available.Count -eq 0) { Write-WinarchyWarn "Theme '$theme' ships no backgrounds."; return }
    $current = Get-WinarchyBackground -Name $theme
    foreach ($f in $available) { Write-Host "  $(if ($f -eq $current) { '*' } else { ' ' }) $f" }
}
