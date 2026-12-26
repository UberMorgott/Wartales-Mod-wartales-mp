# wartales-mp

A mod for **Wartales co-op on Windows (Steam and GOG)** (tested on **Wartales `v1.0.50034`**, Steam BuildID `27594722`, both **DX11 (`hlboot.dat`)** and **OpenGL/SDL (`sdlboot.dat`)**).

The mod replaces Wartales' old connection system, which prevented players in different countries from playing together. It removes the dependency on the developers' servers and adds direct connections between players.

[**Download the mod**](https://github.com/UberMorgott/Wartales-Mod-wartales-mp/releases) · [**Описание на русском**](README.ru.md)

## What's new in v0.3.11

**Every player must update.** v0.3.11 cannot play with older versions.

- Join by code now finds hosts behind the same router. Local discovery also checks Radmin VPN, Hamachi and ZeroTier adapters (#17). Click a lobby code (12, 15 or 20 characters) or a reply code (13) to copy it. Ctrl+V accepts spaces, line breaks and dashes.
- Steam and GOG players can share a game. If a GOG player might join later, have at least one guest **join by code before the host starts**. A game started over Steam alone cannot accept a non-Steam player later.
- Guests can upgrade legendary weapons at the Brotherhood and ping cells or units in battle without crashing (#13). If the weapon has already moved, the upgrade stops before spending gold. Other players cannot move it while payment is pending.
- Shared purchases preserve item quality, skip disconnected players and no longer spend the same item twice. A stack given to a player who disconnects during the transfer is kept for their return.
- Rejoin after a crash or a quick restart. A host reload keeps a returning player's units and items. The four-player limit also applies to returning players.
- **Continue** and solo-to-co-op conversion now check for damaged saves. Fixed a Fief crash, a black screen during overlapping transitions, stuck battle controls after a cancelled skill, and camera and input issues after watching minigames. Other windows can now cover the loading screen.
- Hardened joining and connections, updating is recommended.

We tested mixed play with two and three copies of the game on one PC using an emulated Steam connection. We haven't tested real Steam and GOG accounts together over the internet yet. If it fails, please [send logs from the host and guests](#if-it-does-not-work).

## What it does

Everything below is in the one **winmm.dll**. The game patches are applied in memory to a cached copy of `hlboot.dat` (DX11) or `sdlboot.dat` (OpenGL) when the game starts; the game files on disk are not changed. Each required patch first checks that the game code looks as expected: if any required patch does not match (a different game build), none of them is applied and the game runs its original code (vanilla online play, without the co-op fixes, join by code or the mod's Steam transport). Optional performance and logging patches are checked separately, so if one does not match a future game update it is skipped without turning off the co-op mod.

### Network and lobby

- Disables the old Steam networking protocol that caused connection problems in many countries. It uses modern Steam networking (SDR) instead.
- Removes the dependency on the developers' servers for creating and finding lobbies. Adds a direct connection to the host without intermediary servers when the host's network allows it.
- Changes how the game's existing join codes work: friends now connect directly to the host, bypassing the developers' servers.
- Keeps familiar Steam invitations. A Steam lobby is created automatically with the in-game room.
- Fixes identified reconnection errors and a crash caused by waiting in the lobby.
- Mod-file check on join: a player whose mod files (winmm.dll, and res1.pak if any) differ from the host's is refused at the join with a clear message instead of crashing later in the game.
- Join by code (direct connection) now works for loaded co-op saves, and a host can start the game over the direct connection without hanging. Players are now identified by the game's own player id on both Steam and direct connections.
- At game start the host checks how guests joined. In a mixed group, Steam guests reach the host's relay through Steam and code guests connect directly.
- A guest on another PC who joined by code no longer hangs on the loading screen when the host loads a save, restarts a battle or reloads during the game: the guest's game now reconnects to the host over the same connection it joined by, instead of trying to reach the host on the guest's own PC.
- A guest whose Steam join never connects now gets the game's normal connection error instead of an endless loading screen.
- NAT hole punching for join codes *(experimental, not yet confirmed on a real router)*: when the host's port is not reachable, the guest tries to open a direct UDP path to the host. If the host does not answer within a few seconds, the guest's game shows a reply code; the host enters it in the game's code field, and the guest joins again within 2 minutes.
- Join-code usability & diagnostics (#17): manual join codes accept formatting and look-alike characters (`-`, spaces, lowercase, `O↔0`, `I/L↔1`) end-to-end, use parallel STUN across 7 servers so unreachable LAN IPs no longer poison punch codes, and display real connection and hole-punch diagnostics (including reply codes and a Steam Invite hint) in-game instead of collapsing failures to "Found no game session...".

### Co-op stability

- The mode-switch wait (leaving or entering a town, the tavern or a place, starting a battle) no longer leaves every screen black forever: the host drops a player who has not answered after 30 seconds and reloads them into the running game; a player who joins during the switch is let in after it.
- An error in the game's handling of a network message is logged instead of ending the whole co-op session.
- DLC ownership checks are untouched (vanilla): DLC content and the save's DLC markers follow the game's own rules.
- Post-battle loot with a damaged or injured squad: the screen no longer tears itself down and rebuilds every frame while the "repair all" / "cure all" availability changes, which could leave loot items and **Take all** dead (hover sound repeating, clicks lost). The buttons now just turn on and off. *(Vanilla bug.)*
- A co-op load no longer waits forever for a player who disconnected before they were ready to start, and a reconnecting player is no longer counted twice. *(Vanilla bug.)*
- Loading a save, restarting a battle or reloading from the pause menu in a co-op game no longer hangs on the loading screen when some players of the save are not in the session: the host keeps the lobby's list of absent players across the reload. *(Vanilla bug.)*
- When the host loads a save inside a running co-op session, the other players no longer hang on an endless loading screen: the mod keeps the Steam connection to each player open while the game restarts its own session, so the reload also works on slow or unstable networks.
- After the host reloads, no player hangs on an endless loading screen any more because one player's network data was dropped: when Steam has no room to send a message right away, the mod now holds it and sends it as soon as Steam can, instead of losing it.
- A player who reconnects during a battle no longer stays on the loading screen forever: the host replays the battle's start to that player. *(Vanilla bug.)*
- A guest no longer freezes at the end of a battle after rejoining it mid-battle.
- A player who leaves during a battle no longer blocks it: the host can play that player's units (also a turn they had already begun) until they come back; the units stay theirs and they take them over again when they rejoin. *(Vanilla bug.)*
- The host no longer crashes when two lobby creations finish at the same moment (a left lobby's late connect result is ignored).
- Clients no longer freeze when an enemy summons units and hits them in the same moment (for example the Rat Matriarch's howl spawning rats): the client makes the new units alive before it runs the host's battle messages. *(Vanilla bug.)*
- A client no longer freezes when an enemy summons several units at once (for example several rats): every new unit is tied to the battle before the client starts setting them up, preventing `Null access .grid` in `HealthBars.rebuild`. (#8) *(Vanilla bug.)*
- The owned tavern's daily report on the other players' screens no longer shows every value as a loss (all red, as if the tavern had been reset): the host now sends the day's report only after it is filled in. *(Vanilla bug.)*
- A guest whose host left or crashed is no longer stuck on a black screen (seen after the host left the owned tavern and quit): the mod notices that the host's session is gone, and the game shows its normal disconnect message and returns to the title. A leaving player's own goodbye is now sent before their connection is closed.
- A failed host relay connect no longer crashes with `"Can't cast SysError to String"` in `mpman.Api.logError`, which used to leave the host loading forever. *(Vanilla bug.)*
- Overlapping no-break screen fades (`Game.fadeTo`) are no longer dropped (`"Interrupted fade"`), preventing lost mode transitions, permanent host black screens, and hanging guests. *(Vanilla bug.)*
- A runaway style pass while the game-over window is built (for example after an escort dies and you press Continue) no longer leaves every button dead on every screen: the UI recovers, the error is logged to **shim.log**, and the normal pause menu opens instead. *(Vanilla bug.)*
- A failed activity of a client (a lost fish or a broken lockpick on Extreme, or a failed activity that injures) no longer freezes fishing or the activity with a "Not allowed" error: the unit's injury is applied by the host and synced to everyone. *(Vanilla bug.)*
- A co-op client no longer runs out of memory after several loads: the game kept every loaded world in a queue that only the host ever empties, so each save load, battle restart or reload on a client added a whole world to memory. *(Vanilla bug.)*
- A battle skill request that the host cancels no longer leaves the client's battle locked (`lockCounter > 0`, clicks, **End Turn** and damage previews dead): the client handles the cancel as a refused request. *(Vanilla bug.)*
- Synchronous battle skills (e.g. weapon swap) whose unlock arrives while locked no longer leave stale weapon passives on the client's skill bar. *(Vanilla bug.)*
- A battle UI rebuild mid-click (a skill-bar drag under 20 px) no longer leaves a removed skill slot stuck to the cursor and blocking all skill clicks. *(Vanilla bug.)*
- Joining or rejoining while a ruins puzzle (`CylinderPuzzle` / `NinePuzzle`) is active no longer hits `Null access .getRotationQuat` in `Activity.initData` (endless loading). *(Vanilla bug.)*
- Camp confessions in co-op (#16): joining or rejoining mid-confession no longer loads forever, and confessions with an empty `PersDefault` intro (`ConfessionHasBeenHurt`, `ConfessionLevelUp`, `ConfessionThirtyPercentKill`, caused by unsynced `Unit._personality`) no longer leave clients on a black screen with ESC blocked. *(Vanilla bug.)*
- 3+ player scene action lockups and lost broadcasts (#13): vanilla `hxbit.NetworkHost.onNewObject` / `unregister` missed `flushSend` before their per-client `targetClient` loop (and cleared `targetClient` unconditionally). *(Vanilla bug.)*
- Roaming trade caravans (including equipment and weapons merchants) spawned on roads no longer stay invisible on co-op clients: vanilla wrote `spline` without syncing `_setSpline` on clients and crashed with `Null access` in `Caravan.getUnitsFollowers` before requesting unit generation. *(Vanilla bug.)*
- Co-op players can now assign teammates' party companions stationed in the owned tavern via the tavern menu (vanilla omitted `allUnits: true` in `TavernMenu.assignUnit`). *(Vanilla bug.)*
- Fief DLC fixes (solo & co-op): fixes vanilla `Fief.onRest` running `updateEffects` before mercenary garrison assignment, `FiefCounterDisplay.update` ignoring `needs` changes, `BaseFiefEffectsHolder.clearSelfEffectCache` skipping `mapApps`, stale partial district/slot caches on entry, and early-load null-deref guards — keeping 3D building plots, roads, and top-bar production/happiness/relation tooltips live-synced for all co-op players with refresh work safely deferred off save-loading. *(Vanilla bugs.)*

### Performance, stutters & freezes *(DirectX 11 & OpenGL, solo & co-op)*

- **Instant Save & Load list**: opening the save menu no longer freezes the game for ~1 second unpacking every save file in your folder. Loading a save still runs the game's full verification.
- **Smooth area transitions (~90% fewer hitching pauses)**: entering and leaving camps, towns, taverns, and dungeons no longer reloads interface styles and fonts from scratch or triggers heavy memory cleanups on every fade.
- **Smoother gameplay & higher 1% / 0.1% low FPS**: cuts wasted per-frame work and memory churn across world-map travel, inventory and chest browsing, ruins, and battles — noticeably steadier frame times and fewer micro-stutters.
- **Lighter HUD & battle UI**: stops redrawing hidden empty HUD layers, reuses screen buffers and resource labels (food/gold), and cuts redundant battle skill-bar, status, and turn-timeline refreshes.
- **VSync & high-refresh-rate (240Hz / 360Hz) fix**: eliminates hardware VSync double-waiting and rough frame-sleep timing so high-refresh monitors feel smooth.
- **Faster OpenGL rendering**: removes redundant texture-slot setup on every draw, boosting OpenGL performance on Windows, Linux, and Steam Deck.

### Co-op play

- Drop-in: a new player can join a running co-op game by code or Steam invite if the connection is compatible and the party has fewer than 4 players. A newcomer owns no units until someone gives them some (camp, unit sheet, Stats tab, **Transfer**). A player who was absent when the save was loaded gets their own units back when they join (units already given away, dismissed or dead stay as they are; after a host restart use **Transfer**).
- No more "waiting for the other players" after the world is loaded: the first player's click decides, as holding the button used to. A burst of clicks runs the action once.
- Leaving a town, the tavern, a place or the owned tavern is never blocked by another player's business: windows and confirms tied to that place are closed, and the shared dialog is ended once no choice is being resolved. Personal windows (unit sheet, inventory) stay open and do not block. A sheet of a unit outside the party (a recruit, a prisoner, an NPC, a class preview) closes when the party leaves; sheets of party units stay open through towns, camps and dialogs and close only for a battle. Only a running mini-game still holds the leave.
- Leaving the camp for the world map is no longer silently refused while another player is busy (strategy table, camp chest, banner editor, an unstarted craft): the request stays pending, their camp window is closed the way its X / Escape does (a strategy choice already made stays, nothing half-applied), and everyone switches to the world map together. Started crafts and a modal window open on the host are waited for; a rest still refuses the leave.
- A player reading a recruit's (or any NPC's) info no longer stops the others from talking to a different NPC or hiring that recruit. Chests, crafts and activities still wait, and so does every NPC while a dialog is open.
- Talking to a unit from the camp reserve or a party portrait waits, like a click on a unit in the camp, while another player is busy (banner editor, chest, craft): it no longer pulls everyone into the dialog and leaves that player on a black screen.
- Pings: in battle the pinged cell, or the whole footprint of the unit standing on it, blinks for three seconds on every player's screen in the pinging player's nickname colour, and a pinged unit's outline blinks too; the old ripple rings are gone. A ping now plays an audible chat sound (at most every 0.3 s). Everywhere, the ping marker now lands where the pinging player's cursor is, instead of floating or sinking into the scenery for the others (its depth was read at UI coordinates, not render pixels).
- Battle timeline: while a player unit acts, the first diamond (bottom left) shows its portrait instead of the crossed swords, with the nickname of the player who controls it above, in that player's colour. Back to the swords when nobody acts; blank during the enemy turn.
- Co-op battle status list above and left of that diamond, during your side's round: one row per player with units still alive, nickname in the player's colour; `» acting`, a green check (already took their turn this round), a red cross (still waiting). Long nicknames are cut with `...`.
- Camp: any player may drag any party unit, assign it to a camp tool or move it between the camp and the reserve, not only their own units. Battle control, items and the unit sheet keep the owner rules.
- Caravan follow on the world map, on by default: your caravan follows the player who last moved by their own input (the host when several move at once). Your own click, mouse hold or pad move pauses it; it resumes 1 s after you arrive. Press **F** to turn it off for yourself (remembered) and again to turn it back on.
- Co-op player markers (the screen-edge locator and the minimap arrows) show the player's nickname instead of P1..P4, in the player's colour. Nicknames longer than 12 characters are cut with `...`.
- ALT highlight on the world map: holding the Outlines key (ALT) outlines the chests, gather nodes, treasure, tracks and other interactive elements on screen, as inside places; release clears them. Local only. Map places and roaming parties are not covered.
- Party-wide inventory: dialog, crafting, repair and healing costs, fishing hooks and lockpicks are paid from your inventory, the chests and then the other players' inventories, and the counts on screen include the other players' items (fishing and lock picking no longer stop at 0 hooks / lockpicks while the chest or another player has some). The injury heal panel lists remedies the other players carry, and recipe ingredients in the Grimoire and item tooltips are no longer shown missing (red) when the chest or another player has them.
- Shared chest panel: sort, quick stack (move your items the chest already holds) and take similar buttons.
- The shared camp chest is available in a co-op game started from a solo save (players who joined later); before, the chest button and panel were missing on the world map until the host made camp. *(Vanilla bug.)*
- Inventory panels stay open in co-op during confessions and ruins instead of vanilla's host-only un-restored hide, and `GameInventory.rebuildInventory` no longer strips the item grid from an open inventory panel during battle (solo & co-op). *(Vanilla bugs.)*
- Other players' inventories: a new bottom-bar button (co-op only) with a flat-beige supply-crate icon (`FiefMenuTroupSupply`) and group badge (`TavernStaff`) matching the rest of the bar (tooltip `"Other players' inventories (Co-op)"`) opens one panel per other connected player at the left edge of the screen, draggable (positions kept). Full access, both ways: right click an item in a player's panel to take it (shift: choose the amount); while the panels are open, ctrl + right click an item in your own inventory to give it to the player whose panel you last hovered or clicked (ctrl + shift: choose the amount). To equip someone else's item, take it first. Dragging items onto or out of another player's panel is blocked. Every player needs this version: an older one refuses the transfer.
- Forging is visible to the other players: while a player forges, everyone else in that place sees the worker at the anvil hammer, with each hit's particles and sound (perfect / good / bad) and the success or fail gesture at the end. Their camera, UI and controls are not touched. Every player needs this version: an older one shows a far-away ping and its sound instead.
- Shared mini-games (fishing, mining, wood cutting, lock picking, singing, gambling, the ruins puzzles) no longer take over the other players' screens: only the player doing it gets the mini-game window and camera; everyone else keeps their own camera, inventory and controls and watches that player's character do it in the scene. Every player needs this version.
- Archery and the progress-bar activities (studying, money laundering, dismantling, altering, snaring, tracking, ...) are visible to the other players too: the character doing it makes a work motion for each click or shot, in a place or in the camp. Their camera, UI and controls are not touched. Every player needs this version: an older one shows a far-away ping and its sound instead.
- The bard's tavern song is visible to the other players: everyone else in the tavern sees the singer's song animation. Every player needs this version.
- **Take all** button on the post-battle loot screen, and a take-all icon on searched barrels, crates and chests and on dialog item grids.
- Item tooltips no longer swallow mouse input: a tooltip pushed over the hovered slot could make loot items unclickable and keep re-opening itself.
- Career Plan fix: a client could see "+2" on level-up and get only "+1". The host now grants the extra point on top of its own current offer, ignores a grant when the unit has no aptitude point left, and drops a stale second request.
- Lets you start even if a player has no human character assigned. For example, four players can use a modded starting party of three humans and one animal.

### Gameplay and interface

- The load list shows the kind of each save next to its name: (Autosave), (Quicksave) or (Manual), so auto, quick and manual saves of one campaign no longer look alike. The list is sorted newest first, the autosave included (before, the autosave was always on top, even when older).
- Enemy friendly fire: area attacks cast by enemies also hit their own allies (never the caster), as player area attacks already do.
- Switching a unit's profession keeps the experience earned in the old one, and applies at once without the confirm window.
- Hold-to-confirm rings fill three times faster.
- The second weapon set (weapon swap perk) takes any weapon type the unit's class can use, for example an axe in one set and a mace in the other; before, both sets had to hold the same weapon type. The off hand is still shared: a two-handed weapon in either set leaves no room for a shield or torch, so equipping one takes off only the two-handed weapon and the other set keeps its weapon.
- The battle skill bar no longer shows pages without any skill (slots kept for skills of the other weapon set, items or statuses could leave whole pages empty). Your own layout stays as you arranged it, empty slots included; drag skills between slots and pages (hold over the page arrow to switch pages) to spread them over several pages. Passive skills are listed in their normal order instead of reversed (vanilla `SkillBar.init` added passives at index 0 and left empty pages). *(Vanilla bug.)*
- Enemies of a higher level than your squad can drop their worn equipment (weapons, armor, trinkets); before, anything above your best unit's level never dropped. Armor drops even if none of your units' classes can wear it (keep it for a later recruit, or sell it).
- Named champions and bosses can drop their worn equipment too, with the same chance as other enemies (their signature weapon still always drops). Their unique items marked as not lootable stay excluded, and arena champions keep their gear, since the arena gives it as a reward.
- The battle's guaranteed piece of enemy equipment comes from a random fallen enemy instead of whichever enemy the game listed first. Stronger enemies are more likely (the odds grow with the square of the level and are doubled for a champion or boss), so it no longer comes from the same enemy every battle. A boss's always-dropped signature weapon no longer uses up that guaranteed piece.
- The chance of extra enemy equipment beyond the guaranteed piece scales with the battle size: small fights give a bit more, large fights a bit less than before, about one extra piece per ten fallen enemies at any size (the counter that raises the chance after each miss works as before).
- The title screen shows the installed mod version ("Co-op Fix v…") on its own line above the game version, so players can compare versions before joining.
- Popup windows (unit sheet, shops, crafting, ...) and the inventory panels can be dragged by their title row. Positions are kept per window; a double click on the title row puts the window back. Dragging is local only and never clicks the world under the cursor.
- In co-op a client closes its own window (unit sheet and other windows it opened itself) by clicking outside it, as the host always could; before, that click did nothing on a client.
- Skill tooltips show the Valor point cost outside battle for every unit, including the new-game screens.
- In co-op a client's skill bar is up to date at round start (Inhalation and similar skills were greyed out until any action), and a client's skills read the current synced skill values (Inhalation's cost no longer used a stale count). *(Vanilla bug.)*
- Resizable inventory panels (own, chest, other players'): drag the bottom-left corner handle to resize by whole rows (stops above the HUD bottom bar, size kept per panel; double-click on the title row restores the original size and position).
- Clicks only reach the slots a scrolling list shows: a slot scrolled under the chest header no longer takes the click or drag. *(Vanilla bug.)*
- Loading screens with colour-blind mode enabled no longer leak a full-screen render target every frame, preventing VRAM exhaustion and crashes (especially under Proton / DXVK). *(Vanilla bug.)*
- Battle camera: keyboard pan keeps working while rotating with the right mouse button (vanilla skipped the pan block during rotation) and no longer speeds up from `hasDragged` forcing instant follow speed. *(Vanilla bug.)*
- Tooltip keyword panels ("Poison", "Vigilance", ...) wrap into columns instead of running off the screen, and are not shown twice.
- A censer that grants Purge (Remastered) shows its tooltip in chests, shops and other inventories again; before, its tooltip failed every frame, which froze the moved item between cells and dropped the FPS.
- In battle, the shield percentage on a unit's health bars shows the unit's total damage reduction: its Guard together with its own damage-reduction and damage-taken effects (perks, statuses), combined as the game's damage formula does, against an attack without bonuses. Before, it showed Guard only. Attacker-side effects (damage bonuses, Guard ignore, backstab, damage-type resistances) are not included.
- A boss's prepared two-turn skill that its script refuses when it fires (Matthias Lund's Lucilla Vengeance in Remastered) is cancelled and the turn goes on as usual; before, the battle froze on the boss's turn.
- Starting troops larger than the new-game customize screen (it has five spots): instead of crashing ("Missing prefab Camera06"), animals are left off the screen first, then any units beyond the five spots; hidden units belong to the host. Troops of five or fewer look exactly as before.

### Start-screen tooltips

- Hover tooltips on the items shown in the new-game starting-troop preview.
- Class tooltips on the unit lines of the start choices.

### Diagnostics

- Writes game errors, co-op mode-switch steps and forced leaves to **shim.log**, to help with bug reports. This only adds log lines.
- Writes the end steps of every activity and mini-game (ruins puzzles, lock picking, fishing, dice) and every refused co-op network call to **shim.log**, to find where a mini-game freezes. This only adds log lines.
- The start-up window shows how many co-op patches were applied ("Applied N of M") with a progress bar, and says so when some were skipped.
- **shim.log** is no longer flooded by network SYNC lines when the game's network log is on: they are counted instead, so later lines are not lost to the log size limit.
- Writes post-battle loot-window steps (window rebuilds, button states, hovered and clicked elements) and camp-dialog choice / confession rewards to **shim.log**. This only adds log lines.
- Writes battle requests refused while the battle is locked, and the call that took the lock, to **shim.log**, to find what leaves a battle dead. This only adds log lines.

## Install

1. Download **winmm.dll** from **Assets** in the newest release. You do not need the **Source code** archives.
2. Close Wartales.
3. Open the folder containing **Wartales.exe**. In Steam, right-click Wartales → **Manage** → **Browse local files**.
4. Copy **winmm.dll** into that folder, next to **Wartales.exe**. Replace the old mod DLL when updating.
5. Launch the game as usual. For the first few seconds a small **Wartales Co-op Fix** window shows that the mod is preparing the game; it closes by itself when the game window appears. No console windows open. If the mod cannot apply its patches or its network part stops, a message box says so and names the log.

Install the mod on every player's machine. **All players need the same version**: a guest whose mod files differ from the host's cannot join.

**Steam Deck, SteamOS or Linux (Proton):** copy **winmm.dll** next to **Wartales.exe** the same way, then in Steam right-click Wartales → **Properties** → **General** → **Launch options** and enter `WINEDLLOVERRIDES="winmm=n,b" %command%`. Without it Proton loads its own winmm.dll and the mod does not start. Proton players can play with Windows players.

**Standalone Weapon Swap only:** if you want only the mixed weapon-set fix without the co-op mod, see [winmm/README-weaponswap.md](winmm/README-weaponswap.md) (built with `.\tools\build.ps1 -WeaponSwap`). Do not install both DLLs at once — `wartales-mp` already includes it.

## Play with a friend

**Through Steam:** the host creates a co-op game. Once Steam is ready, friends can select **Join Game** in the Steam friends list without waiting for an invitation. Normal invitations still work. Try this first; it usually needs no router configuration.

**By code.** On both Steam and GOG, the host sees **12 symbols** on the default port, **15** on a custom port or **20** with NAT hole punching. Steam sends the 16 or 25 symbols for invitations automatically. They never appear in the lobby.

Click the lobby code to copy it and send it privately to your friend. They can paste it into Join by code with Ctrl+V. The code also works for reconnects and later games hosted in the same session. Restart Wartales to change it. Both players should update the mod before joining. This method needs a reachable direct connection to the host (hole punching may find one through the router). If everyone has Steam, you can also use an invitation.

**Windows Firewall:** the direct route of a code join needs inbound connections to **Wartales.exe** on the host. Allow access if Windows asks. If the prompt was dismissed, the host can add the rules in a command prompt run as administrator (put the game folder in place of `<full path>`):

```
netsh advfirewall firewall add rule name="wartales-mp TCP" dir=in action=allow program="<full path>\Wartales.exe" protocol=TCP localport=14250
netsh advfirewall firewall add rule name="wartales-mp UDP" dir=in action=allow program="<full path>\Wartales.exe" protocol=UDP localport=14250
```

The UDP rule is for hole punching and is optional. Joining through Steam needs neither.

## Update or remove

To update, close the game and replace **winmm.dll** with the new version. To uninstall, close the game, remove that file from its folder and delete the `%LOCALAPPDATA%\wartales-mp` folder (logs and the patched copy of the game code). The mod does not overwrite the original game files. What older versions left behind (a helper program in that folder and certificates in `%ProgramData%\wartales-mp`) is deleted automatically the first time the game starts with this version.

## Known issues

- **Join by code** needs a working path to the host. Local discovery checks LAN and VPN adapters when players share a public IP or the connection loops back to the guest. Over the internet you may need UPnP or a forwarded port if NAT hole punching fails. If everyone has Steam, try a Steam invitation.
- If a co-op edge case still hangs or misbehaves, send **wartales-mp.log** and **shim.log** from every player.

## If it does not work

If a problem remains after everyone updates to the same version, [report it here](https://github.com/UberMorgott/Wartales-Mod-wartales-mp/issues). Say whether you joined through Steam or a code, and include the error message.

The logs, **wartales-mp.log** and **shim.log**, are in `%LOCALAPPDATA%\wartales-mp`. You can paste that path into File Explorer's address bar.

The mod is this one DLL: it starts no separate program, is not packed and installs no certificates. Antivirus software may still flag it. If that happens, include the antivirus name and detection name in your report.

[Technical notes and build instructions](docs/TECHNICAL.md) · [Local profiling guide](docs/profiling.md) · [CC BY-NC 4.0 licence](LICENSE)

Project code and documentation: Copyright (c) 2026 UberMorgott, CC BY-NC 4.0. Third-party components retain their own licences, including [MinHook](https://github.com/TsudaKageyu/minhook) (through the [minhook](https://crates.io/crates/minhook) crate) and [hlbc](patcher/vendor/NOTICE.md).

This is an unofficial mod, not affiliated with Shiro Games or Valve.
