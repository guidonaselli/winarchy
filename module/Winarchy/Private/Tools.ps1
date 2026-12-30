# Tools.ps1 — apps de terceros que se instalan a pedido (`winarchy clean|disk|pdf|share`)

$script:Tools = @{
    clean = @{ Label = 'FluentCleaner'; Id = 'Builtbybel.FluentCleaner'
        Paths = @("$env:LOCALAPPDATA\Microsoft\WinGet\Packages\Builtbybel.FluentCleaner_*\FluentCleaner-win-x64\FCleaner.exe") }
    disk  = @{ Label = 'WinDirStat'; Id = 'WinDirStat.WinDirStat'
        Paths = @("$env:ProgramFiles\WinDirStat\WinDirStat.exe") }
    share = @{ Label = 'LocalSend'; Id = 'LocalSend.LocalSend'
        Paths = @("$env:ProgramFiles\LocalSend\localsend_app.exe", "$env:LOCALAPPDATA\Programs\LocalSend\localsend_app.exe") }
    # sin paquete en winget: se baja del Release fijado en [pdf4qt] de versions.lock.toml
    pdf   = @{ Label = 'PDF4QT' }
}

function Get-WinarchyPdfPin {
    (Import-WinarchyToml -Path (Join-Path (Get-WinarchyRoot) 'versions.lock.toml'))['pdf4qt']
}

function Get-WinarchyToolExe {
    param([Parameter(Mandatory)][string]$Name)
    $paths = if ($Name -eq 'pdf') { Join-Path $env:LOCALAPPDATA "Winarchy\pdf4qt\$((Get-WinarchyPdfPin)['version'])\Pdf4QtEditor.exe" }
    else { $script:Tools[$Name].Paths }
    $paths | ForEach-Object { Resolve-Path $_ -ErrorAction SilentlyContinue } |
        Select-Object -First 1 -ExpandProperty Path
}

function Confirm-WinarchyToolInstall {
    param([Parameter(Mandatory)][string]$Label, [string]$From = 'winget')
    # popup y no Read-Host: la paleta corre el comando con la consola oculta
    (New-Object -ComObject WScript.Shell).Popup("$Label is not installed. Install it from $From?", 0, 'Winarchy', 4 + 32 + 4096) -eq 6
}

function Install-WinarchyPdf {
    param([string]$Root = (Join-Path $env:LOCALAPPDATA 'Winarchy\pdf4qt'))
    $pin = Get-WinarchyPdfPin
    $version = $pin['version']
    $work = Join-Path ([IO.Path]::GetTempPath()) "winarchy-pdf4qt-$([guid]::NewGuid().ToString('N'))"
    $target = Join-Path $Root $version
    New-Item -ItemType Directory -Path $work, $Root -Force | Out-Null
    try {
        $zip = Join-Path $work 'pdf4qt.zip'
        Write-WinarchyInfo "Downloading PDF4QT $version..."
        $ProgressPreference = 'SilentlyContinue'
        Invoke-WebRequest -Uri "https://github.com/JakubMelka/PDF4QT/releases/download/v$version/PDF4QT-Windows-$version.zip" -OutFile $zip
        $actual = (Get-FileHash -Path $zip -Algorithm SHA256).Hash
        if ($actual -ne $pin['sha256']) { throw "PDF4QT download rejected: SHA256 $actual does not match versions.lock.toml." }
        # otra corrida pudo instalarlo mientras esta bajaba: no se pisa una carpeta en uso
        if (Test-Path (Join-Path $target 'Pdf4QtEditor.exe')) { return }
        # se extrae aparte: una extracción cortada no puede quedar como instalada
        Expand-Archive -Path $zip -DestinationPath (Join-Path $work 'app')
        Remove-Item -LiteralPath $target -Recurse -Force -ErrorAction SilentlyContinue
        Move-Item -LiteralPath (Join-Path $work 'app') -Destination $target
    }
    finally { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue }
}

function Remove-WinarchyPdf {
    param([string]$Root = (Join-Path $env:LOCALAPPDATA 'Winarchy\pdf4qt'),
        [string]$Key = 'HKCU:\Software\Classes\Applications\Pdf4QtEditor.exe')
    Remove-Item -LiteralPath $Key -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $Root) { Remove-Item -LiteralPath $Root -Recurse -Force }
}

function Register-WinarchyPdfOpenWith {
    # solo lo suma a "Abrir con": nunca se elige como predeterminado
    param([Parameter(Mandatory)][string]$Exe, [string]$Key = 'HKCU:\Software\Classes\Applications\Pdf4QtEditor.exe')
    New-Item -Path "$Key\shell\open\command", "$Key\SupportedTypes" -Force | Out-Null
    Set-Item -Path "$Key\shell\open\command" -Value "`"$Exe`" `"%1`""
    New-ItemProperty -Path "$Key\SupportedTypes" -Name '.pdf' -Value '' -Force | Out-Null
}

function Start-WinarchyTool {
    param([Parameter(Mandatory)][ValidateSet('clean', 'disk', 'pdf', 'share')][string]$Name, [string]$Path)
    $tool = $script:Tools[$Name]
    $exe = Get-WinarchyToolExe -Name $Name
    if (-not $exe -and $Name -eq 'pdf') {
        if (-not (Confirm-WinarchyToolInstall -Label $tool.Label -From 'its GitHub release')) { return }
        Install-WinarchyPdf
        $exe = Get-WinarchyToolExe -Name $Name
        if (-not $exe) { throw 'PDF4QT executable not found after the download.' }
        Register-WinarchyPdfOpenWith -Exe $exe
    }
    if (-not $exe) {
        if (-not (Confirm-WinarchyToolInstall -Label $tool.Label)) { return }
        winget install --id $tool.Id --exact --source winget --accept-package-agreements --accept-source-agreements | Out-Host
        $code = $LASTEXITCODE
        $exe = Get-WinarchyToolExe -Name $Name
        # manda el ejecutable: winget devuelve códigos no nulos con la app ya instalada
        if (-not $exe) { throw "$($tool.Label) executable not found after winget install (exit code $code)." }
    }
    if ($Name -eq 'clean') { Initialize-WinarchyCleanerSettings }
    if ($Path) { Start-Process $exe -ArgumentList "`"$((Resolve-Path -LiteralPath $Path).ProviderPath)`"" }
    else { Start-Process $exe }
}

# lo que la base de reglas marca de fábrica y no es caché: DRM, historial, permisos y música offline
$script:CleanerExclusions = @(
    foreach ($data in '%LocalAppData%\imput\Helium\User Data', '%LocalAppData%\Google\Chrome*\User Data',
        '%LocalAppData%\Microsoft\Edge*\User Data', '%LocalAppData%\BraveSoftware\Brave-Browser*\User Data') {
        "PATH|$data\WidevineCdm"
        "PATH|$data\*\MediaFoundationCdmStore"
        "FILE|$data\*|History*"
    }
    foreach ($profiles in '%AppData%\Zen\Profiles\*', '%AppData%\Mozilla\Firefox\Profiles\*', '%AppData%\Thunderbird\Profiles\*') {
        "FILE|$profiles|permissions.sqlite"
        "FILE|$profiles|content-prefs.sqlite"
    }
    'PATH|%LocalAppData%\Spotify\Storage'
    'PATH|%LocalAppData%\Packages\SpotifyAB.SpotifyMusic_zpdnekdrzrea0\LocalState\Spotify\Storage'
)

function Initialize-WinarchyCleanerSettings {
    param([string]$Path = (Join-Path $env:APPDATA 'FluentCleaner\settings.json'))
    $settings = if (Test-Path $Path) { Get-Content $Path -Raw | ConvertFrom-Json -AsHashtable } else { @{} }
    # con exclusiones propias no se toca nada
    if ($settings['GlobalExclusions']) { return }
    $settings['GlobalExclusions'] = $script:CleanerExclusions
    $settings['GlobalExclusionsEnabled'] = $true
    New-Item -ItemType Directory -Path (Split-Path $Path) -Force | Out-Null
    Set-WinarchyFileAtomic -Path $Path -Value ($settings | ConvertTo-Json -Depth 5)
}
