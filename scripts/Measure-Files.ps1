<#
.SYNOPSIS
    Times the Winarchy copy engine, archive engine and file index against what else is installed. Median of several rounds, tools interleaved.
.DESCRIPTION
    Builds the drivers (archive/examples/bench.rs, index/client/examples/search.rs, copy::tests::victim), makes its own files in a new
    folder under %TEMP% and removes it at the end. 7-Zip, WinRAR and Everything are measured only if they are there. Nothing is installed.
#>
param([int]$Rounds = 3, [int]$PerFolder = 700, [ValidateSet('copy', 'archive', 'index', 'memory')][string[]]$Only = @('copy', 'archive', 'index', 'memory'))
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$times = [ordered]@{}

function Get-Built([string]$Crate, [string[]]$Arguments, [string]$Name) {
    Push-Location (Join-Path $root $Crate)
    try { $lines = cargo @Arguments --message-format=json 2>$null } finally { Pop-Location }
    if ($LASTEXITCODE) { throw "$Crate does not build" }
    $lines | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.executable -and $_.target.name -eq $Name } | Select-Object -Last 1 -ExpandProperty executable
}
function Add-Time([string]$What, [string]$Tool, [double]$Ms) { $times["$What|$Tool"] += @($Ms) }
function Measure-Program([string]$Exe, [string[]]$Arguments) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $null = & $Exe @Arguments 2>&1
    if ($LASTEXITCODE) { throw "$Exe exited with $LASTEXITCODE" }
    $clock.ElapsedMilliseconds
}
function Get-Percentile([double[]]$Values, [double]$At) { $sorted = @($Values | Sort-Object); $sorted[[math]::Min($sorted.Count - 1, [math]::Floor($sorted.Count * $At))] }

Add-Type -TypeDefinition @'
using System; using System.Diagnostics; using System.Runtime.InteropServices; using System.Text; using System.Threading;
public static class Rival {
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct SHF { public IntPtr h; public uint f; public string from, to; public ushort flags; public bool aborted; public IntPtr map; public string title; }
  [DllImport("shell32", CharSet = CharSet.Unicode)] static extern int SHFileOperationW(ref SHF o);
  // the copy of Explorer, without its window
  public static double WindowsCopy(string from, string to) {
    var o = new SHF { f = 2, from = from + "\0", to = to + "\0", flags = 0x614 }; var clock = Stopwatch.StartNew(); int r = SHFileOperationW(ref o);
    if (r != 0 || o.aborted) throw new Exception("SHFileOperation " + r); return clock.Elapsed.TotalMilliseconds;
  }
  [StructLayout(LayoutKind.Sequential)] struct CDS { public IntPtr data; public int size; public IntPtr body; }
  delegate IntPtr WndProc(IntPtr h, uint m, IntPtr w, IntPtr l);
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct WC { public uint style; public WndProc proc; public int a, b; public IntPtr inst, icon, cur, bg; public string menu, name; }
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowW(string c, string t);
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern ushort RegisterClassW(ref WC c);
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern IntPtr CreateWindowExW(uint e, string c, string n, uint s, int x, int y, int w, int h, IntPtr p, IntPtr m, IntPtr i, IntPtr l);
  [DllImport("user32")] static extern IntPtr DefWindowProcW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32")] static extern IntPtr SendMessageTimeoutW(IntPtr h, uint m, IntPtr w, ref CDS l, uint f, uint t, out IntPtr r);
  [DllImport("user32")] static extern bool PeekMessageW(byte[] m, IntPtr h, uint a, uint b, uint r);
  [DllImport("user32")] static extern bool ChangeWindowMessageFilterEx(IntPtr h, uint m, uint a, IntPtr s);
  static WndProc keep; static IntPtr window; static bool answered;
  static IntPtr Proc(IntPtr h, uint m, IntPtr w, IntPtr l) { if (m == 0x4A) { answered = true; return (IntPtr)1; } return DefWindowProcW(h, m, w, l); }
  public static bool HasEverything() { return FindWindowW("EVERYTHING_TASKBAR_NOTIFICATION", null) != IntPtr.Zero; }
  public static double Everything(string text, int max) {
    var target = FindWindowW("EVERYTHING_TASKBAR_NOTIFICATION", null);
    if (window == IntPtr.Zero) { keep = Proc; var c = new WC { proc = keep, name = "WinarchyMeasure" }; RegisterClassW(ref c); window = CreateWindowExW(0, c.name, "", 0, 0, 0, 0, 0, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero); ChangeWindowMessageFilterEx(window, 0x4A, 1, IntPtr.Zero); }
    var body = Encoding.Unicode.GetBytes(text + "\0"); var at = Marshal.AllocHGlobal(20 + body.Length);
    Marshal.WriteInt32(at, 0, window.ToInt32()); foreach (var i in new[] { 4, 8, 12 }) Marshal.WriteInt32(at, i, 0); Marshal.WriteInt32(at, 16, max); Marshal.Copy(body, 0, at + 20, body.Length);
    var cds = new CDS { data = (IntPtr)2, size = 20 + body.Length, body = at }; answered = false; IntPtr r; var m = new byte[64]; var clock = Stopwatch.StartNew();
    SendMessageTimeoutW(target, 0x4A, window, ref cds, 2, 5000, out r);
    while (!answered && clock.ElapsedMilliseconds < 5000) { PeekMessageW(m, IntPtr.Zero, 0, 0, 1); if (!answered) Thread.Sleep(0); }
    Marshal.FreeHGlobal(at); if (!answered) throw new Exception("Everything did not answer"); return clock.Elapsed.TotalMilliseconds;
  }
}
'@

$work = Join-Path $env:TEMP "winarchy-measure-$PID"
$null = New-Item -ItemType Directory $work
try {
    # first, while the disk is quiet: the other parts make thousands of files, and both indexes read them
    if ('index' -in $Only) {
        $search = Get-Built 'index' @('build', '--release', '--example', 'search', '-p', 'index-client') 'search'
        $texts = 'e', 'win', 'readme', 'config.json', 'main.rs', 'zzqqxx'
        foreach ($us in & $search 20 @texts) { Add-Time 'search every disk' 'Winarchy' ($us / 1000) }
        if ([Rival]::HasEverything()) {
            # it goes silent for a while after many files change
            foreach ($try in 1..8) { try { $null = [Rival]::Everything('zzqqxx', 1); break } catch { if ($try -eq 8) { throw } } }
            foreach ($i in 1..20) { foreach ($text in $texts) { Add-Time 'search every disk' 'Everything' ([Rival]::Everything($text, 200)) } }
        }
    }
    if ('copy' -in $Only -or 'archive' -in $Only) {
        $words = 'window', 'workspace', 'theme', 'monitor', 'return', 'function', 'value', 'index', 'archive', 'folder', 'let', 'match', 'some', 'none', '{', '}', ';', "`n"
        $random = [Random]::new(1)
        foreach ($set in 'a', 'b', 'c') {
            foreach ($n in 1..$PerFolder) {
                if ($n % 50 -eq 1) { $folder = (New-Item -ItemType Directory "$work\from\$set\$n").FullName }
                $text = [Text.StringBuilder]::new()
                while ($text.Length -lt 4096) { $null = $text.Append($words[$random.Next($words.Count)]).Append(' ') }
                [IO.File]::WriteAllText("$folder\file-$n.txt", $text)
            }
        }
        $count = 3 * $PerFolder
    }
    if ('copy' -in $Only) {
        # shortcut: the copy runs in a debug build because its driver is a test; a release one is not slower
        $copy = Get-Built 'files' @('test', '--no-run') 'winarchy-files'
        $env:WINARCHY_COPY_VICTIM = $work
        foreach ($round in 1..$Rounds) {
            $env:WINARCHY_COPY_TO = (New-Item -ItemType Directory "$work\own-$round").FullName
            $said = & $copy copy::tests::victim --exact --ignored --nocapture 2>&1 | Out-String
            if ($said -notmatch 'Copied in (\d+) ms') { throw $said }
            Add-Time "copy $count files" 'Winarchy' $Matches[1]
            Add-Time "copy $count files" 'robocopy /MT:16' $(& { $clock = [Diagnostics.Stopwatch]::StartNew(); $null = robocopy "$work\from" "$work\robo-$round" /E /MT:16 /NFL /NDL /NJH /NJS /NP; $clock.ElapsedMilliseconds })
            Add-Time "copy $count files" 'Windows' ([Rival]::WindowsCopy("$work\from", "$work\win-$round"))
        }
        foreach ($to in 'own', 'robo', 'win') { if (@(Get-ChildItem "$work\$to-1" -Recurse -File).Count -ne $count) { throw "$to did not copy everything" } }
    }
    if ('archive' -in $Only) {
        $ours = Get-Built 'archive' @('build', '--release', '--example', 'bench') 'bench'
        $seven = Get-Command 7z -ErrorAction SilentlyContinue | ForEach-Object Source; $seven ??= "$env:ProgramFiles\7-Zip\7z.exe"
        if ($seven -like '*\shims\*') { $seven = Join-Path (Split-Path (Split-Path $seven)) 'apps\7zip\current\7z.exe' }
        $rar = "$env:ProgramFiles\WinRAR\WinRAR.exe"
        $tar = "$env:SystemRoot\System32\tar.exe"
        $null = New-Item -ItemType Directory "$work\big"
        $words = [Text.Encoding]::ASCII.GetBytes((1..200000 | ForEach-Object { $random.Next(100000) }) -join ' '); $noise = [byte[]]::new($words.Length)
        $file = [IO.File]::Create("$work\big\one.bin")
        while ($file.Length -lt 64MB) { $random.NextBytes($noise); $file.Write($noise); $file.Write($words) }
        $file.Dispose()
        foreach ($round in 1..$Rounds) {
            foreach ($set in @(@('from', "$count small files"), @('big', 'one 64 MB file'))) {
                $from = "$work\$($set[0])"; $what = "zip $($set[1])"; $to = "$work\$($set[0])-$round"
                Add-Time $what 'Winarchy' (& $ours pack $from "$to-own.zip")
                if (Test-Path $seven) { Add-Time $what '7-Zip' (Measure-Program $seven @('a', '-tzip', "$to-7z.zip", $from)) }
                Add-Time $what 'tar.exe (Windows)' (Measure-Program $tar @('-a', '-cf', "$to-tar.zip", '-C', $work, $set[0]))
                if (Test-Path $rar) { $clock = [Diagnostics.Stopwatch]::StartNew(); $run = Start-Process $rar -PassThru -ArgumentList 'a', '-afzip', '-r', '-ep1', '-ibck', '-inul', "`"$to-rar.zip`"", "`"$from`""; if (-not $run.WaitForExit(120000)) { $run.Kill(); throw 'WinRAR did not finish' }; Add-Time $what 'WinRAR' $clock.ElapsedMilliseconds }
            }
            $what = "7z $count small files"
            Add-Time $what 'Winarchy' (& $ours pack "$work\from" "$work\from-$round-own.7z")
            if (Test-Path $seven) { Add-Time $what '7-Zip' (Measure-Program $seven @('a', "$work\from-$round-7z.7z", "$work\from")) }
            $what = "unzip $count small files"; $zip = "$work\from-1-tar.zip"
            foreach ($name in 'own', '7z', 'tar') { $null = New-Item -ItemType Directory "$work\un-$name-$round" }
            Add-Time $what 'Winarchy' (& $ours unpack $zip "$work\un-own-$round")
            if (Test-Path $seven) { Add-Time $what '7-Zip' (Measure-Program $seven @('x', "-o$work\un-7z-$round", $zip)) }
            Add-Time $what 'tar.exe (Windows)' (Measure-Program $tar @('-xf', $zip, '-C', "$work\un-tar-$round"))
        }
        'sizes of the archives, MB:'
        Get-ChildItem $work -File | Where-Object Name -match '-1-' | ForEach-Object { '  {0,-18} {1,8:n2}' -f $_.Name, ($_.Length / 1MB) }
    }
    $times.GetEnumerator() | ForEach-Object {
        $what, $tool = $_.Key -split '\|'
        [pscustomobject]@{ What = $what; Tool = $tool; Median = [math]::Round((Get-Percentile $_.Value 0.5), 1); P95 = [math]::Round((Get-Percentile $_.Value 0.95), 1); Runs = $_.Value.Count }
    } | Format-Table -AutoSize | Out-String -Width 160
    if ('memory' -in $Only) {
        Get-Process winarchy-index*, Everything, winarchy-shell, explorer, SearchHost, StartMenuExperienceHost -ErrorAction SilentlyContinue |
            Group-Object Name | ForEach-Object { [pscustomobject]@{ Process = $_.Name -replace '-[0-9a-f]{12}$'; Count = $_.Count; WorkingSetMB = [math]::Round(($_.Group | Measure-Object WorkingSet64 -Sum).Sum / 1MB) ; PrivateMB = [math]::Round(($_.Group | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB) } } | Format-Table -AutoSize | Out-String
    }
}
finally {
    Remove-Item Env:WINARCHY_COPY_VICTIM, Env:WINARCHY_COPY_TO -ErrorAction SilentlyContinue
    [IO.Directory]::Delete($work, $true)
}
