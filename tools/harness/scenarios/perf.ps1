# Follow the party between two points on an isolated save162 fixture.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Root,
    [string]$Inst = 'A',
    [string]$Tag = 'S03'
)

$ErrorActionPreference = 'Stop'
$driver = Join-Path $PSScriptRoot '..\coop.ps1'
$instance = @{ Root = $Root; Inst = $Inst }

function Assert-Position([int]$X) {
    $state = & $driver cmd @instance -Line dump | ConvertFrom-Json
    if ($state.mode -ne 'world.World' -or $state.isLoading -or $state.pos.Count -ne 2 -or
        [Math]::Abs($state.pos[0] - $X) -gt 1 -or [Math]::Abs($state.pos[1] - 364) -gt 1) {
        throw "save162 route diverged near $X,364"
    }
}

Assert-Position 1496
& $driver mark @instance -Tag $Tag
try {
    foreach ($x in 1490,1496,1490,1496,1490,1496,1490,1496) {
        & $driver cmd @instance -Line "walk $x 364"
        Start-Sleep -Milliseconds 4300
        Assert-Position $x
    }
} finally {
    & $driver mark @instance -Tag stop
}
