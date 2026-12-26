// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Local co-op test harness: a command file channel (TEST BUILD ONLY: compiled
// with the cargo feature `harness`, i.e. `tools\build.ps1 -Test`; marker
// WMP_TEST_SEAM; the release dll carries none of it, tools\build.ps1 proves it).
// docs/coop-harness-plan.md section 8 lists the verbs.
//
// Two appended functions. `harnessTick()`, called at op 0 of hxd.App.mainLoop
// (every frame, title screen and game alike):
//
//   state 0 (first frame): WARTALES_MP_TEST_INSTANCE unset -> state 1 (off,
//     one global read per frame from then on), unless WARTALES_MP_BENCH is set
//     for a single host (keep the real display mode and save-list identity).
//     When enabled, dir =
//     %LOCALAPPDATA%\wartales-mp\harness\ (the driver creates it), state 2, and
//     the game is silent (Game.PREFS.globalVol = 0 + Main.updatePrefs()) and
//     the window goes windowed: Game.PREFS.displayMode = 0 (in memory) +
//     GraphicsControl.applyDisplayMode(), the options screen's own call.
//   state 2, every 6th frame, inside a Trap:
//     if exists(dir+"cmd.txt"): c = getContent, deleteFile;
//     c = "<seq> <verb> [arg]"   (the driver writes cmd.tmp, then renames)
//       console <line>  the debug console of Game.inst, else of TitleScreen.inst
//                       (AppBase.console): PREFS.admin forced true around
//                       resetCommands + runCommand (Battle/Cheats modes need
//                       get_isAdmin() && canCheat()), restored and the command
//                       set rebuilt after (also when it throws). Ack "dispatched".
//       dump            JSON of the game state -> dir+"state.json"
//       codeclick       run the lobby/reply widget's real click (dump.codeCopy)
//       codereply <msg> show the guest diagnostic via TitleScreen.message
//       codepaste <s>   open Join by code and paste in memory (dump.codeInput)
//       codesubmit      submit that window's current text
//       listdigest      fingerprint ordered save metadata, without logging it.
//       savelist        run the title screen's LoadGame.loadGames without loading
//       host            the newest save (LoadGame.loadGames) through a real
//                       LoadGame window in a Pause.doLoad mode: on the title
//                       screen (solo mode: every save of this player)
//                       convertGame() for a solo save, else loadGame() (co-op
//                       lobby + LoadMultiGame, its join code is dump's
//                       lobby.code); in game reload with Pause.doLoad's
//                       solo / multiplayer mode.
//       continue        the title menu's Continue button (its click handler,
//                       TitlescreenWindow.continueGame); nowindow without one.
//       join <code>     the title screen's join-by-code submit closure (the
//                       only caller of Lobby.joinCode).
//       slot            LobbyState.addSlot() (the lobby's "+": a loaded save
//                       admits a new player only into an opened slot).
//       start           LoadMultiGame.startGame() of the open lobby window.
//       leavelobby      LoadMultiGame.onCancel() of the open lobby window.
//       loadui          TitleScreen.loadGame() (opens the LoadGame window).
//       loadscroll <y>  open LoadGame: gamelist[0].parent.scrollPosY = y; acks
//                       "ok <scrollPosY> <contentHeight> <calculatedHeight>".
//       solo <file>     load an exact local solo save after checking its header.
//       backup <n>      onClick of Pause.backups[n] (the pause menu's backup
//                       button n, a st.SaveKey) of the open Pause window.
//       give <n>        host fixture: Unit.swapOwner (what the vanilla Transfer
//                       button, PlayersPanel.transfer, calls) of the last n army
//                       units it owns (army[0] kept) to the first other player
//                       of state.players; ack "noplayer" without one.
//       camtrace <n>    for the next n frames (every frame, before the 6-frame
//                       gate) `harnessCam()` prints "harness: cam <camera>
//                       <dragMode>": Std.string of battle.state.camera (x, y,
//                       targetX/Y, followSpeed, targetFollowSpeed, ...).
//       ud <key> [int]  Storage.setUserData(key, null): drops one user-data
//                       key (a panel's saved spot or size); with an int: sets it.
//       leave           in a place: getCurrentPlace().setLeaveState(true, false,
//                       null), the Leave button's request (RPC to the host).
//       inspect <sub>   in a place: Npc.inspect(null) of the first NPC element
//                       whose id contains <sub> (the right click's step on the
//                       inspecting machine, netInspect__impl). Ack "noelem".
//       act <sub>       in a place: Controller.playerTriggerAction(mode storage,
//                       element, false), the click's RPC (the host runs
//                       Entity.onAction for this player: an NPC talks, a chest
//                       opens), on the first element whose id contains <sub>;
//                       `act ?` prints "harness: elem <id>" for each. Ack
//                       "noelem" when nothing matched.
//       enter <placeId> GameState.getPlace(id, checkCities = true) +
//                       Place.enter(null, null, null), as the script API's
//                       enterPlace: a town's sub-place keeps its town (the World
//                       console `enter` creates a missing one parentless, in
//                       region Worldwide). dump `place`: {id, parent, region}.
//       play <Activity> <sub>  Controller.startActivity(state.player, element,
//                       activity id, {player: me}, {}, callback), as
//                       Chest.tryUnlock calls it (run it on the host: a client's
//                       callback id is unknown to the host, which asserts at
//                       the activity's end).
//       welcome         the loaded co-op game's "Waiting for players"
//                       (WaitConnexionCoop): its Start = Window.close.
//       sheet [i]       GameUI.showUnit(getUnits()[i]), default 0.
//       tree            the open UnitInfo: switchShowLevelTree (level-tree button).
//       tree <y>        the open UnitInfo: scrollarea.scrollPosY = y (scroll the tree).
//       skills <y>      the open UnitInfo: skillContent.parent.scrollPosY = y (the skill grid).
//       walk <x> <y>    Game.ctrl.playerGoto(x, y, null): the world map click's move.
//       (also: steam.Api.setAchievement returns false at once in the test build)
//       choose          the open ChooseUnit: select its first unit with no
//                       disable reason, validate (Confirm).
//       tutorial        the open Tutorial: close (Continue, runs its callback).
//       intro           close the solo new game's WelcomeMessage.
//       craft / confirm the open Craft: forgeRecipe(selectedRecipe); the open
//                       Confirm: onResult(true), else the open CraftConfirm: onResult().
//       forgehit <k>    the open ForgeAction: validateStep(metalShards[k]).
//       lpstop          the open LockPick: stopActivity (its Leave button).
//       pick <k>        the open Dialog: the k-th Button of its choices gets
//                       Dialog.setClick(netID), the RPC a held choice sends.
//       song            the open SongRepertoire: onSongChoose (Play).
//       endturn         Battle.endTurn (the End Turn button).
//       skill <id>      the skill bar click: Battle.canPlay, setCurrentSkill(the
//                       current unit's active skill <id>):
//                       an instant one (WeaponSwapSword) runs at once.
//       camp            GameUI.toggleCamp (the camp button: make / leave camp).
//       fadecamp        Game.fadeIn(null..) then GameUI.toggleCamp in the same
//                       frame: a camp switch started under a no-break fade.
//       rest            camp: Controller.playerSetRestState(true, true, null),
//                       the forced rest vote (host: netStartRest -> CampFire.rest).
//                       dump `tired` (Simulation.tiredness, synced) and
//                       `hudTired` (RegionHud.tired.value, the fatigue gauge).
//       talk            camp: Controller.playCampConfession(the pending
//                       confession's unit), the talk on the speaker; noelem if none.
//       put <idx> <n>   own inventory slot idx -> the chest panel's inventory;
//       take <idx> <n>  chest panel slot idx -> own inventory: MoveTo(dst, n) run
//                       as the slot api's authority branch (_networkOperation);
//                       "noauth" when this game has no authority on the source.
//       gift <idx> <n>  own inventory slot idx -> the first other player's inventory,
//                       the same MoveTo as the all-inventories give (also when that
//                       player is gone: the give's own check is not run).
//       pay <q> <Item>  a cost of one Item of quality q (-1: any) paid by me through
//                       PlayerInventory.useList(checkChest = true), as a heal or a
//                       craft pays; prints "harness: pay true|false" (its callback).
//       nochest         remove the "Chest" tool from Game.inst.state.get_camp()
//                       (silent: true) and suppress camp_chest's auto-re-add if
//                       present; acks "ok removed" or "ok none" (nogame without camp).
//       job <traitId>   the first unit of me with a job (else its first unit):
//                       removeTrait(old job), addTrait(id), as JobSelector does.
//       learn <i> <id>  Unit.learnSkill(id) of getUnits()[i] (dump army order).
//       equip <i> <slot> <kind>  a drag from the own inventory onto the equip slot
//                       of getUnits()[i] whose identifier starts with <slot>: pick
//                       one of the first cell whose kind contains <kind> into the
//                       hand (_networkOperation PickSingle, leaves the inventory),
//                       BasePlayer._drop, Unit.netEquipSlot(slot, its item, hand item,
//                       cb: a refused equip puts it back), as UnitInfo's slot drop.
//                       dump army: weapon2, left, slots; battle currentUnit:
//                       shield (HealthBars guard counter value; a closed hud is opened
//                       and the bars synced first), shieldShown (its number's tf.visible),
//                       guard, taken, reduce.
//       upsel <k> / upgo / upclose  the open UpgradeConverter (Brotherhood
//                       legendary upgrade): right click on item slot k, click
//                       on Upgrade, click on the X, through Element's own click
//                       path; ack "ok rpc" when the click went to the host.
//                       dump `upg`: net (hosted window) / sel / cost / btn / slots.
//       debriefclose    the open Debrief: left click on closeBtn through
//                       Element.tryClick; ack "ok rpc" when sent to the host.
//       netconfirm      the topmost open ui.win.NetConfirm: left click on
//                       Confirm.yes through Element.tryClick; ack "ok rpc"
//                       when sent to the host.
//       pingcell        ping an empty cell on the middle row of the battle grid.
//       ping <x> <y> / pingu <k>  Controller.ping at world units, or on
//                       battle.state.units[k]; dump `gev` (Game.globalEvent
//                       callbacks pending) and `bkids` (battle.world children).
//       snap <name>     Game.screenshot(dir + name + ".png"): the frame the
//                       game renders itself (3D + 2D), no window or screen access.
//     dir+"ack.txt" = "<seq> ok|dispatched|unknown|nogame|nosave|nowindow|noplayer", and
//     a shim.log line.
//   An exception: "harness: error <exc>" and ack "<seq> error".
//
// `harnessFind(t)` / `harnessFindTop(t)`: the first (or topmost, len-1..0) open
// window of runtime type `t` in TitleScreen.inst.ui, Game.inst.globalUI or
// Game.inst.mode (BaseUI.windows).
//
// `harnessUid(me)`, after mpman.Api.getUser's `makeSteamUser` (the local
// player, built once): both games run on one Steam account and would join as
// one player ("S" + account id hex). Instance N plays as the Session id
// "X" + N + id.substr(1) (User.make: userMap knows it), which its master
// renders as its lobby member id, as it renders every player's own id
// (winmm/src/master/lobby.rs id_of).
// `host` stamps the save's playerId with this id.
//
// Validated before editing; a mismatch skips the pass (logged).

use super::asm::{push_fn, Asm, Regs};
use super::diag::static_fn;
use super::job_xp::str_global;
use super::*;
use hlbc::types::{RefEnumConstruct, RefInt, ValBool};

/// Short forms of the ops the harness emits.
trait Ops {
    fn fld(&mut self, dst: Reg, obj: Reg, field: RefField);
    fn setf(&mut self, obj: Reg, field: RefField, src: Reg);
    fn gg(&mut self, dst: Reg, global: RefGlobal);
    fn int(&mut self, dst: Reg, ptr: RefInt);
    fn if_null(&mut self, reg: Reg, l: &'static str);
    fn if_set(&mut self, reg: Reg, l: &'static str);
    fn if_false(&mut self, cond: Reg, l: &'static str);
    fn go(&mut self, l: &'static str);
}

impl Ops for Asm {
    fn fld(&mut self, dst: Reg, obj: Reg, field: RefField) {
        self.op(Opcode::Field { dst, obj, field });
    }
    fn setf(&mut self, obj: Reg, field: RefField, src: Reg) {
        self.op(Opcode::SetField { obj, field, src });
    }
    fn gg(&mut self, dst: Reg, global: RefGlobal) {
        self.op(Opcode::GetGlobal { dst, global });
    }
    fn int(&mut self, dst: Reg, ptr: RefInt) {
        self.op(Opcode::Int { dst, ptr });
    }
    fn if_null(&mut self, reg: Reg, l: &'static str) {
        self.jmp(Opcode::JNull { reg, offset: 0 }, l);
    }
    fn if_set(&mut self, reg: Reg, l: &'static str) {
        self.jmp(Opcode::JNotNull { reg, offset: 0 }, l);
    }
    fn if_false(&mut self, cond: Reg, l: &'static str) {
        self.jmp(Opcode::JFalse { cond, offset: 0 }, l);
    }
    fn go(&mut self, l: &'static str) {
        self.jmp(Opcode::JAlways { offset: 0 }, l);
    }
}

struct Ctx {
    void_t: RefType,
    i32_t: RefType,
    f64_t: RefType,
    bool_t: RefType,
    dyn_t: RefType,
    str_t: RefType,
    type_t: RefType,
    null_i32_t: RefType,
    arr_t: RefType,
    get_env: RefFun,
    exists: RefFun,
    get_content: RefFun,
    save_content: RefFun,
    delete_file: RefFun,
    println: RefFun,
    std_string: RefFun,
    parse_int: RefFun,
    add: RefFun,
    index_of: RefFun,
    substr: RefFun,
    json_print: RefFun,
    json_rep_t: RefType,
    main_loop_fi: usize,
    dbg: usize,
    /// mpman.Api.getUser and the op after its `makeSteamUser` call.
    get_user: (usize, usize, Reg),
    user_t: RefType,
    user_id: RefField,
    user_name: RefField,
    user_make: RefFun,
    get_user_fn: RefFun,
    save_player: RefField,
    save_file: RefField,
    str_len: RefField,
    game_g: RefGlobal,
    game_cls_t: RefType,
    game_inst: RefField,
    game_t: RefType,
    game_prefs: (RefField, RefType),
    display_mode: RefField,
    apply_display: RefFun,
    /// Game.PREFS.globalVol and Main.updatePrefs (applies the volumes).
    mute: (RefField, RefFun),
    title: (RefGlobal, RefType, RefField, RefType),
    title_ui: (RefField, RefType),
    title_join: RefFun,
    /// `newgame`: TitleScreen.start({startChoice: GameState.randomOptions(), saveName: null}, &true).
    title_start: (RefFun, RefType, RefType),
    random_opts: (RefFun, RefType),
    /// `newgame` troop init: createTroop(sc.troopChoice) -> sc.startGroups = [{units}].
    create_troop: RefFun,
    sc_troop_choice: RefField,
    sc_start_groups: RefField,
    start_group_t: RefType,
    main_g: RefGlobal,
    main_cls_t: RefType,
    prefs: (RefField, RefType),
    admin: RefField,
    console: (RefField, RefType),
    reset_commands: RefFun,
    run_command: RefFun,
    // windows
    win_t: RefType,
    windows: RefField,
    global_ui: (RefField, RefType),
    // host / start / backup
    load_t: RefType,
    load_mode_t: RefType,
    /// Pause.doLoad's LoadGame modes: co-op (lists the running game's saves)
    /// and solo (lists every save of this player).
    load_multi_mode: RefGlobal,
    load_solo_mode: RefGlobal,
    load_ctor: RefFun,
    load_games: RefFun,
    load_current: (RefField, RefType),
    save_header: (RefField, RefType),
    header_multi: (RefField, RefType),
    load_game: RefFun,
    convert_game: RefFun,
    load_gamelist: RefField,
    /// TitlescreenWindow and its continueGame, the Continue button's handler.
    title_continue: (RefType, RefFun),
    title_load: RefFun,
    lmg_t: RefType,
    start_game: RefFun,
    lmg_cancel: RefFun,
    add_slot: RefFun,
    pause_t: RefType,
    pause_backups: RefField,
    elem_t: RefType,
    on_click: (RefField, RefType),
    // dump
    g: GameF,
    lobby: (RefGlobal, RefType, RefField, RefType),
    lobby_state: (RefField, RefType),
    short_code: RefField,
    lobby_players: (RefField, RefType),
    proxy_array: (RefField, RefType),
    unit_t: RefType,
    unit_name: RefField,
    unit_ap: RefField,
    unit_weapon: (RefField, RefType),
    unit_owner: (RefField, RefType),
    player_name: RefField,
    player_connected: RefField,
    bunit_t: RefType,
    bunit_data: RefField,
    bunit_played: RefField,
    active_skills: RefFun,
    can_use: RefFun,
    get_switched_skill: RefFun,
    skill_t: RefType,
    skill_id: RefField,
    skill_mode: RefField,
    battle_t: RefType,
    battle_cur: RefField,
    battle_player_turn: RefField,
    /// Battle.state (battle.State), its `camera` (anonymous: x, y, targetX,
    /// targetY, followSpeed, targetFollowSpeed, ...), Battle.dragMode.
    battle_state: (RefField, RefType),
    state_camera: (RefField, RefType),
    battle_drag: (RefField, RefType),
    /// Battle.skillBar, its skillsLayout (pages of SkillIcon) and
    /// currentSkillBarIndex, SkillIcon.skill (dump `sbar`).
    battle_sbar: (RefField, RefType),
    sb_layout: RefField,
    sb_cur: RefField,
    icon_t: RefType,
    icon_skill: RefField,
    /// GameUI.worldButtonsBar: the HUD bottom bar.
    ui_bar: (RefField, RefType),
    /// mpman.Storage.setUserData (the `ud` verb clears one key).
    set_ud: RefFun,
    state_t: RefType,
    army: RefField,
    /// GameState.players (hxbit proxy), Unit.swapOwner (the vanilla Transfer
    /// button's call, PlayersPanel.transfer), BasePlayer.inventory.
    state_players: RefField,
    /// GameState.getUnits(?filter: ref<i32>), called with a null filter.
    get_units: RefFun,
    ref_i32_t: RefType,
    swap_owner: RefFun,
    player_inv: RefField,
    arr_len: RefField,
    arr_arr: (RefField, RefType),
    game_ui: (RefField, RefType),
    game_inv: (RefField, RefType),
    chest_inv: (RefField, RefType),
    obj_visible: RefField,
    obj_abs: (RefField, RefField),
    flow_size: (RefField, RefField),
    /// GameInventory.inventoryContent; Flow scrollPosY / contentHeight /
    /// minHeight / verticalAlign; Object.y / children; h2d.Object type.
    inv_content: (RefField, RefType),
    /// GameInventory.chestContent (same type as inventoryContent).
    chest_content: RefField,
    flow_scroll: RefField,
    flow_content_h: RefField,
    flow_va: (RefField, RefType),
    obj_y: RefField,
    obj_children: RefField,
    obj_t: RefType,
    /// dump mvis / gvis: Object.parent, Object.getScene, Window.windowRoot.
    obj_parent: RefField,
    get_scene: (RefFun, RefType),
    win_root: (RefField, RefType),
    debrief_win_t: RefType,
    debrief: (RefField, RefType),
    debrief_close_btn: RefField,
    net_confirm_t: RefType,
    confirm_yes: RefField,
    loot: (RefField, RefType),
    all_items: RefFun,
    /// dump `gold`: GameState.get_inventory() -> GlobalInventory, get_gold().
    global_inv: (RefFun, RefType, RefFun),
    /// InventoryContent.getInventory -> ui.comp.Inventory, its `inventory`
    /// (the chest panel's st.Inventory); BasePlayer.netPickItem (the hand),
    /// its `k` (st.Item) and `count`.
    get_inventory: RefFun,
    uinv_t: RefType,
    uinv_inv: RefField,
    pick: (RefField, RefType),
    pick_k: (RefField, RefType),
    pick_count: RefField,
    /// `act`: world.PlaceView.elements, ent.p.Element.id, Element.activate.
    pv_t: RefType,
    /// dump u: world.PlaceView class global, PlaceView.activityUnits.
    pv_cls: (RefGlobal, RefType),
    pv_units: (RefField, RefType),
    pv_elements: RefField,
    pelem_t: RefType,
    pelem_id: RefField,
    /// `act`: Controller.playerTriggerAction (the click RPC; the host runs
    /// Entity.onAction for the clicking player), GameMode.getPersistStorage.
    trigger: Trigger,
    /// `inspect`: ent.p.Npc, Npc.inspect and its callback type.
    npc_t: RefType,
    npc_inspect: (RefFun, RefType),
    /// `inspect`: the Npc class global and hl.BaseType.check (skip non-NPC matches).
    npc_cls: (RefGlobal, RefType),
    base_check: RefFun,
    /// dump `meLock` / `locked`: BasePlayer.lockedWith, Game.getPlayerLocked.
    bp_locked: (RefField, RefType),
    /// dump `pos`: BasePlayer.x / y, this machine's army on the world map.
    bp_xy: (RefField, RefField),
    get_locked: RefFun,
    /// `leave`: Place.setLeaveState(leave, forced, onResult) and the callback type.
    leave_state: (RefFun, RefType),
    /// `play`: Game.ctrl, Controller.allocCallback / startActivity, the conds
    /// virtual and its `player`, the callback type.
    g_ctrl: (RefField, RefType),
    alloc_cb: RefFun,
    start_activity: RefFun,
    conds_t: RefType,
    conds_player: RefField,
    cb_t: RefType,
    dynobj_t: RefType,
    state_player: (RefField, RefType),
    /// `welcome`: ui.win.WaitConnexionCoop and its close (the Start button's call).
    welcome: (RefType, RefFun),
    /// `tree`: ui.win.UnitInfo and its switchShowLevelTree (the level-tree button);
    /// `tree <y>`: its scrollarea (h2d.Flow) and Flow.set_scrollPosY.
    tree: (RefType, RefFun, (RefField, RefType), RefFun),
    /// `skills <y>`: UnitInfo.skillContent (h2d.Flow, the sheet's skill grid),
    /// h2d.Object.parent and its type (the grid's scrolling flow is its parent).
    skill_content: (RefField, (RefField, RefType)),
    /// `walk <x> <y>`: Controller.playerGoto (the world map click's move order)
    /// and the type of its Null<Bool> last arg.
    walk: (RefFun, RefType),
    /// steam.Api.setAchievement's function index: stubbed to `return false` so
    /// harness cheats never unlock achievements on the shared Steam account.
    steam_ach_fi: usize,
    /// `choose`: ui.win.ChooseUnit.
    cu: Cu,
    /// `snap`: Game.screenshot(path).
    screenshot: RefFun,
    /// `craft` / `confirm` / `forgehit`.
    craft: Craft,
    upg: Upg,
    /// `job`.
    ujob: UJob,
    /// `tutorial`: ui.win.Tutorial and its close (the Continue button).
    tutorial: (RefType, RefFun),
    intro: (RefType, RefFun),
    /// `lpstop`: ui.win.LockPick and its stopActivity (the Leave button's onClick).
    lpstop: (RefType, RefFun),
    np: NpF,
    sdrag: SDrag,
    dpick: Pick,
    /// `esc` / dump `aw`: a watched camera minigame window.
    watch: Watch,
    /// `put` / `take`: st.Inventory.hasAuthority, _networkOperation (the slot
    /// api's authority branch), ui.comp.SlotOperation and its MoveTo(Inventory, Int).
    inv_auth: RefFun,
    inv_netop: RefFun,
    /// `endturn`: Battle.endTurn (the HUD's End Turn button).
    end_turn: RefFun,
    /// `skill`: Battle.canPlay, Battle.setCurrentSkill and its onEnd type.
    can_play: RefFun,
    set_skill: (RefFun, RefType),
    /// `camp`: GameUI.toggleCamp (the HUD's camp button).
    toggle_camp: RefFun,
    /// `fadecamp`: Game.fadeIn and its argument types.
    fade_in: (RefFun, Vec<RefType>),
    /// `inv` / `paths` / `sheet`: GameUI.toggleInventory, togglePaths,
    /// showUnit (the HUD buttons / a unit portrait); GameInventory.inventory.
    toggle_inv: RefFun,
    toggle_paths: RefFun,
    show_unit: RefFun,
    inv_panel: (RefField, RefType),
    /// `rest`: Controller.playerSetRestState(set, forced, cb) and its cb type.
    set_rest: (RefFun, RefType),
    /// dump `tired` / `hudTired`: GameState.get_simu, Simulation.tiredness,
    /// GameUI.regionHud, RegionHud.tired (ProgressBar), ProgressBar.value.
    get_simu: (RefFun, RefType),
    simu_tired: RefField,
    region_hud: (RefField, RefType),
    hud_tired: (RefField, RefType),
    pb_value: RefField,
    /// `talk`: GameState.get_confession, Confession.getPending, its `unit`,
    /// Controller.playCampConfession (the camp talk on the speaker).
    get_confession: (RefFun, RefType),
    get_pending: (RefFun, RefType),
    pending_unit: RefField,
    play_camp_conf: RefFun,
    slot_op_t: RefType,
    move_to: RefEnumConstruct,
    /// `song`: ui.win.SongRepertoire and its onSongChoose (the Play button).
    song: (RefType, RefFun),
    /// dump `place`: Game.getCurrentPlace, Place.id / parent / getRegion, Region.kind.
    place: PlaceF,
    /// `learn` / `equip`, dump army `weapon2` / `left` / `slots` (weapon_set).
    wset: WSet,
    /// dump currentUnit `shield` / `guard` / `taken` / `reduce` (shield_total).
    shield: Shield,
    /// `fiefdump` / `fiefbuild` / `fieftax` / `fiefleave`.
    fief: FiefH,
    /// `nochest`: remove `"Chest"` from `st.player.Camp` and suppress
    /// `camp_chest`'s auto-re-add (`mpCampChest`, if that pass ran).
    nochest: NoChest,
}

/// `nochest` verb references.
struct NoChest {
    get_camp: (RefFun, RefType),
    get_tool: (RefFun, RefType),
    remove_tool: RefFun,
    ref_bool_t: RefType,
    mp_camp_chest: Option<usize>,
}

/// Fief harness verbs: dump state/slots/tooltips, build a slot, set taxes, leave FiefMode.
struct FiefH {
    base_type_t: RefType,
    alloc_array: RefFun,
    arr_alloc: RefFun,
    arr_push: RefFun,
    const_cls: (RefGlobal, RefType),
    const_wtf: RefField,
    const_has_dlc: (RefField, RefType),
    can_save: RefFun,
    get_progress: (RefFun, RefType),
    get_counter: RefFun,
    get_fief: (RefFun, RefType),
    fief_level: RefField,
    fief_city: (RefField, RefType),
    fief_being_built: RefField,
    fief_populations: (RefField, RefType),
    mapdata_map: (RefField, RefType),
    fief_goals: RefField,
    fief_goals_comp: (RefField, RefType),
    fief_relations: (RefField, RefType),
    fief_is_avail: RefFun,
    fief_get_mode: RefFun,
    fief_get_data: RefFun,
    fief_can_build: (RefFun, RefType),
    fief_update_effects: RefFun,
    goal_t: RefType,
    goal_id: RefField,
    goal_succeed: RefField,
    goal_failed: RefField,
    goal_hidden: RefField,
    city_districts: RefField,
    city_get_districts: RefFun,
    district_t: RefType,
    district_slots: RefField,
    district_get_slots: RefFun,
    district_main_place: (RefFun, RefType),
    slot_t: RefType,
    slot_place: RefField,
    slot_obj: RefField,
    slot_inf: (RefField, RefType),
    inf_props: (RefField, RefType),
    props_fief: (RefField, RefType),
    fief_always_vis: (RefField, RefType),
    slot_valid_places: RefFun,
    slot_build_place: RefFun,
    valid_t: RefType,
    valid_inf: (RefField, RefType),
    valid_inf_id: RefField,
    valid_src: RefField,
    place_obj: RefField,
    obj3d_t: RefType,
    obj3d_children: RefField,
    pd_taxes: RefField,
    pd_max_taxes: RefFun,
    pd_set_taxes: (RefFun, RefType),
    pd_select_prod: (RefFun, RefType),
    mode_t: RefType,
    mode_cls: (RefGlobal, RefType),
    mode_window: (RefField, RefType),
    win_leave: RefFun,
    fcd_t: RefType,
    fcd_cls: (RefGlobal, RefType),
    fcd_cid: RefField,
    fcd_value: RefField,
    fcd_needs: RefField,
    fcd_from_log: RefField,
    fcd_val_text: RefFun,
    fcd_tip_fn: (RefField, RefType),
    text_t: RefType,
    text_cls: (RefGlobal, RefType),
    text_field: RefField,
}

/// Controller.playerTriggerAction(storage, entity, ref right), the virtual slot of
/// GameMode.getPersistStorage, its storage type and the ref<bool> type.
struct Trigger {
    fun: RefFun,
    storage: RefField,
    storage_t: RefType,
    ref_bool_t: RefType,
}

/// st.Unit.learnSkill(id), getEquipSlots and its slot virtual (identifier,
/// get), Unit.netEquipSlot (the networked equip the equip-slot drop calls), st.Item.kind, Unit.secondaryWeapon / left.
struct WSet {
    /// st.Inventory.content (hxbit ArrayProxyData) and its `array` (the
    /// slot-indexed stacks), SlotOperation.PickSingle, the hand's `select`,
    /// BasePlayer._drop: an inventory pick into the hand and its drop.
    content: (RefField, RefType),
    content_arr: (RefField, RefType),
    pick_single: RefEnumConstruct,
    pick_select: RefField,
    /// Unit.netEquipSlot(slot, prev, item, keep, [extra: String,] onResult), its onResult type,
    /// and whether the rev 49727+ optional String argument is present before onResult;
    /// PlayerInventory.addItem(inv, item, ref count) (abstract, static) and its ref type.
    net_equip: (RefFun, RefType, bool),
    add_item: (RefFun, RefType),
    drop: RefFun,
    learn: RefFun,
    slots: (RefFun, Option<(RefType, RefType)>),
    slot_t: RefType,
    ident: RefField,
    get: (RefField, RefType),
    item_t: RefType,
    kind: RefField,
    null_bool_t: RefType,
    weapon2: (RefField, RefType),
    left: (RefField, RefType),
}

/// battle.Unit.unitHud -> LiteUnitHud.healthBars -> HealthBars.guard ->
/// Counter.value (the number shield_total computes), battle.Unit.get_guard,
/// battle.Unit.stats and its damageTakenPercent / damageReducePercent.
struct Shield {
    hud: (RefField, RefType),
    bars: (RefField, RefType),
    guard: (RefField, RefType),
    value: (RefField, RefType),
    /// Counter.tf (the number) and its h2d.Object.visible
    tf: (RefField, RefType),
    visible: RefField,
    get_guard: (RefFun, RefType),
    /// LiteUnitHud.show(open, minimal)
    show: RefFun,
    /// h2d.Object.getScene -> h2d.Scene.ctx, HealthBars.sync(ctx): the dump runs the
    /// frame's own sync first, so it reads what the HUD shows now (a closed hud's bars
    /// are not synced: a fresh current unit read null, a reopened one a stale value).
    get_scene: (RefFun, RefType),
    scene_ctx: (RefField, RefType),
    sync: RefFun,
    stats: (RefField, RefType),
    taken: RefFun,
    reduce: RefFun,
}

/// The open LockPick / NinePuzzle window (`activity` field each), Window.windowRoot,
/// Flow.interactive and its width / height / propagateEvents, Activity.int /
/// cameraSave; `spect_esc`: the function Game.update's Escape loop calls per
/// window (coop_spectate's spectEsc, found by its (ui.Window) -> Int call there;
/// None without that pass).
/// Verb `sdrag` / dump `sdrag`, `drag`: the skill bar's SkillSlot class,
/// Element.pushedDrag / allocated / onPush (dynamic method field), BaseUI.dragElement.
struct SDrag {
    slot_cls: (RefGlobal, RefType),
    el_t: RefType,
    pushed: RefField,
    allocated: RefField,
    on_push: (RefField, RefType),
    drag_el: RefField,
    /// Game.PREFS.editSkillbar (the in-battle skill bar edit option), SkillSlot.allowDrag.
    edit: RefField,
    allow: RefField,
    slot_t: RefType,
}

/// Verb `pick`: ui.win.Dialog, its `choices` container and setClick (RPC),
/// ui.comp.Button (class, type) and its getNetID.
struct Pick {
    dlg_t: RefType,
    choices: (RefField, RefType),
    set_click: RefFun,
    btn_cls: (RefGlobal, RefType),
    btn_t: RefType,
    net_id: RefFun,
}

/// The ruins NinePuzzle: verb `tile` and dump `np`.
struct NpF {
    t: RefType,
    slot_t: RefType,
    /// slots (ArrayObj of slot virtuals), currentEmptySlot, tiles (3D objects).
    slots: RefField,
    empty: RefField,
    tiles: RefField,
    /// static isMovable(slot, empty); the moveTileFromSlot RPC (a click's call).
    movable: RefFun,
    mv: RefFun,
    o3_t: RefType,
    o3_xy: (RefField, RefField),
}

struct Watch {
    wins: [(RefType, RefField); 2],
    act_t: RefType,
    root: (RefField, RefType),
    inter: (RefField, RefType),
    iw: RefField,
    ih: RefField,
    prop: RefField,
    a_int: (RefField, RefType),
    a_cam: (RefField, RefType),
    spect_esc: Option<RefFun>,
}

/// The dump's `place`: {id, parent (its id), region (the kind getRegion gives)}.
struct PlaceF {
    cur: RefFun,
    ref_bool_t: RefType,
    t: RefType,
    id: RefField,
    parent: RefField,
    region: RefFun,
    region_t: RefType,
    kind: RefField,
    /// `enter`: GameState.getPlace(id, checkCities) and Place.enter(onEnd, onReady, force),
    /// as the script API's enterPlace calls them; enter's two callback types.
    get_place: RefFun,
    null_bool_t: RefType,
    enter: RefFun,
    enter_cb: (RefType, RefType),
}

/// st.Unit.job (its `kind`: the job's trait id), removeTrait, addTrait and
/// addTrait's argument types.
struct UJob {
    job: (RefField, RefType),
    kind: RefField,
    remove: RefFun,
    add: RefFun,
    trait_t: RefType,
    ref_bool_t: RefType,
    null_bool_t: RefType,
    cb_t: RefType,
}

/// ui.win.Craft (selectedRecipe, forgeRecipe), ui.win.Confirm.onResult,
/// ui.win.ForgeAction (metalShards, validateStep).
struct Craft {
    t: RefType,
    rec_t: RefType,
    selected: RefField,
    forge: RefFun,
    confirm_t: RefType,
    /// `confirm`'s fallback: ui.win.CraftConfirm and its onResult (the OK).
    cc_t: RefType,
    cc_result: RefFun,
    on_result: RefFun,
    fa_t: RefType,
    obj3d_t: RefType,
    shards: RefField,
    validate: RefFun,
}

/// ui.win.UpgradeConverter (the Brotherhood legendary upgrade) for `upsel` /
/// `upgo` / `upclose` and the dump's `upg`; Controller.ping, battle.State.units,
/// Entity.obj, Battle.world, WaitEvent.updateList for `ping` / `pingu` and `pings`.
struct Upg {
    t: RefType,
    sel: RefField,
    cost: RefField,
    left: (RefField, RefType),
    slots: RefField,
    btn: (RefField, RefType),
    icon_close: (RefField, RefType),
    host: (RefField, RefType),
    enable: RefField,
    try_click: RefFun,
    net_button: RefFun,
    on_right: (RefField, RefType),
    ping: RefFun,
    grid: (RefField, RefType),
    grid_w: RefField,
    grid_h: RefField,
    cell_size: RefField,
    unit_there: RefFun,
    units: RefField,
    ent_obj: (RefField, RefType),
    world: (RefField, RefType),
    kids: RefField,
    gev: (RefField, RefType),
    gev_list: RefField,
    /// An inventory stack {chk, count, k}, its k; st.Item.toQuality (null: not a
    /// levelled item), st.item.Quality.getOriginalLevel.
    stack_t: RefType,
    stack_k: (RefField, RefType),
    to_quality: (RefFun, RefType),
    level: RefFun,
}

/// ui.win.ChooseUnit: `units` (ArrayProxyData of UInf), getDisableReasons,
/// select, validate.
struct Cu {
    t: RefType,
    uinf_t: RefType,
    units: RefField,
    reasons: RefFun,
    select: RefFun,
    validate: RefFun,
}

/// Game fields the dump reads.
struct GameF {
    mode: (RefField, RefType),
    bools: Vec<(&'static str, RefField)>,
    get_is_multi: RefFun,
    get_is_coop: RefFun,
    players_ready: RefField,
    host: (RefField, RefType),
    me: (RefField, RefType),
    battle: RefField,
    state: RefField,
}

fn want_sig(code: &Bytecode, f: RefFun, args: &[RefType], ret: RefType, what: &str) -> Result<()> {
    let (a, r) = sig(code, f)?;
    if a != args || r != ret {
        bail!("{what}: unexpected signature");
    }
    Ok(())
}

fn plan(code: &Bytecode) -> Result<Ctx> {
    let void_t = prim_type(code, "Void", |t| matches!(t, Type::Void))?;
    let i32_t = prim_type(code, "I32", |t| matches!(t, Type::I32))?;
    let f64_t = prim_type(code, "F64", |t| matches!(t, Type::F64))?;
    let bool_t = prim_type(code, "Bool", |t| matches!(t, Type::Bool))?;
    let dyn_t = prim_type(code, "Dyn", |t| matches!(t, Type::Dyn))?;
    let type_t = prim_type(code, "Type", |t| matches!(t, Type::Type))?;
    let null_i32_t = prim_type(
        code,
        "Null<I32>",
        |t| matches!(t, Type::Null(x) if *x == i32_t),
    )?;
    let str_t = obj_type(code, "String")?;
    let arr_t = obj_type(code, "hl.types.ArrayObj")?;
    let sfn = |cls: &str, name: &str, args: &[RefType], ret: RefType| -> Result<RefFun> {
        let f = static_fn(code, cls, name)?.findex;
        want_sig(code, f, args, ret, name)?;
        Ok(f)
    };
    let mfn = |t: RefType, name: &str, args: &[RefType], ret: RefType| -> Result<RefFun> {
        let f = method(code, t, name)?.findex;
        want_sig(code, f, args, ret, name)?;
        Ok(f)
    };

    let get_env = sfn("$Sys", "getEnv", &[str_t], str_t)?;
    let println = sfn("$Sys", "println", &[dyn_t], void_t)?;
    let exists = sfn("sys.$FileSystem", "exists", &[str_t], bool_t)?;
    let delete_file = sfn("sys.$FileSystem", "deleteFile", &[str_t], void_t)?;
    let get_content = sfn("sys.io.$File", "getContent", &[str_t], str_t)?;
    let save_content = sfn("sys.io.$File", "saveContent", &[str_t, str_t], void_t)?;
    let std_string = sfn("$Std", "string", &[dyn_t], str_t)?;
    let parse_int = sfn("$Std", "parseInt", &[str_t], null_i32_t)?;
    let add = sfn("$String", "__add__", &[str_t, str_t], str_t)?;
    let index_of = mfn(str_t, "indexOf", &[str_t, str_t, null_i32_t], i32_t)?;
    let substr = mfn(str_t, "substr", &[str_t, i32_t, null_i32_t], str_t)?;
    let json = static_fn(code, "haxe.format.$JsonPrinter", "print")?;
    let json_print = json.findex;
    let json_args = fun_args(code, json);
    if json_args.len() != 3
        || json_args[0] != dyn_t
        || json_args[2] != str_t
        || sig(code, json_print)?.1 != str_t
    {
        bail!("JsonPrinter.print: unexpected signature");
    }
    let json_rep_t = json_args[1];
    let app_t = obj_type(code, "hxd.App")?;
    let ml = method(code, app_t, "mainLoop")?;
    if fun_args(code, ml) != [app_t] || ml.ops.is_empty() {
        bail!("hxd.App.mainLoop: unexpected shape");
    }
    if (0..ml.ops.len()).any(|i| jump_targets(ml, i).contains(&0)) {
        bail!("hxd.App.mainLoop: a jump targets op 0");
    }
    let main_loop_fi = fun_index(code, ml.findex)?;

    // mpman.Api.getUser: `__ME = makeSteamUser(steam.Api.getUser())`, once.
    let user_t = obj_type(code, "mpman.User")?;
    let gu = static_fn(code, "mpman.$Api", "getUser")?;
    let msu = static_fn(code, "mpman.$Api", "makeSteamUser")?.findex;
    let sites: Vec<(usize, Reg)> = gu
        .ops
        .iter()
        .enumerate()
        .filter_map(|(i, o)| match o {
            Opcode::Call1 { dst, fun, .. } if *fun == msu => Some((i + 1, *dst)),
            _ => None,
        })
        .collect();
    let [(user_at, user_reg)] = sites[..] else {
        bail!(
            "mpman.Api.getUser: expected one makeSteamUser call, found {}",
            sites.len()
        );
    };
    if gu.regs[user_reg.0 as usize] != user_t || sig(code, gu.findex)?.1 != user_t {
        bail!("mpman.Api.getUser: unexpected types");
    }
    let gu_findex = gu.findex;
    let get_user = (fun_index(code, gu.findex)?, user_at, user_reg);
    let user_id = typed(code, user_t, "id", str_t)?;
    let user_name = typed(code, user_t, "name", str_t)?;
    let user_make = sfn("mpman.$User", "make", &[str_t, str_t], user_t)?;

    let game_t = obj_type(code, "Game")?;
    let (game_g, game_cls_t) = class_global(code, "Game")?;
    let game_inst = typed(code, game_cls_t, "inst", game_t)?;
    let game_prefs = field(code, game_cls_t, "PREFS")?;
    let display_mode = field_of_virtual(code, game_prefs.1, "displayMode")?;
    if display_mode.1 != i32_t {
        bail!("Game.PREFS.displayMode is not an Int");
    }
    let apply_display = sfn("gfx.$GraphicsControl", "applyDisplayMode", &[], void_t)?;
    let (main_g, main_cls_t) = class_global(code, "Main")?;
    let prefs = field(code, main_cls_t, "PREFS")?;
    let admin = field_of_virtual(code, prefs.1, "admin")?;
    if admin.1 != bool_t {
        bail!("PREFS.admin: no Bool field");
    }
    // Game and TitleScreen are both AppBase: one field index for the console.
    let appbase_t = obj_type(code, "AppBase")?;
    let console = field(code, appbase_t, "console")?;
    let con_t = obj_type(code, "debug.Console")?;
    let title_t = obj_type(code, "ui.win.TitleScreen")?;
    if console.1 != con_t || !is_sub(code, game_t, appbase_t) || !is_sub(code, title_t, appbase_t) {
        bail!("AppBase.console: unexpected shape");
    }
    let reset_commands = mfn(con_t, "resetCommands", &[con_t], void_t)?;
    let run_command = mfn(con_t, "runCommand", &[con_t, str_t], void_t)?;
    let (title_g, title_cls_t) = class_global(code, "ui.win.TitleScreen")?;
    let title_inst = typed(code, title_cls_t, "inst", title_t)?;
    let title_ui = field(code, title_t, "ui")?;

    let title_start = {
        let ts_f = method(code, title_t, "start")?;
        let (args, ret) = sig(code, ts_f.findex)?;
        if args.len() != 3
            || args[0] != title_t
            || ret != void_t
            || !matches!(code.types[args[2].0], Type::Ref(t) if t == bool_t)
        {
            bail!("TitleScreen.start: unexpected signature");
        }
        (ts_f.findex, args[1], args[2])
    };
    let random_opts = {
        let ro_f = static_fn(code, "st.$GameState", "randomOptions")?;
        let (args, ret) = sig(code, ro_f.findex)?;
        if !args.is_empty() {
            bail!("GameState.randomOptions: unexpected signature");
        }
        (ro_f.findex, ret)
    };
    let create_troop = sfn("st.$GameState", "createTroop", &[str_t], arr_t)?;
    let sc_troop_choice = field_of_virtual(code, random_opts.1, "troopChoice")?;
    if sc_troop_choice.1 != str_t {
        bail!("StartChoice.troopChoice is not a String");
    }
    let sc_start_groups = field_of_virtual(code, random_opts.1, "startGroups")?;
    if sc_start_groups.1 != arr_t {
        bail!("StartChoice.startGroups is not an ArrayObj");
    }
    let start_group_t = {
        let cs_t = obj_type(code, "ui.win.CustomizeScreen")?;
        let cs_start = method(code, cs_t, "startGame")?;
        let mut hits = Vec::new();
        for &rt in &cs_start.regs {
            if hits.contains(&rt) {
                continue;
            }
            if let Type::Virtual { fields } = &code.types[rt.0] {
                if fields.len() == 2
                    && field_of_virtual(code, rt, "uid").ok().map(|f| f.1) == Some(str_t)
                    && field_of_virtual(code, rt, "units").ok().map(|f| f.1) == Some(arr_t)
                {
                    hits.push(rt);
                }
            }
        }
        let [t] = hits[..] else {
            bail!(
                "CustomizeScreen.startGame: expected 1 start-group virtual, found {}",
                hits.len()
            );
        };
        t
    };
    // globalUI and its mode (GameMode is a BaseUI too).
    let win_t = obj_type(code, "ui.Window")?;
    let base_ui_t = obj_type(code, "ui.BaseUI")?;
    let windows = typed(code, base_ui_t, "windows", arr_t)?;
    let global_ui = field(code, game_t, "globalUI")?;
    let mode = field(code, game_t, "mode")?;
    for t in [title_ui.1, global_ui.1, mode.1] {
        if !is_sub(code, t, base_ui_t) {
            bail!("a window list owner is not a ui.BaseUI");
        }
    }

    // The title screen's join-by-code submit: the only caller of Lobby.joinCode.
    let join_code = static_fn(code, "$Lobby", "joinCode")?.findex;
    let joins: Vec<RefFun> = code
        .functions
        .iter()
        .filter(|f| calls(f, join_code))
        .map(|f| f.findex)
        .collect();
    let [title_join] = joins[..] else {
        bail!("Lobby.joinCode: expected one caller, found {}", joins.len());
    };
    want_sig(code, title_join, &[str_t], void_t, "join-by-code submit")?;

    // host: LoadGame (mode, ctor, list, current save, load/convert).
    let load_t = obj_type(code, "ui.win.LoadGame")?;
    let ctor = method(code, load_t, "__constructor__")?;
    let load_ctor = ctor.findex;
    let ca = fun_args(code, ctor);
    let load_mode_t = *ca.get(1).context("LoadGame ctor: no mode")?;
    want_sig(
        code,
        load_ctor,
        &[load_t, load_mode_t],
        void_t,
        "LoadGame ctor",
    )?;
    let load_games = sfn("ui.win.$LoadGame", "loadGames", &[load_mode_t], arr_t)?;
    // Pause.doLoad: `isMulti ? <multi mode> : <solo mode>` into the LoadGame ctor.
    let pause_t = obj_type(code, "ui.win.Pause")?;
    let do_load = method(code, pause_t, "doLoad")?;
    let modes: Vec<RefGlobal> = do_load
        .ops
        .iter()
        .filter_map(|o| match o {
            Opcode::GetGlobal { dst, global } if do_load.regs[dst.0 as usize] == load_mode_t => {
                Some(*global)
            }
            _ => None,
        })
        .collect();
    let [load_multi_mode, load_solo_mode] = modes[..] else {
        bail!(
            "Pause.doLoad: expected two LoadGame modes, found {}",
            modes.len()
        );
    };
    if !calls(do_load, load_ctor) {
        bail!("Pause.doLoad: no LoadGame ctor call");
    }
    let load_current = field(code, load_t, "current")?;
    let save_header = field_of_virtual(code, load_current.1, "header")?;
    let header_multi = field_of_virtual(code, save_header.1, "multi")?;
    let save_player = field_of_virtual(code, save_header.1, "playerId")?;
    let save_file = field_of_virtual(code, load_current.1, "file")?;
    if save_file.1 != str_t {
        bail!("save info file is not a String");
    }
    if save_player.1 != str_t {
        bail!("save header playerId is not a String");
    }
    let load_game = mfn(load_t, "loadGame", &[load_t], void_t)?;
    let convert_game = mfn(load_t, "convertGame", &[load_t], void_t)?;
    let load_gamelist = typed(code, load_t, "gamelist", arr_t)?;
    let menu_t = obj_type(code, "ui.win.TitlescreenWindow")?;
    let title_continue = (menu_t, mfn(menu_t, "continueGame", &[menu_t], void_t)?);
    let title_load = mfn(title_t, "loadGame", &[title_t], void_t)?;
    let lmg_t = obj_type(code, "ui.win.LoadMultiGame")?;
    let start_game = mfn(lmg_t, "startGame", &[lmg_t], void_t)?;
    let lmg_cancel = mfn(lmg_t, "onCancel", &[lmg_t], void_t)?;
    let pause_backups = typed(code, pause_t, "backups", arr_t)?;
    let elem_t = obj_type(code, "ui.comp.Element")?;
    let on_click = field(code, elem_t, "onClick")?;
    if !matches!(&code.types[on_click.1 .0], Type::Fun(f) if f.args.is_empty() && f.ret == void_t) {
        bail!("Element.onClick is not () -> Void");
    }
    for t in [load_t, menu_t, lmg_t, pause_t] {
        if !is_sub(code, t, win_t) {
            bail!("a harness window is not a ui.Window");
        }
    }

    // dump
    let mut bools = vec![];
    for n in [
        "isAuth",
        "connectedToHost",
        "isLoading",
        "hasGameplayStarted",
        "fading",
    ] {
        bools.push((n, typed(code, game_t, n, bool_t)?));
    }
    let get_is_multi = mfn(game_t, "get_isMulti", &[game_t], bool_t)?;
    let get_is_coop = mfn(game_t, "get_isCoopGame", &[game_t], bool_t)?;
    let player_t = obj_type(code, "ent.BasePlayer")?;
    let battle_t = obj_type(code, "battle.Battle")?;
    let state_t = obj_type(code, "st.GameState")?;
    let g = GameF {
        mode,
        bools,
        get_is_multi,
        get_is_coop,
        players_ready: typed(code, game_t, "playersReady", arr_t)?,
        host: field(code, game_t, "host")?,
        me: (typed(code, game_t, "me", player_t)?, player_t),
        battle: typed(code, game_t, "battle", battle_t)?,
        state: typed(code, game_t, "state", state_t)?,
    };
    let lobby_t = obj_type(code, "Lobby")?;
    let (lobby_g, lobby_cls_t) = class_global(code, "Lobby")?;
    let lobby_inst = typed(code, lobby_cls_t, "inst", lobby_t)?;
    let lobby_state = field(code, lobby_t, "state")?;
    let proxy_t = obj_type(code, "hxbit.ArrayProxyData")?;
    let lobby_players = typed(code, lobby_state.1, "players", proxy_t)?;
    let add_slot = mfn(lobby_state.1, "addSlot", &[lobby_state.1], void_t)?;
    let proxy_array = field(code, proxy_t, "array")?;
    let unit_t = obj_type(code, "st.Unit")?;
    let bunit_t = obj_type(code, "battle.Unit")?;
    let active_skills = mfn(bunit_t, "getActiveSkills", &[bunit_t], arr_t)?;
    let cu = method(code, bunit_t, "canUseSkill")?;
    let can_use = cu.findex;
    let skill_t = *fun_args(code, cu).get(1).context("canUseSkill: no skill")?;
    want_sig(code, can_use, &[bunit_t, skill_t], bool_t, "canUseSkill")?;
    let get_switched_skill = mfn(unit_t, "getSwitchedSkill", &[unit_t, skill_t], skill_t)?;
    let skill_id = field_of_virtual(code, skill_t, "id")?;
    if skill_id.1 != str_t {
        bail!("skill id is not a String");
    }
    let skill_mode = field_of_virtual(code, skill_t, "mode")?;
    if skill_mode.1 != i32_t {
        bail!("skill mode is not an i32");
    }
    let arr_arr = field(code, arr_t, "array")?;
    if !matches!(code.types[arr_arr.1 .0], Type::Array) {
        bail!("ArrayObj.array is not a native array");
    }
    let obj_t = obj_type(code, "h2d.Object")?;
    let flow_t = obj_type(code, "h2d.Flow")?;
    let game_ui = field(code, game_t, "ui")?;
    let game_inv = field(code, game_ui.1, "gameInventory")?;
    let chest_inv = field(code, game_inv.1, "chestInventory")?;
    if !is_sub(code, chest_inv.1, flow_t) || !is_sub(code, flow_t, obj_t) {
        bail!("GameInventory.chestInventory is not an h2d.Flow");
    }
    let debrief_win_t = obj_type(code, "ui.win.Debrief")?;
    let debrief = field(code, debrief_win_t, "debrief")?;
    let debrief_close_btn = field(code, debrief_win_t, "closeBtn")?;
    if !is_sub(code, debrief_close_btn.1, elem_t) {
        bail!("Debrief.closeBtn is not an Element");
    }
    let net_confirm_t = obj_type(code, "ui.win.NetConfirm")?;
    let confirm_win_t = obj_type(code, "ui.win.Confirm")?;
    if !is_sub(code, net_confirm_t, confirm_win_t) {
        bail!("ui.win.NetConfirm is not a ui.win.Confirm");
    }
    let confirm_yes = field(code, confirm_win_t, "yes")?;
    if !is_sub(code, confirm_yes.1, elem_t) {
        bail!("Confirm.yes is not an Element");
    }
    let inv_t = obj_type(code, "st.Inventory")?;
    let loot = typed(code, debrief.1, "loot", inv_t)?;
    let gu = method(code, state_t, "getUnits")?;
    let get_units = gu.findex;
    let ref_i32_t = *fun_args(code, gu).get(1).context("getUnits: no filter")?;
    if !matches!(code.types[ref_i32_t.0], Type::Ref(x) if x == i32_t) {
        bail!("getUnits: filter is not a ref<i32>");
    }
    want_sig(code, get_units, &[state_t, ref_i32_t], arr_t, "getUnits")?;
    let f = |t: RefType, n: &str| typed(code, t, n, f64_t);
    let uinv_t = obj_type(code, "ui.comp.Inventory")?;
    let pick = field(code, player_t, "netPickItem")?;
    let ctrl_t = field(code, game_t, "ctrl")?.1;
    let sa = method(code, ctrl_t, "startActivity")?;
    let sa_args = fun_args(code, sa);
    if sa_args.len() != 7
        || sa_args[0] != ctrl_t
        || sa_args[1] != player_t
        || sa_args[2] != obj_type(code, "ent.p.Element")?
        || sa_args[3] != str_t
        || sa_args[5] != dyn_t
        || sa_args[6] != i32_t
    {
        bail!("Controller.startActivity: unexpected signature");
    }
    Ok(Ctx {
        void_t,
        i32_t,
        f64_t,
        bool_t,
        dyn_t,
        str_t,
        type_t,
        null_i32_t,
        arr_t,
        get_env,
        exists,
        get_content,
        save_content,
        delete_file,
        println,
        std_string,
        parse_int,
        add,
        index_of,
        substr,
        json_print,
        json_rep_t,
        main_loop_fi,
        dbg: debug_file(code, "hxd/App.hx")?,
        get_user,
        user_t,
        user_id,
        user_name,
        user_make,
        get_user_fn: gu_findex,
        save_player: save_player.0,
        save_file: save_file.0,
        str_len: typed(code, str_t, "length", i32_t)?,
        game_g,
        game_cls_t,
        game_inst,
        game_t,
        game_prefs,
        display_mode: display_mode.0,
        apply_display,
        title: (title_g, title_cls_t, title_inst, title_t),
        title_ui,
        title_join,
        title_start,
        random_opts,
        create_troop,
        sc_troop_choice: sc_troop_choice.0,
        sc_start_groups: sc_start_groups.0,
        start_group_t,
        main_g,
        main_cls_t,
        prefs,
        admin: admin.0,
        console,
        reset_commands,
        run_command,
        win_t,
        windows,
        global_ui,
        load_t,
        load_mode_t,
        load_multi_mode,
        load_solo_mode,
        load_ctor,
        load_games,
        load_current,
        save_header,
        header_multi,
        load_game,
        convert_game,
        load_gamelist,
        title_continue,
        title_load,
        lmg_t,
        start_game,
        lmg_cancel,
        add_slot,
        pause_t,
        pause_backups,
        elem_t,
        on_click,
        g,
        lobby: (lobby_g, lobby_cls_t, lobby_inst, lobby_t),
        lobby_state,
        short_code: typed(code, lobby_state.1, "shortCode", str_t)?,
        lobby_players: (lobby_players, proxy_t),
        proxy_array,
        unit_t,
        unit_name: typed(code, unit_t, "name", str_t)?,
        unit_ap: typed(code, unit_t, "aptitudePoints", i32_t)?,
        unit_weapon: field(code, unit_t, "weapon")?,
        unit_owner: (typed(code, unit_t, "owner", player_t)?, player_t),
        // the player id: both harness players share one Steam name
        player_name: typed(code, player_t, "user", str_t)?,
        player_connected: typed(code, player_t, "connected", bool_t)?,
        bunit_t,
        bunit_data: typed(code, bunit_t, "data", unit_t)?,
        bunit_played: typed(code, bunit_t, "apSkillPlayed", proxy_t)?,
        active_skills,
        can_use,
        get_switched_skill,
        skill_t,
        skill_id: skill_id.0,
        skill_mode: skill_mode.0,
        battle_t,
        battle_cur: typed(code, battle_t, "currentUnit", bunit_t)?,
        battle_player_turn: typed(code, battle_t, "isPlayerTurn", bool_t)?,
        battle_state: {
            let bs = field(code, battle_t, "state")?;
            if s(code, obj(code, bs.1)?.name) != "battle.State" {
                bail!("Battle.state is not a battle.State");
            }
            bs
        },
        state_camera: {
            let bs_t = field(code, battle_t, "state")?.1;
            let cam = field(code, bs_t, "camera")?;
            if !matches!(code.types[cam.1 .0], Type::Virtual { .. }) {
                bail!("battle.State.camera is not a virtual");
            }
            cam
        },
        battle_drag: {
            let dm = field(code, battle_t, "dragMode")?;
            if !matches!(code.types[dm.1 .0], Type::Enum { .. }) {
                bail!("Battle.dragMode is not an enum");
            }
            dm
        },
        battle_sbar: field(code, battle_t, "skillBar")?,
        sb_layout: typed(
            code,
            obj_type(code, "battle.ui.win.SkillBar")?,
            "skillsLayout",
            arr_t,
        )?,
        sb_cur: typed(
            code,
            obj_type(code, "battle.ui.win.SkillBar")?,
            "currentSkillBarIndex",
            i32_t,
        )?,
        icon_t: obj_type(code, "ui.comp.SkillIcon")?,
        icon_skill: typed(code, obj_type(code, "ui.comp.SkillIcon")?, "skill", skill_t)?,
        ui_bar: field(code, game_ui.1, "worldButtonsBar")?,
        set_ud: sfn("mpman.$Storage", "setUserData", &[str_t, dyn_t], void_t)?,
        state_t,
        army: typed(code, state_t, "army", arr_t)?,
        state_players: typed(code, state_t, "players", proxy_t)?,
        get_units,
        ref_i32_t,
        swap_owner: mfn(unit_t, "swapOwner", &[unit_t, player_t], void_t)?,
        player_inv: typed(code, player_t, "inventory", inv_t)?,
        arr_len: typed(code, arr_t, "length", i32_t)?,
        arr_arr,
        game_ui,
        game_inv,
        chest_inv,
        obj_visible: typed(code, obj_t, "visible", bool_t)?,
        obj_abs: (f(obj_t, "absX")?, f(obj_t, "absY")?),
        flow_size: (
            f(flow_t, "calculatedWidth")?,
            f(flow_t, "calculatedHeight")?,
        ),
        inv_content: {
            let ic = field(code, game_inv.1, "inventoryContent")?;
            if !is_sub(code, ic.1, flow_t) {
                bail!("GameInventory.inventoryContent is not an h2d.Flow");
            }
            ic
        },
        chest_content: {
            let cc = field(code, game_inv.1, "chestContent")?;
            if cc.1 != field(code, game_inv.1, "inventoryContent")?.1 {
                bail!("GameInventory.chestContent is not an InventoryContent");
            }
            cc.0
        },
        flow_scroll: f(flow_t, "scrollPosY")?,
        flow_content_h: f(flow_t, "contentHeight")?,
        flow_va: field(code, flow_t, "verticalAlign")?,
        obj_y: f(obj_t, "y")?,
        obj_children: typed(code, obj_t, "children", arr_t)?,
        obj_t,
        obj_parent: typed(code, obj_t, "parent", obj_t)?,
        get_scene: {
            let scene_t = obj_type(code, "h2d.Scene")?;
            (mfn(obj_t, "getScene", &[obj_t], scene_t)?, scene_t)
        },
        win_root: field(code, win_t, "windowRoot")?,
        debrief_win_t,
        debrief,
        debrief_close_btn: debrief_close_btn.0,
        net_confirm_t,
        confirm_yes: confirm_yes.0,
        loot: (loot, inv_t),
        all_items: mfn(inv_t, "getAllItems", &[inv_t], arr_t)?,
        global_inv: {
            let gi_t = obj_type(code, "st.player.GlobalInventory")?;
            (
                mfn(state_t, "get_inventory", &[state_t], gi_t)?,
                gi_t,
                mfn(gi_t, "get_gold", &[gi_t], i32_t)?,
            )
        },
        get_inventory: {
            let ic_t = field(code, game_inv.1, "inventoryContent")?.1;
            mfn(ic_t, "getInventory", &[ic_t], uinv_t)?
        },
        uinv_t,
        uinv_inv: typed(code, uinv_t, "inventory", inv_t)?,
        pick,
        pick_k: field(code, pick.1, "k")?,
        pick_count: typed(code, pick.1, "count", i32_t)?,
        g_ctrl: field(code, game_t, "ctrl")?,
        alloc_cb: method(code, field(code, game_t, "ctrl")?.1, "allocCallback")?.findex,
        start_activity: sa.findex,
        conds_t: sa_args[4],
        conds_player: {
            let p = field_of_virtual(code, sa_args[4], "player")?;
            if p.1 != player_t {
                bail!("startActivity conds.player is not a BasePlayer");
            }
            p.0
        },
        cb_t: {
            let ac = method(code, field(code, game_t, "ctrl")?.1, "allocCallback")?;
            let args = fun_args(code, ac);
            if args.len() != 2 || sig(code, ac.findex)?.1 != i32_t {
                bail!("Controller.allocCallback: unexpected signature");
            }
            args[1]
        },
        welcome: {
            // its Start button's onClick is the window's own close
            let t = obj_type(code, "ui.win.WaitConnexionCoop")?;
            if !is_sub(code, t, win_t) {
                bail!("WaitConnexionCoop is not a ui.Window");
            }
            (t, mfn(win_t, "close", &[win_t], void_t)?)
        },
        tree: {
            let t = obj_type(code, "ui.win.UnitInfo")?;
            let flow_t = obj_type(code, "h2d.Flow")?;
            let area = field(code, t, "scrollarea")?;
            if area.1 != flow_t {
                bail!("UnitInfo.scrollarea is not an h2d.Flow");
            }
            (
                t,
                mfn(t, "switchShowLevelTree", &[t], void_t)?,
                area,
                mfn(flow_t, "set_scrollPosY", &[flow_t, f64_t], f64_t)?,
            )
        },
        skill_content: {
            let t = obj_type(code, "ui.win.UnitInfo")?;
            let sc = field(code, t, "skillContent")?;
            if sc.1 != obj_type(code, "h2d.Flow")? {
                bail!("UnitInfo.skillContent is not an h2d.Flow");
            }
            (sc.0, field(code, sc.1, "parent")?)
        },
        walk: {
            let ctrl_t = field(code, game_t, "ctrl")?.1;
            let m = method(code, ctrl_t, "playerGoto")?;
            let nb = *fun_args(code, m).get(3).context("playerGoto: no 4th arg")?;
            if !matches!(code.types[nb.0], Type::Null(x) if x == bool_t) {
                bail!("playerGoto: 4th arg is not a Null<Bool>");
            }
            (
                mfn(ctrl_t, "playerGoto", &[ctrl_t, f64_t, f64_t, nb], void_t)?,
                nb,
            )
        },
        steam_ach_fi: fun_index(code, sfn("steam.$Api", "setAchievement", &[str_t], bool_t)?)?,
        cu: {
            let t = obj_type(code, "ui.win.ChooseUnit")?;
            let uinf_t = obj_type(code, "ui.win.UInf")?;
            let units = typed(code, t, "units", proxy_t)?;
            Cu {
                t,
                uinf_t,
                units,
                reasons: mfn(t, "getDisableReasons", &[t, uinf_t], arr_t)?,
                select: mfn(t, "select", &[t, uinf_t], void_t)?,
                validate: mfn(t, "validate", &[t], void_t)?,
            }
        },
        screenshot: mfn(game_t, "screenshot", &[game_t, str_t], void_t)?,
        song: {
            let t = obj_type(code, "ui.win.SongRepertoire")?;
            (t, mfn(t, "onSongChoose", &[t], void_t)?)
        },
        lpstop: {
            let t = obj_type(code, "ui.win.LockPick")?;
            (t, mfn(t, "stopActivity", &[t], void_t)?)
        },
        sdrag: {
            let el_t = obj_type(code, "ui.comp.Element")?;
            SDrag {
                slot_cls: class_global(code, "ui.comp.SkillSlot")?,
                el_t,
                pushed: typed(code, el_t, "pushedDrag", bool_t)?,
                allocated: typed(code, el_t, "allocated", bool_t)?,
                on_push: field(code, el_t, "onPush")?,
                drag_el: typed(code, base_ui_t, "dragElement", el_t)?,
                edit: {
                    let e = field_of_virtual(code, game_prefs.1, "editSkillbar")?;
                    if e.1 != bool_t {
                        bail!("Game.PREFS.editSkillbar is not a Bool");
                    }
                    e.0
                },
                allow: typed(
                    code,
                    obj_type(code, "ui.comp.SkillSlot")?,
                    "allowDrag",
                    bool_t,
                )?,
                slot_t: obj_type(code, "ui.comp.SkillSlot")?,
            }
        },
        dpick: {
            let dlg_t = obj_type(code, "ui.win.Dialog")?;
            let btn_t = obj_type(code, "ui.comp.Button")?;
            Pick {
                dlg_t,
                choices: field(code, dlg_t, "choices")?,
                set_click: mfn(dlg_t, "setClick", &[dlg_t, str_t], void_t)?,
                btn_cls: class_global(code, "ui.comp.Button")?,
                btn_t,
                net_id: mfn(btn_t, "getNetID", &[btn_t], str_t)?,
            }
        },
        np: {
            let t = obj_type(code, "ui.win.NinePuzzle")?;
            let (empty, slot_t) = field(code, t, "currentEmptySlot")?;
            let o3_t = obj_type(code, "h3d.scene.Object")?;
            NpF {
                t,
                slot_t,
                slots: typed(code, t, "slots", arr_t)?,
                empty,
                tiles: typed(code, t, "tiles", arr_t)?,
                movable: sfn("ui.win.$NinePuzzle", "isMovable", &[slot_t, slot_t], bool_t)?,
                mv: mfn(t, "moveTileFromSlot", &[t, slot_t, slot_t], void_t)?,
                o3_t,
                o3_xy: (f(o3_t, "x")?, f(o3_t, "y")?),
            }
        },
        watch: {
            let act_t = obj_type(code, "ui.win.Activity")?;
            let win_t = obj_type(code, "ui.Window")?;
            let i32w = prim_type(code, "i32", |t| matches!(t, Type::I32))?;
            let mut wins = vec![];
            for name in ["ui.win.LockPick", "ui.win.NinePuzzle"] {
                let t = obj_type(code, name)?;
                wins.push((t, typed(code, t, "activity", act_t)?));
            }
            let root = field(code, win_t, "windowRoot")?;
            let inter = field(code, root.1, "interactive")?;
            let f64w = prim_type(code, "f64", |t| matches!(t, Type::F64))?;
            let up = method(code, obj_type(code, "Game")?, "update")?;
            let spect_esc = up.ops.iter().find_map(|o| match o {
                Opcode::Call1 { fun, .. } if sig(code, *fun).ok() == Some((vec![win_t], i32w)) => {
                    Some(*fun)
                }
                _ => None,
            });
            Watch {
                wins: [wins[0], wins[1]],
                act_t,
                root,
                inter,
                iw: typed(code, inter.1, "width", f64w)?,
                ih: typed(code, inter.1, "height", f64w)?,
                prop: typed(code, inter.1, "propagateEvents", bool_t)?,
                a_int: field(code, act_t, "int")?,
                a_cam: field(code, act_t, "cameraSave")?,
                spect_esc,
            }
        },
        inv_auth: mfn(inv_t, "hasAuthority", &[inv_t], bool_t)?,
        end_turn: mfn(battle_t, "endTurn", &[battle_t], void_t)?,
        can_play: mfn(battle_t, "canPlay", &[battle_t], bool_t)?,
        set_skill: {
            let m = method(code, battle_t, "setCurrentSkill")?;
            let sa = fun_args(code, m);
            if sa.len() != 3 || sa[..2] != [battle_t, skill_t] {
                bail!("Battle.setCurrentSkill: unexpected signature");
            }
            (m.findex, sa[2])
        },
        toggle_camp: mfn(game_ui.1, "toggleCamp", &[game_ui.1], void_t)?,
        fade_in: {
            let f = method(code, game_t, "fadeIn")?;
            let a = fun_args(code, f);
            if a.len() != 5 {
                bail!("Game.fadeIn: unexpected signature");
            }
            (f.findex, a)
        },
        toggle_inv: mfn(game_ui.1, "toggleInventory", &[game_ui.1], void_t)?,
        toggle_paths: mfn(game_ui.1, "togglePaths", &[game_ui.1], void_t)?,
        show_unit: mfn(game_ui.1, "showUnit", &[game_ui.1, unit_t], void_t)?,
        inv_panel: field(code, game_inv.1, "inventory")?,
        set_rest: {
            let ctrl_t = field(code, game_t, "ctrl")?.1;
            let m = method(code, ctrl_t, "playerSetRestState")?;
            let cb_t = *fun_args(code, m)
                .get(3)
                .context("playerSetRestState: no callback")?;
            (
                mfn(
                    ctrl_t,
                    "playerSetRestState",
                    &[ctrl_t, bool_t, bool_t, cb_t],
                    void_t,
                )?,
                cb_t,
            )
        },
        get_simu: {
            let simu_t = obj_type(code, "st.player.Simulation")?;
            (mfn(state_t, "get_simu", &[state_t], simu_t)?, simu_t)
        },
        simu_tired: typed(
            code,
            obj_type(code, "st.player.Simulation")?,
            "tiredness",
            f64_t,
        )?,
        region_hud: field(code, game_ui.1, "regionHud")?,
        hud_tired: field(
            code,
            obj_type(code, "ui.comp.gameUIComp.RegionHud")?,
            "tired",
        )?,
        pb_value: typed(code, obj_type(code, "ui.comp.ProgressBar")?, "value", f64_t)?,
        get_confession: {
            let conf_t = obj_type(code, "st.player.Confession")?;
            (mfn(state_t, "get_confession", &[state_t], conf_t)?, conf_t)
        },
        get_pending: {
            let conf_t = obj_type(code, "st.player.Confession")?;
            let ld_t = obj_type(code, "st.player.ConfessionLogData")?;
            (mfn(conf_t, "getPending", &[conf_t], ld_t)?, ld_t)
        },
        pending_unit: typed(
            code,
            obj_type(code, "st.player.ConfessionLogData")?,
            "unit",
            unit_t,
        )?,
        play_camp_conf: mfn(
            field(code, game_t, "ctrl")?.1,
            "playCampConfession",
            &[field(code, game_t, "ctrl")?.1, unit_t],
            void_t,
        )?,
        inv_netop: {
            let m = method(code, inv_t, "_networkOperation")?;
            let op_t = *fun_args(code, m)
                .get(2)
                .context("_networkOperation: no op")?;
            mfn(
                inv_t,
                "_networkOperation",
                &[inv_t, i32_t, op_t, bool_t],
                bool_t,
            )?
        },
        slot_op_t: {
            let m = method(code, inv_t, "_networkOperation")?;
            *fun_args(code, m)
                .get(2)
                .context("_networkOperation: no op")?
        },
        move_to: {
            let m = method(code, inv_t, "_networkOperation")?;
            let op_t = *fun_args(code, m)
                .get(2)
                .context("_networkOperation: no op")?;
            let Type::Enum { constructs, .. } = &code.types[op_t.0] else {
                bail!("SlotOperation is not an enum");
            };
            let mi = constructs
                .iter()
                .position(|c| s(code, c.name) == "MoveTo")
                .context("SlotOperation.MoveTo not found")?;
            if constructs[mi].params != [inv_t, i32_t] {
                bail!("SlotOperation.MoveTo is not (Inventory, Int)");
            }
            RefEnumConstruct(mi)
        },
        tutorial: {
            let t = obj_type(code, "ui.win.Tutorial")?;
            (t, mfn(t, "close", &[t], void_t)?)
        },
        intro: {
            let t = obj_type(code, "ui.win.WelcomeMessage")?;
            (t, mfn(t, "close", &[t], void_t)?)
        },
        ujob: {
            let job = field(code, unit_t, "job")?;
            let kind = typed(code, job.1, "kind", str_t)?;
            let remove = mfn(unit_t, "removeTrait", &[unit_t, str_t], bool_t)?;
            let add_f = method(code, unit_t, "addTrait")?;
            let aa = fun_args(code, add_f);
            let [u0, s1, rb, nbt, u4, cbt] = aa[..] else {
                bail!("Unit.addTrait: unexpected arity");
            };
            if u0 != unit_t
                || s1 != str_t
                || u4 != unit_t
                || !matches!(code.types[rb.0], Type::Ref(x) if x == bool_t)
                || !matches!(code.types[nbt.0], Type::Null(x) if x == bool_t)
                || !matches!(&code.types[cbt.0], Type::Fun(f) if f.args == [bool_t] && f.ret == void_t)
            {
                bail!("Unit.addTrait: unexpected signature");
            }
            UJob {
                job,
                kind,
                remove,
                add: add_f.findex,
                trait_t: sig(code, add_f.findex)?.1,
                ref_bool_t: rb,
                null_bool_t: nbt,
                cb_t: cbt,
            }
        },
        craft: {
            let t = obj_type(code, "ui.win.Craft")?;
            let selected = field(code, t, "selectedRecipe")?;
            let forge = mfn(t, "forgeRecipe", &[t, selected.1], void_t)?;
            let confirm_t = obj_type(code, "ui.win.Confirm")?;
            let fa_t = obj_type(code, "ui.win.ForgeAction")?;
            let obj3d_t = obj_type(code, "h3d.scene.Object")?;
            Craft {
                t,
                rec_t: selected.1,
                selected: selected.0,
                forge,
                confirm_t,
                on_result: mfn(confirm_t, "onResult", &[confirm_t, bool_t], void_t)?,
                cc_t: obj_type(code, "ui.win.CraftConfirm")?,
                cc_result: {
                    let cc = obj_type(code, "ui.win.CraftConfirm")?;
                    mfn(cc, "onResult", &[cc], void_t)?
                },
                fa_t,
                obj3d_t,
                shards: typed(code, fa_t, "metalShards", arr_t)?,
                validate: mfn(fa_t, "validateStep", &[fa_t, obj3d_t], void_t)?,
            }
        },
        mute: {
            let v = field_of_virtual(code, game_prefs.1, "globalVol")?;
            if v.1 != f64_t {
                bail!("PREFS.globalVol: not a Float");
            }
            (v.0, sfn("$Main", "updatePrefs", &[], void_t)?)
        },
        upg: {
            let t = obj_type(code, "ui.win.UpgradeConverter")?;
            let left = field(code, t, "leftInventory")?;
            let elem_t = obj_type(code, "ui.comp.Element")?;
            let ctrl_t = field(code, game_t, "ctrl")?.1;
            let o3 = obj_type(code, "h3d.scene.Object")?;
            let gev = field(code, game_t, "globalEvent")?;
            let stack_t = virtual_type(code, &["chk", "count", "k"])?;
            let item_t = obj_type(code, "st.Item")?;
            let quality_t = obj_type(code, "st.item.Quality")?;
            let grid_t = obj_type(code, "battle.Grid")?;
            Upg {
                grid: (typed(code, battle_t, "grid", grid_t)?, grid_t),
                grid_w: typed(code, grid_t, "w", i32_t)?,
                grid_h: typed(code, grid_t, "h", i32_t)?,
                cell_size: typed(code, grid_t, "cellSize", f64_t)?,
                unit_there: mfn(
                    battle_t,
                    "getUnitThere",
                    &[battle_t, i32_t, i32_t, arr_t, title_start.2],
                    bunit_t,
                )?,
                stack_t,
                stack_k: field_of_virtual(code, stack_t, "k")?,
                to_quality: (mfn(item_t, "toQuality", &[item_t], quality_t)?, quality_t),
                level: mfn(quality_t, "getOriginalLevel", &[quality_t], null_i32_t)?,
                t,
                sel: typed(code, t, "selectedItem", obj_type(code, "st.Item")?)?,
                cost: typed(code, t, "cost", i32_t)?,
                left,
                slots: typed(code, left.1, "slots", arr_t)?,
                btn: field(code, t, "upgradeBtn")?,
                icon_close: field(code, win_t, "iconClose")?,
                host: field(code, win_t, "__host")?,
                enable: typed(code, elem_t, "enable", bool_t)?,
                try_click: mfn(elem_t, "tryClick", &[elem_t], bool_t)?,
                net_button: mfn(elem_t, "netButton", &[elem_t, bool_t], bool_t)?,
                on_right: field(code, elem_t, "onRightClick")?,
                ping: mfn(
                    ctrl_t,
                    "ping",
                    &[ctrl_t, f64_t, f64_t, f64_t, player_t],
                    void_t,
                )?,
                units: typed(code, obj_type(code, "battle.State")?, "units", arr_t)?,
                ent_obj: (typed(code, bunit_t, "obj", o3)?, o3),
                world: field(code, battle_t, "world")?,
                kids: typed(code, o3, "children", arr_t)?,
                gev,
                gev_list: typed(code, gev.1, "updateList", arr_t)?,
            }
        },
        dynobj_t: prim_type(code, "DynObj", |t| matches!(t, Type::DynObj))?,
        state_player: {
            let p = field(code, state_t, "player")?;
            if !is_sub(code, p.1, player_t) {
                bail!("GameState.player is not a BasePlayer");
            }
            p
        },
        pv_t: obj_type(code, "world.PlaceView")?,
        pv_cls: class_global(code, "world.PlaceView")?,
        pv_units: field(code, obj_type(code, "world.PlaceView")?, "activityUnits")?,
        pv_elements: typed(code, obj_type(code, "world.PlaceView")?, "elements", arr_t)?,
        pelem_t: obj_type(code, "ent.p.Element")?,
        pelem_id: typed(code, obj_type(code, "ent.p.Element")?, "id", str_t)?,
        trigger: {
            let m = method(code, ctrl_t, "playerTriggerAction")?;
            let ta = fun_args(code, m);
            let ent_t = obj_type(code, "ent.Entity")?;
            if ta.len() != 4 || ta[0] != ctrl_t || ta[2] != ent_t {
                bail!("Controller.playerTriggerAction: unexpected signature");
            }
            let gm = obj_type(code, "GameMode")?;
            let (sa, sr) = sig(code, method(code, gm, "getPersistStorage")?.findex)?;
            if sa != [gm] || sr != ta[1] {
                bail!("GameMode.getPersistStorage: unexpected signature");
            }
            Trigger {
                fun: m.findex,
                storage: crate::force_leave::slot(code, gm, "getPersistStorage")?,
                storage_t: ta[1],
                ref_bool_t: ta[3],
            }
        },
        npc_t: obj_type(code, "ent.p.Npc")?,
        npc_inspect: {
            let npc_t = obj_type(code, "ent.p.Npc")?;
            let f = method(code, npc_t, "inspect")?;
            let cb = *fun_args(code, f).get(1).context("Npc.inspect arity")?;
            want_sig(code, f.findex, &[npc_t, cb], void_t, "inspect")?;
            (f.findex, cb)
        },
        npc_cls: class_global(code, "ent.p.Npc")?,
        base_check: {
            let f = method(code, obj_type(code, "hl.BaseType")?, "check")?;
            if fun_args(code, f).len() != 2 || f.t.as_fun(code).map(|t| t.ret) != Some(bool_t) {
                bail!("hl.BaseType.check is not (BaseType, v) -> Bool");
            }
            f.findex
        },
        bp_locked: field(code, player_t, "lockedWith")?,
        bp_xy: (
            typed(code, player_t, "x", f64_t)?,
            typed(code, player_t, "y", f64_t)?,
        ),
        get_locked: mfn(game_t, "getPlayerLocked", &[game_t, bool_t], arr_t)?,
        leave_state: {
            let t = obj_type(code, "ent.Place")?;
            let f = method(code, t, "setLeaveState")?;
            let cb = *fun_args(code, f).get(3).context("setLeaveState arity")?;
            want_sig(
                code,
                f.findex,
                &[t, bool_t, bool_t, cb],
                void_t,
                "setLeaveState",
            )?;
            (f.findex, cb)
        },
        place: {
            let t = obj_type(code, "ent.Place")?;
            let region_t = obj_type(code, "st.Region")?;
            let cp = method(code, game_t, "getCurrentPlace")?;
            let ref_bool_t = *fun_args(code, cp)
                .get(1)
                .context("getCurrentPlace: no arg")?;
            if !matches!(code.types[ref_bool_t.0], Type::Ref(x) if x == bool_t) {
                bail!("getCurrentPlace: arg is not a ref<bool>");
            }
            want_sig(code, cp.findex, &[game_t, ref_bool_t], t, "getCurrentPlace")?;
            let gp = method(code, state_t, "getPlace")?;
            let null_bool_t = *fun_args(code, gp)
                .get(2)
                .context("getPlace: no checkCities")?;
            if !matches!(code.types[null_bool_t.0], Type::Null(x) if x == bool_t) {
                bail!("getPlace: checkCities is not a Null<Bool>");
            }
            want_sig(
                code,
                gp.findex,
                &[state_t, str_t, null_bool_t],
                t,
                "getPlace",
            )?;
            let en = method(code, t, "enter")?;
            let ea = fun_args(code, en);
            if ea.len() != 4 || ea[3] != ref_bool_t {
                bail!("Place.enter: unexpected signature");
            }
            let enter_cb = (ea[1], ea[2]);
            want_sig(
                code,
                en.findex,
                &[t, ea[1], ea[2], ref_bool_t],
                void_t,
                "Place.enter",
            )?;
            PlaceF {
                get_place: gp.findex,
                null_bool_t,
                enter: en.findex,
                enter_cb,
                cur: cp.findex,
                ref_bool_t,
                t,
                id: typed(code, t, "id", str_t)?,
                parent: typed(code, t, "parent", t)?,
                region: mfn(t, "getRegion", &[t], region_t)?,
                region_t,
                kind: typed(code, region_t, "kind", str_t)?,
            }
        },
        wset: {
            let item_t = obj_type(code, "st.Item")?;
            let slots = method(code, unit_t, "getEquipSlots")?;
            let (sa, ret) = sig(code, slots.findex)?;
            if ret != arr_t {
                bail!("getEquipSlots: not an ArrayObj");
            }
            let slots_extra = match sa.as_slice() {
                [a] if *a == unit_t => None,
                [a, b, c]
                    if *a == unit_t && matches!(code.types[c.0], Type::Ref(x) if x == bool_t) =>
                {
                    Some((*b, *c))
                }
                _ => bail!("getEquipSlots: unexpected signature"),
            };
            // the slot virtual: autoUnequip's third argument
            let au = static_fn(code, "ui.comp.$ItemSlot", "autoUnequip")?;
            let slot_t = *fun_args(code, au).get(2).context("autoUnequip: no slot")?;
            let ident = field_of_virtual(code, slot_t, "identifier")?;
            if ident.1 != str_t {
                bail!("slot identifier is not a String");
            }
            let get = field_of_virtual(code, slot_t, "get")?;
            let get_ret = match &code.types[get.1 .0] {
                Type::Fun(t) if t.args.is_empty() => t.ret,
                _ => bail!("slot get is not a () -> Item"),
            };
            if get_ret != item_t {
                bail!("slot get does not return an Item");
            }
            let neq = method(code, unit_t, "netEquipSlot")?;
            let na = fun_args(code, neq);
            let (neq_extra_str, neq_cb) = match na.len() {
                6 if na[..4] == [unit_t, str_t, item_t, item_t] => (false, na[5]),
                7 if na[..4] == [unit_t, str_t, item_t, item_t] && na[5] == str_t => (true, na[6]),
                _ => bail!("Unit.netEquipSlot: unexpected signature"),
            };
            // UnitInfo's equip-slot drop callback: addItem(me.inventory, item, ref 0)
            let add = static_fn(
                code,
                "st.player._PlayerInventory.$PlayerInventory_Impl_",
                "addItem",
            )?;
            let aa = fun_args(code, add);
            if aa.len() != 3 || aa[..2] != [inv_t, item_t] {
                bail!("PlayerInventory.addItem: unexpected signature");
            }
            let nop = method(code, inv_t, "_networkOperation")?;
            let op_t = *fun_args(code, nop)
                .get(2)
                .context("_networkOperation: no op")?;
            let Type::Enum { constructs, .. } = &code.types[op_t.0] else {
                bail!("SlotOperation is not an enum");
            };
            let ps = constructs
                .iter()
                .position(|c| s(code, c.name) == "PickSingle" && c.params.is_empty())
                .context("SlotOperation.PickSingle not found")?;
            let content = field(code, inv_t, "content")?;
            WSet {
                content,
                content_arr: field(code, content.1, "array")?,
                pick_single: RefEnumConstruct(ps),
                pick_select: typed(code, pick.1, "select", bool_t)?,
                net_equip: (neq.findex, neq_cb, neq_extra_str),
                add_item: (add.findex, aa[2]),
                drop: mfn(
                    player_t,
                    "_drop",
                    &[player_t, bool_t, item_t, i32_t],
                    bool_t,
                )?,
                learn: mfn(unit_t, "learnSkill", &[unit_t, str_t], void_t)?,
                slots: (slots.findex, slots_extra),
                slot_t,
                ident: ident.0,
                get: (get.0, get.1),
                item_t,
                kind: typed(code, item_t, "kind", str_t)?,
                null_bool_t: na[4],
                weapon2: field(code, unit_t, "secondaryWeapon")?,
                left: field(code, unit_t, "left")?,
            }
        },
        shield: {
            let hud = field(code, bunit_t, "unitHud")?;
            let bars = field(code, hud.1, "healthBars")?;
            let guard = field(code, bars.1, "guard")?;
            let value = field(code, guard.1, "value")?;
            let tf = field(code, guard.1, "tf")?;
            let gg = method(code, bunit_t, "get_guard")?.findex;
            let (ga, gr) = sig(code, gg)?;
            if ga != [bunit_t] {
                bail!("battle.Unit.get_guard: unexpected signature");
            }
            let stats = field(code, bunit_t, "stats")?;
            let obj2_t = obj_type(code, "h2d.Object")?;
            let scene_t = obj_type(code, "h2d.Scene")?;
            let gs = method(code, obj2_t, "getScene")?.findex;
            if sig(code, gs)? != (vec![obj2_t], scene_t) {
                bail!("h2d.Object.getScene: unexpected signature");
            }
            let scene_ctx = field(code, scene_t, "ctx")?;
            Shield {
                hud,
                bars,
                guard,
                value,
                tf,
                visible: typed(code, tf.1, "visible", bool_t)?,
                get_guard: (gg, gr),
                show: mfn(hud.1, "show", &[hud.1, bool_t, bool_t], void_t)?,
                get_scene: (gs, scene_t),
                scene_ctx,
                sync: mfn(bars.1, "sync", &[bars.1, scene_ctx.1], void_t)?,
                stats,
                taken: mfn(stats.1, "get_damageTakenPercent", &[stats.1], i32_t)?,
                reduce: mfn(stats.1, "get_damageReducePercent", &[stats.1], i32_t)?,
            }
        },
        fief: {
            let base_type_t = obj_type(code, "hl.BaseType")?;
            let alloc_array = native(code, "alloc_array", &[type_t, i32_t], arr_arr.1)?;
            let arr_push = proto(code, arr_t, "push")?;
            want_sig(code, arr_push, &[arr_t, dyn_t], i32_t, "ArrayObj.push")?;
            let const_cls = class_global(code, "Const")?;
            let const_wtf = typed(code, const_cls.1, "WTF", str_t)?;
            let const_has_dlc = field(code, const_cls.1, "hasDLC")?;
            if !matches!(&code.types[const_has_dlc.1 .0], Type::Fun(f) if f.args == [str_t] && f.ret == bool_t)
                || !obj(code, const_cls.1)?
                    .bindings
                    .iter()
                    .any(|(fi, _)| *fi == const_has_dlc.0)
            {
                bail!("$Const.hasDLC: unexpected field/binding");
            }
            let can_save = mfn(game_t, "canSave", &[game_t], bool_t)?;
            let prog_t = obj_type(code, "st.player.Progress")?;
            let get_progress = (mfn(state_t, "get_progress", &[state_t], prog_t)?, prog_t);
            let get_counter = mfn(prog_t, "getCounter", &[prog_t, str_t], i32_t)?;
            let fief_t = obj_type(code, "st.player.Fief")?;
            let get_fief = (mfn(state_t, "get_fief", &[state_t], fief_t)?, fief_t);
            let fief_city = field(code, fief_t, "city")?;
            let city_t = fief_city.1;
            let fief_populations = field(code, fief_t, "populations")?;
            let mapdata_map = field(code, fief_populations.1, "map")?;
            let fief_goals_comp = field(code, fief_t, "goalsCompletion")?;
            let fief_relations = field(code, fief_t, "relationsLevel")?;
            let place_t = obj_type(code, "ent.Place")?;
            let gm_t = obj_type(code, "GameMode")?;
            let cp = method(code, game_t, "getCurrentPlace")?;
            let ref_bool_t = *fun_args(code, cp)
                .get(1)
                .context("getCurrentPlace: no arg")?;
            let slot_t = obj_type(code, "st.player.fief.FiefSlot")?;
            let cb_m = method(code, fief_t, "canBuild")?;
            let cb_args = fun_args(code, cb_m);
            if cb_args.len() != 3 || cb_args[..2] != [fief_t, slot_t] {
                bail!("Fief.canBuild: unexpected signature");
            }
            want_sig(code, cb_m.findex, &cb_args, bool_t, "Fief.canBuild")?;
            let fief_can_build = (cb_m.findex, cb_args[2]);
            let goal_t = obj_type(code, "st.player.fief.FiefGoal")?;
            let district_t = obj_type(code, "st.player.fief.FiefDistrict")?;
            let pd_t = obj_type(code, "st.player.fief.FiefPlaceData")?;
            let obj3d_t = obj_type(code, "h3d.scene.Object")?;
            let slot_inf = field(code, slot_t, "inf")?;
            let inf_props = field_of_virtual(code, slot_inf.1, "props")?;
            let props_fief = field_of_virtual(code, inf_props.1, "fief")?;
            let fief_always_vis = field_of_virtual(code, props_fief.1, "alwaysVisible")?;
            if !matches!(code.types[fief_always_vis.1 .0], Type::Null(x) if x == bool_t) {
                bail!("Element.inf.props.fief.alwaysVisible is not Null<Bool>");
            }
            let vp_m = method(code, slot_t, "getValidPlaces")?;
            want_sig(code, vp_m.findex, &[slot_t], arr_t, "getValidPlaces")?;
            let arr_alloc = vp_m
                .ops
                .windows(3)
                .find_map(|w| match w {
                    [Opcode::Call2 { fun, dst: r1, .. }, Opcode::UnsafeCast { dst: r2, src: r1b }, Opcode::Call1 { fun: wrap, arg0: r2b, .. }]
                        if *fun == alloc_array && r1 == r1b && r2 == r2b =>
                    {
                        Some(*wrap)
                    }
                    _ => None,
                })
                .context("ArrayObj.alloc not found in getValidPlaces")?;
            want_sig(code, arr_alloc, &[arr_arr.1], arr_t, "ArrayObj.alloc")?;
            let mut valid_hits = Vec::new();
            for &rt in &vp_m.regs {
                if valid_hits.iter().any(|(t, _, _, _)| *t == rt) {
                    continue;
                }
                if let Type::Virtual { .. } = &code.types[rt.0] {
                    if let (Ok(v_inf), Ok(v_src)) = (
                        field_of_virtual(code, rt, "inf"),
                        field_of_virtual(code, rt, "src"),
                    ) {
                        if v_src.1 == str_t {
                            if let Ok(v_id) = field_of_virtual(code, v_inf.1, "id") {
                                if v_id.1 == str_t {
                                    valid_hits.push((rt, v_inf, v_id.0, v_src.0));
                                }
                            }
                        }
                    }
                }
            }
            let [(valid_t, valid_inf, valid_inf_id, valid_src)] = valid_hits[..] else {
                bail!(
                    "FiefSlot.getValidPlaces: expected 1 valid-place virtual, found {}",
                    valid_hits.len()
                );
            };
            let st_m = method(code, pd_t, "setTaxes")?;
            let st_args = fun_args(code, st_m);
            if st_args.len() != 3 || st_args[..2] != [pd_t, i32_t] {
                bail!("FiefPlaceData.setTaxes: unexpected signature");
            }
            want_sig(code, st_m.findex, &st_args, void_t, "setTaxes")?;
            let sp_m = method(code, pd_t, "selectProdItem")?;
            let sp_args = fun_args(code, sp_m);
            if sp_args.len() != 4 || sp_args[..3] != [pd_t, str_t, i32_t] {
                bail!("FiefPlaceData.selectProdItem: unexpected signature");
            }
            want_sig(code, sp_m.findex, &sp_args, void_t, "selectProdItem")?;
            let mode_t = obj_type(code, "st.player.fief.FiefMode")?;
            let mode_cls = class_global(code, "st.player.fief.FiefMode")?;
            let fcw_t = obj_type(code, "ui.win.fief.FiefCityWorld")?;
            let mode_window = field(code, mode_t, "fiefWindow")?;
            if mode_window.1 != fcw_t {
                bail!("FiefMode.fiefWindow is not FiefCityWorld");
            }
            let fcd_t = obj_type(code, "ui.comp.fief.FiefCounterDisplay")?;
            let fcd_cls = class_global(code, "ui.comp.fief.FiefCounterDisplay")?;
            let fcd_tip_fn = field(code, fcd_t, "getTipContent")?;
            if !matches!(&code.types[fcd_tip_fn.1 .0], Type::Fun(f) if f.args.is_empty() && f.ret == obj_t)
            {
                bail!("FiefCounterDisplay.getTipContent is not () -> h2d.Object");
            }
            let text_t = obj_type(code, "h2d.Text")?;
            let text_cls = class_global(code, "h2d.Text")?;
            for cls_t in [mode_cls.1, fcd_cls.1, text_cls.1] {
                if !is_sub(code, cls_t, base_type_t) {
                    bail!("fief class global is not a hl.BaseType");
                }
            }
            let pelem_t = obj_type(code, "ent.p.Element")?;
            if !is_sub(code, district_t, pelem_t) || !is_sub(code, slot_t, pelem_t) {
                bail!("FiefDistrict/FiefSlot is not an ent.p.Element");
            }
            FiefH {
                base_type_t,
                alloc_array,
                arr_alloc,
                arr_push,
                const_cls,
                const_wtf,
                const_has_dlc,
                can_save,
                get_progress,
                get_counter,
                get_fief,
                fief_level: typed(code, fief_t, "level", i32_t)?,
                fief_city,
                fief_being_built: typed(code, fief_t, "beingBuilt", arr_t)?,
                fief_populations,
                mapdata_map,
                fief_goals: typed(code, fief_t, "goals", proxy_t)?,
                fief_goals_comp,
                fief_relations,
                fief_is_avail: mfn(fief_t, "isAvailable", &[fief_t], bool_t)?,
                fief_get_mode: mfn(fief_t, "getMode", &[fief_t], gm_t)?,
                fief_get_data: mfn(
                    fief_t,
                    "getData",
                    &[fief_t, unit_t, place_t, ref_bool_t],
                    dyn_t,
                )?,
                fief_can_build,
                fief_update_effects: mfn(fief_t, "updateEffects", &[fief_t], void_t)?,
                goal_t,
                goal_id: typed(code, goal_t, "id", str_t)?,
                goal_succeed: typed(code, goal_t, "succeed", bool_t)?,
                goal_failed: typed(code, goal_t, "failed", bool_t)?,
                goal_hidden: typed(code, goal_t, "hidden", bool_t)?,
                city_districts: typed(code, city_t, "districts", arr_t)?,
                city_get_districts: mfn(city_t, "get_districts", &[city_t], arr_t)?,
                district_t,
                district_slots: typed(code, district_t, "slots", arr_t)?,
                district_get_slots: mfn(district_t, "get_slots", &[district_t], arr_t)?,
                district_main_place: (mfn(district_t, "get_mainPlace", &[district_t], pd_t)?, pd_t),
                slot_t,
                slot_place: typed(code, slot_t, "fiefPlace", place_t)?,
                slot_obj: typed(code, slot_t, "obj", obj3d_t)?,
                slot_inf,
                inf_props,
                props_fief,
                fief_always_vis,
                slot_valid_places: vp_m.findex,
                slot_build_place: mfn(slot_t, "buildPlace", &[slot_t, str_t, str_t], void_t)?,
                valid_t,
                valid_inf,
                valid_inf_id,
                valid_src,
                place_obj: typed(code, place_t, "obj", obj3d_t)?,
                obj3d_t,
                obj3d_children: typed(code, obj3d_t, "children", arr_t)?,
                pd_taxes: typed(code, pd_t, "taxes", i32_t)?,
                pd_max_taxes: mfn(pd_t, "getMaxTaxes", &[pd_t], i32_t)?,
                pd_set_taxes: (st_m.findex, st_args[2]),
                pd_select_prod: (sp_m.findex, sp_args[3]),
                mode_t,
                mode_cls,
                mode_window,
                win_leave: mfn(fcw_t, "leave", &[fcw_t], void_t)?,
                fcd_t,
                fcd_cls,
                fcd_cid: typed(code, fcd_t, "cid", str_t)?,
                fcd_value: typed(code, fcd_t, "value", i32_t)?,
                fcd_needs: typed(code, fcd_t, "needs", i32_t)?,
                fcd_from_log: typed(code, fcd_t, "fromLog", bool_t)?,
                fcd_val_text: mfn(fcd_t, "getValueText", &[fcd_t], str_t)?,
                fcd_tip_fn,
                text_t,
                text_cls,
                text_field: typed(code, text_t, "text", str_t)?,
            }
        },
        nochest: {
            let camp_t = obj_type(code, "st.player.Camp")?;
            let grid_t = obj_type(code, "st.player.GridData")?;
            if !is_sub(code, camp_t, grid_t) {
                bail!("st.player.Camp is not a subclass of st.player.GridData");
            }
            let tool_t = obj_type(code, "st.item.Tool")?;
            let get_camp = mfn(state_t, "get_camp", &[state_t], camp_t)?;
            let gt = method(code, grid_t, "getTool")?;
            let ref_bool_t = *fun_args(code, gt)
                .get(2)
                .context("GridData.getTool: no arg 2")?;
            if !matches!(code.types[ref_bool_t.0], Type::Ref(x) if x == bool_t) {
                bail!("GridData.getTool: arg 2 is not ref<bool>");
            }
            want_sig(
                code,
                gt.findex,
                &[grid_t, str_t, ref_bool_t],
                tool_t,
                "GridData.getTool",
            )?;
            let remove_tool = mfn(grid_t, "removeTool", &[grid_t, tool_t, ref_bool_t], void_t)?;
            let gi_upd = method(code, game_inv.1, "update")?;
            let mp_camp_chest = gi_upd.ops.iter().find_map(|o| match o {
                Opcode::Call1 { fun, .. }
                    if fname(code, *fun).is_empty()
                        && sig(code, *fun).ok() == Some((vec![camp_t], void_t)) =>
                {
                    fun_index(code, *fun).ok()
                }
                _ => None,
            });
            NoChest {
                get_camp: (get_camp, camp_t),
                get_tool: (gt.findex, tool_t),
                remove_tool,
                ref_bool_t,
                mp_camp_chest,
            }
        },
    })
}

/// Label names for generated code (a handful per build).
fn lbl(prefix: &str, n: &mut usize) -> &'static str {
    *n += 1;
    Box::leak(format!("{prefix}{n}").into_boxed_str())
}

/// `harnessFind(want: Type) -> ui.Window` (or `harnessFindTop` when `reverse`
/// is true, scanning each window list topmost-first from `len - 1` down to `0`):
/// open window whose runtime type is `want`, or null.
fn build_find(code: &mut Bytecode, c: &Ctx, reverse: bool) -> Result<RefFun> {
    let k0 = int_const(code, 0);
    let mut r = Regs(vec![]);
    let want = r.r(c.type_t);
    let tcls = r.r(c.title.1);
    let ts = r.r(c.title.3);
    let tui = r.r(c.title_ui.1);
    let gcls = r.r(c.game_cls_t);
    let g = r.r(c.game_t);
    let gui = r.r(c.global_ui.1);
    let mode = r.r(c.g.mode.1);
    let arr = r.r(c.arr_t);
    let raw = r.r(c.arr_arr.1);
    let n = r.r(c.i32_t);
    let ix = r.r(c.i32_t);
    let zero = reverse.then(|| r.r(c.i32_t));
    let d = r.r(c.dyn_t);
    let t = r.r(c.type_t);
    let w = r.r(c.win_t);
    let mut a = Asm::new();
    if let Some(zero) = zero {
        a.int(zero, k0);
    }
    let mut k = 0;
    // One search of `owner.windows`; falls through when nothing matched.
    let search = |a: &mut Asm, owner: Reg, k: &mut usize| {
        let (next, top) = (lbl("fn", k), lbl("ft", k));
        a.if_null(owner, next);
        a.fld(arr, owner, c.windows);
        a.if_null(arr, next);
        a.fld(n, arr, c.arr_len);
        a.fld(raw, arr, c.arr_arr.0);
        if let Some(zero) = zero {
            a.op(Opcode::Mov { dst: ix, src: n });
            a.loop_head(top);
            a.op(Opcode::Decr { dst: ix });
            a.jmp(
                Opcode::JSLt {
                    a: ix,
                    b: zero,
                    offset: 0,
                },
                next,
            );
            a.op(Opcode::GetArray {
                dst: d,
                array: raw,
                index: ix,
            });
        } else {
            a.int(ix, k0);
            a.loop_head(top);
            a.jmp(
                Opcode::JSGte {
                    a: ix,
                    b: n,
                    offset: 0,
                },
                next,
            );
            a.op(Opcode::GetArray {
                dst: d,
                array: raw,
                index: ix,
            });
            a.op(Opcode::Incr { dst: ix });
        }
        a.if_null(d, top);
        a.op(Opcode::GetType { dst: t, src: d });
        a.jmp(
            Opcode::JNotEq {
                a: t,
                b: want,
                offset: 0,
            },
            top,
        );
        a.op(Opcode::SafeCast { dst: w, src: d });
        a.op(Opcode::Ret { ret: w });
        a.label(next);
    };
    a.gg(tcls, c.title.0);
    a.fld(ts, tcls, c.title.2);
    a.if_null(ts, "game");
    a.fld(tui, ts, c.title_ui.0);
    search(&mut a, tui, &mut k);
    a.label("game");
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "none");
    a.fld(gui, g, c.global_ui.0);
    search(&mut a, gui, &mut k);
    a.fld(mode, g, c.g.mode.0);
    search(&mut a, mode, &mut k);
    a.label("none");
    a.op(Opcode::Null { dst: w });
    a.op(Opcode::Ret { ret: w });
    push_fn(code, vec![c.type_t], c.win_t, r.0, a.finish(), c.dbg)
}

/// `harnessUid(me: mpman.User) -> mpman.User`: with the harness on, the local
/// player is `User.make("X" + N + me.id.substr(1), me.name)` (registered in
/// mpman.User.userMap under that id, so `lobby.owner == getUser()` holds).
fn build_uid(code: &mut Bytecode, c: &Ctx) -> Result<RefFun> {
    let k1 = int_const(code, 1);
    let s_inst = str_global(code, c.str_t, "WARTALES_MP_TEST_INSTANCE");
    let s_x = str_global(code, c.str_t, "X");
    let s_log = str_global(code, c.str_t, "harness: player id ");
    let mut r = Regs(vec![]);
    let u = r.r(c.user_t);
    let void = r.r(c.void_t);
    let e = r.r(c.str_t);
    let s = r.r(c.str_t);
    let id = r.r(c.str_t);
    let ni = r.r(c.null_i32_t);
    let k = r.r(c.i32_t);
    let d = r.r(c.dyn_t);
    let mut a = Asm::new();
    a.if_null(u, "ret");
    a.gg(s, s_inst);
    a.call(e, c.get_env, &[s]);
    a.if_null(e, "ret");
    a.fld(id, u, c.user_id);
    a.if_null(id, "ret");
    if std::env::var("WARTALES_MP_TEST_SDR").as_deref() == Ok("1")
        && std::env::var("WARTALES_MP_TEST_INSTANCE").as_deref() == Ok("2")
    {
        // Match the socket peer's synthetic SteamID in sdrbridge/harness.rs.
        a.gg(s, str_global(code, c.str_t, "S02332211"));
    } else {
        a.int(k, k1);
        a.op(Opcode::Null { dst: ni });
        a.call(id, c.substr, &[id, k, ni]);
        a.gg(s, s_x);
        a.call(s, c.add, &[s, e]);
        a.call(s, c.add, &[s, id]);
    }
    a.fld(id, u, c.user_name);
    a.call(u, c.user_make, &[s, id]);
    a.gg(id, s_log);
    a.call(s, c.add, &[id, s]);
    a.op(Opcode::Mov { dst: d, src: s });
    a.call(void, c.println, &[d]);
    a.label("ret");
    a.op(Opcode::Ret { ret: u });
    push_fn(code, vec![c.user_t], c.user_t, r.0, a.finish(), c.dbg)
}

/// Builder of the dump JSON: `j = j + piece`.
struct J<'a> {
    a: Asm,
    c: &'a Ctx,
    j: Reg,
    s: Reg,
    /// JSON value temporaries: `t` the String, `u`/`f` print's null space/replacer.
    t: Reg,
    u: Reg,
    f: Reg,
    d: Reg,
    n: usize,
}

impl J<'_> {
    fn lit(&mut self, code: &mut Bytecode, text: &'static str) {
        let g = str_global(code, self.c.str_t, text);
        self.a.gg(self.s, g);
        self.cat(self.s);
    }
    fn cat(&mut self, r: Reg) {
        self.a.call(self.j, self.c.add, &[self.j, r]);
    }
    /// Std.string of a plain value (i32/f64/bool): boxed first.
    fn val(&mut self, r: Reg) {
        self.a.op(Opcode::ToDyn {
            dst: self.d,
            src: r,
        });
        self.a.call(self.s, self.c.std_string, &[self.d]);
        self.cat(self.s);
    }
    /// `,"key":` then `obj.field` as a plain value, `tmp` typed as the field.
    fn kv(&mut self, code: &mut Bytecode, key: &str, obj: Reg, field: RefField, tmp: Reg) {
        let key: &'static str = Box::leak(format!(",\"{key}\":").into_boxed_str());
        self.lit(code, key);
        self.a.fld(tmp, obj, field);
        self.val(tmp);
    }
    /// `p.name` as a JSON string (or null) for a BasePlayer register.
    fn player(&mut self, code: &mut Bytecode, p: Reg, tmp_s: Reg) {
        let null = lbl("pn", &mut self.n);
        let end = lbl("pe", &mut self.n);
        self.a.if_null(p, null);
        self.a.fld(tmp_s, p, self.c.player_name);
        self.str_q(tmp_s);
        self.a.go(end);
        self.a.label(null);
        self.lit(code, "null");
        self.a.label(end);
        self.a.op(Opcode::Label);
    }
    /// `,"connected":` of a BasePlayer register (null without one).
    fn connected(&mut self, code: &mut Bytecode, p: Reg, tmp_b: Reg) {
        let null = lbl("cn", &mut self.n);
        let end = lbl("ce", &mut self.n);
        self.lit(code, ",\"connected\":");
        self.a.if_null(p, null);
        self.a.fld(tmp_b, p, self.c.player_connected);
        self.val(tmp_b);
        self.a.go(end);
        self.a.label(null);
        self.lit(code, "null");
        self.a.label(end);
        self.a.op(Opcode::Label);
    }
    /// A String register as a JSON string, escaped; null as null.
    fn str_q(&mut self, r: Reg) {
        self.a.op(Opcode::Mov {
            dst: self.t,
            src: r,
        });
        self.quoted();
    }
    /// Std.string of an object register as a JSON string; null as null.
    fn obj_q(&mut self, r: Reg) {
        self.a.op(Opcode::Mov {
            dst: self.d,
            src: r,
        });
        self.a.op(Opcode::Null { dst: self.t });
        let null = lbl("on", &mut self.n);
        self.a.if_null(r, null);
        self.a.call(self.t, self.c.std_string, &[self.d]);
        self.a.label(null);
        self.quoted();
    }
    /// `t` (String or null) as a JSON value: haxe.format.JsonPrinter.print,
    /// the game's own serializer (full escaping, null as null).
    fn quoted(&mut self) {
        self.a.op(Opcode::Mov {
            dst: self.d,
            src: self.t,
        });
        self.a.op(Opcode::Null { dst: self.f });
        self.a.op(Opcode::Null { dst: self.u });
        self.a
            .call(self.t, self.c.json_print, &[self.d, self.f, self.u]);
        self.cat(self.t);
    }
}

/// `harnessCam()`: one "harness: cam <camera> <dragMode>" line for the battle
/// camera (Std.string of battle.state.camera: x, y, targetX/Y, followSpeed,
/// targetFollowSpeed, ...); nothing outside a battle; never throws.
fn build_cam(code: &mut Bytecode, c: &Ctx) -> Result<RefFun> {
    let s_cam = str_global(code, c.str_t, "harness: cam ");
    let s_sp = str_global(code, c.str_t, " ");
    let mut r = Regs(vec![]);
    let (void, exc, d, s, s2) = (
        r.r(c.void_t),
        r.r(c.dyn_t),
        r.r(c.dyn_t),
        r.r(c.str_t),
        r.r(c.str_t),
    );
    let (gcls, g, battle, bst, cam, drg) = (
        r.r(c.game_cls_t),
        r.r(c.game_t),
        r.r(c.battle_t),
        r.r(c.battle_state.1),
        r.r(c.state_camera.1),
        r.r(c.battle_drag.1),
    );
    let mut a = Asm::new();
    a.jmp(Opcode::Trap { exc, offset: 0 }, "catch");
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "out");
    a.fld(battle, g, c.g.battle);
    a.if_null(battle, "out");
    a.fld(bst, battle, c.battle_state.0);
    a.if_null(bst, "out");
    a.fld(cam, bst, c.state_camera.0);
    a.gg(s, s_cam);
    a.op(Opcode::Mov { dst: d, src: cam });
    a.call(s2, c.std_string, &[d]);
    a.call(s, c.add, &[s, s2]);
    a.gg(s2, s_sp);
    a.call(s, c.add, &[s, s2]);
    a.fld(drg, battle, c.battle_drag.0);
    a.op(Opcode::Mov { dst: d, src: drg });
    a.call(s2, c.std_string, &[d]);
    a.call(s, c.add, &[s, s2]);
    a.op(Opcode::Mov { dst: d, src: s });
    a.call(void, c.println, &[d]);
    a.label("out");
    a.op(Opcode::EndTrap { exc });
    a.op(Opcode::Ret { ret: void });
    a.label("catch");
    a.op(Opcode::Ret { ret: void });
    push_fn(code, vec![], c.void_t, r.0, a.finish(), c.dbg)
}

/// `harnessCollect(obj: h2d.Object, cls: hl.BaseType, out: ArrayObj)`: pre-order
/// DFS collecting every descendant (including `obj`) passing `cls.check`.
fn build_collect(code: &mut Bytecode, c: &Ctx) -> Result<RefFun> {
    let self_fn = next_findex(code)?;
    let k0 = int_const(code, 0);
    let mut r = Regs(vec![]);
    let obj = r.r(c.obj_t);
    let cls = r.r(c.fief.base_type_t);
    let out = r.r(c.arr_t);
    let void = r.r(c.void_t);
    let b = r.r(c.bool_t);
    let i = r.r(c.i32_t);
    let ix = r.r(c.i32_t);
    let n = r.r(c.i32_t);
    let ch = r.r(c.arr_t);
    let raw = r.r(c.arr_arr.1);
    let d = r.r(c.dyn_t);
    let child = r.r(c.obj_t);
    let mut a = Asm::new();
    a.if_null(obj, "ret");
    a.call(b, c.base_check, &[cls, obj]);
    a.if_false(b, "kids");
    a.call(i, c.fief.arr_push, &[out, obj]);
    a.label("kids");
    a.fld(ch, obj, c.obj_children);
    a.if_null(ch, "ret");
    a.fld(n, ch, c.arr_len);
    a.fld(raw, ch, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("lp");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: raw,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.if_null(d, "lp");
    a.op(Opcode::SafeCast { dst: child, src: d });
    a.if_null(child, "lp");
    a.call(void, self_fn, &[child, cls, out]);
    a.go("lp");
    a.label("ret");
    a.op(Opcode::Ret { ret: void });
    let actual = push_fn(
        code,
        vec![c.obj_t, c.fief.base_type_t, c.arr_t],
        c.void_t,
        r.0,
        a.finish(),
        c.dbg,
    )?;
    if actual != self_fn {
        bail!("harnessCollect findex mismatch");
    }
    Ok(actual)
}

/// `harnessFiefFind(list: ArrayObj, key: String) -> ent.p.Element`: resolves a
/// 0-based numeric index or an exact `Element.id` match; null if absent.
fn build_fief_find(code: &mut Bytecode, c: &Ctx) -> Result<RefFun> {
    let k0 = int_const(code, 0);
    let mut r = Regs(vec![]);
    let list = r.r(c.arr_t);
    let key = r.r(c.str_t);
    let res = r.r(c.pelem_t);
    let ni = r.r(c.null_i32_t);
    let ix = r.r(c.i32_t);
    let n = r.r(c.i32_t);
    let k = r.r(c.i32_t);
    let klen = r.r(c.i32_t);
    let elen = r.r(c.i32_t);
    let raw = r.r(c.arr_arr.1);
    let d = r.r(c.dyn_t);
    let el = r.r(c.pelem_t);
    let eid = r.r(c.str_t);
    let mut a = Asm::new();
    a.op(Opcode::Null { dst: res });
    a.if_null(list, "ret");
    a.if_null(key, "ret");
    a.fld(n, list, c.arr_len);
    a.fld(raw, list, c.arr_arr.0);
    a.call(ni, c.parse_int, &[key]);
    a.if_null(ni, "by_id");
    a.op(Opcode::SafeCast { dst: ix, src: ni });
    a.int(k, k0);
    a.jmp(
        Opcode::JSLt {
            a: ix,
            b: k,
            offset: 0,
        },
        "ret",
    );
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: raw,
        index: ix,
    });
    a.op(Opcode::SafeCast { dst: res, src: d });
    a.go("ret");
    a.label("by_id");
    a.op(Opcode::Null { dst: ni });
    a.fld(klen, key, c.str_len);
    a.int(ix, k0);
    a.loop_head("lp");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: raw,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.if_null(d, "lp");
    a.op(Opcode::SafeCast { dst: el, src: d });
    a.if_null(el, "lp");
    a.fld(eid, el, c.pelem_id);
    a.if_null(eid, "lp");
    a.fld(elen, eid, c.str_len);
    a.jmp(
        Opcode::JNotEq {
            a: elen,
            b: klen,
            offset: 0,
        },
        "lp",
    );
    a.call(k, c.index_of, &[eid, key, ni]);
    a.int(elen, k0);
    a.jmp(
        Opcode::JNotEq {
            a: k,
            b: elen,
            offset: 0,
        },
        "lp",
    );
    a.op(Opcode::Mov { dst: res, src: el });
    a.label("ret");
    a.op(Opcode::Ret { ret: res });
    push_fn(
        code,
        vec![c.arr_t, c.str_t],
        c.pelem_t,
        r.0,
        a.finish(),
        c.dbg,
    )
}

/// `harnessFiefDump(seq: String, dir: String)`: writes `<dir>fief.json`.
/// Reads raw `city.districts` and `district.slots` before any lazy getters, and
/// checks `fief.getData(null, slot.fiefPlace, &false)` before any `getTipContent()`.
fn build_fiefdump(code: &mut Bytecode, c: &Ctx, find: RefFun, collect: RefFun) -> Result<RefFun> {
    let k0 = int_const(code, 0);
    let km1 = int_const(code, -1);
    let s_open = str_global(code, c.str_t, "{\"seq\":\"");
    let s_fief_json = str_global(code, c.str_t, "fief.json");
    let s_pop = str_global(code, c.str_t, "Fief_Val_Pop");
    let s_empty = str_global(code, c.str_t, "");
    let s_sep = str_global(code, c.str_t, " | ");

    let fh = &c.fief;
    let mut r = Regs(vec![]);
    let seq = r.r(c.str_t);
    let dir = r.r(c.str_t);
    let void = r.r(c.void_t);
    let j = r.r(c.str_t);
    let s = r.r(c.str_t);
    let s2 = r.r(c.str_t);
    let path = r.r(c.str_t);
    let u = r.r(c.str_t);
    let jrep = r.r(c.json_rep_t);
    let d = r.r(c.dyn_t);
    let i = r.r(c.i32_t);
    let kk = r.r(c.i32_t);
    let b = r.r(c.bool_t);
    let first = r.r(c.bool_t);
    let first_s = r.r(c.bool_t);
    let first_t = r.r(c.bool_t);
    let ty = r.r(c.type_t);
    let gcls = r.r(c.game_cls_t);
    let g = r.r(c.game_t);
    let gst = r.r(c.state_t);
    let fief = r.r(fh.get_fief.1);
    let city = r.r(fh.fief_city.1);
    let const_o = r.r(fh.const_cls.1);
    let hd_fn = r.r(fh.const_has_dlc.1);
    let gm = r.r(c.g.mode.1);
    let prog = r.r(fh.get_progress.1);
    let md = r.r(fh.fief_populations.1);
    let pmap = r.r(fh.mapdata_map.1);
    let proxy = r.r(c.lobby_players.1);
    let parr = r.r(c.proxy_array.1);
    let goal = r.r(fh.goal_t);
    let gcomp = r.r(fh.fief_goals_comp.1);
    let rel = r.r(fh.fief_relations.1);
    let list = r.r(c.arr_t);
    let raw = r.r(c.arr_arr.1);
    let n = r.r(c.i32_t);
    let ix = r.r(c.i32_t);
    let dlist = r.r(c.arr_t);
    let draw = r.r(c.arr_arr.1);
    let dn = r.r(c.i32_t);
    let dix = r.r(c.i32_t);
    let dist = r.r(fh.district_t);
    let slist = r.r(c.arr_t);
    let sraw = r.r(c.arr_arr.1);
    let sn = r.r(c.i32_t);
    let six = r.r(c.i32_t);
    let slot = r.r(fh.slot_t);
    let pl = r.r(c.place.t);
    let pd = r.r(fh.district_main_place.1);
    let u_null = r.r(c.unit_t);
    let ref_b = r.r(c.place.ref_bool_t);
    let o3 = r.r(fh.obj3d_t);
    let cb_null = r.r(fh.fief_can_build.1);
    let sinf = r.r(fh.slot_inf.1);
    let sprops = r.r(fh.inf_props.1);
    let sfief = r.r(fh.props_fief.1);
    let sav = r.r(fh.fief_always_vis.1);
    let mcls = r.r(fh.mode_cls.1);
    let fm = r.r(fh.mode_t);
    let win = r.r(c.win_t);
    let fcw = r.r(fh.mode_window.1);
    let wrt = r.r(c.win_root.1);
    let root_obj = r.r(c.obj_t);
    let fcd_c = r.r(fh.fcd_cls.1);
    let cd = r.r(fh.fcd_t);
    let tip_fn = r.r(fh.fcd_tip_fn.1);
    let tip_obj = r.r(c.obj_t);
    let tip_str = r.r(c.str_t);
    let tlist = r.r(c.arr_t);
    let traw = r.r(c.arr_arr.1);
    let tn = r.r(c.i32_t);
    let tix = r.r(c.i32_t);
    let txt_c = r.r(fh.text_cls.1);
    let tx = r.r(fh.text_t);

    let mut w = J {
        a: Asm::new(),
        c,
        j,
        s: s2,
        t: path,
        u,
        f: jrep,
        d,
        n: 0,
    };
    w.a.gg(j, s_open);
    w.cat(seq);
    w.a.gg(gcls, c.game_g);
    w.a.fld(g, gcls, c.game_inst);
    w.a.if_set(g, "has_game");
    w.lit(code, "\",\"game\":false}");
    w.a.go("write");
    w.a.label("has_game");
    w.a.fld(gst, g, c.g.state);
    w.a.if_null(gst, "no_fief");
    w.a.call(fief, fh.get_fief.0, &[gst]);
    w.a.if_set(fief, "has_fief");
    w.a.label("no_fief");
    w.lit(code, "\",\"game\":true,\"hasFief\":false}");
    w.a.go("write");
    w.a.label("has_fief");
    w.lit(code, "\",\"game\":true,\"hasFief\":true");

    // raw city.districts length BEFORE calling city.get_districts()
    w.a.fld(city, fief, fh.fief_city.0);
    w.a.int(i, km1);
    w.a.if_null(city, "raw_d_done");
    w.a.fld(list, city, fh.city_districts);
    w.a.if_null(list, "raw_d_done");
    w.a.fld(i, list, c.arr_len);
    w.a.label("raw_d_done");
    w.lit(code, ",\"rawDistrictsLen\":");
    w.val(i);

    // hasDlc via $Const.hasDLC($Const.WTF)
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    w.a.gg(const_o, fh.const_cls.0);
    w.a.if_null(const_o, "dlc_done");
    w.a.fld(hd_fn, const_o, fh.const_has_dlc.0);
    w.a.if_null(hd_fn, "dlc_done");
    w.a.fld(s, const_o, fh.const_wtf);
    w.a.op(Opcode::CallClosure {
        dst: b,
        fun: hd_fn,
        args: vec![s],
    });
    w.a.label("dlc_done");
    w.lit(code, ",\"hasDlc\":");
    w.val(b);

    w.kv(code, "level", fief, fh.fief_level, i);
    w.lit(code, ",\"isAvailable\":");
    w.a.call(b, fh.fief_is_avail, &[fief]);
    w.val(b);

    w.a.call(gm, fh.fief_get_mode, &[fief]);
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    w.a.if_null(gm, "infief_done");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    w.a.label("infief_done");
    w.lit(code, ",\"inFief\":");
    w.val(b);

    w.a.int(i, km1);
    w.a.fld(list, fief, fh.fief_being_built);
    w.a.if_null(list, "bb_done");
    w.a.fld(i, list, c.arr_len);
    w.a.label("bb_done");
    w.lit(code, ",\"beingBuilt\":");
    w.val(i);

    w.lit(code, ",\"canSave\":");
    w.a.call(b, fh.can_save, &[g]);
    w.val(b);

    w.a.int(i, km1);
    w.a.call(prog, fh.get_progress.0, &[gst]);
    w.a.if_null(prog, "pop_done");
    w.a.gg(s, s_pop);
    w.a.call(i, fh.get_counter, &[prog, s]);
    w.a.label("pop_done");
    w.lit(code, ",\"pop\":");
    w.val(i);

    w.a.op(Opcode::Null { dst: pmap });
    w.a.fld(md, fief, fh.fief_populations.0);
    w.a.if_null(md, "pmap_q");
    w.a.fld(pmap, md, fh.mapdata_map.0);
    w.a.label("pmap_q");
    w.lit(code, ",\"populations\":");
    w.obj_q(pmap);

    // goals + goalsCompletion + relations
    w.lit(code, ",\"goals\":[");
    w.a.fld(proxy, fief, fh.fief_goals);
    w.a.if_null(proxy, "goals_end");
    w.a.fld(parr, proxy, c.proxy_array.0);
    w.a.op(Opcode::SafeCast {
        dst: list,
        src: parr,
    });
    w.a.if_null(list, "goals_end");
    w.a.fld(n, list, c.arr_len);
    w.a.fld(raw, list, c.arr_arr.0);
    w.a.int(ix, k0);
    w.a.op(Opcode::Bool {
        dst: first,
        value: ValBool(true),
    });
    w.a.loop_head("g_lp");
    w.a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "goals_end",
    );
    w.a.op(Opcode::GetArray {
        dst: d,
        array: raw,
        index: ix,
    });
    w.a.op(Opcode::Incr { dst: ix });
    w.a.if_null(d, "g_lp");
    w.a.op(Opcode::SafeCast { dst: goal, src: d });
    w.a.if_null(goal, "g_lp");
    w.a.jmp(
        Opcode::JTrue {
            cond: first,
            offset: 0,
        },
        "g_first",
    );
    w.lit(code, ",");
    w.a.label("g_first");
    w.a.op(Opcode::Bool {
        dst: first,
        value: ValBool(false),
    });
    w.lit(code, "{\"id\":");
    w.a.fld(s, goal, fh.goal_id);
    w.str_q(s);
    w.kv(code, "succeed", goal, fh.goal_succeed, b);
    w.kv(code, "failed", goal, fh.goal_failed, b);
    w.kv(code, "hidden", goal, fh.goal_hidden, b);
    w.lit(code, "}");
    w.a.go("g_lp");
    w.a.label("goals_end");
    w.lit(code, "],\"goalsCompletion\":");
    w.a.fld(gcomp, fief, fh.fief_goals_comp.0);
    w.obj_q(gcomp);
    w.lit(code, ",\"relations\":");
    w.a.fld(rel, fief, fh.fief_relations.0);
    w.obj_q(rel);

    // districts & 3D slots (MUST run before any getTipContent())
    w.lit(code, ",\"districts\":[");
    w.a.if_null(city, "dists_end");
    w.a.call(dlist, fh.city_get_districts, &[city]);
    w.a.if_null(dlist, "dists_end");
    w.a.fld(dn, dlist, c.arr_len);
    w.a.fld(draw, dlist, c.arr_arr.0);
    w.a.int(dix, k0);
    w.a.op(Opcode::Bool {
        dst: first,
        value: ValBool(true),
    });
    w.a.loop_head("d_lp");
    w.a.jmp(
        Opcode::JSGte {
            a: dix,
            b: dn,
            offset: 0,
        },
        "dists_end",
    );
    w.a.op(Opcode::GetArray {
        dst: d,
        array: draw,
        index: dix,
    });
    w.a.op(Opcode::Incr { dst: dix });
    w.a.if_null(d, "d_lp");
    w.a.op(Opcode::SafeCast { dst: dist, src: d });
    w.a.if_null(dist, "d_lp");
    w.a.jmp(
        Opcode::JTrue {
            cond: first,
            offset: 0,
        },
        "d_first",
    );
    w.lit(code, ",");
    w.a.label("d_first");
    w.a.op(Opcode::Bool {
        dst: first,
        value: ValBool(false),
    });
    w.lit(code, "{\"id\":");
    w.a.fld(s, dist, c.pelem_id);
    w.str_q(s);
    // raw district.slots length BEFORE district.get_slots()
    w.a.int(i, km1);
    w.a.fld(list, dist, fh.district_slots);
    w.a.if_null(list, "raw_s_done");
    w.a.fld(i, list, c.arr_len);
    w.a.label("raw_s_done");
    w.lit(code, ",\"rawSlotsLen\":");
    w.val(i);

    w.a.call(slist, fh.district_get_slots, &[dist]);
    w.a.int(i, km1);
    w.a.if_null(slist, "slen_done");
    w.a.fld(i, slist, c.arr_len);
    w.a.label("slen_done");
    w.lit(code, ",\"slotsLen\":");
    w.val(i);

    w.a.int(i, km1);
    w.a.call(pd, fh.district_main_place.0, &[dist]);
    w.a.if_null(pd, "mptax_done");
    w.a.fld(i, pd, fh.pd_taxes);
    w.a.label("mptax_done");
    w.lit(code, ",\"mainPlaceTaxes\":");
    w.val(i);

    w.lit(code, ",\"slots\":[");
    w.a.if_null(slist, "slots_end");
    w.a.fld(sn, slist, c.arr_len);
    w.a.fld(sraw, slist, c.arr_arr.0);
    w.a.int(six, k0);
    w.a.op(Opcode::Bool {
        dst: first_s,
        value: ValBool(true),
    });
    w.a.loop_head("s_lp");
    w.a.jmp(
        Opcode::JSGte {
            a: six,
            b: sn,
            offset: 0,
        },
        "slots_end",
    );
    w.a.op(Opcode::GetArray {
        dst: d,
        array: sraw,
        index: six,
    });
    w.a.op(Opcode::Incr { dst: six });
    w.a.if_null(d, "s_lp");
    w.a.op(Opcode::SafeCast { dst: slot, src: d });
    w.a.if_null(slot, "s_lp");
    w.a.jmp(
        Opcode::JTrue {
            cond: first_s,
            offset: 0,
        },
        "s_first",
    );
    w.lit(code, ",");
    w.a.label("s_first");
    w.a.op(Opcode::Bool {
        dst: first_s,
        value: ValBool(false),
    });
    w.lit(code, "{\"id\":");
    w.a.fld(s, slot, c.pelem_id);
    w.str_q(s);

    w.a.fld(pl, slot, fh.slot_place);
    w.a.gg(s, s_empty);
    w.a.if_null(pl, "spid_done");
    w.a.fld(s, pl, c.place.id);
    w.a.if_set(s, "spid_done");
    w.a.gg(s, s_empty);
    w.a.label("spid_done");
    w.lit(code, ",\"fiefPlaceId\":");
    w.str_q(s);

    // hasPlaceData & taxes via fief.getData(null, slot.fiefPlace, &false)
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    w.a.int(i, km1);
    w.a.if_null(pl, "spd_done");
    w.a.op(Opcode::Null { dst: u_null });
    w.a.op(Opcode::Ref { dst: ref_b, src: b });
    w.a.call(d, fh.fief_get_data, &[fief, u_null, pl, ref_b]);
    w.a.if_null(d, "spd_done");
    w.a.op(Opcode::SafeCast { dst: pd, src: d });
    w.a.if_null(pd, "spd_done");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    w.a.fld(i, pd, fh.pd_taxes);
    w.a.label("spd_done");
    w.lit(code, ",\"hasPlaceData\":");
    w.val(b);
    w.lit(code, ",\"taxes\":");
    w.val(i);

    // hasSlotObj & slotObjChildren
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    w.a.int(i, km1);
    w.a.fld(o3, slot, fh.slot_obj);
    w.a.if_null(o3, "sobj_done");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    w.a.fld(list, o3, fh.obj3d_children);
    w.a.if_null(list, "sobj_done");
    w.a.fld(i, list, c.arr_len);
    w.a.label("sobj_done");
    w.lit(code, ",\"hasSlotObj\":");
    w.val(b);
    w.lit(code, ",\"slotObjChildren\":");
    w.val(i);

    // hasPlaceObj
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    w.a.if_null(pl, "pobj_done");
    w.a.fld(o3, pl, fh.place_obj);
    w.a.if_null(o3, "pobj_done");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    w.a.label("pobj_done");
    w.lit(code, ",\"hasPlaceObj\":");
    w.val(b);

    // canBuild(slot, null)
    w.a.op(Opcode::Null { dst: cb_null });
    w.a.call(b, fh.fief_can_build.0, &[fief, slot, cb_null]);
    w.lit(code, ",\"canBuild\":");
    w.val(b);

    // alwaysVisible (slot.inf.props.fief.alwaysVisible)
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    w.a.fld(sinf, slot, fh.slot_inf.0);
    w.a.if_null(sinf, "av_done");
    w.a.fld(sprops, sinf, fh.inf_props.0);
    w.a.if_null(sprops, "av_done");
    w.a.fld(sfief, sprops, fh.props_fief.0);
    w.a.if_null(sfief, "av_done");
    w.a.fld(sav, sfief, fh.fief_always_vis.0);
    w.a.if_null(sav, "av_done");
    w.a.op(Opcode::SafeCast { dst: b, src: sav });
    w.a.label("av_done");
    w.lit(code, ",\"alwaysVisible\":");
    w.val(b);
    w.lit(code, "}");
    w.a.go("s_lp");
    w.a.label("slots_end");
    w.lit(code, "]}");
    w.a.go("d_lp");
    w.a.label("dists_end");
    w.lit(code, "]");

    // Top-bar tooltips (FiefCityWorld)
    w.lit(code, ",\"counters\":[");
    w.a.op(Opcode::Null { dst: fcw });
    w.a.if_null(gm, "fcw_find");
    w.a.gg(mcls, fh.mode_cls.0);
    w.a.call(b, c.base_check, &[mcls, gm]);
    w.a.if_false(b, "fcw_find");
    w.a.op(Opcode::UnsafeCast { dst: fm, src: gm });
    w.a.fld(fcw, fm, fh.mode_window.0);
    w.a.if_set(fcw, "fcw_got");
    w.a.label("fcw_find");
    w.a.op(Opcode::Type {
        dst: ty,
        ty: fh.mode_window.1,
    });
    w.a.call(win, find, &[ty]);
    w.a.if_null(win, "cnt_end");
    w.a.op(Opcode::SafeCast { dst: fcw, src: win });
    w.a.if_null(fcw, "cnt_end");
    w.a.label("fcw_got");
    w.a.fld(wrt, fcw, c.win_root.0);
    w.a.if_null(wrt, "fcw_self");
    w.a.op(Opcode::Mov {
        dst: root_obj,
        src: wrt,
    });
    w.a.go("fcw_walk");
    w.a.label("fcw_self");
    w.a.op(Opcode::Mov {
        dst: root_obj,
        src: fcw,
    });
    w.a.label("fcw_walk");
    w.a.op(Opcode::Type {
        dst: ty,
        ty: c.dyn_t,
    });
    w.a.int(kk, k0);
    w.a.call(raw, fh.alloc_array, &[ty, kk]);
    w.a.call(list, fh.arr_alloc, &[raw]);
    w.a.gg(fcd_c, fh.fcd_cls.0);
    w.a.call(void, collect, &[root_obj, fcd_c, list]);
    w.a.fld(n, list, c.arr_len);
    w.a.fld(raw, list, c.arr_arr.0);
    w.a.int(ix, k0);
    w.a.op(Opcode::Bool {
        dst: first,
        value: ValBool(true),
    });
    w.a.loop_head("c_lp");
    w.a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "cnt_end",
    );
    w.a.op(Opcode::GetArray {
        dst: d,
        array: raw,
        index: ix,
    });
    w.a.op(Opcode::Incr { dst: ix });
    w.a.if_null(d, "c_lp");
    w.a.op(Opcode::SafeCast { dst: cd, src: d });
    w.a.if_null(cd, "c_lp");
    w.a.fld(b, cd, fh.fcd_from_log);
    w.a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "c_lp");
    w.a.jmp(
        Opcode::JTrue {
            cond: first,
            offset: 0,
        },
        "c_first",
    );
    w.lit(code, ",");
    w.a.label("c_first");
    w.a.op(Opcode::Bool {
        dst: first,
        value: ValBool(false),
    });
    w.lit(code, "{\"cid\":");
    w.a.fld(s, cd, fh.fcd_cid);
    w.str_q(s);
    w.kv(code, "value", cd, fh.fcd_value, i);
    w.kv(code, "needs", cd, fh.fcd_needs, i);
    w.lit(code, ",\"valueText\":");
    w.a.call(s, fh.fcd_val_text, &[cd]);
    w.str_q(s);

    // tip: invoke getTipContent() -> collect h2d.Text in order -> join with " | "
    w.a.gg(tip_str, s_empty);
    w.a.fld(tip_fn, cd, fh.fcd_tip_fn.0);
    w.a.if_null(tip_fn, "tip_done");
    w.a.op(Opcode::CallClosure {
        dst: tip_obj,
        fun: tip_fn,
        args: vec![],
    });
    w.a.if_null(tip_obj, "tip_done");
    w.a.op(Opcode::Type {
        dst: ty,
        ty: c.dyn_t,
    });
    w.a.int(kk, k0);
    w.a.call(traw, fh.alloc_array, &[ty, kk]);
    w.a.call(tlist, fh.arr_alloc, &[traw]);
    w.a.gg(txt_c, fh.text_cls.0);
    w.a.call(void, collect, &[tip_obj, txt_c, tlist]);
    w.a.fld(tn, tlist, c.arr_len);
    w.a.fld(traw, tlist, c.arr_arr.0);
    w.a.int(tix, k0);
    w.a.op(Opcode::Bool {
        dst: first_t,
        value: ValBool(true),
    });
    w.a.loop_head("t_lp");
    w.a.jmp(
        Opcode::JSGte {
            a: tix,
            b: tn,
            offset: 0,
        },
        "tip_done",
    );
    w.a.op(Opcode::GetArray {
        dst: d,
        array: traw,
        index: tix,
    });
    w.a.op(Opcode::Incr { dst: tix });
    w.a.if_null(d, "t_lp");
    w.a.op(Opcode::SafeCast { dst: tx, src: d });
    w.a.if_null(tx, "t_lp");
    w.a.fld(s, tx, fh.text_field);
    w.a.if_null(s, "t_lp");
    w.a.fld(i, s, c.str_len);
    w.a.int(kk, k0);
    w.a.jmp(
        Opcode::JSLte {
            a: i,
            b: kk,
            offset: 0,
        },
        "t_lp",
    );
    w.a.jmp(
        Opcode::JTrue {
            cond: first_t,
            offset: 0,
        },
        "t_first",
    );
    w.a.gg(s2, s_sep);
    w.a.call(tip_str, c.add, &[tip_str, s2]);
    w.a.label("t_first");
    w.a.op(Opcode::Bool {
        dst: first_t,
        value: ValBool(false),
    });
    w.a.call(tip_str, c.add, &[tip_str, s]);
    w.a.go("t_lp");
    w.a.label("tip_done");
    w.lit(code, ",\"tip\":");
    w.str_q(tip_str);
    w.lit(code, "}");
    w.a.go("c_lp");
    w.a.label("cnt_end");
    w.lit(code, "]}");

    let mut a = w.a;
    a.label("write");
    a.gg(s, s_fief_json);
    a.call(path, c.add, &[dir, s]);
    a.call(void, c.save_content, &[path, j]);
    a.op(Opcode::Ret { ret: void });
    push_fn(
        code,
        vec![c.str_t, c.str_t],
        c.void_t,
        r.0,
        a.finish(),
        c.dbg,
    )
}

fn build(
    code: &mut Bytecode,
    c: &Ctx,
    find: RefFun,
    find_top: RefFun,
    fief_find: RefFun,
    fief_dump: RefFun,
    pay: RefFun,
) -> Result<RefFun> {
    let st_g = add_global(code, c.i32_t);
    let tick_g = add_global(code, c.i32_t);
    let dir_g = add_global(code, c.str_t);
    // PREFS.admin as it was before a console command, and whether it still
    // needs restoring (the command threw): the handler puts it back.
    let admin_g = add_global(code, c.bool_t);
    let pending_g = add_global(code, c.bool_t);
    let console_g = add_global(code, c.console.1);
    // frames left to trace the battle camera (`camtrace <n>`)
    let cam_g = add_global(code, c.i32_t);
    let cam_fn = build_cam(code, c)?;
    let serialize = static_fn(code, "haxe.$Serializer", "run")?.findex;
    let digest = static_fn(code, "haxe.crypto.$Sha1", "encode")?.findex;
    if sig(code, serialize)? != (vec![c.dyn_t], c.str_t)
        || sig(code, digest)? != (vec![c.str_t], c.str_t)
    {
        bail!("unexpected list digest signatures");
    }
    // `play`'s activity callback: nothing to do
    let play_cb = {
        let mut r = Regs(vec![c.dyn_t]);
        let v = r.r(c.void_t);
        let mut a = Asm::new();
        a.op(Opcode::Ret { ret: v });
        push_fn(code, vec![c.dyn_t], c.void_t, r.0, a.finish(), c.dbg)?
    };
    // `equip`'s netEquipSlot result (UnitInfo's equip-slot drop does the same):
    // a refused equip puts the dropped item back into the own inventory
    let equip_cb = {
        let mut r = Regs(vec![c.wset.item_t, c.bool_t]);
        let (gc, g, me, inv, n, rn, v) = (
            r.r(c.game_cls_t),
            r.r(c.game_t),
            r.r(c.g.me.1),
            r.r(c.loot.1),
            r.r(c.i32_t),
            r.r(c.wset.add_item.1),
            r.r(c.void_t),
        );
        let z = int_const(code, 0);
        let mut a = Asm::new();
        a.jmp(
            Opcode::JTrue {
                cond: Reg(1),
                offset: 0,
            },
            "ret",
        );
        a.gg(gc, c.game_g);
        a.fld(g, gc, c.game_inst);
        a.if_null(g, "ret");
        a.fld(me, g, c.g.me.0);
        a.if_null(me, "ret");
        a.fld(inv, me, c.player_inv);
        a.if_null(inv, "ret");
        a.int(n, z);
        a.op(Opcode::Ref { dst: rn, src: n });
        a.call(v, c.wset.add_item.0, &[inv, Reg(0), rn]);
        a.label("ret");
        a.op(Opcode::Ret { ret: v });
        push_fn(
            code,
            vec![c.wset.item_t, c.bool_t],
            c.void_t,
            r.0,
            a.finish(),
            c.dbg,
        )?
    };
    let k = |code: &mut Bytecode, v: i32| int_const(code, v);
    let (k0, k1, k2, k3, k4, k5, k6, k7, k8, k9, k10) = (
        k(code, 0),
        k(code, 1),
        k(code, 2),
        k(code, 3),
        k(code, 4),
        k(code, 5),
        k(code, 6),
        k(code, 7),
        k(code, 8),
        k(code, 9),
        k(code, 10),
    );
    let k11 = k(code, 11);
    let s_k = super::asm::string_ref(code, "k");
    let k_start_choice = super::asm::string_ref(code, "startChoice");
    let k_save_name = super::asm::string_ref(code, "saveName");
    let k_units = super::asm::string_ref(code, "units");
    let mut gs = |v: &'static str| str_global(code, c.str_t, v);
    let s_inst = gs("WARTALES_MP_TEST_INSTANCE");
    let s_bench = gs("WARTALES_MP_BENCH");
    let s_list = gs("savelist");
    let s_digest = gs("listdigest");
    let s_fingerprint = gs("bench: ordered list digest ");
    let s_la = gs("LOCALAPPDATA");
    let s_sub = gs("\\wartales-mp\\harness\\");
    let s_on = gs("harness: WMP_TEST_SEAM instance ");
    let s_cmd = gs("cmd.txt");
    let s_ack = gs("ack.txt");
    let s_state = gs("state.json");
    let s_sp = gs(" ");
    let s_console = gs("console ");
    let s_dump = gs("dump");
    let s_host = gs("host");
    let s_continue = gs("continue");
    let s_click = gs("codeclick");
    let s_reply = gs("codereply ");
    let s_paste = gs("codepaste ");
    let s_submit = gs("codesubmit");
    let s_join = gs("join ");
    let s_newgame = gs("newgame");
    let s_start = gs("start");
    let s_leavelobby = gs("leavelobby");
    let s_loadui = gs("loadui");
    let s_loadscroll = gs("loadscroll ");
    let s_solo = gs("solo ");
    let s_save_dir = gs("save/");
    let s_slot = gs("slot");
    let s_backup = gs("backup ");
    let s_give = gs("give ");
    let s_noplayer = gs("noplayer");
    let s_camtrace = gs("camtrace ");
    let s_ud = gs("ud ");
    let s_act = gs("act ");
    let s_inspect = gs("inspect ");
    let s_leave = gs("leave");
    let s_enter = gs("enter ");
    let s_play = gs("play ");
    let s_welcome = gs("welcome");
    let s_choose = gs("choose");
    let s_snap = gs("snap ");
    let s_craft = gs("craft");
    let s_confirm = gs("confirm");
    let s_forgehit = gs("forgehit ");
    let s_upsel = gs("upsel ");
    let s_upgo = gs("upgo");
    let s_upclose = gs("upclose");
    let s_debriefclose = gs("debriefclose");
    let s_netconfirm = gs("netconfirm");
    let s_pingu = gs("pingu ");
    let s_pingcell = gs("pingcell");
    let s_ping = gs("ping ");
    let s_rpc = gs("ok rpc");
    let s_job = gs("job ");
    let s_learn = gs("learn ");
    let s_equip = gs("equip ");
    let s_tutorial = gs("tutorial");
    let s_intro = gs("intro");
    let s_lpstop = gs("lpstop");
    let s_tile = gs("tile");
    let s_sdrag = gs("sdrag");
    let s_pick = gs("pick ");
    let s_esc = gs("esc");
    let (s_esc0, s_esc2) = (gs("vanilla"), gs("hidden"));
    let s_song = gs("song");
    let s_endturn = gs("endturn");
    let s_skill = gs("skill ");
    let s_camp = gs("camp");
    let s_fadecamp = gs("fadecamp");
    let s_inv = gs("inv");
    let s_paths = gs("paths");
    let s_sheet = gs("sheet");
    let s_tree = gs("tree");
    let s_walk = gs("walk ");
    let s_skills = gs("skills ");
    let s_rest = gs("rest");
    let s_talk = gs("talk");
    let s_put = gs("put ");
    let s_take = gs("take ");
    let s_gift = gs("gift ");
    let s_pay = gs("pay ");
    let s_nochest = gs("nochest");
    let s_chest = gs("Chest");
    let s_ok_removed = gs("ok removed");
    let s_ok_none = gs("ok none");
    let s_noauth = gs("noauth");
    let s_refused = gs("refused");
    let s_png = gs(".png");
    let s_q = gs("?");
    let s_elem = gs("harness: elem ");
    let s_noelem = gs("noelem");
    let s_hostlog = gs("harness: host save ");
    let s_ok = gs("ok");
    let s_ok_sp = gs("ok ");
    let s_fiefdump = gs("fiefdump");
    let s_fiefbuild = gs("fiefbuild ");
    let s_fieftax = gs("fieftax ");
    let s_fiefprod = gs("fiefprod ");
    let s_fiefleave = gs("fiefleave");
    let s_err_nowin = gs("err:nowin");
    let s_err_nogame = gs("err:nogame");
    let s_err_args = gs("err:args");
    let s_err_nodist = gs("err:nodistrict");
    let s_err_noslot = gs("err:noslot");
    let s_err_novalid = gs("err:novalid");
    let s_err_noentry = gs("err:noentry");
    let s_err_nomain = gs("err:nomain");
    let s_dispatched = gs("dispatched");
    let s_unknown = gs("unknown");
    let s_nogame = gs("nogame");
    let s_nosave = gs("nosave");
    let s_nowindow = gs("nowindow");
    let s_ackp = gs("harness: ack ");
    let s_err = gs("harness: error ");
    let s_errack = gs(" error");
    let s_open = gs("{\"seq\":\"");

    let mut r = Regs(vec![]);
    let void = r.r(c.void_t);
    let i = r.r(c.i32_t);
    let kk = r.r(c.i32_t);
    let b = r.r(c.bool_t);
    let fl = r.r(c.f64_t);
    let fl2 = r.r(c.f64_t);
    let nbool = r.r(c.walk.1);
    let s = r.r(c.str_t);
    let s2 = r.r(c.str_t);
    let dir = r.r(c.str_t);
    let path = r.r(c.str_t);
    let text = r.r(c.str_t);
    let seq = r.r(c.str_t);
    let rest = r.r(c.str_t);
    let res = r.r(c.str_t);
    let j = r.r(c.str_t);
    let ni = r.r(c.null_i32_t);
    let d = r.r(c.dyn_t);
    let exc = r.r(c.dyn_t);
    let exc2 = r.r(c.dyn_t);
    let exc_read = r.r(c.dyn_t);
    let ty = r.r(c.type_t);
    let gcls = r.r(c.game_cls_t);
    let g = r.r(c.game_t);
    let tcls = r.r(c.title.1);
    let ts = r.r(c.title.3);
    let con = r.r(c.console.1);
    let mcls = r.r(c.main_cls_t);
    let prefs = r.r(c.prefs.1);
    let gprefs = r.r(c.game_prefs.1);
    let old = r.r(c.bool_t);
    let win = r.r(c.win_t);
    let lmode = r.r(c.load_mode_t);
    let lw = r.r(c.load_t);
    let menu = r.r(c.title_continue.0);
    let clipboard = add_global(code, c.str_t);
    let box_t = obj_type(code, "ui.comp.LobbyCodeBox")?;
    let active_box = add_global(code, box_t);
    let code_box = r.r(box_t);
    let (container, container_t) = field(code, box_t, "codeContainer")?;
    let (box_click, click_t) = field(code, container_t, "onClick")?;
    let element = r.r(container_t);
    let callback = r.r(click_t);
    let message = static_fn(code, "ui.win.$TitleScreen", "message")?.findex;
    let after = r.r(sig(code, message)?.0[1]);
    let input_t = obj_type(code, "ui.win.InputText")?;
    let (input, text_t) = field(code, input_t, "input")?;
    let content = typed(code, text_t, "text", c.str_t)?;
    let input_win = r.r(input_t);
    let text_input = r.r(text_t);
    let open_input = method(code, c.title.3, "joinWithCode2")?.findex;
    let submit = method(code, input_t, "onResult")?.findex;
    let paste = method(code, text_t, "inputText")?.findex;
    let get_clip = static_fn(code, "hxd.$System", "getClipboardText")?.findex;
    let put_clip = static_fn(code, "hxd.$System", "setClipboardText")?.findex;
    let cur = r.r(c.load_current.1);
    let hdr = r.r(c.save_header.1);
    let multi = r.r(c.header_multi.1);
    let lmg = r.r(c.lmg_t);
    let usr = r.r(c.user_t);
    let pause = r.r(c.pause_t);
    let elem = r.r(c.elem_t);
    let click = r.r(c.on_click.1);
    let mode = r.r(c.g.mode.1);
    let host = r.r(c.g.host.1);
    let me = r.r(c.g.me.1);
    let oth = r.r(c.g.me.1);
    let (pl, pl2, plref, reg) = (
        r.r(c.place.t),
        r.r(c.place.t),
        r.r(c.place.ref_bool_t),
        r.r(c.place.region_t),
    );
    let (pnb, pcb1, pcb2) = (
        r.r(c.place.null_bool_t),
        r.r(c.place.enter_cb.0),
        r.r(c.place.enter_cb.1),
    );
    let cnt = r.r(c.i32_t);
    let rf = r.r(c.ref_i32_t);
    let lcls = r.r(c.lobby.1);
    let lob = r.r(c.lobby.3);
    let lst = r.r(c.lobby_state.1);
    let proxy = r.r(c.lobby_players.1);
    let parr = r.r(c.proxy_array.1);
    let battle = r.r(c.battle_t);
    let fade_nulls: Vec<Reg> = c.fade_in.1[1..].iter().map(|&t| r.r(t)).collect();
    let bu = r.r(c.bunit_t);
    let skill = r.r(c.skill_t);
    let unit = r.r(c.unit_t);
    let owner = r.r(c.unit_owner.1);
    let gst = r.r(c.state_t);
    let lvp = r.r(c.arr_t);
    let lvs = r.r(c.upg.stack_t);
    let lvk = r.r(c.upg.stack_k.1);
    let lvq = r.r(c.upg.to_quality.1);
    let list = r.r(c.arr_t);
    let arr = r.r(c.arr_arr.1);
    let n = r.r(c.i32_t);
    let ix = r.r(c.i32_t);
    let jrep = r.r(c.json_rep_t);
    let gui = r.r(c.game_ui.1);
    let ginv = r.r(c.game_inv.1);
    let chest = r.r(c.chest_inv.1);
    let icr = r.r(c.inv_content.1);
    let ob = r.r(c.obj_t);
    let (wn, wrt, sc) = (r.r(c.win_t), r.r(c.win_root.1), r.r(c.get_scene.1));
    let va = r.r(c.flow_va.1);
    let dwin = r.r(c.debrief_win_t);
    let dbr = r.r(c.debrief.1);
    let inv = r.r(c.loot.1);
    let glinv = r.r(c.global_inv.1);
    let bst = r.r(c.battle_state.1);
    let cam = r.r(c.state_camera.1);
    let drg = r.r(c.battle_drag.1);
    let (sbar, sbpage, sbarr, sbicon, sbj, sbm) = (
        r.r(c.battle_sbar.1),
        r.r(c.arr_t),
        r.r(c.arr_arr.1),
        r.r(c.icon_t),
        r.r(c.i32_t),
        r.r(c.i32_t),
    );
    let hbar = r.r(c.ui_bar.1);
    let gwui = r.r(c.global_ui.1);
    let invp = r.r(c.inv_panel.1);
    let uinv = r.r(c.uinv_t);
    let pk = r.r(c.pick.1);
    let hk = r.r(c.pick_k.1);
    let uw = r.r(c.unit_weapon.1);
    let pv = r.r(c.pv_t);
    let pe = r.r(c.pelem_t);
    let (ins, npc, icb, lk) = (
        r.r(c.bool_t),
        r.r(c.npc_t),
        r.r(c.npc_inspect.1),
        r.r(c.bp_locked.1),
    );
    let (ncls, isn) = (r.r(c.npc_cls.1), r.r(c.bool_t));
    let lcb = r.r(c.leave_state.1);
    let eid = r.r(c.str_t);
    let aid = r.r(c.str_t);
    let ctrl = r.r(c.g_ctrl.1);
    let conds = r.r(c.conds_t);
    let cb = r.r(c.cb_t);
    let dobj = r.r(c.dynobj_t);
    let ng_sc = r.r(c.random_opts.1);
    let ng_grp = r.r(c.start_group_t);
    let ng_opts = r.r(c.title_start.1);
    let ng_rb = r.r(c.title_start.2);
    let cu = r.r(c.cu.t);
    let uinf = r.r(c.cu.uinf_t);
    let uinfo = r.r(c.tree.0);
    let tflow = r.r(c.tree.2 .1);
    let hobj = r.r(c.skill_content.1 .1);
    let list2 = r.r(c.arr_t);
    let crw = r.r(c.craft.t);
    let rec = r.r(c.craft.rec_t);
    let cfw = r.r(c.craft.confirm_t);
    let ccw = r.r(c.craft.cc_t);
    let faw = r.r(c.craft.fa_t);
    let (upw, upl, upel, uprc, upho, upd) = (
        r.r(c.upg.t),
        r.r(c.upg.left.1),
        r.r(c.elem_t),
        r.r(c.upg.on_right.1),
        r.r(c.upg.host.1),
        r.r(c.dyn_t),
    );
    let (pbs, pun, pob, pwo, pev, pfz) = (
        r.r(c.battle_state.1),
        r.r(c.bunit_t),
        r.r(c.upg.ent_obj.1),
        r.r(c.upg.world.1),
        r.r(c.upg.gev.1),
        r.r(c.f64_t),
    );
    let sho = r.r(c.craft.obj3d_t);
    let jb = r.r(c.ujob.job.1);
    let jb2 = r.r(c.ujob.trait_t);
    let bref = r.r(c.ujob.ref_bool_t);
    let nb = r.r(c.ujob.null_bool_t);
    let unit2 = r.r(c.unit_t);
    let jcb = r.r(c.ujob.cb_t);
    let tw = r.r(c.tutorial.0);
    let intro = r.r(c.intro.0);
    let lpw = r.r(c.lpstop.0);
    let (npw, sl, sl_e, o3) = (
        r.r(c.np.t),
        r.r(c.np.slot_t),
        r.r(c.np.slot_t),
        r.r(c.np.o3_t),
    );
    let (sdel, scls, pcl) = (
        r.r(c.sdrag.el_t),
        r.r(c.sdrag.slot_cls.1),
        r.r(c.sdrag.on_push.1),
    );
    let sslot = r.r(c.sdrag.slot_t);
    let (pdlg, pch, pbc, pbt, pid, pkn) = (
        r.r(c.dpick.dlg_t),
        r.r(c.dpick.choices.1),
        r.r(c.dpick.btn_cls.1),
        r.r(c.dpick.btn_t),
        r.r(c.str_t),
        r.r(c.i32_t),
    );
    let (aum, pvc, pvv) = (r.r(c.pv_units.1), r.r(c.pv_cls.1), r.r(c.pv_t));
    // the slot `sdrag` pushed, for the dump
    code.globals.push(c.sdrag.el_t);
    let g_sd = RefGlobal(code.globals.len() - 1);
    let wt = &c.watch;
    let (ww0, ww1, wact, wroot, wint, wcs, wk, wz) = (
        r.r(wt.wins[0].0),
        r.r(wt.wins[1].0),
        r.r(wt.act_t),
        r.r(wt.root.1),
        r.r(wt.inter.1),
        r.r(wt.a_cam.1),
        r.r(c.i32_t),
        r.r(c.i32_t),
    );
    let wai = r.r(wt.a_int.1);
    let sgw = r.r(c.song.0);
    let sp = r.r(c.state_player.1);
    let (msrc, mdst, sop) = (r.r(c.loot.1), r.r(c.loot.1), r.r(c.slot_op_t));
    let (cnf, pnd) = (r.r(c.get_confession.1), r.r(c.get_pending.1));
    let (simu, rhud, pbar, rcb) = (
        r.r(c.get_simu.1),
        r.r(c.region_hud.1),
        r.r(c.hud_tired.1),
        r.r(c.set_rest.1),
    );
    let wprev = r.r(c.wset.item_t);
    let wslots_extra = c.wset.slots.1.map(|(t1, t2)| (r.r(t1), r.r(t2)));
    let (wslot, wget, witem, wnb, wl2, wl3) = (
        r.r(c.wset.slot_t),
        r.r(c.wset.get.1),
        r.r(c.wset.item_t),
        r.r(c.wset.null_bool_t),
        r.r(c.wset.weapon2.1),
        r.r(c.wset.left.1),
    );
    let (wcont, wcad) = (r.r(c.wset.content.1), r.r(c.wset.content_arr.1));
    let scb = r.r(c.set_skill.1);
    let ecb = r.r(c.wset.net_equip.1);
    let (tstore, tref) = (r.r(c.trigger.storage_t), r.r(c.trigger.ref_bool_t));
    let stf = r.r(c.shield.tf.1);
    let (sscene, sctx) = (r.r(c.shield.get_scene.1), r.r(c.shield.scene_ctx.1));
    let (shud, sbars, sctr, sval, sgv, sst) = (
        r.r(c.shield.hud.1),
        r.r(c.shield.bars.1),
        r.r(c.shield.guard.1),
        r.r(c.shield.value.1),
        r.r(c.shield.get_guard.1),
        r.r(c.shield.stats.1),
    );
    let (ffief, fcity, fdist, fslot, fpd, ftcb, fpcb) = (
        r.r(c.fief.get_fief.1),
        r.r(c.fief.fief_city.1),
        r.r(c.fief.district_t),
        r.r(c.fief.slot_t),
        r.r(c.fief.district_main_place.1),
        r.r(c.fief.pd_set_taxes.1),
        r.r(c.fief.pd_select_prod.1),
    );
    let (fv_ent, fv_inf, fm_cls, fm_mode, f_win) = (
        r.r(c.fief.valid_t),
        r.r(c.fief.valid_inf.1),
        r.r(c.fief.mode_cls.1),
        r.r(c.fief.mode_t),
        r.r(c.fief.mode_window.1),
    );
    let (nc_camp, nc_tool, nc_rb) = (
        r.r(c.nochest.get_camp.1),
        r.r(c.nochest.get_tool.1),
        r.r(c.nochest.ref_bool_t),
    );
    let nochest_g = c.nochest.mp_camp_chest.map(|_| add_global(code, c.bool_t));

    let mut a = Asm::new();
    // --- state machine, outside the trap
    a.gg(i, st_g);
    a.int(kk, k2);
    a.jmp(
        Opcode::JEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "on",
    );
    a.int(kk, k1);
    a.jmp(
        Opcode::JEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::SetGlobal {
        global: st_g,
        src: kk,
    });
    a.gg(s, s_inst);
    a.call(seq, c.get_env, &[s]);
    a.if_set(seq, "instance");
    a.gg(s, s_bench);
    a.call(seq, c.get_env, &[s]);
    a.if_null(seq, "ret");
    a.label("instance");
    a.gg(s, s_la);
    a.call(dir, c.get_env, &[s]);
    a.if_null(dir, "ret");
    a.gg(s, s_sub);
    a.call(dir, c.add, &[dir, s]);
    a.op(Opcode::SetGlobal {
        global: dir_g,
        src: dir,
    });
    a.int(kk, k2);
    a.op(Opcode::SetGlobal {
        global: st_g,
        src: kk,
    });
    a.gg(s, s_on);
    a.call(s, c.add, &[s, seq]);
    a.gg(s2, s_sp);
    a.call(s, c.add, &[s, s2]);
    a.call(s, c.add, &[s, dir]);
    a.op(Opcode::Mov { dst: d, src: s });
    a.call(void, c.println, &[d]);
    // Only the multi-instance harness needs windowed mode.
    a.gg(s, s_inst);
    a.call(s2, c.get_env, &[s]);
    a.if_null(s2, "on");
    a.gg(gcls, c.game_g);
    a.fld(gprefs, gcls, c.game_prefs.0);
    a.if_null(gprefs, "on");
    a.int(kk, k0);
    a.setf(gprefs, c.display_mode, kk);
    a.call(void, c.apply_display, &[]);
    // silent: Game.PREFS.globalVol, as the audio options set it
    a.op(Opcode::ToSFloat { dst: fl, src: kk });
    a.setf(gprefs, c.mute.0, fl);
    a.call(void, c.mute.1, &[]);
    a.label("on");
    // `camtrace <n>`: one shim.log line per frame for n frames, the battle
    // camera as Std.string (x, y, targetX/Y, followSpeed, targetFollowSpeed,
    // ...) and dragMode, under its own trap.
    a.gg(i, cam_g);
    a.int(kk, k0);
    a.jmp(
        Opcode::JSLte {
            a: i,
            b: kk,
            offset: 0,
        },
        "cam_end",
    );
    a.op(Opcode::Decr { dst: i });
    a.op(Opcode::SetGlobal {
        global: cam_g,
        src: i,
    });
    a.call(void, cam_fn, &[]);
    a.label("cam_end");
    a.gg(i, tick_g);
    a.op(Opcode::Incr { dst: i });
    a.op(Opcode::SetGlobal {
        global: tick_g,
        src: i,
    });
    a.int(kk, k6);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ret",
    );
    a.int(kk, k0);
    a.op(Opcode::SetGlobal {
        global: tick_g,
        src: kk,
    });
    a.op(Opcode::Null { dst: seq });
    a.op(Opcode::Null { dst: ni });

    a.gg(dir, dir_g);
    a.gg(s, s_cmd);
    a.call(path, c.add, &[dir, s]);
    a.call(b, c.exists, &[path]);
    a.if_false(b, "ret");
    // Transient cmd.txt read race (atomic rename / AV scan): retry 6 frames later.
    a.jmp(
        Opcode::Trap {
            exc: exc_read,
            offset: 0,
        },
        "read_catch",
    );
    a.call(text, c.get_content, &[path]);
    a.op(Opcode::EndTrap { exc: exc_read });
    a.go("got_cmd");
    a.label("read_catch");
    a.op(Opcode::Ret { ret: void });
    a.label("got_cmd");

    // --- the command, inside a trap
    a.jmp(Opcode::Trap { exc, offset: 0 }, "catch");
    a.call(void, c.delete_file, &[path]);
    a.gg(s, s_sp);
    a.call(i, c.index_of, &[text, s, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "end",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(seq, c.substr, &[text, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(rest, c.substr, &[text, i, ni]);
    a.gg(res, s_unknown);
    // `rest` starts with the verb, else on to `next`; `arg` = rest.substr(len).
    let verb = |a: &mut Asm, v: RefGlobal, next: &'static str, arg: Option<RefInt>| {
        a.gg(s, v);
        a.call(i, c.index_of, &[rest, s, ni]);
        a.int(kk, k0);
        a.jmp(
            Opcode::JNotEq {
                a: i,
                b: kk,
                offset: 0,
            },
            next,
        );
        if let Some(len) = arg {
            a.int(kk, len);
            a.call(s, c.substr, &[rest, kk, ni]);
        }
    };
    // verb: console <line>
    verb(&mut a, s_console, "not_console", Some(k8));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "con_title");
    a.fld(con, g, c.console.0);
    a.go("con_run");
    a.label("con_title");
    a.gg(tcls, c.title.0);
    a.fld(ts, tcls, c.title.2);
    a.if_null(ts, "ack");
    a.fld(con, ts, c.console.0);
    a.label("con_run");
    a.if_null(con, "ack");
    a.gg(mcls, c.main_g);
    a.fld(prefs, mcls, c.prefs.0);
    a.op(Opcode::NullCheck { reg: prefs });
    a.fld(old, prefs, c.admin);
    a.op(Opcode::SetGlobal {
        global: admin_g,
        src: old,
    });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::SetGlobal {
        global: pending_g,
        src: b,
    });
    a.op(Opcode::SetGlobal {
        global: console_g,
        src: con,
    });
    a.setf(prefs, c.admin, b);
    a.call(void, c.reset_commands, &[con]);
    a.call(void, c.run_command, &[con, s]);
    a.setf(prefs, c.admin, old);
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::SetGlobal {
        global: pending_g,
        src: b,
    });
    a.call(void, c.reset_commands, &[con]);
    // The console reports a bad command on its own screen, not to us.
    a.gg(res, s_dispatched);
    a.go("ack");
    a.label("not_console");

    verb(&mut a, s_list, "not_savelist", None);
    a.gg(lmode, c.load_solo_mode);
    a.call(list, c.load_games, &[lmode]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_savelist");

    // Keep serialization and hashing outside the timed savelist interval.
    verb(&mut a, s_digest, "not_digest", None);
    a.gg(lmode, c.load_solo_mode);
    a.call(list, c.load_games, &[lmode]);
    a.op(Opcode::Mov { dst: d, src: list });
    a.call(s, serialize, &[d]);
    a.call(s, digest, &[s]);
    a.gg(s2, s_fingerprint);
    a.call(s, c.add, &[s2, s]);
    a.op(Opcode::Mov { dst: d, src: s });
    a.call(void, c.println, &[d]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_digest");

    // Exact file, normal save filters and vanilla validation. Never convert a
    // solo campaign or dispatch a multiplayer save to the lobby.
    verb(&mut a, s_solo, "not_solo", Some(k5));
    a.gg(res, s_nosave);
    a.gg(s2, s_save_dir);
    a.call(aid, c.add, &[s2, s]);
    a.gg(lmode, c.load_solo_mode);
    a.call(list, c.load_games, &[lmode]);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("solo_find");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.op(Opcode::ToVirtual { dst: cur, src: d });
    a.if_null(cur, "solo_find");
    a.fld(s, cur, c.save_file);
    a.if_null(s, "solo_find");
    a.fld(i, s, c.str_len);
    a.fld(kk, aid, c.str_len);
    a.jmp(
        Opcode::JNotEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "solo_find",
    );
    a.call(i, c.index_of, &[s, aid, ni]);
    a.int(kk, k0);
    a.jmp(
        Opcode::JNotEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "solo_find",
    );
    a.fld(hdr, cur, c.save_header.0);
    a.if_null(hdr, "ack");
    a.fld(multi, hdr, c.header_multi.0);
    a.if_set(multi, "ack");
    a.op(Opcode::New { dst: lw });
    a.call(void, c.load_ctor, &[lw, lmode]);
    a.setf(lw, c.load_current.0, cur);
    a.call(void, c.load_game, &[lw]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_solo");

    let reject_bench = |a: &mut Asm| {
        a.gg(s2, s_bench);
        a.call(aid, c.get_env, &[s2]);
        a.if_set(aid, "ack");
    };
    // verb: host  (title: lobby from the newest save; game: in-game reload)
    verb(&mut a, s_host, "not_host", None);
    reject_bench(&mut a);
    a.gg(res, s_nosave);
    a.gg(lmode, c.load_solo_mode);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "host_list");
    // Multiplayer mode reads hostID from a network host absent in a solo game.
    a.call(b, c.g.get_is_multi, &[g]);
    a.if_false(b, "host_list");
    a.gg(lmode, c.load_multi_mode);
    a.label("host_list");
    // PREFS.admin forced around the listing: a non-admin loadGames drops every
    // save whose header has cheatAllow, i.e. each fixture saved after a console
    // cheat. Restored after (the handler restores it when the call throws).
    a.gg(mcls, c.main_g);
    a.fld(prefs, mcls, c.prefs.0);
    a.op(Opcode::NullCheck { reg: prefs });
    a.fld(old, prefs, c.admin);
    a.op(Opcode::SetGlobal {
        global: admin_g,
        src: old,
    });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::SetGlobal {
        global: pending_g,
        src: b,
    });
    a.setf(prefs, c.admin, b);
    a.call(list, c.load_games, &[lmode]);
    a.setf(prefs, c.admin, old);
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::SetGlobal {
        global: pending_g,
        src: b,
    });
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: n,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    // `host <name>`: the first listed save whose file contains <name>
    // (the list is newest first; autosaves lead it), else the first one.
    a.int(kk, k5);
    a.call(s, c.substr, &[rest, kk, ni]);
    a.fld(i, s, c.str_len);
    a.int(kk, k0);
    a.jmp(
        Opcode::JEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "host_pick",
    );
    a.loop_head("host_find");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.op(Opcode::ToVirtual { dst: cur, src: d });
    a.if_null(cur, "host_find");
    a.fld(s2, cur, c.save_file);
    a.if_null(s2, "host_find");
    a.call(i, c.index_of, &[s2, s, ni]);
    a.int(kk, k0);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "host_find",
    );
    a.op(Opcode::Decr { dst: ix });
    a.label("host_pick");
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::ToVirtual { dst: cur, src: d });
    a.fld(s2, cur, c.save_file);
    a.gg(s, s_hostlog);
    a.call(s, c.add, &[s, s2]);
    a.op(Opcode::Mov { dst: d, src: s });
    a.call(void, c.println, &[d]);
    a.op(Opcode::New { dst: lw });
    a.call(void, c.load_ctor, &[lw, lmode]);
    a.setf(lw, c.load_current.0, cur);
    a.gg(res, s_ok);
    // The save is the harness host's own: its playerId (whom
    // LoadMultiGame.isHostIn looks for among the lobby members) is our id.
    a.fld(hdr, cur, c.save_header.0);
    a.if_null(hdr, "host_load");
    a.call(usr, c.get_user_fn, &[]);
    a.if_null(usr, "host_load");
    a.fld(s, usr, c.user_id);
    a.setf(hdr, c.save_player, s);
    a.if_set(g, "host_load");
    a.fld(multi, hdr, c.header_multi.0);
    a.if_set(multi, "host_load");
    a.call(void, c.convert_game, &[lw]);
    a.go("ack");
    a.label("host_load");
    a.call(void, c.load_game, &[lw]);
    a.go("ack");
    a.label("not_host");

    // verb: continue  (title screen: the Continue button)
    verb(&mut a, s_continue, "not_continue", None);
    reject_bench(&mut a);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.title_continue.0,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast {
        dst: menu,
        src: win,
    });
    a.call(void, c.title_continue.1, &[menu]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_continue");

    // Exercise the installed click, including the native copied tip.
    verb(&mut a, s_click, "not_click", None);
    a.gg(res, s_nowindow);
    a.gg(code_box, active_box);
    a.if_null(code_box, "ack");
    a.fld(element, code_box, container);
    a.fld(callback, element, box_click);
    a.if_null(callback, "ack");
    a.op(Opcode::CallClosure {
        dst: void,
        fun: callback,
        args: vec![],
    });
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_click");

    // Supply the same diagnostic text as resolveShortCode without a network failure.
    verb(&mut a, s_reply, "not_reply", Some(k10));
    a.op(Opcode::Null { dst: after });
    a.call(void, message, &[s, after]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_reply");

    let find_input = |a: &mut Asm, missing| {
        a.op(Opcode::Type {
            dst: ty,
            ty: input_t,
        });
        a.call(win, find, &[ty]);
        a.if_null(win, missing);
        a.op(Opcode::SafeCast {
            dst: input_win,
            src: win,
        });
        a.fld(text_input, input_win, input);
        a.if_null(text_input, missing);
    };
    // TextInput.handleKey's Ctrl+V path after the OS clipboard read.
    verb(&mut a, s_paste, "not_paste", Some(k10));
    reject_bench(&mut a);
    a.gg(res, s_nowindow);
    a.gg(tcls, c.title.0);
    a.fld(ts, tcls, c.title.2);
    a.if_null(ts, "ack");
    a.op(Opcode::SetGlobal {
        global: clipboard,
        src: s,
    });
    a.call(void, open_input, &[ts]);
    find_input(&mut a, "ack");
    a.call(s, get_clip, &[]);
    a.call(void, paste, &[text_input, s]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_paste");

    verb(&mut a, s_submit, "not_submit", None);
    reject_bench(&mut a);
    a.gg(res, s_nowindow);
    find_input(&mut a, "ack");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.call(void, submit, &[input_win, b]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_submit");

    // verb: join <code>  (title screen)
    verb(&mut a, s_join, "not_join", Some(k5));
    reject_bench(&mut a);
    a.call(void, c.title_join, &[s]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_join");

    // verb: newgame  (title screen: start a fresh solo game with randomOptions)
    verb(&mut a, s_newgame, "not_newgame", None);
    a.gg(res, s_nowindow);
    a.gg(tcls, c.title.0);
    a.fld(ts, tcls, c.title.2);
    a.if_null(ts, "ack");
    a.op(Opcode::Call0 {
        dst: ng_sc,
        fun: c.random_opts.0,
    });
    // Populate startGroups as CustomizeScreen.startGame does, else the troop starts empty.
    a.fld(s, ng_sc, c.sc_troop_choice);
    a.call(list, c.create_troop, &[s]);
    a.op(Opcode::New { dst: dobj });
    a.op(Opcode::DynSet {
        obj: dobj,
        field: k_units,
        src: list,
    });
    a.op(Opcode::ToVirtual {
        dst: ng_grp,
        src: dobj,
    });
    a.op(Opcode::Type {
        dst: ty,
        ty: c.start_group_t,
    });
    a.int(kk, k1);
    a.call(arr, c.fief.alloc_array, &[ty, kk]);
    a.int(kk, k0);
    a.op(Opcode::SetArray {
        array: arr,
        index: kk,
        src: ng_grp,
    });
    a.call(list, c.fief.arr_alloc, &[arr]);
    a.setf(ng_sc, c.sc_start_groups, list);
    a.op(Opcode::New { dst: dobj });
    a.op(Opcode::DynSet {
        obj: dobj,
        field: k_start_choice,
        src: ng_sc,
    });
    a.op(Opcode::Null { dst: s });
    a.op(Opcode::DynSet {
        obj: dobj,
        field: k_save_name,
        src: s,
    });
    a.op(Opcode::ToVirtual {
        dst: ng_opts,
        src: dobj,
    });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ref { dst: ng_rb, src: b });
    a.call(void, c.title_start.0, &[ts, ng_opts, ng_rb]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_newgame");

    // verb: start  (host, lobby window)
    verb(&mut a, s_start, "not_start", None);
    reject_bench(&mut a);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.lmg_t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: lmg, src: win });
    a.call(void, c.start_game, &[lmg]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_start");

    // verb: leavelobby  (open LoadMultiGame: onCancel -> leave lobby + close)
    verb(&mut a, s_leavelobby, "not_leavelobby", None);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.lmg_t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: lmg, src: win });
    a.call(void, c.lmg_cancel, &[lmg]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_leavelobby");

    // verb: loadui  (title screen: TitleScreen.loadGame -> opens LoadGame)
    verb(&mut a, s_loadui, "not_loadui", None);
    a.gg(res, s_nowindow);
    a.gg(tcls, c.title.0);
    a.fld(ts, tcls, c.title.2);
    a.if_null(ts, "ack");
    a.call(void, c.title_load, &[ts]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_loadui");

    // verb: loadscroll <y>  (open LoadGame: gamelist[0].parent.scrollPosY = y;
    // acks "ok <scrollPosY> <contentHeight> <calculatedHeight>")
    verb(&mut a, s_loadscroll, "not_loadscroll", Some(k11));
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.load_t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: lw, src: win });
    a.gg(res, s_noelem);
    a.fld(list, lw, c.load_gamelist);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.int(kk, k0);
    a.jmp(
        Opcode::JSLte {
            a: n,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.fld(arr, list, c.arr_arr.0);
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: kk,
    });
    a.op(Opcode::SafeCast { dst: ob, src: d });
    a.if_null(ob, "ack");
    a.fld(ob, ob, c.obj_parent);
    a.if_null(ob, "ack");
    a.op(Opcode::SafeCast {
        dst: tflow,
        src: ob,
    });
    a.gg(res, s_unknown);
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: i, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::ToSFloat { dst: fl, src: i });
    a.call(fl, c.tree.3, &[tflow, fl]);
    a.gg(res, s_ok_sp);
    a.fld(fl, tflow, c.flow_scroll);
    a.op(Opcode::ToDyn { dst: d, src: fl });
    a.call(s, c.std_string, &[d]);
    a.call(res, c.add, &[res, s]);
    a.gg(s2, s_sp);
    a.call(res, c.add, &[res, s2]);
    a.fld(fl, tflow, c.flow_content_h);
    a.op(Opcode::ToDyn { dst: d, src: fl });
    a.call(s, c.std_string, &[d]);
    a.call(res, c.add, &[res, s]);
    a.call(res, c.add, &[res, s2]);
    a.fld(fl, tflow, c.flow_size.1);
    a.op(Opcode::ToDyn { dst: d, src: fl });
    a.call(s, c.std_string, &[d]);
    a.call(res, c.add, &[res, s]);
    a.go("ack");
    a.label("not_loadscroll");

    // verb: slot  (host: open one player slot in the lobby of a loaded save)
    verb(&mut a, s_slot, "not_slot", None);
    a.gg(res, s_nowindow);
    a.gg(lcls, c.lobby.0);
    a.fld(lob, lcls, c.lobby.2);
    a.if_null(lob, "ack");
    a.fld(lst, lob, c.lobby_state.0);
    a.if_null(lst, "ack");
    a.call(void, c.add_slot, &[lst]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_slot");

    // verb: backup <n>  (the open pause menu's backup button n)
    verb(&mut a, s_backup, "not_backup", Some(k7));
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.pause_t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast {
        dst: pause,
        src: win,
    });
    a.gg(res, s_unknown);
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: ix, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.fld(list, pause, c.pause_backups);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.jmp(
        Opcode::JSLt {
            a: ix,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.fld(arr, list, c.arr_arr.0);
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::SafeCast { dst: elem, src: d });
    a.if_null(elem, "ack");
    a.fld(click, elem, c.on_click.0);
    a.if_null(click, "ack");
    a.op(Opcode::CallClosure {
        dst: void,
        fun: click,
        args: vec![],
    });
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_backup");

    // verb: give <n>  (host: the vanilla Transfer button's swapOwner for its
    // last n army units, the first one kept, to the first other player)
    verb(&mut a, s_give, "not_give", Some(k5));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.fld(me, g, c.g.me.0);
    a.if_null(me, "ack");
    a.gg(res, s_unknown);
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: cnt, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.gg(res, s_noplayer);
    a.fld(proxy, gst, c.state_players);
    a.if_null(proxy, "ack");
    a.fld(parr, proxy, c.proxy_array.0);
    a.op(Opcode::SafeCast {
        dst: list,
        src: parr,
    });
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("give_p");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.op(Opcode::SafeCast { dst: oth, src: d });
    a.if_null(oth, "give_p");
    a.jmp(
        Opcode::JEq {
            a: oth,
            b: me,
            offset: 0,
        },
        "give_p",
    );
    a.fld(list, gst, c.army);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.op(Opcode::Mov { dst: ix, src: n });
    a.loop_head("give_u");
    a.op(Opcode::Decr { dst: ix });
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: ix,
            b: kk,
            offset: 0,
        },
        "give_done",
    );
    a.int(kk, k0);
    a.jmp(
        Opcode::JSLte {
            a: cnt,
            b: kk,
            offset: 0,
        },
        "give_done",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::SafeCast { dst: unit, src: d });
    a.if_null(unit, "give_u");
    a.fld(owner, unit, c.unit_owner.0);
    a.jmp(
        Opcode::JNotEq {
            a: owner,
            b: me,
            offset: 0,
        },
        "give_u",
    );
    a.call(void, c.swap_owner, &[unit, oth]);
    a.op(Opcode::Decr { dst: cnt });
    a.go("give_u");
    a.label("give_done");
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_give");

    // verb: camtrace <n>  (trace the battle camera for the next n frames)
    verb(&mut a, s_camtrace, "not_camtrace", Some(k9));
    a.gg(res, s_unknown);
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: cnt, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::SetGlobal {
        global: cam_g,
        src: cnt,
    });
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_camtrace");

    // verb: ud <key> [int]  (removes one key of the user data, e.g. a panel's saved size; with an int: sets it)
    verb(&mut a, s_ud, "not_ud", Some(k3));
    a.op(Opcode::Null { dst: d });
    a.op(Opcode::Null { dst: ni });
    // `ud <key> <int>` sets it instead (seeds a saved panel spot).
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k0);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ud_set",
    );
    a.op(Opcode::Mov { dst: cnt, src: i });
    a.op(Opcode::Incr { dst: cnt });
    a.call(s2, c.substr, &[s, cnt, ni]);
    a.gg(res, s_unknown);
    a.call(ni, c.parse_int, &[s2]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: cnt, src: ni });
    a.op(Opcode::ToDyn { dst: d, src: cnt });
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(s, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.label("ud_set");
    a.call(void, c.set_ud, &[s, d]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_ud");

    // verb: play <activity> <sub>  (Controller.startActivity(game.me, element,
    // activity, {player: game.me}, null, callback): what Chest.tryUnlock and the
    // element scripts call; the element as for `act`)
    verb(&mut a, s_play, "not_play", Some(k5));
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.gg(res, s_unknown);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(aid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s, c.substr, &[s, i, ni]);
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Bool {
        dst: ins,
        value: ValBool(false),
    });
    a.go("act_find");
    a.label("not_play");

    // verb: enter <placeId>  (the script API's enterPlace: GameState.getPlace(id,
    // checkCities = true) finds a town's sub-place under its town, then
    // Place.enter(null, null, null); the World console `enter` looks at top-level
    // places only and creates a missing one without its town: parent null,
    // region Worldwide, no region script globals)
    verb(&mut a, s_enter, "not_enter", Some(k6));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::ToDyn { dst: pnb, src: b });
    a.call(pl, c.place.get_place, &[gst, s, pnb]);
    a.op(Opcode::Null { dst: pcb1 });
    a.op(Opcode::Null { dst: pcb2 });
    a.op(Opcode::Null { dst: plref });
    a.call(void, c.place.enter, &[pl, pcb1, pcb2, plref]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_enter");

    // verb: act <sub>  (place view: Element.activate(game.me) of the first
    // element whose id contains <sub>, the click's own path; `act ?` prints
    // every element id as "harness: elem <id>")
    // verb: leave  (the place's Leave button: getCurrentPlace().setLeaveState(true,
    // false, null), an RPC to the host)
    verb(&mut a, s_leave, "not_leave", None);
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.op(Opcode::Null { dst: plref });
    a.call(pl, c.place.cur, &[g, plref]);
    a.if_null(pl, "ack");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Bool {
        dst: ins,
        value: ValBool(false),
    });
    a.op(Opcode::Null { dst: lcb });
    a.call(void, c.leave_state.0, &[pl, b, ins, lcb]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_leave");

    // verb: inspect <sub>  (act's search; Npc.inspect(null) of the match)
    verb(&mut a, s_inspect, "not_inspect", Some(k8));
    a.op(Opcode::Bool {
        dst: ins,
        value: ValBool(true),
    });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.go("act_find");
    a.label("not_inspect");
    verb(&mut a, s_act, "not_act", Some(k4));
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Bool {
        dst: ins,
        value: ValBool(false),
    });
    a.label("act_find");
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(me, g, c.g.me.0);
    a.fld(mode, g, c.g.mode.0);
    a.op(Opcode::SafeCast { dst: pv, src: mode });
    a.gg(res, s_noelem);
    a.if_null(pv, "ack");
    a.fld(list, pv, c.pv_elements);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("act_e");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.op(Opcode::SafeCast { dst: pe, src: d });
    a.if_null(pe, "act_e");
    a.fld(eid, pe, c.pelem_id);
    a.if_null(eid, "act_e");
    a.gg(s2, s_q);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k0);
    a.jmp(
        Opcode::JNotEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "act_match",
    );
    a.gg(s2, s_elem);
    a.call(s2, c.add, &[s2, eid]);
    a.op(Opcode::Mov { dst: d, src: s2 });
    a.call(void, c.println, &[d]);
    a.gg(res, s_ok);
    a.go("act_e");
    a.label("act_match");
    a.call(i, c.index_of, &[eid, s, ni]);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "act_e",
    );
    a.gg(res, s_ok);
    a.if_false(b, "act_click");
    a.fld(ctrl, g, c.g_ctrl.0);
    a.if_null(ctrl, "ack");
    a.op(Opcode::New { dst: conds });
    a.setf(conds, c.conds_player, me);
    a.op(Opcode::New { dst: dobj });
    a.op(Opcode::StaticClosure {
        dst: cb,
        fun: play_cb,
    });
    a.call(i, c.alloc_cb, &[ctrl, cb]);
    // Chest.tryUnlock's call: (state.player, element, id, {player}, {}, cb)
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.fld(sp, gst, c.state_player.0);
    a.call(void, c.start_activity, &[ctrl, sp, pe, aid, conds, dobj, i]);
    a.go("ack");
    a.label("act_click");
    a.if_false(ins, "act_activate");
    // SafeCast would throw on a non-NPC match: check the type, go on searching.
    a.gg(res, s_noelem);
    a.gg(ncls, c.npc_cls.0);
    a.call(isn, c.base_check, &[ncls, pe]);
    a.if_false(isn, "act_e");
    a.op(Opcode::UnsafeCast { dst: npc, src: pe });
    a.op(Opcode::Null { dst: icb });
    a.call(void, c.npc_inspect.0, &[npc, icb]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("act_activate");
    // the click's RPC: the host runs element.onAction(the clicking player)
    a.fld(ctrl, g, c.g_ctrl.0);
    a.if_null(ctrl, "ack");
    a.op(Opcode::CallMethod {
        dst: tstore,
        field: c.trigger.storage,
        args: vec![mode],
    });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Ref { dst: tref, src: b });
    a.call(void, c.trigger.fun, &[ctrl, tstore, pe, tref]);
    a.go("ack");
    a.label("not_act");

    // verb: welcome  (host: the loaded co-op game's "Waiting for players" WaitConnexionCoop; its Start = close)
    verb(&mut a, s_welcome, "not_welcome", None);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.welcome.0,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.call(void, c.welcome.1, &[win]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_welcome");

    // verb: tree [y]  (the open UnitInfo: switchShowLevelTree, its level-tree
    // button; with y: its scrollarea.scrollPosY = y, as the mouse wheel)
    verb(&mut a, s_tree, "not_tree", Some(k5));
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.tree.0,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast {
        dst: uinfo,
        src: win,
    });
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "tree_switch");
    a.fld(tflow, uinfo, c.tree.2 .0);
    a.if_null(tflow, "ack");
    a.op(Opcode::SafeCast { dst: i, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::ToSFloat { dst: fl, src: i });
    a.call(fl, c.tree.3, &[tflow, fl]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("tree_switch");
    a.call(void, c.tree.1, &[uinfo]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_tree");

    // verb: skills <y>  (the open UnitInfo: skillContent.parent.scrollPosY = y, the
    // sheet's skill grid, as the mouse wheel)
    verb(&mut a, s_skills, "not_skills", Some(k7));
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.tree.0,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast {
        dst: uinfo,
        src: win,
    });
    a.gg(res, s_unknown);
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: i, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.gg(res, s_noelem);
    a.fld(tflow, uinfo, c.skill_content.0);
    a.if_null(tflow, "ack");
    a.fld(hobj, tflow, c.skill_content.1 .0);
    a.if_null(hobj, "ack");
    a.op(Opcode::SafeCast {
        dst: tflow,
        src: hobj,
    });
    a.op(Opcode::ToSFloat { dst: fl, src: i });
    a.call(fl, c.tree.3, &[tflow, fl]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_skills");

    // verb: walk <x> <y>  (Controller.playerGoto(x, y, null): the world map's
    // click-to-move order, x/y in world units)
    verb(&mut a, s_walk, "not_walk", Some(k5));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(ctrl, g, c.g_ctrl.0);
    a.if_null(ctrl, "ack");
    // s = "<x> <y>": aid = "<x>", s = "<y>"
    a.gg(res, s_unknown);
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(aid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s, c.substr, &[s, i, ni]);
    a.call(ni, c.parse_int, &[aid]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: i, src: ni });
    a.op(Opcode::ToSFloat { dst: fl, src: i });
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: i, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::ToSFloat { dst: fl2, src: i });
    a.op(Opcode::Null { dst: nbool });
    a.call(void, c.walk.0, &[ctrl, fl, fl2, nbool]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_walk");

    // verb: choose  (the open ChooseUnit: select its first unit with no disable
    // reason, then validate, as a click on it and on Confirm)
    verb(&mut a, s_choose, "not_choose", None);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.cu.t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: cu, src: win });
    a.gg(res, s_noelem);
    a.fld(proxy, cu, c.cu.units);
    a.if_null(proxy, "ack");
    a.fld(parr, proxy, c.proxy_array.0);
    a.op(Opcode::SafeCast {
        dst: list,
        src: parr,
    });
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("cu_u");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.op(Opcode::SafeCast { dst: uinf, src: d });
    a.if_null(uinf, "cu_u");
    a.call(list2, c.cu.reasons, &[cu, uinf]);
    a.if_null(list2, "cu_ok");
    a.fld(cnt, list2, c.arr_len);
    a.int(kk, k0);
    a.jmp(
        Opcode::JSGt {
            a: cnt,
            b: kk,
            offset: 0,
        },
        "cu_u",
    );
    a.label("cu_ok");
    a.call(void, c.cu.select, &[cu, uinf]);
    a.call(void, c.cu.validate, &[cu]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_choose");

    // Run each window's own close callback, including new-game initialization.
    for (cmd, (t, close), dst, next) in [
        (s_tutorial, c.tutorial, tw, "not_tutorial"),
        (s_intro, c.intro, intro, "not_intro"),
    ] {
        verb(&mut a, cmd, next, None);
        a.gg(res, s_nowindow);
        a.op(Opcode::Type { dst: ty, ty: t });
        a.call(win, find, &[ty]);
        a.if_null(win, "ack");
        a.op(Opcode::SafeCast { dst, src: win });
        a.call(void, close, &[dst]);
        a.gg(res, s_ok);
        a.go("ack");
        a.label(next);
    }

    // verb: song  (the open ui.win.SongRepertoire: onSongChoose, its Play button)
    verb(&mut a, s_song, "not_song", None);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.song.0,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: sgw, src: win });
    a.call(void, c.song.1, &[sgw]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_song");

    // verb: lpstop  (the open ui.win.LockPick: stopActivity, its Leave button)
    verb(&mut a, s_lpstop, "not_lpstop", None);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.lpstop.0,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: lpw, src: win });
    a.call(void, c.lpstop.1, &[lpw]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_lpstop");

    // verb: tile  (the open NinePuzzle: the first slot that isMovable onto the
    // empty one gets moveTileFromSlot(slot, empty), what a click's onRelease
    // calls; run it on the player's machine)
    verb(&mut a, s_tile, "not_tile", None);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.np.t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: npw, src: win });
    a.gg(res, s_noelem);
    a.fld(sl_e, npw, c.np.empty);
    a.if_null(sl_e, "ack");
    a.fld(list, npw, c.np.slots);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("tile_lp");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.op(Opcode::ToVirtual { dst: sl, src: d });
    a.jmp(
        Opcode::JEq {
            a: sl,
            b: sl_e,
            offset: 0,
        },
        "tile_lp",
    );
    a.call(b, c.np.movable, &[sl, sl_e]);
    a.jmp(Opcode::JFalse { cond: b, offset: 0 }, "tile_lp");
    a.call(void, c.np.mv, &[npw, sl, sl_e]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_tile");

    // verb: sdrag  (battle: a push on the first SkillSlot of the shown skill
    // bar page, as its interactive's push handler: pushedDrag = true, then the
    // onPush that Element.onDrag installed, which starts the drag loop)
    verb(&mut a, s_sdrag, "not_sdrag", None);
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.gg(res, s_noelem);
    a.fld(battle, g, c.g.battle);
    a.if_null(battle, "ack");
    a.fld(sbar, battle, c.battle_sbar.0);
    a.if_null(sbar, "ack");
    a.fld(list, sbar, c.sb_layout);
    a.if_null(list, "ack");
    a.fld(sbm, sbar, c.sb_cur);
    a.fld(n, list, c.arr_len);
    a.jmp(
        Opcode::JSGte {
            a: sbm,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.fld(arr, list, c.arr_arr.0);
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: sbm,
    });
    a.op(Opcode::SafeCast {
        dst: sbpage,
        src: d,
    });
    a.if_null(sbpage, "ack");
    a.fld(n, sbpage, c.arr_len);
    a.fld(sbarr, sbpage, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("sd_lp");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: sbarr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.if_null(d, "sd_lp");
    a.op(Opcode::SafeCast { dst: ob, src: d });
    a.loop_head("sd_up");
    a.if_null(ob, "sd_next");
    a.gg(scls, c.sdrag.slot_cls.0);
    a.call(b, c.base_check, &[scls, ob]);
    a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "sd_got");
    a.fld(ob, ob, c.obj_parent);
    a.go("sd_up");
    a.label("sd_next");
    a.go("sd_lp");
    a.label("sd_got");
    // the edit option on (PREFS in memory only) and this slot draggable, as a
    // slot built with that option
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.fld(gprefs, gcls, c.game_prefs.0);
    a.if_null(gprefs, "ack");
    a.setf(gprefs, c.sdrag.edit, b);
    a.op(Opcode::SafeCast {
        dst: sslot,
        src: ob,
    });
    a.setf(sslot, c.sdrag.allow, b);
    a.op(Opcode::SafeCast { dst: sdel, src: ob });
    a.fld(pcl, sdel, c.sdrag.on_push.0);
    a.if_null(pcl, "ack");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::SetField {
        obj: sdel,
        field: c.sdrag.pushed,
        src: b,
    });
    a.op(Opcode::SetGlobal {
        global: g_sd,
        src: sdel,
    });
    a.op(Opcode::CallClosure {
        dst: void,
        fun: pcl,
        args: vec![],
    });
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_sdrag");

    // verb: pick <k>  (the open Dialog: the k-th ui.comp.Button among its
    // choices' children gets Dialog.setClick(getNetID()), the RPC a held choice
    // button sends; the host runs the click as the player's)
    verb(&mut a, s_pick, "not_pick", Some(k5));
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.dpick.dlg_t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast {
        dst: pdlg,
        src: win,
    });
    a.gg(res, s_unknown);
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: pkn, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.gg(res, s_noelem);
    a.fld(pch, pdlg, c.dpick.choices.0);
    a.if_null(pch, "ack");
    a.fld(list, pch, c.obj_children);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.int(kk, k0);
    a.loop_head("pk_lp");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.if_null(d, "pk_lp");
    a.gg(pbc, c.dpick.btn_cls.0);
    a.call(b, c.base_check, &[pbc, d]);
    a.if_false(b, "pk_lp");
    a.jmp(
        Opcode::JEq {
            a: pkn,
            b: kk,
            offset: 0,
        },
        "pk_got",
    );
    a.op(Opcode::Decr { dst: pkn });
    a.go("pk_lp");
    a.label("pk_got");
    a.op(Opcode::SafeCast { dst: pbt, src: d });
    a.call(pid, c.dpick.net_id, &[pbt]);
    a.call(void, c.dpick.set_click, &[pdlg, pid]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_pick");

    // verb: esc  (the open LockPick / NinePuzzle through Game.update's Escape
    // hook: ack ok = this watcher stepped out, hidden = a hidden copy (Escape
    // goes on), vanilla = this player's own window, Escape as the game does)
    if let Some(esc) = wt.spect_esc {
        verb(&mut a, s_esc, "not_esc", None);
        a.gg(res, s_nowindow);
        a.op(Opcode::Type {
            dst: ty,
            ty: wt.wins[0].0,
        });
        a.call(win, find, &[ty]);
        a.if_set(win, "esc_w");
        a.op(Opcode::Type {
            dst: ty,
            ty: wt.wins[1].0,
        });
        a.call(win, find, &[ty]);
        a.if_null(win, "ack");
        a.label("esc_w");
        a.call(wk, esc, &[win]);
        a.gg(res, s_ok);
        a.int(wz, k1);
        a.jmp(
            Opcode::JEq {
                a: wk,
                b: wz,
                offset: 0,
            },
            "ack",
        );
        a.gg(res, s_esc2);
        a.int(wz, k2);
        a.jmp(
            Opcode::JEq {
                a: wk,
                b: wz,
                offset: 0,
            },
            "ack",
        );
        a.gg(res, s_esc0);
        a.go("ack");
        a.label("not_esc");
    }

    // verb: endturn  (Battle.endTurn, the HUD's End Turn button: the current
    // unit's turn ends if this game may end it; a client asks the host)
    verb(&mut a, s_endturn, "not_endturn", None);
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(battle, g, c.g.battle);
    a.if_null(battle, "ack");
    a.call(void, c.end_turn, &[battle]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_endturn");

    // verb: skill <id>  (the skill bar click: Battle.canPlay, then
    // setCurrentSkill(the current unit's active skill <id>, null): an instant one (mode 4, e.g. WeaponSwapSword) executes at once, a
    // client's as the battleExecuteSkill RPC; others start targeting.
    // Ack refused when the battle cannot play or the skill is not usable)
    verb(&mut a, s_skill, "not_skill", Some(k6));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(battle, g, c.g.battle);
    a.if_null(battle, "ack");
    a.gg(res, s_refused);
    a.call(b, c.can_play, &[battle]);
    a.if_false(b, "ack");
    a.gg(res, s_noelem);
    a.fld(bu, battle, c.battle_cur);
    a.if_null(bu, "ack");
    a.fld(unit, bu, c.bunit_data);
    a.call(list, c.active_skills, &[bu]);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("sk_loop");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.op(Opcode::ToVirtual { dst: skill, src: d });
    a.if_null(skill, "sk_loop");
    // Switch skills (mode == 9) throw in battle.skill.Skill.s_getAllowedTargets unless resolved first.
    a.if_null(unit, "sk_resolved");
    a.call(skill, c.get_switched_skill, &[unit, skill]);
    a.if_null(skill, "sk_loop");
    a.label("sk_resolved");
    a.fld(i, skill, c.skill_mode);
    a.int(kk, k9);
    a.jmp(
        Opcode::JEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "sk_loop",
    );
    a.fld(s2, skill, c.skill_id);
    a.if_null(s2, "sk_loop");
    a.call(i, c.index_of, &[s2, s, ni]);
    a.int(kk, k0);
    a.jmp(
        Opcode::JNotEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "sk_loop",
    );
    // and <id> starts with it: the same id (WeaponSwap vs WeaponSwapSword)
    a.call(i, c.index_of, &[s, s2, ni]);
    a.jmp(
        Opcode::JNotEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "sk_loop",
    );
    a.gg(res, s_refused);
    a.call(b, c.can_use, &[bu, skill]);
    a.if_false(b, "ack");
    a.op(Opcode::Null { dst: scb });
    a.call(b, c.set_skill.0, &[battle, skill, scb]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_skill");

    // verb: fadecamp  (Game.fadeIn(null..) then GameUI.toggleCamp in one frame:
    // a switch started while a no-break fade is up, see fade_chain)
    verb(&mut a, s_fadecamp, "not_fadecamp", None);
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gui, g, c.game_ui.0);
    a.if_null(gui, "ack");
    for &n in &fade_nulls {
        a.op(Opcode::Null { dst: n });
    }
    let mut fargs = vec![g];
    fargs.extend(&fade_nulls);
    a.call(void, c.fade_in.0, &fargs);
    a.call(void, c.toggle_camp, &[gui]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_fadecamp");

    // verb: camp  (GameUI.toggleCamp, the HUD's camp button: make / leave camp)
    verb(&mut a, s_camp, "not_camp", None);
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gui, g, c.game_ui.0);
    a.if_null(gui, "ack");
    a.call(void, c.toggle_camp, &[gui]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_camp");

    // verbs: inv / paths (GameUI.toggleInventory / togglePaths, the HUD
    // buttons), sheet (GameUI.showUnit of the first GameState.getUnits unit)
    for (v, f, next) in [
        (s_inv, c.toggle_inv, "not_inv"),
        (s_paths, c.toggle_paths, "not_paths"),
    ] {
        verb(&mut a, v, next, None);
        a.gg(res, s_nogame);
        a.gg(gcls, c.game_g);
        a.fld(g, gcls, c.game_inst);
        a.if_null(g, "ack");
        a.fld(gui, g, c.game_ui.0);
        a.if_null(gui, "ack");
        a.call(void, f, &[gui]);
        a.gg(res, s_ok);
        a.go("ack");
        a.label(next);
    }
    // sheet [i]: getUnits()[i], default 0
    verb(&mut a, s_sheet, "not_sheet", Some(k6));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gui, g, c.game_ui.0);
    a.if_null(gui, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.gg(res, s_noelem);
    a.op(Opcode::Null { dst: rf });
    a.call(list, c.get_units, &[gst, rf]);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.int(ix, k0);
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "sheet_ix");
    a.op(Opcode::SafeCast { dst: ix, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.label("sheet_ix");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.fld(arr, list, c.arr_arr.0);
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::SafeCast { dst: unit, src: d });
    a.if_null(unit, "ack");
    a.call(void, c.show_unit, &[gui, unit]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_sheet");

    // verb: rest  (Controller.playerSetRestState(true, true): the forced rest
    // vote; the host then runs netStartRest -> CampFire.rest)
    verb(&mut a, s_rest, "not_rest", None);
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(ctrl, g, c.g_ctrl.0);
    a.if_null(ctrl, "ack");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Null { dst: rcb });
    a.call(void, c.set_rest.0, &[ctrl, b, b, rcb]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_rest");

    // verb: talk  (camp: Controller.playCampConfession(pending.unit), the right
    // click on the speaker of the pending confession; noelem when none)
    verb(&mut a, s_talk, "not_talk", None);
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.fld(ctrl, g, c.g_ctrl.0);
    a.if_null(ctrl, "ack");
    a.gg(res, s_noelem);
    a.call(cnf, c.get_confession.0, &[gst]);
    a.if_null(cnf, "ack");
    a.call(pnd, c.get_pending.0, &[cnf]);
    a.if_null(pnd, "ack");
    a.fld(unit, pnd, c.pending_unit);
    a.if_null(unit, "ack");
    a.call(void, c.play_camp_conf, &[ctrl, unit]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_talk");

    // verb: gift <idx> <n>  (own inventory -> the first other player's)
    verb(&mut a, s_gift, "not_gift", Some(k5));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.fld(me, g, c.g.me.0);
    a.if_null(me, "ack");
    a.gg(res, s_noplayer);
    a.fld(proxy, gst, c.state_players);
    a.if_null(proxy, "ack");
    a.fld(parr, proxy, c.proxy_array.0);
    a.op(Opcode::SafeCast {
        dst: list,
        src: parr,
    });
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("gift_p");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.op(Opcode::SafeCast { dst: oth, src: d });
    a.if_null(oth, "gift_p");
    a.jmp(
        Opcode::JEq {
            a: oth,
            b: me,
            offset: 0,
        },
        "gift_p",
    );
    a.fld(msrc, me, c.player_inv);
    a.if_null(msrc, "ack");
    a.fld(mdst, oth, c.player_inv);
    a.if_null(mdst, "ack");
    a.go("mv_args");
    a.label("not_gift");

    // verb: pay <q> <Item>
    verb(&mut a, s_pay, "not_pay", Some(k4));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(me, g, c.g.me.0);
    a.if_null(me, "ack");
    a.fld(inv, me, c.player_inv);
    a.if_null(inv, "ack");
    a.gg(res, s_unknown);
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(aid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s, c.substr, &[s, i, ni]);
    a.call(ni, c.parse_int, &[aid]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: cnt, src: ni });
    a.jmp(
        Opcode::JSGte {
            a: cnt,
            b: kk,
            offset: 0,
        },
        "pay_q",
    );
    a.op(Opcode::Null { dst: ni });
    a.label("pay_q");
    a.call(void, pay, &[inv, s, ni]);
    a.op(Opcode::Null { dst: ni });
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_pay");

    // verb: nochest  (remove "Chest" from Game.inst.state.get_camp() and
    // suppress camp_chest's auto-re-add if present)
    verb(&mut a, s_nochest, "not_nochest", None);
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.call(nc_camp, c.nochest.get_camp.0, &[gst]);
    a.if_null(nc_camp, "ack");
    if let Some(g_nc) = nochest_g {
        a.op(Opcode::Bool {
            dst: b,
            value: ValBool(true),
        });
        a.op(Opcode::SetGlobal {
            global: g_nc,
            src: b,
        });
    }
    a.gg(s, s_chest);
    a.op(Opcode::Null { dst: nc_rb });
    a.call(nc_tool, c.nochest.get_tool.0, &[nc_camp, s, nc_rb]);
    a.gg(res, s_ok_none);
    a.if_null(nc_tool, "ack");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ref { dst: nc_rb, src: b });
    a.call(void, c.nochest.remove_tool, &[nc_camp, nc_tool, nc_rb]);
    a.gg(res, s_ok_removed);
    a.go("ack");
    a.label("not_nochest");

    // verbs: put <idx> <n> (own inventory -> chest panel), take <idx> <n> (chest
    // panel -> own inventory): MoveTo(dst, n) as the slot api's authority
    // branch, inv._networkOperation(idx, MoveTo(dst, n), false)
    verb(&mut a, s_put, "not_put", Some(k4));
    a.op(Opcode::Bool {
        dst: old,
        value: ValBool(true),
    });
    a.go("mv");
    a.label("not_put");
    verb(&mut a, s_take, "not_take", Some(k5));
    a.op(Opcode::Bool {
        dst: old,
        value: ValBool(false),
    });
    a.label("mv");
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(me, g, c.g.me.0);
    a.if_null(me, "ack");
    a.fld(mdst, me, c.player_inv);
    a.if_null(mdst, "ack");
    a.gg(res, s_nowindow);
    a.fld(gui, g, c.game_ui.0);
    a.if_null(gui, "ack");
    a.fld(ginv, gui, c.game_inv.0);
    a.if_null(ginv, "ack");
    a.fld(icr, ginv, c.chest_content);
    a.if_null(icr, "ack");
    a.call(uinv, c.get_inventory, &[icr]);
    a.if_null(uinv, "ack");
    a.fld(msrc, uinv, c.uinv_inv);
    a.if_null(msrc, "ack");
    // put: own inventory -> chest (swap the two)
    a.if_false(old, "mv_args");
    a.op(Opcode::Mov {
        dst: inv,
        src: msrc,
    });
    a.op(Opcode::Mov {
        dst: msrc,
        src: mdst,
    });
    a.op(Opcode::Mov {
        dst: mdst,
        src: inv,
    });
    a.label("mv_args");
    a.gg(res, s_unknown);
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(aid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s, c.substr, &[s, i, ni]);
    a.call(ni, c.parse_int, &[aid]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: ix, src: ni });
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: cnt, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.gg(res, s_noauth);
    a.call(b, c.inv_auth, &[msrc]);
    a.if_false(b, "ack");
    a.op(Opcode::MakeEnum {
        dst: sop,
        construct: c.move_to,
        args: vec![mdst, cnt],
    });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.call(b, c.inv_netop, &[msrc, ix, sop, b]);
    a.gg(res, s_refused);
    a.if_false(b, "ack");
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_take");

    // verb: craft  (the open Craft window: forgeRecipe(selectedRecipe), its Forge button)
    verb(&mut a, s_craft, "not_craft", None);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.craft.t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: crw, src: win });
    a.fld(rec, crw, c.craft.selected);
    a.if_null(rec, "ack");
    a.call(void, c.craft.forge, &[crw, rec]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_craft");

    // verb: confirm  (the open ui.win.Confirm answered yes: onResult(true))
    verb(&mut a, s_confirm, "not_confirm", None);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.craft.confirm_t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "cf_craft");
    a.op(Opcode::SafeCast { dst: cfw, src: win });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.call(void, c.craft.on_result, &[cfw, b]);
    a.gg(res, s_ok);
    a.go("ack");
    // else the open CraftConfirm (a craft's result): its OK, onResult()
    a.label("cf_craft");
    a.op(Opcode::Type {
        dst: ty,
        ty: c.craft.cc_t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: ccw, src: win });
    a.call(void, c.craft.cc_result, &[ccw]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_confirm");

    // verb: forgehit <k>  (the open ForgeAction: validateStep(metalShards[k]),
    // what a click on shard k does)
    verb(&mut a, s_forgehit, "not_forgehit", Some(k9));
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.craft.fa_t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: faw, src: win });
    a.gg(res, s_unknown);
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: ix, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.fld(list, faw, c.craft.shards);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.fld(arr, list, c.arr_arr.0);
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::SafeCast { dst: sho, src: d });
    a.call(void, c.craft.validate, &[faw, sho]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_forgehit");

    // verbs on the open UpgradeConverter, each the element's real click path:
    // upsel <k>  right click on the k-th slot of its item list
    // upgo       left click on Upgrade
    // upclose    left click on the X
    // ack "ok rpc" = Element.netButton sent the click to the host
    for (cmd, len, next) in [
        (s_upsel, Some(k6), "not_upsel"),
        (s_upgo, None, "not_upgo"),
        (s_upclose, None, "not_upclose"),
    ] {
        verb(&mut a, cmd, next, len);
        a.gg(res, s_nowindow);
        a.op(Opcode::Type {
            dst: ty,
            ty: c.upg.t,
        });
        a.call(win, find, &[ty]);
        a.if_null(win, "ack");
        a.op(Opcode::SafeCast { dst: upw, src: win });
        if len.is_some() {
            a.gg(res, s_unknown);
            a.call(ni, c.parse_int, &[s]);
            a.if_null(ni, "ack");
            a.op(Opcode::SafeCast { dst: ix, src: ni });
            a.op(Opcode::Null { dst: ni });
            a.gg(res, s_noelem);
            a.fld(upl, upw, c.upg.left.0);
            a.if_null(upl, "ack");
            a.fld(list, upl, c.upg.slots);
            a.if_null(list, "ack");
            a.fld(n, list, c.arr_len);
            a.jmp(
                Opcode::JSGte {
                    a: ix,
                    b: n,
                    offset: 0,
                },
                "ack",
            );
            a.fld(arr, list, c.arr_arr.0);
            a.op(Opcode::GetArray {
                dst: d,
                array: arr,
                index: ix,
            });
            a.op(Opcode::SafeCast { dst: upel, src: d });
            a.if_null(upel, "ack");
            a.op(Opcode::Bool {
                dst: b,
                value: ValBool(true),
            });
            a.call(b, c.upg.net_button, &[upel, b]);
            a.gg(res, s_rpc);
            a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "ack");
            a.fld(uprc, upel, c.upg.on_right.0);
            a.op(Opcode::CallClosure {
                dst: void,
                fun: uprc,
                args: vec![],
            });
            a.gg(res, s_ok);
        } else {
            a.gg(res, s_noelem);
            let f = if next == "not_upgo" {
                c.upg.btn.0
            } else {
                c.upg.icon_close.0
            };
            a.op(Opcode::Field {
                dst: upel,
                obj: upw,
                field: f,
            });
            a.if_null(upel, "ack");
            a.gg(res, s_refused);
            a.fld(b, upel, c.upg.enable);
            a.if_false(b, "ack");
            // tryClick is false exactly when the click became an RPC
            a.call(b, c.upg.try_click, &[upel]);
            a.gg(res, s_rpc);
            a.if_false(b, "ack");
            a.gg(res, s_ok);
        }
        a.go("ack");
        a.label(next);
    }

    // verb: debriefclose  (left click on Debrief.closeBtn via Element.tryClick)
    verb(&mut a, s_debriefclose, "not_debriefclose", None);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.debrief_win_t,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast {
        dst: dwin,
        src: win,
    });
    a.gg(res, s_noelem);
    a.fld(upel, dwin, c.debrief_close_btn);
    a.if_null(upel, "ack");
    a.gg(res, s_refused);
    a.fld(b, upel, c.upg.enable);
    a.if_false(b, "ack");
    // tryClick is false exactly when the click became an RPC
    a.call(b, c.upg.try_click, &[upel]);
    a.gg(res, s_rpc);
    a.if_false(b, "ack");
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_debriefclose");

    // verb: netconfirm  (left click on topmost ui.win.NetConfirm.yes via Element.tryClick)
    verb(&mut a, s_netconfirm, "not_netconfirm", None);
    a.gg(res, s_nowindow);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.net_confirm_t,
    });
    a.call(win, find_top, &[ty]);
    a.if_null(win, "ack");
    a.op(Opcode::SafeCast { dst: cfw, src: win });
    a.gg(res, s_noelem);
    a.fld(upel, cfw, c.confirm_yes);
    a.if_null(upel, "ack");
    a.gg(res, s_refused);
    a.fld(b, upel, c.upg.enable);
    a.if_false(b, "ack");
    // tryClick is false exactly when the click became an RPC
    a.call(b, c.upg.try_click, &[upel]);
    a.gg(res, s_rpc);
    a.if_false(b, "ack");
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_netconfirm");

    // An empty interior cell exercises the non-unit branch of pingCell.
    verb(&mut a, s_pingcell, "not_pingcell", None);
    let grid = r.r(c.upg.grid.1);
    let half = r.r(c.f64_t);
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(battle, g, c.g.battle);
    a.if_null(battle, "ack");
    a.gg(res, s_noelem);
    a.fld(grid, battle, c.upg.grid.0);
    a.if_null(grid, "ack");
    a.fld(n, grid, c.upg.grid_w);
    a.fld(i, grid, c.upg.grid_h);
    a.int(kk, k2);
    a.jmp(
        Opcode::JSLte {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::SDiv {
        dst: i,
        a: i,
        b: kk,
    });
    a.op(Opcode::Decr { dst: n });
    a.int(ix, k0);
    a.op(Opcode::Null { dst: list });
    a.op(Opcode::Null { dst: bref });
    a.loop_head("empty_cell");
    a.op(Opcode::Incr { dst: ix });
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.call(pun, c.upg.unit_there, &[battle, ix, i, list, bref]);
    a.if_set(pun, "empty_cell");
    a.fld(pfz, grid, c.upg.cell_size);
    a.op(Opcode::Float {
        dst: half,
        ptr: float_const(code, 0.5),
    });
    for (dst, src) in [(fl, ix), (fl2, i)] {
        a.op(Opcode::ToSFloat { dst, src });
        a.op(Opcode::Add {
            dst,
            a: dst,
            b: half,
        });
        a.op(Opcode::Mul {
            dst,
            a: dst,
            b: pfz,
        });
    }
    a.go("ping_do");
    a.label("not_pingcell");
    // verbs: ping <x> <y> (world units) / pingu <k> (on battle.state.units[k]):
    // Controller.ping(x, y, 0, me), the ping key's RPC without the cursor
    verb(&mut a, s_pingu, "not_pingu", Some(k6));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(battle, g, c.g.battle);
    a.if_null(battle, "ack");
    a.fld(pbs, battle, c.battle_state.0);
    a.if_null(pbs, "ack");
    a.gg(res, s_unknown);
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: ix, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.gg(res, s_noelem);
    a.int(kk, k0);
    a.jmp(
        Opcode::JSLt {
            a: ix,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.fld(list, pbs, c.upg.units);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.fld(arr, list, c.arr_arr.0);
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::SafeCast { dst: pun, src: d });
    a.if_null(pun, "ack");
    a.fld(pob, pun, c.upg.ent_obj.0);
    a.if_null(pob, "ack");
    a.fld(fl, pob, c.np.o3_xy.0);
    a.fld(fl2, pob, c.np.o3_xy.1);
    a.go("ping_do");
    a.label("not_pingu");
    verb(&mut a, s_ping, "not_ping", Some(k5));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.gg(res, s_unknown);
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(aid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s, c.substr, &[s, i, ni]);
    a.call(ni, c.parse_int, &[aid]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: i, src: ni });
    a.op(Opcode::ToSFloat { dst: fl, src: i });
    a.call(ni, c.parse_int, &[s]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: i, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::ToSFloat { dst: fl2, src: i });
    a.label("ping_do");
    a.fld(ctrl, g, c.g_ctrl.0);
    a.if_null(ctrl, "ack");
    a.fld(me, g, c.g.me.0);
    a.if_null(me, "ack");
    a.int(i, k0);
    a.op(Opcode::ToSFloat { dst: pfz, src: i });
    a.call(void, c.upg.ping, &[ctrl, fl, fl2, pfz, me]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_ping");

    // verb: job <traitId>  (the first unit of game.me that has a job, else its
    // first unit, switches to <traitId> (data.cdb trait ids: Thief, Bard,
    // Blacksmith, Scholar, Woodcutter, Miner, ...), as JobSelector.chooseJob
    // does it: removeTrait(old job) then addTrait(id, &true, null, null, null),
    // the `trait` cheat's call. A wrong id throws after the old job is gone.)
    verb(&mut a, s_job, "not_job", Some(k4));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.fld(me, g, c.g.me.0);
    a.gg(res, s_noelem);
    // GameState.getUnits(null): every player's units, as the dump lists them
    a.op(Opcode::Null { dst: rf });
    a.call(list, c.get_units, &[gst, rf]);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.op(Opcode::Null { dst: unit2 });
    a.loop_head("job_u");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "job_none",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.op(Opcode::SafeCast { dst: unit, src: d });
    a.if_null(unit, "job_u");
    a.fld(owner, unit, c.unit_owner.0);
    a.jmp(
        Opcode::JNotEq {
            a: owner,
            b: me,
            offset: 0,
        },
        "job_u",
    );
    // remember the first unit of me as the fallback (no unit has a job)
    a.jmp(
        Opcode::JNotNull {
            reg: unit2,
            offset: 0,
        },
        "job_has",
    );
    a.op(Opcode::Mov {
        dst: unit2,
        src: unit,
    });
    a.label("job_has");
    a.fld(jb, unit, c.ujob.job.0);
    a.if_null(jb, "job_u");
    a.fld(s2, jb, c.ujob.kind);
    a.call(b, c.ujob.remove, &[unit, s2]);
    a.go("job_add");
    a.label("job_none");
    a.if_null(unit2, "ack");
    a.op(Opcode::Mov {
        dst: unit,
        src: unit2,
    });
    a.label("job_add");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ref { dst: bref, src: b });
    a.op(Opcode::Null { dst: nb });
    a.op(Opcode::Null { dst: unit2 });
    a.op(Opcode::Null { dst: jcb });
    a.call(jb2, c.ujob.add, &[unit, s, bref, nb, unit2, jcb]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_job");

    // verbs: learn <i> <skillId>  (Unit.learnSkill of GameState.getUnits()[i],
    // the dump's army order: the skill tree's learn, e.g. WeaponSwapSword)
    //        equip <i> <slot> <kind>  (a drag onto the equip slot: the slot is
    // the first of getEquipSlots whose identifier starts with <slot> (Weapon,
    // SecondaryWeapon, LeftHand), prev its get(), the item picked from the
    // first own inventory cell whose kind contains <kind>; ack noelem if
    // either is missing, noauth / refused if the pick or drop fails)
    verb(&mut a, s_learn, "not_learn", Some(k6));
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.go("wu");
    a.label("not_learn");
    verb(&mut a, s_equip, "not_equip", Some(k6));
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.label("wu");
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.fld(me, g, c.g.me.0);
    a.if_null(me, "ack");
    // s = "<i> <rest>": aid = "<i>", s = "<rest>"
    a.gg(res, s_unknown);
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(aid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s, c.substr, &[s, i, ni]);
    a.call(ni, c.parse_int, &[aid]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: ix, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.gg(res, s_noelem);
    a.op(Opcode::Null { dst: rf });
    a.call(list, c.get_units, &[gst, rf]);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.fld(arr, list, c.arr_arr.0);
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::SafeCast { dst: unit, src: d });
    a.if_null(unit, "ack");
    a.if_false(b, "wu_equip");
    a.call(void, c.wset.learn, &[unit, s]);
    a.gg(res, s_ok);
    a.go("ack");
    // equip: s = "<slot> <kind>": eid = "<slot>", s = "<kind>"
    a.label("wu_equip");
    a.gg(res, s_unknown);
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(eid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s, c.substr, &[s, i, ni]);
    a.gg(res, s_noelem);
    // the slot
    if let Some((wucd, wrb)) = wslots_extra {
        a.op(Opcode::Null { dst: wucd });
        a.op(Opcode::Null { dst: wrb });
        a.call(list, c.wset.slots.0, &[unit, wucd, wrb]);
    } else {
        a.call(list, c.wset.slots.0, &[unit]);
    }
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("wu_s");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    a.op(Opcode::ToVirtual { dst: wslot, src: d });
    a.if_null(wslot, "wu_s");
    a.fld(s2, wslot, c.wset.ident);
    a.if_null(s2, "wu_s");
    a.call(i, c.index_of, &[s2, eid, ni]);
    a.int(kk, k0);
    a.jmp(
        Opcode::JNotEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "wu_s",
    );
    a.fld(wget, wslot, c.wset.get.0);
    a.if_null(wget, "ack");
    a.op(Opcode::CallClosure {
        dst: wprev,
        fun: wget,
        args: vec![],
    });
    // the item: the first own inventory cell (content index) whose kind
    // contains <kind>
    a.fld(inv, me, c.player_inv);
    a.if_null(inv, "ack");
    a.fld(wcont, inv, c.wset.content.0);
    a.if_null(wcont, "ack");
    a.fld(wcad, wcont, c.wset.content_arr.0);
    a.op(Opcode::SafeCast {
        dst: list,
        src: wcad,
    });
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.fld(arr, list, c.arr_arr.0);
    a.int(ix, k0);
    a.loop_head("wu_i");
    a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    a.op(Opcode::Incr { dst: ix });
    // a stack {k: Item, count, chk}
    a.if_null(d, "wu_i");
    a.op(Opcode::DynGet {
        dst: d,
        obj: d,
        field: s_k,
    });
    a.op(Opcode::SafeCast { dst: witem, src: d });
    a.if_null(witem, "wu_i");
    a.fld(s2, witem, c.wset.kind);
    a.if_null(s2, "wu_i");
    a.call(i, c.index_of, &[s2, s, ni]);
    a.int(kk, k0);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "wu_i",
    );
    // a player's drag: pick one from that cell into the hand (the slot api's
    // own-inventory path, the item leaves the inventory), drop it from the
    // hand and equip it (UnitInfo's equip-slot DropSingle: BasePlayer.drop
    // then netEquipSlot); the unequipped item goes back to the inventory
    a.op(Opcode::Decr { dst: ix });
    a.gg(res, s_noauth);
    a.call(b, c.inv_auth, &[inv]);
    a.if_false(b, "ack");
    a.op(Opcode::MakeEnum {
        dst: sop,
        construct: c.wset.pick_single,
        args: vec![],
    });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.call(b, c.inv_netop, &[inv, ix, sop, b]);
    a.gg(res, s_refused);
    a.if_false(b, "ack");
    a.fld(pk, me, c.pick.0);
    a.if_null(pk, "ack");
    a.fld(witem, pk, c.pick_k.0);
    a.if_null(witem, "ack");
    a.fld(b, pk, c.wset.pick_select);
    a.int(kk, k1);
    a.call(b, c.wset.drop, &[me, b, witem, kk]);
    a.if_false(b, "ack");
    // the slot's own identifier (eid is only its prefix)
    a.fld(s2, wslot, c.wset.ident);
    a.op(Opcode::Null { dst: wnb });
    a.op(Opcode::InstanceClosure {
        dst: ecb,
        fun: equip_cb,
        obj: witem,
    });
    if c.wset.net_equip.2 {
        a.op(Opcode::Null { dst: path });
        a.call(
            void,
            c.wset.net_equip.0,
            &[unit, s2, wprev, witem, wnb, path, ecb],
        );
    } else {
        a.call(
            void,
            c.wset.net_equip.0,
            &[unit, s2, wprev, witem, wnb, ecb],
        );
    }
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_equip");

    // verb: snap <name>  (Game.screenshot: the rendered 3D + 2D frame, taken by
    // the game itself, to <harness dir><name>.png; no window or screen access)
    verb(&mut a, s_snap, "not_snap", Some(k5));
    a.gg(res, s_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.gg(dir, dir_g);
    a.call(path, c.add, &[dir, s]);
    a.gg(s2, s_png);
    a.call(path, c.add, &[path, s2]);
    a.call(void, c.screenshot, &[g, path]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_snap");

    // verb: fiefdump  (writes <dir>fief.json)
    verb(&mut a, s_fiefdump, "not_fiefdump", None);
    a.call(void, fief_dump, &[seq, dir]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_fiefdump");

    // verb: fiefleave  (FiefCityWorld.leave(): deselect district or leave FiefMode)
    verb(&mut a, s_fiefleave, "not_fiefleave", None);
    a.gg(res, s_err_nowin);
    a.op(Opcode::Type {
        dst: ty,
        ty: c.fief.mode_window.1,
    });
    a.call(win, find, &[ty]);
    a.if_null(win, "fl_mode");
    a.op(Opcode::SafeCast {
        dst: f_win,
        src: win,
    });
    a.if_set(f_win, "fl_run");
    a.label("fl_mode");
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.call(ffief, c.fief.get_fief.0, &[gst]);
    a.if_null(ffief, "ack");
    a.call(mode, c.fief.fief_get_mode, &[ffief]);
    a.if_null(mode, "ack");
    a.gg(fm_cls, c.fief.mode_cls.0);
    a.call(b, c.base_check, &[fm_cls, mode]);
    a.if_false(b, "ack");
    a.op(Opcode::UnsafeCast {
        dst: fm_mode,
        src: mode,
    });
    a.fld(f_win, fm_mode, c.fief.mode_window.0);
    a.if_null(f_win, "ack");
    a.label("fl_run");
    a.call(void, c.fief.win_leave, &[f_win]);
    a.gg(res, s_ok);
    a.go("ack");
    a.label("not_fiefleave");

    // verb: fiefbuild <d> <s> [idx]  (slot.getValidPlaces()[idx] -> slot.buildPlace)
    verb(&mut a, s_fiefbuild, "not_fiefbuild", Some(k10));
    a.gg(res, s_err_args);
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(aid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s, c.substr, &[s, i, ni]);
    // s = "<s>" or "<s> <idx>"
    a.int(cnt, k0);
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k0);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "fb_no_idx",
    );
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(eid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s2, c.substr, &[s, i, ni]);
    a.call(ni, c.parse_int, &[s2]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: cnt, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.int(kk, k0);
    a.jmp(
        Opcode::JSLt {
            a: cnt,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.go("fb_run");
    a.label("fb_no_idx");
    a.fld(i, s, c.str_len);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.op(Opcode::Mov { dst: eid, src: s });
    a.label("fb_run");
    a.gg(res, s_err_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.call(ffief, c.fief.get_fief.0, &[gst]);
    a.if_null(ffief, "ack");
    a.fld(fcity, ffief, c.fief.fief_city.0);
    a.if_null(fcity, "ack");
    a.gg(res, s_err_nodist);
    a.call(list, c.fief.city_get_districts, &[fcity]);
    a.call(pe, fief_find, &[list, aid]);
    a.if_null(pe, "ack");
    a.op(Opcode::SafeCast {
        dst: fdist,
        src: pe,
    });
    a.if_null(fdist, "ack");
    a.gg(res, s_err_noslot);
    a.call(list, c.fief.district_get_slots, &[fdist]);
    a.call(pe, fief_find, &[list, eid]);
    a.if_null(pe, "ack");
    a.op(Opcode::SafeCast {
        dst: fslot,
        src: pe,
    });
    a.if_null(fslot, "ack");
    a.gg(res, s_err_novalid);
    a.call(list, c.fief.slot_valid_places, &[fslot]);
    a.if_null(list, "ack");
    a.fld(n, list, c.arr_len);
    a.jmp(
        Opcode::JSGte {
            a: cnt,
            b: n,
            offset: 0,
        },
        "ack",
    );
    a.fld(arr, list, c.arr_arr.0);
    a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: cnt,
    });
    a.gg(res, s_err_noentry);
    a.if_null(d, "ack");
    a.op(Opcode::ToVirtual {
        dst: fv_ent,
        src: d,
    });
    a.if_null(fv_ent, "ack");
    a.fld(fv_inf, fv_ent, c.fief.valid_inf.0);
    a.if_null(fv_inf, "ack");
    a.fld(s, fv_inf, c.fief.valid_inf_id);
    a.if_null(s, "ack");
    a.fld(s2, fv_ent, c.fief.valid_src);
    a.call(void, c.fief.slot_build_place, &[fslot, s, s2]);
    a.gg(s2, s_ok_sp);
    a.call(res, c.add, &[s2, s]);
    a.go("ack");
    a.label("not_fiefbuild");

    // verb: fieftax <d> <val>  (clamp to [0, getMaxTaxes()], setTaxes(val, null), updateEffects())
    verb(&mut a, s_fieftax, "not_fieftax", Some(k8));
    a.gg(res, s_err_args);
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(aid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s2, c.substr, &[s, i, ni]);
    a.call(ni, c.parse_int, &[s2]);
    a.if_null(ni, "ack");
    a.op(Opcode::SafeCast { dst: cnt, src: ni });
    a.op(Opcode::Null { dst: ni });
    a.gg(res, s_err_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.call(ffief, c.fief.get_fief.0, &[gst]);
    a.if_null(ffief, "ack");
    a.fld(fcity, ffief, c.fief.fief_city.0);
    a.if_null(fcity, "ack");
    a.gg(res, s_err_nodist);
    a.call(list, c.fief.city_get_districts, &[fcity]);
    a.call(pe, fief_find, &[list, aid]);
    a.if_null(pe, "ack");
    a.op(Opcode::SafeCast {
        dst: fdist,
        src: pe,
    });
    a.if_null(fdist, "ack");
    a.gg(res, s_err_nomain);
    a.call(fpd, c.fief.district_main_place.0, &[fdist]);
    a.if_null(fpd, "ack");
    a.call(n, c.fief.pd_max_taxes, &[fpd]);
    a.jmp(
        Opcode::JSLte {
            a: cnt,
            b: n,
            offset: 0,
        },
        "ft_min",
    );
    a.op(Opcode::Mov { dst: cnt, src: n });
    a.label("ft_min");
    a.int(kk, k0);
    a.jmp(
        Opcode::JSGte {
            a: cnt,
            b: kk,
            offset: 0,
        },
        "ft_set",
    );
    a.int(cnt, k0);
    a.label("ft_set");
    a.op(Opcode::Null { dst: ftcb });
    a.call(void, c.fief.pd_set_taxes.0, &[fpd, cnt, ftcb]);
    a.call(void, c.fief.fief_update_effects, &[ffief]);
    a.op(Opcode::ToDyn { dst: d, src: cnt });
    a.call(s, c.std_string, &[d]);
    a.gg(s2, s_ok_sp);
    a.call(res, c.add, &[s2, s]);
    a.go("ack");
    a.label("not_fieftax");

    // verb: fiefprod <d> <s> <itemId>  (pd.selectProdItem(itemId, 0, null), fief.updateEffects())
    verb(&mut a, s_fiefprod, "not_fiefprod", Some(k9));
    a.gg(res, s_err_args);
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(aid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s, c.substr, &[s, i, ni]);
    // s = "<s> <itemId>"
    a.gg(s2, s_sp);
    a.call(i, c.index_of, &[s, s2, ni]);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.int(kk, k0);
    a.op(Opcode::ToDyn { dst: ni, src: i });
    a.call(eid, c.substr, &[s, kk, ni]);
    a.op(Opcode::Null { dst: ni });
    a.op(Opcode::Incr { dst: i });
    a.call(s2, c.substr, &[s, i, ni]);
    a.fld(i, s2, c.str_len);
    a.int(kk, k1);
    a.jmp(
        Opcode::JSLt {
            a: i,
            b: kk,
            offset: 0,
        },
        "ack",
    );
    a.gg(res, s_err_nogame);
    a.gg(gcls, c.game_g);
    a.fld(g, gcls, c.game_inst);
    a.if_null(g, "ack");
    a.fld(gst, g, c.g.state);
    a.if_null(gst, "ack");
    a.call(ffief, c.fief.get_fief.0, &[gst]);
    a.if_null(ffief, "ack");
    a.fld(fcity, ffief, c.fief.fief_city.0);
    a.if_null(fcity, "ack");
    a.gg(res, s_err_nodist);
    a.call(list, c.fief.city_get_districts, &[fcity]);
    a.call(pe, fief_find, &[list, aid]);
    a.if_null(pe, "ack");
    a.op(Opcode::SafeCast {
        dst: fdist,
        src: pe,
    });
    a.if_null(fdist, "ack");
    a.gg(res, s_err_noslot);
    a.call(list, c.fief.district_get_slots, &[fdist]);
    a.call(pe, fief_find, &[list, eid]);
    a.if_null(pe, "ack");
    a.op(Opcode::SafeCast {
        dst: fslot,
        src: pe,
    });
    a.if_null(fslot, "ack");
    a.gg(res, s_err_noentry);
    a.fld(pl, fslot, c.fief.slot_place);
    a.if_null(pl, "ack");
    a.op(Opcode::Null { dst: unit });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Ref { dst: plref, src: b });
    a.call(d, c.fief.fief_get_data, &[ffief, unit, pl, plref]);
    a.gg(res, s_err_nomain);
    a.if_null(d, "ack");
    a.op(Opcode::SafeCast { dst: fpd, src: d });
    a.if_null(fpd, "ack");
    a.int(cnt, k0);
    a.op(Opcode::Null { dst: fpcb });
    a.call(void, c.fief.pd_select_prod.0, &[fpd, s2, cnt, fpcb]);
    a.call(void, c.fief.fief_update_effects, &[ffief]);
    a.gg(s, s_ok_sp);
    a.call(res, c.add, &[s, s2]);
    a.go("ack");
    a.label("not_fiefprod");

    // verb: dump
    verb(&mut a, s_dump, "ack", None);
    a.gg(j, s_open);
    let mut w = J {
        a,
        c,
        j,
        s: s2,
        t: path,
        u: res,
        f: jrep,
        d,
        n: 0,
    };
    w.cat(seq);
    // lobby: join code and players (title screen and game)
    w.lit(code, "\",\"lobby\":");
    w.a.gg(lcls, c.lobby.0);
    w.a.fld(lob, lcls, c.lobby.2);
    w.a.if_null(lob, "no_lobby");
    w.a.fld(lst, lob, c.lobby_state.0);
    w.a.if_null(lst, "no_lobby");
    w.lit(code, "{\"code\":");
    w.a.fld(s, lst, c.short_code);
    w.str_q(s);
    w.lit(code, ",\"players\":");
    w.a.fld(proxy, lst, c.lobby_players.0);
    w.a.op(Opcode::Null { dst: parr });
    w.a.if_null(proxy, "lob_p");
    w.a.fld(parr, proxy, c.proxy_array.0);
    w.a.label("lob_p");
    w.obj_q(parr);
    w.lit(code, "}");
    w.a.go("lobby_end");
    w.a.label("no_lobby");
    w.lit(code, "null");
    w.a.label("lobby_end");
    w.lit(code, ",\"codeCopy\":");
    w.a.gg(s, clipboard);
    w.str_q(s);
    w.lit(code, ",\"codeInput\":");
    w.a.op(Opcode::Null { dst: s });
    find_input(&mut w.a, "input_end");
    w.a.fld(s, text_input, content);
    w.a.label("input_end");
    w.str_q(s);
    w.lit(code, ",\"game\":");
    w.a.gg(gcls, c.game_g);
    w.a.fld(g, gcls, c.game_inst);
    w.a.if_set(g, "has_game");
    w.lit(code, "false}");
    w.a.go("write");
    w.a.label("has_game");
    w.lit(code, "true,\"mode\":");
    w.a.fld(mode, g, c.g.mode.0);
    w.obj_q(mode);
    for (name, f) in &c.g.bools {
        w.kv(code, name, g, *f, b);
    }
    w.lit(code, ",\"isMulti\":");
    w.a.call(b, c.g.get_is_multi, &[g]);
    w.val(b);
    w.lit(code, ",\"isCoopGame\":");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    // Game.get_isCoopGame reads state.players without a null check on state.
    w.a.fld(gst, g, c.g.state);
    w.a.if_null(gst, "icg_done");
    w.a.call(b, c.g.get_is_coop, &[g]);
    w.a.label("icg_done");
    w.val(b);
    w.lit(code, ",\"playersReady\":");
    w.a.int(i, k0);
    w.a.fld(list, g, c.g.players_ready);
    w.a.if_null(list, "pr_null");
    w.a.fld(i, list, c.arr_len);
    w.a.label("pr_null");
    w.val(i);
    w.lit(code, ",\"host\":");
    w.a.fld(host, g, c.g.host.0);
    w.obj_q(host);
    w.lit(code, ",\"me\":");
    w.a.fld(me, g, c.g.me.0);
    w.player(code, me, s);
    // this machine's own lock and every connected locked player as it sees them
    w.lit(code, ",\"meLock\":");
    w.a.op(Opcode::Null { dst: lk });
    w.a.if_null(me, "melock_q");
    w.a.fld(lk, me, c.bp_locked.0);
    w.a.label("melock_q");
    w.obj_q(lk);
    w.lit(code, ",\"pos\":");
    w.a.if_set(me, "has_pos");
    w.lit(code, "null");
    w.a.go("pos_end");
    w.a.label("has_pos");
    w.lit(code, "[");
    w.a.fld(fl, me, c.bp_xy.0);
    w.val(fl);
    w.lit(code, ",");
    w.a.fld(fl, me, c.bp_xy.1);
    w.val(fl);
    w.lit(code, "]");
    w.a.label("pos_end");
    w.lit(code, ",\"locked\":");
    w.a.op(Opcode::Null { dst: list });
    // Game.getPlayerLocked reads state.players and filters it without null checks.
    w.a.fld(gst, g, c.g.state);
    w.a.if_null(gst, "locked_q");
    w.a.fld(proxy, gst, c.state_players);
    w.a.if_null(proxy, "locked_q");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    w.a.call(list, c.get_locked, &[g, b]);
    w.a.label("locked_q");
    w.obj_q(list);
    // the place's parked activity workers (element -> worker entry)
    w.lit(code, ",\"au\":");
    w.a.op(Opcode::Null { dst: aum });
    w.a.fld(mode, g, c.g.mode.0);
    w.a.if_null(mode, "au_q");
    w.a.gg(pvc, c.pv_cls.0);
    w.a.call(b, c.base_check, &[pvc, mode]);
    w.a.if_false(b, "au_q");
    w.a.op(Opcode::UnsafeCast {
        dst: pvv,
        src: mode,
    });
    w.a.fld(aum, pvv, c.pv_units.0);
    w.a.label("au_q");
    w.obj_q(aum);
    // the current place: id, its parent's id, the region kind getRegion gives
    // (the region whose script globals the place's element scripts see)
    w.lit(code, ",\"place\":");
    w.a.op(Opcode::Null { dst: plref });
    w.a.call(pl, c.place.cur, &[g, plref]);
    w.a.if_set(pl, "has_place");
    w.lit(code, "null");
    w.a.go("place_end");
    w.a.label("has_place");
    w.lit(code, "{\"id\":");
    w.a.fld(s, pl, c.place.id);
    w.str_q(s);
    w.lit(code, ",\"parent\":");
    w.a.fld(pl2, pl, c.place.parent);
    w.a.op(Opcode::Null { dst: s });
    w.a.if_null(pl2, "place_par");
    w.a.fld(s, pl2, c.place.id);
    w.a.label("place_par");
    w.str_q(s);
    w.lit(code, ",\"region\":");
    w.a.call(reg, c.place.region, &[pl]);
    w.a.op(Opcode::Null { dst: s });
    w.a.if_null(reg, "place_reg");
    w.a.fld(s, reg, c.place.kind);
    w.a.label("place_reg");
    w.str_q(s);
    w.lit(code, "}");
    w.a.label("place_end");
    // party fatigue: the synced Simulation.tiredness and the HUD gauge's value
    w.lit(code, ",\"tired\":");
    w.a.fld(gst, g, c.g.state);
    w.a.if_null(gst, "no_tired");
    w.a.call(simu, c.get_simu.0, &[gst]);
    w.a.if_null(simu, "no_tired");
    w.a.fld(fl, simu, c.simu_tired);
    w.val(fl);
    w.a.go("tired_end");
    w.a.label("no_tired");
    w.lit(code, "null");
    w.a.label("tired_end");
    w.lit(code, ",\"hudTired\":");
    w.a.fld(gui, g, c.game_ui.0);
    w.a.if_null(gui, "no_htired");
    w.a.fld(rhud, gui, c.region_hud.0);
    w.a.if_null(rhud, "no_htired");
    w.a.fld(pbar, rhud, c.hud_tired.0);
    w.a.if_null(pbar, "no_htired");
    w.a.fld(fl, pbar, c.pb_value);
    w.val(fl);
    w.a.go("htired_end");
    w.a.label("no_htired");
    w.lit(code, "null");
    w.a.label("htired_end");
    // the local player's own inventory: item stack count
    w.lit(code, ",\"items\":");
    w.a.if_null(me, "no_items");
    w.a.fld(inv, me, c.player_inv);
    w.a.if_null(inv, "no_items");
    w.a.call(list, c.all_items, &[inv]);
    w.a.if_null(list, "no_items");
    w.a.fld(n, list, c.arr_len);
    w.val(n);
    w.a.go("items_end");
    w.a.label("no_items");
    w.lit(code, "null");
    w.a.label("items_end");
    // party krowns: GameState.get_inventory().get_gold()
    w.lit(code, ",\"gold\":");
    w.a.if_null(gst, "no_gold");
    w.a.call(glinv, c.global_inv.0, &[gst]);
    w.a.if_null(glinv, "no_gold");
    w.a.call(n, c.global_inv.2, &[glinv]);
    w.val(n);
    w.a.go("gold_end");
    w.a.label("no_gold");
    w.lit(code, "null");
    w.a.label("gold_end");
    // battle: whose turn, and that unit's skills as this machine sees them
    w.lit(code, ",\"battle\":");
    w.a.fld(battle, g, c.g.battle);
    w.a.if_set(battle, "has_battle");
    w.lit(code, "null");
    w.a.go("units");
    w.a.label("has_battle");
    w.lit(code, "{\"isPlayerTurn\":");
    w.a.fld(b, battle, c.battle_player_turn);
    w.val(b);
    // the camera (Std.string of battle.state.camera) and the mouse drag mode
    w.lit(code, ",\"camera\":");
    w.a.op(Opcode::Null { dst: cam });
    w.a.fld(bst, battle, c.battle_state.0);
    w.a.if_null(bst, "cam_q");
    w.a.fld(cam, bst, c.state_camera.0);
    w.a.label("cam_q");
    w.obj_q(cam);
    w.lit(code, ",\"dragMode\":");
    w.a.fld(drg, battle, c.battle_drag.0);
    w.obj_q(drg);
    // the skill bar pages as shown: skill id per slot (null = empty slot)
    w.lit(code, ",\"sbar\":");
    w.a.fld(sbar, battle, c.battle_sbar.0);
    w.a.if_null(sbar, "sb_none");
    w.a.fld(list, sbar, c.sb_layout);
    w.a.if_null(list, "sb_none");
    w.lit(code, "{\"idx\":");
    w.a.fld(sbm, sbar, c.sb_cur);
    w.val(sbm);
    w.lit(code, ",\"pages\":[");
    w.a.fld(n, list, c.arr_len);
    w.a.int(ix, k0);
    w.a.loop_head("sbp_loop");
    w.a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "sbp_end",
    );
    w.a.int(kk, k0);
    w.a.jmp(
        Opcode::JEq {
            a: ix,
            b: kk,
            offset: 0,
        },
        "sbp_first",
    );
    w.lit(code, ",");
    w.a.label("sbp_first");
    w.a.fld(arr, list, c.arr_arr.0);
    w.a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    w.a.op(Opcode::Incr { dst: ix });
    w.a.op(Opcode::SafeCast {
        dst: sbpage,
        src: d,
    });
    w.lit(code, "[");
    w.a.if_null(sbpage, "sbs_end");
    w.a.fld(sbm, sbpage, c.arr_len);
    w.a.int(sbj, k0);
    w.a.loop_head("sbs_loop");
    w.a.jmp(
        Opcode::JSGte {
            a: sbj,
            b: sbm,
            offset: 0,
        },
        "sbs_end",
    );
    w.a.int(kk, k0);
    w.a.jmp(
        Opcode::JEq {
            a: sbj,
            b: kk,
            offset: 0,
        },
        "sbs_first",
    );
    w.lit(code, ",");
    w.a.label("sbs_first");
    w.a.fld(sbarr, sbpage, c.arr_arr.0);
    w.a.op(Opcode::GetArray {
        dst: d,
        array: sbarr,
        index: sbj,
    });
    w.a.op(Opcode::Incr { dst: sbj });
    w.a.op(Opcode::Null { dst: s });
    w.a.op(Opcode::SafeCast {
        dst: sbicon,
        src: d,
    });
    w.a.if_null(sbicon, "sbs_q");
    w.a.fld(skill, sbicon, c.icon_skill);
    w.a.if_null(skill, "sbs_q");
    w.a.fld(s, skill, c.skill_id);
    w.a.label("sbs_q");
    w.str_q(s);
    w.a.go("sbs_loop");
    w.a.label("sbs_end");
    w.lit(code, "]");
    w.a.go("sbp_loop");
    w.a.label("sbp_end");
    w.lit(code, "]}");
    w.a.go("sb_end");
    w.a.label("sb_none");
    w.lit(code, "null");
    w.a.label("sb_end");
    w.lit(code, ",\"currentUnit\":");
    w.a.fld(bu, battle, c.battle_cur);
    w.a.if_null(bu, "no_cur");
    w.a.fld(unit, bu, c.bunit_data);
    w.a.if_null(unit, "no_cur");
    w.lit(code, "{\"name\":");
    w.a.fld(s, unit, c.unit_name);
    w.str_q(s);
    w.lit(code, ",\"owner\":");
    w.a.fld(owner, unit, c.unit_owner.0);
    w.player(code, owner, s);
    w.connected(code, owner, b);
    w.lit(code, ",\"apSkillPlayed\":");
    w.a.fld(proxy, bu, c.bunit_played);
    w.a.op(Opcode::Null { dst: parr });
    w.a.if_null(proxy, "cur_p");
    w.a.fld(parr, proxy, c.proxy_array.0);
    w.a.label("cur_p");
    w.obj_q(parr);
    // shield_total: the HUD shield counter's value and what it is computed from
    w.lit(code, ",\"shield\":");
    w.a.fld(shud, bu, c.shield.hud.0);
    w.a.if_null(shud, "sh_none");
    w.a.fld(sbars, shud, c.shield.bars.0);
    w.a.if_null(sbars, "sh_open");
    w.a.call(sscene, c.shield.get_scene.0, &[sbars]);
    w.a.if_set(sscene, "sh_sync");
    // a closed hud has no (or unsynced) bars: open it as a hover does
    w.a.label("sh_open");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    w.a.op(Opcode::Bool {
        dst: isn,
        value: ValBool(false),
    });
    w.a.call(void, c.shield.show, &[shud, b, isn]);
    w.a.fld(sbars, shud, c.shield.bars.0);
    w.a.if_null(sbars, "sh_none");
    w.a.call(sscene, c.shield.get_scene.0, &[sbars]);
    w.a.if_null(sscene, "sh_bars");
    // this frame's HealthBars.sync (shield_total's value), then read it
    w.a.label("sh_sync");
    w.a.fld(sctx, sscene, c.shield.scene_ctx.0);
    w.a.if_null(sctx, "sh_bars");
    w.a.call(void, c.shield.sync, &[sbars, sctx]);
    w.a.label("sh_bars");
    w.a.fld(sctr, sbars, c.shield.guard.0);
    w.a.if_null(sctr, "sh_none");
    w.a.fld(sval, sctr, c.shield.value.0);
    w.val(sval);
    // the number itself shown (tf.visible, shield_total's rebuild test in sync)
    w.lit(code, ",\"shieldShown\":");
    w.a.fld(stf, sctr, c.shield.tf.0);
    w.a.if_null(stf, "sh_none");
    w.a.fld(b, stf, c.shield.visible);
    w.val(b);
    w.a.go("sh_end");
    w.a.label("sh_none");
    w.lit(code, "null");
    w.a.label("sh_end");
    w.lit(code, ",\"guard\":");
    w.a.call(sgv, c.shield.get_guard.0, &[bu]);
    w.val(sgv);
    w.a.fld(sst, bu, c.shield.stats.0);
    w.a.if_null(sst, "sh_st");
    w.lit(code, ",\"taken\":");
    w.a.call(i, c.shield.taken, &[sst]);
    w.val(i);
    w.lit(code, ",\"reduce\":");
    w.a.call(i, c.shield.reduce, &[sst]);
    w.val(i);
    w.a.label("sh_st");
    w.lit(code, ",\"skills\":[");
    w.a.call(list, c.active_skills, &[bu]);
    w.a.if_null(list, "skills_end");
    w.a.fld(n, list, c.arr_len);
    w.a.fld(arr, list, c.arr_arr.0);
    w.a.int(ix, k0);
    w.a.loop_head("skills_loop");
    w.a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "skills_end",
    );
    w.a.int(kk, k0);
    w.a.jmp(
        Opcode::JEq {
            a: ix,
            b: kk,
            offset: 0,
        },
        "skill_first",
    );
    w.lit(code, ",");
    w.a.label("skill_first");
    w.a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    w.a.op(Opcode::Incr { dst: ix });
    w.a.op(Opcode::ToVirtual { dst: skill, src: d });
    w.a.if_null(skill, "dsk_resolved");
    w.a.if_null(unit, "dsk_resolved");
    w.a.call(skill, c.get_switched_skill, &[unit, skill]);
    w.a.label("dsk_resolved");
    w.lit(code, "{\"id\":");
    w.a.op(Opcode::Null { dst: s });
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    w.a.if_null(skill, "dsk_emit");
    w.a.fld(s, skill, c.skill_id);
    w.a.fld(i, skill, c.skill_mode);
    w.a.int(kk, k9);
    w.a.jmp(
        Opcode::JEq {
            a: i,
            b: kk,
            offset: 0,
        },
        "dsk_emit",
    );
    w.a.call(b, c.can_use, &[bu, skill]);
    w.a.label("dsk_emit");
    w.str_q(s);
    w.lit(code, ",\"ok\":");
    w.val(b);
    w.lit(code, "}");
    w.a.go("skills_loop");
    w.a.label("skills_end");
    w.lit(code, "]}}");
    w.a.go("units");
    w.a.label("no_cur");
    w.lit(code, "null}");
    // the army: name, owner (connected), aptitude points
    w.a.label("units");
    w.lit(code, ",\"army\":[");
    w.a.fld(gst, g, c.g.state);
    w.a.if_null(gst, "army_end");
    w.a.fld(proxy, gst, c.state_players);
    w.a.if_null(proxy, "army_end");
    // GameState.getUnits: every player's allUnits (a client's `army` can be empty)
    w.a.op(Opcode::Null { dst: rf });
    w.a.call(list, c.get_units, &[gst, rf]);
    w.a.if_null(list, "army_end");
    w.a.fld(n, list, c.arr_len);
    w.a.fld(arr, list, c.arr_arr.0);
    w.a.int(ix, k0);
    w.a.loop_head("army_loop");
    w.a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "army_end",
    );
    w.a.int(kk, k0);
    w.a.jmp(
        Opcode::JEq {
            a: ix,
            b: kk,
            offset: 0,
        },
        "first",
    );
    w.lit(code, ",");
    w.a.label("first");
    w.a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    w.a.op(Opcode::SafeCast { dst: unit, src: d });
    w.lit(code, "{\"name\":");
    w.a.fld(s, unit, c.unit_name);
    w.str_q(s);
    w.lit(code, ",\"owner\":");
    w.a.fld(owner, unit, c.unit_owner.0);
    w.player(code, owner, s);
    w.connected(code, owner, b);
    w.kv(code, "aptitudePoints", unit, c.unit_ap, i);
    w.lit(code, ",\"weapon\":");
    w.a.fld(uw, unit, c.unit_weapon.0);
    w.obj_q(uw);
    // weapon_set: the second set, the offhand, the equip slots (identifier + allowed types)
    w.lit(code, ",\"weapon2\":");
    w.a.fld(wl2, unit, c.wset.weapon2.0);
    w.obj_q(wl2);
    w.lit(code, ",\"left\":");
    w.a.fld(wl3, unit, c.wset.left.0);
    w.obj_q(wl3);
    w.lit(code, ",\"slots\":");
    if let Some((wucd, wrb)) = wslots_extra {
        w.a.op(Opcode::Null { dst: wucd });
        w.a.op(Opcode::Null { dst: wrb });
        w.a.call(list2, c.wset.slots.0, &[unit, wucd, wrb]);
    } else {
        w.a.call(list2, c.wset.slots.0, &[unit]);
    }
    w.obj_q(list2);
    w.lit(code, "}");
    w.a.op(Opcode::Incr { dst: ix });
    w.a.go("army_loop");
    w.a.label("army_end");
    // the co-op chest panel of the inventory side panel: screen rect
    w.lit(code, "],\"chest\":");
    w.a.fld(gui, g, c.game_ui.0);
    w.a.if_null(gui, "no_chest");
    w.a.fld(ginv, gui, c.game_inv.0);
    w.a.if_null(ginv, "no_chest");
    w.a.fld(chest, ginv, c.chest_inv.0);
    w.a.if_null(chest, "no_chest");
    w.lit(code, "{\"visible\":");
    w.a.fld(b, chest, c.obj_visible);
    w.val(b);
    w.kv(code, "x", chest, c.obj_abs.0, fl);
    w.kv(code, "y", chest, c.obj_abs.1, fl);
    w.kv(code, "w", chest, c.flow_size.0, fl);
    w.kv(code, "h", chest, c.flow_size.1, fl);
    w.lit(code, "}");
    w.a.go("chest_end");
    w.a.label("no_chest");
    w.lit(code, "null");
    w.a.label("chest_end");
    // the HUD bottom bar (a panel resize stops above it): visible, top
    w.lit(code, ",\"hudbar\":");
    w.a.fld(gui, g, c.game_ui.0);
    w.a.if_null(gui, "no_bar");
    w.a.fld(hbar, gui, c.ui_bar.0);
    w.a.if_null(hbar, "no_bar");
    w.lit(code, "{\"visible\":");
    w.a.fld(b, hbar, c.obj_visible);
    w.val(b);
    w.kv(code, "y", hbar, c.obj_abs.1, fl);
    w.lit(code, "}");
    w.a.go("bar_end");
    w.a.label("no_bar");
    w.lit(code, "null");
    w.a.label("bar_end");
    // open windows (Std.string of globalUI.windows / mode.windows) and the
    // inventory panel's visibility: what a mode switch or a dialog closes
    w.lit(code, ",\"gwins\":");
    w.a.fld(gwui, g, c.global_ui.0);
    w.a.op(Opcode::Null { dst: list });
    w.a.if_null(gwui, "gw_q");
    w.a.fld(list, gwui, c.windows);
    w.a.label("gw_q");
    w.obj_q(list);
    w.lit(code, ",\"mwins\":");
    w.a.fld(mode, g, c.g.mode.0);
    w.a.op(Opcode::Null { dst: list });
    w.a.if_null(mode, "mw_q");
    w.a.fld(list, mode, c.windows);
    w.a.label("mw_q");
    w.obj_q(list);
    // mvis / gvis, in mwins / gwins order: the window is on screen (visible,
    // in a scene, and its windowRoot with every parent visible)
    for (key, global) in [(",\"mvis\":[", false), (",\"gvis\":[", true)] {
        let (lp, lend, first, walk, show, hid, next) = (
            lbl("wv_loop", &mut w.n),
            lbl("wv_end", &mut w.n),
            lbl("wv_first", &mut w.n),
            lbl("wv_walk", &mut w.n),
            lbl("wv_show", &mut w.n),
            lbl("wv_hid", &mut w.n),
            lbl("wv_next", &mut w.n),
        );
        w.lit(code, key);
        w.a.op(Opcode::Null { dst: list });
        if global {
            w.a.fld(gwui, g, c.global_ui.0);
            w.a.if_null(gwui, lend);
            w.a.fld(list, gwui, c.windows);
        } else {
            w.a.fld(mode, g, c.g.mode.0);
            w.a.if_null(mode, lend);
            w.a.fld(list, mode, c.windows);
        }
        w.a.if_null(list, lend);
        w.a.fld(n, list, c.arr_len);
        w.a.fld(arr, list, c.arr_arr.0);
        w.a.int(ix, k0);
        w.a.loop_head(lp);
        w.a.jmp(
            Opcode::JSGte {
                a: ix,
                b: n,
                offset: 0,
            },
            lend,
        );
        w.a.int(kk, k0);
        w.a.jmp(
            Opcode::JEq {
                a: ix,
                b: kk,
                offset: 0,
            },
            first,
        );
        w.lit(code, ",");
        w.a.label(first);
        w.a.op(Opcode::GetArray {
            dst: d,
            array: arr,
            index: ix,
        });
        w.a.op(Opcode::SafeCast { dst: wn, src: d });
        w.a.if_null(wn, hid);
        w.a.fld(b, wn, c.obj_visible);
        w.a.jmp(Opcode::JFalse { cond: b, offset: 0 }, hid);
        w.a.op(Opcode::SafeCast { dst: ob, src: d });
        w.a.call(sc, c.get_scene.0, &[ob]);
        w.a.if_null(sc, hid);
        w.a.fld(wrt, wn, c.win_root.0);
        w.a.if_null(wrt, show);
        w.a.op(Opcode::SafeCast { dst: ob, src: wrt });
        w.a.loop_head(walk);
        w.a.if_null(ob, show);
        w.a.fld(b, ob, c.obj_visible);
        w.a.jmp(Opcode::JFalse { cond: b, offset: 0 }, hid);
        w.a.fld(ob, ob, c.obj_parent);
        w.a.go(walk);
        w.a.label(show);
        w.lit(code, "true");
        w.a.go(next);
        w.a.label(hid);
        w.lit(code, "false");
        w.a.label(next);
        w.a.op(Opcode::Incr { dst: ix });
        w.a.go(lp);
        w.a.label(lend);
        w.lit(code, "]");
    }
    // the open UpgradeConverter: networked (the host's window or its copy) or
    // local to this machine, the selected item, cost, Upgrade enabled, slots
    w.lit(code, ",\"upg\":");
    w.a.op(Opcode::Type {
        dst: ty,
        ty: c.upg.t,
    });
    w.a.call(win, find, &[ty]);
    w.a.if_null(win, "up_none");
    w.a.op(Opcode::SafeCast { dst: upw, src: win });
    w.lit(code, "{\"net\":");
    w.a.fld(upho, upw, c.upg.host.0);
    w.a.if_null(upho, "up_local");
    w.lit(code, "true");
    w.a.go("up_sel");
    w.a.label("up_local");
    w.lit(code, "false");
    w.a.label("up_sel");
    w.lit(code, ",\"sel\":");
    w.a.fld(witem, upw, c.upg.sel);
    w.a.op(Opcode::Null { dst: s });
    w.a.if_null(witem, "up_selq");
    w.a.fld(s, witem, c.wset.kind);
    w.a.label("up_selq");
    w.str_q(s);
    // the selected item as "item:uid:level": its object can differ from the
    // inventory's
    w.lit(code, ",\"selItem\":\"");
    w.a.if_null(witem, "up_si");
    w.a.op(Opcode::Mov { dst: d, src: witem });
    w.a.call(s2, c.std_string, &[d]);
    w.cat(s2);
    w.lit(code, ":");
    w.a.call(lvq, c.upg.to_quality.0, &[witem]);
    w.a.if_null(lvq, "up_si");
    w.a.call(ni, c.upg.level, &[lvq]);
    w.a.op(Opcode::Mov { dst: d, src: ni });
    w.a.call(s2, c.std_string, &[d]);
    w.cat(s2);
    w.a.label("up_si");
    w.lit(code, "\"");
    w.kv(code, "cost", upw, c.upg.cost, i);
    w.lit(code, ",\"btn\":");
    w.a.fld(upel, upw, c.upg.btn.0);
    w.a.op(Opcode::Null { dst: upd });
    w.a.if_null(upel, "up_btnq");
    w.a.fld(b, upel, c.upg.enable);
    w.a.op(Opcode::ToDyn { dst: upd, src: b });
    w.a.label("up_btnq");
    w.a.call(s2, c.std_string, &[upd]);
    w.cat(s2);
    w.lit(code, ",\"slots\":");
    w.a.int(n, k0);
    w.a.fld(upl, upw, c.upg.left.0);
    w.a.if_null(upl, "up_n");
    w.a.fld(list, upl, c.upg.slots);
    w.a.if_null(list, "up_n");
    w.a.fld(n, list, c.arr_len);
    w.a.label("up_n");
    w.val(n);
    w.lit(code, "}");
    w.a.go("up_end");
    w.a.label("up_none");
    w.lit(code, "null");
    w.a.label("up_end");
    // Game.globalEvent's pending callbacks (a ping: its 3 s removal and its
    // blink) and, in battle, the battle world's children (a ping square is one)
    w.lit(code, ",\"gev\":");
    w.a.int(n, k0);
    w.a.fld(pev, g, c.upg.gev.0);
    w.a.if_null(pev, "gev_n");
    w.a.fld(list, pev, c.upg.gev_list);
    w.a.if_null(list, "gev_n");
    w.a.fld(n, list, c.arr_len);
    w.a.label("gev_n");
    w.val(n);
    w.lit(code, ",\"bkids\":");
    w.a.int(n, k0);
    w.a.fld(battle, g, c.g.battle);
    w.a.if_null(battle, "bk_n");
    w.a.fld(pwo, battle, c.upg.world.0);
    w.a.if_null(pwo, "bk_n");
    w.a.fld(list, pwo, c.upg.kids);
    w.a.if_null(list, "bk_n");
    w.a.fld(n, list, c.arr_len);
    w.a.label("bk_n");
    w.val(n);
    // the open NinePuzzle's tiles: x, y of each 3D tile (a move shows here)
    w.lit(code, ",\"np\":");
    w.a.op(Opcode::Type {
        dst: ty,
        ty: c.np.t,
    });
    w.a.call(win, find, &[ty]);
    w.a.if_null(win, "np_none");
    w.a.op(Opcode::SafeCast { dst: npw, src: win });
    w.a.fld(list, npw, c.np.tiles);
    w.a.if_null(list, "np_none");
    w.lit(code, "[");
    w.a.fld(n, list, c.arr_len);
    w.a.fld(arr, list, c.arr_arr.0);
    w.a.int(ix, k0);
    w.a.loop_head("np_lp");
    w.a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "np_lend",
    );
    w.a.int(kk, k0);
    w.a.jmp(
        Opcode::JEq {
            a: ix,
            b: kk,
            offset: 0,
        },
        "np_first",
    );
    w.lit(code, ",");
    w.a.label("np_first");
    w.a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    w.a.op(Opcode::SafeCast { dst: o3, src: d });
    w.a.if_null(o3, "np_null");
    w.a.fld(fl, o3, c.np.o3_xy.0);
    w.val(fl);
    w.lit(code, ",");
    w.a.fld(fl, o3, c.np.o3_xy.1);
    w.val(fl);
    w.a.go("np_next");
    w.a.label("np_null");
    w.lit(code, "null,null");
    w.a.label("np_next");
    w.a.op(Opcode::Incr { dst: ix });
    w.a.go("np_lp");
    w.a.label("np_lend");
    w.lit(code, "]");
    w.a.go("np_end");
    w.a.label("np_none");
    w.lit(code, "null");
    w.a.label("np_end");
    // the slot `sdrag` pushed (still in a scene, still pushed) and the
    // dragged element of globalUI / the mode (a drag in progress)
    w.lit(code, ",\"sdrag\":");
    w.a.gg(sdel, g_sd);
    w.a.if_null(sdel, "sdd_none");
    w.lit(code, "{\"alloc\":");
    w.a.fld(b, sdel, c.sdrag.allocated);
    w.val(b);
    w.lit(code, ",\"pushed\":");
    w.a.fld(b, sdel, c.sdrag.pushed);
    w.val(b);
    w.lit(code, "}");
    w.a.go("sdd_end");
    w.a.label("sdd_none");
    w.lit(code, "null");
    w.a.label("sdd_end");
    w.lit(code, ",\"drag\":[");
    w.a.op(Opcode::Null { dst: sdel });
    w.a.fld(gwui, g, c.global_ui.0);
    w.a.if_null(gwui, "dg_g");
    w.a.fld(sdel, gwui, c.sdrag.drag_el);
    w.a.label("dg_g");
    w.obj_q(sdel);
    w.lit(code, ",");
    w.a.op(Opcode::Null { dst: sdel });
    w.a.fld(mode, g, c.g.mode.0);
    w.a.if_null(mode, "dg_m");
    w.a.fld(sdel, mode, c.sdrag.drag_el);
    w.a.label("dg_m");
    w.obj_q(sdel);
    w.lit(code, "]");
    // the open LockPick / NinePuzzle: windowRoot shown, its full-window input
    // catcher (size, propagateEvents), its activity's chooseUnit Interactive
    // and saved camera (a watcher's view to restore)
    w.lit(code, ",\"aw\":");
    for (k, (t, act_f)) in wt.wins.iter().enumerate() {
        let (wr, skip) = ([ww0, ww1][k], ["aw_n0", "aw_n1"][k]);
        w.a.op(Opcode::Type { dst: ty, ty: *t });
        w.a.call(win, find, &[ty]);
        w.a.if_null(win, skip);
        w.a.op(Opcode::SafeCast { dst: wr, src: win });
        w.a.fld(wact, wr, *act_f);
        w.a.go("aw_got");
        w.a.label(skip);
    }
    w.lit(code, "null");
    w.a.go("aw_end");
    w.a.label("aw_got");
    w.lit(code, "{\"cls\":");
    w.obj_q(win);
    w.lit(code, ",\"vis\":");
    w.a.fld(wroot, win, wt.root.0);
    w.a.if_null(wroot, "aw_nr");
    w.a.fld(b, wroot, c.obj_visible);
    w.val(b);
    w.a.fld(wint, wroot, wt.inter.0);
    w.a.if_null(wint, "aw_ni");
    w.kv(code, "iw", wint, wt.iw, fl);
    w.kv(code, "ih", wint, wt.ih, fl);
    w.kv(code, "prop", wint, wt.prop, b);
    w.a.go("aw_ni");
    w.a.label("aw_nr");
    w.lit(code, "null");
    w.a.label("aw_ni");
    w.lit(code, ",\"actInt\":");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    w.a.if_null(wact, "aw_ai");
    w.a.fld(wai, wact, wt.a_int.0);
    w.a.if_null(wai, "aw_ai");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    w.a.label("aw_ai");
    w.val(b);
    w.lit(code, ",\"camSave\":");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    w.a.if_null(wact, "aw_cs");
    w.a.fld(wcs, wact, wt.a_cam.0);
    w.a.if_null(wcs, "aw_cs");
    w.a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    w.a.label("aw_cs");
    w.val(b);
    w.lit(code, "}");
    w.a.label("aw_end");
    w.lit(code, ",\"invVisible\":");
    w.a.fld(gui, g, c.game_ui.0);
    w.a.if_null(gui, "no_invp");
    w.a.fld(ginv, gui, c.game_inv.0);
    w.a.if_null(ginv, "no_invp");
    w.a.fld(invp, ginv, c.inv_panel.0);
    w.a.if_null(invp, "no_invp");
    w.a.fld(b, invp, c.obj_visible);
    w.val(b);
    // its screen rect (a dragged spot under the HUD bar, issue #12)
    w.lit(code, ",\"invPanel\":{\"x\":");
    w.a.fld(fl, invp, c.obj_abs.0);
    w.val(fl);
    w.kv(code, "y", invp, c.obj_abs.1, fl);
    w.kv(code, "w", invp, c.flow_size.0, fl);
    w.kv(code, "h", invp, c.flow_size.1, fl);
    w.lit(code, "}");
    w.a.go("invp_end");
    w.a.label("no_invp");
    w.lit(code, "null");
    w.a.label("invp_end");
    // the own inventory's and the chest's scroll areas: scroll, content /
    // viewport height, alignment, their children's y (scrollbar / grid)
    for (key, field) in [
        (",\"invc\":", c.inv_content.0),
        (",\"chestc\":", c.chest_content),
    ] {
        let (none, vnull, vend, lp, lend, first, end) = (
            lbl("sa_none", &mut w.n),
            lbl("sa_vnull", &mut w.n),
            lbl("sa_vend", &mut w.n),
            lbl("sa_loop", &mut w.n),
            lbl("sa_lend", &mut w.n),
            lbl("sa_first", &mut w.n),
            lbl("sa_end", &mut w.n),
        );
        w.lit(code, key);
        w.a.fld(gui, g, c.game_ui.0);
        w.a.if_null(gui, none);
        w.a.fld(ginv, gui, c.game_inv.0);
        w.a.if_null(ginv, none);
        w.a.fld(icr, ginv, field);
        w.a.if_null(icr, none);
        w.lit(code, "{\"scroll\":");
        w.a.fld(fl, icr, c.flow_scroll);
        w.val(fl);
        w.kv(code, "ch", icr, c.flow_content_h, fl);
        w.kv(code, "h", icr, c.flow_size.1, fl);
        w.lit(code, ",\"va\":");
        w.a.fld(va, icr, c.flow_va.0);
        w.a.if_null(va, vnull);
        w.a.op(Opcode::EnumIndex { dst: i, value: va });
        w.val(i);
        w.a.go(vend);
        w.a.label(vnull);
        w.lit(code, "null");
        w.a.label(vend);
        w.a.op(Opcode::Label);
        w.lit(code, ",\"ys\":[");
        w.a.fld(list, icr, c.obj_children);
        w.a.if_null(list, lend);
        w.a.fld(n, list, c.arr_len);
        w.a.fld(arr, list, c.arr_arr.0);
        w.a.int(ix, k0);
        w.a.loop_head(lp);
        w.a.jmp(
            Opcode::JSGte {
                a: ix,
                b: n,
                offset: 0,
            },
            lend,
        );
        w.a.int(kk, k0);
        w.a.jmp(
            Opcode::JEq {
                a: ix,
                b: kk,
                offset: 0,
            },
            first,
        );
        w.lit(code, ",");
        w.a.label(first);
        w.a.op(Opcode::GetArray {
            dst: d,
            array: arr,
            index: ix,
        });
        w.a.op(Opcode::SafeCast { dst: ob, src: d });
        w.a.fld(fl, ob, c.obj_y);
        w.val(fl);
        w.a.op(Opcode::Incr { dst: ix });
        w.a.go(lp);
        w.a.label(lend);
        w.lit(code, "]}");
        w.a.go(end);
        w.a.label(none);
        w.lit(code, "null");
        w.a.label(end);
        w.a.op(Opcode::Label);
    }
    // item stacks (Std.string): the own inventory, the chest panel's
    // inventory, the hand (netPickItem k and count)
    w.lit(code, ",\"inv\":");
    w.a.op(Opcode::Null { dst: list });
    w.a.fld(me, g, c.g.me.0);
    w.a.if_null(me, "inv_q");
    w.a.fld(inv, me, c.player_inv);
    w.a.if_null(inv, "inv_q");
    w.a.call(list, c.all_items, &[inv]);
    w.a.label("inv_q");
    w.obj_q(list);
    w.lit(code, ",\"chestItems\":");
    w.a.op(Opcode::Null { dst: list });
    w.a.fld(gui, g, c.game_ui.0);
    w.a.if_null(gui, "ci_q");
    w.a.fld(ginv, gui, c.game_inv.0);
    w.a.if_null(ginv, "ci_q");
    w.a.fld(icr, ginv, c.chest_content);
    w.a.if_null(icr, "ci_q");
    w.a.call(uinv, c.get_inventory, &[icr]);
    w.a.if_null(uinv, "ci_q");
    w.a.fld(inv, uinv, c.uinv_inv);
    w.a.if_null(inv, "ci_q");
    w.a.call(list, c.all_items, &[inv]);
    w.a.label("ci_q");
    w.obj_q(list);
    w.lit(code, ",\"hand\":");
    w.a.op(Opcode::Null { dst: hk });
    w.a.int(i, k0);
    w.a.fld(me, g, c.g.me.0);
    w.a.if_null(me, "hand_q");
    w.a.fld(pk, me, c.pick.0);
    w.a.if_null(pk, "hand_q");
    w.a.fld(hk, pk, c.pick_k.0);
    w.a.fld(i, pk, c.pick_count);
    w.a.label("hand_q");
    w.obj_q(hk);
    w.lit(code, ",\"handN\":");
    w.val(i);
    // every player's levelled items, "player|item:uid:level" (an upgrade is only
    // real once both machines show it here)
    w.lit(code, ",\"levels\":[\"\"");
    w.a.fld(gst, g, c.g.state);
    w.a.if_null(gst, "lv_end");
    w.a.fld(proxy, gst, c.state_players);
    w.a.if_null(proxy, "lv_end");
    w.a.fld(parr, proxy, c.proxy_array.0);
    w.a.op(Opcode::SafeCast {
        dst: lvp,
        src: parr,
    });
    w.a.if_null(lvp, "lv_end");
    w.a.int(ix, k0);
    w.a.loop_head("lv_p");
    w.a.fld(n, lvp, c.arr_len);
    w.a.jmp(
        Opcode::JSGte {
            a: ix,
            b: n,
            offset: 0,
        },
        "lv_end",
    );
    w.a.fld(arr, lvp, c.arr_arr.0);
    w.a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: ix,
    });
    w.a.op(Opcode::Incr { dst: ix });
    w.a.op(Opcode::SafeCast { dst: oth, src: d });
    w.a.if_null(oth, "lv_p");
    w.a.fld(inv, oth, c.player_inv);
    w.a.if_null(inv, "lv_p");
    w.a.call(list, c.all_items, &[inv]);
    w.a.if_null(list, "lv_p");
    w.a.int(kk, k0);
    w.a.loop_head("lv_i");
    w.a.fld(n, list, c.arr_len);
    w.a.jmp(
        Opcode::JSGte {
            a: kk,
            b: n,
            offset: 0,
        },
        "lv_next",
    );
    w.a.fld(arr, list, c.arr_arr.0);
    w.a.op(Opcode::GetArray {
        dst: d,
        array: arr,
        index: kk,
    });
    w.a.op(Opcode::Incr { dst: kk });
    w.a.if_null(d, "lv_i");
    w.a.op(Opcode::ToVirtual { dst: lvs, src: d });
    w.a.op(Opcode::Field {
        dst: lvk,
        obj: lvs,
        field: c.upg.stack_k.0,
    });
    w.a.op(Opcode::SafeCast {
        dst: witem,
        src: lvk,
    });
    w.a.if_null(witem, "lv_i");
    w.a.call(lvq, c.upg.to_quality.0, &[witem]);
    w.a.if_null(lvq, "lv_i");
    w.lit(code, ",\"");
    w.val(ix);
    w.lit(code, "|");
    w.a.op(Opcode::Mov { dst: d, src: witem });
    w.a.call(s2, c.std_string, &[d]);
    w.cat(s2);
    w.lit(code, ":");
    w.a.call(ni, c.upg.level, &[lvq]);
    w.a.op(Opcode::Mov { dst: d, src: ni });
    w.a.call(s2, c.std_string, &[d]);
    w.cat(s2);
    w.lit(code, "\"");
    w.a.go("lv_i");
    w.a.label("lv_next");
    w.a.go("lv_p");
    w.a.label("lv_end");
    w.lit(code, "]");
    // the post-battle loot pool (open Debrief window): Std.string of the stacks
    w.lit(code, ",\"loot\":");
    w.a.op(Opcode::Type {
        dst: ty,
        ty: c.debrief_win_t,
    });
    w.a.call(win, find, &[ty]);
    w.a.op(Opcode::Null { dst: list });
    w.a.if_null(win, "loot_q");
    w.a.op(Opcode::SafeCast {
        dst: dwin,
        src: win,
    });
    w.a.fld(dbr, dwin, c.debrief.0);
    w.a.if_null(dbr, "loot_q");
    w.a.fld(inv, dbr, c.loot.0);
    w.a.if_null(inv, "loot_q");
    w.a.call(list, c.all_items, &[inv]);
    w.a.label("loot_q");
    w.obj_q(list);
    w.lit(code, "}");
    let mut a = w.a;
    a.label("write");
    a.gg(s, s_state);
    a.call(path, c.add, &[dir, s]);
    a.call(void, c.save_content, &[path, j]);
    a.gg(res, s_ok);
    // ack: "<seq> <result>" to ack.txt and shim.log
    a.label("ack");
    a.gg(s, s_sp);
    a.call(s, c.add, &[seq, s]);
    a.call(s, c.add, &[s, res]);
    a.gg(s2, s_ack);
    a.call(path, c.add, &[dir, s2]);
    a.call(void, c.save_content, &[path, s]);
    a.gg(s2, s_ackp);
    a.call(s, c.add, &[s2, s]);
    a.op(Opcode::Mov { dst: d, src: s });
    a.call(void, c.println, &[d]);
    a.label("end");
    a.op(Opcode::EndTrap { exc });
    a.label("ret");
    a.op(Opcode::Ret { ret: void });
    // --- handler: log, then try an error ack (its own trap: never rethrow)
    a.label("catch");
    a.call(s, c.std_string, &[exc]);
    a.gg(s2, s_err);
    a.call(s, c.add, &[s2, s]);
    a.op(Opcode::Mov { dst: d, src: s });
    a.call(void, c.println, &[d]);
    a.jmp(
        Opcode::Trap {
            exc: exc2,
            offset: 0,
        },
        "catch2",
    );
    a.gg(b, pending_g);
    a.if_false(b, "no_restore");
    a.gg(mcls, c.main_g);
    a.fld(prefs, mcls, c.prefs.0);
    a.gg(old, admin_g);
    a.setf(prefs, c.admin, old);
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::SetGlobal {
        global: pending_g,
        src: b,
    });
    // ...and the command set built while admin was forced goes too.
    a.gg(con, console_g);
    a.if_null(con, "no_restore");
    a.call(void, c.reset_commands, &[con]);
    a.label("no_restore");
    a.gg(s, s_errack);
    a.call(s, c.add, &[seq, s]);
    a.gg(dir, dir_g);
    a.gg(s2, s_ack);
    a.call(path, c.add, &[dir, s2]);
    a.call(void, c.save_content, &[path, s]);
    a.op(Opcode::EndTrap { exc: exc2 });
    a.op(Opcode::Ret { ret: void });
    a.label("catch2");
    a.op(Opcode::Ret { ret: void });

    // Keep both directions in memory for the entire harness process.
    let get = fun_index(code, get_clip)?;
    let put = fun_index(code, put_clip)?;
    let set = fun_index(code, method(code, box_t, "setCode")?.findex)?;
    let [Opcode::Call0 { dst: value, .. }, Opcode::Ret { .. }] = code.functions[get].ops[..] else {
        bail!("unexpected clipboard getter");
    };
    let [Opcode::Call1 { dst: ok, arg0, .. }, Opcode::Ret { .. }] = code.functions[put].ops[..]
    else {
        bail!("unexpected clipboard setter");
    };
    let tick = push_fn(code, vec![], c.void_t, r.0, a.finish(), c.dbg)?;
    code.functions[get].ops[0] = Opcode::GetGlobal {
        dst: value,
        global: clipboard,
    };
    code.functions[put].ops[0] = Opcode::Bool {
        dst: ok,
        value: ValBool(true),
    };
    insert_ops(
        &mut code.functions[put],
        0,
        vec![Opcode::SetGlobal {
            global: clipboard,
            src: arg0,
        }],
    );
    insert_ops(
        &mut code.functions[set],
        0,
        vec![
            Opcode::JNull {
                reg: Reg(1),
                offset: 1,
            },
            Opcode::SetGlobal {
                global: active_box,
                src: Reg(0),
            },
        ],
    );
    if let (Some(fi), Some(g_nc)) = (c.nochest.mp_camp_chest, nochest_g) {
        let f = &mut code.functions[fi];
        let skip = new_reg(f, c.bool_t);
        let v = new_reg(f, c.void_t);
        insert_ops(
            f,
            0,
            vec![
                Opcode::GetGlobal {
                    dst: skip,
                    global: g_nc,
                },
                Opcode::JFalse {
                    cond: skip,
                    offset: 1,
                },
                Opcode::Ret { ret: v },
            ],
        );
    }
    Ok(tick)
}

fn apply(code: &mut Bytecode, c: Ctx) -> Result<()> {
    let pay = party_inventory::add_harness_pay(code, c.println)?;
    let uid = build_uid(code, &c)?;
    let find = build_find(code, &c, false)?;
    let find_top = build_find(code, &c, true)?;
    let collect = build_collect(code, &c)?;
    let fief_find = build_fief_find(code, &c)?;
    let fief_dump = build_fiefdump(code, &c, find, collect)?;
    let tick = build(code, &c, find, find_top, fief_find, fief_dump, pay)?;
    let (gu_fi, at, me) = c.get_user;
    insert_ops(
        &mut code.functions[gu_fi],
        at,
        vec![Opcode::Call1 {
            dst: me,
            fun: uid,
            arg0: me,
        }],
    );
    let f = &mut code.functions[c.steam_ach_fi];
    let b = new_reg(f, c.bool_t);
    insert_ops(
        f,
        0,
        vec![
            Opcode::Bool {
                dst: b,
                value: ValBool(false),
            },
            Opcode::Ret { ret: b },
        ],
    );
    let f = &mut code.functions[c.main_loop_fi];
    let void = new_reg(f, c.void_t);
    insert_ops(
        f,
        0,
        vec![Opcode::Call0 {
            dst: void,
            fun: tick,
        }],
    );
    eprintln!(
        "patched harness (TEST BUILD, WMP_TEST_SEAM): hxd.App.mainLoop fn@{} calls harnessTick fn@{}",
        f.findex.0, tick.0
    );
    Ok(())
}

/// Adds the test harness command channel, or leaves `code` untouched and logs why.
pub(crate) fn patch_harness(code: &mut Bytecode) {
    let snap = asm::Snap::take(code);
    let r = plan(code).and_then(|c| apply(code, c));
    if let Err(e) = r {
        snap.restore(code);
        crate::skipped(format!("harness skipped: {e:#}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::{check_flow, check_types, game, read, traps_ok, write};

    /// Prints the debug console's command names per mode (for the docs):
    /// `cargo test --release --features harness --target-dir target-test list_console_commands -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn list_console_commands() {
        let Some(image) = game() else { return };
        let code = read(&image);
        let mode_t = obj_type(&code, "debug.ConsoleMode").unwrap();
        let add = method(&code, mode_t, "addCommand").unwrap().findex;
        let strs: std::collections::HashMap<usize, String> = code
            .constants
            .iter()
            .flatten()
            .filter_map(|c| match c.fields[..] {
                [si, _] => Some((c.global.0, code.strings.get(si)?.as_str().to_string())),
                _ => None,
            })
            .collect();
        for f in &code.functions {
            let Some(Type::Obj(o)) = f.parent.map(|p| &code.types[p.0]) else {
                continue;
            };
            let cls = s(&code, o.name);
            if !cls.starts_with("debug.") || s(&code, f.name) != "__constructor__" {
                continue;
            }
            let mut names = vec![];
            for (j, op) in f.ops.iter().enumerate() {
                let Some((fun, args)) = crate::diag::call_of(op) else {
                    continue;
                };
                if fun != add || args.len() < 2 {
                    continue;
                }
                let r = args[1];
                let name = f.ops[..j].iter().rev().find_map(|o| match o {
                    Opcode::GetGlobal { dst, global } if *dst == r => {
                        Some(strs.get(&global.0).cloned().unwrap_or("?".into()))
                    }
                    _ => None,
                });
                let last = *args.last().unwrap();
                let fun = f.ops[..j].iter().rev().find_map(|o| match o {
                    Opcode::StaticClosure { dst, fun } if *dst == last => Some(fun.0),
                    _ => None,
                });
                let name = name.unwrap_or("?".into());
                names.push(match fun {
                    Some(i) if std::env::var_os("LIST_FINDEX").is_some() => format!("{name}@{i}"),
                    _ => name,
                });
            }
            if !names.is_empty() {
                println!("{cls}: {}", names.join(" "));
            }
        }
    }

    fn check_harness_image(image: &[u8]) {
        let orig = read(image);
        let p = plan(&orig).expect("plan");
        let (ml, (gu, at, _)) = (p.main_loop_fi, p.get_user);
        let mut code = read(image);
        patch_harness(&mut code);
        let back = read(&write(&code));
        let n = back.functions.len();
        let [uid, find, find_top, collect, fief_find, fief_dump, cam, cb, ecb, tick] = [
            n - 10,
            n - 9,
            n - 8,
            n - 7,
            n - 6,
            n - 5,
            n - 4,
            n - 3,
            n - 2,
            n - 1,
        ]
        .map(|i| &back.functions[i]);
        for (f, traps) in [
            (uid, 0),
            (find, 0),
            (find_top, 0),
            (collect, 0),
            (fief_find, 0),
            (fief_dump, 0),
            (cam, 1),
            (cb, 0),
            (ecb, 0),
            (tick, 3),
        ] {
            check_flow(f);
            check_types(&back, f, 0..f.ops.len());
            assert_eq!(traps_ok(f), traps);
        }
        assert!(crate::asm::testutil::uninit_catch_regs(&back, tick).is_empty());
        for fun in [
            p.create_troop,
            p.g.get_is_multi,
            p.g.get_is_coop,
            p.get_locked,
            p.get_units,
            p.upg.unit_there,
            p.upg.ping,
            p.upg.try_click,
            p.nochest.get_camp.0,
            p.nochest.get_tool.0,
            p.nochest.remove_tool,
        ] {
            assert!(tick
                .ops
                .iter()
                .any(|op| crate::diag::call_of(op).is_some_and(|(f, _)| f == fun)));
        }
        // Every dump call that reads Game.state.players without a null check must be
        // skipped when Game.state (and, where dereferenced, state.players) is null.
        let guarded_by_field = |site: usize, obj_t: RefType, fld: RefField| -> bool {
            let start = site.saturating_sub(10);
            tick.ops[start..site].iter().enumerate().any(|(rel, op)| {
                let Opcode::Field { dst, obj, field } = *op else {
                    return false;
                };
                if field != fld || tick.regs[obj.0 as usize] != obj_t {
                    return false;
                }
                let fld_idx = start + rel;
                tick.ops[fld_idx + 1..site]
                    .iter()
                    .enumerate()
                    .any(|(jrel, jop)| match *jop {
                        Opcode::JNull { reg, offset } if reg == dst => {
                            let jidx = fld_idx + 1 + jrel;
                            (jidx as isize + 1 + offset as isize) > site as isize
                        }
                        _ => false,
                    })
            })
        };
        for (fun, expected_calls, need_players) in [
            (p.g.get_is_coop, Some(1), false),
            (p.get_locked, Some(1), true),
            (p.get_units, None, true),
        ] {
            let sites: Vec<usize> = tick
                .ops
                .iter()
                .enumerate()
                .filter_map(|(idx, op)| {
                    crate::diag::call_of(op)
                        .filter(|&(f, _)| f == fun)
                        .map(|_| idx)
                })
                .collect();
            if let Some(n) = expected_calls {
                assert_eq!(sites.len(), n, "expected {n} call(s) to fn@{}", fun.0);
            } else {
                assert!(!sites.is_empty(), "expected call to fn@{}", fun.0);
            }
            // The last call is in the dump verb at the end of harnessTick.
            let site = *sites.last().unwrap();
            assert!(
                guarded_by_field(site, p.game_t, p.g.state),
                "fn@{} at op {site} missing Game.state null guard",
                fun.0
            );
            if need_players {
                assert!(
                    guarded_by_field(site, p.state_t, p.state_players),
                    "fn@{} at op {site} missing GameState.players null guard",
                    fun.0
                );
            }
        }
        let can_use_sites: Vec<usize> = tick
            .ops
            .iter()
            .enumerate()
            .filter_map(|(idx, op)| {
                crate::diag::call_of(op)
                    .filter(|&(f, _)| f == p.can_use)
                    .map(|_| idx)
            })
            .collect();
        assert_eq!(can_use_sites.len(), 2);
        for &site in &can_use_sites {
            let win = &tick.ops[site.saturating_sub(25)..site];
            assert!(win
                .iter()
                .any(|op| crate::diag::call_of(op).is_some_and(|(f, _)| f == p.get_switched_skill)));
            assert!(win.iter().any(|op| matches!(
                op,
                Opcode::Field { obj, field, .. }
                    if *field == p.skill_mode && tick.regs[obj.0 as usize] == p.skill_t
            )));
        }
        assert!(tick.ops.iter().any(|op| matches!(
            op,
            Opcode::Field { obj, field, .. }
                if *field == p.debrief_close_btn
                    && tick.regs[obj.0 as usize] == p.debrief_win_t
        )));
        assert!(back.strings.iter().any(|s| s.as_str() == "debriefclose"));
        assert!(back.strings.iter().any(|s| s.as_str() == "netconfirm"));
        // harnessFindTop scans topmost-first (len - 1 down to 0, Decr + JSLt + GetType)
        assert!(find_top.ops.iter().any(|o| matches!(o, Opcode::Decr { .. })));
        assert!(find_top.ops.iter().any(|o| matches!(o, Opcode::JSLt { .. })));
        assert!(!find_top.ops.iter().any(|o| matches!(o, Opcode::Incr { .. })));
        assert!(find_top
            .ops
            .iter()
            .any(|o| matches!(o, Opcode::GetType { .. })));
        let nc_call = tick
            .ops
            .windows(2)
            .position(|w| {
                matches!(w[0], Opcode::Type { ty, .. } if ty == p.net_confirm_t)
                    && matches!(w[1], Opcode::Call1 { fun, .. } if fun == find_top.findex)
            })
            .expect("netconfirm calls harnessFindTop(ui.win.NetConfirm)");
        let nc_tail = &tick.ops[nc_call..(nc_call + 18).min(tick.ops.len())];
        assert!(nc_tail.iter().any(|op| matches!(
            op,
            Opcode::Field { obj, field, .. }
                if *field == p.confirm_yes
                    && tick.regs[obj.0 as usize] == p.craft.confirm_t
        )));
        assert!(nc_tail
            .iter()
            .any(|op| crate::diag::call_of(op).is_some_and(|(f, _)| f == p.upg.try_click)));
        assert!(tick
            .ops
            .iter()
            .any(|o| matches!(o, Opcode::Call0 { fun, .. } if *fun == cam.findex)));
        assert!(tick
            .ops
            .iter()
            .any(|o| matches!(o, Opcode::Call2 { fun, .. } if *fun == fief_dump.findex)));
        for f in &back.functions[orig.functions.len()..] {
            check_flow(f);
            check_types(&back, f, 0..f.ops.len());
        }
        assert!(crate::jit_names::offending(&back).is_empty());
        let (a, b) = (&orig.functions[ml], &back.functions[ml]);
        assert!(matches!(b.ops[0], Opcode::Call0 { fun, .. } if fun == tick.findex));
        crate::asm::testutil::shifted(a, b, 0, 1);
        let (a, b) = (&orig.functions[gu], &back.functions[gu]);
        assert!(matches!(b.ops[at], Opcode::Call1 { fun, .. } if fun == uid.findex));
        assert!(!matches!(b.ops[at - 1], Opcode::NullCheck { .. }));
        check_types(&back, b, at..at + 1);
        crate::asm::testutil::shifted(a, b, at, 1);
        let (a, b) = (
            &orig.functions[p.steam_ach_fi],
            &back.functions[p.steam_ach_fi],
        );
        assert!(matches!(
            b.ops[0],
            Opcode::Bool {
                value: ValBool(false),
                ..
            }
        ));
        assert!(matches!(b.ops[1], Opcode::Ret { .. }));
        check_types(&back, b, 0..2);
        crate::asm::testutil::shifted(a, b, 0, 2);
        let system = |name| static_fn(&back, "hxd.$System", name).unwrap().findex;
        let get = fun_index(&back, system("getClipboardText")).unwrap();
        let put = fun_index(&back, system("setClipboardText")).unwrap();
        let bx = obj_type(&back, "ui.comp.LobbyCodeBox").unwrap();
        let set = fun_index(&back, method(&back, bx, "setCode").unwrap().findex).unwrap();
        let [Opcode::GetGlobal { global, dst }, Opcode::Ret { ret }] = back.functions[get].ops[..]
        else {
            panic!("clipboard getter must only read memory");
        };
        assert_eq!(dst, ret);
        assert!(matches!(back.functions[put].ops[..], [
            Opcode::SetGlobal { global: g, src: Reg(0) },
            Opcode::Bool { value: ValBool(true), dst },
            Opcode::Ret { ret }
        ] if g == global && dst == ret));
        assert!(matches!(
            back.functions[set].ops[..],
            [
                Opcode::JNull {
                    reg: Reg(1),
                    offset: 1
                },
                Opcode::SetGlobal { src: Reg(0), .. },
                ..
            ]
        ));
        crate::asm::testutil::shifted(&orig.functions[set], &back.functions[set], 0, 2);
        for (i, (x, y)) in orig.functions.iter().zip(&back.functions).enumerate() {
            if ![ml, gu, p.steam_ach_fi, get, put, set].contains(&i) {
                assert!(crate::asm::testutil::same(x, y), "fn#{i} changed");
            }
        }
    }

    #[test]
    fn patches_installed_game() {
        let Some(image) = game() else { return };
        check_harness_image(&image);
    }

    #[test]
    fn patches_installed_game_opengl() {
        let path = std::path::Path::new(crate::asm::testutil::HLBOOT).with_file_name("sdlboot.dat");
        if let Ok(image) = std::fs::read(path) {
            check_harness_image(&image);
        }
    }
}
