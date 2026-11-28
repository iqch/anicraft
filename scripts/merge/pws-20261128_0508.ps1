#requires -Version 7.4
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Repo = 'C:\Users\papoi\Documents\GitHub\anicraft'
Set-Location -LiteralPath $Repo
$branch = 'baseline/anicraft-20261128_020904_753'
$head = 'cacf496d6ee5903b2f07034c37bf405d6484dba8'
$main = '59bd19e4dc3361e3b78f953ee8edcbce73ca2499'
$lock = 'C64DDE57C265F1F69EEACCF42C02240C84C4C64B3EDF5EFF5207A004D37ED46A'
$sourceHash = '9B561F81559ECE3312E70E29A1BCCCBD77FD57AF7BDB0AA0A7163E23E5EA082A'
$indexHash = 'D7362AC1434E1B548532AA67F83B0350D0322641DC541378D70253D41F84C2B3'
$scriptHash = 'E08DB501A80F03151C126DD6716D6B1734C89F6C9C6E2F5167B6F1DA20F77D36'
$own = 'scripts/merge/pws-20261128_0508.ps1'
$stamp = Get-Date -Format 'yyyyMMdd_HHmmss_fff'
$run = Join-Path $Repo "scripts/merge/logs/result-R18-$stamp-$PID"
New-Item -ItemType Directory -Path $run -Force | Out-Null
$log = Join-Path $run 'console.log'
$work = Join-Path (Split-Path -Parent $Repo) "anicraft-integration-$stamp"
$integration = "integration/upstream-$stamp"
$rc = 1
function Log([string]$Text) { $Text | Tee-Object -FilePath $log -Append | Out-Host }
function Git([string[]]$ArgsList) {
    Log "> git $($ArgsList -join ' ')"
    $out = @(& git.exe --no-pager -c core.quotepath=false @ArgsList 2>> $log)
    $code = $LASTEXITCODE
    foreach ($line in $out) { Log $line }
    Log "[Exit $code]"
    if ($code -ne 0) { throw "Git failed ($code)" }
    $out
}
function Hash([string]$Text) {
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Text)))
}
function TextHash([string]$Path) {
    Hash ([IO.File]::ReadAllText((Resolve-Path -LiteralPath $Path).Path).Replace("`r`n","`n"))
}
function Ordinal([string[]]$Files) {
    [Array]::Sort($Files,[StringComparer]::Ordinal)
    $Files
}
function GroupHash([string[]]$Files) {
    $rows = foreach ($p in $Files) { "${p}:$(TextHash $p)" }
    Hash ($rows -join "`n")
}
function GitFile([string]$File,[string[]]$ArgsList) {
    & git.exe --no-pager -c core.quotepath=false @ArgsList > $File 2>> $log
    if ($LASTEXITCODE -ne 0) { throw "Cannot export $File" }
}
try {
    Log "Repo: $Repo"
    Log "Started: $((Get-Date).ToString('o'))"
    if ((Resolve-Path -LiteralPath (Git @('rev-parse','--show-toplevel'))).Path -ne (Get-Location).Path) { throw 'Wrong repository root' }
    if ((Git @('rev-parse','HEAD')) -ne $head -or (Git @('branch','--show-current')) -ne $branch) { throw 'Unexpected HEAD or branch' }
    if ((Git @('rev-parse','refs/heads/main')) -ne $main) { throw 'main changed' }
    foreach ($marker in @('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')) {
        if (Test-Path -LiteralPath (Git @('rev-parse','--git-path',$marker))) { throw "Active Git operation: $marker" }
    }
    if (@(Git @('ls-files','-u')).Count) { throw 'Unmerged index' }
    $staged = @(Ordinal @(Git @('diff','--cached','--name-only','--no-renames')))
    if ($staged.Count -ne 51 -or (Hash ($staged -join "`n")) -ne $indexHash) { throw 'Index differs from R17 report' }
    $scripts = @($staged | Where-Object { $_.StartsWith('scripts/merge/') })
    $paths = @(Ordinal (@($staged | Where-Object { $_ -ne 'Cargo.lock' -and -not $_.StartsWith('scripts/merge/') }) + 'docs/guide/reference/shortcuts.md'))
    if ((Get-FileHash -LiteralPath 'Cargo.lock').Hash -ne $lock -or (GroupHash $paths) -ne $sourceHash -or (GroupHash $scripts) -ne $scriptHash) { throw 'Verified contents changed' }
    if (@(Git @('diff','--name-only','--no-renames')).Count) { throw 'Unstaged tracked changes' }
    $new = @(Git @('ls-files','--others','--exclude-standard'))
    if ($new.Count) {
        if ($new.Count -ne 1 -or $new[0] -cne $own -or (TextHash $own) -ne (TextHash $PSCommandPath)) { throw 'Unexpected untracked files' }
        $null = Git @('add','--',$own)
        $staged = @(Ordinal ($staged + $own))
    }
    $actual = @(Ordinal @(Git @('diff','--cached','--name-only','--no-renames')))
    if (($actual -join "`n") -cne ($staged -join "`n")) { throw 'Index changed' }
    if (Test-Path -LiteralPath $work) { throw 'Worktree already exists' }
    $tree = Git @('write-tree')
    $null = Git @('diff','--cached','--stat')
    $null = Git @('commit','-m','checkpoint: verified AniCraft baseline before upstream merge')
    $baseline = Git @('rev-parse','HEAD')
    Log "BASELINE_HEAD=$baseline"
    if ((Git @('rev-parse','HEAD^{tree}')) -ne $tree) { throw 'Committed tree differs from verified index' }
    if (@(Git @('status','--porcelain=v1','--untracked-files=all')).Count) { throw 'Baseline tree not clean' }
    if ((Get-FileHash -LiteralPath 'Cargo.lock').Hash -ne $lock -or (GroupHash $paths) -ne $sourceHash) { throw 'Sources changed during commit' }
    $null = Git @('fetch','--no-tags','--no-recurse-submodules','https://github.com/storytold/anicraft.git','refs/heads/main')
    $upstream = Git @('rev-parse','FETCH_HEAD^{commit}')
    $bases = @(Git @('merge-base','--all',$baseline,$upstream))
    $null = Git @('worktree','add','-b',$integration,$work,$baseline)
    Log "WORKTREE=$work"
    Log "INTEGRATION_BRANCH=$integration"
    Log "UPSTREAM_HEAD=$upstream"
    Log "MERGE_BASES=$($bases -join ',')"
    [ordered]@{ baseline=$baseline; upstream=$upstream; bases=$bases; worktree=$work; branch=$integration } |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $run 'merge.json') -Encoding utf8
    Set-Location -LiteralPath $work
    Log "> git merge --no-commit --no-ff --no-edit --no-autostash $upstream"
    & git.exe -c rerere.enabled=false -c merge.conflictStyle=diff3 merge --no-commit --no-ff --no-edit --no-autostash $upstream 2>&1 |
        ForEach-Object { $_.ToString() } | Tee-Object -FilePath (Join-Path $run 'merge.log') | Out-Host
    $mergeCode = $LASTEXITCODE
    Log "Merge exit code: $mergeCode"
    $null = Git @('status','--short','--branch','--untracked-files=all')
    $unmerged = @(Git @('ls-files','-u'))
    Set-Content -LiteralPath (Join-Path $run 'unmerged.txt') -Value ($unmerged -join "`n") -Encoding utf8
    GitFile (Join-Path $run 'staged.diff') @('diff','--cached','--binary','--no-ext-diff','--no-textconv','HEAD')
    GitFile (Join-Path $run 'conflicts.diff') @('diff','--cc','--no-ext-diff','--no-textconv')
    $blobs = Join-Path $run 'blobs'
    New-Item -ItemType Directory -Path $blobs -Force | Out-Null
    foreach ($line in $unmerged) {
        if ($line -notmatch '^[0-7]+ ([0-9a-f]{40,64}) [123]\t') { throw "Unexpected index entry: $line" }
        $sha = $Matches[1]
        $file = Join-Path $blobs $sha
        if (-not (Test-Path -LiteralPath $file)) { GitFile $file @('cat-file','blob',$sha) }
    }
    if ((Git @('rev-parse','HEAD')) -ne $baseline -or (Git @('rev-parse','refs/heads/main')) -ne $main) { throw 'Unexpected branch movement' }
    if ($mergeCode -eq 1 -and $unmerged.Count) { Log 'MERGE=CONFLICTS'; $rc = 2 }
    elseif ($mergeCode -eq 0 -and -not $unmerged.Count) { Log 'MERGE=NO_CONFLICTS'; $rc = 0 }
    else { throw 'Unexpected merge result; inspect report' }
} catch { Log "ERROR: $_" }
finally {
    Set-Location -LiteralPath $Repo
    Log "Finished: $((Get-Date).ToString('o'))"
    Log "Exit code: $rc"
    try {
        [IO.Compression.ZipFile]::CreateFromDirectory($run, "$run.zip")
        Write-Host "RESULT_ZIP=$run.zip"
    } catch { Log "Archive failed: $_"; Write-Host "RESULT_DIR=$run"; $rc = 1 }
}
exit $rc
