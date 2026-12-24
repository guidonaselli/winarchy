# Identity.ps1 — identidad unificada del stack: que Winarchy se sienta "un solo
# producto". Apaga el tray icon propio y el auto-update de los componentes de
# terceros para que la única bandeja/canal de updates sea el de Winarchy.
#   - YASB: se configura por su config.yaml (generado desde templates/), fuera de este archivo.
#   - ShareX, Argus, Everything: merge quirúrgico de sus settings (acá abajo).
#   - AHK: su tray ES el de Winarchy (winarchy.ahk). komorebi no tiene tray.

function Set-WinarchyShareXIdentity {
    <# Merge en ApplicationConfig.json de ShareX: tray on (lo oculta el systray de YASB)
       y auto-update off. Idempotente y con snapshot previo. #>
    $exe = Get-WinarchyShareXExe
    if (-not $exe) {
        Write-WinarchyWarn 'ShareX not installed; identity toggles not applied.'
        return
    }
    $configPath = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'ShareX\ApplicationConfig.json'
    $desired = [ordered]@{ ShowTray = $true; AutoCheckUpdate = $false }

    $config = if (Test-Path $configPath) { Get-Content $configPath -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable } else { $null }
    if (-not $config) { $config = [ordered]@{} }
    if (-not @($desired.Keys | Where-Object { $config[$_] -ne $desired[$_] })) {
        Write-WinarchyOk "ShareX identity already applied: $configPath"
        return
    }

    New-WinarchySnapshot -Label 'sharex-settings' -Path @($configPath) | Out-Null
    foreach ($k in $desired.Keys) { $config[$k] = $desired[$k] }
    # ShareX guarda su config al salir: se escribe con ShareX detenido.
    $sharex = Get-Process -Name 'ShareX' -ErrorAction SilentlyContinue
    if ($sharex) {
        $sharex | Stop-Process -Force
        $sharex | Wait-Process -Timeout 5 -ErrorAction SilentlyContinue
    }
    New-Item -ItemType Directory -Path (Split-Path $configPath) -Force | Out-Null
    Set-WinarchyFileAtomic -Path $configPath -Value ($config | ConvertTo-Json -Depth 50)
    if ($sharex) { Start-Process $exe -ArgumentList '-silent' }
    Write-WinarchyOk "ShareX identity applied (starts hidden, auto-update off): $configPath"
}

function Set-WinarchyArgusIdentity {
    <# Argus (reemplazo del administrador de tareas): updateCheck apagado siempre (Winarchy es el único canal de
       updates); sensores del kernel y acceso de IA se siembran encendidos solo si faltan, así lo que el usuario
       cambie después se respeta. El servicio con privilegios y el driver piden aprobación de administrador:
       eso lo hace Argus en su guía de bienvenida, no Winarchy. Idempotente y con snapshot previo. #>
    if (-not (Test-Path "$env:ProgramFiles\Argus\argus.exe")) {
        Write-WinarchyWarn 'Argus not installed; settings not applied.'
        return
    }
    $configPath = Join-Path $env:APPDATA 'dev.argus.taskmanager\settings.json'
    $config = if (Test-Path $configPath) { Get-Content $configPath -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable } else { $null }
    if (-not $config) { $config = [ordered]@{} }
    $before = $config | ConvertTo-Json -Depth 50
    $config['updateCheck'] = $false
    foreach ($seeded in 'kernelSensors', 'aiAccess') { if (-not $config.Contains($seeded)) { $config[$seeded] = $true } }
    if (($config | ConvertTo-Json -Depth 50) -eq $before) {
        Write-WinarchyOk "Argus settings already applied: $configPath"
        return
    }
    New-WinarchySnapshot -Label 'argus-settings' -Path @($configPath) | Out-Null
    New-Item -ItemType Directory -Path (Split-Path $configPath) -Force | Out-Null
    Set-WinarchyFileAtomic -Path $configPath -Value ($config | ConvertTo-Json -Depth 50)
    Write-WinarchyOk "Argus settings applied (updates off, kernel sensors and AI access on unless you changed them): $configPath"
    if (Get-Process -Name 'argus' -ErrorAction SilentlyContinue) { Write-WinarchyInfo 'Argus is running: restart it so it reads the new settings.' }
    Write-WinarchyInfo 'For per-process network, services and sensors, approve the privileged service and driver once in Argus (its welcome guide, or Settings > Permissions): they need administrator rights.'
}

function Set-WinarchyEverythingIdentity {
    <# Solo para quien conserva Everything: Winarchy ya no lo instala. Merge en Everything.ini (%APPDATA%, el default del instalador): sin tray icon
       propio ni chequeo de updates. Idempotente y con snapshot previo. #>
    $exe = @("$env:ProgramFiles\Everything\Everything.exe", "${env:ProgramFiles(x86)}\Everything\Everything.exe") |
        Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $exe) { return }
    $iniPath = "$env:APPDATA\Everything\Everything.ini"
    $desired = [ordered]@{ show_tray_icon = '0'; check_for_updates_on_startup = '0' }

    $ini = if (Test-Path $iniPath) { Get-Content $iniPath -Raw -Encoding UTF8 } else { "[Everything]`r`n" }
    $updated = $ini
    foreach ($k in $desired.Keys) {
        $line = "$k=$($desired[$k])"
        $pattern = "(?m)^$k=[^\r\n]*"
        $updated = if ($updated -match $pattern) { $updated -replace $pattern, $line }
                   elseif ($updated -match '(?m)^\[Everything\]\r?\n') { $updated -replace '(?m)^(\[Everything\]\r?\n)', "`${1}$line`r`n" }
                   else { "[Everything]`r`n$line`r`n$updated" }
    }
    if ($updated -eq $ini -and (Test-Path $iniPath)) {
        Write-WinarchyOk "Everything identity already applied: $iniPath"
        return
    }

    New-WinarchySnapshot -Label 'everything-settings' -Path @($iniPath) | Out-Null
    # Everything guarda el ini al salir y su cliente puede correr elevado (run_as_admin): se
    # lo cierra con su propio -exit. El servicio (sesión 0) no guarda el ini y sigue corriendo.
    $session = (Get-Process -Id $PID).SessionId
    $client = { @(Get-Process -Name 'Everything' -ErrorAction SilentlyContinue | Where-Object SessionId -eq $session) }
    $running = [bool](& $client)
    if ($running) {
        & $exe -exit
        $deadline = (Get-Date).AddSeconds(10)
        while ((& $client) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 250 }
        if (& $client) {
            Write-WinarchyWarn 'Everything did not exit in time; identity toggles not applied.'
            return
        }
    }
    New-Item -ItemType Directory -Path (Split-Path $iniPath) -Force | Out-Null
    Set-WinarchyFileAtomic -Path $iniPath -Value $updated
    if ($running) { Start-Process $exe -ArgumentList '-startup' }
    Write-WinarchyOk "Everything identity applied (tray + update check off): $iniPath"
}

function Get-WinarchyDefenderExclusionPaths {
    <# Paths a excluir del real-time scan de Defender: solo los presentes en la máquina.
       Cubre dos causas de lag:
       - I/O frecuente de apps del stack (ShareX en cada captura, Everything indexando).
       - Procesos que Winarchy spawnea por hotkey (pwsh.exe vía `winarchy <cmd>`,
         komorebic.exe vía los hotkeys de tiling): sin exclusión, Defender escanea el
         binario y los .ps1 del repo la primera vez que se tocan en la sesión, que es
         exactamente el lag "solo la primera vez" que se ve en captura/cierre de ventana.
    #>
    $komorebic = (Get-Command komorebic.exe -ErrorAction SilentlyContinue)?.Source
    if (-not $komorebic) {
        $komorebic = "$env:ProgramFiles\komorebi\bin\komorebic.exe"
    }
    $profileTools = foreach ($tool in 'zoxide', 'fzf', 'eza', 'bat', 'mise') {
        foreach ($cmd in @(Get-Command $tool -All -CommandType Application -ErrorAction SilentlyContinue)) {
            $cmd.Source
            $shim = [IO.Path]::ChangeExtension($cmd.Source, '.shim')
            if ((Test-Path $shim) -and ((Get-Content $shim -Raw) -match '(?m)^\s*path\s*=\s*"?([^"\r\n]+)"?')) {
                $Matches[1]
            }
        }
    }
    @(
        ($profileTools | Select-Object -Unique)
        (Get-WinarchyShareXExe),
        "$env:USERPROFILE\Documents\ShareX",
        "$env:ProgramFiles\Everything\Everything.exe",
        "${env:ProgramFiles(x86)}\Everything\Everything.exe",
        (Get-Command pwsh.exe -ErrorAction SilentlyContinue)?.Source,
        $komorebic,
        (Get-WinarchyRoot)
    ) | Where-Object { $_ -and (Test-Path $_) }
}

function Get-WinarchyDefenderExclusions {
    <# Rutas excluidas de Defender; solo elevado. Por registro: Get-MpPreference depende de CIM, que falla en algunas máquinas. #>
    $key = Get-Item 'HKLM:\SOFTWARE\Microsoft\Windows Defender\Exclusions\Paths' -ErrorAction SilentlyContinue
    if ($key) { $key.GetValueNames() }
}

function Remove-WinarchyDefenderExclusions {
    <# Quita las exclusiones de Defender que agrega Set-WinarchyDefenderExclusions. #>
    if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        Write-WinarchyWarn 'Defender exclusions can only be removed from an elevated shell. If you applied them (winarchy doctor as admin), run uninstall.ps1 again as admin.'
        return
    }
    $current = @(Get-WinarchyDefenderExclusions)
    $ours = @(Get-WinarchyDefenderExclusionPaths | Where-Object { $current -contains $_ })
    if (-not $ours) {
        Write-WinarchyOk 'No Winarchy Defender exclusions to remove'
        return
    }
    Remove-MpPreference -ExclusionPath $ours
    Write-WinarchyOk "Defender exclusions removed: $($ours -join ', ')"
}

function Set-WinarchyDefenderExclusions {
    <# Requiere shell elevado; si no lo está, no falla, solo avisa (mismo patrón que el
       resto de install.ps1 con operaciones de sistema). #>
    if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        Write-WinarchyWarn 'Defender exclusions need an elevated shell; run "winarchy doctor" from an admin PowerShell to apply them.'
        return
    }
    $paths = @(Get-WinarchyDefenderExclusionPaths)
    if ($paths.Count -eq 0) {
        Write-WinarchyOk 'No paths found to exclude yet'
        return
    }
    $current = @(Get-WinarchyDefenderExclusions)
    $missing = @($paths | Where-Object { $current -notcontains $_ })
    if ($missing.Count -eq 0) {
        Write-WinarchyOk 'Defender exclusions already applied'
        return
    }
    try {
        Add-MpPreference -ExclusionPath $missing
        Write-WinarchyOk "Defender exclusions added: $($missing -join ', ')"
    }
    catch {
        Write-WinarchyWarn "Could not add the Defender exclusions: $($_.Exception.Message)"
    }
}
