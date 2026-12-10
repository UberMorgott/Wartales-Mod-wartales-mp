// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Flushes pending output bytes before per-client `targetClient` loops in
// `hxbit.NetworkHost.onNewObject` and `hxbit.NetworkHost.unregister`, and
// restores the caller's `targetClient` instead of overwriting it with null.
//
// Vanilla: both methods iterate `for (c in clients)` setting
// `this.targetClient = c`, writing a per-client message, calling
// `this.flushSend()`, and resetting `this.targetClient = null`. Neither calls
// `this.flushSend()` before setting `this.targetClient = c`, so any buffered
// broadcast bytes already in `ctx.out` (e.g. a window's `dispatchRemove` /
// `UNREGISTER` or `unregister`'s own `flushProps()` output) are flushed only
// to the first non-excluded client instead of under the caller's `targetClient`
// (typically broadcast `null`).
//
// Fix: right before each loop (retargeting incoming jumps so they land on the
// inserted `flushSend()`), call `this.flushSend()` and save `prev = this.targetClient`;
// replace the loop's `this.targetClient = null` with `this.targetClient = prev`.
// Validated before editing; a mismatch skips the pass (logged).

use super::net_guard::{insert_at_target, no_switch_to};
use super::*;

struct LoopSite {
    fi: usize,
    /// `Int i = 0` at the start of the `for (c in clients)` loop.
    loop_start: usize,
    /// `SetThis targetClient = null_reg` at the end of the loop body (preceded by `Null null_reg`).
    clear_at: usize,
}

struct Plan {
    client_t: RefType,
    void_t: RefType,
    h_target: RefField,
    flush_send: RefFun,
    on_new: LoopSite,
    unreg: LoopSite,
}

fn plan_loop(
    code: &Bytecode,
    f: &Function,
    h_clients: RefField,
    h_target: RefField,
    flush_send: RefFun,
    require_flush_props: Option<RefFun>,
    what: &str,
) -> Result<LoopSite> {
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    let mut hits = Vec::new();
    for i in 2..o.len().saturating_sub(1) {
        let Opcode::SetThis { field, src } = o[i] else {
            continue;
        };
        if field != h_target {
            continue;
        }
        if !matches!(o[i - 1], Opcode::Null { dst } if dst == src) {
            continue;
        }
        if !matches!(o[i - 2], Opcode::Call1 { fun, arg0: Reg(0), .. } if fun == flush_send) {
            continue;
        }
        hits.push(i);
    }
    let [clear_at] = hits[..] else {
        bail!("{what}: {} targetClient-clear sites after flushSend, want 1 (already applied?)", hits.len());
    };
    let back_at = clear_at + 1;
    if !matches!(o[back_at], Opcode::JAlways { .. }) {
        bail!("{what}: expected JAlways backedge after targetClient clear");
    }
    let [label_at] = jump_targets(f, back_at)[..] else {
        bail!("{what}: invalid backedge target");
    };
    if label_at >= clear_at || !matches!(o[label_at], Opcode::Label) || label_at < 2 {
        bail!("{what}: backedge does not land on a loop Label");
    }
    let loop_start = label_at - 2;
    let is_zero = matches!(
        o[loop_start],
        Opcode::Int { ptr, .. } if code.ints.get(ptr.0) == Some(&0)
    );
    let reads_clients = matches!(
        o[loop_start + 1],
        Opcode::GetThis { field, .. } if field == h_clients
    );
    if !is_zero || !reads_clients {
        bail!("{what}: loop does not start with `i = 0; this.clients`");
    }
    if !o[label_at..clear_at - 2]
        .iter()
        .any(|op| matches!(op, Opcode::SetThis { field, .. } if *field == h_target))
    {
        bail!("{what}: loop body does not set targetClient");
    }
    if !no_switch_to(f, loop_start) {
        bail!("{what}: a Switch targets loop start");
    }
    let mut incoming_pre = false;
    for i in 0..o.len() {
        for t in jump_targets(f, i) {
            if t == loop_start {
                if i < loop_start {
                    incoming_pre = true;
                } else {
                    bail!("{what}: op {i} jumps back to loop start");
                }
            } else if i < loop_start && (loop_start + 1..=back_at).contains(&t) {
                bail!("{what}: op {i} jumps into the middle of the loop at {t}");
            }
        }
    }
    if !incoming_pre {
        bail!("{what}: expected an incoming jump to loop start");
    }
    if let Some(fp) = require_flush_props {
        if !o[..loop_start]
            .iter()
            .any(|op| matches!(op, Opcode::Call1 { fun, arg0: Reg(0), .. } if *fun == fp))
        {
            bail!("{what}: no flushProps() call before loop");
        }
    }
    Ok(LoopSite {
        fi,
        loop_start,
        clear_at,
    })
}

fn plan(code: &Bytecode) -> Result<Plan> {
    let host_t = obj_type(code, "hxbit.NetworkHost")?;
    let client_t = obj_type(code, "hxbit.NetworkClient")?;
    let arr_t = obj_type(code, "hl.types.ArrayObj")?;
    let void_t = prim_type(code, "Void", |t| matches!(t, Type::Void))?;
    let (h_clients, hc_t) = field(code, host_t, "clients")?;
    if hc_t != arr_t {
        bail!("NetworkHost.clients is not an ArrayObj");
    }
    let (h_target, ht_t) = field(code, host_t, "targetClient")?;
    if ht_t != client_t {
        bail!("NetworkHost.targetClient is not a NetworkClient");
    }
    let flush_send = method(code, host_t, "flushSend")?.findex;
    if sig(code, flush_send)? != (vec![host_t], void_t) {
        bail!("unexpected NetworkHost.flushSend signature");
    }
    let flush_props = method(code, host_t, "flushProps")?.findex;
    if sig(code, flush_props)? != (vec![host_t], void_t) {
        bail!("unexpected NetworkHost.flushProps signature");
    }
    let on_new_fn = method(code, host_t, "onNewObject")?;
    let unreg_fn = method(code, host_t, "unregister")?;
    let on_new = plan_loop(
        code,
        on_new_fn,
        h_clients,
        h_target,
        flush_send,
        None,
        "NetworkHost.onNewObject",
    )?;
    let unreg = plan_loop(
        code,
        unreg_fn,
        h_clients,
        h_target,
        flush_send,
        Some(flush_props),
        "NetworkHost.unregister",
    )?;
    Ok(Plan {
        client_t,
        void_t,
        h_target,
        flush_send,
        on_new,
        unreg,
    })
}

fn patch_site(code: &mut Bytecode, p: &Plan, site: &LoopSite) {
    let f = &mut code.functions[site.fi];
    let v = new_reg(f, p.void_t);
    let prev = new_reg(f, p.client_t);
    f.ops[site.clear_at - 1] = Opcode::Nop;
    f.ops[site.clear_at] = Opcode::SetThis {
        field: p.h_target,
        src: prev,
    };
    insert_at_target(
        f,
        site.loop_start,
        vec![
            Opcode::Call1 {
                dst: v,
                fun: p.flush_send,
                arg0: Reg(0),
            },
            Opcode::GetThis {
                dst: prev,
                field: p.h_target,
            },
        ],
    );
}

fn apply(code: &mut Bytecode, p: &Plan) {
    patch_site(code, p, &p.on_new);
    patch_site(code, p, &p.unreg);
    eprintln!(
        "patched network flush: onNewObject fn@{} op {} and unregister fn@{} op {} flush before targetClient loop and preserve caller targetClient",
        code.functions[p.on_new.fi].findex.0,
        p.on_new.loop_start,
        code.functions[p.unreg.fi].findex.0,
        p.unreg.loop_start,
    );
}

/// Flushes pending broadcast bytes before per-client `targetClient` loops in
/// `NetworkHost.onNewObject` and `NetworkHost.unregister`, or leaves `code`
/// untouched and logs why.
pub(crate) fn patch_net_flush(code: &mut Bytecode) {
    match plan(code) {
        Ok(p) => apply(code, &p),
        Err(e) => crate::skipped(format!("network flush skipped: {e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::{check_flow, check_types, game, read, same, write};
    use crate::testsim::{Core, Sim, V};

    #[test]
    fn patches_installed_game() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let p = plan(&orig).expect("plan");
        let mut code = read(&image);
        patch_net_flush(&mut code);
        let patched = write(&code);
        let back = read(&patched);

        assert_eq!(back.functions.len(), orig.functions.len());
        assert_eq!(back.globals, orig.globals);
        for i in 0..orig.functions.len() {
            assert_eq!(
                !same(&orig.functions[i], &back.functions[i]),
                i == p.on_new.fi || i == p.unreg.fi,
                "function #{i}"
            );
        }

        for (label, site) in [("onNewObject", &p.on_new), ("unregister", &p.unreg)] {
            let (a, b) = (&orig.functions[site.fi], &back.functions[site.fi]);
            assert_eq!(b.ops.len(), a.ops.len() + 2, "{label}");
            check_flow(b);
            check_types(&back, b, 0..b.ops.len());
            // Inserted ops at site.loop_start: flushSend(), then prev = this.targetClient.
            assert!(
                matches!(b.ops[site.loop_start], Opcode::Call1 { fun, arg0: Reg(0), .. } if fun == p.flush_send),
                "{label}: missing flushSend at loop_start"
            );
            let Opcode::GetThis { dst: prev, field } = b.ops[site.loop_start + 1] else {
                panic!("{label}: missing prev = this.targetClient");
            };
            assert_eq!(field, p.h_target);
            // Every incoming pre-loop jump that originally landed on loop_start MUST
            // now land on the inserted flushSend() (not skip over it!).
            let pre_jumps: Vec<usize> = (0..site.loop_start)
                .filter(|&i| jump_targets(a, i) == [site.loop_start])
                .collect();
            assert!(!pre_jumps.is_empty(), "{label}: expected pre-loop jumps");
            for i in pre_jumps {
                assert_eq!(
                    jump_targets(b, i),
                    [site.loop_start],
                    "{label}: jump at op {i} skipped inserted flushSend!"
                );
            }
            // Loop-end clear now restores `prev` instead of `null`.
            assert!(matches!(b.ops[site.clear_at + 1], Opcode::Nop));
            assert!(matches!(
                b.ops[site.clear_at + 2],
                Opcode::SetThis { field, src } if field == p.h_target && src == prev
            ));
        }

        // Idempotent: second run mismatches and leaves bytes unchanged.
        let mut again = read(&patched);
        assert!(plan(&again).is_err());
        patch_net_flush(&mut again);
        assert!(write(&again) == patched);

        // Compatible with net_guard running immediately after.
        let mut chain = read(&patched);
        crate::net_guard::patch_net_guard(&mut chain);
        for fi in [p.on_new.fi, p.unreg.fi] {
            check_flow(&chain.functions[fi]);
            check_types(&chain, &chain.functions[fi], 0..chain.functions[fi].ops.len());
        }
    }

    #[test]
    fn refuses_unexpected_shapes() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let p = plan(&orig).expect("plan");

        // Removing the flushSend call inside onNewObject's loop must fail planning.
        let mut bad1 = read(&image);
        bad1.functions[p.on_new.fi].ops[p.on_new.clear_at - 2] = Opcode::Nop;
        assert!(plan(&bad1).is_err());

        // Removing the incoming jump to unregister's loop must fail planning.
        let mut bad2 = read(&image);
        for i in 0..p.unreg.loop_start {
            if matches!(bad2.functions[p.unreg.fi].ops[i], Opcode::JNotNull { .. }) {
                bad2.functions[p.unreg.fi].ops[i] = Opcode::Nop;
            }
        }
        assert!(plan(&bad2).is_err());

        // Corrupting the loop header in onNewObject must fail planning and leave bytes untouched.
        let mut bad3 = read(&image);
        bad3.functions[p.on_new.fi].ops[p.on_new.loop_start + 1] = Opcode::Nop;
        assert!(plan(&bad3).is_err());
        let before = write(&bad3);
        patch_net_flush(&mut bad3);
        assert!(write(&bad3) == before);
    }

    /// Simulates `NetworkHost.onNewObject` across 1, 2, 3, and 4 clients, on both the
    /// fallthrough path (`s != null`) and the jump path (`51 -> 54`, `s == null`), with
    /// pre-buffered `[dispatchRemove, UNREGISTER]` in `ctx.out` and both broadcast
    /// (`targetClient = null`) and directed (`targetClient = c_prev`) caller state.
    #[test]
    fn sim_on_new_object() {
        let Some(image) = game() else { return };
        let mut code = read(&image);
        let p = plan(&code).expect("plan");
        patch_net_flush(&mut code);

        let host_t = obj_type(&code, "hxbit.NetworkHost").unwrap();
        let arr_t = obj_type(&code, "hl.types.ArrayObj").unwrap();
        let h_auth = field(&code, host_t, "isAuth").unwrap().0;
        let h_ctx = field(&code, host_t, "ctx").unwrap().0;
        let h_recv = field(&code, host_t, "receivingClient").unwrap().0;
        let h_clients = field(&code, host_t, "clients").unwrap().0;
        let a_len = field(&code, arr_t, "length").unwrap().0;
        let a_raw = field(&code, arr_t, "array").unwrap().0;
        let on_new_fun = code.functions[p.on_new.fi].findex;
        let flush_send = p.flush_send;
        let h_target = p.h_target;

        // Discover the helper callees inside onNewObject: downcast (op 4), writeByte (op 80/87),
        // addKnownRef (op 83), refs.remove (op 75).
        let f = &code.functions[p.on_new.fi];
        let Opcode::Call2 { fun: downcast_fn, .. } = f.ops[4] else {
            panic!("expected Call2 downcast at op 4");
        };
        // Find writeByte / addKnownRef / refs.remove inside the loop body.
        let loop_ops = &f.ops[p.on_new.loop_start + 2..p.on_new.clear_at + 2];
        let loop_calls: Vec<RefFun> = loop_ops
            .iter()
            .filter_map(|op| match *op {
                Opcode::Call2 { fun, .. } => Some(fun),
                _ => None,
            })
            .collect();
        // Order in loop: refs.remove, writeByte(2), addKnownRef(obj), writeByte(EOM)
        assert_eq!(loop_calls.len(), 4);
        let (refs_remove_fn, write_byte_fn, add_ref_fn) =
            (loop_calls[0], loop_calls[1], loop_calls[2]);

        for n_clients in 1..=4 {
            for take_jump in [false, true] {
                for preserve_target in [false, true] {
                    let mut sim = Sim::new(
                        &code,
                        code.functions.len(),
                        move |c: &mut Core, fun: RefFun, args: &[V]| {
                            if fun == downcast_fn {
                                // When take_jump is true, return Null so op 51 jumps to loop_start!
                                return Some(if take_jump { V::Null } else { args[1].clone() });
                            }
                            if fun == refs_remove_fn {
                                return Some(V::B(true));
                            }
                            if fun == write_byte_fn {
                                let V::I(b) = args[1] else { panic!("byte") };
                                let cur = match c.map("buf", "out") {
                                    V::S(s) => s,
                                    _ => String::new(),
                                };
                                let next = if cur.is_empty() {
                                    format!("B{b}")
                                } else {
                                    format!("{cur},B{b}")
                                };
                                c.put("buf", "out", V::S(next));
                                return Some(V::Null);
                            }
                            if fun == add_ref_fn {
                                let cur = match c.map("buf", "out") {
                                    V::S(s) => s,
                                    _ => String::new(),
                                };
                                c.put("buf", "out", V::S(format!("{cur},OBJ")));
                                return Some(V::Null);
                            }
                            if fun == flush_send {
                                let payload = match c.map("buf", "out") {
                                    V::S(s) => s,
                                    _ => String::new(),
                                };
                                if !payload.is_empty() {
                                    let tgt = c.get(&args[0], h_target);
                                    c.log.push(("send", vec![tgt, V::S(payload)]));
                                    c.put("buf", "out", V::S(String::new()));
                                }
                                return Some(V::Null);
                            }
                            None
                        },
                        // networkAllow -> true
                        |_c, _slot, _args| V::B(true),
                    );

                    let clients: Vec<V> = (0..n_clients)
                        .map(|k| {
                            let cl = sim.c.obj(&[]);
                            sim.c.key_set(&cl, "name".into(), V::S(format!("c{k}")));
                            cl
                        })
                        .collect();
                    let acting = clients[0].clone();
                    let prev_target = if preserve_target {
                        let pt = sim.c.obj(&[]);
                        sim.c.key_set(&pt, "name".into(), V::S("prev".into()));
                        pt
                    } else {
                        V::Null
                    };
                    let clients_arr = sim.c.arr(a_len, a_raw, clients.clone());
                    let refs_map = sim.c.obj(&[]);
                    let ctx = sim.c.obj(&[(RefField(0), refs_map)]);
                    let host = sim.c.obj(&[
                        (h_auth, V::B(true)),
                        (h_ctx, ctx),
                        (h_recv, acting.clone()),
                        (h_clients, clients_arr),
                        (h_target, prev_target.clone()),
                    ]);
                    let obj = sim.c.obj(&[(RefField(0), V::I(42))]);
                    // Pre-buffered broadcast `[dispatchRemove, UNREGISTER]` in ctx.out before onNewObject!
                    sim.c
                        .put("buf", "out", V::S("dispatchRemove,UNREGISTER".into()));

                    sim.run(on_new_fun, vec![host.clone(), obj]);

                    let sends = sim.c.take("send");
                    // First send MUST flush `[dispatchRemove, UNREGISTER]` under `prev_target`
                    // (broadcast Null -> acting client + all others receive it, or directed `prev`).
                    assert_eq!(sends.len(), n_clients, "n={n_clients} jump={take_jump}");
                    assert_eq!(sends[0][0], prev_target);
                    assert_eq!(sends[0][1], V::S("dispatchRemove,UNREGISTER".into()));
                    // Remaining sends: one MSG 2 (`B2,OBJ,B255`) per client != acting.
                    for (idx, cl) in clients.iter().skip(1).enumerate() {
                        assert_eq!(sends[1 + idx][0], *cl);
                        assert_eq!(sends[1 + idx][1], V::S("B2,OBJ,B255".into()));
                    }
                    // Acting client never got MSG 2.
                    assert!(sends[1..].iter().all(|s| s[0] != acting));
                    // Caller's `targetClient` is preserved after onNewObject returns!
                    assert_eq!(sim.c.get(&host, h_target), prev_target);
                }
            }
        }
    }

    /// Simulates `NetworkHost.unregister(obj, exclude)` for 1..=4 clients: `flushProps()`
    /// buffers property updates into `ctx.out`, jump `73 -> 83` lands on the inserted
    /// `flushSend()` which flushes them under caller's `targetClient` before sending
    /// per-client `UNREGISTER` to each `c != exclude`, and restores caller's `targetClient`.
    #[test]
    fn sim_unregister_exclude() {
        let Some(image) = game() else { return };
        let mut code = read(&image);
        let p = plan(&code).expect("plan");
        patch_net_flush(&mut code);

        let host_t = obj_type(&code, "hxbit.NetworkHost").unwrap();
        let arr_t = obj_type(&code, "hl.types.ArrayObj").unwrap();
        let h_auth = field(&code, host_t, "isAuth").unwrap().0;
        let h_ctx = field(&code, host_t, "ctx").unwrap().0;
        let h_clients = field(&code, host_t, "clients").unwrap().0;
        let h_late = field(&code, host_t, "lateRegistration").unwrap().0;
        let h_logger = field(&code, host_t, "logger").unwrap().0;
        let a_len = field(&code, arr_t, "length").unwrap().0;
        let a_raw = field(&code, arr_t, "array").unwrap().0;
        let flush_props = method(&code, host_t, "flushProps").unwrap().findex;
        let unmark = method(&code, host_t, "unmark").unwrap().findex;
        let unreg_fun = code.functions[p.unreg.fi].findex;
        let flush_send = p.flush_send;
        let h_target = p.h_target;

        // Discover writeByte / writeInt / refs.remove calls in unregister's loop + epilogue.
        let f = &code.functions[p.unreg.fi];
        let loop_ops = &f.ops[p.unreg.loop_start + 2..p.unreg.clear_at + 2];
        let loop_calls: Vec<RefFun> = loop_ops
            .iter()
            .filter_map(|op| match *op {
                Opcode::Call2 { fun, .. } => Some(fun),
                _ => None,
            })
            .collect();
        // Order in loop: writeByte(UNREGISTER), writeInt(uid), writeByte(EOM)
        assert_eq!(loop_calls.len(), 3);
        let (write_byte_fn, write_int_fn) = (loop_calls[0], loop_calls[1]);
        let refs_remove_fn = f.ops[p.unreg.clear_at + 3..]
            .iter()
            .find_map(|op| match *op {
                Opcode::Call2 { fun, .. } => Some(fun),
                _ => None,
            })
            .expect("refs.remove");

        for n_clients in 1..=4 {
            for preserve_target in [false, true] {
                let mut sim = Sim::new(
                    &code,
                    code.functions.len(),
                    move |c: &mut Core, fun: RefFun, args: &[V]| {
                        if fun == flush_props {
                            // flushProps writes pending property updates to ctx.out
                            c.put("buf", "out", V::S("PROPS".into()));
                            return Some(V::Null);
                        }
                        if fun == unmark {
                            return Some(V::Null);
                        }
                        if fun == refs_remove_fn {
                            return Some(V::B(true));
                        }
                        if fun == write_byte_fn {
                            let V::I(b) = args[1] else { panic!("byte") };
                            let cur = match c.map("buf", "out") {
                                V::S(s) => s,
                                _ => String::new(),
                            };
                            let next = if cur.is_empty() {
                                format!("B{b}")
                            } else {
                                format!("{cur},B{b}")
                            };
                            c.put("buf", "out", V::S(next));
                            return Some(V::Null);
                        }
                        if fun == write_int_fn {
                            let V::I(uid) = args[1] else { panic!("uid") };
                            let cur = match c.map("buf", "out") {
                                V::S(s) => s,
                                _ => String::new(),
                            };
                            c.put("buf", "out", V::S(format!("{cur},UID{uid}")));
                            return Some(V::Null);
                        }
                        if fun == flush_send {
                            let payload = match c.map("buf", "out") {
                                V::S(s) => s,
                                _ => String::new(),
                            };
                            if !payload.is_empty() {
                                let tgt = c.get(&args[0], h_target);
                                c.log.push(("send", vec![tgt, V::S(payload)]));
                                c.put("buf", "out", V::S(String::new()));
                            }
                            return Some(V::Null);
                        }
                        None
                    },
                    |_c, _slot, _args| V::B(true),
                );

                let clients: Vec<V> = (0..n_clients)
                    .map(|k| {
                        let cl = sim.c.obj(&[]);
                        sim.c.key_set(&cl, "name".into(), V::S(format!("c{k}")));
                        cl
                    })
                    .collect();
                let exclude = clients[0].clone();
                let prev_target = if preserve_target {
                    let pt = sim.c.obj(&[]);
                    sim.c.key_set(&pt, "name".into(), V::S("prev".into()));
                    pt
                } else {
                    V::Null
                };
                let clients_arr = sim.c.arr(a_len, a_raw, clients.clone());
                let refs_map = sim.c.obj(&[]);
                let ctx = sim.c.obj(&[(RefField(0), refs_map)]);
                let host = sim.c.obj(&[
                    (h_auth, V::B(true)),
                    (h_ctx, ctx),
                    (h_clients, clients_arr),
                    (h_late, V::B(false)),
                    (h_logger, V::Null),
                    (h_target, prev_target.clone()),
                ]);
                // Virtual NetworkSerializable: field 2 = __host, field 4 = __uid
                let obj = sim.c.obj(&[(RefField(2), host.clone()), (RefField(4), V::I(77))]);

                sim.run(unreg_fun, vec![host.clone(), obj, exclude.clone()]);

                let sends = sim.c.take("send");
                // First send MUST flush `PROPS` under `prev_target` before any targetClient = c!
                assert_eq!(sends.len(), n_clients, "n={n_clients}");
                assert_eq!(sends[0][0], prev_target);
                assert_eq!(sends[0][1], V::S("PROPS".into()));
                // Remaining sends: UNREGISTER (byte 3), UID77, EOM (byte 255) to each c != exclude.
                for (idx, cl) in clients.iter().skip(1).enumerate() {
                    assert_eq!(sends[1 + idx][0], *cl);
                    assert_eq!(sends[1 + idx][1], V::S("B3,UID77,B255".into()));
                }
                assert!(sends[1..].iter().all(|s| s[0] != exclude));
                assert_eq!(sim.c.get(&host, h_target), prev_target);
            }
        }
    }
}
