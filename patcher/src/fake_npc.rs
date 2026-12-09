// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Co-op: a guest joining (or rejoining) while a confession scene runs no longer
// loads forever.
//
// Every confession NPC is a FakeNpc built by Controller.playConfessionSetup
// from a deep copy of `game.allNpcs.get("ConfessionSetup").inf`, so its `id`
// starts as "ConfessionSetup". Npc.confession__impl (closure fn@35765, Npc.hx:458)
// then runs `makeDialogFromConfessionData(conf); id = conf.confID`: the id
// becomes the confession's id ("ConfessionGoalCaptureAnimal", ...), which is
// no key of allNpcs, and the inf now holds the confession dialog built in
// memory. `inf` itself is never synced; the id and `dialogData.lastConf` are.
//
// Vanilla FakeNpc.initData (Npc.hx:1129) on a client:
//
//   inf = Json.parse(Json.stringify(game.allNpcs.get(id).inf));
//
// A guest present when the confession started got the FakeNpc while its id was
// still "ConfessionSetup" and ran confession__impl itself. A guest that gets it
// in a full sync (join, rejoin after a drop) sees the confession id. When it
// is no allNpcs key, `.get` is null, `Null access .inf` throws out of
// Game.start (Game.hx:807, before state.init), and the client is left with a
// half-built world. Some confession ids ARE allNpcs keys ("ConfessionHate":
// the harness saw the lookup hit): the copy is that prefab's inf, without the
// built dialog, and Dialog.showText throws `Dialog not found
// #ConfessionHate.Start` (the guest's confession scene stays broken).
//
// The fix, in FakeNpc.initData, client path only, after the vanilla lookup:
//
//   var conf = dialogData?.lastConf;   // synced, set by confession__impl
//   if (conf == null || conf.confID != id) conf = null;    // not renamed yet
//   else v = allNpcs.get("ConfessionSetup");               // + one log line
//   if (v == null) return;             // keep Element.initData's inf
//   inf = Json.parse(Json.stringify(v.inf));          // vanilla line
//   if (conf != null) makeDialogFromConfessionData(conf); // as confession__impl did
//
// i.e. a joining guest rebuilds a renamed confession NPC's inf exactly the
// way a guest present at the start has it, whatever allNpcs holds under the
// confession id. Any other NPC runs the vanilla line alone. Validated before
// editing; a mismatch skips the pass (logged).
//
// Both the vanilla line and the rebuild replace the inf Element.initData just
// normalized with a raw copy of an allNpcs prefab inf, which can have no
// `props` (Element.initData ends with `if (inf.props == null) inf.props = {}`;
// the copy undoes it). Any filter over all Elements that reads `inf.props`
// then throws on the guest: BeastTrack.init (`e.inf.props.elementType`, in
// GameState.initSystems from Game.start) gave `Null access .elementType` and an
// endless load for a guest joining a save with a confession running (issue #9).
// So after `SetThis inf`, the client path also runs Element.initData's line:
//
//   if (inf != null && inf.props == null) inf.props = {};

use super::*;
use crate::diag::static_fn;
use crate::job_xp::str_global;

const LOG_A: &str = "mp: fakenpc: confession NPC rebuilt from confession data: ";
const SETUP: &str = "ConfessionSetup";

struct Plan {
    fi: usize,
    /// The `NullCheck v` after `v = cast allNpcs.get(id)`.
    nc: usize,
    /// The final `Ret`, right after `SetThis inf`.
    ret: usize,
    /// The register `SetThis inf` stores (the parsed copy).
    inf: Reg,
    f_props: RefField,
    props_t: RefType,
    dynobj_t: RefType,
    map: Reg,
    got: Reg,
    v: Reg,
    get: RefFun,
    str_t: RefType,
    void_t: RefType,
    conf_t: RefType,
    proxy_t: RefType,
    f_dialog: RefField,
    f_last: RefField,
    f_id: RefField,
    f_conf_id: RefField,
    make: RefFun,
    println: RefFun,
    str_add: RefFun,
}

fn plan(code: &Bytecode) -> Result<Plan> {
    let str_t = obj_type(code, "String")?;
    let void_t = prim_type(code, "Void", |t| matches!(t, Type::Void))?;
    let elt_t = obj_type(code, "ent.p.Element")?;
    let npc_t = obj_type(code, "ent.p.Npc")?;
    let fake_t = obj_type(code, "ent.p.FakeNpc")?;
    let conf_t = obj_type(code, "st.player.ConfessionLogData")?;
    let (f_dialog, proxy_t) = field(code, elt_t, "dialogData")?;
    let f_last = typed(code, proxy_t, "lastConf", conf_t)?;
    let f_id = typed(code, elt_t, "id", str_t)?;
    let f_conf_id = typed(code, conf_t, "confID", str_t)?;
    let (f_inf, _) = field(code, elt_t, "inf")?;
    let make = method(code, npc_t, "makeDialogFromConfessionData")?;
    if fun_args(code, make) != [npc_t, conf_t] {
        bail!("makeDialogFromConfessionData: unexpected signature");
    }
    let make = make.findex;
    let println = static_fn(code, "$Sys", "println")?.findex;
    let str_add = static_fn(code, "$String", "__add__")?.findex;
    // The allNpcs key every confession FakeNpc starts from.
    existing_str(code, str_t, SETUP)?;

    let f = method(code, fake_t, "initData")?;
    if fun_args(code, f) != [fake_t] {
        bail!("FakeNpc.initData: unexpected signature");
    }
    // v = cast allNpcs.get(this.id); NullCheck v; x = v.inf
    let hits: Vec<usize> = (1..f.ops.len().saturating_sub(3))
        .filter(|&i| {
            matches!(
                (&f.ops[i], &f.ops[i + 1], &f.ops[i + 2], &f.ops[i + 3]),
                (
                    Opcode::Call2 { dst, .. },
                    Opcode::ToVirtual { dst: v, src },
                    Opcode::NullCheck { reg },
                    Opcode::Field { obj, .. },
                ) if src == dst && reg == v && obj == v
            )
        })
        .collect();
    let [i] = hits[..] else {
        bail!("FakeNpc.initData: {} allNpcs lookups, want 1", hits.len());
    };
    let Opcode::Call2 {
        dst: got,
        fun: get,
        arg0: map,
        arg1: key,
    } = f.ops[i]
    else {
        unreachable!()
    };
    let Opcode::ToVirtual { dst: v, .. } = f.ops[i + 1] else {
        unreachable!()
    };
    if !matches!(f.ops[i - 1], Opcode::GetThis { dst, field } if dst == key && field == f_id) {
        bail!("FakeNpc.initData: the lookup key is not this.id");
    }
    let n = f.ops.len();
    if !matches!(f.ops[n - 2], Opcode::SetThis { field, .. } if field == f_inf)
        || !matches!(f.ops[n - 1], Opcode::Ret { .. })
        || (0..n).any(|j| jump_targets(f, j).contains(&(i + 2)))
        || (0..n).any(|j| matches!(f.ops[j], Opcode::Switch { .. } | Opcode::Trap { .. }))
    {
        bail!("FakeNpc.initData: unexpected shape");
    }
    let Opcode::SetThis { src: inf, .. } = f.ops[n - 2] else {
        unreachable!()
    };
    let (f_props, props_t) = field_of_virtual(code, f.regs[inf.0 as usize], "props")?;
    let dynobj_t = prim_type(code, "dynobj", |t| matches!(t, Type::DynObj))?;
    Ok(Plan {
        fi: fun_index(code, f.findex)?,
        nc: i + 2,
        ret: n - 1,
        inf,
        f_props,
        props_t,
        dynobj_t,
        map,
        got,
        v,
        get,
        str_t,
        void_t,
        conf_t,
        proxy_t,
        f_dialog,
        f_last,
        f_id,
        f_conf_id,
        make,
        println,
        str_add,
    })
}

/// Ops of the confession check inserted before the NullCheck.
const MISS_LEN: usize = 17;
/// Ops inserted after `SetThis inf` (props default, confession dialog).
const TAIL_LEN: usize = 8;

fn apply(code: &mut Bytecode, p: &Plan) {
    let setup = str_global(code, p.str_t, SETUP);
    let log_a = str_global(code, p.str_t, LOG_A);
    let f = &mut code.functions[p.fi];
    let conf = new_reg(f, p.conf_t);
    let last = new_reg(f, p.conf_t);
    let cid = new_reg(f, p.str_t);
    let dd = new_reg(f, p.proxy_t);
    let key = new_reg(f, p.str_t);
    let msg = new_reg(f, p.str_t);
    let v0 = new_reg(f, p.void_t);
    let props = new_reg(f, p.props_t);
    let obj = new_reg(f, p.dynobj_t);

    // After `SetThis inf`: Element.initData's props default, then the
    // confession dialog when this was a miss.
    let tail = vec![
        Opcode::JNull {
            reg: p.inf,
            offset: 5,
        },
        Opcode::Field {
            dst: props,
            obj: p.inf,
            field: p.f_props,
        },
        Opcode::JNotNull {
            reg: props,
            offset: 3,
        },
        Opcode::New { dst: obj },
        Opcode::ToVirtual {
            dst: props,
            src: obj,
        },
        Opcode::SetField {
            obj: p.inf,
            field: p.f_props,
            src: props,
        },
        Opcode::JNull {
            reg: conf,
            offset: 1,
        },
        Opcode::Call2 {
            dst: v0,
            fun: p.make,
            arg0: Reg(0),
            arg1: conf,
        },
    ];
    assert_eq!(tail.len(), TAIL_LEN);
    insert_ops(f, p.ret, tail);
    // The Ret is now at p.ret + TAIL_LEN + MISS_LEN; op k of the block is at p.nc + k.
    let to_ret = |k: usize| (p.ret + TAIL_LEN + MISS_LEN - (p.nc + k) - 1) as i32;
    // Ops 2, 4, 7 jump to the `v` check at op 15.
    let ops = vec![
        Opcode::Null { dst: conf },
        Opcode::GetThis {
            dst: dd,
            field: p.f_dialog,
        },
        Opcode::JNull {
            reg: dd,
            offset: 12,
        },
        Opcode::Field {
            dst: last,
            obj: dd,
            field: p.f_last,
        },
        Opcode::JNull {
            reg: last,
            offset: 10,
        },
        Opcode::Field {
            dst: cid,
            obj: last,
            field: p.f_conf_id,
        },
        Opcode::GetThis {
            dst: key,
            field: p.f_id,
        },
        Opcode::JNotEq {
            a: cid,
            b: key,
            offset: 7,
        },
        Opcode::Mov {
            dst: conf,
            src: last,
        },
        Opcode::GetGlobal {
            dst: msg,
            global: log_a,
        },
        Opcode::Call2 {
            dst: msg,
            fun: p.str_add,
            arg0: msg,
            arg1: key,
        },
        Opcode::Call1 {
            dst: v0,
            fun: p.println,
            arg0: msg,
        },
        Opcode::GetGlobal {
            dst: key,
            global: setup,
        },
        Opcode::Call2 {
            dst: p.got,
            fun: p.get,
            arg0: p.map,
            arg1: key,
        },
        Opcode::ToVirtual {
            dst: p.v,
            src: p.got,
        },
        Opcode::JNotNull {
            reg: p.v,
            offset: 1,
        },
        Opcode::JAlways { offset: to_ret(16) },
    ];
    assert_eq!(ops.len(), MISS_LEN);
    insert_ops(f, p.nc, ops);
    eprintln!(
        "patched fake npc fn@{} op {}: a joining guest rebuilds a running confession NPC instead of a null access; a copied inf gets Element.initData's props default",
        f.findex.0, p.nc
    );
}

/// Lets a co-op guest join during a confession scene, or leaves `code`
/// untouched and logs why.
pub(crate) fn patch_fake_npc(code: &mut Bytecode) {
    match plan(code) {
        Ok(p) => apply(code, &p),
        Err(e) => crate::skipped(format!("fake npc skipped: {e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    /// Only FakeNpc.initData changes: the two blocks, every vanilla op kept,
    /// the early returns still skip both; a second pass is a no-op.
    #[test]
    fn patches_installed_game() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let p = plan(&orig).expect("plan");
        let mut code = read(&image);
        patch_fake_npc(&mut code);
        let patched = write(&code);
        let back = read(&patched);
        assert_eq!(back.functions.len(), orig.functions.len());
        for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            assert_eq!(same(a, b), i != p.fi, "fn #{i}");
        }
        let (a, b) = (&orig.functions[p.fi], &back.functions[p.fi]);
        assert_eq!(b.ops.len(), a.ops.len() + MISS_LEN + TAIL_LEN);
        let map = |t: usize| {
            t + if t >= p.nc { MISS_LEN } else { 0 } + if t >= p.ret { TAIL_LEN } else { 0 }
        };
        for i in 0..a.ops.len() {
            let want: Vec<usize> = jump_targets(a, i).into_iter().map(map).collect();
            assert_eq!(jump_targets(b, map(i)), want, "op {i}");
            if want.is_empty() {
                assert_eq!(format!("{:?}", b.ops[map(i)]), format!("{:?}", a.ops[i]));
            }
        }
        let ret = map(p.ret);
        for k in [2, 4, 7] {
            assert_eq!(jump_targets(b, p.nc + k), [p.nc + 15], "check op {k}");
        }
        assert_eq!(jump_targets(b, p.nc + 15), [p.nc + MISS_LEN]);
        assert_eq!(jump_targets(b, p.nc + 16), [ret]);
        assert_eq!(jump_targets(b, ret - 2), [ret]);
        // The props default: a null inf or a present props skip to the dialog step.
        let tail = ret - TAIL_LEN;
        assert!(matches!(b.ops[tail - 1], Opcode::SetThis { .. }));
        assert_eq!(jump_targets(b, tail), [ret - 2]);
        assert_eq!(jump_targets(b, tail + 2), [ret - 2]);
        check_types(&back, b, p.nc..p.nc + MISS_LEN);
        check_types(&back, b, tail..ret);
        check_flow(b);

        let mut again = read(&patched);
        assert!(plan(&again).is_err());
        patch_fake_npc(&mut again);
        assert!(write(&again) == patched);
    }

    /// Runs the patched initData on a client: a known id copies its own entry;
    /// a confession id rebuilds from ConfessionSetup and the synced lastConf;
    /// no lastConf, or no ConfessionSetup entry, keeps the inf and never throws.
    #[test]
    fn client_rebuilds_confession_npc() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let p = plan(&orig).expect("plan");
        let mut code = read(&image);
        patch_fake_npc(&mut code);
        let fun = code.functions[p.fi].findex;
        let f0 = &orig.functions[p.fi];
        // Vanilla prologue: the super call, game, isAuth; JsonParser New.
        let super_init = match f0.ops[0] {
            Opcode::Call1 { fun, .. } => fun,
            ref o => panic!("{o:?}"),
        };
        let fld = |op: usize| match f0.ops[op] {
            Opcode::GetThis { field, .. } | Opcode::Field { field, .. } => field,
            ref o => panic!("op {op}: {o:?}"),
        };
        let (f_game, f_auth, f_all) = (fld(1), fld(5), fld(10));
        let (f_inf, _) = field(&code, obj_type(&code, "ent.p.Element").unwrap(), "inf").unwrap();
        let v_inf = match f0.ops[p.nc + 1] {
            Opcode::Field { field, .. } => field,
            ref o => panic!("{o:?}"),
        };
        let (get, make) = (p.get, p.make);
        let print_fn = match f0.ops[p.nc + 4] {
            Opcode::Call3 { fun, .. } => fun,
            ref o => panic!("{o:?}"),
        };
        let parser_ctor = match f0.ops[p.nc + 5] {
            Opcode::Call2 { fun, .. } => fun,
            ref o => panic!("{o:?}"),
        };
        let parse = match f0.ops[p.nc + 6] {
            Opcode::Call1 { fun, .. } => fun,
            ref o => panic!("{o:?}"),
        };
        let (println, str_add) = (p.println, p.str_add);
        let f_props = p.f_props;

        struct Case {
            id: &'static str,
            /// dialogData.lastConf's confID; None: no lastConf.
            last: Option<&'static str>,
            setup: bool,
            /// The allNpcs prefab infs carry `props`.
            props: bool,
            want_inf: &'static str,
            made: bool,
        }
        let cases = [
            Case {
                id: "Npc1",
                last: None,
                setup: true,
                props: true,
                want_inf: "copy:Npc1",
                made: false,
            },
            // issue #9: a prefab inf without props must not leave a props-less copy
            Case {
                id: "Npc1",
                last: None,
                setup: true,
                props: false,
                want_inf: "copy:Npc1",
                made: false,
            },
            Case {
                id: "ConfX",
                last: Some("ConfX"),
                setup: true,
                props: true,
                want_inf: "copy:ConfessionSetup",
                made: true,
            },
            Case {
                id: "ConfX",
                last: Some("ConfX"),
                setup: true,
                props: false,
                want_inf: "copy:ConfessionSetup",
                made: true,
            },
            // ConfessionHate: the confession id is also an allNpcs key
            Case {
                id: "Npc1",
                last: Some("Npc1"),
                setup: true,
                props: true,
                want_inf: "copy:ConfessionSetup",
                made: true,
            },
            // not renamed yet (a lastConf of another id): the vanilla copy, no dialog
            Case {
                id: "Npc1",
                last: Some("ConfX"),
                setup: true,
                props: true,
                want_inf: "copy:Npc1",
                made: false,
            },
            Case {
                id: SETUP,
                last: Some("ConfX"),
                setup: true,
                props: true,
                want_inf: "copy:ConfessionSetup",
                made: false,
            },
            Case {
                id: "ConfX",
                last: None,
                setup: true,
                props: true,
                want_inf: "placeholder",
                made: false,
            },
            Case {
                id: "ConfX",
                last: Some("ConfX"),
                setup: false,
                props: true,
                want_inf: "placeholder",
                made: false,
            },
        ];
        for c in cases {
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                move |core, f, args| {
                    if f == super_init {
                        return Some(V::Null);
                    }
                    if f == get {
                        let V::S(k) = &args[1] else {
                            panic!("key {:?}", args[1])
                        };
                        return Some(core.map("all", k));
                    }
                    if f == print_fn {
                        // Json.stringify(inf): the inf's tag, "+p" when it has props
                        let V::S(t) = core.key_get(&args[0], "tag") else {
                            panic!()
                        };
                        let p = core.get(&args[0], f_props) != V::Null;
                        return Some(V::S(if p { format!("{t}+p") } else { t }));
                    }
                    if f == parser_ctor {
                        core.key_set(&args[0], "src".into(), args[1].clone());
                        return Some(V::Null);
                    }
                    if f == parse {
                        let V::S(t) = core.key_get(&args[0], "src") else {
                            panic!()
                        };
                        let (t, p) = match t.strip_suffix("+p") {
                            Some(t) => (t.to_string(), true),
                            None => (t, false),
                        };
                        let props = if p { core.obj(&[]) } else { V::Null };
                        let copy = core.obj(&[(f_props, props)]);
                        core.key_set(&copy, "tag".into(), V::S(format!("copy:{t}")));
                        return Some(copy);
                    }
                    if f == make {
                        core.log.push(("make", args.to_vec()));
                        return Some(V::Null);
                    }
                    if f == str_add {
                        let s = |v: &V| match v {
                            V::S(x) => x.clone(),
                            o => format!("{o:?}"),
                        };
                        return Some(V::S(s(&args[0]) + &s(&args[1])));
                    }
                    if f == println {
                        core.log.push(("println", args.to_vec()));
                        return Some(V::Null);
                    }
                    None
                },
                |_, _, _| V::Null,
            );
            for (k, present) in [("Npc1", true), (SETUP, c.setup)] {
                if present {
                    let props = if c.props { sim.c.obj(&[]) } else { V::Null };
                    let inf = sim.c.obj(&[(f_props, props)]);
                    sim.c.key_set(&inf, "tag".into(), V::S(k.to_string()));
                    let e = sim.c.obj(&[(v_inf, inf)]);
                    sim.c.put("all", k, e);
                }
            }
            let all = sim.c.obj(&[]);
            let game = sim.c.obj(&[(f_auth, V::B(false)), (f_all, all)]);
            let conf = match c.last {
                Some(cid) => sim.c.obj(&[(p.f_conf_id, V::S(cid.into()))]),
                None => V::Null,
            };
            let dd = sim.c.obj(&[(p.f_last, conf.clone())]);
            // Element.initData's inf: always has props.
            let pp = sim.c.obj(&[]);
            let placeholder = sim.c.obj(&[(f_props, pp)]);
            sim.c
                .key_set(&placeholder, "tag".into(), V::S("placeholder".into()));
            let this = sim.c.obj(&[
                (f_game, game),
                (p.f_id, V::S(c.id.into())),
                (p.f_dialog, dd),
                (f_inf, placeholder),
            ]);
            sim.run(fun, vec![this.clone()]);
            let inf = sim.c.get(&this, f_inf);
            assert_eq!(
                sim.c.key_get(&inf, "tag"),
                V::S(c.want_inf.into()),
                "{}",
                c.id
            );
            assert_ne!(sim.c.get(&inf, f_props), V::Null, "{} props", c.id);
            let made = sim.c.take("make");
            if c.made {
                assert_eq!(made, [vec![this.clone(), conf.clone()]]);
            } else {
                assert!(made.is_empty());
            }
            let logs = sim.c.take("println");
            assert_eq!(logs.len(), usize::from(c.last == Some(c.id)), "{}", c.id);
        }
    }
}
