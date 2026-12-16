#requires -Version 5.1
<#
.SYNOPSIS
Install the pinned VICE Menu release into a separate story-mode mod profile.
Reuses only the ViceHook DLL from the user's previously trusted installation.
Never copies an xinput proxy or enables mods for online play.
#>
[CmdletBinding()]
param([string]$ViceSource)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$root = Split-Path $repo -Parent
if (Get-Process -Name 'vodka*','larp*','game_scarlett_master' -ErrorAction SilentlyContinue) { throw 'Close the game first.' }
if (!$ViceSource) {
    $old = 'D:\VICTORY-LAB\GIMZZY-V3.0.0\d'
    $found = @(@("$old\mods","$old\bin\mods") | Where-Object {
        (Test-Path -LiteralPath "$_\ViceHook.dll" -PathType Leaf) -and
        (Test-Path -LiteralPath "$_\Kerosene" -PathType Container)
    })
    if ($found.Count -ne 1) { throw 'Specify -ViceSource with the previously working, trusted mods folder containing ViceHook.dll and Kerosene. No unverified hook will be downloaded.' }
    $ViceSource = $found[0]
}
foreach ($name in @('ViceHook.dll','Kerosene')) {
    if (!(Test-Path -LiteralPath "$ViceSource\$name")) { throw "Missing $name in trusted old mod folder." }
}
function Assert-PlainTree([string]$path) {
    $item = Get-Item -LiteralPath $path -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Link not allowed: $path" }
    if ($item.PSIsContainer) {
        foreach ($entry in Get-ChildItem -LiteralPath $path -Force) {
            if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Link not allowed: $($entry.FullName)" }
            if ($entry.PSIsContainer) { Assert-PlainTree $entry.FullName }
        }
    }
}
Assert-PlainTree "$ViceSource\ViceHook.dll"
Assert-PlainTree "$ViceSource\Kerosene"
$dest = "$root\mods\vice"
if (Test-Path -LiteralPath $dest) { throw 'VICE profile already exists; no overwrite performed.' }
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
$work = "$root\temp\vice-$stamp"
$stage = "$root\mods\vice.stage-$stamp"
New-Item -ItemType Directory -Path $work,$stage | Out-Null
$zip = "$work\VICE-Menu-v1.0.0.zip"
$sha = '758B80BEC4DCA066C6A9E8C0E1145295A558321C486716F32886745F13F6764F'
$release = Invoke-RestMethod -Uri 'https://api.github.com/repos/Exanety/vice-menu/releases/tags/v1.0.0' -Headers @{'User-Agent'='VICTORY-NEXUS-R2'}
$assets = @($release.assets | Where-Object name -eq 'VICE-Menu-v1.0.0.zip')
if ($assets.Count -ne 1) { throw 'Pinned VICE release asset missing.' }
$url = [Uri]$assets[0].browser_download_url
if ($url.Scheme -ne 'https' -or $url.Host -ne 'github.com' -or $url.AbsolutePath -notlike '/Exanety/vice-menu/releases/download/v1.0.0/*') { throw 'Unexpected release URL.' }
Invoke-WebRequest -UseBasicParsing -Uri $url.AbsoluteUri -OutFile $zip
if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $sha) { throw 'VICE release SHA256 mismatch. Nothing installed.' }
Expand-Archive -LiteralPath $zip -DestinationPath "$work\unpacked"
$menus = @(Get-ChildItem -LiteralPath "$work\unpacked" -Filter 'Kerosene.asi' -File -Recurse | Where-Object { $_.Directory.Name -eq 'mods' })
if ($menus.Count -ne 1) { throw 'Unexpected VICE archive layout.' }
$packageMods = $menus[0].Directory.FullName
Assert-PlainTree $packageMods
if (!(Test-Path -LiteralPath "$packageMods\Kerosene" -PathType Container)) { throw 'VICE data folder missing.' }
Copy-Item -LiteralPath "$ViceSource\ViceHook.dll" -Destination "$stage\ViceHook.dll"
if ((Get-FileHash "$stage\ViceHook.dll").Hash -ne (Get-FileHash "$ViceSource\ViceHook.dll").Hash) { throw 'Hook copy mismatch.' }
# Preserve prior menu data but do not import previous executable plugins or scripts.
& robocopy "$ViceSource\Kerosene" "$stage\Kerosene" /E /XJ /R:2 /W:2 /COPY:DAT /DCOPY:DAT /XF *.dll *.asi *.exe *.bat *.cmd *.ps1 *.vbs *.js *.lua *.luau
if ($LASTEXITCODE -ge 8) { throw 'Prior VICE settings copy failed.' }
& robocopy "$packageMods\Kerosene" "$stage\Kerosene" /E /XJ /R:2 /W:2 /COPY:DAT /DCOPY:DAT
if ($LASTEXITCODE -ge 8) { throw 'Pinned VICE data copy failed.' }
Copy-Item -LiteralPath $menus[0].FullName -Destination "$stage\Kerosene.asi"
if ((Get-FileHash "$stage\Kerosene.asi").Hash -ne (Get-FileHash $menus[0].FullName).Hash) { throw 'Menu copy mismatch.' }
$backup = "G:\VICTORY-BACKUPS\VICE-PRE-NEXUS-$stamp"
if (!(Test-Path 'G:\')) { throw 'Backup drive G: is required.' }
New-Item -ItemType Directory -Path $backup | Out-Null
Copy-Item -LiteralPath "$ViceSource\ViceHook.dll" -Destination $backup
& robocopy "$ViceSource\Kerosene" "$backup\Kerosene" /E /XJ /R:2 /W:2 /COPY:DAT /DCOPY:DAT
if ($LASTEXITCODE -ge 8) { throw 'Old menu data backup failed.' }
if (Test-Path -LiteralPath "$ViceSource\Kerosene.asi" -PathType Leaf) { Copy-Item -LiteralPath "$ViceSource\Kerosene.asi" -Destination $backup }
Move-Item -LiteralPath $stage -Destination $dest
Write-Host "VICE Menu v1.0.0 staged in $dest (F4, story only)." -ForegroundColor Green
Write-Host "Original menu data backup: $backup"
Write-Host 'Hook compatibility with this build still needs an in-game test. No game was started.'
