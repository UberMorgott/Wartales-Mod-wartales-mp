# Release regression cases, background only (docs/coop-harness-plan.md).
#
#   .\tools\harness\scenarios\regress.ps1 [-Case all|chest,rats,...] [-Rounds 2]
#       [-Save save000] [-OpenGL] [-WhatIf] [-Root D:\WartalesTest]
#
# Safe to dot-source for pure helper self-checks (`Get-LootSignature`,
# `Get-ChestCount`, `Get-ChestIndex`, `Get-InvMap`, `Get-InvDelta`) without
# running any case.
#
# chest:      Guest seeds 5 IronOre, puts 3 into camp chest (`put`), host takes
#             3 (`take`); asserts inventory/chest counts on A & B and shim.log
#             `mp: invOp op=5` (B & A) + `mp: invNetAdd.*count=3` (A).
# rats:       RatInvasion fight (`console battle b RatInvasion`), `endturn` by
#             current unit owner for <Rounds> rounds, verifies summons via
#             `There are AvB units`, `console win`, verifies non-empty identical
#             debrief loot on A & B, then exercises two debrief-close paths via
#             NetConfirm (Path 1: A closes, B accepts via `netconfirm`; Path 2:
#             second RatInvasion win + simultaneous A/B `debriefclose`) back to
#             world.World, asserting Path 2 gold & inv deltas match Path 1.
# confession: Camp, trigger pending confession + `talk`, both in world.Confession,
#             save via Save-CurrentDat (never touches fixtures\), stop, cold
#             reload saved .dat: both reach world.camp.CampMode (issue #9).
# reload:     In-game `host <Save>` + `welcome`; guest follows (`reload_route`),
#             A `> Join` count increases, B logs `mp: reload: connecting to the
#             server id this game joined by`.
# reconnect:  Freeze B 135s past host relay's 120s idle timeout, thaw B; B logs
#             `mp: reconnect: connection to the host lost, rejoining` and
#             rejoins, A wartales-mp.log has `relay: client cid <n> gone`
#             followed by `relay: client connected (cid <n>)`.

[CmdletBinding()]
param(
    [ValidateScript({
        $valid = @('all', 'chest', 'rats', 'confession', 'reload', 'reconnect')
        foreach ($item in ($_ -split ',')) {
            if ($item -notin $valid) { throw "Invalid case '$item'. Allowed: $($valid -join ', ')" }
        }
        $true
    })]
    [string[]]$Case = @('all'),
    [ValidateRange(1, 50)]
    [int]$Rounds = 2,
    [string]$Save = 'save000',
    [switch]$OpenGL,
    [switch]$WhatIf,
    [string]$Root = 'D:\WartalesTest'
)

$ErrorActionPreference = 'Stop'

# Capture before dot-sourcing release.ps1, whose param() overwrites $Case.
$requestedCases = @($Case | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
if ($requestedCases -contains 'all') {
    $requestedCases = @('chest', 'rats', 'confession', 'reload', 'reconnect')
}
$requestedRounds = $Rounds

. (Join-Path $PSScriptRoot 'release.ps1') -Save $Save -OpenGL:$OpenGL -WhatIf:$WhatIf -Root $Root
$script:TmpDir = "D:\TMP\temp\wmp-regress-$PID"

# --- Pure / testable helpers ---

function Get-ChestCount($Dump, [string]$Kind) {
    if (-not $Dump) { return 0 }
    return Get-InvCount ([pscustomobject]@{ inv = $Dump.chestItems }) $Kind
}

function Get-ChestIndex($Dump, [string]$Kind) {
    if (-not $Dump) { return -1 }
    return Get-InvIndex ([pscustomobject]@{ inv = $Dump.chestItems }) $Kind
}

function Get-LootSignature([string]$Loot) {
    if (-not $Loot) { return '' }
    $items = [System.Collections.Generic.List[string]]::new()
    foreach ($m in [regex]::Matches($Loot, '\{([^{}]*)\}')) {
        $body = $m.Groups[1].Value
        if ($body -match '\bk\s*:\s*([^,\s}]+)') {
            $k = $Matches[1]
            $cnt = if ($body -match '\bcount\s*:\s*(\d+)') { [int]$Matches[1] } else { 1 }
            $items.Add("${k}=${cnt}")
        }
    }
    if ($items.Count -eq 0) { return '' }
    $items.Sort([StringComparer]::Ordinal)
    return ($items -join ';')
}

function Get-InvMap($Dump) {
    $map = [hashtable]::new([StringComparer]::Ordinal)
    if (-not $Dump -or -not $Dump.inv) { return $map }
    foreach ($m in [regex]::Matches([string]$Dump.inv, '\{([^{}]*)\}')) {
        $body = $m.Groups[1].Value
        if ($body -match '\bk\s*:\s*([^:,\s}]+)') {
            $k = $Matches[1]
            $cnt = if ($body -match '\bcount\s*:\s*(\d+)') { [int]$Matches[1] } else { 1 }
            $map[$k] = $(if ($map.ContainsKey($k)) { $map[$k] } else { 0 }) + $cnt
        }
    }
    return $map
}

function Get-InvDelta($Before, $After) {
    $keys = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    if ($Before) { foreach ($k in $Before.Keys) { [void]$keys.Add([string]$k) } }
    if ($After)  { foreach ($k in $After.Keys)  { [void]$keys.Add([string]$k) } }
    $sorted = [System.Collections.Generic.List[string]]::new($keys)
    $sorted.Sort([StringComparer]::Ordinal)
    $parts = [System.Collections.Generic.List[string]]::new()
    foreach ($k in $sorted) {
        $b = if ($Before -and $Before.ContainsKey($k)) { [int]$Before[$k] } else { 0 }
        $a = if ($After -and $After.ContainsKey($k)) { [int]$After[$k] } else { 0 }
        $d = $a - $b
        if ($d -ne 0) { $parts.Add("${k}:${d}") }
    }
    return ($parts -join ';')
}

# --- Regression Cases ---

$script:RegressCases = [ordered]@{
    'chest' = {
        With-SaveBackup {
            Seed-Save $Save
            $null = Start-CoopSession $Save
            Wait-Inst 'A' '$null -ne $s.chestItems' 60
            Wait-Inst 'B' '$null -ne $s.chestItems' 60

            $aShimOff = Get-LogCount 'A' 'shim.log'
            $bShimOff = Get-LogCount 'B' 'shim.log'
            $sa0 = Get-Dump 'A'; $sb0 = Get-Dump 'B'
            $aBase = if ($WhatIf) { 0 } else { Get-InvCount $sa0 'IronOre' }
            $bBase = if ($WhatIf) { 0 } else { Get-InvCount $sb0 'IronOre' }
            $cBase = if ($WhatIf) { 0 } else { Get-ChestCount $sa0 'IronOre' }

            [void](Invoke-Cmd 'B' 'console item IronOre 5')
            if ($WhatIf) {
                Write-Host "[WhatIf] wait B inv IronOre == $($bBase + 5)"
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'IronOre') -ne ($bBase + 5)) {
                    Start-Sleep -Seconds 1
                }
                $bSeeded = Get-InvCount (Get-Dump 'B') 'IronOre'
                Assert-True ($bSeeded -eq ($bBase + 5)) "chest: B seeded 5 IronOre (expected $($bBase + 5), got $bSeeded)"
            }

            $idxB = if ($WhatIf) { 0 } else { Get-InvIndex (Get-Dump 'B') 'IronOre' }
            Assert-True ($idxB -ge 0) 'chest: B IronOre slot found'
            $ack = Invoke-Cmd 'B' "put $idxB 3"
            Assert-True ($ack -match '^ok\b') "chest: B put returned ok (got '$ack')"
            if ($WhatIf) {
                Write-Host "[WhatIf] wait A & B chestItems IronOre == $($cBase + 3) and B inv IronOre == $($bBase + 2)"
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                do {
                    $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
                    $ok = ((Get-ChestCount $sa 'IronOre') -eq ($cBase + 3)) -and
                          ((Get-ChestCount $sb 'IronOre') -eq ($cBase + 3)) -and
                          ((Get-InvCount $sb 'IronOre') -eq ($bBase + 2))
                    if (-not $ok) { Start-Sleep -Seconds 1 }
                } while (-not $ok -and (Get-Date) -lt $deadline)
                Assert-True ((Get-ChestCount $sa 'IronOre') -eq ($cBase + 3) -and (Get-ChestCount $sb 'IronOre') -eq ($cBase + 3)) `
                    "chest: A & B chestItems gained 3 IronOre (expected $($cBase + 3), A=$(Get-ChestCount $sa 'IronOre'), B=$(Get-ChestCount $sb 'IronOre'))"
                Assert-True ((Get-InvCount $sb 'IronOre') -eq ($bBase + 2)) `
                    "chest: B inv lost 3 IronOre (expected $($bBase + 2), got $(Get-InvCount $sb 'IronOre'))"
            }

            $idxC = if ($WhatIf) { 0 } else { Get-ChestIndex (Get-Dump 'A') 'IronOre' }
            Assert-True ($idxC -ge 0) 'chest: A chest IronOre slot found'
            $ack = Invoke-Cmd 'A' "take $idxC 3"
            Assert-True ($ack -match '^ok\b') "chest: A take returned ok (got '$ack')"
            if ($WhatIf) {
                Write-Host "[WhatIf] wait A inv IronOre == $($aBase + 3) and A & B chestItems IronOre == $cBase"
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                do {
                    $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
                    $ok = ((Get-InvCount $sa 'IronOre') -eq ($aBase + 3)) -and
                          ((Get-ChestCount $sa 'IronOre') -eq $cBase) -and
                          ((Get-ChestCount $sb 'IronOre') -eq $cBase)
                    if (-not $ok) { Start-Sleep -Seconds 1 }
                } while (-not $ok -and (Get-Date) -lt $deadline)
                Assert-True ((Get-InvCount $sa 'IronOre') -eq ($aBase + 3)) `
                    "chest: A inv gained 3 IronOre (expected $($aBase + 3), got $(Get-InvCount $sa 'IronOre'))"
                Assert-True ((Get-ChestCount $sa 'IronOre') -eq $cBase -and (Get-ChestCount $sb 'IronOre') -eq $cBase) `
                    "chest: A & B chestItems returned to $cBase (A=$(Get-ChestCount $sa 'IronOre'), B=$(Get-ChestCount $sb 'IronOre'))"
            }

            # shim.log reaches the disk later than the ack: poll.
            $deadline = (Get-Date).AddSeconds(10)
            do {
                $bDelta = (Get-LogLines 'B' 'shim.log' $bShimOff) -join "`n"
                $aDelta = (Get-LogLines 'A' 'shim.log' $aShimOff) -join "`n"
                $ok = $WhatIf -or ($bDelta -match 'mp: invOp op=5' -and $aDelta -match 'mp: invOp op=5' -and $aDelta -match 'mp: invNetAdd.*count=3')
                if (-not $ok) { Start-Sleep -Milliseconds 500 }
            } while (-not $ok -and (Get-Date) -lt $deadline)
            Assert-True ($bDelta -match 'mp: invOp op=5') 'chest: B shim.log has mp: invOp op=5'
            Assert-True ($aDelta -match 'mp: invOp op=5') 'chest: A shim.log has mp: invOp op=5'
            Assert-True ($aDelta -match 'mp: invNetAdd.*count=3') 'chest: A shim.log has mp: invNetAdd count=3'
        }
    }

    'rats' = {
        With-SaveBackup {
            Seed-Save $Save
            $null = Start-CoopSession $Save
            $aShimOff = Get-LogCount 'A' 'shim.log'
            $bSkip = Get-LogCount 'B' 'shim.log'
            $aMe = if ($WhatIf) { 'X1' } else { [string](Get-Dump 'A').me }
            $bMe = if ($WhatIf) { 'X2' } else { [string](Get-Dump 'B').me }

            [void](Invoke-Cmd 'A' 'console battle b RatInvasion')
            Wait-Inst 'A' '$s.mode -eq "battle.Battle" -and -not $s.isLoading' 90
            Wait-Inst 'B' '$s.mode -eq "battle.Battle" -and -not $s.isLoading' 90

            $round = 0
            if ($WhatIf) {
                Write-Host "[WhatIf] battle loop: dismiss tutorial, endturn by player owner on isPlayerTurn until round >= $requestedRounds"
                $round = $requestedRounds
            } else {
                $first = ''; $seenOther = $false
                for ($k = 0; $k -lt 120 -and $round -lt $requestedRounds; $k++) {
                    foreach ($i in 'A', 'B') { [void](Invoke-Cmd $i 'tutorial' -AllowFail) }
                    $j = Get-Dump 'A'
                    Assert-True ($j.mode -eq 'battle.Battle') "rats: left battle.Battle early (mode='$($j.mode)')"
                    $cu = if ($j.battle) { $j.battle.currentUnit } else { $null }
                    if ($j.battle -and $j.battle.isPlayerTurn -eq $true -and $cu) {
                        $owner = [string]$cu.owner
                        $who = if ($aMe -and $owner -eq $aMe) { 'A' } elseif ($bMe -and $owner -eq $bMe) { 'B' } else { $null }
                        if ($who) {
                            $unitKey = "${owner}:$($cu.name)"
                            if (-not $first) {
                                $first = $unitKey
                            } elseif ($unitKey -ne $first) {
                                $seenOther = $true
                            } elseif ($seenOther) {
                                $round++
                                $seenOther = $false
                            }
                            if ($round -lt $requestedRounds) {
                                [void](Invoke-Cmd $who 'endturn' -AllowFail)
                            }
                        }
                    }
                    if ($round -lt $requestedRounds) { Start-Sleep -Seconds 5 }
                }
            }
            Assert-True ($round -ge $requestedRounds) "rats: completed $requestedRounds rounds (got $round)"

            $foes = @()
            foreach ($ln in (Get-LogLines 'A' 'shim.log' $aShimOff)) {
                if ($ln -match 'There are (\d+)v(\d+) units') { $foes += [int]$Matches[2] }
            }
            $maxFoes = if ($foes.Count -gt 0) { ($foes | Measure-Object -Maximum).Maximum } else { 0 }
            Assert-True ($foes.Count -ge 2) "rats: A shim.log has >=2 'There are AvB units' lines (got $($foes.Count))"
            Assert-True ($foes.Count -ge 2 -and $maxFoes -gt $foes[0]) `
                "rats: summons increased foe count (initial=$($foes[0]), max=$maxFoes)"

            [void](Invoke-Cmd 'A' 'console win')
            Wait-Inst 'A' '([string]$s.gwins -match "ui\.win\.Debrief") -and ($null -ne $s.loot) -and -not $s.isLoading' 90
            Wait-Inst 'B' '([string]$s.gwins -match "ui\.win\.Debrief") -and ($null -ne $s.loot) -and -not $s.isLoading' 90

            $bLockBlocks = @((Get-LogLines 'B' 'shim.log' $bSkip) | Where-Object { $_ -match 'mp: lock: end turn blocked' })
            Assert-True ($bLockBlocks.Count -eq 0) "rats: B shim.log has no 'mp: lock: end turn blocked' (got $($bLockBlocks.Count))"

            $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
            $sigA = if ($WhatIf) { 'DRY=1' } else { Get-LootSignature ([string]$sa.loot) }
            $sigB = if ($WhatIf) { 'DRY=1' } else { Get-LootSignature ([string]$sb.loot) }
            Assert-True ([bool]$sigA) "rats: debrief loot non-empty (raw='$($sa.loot)')"
            Assert-True ($sigA -ceq $sigB) "rats: A & B debrief loot identical (A='$sigA', B='$sigB')"

            # Path 1 (main path): only A closes Debrief -> NetConfirm opens on A & B -> B accepts via netconfirm
            $p1BeforeA = Get-Dump 'A'; $p1BeforeB = Get-Dump 'B'
            $p1BeforeInvA = Get-InvMap $p1BeforeA
            $p1BeforeInvB = Get-InvMap $p1BeforeB

            $ackA = Invoke-Cmd 'A' 'debriefclose'
            Assert-True ($ackA -match '^ok\b') "rats(path1): A debriefclose returned ok (got '$ackA')"
            Wait-Inst 'A' '([string]$s.gwins -match "ui\.win\.NetConfirm")' 20
            Wait-Inst 'B' '([string]$s.gwins -match "ui\.win\.NetConfirm")' 20
            $ackB = Invoke-Cmd 'B' 'netconfirm'
            Assert-True ($ackB -match '^ok\b') "rats(path1): B netconfirm returned ok (got '$ackB')"
            if ($WhatIf) {
                Write-Host "[WhatIf] if A still has ui.win.NetConfirm in gwins: cmd A 'netconfirm' -AllowFail"
            } elseif ([string](Get-Dump 'A').gwins -match 'ui\.win\.NetConfirm') {
                [void](Invoke-Cmd 'A' 'netconfirm' -AllowFail)
            }
            Wait-Inst 'A' '$s.mode -eq "world.World" -and -not $s.isLoading -and ([string]$s.gwins -notmatch "ui\.win\.(Debrief|NetConfirm)")' 60
            Wait-Inst 'B' '$s.mode -eq "world.World" -and -not $s.isLoading -and ([string]$s.gwins -notmatch "ui\.win\.(Debrief|NetConfirm)")' 60

            $p1AfterA = Get-Dump 'A'; $p1AfterB = Get-Dump 'B'
            $p1GoldDeltaA = if ($WhatIf) { 0 } else { [int]$p1AfterA.gold - [int]$p1BeforeA.gold }
            $p1GoldDeltaB = if ($WhatIf) { 0 } else { [int]$p1AfterB.gold - [int]$p1BeforeB.gold }
            $p1InvDeltaA  = Get-InvDelta $p1BeforeInvA (Get-InvMap $p1AfterA)
            $p1InvDeltaB  = Get-InvDelta $p1BeforeInvB (Get-InvMap $p1AfterB)

            # Path 2 (simultaneous close by A and B): second RatInvasion win, immediate A + B debriefclose
            [void](Invoke-Cmd 'A' 'console battle b RatInvasion')
            Wait-Inst 'A' '$s.mode -eq "battle.Battle" -and -not $s.isLoading' 90
            Wait-Inst 'B' '$s.mode -eq "battle.Battle" -and -not $s.isLoading' 90
            foreach ($i in 'A', 'B') { [void](Invoke-Cmd $i 'tutorial' -AllowFail) }
            [void](Invoke-Cmd 'A' 'console win')
            Wait-Inst 'A' '([string]$s.gwins -match "ui\.win\.Debrief") -and ($null -ne $s.loot) -and -not $s.isLoading' 60
            Wait-Inst 'B' '([string]$s.gwins -match "ui\.win\.Debrief") -and ($null -ne $s.loot) -and -not $s.isLoading' 60

            $p2BeforeA = Get-Dump 'A'; $p2BeforeB = Get-Dump 'B'
            $p2BeforeInvA = Get-InvMap $p2BeforeA
            $p2BeforeInvB = Get-InvMap $p2BeforeB

            $ackA2 = Invoke-Cmd 'A' 'debriefclose'
            $ackB2 = Invoke-Cmd 'B' 'debriefclose'
            Assert-True ($ackA2 -match '^ok\b' -and $ackB2 -match '^ok\b') `
                "rats(path2): simultaneous debriefclose returned ok on A ('$ackA2') and B ('$ackB2')"

            $sawNetConfirm = $WhatIf.IsPresent
            $ncOk = $WhatIf.IsPresent
            if ($WhatIf) {
                Write-Host '[WhatIf] wait up to 20s for A or B ui.win.NetConfirm in gwins; loop up to 12x (2s) clicking netconfirm on whichever has it'
            } else {
                $deadline = (Get-Date).AddSeconds(20)
                while ((Get-Date) -lt $deadline) {
                    $da = Get-Dump 'A'; $db = Get-Dump 'B'
                    if (([string]$da.gwins -match 'ui\.win\.NetConfirm') -or ([string]$db.gwins -match 'ui\.win\.NetConfirm')) {
                        $sawNetConfirm = $true
                        break
                    }
                    Start-Sleep -Seconds 1
                }
                for ($iter = 0; $sawNetConfirm -and $iter -lt 12; $iter++) {
                    $da = Get-Dump 'A'; $db = Get-Dump 'B'
                    $aHas = ([string]$da.gwins -match 'ui\.win\.NetConfirm')
                    $bHas = ([string]$db.gwins -match 'ui\.win\.NetConfirm')
                    if (-not $aHas -and -not $bHas) { break }
                    if ($aHas) {
                        $r = Invoke-Cmd 'A' 'netconfirm' -AllowFail
                        if ($r -match '^ok\b') { $ncOk = $true }
                    }
                    if ($bHas) {
                        $r = Invoke-Cmd 'B' 'netconfirm' -AllowFail
                        if ($r -match '^ok\b') { $ncOk = $true }
                    }
                    Start-Sleep -Seconds 2
                }
            }
            Assert-True $sawNetConfirm 'rats(path2): A or B opened ui.win.NetConfirm after simultaneous debriefclose'
            Assert-True $ncOk 'rats(path2): at least one netconfirm click returned ok'
            Wait-Inst 'A' '$s.mode -eq "world.World" -and -not $s.isLoading -and ([string]$s.gwins -notmatch "ui\.win\.(Debrief|NetConfirm)")' 60
            Wait-Inst 'B' '$s.mode -eq "world.World" -and -not $s.isLoading -and ([string]$s.gwins -notmatch "ui\.win\.(Debrief|NetConfirm)")' 60

            $p2AfterA = Get-Dump 'A'; $p2AfterB = Get-Dump 'B'
            $p2GoldDeltaA = if ($WhatIf) { 0 } else { [int]$p2AfterA.gold - [int]$p2BeforeA.gold }
            $p2GoldDeltaB = if ($WhatIf) { 0 } else { [int]$p2AfterB.gold - [int]$p2BeforeB.gold }
            $p2InvDeltaA  = Get-InvDelta $p2BeforeInvA (Get-InvMap $p2AfterA)
            $p2InvDeltaB  = Get-InvDelta $p2BeforeInvB (Get-InvMap $p2AfterB)

            Assert-True ($p2GoldDeltaA -eq $p1GoldDeltaA) "rats(path2): A gold delta matches path1 (path1=$p1GoldDeltaA, path2=$p2GoldDeltaA)"
            Assert-True ($p2GoldDeltaB -eq $p1GoldDeltaB) "rats(path2): B gold delta matches path1 (path1=$p1GoldDeltaB, path2=$p2GoldDeltaB)"
            Assert-True ($p2InvDeltaA -ceq $p1InvDeltaA) "rats(path2): A inv delta matches path1 (path1='$p1InvDeltaA', path2='$p2InvDeltaA')"
            Assert-True ($p2InvDeltaB -ceq $p1InvDeltaB) "rats(path2): B inv delta matches path1 (path1='$p1InvDeltaB', path2='$p2InvDeltaB')"
        }
    }

    'confession' = {
        With-SaveBackup {
            Seed-Save $Save
            $null = Start-CoopSession $Save
            [void](Invoke-Cmd 'A' 'camp')
            Wait-Inst 'A' '$s.mode -eq "world.camp.CampMode" -and -not $s.isLoading' 60
            Wait-Inst 'B' '$s.mode -eq "world.camp.CampMode" -and -not $s.isLoading' 60
            foreach ($i in 'A', 'B') { [void](Invoke-Cmd $i 'tutorial' -AllowFail) }

            $confTriggered = ''
            if ($WhatIf) {
                Write-Host '[WhatIf] try console confession (ConfessionHate, ConfessionFriendlyFire, ConfessionRandom1, ConfessionLevelUp) + talk until ok'
                $confTriggered = 'ConfessionHate'
            } else {
                foreach ($id in 'ConfessionHate', 'ConfessionFriendlyFire', 'ConfessionRandom1', 'ConfessionLevelUp') {
                    [void](Invoke-Cmd 'A' "console confession $id" -AllowFail)
                    Start-Sleep -Seconds 2
                    $ack = Invoke-Cmd 'A' 'talk' -AllowFail
                    if ($ack -match '^ok\b') {
                        $confTriggered = $id
                        break
                    }
                }
            }
            Assert-True ([bool]$confTriggered) 'confession: triggered one of ConfessionHate/ConfessionFriendlyFire/ConfessionRandom1/ConfessionLevelUp'
            Wait-Inst 'A' '$s.mode -eq "world.Confession" -and -not $s.isLoading' 60
            Wait-Inst 'B' '$s.mode -eq "world.Confession" -and -not $s.isLoading' 60

            $saved = Save-CurrentDat 'A'
            Assert-True ([bool]$saved -and $saved -match '\.dat$') "confession: saved .dat found (got '$saved')"
            Stop-Started

            # Start-CoopSession does not call Seed-Save, so A\save\$saved is preserved for cold reload.
            $null = Start-CoopSession ($saved -replace '\.dat$', '')
            Wait-Inst 'A' '$s.mode -eq "world.camp.CampMode" -and -not $s.isLoading' 60
            Wait-Inst 'B' '$s.mode -eq "world.camp.CampMode" -and -not $s.isLoading -and $s.connectedToHost' 60
        }
    }

    'reload' = {
        With-SaveBackup {
            Seed-Save $Save
            $null = Start-CoopSession $Save
            $aJoinBefore = @((Get-LogLines 'A' 'shim.log') | Where-Object { $_ -match '> Join' }).Count
            $bShimOff = Get-LogCount 'B' 'shim.log'

            [void](Invoke-Cmd 'A' "host $Save")
            # Let the old Game tear down so Wait-Inst does not match stale pre-reload state.json.
            Sleep-Step 20
            Wait-Inst 'A' '$s.game -and $s.hasGameplayStarted' 180
            Sleep-Step 5
            [void](Invoke-Cmd 'A' 'welcome' -AllowFail)
            Wait-Inst 'A' '$s.game -and $s.hasGameplayStarted -and -not $s.isLoading' 120
            Wait-Inst 'B' '$s.game -and $s.hasGameplayStarted -and $s.connectedToHost -and -not $s.isLoading' 120

            $bDelta = (Get-LogLines 'B' 'shim.log' $bShimOff) -join "`n"
            Assert-True ($bDelta -match 'mp: reload: connecting to the server id this game joined by') `
                'reload: B shim.log recorded reload_route message'
            $aJoinAfter = @((Get-LogLines 'A' 'shim.log') | Where-Object { $_ -match '> Join' }).Count
            Assert-True ($aJoinAfter -gt $aJoinBefore) "reload: A '> Join' count increased ($aJoinBefore -> $aJoinAfter)"
        }
    }

    'reconnect' = {
        With-SaveBackup {
            Seed-Save $Save
            $null = Start-CoopSession $Save
            $bShimOff = Get-LogCount 'B' 'shim.log'
            $aMpOff = Get-LogCount 'A' 'wartales-mp.log'

            Freeze-Inst 'B'
            try {
                Sleep-Step 135
            } finally {
                Thaw-Inst 'B'
            }

            if ($WhatIf) {
                Write-Host '[WhatIf] poll up to 150s for B shim.log "mp: reconnect: connection to the host lost, rejoining"'
            } else {
                $deadline = (Get-Date).AddSeconds(150)
                $sawLost = $false
                while ((Get-Date) -lt $deadline) {
                    if (((Get-LogLines 'B' 'shim.log' $bShimOff) -join "`n") -match 'mp: reconnect: connection to the host lost, rejoining') {
                        $sawLost = $true
                        break
                    }
                    Start-Sleep -Seconds 3
                }
                Assert-True $sawLost 'reconnect: B shim.log recorded "mp: reconnect: connection to the host lost, rejoining"'
            }

            Wait-Inst 'B' '$s.game -and $s.hasGameplayStarted -and $s.connectedToHost -and -not $s.isLoading' 150

            $aNewLines = @(Get-LogLines 'A' 'wartales-mp.log' $aMpOff)
            $goneIdx = -1; $connIdx = -1
            for ($idx = 0; $idx -lt $aNewLines.Count; $idx++) {
                if ($goneIdx -lt 0 -and $aNewLines[$idx] -match 'relay: client cid \d+ gone') {
                    $goneIdx = $idx
                } elseif ($goneIdx -ge 0 -and $aNewLines[$idx] -match 'relay: client connected \(cid \d+') {
                    $connIdx = $idx
                    break
                }
            }
            Assert-True ($goneIdx -ge 0) 'reconnect: A wartales-mp.log recorded "relay: client cid <n> gone"'
            Assert-True ($connIdx -gt $goneIdx) 'reconnect: A wartales-mp.log recorded "relay: client connected (cid <n>)" after gone'
        }
    }
}

# --- Main runner (skipped when dot-sourced) ---

if ($MyInvocation.InvocationName -ne '.') {
    if ($WhatIf) {
        Write-Host "[WhatIf] skip startup guard (Root=$Root, OpenGL=$($OpenGL.IsPresent))"
    } else {
        $absRoot = [IO.Path]::GetFullPath($Root, $PWD.ProviderPath)
        if ($absRoot -match '\\steamapps\\') { throw "Refusing Steam install root: $absRoot" }
        if (-not (Test-Path -LiteralPath (Join-Path $absRoot 'A\.wartales-harness'))) {
            throw "$absRoot\A\.wartales-harness missing (run tools\harness\setup.ps1)"
        }
    }

    $results = [System.Collections.Generic.List[object]]::new()
    try {
        foreach ($c in $requestedCases) {
            Write-Host "=== Case: $c ==="
            $script:StartedInsts.Clear()
            $script:FrozenInsts.Clear()
            $script:CaseRuns.Clear()
            $script:CaseInsts.Clear()
            $status = if ($WhatIf) { 'DRY-RUN' } else { 'PASS' }
            $detail = if ($WhatIf) { 'dry-run' } else { 'ok' }
            try {
                $ret = & $script:RegressCases[$c]
                if ($ret -is [hashtable] -and $ret.Status) {
                    $status = $ret.Status
                    $detail = $ret.Detail
                }
            } catch {
                $status = 'FAIL'
                $detail = $_.Exception.Message
            } finally {
                Stop-Started
            }
            if ($WhatIf) {
                Write-Host "[WhatIf] Test-LogScan ($c): shim.log + wartales-mp.log + wartales-mp.log.1"
            } elseif ($status -ne 'SKIP' -and $script:CaseRuns.Count -gt 0 -and $script:CaseInsts.Count -gt 0) {
                $hits = @(Test-LogScan @($script:CaseRuns) @($script:CaseInsts))
                if ($hits.Count -gt 0) {
                    $hitMsg = "log errors ($($hits.Count)): " + (($hits | Select-Object -First 3) -join ' ; ')
                    $status = 'FAIL'
                    $detail = if ($detail -and $detail -ne 'ok') { "$detail | $hitMsg" } else { $hitMsg }
                }
            }
            $results.Add([pscustomobject]@{ Case = $c; Status = $status; Detail = $detail })
        }
    } finally {
        if (-not $WhatIf -and (Test-Path -LiteralPath $script:TmpDir) -and
            -not (Get-ChildItem -LiteralPath $script:TmpDir -Filter 'save-bak-*')) {
            Remove-DirSafe $script:TmpDir 'D:\TMP\temp'
        }
    }

    Write-Host ''
    $wCase = [Math]::Max(4, ($results | ForEach-Object { $_.Case.Length } | Measure-Object -Maximum).Maximum)
    $wStat = [Math]::Max(7, ($results | ForEach-Object { $_.Status.Length } | Measure-Object -Maximum).Maximum)
    $fmt = "{0,-$wCase}  {1,-$wStat}  {2}"
    Write-Host ($fmt -f 'Case', 'Status', 'Detail')
    Write-Host ($fmt -f ('-' * $wCase), ('-' * $wStat), ('-' * 6))
    foreach ($r in $results) {
        Write-Host ($fmt -f $r.Case, $r.Status, $r.Detail)
    }

    if ($results | Where-Object { $_.Status -eq 'FAIL' }) { exit 1 }
    exit 0
}
