# A hosts directly. B joins through the socket SDR wire, drops in battle and
# rejoins the running game with the same player id. Use only the test copies.
param([string]$Save = 'save006')
$ErrorActionPreference = 'Stop'
$c = Join-Path $PSScriptRoot '..\coop.ps1'
$previous = $env:WARTALES_MP_TEST_SDR
$env:WARTALES_MP_TEST_SDR = '1'
try {
    & (Join-Path $PSScriptRoot 'up.ps1') -Save $Save
    $ready = '$s.game -and $s.hasGameplayStarted -and $s.connectedToHost -and -not $s.isLoading'
    & $c wait -Inst B -Until $ready -TimeoutSec 180
    $run = Get-Content -LiteralPath 'D:\WartalesTest\runs\current.txt'
    $log = Join-Path $run 'A\wartales-mp\wartales-mp.log'
    $opened = 'sdr-bridge: tunnel \d+ from \d+ to our relay'
    $before = @(Select-String -LiteralPath $log -Pattern $opened).Count
    if (!$before) { throw 'B did not join through the SDR tunnel' }

    & $c cmd -Inst A -Line 'console battle b RatInvasion'
    & $c wait -Inst A,B -Until '$s.mode -eq "battle.Battle" -and -not $s.isLoading'
    & $c wait -Inst A -Until '$s.lobby.code'
    $uid = (& $c cmd -Inst B -Line dump | ConvertFrom-Json).me
    if ($uid -cne 'S02332211') { throw "Unexpected SDR player id $uid" }
    & $c kill -Inst B
    Start-Sleep -Seconds 2
    & $c start -Keep -Inst B
    & $c cmd -Inst B -Line 'join auto'
    & $c wait -Inst B -Until ($ready + ' -and $s.mode -eq "battle.Battle"') -TimeoutSec 180
    if (@(Select-String -LiteralPath $log -Pattern $opened).Count -le $before) {
        throw 'No new SDR tunnel after rejoin'
    }
    $rejoined = (& $c cmd -Inst B -Line dump | ConvertFrom-Json).me
    if ($rejoined -cne $uid) { throw "B changed player id from $uid to $rejoined" }
    Write-Host "B rejoined A in battle through a new tunnel. Logs in $run"
} finally {
    $env:WARTALES_MP_TEST_SDR = $previous
}
