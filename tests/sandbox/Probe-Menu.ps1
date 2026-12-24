# Runs in the sandbox: real keys against winarchy.ahk and the shell, without Flow nor komorebi.
$log = 'C:\sandbox\menu.log'
. "$PSScriptRoot\Menu-Keys.ps1"
try {
    New-Item -ItemType Directory C:\repo\state\bin -Force | Out-Null
    Copy-Item C:\src\config, C:\src\assets, C:\src\themes, C:\src\module, C:\src\bin, C:\src\scripts C:\repo -Recurse
    Copy-Item C:\sandbox\theme.ini C:\repo\config\ahk -Force
    $theme = 'C:\repo\config\shell\theme.json'
    (Get-Content $theme -Raw) -replace '"dock_(hide|auto)": true', '"dock_$1": false' | Set-Content $theme   # a la vista, sea cual sea el modo de esta PC
    Set-Content C:\repo\state\current-theme gruvbox -NoNewline
    Copy-Item C:\sandbox\bin\winarchy-shell.exe C:\repo\state\bin
    Remove-Item C:\repo\config\ahk\user-menu.ahk -ErrorAction SilentlyContinue
    Set-Content C:\repo\state\bar native -NoNewline
    Set-Content C:\repo\state\bar-dock float -NoNewline
    Set-Content C:\repo\state\lang en -NoNewline
    $env:PATH += ';C:\pwsh'
    $shell = Start-Process C:\repo\state\bin\winarchy-shell.exe -PassThru
    $null = $shell.Handle
    Start-Sleep 4
    Assert-That 'the shell runs' (-not $shell.HasExited) $shell.ExitCode
    Start-Process C:\ahk\AutoHotkey64.exe -ArgumentList '/ErrorStdOut', 'C:\repo\config\ahk\winarchy.ahk'
    Set-Content C:\repo\editor.ps1 'Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form -Property @{ Text = "editor"; Width = 500 }; $f.Controls.Add((New-Object Windows.Forms.TextBox)); [Windows.Forms.Application]::Run($f)'
    Start-Process powershell.exe -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Hidden', '-File', 'C:\repo\editor.ps1'
    $note = 0
    for ($i = 0; $i -lt 120 -and $note -eq 0; $i++) { Start-Sleep -Milliseconds 500; $note = [K]::Find($null, 'editor') }
    Start-Sleep 6
    $editor = [K]::Class($note)
    [void][K]::SetForegroundWindow($note)
    Start-Sleep -Milliseconds 500
    $home0 = [K]::Front()
    Assert-That 'the editor starts in front' ($note -ne 0 -and $home0 -eq $editor) $home0

    $ms = Open-Menu $win, $space
    Assert-That 'Win+Space opens the menu' ($ms -ge 0) ([K]::Front())
    Save-Screen 1-all
    Start-Sleep 3
    $kept = foreach ($c in 'WinarchyShellDock', 'WinarchyShellPill') { [K]::IsWindowVisible([K]::Find($c, $null)) }
    Assert-That 'the dock and the island stay behind an open menu' ($kept -notcontains $false -and [K]::Front() -eq $menu) "$kept"
    $names = Get-Names
    Assert-That 'a screen reader finds Apps, This window and System' ((@($names -match ':(Apps|This window|System)')).Count -ge 3) ($names -join ' | ')
    Send-Text 'lock'
    Save-Screen 2-search
    Send-Key $esc
    Assert-That 'Esc with text keeps the menu' ([K]::Front() -eq $menu) ([K]::Front())
    Send-Key $esc
    Assert-That 'Esc closes and gives the focus back' ([K]::Wait($editor, $true, 1000) -ge 0) ([K]::Front())

    $null = Open-Menu $win, $space
    [K]::Press([byte[]]($win, $space))
    Assert-That 'Win+Space again closes it' ([K]::Wait($editor, $true, 1000) -ge 0) ([K]::Front())
    Start-Sleep -Milliseconds 700
    Assert-That 'and no fallback shows up later' ([K]::Front() -eq $editor) ([K]::Front())

    $null = Open-Menu $win, $space
    $null = Open-Menu $win, $alt, $space
    Assert-That 'the Winarchy menu replaces the launcher' ([K]::Front() -eq $menu) ([K]::Front())
    Save-Screen 3-menu
    Send-Key $enter
    Save-Screen 4-window
    Send-Key $esc; Send-Key $esc
    Assert-That 'closing the second menu returns to the editor' ([K]::Wait($editor, $true, 1000) -ge 0) ([K]::Front())

    $null = Open-Menu $win, $esc
    Assert-That 'Win+Esc opens System' ((Get-Names) -match ':Shut down') ((Get-Names) -join ' | ')
    Send-Text 'shut'
    Send-Key $enter; Send-Key $enter   # una tecla que rebota no confirma
    Save-Screen 5-confirm
    Assert-That 'Shut down waits for a second Enter' ([K]::Front() -eq $menu) ([K]::Front())
    Send-Key $esc; Send-Key $esc; Send-Key $esc
    Start-Sleep -Milliseconds 300
    Assert-That 'and Esc leaves without running it' ([K]::Front() -eq $editor) ([K]::Front())

    $null = Open-Menu $win, $alt, $space
    Send-Text 'keybindings'
    Send-Key $enter
    Start-Sleep -Milliseconds 900
    Save-Screen 6-action
    Assert-That 'Enter closes the menu and runs the action' (-not [K]::IsWindowVisible([K]::Find($menu, $null)) -and [K]::Front() -ne $menu) ([K]::Front())
    Send-Key $esc
    [void][K]::SetForegroundWindow($note); Start-Sleep -Milliseconds 400

    [void][K]::SetForegroundWindow($note); $null = [K]::Wait($editor, $true, 1000)
    $null = Open-Menu $win, 0x53
    Assert-That 'Win+S opens inside Files, without typing its own letter' ([K]::Front() -eq $menu -and @((Get-Names) -match ':Type a file').Count) ((Get-Names) -join ' | ')
    Save-Screen 6b-files
    Send-Text 'zqx'
    Assert-That 'a file index that is off is said, with the way to turn it on' ((Get-Names) -match 'Turn on file search') ((Get-Names) -join ' | ')
    Save-Screen 6b-off
    Send-Key $enter
    Assert-That 'and Enter asks before turning it on' ([K]::Front() -eq $menu -and -not (Get-Service WinarchyIndex -ErrorAction SilentlyContinue)) ([K]::Front())
    Send-Key $esc; Send-Key $esc; Send-Key $esc
    if (Test-Path C:\sandbox\bin\winarchy-index.exe) {
        New-Item -ItemType Directory 'C:\papers, old' -Force | Out-Null
        Set-Content 'C:\papers, old\zqx informe.cmd' '@echo x>C:\repo\opened.txt'
        Set-Content 'C:\papers, old\otro zqx.txt' 'x'
        Set-Content 'C:\papers, old\wkq cosas.zip' 'x'
        $files = "$env:LOCALAPPDATA\Programs\winarchy-files"; New-Item -ItemType Directory $files -Force | Out-Null
        Add-Type -OutputAssembly "$files\winarchy-files.exe" -OutputType WindowsApplication -TypeDefinition 'class F { static void Main(string[] a) { System.IO.File.WriteAllLines(@"C:\repo\asked.txt", a); } }'
        $said = & C:\pwsh\pwsh.exe -NoProfile -ExecutionPolicy Bypass -Command "Import-Module C:\repo\module\Winarchy; & (Get-Module Winarchy) { Enable-WinarchyIndex -Source C:\sandbox\bin\winarchy-index.exe; foreach (`$i in 1..60) { if ((Get-WinarchyIndexState).State -eq 'Ready') { break }; Start-Sleep 1 }; (Get-WinarchyIndexState).State }" 2>&1 | Out-String
        Assert-That 'the file index turns on and reads the disk' ($said -match 'Ready') $said
        [void][K]::SetForegroundWindow($note); $null = [K]::Wait($editor, $true, 1000)
        $null = Open-Menu $win, $space
        Send-Text 'zqx'
        Save-Screen 6c-found
        $names = Get-Names
        Assert-That 'files show up under the apps, the closest name first' (($names -match 'zqx')[0] -match 'zqx informe') ($names -join ' | ')
        Send-Key 0x11, $enter
        Save-Screen 6d-more
        Assert-That 'Ctrl+Enter lists what can be done with it' ((Get-Names) -match ':Copy path') ((Get-Names) -join ' | ')
        Send-Key $down; Send-Key $enter
        $null = [K]::Wait($editor, $true, 1000)
        Start-Sleep -Milliseconds 200
        Assert-That 'Copy path copies it and gives the focus back' ([Windows.Forms.Clipboard]::GetText() -eq 'C:\papers, old\zqx informe.cmd' -and [K]::Front() -eq $editor) "$([Windows.Forms.Clipboard]::GetText()) $([K]::Front())"
        $null = Open-Menu $win, 0x53
        Send-Text 'zqx informe'
        Send-Key $enter
        Start-Sleep 3
        Assert-That 'Enter opens the file' (Test-Path C:\repo\opened.txt) ([K]::Front())
        [void][K]::SetForegroundWindow($note); $null = [K]::Wait($editor, $true, 1000)
        $null = Open-Menu $win, 0x53
        Send-Text 'wkq'
        Send-Key 0x11, $enter
        Save-Screen 6d-archive
        Assert-That 'an archive can also be extracted' ((Get-Names) -match ':Extract here') ((Get-Names) -join ' | ')
        Send-Key $enter
        Start-Sleep 2
        $asked = (Get-Content C:\repo\asked.txt -ErrorAction SilentlyContinue) -join '|'
        Assert-That 'and Files is asked to do it' ($asked -eq '--extract-here|C:\papers, old\wkq cosas.zip') $asked
        Assert-That 'and it counts as used' ((Get-Content C:\repo\state\launcher-uses.json -Raw -ErrorAction SilentlyContinue) -match 'zqx informe') 'no launcher-uses.json'
    }

    [void][K]::SetForegroundWindow($note); $null = [K]::Wait($editor, $true, 1000)
    $null = Open-Menu $win, $alt, $space
    Send-Text 'choose theme'
    Send-Key $enter
    Start-Sleep -Milliseconds 700
    Save-Screen 6e-theme
    Assert-That 'the list opens on the theme in use, and a screen reader hears which one' ((Get-Names) -match ':gruvbox, active') ((Get-Names) -join ' | ')
    Assert-That 'the themes are listed beside their preview' ((Get-Names) -match ':gruvbox') ((Get-Names) -join ' | ')
    Send-Key $esc; Send-Key $esc; Send-Key $esc
    [void][K]::SetForegroundWindow($note); Start-Sleep -Milliseconds 400

    $null = Open-Menu $win, $alt, $space
    Send-Text 'language'
    Send-Key $enter
    Start-Sleep -Milliseconds 300
    Save-Screen 6f-language
    Assert-That 'Language offers automatic, Spanish and English' (@((Get-Names) -match ':(Automatic|Español|English)').Count -eq 3) ((Get-Names) -join ' | ')
    Send-Text 'espa'
    Send-Key $enter
    $w = [Diagnostics.Stopwatch]::StartNew()
    while ((Get-Content C:\repo\state\lang -Raw -ErrorAction SilentlyContinue) -ne 'es' -and $w.ElapsedMilliseconds -lt 20000) { Start-Sleep -Milliseconds 100 }
    Assert-That 'choosing Español saves it' ((Get-Content C:\repo\state\lang -Raw) -eq 'es') (Get-Content C:\repo\state\lang -Raw)
    Start-Sleep 7
    $start = Join-Path ([Environment]::GetFolderPath('StartMenu')) 'Programs\Winarchy'
    Assert-That 'the shortcuts are renamed, none left in English' ((Test-Path "$start\Winarchy Elegir tema.lnk") -and -not (Test-Path "$start\Winarchy Choose theme.lnk")) ((Get-ChildItem $start).Name -join ' | ')
    [void][K]::SetForegroundWindow($note); $null = [K]::Wait($editor, $true, 1000)
    $null = Open-Menu $win, $alt, $space
    Save-Screen 6g-spanish
    Assert-That 'the menu and the shell speak Spanish without a restart' ((Get-Names) -match ':Apariencia' -and -not ((Get-Names) -match ':Appearance') -and -not $shell.HasExited) ((Get-Names) -join ' | ')
    Send-Key $esc; Send-Key $esc
    $null = Open-Menu $win, $esc
    Send-Key 0x28; Send-Key 0x28; Send-Key 0x28; Send-Key $enter   # Cerrar sesión, sin buscarla
    Save-Screen 6g-spanish-confirm
    Assert-That 'without a search the question fits beside the name' ((Get-Names) -match ', Enter otra vez') ((Get-Names) -join ' | ')
    Send-Key $esc; Send-Key $esc; Send-Key $esc
    Save-Screen 6h-dock
    $dock = [Windows.Automation.AutomationElement]::FromHandle([K]::Find('WinarchyShellDock', $null))
    $until = (Get-Date).AddSeconds(3)
    do { Start-Sleep -Milliseconds 100; $labels = @($dock.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }) } until ($labels -or (Get-Date) -gt $until)
    Assert-That 'a screen reader hears the dock in Spanish' ($labels -match 'Inicio') ($labels -join ' | ')
    Click-Name WinarchyShellDock 'editor|PowerShell' -Right
    Assert-That 'a right click on a cell opens its menu' ([K]::Wait('WinarchyShellDockMenu', $true, 1500) -ge 0) ([K]::Front())
    Start-Sleep -Milliseconds 500; Save-Screen 6i-dock-menu
    Click-Name WinarchyShellDockMenu 'Opciones de ventana'
    $w = [K]::Wait($menu, $true, 2000); Start-Sleep -Milliseconds 400; Save-Screen 6j-window-options
    Assert-That "Window options opens the menu inside that window ($([int]$w) ms)" ($w -ge 0 -and (Get-Names) -match ':powershell.*editor' -and (Get-Names) -match ':(Al abrirse|Corre como administrador)') ((Get-Names) -join ' | ')
    Send-Key $esc; Send-Key $esc; Start-Sleep -Milliseconds 300
    Set-Content C:\repo\state\window-menu.flag "$([long]$note) 4" -NoNewline
    Assert-That 'a window whose handle belongs to another process opens nothing' ([K]::Wait($menu, $true, 1200) -lt 0 -and -not (Test-Path C:\repo\state\window-menu.flag)) ([K]::Front())
    Set-Content C:\repo\state\window-menu.flag 'x' -NoNewline; Start-Sleep -Milliseconds 800
    Assert-That 'nor does a damaged request' ([K]::Front() -ne $menu -and -not (Test-Path C:\repo\state\window-menu.flag)) ([K]::Front())
    Set-Content C:\repo\state\lang en -NoNewline
    Start-Sleep 3
    [void][K]::SetForegroundWindow($note); Start-Sleep -Milliseconds 400

    $times = @(foreach ($i in 1..40) {
        [void][K]::SetForegroundWindow($note); $null = [K]::Wait($editor, $true, 1000)
        [K]::Press([byte[]]($win, $space)); [K]::Wait($menu, $true, 2000)
        Start-Sleep -Milliseconds 120
        if ($i -eq 5) { $shell.Refresh(); $gdi = [K]::GetGuiResources($shell.Handle, 0); $user = [K]::GetGuiResources($shell.Handle, 1); $private = $shell.PrivateMemorySize64 }
        [K]::Press([byte[]](,$esc)); $null = [K]::Wait($menu, $false, 1000); Start-Sleep -Milliseconds 120
    })
    $sorted = @($times | Sort-Object)
    Write-Line ('     open: p50 {0:n0} ms, p95 {1:n0} ms, max {2:n0} ms' -f $sorted[19], $sorted[37], $sorted[39])
    Assert-That '40 openings in a row all open' ($sorted[0] -ge 0) ($times -join ' ')
    $shell.Refresh()
    $grown = "GDI $gdi -> $([K]::GetGuiResources($shell.Handle, 0)), USER $user -> $([K]::GetGuiResources($shell.Handle, 1)), private $([int]($private / 1KB)) -> $([int]($shell.PrivateMemorySize64 / 1KB)) KB"
    Write-Line "     $grown"
    Assert-That 'and leak no handles' (([K]::GetGuiResources($shell.Handle, 0) - $gdi) -le 5 -and ([K]::GetGuiResources($shell.Handle, 1) - $user) -le 5) $grown

    foreach ($class in 'WinarchyShellDock', $menu) {
        $window = [K]::Find($class, $null)
        [void][K]::PostMessage($window, 0x10, 0, 0)   # lo que manda Alt+F4
        Start-Sleep -Milliseconds 300
        Assert-That "$class survives Alt+F4" ($window -ne 0 -and [K]::Find($class, $null) -eq $window) $window
    }

    $game = New-Object Windows.Forms.Form -Property @{ FormBorderStyle = 'None'; Bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds; StartPosition = 'Manual'; Text = 'game' }
    $game.Show(); [Windows.Forms.Application]::DoEvents(); [void][K]::SetForegroundWindow($game.Handle)
    Start-Sleep -Milliseconds 400; [Windows.Forms.Application]::DoEvents()
    [K]::Press([byte[]]($win, $space))
    Assert-That 'over a fullscreen game Win+Space does nothing' ([K]::Wait($menu, $true, 900) -lt 0) ([K]::Front())
    $game.Close(); [Windows.Forms.Application]::DoEvents()
    [void][K]::SetForegroundWindow($note); Start-Sleep -Milliseconds 400

    [void][K]::NtSuspendProcess($shell.Handle)
    [K]::Press([byte[]]($win, $alt, $space))
    $w = [K]::Wait('AutoHotkeyGUI', $true, 3000)
    Assert-That "with the shell hung the palette opens ($([int]$w) ms)" ($w -ge 0 -and $w -lt 1500) ([K]::Front())
    Start-Sleep -Milliseconds 400
    Save-Screen 7-fallback
    [void][K]::NtResumeProcess($shell.Handle)
    Start-Sleep -Milliseconds 1200
    Assert-That 'and the shell does not open its menu late' ([K]::Front() -eq 'AutoHotkeyGUI') ([K]::Front())
    Send-Key $esc; Start-Sleep -Milliseconds 300
    [void][K]::SetForegroundWindow($note); Start-Sleep -Milliseconds 300

    Remove-Item C:\repo\state\bin\old.exe -ErrorAction SilentlyContinue
    Rename-Item C:\repo\state\bin\winarchy-shell.exe old.exe
    $shell.Kill(); $shell.WaitForExit()
    [void][K]::SetForegroundWindow($note); Start-Sleep -Milliseconds 300
    [K]::Press([byte[]]($win, $esc))
    $w = [K]::Wait('AutoHotkeyGUI', $true, 3000)
    Assert-That "without a shell the palette opens at once ($([int]$w) ms)" ($w -ge 0 -and $w -lt 400) ([K]::Front())
    Start-Sleep -Milliseconds 400
    Send-Text 'shut'
    Send-Key $enter; Send-Key $enter; Start-Sleep -Milliseconds 300
    Save-Screen 8-fallback-confirm
    Assert-That 'and it also asks twice before shutting down' ([K]::Front() -eq 'AutoHotkeyGUI') ([K]::Front())
    Send-Key $esc; Send-Key $esc
}
catch { Assert-That 'the probe finishes' $false "$_ $($_.ScriptStackTrace)" }
Copy-Item C:\repo\state\*.log C:\sandbox -ErrorAction SilentlyContinue
exit $script:failed
