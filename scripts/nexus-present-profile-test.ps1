#requires -Version 5.1
$ErrorActionPreference = 'Stop'
$path = Join-Path $PSScriptRoot 'nexus-r4.ps1'
$tokens = $null
$errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors | Out-String) }

# Exercise only the display switch, never the launcher, filesystem, or GPU.
$nodes = $ast.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.IfStatementAst] -and
        $node.Clauses[0].Item1.Extent.Text -like '$ComposedBorderless*'
}, $true)
if ($nodes.Count -ne 2) { throw 'Expected one display guard and one opt-in block.' }
$guard = [scriptblock]::Create($nodes[0].Extent.Text)
$apply = [scriptblock]::Create($nodes[1].Extent.Text)
foreach ($case in @(
    @{ Action = 'Prepare'; Online = $false; Profile = 'Off' },
    @{ Action = 'Play'; Online = $true; Profile = 'Off' },
    @{ Action = 'Play'; Online = $false; Profile = 'Train' },
    @{ Action = 'Play'; Online = $false; Profile = 'Optimize' }
)) {
    $Action = $case.Action
    $Online = $case.Online
    $ProfileGuided = $case.Profile
    $ComposedBorderless = $true
    $blocked = $false
    try { . $guard } catch {
        if ($_.Exception.Message -notlike 'ComposedBorderless is an offline Play-only*') { throw }
        $blocked = $true
    }
    if (!$blocked) { throw "Unexpectedly enabled for $Action/$Online/$ProfileGuided." }
}

$Action = 'Play'
$Online = $false
$ProfileGuided = 'Off'
$previousMode = [Environment]::GetEnvironmentVariable('LARP_DISPLAY_MODE', 'Process')
$previousComposed = [Environment]::GetEnvironmentVariable('LARP_BORDERLESS_COMPOSED', 'Process')
try {
    $env:LARP_DISPLAY_MODE = 'unchanged'
    $env:LARP_BORDERLESS_COMPOSED = 'unchanged'
    $runLabel = 'vice-reflex-off-crowd'
    $ComposedBorderless = $false
    . $guard
    . $apply
    if ($runLabel -ne 'vice-reflex-off-crowd' -or $env:LARP_DISPLAY_MODE -ne 'unchanged' -or
        $env:LARP_BORDERLESS_COMPOSED -ne 'unchanged') { throw 'The default display comparison changed.' }
    $ComposedBorderless = $true
    . $guard
    . $apply
    if ($runLabel -ne 'vice-reflex-off-crowd-composed' -or $env:LARP_DISPLAY_MODE -ne 'borderless' -or
        $env:LARP_BORDERLESS_COMPOSED -ne '1') { throw 'Incorrect composed display profile.' }
} finally {
    [Environment]::SetEnvironmentVariable('LARP_DISPLAY_MODE', $previousMode, 'Process')
    [Environment]::SetEnvironmentVariable('LARP_BORDERLESS_COMPOSED', $previousComposed, 'Process')
}
Write-Host 'NEXUS composed borderless opt-in and default profile passed.'

$recovery = $ast.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.IfStatementAst] -and
        $node.Clauses[0].Item1.Extent.Text -like '$RecoverPresent*'
}, $true)
if ($recovery.Count -ne 2) { throw 'Expected one recovery guard and one opt-in block.' }
$guard = [scriptblock]::Create($recovery[0].Extent.Text)
$apply = [scriptblock]::Create($recovery[1].Extent.Text)
$RecoverPresent = $true
foreach ($case in @(
    @{ Action = 'Prepare'; Online = $false; Profile = 'Off'; Composed = $false },
    @{ Action = 'Play'; Online = $true; Profile = 'Off'; Composed = $false },
    @{ Action = 'Play'; Online = $false; Profile = 'Optimize'; Composed = $false },
    @{ Action = 'Play'; Online = $false; Profile = 'Off'; Composed = $true }
)) {
    $Action = $case.Action
    $Online = $case.Online
    $ProfileGuided = $case.Profile
    $ComposedBorderless = $case.Composed
    $blocked = $false
    try { . $guard } catch {
        if ($_.Exception.Message -notlike 'RecoverPresent is offline Play-only*') { throw }
        $blocked = $true
    }
    if (!$blocked) { throw 'Unexpectedly accepted an incompatible recovery profile.' }
}
$Action = 'Play'
$Online = $false
$ProfileGuided = 'Off'
$ComposedBorderless = $false
$previousRecovery = [Environment]::GetEnvironmentVariable('LARP_NEXUS_PRESENT_RECOVERY', 'Process')
try {
    $env:LARP_NEXUS_PRESENT_RECOVERY = 'unchanged'
    $runLabel = 'vice-reflex-off-crowd'
    $RecoverPresent = $false
    . $guard
    . $apply
    if ($runLabel -ne 'vice-reflex-off-crowd' -or $env:LARP_NEXUS_PRESENT_RECOVERY -ne 'unchanged') {
        throw 'Display recovery unexpectedly changed the baseline.'
    }
    $RecoverPresent = $true
    . $guard
    . $apply
    if ($runLabel -ne 'vice-reflex-off-crowd-present-recovery' -or $env:LARP_NEXUS_PRESENT_RECOVERY -ne '1') {
        throw 'Incorrect Present recovery profile.'
    }
} finally {
    [Environment]::SetEnvironmentVariable('LARP_NEXUS_PRESENT_RECOVERY', $previousRecovery, 'Process')
}
Write-Host 'NEXUS Present recovery opt-in, compatibility and default profile passed.'

$priority = $ast.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.IfStatementAst] -and
        $node.Clauses[0].Item1.Extent.Text -like '$NoSubrenderBoost*'
}, $true)
if ($priority.Count -ne 2) { throw 'Expected one Subrender guard and one opt-in block.' }
$guard = [scriptblock]::Create($priority[0].Extent.Text)
$apply = [scriptblock]::Create($priority[1].Extent.Text)
$NoSubrenderBoost = $true
foreach ($case in @(
    @{ Action = 'Prepare'; Online = $false; Profile = 'Off'; Deferred = '1' },
    @{ Action = 'Play'; Online = $true; Profile = 'Off'; Deferred = '1' },
    @{ Action = 'Play'; Online = $false; Profile = 'Train'; Deferred = '1' },
    @{ Action = 'Play'; Online = $false; Profile = 'Off'; Deferred = '0' }
)) {
    $Action = $case.Action
    $Online = $case.Online
    $ProfileGuided = $case.Profile
    $DeferredLists = $case.Deferred
    $blocked = $false
    try { . $guard } catch {
        if ($_.Exception.Message -notlike 'NoSubrenderBoost requires offline*') { throw }
        $blocked = $true
    }
    if (!$blocked) { throw 'Unexpectedly accepted an incompatible Subrender profile.' }
}
$Action = 'Play'
$Online = $false
$ProfileGuided = 'Off'
$DeferredLists = '1'
$prevPriority = [Environment]::GetEnvironmentVariable('LARP_SUBRENDER_BOOST_PRIORITY', 'Process')
$prevThin = [Environment]::GetEnvironmentVariable('LARP_THIN_PRIORITY', 'Process')
try {
    $env:LARP_SUBRENDER_BOOST_PRIORITY = 'unchanged'
    $env:LARP_THIN_PRIORITY = 'demand'
    $runLabel = 'vice-reflex-off-crowd-present-recovery'
    $NoSubrenderBoost = $false
    . $guard
    . $apply
    if ($env:LARP_SUBRENDER_BOOST_PRIORITY -ne 'unchanged' -or $runLabel -ne 'vice-reflex-off-crowd-present-recovery') {
        throw 'Subrender comparison changed its baseline.'
    }
    $NoSubrenderBoost = $true
    . $guard
    . $apply
    if ($env:LARP_SUBRENDER_BOOST_PRIORITY -ne 'off' -or $env:LARP_THIN_PRIORITY -ne 'demand' -or
        $runLabel -ne 'vice-reflex-off-crowd-present-recovery-subrender-normal') {
        throw 'Subrender comparison changed more than its intended priority.'
    }
} finally {
    [Environment]::SetEnvironmentVariable('LARP_SUBRENDER_BOOST_PRIORITY', $prevPriority, 'Process')
    [Environment]::SetEnvironmentVariable('LARP_THIN_PRIORITY', $prevThin, 'Process')
}
Write-Host 'NEXUS Subrender priority A/B passed.'
