#requires -Version 5.1
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$install = Split-Path -Parent $root
$target = Join-Path $root 'target'
$triple = 'x86_64-pc-windows-msvc'
function Invoke-CheckedNative {
    param([string]$Tool,[string[]]$Arguments)
    $global:LASTEXITCODE = $null
    & $Tool @Arguments
    if ($null -eq $LASTEXITCODE -or $LASTEXITCODE -ne 0) { throw "$Tool failed ($LASTEXITCODE)" }
}
function Assert-IdleGame {
    if (Get-Process -Name 'vodka','vodka-launcher','larp-launcher' -ErrorAction SilentlyContinue) {
        throw 'Close the game and launcher before updating.'
    }
}
function Assert-PairMember([string]$Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    $ids = @([regex]::Matches([Text.Encoding]::GetEncoding(28591).GetString($bytes),'VODKA-BUILD-ID:([a-f0-9]{12}-\d{14});') |
        ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
    if ($ids.Count -ne 1 -or $ids[0] -ne $build) { throw "Incorrect build ID in $Path" }
}
Assert-IdleGame
if (Get-Process -Name cargo,rustc -ErrorAction SilentlyContinue) { throw 'Another build active.' }
$availableKiB = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory
if (($availableKiB * 1KB) -lt 14GB) { throw 'Need 14 GiB of available RAM.' }
$names = @('vodka.exe','vodka-launcher.exe')
$original = @{}
foreach ($name in $names) {
    if (!(Test-Path -LiteralPath (Join-Path $install $name) -PathType Leaf)) { throw "Missing $name beside source directory" }
    $original[$name] = (Get-FileHash -LiteralPath (Join-Path $install $name) -Algorithm SHA256).Hash
}
function Assert-Unchanged([string]$Name) {
    Assert-IdleGame
    if ((Get-FileHash -LiteralPath (Join-Path $install $Name) -Algorithm SHA256).Hash -ne $original[$Name]) {
        throw "$Name changed since this build started. Installation stopped."
    }
}
$oldEnv = @{}
foreach ($key in 'VODKA_BUILD_ID','VODKA_SOURCE_COMMIT','CARGO_TARGET_DIR','RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','CARGO_BUILD_JOBS','TEMP','TMP','COREPACK_ENABLE_AUTO_PIN','COREPACK_HOME') {
    $oldEnv[$key] = [Environment]::GetEnvironmentVariable($key)
}
$mutex = New-Object System.Threading.Mutex($false, 'Local\NexusWindowsPairBuild')
if (!$mutex.WaitOne(0)) { $mutex.Dispose(); throw 'Another build active.' }
Push-Location $root
try {
    $rev = git rev-parse HEAD
    if ($LASTEXITCODE -ne 0 -or $rev -notmatch '^[0-9a-f]{40}$') { throw 'Revision unavailable' }
    Invoke-CheckedNative git @('diff','--quiet','HEAD','--')
    $build = $rev.Substring(0,12) + '-' + (Get-Date -Format yyyyMMddHHmmss)
    $env:VODKA_BUILD_ID = $build
    $env:VODKA_SOURCE_COMMIT = $rev
    $env:TEMP = $env:TMP = (New-Item -ItemType Directory -Force -Path (Join-Path $install 'nexus-build-temp')).FullName
    $env:CARGO_BUILD_JOBS = '6'
    $env:CARGO_TARGET_DIR = $target
    $env:CARGO_ENCODED_RUSTFLAGS = $null
    $env:RUSTFLAGS = $null
    Invoke-CheckedNative cargo @('test','--locked','--lib','-p','larp-gpu','-p','larp-hle','--target',$triple,'--','--test-threads=1')
    $env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
    Invoke-CheckedNative cargo @('build','--locked','--release','-p','larp','--target',$triple)
    $env:RUSTFLAGS = $null
    $env:CARGO_TARGET_DIR = Join-Path $target 'launcher'
    Push-Location launcher
    try {
        if (!(Test-Path 'node_modules\.bin\vite.cmd') -or !(Test-Path 'node_modules\.bin\tsc.cmd')) {
            $env:COREPACK_ENABLE_AUTO_PIN = '0'
            $env:COREPACK_HOME = Join-Path $target 'corepack'
            Invoke-CheckedNative corepack.cmd @('pnpm@11.21.0','install','--frozen-lockfile','--store-dir','.pnpm-store')
        }
        Invoke-CheckedNative npm.cmd @('run','test')
        Invoke-CheckedNative npm.cmd @('run','build')
        Set-Location src-tauri
        Invoke-CheckedNative cargo @('test','--locked','--target',$triple,'--bin','larp-launcher','process::tests_evidence::')
        Invoke-CheckedNative cargo @('build','--locked','--release','--target',$triple)
    } finally { Pop-Location }
    $files = @((Join-Path $target "$triple\release\vodka.exe"),(Join-Path $env:CARGO_TARGET_DIR "$triple\release\larp-launcher.exe"))
    foreach ($file in $files) { Assert-PairMember $file }
    Invoke-CheckedNative ($files[0]) @('shader-key')
    if ((git rev-parse HEAD) -ne $rev) { throw 'Revision changed during build' }
    Invoke-CheckedNative git @('diff','--quiet','HEAD','--')
    Assert-IdleGame
    $backup = New-Item -ItemType Directory -Path (Join-Path $install "backup-$build")
    # Verify both complete copies before touching either installed executable.
    $stagedHashes = @{}
    for ($i=0; $i -lt 2; $i++) {
        $stage = Join-Path $backup.FullName ($names[$i]+'.new')
        Copy-Item -LiteralPath $files[$i] -Destination $stage
        Assert-PairMember $stage
        $stagedHashes[$names[$i]] = (Get-FileHash -LiteralPath $files[$i]).Hash
        if ((Get-FileHash -LiteralPath $stage).Hash -ne $stagedHashes[$names[$i]]) { throw "Copy mismatch in $stage" }
    }
    foreach ($name in $names) { Assert-Unchanged $name }
    $done = @()
    try {
        for ($i=0; $i -lt 2; $i++) {
            $dest = Join-Path $install $names[$i]
            $stage = Join-Path $backup.FullName ($names[$i]+'.new')
            Assert-Unchanged $names[$i]
            [IO.File]::Replace($stage,$dest,(Join-Path $backup.FullName $names[$i]))
            $done += $names[$i]
            Assert-PairMember $dest
            if ((Get-FileHash -LiteralPath $dest).Hash -ne $stagedHashes[$names[$i]]) { throw "Installed file mismatch in $dest" }
        }
    } catch {
        foreach ($name in $done) {
            $dest = Join-Path $install $name
            if ((Get-FileHash -LiteralPath $dest).Hash -ne $stagedHashes[$name]) {
                Write-Warning "External change to $dest. Backup retained in $($backup.FullName)"
                continue
            }
            Copy-Item -LiteralPath (Join-Path $backup.FullName $name) -Destination $dest -Force
            if ((Get-FileHash -LiteralPath $dest).Hash -ne $original[$name]) { throw "Restore failed. Backup: $($backup.FullName)" }
        }
        throw
    }
    Write-Host "BUILD-ID $build | Backup $($backup.FullName)" -ForegroundColor Green
} finally {
    Pop-Location
    $mutex.ReleaseMutex()
    $mutex.Dispose()
    foreach ($key in $oldEnv.Keys) { [Environment]::SetEnvironmentVariable($key,$oldEnv[$key]) }
}
Start-Process -FilePath (Join-Path $install 'vodka-launcher.exe') -WorkingDirectory $install
