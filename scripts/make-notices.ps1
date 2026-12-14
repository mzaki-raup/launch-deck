<#
.SYNOPSIS
  Regenerates THIRD_PARTY_NOTICES.md, the licence notices the portable zip
  carries, from the crates linked into launchdeck.exe.

.DESCRIPTION
  Runs cargo-about with `about.toml` (which licences are accepted, which
  target, no build or test dependencies) and the `about.hbs` template. Run it
  whenever Cargo.lock changes, and commit the result with that change.

  -Check generates into a scratch file and fails if the committed file differs,
  without rewriting it.

  Needs cargo-about:  cargo install cargo-about --locked --features cli
  (without `--features cli` it installs nothing - docs/GOTCHAS.md).
#>
param([switch]$Check)

$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot -Parent)

if (-not (Get-Command cargo-about -ErrorAction SilentlyContinue)) {
  throw "cargo-about is not installed. Run: cargo install cargo-about --locked --features cli"
}

$target = "THIRD_PARTY_NOTICES.md"
$out = if ($Check) { "release/notices-check.md" } else { $target }
if ($Check) { New-Item -ItemType Directory -Force release | Out-Null }

cargo about generate --locked --fail about.hbs --output-file $out
if ($LASTEXITCODE -ne 0) { throw "cargo about failed with exit code $LASTEXITCODE" }

# One line ending and one final newline, so the file does not change with the
# machine that generated it.
$text = ((Get-Content $out -Raw) -replace "`r`n", "`n").TrimEnd() + "`n"
[System.IO.File]::WriteAllText((Join-Path (Get-Location) $out), $text, [System.Text.UTF8Encoding]::new($false))

if ($Check) {
  $committed = if (Test-Path $target) { (Get-Content $target -Raw) -replace "`r`n", "`n" } else { "" }
  Remove-Item $out
  if ($committed -ne $text) {
    throw "$target is out of date. Run: pwsh -File scripts/make-notices.ps1"
  }
  Write-Host "$target is up to date."
} else {
  Write-Host "Wrote $target"
}
