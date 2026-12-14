<#
.SYNOPSIS
  Smoke-tests a release build of LaunchDeck.exe the way CI needs it checked.

.DESCRIPTION
  1. The exe is GUI-subsystem (PE Subsystem 2), so no console window opens
     behind the tray icon (FEAT-0001). Debug builds keep their console; this
     script is for release builds only.
  2. --version exits 0.
  3. --self-test passes against a fresh temporary data folder.
  4. The portable guarantee (.claude/rules/00-index.md): the self-test wrote
     nothing outside its data folder. Checked:
       - no LaunchDeck folder under %APPDATA% or %LOCALAPPDATA%
       - no new LaunchDeck* entry under %TEMP%
       - the HKCU Run values that name Launch Deck are unchanged
       - the \LaunchDeck\ Task Scheduler folder is unchanged
     The last two are the only writes outside the folder the app is ever
     allowed (ADR-004, ADR-020), and a self-test must make neither. Both are
     compared before and after, so a developer's real installation on the
     runner machine is not mistaken for a leak.

.EXAMPLE
  pwsh -File scripts/smoke-test.ps1 -Exe target/release/LaunchDeck.exe
#>
param([Parameter(Mandatory = $true)][string]$Exe)

$ErrorActionPreference = "Stop"

$exePath = (Resolve-Path $Exe).Path
$bytes = [System.IO.File]::ReadAllBytes($exePath)
$subsystem = [BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 0x3C) + 0x5C)
if ($subsystem -ne 2) { throw "LaunchDeck.exe is subsystem $subsystem; a release build must be 2 (GUI) so no console window opens." }

function Get-RunValues {
  $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
  if (-not (Test-Path $key)) { return "" }   # a missing Run key is "nothing set"
  $item = Get-ItemProperty -Path $key
  @($item.PSObject.Properties | Where-Object { $_.Name -notlike 'PS*' -and ("$($_.Name) $($_.Value)" -match '(?i)launch ?deck') } |
    ForEach-Object { "$($_.Name)=$($_.Value)" } | Sort-Object) -join "`n"
}
function Get-LdTasks {
  @(Get-ScheduledTask -TaskPath '\LaunchDeck\' -ErrorAction SilentlyContinue | ForEach-Object { $_.TaskName } | Sort-Object) -join "`n"
}
function Get-TempEntries {
  @(Get-ChildItem -LiteralPath ([System.IO.Path]::GetTempPath()) -Filter 'LaunchDeck*' -Force -ErrorAction SilentlyContinue | ForEach-Object Name)
}

$runBefore   = Get-RunValues
$tasksBefore = Get-LdTasks
$tempBefore  = Get-TempEntries
$appDataBefore = Test-Path "$env:APPDATA\LaunchDeck"
$localBefore   = Test-Path "$env:LOCALAPPDATA\LaunchDeck"

# RUNNER_TEMP is not set by every runner; fall back to the system temp dir.
# The folder name does not start with "LaunchDeck", so it is not judged below.
$base = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
$tmp = Join-Path $base "ld-smoke-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
New-Item -ItemType Directory -Force $tmp | Out-Null
Write-Host "self-test data dir: $tmp"
try {
  # A GUI-subsystem exe: `& $exe` does not wait for it and leaves
  # $LASTEXITCODE empty. Start-Process -Wait gives a real exit code.
  $p = Start-Process -FilePath $exePath -ArgumentList @('--version') -Wait -PassThru -NoNewWindow
  if ($p.ExitCode -ne 0) { throw "--version exited with $($p.ExitCode)" }
  $p = Start-Process -FilePath $exePath -ArgumentList @('--self-test', '--data-dir', "`"$tmp`"") -Wait -PassThru -NoNewWindow
  if ($p.ExitCode -ne 0) { throw "--self-test exited with $($p.ExitCode)" }
} finally {
  Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

$broken = @()
if (-not $appDataBefore -and (Test-Path "$env:APPDATA\LaunchDeck")) { $broken += "wrote %APPDATA%\LaunchDeck" }
if (-not $localBefore -and (Test-Path "$env:LOCALAPPDATA\LaunchDeck")) { $broken += "wrote %LOCALAPPDATA%\LaunchDeck" }
$tempNew = @(Get-TempEntries | Where-Object { $tempBefore -notcontains $_ })
if ($tempNew.Count) { $broken += "created $($tempNew -join ', ') under %TEMP%" }
if ((Get-RunValues) -ne $runBefore) { $broken += "changed the HKCU Run value" }
if ((Get-LdTasks) -ne $tasksBefore) { $broken += "changed the \LaunchDeck\ scheduled tasks" }
if ($broken.Count) { throw "Portable rule broken during --self-test: the app $($broken -join '; ')." }

Write-Host "Smoke test passed: GUI subsystem, --version, --self-test, nothing written outside the data folder."
exit 0
