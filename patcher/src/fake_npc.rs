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
//
// Part B (issue #16): a co-op client no longer crashes with
// `No valid dialogs for confession <id> and unit <name>` during camp
// confessions.
//
// `st.Unit._personality` is NOT an hxbit `@:s` synced field: on a client it can
// be `null` (units whose `initData` ran while `!isPlayer()`, e.g. recruited
// mercenaries) or randomly different from the host's value. When the host sends
// `Npc.confession(conf)`, `Npc.makeDialogFromConfessionData(conf)` calls
// `Confession.getData(inf, unit, conf)`, which matches `unit._personality`
// against `conf.choices` / `inf.data` and then falls back to `PersDefault` with
// a non-empty `introDialog`. Confessions like `ConfessionHasBeenHurt`,
// `ConfessionLevelUp` and `ConfessionThirtyPercentKill` have an empty
// `PersDefault` introDialog, so `getData` returns `null` on the client and
// throws at `Npc.hx:517`, aborting `Npc.~confession__impl.0` before focus /
// animation / dialog setup and leaving the client stuck on a black screen with
// ESC blocked.
//
// Fix, in `Npc.makeDialogFromConfessionData(conf)` only (so `Confession`
// eligibility filters calling `getData(..., null)` are untouched):
//   1. Right before `Confession.getData(inf, unit, conf)`: `confSyncPers(unit, conf)`:
//      if `unit != null && !unit.isWerewolf && unit._personality == null && conf != null`,
//      recover `unit._personality` from the first speaker choice in `conf.choices`
//      (`suggestedBy == null && fromPersonality != null && fromPersonality != "PersDefault"`).
//      Vanilla `getData` then resolves the exact host personality dialog, and the
//      choice builder's `suggestedBy` badge matches the host too.
//   2. Right after `Confession.getData(inf, unit, conf)`: if it STILL returned
//      `null` (e.g. mismatched random client personality or all choices
//      suggested / PersDefault), call `confFallback(inf, unit, conf)`:
//      try `resolveData(inf, ch)` for speaker choices (`suggestedBy == null`)
//      with non-empty `introDialog` (syncing `unit._personality`), then any
//      choice with non-empty `introDialog`, then the first `inf.data` entry
//      with non-empty `introDialog`, then `inf.data[0]`. Logs one line.

use super::*;
use crate::asm::{push_fn, Asm, Regs};
use crate::diag::static_fn;
use crate::job_xp::str_global;

const LOG_A: &str = "mp: fakenpc: confession NPC rebuilt from confession data: ";
const LOG_B: &str = "mp: fakenpc: confession dialog fallback: ";
const SETUP: &str = "ConfessionSetup";
const PERS_DEFAULT: &str = "PersDefault";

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

/// Part B plan: `Npc.makeDialogFromConfessionData` personality recovery and
/// non-null dialog fallback (issue #16).
struct DialogPlan {
    make_fi: usize,
    /// Op index of `Call3 data = Confession.getData(inf, unit, conf)`.
    call_at: usize,
    inf_reg: Reg,
    unit_reg: Reg,
    data_reg: Reg,
    inf_t: RefType,
    unit_t: RefType,
    conf_t: RefType,
    data_t: RefType,
    choice_t: RefType,
    arr_t: RefType,
    arr_raw_t: RefType,
    str_t: RefType,
    bool_t: RefType,
    i32_t: RefType,
    dyn_t: RefType,
    void_t: RefType,
    unit_pers: RefField,
    unit_were: RefField,
    unit_game: (RefField, RefType),
    game_auth: RefField,
    set_pers: RefFun,
    conf_choices: RefField,
    conf_id: RefField,
    ch_from_pers: RefField,
    ch_suggested: RefField,
    inf_data: RefField,
    data_intro: RefField,
    arr_len: RefField,
    arr_raw: RefField,
    resolve_data: RefFun,
    pers_default: RefGlobal,
    println: RefFun,
    str_add: RefFun,
    dbg_file: usize,
}

fn plan_dialog(code: &Bytecode) -> Result<DialogPlan> {
    let str_t = obj_type(code, "String")?;
    if existing_str(code, str_t, LOG_B).is_ok() {
        bail!("already applied");
    }
    let bool_t = prim_type(code, "Bool", |t| matches!(t, Type::Bool))?;
    let i32_t = prim_type(code, "I32", |t| matches!(t, Type::I32))?;
    let dyn_t = prim_type(code, "Dyn", |t| matches!(t, Type::Dyn))?;
    let void_t = prim_type(code, "Void", |t| matches!(t, Type::Void))?;
    let arr_t = obj_type(code, "hl.types.ArrayObj")?;
    let game_t = obj_type(code, "Game")?;
    let npc_t = obj_type(code, "ent.p.Npc")?;
    let unit_t = obj_type(code, "st.Unit")?;
    let conf_t = obj_type(code, "st.player.ConfessionLogData")?;
    let make = method(code, npc_t, "makeDialogFromConfessionData")?;
    if fun_args(code, make) != [npc_t, conf_t] {
        bail!("makeDialogFromConfessionData: unexpected signature");
    }
    let get_data = static_fn(code, "st.player.$Confession", "getData")?.findex;
    let resolve_data = static_fn(code, "st.player.$Confession", "resolveData")?.findex;

    let hits: Vec<(usize, Reg, Reg, Reg)> = (0..make.ops.len().saturating_sub(1))
        .filter_map(|i| match (&make.ops[i], &make.ops[i + 1]) {
            (
                Opcode::Call3 {
                    dst,
                    fun,
                    arg0,
                    arg1,
                    arg2: Reg(1),
                },
                Opcode::JNotNull { reg, .. },
            ) if *fun == get_data && reg == dst => Some((i, *arg0, *arg1, *dst)),
            _ => None,
        })
        .collect();
    let [(call_at, inf_reg, unit_reg, data_reg)] = hits[..] else {
        bail!(
            "makeDialogFromConfessionData: expected one Confession.getData call + JNotNull, found {}",
            hits.len()
        );
    };
    if (0..make.ops.len()).any(|j| {
        let t = jump_targets(make, j);
        t.contains(&call_at) || t.contains(&(call_at + 1))
    }) {
        bail!("makeDialogFromConfessionData: a jump targets the getData call / JNotNull");
    }
    let inf_t = make.regs[inf_reg.0 as usize];
    let data_t = make.regs[data_reg.0 as usize];
    if make.regs[unit_reg.0 as usize] != unit_t {
        bail!("makeDialogFromConfessionData: unit argument is not st.Unit");
    }
    let (res_args, res_ret) = sig(code, resolve_data)?;
    if res_args.len() != 2 || res_args[0] != inf_t || res_ret != data_t {
        bail!("Confession.resolveData: unexpected signature");
    }
    let choice_t = res_args[1];
    let unit_pers = typed(code, unit_t, "_personality", str_t)?;
    let unit_were = typed(code, unit_t, "isWerewolf", bool_t)?;
    let unit_game = (typed(code, unit_t, "game", game_t)?, game_t);
    let game_auth = typed(code, game_t, "isAuth", bool_t)?;
    let set_pers = method(code, unit_t, "set_personality")?.findex;
    if sig(code, set_pers)? != (vec![unit_t, str_t], str_t) {
        bail!("st.Unit.set_personality: unexpected signature");
    }
    let conf_choices = typed(code, conf_t, "choices", arr_t)?;
    let conf_id = typed(code, conf_t, "confID", str_t)?;
    let (ch_from_pers, fpt) = field_of_virtual(code, choice_t, "fromPersonality")?;
    if fpt != str_t {
        bail!("choice.fromPersonality is not String");
    }
    let (ch_suggested, sgt) = field_of_virtual(code, choice_t, "suggestedBy")?;
    if sgt != unit_t {
        bail!("choice.suggestedBy is not st.Unit");
    }
    let (inf_data, idt) = field_of_virtual(code, inf_t, "data")?;
    if idt != arr_t {
        bail!("confession inf.data is not ArrayObj");
    }
    let (data_intro, dit) = field_of_virtual(code, data_t, "introDialog")?;
    if dit != arr_t {
        bail!("confession data.introDialog is not ArrayObj");
    }
    let arr_len = typed(code, arr_t, "length", i32_t)?;
    let (arr_raw, arr_raw_t) = field(code, arr_t, "array")?;
    let pers_default = existing_str(code, str_t, PERS_DEFAULT)?;
    let println = static_fn(code, "$Sys", "println")?.findex;
    let str_add = static_fn(code, "$String", "__add__")?.findex;
    let dbg_file = make.debug_info.as_ref().map_or(0, |d| d[0].0);

    Ok(DialogPlan {
        make_fi: fun_index(code, make.findex)?,
        call_at,
        inf_reg,
        unit_reg,
        data_reg,
        inf_t,
        unit_t,
        conf_t,
        data_t,
        choice_t,
        arr_t,
        arr_raw_t,
        str_t,
        bool_t,
        i32_t,
        dyn_t,
        void_t,
        unit_pers,
        unit_were,
        unit_game,
        game_auth,
        set_pers,
        conf_choices,
        conf_id,
        ch_from_pers,
        ch_suggested,
        inf_data,
        data_intro,
        arr_len,
        arr_raw,
        resolve_data,
        pers_default,
        println,
        str_add,
        dbg_file,
    })
}

/// `confSyncPers(unit, conf)`: on a client only (`unit.game != null && !game.isAuth`),
/// if `unit._personality == null` and `!unit.isWerewolf`, recover it via
/// `unit.set_personality` from the first speaker choice in `conf.choices`
/// (`suggestedBy == null && fromPersonality != "PersDefault"`).
fn add_sync_pers(code: &mut Bytecode, p: &DialogPlan) -> Result<RefFun> {
    let i0 = int_const(code, 0);
    let mut r = Regs(vec![p.unit_t, p.conf_t]);
    let (unit, conf) = (Reg(0), Reg(1));
    let (game, b, pers, def, choices, i, len, raw, e, ch, sug, v) = (
        r.r(p.unit_game.1),
        r.r(p.bool_t),
        r.r(p.str_t),
        r.r(p.str_t),
        r.r(p.arr_t),
        r.r(p.i32_t),
        r.r(p.i32_t),
        r.r(p.arr_raw_t),
        r.r(p.dyn_t),
        r.r(p.choice_t),
        r.r(p.unit_t),
        r.r(p.void_t),
    );
    let mut a = Asm::new();
    a.jmp(Opcode::JNull { reg: unit, offset: 0 }, "end");
    a.jmp(Opcode::JNull { reg: conf, offset: 0 }, "end");
    a.op(Opcode::Field {
        dst: game,
        obj: unit,
        field: p.unit_game.0,
    });
    a.jmp(Opcode::JNull { reg: game, offset: 0 }, "end");
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.game_auth,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: b,
        obj: unit,
        field: p.unit_were,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: pers,
        obj: unit,
        field: p.unit_pers,
    });
    a.jmp(
        Opcode::JNotNull {
            reg: pers,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: choices,
        obj: conf,
        field: p.conf_choices,
    });
    a.jmp(
        Opcode::JNull {
            reg: choices,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::GetGlobal {
        dst: def,
        global: p.pers_default,
    });
    a.op(Opcode::Int { dst: i, ptr: i0 });
    a.op(Opcode::Field {
        dst: len,
        obj: choices,
        field: p.arr_len,
    });
    a.label("loop");
    a.op(Opcode::Label);
    a.jmp(
        Opcode::JSGte {
            a: i,
            b: len,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: choices,
        field: p.arr_raw,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: i,
    });
    a.op(Opcode::Incr { dst: i });
    a.op(Opcode::ToVirtual { dst: ch, src: e });
    a.jmp(Opcode::JNull { reg: ch, offset: 0 }, "loop");
    a.op(Opcode::Field {
        dst: sug,
        obj: ch,
        field: p.ch_suggested,
    });
    a.jmp(
        Opcode::JNotNull {
            reg: sug,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::Field {
        dst: pers,
        obj: ch,
        field: p.ch_from_pers,
    });
    a.jmp(
        Opcode::JNull {
            reg: pers,
            offset: 0,
        },
        "loop",
    );
    a.jmp(
        Opcode::JEq {
            a: pers,
            b: def,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::Call2 {
        dst: pers,
        fun: p.set_pers,
        arg0: unit,
        arg1: pers,
    });
    a.label("end");
    a.op(Opcode::Ret { ret: v });
    push_fn(
        code,
        vec![p.unit_t, p.conf_t],
        p.void_t,
        r.0,
        a.finish(),
        p.dbg_file,
    )
}

/// `confFallback(inf, unit, conf) -> data`: called ONLY when `Confession.getData`
/// returned `null` in `Npc.makeDialogFromConfessionData`. Resolves from
/// `conf.choices` (speaker choices with non-empty `introDialog` first, syncing
/// `unit._personality`, then any choice with non-empty `introDialog`), then
/// falls back to the first `inf.data` entry with non-empty `introDialog`, then
/// `inf.data[0]`.
fn add_fallback(code: &mut Bytecode, p: &DialogPlan) -> Result<RefFun> {
    let i0 = int_const(code, 0);
    let log_b = str_global(code, p.str_t, LOG_B);
    let mut r = Regs(vec![p.inf_t, p.unit_t, p.conf_t]);
    let (inf, unit, conf) = (Reg(0), Reg(1), Reg(2));
    let (game, arr, i, len, zero, raw, e, ch, sug, d, intro, ilen, pers, b, msg, cid, v) = (
        r.r(p.unit_game.1),
        r.r(p.arr_t),
        r.r(p.i32_t),
        r.r(p.i32_t),
        r.r(p.i32_t),
        r.r(p.arr_raw_t),
        r.r(p.dyn_t),
        r.r(p.choice_t),
        r.r(p.unit_t),
        r.r(p.data_t),
        r.r(p.arr_t),
        r.r(p.i32_t),
        r.r(p.str_t),
        r.r(p.bool_t),
        r.r(p.str_t),
        r.r(p.str_t),
        r.r(p.void_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::Null { dst: d });
    a.op(Opcode::Int { dst: zero, ptr: i0 });
    a.jmp(Opcode::JNull { reg: inf, offset: 0 }, "done");

    // Pass 1 & 2: resolve from conf.choices (pass 1: suggestedBy == null; pass 2: any).
    a.jmp(Opcode::JNull { reg: conf, offset: 0 }, "pass3");
    a.op(Opcode::Field {
        dst: arr,
        obj: conf,
        field: p.conf_choices,
    });
    a.jmp(
        Opcode::JNull {
            reg: arr,
            offset: 0,
        },
        "pass3",
    );

    // Pass 1: suggestedBy == null with non-empty introDialog.
    a.op(Opcode::Int { dst: i, ptr: i0 });
    a.op(Opcode::Field {
        dst: len,
        obj: arr,
        field: p.arr_len,
    });
    a.label("p1");
    a.op(Opcode::Label);
    a.jmp(
        Opcode::JSGte {
            a: i,
            b: len,
            offset: 0,
        },
        "pass2",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: arr,
        field: p.arr_raw,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: i,
    });
    a.op(Opcode::Incr { dst: i });
    a.op(Opcode::ToVirtual { dst: ch, src: e });
    a.jmp(Opcode::JNull { reg: ch, offset: 0 }, "p1");
    a.op(Opcode::Field {
        dst: sug,
        obj: ch,
        field: p.ch_suggested,
    });
    a.jmp(
        Opcode::JNotNull {
            reg: sug,
            offset: 0,
        },
        "p1",
    );
    a.op(Opcode::Call2 {
        dst: d,
        fun: p.resolve_data,
        arg0: inf,
        arg1: ch,
    });
    a.jmp(Opcode::JNull { reg: d, offset: 0 }, "p1");
    a.op(Opcode::Field {
        dst: intro,
        obj: d,
        field: p.data_intro,
    });
    a.jmp(
        Opcode::JNull {
            reg: intro,
            offset: 0,
        },
        "p1",
    );
    a.op(Opcode::Field {
        dst: ilen,
        obj: intro,
        field: p.arr_len,
    });
    a.jmp(
        Opcode::JSGte {
            a: zero,
            b: ilen,
            offset: 0,
        },
        "p1",
    );
    // Sync unit.set_personality on a client only (never overwrite host state,
    // and respect set_personality's PersLycan guard).
    a.jmp(Opcode::JNull { reg: unit, offset: 0 }, "found");
    a.op(Opcode::Field {
        dst: game,
        obj: unit,
        field: p.unit_game.0,
    });
    a.jmp(Opcode::JNull { reg: game, offset: 0 }, "found");
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.game_auth,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "found",
    );
    a.op(Opcode::Field {
        dst: b,
        obj: unit,
        field: p.unit_were,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "found",
    );
    a.op(Opcode::Field {
        dst: pers,
        obj: ch,
        field: p.ch_from_pers,
    });
    a.jmp(
        Opcode::JNull {
            reg: pers,
            offset: 0,
        },
        "found",
    );
    a.op(Opcode::Call2 {
        dst: pers,
        fun: p.set_pers,
        arg0: unit,
        arg1: pers,
    });
    a.jmp(Opcode::JAlways { offset: 0 }, "found");

    // Pass 2: any choice in conf.choices with non-empty introDialog.
    a.label("pass2");
    a.op(Opcode::Int { dst: i, ptr: i0 });
    a.label("p2");
    a.op(Opcode::Label);
    a.jmp(
        Opcode::JSGte {
            a: i,
            b: len,
            offset: 0,
        },
        "pass3",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: arr,
        field: p.arr_raw,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: i,
    });
    a.op(Opcode::Incr { dst: i });
    a.op(Opcode::ToVirtual { dst: ch, src: e });
    a.jmp(Opcode::JNull { reg: ch, offset: 0 }, "p2");
    a.op(Opcode::Call2 {
        dst: d,
        fun: p.resolve_data,
        arg0: inf,
        arg1: ch,
    });
    a.jmp(Opcode::JNull { reg: d, offset: 0 }, "p2");
    a.op(Opcode::Field {
        dst: intro,
        obj: d,
        field: p.data_intro,
    });
    a.jmp(
        Opcode::JNull {
            reg: intro,
            offset: 0,
        },
        "p2",
    );
    a.op(Opcode::Field {
        dst: ilen,
        obj: intro,
        field: p.arr_len,
    });
    a.jmp(
        Opcode::JSGte {
            a: zero,
            b: ilen,
            offset: 0,
        },
        "p2",
    );
    a.jmp(Opcode::JAlways { offset: 0 }, "found");

    // Pass 3: first inf.data entry with non-empty introDialog.
    a.label("pass3");
    a.op(Opcode::Null { dst: d });
    a.op(Opcode::Field {
        dst: arr,
        obj: inf,
        field: p.inf_data,
    });
    a.jmp(
        Opcode::JNull {
            reg: arr,
            offset: 0,
        },
        "done",
    );
    a.op(Opcode::Field {
        dst: len,
        obj: arr,
        field: p.arr_len,
    });
    a.op(Opcode::Int { dst: i, ptr: i0 });
    a.label("p3");
    a.op(Opcode::Label);
    a.jmp(
        Opcode::JSGte {
            a: i,
            b: len,
            offset: 0,
        },
        "pass4",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: arr,
        field: p.arr_raw,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: i,
    });
    a.op(Opcode::Incr { dst: i });
    a.op(Opcode::ToVirtual { dst: d, src: e });
    a.jmp(Opcode::JNull { reg: d, offset: 0 }, "p3");
    a.op(Opcode::Field {
        dst: intro,
        obj: d,
        field: p.data_intro,
    });
    a.jmp(
        Opcode::JNull {
            reg: intro,
            offset: 0,
        },
        "p3",
    );
    a.op(Opcode::Field {
        dst: ilen,
        obj: intro,
        field: p.arr_len,
    });
    a.jmp(
        Opcode::JSGte {
            a: zero,
            b: ilen,
            offset: 0,
        },
        "p3",
    );
    a.jmp(Opcode::JAlways { offset: 0 }, "found");

    // Pass 4: inf.data[0] if any.
    a.label("pass4");
    a.op(Opcode::Null { dst: d });
    a.jmp(
        Opcode::JSGte {
            a: zero,
            b: len,
            offset: 0,
        },
        "done",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: arr,
        field: p.arr_raw,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: zero,
    });
    a.op(Opcode::ToVirtual { dst: d, src: e });
    a.jmp(Opcode::JNull { reg: d, offset: 0 }, "done");

    a.label("found");
    a.op(Opcode::GetGlobal {
        dst: msg,
        global: log_b,
    });
    a.jmp(Opcode::JNull { reg: conf, offset: 0 }, "log");
    a.op(Opcode::Field {
        dst: cid,
        obj: conf,
        field: p.conf_id,
    });
    a.jmp(
        Opcode::JNull {
            reg: cid,
            offset: 0,
        },
        "log",
    );
    a.op(Opcode::Call2 {
        dst: msg,
        fun: p.str_add,
        arg0: msg,
        arg1: cid,
    });
    a.label("log");
    a.op(Opcode::Call1 {
        dst: v,
        fun: p.println,
        arg0: msg,
    });
    a.label("done");
    a.op(Opcode::Ret { ret: d });
    push_fn(
        code,
        vec![p.inf_t, p.unit_t, p.conf_t],
        p.data_t,
        r.0,
        a.finish(),
        p.dbg_file,
    )
}

fn apply_dialog(code: &mut Bytecode, p: &DialogPlan) -> Result<()> {
    let sync_pers = add_sync_pers(code, p)?;
    let fallback = add_fallback(code, p)?;
    let f = &mut code.functions[p.make_fi];
    let v0 = new_reg(f, p.void_t);
    // Insert highest index first: fallback right after getData, then sync_pers right before.
    insert_ops(
        f,
        p.call_at + 1,
        vec![
            Opcode::JNotNull {
                reg: p.data_reg,
                offset: 1,
            },
            Opcode::Call3 {
                dst: p.data_reg,
                fun: fallback,
                arg0: p.inf_reg,
                arg1: p.unit_reg,
                arg2: Reg(1),
            },
        ],
    );
    insert_ops(
        f,
        p.call_at,
        vec![Opcode::Call2 {
            dst: v0,
            fun: sync_pers,
            arg0: p.unit_reg,
            arg1: Reg(1),
        }],
    );
    eprintln!(
        "patched fake npc dialog fn@{} op {}: client confession recovers missing unit._personality (fn@{}) and falls back before throwing (fn@{})",
        f.findex.0, p.call_at, sync_pers.0, fallback.0
    );
    Ok(())
}

/// Lets a co-op guest join during a confession scene and keeps camp confessions
/// from crashing on unsynced `st.Unit._personality`, or leaves `code` untouched
/// and logs why.
pub(crate) fn patch_fake_npc(code: &mut Bytecode) {
    match plan(code) {
        Ok(p) => apply(code, &p),
        Err(e) => crate::skipped(format!("fake npc skipped: {e:#}")),
    }
    match plan_dialog(code) {
        Ok(dp) => {
            if let Err(e) = apply_dialog(code, &dp) {
                crate::skipped(format!("fake npc dialog skipped: {e:#}"));
            }
        }
        Err(e) => crate::skipped(format!("fake npc dialog skipped: {e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    /// Only FakeNpc.initData and Npc.makeDialogFromConfessionData change:
    /// every vanilla op kept, new helpers well typed, and a second pass is a
    /// no-op.
    #[test]
    fn patches_installed_game() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let p = plan(&orig).expect("plan");
        let dp = plan_dialog(&orig).expect("plan_dialog");
        let mut code = read(&image);
        patch_fake_npc(&mut code);
        let patched = write(&code);
        let back = read(&patched);
        let nf = orig.functions.len();
        assert_eq!(back.functions.len(), nf + 2);
        for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            assert_eq!(same(a, b), i != p.fi && i != dp.make_fi, "fn #{i}");
        }
        for i in nf..back.functions.len() {
            let f = &back.functions[i];
            check_types(&back, f, 0..f.ops.len());
            check_flow(f);
        }
        let mb = &back.functions[dp.make_fi];
        check_types(&back, mb, 0..mb.ops.len());
        check_flow(mb);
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
        assert!(plan_dialog(&again).is_err());
        patch_fake_npc(&mut again);
        assert!(write(&again) == patched);
    }

    /// Issue #16: on a client where `unit._personality` is `null` (or mismatched)
    /// and the confession's `PersDefault` has an empty `introDialog`,
    /// `confSyncPers` recovers `unit._personality` from the speaker's choice and
    /// `confFallback` resolves a valid dialog instead of returning `null`.
    #[test]
    fn client_recovers_missing_personality_and_dialog() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let dp = plan_dialog(&orig).expect("plan_dialog");
        let mut code = read(&image);
        patch_fake_npc(&mut code);
        let nf = orig.functions.len();
        let sync_fn = code.functions[nf].findex;
        let fallback_fn = code.functions[nf + 1].findex;
        let resolve = dp.resolve_data;
        let set_pers = dp.set_pers;
        let unit_pers = dp.unit_pers;
        let str_add = dp.str_add;
        let println = dp.println;

        let mut sim = Sim::new(
            &code,
            nf,
            move |core, f, args| {
                if f == resolve {
                    return Some(core.key_get(&args[1], "resolved"));
                }
                if f == set_pers {
                    if args[1] != V::S("PersLycan".into()) {
                        core.set(&args[0], unit_pers, args[1].clone());
                    }
                    return Some(core.get(&args[0], unit_pers));
                }
                if f == str_add {
                    let (V::S(a), V::S(b)) = (&args[0], &args[1]) else {
                        panic!()
                    };
                    return Some(V::S(format!("{a}{b}")));
                }
                if f == println {
                    core.log.push(("println", args.to_vec()));
                    return Some(V::Null);
                }
                None
            },
            |_, _, _| V::Null,
        );
        // 1. confSyncPers skips PersDefault and suggestedBy != null, recovers speaker personality on client.
        let client_game = sim.c.obj(&[(dp.game_auth, V::B(false))]);
        let host_game = sim.c.obj(&[(dp.game_auth, V::B(true))]);
        let other = sim.c.obj(&[]);
        let unit = sim.c.obj(&[
            (dp.unit_game.0, client_game.clone()),
            (dp.unit_were, V::B(false)),
            (dp.unit_pers, V::Null),
        ]);
        let intro_empty = sim.c.arr(dp.arr_len, dp.arr_raw, vec![]);
        let intro_ok = sim.c.arr(dp.arr_len, dp.arr_raw, vec![V::S("hello".into())]);
        let d_def = sim.c.obj(&[(dp.data_intro, intro_empty)]);
        let d_brave = sim.c.obj(&[(dp.data_intro, intro_ok)]);
        let ch_def = sim.c.obj(&[
            (dp.ch_suggested, V::Null),
            (dp.ch_from_pers, V::S(PERS_DEFAULT.into())),
        ]);
        sim.c.key_set(&ch_def, "resolved".into(), d_def.clone());
        let ch_other = sim.c.obj(&[
            (dp.ch_suggested, other),
            (dp.ch_from_pers, V::S("Greedy".into())),
        ]);
        let ch_speaker = sim.c.obj(&[
            (dp.ch_suggested, V::Null),
            (dp.ch_from_pers, V::S("Brave".into())),
        ]);
        sim.c.key_set(&ch_speaker, "resolved".into(), d_brave.clone());
        let choices = sim
            .c
            .arr(dp.arr_len, dp.arr_raw, vec![ch_def, ch_other, ch_speaker]);
        let conf = sim.c.obj(&[
            (dp.conf_id, V::S("ConfessionHasBeenHurt".into())),
            (dp.conf_choices, choices),
        ]);
        sim.run(sync_fn, vec![unit.clone(), conf.clone()]);
        assert_eq!(sim.c.get(&unit, dp.unit_pers), V::S("Brave".into()));

        // 2. confFallback resolves the speaker choice with non-empty introDialog
        //    and updates mismatched unit._personality on client, but never on host.
        let unit2 = sim.c.obj(&[
            (dp.unit_game.0, client_game),
            (dp.unit_were, V::B(false)),
            (dp.unit_pers, V::S("WrongLocalPers".into())),
        ]);
        let host_unit = sim.c.obj(&[
            (dp.unit_game.0, host_game),
            (dp.unit_were, V::B(false)),
            (dp.unit_pers, V::S("PersOptimist".into())),
        ]);
        let data_arr = sim
            .c
            .arr(dp.arr_len, dp.arr_raw, vec![d_def, d_brave.clone()]);
        let inf = sim.c.obj(&[(dp.inf_data, data_arr)]);
        let got = sim.run(fallback_fn, vec![inf.clone(), unit2.clone(), conf.clone()]);
        assert_eq!(got, d_brave);
        assert_eq!(sim.c.get(&unit2, dp.unit_pers), V::S("Brave".into()));
        assert_eq!(sim.c.take("println").len(), 1);
        let got_host = sim.run(fallback_fn, vec![inf.clone(), host_unit.clone(), conf]);
        assert_eq!(got_host, d_brave);
        assert_eq!(
            sim.c.get(&host_unit, dp.unit_pers),
            V::S("PersOptimist".into()),
            "host personality must never be overwritten"
        );

        // 3. Even with no choices, confFallback falls back to first inf.data with introDialog.
        let empty_choices = sim.c.arr(dp.arr_len, dp.arr_raw, vec![]);
        let empty_conf = sim.c.obj(&[
            (dp.conf_id, V::S("ConfessionHasBeenHurt".into())),
            (dp.conf_choices, empty_choices),
        ]);
        let got2 = sim.run(fallback_fn, vec![inf, unit2, empty_conf]);
        assert_eq!(got2, d_brave);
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
