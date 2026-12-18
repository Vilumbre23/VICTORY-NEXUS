#requires -Version 5.1
[CmdletBinding()]
param(
    [switch]$FullTests,
    [switch]$BuildRelease,
    [ValidatePattern('^[a-fA-F0-9]{40}$')][string]$ExpectedRevision,
    [ValidateRange(1,12)][int]$Jobs = 4
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$root = Split-Path $repo -Parent
$lock = [IO.File]::Open((Join-Path $root 'nexus-r3-operation.lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
$old = @{}
$logs = $null
$names = @('CARGO_TARGET_DIR','CARGO_BUILD_JOBS','RUSTFLAGS','CARGO_PROFILE_RELEASE_LTO','CARGO_PROFILE_RELEASE_CODEGEN_UNITS','TEMP','TMP','VODKA_BUILD_ID')
try {
    if (Get-Process -Name 'vodka*','larp*','game_scarlett_master','cargo','rustc' -ErrorAction SilentlyContinue) {
        throw 'Close game and build processes first.'
    }
    $revisionOutput = & git -C $repo rev-parse HEAD
    $revision = ([string]$revisionOutput).Trim()
    if ($LASTEXITCODE -ne 0 -or $revision -notmatch '^[a-f0-9]{40}$') { throw 'Cannot identify checkout.' }
    if ($ExpectedRevision -and $ExpectedRevision -ne $revision) {
        throw "Expected checkout $ExpectedRevision but found $revision. Validation was not run."
    }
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
    function Run-Step([string]$Name, [string]$Program, [string[]]$Arguments, [switch]$RequireTests) {
        $ErrorActionPreference = 'Continue'
        $global:LASTEXITCODE = $null
        # Cargo writes ordinary progress to stderr. Normalize PowerShell 5.1
        # error records to text while keeping the native exit code authoritative.
        $logPath = Join-Path $logs ($Name + '.log')
        & $Program @Arguments 2>&1 | ForEach-Object { $_.ToString() } | Tee-Object -FilePath $logPath
        if ($null -eq $global:LASTEXITCODE -or $global:LASTEXITCODE -ne 0) {
            throw "$Name failed ($global:LASTEXITCODE); logs: $logs"
        }
        if ($RequireTests -and !(Select-String -LiteralPath $logPath -Pattern '^test result: ok\. [1-9][0-9]* passed;' -Quiet)) {
            throw "$Name ran no passing tests; logs: $logs"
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
        # Type-check test targets before the expensive Release links.
        Run-Step 'test-check' 'cargo' @('check','--release','--locked','-p','larp-gpu','-p','larp-hle','-p','larp','--tests','--target','x86_64-pc-windows-msvc')
        $common = @('test','--release','--locked','--target','x86_64-pc-windows-msvc','--lib')
        foreach ($package in @('larp-gpu','larp-hle')) {
            $argsForTest = $common + @('-p',$package)
            if (!$FullTests) { $argsForTest += 'nexus_' }
            $argsForTest += @('--','--test-threads=1')
            Run-Step $package 'cargo' $argsForTest -RequireTests
        }
        if (!$FullTests) {
            # nexus_ alone misses existing Thin priority, pressure and handoff
            # tests. Reuse the already compiled library test binary.
            Run-Step 'thin' 'cargo' ($common + @('-p','larp-gpu','list::thin::','--','--test-threads=1')) -RequireTests
        }
        $appTest = @('test','--release','--locked','--target','x86_64-pc-windows-msvc','-p','larp','--bin','vodka')
        if (!$FullTests) { $appTest += 'subrender::' }
        Run-Step 'app-tests' 'cargo' ($appTest + @('--','--test-threads=1')) -RequireTests

        if ($BuildRelease) {
            $buildId = $revision.Substring(0,12) + '-' + [DateTime]::UtcNow.ToString(
                'yyyyMMddHHmmss', [Globalization.CultureInfo]::InvariantCulture
            )
            $env:VODKA_BUILD_ID = $buildId
            Run-Step 'app-release' 'cargo' @('build','--release','--locked','-p','larp','--bin','vodka','--target','x86_64-pc-windows-msvc')
            $exe = Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc/release/vodka.exe'
            if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Release output missing: $exe" }
            # Use the same marker format as the packager. A pre-existing
            # executable or dev build must not earn a passing Release report.
            $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($exe))
            $ids = @([regex]::Matches($text, 'VODKA-BUILD-ID:([0-9a-f]{12}-[0-9]{14});') |
                ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
            if ($ids.Count -ne 1 -or $ids[0] -cne $buildId) {
                throw "Release build ID does not match $buildId; logs: $logs"
            }
            $hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
            @("Build ID $buildId", "SHA256 $hash $exe") |
                Set-Content -LiteralPath (Join-Path $logs 'release.txt')
        } else {
            Run-Step 'app-check' 'cargo' @('check','--release','--locked','-p','larp','--target','x86_64-pc-windows-msvc')
        }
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
