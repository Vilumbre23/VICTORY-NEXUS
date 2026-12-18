#requires -Version 5.1
$ErrorActionPreference = 'Stop'
$gate = Join-Path (Split-Path $PSScriptRoot -Parent) 'verify-release-gate.ps1'
$errors = $null; $tokens = $null
$null = [System.Management.Automation.Language.Parser]::ParseFile($gate, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors | Out-String) }
$homeDir = Join-Path ([IO.Path]::GetTempPath()) ('NEXUS evidence ' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $homeDir | Out-Null
try {
    $a = Join-Path $homeDir 'A'
    $b = Join-Path $homeDir 'B'
    $out = Join-Path $homeDir 'comparison.json'
    foreach ($p in @($a, $b)) { New-Item -ItemType Directory -Path $p | Out-Null }
    try {
        & $gate -Mode Evidence -VirageBaselineRun $a -VirageCandidateRun $b -EvidenceOut $out -Virage
        throw 'Evidence mode accepted live options.'
    } catch {
        if ($_.Exception.Message -notmatch 'reads existing recordings only') { throw }
    }
    if (Test-Path -LiteralPath $out) { throw 'Invalid live options wrote output.' }
    & $gate -Mode Evidence -VirageBaselineRun $a -VirageCandidateRun $b -EvidenceOut $out
    if ($LASTEXITCODE -ne 2 -or !(Test-Path -LiteralPath $out)) {
        throw "Expected invalid evidence and a report, got exit $LASTEXITCODE."
    }
    $doc = Get-Content -LiteralPath $out -Raw | ConvertFrom-Json
    if ($doc.verdict -ne 'INVALID' -or $doc.payload.headlineDeltas.Count -ne 0) {
        throw 'Incomplete recordings must not produce FPS deltas.'
    }
    if (@(Get-ChildItem -LiteralPath $a -Force).Count -or @(Get-ChildItem -LiteralPath $b -Force).Count) {
        throw 'Evidence mode modified the recordings.'
    }
    try {
        & $gate -Mode Evidence -VirageBaselineRun $a -VirageCandidateRun $b -EvidenceOut $out
        throw 'Evidence mode accepted an existing report.'
    } catch {
        if ($_.Exception.Message -notmatch 'fresh report path') { throw }
    }
} finally {
    Remove-Item -LiteralPath $homeDir -Recurse -Force
}
# The comparator must return 2 for the incomplete fixture above. After the
# assertions and cleanup succeed, keep that expected status from becoming
# the exit status of the smoke test in the GitHub Actions PowerShell wrapper.
$global:LASTEXITCODE = 0
'Offline gate passed: live flags refused and missing evidence fails closed.'
