#requires -Version 7.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Repo = 'C:\Users\papoi\Documents\GitHub\anicraft'
Set-Location -LiteralPath $Repo

$stamp = Get-Date -Format 'yyyyMMdd_HHmmss_fff'
$run = Join-Path $Repo "scripts/merge/logs/result-Checkpoint-$stamp-$PID"
New-Item -ItemType Directory -Path $run -Force | Out-Null
$log = Join-Path $run 'console.log'
$rc = 1
$env:GIT_OPTIONAL_LOCKS = '0'

function Log([string]$Message) {
    $Message | Tee-Object -FilePath $log -Append | Out-Host
}
function Git([string[]]$Arguments) {
    Log "> git $($Arguments -join ' ')"
    $output = @(& git.exe --no-pager -c core.quotepath=false @Arguments 2>&1)
    $code = $LASTEXITCODE
    foreach ($line in $output) { Log $line.ToString() }
    Log "[Exit $code]"
    if ($code -ne 0) { throw "Git failed: $code" }
    $output | Where-Object { $_ -isnot [System.Management.Automation.ErrorRecord] } | ForEach-Object { $_.ToString() }
}

try {
    Log "Repo: $Repo"
    Log "Started: $((Get-Date).ToString('o'))"
    $root = (Resolve-Path -LiteralPath (Git @('rev-parse','--show-toplevel'))).Path
    if ($root -ne (Get-Location).Path) { throw 'Wrong repository root' }
    $head = Git @('rev-parse','HEAD')
    if ($head -ne '59bd19e4dc3361e3b78f953ee8edcbce73ca2499') { throw 'HEAD differs from Inspect' }
    if ((Git @('branch','--show-current')) -ne 'main') { throw 'Expected main' }
    foreach ($marker in @('MERGE_HEAD','CHERRY_PICK_HEAD','REVERT_HEAD','rebase-merge','rebase-apply','sequencer')) {
        if (Test-Path -LiteralPath (Git @('rev-parse','--git-path',$marker))) { throw "Active Git operation: $marker" }
    }
    $own = 'scripts/merge/pws-20261128_020306.ps1'
    [string[]]$status = @(Git @('status','--porcelain=v1','--untracked-files=all'))
    [string[]]$checked = @($status | Where-Object { $_ -cne "?? $own" })
    [Array]::Sort($checked, [StringComparer]::Ordinal)
    $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes(($checked -join "`n"))))
    if ($hash -ne 'CAE740C3BE8870FA8932C90E6ED729148F35C747C289C44EFF451A564A2EA198') { throw 'Changed file list differs from Inspect; no commit made' }
    if ($status -ccontains "?? $own") {
        if ((Get-FileHash -LiteralPath $own).Hash -ne (Get-FileHash -LiteralPath $PSCommandPath).Hash) { throw 'Installed script differs from running script' }
    }
    if (-not (Test-Path -LiteralPath 'scripts/build/build.cmd' -PathType Leaf)) { throw 'Missing build.cmd' }
    Log "build.cmd SHA256: $((Get-FileHash -LiteralPath 'scripts/build/build.cmd').Hash)"
    $manifest = Join-Path $Repo 'crates/render/Cargo.toml'
    $old = 'boa_engine = { version = "0.21", default-features = false }'
    $new = 'boa_engine = { version = "0.22", default-features = false }'
    $text = [IO.File]::ReadAllText($manifest)
    if ([regex]::Matches($text, '(?m)^' + [regex]::Escape($old) + '\r?$').Count -ne 1) { throw 'Unexpected Boa declaration' }
    $branch = "baseline/anicraft-$stamp"
    $null = Git @('switch','-c',$branch)
    $null = Git @('add','-u')
    $newFiles = @($status | Where-Object { $_.StartsWith('?? ') } | ForEach-Object { $_.Substring(3) })
    if ($newFiles.Count) { $null = Git (@('add','--') + $newFiles) }
    $null = Git @('add','-f','--','scripts/build/build.cmd')
    $null = Git @('diff','--cached','--stat')
    $null = Git @('commit','-m','checkpoint: preserve AniCraft fork before upstream integration')
    $snapshot = Git @('rev-parse','HEAD')
    Log "SNAPSHOT=$snapshot"
    if (@(Git @('status','--porcelain=v1','--untracked-files=all')).Count) { throw 'Tree not clean after snapshot' }
    if ([IO.File]::ReadAllText($manifest) -cne $text) { throw 'Manifest changed during checkpoint' }
    $bytes = [IO.File]::ReadAllBytes($manifest)
    $bom = $bytes.Length -ge 3 -and $bytes[0] -eq 239 -and $bytes[1] -eq 187 -and $bytes[2] -eq 191
    [IO.File]::WriteAllText($manifest, [regex]::Replace($text, '(?m)^' + [regex]::Escape($old) + '(?=\r?$)', $new), [Text.UTF8Encoding]::new($bom))
    $null = Git @('diff','--','crates/render/Cargo.toml')
    $null = Git @('add','--','crates/render/Cargo.toml')
    $null = Git @('commit','-m','build: align Boa with ICU 2.3')
    $null = Git @('status','--short','--branch')
    if (@(Git @('status','--porcelain=v1','--untracked-files=all')).Count) { throw 'Tree not clean after Boa commit' }
    Log "BASELINE_BRANCH=$branch"
    Log "BASELINE_HEAD=$(Git @('rev-parse','HEAD'))"
    Log "MAIN_HEAD=$(Git @('rev-parse','refs/heads/main'))"
    $rc = 0
} catch {
    Log "ERROR: $_"
} finally {
    Log "Finished: $((Get-Date).ToString('o'))"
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
