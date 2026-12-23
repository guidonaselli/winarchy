# Runs in the sandbox as SYSTEM: the file index against the disk after what can go wrong (stopped, killed, damaged, no journal, hostile clients).
param([Parameter(Mandatory)][string]$Sid)
$log = 'C:\sandbox\index.log'
$exeSource = 'C:\sandbox\bin\winarchy-index.exe'
$dir = "$env:ProgramFiles\Winarchy\Index"
$data = "$dir\data"
$tree = 'C:\zqtree'
$script:failed = 0
function Write-Line($Text) { Add-Content $log $Text }
function Assert-That($What, $Ok, $Got = '') {
    if (-not $Ok) { $script:failed++ }
    Write-Line "$(if ($Ok) { 'ok  ' } else { 'FAIL' }) $What $(if (-not $Ok) { "-> $Got" })"
}
function Read-Exact($Pipe, [int]$Count, [int]$Ms) {
    $buffer = [byte[]]::new($Count); $at = 0
    while ($at -lt $Count) {
        $read = $Pipe.ReadAsync($buffer, $at, $Count - $at)
        if (-not $read.Wait($Ms)) { throw 'late' }
        if ($read.Result -eq 0) { throw 'closed' }
        $at += $read.Result
    }
    , $buffer
}
function Open-Pipe([string]$Name = 'winarchy-index') {
    $pipe = [IO.Pipes.NamedPipeClientStream]::new('.', $Name, 'InOut', 'Asynchronous')
    $pipe.Connect(5000)
    $pipe
}
function Find-Indexed([string]$Folder, [string]$Name = 'winarchy-index') {
    $f = [Text.Encoding]::UTF8.GetBytes($Folder)
    [byte[]]$body = @(1, 0) + [BitConverter]::GetBytes([uint16]500) + [BitConverter]::GetBytes([uint16]$f.Length) + $f + [Text.Encoding]::UTF8.GetBytes('zq')
    $pipe = Open-Pipe $Name
    try {
        [byte[]]$frame = [BitConverter]::GetBytes([uint32]$body.Length) + $body
        $pipe.Write($frame, 0, $frame.Length)
        $d = Read-Exact $pipe ([BitConverter]::ToUInt32((Read-Exact $pipe 4 5000), 0)) 5000
    }
    finally { $pipe.Dispose() }
    if ($d[1] -ne 0) { return "reply $($d[1])" }
    if (-not ($d[2] -band 1)) { return 'incomplete' }
    $at = 3
    while ($at -lt $d.Length) {
        $at++
        $parts = foreach ($i in 0, 1) { $n = [BitConverter]::ToUInt16($d, $at) * 2; [Text.Encoding]::Unicode.GetString($d, $at + 2, $n); $at += 2 + $n }
        [IO.Path]::Combine($parts[0], $parts[1])
    }
}
# diferencias entre el índice y el disco, esperando a que se ponga al día
function Compare-Tree([string]$Folder = $tree, [string]$Name = 'winarchy-index', [int]$Seconds = 90) {
    $disk = @(Get-ChildItem -LiteralPath $Folder -Recurse -Force | ForEach-Object FullName)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        try { $seen = @(Find-Indexed $Folder $Name); $diff = @(Compare-Object $disk $seen -CaseSensitive) } catch { $diff = @("$_") }
        if (-not $diff) { Write-Line "       $($disk.Count) names, equal after $([int]$clock.ElapsedMilliseconds) ms"; return }
        Start-Sleep -Milliseconds 200
    } while ($clock.Elapsed.TotalSeconds -lt $Seconds)
    "$($diff.Count) differences: $(($diff | Select-Object -First 5 | ForEach-Object { "$($_.SideIndicator) $($_.InputObject)$(if ($_ -is [string]) { $_ })" }) -join '; ')"
}
function Assert-Same($What) { $got = Compare-Tree; Assert-That $What (-not $got) $got }
$script:round = 0
function Edit-Tree {
    $r = ++$script:round
    $d = (New-Item -ItemType Directory "$tree\zq$r\zqsub" -Force).FullName
    1..20 | ForEach-Object { Set-Content "$d\zq-$r-$_.txt" $_ }
    1..5 | ForEach-Object { Rename-Item "$d\zq-$r-$_.txt" "zq-ñ$r-$_.md" }
    6..9 | ForEach-Object { Remove-Item "$d\zq-$r-$_.txt" }
    Move-Item "$d\zq-$r-10.txt" "$tree\zq$r"
    $null = New-Item -ItemType HardLink "$tree\zq$r\zqlink$r" -Target "$d\zq-$r-11.txt"
    if ($r -gt 1) { Rename-Item "$tree\zq$($r - 1)" "zqold$($r - 1)" }
    if ($r -gt 3) { Remove-Item "$tree\zqold$($r - 3)" -Recurse }
}
function Stop-Index { Stop-Service WinarchyIndex; Wait-Process -Name 'winarchy-index-*' -Timeout 60 -ErrorAction SilentlyContinue }
function Get-IndexProcess { Get-Process 'winarchy-index-*' -ErrorAction SilentlyContinue }
try {
    $null = New-Item -ItemType Directory $tree -Force
    Edit-Tree
    & C:\src\scripts\Set-IndexService.ps1 -Action on -Source $exeSource -Sha256 (Get-FileHash $exeSource).Hash -Sid $Sid -ErrorFile C:\sandbox\install.err
    Assert-That 'the service installs' ((Get-Service WinarchyIndex).Status -eq 'Running') "$(Get-Content C:\sandbox\install.err -ErrorAction SilentlyContinue)"
    Assert-Same 'the first read matches the disk'
    Edit-Tree; Assert-Same 'changes while it runs'

    Write-Line '--- case 7'
    Stop-Index
    $photo = Get-ChildItem $data -Filter *.fmfidx | Select-Object -First 1
    Assert-That 'stopping leaves a photo' ([bool]$photo)
    Edit-Tree; Start-Service WinarchyIndex; Assert-Same 'changes made while it was stopped'
    Edit-Tree; Get-IndexProcess | Stop-Process -Force; Edit-Tree
    Start-Sleep 7
    if ((Get-Service WinarchyIndex).Status -ne 'Running') { Start-Service WinarchyIndex }
    Assert-Same 'killed with changes pending'
    # cortar en pleno guardado: matarlo apenas aparece el archivo temporal
    $caught = 0
    foreach ($try in 1..5) {
        Edit-Tree
        $p = Get-IndexProcess
        $null = & sc.exe stop WinarchyIndex
        $clock = [Diagnostics.Stopwatch]::StartNew()
        while (-not $p.HasExited -and $clock.Elapsed.TotalSeconds -lt 60) { if ([IO.File]::Exists("$($photo.FullName).tmp")) { $p.Kill(); $caught++; break } }
        $p.WaitForExit()
        Start-Sleep 7
        if ((Get-Service WinarchyIndex).Status -ne 'Running') { Start-Service WinarchyIndex }
        Assert-Same "killed while saving, try $try"
    }
    Assert-That 'at least one kill landed in the middle of the save' ($caught -gt 0) $caught
    $damage = [ordered]@{
        'a flipped byte'  = { param($b) $b[[int]($b.Length / 2)] = $b[[int]($b.Length / 2)] -bxor 0xFF; , $b }
        'a cut file'      = { param($b) , [byte[]]$b[0..([int]($b.Length / 3))] }
        'an empty file'   = { , [byte[]]::new(0) }
        'random contents' = { $r = [byte[]]::new(100000); [Random]::new(7).NextBytes($r); , $r }
    }
    foreach ($kind in $damage.Keys) {
        Stop-Index
        [IO.File]::WriteAllBytes($photo.FullName, (& $damage[$kind] ([IO.File]::ReadAllBytes($photo.FullName))))
        Edit-Tree; Start-Service WinarchyIndex
        Assert-Same "photo with $kind"
    }

    Write-Line '--- case 8'
    $null = fsutil usn deletejournal /d C:
    Edit-Tree; Assert-Same 'journal deleted while it runs'
    Edit-Tree; Assert-Same 'and it keeps following changes'
    Stop-Index; $null = fsutil usn deletejournal /d C:; Edit-Tree; Start-Service WinarchyIndex
    Assert-Same 'journal deleted while it was stopped'
    Stop-Index; $null = fsutil usn deletejournal /d C:; $null = fsutil usn createjournal m=1048576 a=262144 C:; Edit-Tree; Start-Service WinarchyIndex
    Assert-Same 'journal created again, small, while it was stopped'
    Stop-Index
    $kept = [Convert]::ToInt64([regex]::Match((fsutil usn queryjournal C:) -join ' ', 'Next Usn\s*:\s*0x([0-9a-f]+)').Groups[1].Value, 16)
    Edit-Tree
    $noise = (New-Item -ItemType Directory C:\noise -Force).FullName
    # NTFS recorta cuando le parece: escribir hasta que el diario ya no empiece en 0
    foreach ($pass in 1..20) {
        1..5000 | ForEach-Object { [IO.File]::WriteAllText("$noise\a-rather-long-name-to-fill-the-journal-$_.txt", $pass) }
        $null = fsutil volume flush C:
        $first = [regex]::Match((fsutil usn queryjournal C:) -join ' ', 'First Usn\s*:\s*0x([0-9a-f]+)').Groups[1].Value
        if ([Convert]::ToInt64($first, 16) -gt $kept) { break }
        Start-Sleep 3
    }
    Assert-That "the journal lost what the photo needs (pass $pass)" ([Convert]::ToInt64($first, 16) -gt $kept) "first $first, photo at $kept"
    Start-Service WinarchyIndex
    Assert-Same 'journal trimmed past the photo'
    Add-Type 'using System; using System.Runtime.InteropServices; public static class N { [DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr p); [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr p); }'
    $p = Get-IndexProcess
    $null = [N]::NtSuspendProcess($p.Handle); Edit-Tree; Start-Sleep 20; $null = [N]::NtResumeProcess($p.Handle)
    Assert-Same 'frozen for 20 s, as in a sleep, and back'
    $vhd = 'C:\disk.vhdx'
    Set-Content C:\make.txt "create vdisk file=$vhd maximum=200 type=expandable", "select vdisk file=$vhd", 'attach vdisk', 'create partition primary', 'format fs=ntfs quick', 'assign letter=V'
    Set-Content C:\drop.txt "select vdisk file=$vhd", 'detach vdisk'
    $made = diskpart /s C:\make.txt | Out-String
    if (Test-Path V:\) {
        $null = New-Item -ItemType Directory V:\zqout
        1..50 | ForEach-Object { Set-Content "V:\zqout\zq$_" $_ }
        Start-Sleep 35
        $labels = & (Get-IndexProcess).Path status
        Assert-That 'the service leaves out a disk that can be unplugged' (-not ($labels -match '^V:')) ($labels -join ' | ')
        # el motor solo, obligado a leer ese disco, para quitárselo en uso
        $info = [Diagnostics.ProcessStartInfo]::new($exeSource, 'run S-1-5-18 \\.\pipe\zq-test C:\zqdata V: C:')
        $info.RedirectStandardInput = $info.RedirectStandardError = $true; $info.UseShellExecute = $false
        $null = New-Item -ItemType Directory C:\zqdata -Force
        $own = [Diagnostics.Process]::Start($info); $null = $own.StandardError.ReadToEndAsync()
        $got = Compare-Tree 'V:\zqout' 'zq-test'
        Assert-That 'the engine reads that disk when told to' (-not $got) $got
        $dropped = diskpart /s C:\drop.txt | Out-String
        Assert-That 'the disk can be detached while it is read' (-not (Test-Path V:\)) $dropped
        Edit-Tree
        $got = Compare-Tree $tree 'zq-test'
        Assert-That 'losing a disk does not stop the others' (-not $got -and -not $own.HasExited) $got
        $own.StandardInput.Close()
        Assert-That 'and it still stops cleanly' ($own.WaitForExit(60000)) 'hung'
    }
    else { Assert-That 'a virtual disk could be made' $false $made }
    Assert-Same 'the service after all that'

    Write-Line '--- case 9'
    $exe = (Get-IndexProcess).Path
    $password = "Zq!$([guid]::NewGuid().ToString('N'))"
    $null = New-LocalUser zqother -Password (ConvertTo-SecureString $password -AsPlainText -Force)
    Add-LocalGroupMember -SID S-1-5-32-545 -Member zqother -ErrorAction SilentlyContinue
    $null = New-Item -ItemType Directory C:\zqshare -Force
    $null = icacls C:\zqshare /grant '*S-1-5-32-545:(OI)(CI)M'
    Set-Content C:\zqshare\other.ps1 @"
`$out = [Collections.Generic.List[string]]::new()
`$out.Add("who=`$([Security.Principal.WindowsIdentity]::GetCurrent().Name)")
`$ErrorActionPreference = 'Continue'
`$said = & '$exe' status 2>&1 | Out-String
`$out.Add("status=`$LASTEXITCODE `$(`$said.Trim())")
foreach (`$way in 'In', 'Out', 'InOut') {
    `$c = [IO.Pipes.NamedPipeClientStream]::new('.', 'winarchy-index', `$way)
    try { `$c.Connect(3000); `$out.Add("open`$way=opened") } catch { `$out.Add("open`$way=refused `$(`$_.Exception.InnerException.GetType().Name)") } finally { `$c.Dispose() }
}
try { `$s = [IO.Pipes.NamedPipeServerStream]::new('winarchy-index', 'InOut', 254); `$out.Add('squat=opened'); `$s.Dispose() } catch { `$out.Add('squat=refused') }
try { `$null = Get-ChildItem '$data' -ErrorAction Stop; `$out.Add('data=listed') } catch { `$out.Add('data=refused') }
try { Set-Content '$dir\x' x -ErrorAction Stop; `$out.Add('write=done') } catch { `$out.Add('write=refused') }
`$out | Set-Content C:\zqshare\other.txt
"@
    # una tarea con contraseña necesita ese derecho, que un usuario común no trae
    secedit /export /cfg C:\sec.inf /areas USER_RIGHTS | Out-Null
    $otherSid = (Get-LocalUser zqother).SID.Value
    $rights = Get-Content C:\sec.inf
    $rights = if ($rights -match '^SeBatchLogonRight') { $rights -replace '^(SeBatchLogonRight.*)$', "`$1,*$otherSid" } else { $rights -replace '^\[Privilege Rights\]$', "[Privilege Rights]`r`nSeBatchLogonRight = *$otherSid" }
    $rights | Set-Content C:\sec.inf -Encoding Unicode
    secedit /configure /db C:\sec.sdb /cfg C:\sec.inf /areas USER_RIGHTS | Out-Null
    $action = New-ScheduledTaskAction -Execute powershell.exe -Argument '-NoProfile -ExecutionPolicy Bypass -File C:\zqshare\other.ps1'
    $null = Register-ScheduledTask zqother -Action $action -User zqother -Password $password
    Start-ScheduledTask zqother
    foreach ($i in 1..60) { if (Test-Path C:\zqshare\other.txt) { break }; Start-Sleep 1 }
    Start-Sleep 1
    $other = @(Get-Content C:\zqshare\other.txt -ErrorAction SilentlyContinue)
    $other | ForEach-Object { Write-Line "       $_" }
    Assert-That 'the check ran as another user' ($other -match '^who=.*zqother$') ($other -join ' | ')
    Assert-That 'another user gets no answer' ($other -match '^status=1 .*missing' -and @($other -match '^open.*=refused').Count -eq 3) ($other -join ' | ')
    Assert-That 'nor can pose as the service, read its data or write there' (@($other -match '^(squat|data|write)=refused').Count -eq 3) ($other -join ' | ')

    $silent = @(foreach ($i in 1..4) { Open-Pipe })
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $got = Compare-Tree -Seconds 10
    Assert-That "four silent clients do not block the next one ($([int]$clock.ElapsedMilliseconds) ms)" (-not $got -and $clock.Elapsed.TotalSeconds -lt 6) $got
    $silent | ForEach-Object Dispose
    $random = [Random]::new(11)
    $answered = 0
    foreach ($i in 1..300) {
        $pipe = Open-Pipe
        try {
            $junk = [byte[]]::new($random.Next(1, 600)); $random.NextBytes($junk)
            # la mitad con un largo válido y la versión buena, para que llegue hasta el que interpreta
            if ($i % 2) { [BitConverter]::GetBytes([uint32]($junk.Length)).CopyTo(($frame = [byte[]]::new($junk.Length + 4)), 0); $junk[0] = 1; $junk.CopyTo($frame, 4) } else { $frame = $junk }
            $pipe.Write($frame, 0, $frame.Length)
            if ($i % 2) { $null = Read-Exact $pipe 4 3000; $answered++ }
        }
        catch { } finally { $pipe.Dispose() }
    }
    Write-Line "       300 junk requests, $answered of 150 well framed got a reply"
    $id = (Get-IndexProcess).Id
    Assert-Same 'after the junk it still answers'
    Assert-That 'and it is the same process' ($id -eq $p.Id) "$id, was $($p.Id)"
    Copy-Item "$data\index.log" C:\sandbox\service.log
    Assert-That 'no panic in its log' (-not (Select-String -LiteralPath "$data\index.log" -Pattern 'panick')) 'see service.log'

    & C:\src\scripts\Set-IndexService.ps1 -Action off -ErrorFile C:\sandbox\off.err
    Assert-That 'off leaves nothing' (-not (Get-Service WinarchyIndex -ErrorAction SilentlyContinue) -and -not (Test-Path "$env:ProgramFiles\Winarchy")) "$(Get-ChildItem "$env:ProgramFiles\Winarchy" -Recurse -ErrorAction SilentlyContinue)"
}
catch { Assert-That 'the probe reached the end' $false "$_ $($_.ScriptStackTrace)" }
if (Test-Path "$data\index.log") { Copy-Item "$data\index.log" C:\sandbox\service.log -Force }
Write-Line "failed: $script:failed"
exit $script:failed
