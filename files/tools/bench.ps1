# Startup time of the release build, from process creation, for folders of several sizes.
# Usage: pwsh -File tools/bench.ps1 [-Runs 10] [-Sizes 0,1000,20000,100000] [-Visible] [-Json out.json]
# Runs on a desktop of its own, so it takes no focus and no tiling manager sees it; -Visible uses the current one.
param([int]$Runs = 10, [string[]]$Sizes = @('0', '1000', '20000', '100000'), [switch]$Visible, [string]$Json, [string]$Exe = (Join-Path $PSScriptRoot '..\target\release\winarchy-files.exe'))
$ErrorActionPreference = 'Stop'
$Sizes = $Sizes -split ','
$Exe = (Resolve-Path $Exe).Path
$Root = Join-Path $env:TEMP 'winarchy-files-bench'
Add-Type @"
using System; using System.ComponentModel; using System.Runtime.InteropServices; using System.Text;
public static class Bench {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Startup { public int cb; public string a; public string desktop; public string title; public int x, y, w, h, cx, cy, fill, flags; public short show, r; public IntPtr r2, i, o, e; }
    [StructLayout(LayoutKind.Sequential)] struct Info { public IntPtr process, thread; public int pid, tid; }
    [DllImport("user32", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateDesktopW(string name, IntPtr device, IntPtr mode, int flags, uint access, IntPtr security);
    [DllImport("user32")] public static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CreateProcessW(string app, StringBuilder line, IntPtr p, IntPtr t, bool inherit, int flags, IntPtr env, string folder, ref Startup s, out Info i);
    [DllImport("kernel32")] static extern bool CloseHandle(IntPtr handle);
    public static IntPtr Desktop(string name) { var d = CreateDesktopW(name, IntPtr.Zero, IntPtr.Zero, 0, 0x10000000, IntPtr.Zero); if (d == IntPtr.Zero) throw new Win32Exception(); return d; }
    public static int Start(string line, string desktop) { var s = new Startup { desktop = desktop }; s.cb = Marshal.SizeOf(s); Info i; if (!CreateProcessW(null, new StringBuilder(line), IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, null, ref s, out i)) throw new Win32Exception(); CloseHandle(i.thread); CloseHandle(i.process); return i.pid; }
}
"@

function Get-Folder([int]$Count) {
    $folder = Join-Path $Root "files-$Count"
    [void][IO.Directory]::CreateDirectory($folder)
    if ([IO.Directory]::GetFiles($folder).Length -ne $Count) {
        for ($i = 0; $i -lt $Count; $i++) { [IO.File]::WriteAllBytes("$folder\file $i.txt", [byte[]]::new($i % 64)) }
    }
    $folder
}

function Measure-Start([string]$Folder) {
    $marks = Join-Path $Root 'marks.txt'
    Remove-Item $marks -ErrorAction SilentlyContinue
    $env:WINARCHY_FILES_MARKS = $marks
    $env:WINARCHY_FILES_SETTINGS = Join-Path $Root 'settings.json'
    $id = [Bench]::Start("`"$Exe`" `"$Folder`"", $(if ($Visible) { $null } else { 'winarchy-bench' }))
    $process = Get-Process -Id $id
    $start = ($process.StartTime.ToUniversalTime() - [datetime]::UnixEpoch).TotalMilliseconds
    try {
        $limit = (Get-Date).AddSeconds(60)
        while (-not ((Test-Path $marks) -and "$(Get-Content $marks -Raw)" -match '(?m)^ready \d+\r?$')) {
            if ($process.HasExited -or (Get-Date) -gt $limit) { throw "$Folder never got ready" }
            Start-Sleep -Milliseconds 50
        }
        $row = [ordered]@{}
        Get-Content $marks | ForEach-Object { $stage, $at = $_ -split ' '; if (-not $row.Contains($stage)) { $row[$stage] = [double]$at / 1000 - $start } }
        $process.Refresh()
        $row.memory = $process.PrivateMemorySize64 / 1MB
        [pscustomobject]$row
    } finally { if (-not $process.HasExited) { $process.Kill(); $process.WaitForExit() } }
}

$desktop = if ($Visible) { [IntPtr]::Zero } else { [Bench]::Desktop('winarchy-bench') }
try {
    $results = foreach ($size in [int[]]$Sizes) {
        $folder = Get-Folder $size
        [void](Measure-Start $folder)   # warms the file cache; not counted
        $samples = 1..$Runs | ForEach-Object { Measure-Start $folder }
        foreach ($stage in 'main', 'listed', 'ready', 'memory') {
            $sorted = @($samples.$stage | Sort-Object)
            [pscustomobject]@{
                Files = $size; Stage = $stage
                Median = [math]::Round(($sorted[[math]::Floor(($Runs - 1) / 2)] + $sorted[[math]::Floor($Runs / 2)]) / 2, 1)
                P95 = [math]::Round($sorted[[math]::Ceiling($Runs * 0.95) - 1], 1)
            }
        }
    }
} finally { if (-not $Visible) { [void][Bench]::CloseDesktop($desktop) } }
$results | Format-Table -AutoSize
if ($Json) { $results | ConvertTo-Json | Set-Content $Json }
