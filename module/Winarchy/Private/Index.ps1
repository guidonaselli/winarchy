$script:WinarchyIndexService = 'HKLM:\SYSTEM\CurrentControlSet\Services\WinarchyIndex'

function Get-WinarchyIndexState {
    <# State: Off, Stopped, Starting (nadie contesta todavía), Reading (algún disco sin leer) o Ready. #>
    param([string]$ServiceKey = $script:WinarchyIndexService)
    $image = (Get-ItemProperty -LiteralPath $ServiceKey -ErrorAction SilentlyContinue)?.ImagePath
    $parts = [regex]::Match("$image", '^"([^"]+)" service (\S+)$')
    if (-not $parts.Success) { return [pscustomobject]@{ State = 'Off'; Exe = $null; Sid = $null; Volumes = @() } }
    $exe = $parts.Groups[1].Value
    $state = 'Stopped'; $volumes = @()
    if ((Get-Service WinarchyIndex -ErrorAction SilentlyContinue)?.Status -eq 'Running') {
        $lines = @(& $exe status 2>$null)
        $state = 'Starting'
        if ($LASTEXITCODE -eq 0) {
            $volumes = @($lines | ForEach-Object { $label, $health, $entries = $_ -split "`t"; [pscustomobject]@{ Label = $label; Health = $health; Entries = [long]$entries } })
            $state = if ($volumes -and $volumes.Health -notcontains 'reading') { 'Ready' } else { 'Reading' }
        }
    }
    [pscustomobject]@{ State = $state; Exe = $exe; Sid = $parts.Groups[2].Value; Volumes = $volumes }
}

function Invoke-WinarchyIndexElevated {
    param([Parameter(Mandatory)][string[]]$Arguments)
    $errorFile = Join-Path ([IO.Path]::GetTempPath()) "winarchy-index-$([guid]::NewGuid().ToString('N')).err"
    $script = Join-Path (Get-WinarchyRoot) 'scripts\Set-IndexService.ps1'
    $quoted = @($script) + $Arguments + '-ErrorFile' + $errorFile | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }
    $exe = (Get-Process -Id $PID).Path
    try {
        $verb = if (Test-WinarchyElevated) { @{} } else { @{ Verb = 'RunAs' } }
        $process = Start-Process $exe @verb -PassThru -WindowStyle Hidden -ArgumentList (@('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File') + $quoted)
    }
    catch { throw [OperationCanceledException]::new("The administrator prompt was declined or failed: $($_.Exception.Message)") }
    try {
        if (-not $process.WaitForExit(240000)) { throw 'The administrator step did not finish; check it with: winarchy index status' }
        if ($process.ExitCode -ne 0) {
            throw $(if (Test-Path -LiteralPath $errorFile) { (Get-Content -LiteralPath $errorFile -Raw).Trim() } else { "exit code $($process.ExitCode)" })
        }
    }
    finally { Remove-Item -LiteralPath $errorFile -Force -ErrorAction SilentlyContinue }
}

function Enable-WinarchyIndex {
    <# Instala o actualiza el servicio. -Source instala una compilación propia, sin comparar con el Release. #>
    param([string]$Source)
    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $pin = if ($Source) { (Get-FileHash -LiteralPath $Source -Algorithm SHA256).Hash }
    else { (Import-WinarchyToml -Path (Join-Path (Get-WinarchyRoot) 'versions.lock.toml'))['index']?['sha256'] }
    if (-not $pin) { throw 'versions.lock.toml has no [index] sha256 pinned: nothing to verify against.' }
    $now = Get-WinarchyIndexState
    $current = $now.State -notin 'Off', 'Stopped' -and $now.Sid -eq $sid -and (Get-FileHash -LiteralPath $now.Exe -Algorithm SHA256 -ErrorAction SilentlyContinue).Hash -eq $pin
    if (-not $current) {
        $tmp = $null
        try {
            if (-not $Source) {
                $Source = $tmp = Join-Path ([IO.Path]::GetTempPath()) "winarchy-index-$([guid]::NewGuid().ToString('N')).exe"
                Invoke-WebRequest -Uri "https://github.com/$script:WinarchyRepo/releases/download/v$((Get-WinarchyVersion).Version)/winarchy-index.exe" -OutFile $tmp -UseBasicParsing -ErrorAction Stop
            }
            Write-WinarchyInfo 'The file index is a Windows service: accept the Windows prompt (UAC).'
            Invoke-WinarchyIndexElevated -Arguments '-Action', 'on', '-Source', (Resolve-Path -LiteralPath $Source).Path, '-Sha256', $pin, '-Sid', $sid
        }
        finally { if ($tmp) { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue } }
    }
    Set-WinarchyFileAtomic -Path (Join-Path (Get-WinarchyStateDir) 'index') -Value 'on'
}

function Disable-WinarchyIndex {
    if ((Get-WinarchyIndexState).State -ne 'Off') { Invoke-WinarchyIndexElevated -Arguments '-Action', 'off' }
    Set-WinarchyFileAtomic -Path (Join-Path (Get-WinarchyStateDir) 'index') -Value 'off'
}

function Update-WinarchyIndex {
    <# install.ps1 y update --self: lo deja al día salvo que la persona lo haya apagado o rechazado. #>
    $choice = Join-Path (Get-WinarchyStateDir) 'index'
    if ((Test-Path -LiteralPath $choice) -and (Get-Content -LiteralPath $choice -Raw).Trim() -eq 'off') { return }
    try { Enable-WinarchyIndex }
    catch [OperationCanceledException] {
        if ((Get-WinarchyIndexState).State -ne 'Off') {
            Write-WinarchyWarn 'The file index keeps its previous version. Update it with: winarchy index on'
            return
        }
        # preguntar de nuevo en cada actualización sería insistir: el menú y doctor ofrecen activarlo
        Set-WinarchyFileAtomic -Path $choice -Value 'off'
        Write-WinarchyWarn 'File search is off. Turn it on with: winarchy index on'
    }
    catch { Write-WinarchyWarn "The file index was not updated: $($_.Exception.Message) Retry with: winarchy index on" }
}
