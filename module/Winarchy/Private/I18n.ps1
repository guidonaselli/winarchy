function Get-WinarchyUiLanguage {
    param([string]$Language)

    if (-not $Language) {
        $Language = if ($env:WINARCHY_LANG) { $env:WINARCHY_LANG } else { (Get-UICulture).Name }
    }
    if ($Language -match '^es(?:[-_]|$)') { 'es' } else { 'en' }
}
