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
~~~

- Use the resulting cargo\release\winmm.dll only in the isolated test tree. The ordinary build script deliberately rejects profiler binaries. Build with only profiler for real solo measurements without harness changes. Omit both features for the control. Keep the DLL identical on both co-op peers.
- The isolated harness root must contain A\Wartales.exe, A\.wartales-harness and A\winmm.dll. Give each instance private saves, prefs, console, app data, caches including shadercache.dx and refshaders.cache2, and matching data packs. The stock setup script links some top-level caches. Use the reviewed isolated fixture.
- For a solo run set LOCALAPPDATA to a fresh private directory below the bench before starting that instance. The trace is under LOCALAPPDATA\wartales-mp. The harness sets this directory itself per instance.
- Verify WMP_PROFILER, bytecode success and both GC hooks in shim.log. Capture only after loading settles. Use a unique tag per interval. A new mark closes the previous one. Stop the interval while the game is still running, allow several seconds for pending queries, then summarize.

~~~powershell
$root = "$bench\harness"
$c = '.\tools\harness\coop.ps1'
& $c start -Root $root -Inst A
# Load the fixture and settle on the chosen camera pose.
& $c mark -Root $root -Inst A -Tag S02
Start-Sleep -Seconds 45
& $c mark -Root $root -Inst A -Tag stop
# Default D/A bindings, four cycles, wheel coordinates in window pixels.
& .\tools\harness\scenarios\perf.ps1 -Root $root -Inst A -Tag S03 -X 640 -Y 360
Start-Sleep -Seconds 3
$run = (Get-Content "$root\runs\current.txt" -Raw).Trim()
$id = (Get-Content "$run\run.json" -Raw | ConvertFrom-Json).A.pid
$trace = "$run\A\wartales-mp\profile-$id.jsonl"
cargo run --locked --release --manifest-path tools/summarize/Cargo.toml -- $trace --scene S03 > "$run\S03.jsonl"
Get-Content "$run\S03.jsonl" -Tail 1
~~~

- Repeat from identical save, camera, resolution, AA, FPS cap and cache state. Verify movement and endpoints visually. Discard runs with skipped input, loss of focus or dropped events. Capture save list, world static/pan, town/camp, battle and reload loops for 30–60 seconds first.
- The last JSON line is the summary. Earlier lines report frames over p99 or 33.33 ms and the worst frame. Percentiles use nearest rank. Lows use the mean interval of the slowest 1% or 0.1%, rounded up to whole frames. Treat tails from short runs as exploratory.
- Frame time spans consecutive mainLoop entries. The zone triples record main-thread calls, inclusive QPC ticks and self ticks. Draw counts submissions, including one per multi-draw. Shader and upload measure driver method calls. Unbalanced zones invalidate CPU attribution for that frame. External marks use the same QPC clock. Use PresentMon separately for displayed frames and to measure overhead.
- GPU samples cover DX11 Engine.render to the first Present entry and can include submission gaps. Delayed results carry frame IDs. Missing, disjoint or zero samples stay unavailable. OpenGL gets CPU timing and draw counts only.
- GC duration includes rendezvous and bookkeeping. STW is the lower bound inside the verified mark call after rendezvous. GC overlap and GPU time can overlap CPU zones. Heap bytes are allocated pages, not live objects. OS samples are taken once per second. Use repeated post-GC observations to investigate retention.
- No blocking shutdown flush under loader lock. The last partial frame, pending GPU queries and the final writer batch may be absent. Compare the external control with the same setup before trusting internal timing.
