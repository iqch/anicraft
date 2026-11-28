#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Inspect','Baseline','Prepare')][string]$Mode,
    [Parameter(Mandatory)][string]$Repo
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$repoRoot = (Resolve-Path -LiteralPath $Repo).Path
$logs = Join-Path $PSScriptRoot 'logs'
New-Item -ItemType Directory -Force -Path $logs | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd_HHmmss_fff'
$name = "result-$Mode-$stamp-$PID"
$run = Join-Path $logs $name
New-Item -ItemType Directory -Path $run | Out-Null
$archive = "$run.zip"
$console = Join-Path $run 'console.log'
$started = Get-Date
$rc = 1
$child = (Get-Process -Id $PID).Path
if ($Mode -eq 'Inspect') {
    $argsForChild = @('-NoProfile','-ExecutionPolicy','Bypass','-File',(Join-Path $PSScriptRoot 'inspect-anicraft.ps1'),'-Repo',$repoRoot)
} else {
    $argsForChild = @('-NoProfile','-ExecutionPolicy','Bypass','-File',(Join-Path $PSScriptRoot 'merge-anicraft.ps1'),'-Mode',$Mode,'-Repo',$repoRoot,'-RunDirectory',$run)
}
try {
    @("Mode: $Mode", "Repo: $repoRoot", "Started: $($started.ToString('o'))", "Command: $child $($argsForChild -join ' ')") | Tee-Object -FilePath $console | Out-Host
    & $child @argsForChild 2>&1 | ForEach-Object { $_.ToString() } | Tee-Object -FilePath $console -Append | Out-Host
    $rc = [int]$LASTEXITCODE
} catch {
    $_.ToString() | Tee-Object -FilePath $console -Append | Out-Host
    $rc = 1
} finally {
    $finished = Get-Date
    $status = if ($rc -eq 0) { 'success' } elseif ($Mode -eq 'Prepare' -and $rc -eq 2) { 'merge-conflicts' } else { 'failure' }
    @("Exit code: $rc", "Finished: $($finished.ToString('o'))", "Elapsed seconds: $(($finished - $started).TotalSeconds)") | Tee-Object -FilePath $console -Append | Out-Host
    [ordered]@{ mode=$Mode; repo=$repoRoot; started=$started.ToString('o'); finished=$finished.ToString('o'); elapsed_seconds=($finished-$started).TotalSeconds; exit_code=$rc; status=$status; command=@($child)+$argsForChild } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $run 'result.json') -Encoding utf8
    try {
        [System.IO.Compression.ZipFile]::CreateFromDirectory($run,$archive)
        Write-Host "RESULT_ZIP=$archive"
    } catch {
        Write-Host "Cannot create result archive: $_"
        Write-Host "RESULT_DIR=$run"
        if ($rc -eq 0 -or ($Mode -eq 'Prepare' -and $rc -eq 2)) { $rc = 1 }
    }
}
exit $rc
