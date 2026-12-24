# Toml.ps1 — parser TOML mínimo para theme.toml / games.toml / versions.lock.toml
# Soporta: [seccion], [[tabla-array]], key = "string" | numero | true/false, comentarios #.
# NO soporta: strings multilínea, arrays inline, tablas inline (no se usan en Winarchy).

function ConvertFrom-WinarchyToml {
    param([Parameter(Mandatory)][AllowEmptyString()][AllowNull()][string]$Content)

    $root = @{}
    $current = $root

    foreach ($rawLine in ($Content -split "`r?`n")) {
        $line = $rawLine.Trim()
        if ($line.Length -eq 0 -or $line.StartsWith('#')) { continue }

        # [[tabla.array]]
        if ($line -match '^\[\[\s*([^\]]+?)\s*\]\]\s*(#.*)?$') {
            $name = $Matches[1]
            if (-not $root.ContainsKey($name)) {
                $root[$name] = [System.Collections.Generic.List[object]]::new()
            }
            $current = @{}
            $root[$name].Add($current)
            continue
        }

        # [seccion]
        if ($line -match '^\[\s*([^\]]+?)\s*\]\s*(#.*)?$') {
            $name = $Matches[1]
            if (-not $root.ContainsKey($name)) { $root[$name] = @{} }
            $current = $root[$name]
            continue
        }

        # key = value  (key puede venir entre comillas, ej. "LGUG2Z.komorebi")
        if ($line -match '^("(?<qkey>[^"]+)"|(?<key>[A-Za-z0-9_\-\.]+))\s*=\s*(?<val>.+)$') {
            $key = if ($Matches['qkey']) { $Matches['qkey'] } else { $Matches['key'] }
            $raw = $Matches['val'].Trim()

            # Formas no soportadas: sin este guard caen al fallback de valor desnudo y
            # se guardan como string basura ('["x"' para un array inline) en vez de fallar.
            if ($raw -match '^[\[\{]' -or $raw.StartsWith('"""') -or $raw.StartsWith("'''")) {
                throw "Unsupported TOML value for key '$key': $raw"
            }

            if ($raw -match '^"(?<s>(?:[^"\\]|\\.)*)"') {
                $value = $Matches['s'] -replace '\\"', '"' -replace '\\\\', '\'
            }
            elseif ($raw -match "^'(?<s>[^']*)'") {
                $value = $Matches['s']
            }
            elseif ($raw -match '^(?<b>true|false)\b') {
                $value = [bool]::Parse($Matches['b'])
            }
            elseif ($raw -match '^(?<n>-?\d+(\.\d+)?)\s*(#.*)?$') {
                $value = if ($Matches['n'] -like '*.*') { [double]$Matches['n'] } else { [int64]$Matches['n'] }
            }
            else {
                $value = ($raw -split '#', 2)[0].Trim()
            }
            $current[$key] = $value
            continue
        }

        throw "Unsupported TOML line: '$line'"
    }
    $root
}

function Remove-WinarchyTomlBlock {
    <# Quita los bloques [[Name]] para los que Where da verdadero y deja el resto byte por byte. #>
    param(
        [Parameter(Mandatory)][AllowEmptyString()][string]$Content,
        [Parameter(Mandatory)][string[]]$Name,
        [Parameter(Mandatory)][scriptblock]$Where
    )
    $lines = [regex]::Split($Content, '(?<=\n)')
    $out = [System.Collections.Generic.List[string]]::new()
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i].Trim() -notmatch '^\[\[\s*([^\]]+?)\s*\]\]\s*(#.*)?$' -or $Matches[1] -notin $Name) {
            $out.Add($lines[$i])
            continue
        }
        $section = $Matches[1]
        # el bloque termina en su última clave: los comentarios y líneas en blanco de después son del siguiente
        $last = $i
        for ($j = $i + 1; $j -lt $lines.Count -and -not $lines[$j].Trim().StartsWith('['); $j++) {
            $text = $lines[$j].Trim()
            if ($text -and -not $text.StartsWith('#')) { $last = $j }
        }
        $block = $lines[$i..$last]
        if (& $Where (ConvertFrom-WinarchyToml -Content (-join $block))[$section][0]) {
            if ($out.Count -and -not $out[$out.Count - 1].Trim()) { $out.RemoveAt($out.Count - 1) }
        }
        else { $out.AddRange([string[]]$block) }
        $i = $last
    }
    -join $out
}

function Import-WinarchyToml {
    param([Parameter(Mandatory)][string]$Path)
    if (-not (Test-Path $Path)) { throw "TOML file not found: $Path" }
    ConvertFrom-WinarchyToml -Content ([IO.File]::ReadAllText((Convert-Path $Path)))
}
