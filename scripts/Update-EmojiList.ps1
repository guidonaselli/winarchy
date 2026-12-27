<#
.SYNOPSIS
  Regenera assets/emoji.tsv (emoji, grupo, nombre en inglés y en español) desde Unicode y CLDR.
#>
[CmdletBinding()]
param([string]$Emoji = '16.0', [string]$Cldr = '47.0.0')
$ErrorActionPreference = 'Stop'
# lo que dibuja la fuente de cualquier Windows 11 al día; uno más nuevo saldría como un cuadrado
$maxVersion = [version]'15.0'

$names = @{}
foreach ($lang in 'en', 'es') {
    $names[$lang] = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    foreach ($set in @('annotations', 'annotations'), @('annotations-derived', 'annotationsDerived')) {
        $json = Invoke-RestMethod "https://raw.githubusercontent.com/unicode-org/cldr-json/$Cldr/cldr-json/cldr-$($set[0])-full/$($set[1])/$lang/annotations.json" | ForEach-Object { if ($_ -is [string]) { $_ | ConvertFrom-Json -AsHashtable } else { $_ | ConvertTo-Json -Depth 9 | ConvertFrom-Json -AsHashtable } }
        foreach ($pair in $json[$set[1]].annotations.GetEnumerator()) {
            if ($pair.Value.tts) { $names[$lang][$pair.Key.Replace("$([char]0xFE0F)", '')] = $pair.Value.tts[0] }
        }
    }
}

$group = ''
$lines = foreach ($line in (Invoke-RestMethod "https://unicode.org/Public/emoji/$Emoji/emoji-test.txt") -split "`n") {
    if ($line -match '^# group: (.+?)\s*$') { $group = $Matches[1] }
    if ($line -notmatch '^([0-9A-F ]+?)\s*; fully-qualified\s*# \S+ E(\S+) (.+?)\s*$' -or [version]$Matches[2] -gt $maxVersion) { continue }
    $codes, $english = $Matches[1], $Matches[3]
    if ($codes -match '\b1F3F[B-F]\b') { continue }
    $text = -join ($codes -split ' ' | ForEach-Object { [char]::ConvertFromUtf32([Convert]::ToInt32($_, 16)) })
    $key = $text.Replace("$([char]0xFE0F)", '')
    if (-not $names.es.ContainsKey($key)) { throw "CLDR has no Spanish name for $codes ($english)" }
    $text, $group, ($names.en.ContainsKey($key) ? $names.en[$key] : $english), $names.es[$key] -join "`t"
}
$out = Join-Path (Split-Path $PSScriptRoot -Parent) 'assets\emoji.tsv'
[IO.File]::WriteAllText($out, ($lines -join "`n") + "`n")
"$($lines.Count) emojis -> $out"
