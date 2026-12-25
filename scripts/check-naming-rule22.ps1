# Naming Rule 22 check for TASK-503: no restricted product names in changed files.
param([string]$Base = "5c193511a84c36f65034439724b6d42409c85686")
$ErrorActionPreference = "Stop"
$terms = @(('Power ' + 'Query'), ('Power ' + 'Pivot'), ('Cop' + 'ilot'), ('Smart' + 'Art'), ('Word' + 'Art'), ('Excel-' + 'class'))
$pattern = $terms -join '|'
$files = @()
$files += git diff --name-only $Base -- .
$files += git ls-files --others --exclude-standard
$files = $files | Sort-Object -Unique
$hits = @()
foreach ($file in $files) {
    if (-not (Test-Path $file)) { continue }
    $found = Select-String -Path $file -Pattern $pattern -CaseSensitive:$false -ErrorAction SilentlyContinue
    if ($found) { $hits += $found }
}
if ($hits.Count -gt 0) {
    $hits | ForEach-Object { Write-Error "$($_.Path):$($_.LineNumber): $($_.Line.Trim())" }
    exit 1
}
Write-Output "OK: $($files.Count) changed files, 0 restricted names."
