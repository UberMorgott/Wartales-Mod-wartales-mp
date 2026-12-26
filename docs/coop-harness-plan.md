# Local Co-op & Solo Test Harness Runbook

How to run isolated two-instance loopback co-op tests and silent solo perf fixtures without touching the live Steam install or publishing Steam lobbies.

## Architecture (Single-DLL `winmm.dll`)

The test seam is compiled **only** when the `harness` Cargo feature is enabled (`.\tools\build.ps1 -Test` → `dist-test\winmm.dll`, or `--features profiler,harness` for perf runs). Release builds reject `WMP_TEST_SEAM`, `WARTALES_MP_TEST_INSTANCE`, `WARTALES_MP_TEST_SDR`, and `WMP_PROFILER` markers. `tools\harness\setup.ps1` refuses a DLL without `WMP_TEST_SEAM`.

- **Per-instance isolation (`WARTALES_MP_TEST_INSTANCE=N`, `N = 1..9`):**
  - `winmm/src/net.rs`: mutex `Local\wartales-mp-running-N`, loopback master `127.0.0.N:60442`, relay port `1425N` (direct transport on loopback, no UPnP/STUN, no Steam lobby publication).
  - `patcher/src/master_config.rs`: points instance `N` at `127.0.0.N`.
  - `patcher/src/lib.rs` (`disable_steam_lobbies`): strips `steam.create_lobby`, `lobby_invite_friends`, and `lobby_invite_user` in both `harness` and `profiler` builds.
  - `patcher/src/harness.rs`: assigns distinct `X<N>...` player IDs when both instances share one Steam account (`SteamAppId=1527950`, `SteamGameId=1527950`), forces windowed mode and zero volume on frame 1 (unless `WARTALES_MP_BENCH=1`), and polls `%LOCALAPPDATA%\wartales-mp\harness\cmd.txt` every 6th frame from `hxd.App.mainLoop`.
- **Hardlinked game copies (`tools/harness/setup.ps1`):**
  - Creates `D:\WartalesTest\{A,B}` via NTFS hardlinks to the read-only game files (same volume, zero extra GB) plus private copies of writable state (`save\`, `prefs.sav`, `console.json`, `cache\`, and test `winmm.dll`). The real Steam folder is never modified.
  - Each run isolates `LOCALAPPDATA` under `D:\WartalesTest\runs\<stamp>\{A,B}` for separate `shim.log`, `wartales-mp.log`, patched `hlboot.dat`/`sdlboot.dat` copies, and harness files.
- **Join-route modes** (set in the shell before `coop.ps1 start`; both instances inherit them):
  - `WARTALES_MP_TEST_PUNCH=1` — no direct TCP route; joins use the UDP punch route.
  - `WARTALES_MP_TEST_LAN=1` — both players behind one router without hairpin: a dial to the public address lands on the guest itself, a punch gets no answer, only the LAN search finds the host. `=off` — the LAN search finds nobody either.
  - `WARTALES_MP_TEST_LATE_LEAVE=1` — each `lobby/create` becomes create, create, late leave of the first.
  - `WARTALES_MP_TEST_SDR=1` — A hosts on the direct relay and returns a Steam-only code. B uses synthetic Steam ID `S02332211`. The two bridges exchange messages on loopback TCP ports 14600 and 14601 for channels 100 and 101. Real Steam invites, authentication and SDR networking require separate accounts and machines.

## Quick Start (Co-op Loopback)

```powershell
.\tools\build.ps1 -Test                                    # dist-test\winmm.dll
.\tools\harness\setup.ps1 -Saves                           # D:\WartalesTest\{A,B} (re-run refreshes winmm.dll)
.\tools\harness\scenarios\up.ps1                           # launch A & B, host fixture, join by code, start
.\tools\harness\scenarios\spectate.ps1 -Case lockpick      # lockpick | woodcut | ruins | forge | sing
.\tools\harness\scenarios\regress.ps1 -Case chest          # chest | rats | confession
.\tools\harness\coop.ps1 stop
.\tools\harness\coop.ps1 logs -Inst A,B
```

## Direct host and SDR guest

Run from the repo root in PowerShell 7 with A and B stopped. The scenario creates a solo game in A, converts it to co-op with `WARTALES_MP_TEST_SDR=1`, and gives guest `S02332211` a unit. It saves the pair, restarts both copies and loads the generated slot (`-Save save000` by default). No external save is needed.

In a Rat Invasion battle the script kills only B and rejoins by lobby code. It checks the new tunnel, guest ID and unit ownership. On success or failure it stops its instances and restores both copies’ saves.

```powershell
.\tools\build.ps1 -Test
.\tools\harness\setup.ps1
.\tools\harness\scenarios\mixed.ps1
```

## Driver Commands (`tools/harness/coop.ps1`)

- `start [-Keep]` / `stop` — launch or stop harness-owned instances (`-Keep` relaunches into the current run).
- `cmd -Inst A|B -Line '<verb>'` — send an atomic `cmd.tmp` → `cmd.txt` command and wait for `ack.txt`.
- `wait -Inst A|B -Until '<PowerShell expr on $s>'` — poll `dump` until `$s` matches or timeout expires.
- `mark -Root <dir> -Inst A -Tag <tag>` — write a profiler sidecar mark (`perf.ps1` / `docs/profiling.md`).
- `freeze -Inst B` / `thaw -Inst B` — `NtSuspendProcess` / `NtResumeProcess` (background-only simulation of a hung peer to test the 30 s mode-switch barrier).
- `close -Inst B` / `kill -Inst B` — `WM_CLOSE` (soft exit) or `TerminateProcess` (hard crash).
- `logs -Inst A,B` — tail `shim.log` and `wartales-mp.log` for the current run.

> **Background-only rule:** do not use foreground input verbs (`click`, `drag`, `wheel`, `shot`, `key -Hold`) during automated runs. Drive scenarios exclusively with harness verbs + `snap <name>` (`Game.screenshot` to `<run>\<inst>\wartales-mp\harness\<name>.png`).

## Harness Command Verbs (`patcher/src/harness.rs`)

Commands write `<seq> <verb> [arg]` and receive `<seq> <result>` (`ok`, `dispatched`, `nosave`, `nowindow`, `noelem`, `noauth`, `refused`, `nogame`, `error`, `unknown`):

| Category | Verbs |
| --- | --- |
| **State & capture** | `dump` (full JSON state: `lobby`, `mode`, `place`, `pos`, `battle`, `army`, `inv`, `chestItems`, `loot`, `gwins`, `mwins`, `meLock`, `locked`, `hudbar`, `invc`, `chestc`, `upg`, `levels`, `gev`, `bkids`), `snap <name>`, `camtrace <n>`, `ud <key> [val]` |
| **Lobby & session** | `host [saveName]`, `continue`, `solo <saveFile>`, `newgame`, `intro`, `slot`, `join <code>\|auto`, `start`, `welcome`, `backup <n>`, `give <n>`, `savelist`, `listdigest` |
| **Navigation & world** | `enter <placeId>` (use this instead of `console enter` so sub-places keep parent/region), `leave`, `camp`, `walk <x> <y>`, `act <sub>\|?`, `inspect <sub>` |
| **Battle & units** | `endturn`, `learn <i> <skillId>`, `equip <i> <slot> <kind>`, `job <traitId>`, `sheet [i]`, `tree [y]`, `skills <y>`, `ping <x> <y>`, `pingu <k>` |
| **Activities & UI** | `play <Activity> <sub>`, `choose`, `tutorial`, `pick <k>`, `talk`, `craft`, `confirm`, `forgehit <k>`, `song`, `lpstop`, `inv`, `paths`, `put <idx> <n>`, `take <idx> <n>`, `upsel <k>`, `upgo`, `upclose` |
| **Debug console** | `console <line>` — temporarily sets `PREFS.admin = true`, runs `Console.runCommand`, and restores prefs (use only to set up fixtures; exercise the feature under test through real UI/RPC paths). |

Useful console commands for fixture setup: `console battle`, `console battle b RatInvasion`, `console killFoes`, `console win`, `console quit`, `console goto <placeId>`, `console item <Item> <n>`, `console save`, `console confession <id>`.

## Scenarios (`tools/harness/scenarios/`)

- `common.ps1` — shared helpers (`T`, `Go-Place`, `Show-Logs`).
- `up.ps1` — starts A & B, hosts the co-op fixture save, opens a slot, joins B by code, starts, and clears `WaitConnexionCoop` (`welcome`).
- `spectate.ps1 -Case lockpick|woodcut|ruins|forge|sing` — verifies co-op spectating and forge/work mirrors across TowerBad2, PoorHamlet, E1Ruins, T2Forge, and T2Tavern.
- `regress.ps1 -Case chest|rats|confession` — verifies shared chest transfers, Rat Matriarch multi-summon battle sync, and mid-confession rejoin.
- `perf.ps1 -Root <dir> -FromX <int> -ToX <int> -Y <int> [-Inst A] [-Tag S03]` — deterministic world-map walking loop on an isolated solo fixture, wrapped in profiler marks.

## Isolated Perf Benchmarks (`bench-desktop` & `summarize`)

For silent single-instance DX11 and OpenGL benchmarks under `D:\TMP\temp\perf-bench`, launch through `tools/bench-desktop` on a private Win32 desktop and summarize traces with `tools/summarize`:

```powershell
# DX11 (hlboot.dat)
bench-desktop.exe <GAME_DIR> 900
# OpenGL (sdlboot.dat; requires sdlboot.dat in GAME_DIR)
bench-desktop.exe <GAME_DIR> 900 --opengl
# Summarize a captured scene
summarize.exe <run>\A\wartales-mp\profile-<pid>.jsonl --scene S02
```

Full build flags, muted `prefs.sav` validation, private-desktop environment variables, and metric definitions live in [docs/profiling.md](profiling.md).
