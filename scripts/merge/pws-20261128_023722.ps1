#requires -Version 7.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Repo = 'C:\Users\papoi\Documents\GitHub\anicraft'
Set-Location -LiteralPath $Repo

$branch = 'baseline/anicraft-20261128_020904_753'
$head = 'cacf496d6ee5903b2f07034c37bf405d6484dba8'
$lockHash = 'C64DDE57C265F1F69EEACCF42C02240C84C4C64B3EDF5EFF5207A004D37ED46A'
$expected = @{
    'crates/engine/src/publish.rs' = 'E71670F662BDB6F1B788FBC210403E605A052C8CA6FB7D7B6130830C74B597A9'
    'crates/engine/src/export_frames.rs' = '4365917DB1E920C87FD0BD13EB8B1020BA3B5DB8CC8C03C98026D9905AECDD70'
    'crates/engine/src/render_service.rs' = 'C3CD13FBA34AC1382BF2B8E2EC9C974F11A2FFC364CFB7ACB851B3E5F8378D04'
    'src/publish_panel.rs' = '80B9F1F1E6C36FBB132901DFC61362E37FC16EFC9FF8A1F38AA4FED13A887C67'
    'src/library.rs' = '6B586824ED7258C5A630F279B2B0F64F5C71018136C3E119C9306890B38F797A'
    'src/sequence_editor.rs' = '8FE3AA49F4149DAA17CC967DB66CDEA429BED4D81B5833C27FC9DCB1DAB2EF19'
    'crates/render/src/motion_blur.rs' = 'DD2DB9B3A1CD516DA3B1454FC3FD86136042E2F4FAF5804A20AE3A73BE1FD229'
    'src/reference_scene_view.rs' = '7713B4C821CBE43BC1B8F9269AE5D986B188CCA6C8453D6A54991C2C8B517816'
}
$previous = 'scripts/merge/pws-20261128_021053.ps1'
$own = 'scripts/merge/pws-20261128_023722.ps1'
$stamp = Get-Date -Format 'yyyyMMdd_HHmmss_fff'
$run = Join-Path $Repo "scripts/merge/logs/result-Verify-$stamp-$PID"
New-Item -ItemType Directory -Path $run -Force | Out-Null
$log = Join-Path $run 'console.log'
$started = Get-Date
$rc = 1

function Log([string]$Message) {
    $Message | Tee-Object -FilePath $log -Append | Out-Host
}
function Git([string[]]$Arguments) {
    $lines = @(& git.exe --no-pager -c core.quotepath=false @Arguments)
    $code = $LASTEXITCODE
    Log "> git $($Arguments -join ' ') [Exit $code]"
    foreach ($line in $lines) { Log $line }
    if ($code -ne 0) { throw "Git failed ($code)" }
    $lines
}
function TextHash([string]$Path) {
    $text = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $Path).Path).Replace("`r`n", "`n")
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($text)))
}
function Verify {
    if ((Git @('rev-parse','HEAD')) -ne $head) { throw 'Unexpected HEAD' }
    if ((Git @('branch','--show-current')) -ne $branch) { throw 'Unexpected branch' }
    foreach ($marker in @('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')) {
        if (Test-Path -LiteralPath (Git @('rev-parse','--git-path',$marker))) { throw "Active Git operation: $marker" }
    }
    if ((Get-FileHash -LiteralPath 'Cargo.lock').Hash -ne $lockHash) { throw 'Cargo.lock differs from successful release build' }
    foreach ($path in $expected.Keys) {
        if ((TextHash $path) -ne $expected[$path]) { throw "Missing or modified R07/R08 file: $path" }
    }
    foreach ($line in @(Git @('status','--porcelain=v1','--untracked-files=all'))) {
        if ($line -ceq ' M Cargo.lock') { continue }
        if ($line.StartsWith(' M ') -and $expected.ContainsKey($line.Substring(3))) { continue }
        if ($line -ceq "?? $previous" -and (TextHash $previous) -eq 'A5D0639F69D426180916260F4633FD3D0B141C9806B15F7D561E85BFDFE54CE5') { continue }
        if ($line -ceq '?? scripts/merge/pws-20261128_023222.ps1' -and (TextHash 'scripts/merge/pws-20261128_023222.ps1') -eq 'C2A02FE56B9C61F883B3067DF0BE85B31D85ACE5E3770D36C22C5CC035F54747') { continue }
        if ($line -ceq "?? $own" -and (TextHash $own) -eq (TextHash $PSCommandPath)) { continue }
        throw "Unexpected working tree change: $line"
    }
}
function Run([string]$Name, [string[]]$Arguments) {
    Log "> cargo $($Arguments -join ' ')"
    & cargo.exe @Arguments 2>&1 | ForEach-Object { $_.ToString() } |
        Tee-Object -FilePath (Join-Path $run "$Name.log") | Out-Host
    $code = $LASTEXITCODE
    Log "$Name exit code: $code"
    if ($code -ne 0) { throw "$Name failed ($code)" }
}

try {
    Log "Repo: $Repo"
    Log "Started: $($started.ToString('o'))"
    if ((Resolve-Path -LiteralPath (Git @('rev-parse','--show-toplevel'))).Path -ne (Get-Location).Path) { throw 'Wrong repository root' }
    Verify
    if (-not $env:ANICRAFT_PYTHON_HOME) { $env:ANICRAFT_PYTHON_HOME = 'C:\Python\3.14.6' }
    $env:PYO3_PYTHON = Join-Path $env:ANICRAFT_PYTHON_HOME 'python.exe'
    if (-not (Test-Path -LiteralPath $env:PYO3_PYTHON -PathType Leaf)) { throw 'Python executable missing' }
    if (-not (Test-Path -LiteralPath (Join-Path $env:ANICRAFT_PYTHON_HOME 'python314.dll') -PathType Leaf)) { throw 'Python DLL missing' }
    $env:PATH = "$env:ANICRAFT_PYTHON_HOME;$env:PATH"
    $env:CARGO_BUILD_JOBS = '8'
    $env:CARGO_TERM_COLOR = 'never'
    Log "Verified lock SHA256: $lockHash"
    Run '02-check' @('check','--workspace','--all-targets','--features','python','--locked','--jobs','8')
    Verify
    Run '03-test' @('test','--workspace','--all-targets','--features','python','--locked','--jobs','8')
    Verify
    $warnings = @(Get-ChildItem -LiteralPath $run -Filter '0*.log' | Select-String -CaseSensitive -Pattern '^\s*warning(?:\[[^\]]+\])?:')
    if ($warnings.Count) {
        $warnings | Out-File -LiteralPath (Join-Path $run 'warnings.txt') -Encoding utf8
        throw "Warnings found: $($warnings.Count)"
    }
    Log 'CHECKS=PASSED'
    $rc = 0
} catch {
    Log "ERROR: $_"
} finally {
    try {
        if (Test-Path -LiteralPath 'Cargo.lock' -PathType Leaf) { Copy-Item -LiteralPath 'Cargo.lock' -Destination $run }
        $null = Git @('status','--short','--branch','--untracked-files=all')
    } catch { Log "Report error: $_"; $rc = 1 }
    $finished = Get-Date
    Log "Finished: $($finished.ToString('o'))"
    Log "Elapsed seconds: $(($finished - $started).TotalSeconds)"
    Log "Exit code: $rc"
    try {
        [IO.Compression.ZipFile]::CreateFromDirectory($run, "$run.zip")
        Write-Host "RESULT_ZIP=$run.zip"
    } catch {
        Log "Archive failed: $_"
        Write-Host "RESULT_DIR=$run"
        $rc = 1
    }
}
exit $rc
