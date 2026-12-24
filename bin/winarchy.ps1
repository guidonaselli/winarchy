# winarchy.ps1 — entrypoint de la CLI; importa el módulo del repo y despacha
[CmdletBinding()]
param([Parameter(ValueFromRemainingArguments)][string[]]$Arguments)

$module = Join-Path $PSScriptRoot '..\module\Winarchy\Winarchy.psd1'
Import-Module $module -Force
$pause = $Arguments -contains '--pause'
$Arguments = @($Arguments | Where-Object { $_ -ne '--pause' })
try { Invoke-WinarchyCommand @Arguments }
finally {
    # WezTerm cierra la ventana al terminar el proceso; en finally porque un fallo y `doctor` salen con exit desde el módulo
    if ($pause) { Read-Host '  (Enter to close)' | Out-Null }
}
exit 0
