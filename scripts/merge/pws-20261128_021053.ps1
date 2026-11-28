#requires -Version 7.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Repo = 'C:\Users\papoi\Documents\GitHub\anicraft'
Set-Location -LiteralPath $Repo

$branch = 'baseline/anicraft-20261128_020904_753'
$head = 'cacf496d6ee5903b2f07034c37bf405d6484dba8'
$own = 'scripts/merge/pws-20261128_021053.ps1'
$stamp = Get-Date -Format 'yyyyMMdd_HHmmss_fff'
$run = Join-Path $Repo "scripts/merge/logs/result-Baseline-$stamp-$PID"
New-Item -ItemType Directory -Path $run -Force | Out-Null
$log = Join-Path $run 'console.log'
$rc = 1
$verified = $false
$started = Get-Date

function Log([string]$Message) {
    $Message | Tee-Object -FilePath $log -Append | Out-Host
}
function Git([string[]]$Arguments) {
    Log "> git $($Arguments -join ' ')"
    $lines = @(& git.exe --no-pager @Arguments)
    $code = $LASTEXITCODE
    foreach ($line in $lines) { Log $line }
    if ($code -ne 0) { throw "Git failed ($code)" }
    $lines
}
function CheckTree([switch]$AllowLock) {
    if ((Git @('rev-parse','HEAD')) -ne $head) { throw 'Unexpected HEAD' }
    if ((Git @('branch','--show-current')) -ne $branch) { throw 'Unexpected branch' }
    foreach ($line in @(Git @('status','--porcelain=v1','--untracked-files=all'))) {
        if ($AllowLock -and $line -ceq ' M Cargo.lock') { continue }
        if ($line -ceq "?? $own") {
            if ((Get-FileHash -LiteralPath $own).Hash -eq (Get-FileHash -LiteralPath $PSCommandPath).Hash) { continue }
        }
        throw "Unexpected working tree change: $line"
    }
}
function Run([string]$Name, [string]$Exe, [string[]]$Arguments) {
    $stageLog = Join-Path $run "$Name.log"
    Log "> $Exe $($Arguments -join ' ')"
    & $Exe @Arguments 2>&1 | ForEach-Object { $_.ToString() } |
        Tee-Object -FilePath $stageLog | Out-Host
    $code = $LASTEXITCODE
    Log "$Name exit code: $code"
    if ($code -ne 0) { throw "$Name failed ($code)" }
}

try {
    Log "Repo: $Repo"
    Log "Started: $($started.ToString('o'))"
    if ((Resolve-Path -LiteralPath (Git @('rev-parse','--show-toplevel'))).Path -ne (Get-Location).Path) { throw 'Wrong repository root' }
    foreach ($marker in @('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')) {
        if (Test-Path -LiteralPath (Git @('rev-parse','--git-path',$marker))) { throw "Active Git operation: $marker" }
    }
    CheckTree
    $null = Git @('ls-files','--error-unmatch','scripts/build/build.cmd','Cargo.lock')
    $verified = $true
    if (-not $env:ANICRAFT_PYTHON_HOME) { $env:ANICRAFT_PYTHON_HOME = 'C:\Python\3.14.6' }
    $env:PYO3_PYTHON = Join-Path $env:ANICRAFT_PYTHON_HOME 'python.exe'
    if (-not (Test-Path -LiteralPath $env:PYO3_PYTHON -PathType Leaf)) { throw 'Python executable missing' }
    $env:CARGO_BUILD_JOBS = '8'
    $env:CARGO_TERM_COLOR = 'never'
    Log "Lock before: $((Get-FileHash -LiteralPath 'Cargo.lock').Hash)"
    Run '01-build' 'cmd.exe' @('/D','/C','scripts\build\build.cmd')
    CheckTree -AllowLock
    $lockHash = (Get-FileHash -LiteralPath 'Cargo.lock').Hash
    Log "Lock after build: $lockHash"
    Run '02-check' 'cargo.exe' @('check','--workspace','--all-targets','--features','python','--locked','--jobs','8')
    Run '03-test' 'cargo.exe' @('test','--workspace','--all-targets','--features','python','--locked','--jobs','8')
    CheckTree -AllowLock
    if ((Get-FileHash -LiteralPath 'Cargo.lock').Hash -ne $lockHash) { throw 'Lockfile changed during locked checks' }
    $warnings = @(Get-ChildItem -LiteralPath $run -Filter '0*.log' | Select-String -CaseSensitive -Pattern '^\s*warning(?:\[[^\]]+\])?:')
    if ($warnings.Count) {
        $warnings | Out-File -LiteralPath (Join-Path $run 'warnings.txt') -Encoding utf8
        throw "Warnings found: $($warnings.Count). Review warnings.txt before merge."
    }
    [ordered]@{ branch=$branch; head=$head; lock_sha256=$lockHash; completed=(Get-Date).ToString('o') } |
        ConvertTo-Json | Set-Content -LiteralPath (Join-Path $run 'baseline.json') -Encoding utf8
    Log 'BASELINE=PASSED'
    $rc = 0
} catch {
    Log "ERROR: $_"
} finally {
    try {
        if ($verified) {
            $null = Git @('status','--short','--branch','--untracked-files=all')
            if (Test-Path -LiteralPath 'Cargo.lock') {
                Copy-Item -LiteralPath 'Cargo.lock' -Destination $run
                Log "Final lock SHA256: $((Get-FileHash -LiteralPath 'Cargo.lock').Hash)"
            }
        }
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
