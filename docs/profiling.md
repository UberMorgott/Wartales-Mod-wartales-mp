# Local Wartales profiling

Build from the repo root in PowerShell 7 with the same Rust toolchain as tools/build.ps1.
Use a fresh bench instance for each configuration. Keep the Steam install untouched.

~~~powershell
$bench = 'D:\TMP\temp\perf-bench'
$env:CARGO_TARGET_DIR = "$bench\cargo"
$env:TEMP = $env:TMP = (New-Item -ItemType Directory -Force "$bench\temp").FullName
$env:WMP_VERSION = (Get-Content VERSION -Raw).Trim()
$env:WARTALES_MP_BUILD = (git rev-parse --short=12 HEAD).Trim()
cargo build --locked --release --manifest-path winmm/Cargo.toml --features profiler,harness
cargo build --locked --release --manifest-path tools/bench-desktop/Cargo.toml
cargo build --locked --release --manifest-path tools/summarize/Cargo.toml
~~~

- Use the resulting cargo\release\winmm.dll only in the isolated test tree. The ordinary build script deliberately rejects profiler binaries. Build with only profiler for real solo measurements without harness changes. Omit both features for the control. Keep the DLL identical on both co-op peers.
- Use the harness feature alone for the command-driven control. WARTALES_MP_BENCH enables the file channel while preserving the display mode and save identity. Leave WARTALES_MP_TEST_INSTANCE unset. Give each instance private saves, prefs, console, app data and caches including shadercache.dx and refshaders.cache2. Keep the data packs identical. The stock setup script links some top-level caches.
- Use an isolated, game-validated prefs.sav with globalVol=0 and noSound=false. A text edit invalidates the game's checksum and can reset the sound level. The launcher checks the zero field, not the checksum. Never use an unverified file. Launch only through `bench-desktop.exe GAME_DIR TIMEOUT [--opengl]` on its own Win32 desktop (`--opengl` launches `Wartales.exe sdlboot.dat` and requires `sdlboot.dat` in `GAME_DIR`). Never switch desktops or send real input.
- Use only verified solo copies compatible with the installed packs. Never mix multiplayer saves into the active fixture. The bench rejects host, join and start. Both harness and profiler builds disable automatic Steam lobby advertising, lobby creation and invites. Verify the publication guard, WMP_PROFILER and successful patching in shim.log and both GC hooks in the trace. Capture only after loading settles. Use a unique tag per interval. A new mark closes the previous one.

~~~powershell
$root = "$bench\harness" # private fixture in $root\A
$c = '.\tools\harness\coop.ps1'
$dir = "$root\A"
$run = "$root\runs\$(Get-Date -Format yyyyMMdd-HHmmss)"
$la = "$run\A"
New-Item -ItemType Directory "$la\wartales-mp\harness" | Out-Null
$vars = @{ LOCALAPPDATA=$la; APPDATA=$la; TEMP=$la; TMP=$la; WARTALES_MP_BENCH='1'
           WARTALES_MP_TEST_INSTANCE=$null; SteamAppId='1527950'; SteamGameId='1527950' }
$bin = "$env:CARGO_TARGET_DIR\release"
$launcher = Start-Process "$bin\bench-desktop.exe" -ArgumentList @($dir,900) -Environment $vars -WindowStyle Hidden -PassThru -RedirectStandardOutput "$run\bench.log" -RedirectStandardError "$run\bench.err"
# Pass @($dir,900,'--opengl') above to benchmark the OpenGL image (sdlboot.dat).
Start-Sleep -Seconds 2
if ((Get-Content "$run\bench.log" -First 1) -notmatch '^pid=(\d+)$') { throw "see $run\bench.err" }
$p = Get-Process -Id $Matches[1] -ErrorAction Stop
if ($p.Path -ne "$dir\Wartales.exe") { throw 'wrong instance' }
@{A=@{pid=$p.Id;path=$p.Path;start=$p.StartTime.ToUniversalTime().Ticks}} | ConvertTo-Json | Set-Content "$run\run.json"
Set-Content "$root\runs\current.txt" $run
# The private desktop has no window handle on the caller's desktop.
$log = "$la\wartales-mp\shim.log"
$deadline = (Get-Date).AddSeconds(90)
while (!(Test-Path $log) -or !(Select-String $log -Pattern 'game: harness: WMP_TEST_SEAM' -Quiet)) {
    if ($p.HasExited -or (Get-Date) -gt $deadline) { throw "see $run\bench.err and $log" }
    Start-Sleep -Seconds 1
}
Start-Sleep -Seconds 6
# Use only cmd.txt and sidecar marks.
if (!(Select-String -Path $log -Pattern 'bench: automatic Steam lobby publication disabled' -Quiet)) { throw 'missing lobby guard' }
# For a fixed fixture use 'solo <filename.dat>' instead of newgame and intro.
& $c cmd -Root $root -Inst A -Line newgame
& $c wait -Root $root -Inst A -Until '$s.hasGameplayStarted -and !$s.isMulti -and !$s.lobby -and $s.mode -eq "world.World"'
& $c cmd -Root $root -Inst A -Line intro
Start-Sleep -Seconds 10
& $c mark -Root $root -Inst A -Tag S02
Start-Sleep -Seconds 45
& $c mark -Root $root -Inst A -Tag stop
# For S03 pass verified integer FromX, ToX and Y coordinates to scenarios\perf.ps1.
Start-Sleep -Seconds 3
New-Item -ItemType File "$la\bench-close" | Out-Null
$launcher.WaitForExit()
$run = (Get-Content "$root\runs\current.txt" -Raw).Trim()
$id = (Get-Content "$run\run.json" -Raw | ConvertFrom-Json).A.pid
$trace = "$run\A\wartales-mp\profile-$id.jsonl"
& "$bin\summarize.exe" $trace --scene S02 > "$run\S02.jsonl"
Get-Content "$run\S02.jsonl" -Tail 1
~~~

- Repeat from identical save, camera, resolution, AA, FPS cap and cache state. Verify the scene and endpoints with dump. Discard runs with unexpected modes or dropped events. Capture savelist, world static and walking, town/camp, battle and reload loops for 30–60 seconds first.
- Run a five-second PresentMon smoke test for the game PID. Count only DXGI rows for the game swap chain. A separate Other stream can duplicate frames on a private desktop. Compare with QPC frame counts and nonzero GPU query coverage. Hidden presents measure submissions, not physical display cadence.
- The last JSON line is the summary. Earlier lines report frames over p99 or 33.33 ms and the worst frame. Percentiles use nearest rank. Lows use the mean interval of the slowest 1% or 0.1%, rounded up to whole frames. Treat tails from short runs as exploratory.
- Frame time spans consecutive mainLoop entries. The zone triples record main-thread calls, inclusive QPC ticks and self ticks. Draw counts submissions, including one per multi-draw. Shader and upload measure driver method calls. Unbalanced zones invalidate CPU attribution for that frame. External marks use the same QPC clock. Use PresentMon separately for displayed frames and to measure overhead.
- GPU samples cover DX11 Engine.render to the first Present entry and can include submission gaps. Delayed results carry frame IDs. Missing, disjoint or zero samples stay unavailable. OpenGL gets CPU timing and draw counts only.
- GC duration includes rendezvous and bookkeeping. STW is the lower bound inside the verified mark call after rendezvous. GC overlap and GPU time can overlap CPU zones. Heap bytes are allocated pages, not live objects. OS samples are taken once per second. Use repeated post-GC observations to investigate retention.
- No blocking shutdown flush under loader lock. The last partial frame, pending GPU queries and the final writer batch may be absent. Compare the external control with the same setup before trusting internal timing.

## Deep profiling and save-list controls

- Use the same harness + profiler DLL for both sides. Set `WARTALES_MP_BENCH_FULL_READ=1` only for the full-file control. Unset it for the bounded reader. Verify the selected path in shim.log. Check for any `optional perf ... skipped` messages.
- Time three `savelist` commands inside the interval. Outside it, run `listdigest` and compare the ordered metadata fingerprint from shim.log. No save contents are logged. Keep listing fixtures physically separate from gameplay fixtures. Only list commands are appropriate for a mixed archive.
- `zone_alloc` uses sparse tuples with fields named by `zone_alloc_fields`. Missing entries are zero. A null record means unavailable. Counts come from process-wide HL counters sampled at main-thread boundaries. They include concurrent worker allocations. The outermost interval of a recursive zone counts once. Self excludes child zones. Allocations between mainLoop exit and the next entry may be unassigned.
- `per_alloc_frame` uses only `alloc_frames` complete allocation samples. Spike rows expose self bytes and counts in `zone_self_alloc`. Use per-call costs for rare events such as loading and per-frame averages for steady scenes.
- DX11 samples nested passes every ninth frame when queries are available. Check `pass_frames` and compare `gpu_self_ms` against `sampled_gpu_ms` for the same frames. These averages include zeros when a pass is absent. The remainder includes unmarked work and submission gaps. An unavailable sample does not establish zero cost. Do not compare GPU latencies across clock or workload changes without a matched control.
