#requires -Version 7.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Repo = 'C:\Users\papoi\Documents\GitHub\anicraft'
Set-Location -LiteralPath $Repo

$env:GIT_OPTIONAL_LOCKS = '0'
$root = & git -c core.fsmonitor=false rev-parse --show-toplevel
if ($LASTEXITCODE -ne 0 -or (Resolve-Path -LiteralPath $root).Path -ne (Get-Location).Path) {
    throw 'Expected AniCraft repository root.'
}
$stamp = Get-Date -Format 'yyyyMMdd_HHmmss_fff'
$run = Join-Path $Repo "scripts/merge/logs/result-Inspect-$stamp-$PID"
New-Item -ItemType Directory -Path $run -Force | Out-Null
$log = Join-Path $run 'console.log'
$started = Get-Date
$rc = 0

function Log([string]$Message) {
    $Message | Tee-Object -FilePath $log -Append | Out-Host
}
function Inspect([string[]]$Arguments, [switch]$Optional) {
    Log "> git $($Arguments -join ' ')"
    & git --no-pager -c core.fsmonitor=false -c core.quotepath=false @Arguments 2>&1 |
        ForEach-Object { $_.ToString() } | Tee-Object -FilePath $log -Append | Out-Host
    $code = $LASTEXITCODE
    Log "[Exit $code]"
    if ($code -ne 0 -and -not $Optional) { throw "Git inspection failed ($code)" }
}

try {
    Log "Repo: $Repo"
    Log "Started: $($started.ToString('o'))"
    Inspect @('status','--short','--branch','--untracked-files=all')
    Inspect @('log','-1','--format=%H %s')
    Inspect @('branch','-vv')
    Inspect @('diff','--no-ext-diff','--no-textconv','--stat')
    Inspect @('diff','--cached','--no-ext-diff','--no-textconv','--stat')
    Inspect @('ls-files','--error-unmatch','scripts/build/build.cmd') -Optional
    Inspect @('check-ignore','-v','scripts/build/build.cmd') -Optional
    Inspect @('ls-files','--others','--exclude-standard')
    Inspect @('ls-files','-u')
    foreach ($marker in @('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')) {
        $path = & git rev-parse --git-path $marker
        if ($LASTEXITCODE -ne 0) { throw "Cannot inspect $marker" }
        if (Test-Path -LiteralPath $path) { Log "ACTIVE GIT OPERATION: $marker" }
    }
    foreach ($file in @('crates/render/Cargo.toml','scripts/build/build.cmd')) {
        Log "=== $file ==="
        if (Test-Path -LiteralPath $file) {
            Select-String -LiteralPath $file -Pattern 'boa_engine|cargo update|cargo build|cargo clean|CARGO_BUILD_JOBS' |
                ForEach-Object { Log $_.Line }
        } else { Log "Missing: $file" }
    }
    if (Test-Path -LiteralPath 'Cargo.lock') {
        Log "Cargo.lock SHA256: $((Get-FileHash -LiteralPath 'Cargo.lock').Hash)"
    }
    foreach ($tool in @('git','cargo','rustc','pwsh')) {
        if (Get-Command $tool -ErrorAction SilentlyContinue) {
            Log "> $tool --version"
            & $tool --version 2>&1 | ForEach-Object { $_.ToString() } |
                Tee-Object -FilePath $log -Append | Out-Host
            Log "[Exit $LASTEXITCODE]"
        } else { Log "Not available: $tool" }
    }
} catch {
    Log "ERROR: $_"
    $rc = 1
} finally {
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
