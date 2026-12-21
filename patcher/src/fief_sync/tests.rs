// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
use crate::asm::testutil::{check_flow, check_types, read, unreachable_ops, write, HLBOOT};
use crate::testsim::{Sim, V};
use crate::*;

#[test]
fn fief_sites_and_rollback() {
    use Opcode::*;
    for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
        let Ok(image) = std::fs::read(path) else {
            continue;
        };
        let mut c = read(&image);
        let n = c.functions.len();
        let find = |code: &Bytecode, class, name| {
            let f = method(code, obj_type(code, class).unwrap(), name).unwrap();
            fun_index(code, f.findex).unwrap()
        };
        let build = find(&c, super::SLOT, "buildPlace__impl");
        let InstanceClosure { fun, .. } = c.functions[build].ops[69] else {
            panic!()
        };
        let complete = fun_index(&c, fun).unwrap();
        let original_objects = c.functions[find(&c, super::CITY, "_updateObjects")].clone();
        let orig = std::mem::replace(&mut c.functions[complete].ops[398], Nop);
        let before = write(&c);
        assert!(super::patch(&mut c).is_err());
        assert!(before == write(&c));
        c.functions[complete].ops[398] = orig;
        super::patch(&mut c).unwrap();
        let c = read(&write(&c));
        let site = |class, name| find(&c, class, name);
        let goal = site("st.player.fief.FiefGoal", "success__impl");
        let mode = site("st.player.fief.FiefMode", "onSwitched");
        let rel = site(super::FIEF, "setRelation__impl");
        let init = site(super::FIEF, "_initEffects");
        let update = site(super::FIEF, "_updateEffects");
        let city = ["update", "_updateView", "_updateObjects"].map(|name| site(super::CITY, name));
        for i in [
            complete,
            goal,
            mode,
            rel,
            init,
            update,
            site(super::CITY, "get_districts"),
            site(super::SLOT, "updateObject"),
            site(super::HOLDER, "clearSelfEffectCache"),
            n,
            n + 1,
        ]
        .into_iter()
        .chain(city)
        {
            let f = &c.functions[i];
            check_flow(f);
            assert_eq!(
                unreachable_ops(f),
                Vec::<usize>::new(),
                "{path} fn@{}",
                f.findex.0
            );
            if i == city[2] {
                // Vanilla find() takes a covariant closure outside check_types' model.
                crate::asm::testutil::shifted(&original_objects, f, 0, 1);
                check_types(&c, f, 0..1);
            } else {
                check_types(&c, f, 0..f.ops.len());
            }
        }
        assert!(jit_names::offending(&c).is_empty());
        for (i, at) in [(complete, 398), (goal, 67)] {
            assert!(matches!(c.functions[i].ops[at..=at+1],
                [Call1{fun:a,arg0:x,..},Call1{fun:b,arg0:y,..}]
                if x==y && fname(&c,a)=="updateObjects" && fname(&c,b)=="updateView"));
        }
        for i in city.into_iter().chain([init, update, mode]) {
            assert!(calls(&c.functions[i], c.functions[n].findex));
        }
        assert!(matches!(c.functions[update].ops[65..],
            [Call1{fun:a,..},Call1{fun:b,..},Ret{..}]
            if fname(&c,a)=="_updatePopRatios" && b==c.functions[n+1].findex));
        let r = &c.functions[rel];
        assert!(matches!(r.ops[20], Ret { .. }));
        assert_eq!(jump_targets(r, 40), [51]);
        assert!(
            matches!(r.ops[51],Call1{fun,..} if fun==c.functions[site(super::FIEF,"updateEffects")].findex)
        );
        let m = &c.functions[mode];
        assert!(matches!(m.ops[27],Call1{fun,..} if fun==c.functions[init].findex));
    }
}

#[test]
fn local_fief_refresh() {
    for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
        let Ok(image) = std::fs::read(path) else {
            continue;
        };
        let mut code = read(&image);
        let n = code.functions.len();
        super::patch(&mut code).unwrap();
        let code = read(&write(&code));
        let ty = |name| obj_type(&code, name).unwrap();
        let fld = |t, name| field(&code, t, name).unwrap().0;
        let city_t = ty("st.player.fief.FiefCity");
        let slot_t = ty("st.player.fief.FiefSlot");
        let fief_t = ty("st.player.Fief");
        let districts = fld(city_t, "districts");
        let array = ty("hl.types.ArrayObj");
        let len = fld(array, "length");
        let raw = fld(array, "array");
        let mut sim = Sim::new(
            &code,
            n,
            |c, fun, a| {
                let tag = match fname(&code, fun) {
                    "getStates" => return Some(c.map("city", "states")),
                    "get_districts" => return Some(c.get(&a[0], districts)),
                    "get_slots" => return Some(c.map("city", "slots")),
                    "getData" => {
                        assert_eq!(a[1..], [V::Null, c.map("city", "place"), V::Null]);
                        return Some(c.map("city", "data"));
                    }
                    "getWindow" => {
                        assert_eq!(a[0], c.map("city", "ctrl"));
                        assert_eq!(a[2], V::Null);
                        if c.map("city", "closed") == a[1] {
                            return Some(V::Null);
                        }
                        return Some(a[1].clone());
                    }
                    "get_fief" => return Some(c.map("city", "fief")),
                    "_initEffects" => "init",
                    "updateEffects" => "update",
                    "clearSelfEffectCache" => "clear",
                    "markForRebuild" => "mark",
                    "removeChildren" => "remove",
                    "setObject" => "set",
                    _ => return None,
                };
                c.log.push((tag, a.to_vec()));
                Some(V::Null)
            },
            |_, _, _| unreachable!(),
        );

        let base = ty("st.player.fief.fiefEffectsHolders.BaseFiefEffectsHolder");
        let clear = method(&code, base, "clearSelfEffectCache").unwrap();
        let map = sim.c.obj(&[]);
        let maps = sim.c.arr(len, raw, vec![V::Null, map.clone()]);
        // Stop at Ref (unsupported by testsim) immediately before each map.clear.
        for (name, stop, reg) in [("effectValCache", 29, 10), ("effectHasCache", 52, 13)] {
            let mut r = vec![V::Null; clear.regs.len()];
            r[0] = sim.c.obj(&[(fld(base, name), maps.clone())]);
            assert_eq!(sim.span(clear.findex, &mut r, 0, &[29, 52, 55]), stop);
            assert_eq!(r[reg], map);
            assert_eq!(sim.span(clear.findex, &mut r, stop + 2, &[29, 52, 55]), 55);
        }

        let getter = method(&code, city_t, "get_districts").unwrap().findex;
        let reset = code.functions[n].findex;
        let city = sim.c.obj(&[]);
        let empty = sim.c.arr(len, raw, vec![]);
        sim.c.put("city", "states", empty.clone());
        assert_eq!(sim.run(getter, vec![city.clone()]), empty);
        assert_eq!(sim.c.get(&city, districts), V::Null);
        sim.c.set(&city, districts, empty);
        sim.run(reset, vec![city.clone()]);
        assert_eq!(sim.c.get(&city, districts), V::Null);
        let district = sim.c.obj(&[]);
        let full = sim.c.arr(len, raw, vec![V::Null, district]);
        sim.c.put("city", "states", full.clone());
        assert_eq!(sim.run(getter, vec![city.clone()]), full);
        sim.run(reset, vec![city.clone()]);
        assert_eq!(sim.c.get(&city, districts), full);

        let slot = sim.c.obj(&[]);
        let update = method(&code, slot_t, "updateObject").unwrap().findex;
        sim.run(update, vec![slot.clone()]);
        assert!(sim.c.log.is_empty());
        let obj = sim.c.obj(&[]);
        sim.c.set(&slot, fld(slot_t, "obj"), obj.clone());
        sim.run(update, vec![slot.clone()]);
        assert_eq!(sim.c.take("remove"), [vec![obj.clone()]]);
        assert_eq!(sim.c.take("set"), [vec![slot.clone(), obj]]);

        let place = sim.c.obj(&[]);
        let built = sim.c.obj(&[(fld(slot_t, "fiefPlace"), place.clone())]);
        let slots = sim.c.arr(len, raw, vec![V::Null, slot, built]);
        let local = sim.c.obj(&[]);
        let data = sim.c.obj(&[]);
        sim.c.key_set(&data, "deffectsHolder".into(), local.clone());
        let ctrl = sim.c.obj(&[]);
        let state = sim.c.obj(&[]);
        let game = sim.c.obj(&[
            (fld(ty("Game"), "ctrl"), ctrl.clone()),
            (fld(ty("Game"), "state"), state),
        ]);
        sim.c.put("city", "ctrl", ctrl);
        sim.c.put("city", "slots", slots);
        sim.c.put("city", "place", place);
        sim.c.put("city", "data", data);
        let root = sim.c.obj(&[]);
        let fief = sim.c.obj(&[
            (fld(fief_t, "game"), game.clone()),
            (fld(fief_t, "city"), city),
            (fld(fief_t, "level"), V::I(1)),
            (fld(fief_t, "effectsHolder"), root.clone()),
        ]);
        sim.run(code.functions[n + 1].findex, vec![fief.clone()]);
        assert_eq!(sim.c.take("update"), [vec![root.clone()]]);
        assert_eq!(
            sim.c.take("clear"),
            [vec![root, V::Null], vec![local, V::Null]]
        );
        assert_eq!(
            sim.c.take("mark"),
            [
                "FiefCityWorld",
                "FiefManageWindow",
                "FiefAdministrationWindow",
                "FiefRelationsWindow"
            ]
            .map(|w| vec![V::S(format!("ui.win.fief.{w}"))])
        );
        sim.c.set(&fief, fld(fief_t, "level"), V::I(0));
        sim.c.put(
            "city",
            "closed",
            V::S("ui.win.fief.FiefManageWindow".into()),
        );
        sim.run(code.functions[n + 1].findex, vec![fief.clone()]);
        assert_eq!(sim.c.take("mark").len(), 3);
        assert!(sim.c.log.is_empty());

        let mode = ty("st.player.fief.FiefMode");
        let switched = method(&code, mode, "onSwitched").unwrap();
        let mut r = vec![V::Null; switched.regs.len()];
        r[0] = sim.c.obj(&[(fld(mode, "game"), game)]);
        let end = switched.ops.len() - 1;
        sim.span(switched.findex, &mut r, end - 7, &[end]);
        assert!(sim.c.log.is_empty());
        sim.c.put("city", "fief", fief.clone());
        sim.span(switched.findex, &mut r, end - 7, &[end]);
        assert_eq!(sim.c.take("init"), [vec![fief]]);
    }
}
