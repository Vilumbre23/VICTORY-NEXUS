#requires -Version 5.1
# Dot-sourced under the R4 operation lock. Never modifies story data.
$kit = "$root\online\revived-0.1.169"
$zip = "$root\online\ReVIved-0.1.169-Multiplayer-Windows.zip"
$expected = 'BFDDAC4A16F4A9466730568142E7E50C81A6EE6CE57E7A25214008E39078B80B'
if ($Action -eq 'Prepare' -and !(Test-Path -LiteralPath $zip)) {
    New-Item -ItemType Directory -Path "$root\online" -Force | Out-Null
    $download = "$zip.download"
    Invoke-WebRequest -UseBasicParsing -Uri 'https://github.com/ReVIvedMP/ReVIved-MP/releases/download/v0.1.169/ReVIved-0.1.169-Multiplayer-Windows.zip' -OutFile $download
    if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $expected) { throw 'ReVIved ZIP SHA256 mismatch.' }
    Move-Item -LiteralPath $download -Destination $zip
}
if (!(Test-Path -LiteralPath $zip) -or (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $expected) { throw 'Verified ReVIved package required. Run Prepare.' }
if (!(Test-Path -LiteralPath $kit)) {
    if ($Action -ne 'Prepare') { throw 'Prepare online first.' }
    $stage = "$kit.stage-" + [Guid]::NewGuid().ToString('N')
    Expand-Archive -LiteralPath $zip -DestinationPath $stage
    $launchers = @(Get-ChildItem -LiteralPath $stage -Recurse -File -Filter 'ReVIved-Launcher.exe')
    if ($launchers.Count -ne 1) { throw 'Unexpected ReVIved archive layout.' }
    Move-Item -LiteralPath $launchers[0].Directory.FullName -Destination $kit
}
$mods = "$kit\mods"
$dlls = @(Get-ChildItem -LiteralPath $mods -File -Filter '*.dll')
if ($dlls.Count -ne 1 -or $dlls[0].Name -notlike 'revived-*-lan.dll' -or @(Get-ChildItem -LiteralPath $mods -File -Filter '*.asi').Count -ne 0) { throw 'Expected one official ReVIved DLL and no ASI.' }
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead($zip)
try {
    $entry = @($archive.Entries | Where-Object { $_.Name -eq $dlls[0].Name -and $_.FullName -match '(^|[\\/])mods[\\/]' })
    if ($entry.Count -ne 1) { throw 'Cannot identify official DLL.' }
    $stream = $entry[0].Open()
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $dllHash = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','') } finally { $sha.Dispose(); $stream.Dispose() }
} finally { $archive.Dispose() }
if ((Get-FileHash -LiteralPath $dlls[0].FullName -Algorithm SHA256).Hash -ne $dllHash) { throw 'Installed online DLL differs from verified ZIP.' }

$dataRoot = "$root\data-online"
function SeedManifest([string]$base) {
    $items = @(Get-ChildItem -LiteralPath $base -Recurse -Force)
    if ($items | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }) { throw 'Unexpected link in save data.' }
    $items | Where-Object { !$_.PSIsContainer } | ForEach-Object {
        "$($_.FullName.Substring($base.Length + 1))|$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash)"
    } | Sort-Object
}
if (!(Test-Path -LiteralPath $dataRoot)) {
    if ($Action -ne 'Prepare') { throw 'Prepare online data first.' }
    $source = "$root\data\7952987A"
    $stageData = "$dataRoot.stage-" + [Guid]::NewGuid().ToString('N')
    $before = @(SeedManifest $source)
    if (!$before.Count) { throw 'Story data is empty.' }
    New-Item -ItemType Directory -Path "$stageData\7952987A" -Force | Out-Null
    & robocopy $source "$stageData\7952987A" /E /XJ /R:2 /W:2 /COPY:DAT /DCOPY:DAT
    if ($LASTEXITCODE -ge 8) { throw 'Online data copy failed.' }
    if ((Compare-Object $before @(SeedManifest "$stageData\7952987A")) -or (Compare-Object $before @(SeedManifest $source))) { throw 'Online data hash verification failed.' }
    Move-Item -LiteralPath $stageData -Destination $dataRoot
}
if (!(Test-Path -LiteralPath "$dataRoot\7952987A\saves" -PathType Container)) { throw 'Online profile incomplete.' }
if ((Get-Item -LiteralPath $dataRoot -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Online data must not link to story.' }
if (Get-ChildItem -LiteralPath $dataRoot -Recurse -Force | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }) { throw 'Unexpected link in online data.' }
$env:LARP_DATA_DIR = $dataRoot
$env:LARP_MODS_DIR = $mods
$env:LARP_NO_MODS = '0'
Write-Host "Verified ReVIved 0.1.169 | separate save data: $dataRoot"
