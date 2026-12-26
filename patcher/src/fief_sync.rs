// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
// Fief co-op: defer local derived-state rebuilds to a single safe flush in Game.update
// after initAlive, guard early/null scene objects, clear mapApps with effect caches,
// move onRest's updateEffects after mercenary assignment, and refresh CounterDisplay on needs changes.
use super::asm::{push_fn, Asm, Regs, Snap};
use super::net_guard::insert_at_target;
use super::*;
use hlbc::types::{RefFun, RefGlobal, RefType, Reg, Type, ValBool};
use Opcode::*;

const FIEF: &str = "st.player.Fief";
const CITY: &str = "st.player.fief.FiefCity";
const DISTRICT: &str = "st.player.fief.FiefDistrict";
const SLOT: &str = "st.player.fief.FiefSlot";
const PLACE_DATA: &str = "st.player.fief.FiefPlaceData";
const GOAL: &str = "st.player.fief.FiefGoal";
const MODE: &str = "st.player.fief.FiefMode";
const EVENTS: &str = "st.player.fief.FiefEventManager";
const GARRISON: &str = "ent.p.GarnisonManager";
const PLACE: &str = "ent.Place";
const HOLDER: &str = "st.player.fief.fiefEffectsHolders.BaseFiefEffectsHolder";
const COUNTER_DISPLAY: &str = "ui.comp.fief.FiefCounterDisplay";
const WINDOWS: [&str; 4] = [
    "ui.win.fief.FiefCityWorld",
    "ui.win.fief.FiefManageWindow",
    "ui.win.fief.FiefAdministrationWindow",
    "ui.win.fief.FiefRelationsWindow",
];

pub(crate) fn patch_fief_sync(code: &mut Bytecode) {
    let snap = Snap::take(code);
    if let Err(e) = patch(code) {
        snap.restore(code);
        skipped(format!("Fief sync skipped: {e:#}"));
    }
}

fn checked(c: &Bytecode, name: &str, args: &[RefType], ret: RefType) -> Result<RefFun> {
    let f = method(c, args[0], name)?;
    let ft = f.t.as_fun(c).context("method signature")?;
    if ft.args != args || ft.ret != ret {
        bail!("{name}: signature changed")
    }
    Ok(f.findex)
}

fn no_jump_to(f: &Function, target: usize) -> bool {
    (0..f.ops.len()).all(|i| !jump_targets(f, i).contains(&target))
}

/// Finds the unique `Call2 { fun: <cls>.<setter>, arg0: Reg(0), .. }` inside `<cls>.networkSync`
/// and verifies no jump lands on the op immediately after it.
fn sync_setter_call(c: &Bytecode, cls: RefType, sync_fi: usize, setter: &str) -> Result<usize> {
    let set_fn = method(c, cls, setter)?.findex;
    let f = &c.functions[sync_fi];
    let hits: Vec<usize> = f
        .ops
        .iter()
        .enumerate()
        .filter_map(|(i, op)| match *op {
            Call2 {
                fun, arg0: Reg(0), ..
            } if fun == set_fn => Some(i),
            _ => None,
        })
        .collect();
    let [at] = hits[..] else {
        bail!(
            "{setter} in networkSync: expected 1 call, found {}",
            hits.len()
        );
    };
    if at + 1 >= f.ops.len() || !no_jump_to(f, at + 1) {
        bail!("{setter} in networkSync: unexpected target after call");
    }
    Ok(at)
}

fn enum_construct(c: &Bytecode, t: RefType, name: &str) -> Result<i32> {
    let Type::Enum { constructs, .. } = &c.types[t.0] else {
        bail!("expected enum type {}", t.0);
    };
    constructs
        .iter()
        .position(|k| s(c, k.name) == name)
        .map(|i| i as i32)
        .with_context(|| format!("enum construct {name} not found"))
}

fn set_dirty_ops(
    f: &mut Function,
    bool_t: RefType,
    objects: Option<RefGlobal>,
    effects: Option<RefGlobal>,
) -> Vec<Opcode> {
    let b = new_reg(f, bool_t);
    let mut ops = vec![Bool {
        dst: b,
        value: ValBool(true),
    }];
    if let Some(g) = objects {
        ops.push(SetGlobal { global: g, src: b });
    }
    if let Some(g) = effects {
        ops.push(SetGlobal { global: g, src: b });
    }
    ops
}

struct Types {
    game: RefType,
    host: RefType,
    state: RefType,
    world: RefType,
    mesh: RefType,
    ctrl: RefType,
    win: RefType,
    fief: RefType,
    city: RefType,
    district: RefType,
    slot: RefType,
    place_data: RefType,
    place: RefType,
    unit: RefType,
    base_holder: RefType,
    root_holder: RefType,
    place_holder: RefType,
    mode_cls_t: RefType,
    district_cls_t: RefType,
    slot_cls_t: RefType,
    arr: RefType,
    arr_dyn: RefType,
    arr_proxy: RefType,
    raw_arr: RefType,
    smap: RefType,
    string: RefType,
    int: RefType,
    bool_t: RefType,
    ref_bool: RefType,
    void: RefType,
    dynamic: RefType,
}

struct Globals {
    objects_dirty: RefGlobal,
    effects_dirty: RefGlobal,
    view_dirty: RefGlobal,
    in_flush: RefGlobal,
    mode_cls: RefGlobal,
    city_cls: RefGlobal,
    district_cls: RefGlobal,
    slot_cls: RefGlobal,
}

fn patch(c: &mut Bytecode) -> Result<()> {
    // ---------- Phase 1: lookup & validate everything before any mutation ----------
    let game = obj_type(c, "Game")?;
    let state = obj_type(c, "st.GameState")?;
    let world = obj_type(c, "world.World")?;
    let mesh = obj_type(c, "world.WorldMesh")?;
    let ctrl = obj_type(c, "st.Controller")?;
    let win = obj_type(c, "ui.Window")?;
    let fief = obj_type(c, FIEF)?;
    let city = obj_type(c, CITY)?;
    let district = obj_type(c, DISTRICT)?;
    let slot = obj_type(c, SLOT)?;
    let place_data = obj_type(c, PLACE_DATA)?;
    let goal_t = obj_type(c, GOAL)?;
    let mode_t = obj_type(c, MODE)?;
    let events_t = obj_type(c, EVENTS)?;
    let garrison_t = obj_type(c, GARRISON)?;
    let place = obj_type(c, PLACE)?;
    let unit = obj_type(c, "st.Unit")?;
    let base_holder = obj_type(c, HOLDER)?;
    let counter_t = obj_type(c, COUNTER_DISPLAY)?;
    let arr = obj_type(c, "hl.types.ArrayObj")?;
    let arr_dyn = obj_type(c, "hl.types.ArrayDyn")?;
    let arr_proxy = obj_type(c, "hxbit.ArrayProxyData")?;
    let smap = obj_type(c, "haxe.ds.StringMap")?;
    let string = obj_type(c, "String")?;
    let obj3d = obj_type(c, "h3d.scene.Object")?;
    let interact3d = obj_type(c, "h3d.scene.Interactive")?;
    let base_type = obj_type(c, "hl.BaseType")?;
    let int = prim_type(c, "i32", |t| matches!(t, Type::I32))?;
    let bool_t = prim_type(c, "bool", |t| matches!(t, Type::Bool))?;
    let ref_bool = prim_type(
        c,
        "ref<bool>",
        |t| matches!(t, Type::Ref(inner) if *inner == bool_t),
    )?;
    let void = prim_type(c, "void", |t| matches!(t, Type::Void))?;
    let dynamic = prim_type(c, "dyn", |t| matches!(t, Type::Dyn))?;

    let (_game_host_f, host) = field(c, game, "host")?;
    let net_host = obj_type(c, "hxbit.NetworkHost")?;
    if !is_sub(c, host, net_host) {
        bail!("Game.host is not a NetworkHost");
    }
    let _host_syncing = typed(c, host, "syncingProperties", bool_t)?;
    let _game_started = typed(c, game, "hasGameplayStarted", bool_t)?;
    let _game_lock_alives = typed(c, game, "lockAlives", bool_t)?;
    let game_state = typed(c, game, "state", state)?;
    let _game_world = typed(c, game, "world", world)?;
    let _game_ctrl = typed(c, game, "ctrl", ctrl)?;
    let (game_mode_f, _) = field(c, game, "mode")?;
    let _ = game_mode_f;
    let _world_mesh = typed(c, world, "mesh", mesh)?;
    let _mesh_sounds = typed(c, mesh, "sounds", arr)?;
    let _mesh_roads = typed(c, mesh, "roadsMap", smap)?;

    let city_field = typed(c, fief, "city", city)?;
    let _fief_level = typed(c, fief, "level", int)?;
    let _fief_events = typed(c, fief, "events", events_t)?;
    let (_fief_holder_f, root_holder) = field(c, fief, "effectsHolder")?;
    let (_pd_holder_f, place_holder) = field(c, place_data, "effectsHolder")?;
    if !is_sub(c, root_holder, base_holder) || !is_sub(c, place_holder, base_holder) {
        bail!("effect holder hierarchy changed");
    }
    let _city_districts = typed(c, city, "districts", arr)?;
    let _city_states = typed(c, city, "states", arr_proxy)?;
    let _city_obj = typed(c, city, "obj", obj3d)?;
    let district_obj = typed(c, district, "obj", obj3d)?;
    let district_interact = typed(c, district, "interact", interact3d)?;
    let _district_slots = typed(c, district, "slots", arr)?;
    let slot_obj = typed(c, slot, "obj", obj3d)?;
    let slot_interact = typed(c, slot, "interact", interact3d)?;
    let _slot_place = typed(c, slot, "fiefPlace", place)?;
    let _slot_district = typed(c, slot, "district", district)?;
    let pd_place = typed(c, place_data, "place", place)?;
    let _pd_district = typed(c, place_data, "district", district)?;
    let _place_obj = typed(c, place, "obj", obj3d)?;
    let place_game = typed(c, place, "game", game)?;
    let place_parent = typed(c, place, "parent", place)?;
    let garrison_game = typed(c, garrison_t, "game", game)?;
    let garrison_place = typed(c, garrison_t, "place", place)?;
    let _proxy_array = typed(c, arr_proxy, "array", arr_dyn)?;
    let _arr_len = typed(c, arr, "length", int)?;
    let (_arr_raw_f, raw_arr) = field(c, arr, "array")?;
    if !matches!(c.types[raw_arr.0], Type::Array) {
        bail!("ArrayObj.array storage changed");
    }
    let map_apps = typed(c, base_holder, "mapApps", smap)?;
    let val_cache = typed(c, base_holder, "effectValCache", arr)?;
    let has_cache = typed(c, base_holder, "effectHasCache", arr)?;

    let (mode_cls, mode_cls_t) = class_global(c, MODE)?;
    let (city_cls, city_cls_t) = class_global(c, CITY)?;
    let (district_cls, district_cls_t) = class_global(c, DISTRICT)?;
    let (slot_cls, slot_cls_t) = class_global(c, SLOT)?;
    let base_check = checked(c, "check", &[base_type, dynamic], bool_t)?;
    for cls_t in [mode_cls_t, city_cls_t, district_cls_t, slot_cls_t] {
        if !is_sub(c, cls_t, base_type) {
            bail!("class global is not a hl.BaseType");
        }
    }

    let get_fief = checked(c, "get_fief", &[state], fief)?;
    let _get_districts = checked(c, "get_districts", &[city], arr)?;
    let _get_slots = checked(c, "get_slots", &[district], arr)?;
    let get_data = checked(c, "getData", &[fief, unit, place, ref_bool], dynamic)?;
    let _pd_init_effects = checked(c, "initEffects", &[place_data], void)?;
    let _fief_init_effects = checked(c, "_initEffects", &[fief], void)?;
    let fief_update_effects_rpc = checked(c, "updateEffects", &[fief], void)?;
    let _fief_update_effects_local = checked(c, "_updateEffects", &[fief], void)?;
    let _holder_clear = checked(c, "clearSelfEffectCache", &[base_holder, ref_bool], void)?;
    let holder_apply = checked(c, "updateEffects", &[base_holder], void)?;
    let smap_clear = checked(c, "clear", &[smap], void)?;
    let _city_update_objects_local = checked(c, "_updateObjects", &[city], void)?;
    let city_update_objects_rpc = checked(c, "updateObjects", &[city], void)?;
    let _city_update_view_local = checked(c, "_updateView", &[city], void)?;
    let city_update_view_rpc = checked(c, "updateView", &[city], void)?;
    let _get_window = checked(c, "getWindow", &[ctrl, string, dynamic], dynamic)?;
    let _mark_rebuild = checked(c, "markForRebuild", &[win], void)?;
    let init_alive = checked(c, "initAlive", &[game], void)?;
    let get_counter_value = checked(c, "getCounterValue", &[fief, string], int)?;
    let get_counter_needs = checked(c, "getCounterNeeds", &[fief, string], int)?;
    let city_ui_dirty = checked(c, "uiDirty", &[city], void)?;
    let arr_remove = checked(c, "remove", &[arr, dynamic], bool_t)?;
    let arr_unshift = checked(c, "unshift", &[arr, dynamic], void)?;

    for w in WINDOWS {
        obj_type(c, w)?;
    }

    let site = |t, name: &str, n| -> Result<usize> {
        let f = method(c, t, name)?;
        if f.ops.len() != n
            || f.regs.first() != Some(&t)
            || !matches!(f.ops.last(), Some(Ret { .. }))
        {
            bail!("{name}: unexpected body")
        }
        fun_index(c, f.findex)
    };

    // 1. Game.dispose & Game.update
    let dispose_fi = game_dispose_fi(c)?;
    let game_update_fi = fun_index(c, method(c, game, "update")?.findex)?;
    let init_alive_at = {
        let f = &c.functions[game_update_fi];
        let hits: Vec<usize> = f
            .ops
            .iter()
            .enumerate()
            .filter_map(|(i, op)| match *op {
                Call1 {
                    fun, arg0: Reg(0), ..
                } if fun == init_alive => Some(i),
                _ => None,
            })
            .collect();
        let [at] = hits[..] else {
            bail!(
                "Game.update: expected 1 initAlive call, found {}",
                hits.len()
            );
        };
        if at + 1 >= f.ops.len() || !no_jump_to(f, at + 1) {
            bail!("Game.update: unexpected target after initAlive");
        }
        at
    };

    // 2. Null-safety sites
    let district_upd_fi = site(district, "updateObjects", 154)?;
    let district_upd_ret = match c.functions[district_upd_fi].ops.last() {
        Some(&Ret { ret }) if c.functions[district_upd_fi].regs[ret.0 as usize] == void => ret,
        _ => bail!("FiefDistrict.updateObjects: unexpected Ret"),
    };
    if !no_jump_to(&c.functions[district_upd_fi], 0) {
        bail!("FiefDistrict.updateObjects: jump targets op 0");
    }

    let district_upd_inter_fi = site(district, "updateInteract", 33)?;
    let district_upd_inter_ret = match c.functions[district_upd_inter_fi].ops.last() {
        Some(&Ret { ret }) if c.functions[district_upd_inter_fi].regs[ret.0 as usize] == void => {
            ret
        }
        _ => bail!("FiefDistrict.updateInteract: unexpected Ret"),
    };
    if !matches!(
        c.functions[district_upd_inter_fi].ops[0],
        GetThis { field, .. } if field == district_interact
    ) || !no_jump_to(&c.functions[district_upd_inter_fi], 0)
    {
        bail!("FiefDistrict.updateInteract: unexpected entry");
    }

    let slot_upd_inter_fi = site(slot, "updateInteracts", 306)?;
    let slot_upd_inter_ret = match c.functions[slot_upd_inter_fi].ops.last() {
        Some(&Ret { ret }) if c.functions[slot_upd_inter_fi].regs[ret.0 as usize] == void => ret,
        _ => bail!("FiefSlot.updateInteracts: unexpected Ret"),
    };
    if !matches!(
        c.functions[slot_upd_inter_fi].ops[54],
        GetThis { field, .. } if field == slot_interact
    ) || !no_jump_to(&c.functions[slot_upd_inter_fi], 0)
    {
        bail!("FiefSlot.updateInteracts: unexpected body");
    }

    let slot_upd_fi = site(slot, "updateObject", 7)?;
    if !matches!(
        c.functions[slot_upd_fi].ops[..],
        [
            GetThis { dst: Reg(1), field: a },
            Null { dst: Reg(3) },
            SetThis { src: Reg(3), field: b },
            NullCheck { reg: Reg(1) },
            Call1 { arg0: Reg(1), fun: remove, .. },
            Call2 { arg0: Reg(0), arg1: Reg(1), fun: set, .. },
            Ret { ret: Reg(2) }
        ] if a == slot_obj && b == a && fname(c, remove) == "removeChildren" && fname(c, set) == "setObject"
    ) {
        bail!("FiefSlot.updateObject: unexpected body");
    }

    let city_upd_obj_fi = site(city, "_updateObjects", 501)?;
    let city_main_reg = {
        let f = &c.functions[city_upd_obj_fi];
        let o = &f.ops;
        let NullCheck { reg: r56 } = o[391] else {
            bail!("FiefCity._updateObjects: expected NullCheck at 391");
        };
        if f.regs.get(r56.0 as usize) != Some(&place_data)
            || !matches!(o[392], Field { obj, field, .. } if obj == r56 && field == pd_place)
            || !matches!(o[394], Call2 { fun, .. } if fun == arr_remove)
            || !matches!(o[395], JFalse { offset: 1, .. })
            || !matches!(o[396], Call2 { fun, .. } if fun == arr_unshift)
            || !net_guard::no_switch_to(f, 391)
        {
            bail!("FiefCity._updateObjects: unexpected visual-flags main-building block");
        }
        r56
    };

    // 3. BaseFiefEffectsHolder.clearSelfEffectCache
    let clear_cache_fi = site(base_holder, "clearSelfEffectCache", 56)?;
    {
        let f = &c.functions[clear_cache_fi];
        let o = &f.ops;
        if !no_jump_to(f, 0)
            || f.regs.get(3) != Some(&void)
            || !matches!(
                o[4..9],
                [
                    GetThis { dst: Reg(4), field: v },
                    JNull { reg: Reg(4), offset: 2 },
                    GetThis { dst: Reg(4), field: h },
                    JNotNull { reg: Reg(4), offset: 1 },
                    Ret { ret: Reg(3) }
                ] if v == val_cache && h == has_cache
            )
            || !matches!(o[10], GetThis { dst: Reg(4), field } if field == val_cache)
            || !matches!(o[14], JSGte { offset: 17, .. })
            || !matches!(
                o[32..35],
                [Int { .. }, GetThis { dst: Reg(4), field }, NullCheck { reg: Reg(4) }]
                if field == has_cache
            )
            || !matches!(o[55], Ret { ret: Reg(3) })
        {
            bail!("clearSelfEffectCache: unexpected body");
        }
    }

    // 4. Gameplay mutation & entry trigger sites
    let switched_fi = site(mode_t, "onSwitched", 20)?;
    {
        let f = &c.functions[switched_fi];
        let mode_city = typed(c, mode_t, "city", city)?;
        if !matches!(f.ops[1], GetThis { field, .. } if field == mode_city)
            || !matches!(
                f.ops[18..],
                [Call2 { fun, arg0: Reg(2), .. }, Ret { ret: Reg(1) }]
                if fname(c, fun) == "selectDistrict"
            )
            || (0..20).any(|i| !jump_targets(f, i).is_empty())
        {
            bail!("FiefMode.onSwitched: unexpected body");
        }
    }

    let fief_upd_eff_fi = site(fief, "_updateEffects", 65)?;
    {
        let f = &c.functions[fief_upd_eff_fi];
        if !matches!(
            f.ops[8..10],
            [Call1 { fun, arg0: Reg(5), .. }, GetThis { field, .. }]
            if fun == holder_apply && field == city_field
        ) || !matches!(
            f.ops[63..],
            [Call1 { fun, arg0: Reg(0), dst: Reg(2) }, Ret { ret: Reg(2) }]
            if fname(c, fun) == "_updatePopRatios"
        ) || !net_guard::no_switch_to(f, 64)
        {
            bail!("Fief._updateEffects: unexpected body");
        }
    }

    let add_goal_fi = site(fief, "addGoal", 102)?;
    {
        let f = &c.functions[add_goal_fi];
        if !matches!(
            f.ops[98..],
            [
                GetThis { dst: r, field },
                NullCheck { reg: r2 },
                Call1 { fun, arg0: r3, .. },
                Ret { .. }
            ] if field == city_field && r == r2 && r == r3 && fun == city_update_view_rpc
        ) || !net_guard::no_switch_to(f, 101)
        {
            bail!("Fief.addGoal: unexpected tail");
        }
    }

    let remove_goal_fi = site(fief, "removeGoal__impl", 89)?;
    {
        let f = &c.functions[remove_goal_fi];
        let goals_completion = field(c, fief, "goalsCompletion")?.0;
        if !matches!(f.ops[80], GetThis { field, .. } if field == goals_completion)
            || !matches!(f.ops[85], Call3 { fun, .. } if fname(c, fun) == "set")
            || !matches!(f.ops[87], Call2 { fun, arg0: Reg(0), .. } if fname(c, fun) == "networkSetBit")
            || !matches!(f.ops[88], Ret { .. })
            || !net_guard::no_switch_to(f, 88)
        {
            bail!("Fief.removeGoal__impl: unexpected tail");
        }
    }

    let build_fi = site(slot, "buildPlace__impl", 72)?;
    let [InstanceClosure {
        fun: complete_fun,
        dst: clo_dst,
        ..
    }, Call2 {
        fun: do_build,
        arg0: Reg(0),
        arg1: clo_arg,
        ..
    }] = c.functions[build_fi].ops[69..71]
    else {
        bail!("FiefSlot.buildPlace__impl: build closure missing");
    };
    if clo_dst != clo_arg || fname(c, do_build) != "doBuild" {
        bail!("FiefSlot.buildPlace__impl: build callback mismatch");
    }
    let build_complete_fi = fun_index(c, complete_fun)?;
    {
        let f = &c.functions[build_complete_fi];
        if f.ops.len() != 409
            || !matches!(f.ops[398], Call1 { fun, .. } if fun == city_update_view_rpc)
            || !matches!(f.ops[407], Call1 { fun, .. } if fname(c, fun) == "initEffects")
            || !matches!(f.ops[408], Ret { .. })
            || !net_guard::no_switch_to(f, 408)
        {
            bail!("FiefSlot build completion closure: unexpected body");
        }
    }

    let goal_success_fi = site(goal_t, "success__impl", 70)?;
    {
        let f = &c.functions[goal_success_fi];
        if !matches!(f.ops[67], Call1 { fun, .. } if fun == city_update_view_rpc)
            || !matches!(f.ops[68], Call1 { fun, arg0: Reg(0), .. } if fname(c, fun) == "onEnded")
            || !matches!(f.ops[69], Ret { .. })
            || !net_guard::no_switch_to(f, 69)
        {
            bail!("FiefGoal.success__impl: unexpected tail");
        }
    }

    let on_rest_fi = site(fief, "onRest", 432)?;
    let on_rest_void = {
        let f = &c.functions[on_rest_fi];
        let dropped = field(c, fief, "droppedMercenaries")?.0;
        let Call1 {
            dst: void_reg,
            fun: eff_fun,
            arg0: Reg(0),
        } = f.ops[346]
        else {
            bail!("Fief.onRest: expected updateEffects call at 346");
        };
        if eff_fun != fief_update_effects_rpc
            || !matches!(f.ops[345], Call1 { fun, .. } if fun == city_update_objects_rpc)
            || !matches!(f.ops[347], GetThis { field, .. } if field == dropped)
            || jump_targets(f, 359) != [426]
            || jump_targets(f, 425) != [356]
            || !matches!(f.ops[426], Call2 { fun, arg0: Reg(0), .. } if fname(c, fun) == "debugExportCsvData")
            || !net_guard::no_switch_to(f, 426)
        {
            bail!("Fief.onRest: unexpected droppedMercenaries loop shape");
        }
        void_reg
    };

    let add_pop_fi = site(fief, "addPopulationType__impl", 40)?;
    {
        let f = &c.functions[add_pop_fi];
        if !matches!(f.ops[38], Call1 { fun, arg0: Reg(0), .. } if fname(c, fun) == "updatePopRatios")
            || !matches!(f.ops[39], Ret { .. })
            || !net_guard::no_switch_to(f, 39)
        {
            bail!("Fief.addPopulationType__impl: unexpected tail");
        }
    }

    let set_rel_fi = site(fief, "setRelation__impl", 52)?;
    {
        let f = &c.functions[set_rel_fi];
        let relations = field(c, fief, "relationsLevel")?.0;
        if !matches!(
            f.ops[19..21],
            [JNotEq { offset: 1, .. }, Ret { ret: Reg(7) }]
        ) || !matches!(
            f.ops[28..32],
            [
                GetThis { dst, field },
                NullCheck { reg },
                ToDyn { dst: val, src: Reg(2) },
                Call3 { fun, arg0, arg1: Reg(1), arg2, .. }
            ] if field == relations && reg == dst && arg0 == dst && arg2 == val && fname(c, fun) == "set"
        ) || jump_targets(f, 40) != [51]
            || !matches!(f.ops[51], Ret { ret: Reg(7) })
            || !net_guard::no_switch_to(f, 51)
        {
            bail!("Fief.setRelation__impl: unexpected body");
        }
    }

    let clear_rel_fi = site(fief, "clearRelations__impl", 6)?;
    {
        let f = &c.functions[clear_rel_fi];
        let relations = field(c, fief, "relationsLevel")?.0;
        if !matches!(f.ops[0], GetThis { field, .. } if field == relations)
            || !matches!(f.ops[2], Call1 { fun, .. } if fun == smap_clear)
            || !matches!(f.ops[4], Call2 { fun, arg0: Reg(0), .. } if fname(c, fun) == "networkSetBit")
            || !matches!(f.ops[5], Ret { .. })
            || !net_guard::no_switch_to(f, 5)
        {
            bail!("Fief.clearRelations__impl: unexpected body");
        }
    }

    // 5. Replication dirty triggers (networkSync)
    let fief_sync_fi = fun_index(c, method(c, fief, "networkSync")?.findex)?;
    let mut fief_sync_hooks = [
        (
            sync_setter_call(c, fief, fief_sync_fi, "set_city")?,
            true,
            true,
        ),
        (
            sync_setter_call(c, fief, fief_sync_fi, "set_droppedMercenaries")?,
            false,
            true,
        ),
        (
            sync_setter_call(c, fief, fief_sync_fi, "set_level")?,
            true,
            true,
        ),
        (
            sync_setter_call(c, fief, fief_sync_fi, "set_goals")?,
            true,
            false,
        ),
        (
            sync_setter_call(c, fief, fief_sync_fi, "set_goalsCompletion")?,
            true,
            false,
        ),
        (
            sync_setter_call(c, fief, fief_sync_fi, "set_events")?,
            false,
            true,
        ),
        (
            sync_setter_call(c, fief, fief_sync_fi, "set_administration")?,
            false,
            true,
        ),
        (
            sync_setter_call(c, fief, fief_sync_fi, "set_populations")?,
            false,
            true,
        ),
        (
            sync_setter_call(c, fief, fief_sync_fi, "set_relationsLevel")?,
            false,
            true,
        ),
        (
            sync_setter_call(c, fief, fief_sync_fi, "set_troupSupplies")?,
            false,
            true,
        ),
    ];
    fief_sync_hooks.sort_by_key(|&(at, _, _)| at);

    let pd_sync_fi = fun_index(c, method(c, place_data, "networkSync")?.findex)?;
    let mut pd_sync_hooks = [
        sync_setter_call(c, place_data, pd_sync_fi, "set_level")?,
        sync_setter_call(c, place_data, pd_sync_fi, "set_taxes")?,
        sync_setter_call(c, place_data, pd_sync_fi, "set_prod")?,
        sync_setter_call(c, place_data, pd_sync_fi, "set_tradeKingdoms")?,
    ];
    pd_sync_hooks.sort_unstable();

    let slot_sync_fi = fun_index(c, method(c, slot, "networkSync")?.findex)?;
    let slot_sync_at = sync_setter_call(c, slot, slot_sync_fi, "set_fiefPlace")?;

    let goal_sync_fi = fun_index(c, method(c, goal_t, "networkSync")?.findex)?;
    let goal_sync_at = sync_setter_call(c, goal_t, goal_sync_fi, "set_hidden")?;

    let place_sync_fi = fun_index(c, method(c, place, "networkSync")?.findex)?;
    let place_states_at = sync_setter_call(c, place, place_sync_fi, "set_states")?;
    let place_sysdata_at = sync_setter_call(c, place, place_sync_fi, "set_systemData")?;
    if place_states_at >= place_sysdata_at {
        bail!("ent.Place.networkSync: unexpected setter order");
    }

    let garrison_sync_fi = fun_index(c, method(c, garrison_t, "networkSync")?.findex)?;
    let garrison_sync_at = sync_setter_call(c, garrison_t, garrison_sync_fi, "set_assignedUnits")?;

    let events_sync_fi = fun_index(c, method(c, events_t, "networkSync")?.findex)?;
    let events_sync_at = sync_setter_call(c, events_t, events_sync_fi, "set_ongoing")?;

    // 6. UI: FiefCounterDisplay.update
    let (cd_mode_f, cd_mode_t) = field(c, counter_t, "mode")?;
    let cd_from_log_f = typed(c, counter_t, "fromLog", bool_t)?;
    let cd_fief_f = typed(c, counter_t, "fief", fief)?;
    let cd_cid_f = typed(c, counter_t, "cid", string)?;
    let cd_value_f = typed(c, counter_t, "value", int)?;
    let cd_needs_f = typed(c, counter_t, "needs", int)?;
    let bar_idx = enum_construct(c, cd_mode_t, "Bar")?;
    let bar_added_idx = enum_construct(c, cd_mode_t, "BarAddedValue")?;
    let value_idx = enum_construct(c, cd_mode_t, "Value")?;
    if bar_idx != 0 || bar_added_idx != 1 || value_idx != 2 {
        bail!("CounterDisplayMode enum order changed");
    }
    let cd_ctor_fi = site(counter_t, "__constructor__", 127)?;
    {
        let o = &c.functions[cd_ctor_fi].ops;
        if !matches!(o[39], GetThis { field, .. } if field == cd_mode_f)
            || !matches!(o[42], Switch { offsets: ref off, .. } if off.len() == 3)
            || !matches!(o[47], Call2 { fun, .. } if fun == get_counter_needs)
            || !matches!(o[53], Call2 { fun, .. } if fun == get_counter_needs)
            || !matches!(o[56], Int { ptr, .. } if c.ints[ptr.0] == 0)
            || !matches!(o[58], SetThis { field, .. } if field == cd_needs_f)
        {
            bail!("FiefCounterDisplay.__constructor__: unexpected needs init");
        }
    }
    let cd_upd_fi = site(counter_t, "update", 14)?;
    {
        let o = &c.functions[cd_upd_fi].ops;
        if !matches!(
            o[..],
            [
                GetThis { dst: Reg(2), field: fl },
                JTrue { cond: Reg(2), offset: 11 },
                GetThis { dst: Reg(3), field: val },
                GetThis { dst: Reg(5), field: ff1 },
                NullCheck { reg: Reg(5) },
                GetThis { dst: Reg(6), field: cid },
                Call2 { dst: Reg(4), fun: gcv, arg0: Reg(5), arg1: Reg(6) },
                JEq { a: Reg(3), b: Reg(4), offset: 5 },
                GetThis { dst: Reg(5), field: ff2 },
                NullCheck { reg: Reg(5) },
                Field { dst: Reg(7), obj: Reg(5), field: cf },
                NullCheck { reg: Reg(7) },
                Call1 { dst: Reg(1), fun: dirty, arg0: Reg(7) },
                Ret { ret: Reg(1) }
            ] if fl == cd_from_log_f
                && val == cd_value_f
                && ff1 == cd_fief_f
                && ff2 == cd_fief_f
                && cid == cd_cid_f
                && gcv == get_counter_value
                && cf == city_field
                && dirty == city_ui_dirty
        ) {
            bail!("FiefCounterDisplay.update: unexpected body");
        }
    }

    let dbg = c.functions[fief_upd_eff_fi]
        .debug_info
        .as_ref()
        .and_then(|d| d.first())
        .context("Fief debug file")?
        .0;

    // ---------- Phase 2: append-only globals, constants, and helper functions ----------
    let t = Types {
        game,
        host,
        state,
        world,
        mesh,
        ctrl,
        win,
        fief,
        city,
        district,
        slot,
        place_data,
        place,
        unit,
        base_holder,
        root_holder,
        place_holder,
        mode_cls_t,
        district_cls_t,
        slot_cls_t,
        arr,
        arr_dyn,
        arr_proxy,
        raw_arr,
        smap,
        string,
        int,
        bool_t,
        ref_bool,
        void,
        dynamic,
    };
    let g = Globals {
        objects_dirty: add_global(c, bool_t),
        effects_dirty: add_global(c, bool_t),
        view_dirty: add_global(c, bool_t),
        in_flush: add_global(c, bool_t),
        mode_cls,
        city_cls,
        district_cls,
        slot_cls,
    };

    let zero = int_const(c, 0);
    let c_bar = int_const(c, bar_idx);
    let c_bar_added = int_const(c, bar_added_idx);
    let win_globals: [RefGlobal; 4] = WINDOWS.map(|w| job_xp::str_global(c, string, w));

    let reset_fn = build_reset_caches(c, &t, &g, dbg)?;
    let clear_all_fn = build_clear_all_holders(c, &t, dbg)?;
    let flush_fn = build_flush_fief(c, &t, &g, reset_fn, clear_all_fn, &win_globals, dbg)?;

    // ---------- Phase 3: infallible in-place edits ----------

    // A. Reset dirty/guard globals on Game.dispose
    {
        let f = &mut c.functions[dispose_fi];
        let b = new_reg(f, bool_t);
        insert_ops(
            f,
            0,
            vec![
                Bool {
                    dst: b,
                    value: ValBool(false),
                },
                SetGlobal {
                    global: g.objects_dirty,
                    src: b,
                },
                SetGlobal {
                    global: g.effects_dirty,
                    src: b,
                },
                SetGlobal {
                    global: g.view_dirty,
                    src: b,
                },
                SetGlobal {
                    global: g.in_flush,
                    src: b,
                },
            ],
        );
    }

    // B. Single safe flush call in Game.update right after initAlive
    {
        let f = &mut c.functions[game_update_fi];
        let v = new_reg(f, void);
        insert_ops(
            f,
            init_alive_at + 1,
            vec![Call1 {
                dst: v,
                fun: flush_fn,
                arg0: Reg(0),
            }],
        );
    }

    // C. Null-safety guards
    {
        let f = &mut c.functions[district_upd_fi];
        let o = new_reg(f, obj3d);
        insert_ops(
            f,
            0,
            vec![
                GetThis {
                    dst: o,
                    field: district_obj,
                },
                JNotNull { reg: o, offset: 1 },
                Ret {
                    ret: district_upd_ret,
                },
            ],
        );
    }
    {
        let f = &mut c.functions[district_upd_inter_fi];
        let inter = new_reg(f, interact3d);
        insert_ops(
            f,
            0,
            vec![
                GetThis {
                    dst: inter,
                    field: district_interact,
                },
                JNotNull {
                    reg: inter,
                    offset: 1,
                },
                Ret {
                    ret: district_upd_inter_ret,
                },
            ],
        );
    }
    {
        let f = &mut c.functions[slot_upd_inter_fi];
        let inter = new_reg(f, interact3d);
        insert_ops(
            f,
            0,
            vec![
                GetThis {
                    dst: inter,
                    field: slot_interact,
                },
                JNotNull {
                    reg: inter,
                    offset: 1,
                },
                Ret {
                    ret: slot_upd_inter_ret,
                },
            ],
        );
    }
    insert_ops(
        &mut c.functions[slot_upd_fi],
        1,
        vec![JNull {
            reg: Reg(1),
            offset: 5,
        }],
    );
    // Replace NullCheck r56 at op 391 with JNull r56 -> op 397 (offset 5).
    c.functions[city_upd_obj_fi].ops[391] = JNull {
        reg: city_main_reg,
        offset: 5,
    };

    // D. BaseFiefEffectsHolder.clearSelfEffectCache: optional caches + always clear mapApps first
    {
        let f = &mut c.functions[clear_cache_fi];
        f.ops[5] = JNull {
            reg: Reg(4),
            offset: 26,
        };
        f.ops[6..9].fill(Nop);
        f.ops[34] = JNull {
            reg: Reg(4),
            offset: 20,
        };
        let m = new_reg(f, smap);
        insert_ops(
            f,
            0,
            vec![
                GetThis {
                    dst: m,
                    field: map_apps,
                },
                JNull { reg: m, offset: 1 },
                Call1 {
                    dst: Reg(3),
                    fun: smap_clear,
                    arg0: m,
                },
            ],
        );
    }

    // E. Gameplay mutation & entry triggers (dirty flags only, zero sync work)
    {
        let f = &mut c.functions[switched_fi];
        let ops = set_dirty_ops(f, bool_t, Some(g.objects_dirty), Some(g.effects_dirty));
        insert_ops(f, f.ops.len() - 1, ops);
    }
    {
        let f = &mut c.functions[fief_upd_eff_fi];
        let in_f = new_reg(f, bool_t);
        let tr = new_reg(f, bool_t);
        insert_at_target(
            f,
            64,
            vec![
                GetGlobal {
                    dst: in_f,
                    global: g.in_flush,
                },
                JTrue {
                    cond: in_f,
                    offset: 2,
                },
                Bool {
                    dst: tr,
                    value: ValBool(true),
                },
                SetGlobal {
                    global: g.effects_dirty,
                    src: tr,
                },
            ],
        );
    }
    {
        let f = &mut c.functions[add_goal_fi];
        let ops = set_dirty_ops(f, bool_t, Some(g.objects_dirty), None);
        insert_at_target(f, 101, ops);
    }
    {
        let f = &mut c.functions[remove_goal_fi];
        let ops = set_dirty_ops(f, bool_t, Some(g.objects_dirty), None);
        insert_at_target(f, 88, ops);
    }
    {
        let f = &mut c.functions[build_complete_fi];
        let ops = set_dirty_ops(f, bool_t, Some(g.objects_dirty), Some(g.effects_dirty));
        insert_at_target(f, 408, ops);
    }
    {
        let f = &mut c.functions[goal_success_fi];
        let ops = set_dirty_ops(f, bool_t, Some(g.objects_dirty), Some(g.effects_dirty));
        insert_at_target(f, 69, ops);
    }
    {
        let f = &mut c.functions[on_rest_fi];
        f.ops[346] = Nop;
        insert_at_target(
            f,
            426,
            vec![Call1 {
                dst: on_rest_void,
                fun: fief_update_effects_rpc,
                arg0: Reg(0),
            }],
        );
    }
    {
        let f = &mut c.functions[add_pop_fi];
        let ops = set_dirty_ops(f, bool_t, None, Some(g.effects_dirty));
        insert_at_target(f, 39, ops);
    }
    {
        let f = &mut c.functions[set_rel_fi];
        let ops = set_dirty_ops(f, bool_t, None, Some(g.effects_dirty));
        insert_at_target(f, 51, ops);
    }
    {
        let f = &mut c.functions[clear_rel_fi];
        let ops = set_dirty_ops(f, bool_t, None, Some(g.effects_dirty));
        insert_at_target(f, 5, ops);
    }

    // F. Replication triggers in networkSync (reverse op order within each function)
    for &(at, obj, eff) in fief_sync_hooks.iter().rev() {
        let f = &mut c.functions[fief_sync_fi];
        let ops = set_dirty_ops(
            f,
            bool_t,
            obj.then_some(g.objects_dirty),
            eff.then_some(g.effects_dirty),
        );
        insert_ops(f, at + 1, ops);
    }
    for &at in pd_sync_hooks.iter().rev() {
        let f = &mut c.functions[pd_sync_fi];
        let ops = set_dirty_ops(f, bool_t, None, Some(g.effects_dirty));
        insert_ops(f, at + 1, ops);
    }
    {
        let f = &mut c.functions[slot_sync_fi];
        let ops = set_dirty_ops(f, bool_t, Some(g.objects_dirty), Some(g.effects_dirty));
        insert_ops(f, slot_sync_at + 1, ops);
    }
    {
        let f = &mut c.functions[goal_sync_fi];
        let ops = set_dirty_ops(f, bool_t, Some(g.objects_dirty), None);
        insert_ops(f, goal_sync_at + 1, ops);
    }
    {
        let f = &mut c.functions[garrison_sync_fi];
        // assignedUnits synced -> effects dirty only when this garrison belongs to a Fief place
        let r_p = new_reg(f, place);
        let r_g = new_reg(f, game);
        let r_st = new_reg(f, state);
        let r_f = new_reg(f, fief);
        let r_ct = new_reg(f, city);
        let r_par = new_reg(f, place);
        let r_u = new_reg(f, unit);
        let r_bf = new_reg(f, bool_t);
        let r_rb = new_reg(f, ref_bool);
        let r_d = new_reg(f, dynamic);
        let r_tr = new_reg(f, bool_t);
        let mut a = Asm::new();
        a.op(GetThis {
            dst: r_p,
            field: garrison_place,
        });
        a.jmp(
            JNull {
                reg: r_p,
                offset: 0,
            },
            "done",
        );
        a.op(GetThis {
            dst: r_g,
            field: garrison_game,
        });
        a.jmp(
            JNull {
                reg: r_g,
                offset: 0,
            },
            "done",
        );
        a.op(Field {
            dst: r_st,
            obj: r_g,
            field: game_state,
        });
        a.jmp(
            JNull {
                reg: r_st,
                offset: 0,
            },
            "done",
        );
        a.call(r_f, get_fief, &[r_st]);
        a.jmp(
            JNull {
                reg: r_f,
                offset: 0,
            },
            "done",
        );
        a.op(Field {
            dst: r_ct,
            obj: r_f,
            field: city_field,
        });
        a.jmp(
            JNull {
                reg: r_ct,
                offset: 0,
            },
            "check_data",
        );
        a.jmp(
            JEq {
                a: r_p,
                b: r_ct,
                offset: 0,
            },
            "mark",
        );
        a.op(Field {
            dst: r_par,
            obj: r_p,
            field: place_parent,
        });
        a.jmp(
            JEq {
                a: r_par,
                b: r_ct,
                offset: 0,
            },
            "mark",
        );
        a.label("check_data");
        a.op(Null { dst: r_u });
        a.op(Bool {
            dst: r_bf,
            value: ValBool(false),
        });
        a.op(Ref {
            dst: r_rb,
            src: r_bf,
        });
        a.call(r_d, get_data, &[r_f, r_u, r_p, r_rb]);
        a.jmp(
            JNull {
                reg: r_d,
                offset: 0,
            },
            "done",
        );
        a.label("mark");
        a.op(Bool {
            dst: r_tr,
            value: ValBool(true),
        });
        a.op(SetGlobal {
            global: g.effects_dirty,
            src: r_tr,
        });
        a.label("done");
        insert_ops(f, garrison_sync_at + 1, a.finish());
    }
    {
        let f = &mut c.functions[events_sync_fi];
        let ops = set_dirty_ops(f, bool_t, None, Some(g.effects_dirty));
        insert_ops(f, events_sync_at + 1, ops);
    }
    // ent.Place.networkSync: higher index (systemData) first, then lower index (states)
    {
        let f = &mut c.functions[place_sync_fi];
        // systemData synced -> effects dirty if this is a Fief place (parent == fief.city || getData != null)
        let r_g = new_reg(f, game);
        let r_st = new_reg(f, state);
        let r_f = new_reg(f, fief);
        let r_ct = new_reg(f, city);
        let r_par = new_reg(f, place);
        let r_u = new_reg(f, unit);
        let r_bf = new_reg(f, bool_t);
        let r_rb = new_reg(f, ref_bool);
        let r_d = new_reg(f, dynamic);
        let r_tr = new_reg(f, bool_t);
        let mut a = Asm::new();
        a.op(GetThis {
            dst: r_g,
            field: place_game,
        });
        a.jmp(
            JNull {
                reg: r_g,
                offset: 0,
            },
            "done",
        );
        a.op(Field {
            dst: r_st,
            obj: r_g,
            field: game_state,
        });
        a.jmp(
            JNull {
                reg: r_st,
                offset: 0,
            },
            "done",
        );
        a.call(r_f, get_fief, &[r_st]);
        a.jmp(
            JNull {
                reg: r_f,
                offset: 0,
            },
            "done",
        );
        a.op(Field {
            dst: r_ct,
            obj: r_f,
            field: city_field,
        });
        a.jmp(
            JNull {
                reg: r_ct,
                offset: 0,
            },
            "check_data",
        );
        a.op(GetThis {
            dst: r_par,
            field: place_parent,
        });
        a.jmp(
            JEq {
                a: r_par,
                b: r_ct,
                offset: 0,
            },
            "mark",
        );
        a.label("check_data");
        a.op(Null { dst: r_u });
        a.op(Bool {
            dst: r_bf,
            value: ValBool(false),
        });
        a.op(Ref {
            dst: r_rb,
            src: r_bf,
        });
        a.call(r_d, get_data, &[r_f, r_u, Reg(0), r_rb]);
        a.jmp(
            JNull {
                reg: r_d,
                offset: 0,
            },
            "done",
        );
        a.label("mark");
        a.op(Bool {
            dst: r_tr,
            value: ValBool(true),
        });
        a.op(SetGlobal {
            global: g.effects_dirty,
            src: r_tr,
        });
        a.label("done");
        insert_ops(f, place_sysdata_at + 1, a.finish());

        // states synced -> objects + effects dirty if this is a FiefCity
        let r_cls = new_reg(f, city_cls_t);
        let r_is = new_reg(f, bool_t);
        let r_t2 = new_reg(f, bool_t);
        insert_ops(
            f,
            place_states_at + 1,
            vec![
                GetGlobal {
                    dst: r_cls,
                    global: g.city_cls,
                },
                Call2 {
                    dst: r_is,
                    fun: base_check,
                    arg0: r_cls,
                    arg1: Reg(0),
                },
                JFalse {
                    cond: r_is,
                    offset: 3,
                },
                Bool {
                    dst: r_t2,
                    value: ValBool(true),
                },
                SetGlobal {
                    global: g.objects_dirty,
                    src: r_t2,
                },
                SetGlobal {
                    global: g.effects_dirty,
                    src: r_t2,
                },
            ],
        );
    }

    // G. UI: FiefCounterDisplay.update also checks needs (matching __constructor__ rules)
    {
        let f = &mut c.functions[cd_upd_fi];
        let r_mode = new_reg(f, cd_mode_t);
        let r_idx = new_reg(f, int);
        let r_cmp = new_reg(f, int);
        let r_cur = new_reg(f, int);
        let r_old = new_reg(f, int);
        let block = vec![
            GetThis {
                dst: r_mode,
                field: cd_mode_f,
            },
            JNull {
                reg: r_mode,
                offset: 15, // -> Ret (op 25)
            },
            EnumIndex {
                dst: r_idx,
                value: r_mode,
            },
            Int {
                dst: r_cmp,
                ptr: c_bar,
            },
            JEq {
                a: r_idx,
                b: r_cmp,
                offset: 4, // -> Call2 getCounterNeeds (op 17)
            },
            Int {
                dst: r_cmp,
                ptr: c_bar_added,
            },
            JEq {
                a: r_idx,
                b: r_cmp,
                offset: 2, // -> Call2 getCounterNeeds (op 17)
            },
            Int {
                dst: r_cur,
                ptr: zero,
            },
            JAlways { offset: 1 }, // -> GetThis needs (op 18)
            Call2 {
                dst: r_cur,
                fun: get_counter_needs,
                arg0: Reg(5),
                arg1: Reg(6),
            },
            GetThis {
                dst: r_old,
                field: cd_needs_f,
            },
            JEq {
                a: r_old,
                b: r_cur,
                offset: 5, // -> Ret (op 25)
            },
        ];
        let k = block.len() as i32;
        insert_ops(f, 8, block);
        // If value changed, skip the needs check and go straight to uiDirty (op 8 + k).
        f.ops[7] = JNotEq {
            a: Reg(3),
            b: Reg(4),
            offset: k,
        };
    }

    Ok(())
}

/// Clears cached district/slot/placeData back-references so the next lookup rebuilds
/// from replicated `city.states`.
fn build_reset_caches(c: &mut Bytecode, t: &Types, g: &Globals, dbg: usize) -> Result<RefFun> {
    let base_type = obj_type(c, "hl.BaseType")?;
    let check = checked(c, "check", &[base_type, t.dynamic], t.bool_t)?;
    let get_data = checked(
        c,
        "getData",
        &[t.fief, t.unit, t.place, t.ref_bool],
        t.dynamic,
    )?;
    let districts_f = typed(c, t.city, "districts", t.arr)?;
    let states_f = typed(c, t.city, "states", t.arr_proxy)?;
    let proxy_arr_f = typed(c, t.arr_proxy, "array", t.arr_dyn)?;
    let len_f = typed(c, t.arr, "length", t.int)?;
    let raw_f = field(c, t.arr, "array")?.0;
    let d_slots_f = typed(c, t.district, "slots", t.arr)?;
    let s_dist_f = typed(c, t.slot, "district", t.district)?;
    let s_place_f = typed(c, t.slot, "fiefPlace", t.place)?;
    let pd_dist_f = typed(c, t.place_data, "district", t.district)?;
    let zero = int_const(c, 0);

    let mut r = Regs(vec![t.fief, t.city]);
    let mut a = Asm::new();
    let v = r.r(t.void);
    let null_arr = r.r(t.arr);
    let null_dist = r.r(t.district);
    let st = r.r(t.arr_proxy);
    let ad = r.r(t.arr_dyn);
    let list = r.r(t.arr);
    let i = r.r(t.int);
    let n = r.r(t.int);
    let buf = r.r(t.raw_arr);
    let elem = r.r(t.dynamic);
    let d_cls = r.r(t.district_cls_t);
    let s_cls = r.r(t.slot_cls_t);
    let ok = r.r(t.bool_t);
    let d = r.r(t.district);
    let s = r.r(t.slot);
    let p = r.r(t.place);
    let u = r.r(t.unit);
    let bf = r.r(t.bool_t);
    let rb = r.r(t.ref_bool);
    let pd_dyn = r.r(t.dynamic);
    let pd = r.r(t.place_data);

    a.op(Null { dst: null_arr });
    a.op(SetField {
        obj: Reg(1),
        field: districts_f,
        src: null_arr,
    });
    a.op(Field {
        dst: st,
        obj: Reg(1),
        field: states_f,
    });
    a.jmp(JNull { reg: st, offset: 0 }, "ret");
    a.op(Field {
        dst: ad,
        obj: st,
        field: proxy_arr_f,
    });
    a.jmp(JNull { reg: ad, offset: 0 }, "ret");
    a.op(SafeCast { dst: list, src: ad });
    a.jmp(
        JNull {
            reg: list,
            offset: 0,
        },
        "ret",
    );
    a.op(Null { dst: null_dist });
    a.op(Null { dst: u });
    a.op(GetGlobal {
        dst: d_cls,
        global: g.district_cls,
    });
    a.op(GetGlobal {
        dst: s_cls,
        global: g.slot_cls,
    });
    a.op(Int { dst: i, ptr: zero });
    a.loop_head("next");
    a.op(Field {
        dst: n,
        obj: list,
        field: len_f,
    });
    a.jmp(
        JSGte {
            a: i,
            b: n,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: buf,
        obj: list,
        field: raw_f,
    });
    a.op(GetArray {
        dst: elem,
        array: buf,
        index: i,
    });
    a.op(Incr { dst: i });
    a.jmp(
        JNull {
            reg: elem,
            offset: 0,
        },
        "next",
    );
    a.call(ok, check, &[d_cls, elem]);
    a.jmp(
        JFalse {
            cond: ok,
            offset: 0,
        },
        "try_slot",
    );
    a.op(SafeCast { dst: d, src: elem });
    a.jmp(JNull { reg: d, offset: 0 }, "next");
    a.op(SetField {
        obj: d,
        field: d_slots_f,
        src: null_arr,
    });
    a.jmp(JAlways { offset: 0 }, "next");

    a.label("try_slot");
    a.call(ok, check, &[s_cls, elem]);
    a.jmp(
        JFalse {
            cond: ok,
            offset: 0,
        },
        "next",
    );
    a.op(SafeCast { dst: s, src: elem });
    a.jmp(JNull { reg: s, offset: 0 }, "next");
    a.op(SetField {
        obj: s,
        field: s_dist_f,
        src: null_dist,
    });
    a.op(Field {
        dst: p,
        obj: s,
        field: s_place_f,
    });
    a.jmp(JNull { reg: p, offset: 0 }, "next");
    a.op(Bool {
        dst: bf,
        value: ValBool(false),
    });
    a.op(Ref { dst: rb, src: bf });
    a.call(pd_dyn, get_data, &[Reg(0), u, p, rb]);
    a.jmp(
        JNull {
            reg: pd_dyn,
            offset: 0,
        },
        "next",
    );
    a.op(SafeCast {
        dst: pd,
        src: pd_dyn,
    });
    a.jmp(JNull { reg: pd, offset: 0 }, "next");
    a.op(SetField {
        obj: pd,
        field: pd_dist_f,
        src: null_dist,
    });
    a.jmp(JAlways { offset: 0 }, "next");

    a.label("ret");
    a.op(Ret { ret: v });
    push_fn(c, vec![t.fief, t.city], t.void, r.0, a.finish(), dbg)
}

/// Calls `clearSelfEffectCache(null)` (which clears `mapApps` + optional caches) on the
/// root Fief holder and every built place's holder.
fn build_clear_all_holders(c: &mut Bytecode, t: &Types, dbg: usize) -> Result<RefFun> {
    let clear = checked(
        c,
        "clearSelfEffectCache",
        &[t.base_holder, t.ref_bool],
        t.void,
    )?;
    let get_slots = checked(c, "get_slots", &[t.district], t.arr)?;
    let get_data = checked(
        c,
        "getData",
        &[t.fief, t.unit, t.place, t.ref_bool],
        t.dynamic,
    )?;
    let root_f = field(c, t.fief, "effectsHolder")?.0;
    let pd_holder_f = field(c, t.place_data, "effectsHolder")?.0;
    let districts_f = typed(c, t.city, "districts", t.arr)?;
    let s_place_f = typed(c, t.slot, "fiefPlace", t.place)?;
    let len_f = typed(c, t.arr, "length", t.int)?;
    let raw_f = field(c, t.arr, "array")?.0;
    let zero = int_const(c, 0);

    let mut r = Regs(vec![t.fief, t.city]);
    let mut a = Asm::new();
    let v = r.r(t.void);
    let none = r.r(t.ref_bool);
    let root = r.r(t.root_holder);
    let ds = r.r(t.arr);
    let ss = r.r(t.arr);
    let di = r.r(t.int);
    let dn = r.r(t.int);
    let si = r.r(t.int);
    let sn = r.r(t.int);
    let buf = r.r(t.raw_arr);
    let tmp = r.r(t.dynamic);
    let d = r.r(t.district);
    let s = r.r(t.slot);
    let p = r.r(t.place);
    let u = r.r(t.unit);
    let bf = r.r(t.bool_t);
    let rb = r.r(t.ref_bool);
    let pd = r.r(t.place_data);
    let ph = r.r(t.place_holder);

    a.op(Null { dst: none });
    a.op(Null { dst: u });
    a.op(Field {
        dst: root,
        obj: Reg(0),
        field: root_f,
    });
    a.jmp(
        JNull {
            reg: root,
            offset: 0,
        },
        "places",
    );
    a.call(v, clear, &[root, none]);
    a.label("places");
    a.op(Field {
        dst: ds,
        obj: Reg(1),
        field: districts_f,
    });
    a.jmp(JNull { reg: ds, offset: 0 }, "ret");
    a.op(Int { dst: di, ptr: zero });
    a.loop_head("district");
    a.op(Field {
        dst: dn,
        obj: ds,
        field: len_f,
    });
    a.jmp(
        JSGte {
            a: di,
            b: dn,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: buf,
        obj: ds,
        field: raw_f,
    });
    a.op(GetArray {
        dst: tmp,
        array: buf,
        index: di,
    });
    a.op(Incr { dst: di });
    a.jmp(
        JNull {
            reg: tmp,
            offset: 0,
        },
        "district",
    );
    a.op(UnsafeCast { dst: d, src: tmp });
    a.call(ss, get_slots, &[d]);
    a.jmp(JNull { reg: ss, offset: 0 }, "district");
    a.op(Int { dst: si, ptr: zero });
    a.loop_head("slot");
    a.op(Field {
        dst: sn,
        obj: ss,
        field: len_f,
    });
    a.jmp(
        JSGte {
            a: si,
            b: sn,
            offset: 0,
        },
        "district_next",
    );
    a.op(Field {
        dst: buf,
        obj: ss,
        field: raw_f,
    });
    a.op(GetArray {
        dst: tmp,
        array: buf,
        index: si,
    });
    a.op(Incr { dst: si });
    a.jmp(
        JNull {
            reg: tmp,
            offset: 0,
        },
        "slot",
    );
    a.op(UnsafeCast { dst: s, src: tmp });
    a.op(Field {
        dst: p,
        obj: s,
        field: s_place_f,
    });
    a.jmp(JNull { reg: p, offset: 0 }, "slot");
    a.op(Bool {
        dst: bf,
        value: ValBool(false),
    });
    a.op(Ref { dst: rb, src: bf });
    a.call(tmp, get_data, &[Reg(0), u, p, rb]);
    a.jmp(
        JNull {
            reg: tmp,
            offset: 0,
        },
        "slot",
    );
    a.op(SafeCast { dst: pd, src: tmp });
    a.jmp(JNull { reg: pd, offset: 0 }, "slot");
    a.op(Field {
        dst: ph,
        obj: pd,
        field: pd_holder_f,
    });
    a.jmp(JNull { reg: ph, offset: 0 }, "slot");
    a.call(v, clear, &[ph, none]);
    a.jmp(JAlways { offset: 0 }, "slot");
    a.label("district_next");
    a.jmp(JAlways { offset: 0 }, "district");

    a.label("ret");
    a.op(Ret { ret: v });
    push_fn(c, vec![t.fief, t.city], t.void, r.0, a.finish(), dbg)
}

/// Runs once per frame from `Game.update` right after `initAlive`. Fast-paths out in 4 ops
/// when neither dirty flag is set; otherwise checks readiness and flushes effects (B1 order)
/// and/or local objects + view.
fn build_flush_fief(
    c: &mut Bytecode,
    t: &Types,
    g: &Globals,
    reset_fn: RefFun,
    clear_all_fn: RefFun,
    win_globals: &[RefGlobal; 4],
    dbg: usize,
) -> Result<RefFun> {
    let base_type = obj_type(c, "hl.BaseType")?;
    let check = checked(c, "check", &[base_type, t.dynamic], t.bool_t)?;
    let get_fief = checked(c, "get_fief", &[t.state], t.fief)?;
    let get_districts = checked(c, "get_districts", &[t.city], t.arr)?;
    let get_slots = checked(c, "get_slots", &[t.district], t.arr)?;
    let get_data = checked(
        c,
        "getData",
        &[t.fief, t.unit, t.place, t.ref_bool],
        t.dynamic,
    )?;
    let fief_init_effects = checked(c, "_initEffects", &[t.fief], t.void)?;
    let fief_update_effects = checked(c, "_updateEffects", &[t.fief], t.void)?;
    let pd_init_effects = checked(c, "initEffects", &[t.place_data], t.void)?;
    let holder_update = checked(c, "updateEffects", &[t.base_holder], t.void)?;
    let city_update_objects = checked(c, "_updateObjects", &[t.city], t.void)?;
    let city_update_view = checked(c, "_updateView", &[t.city], t.void)?;
    let get_window = checked(c, "getWindow", &[t.ctrl, t.string, t.dynamic], t.dynamic)?;
    let mark_rebuild = checked(c, "markForRebuild", &[t.win], t.void)?;
    let static_fn = |class, name, args: &[RefType], ret| -> Result<RefFun> {
        let f = crate::diag::static_fn(c, class, name)?;
        let ft = f.t.as_fun(c).context("static signature")?;
        if ft.args != args || ft.ret != ret {
            bail!("{class}.{name}: signature changed")
        }
        Ok(f.findex)
    };
    let std_string = static_fn("$Std", "string", &[t.dynamic], t.string)?;
    let str_add = static_fn("$String", "__add__", &[t.string, t.string], t.string)?;
    let println = static_fn("$Sys", "println", &[t.dynamic], t.void)?;

    let obj3d = obj_type(c, "h3d.scene.Object")?;
    let interact3d = obj_type(c, "h3d.scene.Interactive")?;
    let events_t = obj_type(c, EVENTS)?;
    let mode_base_t = field(c, t.game, "mode")?.1;
    let failed = job_xp::str_global(c, t.string, "mp: fief effects flush failed: ");

    let started_f = typed(c, t.game, "hasGameplayStarted", t.bool_t)?;
    let lock_alives_f = typed(c, t.game, "lockAlives", t.bool_t)?;
    let host_f = typed(c, t.game, "host", t.host)?;
    let syncing_f = typed(c, t.host, "syncingProperties", t.bool_t)?;
    let state_f = typed(c, t.game, "state", t.state)?;
    let world_f = typed(c, t.game, "world", t.world)?;
    let ctrl_f = typed(c, t.game, "ctrl", t.ctrl)?;
    let game_mode_f = field(c, t.game, "mode")?.0;
    let mesh_f = typed(c, t.world, "mesh", t.mesh)?;
    let sounds_f = typed(c, t.mesh, "sounds", t.arr)?;
    let roads_f = typed(c, t.mesh, "roadsMap", t.smap)?;
    let city_f = typed(c, t.fief, "city", t.city)?;
    let level_f = typed(c, t.fief, "level", t.int)?;
    let events_f = typed(c, t.fief, "events", events_t)?;
    let root_f = field(c, t.fief, "effectsHolder")?.0;
    let pd_holder_f = field(c, t.place_data, "effectsHolder")?.0;
    let districts_f = typed(c, t.city, "districts", t.arr)?;
    let city_states_f = typed(c, t.city, "states", t.arr_proxy)?;
    let proxy_arr_f = typed(c, t.arr_proxy, "array", t.arr_dyn)?;
    let city_obj_f = typed(c, t.city, "obj", obj3d)?;
    let d_interact_f = typed(c, t.district, "interact", interact3d)?;
    let s_interact_f = typed(c, t.slot, "interact", interact3d)?;
    let s_obj_f = typed(c, t.slot, "obj", obj3d)?;
    let s_place_f = typed(c, t.slot, "fiefPlace", t.place)?;
    let p_obj_f = typed(c, t.place, "obj", obj3d)?;
    let len_f = typed(c, t.arr, "length", t.int)?;
    let raw_f = field(c, t.arr, "array")?.0;
    let zero = int_const(c, 0);

    let mut r = Regs(vec![t.game]);
    let mut a = Asm::new();
    let v = r.r(t.void);
    let b = r.r(t.bool_t);
    let z = r.r(t.int);
    let host = r.r(t.host);
    let st = r.r(t.state);
    let fief = r.r(t.fief);
    let city = r.r(t.city);
    let c_states = r.r(t.arr_proxy);
    let c_states_arr = r.r(t.arr_dyn);
    let level = r.r(t.int);
    let evs = r.r(events_t);
    let world = r.r(t.world);
    let mesh = r.r(t.mesh);
    let sounds = r.r(t.arr);
    let roads = r.r(t.smap);
    let ds = r.r(t.arr);
    let ss = r.r(t.arr);
    let null_arr = r.r(t.arr);
    let di = r.r(t.int);
    let dn = r.r(t.int);
    let si = r.r(t.int);
    let sn = r.r(t.int);
    let buf = r.r(t.raw_arr);
    let tmp = r.r(t.dynamic);
    let d = r.r(t.district);
    let s = r.r(t.slot);
    let p = r.r(t.place);
    let u = r.r(t.unit);
    let bf = r.r(t.bool_t);
    let rb = r.r(t.ref_bool);
    let pd = r.r(t.place_data);
    let root = r.r(t.root_holder);
    let ph = r.r(t.place_holder);
    let exc = r.r(t.dynamic);
    let ctrl = r.r(t.ctrl);
    let wname = r.r(t.string);
    let filter = r.r(t.dynamic);
    let win = r.r(t.win);
    let o3d = r.r(obj3d);
    let inter = r.r(interact3d);
    let gmode = r.r(mode_base_t);
    let m_cls = r.r(t.mode_cls_t);
    let why = r.r(t.string);

    // Fast path: exit immediately if no dirty flag is set.
    a.op(GetGlobal {
        dst: b,
        global: g.objects_dirty,
    });
    a.jmp(JTrue { cond: b, offset: 0 }, "ready");
    a.op(GetGlobal {
        dst: b,
        global: g.effects_dirty,
    });
    a.jmp(JTrue { cond: b, offset: 0 }, "ready");
    a.op(GetGlobal {
        dst: b,
        global: g.view_dirty,
    });
    a.jmp(JFalse { cond: b, offset: 0 }, "ret");

    // Common readiness checks before clearing any dirty flag.
    a.label("ready");
    a.op(Field {
        dst: b,
        obj: Reg(0),
        field: started_f,
    });
    a.jmp(JFalse { cond: b, offset: 0 }, "ret");
    a.op(Field {
        dst: b,
        obj: Reg(0),
        field: lock_alives_f,
    });
    a.jmp(JTrue { cond: b, offset: 0 }, "ret");
    a.op(Field {
        dst: host,
        obj: Reg(0),
        field: host_f,
    });
    a.jmp(
        JNull {
            reg: host,
            offset: 0,
        },
        "host_ok",
    );
    a.op(Field {
        dst: b,
        obj: host,
        field: syncing_f,
    });
    a.jmp(JTrue { cond: b, offset: 0 }, "ret");
    a.label("host_ok");
    a.op(Field {
        dst: st,
        obj: Reg(0),
        field: state_f,
    });
    a.jmp(JNull { reg: st, offset: 0 }, "ret");
    a.call(fief, get_fief, &[st]);
    a.jmp(
        JNull {
            reg: fief,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: city,
        obj: fief,
        field: city_f,
    });
    a.jmp(
        JNull {
            reg: city,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: c_states,
        obj: city,
        field: city_states_f,
    });
    a.jmp(
        JNull {
            reg: c_states,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: c_states_arr,
        obj: c_states,
        field: proxy_arr_f,
    });
    a.jmp(
        JNull {
            reg: c_states_arr,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: evs,
        obj: fief,
        field: events_f,
    });
    a.jmp(
        JNull {
            reg: evs,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: world,
        obj: Reg(0),
        field: world_f,
    });
    a.jmp(
        JNull {
            reg: world,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: mesh,
        obj: world,
        field: mesh_f,
    });
    a.jmp(
        JNull {
            reg: mesh,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: sounds,
        obj: mesh,
        field: sounds_f,
    });
    a.jmp(
        JNull {
            reg: sounds,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: roads,
        obj: mesh,
        field: roads_f,
    });
    a.jmp(
        JNull {
            reg: roads,
            offset: 0,
        },
        "ret",
    );

    a.op(Int { dst: z, ptr: zero });
    a.op(Null { dst: u });
    a.op(Null { dst: null_arr });

    // Helper closure to iterate every built slot's placeData in `ds` without creating missing ones.
    // The slot loop leaves through `next_lbl`, after its last back edge (asm.rs overlapping_loops).
    let emit_slot_loop = |a: &mut Asm,
                          d_lbl: &'static str,
                          s_lbl: &'static str,
                          next_lbl: &'static str,
                          done_lbl: &'static str,
                          on_null_pd: &'static str,
                          body: &dyn Fn(&mut Asm)| {
        a.op(Int { dst: di, ptr: zero });
        a.loop_head(d_lbl);
        a.op(Field {
            dst: dn,
            obj: ds,
            field: len_f,
        });
        a.jmp(
            JSGte {
                a: di,
                b: dn,
                offset: 0,
            },
            done_lbl,
        );
        a.op(Field {
            dst: buf,
            obj: ds,
            field: raw_f,
        });
        a.op(GetArray {
            dst: tmp,
            array: buf,
            index: di,
        });
        a.op(Incr { dst: di });
        a.jmp(
            JNull {
                reg: tmp,
                offset: 0,
            },
            d_lbl,
        );
        a.op(UnsafeCast { dst: d, src: tmp });
        a.call(ss, get_slots, &[d]);
        a.jmp(JNull { reg: ss, offset: 0 }, d_lbl);
        a.op(Int { dst: si, ptr: zero });
        a.loop_head(s_lbl);
        a.op(Field {
            dst: sn,
            obj: ss,
            field: len_f,
        });
        a.jmp(
            JSGte {
                a: si,
                b: sn,
                offset: 0,
            },
            next_lbl,
        );
        a.op(Field {
            dst: buf,
            obj: ss,
            field: raw_f,
        });
        a.op(GetArray {
            dst: tmp,
            array: buf,
            index: si,
        });
        a.op(Incr { dst: si });
        a.jmp(
            JNull {
                reg: tmp,
                offset: 0,
            },
            s_lbl,
        );
        a.op(UnsafeCast { dst: s, src: tmp });
        a.op(Field {
            dst: p,
            obj: s,
            field: s_place_f,
        });
        a.jmp(JNull { reg: p, offset: 0 }, s_lbl);
        a.op(Bool {
            dst: bf,
            value: ValBool(false),
        });
        a.op(Ref { dst: rb, src: bf });
        a.call(tmp, get_data, &[fief, u, p, rb]);
        a.jmp(
            JNull {
                reg: tmp,
                offset: 0,
            },
            on_null_pd,
        );
        a.op(SafeCast { dst: pd, src: tmp });
        a.jmp(JNull { reg: pd, offset: 0 }, on_null_pd);
        body(a);
        a.jmp(JAlways { offset: 0 }, s_lbl);
        a.label(next_lbl);
        a.jmp(JAlways { offset: 0 }, d_lbl);
    };

    // ---------- Objects flush (runs first so structural changes refresh caches before effects) ----------
    a.op(GetGlobal {
        dst: b,
        global: g.objects_dirty,
    });
    a.jmp(JFalse { cond: b, offset: 0 }, "check_effects");
    a.op(Field {
        dst: o3d,
        obj: city,
        field: city_obj_f,
    });
    a.jmp(
        JNull {
            reg: o3d,
            offset: 0,
        },
        "ret",
    );
    a.call(v, reset_fn, &[fief, city]);
    a.call(ds, get_districts, &[city]);
    a.jmp(JNull { reg: ds, offset: 0 }, "check_effects");
    a.op(Field {
        dst: dn,
        obj: ds,
        field: len_f,
    });
    a.jmp(
        JSGt {
            a: dn,
            b: z,
            offset: 0,
        },
        "obj_run",
    );
    a.op(SetField {
        obj: city,
        field: districts_f,
        src: null_arr,
    });
    a.jmp(JAlways { offset: 0 }, "check_effects");

    a.label("obj_run");
    a.op(Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(SetGlobal {
        global: g.objects_dirty,
        src: b,
    });
    a.call(v, city_update_objects, &[city]);
    a.op(Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(SetGlobal {
        global: g.view_dirty,
        src: b,
    });

    // ---------- Effects flush ----------
    a.label("check_effects");
    a.op(GetGlobal {
        dst: b,
        global: g.effects_dirty,
    });
    a.jmp(JFalse { cond: b, offset: 0 }, "check_view");
    a.op(Field {
        dst: level,
        obj: fief,
        field: level_f,
    });
    a.jmp(
        JSGt {
            a: level,
            b: z,
            offset: 0,
        },
        "eff_districts",
    );
    // Level-0 Fief has no active effects; clear flag so we do not spin every frame.
    a.op(Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(SetGlobal {
        global: g.effects_dirty,
        src: b,
    });
    a.jmp(JAlways { offset: 0 }, "check_view");

    // Reuse populated city.districts to avoid per-frame reset_caches churn while waiting on placeData.
    a.label("eff_districts");
    a.op(Field {
        dst: ds,
        obj: city,
        field: districts_f,
    });
    a.jmp(JNull { reg: ds, offset: 0 }, "eff_reset");
    a.op(Field {
        dst: dn,
        obj: ds,
        field: len_f,
    });
    a.jmp(
        JSGt {
            a: dn,
            b: z,
            offset: 0,
        },
        "eff_precheck",
    );
    a.label("eff_reset");
    a.call(v, reset_fn, &[fief, city]);
    a.call(ds, get_districts, &[city]);
    a.jmp(JNull { reg: ds, offset: 0 }, "check_view");
    a.op(Field {
        dst: dn,
        obj: ds,
        field: len_f,
    });
    a.jmp(
        JSGt {
            a: dn,
            b: z,
            offset: 0,
        },
        "eff_precheck",
    );
    a.op(SetField {
        obj: city,
        field: districts_f,
        src: null_arr,
    });
    a.jmp(JAlways { offset: 0 }, "check_view");

    // Pre-check: every built place must already have persistent FiefPlaceData.
    a.label("eff_precheck");
    emit_slot_loop(
        &mut a,
        "pre_d",
        "pre_s",
        "pre_next",
        "eff_run",
        "check_view",
        &|_| {},
    );

    a.label("eff_run");
    // Clear dirty before running work so any re-dirty triggered during work is kept.
    a.op(Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(SetGlobal {
        global: g.effects_dirty,
        src: b,
    });
    a.op(Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(SetGlobal {
        global: g.in_flush,
        src: b,
    });
    a.jmp(Trap { exc, offset: 0 }, "eff_catch");

    // Ensure root and all built places have initialized holders.
    a.op(Field {
        dst: root,
        obj: fief,
        field: root_f,
    });
    a.jmp(
        JNotNull {
            reg: root,
            offset: 0,
        },
        "init_places",
    );
    a.call(v, fief_init_effects, &[fief]);

    a.label("init_places");
    emit_slot_loop(
        &mut a,
        "ini_d",
        "ini_s",
        "ini_next",
        "b1_step1",
        "ini_s",
        &|a| {
            a.op(Field {
                dst: ph,
                obj: pd,
                field: pd_holder_f,
            });
            a.jmp(JNotNull { reg: ph, offset: 0 }, "ini_s");
            a.call(v, pd_init_effects, &[pd]);
        },
    );

    // B1 order:
    // 1. Vanilla _updateEffects (effect 57 + _updatePopRatios)
    a.label("b1_step1");
    a.call(v, fief_update_effects, &[fief]);
    // 2. Clear caches (incl. mapApps) on root + all built places
    a.call(v, clear_all_fn, &[fief, city]);
    // 3. Root effectsHolder.updateEffects()
    a.op(Field {
        dst: root,
        obj: fief,
        field: root_f,
    });
    a.jmp(
        JNull {
            reg: root,
            offset: 0,
        },
        "b1_step4",
    );
    a.call(v, holder_update, &[root]);
    // 4. Every built placeData.effectsHolder.updateEffects()
    a.label("b1_step4");
    emit_slot_loop(
        &mut a,
        "upd_d",
        "upd_s",
        "upd_next",
        "b1_step5",
        "upd_s",
        &|a| {
            a.op(Field {
                dst: ph,
                obj: pd,
                field: pd_holder_f,
            });
            a.jmp(JNull { reg: ph, offset: 0 }, "upd_s");
            a.call(v, holder_update, &[ph]);
        },
    );
    // 5. Final clearSelfEffectCache (incl. mapApps) on root + all built places
    a.label("b1_step5");
    a.call(v, clear_all_fn, &[fief, city]);
    // 6. Rebuild open Fief windows
    a.op(Field {
        dst: ctrl,
        obj: Reg(0),
        field: ctrl_f,
    });
    a.jmp(
        JNull {
            reg: ctrl,
            offset: 0,
        },
        "eff_endtrap",
    );
    a.op(Null { dst: filter });
    for (class, &wg) in WINDOWS.iter().zip(win_globals) {
        a.op(GetGlobal {
            dst: wname,
            global: wg,
        });
        a.call(tmp, get_window, &[ctrl, wname, filter]);
        a.jmp(
            JNull {
                reg: tmp,
                offset: 0,
            },
            class,
        );
        a.op(SafeCast { dst: win, src: tmp });
        a.jmp(
            JNull {
                reg: win,
                offset: 0,
            },
            class,
        );
        a.call(v, mark_rebuild, &[win]);
        a.label(class);
    }

    a.label("eff_endtrap");
    a.op(EndTrap { exc });
    a.op(Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(SetGlobal {
        global: g.in_flush,
        src: b,
    });
    a.jmp(JAlways { offset: 0 }, "check_view");

    a.label("eff_catch");
    a.op(Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(SetGlobal {
        global: g.in_flush,
        src: b,
    });
    // The game's own report of the rethrown error is capped and drops repeats.
    a.op(GetGlobal {
        dst: wname,
        global: failed,
    });
    a.call(why, std_string, &[exc]);
    a.call(wname, str_add, &[wname, why]);
    a.op(Mov {
        dst: tmp,
        src: wname,
    });
    a.call(v, println, &[tmp]);
    a.op(Rethrow { exc });

    // ---------- Deferred view flush (independent of objects_dirty) ----------
    a.label("check_view");
    a.op(GetGlobal {
        dst: b,
        global: g.view_dirty,
    });
    a.jmp(JFalse { cond: b, offset: 0 }, "ret");

    // Outside FiefMode, _updateView only calls uiDirty(); inside FiefMode, require every
    // district/slot interact + position object to be ready, otherwise keep view_dirty = true.
    a.op(Field {
        dst: gmode,
        obj: Reg(0),
        field: game_mode_f,
    });
    a.op(GetGlobal {
        dst: m_cls,
        global: g.mode_cls,
    });
    a.call(b, check, &[m_cls, gmode]);
    a.jmp(JFalse { cond: b, offset: 0 }, "do_view");

    a.call(ds, get_districts, &[city]);
    a.jmp(JNull { reg: ds, offset: 0 }, "ret");
    a.op(Field {
        dst: dn,
        obj: ds,
        field: len_f,
    });
    a.jmp(
        JSGt {
            a: dn,
            b: z,
            offset: 0,
        },
        "vr_init",
    );
    a.op(SetField {
        obj: city,
        field: districts_f,
        src: null_arr,
    });
    a.jmp(JAlways { offset: 0 }, "ret");

    a.label("vr_init");
    a.op(Int { dst: di, ptr: zero });
    a.loop_head("vr_d");
    a.op(Field {
        dst: dn,
        obj: ds,
        field: len_f,
    });
    a.jmp(
        JSGte {
            a: di,
            b: dn,
            offset: 0,
        },
        "do_view",
    );
    a.op(Field {
        dst: buf,
        obj: ds,
        field: raw_f,
    });
    a.op(GetArray {
        dst: tmp,
        array: buf,
        index: di,
    });
    a.op(Incr { dst: di });
    a.jmp(
        JNull {
            reg: tmp,
            offset: 0,
        },
        "vr_d",
    );
    a.op(UnsafeCast { dst: d, src: tmp });
    a.op(Field {
        dst: inter,
        obj: d,
        field: d_interact_f,
    });
    a.jmp(
        JNull {
            reg: inter,
            offset: 0,
        },
        "ret",
    );
    a.call(ss, get_slots, &[d]);
    a.jmp(JNull { reg: ss, offset: 0 }, "vr_d");
    a.op(Int { dst: si, ptr: zero });
    a.loop_head("vr_s");
    a.op(Field {
        dst: sn,
        obj: ss,
        field: len_f,
    });
    a.jmp(
        JSGte {
            a: si,
            b: sn,
            offset: 0,
        },
        "vr_d_next",
    );
    a.op(Field {
        dst: buf,
        obj: ss,
        field: raw_f,
    });
    a.op(GetArray {
        dst: tmp,
        array: buf,
        index: si,
    });
    a.op(Incr { dst: si });
    a.jmp(
        JNull {
            reg: tmp,
            offset: 0,
        },
        "vr_s",
    );
    a.op(UnsafeCast { dst: s, src: tmp });
    a.op(Field {
        dst: inter,
        obj: s,
        field: s_interact_f,
    });
    a.jmp(
        JNull {
            reg: inter,
            offset: 0,
        },
        "ret",
    );
    a.op(Field {
        dst: p,
        obj: s,
        field: s_place_f,
    });
    a.jmp(JNull { reg: p, offset: 0 }, "vr_slot_obj");
    a.op(Field {
        dst: o3d,
        obj: p,
        field: p_obj_f,
    });
    a.jmp(
        JNotNull {
            reg: o3d,
            offset: 0,
        },
        "vr_s",
    );
    a.label("vr_slot_obj");
    a.op(Field {
        dst: o3d,
        obj: s,
        field: s_obj_f,
    });
    a.jmp(
        JNull {
            reg: o3d,
            offset: 0,
        },
        "ret",
    );
    a.jmp(JAlways { offset: 0 }, "vr_s");
    a.label("vr_d_next");
    a.jmp(JAlways { offset: 0 }, "vr_d");

    a.label("do_view");
    a.op(Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(SetGlobal {
        global: g.view_dirty,
        src: b,
    });
    a.call(v, city_update_view, &[city]);

    a.label("ret");
    a.op(Ret { ret: v });
    push_fn(c, vec![t.game], t.void, r.0, a.finish(), dbg)
}

#[cfg(test)]
mod tests;
