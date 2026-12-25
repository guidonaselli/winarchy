function Start-WinarchyFiles {
    param([string]$Path)

    $root = Get-WinarchyRoot
    $find = {
        @(
            (Join-Path $root 'state\bin\winarchy-files.exe'),
            (Join-Path $root 'files\target\release\winarchy-files.exe')
        ) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    }
    $exe = & $find
    if (-not $exe) {
        try { Install-WinarchyFilesRelease }
        catch { throw "winarchy-files.exe is not installed and the release download failed ($($_.Exception.Message)). Build it with: cargo build --release --manifest-path files/Cargo.toml" }
        $exe = & $find
    }
    if ($Path -and -not (Test-Path -LiteralPath $Path -PathType Container)) { throw "Folder not found: $Path" }

    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.UseShellExecute = $false
    $start.Environment['WINARCHY_FILES_THEME'] = Join-Path $root 'config\files\theme.json'
    $start.Environment['WINARCHY_FILES_SETTINGS'] = Join-Path (Get-WinarchyStateDir) 'files-settings.json'
    if ($Path) { $start.ArgumentList.Add((Resolve-Path -LiteralPath $Path).Path) }
    $null = [Diagnostics.Process]::Start($start)
}

function Get-WinarchyFilesRuntime {
    # el registro responde lo mismo que Get-AppxPackage sin cargar su módulo (~200 ms)
    param([string]$Repository = 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages')
    # solo los nombres: abrir una por una las claves de todos los paquetes tarda ~50 ms
    foreach ($package in (Get-Item -Path $Repository -ErrorAction SilentlyContinue)?.GetSubKeyNames()) {
        if ($package -match '^Microsoft\.WindowsAppRuntime\.2[^_]*_([\d.]+)_x64_' -and [version]$matches[1] -ge [version]'2.4') {
            [pscustomobject]@{ Version = $matches[1] }
        }
    }
}

function Install-WinarchyFilesRuntime {
    # winget publica el runtime 2.7 como "portable": baja el instalador de Microsoft, con su hash verificado, pero no lo ejecuta
    param([string]$Packages = (Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Packages'))
    $setup = Get-ChildItem -Path (Join-Path $Packages 'Microsoft.WindowsAppRuntime.2_*\windowsappruntimeinstall-x64.exe') -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $setup) { return }
    try {
        $process = Start-Process $setup.FullName -ArgumentList '--quiet' -WindowStyle Hidden -PassThru -ErrorAction Stop
        if (-not $process.WaitForExit(600000)) { throw 'it did not finish in 10 minutes' }
        if ($process.ExitCode -ne 0) { throw "it exited $($process.ExitCode)" }
    }
    catch { Write-WinarchyWarn "The Windows App Runtime installer failed: $($_.Exception.Message)" }
}

function Install-WinarchyFilesBinary {
    <# Copia un winarchy-files.exe a state\bin solo si su SHA256 coincide con el de versions.lock.toml; deja el anterior como .prev y lo restaura si la copia falla. #>
    param([Parameter(Mandatory)][string]$Source)
    $root = Get-WinarchyRoot
    $lock = Import-WinarchyToml -Path (Join-Path $root 'versions.lock.toml')
    $expected = $lock['files']?['sha256']
    if (-not $expected) { throw 'versions.lock.toml has no [files] sha256 pinned: nothing to verify against.' }
    $actual = (Get-FileHash -Path $Source -Algorithm SHA256).Hash
    if ($actual -ne $expected.ToUpperInvariant()) {
        throw "winarchy-files.exe SHA256 mismatch (expected $expected, got $actual): not installed."
    }
    $dest = Join-Path (Join-Path (Get-WinarchyStateDir) 'bin') 'winarchy-files.exe'
    New-Item -ItemType Directory -Path (Split-Path $dest -Parent) -Force | Out-Null
    $prev = "$dest.prev"
    if (Test-Path $dest) { Copy-Item -Path $dest -Destination $prev -Force }
    try { Copy-Item -Path $Source -Destination $dest -Force -ErrorAction Stop }
    catch {
        if (Test-Path $prev) { Copy-Item -Path $prev -Destination $dest -Force }
        throw
    }
}

function Restore-WinarchyFilesPrevious {
    <# Vuelve al winarchy-files.exe anterior (.prev) e intercambia ambos para poder rehacer el cambio. #>
    $dest = Join-Path (Join-Path (Get-WinarchyStateDir) 'bin') 'winarchy-files.exe'
    $prev = "$dest.prev"
    if (-not (Test-Path -LiteralPath $prev)) { throw 'No previous winarchy-files.exe to roll back to.' }
    if (Get-Process -Name 'winarchy-files' -ErrorAction SilentlyContinue) { throw 'Close every Files window before rolling back.' }
    $swap = "$dest.swap"
    if (Test-Path -LiteralPath $dest) { Move-Item -LiteralPath $dest -Destination $swap -Force }
    try { Move-Item -LiteralPath $prev -Destination $dest -Force }
    catch {
        if (Test-Path -LiteralPath $swap) { Move-Item -LiteralPath $swap -Destination $dest -Force }
        throw
    }
    if (Test-Path -LiteralPath $swap) { Move-Item -LiteralPath $swap -Destination $prev -Force }
}

function Update-WinarchyFiles {
    <# Migración de update --self: solo si Files ya se había instalado desde un release. #>
    $root = Get-WinarchyRoot
    $exe = Join-Path $root 'state\bin\winarchy-files.exe'
    if (-not (Test-Path -LiteralPath $exe)) { return }
    $pin = (Import-WinarchyToml -Path (Join-Path $root 'versions.lock.toml'))['files']?['sha256']
    if (-not $pin -or (Get-FileHash $exe -Algorithm SHA256).Hash -eq $pin.ToUpperInvariant()) { return }
    # con Files abierto la copia falla después de pisar el .prev
    # `update --self` sin commits nuevos no vuelve a correr la migración: el reintento es install.ps1
    $retry = 'run .\install.ps1 -SkipPackages in the Winarchy folder'
    if (Get-Process -Name 'winarchy-files' -ErrorAction SilentlyContinue | Where-Object Path -eq $exe) {
        Write-WinarchyWarn "Files is open, so it was not updated. Close every Files window and $retry"
        return
    }
    try { Install-WinarchyFilesRelease }
    catch { Write-WinarchyWarn "Could not update Files ($($_.Exception.Message)). To retry, $retry" }
}

function Install-WinarchyFilesRelease {
    $url = "https://github.com/$script:WinarchyRepo/releases/download/v$((Get-WinarchyVersion).Version)/winarchy-files.exe"
    $tmp = Join-Path ([IO.Path]::GetTempPath()) "winarchy-files-$([guid]::NewGuid().ToString('N')).exe"
    try {
        Invoke-WebRequest -Uri $url -OutFile $tmp -UseBasicParsing -ErrorAction Stop
        Install-WinarchyFilesBinary -Source $tmp
    }
    finally { Remove-Item $tmp -Force -ErrorAction SilentlyContinue }
}
