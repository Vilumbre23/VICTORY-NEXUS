#requires -Version 5.1
$ErrorActionPreference = 'Stop'
$scriptLocation = Split-Path $PSScriptRoot -Parent
Import-Module (Join-Path $scriptLocation 'nexus-pgo.psm1') -Force
foreach ($name in @('nexus-pgo.psm1','nexus-r4.ps1','build-release.ps1')) {
    $errors = $null; $tokens = $null
    $null = [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $scriptLocation $name), [ref]$tokens, [ref]$errors)
    if ($errors.Count) { throw ($errors | Out-String) }
}
$root = Join-Path ([IO.Path]::GetTempPath()) ('Nexus PGO smoke-' + [Guid]::NewGuid().ToString('N'))
$revision = '1234567890abcdef1234567890abcdef12345678'
$previous = [Environment]::GetEnvironmentVariable('LLVM_PROFILE_FILE', 'Process')
New-Item -ItemType Directory -Path $root | Out-Null
function Expect-PgoFailure([scriptblock]$Run, [string]$Expected) {
    try { & $Run | Out-Null } catch {
        if ($_.Exception.Message -match $Expected) { return }
        throw
    }
    throw "Unexpected PGO success (expected $Expected)"
}
try {
    $train = Initialize-NexusPgo $root $revision Train Prepare
    $src = Join-Path $root 'fixture.rs'
    $exe = Join-Path $root 'collect.exe'
    $optimized = Join-Path $root 'optimized.exe'
    @'
use std::hint::black_box;
#[inline(never)]
fn probe(n: u64) -> u64 { if n % 2 == 0 { n * 2 } else { n + 1 } }
fn main() { let total: u64 = (0..100).map(|x| probe(black_box(x))).sum(); println!("{total}"); }
'@ | Set-Content -LiteralPath $src -Encoding UTF8
    $flags = (Get-NexusPgoFlags Train $train.path).Split([char]31)
    & rustc -O -Clto=fat -Ccodegen-units=1 @flags $src -o $exe
    if ($LASTEXITCODE -ne 0) { throw 'Could not compile instrumented fixture.' }
    $env:LLVM_PROFILE_FILE = $train.prepEnv
    $expected = & $exe
    if ($LASTEXITCODE -ne 0) { throw 'Non-gameplay fixture failed.' }
    Expect-PgoFailure { Initialize-NexusPgo $root $revision Optimize Prepare } 'No gameplay profile'
    $env:LLVM_PROFILE_FILE = $train.playEnv
    $actual = & $exe
    if ($LASTEXITCODE -ne 0 -or $actual -ne $expected) { throw 'Training fixture failed.' }
    $ready = Initialize-NexusPgo $root $revision Optimize Prepare
    $same = Initialize-NexusPgo $root $revision Optimize Play
    if ($same.hash -ne $ready.hash -or ($same.hash -notmatch '^[0-9a-f]{64}$')) { throw 'Frozen profile was not reused.' }
    $flags = (Get-NexusPgoFlags Optimize $ready.path).Split([char]31)
    & rustc -O -Clto=fat -Ccodegen-units=1 @flags $src -o $optimized
    if ($LASTEXITCODE -ne 0) { throw 'Could not compile optimized fixture.' }
    $actual = & $optimized
    if ($LASTEXITCODE -ne 0 -or $actual -ne $expected) { throw 'PGO changed fixture results.' }
    Expect-PgoFailure { Initialize-NexusPgo $root $revision Train Play } 'sample is frozen'
    $other = '1234567890abcdef1234567890abcdef12345679'
    Expect-PgoFailure { Initialize-NexusPgo $root $other Optimize Play } 'another checkout'
    Add-Content -LiteralPath $ready.path -Value 'damaged'
    Expect-PgoFailure { Initialize-NexusPgo $root $revision Optimize Play } 'identity changed'
    'PGO smoke passed: instrumentation, gameplay-only merge, optimized execution, and tamper refusal.'
} finally {
    if ($null -eq $previous) { Remove-Item Env:LLVM_PROFILE_FILE -ErrorAction SilentlyContinue } else { $env:LLVM_PROFILE_FILE = $previous }
    Remove-Item -LiteralPath $root -Recurse -Force
}
