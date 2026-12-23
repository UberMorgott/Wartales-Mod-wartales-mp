// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
use crate::asm::testutil::{
    check_flow, check_types, read, traps_ok, unreachable_ops, write, Breaker, HLBOOT,
};
use crate::testsim::{Sim, V};
use crate::*;
use hlbc::types::RefGlobal;

const SDLBOOT: &str = r"D:\Steam\steamapps\common\Wartales\sdlboot.dat";

fn find_fi(code: &Bytecode, class: &str, name: &str) -> usize {
    let f = method(code, obj_type(code, class).unwrap(), name).unwrap();
    fun_index(code, f.findex).unwrap()
}

/// Extracts `(g_objects_dirty, g_effects_dirty, g_view_dirty, g_in_flush)` from the 4
/// `SetGlobal` ops prepended to `Game.dispose`.
fn extract_globals(code: &Bytecode) -> (RefGlobal, RefGlobal, RefGlobal, RefGlobal) {
    let f = &code.functions[game_dispose_fi(code).unwrap()];
    let [Opcode::Bool { .. }, Opcode::SetGlobal { global: g_obj, .. }, Opcode::SetGlobal { global: g_eff, .. }, Opcode::SetGlobal { global: g_view, .. }, Opcode::SetGlobal { global: g_in, .. }] =
        f.ops[0..5]
    else {
        panic!("Game.dispose does not start with fief_sync global resets");
    };
    (g_obj, g_eff, g_view, g_in)
}

#[test]
fn fief_sites_types_and_rollback() {
    use Opcode::*;
    for path in [HLBOOT, SDLBOOT] {
        let Ok(image) = std::fs::read(path) else {
            continue;
        };
        let mut c = read(&image);
        let orig_n = c.functions.len();
        let orig_getter = c.functions[find_fi(&c, super::CITY, "get_districts")].clone();
        let orig_city_upd = c.functions[find_fi(&c, super::CITY, "update")].clone();

        // Rollback tests: breaking any validated site must fail and leave image byte-identical.
        let breakers: [Breaker; 8] = [
            (
                "FiefCity._updateObjects",
                Box::new(|code| {
                    let fi = find_fi(code, super::CITY, "_updateObjects");
                    code.functions[fi].ops[391] = Nop;
                }),
            ),
            (
                "FiefDistrict.updateInteract",
                Box::new(|code| {
                    let fi = find_fi(code, super::DISTRICT, "updateInteract");
                    code.functions[fi].ops[0] = Nop;
                }),
            ),
            (
                "FiefSlot.updateInteracts",
                Box::new(|code| {
                    let fi = find_fi(code, super::SLOT, "updateInteracts");
                    code.functions[fi].ops[54] = Nop;
                }),
            ),
            (
                "clearSelfEffectCache",
                Box::new(|code| {
                    let fi = find_fi(code, super::HOLDER, "clearSelfEffectCache");
                    code.functions[fi].ops[5] = Nop;
                }),
            ),
            (
                "Fief.onRest",
                Box::new(|code| {
                    let fi = find_fi(code, super::FIEF, "onRest");
                    code.functions[fi].ops[346] = Nop;
                }),
            ),
            (
                "FiefCounterDisplay.update",
                Box::new(|code| {
                    let fi = find_fi(code, super::COUNTER_DISPLAY, "update");
                    code.functions[fi].ops[7] = Nop;
                }),
            ),
            (
                "Fief.networkSync",
                Box::new(|code| {
                    let fi = find_fi(code, super::FIEF, "networkSync");
                    let set_lvl = method(code, obj_type(code, super::FIEF).unwrap(), "set_level")
                        .unwrap()
                        .findex;
                    for op in &mut code.functions[fi].ops {
                        if matches!(*op, Call2 { fun, .. } if fun == set_lvl) {
                            *op = Nop;
                        }
                    }
                }),
            ),
            (
                "ent.Place.networkSync",
                Box::new(|code| {
                    let fi = find_fi(code, super::PLACE, "networkSync");
                    let set_sd = method(
                        code,
                        obj_type(code, super::PLACE).unwrap(),
                        "set_systemData",
                    )
                    .unwrap()
                    .findex;
                    for op in &mut code.functions[fi].ops {
                        if matches!(*op, Call2 { fun, .. } if fun == set_sd) {
                            *op = Nop;
                        }
                    }
                }),
            ),
        ];
        for (name, break_it) in breakers {
            let mut broken = read(&image);
            break_it(&mut broken);
            let before = write(&broken);
            let snap = crate::asm::Snap::take(&broken);
            let res = super::patch(&mut broken);
            assert!(res.is_err(), "{path}: breaker {name} should fail");
            snap.restore(&mut broken);
            assert!(
                before == write(&broken),
                "{path}: breaker {name} mutated image"
            );
        }

        // Apply pass and round-trip serialize.
        super::patch(&mut c).unwrap();
        let patched_bytes = write(&c);
        let c = read(&patched_bytes);
        assert_eq!(c.functions.len(), orig_n + 3, "{path}: expected 3 helpers");

        // Dead patches removed: get_districts and FiefCity.update are untouched.
        assert!(crate::asm::testutil::same(
            &orig_getter,
            &c.functions[find_fi(&c, super::CITY, "get_districts")]
        ));
        assert!(crate::asm::testutil::same(
            &orig_city_upd,
            &c.functions[find_fi(&c, super::CITY, "update")]
        ));

        let build = find_fi(&c, super::SLOT, "buildPlace__impl");
        let InstanceClosure { fun: comp_fun, .. } = c.functions[build].ops[69] else {
            panic!()
        };
        let complete = fun_index(&c, comp_fun).unwrap();
        let city_upd_obj = find_fi(&c, super::CITY, "_updateObjects");
        let on_rest = find_fi(&c, super::FIEF, "onRest");
        let game_upd = find_fi(&c, "Game", "update");
        let flush_findex = c.functions[orig_n + 2].findex;

        let touched = [
            find_fi(&c, "Game", "dispose"),
            game_upd,
            find_fi(&c, super::DISTRICT, "updateObjects"),
            find_fi(&c, super::DISTRICT, "updateInteract"),
            find_fi(&c, super::SLOT, "updateObject"),
            find_fi(&c, super::SLOT, "updateInteracts"),
            city_upd_obj,
            find_fi(&c, super::HOLDER, "clearSelfEffectCache"),
            find_fi(&c, super::MODE, "onSwitched"),
            find_fi(&c, super::FIEF, "_updateEffects"),
            find_fi(&c, super::FIEF, "addGoal"),
            find_fi(&c, super::FIEF, "removeGoal__impl"),
            complete,
            find_fi(&c, super::GOAL, "success__impl"),
            on_rest,
            find_fi(&c, super::FIEF, "addPopulationType__impl"),
            find_fi(&c, super::FIEF, "setRelation__impl"),
            find_fi(&c, super::FIEF, "clearRelations__impl"),
            find_fi(&c, super::FIEF, "networkSync"),
            find_fi(&c, super::PLACE_DATA, "networkSync"),
            find_fi(&c, super::SLOT, "networkSync"),
            find_fi(&c, super::GOAL, "networkSync"),
            find_fi(&c, super::PLACE, "networkSync"),
            find_fi(&c, super::GARRISON, "networkSync"),
            find_fi(&c, super::EVENTS, "networkSync"),
            find_fi(&c, super::COUNTER_DISPLAY, "update"),
            orig_n,
            orig_n + 1,
            orig_n + 2,
        ];
        for i in touched {
            let f = &c.functions[i];
            check_flow(f);
            assert_eq!(
                unreachable_ops(f),
                Vec::<usize>::new(),
                "{path} fn@{} ({})",
                f.findex.0,
                s(&c, f.name)
            );
            if i == orig_n + 2 {
                assert_eq!(traps_ok(f), 1, "{path} flush_fief trap");
            }
            if i == city_upd_obj {
                // Vanilla op 478 find() takes a covariant closure outside check_types' model.
                check_types(&c, f, 0..478);
                check_types(&c, f, 479..f.ops.len());
            } else if i == game_upd || i == complete {
                // Verify our inserted ops specifically; vanilla Game.update/complete have unrelated
                // covariant closures (e.g. BaseUI.getWindow / Prefab.findAll).
                if i == game_upd {
                    check_types(&c, f, 0..12);
                } else {
                    check_types(&c, f, f.ops.len() - 4..f.ops.len());
                }
            } else {
                check_types(&c, f, 0..f.ops.len());
            }
        }
        assert!(jit_names::offending(&c).is_empty(), "{path}: jit_names");

        // Verify jit_globals cleanly boxes all 4 bool globals.
        let mut boxed = read(&patched_bytes);
        jit_globals::patch_jit_globals(&mut boxed);
        assert!(
            jit_globals::offending(&boxed).is_empty(),
            "{path}: jit_globals"
        );

        // Verify key structural invariants.
        assert!(calls(&c.functions[game_upd], flush_findex));
        assert!(matches!(c.functions[on_rest].ops[346], Nop));
        assert_eq!(jump_targets(&c.functions[on_rest], 359), [426]);
        assert!(matches!(
            c.functions[on_rest].ops[426],
            Call1 { fun, arg0: Reg(0), .. } if fname(&c, fun) == "updateEffects"
        ));
        assert!(matches!(
            c.functions[city_upd_obj].ops[391],
            JNull { offset: 5, .. }
        ));
        // FiefMode.onSwitched no longer calls _initEffects synchronously.
        let init_eff = method(&c, obj_type(&c, super::FIEF).unwrap(), "_initEffects")
            .unwrap()
            .findex;
        assert!(!calls(
            &c.functions[find_fi(&c, super::MODE, "onSwitched")],
            init_eff
        ));
    }
}

#[test]
fn fief_sync_behaviour() {
    for path in [HLBOOT, SDLBOOT] {
        let Ok(image) = std::fs::read(path) else {
            continue;
        };
        let mut code = read(&image);
        let orig_n = code.functions.len();
        super::patch(&mut code).unwrap();
        let code = read(&write(&code));
        let (g_obj, g_eff, g_view, g_in) = extract_globals(&code);
        let reset_fn = code.functions[orig_n].findex;
        let flush_fn = code.functions[orig_n + 2].findex;

        let ty = |name| obj_type(&code, name).unwrap();
        let fld = |t, name| field(&code, t, name).unwrap().0;

        let game_t = ty("Game");
        let host_t = field(&code, game_t, "host").unwrap().1;
        let world_t = ty("world.World");
        let mesh_t = ty("world.WorldMesh");
        let fief_t = ty(super::FIEF);
        let city_t = ty(super::CITY);
        let dist_t = ty(super::DISTRICT);
        let slot_t = ty(super::SLOT);
        let pd_t = ty(super::PLACE_DATA);
        let place_t = ty(super::PLACE);
        let garrison_t = ty(super::GARRISON);
        let base_t = ty(super::HOLDER);
        let cd_t = ty(super::COUNTER_DISPLAY);
        let arr_t = ty("hl.types.ArrayObj");
        let proxy_t = ty("hxbit.ArrayProxyData");

        let len_f = fld(arr_t, "length");
        let raw_f = fld(arr_t, "array");
        let proxy_arr_f = fld(proxy_t, "array");

        let city_districts_f = fld(city_t, "districts");
        let city_states_f = fld(city_t, "states");
        let city_obj_f = fld(city_t, "obj");
        let dist_obj_f = fld(dist_t, "obj");
        let dist_slots_f = fld(dist_t, "slots");
        let dist_interact_f = fld(dist_t, "interact");
        let slot_obj_f = fld(slot_t, "obj");
        let slot_interact_f = fld(slot_t, "interact");
        let slot_dist_f = fld(slot_t, "district");
        let slot_place_f = fld(slot_t, "fiefPlace");
        let pd_dist_f = fld(pd_t, "district");
        let pd_holder_f = fld(pd_t, "effectsHolder");
        let place_obj_f = fld(place_t, "obj");
        let fief_holder_f = fld(fief_t, "effectsHolder");
        let fief_city_f = fld(fief_t, "city");
        let fief_level_f = fld(fief_t, "level");
        let fief_events_f = fld(fief_t, "events");

        let dist_cls_g = class_global(&code, super::DISTRICT).unwrap().0;
        let slot_cls_g = class_global(&code, super::SLOT).unwrap().0;
        let mode_cls_g = class_global(&code, super::MODE).unwrap().0;
        let city_cls_g = class_global(&code, super::CITY).unwrap().0;

        let mut sim = Sim::new(
            &code,
            orig_n,
            |c, fun, a| {
                let name = fname(&code, fun);
                match name {
                    "check" => {
                        let want = &a[0];
                        let obj = &a[1];
                        let ok = *obj != V::Null && c.key_get(obj, "cls") == *want;
                        Some(V::B(ok))
                    }
                    "get_fief" => Some(c.map("sim", "fief")),
                    "get_districts" => {
                        let ds = c.map("sim", "districts");
                        c.set(&a[0], city_districts_f, ds.clone());
                        Some(ds)
                    }
                    "get_slots" => Some(c.map("sim", "slots")),
                    "getData" => {
                        assert_eq!(a[1], V::Null);
                        // Must always pass create = false!
                        assert_eq!(a[3], V::B(false), "getData must pass &false");
                        let key = format!("{:?}", a[2]);
                        Some(c.map("pd", &key))
                    }
                    "_initEffects" => {
                        c.log.push(("_initEffects", a.to_vec()));
                        let root = c.map("sim", "root_holder");
                        c.set(&a[0], fief_holder_f, root);
                        Some(V::Null)
                    }
                    "initEffects" => {
                        c.log.push(("pd.initEffects", a.to_vec()));
                        let ph = c.map("sim", "place_holder");
                        c.set(&a[0], pd_holder_f, ph);
                        Some(V::Null)
                    }
                    "_updateEffects" => {
                        c.log.push((
                            "_updateEffects",
                            vec![
                                a[0].clone(),
                                c.globals.get(&g_in.0).cloned().unwrap_or(V::Null),
                            ],
                        ));
                        Some(V::Null)
                    }
                    "clearSelfEffectCache" => {
                        c.log.push(("clearSelfEffectCache", a.to_vec()));
                        Some(V::Null)
                    }
                    "updateEffects" => {
                        c.log.push(("holder.updateEffects", a.to_vec()));
                        Some(V::Null)
                    }
                    "_updateObjects" => {
                        c.log.push(("_updateObjects", a.to_vec()));
                        Some(V::Null)
                    }
                    "_updateView" => {
                        c.log.push(("_updateView", a.to_vec()));
                        Some(V::Null)
                    }
                    "getWindow" => {
                        if c.map("sim", "closed") == a[1] {
                            Some(V::Null)
                        } else {
                            Some(a[1].clone())
                        }
                    }
                    "markForRebuild" => {
                        c.log.push(("markForRebuild", a.to_vec()));
                        Some(V::Null)
                    }
                    "clear" => {
                        c.log.push(("smap.clear", a.to_vec()));
                        Some(V::Null)
                    }
                    "removeChildren" => {
                        c.log.push(("removeChildren", a.to_vec()));
                        Some(V::Null)
                    }
                    "setObject" => {
                        c.log.push(("setObject", a.to_vec()));
                        Some(V::Null)
                    }
                    "getCounterValue" => Some(c.map("cd", "value")),
                    "getCounterNeeds" => {
                        c.log.push(("getCounterNeeds", a.to_vec()));
                        Some(c.map("cd", "needs"))
                    }
                    "uiDirty" => {
                        c.log.push(("uiDirty", a.to_vec()));
                        Some(V::Null)
                    }
                    _ => None,
                }
            },
            |_, _, _| unreachable!(),
        );

        // Bind class globals as distinct marker values for `hl.BaseType.check` stub.
        sim.c
            .globals
            .insert(dist_cls_g.0, V::S("FiefDistrict".into()));
        sim.c.globals.insert(slot_cls_g.0, V::S("FiefSlot".into()));
        sim.c.globals.insert(mode_cls_g.0, V::S("FiefMode".into()));
        sim.c.globals.insert(city_cls_g.0, V::S("FiefCity".into()));

        // 1. Null-safety: FiefDistrict.updateObjects & updateInteract return when obj/interact == null.
        let dist_null = sim.c.obj(&[]);
        sim.run(
            method(&code, dist_t, "updateObjects").unwrap().findex,
            vec![dist_null.clone()],
        );
        sim.run(
            method(&code, dist_t, "updateInteract").unwrap().findex,
            vec![dist_null],
        );
        assert!(sim.c.log.is_empty());

        // 2. Null-safety: FiefSlot.updateObject & updateInteracts skip when obj/interact == null.
        let slot_obj_test = sim.c.obj(&[]);
        let slot_upd_f = method(&code, slot_t, "updateObject").unwrap().findex;
        sim.run(slot_upd_f, vec![slot_obj_test.clone()]);
        sim.run(
            method(&code, slot_t, "updateInteracts").unwrap().findex,
            vec![slot_obj_test.clone()],
        );
        assert!(sim.c.log.is_empty());
        let o3 = sim.c.obj(&[]);
        sim.c.set(&slot_obj_test, slot_obj_f, o3.clone());
        sim.run(slot_upd_f, vec![slot_obj_test.clone()]);
        assert_eq!(sim.c.take("removeChildren"), [vec![o3.clone()]]);
        assert_eq!(sim.c.take("setObject"), [vec![slot_obj_test, o3]]);

        // 3. Null-safety: FiefCity._updateObjects op 391 jumps to 397 when r56 == null.
        let city_upd_obj_f = method(&code, city_t, "_updateObjects").unwrap();
        let mut r = vec![V::Null; city_upd_obj_f.regs.len()];
        assert_eq!(
            sim.span(city_upd_obj_f.findex, &mut r, 391, &[392, 397]),
            397
        );

        // 4. clearSelfEffectCache clears mapApps even when both optional caches are null,
        // and clears each optional cache independently when the other is null.
        let clear_f = method(&code, base_t, "clearSelfEffectCache").unwrap();
        let map_apps_obj = sim.c.obj(&[]);
        let holder_only_map = sim.c.obj(&[(fld(base_t, "mapApps"), map_apps_obj.clone())]);
        sim.run(clear_f.findex, vec![holder_only_map, V::Null]);
        assert_eq!(sim.c.take("smap.clear"), [vec![map_apps_obj.clone()]]);

        let cache_entry = sim.c.obj(&[]);
        let cache_arr = sim.c.arr(len_f, raw_f, vec![V::Null, cache_entry.clone()]);
        for (fname_cache, stop, reg) in [("effectValCache", 32, 10), ("effectHasCache", 55, 13)] {
            let mut r = vec![V::Null; clear_f.regs.len()];
            r[0] = sim.c.obj(&[
                (fld(base_t, "mapApps"), map_apps_obj.clone()),
                (fld(base_t, fname_cache), cache_arr.clone()),
            ]);
            assert_eq!(sim.span(clear_f.findex, &mut r, 0, &[32, 55, 58]), stop);
            assert_eq!(sim.c.take("smap.clear"), [vec![map_apps_obj.clone()]]);
            assert_eq!(r[reg], cache_entry);
            assert_eq!(
                sim.span(clear_f.findex, &mut r, stop + 2, &[32, 55, 58]),
                58
            );
        }

        // 5. Game.dispose resets all 4 dirty/guard globals to false.
        sim.c.globals.insert(g_obj.0, V::B(true));
        sim.c.globals.insert(g_eff.0, V::B(true));
        sim.c.globals.insert(g_view.0, V::B(true));
        sim.c.globals.insert(g_in.0, V::B(true));
        let dispose_f = method(&code, game_t, "dispose").unwrap();
        let mut dr = vec![V::Null; dispose_f.regs.len()];
        assert_eq!(sim.span(dispose_f.findex, &mut dr, 0, &[5]), 5);
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_view.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_in.0), Some(&V::B(false)));

        // 6. Fief._updateEffects sets effects_dirty only when !in_flush.
        let upd_eff_f = method(&code, fief_t, "_updateEffects").unwrap();
        let mut ur = vec![V::Null; upd_eff_f.regs.len()];
        sim.c.globals.insert(g_in.0, V::B(true));
        sim.c.globals.insert(g_eff.0, V::B(false));
        assert_eq!(sim.span(upd_eff_f.findex, &mut ur, 64, &[68]), 68);
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(false)));
        sim.c.globals.insert(g_in.0, V::B(false));
        assert_eq!(sim.span(upd_eff_f.findex, &mut ur, 64, &[68]), 68);
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));

        // 7. Build a full Fief scene graph for reset_caches & flush_fief tests.
        let place_obj = sim.c.obj(&[]);
        let place = sim.c.obj(&[(place_obj_f, place_obj)]);
        let pd = sim.c.obj(&[]);
        let d_interact = sim.c.obj(&[]);
        let s_interact = sim.c.obj(&[]);
        let dist_obj = sim.c.obj(&[]);
        let dist = sim.c.obj(&[
            (dist_obj_f, dist_obj),
            (dist_interact_f, d_interact.clone()),
        ]);
        sim.c
            .key_set(&dist, "cls".into(), V::S("FiefDistrict".into()));
        let slot = sim.c.obj(&[
            (slot_place_f, place.clone()),
            (slot_dist_f, dist.clone()),
            (slot_interact_f, s_interact.clone()),
        ]);
        sim.c.key_set(&slot, "cls".into(), V::S("FiefSlot".into()));
        let slots_arr = sim.c.arr(len_f, raw_f, vec![slot.clone()]);
        sim.c.set(&dist, dist_slots_f, slots_arr.clone());
        sim.c.set(&pd, pd_dist_f, dist.clone());
        let states_arr = sim.c.arr(len_f, raw_f, vec![dist.clone(), slot.clone()]);
        let states_proxy = sim.c.obj(&[(proxy_arr_f, states_arr.clone())]);
        let districts_arr = sim.c.arr(len_f, raw_f, vec![dist.clone()]);
        let city_obj = sim.c.obj(&[]);
        let city = sim.c.obj(&[
            (city_districts_f, districts_arr.clone()),
            (city_states_f, states_proxy.clone()),
            (city_obj_f, city_obj.clone()),
        ]);
        let root_holder = sim.c.obj(&[]);
        let place_holder = sim.c.obj(&[]);
        let events = sim.c.obj(&[]);
        let fief = sim.c.obj(&[
            (fief_city_f, city.clone()),
            (fief_level_f, V::I(1)),
            (fief_events_f, events),
        ]);
        let sounds = sim.c.arr(len_f, raw_f, vec![]);
        let roads = sim.c.obj(&[]);
        let mesh = sim.c.obj(&[
            (fld(mesh_t, "sounds"), sounds),
            (fld(mesh_t, "roadsMap"), roads),
        ]);
        let world = sim.c.obj(&[(fld(world_t, "mesh"), mesh)]);
        let host = sim
            .c
            .obj(&[(fld(host_t, "syncingProperties"), V::B(false))]);
        let state = sim.c.obj(&[]);
        let ctrl = sim.c.obj(&[]);
        let fief_mode = sim.c.obj(&[]);
        sim.c
            .key_set(&fief_mode, "cls".into(), V::S("FiefMode".into()));
        let game = sim.c.obj(&[
            (fld(game_t, "hasGameplayStarted"), V::B(true)),
            (fld(game_t, "lockAlives"), V::B(false)),
            (fld(game_t, "host"), host.clone()),
            (fld(game_t, "state"), state),
            (fld(game_t, "world"), world),
            (fld(game_t, "ctrl"), ctrl),
            (fld(game_t, "mode"), fief_mode.clone()),
        ]);
        sim.c.put("sim", "fief", fief.clone());
        sim.c.put("sim", "districts", districts_arr.clone());
        sim.c.put("sim", "slots", slots_arr.clone());
        sim.c.put("sim", "root_holder", root_holder.clone());
        sim.c.put("sim", "place_holder", place_holder.clone());
        sim.c.put("pd", &format!("{place:?}"), pd.clone());

        // Test reset_caches clears city.districts, d.slots, s.district, pd.district.
        sim.run(reset_fn, vec![fief.clone(), city.clone()]);
        assert_eq!(sim.c.get(&city, city_districts_f), V::Null);
        assert_eq!(sim.c.get(&dist, dist_slots_f), V::Null);
        assert_eq!(sim.c.get(&slot, slot_dist_f), V::Null);
        assert_eq!(sim.c.get(&pd, pd_dist_f), V::Null);

        // Fast path: no dirty flag -> zero calls.
        sim.c.globals.insert(g_obj.0, V::B(false));
        sim.c.globals.insert(g_eff.0, V::B(false));
        sim.c.globals.insert(g_view.0, V::B(false));
        sim.run(flush_fn, vec![game.clone()]);
        assert!(sim.c.log.is_empty());

        // Readiness gate (P1 #1): null city.states or city.states.array defers before get_districts/reset_caches.
        sim.c.globals.insert(g_obj.0, V::B(true));
        sim.c.globals.insert(g_eff.0, V::B(true));
        sim.c.globals.insert(g_view.0, V::B(true));
        sim.c.set(&city, city_districts_f, districts_arr.clone());
        sim.c.set(&city, city_states_f, V::Null);
        sim.run(flush_fn, vec![game.clone()]);
        assert!(sim.c.log.is_empty());
        assert_eq!(sim.c.get(&city, city_districts_f), districts_arr);
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_view.0), Some(&V::B(true)));
        sim.c.set(&city, city_states_f, states_proxy.clone());
        sim.c.set(&states_proxy, proxy_arr_f, V::Null);
        sim.run(flush_fn, vec![game.clone()]);
        assert!(sim.c.log.is_empty());
        assert_eq!(sim.c.get(&city, city_districts_f), districts_arr);
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_view.0), Some(&V::B(true)));
        sim.c.set(&states_proxy, proxy_arr_f, states_arr);
        sim.c.globals.insert(g_view.0, V::B(false));

        // Readiness gate: host.syncingProperties == true -> defers and preserves dirty flags.
        sim.c
            .set(&host, fld(host_t, "syncingProperties"), V::B(true));
        sim.run(flush_fn, vec![game.clone()]);
        assert!(sim.c.log.is_empty());
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));
        sim.c
            .set(&host, fld(host_t, "syncingProperties"), V::B(false));

        // Readiness gate (P1 #3): level == 0 still flushes objects + view, and clears effects_dirty cleanly.
        sim.c.set(&fief, fief_level_f, V::I(0));
        sim.run(flush_fn, vec![game.clone()]);
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_view.0), Some(&V::B(false)));
        assert_eq!(sim.c.take("_updateObjects"), [vec![city.clone()]]);
        assert_eq!(sim.c.take("_updateView"), [vec![city.clone()]]);
        assert!(sim.c.log.is_empty());
        // Next frame at level == 0 does zero work (no spinning).
        sim.run(flush_fn, vec![game.clone()]);
        assert!(sim.c.log.is_empty());
        sim.c.set(&fief, fief_level_f, V::I(1));

        // Readiness gate: missing placeData defers effects (preserves g_eff) but still allows objects + view.
        sim.c.globals.insert(g_obj.0, V::B(true));
        sim.c.globals.insert(g_eff.0, V::B(true));
        sim.c.put("pd", &format!("{place:?}"), V::Null);
        sim.run(flush_fn, vec![game.clone()]);
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_view.0), Some(&V::B(false)));
        assert_eq!(sim.c.take("_updateObjects"), [vec![city.clone()]]);
        assert_eq!(sim.c.take("_updateView"), [vec![city.clone()]]);
        assert!(sim.c.log.is_empty());

        // Review note B: deferred effects_dirty with already-populated districts does NOT reset caches each frame.
        sim.c.set(&city, city_districts_f, districts_arr.clone());
        sim.c.set(&dist, dist_slots_f, slots_arr.clone());
        sim.run(flush_fn, vec![game.clone()]);
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));
        assert_eq!(sim.c.get(&city, city_districts_f), districts_arr);
        assert_eq!(sim.c.get(&dist, dist_slots_f), slots_arr);
        assert!(sim.c.log.is_empty());

        // Restore placeData: full B1 effects order runs and clears g_eff!
        sim.c.put("pd", &format!("{place:?}"), pd.clone());
        sim.c
            .put("sim", "closed", V::S("ui.win.fief.FiefManageWindow".into()));
        sim.run(flush_fn, vec![game.clone()]);
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_in.0), Some(&V::B(false)));
        let seq: Vec<&str> = sim.c.log.iter().map(|(k, _)| *k).collect();
        assert_eq!(
            seq,
            vec![
                "_initEffects",
                "pd.initEffects",
                "_updateEffects",
                "clearSelfEffectCache",
                "clearSelfEffectCache",
                "holder.updateEffects",
                "holder.updateEffects",
                "clearSelfEffectCache",
                "clearSelfEffectCache",
                "markForRebuild",
                "markForRebuild",
                "markForRebuild",
            ],
            "{path}: B1 sequence mismatch"
        );
        // Verify _updateEffects ran with in_flush == true, and holders updated root then place!
        assert_eq!(
            sim.c.take("_updateEffects"),
            [vec![fief.clone(), V::B(true)]]
        );
        assert_eq!(
            sim.c.take("holder.updateEffects"),
            [vec![root_holder.clone()], vec![place_holder.clone()]]
        );
        assert_eq!(
            sim.c.take("clearSelfEffectCache"),
            [
                vec![root_holder.clone(), V::Null],
                vec![place_holder.clone(), V::Null],
                vec![root_holder, V::Null],
                vec![place_holder, V::Null],
            ]
        );
        assert_eq!(sim.c.take("markForRebuild").len(), 3);
        sim.c.log.clear();

        // Combined regression: objects_dirty + effects_dirty with city.obj == null defers BOTH
        // (so effects do not run against a stale partial districts cache before city.obj binds).
        sim.c.globals.insert(g_obj.0, V::B(true));
        sim.c.globals.insert(g_eff.0, V::B(true));
        sim.c.globals.insert(g_view.0, V::B(false));
        sim.c.set(&city, city_obj_f, V::Null);
        sim.run(flush_fn, vec![game.clone()]);
        assert!(sim.c.log.is_empty());
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_view.0), Some(&V::B(false)));
        sim.c.set(&city, city_obj_f, city_obj);

        // P1 #2 state machine: missing interact -> objects runs once & sets view_dirty,
        // effects flush cleanly against the freshly reset cache, view stays deferred ->
        // interact ready -> one view refresh, view_dirty cleared.
        sim.c.set(&dist, dist_interact_f, V::Null);
        sim.run(flush_fn, vec![game.clone()]);
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_view.0), Some(&V::B(true)));
        assert_eq!(sim.c.take("_updateObjects"), [vec![city.clone()]]);
        assert_eq!(
            sim.c.take("_updateEffects"),
            [vec![fief.clone(), V::B(true)]]
        );
        assert!(sim.c.take("_updateView").is_empty());
        sim.c.log.clear();

        // Next tick while interact is still null: neither _updateObjects nor _updateView runs; view_dirty stays true.
        sim.run(flush_fn, vec![game.clone()]);
        assert!(sim.c.log.is_empty());
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_view.0), Some(&V::B(true)));

        // Interact becomes ready: exactly one _updateView runs, no _updateObjects, view_dirty cleared.
        sim.c.set(&dist, dist_interact_f, d_interact.clone());
        sim.run(flush_fn, vec![game.clone()]);
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_view.0), Some(&V::B(false)));
        assert!(sim.c.take("_updateObjects").is_empty());
        assert_eq!(sim.c.take("_updateView"), [vec![city.clone()]]);

        // Subsequent tick: fast-path exit, zero work.
        sim.run(flush_fn, vec![game.clone()]);
        assert!(sim.c.log.is_empty());

        // Outside FiefMode: _updateView only calls uiDirty, so it runs even when district.interact is null.
        let world_mode = sim.c.obj(&[]);
        sim.c.set(&dist, dist_interact_f, V::Null);
        sim.c.set(&game, fld(game_t, "mode"), world_mode);
        sim.c.globals.insert(g_obj.0, V::B(true));
        sim.run(flush_fn, vec![game.clone()]);
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_view.0), Some(&V::B(false)));
        assert_eq!(sim.c.take("_updateObjects"), [vec![city.clone()]]);
        assert_eq!(sim.c.take("_updateView"), [vec![city.clone()]]);
        sim.c.set(&dist, dist_interact_f, d_interact);
        sim.c.set(&game, fld(game_t, "mode"), fief_mode);

        // 8. Dirty trigger hooks: FiefMode.onSwitched, Fief.networkSync (set_city),
        // ent.Place.networkSync (states + systemData), GarnisonManager.networkSync (Fief-scoped).
        let switched_f = method(&code, ty(super::MODE), "onSwitched").unwrap();
        let sw_end = switched_f.ops.len() - 1;
        let mut swr = vec![V::Null; switched_f.regs.len()];
        sim.c.globals.insert(g_obj.0, V::B(false));
        sim.c.globals.insert(g_eff.0, V::B(false));
        assert_eq!(
            sim.span(switched_f.findex, &mut swr, sw_end - 3, &[sw_end]),
            sw_end
        );
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));

        // P1 #4: Fief.networkSync set_city dirties BOTH objects and effects.
        let fief_sync_f = method(&code, fief_t, "networkSync").unwrap();
        let set_city_fn = method(&code, fief_t, "set_city").unwrap().findex;
        let city_hook = fief_sync_f
            .ops
            .iter()
            .position(|o| matches!(*o, Opcode::Call2 { fun, .. } if fun == set_city_fn))
            .unwrap()
            + 1;
        let mut fr = vec![V::Null; fief_sync_f.regs.len()];
        sim.c.globals.insert(g_obj.0, V::B(false));
        sim.c.globals.insert(g_eff.0, V::B(false));
        assert_eq!(
            sim.span(fief_sync_f.findex, &mut fr, city_hook, &[city_hook + 3]),
            city_hook + 3
        );
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));

        let place_sync_f = method(&code, place_t, "networkSync").unwrap();
        let set_states_fn = method(&code, place_t, "set_states").unwrap().findex;
        let set_sysdata_fn = method(&code, place_t, "set_systemData").unwrap().findex;
        let states_hook = place_sync_f
            .ops
            .iter()
            .position(|o| matches!(*o, Opcode::Call2 { fun, .. } if fun == set_states_fn))
            .unwrap()
            + 1;
        let sysdata_hook = place_sync_f
            .ops
            .iter()
            .position(|o| matches!(*o, Opcode::Call2 { fun, .. } if fun == set_sysdata_fn))
            .unwrap()
            + 1;
        let mut pr = vec![V::Null; place_sync_f.regs.len()];
        // P1 #4: states on plain Place -> neither dirty; states on FiefCity -> BOTH objects & effects dirty!
        let plain_place = sim.c.obj(&[(fld(place_t, "game"), game.clone())]);
        pr[0] = plain_place.clone();
        sim.c.globals.insert(g_obj.0, V::B(false));
        sim.c.globals.insert(g_eff.0, V::B(false));
        assert_eq!(
            sim.span(
                place_sync_f.findex,
                &mut pr,
                states_hook,
                &[states_hook + 6]
            ),
            states_hook + 6
        );
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(false)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(false)));
        sim.c.key_set(&city, "cls".into(), V::S("FiefCity".into()));
        pr[0] = city.clone();
        assert_eq!(
            sim.span(
                place_sync_f.findex,
                &mut pr,
                states_hook,
                &[states_hook + 6]
            ),
            states_hook + 6
        );
        assert_eq!(sim.c.globals.get(&g_obj.0), Some(&V::B(true)));
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));

        // systemData on unrelated Place -> no effects dirty; on Fief place -> effects dirty!
        let sysdata_end = place_sync_f.ops.len() - 5;
        pr[0] = plain_place.clone();
        sim.c.globals.insert(g_eff.0, V::B(false));
        assert_eq!(
            sim.span(place_sync_f.findex, &mut pr, sysdata_hook, &[sysdata_end]),
            sysdata_end
        );
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(false)));
        // By getData match:
        sim.c.set(&place, fld(place_t, "game"), game.clone());
        pr[0] = place.clone();
        assert_eq!(
            sim.span(place_sync_f.findex, &mut pr, sysdata_hook, &[sysdata_end]),
            sysdata_end
        );
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));
        // By parent == fief.city even if getData returns null:
        sim.c.globals.insert(g_eff.0, V::B(false));
        let child_place = sim.c.obj(&[
            (fld(place_t, "game"), game.clone()),
            (fld(place_t, "parent"), city.clone()),
        ]);
        pr[0] = child_place.clone();
        assert_eq!(
            sim.span(place_sync_f.findex, &mut pr, sysdata_hook, &[sysdata_end]),
            sysdata_end
        );
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));

        // Review note C: GarnisonManager.networkSync set_assignedUnits is scoped to Fief places.
        let garrison_sync_f = method(&code, garrison_t, "networkSync").unwrap();
        let set_assigned_fn = method(&code, garrison_t, "set_assignedUnits")
            .unwrap()
            .findex;
        let garrison_hook = garrison_sync_f
            .ops
            .iter()
            .position(|o| matches!(*o, Opcode::Call2 { fun, .. } if fun == set_assigned_fn))
            .unwrap()
            + 1;
        let garrison_end = garrison_hook
            + garrison_sync_f.ops[garrison_hook..]
                .iter()
                .position(|o| matches!(*o, Opcode::SetGlobal { global, .. } if global == g_eff))
                .unwrap()
            + 1;
        let g_game_f = fld(garrison_t, "game");
        let g_place_f = fld(garrison_t, "place");
        let mut gr = vec![V::Null; garrison_sync_f.regs.len()];
        // Unrelated garrison (plain_place) -> no effects dirty.
        gr[0] = sim
            .c
            .obj(&[(g_game_f, game.clone()), (g_place_f, plain_place)]);
        sim.c.globals.insert(g_eff.0, V::B(false));
        assert_eq!(
            sim.span(
                garrison_sync_f.findex,
                &mut gr,
                garrison_hook,
                &[garrison_end]
            ),
            garrison_end
        );
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(false)));
        // Fief place matched by getData -> effects dirty!
        gr[0] = sim.c.obj(&[(g_game_f, game.clone()), (g_place_f, place)]);
        assert_eq!(
            sim.span(
                garrison_sync_f.findex,
                &mut gr,
                garrison_hook,
                &[garrison_end]
            ),
            garrison_end
        );
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));
        // Fief building matched by place.parent == fief.city -> effects dirty!
        sim.c.globals.insert(g_eff.0, V::B(false));
        gr[0] = sim
            .c
            .obj(&[(g_game_f, game.clone()), (g_place_f, child_place)]);
        assert_eq!(
            sim.span(
                garrison_sync_f.findex,
                &mut gr,
                garrison_hook,
                &[garrison_end]
            ),
            garrison_end
        );
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));
        // Garrison directly on fief.city -> effects dirty!
        sim.c.globals.insert(g_eff.0, V::B(false));
        gr[0] = sim.c.obj(&[(g_game_f, game), (g_place_f, city.clone())]);
        assert_eq!(
            sim.span(
                garrison_sync_f.findex,
                &mut gr,
                garrison_hook,
                &[garrison_end]
            ),
            garrison_end
        );
        assert_eq!(sim.c.globals.get(&g_eff.0), Some(&V::B(true)));

        // 9. FiefCounterDisplay.update tests (fromLog, value change, needs change per mode).
        let cd_upd_f = method(&code, cd_t, "update").unwrap().findex;
        let cd_from_log_f = fld(cd_t, "fromLog");
        let cd_fief_f = fld(cd_t, "fief");
        let cd_cid_f = fld(cd_t, "cid");
        let cd_val_f = fld(cd_t, "value");
        let cd_needs_f = fld(cd_t, "needs");
        let cd_mode_f = fld(cd_t, "mode");
        let mode_bar = sim.c.enm(0, vec![]);
        let mode_bar_add = sim.c.enm(1, vec![V::I(0)]);
        let mode_val = sim.c.enm(2, vec![]);

        // fromLog == true -> never calls uiDirty.
        sim.c.put("cd", "value", V::I(99));
        sim.c.put("cd", "needs", V::I(99));
        let cd_log = sim.c.obj(&[
            (cd_from_log_f, V::B(true)),
            (cd_fief_f, fief.clone()),
            (cd_cid_f, V::S("Food".into())),
            (cd_val_f, V::I(1)),
            (cd_needs_f, V::I(1)),
            (cd_mode_f, mode_bar.clone()),
        ]);
        sim.run(cd_upd_f, vec![cd_log]);
        assert!(sim.c.log.is_empty());

        // Value changed -> calls uiDirty without calling getCounterNeeds.
        let cd_bar = sim.c.obj(&[
            (cd_from_log_f, V::B(false)),
            (cd_fief_f, fief.clone()),
            (cd_cid_f, V::S("Food".into())),
            (cd_val_f, V::I(10)),
            (cd_needs_f, V::I(5)),
            (cd_mode_f, mode_bar),
        ]);
        sim.c.put("cd", "value", V::I(12));
        sim.c.put("cd", "needs", V::I(5));
        sim.run(cd_upd_f, vec![cd_bar.clone()]);
        assert_eq!(sim.c.take("uiDirty"), [vec![city.clone()]]);
        assert!(sim.c.take("getCounterNeeds").is_empty());

        // Value unchanged, Bar mode, needs unchanged -> no uiDirty.
        sim.c.put("cd", "value", V::I(10));
        sim.c.put("cd", "needs", V::I(5));
        sim.run(cd_upd_f, vec![cd_bar.clone()]);
        assert_eq!(sim.c.take("getCounterNeeds").len(), 1);
        assert!(sim.c.take("uiDirty").is_empty());

        // Value unchanged, Bar mode, needs changed -> calls uiDirty!
        sim.c.put("cd", "needs", V::I(8));
        sim.run(cd_upd_f, vec![cd_bar.clone()]);
        assert_eq!(sim.c.take("getCounterNeeds").len(), 1);
        assert_eq!(sim.c.take("uiDirty"), [vec![city.clone()]]);

        // Value unchanged, BarAddedValue mode, needs changed -> calls uiDirty!
        sim.c.set(&cd_bar, cd_mode_f, mode_bar_add);
        sim.run(cd_upd_f, vec![cd_bar.clone()]);
        assert_eq!(sim.c.take("getCounterNeeds").len(), 1);
        assert_eq!(sim.c.take("uiDirty"), [vec![city.clone()]]);

        // Value unchanged, Value mode -> compares against 0 (does NOT call getCounterNeeds).
        sim.c.set(&cd_bar, cd_mode_f, mode_val);
        sim.c.set(&cd_bar, cd_needs_f, V::I(0));
        sim.run(cd_upd_f, vec![cd_bar.clone()]);
        assert!(sim.c.take("getCounterNeeds").is_empty());
        assert!(sim.c.take("uiDirty").is_empty());
        sim.c.set(&cd_bar, cd_needs_f, V::I(3));
        sim.run(cd_upd_f, vec![cd_bar]);
        assert!(sim.c.take("getCounterNeeds").is_empty());
        assert_eq!(sim.c.take("uiDirty"), [vec![city]]);
    }
}
