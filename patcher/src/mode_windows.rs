// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Co-op: a mode switch of the shared party no longer closes a player's
// character sheet (ui.win.UnitInfo) or paths window (ui.win.Paths); only a
// battle does.
//
// Every GameMode constructor ends with `closeWindows()` (GameMode.hx:220):
//
//   game.ctrl.closeWindow(UnitInfo, null); game.ctrl.closeWindow(Paths, null);
//
// Controller.closeWindow is the hxbit RPC netCloseWindow: on the host it runs
// on every machine, on a client it runs on the host. Both windows live in
// game.globalUI, so the switch itself keeps them; this close is what removed
// them whenever any machine built a mode (a town, a tavern, a camp, a dialog
// place, the world map back from a place), on every player's screen.
//
// The fix, in front of op 0:
//   if (game != null && game.get_isMulti() && !Std.isOfType(this, battle.Battle)) return;
// `this` already has the subclass's type while the base constructor runs. Solo
// play and the battle mode keep the vanilla close.
//
// Part S: the sheet of a unit outside the troop (`isInTroop() != true`: a
// tavern recruit, a prisoner, a quest NPC, the dialog's class-unlock preview
// unit) belongs to the place and closes when the party leaves it, never on
// another player's action inside it (a shared dialog, a confession). A leave
// goes back to the previous mode (Game.leaveMode -> switchToMode, no
// constructor), so the close sits in front of Game.leaveMode op 0:
// `mwStrangers(this)`, on every machine (each leaves itself), local only (the
// RPC would also close the others' own sheets):
//   if (!game.get_isMulti()) return;      // solo: vanilla
//   // modes left while the party stays: a dialog / confession ends
//   // (DialogOutView), the owned tavern's new service (Tavern.doNewService ->
//   // syncLeaveMode, enters the same tavern again), its cleaning mode
//   if (game.mode is DialogOutView | TavernMode | TavernCleanMode) return;
// shortcut: a real leave of the owned tavern keeps a stranger's sheet open
// (closed by hand); tell the new service apart if that matters.
//   for (i = windows.length - 1 .. 0)     // close() removes from the list
//       if (w is UnitInfo && w.unit != null && w.unit.isInTroop() != true) w.close();
// force_leave's guard 3 still closes an NPC-locked sheet before the leave (the
// lock would hold it); this covers sheets without a lock and a leave that lands
// first. Validated and skipped on its own.
//
// Part R: a camp rest no longer closes a client's sheet. The host's
// Controller.startRest RPC runs `startRest__impl` on every client, which removes
// the CampFire window and then `globalUI.getWindow(UnitInfo)` (Controller.hx:272).
// That second block is skipped: its first op becomes a jump past it (same op
// count). Validated and skipped on its own.
//
// Part J: `ChooseUnit.openJobSelector` installs `win.onClose = this.netRebuild`
// on the child `UnitInfo` window. Because co-op keeps `UnitInfo` open across
// mode switches / window closes, closing that `UnitInfo` after its parent
// `ChooseUnit` has already closed or unregistered calls `Window.netRebuild()` ->
// `ChooseUnit.init()` on a dead `ChooseUnit` (`Null access .isMulti`). Only
// that `win.onClose` closure is replaced with `mwChooseRebuild(cu)` which
// returns immediately when `!cu.allocated || cu.removed || (cu.__host == null
// && cu.config == null)`, and otherwise calls `Window.netRebuild(cu)`.
// Validated and skipped on its own.
//
// Validated before editing; a mismatch skips the pass (logged).

use super::*;
use crate::asm::{push_fn, Asm, Regs, Snap};
use hlbc::types::RefGlobal;

struct Plan {
    fi: usize,
    game: (RefField, RefType),
    is_multi: RefFun,
    is_of_type: RefFun,
    battle_cls: (RefGlobal, RefType),
    bool_t: RefType,
}

/// Part S: Game.leaveMode and what mwStrangers reads.
struct SPlan {
    fi: usize,
    game_t: RefType,
    is_multi: RefFun,
    is_of_type: RefFun,
    g_mode: (RefField, RefType),
    /// modes whose leave keeps the party in the place
    stay_cls: Vec<(RefGlobal, RefType)>,
    bool_t: RefType,
    g_gui: (RefField, RefType),
    u_windows: RefField,
    arr_t: RefType,
    a_len: RefField,
    a_raw: (RefField, RefType),
    base_check: RefFun,
    win_t: RefType,
    ui_cls: (RefGlobal, RefType),
    ui_t: RefType,
    ui_unit: (RefField, RefType),
    in_troop: RefFun,
    w_close: RefField,
    i32_t: RefType,
    void_t: RefType,
    dyn_t: RefType,
}

fn plan(code: &Bytecode) -> Result<Plan> {
    let mode_t = obj_type(code, "GameMode")?;
    let game_t = obj_type(code, "Game")?;
    let battle_t = obj_type(code, "battle.Battle")?;
    if !is_sub(code, battle_t, mode_t) {
        bail!("battle.Battle is not a GameMode");
    }
    let bool_t = prim_type(code, "Bool", |t| matches!(t, Type::Bool))?;
    let dyn_t = prim_type(code, "Dyn", |t| matches!(t, Type::Dyn))?;
    let game = field(code, mode_t, "game")?;
    if game.1 != game_t {
        bail!("GameMode.game is not a Game");
    }
    let is_multi = method(code, game_t, "get_isMulti")?.findex;
    if sig(code, is_multi)? != (vec![game_t], bool_t) {
        bail!("unexpected Game.get_isMulti signature");
    }
    let is_of_type = crate::diag::static_fn(code, "$Std", "isOfType")?.findex;
    if sig(code, is_of_type)? != (vec![dyn_t, dyn_t], bool_t) {
        bail!("unexpected Std.isOfType signature");
    }
    let battle_cls = class_global(code, "battle.Battle")?;
    let f = method(code, mode_t, "closeWindows")?;
    let fi = fun_index(code, f.findex)?;
    let close = method(code, obj_type(code, "st.Controller")?, "closeWindow")?.findex;
    let (unit_info, _) = class_global(code, "ui.win.UnitInfo")?;
    let (paths, _) = class_global(code, "ui.win.Paths")?;
    let o = &f.ops;
    // Vanilla: two `game.ctrl.closeWindow(<class>, null)` calls, then Ret.
    let calls = o
        .iter()
        .filter(|x| matches!(x, Opcode::Call3 { fun, .. } if *fun == close))
        .count();
    let globals: Vec<RefGlobal> = o
        .iter()
        .filter_map(|x| match x {
            Opcode::GetGlobal { global, .. } => Some(*global),
            _ => None,
        })
        .collect();
    if o.len() != 15 || calls != 2 || globals != [unit_info, paths] {
        bail!("GameMode.closeWindows: unexpected body (already applied?)");
    }
    if !matches!(o[0], Opcode::GetThis { field, .. } if field == game.0) {
        bail!("GameMode.closeWindows: does not start with this.game");
    }
    if !matches!(o.last(), Some(Opcode::Ret { .. })) {
        bail!("GameMode.closeWindows: no Ret at the end");
    }
    Ok(Plan {
        fi,
        game,
        is_multi,
        is_of_type,
        battle_cls,
        bool_t,
    })
}

fn plan_leave(code: &Bytecode) -> Result<SPlan> {
    let game_t = obj_type(code, "Game")?;
    let bool_t = prim_type(code, "Bool", |t| matches!(t, Type::Bool))?;
    let dyn_t = prim_type(code, "Dyn", |t| matches!(t, Type::Dyn))?;
    let is_multi = method(code, game_t, "get_isMulti")?.findex;
    if sig(code, is_multi)? != (vec![game_t], bool_t) {
        bail!("unexpected Game.get_isMulti signature");
    }
    let is_of_type = crate::diag::static_fn(code, "$Std", "isOfType")?.findex;
    if sig(code, is_of_type)? != (vec![dyn_t, dyn_t], bool_t) {
        bail!("unexpected Std.isOfType signature");
    }
    let mode_t = obj_type(code, "GameMode")?;
    let g_mode = field(code, game_t, "mode")?;
    if g_mode.1 != mode_t {
        bail!("Game.mode is not a GameMode");
    }
    let mut stay_cls = vec![];
    for n in [
        "world.DialogOutView",
        "world.tavern.TavernMode",
        "world.tavern.TavernCleanMode",
    ] {
        if !is_sub(code, obj_type(code, n)?, mode_t) {
            bail!("{n} is not a GameMode");
        }
        stay_cls.push(class_global(code, n)?);
    }
    let f = method(code, game_t, "leaveMode")?;
    let fi = fun_index(code, f.findex)?;
    // vanilla op 0: `enterPrev == null ? true : enterPrev`; no jump goes back to it
    if !matches!(f.ops[0], Opcode::JNotNull { reg: Reg(1), .. }) {
        bail!("Game.leaveMode: does not start with the enterPrev default (already applied?)");
    }
    if (0..f.ops.len()).any(|i| jump_targets(f, i).contains(&0)) {
        bail!("Game.leaveMode: a jump targets op 0");
    }
    let i32_t = prim_type(code, "i32", |t| matches!(t, Type::I32))?;
    let void_t = prim_type(code, "void", |t| matches!(t, Type::Void))?;
    let win_t = obj_type(code, "ui.Window")?;
    let ui_t = obj_type(code, "ui.win.UnitInfo")?;
    let unit_t = obj_type(code, "st.Unit")?;
    let arr_t = obj_type(code, "hl.types.ArrayObj")?;
    if !is_sub(code, ui_t, win_t) {
        bail!("ui.win.UnitInfo is not a ui.Window");
    }
    let a_len = field(code, arr_t, "length")?;
    if a_len.1 != i32_t {
        bail!("ArrayObj.length is not an i32");
    }
    let g_gui = field(code, game_t, "globalUI")?;
    let (u_windows, uw_t) = field(code, g_gui.1, "windows")?;
    if uw_t != arr_t {
        bail!("globalUI.windows is not an ArrayObj");
    }
    let ui_unit = field(code, ui_t, "unit")?;
    if ui_unit.1 != unit_t {
        bail!("UnitInfo.unit is not an st.Unit");
    }
    let in_troop = method(code, unit_t, "isInTroop")?.findex;
    if sig(code, in_troop)? != (vec![unit_t], bool_t) {
        bail!("unexpected Unit.isInTroop signature");
    }
    Ok(SPlan {
        fi,
        game_t,
        is_multi,
        is_of_type,
        g_mode,
        stay_cls,
        bool_t,
        g_gui,
        u_windows,
        arr_t,
        a_len: a_len.0,
        a_raw: field(code, arr_t, "array")?,
        base_check: method(code, obj_type(code, "hl.BaseType")?, "check")?.findex,
        win_t,
        ui_cls: class_global(code, "ui.win.UnitInfo")?,
        ui_t,
        ui_unit,
        in_troop,
        w_close: crate::force_leave::slot(code, win_t, "close")?,
        i32_t,
        void_t,
        dyn_t,
    })
}

/// `mwStrangers(game)`: closes this machine's sheets of units outside the troop (see the header).
fn strangers(code: &mut Bytecode, p: &SPlan, dbg_file: usize) -> Result<RefFun> {
    let i0 = int_const(code, 0);
    let mut r = Regs(vec![p.game_t]);
    let game = Reg(0);
    let (v, gui, list, i, zero, raw, d, w) = (
        r.r(p.void_t),
        r.r(p.g_gui.1),
        r.r(p.arr_t),
        r.r(p.i32_t),
        r.r(p.i32_t),
        r.r(p.a_raw.1),
        r.r(p.dyn_t),
        r.r(p.win_t),
    );
    let (uc, b, ui, un) = (
        r.r(p.ui_cls.1),
        r.r(p.bool_t),
        r.r(p.ui_t),
        r.r(p.ui_unit.1),
    );
    let m = r.r(p.g_mode.1);
    let dcs: Vec<Reg> = p.stay_cls.iter().map(|c| r.r(c.1)).collect();
    let mut a = Asm::new();
    a.op(Opcode::Call1 {
        dst: b,
        fun: p.is_multi,
        arg0: game,
    });
    a.jmp(Opcode::JFalse { cond: b, offset: 0 }, "end");
    // the party stays in the place (see the header)
    a.op(Opcode::Field {
        dst: m,
        obj: game,
        field: p.g_mode.0,
    });
    a.jmp(Opcode::JNull { reg: m, offset: 0 }, "walk");
    for (cls, &dc) in p.stay_cls.iter().zip(&dcs) {
        a.op(Opcode::GetGlobal {
            dst: dc,
            global: cls.0,
        });
        a.op(Opcode::Call2 {
            dst: b,
            fun: p.is_of_type,
            arg0: m,
            arg1: dc,
        });
        a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "end");
    }
    a.label("walk");
    a.op(Opcode::Field {
        dst: gui,
        obj: game,
        field: p.g_gui.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: gui,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: list,
        obj: gui,
        field: p.u_windows,
    });
    a.jmp(
        Opcode::JNull {
            reg: list,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: i,
        obj: list,
        field: p.a_len,
    });
    a.op(Opcode::Int { dst: zero, ptr: i0 });
    a.loop_head("win");
    a.jmp(
        Opcode::JSLte {
            a: i,
            b: zero,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Decr { dst: i });
    a.op(Opcode::Field {
        dst: raw,
        obj: list,
        field: p.a_raw.0,
    });
    a.op(Opcode::GetArray {
        dst: d,
        array: raw,
        index: i,
    });
    a.op(Opcode::UnsafeCast { dst: w, src: d });
    a.jmp(Opcode::JNull { reg: w, offset: 0 }, "win");
    a.op(Opcode::GetGlobal {
        dst: uc,
        global: p.ui_cls.0,
    });
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.base_check,
        arg0: uc,
        arg1: w,
    });
    a.jmp(Opcode::JFalse { cond: b, offset: 0 }, "win");
    a.op(Opcode::UnsafeCast { dst: ui, src: w });
    a.op(Opcode::Field {
        dst: un,
        obj: ui,
        field: p.ui_unit.0,
    });
    a.jmp(Opcode::JNull { reg: un, offset: 0 }, "win");
    a.op(Opcode::Call1 {
        dst: b,
        fun: p.in_troop,
        arg0: un,
    });
    a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "win");
    a.op(Opcode::CallMethod {
        dst: v,
        field: p.w_close,
        args: vec![w],
    });
    a.jmp(Opcode::JAlways { offset: 0 }, "win");
    a.label("end");
    a.op(Opcode::Ret { ret: v });
    push_fn(code, vec![p.game_t], p.void_t, r.0, a.finish(), dbg_file)
}

fn apply_leave(code: &mut Bytecode, p: &SPlan) -> Result<()> {
    let dbg = code.functions[p.fi]
        .debug_info
        .as_ref()
        .map_or(0, |d| d[0].0);
    let s = strangers(code, p, dbg)?;
    let f = &mut code.functions[p.fi];
    let v = new_reg(f, p.void_t);
    insert_ops(
        f,
        0,
        vec![Opcode::Call1 {
            dst: v,
            fun: s,
            arg0: Reg(0),
        }],
    );
    eprintln!(
        "patched mode windows fn@{}: a co-op leave (not a dialog) closes this machine's sheets of units outside the troop (fn@{})",
        f.findex.0, s.0
    );
    Ok(())
}

fn apply(code: &mut Bytecode, p: &Plan) {
    let f = &mut code.functions[p.fi];
    let Some(&Opcode::Ret { ret }) = f.ops.last() else {
        unreachable!("checked by plan")
    };
    let base = f.regs.len() as u32;
    let (g, b, c) = (Reg(base), Reg(base + 1), Reg(base + 2));
    f.regs.extend([p.game.1, p.bool_t, p.battle_cls.1]);
    // 8 new ops; the jumps go to op 8, the vanilla body. `this` goes to the
    // Dynamic argument as is (as vanilla passes objects): a ToDyn would box it
    // with its static type GameMode.
    insert_ops(
        f,
        0,
        vec![
            Opcode::Field {
                dst: g,
                obj: Reg(0),
                field: p.game.0,
            },
            Opcode::JNull { reg: g, offset: 6 },
            Opcode::Call1 {
                dst: b,
                fun: p.is_multi,
                arg0: g,
            },
            Opcode::JFalse { cond: b, offset: 4 },
            Opcode::GetGlobal {
                dst: c,
                global: p.battle_cls.0,
            },
            Opcode::Call2 {
                dst: b,
                fun: p.is_of_type,
                arg0: Reg(0),
                arg1: c,
            },
            Opcode::JTrue { cond: b, offset: 1 },
            Opcode::Ret { ret },
        ],
    );
    eprintln!(
        "patched mode windows fn@{}: a co-op mode switch keeps UnitInfo / Paths open (a battle still closes them)",
        f.findex.0
    );
}

/// Part R: `(fi, at, end)` of startRest__impl's UnitInfo removal block, ops
/// at..end (`this.game.globalUI.getWindow(UnitInfo)` ... `parent.removeChild(w)`).
fn plan_rest(code: &Bytecode) -> Result<(usize, usize, usize)> {
    let ctrl_t = obj_type(code, "st.Controller")?;
    let game_t = obj_type(code, "Game")?;
    let game = field(code, ctrl_t, "game")?.0;
    let gui = field(code, game_t, "globalUI")?.0;
    let (unit_info, _) = class_global(code, "ui.win.UnitInfo")?;
    let f = method(code, ctrl_t, "startRest__impl")?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    let k = o
        .iter()
        .position(|x| matches!(x, Opcode::GetGlobal { global, .. } if *global == unit_info))
        .context("startRest__impl: no UnitInfo read")?;
    let at = k
        .checked_sub(4)
        .context("startRest__impl: UnitInfo read too early")?;
    if !matches!(o[at], Opcode::GetThis { field, .. } if field == game)
        || !matches!(o[at + 2], Opcode::Field { field, .. } if field == gui)
    {
        bail!("startRest__impl: the UnitInfo block does not start with this.game.globalUI (already applied?)");
    }
    // The block's `w == null` tests all jump to its end, right after the removal call.
    let end = *jump_targets(f, k + 8)
        .first()
        .context("startRest__impl: no null test after getWindow")?;
    if end <= k + 8 || !matches!(o.get(end - 1), Some(Opcode::CallMethod { .. })) {
        bail!("startRest__impl: the UnitInfo block does not end with the removal call");
    }
    for i in (0..o.len()).filter(|i| !(at..end).contains(i)) {
        if jump_targets(f, i).iter().any(|t| (at + 1..end).contains(t)) {
            bail!("startRest__impl: op {i} jumps into the UnitInfo block");
        }
    }
    Ok((fi, at, end))
}

    /// Part J: ChooseUnit.openJobSelector's `win.onClose = this.netRebuild`.
struct JPlan {
    fi: usize,
    at: usize,
    cu_t: RefType,
    bool_t: RefType,
    void_t: RefType,
    net_rebuild: RefFun,
    cu_allocated: RefField,
    cu_removed: RefField,
    cu_host: (RefField, RefType),
    cu_config: (RefField, RefType),
}

fn plan_job_rebuild(code: &Bytecode) -> Result<JPlan> {
    let cu_t = obj_type(code, "ui.win.ChooseUnit")?;
    let win_t = obj_type(code, "ui.Window")?;
    let ui_t = obj_type(code, "ui.win.UnitInfo")?;
    let host_t = obj_type(code, "hxbit.NetworkHost")?;
    let bool_t = prim_type(code, "Bool", |t| matches!(t, Type::Bool))?;
    let void_t = prim_type(code, "Void", |t| matches!(t, Type::Void))?;
    if !is_sub(code, cu_t, win_t) || !is_sub(code, ui_t, win_t) {
        bail!("unexpected ChooseUnit / UnitInfo hierarchy");
    }
    let cu_allocated = field(code, cu_t, "allocated")?;
    if cu_allocated.1 != bool_t {
        bail!("ChooseUnit.allocated is not a Bool");
    }
    let cu_removed = field(code, cu_t, "removed")?;
    if cu_removed.1 != bool_t {
        bail!("ChooseUnit.removed is not a Bool");
    }
    let cu_host = field(code, cu_t, "__host")?;
    if cu_host.1 != host_t {
        bail!("ChooseUnit.__host is not a NetworkHost");
    }
    let cu_config = field(code, cu_t, "config")?;
    let (ui_on_close, _) = field(code, ui_t, "onClose")?;
    let net_rebuild = method(code, win_t, "netRebuild")?.findex;
    if sig(code, net_rebuild)? != (vec![win_t], void_t) {
        bail!("unexpected Window.netRebuild signature");
    }
    let f = method(code, cu_t, "openJobSelector")?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    let mut hits = Vec::new();
    for i in 0..o.len().saturating_sub(1) {
        let Opcode::InstanceClosure {
            dst,
            fun,
            obj: Reg(0),
        } = o[i]
        else {
            continue;
        };
        if fun != net_rebuild {
            continue;
        }
        if matches!(
            o[i + 1],
            Opcode::SetField { obj, field, src }
                if field == ui_on_close && src == dst && f.regs[obj.0 as usize] == ui_t
        ) {
            hits.push(i);
        }
    }
    let [at] = hits[..] else {
        bail!(
            "ChooseUnit.openJobSelector: {} `win.onClose = this.netRebuild` sites, want 1 (already applied?)",
            hits.len()
        );
    };
    Ok(JPlan {
        fi,
        at,
        cu_t,
        bool_t,
        void_t,
        net_rebuild,
        cu_allocated: cu_allocated.0,
        cu_removed: cu_removed.0,
        cu_host,
        cu_config,
    })
}

/// `mwChooseRebuild(cu: ui.win.ChooseUnit)`: guards `Window.netRebuild(cu)`
/// against a closed, removed, or unregistered/orphaned `ChooseUnit`.
fn job_rebuild(code: &mut Bytecode, p: &JPlan, dbg_file: usize) -> Result<RefFun> {
    let mut r = Regs(vec![p.cu_t]);
    let cu = Reg(0);
    let (v, b, h, cfg) = (
        r.r(p.void_t),
        r.r(p.bool_t),
        r.r(p.cu_host.1),
        r.r(p.cu_config.1),
    );
    let mut a = Asm::new();
    a.jmp(
        Opcode::JNull {
            reg: cu,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: b,
        obj: cu,
        field: p.cu_allocated,
    });
    a.jmp(Opcode::JFalse { cond: b, offset: 0 }, "end");
    a.op(Opcode::Field {
        dst: b,
        obj: cu,
        field: p.cu_removed,
    });
    a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "end");
    a.op(Opcode::Field {
        dst: h,
        obj: cu,
        field: p.cu_host.0,
    });
    a.jmp(Opcode::JNotNull { reg: h, offset: 0 }, "go");
    a.op(Opcode::Field {
        dst: cfg,
        obj: cu,
        field: p.cu_config.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: cfg,
            offset: 0,
        },
        "end",
    );
    a.label("go");
    a.op(Opcode::Call1 {
        dst: v,
        fun: p.net_rebuild,
        arg0: cu,
    });
    a.label("end");
    a.op(Opcode::Ret { ret: v });
    push_fn(code, vec![p.cu_t], p.void_t, r.0, a.finish(), dbg_file)
}

fn apply_job_rebuild(code: &mut Bytecode, p: &JPlan) -> Result<RefFun> {
    let dbg = code.functions[p.fi]
        .debug_info
        .as_ref()
        .map_or(0, |d| d[0].0);
    let g = job_rebuild(code, p, dbg)?;
    let f = &mut code.functions[p.fi];
    let Opcode::InstanceClosure { dst, obj, .. } = f.ops[p.at] else {
        unreachable!("checked by plan_job_rebuild")
    };
    f.ops[p.at] = Opcode::InstanceClosure { dst, fun: g, obj };
    eprintln!(
        "patched mode windows fn@{} op {}: ChooseUnit.openJobSelector onClose guards netRebuild (fn@{})",
        f.findex.0, p.at, g.0
    );
    Ok(g)
}

/// Keeps a co-op player's sheet and paths window open across a non-battle mode
/// switch and a camp rest, or leaves `code` untouched and logs why.
pub(crate) fn patch_mode_windows(code: &mut Bytecode) {
    match plan(code) {
        Ok(p) => apply(code, &p),
        Err(e) => crate::skipped(format!("mode windows skipped: {e:#}")),
    }
    // apply_leave fails only in push_fn, before leaveMode is edited
    let snap = Snap::take(code);
    if let Err(e) = plan_leave(code).and_then(|p| apply_leave(code, &p)) {
        snap.restore(code);
        crate::skipped(format!("mode windows strangers skipped: {e:#}"));
    }
    match plan_rest(code) {
        Ok((fi, at, end)) => {
            let f = &mut code.functions[fi];
            f.ops[at] = Opcode::JAlways {
                offset: (end - at - 1) as i32,
            };
            eprintln!(
                "patched mode windows fn@{} op {at}: a camp rest keeps a client's sheet open",
                f.findex.0
            );
        }
        Err(e) => crate::skipped(format!("mode windows rest skipped: {e:#}")),
    }
    let snap = Snap::take(code);
    if let Err(e) = plan_job_rebuild(code).and_then(|p| apply_job_rebuild(code, &p).map(|_| ())) {
        snap.restore(code);
        crate::skipped(format!("mode windows job rebuild skipped: {e:#}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::{check_flow, check_types, game, read, write};

    /// closeWindows gets the 8-op guard in front, its jumps land on the vanilla
    /// body, which is kept as it was; leaveMode gets one call in front of op
    /// 0; one well-typed function is appended; a second pass is a no-op.
    #[test]
    fn patches_installed_game() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let fi = plan(&orig).expect("plan").fi;
        let rfi = plan_rest(&orig).expect("plan_rest").0;
        let sfi = plan_leave(&orig).expect("plan_leave").fi;
        let jp = plan_job_rebuild(&orig).expect("plan_job_rebuild");
        let mut code = read(&image);
        patch_mode_windows(&mut code);
        let patched = write(&code);
        let back = read(&patched);

        assert_eq!(back.functions.len(), orig.functions.len() + 2);
        let new = &back.functions[orig.functions.len()];
        let jfn = &back.functions[orig.functions.len() + 1];
        for added in [new, jfn] {
            check_flow(added);
            check_types(&back, added, 0..added.ops.len());
        }
        for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            let same = format!("{:?}", a.ops) == format!("{:?}", b.ops) && a.regs == b.regs;
            assert_eq!(
                same,
                i != fi && i != rfi && i != sfi && i != jp.fi,
                "function #{i} (fn@{})",
                a.findex.0
            );
        }
        let (a, b) = (&orig.functions[fi], &back.functions[fi]);
        assert_eq!(b.ops.len(), a.ops.len() + 8);
        assert_eq!(format!("{:?}", &b.ops[8..]), format!("{:?}", a.ops));
        for i in [1, 3, 6] {
            assert_eq!(jump_targets(b, i), [8], "op {i}");
        }
        assert!(matches!(b.ops[7], Opcode::Ret { .. }));
        // part S: one call in front of leaveMode, the rest shifted by one
        let (a, b) = (&orig.functions[sfi], &back.functions[sfi]);
        assert_eq!(b.ops.len(), a.ops.len() + 1);
        assert!(matches!(b.ops[0], Opcode::Call1 { fun, arg0: Reg(0), .. } if fun == new.findex));
        check_types(&back, b, 0..1);
        check_flow(b);
        assert!(plan_leave(&back).is_err());
        // part R: one op of startRest__impl becomes the jump past the block
        let (rfi, at, end) = plan_rest(&orig).expect("plan_rest");
        let (a, b) = (&orig.functions[rfi], &back.functions[rfi]);
        assert_eq!(a.ops.len(), b.ops.len());
        assert_eq!(jump_targets(b, at), [end]);
        for i in (0..a.ops.len()).filter(|&i| i != at) {
            assert_eq!(
                format!("{:?}", b.ops[i]),
                format!("{:?}", a.ops[i]),
                "op {i}"
            );
        }
        assert!(plan_rest(&back).is_err());
        // part J: openJobSelector's single `this.netRebuild` closure points to jfn
        let (ja, jb) = (&orig.functions[jp.fi], &back.functions[jp.fi]);
        assert_eq!(ja.ops.len(), jb.ops.len());
        assert!(matches!(
            jb.ops[jp.at],
            Opcode::InstanceClosure { fun, obj: Reg(0), .. } if fun == jfn.findex
        ));
        for i in (0..ja.ops.len()).filter(|&i| i != jp.at) {
            assert_eq!(format!("{:?}", jb.ops[i]), format!("{:?}", ja.ops[i]));
        }
        check_types(&back, jb, 0..jb.ops.len());
        check_flow(jb);
        assert!(plan_job_rebuild(&back).is_err());

        let mut again = read(&patched);
        assert!(plan(&again).is_err());
        patch_mode_windows(&mut again);
        assert!(write(&again) == patched);
    }

    /// mwStrangers in the interpreter: closes every sheet of a unit outside the
    /// troop (isInTroop null or false), keeps troop sheets and other windows.
    #[test]
    fn sim_strangers() {
        use crate::testsim::{Sim, V};
        let Some(image) = game() else { return };
        let orig = read(&image);
        let p = plan_leave(&orig).expect("plan_leave");
        let mut code = read(&image);
        patch_mode_windows(&mut code);
        let sf = code.functions[orig.functions.len()].findex;
        let (len, raw) = (p.a_len, p.a_raw.0);
        let pp = &p;
        let mut sim = Sim::new(
            &code,
            orig.functions.len(),
            move |c, f, a| {
                Some(if f == pp.is_multi {
                    c.key_get(&a[0], "multi")
                } else if f == pp.is_of_type {
                    V::B(c.key_get(&a[0], "cls") == a[1])
                } else if f == pp.base_check {
                    V::B(c.key_get(&a[1], "cls") == a[0])
                } else if f == pp.in_troop {
                    c.key_get(&a[0], "troop")
                } else {
                    return None;
                })
            },
            |c, _, a| {
                c.log.push(("close", vec![a[0].clone()]));
                V::Null
            },
        );
        sim.c.globals.insert(p.ui_cls.0 .0, V::S("ui".into()));
        for (k, cls) in p.stay_cls.iter().enumerate() {
            sim.c.globals.insert(cls.0 .0, V::S(format!("stay{k}")));
        }
        let c = &mut sim.c;
        let sheet = |c: &mut crate::testsim::Core, troop: V| {
            let u = c.obj(&[]);
            c.key_set(&u, "troop".into(), troop);
            let w = c.obj(&[(p.ui_unit.0, u)]);
            c.key_set(&w, "cls".into(), V::S("ui".into()));
            w
        };
        let other = c.obj(&[]);
        c.key_set(&other, "cls".into(), V::S("paths".into()));
        let recruit = sheet(c, V::B(false));
        let own = sheet(c, V::B(true));
        let prisoner = sheet(c, V::B(false));
        let wins = c.arr(
            len,
            raw,
            vec![recruit.clone(), other, own, prisoner.clone()],
        );
        let gui = c.obj(&[(p.u_windows, wins)]);
        let g = c.obj(&[(p.g_gui.0, gui)]);
        // solo: nothing closes
        c.key_set(&g, "multi".into(), V::B(false));
        sim.run(sf, vec![g.clone()]);
        assert!(sim.c.take("close").is_empty());
        sim.c.key_set(&g, "multi".into(), V::B(true));
        // a dialog ends: still in the place, nothing closes
        let dlg = sim.c.obj(&[]);
        for k in 0..p.stay_cls.len() {
            sim.c.key_set(&dlg, "cls".into(), V::S(format!("stay{k}")));
            sim.c.set(&g, p.g_mode.0, dlg.clone());
            sim.run(sf, vec![g.clone()]);
            assert!(sim.c.take("close").is_empty(), "stay{k}");
        }
        // the place is left
        let place = sim.c.obj(&[]);
        sim.c.key_set(&place, "cls".into(), V::S("place".into()));
        sim.c.set(&g, p.g_mode.0, place);
        sim.run(sf, vec![g]);
        let closed: Vec<V> = sim
            .c
            .take("close")
            .into_iter()
            .map(|a| a[0].clone())
            .collect();
        assert_eq!(closed, vec![prisoner, recruit]);
    }

    /// Runs patched `ChooseUnit.openJobSelector` to obtain the installed `win.onClose`
    /// closure and exercises `mwChooseRebuild` across all 5 states: live local,
    /// live replicated, closed (`allocated=false`), removed (`removed=true`), and
    /// unregistered/orphaned (`__host=null && config=null`).
    #[test]
    fn sim_choose_unit_job_rebuild() {
        use crate::testsim::{Core, Sim, V};
        let Some(image) = game() else { return };
        let orig = read(&image);
        let jp = plan_job_rebuild(&orig).expect("plan_job_rebuild");
        let mut code = read(&image);
        let g = apply_job_rebuild(&mut code, &jp).expect("apply_job_rebuild");

        let ui_t = obj_type(&code, "ui.win.UnitInfo").unwrap();
        let ui_on_close = field(&code, ui_t, "onClose").unwrap().0;
        let open_job_fun = code.functions[jp.fi].findex;
        let Opcode::Call3 {
            fun: show_unit_fn, ..
        } = code.functions[jp.fi].ops[3]
        else {
            panic!("expected Call3 at openJobSelector op 3");
        };
        let net_rebuild = jp.net_rebuild;
        let mut sim = Sim::new(
            &code,
            orig.functions.len(),
            move |c: &mut Core, fun: RefFun, args: &[V]| {
                if fun == show_unit_fn {
                    let w = c.obj(&[]);
                    c.log.push(("win", vec![w.clone()]));
                    return Some(w);
                }
                if fun == net_rebuild {
                    c.log.push(("netRebuild", vec![args[0].clone()]));
                    return Some(V::Null);
                }
                None
            },
            |_c, _slot, _args| V::Null,
        );

        let host_obj = sim.c.obj(&[]);
        let cfg_obj = sim.c.obj(&[]);
        let unit_obj = sim.c.obj(&[]);
        let uinf = sim.c.obj(&[(RefField(0), unit_obj)]);
        let cu = sim.c.obj(&[
            (jp.cu_allocated, V::B(true)),
            (jp.cu_removed, V::B(false)),
            (jp.cu_host.0, V::Null),
            (jp.cu_config.0, cfg_obj.clone()),
        ]);

        // Run openJobSelector(cu, uinf, false) and verify win.onClose is bound to `g(cu)`.
        sim.run(open_job_fun, vec![cu.clone(), uinf, V::B(false)]);
        let win = sim.c.take("win").pop().unwrap().pop().unwrap();
        let clo = sim.c.get(&win, ui_on_close);
        assert_eq!(clo, V::Clo(g, Box::new(cu.clone())));

        let fire = |sim: &mut Sim| {
            let V::Clo(fun, obj) = clo.clone() else {
                panic!("not a closure");
            };
            sim.call(fun, vec![*obj]);
        };

        // 1. Live local ChooseUnit (allocated=true, removed=false, __host=null, config!=null) -> calls netRebuild.
        fire(&mut sim);
        assert_eq!(sim.c.take("netRebuild"), vec![vec![cu.clone()]]);

        // 2. Live replicated ChooseUnit (allocated=true, removed=false, __host!=null, config==null) -> calls netRebuild.
        sim.c.set(&cu, jp.cu_host.0, host_obj.clone());
        sim.c.set(&cu, jp.cu_config.0, V::Null);
        fire(&mut sim);
        assert_eq!(sim.c.take("netRebuild"), vec![vec![cu.clone()]]);

        // 3. Closed (allocated=false) -> skipped even when __host & config are non-null.
        sim.c.set(&cu, jp.cu_allocated, V::B(false));
        sim.c.set(&cu, jp.cu_config.0, cfg_obj.clone());
        fire(&mut sim);
        assert!(sim.c.take("netRebuild").is_empty());

        // 4. Removed (removed=true) -> skipped even when allocated=true, __host!=null, config!=null.
        sim.c.set(&cu, jp.cu_allocated, V::B(true));
        sim.c.set(&cu, jp.cu_removed, V::B(true));
        fire(&mut sim);
        assert!(sim.c.take("netRebuild").is_empty());

        // 5. Unregistered / orphaned (__host==null && config==null) -> skipped.
        sim.c.set(&cu, jp.cu_removed, V::B(false));
        sim.c.set(&cu, jp.cu_host.0, V::Null);
        sim.c.set(&cu, jp.cu_config.0, V::Null);
        fire(&mut sim);
        assert!(sim.c.take("netRebuild").is_empty());
    }

    #[test]
    fn refuses_job_rebuild_unexpected_shapes() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let jp = plan_job_rebuild(&orig).expect("plan_job_rebuild");

        // Changing the InstanceClosure op must fail planning.
        let mut bad1 = read(&image);
        bad1.functions[jp.fi].ops[jp.at] = Opcode::Nop;
        assert!(plan_job_rebuild(&bad1).is_err());

        // Changing the SetField onClose op must fail planning.
        let mut bad2 = read(&image);
        bad2.functions[jp.fi].ops[jp.at + 1] = Opcode::Nop;
        assert!(plan_job_rebuild(&bad2).is_err());
    }
}
