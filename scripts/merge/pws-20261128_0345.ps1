#requires -Version 7.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Repo = 'C:\Users\papoi\Documents\GitHub\anicraft'
Set-Location -LiteralPath $Repo
$branch = 'baseline/anicraft-20261128_020904_753'
$head = 'cacf496d6ee5903b2f07034c37bf405d6484dba8'
$lock = 'C64DDE57C265F1F69EEACCF42C02240C84C4C64B3EDF5EFF5207A004D37ED46A'
$paths = @(
    'crates/engine/src/cmds_layer.rs'
    'crates/engine/src/cmds_layer_tests.rs'
    'crates/engine/src/cmds_plugin.rs'
    'crates/engine/src/cmds_references.rs'
    'crates/engine/src/export_frames.rs'
    'crates/engine/src/plugin_tests.rs'
    'crates/engine/src/publish.rs'
    'crates/engine/src/render_service.rs'
    'crates/render/src/lib.rs'
    'crates/render/src/motion_blur.rs'
    'docs/composecraft-parallel-rendering.md'
    'docs/guide/reference/commands.md'
    'docs/guide/reference/shortcuts.md'
    'src/composecraft_fx.rs'
    'src/dock.rs'
    'src/dock_ui.rs'
    'src/fx_panel.rs'
    'src/layer_props.rs'
    'src/library.rs'
    'src/movie_explorer.rs'
    'src/publish_panel.rs'
    'src/python.rs'
    'src/reference_scene_view.rs'
    'src/remote.rs'
    'src/sequence_editor.rs'
    'src/timeline.rs'
)
$expected = '2324B8F21DCB6EF14E450FCFA10568C0A8EDDFA2FB016D9924219788EE3E2603'
$scripts = @('scripts/merge/pws-20261128_021053.ps1','scripts/merge/pws-20261128_023222.ps1','scripts/merge/pws-20261128_023722.ps1','scripts/merge/pws-20261128_025742.ps1','scripts/merge/pws-20261128_033413.ps1','scripts/merge/pws-20261128_0345.ps1')
$stamp = Get-Date -Format 'yyyyMMdd_HHmmss_fff'
$run = Join-Path $Repo "scripts/merge/logs/result-R11-$stamp-$PID"
New-Item -ItemType Directory -Path $run -Force | Out-Null
$log = Join-Path $run 'console.log'
$started = Get-Date
$rc = 1
function Log([string]$Text) { $Text | Tee-Object -FilePath $log -Append | Out-Host }
function Git([string[]]$ArgsList) {
    $out = @(& git.exe --no-pager -c core.quotepath=false @ArgsList)
    if ($LASTEXITCODE -ne 0) { throw "Git failed: $($ArgsList -join ' ')" }
    $out
}
function Verify {
    if ((Resolve-Path -LiteralPath (Git @('rev-parse','--show-toplevel'))).Path -ne (Get-Location).Path) { throw 'Wrong repository root' }
    if ((Git @('rev-parse','HEAD')) -ne $head -or (Git @('branch','--show-current')) -ne $branch) { throw 'Unexpected HEAD or branch' }
    foreach ($marker in @('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')) {
        if (Test-Path -LiteralPath (Git @('rev-parse','--git-path',$marker))) { throw "Active Git operation: $marker" }
    }
    if ((Get-FileHash -LiteralPath 'Cargo.lock').Hash -ne $lock) { throw 'Cargo.lock changed' }
    $rows = foreach ($p in $paths) {
        $s = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $p).Path).Replace("`r`n","`n")
        $h = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($s)))
        "${p}:$h"
    }
    $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes(($rows -join "`n"))))
    if ($hash -ne $expected) { throw "Unexpected source contents: $hash" }
    foreach ($line in @(Git @('status','--porcelain=v1','--untracked-files=all'))) {
        $p = $line.Substring(3)
        if ($line.StartsWith(' M ') -and ($p -eq 'Cargo.lock' -or $paths -ccontains $p)) { continue }
        if ($line.StartsWith('?? ') -and $scripts -ccontains $p) { continue }
        throw "Unexpected working tree change: $line"
    }
}
function TestGroup([string]$Stage,[string]$Filter) {
    $argsList = @('test','-p','anicraft-engine','-p','anicraft-render','--lib','--locked','--jobs','8','--no-fail-fast',$Filter)
    $stageLog = Join-Path $run "$Stage.log"
    Log "> cargo $($argsList -join ' ')"
    & cargo.exe @argsList 2>&1 | ForEach-Object { $_.ToString() } | Tee-Object -FilePath $stageLog | Out-Host
    $code = $LASTEXITCODE
    Log "$Stage exit code: $code"
    if ($code -ne 0) { return $false }
    if (-not (Select-String -LiteralPath $stageLog -Pattern 'test result: ok\. [1-9][0-9]* passed;' -Quiet)) {
        Log "ERROR: no passing tests for $Filter"
        return $false
    }
    return $true
}
try {
    Log "Repo: $Repo"
    Log "Started: $($started.ToString('o'))"
    Verify
    $env:CARGO_TERM_COLOR = 'never'
    $ok = $true
    foreach ($filter in @('cmds_layer::tests::','cmds_references::tests::','plugin_tests::')) {
        $stage = @{ 'cmds_layer::tests::' = '01-layer'; 'cmds_references::tests::' = '02-references'; 'plugin_tests::' = '03-plugins' }[$filter]
        if (-not (TestGroup $stage $filter)) { $ok = $false }
        Verify
    }
    if (@(Get-ChildItem -LiteralPath $run -Filter '0*.log' | Select-String -CaseSensitive -Pattern '^\s*warning(?:\[[^\]]+\])?:').Count) { throw 'Compiler warnings found' }
    if (-not $ok) { throw 'One or more targeted groups failed' }
    Log 'R11_TARGETED_CHECKS=PASSED'
    $rc = 0
} catch { Log "ERROR: $_" }
finally {
    try {
        Copy-Item -LiteralPath 'Cargo.lock' -Destination $run
        Git @('status','--short','--branch','--untracked-files=all') | ForEach-Object { Log $_ }
    } catch { Log "Report error: $_"; $rc = 1 }
    Log "Finished: $((Get-Date).ToString('o'))"
    Log "Elapsed seconds: $(((Get-Date) - $started).TotalSeconds)"
    Log "Exit code: $rc"
    try {
        [IO.Compression.ZipFile]::CreateFromDirectory($run, "$run.zip")
        Write-Host "RESULT_ZIP=$run.zip"
    } catch { Log "Archive failed: $_"; Write-Host "RESULT_DIR=$run"; $rc = 1 }
}
exit $rc
