# wartales-tips (patcher/)

The Rust bytecode patcher of wartales-mp. It lives in `patcher/` of this
repository (crate and library name stay `wartales-tips` / `wartales_tips`);
the `winmm` crate depends on it as a Rust library, so `tools\build.ps1` builds it
into `winmm.dll`.

Tooltips on the Wartales new-game **start choice** screen. Hover an item in the
starting-troop preview to see the game's own item tooltip; hover a unit line
("class + trait") to see that class's base skills as the game's skill tooltips.

Nothing new is drawn: the patch rewires the existing `ui.comp.Element` hover
tooltip system onto the preview's `ItemIcon` and `TextFixed` children and adds two
small functions (`ItemTip(icon.item)`, a vertical `Flow` of `SkillTip` per
`unitClass.baseSkills` entry) to the game's HashLink bytecode (`hlboot.dat`).

**Required patches are atomic.** Every pass checks the exact shapes it edits first. A required pass
(or a part of one) that does not match the game build leaves the bytecode
untouched and logs `<pass> skipped: <why>`; `wartales_tips_patch` then refuses
the whole image, naming every mismatching pass, and the shim serves the game
unpatched: a build the co-op set does not fully fit never runs half-patched.
Diagnostics (`diag`) and performance passes registered through `optional_perf`
can skip independently. Optional passes must finish all fallible work before
editing existing functions. The wrapper restores appended pools on failure and
logs the reason without rejecting the core image.

**Save listing** (`save_list`). The listing decoder omits decompression and
signature verification. Loading a save, choosing Continue and converting
a solo save to co-op all run the full corruption check. Conversion checks
before changing the header. A second, independently validated pass opens
the same storage location through `Storage.readInput`. It reads the WTA5
header (1–65536 bytes), checks chunk lengths against EOF, and skips the
signature and payload. It closes the stream on success, short reads and
exceptions. Other formats or layouts fall back to the full storage read.

**Mode transitions** (`css_cache`, `transition_gc`). BaseUI reuses its existing
CSS data and font definitions when the loader returns the same resource.
Each Style gets its own resource list and still runs `reloadFonts`. Replacing
the resource or disposing the game invalidates the key. Only the enter and
leave fade callbacks use a copy of `GC.clear` that resets the entity list and
calls `gc(false)`. The engine's cooldown still permits a major collection.

**Frame rendering** (`hud_render`, `push_targets`). Hidden, empty, unfiltered
HUD layers skip the draw. Other frames reuse the two-slot target array and
refresh both textures. Shader reuse is limited to the default output and the
HUD's immutable output tree when no extra shader text is supplied. Multiple
targets bind before shader initialization. A single target keeps the original
path.

**Resource labels** (`resource_bar`). Cache the formatted food and gold text.
Keep the setters, counters and achievement deltas on the original cadence.

**Frame pacing and OpenGL** (`frame_pacing`, `gl_samplers`). Hardware VSync
mode skips the renderer's software wait. Other modes keep its framerate cap.
SDL's Win32 VSync sleep guard uses 1 ms. Newly linked GL programs assign
sampler units once, retaining vertex and fragment slot numbering.

**Render scratch** (`shadow_scratch`, `world_ocean_trails`, `battle_move_tex`).
Shadow draws borrow a sphere and bounds until their last use. Only auto-shrink
needs the corner arrays. The renderer and battle reuse their own screen passes.
Before the first wake, the ocean samples the engine's black texture. After a
wake, keep the full fade pass. Battle footprints also keep their original fade.

**World and simulation** (`world_load_and_switch`, `systemic_def`, `idle_allocs`).
Use the road index in both directions, read collider children in place and
avoid refreshing unchanged codex locks unless the interaction needs setup or
the city panel exists. Cache script masks and systemic definitions until game
disposal. A prefab or resource version change also resets the definition cache.
Skip null trail loops and empty callback queues, and clear the mount map in place.

**Inventory and ruins** (`inventory_update_perf`, `ruins_update_perf`,
`place_camera_scratch`). Refresh weight on open, rebuild, pick changes and
every 100 ms while visible. Poll the co-op chest every 100 ms when open and
250 ms when closed. Ruins reuse the current mesh collider and refresh positive
light every 150 ms. Recheck zero immediately and run the host flee check every
frame. Place views share a rotation matrix reset on game disposal.

**Battle UI** (`battle_skillbar_keys`, `battle_hud_allocs`, `battle_timeline`).
Refresh skill keys after drag, dirty skills, slot replacement or a first icon
change. Reuse the status visitor and check the current rider during HUD sync.
Compare timeline group heads directly, preserving the game's random lookahead
and AI class comparison.

It also carries one gameplay patch, **enemy friendly fire**: an area attack
cast by a non-player unit also hits that unit's own allies (never the caster),
the way player area attacks already work. Only the area loop of
`Skill.gatherTargets` changes (`src/friendly_fire.rs`): for a skill whose
`allowedTargets` is Enemies it passes `checkValid = false` to
`SkillEval.addTarget` for every targetable unit other than the caster, so
primary-target choice and AI target selection still use the original
`Unit.isValidTarget`. Always on, no toggle.

A co-op fix, **Career Plan extra point** (`src/career_plan.rs`): the client's
`UnitInfo.onBonusAttributeApply` sent `count = offer(attr) + n`, using its own,
possibly stale, level-up offer (a stale offer gives `n` alone, so "+2" became
"+1"), and the host closure applied it verbatim. The client now sends
`-1 - (n + (usedAptitudePoints << 2))`, the offer it saw; the host closure first
requires `aptitudePoints > 0`, then, for a negative `count`, that the encoded
`usedAptitudePoints` is still the unit's (a second confirm sent before the first
one's grant arrived is stale: nothing is granted or spent), and rebuilds `count`
as the host's own `getAttributeUpCounts(unit).get(attr) ?? 0` plus `n`, read
before `usedAptitudePoints++`, the way the regular level-up closure re-checks its
offer. Career Plan may target an attribute outside the offer (every upgradable
attribute gets +/- buttons), so its base is 0 there. `count >= 0` keeps the old
behaviour. All players must run the same
build: an unpatched host would apply the negative count. If the ops do not
match, the fix is skipped (logged).

**Customize slots** (`src/customize_slots.rs`): the new-game customize scene has
five unit spots (`Model01..05`, `Camera01..05`; the count is taken from the
`characterIndex` allocation in the `CustomizeScreen` constructor), and
`CustomizeScreen.initS3d` threw "Missing prefab Camera06" for a sixth unit.
With `excess = units.length - slots`, a unit is hidden when every spot is taken
or it is an animal and fewer than `excess` animals are hidden so far (humans
keep the spots; the troop's own animal goes before the auto-added Pony).
`initS3d` builds no Character for a hidden unit and numbers the shown ones
1..slots; `LobbyState.initAssignments` (host, new game only) creates a hidden
unit's lobby entry with `p = getUser().id`, so `allUnitsAssigned` and
`makeGroups` give it to the host. Same rule, same createTroop order on host
and clients; troops of `slots` units or fewer are unchanged. If the ops do not
match, the fix is skipped (logged).

**Fief co-op** (`src/fief_sync.rs`). Guards null scene objects and interactives
in `FiefDistrict.updateObjects`, `FiefDistrict.updateInteract`,
`FiefSlot.updateObject`, `FiefSlot.updateInteracts`, and the visual-flags
main-building lookup in `FiefCity._updateObjects` against early load/enter
null-dereference. Replaces synchronous extra work during startup/replication
with boxed dirty globals (`objects_dirty`, `effects_dirty`, `view_dirty`,
`in_flush`, reset on `Game.dispose`) triggered by Fief mutations,
`FiefMode.onSwitched`, `Fief._updateEffects`, and relevant `networkSync` setters
(`Fief`, `FiefPlaceData`, `FiefSlot`, `FiefGoal`, Fief-scoped `ent.Place` and
`GarnisonManager`, `FiefEventManager`), flushed at a single readiness-gated
point in `Game.update` right after `initAlive` (requiring `city.states` and
`city.states.array` before any district lookup). Flushing resets cached
`districts`/`slots`/`district` pointers on structural/empty-district updates,
gates effects on `fief.level > 0` and persistent `FiefPlaceData` readiness via
`getData(..., &false)`, runs the root + built-place effects pass with
`clearSelfEffectCache` also clearing `mapApps` unconditionally, rebuilds open
Fief windows, and updates local objects and (independently deferred) view
without broadcast RPCs. An exception in the effects pass is printed as `mp: fief
effects flush failed: ...` and rethrown. Moves `Fief.onRest`'s `updateEffects` after mercenary
garrison assignment, and extends `FiefCounterDisplay.update` to also dirty the
UI when `needs` changes. No new RPCs, save fields, or changes to DLC ownership
checks.

**Co-op: nobody waits** (`src/coop_gates.rs`): every co-op consensus in the
world is decided on the host and already has a vanilla force path (hold the
button until the bar fills). A plain click now takes it, so the first player
who clicks decides: wait-all-players buttons (town/location, camp fire, rest,
debriefs, group fight, travel post, trade route, tavern resume, ...) run on the
first click, cast no vote on mouse-down any more (a gamepad press, which has no
release, goes through `Button.doPadClick` straight to the click) and no longer
show the hold-to-force bar; a repeat click on the same button within 2 s
(same player) or 5 s (another player) of the click that acted is dropped, as the
vote used to swallow it, so a double click or two players clicking Fight/Leave
together run the action once (later clicks act again: re-used buttons work), and none acts while the host's mode-switch barrier runs; a leave request (`Place.setLeaveState__impl`) and a
rest request (`Controller.playerSetRestState__impl`: dropped unless `game.mode`
is a `CampMode`, not forced while already resting) set their state's `forced`
flag; the first player's "next" advances a dialog (`Dialog.checkAllReady` reads the
host's `coopSkipDialogInstanlty` option as on). An open window no longer
locks the others: `Game.getPlayerLocked` and `Player.canCamp` ignore the synced
`hasWindowOpened` (one player reading a character sheet used to block camp,
leaving camp and leaving the tavern for everyone); a player busy with an
NPC/chest/craft (`lockedWith`) still blocks camp (a place leave: see force
leave below). Game modes are global, so a
host transition disposes every client's old mode with its windows. Not
touched: mode-switch load barriers, battle round sync, owner-only confirms,
world-map gathering. Decisions stay on the host; the input (push/pad) and
window-lock changes run on every machine, so all players need the same build.
Each gate is skipped (logged) on mismatch.

**Co-op: force leave** (`src/force_leave.rs`): a leave from a place (town,
tavern, location) or from the owned tavern is never blocked by another
player's business. The Leave button is no longer disabled while another player
is `lockedWith` an entity (`place.lockLeave`, set by scripts and activities,
still hides it). Once a leave is requested (`Place.leaveState.forced`,
replicated), every machine closes its own lock-holding window the way Escape /
Cancel does (`UnitInfo` of an inspected NPC, also the dialog "inspect" choice;
the dialog customize `ChooseUnit` through its cancel, which refunds the cost;
`FiefMandateDetails`, `GarnisonManager`, `CounterChest`; a `Craft` whose
activity has not started, through its own cancel-before-start `onClose`, after
its `Alter` / `Dismantle` sub-window; these three only with no other modal
window over them), never during a fade; their own `onClose` clears the lock. The host polls
`PlaceView.tryClose` every frame and leaves through the normal `syncLeaveMode`
barrier as soon as nothing refuses. A shared dialog is ended by the host with
its own `Dialog.tryClose` (the Leave choice: `allowLeave` -> `leave`) at an
idle choice point only (Leave choice on screen, dialog visible, no leave
running, no modal window over it, no mode switch / pause / fade), then its
choice buttons are reset so a late click cannot leave twice; a scripted
dialog that cannot be left (no Leave choice) keeps the wait. It waits (never
skips) on fades, cinematics, a running mode switch and on started
activities, crafting and gathering, which have no safe cancel and end on their
own. The request stays pending while somebody still asks
(`leaveState.players`; a withdrawn gamepad toggle drops it). The owned tavern
(`TavernMode`): `Tavern.askLeave__impl` (Leave button) and
`Controller.closeTavern__impl` (Escape) no longer drop a refused request: it
stays pending (host global + the replicated, otherwise unused
`Tavern.leaveState.forced`), every machine closes its own lock-holding window,
and the host retries every frame, waiting on a busy player, fade, alive lock
and a running mode switch, then leaves through the vanilla `syncLeaveMode`.
shim.log shows `mp: tryClose refused: <why>`, `mp: leave pending: <why|go>`,
`mp: tavern leave pending: <why|go>` (on change, with the busy player's
`lockedWith`), `mp: leave closes <window>` and `mp: leave ends dialog`.
The camp (`CampMode` -> world map): `Controller.toggleCamp__impl` (Camp
button / Escape, RPC to the host) no longer drops a request that
`GameUI.toggleCamp` would refuse on a busy player (`anyPlayerLocked(true)`),
fade, alive lock, a running mode switch or a modal window on the host: it
stays pending (host global), and `CampMode.update` retries it every frame
until the vanilla body runs (a running rest still refuses, as before). While
a player is locked, the host calls, at most once a second, the vanilla
host-to-all RPC `Tool.closeActionWindow` for every player `lockedWith` a camp
tool; its `__impl` (otherwise only reached from `GridData.removeTool__impl`)
now, in co-op, closes top-down that player's lock-holding windows with the
same guards (the camp tool windows `StrategyTable`, `CampChest`,
`BannerCamp`, `ConverterTool`, `LecternTool`, `Lute`, `Stake` join the list:
no modal window over them; a `Craft` only before its activity starts), each
through its own `close()` -> `onClose`, which clears `lockedWith`. Strategy
toggles apply on click, so closing the strategy table leaves nothing half
done. Camp dialogs are shared DialogOut modes, not camp windows. shim.log
shows `mp: camp leave pending: <why|go>` and `mp: camp leave closes <window>`.
Skipped (logged) on mismatch; the tavern part or the camp part alone when only
it mismatches.
**Hold speed** (`src/hold_speed.rs`): `BaseUI.holdAction`, the one function
behind every press-and-hold ring, divides its duration by 3 at entry
(NPC/entity trigger 0.45 s -> 0.15 s, gamepad place exit and skill-bar arrow
1.95 s -> 0.65 s). The gamepad long-press binding duration is cdb data
(`Const` `Pad_LongPress_Duration`) and is not changed here.
**Activity join** (`src/activity_join.rs`): a guest joining or reconnecting
while a CylinderPuzzle / NinePuzzle runs gets the replicated `ui.win.Activity`
in its full sync, and `Game.start` runs its `initData` before the guest's place
has built any Element 3D object: the camera offset read
`target.obj.getRotationQuat()` threw `Null access .getRotationQuat` and the
guest stayed on the loading screen. Its two NullChecks (`target`, `target.obj`)
become JNull to the block's end (`needUnit`): no target 3D object, no camera
offset (only `_start` reads it, which a late guest never runs). Same op count.
The guest's input stays held by the activity's unit-choice wait until the host
ends the mini-game, as for a guest present at its start.
**Weapon set** (`src/weapon_set.rs`): `st.Unit.getEquipSlots` gave the
Weapon slot `allowed = [secondaryWeapon.inf.type]` with `identicItemType`,
and the SecondaryWeapon slot the same from `weapon`, once the other set was
filled, so set 2 had to match set 1's exact type. Its four `JNull` on
`this.secondaryWeapon` / `this.weapon` become `JAlways` to the same target:
both slots always take the class's `inf.weaponTypes` (minus Shield) without
the exact-type flag. All equip paths (inventory highlight / drop, autoUnequip,
localEquipSlot, load-time recoverInvalidEquips) read these slots; the class
check (`hasCantEquipReasons`) is unchanged. Same op count. Mixed sets (1H +
2H) with an offhand: `ItemSlot.autoUnequip`, for a LeftHand/Shield item on an
`is2HWeaponUser()` unit (2H in either set), cleared every "Weapon" slot, so a
torch or shield emptied both sets; a copy of its own TwoHands test (18 ops)
before that push clears only slots holding a 2H weapon. The synthetic 2H
LeftHand slot getter returned the active weapon even when 1H (shown in the
offhand, passed as `prev`, its bar skill removed); its tail now returns that
weapon only when TwoHands, else `left`.
**Skill bar compact** (`src/skillbar_compact.rs`): `SkillBar.init` rebuilds
`this.skillsLayout` (pages of 10 SkillIcon) from the unit's saved positions,
which keep ids of skills it no longer has, so pages have holes. Right before
init first reads `nbActiveSkillBar` a new `compact(bar)` repacks the icons in
page order into full pages of 10 (last padded with null) and, when the current
page is gone, switches to the last one. Display only: the saved layout changes
only through the vanilla drag save (`saveOrderedSkills`, host-owned RPC). The
passive panel's `addChildAt(icon, 0)` takes `children.length` instead, so
passives keep their order. +2 ops in init, one new function.
**Save kind** (`src/save_kind.rs`): vanilla names every save of a campaign
`header.gameName`, so auto, quick and manual saves look alike in the load
list. `LoadGame.getSaveName` (row title, detail panel, save-over / delete
confirms) now appends the kind from the file name: `autosave.dat` ->
`Texts.ui.autosave`, `quicksave.dat` -> `Texts.ui.quicksave` (localized),
else "Manual". Display only, so it never stacks. `LoadGame.getFileName`'s
player branch returns "" so the row does not show it twice (admin / beta
keep the raw file name).

**Save order** (`src/save_order.rs`): `LoadGame.loadGames` (every load / save
/ co-op list) sorts saves by `header.irlTime`, newest first, but then puts
the autosave on top (`autosaves.concat(games)`), even when it is older. One
op after that concat re-runs the same vanilla sort with the same comparator,
so the whole list is newest first.

**Loot level** (`src/loot_level.rs`): `battle.Debrief.genLoot` keeps a dead
enemy's worn item as a drop candidate through one closure per slot (nine
copies, Debrief.hx:521-531). Each one skipped an item whose `requireLevel` is
above `getReferenceLevel(1.0)` (the best unit's level). The `JSGte` level
compare becomes a `JAlways` to the same target (armor's `canEquip` loop is
skipped by the armor drop below). Same op count; drop chance, pity counter,
NoEquipDrop, ForceDropWeapon, quality and repair stay vanilla. Loot is
generated on the host.

**Armor drop** (same file, `patch_armor_any`): in the same nine closures the
`JTrue` after `item.isType(Armor)` that leads to the "a unit can wear it" loop
becomes a `Nop`, so armor is pushed as a candidate like weapons and trinkets.
Gear no unit can wear stays an ordinary item (stored, sold, dismantled).

**Champion gear** (same file, `patch_champion_gear`): genLoot skipped the
worn-gear roll for every NoEquipDrop class. With `x = flags & (IsChampion |
NoEquipDrop | ArenaChampion)`, the six-op test becomes `x ^ 8 > 16 -> skip`:
the roll runs for a NoEquipDrop champion that is not an arena champion
(named bosses), and creatures (ghosts, rats, The Beast, sea snake, workmen)
and arena champions keep the flag (vanilla arena masters give that gear as
dialog rewards). Items with `disableLoot` stay out through the candidate
closure; ForceDropWeapon, chance and pity counter unchanged.

**Loot order** (same file, `patch_loot_order`): genLoot's worn-gear loop
(Debrief.hx:500-544) walked `state.allUnits.array` in array order, so the
first dead enemy with an eligible item took the guaranteed drop. Two ops
after the loop's array cast make it walk a copy with the dead enemies in a
strength-weighted random order: `units = units.copy(); lootPick(this,
units)`. Appended `lootWeight(state, u)` is 0 for a unit without data /
owner, of the player side or alive, else `min(max(level, 1), 100)^2`,
doubled for a class with IsChampion | IsBoss; `lootPick`, for each slot s,
sums the weights of `units[s..]`, stops at 0, draws
`r = game.state.random(total)` (the host RNG genLoot already uses for the
item, Debrief.hx:535) and swaps the unit where the running sum passes `r`
with slot s. A draw without replacement: the first enemy with an eligible
item (captured animals, NoEquipDrop creatures and all-disableLoot gear have
none) is weight-proportional among the eligible ones. The item inside that
enemy stays vanilla (uniform over the candidates). Vanilla's `firstEquip = false` after a ForceDropWeapon drop
would eat the guarantee when the boss is first, so that Mov becomes a Nop:
the forced weapon no longer counts as the guaranteed worn-gear drop. The
per-enemy loot-table rolls run in the new order (independent odds);state.allUnits is untouched.

**Loot pity** (same file, `patch_loot_pity`): the extra worn-gear roll's
chance (`0.08 + bonuses + equipLootProba * 0.03`, ops 654-700) is multiplied
by `sqrt(8 / N)`, N = dead enemies (at least 1): one `Mul` before the roll's
`JNotLt`, and one call at the worn-gear loop entry to an appended function
that counts the units the loop treats as dead enemies (data, not player side,
not alive, not a captured animal). Expected items per battle at N = 2 / 4 / 6
/ 8 / 10 / 12: 1.10 / 1.32 / 1.57 / 1.81 / 2.04 / 2.26 (vanilla 1.05 / 1.23
/ 1.50 / 1.81 / 2.13 / 2.45). Guarantee, counter and reset unchanged.

**Skill sync** (`src/skill_sync.rs`, issue #2): a round reset
(`battle.Unit.resetTurn`) reaches a client through hxbit `networkSync`, whose
setters never mark the battle UI dirty (`set_skillPersistValues` does, but not
while the battle is locked), so the client's skill bar kept the previous
round's availability (Inhalation greyed) until an action redrew it. On a
client only (`!Game.isAuth`), when the list of `battle.currentUnit` is emptied,
`set_apSkillPlayed` now calls `battle.setUIDirty()` (a flag; the next
`Battle.update` redraws the skill bar, as after an action).
Host and solo are unchanged. Skipped (logged) on mismatch.

**Skill result** (`src/skill_result.rs`): a client's skill request locks its
battle (`lockCounter++`) until the host's answer, whose callback only did
`lockCounter--`. A skill that ends synchronously on the host (weapon swap) has
its broadcast `battleUnlock` reach the client while that lock still holds, so
`battleUnlock__impl` skipped `setUIDirty` and the client's skill bar kept the
old weapon's passive until the next action. The callback now ends like
`battleUnlock__impl`: `if (!isLocked()) setUIDirty()`. Host and solo are
unchanged (the callback exists on the client path only). Skipped (logged) on
mismatch.

**Drag cancel** (`src/drag_cancel.rs`): the battle skill bar's reorder drag
(`ui.comp.Element.onDrag`) runs a per-frame loop that starts the drag after
20 px and ends it only on the slot's own release. `Element.onRemove` cancels a
started drag, not a push still under 20 px, so a skill bar rebuilt in that
moment (a co-op guest redraws it whenever a sync marks its battle UI dirty)
left the drag started on the removed slot with no release ever reaching it: the
icon stuck to the cursor and every skill click was ignored. The loop now first
cancels (`pushedDrag = false; stopDrag(true); return true`) when the element
left the scene (`!allocated`), or on Escape / a right click. Skipped (logged)
on mismatch.

**Loading draw** (`src/loading_draw.rs`, issue #3): `Game.render` drew
`Main.loadingS2d` only once `Game.state` exists. A joining client waits for the
host between `Game.init` (which creates the loading scene) and `Game.start`
(which sets the state) while `hxd.System.mainLoop` keeps presenting frames that
nothing draws or clears, so the loading screen flickered. While the state is
null, `Game.render` now draws the loading scene when one is up, the same call
vanilla makes once a state exists. Nothing changes afterwards or without a
loading scene. Skipped (logged) on mismatch.

**Skill vars** (`src/skill_vars.rs`, issue #2): `ScriptedSkill.initScript`
binds `unit.getSkillPersist(id).vars` into the skill script once, and
`Battle.getOrCreateSkill` caches the skill. On a client, hxbit sync replaces
`battle.Unit.skillPersistValues` wholesale, so cached scripts kept reading and
writing an old map's vars (Inhalation's `getCost` used a stale `vars.used`).
On a client only, `getOrCreateSkill` now rebinds a returned ScriptedSkill whose
`interp.variables["vars"]` is not the current object (and its
`ScriptInterp.checkObjUpdate`) to the vars of the existing map entry (a
missing entry is left alone, never created); skills,
scripts and the cache are kept. Host and solo are unchanged. Skipped (logged)
on mismatch.

**Profession experience** (`src/job_xp.rs`): vanilla already keeps each
profession's level across job switches (`st.Unit.jobsLevel`, a networked and
saved `Map<String, Int>`; `_removeTrait` writes `jobsLevel[tid] = t.level`,
`_addTrait` reads it back), but the progress inside the level, `UnitTrait.xp`,
was lost ("will lose all experience gained as ..."). `_removeTrait` now also
writes `jobsLevel[tid + "#xp"] = t.xp`, and `_addTrait` restores it into a trait
it just created (a `getTrait(tid, null)` lookup before its own `getTrait(tid,
&true)` found none, and `xp` is still 0) and resets the stored value to 0. No hxbit schema change:
the extra keys are plain map entries every reader ignores (they look up job ids),
so saves still load without the mod. Both functions run on the host only; the
xp reaches clients through the existing sync. The switch confirm still shows the
game's "will lose all experience" text. A switch made while playing without the
mod leaves the stored value untouched, so it can come back later as stale
progress. Skipped (logged) on mismatch.

**Diagnostics** (`src/diag.rs`): prints only, changes no behaviour. Every
`shiro.online.Log.logError` message (dropped fades, refused mode switches, a
client refusing a mode it is not in) is printed once it passes the game's own
online error cap and repeat check (`lastERROR`), and the co-op mode-switch barrier prints its steps (`mp:
syncLeaveMode` / `syncEnterMode lockSync= waitLocks=`, `waitForClients
waitLocks= clients=`, `onClientReady` / `onServerReady left= callbacks=`,
`doLeaveMode` / `doEnterMode lockAlives= fading= fadeParams= onBreak= pending=` (what
`waitAlive` waits on), `leave host faded`, `leave all clients ready`, `leave
client alive`, `leave client faded`, `enter client alive`, `enter client faded`); every read is null-guarded. The
shim copies the game's stdout (`hl_sys_print`) into `shim.log` as `game:`
lines (buffered in memory, written by a background thread every 500 ms), so a stuck black screen shows which step never came. Skipped (logged) on
mismatch.

**Post-battle availability check** (`src/debrief.rs`): the co-op
`Debrief.update` compares the repair / cure availability with each button's
`enable` every frame and called `rebuild()` (the whole window) on a mismatch, so
hover and clicks in the loot never landed while it disagreed. Its cure count
walked `getUnitsToRepair()` where `init` and `cureAll` use `getUnitsToHeal()`
(a vanilla mismatch that disagreed for good), and the party-wide counts change
under the open window. One pass, three one-op edits in `update`: the cure loop
reads `getUnitsToHeal()`, and both `rebuild()` calls become
`set_enable(button, desired)`. Skipped (logged) on mismatch.

**Transient tooltip input** (`src/tooltip_input.rs`): the helper-column screen
clamp can move an item tooltip over the hovered slot. Decorative tooltip Icons
inherit blocking Interactive handlers; hitting one outs the slot and removes
the tooltip, then the next stationary-pointer check recreates it. Mouse press
and release can consequently reach different Interactive objects. Scene's
candidate dispatch now skips descendants of transient ItemTip, SkillTip and
TipHelper content using its existing cancelled-candidate continuation, so the
underlying control keeps receiving pointer events. Sticky tips (`keepTips`),
gamepad, keyboard events and other tooltip content retain native handling.
The guarded predicate fails open and changes no persistent input fields.
This repairs a source-proven cycle; the reported multiplayer session has not
been reproduced live with the new DLL.

**Co-op barrier never hangs** (`src/barrier.rs`): every mode switch (town,
tavern, place, battle start) waits on the host for each client's
`onClientReady` (`Controller.waitLocks`), with no timeout and no cleanup, so a
client that reconnected (its old `NetworkClient` stays in `waitLocks`) or got
stuck before answering left every screen black. Host only, three hooks:
`waitForClients` records the phase start; `Controller.update` runs a tick that
(1) drops `waitLocks` entries no longer in `host.clients`, (2) after 30 s
without an answer asks each late client to rejoin: the vanilla
`Controller.reload` RPC (what a host save load sends every client), flushed to
that client alone (`flushProps` + `flushSend` first, then `targetClient`), so
its game reloads, reconnects and full-syncs the state the host moved on to,
getting its own `ent.Player` (and units) back through the vanilla Join
handler's `set_ownerObject`; a kicked client still connected 30 s later is
`stop()`ped; (3) runs the parked callbacks exactly like `onClientReady__impl`'s
tail (copied op for op); (4) ends a dead switch: `lockSyncMode` held with no
step parked (a host step threw between taking the lock and parking its next
step; net_guard logged and swallowed it): its waiting clients are asked to
rejoin at once, then the lock is released, the next queued switch runs, else
`safeFadeOut`, as a switch's last step does. Before, the guest stayed black and
its rejoin's Join was parked until it was disconnected. The host's Join handler parks a Join that arrives
during a switch (`lockSyncMode`, a non-empty wait/callback/queue list, or a
phase begun less than 3 s ago) and the tick replays it when the switch ends (a
switch still running 90 s after a client's own Join disconnects that client instead):
a client full-synced mid-switch would miss the switch's earlier RPCs. Lines in
`shim.log`: `mp: barrier: ...`. Skipped (logged) on mismatch.

**Co-op auto-follow** (`src/follow.rs`): in co-op an open window does not pause
the world map, so `World.update` gets a new `followUpdate` right before
`updateSprint()`. Follow is ON by default for every co-op player; **F** is a
personal opt-out (no world-map binding uses it; a log toast says
"Follow: ON/OFF"; OFF is kept across sessions in
`mpman.Storage` user data `mpFollowOff`, read once per session and written on
F, both under a trap). While following, every 0.5 s the caravan sends the same RPC a ground click
sends, `Controller.playerGoto`, to a point 5 units short of the leader once the
leader is more than 9 away (the leader's own position when that point is not
walkable), then `resetSoftTarget(&true)` like a click without taking the move
priority. Sprint is mirrored with `Controller.playerSetShift` (a moving
leader's synced `flags` bit 8; a resting leader means walk); `updateSprint`
does not send its key-driven shift meanwhile. Leader: only vanilla's synced
`GameState.playerMovePriority`, the player who last moved by their own input
(ground click, mouse hold, pad; an entity click takes it too via
`resetSoftTarget(null)`), or the host while it is unset; but the host while
the host's own move is still going (its target set since it held the priority,
gaps up to 1 s): when several players move by their own input the host leads,
otherwise the most recent mover. Never another follower or just whoever is
moving (that chained the caravans): follow moves never take the priority nor
count as the host's own move. The leader itself does not follow. A manual move
(`Controller.playerGoto` not sent by follow, `playerGotoEntity`,
`BasePlayer.updateMoveHold`) pauses following without touching F: it resumes
1 s after the move arrived (own target seen, then cleared; a client's target
appears only after the host round trip) or, when no target ever shows up
(unwalkable click), 1.5 s + 1 s after the click. No follow in battle, in a
city, on water, in a cutscene, or while the player is locked with an NPC/chest,
waits to enter/camp or has an interaction window; such a gate during a pending
manual move restarts the 1 s idle when it clears. Host logic is untouched: only
vanilla client RPCs; the state is new zero-initialised globals on each machine,
cleared by `World.dispose` (quit or load) except the F choice. Skipped (logged) on mismatch.

**Nicknames on player markers** (`src/marker_names.rs`): the co-op world-map
locator (`ui.comp.PlayerMarker`, clamped to the screen edge) and the minimap
arrow (`ui.comp.PlayerArrow`, also the arrow inside each locator) label the
player with vanilla `Texts.multiplayer.playersArrow[getColor() - 1]` ("P1" /
"И1"). Right after that `playerText.set_text` in both constructors (the call
itself is a jump target, the next op is not), an appended
`markerName(player)` returns `BasePlayer.getUserName()` (plain,
profanity-filtered; `getName` is HTML and `h2d.Text` would print its tags), cut
to 11 chars + `...` when longer than 12, or null when the name is null or
empty; non-null replaces the label through the same `set_text` slot. The colour
is the vanilla `player-<color>` dom class on `playerText`. Local UI only.
Skipped (logged) on mismatch.

**ALT highlight on the world map** (`src/alt_world.rs`): `Element.onOver`
already picks the ALT colour (`isDown("Outlines")` ->
`PREFS.outlineHighlightColor`), but `noOverNoOutline` (Element.hx:652) is true
whenever `game.mode == game.world`, so the colour is wiped for every
non-hovered element; `world.World` has no ALT poll (`PlaceView.update` has
one). (A) that `JEq mode, world -> true` becomes `Call2 r = altWorldGate(mode,
world); JTrue r` (`mode == world && !isDown("Outlines")`); places, ruins and
`DialogOutView` unchanged. (B) after `updateCulling(false)` in `World.update`,
`altWorldEdge(this)` (world mode only): on an ALT edge (state in a new bool
global) it walks `game.state.persistStates` and calls `updateOutline` (vtable
slot, as `PlaceView`) on every `Element` with an `obj`: on press only the
un-culled ones (`obj.flags & 4 == 0`), on release all. (C) the single `Ret` of
`Element.onUpdateCulling` becomes `altWorldCull(this); Ret` (after the lazy
`interact` init): world mode, ALT held, on screen -> `updateOutline`.
Local render state, no network. Places (POI markers) and `ent.Roaming` keep
their own `onOver` and are not covered. Skipped (logged) on mismatch.

**DLC ownership** is never patched: `BasePlayer.hasDlc`, `checkSignature`,
`GameState.hasFeature`, `insertWtdc`, the lobby's `LobbyState.missingDlcs` and
every other DLC check stay byte-identical to the game's (asserted by the
`dlc_untouched` test over the full patch chain).
**Shared chest buttons** (`src/chest_buttons.rs`): the co-op chest panel of the
inventory side panel (`GameInventory.chestInventory`) gets a row of icons at
its top left. Sort: the player panel's sort menu (icon `SortButton`, entries
`Texts.tips.inventory_sort`) applied to the camp chest through the
host-authoritative `st.Inventory.netSortBy` RPC, the call the camp chest window
uses. Quick stack (chest icon, tooltip "Place item in chest"): every stack of
the player's inventory whose item kind the chest already holds moves there;
take similar (`LootAll` icon, "Place item in inventory"): the reverse. Both
use the vanilla slot move `SlotOperation.MoveTo` like the slot UI: local on an
inventory the machine has authority over, else the `networkOperation` RPC (the
host consumes and adds in one step). Built in `GameInventory`'s constructor with
the same domkit calls as the player panel's buttons; skipped (logged) on mismatch.

**Party inventory costs** (`src/party_inventory.rs`): vanilla pays "with chest"
costs (`PlayerInventory.useList(inv, list, checkChest = true)`: crafting,
brewing, repairs, healing, alter, boat work, Confession dialogs) from the
player's own inventory, then the camp chest, then the boat chest, on the host.
A prologue `list = partyPrepare(this, list)` (host only) first checks the whole
list: global items must be held, every other entry must be covered by own +
chest + boat + the other players' inventories; otherwise the list is left to
vanilla (which fails, nothing consumed). Then the part vanilla cannot cover is
taken from the other players in `state.players` order (stolen stacks first) and
vanilla pays the rest. Classic dialogs get the Confession dialogs' scope: a
choice is allowed when the party (global + every player + chest, never equipped
items) holds the item, cost labels count chest + other players, the "same type"
substitution looks at the party, and the cost is paid with `checkChest`.
Tavern event dialogs keep the tavern stock. No new RPC or synced field.
The matching displays (`hasItemWithChest` / `countWithChest`: crafting recipes
and craftable amounts, brewing, repair/heal/alter/boat costs) count the other
players too (GlobalInventory flags `1|2|256` -> `1|2|4|256`); they already
counted the global inventory, the chest and the boat chest on board.
Recipe ingredient rows (`ItemsRecipe`: Grimoire recipe cells and their learn
tooltip, the recipe in item tooltips) called `hasItemWithChest` only when built
with `checkChest`, which those callers never pass; their own-inventory
`hasItem` call now goes to `hasItemWithChest` too (display only: crafting
already pays with `useList(checkChest)`). Grimoire learn costs stay own-only
(the host pays them with `tryUse` on the acting player's inventory).
Activities: fishing hooks (`FishingAction`: counter, cast gate, hook kind) and
lockpicks (`Chest.tryUnlock`'s pick gate, `LockPick` and crime cave counters,
the count before each attempt) count with `countWithChest` / `hasItemWithChest`;
the host's hook wear-out `tryUse` and the per-attempt lockpick `use` go to
`partyTryUse` / `partyUse`: the vanilla call when the own inventory holds
enough, else a one-entry `useList(checkChest = true)` (host: `partyPrepare`,
client: vanilla's RPC to the host). No new RPC or synced field.

**Network handler guard** (`src/net_guard.rs`): in vanilla an exception thrown
while a machine handles network data unwinds through the relay service; on the
host that ends its relay connection and every guest is dropped. Now the game's
own handler bodies run under a trap: every `<name>__impl` call of the 152
generated `networkRPC` functions (701 calls) and the `host.onMessage` calls of
`processMessage`, on the host and on guests. The exception is swallowed only
when hxbit's shared state is provably intact: the handler started and ended
outside any message writer or send (a writer depth counter around every
`NetworkHost` writer and `beginRPC`/`endRPC`) and outside a dispatch, and the
host, its ctx, the input buffer and position, `receivingClient`, the client's
`processID` and a receive generation (bumped per message) are unchanged. Then
`targetClient` is restored, `mp: net: RPC handler <Class.method> threw,
ignored: <error>` and the stack go to shim.log (at most 50 lines a run), and
the impl's result reads as its type's default (an RPC with result answers it).
Otherwise the exception is rethrown (vanilla). Game state the handler changed
before it threw is kept. Not covered, still vanilla: argument decoding,
property sync, object registration, full sync, RPC result callbacks, protocol
errors. Skipped (logged) on mismatch.

**Battle entity batch** (`src/alive_bind.rs`, issue #8): a guest receiving
several new battle entities in one flush ran their inits one by one while the
whole batch was already in `allUnits`, so the first init (HUD, guard lookup)
hit `Null access .grid` on a later entity whose `battle` was still unset.
`Game.initAlive` now binds every pending `battle.Entity` with no battle to
`Game.battle` before its vanilla loop (only what each init assigns first), so
every init runs once, unchanged, on a consistent batch. Skipped (logged) on
mismatch.

**Cancelled RPC results** (`src/rpc_cancel.rs`): when the host gets a call with
a result for an object it does not know, hxbit answers `CANCEL_RPC` (12) and
the caller's `processMessage` only removes the waiting callback, so it never
runs. For a guest's battle skill request (`Battle.executeSkill`: `lockCounter++`,
released by the result callback) that left `isLocked()` true for the rest of
the battle: clicks, End Turn and damage previews dead, nothing logged. Now
`Controller.battleExecuteSkill` notes each call id in an IntMap kept per host
(`host.rpcUID - 1` right after `beginRPC`; cleared by Game.dispose), and when a
noted id of the current host is cancelled the cancel branch first runs its
waiting callback on a zero-filled input (the result decodes as false, like a
refused request, so the lock is released), restores the ctx and prints
`mp: net: RPC result #<id> (battle skill request) cancelled by the host; its
callback ran as refused`. Other cancelled calls stay vanilla. Skipped (logged)
on mismatch.

**Battle lock diagnostics** (`src/lock_diag.rs`, print only): `set_lockCounter`
keeps the call stack of each 0 -> n lock; a refusal while locked prints
`mp: lock: <host refused a skill request | host refused an end turn | end turn
blocked>, lockCounter=<n>, isAuth=<b>, locked since: <stack>` (netExecuteSkill,
Controller.battleUnitEndTurn__impl, Battle.endTurn; at most 40 lines a run).
Skipped (logged) on mismatch.

**Client window close** (`src/window_close.rs`): the modal backdrop click
(`Window.setModal`'s windowRoot onClick, Window.hx:295-300) closes a window on
a click outside it, but on a client it always called `triggerClose()`, the RPC
stub of a host-replicated window, which returns at once for a window that only
exists on that machine (`__host == null`: UnitInfo and every window a client
opens for itself). The client's call now gets `if (__host == null) close()` in
front, as Escape already does (Game.hx:1725-1727); shared windows keep the RPC.
Skipped (logged) on mismatch.

**Own sheet on top** (`src/own_top.rs`): in co-op a modal window of another
player's action that lands in globalUI over this player's open UnitInfo moves
just under the sheet, in `globalUI.windows` (Escape order) and in the draw
order (`s2d.over` of the sheet and everything above it). Hooked at the end of
`Window.alive` (a window replicated from another machine) and of
`Window.netSharing(true)` on the host (a shared window, e.g. a client's barricade
ChooseUnit the dialog script builds after the client's RPC); prints `mp: own
sheet stays over a shared window`. Nothing is hidden or deferred: closing the
sheet uncovers it. Inventory / chest panels are GameUI panels, already drawn
over these windows. Skipped (logged) on mismatch.

**Stale lobby** (`src/stale_lobby.rs`): two lobby creations answered in one
tick (StartChoice's start button has no repeat guard) made the second `Lobby`
constructor leave the first (`mpLobby = null`) before the first's
`host.connect` callback ran (Lobby.hx:759-770, one tick later); its
`onConnected` then crashed the host with Null access `.isLoad`
(`LobbyState.initAssignments`). The callback now returns right after its trace
when its lobby was left; the newer lobby's own callback drives the UI.
Skipped (logged) on mismatch.

**logError cast** (`src/log_error_cast.rs`): `mpman.Api.logError` is the
game's `String` logger behind a `Dynamic` field; its wrapper closure's
`SafeCast dyn -> String` threw "Can't cast SysError to String" when mpman
logged a raw socket error (`RelayHost.connect`'s handler), so `onConnect(null)`
never ran and a host whose relay connect failed loaded forever. The cast is now
`Std.string(e)` (same op count): the error text is logged and the failure path
runs. Skipped (logged) on mismatch.

**Master config** (`src/master_config.rs`): `Const.getMPManConfig` (from
`Main.initMpman`) lists `master.shirogames.com` and `master2.shirogames.com`,
port 60442, `ssl: true`. Both hosts now load `"127.0.0.1"` and `ssl` is
`false` (same op count): the game talks plain WebSocket to the master inside
winmm.dll, no DNS hook, TLS or CA install. Harness builds read
`WARTALES_MP_TEST_INSTANCE=N` (1..9) at patch time and use `127.0.0.N`.
Skipped (logged) on mismatch, which refuses the image: never plaintext to a
public host.

**Fade chain** (`src/fade_chain.rs`): vanilla `Game.fadeTo` dropped a fade
asked for while a no-break one (any fadeIn) ran ("Interrupted fade"), so its
onEnd never ran. Every mode switch parks its next step in its fadeIn's onEnd:
a switch started during another fadeIn (RuinsHallway, battle end, fief/tavern
leaves, a switch queued behind another) left the host black with input
captured and the guests waiting forever. The dropped fade is now queued: the
running fade's onEnd is wrapped to run first, then start the new fade with the
same arguments. Skipped (logged) on mismatch.

**Start transport** (`src/start_transport.rs`). A Steam ID can belong to a
guest who joined by code. The pass changes the `Lobby.isSteamOnly` branch
in `setupPlatform` to a `JAlways` so the host always requests `instance/get`.
The local master checks the guest links at start (`winmm/src/master.rs`).
With a Steam host and only SDR guests it returns the host's Steam ID.
With no guests, direct guests or a mixed group it returns the host's relay.
In a mixed game, SDR guests tunnel to that relay on channel 101. A game
already running on Steam cannot accept a non-Steam guest. For an inherited
lobby, `inherited_start` uses Steam when possible or asks for a new lobby.
The patched callback handles Steam with `p(serverID, null)` and displays
a refusal reason before taking the vanilla failure path.

**Style guard** (`src/style_guard.rs`): domkit's `Properties.applyStyle` saves
the static `APPLY_LOOPS`, counts style passes in it and restores it at the end;
`checkLoop` (run on every node creation, class change and hover) throws
"Infinite loop in apply style" once it passes 100. An exception inside the pass
skipped the restore, so the counter stayed above 100 and every later UI action
on that machine threw the same error until restart (seen in co-op: the
game-over `Pause` window, built when the escort-death popup is confirmed,
threw there; afterwards no button answered on host or guest). Now the pass runs
under a trap that restores `APPLY_LOOPS` and the dirty count, logs
`mp: style: applyStyle threw after <n> passes ...` with the root and the first
12 dirty nodes (component:object; on a runaway loop these are the nodes the
last pass dirtied) plus the full stack, and rethrows. `Controller.gameOver__impl`
runs under a trap too: on an exception it resets `APPLY_LOOPS`, logs
`mp: game over window failed, opening the pause menu instead: ...` with the
stack, closes the half-built window and removes its modal root, and opens the
normal pause menu (Load / Quit) instead, so the host's popup closes and the
session is not bricked. The shim now writes every line of a multi-line game
message (exception + "Called from" stack) and continues long lines instead of
cutting them at 300 characters. Skipped (logged) per part on mismatch.

**Drop-in** (`src/drop_in.rs`): a player who was not in the session can join
a running co-op game by code or Steam invite. Vanilla built the host's in-game
reconnect lobby only when the Pause menu opened (`Game.createLobby`, Pause.hx:133),
and its `getServerID` (Game.hx:3058-3061) refused every user without a
`state.players` entry. Now `Game.gameplayStart` creates that lobby on a co-op
host right away (same guards as Pause, plus `!get_isLocalP2P()`), and
`getServerID` admits an unknown user while `state.players.length` is below the
lobby's `maxPlayers` (4, read from `createLobby`); a full party is still
refused. Log: `mp: drop-in: new player admitted <uid>`. That gate answers in the
lobby, so the host checks the active player count again just before creating
or binding a player. A removed player cannot reclaim a seat someone else
has taken. An active player can reconnect even at 4/4. A refused guest
gets the `Join` message back and returns to the title with the lobby-full text.
A completed join clears the returning ID from `playersRemoved` so the next
host reload preserves that player's units and items.
Log: `mp: drop-in: party full, refused <uid>` (host), `mp: drop-in: the host's
party is full, leaving` (guest). The newcomer owns no
units until someone gives them some: in camp, unit sheet, Stats tab,
Transfer (vanilla `UnitInfo.transferUnit` / `PlayersPanel`; shown in camp
mode only, enabled for the unit's owner; the host owns the units of players
who were absent at load). Transfer clears the unit's camp tool (vanilla). Shapes are validated;
a mismatch skips the pass (logged).

**Returning units** (`src/returning_units.rs`): when a co-op load starts
without some save players, vanilla `Game.removingPlayers` (Game.hx:1029) gives
their units and items to the host and deletes their player, so a player who
drops in later came back with nothing. The host now remembers each absent
player's units (`allUnits` copy, keyed by uid, in a patch-added process-wide
`StringMap`; nothing is saved) and, right after the returning player's
`initContent` in the Join handler (Game.hx:434), `swapOwner`s back every unit
the host still owns and that is still in the troop (units already given away,
dismissed or dead stay as they are). During a battle the hand-back waits:
the battle's unit objects would keep the old owner, so the entry stays pending
and `Battle.disposeBattle` (after `game.battle = null`) runs it for every
player. The map goes with its game (`Game.dispose`), and one left from another
game state is dropped, never used. Items stay with the host. Logs:
`mp: drop-in: remembered units of <uid>`, `mp: drop-in: units returned to
<uid>: <n>`. After a host restart the map is empty; the vanilla Transfer button
still works. Shapes are validated; a mismatch skips the pass (logged).

**Battle takeover** (`src/battle_takeover.rs`): a player who left during a
battle kept their units, and vanilla only marks them `connected = false`
(`BasePlayer.checkConnection`); the battle gate `st.Unit.isControllable`
(Unit.hx:2024, `isOwnedBy(game.me)`) let nobody play them, so a turn the absent
player had begun (`battle.State.startedPlaying`) blocked the battle for good.
On the host only (`game.isAuth`), during a battle, a unit whose owner is not
connected is now controllable (`isControllable` op 0, like vanilla Pit's
`coopIgnoreOwners`), and `Mount.canPlayMount` (Mount.hx:179) counts a rider of
such a player as the host's. Ownership never changes: when the player rejoins,
`connected` is set again and the units are theirs. No new function, no log
line. Shapes are validated; a mismatch skips the pass (logged).

**Camp: any unit** (`src/camp_any_unit.rs`). Any co-op player can move,
assign or reserve any party unit, and assign any party companion stationed in
the owned tavern. The unit branch of `CampEntryEntity.canDrag`
also preserves vanilla dragging for unowned tavern staff. The tavern still
checks edit mode and job. The reserve thumbnail tip, click handler and
`Camp.removeUnit` require `isPlayer()` (owner != null). The host RPCs
(`GridData.netMoveEntry`, `Camp.sendToCamp` / `sendToReserve`) check no
ownership. In co-op (`game.get_isMulti()`), `ui.win.tavern.TavernMenu.assignUnit`
(G5) sets `conds.allUnits = true` on the `ChooseUnit` condition object so any
player can assign teammates' companions in the tavern (solo stays vanilla).
Ownership itself is unchanged.
Single player is unaffected (`me` owns every party unit). `isControllable`
itself, battle control, item actions and the unit sheet keep their owner
checks. Sites are matched structurally. All five sites (G1..G5) are required,
else the pass is skipped (logged).

**Draggable windows** (`src/window_drag.rs`): popup windows and the chest /
inventory side panels can be moved with the mouse; positions are kept. Local
UI only, nothing goes over the network. Vanilla already has a window drag
(Window.hx:525-575) that `Window.init` installs only when `canDragWindow()` is
true (just the map); for every other window the test now jumps to an appended
install: the window's own interactive gets an `onPush` that starts a drag when
the window is modal (`modal != WindowModalMode.None`, so HUDs, title / loading
screens and notifications stay put), the push is in the top 70 px of the
window (header strip) and the window is narrower than 90 % of the screen.
Buttons and the unit sheet's 3D portrait keep their clicks (they sit above the
window's interactive). The `GameInventory` constructor gives the chest and
inventory panels the same drag on their "title" header row (each panel moves
on its own; hiding the chest lets the inventory slide up in the column, keeping
its own offset). Drag sets the offset in the parent flow's `FlowProperties`
(applied after layout, like vanilla), the mouse clamped to the screen; a second
push within 0.35 s resets to the layout position. Release saves the offset with
`mpman.Storage.setUserData("mpWinPos:" + key, ((dx + 32768) << 16) | ((dy +
32768) & 0xFFFF))` (key: the window's class name, e.g. `ui.win.UnitInfo`, or
`GameInventory#chest` / `GameInventory#inv`; removed at 0,0); a window or
panel gets it back when it is built. After every reflow (window resize
included) a moved window / panel is pushed back so 48 px of it stay on screen
and its top edge stays reachable. The map keeps its vanilla whole-body drag
(no saving). Windows whose own `init` replaces `interactive.onPush` after the
base init stay fixed. Header-row elements of a window (default cursor, top
70 px) get their `onPush` wrapped (own handler, then the drag) instead of
passing events on, so their hover and tooltips stay intact. Inventory panels
(chest, inventory, co-op AllInv) also get a small resize handle at the
bottom-left corner: dragging it sets the scroll area to whole 53 px rows
(min 2, max what fits below the panel on screen; width unchanged); the top
stays put (the panels are bottom-anchored, so the offset grows with the
height); the rows are saved as `mpWinSize:<key>` and restored when the panel
is built, and its reflow keeps that many grid rows built (vanilla resets to 6
on open). Every appended function runs under a trap (exceptions
logged as `mp: drag: ...`). The shared functions (`mpDragBegin`,
`mpDragRestore`, `mpDragClamp`, `mpDragPanel`) are reusable for more panels.
Each part is skipped (logged) on mismatch.

**All players' inventories** (`src/all_inv.rs`): a bottom-bar button (co-op
only; `WorldButtonsBar` constructor end, a `flow.button` with the
`FiefMenuTroupSupply` flat-beige supply-crate icon, a `TavernStaff` group badge, and tooltip `"Other players'
inventories (Co-op)"`, enabled like `btInventory`) opens, inside
`GameInventory`'s dom, one panel per other connected player shaped like the
vanilla `#inventory` one (title with the nickname and a Close icon,
`inventory-content` holding `new ui.comp.Inventory(FoundItems, p.inventory, 6,
content)`), draggable through `mpDragPanel(panel, "AllInv#<player index>")`.
A player's `st.Inventory` belongs to its client and its RPCs are owner-routed,
so every cross-player move is a `SlotOperation.MoveTo` executed by the owner of
the source inventory (consume and `target.addItem` in one step; the add to a
foreign inventory is the `netAddItem` RPC to its owner); no hand op, no
Remove + local add. (N) `st.Inventory.networkAllow`'s dead `networkGetName`
block (ops 41-50) now grants modes 0 (host receive) and 6 (caller pre-check)
of RPCs `networkOperation` (7) and `netAddItem` (0) on an owned inventory to
any client with a BasePlayer; modes 1/2 (routing) and 3-5 (sync, register)
stay owner-only, so a call still runs once, on the owner. (S) the slot API's
`networkOperation` closure sends a MoveTo on an owned inventory raw instead of
vanilla's Remove + local add (whose result never comes back from the owner);
containers keep the conversion. (U) take = the vanilla FoundItems right click
(shift: amount), executed by the owner; `ItemSlot.allowPick` / `allowDrop` /
`doPick` / `drop` refuse a foreign slot (FoundItems slot inside a
`ui.comp.Inventory` whose inventory has an owner other than `Game.me`); give =
`ItemSlot.onRightClick` op 0: while panels are open, ctrl + right click on the
own inventory sends `MoveTo(target, stack)` through the slot API (ctrl +
shift: amount box), target = the panel last hovered (`getTipContent` op 0) or
right-clicked, else the first, connected players only; the amount box keeps
the recipient and item it opened with and gives nothing if that player left
or the slot changed meanwhile. `GameUI.update` op 0
closes the panels in battle, while loading, in an arena fight, in solo or when
the HUD was rebuilt, and drops the panel of a player who disconnected. All
players need this build. Appended functions run under a trap (`mp: allinv:
...`); the whole pass is skipped (logged) if any part mismatches.

**Co-op forge mirror** (`src/forge_mirror.rs`): while a player forges, the
other players see that player's worker at the anvil hammer, with each hit's
grade sound and particles and the success / fail gesture at the end; their
camera, UI and input are untouched and no window is created on their side.
Vanilla shares a mini-game only through data.cdb `props.coop` and a window
class with hxbit-synced fields / RPCs (GatherAction); `ui.win.ForgeAction` has
neither, so the others only got the worker parked at the anvil
(`PlaceView.activityUnits.get(element).unitView`). Rather than a data change
plus hand-written hxbit serialization and RPCs on ForgeAction (and a replicated
window taking over every peer's screen), the events ride the existing ping RPC
(`Controller.ping(x, y, z, player)`, any player -> host -> every machine) with
x = -1000000000 (exact in f32: the ping RPC sends its floats as f32), y = the element's hxbit `__uid`, z = code + (a << 2) + (b << 6):
`ForgeAction.init` sends start (0), `setActionDone` a hit (1; a = EScoreTier
A/B/C = perfect/good/bad, b = 1 + the shard's child index), `endActivity` the
end (2; a = ActivityResult index); co-op only, under a trap. `ping__impl` starts
with `if (forgeRecv(this, x, y, z, player)) return;`: any other x is a vanilla
ping; a sentinel one never shows a marker. Skipped for the sender itself and
outside a PlaceView; in a PlaceView, before the worker lookup (at the end the
worker is often gone already), start shows the scene's `allShards` (the metal
pieces on the anvil) as `ForgeAction.init` does on the forging machine
(`flags |= 2`, the visible bit of `h3d.scene.Object.set_visible`) and end hides
them; start remembers the worker's current anim as its idle;
a hit plays ForgeAction's `animHit` ("Forge") once, back to idle on its end,
and 0.4 s later the grade's sound (`game.ui.sfx`) and the vanilla particle
prefabs at the shard (scene `allShards` child), else the `anvil`, else the
worker, removed after 1.5 s; end plays `animSuccess` ("ForgeYes") on Success,
else `animFail` ("ForgeMeh"). shim.log: `mp: forge send <code> <a> <b> <uid>`
and `mp: forge recv <code> <a> <b> <stage>` (5 start, 6 end, 7 hit); a send
that does not happen prints `mp: forge send skip <code> <step>` (1 no game,
2 no controller, 3 solo, 4 no activity, 5 no target, 0 exception). All
players need this build (an older one shows a far-away ping with its sound).
Archery and the UnitAction kinds: see the work mirror below. Skipped (logged)
on mismatch.

**Co-op spectating** (`src/coop_spectate.rs`): a shared mini-game (data.cdb
`props.coop`: fishing, mining, wood cutting, lock picking, singing, gambling,
the ruins puzzles) no longer takes over the other players' screens. Vanilla
starts a coop activity on the host (`a_startActivity` passes `game.me`), so
`ui.win.Activity` is host-owned (`persist = CurrentMode`) and replicated; its
`setUnit` / `start` RPCs run on every machine and `_start` has no owner test:
every player's inventory was hidden, `mode.lockCamera` / `padCursor.locked`
set, the camera faded to the activity camera, the mini-game window opened
(`setWindow`) with a help icon (the `addHelpIcon` RPC, sent by every
machine), and the end faded everyone (`ctrl.netFade(coop)`). The windows
already support spectators (input only for `unit.owner == game.me`; the
worker's anims / props / effects come from replicated state; the host's copy
stays authoritative), so they are kept but hidden. A spectator is a machine
where `spect(act)`: the activity is replicated (`__host != null`), has a unit,
and `unit.owner != game.me`. `_start` gets `g = spectPre(this)` at its entry
(a spectator watching from its own camera: `changeCamera = false`, so no fade or
camera move, and chooseUnit's full-screen wait Interactive removed), and the
vanilla writes such a spectator must not get are skipped, not undone:
`prevInventory = s ? spectInv(this) : ui.showInventory(false)` for every
spectator (`s = spect(this)`; spectInv: the panel's current visibility, so the
end's `showInventory(prevInventory)` keeps it and a client spectator, which
never runs that end, keeps its panel), `if (!g)` before `mode.lockCamera = true`, `padCursor.locked = true` and
`this.cameraSave = ...` (`_cancel` then moves no camera); the start cost, GC
entry, trait level and start sound stay vanilla. onReady's `showTutorial` ->
`spectTut` (no tutorial, the
callback runs at once); the window closure's `setWindow` -> `spectWin` (the
window and its windowRoot invisible: not drawn, no Interactive events, not the
mode's current window, still updated and networked) and `addHelpIcon` ->
`spectHelp` (not sent); `addHelpIcon__impl` returns at once on a spectator;
onActionDone's end `netFade` -> `spectFade` (not replicated when the activity
has a unit with an owner). shim.log: `mp: spectate <id> 1` on each watching
spectator. Unit-less activities (BoardPuzzle, a solved NinePuzzle) stay shared
as in vanilla. Mini-games seen only through the activity camera (LockPick: the
3D lock in front of it; NinePuzzle, CylinderPuzzle: the board) give a spectator
the vanilla start (`g = false`, `mp: spectate <id> 0`); the window and tutorial
rules above still apply (a client spectator's LockPick is the replicated window,
whose `init` builds the lock from the synced lockData). The bard's song (Sing)
is watched from the spectator's own camera: the bard (the activity's unitView)
is a child of the stage `target.obj`, which only the skipped fade-in shows (and
hides its HandTool), so spectPre runs that start half itself (`spectStage`),
and `_cancel__impl` (every machine's end) starts with `spectEnd(this)`, the end
half (onActionDone's closure, which a spectator does not run). Not covered: the unit choice before the start (the host's shared
ChooseUnit, the clients' wait Interactive): which player starts it is known on
the host only (`conds` is not synced). All players need this build. Skipped
(logged) on mismatch.

**Co-op work mirror** (`src/work_mirror.rs`, shared parts in `src/mirror.rs`):
while a player does archery or a progress-bar activity (`ui.win.UnitAction`:
Study, MoneyLaundering, Dismantling, Altering, Snaring, Tracking and every
other activity without its own mini-game window), the other players see that
player's worker work. These activities are local-only (no `props.coop`); the
others see the worker parked at the element in a place (`addUnitToElement`,
when the activity prefab's Tool is visible) or the unit's own camp entry
entity in the camp. Vanilla visuals: UnitAction.click plays "Attack" once on
the worker (its progress bar is 2D); Archery is a first-person bow / arrows /
target scene with shot sounds and no worker anim. So the mirror plays the work
anim read from UnitAction.click ("Attack") once per click or shot, then the
idle, and the idle at the end. Events ride the ping RPC like the forge mirror,
with x = -1000000064, y = the element's hxbit uid (place) or the unit's (camp),
z = code + (camp << 2) + (kind << 3) (code 0 start, 1 hit, 2 end; kind 0
UnitAction, 1 Archery): `workSend` at the entry of UnitAction.init / click and
Archery.init / setWorldPosOnShoot, co-op only and never for a replicated (coop)
activity, under a trap; start remembers the activity, and
`Activity._cancel__impl` (every end, success or cancel) sends the end for it
(`workEnd`). `ping__impl` gets a second `if (workRecv(...)) return;`: skipped
for the sender; the worker is `mirrorWorker(game, y, camp)` (mirror.rs: the
PlaceView `activityUnits` entry or the CampMode `entryEntities` entity whose
`entry.content` is `Unit(u)`, as `Activity.setUnit__impl` finds them); start
remembers its anim as that worker's idle (one entry per worker, so two players
working at once keep their own; the end forgets it), a hit plays the work anim
once (onEnd: that idle looped), the end loops the idle. `mirror.rs` also holds what both mirrors
validate (types, fields, ping RPC, Entity.play, WaitEvent, logging) and the
shared one-shot / idle anim code. shim.log: `mp: work send <code> <kind>
<camp> <uid>`, `mp: work recv <code> <kind> <camp> <stage>` (3 start, 4 hit, 5
end; 1 no worker; 0 the song on the host). The bard's song (Sing, kind 2) is
replicated, but a client spectator's SingAction never registers, so
`SingAction.startSong` sends start and hit for it too: y is the activity's own
hxbit uid and the worker `refs.get(y).unitView` (the bard on the stage; a coop
activity never calls addUnitToElement), "Sing" looped until the end; the host
skips it (its hidden SingAction gets the startSing RPC). All players need this build (an older one shows a far-away
ping with its sound). Skipped (logged) on mismatch.

**Network flush & `targetClient` restore** (`src/net_flush.rs`, issue #13):
`hxbit.NetworkHost.onNewObject` and `unregister` iterate `for (c in clients)`
setting `this.targetClient = c` without flushing `ctx.out` first, so pending
broadcast bytes were sent only to the first non-excluded client, and the loop
unconditionally cleared `targetClient` to `null`. The pass flushes `ctx.out`
before each loop (retargeting incoming jumps), saves `prev = targetClient`, and
restores `prev` instead of `null`.

**Co-op battle timeline HUD** (`src/timeline_hud.rs`, `src/timeline_list.rs`):
during a player unit's turn, the first timeline diamond shows that unit's
portrait and the controlling player's coloured nickname (`timeline_hud`);
above and left of the diamond, `timeline_list` renders one compact status row
per player with living units (`» acting`, green check done, red cross waiting),
rebuilt only when round/slots/unit state change.

**HashLink v7 SSA JIT compatibility** (`src/jit_globals.rs`, `src/jit_names.rs`):
`jit_globals` boxes all primitive-typed globals referenced by `GetGlobal`/
`SetGlobal` into fields of a single `$WmpGlobals` object allocated at
`entrypoint` op 0 (HashLink v7's SSA JIT hardcodes pointer-typed `OGetGlobal`).
`jit_names` inserts a `Nop` between a `NullCheck` and a call to a patch-added
function whose first argument was checked, preventing a JIT NULL-name hash crash.
Two more shapes are miscompiled, and `asm.rs` (`no_jit_unsafe_shapes_in_either_image`)
rejects them in every function of both fully patched images. `overlapping_loops`:
an inner loop must not jump back to the outer loop's head from above its own last
back edge (registers live across the loop are freed too early); leave it to a
label after that edge and jump to the outer head from there. `uninit_catch_regs`:
a register written inside a `Trap` and read from its handler on must be written
on every path before the `Trap`.

**Trade caravan sync** (`src/caravan_sync.rs`): fixes invisible roaming trade
caravans on co-op clients. (A) In `ent.roaming.Caravan.update`, when
`!game.isAuth && spline == null && splinePath != null && splinePath.id != null`
and `world.mesh.roadSplines != null`, hydrates `this.spline` via
`this._setSpline(this.splinePath.id)` before the vanilla `JNull -> Ret` bail
so caravans move and render normally. (B) In
`ent.roaming.Caravan.getUnitsFollowers`, returns `null` when
`super.getUnitsFollowers()` is `null` instead of tripping `NullCheck` before
`Roaming.update` requests `netGenerateUnits()`. Validated before editing;
skipped (logged) on mismatch.

**Join-code diagnostics** (`src/join_error.rs`, issue #17): surfaces diagnostic
`lobby/resolveShortCode` error strings from the local master in `TitleScreen`
instead of collapsing every failure into `JoinError.InvalidCode`. Allocates a
`join_err_msg` String global (cleared at `Lobby.joinCode` and `Game.dispose`),
captures and HTML-escapes the unwrapped error from `MPApi.lastError` in
`MPLobby.requestByShortCode`'s failure closure (ignoring empty, `"null"`, and
`"Invalid join code"` so real invalid codes keep the localized popup), and
passes it straight to `TitleScreen.message` in `TitleScreen.joinWithCode2`'s
result callback when `err == JoinError.InvalidCode` without clobbering
`mod_version.rs`'s `mpModError`. Validated before editing; skipped (logged) on
mismatch.

**Opt-in profiler hooks** (`src/profiler.rs`, cargo feature `profiler` only):
instruments main-loop frame/zone boundaries, HashLink GC hooks, and bounded
DX11 render passes via `std.sys_profile_event` using a reserved positive ID
range (`MAGIC = 0x4000_0000`). Never compiled into release builds; see
[docs/profiling.md](../docs/profiling.md).

## Install

Two ways, pick one:

1. **Bundled in wartales-mp** (recommended, see the [top-level README](../README.md)):
   the co-op mod's `winmm.dll` links this patcher and applies it
   to the copy of the bytecode (`hlboot.dat` or `sdlboot.dat`) it already hands
   the game. Nothing in the game folder is modified. Required passes are atomic:
   if any required pass does not match the game build, the entire patched image
   is refused (`shim.log`: `tips: refused the image, nothing patched: ...`) and
   the game runs its unmodified bytecode. Diagnostics (`diag`) and performance
   passes registered through `optional_perf` may skip independently (logged to
   `shim.log`) without rejecting the core image.
2. **Standalone** (`patcher\dist\`, next to a built `wartales-tips.exe`): run
   `install.cmd`. It finds the Steam install, keeps `hlboot.dat.orig` / `sdlboot.dat.orig` backups and writes the patched files.
   `uninstall.cmd` restores the backups. Re-run `install.cmd` after a game update.

## Build

From `patcher\` (`..\tools\build.ps1` builds `winmm.dll` with this crate inside):

```powershell
cargo build --release                                   # wartales-tips.exe (CLI)
cargo test --release                                    # tests on the real game image skip without it
.\target\release\wartales-tips.exe patch <in.dat> <out.dat>
.\target\release\wartales-tips.exe inspect <in.dat> ui.comp.Element
```

`vendor\hlbc` is hlbc 0.7.0 with two fixes so that reading and writing the
bytecode is byte-identical (see `vendor\NOTICE.md`). Every lookup in the patcher
is by name (types, fields, methods), never by index, so a game update either
patches cleanly or fails with a clear message.

## Licence

CC BY-NC 4.0, Copyright (c) 2026 Morgott. hlbc is MIT, Copyright Guillaume Anthouard.
Wartales is a trademark of Shiro Games; this is an unofficial mod.
