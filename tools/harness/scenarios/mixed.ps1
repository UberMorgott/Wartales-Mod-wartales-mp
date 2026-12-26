# Build a fresh co-op save with the socket SDR guest, then drop and rejoin in battle.
param(
    [ValidatePattern('^save[0-9]+$')][string]$Save = 'save000',
    [switch]$WhatIf
)
. (Join-Path $PSScriptRoot 'release.ps1') -Save $Save -WhatIf:$WhatIf

if (-not $WhatIf) {
    $previous = Get-CurrentRun
    foreach ($i in 'A', 'B') {
        if (-not (Test-Path -LiteralPath "$Root\$i\.wartales-harness" -PathType Leaf)) {
            throw "Missing harness copy $Root\$i"
        }
        if (Get-TrackedProc $previous $i) { throw "Instance $i is already running" }
    }
}

With-Env @{ WARTALES_MP_TEST_SDR = '1' } {
    With-SaveBackup -Insts @('A','B') -Body {
        # A converted solo save has no absent X2 guest blocking LobbyState.canStart.
        Clear-SaveDats "$Root\A\save"
        Clear-SaveDats "$Root\B\save"
        Start-SoloSession
        $solo = Save-CurrentDat
        Stop-Started
        $null = Start-CoopSession $solo
        Wait-Inst 'B' '$s.me -ceq "S02332211"' 15
        [void](Invoke-Cmd 'A' 'give 1')
        $ownsUnit = '$s.me -ceq "S02332211" -and ($s.army | Where-Object { $_.owner -ceq "S02332211" })'
        Wait-Inst 'B' $ownsUnit 30
        $coopFile = Save-CurrentDat
        Stop-Started
        if (-not $WhatIf -and $coopFile -ne "$Save.dat") {
            Copy-Item -LiteralPath "$Root\A\save\$coopFile" -Destination "$Root\A\save\$Save.dat" -Force
        }

        $null = Start-CoopSession $Save
        Wait-Inst 'B' $ownsUnit 30
        $opened = 'sdr-bridge: tunnel \d+ from \d+ to our relay'
        $before = @(Get-LogLines 'A' 'wartales-mp.log' | Select-String -Pattern $opened).Count
        Assert-True ($before -gt 0) 'B joined through the SDR tunnel'

        [void](Invoke-Cmd 'A' 'console battle b RatInvasion')
        foreach ($i in 'A','B') {
            Wait-Inst $i '$s.mode -eq "battle.Battle" -and -not $s.isLoading'
        }
        Wait-Inst 'A' '$s.lobby.code'
        $uid = (Get-Dump 'B').me
        Assert-True ($uid -ceq 'S02332211') 'B entered battle with the SDR player id'
        Kill-Inst 'B'
        Sleep-Step 2
        Start-Inst @('B') -Keep
        [void](Invoke-Cmd 'B' 'join auto')
        Wait-Inst 'B' '$s.game -and $s.hasGameplayStarted -and $s.connectedToHost -and -not $s.isLoading -and $s.mode -eq "battle.Battle"' 180
        $after = @(Get-LogLines 'A' 'wartales-mp.log' | Select-String -Pattern $opened).Count
        Assert-True ($after -gt $before) 'new SDR tunnel after rejoin'
        Assert-True ((Get-Dump 'B').me -ceq $uid) 'B kept its player id after battle rejoin'
        Wait-Inst 'B' $ownsUnit 30
    }
}
if (-not $WhatIf) {
    $errors = @(Test-LogScan $script:CaseRuns $script:CaseInsts)
    if ($errors.Count) { throw ($errors -join [Environment]::NewLine) }
    Write-Host "B rejoined A in battle through a new tunnel. Logs in $(Get-CurrentRun)"
}
