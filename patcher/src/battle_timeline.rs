// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Stream the first element of each group to the original event comparison.
// genTimeline consumes battle RNG. Even after a mismatch, finish the same
// lookahead as getUnitsTimeline, including AreaEffects across page boundaries.
use super::*;
use hlbc::types::ValBool;

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let tl = obj_type(code, "battle.ui.win.Timeline")?;
    let battle = obj_type(code, "battle.Battle")?;
    let update = method(code, tl, "update")?;
    let init = method(code, tl, "init")?;
    let fi = fun_index(code, update.findex)?;
    let source = method(code, battle, "getUnitsTimeline")?;
    let generate = method(code, battle, "genTimeline")?.findex;
    let u = &update.ops;
    let o = &source.ops;
    let r = &update.regs;
    let s = &source.regs;
    let events = typed(code, tl, "eventsElts", obj_type(code, "hl.types.ArrayObj")?)?;
    let Some(
        [GetGlobal {
            global,
            dst: Reg(8),
        }, Field {
            obj: Reg(8),
            field: prefs,
            dst: Reg(7),
        }, NullCheck { reg: Reg(7) }, Field {
            obj: Reg(7),
            field: scroll_field,
            dst: Reg(4),
        }, JFalse {
            cond: Reg(4),
            offset: 2,
        }, Int { dst: Reg(6), ptr }, JAlways { offset: 1 }, GetThis { dst: Reg(6), .. }, Call2 {
            arg1: Reg(6), fun, ..
        }],
    ) = init.ops.get(9..18)
    else {
        bail!("unexpected Timeline.init limit")
    };
    let (global, prefs, scroll_field) = (*global, *prefs, *scroll_field);
    if u.len() != 132
        || o.len() != 166
        || r.len() != 30
        || s.len() != 27
        || init.regs.len() <= 8
        || init.regs[4] != s[11]
        || *fun != source.findex
        || code.ints.get(ptr.0) != Some(&-1)
        || field_name(code, init.regs[7], scroll_field) != Some("scrollTimeline")
        || s[3] != r[15]
        || s[13] != s[3]
        || s[0] != battle
        || r[0] != tl
        || r[5] != battle
        || r[17] != s[16]
        || s[18] != s[16]
        || r[3] != s[11]
        || r[13] != s[1]
        || r[14] != s[1]
        || !matches!(u[3], JEq { offset: 5, .. })
        || !matches!(u[9..15],[
            Int{dst:Reg(8),ptr:z},Type{dst:Reg(11),ty},
            Call2{dst:Reg(9),fun,arg0:Reg(11),arg1:Reg(8)},
            UnsafeCast{dst:Reg(10),src:Reg(9)},Call1{dst:Reg(7),arg0:Reg(10),..},
            Int{dst:Reg(8),ptr:z2}
        ] if ty==r[17] && code.ints.get(z.0)==Some(&0) && z==z2
             && code.natives.iter().any(|n|n.findex==fun && super::s(code,n.name)=="alloc_array"))
        || !matches!(u[15],GetThis{dst:Reg(5),field} if field==typed(code,tl,"battle",battle)?)
        || !matches!(u[17],GetThis{dst:Reg(13),field} if field==typed(code,tl,"count",s[1])?)
        || !matches!(u[18],Call2{fun,arg0:Reg(5),arg1:Reg(13),..} if fun==source.findex)
        || !matches!(u[55],GetThis{dst:Reg(15),field} if field==events)
        || !matches!(
            u[63],
            UnsafeCast {
                dst: Reg(20),
                src: Reg(6)
            }
        )
        || !matches!(u[83],Field{dst:Reg(22),obj:Reg(20),field} if field_name(code,r[20],field)==Some("elt"))
        || !matches!(u[84],Call2{fun,dst:Reg(3),arg0:Reg(17),arg1:Reg(22)} if code.natives.iter().any(|n|n.findex==fun && super::s(code,n.name)=="type_enum_eq"))
        || !matches!(u[96], JNotEq { offset: 27, .. })
        || !matches!(u[108],Field{field,..} if field_name(code,r[20],field)==Some("aiClassKind"))
        || !matches!(u[114],Call1{fun,..} if fname(code,fun)=="getActiveClass")
        || !matches!(u[128],Call1{fun,arg0:Reg(0),..} if fname(code,fun)=="rebuild")
        || !matches!(
            u[129..131],
            [JAlways { offset: 1 }, JAlways { offset: -85 }]
        )
        || !matches!(u[131], Ret { ret: Reg(2) })
        || !matches!(o[2],Field{field,obj:Reg(4),dst:Reg(3)} if field_name(code,s[4],field)==Some("units"))
        || o[24..71]
            .iter()
            .any(|op| coop_spectate::dst_of(op) == Some(Reg(18)))
        || !matches!(
            o[44],
            JNotNull {
                reg: Reg(13),
                offset: 5
            }
        )
        || !matches!(
            o[46],
            JSGte {
                a: Reg(15),
                b: Reg(1),
                offset: 3
            }
        )
        || !matches!(o[5],Int{dst:Reg(5),ptr} if code.ints.get(ptr.0)==Some(&0))
        || !matches!(o[30],Field{field,..} if field_name(code,s[4],field)==Some("timelines"))
        || !matches!(
            o[32],
            Mov {
                dst: Reg(14),
                src: Reg(2)
            }
        )
        || !matches!(o[33], Incr { dst: Reg(2) })
        || !matches!(o[47],Call1{fun,dst:Reg(13),arg0:Reg(0)} if fun==generate)
        || !matches!(
            o[61],
            UnsafeCast {
                dst: Reg(16),
                src: Reg(9)
            }
        )
        || ![66, 95]
            .iter()
            .all(|&i| matches!(o[i],Int{ptr,..} if code.ints.get(ptr.0)==Some(&4)))
        || !matches!(o[70],Field{field,..} if field_name(code,s[19],field)==Some("skillZoneProps"))
        || !matches!(o[103],Field{field,..} if field==field_of_virtual(code,s[20],"skillId")?.0)
        || !matches!(o[110],Field{field,..} if field==field_of_virtual(code,s[20],"unit")?.0)
        || !matches!(o[115],Call2{arg1:Reg(16),fun,..} if fname(code,fun)=="push")
        || ![100, 107, 114]
            .iter()
            .all(|&i| jump_targets(source, i) == [117])
        || ![27, 49, 50]
            .iter()
            .all(|&i| jump_targets(source, i) == [52])
        || jump_targets(source, 62) != [64]
    {
        bail!("unexpected Timeline grouping or event comparison")
    }
    let dbg = update
        .debug_info
        .as_ref()
        .and_then(|v| v.first())
        .context("missing Timeline debug info")?
        .0;
    let (bt, int, elt) = (r[3], s[1], r[17]);
    // mismatch(timeline,index,element) preserves the AI class check.
    let mut cr = r.clone();
    cr[1] = int;
    cr[2] = elt;
    let mut cmp = asm::Asm::new();
    cmp.op(Mov {
        dst: Reg(14),
        src: Reg(1),
    });
    cmp.op(Mov {
        dst: Reg(17),
        src: Reg(2),
    });
    for op in &u[55..64] {
        cmp.op(op.clone())
    }
    cmp.jmp(
        JNull {
            reg: Reg(20),
            offset: 0,
        },
        "missing",
    );
    for op in &u[82..85] {
        cmp.op(op.clone())
    }
    cmp.jmp(
        JFalse {
            cond: Reg(3),
            offset: 0,
        },
        "missing",
    );
    for op in &u[93..126] {
        cmp.op(op.clone())
    }
    cmp.label("missing");
    cmp.op(u[126].clone());
    cmp.op(Ret { ret: Reg(4) });
    let (game_t, prefs_t) = (init.regs[8], init.regs[7]);
    let length = typed(code, s[3], "length", int)?;
    let mut regs = asm::Regs(s.clone());
    regs.0[2] = tl;
    let page = regs.r(int);
    let group = regs.r(int);
    let seen = regs.r(int);
    let forecast = regs.r(bt);
    let scroll = regs.r(bt);
    let game = regs.r(game_t);
    let settings = regs.r(prefs_t);
    let mismatch = Reg(11);
    let mut a = asm::Asm::new();
    a.op(Bool {
        dst: mismatch,
        value: ValBool(false),
    });
    a.op(o[5].clone());
    a.op(GetGlobal { dst: game, global });
    a.op(Field {
        dst: settings,
        obj: game,
        field: prefs,
    });
    a.op(NullCheck { reg: settings });
    a.op(Field {
        dst: scroll,
        obj: settings,
        field: scroll_field,
    });
    a.op(Mov {
        dst: forecast,
        src: mismatch,
    });
    a.op(Mov {
        dst: seen,
        src: Reg(5),
    });
    a.op(Mov {
        dst: group,
        src: Reg(5),
    });
    for op in &o[..4] {
        a.op(op.clone())
    }
    a.op(Field {
        dst: Reg(14),
        obj: Reg(3),
        field: length,
    });
    a.jmp(
        JEq {
            a: Reg(14),
            b: Reg(5),
            offset: 0,
        },
        "end",
    );
    a.op(Mov {
        dst: page,
        src: Reg(5),
    });
    a.op(Null { dst: Reg(10) });
    a.op(Null { dst: Reg(18) });
    a.loop_head("next");
    // Keep the original page fetch, fallback and end-of-page checks.
    for (i, op) in o.iter().enumerate().take(67).skip(24) {
        match i {
            27 | 49 => a.jmp(op.clone(), "read"),
            44 | 46 => a.jmp(op.clone(), "available"),
            47 => {
                // A scrolling panel displays all stored pages, never predictions.
                // Keep vanilla's RNG lookahead only up to the first excess group.
                a.jmp(
                    JSGt {
                        a: seen,
                        b: Reg(1),
                        offset: 0,
                    },
                    "end",
                );
                a.op(Mov {
                    dst: forecast,
                    src: scroll,
                });
                a.op(op.clone());
            }
            50 => {
                a.label("available");
                a.jmp(op.clone(), "read");
            }
            52 => {
                a.label("read");
                a.op(op.clone());
            }
            32 => a.op(Mov {
                dst: Reg(14),
                src: page,
            }),
            33 => a.op(Incr { dst: page }),
            51 | 63 => a.jmp(JAlways { offset: 0 }, "end"),
            _ => a.op(op.clone()),
        }
    }
    a.jmp(o[67].clone(), "head");
    for op in &o[68..71] {
        a.op(op.clone())
    }
    a.jmp(o[71].clone(), "head");
    a.jmp(
        JNull {
            reg: Reg(18),
            offset: 0,
        },
        "head",
    );
    for (i, op) in o.iter().enumerate().take(115).skip(93) {
        match i {
            96 | 100 | 107 | 114 => a.jmp(op.clone(), "head"),
            _ => a.op(op.clone()),
        }
    }
    a.jmp(JAlways { offset: 0 }, "next");
    a.label("head");
    a.jmp(
        JSLt {
            a: seen,
            b: Reg(1),
            offset: 0,
        },
        "accept",
    );
    a.jmp(
        JFalse {
            cond: scroll,
            offset: 0,
        },
        "end",
    );
    a.jmp(
        JTrue {
            cond: forecast,
            offset: 0,
        },
        "end",
    );
    a.label("accept");
    a.op(Incr { dst: seen });
    a.op(Mov {
        dst: Reg(18),
        src: Reg(16),
    });
    a.jmp(
        JTrue {
            cond: forecast,
            offset: 0,
        },
        "next",
    );
    a.jmp(
        JTrue {
            cond: mismatch,
            offset: 0,
        },
        "advance",
    );
    let call = asm::push_fn(code, vec![tl, int, elt], bt, cr, cmp.finish(), dbg)?;
    a.call(mismatch, call, &[Reg(2), group, Reg(16)]);
    a.label("advance");
    a.op(Incr { dst: group });
    a.jmp(JAlways { offset: 0 }, "next");
    a.label("end");
    a.op(Field {
        dst: Reg(3),
        obj: Reg(2),
        field: events,
    });
    a.op(NullCheck { reg: Reg(3) });
    a.op(Field {
        dst: Reg(14),
        obj: Reg(3),
        field: length,
    });
    a.jmp(
        JEq {
            a: group,
            b: Reg(14),
            offset: 0,
        },
        "return",
    );
    a.op(Bool {
        dst: mismatch,
        value: ValBool(true),
    });
    a.label("return");
    a.op(Ret { ret: mismatch });
    let check = asm::push_fn(code, vec![battle, int, tl], bt, regs.0, a.finish(), dbg)?;
    let f = &mut code.functions[fi];
    let o = &mut f.ops;
    let tail = [
        o[15].clone(),
        o[16].clone(),
        o[17].clone(),
        Call3 {
            dst: Reg(3),
            fun: check,
            arg0: Reg(5),
            arg1: Reg(13),
            arg2: Reg(0),
        },
        JFalse {
            cond: Reg(3),
            offset: 1,
        },
        o[128].clone(),
        o[131].clone(),
    ];
    o.truncate(9);
    o.extend(tail);
    if let Some(d) = &mut f.debug_info {
        d.truncate(o.len())
    }
    if let Some(assigns) = &mut f.assigns {
        assigns.retain(|(_, at, _)| *at <= 9)
    }
    eprintln!("patched Timeline streaming event comparison");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        asm::testutil::*,
        testsim::{Sim, V},
    };
    #[test]
    fn groups_across_pages_and_preserves_rng_lookahead() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(img) = std::fs::read(path) else {
                continue;
            };
            let mut c = read(&img);
            let n = c.functions.len();
            let battle = obj_type(&c, "battle.Battle").unwrap();
            let tl = obj_type(&c, "battle.ui.win.Timeline").unwrap();
            let fi = fun_index(&c, method(&c, battle, "getUnitsTimeline").unwrap().findex).unwrap();
            let original = std::mem::replace(&mut c.functions[fi].ops[47], Opcode::Nop);
            let before = write(&c);
            optional_perf(&mut c, "timeline", patch);
            assert!(before == write(&c));
            c.functions[fi].ops[47] = original;
            patch(&mut c).unwrap();
            let c = read(&write(&c));
            let check = &c.functions[n + 1];
            let cmp = &c.functions[n];
            for f in [method(&c, tl, "update").unwrap(), cmp, check] {
                check_flow(f);
                check_types(&c, f, 0..f.ops.len());
            }
            let fld = |t, name| field(&c, t, name).unwrap().0;
            let array = check.regs[3];
            let arr =
                |s: &mut Sim<'_>, items| s.c.arr(fld(array, "length"), fld(array, "array"), items);
            let mut sim = Sim::new(
                &c,
                n,
                |s, f, a| {
                    if fun_index(&c, f).is_ok_and(|i| i >= n) {
                        return None;
                    }
                    if c.natives
                        .iter()
                        .any(|x| x.findex == f && super::super::s(&c, x.name) == "type_enum_eq")
                    {
                        return Some(V::B(a[0] == a[1]));
                    }
                    match fname(&c, f) {
                        "genTimeline" => {
                            s.log.push(("gen", vec![]));
                            Some(s.map("next", "page"))
                        }
                        "get_classes" | "getActiveClass" => Some(a[0].clone()),
                        other => panic!("{other}"),
                    }
                },
                |_, _, _| unreachable!(),
            );
            let area = |s: &mut Sim<'_>, key: &str, unit| {
                let props = s.c.obj(&[
                    (
                        field_of_virtual(&c, check.regs[20], "skillId").unwrap().0,
                        V::S(key.into()),
                    ),
                    (
                        field_of_virtual(&c, check.regs[20], "unit").unwrap().0,
                        unit,
                    ),
                ]);
                let obj = s.c.obj(&[(fld(check.regs[19], "skillZoneProps"), props)]);
                s.c.enm(4, vec![obj])
            };
            let unit = sim.c.obj(&[]);
            let a = area(&mut sim, "fire", unit.clone());
            let b = area(&mut sim, "fire", unit.clone());
            let d = area(&mut sim, "ice", unit);
            let e = area(&mut sim, "ice", V::Null);
            let inf = sim.c.obj(&[(
                field_of_virtual(&c, cmp.regs[26], "id").unwrap().0,
                V::S("ai".into()),
            )]);
            let data = sim.c.obj(&[(fld(cmp.regs[27], "inf"), inf)]);
            let ai = sim.c.obj(&[(fld(cmp.regs[23], "data"), data)]);
            let last = sim.c.enm(1, vec![ai]);
            let events: Vec<_> = [a.clone(), d.clone(), e.clone(), last.clone()]
                .into_iter()
                .map(|v| {
                    sim.c.obj(&[
                        (fld(cmp.regs[20], "elt"), v),
                        (fld(cmp.regs[20], "aiClassKind"), V::S("ai".into())),
                    ])
                })
                .collect();
            let panel = arr(&mut sim, events.clone());
            let owner = sim.c.obj(&[(fld(tl, "eventsElts"), panel)]);
            let init = method(&c, tl, "init").unwrap();
            let Opcode::GetGlobal { global, .. } = init.ops[9] else {
                unreachable!()
            };
            let pref = field_of_virtual(&c, init.regs[7], "scrollTimeline")
                .unwrap()
                .0;
            let settings = sim.c.obj(&[(pref, V::B(false))]);
            let app = sim.c.obj(&[(fld(init.regs[8], "PREFS"), settings.clone())]);
            sim.c.globals.insert(global.0, app);
            let first = arr(&mut sim, vec![a]);
            let second = arr(&mut sim, vec![b, d, e, last]);
            let pages = arr(&mut sim, vec![first, second]);
            let state = check.regs[4];
            let units = arr(&mut sim, vec![V::Null]);
            let st = sim.c.obj(&[
                (fld(state, "timelines"), pages),
                (fld(state, "units"), units),
            ]);
            let game = sim.c.obj(&[(fld(battle, "state"), st.clone())]);
            let spare = sim.c.enm(0, vec![]);
            let next = arr(&mut sim, vec![spare]);
            let empty = arr(&mut sim, vec![]);
            sim.c.put("next", "page", empty.clone());
            // A short final page already represented by four icons stays stable.
            assert_eq!(
                sim.run(check.findex, vec![game.clone(), V::I(6), owner.clone()]),
                V::B(false)
            );
            assert_eq!(sim.c.take("gen").len(), 1);
            sim.c.put("next", "page", next);
            for (count, icons, scroll, change, want, gens) in [
                (0, 0, false, false, false, 0),
                (2, 2, false, false, false, 0),
                (2, 4, false, false, true, 0),
                (2, 4, true, false, false, 0),
                (2, 2, true, false, true, 0),
                (4, 4, false, false, false, 1),
                (5, 4, true, false, false, 2),
                (4, 4, false, true, true, 1),
                (2, 2, false, true, true, 0),
            ] {
                sim.c.set(&settings, pref, V::B(scroll));
                let list = arr(&mut sim, events[..icons].to_vec());
                sim.c.set(&owner, fld(tl, "eventsElts"), list);
                if change {
                    sim.c.set(
                        &events[if count == 4 { 3 } else { 0 }],
                        fld(cmp.regs[20], if count == 4 { "aiClassKind" } else { "elt" }),
                        V::Null,
                    );
                }
                let before = sim.c.heap.len();
                assert_eq!(
                    sim.run(check.findex, vec![game.clone(), V::I(count), owner.clone()]),
                    V::B(want)
                );
                assert_eq!(sim.c.heap.len(), before);
                assert_eq!(sim.c.take("gen").len(), gens);
            }
            sim.c.set(&st, fld(state, "units"), empty.clone());
            assert_eq!(
                sim.run(check.findex, vec![game.clone(), V::I(1), owner.clone()]),
                V::B(true)
            );
            sim.c.set(&owner, fld(tl, "eventsElts"), empty);
            assert_eq!(
                sim.run(check.findex, vec![game, V::I(1), owner]),
                V::B(false)
            );
            assert!(sim.c.take("gen").is_empty());
        }
    }
}
