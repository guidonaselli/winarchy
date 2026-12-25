# managed by winarchy — perfil de shell gestionado (PowerShell 7).
# NO editar a mano: la personalización del usuario va en user.ps1 (misma carpeta,
# gitignored), que se carga al final y puede redefinir todo.
# Cada init va detrás de un guard: sin binario no hay error, solo se omite la pieza.
# Este archivo NUNCA debe tirar excepción (un $PROFILE roto bloquea cada shell nueva).

if ($env:NO_COLOR -eq '') {
    Remove-Item env:NO_COLOR -ErrorAction SilentlyContinue
    if ($PSStyle.OutputRendering -eq 'PlainText') { $PSStyle.OutputRendering = 'Host' }
}

# --- PSReadLine: predicciones estilo fish ---------------------------------------
if (Get-Module PSReadLine) {
    try {
        Set-PSReadLineOption -PredictionSource HistoryAndPlugin -PredictionViewStyle ListView -ErrorAction Stop
    }
    catch {
        try { Set-PSReadLineOption -PredictionSource History } catch { }
    }
    try {
        Set-PSReadLineOption -HistorySearchCursorMovesToEnd
        Set-PSReadLineKeyHandler -Key UpArrow -Function HistorySearchBackward
        Set-PSReadLineKeyHandler -Key DownArrow -Function HistorySearchForward
        Set-PSReadLineKeyHandler -Key Tab -Function MenuComplete
    }
    catch { }
}

# --- Aliases modernos: eza / bat --------------------------------------------------
$script:winarchyPaths = [System.Environment]::GetEnvironmentVariable('PATH').Split(';')
function script:Find-WinarchyBin([string]$Name) {
    foreach ($p in $script:winarchyPaths) {
        if ($p) {
            $exe = [System.IO.Path]::Combine($p, "$Name.exe")
            if ([System.IO.File]::Exists($exe)) { return $exe }
        }
    }
}

if (Find-WinarchyBin 'eza') {
    function ls { eza --group-directories-first --icons @args }
    function ll { eza -l --group-directories-first --icons --git @args }
    function la { eza -la --group-directories-first --icons --git @args }
    function lt { eza --tree --level=2 --icons @args }
}
if (Find-WinarchyBin 'bat') {
    Set-Alias -Name cat -Value bat -Option AllScope -Force
}

# PowerShell elige winarchy.ps1 antes que winarchy.exe, que contesta sin cargar el módulo.
$winarchyExe = [System.IO.Path]::GetFullPath("$PSScriptRoot\..\..\bin\winarchy.exe")
if ([System.IO.File]::Exists($winarchyExe)) { Set-Alias -Name winarchy -Value $winarchyExe }

# starship tarda ~50 ms en contestar: arranca ya y el primer prompt lo recoge, mientras se carga el resto.
# Sin PSReadLine no hay consola (`pwsh -Command`) y no hay prompt que mostrar.
$winarchyConsole = [bool](Get-Module PSReadLine)
$env:STARSHIP_CONFIG = "$PSScriptRoot\starship.toml"
$global:WinarchyFirstPrompt = $null
if ($winarchyConsole -and ($winarchyStarship = Find-WinarchyBin 'starship') -and $PWD.Provider.Name -eq 'FileSystem') {
    try {
        $env:STARSHIP_SHELL = 'pwsh'
        $winarchyArgs = 'prompt', "--path=$($PWD.ProviderPath)", "--logical-path=$($PWD.Path)", "--terminal-width=$($Host.UI.RawUI.WindowSize.Width)", '--jobs=0', '--status=0'
        $winarchyStart = [System.Diagnostics.ProcessStartInfo]::new($winarchyStarship, [string[]]$winarchyArgs)
        $winarchyStart.StandardOutputEncoding = [System.Text.Encoding]::UTF8
        $winarchyStart.RedirectStandardOutput = $winarchyStart.RedirectStandardError = $winarchyStart.CreateNoWindow = $true
        $winarchyProcess = [System.Diagnostics.Process]@{ StartInfo = $winarchyStart }
        # en otro hilo: lanzarlo ocupa ~40 ms
        $global:WinarchyFirstPrompt = @{ Key = ($winarchyArgs + $env:STARSHIP_CONFIG) -join "`n"; Process = $winarchyProcess; Started = [System.Threading.Tasks.Task]::Run([Func[bool]]$winarchyProcess.Start) }
    }
    catch { }
}

# --- fzf: Ctrl+R historial difuso, Ctrl+T archivos --------------------------------
# Invocación directa a fzf.exe: 0 ms de overhead al inicio y sin el freeze (~460 ms) de PSFzf.
if ($winarchyConsole -and (Find-WinarchyBin 'fzf')) {
    try {
        Set-PSReadLineKeyHandler -Key 'Ctrl+t' -ScriptBlock {
            $selected = (& fzf.exe)
            if ($selected) {
                [Microsoft.PowerShell.PSConsoleReadLine]::Insert(" `"$selected`" ")
            }
        }
        Set-PSReadLineKeyHandler -Key 'Ctrl+r' -ScriptBlock {
            $histFile = (Get-PSReadLineOption).HistorySavePath
            if ([System.IO.File]::Exists($histFile)) {
                $cur = [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState()[0]
                $queryArg = if ($cur) { @('-q', $cur) } else { @() }
                $chosen = [System.IO.File]::ReadAllLines($histFile) | & fzf.exe --tac --no-sort @queryArg
                if ($chosen) {
                    [Microsoft.PowerShell.PSConsoleReadLine]::RevertLine()
                    [Microsoft.PowerShell.PSConsoleReadLine]::Insert($chosen)
                }
            }
        }
    }
    catch { }
}

# Los scripts de init de starship/zoxide se cachean en state\pwsh-init\ para no pagar el
# spawn del binario en cada shell; se rehacen si cambió el binario o este archivo.
# Devuelve la ruta (hay que dot-sourcearla en el scope del profile: hacerlo dentro de la
# función perdería las definiciones del init).
function script:Get-WinarchyToolInit {
    param([string]$Tool, [string[]]$InitArgs)
    $exe = Find-WinarchyBin $Tool
    if (-not $exe) { return $null }
    $cache = [System.IO.Path]::GetFullPath("$PSScriptRoot\..\..\state\pwsh-init\$Tool.ps1")
    # un instalador deja la fecha de compilación: un binario nuevo puede ser más viejo que el caché
    $file = [System.IO.FileInfo]::new($exe)
    $key = "# $exe $($file.LastWriteTimeUtc.Ticks) $($file.Length) $([System.IO.File]::GetLastWriteTimeUtc($PSCommandPath).Ticks)"
    if ([System.IO.File]::Exists($cache)) {
        $reader = [System.IO.StreamReader]::new($cache)
        try { if ($reader.ReadLine() -ceq $key) { return $cache } } finally { $reader.Dispose() }
    }
    $encoding = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
        $init = (& $exe @InitArgs) -join "`n"
        if (-not $init) { return $null }
        if ($Tool -eq 'starship') {
            # el init lanza starship en cada apertura solo para pedir este texto fijo
            $text = "'" + ((& $exe prompt --continuation) -join "`n").Replace("'", "''") + "'"
            $init = [regex]::Replace($init, '(?s)Invoke-Native -Executable [^\n]+ -Arguments @\(\s*"prompt",\s*"--continuation"\s*\)', { $text })
            # lo pedido al empezar vale solo si el primer prompt es para la misma carpeta, ancho, estado y configuración
            $init = [regex]::Replace($init, '(?m)^( *)(Invoke-Native -Executable .+ -Arguments \$arguments)$', {
                    param($m) $m.Groups[1].Value + '$first = $global:WinarchyFirstPrompt; $global:WinarchyFirstPrompt = $null' + "`n" +
                    $m.Groups[1].Value + 'if ($first -and $first.Key -ceq (($arguments + $env:STARSHIP_CONFIG) -join "`n") -and $(try { $first.Started.Result } catch { })) { $first.Process.StandardOutput.ReadToEnd(); if ($notice = $first.Process.StandardError.ReadToEnd().Trim()) { $host.UI.WriteErrorLine($notice) } } else { ' + $m.Groups[2].Value + ' }' })
        }
        [System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($cache)) | Out-Null
        [System.IO.File]::WriteAllText("$cache.$PID", "$key`n$init")
        [System.IO.File]::Move("$cache.$PID", $cache, $true)
        return $cache
    }
    catch { return $null }
    finally { [Console]::OutputEncoding = $encoding }
}

# --- starship: prompt themeado -----------------------------------------------------
$winarchyInit = if ($winarchyConsole) { Get-WinarchyToolInit -Tool starship -InitArgs @('init', 'powershell', '--print-full-init') }
if ($winarchyInit) { try { . $winarchyInit } catch { } }

# --- zoxide: cd inteligente (z / zi) -----------------------------------------------
# después de starship: aprende las carpetas envolviendo el prompt, y starship lo reemplaza entero
$winarchyInit = Get-WinarchyToolInit -Tool zoxide -InitArgs @('init', 'powershell')
if ($winarchyInit) { try { . $winarchyInit } catch { } }

# --- Override del usuario (puede redefinir todo lo anterior) -------------------------
$winarchyUserProfile = Join-Path $PSScriptRoot 'user.ps1'
if ([System.IO.File]::Exists($winarchyUserProfile)) {
    try { . $winarchyUserProfile } catch { Write-Warning "winarchy user.ps1: $($_.Exception.Message)" }
}
