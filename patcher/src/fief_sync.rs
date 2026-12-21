// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
// Fief: rebuild local derived state after replication, never from a new RPC.
use super::asm::{push_fn, Asm, Regs, Snap};
use super::net_guard::insert_at_target;
use super::*;
use hlbc::types::Type;
use Opcode::*;

const FIEF: &str = "st.player.Fief";
const CITY: &str = "st.player.fief.FiefCity";
const SLOT: &str = "st.player.fief.FiefSlot";
const HOLDER: &str = "st.player.fief.fiefEffectsHolders.BaseFiefEffectsHolder";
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

fn patch(c: &mut Bytecode) -> Result<()> {
    let fief = obj_type(c, FIEF)?;
    let city = obj_type(c, CITY)?;
    let slot = obj_type(c, SLOT)?;
    let base = obj_type(c, HOLDER)?;
    let game = obj_type(c, "Game")?;
    let state = obj_type(c, "st.GameState")?;
    let mode = obj_type(c, "st.player.fief.FiefMode")?;
    let arr = obj_type(c, "hl.types.ArrayObj")?;
    let int = prim_type(c, "i32", |t| matches!(t, Type::I32))?;
    let void = prim_type(c, "void", |t| matches!(t, Type::Void))?;
    let districts = typed(c, city, "districts", arr)?;
    let len = typed(c, arr, "length", int)?;
    let city_field = typed(c, fief, "city", city)?;
    let mode_city = typed(c, mode, "city", city)?;
    let mode_game = typed(c, mode, "game", game)?;
    let game_state = typed(c, game, "state", state)?;
    let get_fief = checked(c, "get_fief", &[state], fief)?;
    let broadcast = checked(c, "updateEffects", &[fief], void)?;
    let apply = checked(c, "updateEffects", &[base], void)?;
    let init = checked(c, "_initEffects", &[fief], void)?;
    let objects = checked(c, "updateObjects", &[city], void)?;
    let view = checked(c, "updateView", &[city], void)?;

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
    let cache = site(base, "clearSelfEffectCache", 56)?;
    let getter = site(city, "get_districts", 9)?;
    let city_updates = [
        site(city, "update", 54)?,
        site(city, "_updateView", 116)?,
        site(city, "_updateObjects", 501)?,
    ];
    let initialize = site(fief, "_initEffects", 63)?;
    let update = site(fief, "_updateEffects", 65)?;
    let relation = site(fief, "setRelation__impl", 52)?;
    let switched = site(mode, "onSwitched", 20)?;
    let object = site(slot, "updateObject", 7)?;
    let goal = site(obj_type(c, "st.player.fief.FiefGoal")?, "success__impl", 70)?;
    let build = site(slot, "buildPlace__impl", 72)?;
    let [InstanceClosure { fun, dst, .. }, Call2 {
        fun: do_build,
        arg0: Reg(0),
        arg1,
        ..
    }] = c.functions[build].ops[69..71]
    else {
        bail!("build closure")
    };
    if dst != arg1 || fname(c, do_build) != "doBuild" {
        bail!("build callback")
    }
    let complete = fun_index(c, fun)?;
    let plots = [(complete, 398, Reg(44)), (goal, 67, Reg(24))];
    for (i, at, reg) in plots {
        let f = &c.functions[i];
        if (i == complete && f.ops.len() != 409)
            || f.regs.get(reg.0 as usize) != Some(&city)
            || f.regs.get(1) != Some(&void)
            || !matches!(f.ops[at-2..=at], [Field{dst,field,..},NullCheck{reg:r},Call1{dst:Reg(1),fun,arg0}]
                if field==city_field && dst==reg && r==reg && fun==view && arg0==reg)
            || !net_guard::no_switch_to(f, at)
        {
            bail!("plot update site")
        }
    }
    let val = typed(c, base, "effectValCache", arr)?;
    let has = typed(c, base, "effectHasCache", arr)?;
    let o = &c.functions[cache].ops;
    if !matches!(o[4..9],[GetThis{dst:Reg(4),field:v},JNull{reg:Reg(4),offset:2},
        GetThis{dst:Reg(4),field:h},JNotNull{reg:Reg(4),offset:1},Ret{ret:Reg(3)}] if v==val && h==has)
        || !matches!(o[10],GetThis{dst:Reg(4),field} if field==val)
        || !matches!(o[14], JSGte { offset: 17, .. })
        || !matches!(o[32..35],[Int{..},GetThis{dst:Reg(4),field},NullCheck{reg:Reg(4)}] if field==has)
        || !matches!(o[55], Ret { ret: Reg(3) })
    {
        bail!("effect cache loops")
    }
    let o = &c.functions[getter].ops;
    if c.functions[getter].regs.get(1) != Some(&arr)
        || !matches!(o[0..2],[GetThis{dst:Reg(1),field},JNotNull{reg:Reg(1),offset:5}] if field==districts)
        || !matches!(o[5..],[Call3{dst:Reg(1),fun,arg0:Reg(0),..},SetThis{field:a,src:Reg(1)},GetThis{dst:Reg(1),field:b},Ret{ret:Reg(1)}]
             if a==districts && b==districts && fname(c,fun)=="getStates")
    {
        bail!("district getter")
    }
    let u = &c.functions[update];
    if !matches!(u.ops[8..10],[Call1{fun,arg0:Reg(5),..},GetThis{field,..}] if fun==apply && field==city_field)
        || !matches!(u.ops[63..],[Call1{fun,arg0:Reg(0),dst:Reg(2)},Ret{ret:Reg(2)}] if fname(c,fun)=="_updatePopRatios")
        || !matches!(c.functions[initialize].ops[61],Call1{fun,arg0:Reg(0),..} if fun==u.findex)
        || u.regs.get(2) != Some(&void)
        || !net_guard::no_switch_to(u, 64)
    {
        bail!("effect order")
    }
    let r = &c.functions[relation];
    let relations = field(c, fief, "relationsLevel")?.0;
    if !matches!(
        r.ops[19..21],
        [JNotEq { offset: 1, .. }, Ret { ret: Reg(7) }]
    ) || !matches!(r.ops[28..32], [GetThis{dst,field},NullCheck{reg},ToDyn{dst:val,src:Reg(2)},Call3{fun,arg0,arg1:Reg(1),arg2,..}]
            if field==relations && reg==dst && arg0==dst && arg2==val && fname(c,fun)=="set")
        || !matches!(r.ops[40], JNotEq { offset: 10, .. })
        || !matches!(r.ops[51], Ret { ret: Reg(7) })
        || r.regs.get(7) != Some(&void)
        || !net_guard::no_switch_to(r, 51)
    {
        bail!("relation commit")
    }
    let m = &c.functions[switched];
    if !matches!(m.ops[1],GetThis{field,..} if field==mode_city)
        || !matches!(m.ops[18..],[Call2{fun,arg0:Reg(2),..},Ret{ret:Reg(1)}] if fname(c,fun)=="selectDistrict")
        || m.regs.get(1) != Some(&void)
        || (0..19).any(|i| !jump_targets(m, i).is_empty())
    {
        bail!("Fief entry")
    }
    let obj_field = field(c, slot, "obj")?.0;
    if !matches!(c.functions[object].ops[..],[GetThis{dst:Reg(1),field:a},Null{dst:Reg(3)},SetThis{src:Reg(3),field:b},
        NullCheck{reg:Reg(1)},Call1{arg0:Reg(1),fun:remove,..},Call2{arg0:Reg(0),arg1:Reg(1),fun:set,..},Ret{ret:Reg(2)}]
        if a==obj_field && b==a && fname(c,remove)=="removeChildren" && fname(c,set)=="setObject")
    {
        bail!("slot object")
    }
    let dbg = u
        .debug_info
        .as_ref()
        .and_then(|d| d.first())
        .context("Fief debug file")?
        .0;
    let zero = int_const(c, 0);
    let reset = push_fn(
        c,
        vec![city],
        void,
        vec![city, arr, int, int, void],
        vec![
            JNull {
                reg: Reg(0),
                offset: 7,
            },
            GetThis {
                dst: Reg(1),
                field: districts,
            },
            JNull {
                reg: Reg(1),
                offset: 5,
            },
            Field {
                dst: Reg(2),
                obj: Reg(1),
                field: len,
            },
            Int {
                dst: Reg(3),
                ptr: zero,
            },
            JNotEq {
                a: Reg(2),
                b: Reg(3),
                offset: 2,
            },
            Null { dst: Reg(1) },
            SetThis {
                field: districts,
                src: Reg(1),
            },
            Ret { ret: Reg(4) },
        ],
        dbg,
    )?;
    let post = post_update(c, dbg)?;

    // Each cache is optional. Keep both vanilla loops and their back edges.
    let o = &mut c.functions[cache].ops;
    o[5] = JNull {
        reg: Reg(4),
        offset: 26,
    };
    o[6..9].fill(Nop);
    o[34] = JNull {
        reg: Reg(4),
        offset: 20,
    };

    // Empty results still belong to the caller. Bypass both the store and reload.
    let f = &mut c.functions[getter];
    let n = new_reg(f, int);
    let z = new_reg(f, int);
    insert_ops(
        f,
        6,
        vec![
            JNull {
                reg: Reg(1),
                offset: 5,
            },
            Field {
                dst: n,
                obj: Reg(1),
                field: len,
            },
            Int { dst: z, ptr: zero },
            JSLte {
                a: n,
                b: z,
                offset: 2,
            },
        ],
    );
    for i in city_updates {
        let f = &mut c.functions[i];
        let dst = new_reg(f, void);
        insert_ops(
            f,
            0,
            vec![Call1 {
                dst,
                fun: reset,
                arg0: Reg(0),
            }],
        );
    }
    insert_at_target(
        &mut c.functions[update],
        64,
        vec![Call1 {
            dst: Reg(2),
            fun: post,
            arg0: Reg(0),
        }],
    );
    // Reset before the first read, including the level-zero path to _updatePopRatios.
    for (i, at, field) in [
        (initialize, 0, city_field),
        (update, 0, city_field),
        (switched, 1, mode_city),
    ] {
        let f = &mut c.functions[i];
        let arg0 = new_reg(f, city);
        let dst = new_reg(f, void);
        insert_ops(
            f,
            at,
            vec![
                GetThis { dst: arg0, field },
                Call1 {
                    dst,
                    fun: reset,
                    arg0,
                },
            ],
        );
    }
    // Both the counter path and op 40's ordinary-change jump must broadcast.
    insert_at_target(
        &mut c.functions[relation],
        51,
        vec![Call1 {
            dst: Reg(7),
            fun: broadcast,
            arg0: Reg(0),
        }],
    );
    let f = &mut c.functions[switched];
    let g = new_reg(f, game);
    let st = new_reg(f, state);
    let local = new_reg(f, fief);
    insert_ops(
        f,
        f.ops.len() - 1,
        vec![
            GetThis {
                dst: g,
                field: mode_game,
            },
            JNull { reg: g, offset: 5 },
            Field {
                dst: st,
                obj: g,
                field: game_state,
            },
            JNull { reg: st, offset: 3 },
            Call1 {
                dst: local,
                fun: get_fief,
                arg0: st,
            },
            JNull {
                reg: local,
                offset: 1,
            },
            Call1 {
                dst: Reg(1),
                fun: init,
                arg0: local,
            },
        ],
    );
    for (i, at, arg0) in plots {
        insert_at_target(
            &mut c.functions[i],
            at,
            vec![Call1 {
                dst: Reg(1),
                fun: objects,
                arg0,
            }],
        );
    }
    insert_ops(
        &mut c.functions[object],
        1,
        vec![JNull {
            reg: Reg(1),
            offset: 5,
        }],
    );
    Ok(())
}

// Reapply only the root with fresh ratios. Cross-holder reads cache results on
// the reader, so invalidate every built place before rebuilding any window.
fn post_update(c: &mut Bytecode, dbg: usize) -> Result<RefFun> {
    let fief = obj_type(c, FIEF)?;
    let city = obj_type(c, CITY)?;
    let district = obj_type(c, "st.player.fief.FiefDistrict")?;
    let slot = obj_type(c, SLOT)?;
    let base = obj_type(c, HOLDER)?;
    let game = obj_type(c, "Game")?;
    let ctrl = obj_type(c, "st.Controller")?;
    let win = obj_type(c, "ui.Window")?;
    let string = obj_type(c, "String")?;
    let unit = obj_type(c, "st.Unit")?;
    let place = obj_type(c, "ent.Place")?;
    let arr = obj_type(c, "hl.types.ArrayObj")?;
    let int = prim_type(c, "i32", |t| matches!(t, Type::I32))?;
    let void = prim_type(c, "void", |t| matches!(t, Type::Void))?;
    let dynamic = prim_type(c, "dyn", |t| matches!(t, Type::Dyn))?;
    let clear = method(c, base, "clearSelfEffectCache")?;
    let flag = *clear.regs.get(1).context("cache flag")?;
    let (holder, root) = field(c, fief, "effectsHolder")?;
    if !matches!(c.types[flag.0],Type::Ref(t) if matches!(c.types[t.0],Type::Bool))
        || !is_sub(c, root, base)
    {
        bail!("effect holder types")
    }
    let clear = checked(c, "clearSelfEffectCache", &[base, flag], void)?;
    let apply = checked(c, "updateEffects", &[base], void)?;
    let slots = checked(c, "get_slots", &[district], arr)?;
    let data = checked(c, "getData", &[fief, unit, place, flag], dynamic)?;
    let window = checked(c, "getWindow", &[ctrl, string, dynamic], dynamic)?;
    let mark = checked(c, "markForRebuild", &[win], void)?;
    let len = typed(c, arr, "length", int)?;
    let (array, raw) = field(c, arr, "array")?;
    if !matches!(c.types[raw.0], Type::Array) {
        bail!("array storage")
    }
    let mut r = Regs(vec![fief]);
    let mut a = Asm::new();
    let v = r.r(void);
    let z = r.r(int);
    let level = r.r(int);
    let h = r.r(root);
    let none = r.r(flag);
    let ct = r.r(city);
    let ds = r.r(arr);
    let ss = r.r(arr);
    let d = r.r(district);
    let s = r.r(slot);
    let p = r.r(place);
    let u = r.r(unit);
    let tmp = r.r(dynamic);
    let sub = r.r(base);
    let zero = int_const(c, 0);
    let null = |reg| JNull { reg, offset: 0 };
    a.op(Int { dst: z, ptr: zero });
    a.op(GetThis {
        dst: level,
        field: typed(c, fief, "level", int)?,
    });
    a.jmp(
        JEq {
            a: level,
            b: z,
            offset: 0,
        },
        "ui",
    );
    a.op(GetThis {
        dst: h,
        field: holder,
    });
    a.jmp(null(h), "ui");
    a.call(v, apply, &[h]);
    a.op(Null { dst: none });
    a.call(v, clear, &[h, none]);
    a.op(GetThis {
        dst: ct,
        field: typed(c, fief, "city", city)?,
    });
    a.jmp(null(ct), "ui");
    a.op(Field {
        dst: ds,
        obj: ct,
        field: typed(c, city, "districts", arr)?,
    });
    let mut each = |a: &mut Asm, list, item, head, done| {
        let i = r.r(int);
        let n = r.r(int);
        let buf = r.r(raw);
        a.jmp(null(list), done);
        a.op(Int { dst: i, ptr: zero });
        a.loop_head(head);
        a.op(Field {
            dst: n,
            obj: list,
            field: len,
        });
        a.jmp(
            JSGte {
                a: i,
                b: n,
                offset: 0,
            },
            done,
        );
        a.op(Field {
            dst: buf,
            obj: list,
            field: array,
        });
        a.op(GetArray {
            dst: tmp,
            array: buf,
            index: i,
        });
        a.op(Incr { dst: i });
        a.jmp(null(tmp), head);
        a.op(UnsafeCast {
            dst: item,
            src: tmp,
        });
    };
    each(&mut a, ds, d, "district", "ui");
    a.call(ss, slots, &[d]);
    each(&mut a, ss, s, "slot", "district");
    a.op(Field {
        dst: p,
        obj: s,
        field: typed(c, slot, "fiefPlace", place)?,
    });
    a.jmp(null(p), "slot");
    a.op(Null { dst: u });
    a.call(tmp, data, &[Reg(0), u, p, none]);
    a.jmp(null(tmp), "slot");
    a.op(DynGet {
        dst: tmp,
        obj: tmp,
        field: string_index(c, "effectsHolder")?,
    });
    a.jmp(null(tmp), "slot");
    a.op(SafeCast { dst: sub, src: tmp });
    a.jmp(null(sub), "slot");
    a.call(v, clear, &[sub, none]);
    a.jmp(JAlways { offset: 0 }, "slot");

    a.label("ui");
    let g = r.r(game);
    let controller = r.r(ctrl);
    let name = r.r(string);
    let filter = r.r(dynamic);
    let w = r.r(win);
    a.op(GetThis {
        dst: g,
        field: typed(c, fief, "game", game)?,
    });
    a.jmp(null(g), "ret");
    a.op(Field {
        dst: controller,
        obj: g,
        field: typed(c, game, "ctrl", ctrl)?,
    });
    a.jmp(null(controller), "ret");
    a.op(Null { dst: filter });
    for class in WINDOWS {
        obj_type(c, class)?;
        a.op(GetGlobal {
            dst: name,
            global: job_xp::str_global(c, string, class),
        });
        a.call(tmp, window, &[controller, name, filter]);
        a.jmp(null(tmp), class);
        a.op(SafeCast { dst: w, src: tmp });
        a.op(NullCheck { reg: w });
        a.call(v, mark, &[w]);
        a.label(class);
    }
    a.label("ret");
    a.op(Ret { ret: v });
    push_fn(c, vec![fief], void, r.0, a.finish(), dbg)
}

#[cfg(test)]
mod tests;
