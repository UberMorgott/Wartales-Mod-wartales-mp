// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Surfaces diagnostic `lobby/resolveShortCode` errors from our local master in
// `TitleScreen` instead of Wartales collapsing every failure into
// `JoinError.InvalidCode` ("Found no game session linked to this invite code.").
//
// Vanilla flow when joining by code:
//   TitleScreen.joinWithCode2 -> submit closure -> Lobby.joinCode(code, onDone)
//     -> mpman.Lobby.requestByShortCode -> mpman.client.MPLobby.requestByShortCode
//     -> MPApi.send("lobby/resolveShortCode", ..., onErr)
//
// When our master answers with an error (e.g. "Cannot reach the host: ...",
// "No answer from the host ... Send the host this reply code: ...",
// "Reply code accepted: ...", "Steam relay not ready yet ..."):
//   1. `MPApi.send`'s error closure sets `api.lastError = "lobby/resolveShortCode(" + err + ")"`
//      and invokes `onErr` (the failure closure of `MPLobby.requestByShortCode`).
//   2. `onErr` calls `cb(null)` -> `Lobby.joinCode`'s closure calls
//      `onDone(null, JoinError.InvalidCode)` -> `TitleScreen.message(Lobby.getErrorMessage(err), null)`.
//
// The pass:
//   1. Allocates one `String` global `join_err_msg` (cleared to `null` at
//      `Lobby.joinCode` entry and `Game.dispose` entry so stale text can never
//      leak across attempts or sessions).
//   2. At the start of `MPLobby.requestByShortCode`'s failure closure, passes
//      the captured `MPApi` (capture enum field 3) to `capture_join_error(api)`:
//      unwraps `"lobby/resolveShortCode(" ... ")"`, ignores empty / `"null"` /
//      `"Invalid join code"` (so genuine invalid codes keep the localized
//      `JoinError.InvalidCode` popup), HTML-escapes for `Confirm`'s HtmlText,
//      and stores the diagnostic string in `join_err_msg`.
//   3. Inside `TitleScreen.joinWithCode2`'s result callback (`lobby == null`
//      branch), before `Lobby.getErrorMessage(err)`: if `join_err_msg != null`,
//      consumes it (clears to `null`) and, when `err == JoinError.InvalidCode`,
//      skips `getErrorMessage` and passes it straight to `TitleScreen.message`.
//      A `checkJoinLobby` failure (`mod_version.rs`'s `mpModError`) never runs
//      the failure closure and starts after `Lobby.joinCode` cleared the global,
//      so `mpModError` is never clobbered.
//
// Validated before editing; a mismatch skips the pass (logged).

use super::*;
use crate::asm::{push_fn, Asm, Regs};
use crate::diag::static_fn;
use crate::job_xp::{const_str, str_global};
use hlbc::types::RefEnumConstruct;

const RESOLVE_CMD: &str = "lobby/resolveShortCode";
const PREFIX: &str = "lobby/resolveShortCode(";
const SUFFIX: &str = ")";
const IGNORE_INVALID: &str = "Invalid join code";
const IGNORE_NULL: &str = "null";

struct Plan {
    str_t: RefType,
    void_t: RefType,
    bool_t: RefType,
    i32_t: RefType,
    null_i32_t: RefType,
    ref_bool_t: RefType,
    mpapi_t: RefType,
    last_error_f: RefField,
    str_len_f: RefField,
    str_substr: RefFun,
    str_compare: RefFun,
    starts_with: RefFun,
    ends_with: RefFun,
    html_escape: RefFun,
    /// `MPLobby.requestByShortCode` failure closure (`fn@51143` HL / `fn@51084` SDL).
    err_cb_fi: usize,
    /// `TitleScreen.joinWithCode2` result callback (`fn@14616` HL / SDL).
    result_cb_fi: usize,
    /// String register in `result_cb` passed to `TitleScreen.message`.
    result_msg_reg: Reg,
    /// Constructor index of `JoinError.InvalidCode`.
    invalid_code_idx: i32,
    /// `Lobby.joinCode` function index.
    join_code_fi: usize,
    /// `Game.dispose` function index.
    gd_fi: usize,
    dbg_file: usize,
}

fn plan(code: &Bytecode) -> Result<Plan> {
    let str_t = obj_type(code, "String")?;
    let void_t = prim_type(code, "Void", |t| matches!(t, Type::Void))?;
    let bool_t = prim_type(code, "Bool", |t| matches!(t, Type::Bool))?;
    let i32_t = prim_type(code, "I32", |t| matches!(t, Type::I32))?;
    let dyn_t = prim_type(code, "Dyn", |t| matches!(t, Type::Dyn))?;

    let str_len_f = typed(code, str_t, "length", i32_t)?;
    let str_substr = method(code, str_t, "substr")?.findex;
    let (sub_args, sub_ret) = sig(code, str_substr)?;
    let [a0, a1, null_i32_t] = sub_args[..] else {
        bail!("String.substr: unexpected arity");
    };
    if a0 != str_t
        || a1 != i32_t
        || sub_ret != str_t
        || !matches!(code.types[null_i32_t.0], Type::Null(t) if t == i32_t)
    {
        bail!("String.substr: unexpected signature");
    }

    let str_compare = method(code, str_t, "__compare")?.findex;
    if sig(code, str_compare)? != (vec![str_t, dyn_t], i32_t) {
        bail!("String.__compare: unexpected signature");
    }

    let starts_with = static_fn(code, "$StringTools", "startsWith")?.findex;
    if sig(code, starts_with)? != (vec![str_t, str_t], bool_t) {
        bail!("StringTools.startsWith: unexpected signature");
    }
    let ends_with = static_fn(code, "$StringTools", "endsWith")?.findex;
    if sig(code, ends_with)? != (vec![str_t, str_t], bool_t) {
        bail!("StringTools.endsWith: unexpected signature");
    }
    let html_escape = static_fn(code, "$StringTools", "htmlEscape")?.findex;
    let (esc_args, esc_ret) = sig(code, html_escape)?;
    let [e0, ref_bool_t] = esc_args[..] else {
        bail!("StringTools.htmlEscape: unexpected arity");
    };
    if e0 != str_t
        || esc_ret != str_t
        || !matches!(code.types[ref_bool_t.0], Type::Ref(t) if t == bool_t)
    {
        bail!("StringTools.htmlEscape: unexpected signature");
    }

    // 1. Validate MPApi.send's error closure still writes `api.lastError = cmd + "(" + err + ")"`.
    let mpapi_t = obj_type(code, "mpman.client.MPApi")?;
    let last_error_f = typed(code, mpapi_t, "lastError", str_t)?;
    let mpapi_send = method(code, mpapi_t, "send")?;
    let send_closures: Vec<RefFun> = mpapi_send
        .ops
        .iter()
        .filter_map(|o| match o {
            Opcode::InstanceClosure { fun, .. } => Some(*fun),
            _ => None,
        })
        .collect();
    let [send_err_fn] = send_closures[..] else {
        bail!(
            "MPApi.send: expected one error closure, found {}",
            send_closures.len()
        );
    };
    let send_err = &code.functions[fun_index(code, send_err_fn)?];
    let sets_last_err = send_err
        .ops
        .iter()
        .any(|o| matches!(o, Opcode::SetField { field, .. } if *field == last_error_f));
    let has_open = send_err.ops.iter().any(
        |o| matches!(o, Opcode::GetGlobal { global, .. } if const_str(code, *global) == Some("(")),
    );
    let has_close = send_err.ops.iter().any(
        |o| matches!(o, Opcode::GetGlobal { global, .. } if const_str(code, *global) == Some(")")),
    );
    if !sets_last_err || !has_open || !has_close {
        bail!(
            "MPApi.send error closure fn@{}: unexpected lastError format",
            send_err.findex.0
        );
    }

    // 2. Locate MPLobby.requestByShortCode -> login closure -> failure closure.
    let req = static_fn(code, "mpman.client.$MPLobby", "requestByShortCode")?;
    let login_closures: Vec<RefFun> = req
        .ops
        .iter()
        .filter_map(|o| match o {
            Opcode::InstanceClosure { fun, .. } => Some(*fun),
            _ => None,
        })
        .collect();
    let [login_fn] = login_closures[..] else {
        bail!(
            "MPLobby.requestByShortCode: expected one login closure, found {}",
            login_closures.len()
        );
    };
    let login = &code.functions[fun_index(code, login_fn)?];
    let send_calls: Vec<usize> = (0..login.ops.len())
        .filter(|&i| matches!(login.ops[i], Opcode::Call4 { fun, .. } if fun == mpapi_send.findex))
        .collect();
    let [send_at] = send_calls[..] else {
        bail!(
            "requestByShortCode login closure fn@{}: expected one MPApi.send call, found {}",
            login.findex.0,
            send_calls.len()
        );
    };
    let Opcode::Call4 { arg1, arg3, .. } = login.ops[send_at] else {
        unreachable!()
    };
    let is_resolve = login.ops[..send_at].iter().rev().any(|o| {
        matches!(o, Opcode::GetGlobal { dst, global } if *dst == arg1 && const_str(code, *global) == Some(RESOLVE_CMD))
    });
    if !is_resolve {
        bail!(
            "requestByShortCode login closure fn@{}: MPApi.send does not send {RESOLVE_CMD}",
            login.findex.0
        );
    }
    let err_cb_fn = login.ops[..send_at]
        .iter()
        .rev()
        .find_map(|o| match *o {
            Opcode::InstanceClosure {
                dst,
                fun,
                obj: Reg(0),
            } if dst == arg3 => Some(fun),
            _ => None,
        })
        .context("requestByShortCode: failure closure not found")?;
    let err_cb_fi = fun_index(code, err_cb_fn)?;
    let err_cb = &code.functions[err_cb_fi];
    let (err_args, err_ret) = sig(code, err_cb_fn)?;
    let [cap_t] = err_args[..] else {
        bail!(
            "requestByShortCode failure closure fn@{}: unexpected arity",
            err_cb_fn.0
        );
    };
    if err_ret != void_t {
        bail!(
            "requestByShortCode failure closure fn@{}: non-void return",
            err_cb_fn.0
        );
    }
    let Type::Enum { constructs, .. } = &code.types[cap_t.0] else {
        bail!("requestByShortCode failure closure: capture is not an enum");
    };
    let mp_lobby_t = obj_type(code, "mpman.Lobby")?;
    let cap_params = constructs
        .first()
        .context("requestByShortCode capture enum has no construct 0")?
        .params
        .as_slice();
    if cap_params.get(3) != Some(&mpapi_t) {
        bail!("requestByShortCode capture enum field 3 is not mpman.client.MPApi");
    }
    let cb_ok = cap_params.get(2).is_some_and(|t| {
        t.as_fun(code)
            .is_some_and(|ft| ft.args == [mp_lobby_t] && ft.ret == void_t)
    });
    if !cb_ok {
        bail!("requestByShortCode capture enum field 2 is not (mpman.Lobby)->Void");
    }
    // Exact vanilla 5-op shape (also guards against applying twice).
    let err_shape_ok = matches!(
        err_cb.ops.as_slice(),
        [
            Opcode::EnumField {
                dst: cb,
                value: Reg(0),
                construct: RefEnumConstruct(0),
                field: RefField(2),
            },
            Opcode::NullCheck { reg: cb_chk },
            Opcode::Null { dst: arg },
            Opcode::CallClosure {
                dst: ret_r,
                fun: cb_call,
                args,
            },
            Opcode::Ret { ret },
        ] if cb == cb_chk && cb == cb_call && args.as_slice() == [*arg] && ret == ret_r
    );
    if !err_shape_ok {
        bail!(
            "requestByShortCode failure closure fn@{}: unexpected body (or already applied)",
            err_cb_fn.0
        );
    }
    if (0..err_cb.ops.len()).any(|i| jump_targets(err_cb, i).contains(&0)) {
        bail!(
            "requestByShortCode failure closure fn@{}: jump targets op 0",
            err_cb_fn.0
        );
    }
    let dbg_file = err_cb
        .debug_info
        .as_ref()
        .and_then(|d| d.first())
        .map(|&(f, _)| f)
        .context("requestByShortCode failure closure: no debug info")?;

    // 3. Locate Lobby.joinCode, TitleScreen.joinWithCode2 -> submit closure -> result callback.
    let join_code = static_fn(code, "$Lobby", "joinCode")?;
    let join_code_fi = fun_index(code, join_code.findex)?;
    let (jc_args, jc_ret) = sig(code, join_code.findex)?;
    if jc_args.len() != 2 || jc_args[0] != str_t || jc_ret != void_t {
        bail!("Lobby.joinCode: unexpected signature");
    }
    if (0..join_code.ops.len()).any(|i| jump_targets(join_code, i).contains(&0)) {
        bail!("Lobby.joinCode: a jump targets op 0");
    }

    let title_t = obj_type(code, "ui.win.TitleScreen")?;
    let join_w2 = method(code, title_t, "joinWithCode2")?;
    let submit_fns: Vec<usize> = join_w2
        .ops
        .iter()
        .filter_map(|o| match o {
            Opcode::StaticClosure { fun, .. } | Opcode::InstanceClosure { fun, .. } => {
                fun_index(code, *fun).ok()
            }
            _ => None,
        })
        .filter(|&fi| calls(&code.functions[fi], join_code.findex))
        .collect();
    let [submit_fi] = submit_fns[..] else {
        bail!(
            "TitleScreen.joinWithCode2: expected one closure calling Lobby.joinCode, found {}",
            submit_fns.len()
        );
    };
    let submit = &code.functions[submit_fi];
    let jc_call_at = submit
        .ops
        .iter()
        .position(|o| matches!(o, Opcode::Call2 { fun, .. } if *fun == join_code.findex))
        .context("joinWithCode2 submit closure: Lobby.joinCode call not found")?;
    let Opcode::Call2 { arg1: cb_reg, .. } = submit.ops[jc_call_at] else {
        unreachable!()
    };
    let result_cb_fn = submit.ops[..jc_call_at]
        .iter()
        .rev()
        .find_map(|o| match *o {
            Opcode::StaticClosure { dst, fun } if dst == cb_reg => Some(fun),
            _ => None,
        })
        .context("joinWithCode2 submit closure: result callback closure not found")?;
    let result_cb_fi = fun_index(code, result_cb_fn)?;
    let result_cb = &code.functions[result_cb_fi];

    let lobby_t = obj_type(code, "Lobby")?;
    let (rcb_args, rcb_ret) = sig(code, result_cb_fn)?;
    let [r0_t, join_err_t] = rcb_args[..] else {
        bail!(
            "joinWithCode2 result callback fn@{}: unexpected arity",
            result_cb_fn.0
        );
    };
    if r0_t != lobby_t || rcb_ret != void_t {
        bail!(
            "joinWithCode2 result callback fn@{}: unexpected signature",
            result_cb_fn.0
        );
    }
    let Type::Enum {
        name: je_name,
        constructs: je_constructs,
        ..
    } = &code.types[join_err_t.0]
    else {
        bail!("joinWithCode2 result callback: arg 1 is not an enum");
    };
    if s(code, *je_name) != "JoinError" {
        bail!(
            "joinWithCode2 result callback: expected JoinError, got {}",
            s(code, *je_name)
        );
    }
    let invalid_code_idx = je_constructs
        .iter()
        .position(|c| s(code, c.name) == "InvalidCode")
        .context("JoinError.InvalidCode not found")? as i32;

    let get_err_msg = static_fn(code, "$Lobby", "getErrorMessage")?.findex;
    let title_msg = static_fn(code, "ui.win.$TitleScreen", "message")?.findex;
    if sig(code, get_err_msg)? != (vec![join_err_t], str_t) {
        bail!("Lobby.getErrorMessage: unexpected signature");
    }
    let (tm_args, tm_ret) = sig(code, title_msg)?;
    if tm_args.len() != 2 || tm_args[0] != str_t || tm_ret != void_t {
        bail!("TitleScreen.message: unexpected signature");
    }

    // Exact ops 0..5 of result_cb (also guards against applying twice).
    let (
        Some(Opcode::JNotNull {
            reg: Reg(0),
            offset: 4,
        }),
        Some(Opcode::Call1 {
            dst: result_msg_reg,
            fun: f_get_err,
            arg0: Reg(1),
        }),
        Some(Opcode::Null { dst: cb_null_r }),
        Some(Opcode::Call2 {
            fun: f_title_msg,
            arg0: m_arg0,
            arg1: m_arg1,
            ..
        }),
        Some(Opcode::JAlways { .. }),
    ) = (
        result_cb.ops.first(),
        result_cb.ops.get(1),
        result_cb.ops.get(2),
        result_cb.ops.get(3),
        result_cb.ops.get(4),
    )
    else {
        bail!(
            "joinWithCode2 result callback fn@{}: unexpected op 0..5 shape (or already applied)",
            result_cb_fn.0
        );
    };
    if *f_get_err != get_err_msg
        || *f_title_msg != title_msg
        || m_arg0 != result_msg_reg
        || m_arg1 != cb_null_r
        || result_cb.regs[result_msg_reg.0 as usize] != str_t
    {
        bail!(
            "joinWithCode2 result callback fn@{}: error display block mismatch",
            result_cb_fn.0
        );
    }
    for i in 0..result_cb.ops.len() {
        if jump_targets(result_cb, i)
            .iter()
            .any(|&t| matches!(t, 1..=3))
        {
            bail!(
                "joinWithCode2 result callback fn@{}: op {i} jumps into ops 1..=3",
                result_cb_fn.0
            );
        }
    }

    let gd_fi = game_dispose_fi(code)?;
    // Ensure appending a helper function is valid before any mutation.
    next_findex(code)?;

    Ok(Plan {
        str_t,
        void_t,
        bool_t,
        i32_t,
        null_i32_t,
        ref_bool_t,
        mpapi_t,
        last_error_f,
        str_len_f,
        str_substr,
        str_compare,
        starts_with,
        ends_with,
        html_escape,
        err_cb_fi,
        result_cb_fi,
        result_msg_reg: *result_msg_reg,
        invalid_code_idx,
        join_code_fi,
        gd_fi,
        dbg_file,
    })
}

/// Builds `capture_join_error(api: mpman.client.MPApi) -> Void`.
fn add_capture_fn(code: &mut Bytecode, p: &Plan, g_msg: RefGlobal) -> Result<RefFun> {
    let g_prefix = str_global(code, p.str_t, PREFIX);
    let g_suffix = str_global(code, p.str_t, SUFFIX);
    let g_null = str_global(code, p.str_t, IGNORE_NULL);
    let g_invalid = str_global(code, p.str_t, IGNORE_INVALID);
    let i_0 = int_const(code, 0);
    let i_prefix = int_const(code, PREFIX.len() as i32);
    let i_wrap = int_const(code, (PREFIX.len() + SUFFIX.len()) as i32);

    let mut regs = Regs(vec![p.mpapi_t]);
    let api = Reg(0);
    let void = regs.r(p.void_t);
    let err = regs.r(p.str_t);
    let lit = regs.r(p.str_t);
    let ok = regs.r(p.bool_t);
    let n = regs.r(p.i32_t);
    let k = regs.r(p.i32_t);
    let n_box = regs.r(p.null_i32_t);
    let no_q = regs.r(p.ref_bool_t);

    let mut a = Asm::new();
    a.jmp(
        Opcode::JNull {
            reg: api,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::Field {
        dst: err,
        obj: api,
        field: p.last_error_f,
    });
    a.jmp(
        Opcode::JNull {
            reg: err,
            offset: 0,
        },
        "ret",
    );

    // Only accept errors actually produced by `MPApi.send("lobby/resolveShortCode", ...)`.
    a.op(Opcode::GetGlobal {
        dst: lit,
        global: g_prefix,
    });
    a.call(ok, p.starts_with, &[err, lit]);
    a.jmp(
        Opcode::JFalse {
            cond: ok,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::GetGlobal {
        dst: lit,
        global: g_suffix,
    });
    a.call(ok, p.ends_with, &[err, lit]);
    a.jmp(
        Opcode::JFalse {
            cond: ok,
            offset: 0,
        },
        "ret",
    );

    // Unwrap `"lobby/resolveShortCode("` ... `")"`.
    a.op(Opcode::Field {
        dst: n,
        obj: err,
        field: p.str_len_f,
    });
    a.op(Opcode::Int {
        dst: k,
        ptr: i_wrap,
    });
    a.op(Opcode::Sub { dst: n, a: n, b: k });
    a.op(Opcode::Int { dst: k, ptr: i_0 });
    a.jmp(
        Opcode::JSLte {
            a: n,
            b: k,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::Int {
        dst: k,
        ptr: i_prefix,
    });
    a.op(Opcode::ToDyn { dst: n_box, src: n });
    a.call(err, p.str_substr, &[err, k, n_box]);
    a.jmp(
        Opcode::JNull {
            reg: err,
            offset: 0,
        },
        "ret",
    );

    // Ignore empty, "null", and genuine "Invalid join code" so Wartales keeps
    // its localized JoinError.InvalidCode message for bad codes.
    a.op(Opcode::Field {
        dst: n,
        obj: err,
        field: p.str_len_f,
    });
    a.op(Opcode::Int { dst: k, ptr: i_0 });
    a.jmp(
        Opcode::JSLte {
            a: n,
            b: k,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::GetGlobal {
        dst: lit,
        global: g_null,
    });
    a.call(n, p.str_compare, &[err, lit]);
    a.op(Opcode::Int { dst: k, ptr: i_0 });
    a.jmp(
        Opcode::JEq {
            a: n,
            b: k,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::GetGlobal {
        dst: lit,
        global: g_invalid,
    });
    a.call(n, p.str_compare, &[err, lit]);
    a.op(Opcode::Int { dst: k, ptr: i_0 });
    a.jmp(
        Opcode::JEq {
            a: n,
            b: k,
            offset: 0,
        },
        "ret",
    );

    // Escape `&`, `<`, `>` for Confirm's h2d.HtmlText.
    a.op(Opcode::Null { dst: no_q });
    a.call(err, p.html_escape, &[err, no_q]);
    a.op(Opcode::SetGlobal {
        global: g_msg,
        src: err,
    });

    a.label("ret");
    a.op(Opcode::Ret { ret: void });

    push_fn(
        code,
        vec![p.mpapi_t],
        p.void_t,
        regs.0,
        a.finish(),
        p.dbg_file,
    )
}

fn apply(code: &mut Bytecode, p: Plan) -> Result<()> {
    let g_msg = add_global(code, p.str_t);
    let capture_fn = add_capture_fn(code, &p, g_msg)?;
    let i_inv = int_const(code, p.invalid_code_idx);

    // 1. MPLobby.requestByShortCode failure closure: capture diagnostic error before cb(null).
    {
        let f = &mut code.functions[p.err_cb_fi];
        let r_api = new_reg(f, p.mpapi_t);
        let r_void = new_reg(f, p.void_t);
        insert_ops(
            f,
            0,
            vec![
                Opcode::EnumField {
                    dst: r_api,
                    value: Reg(0),
                    construct: RefEnumConstruct(0),
                    field: RefField(3),
                },
                Opcode::Call1 {
                    dst: r_void,
                    fun: capture_fn,
                    arg0: r_api,
                },
            ],
        );
    }

    // 2. TitleScreen.joinWithCode2 result callback: on lobby == null and err == InvalidCode,
    //    consume join_err_msg once and skip Lobby.getErrorMessage(err).
    {
        let f = &mut code.functions[p.result_cb_fi];
        let r_null = new_reg(f, p.str_t);
        let r_idx = new_reg(f, p.i32_t);
        let r_inv = new_reg(f, p.i32_t);
        insert_ops(
            f,
            1,
            vec![
                Opcode::GetGlobal {
                    dst: p.result_msg_reg,
                    global: g_msg,
                },
                Opcode::JNull {
                    reg: p.result_msg_reg,
                    offset: 7,
                },
                Opcode::Null { dst: r_null },
                Opcode::SetGlobal {
                    global: g_msg,
                    src: r_null,
                },
                Opcode::JNull {
                    reg: Reg(1),
                    offset: 4,
                },
                Opcode::EnumIndex {
                    dst: r_idx,
                    value: Reg(1),
                },
                Opcode::Int {
                    dst: r_inv,
                    ptr: i_inv,
                },
                Opcode::JNotEq {
                    a: r_idx,
                    b: r_inv,
                    offset: 1,
                },
                // Skip original op 1 (`Call1 Lobby.getErrorMessage`), landing on
                // original op 2 (`Null cb; Call2 TitleScreen.message(msg, cb)`).
                Opcode::JAlways { offset: 1 },
            ],
        );
    }

    // 3. Lobby.joinCode: clear any previous error before starting a new join.
    {
        let f = &mut code.functions[p.join_code_fi];
        let r_null = new_reg(f, p.str_t);
        insert_ops(
            f,
            0,
            vec![
                Opcode::Null { dst: r_null },
                Opcode::SetGlobal {
                    global: g_msg,
                    src: r_null,
                },
            ],
        );
    }

    // 4. Game.dispose: clear join_err_msg on session teardown.
    forget_on_game_dispose(code, p.gd_fi, &[g_msg]);

    eprintln!(
        "patched join error: err_cb fn@{}, result_cb fn@{}, joinCode fn@{}, capture fn@{} (global g{})",
        code.functions[p.err_cb_fi].findex.0,
        code.functions[p.result_cb_fi].findex.0,
        code.functions[p.join_code_fi].findex.0,
        capture_fn.0,
        g_msg.0
    );
    Ok(())
}

/// Surfaces diagnostic `lobby/resolveShortCode` errors in `TitleScreen` instead
/// of swallowing them into `JoinError.InvalidCode`, or leaves `code` untouched
/// and logs why.
pub(crate) fn patch_join_error(code: &mut Bytecode) {
    let snap = asm::Snap::take(code);
    match plan(code).and_then(|p| apply(code, p)) {
        Ok(()) => {}
        Err(e) => {
            snap.restore(code);
            crate::skipped(format!("join error skipped: {e:#}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::{
        check_flow, check_types, read, same, shifted, unreachable_ops, write, Breaker, HLBOOT,
    };
    use crate::testsim::{Sim, V};

    const SDLBOOT: &str = r"D:\Steam\steamapps\common\Wartales\sdlboot.dat";

    fn images() -> Vec<(&'static str, Vec<u8>)> {
        [("hlboot", HLBOOT), ("sdlboot", SDLBOOT)]
            .into_iter()
            .filter_map(|(tag, path)| std::fs::read(path).ok().map(|b| (tag, b)))
            .collect()
    }

    #[test]
    fn patches_both_images() {
        for (tag, image) in images() {
            let orig = read(&image);
            let p = plan(&orig).unwrap_or_else(|e| panic!("{tag}: plan failed: {e:#}"));
            let orig_fns = orig.functions.len();
            let orig_globals = orig.globals.len();
            let orig_jit_names = crate::jit_names::offending(&orig).len();
            let orig_jit_globals = crate::jit_globals::offending(&orig).len();

            let mut code = read(&image);
            patch_join_error(&mut code);
            let patched = write(&code);
            let back = read(&patched);

            assert_eq!(back.functions.len(), orig_fns + 1, "{tag}: 1 helper fn");
            assert!(back.globals.len() > orig_globals, "{tag}: global added");

            let touched = [p.err_cb_fi, p.result_cb_fi, p.join_code_fi, p.gd_fi];
            for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
                assert_eq!(
                    same(a, b),
                    !touched.contains(&i),
                    "{tag}: function #{i} (fn@{})",
                    a.findex.0
                );
            }

            shifted(
                &orig.functions[p.err_cb_fi],
                &back.functions[p.err_cb_fi],
                0,
                2,
            );
            shifted(
                &orig.functions[p.result_cb_fi],
                &back.functions[p.result_cb_fi],
                1,
                9,
            );
            shifted(
                &orig.functions[p.join_code_fi],
                &back.functions[p.join_code_fi],
                0,
                2,
            );
            shifted(&orig.functions[p.gd_fi], &back.functions[p.gd_fi], 0, 2);

            for fi in [
                p.err_cb_fi,
                p.result_cb_fi,
                p.join_code_fi,
                p.gd_fi,
                orig_fns,
            ] {
                let f = &back.functions[fi];
                check_flow(f);
                check_types(&back, f, 0..f.ops.len());
                assert!(
                    unreachable_ops(f).is_empty(),
                    "{tag}: fn@{} has unreachable ops: {:?}",
                    f.findex.0,
                    unreachable_ops(f)
                );
            }

            assert_eq!(
                crate::jit_names::offending(&back).len(),
                orig_jit_names,
                "{tag}: pass introduced a jit_names NullCheck hazard"
            );
            assert_eq!(
                crate::jit_globals::offending(&back).len(),
                orig_jit_globals,
                "{tag}: pass introduced a primitive global"
            );

            // Second application skips cleanly and leaves the image untouched.
            let mut again = read(&patched);
            assert!(plan(&again).is_err(), "{tag}: applies twice");
            patch_join_error(&mut again);
            assert!(write(&again) == patched, "{tag}: second pass mutated image");
        }
    }

    #[test]
    fn refuses_broken_shapes() {
        let Some((_, image)) = images().into_iter().next() else {
            return;
        };
        let orig = read(&image);
        let p = plan(&orig).expect("plan");
        let breakers: Vec<Breaker> = vec![
            (
                "err_cb body changed",
                Box::new(move |c| {
                    c.functions[p.err_cb_fi].ops.insert(0, Opcode::Nop);
                }),
            ),
            (
                "result_cb op 1 changed",
                Box::new(move |c| {
                    c.functions[p.result_cb_fi].ops[1] = Opcode::Nop;
                }),
            ),
            (
                "joinCode jump to op 0",
                Box::new(move |c| {
                    let f = &mut c.functions[p.join_code_fi];
                    let at = f.ops.len();
                    insert_ops(
                        f,
                        at,
                        vec![Opcode::JAlways {
                            offset: -(at as i32) - 1,
                        }],
                    );
                }),
            ),
            (
                "MPApi.send error format changed",
                Box::new(move |c| {
                    let mpapi_t = obj_type(c, "mpman.client.MPApi").unwrap();
                    let send = method(c, mpapi_t, "send").unwrap();
                    let clo = send
                        .ops
                        .iter()
                        .find_map(|o| match o {
                            Opcode::InstanceClosure { fun, .. } => Some(*fun),
                            _ => None,
                        })
                        .unwrap();
                    let fi = fun_index(c, clo).unwrap();
                    for op in &mut c.functions[fi].ops {
                        if matches!(op, Opcode::SetField { field, .. } if *field == p.last_error_f)
                        {
                            *op = Opcode::Nop;
                        }
                    }
                }),
            ),
        ];
        for (why, break_it) in breakers {
            let mut code = read(&image);
            break_it(&mut code);
            let before = write(&code);
            assert!(plan(&code).is_err(), "{why}: plan unexpectedly passed");
            patch_join_error(&mut code);
            assert!(write(&code) == before, "{why}: mutated image on skip");
        }
    }

    #[test]
    fn behaviour_diagnostic_stale_mod_error_and_invalid_code() {
        for (tag, image) in images() {
            let mut code = read(&image);
            let p = plan(&code).expect("plan");
            let orig_n = code.functions.len();
            let get_err_msg = static_fn(&code, "$Lobby", "getErrorMessage")
                .unwrap()
                .findex;
            let title_msg = static_fn(&code, "ui.win.$TitleScreen", "message")
                .unwrap()
                .findex;
            let err_cb_fn = code.functions[p.err_cb_fi].findex;
            let result_cb_fn = code.functions[p.result_cb_fi].findex;
            let join_code_fn = code.functions[p.join_code_fi].findex;
            let gd_fn = code.functions[p.gd_fi].findex;

            patch_join_error(&mut code);

            let mut sim = Sim::new(
                &code,
                orig_n,
                move |c, f, args| {
                    if f == p.starts_with {
                        let (V::S(s), V::S(pre)) = (&args[0], &args[1]) else {
                            panic!("startsWith args: {args:?}");
                        };
                        return Some(V::B(s.starts_with(pre.as_str())));
                    }
                    if f == p.ends_with {
                        let (V::S(s), V::S(suf)) = (&args[0], &args[1]) else {
                            panic!("endsWith args: {args:?}");
                        };
                        return Some(V::B(s.ends_with(suf.as_str())));
                    }
                    if f == p.str_substr {
                        let (V::S(s), V::I(pos), V::I(len)) = (&args[0], &args[1], &args[2]) else {
                            panic!("substr args: {args:?}");
                        };
                        let chars: Vec<char> = s.chars().collect();
                        let start = (*pos).max(0) as usize;
                        let end = (start + (*len).max(0) as usize).min(chars.len());
                        return Some(V::S(chars[start..end].iter().collect()));
                    }
                    if f == p.str_compare {
                        let (V::S(a), V::S(b)) = (&args[0], &args[1]) else {
                            panic!("__compare args: {args:?}");
                        };
                        return Some(V::I(match a.cmp(b) {
                            std::cmp::Ordering::Less => -1,
                            std::cmp::Ordering::Equal => 0,
                            std::cmp::Ordering::Greater => 1,
                        }));
                    }
                    if f == p.html_escape {
                        let V::S(s) = &args[0] else {
                            panic!("htmlEscape args: {args:?}");
                        };
                        let esc = s
                            .replace('&', "&amp;")
                            .replace('<', "&lt;")
                            .replace('>', "&gt;");
                        return Some(V::S(esc));
                    }
                    if f == get_err_msg {
                        c.log.push(("getErrorMessage", args.to_vec()));
                        let idx = match c.key_get(&args[0], "idx") {
                            V::I(i) => i,
                            _ => -1,
                        };
                        return Some(V::S(format!("LOCALIZED_{idx}")));
                    }
                    if f == title_msg {
                        c.log.push(("message", args.to_vec()));
                        return Some(V::Null);
                    }
                    if f == RefFun(0) {
                        c.log.push(("cb", args.to_vec()));
                        return Some(V::Null);
                    }
                    None
                },
                |_, _, _| V::Null,
            );

            let invalid_code = sim.c.enm(p.invalid_code_idx, vec![]);
            let lobby_full = sim.c.enm(0, vec![]); // JoinError.LobbyFull

            // Helper: invoke patched `err_cb(capture_enum)` with api.lastError = text.
            let run_err_cb = |sim: &mut Sim<'_>, last_err: V| {
                let api = sim.c.obj(&[(p.last_error_f, last_err)]);
                let cap = sim.c.enm(0, vec![V::Null, V::Null, V::Fun(RefFun(0)), api]);
                sim.run(err_cb_fn, vec![cap]);
                let cb_calls = sim.c.take("cb");
                assert_eq!(cb_calls, vec![vec![V::Null]], "{tag}: cb(null) called");
            };

            // Helper: execute only our 2-op clear prefix at Lobby.joinCode / Game.dispose.
            let clear_via = |sim: &mut Sim<'_>, fn_ref: RefFun| {
                let nregs = sim.code.functions[fun_index(sim.code, fn_ref).unwrap()]
                    .regs
                    .len();
                let mut regs = vec![V::Null; nregs];
                assert_eq!(sim.span(fn_ref, &mut regs, 0, &[2]), 2);
            };

            // 1. Diagnostic error surfaced once (HTML-escaped), then cleared.
            clear_via(&mut sim, join_code_fn);
            run_err_cb(
                &mut sim,
                V::S("lobby/resolveShortCode(Cannot reach the host: <refused> & closed)".into()),
            );
            sim.run(result_cb_fn, vec![V::Null, invalid_code.clone()]);
            assert!(
                sim.c.take("getErrorMessage").is_empty(),
                "{tag}: getErrorMessage must be skipped when diagnostic msg is present"
            );
            assert_eq!(
                sim.c.take("message"),
                vec![vec![
                    V::S("Cannot reach the host: &lt;refused&gt; &amp; closed".into()),
                    V::Null
                ]],
                "{tag}: diagnostic error surfaced"
            );
            // One-shot consume: next call without new error falls back to localized InvalidCode.
            sim.run(result_cb_fn, vec![V::Null, invalid_code.clone()]);
            assert_eq!(sim.c.take("getErrorMessage").len(), 1);
            assert_eq!(
                sim.c.take("message"),
                vec![vec![
                    V::S(format!("LOCALIZED_{}", p.invalid_code_idx)),
                    V::Null
                ]]
            );

            // 2. Reply code error surfaced verbatim.
            clear_via(&mut sim, join_code_fn);
            run_err_cb(
                &mut sim,
                V::S("lobby/resolveShortCode(No answer from the host yet. Send reply code: 81ZG0001TMVGJ.)".into()),
            );
            sim.run(result_cb_fn, vec![V::Null, invalid_code.clone()]);
            assert!(sim.c.take("getErrorMessage").is_empty());
            assert_eq!(
                sim.c.take("message"),
                vec![vec![
                    V::S("No answer from the host yet. Send reply code: 81ZG0001TMVGJ.".into()),
                    V::Null
                ]]
            );

            // 3. Genuine invalid code, empty, "null", null, or other command error keep localized InvalidCode.
            for ignored in [
                V::S("lobby/resolveShortCode(Invalid join code)".into()),
                V::S("lobby/resolveShortCode()".into()),
                V::S("lobby/resolveShortCode(null)".into()),
                V::S("user/login(stale other command)".into()),
                V::Null,
            ] {
                clear_via(&mut sim, join_code_fn);
                run_err_cb(&mut sim, ignored.clone());
                sim.run(result_cb_fn, vec![V::Null, invalid_code.clone()]);
                assert_eq!(
                    sim.c.take("getErrorMessage").len(),
                    1,
                    "{tag}: {ignored:?} should fall back to localized InvalidCode"
                );
                assert_eq!(
                    sim.c.take("message"),
                    vec![vec![
                        V::S(format!("LOCALIZED_{}", p.invalid_code_idx)),
                        V::Null
                    ]]
                );
            }

            // 4. Stale error cleared by Lobby.joinCode (protects mpModError too) and by Game.dispose.
            run_err_cb(
                &mut sim,
                V::S("lobby/resolveShortCode(Cannot reach the host: old)".into()),
            );
            clear_via(&mut sim, join_code_fn);
            // Simulate mpModError path: requestByShortCode succeeded (err_cb never ran),
            // checkJoinLobby showed mpModError and returned false -> onDone(null, InvalidCode).
            sim.run(result_cb_fn, vec![V::Null, invalid_code.clone()]);
            assert_eq!(
                sim.c.take("getErrorMessage").len(),
                1,
                "{tag}: stale error must be cleared by joinCode so mpModError flow stays vanilla"
            );
            let _ = sim.c.take("message");

            run_err_cb(
                &mut sim,
                V::S("lobby/resolveShortCode(Cannot reach the host: before dispose)".into()),
            );
            clear_via(&mut sim, gd_fn);
            sim.run(result_cb_fn, vec![V::Null, invalid_code.clone()]);
            assert_eq!(
                sim.c.take("getErrorMessage").len(),
                1,
                "{tag}: stale error must be cleared by Game.dispose"
            );
            let _ = sim.c.take("message");

            // 5. Non-InvalidCode JoinError (e.g. LobbyFull) still calls getErrorMessage AND clears global.
            run_err_cb(
                &mut sim,
                V::S("lobby/resolveShortCode(Cannot reach the host: stale)".into()),
            );
            sim.run(result_cb_fn, vec![V::Null, lobby_full.clone()]);
            assert_eq!(sim.c.take("getErrorMessage").len(), 1);
            assert_eq!(
                sim.c.take("message"),
                vec![vec![V::S("LOCALIZED_0".into()), V::Null]]
            );
            // Verify global was cleared by that non-InvalidCode call too.
            sim.run(result_cb_fn, vec![V::Null, invalid_code]);
            assert_eq!(sim.c.take("getErrorMessage").len(), 1);
            let _ = sim.c.take("message");
        }
    }
}
