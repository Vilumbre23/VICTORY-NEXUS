#requires -Version 5.1
[CmdletBinding()]
param(
    [switch]$FullTests,
    [ValidateRange(1,12)][int]$Jobs = 4
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$root = Split-Path $repo -Parent
$lock = [IO.File]::Open((Join-Path $root 'nexus-r3-operation.lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
$old = @{}
$names = @('CARGO_TARGET_DIR','CARGO_BUILD_JOBS','RUSTFLAGS','CARGO_PROFILE_RELEASE_LTO','CARGO_PROFILE_RELEASE_CODEGEN_UNITS','TEMP','TMP')
try {
    if (Get-Process -Name 'vodka*','larp*','game_scarlett_master','cargo','rustc' -ErrorAction SilentlyContinue) {
        throw 'Close game and build processes first.'
    }
    $revision = (& git -C $repo rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0 -or $revision -notmatch '^[a-f0-9]{40}$') { throw 'Cannot identify checkout.' }
    $status = & git -C $repo status --porcelain
    if ($LASTEXITCODE -ne 0 -or $status) { throw 'Checkout is not clean or git status failed.' }
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
    $logs = Join-Path $root ('logs\validation-' + $revision.Substring(0,12) + '-' + $stamp)
    New-Item -ItemType Directory -Path $logs -Force | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $root 'temp') -Force | Out-Null
    # Inherited gameplay overrides must not change the regression environment.
    $overrides = @(Get-ChildItem Env: | Where-Object { $_.Name -like 'LARP_*' -or $_.Name -like 'REVIVED_*' })
    foreach ($name in $names) { $old[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }
    foreach ($entry in $overrides) {
        $old[$entry.Name] = $entry.Value
        Remove-Item -LiteralPath ('Env:' + $entry.Name)
    }
    $env:CARGO_TARGET_DIR = Join-Path $root 'build'
    $env:CARGO_BUILD_JOBS = [string]$Jobs
    $env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
    $env:CARGO_PROFILE_RELEASE_LTO = 'fat'
    $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
    $env:TEMP = Join-Path $root 'temp'
    $env:TMP = $env:TEMP
    function Run-Step([string]$Name, [string]$Program, [string[]]$Arguments) {
        $ErrorActionPreference = 'Continue'
        $global:LASTEXITCODE = $null
        # Cargo writes ordinary progress to stderr. Normalize PowerShell 5.1
        # error records to text while keeping the native exit code authoritative.
        & $Program @Arguments 2>&1 | ForEach-Object { $_.ToString() } | Tee-Object -FilePath (Join-Path $logs ($Name + '.log'))
        if ($null -eq $global:LASTEXITCODE -or $global:LASTEXITCODE -ne 0) {
            throw "$Name failed ($global:LASTEXITCODE); logs: $logs"
        }
    }
    Push-Location -LiteralPath $repo
    try {
        foreach ($file in @('scripts/nexus-r4.ps1','scripts/nexus-revived-profile.ps1','scripts/build-release.ps1','scripts/nexus-r4-validate.ps1')) {
            $tokens = $null
            $errors = $null
            [void][System.Management.Automation.Language.Parser]::ParseFile((Resolve-Path $file).Path, [ref]$tokens, [ref]$errors)
            if ($errors.Count) {
                $errors | Out-String | Set-Content -LiteralPath (Join-Path $logs 'syntax-error.log')
                throw "PowerShell syntax errors in $file"
            }
        }
        Run-Step 'rustc' 'rustc' @('--version')
        Run-Step 'cargo' 'cargo' @('--version')
        # Type-check both test targets before the expensive Release link.
        Run-Step 'test-check' 'cargo' @('check','--release','--locked','-p','larp-gpu','-p','larp-hle','--tests','--target','x86_64-pc-windows-msvc')
        $common = @('test','--release','--locked','--target','x86_64-pc-windows-msvc','--lib')
        foreach ($package in @('larp-gpu','larp-hle')) {
            $argsForTest = $common + @('-p',$package)
            if (!$FullTests) { $argsForTest += 'nexus_' }
            $argsForTest += @('--','--test-threads=1')
            Run-Step $package 'cargo' $argsForTest
        }
        Run-Step 'app-check' 'cargo' @('check','--release','--locked','-p','larp','--target','x86_64-pc-windows-msvc')
        "PASS $revision" | Set-Content -LiteralPath (Join-Path $logs 'result.txt')
        Write-Host "Validation passed: $logs" -ForegroundColor Green
    } finally {
        Pop-Location
    }
} catch {
    if ($logs -and (Test-Path -LiteralPath $logs)) {
        "FAIL: $_" | Set-Content -LiteralPath (Join-Path $logs 'result.txt')
    }
    throw
} finally {
    foreach ($name in $old.Keys) {
        if ($null -eq $old[$name]) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
        else { [Environment]::SetEnvironmentVariable($name, $old[$name], 'Process') }
    }
    $lock.Dispose()
}
