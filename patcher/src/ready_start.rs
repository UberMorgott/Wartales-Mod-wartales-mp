// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// A co-op load starts promptly when a player leaves or never connects, and
// never starts a client that has not finished joining and loading.
//
// Vanilla (Wartales v1.0.49946+):
//   Game.startServer sets `playersReady = []` (Array<String> of user IDs), its
//   callback sets `serverStartTime = appTime()`, calls `start()`, and starts
//   gameplay directly if `options.multi.playerCount == 1`.
//   host.onMessage (ReadyToStart):
//     if (hasGameplayStarted) client.sendMessage(ReadyToStart); // late joiner
//     else {
//       var uid = client.get_user().id;
//       if (!playersReady.contains(uid)) playersReady.push(uid);
//       checkPlayersReady();
//     }
//   Game.checkPlayersReady() (also called every frame in Game.update when
//   `isAuth && isMulti && !hasGameplayStarted`):
//     for (p in state.players) {
//       if (p == me) continue;
//       if (playersRemoved != null && playersRemoved.contains(p.user)) continue;
//       if (playersReady.contains(p.user)) continue;
//       if (host.isConnected(p) || appTime() < serverStartTime + 120) return;
//     }
//     gameplayStart();
//     for (c in host.clients) c.sendMessage(ReadyToStart);
//
// Remaining vanilla bugs fixed by this pass (host only):
//
// 1. Dropped / absent players wait 120 s: a player who connected and dropped
//    before ReadyToStart (crash, barrier JOIN_CAP) should stop holding the
//    start immediately; a save player who never connects gets WAIT_ABSENT (15 s)
//    once every connected client has joined and sent ReadyToStart.
// 2. Stale ready UID on reconnect: vanilla never removes a user's UID from
//    `playersReady` when that user reconnects on a new connection before
//    gameplay starts, so the broadcast starts the still-loading connection.
// 3. Unsynced Join in host.clients: a client whose Join has not finished yet
//    (still connecting, or parked by barrier::joinGate) has no player in
//    state.players (or no ownerObject yet, so host.isConnected(p) is false);
//    vanilla can start gameplay and broadcast ReadyToStart to it before its
//    SyncDone. The `playerCount == 1` fast path in startServer's callback also
//    bypasses checkPlayersReady.
// 4. Host reloads rebuild `options.multi` without `playersRemoved`, losing the
//    lobby's absent-player list (affecting both checkPlayersReady and
//    gameplayStart's removingPlayers).
//    A listed player who joins after all is taken off that list once their Join
//    is done, drop-ins into the running game included: they have an ent.Player
//    again, and the next reload's removingPlayers would give its units and items
//    to the host and delete it. The list lives in memory only (Game.options.multi
//    and our cache; no save holds it), so no save carries a stale entry.
// 5. Game.update gates checkPlayersReady on `isMulti` (which can skip a
//    1-player host session) and can run before `start()` finishes.
//
// Hooks:
//   Game.startServer (op 0):       readyReset()
//   startServer callback:          readyHostLoaded(this) after Game.start();
//                                  `playerCount == 1` gameplayStart -> checkPlayersReady
//   Game.update (op 0):            readyTick(this)
//   host.onMessage (Join):         readyJoined(this, client) right after SyncDone send
//   host.onMessage (ReadyToStart): if (!readyMark(this, client)) return
//   Game.checkPlayersReady:
//     op 0:                        if (!readyPrep(this)) return
//     timeout branch (not conn):   if (readySkip(this, p.user)) continue else return
//     before gameplayStart:        if (readyHold(this)) return
//     broadcast loop (per client): if (!readySendTo(c)) continue
//
// Validated before editing; a mismatch skips the pass (logged).

use super::*;
use crate::asm::{push_fn, Asm, Regs, Snap};
use crate::job_xp::{const_str, str_global};
use hlbc::types::{RefGlobal, RefInt, ValBool};

const LOG_FORCED: &str = "mp: ready: a player who left is no longer waited for: ";
const LOG_HOLD: &str = "mp: ready: start held: a connected player has not joined yet";
const LOG_REPLAY: &str = "mp: ready: every connected player joined, the held start goes ahead";
const LOG_ABSENT: &str = "mp: ready: a player who never connected is no longer waited for: ";
/// Seconds every connected player has been ready before a save player who
/// never connected stops holding the start.
const WAIT_ABSENT: f64 = 15.0;

type F = (RefField, RefType);

/// `new hl.types.ArrayObj()` as the game writes it: alloc_array(type, 0) wrapped.
struct NewArr {
    ty: RefType,
    type_t: RefType,
    raw_t: RefType,
    cast_t: RefType,
    alloc: RefFun,
    wrap: RefFun,
    zero: RefInt,
}

struct Plan {
    void_t: RefType,
    bool_t: RefType,
    i32_t: RefType,
    f64_t: RefType,
    dyn_t: RefType,
    str_t: RefType,
    game_t: RefType,
    nc_t: RefType,
    arr_t: RefType,
    cwt_t: RefType,
    cwt_cls: RefGlobal,
    check: RefFun,
    get_user: RefFun,
    user_t: RefType,
    user_id: RefField,
    player_user: RefField,
    sys_time: RefFun,
    game_auth: RefField,
    game_started: RefField,
    game_reloading: RefField,
    game_ready: RefField,
    game_host: F,
    host_clients: RefField,
    game_state: F,
    game_options: F,
    opt_multi: F,
    multi_removed: F,
    arr_len: RefField,
    arr_raw: F,
    contains: RefFun,
    push: RefFun,
    remove: RefFun,
    println: RefFun,
    str_add: RefFun,
    new_arr: NewArr,
    check_ready: RefFun,
    /// Game.dispose
    dispose_fi: usize,
    /// Game.gameOver's backup-restart closure, op right after `new_opt.multi = new_multi`
    gameover_fi: usize,
    gameover_at: usize,
    gameover_game: Reg,
    gameover_multi: Reg,
    /// Game.startServer
    start_fi: usize,
    /// startServer callback (sets serverStartTime, calls Game.start)
    cb_fi: usize,
    /// Op after `Game.start(this)` in cb_fi
    cb_after_start: usize,
    /// The `playerCount == 1` `gameplayStart(this)` call in cb_fi
    cb_gp_at: usize,
    /// Game.update
    update_fi: usize,
    /// host.onMessage closure
    join_fi: usize,
    /// Op right after `sendMessage(SyncDone)` in Join case
    join_done_at: usize,
    /// The JFalse on hasGameplayStarted that enters the ReadyToStart branch
    branch_jump: usize,
    /// First op of the ReadyToStart branch
    branch_at: usize,
    /// Game.checkPlayersReady
    check_fi: usize,
    /// The `ent.BasePlayer` loop register in checkPlayersReady
    check_player_reg: Reg,
    /// Start of the 5-op `appTime() < serverStartTime + 120` check in checkPlayersReady
    check_timeout_at: usize,
    /// The loop-exit jump targeting `check_start_at`
    check_loop_exit: usize,
    /// The `gameplayStart(this)` call in checkPlayersReady
    check_start_at: usize,
    /// The `NullCheck` of `c` in checkPlayersReady's broadcast loop
    check_send_at: usize,
    /// The client register in checkPlayersReady's broadcast loop
    check_send_c: Reg,
    dbg_file: usize,
}

/// The 5-op empty-array idiom (`Int 0; Type; alloc; UnsafeCast; wrap`) the game
/// uses in onClientReady__impl to reset waitLockCallbs.
fn plan_new_arr(code: &Bytecode, arr_t: RefType) -> Result<NewArr> {
    let ctrl_t = obj_type(code, "st.Controller")?;
    let f = method(code, ctrl_t, "onClientReady__impl")?;
    let ops = &f.ops;
    let rt = |r: Reg| f.regs[r.0 as usize];
    for at in 4..ops.len() {
        let (
            Opcode::Int { dst: n, ptr },
            Opcode::Type { dst: t, ty },
            Opcode::Call2 {
                dst: z,
                fun: alloc,
                arg0: t2,
                arg1: n2,
            },
            Opcode::UnsafeCast { dst: y, src: z2 },
            Opcode::Call1 {
                dst: a,
                fun: wrap,
                arg0: y2,
            },
        ) = (
            &ops[at - 4],
            &ops[at - 3],
            &ops[at - 2],
            &ops[at - 1],
            &ops[at],
        )
        else {
            continue;
        };
        if t == t2 && n == n2 && z == z2 && y == y2 && code.ints[ptr.0] == 0 && rt(*a) == arr_t {
            return Ok(NewArr {
                ty: *ty,
                type_t: rt(*t),
                raw_t: rt(*z),
                cast_t: rt(*y),
                alloc: *alloc,
                wrap: *wrap,
                zero: *ptr,
            });
        }
    }
    bail!("onClientReady__impl: no new empty array to copy")
}

/// The host's message handler: the `(Game, NetworkClient, NetworkMessage) -> Void`
/// closure that Game.startServer binds as `host.onMessage`.
pub(crate) fn plan_handler(
    code: &Bytecode,
    game_t: RefType,
    nc_t: RefType,
) -> Result<(usize, RefType)> {
    let start = method(code, game_t, "startServer")?;
    let mut hits = vec![];
    for op in &start.ops {
        let Opcode::InstanceClosure { fun, .. } = op else {
            continue;
        };
        let Ok((args, ret)) = sig(code, *fun) else {
            continue;
        };
        if args.len() == 3
            && args[0] == game_t
            && args[1] == nc_t
            && matches!(code.types[args[2].0], Type::Enum { .. })
            && matches!(code.types[ret.0], Type::Void)
        {
            hits.push((*fun, args[2]));
        }
    }
    let [(h, msg_t)] = hits[..] else {
        bail!(
            "Game.startServer: expected one message handler closure, found {}",
            hits.len()
        );
    };
    Ok((fun_index(code, h)?, msg_t))
}

fn plan(code: &Bytecode) -> Result<Plan> {
    let prim = |what, pred: fn(&Type) -> bool| prim_type(code, what, pred);
    let void_t = prim("void", |t| matches!(t, Type::Void))?;
    let bool_t = prim("bool", |t| matches!(t, Type::Bool))?;
    let i32_t = prim("i32", |t| matches!(t, Type::I32))?;
    let f64_t = prim("f64", |t| matches!(t, Type::F64))?;
    let dyn_t = prim("dynamic", |t| matches!(t, Type::Dyn))?;
    let str_t = obj_type(code, "String")?;
    if code.functions.iter().any(|f| {
        f.ops.iter().any(
            |op| matches!(op, Opcode::GetGlobal { global, .. } if const_str(code, *global) == Some(LOG_FORCED)),
        )
    }) {
        bail!("already applied");
    }

    let game_t = obj_type(code, "Game")?;
    let nc_t = obj_type(code, "hxbit.NetworkClient")?;
    let nh_t = obj_type(code, "hxbit.NetworkHost")?;
    let arr_t = obj_type(code, "hl.types.ArrayObj")?;
    let typed = |t: RefType, name: &str, want: RefType| -> Result<RefField> {
        let (f, ft) = field(code, t, name)?;
        if ft != want {
            bail!("field {name} has an unexpected type");
        }
        Ok(f)
    };
    let game_auth = typed(game_t, "isAuth", bool_t)?;
    let game_started = typed(game_t, "hasGameplayStarted", bool_t)?;
    let game_reloading = typed(game_t, "reloading", bool_t)?;
    let game_ready = typed(game_t, "playersReady", arr_t)?;
    let server_start = typed(game_t, "serverStartTime", f64_t)?;
    let game_host = field(code, game_t, "host")?;
    if !is_sub(code, game_host.1, nh_t) {
        bail!("Game.host is not an hxbit.NetworkHost");
    }
    let host_clients = typed(game_host.1, "clients", arr_t)?;
    let game_state = field(code, game_t, "state")?;
    let state_players = field(code, game_state.1, "players")?;
    let proxy_array = field(code, state_players.1, "array")?;
    let game_options = field(code, game_t, "options")?;
    let opt_multi = field_of_virtual(code, game_options.1, "multi")?;
    let multi_removed = field_of_virtual(code, opt_multi.1, "playersRemoved")?;
    if multi_removed.1 != arr_t {
        bail!("options.multi.playersRemoved is not an array");
    }
    let dispose_fi = game_dispose_fi(code)?;
    let dispose_fn = code.functions[dispose_fi].findex;
    // Game.gameOver's backup-restart closure rebuilds options.multi without
    // playersRemoved and calls Game.dispose without setting reloading = true.
    let gameover_f = method(code, game_t, "gameOver")?;
    let mut go_stack = vec![fun_index(code, gameover_f.findex)?];
    let mut go_seen = vec![];
    let mut go_hits = vec![];
    while let Some(fi) = go_stack.pop() {
        if go_seen.contains(&fi) {
            continue;
        }
        go_seen.push(fi);
        let gf = &code.functions[fi];
        for op in &gf.ops {
            if let Opcode::InstanceClosure { fun, .. } | Opcode::StaticClosure { fun, .. } = op {
                if let Ok(cfi) = fun_index(code, *fun) {
                    go_stack.push(cfi);
                }
            }
        }
        for i in 0..gf.ops.len().saturating_sub(3) {
            let (
                Opcode::SetField {
                    field: f_multi,
                    src: new_multi,
                    ..
                },
                Opcode::EnumField { dst: g_reg, .. },
                Opcode::NullCheck { reg: nc_reg },
                Opcode::Call1 {
                    fun, arg0: d_reg, ..
                },
            ) = (&gf.ops[i], &gf.ops[i + 1], &gf.ops[i + 2], &gf.ops[i + 3])
            else {
                continue;
            };
            if *f_multi == opt_multi.0
                && gf.regs[new_multi.0 as usize] == opt_multi.1
                && *fun == dispose_fn
                && g_reg == nc_reg
                && g_reg == d_reg
                && gf.regs[g_reg.0 as usize] == game_t
                && gf.ops[..i]
                    .iter()
                    .any(|o| matches!(o, Opcode::EnumField { dst, .. } if dst == g_reg))
            {
                go_hits.push((fi, i + 1, *g_reg, *new_multi));
            }
        }
    }
    let [(gameover_fi, gameover_at, gameover_game, gameover_multi)] = go_hits[..] else {
        bail!(
            "Game.gameOver: expected one backup-restart multi rebuild before dispose, found {}",
            go_hits.len()
        );
    };
    let player_t = obj_type(code, "ent.BasePlayer")?;
    let player_user = typed(player_t, "user", str_t)?;
    let game_me = field(code, game_t, "me")?;
    if !is_sub(code, game_me.1, player_t) {
        bail!("Game.me is not an ent.BasePlayer");
    }
    let sys_time = native(code, "sys_time", &[], f64_t)?;
    let arr_len = typed(arr_t, "length", i32_t)?;
    let arr_raw = field(code, arr_t, "array")?;
    let contains = proto(code, arr_t, "contains")?;
    let push = proto(code, arr_t, "push")?;
    let remove = proto(code, arr_t, "remove")?;
    if sig(code, contains)? != (vec![arr_t, dyn_t], bool_t)
        || sig(code, push)? != (vec![arr_t, dyn_t], i32_t)
        || sig(code, remove)? != (vec![arr_t, dyn_t], bool_t)
    {
        bail!("unexpected ArrayObj contains / push / remove signature");
    }
    let println = crate::diag::static_fn(code, "$Sys", "println")?;
    if fun_args(code, println) != [dyn_t] {
        bail!("Sys.println does not take one Dyn");
    }
    let println = println.findex;
    let str_add = crate::diag::static_fn(code, "$String", "__add__")?.findex;
    if sig(code, str_add)? != (vec![str_t, str_t], str_t) {
        bail!("unexpected String.__add__ signature");
    }
    let new_arr = plan_new_arr(code, arr_t)?;

    let game_start = method(code, game_t, "start")?.findex;
    let gp_start = method(code, game_t, "gameplayStart")?.findex;
    let check_fn = method(code, game_t, "checkPlayersReady")?;
    if fun_args(code, check_fn) != [game_t] || sig(code, check_fn.findex)?.1 != void_t {
        bail!("unexpected Game.checkPlayersReady signature");
    }
    let check_ready = check_fn.findex;
    let check_fi = fun_index(code, check_ready)?;
    let is_connected = method(code, nh_t, "isConnected")?.findex;

    // 1. Game.startServer and its server-started callback.
    let start = method(code, game_t, "startServer")?;
    let update = method(code, game_t, "update")?;
    if fun_args(code, update).first() != Some(&game_t) || fun_args(code, start) != [game_t] {
        bail!("unexpected Game.update / startServer signature");
    }
    if !start
        .ops
        .iter()
        .any(|o| matches!(o, Opcode::SetThis { field, .. } if *field == game_ready))
    {
        bail!("Game.startServer does not reset playersReady");
    }
    for g in [update, start, check_fn] {
        if (0..g.ops.len()).any(|i| jump_targets(g, i).contains(&0)) {
            bail!("fn@{}: a jump targets op 0", g.findex.0);
        }
    }
    let cb_hits: Vec<usize> = start
        .ops
        .iter()
        .filter_map(|op| match op {
            Opcode::InstanceClosure { fun, .. } => {
                let fi = fun_index(code, *fun).ok()?;
                let g = &code.functions[fi];
                if g.regs.first() == Some(&game_t)
                    && g.ops.iter().any(
                        |o| matches!(o, Opcode::SetField { obj: Reg(0), field, .. } if *field == server_start),
                    )
                    && g.ops.iter().any(
                        |o| matches!(o, Opcode::Call1 { fun, arg0: Reg(0), .. } if *fun == game_start),
                    )
                {
                    Some(fi)
                } else {
                    None
                }
            }
            _ => None,
        })
        .collect();
    let [cb_fi] = cb_hits[..] else {
        bail!(
            "Game.startServer: expected one server-started callback, found {}",
            cb_hits.len()
        );
    };
    let cb = &code.functions[cb_fi];
    let cb_starts: Vec<usize> = (0..cb.ops.len().saturating_sub(1))
        .filter(|&i| matches!(cb.ops[i], Opcode::Call1 { fun, arg0: Reg(0), .. } if fun == game_start))
        .collect();
    let [cb_start_at] = cb_starts[..] else {
        bail!("startServer callback: expected one Game.start() call");
    };
    let cb_after_start = cb_start_at + 1;
    if (0..cb.ops.len()).any(|i| jump_targets(cb, i).contains(&cb_after_start)) {
        bail!("startServer callback: a jump targets the op after Game.start()");
    }
    let cb_gps: Vec<usize> = (cb_after_start..cb.ops.len())
        .filter(|&i| matches!(cb.ops[i], Opcode::Call1 { fun, arg0: Reg(0), .. } if fun == gp_start))
        .collect();
    let [cb_gp_at] = cb_gps[..] else {
        bail!("startServer callback: expected one gameplayStart() call");
    };

    // 2. host.onMessage handler.
    let (join_fi, msg_t) = plan_handler(code, game_t, nc_t)?;
    let Type::Enum { constructs, .. } = &code.types[msg_t.0] else {
        unreachable!()
    };
    let names: Vec<&str> = constructs.iter().map(|c| s(code, c.name)).collect();
    if names != ["Join", "SyncDone", "ReadyToStart"] || !constructs[2].params.is_empty() {
        bail!("NetworkMessage is not Join / SyncDone / ReadyToStart");
    }
    let h = &code.functions[join_fi];
    let cwt_t = obj_type(code, "lib.ClientWT")?;
    let base_t = obj_type(code, "hl.BaseType")?;
    let base_check = method(code, base_t, "check")?.findex;
    let base_downcast = method(code, base_t, "downcast").ok().map(|f| f.findex);
    let checks: Vec<(RefGlobal, RefFun)> = h
        .ops
        .windows(2)
        .filter_map(|w| match (&w[0], &w[1]) {
            (
                Opcode::GetGlobal { dst, global },
                Opcode::Call2 {
                    fun,
                    arg0,
                    arg1: Reg(1),
                    ..
                },
            ) if dst == arg0 => Some((*global, *fun)),
            _ => None,
        })
        .collect();
    let [(cwt_cls, h_check)] = checks[..] else {
        bail!("the message handler: expected one ClientWT check of the client");
    };
    let h_ok = (h_check == base_check && sig(code, h_check)?.1 == bool_t)
        || (Some(h_check) == base_downcast && sig(code, h_check)?.1 == dyn_t);
    if !h_ok || sig(code, h_check)?.0.len() != 2 {
        bail!("the message handler: the client check is not a type check");
    }
    if sig(code, base_check)?.1 != bool_t || sig(code, base_check)?.0.len() != 2 {
        bail!("hl.BaseType.check is not a type check");
    }
    let check = base_check;
    let client_t = obj_type(code, "mpman.net.Client")?;
    if !is_sub(code, cwt_t, client_t) || !is_sub(code, cwt_t, nc_t) {
        bail!("lib.ClientWT is not an mpman.net.Client / hxbit.NetworkClient");
    }
    let get_user = method(code, client_t, "get_user")?;
    let (gu_args, user_t) = sig(code, get_user.findex)?;
    let get_user = get_user.findex;
    if gu_args != [client_t] {
        bail!("unexpected Client.get_user signature");
    }
    let user_id = typed(user_t, "id", str_t)?;
    if !h
        .ops
        .iter()
        .any(|o| matches!(o, Opcode::Call1 { fun, .. } if *fun == get_user))
    {
        bail!("the message handler does not read the client's user");
    }
    if h.ops.iter().any(|o| {
        let d = format!("{o:?}");
        d.contains("dst: Reg(1),") || d.contains("dst: Reg(1) }")
    }) {
        bail!("the message handler writes its client register");
    }
    let no_entry = |f: &Function, at: usize| (0..f.ops.len()).all(|i| !jump_targets(f, i).contains(&at));
    let switches: Vec<usize> = (0..h.ops.len())
        .filter(|&i| matches!(&h.ops[i], Opcode::Switch { offsets, .. } if offsets.len() == 3))
        .collect();
    let [switch_at] = switches[..] else {
        bail!("the message handler: expected one switch on the message");
    };
    let switch_targets = jump_targets(h, switch_at);
    let (join_at, sync_at) = (switch_targets[0], switch_targets[1]);
    if join_at >= sync_at {
        bail!("the message handler: unexpected switch case order");
    }
    // `if (hasGameplayStarted) ... else { playersReady.push(uid); checkPlayersReady(); }`.
    let jumps: Vec<usize> = (1..h.ops.len())
        .filter(|&i| {
            matches!((&h.ops[i - 1], &h.ops[i]),
                (Opcode::Field { dst, obj: Reg(0), field }, Opcode::JFalse { cond, .. })
                    if *field == game_started && dst == cond)
        })
        .collect();
    let [branch_jump] = jumps[..] else {
        bail!("the message handler: expected one hasGameplayStarted test");
    };
    let [branch_at] = jump_targets(h, branch_jump)[..] else {
        unreachable!()
    };
    let into: Vec<usize> = (0..h.ops.len())
        .filter(|&i| jump_targets(h, i).contains(&branch_at))
        .collect();
    if into != [branch_jump] {
        bail!("the message handler: the ReadyToStart branch has other entries");
    }
    // Late joiner's `client.sendMessage(ReadyToStart)`.
    let late: Vec<(RefGlobal, RefFun)> = h.ops[branch_jump + 1..branch_at]
        .windows(2)
        .filter_map(|w| match (&w[0], &w[1]) {
            (Opcode::GetGlobal { dst, global }, Opcode::Call2 { fun, arg1, .. })
                if arg1 == dst && h.regs[dst.0 as usize] == msg_t =>
            {
                Some((*global, *fun))
            }
            _ => None,
        })
        .collect();
    let [(ready_msg, send_fn)] = late[..] else {
        bail!("the message handler: expected one late-joiner ReadyToStart");
    };
    // Join case's `client.sendMessage(SyncDone)` at the end of Join.
    let join_sends: Vec<usize> = (join_at..sync_at.saturating_sub(1))
        .filter(|&i| match (&h.ops[i], &h.ops[i + 1]) {
            (
                Opcode::GetGlobal { dst, global },
                Opcode::Call2 {
                    fun, arg0, arg1, ..
                },
            ) => {
                *global != ready_msg
                    && *fun == send_fn
                    && arg1 == dst
                    && h.regs[dst.0 as usize] == msg_t
                    && is_sub(code, h.regs[arg0.0 as usize], nc_t)
            }
            _ => false,
        })
        .collect();
    let [sync_send_at] = join_sends[..] else {
        bail!(
            "the message handler: expected one SyncDone send in Join, found {}",
            join_sends.len()
        );
    };
    let join_done_at = sync_send_at + 2;
    if join_done_at >= sync_at || !no_entry(h, join_done_at) {
        bail!("the message handler: unexpected SyncDone send tail");
    }
    // ReadyToStart counting branch: reads playersReady, pushes, calls checkPlayersReady.
    let tail = &h.ops[branch_at..];
    let reads_ready = tail
        .iter()
        .any(|o| matches!(o, Opcode::Field { obj: Reg(0), field, .. } if *field == game_ready));
    let pushes = tail
        .iter()
        .any(|o| matches!(o, Opcode::Call2 { fun, .. } if *fun == push));
    let calls_check = tail
        .iter()
        .any(|o| matches!(o, Opcode::Call1 { fun, arg0: Reg(0), .. } if *fun == check_ready));
    if !reads_ready || !pushes || !calls_check {
        bail!("the message handler: the ReadyToStart branch has an unexpected shape");
    }

    // 3. Game.checkPlayersReady.
    let c = check_fn;
    let c_reads = |f: RefField| {
        c.ops.iter().any(|o| {
            matches!(
                o,
                Opcode::Field { field, .. } | Opcode::GetThis { field, .. } if *field == f
            )
        })
    };
    if !c_reads(state_players.0)
        || !c_reads(proxy_array.0)
        || !c_reads(multi_removed.0)
        || !c_reads(game_ready)
        || !c_reads(game_me.0)
    {
        bail!("Game.checkPlayersReady: missing expected roster / ready fields");
    }
    let player_regs: Vec<Reg> = c
        .ops
        .iter()
        .filter_map(|o| match o {
            Opcode::Field { obj, field, .. }
                if *field == player_user && c.regs[obj.0 as usize] == player_t =>
            {
                Some(*obj)
            }
            _ => None,
        })
        .collect();
    let Some(&check_player_reg) = player_regs.first() else {
        bail!("Game.checkPlayersReady: no BasePlayer.user read");
    };
    if player_regs.iter().any(|&r| r != check_player_reg) {
        bail!("Game.checkPlayersReady: multiple BasePlayer registers");
    }
    // `if (host.isConnected(p) || appTime() < serverStartTime + 120) return;`:
    // Call2 isConnected; JTrue -> Ret; Call0 appTime; GetThis serverStartTime; Float; Add; JNotLt -> continue; Ret; JAlways < 0.
    let timeout_hits: Vec<usize> = (2..c.ops.len().saturating_sub(6))
        .filter(|&i| {
            let is_conn = matches!(
                (&c.ops[i - 2], &c.ops[i - 1]),
                (
                    Opcode::Call2 { dst, fun, .. },
                    Opcode::JTrue { cond, .. }
                ) if *fun == is_connected
                    && dst == cond
                    && jump_targets(c, i - 1) == [i + 5]
            );
            let is_time = matches!(
                (&c.ops[i], &c.ops[i + 1], &c.ops[i + 2], &c.ops[i + 3], &c.ops[i + 4], &c.ops[i + 5], &c.ops[i + 6]),
                (
                    Opcode::Call0 { dst: t_now, .. },
                    Opcode::GetThis { dst: t_start, field },
                    Opcode::Float { dst: t_lim, ptr },
                    Opcode::Add { dst: t_sum, a, b },
                    Opcode::JNotLt { a: ca, b: cb, .. },
                    Opcode::Ret { .. },
                    Opcode::JAlways { offset },
                ) if *field == server_start
                    && code.floats[ptr.0] > 0.0
                    && ((*a == *t_start && *b == *t_lim) || (*a == *t_lim && *b == *t_start))
                    && *ca == *t_now
                    && *cb == *t_sum
                    && jump_targets(c, i + 4) == [i + 6]
                    && *offset < 0
            );
            is_conn && is_time
        })
        .collect();
    let [check_timeout_at] = timeout_hits[..] else {
        bail!(
            "Game.checkPlayersReady: expected one isConnected / 120s timeout block, found {}",
            timeout_hits.len()
        );
    };
    if (check_timeout_at..check_timeout_at + 5).any(|at| !no_entry(c, at)) {
        bail!("Game.checkPlayersReady: a jump targets inside the timeout block");
    }
    // `gameplayStart()`: reached only from the roster loop's exit jump.
    let starts: Vec<usize> = (0..c.ops.len())
        .filter(|&i| matches!(c.ops[i], Opcode::Call1 { fun, arg0: Reg(0), .. } if fun == gp_start))
        .collect();
    let [check_start_at] = starts[..] else {
        bail!("Game.checkPlayersReady: expected one gameplayStart");
    };
    let exit_jumps: Vec<usize> = (0..c.ops.len())
        .filter(|&i| jump_targets(c, i).contains(&check_start_at))
        .collect();
    let [check_loop_exit] = exit_jumps[..] else {
        bail!(
            "Game.checkPlayersReady: expected one loop exit to gameplayStart, found {}",
            exit_jumps.len()
        );
    };
    if !matches!(c.ops[check_loop_exit], Opcode::JSGte { .. }) {
        bail!("Game.checkPlayersReady: loop exit to gameplayStart is not JSGte");
    }
    // `for (c in host.clients) c.sendMessage(ReadyToStart)`:
    // `NullCheck c; GetGlobal ready_msg; Call2 send_fn(c, msg); JAlways < 0`.
    let sends: Vec<(usize, Reg)> = (check_start_at + 1..c.ops.len().saturating_sub(3))
        .filter_map(|i| match (&c.ops[i], &c.ops[i + 1], &c.ops[i + 2], &c.ops[i + 3]) {
            (
                Opcode::NullCheck { reg },
                Opcode::GetGlobal { dst, global },
                Opcode::Call2 {
                    fun, arg0, arg1, ..
                },
                Opcode::JAlways { offset },
            ) if *global == ready_msg
                && *fun == send_fn
                && arg0 == reg
                && arg1 == dst
                && *offset < 0
                && c.regs[arg0.0 as usize] == nc_t =>
            {
                Some((i, *arg0))
            }
            _ => None,
        })
        .collect();
    let [(check_send_at, check_send_c)] = sends[..] else {
        bail!("Game.checkPlayersReady: expected one start broadcast loop");
    };
    if !no_entry(c, check_send_at) {
        bail!("Game.checkPlayersReady: the start broadcast has an unexpected shape");
    }

    Ok(Plan {
        void_t,
        bool_t,
        i32_t,
        f64_t,
        dyn_t,
        str_t,
        game_t,
        nc_t,
        arr_t,
        cwt_t,
        cwt_cls,
        check,
        get_user,
        user_t,
        user_id,
        player_user,
        sys_time,
        game_auth,
        game_started,
        game_reloading,
        game_ready,
        game_host,
        host_clients,
        game_state,
        game_options,
        opt_multi,
        multi_removed,
        arr_len,
        arr_raw,
        contains,
        push,
        remove,
        println,
        str_add,
        new_arr,
        check_ready,
        dispose_fi,
        gameover_fi,
        gameover_at,
        gameover_game,
        gameover_multi,
        start_fi: fun_index(code, start.findex)?,
        cb_fi,
        cb_after_start,
        cb_gp_at,
        update_fi: fun_index(code, update.findex)?,
        join_fi,
        join_done_at,
        branch_jump,
        branch_at,
        check_fi,
        check_player_reg,
        check_timeout_at,
        check_loop_exit,
        check_start_at,
        check_send_at,
        check_send_c,
        dbg_file: debug_file(code, "src/Game.hx")?,
    })
}

struct Globals {
    seen_u: RefGlobal,
    ready_c: RefGlobal,
    synced: RefGlobal,
    logged_left: RefGlobal,
    logged_absent: RefGlobal,
    host_ready: RefGlobal,
    held_logged: RefGlobal,
    /// The last lobby's options.multi.playersRemoved (never reset on startServer).
    removed: RefGlobal,
    /// True only while transferring `removed` across a confirmed host reload
    /// (Game.dispose with `isAuth && reloading`).
    removed_reload: RefGlobal,
    /// Sys.time() since every connected client is synced and ready (0.0: not so).
    since: RefGlobal,
}

/// readyReset(): fresh lists and flags for a new server load.
fn add_reset(code: &mut Bytecode, p: &Plan, g: &Globals) -> Result<RefFun> {
    let na = &p.new_arr;
    let f0 = float_const(code, 0.0);
    let mut r = Regs(vec![]);
    let (n, t, z, y, a, b, t0, v) = (
        r.r(p.i32_t),
        r.r(na.type_t),
        r.r(na.raw_t),
        r.r(na.cast_t),
        r.r(p.arr_t),
        r.r(p.bool_t),
        r.r(p.f64_t),
        r.r(p.void_t),
    );
    let mut ops = vec![];
    for gl in [
        g.seen_u,
        g.ready_c,
        g.synced,
        g.logged_left,
        g.logged_absent,
    ] {
        ops.extend([
            Opcode::Int {
                dst: n,
                ptr: na.zero,
            },
            Opcode::Type { dst: t, ty: na.ty },
            Opcode::Call2 {
                dst: z,
                fun: na.alloc,
                arg0: t,
                arg1: n,
            },
            Opcode::UnsafeCast { dst: y, src: z },
            Opcode::Call1 {
                dst: a,
                fun: na.wrap,
                arg0: y,
            },
            Opcode::SetGlobal { global: gl, src: a },
        ]);
    }
    ops.push(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    ops.push(Opcode::SetGlobal {
        global: g.host_ready,
        src: b,
    });
    ops.push(Opcode::SetGlobal {
        global: g.held_logged,
        src: b,
    });
    ops.push(Opcode::Float { dst: t0, ptr: f0 });
    ops.push(Opcode::SetGlobal {
        global: g.since,
        src: t0,
    });
    ops.push(Opcode::Ret { ret: v });
    push_fn(code, vec![], p.void_t, r.0, ops, p.dbg_file)
}

/// readyIsLatest(clients, start_idx, uid) -> Bool: true when no client in
/// `clients[start_idx..]` has the same `uid` (so the client at `start_idx - 1`
/// is the newest connection for `uid` in `host.clients`).
fn add_is_latest(code: &mut Bytecode, p: &Plan) -> Result<RefFun> {
    let cls_t = code.globals[p.cwt_cls.0];
    let mut r = Regs(vec![p.arr_t, p.i32_t, p.str_t]);
    let (clients, j, uid) = (Reg(0), Reg(1), Reg(2));
    let (len, raw, e, c, cls, cw, u, cuid, b) = (
        r.r(p.i32_t),
        r.r(p.arr_raw.1),
        r.r(p.dyn_t),
        r.r(p.nc_t),
        r.r(cls_t),
        r.r(p.cwt_t),
        r.r(p.user_t),
        r.r(p.str_t),
        r.r(p.bool_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::GetGlobal {
        dst: cls,
        global: p.cwt_cls,
    });
    a.op(Opcode::Field {
        dst: len,
        obj: clients,
        field: p.arr_len,
    });
    a.label("loop");
    a.op(Opcode::Label);
    a.jmp(
        Opcode::JSGte {
            a: j,
            b: len,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: clients,
        field: p.arr_raw.0,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: j,
    });
    a.op(Opcode::Incr { dst: j });
    a.op(Opcode::UnsafeCast { dst: c, src: e });
    a.jmp(Opcode::JNull { reg: c, offset: 0 }, "loop");
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.check,
        arg0: cls,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::UnsafeCast { dst: cw, src: c });
    a.op(Opcode::Call1 {
        dst: u,
        fun: p.get_user,
        arg0: cw,
    });
    a.jmp(Opcode::JNull { reg: u, offset: 0 }, "loop");
    a.op(Opcode::Field {
        dst: cuid,
        obj: u,
        field: p.user_id,
    });
    a.jmp(
        Opcode::JNull {
            reg: cuid,
            offset: 0,
        },
        "loop",
    );
    a.jmp(
        Opcode::JEq {
            a: cuid,
            b: uid,
            offset: 0,
        },
        "no",
    );
    a.jmp(Opcode::JAlways { offset: 0 }, "loop");
    a.label("yes");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ret { ret: b });
    a.label("no");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Ret { ret: b });
    push_fn(
        code,
        vec![p.arr_t, p.i32_t, p.str_t],
        p.bool_t,
        r.0,
        a.finish(),
        p.dbg_file,
    )
}

/// readyCopyRemoved(old_game, new_multi): copies `playersRemoved` from
/// `old_game.options.multi` (or cached `removed`) onto `new_multi` during a
/// Game.gameOver backup restart, which rebuilds `options.multi` and disposes
/// without setting `reloading = true`.
fn add_copy_removed(code: &mut Bytecode, p: &Plan, g: &Globals) -> Result<RefFun> {
    let mut r = Regs(vec![p.game_t, p.opt_multi.1]);
    let (old_game, new_multi) = (Reg(0), Reg(1));
    let (opt, old_multi, rem, v) = (
        r.r(p.game_options.1),
        r.r(p.opt_multi.1),
        r.r(p.arr_t),
        r.r(p.void_t),
    );
    let mut a = Asm::new();
    a.jmp(
        Opcode::JNull {
            reg: new_multi,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Null { dst: rem });
    a.jmp(
        Opcode::JNull {
            reg: old_game,
            offset: 0,
        },
        "fallback",
    );
    a.op(Opcode::Field {
        dst: opt,
        obj: old_game,
        field: p.game_options.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: opt,
            offset: 0,
        },
        "fallback",
    );
    a.op(Opcode::Field {
        dst: old_multi,
        obj: opt,
        field: p.opt_multi.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: old_multi,
            offset: 0,
        },
        "fallback",
    );
    a.op(Opcode::Field {
        dst: rem,
        obj: old_multi,
        field: p.multi_removed.0,
    });
    a.jmp(
        Opcode::JNotNull {
            reg: rem,
            offset: 0,
        },
        "store",
    );
    a.label("fallback");
    a.op(Opcode::GetGlobal {
        dst: rem,
        global: g.removed,
    });
    a.jmp(
        Opcode::JNull {
            reg: rem,
            offset: 0,
        },
        "end",
    );
    a.label("store");
    a.op(Opcode::SetField {
        obj: new_multi,
        field: p.multi_removed.0,
        src: rem,
    });
    a.label("end");
    a.op(Opcode::Ret { ret: v });
    push_fn(
        code,
        vec![p.game_t, p.opt_multi.1],
        p.void_t,
        r.0,
        a.finish(),
        p.dbg_file,
    )
}

/// readyOnDispose(game): runs at Game.dispose op 0.
/// A confirmed host reload (`isAuth && reloading`) arms the one-shot transfer
/// of `removed` to the reloaded Game; any other dispose (exit to title, new
/// lobby, guest disconnect) clears the cached `removed` list.
fn add_on_dispose(code: &mut Bytecode, p: &Plan, g: &Globals) -> Result<RefFun> {
    let mut r = Regs(vec![p.game_t]);
    let game = Reg(0);
    let (b, rem, v) = (r.r(p.bool_t), r.r(p.arr_t), r.r(p.void_t));
    let mut a = Asm::new();
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.game_auth,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "clear",
    );
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.game_reloading,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "clear",
    );
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::SetGlobal {
        global: g.removed_reload,
        src: b,
    });
    a.jmp(Opcode::JAlways { offset: 0 }, "end");
    a.label("clear");
    a.op(Opcode::Null { dst: rem });
    a.op(Opcode::SetGlobal {
        global: g.removed,
        src: rem,
    });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::SetGlobal {
        global: g.removed_reload,
        src: b,
    });
    a.label("end");
    a.op(Opcode::Ret { ret: v });
    push_fn(code, vec![p.game_t], p.void_t, r.0, a.finish(), p.dbg_file)
}

/// readyRemoved(game, uid): remembers options.multi.playersRemoved on the host,
/// restores it ONLY on a confirmed host reload (`removed_reload`, armed by
/// Game.dispose when `isAuth && reloading`), forgets it in solo or when a new
/// lobby starts with `playersRemoved == null`, never mutates a guest, and
/// removes `uid` if a listed player came back.
fn add_removed(code: &mut Bytecode, p: &Plan, g: &Globals) -> Result<RefFun> {
    let mut r = Regs(vec![p.game_t, p.str_t]);
    let (game, uid) = (Reg(0), Reg(1));
    let (opt, multi, rem, b, v) = (
        r.r(p.game_options.1),
        r.r(p.opt_multi.1),
        r.r(p.arr_t),
        r.r(p.bool_t),
        r.r(p.void_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::Field {
        dst: opt,
        obj: game,
        field: p.game_options.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: opt,
            offset: 0,
        },
        "forget",
    );
    a.op(Opcode::Field {
        dst: multi,
        obj: opt,
        field: p.opt_multi.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: multi,
            offset: 0,
        },
        "forget",
    );
    // Guests never remember or mutate playersRemoved.
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.game_auth,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: rem,
        obj: multi,
        field: p.multi_removed.0,
    });
    a.jmp(
        Opcode::JNotNull {
            reg: rem,
            offset: 0,
        },
        "keep",
    );
    // Restore only if Game.dispose armed a host reload; consume the flag.
    a.op(Opcode::GetGlobal {
        dst: b,
        global: g.removed_reload,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "forget",
    );
    a.op(Opcode::GetGlobal {
        dst: rem,
        global: g.removed,
    });
    a.jmp(
        Opcode::JNull {
            reg: rem,
            offset: 0,
        },
        "forget",
    );
    a.op(Opcode::SetField {
        obj: multi,
        field: p.multi_removed.0,
        src: rem,
    });
    a.label("keep");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::SetGlobal {
        global: g.removed_reload,
        src: b,
    });
    a.op(Opcode::SetGlobal {
        global: g.removed,
        src: rem,
    });
    a.jmp(
        Opcode::JNull {
            reg: uid,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.remove,
        arg0: rem,
        arg1: uid,
    });
    a.jmp(Opcode::JAlways { offset: 0 }, "end");
    a.label("forget");
    a.op(Opcode::Null { dst: rem });
    a.op(Opcode::SetGlobal {
        global: g.removed,
        src: rem,
    });
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::SetGlobal {
        global: g.removed_reload,
        src: b,
    });
    a.label("end");
    a.op(Opcode::Ret { ret: v });
    push_fn(
        code,
        vec![p.game_t, p.str_t],
        p.void_t,
        r.0,
        a.finish(),
        p.dbg_file,
    )
}

/// readyHostLoaded(game): called right after Game.start() returns in the
/// startServer callback.
fn add_host_loaded(
    code: &mut Bytecode,
    p: &Plan,
    g: &Globals,
    removed: RefFun,
) -> Result<RefFun> {
    let mut r = Regs(vec![p.game_t]);
    let game = Reg(0);
    let (b, nul, v) = (r.r(p.bool_t), r.r(p.str_t), r.r(p.void_t));
    let mut a = Asm::new();
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::SetGlobal {
        global: g.host_ready,
        src: b,
    });
    a.op(Opcode::Null { dst: nul });
    a.op(Opcode::Call2 {
        dst: v,
        fun: removed,
        arg0: game,
        arg1: nul,
    });
    a.op(Opcode::Ret { ret: v });
    push_fn(code, vec![p.game_t], p.void_t, r.0, a.finish(), p.dbg_file)
}

/// readyFix(game): records every connected ClientWT's UID into `seen_u`, and
/// reconciles `game.playersReady` against the newest connected client for each
/// UID (`is_latest`): if that newest client is in `ready_c`, ensures its UID
/// is present in `playersReady`; otherwise removes any stale entry for its UID.
fn add_fix(code: &mut Bytecode, p: &Plan, g: &Globals, is_latest: RefFun) -> Result<RefFun> {
    let cls_t = code.globals[p.cwt_cls.0];
    let i0 = int_const(code, 0);
    let mut r = Regs(vec![p.game_t]);
    let game = Reg(0);
    let (host, clients, seen_u, ready_c, pr, i, len, raw, e) = (
        r.r(p.game_host.1),
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(p.i32_t),
        r.r(p.i32_t),
        r.r(p.arr_raw.1),
        r.r(p.dyn_t),
    );
    let (c, cls, cw, u, uid, b, n, v) = (
        r.r(p.nc_t),
        r.r(cls_t),
        r.r(p.cwt_t),
        r.r(p.user_t),
        r.r(p.str_t),
        r.r(p.bool_t),
        r.r(p.i32_t),
        r.r(p.void_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::GetGlobal {
        dst: ready_c,
        global: g.ready_c,
    });
    a.jmp(
        Opcode::JNull {
            reg: ready_c,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::GetGlobal {
        dst: seen_u,
        global: g.seen_u,
    });
    a.op(Opcode::Field {
        dst: host,
        obj: game,
        field: p.game_host.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: host,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: clients,
        obj: host,
        field: p.host_clients,
    });
    a.jmp(
        Opcode::JNull {
            reg: clients,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: pr,
        obj: game,
        field: p.game_ready,
    });
    a.op(Opcode::GetGlobal {
        dst: cls,
        global: p.cwt_cls,
    });
    a.op(Opcode::Int { dst: i, ptr: i0 });
    a.op(Opcode::Field {
        dst: len,
        obj: clients,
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
        obj: clients,
        field: p.arr_raw.0,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: i,
    });
    a.op(Opcode::Incr { dst: i });
    a.op(Opcode::UnsafeCast { dst: c, src: e });
    a.jmp(Opcode::JNull { reg: c, offset: 0 }, "loop");
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.check,
        arg0: cls,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::UnsafeCast { dst: cw, src: c });
    a.op(Opcode::Call1 {
        dst: u,
        fun: p.get_user,
        arg0: cw,
    });
    a.jmp(Opcode::JNull { reg: u, offset: 0 }, "loop");
    a.op(Opcode::Field {
        dst: uid,
        obj: u,
        field: p.user_id,
    });
    a.jmp(
        Opcode::JNull {
            reg: uid,
            offset: 0,
        },
        "loop",
    );
    // Remember UID in seen_u.
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: seen_u,
        arg1: uid,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "seen_ok",
    );
    a.op(Opcode::Call2 {
        dst: n,
        fun: p.push,
        arg0: seen_u,
        arg1: uid,
    });
    a.label("seen_ok");
    // Only the newest connection for this UID governs game.playersReady.
    a.jmp(
        Opcode::JNull {
            reg: pr,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::Call3 {
        dst: b,
        fun: is_latest,
        arg0: clients,
        arg1: i,
        arg2: uid,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: ready_c,
        arg1: c,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "ensure_pr",
    );
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.remove,
        arg0: pr,
        arg1: uid,
    });
    a.jmp(Opcode::JAlways { offset: 0 }, "loop");
    a.label("ensure_pr");
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: pr,
        arg1: uid,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::Call2 {
        dst: n,
        fun: p.push,
        arg0: pr,
        arg1: uid,
    });
    a.jmp(Opcode::JAlways { offset: 0 }, "loop");
    a.label("end");
    a.op(Opcode::Ret { ret: v });
    push_fn(code, vec![p.game_t], p.void_t, r.0, a.finish(), p.dbg_file)
}

/// readyJoined(game, c): the host finished handling c's Join (sent SyncDone).
/// Records `c` in `synced` and its UID in `seen_u` (so a short Join + drop
/// between two update frames is immediately known as having left), and takes
/// the UID off `playersRemoved`: a late joiner never reaches readyMark.
fn add_joined(code: &mut Bytecode, p: &Plan, g: &Globals, removed: RefFun) -> Result<RefFun> {
    let cls_t = code.globals[p.cwt_cls.0];
    let mut r = Regs(vec![p.game_t, p.nc_t]);
    let (game, c) = (Reg(0), Reg(1));
    let (synced, seen_u, cls, cw, u, uid, b, n, v) = (
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(cls_t),
        r.r(p.cwt_t),
        r.r(p.user_t),
        r.r(p.str_t),
        r.r(p.bool_t),
        r.r(p.i32_t),
        r.r(p.void_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::GetGlobal {
        dst: synced,
        global: g.synced,
    });
    a.jmp(
        Opcode::JNull {
            reg: synced,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: synced,
        arg1: c,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "rec_uid",
    );
    a.op(Opcode::Call2 {
        dst: n,
        fun: p.push,
        arg0: synced,
        arg1: c,
    });
    a.label("rec_uid");
    a.jmp(Opcode::JNull { reg: c, offset: 0 }, "end");
    a.op(Opcode::GetGlobal {
        dst: cls,
        global: p.cwt_cls,
    });
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.check,
        arg0: cls,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::UnsafeCast { dst: cw, src: c });
    a.op(Opcode::Call1 {
        dst: u,
        fun: p.get_user,
        arg0: cw,
    });
    a.jmp(Opcode::JNull { reg: u, offset: 0 }, "end");
    a.op(Opcode::Field {
        dst: uid,
        obj: u,
        field: p.user_id,
    });
    a.jmp(
        Opcode::JNull {
            reg: uid,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Call2 {
        dst: v,
        fun: removed,
        arg0: game,
        arg1: uid,
    });
    a.op(Opcode::GetGlobal {
        dst: seen_u,
        global: g.seen_u,
    });
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: seen_u,
        arg1: uid,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Call2 {
        dst: n,
        fun: p.push,
        arg0: seen_u,
        arg1: uid,
    });
    a.label("end");
    a.op(Opcode::Ret { ret: v });
    push_fn(
        code,
        vec![p.game_t, p.nc_t],
        p.void_t,
        r.0,
        a.finish(),
        p.dbg_file,
    )
}

/// readySendTo(game, c): true if c sent an accepted ReadyToStart AND is the
/// newest connection for its UID in host.clients (or before readyReset).
fn add_send_to(code: &mut Bytecode, p: &Plan, g: &Globals, is_latest: RefFun) -> Result<RefFun> {
    let cls_t = code.globals[p.cwt_cls.0];
    let i0 = int_const(code, 0);
    let mut r = Regs(vec![p.game_t, p.nc_t]);
    let (game, c) = (Reg(0), Reg(1));
    let (ready_c, host, clients, cls, cw, u, uid, i, len, raw, e, cur, b) = (
        r.r(p.arr_t),
        r.r(p.game_host.1),
        r.r(p.arr_t),
        r.r(cls_t),
        r.r(p.cwt_t),
        r.r(p.user_t),
        r.r(p.str_t),
        r.r(p.i32_t),
        r.r(p.i32_t),
        r.r(p.arr_raw.1),
        r.r(p.dyn_t),
        r.r(p.nc_t),
        r.r(p.bool_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::GetGlobal {
        dst: ready_c,
        global: g.ready_c,
    });
    a.jmp(
        Opcode::JNull {
            reg: ready_c,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: ready_c,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "no",
    );
    a.jmp(Opcode::JNull { reg: c, offset: 0 }, "yes");
    a.op(Opcode::GetGlobal {
        dst: cls,
        global: p.cwt_cls,
    });
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.check,
        arg0: cls,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::UnsafeCast { dst: cw, src: c });
    a.op(Opcode::Call1 {
        dst: u,
        fun: p.get_user,
        arg0: cw,
    });
    a.jmp(Opcode::JNull { reg: u, offset: 0 }, "yes");
    a.op(Opcode::Field {
        dst: uid,
        obj: u,
        field: p.user_id,
    });
    a.jmp(
        Opcode::JNull {
            reg: uid,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::Field {
        dst: host,
        obj: game,
        field: p.game_host.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: host,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::Field {
        dst: clients,
        obj: host,
        field: p.host_clients,
    });
    a.jmp(
        Opcode::JNull {
            reg: clients,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::Int { dst: i, ptr: i0 });
    a.op(Opcode::Field {
        dst: len,
        obj: clients,
        field: p.arr_len,
    });
    a.label("find");
    a.op(Opcode::Label);
    a.jmp(
        Opcode::JSGte {
            a: i,
            b: len,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: clients,
        field: p.arr_raw.0,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: i,
    });
    a.op(Opcode::Incr { dst: i });
    a.op(Opcode::UnsafeCast { dst: cur, src: e });
    a.jmp(
        Opcode::JNotEq {
            a: cur,
            b: c,
            offset: 0,
        },
        "find",
    );
    // `i` is now the index after `c`; check whether any later client has `uid`.
    a.op(Opcode::Call3 {
        dst: b,
        fun: is_latest,
        arg0: clients,
        arg1: i,
        arg2: uid,
    });
    a.op(Opcode::Ret { ret: b });
    a.label("yes");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ret { ret: b });
    a.label("no");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Ret { ret: b });
    push_fn(
        code,
        vec![p.game_t, p.nc_t],
        p.bool_t,
        r.0,
        a.finish(),
        p.dbg_file,
    )
}

/// readyAllReady(game): true when every newest ClientWT per UID in host.clients
/// is both synced (passed Join) and in ready_c. Also returns true when
/// host.clients has no such clients.
fn add_all_ready(code: &mut Bytecode, p: &Plan, g: &Globals, is_latest: RefFun) -> Result<RefFun> {
    let cls_t = code.globals[p.cwt_cls.0];
    let i0 = int_const(code, 0);
    let mut r = Regs(vec![p.game_t]);
    let game = Reg(0);
    let (b, host, clients, ready_c, synced, i, len, raw, e) = (
        r.r(p.bool_t),
        r.r(p.game_host.1),
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(p.i32_t),
        r.r(p.i32_t),
        r.r(p.arr_raw.1),
        r.r(p.dyn_t),
    );
    let (c, cls, cw, u, uid) = (
        r.r(p.nc_t),
        r.r(cls_t),
        r.r(p.cwt_t),
        r.r(p.user_t),
        r.r(p.str_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::GetGlobal {
        dst: ready_c,
        global: g.ready_c,
    });
    a.jmp(
        Opcode::JNull {
            reg: ready_c,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::GetGlobal {
        dst: synced,
        global: g.synced,
    });
    a.op(Opcode::Field {
        dst: host,
        obj: game,
        field: p.game_host.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: host,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::Field {
        dst: clients,
        obj: host,
        field: p.host_clients,
    });
    a.jmp(
        Opcode::JNull {
            reg: clients,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::GetGlobal {
        dst: cls,
        global: p.cwt_cls,
    });
    a.op(Opcode::Int { dst: i, ptr: i0 });
    a.op(Opcode::Field {
        dst: len,
        obj: clients,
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
        "yes",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: clients,
        field: p.arr_raw.0,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: i,
    });
    a.op(Opcode::Incr { dst: i });
    a.op(Opcode::UnsafeCast { dst: c, src: e });
    a.jmp(Opcode::JNull { reg: c, offset: 0 }, "loop");
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.check,
        arg0: cls,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::UnsafeCast { dst: cw, src: c });
    a.op(Opcode::Call1 {
        dst: u,
        fun: p.get_user,
        arg0: cw,
    });
    a.jmp(Opcode::JNull { reg: u, offset: 0 }, "loop");
    a.op(Opcode::Field {
        dst: uid,
        obj: u,
        field: p.user_id,
    });
    a.jmp(
        Opcode::JNull {
            reg: uid,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::Call3 {
        dst: b,
        fun: is_latest,
        arg0: clients,
        arg1: i,
        arg2: uid,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: synced,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: ready_c,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "no",
    );
    a.jmp(Opcode::JAlways { offset: 0 }, "loop");
    a.label("yes");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ret { ret: b });
    a.label("no");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Ret { ret: b });
    push_fn(code, vec![p.game_t], p.bool_t, r.0, a.finish(), p.dbg_file)
}

/// readyMark(game, c): runs at the head of ReadyToStart's counting branch.
/// Returns false to ignore a duplicate or disconnected client's ReadyToStart;
/// otherwise records `c` in `ready_c` and takes its UID off `playersRemoved`.
fn add_mark(
    code: &mut Bytecode,
    p: &Plan,
    g: &Globals,
    fix: RefFun,
    removed: RefFun,
) -> Result<RefFun> {
    let cls_t = code.globals[p.cwt_cls.0];
    let mut r = Regs(vec![p.game_t, p.nc_t]);
    let (game, c) = (Reg(0), Reg(1));
    let (ready_c, seen_u, synced, host, clients, b, cls, cw, u, uid, n, v) = (
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(p.game_host.1),
        r.r(p.arr_t),
        r.r(p.bool_t),
        r.r(cls_t),
        r.r(p.cwt_t),
        r.r(p.user_t),
        r.r(p.str_t),
        r.r(p.i32_t),
        r.r(p.void_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::GetGlobal {
        dst: ready_c,
        global: g.ready_c,
    });
    a.jmp(
        Opcode::JNull {
            reg: ready_c,
            offset: 0,
        },
        "pass",
    );
    a.op(Opcode::Call1 {
        dst: v,
        fun: fix,
        arg0: game,
    });
    a.jmp(Opcode::JNull { reg: c, offset: 0 }, "pass");
    a.op(Opcode::GetGlobal {
        dst: cls,
        global: p.cwt_cls,
    });
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.check,
        arg0: cls,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "pass",
    );
    a.op(Opcode::UnsafeCast { dst: cw, src: c });
    a.op(Opcode::Call1 {
        dst: u,
        fun: p.get_user,
        arg0: cw,
    });
    a.jmp(Opcode::JNull { reg: u, offset: 0 }, "pass");
    a.op(Opcode::Field {
        dst: uid,
        obj: u,
        field: p.user_id,
    });
    a.jmp(
        Opcode::JNull {
            reg: uid,
            offset: 0,
        },
        "pass",
    );
    // Ignore a ReadyToStart from a client no longer in host.clients.
    a.op(Opcode::Field {
        dst: host,
        obj: game,
        field: p.game_host.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: host,
            offset: 0,
        },
        "drop",
    );
    a.op(Opcode::Field {
        dst: clients,
        obj: host,
        field: p.host_clients,
    });
    a.jmp(
        Opcode::JNull {
            reg: clients,
            offset: 0,
        },
        "drop",
    );
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: clients,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "drop",
    );
    // Ignore an early ReadyToStart from a client whose Join has not finished yet.
    a.op(Opcode::GetGlobal {
        dst: synced,
        global: g.synced,
    });
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: synced,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "drop",
    );
    a.op(Opcode::Call2 {
        dst: v,
        fun: removed,
        arg0: game,
        arg1: uid,
    });
    // Duplicate ReadyToStart from the same connection: ignore.
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: ready_c,
        arg1: c,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "drop",
    );
    a.op(Opcode::Call2 {
        dst: n,
        fun: p.push,
        arg0: ready_c,
        arg1: c,
    });
    a.op(Opcode::GetGlobal {
        dst: seen_u,
        global: g.seen_u,
    });
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: seen_u,
        arg1: uid,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "pass",
    );
    a.op(Opcode::Call2 {
        dst: n,
        fun: p.push,
        arg0: seen_u,
        arg1: uid,
    });
    a.label("pass");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ret { ret: b });
    a.label("drop");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Ret { ret: b });
    push_fn(
        code,
        vec![p.game_t, p.nc_t],
        p.bool_t,
        r.0,
        a.finish(),
        p.dbg_file,
    )
}

/// readyPrep(game): entry guard of Game.checkPlayersReady. Ensures the host has
/// finished Game.start(), restores playersRemoved, observes clients and cleans
/// stale playersReady entries, and clears `since` if any client is not ready.
fn add_prep(
    code: &mut Bytecode,
    p: &Plan,
    g: &Globals,
    fix: RefFun,
    removed: RefFun,
    all_ready: RefFun,
) -> Result<RefFun> {
    let f0 = float_const(code, 0.0);
    let mut r = Regs(vec![p.game_t]);
    let game = Reg(0);
    let (ready_c, b, host, st, opt, multi, nul, t0, v) = (
        r.r(p.arr_t),
        r.r(p.bool_t),
        r.r(p.game_host.1),
        r.r(p.game_state.1),
        r.r(p.game_options.1),
        r.r(p.opt_multi.1),
        r.r(p.str_t),
        r.r(p.f64_t),
        r.r(p.void_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::GetGlobal {
        dst: ready_c,
        global: g.ready_c,
    });
    a.jmp(
        Opcode::JNull {
            reg: ready_c,
            offset: 0,
        },
        "ok",
    );
    a.op(Opcode::GetGlobal {
        dst: b,
        global: g.host_ready,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.game_auth,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.game_started,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.game_reloading,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Field {
        dst: host,
        obj: game,
        field: p.game_host.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: host,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Field {
        dst: st,
        obj: game,
        field: p.game_state.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: st,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Field {
        dst: opt,
        obj: game,
        field: p.game_options.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: opt,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Field {
        dst: multi,
        obj: opt,
        field: p.opt_multi.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: multi,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Null { dst: nul });
    a.op(Opcode::Call2 {
        dst: v,
        fun: removed,
        arg0: game,
        arg1: nul,
    });
    a.op(Opcode::Call1 {
        dst: v,
        fun: fix,
        arg0: game,
    });
    a.op(Opcode::Call1 {
        dst: b,
        fun: all_ready,
        arg0: game,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "ok",
    );
    a.op(Opcode::Float { dst: t0, ptr: f0 });
    a.op(Opcode::SetGlobal {
        global: g.since,
        src: t0,
    });
    a.label("ok");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ret { ret: b });
    a.label("no");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Ret { ret: b });
    push_fn(code, vec![p.game_t], p.bool_t, r.0, a.finish(), p.dbg_file)
}

/// readySkip(game, uid): replaces `appTime() < serverStartTime + 120` when
/// `host.isConnected(p)` is false.
/// Returns true to skip waiting for `uid`, false to keep waiting:
///   - if any client in host.clients currently has `uid`: false (still connected)
///   - if `uid` is in `seen_u`: true immediately (dropped after connecting)
///   - if `since > 0 && sys_time() - since >= WAIT_ABSENT`: true (never connected)
///   - otherwise: false.
fn add_skip(code: &mut Bytecode, p: &Plan, g: &Globals) -> Result<RefFun> {
    let cls_t = code.globals[p.cwt_cls.0];
    let i0 = int_const(code, 0);
    let f0 = float_const(code, 0.0);
    let f_wait = float_const(code, WAIT_ABSENT);
    let log_left = str_global(code, p.str_t, LOG_FORCED);
    let log_absent = str_global(code, p.str_t, LOG_ABSENT);
    let mut r = Regs(vec![p.game_t, p.str_t]);
    let (game, uid) = (Reg(0), Reg(1));
    let (ready_c, seen_u, logged, host, clients, i, len, raw, e) = (
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(p.game_host.1),
        r.r(p.arr_t),
        r.r(p.i32_t),
        r.r(p.i32_t),
        r.r(p.arr_raw.1),
        r.r(p.dyn_t),
    );
    let (c, cls, cw, u, cuid, b, n, txt, v) = (
        r.r(p.nc_t),
        r.r(cls_t),
        r.r(p.cwt_t),
        r.r(p.user_t),
        r.r(p.str_t),
        r.r(p.bool_t),
        r.r(p.i32_t),
        r.r(p.str_t),
        r.r(p.void_t),
    );
    let (since, now, dt, lim) = (r.r(p.f64_t), r.r(p.f64_t), r.r(p.f64_t), r.r(p.f64_t));
    let mut a = Asm::new();
    a.op(Opcode::GetGlobal {
        dst: ready_c,
        global: g.ready_c,
    });
    a.jmp(
        Opcode::JNull {
            reg: ready_c,
            offset: 0,
        },
        "no",
    );
    a.jmp(
        Opcode::JNull {
            reg: uid,
            offset: 0,
        },
        "no",
    );
    // Check if any currently-connected client has this UID (even before Join
    // binds ownerObject).
    a.op(Opcode::Field {
        dst: host,
        obj: game,
        field: p.game_host.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: host,
            offset: 0,
        },
        "not_conn",
    );
    a.op(Opcode::Field {
        dst: clients,
        obj: host,
        field: p.host_clients,
    });
    a.jmp(
        Opcode::JNull {
            reg: clients,
            offset: 0,
        },
        "not_conn",
    );
    a.op(Opcode::GetGlobal {
        dst: cls,
        global: p.cwt_cls,
    });
    a.op(Opcode::Int { dst: i, ptr: i0 });
    a.op(Opcode::Field {
        dst: len,
        obj: clients,
        field: p.arr_len,
    });
    a.label("cloop");
    a.op(Opcode::Label);
    a.jmp(
        Opcode::JSGte {
            a: i,
            b: len,
            offset: 0,
        },
        "not_conn",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: clients,
        field: p.arr_raw.0,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: i,
    });
    a.op(Opcode::Incr { dst: i });
    a.op(Opcode::UnsafeCast { dst: c, src: e });
    a.jmp(Opcode::JNull { reg: c, offset: 0 }, "cloop");
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.check,
        arg0: cls,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "cloop",
    );
    a.op(Opcode::UnsafeCast { dst: cw, src: c });
    a.op(Opcode::Call1 {
        dst: u,
        fun: p.get_user,
        arg0: cw,
    });
    a.jmp(Opcode::JNull { reg: u, offset: 0 }, "cloop");
    a.op(Opcode::Field {
        dst: cuid,
        obj: u,
        field: p.user_id,
    });
    a.jmp(
        Opcode::JNull {
            reg: cuid,
            offset: 0,
        },
        "cloop",
    );
    a.jmp(
        Opcode::JEq {
            a: cuid,
            b: uid,
            offset: 0,
        },
        "no",
    );
    a.jmp(Opcode::JAlways { offset: 0 }, "cloop");

    // Not connected right now. If previously seen, skip immediately.
    a.label("not_conn");
    a.op(Opcode::GetGlobal {
        dst: seen_u,
        global: g.seen_u,
    });
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: seen_u,
        arg1: uid,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "check_absent",
    );
    a.op(Opcode::GetGlobal {
        dst: logged,
        global: g.logged_left,
    });
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: logged,
        arg1: uid,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::Call2 {
        dst: n,
        fun: p.push,
        arg0: logged,
        arg1: uid,
    });
    a.op(Opcode::GetGlobal {
        dst: txt,
        global: log_left,
    });
    a.op(Opcode::Call2 {
        dst: txt,
        fun: p.str_add,
        arg0: txt,
        arg1: uid,
    });
    a.op(Opcode::Call1 {
        dst: v,
        fun: p.println,
        arg0: txt,
    });
    a.jmp(Opcode::JAlways { offset: 0 }, "yes");

    // Never connected: wait until WAIT_ABSENT seconds after all connected
    // clients became ready.
    a.label("check_absent");
    a.op(Opcode::GetGlobal {
        dst: since,
        global: g.since,
    });
    a.op(Opcode::Float { dst: lim, ptr: f0 });
    a.jmp(
        Opcode::JEq {
            a: since,
            b: lim,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::Call0 {
        dst: now,
        fun: p.sys_time,
    });
    a.op(Opcode::Sub {
        dst: dt,
        a: now,
        b: since,
    });
    a.op(Opcode::Float {
        dst: lim,
        ptr: f_wait,
    });
    a.jmp(
        Opcode::JSLt {
            a: dt,
            b: lim,
            offset: 0,
        },
        "no",
    );
    a.op(Opcode::GetGlobal {
        dst: logged,
        global: g.logged_absent,
    });
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: logged,
        arg1: uid,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "yes",
    );
    a.op(Opcode::Call2 {
        dst: n,
        fun: p.push,
        arg0: logged,
        arg1: uid,
    });
    a.op(Opcode::GetGlobal {
        dst: txt,
        global: log_absent,
    });
    a.op(Opcode::Call2 {
        dst: txt,
        fun: p.str_add,
        arg0: txt,
        arg1: uid,
    });
    a.op(Opcode::Call1 {
        dst: v,
        fun: p.println,
        arg0: txt,
    });

    a.label("yes");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ret { ret: b });
    a.label("no");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Ret { ret: b });
    push_fn(
        code,
        vec![p.game_t, p.str_t],
        p.bool_t,
        r.0,
        a.finish(),
        p.dbg_file,
    )
}

/// readyHold(game): true (hold gameplayStart) while any newest ClientWT per UID
/// in host.clients has not finished Join yet. Logs hold / release transitions once.
fn add_hold(code: &mut Bytecode, p: &Plan, g: &Globals, is_latest: RefFun) -> Result<RefFun> {
    let cls_t = code.globals[p.cwt_cls.0];
    let i0 = int_const(code, 0);
    let log_hold = str_global(code, p.str_t, LOG_HOLD);
    let log_replay = str_global(code, p.str_t, LOG_REPLAY);
    let mut r = Regs(vec![p.game_t]);
    let game = Reg(0);
    let (b, host, clients, synced, i, len, raw, e) = (
        r.r(p.bool_t),
        r.r(p.game_host.1),
        r.r(p.arr_t),
        r.r(p.arr_t),
        r.r(p.i32_t),
        r.r(p.i32_t),
        r.r(p.arr_raw.1),
        r.r(p.dyn_t),
    );
    let (c, cls, cw, u, uid, txt, v) = (
        r.r(p.nc_t),
        r.r(cls_t),
        r.r(p.cwt_t),
        r.r(p.user_t),
        r.r(p.str_t),
        r.r(p.str_t),
        r.r(p.void_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::GetGlobal {
        dst: synced,
        global: g.synced,
    });
    a.jmp(
        Opcode::JNull {
            reg: synced,
            offset: 0,
        },
        "go",
    );
    a.op(Opcode::Field {
        dst: host,
        obj: game,
        field: p.game_host.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: host,
            offset: 0,
        },
        "go",
    );
    a.op(Opcode::Field {
        dst: clients,
        obj: host,
        field: p.host_clients,
    });
    a.jmp(
        Opcode::JNull {
            reg: clients,
            offset: 0,
        },
        "go",
    );
    a.op(Opcode::GetGlobal {
        dst: cls,
        global: p.cwt_cls,
    });
    a.op(Opcode::Int { dst: i, ptr: i0 });
    a.op(Opcode::Field {
        dst: len,
        obj: clients,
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
        "go",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: clients,
        field: p.arr_raw.0,
    });
    a.op(Opcode::GetArray {
        dst: e,
        array: raw,
        index: i,
    });
    a.op(Opcode::Incr { dst: i });
    a.op(Opcode::UnsafeCast { dst: c, src: e });
    a.jmp(Opcode::JNull { reg: c, offset: 0 }, "loop");
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.check,
        arg0: cls,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::UnsafeCast { dst: cw, src: c });
    a.op(Opcode::Call1 {
        dst: u,
        fun: p.get_user,
        arg0: cw,
    });
    a.jmp(Opcode::JNull { reg: u, offset: 0 }, "loop");
    a.op(Opcode::Field {
        dst: uid,
        obj: u,
        field: p.user_id,
    });
    a.jmp(
        Opcode::JNull {
            reg: uid,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::Call3 {
        dst: b,
        fun: is_latest,
        arg0: clients,
        arg1: i,
        arg2: uid,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "loop",
    );
    a.op(Opcode::Call2 {
        dst: b,
        fun: p.contains,
        arg0: synced,
        arg1: c,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "hold",
    );
    a.jmp(Opcode::JAlways { offset: 0 }, "loop");

    a.label("hold");
    a.op(Opcode::GetGlobal {
        dst: b,
        global: g.held_logged,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "ret_hold",
    );
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::SetGlobal {
        global: g.held_logged,
        src: b,
    });
    a.op(Opcode::GetGlobal {
        dst: txt,
        global: log_hold,
    });
    a.op(Opcode::Call1 {
        dst: v,
        fun: p.println,
        arg0: txt,
    });
    a.label("ret_hold");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Ret { ret: b });

    a.label("go");
    a.op(Opcode::GetGlobal {
        dst: b,
        global: g.held_logged,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "ret_go",
    );
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::SetGlobal {
        global: g.held_logged,
        src: b,
    });
    a.op(Opcode::GetGlobal {
        dst: txt,
        global: log_replay,
    });
    a.op(Opcode::Call1 {
        dst: v,
        fun: p.println,
        arg0: txt,
    });
    a.label("ret_go");
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(false),
    });
    a.op(Opcode::Ret { ret: b });
    push_fn(code, vec![p.game_t], p.bool_t, r.0, a.finish(), p.dbg_file)
}

/// readyTick(game): runs at Game.update op 0.
/// Keeps `playersRemoved` synced (or forgets it in solo), observes connected
/// clients even before Game.start() finishes, advances the `since` grace timer
/// once every connected client is synced and ready, and calls checkPlayersReady.
fn add_tick(
    code: &mut Bytecode,
    p: &Plan,
    g: &Globals,
    fix: RefFun,
    removed: RefFun,
    all_ready: RefFun,
) -> Result<RefFun> {
    let f0 = float_const(code, 0.0);
    let mut r = Regs(vec![p.game_t]);
    let game = Reg(0);
    let (ready_c, b, host, st, opt, multi, nul, since, t0, v) = (
        r.r(p.arr_t),
        r.r(p.bool_t),
        r.r(p.game_host.1),
        r.r(p.game_state.1),
        r.r(p.game_options.1),
        r.r(p.opt_multi.1),
        r.r(p.str_t),
        r.r(p.f64_t),
        r.r(p.f64_t),
        r.r(p.void_t),
    );
    let mut a = Asm::new();
    a.op(Opcode::Null { dst: nul });
    a.op(Opcode::Call2 {
        dst: v,
        fun: removed,
        arg0: game,
        arg1: nul,
    });
    a.op(Opcode::GetGlobal {
        dst: ready_c,
        global: g.ready_c,
    });
    a.jmp(
        Opcode::JNull {
            reg: ready_c,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.game_auth,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.game_started,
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
        obj: game,
        field: p.game_reloading,
    });
    a.jmp(
        Opcode::JTrue {
            cond: b,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: host,
        obj: game,
        field: p.game_host.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: host,
            offset: 0,
        },
        "end",
    );
    // Observe clients and clear stale playersReady even before Game.start() returns.
    a.op(Opcode::Call1 {
        dst: v,
        fun: fix,
        arg0: game,
    });
    a.op(Opcode::GetGlobal {
        dst: b,
        global: g.host_ready,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: st,
        obj: game,
        field: p.game_state.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: st,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: opt,
        obj: game,
        field: p.game_options.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: opt,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Field {
        dst: multi,
        obj: opt,
        field: p.opt_multi.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: multi,
            offset: 0,
        },
        "end",
    );
    // Maintain the grace timer for save players who never connected.
    a.op(Opcode::Call1 {
        dst: b,
        fun: all_ready,
        arg0: game,
    });
    a.jmp(
        Opcode::JFalse {
            cond: b,
            offset: 0,
        },
        "clear_since",
    );
    a.op(Opcode::GetGlobal {
        dst: since,
        global: g.since,
    });
    a.op(Opcode::Float { dst: t0, ptr: f0 });
    a.jmp(
        Opcode::JNotEq {
            a: since,
            b: t0,
            offset: 0,
        },
        "do_check",
    );
    a.op(Opcode::Call0 {
        dst: since,
        fun: p.sys_time,
    });
    a.op(Opcode::SetGlobal {
        global: g.since,
        src: since,
    });
    a.jmp(Opcode::JAlways { offset: 0 }, "do_check");
    a.label("clear_since");
    a.op(Opcode::Float { dst: t0, ptr: f0 });
    a.op(Opcode::SetGlobal {
        global: g.since,
        src: t0,
    });
    a.label("do_check");
    a.op(Opcode::Call1 {
        dst: v,
        fun: p.check_ready,
        arg0: game,
    });
    a.label("end");
    a.op(Opcode::Ret { ret: v });
    push_fn(code, vec![p.game_t], p.void_t, r.0, a.finish(), p.dbg_file)
}

fn apply(code: &mut Bytecode, p: Plan) -> Result<()> {
    let mut global = |t: RefType| {
        code.globals.push(t);
        RefGlobal(code.globals.len() - 1)
    };
    let g = Globals {
        seen_u: global(p.arr_t),
        ready_c: global(p.arr_t),
        synced: global(p.arr_t),
        logged_left: global(p.arr_t),
        logged_absent: global(p.arr_t),
        host_ready: global(p.bool_t),
        held_logged: global(p.bool_t),
        removed: global(p.arr_t),
        removed_reload: global(p.bool_t),
        since: global(p.f64_t),
    };
    // Appended in this order (the tests' `k` indices).
    let is_latest = add_is_latest(code, &p)?;
    let fix = add_fix(code, &p, &g, is_latest)?;
    let reset = add_reset(code, &p, &g)?;
    let copy_removed = add_copy_removed(code, &p, &g)?;
    let on_dispose = add_on_dispose(code, &p, &g)?;
    let removed = add_removed(code, &p, &g)?;
    let host_loaded = add_host_loaded(code, &p, &g, removed)?;
    let all_ready = add_all_ready(code, &p, &g, is_latest)?;
    let mark = add_mark(code, &p, &g, fix, removed)?;
    let prep = add_prep(code, &p, &g, fix, removed, all_ready)?;
    let skip = add_skip(code, &p, &g)?;
    let hold = add_hold(code, &p, &g, is_latest)?;
    let tick = add_tick(code, &p, &g, fix, removed, all_ready)?;
    let joined = add_joined(code, &p, &g, removed)?;
    let send_to = add_send_to(code, &p, &g, is_latest)?;

    // 0a. Game.gameOver backup restart: copy playersRemoved onto rebuilt multi.
    let f = &mut code.functions[p.gameover_fi];
    f.regs.push(p.void_t);
    let v = Reg((f.regs.len() - 1) as u32);
    insert_ops(
        f,
        p.gameover_at,
        vec![Opcode::Call2 {
            dst: v,
            fun: copy_removed,
            arg0: p.gameover_game,
            arg1: p.gameover_multi,
        }],
    );

    // 0b. Game.dispose: readyOnDispose(this) at op 0.
    let f = &mut code.functions[p.dispose_fi];
    f.regs.push(p.void_t);
    let v = Reg((f.regs.len() - 1) as u32);
    insert_ops(
        f,
        0,
        vec![Opcode::Call1 {
            dst: v,
            fun: on_dispose,
            arg0: Reg(0),
        }],
    );

    // 1. Game.startServer: readyReset() at op 0.
    let f = &mut code.functions[p.start_fi];
    f.regs.push(p.void_t);
    let v = Reg((f.regs.len() - 1) as u32);
    insert_ops(f, 0, vec![Opcode::Call0 { dst: v, fun: reset }]);

    // 2. startServer callback: route `playerCount == 1` through checkPlayersReady,
    //    and mark host_ready right after Game.start().
    let f = &mut code.functions[p.cb_fi];
    match &mut f.ops[p.cb_gp_at] {
        Opcode::Call1 { fun, .. } => *fun = p.check_ready,
        _ => bail!("startServer callback: gameplayStart call moved"),
    }
    f.regs.push(p.void_t);
    let v = Reg((f.regs.len() - 1) as u32);
    insert_ops(
        f,
        p.cb_after_start,
        vec![Opcode::Call1 {
            dst: v,
            fun: host_loaded,
            arg0: Reg(0),
        }],
    );

    // 3. Game.update: readyTick(this) at op 0.
    let f = &mut code.functions[p.update_fi];
    f.regs.push(p.void_t);
    let v = Reg((f.regs.len() - 1) as u32);
    insert_ops(
        f,
        0,
        vec![Opcode::Call1 {
            dst: v,
            fun: tick,
            arg0: Reg(0),
        }],
    );

    // 4. host.onMessage: highest index first so earlier indices stay valid.
    let f = &mut code.functions[p.join_fi];
    f.regs.push(p.bool_t);
    let b = Reg((f.regs.len() - 1) as u32);
    f.regs.push(p.void_t);
    let v = Reg((f.regs.len() - 1) as u32);
    // ReadyToStart counting branch: if (!readyMark(this, client)) return.
    let head = vec![
        Opcode::Call2 {
            dst: b,
            fun: mark,
            arg0: Reg(0),
            arg1: Reg(1),
        },
        Opcode::JTrue { cond: b, offset: 1 },
        Opcode::Ret { ret: v },
    ];
    let n = head.len() as i32;
    insert_ops(f, p.branch_at, head);
    let Opcode::JFalse { offset, .. } = &mut f.ops[p.branch_jump] else {
        bail!("the hasGameplayStarted test moved");
    };
    *offset -= n;
    // Join case: readyJoined(this, client) right after sendMessage(SyncDone).
    insert_ops(
        f,
        p.join_done_at,
        vec![Opcode::Call2 {
            dst: v,
            fun: joined,
            arg0: Reg(0),
            arg1: Reg(1),
        }],
    );

    // 5. Game.checkPlayersReady: highest index first.
    let f = &mut code.functions[p.check_fi];
    f.regs.push(p.bool_t);
    let b = Reg((f.regs.len() - 1) as u32);
    f.regs.push(p.void_t);
    let v = Reg((f.regs.len() - 1) as u32);
    f.regs.push(p.str_t);
    let u = Reg((f.regs.len() - 1) as u32);
    // Broadcast loop: if (!readySendTo(this, c)) continue (skip NullCheck + GetGlobal + Call2).
    insert_ops(
        f,
        p.check_send_at,
        vec![
            Opcode::Call2 {
                dst: b,
                fun: send_to,
                arg0: Reg(0),
                arg1: p.check_send_c,
            },
            Opcode::JFalse { cond: b, offset: 3 },
        ],
    );
    // Before gameplayStart: if (readyHold(this)) return.
    let hold_ops = vec![
        Opcode::Call1 {
            dst: b,
            fun: hold,
            arg0: Reg(0),
        },
        Opcode::JFalse { cond: b, offset: 1 },
        Opcode::Ret { ret: v },
    ];
    let hn = hold_ops.len() as i32;
    insert_ops(f, p.check_start_at, hold_ops);
    let Opcode::JSGte { offset, .. } = &mut f.ops[p.check_loop_exit] else {
        bail!("Game.checkPlayersReady: loop exit jump moved");
    };
    *offset -= hn;
    // Replace the 5-op `appTime() < serverStartTime + 120` test in place.
    let t = p.check_timeout_at;
    f.ops[t] = Opcode::NullCheck {
        reg: p.check_player_reg,
    };
    f.ops[t + 1] = Opcode::Field {
        dst: u,
        obj: p.check_player_reg,
        field: p.player_user,
    };
    f.ops[t + 2] = Opcode::Call2 {
        dst: b,
        fun: skip,
        arg0: Reg(0),
        arg1: u,
    };
    f.ops[t + 3] = Opcode::JTrue { cond: b, offset: 2 };
    f.ops[t + 4] = Opcode::Nop;
    // Entry guard: if (!readyPrep(this)) return.
    insert_ops(
        f,
        0,
        vec![
            Opcode::Call1 {
                dst: b,
                fun: prep,
                arg0: Reg(0),
            },
            Opcode::JTrue { cond: b, offset: 1 },
            Opcode::Ret { ret: v },
        ],
    );

    eprintln!(
        "patched ready start: a co-op load stops waiting for a player who left before ReadyToStart, \
         and starts no one who has not joined"
    );
    Ok(())
}

/// Lets a co-op load start without players who left before they were ready,
/// or leaves `code` untouched and logs why.
pub(crate) fn patch_ready_start(code: &mut Bytecode) {
    let p = match plan(code) {
        Ok(p) => p,
        Err(e) => {
            crate::skipped(format!("ready start skipped: {e:#}"));
            return;
        }
    };
    let snap = Snap::take(code);
    let touched = [
        p.gameover_fi,
        p.dispose_fi,
        p.start_fi,
        p.cb_fi,
        p.update_fi,
        p.join_fi,
        p.check_fi,
    ];
    let saved: Vec<Function> = touched.iter().map(|&i| code.functions[i].clone()).collect();
    if let Err(e) = apply(code, p) {
        snap.restore(code);
        for (&i, f) in touched.iter().zip(saved) {
            code.functions[i] = f;
        }
        crate::skipped(format!("ready start skipped: {e:#}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use std::collections::HashMap;

    /// The new functions, in the order `apply` appends them.
    mod k {
        pub(super) const RESET: usize = 2;
        pub(super) const COPY_REMOVED: usize = 3;
        pub(super) const ON_DISPOSE: usize = 4;
        pub(super) const HOST_LOADED: usize = 6;
        pub(super) const TICK: usize = 12;
        pub(super) const JOINED: usize = 13;
        pub(super) const COUNT: usize = 15;
    }

    /// Both installed images (absent ones are skipped).
    fn both() -> Vec<Vec<u8>> {
        [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"]
            .iter()
            .filter_map(|p| std::fs::read(p).ok())
            .collect()
    }

    #[test]
    fn patches_installed_game() {
        both().into_iter().for_each(patches_image);
    }

    /// Patches a copy of an installed image: only
    /// gameOver restart, Game.dispose, startServer, its callback, Game.update,
    /// host.onMessage and checkPlayersReady change, the new functions are well
    /// typed, the image round-trips, and a second pass changes nothing.
    fn patches_image(image: Vec<u8>) {
        let orig = read(&image);
        let p = plan(&orig).expect("plan");
        let touched = [
            p.gameover_fi,
            p.dispose_fi,
            p.start_fi,
            p.cb_fi,
            p.update_fi,
            p.join_fi,
            p.check_fi,
        ];
        let mut code = read(&image);
        patch_ready_start(&mut code);
        let patched = write(&code);
        let back = read(&patched);
        let nf = orig.functions.len();
        assert_eq!(back.functions.len(), nf + k::COUNT);
        for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            assert_eq!(same(a, b), !touched.contains(&i), "function #{i}");
        }
        for i in nf..back.functions.len() {
            let f = &back.functions[i];
            check_types(&back, f, 0..f.ops.len());
            check_flow(f);
        }
        for &fi in &touched {
            let b = &back.functions[fi];
            check_types(&back, b, 0..b.ops.len());
            check_flow(b);
        }
        shifted(&orig.functions[p.start_fi], &back.functions[p.start_fi], 0, 1);
        shifted(
            &orig.functions[p.update_fi],
            &back.functions[p.update_fi],
            0,
            1,
        );
        // The JFalse on hasGameplayStarted enters the new readyMark head.
        let hj = &back.functions[p.join_fi];
        assert_eq!(
            jump_targets(hj, p.branch_jump + 1),
            [p.branch_at + 1],
            "hasGameplayStarted JFalse must target readyMark"
        );
        // checkPlayersReady's loop exit enters readyHold, not gameplayStart.
        let ch = &back.functions[p.check_fi];
        assert_eq!(
            jump_targets(ch, p.check_loop_exit + 3),
            [p.check_start_at + 3],
            "roster loop exit must target readyHold"
        );
        // A second pass is refused and changes nothing.
        let mut again = read(&patched);
        assert!(plan(&again).is_err());
        patch_ready_start(&mut again);
        assert!(write(&again) == patched);
    }

    /// A changed broadcast loop in checkPlayersReady is refused rather than
    /// mispatched.
    #[test]
    fn refuses_another_broadcast() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let p = plan(&orig).expect("plan");
        for k in 0..2 {
            let mut code = read(&image);
            let f = &mut code.functions[p.check_fi];
            match &mut f.ops[p.check_send_at + 1 + k] {
                Opcode::GetGlobal { global, .. } if k == 0 => global.0 += 1,
                Opcode::Call2 { fun, .. } if k == 1 => fun.0 += 1,
                o => panic!("unexpected {o:?}"),
            }
            assert!(plan(&code).is_err(), "variant {k}");
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    enum V {
        Null,
        B(bool),
        I(i32),
        S(String),
        R(usize),
        E(usize),
        F(f64),
    }

    enum H {
        Obj(HashMap<usize, V>),
        Arr(Vec<V>),
    }

    #[derive(Debug, PartialEq)]
    enum Ev {
        Start,
        Send(usize),
    }

    /// Executes the real handler, checkPlayersReady, and the new functions on a
    /// toy heap.
    struct Sim<'a> {
        code: &'a Bytecode,
        p: &'a Plan,
        /// Function count before the patch (Some when `code` is patched).
        nf: Option<usize>,
        heap: Vec<H>,
        globals: HashMap<usize, V>,
        users: HashMap<usize, usize>,
        /// Client -> bound ent.BasePlayer (simulates hxbit ownerObject).
        owners: HashMap<usize, usize>,
        events: Vec<Ev>,
        game: usize,
        clients: usize,
        players: usize,
        removed: usize,
        ready_arr: usize,
        /// Sys.time() / appTime()
        now: f64,
        /// Game.serverStartTime field
        server_start_f: RefField,
        is_connected_fn: RefFun,
    }

    impl<'a> Sim<'a> {
        fn new(code: &'a Bytecode, p: &'a Plan, players: &[&str], nf: Option<usize>) -> Self {
            let game_me_f = field(code, p.game_t, "me").unwrap().0;
            let (state_players_f, state_players_t) = field(code, p.game_state.1, "players").unwrap();
            let proxy_array_f = field(code, state_players_t, "array").unwrap().0;
            let server_start_f = field(code, p.game_t, "serverStartTime").unwrap().0;
            let nh_t = obj_type(code, "hxbit.NetworkHost").unwrap();
            let is_connected_fn = method(code, nh_t, "isConnected").unwrap().findex;
            let mut s = Sim {
                code,
                p,
                nf,
                heap: vec![],
                globals: HashMap::new(),
                users: HashMap::new(),
                owners: HashMap::new(),
                events: vec![],
                game: 0,
                clients: 0,
                players: 0,
                removed: 0,
                ready_arr: 0,
                now: 0.0,
                server_start_f,
                is_connected_fn,
            };
            s.game = s.obj();
            let host = s.obj();
            s.clients = s.arr();
            let state = s.obj();
            let proxy = s.obj();
            s.players = s.arr();
            let opt = s.obj();
            let multi = s.obj();
            s.removed = s.arr();
            s.ready_arr = s.arr();
            for (k, u) in players.iter().enumerate() {
                let pl = s.obj();
                s.set(pl, p.player_user, V::S(u.to_string()));
                s.list(s.players).push(V::R(pl));
                if k == 0 {
                    s.set(s.game, game_me_f, V::R(pl));
                }
            }
            s.set(s.game, p.game_auth, V::B(true));
            s.set(s.game, p.game_started, V::B(false));
            s.set(s.game, p.game_reloading, V::B(false));
            s.set(s.game, p.game_host.0, V::R(host));
            s.set(s.game, p.game_state.0, V::R(state));
            s.set(s.game, p.game_options.0, V::R(opt));
            s.set(s.game, server_start_f, V::F(0.0));
            s.set(host, p.host_clients, V::R(s.clients));
            s.set(state, state_players_f, V::R(proxy));
            s.set(proxy, proxy_array_f, V::R(s.players));
            s.set(opt, p.opt_multi.0, V::R(multi));
            s.set(multi, p.multi_removed.0, V::R(s.removed));
            // Game.startServer: playersReady = [], readyReset(), then host start().
            s.set(s.game, p.game_ready, V::R(s.ready_arr));
            if s.patched() {
                s.call(s.fun(k::RESET), vec![]);
                s.call(s.fun(k::HOST_LOADED), vec![V::R(s.game)]);
            }
            s
        }
        fn patched(&self) -> bool {
            self.nf.is_some()
        }
        fn fun(&self, k: usize) -> RefFun {
            self.code.functions[self.nf.expect("patched") + k].findex
        }
        fn obj(&mut self) -> usize {
            self.heap.push(H::Obj(HashMap::new()));
            self.heap.len() - 1
        }
        fn arr(&mut self) -> usize {
            self.heap.push(H::Arr(vec![]));
            self.heap.len() - 1
        }
        fn set(&mut self, o: usize, f: RefField, v: V) {
            let H::Obj(m) = &mut self.heap[o] else {
                panic!("not an object")
            };
            m.insert(f.0, v);
        }
        fn get(&self, o: usize, f: RefField) -> V {
            match &self.heap[o] {
                H::Obj(m) => m.get(&f.0).cloned().unwrap_or(V::Null),
                H::Arr(a) if f == self.p.arr_len => V::I(a.len() as i32),
                H::Arr(_) if f == self.p.arr_raw.0 => V::R(o),
                H::Arr(_) => panic!("array field {}", f.0),
            }
        }
        fn list(&mut self, o: usize) -> &mut Vec<V> {
            let H::Arr(a) = &mut self.heap[o] else {
                panic!("not an array")
            };
            a
        }
        fn started(&self) -> bool {
            self.get(self.game, self.p.game_started) == V::B(true)
        }
        fn ready_uids(&self) -> Vec<String> {
            let V::R(a) = self.get(self.game, self.p.game_ready) else {
                return vec![];
            };
            let H::Arr(items) = &self.heap[a] else {
                panic!()
            };
            items
                .iter()
                .map(|v| match v {
                    V::S(s) => s.clone(),
                    _ => panic!("non-string uid {v:?}"),
                })
                .collect()
        }
        /// A client of user `uid` connects and the host handles its Join.
        fn connect(&mut self, uid: &str) -> usize {
            let c = self.arrive(uid);
            self.join(c);
            c
        }
        /// A client of user `uid` connects; its Join is not handled yet.
        fn arrive(&mut self, uid: &str) -> usize {
            let c = self.obj();
            let u = self.obj();
            self.set(u, self.p.user_id, V::S(uid.to_string()));
            self.users.insert(c, u);
            self.list(self.clients).push(V::R(c));
            c
        }
        /// The host handles c's Join (creates/binds ownerObject, then readyJoined).
        fn join(&mut self, c: usize) {
            let u = self.users[&c];
            let uid = self.get(u, self.p.user_id);
            let players = self.players;
            let mut found = None;
            for i in 0..self.list(players).len() {
                let V::R(pl) = self.list(players)[i] else {
                    continue;
                };
                if self.get(pl, self.p.player_user) == uid {
                    found = Some(pl);
                    break;
                }
            }
            let pl = match found {
                Some(pl) => pl,
                None => {
                    let pl = self.obj();
                    self.set(pl, self.p.player_user, uid);
                    self.list(players).push(V::R(pl));
                    pl
                }
            };
            self.owners.insert(c, pl);
            if self.patched() {
                self.call(self.fun(k::JOINED), vec![V::R(self.game), V::R(c)]);
            }
        }
        /// The connection drops: hxbit takes it out of host.clients.
        fn drop_client(&mut self, c: usize) {
            self.list(self.clients).retain(|x| *x != V::R(c));
            self.owners.remove(&c);
        }
        /// A ReadyToStart from `c` reaches the host's handler.
        fn ready(&mut self, c: usize) {
            let h = self.code.functions[self.p.join_fi].findex;
            self.call(h, vec![V::R(self.game), V::R(c), V::E(2)]);
        }
        /// One host frame (Game.update).
        fn frame(&mut self) {
            if self.patched() {
                self.call(self.fun(k::TICK), vec![V::R(self.game)]);
            } else if !self.started() {
                self.call(self.p.check_ready, vec![V::R(self.game)]);
            }
        }
        /// Simulate a confirmed host reload (Game.loadGame sets reloading=true,
        /// calls Game.dispose, rebuilds options.multi without playersRemoved,
        /// fresh playersReady = [], readyReset(), then host_loaded).
        fn reload_host(&mut self, multi: usize) {
            self.set(self.game, self.p.game_reloading, V::B(true));
            if self.patched() {
                self.call(self.fun(k::ON_DISPOSE), vec![V::R(self.game)]);
            }
            self.set(self.game, self.p.game_reloading, V::B(false));
            let opt = match self.get(self.game, self.p.game_options.0) {
                V::R(o) => o,
                v => panic!("options {v:?}"),
            };
            self.set(opt, self.p.opt_multi.0, V::R(multi));
            self.ready_arr = self.arr();
            self.set(self.game, self.p.game_ready, V::R(self.ready_arr));
            self.set(self.game, self.p.game_started, V::B(false));
            self.set(self.game, self.server_start_f, V::F(self.now));
            if self.patched() {
                self.call(self.fun(k::RESET), vec![]);
                self.call(self.fun(k::HOST_LOADED), vec![V::R(self.game)]);
            }
        }
        fn call(&mut self, f: RefFun, args: Vec<V>) -> V {
            let p = self.p;
            let code = self.code;
            if self.patched() && (0..k::COUNT).any(|k| self.fun(k) == f) {
                return self.exec(f, args);
            }
            if f == code.functions[p.join_fi].findex || f == p.check_ready {
                return self.exec(f, args);
            }
            let arr = |v: &V| match v {
                V::R(a) => *a,
                _ => panic!("not an array: {v:?}"),
            };
            if f == p.check {
                return V::B(matches!(args[1], V::R(c) if self.users.contains_key(&c)));
            }
            if f == p.get_user {
                let V::R(c) = args[0] else { panic!() };
                return V::R(self.users[&c]);
            }
            if f == self.is_connected_fn {
                let V::R(pl) = args[1] else {
                    return V::B(false);
                };
                let conn = self.owners.values().any(|&o| o == pl);
                return V::B(conn);
            }
            if f == p.contains {
                let a = arr(&args[0]);
                return V::B(self.list(a).contains(&args[1]));
            }
            if f == p.push {
                let a = arr(&args[0]);
                self.list(a).push(args[1].clone());
                return V::I(self.list(a).len() as i32);
            }
            if f == p.remove {
                let a = arr(&args[0]);
                let l = self.list(a);
                return V::B(match l.iter().position(|x| *x == args[1]) {
                    Some(i) => {
                        l.remove(i);
                        true
                    }
                    None => false,
                });
            }
            if f == p.new_arr.alloc {
                return V::R(self.arr());
            }
            if f == p.new_arr.wrap {
                return args[0].clone();
            }
            if f == p.println {
                return V::Null;
            }
            if f == p.sys_time {
                return V::F(self.now);
            }
            if f == p.str_add {
                let (V::S(a), V::S(b)) = (&args[0], &args[1]) else {
                    panic!()
                };
                return V::S(format!("{a}{b}"));
            }
            let name = s(code, code.functions[fun_index(code, f).unwrap()].name);
            match name {
                "downcast" => {
                    if matches!(args[1], V::R(c) if self.users.contains_key(&c)) {
                        args[1].clone()
                    } else {
                        V::Null
                    }
                }
                "appTime" => V::F(self.now),
                "string" => V::S(format!("{:?}", args[0])),
                "gameplayStart" => {
                    self.set(self.game, p.game_started, V::B(true));
                    self.events.push(Ev::Start);
                    V::Null
                }
                "sendMessage" => {
                    let V::R(c) = args[0] else { panic!() };
                    self.events.push(Ev::Send(c));
                    V::Null
                }
                _ => panic!("unexpected call fn@{} {name}", f.0),
            }
        }
        fn exec(&mut self, f: RefFun, args: Vec<V>) -> V {
            let code = self.code;
            let func = &code.functions[fun_index(code, f).unwrap()];
            let mut r: Vec<V> = vec![V::Null; func.regs.len()];
            for (i, a) in args.into_iter().enumerate() {
                r[i] = a;
            }
            let int = |v: &V| match v {
                V::I(i) => *i,
                _ => panic!("not an int: {v:?}"),
            };
            let mut pc = 0usize;
            loop {
                let op = &func.ops[pc];
                pc += 1;
                let jump = |pc: &mut usize, off: i32| *pc = (*pc as i64 + off as i64) as usize;
                let rg = |x: &Reg| x.0 as usize;
                match op {
                    Opcode::Nop | Opcode::Label | Opcode::EndTrap { .. } | Opcode::Trap { .. } => {}
                    Opcode::Ret { ret } => return r[rg(ret)].clone(),
                    Opcode::Mov { dst, src }
                    | Opcode::UnsafeCast { dst, src }
                    | Opcode::SafeCast { dst, src }
                    | Opcode::ToDyn { dst, src }
                    | Opcode::ToVirtual { dst, src } => r[rg(dst)] = r[rg(src)].clone(),
                    Opcode::NullCheck { reg } => {
                        assert!(
                            r[rg(reg)] != V::Null,
                            "null access fn@{} op {}",
                            f.0,
                            pc - 1
                        )
                    }
                    Opcode::Null { dst } | Opcode::Type { dst, .. } => r[rg(dst)] = V::Null,
                    Opcode::Bool { dst, value } => r[rg(dst)] = V::B(value.0),
                    Opcode::Int { dst, ptr } => r[rg(dst)] = V::I(code.ints[ptr.0]),
                    Opcode::Float { dst, ptr } => r[rg(dst)] = V::F(code.floats[ptr.0]),
                    Opcode::Add { dst, a, b } => {
                        let (V::F(x), V::F(y)) = (&r[rg(a)], &r[rg(b)]) else {
                            panic!("sim: Add on non-floats")
                        };
                        r[rg(dst)] = V::F(x + y);
                    }
                    Opcode::Sub { dst, a, b } => {
                        let (V::F(x), V::F(y)) = (&r[rg(a)], &r[rg(b)]) else {
                            panic!("sim: Sub on non-floats")
                        };
                        r[rg(dst)] = V::F(x - y);
                    }
                    Opcode::Incr { dst } => r[rg(dst)] = V::I(int(&r[rg(dst)]) + 1),
                    Opcode::Decr { dst } => r[rg(dst)] = V::I(int(&r[rg(dst)]) - 1),
                    Opcode::GetThis { dst, field } => {
                        let V::R(o) = r[0] else { panic!() };
                        r[rg(dst)] = self.get(o, *field);
                    }
                    Opcode::SetThis { field, src } => {
                        let V::R(o) = r[0] else { panic!() };
                        let v = r[rg(src)].clone();
                        self.set(o, *field, v);
                    }
                    Opcode::Field { dst, obj, field } => {
                        let V::R(o) = r[rg(obj)] else {
                            panic!("null access fn@{} op {}", f.0, pc - 1)
                        };
                        r[rg(dst)] = self.get(o, *field);
                    }
                    Opcode::SetField { obj, field, src } => {
                        let V::R(o) = r[rg(obj)] else { panic!() };
                        let v = r[rg(src)].clone();
                        self.set(o, *field, v);
                    }
                    Opcode::GetGlobal { dst, global } => {
                        r[rg(dst)] = match self.globals.get(&global.0) {
                            Some(v) => v.clone(),
                            None => match code.globals_initializers.get(global) {
                                Some(&ci) => {
                                    let c = &code.constants.as_ref().unwrap()[ci];
                                    V::S(code.strings[c.fields[0]].to_string())
                                }
                                None => match &code.types[code.globals[global.0].0] {
                                    Type::Bool => V::B(false),
                                    Type::F64 => V::F(0.0),
                                    _ => V::Null,
                                },
                            },
                        }
                    }
                    Opcode::SetGlobal { global, src } => {
                        self.globals.insert(global.0, r[rg(src)].clone());
                    }
                    Opcode::EnumIndex { dst, value } => {
                        let V::E(i) = r[rg(value)] else { panic!() };
                        r[rg(dst)] = V::I(i as i32);
                    }
                    Opcode::MakeEnum { dst, construct, .. } => r[rg(dst)] = V::E(construct.0),
                    Opcode::Switch { reg, offsets, end } => {
                        let i = int(&r[rg(reg)]);
                        match offsets.get(i as usize) {
                            Some(o) if i >= 0 => jump(&mut pc, *o),
                            _ => jump(&mut pc, *end),
                        }
                    }
                    Opcode::GetArray { dst, array, index } => {
                        let V::R(a) = r[rg(array)] else { panic!() };
                        let i = int(&r[rg(index)]) as usize;
                        r[rg(dst)] = self.list(a)[i].clone();
                    }
                    Opcode::JAlways { offset } => jump(&mut pc, *offset),
                    Opcode::JTrue { cond, offset } | Opcode::JFalse { cond, offset } => {
                        let want = matches!(op, Opcode::JTrue { .. });
                        if r[rg(cond)] == V::B(want) {
                            jump(&mut pc, *offset);
                        }
                    }
                    Opcode::JNull { reg, offset } | Opcode::JNotNull { reg, offset } => {
                        let want = matches!(op, Opcode::JNull { .. });
                        if (r[rg(reg)] == V::Null) == want {
                            jump(&mut pc, *offset);
                        }
                    }
                    Opcode::JEq { a, b, offset } | Opcode::JNotEq { a, b, offset } => {
                        let want = matches!(op, Opcode::JEq { .. });
                        if (r[rg(a)] == r[rg(b)]) == want {
                            jump(&mut pc, *offset);
                        }
                    }
                    Opcode::JNotLt { a, b, offset } => {
                        let (V::F(x), V::F(y)) = (&r[rg(a)], &r[rg(b)]) else {
                            panic!("sim: JNotLt on non-floats")
                        };
                        if x.partial_cmp(y) != Some(std::cmp::Ordering::Less) {
                            jump(&mut pc, *offset);
                        }
                    }
                    Opcode::JSGte { a, b, offset }
                    | Opcode::JSLt { a, b, offset }
                    | Opcode::JULt { a, b, offset } => {
                        if let (V::F(x), V::F(y), Opcode::JSLt { .. }) = (&r[rg(a)], &r[rg(b)], op)
                        {
                            if x < y {
                                jump(&mut pc, *offset);
                            }
                            continue;
                        }
                        let (x, y) = (int(&r[rg(a)]), int(&r[rg(b)]));
                        let hit = match op {
                            Opcode::JSGte { .. } => x >= y,
                            Opcode::JSLt { .. } => x < y,
                            _ => (x as u32) < (y as u32),
                        };
                        if hit {
                            jump(&mut pc, *offset);
                        }
                    }
                    Opcode::Call0 { dst, fun } => r[rg(dst)] = self.call(*fun, vec![]),
                    Opcode::Call1 { dst, fun, arg0 } => {
                        let a = vec![r[rg(arg0)].clone()];
                        r[rg(dst)] = self.call(*fun, a);
                    }
                    Opcode::Call2 {
                        dst,
                        fun,
                        arg0,
                        arg1,
                    } => {
                        let a = vec![r[rg(arg0)].clone(), r[rg(arg1)].clone()];
                        r[rg(dst)] = self.call(*fun, a);
                    }
                    Opcode::Call3 {
                        dst,
                        fun,
                        arg0,
                        arg1,
                        arg2,
                    } => {
                        let a = [arg0, arg1, arg2]
                            .iter()
                            .map(|x| r[rg(x)].clone())
                            .collect();
                        r[rg(dst)] = self.call(*fun, a);
                    }
                    o => panic!("sim: unsupported op fn@{} {o:?}", f.0),
                }
            }
        }
    }

    fn images() -> Option<(Bytecode, Bytecode)> {
        let image = game()?;
        let orig = read(&image);
        let mut code = read(&image);
        patch_ready_start(&mut code);
        Some((orig, code))
    }

    /// The 2026-11-02 reload: a 4-player save, C's client never reconnects.
    /// Vanilla waits 120 s; patched, WAIT_ABSENT (15 s) after A and B are ready
    /// C is skipped and gameplay starts for A and B. A client that connects
    /// meanwhile restarts the wait.
    #[test]
    fn player_who_never_connects_is_waited_for_a_while() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        for (img, fixed) in [(&orig, false), (&code, true)] {
            let nf = fixed.then_some(orig.functions.len());
            let mut s = Sim::new(img, &p, &["host", "a", "b", "c"], nf);
            s.now = 10.0;
            s.set(s.game, s.server_start_f, V::F(10.0));
            let a = s.connect("a");
            s.frame();
            s.ready(a);
            s.now = 20.0;
            s.frame();
            // b still loading: no wait yet
            let b = s.connect("b");
            s.now = 40.0;
            s.frame();
            s.ready(b);
            assert_eq!(s.ready_uids(), ["a", "b"]);
            s.now = 41.0;
            s.frame(); // the wait starts here
            s.now = 41.0 + WAIT_ABSENT - 1.0;
            s.frame();
            assert!(!s.started(), "still within the grace period");
            s.now = 41.0 + WAIT_ABSENT + 0.5;
            s.frame();
            assert_eq!(s.started(), fixed, "fixed={fixed}");
            if fixed {
                assert_eq!(s.ready_uids(), ["a", "b"]);
                assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(b)]);
            }
        }
        // A newly connected client that is still loading restarts the wait.
        let mut s = Sim::new(
            &code,
            &p,
            &["host", "a", "b", "c"],
            Some(orig.functions.len()),
        );
        s.now = 10.0;
        let a = s.connect("a");
        s.ready(a);
        s.frame(); // wait starts at 10
        s.now = 10.0 + WAIT_ABSENT - 5.0;
        let b = s.connect("b");
        s.frame(); // b loading: wait cleared
        s.now = 10.0 + WAIT_ABSENT + 1.0;
        s.frame();
        assert!(!s.started(), "b is loading");
        s.ready(b);
        s.frame(); // wait restarts here
        s.now += WAIT_ABSENT - 1.0;
        s.frame();
        assert!(!s.started());
        s.now += 2.0;
        s.frame();
        assert!(s.started());
        assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(b)]);
    }

    /// A 2-player save whose only guest never comes back: empty host.clients
    /// still starts the 15 s grace timer and starts gameplay.
    #[test]
    fn only_guest_who_never_connects() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        for (img, fixed) in [(&orig, false), (&code, true)] {
            let nf = fixed.then_some(orig.functions.len());
            let mut s = Sim::new(img, &p, &["host", "a"], nf);
            s.now = 10.0;
            s.set(s.game, s.server_start_f, V::F(10.0));
            s.frame(); // the wait starts here
            s.now = 10.0 + WAIT_ABSENT - 1.0;
            s.frame();
            assert!(!s.started(), "still within the grace period");
            s.now = 10.0 + WAIT_ABSENT + 0.5;
            s.frame();
            assert_eq!(s.started(), fixed, "fixed={fixed}");
            if fixed {
                assert_eq!(s.events, [Ev::Start]);
            }
        }
    }

    /// Host + A + B load a save; B's client drops before ReadyToStart.
    /// Vanilla waits 120 s; patched, the next frame skips B and starts for A.
    #[test]
    fn player_who_left_is_not_waited_for() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        for (img, fixed) in [(&orig, false), (&code, true)] {
            let nf = fixed.then_some(orig.functions.len());
            let mut s = Sim::new(img, &p, &["host", "a", "b"], nf);
            let a = s.connect("a");
            let b = s.connect("b");
            s.frame();
            s.ready(a);
            s.frame();
            assert!(!s.started(), "B is still connected and loading");
            s.drop_client(b);
            for _ in 0..3 {
                s.frame();
            }
            assert_eq!(s.started(), fixed);
            if fixed {
                assert_eq!(s.events, [Ev::Start, Ev::Send(a)]);
                assert_eq!(s.ready_uids(), ["a"]);
                // B comes back: a late joiner, started on its own ReadyToStart.
                let b2 = s.connect("b");
                s.frame();
                s.ready(b2);
                assert_eq!(s.events[2..], [Ev::Send(b2)]);
            } else {
                assert!(s.events.is_empty());
            }
        }
    }

    /// B leaves first, then A gets ready: A's ReadyToStart immediately starts.
    #[test]
    fn left_before_the_others_were_ready() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        let a = s.connect("a");
        let b = s.connect("b");
        s.frame();
        s.drop_client(b);
        s.frame();
        assert!(!s.started());
        assert!(s.ready_uids().is_empty());
        s.ready(a);
        assert!(s.started());
        assert_eq!(s.events, [Ev::Start, Ev::Send(a)]);
    }

    /// Nobody leaves: frames change nothing, the last ReadyToStart starts.
    #[test]
    fn normal_load_is_unchanged() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        let a = s.connect("a");
        s.frame();
        let b = s.connect("b");
        s.frame();
        s.ready(b);
        s.frame();
        assert!(!s.started());
        s.ready(a);
        assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(b)]);
    }

    /// B reconnects during the wait: never skipped while connected, and its
    /// second ReadyToStart does not start without A.
    #[test]
    fn reconnect_during_wait_counts_once() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        let a = s.connect("a");
        let b = s.connect("b");
        s.frame();
        s.ready(b);
        s.drop_client(b);
        let b2 = s.connect("b");
        s.frame();
        assert!(s.ready_uids().is_empty(), "stale B cleared on reconnect");
        s.ready(b2);
        s.frame();
        assert!(!s.started(), "A is not ready yet");
        assert_eq!(s.ready_uids(), ["b"]);
        s.ready(a);
        assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(b2)]);
    }

    /// B leaves, then reconnects while A still loads. A's ReadyToStart must not
    /// start (and message) the loading B2: B2 is waited for until its own
    /// ReadyToStart (even with no frame in between!).
    #[test]
    fn forced_player_back_waits_for_its_own_ready() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        let a = s.connect("a");
        let b = s.connect("b");
        s.frame();
        s.drop_client(b);
        s.frame();
        let b2 = s.connect("b");
        s.ready(a);
        assert!(!s.started(), "B2 is still loading");
        s.frame();
        assert!(!s.started());
        s.ready(b2);
        assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(b2)]);
    }

    /// B was ready, then reconnects (even before the next frame): its new
    /// connection is not ready yet, so A's ReadyToStart must not start gameplay.
    #[test]
    fn ready_player_back_waits_for_its_own_ready() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        for with_frame in [true, false] {
            let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
            let a = s.connect("a");
            let b = s.connect("b");
            s.frame();
            s.ready(b);
            s.drop_client(b);
            let b2 = s.connect("b");
            if with_frame {
                s.frame();
            }
            s.ready(a);
            assert!(!s.started(), "B2 is still loading (with_frame={with_frame})");
            s.ready(b2);
            assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(b2)]);
        }
    }

    /// B connects and drops before Game.start() returns (host_ready is false):
    /// update frames before start() never start gameplay, and once start()
    /// finishes B is remembered as having left and skipped immediately.
    #[test]
    fn left_before_the_host_was_ready() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        // Re-reset without calling HOST_LOADED: host is still inside start().
        s.call(s.fun(k::RESET), vec![]);
        let a = s.connect("a");
        let b = s.connect("b");
        s.frame();
        s.drop_client(b);
        s.frame();
        s.ready(a);
        assert!(!s.started(), "host has not finished start() yet");
        s.call(s.fun(k::HOST_LOADED), vec![V::R(s.game)]);
        s.frame();
        assert!(s.started());
        assert_eq!(s.events, [Ev::Start, Ev::Send(a)]);
    }

    /// A user removed in the lobby or unknown is never waited for.
    #[test]
    fn removed_or_unknown_user_is_not_counted() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "r"], Some(orig.functions.len()));
        let r = s.removed;
        s.list(r).push(V::S("r".into()));
        let a = s.connect("a");
        let rc = s.connect("r");
        let x = s.arrive("x");
        s.frame();
        s.drop_client(rc);
        s.drop_client(x);
        s.frame();
        assert!(!s.started());
        s.ready(a);
        assert_eq!(s.events, [Ev::Start, Ev::Send(a)]);
    }

    /// A host reload rebuilds options.multi without playersRemoved; the lobby's
    /// list is restored and A alone starts it without waiting.
    #[test]
    fn reload_keeps_absent_players() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(
            &code,
            &p,
            &["host", "a", "r1", "r2"],
            Some(orig.functions.len()),
        );
        let r = s.removed;
        s.list(r).push(V::S("r1".into()));
        s.list(r).push(V::S("r2".into()));
        s.frame();
        let multi = s.obj();
        s.reload_host(multi);
        // No frame between the reload and A's ReadyToStart.
        let a = s.connect("a");
        s.ready(a);
        assert_eq!(s.get(multi, p.multi_removed.0), V::R(r));
        assert_eq!(s.events, [Ev::Start, Ev::Send(a)]);
    }

    /// B and C are absent at the load, B drops in once the game runs, the host
    /// reloads: B is no longer listed as removed (removingPlayers would give B's
    /// units and items to the host), the start waits for B, C stays listed.
    #[test]
    fn reload_keeps_a_dropped_in_player() {
        for image in both() {
            let orig = read(&image);
            let mut code = read(&image);
            patch_ready_start(&mut code);
            let p = plan(&orig).expect("plan");
            let nf = orig.functions.len();
            let mut s = Sim::new(&code, &p, &["host", "a", "b", "c"], Some(nf));
            let r = s.removed;
            s.list(r).push(V::S("b".into()));
            s.list(r).push(V::S("c".into()));
            let a = s.connect("a");
            s.ready(a);
            assert!(s.started());
            assert_eq!(s.list(r).len(), 2, "both were absent at the start");
            // gameplayStart -> removingPlayers takes the listed players out.
            let players = s.players;
            s.list(players).truncate(2);
            let b = s.connect("b");
            assert_eq!(s.list(r).clone(), [V::S("c".into())]);
            s.ready(b);
            s.frame();
            assert_eq!(s.list(r).clone(), [V::S("c".into())]);

            s.events.clear();
            let clients = s.clients;
            s.list(clients).clear();
            s.owners.clear();
            let multi = s.obj();
            s.reload_host(multi);
            let (a, b) = (s.connect("a"), s.connect("b"));
            s.ready(a);
            assert!(!s.started(), "started while B was still loading");
            s.ready(b);
            assert_eq!(s.get(multi, p.multi_removed.0), V::R(r));
            assert_eq!(s.list(r).clone(), [V::S("c".into())]);
            assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(b)]);
        }
    }

    /// An absent player who came back before the reload is taken off the
    /// remembered playersRemoved list when it sends ReadyToStart.
    #[test]
    fn reload_counts_a_returned_absent_player() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(
            &code,
            &p,
            &["host", "a", "r1", "r2"],
            Some(orig.functions.len()),
        );
        let r = s.removed;
        s.list(r).push(V::S("r1".into()));
        s.list(r).push(V::S("r2".into()));
        s.frame();
        let multi = s.obj();
        s.reload_host(multi);
        let a = s.connect("a");
        let c1 = s.connect("r1");
        s.ready(c1);
        assert_eq!(s.list(r).clone(), [V::S("r2".into())]);
        assert!(s.events.is_empty(), "started without A: {:?}", s.events);
        s.ready(a);
        assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(c1)]);
    }

    /// A solo game (no options.multi) forgets the remembered list.
    #[test]
    fn solo_forgets_absent_players() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "r1"], Some(orig.functions.len()));
        let r = s.removed;
        s.list(r).push(V::S("r1".into()));
        s.frame();
        let opt = match s.get(s.game, p.game_options.0) {
            V::R(o) => o,
            v => panic!("options {v:?}"),
        };
        s.set(opt, p.opt_multi.0, V::Null);
        s.frame();
        let multi = s.obj();
        s.set(opt, p.opt_multi.0, V::R(multi));
        s.frame();
        assert_eq!(s.get(multi, p.multi_removed.0), V::Null);
    }

    /// Host + A + B known, J1 + J2 still joining (Join not handled yet).
    /// Vanilla starts on B's ReadyToStart and sends ReadyToStart to unsynced
    /// J1 and J2; patched, the start waits until both joined and are ready.
    #[test]
    fn joining_players_are_waited_for() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        for (img, fixed) in [(&orig, false), (&code, true)] {
            let nf = fixed.then_some(orig.functions.len());
            let mut s = Sim::new(img, &p, &["host", "a", "b"], nf);
            let a = s.connect("a");
            let b = s.connect("b");
            let j1 = s.arrive("j1");
            let j2 = s.arrive("j2");
            s.frame();
            s.ready(a);
            s.ready(b);
            s.frame();
            let all = [
                Ev::Start,
                Ev::Send(a),
                Ev::Send(b),
                Ev::Send(j1),
                Ev::Send(j2),
            ];
            if !fixed {
                assert_eq!(s.events, all, "vanilla starts the unsynced");
                continue;
            }
            assert!(!s.started(), "J1, J2 have not joined");
            s.join(j1);
            s.frame();
            assert!(!s.started(), "J2 has not joined");
            s.join(j2);
            s.frame();
            assert!(!s.started(), "J1, J2 joined, not ready");
            s.ready(j1);
            s.frame();
            assert!(!s.started(), "J2 is not ready");
            s.ready(j2);
            assert_eq!(s.events, all);
        }
    }

    /// A 1-player host session (`playerCount == 1`) with a parked Join waits
    /// until that client finishes joining (or drops).
    #[test]
    fn single_player_host_waits_for_parked_join() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host"], Some(orig.functions.len()));
        let j = s.arrive("j");
        // Simulate the patched `playerCount == 1` branch calling checkPlayersReady.
        s.call(p.check_ready, vec![V::R(s.game)]);
        assert!(!s.started(), "parked joiner must hold start");
        s.join(j);
        s.frame();
        assert!(!s.started(), "joined guest is still loading");
        s.ready(j);
        assert_eq!(s.events, [Ev::Start, Ev::Send(j)]);
    }

    /// The start is held for J, whose Join never comes: J drops and the next
    /// frame starts.
    #[test]
    fn joining_player_who_drops_is_not_waited_for() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        let a = s.connect("a");
        let b = s.connect("b");
        let j = s.arrive("j");
        s.frame();
        s.ready(a);
        s.ready(b);
        for _ in 0..3 {
            s.frame();
        }
        assert!(!s.started(), "J is still connected");
        s.drop_client(j);
        s.frame();
        assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(b)]);
        // J comes back: a late joiner, started on its own ReadyToStart.
        let j2 = s.connect("j");
        s.ready(j2);
        assert_eq!(s.events[3..], [Ev::Send(j2)]);
    }

    /// The start goes only to clients whose ReadyToStart was accepted: R,
    /// removed in the lobby, came back and is still loading when A is ready.
    /// Its Join gave it its player back, so the start waits for R too.
    #[test]
    fn start_goes_only_to_ready_clients() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "r"], Some(orig.functions.len()));
        let removed = s.removed;
        s.list(removed).push(V::S("r".into()));
        let a = s.connect("a");
        let r = s.connect("r");
        s.frame();
        s.ready(a);
        assert!(!s.started(), "started while R was still loading");
        s.ready(r);
        assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(r)]);
    }

    /// R, removed in the lobby, holds nothing up while absent. Once its Join is
    /// done the start waits for R as for any other player -
    /// for its ReadyToStart, for a reconnect's, and not at all once it is gone.
    #[test]
    fn a_removed_player_who_rejoins_is_waited_for_like_the_others() {
        for image in both() {
            let orig = read(&image);
            let mut code = read(&image);
            patch_ready_start(&mut code);
            let p = plan(&orig).expect("plan");
            let nf = orig.functions.len();
            for case in ["never back", "ready first", "drops", "drops last", "reconnects"] {
                let mut s = Sim::new(&code, &p, &["host", "a", "r"], Some(nf));
                let removed = s.removed;
                s.list(removed).push(V::S("r".into()));
                let a = s.connect("a");
                s.frame();
                if case == "never back" {
                    s.ready(a);
                    assert_eq!(s.events, [Ev::Start, Ev::Send(a)], "{case}");
                    assert_eq!(s.list(removed).clone(), [V::S("r".into())]);
                    continue;
                }
                let r = s.connect("r");
                s.frame();
                assert!(s.list(removed).is_empty(), "{case}");
                match case {
                    "ready first" => {
                        s.ready(r);
                        assert!(!s.started(), "{case}: A is still loading");
                        s.ready(a);
                        assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(r)]);
                    }
                    "drops" => {
                        s.drop_client(r);
                        s.frame();
                        s.ready(a);
                        assert_eq!(s.events, [Ev::Start, Ev::Send(a)], "{case}");
                    }
                    "drops last" => {
                        s.ready(a);
                        assert!(!s.started(), "{case}: R is still loading");
                        s.drop_client(r);
                        s.frame();
                        assert_eq!(s.events, [Ev::Start, Ev::Send(a)], "{case}");
                    }
                    _ => {
                        s.drop_client(r);
                        let r2 = s.connect("r");
                        s.ready(a);
                        s.frame();
                        assert!(!s.started(), "{case}: R2 is still loading");
                        s.ready(r2);
                        assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(r2)]);
                    }
                }
            }
        }
    }

    /// Overlapping connections for the same UID in host.clients:
    /// (a) stale dead c1 (never Ready) + fresh c2 (joined & Ready) -> starts
    ///     and messages only c2, never wiped by stale c1;
    /// (b) ready c1 + fresh c2 (reconnecting, not Ready yet) -> holds until c2
    ///     joins and sends ReadyToStart.
    #[test]
    fn overlapping_connections_same_uid() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        // (a) Stale dead c1 + new ready c2
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        let a = s.connect("a");
        let _b1 = s.arrive("b"); // stale dead connection, never finished Join/Ready
        let b2 = s.connect("b"); // fresh connection for "b"
        s.frame();
        s.ready(b2);
        s.frame();
        assert!(!s.started(), "A is not ready yet");
        assert_eq!(s.ready_uids(), ["b"], "stale b1 must not wipe b2's ready");
        s.ready(a);
        assert_eq!(
            s.events,
            [Ev::Start, Ev::Send(a), Ev::Send(b2)],
            "only ready clients receive ReadyToStart"
        );
        // (b) Ready c1 still in host.clients while fresh c2 connects
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        let a = s.connect("a");
        let b1 = s.connect("b");
        s.ready(b1);
        let b2 = s.arrive("b");
        s.frame();
        s.ready(a);
        assert!(!s.started(), "fresh b2 has not joined/readied yet");
        s.join(b2);
        s.frame();
        assert!(!s.started(), "fresh b2 is still loading");
        s.ready(b2);
        assert_eq!(
            s.events,
            [Ev::Start, Ev::Send(a), Ev::Send(b2)],
            "superseded b1 must not receive ReadyToStart"
        );
        // (c) Ready b1 + fresh b2 that drops before Ready -> b1 keeps its
        // accepted Ready and starts immediately once b2 is gone.
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        let a = s.connect("a");
        let b1 = s.connect("b");
        s.ready(b1);
        let b2 = s.arrive("b");
        s.frame();
        s.ready(a);
        assert!(!s.started(), "b2 is still connecting");
        s.drop_client(b2);
        s.frame();
        assert_eq!(
            s.events,
            [Ev::Start, Ev::Send(a), Ev::Send(b1)],
            "b1 must retain its accepted Ready when b2 drops"
        );
    }

    /// Exiting to title and starting a new lobby (even on Steam / direct where
    /// hostID / serverID is identical) or running as a guest never inherits a
    /// previous lobby's `playersRemoved`.
    #[test]
    fn new_lobby_does_not_inherit_removed_players() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(
            &code,
            &p,
            &["host", "a", "r1"],
            Some(orig.functions.len()),
        );
        let r = s.removed;
        s.list(r).push(V::S("r1".into()));
        s.frame();
        // Exit to title (reloading == false): Game.dispose clears the cache.
        s.set(s.game, p.game_reloading, V::B(false));
        s.call(s.fun(k::ON_DISPOSE), vec![V::R(s.game)]);
        // New co-op lobby with playersRemoved == null.
        let opt = match s.get(s.game, p.game_options.0) {
            V::R(o) => o,
            v => panic!("options {v:?}"),
        };
        let multi2 = s.obj();
        s.set(opt, p.opt_multi.0, V::R(multi2));
        s.ready_arr = s.arr();
        s.set(s.game, p.game_ready, V::R(s.ready_arr));
        s.call(s.fun(k::RESET), vec![]);
        s.call(s.fun(k::HOST_LOADED), vec![V::R(s.game)]);
        s.frame();
        assert_eq!(
            s.get(multi2, p.multi_removed.0),
            V::Null,
            "new lobby must not inherit old playersRemoved"
        );
        // Even without a dispose call, a new Game without a confirmed reload
        // does not restore old playersRemoved.
        let mut s = Sim::new(&code, &p, &["host", "a", "r1"], Some(orig.functions.len()));
        let r = s.removed;
        s.list(r).push(V::S("r1".into()));
        s.frame();
        let opt = match s.get(s.game, p.game_options.0) {
            V::R(o) => o,
            v => panic!("options {v:?}"),
        };
        let multi3 = s.obj();
        s.set(opt, p.opt_multi.0, V::R(multi3));
        s.frame();
        assert_eq!(s.get(multi3, p.multi_removed.0), V::Null);
        // A guest (isAuth == false) must not get playersRemoved mutated even
        // if a host reload flag were armed earlier.
        let mut s = Sim::new(&code, &p, &["host", "a", "r1"], Some(orig.functions.len()));
        let r = s.removed;
        s.list(r).push(V::S("r1".into()));
        s.frame();
        s.set(s.game, p.game_reloading, V::B(true));
        s.call(s.fun(k::ON_DISPOSE), vec![V::R(s.game)]);
        s.set(s.game, p.game_reloading, V::B(false));
        let opt = match s.get(s.game, p.game_options.0) {
            V::R(o) => o,
            v => panic!("options {v:?}"),
        };
        let guest_multi = s.obj();
        s.set(opt, p.opt_multi.0, V::R(guest_multi));
        s.set(s.game, p.game_auth, V::B(false));
        s.frame();
        assert_eq!(s.get(guest_multi, p.multi_removed.0), V::Null);
    }

    /// An early ReadyToStart received before Join finishes (e.g. while Join is
    /// parked) is ignored and must not count after Join replays.
    #[test]
    fn early_ready_before_join_is_ignored() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        let a = s.connect("a");
        let b = s.arrive("b"); // Join parked / not finished yet
        s.ready(b); // premature ReadyToStart
        assert!(s.ready_uids().is_empty(), "premature Ready must be ignored");
        s.join(b);
        s.ready(a);
        s.frame();
        assert!(!s.started(), "B must send ReadyToStart after Join");
        s.ready(b);
        assert_eq!(s.events, [Ev::Start, Ev::Send(a), Ev::Send(b)]);
    }

    /// A client that completes Join and drops between two update frames is
    /// already recorded in seen_u and skipped immediately (no 15 s wait).
    #[test]
    fn join_and_drop_between_frames_is_not_waited_for() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(&code, &p, &["host", "a", "b"], Some(orig.functions.len()));
        let a = s.connect("a");
        let b = s.connect("b");
        // No frame() between b's Join and b's drop!
        s.drop_client(b);
        s.ready(a);
        assert!(s.started(), "B's Join recorded seen_u so drop skips immediately");
        assert_eq!(s.events, [Ev::Start, Ev::Send(a)]);
    }

    /// Game.gameOver backup restart rebuilds options.multi without
    /// playersRemoved and calls Game.dispose without setting reloading = true;
    /// readyCopyRemoved copies playersRemoved onto the new options.multi
    /// before dispose clears the cache.
    #[test]
    fn gameover_restart_keeps_removed_players() {
        let Some((orig, code)) = images() else { return };
        let p = plan(&orig).expect("plan");
        let mut s = Sim::new(
            &code,
            &p,
            &["host", "a", "r1", "r2"],
            Some(orig.functions.len()),
        );
        let r = s.removed;
        s.list(r).push(V::S("r1".into()));
        s.list(r).push(V::S("r2".into()));
        s.frame();
        // Simulate gameOver restart: build new multi, copy removed, dispose
        // with reloading == false, then start new Game with that multi.
        let new_multi = s.obj();
        s.call(s.fun(k::COPY_REMOVED), vec![V::R(s.game), V::R(new_multi)]);
        assert_eq!(s.get(new_multi, p.multi_removed.0), V::R(r));
        s.set(s.game, p.game_reloading, V::B(false));
        s.call(s.fun(k::ON_DISPOSE), vec![V::R(s.game)]);
        let opt = match s.get(s.game, p.game_options.0) {
            V::R(o) => o,
            v => panic!("options {v:?}"),
        };
        s.set(opt, p.opt_multi.0, V::R(new_multi));
        s.ready_arr = s.arr();
        s.set(s.game, p.game_ready, V::R(s.ready_arr));
        s.set(s.game, p.game_started, V::B(false));
        s.call(s.fun(k::RESET), vec![]);
        s.call(s.fun(k::HOST_LOADED), vec![V::R(s.game)]);
        let a = s.connect("a");
        s.ready(a);
        assert_eq!(s.events, [Ev::Start, Ev::Send(a)]);
    }
}
