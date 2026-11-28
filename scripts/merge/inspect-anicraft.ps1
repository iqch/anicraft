#requires -Version 7.0
param([Parameter(Mandatory)][string]$Repo)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
Set-Location -LiteralPath $Repo
function InspectGit {
    param([string[]]$GitArgs, [switch]$Optional)
    Write-Host "`n> git $($GitArgs -join ' ')"
    & git @GitArgs 2>&1 | ForEach-Object { $_.ToString() } | Out-Host
    $rc = $LASTEXITCODE
    Write-Host "[Exit $rc]"
    if ($rc -ne 0 -and -not $Optional) { throw 'Git inspection failed' }
}
InspectGit @('rev-parse','--show-toplevel')
InspectGit @('status','--short','--branch','--untracked-files=all')
InspectGit @('log','-1','--format=%H %s')
InspectGit @('branch','-vv')
InspectGit @('diff','--stat')
InspectGit @('diff','--cached','--stat')
InspectGit @('ls-files','--error-unmatch','scripts/build/build.cmd') -Optional
InspectGit @('check-ignore','-v','scripts/build/build.cmd') -Optional
InspectGit @('ls-files','--others','--exclude-standard')
InspectGit @('ls-files','-u')
foreach ($marker in @('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')) {
    $p = & git rev-parse --git-path $marker
    if ($LASTEXITCODE -ne 0) { throw "Cannot inspect $marker" }
    if (Test-Path -LiteralPath $p) { Write-Host "ACTIVE GIT OPERATION: $marker" }
}
Write-Host "`n=== Manifest: Boa ==="
Select-String -LiteralPath 'crates/render/Cargo.toml' -Pattern 'boa_engine' | ForEach-Object { $_.Line }
Write-Host "`n=== Build commands ==="
if (Test-Path -LiteralPath 'scripts/build/build.cmd') {
    Select-String -LiteralPath 'scripts/build/build.cmd' -Pattern 'cargo update|cargo build|cargo clean|CARGO_BUILD_JOBS' | ForEach-Object { $_.Line }
} else { Write-Host 'Missing scripts/build/build.cmd' }
if (Test-Path -LiteralPath 'Cargo.lock') { Get-FileHash -LiteralPath 'Cargo.lock' -Algorithm SHA256 | Format-List | Out-Host }
Write-Host "`n=== Toolchain ==="
foreach ($tool in @('git','cargo','rustc','pwsh')) {
    if (Get-Command $tool -ErrorAction SilentlyContinue) {
        & $tool --version 2>&1 | Out-Host
        Write-Host "[Exit $LASTEXITCODE]"
    } else { Write-Host "Not available: $tool" }
}
Write-Host 'Inspection complete; no Git changes were made.'
exit 0
