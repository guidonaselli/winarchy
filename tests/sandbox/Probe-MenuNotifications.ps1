# Runs in the sandbox: a controlled toast opened from its popup and from the Win+N panel, with real clicks and keys; the target it carries is what must arrive.
$log = 'C:\sandbox\menu.log'
. "$PSScriptRoot\Menu-Keys.ps1"
$popup, $panel, $opened = 'WinarchyShellNotification', 'WinarchyShellCenter', 'C:\opened.txt'
$aumid = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe'
[void][Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
[void][Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom, ContentType = WindowsRuntime]
function Send-Toast($Title, $Attributes) {
    $xml = New-Object Windows.Data.Xml.Dom.XmlDocument
    $xml.LoadXml("<toast $Attributes><visual><binding template=`"ToastGeneric`"><text>$Title</text><text>body of $Title</text></binding></visual></toast>")
    [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($aumid).Show((New-Object Windows.UI.Notifications.ToastNotification $xml))
}
function Wait-For([scriptblock]$Check, [int]$Seconds = 10) {
    $w = [Diagnostics.Stopwatch]::StartNew()
    do { if (& $Check) { return $true }; Start-Sleep -Milliseconds 100 } while ($w.Elapsed.TotalSeconds -lt $Seconds)
    $false
}
function Get-Opened { @(Get-Content $opened -ErrorAction SilentlyContinue | ForEach-Object { $_.Trim('" ') } | Where-Object { $_ }) }
function Test-Shown($Class) { [K]::IsWindowVisible([K]::Find($Class, $null)) }
function Get-Text($Class) { @([Windows.Automation.AutomationElement]::FromHandle([K]::Find($Class, $null)).FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }) -join ' | ' }
# los clics de los primeros 500 ms no cuentan: pueden ser de otra cosa
function Wait-Popup($Text) { (Wait-For { (Test-Shown $popup) -and (Get-Text $popup) -match $Text }); Start-Sleep -Milliseconds 700 }
function Open-Panel { [K]::Press([byte[]]($win, 0x4E)); [K]::Wait($panel, $true, 3000) -ge 0; Start-Sleep -Milliseconds 700 }
function Assert-Opened($What, [string[]]$Want) {
    $null = Wait-For { (Get-Opened).Count -ge $Want.Count }
    Start-Sleep -Milliseconds 1200   # lo que se abriera de más
    $got = Get-Opened
    Assert-That $What (($got -join ',') -eq ($Want -join ',')) ($got -join ',')
}
try {
    New-Item -ItemType Directory C:\repo\state\bin -Force | Out-Null
    Copy-Item C:\src\config, C:\src\assets, C:\src\themes, C:\src\module, C:\src\bin, C:\src\scripts C:\repo -Recurse
    Remove-Item C:\repo\config\ahk\user*.ahk -ErrorAction SilentlyContinue
    Copy-Item C:\sandbox\bin\winarchy-shell.exe C:\repo\state\bin
    foreach ($pair in @('current-theme', 'gruvbox'), @('bar', 'native'), @('bar-dock', 'float'), @('lang', 'en')) { Set-Content "C:\repo\state\$($pair[0])" $pair[1] -NoNewline }
    $env:PATH += ';C:\pwsh'
    Set-Content C:\open.cmd '@>>C:\opened.txt echo "%~1"'
    $class = 'HKCU:\Software\Classes\winarchytest'
    New-Item "$class\shell\open\command" -Force | Out-Null
    Set-ItemProperty $class 'URL Protocol' ''
    Set-ItemProperty "$class\shell\open\command" '(default)' 'cmd.exe /c C:\open.cmd "%1"'

    # con Explorer vivo Windows dibuja su aviso encima del nuestro y se lleva el clic
    Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon' AutoRestartShell 0
    Get-Process explorer -ErrorAction SilentlyContinue | Stop-Process -Force
    $shell = Start-Process C:\repo\state\bin\winarchy-shell.exe -ArgumentList '--session-shell', '--root', 'C:\repo' -WindowStyle Hidden -PassThru
    $null = $shell.Handle
    Assert-That 'the shell runs as the session shell' (Wait-For { Test-Path C:\repo\state\shell-session-* } 20) $shell.ExitCode
    $status = Get-ChildItem C:\repo\state\shell-session-* | Select-Object -First 1
    Set-Content ($status.FullName -replace 'shell-session-', 'session-shell-') ((Get-Content $status.FullName -Raw).Trim() -split '\|')[2] -NoNewline
    Start-Process C:\ahk\AutoHotkey64.exe -ArgumentList '/ErrorStdOut', 'C:\repo\config\ahk\winarchy.ahk'
    Start-Sleep 8

    Send-Toast 'from popup' 'launch="winarchytest:chat?id=1&amp;from=popup" activationType="protocol"'
    Assert-That 'the popup shows the toast' (Wait-Popup 'from popup') (Get-Text $popup)
    Save-Screen n1-popup
    Click-Name $popup '^from popup'
    Assert-Opened 'a click on the popup opens exactly its target, once' 'winarchytest:chat?id=1&from=popup'
    Assert-That 'and the popup goes away' (Wait-For { -not (Test-Shown $popup) } 3)

    Send-Toast 'from panel' 'launch="winarchytest:chat?id=2" activationType="protocol"'
    $null = Wait-For { Test-Shown $popup }
    Assert-That 'Win+N opens the panel' (Open-Panel) ([K]::Front())
    Assert-That 'with the panel open the popup is not on top of it' (Wait-For { -not (Test-Shown $popup) } 3)
    Assert-That 'the panel lists the toast' ((Get-Text $panel) -match 'from panel') (Get-Text $panel)
    Assert-That 'and no longer the one opened from its popup' ((Get-Text $panel) -notmatch 'from popup') (Get-Text $panel)
    Save-Screen n2-panel
    Send-Key 0x24; Send-Key $enter
    Assert-Opened 'Enter on the newest one opens exactly its target, once' 'winarchytest:chat?id=1&from=popup', 'winarchytest:chat?id=2'
    Assert-That 'and the panel closes' (Wait-For { -not (Test-Shown $panel) } 3) ([K]::Front())

    Send-Toast 'by mouse' 'launch="winarchytest:chat?id=3" activationType="protocol"'
    $null = Wait-For { Test-Shown $popup }
    $null = Open-Panel
    Assert-That 'an opened toast is gone from the panel' ((Get-Text $panel) -notmatch 'from panel') (Get-Text $panel)
    Click-Name $panel 'by mouse'
    Start-Sleep -Milliseconds 500
    Save-Screen n3-selected
    if (Test-Shown $panel) { Write-Line "       after one click: $(Get-Text $panel)"; Send-Key $enter }
    Assert-Opened 'the mouse and Enter open that one' 'winarchytest:chat?id=1&from=popup', 'winarchytest:chat?id=2', 'winarchytest:chat?id=3'

    # sin un enlace que Windows seguiría, abre la app y nunca el enlace
    foreach ($case in @('no link', ''), @('unknown link', 'launch="winarchynobody:x" activationType="protocol"'), @('own arguments', 'launch="winarchytest:chat?id=9"')) {
        $before = @(Get-Process powershell).Count
        Send-Toast $case[0] $case[1]
        Assert-That "$($case[0]): the popup shows it" (Wait-Popup $case[0]) (Get-Text $popup)
        Save-Screen "n4-$($case[0] -replace ' ', '-')"
        Click-Name $popup "^$($case[0])"
        Assert-That "$($case[0]): opens the app that sent it" (Wait-For { @(Get-Process powershell).Count -gt $before }) "$before, now $(@(Get-Process powershell).Count), popup $(Test-Shown $popup), front $([K]::Front()) $([K]::Title([K]::GetForegroundWindow()))"
        Save-Screen "n5-$($case[0] -replace ' ', '-')"
        Start-Sleep 1
    }
    Assert-Opened 'none of those followed a link' 'winarchytest:chat?id=1&from=popup', 'winarchytest:chat?id=2', 'winarchytest:chat?id=3'

    # todos los popups salen en el mismo lugar: ni el segundo clic ni una suelta tardía son del siguiente
    $seen = 'winarchytest:chat?id=1&from=popup', 'winarchytest:chat?id=2', 'winarchytest:chat?id=3'
    foreach ($n in 5, 6) { Send-Toast "double $n" "launch=`"winarchytest:chat?id=$n`" activationType=`"protocol`"" }
    $null = Wait-Popup 'double 5'
    Click-Name $popup '^double 5'
    foreach ($i in 1..4) { Start-Sleep -Milliseconds 60; foreach ($f in 2, 4) { [K]::mouse_event($f, 0, 0, 0, [UIntPtr]::Zero) } }
    $seen += 'winarchytest:chat?id=5'
    Assert-Opened 'clicking again and again opens only the popup that was there' $seen
    Assert-That 'and the next one is still waiting' ((Test-Shown $popup) -and (Get-Text $popup) -match 'double 6') (Get-Text $popup)
    Click-Name $popup '^double 6'
    $seen += 'winarchytest:chat?id=6'
    Assert-Opened 'which opens with its own click' $seen
    foreach ($n in 7, 8) { Send-Toast "held $n" "launch=`"winarchytest:chat?id=$n`" activationType=`"protocol`"" }
    $null = Wait-Popup 'held 7'
    [K]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    Assert-That 'a popup expires with the button held' (Wait-Popup 'held 8') (Get-Text $popup)
    [K]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Assert-Opened 'letting go over the next one opens nothing' $seen
    Assert-That 'the shell is alive' (-not $shell.HasExited) $shell.ExitCode
}
catch { Assert-That 'the probe ran to the end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; Save-Screen n9-error }
Copy-Item C:\repo\state\*.log C:\sandbox -ErrorAction SilentlyContinue
exit $script:failed
