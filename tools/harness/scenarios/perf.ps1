# Fixed input sequence for a warmed, stationary scene with default camera bindings.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Root,
    [string]$Inst = 'A',
    [string]$Tag = 'S03',
    [int]$X = 640,
    [int]$Y = 360
)

$ErrorActionPreference = 'Stop'
$driver = Join-Path $PSScriptRoot '..\coop.ps1'
$instance = @{ Root = $Root; Inst = $Inst }

function Invoke-CameraStep([string]$Action, [hashtable]$Options) {
    $message = & $driver $Action @instance @Options 6>&1
    if ("$message" -notmatch "^$($Inst): $Action ") { throw "camera input failed ($message)" }
}

& $driver mark @instance -Tag $Tag
try {
    foreach ($cycle in 1..4) {
        Invoke-CameraStep key @{ Key = 'D'; Hold = 3000 }
        Invoke-CameraStep wheel @{ X = $X; Y = $Y; Delta = -2 }
        Invoke-CameraStep key @{ Key = 'A'; Hold = 3000 }
        Invoke-CameraStep wheel @{ X = $X; Y = $Y; Delta = 2 }
    }
} finally {
    & $driver mark @instance -Tag stop
}
