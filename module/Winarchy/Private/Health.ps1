# Health.ps1 — registro de fallas por firma: `winarchy health` y los avisos de doctor

function Get-WinarchyLogFailures {
    <# Panics y cuelgues que las apps de Winarchy dejan en su log (`t=<unix> pid=<n> ...`); incluye el log rotado. #>
    param([Parameter(Mandatory)][string]$Path, [Parameter(Mandatory)][string]$App)
    foreach ($file in "$Path.1", $Path) {
        if (-not (Test-Path -LiteralPath $file)) { continue }
        foreach ($line in Get-Content -LiteralPath $file) {
            if ($line -notmatch '^t=(\d+) pid=\d+ (?:panic .*?(?<at>[\w\\/.-]+\.rs:\d+:\d+)|exit: (?<hung>ui thread hung))') { continue }
            [pscustomobject]@{
                Signature = if ($matches['hung']) { "$App $($matches['hung'])" } else { "$App panic $($matches['at'])" }
                Time      = [DateTimeOffset]::FromUnixTimeSeconds([long]$matches[1]).UtcDateTime
            }
        }
    }
}

function Get-WinarchyShellFailures {
    Get-WinarchyLogFailures -Path (Join-Path (Get-WinarchyStateDir) 'shell-boot.log') -App 'shell'
}

function Get-WinarchySystemFailures {
    <# Apagados sin cierre, pantallazos, errores de hardware, reinicios del driver de video y apps colgadas, de los últimos 30 días. #>
    # con -FilterHashtable, el proveedor "Application Hang" falla con "The parameter is incorrect"
    $recent = 'TimeCreated[timediff(@SystemTime) <= 2592000000]'
    $system = "*[System[(Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41 or " +
        "Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] and EventID=1001 or " +
        "Provider[@Name='Microsoft-Windows-WHEA-Logger'] and Level>0 and Level<4 or " +
        "Provider[@Name='Display'] and EventID=4101) and $recent]]"
    $hangs = "*[System[Provider[@Name='Application Hang'] and EventID=1002 and $recent]]"
    foreach ($query in @{ Log = 'System'; Filter = $system }, @{ Log = 'Application'; Filter = $hangs }) {
        foreach ($record in Get-WinEvent -LogName $query.Log -FilterXPath $query.Filter -ErrorAction SilentlyContinue) {
            $first = if ($record.Properties.Count) { [string]$record.Properties[0].Value } else { '' }
            [pscustomobject]@{
                Signature = switch ($record.ProviderName) {
                    'Microsoft-Windows-Kernel-Power' { 'windows unexpected restart (Kernel-Power 41)' }
                    'Microsoft-Windows-WER-SystemErrorReporting' { "windows bugcheck $(($first -split ' ')[0])" }
                    'Microsoft-Windows-WHEA-Logger' { "windows hardware error (WHEA $($record.Id))" }
                    'Display' { "windows display driver reset $first".TrimEnd() }
                    default { "hang $first" }
                }
                Time = $record.TimeCreated.ToUniversalTime()
            }
        }
    }
}

function Get-WinarchyHealthLedgerPath { Join-Path (Get-WinarchyStateDir) 'health-ledger.jsonl' }

function Read-WinarchyHealthLedger {
    $path = Get-WinarchyHealthLedgerPath
    if (-not (Test-Path -LiteralPath $path)) { return }
    foreach ($line in Get-Content -LiteralPath $path) {
        # una línea rota se descarta: el próximo escaneo la rearma desde los logs
        try { $row = $line | ConvertFrom-Json -DateKind Utc -ErrorAction Stop } catch { continue }
        if ($row -and -not (@('signature', 'first_seen', 'last_seen', 'count', 'seen') | Where-Object { $row.PSObject.Properties.Name -notcontains $_ })) { $row }
    }
}

function Write-WinarchyHealthLedger {
    param([AllowEmptyCollection()][object[]]$Rows)
    $path = Get-WinarchyHealthLedgerPath
    New-Item -ItemType Directory -Path (Split-Path $path) -Force | Out-Null
    $lines = @($Rows | Sort-Object signature | ForEach-Object { $_ | ConvertTo-Json -Compress })
    Set-Content -LiteralPath "$path.tmp" -Value $lines -Encoding UTF8
    Move-Item -LiteralPath "$path.tmp" -Destination $path -Force
}

function Merge-WinarchyHealth {
    <# Suma al registro solo lo posterior al último visto de cada firma, así escanear dos veces no cuenta doble. #>
    param([AllowEmptyCollection()][object[]]$Rows = @(), [AllowEmptyCollection()][object[]]$Failures = @())
    $bySignature = @{}
    foreach ($row in $Rows) { $bySignature[$row.signature] = $row }
    foreach ($group in $Failures | Group-Object Signature) {
        $row = $bySignature[$group.Name]
        $new = @($group.Group | Where-Object { -not $row -or $_.Time -gt $row.last_seen } | Sort-Object Time)
        if (-not $new) { continue }
        if (-not $row) {
            $row = [pscustomobject]@{ signature = $group.Name; first_seen = $new[0].Time; last_seen = $null; count = 0; seen = 0 }
            $bySignature[$group.Name] = $row
        }
        $row.last_seen = $new[-1].Time
        $row.count += $new.Count
    }
    $bySignature.Values
}

function Update-WinarchyHealth {
    $files = Join-Path $env:LOCALAPPDATA 'winarchy\files.log'
    $failures = @(Get-WinarchyShellFailures) + @(Get-WinarchyLogFailures -Path $files -App 'files') + @(Get-WinarchySystemFailures)
    Write-WinarchyHealthLedger -Rows @(Merge-WinarchyHealth -Rows @(Read-WinarchyHealthLedger) -Failures $failures)
}

function Get-WinarchyHealthNews {
    <# Firmas nuevas o que crecieron desde la última vez que se miró `winarchy health`. #>
    Read-WinarchyHealthLedger | Where-Object { $_.count -gt $_.seen }
}

function Write-WinarchyHealthReview {
    <# Propuesta de trabajo con las fallas de la última semana; solo escribe el documento. Devuelve su ruta, o nada si no hubo fallas. #>
    $rows = @(Read-WinarchyHealthLedger | Where-Object { $_.last_seen -gt [DateTime]::UtcNow.AddDays(-7) } | Sort-Object count -Descending)
    if (-not $rows) { return }
    $path = Join-Path (Get-WinarchyStateDir) 'health-review.md'
    $text = @("# Health review $(Get-Date -Format yyyy-MM-dd)", '', 'Proposed changes, most frequent failure first. Nothing was fixed automatically.')
    foreach ($row in $rows) {
        $text += '', "## fix: $($row.signature)", '',
            "- Evidence: $($row.count) time(s), first $($row.first_seen.ToLocalTime().ToString('yyyy-MM-dd HH:mm')), last $($row.last_seen.ToLocalTime().ToString('yyyy-MM-dd HH:mm')).",
            '- Next step: reproduce it and find the root cause before changing code.',
            '- Done when: the signature stops growing in `winarchy health` for a week.'
    }
    Set-Content -LiteralPath $path -Value $text -Encoding UTF8
    $path
}

function Invoke-WinarchyHealth {
    param([string]$Action = '')
    if ($Action -notin '', 'scan', 'review') { throw "Unknown subcommand: health $Action (scan|review)" }
    Update-WinarchyHealth
    if ($Action -eq 'scan') {
        $last = Get-Item -LiteralPath (Join-Path (Get-WinarchyStateDir) 'health-review.md') -ErrorAction SilentlyContinue
        if (-not $last -or $last.LastWriteTime -lt (Get-Date).AddDays(-7)) { $null = Write-WinarchyHealthReview }
        return
    }
    if ($Action -eq 'review') {
        $path = Write-WinarchyHealthReview
        if ($path) { Write-WinarchyOk "Proposal written to $path" } else { Write-WinarchyOk 'No failures in the last 7 days.' }
        return
    }
    $rows = @(Read-WinarchyHealthLedger)
    if (-not $rows) { Write-WinarchyOk 'No failures recorded.'; return }
    $rows | Sort-Object last_seen -Descending | Format-Table @{ n = 'Failure'; e = { $_.signature } }, @{ n = 'Count'; e = { $_.count } },
        @{ n = 'New'; e = { $_.count - $_.seen } }, @{ n = 'First'; e = { $_.first_seen.ToLocalTime() } }, @{ n = 'Last'; e = { $_.last_seen.ToLocalTime() } } -AutoSize | Out-Host
    foreach ($row in $rows) { $row.seen = $row.count }
    Write-WinarchyHealthLedger -Rows $rows
}
