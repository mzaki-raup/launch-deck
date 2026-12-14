<#
.SYNOPSIS
  The checks every CI run makes before any Rust: conflict markers, scripts that
  parse, and whether the Cargo workspace exists yet.

.DESCRIPTION
  Writes has_cargo=true|false to $env:GITHUB_OUTPUT. Until M0 creates the root
  Cargo.toml there is nothing to build, and the workflows skip their Rust
  steps rather than going red on every documentation push.

  Conflict markers fail the run outright: a half-resolved merge of
  docs/CHANGELOG.md once shipped in five releases of a sibling project because
  nothing read the file (docs/GOTCHAS.md). Only the `<<<<<<< ` / `>>>>>>> `
  lines are matched; a bare `=======` is a legitimate Markdown underline.
#>
$ErrorActionPreference = "Stop"

$files = git ls-files -- '*.md' '*.rs' '*.toml' '*.yml' '*.yaml' '*.ps1' '*.json' '*.hbs'
$hits = @($files | ForEach-Object { Select-String -LiteralPath $_ -Pattern '^(<{7}|>{7}) ' })
if ($hits.Count -gt 0) {
  $hits | ForEach-Object { Write-Host "$($_.Path):$($_.LineNumber): $($_.Line)" }
  throw "conflict markers left in $($hits.Count) line(s)"
}
Write-Host "No conflict markers."

foreach ($s in Get-ChildItem scripts -Filter *.ps1 -Recurse) {
  # [ref] needs an existing variable; an undeclared one throws under Stop.
  $tokens = $null; $errs = $null
  $null = [System.Management.Automation.Language.Parser]::ParseFile($s.FullName, [ref]$tokens, [ref]$errs)
  if ($errs -and $errs.Count) { throw "$($s.Name) does not parse: $($errs[0].Message)" }
}
Write-Host "PowerShell scripts parse."

$has = Test-Path Cargo.toml
if ($env:GITHUB_OUTPUT) {
  "has_cargo=$($has.ToString().ToLower())" | Out-File $env:GITHUB_OUTPUT -Append -Encoding utf8
}
if (-not $has) {
  $msg = "No Cargo.toml yet (milestone M0 creates it): the Rust checks are skipped."
  Write-Host "::notice::$msg"
  if ($env:GITHUB_STEP_SUMMARY) { Add-Content -Path $env:GITHUB_STEP_SUMMARY -Value "- $msg" -Encoding utf8 }
}
exit 0
