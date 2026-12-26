// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// A remote call the host cancels still answers its caller: the waiting result
// callback runs with default values, so whatever the caller holds until the
// answer (a battle skill request's lock) is let go.
//
// Vanilla hxbit (NetworkHost.hx, NetworkClient.processMessage):
//
//   case RPC_WITH_RESULT (host):
//       resultID = ctx.getInt(); o = refs[ctx.getUID()]; ...
//       if (o == null) {                       // object unknown to the host
//           if (!host.isAuth) logError(...);    // the host itself logs nothing
//           skip the call's bytes;
//           ctx.addByte(CANCEL_RPC = 12); ctx.addInt(resultID);
//       }
//   case RPC_RESULT (caller):
//       id = ctx.getInt(); cb = host.rpcWaits.get(id);
//       host.rpcWaits.remove(id); host.sendRate(); cb(ctx);
//   case CANCEL_RPC (caller):
//       id = ctx.getInt(); host.rpcWaits.remove(id);   // cb dropped, never run
//
// The game's only call with a result in battle is the guest's skill request:
// Battle.executeSkill does `lockCounter++` and sends
// Controller.battleExecuteSkill with `(ok) -> lockCounter--` as its result
// callback. A cancel leaves the guest's lockCounter above 0 for the rest of
// the battle: Battle.isLocked() stays true, so its clicks (onOverlayEvent),
// End Turn (canEndTurn) and damage previews all stop, while the host and the
// other players carry on. Nothing is logged on either side.
//
// The fix, for that call only (other result callbacks are not written for a
// default value: one decodes a null and throws half way):
//
//   S. Controller.battleExecuteSkill (the generated sender), right after its
//      beginRPC: `skillRpcs.set(host.rpcUID - 1, true)` (a new IntMap global,
//      replaced by a fresh one whenever the host differs from the one it was
//      made for, a second new global; beginRPC took the old rpcUID as the
//      call id and incremented it, and ids are unique per host). One entry
//      per request, so overlapping requests are told apart; an answered
//      request leaves its small entry behind. Game.dispose clears both.
//   C. At the cancel site (after `id = ctx.getInt()`) of every
//      `processMessage` - the game's connections are lib.ClientWT, whose
//      override repeats the whole switch and never calls hxbit's - one call:
//
//   rpcCancelled(client, ctx, id):
//       if (client.host != skillHost || skillRpcs?.get(id) == null) return;
//       skillRpcs.remove(id);
//       h = client.host; w = h?.rpcWaits; cb = w?.get(id); if (cb == null) return;
//       save ctx.input / ctx.inPos; ctx.input = Bytes.alloc(256) (zeroes); ctx.inPos = 0;
//       try cb(ctx) catch (_) {}      // reads its result from the zeroes:
//                                     // false / 0 / null, as a refused call
//       restore ctx.input / ctx.inPos;
//       Sys.println("mp: net: RPC result #<id> (battle skill request) cancelled by the host; its callback ran as refused")
//
// then vanilla removes the entry. The skill request's result wrapper reads one
// byte (0 = false) and checks ctx.error; its callback only does lockCounter--.
//
// Validated before editing; a mismatch skips the pass (logged).

use super::asm::{push_fn, Asm, Regs};
use super::diag::static_fn;
use super::job_xp::str_global;
use super::*;

const MSG_A: &str = "mp: net: RPC result #";
const MSG_B: &str = " (battle skill request) cancelled by the host; its callback ran as refused";
const ZEROES: i32 = 256;

/// A processMessage and the op right after its cancel's getInt.
struct Site {
    fi: usize,
    at: usize,
    ctx: Reg,
    id: Reg,
}

struct Plan {
    /// hxbit.NetworkClient.processMessage and its overrides.
    sites: Vec<Site>,
    client_t: RefType,
    ser_t: RefType,
    host_t: RefType,
    map_t: RefType,
    bytes_t: RefType,
    cb_t: RefType,
    dyn_t: RefType,
    i32_t: RefType,
    str_t: RefType,
    void_t: RefType,
    c_host: RefField,
    h_waits: RefField,
    s_input: RefField,
    s_in_pos: RefField,
    map_get: RefFun,
    map_set: RefFun,
    map_remove: RefFun,
    map_new: RefFun,
    bool_t: RefType,
    alloc: RefFun,
    println: RefFun,
    std_string: RefFun,
    str_add: RefFun,
    dbg_file: usize,
    /// battleExecuteSkill, the op right after its beginRPC and the host register.
    send_fi: usize,
    send_at: usize,
    send_host: Reg,
    /// Game.dispose (the two new globals are cleared there).
    dispose_fi: usize,
    h_uid: RefField,
}

/// The cancel branch of processMessage #`fi`: its one `rpcWaits.remove(id)`
/// right after `id = ctx.getInt()`.
fn cancel_site(
    code: &Bytecode,
    fi: usize,
    ser_t: RefType,
    c_host: RefField,
    h_waits: RefField,
    map_get: RefFun,
) -> Result<Site> {
    let pm = &code.functions[fi];
    let ser_reg = |r: &Reg| pm.regs[r.0 as usize] == ser_t;
    // getInt(ctx) -> id, then `this.host.rpcWaits.get|remove(id)`.
    let waits_call = |i: usize, id: Reg| -> Option<RefFun> {
        let w = pm.ops.get(i..i + 4)?;
        match (&w[0], &w[2], &w[3]) {
            (
                Opcode::GetThis { field, .. },
                Opcode::Field {
                    field: wf, dst: wr, ..
                },
                Opcode::NullCheck { .. },
            ) if *field == c_host && *wf == h_waits => match pm.ops.get(i + 4)? {
                Opcode::Call2 {
                    fun, arg0, arg1, ..
                } if arg0 == wr && *arg1 == id => Some(*fun),
                _ => None,
            },
            _ => None,
        }
    };
    let mut cancels = vec![];
    let mut results = vec![];
    for (i, op) in pm.ops.iter().enumerate() {
        let Opcode::Call1 { dst, fun, arg0 } = op else {
            continue;
        };
        if fname(code, *fun) != "getInt" || !ser_reg(arg0) {
            continue;
        }
        match waits_call(i + 1, *dst) {
            Some(f) if fname(code, f) == "remove" => cancels.push((i + 1, *arg0, *dst)),
            Some(f) if fname(code, f) == "get" => results.push(f),
            _ => {}
        }
    }
    let [(at, ctx, id)] = cancels[..] else {
        bail!(
            "processMessage: {} rpcWaits.remove sites right after getInt, want 1 (already patched?)",
            cancels.len()
        );
    };
    if results != [map_get] {
        bail!("processMessage: {} RPC result sites, want 1", results.len());
    }
    if (0..pm.ops.len()).any(|i| jump_targets(pm, i).contains(&at)) {
        bail!("processMessage: a jump targets the cancel's rpcWaits read");
    }
    Ok(Site { fi, at, ctx, id })
}
fn plan(code: &Bytecode) -> Result<Plan> {
    let dyn_t = prim_type(code, "Dyn", |t| matches!(t, Type::Dyn))?;
    let void_t = prim_type(code, "Void", |t| matches!(t, Type::Void))?;
    let i32_t = prim_type(code, "I32", |t| matches!(t, Type::I32))?;
    let str_t = obj_type(code, "String")?;
    let client_t = obj_type(code, "hxbit.NetworkClient")?;
    let host_t = obj_type(code, "hxbit.NetworkHost")?;
    let ser_t = obj_type(code, "hxbit.NetworkSerializer")?;
    let map_t = obj_type(code, "haxe.ds.IntMap")?;
    let bytes_t = obj_type(code, "haxe.io.Bytes")?;
    let c_host = typed(code, client_t, "host", host_t)?;
    let h_waits = typed(code, host_t, "rpcWaits", map_t)?;
    let s_input = typed(code, ser_t, "input", bytes_t)?;
    let s_in_pos = typed(code, ser_t, "inPos", i32_t)?;
    let alloc = static_fn(code, "haxe.io.$Bytes", "alloc")?;
    if fun_args(code, alloc) != [i32_t] || alloc.t.as_fun(code).map(|t| t.ret) != Some(bytes_t) {
        bail!("Bytes.alloc: unexpected signature");
    }
    let println = static_fn(code, "$Sys", "println")?;
    let std_string = static_fn(code, "$Std", "string")?;
    if fun_args(code, println) != [dyn_t] || fun_args(code, std_string) != [dyn_t] {
        bail!("Sys.println / Std.string do not take one Dyn");
    }
    let str_add = static_fn(code, "$String", "__add__")?.findex;

    let ctrl_t = obj_type(code, "st.Controller")?;
    let h_uid = typed(code, host_t, "rpcUID", i32_t)?;
    let send = method(code, ctrl_t, "battleExecuteSkill")?;
    let begins: Vec<(usize, Reg)> = send
        .ops
        .iter()
        .enumerate()
        .filter_map(|(i, o)| match o {
            Opcode::CallN { fun, args, .. }
                if fname(code, *fun) == "beginRPC"
                    && args
                        .first()
                        .is_some_and(|r| send.regs[r.0 as usize] == host_t) =>
            {
                Some((i + 1, args[0]))
            }
            _ => None,
        })
        .collect();
    let [(send_at, send_host)] = begins[..] else {
        bail!(
            "battleExecuteSkill: {} beginRPC calls, want 1",
            begins.len()
        );
    };
    if matches!(send.ops.get(send_at), Some(Opcode::GetGlobal { .. })) {
        bail!("battleExecuteSkill: already patched");
    }
    if (0..send.ops.len()).any(|i| jump_targets(send, i).contains(&send_at)) {
        bail!("battleExecuteSkill: a jump targets the op after beginRPC");
    }
    let send_fi = fun_index(code, send.findex)?;

    let map_get = proto(code, map_t, "get")?;
    let mut sites = vec![];
    for (fi, f) in code.functions.iter().enumerate() {
        if s(code, f.name) == "processMessage"
            && f.regs.first().is_some_and(|&t| is_sub(code, t, client_t))
        {
            sites.push(cancel_site(code, fi, ser_t, c_host, h_waits, map_get)?);
        }
    }
    if sites.is_empty() {
        bail!("no NetworkClient.processMessage found");
    }
    let map_set = proto(code, map_t, "set")?;
    let map_remove = proto(code, map_t, "remove")?;
    let map_new = method(code, map_t, "__constructor__")?.findex;
    let bool_t = prim_type(code, "Bool", |t| matches!(t, Type::Bool))?;
    if sig(code, map_set)? != (vec![map_t, i32_t, dyn_t], void_t)
        || sig(code, map_remove)?.0 != [map_t, i32_t]
        || sig(code, map_new)? != (vec![map_t], void_t)
    {
        bail!("IntMap set / remove / constructor: unexpected signatures");
    }
    let (margs, mret) = sig(code, map_get)?;
    if margs != [map_t, i32_t] || mret != dyn_t {
        bail!("IntMap.get: unexpected signature");
    }
    // The result branch's callback type: get(id) is cast to it before the call.
    let cb_t = code.functions[sites[0].fi]
        .regs
        .iter()
        .copied()
        .find(|t| matches!(&code.types[t.0], Type::Fun(f) if f.args == [ser_t] && f.ret == void_t))
        .context("processMessage: no (NetworkSerializer) -> Void register")?;
    Ok(Plan {
        sites,
        client_t,
        ser_t,
        host_t,
        map_t,
        bytes_t,
        cb_t,
        dyn_t,
        i32_t,
        str_t,
        void_t,
        c_host,
        h_waits,
        s_input,
        s_in_pos,
        map_get,
        map_set,
        map_remove,
        map_new,
        bool_t,
        alloc: alloc.findex,
        println: println.findex,
        std_string: std_string.findex,
        str_add,
        dbg_file: debug_file(code, "hxbit/NetworkHost.hx")?,
        send_fi,
        send_at,
        send_host,
        h_uid,
        dispose_fi: game_dispose_fi(code)?,
    })
}

/// rpcCancelled(client, ctx, id): runs the waiting result callback on zeroes.
fn add_settle(
    code: &mut Bytecode,
    p: &Plan,
    pending: RefGlobal,
    owner: RefGlobal,
) -> Result<RefFun> {
    let (ga, gb) = (
        str_global(code, p.str_t, MSG_A),
        str_global(code, p.str_t, MSG_B),
    );
    let mut r = Regs(vec![]);
    let (c, ctx, id) = (r.r(p.client_t), r.r(p.ser_t), r.r(p.i32_t));
    let v = r.r(p.void_t);
    let h = r.r(p.host_t);
    let w = r.r(p.map_t);
    let d = r.r(p.dyn_t);
    let cb = r.r(p.cb_t);
    let inp = r.r(p.bytes_t);
    let zb = r.r(p.bytes_t);
    let pos = r.r(p.i32_t);
    let n = r.r(p.i32_t);
    let e = r.r(p.dyn_t);
    let s = r.r(p.str_t);
    let s2 = r.r(p.str_t);
    let k = r.r(p.bool_t);
    let h2 = r.r(p.host_t);
    let mut a = Asm::new();
    // Only a battle skill request battleExecuteSkill noted for this host.
    a.op(Opcode::Field {
        dst: h,
        obj: c,
        field: p.c_host,
    });
    a.jmp(Opcode::JNull { reg: h, offset: 0 }, "end");
    a.op(Opcode::GetGlobal {
        dst: h2,
        global: owner,
    });
    a.jmp(
        Opcode::JNotEq {
            a: h,
            b: h2,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::GetGlobal {
        dst: w,
        global: pending,
    });
    a.jmp(Opcode::JNull { reg: w, offset: 0 }, "end");
    a.op(Opcode::Call2 {
        dst: d,
        fun: p.map_get,
        arg0: w,
        arg1: id,
    });
    a.jmp(Opcode::JNull { reg: d, offset: 0 }, "end");
    a.op(Opcode::Call2 {
        dst: k,
        fun: p.map_remove,
        arg0: w,
        arg1: id,
    });
    a.op(Opcode::Field {
        dst: h,
        obj: c,
        field: p.c_host,
    });
    a.jmp(Opcode::JNull { reg: h, offset: 0 }, "end");
    a.op(Opcode::Field {
        dst: w,
        obj: h,
        field: p.h_waits,
    });
    a.jmp(Opcode::JNull { reg: w, offset: 0 }, "end");
    a.jmp(
        Opcode::JNull {
            reg: ctx,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Call2 {
        dst: d,
        fun: p.map_get,
        arg0: w,
        arg1: id,
    });
    a.jmp(Opcode::JNull { reg: d, offset: 0 }, "end");
    a.op(Opcode::UnsafeCast { dst: cb, src: d });
    a.op(Opcode::Field {
        dst: inp,
        obj: ctx,
        field: p.s_input,
    });
    a.op(Opcode::Field {
        dst: pos,
        obj: ctx,
        field: p.s_in_pos,
    });
    a.op(Opcode::Int {
        dst: n,
        ptr: int_const(code, ZEROES),
    });
    a.op(Opcode::Call1 {
        dst: zb,
        fun: p.alloc,
        arg0: n,
    });
    a.op(Opcode::SetField {
        obj: ctx,
        field: p.s_input,
        src: zb,
    });
    a.op(Opcode::Int {
        dst: n,
        ptr: int_const(code, 0),
    });
    a.op(Opcode::SetField {
        obj: ctx,
        field: p.s_in_pos,
        src: n,
    });
    a.jmp(Opcode::Trap { exc: e, offset: 0 }, "caught");
    a.op(Opcode::CallClosure {
        dst: v,
        fun: cb,
        args: vec![ctx],
    });
    a.op(Opcode::EndTrap { exc: e });
    a.jmp(Opcode::JAlways { offset: 0 }, "done");
    // The callback threw: ctx is restored all the same (no rethrow: the
    // cancel is consumed either way, as vanilla consumes it).
    a.label("caught");
    a.op(Opcode::Nop);
    a.label("done");
    a.op(Opcode::SetField {
        obj: ctx,
        field: p.s_input,
        src: inp,
    });
    a.op(Opcode::SetField {
        obj: ctx,
        field: p.s_in_pos,
        src: pos,
    });
    a.op(Opcode::GetGlobal { dst: s, global: ga });
    a.op(Opcode::ToDyn { dst: d, src: id });
    a.op(Opcode::Call1 {
        dst: s2,
        fun: p.std_string,
        arg0: d,
    });
    a.op(Opcode::Call2 {
        dst: s,
        fun: p.str_add,
        arg0: s,
        arg1: s2,
    });
    a.op(Opcode::GetGlobal {
        dst: s2,
        global: gb,
    });
    a.op(Opcode::Call2 {
        dst: s,
        fun: p.str_add,
        arg0: s,
        arg1: s2,
    });
    a.op(Opcode::Call1 {
        dst: v,
        fun: p.println,
        arg0: s,
    });
    a.label("end");
    a.op(Opcode::Ret { ret: v });
    push_fn(
        code,
        vec![p.client_t, p.ser_t, p.i32_t],
        p.void_t,
        r.0,
        a.finish(),
        p.dbg_file,
    )
}

fn apply(code: &mut Bytecode, p: &Plan) -> Result<()> {
    let pending = add_global(code, p.map_t);
    let owner = add_global(code, p.host_t);
    let settle = add_settle(code, p, pending, owner)?;
    forget_on_game_dispose(code, p.dispose_fi, &[pending, owner]);
    let one = int_const(code, 1);
    let f = &mut code.functions[p.send_fi];
    let (hh, m, u, k, b, d, v) = (
        new_reg(f, p.host_t),
        new_reg(f, p.map_t),
        new_reg(f, p.i32_t),
        new_reg(f, p.i32_t),
        new_reg(f, p.bool_t),
        new_reg(f, p.dyn_t),
        new_reg(f, p.void_t),
    );
    insert_ops(
        f,
        p.send_at,
        vec![
            // A new map for each host: ids are per host (its rpcUID).
            Opcode::GetGlobal {
                dst: hh,
                global: owner,
            },
            Opcode::JEq {
                a: hh,
                b: p.send_host,
                offset: 4,
            },
            Opcode::New { dst: m },
            Opcode::Call1 {
                dst: v,
                fun: p.map_new,
                arg0: m,
            },
            Opcode::SetGlobal {
                global: pending,
                src: m,
            },
            Opcode::SetGlobal {
                global: owner,
                src: p.send_host,
            },
            Opcode::GetGlobal {
                dst: m,
                global: pending,
            },
            Opcode::Field {
                dst: u,
                obj: p.send_host,
                field: p.h_uid,
            },
            Opcode::Int { dst: k, ptr: one },
            Opcode::Sub { dst: u, a: u, b: k },
            Opcode::Bool {
                dst: b,
                value: hlbc::types::ValBool(true),
            },
            Opcode::ToDyn { dst: d, src: b },
            Opcode::Call3 {
                dst: v,
                fun: p.map_set,
                arg0: m,
                arg1: u,
                arg2: d,
            },
        ],
    );
    let send = f.findex.0;
    for site in &p.sites {
        let f = &mut code.functions[site.fi];
        let v = new_reg(f, p.void_t);
        insert_ops(
            f,
            site.at,
            vec![Opcode::CallN {
                dst: v,
                fun: settle,
                args: vec![Reg(0), site.ctx, site.id],
            }],
        );
        eprintln!(
            "patched rpc cancel fn@{} op {}: a battle skill request the host cancels runs its callback as refused (battleExecuteSkill fn@{send} op {}, rpcCancelled fn@{})",
            f.findex.0, site.at, p.send_at, settle.0
        );
    }
    Ok(())
}

/// Makes a cancelled result call settle its callback, or leaves `code`
/// untouched and logs why.
pub(crate) fn patch_rpc_cancel(code: &mut Bytecode) {
    let p = match plan(code) {
        Ok(p) => p,
        Err(e) => {
            crate::skipped(format!("rpc cancel skipped: {e:#}"));
            return;
        }
    };
    let snap = crate::asm::Snap::take(code);
    let touched = p.sites.iter().map(|x| x.fi);
    let saved: Vec<(usize, Function)> = touched
        .chain([p.send_fi, p.dispose_fi])
        .map(|i| (i, code.functions[i].clone()))
        .collect();
    if let Err(e) = apply(code, &p) {
        snap.restore(code);
        for (i, f) in saved {
            code.functions[i] = f;
        }
        crate::skipped(format!("rpc cancel skipped: {e:#}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Core, Sim, V};

    /// Ops inserted after battleExecuteSkill's beginRPC.
    const SEND_OPS: usize = 13;

    fn images() -> Vec<Vec<u8>> {
        [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"]
            .iter()
            .filter_map(|p| std::fs::read(p).ok())
            .collect()
    }

    /// On both installed images, with and without net_guard first: only the
    /// two processMessage (one call after the cancel's getInt), the sender and
    /// Game.dispose change, the new function is well typed with one closed
    /// trap, a second pass changes nothing.
    #[test]
    fn patches_installed_game() {
        for (image, guarded) in images().iter().flat_map(|i| [(i, false), (i, true)]) {
            let mut orig = read(image);
            if guarded {
                crate::net_guard::patch_net_guard(&mut orig);
            }
            let base = write(&orig);
            let orig = read(&base);
            let p = plan(&orig).expect("plan");
            assert_eq!(p.sites.len(), 2);
            let mut code = read(&base);
            patch_rpc_cancel(&mut code);
            let patched = write(&code);
            let back = read(&patched);
            let nf = orig.functions.len();
            assert_eq!(back.functions.len(), nf + 1);
            for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
                let edited =
                    [p.send_fi, p.dispose_fi].contains(&i) || p.sites.iter().any(|x| x.fi == i);
                assert_eq!(same(a, b), !edited, "function #{i}");
            }
            let (a, b) = (&orig.functions[p.send_fi], &back.functions[p.send_fi]);
            shifted(a, b, p.send_at, SEND_OPS);
            check_types(&back, b, p.send_at..p.send_at + SEND_OPS);
            check_flow(b);
            for x in &p.sites {
                let (a, b) = (&orig.functions[x.fi], &back.functions[x.fi]);
                shifted(a, b, x.at, 1);
                check_types(&back, b, x.at..x.at + 1);
                check_flow(b);
                assert_eq!(unreachable_ops(a).len(), unreachable_ops(b).len());
                assert!(matches!(a.ops[x.at - 1], Opcode::Call1 { .. }));
            }
            let f = &back.functions[nf];
            check_types(&back, f, 0..f.ops.len());
            check_flow(f);
            assert!(unreachable_ops(f).is_empty());
            assert_eq!(traps_ok(f), 1);

            let mut again = read(&patched);
            assert!(plan(&again).is_err());
            patch_rpc_cancel(&mut again);
            assert!(write(&again) == patched);
        }
    }

    /// Each processMessage is checked by its own shape: a mismatch in any one
    /// of them leaves the whole image as it was.
    #[test]
    fn one_unknown_shape_changes_nothing() {
        for image in images() {
            for k in 0..2 {
                let mut code = read(&image);
                let x = &plan(&code).expect("plan").sites[k];
                let (fi, at) = (x.fi, x.at);
                code.functions[fi].ops[at - 1] = Opcode::Nop;
                let before = write(&code);
                patch_rpc_cancel(&mut code);
                assert!(write(&code) == before, "site {k}");
            }
        }
    }

    /// Runs the CANCEL_RPC branch of the processMessage a game connection
    /// (lib.ClientWT) and a plain hxbit one dispatch to: the cancelled skill
    /// request's callback runs once, on a zeroed input, and the input is put
    /// back; any other cancelled call is only forgotten, as in vanilla.
    #[test]
    fn a_cancelled_skill_request_releases_its_caller() {
        const CB: RefFun = RefFun(usize::MAX);
        for image in images() {
            let orig = read(&image);
            let mut code = read(&image);
            patch_rpc_cancel(&mut code);
            let ty = |n: &str| obj_type(&code, n).unwrap();
            let fld = |t: &str, f: &str| field(&code, ty(t), f).unwrap().0;
            let map = |n: &str| proto(&code, ty("haxe.ds.IntMap"), n).unwrap();
            let (get, remove) = (map("get"), map("remove"));
            let (host_f, waits_f) = (
                fld("hxbit.NetworkClient", "host"),
                fld("hxbit.NetworkHost", "rpcWaits"),
            );
            let (input_f, pos_f) = (
                fld("hxbit.NetworkSerializer", "input"),
                fld("hxbit.NetworkSerializer", "inPos"),
            );
            for class in ["lib.ClientWT", "hxbit.NetworkClient"] {
                let pm = proto(&code, ty(class), "processMessage").unwrap();
                let f = &code.functions[fun_index(&code, pm).unwrap()];
                let calls_to = |i: usize, want: RefFun| matches!(&f.ops[i], Opcode::Call2 { fun, .. } if *fun == want);
                // `id = ctx.getInt()` .. `rpcWaits.remove(id)`, no get between.
                let arms: Vec<(usize, usize, Reg)> = (0..f.ops.len() - 8)
                    .filter_map(|i| match &f.ops[i] {
                        Opcode::Call1 { fun, arg0, .. } if fname(&code, *fun) == "getInt" => {
                            let end = (i + 1..i + 8).find(|&j| calls_to(j, remove))?;
                            (i..end)
                                .all(|j| !calls_to(j, get))
                                .then_some((i, end + 1, *arg0))
                        }
                        _ => None,
                    })
                    .collect();
                let [(from, to, ctx_r)] = arms[..] else {
                    panic!("{class}: {} cancel branches", arms.len())
                };
                for skill in [true, false] {
                    let stub = |c: &mut Core, f: RefFun, a: &[V]| {
                        let key = |v: &V| format!("k{v:?}");
                        if f == CB {
                            let input = c.get(&a[0], input_f);
                            c.log.push(("cb", vec![input, c.get(&a[0], pos_f)]));
                            return Some(V::Null);
                        }
                        if f == get {
                            return Some(c.key_get(&a[0], &key(&a[1])));
                        }
                        if f == remove {
                            c.key_set(&a[0], key(&a[1]), V::Null);
                            return Some(V::B(true));
                        }
                        match fname(&code, f) {
                            "getInt" => Some(V::I(7)),
                            "alloc" => Some(c.obj(&[])),
                            "string" | "__add__" => Some(V::S(String::new())),
                            "println" => Some(V::Null),
                            _ => None,
                        }
                    };
                    let mut sim = Sim::new(&code, orig.functions.len(), stub, |_, _, _| V::Null);
                    let c = &mut sim.c;
                    let (waits, pending, input) = (c.obj(&[]), c.obj(&[]), c.obj(&[]));
                    let k7 = format!("k{:?}", V::I(7));
                    c.key_set(&waits, k7.clone(), V::Fun(CB));
                    if skill {
                        c.key_set(&pending, k7.clone(), V::B(true));
                    }
                    let host = c.obj(&[(waits_f, waits.clone())]);
                    let client = c.obj(&[(host_f, host.clone())]);
                    let ctx = c.obj(&[(input_f, input.clone()), (pos_f, V::I(42))]);
                    // skillRpcs and skillHost, as battleExecuteSkill leaves them.
                    c.globals.insert(orig.globals.len(), pending);
                    c.globals.insert(orig.globals.len() + 1, host);
                    let mut r = vec![V::Null; f.regs.len()];
                    r[0] = client;
                    r[ctx_r.0 as usize] = ctx.clone();
                    sim.span(pm, &mut r, from, &[to]);
                    let ran = sim.c.take("cb");
                    assert_eq!(ran.len(), skill as usize, "{class}: callback runs");
                    if skill {
                        assert_ne!(ran[0][0], input, "{class}: reads the real input");
                        assert_eq!(ran[0][1], V::I(0));
                    }
                    assert_eq!(sim.c.key_get(&waits, &k7), V::Null);
                    assert_eq!(sim.c.get(&ctx, input_f), input);
                    assert_eq!(sim.c.get(&ctx, pos_f), V::I(42));
                }
            }
        }
    }
}
