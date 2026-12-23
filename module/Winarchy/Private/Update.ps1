# Update.ps1 — `winarchy update`: actualiza SOLO lo que Winarchy declara; core solo con --core

# Componentes pinneados: no los toca `winarchy update`, solo `--core`. Flow y AHK están acá
# porque el stack depende de su comportamiento (ToggleFlow, dueño único de hotkeys) y un
# major suyo no debe entrar sin que alguien mire el changelog.
$script:CoreWingetIds = @{
    'LGUG2Z.komorebi'             = 'komorebi'
    'AmN.yasb'                    = 'yasb'
    'Flow-Launcher.Flow-Launcher' = 'flow'
    'AutoHotkey.AutoHotkey'       = 'ahk'
    'wez.wezterm'                 = 'wezterm'
    'voidtools.Everything'        = 'everything'
}

function Get-WinarchyCoreVersions {
    <# id de winget -> versión fijada en [core] de versions.lock.toml. #>
    param([Parameter(Mandatory)][hashtable]$Lock)
    $versions = @{}
    foreach ($id in $script:CoreWingetIds.Keys) { $versions[$id] = $Lock['core'][$script:CoreWingetIds[$id]] }
    $versions
}

function Get-WinarchyInstalledVersion {
    <# Versión instalada de un paquete de winget; $null si no está instalado. #>
    param([Parameter(Mandatory)][string]$Id)
    foreach ($line in (winget list --id $Id --exact --source winget --accept-source-agreements 2>$null)) {
        if ("$line" -match "(^|\s)$([regex]::Escape($Id))\s+(\S+)") { return $Matches[2] }
    }
}

function Test-WinarchyVersionBelow {
    <# True si $Installed es una versión numérica menor que $Pinned. #>
    param([string]$Installed, [string]$Pinned)
    $a = $null; $b = $null
    [version]::TryParse(($Installed -replace '[^\d.].*$'), [ref]$a) -and
        [version]::TryParse(($Pinned -replace '[^\d.].*$'), [ref]$b) -and $a -lt $b
}

function Get-WinarchyDeclaredWingetIds {
    <# IDs de winget que Winarchy declara en versions.lock.toml. #>
    param([Parameter(Mandatory)][hashtable]$Lock)
    if (-not $Lock.ContainsKey('winget')) { return }
    $Lock['winget'].Keys | Sort-Object
}

function Get-WinarchyNewestYasb {
    <# YASB 3 no lee la config de YASB 2 que genera Winarchy: la más nueva de 2.x. #>
    winget show --id AmN.yasb --exact --source winget --versions --accept-source-agreements 2>$null |
        ForEach-Object { "$_".Trim() } | Where-Object { $_ -match '^2(\.\d+)+$' } | Sort-Object { [version]$_ } | Select-Object -Last 1
}

function Update-WinarchyWingetPackage {
    <# Actualiza un paquete; estado según el código de salida de winget. #>
    param([Parameter(Mandatory)][string]$Id)
    $version = @()
    if ($Id -eq 'AmN.yasb') {
        $newest = Get-WinarchyNewestYasb
        if (-not $newest) { return [pscustomobject]@{ Id = $Id; Status = 'failed'; Output = 'winget did not list the 2.x versions' } }
        $version = '--version', $newest
    }
    $out = winget upgrade --id $Id --exact --source winget --silent @version `
        --accept-package-agreements --accept-source-agreements 2>&1 | Out-String
    $status = switch ($LASTEXITCODE) {
        { $_ -in 0, -1978334967 } { 'updated' }
        -1978335189 { 'current' }
        -1978335212 { 'missing' }
        default { 'failed' }
    }
    [pscustomobject]@{ Id = $Id; Status = $status; Output = $out.Trim() }
}

# Apps de usuario (nunca komorebi, shell, Explorer ni terminales) que winget no puede
# actualizar mientras corren: se cierran, se reintenta y se relanzan.
$script:WingetRetryApps = @{ 'ShareX.ShareX' = @{ Process = 'ShareX'; Arguments = '-silent' } }

function Update-WinarchyWingetPackageRestarting {
    <# Como Update-WinarchyWingetPackage, pero si falla con la app corriendo la cierra,
       reintenta una vez y la relanza. #>
    param([Parameter(Mandatory)][string]$Id)
    $result = Update-WinarchyWingetPackage -Id $Id
    $app = $script:WingetRetryApps[$Id]
    if ($result.Status -ne 'failed' -or -not $app) { return $result }
    $procs = @(Get-Process -Name $app.Process -ErrorAction SilentlyContinue)
    if ($procs.Count -eq 0) { return $result }
    $exe = $procs.Path | Where-Object { $_ } | Select-Object -First 1
    Write-WinarchyInfo "$Id is running: closing it to update, then restarting it."
    $procs | ForEach-Object { $null = $_.CloseMainWindow() }
    $procs | Wait-Process -Timeout 5 -ErrorAction SilentlyContinue
    # shortcut: una app de bandeja sin ventana ignora CloseMainWindow; se la termina tras 5 s
    $procs | Where-Object { -not $_.HasExited } | Stop-Process -Force -ErrorAction SilentlyContinue
    try { $result = Update-WinarchyWingetPackage -Id $Id }
    finally { if ($exe -and (Test-Path $exe)) { Start-Process $exe -ArgumentList $app.Arguments } }
    $result
}

function Update-WinarchyAllManagers {
    <# `winarchy update --all`: lo que Winarchy no declara. Devuelve los gestores que fallaron. #>
    Write-WinarchyInfo 'Updating everything else (--all): winget (pins respected), scoop, choco...'
    $failed = @()
    # | Out-Host: la salida de los gestores no debe mezclarse con el valor devuelto
    winget upgrade --all --source winget --silent --accept-package-agreements --accept-source-agreements | Out-Host
    if ($LASTEXITCODE -notin 0, -1978335189) { $failed += 'winget' }
    if (Get-Command scoop -ErrorAction SilentlyContinue) {
        scoop update | Out-Host
        scoop update * | Out-Host
        if ($LASTEXITCODE -ne 0) { $failed += 'scoop' }
    }
    if (Get-Command choco -ErrorAction SilentlyContinue) {
        $admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrator')
        if ($admin) {
            choco upgrade all -y | Out-Host
            $code = $LASTEXITCODE
        }
        else {
            # Solo choco corre elevado, en un hijo con su prompt de UAC: Winarchy no se eleva.
            try {
                $child = Start-Process (Get-Process -Id $PID).Path -Verb RunAs -PassThru -ArgumentList @(
                    '-NoProfile', '-Command', 'choco upgrade all -y; exit $LASTEXITCODE')
                if ($child.WaitForExit(1800000)) { $code = $child.ExitCode }
                else { Write-WinarchyWarn 'choco did not finish in 30 minutes; leaving it running.'; $code = 1 }
            }
            catch { Write-WinarchyWarn "choco skipped: elevation was declined ($($_.Exception.Message))."; $code = 0 }
        }
        if ($code -ne 0) { $failed += 'choco' }
    }
    $failed
}

function Invoke-WinarchyUpdate {
    param([switch]$Core, [switch]$Self, [switch]$All)
    if ($All -and ($Core -or $Self)) { throw '--all cannot be combined with --core or --self.' }
    if ($Self) { Invoke-WinarchySelfUpdate; return }
    $lockPath = Join-Path (Get-WinarchyRoot) 'versions.lock.toml'
    $lock = Import-WinarchyToml -Path $lockPath

    $ids = if ($Core) { @($script:CoreWingetIds.Keys | Where-Object { $_ -ne 'AmN.yasb' -or (Get-Command yasbc -ErrorAction SilentlyContinue) } | Sort-Object) }
           else { @(
               Get-WinarchyDeclaredWingetIds -Lock $lock | Where-Object { -not $script:CoreWingetIds.ContainsKey($_) }
               # los opcionales se actualizan solo si están instalados
               $lock['winget-optional'].Keys | Where-Object { -not $script:CoreWingetIds.ContainsKey($_) -and (Get-WinarchyInstalledVersion -Id $_) }
           ) }

    if ($Core) { Write-WinarchyInfo 'Updating CORE components (pinned; review the changelogs)...' }
    else { Write-WinarchyInfo 'Updating the packages Winarchy declares (core excluded)...' }

    $results = foreach ($id in $ids) {
        if ($Core) { winget pin remove --id $id --exact --source winget 2>$null | Out-Null }
        $result = Update-WinarchyWingetPackageRestarting -Id $id
        if ($Core) { winget pin add --id $id --exact --source winget 2>$null | Out-Null }
        Write-Host ("  {0,-12} {1}" -f $result.Status, $id)
        $result
    }
    $results = @($results)

    $flowPlugins = if ($Core) { 0 } else { Update-WinarchyFlowPlugins }

    $scoopUpdated = 0
    # con --all, `scoop update *` ya cubre las declaradas
    if (-not $Core -and -not $All -and $lock.ContainsKey('scoop') -and (Get-Command scoop -ErrorAction SilentlyContinue)) {
        # Solo las apps que Winarchy declara. `scoop update *` actualizaba todo lo que
        # tuvieras instalado con scoop (ffmpeg, 7zip, lo que sea), que no es asunto nuestro.
        $listed = scoop list 2>$null | Out-String
        $targets = @($lock['scoop'].Keys | Where-Object { $listed -match "(?m)^\s*$([regex]::Escape($_))\s" })
        if ($targets.Count -gt 0) {
            Write-WinarchyInfo "Updating scoop packages declared by Winarchy: $($targets -join ', ')"
            scoop update @targets
            $scoopUpdated = $targets.Count
        }
    }

    # Los fallos se reportan: antes se perdían en la salida de winget y un paquete que no
    # se actualizó (típicamente por estar corriendo) pasaba desapercibido.
    $failed = @($results | Where-Object { $_.Status -eq 'failed' })
    $allFailed = if ($All) { @(Update-WinarchyAllManagers) } else { @() }
    $missing = @($results | Where-Object { $_.Status -eq 'missing' })
    foreach ($f in $failed) {
        Write-WinarchyErr "$($f.Id): update failed. If the app is running, close it and retry — the installer cannot replace files in use."
    }
    # "missing" solo significa que winget no lo administra: varias de estas herramientas
    # pueden venir de scoop, y ahí las actualiza el paso de scoop de más abajo. Avisar
    # "no instalado" sería un falso positivo — `winarchy doctor` es quien verifica
    # presencia real, por comando y no por gestor.
    foreach ($m in $missing) {
        Write-WinarchyInfo "$($m.Id): not managed by winget here (installed from another source, or absent — check with: winarchy doctor)."
    }

    if ($Core) {
        Update-WinarchyLockfile -LockPath $lockPath
        Write-WinarchyOk 'Core updated and versions.lock.toml rewritten. Verify with `winarchy doctor`.'
        return
    }

    # Aviso de updates core disponibles, sin aplicarlos. `winget upgrade` oculta los
    # paquetes pinneados, por eso se consulta cada uno con `winget show`.
    foreach ($id in ($script:CoreWingetIds.Keys | Where-Object { $_ -ne 'AmN.yasb' -or (Get-Command yasbc -ErrorAction SilentlyContinue) } | Sort-Object)) {
        $latest = if ($id -eq 'AmN.yasb') { Get-WinarchyNewestYasb } elseif ((winget show --id $id --exact --source winget 2>$null | Out-String) -match '(?m)^Version:\s*(.+)$') { $Matches[1].Trim() } else { $null }
        $pinned = $lock['core'][$script:CoreWingetIds[$id]]
        if ($latest -and $pinned -and $latest -ne $pinned) {
            Write-WinarchyWarn "Core update available for ${id}: $pinned -> $latest. Apply it with: winarchy update --core"
        }
    }
    Write-WinarchyUpdateNotice | Out-Null
    $updated = @($results | Where-Object { $_.Status -eq 'updated' }).Count
    foreach ($m in $allFailed) { Write-WinarchyErr "--all: $m reported errors; run it directly to see why." }
    $failedCount = $failed.Count + $allFailed.Count
    $summary = "$updated winget package(s) updated$(if ($scoopUpdated) { ", $scoopUpdated scoop app(s) checked" })$(if ($flowPlugins) { ", $flowPlugins Flow plugin(s) updated" })."
    if ($failedCount -gt 0) { Write-WinarchyErr "Update finished with $failedCount failure(s); $summary" }
    else { Write-WinarchyOk "Update complete: $summary" }
}

function Update-WinarchyLockfile {
    param([Parameter(Mandatory)][string]$LockPath)
    $versions = @{}
    foreach ($id in $script:CoreWingetIds.Keys) {
        $out = winget list --id $id --exact --source winget 2>$null | Out-String
        # semver, o el versionado por fecha de WezTerm (20240203-110809-5046fc22)
        if ($out -match '(\d{8}-\d{6}-[0-9a-f]+|\d+\.\d+\.\d+(\.\d+)?)') { $versions[$script:CoreWingetIds[$id]] = $Matches[1] }
    }
    if ($versions.Count -eq 0) { Write-WinarchyWarn 'Could not read installed versions; lockfile unchanged.'; return }
    $content = Get-Content $LockPath -Raw -Encoding UTF8
    foreach ($name in $versions.Keys) {
        $content = [regex]::Replace($content, "(?m)^$name\s*=\s*`"[^`"]*`"", "$name = `"$($versions[$name])`"")
    }
    Set-Content -Path $LockPath -Value $content -Encoding UTF8 -NoNewline
}

$script:WinarchyFlowPluginsManifestUrl = 'https://raw.githubusercontent.com/Flow-Launcher/Flow.Launcher.PluginsManifest/main/plugins.json'

function Get-WinarchyFlowPluginUpdates {
    <# Plugins instalados con versión más nueva en el manifest oficial de Flow. #>
    param([object[]]$Installed = @(), [object[]]$Manifest = @())
    foreach ($p in $Installed) {
        $m = $Manifest | Where-Object { $_.ID -eq $p.ID } | Select-Object -First 1
        $have = $null; $latest = $null
        if ($m -and [version]::TryParse($p.Version, [ref]$have) -and [version]::TryParse($m.Version, [ref]$latest) -and $latest -gt $have) {
            [pscustomobject]@{ ID = $p.ID; Name = $p.Name; Dir = $p.Dir; From = $p.Version; To = $m.Version; Url = $m.UrlDownload }
        }
    }
}

function Update-WinarchyFlowPlugins {
    <# Actualiza los plugins de usuario de Flow (%APPDATA%\FlowLauncher\Plugins) desde el
       manifest oficial, con snapshot previo. Devuelve la cantidad actualizada. #>
    $pluginsDir = Join-Path "$env:APPDATA\FlowLauncher" 'Plugins'
    if (-not (Test-Path $pluginsDir)) { return 0 }
    $installed = @(Get-ChildItem $pluginsDir -Directory | ForEach-Object {
        $json = Join-Path $_.FullName 'plugin.json'
        if (Test-Path $json) {
            $j = Read-WinarchyFlowPlugin $json
            if ($j) { [pscustomobject]@{ ID = $j.ID; Name = $j.Name; Version = $j.Version; Dir = $_.FullName } }
        }
    })
    try { $manifest = Invoke-RestMethod -Uri $script:WinarchyFlowPluginsManifestUrl -TimeoutSec 30 }
    catch {
        Write-WinarchyWarn "Flow plugins: could not read the official manifest ($($_.Exception.Message))."
        return 0
    }
    $staged = @(foreach ($u in @(Get-WinarchyFlowPluginUpdates -Installed $installed -Manifest $manifest)) {
        $tmp = Join-Path ([System.IO.Path]::GetTempPath()) "winarchy-flow-plugin-$([guid]::NewGuid())"
        try {
            Invoke-WebRequest -Uri $u.Url -OutFile "$tmp.zip" -UseBasicParsing
            Expand-Archive -Path "$tmp.zip" -DestinationPath $tmp -Force
            $root = Get-ChildItem $tmp -Recurse -Filter plugin.json | Select-Object -First 1
            if (-not $root) { throw 'plugin.json not found in the release zip' }
            $u | Add-Member -NotePropertyName Source -NotePropertyValue $root.DirectoryName -PassThru |
                Add-Member -NotePropertyName Tmp -NotePropertyValue $tmp -PassThru
        }
        catch { Write-WinarchyErr "Flow plugin $($u.Name): update to $($u.To) failed ($($_.Exception.Message))." }
        finally { Remove-Item "$tmp.zip" -Force -ErrorAction SilentlyContinue }
    })
    if (-not $staged) { return 0 }
    New-WinarchySnapshot -Label 'flow-plugins' -Path @($staged.Dir) | Out-Null
    Save-WinarchyFlowSettings -WhileStopped {
        foreach ($u in $staged) {
            # el nuevo entra primero: si el Move falla, el plugin viejo sigue en su lugar
            Move-Item $u.Source (Join-Path $pluginsDir ("$($u.Name)-$($u.To)" -replace '[\\/:*?"<>|]', '_'))
            Remove-Item $u.Dir -Recurse -Force
            Remove-Item $u.Tmp -Recurse -Force -ErrorAction SilentlyContinue
            Write-Host ("  {0,-12} Flow plugin {1} {2} -> {3}" -f 'updated', $u.Name, $u.From, $u.To)
        }
    }
    $staged.Count
}
