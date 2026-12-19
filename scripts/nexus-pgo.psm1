# LLVM coverage files and builds for the optional NEXUS PGO experiment.
Set-StrictMode -Version 2.0

function Assert-NexusPgoPath([string]$Path, [bool]$Directory) {
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    if ($item.PSIsContainer -ne $Directory -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Expected a regular PGO item: $Path"
    }
    return $item
}

function Get-NexusPgoCompiler {
    $lines = @(& rustc -vV)
    if ($LASTEXITCODE -ne 0) { throw 'Cannot identify rustc.' }
    $hostTriple = @($lines | Where-Object { $_ -match '^host: ' })
    $llvm = @($lines | Where-Object { $_ -match '^LLVM version: ' })
    if ($hostTriple.Count -ne 1 -or $llvm.Count -ne 1) { throw 'Cannot identify the LLVM tools for rustc.' }
    $hostName = $hostTriple[0] -replace '^host: ', ''
    $version = $llvm[0] -replace '^LLVM version: ', ''
    if ($hostName -notmatch '^[a-z0-9_-]+$' -or $version -notmatch '^\d+\.\d+\.\d+') {
        throw 'Unrecognized Rust host or LLVM version.'
    }
    $sysroot = @(& rustc --print sysroot)
    if ($LASTEXITCODE -ne 0 -or $sysroot.Count -ne 1) { throw 'Cannot find the rustc toolchain directory.' }
    $name = if ($hostName -like '*windows*') { 'llvm-profdata.exe' } else { 'llvm-profdata' }
    $tool = Join-Path $sysroot[0] "lib/rustlib/$hostName/bin/$name"
    if (!(Test-Path -LiteralPath $tool -PathType Leaf)) { throw 'Install LLVM tools with rustup component add llvm-tools-preview using the pinned toolchain.' }
    $toolInfo = @(& $tool --version)
    if ($LASTEXITCODE -ne 0 -or (($toolInfo -join "`n") -notmatch ('LLVM version\s+' + [regex]::Escape($version) + '(?![\d.])'))) {
        throw 'llvm-profdata does not match the pinned compiler LLVM version.'
    }
    [pscustomobject]@{ identity = ($lines -join "`n"); tool = $tool }
}

function Get-NexusPgoFlags([string]$Mode, [string]$Path) {
    $flags = @('-C', 'target-cpu=x86-64-v3')
    switch ($Mode) {
        'Train' { $flags += @('-C', "profile-generate=$Path") }
        'Optimize' { $flags += @('-C', "profile-use=$Path") }
        'Off' { }
        default { throw 'Unknown PGO mode.' }
    }
    [string]::Join([string][char]31, $flags)
}

function Write-NexusPgoJson([string]$Path, $Value) {
    $temp = "$Path.$([Guid]::NewGuid().ToString('N')).tmp"
    try {
        $Value | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $temp -Encoding UTF8 -ErrorAction Stop
        [IO.File]::Move($temp, $Path)
    } finally {
        if (Test-Path -LiteralPath $temp -PathType Leaf) { Remove-Item -LiteralPath $temp -Force }
    }
}

function Initialize-NexusPgo(
    [string]$Root,
    [string]$Revision,
    [ValidateSet('Train','Optimize')][string]$Mode,
    [ValidateSet('Prepare','Play')][string]$Action
) {
    $null = Assert-NexusPgoPath $Root $true
    $pgo = Get-NexusPgoCompiler
    $session = Join-Path $Root ('pgo-r5-' + $Revision.Substring(0,12))
    $raw = Join-Path $session 'raw'
    $excluded = Join-Path $session 'non-gameplay'
    $training = Join-Path $session 'training.json'
    $profile = Join-Path $session 'gameplay.profdata'
    $freeze = Join-Path $session 'gameplay.json'
    if ($Mode -eq 'Train' -and $Action -eq 'Prepare' -and !(Test-Path -LiteralPath $session)) {
        New-Item -ItemType Directory -Path $session | Out-Null
        foreach ($dir in @($raw, $excluded)) { New-Item -ItemType Directory -Path $dir | Out-Null }
        Write-NexusPgoJson $training ([ordered]@{
            revision = $Revision; rustc = $pgo.identity
            compiler = 'x86-64-pc-windows-msvc/x86-64-v3/fat-lto/1'
        })
    }
    if (!(Test-Path -LiteralPath $training -PathType Leaf)) { throw 'Run -Action Prepare -ProfileGuided Train before using PGO.' }
    foreach ($dir in @($session, $raw, $excluded)) { $null = Assert-NexusPgoPath $dir $true }
    $null = Assert-NexusPgoPath $training $false
    $identity = Get-Content -LiteralPath $training -Raw | ConvertFrom-Json
    if ($identity.revision -cne $Revision -or $identity.rustc -cne $pgo.identity -or
        $identity.compiler -cne 'x86-64-pc-windows-msvc/x86-64-v3/fat-lto/1') {
        throw 'The training data is from another checkout or compiler. Existing profiles were not changed.'
    }
    if ($Mode -eq 'Train') {
        if ($Action -eq 'Play' -and (Test-Path -LiteralPath $freeze)) { throw 'This PGO sample is frozen. Use Optimize to compare it without changing the training evidence.' }
        # Each launch gets a distinct file even if a PID is recycled.
        # Avoid LLVM's %m online merge: the periodic flush should replace
        # the same process's cumulative snapshot, not count it repeatedly.
        $launch = [Guid]::NewGuid().ToString('N')
        return [pscustomobject]@{ mode = $Mode; path = $excluded; hash = 'training'; runtime = '-pgo-train'
            playEnv = Join-Path $raw "play-$launch-%p.profraw"
            prepEnv = Join-Path $excluded "prepare-$launch-%p.profraw" }
    }
    if (!(Test-Path -LiteralPath $freeze)) {
        if ($Action -ne 'Prepare') { throw 'Run -Action Prepare -ProfileGuided Optimize first.' }
        if (Test-Path -LiteralPath $profile) { throw 'Found an incomplete profile publication. Its inputs were not removed.' }
        $inputs = @(Get-ChildItem -LiteralPath $raw -Filter 'play-*.profraw' -File | Sort-Object Name)
        if (!$inputs.Count) { throw 'No gameplay profile found. Play the training build along the benchmark route and exit normally first.' }
        foreach ($file in $inputs) {
            $null = Assert-NexusPgoPath $file.FullName $false
            if ($file.Length -le 0) { throw "Empty raw profile: $($file.Name)" }
        }
        $temp = "$profile.$([Guid]::NewGuid().ToString('N')).tmp"
        try {
            $files = @($inputs | ForEach-Object FullName)
            & $pgo.tool merge --failure-mode=any -o $temp @files
            if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $temp -PathType Leaf)) { throw 'LLVM could not merge the gameplay profiles.' }
            $stats = @(& $pgo.tool show --counts $temp)
            if ($LASTEXITCODE -ne 0 -or (($stats -join "`n") -notmatch '(?m)^Maximum function count:\s+[1-9][0-9]*\s*$')) {
                throw 'The merged profile does not contain executed function counts.'
            }
            $hash = (Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash.ToLowerInvariant()
            [IO.File]::Move($temp, $profile)
            Write-NexusPgoJson $freeze ([ordered]@{
                revision = $Revision; rustc = $pgo.identity; sha256 = $hash
                inputs = @($inputs | ForEach-Object { [ordered]@{
                    file = $_.Name; sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash
                } })
            })
        } finally {
            if (Test-Path -LiteralPath $temp -PathType Leaf) { Remove-Item -LiteralPath $temp -Force }
        }
    }
    $null = Assert-NexusPgoPath $profile $false
    $null = Assert-NexusPgoPath $freeze $false
    $frozen = Get-Content -LiteralPath $freeze -Raw | ConvertFrom-Json
    $hash = (Get-FileHash -LiteralPath $profile -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($frozen.revision -cne $Revision -or $frozen.rustc -cne $pgo.identity -or $frozen.sha256 -cne $hash) {
        throw 'The frozen profile or its build identity changed; refusing to use it.'
    }
    [pscustomobject]@{ mode = $Mode; path = $profile; hash = $hash; runtime = "-pgo-$($hash.Substring(0,12))"
        playEnv = $null; prepEnv = $null }
}

Export-ModuleMember -Function Initialize-NexusPgo, Get-NexusPgoFlags, Get-NexusPgoCompiler
