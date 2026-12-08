# Tools.ps1 — apps de terceros que se instalan a pedido (`winarchy clean`, `winarchy disk`)

$script:Tools = @{
    clean = @{ Label = 'FluentCleaner'; Id = 'Builtbybel.FluentCleaner'
        Paths = @("$env:LOCALAPPDATA\Microsoft\WinGet\Packages\Builtbybel.FluentCleaner_*\FluentCleaner-win-x64\FCleaner.exe") }
    disk  = @{ Label = 'WinDirStat'; Id = 'WinDirStat.WinDirStat'
        Paths = @("$env:ProgramFiles\WinDirStat\WinDirStat.exe") }
}

function Get-WinarchyToolExe {
    param([Parameter(Mandatory)][string]$Name)
    $script:Tools[$Name].Paths | ForEach-Object { Resolve-Path $_ -ErrorAction SilentlyContinue } |
        Select-Object -First 1 -ExpandProperty Path
}

function Confirm-WinarchyToolInstall {
    param([Parameter(Mandatory)][string]$Label)
    # popup y no Read-Host: la paleta corre el comando con la consola oculta
    (New-Object -ComObject WScript.Shell).Popup("$Label is not installed. Install it with winget?", 0, 'Winarchy', 4 + 32 + 4096) -eq 6
}

function Start-WinarchyTool {
    param([Parameter(Mandatory)][ValidateSet('clean', 'disk')][string]$Name)
    $tool = $script:Tools[$Name]
    $exe = Get-WinarchyToolExe -Name $Name
    if (-not $exe) {
        if (-not (Confirm-WinarchyToolInstall -Label $tool.Label)) { return }
        winget install --id $tool.Id --exact --source winget --accept-package-agreements --accept-source-agreements | Out-Host
        $code = $LASTEXITCODE
        $exe = Get-WinarchyToolExe -Name $Name
        # manda el ejecutable: winget devuelve códigos no nulos con la app ya instalada
        if (-not $exe) { throw "$($tool.Label) executable not found after winget install (exit code $code)." }
    }
    if ($Name -eq 'clean') { Initialize-WinarchyCleanerSettings }
    Start-Process $exe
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
