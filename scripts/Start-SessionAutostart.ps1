# Start-SessionAutostart.ps1 — lo que Explorer hace al iniciar sesión y la shell de Winarchy no:
# ejecutar Run/RunOnce (HKCU y HKLM) y las carpetas Startup, respetando StartupApproved.
# Una vez por inicio de sesión (-Identity); no relanza lo que ya corre.
param([Parameter(Mandatory)][string]$Identity, [int]$WaitSeconds = 8)

$ErrorActionPreference = 'Continue'
$root = Split-Path $PSScriptRoot -Parent
$sessionId = [Diagnostics.Process]::GetCurrentProcess().SessionId
$done = Join-Path $root "state\session-autostart-$sessionId"
if ((Test-Path -LiteralPath $done) -and ((Get-Content -LiteralPath $done -Raw).Trim() -eq $Identity)) { return }
New-Item -ItemType Directory -Path (Split-Path $done) -Force | Out-Null
Set-Content -LiteralPath $done -Value $Identity -Encoding ASCII
# después de komorebi, para que cada ventana nazca en su lugar; sin komorebi se arranca igual
$deadline = (Get-Date).AddSeconds($WaitSeconds)
while ((Get-Date) -lt $deadline -and -not ((Get-Process -Name komorebi -ErrorAction SilentlyContinue) -and
        (Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA 'komorebi\komorebi.sock')))) { Start-Sleep -Milliseconds 200 }

$log = Join-Path $root 'state\session-autostart.log'
if ((Test-Path $log) -and (Get-Item $log).Length -gt 512KB) { Move-Item $log "$log.1" -Force -ErrorAction SilentlyContinue }
function Write-Log($text) { Add-Content -LiteralPath $log -Value ('{0} {1}' -f (Get-Date -Format s), $text) }

function Get-Disabled([string]$hive, [string]$sub, [string]$name) {
    $key = "${hive}:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\$sub"
    $bytes = (Get-ItemProperty -LiteralPath $key -Name $name -ErrorAction SilentlyContinue).$name
    [bool]($bytes -and ($bytes[0] -band 1))
}

# Parte una línea de comando como CreateProcess: entre comillas, o el prefijo más corto que exista (rutas con espacios sin comillas).
function Split-Command([string]$command) {
    $text = [Environment]::ExpandEnvironmentVariables($command.Trim())
    if ($text -match '^"([^"]+)"\s*(.*)$') { return [pscustomobject]@{ File = $matches[1]; Arguments = $matches[2] } }
    $words = $text -split ' '
    for ($n = 1; $n -le $words.Count; $n++) {
        $candidate = ($words[0..($n - 1)] -join ' ')
        foreach ($path in @($candidate, "$candidate.exe")) {
            if (Test-Path -LiteralPath $path -PathType Leaf) { return [pscustomobject]@{ File = $path; Arguments = ($words[$n..($words.Count)] -join ' ').Trim() } }
        }
    }
    # un nombre suelto (rundll32.exe, cmd) se busca en el PATH, como CreateProcess
    $found = if ($words[0] -notmatch '[\\/]') { Get-Command -Name $words[0] -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1 }
    if ($found) { return [pscustomobject]@{ File = $found.Source; Arguments = ($words[1..($words.Count)] -join ' ').Trim() } }
    [pscustomobject]@{ File = $text; Arguments = '' }
}

$entries = [System.Collections.Generic.List[object]]::new()
foreach ($spec in @(
    @{ Hive = 'HKCU'; Path = 'Software\Microsoft\Windows\CurrentVersion\Run'; Approved = 'Run'; Once = $false },
    @{ Hive = 'HKLM'; Path = 'Software\Microsoft\Windows\CurrentVersion\Run'; Approved = 'Run'; Once = $false },
    @{ Hive = 'HKLM'; Path = 'Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run'; Approved = 'Run32'; Once = $false },
    @{ Hive = 'HKCU'; Path = 'Software\Microsoft\Windows\CurrentVersion\RunOnce'; Approved = $null; Once = $true },
    @{ Hive = 'HKLM'; Path = 'Software\Microsoft\Windows\CurrentVersion\RunOnce'; Approved = $null; Once = $true }
)) {
    $key = "$($spec.Hive):\$($spec.Path)"
    $props = (Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue).PSObject.Properties | Where-Object { $_.Name -notmatch '^PS' }
    foreach ($p in $props) {
        if ($spec.Approved -and (Get-Disabled $spec.Hive $spec.Approved $p.Name)) { Write-Log "skip disabled: $($p.Name)"; continue }
        $entries.Add([pscustomobject]@{ Name = $p.Name; Command = [string]$p.Value; Key = $key; Once = $spec.Once })
    }
}
foreach ($spec in @(
    @{ Hive = 'HKCU'; Dir = [Environment]::GetFolderPath('Startup') },
    @{ Hive = 'HKLM'; Dir = [Environment]::GetFolderPath('CommonStartup') }
)) {
    if (-not (Test-Path -LiteralPath $spec.Dir)) { continue }
    foreach ($f in Get-ChildItem -LiteralPath $spec.Dir -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -ne 'desktop.ini' }) {
        if (Get-Disabled $spec.Hive 'StartupFolder' $f.Name) { Write-Log "skip disabled: $($f.Name)"; continue }
        $entries.Add([pscustomobject]@{ Name = $f.Name; Command = $f.FullName; Key = $null; Once = $false })
    }
}

$elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$running = @{}
# solo cuenta lo de esta sesión: un servicio con el mismo nombre (p. ej. Everything en la sesión 0) no es el cliente del usuario
foreach ($p in Get-Process -ErrorAction SilentlyContinue | Where-Object SessionId -eq $sessionId) { $running[$p.ProcessName.ToLowerInvariant()] = $true }
$launched = 0
foreach ($e in $entries) {
    $cmd = Split-Command $e.Command
    $exeName = [IO.Path]::GetFileNameWithoutExtension($cmd.File)
    # un host de scripts corriendo no dice nada sobre esta entrada
    if ($cmd.File -notmatch '\.lnk$' -and $exeName -and $exeName -notin 'cmd', 'powershell', 'pwsh', 'rundll32', 'wscript', 'mshta' -and $running.ContainsKey($exeName.ToLowerInvariant())) { Write-Log "already running: $($e.Name)"; continue }
    try {
        if (-not (Test-Path -LiteralPath $cmd.File)) { Write-Log "missing target: $($e.Name): $($cmd.File)"; continue }
        # RunOnce se borra antes de correr; si no se puede (HKLM sin elevar) no se corre, o volvería en cada sesión
        if ($e.Once -and $e.Key -like 'HKLM:*' -and -not $elevated) { Write-Log "skip HKLM RunOnce (needs elevation): $($e.Name)"; continue }
        if ($e.Once) { Remove-ItemProperty -LiteralPath $e.Key -Name $e.Name -ErrorAction Stop }
        $start = @{ FilePath = $cmd.File; WorkingDirectory = (Split-Path $cmd.File) }
        if ($cmd.Arguments) { $start.ArgumentList = $cmd.Arguments }
        Start-Process @start
        Write-Log "started: $($e.Name)"
        # de a cuatro: arrancar todo junto satura el disco y esperar tras cada app demoraba a las últimas
        if (++$launched % 4 -eq 0) { Start-Sleep -Milliseconds 400 }
    }
    catch { Write-Log "failed: $($e.Name): $($_.Exception.Message)" }
}
