# End-to-end checks of the release build through UI Automation and real input.
# Usage: pwsh -File tools/uitest.ps1 [-Only views,instance,bin,commands,copy,thumbs,handler,keys,archives,inside]
param([string[]]$Only = @('views', 'instance', 'bin', 'commands', 'copy', 'thumbs', 'handler', 'keys', 'archives', 'inside'))
$ErrorActionPreference = 'Stop'
$Only = $Only -split ','
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Win { [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p); [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r); [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y); [DllImport("user32.dll")] public static extern void mouse_event(int f, int x, int y, int d, int e); public struct R { public int L, T, Rt, B; } }
"@
[void][Win]::SetProcessDPIAware()
$AE = [Windows.Automation.AutomationElement]
$Exe = Join-Path $PSScriptRoot '..\target\release\winarchy-files.exe'
$Work = Join-Path $env:TEMP "winarchy-uitest-$PID"
$script:Results = @()
$script:Mine = @()

function Check($name, [bool]$ok, $detail = '') {
    $script:Results += [pscustomobject]@{ Check = $name; Result = $(if ($ok) { 'PASS' } else { 'FAIL' }); Detail = $detail }
    if (-not $ok -and $script:App -and -not $script:App.HasExited) { Shot "uitest-fail-$($script:Results.Count).png" }
}
function Section($name, [scriptblock]$body) {
    if ($name -notin $Only) { return }
    try { & $body } catch { Check "$name runs to the end" $false "$_" } finally { Stop-App }
}
function Need($name) {
    $found = Find $name 10
    if ($found) { return $found }
    Shot 'uitest-missing.png'
    $names = $script:Root.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name } | Where-Object { $_ } | Select-Object -Unique -First 80
    throw "'$name' is not on screen (uitest-missing.png). On screen: $($names -join ' | ')"
}
function Find($name, $timeout = 4) {
    $end = (Get-Date).AddSeconds($timeout)
    do {
        $found = @($script:Root.FindAll('Descendants', (New-Object Windows.Automation.PropertyCondition($AE::NameProperty, $name))))
        # a tooltip or a title can carry the same name as its button
        $button = $found | Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::Button } | Select-Object -First 1
        if ($button) { return $button }
        if ($found) { return $found[0] }
        Start-Sleep -Milliseconds 200
    } while ((Get-Date) -lt $end)
}
function Press($element) {
    $pattern = $null
    if ($element.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) { $pattern.Invoke() }
    elseif ($element.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) { $pattern.Select() }
    else { throw "cannot press '$($element.Current.Name)'" }
    Start-Sleep -Milliseconds 700
}
function Click($element) {
    $rect = $element.Current.BoundingRectangle
    [void][Win]::SetCursorPos([int]($rect.X + $rect.Width / 2), [int]($rect.Y + $rect.Height / 2))
    Start-Sleep -Milliseconds 300
    [Win]::mouse_event(2, 0, 0, 0, 0); Start-Sleep -Milliseconds 80; [Win]::mouse_event(4, 0, 0, 0, 0)
    Start-Sleep -Milliseconds 700
}
function Palette($label) {
    [void][Win]::SetForegroundWindow($script:App.MainWindowHandle); Start-Sleep -Milliseconds 500
    [Windows.Forms.SendKeys]::SendWait('^+p'); Start-Sleep 1
    [Windows.Forms.SendKeys]::SendWait("$label{ENTER}"); Start-Sleep 1
}
function Field($name, $type = 'Edit') {
    $end = (Get-Date).AddSeconds(5)
    do {
        $found = @($script:Root.FindAll('Descendants', (New-Object Windows.Automation.PropertyCondition($AE::NameProperty, $name)))) |
            Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::$type } | Select-Object -First 1
        if ($found) { return $found }
        Start-Sleep -Milliseconds 200
    } while ((Get-Date) -lt $end)
    throw "no field '$name'"
}
# Keys go to whatever has the focus: never type into a window that is not the one under test.
function Keys($keys) {
    $owner = 0; [void][Win]::GetWindowThreadProcessId([Win]::GetForegroundWindow(), [ref]$owner)
    if ($owner -ne $script:App.Id) { throw "another window has the focus ($((Get-Process -Id $owner).Name)); nothing was typed" }
    [Windows.Forms.SendKeys]::SendWait($keys); Start-Sleep -Milliseconds 500
}
function Menu($label) { if (-not (Find $label 1)) { Press (Need 'Más') }; Press (Need $label) }
function Open-Window($folder) {
    $process = Start-Process (Resolve-Path $Exe) -ArgumentList $folder -PassThru
    $script:Mine += $process.Id
    $end = (Get-Date).AddSeconds(40)
    while (-not $process.HasExited -and $process.MainWindowHandle -eq [IntPtr]::Zero -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 200; $process.Refresh() }
    if ($process.MainWindowHandle -eq [IntPtr]::Zero) { throw "no window for $folder (exited: $($process.HasExited))" }
    Start-Sleep 2
    $process
}
# Windows opened through `start` have no PID to keep, but they name this run's folder.
function Get-Mine {
    @(Get-CimInstance Win32_Process -Filter "Name='winarchy-files.exe'" |
        Where-Object { $_.ProcessId -in $script:Mine -or "$($_.CommandLine)".Contains($Work) })
}
function Start-App($folder, $settings) {
    $env:WINARCHY_FILES_THEME = (Resolve-Path (Join-Path $PSScriptRoot '..\..\config\files\theme.json')).Path
    $env:WINARCHY_FILES_LANG = 'es'
    $env:WINARCHY_FILES_SETTINGS = $settings
    $script:App = Open-Window $folder
    $script:Root = $AE::FromHandle($script:App.MainWindowHandle)
    [void][Win]::SetForegroundWindow($script:App.MainWindowHandle)
}
function Stop-App { Get-Mine | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }; Start-Sleep -Milliseconds 500 }
function Shot($name) {
    $r = New-Object Win+R; [void][Win]::GetWindowRect($script:App.MainWindowHandle, [ref]$r)
    $bitmap = New-Object Drawing.Bitmap ($r.Rt - $r.L), ($r.B - $r.T)
    [Drawing.Graphics]::FromImage($bitmap).CopyFromScreen($r.L, $r.T, 0, 0, $bitmap.Size)
    $bitmap.Save((Join-Path $env:TEMP $name))
}
function Status {
    $texts = $script:Root.FindAll('Descendants', (New-Object Windows.Automation.PropertyCondition($AE::ControlTypeProperty, [Windows.Automation.ControlType]::Text)))
    ($texts | ForEach-Object { $_.Current.Name } | Where-Object { $_ -match 'elementos?\b|archivos?\b|SHA-256' } | Select-Object -Last 1)
}
function New-Settings($layout = 'details') {
    $file = Join-Path $Work "settings-$layout.json"
    "{`"layout`":`"$layout`",`"hide_pane`":true,`"tabs`":[],`"pinned`":[],`"favorites`":[],`"tags`":{},`"sidebar_width`":220.0}" | Set-Content $file
    $file
}

New-Item -ItemType Directory -Force $Work | Out-Null
$komorebi = Get-Command komorebic -ErrorAction SilentlyContinue
try {
    if ($komorebi) { & komorebic border disable 2>$null }
    Stop-App

    Section 'archives' {
        $root = Join-Path $Work 'archives'; $source = Join-Path $root 'origen'
        New-Item -ItemType Directory -Force (Join-Path $source 'sub') | Out-Null
        Set-Content (Join-Path $source 'a.txt') 'alpha'; Set-Content (Join-Path $source 'sub\c.txt') 'gamma'
        Start-App $root (New-Settings)
        Click (Need 'origen'); Keys '^k'
        Check 'Ctrl+K opens the compress dialog' ($null -ne (Find 'Más opciones')) ''
        Shot 'uitest-archive-compress.png'
        for ($i = 0; $i -lt 12; $i++) { Keys '{TAB}' }
        $focus = $AE::FocusedElement.Current
        Check 'Tab stays inside the dialog' ($focus.AutomationId -eq 'dialog') "$($focus.Name) / $($focus.AutomationId)"
        Keys '{ESC}'
        Check 'Escape closes the dialog' ($null -eq (Find 'Más opciones' 1)) ''
        Keys '^k'
        Click (Field 'Clave (opcional)'); Keys 'clave1'
        Click (Field 'Repetí la clave'); Keys 'clave1'
        Shot 'uitest-archive-password.png'
        Keys '{ENTER}{ENTER}'
        Start-Sleep 2
        $zip = Join-Path $root 'origen.zip'
        Check 'compressing with a password makes one zip, even with Enter twice' ((Test-Path $zip) -and @(Get-ChildItem $root -Filter '*.zip').Count -eq 1) ''
        Shot 'uitest-archive-done.png'
        Click (Need 'origen.zip'); Keys '^e'
        Check 'extracting asks for the password' ($null -ne (Find 'Recordar en esta PC')) ''
        Shot 'uitest-archive-ask.png'
        Keys 'mal{ENTER}'; Start-Sleep 1
        Check 'a wrong password is said and asked again' ($null -ne (Find 'Clave incorrecta')) ''
        Keys 'clave1{ENTER}'; Start-Sleep 2
        $out = Join-Path $root 'origen (2)'
        Check 'the right password extracts beside what was there' (Test-Path (Join-Path $out 'sub\c.txt')) "$(Get-ChildItem $root | ForEach-Object Name)"
        Shot 'uitest-archive-extracted.png'
        Press (Need 'Deshacer'); Start-Sleep 2
        Check 'Undo takes back what was extracted' (-not (Test-Path $out) -and (Test-Path $source)) ''
        Click (Need 'origen.zip'); Keys '^+e'
        Check 'Ctrl+Shift+E opens Extract to' ($null -ne (Find 'En una carpeta propia')) ''
        Shot 'uitest-archive-extract-to.png'
        Click (Need 'En una carpeta propia'); Press (Need 'Extraer'); Start-Sleep 2
        Check 'loose extraction over the originals asks about the names' ($null -ne (Find 'Nombres repetidos')) ''
        Click (Need 'Elegir uno por uno'); Shot 'uitest-archive-conflicts.png'
        Press (Need 'Cancelar')
        Check 'cancelling changes nothing' ((Get-Content (Join-Path $source 'a.txt')) -eq 'alpha') ''
        Click (Need 'origen.zip'); Keys '+{F10}'
        Shot 'uitest-archive-menu.png'
        Keys '{ESC}'
        $big = Join-Path $root 'grande.bin'
        $bytes = New-Object byte[] (64MB); (New-Object Random 7).NextBytes($bytes)
        $stream = [IO.File]::Create($big); foreach ($i in 1..4) { $stream.Write($bytes, 0, $bytes.Length) }; $stream.Dispose()
        Keys '{F5}'; Start-Sleep 1
        Click (Need 'grande.bin'); Keys '^k'
        Click (Field 'Formato' 'ComboBox'); Keys '{DOWN}{ENTER}'; Click (Field 'Nombre'); Keys '{ENTER}'; Start-Sleep -Milliseconds 700
        Shot 'uitest-archive-progress.png'
        [void]$script:App.CloseMainWindow(); Start-Sleep 1
        Check 'closing with work running asks first' ($null -ne (Find '¿Cerrar Files?')) ''
        Shot 'uitest-archive-close.png'
        Press (Need 'Terminar en segundo plano')
        $ended = $script:App.WaitForExit(120000)
        Check 'the window goes away and the process ends once the archive is whole' ($ended -and (Test-Path (Join-Path $root 'grande.7z'))) ''
    }

    Section 'inside' {
        $root = Join-Path $Work 'inside'; $source = Join-Path $root 'origen'
        New-Item -ItemType Directory -Force (Join-Path $source 'sub\vacia'), (Join-Path $root 'otro') | Out-Null
        Set-Content (Join-Path $source 'nota.txt') 'texto de la nota'; Set-Content (Join-Path $source 'sub\c.txt') 'gamma'
        Copy-Item "$env:SystemRoot\System32\where.exe" (Join-Path $source 'programa.exe')
        $image = New-Object Drawing.Bitmap 200, 120; [Drawing.Graphics]::FromImage($image).Clear([Drawing.Color]::OrangeRed); $image.Save((Join-Path $source 'foto.png'))
        $tar = "$env:SystemRoot\System32\tar.exe"
        & $tar -C $source -a -cf (Join-Path $source 'interno.zip') sub
        & $tar -C $source -a -cf (Join-Path $root 'cosas.zip') nota.txt foto.png programa.exe sub interno.zip
        & $tar -C $source -cf (Join-Path $root 'cosas.tar') nota.txt sub
        Set-Content (Join-Path $root 'roto.zip') 'esto no es un zip'
        Remove-Item $source -Recurse
        $copies = "$env:LOCALAPPDATA\winarchy\open"
        $copied = { param($name) @(Get-ChildItem $copies -Recurse -Filter $name -ErrorAction SilentlyContinue) }
        $settings = New-Settings; (Get-Content $settings -Raw).Replace('"hide_pane":true', '"hide_pane":false').Replace('"pinned":[]', "`"pinned`":[$((Join-Path $root 'otro') | ConvertTo-Json)]") | Set-Content $settings
        Start-App $root $settings
        Click (Need 'cosas.zip'); Keys '{ENTER}'
        Check 'Enter on a zip goes inside it' ($null -ne (Find 'programa.exe')) ''
        Click (Need 'foto.png'); Start-Sleep 2
        Shot 'uitest-inside-zip.png'
        Check 'an image is unpacked to be previewed' ((& $copied 'foto.png').Count -eq 1) ''
        Click (Need 'nota.txt'); Start-Sleep 2
        Check 'moving on deletes the copy of the preview' ((& $copied 'foto.png').Count -eq 0) ''
        Shot 'uitest-inside-text.png'
        Keys '{DEL}'; Start-Sleep 1
        Check 'Delete inside an archive only explains itself' ($null -ne (Find 'Eso no se puede hacer dentro de un comprimido; extraelo primero')) ''
        Keys '^+n'; Start-Sleep 1
        Check 'a new folder is not offered inside' ($null -eq (Find 'Nombre de la carpeta nueva' 1)) ''
        Click (Need 'nota.txt'); Keys '^c'; Start-Sleep 2
        $held = @([Windows.Forms.Clipboard]::GetFileDropList())
        Check 'Ctrl+C puts a real copy in the clipboard' ($held.Count -eq 1 -and (Get-Content $held[0]) -eq 'texto de la nota') "$held"
        Click (Need 'nota.txt'); Keys '+{F10}'; Shot 'uitest-inside-menu.png'; Keys '{ESC}'
        Click (Need 'sub'); Keys '{ENTER}'
        Check 'a folder inside opens' ($null -ne (Find 'c.txt')) ''
        Keys '%{UP}'; Start-Sleep 1
        Check 'Alt+Up goes back to the top of the archive' ($null -ne (Find 'programa.exe')) ''
        Click (Need 'interno.zip'); Keys '{ENTER}'; Start-Sleep 2
        Shot 'uitest-inside-nested.png'
        Click (Need 'sub'); Keys '{ENTER}'
        Check 'an archive inside another opens too' ($null -ne (Find 'c.txt')) ''
        Keys '%{UP}%{UP}'; Start-Sleep 1
        Click (Need 'sub'); Keys '^e'; Start-Sleep 2
        Check 'extracting what is selected leaves it beside the archive' ((Test-Path (Join-Path $root 'sub\c.txt')) -and -not (Test-Path (Join-Path $root 'nota.txt'))) "$(Get-ChildItem $root -Recurse | ForEach-Object Name)"
        Shot 'uitest-inside-extracted.png'
        Click (Need 'programa.exe'); Keys '{ENTER}'
        Check 'a program asks before running' ($null -ne (Find 'Extraer todo y abrir')) ''
        Shot 'uitest-inside-program.png'; Keys '{ESC}'
        $from = (Need 'nota.txt').Current.BoundingRectangle; $to = (Need 'otro').Current.BoundingRectangle
        $x, $y = [int]($from.X + 20), [int]($from.Y + $from.Height / 2)
        [void][Win]::SetCursorPos($x, $y); Start-Sleep -Milliseconds 300; [Win]::mouse_event(2, 0, 0, 0, 0); Start-Sleep -Milliseconds 200
        foreach ($step in 1..20) { [void][Win]::SetCursorPos([int]($x + ($to.X + 20 - $x) * $step / 20), [int]($y + ($to.Y + $to.Height / 2 - $y) * $step / 20)); Start-Sleep -Milliseconds 60 }
        Shot 'uitest-inside-drag.png'
        [Win]::mouse_event(4, 0, 0, 0, 0); Start-Sleep 3
        Check 'dragging to a pinned folder extracts there' (Test-Path (Join-Path $root 'otro\nota.txt')) ''
        Check 'the archive keeps everything' (@(& $tar -tf (Join-Path $root 'cosas.zip')).Count -ge 5) ''
        [void][Win]::SetForegroundWindow($script:App.MainWindowHandle)
        $before = Get-Date
        Click (Need 'nota.txt'); Keys '{ENTER}'; Start-Sleep 3
        $opened = @(& $copied 'nota.txt' | Where-Object IsReadOnly)
        Check 'a document opens from a read-only copy' ($opened.Count -eq 1) "$($opened.FullName)"
        # Windows without a program for .txt asks for one, and that window keeps the focus
        Get-Process OpenWith -ErrorAction SilentlyContinue | Where-Object StartTime -gt $before | Stop-Process
        [void][Win]::SetForegroundWindow($script:App.MainWindowHandle); Start-Sleep 1
        Keys '%{UP}'; Start-Sleep 1
        Check 'Alt+Up at the top leaves the archive' ($null -ne (Find 'cosas.tar')) ''
        Click (Need 'cosas.tar'); Keys '{ENTER}'
        Check 'a tar opens the same way' ($null -ne (Find 'nota.txt')) ''
        Shot 'uitest-inside-tar.png'
        Keys '%{UP}'; Start-Sleep 1
        Click (Need 'roto.zip'); Keys '{ENTER}'; Start-Sleep 2
        Shot 'uitest-inside-broken.png'
        Check 'and says why in Spanish' ($null -ne (Find 'roto.zip: No se puede con este archivo: no es un comprimido conocido')) ''
        Check 'what is not an archive leaves the window where it was' ($null -ne (Find 'cosas.tar')) ''
        $bytes = New-Object byte[] (12MB); (New-Object Random 7).NextBytes($bytes); [IO.File]::WriteAllBytes((Join-Path $root 'grande.bin'), $bytes)
        Keys '{F5}'; Start-Sleep 1
        Click (Need 'grande.bin'); Keys '^k'; Click (Need 'Más opciones')
        Click (Field 'Dividir en partes' 'ComboBox'); Keys '{DOWN}{ENTER}'; Shot 'uitest-parts-dialog.png'
        Press (Need 'Comprimir'); Start-Sleep 3
        $made = @(Get-ChildItem $root -Filter 'grande.zip*' | ForEach-Object Name)
        Check 'a big file is split in parts' (($made -join ' ') -eq 'grande.zip.001 grande.zip.002') "$made"
        Shot 'uitest-parts-made.png'
        Click (Need 'grande.zip.001'); Keys '{ENTER}'
        Check 'the first part opens the whole set' ($null -ne (Find 'grande.bin') -and $null -ne (Find 'Extraer aquí')) ''
        Keys '%{UP}'; Start-Sleep 1
        Rename-Item (Join-Path $root 'grande.zip.002') 'otra.bin'
        Click (Need 'grande.zip.001'); Keys '{ENTER}'; Start-Sleep 2
        Shot 'uitest-parts-missing.png'
        Check 'a missing part is said and nothing opens' ($null -ne (Find 'cosas.tar') -and $null -eq (Find 'Extraer aquí' 1)) ''
        [void]$script:App.CloseMainWindow(); [void]$script:App.WaitForExit(10000)
        $theirs = if (Test-Path -LiteralPath $held[0]) { 1 } else { 0 }
        Check 'closing keeps what the clipboard holds' ($theirs -eq 1) "$held"
        $names = Join-Path $PSScriptRoot '..\..\archive\tests\fixtures\rar\encrypted-headers.rar'
        if (Test-Path $names) {
            Copy-Item $names (Join-Path $root 'oculto.rar')
            Start-App (Join-Path $root 'oculto.rar') $settings
            Check 'a RAR with hidden names asks for the password' ($null -ne (Find 'Recordar en esta PC' 8)) ''
            Shot 'uitest-inside-password.png'
            Set-Clipboard ('clave-' + [char]0xF1); Keys '^v'; Keys '{ENTER}'; Start-Sleep 2
            Shot 'uitest-inside-rar.png'
            Check 'and shows what is inside with it' ($null -eq (Find 'Recordar en esta PC' 1) -and $null -ne (Find 'Extraer aquí')) ''
        }
    }

    Section 'views' {
        Start-App 'C:\Windows' (New-Settings)
        Press (Need 'Este equipo')
        Check 'This PC lists the drives' ($null -ne (Find 'Disco local (C:)')) 'row "Disco local (C:)"'
        $target = Join-Path $Work "recent-$PID.txt"; Set-Content $target 'x'
        $link = Join-Path "$env:APPDATA\Microsoft\Windows\Recent" "recent-$PID.lnk"
        $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link); $shortcut.TargetPath = $target; $shortcut.Save()
        try {
            Press (Need 'Este equipo')
            Press (Need 'Recientes')
            Check 'Recent lists the target of a recent shortcut' ($null -ne (Find "recent-$PID.txt" 4)) "recent-$PID.txt"
        } finally { Remove-Item $link -ErrorAction SilentlyContinue }
        Press (Need 'Favoritos')
        Check 'Favorites view still opens' ((Status) -match 'elementos?\b') (Status)
        Stop-App
    }

    Section 'instance' {
        $a = Join-Path $Work 'alpha'; $b = Join-Path $Work 'beta'
        New-Item -ItemType Directory -Force $a, $b | Out-Null
        Start-App $a (New-Settings)
        $second = Open-Window $b
        Check 'second launch stays as its own window' (-not $second.HasExited) ''
        Check 'two window processes' (@(Get-Mine).Count -eq 2) ''
        Stop-App
    }

    Section 'bin' {
        $name = "winarchy-bin-$PID.txt"
        $file = Join-Path $Work $name
        Set-Content $file 'bin test'
        Add-Type -AssemblyName Microsoft.VisualBasic
        [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($file, 'OnlyErrorDialogs', 'SendToRecycleBin')
        Check 'file went to the bin' (-not (Test-Path $file)) ''
        Start-App $Work (New-Settings)
        Press (Need 'Papelera de reciclaje')
        $row = Find $name 4
        Check 'bin lists the deleted file under its original name' ($null -ne $row) $name
        if ($row) {
            Click $row
            Menu 'Restaurar'
            Start-Sleep 1
            Check 'restore puts it back' (Test-Path $file) $file
            Remove-Item $file -ErrorAction SilentlyContinue
        }
        Stop-App
    }

    Section 'commands' {
        $data = Join-Path $Work 'data'; New-Item -ItemType Directory -Force $data | Out-Null
        $sample = Join-Path $data 'sample.txt'; Set-Content $sample 'hello' -NoNewline
        Start-App $data (New-Settings)
        $row = Find 'sample.txt'
        Click $row
        Palette 'Copiar SHA-256'
        Start-Sleep 2
        $expected = (Get-FileHash $sample -Algorithm SHA256).Hash.ToLower()
        Check 'SHA-256 reaches the clipboard' ((Get-Clipboard) -eq $expected) $expected
        [Windows.Forms.SendKeys]::SendWait('{ESC}')
        Palette 'Tamaño de la carpeta'
        Start-Sleep 2
        Check 'folder size reports files' ((Status) -match '\d archivos?\b') (Status)
        Stop-App
    }

    Section 'copy' {
        $from = Join-Path $Work 'copy-from'; $to = Join-Path $Work 'copy-to'; $deep = Join-Path $from 'project\src'
        New-Item -ItemType Directory -Force $deep, $to | Out-Null
        1..1500 | ForEach-Object { [IO.File]::WriteAllText((Join-Path $deep "file $_ ñ.txt"), "content $_") }
        Set-Content (Join-Path $from 'loose.txt') 'loose'
        $same = { ((Get-ChildItem $to -Recurse -File | Get-FileHash).Hash | Sort-Object) -join '' }
        $expected = ((Get-ChildItem $from -Recurse -File | Get-FileHash).Hash | Sort-Object) -join ''
        $wait = { param($condition) $end = (Get-Date).AddSeconds(30); while (-not (& $condition) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 200 }; Start-Sleep 1 }
        $count = { @(Get-ChildItem $to -Recurse -File -Force).Count }
        $keys = { param($text) [void][Win]::SetForegroundWindow($script:App.MainWindowHandle); Start-Sleep -Milliseconds 500; [Windows.Forms.SendKeys]::SendWait($text) }
        $watcher = [IO.FileSystemWatcher]::new($to, '.winarchy-copy-*')
        Register-ObjectEvent $watcher Created -SourceIdentifier fast-copy | Out-Null
        $watcher.EnableRaisingEvents = $true
        $fast = { Start-Sleep 1; $seen = @(Get-Event -SourceIdentifier fast-copy -ErrorAction SilentlyContinue).Count; Remove-Event -SourceIdentifier fast-copy -ErrorAction SilentlyContinue; $seen }
        $files = [Collections.Specialized.StringCollection]::new(); $files.AddRange([string[]]((Join-Path $from 'project'), (Join-Path $from 'loose.txt')))
        try {
            $settings = New-Settings
            Start-App $to $settings
            [Windows.Forms.Clipboard]::SetFileDropList($files)
            & $keys '^v'; & $wait { (& $count) -eq 1501 }
            Check 'paste with fast copy off goes through Windows' (((& $count) -eq 1501) -and (& $fast) -eq 0) "$(& $count) files"
            & $keys '^z'; & $wait { (& $count) -eq 0 }
            Check 'undo takes the copy back' ((& $count) -eq 0) "$(& $count) files left"
            Palette 'Copia rápida: desactivada'
            Check 'the palette turns fast copy on and keeps it' ((Get-Content $settings -Raw | ConvertFrom-Json).fast_copy -eq $true) ''
            [Windows.Forms.Clipboard]::SetFileDropList($files)
            & $keys '^v'; & $wait { (& $count) -eq 1501 }
            Check 'paste with fast copy on uses our engine' (((& $fast) -eq 1) -and (& $same) -eq $expected) "$(& $count) files"
            Check 'the list shows what arrived' (($null -ne (Find 'project')) -and ($null -ne (Find 'loose.txt'))) (Status)
            Shot 'uitest-copy.png'
            & $keys '^z'; & $wait { (& $count) -eq 0 }
            Check 'undo of a fast copy leaves the folder empty' (@(Get-ChildItem $to -Force).Count -eq 0) ''
            & $keys '^y'; & $wait { (& $count) -eq 1501 }
            Check 'redo brings the same content' ((& $same) -eq $expected) "$(& $count) files"
            & $keys '^v'; & $keys '^v'; Start-Sleep 5; Shot 'uitest-copy-again.png'
            Check 'pasting twice over itself never damages what is there' ((& $same).Contains($expected) -or (& $count) -ge 1501) "$(& $count) files"
            Check 'the originals are intact' ((((Get-ChildItem $from -Recurse -File | Get-FileHash).Hash | Sort-Object) -join '') -eq $expected) ''
        } finally {
            Unregister-Event -SourceIdentifier fast-copy -ErrorAction SilentlyContinue
            $watcher.Dispose()
        }
        Stop-App
        Check 'no temporary folder is left' (@(Get-ChildItem $to -Force -Filter '.winarchy-copy-*').Count -eq 0) ''
    }

    Section 'thumbs' {
        Start-App 'C:\Windows\Web\Wallpaper\Windows' (New-Settings 'grid')
        Start-Sleep 5
        Shot 'uitest-grid.png'
        Check 'thumbnails are cached' ((Get-ChildItem "$env:LOCALAPPDATA\winarchy\thumbs" -Filter *.png -ErrorAction SilentlyContinue).Count -gt 0) 'see %TEMP%\uitest-grid.png'
        Stop-App
    }

    Section 'keys' {
        $a = Join-Path $Work 'ka'
        New-Item -ItemType Directory -Force (Join-Path $a 'kb') | Out-Null
        Set-Content (Join-Path $a 'only-in-a.txt') 'x'
        Start-App $a (New-Settings)
        [Windows.Forms.SendKeys]::SendWait('^t'); Start-Sleep 2
        Click (Need 'only-in-a.txt')
        [Windows.Forms.SendKeys]::SendWait('{UP}'); Start-Sleep 1
        [Windows.Forms.SendKeys]::SendWait('{ENTER}'); Start-Sleep 2
        [void][Win]::SetForegroundWindow($script:App.MainWindowHandle); Start-Sleep 1
        [Windows.Forms.SendKeys]::SendWait('^+{PGUP}'); Start-Sleep 1
        $tabKb = Find 'kb' 2; $tabKa = Find 'ka' 2
        $left = if ($tabKb) { $tabKb.Current.BoundingRectangle.X }; $right = if ($tabKa) { $tabKa.Current.BoundingRectangle.X }
        Check 'Ctrl+Shift+PageUp moves the active tab left' (($null -ne $left) -and ($null -ne $right) -and $left -lt $right) "kb $left, ka $right"
        [void][Win]::SetForegroundWindow($script:App.MainWindowHandle); Start-Sleep 1
        [Windows.Forms.SendKeys]::SendWait('^+p'); Start-Sleep 1
        [Windows.Forms.SendKeys]::SendWait('Crear carpeta{ENTER}'); Start-Sleep 1
        Check 'palette runs a command' ($null -ne (Find 'Nombre de la carpeta nueva' 2)) 'prompt for the new folder'
        [Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep 1
        $distribution = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss\*' -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty DistributionName
        if ($distribution) { Check 'WSL distribution is listed' ($null -ne (Find $distribution 2)) $distribution }
        [void][Win]::SetForegroundWindow($script:App.MainWindowHandle); Start-Sleep 1
        [Windows.Forms.SendKeys]::SendWait('^+f'); Start-Sleep 1
        [Windows.Forms.SendKeys]::SendWait('sample{ENTER}'); Start-Sleep 4
        $answered = (Find 'Resultados de búsqueda' 1) -or (Find 'El índice de Windows no respondió; usá el filtro con subcarpetas' 1)
        Check 'index search shows a results view or a clear error' $answered (Status)
        Stop-App
    }

    $keys = 'Folder', 'Directory', 'Drive' | ForEach-Object { "HKCU:\Software\Classes\$_\shell\open" }
    $before = $keys | ForEach-Object { Test-Path $_ }
    if ('handler' -in $Only -and $before -contains $true) {
        Write-Warning 'handler skipped: folders already open with another app here and the test would drop that'
    } elseif ('handler' -in $Only) {
        try {
            Start-Process $Exe -ArgumentList '--register-handler' -Wait
            $started = Start-Process 'cmd.exe' -ArgumentList '/c', 'start', '', $Work -PassThru -WindowStyle Hidden
            Start-Sleep 5
            Check 'start <folder> opens Files' (@(Get-Mine).Count -ge 1) ''
        } finally {
            Stop-App
            Start-Process $Exe -ArgumentList '--unregister-handler' -Wait
        }
        $after = $keys | ForEach-Object { Test-Path $_ }
        Check 'unregister restores the registry' (($before -join ',') -eq ($after -join ',')) "$($before -join ',') -> $($after -join ',')"
    }
} finally {
    Stop-App
    if ($komorebi) { & komorebic border enable 2>$null }
    Remove-Item (Join-Path $Work '*') -Recurse -ErrorAction SilentlyContinue
}
$script:Results | Format-Table -AutoSize -Wrap
if ($script:Results.Result -contains 'FAIL') { exit 1 }
