// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
use super::*;

pub(crate) fn status(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let owner = obj_type(code, "battle.ui.comp.StatusList")?;
    let f = method(code, owner, "sync")?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    let Some(InstanceClosure {
        dst: Reg(13),
        fun,
        obj: Reg(14),
    }) = o.get(23)
    else {
        bail!("missing status closure")
    };
    let cb = &code.functions[fun_index(code, *fun)?];
    let (mut args, ret) = sig(code, *fun)?;
    let list = field(code, owner, "statusList")?.0;
    let b = &cb.ops;
    if o.len()!=104 || f.regs.len()!=24 || b.len()!=204 || cb.regs.len()!=33
        || args!=[f.regs[14],f.regs[19]] || cb.regs[7]!=owner || ret!=f.regs[2]
        || !matches!(o[4],Bool{dst:Reg(7),value} if !value.0)
        || !matches!(o[12],Int{dst:Reg(11),ptr} if code.ints.get(ptr.0)==Some(&-1))
        || !matches!(o[22],SetEnumField{value:Reg(14),field:RefField(2),src:Reg(0)})
        || !matches!(o[50],CallClosure{fun:Reg(13),..})
        || !matches!(o[57],Call3{fun,arg1:Reg(13),..} if fname(code,fun)=="iterAllStatus")
        || !matches!(o[67],JTrue{cond:Reg(22),offset:24})
        || !matches!(o[80],GetThis{dst:Reg(17),field} if field==list)
        || !matches!(o[83],JEq{a:Reg(4),b:Reg(11),offset:8})
        || !matches!(o[85],Bool{dst:Reg(22),value} if value.0)
        || !matches!(o[100],JFalse{cond:Reg(22),offset:1})
        || !matches!(o[101],Call1{fun,..} if fname(code,fun)=="rebuild")
        || !matches!(b[96],JFalse{cond:Reg(6),offset:106})
        || !matches!(b[107],JTrue{cond:Reg(6),offset:95})
        || !matches!(b[118],Incr{dst:Reg(30)})
        || !matches!(b[125],JSLt{a:Reg(30),b:Reg(22),offset:11})
        || !matches!(b[164],JNotEq{offset:28,..})
        || !matches!(b[192],JEq{offset:10,..})
        || !matches!(b[203],Ret{..})
        || ![5,16,59,70,83,87,120,137,168].into_iter().all(|i| matches!(b[i],EnumField{dst:Reg(7),value:Reg(0),field:RefField(2),..}))
        || ![97,126,193,108,141,172].into_iter().all(|i| matches!(b[i],EnumField{value:Reg(0),field,..} if field.0==usize::from(matches!(i,108|141|172))))
    {bail!("unexpected status iterator or comparison")}
    let dbg = cb.debug_info.as_ref().context("status callback line")?[0].0;
    let mut regs = cb.regs.clone();
    let mut body = b.clone();
    let (bt, it, ct) = (f.regs[7], f.regs[11], f.regs[13]);
    let base = obj(code, owner)?.fields.len();
    let (dirty, idx) = (RefField(base), RefField(base + 1));
    // Preserve filtering, ordering, kind and count comparisons. Only captured cells change.
    args[0] = owner;
    regs[0] = owner;
    for op in &mut body {
        if matches!(
            op,
            EnumField {
                value: Reg(0),
                dst: Reg(7),
                field: RefField(2),
                ..
            }
        ) {
            *op = Mov {
                dst: Reg(7),
                src: Reg(0),
            }
        }
    }
    for (at, end, r, field) in [
        (97, 107, 6, dirty),
        (108, 118, 30, idx),
        (141, 152, 22, idx),
        (172, 183, 23, idx),
    ] {
        body[at..end].fill(Nop);
        body[at] = GetThis { dst: Reg(r), field };
    }
    body[119] = SetThis {
        field: idx,
        src: Reg(30),
    };
    for at in [126, 193] {
        body[at..at + 10].fill(Nop);
        body[at] = Bool {
            dst: Reg(6),
            value: hlbc::types::ValBool(true),
        };
        body[at + 1] = SetThis {
            field: dirty,
            src: Reg(6),
        };
    }
    if body
        .iter()
        .any(|op| matches!(op, EnumField { value: Reg(0), .. }))
    {
        bail!("unhandled status closure capture")
    }
    let cb = asm::push_fn(code, args, ret, regs, body, dbg)?;
    let [_, _, cached] = append_fields(
        code,
        owner,
        [("mpSyncDirty", bt), ("mpSyncIdx", it), ("mpSyncCb", ct)],
    )?;
    let f = &mut code.functions[fi];
    // A user-defined statusFilter can nest a second sync on the same list.
    let saved_dirty = new_reg(f, bt);
    let saved_idx = new_reg(f, it);
    let o = &mut f.ops;
    let init = [
        GetThis {
            dst: saved_dirty,
            field: dirty,
        },
        GetThis {
            dst: saved_idx,
            field: idx,
        },
        o[4].clone(),
        SetThis {
            field: dirty,
            src: Reg(7),
        },
        o[12].clone(),
        SetThis {
            field: idx,
            src: Reg(11),
        },
        GetThis {
            dst: Reg(13),
            field: cached,
        },
        JNotNull {
            reg: Reg(13),
            offset: 16,
        },
        InstanceClosure {
            dst: Reg(13),
            obj: Reg(0),
            fun: cb,
        },
        SetThis {
            field: cached,
            src: Reg(13),
        },
    ];
    o[..24].fill(Nop);
    o[..init.len()].clone_from_slice(&init);
    o[58..67].fill(Nop);
    o[58] = GetThis {
        dst: Reg(22),
        field: dirty,
    };
    o[68..78].fill(Nop);
    o[68] = GetThis {
        dst: Reg(4),
        field: idx,
    };
    o[86..100].fill(Nop);
    o[92] = SetThis {
        field: dirty,
        src: saved_dirty,
    };
    o[93] = SetThis {
        field: idx,
        src: saved_idx,
    };
    eprintln!("patched StatusList.sync: scalar comparison and cached visitor");
    Ok(())
}

pub(crate) fn lite(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let hud = obj_type(code, "battle.ui.comp.LiteUnitHud")?;
    let f = method(code, hud, "sync")?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    let unit = obj_type(code, "st.Unit")?;
    let iter = method(code, unit, "iterAllStatus")?;
    let b = &iter.ops;
    let Some(InstanceClosure {
        obj: Reg(0),
        dst: Reg(20),
        fun: matches_target,
    }) = o.get(47).cloned()
    else {
        bail!("missing target predicate")
    };
    let arr = obj_type(code, "hl.types.ArrayObj")?;
    let (len, it) = field(code, arr, "length")?;
    let (array, raw) = field(code, arr, "array")?;
    let r = &f.regs;
    if o.len()!=421 || r.len()!=70 || r[17]!=arr || r[37]!=unit || b.len()!=125 || iter.regs.len()!=36
        || !matches!(o[46],ToVirtual{dst:Reg(19),src:Reg(17)})
        || !matches!(o[48],InstanceClosure{dst:Reg(21),obj:Reg(20),..})
        || !matches!(o[49],Call2{fun,dst:Reg(16),arg0:Reg(19),arg1:Reg(21)} if fname(code,fun)=="find")
        || !matches!(o[50],SafeCast{dst:Reg(22),src:Reg(16)})
        || !matches!(o[51],Mov{dst:Reg(13),src:Reg(22)})
        || sig(code,matches_target)?!=(vec![hud,r[13]],r[38])
        || !matches!(o[212],Call2{fun,..} if code.natives.iter().any(|n| n.findex==fun && s(code,n.name)=="alloc_array"))
        || !matches!(o[214],JTrue{cond:Reg(38),offset:8})
        || !matches!(o[224],ToDyn{src:Reg(38),..})
        || !matches!(o[237],JTrue{cond:Reg(38),offset:7})
        || !matches!(o[242],InstanceClosure{dst:Reg(42),obj:Reg(17),..})
        || !matches!(o[243],Null{dst:Reg(43)})
        || !matches!(o[244],Call3{fun,arg0:Reg(37),arg1:Reg(42),arg2:Reg(43),..} if fun==iter.findex)
        || !matches!(o[255],CallMethod{ref args,..} if args==&[Reg(44),Reg(38)])
        || !matches!(b[4],Null{dst:Reg(4)})
        || !matches!(b[5],GetGlobal{global,..} if job_xp::const_str(code,global)==Some("WarHorse"))
        || !matches!(b[6],Call2{fun,arg0:Reg(0),..} if fname(code,fun)=="isCategory")
        || !matches!(b[18],Call4{fun,arg1:Reg(0),..} if fname(code,fun)=="getRider")
        || !matches!(b[22],Mov{dst:Reg(4),src:Reg(13)})
        || !matches!(b[31],GetThis{field,..} if field_name(code,unit,field)==Some("status"))
        // Only the two internal null-handling jumps survive removing the loop label.
        || !(31..42).all(|i| match i {
            32 => jump_targets(iter,i)==[35],
            34 => jump_targets(iter,i)==[38],
            _ => jump_targets(iter,i).is_empty(),
        })
        || !matches!(b[41],Field{obj:Reg(20),field,..} if field==len)
        || !matches!(b[52],JFalse{cond:Reg(3),offset:36})
        || !matches!(b[107],Call3{fun,arg0:Reg(4),..} if fun==iter.findex)
        || !matches!(o[286],Int{dst:Reg(5),ptr} if code.ints.get(ptr.0)==Some(&24))
        || !matches!(o[288],SetEnumField{value:Reg(51),field:RefField(0),src:Reg(5)})
        || !matches!(o[289],InstanceClosure{dst:Reg(50),obj:Reg(51),..})
        || ![323,345,373].into_iter().all(|i| matches!(o[i-2],NullCheck{reg:Reg(50)}) && matches!(o[i],CallClosure{dst:Reg(52),fun:Reg(50),ref args} if args==&[Reg(8),Reg(54)]))
        || !matches!(o[225],Int{ptr,..} if code.ints.get(ptr.0)==Some(&0))
        || !matches!(b[38],Int{dst:Reg(15),ptr} if code.ints.get(ptr.0)==Some(&0))
        || ![7,9,19].into_iter().all(|i|jump_targets(iter,i)==[23])
        || !matches!(b[1],Bool{dst:Reg(3),value} if !value.0)
        || !matches!(b[41],Field{dst:Reg(24),..})
    {bail!("unexpected LiteUnitHud target, rider or clamp")}
    let closure = |at: usize| -> Result<&[Opcode]> {
        let InstanceClosure { fun, .. } = o[at] else {
            bail!("missing HUD closure")
        };
        Ok(&code.functions[fun_index(code, fun)?].ops)
    };
    // Presence by length is valid only for the unconditional found[0] = true visitor.
    if !matches!(closure(242)?, [
        NullCheck{reg:Reg(0)}, Int{dst:Reg(2),ptr}, Bool{dst:Reg(3),value},
        Field{dst:Reg(4),obj:Reg(0),field:l}, JULt{a:Reg(2),b:Reg(4),offset:1},
        Call2{fun,arg0:Reg(0),arg1:Reg(2),..}, Field{dst:Reg(6),obj:Reg(0),field:a},
        ToDyn{dst:Reg(7),src:Reg(3)}, SetArray{array:Reg(6),index:Reg(2),src:Reg(7)}, Ret{..}
    ] if code.ints.get(ptr.0)==Some(&0) && value.0 && *l==len && *a==array && fname(code,*fun)=="__expand")
        || !matches!(
            closure(289)?,
            [
                JSGte {
                    a: Reg(1),
                    b: Reg(2),
                    offset: 1
                },
                Ret { ret: Reg(2) },
                EnumField {
                    dst: Reg(4),
                    value: Reg(0),
                    field: RefField(0),
                    ..
                },
                JSGte {
                    a: Reg(4),
                    b: Reg(1),
                    offset: 2
                },
                EnumField {
                    dst: Reg(3),
                    value: Reg(0),
                    field: RefField(0),
                    ..
                },
                Ret { ret: Reg(3) },
                Ret { ret: Reg(1) }
            ]
        )
    {
        bail!("unexpected HUD status filter or clamp body")
    }
    let dbg = f.debug_info.as_ref().context("HUD line")?[0].0;
    let (target, bt, dyn_t) = (r[13], r[38], r[16]);
    let mut presence = b[4..23].to_vec();
    // iterAllStatus(false) takes the union with the live rider. Dedup cannot empty a nonempty union.
    presence.extend_from_slice(&b[31..39]);
    presence.extend_from_slice(&b[40..42]);
    let mut p_regs = iter.regs[..25].to_vec();
    p_regs[1] = bt;
    let Int { ptr: zero, .. } = o[225] else {
        unreachable!()
    };
    let mut max = o[286].clone();
    if let Int { dst, .. } = &mut max {
        *dst = Reg(2)
    }
    let find = asm::push_fn(
        code,
        vec![hud, arr],
        target,
        vec![hud, arr, it, it, raw, dyn_t, target, bt],
        vec![
            NullCheck { reg: Reg(1) },
            Int {
                dst: Reg(2),
                ptr: zero,
            },
            Label,
            Field {
                dst: Reg(3),
                obj: Reg(1),
                field: len,
            },
            JSGte {
                a: Reg(2),
                b: Reg(3),
                offset: 7,
            },
            Field {
                dst: Reg(4),
                obj: Reg(1),
                field: array,
            },
            GetArray {
                dst: Reg(5),
                array: Reg(4),
                index: Reg(2),
            },
            SafeCast {
                dst: Reg(6),
                src: Reg(5),
            },
            Call2 {
                dst: Reg(7),
                fun: matches_target,
                arg0: Reg(0),
                arg1: Reg(6),
            },
            JTrue {
                cond: Reg(7),
                offset: 3,
            },
            Incr { dst: Reg(2) },
            JAlways { offset: -10 },
            Null { dst: Reg(6) },
            Ret { ret: Reg(6) },
        ],
        dbg,
    )?;
    let has = next_findex(code)?;
    presence.extend([
        JSLt {
            a: Reg(15),
            b: Reg(24),
            offset: 3,
        },
        JNull {
            reg: Reg(4),
            offset: 4,
        },
        Call1 {
            dst: Reg(1),
            fun: has,
            arg0: Reg(4),
        },
        Ret { ret: Reg(1) },
        Bool {
            dst: Reg(1),
            value: hlbc::types::ValBool(true),
        },
        Ret { ret: Reg(1) },
        Bool {
            dst: Reg(1),
            value: hlbc::types::ValBool(false),
        },
        Ret { ret: Reg(1) },
    ]);
    asm::push_fn(code, vec![unit], bt, p_regs, presence, dbg)?;
    let clamp = asm::push_fn(
        code,
        vec![it, it],
        it,
        vec![it; 3],
        vec![
            JSGte {
                a: Reg(0),
                b: Reg(1),
                offset: 1,
            },
            Ret { ret: Reg(1) },
            max,
            JSGte {
                a: Reg(2),
                b: Reg(0),
                offset: 1,
            },
            Ret { ret: Reg(2) },
            Ret { ret: Reg(0) },
        ],
        dbg,
    )?;
    let o = &mut code.functions[fi].ops;
    o[46..52].fill(Nop);
    o[46] = Call2 {
        dst: Reg(13),
        fun: find,
        arg0: Reg(0),
        arg1: Reg(17),
    };
    o[210..214].fill(Nop);
    o[224..237].fill(Nop);
    o[242..245].fill(Nop);
    o[242] = Call1 {
        dst: Reg(38),
        fun: has,
        arg0: Reg(37),
    };
    o[247..255].fill(Nop);
    o[287..290].fill(Nop);
    for i in [323, 345, 373] {
        o[i - 2] = Nop;
        o[i] = Call2 {
            dst: Reg(52),
            fun: clamp,
            arg0: Reg(8),
            arg1: Reg(54),
        };
    }
    eprintln!("patched LiteUnitHud.sync: direct target scan, live rider and fill clamp");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn status_and_lite_paths() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let mut c = read(&bytes);
            let n = c.functions.len();
            for (name, at, pass) in [
                (
                    "battle.ui.comp.StatusList",
                    23,
                    status as fn(&mut Bytecode) -> Result<()>,
                ),
                ("battle.ui.comp.LiteUnitHud", 47, lite),
            ] {
                let id = method(&c, obj_type(&c, name).unwrap(), "sync")
                    .unwrap()
                    .findex;
                let fi = fun_index(&c, id).unwrap();
                if name == "battle.ui.comp.LiteUnitHud" {
                    for (site, at) in [(242, 2), (289, 3)] {
                        let Opcode::InstanceClosure { fun, .. } = c.functions[fi].ops[site] else {
                            unreachable!()
                        };
                        let cb = fun_index(&c, fun).unwrap();
                        let saved = std::mem::replace(&mut c.functions[cb].ops[at], Opcode::Nop);
                        assert!(lite(&mut c).is_err());
                        c.functions[cb].ops[at] = saved;
                    }
                }
                let saved = std::mem::replace(&mut c.functions[fi].ops[at], Opcode::Nop);
                let before = write(&c);
                optional_perf(&mut c, name, pass);
                assert!(before == write(&c));
                c.functions[fi].ops[at] = saved;
                pass(&mut c).unwrap();
                check_flow(&c.functions[fi]);
            }
            let c = read(&write(&c));
            for f in &c.functions[n..] {
                check_flow(f);
                check_types(&c, f, 0..f.ops.len());
            }
            check_status(&c, n);
            check_lite(&c, n);
        }
    }

    fn check_status(c: &Bytecode, n: usize) {
        let cb = &c.functions[n];
        let list = cb.regs[0];
        let f = method(c, list, "sync").unwrap();
        check_types(c, f, 0..24);
        check_types(c, f, 58..100);
        let fld = |t, k| field(c, t, k).unwrap().0;
        let entry = |k| field_of_virtual(c, cb.regs[31], k).unwrap().0;
        let mut sim = Sim::new(
            c,
            n,
            |ctx, fun, args| {
                Some(match fname(c, fun) {
                    "sync" => V::Null,
                    "rebuild" => {
                        ctx.log.push(("rebuild", args.to_vec()));
                        V::Null
                    }
                    "get_inf" => ctx.map("inf", "test"),
                    _ => return None,
                })
            },
            |_, _, _| unreachable!(),
        );
        let icon = field_of_virtual(c, cb.regs[4], "icon").unwrap().0;
        let inf = sim.c.obj(&[(icon, V::I(1))]);
        sim.c.put("inf", "test", inf);
        let st = sim.c.obj(&[
            (fld(cb.regs[1], "kind"), V::I(9)),
            (fld(cb.regs[1], "count"), V::I(3)),
            (fld(cb.regs[1], "tempCount"), V::I(1)),
        ]);
        let item = sim
            .c
            .obj(&[(entry("st"), st.clone()), (entry("count"), V::I(4))]);
        let arr = f.regs[17];
        let len = fld(arr, "length");
        let data = fld(arr, "array");
        let shown = sim.c.arr(len, data, vec![item.clone()]);
        let actual = sim.c.arr(len, data, vec![st]);
        let status = sim.c.obj(&[(fld(f.regs[15], "array"), actual.clone())]);
        let unit = sim.c.obj(&[(fld(f.regs[16], "status"), status)]);
        let owner = sim.c.obj(&[
            (fld(list, "u"), unit),
            (fld(list, "forceOnlyOwned"), V::B(true)),
            (fld(list, "statusList"), shown.clone()),
            (fld(list, "mpSyncIdx"), V::I(5)),
        ]);
        for (have, want, count, dirty) in [
            (1, 1, 4, false),
            (1, 1, 3, true),
            (1, 0, 4, true),
            (0, 1, 4, true),
            (0, 0, 4, false),
        ] {
            sim.c.set(&actual, len, V::I(have));
            sim.c.set(&shown, len, V::I(want));
            sim.c.set(&item, entry("count"), V::I(count));
            sim.run(f.findex, vec![owner.clone(), V::Null]);
            assert_eq!(!sim.c.take("rebuild").is_empty(), dirty);
            assert_eq!(sim.c.get(&owner, fld(list, "mpSyncIdx")), V::I(5));
        }
    }

    fn check_lite(c: &Bytecode, n: usize) {
        let find = &c.functions[n + 1];
        let has = &c.functions[n + 2];
        let clamp = &c.functions[n + 3];
        let f = method(c, find.regs[0], "sync").unwrap();
        for i in [46, 242, 323, 345, 373] {
            check_types(c, f, i..i + 1);
        }
        let fld = |t, k| field(c, t, k).unwrap().0;
        let mut sim = Sim::new(
            c,
            0,
            |ctx, fun, a| {
                Some(match fname(c, fun) {
                    "isCategory" => V::B(a[0] == ctx.map("horse", "id")),
                    "get_classesManager" => V::I(1),
                    "getRider" => ctx.map("rider", "current"),
                    _ => return None,
                })
            },
            |_, _, _| unreachable!(),
        );
        for (val, min, out) in [(-1, 0, 0), (0, 4, 4), (10, 0, 10), (25, 4, 24)] {
            assert_eq!(sim.run(clamp.findex, vec![V::I(val), V::I(min)]), V::I(out));
        }
        let arr = find.regs[1];
        let len = fld(arr, "length");
        let hud = sim.c.obj(&[(fld(find.regs[0], "u"), V::I(2))]);
        let items = [1, 2, 2].map(|v| sim.c.obj(&[(fld(find.regs[6], "target"), V::I(v))]));
        let targets = sim.c.arr(len, fld(arr, "array"), items.to_vec());
        for (size, expect) in [(0, V::Null), (1, V::Null), (3, items[1].clone())] {
            sim.c.set(&targets, len, V::I(size));
            assert_eq!(
                sim.run(find.findex, vec![hud.clone(), targets.clone()]),
                expect
            )
        }
        let state = sim.c.obj(&[(fld(has.regs[8], "state"), V::I(1))]);
        let mut unit = |count| {
            let a = sim.c.obj(&[(len, V::I(count))]);
            let proxy = sim.c.obj(&[(fld(has.regs[19], "array"), a)]);
            sim.c.obj(&[
                (fld(has.regs[0], "status"), proxy),
                (fld(has.regs[0], "game"), state.clone()),
            ])
        };
        let horse = unit(0);
        let mounted = unit(1);
        let rider = sim.c.obj(&[(fld(has.regs[9], "unit"), mounted)]);
        sim.c.put("horse", "id", horse.clone());
        for (who, yes) in [(V::Null, false), (rider, true), (V::Null, false)] {
            sim.c.put("rider", "current", who);
            assert_eq!(sim.run(has.findex, vec![horse.clone()]), V::B(yes));
        }
    }
}
