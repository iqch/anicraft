#requires -Version 7.4
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Repo = 'C:\Users\papoi\Documents\GitHub\anicraft'
Set-Location -LiteralPath $Repo
$branch = 'baseline/anicraft-20261128_020904_753'
$head = 'cacf496d6ee5903b2f07034c37bf405d6484dba8'
$main = '59bd19e4dc3361e3b78f953ee8edcbce73ca2499'
$lock = 'C64DDE57C265F1F69EEACCF42C02240C84C4C64B3EDF5EFF5207A004D37ED46A'
$expected = '9B561F81559ECE3312E70E29A1BCCCBD77FD57AF7BDB0AA0A7163E23E5EA082A'
$paths = @(
    'crates/engine/src/cmds_layer.rs'
    'crates/engine/src/cmds_layer_tests.rs'
    'crates/engine/src/cmds_plugin.rs'
    'crates/engine/src/cmds_references.rs'
    'crates/engine/src/export_frames.rs'
    'crates/engine/src/plugin_tests.rs'
    'crates/engine/src/publish.rs'
    'crates/engine/src/render_service.rs'
    'crates/engine/src/tests.rs'
    'crates/render/src/lib.rs'
    'crates/render/src/motion_blur.rs'
    'docs/composecraft-parallel-rendering.md'
    'docs/guide/reference/commands.md'
    'docs/guide/reference/shortcuts.md'
    'docs/localisation.md'
    'src/app.rs'
    'src/composecraft_fx.rs'
    'src/dock.rs'
    'src/dock_ui.rs'
    'src/freeze_diag.rs'
    'src/fx_panel.rs'
    'src/fx_spline.rs'
    'src/gpu_fx.rs'
    'src/i18n/tests.rs'
    'src/layer_props.rs'
    'src/library.rs'
    'src/main.rs'
    'src/movie_explorer.rs'
    'src/panels.rs'
    'src/platform.rs'
    'src/publish_panel.rs'
    'src/python.rs'
    'src/reference_scene_view.rs'
    'src/references_editor.rs'
    'src/remote.rs'
    'src/sequence_editor.rs'
    'src/stage.rs'
    'src/theme.rs'
    'src/timeline.rs'
)
$scripts = @(
    '20261128_021053'
    '20261128_023222'
    '20261128_023722'
    '20261128_025742'
    '20261128_033413'
    '20261128_0345'
    '20261128_0357'
    '20261128_0412'
    '20261128_0419'
    '20261128_0443'
    '20261128_0448'
) | ForEach-Object { "scripts/merge/pws-$_.ps1" }
$own = 'scripts/merge/pws-20261128_0504.ps1'
$stamp = Get-Date -Format 'yyyyMMdd_HHmmss_fff'
$run = Join-Path $Repo "scripts/merge/logs/result-R17-$stamp-$PID"
New-Item -ItemType Directory -Path $run -Force | Out-Null
$log = Join-Path $run 'console.log'
$work = Join-Path (Split-Path -Parent $Repo) "anicraft-integration-$stamp"
$integration = "integration/upstream-$stamp"
$started = Get-Date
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
function TextHash([string]$Path) {
    $s = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $Path).Path).Replace("`r`n","`n")
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($s)))
}
function GroupHash([string[]]$Files) {
    $rows = foreach ($p in $Files) { "${p}:$(TextHash $p)" }
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes(($rows -join "`n"))))
}
function GitFile([string]$File,[string[]]$ArgsList) {
    & git.exe --no-pager -c core.quotepath=false @ArgsList > $File 2>> $log
    if ($LASTEXITCODE -ne 0) { throw "Cannot export $File" }
}
try {
    Log "Repo: $Repo"
    Log "Started: $($started.ToString('o'))"
    if ((Resolve-Path -LiteralPath (Git @('rev-parse','--show-toplevel'))).Path -ne (Get-Location).Path) { throw 'Wrong repository root' }
    if ((Git @('rev-parse','HEAD')) -ne $head -or (Git @('branch','--show-current')) -ne $branch) { throw 'Unexpected HEAD or branch' }
    if ((Git @('rev-parse','refs/heads/main')) -ne $main) { throw 'main changed' }
    foreach ($marker in @('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')) {
        if (Test-Path -LiteralPath (Git @('rev-parse','--git-path',$marker))) { throw "Active Git operation: $marker" }
    }
    if ((Get-FileHash -LiteralPath 'Cargo.lock').Hash -ne $lock -or (GroupHash $paths) -ne $expected) { throw 'Verified sources or lockfile changed' }
    if ((GroupHash $scripts) -ne '67D5E65CE5EB2BCB19C98FE172E2F16CF6968591B6F5F9CCD8A55B2651195DE3') { throw 'Previous scripts changed' }
    $stage = @()
    foreach ($line in @(Git @('status','--porcelain=v1','--untracked-files=all'))) {
        $p = $line.Substring(3)
        if ($line.StartsWith(' M ') -and ($p -eq 'Cargo.lock' -or $paths -ccontains $p)) { $stage += $p; continue }
        if ($line.StartsWith('?? ') -and $scripts -ccontains $p) { $stage += $p; continue }
        if ($line -ceq "?? $own" -and (TextHash $own) -eq (TextHash $PSCommandPath)) { $stage += $p; continue }
        throw "Unexpected working tree change: $line"
    }
    if (-not ($stage -contains 'Cargo.lock')) { throw 'Expected lockfile change missing' }
    if (Test-Path -LiteralPath $work) { throw 'Worktree path already exists' }
    $null = Git (@('add','--') + $stage)
    $staged = @(Git @('diff','--cached','--name-only'))
    if (@(Compare-Object ($stage | Sort-Object) ($staged | Sort-Object)).Count) { throw 'Unexpected staged paths' }
    $null = Git @('diff','--cached','--stat')
    $null = Git @('commit','-m','checkpoint: verified AniCraft baseline before upstream merge')
    $baseline = Git @('rev-parse','HEAD')
    Log "BASELINE_HEAD=$baseline"
    if (@(Git @('status','--porcelain=v1','--untracked-files=all')).Count) { throw 'Baseline tree not clean' }
    if ((Get-FileHash -LiteralPath 'Cargo.lock').Hash -ne $lock -or (GroupHash $paths) -ne $expected) { throw 'Sources changed during commit' }
    $null = Git @('fetch','--no-tags','--no-recurse-submodules','https://github.com/storytold/anicraft.git','refs/heads/main')
    $upstream = Git @('rev-parse','FETCH_HEAD^{commit}')
    $bases = @(Git @('merge-base','--all',$baseline,$upstream))
    $null = Git @('worktree','add','-b',$integration,$work,$baseline)
    Log "WORKTREE=$work"
    Log "INTEGRATION_BRANCH=$integration"
    Log "UPSTREAM_HEAD=$upstream"
    Log "MERGE_BASES=$($bases -join ',')"
    [ordered]@{ baseline=$baseline; upstream=$upstream; bases=$bases; worktree=$work; branch=$integration } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $run 'merge.json') -Encoding utf8
    Set-Location -LiteralPath $work
    Log "> git merge --no-commit --no-ff --no-edit --no-autostash $upstream"
    & git.exe -c rerere.enabled=false -c merge.conflictStyle=diff3 merge --no-commit --no-ff --no-edit --no-autostash $upstream 2>&1 | ForEach-Object { $_.ToString() } | Tee-Object -FilePath (Join-Path $run 'merge.log') | Out-Host
    $mergeCode = $LASTEXITCODE
    Log "Merge exit code: $mergeCode"
    $null = Git @('status','--short','--branch','--untracked-files=all')
    $unmerged = @(Git @('ls-files','-u'))
    $unmerged | Set-Content -LiteralPath (Join-Path $run 'unmerged.txt') -Encoding utf8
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
    if ((Git @('rev-parse','HEAD')) -ne $baseline) { throw 'Integration HEAD moved unexpectedly' }
    if ((Git @('rev-parse','refs/heads/main')) -ne $main) { throw 'main moved unexpectedly' }
    if ($mergeCode -eq 1 -and $unmerged.Count) { Log 'MERGE=CONFLICTS'; $rc = 2 }
    elseif ($mergeCode -eq 0 -and -not $unmerged.Count) { Log 'MERGE=NO_CONFLICTS'; $rc = 0 }
    else { throw 'Unexpected merge result; inspect report' }
} catch { Log "ERROR: $_" }
finally {
    Set-Location -LiteralPath $Repo
    Log "Finished: $((Get-Date).ToString('o'))"
    Log "Elapsed seconds: $(((Get-Date) - $started).TotalSeconds)"
    Log "Exit code: $rc"
    try {
        [IO.Compression.ZipFile]::CreateFromDirectory($run, "$run.zip")
        Write-Host "RESULT_ZIP=$run.zip"
    } catch { Log "Archive failed: $_"; Write-Host "RESULT_DIR=$run"; $rc = 1 }
}
exit $rc
