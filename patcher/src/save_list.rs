// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// The load / save window opens fast, however many saves there are.
//
// Vanilla (src/ui/win/LoadGame.hx) LoadGame.loadGames builds the list with its
// processFiles closure: for every *.dat it reads the whole file and calls
// GameState.readSave on it, which inflates the full game state (a few MB to
// tens of MB per save) and SHA1s it (pure Haxe) only to get `corrupted`. The
// list keeps the header and that flag; the data is thrown away. So opening
// the window costs a full decode of every save.
//
// Two linked edits and an independent bounded I/O pass:
//   1. readSaveHeader: a copy of readSave without the inflate and the
//      signature check (corrupted stays false; header.compressed is still set
//      to false as vanilla does). processFiles' list read calls it; its catch
//      path (crash report) keeps the full readSave.
//   2. The three ways to load a save, LoadGame.loadGame, LoadGame.convertGame
//      (before it writes header.multi) and TitleScreen.continueGame, first run
//      checkSave(save): the full vanilla readSave of the chosen save, the
//      file Game.start loads (file, then app-data localFile if that one
//      fails), into save.corrupted; failing both counts as corrupted. So the vanilla
//      "save file corrupted" refusal still fires, for the one save loaded.
//
//   3. Replace the list's Storage.read with a bounded WTA5 reader when
//      the runtime exposes all required file operations.
// Validated before editing. A mismatch skips the affected pass (logged).

use super::asm::{push_fn, Asm, Regs};
use super::*;

struct Plan {
    /// readSave: its function index, the inflate ops and the signature JNull.
    rs_fi: usize,
    inflate: [usize; 3],
    sign_jnull: usize,
    ret_new: usize,
    /// processFiles: its function index and the list read call.
    pf_fi: usize,
    pf_call: usize,
    pf_read: usize,
    /// What checkSave reuses from processFiles / loadGames.
    read: RefFun,
    loc_g: RefGlobal,
    add: RefFun,
    app_data: RefFun,
    header_s: hlbc::types::RefString,
    data_s: hlbc::types::RefString,
    dyn_t: RefType,
    arg_t: RefType,
    res_t: RefType,
    res_corrupt: RefField,
    info_t: RefType,
    info_file: RefField,
    info_local: RefField,
    info_corrupt: RefField,
    str_t: RefType,
    loc_t: RefType,
    bytes_t: RefType,
    bool_t: RefType,
    exc_t: RefType,
    /// loadGame, convertGame, continueGame.
    gates: [Gate; 3],
}

/// Where a load path calls checkSave: the op, the save info and a void register.
struct Gate {
    fi: usize,
    at: usize,
    info: Reg,
    void: Reg,
}

/// `GetThis cur = this.current; NullCheck cur; Field b = cur.corrupted`: the
/// check goes before the read, and nothing may have written the header yet.
fn current_gate(
    code: &Bytecode,
    name: &str,
    info_t: RefType,
    corrupted: RefField,
    header_t: RefType,
) -> Result<Gate> {
    let f = crate::diag::static_fn(code, "ui.win.LoadGame", name)?;
    let rt = |r: Reg| f.regs[r.0 as usize];
    let reads: Vec<usize> = (2..f.ops.len())
        .filter(|&i| {
            matches!(f.ops[i], Opcode::Field { obj, field, .. } if rt(obj) == info_t && field == corrupted)
        })
        .collect();
    let [at] = reads[..] else {
        bail!("{name}: expected one corrupted test, found {}", reads.len());
    };
    let info = match f.ops[at - 2..=at] {
        [Opcode::GetThis { dst, .. }, Opcode::NullCheck { reg }, Opcode::Field { obj, .. }]
            if dst == reg && dst == obj =>
        {
            dst
        }
        _ => bail!("{name}: unexpected corrupted test (already applied?)"),
    };
    if (0..f.ops.len()).any(|i| jump_targets(f, i).contains(&at)) {
        bail!("{name}: op {at} is a jump target");
    }
    if f.ops[..at]
        .iter()
        .any(|o| matches!(o, Opcode::SetField { obj, .. } if rt(*obj) == header_t))
    {
        bail!("{name}: header written before the corrupted test");
    }
    Ok(Gate {
        fi: fun_index(code, f.findex)?,
        at,
        info,
        void: void_reg(code, f, name)?,
    })
}

/// TitleScreen.continueGame(save) is only `$Lobby.loadGame(save, callback)`,
/// which refuses a save by its `corrupted` flag.
fn continue_gate(code: &Bytecode, info_t: RefType) -> Result<Gate> {
    let name = "continueGame";
    let f = crate::diag::static_fn(code, "ui.win.TitleScreen", name)?;
    let load = crate::diag::static_fn(code, "$Lobby", "loadGame")?.findex;
    let [Opcode::StaticClosure { .. }, Opcode::Call2 { fun, arg0, .. }, Opcode::Ret { .. }] =
        f.ops[..]
    else {
        bail!("{name}: unexpected shape (already applied?)");
    };
    if fun != load || arg0 != Reg(1) || f.regs[1] != info_t {
        bail!("{name}: does not pass its save to Lobby.loadGame");
    }
    Ok(Gate {
        fi: fun_index(code, f.findex)?,
        at: 0,
        info: arg0,
        void: void_reg(code, f, name)?,
    })
}

fn void_reg(code: &Bytecode, f: &Function, name: &str) -> Result<Reg> {
    f.regs
        .iter()
        .position(|t| matches!(code.types[t.0], Type::Void))
        .map(|i| Reg(i as u32))
        .with_context(|| format!("{name}: no void register"))
}

fn plan(code: &Bytecode) -> Result<Plan> {
    let rs = crate::diag::static_fn(code, "st.$GameState", "readSave")?;
    let rs_find = rs.findex;
    let o = &rs.ops;
    // `Null n; Call2 d = Uncompress.run(data, n); Mov data = d`, the only inflate.
    let runs: Vec<usize> = (1..o.len().saturating_sub(1))
        .filter(|&i| match (&o[i - 1], &o[i], &o[i + 1]) {
            (
                Opcode::Null { dst: n },
                Opcode::Call2 {
                    dst,
                    fun,
                    arg0,
                    arg1,
                },
                Opcode::Mov { dst: m, src },
            ) => fname(code, *fun) == "run" && arg1 == n && src == dst && m == arg0,
            _ => false,
        })
        .collect();
    let [run] = runs[..] else {
        bail!("readSave: expected one inflate, found {}", runs.len());
    };
    if o.len() < 8 {
        bail!("readSave: too short");
    }
    let Opcode::Field { dst: sign, .. } = o[3] else {
        bail!("readSave: no sign read at op 3");
    };
    let ret_new = o.len() - 5;
    if !matches!(o[ret_new], Opcode::New { .. }) || !matches!(o[o.len() - 1], Opcode::Ret { .. }) {
        bail!("readSave: unexpected tail");
    }
    let signs: Vec<usize> = (0..o.len())
        .filter(|&i| matches!(o[i], Opcode::JNull { reg, .. } if reg == sign))
        .collect();
    let [sign_jnull] = signs[..] else {
        bail!("readSave: expected one sign test, found {}", signs.len());
    };
    if jump_targets(rs, sign_jnull) != [ret_new] || sign_jnull < run {
        bail!("readSave: sign test does not skip to the result");
    }
    if !matches!(o[sign_jnull + 1], Opcode::Call1 { fun, .. } if fname(code, fun) == "makeSignature")
    {
        bail!("readSave: no makeSignature after the sign test");
    }

    // processFiles: the one closure of loadGames that calls readSave.
    let lgs = crate::diag::static_fn(code, "ui.win.$LoadGame", "loadGames")?;
    let app: Vec<RefFun> = lgs
        .ops
        .iter()
        .filter_map(|o| match o {
            Opcode::Call0 { fun, .. } if fname(code, *fun) == "getAppDataPath" => Some(*fun),
            _ => None,
        })
        .collect();
    let [app_data] = app[..] else {
        bail!(
            "loadGames: expected one getAppDataPath, found {}",
            app.len()
        );
    };
    let pfs: Vec<usize> = lgs
        .ops
        .iter()
        .filter_map(|o| match o {
            Opcode::StaticClosure { fun, .. } | Opcode::InstanceClosure { fun, .. } => {
                fun_index(code, *fun).ok()
            }
            _ => None,
        })
        .filter(|&fi| {
            code.functions[fi]
                .ops
                .iter()
                .any(|o| matches!(o, Opcode::Call1 { fun, .. } if *fun == rs_find))
        })
        .collect();
    let [pf_fi] = pfs[..] else {
        bail!(
            "loadGames: expected one readSave closure, found {}",
            pfs.len()
        );
    };
    let pf = &code.functions[pf_fi];
    let rt = |r: Reg| pf.regs[r.0 as usize];
    let calls: Vec<usize> = (0..pf.ops.len())
        .filter(|&i| matches!(pf.ops[i], Opcode::Call1 { fun, .. } if fun == rs_find))
        .collect();
    let [pf_call, _catch] = calls[..] else {
        bail!(
            "processFiles: expected two readSave calls, found {}",
            calls.len()
        );
    };
    if pf_call < 5 {
        bail!("processFiles: readSave call too early");
    }
    // `New o; Null n; DynSet o.header = n; DynSet o.data = bytes; ToVirtual a = o; Call1 r = readSave(a)`
    let (
        &Opcode::New { dst: obj },
        &Opcode::DynSet {
            field: header_s, ..
        },
        &Opcode::DynSet {
            field: data_s,
            src: bytes,
            ..
        },
        &Opcode::ToVirtual { dst: arg, .. },
        &Opcode::Call1 { dst: res, .. },
    ) = (
        &pf.ops[pf_call - 5],
        &pf.ops[pf_call - 3],
        &pf.ops[pf_call - 2],
        &pf.ops[pf_call - 1],
        &pf.ops[pf_call],
    )
    else {
        bail!("processFiles: unexpected readSave argument shape");
    };
    if s(code, header_s) != "header" || s(code, data_s) != "data" {
        bail!("processFiles: readSave argument fields");
    }
    // `GetGlobal loc; Call2 bytes = Storage.read(path, loc)`.
    let reads: Vec<_> = (1..pf_call)
        .filter_map(|i| match (&pf.ops[i - 1], &pf.ops[i]) {
            (
                &Opcode::GetGlobal { dst: l, global },
                &Opcode::Call2 {
                    dst,
                    fun,
                    arg0,
                    arg1,
                },
            ) if dst == bytes && arg1 == l && fname(code, fun) == "read" => {
                Some((i, fun, global, arg0, l))
            }
            _ => None,
        })
        .collect();
    let [(pf_read, read, loc_g, path, loc)] = reads[..] else {
        bail!(
            "processFiles: expected one Storage.read, found {}",
            reads.len()
        );
    };
    let adds: Vec<RefFun> = pf
        .ops
        .iter()
        .filter_map(|o| match o {
            Opcode::Call2 { dst, fun, .. } if *dst == path && fname(code, *fun) == "__add__" => {
                Some(*fun)
            }
            _ => None,
        })
        .collect();
    let [add] = adds[..] else {
        bail!("processFiles: path concat not found");
    };
    // saveInfo: `New info; ... SetField info.file/localFile/header/corrupted`.
    let field_of = |obj_t: RefType, name: &str| -> Result<RefField> {
        let Type::Virtual { fields } = &code.types[obj_t.0] else {
            bail!("not a virtual");
        };
        fields
            .iter()
            .position(|f| s(code, f.name) == name)
            .map(RefField)
            .with_context(|| format!("no field {name}"))
    };
    let info = pf
        .ops
        .iter()
        .skip(pf_call)
        .find_map(|o| match o {
            Opcode::New { dst } => Some(*dst),
            _ => None,
        })
        .context("processFiles: no saveInfo")?;
    let info_t = rt(info);
    let res_t = rt(res);
    let exc = pf
        .ops
        .iter()
        .find_map(|o| match o {
            Opcode::Trap { exc, .. } => Some(*exc),
            _ => None,
        })
        .context("processFiles: no trap")?;
    let bool_t = code
        .types
        .iter()
        .position(|t| matches!(t, Type::Bool))
        .map(RefType)
        .context("no bool type")?;

    let corrupted = field_of(info_t, "corrupted")?;
    let header_t = field_of_virtual(code, info_t, "header")?.1;
    let gates = [
        current_gate(code, "loadGame", info_t, corrupted, header_t)?,
        current_gate(code, "convertGame", info_t, corrupted, header_t)?,
        continue_gate(code, info_t)?,
    ];

    Ok(Plan {
        rs_fi: fun_index(code, rs_find)?,
        inflate: [run - 1, run, run + 1],
        sign_jnull,
        ret_new,
        pf_fi,
        pf_call,
        pf_read,
        read,
        loc_g,
        add,
        app_data,
        header_s,
        data_s,
        dyn_t: rt(obj),
        arg_t: rt(arg),
        res_t,
        res_corrupt: field_of(res_t, "corrupted")?,
        info_t,
        info_file: field_of(info_t, "file")?,
        info_local: field_of(info_t, "localFile")?,
        info_corrupt: corrupted,
        str_t: rt(path),
        loc_t: rt(loc),
        bytes_t: rt(bytes),
        bool_t,
        exc_t: rt(exc),
        gates,
    })
}

/// `checkSave(g)`, the file order of Game.start (saveFile, then app-data localSaveFile):
/// `if (g.file != null) try { g.corrupted = check(g.file); return; } catch (_) {}
/// try { g.corrupted = check(getAppDataPath() + g.localFile); } catch (_) { g.corrupted = true; }`
/// with `check(path) = readSave({header: null, data: Storage.read(path, loc)}).corrupted`.
fn add_check(code: &mut Bytecode, p: &Plan, void_t: RefType) -> Result<RefFun> {
    let mut r = Regs(vec![p.info_t]);
    let g = Reg(0);
    let (v, path, dir, loc, bytes, obj, nul, arg, res, b, exc) = (
        r.r(void_t),
        r.r(p.str_t),
        r.r(p.str_t),
        r.r(p.loc_t),
        r.r(p.bytes_t),
        r.r(p.dyn_t),
        r.r(p.bytes_t),
        r.r(p.arg_t),
        r.r(p.res_t),
        r.r(p.bool_t),
        r.r(p.exc_t),
    );
    let read_save = code.functions[p.rs_fi].findex;
    // b = check(path)
    let check = |a: &mut Asm| {
        a.op(Opcode::GetGlobal {
            dst: loc,
            global: p.loc_g,
        });
        a.op(Opcode::Call2 {
            dst: bytes,
            fun: p.read,
            arg0: path,
            arg1: loc,
        });
        a.op(Opcode::New { dst: obj });
        a.op(Opcode::Null { dst: nul });
        a.op(Opcode::DynSet {
            obj,
            field: p.header_s,
            src: nul,
        });
        a.op(Opcode::DynSet {
            obj,
            field: p.data_s,
            src: bytes,
        });
        a.op(Opcode::ToVirtual { dst: arg, src: obj });
        a.op(Opcode::Call1 {
            dst: res,
            fun: read_save,
            arg0: arg,
        });
        a.op(Opcode::NullCheck { reg: res });
        a.op(Opcode::Field {
            dst: b,
            obj: res,
            field: p.res_corrupt,
        });
    };
    let mut a = Asm::new();
    a.op(Opcode::Field {
        dst: path,
        obj: g,
        field: p.info_file,
    });
    a.jmp(
        Opcode::JNull {
            reg: path,
            offset: 0,
        },
        "local",
    );
    a.jmp(Opcode::Trap { exc, offset: 0 }, "local");
    check(&mut a);
    a.op(Opcode::EndTrap { exc });
    a.jmp(Opcode::JAlways { offset: 0 }, "set");
    a.label("local");
    a.jmp(Opcode::Trap { exc, offset: 0 }, "bad");
    a.op(Opcode::Field {
        dst: path,
        obj: g,
        field: p.info_local,
    });
    a.op(Opcode::Call0 {
        dst: dir,
        fun: p.app_data,
    });
    a.op(Opcode::Call2 {
        dst: path,
        fun: p.add,
        arg0: dir,
        arg1: path,
    });
    check(&mut a);
    a.op(Opcode::EndTrap { exc });
    a.jmp(Opcode::JAlways { offset: 0 }, "set");
    a.label("bad");
    a.op(Opcode::Bool {
        dst: b,
        value: hlbc::types::ValBool(true),
    });
    a.label("set");
    a.op(Opcode::SetField {
        obj: g,
        field: p.info_corrupt,
        src: b,
    });
    a.op(Opcode::Ret { ret: v });
    let dbg = code.functions[p.gates[0].fi]
        .debug_info
        .as_ref()
        .and_then(|d| d.first().map(|x| x.0))
        .unwrap_or(0);
    push_fn(code, vec![p.info_t], void_t, r.0, a.finish(), dbg)
}

/// Storage.readInput uses the same filename normalization and location as
/// Storage.read. Only the listing closure calls this helper. Preserve the
/// vanilla chunk decoder by feeding it the real header and two empty chunks
/// (signature and data). Never pass that buffer to a load or integrity check.
fn bounded(code: &mut Bytecode, p: &Plan) -> Result<()> {
    use crate::mirror::int;
    use hlbc::types::RefEnumConstruct;

    let [load, ..] = &p.gates;
    let void = code.functions[load.fi].regs[load.void.0 as usize];
    let i = RefType(
        code.types
            .iter()
            .position(|t| matches!(t, Type::I32))
            .context("missing I32")?,
    );
    let bytes = p.bytes_t;
    let input = obj_type(code, "haxe.io.Input")?;
    let file = obj_type(code, "sys.io.FileInput")?;
    let storage = "mpman.$Storage";
    let args = [p.str_t, p.loc_t];
    let resolve = |class: &str, name: &str, args: &[RefType], ret: RefType| -> Result<RefFun> {
        let f = crate::diag::static_fn(code, class, name)?.findex;
        let (params, result) = sig(code, f)?;
        if params != args || result != ret {
            bail!("unexpected {class}.{name} signature");
        }
        Ok(f)
    };
    if resolve(storage, "read", &args, bytes)? != p.read || !is_sub(code, file, input) {
        bail!("unexpected storage or input type");
    }
    let open = resolve(storage, "readInput", &args, input)?;
    let read = resolve("haxe.io.Input", "readInt32", &[input], i)?;
    let fill = resolve(
        "haxe.io.Input",
        "readFullBytes",
        &[input, bytes, i, i],
        void,
    )?;
    let alloc = resolve("haxe.io.$Bytes", "alloc", &[i], bytes)?;
    let get = resolve("haxe.io.Bytes", "get", &[bytes, i], i)?;
    let set = resolve("haxe.io.Bytes", "setInt32", &[bytes, i, i], void)?;
    let tell = resolve("sys.io.FileInput", "tell", &[file], i)?;
    let seek_t = *fun_args(
        code,
        crate::diag::static_fn(code, "sys.io.FileInput", "seek")?,
    )
    .get(2)
    .context("missing FileSeek")?;
    let seek = resolve("sys.io.FileInput", "seek", &[file, i, seek_t], void)?;
    let Type::Enum { constructs, .. } = &code.types[seek_t.0] else {
        bail!("invalid FileSeek")
    };
    let variant = |name: &str| {
        constructs
            .iter()
            .position(|v| s(code, v.name) == name && v.params.is_empty())
            .map(RefEnumConstruct)
            .with_context(|| format!("missing FileSeek.{name}"))
    };
    let (cur, end) = (variant("SeekCur")?, variant("SeekEnd")?);
    let close = resolve("haxe.io.Input", "close", &[input], void)?;
    let close = obj(code, input)?
        .protos
        .iter()
        .find(|p| p.findex == close && p.pindex >= 0)
        .context("Input.close is not virtual")?
        .pindex;
    let mut r = Regs(args.to_vec());
    let (v, exc, stream, f, mode, out, buf) = (
        r.r(void),
        r.r(p.exc_t),
        r.r(input),
        r.r(file),
        r.r(seek_t),
        r.r(bytes),
        r.r(bytes),
    );
    let (zero, four, eight, magic, n, k, tmp, size) = (
        r.r(i),
        r.r(i),
        r.r(i),
        r.r(i),
        r.r(i),
        r.r(i),
        r.r(i),
        r.r(i),
    );
    let mut a = Asm::new();
    a.op(Opcode::Null { dst: stream });
    a.op(Opcode::Null { dst: out });
    a.jmp(Opcode::Trap { exc, offset: 0 }, "close");
    a.call(stream, open, &[Reg(0), Reg(1)]);
    a.jmp(
        Opcode::JNull {
            reg: stream,
            offset: 0,
        },
        "done",
    );
    a.op(Opcode::SafeCast {
        dst: f,
        src: stream,
    });
    int(&mut a, code, zero, 0);
    int(&mut a, code, four, 4);
    int(&mut a, code, eight, 8);
    int(&mut a, code, k, i32::from_le_bytes(*b"WTA5"));
    a.call(magic, read, &[stream]);
    a.jmp(
        Opcode::JNotEq {
            a: magic,
            b: k,
            offset: 0,
        },
        "done",
    );
    a.call(n, read, &[stream]);
    a.jmp(
        Opcode::JSLte {
            a: n,
            b: zero,
            offset: 0,
        },
        "done",
    );
    int(&mut a, code, k, 64 * 1024);
    a.jmp(
        Opcode::JSGt {
            a: n,
            b: k,
            offset: 0,
        },
        "done",
    );
    // Bytes.alloc zero-fills the two trailing 32-bit chunk lengths.
    int(&mut a, code, k, 16);
    a.op(Opcode::Add {
        dst: tmp,
        a: n,
        b: k,
    });
    a.call(buf, alloc, &[tmp]);
    a.call(v, set, &[buf, zero, magic]);
    a.call(v, set, &[buf, four, n]);
    a.call(v, fill, &[stream, buf, eight, n]);
    // Match readSave's plain ('o') vs XOR + SHA1 distinction. Validate
    // the real chunk extents without reading the signature or payload.
    a.call(tmp, get, &[buf, eight]);
    int(&mut a, code, k, i32::from(b'o'));
    a.jmp(
        Opcode::JEq {
            a: tmp,
            b: k,
            offset: 0,
        },
        "payload",
    );
    a.call(tmp, read, &[stream]);
    int(&mut a, code, k, 20);
    a.jmp(
        Opcode::JNotEq {
            a: tmp,
            b: k,
            offset: 0,
        },
        "done",
    );
    a.op(Opcode::MakeEnum {
        dst: mode,
        construct: cur,
        args: vec![],
    });
    a.call(v, seek, &[f, k, mode]);
    a.label("payload");
    a.call(size, read, &[stream]);
    a.jmp(
        Opcode::JSLte {
            a: size,
            b: zero,
            offset: 0,
        },
        "done",
    );
    a.call(tmp, tell, &[f]);
    a.op(Opcode::MakeEnum {
        dst: mode,
        construct: end,
        args: vec![],
    });
    a.call(v, seek, &[f, zero, mode]);
    a.call(k, tell, &[f]);
    a.op(Opcode::Sub {
        dst: k,
        a: k,
        b: tmp,
    });
    a.jmp(
        Opcode::JNotEq {
            a: k,
            b: size,
            offset: 0,
        },
        "done",
    );
    a.op(Opcode::Mov { dst: out, src: buf });
    a.label("done");
    a.op(Opcode::EndTrap { exc });
    a.jmp(Opcode::JAlways { offset: 0 }, "close");
    a.label("close");
    a.jmp(
        Opcode::JNull {
            reg: stream,
            offset: 0,
        },
        "fallback",
    );
    // A failing close must not escape the optional reader or retry close.
    a.jmp(Opcode::Trap { exc, offset: 0 }, "fallback");
    a.op(Opcode::CallMethod {
        dst: v,
        field: RefField(close as usize),
        args: vec![stream],
    });
    a.op(Opcode::EndTrap { exc });
    a.jmp(
        Opcode::JNull {
            reg: out,
            offset: 0,
        },
        "fallback",
    );
    a.op(Opcode::Ret { ret: out });
    a.label("fallback");
    a.call(out, p.read, &[Reg(0), Reg(1)]);
    a.op(Opcode::Ret { ret: out });
    let dbg = code.functions[p.pf_fi]
        .debug_info
        .as_ref()
        .and_then(|d| d.first().map(|x| x.0))
        .unwrap_or(0);
    let helper = push_fn(code, args.to_vec(), bytes, r.0, a.finish(), dbg)?;
    let Opcode::Call2 { fun, .. } = &mut code.functions[p.pf_fi].ops[p.pf_read] else {
        bail!("missing list read")
    };
    *fun = helper;
    eprintln!(
        "patched bounded save list: Storage.readInput via fn@{}",
        helper.0
    );
    Ok(())
}

fn apply(code: &mut Bytecode, p: &Plan) -> Result<(RefFun, RefFun)> {
    // 1. readSaveHeader: readSave minus inflate and signature.
    let header_fn = next_findex(code)?;
    let mut f = code.functions[p.rs_fi].clone();
    f.findex = header_fn;
    f.name = hlbc::types::RefString(0);
    f.parent = None;
    for i in p.inflate {
        f.ops[i] = Opcode::Nop;
    }
    f.ops[p.sign_jnull] = Opcode::JAlways {
        offset: (p.ret_new - p.sign_jnull - 1) as i32,
    };
    code.functions.push(f);
    // 2. Every load path: checkSave(save) before the corrupted test.
    let [load, ..] = &p.gates;
    let void_t = code.functions[load.fi].regs[load.void.0 as usize];
    let check = add_check(code, p, void_t)?;
    let Opcode::Call1 { fun, .. } = &mut code.functions[p.pf_fi].ops[p.pf_call] else {
        bail!("missing readSave")
    };
    *fun = header_fn;
    for g in &p.gates {
        insert_ops(
            &mut code.functions[g.fi],
            g.at,
            vec![Opcode::Call1 {
                dst: g.void,
                fun: check,
                arg0: g.info,
            }],
        );
    }
    Ok((header_fn, check))
}

/// Register through optional_perf so a mismatch leaves the core image usable.
pub(crate) fn patch_save_list(code: &mut Bytecode) -> Result<()> {
    let p = plan(code)?;
    let (h, c) = apply(code, &p)?;
    eprintln!("patched save list: processFiles fn@{} reads headers via fn@{}, load / convert / continue fn@{:?} check the chosen save via fn@{}",
        code.functions[p.pf_fi].findex.0,h.0,p.gates.each_ref().map(|g| code.functions[g.fi].findex.0),c.0);
    #[cfg(feature = "harness")]
    if std::env::var_os("WARTALES_MP_BENCH_FULL_READ").is_some() {
        eprintln!("bench: full-file save list control");
        return Ok(());
    }
    optional_perf(code, "bounded save read", |code| bounded(code, &p));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::asm::testutil::*;
    use super::*;

    #[test]
    fn changed_save_decoder_does_not_reject_core_image() {
        let Some(image) = game() else { return };
        let mut code = read(&image);
        let p = plan(&code).unwrap();
        // A harmless extra instruction moves the decoder's expected sign read.
        insert_ops(&mut code.functions[p.rs_fi], 3, vec![Opcode::Nop]);
        assert!(plan(&code).is_err());
        let patched = read(&patch_image(&write(&code)).expect("core patches still apply"));
        assert!(patched.functions.len() > code.functions.len());
        for g in &p.gates {
            assert!(same(&code.functions[g.fi], &patched.functions[g.fi]));
        }
        assert!(calls(&patched.functions[p.pf_fi], p.read));
    }

    #[test]
    fn both_renderers_apply_and_missing_target_keeps_core() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let p = plan(&code).unwrap();
            let start = code.functions.len();
            let input = crate::diag::static_fn(&code, "mpman.$Storage", "readInput")
                .unwrap()
                .findex;
            let fi = fun_index(&code, input).unwrap();
            let name = code.functions[fi].name;
            code.functions[fi].name = RefString(0);
            let before = skipped_count();
            optional_perf(&mut code, "save list", patch_save_list);
            assert_eq!(skipped_count(), before);
            assert_eq!(code.functions.len(), start + 2);
            assert!(calls(&code.functions[p.pf_fi], p.read));
            code.functions[fi].name = name;
            bounded(&mut code, &p).unwrap();
            let reader = &code.functions[start + 2];
            assert!(calls(reader, input));
            assert!(calls(&code.functions[p.pf_fi], reader.findex));
            check_types(&code, reader, 0..reader.ops.len());
            check_flow(reader);
            assert_eq!(traps_ok(reader), 2);
            let file = code.functions[p.pf_fi].debug_info.as_ref().unwrap()[0].0;
            assert!(reader
                .debug_info
                .as_ref()
                .unwrap()
                .iter()
                .all(|d| d.0 == file));
            let close = reader
                .ops
                .iter()
                .rposition(|op| matches!(op, Opcode::Trap { .. }))
                .unwrap();
            assert!(matches!(reader.ops[close + 1], Opcode::CallMethod { .. }));
            let fallback = jump_targets(reader, close)[0];
            assert!(matches!(reader.ops[fallback], Opcode::Call2 { fun, .. } if fun == p.read));
        }
    }

    /// readSave copy differs by the inflate Nops and the sign jump; processFiles
    /// changes two calls; each load path gains one op; the rest is untouched; a second
    /// pass is a no-op.
    #[test]
    fn patches_installed_game() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let p = plan(&orig).expect("plan");
        let mut code = read(&image);
        patch_save_list(&mut code).unwrap();
        let patched = write(&code);
        let back = read(&patched);
        let n = orig.functions.len();
        assert_eq!(back.functions.len(), n + 3);
        for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            if let Some(g) = p.gates.iter().find(|g| g.fi == i) {
                shifted(a, b, g.at, 1);
                check_flow(b);
                check_types(&back, b, g.at..g.at + 1);
            } else if i == p.pf_fi {
                for (k, (x, y)) in a.ops.iter().zip(&b.ops).enumerate() {
                    assert_eq!(
                        k == p.pf_call || k == p.pf_read,
                        format!("{x:?}") != format!("{y:?}"),
                        "op {k}"
                    );
                }
                check_types(&back, b, p.pf_call..p.pf_call + 1);
            } else {
                assert!(same(a, b), "function #{i} (fn@{}) changed", a.findex.0);
            }
        }
        let rs = &orig.functions[p.rs_fi];
        let hdr = &back.functions[n];
        assert_eq!(hdr.t, rs.t);
        assert_eq!(hdr.regs, rs.regs);
        for (k, (x, y)) in rs.ops.iter().zip(&hdr.ops).enumerate() {
            let changed = p.inflate.contains(&k) || k == p.sign_jnull;
            assert_eq!(changed, format!("{x:?}") != format!("{y:?}"), "op {k}");
        }
        assert_eq!(jump_targets(hdr, p.sign_jnull), [p.ret_new]);
        check_flow(hdr);
        let chk = &back.functions[n + 1];
        check_flow(chk);
        check_types(&back, chk, 0..chk.ops.len());
        assert_eq!(traps_ok(chk), 2);
        let reader = &back.functions[n + 2];
        check_flow(reader);
        check_types(&back, reader, 0..reader.ops.len());
        assert_eq!(traps_ok(reader), 2);
        assert!(calls(reader, p.read) && calls(chk, p.read));
        assert!(!calls(chk, reader.findex));
        let mut again = read(&patched);
        assert!(plan(&again).is_err());
        optional_perf(&mut again, "save list", patch_save_list);
        assert!(write(&again) == patched);
    }

    /// Load, Continue and Convert, from their click handlers up to Lobby.loadGame's
    /// start closure: a save the list shows as intact but whose body fails the
    /// signature check gets the warning, starts nothing and keeps its header;
    /// an intact one starts.
    #[test]
    fn every_load_path_refuses_a_damaged_save() {
        use crate::testsim::{Core, Sim, V};
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            patch_save_list(&mut code).unwrap();
            let code = &code;
            let fun = |class: &str, name: &str| crate::diag::static_fn(code, class, name).unwrap();
            let of_obj = |class: &str, name: &str| {
                field(code, obj_type(code, class).unwrap(), name).unwrap()
            };
            let of_virtual = |t: RefType, name: &str| field_of_virtual(code, t, name).unwrap();

            let (current, info_t) = of_obj("ui.win.LoadGame", "current");
            let (header, header_t) = of_virtual(info_t, "header");
            let multi = of_virtual(header_t, "multi").0;
            let read_save = fun("st.$GameState", "readSave");
            let res_t = read_save.t.as_fun(code).unwrap().ret;
            let res_corrupt = of_virtual(res_t, "corrupted").0;
            let lobby = fun("$Lobby", "loadGame");
            let start = lobby
                .ops
                .iter()
                .find_map(|o| match o {
                    Opcode::InstanceClosure { fun, .. } => Some(*fun),
                    _ => None,
                })
                .unwrap();
            // Texts.DATA["title"].save_file_corrupted, as Lobby.loadGame reads it.
            let (texts_g, data) = match lobby.ops[3..5] {
                [Opcode::GetGlobal { global, .. }, Opcode::Field { field, .. }] => (global, field),
                _ => panic!("Texts.DATA"),
            };
            let Opcode::Field { field: warning, .. } = lobby.ops[9] else {
                panic!("save_file_corrupted")
            };
            let run_by_test = [
                lobby.findex,
                fun("ui.win.TitleScreen", "continueGame").findex,
            ];
            let first_new = code.functions.len() - 3;

            for bad in [false, true] {
                for (class, name) in [
                    ("ui.win.LoadGame", "loadGame"),
                    ("ui.win.LoadGame", "convertGame"),
                    ("ui.win.TitlescreenWindow", "continueGame"),
                ] {
                    let stub = |c: &mut Core, f: RefFun, _: &[V]| -> Option<V> {
                        if f == start {
                            c.log.push(("start", vec![]));
                            return Some(V::Null);
                        }
                        if run_by_test.contains(&f)
                            || fun_index(code, f).is_ok_and(|i| i >= first_new)
                        {
                            return None;
                        }
                        Some(match fname(code, f) {
                            "readSave" => c.obj(&[(res_corrupt, V::B(bad))]),
                            "message" => {
                                c.log.push(("message", vec![]));
                                V::Null
                            }
                            "hasDLCs" => V::B(true),
                            // users, bytes, arrays, strings: only passed on
                            _ => c.obj(&[]),
                        })
                    };
                    let mut sim = Sim::new(code, 0, stub, |_, _, _| V::Null);
                    let text = sim.c.obj(&[(warning, V::Fun(RefFun(0)))]);
                    let title = sim.c.obj(&[]);
                    sim.c.key_set(&title, "dtitle".into(), text);
                    let texts = sim.c.obj(&[(data, title)]);
                    sim.c.globals.insert(texts_g.0, texts);
                    for class in ["Game", "ui.win.TitleScreen"] {
                        let g = sim.c.obj(&[]);
                        let global = class_global(code, class).unwrap().0;
                        sim.c.globals.insert(global.0, g);
                    }
                    let h = sim.c.obj(&[]);
                    let file = of_virtual(info_t, "file").0;
                    let info = sim.c.obj(&[
                        (file, V::S("save/save000.dat".into())),
                        (header, h.clone()),
                        (of_virtual(info_t, "corrupted").0, V::B(false)),
                    ]);
                    let title_win = "ui.win.TitlescreenWindow";
                    let screen = sim.c.obj(&[]);
                    let this = if class == title_win {
                        sim.c.obj(&[
                            (of_obj(title_win, "lastContinueSave").0, info),
                            (of_obj(title_win, "title").0, screen),
                        ])
                    } else {
                        sim.c.obj(&[(current, info)])
                    };
                    sim.run(fun(class, name).findex, vec![this]);
                    let what = format!("{path} {class}.{name}, damaged: {bad}");
                    assert_eq!(sim.c.take("message").len(), usize::from(bad), "{what}");
                    assert_eq!(sim.c.take("start").len(), usize::from(!bad), "{what}");
                    assert_eq!(
                        sim.c.get(&h, multi) != V::Null,
                        name == "convertGame" && !bad,
                        "{what}"
                    );
                }
            }
        }
    }
}
