# Runs in the sandbox: every entry of the Winarchy menu chosen with real keys against the full stack, and what each one did.
param(
    [string]$Power,   # una entrada de System que corta la sesión: la verifica después el host
    [string]$Only     # solo las entradas cuya ruta cumple esta expresión
)
$log = 'C:\sandbox\entries.log'
. "$PSScriptRoot\Menu-Keys.ps1"
Add-Type @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public static class W {
    delegate bool Each(IntPtr h, IntPtr p);
    [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr p);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int n);
    public static Dictionary<string, string> All() {
        var d = new Dictionary<string, string>();
        EnumWindows((h, p) => {
            int cloaked; DwmGetWindowAttribute(h, 14, out cloaked, 4);
            if (!IsWindowVisible(h) || cloaked != 0) return true;
            var c = new StringBuilder(200); GetClassName(h, c, 200); var t = new StringBuilder(300); GetWindowText(h, t, 300);
            uint pid; GetWindowThreadProcessId(h, out pid); string n = ""; try { n = System.Diagnostics.Process.GetProcessById((int)pid).ProcessName; } catch { }
            d[h.ToString()] = n + "|" + c + "|" + t; return true;
        }, IntPtr.Zero);
        return d;
    }
}
'@
$repo = 'C:\repo'; $state = "$repo\state"
$komorebic = "$env:ProgramFiles\komorebi\bin\komorebic.exe"
$env:PATH += ";C:\pwsh;$env:ProgramFiles\komorebi\bin"
$env:KOMOREBI_CONFIG_HOME = "$repo\config\komorebi"
function Invoke-Cli([string]$Arguments) { & cmd /c "C:\pwsh\pwsh.exe -NoProfile -ExecutionPolicy Bypass -File $repo\bin\winarchy.ps1 $Arguments 2>&1" }
function Read-State($Name) { "$(Get-Content "$state\$Name" -Raw -ErrorAction SilentlyContinue)".Trim() }
function Get-Tiling { (& $komorebic state | Out-String | ConvertFrom-Json) }
function Get-Workspace { $m = (Get-Tiling).monitors; $w = $m.elements[$m.focused].workspaces; $w.elements[$w.focused] }
function Get-Layout { $l = (Get-Workspace).layout; if ($l.Default) { $l.Default } else { "$($l | ConvertTo-Json -Compress)" } }
function New-Windows { $now = [W]::All(); @($now.Keys | Where-Object { -not $script:before.ContainsKey($_) } | ForEach-Object { $now[$_] }) }
function Wait-That([scriptblock]$Check, [int]$Seconds = 15) {
    $w = [Diagnostics.Stopwatch]::StartNew()
    do { if (& $Check) { return $true }; Start-Sleep -Milliseconds 250 } while ($w.Elapsed.TotalSeconds -lt $Seconds)
    $false
}
function Select-Entry([string[]]$Path, [switch]$Danger) {
    $null = Open-Menu $win, $alt, $space
    if ([K]::Front() -ne $menu) { $script:shot++; Save-Screen "e$($script:shot)-no-menu"; throw "the menu did not open, in front: $([K]::Front())" }
    foreach ($step in $Path) {
        Send-Text ($step -replace '([+^%~(){}\[\]])', '{$1}')
        Start-Sleep -Milliseconds 200
        $script:offered = Get-Names
        [K]::Press([byte[]](,$enter)); Start-Sleep -Milliseconds 350
    }
    if ($Danger) {
        $script:asked = [K]::Front() -eq $menu
        Start-Sleep -Milliseconds 900
        [K]::Press([byte[]](,$enter))
    }
}
$script:tested = @(); $script:shot = 0
function Test-Entry([string[]]$Path, [scriptblock]$Check, [scriptblock]$After, [switch]$Danger, [int]$Seconds = 15) {
    $name = $Path -join ' > '
    $script:tested += $Path[-1]
    if ($Only -and $name -notmatch $Only) { return }
    try {
        if ([W]::All().ContainsKey("$note")) { [void][K]::SetForegroundWindow($note) }; Start-Sleep -Milliseconds 300
        $script:before = [W]::All()
        Select-Entry $Path -Danger:$Danger
        $ok = Wait-That $Check $Seconds
        Start-Sleep -Milliseconds 400
        $script:shot++
        Save-Screen ('e{0:00}-{1}' -f $script:shot, ($Path[-1] -replace '[^\w]+', '-'))
        $new = New-Windows
        Assert-That $name ($ok -and (-not $Danger -or $script:asked)) "new: $($new -join ' ; ') front: $([K]::Front()) offered: $($script:offered -join ',')"
        if ($ok) { Write-Line "       $($new -join ' ; ')" }
        if ($After) { & $After }
    }
    catch { Assert-That $name $false "$_" }
    # lo que la entrada abrió se cierra, salvo las superficies de Winarchy
    foreach ($try in 1..3) {
        $now = [W]::All()
        $extra = @($now.Keys | Where-Object { -not $script:before.ContainsKey($_) -and $_ -ne "$note" -and $now[$_] -notmatch '^(winarchy|komorebi|AutoHotkey64\|)' })
        if (-not $extra) { break }
        $extra | ForEach-Object { [void][K]::PostMessage([IntPtr][long]$_, 0x10, 0, 0) }
        Start-Sleep -Milliseconds 700
    }
    foreach ($i in 1..3) { if ([K]::Front() -in $menu, 'AutoHotkeyGUI', 'WinarchyShellNews', 'WinarchyShellTray') { Send-Key $esc; Start-Sleep -Milliseconds 200 } }
}
function Window-Like($Pattern) { { @(New-Windows) -match $Pattern }.GetNewClosure() }

try {
    if (-not (Test-Path "$repo\ready")) {
        New-Item -ItemType Directory "$state\bin" -Force | Out-Null
        Copy-Item C:\src\config, C:\src\assets, C:\src\themes, C:\src\module, C:\src\bin, C:\src\scripts, C:\src\templates, C:\src\vendor, C:\sandbox\versions.lock.toml, C:\sandbox\games.toml $repo -Recurse
        # lo que es de esta PC y no del producto
        Remove-Item "$repo\config\ahk\user*.ahk", "$repo\config\windows.toml", "$repo\config\games.user.toml", "$repo\config\komorebi\rules.toml", "$repo\config\wezterm\user.lua" -ErrorAction SilentlyContinue
        Copy-Item C:\sandbox\bin\winarchy-shell.exe "$state\bin"
        # sin GPU no hay OpenGL: el que WezTerm trae por software
        Copy-Item "$env:ProgramFiles\WezTerm" "$state\bin\wezterm" -Recurse
        Copy-Item "$env:ProgramFiles\WezTerm\mesa\opengl32.dll" "$state\bin\wezterm"
        foreach ($pair in @('bar', 'native'), @('bar-dock', 'float'), @('lang', 'en')) { Set-Content "$state\$($pair[0])" $pair[1] -NoNewline }
        [Environment]::SetEnvironmentVariable('Path', "$([Environment]::GetEnvironmentVariable('Path', 'User'));C:\pwsh;$env:ProgramFiles\komorebi\bin", 'User')
        Set-ItemProperty 'HKCU:\Control Panel\Desktop' SCRNSAVE.EXE "$env:WINDIR\System32\scrnsave.scr"
        $said = Invoke-Cli 'theme set gruvbox'
        Assert-That 'a theme is set on a new machine' ((Read-State current-theme) -eq 'gruvbox') ($said -join ' / ')
        Set-Content "$repo\editor.ps1" 'Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form -Property @{ Text = "editor"; Width = 600; Height = 400 }; $f.Controls.Add((New-Object Windows.Forms.TextBox)); [Windows.Forms.Application]::Run($f)'
        Set-Content "$repo\ready" ''
    }
    if (-not (Get-Process komorebi -ErrorAction SilentlyContinue)) { $said = Invoke-Cli 'reload'; Start-Sleep 12 }
    Assert-That 'komorebi, the shell and AutoHotkey run' (@(Get-Process komorebi, winarchy-shell, AutoHotkey64 -ErrorAction SilentlyContinue).Count -ge 3) ($said -join ' / ')
    Start-Process powershell.exe -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Hidden', '-File', "$repo\editor.ps1"
    $null = Wait-That { $script:note = [K]::Find($null, 'editor'); $script:note -ne 0 } 60
    Start-Sleep 4

    if ($Power) {
        Write-Line "power: $Power"
        Select-Entry System, $Power -Danger:($Power -in 'Sign out', 'Restart', 'Shut down')
        Start-Sleep 4
        exit $script:failed
    }

    $stack = { "$((Get-Process winarchy-shell, AutoHotkey64 | Sort-Object Id).Id)" }
    $was = & $stack
    Test-Entry 'Appearance', 'Choose theme', 'nord' { (Read-State current-theme) -eq 'nord' } -Seconds 60
    $wallpapers = @(Get-ChildItem "$repo\themes\nord\backgrounds" -File | Where-Object Extension -match 'jpe?g|png|bmp' | Sort-Object Name)
    Test-Entry 'Appearance', 'Choose wallpaper', $wallpapers[-1].Name { (Read-State backgrounds.toml) -match "nord\W+$([regex]::Escape($wallpapers[-1].Name))" } -Seconds 60
    Assert-That 'a theme leaves the shell and AutoHotkey running' ((& $stack) -eq $was) "$was -> $(& $stack)"

    $sharex = Window-Like '^ShareX\|'
    foreach ($entry in 'Region', 'Window', 'Full screen', 'Repeat last region', 'Scrolling capture', 'Text from screen (OCR)', 'Scan QR code', 'Color picker', 'Pin to screen', 'Ruler', 'Record screen', 'Stop recording', 'Record as GIF') {
        Test-Entry 'Capture', $entry { Get-Process ShareX -ErrorAction SilentlyContinue } { Start-Sleep 3; Save-Screen ("e$($script:shot)-later"); Write-Line "       later: $((New-Windows) -join ' ; ')"; if ($entry -ne 'Stop recording') { Assert-That "$entry opens its ShareX tool" (& $sharex) }; Send-Key $esc; Start-Sleep 1; Send-Key $esc } -Seconds 25
    }
    Write-Line "       captures: $((Get-ChildItem ([Environment]::GetFolderPath('MyDocuments')) -Recurse -File -Include *.png, *.mp4, *.gif -ErrorAction SilentlyContinue).Name -join ', ')"

    foreach ($pair in @('Grid', 'Grid'), @('Columns', 'Columns'), @('Rows', 'Rows'), @('Vertical stack', 'VerticalStack'), @('Right main stack', 'RightMainVerticalStack'), @('Horizontal stack', 'HorizontalStack'), @('Ultrawide stack', 'UltrawideVerticalStack'), @('Scrolling', 'Scrolling'), @('BSP', 'BSP')) {
        $want = $pair[1]
        Test-Entry 'Tiling', 'Layout', $pair[0] { (Get-Layout) -eq $want }
    }
    Test-Entry 'Tiling', 'Layout', 'Floating' { -not (Get-Workspace).tile }
    $script:was = Get-Layout
    foreach ($late in @('mode save', 1500), @('rules add floating exe', 1500), @('rules add floating exe', 4500)) {
        $writer = $late[0]
        # komorebi relee su archivo ~2 s después de escrito: un cambio hecho en ese lapso tiene que quedar
        foreach ($entry in @('BSP', $true), @('Floating', $false)) {
            $target = if ($writer -like 'rules*') { "$writer x$(Get-Random).exe" } else { $writer }
            Start-Process C:\pwsh\pwsh.exe -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', "Start-Sleep -Milliseconds $($late[1]); & '$repo\bin\winarchy.ps1' $target"
            Test-Entry 'Tiling', 'Layout', $entry[0] { (Get-Workspace).tile -eq $entry[1] }
            Start-Sleep 14
            if (-not $Only -or "Tiling > Layout > $($entry[0])" -match $Only) { Assert-That "$($entry[0]) stays after '$writer' at $($late[1]) ms" ((Get-Workspace).tile -eq $entry[1]) }
        }
    }
    Test-Entry 'Tiling', 'Layout', 'Next mode' { (Get-Workspace).tile }
    Test-Entry 'Tiling', 'Stop tiling this workspace' { -not (Get-Workspace).tile }
    Test-Entry 'Tiling', 'Stop tiling this workspace' { (Get-Workspace).tile }
    $behaviour = { (Get-Tiling).new_window_behaviour }
    $was = & $behaviour
    Test-Entry 'Tiling', 'New windows: stack / tile' { (& $behaviour) -ne $was }
    Test-Entry 'Tiling', 'New windows: stack / tile' { (& $behaviour) -eq $was }
    $was = (Get-Tiling).mouse_follows_focus
    Test-Entry 'Tiling', 'Mouse follows focus' { (Get-Tiling).mouse_follows_focus -ne $was }
    Test-Entry 'Tiling', 'Mouse follows focus' { (Get-Tiling).mouse_follows_focus -eq $was }

    $was = & $stack
    $pill = { $r = [Windows.Automation.AutomationElement]::FromHandle([K]::Find('WinarchyShellPill', $null)).Current.BoundingRectangle; $r.Y -lt 300 }
    Test-Entry 'Bar', 'Move to bottom' { (Read-State bar-position) -eq 'bottom' -and (Wait-That { -not (& $pill) } 20) } -Seconds 60
    Test-Entry 'Bar', 'Move to top' { (Read-State bar-position) -eq 'top' -and (Wait-That $pill 20) } -Seconds 60
    Test-Entry 'Bar', 'Toggle transparency' { Test-Path "$state\bar-transparent" } { Start-Sleep 8; Save-Screen "e$($script:shot)-later" } -Seconds 60
    Test-Entry 'Bar', 'Toggle transparency' { -not (Test-Path "$state\bar-transparent") } { Start-Sleep 8 } -Seconds 60
    if (-not $Only -or 'Bar > dock' -match $Only) {
        $dock = { [K]::Find('WinarchyShellDock', $null) -ne 0 }; $native = { [W]::All().Values -match '\|Shell_TrayWnd\|' }
        Add-Type -AssemblyName System.Windows.Forms
        foreach ($step in @('bar dock off', { -not (& $dock) }), @('bar dock on', $dock), @('taskbar hide', { -not (& $native) }), @('bar dock hide', { -not (& $native) }), @('bar dock auto', { -not (& $native) }), @('bar dock float', $dock), @('bar cluster off', { [K]::Find('WinarchyShellCluster', $null) -eq 0 }), @('bar cluster primary', { [K]::Find('WinarchyShellCluster', $null) -ne 0 }), @('taskbar show', $native)) {
            $said = Invoke-Cli $step[0]
            $ok = Wait-That $step[1] 10; Start-Sleep 2
            Save-Screen ($step[0] -replace ' ', '-')
            Assert-That "'$($step[0])' applies without a restart" $ok ($said -join ' / ')
            if ($step[0] -in 'bar dock float', 'taskbar show') {
                $sameArea = { $area = (Get-Tiling).monitors.elements[0].work_area_size; "$($area.bottom)" -eq [Windows.Forms.SystemInformation]::WorkingArea.Height }
                Assert-That "komorebi uses the space Windows leaves after '$($step[0])'" (Wait-That $sameArea 10)
            }
        }
    }
    Assert-That 'the bar changes leave the shell and AutoHotkey running' ((& $stack) -eq $was) "$was -> $(& $stack)"

    Test-Entry 'Winarchy', 'System tray' (Window-Like '\|WinarchyShellTray\|')
    Test-Entry 'Winarchy', 'Coding agent' { Get-Content "$state\winarchy.log" -Tail 5 | Select-String 'No coding agent' } -Seconds 30
    Test-Entry 'Winarchy', 'Keybindings' (Window-Like 'AutoHotkeyGUI')
    Test-Entry 'Winarchy', 'Stay awake' { Get-ChildItem $state -Filter '*awake*' }
    Test-Entry 'Winarchy', 'Stay awake' { -not (Get-ChildItem $state -Filter '*awake*') }
    Test-Entry 'Winarchy', 'Language', 'English' { (Read-State lang) -eq 'en' } { Start-Sleep 5 }
    Test-Entry 'Winarchy', 'Doctor' (Window-Like '^wezterm-gui\|') { Start-Sleep 12; Save-Screen "e$($script:shot)-later" } -Seconds 30
    $ahk = (Get-Process AutoHotkey64).Id
    Test-Entry 'Winarchy', 'Reload stack' { $p = Get-Process AutoHotkey64 -ErrorAction SilentlyContinue; $p -and $p.Id -notcontains $ahk } { Start-Sleep 12 } -Seconds 60

    Test-Entry 'News' (Window-Like '\|WinarchyShellNews\|')

    foreach ($pair in @('Device manager', '^mmc\|'), @('Disk management', '^mmc\|'), @('Task manager', '(?i)taskmgr\|'), @('Network connections', 'Network Connections|Conexiones de red'), @('Power options', 'Power Options|Opciones de energ'), @('Event viewer', '^mmc\|'), @('Terminal (admin)', '^(powershell|WindowsTerminal|conhost)\|.*Administrator'), @('On-screen keyboard', '(?i)^osk\|')) {
        Test-Entry 'Windows tools', $pair[0] (Window-Like $pair[1]) { Stop-Process -Name Magnify, osk -Force -ErrorAction SilentlyContinue } -Seconds 25
    }

    # sin GPU la lupa se cierra apenas arranca: vale que haya arrancado
    Register-CimIndicationEvent -Query "SELECT * FROM Win32_ProcessStartTrace WHERE ProcessName='magnify.exe'" -SourceIdentifier lupa
    Test-Entry 'Windows tools', 'Magnifier' { Get-Event -SourceIdentifier lupa -ErrorAction SilentlyContinue } { Stop-Process -Name Magnify -Force -ErrorAction SilentlyContinue } -Seconds 25

    Test-Entry 'Update', 'Apps' (Window-Like '^wezterm-gui\|') { Start-Sleep 8; Save-Screen "e$($script:shot)-later" } -Danger -Seconds 30
    Test-Entry 'Update', 'Update Winarchy' (Window-Like '^wezterm-gui\|') { Start-Sleep 8; Save-Screen "e$($script:shot)-later" } -Danger -Seconds 30

    Test-Entry 'System', 'Screensaver' { Get-Process scrnsave* -ErrorAction SilentlyContinue } { [K]::Click(300, 300, $false); Send-Key $esc; Start-Sleep 2 }
    Test-Entry 'System', 'Settings' (Window-Like 'ApplicationFrameHost\||SystemSettings\|') -Seconds 25
    foreach ($entry in 'Duplicate', 'Extend', 'Second screen only', 'PC screen only') {
        # con una sola pantalla no hay topología que cambiar: vale que la sesión siga y el rechazo quede en el log
        Test-Entry 'System', 'Project', $entry { [K]::Find('WinarchyShellDock', $null) -ne 0 } { Write-Line "       $(Get-Content "$state\winarchy.log" -Tail 1)" }
    }

    # ninguna entrada del menú puede quedar sin probar
    $code = Get-Content "$repo\config\ahk\winarchy.ahk" -Raw
    $listed = foreach ($function in 'WinarchyMenuItems', 'WinarchyUpdateItems', 'WinarchyAppearanceItems', 'WinarchyTilingItems', 'WinarchyLayoutItems', 'WinarchyCaptureItems', 'WinarchyBarItems', 'WinarchyToolItems', 'WinarchySysItems', 'ProjectItems') {
        $body = [regex]::Match($code, "(?ms)^$function\([^)]*\) \{.*?^\}").Value
        if (-not $body) { throw "no $function in winarchy.ahk" }
        [regex]::Matches($body, "(?:\{text: ?(?:WinarchyText\()?|\bL\()'([^']+)'") | ForEach-Object { $_.Groups[1].Value }
    }
    $later = 'Lock', 'Sleep', 'Hibernate', 'Switch user', 'Sign out', 'Restart', 'Shut down', 'Quit Winarchy'
    $groups = 'Appearance', 'Capture', 'Tiling', 'Bar', 'Winarchy', 'Windows tools', 'Update', 'System', 'Layout', 'Language', 'Project', 'Choose theme', 'Choose wallpaper'
    $missing = @($listed | Where-Object { $_ -notin $script:tested -and $_ -notin $later -and $_ -notin $groups })
    Assert-That "every one of the $(@($listed).Count) names in the menu was tried" ($listed.Count -gt 50 -and -not $missing) ($missing -join ', ')

    $null = Invoke-Cli 'mode save'
    $config = "$repo\config\komorebi\komorebi.json"; $next = "$repo\config\komorebi\komorebi.next.json"
    $saved = Get-Content $next -Raw -ErrorAction SilentlyContinue
    Test-Entry 'Winarchy', 'Quit Winarchy' { -not (Get-Process komorebi, winarchy-shell, AutoHotkey64 -ErrorAction SilentlyContinue) } -Danger -Seconds 30
    if (-not $Only -or 'Winarchy > Quit Winarchy' -match $Only) {
        $said = Invoke-Cli 'reload'
        Assert-That 'a saved mode is what komorebi starts with next time' ($saved -and -not (Test-Path $next) -and (Get-Content $config -Raw) -eq $saved -and (Get-Process komorebi -ErrorAction SilentlyContinue)) ($said -join ' / ')
    }
}
catch { Assert-That 'the probe finishes' $false "$_ $($_.ScriptStackTrace)" }
Copy-Item "$state\*.log" C:\sandbox -ErrorAction SilentlyContinue
exit $script:failed
