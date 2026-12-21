# wartales-mp — Agent Guide

Single-DLL (`winmm.dll`) co-op, QoL, and performance mod for **Wartales `v1.0.49997`** (Steam BuildID `27409922`, HashLink v7 bytecode & SSA JIT).

## Repo Layout

- `winmm/` — Rust `cdylib` (`winmm.dll`): `System32\winmm.dll` export forwarding (`build.rs`), MinHook detours (`hook.rs`), in-memory bytecode redirect (`bytecode.rs`, `hlpatch.rs`), Steam SDR P2P replacement (`steam/`), and in-process network stack (`master/`, `relay.rs`, `punch/`, `nat/`, `sdrbridge/`).
- `patcher/` — Rust bytecode patcher (`wartales-tips`, vendored `hlbc` 0.7.0 with v7 support), linked into `winmm/`.
- `tools/build.ps1`, `tools/lint.ps1` — release/test/weaponswap DLL builds and `winmm/` lint gate.
- `tools/harness/` — loopback 2-instance co-op test driver (`setup.ps1`, `coop.ps1`, `scenarios/{up,regress,spectate,perf}.ps1`).
- `tools/bench-desktop/` — private Win32 desktop launcher for silent isolated perf runs (`--opengl` for `sdlboot.dat`).
- `tools/summarize/` — Rust CLI summarizing profiler JSONL traces.

## Dual-Image & HashLink v7 SSA JIT Rules

- **Dual image:** `winmm/src/bytecode.rs` patches both DX11 (`hlboot.dat`) and OpenGL (`sdlboot.dat`). Every pass and test must work on both images (and never mutate the originals on disk).
- **No dead non-`Nop` ops:** HashLink v7's SSA JIT rejects unreachable bytecode blocks; never leave unreachable non-`Nop` ops after terminators (`JAlways`, `Ret`, `Throw`, `Rethrow`, `Switch`). `patcher/src/asm.rs` (`check_flow`) enforces reachability in tests.
- **Primitive globals & `NullCheck`:** `jit_globals.rs` boxes all primitive globals into `$WmpGlobals` (SSA JIT requires pointer-typed `OGetGlobal`). `jit_names.rs` inserts `Nop` after `NullCheck` when arg 0 feeds a patch-added function.
- **Lookup by name only:** never hard-code type/field/function indices across game builds; never patch DLC ownership checks (`dlc_untouched` enforces byte-identity).

## Pass Contract (`patcher/src/lib.rs`)

- **Required passes are atomic:** validate all shapes before editing. Any mismatch logs `<pass> skipped: <why>` and refuses the entire image so the game falls back to unmodified bytecode (never half-patched).
- **`optional_perf` and `diag` passes** skip independently without rejecting the core image. `optional_perf` snapshots append-only pools with `asm::Snap` and restores on `Err`; complete all validation and fallible helper creation **before** mutating any existing `Function` (`Snap` cannot undo in-place edits).

## Build & Verification Commands

```powershell
.\tools\build.ps1                          # dist\winmm.dll (release; rejects harness/profiler markers)
.\tools\build.ps1 -Test                    # dist-test\winmm.dll (harness only, never ship)
.\tools\build.ps1 -WeaponSwap              # dist-weaponswap\winmm.dll (standalone weapon-swap)
cargo build --locked --release --manifest-path winmm/Cargo.toml --features profiler,harness
pwsh .\tools\lint.ps1                      # fmt + clippy -D warnings (all features) + cargo-deny for winmm/ ONLY
```

`tools\lint.ps1` only covers `winmm/`. Also verify `patcher/` and `tools/{bench-desktop,summarize}`:

```powershell
$env:CARGO_TARGET_DIR = 'D:\TMP\temp\perf-bench\cargo'
cargo test --locked --manifest-path patcher/Cargo.toml
cargo clippy --locked --manifest-path patcher/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path tools/bench-desktop/Cargo.toml
cargo test --locked --manifest-path tools/summarize/Cargo.toml
```

## Steam Safety & Bench Isolation

- **Never modify the Steam install** (`Wartales.exe`, `.pak`, `hlboot.dat`, `sdlboot.dat`, saves). Always use hardlinked/isolated copies.
- **Bench runs live under `D:\TMP\temp\perf-bench`** and launch only through `bench-desktop.exe GAME_DIR TIMEOUT [--opengl]` with a game-validated muted `prefs.sav` (`globalVol=0`). Never switch desktops or send live input.
- **Never publish Steam lobbies in bench/harness:** `harness`/`profiler` features strip `steam.create_lobby` / `lobby_invite_*` (`disable_steam_lobbies`) and disable auto-publication in `winmm/`.

## Further Reading

- Architecture & networking: [docs/TECHNICAL.md](docs/TECHNICAL.md), [DESIGN.md](DESIGN.md)
- Bytecode passes: [patcher/README.md](patcher/README.md)
- Local profiling & `bench-desktop`: [docs/profiling.md](docs/profiling.md)
- Loopback co-op harness: [docs/coop-harness-plan.md](docs/coop-harness-plan.md)
