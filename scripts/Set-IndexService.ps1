# Paso elevado de `winarchy index on|off`: instala, actualiza o borra el servicio WinarchyIndex.
param(
    [Parameter(Mandatory)][ValidateSet('on', 'off')][string]$Action,
    [string]$Source,
    [string]$Sha256,
    [string]$Sid,
    [Parameter(Mandatory)][string]$ErrorFile
)
$ErrorActionPreference = 'Stop'
$name = 'WinarchyIndex'
$parent = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Winarchy'
$dir = Join-Path $parent 'Index'

function Invoke-Sc {
    $out = & "$env:SystemRoot\System32\sc.exe" @args
    if ($LASTEXITCODE -ne 0) { throw "sc $($args[0]) failed ($LASTEXITCODE): $($out -join ' ')" }
}
function Get-IndexService { Get-Service -Name $name -ErrorAction SilentlyContinue }
function Stop-IndexService {
    $service = Get-IndexService
    if (-not $service) { return }
    $id = (Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\$name").ImagePath
    if ($service.Status -ne 'Stopped') {
        if ($service.Status -ne 'StopPending') { $service.Stop() }
        $service.WaitForStatus('Stopped', [timespan]::FromSeconds(90))
    }
    # el servicio figura detenido un instante antes de que el proceso suelte el ejecutable
    $exe = [regex]::Match($id, '^"([^"]+)"').Groups[1].Value
    Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($exe)) -ErrorAction SilentlyContinue | Where-Object Path -eq $exe | Wait-Process -Timeout 30
}
function Start-IndexService {
    $service = Get-IndexService
    $service.Start()
    $service.WaitForStatus('Running', [timespan]::FromSeconds(30))
    # un arranque que falla enseguida pasa primero por Running
    Start-Sleep -Seconds 2
    $service.Refresh()
    if ($service.Status -ne 'Running') { throw 'the service stopped right after starting (see data\index.log)' }
}

try {
    if ($Action -eq 'off') {
        Stop-IndexService
        if (Get-IndexService) { Invoke-Sc delete $name }
        if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
        if ((Test-Path -LiteralPath $parent) -and -not (Get-ChildItem -LiteralPath $parent -Force)) { Remove-Item -LiteralPath $parent }
        exit 0
    }
    if ($Sid -notmatch '^S-1-(5-21|12-1)(-\d+)+$') { throw "not a user: $Sid" }
    $null = New-Item -ItemType Directory -Path $dir -Force
    $exe = Join-Path $dir "winarchy-index-$($Sha256.Substring(0, 12).ToLowerInvariant()).exe"
    if (-not (Test-Path -LiteralPath $exe)) { Copy-Item -LiteralPath $Source -Destination $exe }
    # se verifica la copia, que ya nadie sin permisos puede cambiar
    if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $Sha256) {
        Remove-Item -LiteralPath $exe -Force
        throw 'SHA256 mismatch: not installed'
    }
    $command = "`"$exe`" service $Sid"
    $before = if (Get-IndexService) { (Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\$name").ImagePath }
    try {
        if ($before) { Stop-IndexService; Invoke-Sc config $name 'binPath=' $command }
        else { Invoke-Sc create $name 'binPath=' $command 'type=' own 'start=' auto 'DisplayName=' 'Winarchy file index' }
        Invoke-Sc description $name 'Finds files by name for the Winarchy menu and Files. It reads the file table of the internal disks and turns on the Windows change journal where it is off.'
        Invoke-Sc failure $name 'reset=' 3600 'actions=' 'restart/5000/restart/30000/restart/300000'
        Invoke-Sc failureflag $name 1
        Invoke-Sc privs $name SeChangeNotifyPrivilege
        Start-IndexService
    }
    catch {
        $failure = $_
        # volver atrás no puede tapar la causa ni cortarse a mitad
        try { Stop-IndexService } catch { }
        if ($before) {
            try { Invoke-Sc config $name 'binPath=' $before } catch { }
            try { if ((Get-IndexService).Status -eq 'Stopped') { (Get-IndexService).Start() } } catch { }
        }
        elseif (Get-IndexService) { try { Invoke-Sc delete $name } catch { } }
        if ($before -notlike "`"$exe`"*") { Remove-Item -LiteralPath $exe -Force -ErrorAction SilentlyContinue }
        throw $failure
    }
    Get-ChildItem -LiteralPath $dir -Filter 'winarchy-index-*.exe' | Where-Object FullName -ne $exe | Remove-Item -Force -ErrorAction SilentlyContinue
}
catch {
    Set-Content -LiteralPath $ErrorFile -Value $_.Exception.Message
    exit 1
}
