# wartales-mp

Direct co-op for Wartales. One file, dropped into the game folder.

Wartales arranges co-op through Shiro's master server (`master.shirogames.com`)
and then carries the session over a Steam relay. Both hops are the part that
fails for players in Russia: the rendezvous never completes, or the relay does,
and the session is unusable. The game itself is fine — the meeting place is not.

wartales-mp replaces the rendezvous with an in-process local master inside
`winmm.dll`. The game talks plain WebSocket to `127.0.0.1` instead of Shiro's
servers, and that master selects the transport along the **direct / UDP hole
punch → SDR** ladder:

1. **Direct (and UDP hole punch)** — straight to the host's machine, when the
   host's public port is reachable or NAT hole punching opens a UDP path.
   Neither Shiro's infrastructure nor any relay is in the path.
2. **SDR** — Valve's modern relay network (Steam Datagram Relay) through
   `ISteamNetworkingMessages`, for both the lobby link (channel 100) and game
   traffic (channels 0..7). The host needs no open port or public address —
   Steam invitations and friends-list "Join Game" carry the host's details
   automatically.

Manual codes carry an IPv4 address and a two-byte random tag. The marker
identifies the layout. D uses the default TCP port (12 symbols), C carries
a custom port (15) and P includes TCP and UDP ports for hole punching (20).
The payload checksum covers the tag. Steam-only invitations still use 16
symbols, combined invitations 25 and replies 13. If no
direct/punched path is reachable, use Steam's "Join Game" or a friend
invitation (SDR); manual codes do not silently fall back to SDR. At game start,
`start_transport.rs` always queries `instance/get` and `master::start_answer`
selects the game transport from how the guests actually joined.

The game's own legacy Steam P2P path (`ISteamNetworking`, the old relay that
fails) has been removed: the mod diverts those six calls for good and never
lets them carry traffic, not even as a fallback. If SDR is not available
either, hosting fails with the reasons instead of quietly running on the old
relay.

## Status & Supported Build

Current single-DLL architecture (`winmm.dll`, `VERSION` `0.3.6+`), verified on
**Wartales `v1.0.49997`** (Steam BuildID `27409922`, HashLink v7 bytecode &
SSA JIT), for both **DirectX 11 (`hlboot.dat`)** and **OpenGL/SDL
(`sdlboot.dat`)**. Both Steam SDR sessions and direct join-by-code sessions
(including cross-PC loads, reloads, mid-battle rejoins, and drop-in) are in
active use and covered by unit tests and the local two-instance harness.

## Install

1. Copy `winmm.dll` into the Wartales game folder — the one containing
   `Wartales.exe` (normally
   `...\Steam\steamapps\common\Wartales`).
2. Launch the game the way you always do (Steam, "Play").

That is the whole installation. No launch options, no `hosts` file, no
certificates, no second program, no registry change, no administrator
rights, and nothing injected from outside.

> **Antivirus note.** The released `winmm.dll` is the whole mod: it starts no
> separate exe, is not packed and generates no certificates. A DLL that loads
> into a game process can still draw a heuristic false positive; you can build
> the same file yourself with `.\tools\build.ps1` — see [Building](#building).

## Uninstall

Delete `winmm.dll` from the game folder and, if you like, the
`%LOCALAPPDATA%\wartales-mp` folder (logs and the patched bytecode copy). The
game goes back to vanilla networking on the next launch.

Older versions ran a helper exe and kept a private CA under `%ProgramData%`.
On every start the DLL deletes what they left: `wartales-mp.exe`,
`wartales-mp.exe.new` and `sdr.status` in `%LOCALAPPDATA%\wartales-mp`, and
`ca.crt`, `ca.key`, `master.crt`, `master.key` in `%ProgramData%\wartales-mp`
(then the folder, if empty). Each removal is a line in `wartales-mp.log`.

## No game file is modified

Nothing in the game folder is renamed, replaced or edited. `winmm.dll` is a new
file that Windows loads because it searches the application directory before
`System32` for this name.

The game's bytecode (`hlboot.dat` for DX11, `sdlboot.dat` for OpenGL) is not
modified either. The mod keeps a patched **copy** under
`%LOCALAPPDATA%\wartales-mp\` (`hlboot.dat` / `sdlboot.dat`) and hands the game
that copy when `kernelbase!CreateFileW`/`CreateFileA` opens the file. The
original on disk is only ever read. If a game update breaks any required patch,
the mod refuses the whole image and hands the game its unmodified file instead.

A Steam update will not remove the mod (it is a new file, not a replacement of
one of theirs), and it will not break the game if it does not fit any more.

## Hosting

- **Host:** nothing is required. Only Steam has to be running: the session
  runs over SDR behind CGNAT, a locked-down router, "ten routers deep". If
  the host's public port (`14250` by default) is reachable — the mod tries
  UPnP and learns the external address via STUN, `stun.l.google.com:19302`,
  and Windows Firewall lets `Wartales.exe` in — guests connect direct instead,
  which is faster.
- **Guest:** needs nothing either. Enter the join code the host gives you, or
  use "Join Game" on the host in your Steam friends list.

**Steam visibility and invitations.** When the local player creates a game
lobby, the local master hands its Steam invitation code to the in-process
Steam side, which creates a friends-only Steam lobby and writes the
code to its `invite` metadata without opening the overlay. Publication waits
for Steam readiness and is cleared when the host leaves.
The guest's existing Steam join handler resolves this metadata as before.
Manual "invite friends" still uses the game's original invitation path.

The automatic publication path is covered by local lifecycle tests. Its
friends-list visibility has not yet been checked with a second live Steam
account. The earlier manual invitation path was verified end to end in
v0.1.3: a guest joined from the Steam friends list and played over SDR.

The lobby's own transport is chosen when it is created and logged with the
reason. Direct is chosen only once the port has been **verified**: a
connection from the internet actually arrived on it during this run. A UPnP
mapping plus a public address from STUN is treated as a hint, not proof — on a
real machine it claimed reachability while the port was refused from outside.
Until verified, the lobby runs over SDR, but the join code still offers the
hinted address; the first guest who gets through over TCP
verifies it, and the next lobby is direct.

A click copies the code. Paste it with Ctrl+V. The host generates the tag once
per process and registers its last manual code for reconnects and new lobbies.
Keep it private and restart the game to revoke it. Both sides must update.
Steam invitations retain their Steam route key. Each guest link must resolve
a valid code or invitation before it can join the returned lobby.
Steam-authenticated slots require the same Steam account over SDR after a
disconnect. A voluntary leave before starting frees the slot. On other routes
the shared code admits the group and the game ID selects the slot. It does
not authenticate individual players. No player key is stored on disk.

The host limits failed lookups in a rolling minute to 10 per source IP
and 60 total, including LAN discovery. Punch connections arrive through
the same loopback address. Refusals do not extend the wait or interrupt
an existing connection.

**Windows Firewall.** No rule is needed. SDR is outbound-only, like the
vanilla game's relay. The direct route is optional: a guest tries it for a
few seconds, and if the host's firewall drops it, the guest falls back to
SDR on its own. The mod never checks the firewall and never asks for
elevation; the listener is `Wartales.exe` itself, so Windows may ask once
whether to allow it. Power users who want the direct route can add the
inbound rules once, from an administrator prompt (the UDP one is for hole
punching and optional):

```powershell
netsh advfirewall firewall add rule name="wartales-mp TCP" dir=in action=allow program="<full path>\Wartales.exe" protocol=TCP localport=14250
netsh advfirewall firewall add rule name="wartales-mp UDP" dir=in action=allow program="<full path>\Wartales.exe" protocol=UDP localport=14250
```

SDR needs no rule; without one, sessions still work, over Valve's relay.

Timing: the network side starts before the game's Steam client is ready. Manual
codes need an IPv4 endpoint and do not wait for SDR. If no endpoint is available,
the game asks you to use a Steam invitation instead. Steam invitations that
need SDR may report "Steam relay not ready yet" during startup; retry once
Steam is ready.

What SDR still needs: both players' Steam clients must reach Valve's relay
network. A network that blocks that has no rung left; the mod says so rather
than falling back to the old relay.

## Logs

Two files, both under `%LOCALAPPDATA%\wartales-mp\`:

| File | What is in it |
| --- | --- |
| `wartales-mp.log` | the network side: connections, every master command with its arguments and reply, relay counters, NAT discovery, errors |
| `shim.log` | the DLL's game side: attach, each hook (address or why it failed), each bytecode open with its size and hash, the patcher passes, the SDR transport (ready, or exactly why not; first packet, sessions, counters) |

The previous run of `wartales-mp.log` is kept as `wartales-mp.log.1`. Nothing is
sampled and nothing leaves the machine — this is a debugging aid, not telemetry.
Attach both files to any bug report.

## Verification

- **Unit & integration tests (`winmm/`):** `cargo test --release` in `winmm/`
  loads the built `winmm.dll` (verifying the full `System32\winmm.dll` export
  table and forwarding), hooks real `kernelbase!CreateFileW`, verifies byte-for-byte
  bytecode patching against `hlboot.dat` / `sdlboot.dat` (when installed), exercises
  the six SDR P2P natives and channel-100 master bridge against `steam/fake.rs`,
  and tests master lobby transport selection, mod-version verification, hole-punch
  flows, and direct→SDR cascades (`winmm/src/master/tests.rs`).
- **Patcher tests (`patcher/`):** `cargo test --locked --manifest-path patcher/Cargo.toml`
  validates all required and `optional_perf` passes, HashLink v7 SSA JIT invariants
  (`asm::check_flow`, `jit_globals`, `jit_names`), and `dlc_untouched` byte-identity
  on both DX11 and OpenGL images.
- **Local two-instance co-op harness (`tools/harness/`):** verifies real host/guest
  sessions over loopback direct transport — join by code, reload, battle rejoin,
  host takeover, skill sync, loot, camp/confession, shared chests, spectating,
  and regressions (see [coop-harness-plan.md](coop-harness-plan.md)).
- **Live two-machine & multi-player sessions:** verified end-to-end over both
  Steam SDR (friends-list "Join Game" and invites) and direct join-by-code
  (including cross-PC save loads, battle restarts, drop-in, and 3+ player co-op).
- **Isolated performance profiling (`tools/bench-desktop/`, `tools/summarize/`):**
  private-desktop benchmarks on DX11 and OpenGL (`--opengl`) with opt-in
  `--features profiler,harness` builds (see [profiling.md](profiling.md)).
- **Remaining network caveat:** UDP NAT hole punching depends on router NAT
  behaviour (symmetric NAT blocks it; Steam SDR remains the fallback).

## How it works

The game does not choose its own transport — the master server does. When a
lobby starts, the game asks the master for an instance and the master answers
with a `serverID`; the first character of that string selects the transport.
Whoever controls the master therefore controls how players connect, and the game
needs no patch for it.

`winmm.dll` is loaded by the game at startup and does four things:

1. **Forwards every call through.** Every export is forwarded to the real
   `System32\winmm.dll`, so the game's audio behaves exactly as before.
2. **Redirects the master, in the bytecode.** The `master_config` pass
   rewrites the game's master config (`Const.getMPManConfig`): both master
   hosts become `127.0.0.1` and `ssl` becomes `false`, so the game talks plain
   WebSocket to the master inside the DLL over loopback. No DNS or TLS hook, no
   certificate. If the pass does not match, the whole patched image is refused:
   the game never sends plain text to a public host.
3. **Patches seven bytes of the bytecode, in a copy.** In this build, the client
   timeout path is fatal for every role: about a minute of sitting in a lobby
   ends in a `Null access` crash. Two bytes turn the timeout comparison into one
   that is never true, so the crash cannot fire. Four more relax the
   title screen's "join by code" field, which is built around 5-symbol codes
   (input cap, truncation, validation, submit check), to accept at least 5
   and up to 32 symbols. The input removes whitespace and dashes before
   truncation, including for combined invitations and 13-symbol replies. The last one lifts the requirement that every
   player own a human unit; DLC checks are left as in vanilla. This allows four
   players to start with a modded party of three humans and one animal.
   Units still need owners, and players must finish joining before starting.
   The patches are applied to a copy under
   `%LOCALAPPDATA%`, never to the file in the game folder.

   The same copy is then run through **wartales-tips**, the Rust bytecode
   patcher compiled into `winmm.dll` (source: `patcher/` in this repository, a
   plain Rust dependency of the `winmm` crate; full pass catalogue in
   [patcher/README.md](../patcher/README.md)). It handles HashLink v7 bytecode
   and SSA JIT requirements (including `jit_globals.rs` boxing primitive globals
   into `$WmpGlobals` and `jit_names.rs` guarding `NullCheck` before
   patch-added calls) across both DX11 (`hlboot.dat`) and OpenGL
   (`sdlboot.dat`). Every lookup is by name, never hard-coded index, and DLC
   ownership checks are never touched (`dlc_untouched`).

   **Pass atomicity:** required passes validate all bytecode shapes before
   mutating anything; if any required pass does not match a game update,
   `patch_image` refuses the entire image (`shim.log`: `tips: refused the image,
   nothing patched: ...`) and the game runs its unmodified bytecode (including
   Shiro's original master config) rather than running half-patched. Diagnostic
   (`diag`) and performance passes registered through `optional_perf` validate
   before editing and roll back appended pools via `asm::Snap` on mismatch,
   skipping independently without rejecting the core image.
4. **Moves the game's Steam transport onto SDR.** The game's Steam path is
   built on the deprecated `ISteamNetworking` P2P calls in `steam.hdll`. The
   mod hooks those six calls and re-implements them on
   `ISteamNetworkingMessages` through `steam_api64.dll`, keeping the exact
   semantics the game relies on (per-channel queues, reliability per send type,
   packet boundaries and truncation, the sender's Steam id). The old
   implementations are never called. If SDR cannot be set up, the calls fail
   visibly and `shim.log` says why. The old API's "connection failed" event
   does not exist on the new interface, so when a session the game uses drops
   for good (the other player quit, crashed or timed out) the mod hands the
   game the peer's own goodbye packet once, and the game runs its normal
   disconnect (message, back to the title screen) instead of waiting forever,
   e.g. on a black screen mid scene change. Closing a session is held back
   about a second so the game's own goodbye reaches the other side. The local
   master talks to the other player's master over SDR too (channel 100,
   apart from the game's own channels), by calling the transport directly.

The network side runs on threads of the game process (there is no second
program) and ends with it; a panic in one of them is logged and never takes
the game down. It runs three things:

| Part | Listens on | Purpose |
| --- | --- | --- |
| master | `127.0.0.1:60442`, plain WebSocket | stands in for Shiro's master |
| relay | public TCP port (default `14250`) | carries game traffic between host and guests |
| proxy-link | the same public port | forwards a guest's master commands to the host's master |

The host's master issues a Crockford base32 code. The guest tries TCP
and, for a shared public address, LAN discovery using a hash of the code
on the local network. When the code offers UDP, the guest can also try
hole punching. The host verifies a round trip before opening a relay
connection. SDR and punch tunnels have separate connection limits.
A Steam invitation can combine a direct route with SDR fallback. The guest's game then
connects to the host's relay directly (direct transport) or, when the host's
master decided on SDR, both games take their Steam path and the DLL carries
it over Valve's relay network. The decision travels inside the code and the
player ids the host's master renders, so the guest's master cannot disagree.

On the direct transport, game traffic goes guest to host machine, and nowhere
else.

The full design is in [DESIGN.md](../DESIGN.md) (Russian).

## Building

Project layout:

- `winmm/` — the whole `winmm.dll` (Rust `cdylib`, msvc target): export
  forwarding (`build.rs` generates the thunks from `System32\winmm.dll`),
  hooks (MinHook via the `minhook` crate), the bytecode copy (`hlboot.dat` &
  `sdlboot.dat`), Steam/SDR, optional profiler runtime (`profiler`), and the
  network side (master, relay, proxy-link, punch, NAT).
- `patcher/` — the Rust bytecode patcher (crate `wartales-tips`, vendored
  `hlbc` 0.7.0 with HashLink v7 support), a plain dependency of `winmm`; see
  [patcher/README.md](../patcher/README.md).
- `tools/` — `build.ps1`, `lint.ps1`, the local co-op harness (`harness/`),
  private-desktop benchmark launcher (`bench-desktop/`), and profiler trace
  summarizer (`summarize/`).

Windows with the Rust msvc toolchain (`cargo`, MSVC build tools):

```powershell
.\tools\build.ps1              # dist\winmm.dll: release asset (stripped, not packed)
.\tools\build.ps1 -Test        # dist-test\winmm.dll: local co-op harness build, never ship
.\tools\build.ps1 -WeaponSwap  # dist-weaponswap\winmm.dll: standalone weapon-swap build
pwsh .\tools\lint.ps1          # winmm/ ONLY: fmt, clippy -D warnings (all features), cargo-deny
cargo test --locked --manifest-path patcher/Cargo.toml
cargo clippy --locked --manifest-path patcher/Cargo.toml --all-targets -- -D warnings
cargo test --release --manifest-path winmm/Cargo.toml
```

For isolated performance profiling (`--features profiler,harness`,
`bench-desktop --opengl`, and `summarize`), see [profiling.md](profiling.md).

`build.ps1` takes the version from `VERSION`, refuses a release file that
carries harness or profiler markers (`WMP_TEST_SEAM`, `WARTALES_MP_TEST_INSTANCE`,
`WMP_PROFILER`), and prints the size and SHA256. The tests load the built DLL
as the game does (same export table as `System32\winmm.dll`, working
forwarding), hook the real `kernelbase!CreateFileW`, check the bytecode copy
against real `hlboot.dat` / `sdlboot.dat` (skipped without the game), and drive
the SDR transport and masters against stand-ins. The game folder is only ever
read.

## Licence

CC BY-NC 4.0 — see [LICENSE](../LICENSE). Copyright (c) 2026 UberMorgott.

MinHook (through the `minhook` crate) is BSD-2-Clause and carries its own
copyright. hlbc, vendored under
`patcher/vendor`, is MIT, Copyright (c) Guillaume Anthouard; see
`patcher/vendor/NOTICE.md`.
Wartales is a trademark of Shiro Games. This project is unaffiliated with and
unendorsed by Shiro Games or Valve.
