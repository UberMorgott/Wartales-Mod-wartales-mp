// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Co-op drop-in: a player who was not in the session can join a running game.
//
// Vanilla path (Game.hx): the host's in-game "reconnect lobby" is built by
// `Game.createLobby` (data isReconnect, maxPlayers 4), which only
// `ui.win.Pause.init` calls (`if (game.isAuth && game.get_isMulti())
// game.createLobby(() -> {})`, Pause.hx:132-133). A joiner's
// `LobbyMessage.Join` reaches `GameLobby.getServerID`, the closure set in
// createLobby's create callback (Game.hx:3058-3061):
//
//     if (game.isDisposed) return null;
//     var p = first state.players entry with p.user == user.id;
//     if (p == null) return null;          // <- every new player is denied
//     return game.options.multi.serverID;
//
// Past that gate everything already supports a new player (the hxbit Join
// handler creates an ent.Player for an unknown user, Game.startServer).
//
// Four edits:
//   E1 gameplayStart: on the host of a co-op game the reconnect lobby is
//      created right away (same call as Pause, after the same guards plus
//      `!get_isLocalP2P()`, whose branch reads Lobby.inst), so the join code
//      and the Steam invite exist without opening the Pause menu first.
//      createLobby itself returns early when the lobby exists / is pending.
//   E2 getServerID: an unknown user is admitted while
//      `state.players.length < maxPlayers` (the reconnect lobby's own cap,
//      read from createLobby); a full party keeps the vanilla refusal. The
//      admission is logged: `mp: drop-in: new player admitted <uid>`.
//   E3 the host's Join handler (Game.startServer): E2 answers in the lobby, the
//      player is only created once the guest has connected, so two guests
//      admitted together both got one; likewise a save player listed in
//      `playersRemoved` can return before `gameplayStart` after a drop-in
//      already took their seat. The active count is checked right before
//      creation (`dropInFull(game, client, false)`) and before binding a
//      matched player (`dropInFull(game, client, true)`, which lets active
//      non-removed players reconnect even at 4/4). A refused client gets the
//      `Join` message back - vanilla guests ignore it - and is stopped before
//      `set_ownerObject` / `sync` / `SyncDone` / `readyJoined`, so a refused
//      removed player stays in `playersRemoved`. Logged:
//      `mp: drop-in: party full, refused <uid>`.
//   E4 the guest's handler (Game.startClient): `Join` from the host closes the
//      connection (a stopped relay guest is not told, a direct one would retry
//      forever) and leaves to the title with the lobby-full text
//      (`dropInRefused(game)`).

use super::*;
use crate::asm::{push_fn, Asm, Regs, Snap};
use crate::diag::static_fn;
use crate::job_xp::str_global;
use crate::ready_start::plan_handler;
use hlbc::types::ValBool;

const LOG_TAG: &str = "mp: drop-in: new player admitted ";
const LOG_FULL: &str = "mp: drop-in: party full, refused ";
const LOG_REFUSED: &str = "mp: drop-in: the host's party is full, leaving";

type F = (RefField, RefType);

struct Plan {
    /// gameplayStart (function index).
    start_fi: usize,
    is_auth: RefField,
    is_multi: RefFun,
    is_local_p2p: RefFun,
    create_lobby: RefFun,
    noop: RefFun,
    noop_t: RefType,
    bool_t: RefType,
    void_t: RefType,
    /// getServerID closure (function index) and its deny tail `k`
    /// (`JNotNull p; Null r; Ret r`).
    gate_fi: usize,
    k: usize,
    /// The players array register and its `length` field, from the loop head.
    arr: Reg,
    len_f: RefField,
    user_id: RefField,
    max_players: i32,
    i32_t: RefType,
    str_t: RefType,
    str_add: RefFun,
    println: RefFun,
    seat: Seat,
}

/// The capacity check at the player's creation and removed-player bind (E3, E4).
struct Seat {
    /// The host's Join handler, the op right after `p.user == uid` matches
    /// (before `set_ownerObject`), the op that starts the creation, and its ClientWT.
    join_fi: usize,
    match_at: usize,
    create_at: usize,
    cwt: Reg,
    game_t: RefType,
    cwt_t: RefType,
    msg_t: RefType,
    player_t: RefType,
    raw_t: RefType,
    dyn_t: RefType,
    user_t: RefType,
    state: F,
    players: F,
    proxy_arr: F,
    options: F,
    multi: F,
    removed: F,
    arr_len: RefField,
    arr_arr: RefField,
    player_uid: RefField,
    contains: RefFun,
    get_user: RefFun,
    send: RefFun,
    stop: RefFun,
    /// NetworkMessage.Join, as tryConnectToServer's callback sends it.
    join_msg: RefGlobal,
    /// The guest's handler and the op its Join case enters.
    guest_fi: usize,
    guest_at: usize,
    guest_switch: usize,
    host: F,
    close: RefFun,
    exit: RefFun,
    err_t: RefType,
    err_text: RefFun,
    /// JoinError.LobbyFull, as GameLobby.onMessage denies a join.
    full: RefGlobal,
    dbg_file: usize,
}

/// The one closure over `Game` with `args` more arguments that Game.`method` makes.
fn game_closure(code: &Bytecode, game_t: RefType, name: &str, args: &[RefType]) -> Result<usize> {
    let mut hits = vec![];
    for op in &method(code, game_t, name)?.ops {
        let Opcode::InstanceClosure { fun, .. } = op else {
            continue;
        };
        if sig(code, *fun).is_ok_and(|(a, _)| a[..1] == [game_t] && a[1..] == *args) {
            hits.push(*fun);
        }
    }
    let [f] = hits[..] else {
        bail!("Game.{name}: {} callbacks, want 1", hits.len());
    };
    fun_index(code, f)
}

/// Method `name` as an object of class `t` runs it: its own or the nearest inherited.
fn inherited(code: &Bytecode, mut t: RefType, name: &str) -> Result<RefFun> {
    loop {
        match (proto(code, t, name), obj(code, t)?.super_) {
            (Ok(f), _) => return Ok(f),
            (Err(_), Some(up)) => t = up,
            (Err(e), None) => return Err(e),
        }
    }
}

fn plan_seat(code: &Bytecode, bool_t: RefType, void_t: RefType, user_id: RefField) -> Result<Seat> {
    let game_t = obj_type(code, "Game")?;
    let str_t = obj_type(code, "String")?;
    let nc_t = obj_type(code, "hxbit.NetworkClient")?;
    let cwt_t = obj_type(code, "lib.ClientWT")?;
    let user_t = obj_type(code, "mpman.User")?;
    let arr_t = obj_type(code, "hl.types.ArrayObj")?;
    let player_t = obj_type(code, "ent.BasePlayer")?;
    let dyn_t = prim_type(code, "dyn", |t| matches!(t, Type::Dyn))?;

    let (join_fi, msg_t) = plan_handler(code, game_t, nc_t)?;
    let h = &code.functions[join_fi];
    let in_world = method(code, game_t, "inWorld")?.findex;
    let sites: Vec<(usize, Reg)> = (1..h.ops.len().saturating_sub(6))
        .filter_map(|i| match &h.ops[i - 1..i + 7] {
            [Opcode::JTrue { .. }, Opcode::NullCheck { reg }, Opcode::EnumAlloc { dst: e, .. }, Opcode::SetEnumField {
                value: v0, src: g, ..
            }, Opcode::SetEnumField {
                value: v1, src: c, ..
            }, Opcode::InstanceClosure { obj, .. }, Opcode::InstanceClosure { dst: w, .. }, Opcode::Call2 { fun, arg1, .. }]
                if *reg == Reg(0)
                    && *g == Reg(0)
                    && [v0, v1, obj] == [e, e, e]
                    && *fun == in_world
                    && arg1 == w
                    && h.regs[c.0 as usize] == cwt_t =>
            {
                Some((i, *c))
            }
            _ => None,
        })
        .collect();
    let [(create_at, cwt)] = sites[..] else {
        bail!(
            "Join handler: {} player creations, want 1 (already patched?)",
            sites.len()
        );
    };
    if (0..h.ops.len()).any(|i| jump_targets(h, i).contains(&create_at)) {
        bail!("Join handler: a jump targets the player's creation");
    }

    let (player_uid, uid_t) = field(code, player_t, "user")?;
    let get_user = inherited(code, cwt_t, "get_user")?;
    let set_owner = inherited(code, cwt_t, "set_ownerObject")?;
    // `if (p.user == cwt.get_user().id) { ... set_ownerObject ... }`:
    // match_at is the op immediately after JNotEq, before set_ownerObject.
    let match_sites: Vec<usize> = (3..create_at)
        .filter_map(|j| {
            let Opcode::JNotEq { a, b, offset } = h.ops[j] else {
                return None;
            };
            let match_at = j + 1;
            let body_end = if offset > 0 {
                let [t] = jump_targets(h, j)[..] else {
                    return None;
                };
                if t > create_at {
                    return None;
                }
                t
            } else {
                create_at
            };
            if !h.ops[match_at..body_end]
                .iter()
                .any(|o| matches!(o, Opcode::Call2 { fun, .. } if *fun == set_owner))
            {
                return None;
            }
            let Opcode::Field {
                dst: cid,
                obj: u,
                field: f_uid,
            } = h.ops[j - 1]
            else {
                return None;
            };
            if f_uid != user_id || h.regs[u.0 as usize] != user_t || (cid != a && cid != b) {
                return None;
            }
            let pu = if cid == a { b } else { a };
            let k = if matches!(h.ops[j - 2], Opcode::NullCheck { reg } if reg == u) {
                j.checked_sub(3)?
            } else {
                j - 2
            };
            if !matches!(
                h.ops[k],
                Opcode::Call1 { dst, fun, arg0 }
                    if dst == u && fun == get_user && arg0 == cwt
            ) {
                return None;
            }
            let f_at = (k.saturating_sub(4)..k).rev().find(|&i| {
                !matches!(h.ops[i], Opcode::NullCheck { .. })
                    && !matches!(
                        h.ops[i],
                        Opcode::Mov { dst, .. } | Opcode::UnsafeCast { dst, .. } if dst != pu
                    )
            })?;
            let Opcode::Field {
                dst,
                obj: p,
                field: f_puid,
            } = h.ops[f_at]
            else {
                return None;
            };
            (dst == pu && f_puid == player_uid && is_sub(code, h.regs[p.0 as usize], player_t))
                .then_some(match_at)
        })
        .collect();
    let [match_at] = match_sites[..] else {
        bail!(
            "Join handler: {} p.user == uid matches, want 1",
            match_sites.len()
        );
    };
    if (0..h.ops.len()).any(|i| jump_targets(h, i).contains(&match_at)) {
        bail!("Join handler: a jump targets the matched-player bind");
    }

    let guest_fi = game_closure(code, game_t, "startClient", &[nc_t, msg_t])?;
    let g = &code.functions[guest_fi];
    let switches: Vec<(usize, usize)> = (0..g.ops.len())
        .filter_map(|i| match &g.ops[i] {
            Opcode::Switch { offsets, .. } if offsets.len() == 3 => {
                Some((i, i + 1 + offsets[0] as usize))
            }
            _ => None,
        })
        .collect();
    let [(guest_switch, guest_at)] = switches[..] else {
        bail!("client handler: {} switches, want 1", switches.len());
    };
    let entered: Vec<usize> = (0..g.ops.len())
        .filter(|&i| jump_targets(g, i).contains(&guest_at))
        .collect();
    if !matches!(g.ops[guest_at], Opcode::JAlways { .. })
        || !matches!(g.ops[guest_at - 1], Opcode::JAlways { .. })
        || entered != [guest_switch]
    {
        bail!("client handler: the Join case is not empty (already patched?)");
    }

    // The game never builds an argument-less enum value, it reads a global.
    let cb = &code.functions[game_closure(code, game_t, "tryConnectToServer", &[bool_t])?];
    let joins: Vec<RefGlobal> = cb
        .ops
        .iter()
        .filter_map(|o| match o {
            Opcode::GetGlobal { dst, global } if cb.regs[dst.0 as usize] == msg_t => Some(*global),
            _ => None,
        })
        .collect();
    let [join_msg] = joins[..] else {
        bail!("tryConnectToServer: {} messages sent, want 1", joins.len());
    };
    let deny = method(code, obj_type(code, "GameLobby")?, "onMessage")?;
    let denies: Vec<(RefGlobal, RefType)> = deny
        .ops
        .windows(2)
        .filter_map(|w| match w {
            [Opcode::GetGlobal { dst, global }, Opcode::MakeEnum { args, .. }]
                if args[..] == [*dst] =>
            {
                Some((*global, deny.regs[dst.0 as usize]))
            }
            _ => None,
        })
        .collect();
    let [(full, err_t)] = denies[..] else {
        bail!("GameLobby.onMessage: {} denials, want 1", denies.len());
    };

    let state = field(code, game_t, "state")?;
    let players = field(code, state.1, "players")?;
    let options = field(code, game_t, "options")?;
    let multi = field_of_virtual(code, options.1, "multi")?;
    let removed = field_of_virtual(code, multi.1, "playersRemoved")?;
    let host = field(code, game_t, "host")?;
    let (arr_arr, raw_t) = field(code, arr_t, "array")?;
    if removed.1 != arr_t || uid_t != str_t || !matches!(code.types[raw_t.0], Type::Array) {
        bail!("playersRemoved / BasePlayer.user / ArrayObj.array: unexpected types");
    }
    let seat = Seat {
        join_fi,
        match_at,
        create_at,
        cwt,
        game_t,
        cwt_t,
        msg_t,
        player_t,
        raw_t,
        dyn_t,
        user_t,
        state,
        players,
        proxy_arr: field(code, players.1, "array")?,
        options,
        multi,
        removed,
        arr_len: field(code, arr_t, "length")?.0,
        arr_arr,
        player_uid,
        contains: proto(code, arr_t, "contains")?,
        get_user,
        send: inherited(code, cwt_t, "sendMessage")?,
        stop: inherited(code, cwt_t, "stop")?,
        join_msg,
        guest_fi,
        guest_at,
        guest_switch,
        host,
        close: inherited(code, host.1, "close")?,
        exit: method(code, game_t, "exitToTitle")?.findex,
        err_t,
        err_text: static_fn(code, "$Lobby", "getErrorMessage")?.findex,
        full,
        dbg_file: debug_file(code, "src/Game.hx")?,
    };
    let takes = |f: RefFun, args: &[RefType], ret: RefType| -> Result<bool> {
        let (a, r) = sig(code, f)?;
        Ok(r == ret
            && a.len() == args.len()
            && args.iter().zip(&a).all(|(&t, &w)| is_sub(code, t, w)))
    };
    if !takes(seat.contains, &[arr_t, dyn_t], bool_t)?
        || !takes(seat.get_user, &[cwt_t], user_t)?
        || !takes(seat.send, &[cwt_t, dyn_t], void_t)?
        || !takes(seat.stop, &[cwt_t], void_t)?
        || !takes(seat.close, &[host.1], void_t)?
        || !takes(seat.exit, &[game_t, str_t], void_t)?
        || !takes(seat.err_text, &[err_t], str_t)?
    {
        bail!("Join refusal: a called function has an unexpected signature");
    }
    Ok(seat)
}

/// dropInFull(game, c, only_if_removed) -> bool: the party has no seat left for
/// c's player; c was told so and stopped. When `only_if_removed` is true, only
/// a user listed in `options.multi.playersRemoved` is checked so active players
/// always reconnect even at 4/4.
fn add_full(code: &mut Bytecode, p: &Plan) -> Result<RefFun> {
    let q = &p.seat;
    let arr_t = q.removed.1;
    let tag = str_global(code, p.str_t, LOG_FULL);
    let (zero, max) = (int_const(code, 0), int_const(code, p.max_players));
    let mut r = Regs(vec![q.game_t, q.cwt_t, p.bool_t]);
    let (game, c, only_if_removed) = (Reg(0), Reg(1), Reg(2));
    let (state, proxy, dyn_arr) = (r.r(q.state.1), r.r(q.players.1), r.r(q.proxy_arr.1));
    let (options, multi) = (r.r(q.options.1), r.r(q.multi.1));
    let (players, removed, raw) = (r.r(arr_t), r.r(arr_t), r.r(q.raw_t));
    let (i, n, len, d) = (r.r(p.i32_t), r.r(p.i32_t), r.r(p.i32_t), r.r(q.dyn_t));
    let (player, user) = (r.r(q.player_t), r.r(q.user_t));
    let (uid, text, msg) = (r.r(p.str_t), r.r(p.str_t), r.r(q.msg_t));
    let (b, v) = (r.r(p.bool_t), r.r(p.void_t));
    let get = |a: &mut Asm, dst: Reg, obj: Reg, field: RefField| {
        a.op(Opcode::NullCheck { reg: obj });
        a.op(Opcode::Field { dst, obj, field });
    };
    let mut a = Asm::new();
    a.op(Opcode::Null { dst: removed });
    get(&mut a, options, game, q.options.0);
    get(&mut a, multi, options, q.multi.0);
    a.jmp(
        Opcode::JNull {
            reg: multi,
            offset: 0,
        },
        "have_removed",
    );
    a.op(Opcode::Field {
        dst: removed,
        obj: multi,
        field: q.removed.0,
    });
    a.label("have_removed");
    a.jmp(
        Opcode::JFalse {
            cond: only_if_removed,
            offset: 0,
        },
        "count",
    );
    a.jmp(
        Opcode::JNull {
            reg: removed,
            offset: 0,
        },
        "allow",
    );
    a.call(user, q.get_user, &[c]);
    a.jmp(
        Opcode::JNull {
            reg: user,
            offset: 0,
        },
        "allow",
    );
    a.op(Opcode::Field {
        dst: uid,
        obj: user,
        field: p.user_id,
    });
    a.call(b, q.contains, &[removed, uid]);
    a.jmp(Opcode::JFalse { cond: b, offset: 0 }, "allow");
    a.label("count");
    get(&mut a, state, game, q.state.0);
    get(&mut a, proxy, state, q.players.0);
    get(&mut a, dyn_arr, proxy, q.proxy_arr.0);
    a.op(Opcode::SafeCast {
        dst: players,
        src: dyn_arr,
    });
    a.op(Opcode::NullCheck { reg: players });
    a.op(Opcode::Int { dst: i, ptr: zero });
    a.op(Opcode::Int { dst: n, ptr: zero });
    a.loop_head("next");
    a.op(Opcode::Field {
        dst: len,
        obj: players,
        field: q.arr_len,
    });
    a.jmp(
        Opcode::JSGte {
            a: i,
            b: len,
            offset: 0,
        },
        "counted",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: players,
        field: q.arr_arr,
    });
    a.op(Opcode::GetArray {
        dst: d,
        array: raw,
        index: i,
    });
    a.op(Opcode::UnsafeCast {
        dst: player,
        src: d,
    });
    a.op(Opcode::Incr { dst: i });
    a.jmp(
        Opcode::JNull {
            reg: player,
            offset: 0,
        },
        "next",
    );
    a.jmp(
        Opcode::JNull {
            reg: removed,
            offset: 0,
        },
        "seated",
    );
    a.op(Opcode::Field {
        dst: uid,
        obj: player,
        field: q.player_uid,
    });
    a.call(b, q.contains, &[removed, uid]);
    a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "next");
    a.label("seated");
    a.op(Opcode::Incr { dst: n });
    a.jmp(Opcode::JAlways { offset: 0 }, "next");
    a.label("counted");
    a.op(Opcode::Int { dst: len, ptr: max });
    a.jmp(
        Opcode::JSGte {
            a: n,
            b: len,
            offset: 0,
        },
        "full",
    );
    a.label("allow");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Ret { ret: b });
    a.label("full");
    a.op(Opcode::GetGlobal {
        dst: text,
        global: tag,
    });
    a.call(user, q.get_user, &[c]);
    get(&mut a, uid, user, p.user_id);
    a.call(text, p.str_add, &[text, uid]);
    a.call(v, p.println, &[text]);
    a.op(Opcode::GetGlobal {
        dst: msg,
        global: q.join_msg,
    });
    a.call(v, q.send, &[c, msg]);
    a.call(v, q.stop, &[c]);
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ret { ret: b });
    push_fn(
        code,
        vec![q.game_t, q.cwt_t, p.bool_t],
        p.bool_t,
        r.0,
        a.finish(),
        q.dbg_file,
    )
}

/// dropInRefused(game): the host's party is full; the guest leaves.
fn add_refused(code: &mut Bytecode, p: &Plan) -> Result<RefFun> {
    let q = &p.seat;
    let log = str_global(code, p.str_t, LOG_REFUSED);
    let mut r = Regs(vec![q.game_t]);
    let game = Reg(0);
    let (text, host) = (r.r(p.str_t), r.r(q.host.1));
    let (err, v) = (r.r(q.err_t), r.r(p.void_t));
    let mut a = Asm::new();
    a.op(Opcode::GetGlobal {
        dst: text,
        global: log,
    });
    a.call(v, p.println, &[text]);
    a.op(Opcode::NullCheck { reg: game });
    a.op(Opcode::Field {
        dst: host,
        obj: game,
        field: q.host.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: host,
            offset: 0,
        },
        "closed",
    );
    a.call(v, q.close, &[host]);
    a.label("closed");
    a.op(Opcode::GetGlobal {
        dst: err,
        global: q.full,
    });
    a.call(text, q.err_text, &[err]);
    a.call(v, q.exit, &[game, text]);
    a.op(Opcode::Ret { ret: v });
    push_fn(code, vec![q.game_t], p.void_t, r.0, a.finish(), q.dbg_file)
}

fn plan(code: &Bytecode) -> Result<Plan> {
    let game_t = obj_type(code, "Game")?;
    let bool_t = prim_type(code, "bool", |t| matches!(t, Type::Bool))?;
    let void_t = prim_type(code, "void", |t| matches!(t, Type::Void))?;
    let i32_t = prim_type(code, "i32", |t| matches!(t, Type::I32))?;
    let str_t = obj_type(code, "String")?;
    let (is_auth, t) = field(code, game_t, "isAuth")?;
    if t != bool_t {
        bail!("Game.isAuth is not a bool");
    }
    let is_multi = method(code, game_t, "get_isMulti")?.findex;
    if sig(code, is_multi)? != (vec![game_t], bool_t) {
        bail!("Game.get_isMulti is not (Game) -> bool");
    }
    let lp: Vec<RefFun> = code
        .functions
        .iter()
        .filter(|f| s(code, f.name) == "get_isLocalP2P")
        .map(|f| f.findex)
        .collect();
    let [is_local_p2p] = lp[..] else {
        bail!("{} get_isLocalP2P functions, want 1", lp.len());
    };
    if sig(code, is_local_p2p)? != (vec![], bool_t) {
        bail!("get_isLocalP2P is not () -> bool");
    }
    let cl = method(code, game_t, "createLobby")?;
    let create_lobby = cl.findex;
    let (cl_args, cl_ret) = sig(code, create_lobby)?;
    if cl_args.len() != 2 || cl_args[0] != game_t || cl_ret != void_t {
        bail!("Game.createLobby is not (Game, () -> void) -> void");
    }
    let noop_t = cl_args[1];
    let calls_is_local = cl
        .ops
        .iter()
        .any(|o| matches!(o, Opcode::Call0 { fun, .. } if *fun == is_local_p2p));
    if !calls_is_local {
        bail!("createLobby does not branch on get_isLocalP2P");
    }
    // maxPlayers of the reconnect lobby: `Int r = N; ToDyn d = r; DynSet o["maxPlayers"] = d`.
    let mp_s = string_index(code, "maxPlayers")?;
    let mut max = None;
    for w in cl.ops.windows(3) {
        if let [Opcode::Int { dst, ptr }, Opcode::ToDyn { dst: d, src }, Opcode::DynSet { field, src: v, .. }] =
            w
        {
            if src == dst && v == d && *field == mp_s {
                max = Some(code.ints[ptr.0]);
            }
        }
    }
    let max_players = max.context("createLobby: maxPlayers literal not found")?;
    if !(2..=8).contains(&max_players) {
        bail!("createLobby: maxPlayers {max_players} out of range");
    }

    // The no-op callback Pause passes: `StaticClosure c = noop; Call2 createLobby(game, c)`.
    let pause_t = obj_type(code, "ui.win.Pause")?;
    let pause = method(code, pause_t, "init")?;
    let sites: Vec<RefFun> = pause
        .ops
        .windows(2)
        .filter_map(|w| match w {
            [Opcode::StaticClosure { dst, fun }, Opcode::Call2 { fun: f, arg1, .. }]
                if *f == create_lobby && arg1 == dst =>
            {
                Some(*fun)
            }
            _ => None,
        })
        .collect();
    let [noop] = sites[..] else {
        bail!(
            "Pause.init: {} createLobby(noop) calls, want 1",
            sites.len()
        );
    };
    let nf = &code.functions[fun_index(code, noop)?];
    if nf.ops.len() != 1 || !matches!(nf.ops[0], Opcode::Ret { .. }) || nf.t != noop_t {
        bail!("Pause.init: the createLobby callback is not a no-op () -> void");
    }

    let start = method(code, game_t, "gameplayStart")?;
    if fun_args(code, start) != [game_t] || calls(start, create_lobby) {
        bail!("Game.gameplayStart: unexpected shape (already patched?)");
    }
    let start_fi = fun_index(code, start.findex)?;

    // getServerID: the closure stored into GameLobby.getServerID by the
    // create callback of createLobby.
    let user_t = obj_type(code, "mpman.User")?;
    let (user_id, t) = field(code, user_t, "id")?;
    if t != str_t {
        bail!("mpman.User.id is not a String");
    }
    let gl_t = obj_type(code, "GameLobby")?;
    let (gsid, _) = field(code, gl_t, "getServerID")?;
    let mut gates = vec![];
    for op in &cl.ops {
        let Opcode::InstanceClosure { fun, .. } = op else {
            continue;
        };
        let cb = &code.functions[fun_index(code, *fun)?];
        for w in cb.ops.windows(2) {
            if let [Opcode::InstanceClosure { dst, fun: g, .. }, Opcode::SetField { obj, field, src }] =
                w
            {
                if src == dst && *field == gsid && cb.regs[obj.0 as usize] == gl_t {
                    gates.push(*g);
                }
            }
        }
    }
    let [gate] = gates[..] else {
        bail!(
            "{} getServerID closures in createLobby's callback, want 1",
            gates.len()
        );
    };
    let gate_fi = fun_index(code, gate)?;
    let g = &code.functions[gate_fi];
    let (gargs, gret) = sig(code, gate)?;
    if gargs.len() != 2 || gargs[1] != user_t || gret != str_t {
        bail!("getServerID closure is not (env, mpman.User) -> String");
    }
    let rt = |r: Reg| g.regs[r.0 as usize];
    let tails: Vec<usize> = (0..g.ops.len().saturating_sub(2))
        .filter(|&k| {
            matches!(
                (&g.ops[k], &g.ops[k + 1], &g.ops[k + 2]),
                (Opcode::JNotNull { offset: 2, .. }, Opcode::Null { dst: a }, Opcode::Ret { ret: b })
                    if a == b
            )
        })
        .collect();
    let [k] = tails[..] else {
        bail!(
            "getServerID: {} deny tails, want 1 (already patched?)",
            tails.len()
        );
    };
    // The loop exit jumps to k: `Field len = arr.length; JSGte i >= len -> k`.
    let heads: Vec<(Reg, RefField)> = (1..k)
        .filter(|&i| jump_targets(g, i) == [k] && matches!(g.ops[i], Opcode::JSGte { .. }))
        .filter_map(|i| match (&g.ops[i - 1], &g.ops[i]) {
            (Opcode::Field { dst, obj, field }, Opcode::JSGte { b, .. }) if dst == b => {
                Some((*obj, *field))
            }
            _ => None,
        })
        .collect();
    let [(arr, len_f)] = heads[..] else {
        bail!(
            "getServerID: {} loop heads exiting to the deny tail, want 1",
            heads.len()
        );
    };
    if field_name(code, rt(arr), len_f) != Some("length") {
        bail!("getServerID: the loop bound is not array.length");
    }
    // The admitted value is options.multi.serverID.
    let reads_sid = g.ops[k + 3..].iter().any(|o| {
        matches!(o, Opcode::Field { obj, field, .. } if field_name(code, rt(*obj), *field) == Some("serverID"))
    });
    if !reads_sid {
        bail!("getServerID: no serverID read after the deny tail");
    }

    let str_add = static_fn(code, "$String", "__add__")?.findex;
    let println = static_fn(code, "$Sys", "println")?.findex;
    let dyn_t = prim_type(code, "dyn", |t| matches!(t, Type::Dyn))?;
    if sig(code, str_add)? != (vec![str_t, str_t], str_t)
        || sig(code, println)? != (vec![dyn_t], void_t)
    {
        bail!("String.__add__ / Sys.println: unexpected signatures");
    }
    Ok(Plan {
        start_fi,
        is_auth,
        is_multi,
        is_local_p2p,
        create_lobby,
        noop,
        noop_t,
        bool_t,
        void_t,
        gate_fi,
        k,
        arr,
        len_f,
        user_id,
        max_players,
        i32_t,
        str_t,
        str_add,
        println,
        seat: plan_seat(code, bool_t, void_t, user_id)?,
    })
}

fn apply(code: &mut Bytecode, p: &Plan) -> Result<()> {
    // The fallible part first: the edits below cannot fail.
    let full = add_full(code, p)?;
    let refused = add_refused(code, p)?;
    let q = &p.seat;

    // E3: higher index first so match_at stays valid.
    //   create_at: if (dropInFull(this, client, false)) return;
    //   match_at:  if (dropInFull(this, client, true)) return;
    let f = &mut code.functions[q.join_fi];
    let b = new_reg(f, p.bool_t);
    let flag = new_reg(f, p.bool_t);
    let v = new_reg(f, p.void_t);
    let guard = |only_if_removed: bool| {
        vec![
            Opcode::Bool {
                dst: flag,
                value: ValBool(only_if_removed),
            },
            Opcode::Call3 {
                dst: b,
                fun: full,
                arg0: Reg(0),
                arg1: q.cwt,
                arg2: flag,
            },
            Opcode::JFalse { cond: b, offset: 1 },
            Opcode::Ret { ret: v },
        ]
    };
    insert_ops(f, q.create_at, guard(false));
    insert_ops(f, q.match_at, guard(true));
    eprintln!(
        "patched drop-in fn@{} ops {}/{}: no player is created or restored past {} (dropInFull fn@{})",
        f.findex.0, q.match_at, q.create_at, p.max_players, full.0
    );

    // E4: the client's empty Join case calls dropInRefused(this).
    let f = &mut code.functions[q.guest_fi];
    let v = new_reg(f, p.void_t);
    insert_ops(
        f,
        q.guest_at,
        vec![Opcode::Call1 {
            dst: v,
            fun: refused,
            arg0: Reg(0),
        }],
    );
    // insert_ops moved the case past the call: point it at the call.
    if let Opcode::Switch { offsets, .. } = &mut f.ops[q.guest_switch] {
        offsets[0] -= 1;
    }
    eprintln!(
        "patched drop-in fn@{} op {}: a guest refused at the join leaves (dropInRefused fn@{})",
        f.findex.0, q.guest_at, refused.0
    );

    // E1: if (isAuth && get_isMulti() && !get_isLocalP2P()) createLobby(noop);
    let max = int_const(code, p.max_players);
    let tag = str_global(code, p.str_t, LOG_TAG);
    let f = &mut code.functions[p.start_fi];
    let b = new_reg(f, p.bool_t);
    let c = new_reg(f, p.noop_t);
    let v = new_reg(f, p.void_t);
    let this = Reg(0);
    insert_ops(
        f,
        0,
        vec![
            Opcode::GetThis {
                dst: b,
                field: p.is_auth,
            },
            Opcode::JFalse { cond: b, offset: 6 },
            Opcode::Call1 {
                dst: b,
                fun: p.is_multi,
                arg0: this,
            },
            Opcode::JFalse { cond: b, offset: 4 },
            Opcode::Call0 {
                dst: b,
                fun: p.is_local_p2p,
            },
            Opcode::JTrue { cond: b, offset: 2 },
            Opcode::StaticClosure {
                dst: c,
                fun: p.noop,
            },
            Opcode::Call2 {
                dst: v,
                fun: p.create_lobby,
                arg0: this,
                arg1: c,
            },
        ],
    );
    eprintln!(
        "patched drop-in fn@{} (gameplayStart): co-op host creates the reconnect lobby at start",
        f.findex.0
    );

    // E2: deny tail `JNotNull p -> ok; Null r; Ret r` gains, before `Null r`:
    //   if (arr.length < max) { println(tag + user.id); goto ok; }
    let f = &mut code.functions[p.gate_fi];
    let len = new_reg(f, p.i32_t);
    let cap = new_reg(f, p.i32_t);
    let msg = new_reg(f, p.str_t);
    let uid = new_reg(f, p.str_t);
    let v = new_reg(f, p.void_t);
    let user = Reg(1);
    // After insertion: k JNotNull -> k+13; k+1..k+3 load; k+4 JSGte -> k+11
    // (vanilla `Null r; Ret r`); k+5..k+9 log; k+10 JAlways -> k+13 (serverID).
    let ops = vec![
        Opcode::NullCheck { reg: p.arr },
        Opcode::Field {
            dst: len,
            obj: p.arr,
            field: p.len_f,
        },
        Opcode::Int { dst: cap, ptr: max },
        Opcode::JSGte {
            a: len,
            b: cap,
            offset: 6,
        },
        Opcode::GetGlobal {
            dst: msg,
            global: tag,
        },
        Opcode::NullCheck { reg: user },
        Opcode::Field {
            dst: uid,
            obj: user,
            field: p.user_id,
        },
        Opcode::Call2 {
            dst: msg,
            fun: p.str_add,
            arg0: msg,
            arg1: uid,
        },
        Opcode::Call1 {
            dst: v,
            fun: p.println,
            arg0: msg,
        },
        // jumps over the original `Null r; Ret r` to the serverID read
        Opcode::JAlways { offset: 2 },
    ];
    let n = ops.len();
    insert_ops(f, p.k + 1, ops);
    debug_assert_eq!(jump_targets(f, p.k + n), vec![p.k + n + 3]);
    eprintln!(
        "patched drop-in fn@{} (getServerID): a new player is admitted while players < {}",
        f.findex.0, p.max_players
    );
    Ok(())
}

/// Lets a new player drop into a running co-op game, or leaves `code`
/// untouched and logs why.
pub(crate) fn patch_drop_in(code: &mut Bytecode) {
    let snap = Snap::take(code);
    if let Err(e) = plan(code).and_then(|p| apply(code, &p)) {
        snap.restore(code);
        crate::skipped(format!("drop-in skipped: {e:#}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Core, Sim, V};

    /// Both installed images (absent ones are skipped).
    fn images() -> Vec<Vec<u8>> {
        [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"]
            .iter()
            .filter_map(|p| std::fs::read(p).ok())
            .collect()
    }

    /// Runs the host's Join handler for each of `joins` in turn on a game with
    /// `players` and optional `playersRemoved` list; returns the resulting
    /// player uids, remaining `playersRemoved` uids, and event log:
    /// "synced" (client), "sent" (SyncDone), "refused" (Join), "stop" (client).
    fn host_joins(
        code: &Bytecode,
        orig: &Bytecode,
        started: bool,
        players: &[&str],
        removed: Option<&[&str]>,
        joins: &[&str],
    ) -> (Vec<String>, Vec<String>, Vec<(&'static str, String)>) {
        let q = plan(orig).expect("plan").seat;
        let fld = |t: RefType, f: &str| field(orig, t, f).unwrap().0;
        let game_t = q.game_t;
        let arr_t = q.removed.1;
        let handler = orig.functions[q.join_fi].findex;
        let in_world = method(orig, game_t, "inWorld").unwrap().findex;
        let push = proto(orig, arr_t, "push").unwrap();
        let remove = proto(orig, arr_t, "remove").unwrap();
        let base_check = method(orig, obj_type(orig, "hl.BaseType").unwrap(), "check")
            .unwrap()
            .findex;
        let start_fi =
            fun_index(orig, method(orig, game_t, "startServer").unwrap().findex).unwrap();
        let reset_fn = match code.functions[start_fi].ops[0] {
            Opcode::Call0 { fun, .. }
                if fun_index(code, fun).is_ok_and(|fi| fi >= orig.functions.len()) =>
            {
                Some(fun)
            }
            _ => None,
        };
        let (arr_alloc, arr_wrap) = reset_fn
            .map(|fun| {
                let rf = &code.functions[fun_index(code, fun).unwrap()];
                let alloc = rf.ops.iter().find_map(|o| match o {
                    Opcode::Call2 { fun, .. } => Some(*fun),
                    _ => None,
                });
                let wrap = rf.ops.iter().find_map(|o| match o {
                    Opcode::Call1 { fun, .. } => Some(*fun),
                    _ => None,
                });
                (alloc, wrap)
            })
            .unwrap_or((None, None));
        let user_id = fld(q.user_t, "id");
        let uid_of = |c: &Core, v: &V| match c.map("uid", &format!("{v:?}")) {
            V::S(x) => x,
            o => panic!("uid of {v:?}: {o:?}"),
        };
        let stub = |c: &mut Core, f: RefFun, a: &[V]| {
            if f == in_world {
                // The closure's env is `{game, client}`: its body makes the
                // client's ent.Player and pushes it to state.players.
                let V::Clo(_, inner) = &a[1] else { panic!() };
                let env = match &**inner {
                    V::Clo(_, env) => (**env).clone(),
                    env => env.clone(),
                };
                let uid = V::S(uid_of(c, &c.key_get(&env, "e1")));
                let p = c.obj(&[(q.player_uid, uid)]);
                let arr = c.map("game", "players");
                let V::I(n) = c.get(&arr, q.arr_len) else {
                    panic!()
                };
                let raw = c.get(&arr, q.arr_arr);
                c.key_set(&raw, format!("i{n}"), p);
                c.set(&arr, q.arr_len, V::I(n + 1));
                return Some(V::Null);
            }
            if f == q.get_user {
                let id = V::S(uid_of(c, &a[0]));
                return Some(c.obj(&[(user_id, id)]));
            }
            if f == q.contains {
                let (V::I(n), raw) = (c.get(&a[0], q.arr_len), c.get(&a[0], q.arr_arr)) else {
                    panic!()
                };
                let hit = (0..n).any(|i| c.key_get(&raw, &format!("i{i}")) == a[1]);
                return Some(V::B(hit));
            }
            if f == push {
                let (V::I(n), raw) = (c.get(&a[0], q.arr_len), c.get(&a[0], q.arr_arr)) else {
                    panic!()
                };
                c.key_set(&raw, format!("i{n}"), a[1].clone());
                c.set(&a[0], q.arr_len, V::I(n + 1));
                return Some(V::I(n + 1));
            }
            if f == remove {
                let (V::I(n), raw) = (c.get(&a[0], q.arr_len), c.get(&a[0], q.arr_arr)) else {
                    panic!()
                };
                if let Some(pos) = (0..n).position(|i| c.key_get(&raw, &format!("i{i}")) == a[1]) {
                    for i in pos as i32..n - 1 {
                        let next = c.key_get(&raw, &format!("i{}", i + 1));
                        c.key_set(&raw, format!("i{i}"), next);
                    }
                    c.key_set(&raw, format!("i{}", n - 1), V::Null);
                    c.set(&a[0], q.arr_len, V::I(n - 1));
                    return Some(V::B(true));
                }
                return Some(V::B(false));
            }
            if f == base_check {
                return Some(V::B(true));
            }
            if Some(f) == arr_alloc {
                return Some(V::Null);
            }
            if Some(f) == arr_wrap {
                return Some(c.arr(q.arr_len, q.arr_arr, vec![]));
            }
            if f == q.send {
                let tag = if a[1] == V::S("Join".into()) {
                    "refused"
                } else {
                    "sent"
                };
                c.log.push((tag, a.to_vec()));
                return Some(V::Null);
            }
            if f == q.stop {
                c.log.push(("stop", a.to_vec()));
                return Some(V::Null);
            }
            match fname(orig, f) {
                "sync" => {
                    c.log.push(("synced", a.to_vec()));
                    Some(V::Null)
                }
                "downcast" => Some(a[1].clone()),
                "string" | "__add__" => Some(V::S(String::new())),
                "println" | "__constructor__" | "set_ownerObject" | "set_name"
                | "set_backupFiles" | "set_backupData" => Some(V::Null),
                _ => None,
            }
        };
        let mut sim = Sim::new(code, orig.functions.len(), stub, |_, _, _| V::Null);
        let c = &mut sim.c;
        let who = |c: &mut Core, uids: &[&str]| -> Vec<V> {
            uids.iter()
                .map(|u| c.obj(&[(q.player_uid, V::S(u.to_string()))]))
                .collect()
        };
        let items = who(c, players);
        let arr = c.arr(q.arr_len, q.arr_arr, items);
        c.put("game", "players", arr.clone());
        let gone = removed.map(|r| {
            let items = r.iter().map(|u| V::S(u.to_string())).collect();
            c.arr(q.arr_len, q.arr_arr, items)
        });
        let multi = c.obj(&[(q.removed.0, gone.clone().unwrap_or(V::Null))]);
        let options = c.obj(&[(q.multi.0, multi)]);
        let proxy = c.obj(&[(q.proxy_arr.0, arr.clone())]);
        let state = c.obj(&[(q.players.0, proxy)]);
        let clients = c.arr(q.arr_len, q.arr_arr, vec![]);
        let host = c.obj(&[(fld(q.host.1, "clients"), clients)]);
        let game = c.obj(&[
            (q.state.0, state),
            (q.options.0, options),
            (q.host.0, host),
            (fld(game_t, "isAuth"), V::B(true)),
            (fld(game_t, "hasGameplayStarted"), V::B(started)),
        ]);
        // haxe.Log.trace, called right after the sync.
        let log_g = orig.functions[q.join_fi]
            .ops
            .iter()
            .find_map(|o| match o {
                Opcode::GetGlobal { dst, global }
                    if orig.functions[q.join_fi].regs[dst.0 as usize] == orig.globals[global.0]
                        && obj_type(orig, "haxe.$Log")
                            .is_ok_and(|t| t == orig.globals[global.0]) =>
                {
                    Some(*global)
                }
                _ => None,
            })
            .expect("haxe.Log");
        let println = static_fn(orig, "$Sys", "println").unwrap().findex;
        let trace = fld(orig.globals[log_g.0], "trace");
        let log = c.obj(&[(trace, V::Fun(println))]);
        c.globals.insert(log_g.0, log);
        c.globals.insert(q.join_msg.0, V::S("Join".into()));
        if let Some(fun) = reset_fn {
            sim.run(fun, vec![]);
        }
        for uid in joins {
            let client = sim.c.obj(&[]);
            sim.c
                .put("uid", &format!("{client:?}"), V::S(uid.to_string()));
            let join = sim.c.enm(0, vec![]);
            sim.run(handler, vec![game.clone(), client, join]);
        }
        let c = &mut sim.c;
        let events = std::mem::take(&mut c.log)
            .into_iter()
            .map(|(k, a)| (k, uid_of(c, &a[0])))
            .collect();
        let V::I(n) = c.get(&arr, q.arr_len) else {
            panic!()
        };
        let raw = c.get(&arr, q.arr_arr);
        let uids = (0..n)
            .map(|i| {
                let p = c.key_get(&raw, &format!("i{i}"));
                match c.get(&p, q.player_uid) {
                    V::S(u) => u,
                    o => panic!("{o:?}"),
                }
            })
            .collect();
        let rem_uids = gone
            .map(|g| {
                let V::I(rn) = c.get(&g, q.arr_len) else {
                    panic!()
                };
                let rraw = c.get(&g, q.arr_arr);
                (0..rn)
                    .map(|i| match c.key_get(&rraw, &format!("i{i}")) {
                        V::S(u) => u,
                        o => panic!("{o:?}"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        (uids, rem_uids, events)
    }

    /// Two users admitted by the lobby into a party of three: the first gets
    /// the last seat, the second is told, stopped and gets no player. A user
    /// with a player is bound and synced even when the party is full, and a
    /// save player who is about to be removed holds no seat.
    #[test]
    fn a_fifth_player_is_not_created() {
        for image in images() {
            let orig = read(&image);
            let mut code = read(&image);
            patch_drop_in(&mut code);
            let ev = |v: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
                v.iter().map(|(k, u)| (*k, u.to_string())).collect()
            };
            let (uids, _, log) =
                host_joins(&code, &orig, true, &["h", "a", "b"], Some(&[]), &["c", "d"]);
            assert_eq!(uids, ["h", "a", "b", "c"]);
            assert_eq!(
                log,
                ev(&[
                    ("synced", "c"),
                    ("sent", "c"),
                    ("refused", "d"),
                    ("stop", "d"),
                ])
            );
            let full = ["h", "a", "b", "c"];
            let (uids, _, log) = host_joins(&code, &orig, true, &full, None, &["b"]);
            assert_eq!(uids, full);
            assert_eq!(log, ev(&[("synced", "b"), ("sent", "b")]));

            // A reload: x is absent, d (not in this save) takes the seat, e not.
            let save = ["h", "a", "b", "x"];
            let (uids, _, log) = host_joins(&code, &orig, false, &save, Some(&["x"]), &["d", "e"]);
            assert_eq!(uids, ["h", "a", "b", "x", "d"]);
            assert_eq!(log.last().unwrap(), &("stop", "e".to_string()));
        }
    }

    /// A save player in `playersRemoved` who returns before `gameplayStart`
    /// cannot push the party past 4 once another player took their seat, while
    /// returning with a free seat or reconnecting as an active player at 4/4
    /// still works.
    #[test]
    fn a_removed_player_cannot_exceed_four() {
        for image in images() {
            let orig = read(&image);
            let mut code = read(&image);
            crate::ready_start::patch_ready_start(&mut code);
            patch_drop_in(&mut code);
            let ev = |v: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
                v.iter().map(|(k, u)| (*k, u.to_string())).collect()
            };
            let save = ["h", "a", "b", "x"];

            // d takes the 4th active seat; returning x is refused before sync /
            // readyJoined, so x stays in playersRemoved for removingPlayers.
            let (uids, rem, log) =
                host_joins(&code, &orig, false, &save, Some(&["x"]), &["d", "x"]);
            assert_eq!(uids, ["h", "a", "b", "x", "d"]);
            assert_eq!(rem, ["x"]);
            assert_eq!(
                log,
                ev(&[
                    ("synced", "d"),
                    ("sent", "d"),
                    ("refused", "x"),
                    ("stop", "x"),
                ])
            );

            // Legitimate return of x while n = 3 < 4 still works (and clears x
            // from playersRemoved).
            let (uids, rem, log) = host_joins(&code, &orig, false, &save, Some(&["x"]), &["x"]);
            assert_eq!(uids, save);
            assert!(rem.is_empty());
            assert_eq!(log, ev(&[("synced", "x"), ("sent", "x")]));

            // Active player b reconnecting at 4/4 still works.
            let (uids, rem, log) =
                host_joins(&code, &orig, false, &save, Some(&["x"]), &["d", "b"]);
            assert_eq!(uids, ["h", "a", "b", "x", "d"]);
            assert_eq!(rem, ["x"]);
            assert_eq!(
                log,
                ev(&[
                    ("synced", "d"),
                    ("sent", "d"),
                    ("synced", "b"),
                    ("sent", "b"),
                ])
            );
        }
    }

    /// The guest handler: `Join` from the host closes the connection and leaves
    /// with the lobby-full text; SyncDone and ReadyToStart do what they did.
    #[test]
    fn a_refused_guest_leaves() {
        for image in images() {
            let orig = read(&image);
            let mut code = read(&image);
            patch_drop_in(&mut code);
            let q = plan(&orig).expect("plan").seat;
            let handler = orig.functions[q.guest_fi].findex;
            for (msg, want) in [
                (0, &["close", "exit"][..]),
                (1, &["start", "send"]),
                (2, &["gameplayStart"]),
            ] {
                let stub = |c: &mut Core, f: RefFun, a: &[V]| {
                    let what = match f {
                        _ if f == q.close => "close",
                        _ if f == q.exit => "exit",
                        _ if f == q.err_text => return Some(V::S(format!("{:?}", a[0]))),
                        _ if f == q.get_user => return Some(c.obj(&[])),
                        _ => match fname(&orig, f) {
                            "start" => "start",
                            "gameplayStart" => "gameplayStart",
                            "sendMessage" => "send",
                            "downcast" => return Some(a[1].clone()),
                            "string" | "__add__" => return Some(V::S(String::new())),
                            "println" => return Some(V::Null),
                            _ => return None,
                        },
                    };
                    c.log.push((what, a.to_vec()));
                    Some(V::Null)
                };
                let mut sim = Sim::new(&code, orig.functions.len(), stub, |_, _, _| V::Null);
                sim.c.globals.insert(q.full.0, V::I(77));
                let host = sim.c.obj(&[]);
                let game = sim.c.obj(&[(q.host.0, host)]);
                let client = sim.c.obj(&[]);
                let m = sim.c.enm(msg, vec![]);
                sim.run(handler, vec![game.clone(), client, m]);
                let did: Vec<&str> = sim.c.log.iter().map(|(k, _)| *k).collect();
                assert_eq!(did, want, "message {msg}");
                if msg == 0 {
                    let exit = sim.c.take("exit");
                    assert_eq!(exit[0], [game, V::S(format!("{:?}", V::I(77)))]);
                }
            }
        }
    }

    #[test]
    fn patches_installed_game() {
        images().iter().for_each(|i| patches_image(i));
    }

    fn patches_image(image: &[u8]) {
        let orig = read(image);
        let p = plan(&orig).expect("plan");
        assert_eq!(p.max_players, 4);
        let mut code = read(image);
        patch_drop_in(&mut code);
        let back = read(&write(&code));

        let changed: Vec<usize> = orig
            .functions
            .iter()
            .zip(&back.functions)
            .enumerate()
            .filter(|(_, (a, b))| !same(a, b))
            .map(|(i, _)| i)
            .collect();
        let q = &p.seat;
        let mut want = vec![p.start_fi, p.gate_fi, q.join_fi, q.guest_fi];
        want.sort();
        assert_eq!(changed, want);
        assert_eq!(back.functions.len(), orig.functions.len() + 2);
        for f in &back.functions[orig.functions.len()..] {
            check_flow(f);
            check_types(&back, f, 0..f.ops.len());
            assert!(unreachable_ops(f).is_empty());
            assert!(overlapping_loops(f).is_empty());
            assert!(uninit_catch_regs(&back, f).is_empty());
        }

        let (a, b) = (&orig.functions[q.join_fi], &back.functions[q.join_fi]);
        assert!(q.match_at < q.create_at);
        assert_eq!(b.ops.len(), a.ops.len() + 8);
        let map = |t: usize| {
            if t < q.match_at {
                t
            } else if t < q.create_at {
                t + 4
            } else {
                t + 8
            }
        };
        for i in 0..a.ops.len() {
            let tb: Vec<usize> = jump_targets(a, i).into_iter().map(map).collect();
            assert_eq!(jump_targets(b, map(i)), tb, "fn@{} op {i}", a.findex.0);
            if tb.is_empty() {
                assert_eq!(format!("{:?}", b.ops[map(i)]), format!("{:?}", a.ops[i]));
            }
        }
        assert_eq!(b.regs[..a.regs.len()], a.regs[..]);
        check_flow(b);
        check_types(&back, b, q.match_at..q.match_at + 4);
        check_types(&back, b, q.create_at + 4..q.create_at + 8);
        assert!(overlapping_loops(b).is_empty());
        assert!(uninit_catch_regs(&back, b).is_empty());
        assert!(crate::jit_names::offending(&back).is_empty());
        let (a, b) = (&orig.functions[q.guest_fi], &back.functions[q.guest_fi]);
        assert_eq!(b.ops.len(), a.ops.len() + 1);
        check_flow(b);
        check_types(&back, b, q.guest_at..q.guest_at + 1);
        // Only the Join case enters the call.
        let to_call = |i: &usize| jump_targets(b, *i).contains(&q.guest_at);
        let from: Vec<usize> = (0..b.ops.len()).filter(to_call).collect();
        assert_eq!(from, [q.guest_switch]);
        for f in [q.join_fi, q.guest_fi] {
            let dead = |c: &Bytecode| unreachable_ops(&c.functions[f]).len();
            assert_eq!(dead(&orig), dead(&back));
        }

        let (a, b) = (&orig.functions[p.start_fi], &back.functions[p.start_fi]);
        shifted(a, b, 0, 8);
        check_flow(b);
        check_types(&back, b, 0..8);
        assert_eq!(jump_targets(b, 1), vec![8]);
        assert_eq!(jump_targets(b, 3), vec![8]);
        assert_eq!(jump_targets(b, 5), vec![8]);

        let (a, b) = (&orig.functions[p.gate_fi], &back.functions[p.gate_fi]);
        let k = p.k;
        shifted(a, b, k + 1, 10);
        check_flow(b);
        check_types(&back, b, k..k + 14);
        // full party: falls to the vanilla `Null; Ret`
        assert_eq!(jump_targets(b, k + 4), vec![k + 11]);
        assert!(matches!(b.ops[k + 11], Opcode::Null { .. }));
        assert!(matches!(b.ops[k + 12], Opcode::Ret { .. }));
        // admitted: same target as a found player
        assert_eq!(jump_targets(b, k + 10), jump_targets(b, k));

        // A second pass refuses (already patched) and changes nothing.
        let patched = write(&code);
        let mut again = read(&patched);
        assert!(plan(&again).is_err());
        patch_drop_in(&mut again);
        assert!(write(&again) == patched);
    }

    /// A changed deny tail refuses the whole pass.
    #[test]
    fn refuses_unknown_shape() {
        let Some(image) = game() else { return };
        let p = plan(&read(&image)).expect("plan");
        let mut code = read(&image);
        code.functions[p.gate_fi].ops[p.k + 1] = Opcode::Nop;
        let before = write(&code);
        assert!(plan(&code).is_err());
        patch_drop_in(&mut code);
        assert!(write(&code) == before);
    }
}
