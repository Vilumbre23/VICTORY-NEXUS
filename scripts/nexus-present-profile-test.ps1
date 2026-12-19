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
