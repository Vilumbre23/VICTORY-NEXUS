#requires -Version 5.1
<#
.SYNOPSIS
Build and prepare exact recorded D3D12 pipelines before launching the title.
No cache deletion, no game installation changes, and no automatic gameplay.
Use -Action Play only after a successful -Action Prepare for this build.
#>
[CmdletBinding()]
param(
    [ValidateSet('Prepare','Play')]
    [string]$Action = 'Prepare',
    [string]$GameExe = 'D:\gta6\GTA6.Xbox.v1.0.2.1-CYBERLEEK\game_scarlett_master.exe',
    [switch]$WithVice,
    [switch]$Online,
    [switch]$OnlineKeyboard,
    [string]$Server = '127.0.0.1:7777',
    [ValidatePattern('^[A-Za-z0-9_ -]{1,32}$')][string]$PlayerName = 'NexusPlayer',
    [switch]$AskServerPassword,
    [switch]$TraceHitches,
    [switch]$ShaderLab,
    [ValidateSet(0,4,6)][int]$StorageWorkers = 0,
    [switch]$GateRetry,
    [switch]$ReflexOff,
    [switch]$UltraQuality,
    [switch]$PrewarmDlss,
    [switch]$NoPrewarmDlss,
    [ValidateSet('auto','1','0')][string]$DeferredLists = 'auto',
    [ValidateSet('demand','normal','normal-unthrottled','above')][string]$ThinPriority = 'normal-unthrottled',
    [ValidateRange(2,8)][int]$ThinWorkers = 8,
    [ValidateRange(1,24)][int]$PipelineWorkers = 12,
    [ValidateRange(1,6)][int]$WorldPipelineWorkers = 3,
    [ValidateSet('all','fast')][string]$ThinCores = 'all',
    [ValidateRange(5,8)][int]$RenderWorkers = 8,
    [ValidateSet('30','40','60')][string]$FrameRate = '60',
    [switch]$LightingSplits,
    [switch]$FullTests,
    [ValidateRange(8192,24576)][int]$MinFreeRamMB = 14336,
    [switch]$Baseline
)
$ErrorActionPreference = 'Stop'
if (!$ShaderLab -or $Online -or $WithVice) {
    throw 'This experimental shader checkout requires -ShaderLab and clean Story mode.'
}
# Clean story profile for the 14700 / RTX 3060. Preserve explicit
# overrides and leave online and modded sessions on their existing policy.
# Offline VICE uses the same renderer optimizations as clean story mode.
# Keep online and explicit baseline profiles isolated.
$crowd = !$Baseline -and !$Online
if ($StorageWorkers -ne 0 -and ($Online -or $WithVice)) {
    throw 'StorageWorkers A/B is available only in clean Story mode.'
}
if ($crowd) {
    if (!$PSBoundParameters.ContainsKey('DeferredLists')) { $DeferredLists = '1' }
    if (!$PSBoundParameters.ContainsKey('ThinPriority')) { $ThinPriority = 'demand' }
    if (!$PSBoundParameters.ContainsKey('ReflexOff')) { $ReflexOff = $true }
}
# Native tools run from the runtime, but a chained Play must resolve
# relative paths from the directory where Prepare was invoked.
$callerLocation = (Get-Location).Path
$repo = Split-Path $PSScriptRoot -Parent
$root = Split-Path $repo -Parent
# Serialize Prepare and Play, even if two consoles pass the process check
# before either has started its native process. Keep the lock file itself.
$lockPath = Join-Path $root 'nexus-r3-operation.lock'
$savedEnvironment = $null
try {
    $operationLock = [IO.File]::Open($lockPath, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
} catch {
    throw "Another NEXUS operation is active, or its lock is unavailable: $lockPath"
}
try {
if (Get-Process -Name 'vodka*','larp*','game_scarlett_master','cargo','rustc' -ErrorAction SilentlyContinue) {
    throw 'Close all game and build processes first.'
}
$revisionOutput = & git -C $repo rev-parse HEAD
$revision = ([string]$revisionOutput).Trim()
if ($LASTEXITCODE -ne 0 -or $revision -notmatch '^[a-f0-9]{40}$') { throw 'Cannot identify checkout.' }
$gitState = & git -C $repo status --porcelain
if ($LASTEXITCODE -ne 0) { throw 'Cannot inspect checkout.' }
if ($gitState) { throw 'Checkout has local changes.' }
$runtime = Join-Path $root ('runtime-r4-' + $revision.Substring(0,12))
$exe = Join-Path $runtime 'vodka.exe'
function Assert-NexusRuntimeBuild([string]$Path, [string]$ExpectedRevision) {
    # Match the release packager's embedded marker without running the exe.
    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($Path))
    $ids = @([regex]::Matches($text, 'VODKA-BUILD-ID:([0-9a-f]{12}-[0-9]{14});') |
        ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
    $prefix = $ExpectedRevision.Substring(0, 12) + '-'
    if ($ids.Count -ne 1 -or !$ids[0].StartsWith($prefix, [StringComparison]::Ordinal)) {
        throw "Runtime build ID does not match $($ExpectedRevision): $Path. Refusing to prepare or play a stale or foreign executable."
    }
}
if (Test-Path -LiteralPath $exe -PathType Leaf) { Assert-NexusRuntimeBuild $exe $revision }
if ($OnlineKeyboard -and !$Online) { throw 'OnlineKeyboard requires Online.' }
if ($Online -and $WithVice) { throw 'VICE and Online must use separate profiles.' }
if ($Online -and $Server -notmatch '^[A-Za-z0-9.-]+:[0-9]{1,5}$') { throw 'Use host:port for direct connection.' }
if ($Online) {
    $port = [int]($Server.Split(':')[-1])
    if ($port -lt 1 -or $port -gt 65535) { throw 'Invalid server port.' }
}
$profileName = if ($Online) { 'revived-173' } elseif ($WithVice) { 'vice' } else { 'clean' }
if ($OnlineKeyboard) { $profileName += '-keyboard' }
if ($ReflexOff) { $profileName += '-reflex-off' }
if ($crowd) { $profileName += '-crowd' }
$scaleLabel = if ($UltraQuality) { 'dlss-077' } else { 'dlss-2of3' }
if ($UltraQuality) { $profileName += '-ultra-quality' }
# An experimental translator can intentionally invalidate verified shader
# outputs. Do not point it at the ordinary PSO cache or Story saves.
$labTag = $revision.Substring(0,12)
$primaryCache = Join-Path $root 'cache'
$primaryData = Join-Path $root 'data'
$cacheRoot = Join-Path $root "cache-shader-lab-$labTag"
$dataRoot = Join-Path $root "data-shader-lab-$labTag"
$profileName += '-shader-lab'
$ready = Join-Path $cacheRoot ('nexus-prepared-' + $labTag + '-' + $profileName + '.json')
$gameFile = Get-Item -LiteralPath $GameExe -ErrorAction Stop
if ($gameFile -isnot [IO.FileInfo]) { throw 'GameExe must identify a file.' }
# Resolve once in the caller's directory. Preparation and Play later
# change location before probing, hashing and passing this path to vodka.
$GameExe = $gameFile.FullName
$game = $gameFile.DirectoryName
function Assert-LabDir([string]$path) {
    $dir = Get-Item -LiteralPath $path -Force
    if (!$dir.PSIsContainer -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Not a real lab directory: $path"
    }
}
function Assert-LabLeaf([string]$path) {
    $file = Get-Item -LiteralPath $path -Force
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Not a real file: $path"
    }
}
function Seed-Lab([string]$destination, [scriptblock]$copy) {
    if (Test-Path -LiteralPath $destination) {
        Assert-LabDir $destination
        return
    }
    if ($Action -ne 'Prepare') { throw 'Prepare the shader lab first; no normal cache or saves were changed.' }
    $stagePath = "$destination.stage-$([Guid]::NewGuid().ToString('N'))"
    New-Item -ItemType Directory -Path $stagePath | Out-Null
    & $copy $stagePath
    Move-Item -LiteralPath $stagePath -Destination $destination
}
Assert-LabDir $root
Seed-Lab $cacheRoot {
    param($stagePath)
    Assert-LabDir $primaryCache
    Assert-LabDir "$primaryCache\pipelines"
    New-Item -ItemType Directory -Path "$stagePath\pipelines" | Out-Null
    foreach ($name in @('created-pipelines.bin','created-shaders.bin','drawn-pipelines.txt','quad-pipelines.txt')) {
        $source = Join-Path "$primaryCache\pipelines" $name
        if ($name -in @('drawn-pipelines.txt','quad-pipelines.txt') -and !(Test-Path -LiteralPath $source)) { continue }
        Assert-LabLeaf $source
        $target = Join-Path "$stagePath\pipelines" $name
        Copy-Item -LiteralPath $source -Destination $target
        if ((Get-FileHash -LiteralPath $source).Hash -ne (Get-FileHash -LiteralPath $target).Hash) {
            throw "Shader lab history copy did not match: $name"
        }
    }
}
Seed-Lab $dataRoot {
    param($stagePath)
    Assert-LabDir $primaryData
    $source = Join-Path $primaryData '7952987A'
    Assert-LabDir $source
    Assert-LabDir "$source\saves"
    if (Get-ChildItem -LiteralPath $source -Force -Recurse | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }) {
        throw 'Unexpected link in Story data; shader lab will not copy it.'
    }
    & robocopy $source "$stagePath\7952987A" /E /XJ /R:2 /W:2 /COPY:DAT /DCOPY:DAT
    if ($LASTEXITCODE -ge 8) { throw 'Shader lab Story copy failed.' }
}
foreach ($p in @("$cacheRoot\pipelines","$dataRoot\7952987A","$dataRoot\7952987A\saves")) { Assert-LabDir $p }
foreach ($p in @("$cacheRoot\pipelines\created-pipelines.bin","$cacheRoot\pipelines\created-shaders.bin")) { Assert-LabLeaf $p }
Write-Host "Isolated shader lab: $cacheRoot | Story copy: $dataRoot"
foreach ($p in @("$root\logs","$root\temp")) {
    New-Item -ItemType Directory -Path $p -Force | Out-Null
}
$prefixOverrides = @(Get-ChildItem Env: | Where-Object { $_.Name -like 'LARP_*' -or $_.Name -like 'REVIVED_*' })
$scopedOverrides = @{}
foreach ($entry in $prefixOverrides) { $scopedOverrides[$entry.Name] = $entry.Value }
foreach ($name in @('TEMP','TMP','CARGO_TARGET_DIR','CARGO_BUILD_JOBS','RUSTFLAGS','CARGO_PROFILE_RELEASE_LTO','CARGO_PROFILE_RELEASE_CODEGEN_UNITS')) {
    $scopedOverrides[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
# Enable cleanup only once every inherited value has been captured, and
# before removing any. An early validation failure must not clear caller variables.
$savedEnvironment = $scopedOverrides
foreach ($entry in $prefixOverrides) { Remove-Item -LiteralPath ('Env:' + $entry.Name) }
$env:TEMP = "$root\temp"
$env:TMP = "$root\temp"
$env:CARGO_TARGET_DIR = "$root\build"
$env:CARGO_BUILD_JOBS = '6'
$env:LARP_DATA_DIR = $dataRoot
$env:LARP_CACHE_DIR = $cacheRoot
$env:LARP_GAME_DIR = $game
$env:LARP_SHADER_REPLACE = "$runtime\shader-replace"
$env:LARP_DLSS_PATH = "$runtime\dlss"
$env:LARP_FSR_PATH = "$runtime\fsr"
$env:LARP_LAZY_PIPELINES = '0'
$env:LARP_PRELOAD_NEXUS = '1'
$env:LARP_PIPELINE_WORKERS = [string]$PipelineWorkers
$env:LARP_IN_WORLD_PIPELINE_WORKERS = [string][math]::Min($WorldPipelineWorkers, $PipelineWorkers)
# Keep history and shadow casters, not every speculative no-depth PSO.
$env:LARP_PRELOAD_NO_DEPTH = 'auto'
$env:LARP_NEXUS_DRAWN_FREE_MB = '4096'
$env:LARP_NEXUS_UNSEEN_FREE_MB = '6144'
$env:LARP_NEXUS_RECHECK_PRELOAD = '1'
$env:LARP_NEXUS_TRIM_UNUSED = '1'
if ($crowd) {
    # Bounded by the engine (64 cut states, 128 siblings) and its RAM/VRAM guards.
    $env:LARP_WARM_SIBLINGS = '1'
    $env:LARP_CUT_PSO_PRELOAD = '1'
    $env:LARP_SUBRENDER_FAST_POP = '1'
    $env:LARP_SHARPENER = 'rcas'
    $env:LARP_SHARPENING = '0.3'
}
$env:LARP_REFLEX = if ($ReflexOff) { 'off' } else { 'on' }
$env:LARP_RESOLUTION = '1920x1080'
$env:LARP_UPSCALER = 'dlss'
$env:LARP_UPSCALER_SCALE = if ($UltraQuality) { '0.77' } else { '0.6666666666666666' }
$env:LARP_FRAME_GENERATION = '0'
$env:LARP_SUSPEND_GRACE_SECONDS = '8'
$env:LARP_SAVE_GRACE_SECONDS = '8'
$env:LARP_NEXUS_PREWARM_INDIRECT = '1'
$env:LARP_NEXUS_PREWARM_SHARPEN = '1'
 # Compare list translation modes using measured frame times, not CPU count alone.
$env:LARP_DEFER_LISTS = $DeferredLists
$env:LARP_THIN_PRIORITY = $ThinPriority
$env:LARP_THIN_THREADS = [string]$ThinWorkers
$env:LARP_THIN_CORES = $ThinCores
$env:LARP_SUBRENDER_WORKERS = [string]$RenderWorkers
if ($StorageWorkers -ne 0) { $env:LARP_DSTORAGE_WORKERS = [string]$StorageWorkers }
# Match VODKA 0.7.7's conservative lighting policy (reflection/mirror reports).
# The original phases still run; only experimental work partitioning changes.
$env:LARP_LIGHTING_SPLIT = if ($LightingSplits) { '1' } else { '0' }
$env:LARP_P11_SPLIT = $env:LARP_LIGHTING_SPLIT
# The last run created its first DLSS feature inside gameplay (1.94 s).
# The prewarm code checks exact dimensions, VRAM and physical/commit headroom.
if ($PrewarmDlss -and $NoPrewarmDlss) { throw 'Conflicting DLSS prewarm switches.' }
if (!$NoPrewarmDlss) { $env:LARP_NEXUS_PREWARM_DLSS = '1' }
if ($GateRetry) { $env:LARP_NEXUS_GATE_RETRY = '1' }
$env:LARP_FRAME_GENERATOR = 'fsr'
$env:LARP_FRAME_RATE = $FrameRate
$env:LARP_NO_MODS = '1'
# PrepareRecordedPipelines never calls mods::load_mods. Set the same
# environment identity as Play, without executing any native plugins.
    if ($Online) {
        . "$PSScriptRoot\nexus-revived-profile.ps1"
        # Match the official launcher's Controller mode. VODKA's native
        # mouse look and vehicle camera hooks overlap the online mod's input.
        if (!$OnlineKeyboard) { $env:LARP_MNK = '0' }
        Write-Host "Online input: $(if ($OnlineKeyboard) { 'keyboard (compatibility test)' } else { 'controller' })"
    } elseif ($WithVice) {
        $mods = "$root\mods\vice"
        foreach ($name in @('ViceHook.dll','Kerosene.asi','Kerosene')) {
            if (!(Test-Path -LiteralPath "$mods\$name")) { throw "VICE missing: $name" }
        }
        if (Test-Path -LiteralPath "$runtime\xinput1_4.dll") { throw 'Duplicate proxy loader beside core; remove conflict before testing VICE.' }
        if (Get-ChildItem "$runtime\mods" -File -ErrorAction SilentlyContinue | Where-Object Extension -in '.dll','.asi') { throw 'Unexpected other native mods beside core.' }
        $env:LARP_MODS_DIR = $mods
        $env:LARP_NO_MODS = '0'
    }

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
function Invoke-Native([string]$Program, [string[]]$Arguments) {
    $ErrorActionPreference = 'Continue'
    $global:LASTEXITCODE = $null
    & $Program @Arguments
    if ($null -eq $global:LASTEXITCODE -or $global:LASTEXITCODE -ne 0) {
        throw "$Program failed: $global:LASTEXITCODE"
    }
}
function BlobInventory {
    # Metadata fingerprint only: offline preparation validates actual blob
    # payloads. Detect deleted, replaced or truncated files before Play
    # without reading all cached PSOs into RAM again.
    $dir = Join-Path $cacheRoot 'pipelines/blobs'
    if (!(Test-Path -LiteralPath $dir -PathType Container)) { throw "Native pipeline blob directory missing: $dir" }
    $entries = New-Object 'System.Collections.Generic.List[string]'
    foreach ($item in ([IO.DirectoryInfo]::new($dir)).EnumerateFiles('*', [IO.SearchOption]::AllDirectories)) {
        $entries.Add(('{0}|{1}|{2}' -f $item.FullName.Substring($dir.Length + 1), $item.Length, $item.LastWriteTimeUtc.Ticks))
    }
    if ($entries.Count -eq 0) { throw 'Native pipeline blob cache is empty.' }
    $entries.Sort([StringComparer]::Ordinal)
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $encoded = [Text.Encoding]::UTF8.GetBytes([string]::Join("`n", $entries))
        return [ordered]@{ count = $entries.Count; sha256 = [BitConverter]::ToString($sha.ComputeHash($encoded)).Replace('-','') }
    } finally { $sha.Dispose() }
}
function Fingerprint {
    $history = [ordered]@{}
    foreach ($n in @('created-pipelines.bin','created-shaders.bin','drawn-pipelines.txt','quad-pipelines.txt')) {
        $p = Join-Path "$cacheRoot\pipelines" $n
        $history[$n] = if (Test-Path -LiteralPath $p -PathType Leaf) { (Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash } else { 'absent' }
    }
    [ordered]@{
        revision = $revision
        exe = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
        history = $history
        blobs = (BlobInventory)
        # The generated larp-image is a title mapping, not a runtime
        # dependency. Its inputs are the game, core and profile below.
        runtime_dlls = @(Get-ChildItem -LiteralPath $runtime -File -Recurse -Filter '*.dll' | Where-Object Name -notlike 'larp-image-*' | Sort-Object FullName | ForEach-Object { "$($_.FullName.Substring($runtime.Length))|$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash)" })
        profile = "series-s/1080p/$scaleLabel/fg-off/full/no-depth-auto/reserve-4096-6144/split-$($env:LARP_LIGHTING_SPLIT)/prewarm-dlss-$(!$NoPrewarmDlss)/$profileName"
        mods = @(if ($WithVice -or $Online) {
            Get-ChildItem -LiteralPath $mods -File | Where-Object Extension -in '.dll','.asi' | Sort-Object Name | ForEach-Object { "$($_.Name)|$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash)" }
        })
        adapter = @(Get-CimInstance Win32_VideoController | Sort-Object PNPDeviceID | ForEach-Object { "$($_.PNPDeviceID)|$($_.DriverVersion)" })
        game = (Get-FileHash -LiteralPath $GameExe -Algorithm SHA256).Hash
        replacement = @(Get-ChildItem -LiteralPath "$runtime\shader-replace" -File -Recurse | Sort-Object FullName | ForEach-Object { "$($_.FullName.Substring($runtime.Length))|$((Get-FileHash -LiteralPath $_.FullName).Hash)" })
        # Title::settings_file replaces the storage directory name, not a child of it.
        title_settings = $(if (Test-Path -LiteralPath "$dataRoot\7952987A\settings.ini" -PathType Leaf) { (Get-FileHash -LiteralPath "$dataRoot\7952987A\settings.ini").Hash } else { 'absent' })
    } | ConvertTo-Json -Depth 4 -Compress
}
function Assert-PreparationMemory {
    # Do not start heavy native preparation under physical-memory pressure.
    # This does not change paging, cache contents, or other applications.
    $os = Get-CimInstance Win32_OperatingSystem
    $free = [math]::Floor([double]$os.FreePhysicalMemory / 1024)
    Write-Host "Physical RAM available before preparation: $free MB (required $MinFreeRamMB MB)"
    if ($free -lt $MinFreeRamMB) {
        throw 'Insufficient available RAM for native pipeline preparation. Close unused applications; the existing cache is preserved.'
    }
}
function PreparationChanges([string]$Previous, [string]$Current) {
    try {
        $old = ConvertFrom-Json -InputObject $Previous
        $new = ConvertFrom-Json -InputObject $Current
        if ($null -eq $old -or $null -eq $new -or $old -isnot [pscustomobject] -or $new -isnot [pscustomobject]) { 'invalid-marker'; return }
        foreach ($property in $old.PSObject.Properties) {
            if ($null -eq $new.PSObject.Properties[$property.Name]) { 'removed-field:' + $property.Name }
        }
        foreach ($property in $new.PSObject.Properties) {
            $before = $old.PSObject.Properties[$property.Name]
            if ($null -eq $before -or (ConvertTo-Json -InputObject $before.Value -Depth 8 -Compress) -cne (ConvertTo-Json -InputObject $property.Value -Depth 8 -Compress)) {
                $property.Name
            }
        }
    } catch { 'invalid-marker' }
}
if ($Action -eq 'Prepare') {
    if ($FullTests -and (Test-Path -LiteralPath $exe)) {
        Push-Location $repo
        $previous = $env:RUSTFLAGS
        $oldLto = $env:CARGO_PROFILE_RELEASE_LTO
        $oldUnits = $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS
        try {
            $env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
            $env:CARGO_PROFILE_RELEASE_LTO = 'fat'
            $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
            Write-Host '=== FULL GPU AND HLE REGRESSION SUITES ===' -ForegroundColor Cyan
            Invoke-Native 'cargo' @('test','--release','--locked','-p','larp-gpu','--lib','--target','x86_64-pc-windows-msvc')
            Invoke-Native 'cargo' @('test','--release','--locked','-p','larp-hle','--lib','--target','x86_64-pc-windows-msvc')
        } finally {
            $env:RUSTFLAGS = $previous
            $env:CARGO_PROFILE_RELEASE_LTO = $oldLto
            $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = $oldUnits
            Pop-Location
        }
    }
    if (!(Test-Path -LiteralPath $exe)) {
        if (Test-Path -LiteralPath $runtime) { throw "Incomplete runtime already exists: $runtime" }
        Push-Location $repo
        try {
            $previous = $env:RUSTFLAGS
            $oldLto = $env:CARGO_PROFILE_RELEASE_LTO
            $oldUnits = $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS
            try {
                $env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
                $env:CARGO_PROFILE_RELEASE_LTO = 'fat'
                $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
                if ($FullTests) {
                    Write-Host '=== FULL GPU AND HLE REGRESSION SUITES ===' -ForegroundColor Cyan
                    Invoke-Native 'cargo' @('test','--release','--locked','-p','larp-gpu','--lib','--target','x86_64-pc-windows-msvc')
                    Invoke-Native 'cargo' @('test','--release','--locked','-p','larp-hle','--lib','--target','x86_64-pc-windows-msvc')
                } else {
                    Invoke-Native 'cargo' @('test','--release','--locked','-p','larp-gpu','--lib','--target','x86_64-pc-windows-msvc','--','--test-threads=1','nexus_','host::sendprep::','list::thin::','singleton_queries_match','repeated_list_waits','gathered_steps_match','descriptor::stage::','seqlock_','sharded_','merge_in_seq_','outside_stack_first','staging_taken_decremented','queued_mirror_concurrent','scan_uses_metadata_and_load_validates_payload')
                    Invoke-Native 'cargo' @('test','--release','--locked','-p','larp-hle','--lib','--target','x86_64-pc-windows-msvc','nexus_suspend_grace_is_bounded')
                }
            } finally {
                $env:RUSTFLAGS = $previous
                $env:CARGO_PROFILE_RELEASE_LTO = $oldLto
                $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = $oldUnits
            }
            & "$repo\scripts\build-release.ps1" -TargetDir "$root\build" -SkipInstaller
            $package = "$repo\dist\vodka-win64"
            $stage = "$runtime.stage-$stamp"
            New-Item -ItemType Directory -Path $stage | Out-Null
            & robocopy $package $stage /E /XJ /R:2 /W:2 /COPY:DAT /DCOPY:DAT
            if ($LASTEXITCODE -ge 8) { throw 'Package copy failed.' }
            foreach ($name in @('vodka.exe','vodka-launcher.exe')) {
                if ((Get-FileHash "$stage\$name").Hash -ne (Get-FileHash "$package\$name").Hash) { throw "Package hash mismatch: $name" }
            }
            Assert-NexusRuntimeBuild (Join-Path $stage 'vodka.exe') $revision
            # Reuse only publisher runtime files, never a previous core/mod.
            foreach ($name in @('D3D12','dlss','fsr','SDL3.dll')) {
                $old = "$root\runtime\$name"
                if (Test-Path -LiteralPath $old) { Copy-Item -LiteralPath $old -Destination $stage -Recurse }
            }
            & "$stage\scripts\get-runtimes.ps1" -Destination $stage -Components D3D12,DLSS,FSR,SDL3
            New-Item -ItemType File -Path "$stage\vodka-portable.txt" -Force | Out-Null
            Move-Item -LiteralPath $stage -Destination $runtime
        } finally { Pop-Location }
    }
    if (Test-Path -LiteralPath $ready) {
        $current = $null
        try { $current = Fingerprint } catch { Write-Warning "Preparation fingerprint unavailable; rechecking cache: $_" }
        if ($null -ne $current -and (Get-Content -LiteralPath $ready -Raw).Trim() -eq $current) {
            Write-Host 'Recorded preparation already verified for this build, history, runtime, cache inventory and driver. No repeat needed.' -ForegroundColor Green
            return
        }
        if ($null -ne $current) {
            $changed = @(PreparationChanges (Get-Content -LiteralPath $ready -Raw) $current)
            Write-Host "Preparation changes: $($changed -join ', ')" -ForegroundColor Yellow
        }
        # Keep the previous marker until new preparation succeeds. Its
        # mismatch still prevents Play; it cannot authorize changed inputs.
    }
    if (($WithVice -or $Online) -and ((Test-Path -LiteralPath "$runtime\xinput1_4.dll") -or
        (Get-ChildItem "$runtime\mods" -File -ErrorAction SilentlyContinue | Where-Object Extension -in '.dll','.asi'))) {
        throw 'Unexpected native loader beside the newly built runtime.'
    }
    Set-Location $runtime
    $env:LARP_LOG_FILE = "$root\logs\recorded-R4-$stamp.log"
    Assert-PreparationMemory
    Write-Host "Preparing actual recorded pipelines; game remains closed."
    Invoke-Native $exe @('prepare-recorded-pipelines',$game)
    # Publish the verified marker only after the full file has been written.
    $readyTemp = "$ready.$stamp.tmp"
    Fingerprint | Set-Content -LiteralPath $readyTemp -Encoding UTF8
    Move-Item -LiteralPath $readyTemp -Destination $ready -Force
    Write-Host "Recorded pipeline preparation passed. Log: $env:LARP_LOG_FILE" -ForegroundColor Green
    Write-Host 'Game not launched. Use -Action Play for the next test.'
} else {
    if (!(Test-Path -LiteralPath $ready) -or !(Test-Path -LiteralPath $exe)) {
        throw 'No successful recorded preparation for this revision. Run -Action Prepare first.'
    }
    $previousFingerprint = (Get-Content -LiteralPath $ready -Raw).Trim()
    $currentFingerprint = Fingerprint
    if ($previousFingerprint -cne $currentFingerprint) {
        $changed = @(PreparationChanges $previousFingerprint $currentFingerprint)
        if (!$changed.Count -or ($changed | Where-Object { $_ -notin 'history','blobs' })) {
            throw "Preparation changed: $($changed -join ', '). Run -Action Prepare again; existing blobs are preserved."
        }
        # History grows in normal gameplay. Revalidate recorded PSOs with
        # the existing executable under the operation lock, never rebuild
        # the core or trust changed cache contents without verification.
        Assert-PreparationMemory
        Write-Host "Cache-only changes ($($changed -join ', ')); refreshing recorded pipelines without compiling the core."
        Set-Location $runtime
        $env:LARP_LOG_FILE = "$root\logs\recorded-R4-refresh-$stamp.log"
        Invoke-Native $exe @('prepare-recorded-pipelines',$game)
        $readyTemp = "$ready.$stamp.tmp"
        Fingerprint | Set-Content -LiteralPath $readyTemp -Encoding UTF8
        Move-Item -LiteralPath $readyTemp -Destination $ready -Force
    }
    # Available physical memory at launch is a controlled test condition.
    # Do not kill other programs, change pagefile settings or trim caches.
    $os = Get-CimInstance Win32_OperatingSystem
    $freeMB = [math]::Floor([double]$os.FreePhysicalMemory / 1024)
    Write-Host "Physical RAM available before Play: $freeMB MB (required $MinFreeRamMB MB)"
    if ($freeMB -lt $MinFreeRamMB) {
        throw 'Insufficient available physical RAM for a controlled test. Close unused applications or restart Windows; do not delete the pipeline cache.'
    }
    # Back up the selected profile, never follow a junction to another data root.
    $saveRoot = "$dataRoot\7952987A"
    foreach ($dir in @($root, $dataRoot, $saveRoot)) {
        if ((Get-Item -LiteralPath $dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Unexpected link in active profile: $dir" }
    }
    $saveKind = if ($Online) { 'online' } else { 'story' }
    if (!(Test-Path 'G:\')) { throw 'Backup drive G: required before playing.' }
    function SaveManifest([string]$base) {
        if ((Get-Item -LiteralPath $base -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link at save root.' }
        $items = @(Get-ChildItem -LiteralPath $base -Recurse -Force)
        if ($items | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }) {
            throw 'Unexpected link in story data; refusing backup.'
        }
        $items | Where-Object { !$_.PSIsContainer } | ForEach-Object {
            $rel = $_.FullName.Substring($base.Length + 1)
            "$( (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash ) $rel"
        } | Sort-Object
    }
    function BackupStory([string]$label) {
        $backupStamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
        $backup = "G:\VICTORY-BACKUPS\NEXUS-R4-$profileName-$label-$backupStamp"
        $before = @(SaveManifest $saveRoot)
        if (!$before.Count) { throw 'Story data is empty.' }
        New-Item -ItemType Directory -Path $backup | Out-Null
        & robocopy $saveRoot "$backup\7952987A" /E /XJ /R:2 /W:2 /COPY:DAT /DCOPY:DAT
        if ($LASTEXITCODE -ge 8) { throw 'Story backup failed.' }
        $after = @(SaveManifest "$backup\7952987A")
        $sourceAfter = @(SaveManifest $saveRoot)
        if ($before.Count -ne $after.Count -or (Compare-Object $before $after) -or
            $before.Count -ne $sourceAfter.Count -or (Compare-Object $before $sourceAfter)) {
            throw 'Story backup verification failed or source changed during copying.'
        }
        $before | Set-Content -LiteralPath "$backup\SHA256-SAVES.txt" -Encoding UTF8
        Write-Host "Verified $saveKind backup: $backup"
    }
    BackupStory 'PRE-PLAY'
    Set-Location $runtime
    # Worker count does not affect shader/PSO identity: use the same
    # prepared build and storage cache for both controlled route passes.
    $runLabel = if ($StorageWorkers -eq 0) { $profileName } else { "$profileName-ds$StorageWorkers" }
    $env:LARP_LOG_FILE = "$root\logs\play-R4-$runLabel-$stamp.log"
    if ($Online) {
        if ((Test-Path -LiteralPath "$runtime\xinput1_4.dll") -or
            (Get-ChildItem "$runtime\mods" -File -ErrorAction SilentlyContinue | Where-Object Extension -in '.dll','.asi')) { throw 'Unexpected native loader beside core.' }
        $env:REVIVED_SERVER = $Server
        $env:REVIVED_NAME = $PlayerName
        $env:REVIVED_ENABLED = '1'
        $env:REVIVED_LOG = "$root\logs\revived-R4-$stamp.log"
        $env:REVIVED_CLIENT_STATUS = "$root\logs\revived-R4-$stamp.json"
        if ($AskServerPassword) {
            $secret = Read-Host 'Server password' -AsSecureString
            $ptr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($secret)
            try { $env:REVIVED_PASSWORD = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($ptr) } finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($ptr); $secret.Dispose() }
        }
        Write-Host "Online: $Server | $PlayerName | isolated data: $dataRoot"
    }
    # Detailed per-chunk timelines are an opt-in diagnostic, not the
    # normal FPS baseline. Standard hitch and memory reports remain on.
    if ($TraceHitches) { $env:LARP_THIN_TRACE_MS = '40' }
    Write-Host "R5 profile: $profileName | DLSS scale=$env:LARP_UPSCALER_SCALE | Reflex=$env:LARP_REFLEX | FG=OFF | DeferredLists=$DeferredLists | Thin=$ThinWorkers/$ThinPriority/$ThinCores | RenderWorkers=$RenderWorkers | PSOWorkers=$PipelineWorkers/$env:LARP_IN_WORLD_PIPELINE_WORKERS | FPSCap=$FrameRate | LightingSplits=$LightingSplits | PrewarmDLSS=$(!$NoPrewarmDlss) | DirectStorageWorkers=$(if ($StorageWorkers -eq 0) { 'auto' } else { $StorageWorkers }) | TraceHitches=$TraceHitches"
    Write-Host 'Full preload; known pipeline cache preserved. Unseen PSOs may still be needed.'
    # Backups and launcher initialization can consume memory after the first check.
    $freeMB = [math]::Floor([double](Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024)
    if ($freeMB -lt $MinFreeRamMB) { throw 'Available RAM fell below the launch floor after backup; game remains closed.' }
    $playError = $null
    try {
        Invoke-Native $exe @('run',$GameExe,'--execute','--console','series-s')
    } catch {
        $playError = $_
    } finally {
        # A crash must not skip the recovery copy, nor make it look like a
        # verified clean shutdown. Preserve the original game error.
        try {
            if (Get-Process -Name 'vodka*','larp*','game_scarlett_master' -ErrorAction SilentlyContinue) {
                Write-Warning 'A game or relaunch process remains active; not copying live saves.'
            } elseif ($null -ne $playError) {
                BackupStory 'POST-ERROR'
            } else {
                BackupStory 'POST-PLAY'
            }
        } catch {
            if ($null -eq $playError) { throw }
            Write-Warning "Post-error backup failed: $_"
        } finally {
            Write-Host "Log: $env:LARP_LOG_FILE"
        }
    }
    if ($null -ne $playError) { throw $playError }
}
} finally {
    try {
        if ($null -ne $savedEnvironment) {
            Get-ChildItem Env: | Where-Object { $_.Name -like 'LARP_*' -or $_.Name -like 'REVIVED_*' } |
                ForEach-Object { Remove-Item -LiteralPath ('Env:' + $_.Name) }
            foreach ($name in $savedEnvironment.Keys) {
                $value = $savedEnvironment[$name]
                if ($null -eq $value) {
                    Remove-Item -LiteralPath ("Env:" + $name) -ErrorAction SilentlyContinue
                } else {
                    [Environment]::SetEnvironmentVariable($name, $value, 'Process')
                }
            }
        }
    } finally {
        try { Set-Location -LiteralPath $callerLocation }
        finally { $operationLock.Dispose() }
    }
}
