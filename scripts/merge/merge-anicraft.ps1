#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Baseline','Prepare','Report')][string]$Mode,
    [string]$Repo = 'C:\Users\papoi\Documents\GitHub\anicraft',
    [string]$UpstreamUrl = 'https://github.com/storytold/anicraft',
    [string]$UpstreamBranch = 'main',
    [string]$Worktree,
    [string]$IntegrationBranch,
    [string]$Proof,
    [string]$RunDirectory
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$ToolsDir = $PSScriptRoot
$Run = if ($RunDirectory) { [IO.Path]::GetFullPath($RunDirectory) } else { Join-Path $ToolsDir ('logs\' + (Get-Date -Format 'yyyyMMdd_HHmmss') + '-' + $Mode + '-' + $PID) }
New-Item -ItemType Directory -Path $Run -Force | Out-Null
if (-not $Proof) { $Proof = Join-Path $ToolsDir 'baseline.json' }
$Proof = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Proof)

function GitText {
    param([string[]]$Arguments)
    $lines = @(& git @Arguments)
    if ($LASTEXITCODE -ne 0) { throw "git $($Arguments -join ' ') failed ($LASTEXITCODE)" }
    return $lines
}
function RunLogged {
    param([string]$Exe, [string[]]$Arguments, [string]$Log)
    Write-Host "[RUN] $Exe $($Arguments -join ' ')"
    & $Exe @Arguments 2>&1 | ForEach-Object { $_.ToString() } | Tee-Object -FilePath $Log | Out-Host
    return [int]$LASTEXITCODE
}
function RequireOK {
    param([string]$Exe, [string[]]$Arguments, [string]$Name)
    $rc = RunLogged $Exe $Arguments (Join-Path $Run "$Name.log")
    if ($rc -ne 0) { throw "$Name failed ($rc). See $Run" }
}
function AssertClean {
    $s = @(GitText @('status','--porcelain=v1','--untracked-files=all'))
    if ($s.Count) { throw "Working tree must be clean (including untracked files):`n$($s -join "`n")" }
}
function AssertNoOperation {
    foreach ($marker in @('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')) {
        $p = GitText @('rev-parse','--git-path',$marker)
        if (Test-Path -LiteralPath $p) { throw "Git operation already in progress: $marker" }
    }
}
function AssertBuildTracked {
    $null = GitText @('ls-files','--error-unmatch','scripts/build/build.cmd')
    if (-not (Test-Path -LiteralPath 'scripts/build/build.cmd' -PathType Leaf)) { throw 'Missing scripts/build/build.cmd' }
}
function LockHash {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath 'Cargo.lock').Hash
}
function WriteReport {
    param([string]$Path)
    Push-Location -LiteralPath $Path
    try {
        $report = Join-Path $Run 'merge-report.txt'
        $commands = @(
            @{ Name='Status'; Args=@('status','--short','--branch','--untracked-files=all') },
            @{ Name='HEAD'; Args=@('log','-1','--format=%H %s') },
            @{ Name='Merge head (may be absent)'; Args=@('rev-parse','--verify','MERGE_HEAD') },
            @{ Name='Unmerged paths'; Args=@('-c','core.quotepath=false','diff','--name-only','--diff-filter=U') },
            @{ Name='Index conflict stages'; Args=@('-c','core.quotepath=false','ls-files','-u') },
            @{ Name='Staged changes'; Args=@('diff','--cached','--stat') },
            @{ Name='Unstaged changes'; Args=@('diff','--stat') }
        )
        foreach ($c in $commands) {
            "`n=== $($c.Name) ===" | Out-File -FilePath $report -Append -Encoding utf8
            $gitArgs = $c.Args
            & git @gitArgs 2>&1 | ForEach-Object { $_.ToString() } | Out-File -FilePath $report -Append -Encoding utf8
        }
        & git -c core.quotepath=false diff --cc --no-ext-diff --no-color | Out-File -FilePath (Join-Path $Run 'conflicts.diff') -Encoding utf8
        if ($LASTEXITCODE -ne 0) { throw 'Cannot generate conflict diff' }
        Write-Host "Report: $report"
    } finally { Pop-Location }
}

try {
    if ($Mode -eq 'Baseline' -and (Test-Path -LiteralPath $Proof)) { Remove-Item -LiteralPath $Proof }
    if ($Mode -eq 'Report') {
        if (-not $Worktree) { throw 'Report requires -Worktree pointing to the integration checkout.' }
        WriteReport (Resolve-Path -LiteralPath $Worktree).Path
        exit 0
    }
    Push-Location -LiteralPath $Repo
    try {
        $root = (Resolve-Path -LiteralPath (GitText @('rev-parse','--show-toplevel'))).Path
        Set-Location -LiteralPath $root
        AssertNoOperation
        AssertClean
        AssertBuildTracked
        $head = GitText @('rev-parse','HEAD')
        $branch = GitText @('symbolic-ref','--short','HEAD')
        if ($Mode -eq 'Baseline') {
            # Remove obsolete proof before running any checks. A failed attempt must not certify the tree.
            if (-not $env:ANICRAFT_PYTHON_HOME) { $env:ANICRAFT_PYTHON_HOME = 'C:\Python\3.14.6' }
            $env:PYO3_PYTHON = Join-Path $env:ANICRAFT_PYTHON_HOME 'python.exe'
            if (-not (Test-Path -LiteralPath $env:PYO3_PYTHON -PathType Leaf)) { throw 'Python 3.14 executable missing' }
            $env:CARGO_BUILD_JOBS = '8'
            $env:CARGO_TERM_COLOR = 'never'
            RequireOK 'cmd.exe' @('/d','/c','scripts\build\build.cmd') '01-build'
            RequireOK 'cargo' @('check','--workspace','--all-targets','--features','python','--locked','--jobs','8') '02-check'
            RequireOK 'cargo' @('test','--workspace','--all-targets','--features','python','--locked','--jobs','8') '03-test'
            if ((GitText @('rev-parse','HEAD')) -ne $head) { throw 'HEAD changed during baseline' }
            $changed = @(GitText @('diff','--name-only','HEAD'))
            $untracked = @(GitText @('ls-files','--others','--exclude-standard'))
            if ($untracked.Count -or @($changed | Where-Object { $_ -ne 'Cargo.lock' }).Count) { throw 'Build changed files other than Cargo.lock. Review and rerun baseline.' }
            $warnings = @(Select-String -Path (Join-Path $Run '*.log') -Pattern '^\s*warning(?:\[E?\d+\])?:' | Where-Object { $_.Line -notmatch '^\s*warning: (Selective update failed|build failed, waiting for other jobs)' })
            # Warning review is explicit: do not certify a baseline with known warnings.
            if ($warnings.Count) {
                $warnings | Out-File -FilePath (Join-Path $Run 'warnings.txt') -Encoding utf8
                throw 'Warnings found; review warnings.txt and fix/recheck before merge. No baseline proof written.'
            }
            [ordered]@{ repo=$root; branch=$branch; head=$head; lock_sha256=(LockHash); lock_changed=($changed.Count -gt 0); logs=$Run; completed=(Get-Date -Format o) } | ConvertTo-Json | Set-Content -LiteralPath $Proof -Encoding utf8
            Write-Host "Baseline passed. Proof: $Proof"
            if ($changed.Count) { Write-Host 'Commit the updated Cargo.lock ONLY, then run Prepare.' }
            exit 0
        }
        if (-not (Test-Path -LiteralPath $Proof -PathType Leaf)) { throw 'Baseline proof missing. Run Baseline first.' }
        $p = Get-Content -LiteralPath $Proof -Raw | ConvertFrom-Json
        if ($p.repo -ne $root -or $p.branch -ne $branch -or $p.lock_sha256 -ne (LockHash)) { throw 'Baseline does not match this checkout/branch/lockfile. Rerun Baseline.' }
        if ($head -ne $p.head) {
            if (-not $p.lock_changed) { throw 'HEAD changed since Baseline. Rerun Baseline.' }
            $parents = (GitText @('rev-list','--parents','-n','1','HEAD')) -split ' '
            $delta = @(GitText @('diff','--name-only',$p.head,$head))
            if ($parents.Count -ne 2 -or $parents[1] -ne $p.head -or $delta.Count -ne 1 -or $delta[0] -ne 'Cargo.lock') { throw 'Only one direct child commit changing Cargo.lock is accepted after Baseline.' }
        } elseif ($p.lock_changed) { throw 'Commit the verified Cargo.lock before Prepare.' }
        if (-not $IntegrationBranch) { $IntegrationBranch = 'integration/upstream-' + (Get-Date -Format 'yyyyMMdd-HHmmss') }
        if (-not $Worktree) { $Worktree = Join-Path (Split-Path -Parent $root) ('anicraft-merge-' + (Get-Date -Format 'yyyyMMdd-HHmmss')) }
        $Worktree = [IO.Path]::GetFullPath($Worktree)
        if (Test-Path -LiteralPath $Worktree) { throw "Worktree path already exists: $Worktree" }
        if ($Worktree.StartsWith($root.TrimEnd([char[]]'\/') + [IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)) { throw 'Use a sibling worktree, not a directory inside the original checkout.' }
        $null = GitText @('check-ref-format','--branch',$IntegrationBranch)
        if ($IntegrationBranch -in @('main','master',$branch)) { throw 'Choose a dedicated integration branch.' }
        # Fetch only; no changes to origin/upstream remote configuration and no push.
        RequireOK 'git' @('fetch','--no-tags',$UpstreamUrl,"refs/heads/$UpstreamBranch") '04-fetch'
        $up = GitText @('rev-parse','FETCH_HEAD^{commit}')
        $bases = @(GitText @('merge-base','--all',$head,$up))
        if (-not $bases.Count) { throw 'No common ancestor. Do not use --allow-unrelated-histories.' }
        $info = [ordered]@{ original=$root; original_branch=$branch; ours=$head; upstream_url=$UpstreamUrl; upstream_branch=$UpstreamBranch; theirs=$up; merge_bases=$bases; integration_branch=$IntegrationBranch; worktree=$Worktree }
        $info | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $Run 'merge-inputs.json') -Encoding utf8
        Write-Host ($info | ConvertTo-Json)
        RequireOK 'git' @('worktree','add','--no-track','-b',$IntegrationBranch,$Worktree,$head) '05-worktree'
        Push-Location -LiteralPath $Worktree
        try {
            $rc = RunLogged 'git' @('-c','rerere.enabled=false','-c','merge.autoStash=false','merge','--no-ff','--no-commit','--no-edit',$up) (Join-Path $Run '06-merge.log')
            WriteReport $Worktree
            $unmerged = @(GitText @('ls-files','-u'))
            if ($unmerged.Count) { Write-Host 'Merge has conflicts. Do NOT build or commit yet. Send the logs folder.'; exit 2 }
            if ($rc -ne 0) { throw 'Merge failed without indexed conflicts; inspect log.' }
            Write-Host 'Merge has no indexed conflicts. Still requires review and tests. No merge commit made.'
        } finally { Pop-Location }
    } finally { Pop-Location }
} catch {
    Write-Error -ErrorAction Continue $_
    Write-Host "Logs: $Run"
    exit 1
}
