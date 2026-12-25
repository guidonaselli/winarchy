# Autostart.ps1 — arranque del stack vía Scheduled Tasks At-LogOn (disparo más temprano
# que la carpeta Startup, que Explorer procesa tarde). Sin elevación, solo sesión
# interactiva. Fallback a .lnk en Startup si el registro de la tarea falla.
#
# Usa schtasks.exe (nativo) en vez del módulo ScheduledTasks: en algunas máquinas el
# subsistema CIM/MI está roto y los cmdlets *-ScheduledTask* fallan con
# "type initializer for 'Microsoft.Management.Infrastructure.Native...'". schtasks.exe
# no toca esa capa.

$script:WinarchyTaskFolder = 'Winarchy'

function Get-WinarchyAutostartComponents {
    <#
      Definición de los componentes de autostart. Devuelve solo los presentes
      (ejecutable encontrado). Cada item: Key, TaskName, LnkName, Exe, Arguments.
    #>
    $root = Get-WinarchyRoot
    $items = [System.Collections.Generic.List[object]]::new()

    # komorebi.exe directo (no `komorebic start`): start es flaky en algunas máquinas
    # (os error 1920: reintenta en loop y se cuelga al arrancar). Lanzar el exe directo
    # arranca al toque y hereda KOMOREBI_CONFIG_HOME del entorno. Ver Start-WinarchyKomorebi.
    $komorebiExe = Get-WinarchyKomorebiExe
    if ($komorebiExe) {
        # komorebi.exe es app de consola: lanzado directo por el Task Scheduler, Windows 11
        # le asigna Windows Terminal como host y deja una ventana de logs visible al arrancar.
        # `conhost --headless` lo escondía pero NO lo mantenía vivo (queda OFFLINE al arrancar).
        # El `Start-Process komorebi -Hidden` directo tampoco alcanzaba: komorebi paniquea al
        # arrancar muy temprano (Application Error 0xc0000409) y, lanzado una sola vez y sin log,
        # quedaba muerto hasta reiniciarlo a mano. Ahora un powershell oculto corre el launcher
        # scripts\Start-Komorebi.ps1, que espera al shell, reintenta y captura el log del panic.
        $ps = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
        $launcher = Join-Path $root 'scripts\Start-Komorebi.ps1'
        $items.Add([pscustomobject]@{
            Key = 'komorebi'; TaskName = 'komorebi'; LnkName = 'Winarchy komorebi.lnk'
            Exe = $ps
            Arguments = "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$launcher`""
            Delay = 'PT0S'
        })
    }

    # YASB arranca vía el launcher scripts\Start-Yasb.ps1 (espera shell listo).
    $yasbc = (Get-Command yasbc -ErrorAction SilentlyContinue)?.Source
    if ($yasbc -and (Get-WinarchyActiveBar) -eq 'yasb') {
        $ps = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
        $launcher = Join-Path $root 'scripts\Start-Yasb.ps1'
        $yasbHome = Join-Path $root 'config\yasb'
        $items.Add([pscustomobject]@{
            Key = 'yasb'; TaskName = 'yasb'; LnkName = 'Winarchy YASB.lnk'
            Exe = $ps
            Arguments = "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$launcher`" -YasbExe `"$yasbc`" -YasbConfigHome `"$yasbHome`""
            Delay = 'PT0S'
        })
    }

    # La shell nativa solo se registra cuando es la barra activa; el binario es el verificado o el build local.
    $shellExe = Get-WinarchyShellExe
    if ($shellExe -and (Get-WinarchyActiveBar) -eq 'native') {
        $items.Add([pscustomobject]@{
            Key = 'shell'; TaskName = 'shell'; LnkName = 'Winarchy shell.lnk'
            Exe = $shellExe
            Arguments = "--root `"$root`""
            Delay = 'PT0S'
        })
    }

    # El reconciliador de slots vive con el mismo patrón que komorebi: un host oculto
    # corriendo el launcher, que espera a komorebi y se re-suscribe cuando vuelve. A
    # diferencia de Start-Komorebi.ps1 necesita pwsh: carga el módulo, que usa sintaxis de
    # PowerShell 7 y no parsea en Windows PowerShell 5.1.
    $pwsh = (Get-Command pwsh -ErrorAction SilentlyContinue)?.Source
    if ($komorebiExe -and $pwsh) {
        $slots = Join-Path $root 'scripts\Start-WindowSlots.ps1'
        $ps = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
        $inner = "Start-Process -FilePath '$($pwsh.Replace("'", "''"))' -WindowStyle Hidden -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','\`"$($slots.Replace("'", "''"))\`"'"   # \" sobrevive al -Command de 5.1 y deja el path entero con espacios
        $items.Add([pscustomobject]@{
            Key = 'window-slots'; TaskName = 'window-slots'; LnkName = 'Winarchy window slots.lnk'
            Exe = $ps
            Arguments = "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -Command `"$inner`""
            Delay = 'PT10S'
        })
    }

    # Watcher del ícono de red: escribe state\net-icon.flag en loop para que YASB lea con
    # `cmd /c type` en vez de relanzar powershell.exe cada 15s (ver Start-NetIcon.ps1).
    $netIconScript = Join-Path $root 'scripts\Start-NetIcon.ps1'
    if ((Test-Path $netIconScript) -and (Get-WinarchyActiveBar) -eq 'yasb') {
        $ps = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
        $items.Add([pscustomobject]@{
            Key = 'net-icon'; TaskName = 'net-icon'; LnkName = 'Winarchy net icon.lnk'
            Exe = $ps
            Arguments = "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$netIconScript`""
            Delay = 'PT0S'
        })
    }

    # Registro de fallas: al iniciar sesión (sin competir con el arranque) y una vez por día.
    if ($pwsh) {
        $cli = Join-Path $root 'bin\winarchy.ps1'
        $inner = "Start-Process -FilePath '$($pwsh.Replace("'", "''"))' -WindowStyle Hidden -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','\`"$($cli.Replace("'", "''"))\`"','health','scan'"
        $items.Add([pscustomobject]@{
            Key = 'health'; TaskName = 'health'; LnkName = 'Winarchy health.lnk'
            Exe = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
            Arguments = "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -Command `"$inner`""
            Delay = 'PT3M'; Daily = $true
        })
    }

    # ShareX resident en tray (-silent: sin ventana principal) para que la primera
    # captura del día no pague también el cold-start del exe, solo el hotkey → -Action.
    $sharexExe = Get-WinarchyShareXExe
    if ($sharexExe) {
        $items.Add([pscustomobject]@{
            Key = 'sharex'; TaskName = 'sharex'; LnkName = 'Winarchy ShareX.lnk'
            Exe = $sharexExe
            Arguments = '-silent'
            Delay = 'PT0S'
        })
    }

    # Con la shell nativa AHK arranca directo: PowerShell tarda más de 10 s en el inicio de sesión y la shell ya lo relanza si falta.
    # Con YASB nadie lo vigila: va por el launcher scripts\Start-Ahk.ps1, que espera a la shell y reintenta.
    $ahkExe = Get-WinarchyAhkExe
    if ($ahkExe) {
        $ps = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
        $launcher = Join-Path $root 'scripts\Start-Ahk.ps1'
        $ahkScript = Join-Path $root 'config\ahk\winarchy.ahk'
        $direct = $shellExe -and (Get-WinarchyActiveBar) -eq 'native'
        $items.Add([pscustomobject]@{
            Key = 'ahk'; TaskName = 'ahk'; LnkName = 'Winarchy hotkeys.lnk'
            Exe = if ($direct) { $ahkExe } else { $ps }
            Arguments = if ($direct) { "`"$ahkScript`"" } else { "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$launcher`" -AhkExe `"$ahkExe`" -ScriptPath `"$ahkScript`"" }
            Delay = 'PT0S'
        })
    }

    $items
}

function Get-WinarchyTaskFullName {
    <# Nombre completo de la tarea en el árbol del Task Scheduler: \Winarchy\<name>. #>
    param([Parameter(Mandatory)][string]$TaskName)
    "\$script:WinarchyTaskFolder\$TaskName"
}

function Get-WinarchyTaskXml {
    <# Definición de cada tarea de \Winarchy, por nombre. Una consulta COM (~20 ms) en vez de un schtasks por tarea (~25 ms cada uno). #>
    $tasks = @{}
    try {
        $service = New-Object -ComObject Schedule.Service
        $service.Connect()
        foreach ($task in $service.GetFolder("\$script:WinarchyTaskFolder").GetTasks(1)) { $tasks[$task.Name] = $task.Xml }
    }
    catch { Write-Verbose "task folder: $($_.Exception.Message)" }   # sin la carpeta no hay tareas registradas
    $tasks
}

function Test-WinarchyTask {
    <# True si la tarea existe (vía schtasks /Query). #>
    param([Parameter(Mandatory)][string]$TaskName)
    $full = Get-WinarchyTaskFullName -TaskName $TaskName
    & schtasks.exe /Query /TN $full *> $null
    $LASTEXITCODE -eq 0
}

function Remove-WinarchyStartupShortcuts {
    <# Borra los .lnk legacy de Winarchy en la carpeta Startup. #>
    $startup = [Environment]::GetFolderPath('Startup')
    Remove-Item (Join-Path $startup 'Winarchy *.lnk') -Force -ErrorAction SilentlyContinue
}

function New-WinarchyStartupShortcut {
    <# Fallback: crea un .lnk en Startup para un componente. #>
    param([Parameter(Mandatory)][object]$Component)
    $startup = [Environment]::GetFolderPath('Startup')
    $shell = New-Object -ComObject WScript.Shell
    $lnk = $shell.CreateShortcut((Join-Path $startup $Component.LnkName))
    $lnk.TargetPath = $Component.Exe
    $lnk.Arguments = $Component.Arguments
    $lnk.Save()
}

function New-WinarchyTaskXml {
    <#
      XML de definición de tarea: trigger At-LogOn del usuario (delay por componente,
      ver Component.Delay), principal InteractiveToken + LeastPrivilege (sin elevar,
      solo sesión interactiva), MultipleInstancesPolicy IgnoreNew, sin límite de ejecución,
      prioridad Normal (4).
    #>
    param([Parameter(Mandatory)][object]$Component, [Parameter(Mandatory)][string]$User)
    $u = [System.Security.SecurityElement]::Escape($User)
    $cmd = [System.Security.SecurityElement]::Escape($Component.Exe)
    $arg = [System.Security.SecurityElement]::Escape($Component.Arguments)
    $delay = if ($Component.Delay) { $Component.Delay } else { 'PT0S' }
    $daily = if ($Component.PSObject.Properties['Daily']) {
        '<CalendarTrigger><StartBoundary>2026-01-01T13:00:00</StartBoundary><ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay></CalendarTrigger>'
    }
    @"
<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Winarchy autostart: $($Component.Key)</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>$u</UserId>
      <Delay>$delay</Delay>
    </LogonTrigger>$daily
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>$u</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>$cmd</Command>
      <Arguments>$arg</Arguments>
    </Exec>
  </Actions>
</Task>
"@
}

function Register-WinarchyAutostart {
    <#
      Registra el autostart de los componentes del stack como Scheduled Tasks At-LogOn del
      usuario actual, delay 0, sin elevar y solo en sesión interactiva. Migra borrando
      primero los .lnk legacy de Startup. Idempotente. Si el registro de una tarea
      falla, cae al .lnk en Startup para ese componente.
    #>
    Remove-WinarchyStartupShortcuts

    $user = "$env:USERDOMAIN\$env:USERNAME"
    $components = Get-WinarchyAutostartComponents
    if ($components.Count -eq 0) {
        Write-WinarchyWarn 'Autostart: no component is installed.'
        return
    }

    # El glifo de red solo lo lee YASB: con la barra nativa no queda ni la tarea ni el proceso.
    if ($components.TaskName -notcontains 'net-icon') { Remove-WinarchyNetIcon }

    foreach ($c in $components) {
        $xmlPath = Join-Path ([System.IO.Path]::GetTempPath()) "winarchy-task-$($c.TaskName).xml"
        try {
            Set-Content -Path $xmlPath -Value (New-WinarchyTaskXml -Component $c -User $user) -Encoding Unicode
            $full = Get-WinarchyTaskFullName -TaskName $c.TaskName
            & schtasks.exe /Create /TN $full /XML $xmlPath /F *> $null
            if ($LASTEXITCODE -ne 0) { throw "schtasks /Create exited with code $LASTEXITCODE" }
        }
        catch {
            if (Test-WinarchyTask -TaskName $c.TaskName) {
                Write-WinarchyWarn "Autostart $($c.Key): could not update the existing task ($($_.Exception.Message)); the previous one stays. If it was created elevated: schtasks /Delete /TN \$script:WinarchyTaskFolder\$($c.TaskName) /F (as admin) and retry."
                continue
            }
            Write-WinarchyWarn "Autostart $($c.Key): could not register the task ($($_.Exception.Message)); falling back to the Startup folder."
            try { New-WinarchyStartupShortcut -Component $c }
            catch { Write-WinarchyWarn "Autostart $($c.Key): the Startup folder fallback failed too: $($_.Exception.Message)" }
        }
        finally {
            Remove-Item $xmlPath -Force -ErrorAction SilentlyContinue
        }
    }
    Write-WinarchyOk "Autostart registered (scheduled tasks at logon): $($components.Key -join ', ')"
}

function Remove-WinarchyNetIcon {
    & schtasks.exe /Delete /TN (Get-WinarchyTaskFullName -TaskName 'net-icon') /F *> $null
    Get-CimInstance Win32_Process -Filter "Name = 'powershell.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like '*Start-NetIcon.ps1*' } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

function Unregister-WinarchyAutostart {
    <# Borra las Scheduled Tasks de Winarchy y los .lnk legacy de Startup. #>
    # Lista fija: Get-WinarchyAutostartComponents solo devuelve lo instalado, y la tarea de un
    # componente desinstalado seguiría lanzando algo que ya no existe.
    foreach ($taskName in 'komorebi', 'yasb', 'shell', 'window-slots', 'net-icon', 'health', 'sharex', 'ahk') {
        & schtasks.exe /Delete /TN (Get-WinarchyTaskFullName -TaskName $taskName) /F *> $null
    }
    Remove-WinarchyStartupShortcuts
}

function Get-WinarchyAutostartStatus {
    <#
      Estado del autostart por componente. Devuelve una hashtable Key -> bool
      (tarea registrada o .lnk de fallback presente).
    #>
    param([hashtable]$Tasks = (Get-WinarchyTaskXml))
    $startup = [Environment]::GetFolderPath('Startup')
    $status = @{}
    foreach ($c in Get-WinarchyAutostartComponents) {
        $hasTask = $Tasks.ContainsKey($c.TaskName)
        $hasLnk = Test-Path (Join-Path $startup $c.LnkName)
        $status[$c.Key] = ($hasTask -or $hasLnk)
    }
    $status
}
