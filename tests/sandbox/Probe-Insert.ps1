# Runs in the sandbox, without Explorer: the emoji and clipboard menus with real keys, and what ends up written in the window that was in front.
$log = 'C:\sandbox\menu.log'
. "$PSScriptRoot\Menu-Keys.ps1"
$ctrl, $clipKey = 0x11, 'HKCU:\Software\Microsoft\Clipboard'
function Emoji([int[]]$Codes) { -join ($Codes | ForEach-Object { [char]::ConvertFromUtf32($_) }) }
function Start-Editor($Title) {
    Start-Process powershell.exe -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Hidden', '-File', 'C:\repo\editor.ps1', $Title
    for ($i = 0; $i -lt 120; $i++) { Start-Sleep -Milliseconds 500; if ($h = [K]::Find($null, $Title)) { if ($h -ne [IntPtr]::Zero) { break } } }
    Start-Sleep 1
    [void][K]::SetForegroundWindow($h); Start-Sleep -Milliseconds 400
    $h
}
function Get-Written { if (Test-Path C:\repo\editor.txt) { [IO.File]::ReadAllText('C:\repo\editor.txt') } else { '' } }
function Choose([byte[]]$Keys, $Text, $Shot) {
    $script:opened = Open-Menu $Keys
    Start-Sleep -Milliseconds 700
    if ($Text) { Send-Text $Text }
    if ($Shot) { Save-Screen $Shot }
    Send-Key $enter
    Start-Sleep -Milliseconds 900
}
try {
    New-Item -ItemType Directory C:\repo\state\bin -Force | Out-Null
    Copy-Item C:\src\config, C:\src\assets, C:\src\themes, C:\src\module, C:\src\bin, C:\src\scripts C:\repo -Recurse
    Copy-Item C:\sandbox\theme.ini C:\repo\config\ahk -Force
    Copy-Item C:\sandbox\bin\winarchy-shell.exe C:\repo\state\bin
    Remove-Item C:\repo\config\ahk\user*.ahk -ErrorAction SilentlyContinue
    foreach ($pair in @('current-theme', 'gruvbox'), @('bar', 'native'), @('bar-dock', 'float'), @('lang', 'en')) { Set-Content "C:\repo\state\$($pair[0])" $pair[1] -NoNewline }
    Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon' AutoRestartShell 0 -ErrorAction SilentlyContinue
    if (-not (Test-Path $clipKey)) { New-Item $clipKey -Force | Out-Null }
    Set-ItemProperty $clipKey EnableClipboardHistory 1 -Type DWord
    # una tarea de Windows recién instalado abre una consola que le saca el foco al menú
    $region = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\rgnupdt.exe'
    New-Item $region -Force | Out-Null
    Set-ItemProperty $region Debugger C:\Windows\System32\systray.exe
    Stop-Process -Name explorer -Force
    Start-Sleep 2
    $env:PATH += ';C:\pwsh'
    Start-Process C:\repo\state\bin\winarchy-shell.exe -ArgumentList '--session-shell', '--root', 'C:\repo' -WindowStyle Hidden
    for ($i = 0; $i -lt 40 -and -not (Test-Path C:\repo\state\shell-session-*); $i++) { Start-Sleep -Milliseconds 500 }
    $status = Get-ChildItem C:\repo\state\shell-session-* | Select-Object -First 1
    Assert-That 'the shell runs as the session shell' $status
    # sin este archivo AHK cree que la sesión arrancó con Explorer
    Set-Content ($status.FullName -replace 'shell-session-', 'session-shell-') ((Get-Content $status.FullName -Raw).Trim() -split '\|')[2] -NoNewline
    # las teclas simuladas no cuentan como físicas y ese vigilante las soltaría a mitad del atajo
    $ahk = 'C:\repo\config\ahk\winarchy.ahk'
    [IO.File]::WriteAllText($ahk, [IO.File]::ReadAllText($ahk).Replace('SetTimer(ReconcileModifiers, 200)', ''), (New-Object Text.UTF8Encoding $true))
    [K]::Gap = 15
    Start-Process C:\ahk\AutoHotkey64.exe -ArgumentList '/ErrorStdOut', 'C:\repo\config\ahk\winarchy.ahk'
    Set-Content C:\repo\editor.ps1 'param($Title) Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form -Property @{ Text = $Title; Width = 700; Height = 260 }; $t = New-Object Windows.Forms.TextBox -Property @{ Multiline = $true; Dock = "Fill"; Font = "Segoe UI Emoji,20" }; $t.Add_TextChanged({ [IO.File]::WriteAllText("C:\repo\$Title.txt", $t.Text) }); $f.Controls.Add($t); [Windows.Forms.Application]::Run($f)'
    $editor = Start-Editor 'editor'
    Start-Sleep 5
    Assert-That 'the guest runs without Explorer' (-not (Get-Process explorer -ErrorAction SilentlyContinue))

    [Windows.Forms.Clipboard]::SetText('first text'); Start-Sleep 1
    [Windows.Forms.Clipboard]::SetText("second`r`n   line two"); Start-Sleep 1
    $private = New-Object Windows.Forms.DataObject
    $private.SetText('hidden secret')
    $private.SetData('CanIncludeInClipboardHistory', (New-Object IO.MemoryStream (, [byte[]](0, 0, 0, 0))))
    [Windows.Forms.Clipboard]::SetDataObject($private, $true); Start-Sleep 1
    [Windows.Forms.Clipboard]::SetImage((New-Object Drawing.Bitmap 40, 40)); Start-Sleep 1
    [void][K]::SetForegroundWindow($editor); Start-Sleep -Milliseconds 400

    $ms = Open-Menu $win, $ctrl, 0x45
    Assert-That 'Win+Ctrl+E opens the emoji menu' ($ms -ge 0) ([K]::Front())
    Start-Sleep -Milliseconds 500
    $names = Get-Names
    Assert-That 'with its nine groups' (@($names -match ':(Smileys & Emotion|People & Body|Animals & Nature|Food & Drink|Travel & Places|Activities|Objects|Symbols|Flags)').Count -eq 9) ($names -join ' | ')
    Save-Screen 1-groups
    Send-Key $enter; Save-Screen 2-smileys
    Send-Key $esc; Send-Key $esc
    Assert-That 'and leaves writing nothing' ((Get-Written) -eq '') (Get-Written)

    Choose ($win, $ctrl, 0x45) 'grinning face' '3-search'
    $want = Emoji 0x1F600
    Assert-That 'an emoji is written in the window that was in front' ((Get-Written) -ceq $want) (Get-Written)
    Choose ($win, $ctrl, 0x45) 'man technologist'
    $want += Emoji 0x1F468, 0x200D, 0x1F4BB
    Assert-That 'one made of several parts arrives whole' ((Get-Written) -ceq $want) (Get-Written)
    Choose ($win, $ctrl, 0x45) 'argentina'
    $want += Emoji 0x1F1E6, 0x1F1F7
    Assert-That 'and so does a flag' ((Get-Written) -ceq $want) (Get-Written)
    Assert-That 'the clipboard keeps what it had' ([Windows.Forms.Clipboard]::ContainsImage())

    $ms = Open-Menu $win, $ctrl, 0x56
    Assert-That 'Win+Ctrl+V opens the clipboard menu' ($ms -ge 0) ([K]::Front())
    Start-Sleep -Milliseconds 900
    $names = Get-Names
    Assert-That 'with the texts in one line and the image' ((@($names -match ':(first text|second line two|Image)$')).Count -eq 3) ($names -join ' | ')
    Assert-That 'and without what its owner marked as private' (-not ($names -match 'hidden')) ($names -join ' | ')
    Save-Screen 4-clipboard
    Send-Key $esc
    $names = Get-Names
    Assert-That 'once closed, a screen reader no longer finds what was copied' (-not ($names -match 'first text|line two')) ($names -join ' | ')
    $ms = Open-Menu $win, $space
    Assert-That 'the main menu opens' ($ms -ge 0) ([K]::Front())
    Choose ($win, $ctrl, 0x45) 'red heart'
    $want += Emoji 0x2764, 0xFE0F
    Assert-That 'opened over the main menu, it writes in the window behind' ((Get-Written) -ceq $want) (Get-Written)
    Choose ($win, $ctrl, 0x56) 'first'
    $want += 'first text'
    Assert-That 'the chosen text is pasted' ((Get-Written) -ceq $want) (Get-Written)
    Save-Screen 5-written
    $kept = Get-ChildItem C:\repo\state, $env:TEMP -Recurse -File -ErrorAction SilentlyContinue | Where-Object Length -lt 5MB | Select-String -SimpleMatch 'first text', 'line two' -List
    Assert-That 'what was copied is in no file' (-not $kept) ($kept.Path -join ', ')

    if (Test-Path 'C:\Program Files\WezTerm\wezterm-gui.exe') {
        Set-Content C:\repo\read.ps1 '[Console]::InputEncoding = [Console]::OutputEncoding = [Text.UTF8Encoding]::new(); $line = Read-Host "type"; [IO.File]::WriteAllText("C:\repo\typed.txt", $line); $line; Start-Sleep 60'
        # el invitado no tiene OpenGL: WezTerm trae el de Mesa
        Copy-Item 'C:\Program Files\WezTerm' C:\wezterm -Recurse; Copy-Item C:\wezterm\mesa\opengl32.dll C:\wezterm
        Start-Process C:\wezterm\wezterm-gui.exe -ArgumentList '-n', 'start', '--', 'C:\pwsh\pwsh.exe', '-NoProfile', '-File', 'C:\repo\read.ps1'
        for ($i = 0; $i -lt 60 -and ($h = [K]::Find('org.wezfurlong.wezterm', $null)) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 500 }
        Start-Sleep 4
        # debajo del editor, que la tapa en parte
        [K]::Click(800, 600, $false); Start-Sleep -Milliseconds 400
        $front = [K]::Front()
        Choose ($win, $ctrl, 0x45) 'grinning face'
        Choose ($win, $ctrl, 0x45) 'man technologist'
        Choose ($win, $ctrl, 0x56) 'first'
        Save-Screen 6-wezterm
        Send-Key $enter; Start-Sleep 1
        $typed = [string](Get-Content C:\repo\typed.txt -Raw -Encoding UTF8 -ErrorAction SilentlyContinue)
        Assert-That 'WezTerm gets the emojis and the paste' ($typed -ceq "$(Emoji 0x1F600)$(Emoji 0x1F468, 0x200D, 0x1F4BB)first text") "front $front, '$typed'"
        Stop-Process -Name wezterm-gui -Force -ErrorAction SilentlyContinue; Start-Sleep 1
    }

    $gone = Start-Editor 'gone'
    $null = Open-Menu $win, $ctrl, 0x45
    Send-Text 'grinning face'
    [void][K]::PostMessage($gone, 0x10, [IntPtr]::Zero, [IntPtr]::Zero); Start-Sleep 1
    Send-Key $enter; Start-Sleep 2
    Save-Screen 7-gone
    Assert-That 'with its window closed, nothing is written in another one' ((Get-Written) -ceq $want) (Get-Written)

    Set-ItemProperty $clipKey EnableClipboardHistory 0 -Type DWord
    [void][K]::SetForegroundWindow($editor); Start-Sleep -Milliseconds 500
    $null = Open-Menu $win, $ctrl, 0x56
    Start-Sleep -Milliseconds 900
    $names = Get-Names
    Save-Screen 8-off
    Assert-That 'with the history off it says so and offers Settings' (($names -match 'history is off') -and ($names -match 'Turn it on')) ($names -join ' | ')
    Send-Key $esc
}
catch { $script:failed++; Write-Line "FAIL $_ $($_.ScriptStackTrace)" }
Get-ChildItem C:\repo\state -Recurse -Filter *.log -ErrorAction SilentlyContinue | Copy-Item -Destination C:\sandbox -ErrorAction SilentlyContinue
Write-Line "$script:failed failed"
exit $script:failed
