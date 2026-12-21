// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.

use super::*;
use hlbc::types::ObjField;

pub(crate) fn prefab(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let f = method(code, obj_type(code, "world.WorldMesh")?, "makePrefab")?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    let object = obj_type(code, "h3d.scene.Object")?;
    let array = obj_type(code, "hl.types.ArrayObj")?;
    let children = typed(code, object, "children", array)?;
    let register = typed(code, f.regs[0], "toRegister", array)?;
    let copy = method(code, array, "copy")?.findex;
    let bounds = method(code, object, "getBounds")?.findex;
    let set = method(code, object, "set_cullingCollider")?.findex;
    let push = method(code, array, "push")?.findex;
    // Only the final collider loop. The earlier removeChild path needs its snapshot.
    if o.len() != 2762
        || f.regs.get(19) != Some(&array)
        || !matches!(o[2727], Field{dst:Reg(19),obj:Reg(30),field} if field==children)
        || !matches!(o[2729],Call1{dst:Reg(19),arg0:Reg(19),fun} if fun==copy)
        || !matches!(o[2730], Label)
        || !matches!(o[2733], JSGte { offset: 27, .. })
        || !matches!(o[2747],Call3{fun,arg0:Reg(55),..} if fun==bounds)
        || !matches!(o[2748],Call2{fun,arg0:Reg(55),..} if fun==set)
        || !matches!(o[2753],GetThis{dst:Reg(47),field} if field==register)
        || !matches!(o[2759],Call2{fun,arg0:Reg(47),..} if fun==push)
        || !matches!(o[2760], JAlways { offset: -31 })
        || !(2730..2760).all(|i| match &o[i] {
            Call3 { .. } | Call2 { .. } => matches!(i, 2747 | 2748 | 2759),
            SetField {
                obj: Reg(55 | 111), ..
            } => true,
            Label
            | NullCheck { .. }
            | Field { .. }
            | JSGte { .. }
            | JULt { .. }
            | Null { .. }
            | JAlways { .. }
            | GetArray { .. }
            | UnsafeCast { .. }
            | Incr { .. }
            | JNotNull { .. }
            | Int { .. }
            | Or { .. }
            | GetThis { .. }
            | New { .. }
            | Bool { .. } => true,
            _ => false,
        })
    {
        bail!("unexpected WorldMesh collider registration")
    }
    code.functions[fi].ops[2729] = Nop;
    eprintln!("patched WorldMesh.makePrefab: iterate collider children directly");
    Ok(())
}

pub(crate) fn place(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let t = obj_type(code, "ent.Place")?;
    let init = method(code, t, "onInit")?;
    let fi = fun_index(code, init.findex)?;
    let lock = method(code, t, "lockEnter")?;
    let setter = method(code, t, "set_lockedReason")?;
    let (reason, rt) = field(code, t, "lockedReason")?;
    let (interact, it) = field(code, t, "interact")?;
    let (info, info_t) = field(code, t, "cityPlaceInfo")?;
    let bt = prim_type(code, "bool", |t| matches!(t, hlbc::types::Type::Bool))?;
    // Use the same enum comparator as the network dirty-bit setter.
    let Some(
        [GetThis { dst, field }, Call2 {
            fun: eq,
            arg0,
            arg1: Reg(1),
            ..
        }],
    ) = setter.ops.get(..2)
    else {
        bail!("unexpected lockedReason setter")
    };
    let eq = *eq;
    let calls_lock = |at: usize| {
        matches!(init.ops[at],Call2{fun,arg0:Reg(0),arg1:Reg(19),dst:Reg(1)} if fun==lock.findex)
            && matches!(init.ops[at + 1], Ret { ret: Reg(1) })
            && !(0..52).any(|i| jump_targets(init, i).contains(&at))
    };
    if *field != reason
        || dst != arg0
        || !code
            .natives
            .iter()
            .any(|n| n.findex == eq && s(code, n.name) == "type_enum_eq")
        || !matches!(lock.ops.as_slice(),[Call2{fun,arg0:Reg(0),arg1:Reg(1),..}, Call1{fun:a,..},Call1{fun:b,..},Ret{..}]
            if *fun==setter.findex && fname(code,*a)=="netUpdateInteract" && fname(code,*b)=="netUpdateCityPlaceInfo")
        || init.ops.len() != 52
        || init.regs.get(19) != Some(&rt)
        || !matches!(init.ops[45], GetGlobal { dst: Reg(19), .. })
        || !matches!(init.ops[49], Null { dst: Reg(19) })
        || !calls_lock(46)
        || !calls_lock(50)
    {
        bail!("unexpected codex lock refresh")
    }
    let f = &mut code.functions[fi];
    let current = new_reg(f, rt);
    let handle = new_reg(f, it);
    let panel = new_reg(f, info_t);
    let same = new_reg(f, bt);
    for at in [50, 46] {
        insert_ops(
            f,
            at,
            vec![
                GetThis {
                    dst: handle,
                    field: interact,
                },
                JNull {
                    reg: handle,
                    offset: 5,
                },
                // An existing CityPlaceInfo can need its rebuild for other reasons.
                GetThis {
                    dst: panel,
                    field: info,
                },
                JNotNull {
                    reg: panel,
                    offset: 3,
                },
                GetThis {
                    dst: current,
                    field: reason,
                },
                Call2 {
                    dst: same,
                    fun: eq,
                    arg0: current,
                    arg1: Reg(19),
                },
                JTrue {
                    cond: same,
                    offset: 1,
                },
            ],
        );
    }
    eprintln!("patched Place.onInit: avoid duplicate lock refresh on initialized places");
    Ok(())
}

pub(crate) fn roads(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let f = method(code, obj_type(code, "world.World")?, "updateRoads")?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    let mesh = obj_type(code, "world.WorldMesh")?;
    let map = obj_type(code, "haxe.ds.StringMap")?;
    let lookup = method(code, map, "get")?.findex;
    let roads_map = typed(code, mesh, "roadsMap", map)?;
    let flags = field(code, obj_type(code, "h3d.scene.Object")?, "flags")?.0;
    let str_t = obj_type(code, "String")?;
    // The minimap list includes hiddenWorld entries. Only addRoad's map
    // contains drawable objects, keyed by the exact same name (reg4).
    let add = method(code, mesh, "addRoad")?;
    let a = &add.ops;
    if a.len() != 67
        || add.regs.get(4) != Some(&str_t)
        || !matches!(a[43], SetField{obj:Reg(18),field,src:Reg(4)} if field_name(code,add.regs[18],field)==Some("name"))
        || !matches!(a[47], Field{obj:Reg(5),field,..} if field_name(code,add.regs[5],field)==Some("hiddenWorld"))
        || !matches!(a[49], JTrue { offset: 16, .. })
        || ![50, 63]
            .iter()
            .all(|&i| matches!(a[i], GetThis{dst:Reg(23),field} if field==roads_map))
        || !matches!(a[52], Call2{fun,arg0:Reg(23),arg1:Reg(4),..} if fun==lookup)
        || !matches!(a[62], Call2{fun,arg0:Reg(15),arg1:Reg(2),..} if fname(code,fun)=="push")
        || !matches!(a[65], Call3{fun,arg0:Reg(23),arg1:Reg(4),arg2:Reg(15),..} if fname(code,fun)=="set")
    {
        bail!("unexpected WorldMesh.addRoad index")
    }
    if o.len()!=105 || f.regs.len()!=33 || f.regs[21]!=mesh || f.regs[29]!=map || f.regs[26..28]!=[str_t;2]
        || !matches!(o[49],Field{field,..} if field_name(code,mesh,field)==Some("roads"))
        || !matches!(o[68],JEq{a:Reg(26),b:Reg(27),offset:6})
        || !matches!(o[74],JNotEq{a:Reg(26),b:Reg(27),offset:26})
        || !matches!(o[53],JSGte{offset:48,..}) || !matches!(o[101],JAlways{offset:-52})
        || ![65,71].iter().all(|&i| matches!(o[i],Field{dst:Reg(27),field,..} if field_name(code,f.regs[28],field)==Some("PAVED_ROAD")))
        || ![(66,19),(67,20),(72,20),(73,19)].iter().all(|&(i,r)| matches!(o[i],Call2{fun,dst:Reg(27),arg0:Reg(27),arg1:Reg(v)} if r==v && fname(code,fun)=="__add__"))
        || !matches!(o[75],Int{dst:Reg(17),ptr} if code.ints.get(ptr.0)==Some(&0))
        || !matches!(o[78],Field{obj:Reg(21),dst:Reg(29),field} if field==roads_map)
        || !matches!(o[81],Call2{fun,dst:Reg(12),arg0:Reg(29),arg1:Reg(26)} if fun==lookup)
        || !matches!(o[82],SafeCast{dst:Reg(23),src:Reg(12)})
        || !matches!(o[83],Label) || !matches!(o[84],NullCheck{reg:Reg(23)})
        || !matches!(o[86],JSGte{offset:14,..}) || !matches!(o[95],Int{dst:Reg(22),ptr} if code.ints.get(ptr.0)==Some(&2))
        || !matches!(o[98],Or{dst:Reg(30),a:Reg(30),b:Reg(22)})
        || !matches!(o[99],SetField{obj:Reg(31),field,src:Reg(30)} if field==flags)
        || !matches!(o[100],JAlways{offset:-18}) || !matches!(o[102],JAlways{offset:-74})
        || (0..105).any(|i| !(46..102).contains(&i) && jump_targets(f,i).iter().any(|t|(46..102).contains(t)))
    {
        bail!("unexpected World.updateRoads loop")
    }
    // Each key maps to every visible road object. Keep vanilla's flag loop
    // twice, skipping missing buckets and duplicate forward/reverse names.
    let mut ops = o[76..80].to_vec();
    for key in [64, 70] {
        ops.extend_from_slice(&o[key..key + 4]);
        ops.push(if key == 64 {
            Mov {
                dst: Reg(26),
                src: Reg(27),
            }
        } else {
            JEq {
                a: Reg(26),
                b: Reg(27),
                offset: 21,
            }
        });
        ops.push(o[75].clone());
        ops.push(Call2 {
            dst: Reg(12),
            fun: lookup,
            arg0: Reg(29),
            arg1: Reg(27),
        });
        ops.extend_from_slice(&o[82..84]);
        ops.push(JNull {
            reg: Reg(23),
            offset: 16,
        });
        ops.extend_from_slice(&o[85..101]);
    }
    if ops.len() != 56 {
        bail!("unexpected road lookup length")
    }
    code.functions[fi].ops[46..102].clone_from_slice(&ops);
    eprintln!("patched World.updateRoads: two paved road map lookups");
    Ok(())
}

pub(crate) fn events(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let el = obj_type(code, "ent.p.Element")?;
    let f = method(code, el, "hasEvent")?;
    let fi = fun_index(code, f.findex)?;
    let dispose = game_dispose_fi(code)?;
    let string = obj_type(code, "String")?;
    let int = prim_type(code, "i32", |t| matches!(t, hlbc::types::Type::I32))?;
    let first = typed(code, el, "hasEvents1", int)?;
    let second = typed(code, el, "hasEvents2", int)?;
    let tested = field(code, el, "testedEvents")?.0;
    let map_t = obj_type(code, "haxe.ds.StringMap")?;
    let ctor = diag::static_fn(code, "haxe.ds.$StringMap", "__constructor__")?.findex;
    let get = method(code, map_t, "get")?.findex;
    let set = method(code, map_t, "set")?.findex;
    let (_, dyn_t) = sig(code, get)?;
    let parse = method(code, obj_type(code, "script.Script")?, "getFunctions")?;
    let o = &f.ops;
    if o.len() != 50
        || f.regs.len() != 16
        || f.regs[5] != int
        || f.regs[7] != string
        || f.regs[9] != string
        || !matches!(o[6],GetThis{field,..} if field==tested)
        || !matches!(o[7], JTrue { offset: 21, .. })
        || !matches!(o[9],SetThis{field,..} if field==tested)
        || !matches!(o[10],Int{dst:Reg(5),ptr} if code.ints.get(ptr.0)==Some(&0))
        || !matches!(o[11],SetThis{field,src:Reg(5)} if field==second)
        || !matches!(o[12],SetThis{field,src:Reg(5)} if field==first)
        || !matches!(o[19],Field{obj:Reg(8),dst:Reg(7),field} if field_of_virtual(code,f.regs[8],"script")?.0==field)
        || !matches!(
            o[27],
            InstanceClosure {
                obj: Reg(0),
                dst: Reg(11),
                ..
            }
        )
        || !matches!(o[28],Call4{fun,arg1:Reg(7),arg3:Reg(11),dst:Reg(2),..} if fun==parse.findex)
        || !matches!(parse.ops.get(..4),Some([JNull{reg:Reg(1),offset:2},GetGlobal{global,..},JNotEq{offset:1,..},Ret{..}]) if job_xp::const_str(code,*global)==Some(""))
        || sig(code, ctor)?.0 != [map_t]
        || sig(code, get)?.0 != [map_t, string]
        || sig(code, set)?.0 != [map_t, string, dyn_t]
        || !matches!(code.types[dyn_t.0], hlbc::types::Type::Dyn)
    {
        bail!("unexpected Element.hasEvent parser")
    }
    let GetGlobal { global: empty, .. } = parse.ops[1] else {
        unreachable!()
    };
    let InstanceClosure { fun, .. } = o[27] else {
        unreachable!()
    };
    let callback = &code.functions[fun_index(code, fun)?].ops;
    if callback.len() != 26
        || !matches!(callback[15],SetField{obj:Reg(0),field,..} if field==first)
        || !matches!(callback[24],SetField{obj:Reg(0),field,..} if field==second)
        || !matches!(callback[3],Call2{fun,..} if fun==get)
    {
        bail!("unexpected event mask callback")
    }
    // Retain only the masks, never the element or its bound callback.
    let fields = [first, second]
        .iter()
        .map(|id| ObjField {
            name: code.types[el.0].get_type_obj().unwrap().fields[id.0].name,
            t: int,
        })
        .collect();
    let pair_t = RefType(code.types.len());
    code.types.push(hlbc::types::Type::Virtual { fields });
    let global = add_global(code, map_t);
    let f = &mut code.functions[fi];
    let map = new_reg(f, map_t);
    let value = new_reg(f, dyn_t);
    let pair = new_reg(f, pair_t);
    // Preserve the auth/tested gates. Publish only after getFunctions returned.
    insert_ops(
        f,
        29,
        vec![
            New { dst: pair },
            GetThis {
                dst: Reg(5),
                field: first,
            },
            SetField {
                obj: pair,
                field: RefField(0),
                src: Reg(5),
            },
            GetThis {
                dst: Reg(5),
                field: second,
            },
            SetField {
                obj: pair,
                field: RefField(1),
                src: Reg(5),
            },
            Call3 {
                dst: Reg(2),
                fun: set,
                arg0: map,
                arg1: Reg(7),
                arg2: pair,
            },
        ],
    );
    insert_ops(
        f,
        20,
        vec![
            JNull {
                reg: Reg(7),
                offset: 30,
            },
            GetGlobal {
                dst: Reg(9),
                global: empty,
            },
            JEq {
                a: Reg(7),
                b: Reg(9),
                offset: 28,
            },
            GetGlobal { dst: map, global },
            JNotNull {
                reg: map,
                offset: 3,
            },
            New { dst: map },
            Call1 {
                dst: Reg(2),
                fun: ctor,
                arg0: map,
            },
            SetGlobal { global, src: map },
            Call2 {
                dst: value,
                fun: get,
                arg0: map,
                arg1: Reg(7),
            },
            JNull {
                reg: value,
                offset: 6,
            },
            ToVirtual {
                dst: pair,
                src: value,
            },
            Field {
                dst: Reg(5),
                obj: pair,
                field: RefField(0),
            },
            SetThis {
                field: first,
                src: Reg(5),
            },
            Field {
                dst: Reg(5),
                obj: pair,
                field: RefField(1),
            },
            SetThis {
                field: second,
                src: Reg(5),
            },
            JAlways { offset: 15 },
        ],
    );
    forget_on_game_dispose(code, dispose, &[global]);
    eprintln!("patched Element.hasEvent: cache event masks by script text");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    fn target<'a>(code: &'a Bytecode, class: &str, name: &str) -> &'a Function {
        method(code, obj_type(code, class).unwrap(), name).unwrap()
    }

    #[test]
    fn world_passes_are_independent() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            for (class, method, at, patch) in [
                (
                    "world.WorldMesh",
                    "makePrefab",
                    2729,
                    prefab as fn(&mut Bytecode) -> Result<()>,
                ),
                ("ent.Place", "onInit", 46, place),
                ("world.World", "updateRoads", 99, roads),
                ("ent.p.Element", "hasEvent", 28, events),
            ] {
                let fi = fun_index(&code, target(&code, class, method).findex).unwrap();
                let saved = std::mem::replace(&mut code.functions[fi].ops[at], Opcode::Nop);
                let original = write(&code);
                optional_perf(&mut code, method, patch);
                assert!(original == write(&code), "{method} failed to roll back");
                code.functions[fi].ops[at] = saved;
                patch(&mut code).unwrap();
                check_flow(&code.functions[fi]);
            }
            let code = read(&write(&code));
            assert!(matches!(
                target(&code, "world.WorldMesh", "makePrefab").ops[2729],
                Opcode::Nop
            ));
            check_place(&code);
            check_roads(&code);
            check_events(&code);
        }
    }

    fn check_place(code: &Bytecode) {
        let f = target(code, "ent.Place", "onInit");
        let interact = field(code, f.regs[0], "interact").unwrap().0;
        let reason = field(code, f.regs[0], "lockedReason").unwrap().0;
        let info = field(code, f.regs[0], "cityPlaceInfo").unwrap().0;
        let lock = target(code, "ent.Place", "lockEnter").findex;
        let mut sim = Sim::new(
            code,
            code.functions.len(),
            |c, fun, args| {
                if fun == lock {
                    c.log.push(("lock", args.to_vec()));
                    Some(V::Null)
                } else {
                    Some(V::B(args[0] == args[1]))
                }
            },
            |_, _, _| unreachable!(),
        );
        let gated = sim.c.enm(1, vec![]);
        for (start, want) in [(46, gated), (57, V::Null)] {
            check_types(code, f, start..start + 8);
            for (live, same, ui) in [
                (true, true, false),
                (false, true, false),
                (true, false, false),
                (true, true, true),
            ] {
                let handle = if live { sim.c.obj(&[]) } else { V::Null };
                let panel = if ui { sim.c.obj(&[]) } else { V::Null };
                let current = if same {
                    want.clone()
                } else {
                    sim.c.enm(0, vec![])
                };
                let mut regs = vec![V::Null; f.regs.len()];
                regs[0] = sim
                    .c
                    .obj(&[(interact, handle), (reason, current), (info, panel)]);
                regs[19] = want.clone();
                sim.span(f.findex, &mut regs, start, &[start + 8]);
                assert_eq!(sim.c.take("lock").len(), usize::from(ui || !live || !same));
            }
        }
    }

    fn check_roads(code: &Bytecode) {
        let f = target(code, "world.World", "updateRoads");
        check_types(code, f, 46..102);
        let fld = |r: usize, name| field(code, f.regs[r], name).unwrap().0;
        let Opcode::GetGlobal { global, .. } = f.ops[50] else {
            panic!()
        };
        let mut sim = Sim::new(
            code,
            code.functions.len(),
            |c, fun, args| {
                Some(match (fname(code, fun), args) {
                    ("__add__", [V::S(a), V::S(b)]) => V::S(format!("{a}{b}")),
                    ("get", [_, V::S(key)]) => {
                        c.log.push(("get", args.to_vec()));
                        c.map("roads", key)
                    }
                    _ => panic!(),
                })
            },
            |_, _, _| unreachable!(),
        );
        let paths = sim.c.obj(&[(fld(28, "PAVED_ROAD"), V::S("p".to_owned()))]);
        sim.c.globals.insert(global.0, paths);
        let map = sim.c.obj(&[]);
        let mesh = sim.c.obj(&[(fld(21, "roadsMap"), map)]);
        let flags = fld(31, "flags");
        let objs = [1, 4, 8].map(|mask| sim.c.obj(&[(flags, V::I(mask))]));
        for (key, items) in [("pAB", objs[..2].to_vec()), ("pBA", objs[2..].to_vec())] {
            let road = sim.c.arr(fld(23, "length"), fld(23, "array"), items);
            sim.c.put("roads", key, road);
        }
        let mut regs = vec![V::Null; f.regs.len()];
        regs[0] = sim.c.obj(&[(fld(0, "mesh"), mesh)]);
        for (from, to, lookups) in [("X", "X", 1), ("A", "Q", 2), ("A", "B", 2)] {
            regs[19] = V::S(from.into());
            regs[20] = V::S(to.into());
            sim.span(f.findex, &mut regs, 46, &[102]);
            assert_eq!(sim.c.take("get").len(), lookups);
            let added = if to == "B" { 2 } else { 0 };
            for (item, mask) in objs.iter().zip([1, 4, 8]) {
                assert_eq!(sim.c.get(item, flags), V::I(mask | added))
            }
        }
    }

    fn check_events(code: &Bytecode) {
        let f = target(code, "ent.p.Element", "hasEvent");
        check_types(code, f, 20..36);
        check_types(code, f, 45..51);
        let fld = |r: usize, name| field(code, f.regs[r], name).unwrap().0;
        let script = field_of_virtual(code, f.regs[8], "script").unwrap().0;
        let mut sim = Sim::new(
            code,
            code.functions.len(),
            |c, fun, args| {
                Some(match (fname(code, fun), args) {
                    ("__constructor__", [_]) => V::Null,
                    ("get", [map, V::S(key)]) => c.key_get(map, key),
                    ("set", [map, V::S(key), v]) => {
                        c.key_set(map, key.clone(), v.clone());
                        V::Null
                    }
                    ("__add__", _) => V::S("origin".into()),
                    ("getFunctions", [_, V::S(key), _, V::Clo(_, object)]) => {
                        c.log.push(("parse", vec![]));
                        if key == "first" {
                            c.set(object, fld(0, "hasEvents1"), V::I(4));
                            c.set(object, fld(0, "hasEvents2"), V::I(2));
                        }
                        V::Null
                    }
                    _ => panic!("unexpected event call {fun:?}"),
                })
            },
            |_, _, _| unreachable!(),
        );
        let parser = sim.c.obj(&[]);
        for (source, auth, bit, parse, has) in [
            (None, true, 2, false, false),
            (Some(""), true, 2, false, false),
            (Some("first"), false, 2, false, false),
            (Some("first"), true, 2, true, true),
            (Some("first"), true, 33, false, true),
            (Some("first"), true, 1, false, false),
            (Some("other"), true, 2, true, false),
            (Some("other"), true, 33, false, false),
            (Some("first"), true, 2, false, true),
        ] {
            let game = sim.c.obj(&[
                (fld(4, "isAuth"), V::B(auth)),
                (fld(4, "script"), parser.clone()),
            ]);
            let inf = sim
                .c
                .obj(&[(script, source.map_or(V::Null, |value| V::S(value.into())))]);
            let el = sim.c.obj(&[(fld(0, "game"), game), (fld(0, "inf"), inf)]);
            let event = sim.c.enm(bit, vec![]);
            assert_eq!(
                sim.run(f.findex, vec![el.clone(), event.clone()]),
                V::B(has)
            );
            assert_eq!(sim.c.take("parse").len(), usize::from(parse));
            assert_eq!(sim.run(f.findex, vec![el, event]), V::B(has));
            assert!(sim.c.take("parse").is_empty());
        }
    }
}
