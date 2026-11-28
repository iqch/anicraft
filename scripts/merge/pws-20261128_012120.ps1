#requires -Version 7.0
[CmdletBinding()]
param([string]$Repo)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
if (-not $Repo) {
    $near = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
    if ((Test-Path -LiteralPath (Join-Path $PSScriptRoot 'run-stage.ps1')) -and (Test-Path -LiteralPath (Join-Path $near 'Cargo.toml'))) { $Repo = $near }
    else { $Repo = 'C:\Users\papoi\Documents\GitHub\anicraft' }
}
$runner = Join-Path $Repo 'scripts/merge/run-stage.ps1'
if (-not (Test-Path -LiteralPath $runner -PathType Leaf)) { throw "Missing $runner. Extract AC-MERGE-R02 to AniCraft first." }
& $runner -Mode Baseline -Repo $Repo
exit $LASTEXITCODE
