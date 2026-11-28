<#
.SYNOPSIS
  Rollback Winarchy → Seelen UI (válido en cualquier punto del período de prueba).
.DESCRIPTION
  1. Detiene el stack Winarchy y quita su autostart (sin desinstalar nada).
  2. Restaura el autostart de Seelen (Run keys / shortcuts respaldados por la migración).
  3. Relanza Seelen.
#>
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$Root = Split-Path $PSScriptRoot -Parent

Import-Module (Join-Path $Root 'module\Winarchy\Winarchy.psd1') -Force

Write-Host "`n== Rollback Winarchy → Seelen ==" -ForegroundColor Cyan

Assert-WinarchyCustomShellPolicySafeForMaintenance
Remove-WinarchySessionShellPolicy
if (-not (Stop-WinarchyShell)) { throw 'Explorer could not be restored; rollback stopped before Winarchy services were removed.' }

# 1. Parar Winarchy y sacar su autostart
if (Get-Process -Name komorebi -ErrorAction SilentlyContinue) {
    try { $null = Invoke-WinarchyKomorebic stop }
    catch { Write-Warning $_.Exception.Message }
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Process -Name komorebi -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
    if (Get-Process -Name komorebi -ErrorAction SilentlyContinue) { throw 'komorebi did not stop; run: komorebic stop, then run the rollback again.' }
}
Stop-Process -Name yasb -Force -ErrorAction SilentlyContinue
Get-Process -Name 'AutoHotkey*' -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -like '*winarchy.ahk*' } |
    Stop-Process -Force -ErrorAction SilentlyContinue
$startup = [Environment]::GetFolderPath('Startup')
Remove-Item (Join-Path $startup 'Winarchy *.lnk') -Force -ErrorAction SilentlyContinue
# El focus-follows-mouse modo "Windows" es un flag del SO que sobrevive a komorebi
Disable-WinarchyXMouse
Write-WinarchyOk 'Stack Winarchy detenido y sin autostart'

# Taskbar nativa de vuelta (Seelen la maneja a su modo)
try {
    $null = Set-WinarchyTaskbarAutoHide -Enabled $false
}
catch { Write-WinarchyWarn "Taskbar: $($_.Exception.Message)" }

# Las tareas programadas \Winarchy\* arrancan todo en el próximo logon, junto con Seelen
try { Unregister-WinarchyAutostart }
catch { Write-WinarchyWarn "Autostart de Winarchy no se pudo quitar: $($_.Exception.Message)" }

# 2. Restaurar autostart de Seelen
$stateDir = Get-WinarchyStateDir
foreach ($bak in Get-ChildItem $stateDir -Filter 'seelen-run-*.bak' -ErrorAction SilentlyContinue) {
    $name = $bak.BaseName -replace '^seelen-run-', ''
    $value = (Get-Content $bak.FullName -Raw).Trim()
    Set-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name $name -Value $value
    Remove-Item $bak.FullName -Force
    Write-WinarchyOk "Run key de Seelen restaurada: $name"
}
$movedDir = Join-Path $stateDir 'startup-moved'
if (Test-Path $movedDir) {
    foreach ($lnk in Get-ChildItem $movedDir -File) {
        Move-Item $lnk.FullName (Join-Path $startup $lnk.Name) -Force
        Write-WinarchyOk "Startup restaurado: $($lnk.Name)"
    }
}

# 3. Relanzar Seelen
$seelenExe = @(
    "$env:LOCALAPPDATA\Programs\seelen-ui\seelen-ui.exe",
    "$env:ProgramFiles\Seelen UI\seelen-ui.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($seelenExe) { Start-Process $seelenExe; Write-WinarchyOk 'Seelen UI relanzado' }
else { Write-WinarchyWarn 'No encontré seelen-ui.exe; lanzalo manualmente o reiniciá sesión.' }

Write-Host ''
Write-WinarchyOk 'Rollback completo. Winarchy queda instalado pero inactivo.'
