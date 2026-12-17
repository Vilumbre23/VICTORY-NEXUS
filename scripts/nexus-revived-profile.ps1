#requires -Version 5.1
# Dot-sourced under the R4 operation lock. Never modifies story data.
$kit = "$root\online\revived-0.1.173-l4.1.22"
$assetName = 'ReVIved-0.1.173-L4.1.22-Multiplayer-Windows.zip'
$zip = Join-Path "$root\online" $assetName
$tag = 'v0.1.173-l4.1.22'
$url = "https://github.com/ReVIvedMP/ReVIved-MP/releases/download/$tag/$assetName"
# Require the publisher's GitHub asset digest, never trust a locally
# calculated hash as the expected value for an unverified download.
# Play may reuse the recorded official digest without a network request.
$proof = "$zip.publisher.json"
# Windows PowerShell 5.1 can otherwise negotiate legacy TLS on older setups.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
if ($Action -eq 'Prepare') {
    $release = Invoke-RestMethod -UseBasicParsing -Uri "https://api.github.com/repos/ReVIvedMP/ReVIved-MP/releases/tags/$tag" -Headers @{Accept='application/vnd.github+json';'User-Agent'='VICTORY-NEXUS'}
    $asset = @($release.assets | Where-Object { $_.name -ceq $assetName -and $_.browser_download_url -ceq $url })
    if ($release.tag_name -cne $tag -or $release.draft -or $asset.Count -ne 1 -or $asset[0].digest -notmatch '^sha256:([0-9a-fA-F]{64})$') {
        throw 'Official hotfix SHA256 unavailable. Refusing to install an unverified update; old kit is preserved.'
    }
    $expected = ([string]$asset[0].digest).Substring(7).ToUpperInvariant()
} else {
    if (!(Test-Path -LiteralPath $proof)) { throw 'Prepare the verified hotfix first.' }
    $record = Get-Content -LiteralPath $proof -Raw | ConvertFrom-Json
    if ($record.tag -cne $tag -or $record.url -cne $url -or $record.sha256 -notmatch '^[0-9a-fA-F]{64}$') { throw 'Invalid publisher verification record.' }
    $expected = $record.sha256.ToUpperInvariant()
}
if ($Action -eq 'Prepare' -and !(Test-Path -LiteralPath $zip)) {
    New-Item -ItemType Directory -Path "$root\online" -Force | Out-Null
    $download = "$zip.download-" + [Guid]::NewGuid().ToString('N')
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $download
    if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $expected) { throw 'ReVIved ZIP SHA256 mismatch.' }
    Move-Item -LiteralPath $download -Destination $zip
}
if (!(Test-Path -LiteralPath $zip) -or (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $expected) { throw 'Verified ReVIved package required. Run Prepare.' }
if ($Action -eq 'Prepare') {
    $tempProof = "$proof.tmp-" + [Guid]::NewGuid().ToString('N')
    [ordered]@{tag=$tag;url=$url;sha256=$expected} | ConvertTo-Json -Compress | Set-Content -LiteralPath $tempProof -Encoding UTF8
    Move-Item -LiteralPath $tempProof -Destination $proof -Force
}
if (!(Test-Path -LiteralPath $kit)) {
    if ($Action -ne 'Prepare') { throw 'Prepare online first.' }
    $stage = "$kit.stage-" + [Guid]::NewGuid().ToString('N')
    Expand-Archive -LiteralPath $zip -DestinationPath $stage
    $launchers = @(Get-ChildItem -LiteralPath $stage -Recurse -File -Filter 'ReVIved-Launcher.exe')
    if ($launchers.Count -ne 1) { throw 'Unexpected ReVIved archive layout.' }
    Move-Item -LiteralPath $launchers[0].Directory.FullName -Destination $kit
}
$mods = "$kit\mods"
foreach ($directory in @("$root\online", $kit, $mods)) {
    if ((Get-Item -LiteralPath $directory -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Unexpected link in online package: $directory"
    }
}
if (Get-ChildItem -LiteralPath $mods -Recurse -Force | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }) {
    throw 'Unexpected link in online mods.'
}
$dlls = @(Get-ChildItem -LiteralPath $mods -File -Force -Filter '*.dll')
if ($dlls.Count -ne 1 -or $dlls[0].Name -ne 'revived-0.1.173-lan.dll' -or @(Get-ChildItem -LiteralPath $mods -File -Force -Filter '*.asi').Count -ne 0) { throw 'Expected one official ReVIved DLL and no ASI.' }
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
    if ((Get-Item -LiteralPath $base -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link at save root.' }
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
Write-Host "Verified ReVIved 0.1.173 | separate save data: $dataRoot"
