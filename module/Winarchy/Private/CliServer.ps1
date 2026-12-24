# CliServer.ps1 — winarchy.exe y el servidor que contesta sus comandos sin arrancar otro PowerShell

$script:CliLoggedCommands = 'theme', 'background', 'reload', 'layout', 'bar', 'taskbar', 'update', 'game-mode', 'mode', 'rules', 'shell', 'uwphost', 'accent', 'heal-monitors', 'harden', 'panic'

function Invoke-WinarchyCommand {
    <# Un comando con su registro y su código de salida: lo usan bin\winarchy.ps1 y CliServer.cs. #>
    param([Parameter(ValueFromRemainingArguments)][string[]]$Arguments)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    try {
        Invoke-Winarchy @Arguments
        # quedan registrados los comandos que cambian algo; de los demás, solo los fallos
        if ($Arguments -and $Arguments[0] -in $script:CliLoggedCommands) {
            Write-WinarchyLog "OK $Arguments ($($clock.ElapsedMilliseconds) ms)"
        }
    }
    catch {
        Write-WinarchyLog "FAIL $Arguments @ $($_.ScriptStackTrace)"
        Write-WinarchyErr $_.Exception.Message
        exit 1
    }
}

function Start-WinarchyCliServer {
    <# Lo deja atendiendo en un hilo de este proceso; quien llama guarda lo que devuelve. #>
    param([Parameter(Mandatory)][string]$Log)
    $server = [powershell]::Create()
    $null = $server.AddScript({
            param($Source, $Root, $Log)
            try {
                Add-Type -Path $Source
                [Winarchy.CliServer]::Run($Root, $Log, [Winarchy.CliServer]::PipeName)
            }
            catch { Add-Content -LiteralPath $Log -Value "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') cli: stopped: $($_.Exception.Message)" }
        }).AddArgument((Join-Path $PSScriptRoot 'CliServer.cs')).AddArgument((Get-WinarchyRoot)).AddArgument($Log)
    $null = $server.BeginInvoke()
    $server
}

function Test-WinarchyCliServer {
    # listar y no Test-Path: abrir la tubería ocuparía su única instancia
    "\\.\pipe\winarchy-cli-$([Diagnostics.Process]::GetCurrentProcess().SessionId)" -in [IO.Directory]::GetFiles('\\.\pipe\')
}

function Update-WinarchyCli {
    <# Deja bin\winarchy.exe al día: el build local en desarrollo o el del Release si coincide con el SHA256 pinneado. Sin él atiende winarchy.cmd. #>
    $root = Get-WinarchyRoot
    $bin = Join-Path $root 'bin'
    $exe = Join-Path $bin 'winarchy.exe'
    $installed = if (Test-Path -LiteralPath $exe) { (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash }
    $local = Join-Path $root 'cli\target\release\winarchy.exe'
    if (Test-Path -LiteralPath $local) {
        if ((Get-FileHash -LiteralPath $local -Algorithm SHA256).Hash -ne $installed) { $null = Copy-WinarchyRunningBinary -Source $local -Name 'winarchy.exe' -Directory $bin }
        return
    }
    $pin = (Import-WinarchyToml -Path (Join-Path $root 'versions.lock.toml'))['cli']?['sha256']
    if (-not $pin -or $installed -eq $pin) { return }
    $tmp = Join-Path ([IO.Path]::GetTempPath()) "winarchy-cli-$([guid]::NewGuid().ToString('N')).exe"
    try {
        Invoke-WebRequest -Uri "https://github.com/$script:WinarchyRepo/releases/download/v$((Get-WinarchyVersion).Version)/winarchy.exe" -OutFile $tmp -UseBasicParsing -ErrorAction Stop
        $actual = (Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash
        if ($actual -ne $pin) { throw "winarchy.exe SHA256 mismatch (expected $pin, got $actual)" }
        $null = Copy-WinarchyRunningBinary -Source $tmp -Name 'winarchy.exe' -Directory $bin
    }
    catch { Write-WinarchyWarn "The fast winarchy command was not installed ($($_.Exception.Message)); commands still work, slower. To retry, run .\install.ps1 -SkipPackages in the Winarchy folder" }
    finally { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue }
}
