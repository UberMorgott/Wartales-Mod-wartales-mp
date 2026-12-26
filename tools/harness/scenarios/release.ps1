# Automated release verification checklist (background-only harness verbs, no mouse input).
#
#   .\tools\harness\scenarios\release.ps1 [-Case up,i17,...] [-OpenGL] [-WhatIf]
#       [-Root D:\WartalesTest] [-Save save000] [-FiefSave <path>] [-SoloSave <path>]
#
# Safe to dot-source for pure helper self-checks (`Test-LogScan`, `Get-InvCount`,
# `Get-InvIndex`, `New-DamagedSaveSet`, `Assert-FiefMatch`) without running any case.

[CmdletBinding()]
param(
    # ValidateScript + comma split: `pwsh -File ... -Case i17,solo` passes one string instead of string[]
    [ValidateScript({
        $valid = @('up','codes','i17','punch','i13','inventory','session','host-after-guest','saves','fief','solo')
        foreach ($item in ($_ -split ',')) {
            if ($item -notin $valid) { throw "Invalid case '$item'. Allowed: $($valid -join ', ')" }
        }
        $true
    })]
    [string[]]$Case = @('up','codes','i17','punch','i13','inventory','session','host-after-guest','saves','fief','solo'),
    [switch]$OpenGL,
    [switch]$WhatIf,
    [string]$Root = 'D:\WartalesTest',
    [string]$Save = 'save000',
    [string]$FiefSave = '',
    [string]$SoloSave = ''
)

$ErrorActionPreference = 'Stop'
$Case = @($Case | ForEach-Object { $_ -split ',' } | Where-Object { $_ })

$script:Coop = Join-Path (Split-Path -Parent $PSScriptRoot) 'coop.ps1'
$script:TmpDir = "D:\TMP\temp\wmp-relchk-$PID"
$script:StartedInsts = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
$script:FrozenInsts  = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
$script:CaseRuns     = [System.Collections.Generic.List[string]]::new()
$script:CaseInsts    = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)

$script:FatalPatterns = @(
    'Access violation'
    'Null access'
    "Can't register"
    'skipped:'
    'harness: error'
    'mp: fief effects flush failed:'
    'net: .*not started'
)

$script:LogAllowlist = @(
    # Startup patcher log in shim.log naming the vanilla null-access bug it patched (cf. regress.ps1)
    'tips: patched .*null access'
)
# Note: "can't invite a non steam user to a steam lobby" is expected on harness X<n> UIDs
# and does not match any of the 5 fatal patterns above.

# --- Pure / testable helpers ---

function Assert-True($Cond, [string]$Msg) {
    if ($WhatIf) {
        Write-Host "[WhatIf] assert: $Msg"
        return
    }
    if (-not $Cond) { throw "ASSERT: $Msg" }
}

function Get-InvCount($Dump, [string]$Kind) {
    if (-not $Dump -or -not $Dump.inv) { return 0 }
    [int]$sum = 0
    foreach ($m in [regex]::Matches([string]$Dump.inv, '\{([^{}]*)\}')) {
        $body = $m.Groups[1].Value
        if ($body -match '\bk\s*:\s*([^:,\s}]+)' -and $Matches[1] -eq $Kind) {
            if ($body -match '\bcount\s*:\s*(\d+)') { $sum += [int]$Matches[1] } else { $sum += 1 }
        }
    }
    return $sum
}

function Get-InvIndex($Dump, [string]$Kind) {
    if (-not $Dump -or -not $Dump.inv) { return -1 }
    $ms = [regex]::Matches([string]$Dump.inv, '\{([^{}]*)\}')
    for ($i = 0; $i -lt $ms.Count; $i++) {
        $body = $ms[$i].Groups[1].Value
        if ($body -match '\bk\s*:\s*([^:,\s}]+)' -and $Matches[1] -eq $Kind) { return $i }
    }
    return -1
}

function Get-InvSlotCount($Dump, [int]$Index) {
    if (-not $Dump -or -not $Dump.inv -or $Index -lt 0) { return 0 }
    $ms = [regex]::Matches([string]$Dump.inv, '\{([^{}]*)\}')
    if ($Index -ge $ms.Count) { return 0 }
    $body = $ms[$Index].Groups[1].Value
    if ($body -match '\bcount\s*:\s*(\d+)') { return [int]$Matches[1] }
    return 1
}

function Get-LogPath([string]$Run, [string]$Inst, [string]$File) {
    return (Join-Path $Run "$Inst\wartales-mp\$File")
}

function Test-LogScan([string[]]$Runs, [string[]]$Insts) {
    $hits = [System.Collections.Generic.List[string]]::new()
    $fatalRx = ($script:FatalPatterns -join '|')
    $seenRuns = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $seenInsts = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($run in $Runs) {
        if (-not $run -or -not $seenRuns.Add($run)) { continue }
        $seenInsts.Clear()
        foreach ($inst in $Insts) {
            if (-not $inst -or -not $seenInsts.Add($inst)) { continue }
            foreach ($file in 'shim.log', 'wartales-mp.log', 'wartales-mp.log.1') {
                $p = Get-LogPath $run $inst $file
                if (-not (Test-Path -LiteralPath $p)) { continue }
                $lines = @(Get-Content -LiteralPath $p)
                for ($ln = 0; $ln -lt $lines.Count; $ln++) {
                    $line = $lines[$ln]
                    if ($line -match $fatalRx) {
                        $allowed = $false
                        foreach ($rx in $script:LogAllowlist) {
                            if ($line -match $rx) { $allowed = $true; break }
                        }
                        if (-not $allowed) { $hits.Add("${inst}/${file}:$($ln + 1): $line") }
                    }
                }
            }
        }
    }
    return $hits.ToArray()
}

function New-DamagedSaveSet([string]$SrcPath, [string]$OutDir) {
    $src = (Resolve-Path -LiteralPath $SrcPath).Path
    $out = [IO.Path]::GetFullPath($OutDir, $PWD.ProviderPath)
    foreach ($p in $src, $out) {
        if ($p -match '\\steamapps\\') { throw "refusing Steam install path: $p" }
    }
    if ($out -match '\\save(\\|$)') { throw "refusing save folder as OutDir: $out" }
    $b = [IO.File]::ReadAllBytes($src)
    if ($b.Length -lt 4 -or [Text.Encoding]::ASCII.GetString($b, 0, 4) -ne 'WTA5') {
        throw "not a WTA5 save: $src"
    }
    $chunks = @()
    $pos = 4
    while ($pos -lt $b.Length) {
        if ($pos + 4 -gt $b.Length) { throw "truncated chunk length at $pos" }
        $n = [BitConverter]::ToInt32($b, $pos)
        if ($n -le 0 -or $pos + 4 + $n -gt $b.Length) { throw "bad chunk at $pos" }
        $chunks += , @(($pos + 4), $n)
        $pos += 4 + $n
    }
    if ($chunks.Count -ne 3 -or $chunks[1][1] -ne 20 -or $chunks[2][1] -lt 64) {
        throw "expected header, 20-byte signature, >=64B data; got $($chunks.Count) chunks"
    }
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    [IO.File]::WriteAllBytes((Join-Path $out 'good.dat'), $b)
    $s = [byte[]]$b.Clone()
    $s[$chunks[1][0]] = $s[$chunks[1][0]] -bxor 0xFF
    [IO.File]::WriteAllBytes((Join-Path $out 'sign.dat'), $s)
    $d = [byte[]]$b.Clone()
    for ($i = 0; $i -lt 64; $i++) {
        $k = $chunks[2][0] + $i
        $d[$k] = $d[$k] -bxor 0xFF
    }
    [IO.File]::WriteAllBytes((Join-Path $out 'inflate.dat'), $d)
    return $out
}

function Assert-FiefMatch($Fa, $Fb, [string]$Tag) {
    if ($WhatIf) {
        Write-Host "[WhatIf] assert ($Tag): A & B fiefdump match on fiefPlaceId, hasPlaceData, hasSlotObj, hasPlaceObj, taxes, counters"
        return
    }
    Assert-True ($Fa.hasFief -eq $true -and $Fb.hasFief -eq $true) "${Tag}: both A & B haveFief"
    Assert-True ($Fa.level -eq $Fb.level -and $Fa.districts.Count -eq $Fb.districts.Count) "${Tag}: level ($($Fa.level)/$($Fb.level)) and district count match"
    foreach ($da in @($Fa.districts)) {
        $db = @($Fb.districts) | Where-Object { $_.id -eq $da.id } | Select-Object -First 1
        Assert-True ($null -ne $db) "${Tag}: B missing district $($da.id)"
        Assert-True ($db.mainPlaceTaxes -eq $da.mainPlaceTaxes) "${Tag}: $($da.id) mainPlaceTaxes A=$($da.mainPlaceTaxes) B=$($db.mainPlaceTaxes)"
        Assert-True ($db.slots.Count -eq $da.slots.Count) "${Tag}: $($da.id) slot count match"
        foreach ($sa in @($da.slots)) {
            $sb = @($db.slots) | Where-Object { $_.id -eq $sa.id } | Select-Object -First 1
            Assert-True ($null -ne $sb) "${Tag}: B missing slot $($da.id)/$($sa.id)"
            Assert-True ($sb.fiefPlaceId -eq $sa.fiefPlaceId) "${Tag}: $($da.id)/$($sa.id) fiefPlaceId A='$($sa.fiefPlaceId)' B='$($sb.fiefPlaceId)'"
            Assert-True ($sb.hasPlaceData -eq $sa.hasPlaceData) "${Tag}: $($da.id)/$($sa.id) hasPlaceData A=$($sa.hasPlaceData) B=$($sb.hasPlaceData)"
            Assert-True ($sb.hasSlotObj -eq $sa.hasSlotObj) "${Tag}: $($da.id)/$($sa.id) hasSlotObj A=$($sa.hasSlotObj) B=$($sb.hasSlotObj)"
            Assert-True ($sb.hasPlaceObj -eq $sa.hasPlaceObj) "${Tag}: $($da.id)/$($sa.id) hasPlaceObj A=$($sa.hasPlaceObj) B=$($sb.hasPlaceObj)"
            Assert-True ($sb.taxes -eq $sa.taxes) "${Tag}: $($da.id)/$($sa.id) taxes A=$($sa.taxes) B=$($sb.taxes)"
        }
    }
    Assert-True ($Fb.counters.Count -eq $Fa.counters.Count) "${Tag}: counter count A=$($Fa.counters.Count) B=$($Fb.counters.Count)"
    foreach ($ca in @($Fa.counters)) {
        $cb = @($Fb.counters) | Where-Object { $_.cid -eq $ca.cid } | Select-Object -First 1
        Assert-True ($null -ne $cb -and $cb.value -eq $ca.value -and $cb.needs -eq $ca.needs) "${Tag}: counter $($ca.cid) A=($($ca.value)/$($ca.needs)) B=($($cb.value)/$($cb.needs))"
    }
}

# --- Safety, process & harness helpers ---

function Remove-DirSafe([string]$Path, [string]$AllowedRoot) {
    if (-not $Path -or -not $AllowedRoot) { throw 'Remove-DirSafe: empty path' }
    $full = [IO.Path]::GetFullPath($Path, $PWD.ProviderPath).TrimEnd('\')
    $base = [IO.Path]::GetFullPath($AllowedRoot, $PWD.ProviderPath).TrimEnd('\')
    if (-not $full.StartsWith($base + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw "Remove-DirSafe: '$full' is outside '$base'"
    }
    if ($full -match '\\steamapps\\') { throw "Remove-DirSafe: refusing steamapps path '$full'" }
    if (-not (Test-Path -LiteralPath $full)) { return }
    $rootItem = Get-Item -LiteralPath $full -Force
    if ($rootItem.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Remove-DirSafe: refusing reparse point '$full'"
    }
    foreach ($sub in @(Get-ChildItem -LiteralPath $full -Recurse -Force -Directory -ErrorAction SilentlyContinue)) {
        if ($sub.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Remove-DirSafe: refusing nested reparse point '$($sub.FullName)'"
        }
    }
    [IO.Directory]::Delete($full, $true)
}

function Clear-SaveDats([string]$SaveDir) {
    if ($WhatIf) {
        Write-Host "[WhatIf] clear *.dat in $SaveDir"
        return
    }
    $full = [IO.Path]::GetFullPath($SaveDir, $PWD.ProviderPath).TrimEnd('\')
    $base = [IO.Path]::GetFullPath($Root, $PWD.ProviderPath).TrimEnd('\')
    if (-not $full.StartsWith($base + '\', [StringComparison]::OrdinalIgnoreCase) -or $full -match '\\steamapps\\') {
        throw "Clear-SaveDats: unsafe path '$full'"
    }
    if (-not (Test-Path -LiteralPath $full)) {
        New-Item -ItemType Directory -Force -Path $full | Out-Null
        return
    }
    if ((Get-Item -LiteralPath $full -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Clear-SaveDats: refusing reparse point '$full'"
    }
    foreach ($f in @(Get-ChildItem -LiteralPath $full -Filter '*.dat' -File)) {
        [IO.File]::Delete($f.FullName)
    }
}

function Get-CurrentRun {
    $cur = Join-Path $Root 'runs\current.txt'
    if (-not (Test-Path -LiteralPath $cur)) { return '' }
    return (Get-Content -LiteralPath $cur -Raw).Trim()
}

function Get-TrackedProc([string]$Run, [string]$Inst) {
    if (-not $Run) { return $null }
    $rf = Join-Path $Run 'run.json'
    if (-not (Test-Path -LiteralPath $rf)) { return $null }
    $st = Get-Content -LiteralPath $rf -Raw | ConvertFrom-Json
    $prop = $st.PSObject.Properties[$Inst]
    if (-not $prop) { return $null }
    $e = $prop.Value
    $p = Get-Process -Id $e.pid -ErrorAction SilentlyContinue
    if ($p -and $p.Path -ieq $e.path -and $p.StartTime.ToUniversalTime().Ticks -eq [long]$e.start) {
        return $p
    }
    return $null
}

function Sleep-Step([int]$Seconds) {
    if ($WhatIf) {
        Write-Host "[WhatIf] sleep ${Seconds}s"
        return
    }
    Start-Sleep -Seconds $Seconds
}

function Start-Inst([string[]]$Insts, [switch]$Keep) {
    if ($WhatIf) {
        $flags = @()
        if ($Keep) { $flags += '-Keep' }
        if ($OpenGL) { $flags += '-OpenGL' }
        $extra = if ($flags.Count) { ' ' + ($flags -join ' ') } else { '' }
        Write-Host "[WhatIf] coop.ps1 start -Root $Root -Inst $($Insts -join ',')$extra"
        return
    }
    $prevRun = Get-CurrentRun
    $startArgs = @{ Root = $Root; Inst = $Insts }
    if ($Keep) { $startArgs.Keep = $true }
    if ($OpenGL) { $startArgs.OpenGL = $true }
    if ($Keep -and -not $script:CaseRuns.Contains($prevRun)) { throw 'Cannot restart in an unrelated run' }
    try {
        & $script:Coop start @startArgs | Out-Null
    } finally {
        $curRun = Get-CurrentRun
        if ($curRun -and ($Keep -or $curRun -ne $prevRun -or -not $prevRun)) {
            if (-not $script:CaseRuns.Contains($curRun)) { $script:CaseRuns.Add($curRun) }
            foreach ($i in $Insts) {
                [void]$script:StartedInsts.Add($i)
                [void]$script:CaseInsts.Add($i)
            }
        }
    }
}

function Freeze-Inst([string]$Inst) {
    if ($WhatIf) {
        Write-Host "[WhatIf] coop.ps1 freeze -Root $Root -Inst $Inst"
        return
    }
    & $script:Coop freeze -Root $Root -Inst $Inst | Out-Null
    [void]$script:FrozenInsts.Add($Inst)
}

function Thaw-Inst([string]$Inst) {
    if ($WhatIf) {
        Write-Host "[WhatIf] coop.ps1 thaw -Root $Root -Inst $Inst"
        return
    }
    & $script:Coop thaw -Root $Root -Inst $Inst | Out-Null
    [void]$script:FrozenInsts.Remove($Inst)
}

function Kill-Inst([string]$Inst) {
    if ($WhatIf) {
        Write-Host "[WhatIf] coop.ps1 kill -Root $Root -Inst $Inst"
        return
    }
    [void]$script:FrozenInsts.Remove($Inst)
    & $script:Coop kill -Root $Root -Inst $Inst | Out-Null
    [void]$script:StartedInsts.Remove($Inst)
}

function Stop-Started {
    if ($WhatIf) {
        Write-Host '[WhatIf] stop started instances (thaw frozen, WM_CLOSE, wait 15s, kill survivors)'
        return
    }
    if ($script:StartedInsts.Count -eq 0 -and $script:FrozenInsts.Count -eq 0) { return }
    $run = Get-CurrentRun
    if (-not $script:CaseRuns.Contains($run)) { throw 'Refusing to close an unrelated harness run' }
    foreach ($i in @($script:FrozenInsts)) {
        try { & $script:Coop thaw -Root $Root -Inst $i | Out-Null } catch {}
    }
    $script:FrozenInsts.Clear()

    $tracked = @{}
    foreach ($i in @($script:StartedInsts)) {
        $p = Get-TrackedProc $run $i
        if ($p) { $tracked[$i] = $p }
    }
    foreach ($i in @($script:StartedInsts)) {
        try { & $script:Coop close -Root $Root -Inst $i | Out-Null } catch {}
    }
    $deadline = (Get-Date).AddSeconds(15)
    foreach ($i in @($tracked.Keys)) {
        $ms = [Math]::Max(0, [int]($deadline - (Get-Date)).TotalMilliseconds)
        if (-not $tracked[$i].WaitForExit($ms)) {
            try { & $script:Coop kill -Root $Root -Inst $i | Out-Null } catch {}
            if (-not $tracked[$i].WaitForExit(10000)) { throw "$i still running, backups retained in $script:TmpDir" }
        }
    }
    $script:StartedInsts.Clear()
}

function With-Env([hashtable]$Vars, [scriptblock]$Body) {
    if ($WhatIf) {
        $desc = ($Vars.Keys | Sort-Object | ForEach-Object { "$_=$(if ($null -eq $Vars[$_]) { '<unset>' } else { $Vars[$_] })" }) -join '; '
        Write-Host "[WhatIf] env set ($desc)"
        try { & $Body } finally { Write-Host "[WhatIf] env restore ($($Vars.Keys -join ', '))" }
        return
    }
    $prev = @{}
    foreach ($k in $Vars.Keys) {
        $prev[$k] = [Environment]::GetEnvironmentVariable($k, 'Process')
        [Environment]::SetEnvironmentVariable($k, $Vars[$k], 'Process')
    }
    try {
        & $Body
    } finally {
        foreach ($k in $prev.Keys) {
            [Environment]::SetEnvironmentVariable($k, $prev[$k], 'Process')
        }
    }
}

function With-SaveBackup {
    param(
        [scriptblock]$Body,
        [string[]]$Insts = @('A')
    )
    $entries = @()
    foreach ($inst in $Insts) {
        $instDir = Join-Path $Root $inst
        if (-not $WhatIf -and -not (Test-Path -LiteralPath (Join-Path $instDir '.wartales-harness'))) { continue }
        $entries += @{
            Inst    = $inst
            SaveDir = [IO.Path]::GetFullPath((Join-Path $instDir 'save'), $PWD.ProviderPath)
            BakDir  = Join-Path $script:TmpDir "save-bak-$inst"
            Existed = $false
        }
    }
    if ($WhatIf) {
        foreach ($e in $entries) { Write-Host "[WhatIf] backup $($e.SaveDir) -> $($e.BakDir)" }
        try { & $Body } finally {
            Stop-Started
            foreach ($e in $entries) { Write-Host "[WhatIf] restore $($e.SaveDir) from $($e.BakDir)" }
        }
        return
    }
    New-Item -ItemType Directory -Force -Path $script:TmpDir | Out-Null
    foreach ($e in $entries) {
        if (Test-Path -LiteralPath $e.BakDir) { throw "Refusing to overwrite saved backup $($e.BakDir)" }
        $e.Existed = Test-Path -LiteralPath $e.SaveDir
        if ($e.Existed) { Copy-Item -LiteralPath $e.SaveDir -Destination $e.BakDir -Recurse -Force }
    }
    try {
        & $Body
    } finally {
        # A closing game can still write its save. Stop it before restoring the backup.
        Stop-Started
        foreach ($e in $entries) {
            if (Test-Path -LiteralPath $e.SaveDir) { Remove-DirSafe $e.SaveDir $Root }
            if ($e.Existed -and (Test-Path -LiteralPath $e.BakDir)) {
                Copy-Item -LiteralPath $e.BakDir -Destination $e.SaveDir -Recurse -Force
            }
            if (Test-Path -LiteralPath $e.BakDir) { Remove-DirSafe $e.BakDir 'D:\TMP\temp' }
        }
        if (-not (Get-ChildItem -LiteralPath $script:TmpDir -Force)) { [IO.Directory]::Delete($script:TmpDir) }
    }
}

function Seed-Save([string]$Name = $Save, [string]$Inst = 'A') {
    $dst = Join-Path $Root "$Inst\save\$Name.dat"
    $candidates = @((Join-Path $Root "fixtures\coop-$Name.dat"))
    if ($Name -eq 'save000') { $candidates += (Join-Path $Root 'fixtures\coop-vanilla-49946.dat') }
    if ($Inst -ne 'A') { $candidates += (Join-Path $Root "A\save\$Name.dat") }
    if ($WhatIf) {
        Write-Host "[WhatIf] seed $dst from $($candidates[0]) if absent"
        return
    }
    if (-not (Test-Path -LiteralPath $dst)) {
        $src = $candidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
        if ($src) {
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dst) | Out-Null
            Copy-Item -LiteralPath $src -Destination $dst -Force
        }
    }
}

function Invoke-Cmd([string]$Inst, [string]$Line, [switch]$AllowFail) {
    if ($WhatIf) {
        $label = $Line -replace '(?is)^(join|codereply|codepaste)\s.*$', '$1 [hidden]'
        Write-Host "[WhatIf] cmd $Inst '$label'"
        return ''
    }
    try {
        # coop.ps1 writes non-dump acks via Write-Host (stream 6)
        $out = & $script:Coop cmd -Root $Root -Inst $Inst -Line $Line 6>&1
        $last = (($out | Select-Object -Last 1) | Out-String).Trim()
        if ($last -match ' -> (.+)$') { return $Matches[1].Trim() }
        return $last
    } catch {
        if ($AllowFail) { return '' }
        throw
    }
}

function Invoke-CmdRaw([string]$Inst, [string]$Line) {
    if ($WhatIf) {
        $label = $Line -replace '(?is)^(join|codereply|codepaste)\s.*$', '$1 [hidden]'
        Write-Host "[WhatIf] cmd $Inst '$label' (capture ack/error)"
        return ''
    }
    try {
        return (Invoke-Cmd $Inst $Line)
    } catch {
        return "$_"
    }
}

function Get-Dump([string]$Inst) {
    if ($WhatIf) {
        Write-Host "[WhatIf] dump $Inst"
        return $null
    }
    $raw = & $script:Coop cmd -Root $Root -Inst $Inst -Line 'dump'
    return (($raw | Out-String) | ConvertFrom-Json)
}

function Get-FiefDump([string]$Inst) {
    if ($WhatIf) {
        Write-Host "[WhatIf] fiefdump $Inst"
        return $null
    }
    $raw = & $script:Coop cmd -Root $Root -Inst $Inst -Line 'fiefdump'
    return (($raw | Out-String) | ConvertFrom-Json)
}

function Wait-Inst([string]$Inst, [string]$Until, [int]$TimeoutSec = 120) {
    if ($WhatIf) {
        Write-Host "[WhatIf] wait $Inst until ($Until) (${TimeoutSec}s)"
        return
    }
    & $script:Coop wait -Root $Root -Inst $Inst -Until $Until -TimeoutSec $TimeoutSec | Out-Null
}

function Open-HostSlot([string]$Inst, [string]$SaveName) {
    [void](Invoke-Cmd $Inst "host $SaveName")
    if ($WhatIf) {
        Write-Host "[WhatIf] retry $Inst 'slot' (up to 11x, 4s) and read lobby.code"
        return 'DRYCODE'
    }
    for ($k = 0; ; $k++) {
        Start-Sleep -Seconds 4
        try { [void](Invoke-Cmd $Inst 'slot'); break }
        catch { if ($k -ge 10) { throw } }
    }
    $code = (Get-Dump $Inst).lobby.code
    Assert-True ([bool]$code) "$Inst lobby.code present after host+slot"
    return [string]$code
}

function Join-HostSlot([string]$SaveName) {
    $code = Open-HostSlot 'A' $SaveName
    [void](Invoke-Cmd 'B' "join $code")
    Wait-Inst 'B' ('$s.lobby -and $s.lobby.code -eq "' + $code + '"') 60
    Wait-Inst 'A' '$s.lobby -and ([regex]::Matches($s.lobby.players, "ready\s*:\s*true").Count -ge 2) -and $s.lobby.players -notmatch "ready\s*:\s*false"' 60
    return $code
}

function Start-CoopSession([string]$SaveName = $Save) {
    Start-Inst @('A', 'B')
    $code = Join-HostSlot $SaveName
    [void](Invoke-Cmd 'A' 'start')
    # isLoading stays true until WaitConnexionCoop is cleared via welcome (cf. up.ps1)
    Wait-Inst 'A' '$s.game -and $s.hasGameplayStarted' 180
    Sleep-Step 8
    [void](Invoke-Cmd 'A' 'welcome' -AllowFail)
    Wait-Inst 'A' '$s.game -and $s.isMulti -and $s.hasGameplayStarted -and -not $s.isLoading' 120
    Wait-Inst 'B' '$s.game -and $s.isMulti -and $s.hasGameplayStarted -and $s.connectedToHost -and -not $s.isLoading' 120
    return $code
}

function Save-And-Wait([string]$SaveName = $Save) {
    $saveFile = Join-Path $Root "A\save\$SaveName.dat"
    if ($WhatIf) {
        Write-Host "[WhatIf] A 'console save' and poll $saveFile mtime (15s)"
        return
    }
    $before = if (Test-Path -LiteralPath $saveFile) { (Get-Item -LiteralPath $saveFile).LastWriteTimeUtc } else { [DateTime]::MinValue }
    [void](Invoke-Cmd 'A' 'console save')
    $deadline = (Get-Date).AddSeconds(15)
    $updated = $false
    while ((Get-Date) -lt $deadline) {
        if ((Test-Path -LiteralPath $saveFile) -and (Get-Item -LiteralPath $saveFile).LastWriteTimeUtc -gt $before) {
            $updated = $true
            break
        }
        Start-Sleep -Milliseconds 500
    }
    Assert-True $updated "$saveFile mtime advanced after console save"
}

function Get-LogLines([string]$Inst, [string]$File, [int]$Skip = 0) {
    if ($WhatIf) { return @() }
    $p = Get-LogPath (Get-CurrentRun) $Inst $File
    if (-not (Test-Path -LiteralPath $p)) { return @() }
    $all = @(Get-Content -LiteralPath $p)
    if ($Skip -le 0) { return $all }
    if ($Skip -ge $all.Count) { return @() }
    return @($all[$Skip..($all.Count - 1)])
}

function Get-LogCount([string]$Inst, [string]$File) {
    if ($WhatIf) { return 0 }
    return (Get-LogLines $Inst $File).Count
}

function Start-SoloSession([string]$Inst = 'A') {
    Start-Inst @($Inst)
    [void](Invoke-Cmd $Inst 'newgame')
    Wait-Inst $Inst '$s.game -and -not $s.isMulti -and $s.mode -eq "world.World"' 120
    [void](Invoke-Cmd $Inst 'intro')
    Assert-True ((Get-Dump $Inst).army.Count -gt 0) 'solo newgame has army'
}

function Save-CurrentDat([string]$Inst = 'A') {
    $saveDir = Join-Path $Root "$Inst\save"
    if ($WhatIf) {
        Write-Host "[WhatIf] snapshot $saveDir\*.dat -> $Inst 'console save' -> wait new/updated .dat (15s)"
        return 'save001.dat'
    }
    $snap = @{}
    if (Test-Path -LiteralPath $saveDir) {
        foreach ($f in @(Get-ChildItem -LiteralPath $saveDir -Filter '*.dat' -File)) {
            $snap[$f.Name] = $f.LastWriteTimeUtc
        }
    }
    [void](Invoke-Cmd $Inst 'console save')
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline) {
        foreach ($f in @(Get-ChildItem -LiteralPath $saveDir -Filter '*.dat' -File -ErrorAction SilentlyContinue)) {
            if (-not $snap.ContainsKey($f.Name) -or $f.LastWriteTimeUtc -gt $snap[$f.Name]) {
                return $f.Name
            }
        }
        Start-Sleep -Milliseconds 500
    }
    throw "No new/updated .dat in $saveDir after console save"
}

function Invoke-BattleSdrag([string[]]$Insts = @('A', 'B')) {
    foreach ($i in $Insts) {
        [void](Invoke-Cmd $i 'tutorial' -AllowFail)
    }
    $active = ''
    if ($WhatIf) {
        Write-Host "[WhatIf] poll up to 30s across $($Insts -join ',') for active battle.sbar.pages.Count > 0"
        $active = $Insts[0]
    } else {
        $deadline = (Get-Date).AddSeconds(30)
        while ((Get-Date) -lt $deadline -and -not $active) {
            foreach ($i in $Insts) {
                $d = Get-Dump $i
                $bar = $d.battle.sbar
                if ($d.battle.isPlayerTurn -and $bar -and $bar.idx -ge 0 -and $bar.idx -lt $bar.pages.Count -and
                    ($bar.pages[$bar.idx] | Where-Object { $_ })) {
                    $active = $i
                    break
                }
            }
            if (-not $active) { Start-Sleep -Seconds 1 }
        }
    }
    Assert-True ([bool]$active) "found active battle skillbar across $($Insts -join ',')"
    $off = Get-LogCount $active 'shim.log'
    $ack = Invoke-Cmd $active 'sdrag'
    Assert-True ($ack -eq 'ok') "$active sdrag returned ok (got '$ack')"
    $d = Get-Dump $active
    Assert-True ($null -ne $d.sdrag) "$active dump.sdrag non-null after sdrag"
    $errLines = @((Get-LogLines $active 'shim.log' $off) | Where-Object { $_ -match 'harness: error' })
    Assert-True ($errLines.Count -eq 0) "$active shim.log has no harness: error after sdrag"
}

function Open-UpgradeConverter([string]$Inst) {
    if ($WhatIf) {
        Write-Host "[WhatIf] $Inst open UpgradeConverter (act ? -> trainer NPC -> Dialog pick 0..3 -> assert upg)"
        return
    }
    $off = Get-LogCount $Inst 'shim.log'
    [void](Invoke-Cmd $Inst 'act ?' -AllowFail)
    Start-Sleep -Seconds 1
    $elems = [System.Collections.Generic.List[string]]::new()
    foreach ($ln in (Get-LogLines $Inst 'shim.log' $off)) {
        if ($ln -match 'harness: elem (\S+)' -and -not $elems.Contains($Matches[1])) {
            $elems.Add($Matches[1])
        }
    }
    $preferred = @($elems | Where-Object { $_ -match 'Brother|Train|Captain|Leader|Merchant|Npc' })
    $rest = @($elems | Where-Object { $_ -notmatch 'Brother|Train|Captain|Leader|Merchant|Npc' })
    foreach ($el in @($preferred + $rest)) {
        [void](Invoke-Cmd $Inst "act $el" -AllowFail)
        $dlg = $false
        for ($t = 0; $t -lt 6; $t++) {
            Start-Sleep -Seconds 1
            $d = Get-Dump $Inst
            if ($null -ne $d.upg) { return }
            if ((@($d.mwins) -join ',') -match 'ui\.win\.Dialog') { $dlg = $true; break }
        }
        if ($dlg) {
            for ($k = 0; $k -le 3; $k++) {
                [void](Invoke-Cmd $Inst "pick $k" -AllowFail)
                Start-Sleep -Seconds 1
                $d = Get-Dump $Inst
                if ($null -ne $d.upg) { return }
                if ((@($d.mwins) -join ',') -notmatch 'ui\.win\.Dialog') { break }
            }
        }
    }
    Assert-True ($null -ne (Get-Dump $Inst).upg) "$Inst UpgradeConverter opened"
}

# --- Release Checklist Cases ---

$script:Cases = [ordered]@{
    'codes' = {
        With-SaveBackup {
            Seed-Save $Save
            # Keep the two diagnostic dialogs off the join screen.
            Start-Inst @('B')
            # Both reply diagnostics, with distinct encode_reply test vectors.
            [void](Invoke-Cmd 'B' 'codereply No answer yet. Send the host this reply code: 81J401R9RF5GX. The host enters it in Join by code.')
            [void](Invoke-Cmd 'B' 'codeclick')
            Assert-True ((Get-Dump 'B').codeCopy -ceq '81J401R9RF5GX') 'guest copied just the punch reply'
            $reply = '81SR019N0G2GV'
            [void](Invoke-Cmd 'B' "codereply Offline. Or send the host this reply code: $reply. The host enters it in Join by code.")
            [void](Invoke-Cmd 'B' 'codeclick')
            Assert-True ((Get-Dump 'B').codeCopy -ceq $reply) 'guest click copied just the reply'
            Stop-Started

            Start-Inst @('A', 'B')
            $code = Open-HostSlot 'A' $Save
            [void](Invoke-Cmd 'A' 'codeclick')
            $copy = (Get-Dump 'A').codeCopy
            Assert-True ($copy -ceq $code) 'host click copied just the lobby code'
            Assert-True ($code.Length -eq 20 -and $code.StartsWith('P')) '20-symbol code with the harness punch address'
            $padded = "  `r`n" + ($copy -replace '(.{2})', '$1- ') + "`n  "
            [void](Invoke-Cmd 'B' "codepaste $padded")
            Assert-True ((Get-Dump 'B').codeInput -ceq $code) 'paste kept the full code without separators'
            [void](Invoke-Cmd 'B' 'codesubmit')
            Wait-Inst 'B' '$s.lobby -and $s.lobby.code' 60
            Assert-True ((Get-Dump 'B').lobby.code -ceq $code) 'guest joined the lobby with the pasted code'
            Wait-Inst 'A' '([regex]::Matches($s.lobby.players, "ready\s*:\s*true").Count -ge 2)' 60
            Stop-Started
            if (-not $WhatIf) {
                $logs = Get-ChildItem -LiteralPath $script:CaseRuns.ToArray() -Recurse -File -Filter '*.log*'
                if ($logs | Select-String -List -SimpleMatch -Pattern $code, '81SR019N0G2GV', '81J401R9RF5GX') {
                    throw 'A join or reply code appeared in a run log'
                }
            }
        }
    }
    'up' = {
        With-SaveBackup {
            Seed-Save $Save
            $null = Start-CoopSession $Save
            $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
            Assert-True ($sa.game -and $sa.hasGameplayStarted -and $sa.isAuth -and @($sa.army | Where-Object connected | Select-Object -ExpandProperty owner -Unique).Count -ge 2) 'A in co-op gameplay as auth, both players connected with units'
            Assert-True ($sb.game -and $sb.hasGameplayStarted -and (-not $sb.isAuth) -and $sb.connectedToHost -and ($sb.me -ne $sa.me)) 'B in co-op gameplay as guest with distinct uid'
            $armyBefore = if ($WhatIf) { 0 } else { $sa.army.Count }
            Save-And-Wait $Save
            Stop-Started
            $code2 = Start-CoopSession $Save
            $sa2 = Get-Dump 'A'; $sb2 = Get-Dump 'B'
            Assert-True ($sa2.hasGameplayStarted -and $sb2.connectedToHost -and ($sa2.army.Count -eq $armyBefore)) 'cold reload restored gameplay and army count'
            Kill-Inst 'B'
            Sleep-Step 3
            Start-Inst @('B') -Keep
            [void](Invoke-Cmd 'B' "join $code2")
            Wait-Inst 'B' '$s.connectedToHost -and $s.hasGameplayStarted -and -not $s.isLoading' 120
            $aLog = (Get-LogLines 'A' 'wartales-mp.log') -join "`n"
            Assert-True ($aLog -match 'rejoined lobby|joined lobby') 'A wartales-mp.log recorded B rejoin'
        }
    }

    'i17' = {
        With-SaveBackup {
            Seed-Save $Save
            With-Env @{ WARTALES_MP_TEST_LAN = '1'; WARTALES_MP_TEST_LATE_LEAVE = '1' } {
                $null = Start-CoopSession $Save
                $bLog = (Get-LogLines 'B' 'wartales-mp.log') -join "`n"
                Assert-True ($bLog -match 'master: route LAN .+ WORKS') 'B joined via LAN route'
                $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
                Assert-True ($sa.game -and $sa.hasGameplayStarted -and -not $sa.isLoading) 'A in gameplay (LAN)'
                Assert-True ($sb.game -and $sb.hasGameplayStarted -and -not $sb.isLoading -and $sb.connectedToHost) 'B connected in gameplay (LAN)'
                foreach ($i in 'A', 'B') {
                    foreach ($f in 'wartales-mp.log', 'shim.log') {
                        $txt = (Get-LogLines $i $f) -join "`n"
                        Assert-True ($txt -notmatch 'Unknown lobby') "$i/$f has no Unknown lobby"
                    }
                }
                Stop-Started
            }
            With-Env @{ WARTALES_MP_TEST_LAN = 'off'; WARTALES_MP_TEST_LATE_LEAVE = $null } {
                Start-Inst @('A', 'B')
                $code = Open-HostSlot 'A' $Save
                [void](Invoke-Cmd 'B' "join $code" -AllowFail)
                if ($WhatIf) {
                    Write-Host '[WhatIf] poll B wartales-mp.log (30s) for hairpin/LAN-miss diagnostics'
                } else {
                    $deadline = (Get-Date).AddSeconds(30)
                    $matched = $false
                    while ((Get-Date) -lt $deadline) {
                        $txt = (Get-LogLines 'B' 'wartales-mp.log') -join "`n"
                        # The player's text is in shim.log; wartales-mp.log hides replies to a code.
                        $shown = (Get-LogLines 'B' 'shim.log') -join "`n"
                        if ($shown -match 'You and the host share the public address' -and
                            $shown -match 'was not found on your local network' -and
                            $txt -match 'LAN search: nobody answered') {
                            $matched = $true
                            break
                        }
                        Start-Sleep -Seconds 1
                    }
                    Assert-True $matched 'B was shown the hairpin + LAN-miss reason'
                }
                $sb = Get-Dump 'B'
                Assert-True ((-not $sb.game) -and (-not $sb.lobby)) 'B stayed on title without game or lobby'
                Stop-Started
            }
        }
    }

    'punch' = {
        With-SaveBackup {
            Seed-Save $Save
            With-Env @{ WARTALES_MP_TEST_PUNCH = '1' } {
                $code = Start-CoopSession $Save
                Assert-True ($code.Length -eq 20 -and $code.StartsWith('P')) '20-symbol punch code'
                $bLog = (Get-LogLines 'B' 'wartales-mp.log') -join "`n"
                Assert-True ($bLog -match 'direct route disabled \(WARTALES_MP_TEST_PUNCH\)|direct TCP route disabled') 'direct TCP route disabled'
                Assert-True ($bLog -match 'master: route punch .+ WORKS') 'B joined via punch route'
                Assert-True ($bLog -match 'punch: tunnel to .+ open') 'B punch tunnel opened'
                $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
                Assert-True ($sa.hasGameplayStarted -and $sb.hasGameplayStarted -and $sb.connectedToHost) 'A & B in gameplay over punch'
                Kill-Inst 'B'
                Sleep-Step 3
                Start-Inst @('B') -Keep
                [void](Invoke-Cmd 'B' "join $code")
                Wait-Inst 'B' '$s.connectedToHost -and $s.hasGameplayStarted -and -not $s.isLoading' 120
                $aLines = Get-LogLines 'A' 'wartales-mp.log'
                $bLogPrev = (Get-LogLines 'B' 'wartales-mp.log.1') -join "`n"
                $bLogCur  = (Get-LogLines 'B' 'wartales-mp.log') -join "`n"
                $bShim    = (Get-LogLines 'B' 'shim.log') -join "`n"
                $aOk = (($aLines -join "`n") -match 'rejoined lobby') -or (@($aLines | Where-Object { $_ -match 'joined lobby' }).Count -ge 2)
                Assert-True $aOk 'A logged rejoin after drop'
                Assert-True ($bShim -notmatch 'not started') 'B shim.log has no net not started after restart'
                Assert-True (($bLogPrev -match 'master: route punch .+ WORKS') -and ($bLogPrev -match 'punch: tunnel to .+ open')) 'B rotated wartales-mp.log.1 has 1st punch route & tunnel'
                Assert-True (($bLogCur -match 'master: route punch .+ WORKS') -and ($bLogCur -match 'punch: tunnel to .+ open')) 'B current wartales-mp.log has rejoin punch route & tunnel'
                Stop-Started
            }
        }
    }

    'i13' = {
        With-SaveBackup {
            Seed-Save $Save
            $null = Start-CoopSession $Save
            # Seed before console xp so legendaries start at lvl 1 (identical lvl-1s stack: A=3, B=1 -> tot=4).
            [void](Invoke-Cmd 'A' 'console item Gold 10000')
            [void](Invoke-Cmd 'A' 'console item SwordLegendaryRuin 3')
            [void](Invoke-Cmd 'B' 'console item SwordLegendaryRuin 1')
            [void](Invoke-Cmd 'A' 'console quit' -AllowFail)
            Sleep-Step 10
            [void](Invoke-Cmd 'A' 'console goto A1TrainingCamp')
            [void](Invoke-Cmd 'B' 'console goto A1TrainingCamp')
            Sleep-Step 5
            [void](Invoke-Cmd 'A' 'enter A1TrainingCamp')
            Wait-Inst 'A' '$s.place.id -eq "A1TrainingCamp" -and -not $s.isLoading -and -not $s.fading' 90
            Wait-Inst 'B' '$s.place.id -eq "A1TrainingCamp" -and -not $s.isLoading -and -not $s.fading' 90
            # Inside A1TrainingCamp WorldConsoleMode is off, so `console xp` runs netAddXP (+1 level); x3 -> lvl 4.
            for ($xp = 0; $xp -lt 3; $xp++) {
                [void](Invoke-Cmd 'A' 'console xp')
                Sleep-Step 2
            }
            if ($WhatIf) {
                Write-Host '[WhatIf] wait A inv SwordLegendaryRuin >= 3 and B >= 1'
                $totLeg = 4
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                do {
                    $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
                    $ok = (Get-InvCount $sa 'SwordLegendaryRuin') -ge 3 -and (Get-InvCount $sb 'SwordLegendaryRuin') -ge 1
                    if (-not $ok) { Start-Sleep -Seconds 1 }
                } while (-not $ok -and (Get-Date) -lt $deadline)
                Assert-True $ok "seed legendaries ready (A=$(Get-InvCount $sa 'SwordLegendaryRuin'), B=$(Get-InvCount $sb 'SwordLegendaryRuin'))"
                $totLeg = (Get-InvCount $sa 'SwordLegendaryRuin') + (Get-InvCount $sb 'SwordLegendaryRuin')
            }

            # 9a: move IN while UpgradeConverter is open (ViewOnly FakeInventory must not delete it on close)
            Open-UpgradeConverter 'B'
            $idxA = if ($WhatIf) { 0 } else { Get-InvIndex (Get-Dump 'A') 'SwordLegendaryRuin' }
            Assert-True ($idxA -ge 0) '9a: A has SwordLegendaryRuin slot'
            $ack = Invoke-Cmd 'A' "gift $idxA 1"
            Assert-True ($ack -match '^ok\b') "9a: A gift into open B UpgradeConverter returned ok (got '$ack')"
            if ($WhatIf) {
                Write-Host '[WhatIf] wait B inv SwordLegendaryRuin >= 2 before upclose'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -lt 2) { Start-Sleep -Seconds 1 }
                Assert-True ((Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -ge 2) '9a: B received gifted legendary while UpgradeConverter open'
            }
            [void](Invoke-Cmd 'B' 'upclose')
            Wait-Inst 'B' '-not $s.upg' 30
            $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
            Assert-True (((Get-InvCount $sa 'SwordLegendaryRuin') + (Get-InvCount $sb 'SwordLegendaryRuin')) -eq $totLeg -and (Get-InvCount $sb 'SwordLegendaryRuin') -ge 2) "9a: moved-in legendary kept after upclose (tot=$totLeg)"

            # 9b-partial (positive): B holds a stack of 2; moving 1 away leaves 1, which upgrades once for exact cost
            Open-UpgradeConverter 'B'
            [void](Invoke-Cmd 'B' 'upsel 0')
            Wait-Inst 'B' '$s.upg -and $s.upg.btn -eq $true' 30
            $goldP = if ($WhatIf) { 10000 } else { [int](Get-Dump 'A').gold }
            $sbP = Get-Dump 'B'
            $costP = if ($WhatIf) { 108 } else { [int]$sbP.upg.cost }
            $idxB = if ($WhatIf) { 0 } else { Get-InvIndex $sbP 'SwordLegendaryRuin' }
            $cntP = if ($WhatIf) { 2 } else { Get-InvSlotCount $sbP $idxB }
            Assert-True ($idxB -ge 0 -and $cntP -eq 2 -and $costP -gt 0) "9b-partial: B has stack of 2 (idx=$idxB cnt=$cntP cost=$costP)"
            $ack = Invoke-Cmd 'B' "gift $idxB 1"
            Assert-True ($ack -match '^ok\b') "9b-partial: B gift 1 of 2 returned ok (got '$ack')"
            if ($WhatIf) {
                Write-Host '[WhatIf] wait B inv SwordLegendaryRuin == 1'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -ne 1) { Start-Sleep -Seconds 1 }
                Assert-True ((Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -eq 1) '9b-partial: 1 of 2 remains on B'
            }
            [void](Invoke-Cmd 'B' 'upgo')
            Wait-Inst 'B' '$s.upg -and $s.upg.selItem -match ":2$"' 30
            Wait-Inst 'A' ('$s.gold -eq ' + ($goldP - $costP)) 15
            $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
            Assert-True ($sa.gold -eq ($goldP - $costP) -and $sb.gold -eq $sa.gold) "9b-partial: remaining item upgraded once for exact cost (expected $($goldP - $costP), A=$($sa.gold), B=$($sb.gold))"
            Assert-True (((Get-InvCount $sa 'SwordLegendaryRuin') + (Get-InvCount $sb 'SwordLegendaryRuin')) -eq $totLeg -and (Get-InvCount $sb 'SwordLegendaryRuin') -eq 1) "9b-partial: total legendaries preserved ($totLeg)"

            # 9b-full: move the WHOLE selected stack away before click (0 Gold lost, total unchanged, selection cleared)
            Wait-Inst 'B' '$s.upg -and $s.upg.btn -eq $true' 15
            $goldPre = if ($WhatIf) { 10000 } else { [int](Get-Dump 'A').gold }
            $sbPre = Get-Dump 'B'
            $idxB = if ($WhatIf) { 0 } else { Get-InvIndex $sbPre 'SwordLegendaryRuin' }
            $stackCnt = if ($WhatIf) { 1 } else { Get-InvSlotCount $sbPre $idxB }
            Assert-True ($idxB -ge 0 -and $stackCnt -ge 1) "9b-full: B selected stack found (idx=$idxB cnt=$stackCnt)"
            $ack = Invoke-Cmd 'B' "gift $idxB $stackCnt"
            Assert-True ($ack -match '^ok\b') "9b-full: B gift whole stack ($stackCnt) away returned ok (got '$ack')"
            if ($WhatIf) {
                Write-Host '[WhatIf] wait B inv SwordLegendaryRuin == 0'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -ne 0) { Start-Sleep -Seconds 1 }
                Assert-True ((Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -eq 0) '9b-full: whole selected stack left B (0 remaining)'
            }
            [void](Invoke-Cmd 'B' 'upgo' -AllowFail)
            Sleep-Step 3
            $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
            Assert-True ($sa.gold -eq $goldPre -and $sb.gold -eq $goldPre) "9b-full: 0 Gold lost (pre=$goldPre A=$($sa.gold) B=$($sb.gold))"
            Assert-True (((Get-InvCount $sa 'SwordLegendaryRuin') + (Get-InvCount $sb 'SwordLegendaryRuin')) -eq $totLeg) "9b-full: total legendaries preserved ($totLeg)"
            Assert-True (-not $sb.upg.sel) '9b-full: selection cleared after stale upgo'

            # Re-seed B with 1 lvl-1 legendary from A and reopen B UpgradeConverter for 9c
            $idxA = if ($WhatIf) { 0 } else { Get-InvIndex (Get-Dump 'A') 'SwordLegendaryRuin' }
            Assert-True ($idxA -ge 0) '9c setup: A has lvl-1 SwordLegendaryRuin to gift to B'
            $ack = Invoke-Cmd 'A' "gift $idxA 1"
            Assert-True ($ack -match '^ok\b') "9c setup: A gift to B returned ok (got '$ack')"
            if ($WhatIf) {
                Write-Host '[WhatIf] wait B inv SwordLegendaryRuin == 1'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -ne 1) { Start-Sleep -Seconds 1 }
                Assert-True ((Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -eq 1) '9c setup: B has 1 legendary'
            }
            [void](Invoke-Cmd 'B' 'upclose')
            Wait-Inst 'B' '-not $s.upg' 30
            Open-UpgradeConverter 'B'

            # 9c: move selected legendary BETWEEN click and answer (blocked by upgrade_lock, exact Gold paid)
            [void](Invoke-Cmd 'B' 'upsel 0')
            Wait-Inst 'B' '$s.upg -and $s.upg.btn -eq $true' 30
            $sb0 = Get-Dump 'B'
            $cost1 = if ($WhatIf) { 108 } else { [int]$sb0.upg.cost }
            $goldBefore = if ($WhatIf) { 10000 } else { [int](Get-Dump 'A').gold }
            $idxB = if ($WhatIf) { 0 } else { Get-InvIndex $sb0 'SwordLegendaryRuin' }
            Assert-True ($cost1 -gt 0 -and $idxB -ge 0) "9c: pre-upgrade cost=$cost1 idxB=$idxB"
            Freeze-Inst 'A'
            try {
                [void](Invoke-Cmd 'B' 'upgo')
                $giftRes = Invoke-CmdRaw 'B' "gift $idxB 1"
                Assert-True ($giftRes -match 'failed: refused') "9c: in-flight gift refused while A frozen (got '$giftRes')"
            } finally {
                Thaw-Inst 'A'
            }
            Wait-Inst 'B' '$s.upg -and $s.upg.selItem -match ":2$"' 30
            Wait-Inst 'A' ('$s.gold -eq ' + ($goldBefore - $cost1)) 15
            $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
            Assert-True ($sa.gold -eq ($goldBefore - $cost1) -and $sb.gold -eq $sa.gold) "9c: exact Gold paid and synced (expected $($goldBefore - $cost1), A=$($sa.gold), B=$($sb.gold))"
            Assert-True (((Get-InvCount $sa 'SwordLegendaryRuin') + (Get-InvCount $sb 'SwordLegendaryRuin')) -eq $totLeg) "9c: total legendaries preserved ($totLeg)"

            # 9d: lock released after paid(false) (ok=false) and normal move works
            Wait-Inst 'B' '$s.upg -and $s.upg.btn -eq $true' 15
            $curG = if ($WhatIf) { 10000 } else { [int](Get-Dump 'A').gold }
            [void](Invoke-Cmd 'A' "console gold -$curG")
            Wait-Inst 'A' '$s.gold -eq 0' 15
            [void](Invoke-Cmd 'B' 'upgo')
            Wait-Inst 'B' '$s.upg -and $s.upg.btn -eq $false' 30
            $idxB2 = if ($WhatIf) { 0 } else { Get-InvIndex (Get-Dump 'B') 'SwordLegendaryRuin' }
            Assert-True ($idxB2 -ge 0) '9d: B upgraded legendary slot found'
            $ack = Invoke-Cmd 'B' "gift $idxB2 1"
            Assert-True ($ack -match '^ok\b') "9d: gift succeeded after ok=false (got '$ack')"
            if ($WhatIf) {
                Write-Host '[WhatIf] wait B inv SwordLegendaryRuin == 0'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -ne 0) { Start-Sleep -Seconds 1 }
                Assert-True ((Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -eq 0) '9d: B gifted item away after ok=false'
            }
            [void](Invoke-Cmd 'A' 'console gold 10000')
            Wait-Inst 'A' '$s.gold -ge 10000' 15
            Wait-Inst 'B' '$s.gold -ge 10000' 15
            $idxA2 = if ($WhatIf) { 0 } else { Get-InvIndex (Get-Dump 'A') 'SwordLegendaryRuin' }
            Assert-True ($idxA2 -ge 0) '9d: A legendary slot found to gift back'
            $ack = Invoke-Cmd 'A' "gift $idxA2 1"
            Assert-True ($ack -match '^ok\b') "9d: A gift back to B returned ok (got '$ack')"
            if ($WhatIf) {
                Write-Host '[WhatIf] wait B inv SwordLegendaryRuin >= 1'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -lt 1) { Start-Sleep -Seconds 1 }
                Assert-True ((Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -ge 1) '9d: B received legendary back from A'
            }
            $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
            Assert-True (((Get-InvCount $sa 'SwordLegendaryRuin') + (Get-InvCount $sb 'SwordLegendaryRuin')) -eq $totLeg) "9d: total legendaries preserved ($totLeg)"

            # 9e: normal guest upgrade (2x), normal host upgrade (2x), and normal move of upgraded items
            # Reopen B's UpgradeConverter so FakeInventory reflects the legendary A just gifted back.
            [void](Invoke-Cmd 'B' 'upclose')
            Wait-Inst 'B' '-not $s.upg' 30
            Open-UpgradeConverter 'B'
            [void](Invoke-Cmd 'B' 'upsel 0')
            Wait-Inst 'B' '$s.upg -and $s.upg.btn -eq $true' 30
            $bLvl0 = if ($WhatIf) { 1 } else { $m = [regex]::Match([string](Get-Dump 'B').upg.selItem, ':(\d+)$'); if ($m.Success) { [int]$m.Groups[1].Value } else { 1 } }
            [void](Invoke-Cmd 'B' 'upgo')
            Wait-Inst 'B' ('$s.upg -and $s.upg.selItem -match ":' + ($bLvl0 + 1) + '$" -and $s.upg.btn -eq $true') 30
            [void](Invoke-Cmd 'B' 'upgo')
            Wait-Inst 'B' ('$s.upg -and $s.upg.selItem -match ":' + ($bLvl0 + 2) + '$"') 30
            [void](Invoke-Cmd 'B' 'upclose')
            Wait-Inst 'B' '-not $s.upg' 30

            Open-UpgradeConverter 'A'
            [void](Invoke-Cmd 'A' 'upsel 0')
            Wait-Inst 'A' '$s.upg -and $s.upg.btn -eq $true' 30
            $aLvl0 = if ($WhatIf) { 1 } else { $m = [regex]::Match([string](Get-Dump 'A').upg.selItem, ':(\d+)$'); if ($m.Success) { [int]$m.Groups[1].Value } else { 1 } }
            [void](Invoke-Cmd 'A' 'upgo')
            Wait-Inst 'A' ('$s.upg -and $s.upg.selItem -match ":' + ($aLvl0 + 1) + '$" -and $s.upg.btn -eq $true') 30
            # The upgraded item joined A's stack of the same level: its old uid is gone, select again.
            [void](Invoke-Cmd 'A' 'upsel 0')
            Wait-Inst 'A' ('$s.upg -and $s.upg.selItem -match ":' + ($aLvl0 + 1) + '$" -and $s.upg.btn -eq $true') 30
            [void](Invoke-Cmd 'A' 'upgo')
            Wait-Inst 'A' ('$s.upg -and $s.upg.selItem -match ":' + ($aLvl0 + 2) + '$"') 30
            [void](Invoke-Cmd 'A' 'upclose')
            Wait-Inst 'A' '-not $s.upg' 30

            $sa = Get-Dump 'A'
            $aGold = if ($WhatIf) { 0 } else { [int]$sa.gold }
            Wait-Inst 'B' ('$s.gold -eq ' + $aGold) 15
            $sb = Get-Dump 'B'
            Assert-True ($null -ne $sa.gold -and $sa.gold -eq $sb.gold) "9e: gold synced after normal upgrades (A=$($sa.gold), B=$($sb.gold))"
            Assert-True (((Get-InvCount $sa 'SwordLegendaryRuin') + (Get-InvCount $sb 'SwordLegendaryRuin')) -eq $totLeg) "9e: total legendaries preserved ($totLeg)"
            if (-not $WhatIf -and $sa.PSObject.Properties['levels'] -and $sb.PSObject.Properties['levels']) {
                Assert-True (($sa.levels -join ',') -eq ($sb.levels -join ',')) '9e: legendary levels match on A & B'
            }
            $idxB3 = if ($WhatIf) { 0 } else { Get-InvIndex $sb 'SwordLegendaryRuin' }
            Assert-True ($idxB3 -ge 0) '9e: B has upgraded SwordLegendaryRuin to gift'
            $ackB = Invoke-Cmd 'B' "gift $idxB3 1"
            Assert-True ($ackB -match '^ok\b') "9e: B normal gift of upgraded item returned ok (got '$ackB')"
            if ($WhatIf) {
                Write-Host '[WhatIf] wait B inv SwordLegendaryRuin == 0'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -ne 0) { Start-Sleep -Seconds 1 }
            }
            $idxA3 = if ($WhatIf) { 0 } else { Get-InvIndex (Get-Dump 'A') 'SwordLegendaryRuin' }
            Assert-True ($idxA3 -ge 0) '9e: A has upgraded SwordLegendaryRuin to gift'
            $ackA = Invoke-Cmd 'A' "gift $idxA3 1"
            Assert-True ($ackA -match '^ok\b') "9e: A normal gift of upgraded item returned ok (got '$ackA')"
            if ($WhatIf) {
                Write-Host '[WhatIf] wait B inv SwordLegendaryRuin >= 1'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'SwordLegendaryRuin') -lt 1) { Start-Sleep -Seconds 1 }
            }
            $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
            Assert-True (((Get-InvCount $sa 'SwordLegendaryRuin') + (Get-InvCount $sb 'SwordLegendaryRuin')) -eq $totLeg) "9e: total legendaries preserved after normal gifts ($totLeg)"
            foreach ($i in 'A', 'B') {
                foreach ($f in 'shim.log', 'wartales-mp.log') {
                    Assert-True (((Get-LogLines $i $f) -join "`n") -notmatch "Can't register") "$i/$f has no Can't register"
                }
            }
            [void](Invoke-Cmd 'A' 'console quit')
            Wait-Inst 'A' '$s.mode -eq "world.World"' 60
            Wait-Inst 'B' '$s.mode -eq "world.World"' 60
            [void](Invoke-Cmd 'A' 'console battle b RatInvasion')
            Wait-Inst 'A' '$s.mode -eq "battle.Battle" -and -not $s.isLoading' 90
            Wait-Inst 'B' '$s.mode -eq "battle.Battle" -and -not $s.isLoading' 90
            foreach ($pinger in 'A', 'B') {
                foreach ($ping in 'pingu 0', 'pingcell') {
                    $a0 = Get-Dump 'A'; $b0 = Get-Dump 'B'
                    Assert-True ($null -ne $a0.bkids -and $null -ne $b0.bkids) 'baseline bkids present'
                    [void](Invoke-Cmd $pinger $ping)
                    # The remote marker may arrive a few frames after the local ack.
                    $deadline = (Get-Date).AddSeconds(2)
                    do {
                        $a1 = Get-Dump 'A'; $b1 = Get-Dump 'B'
                        $visible = $a1.bkids -gt $a0.bkids -and $b1.bkids -gt $b0.bkids
                    } until ($WhatIf -or $visible -or (Get-Date) -ge $deadline)
                    Assert-True $visible "$pinger $ping raised bkids on A & B"
                    Sleep-Step 4
                    $a2 = Get-Dump 'A'; $b2 = Get-Dump 'B'
                    Assert-True ($null -ne $a2.bkids -and $null -ne $b2.bkids -and $a2.bkids -le $a0.bkids -and $b2.bkids -le $b0.bkids) "$pinger $ping expired on A & B"
                }
            }
            Invoke-BattleSdrag @('A', 'B')
            [void](Invoke-Cmd 'A' 'console win')
            Sleep-Step 10
        }
    }

    'inventory' = {
        With-SaveBackup {
            Seed-Save $Save
            $code = Start-CoopSession $Save
            # Sub-1: disconnected owner -> pay returns false
            Assert-True ((Get-InvCount (Get-Dump 'A') 'IronOre') -eq 0) 'A starts with 0 IronOre'
            [void](Invoke-Cmd 'B' 'console item IronOre 1')
            if ($WhatIf) {
                Write-Host '[WhatIf] wait B inv IronOre >= 1'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'IronOre') -lt 1) { Start-Sleep -Seconds 1 }
                Assert-True ((Get-InvCount (Get-Dump 'B') 'IronOre') -ge 1) 'B has IronOre >= 1'
            }
            $bMe = if ($WhatIf) { 'X2' } else { (Get-Dump 'B').me }
            $aLogOff = Get-LogCount 'A' 'wartales-mp.log'
            Kill-Inst 'B'
            if ($WhatIf) {
                Write-Host '[WhatIf] wait up to 30s for A to see B disconnected'
            } else {
                $deadline = (Get-Date).AddSeconds(30)
                $disc = $false
                while ((Get-Date) -lt $deadline) {
                    $sa = Get-Dump 'A'
                    $bUnits = @($sa.army | Where-Object { $_.owner -eq $bMe })
                    $unitsOff = ($bUnits.Count -gt 0) -and (@($bUnits | Where-Object { $_.connected -ne $false }).Count -eq 0)
                    $logOff = ((Get-LogLines 'A' 'wartales-mp.log' $aLogOff) -join "`n") -match 'gone|disconnect|left lobby'
                    if ($unitsOff -or $logOff) { $disc = $true; break }
                    Start-Sleep -Seconds 2
                }
                Assert-True $disc 'A observed B disconnect'
            }
            $off = Get-LogCount 'A' 'shim.log'
            [void](Invoke-Cmd 'A' 'pay -1 IronOre')
            Sleep-Step 3
            $new = (Get-LogLines 'A' 'shim.log' $off) -join "`n"
            Assert-True (($new -match 'harness: pay false') -and ($new -notmatch 'harness: pay true')) 'disconnected peer IronOre not consumed (pay false)'

            # Sub-2: one unit pays once under concurrent pay while B frozen
            Start-Inst @('B') -Keep
            [void](Invoke-Cmd 'B' "join $code")
            Wait-Inst 'B' '$s.connectedToHost -and $s.hasGameplayStarted -and -not $s.isLoading' 120
            if (-not $WhatIf -and (Get-InvCount (Get-Dump 'B') 'IronOre') -lt 1) {
                [void](Invoke-Cmd 'B' 'console item IronOre 1')
                Start-Sleep -Seconds 2
            }
            Assert-True ((Get-InvCount (Get-Dump 'A') 'IronOre') -eq 0 -and (Get-InvCount (Get-Dump 'B') 'IronOre') -eq 1) 'A=0 IronOre, B=1 IronOre before concurrent pay'
            Freeze-Inst 'B'
            $off = Get-LogCount 'A' 'shim.log'
            [void](Invoke-Cmd 'A' 'pay -1 IronOre')
            [void](Invoke-Cmd 'A' 'pay -1 IronOre')
            Thaw-Inst 'B'
            Sleep-Step 4
            $lines = Get-LogLines 'A' 'shim.log' $off
            $nTrue  = @($lines | Where-Object { $_ -match 'harness: pay true' }).Count
            $nFalse = @($lines | Where-Object { $_ -match 'harness: pay false' }).Count
            Assert-True ($nTrue -eq 1 -and $nFalse -eq 1) "concurrent pay yielded 1 true / 1 false (got $nTrue / $nFalse)"

            # Sub-3: quality kept
            Assert-True ((Get-InvCount (Get-Dump 'A') 'Beer') -eq 0) 'A starts with 0 Beer'
            [void](Invoke-Cmd 'B' 'console item Beer 1 false 0')
            [void](Invoke-Cmd 'B' 'console item Beer 1 false 1')
            Sleep-Step 2
            $off = Get-LogCount 'A' 'shim.log'
            [void](Invoke-Cmd 'A' 'pay 0 Beer')
            Sleep-Step 3
            Assert-True (((Get-LogLines 'A' 'shim.log' $off) -join "`n") -match 'harness: pay true') 'first pay 0 Beer -> true'
            $off = Get-LogCount 'A' 'shim.log'
            [void](Invoke-Cmd 'A' 'pay 0 Beer')
            Sleep-Step 3
            Assert-True (((Get-LogLines 'A' 'shim.log' $off) -join "`n") -match 'harness: pay false') 'second pay 0 Beer -> false (q1 preserved)'
            $off = Get-LogCount 'A' 'shim.log'
            [void](Invoke-Cmd 'A' 'pay 1 Beer')
            Sleep-Step 3
            Assert-True (((Get-LogLines 'A' 'shim.log' $off) -join "`n") -match 'harness: pay true') 'pay 1 Beer -> true (q1 intact)'

            # Sub-4: gift survives receiver crash without duplicate
            Assert-True ((Get-InvCount (Get-Dump 'A') 'Leather') -eq 0 -and (Get-InvCount (Get-Dump 'B') 'Leather') -eq 0) 'A & B start with 0 Leather'
            [void](Invoke-Cmd 'A' 'console item Leather 2')
            if ($WhatIf) {
                Write-Host '[WhatIf] wait A inv Leather == 2'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'A') 'Leather') -ne 2) { Start-Sleep -Seconds 1 }
                Assert-True ((Get-InvCount (Get-Dump 'A') 'Leather') -eq 2) 'A has 2 Leather'
            }
            $idx = if ($WhatIf) { 0 } else { Get-InvIndex (Get-Dump 'A') 'Leather' }
            Assert-True ($idx -ge 0) 'Leather slot index found'
            [void](Invoke-Cmd 'A' "gift $idx 1")
            Kill-Inst 'B'
            Sleep-Step 3
            Start-Inst @('B') -Keep
            [void](Invoke-Cmd 'B' "join $code")
            Wait-Inst 'B' '$s.connectedToHost -and $s.hasGameplayStarted -and -not $s.isLoading' 120
            Sleep-Step 3
            $sa = Get-Dump 'A'; $sb = Get-Dump 'B'
            Assert-True (((Get-InvCount $sa 'Leather') + (Get-InvCount $sb 'Leather')) -eq 2) 'total Leather across A + B == 2 (no loss/dup)'

            # Sub-5: host without camp chest pays with item only guest has (2 -> 1 proves spent exactly once)
            # Inside battle, GameUI.update skips GameInventory.update so camp_chest won't re-add "Chest".
            [void](Invoke-Cmd 'A' 'console battle b RatInvasion')
            Wait-Inst 'A' '$s.mode -eq "battle.Battle" -and -not $s.isLoading' 90
            Wait-Inst 'B' '$s.mode -eq "battle.Battle" -and -not $s.isLoading' 90
            $ack = Invoke-Cmd 'A' 'nochest'
            Assert-True ($ack -match '^ok\b') "A nochest returned ok (got '$ack')"
            if ($WhatIf) {
                Write-Host '[WhatIf] top B IronOre up to 2 and wait for sync to A'
            } else {
                $need = 2 - (Get-InvCount (Get-Dump 'B') 'IronOre')
                if ($need -gt 0) {
                    [void](Invoke-Cmd 'B' "console item IronOre $need")
                    $deadline = (Get-Date).AddSeconds(15)
                    while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'IronOre') -ne 2) { Start-Sleep -Seconds 1 }
                    Start-Sleep -Seconds 2
                }
            }
            Assert-True ((Get-InvCount (Get-Dump 'A') 'IronOre') -eq 0 -and (Get-InvCount (Get-Dump 'B') 'IronOre') -eq 2) 'A=0 IronOre, B=2 IronOre before nochest pay'
            $off = Get-LogCount 'A' 'shim.log'
            [void](Invoke-Cmd 'A' 'pay -1 IronOre')
            Sleep-Step 3
            $new = (Get-LogLines 'A' 'shim.log' $off) -join "`n"
            Assert-True (($new -match 'harness: pay true') -and ($new -notmatch 'harness: pay false')) 'nochest pay succeeded (pay true, no pay false)'
            if ($WhatIf) {
                Write-Host '[WhatIf] wait B inv IronOre == 1'
            } else {
                $deadline = (Get-Date).AddSeconds(15)
                while ((Get-Date) -lt $deadline -and (Get-InvCount (Get-Dump 'B') 'IronOre') -ne 1) { Start-Sleep -Seconds 1 }
            }
            Assert-True ((Get-InvCount (Get-Dump 'B') 'IronOre') -eq 1 -and (Get-InvCount (Get-Dump 'A') 'IronOre') -eq 0) 'IronOre spent exactly once (A=0, B=2->1)'
            # The case ends in battle: console win stops at the debrief (regress.ps1 -Case rats checks that).
        }
    }

    'session' = {
        With-SaveBackup {
            Seed-Save $Save
            Start-Inst @('A', 'B')
            $code = Join-HostSlot $Save
            # With 2 players in lobby, start runs Lobby.startHost; drop B before ReadyToStart so A starts alone.
            [void](Invoke-Cmd 'A' 'start')
            Wait-Inst 'A' '$s.game -eq $true' 45
            Kill-Inst 'B'
            Wait-Inst 'A' '$s.game -and $s.hasGameplayStarted' 180
            Sleep-Step 8
            [void](Invoke-Cmd 'A' 'welcome' -AllowFail)
            Wait-Inst 'A' '$s.game -and $s.hasGameplayStarted -and -not $s.isLoading' 120
            Start-Inst @('B') -Keep
            [void](Invoke-Cmd 'B' "join $code")
            Wait-Inst 'B' '$s.connectedToHost -and $s.hasGameplayStarted -and -not $s.isLoading' 120
            [void](Invoke-Cmd 'A' 'give 1')
            [void](Invoke-Cmd 'B' 'console item IronOre 3')
            Sleep-Step 3
            $sb = Get-Dump 'B'
            $bUnits = if ($WhatIf) { @('u1') } else { @($sb.army | Where-Object { $_.owner -eq $sb.me } | ForEach-Object { $_.name }) }
            $bOre = if ($WhatIf) { 3 } else { Get-InvCount $sb 'IronOre' }
            Assert-True ($bUnits.Count -ge 1 -and $bOre -ge 3) 'B owns >=1 unit and >=3 IronOre'
            Save-And-Wait $Save
            # A no-op in-game reload must not pass on the old session's state.
            [void](Invoke-Cmd 'B' 'console item IronOre 1')
            Sleep-Step 2
            Assert-True ((Get-InvCount (Get-Dump 'B') 'IronOre') -eq ($bOre + 1)) 'B has one unsaved ore'
            [void](Invoke-Cmd 'A' "host $Save")
            Sleep-Step 20
            Wait-Inst 'A' '$s.game -and $s.hasGameplayStarted' 180
            Sleep-Step 8
            [void](Invoke-Cmd 'A' 'welcome' -AllowFail)
            Wait-Inst 'A' '$s.game -and $s.hasGameplayStarted -and -not $s.isLoading' 120
            Wait-Inst 'B' '$s.connectedToHost -and $s.hasGameplayStarted -and -not $s.isLoading' 120
            foreach ($reload in 'in-game', 'cold') {
                if ($reload -eq 'cold') {
                    Stop-Started
                    $null = Start-CoopSession $Save
                }
                $sb2 = Get-Dump 'B'
                Assert-True ($sb2.isMulti -and $sb2.me -ceq $sb.me) "same guest after $reload reload"
                $bOwnedNow = @($sb2.army | Where-Object { $_.owner -eq $sb2.me } | ForEach-Object { $_.name })
                foreach ($u in $bUnits) {
                    Assert-True ($bOwnedNow -contains $u) "unit '$u' still owned by B after $reload reload"
                }
                Assert-True ((Get-InvCount $sb2 'IronOre') -eq $bOre) "B restored saved IronOre count after $reload reload"
            }
            # Returning player does not stall start
            Kill-Inst 'B'
            Sleep-Step 4
            Save-And-Wait $Save
            Stop-Started
            Start-Inst @('A', 'B')
            $null = Join-HostSlot $Save
            [void](Invoke-Cmd 'A' 'start')
            Wait-Inst 'A' '$s.game -and $s.hasGameplayStarted' 120
            Sleep-Step 8
            [void](Invoke-Cmd 'A' 'welcome' -AllowFail)
            Wait-Inst 'A' '$s.hasGameplayStarted -and -not $s.isLoading' 120
            Wait-Inst 'B' '$s.hasGameplayStarted -and -not $s.isLoading' 120
        }
    }

    'host-after-guest' = {
        With-SaveBackup -Insts @('A', 'B', 'C') -Body {
            # A co-op save without C's player is not listed for C: it hosts its own solo save.
            Clear-SaveDats "$Root\C\save"
            Start-SoloSession 'C'
            $saveC = [IO.Path]::GetFileNameWithoutExtension((Save-CurrentDat 'C'))
            Stop-Started
            Seed-Save $Save 'A'
            Seed-Save $Save 'B'
            Start-Inst @('A', 'B')
            $codeA = Open-HostSlot 'A' $Save
            [void](Invoke-Cmd 'B' "join $codeA")
            Wait-Inst 'B' ('$s.lobby -and $s.lobby.code -eq "' + $codeA + '"') 60
            [void](Invoke-Cmd 'B' 'leavelobby')
            Wait-Inst 'B' '-not $s.lobby' 30
            [void](Invoke-Cmd 'B' "host $Save")
            Wait-Inst 'B' '$s.lobby -and $s.lobby.code' 45
            $codeB = if ($WhatIf) { 'DRYB' } else { (Get-Dump 'B').lobby.code }
            Assert-True ($codeB -and $codeB -ne $codeA) 'B hosted own lobby with new code after leaving A'
            [void](Invoke-Cmd 'B' 'leavelobby')
            Wait-Inst 'B' '-not $s.lobby' 30
            # Part 2: frozen A does not block B joining C
            if ($WhatIf) {
                Write-Host "[WhatIf] require $Root\C\.wartales-harness"
            } elseif (-not (Test-Path -LiteralPath (Join-Path $Root 'C\.wartales-harness'))) {
                throw 'Instance C not set up; run tools\harness\setup.ps1 -Instances A,B,C'
            }
            Start-Inst @('C') -Keep
            [void](Invoke-Cmd 'B' "join $codeA")
            Wait-Inst 'B' ('$s.lobby -and $s.lobby.code -eq "' + $codeA + '"') 60
            Freeze-Inst 'A'
            $codeC = Open-HostSlot 'C' $saveC
            [void](Invoke-Cmd 'B' 'leavelobby')
            Wait-Inst 'B' '-not $s.lobby' 30
            [void](Invoke-Cmd 'B' "join $codeC")
            Wait-Inst 'B' ('$s.lobby -and $s.lobby.code -eq "' + $codeC + '"') 45
        }
    }

    'saves' = {
        With-SaveBackup {
            $saveDir = Join-Path $Root 'A\save'
            $coopDir = Join-Path $script:TmpDir 'saves\coop'
            $prebuilt = @('D:\TMP\temp\saves-check\coop-vanilla-49946', 'D:\TMP\temp\saves-check\coop-save006') |
                Where-Object {
                    (Test-Path -LiteralPath (Join-Path $_ 'good.dat')) -and
                    (Test-Path -LiteralPath (Join-Path $_ 'sign.dat')) -and
                    (Test-Path -LiteralPath (Join-Path $_ 'inflate.dat'))
                } | Select-Object -First 1
            if (-not $WhatIf -and $prebuilt) {
                $coopDir = $prebuilt
            } elseif ($WhatIf) {
                Write-Host "[WhatIf] prepare coop damaged save set -> $coopDir"
            } else {
                $coopSrc = @(
                    (Join-Path $Root "fixtures\coop-$Save.dat"),
                    (Join-Path $Root 'fixtures\coop-vanilla-49946.dat'),
                    (Join-Path $Root 'fixtures\coop-save006.dat'),
                    (Join-Path $script:TmpDir "save-bak-A\$Save.dat")
                ) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
                if (-not $coopSrc) { throw "No co-op source save found for damaged-save set" }
                $coopDir = New-DamagedSaveSet $coopSrc $coopDir
            }

            $soloDir = Join-Path $script:TmpDir 'saves\solo'
            if ($WhatIf) {
                if ($SoloSave) {
                    Write-Host "[WhatIf] New-DamagedSaveSet $SoloSave -> $soloDir"
                } else {
                    Write-Host "[WhatIf] generate solo save via A (newgame, intro, console save) -> New-DamagedSaveSet -> $soloDir"
                }
            } elseif ($SoloSave) {
                $soloDir = New-DamagedSaveSet $SoloSave $soloDir
            } else {
                Clear-SaveDats $saveDir
                Start-SoloSession
                $soloName = Save-CurrentDat
                $soloSrc = Join-Path $script:TmpDir 'saves\solo-src.dat'
                New-Item -ItemType Directory -Force -Path (Split-Path -Parent $soloSrc) | Out-Null
                Copy-Item -LiteralPath (Join-Path $saveDir $soloName) -Destination $soloSrc -Force
                Stop-Started
                $soloDir = New-DamagedSaveSet $soloSrc $soloDir
            }

            $matrix = @(
                @{ Op = 'Load';     Verb = 'host save900'; Dir = $coopDir }
                @{ Op = 'Continue'; Verb = 'continue';     Dir = $coopDir }
                @{ Op = 'Convert';  Verb = 'host save900'; Dir = $soloDir }
            )
            foreach ($row in $matrix) {
                foreach ($kind in 'good', 'sign', 'inflate') {
                    Clear-SaveDats $saveDir
                    $src = Join-Path $row.Dir "$kind.dat"
                    $dst = Join-Path $saveDir 'save900.dat'
                    if ($WhatIf) {
                        Write-Host "[WhatIf] copy $src -> $dst + record SHA256"
                        $sha = 'DRYSHA'
                    } else {
                        Copy-Item -LiteralPath $src -Destination $dst -Force
                        $sha = (Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash
                    }
                    Start-Inst @('A')
                    Wait-Inst 'A' '-not $s.game -and -not $s.isLoading' 60
                    [void](Invoke-Cmd 'A' $row.Verb -AllowFail)
                    Sleep-Step 10
                    $s = Get-Dump 'A'
                    $loaded = if ($WhatIf) { $kind -eq 'good' } else { [bool]($s.game -or $s.lobby) }
                    Assert-True ($loaded -eq ($kind -eq 'good')) "saves $($row.Op)/$kind loaded=$loaded (expected $($kind -eq 'good'))"
                    $shaAfter = if ($WhatIf) { 'DRYSHA' } else { (Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash }
                    Assert-True ($shaAfter -eq $sha) "saves $($row.Op)/$kind save900.dat SHA256 unchanged"
                    Stop-Started
                }
            }
        }
    }

    'fief' = {
        $fiefPath = $FiefSave
        if (-not $fiefPath) {
            $found = Get-ChildItem -LiteralPath (Join-Path $Root 'fixtures') -File -ErrorAction SilentlyContinue |
                Where-Object { $_.Name -like '*fief*.dat' -or $_.Name -like '*903*.dat' } | Select-Object -First 1
            if ($found) { $fiefPath = $found.FullName }
        }
        With-SaveBackup {
            if ($fiefPath) {
                $dst = Join-Path $Root 'A\save\save903.dat'
                if ($WhatIf) {
                    Write-Host "[WhatIf] copy $fiefPath -> $dst"
                } else {
                    if (-not (Test-Path -LiteralPath $fiefPath)) { throw "FiefSave not found: $fiefPath" }
                    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dst) | Out-Null
                    Copy-Item -LiteralPath $fiefPath -Destination $dst -Force
                }
                $null = Start-CoopSession 'save903'
            } else {
                # No prebuilt save903 copy found: build level-2 5-district Fief state in throwaway save
                Seed-Save $Save
                $null = Start-CoopSession $Save
                $f0 = Get-FiefDump 'A'
                Assert-True ($f0.hasFief -eq $true -and $f0.districts.Count -ge 5) 'base save has Fief with 5 districts'
                if ($WhatIf -or $f0.level -lt 2) {
                    foreach ($step in @(
                        'fiefbuild Fief_District0 D0_s0 0',
                        'fiefbuild Fief_District0 D0_s1 0',
                        'fiefbuild Fief_District0 D0_s2 0'
                    )) {
                        [void](Invoke-Cmd 'A' $step -AllowFail)
                        Sleep-Step 2
                    }
                    foreach ($goal in @(
                        'TutoFirstBuilding',
                        'Mission2_ProductionBuild',
                        'Mission2_ProductionBuild_2',
                        'Mission3_Tax',
                        'Mission4_Pop',
                        'Mission5_NewDistrict',
                        'FiefGoalHidden_LvlUp1',
                        'FiefGoalHidden_LvlUp2'
                    )) {
                        [void](Invoke-Cmd 'A' "console fiefGoalComplete $goal")
                    }
                    Sleep-Step 3
                    foreach ($step in @(
                        'fiefbuild Fief_District1 D1_s0 0',
                        'fiefbuild Fief_District1 D1_s1 0',
                        'fiefbuild Fief_District0 D0_s3 0',
                        'fiefbuild Fief_District0 D0_s4 0'
                    )) {
                        [void](Invoke-Cmd 'A' $step -AllowFail)
                        Sleep-Step 2
                    }
                }
            }

            $da = Get-Dump 'A'
            if ($WhatIf -or $da.mode -ne 'st.player.fief.FiefMode') {
                if (-not $WhatIf -and $da.mode -ne 'world.World') {
                    [void](Invoke-Cmd 'A' 'console quit' -AllowFail)
                    Wait-Inst 'A' '$s.mode -eq "world.World"' 60
                }
                [void](Invoke-Cmd 'A' 'enter IR1FiefdomMain')
                Wait-Inst 'A' '$s.mode -eq "st.player.fief.FiefMode" -and -not $s.isLoading -and -not $s.fading' 90
                Wait-Inst 'B' '$s.mode -eq "st.player.fief.FiefMode" -and -not $s.isLoading -and -not $s.fading' 90
            }

            $fa = Get-FiefDump 'A'; $fb = Get-FiefDump 'B'
            Assert-True ($fa.inFief -eq $true -and $fb.inFief -eq $true) 'A & B both inFief'
            Assert-True ($fa.level -ge 2 -and $fa.districts.Count -ge 5) 'Fief developed (level >= 2, >= 5 districts)'
            Assert-FiefMatch $fa $fb 'fief baseline'

            # 1) fiefbuild Fief_District1 D1_s2 (fallback to first buildable empty slot if already occupied)
            $buildD = 'Fief_District1'; $buildS = 'D1_s2'
            if (-not $WhatIf) {
                $d1 = @($fa.districts) | Where-Object { $_.id -eq $buildD } | Select-Object -First 1
                $s2 = if ($d1) { @($d1.slots) | Where-Object { $_.id -eq $buildS } | Select-Object -First 1 } else { $null }
                if (-not ($s2 -and $s2.canBuild -eq $true -and -not $s2.fiefPlaceId)) {
                    $buildD = ''; $buildS = ''
                    foreach ($d in @($fa.districts)) {
                        $sl = @($d.slots) | Where-Object { $_.canBuild -eq $true -and -not $_.fiefPlaceId } | Select-Object -First 1
                        if ($sl) { $buildD = $d.id; $buildS = $sl.id; break }
                    }
                }
            }
            Assert-True ($buildD -and $buildS) 'found buildable empty slot (Fief_District1 D1_s2)'
            [void](Invoke-Cmd 'A' "fiefbuild $buildD $buildS 0")
            Sleep-Step 5
            $fa = Get-FiefDump 'A'; $fb = Get-FiefDump 'B'
            Assert-FiefMatch $fa $fb 'after fiefbuild'
            if (-not $WhatIf) {
                $sbBuilt = ((@($fb.districts) | Where-Object { $_.id -eq $buildD }).slots | Where-Object { $_.id -eq $buildS } | Select-Object -First 1)
                Assert-True ($sbBuilt -and $sbBuilt.fiefPlaceId -and $sbBuilt.hasPlaceData -eq $true -and $sbBuilt.hasSlotObj -eq $true -and $sbBuilt.hasPlaceObj -eq $true) "B sees built plot $buildD/$buildS with place & slot objects"
            }

            # 2) fieftax Fief_District0 3
            [void](Invoke-Cmd 'A' 'fieftax Fief_District0 3')
            Sleep-Step 5
            $fa = Get-FiefDump 'A'; $fb = Get-FiefDump 'B'
            Assert-FiefMatch $fa $fb 'after fieftax'
            if (-not $WhatIf) {
                $d0a = @($fa.districts) | Where-Object { $_.id -eq 'Fief_District0' } | Select-Object -First 1
                $d0b = @($fb.districts) | Where-Object { $_.id -eq 'Fief_District0' } | Select-Object -First 1
                Assert-True ($d0a.mainPlaceTaxes -eq 3 -and $d0b.mainPlaceTaxes -eq 3) 'Fief_District0 taxes == 3 on A & B'
            }

            # 3) fiefprod <district> <slot> <itemId>
            $prodD = 'Fief_District1'; $prodS = 'D1_s1'; $prodItem = 'AlchemicResidue'
            if (-not $WhatIf) {
                $foundProd = $false
                foreach ($pair in @(@('Fief_Place_Apothecary', 'AlchemicResidue'), @('Fief_Place_Forge', 'RawMaterials'))) {
                    foreach ($d in @($fa.districts)) {
                        $sl = @($d.slots) | Where-Object { $_.fiefPlaceId -eq $pair[0] -and $_.hasPlaceData -eq $true } | Select-Object -First 1
                        if ($sl) { $prodD = $d.id; $prodS = $sl.id; $prodItem = $pair[1]; $foundProd = $true; break }
                    }
                    if ($foundProd) { break }
                }
                Assert-True $foundProd 'found production building slot for fiefprod'
            }
            [void](Invoke-Cmd 'A' "fiefprod $prodD $prodS $prodItem")
            Sleep-Step 5
            $fa = Get-FiefDump 'A'; $fb = Get-FiefDump 'B'
            Assert-FiefMatch $fa $fb 'after fiefprod'
            Assert-True ($fb.counters.Count -gt 0) 'B fief counters populated'

            # 4) sdrag in battle (verifies fix/jit-loops sdrag loop without harness: error)
            [void](Invoke-Cmd 'A' 'fiefleave')
            Wait-Inst 'A' '$s.mode -eq "world.World" -and -not $s.isLoading' 60
            Wait-Inst 'B' '$s.mode -eq "world.World" -and -not $s.isLoading' 60
            [void](Invoke-Cmd 'A' 'console battle b RatInvasion')
            Wait-Inst 'A' '$s.mode -eq "battle.Battle" -and -not $s.isLoading' 90
            Wait-Inst 'B' '$s.mode -eq "battle.Battle" -and -not $s.isLoading' 90
            Invoke-BattleSdrag @('A', 'B')
            [void](Invoke-Cmd 'A' 'console win')
            Sleep-Step 10
        }
    }

    'solo' = {
        With-SaveBackup {
            Start-SoloSession
            [void](Invoke-Cmd 'A' 'camp')
            Wait-Inst 'A' '$s.mode -eq "world.camp.CampMode"' 60
            [void](Invoke-Cmd 'A' 'camp')
            Wait-Inst 'A' '$s.mode -eq "world.World"' 60
            $savedFile = Save-CurrentDat
            Stop-Started
            Start-Inst @('A')
            [void](Invoke-Cmd 'A' "solo $savedFile")
            Wait-Inst 'A' '$s.game -and -not $s.isMulti -and -not $s.isLoading' 120
            Assert-True ((Get-Dump 'A').army.Count -gt 0) 'solo reload has army'
            Stop-Started
            Start-Inst @('A')
            Wait-Inst 'A' '-not $s.game -and -not $s.isLoading' 60
            $lui = Invoke-Cmd 'A' 'loadui'
            Assert-True ($lui -eq 'ok') "loadui returned ok (got '$lui')"
            $lsc = Invoke-Cmd 'A' 'loadscroll 120'
            if ($WhatIf) {
                Assert-True $true 'loadscroll 120 returned ok <y> <ch> <h> and scrolled if ch > h'
            } else {
                Assert-True ($lsc -match '^ok\s+(\S+)\s+(\S+)\s+(\S+)$') "loadscroll ack format: '$lsc'"
                $sy = [double]$Matches[1]; $ch = [double]$Matches[2]; $h = [double]$Matches[3]
                if ($ch -gt $h) { Assert-True ($sy -gt 0) "loadscroll scrolled (y=$sy, ch=$ch, h=$h)" }
            }
            Stop-Started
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
        foreach ($c in $Case) {
            Write-Host "=== Case: $c ==="
            $script:StartedInsts.Clear()
            $script:FrozenInsts.Clear()
            $script:CaseRuns.Clear()
            $script:CaseInsts.Clear()
            $status = if ($WhatIf) { 'DRY-RUN' } else { 'PASS' }
            $detail = if ($WhatIf) { 'dry-run' } else { 'ok' }
            try {
                $ret = & $script:Cases[$c]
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
