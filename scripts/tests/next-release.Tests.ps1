# Pester 5 tests for scripts/next-release.ps1, the release planner.
#
# Every test builds a throwaway git repository under Pester's $TestDrive, makes
# the commits and tags it needs, runs the planner there as its own pwsh process
# (the script ends with `exit`) and reads what it wrote to GITHUB_OUTPUT.
#
#   pwsh -c 'Invoke-Pester scripts/tests'

BeforeAll {
  $script:Planner = (Resolve-Path (Join-Path $PSScriptRoot '..' 'next-release.ps1')).Path
  $script:Counter = 0

  # A new, empty repository with one commit that warrants nothing.
  function New-Repo {
    $script:Counter++
    $dir = Join-Path $TestDrive "repo$script:Counter"
    New-Item -ItemType Directory -Path $dir | Out-Null
    Push-Location $dir
    try {
      git init --quiet --initial-branch=main 2>&1 | Out-Null
      git config user.name 'Planner Test'
      git config user.email 'planner@example.invalid'
      git config commit.gpgsign false
      git config tag.gpgsign false
      git config core.autocrlf false
    } finally { Pop-Location }
    Add-Commit $dir 'chore: start the repository'
    $dir
  }

  function Add-Commit([string]$Dir, [string]$Subject, [string]$Body = '') {
    Push-Location $Dir
    try {
      $script:Counter++
      "change $script:Counter" | Set-Content -Path (Join-Path $Dir "file$script:Counter.txt")
      git add --all 2>&1 | Out-Null
      if ($Body) { git commit --quiet -m $Subject -m $Body 2>&1 | Out-Null }
      else { git commit --quiet -m $Subject 2>&1 | Out-Null }
      if ($LASTEXITCODE -ne 0) { throw "git commit failed for '$Subject'" }
    } finally { Pop-Location }
  }

  function Add-Tag([string]$Dir, [string]$Tag) {
    Push-Location $Dir
    try {
      git tag $Tag 2>&1 | Out-Null
      if ($LASTEXITCODE -ne 0) { throw "git tag failed for '$Tag'" }
    } finally { Pop-Location }
  }

  # Runs the planner in $Dir and returns its outputs, its notes and its exit code.
  function Invoke-Planner([string]$Dir, [string[]]$Arguments = @()) {
    $out = Join-Path $Dir 'planner-output.txt'
    $notes = Join-Path $Dir 'release' 'notes.md'
    Remove-Item $out, $notes -ErrorAction SilentlyContinue
    $before = $env:GITHUB_OUTPUT
    $env:GITHUB_OUTPUT = $out
    Push-Location $Dir
    try {
      $log = & pwsh -NoProfile -File $script:Planner -NotesFile $notes @Arguments 2>&1
      $code = $LASTEXITCODE
    } finally {
      Pop-Location
      $env:GITHUB_OUTPUT = $before
    }
    $plan = @{}
    if (Test-Path $out) {
      foreach ($line in Get-Content $out) {
        $name, $value = $line -split '=', 2
        $plan[$name] = $value
      }
    }
    [pscustomobject]@{
      ExitCode = $code
      Plan     = $plan
      Notes    = if (Test-Path $notes) { Get-Content $notes -Raw } else { '' }
      Log      = ($log | Out-String)
    }
  }

  # A repository whose last stable release is v1.2.3.
  function New-ReleasedRepo {
    $dir = New-Repo
    Add-Commit $dir 'feat: the first feature'
    Add-Tag $dir 'v1.2.3'
    $dir
  }
}

Describe 'the first release' {
  It 'is the first version when no tag exists and a commit warrants a release' {
    $dir = New-Repo
    Add-Commit $dir 'feat: the first feature'
    $r = Invoke-Planner $dir
    $r.ExitCode | Should -Be 0
    $r.Plan.version | Should -Be '0.1.0'
    $r.Plan.tag | Should -Be 'v0.1.0'
    $r.Plan.previous | Should -Be ''
    $r.Plan.channel | Should -Be 'stable'
  }

  It 'takes the first version it is given' {
    $dir = New-Repo
    Add-Commit $dir 'fix: a first fix'
    (Invoke-Planner $dir @('-FirstVersion', '0.5.0')).Plan.version | Should -Be '0.5.0'
  }

  It 'plans nothing when no commit warrants a release' {
    $dir = New-Repo
    Add-Commit $dir 'docs: describe the project'
    $r = Invoke-Planner $dir
    $r.ExitCode | Should -Be 0
    $r.Plan.version | Should -Be ''
    $r.Plan.tag | Should -Be ''
  }
}

Describe 'the bump of each Conventional Commit type' {
  It '<subject> plans <expected>' -ForEach @(
    @{ subject = 'feat: a new pane'; expected = '1.3.0' }
    @{ subject = 'feat(launchdeck-settings): a new pane'; expected = '1.3.0' }
    @{ subject = 'fix: the wrong time'; expected = '1.2.4' }
    @{ subject = 'fix(launchdeck-core): the wrong time'; expected = '1.2.4' }
    @{ subject = 'perf: a cached layout'; expected = '1.2.4' }
    @{ subject = 'security: a bounded decode'; expected = '1.2.4' }
    @{ subject = 'feat!: a new settings file'; expected = '2.0.0' }
    @{ subject = 'fix(launchdeck-sync)!: a new schema'; expected = '2.0.0' }
  ) {
    $dir = New-ReleasedRepo
    Add-Commit $dir $subject
    $r = Invoke-Planner $dir
    $r.ExitCode | Should -Be 0
    $r.Plan.version | Should -Be $expected
    $r.Plan.tag | Should -Be "v$expected"
    $r.Plan.previous | Should -Be 'v1.2.3'
    $r.Plan.republish | Should -Be 'false'
  }

  It 'a BREAKING CHANGE footer plans a major release' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'refactor: the settings file' 'BREAKING CHANGE: the old file is no longer read'
    (Invoke-Planner $dir).Plan.version | Should -Be '2.0.0'
  }

  It '<type>: plans no release' -ForEach @(
    @{ type = 'docs' }, @{ type = 'chore' }, @{ type = 'refactor' }, @{ type = 'test' },
    @{ type = 'ci' }, @{ type = 'style' }, @{ type = 'build' }
  ) {
    $dir = New-ReleasedRepo
    Add-Commit $dir "${type}: something that ships nothing"
    $r = Invoke-Planner $dir
    $r.ExitCode | Should -Be 0
    $r.Plan.version | Should -Be ''
    $r.Plan.tag | Should -Be ''
    $r.Notes | Should -Be ''
  }

  It 'the largest bump among several commits wins' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'fix: the wrong time'
    Add-Commit $dir 'feat: a new pane'
    Add-Commit $dir 'docs: describe the pane'
    (Invoke-Planner $dir).Plan.version | Should -Be '1.3.0'
  }

  It 'a merge commit alone plans nothing' {
    $dir = New-ReleasedRepo
    Push-Location $dir
    try {
      git switch --quiet -c docs/branch 2>&1 | Out-Null
    } finally { Pop-Location }
    Add-Commit $dir 'docs: on a branch'
    Push-Location $dir
    try {
      git switch --quiet main 2>&1 | Out-Null
      git merge --quiet --no-ff docs/branch -m "Merge branch 'docs/branch'" 2>&1 | Out-Null
    } finally { Pop-Location }
    (Invoke-Planner $dir).Plan.version | Should -Be ''
  }
}

Describe 'a documentation-only push' {
  It 'produces no release, however many commits it has' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'docs: the user guide'
    Add-Commit $dir 'docs(tasks): close out the ledger'
    Add-Commit $dir 'Document the release flow'
    $r = Invoke-Planner $dir
    $r.ExitCode | Should -Be 0
    $r.Plan.version | Should -Be ''
    $r.Plan.tag | Should -Be ''
    $r.Plan.republish | Should -Be 'false'
    $r.Log | Should -Match 'No commits since v1\.2\.3 warrant a release'
  }
}

Describe 'subjects written without a type' {
  It '<subject> plans <expected>' -ForEach @(
    @{ subject = 'Add a weather pane'; expected = '1.3.0' }
    @{ subject = 'Implement the scheduler'; expected = '1.3.0' }
    @{ subject = 'Fix the wrong time'; expected = '1.2.4' }
    @{ subject = 'Tweak the toast shadow'; expected = '1.2.4' }
    @{ subject = 'wip(launchdeck-settings): an unknown type'; expected = '1.2.4' }
    @{ subject = 'Document the scheduler'; expected = '' }
    @{ subject = 'Revert the toast shadow'; expected = '' }
  ) {
    $dir = New-ReleasedRepo
    Add-Commit $dir $subject
    (Invoke-Planner $dir).Plan.version | Should -Be $expected
  }
}

Describe 'a forced version' {
  It 'a release: trailer sets the version' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'fix: the last bug of the phase' 'release: 3.0.0'
    $r = Invoke-Planner $dir
    $r.Plan.version | Should -Be '3.0.0'
    $r.Plan.tag | Should -Be 'v3.0.0'
  }

  It 'a release: trailer releases even a commit that would cut nothing' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'docs: close the phase' 'release: 3.0.0'
    (Invoke-Planner $dir).Plan.version | Should -Be '3.0.0'
  }
}

Describe 'the release notes' {
  It 'sorts the commits under Added, Fixed, Changed and Security' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'feat: a weather pane'
    Add-Commit $dir 'fix: the wrong time'
    Add-Commit $dir 'perf: a cached layout'
    Add-Commit $dir 'security: a bounded decode'
    Add-Commit $dir 'docs: describe the pane'
    $r = Invoke-Planner $dir
    $r.Notes | Should -Match '(?s)### Added\s+- A weather pane \([0-9a-f]{8}\)'
    $r.Notes | Should -Match '(?s)### Fixed\s+- The wrong time \([0-9a-f]{8}\)'
    $r.Notes | Should -Match '(?s)### Changed\s+- A cached layout \([0-9a-f]{8}\)'
    $r.Notes | Should -Match '(?s)### Security\s+- A bounded decode \([0-9a-f]{8}\)'
    $r.Notes | Should -Not -Match 'describe the pane'
  }

  It 'leaves out what an earlier release already described' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'fix: the wrong time'
    $r = Invoke-Planner $dir
    $r.Notes | Should -Match 'The wrong time'
    $r.Notes | Should -Not -Match 'The first feature'
  }
}

Describe 'the beta channel' {
  It 'plans the first beta of the next version' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'feat: a new pane'
    $r = Invoke-Planner $dir @('-Channel', 'beta')
    $r.Plan.version | Should -Be '1.3.0-beta.1'
    $r.Plan.tag | Should -Be 'v1.3.0-beta.1'
    $r.Plan.channel | Should -Be 'beta'
  }

  It 'counts up from the previous beta of the same version' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'feat: a new pane'
    Add-Tag $dir 'v1.3.0-beta.1'
    Add-Commit $dir 'fix: the new pane'
    $r = Invoke-Planner $dir @('-Channel', 'beta')
    $r.Plan.version | Should -Be '1.3.0-beta.2'
    $r.Plan.previous | Should -Be 'v1.3.0-beta.1'
    $r.Notes | Should -Match 'The new pane'
    $r.Notes | Should -Not -Match 'A new pane'
  }

  It 'plans nothing when nothing new came since the previous beta' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'feat: a new pane'
    Add-Tag $dir 'v1.3.0-beta.1'
    Add-Commit $dir 'docs: describe the pane'
    (Invoke-Planner $dir @('-Channel', 'beta')).Plan.version | Should -Be ''
  }

  It 'a stable release ignores beta tags' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'feat: a new pane'
    Add-Tag $dir 'v1.3.0-beta.1'
    $r = Invoke-Planner $dir
    $r.Plan.version | Should -Be '1.3.0'
    $r.Plan.previous | Should -Be 'v1.2.3'
  }
}

Describe 'a tag that was never published' {
  It 'is planned again when nothing new warrants a release' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'docs: after the release'
    $r = Invoke-Planner $dir @('-Republish', 'v1.2.3')
    $r.ExitCode | Should -Be 0
    $r.Plan.version | Should -Be '1.2.3'
    $r.Plan.tag | Should -Be 'v1.2.3'
    $r.Plan.republish | Should -Be 'true'
    $r.Notes | Should -Match 'Release 1\.2\.3'
  }

  It 'gives way to a new commit that warrants a release' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'fix: the wrong time'
    $r = Invoke-Planner $dir @('-Republish', 'v1.2.3')
    $r.Plan.version | Should -Be '1.2.4'
    $r.Plan.republish | Should -Be 'false'
  }

  It 'is not planned for a tag that is not the newest' {
    $dir = New-ReleasedRepo
    Add-Commit $dir 'docs: after the release'
    $r = Invoke-Planner $dir @('-Republish', 'v1.0.0')
    $r.Plan.version | Should -Be ''
    $r.Plan.republish | Should -Be 'false'
  }
}
