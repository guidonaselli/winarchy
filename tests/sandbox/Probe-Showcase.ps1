# Runs in the sandbox: a clean desktop with real windows, photographed and recorded for the README and the site.
param([string]$Scenes = 'all')
$log = 'C:\sandbox\showcase.log'
. "$PSScriptRoot\Menu-Keys.ps1"
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class D {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] public struct M {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string a; public short b, c, size, extra; public int fields, x, y, o, p; public short f1, f2, f3, f4, f5;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string g; public short logPixels; public int bits, width, height, flags, hz, i1, i2, i3, i4, i5, i6, i7, i8; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int ChangeDisplaySettings(ref M m, int f);
    public static int Size(int w, int h) { var m = new M(); m.size = (short)Marshal.SizeOf(typeof(M)); m.fields = 0x180000; m.width = w; m.height = h; return ChangeDisplaySettings(ref m, 0); }
}
"@
$repo = 'C:\repo'; $state = "$repo\state"; $files = "$state\bin\winarchy-files.exe"
$env:PATH += ";C:\pwsh;$env:ProgramFiles\komorebi\bin"
$env:KOMOREBI_CONFIG_HOME = "$repo\config\komorebi"
function Invoke-Cli([string]$Arguments) { & cmd /c "C:\pwsh\pwsh.exe -NoProfile -ExecutionPolicy Bypass -File $repo\bin\winarchy.ps1 $Arguments 2>&1" }
function Start-Clip($Name, $Fps = 30) {
    $script:clip = New-Object Diagnostics.Process
    $clip.StartInfo = New-Object Diagnostics.ProcessStartInfo 'C:\sandbox\bin\ffmpeg.exe', "-loglevel error -y -f gdigrab -draw_mouse 0 -framerate $Fps -i desktop -vf crop=trunc(iw/2)*2:trunc(ih/2)*2 -c:v libx264 -preset ultrafast -crf 12 -pix_fmt yuv420p C:\sandbox\$Name.mp4"
    $clip.StartInfo.UseShellExecute = $false; $clip.StartInfo.RedirectStandardInput = $true; $clip.StartInfo.CreateNoWindow = $true
    [void]$clip.Start(); $script:clipStart = Get-Date; Start-Sleep 2
}
function Stop-Clip { Start-Sleep 1; $clip.StandardInput.Write('q'); [void]$clip.WaitForExit(30000) }
function Mark-Clip($What) { Write-Line ("clip {0,6:N1}s $What" -f ((Get-Date) - $clipStart).TotalSeconds) }
function Type-Slowly($Text) { foreach ($c in $Text.ToCharArray()) { [Windows.Forms.SendKeys]::SendWait("$c"); Start-Sleep -Milliseconds 90 } }
function Open-Terminal([string]$Script) {
    Start-Process "$state\bin\wezterm\wezterm-gui.exe" -ArgumentList '--config-file', "$repo\config\wezterm\wezterm.lua", 'start', '--always-new-process', '--', 'C:\pwsh\pwsh.exe', '-NoLogo', '-NoProfile', '-NoExit', '-File', $Script
    Start-Sleep 5
}
function Set-Theme($Name) { $said = Invoke-Cli "theme set $Name"; Start-Sleep 3; if ("$(Get-Content "$state\current-theme" -Raw)".Trim() -ne $Name) { Write-Line "FAIL theme $Name -> $($said -join ' / ')" } }
function Want($Scene) { $Scenes -eq 'all' -or ($Scenes -split ',') -contains $Scene }
$photos = 'C:\Users\Public\Pictures\Wallpapers'
try {
    if (-not (Test-Path "$state\current-theme")) {
    Write-Line "display change: $([D]::Size(1920, 1080)); now $([Windows.Forms.Screen]::PrimaryScreen.Bounds)"
    New-Item -ItemType Directory "$state\bin" -Force | Out-Null
    Copy-Item C:\src\config, C:\src\assets, C:\src\themes, C:\src\module, C:\src\bin, C:\src\scripts, C:\src\templates, C:\src\vendor, C:\sandbox\versions.lock.toml, C:\sandbox\games.toml $repo -Recurse
    Remove-Item "$repo\config\ahk\user*.ahk", "$repo\config\windows.toml", "$repo\config\games.user.toml", "$repo\config\komorebi\rules.toml", "$repo\config\wezterm\user.lua", "$repo\config\shell\user.json" -ErrorAction SilentlyContinue
    Copy-Item C:\sandbox\bin\winarchy-shell.exe, C:\sandbox\bin\winarchy-files.exe "$state\bin"
    Copy-Item "$env:ProgramFiles\WezTerm" "$state\bin\wezterm" -Recurse
    Copy-Item "$env:ProgramFiles\WezTerm\mesa\opengl32.dll" "$state\bin\wezterm"
    foreach ($pair in @('bar', 'native'), @('bar-dock', 'on'), @('lang', 'en')) { Set-Content "$state\$($pair[0])" $pair[1] -NoNewline }
    [Environment]::SetEnvironmentVariable('Path', "$([Environment]::GetEnvironmentVariable('Path', 'User'));C:\pwsh;$env:ProgramFiles\komorebi\bin", 'User')

    # sample files, nothing from the PC that runs this
    New-Item -ItemType Directory $photos -Force | Out-Null
    foreach ($t in 'kanagawa', 'rose-pine', 'tokyo-night', 'gruvbox', 'everforest', 'catppuccin', 'nord', 'osaka-jade') {
        Get-ChildItem "$repo\themes\$t\backgrounds" -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -notmatch 'oma|totoro|severance|opinions' } | Select-Object -First 2 | ForEach-Object { Copy-Item $_.FullName "$photos\$t-$($_.Name -replace '^\d+-')" }
    }
    $project = 'C:\Projects\aurora'; New-Item -ItemType Directory "$project\src", "$project\docs" -Force | Out-Null
    Copy-Item "$repo\themes\tokyo-night\theme.toml" "$project\src\palette.toml"; Set-Content "$project\README.md" '# Aurora'; Set-Content "$project\docs\notes.md" 'notes'; Set-Content "$project\src\main.rs" 'fn main() { println!("aurora"); }'
    Compress-Archive (@("$project\*") + (Get-ChildItem $photos | Select-Object -First 3).FullName) 'C:\Projects\aurora-1.0.zip'
    Set-Content "$state\files-settings.json" '{ "layout": "grid" }'
    $shell = New-Object -ComObject WScript.Shell; New-Item -ItemType Directory C:\Projects\pins -Force | Out-Null
    $apps = [ordered]@{ 'Files' = $files; 'WezTerm' = "$state\bin\wezterm\wezterm-gui.exe"; 'Edge' = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"; 'Task Manager' = "$env:windir\system32\Taskmgr.exe"; 'Magnifier' = "$env:windir\system32\Magnify.exe"; 'Registry' = "$env:windir\regedit.exe"; 'Control' = "$env:windir\system32\control.exe"; 'AutoHotkey' = "$env:ProgramFiles\AutoHotkey\v2\AutoHotkey64.exe"; 'Characters' = "$env:windir\system32\charmap.exe"; 'Resources' = "$env:windir\system32\resmon.exe" }
    $pins = foreach ($app in $apps.GetEnumerator() | Where-Object { Test-Path $_.Value }) { $link = $shell.CreateShortcut("C:\Projects\pins\$($app.Key).lnk"); $link.TargetPath = $app.Value; $link.Save(); $link.FullName }
    ConvertTo-Json @(@($pins) + $project + $photos + 'C:\Projects\aurora-1.0.zip') | Set-Content "$state\start-pins.json"
    Set-Content C:\Projects\left.ps1 @'
$e = [char]27
function prompt { "$e[34maurora$e[0m $e[35m>$e[0m " }
Set-Location C:\Projects\aurora
Write-Host "$e[34maurora$e[0m $e[35m>$e[0m ./colors.ps1`n"
foreach ($base in 40, 100) { foreach ($row in 1..3) { Write-Host ('  ' + (-join (0..7 | ForEach-Object { "$e[$($base + $_)m       $e[0m " }))) }; Write-Host '' }
$names = 'black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white'
Write-Host ('  ' + (-join (0..7 | ForEach-Object { "$e[$(90 + $_)m$($names[$_].PadRight(8))" })) + "$e[0m`n")
'@
    Set-Content C:\Projects\right.ps1 @'
$e = [char]27
function prompt { "$e[34maurora$e[0m $e[35m>$e[0m " }
Set-Location C:\Projects\aurora
$k = "$e[35m"; $f = "$e[34m"; $s = "$e[32m"; $c = "$e[90m"; $n = "$e[0m"
"$e[34maurora$n $e[35m>$n cat src/layout.rs"
""
"$c// Split the longest side, again and again.$n"
"${k}pub fn$n ${f}bsp$n(n: ${e}[33musize$n, area: ${e}[33mRect$n) -> ${e}[33mVec<Rect>$n {"
"    ${k}let mut$n rest = area;"
"    ${k}let mut$n out = ${e}[33mVec$n::${f}with_capacity$n(n);"
"    ${k}for$n i ${k}in$n 1..n {"
"        ${k}let$n (tile, next) = ${k}if$n i % 2 == 1 {"
"            rest.${f}split_x$n(0.5)"
"        } ${k}else$n {"
"            rest.${f}split_y$n(0.5)"
"        };"
"        out.${f}push$n(tile);"
"        rest = next;"
"    }"
"    out.${f}push$n(rest);"
"    out"
"}"
""
"$e[34maurora$n $e[35m>$n cargo test"
"${s}   Compiling$n aurora v1.0.0"
"${s}    Finished$n test profile in 1.42s"
"test layout::splits_the_longest_side ... ${s}ok$n"
"test layout::one_window_fills_the_screen ... ${s}ok$n"
""
"test result: ${s}ok$n. 2 passed; 0 failed"
'@
    & "$repo\bin\winarchy.cmd" version *>&1 | Out-Null
    $said = Invoke-Cli 'taskbar hide'
    $said += Invoke-Cli 'theme set tokyo-night'
    $said += Invoke-Cli 'reload'; Start-Sleep 12
    Assert-That 'the stack runs' (@(Get-Process komorebi, winarchy-shell, AutoHotkey64 -ErrorAction SilentlyContinue).Count -ge 3) ($said -join ' / ')
    & C:\pwsh\pwsh.exe -NoProfile -ExecutionPolicy Bypass -Command "Import-Module C:\repo\module\Winarchy; & (Get-Module Winarchy) { Enable-WinarchyIndex -Source C:\sandbox\bin\winarchy-index.exe; foreach (`$i in 1..60) { if ((Get-WinarchyIndexState).State -eq 'Ready') { break }; Start-Sleep 1 }; (Get-WinarchyIndexState).State }" 2>&1 | Out-String | ForEach-Object { Write-Line "index: $_" }

    # our own shell without Explorer, as a signed-in user sees it; the runner turned off its restart
    Get-Process winarchy-shell, explorer, StartMenuExperienceHost, SearchHost -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 1
    Start-Process "$state\bin\winarchy-shell.exe" -ArgumentList '--session-shell'; Start-Sleep 12
    }
    Get-Process winarchy-files, wezterm-gui -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep 2
    [Windows.Forms.Cursor]::Position = New-Object Drawing.Point 1500, 950
    Save-Screen 00-empty
    if (Want 'loop') {
        Start-Clip loop
        Mark-Clip 'files'; Start-Process $files -ArgumentList $photos; Start-Sleep 5; Mark-Clip 'terminals'
        Open-Terminal C:\Projects\right.ps1
        Open-Terminal C:\Projects\left.ps1
        Mark-Clip 'menu'; $null = Open-Menu $win, $space; Type-Slowly 'choose'; Start-Sleep 1; Send-Key $enter; Start-Sleep 3; Type-Slowly 'gruvbox'; Start-Sleep 2; Mark-Clip 'gruvbox'; Send-Key $enter; Start-Sleep 9
        foreach ($t in 'rose-pine', 'everforest', 'tokyo-night') { Mark-Clip $t; Set-Theme $t }; Mark-Clip 'end'
        Stop-Clip
    }
    else { Start-Process $files -ArgumentList $photos; Start-Sleep 5; Open-Terminal C:\Projects\right.ps1; Open-Terminal C:\Projects\left.ps1 }
    Save-Screen 01-desktop
    if (Want 'menu') {
        $null = Open-Menu $win, $space; Start-Sleep 1; Save-Screen 02-menu
        Send-Text 'aurora'; Start-Sleep 1; Save-Screen 03-menu-files; Send-Key $esc; Send-Key $esc; Send-Key $esc
        $null = Open-Menu $win, $alt, $space; Send-Text 'choose theme'; Send-Key $enter; Start-Sleep 6; Save-Screen 04-themes; Send-Key $esc; Send-Key $esc; Send-Key $esc
    }
    if (Want 'start') { Send-Key $win; Start-Sleep 3; Save-Screen 05-start; Send-Key $down; Send-Key 0x5D; Start-Sleep 1; Save-Screen 09-start-pin; Send-Key $esc; Send-Key $esc }
    if (Want 'island') { [K]::Press([byte[]]($win, 0x49)); Start-Sleep 2; Save-Screen 06-island; Start-Sleep 6 }
    if (Want 'themes') { foreach ($t in 'gruvbox', 'rose-pine', 'everforest', 'retro-82', 'catppuccin-latte', 'tokyo-night') { Set-Theme $t; Save-Screen "theme-$t" } }
    if (Want 'files') { Set-Theme tokyo-night
        Get-Process wezterm-gui, winarchy-files -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2
        Start-Process $files -ArgumentList $photos; Start-Sleep 5; Start-Process $files -ArgumentList 'C:\Projects\aurora-1.0.zip'; Start-Sleep 5
        [K]::Click(440, 330, $false); Start-Sleep 3; [Windows.Forms.Cursor]::Position = New-Object Drawing.Point 1500, 950; Start-Sleep 1; Save-Screen 07-files
    }
}
catch { Assert-That 'the showcase finished' $false "$_ $($_.ScriptStackTrace)" }
Copy-Item "$state\winarchy.log" C:\sandbox -ErrorAction SilentlyContinue
exit $script:failed
