# Runs inside Windows Sandbox. Files' own copy engine against a disk that fills up and one that is pulled out in the middle.
$ErrorActionPreference = 'Stop'
$log = 'C:\sandbox\copy.log'
$failed = 0
function Write-Line($Text) { Add-Content $log $Text -Encoding utf8 }
function Assert-That($Name, [bool]$Ok, $Detail = '') {
    if (-not $Ok) { $script:failed++ }
    Write-Line "$(if ($Ok) { 'ok  ' } else { 'FAIL' }) $Name $(if (-not $Ok) { $Detail })"
}
function Invoke-DiskPart([string[]]$Lines) {
    Set-Content C:\disk.txt $Lines
    $out = diskpart /s C:\disk.txt | Out-String
    if ($LASTEXITCODE) { throw $out }
}
# Starts the copy and returns the process; its last word is the outcome
function Start-Copy {
    Start-Process C:\sandbox\files-tests.exe -ArgumentList '--ignored', '--exact', 'copy::tests::victim', '--nocapture' -RedirectStandardOutput C:\copy.out -PassThru -WindowStyle Hidden
}
Add-Type -Namespace N -Name P -MemberDefinition '[DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr p); [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr p);'
# Freezes the copy with part of the files done
function Suspend-Halfway($Copy) {
    $end = (Get-Date).AddSeconds(20)
    while (-not ($found = [IO.Directory]::GetDirectories('V:\', '.winarchy-copy-*')) -and (Get-Date) -lt $end) { }
    Start-Sleep -Milliseconds 40
    [void][N.P]::NtSuspendProcess($Copy.Handle)
    @(Get-ChildItem $found[0] -Recurse -Force -File).Count
}
function Get-Left { @(Get-ChildItem V:\ -Force | Where-Object Name -notin 'filler', 'System Volume Information', '$RECYCLE.BIN').Name -join ' | ' }
function Get-Sum { (Get-ChildItem C:\victim\from -Recurse -File | Get-FileHash -Algorithm MD5).Hash -join '' | ForEach-Object { $_.GetHashCode() } }
try {
    $env:WINARCHY_COPY_VICTIM = 'C:\victim'
    $env:WINARCHY_COPY_TO = 'V:\'
    $block = New-Object byte[] 400000
    foreach ($name in 'a', 'b', 'c') {
        New-Item -ItemType Directory "C:\victim\from\$name" -Force | Out-Null
        foreach ($i in 1..500) { [IO.File]::WriteAllBytes("C:\victim\from\$name\$i.bin", $block) }
    }
    $before = Get-Sum
    Invoke-DiskPart 'create vdisk file=C:\v.vhdx maximum=1000 type=expandable', 'select vdisk file=C:\v.vhdx', 'attach vdisk', 'create partition primary', 'format fs=ntfs quick', 'assign letter=V'

    # no room from the start: nothing is even tried
    fsutil file createnew V:\filler 700000000 | Out-Null
    (Start-Copy).WaitForExit()
    Assert-That 'without room it goes to Windows' ("$(Get-Content C:\copy.out -Raw)" -match 'Windows\(.*not enough space') "$(Get-Content C:\copy.out -Raw)"
    Remove-Item V:\filler

    # room at the start, gone in the middle
    $copy = Start-Copy
    $done = Suspend-Halfway $copy
    $free = (Get-PSDrive V).Free
    fsutil file createnew V:\filler ($free - 20000000) | Out-Null
    [void][N.P]::NtResumeProcess($copy.Handle)
    $copy.WaitForExit()
    $out = "$(Get-Content C:\copy.out -Raw)"
    Assert-That 'the copy was running when the disk filled up' ($done -gt 0 -and $done -lt 1500) "$done files done"
    Assert-That 'a disk that fills up goes to Windows, whole' ($out -match 'Windows\(\[.*a".*b".*c"' ) $out
    Assert-That 'and nothing is left on it' (-not (Get-Left)) (Get-Left)
    Assert-That 'nor written down' (@(Get-ChildItem C:\victim\records).Count -eq 0)
    Remove-Item V:\filler

    # the disk goes away in the middle
    $copy = Start-Copy
    $done = Suspend-Halfway $copy
    Invoke-DiskPart 'select vdisk file=C:\v.vhdx', 'detach vdisk'
    [void][N.P]::NtResumeProcess($copy.Handle)
    Assert-That 'the copy ends by itself' ($copy.WaitForExit(30000)) 'still running'
    $out = "$(Get-Content C:\copy.out -Raw)"
    Assert-That 'a disk that goes away goes to Windows' ($done -gt 0 -and $out -match 'Windows\(') "$done files done; $out"
    Start-Process C:\sandbox\files-tests.exe -ArgumentList '--ignored', '--exact', 'copy::tests::clean' -Wait -WindowStyle Hidden
    Write-Line "     written down while it is away: $(@(Get-ChildItem C:\victim\records).Count)"
    Invoke-DiskPart 'select vdisk file=C:\v.vhdx', 'attach vdisk'
    $end = (Get-Date).AddSeconds(15); while (-not (Test-Path V:\) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 200 }
    $left = @(Get-ChildItem V:\ -Force -Filter '.winarchy-copy-*').Count
    Start-Process C:\sandbox\files-tests.exe -ArgumentList '--ignored', '--exact', 'copy::tests::clean' -Wait -WindowStyle Hidden
    Assert-That "the $left left behind go away when it is back" (-not (Get-Left) -and @(Get-ChildItem C:\victim\records).Count -eq 0) (Get-Left)
    Assert-That 'the originals are intact' ((Get-Sum) -eq $before)
} catch { Write-Line "FAIL $_ $($_.ScriptStackTrace)"; $failed++ }
exit $failed
