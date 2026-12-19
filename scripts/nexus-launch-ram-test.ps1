#requires -Version 5.1
$ErrorActionPreference = 'Stop'
$path = Join-Path $PSScriptRoot 'nexus-r4.ps1'
$tokens = $null
$errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors | Out-String) }
$definition = $ast.Find({
    param($node)
    $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Wait-NexusLaunchRam'
}, $true)
if (!$definition) { throw 'RAM gate function not found.' }
# Load only the guard; no launcher, backup, filesystem or process operation.
. ([scriptblock]::Create($definition.Extent.Text))

$readings = [System.Collections.Generic.Queue[int]]::new()
$events = [System.Collections.Generic.List[string]]::new()
$read = { $readings.Dequeue() }
$delay = { $events.Add('delay') }
$readings.Enqueue(14336)
Wait-NexusLaunchRam -MinimumMB 14336 -ReadFreeMB $read -Delay $delay
if ($events.Count -ne 0 -or $readings.Count -ne 0) { throw 'No extra checks when RAM is sufficient.' }

$readings.Enqueue(14320)
$readings.Enqueue(14335)
$readings.Enqueue(14358)
Wait-NexusLaunchRam -MinimumMB 14336 -ReadFreeMB $read -Delay $delay
if ($events.Count -ne 2 -or $readings.Count -ne 0) { throw 'Expected two checks before recovery.' }

$events.Clear()
$readings.Enqueue(14335)
$readings.Enqueue(14290)
$readings.Enqueue(14320)
$rejected = $false
try { Wait-NexusLaunchRam -MinimumMB 14336 -Retries 2 -ReadFreeMB $read -Delay $delay }
catch {
    if ($_.Exception.Message -notlike '*14320 MB free, required 14336 MB (initially 14335 MB)*Game remains closed*') { throw }
    $rejected = $true
}
if (!$rejected -or $events.Count -ne 2 -or $readings.Count -ne 0) { throw 'A persistent shortfall must fail at the retry limit.' }
Write-Host 'NEXUS post-backup RAM gate passed: sufficient, recovering, and persistent shortfall.'
