# Wartales Weapon Swap (standalone)

The weapon-swap fix from wartales-mp, without the co-op mod.

## What it does

With the weapon-swap perk, the second weapon set normally only takes the same
weapon type as the first (axe + axe). With this DLL either set takes any weapon
type the unit's class can wield. Class restrictions stay as in the game.
Equipping a torch or shield clears only a set that holds a two-handed weapon.

It patches a copy of the game code in memory at start-up
(`%LOCALAPPDATA%\wartales-weaponswap\hlboot.dat`); the game folder is never
modified. If a game update changes the patched code, the DLL logs why to
`%LOCALAPPDATA%\wartales-weaponswap\shim.log` and the game starts unmodified.

## Install

Copy `winmm.dll` into the Wartales game folder (next to `Wartales.exe`).

## Not with wartales-mp

wartales-mp already includes this fix and also ships a `winmm.dll`. Use one
or the other: installing wartales-mp replaces this file, which is correct.

## Uninstall

Delete `winmm.dll` from the game folder. Optionally delete
`%LOCALAPPDATA%\wartales-weaponswap`.

## Build

`.\tools\build.ps1 -WeaponSwap` -> `dist-weaponswap\winmm.dll` (cargo feature
`weaponswap` of the `winmm` crate).
