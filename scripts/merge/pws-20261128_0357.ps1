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
    'src/app.rs'
    'src/composecraft_fx.rs'
    'src/dock.rs'
    'src/dock_ui.rs'
    'src/freeze_diag.rs'
    'src/fx_panel.rs'
    'src/fx_spline.rs'
    'src/gpu_fx.rs'
    'src/layer_props.rs'
    'src/library.rs'
    'src/main.rs'
    'src/movie_explorer.rs'
    'src/panels.rs'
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
$expected = 'AE0EF888304C229EBC6C27AF2135BF0F6F33BEA526731F0C2A13105A395FA95E'
$scripts = @('scripts/merge/pws-20261128_021053.ps1','scripts/merge/pws-20261128_023222.ps1','scripts/merge/pws-20261128_023722.ps1','scripts/merge/pws-20261128_025742.ps1','scripts/merge/pws-20261128_033413.ps1','scripts/merge/pws-20261128_0345.ps1','scripts/merge/pws-20261128_0357.ps1')
$stamp = Get-Date -Format 'yyyyMMdd_HHmmss_fff'
$run = Join-Path $Repo "scripts/merge/logs/result-R12-$stamp-$PID"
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
function TestOne([string]$Stage,[string]$Filter) {
    $argsList = @('test','-p','anicraft','--bin','anicraft','--features','python','--locked','--jobs','8',$Filter,'--','--exact')
    $stageLog = Join-Path $run "$Stage.log"
    Log "> cargo $($argsList -join ' ')"
    & cargo.exe @argsList 2>&1 | ForEach-Object { $_.ToString() } | Tee-Object -FilePath $stageLog | Out-Host
    $code = $LASTEXITCODE
    Log "$Stage exit code: $code"
    if ($code -ne 0) { return $false }
    if (-not (Select-String -LiteralPath $stageLog -Pattern 'test result: ok\. 1 passed; 0 failed;' -Quiet)) {
        Log "ERROR: exact test did not pass: $Filter"
        return $false
    }
    return $true
}
try {
    Log "Repo: $Repo"
    Log "Started: $($started.ToString('o'))"
    Verify
    if (-not $env:ANICRAFT_PYTHON_HOME) { $env:ANICRAFT_PYTHON_HOME = 'C:\Python\3.14.6' }
    $env:PYO3_PYTHON = Join-Path $env:ANICRAFT_PYTHON_HOME 'python.exe'
    if (-not (Test-Path -LiteralPath $env:PYO3_PYTHON -PathType Leaf)) { throw 'Python executable missing' }
    if (-not (Test-Path -LiteralPath (Join-Path $env:ANICRAFT_PYTHON_HOME 'python314.dll') -PathType Leaf)) { throw 'Python DLL missing' }
    $env:PATH = "$env:ANICRAFT_PYTHON_HOME;$env:PATH"
    $env:CARGO_TERM_COLOR = 'never'
    $tests = [ordered]@{
        '01-strings' = 'i18n::tests::every_interface_string_goes_through_tr'
        '02-catalog' = 'i18n::tests::every_key_is_a_valid_catalog_source'
        '03-timeline' = 'timeline::tests::the_header_fits_at_the_default_window_size'
        '04-narrow' = 'dock_narrow_tests::every_panel_fits_the_narrowest_dock'
        '05-pseudo' = 'i18n::tests::every_control_can_be_used_in_the_pseudo_locale'
    }
    $ok = $true
    foreach ($test in $tests.GetEnumerator()) {
        if (-not (TestOne $test.Key $test.Value)) { $ok = $false }
        Verify
    }
    if (@(Get-ChildItem -LiteralPath $run -Filter '0*.log' | Select-String -CaseSensitive -Pattern '^\s*warning(?:\[[^\]]+\])?:').Count) { throw 'Compiler warnings found' }
    if (-not $ok) { throw 'One or more targeted GUI tests failed' }
    Log 'R12_TARGETED_CHECKS=PASSED'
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
