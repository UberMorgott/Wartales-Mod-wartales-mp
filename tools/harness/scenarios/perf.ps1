# Follow the party between two verified points on an isolated solo fixture.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Root,
    [Parameter(Mandatory)][int]$FromX,
    [Parameter(Mandatory)][int]$ToX,
    [Parameter(Mandatory)][int]$Y,
    [string]$Inst = 'A',
    [string]$Tag = 'S03'
)

$ErrorActionPreference = 'Stop'
$driver = Join-Path $PSScriptRoot '..\coop.ps1'
$instance = @{ Root = $Root; Inst = $Inst }

function Assert-Position([int]$X) {
    $state = & $driver cmd @instance -Line dump | ConvertFrom-Json
    if ($state.mode -ne 'world.World' -or $state.isMulti -or $state.lobby -or
        $state.isLoading -or $state.pos.Count -ne 2 -or
        [Math]::Abs($state.pos[0] - $X) -gt 1 -or [Math]::Abs($state.pos[1] - $Y) -gt 1) {
        throw "Solo route diverged near $X,$Y"
    }
}

Assert-Position $FromX
& $driver mark @instance -Tag $Tag
try {
    foreach ($x in (@($ToX, $FromX) * 4)) {
        & $driver cmd @instance -Line "walk $x $Y"
        Start-Sleep -Milliseconds 4300
        Assert-Position $x
    }
} finally {
    & $driver mark @instance -Tag stop
}
