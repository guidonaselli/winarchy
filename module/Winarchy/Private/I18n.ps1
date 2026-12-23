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
