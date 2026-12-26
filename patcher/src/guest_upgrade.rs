// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Co-op: a guest upgrades a legendary item at the Brotherhood without getting
// stuck (vanilla bug, UpgradeConverter.hx:143-167, #13).
//
//   upgrade():  me.inventory.tryUse(Gold, cost, function(ok) {       // paid
//       var prev = onClose;
//       onClose = function() { <upgrade the item>;                   // applyUpgrade
//                              var w = new UpgradeConverter(item); w.onClose = prev; };
//       close();
//   });
//
// The window is made by the host's NPC script and replicated. On a guest,
// close() removes only its own copy, and `new UpgradeConverter` registers a
// shared window, which only the host may: "Can't register
// ui.win.UpgradeConverter without ownership". The half-made window is modal,
// and its X asks the host to close a window the host never heard of. The host's
// window stays open too, so the dialog behind it never comes back.
//
// Only the guest remembers the clicked item, before tryUse (which may call
// back synchronously). Changing selection rebuilds the button, so disabling
// it alone cannot prevent a second payment. On refusal rebuild the live UI.
// On success run the vanilla item change even if the host already closed the
// window. Reuse vanilla's choice of item for the next level, but rebuild the
// shared window instead of allocating another one.
// removeChildren() first, as close() does in vanilla: the window's item list is a
// ui.comp.FakeInventory, which writes its own copy of the inventory back when it
// is removed. After the upgrade that would swap the upgraded item for the old
// one: paid, and nothing upgraded.
// Its X then reaches the host, which closes both windows and runs the script on.
//
// Validated before editing; a mismatch skips the pass (logged).

use super::*;

struct Plan {
    upgrade: usize,
    game_reg: Reg,
    item_reg: Reg,
    ret: Reg,
    paid: usize,
    /// Op `onClose = applyUpgrade`, the register of applyUpgrade's captures.
    set_close: usize,
    env: Reg,
    apply: usize,
    make: usize,
    ctor: usize,
    next: Reg,
    conv_t: RefType,
    game: (RefField, RefType),
    is_auth: RefField,
    bool_t: RefType,
    parent: (RefField, RefType),
    selected: (RefField, RefType),
    btn: (RefField, RefType),
    set_enable: RefFun,
    rebuild: RefFun,
    /// Drops the window's content, the call ui.Window.rebuild starts with.
    clear: RefFun,
}

/// The one closure `f` binds and the register it binds it to.
fn closure(f: &Function) -> Result<(RefFun, Reg)> {
    let found: Vec<_> = f
        .ops
        .iter()
        .filter_map(|o| match *o {
            Opcode::InstanceClosure { fun, obj, .. } => Some((fun, obj)),
            _ => None,
        })
        .collect();
    let [one] = found[..] else {
        bail!("fn@{}: {} closures (want 1)", f.findex.0, found.len());
    };
    Ok(one)
}

fn plan(code: &Bytecode) -> Result<Plan> {
    let conv_t = obj_type(code, "ui.win.UpgradeConverter")?;
    let game_t = obj_type(code, "Game")?;
    let bool_t = prim_type(code, "bool", |t| matches!(t, Type::Bool))?;
    let game = field(code, conv_t, "game")?;
    let selected = field(code, conv_t, "selectedItem")?;
    let on_close = field(code, conv_t, "onClose")?.0;
    let btn = field(code, conv_t, "upgradeBtn")?;
    let close = method(code, obj_type(code, "ui.Window")?, "close")?.findex;
    let clear: Vec<RefFun> = method(code, obj_type(code, "ui.Window")?, "rebuild")?
        .ops
        .iter()
        .filter_map(|o| match *o {
            Opcode::Call1 {
                fun, arg0: Reg(0), ..
            } if fname(code, fun) == "removeChildren" => Some(fun),
            _ => None,
        })
        .collect();
    let [clear] = clear[..] else {
        bail!("ui.Window.rebuild: {} removeChildren calls", clear.len());
    };
    let set_enable = method(code, obj_type(code, "ui.comp.Element")?, "set_enable")?.findex;
    if sig(code, set_enable)?.1 != bool_t {
        bail!("Element.set_enable does not return Bool");
    }

    let up = method(code, conv_t, "upgrade")?;
    let (paid, this) = closure(up)?;
    let [Opcode::GetThis {
        dst: item_reg,
        field: sel,
    }, Opcode::JNull { reg, .. }, Opcode::GetThis {
        dst: game_reg,
        field: gf,
    }, Opcode::NullCheck { reg: checked }, .., Opcode::InstanceClosure { dst, .. }, Opcode::Call4 { fun, arg3, .. }, Opcode::Ret { ret }] =
        up.ops[..]
    else {
        bail!("upgrade(): unexpected shape")
    };
    if this != Reg(0)
        || sel != selected.0
        || item_reg != reg
        || gf != game.0
        || game_reg != checked
        || dst != arg3
        || fname(code, fun) != "tryUse"
        || jump_targets(up, 1) != [up.ops.len() - 1]
    {
        bail!("upgrade(): expected a guarded tryUse on the selection");
    }

    let paid = fun_index(code, paid)?;
    let f = &code.functions[paid];
    let (apply, env) = closure(f)?;
    let n = f.ops.len();
    if fun_args(code, f) != [conv_t, bool_t]
        || n < 4
        || !matches!(f.ops[n - 3], Opcode::SetField { obj: Reg(0), field, .. } if field == on_close)
        || !matches!(f.ops[n - 2], Opcode::Call1 { fun, arg0: Reg(0), .. } if fun == close)
        || (0..n).any(|i| !jump_targets(f, i).is_empty())
    {
        bail!("the paid closure is not `onClose = ..; close()`");
    }

    let apply = fun_index(code, apply)?;
    let g = &code.functions[apply];
    let made: Vec<usize> = (0..g.ops.len())
        .filter(|&i| matches!(g.ops[i], Opcode::New { dst } if g.regs[dst.0 as usize] == conv_t))
        .collect();
    let [make] = made[..] else {
        bail!("{} new UpgradeConverter in its close closure", made.len());
    };
    // Vanilla passes either the upgraded item or the original pattern holder.
    let constructor = method(code, conv_t, "__constructor__")?.findex;
    let ctor = g
        .ops
        .iter()
        .position(|o| matches!(o, Opcode::Call2 { fun, .. } if *fun == constructor))
        .context("missing UpgradeConverter constructor")?;
    let Opcode::Call2 {
        arg0, arg1: next, ..
    } = g.ops[ctor]
    else {
        unreachable!()
    };
    let choice = g
        .ops
        .get(make..ctor)
        .context("constructor before allocation")?;
    if g.regs[0] != f.regs[env.0 as usize]
        || !matches!(g.ops.first(), Some(Opcode::EnumField { value: Reg(0), field: RefField(0), dst, .. }) if g.regs[dst.0 as usize] == conv_t)
        || !net_guard::no_switch_to(g, ctor)
        || g.regs[next.0 as usize] != selected.1
        || !matches!(choice, [
            Opcode::New { dst },
            Opcode::EnumField { .. }, Opcode::NullCheck { .. }, Opcode::Field { field: a, .. },
            Opcode::JNotEq { offset: 2, .. }, Opcode::Mov { dst: d, .. }, Opcode::JAlways { offset: 3 },
            Opcode::EnumField { .. }, Opcode::NullCheck { .. }, Opcode::Field { field: b, dst: e, .. }
        ] if *dst == arg0 && *a == selected.0 && b == a && *d == next && e == d)
    {
        bail!("the close closure: unexpected captures or items");
    }
    Ok(Plan {
        upgrade: fun_index(code, up.findex)?,
        game_reg,
        item_reg,
        ret,
        paid,
        set_close: n - 3,
        env,
        apply,
        make,
        ctor,
        next,
        conv_t,
        game,
        is_auth: typed(code, game_t, "isAuth", bool_t)?,
        bool_t,
        parent: field(code, conv_t, "parent")?,
        selected,
        btn,
        set_enable,
        rebuild: method(code, conv_t, "rebuild")?.findex,
        clear,
    })
}

fn apply(code: &mut Bytecode, p: &Plan) -> Result<()> {
    let void = prim_type(code, "void", |t| matches!(t, Type::Void))?;

    let [pending] = append_fields(code, p.conv_t, [("mpUpgradeItem", p.selected.1)])?;
    let f = &mut code.functions[p.upgrade];
    let (b, btn) = (new_reg(f, p.bool_t), new_reg(f, p.btn.1));
    let mut a = asm::Asm::new();
    a.op(Opcode::Field {
        dst: b,
        obj: p.game_reg,
        field: p.is_auth,
    });
    a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "end");
    let item = new_reg(f, p.selected.1);
    a.op(Opcode::GetThis {
        dst: item,
        field: pending,
    });
    a.jmp(
        Opcode::JNull {
            reg: item,
            offset: 0,
        },
        "send",
    );
    a.op(Opcode::Ret { ret: p.ret });
    a.label("send");
    a.op(Opcode::SetThis {
        field: pending,
        src: p.item_reg,
    });
    a.op(Opcode::GetThis {
        dst: btn,
        field: p.btn.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: btn,
            offset: 0,
        },
        "end",
    );
    a.op(Opcode::Bool {
        dst: b,
        value: hlbc::types::ValBool(false),
    });
    a.call(b, p.set_enable, &[btn, b]);
    a.label("end");
    insert_ops(f, 4, a.finish());

    let apply_fun = code.functions[p.apply].findex;
    let f = &mut code.functions[p.paid];
    let (v, b) = (new_reg(f, void), new_reg(f, p.bool_t));
    let (game, parent) = (new_reg(f, p.game.1), new_reg(f, p.parent.1));
    let mut a = asm::Asm::new();
    a.op(Opcode::GetThis {
        dst: game,
        field: p.game.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: game,
            offset: 0,
        },
        "host",
    );
    a.op(Opcode::Field {
        dst: b,
        obj: game,
        field: p.is_auth,
    });
    a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "host");
    let item = new_reg(f, p.selected.1);
    a.op(Opcode::GetThis {
        dst: item,
        field: pending,
    });
    a.jmp(
        Opcode::JNull {
            reg: item,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::GetThis {
        dst: parent,
        field: p.parent.0,
    });
    a.jmp(
        Opcode::JFalse {
            cond: Reg(1),
            offset: 0,
        },
        "refused",
    );
    a.jmp(
        Opcode::JNull {
            reg: parent,
            offset: 0,
        },
        "apply",
    );
    a.call(v, p.clear, &[Reg(0)]);
    a.label("apply");
    a.op(Opcode::SetThis {
        field: p.selected.0,
        src: item,
    });
    a.call(v, apply_fun, &[p.env]);
    a.op(Opcode::Ret { ret: v });
    a.label("refused");
    a.op(Opcode::Null { dst: item });
    a.op(Opcode::SetThis {
        field: pending,
        src: item,
    });
    a.jmp(
        Opcode::JNull {
            reg: parent,
            offset: 0,
        },
        "ret",
    );
    a.call(v, p.rebuild, &[Reg(0)]);
    a.label("ret");
    a.op(Opcode::Ret { ret: v });
    a.label("host");
    insert_ops(f, p.set_close, a.finish());

    let f = &mut code.functions[p.apply];
    let (v, w) = (new_reg(f, void), new_reg(f, p.conv_t));
    let (parent, item) = (new_reg(f, p.parent.1), new_reg(f, p.selected.1));
    let mut window = f.ops[0].clone();
    let Opcode::EnumField { ref mut dst, .. } = window else {
        unreachable!()
    };
    *dst = w;
    let mut a = asm::Asm::new();
    a.op(window);
    a.op(Opcode::Field {
        dst: item,
        obj: w,
        field: pending,
    });
    a.jmp(
        Opcode::JNull {
            reg: item,
            offset: 0,
        },
        "host",
    );
    a.op(Opcode::Null { dst: item });
    a.op(Opcode::SetField {
        obj: w,
        field: pending,
        src: item,
    });
    a.op(Opcode::Field {
        dst: parent,
        obj: w,
        field: p.parent.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: parent,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::SetField {
        obj: w,
        field: p.selected.0,
        src: p.next,
    });
    a.call(v, p.rebuild, &[w]);
    a.label("ret");
    a.op(Opcode::Ret { ret: v });
    a.label("host");
    // Both arms of the item / pattern choice join at the constructor.
    a.op(std::mem::replace(&mut f.ops[p.make], Opcode::Nop));
    net_guard::insert_at_target(f, p.ctor, a.finish());
    eprintln!(
        "patched guest upgrade: upgrade fn@{}, paid fn@{}, apply fn@{}: a guest keeps the shared window",
        code.functions[p.upgrade].findex.0,
        code.functions[p.paid].findex.0,
        apply_fun.0
    );
    Ok(())
}

/// A guest upgrades a legendary item in the window the host shares, or `code`
/// stays untouched and the reason is logged.
pub(crate) fn patch_guest_upgrade(code: &mut Bytecode) {
    if let Err(e) = plan(code).and_then(|p| apply(code, &p)) {
        crate::skipped(format!("guest upgrade skipped: {e:#}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;

    use crate::testsim::{Sim, V};

    #[test]
    fn guest_keeps_the_shared_window() {
        for name in ["hlboot.dat", "sdlboot.dat"] {
            let Ok(image) = std::fs::read(std::path::Path::new(HLBOOT).with_file_name(name)) else {
                continue;
            };
            let orig = read(&image);
            let p = plan(&orig).unwrap();
            let mut code = read(&image);
            patch_guest_upgrade(&mut code);
            let back = read(&write(&code));
            assert_eq!(back.functions.len(), orig.functions.len());
            for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
                let ours = [p.upgrade, p.paid, p.apply].contains(&i);
                assert_eq!(same(a, b), !ours, "fn@{}", a.findex.0);
                if ours {
                    check_flow(b);
                    check_types(&back, b, 0..b.ops.len());
                }
            }
            exercise(&back, &p, false);
            exercise(&back, &p, true);
        }
    }

    // Interpret the three real functions, delivering tryUse results separately.
    fn exercise(code: &Bytecode, p: &Plan, auth: bool) {
        let up = code.functions[p.upgrade].findex;
        let paid = code.functions[p.paid].findex;
        let apply = code.functions[p.apply].findex;
        let me = field(code, p.game.1, "me").unwrap();
        let inv = field(code, me.1, "inventory").unwrap().0;
        let ui = field(code, p.game.1, "ui").unwrap().0;
        let cost = field(code, p.conv_t, "cost").unwrap().0;
        let on_close = field(code, p.conv_t, "onClose").unwrap().0;
        let mut sim = Sim::new(
            code,
            0,
            |c, f, a| {
                if f == apply {
                    return None;
                }
                let event = match fname(code, f) {
                    "tryUse" => "pay",
                    "set_enable" => {
                        assert_eq!(a[1], V::B(false));
                        "disable"
                    }
                    "removeChildren" => "clear",
                    "rebuild" => "rebuild",
                    "close" => "close",
                    "__constructor__" => "new",
                    "toQuality" => return Some(a[0].clone()),
                    "getOriginalLevel" => return Some(c.key_get(&a[0], "level")),
                    "setLevel" => {
                        c.key_set(&a[0], "level".into(), a[1].clone());
                        "level"
                    }
                    "useExactItem" => "use",
                    "addItem" => "add",
                    "rebuildInventory" => "refresh",
                    other => panic!("unexpected {other}"),
                };
                c.log.push((event, a.to_vec()));
                Some(V::Null)
            },
            |c, _, _| c.obj(&[]),
        );
        let inventory = sim.c.obj(&[]);
        let player = sim.c.obj(&[(inv, inventory)]);
        let btn = sim.c.obj(&[]);
        let game = sim
            .c
            .obj(&[(me.0, player), (ui, btn.clone()), (p.is_auth, V::B(auth))]);
        let first = sim.c.obj(&[]);
        sim.c.key_set(&first, "level".into(), V::I(5));
        let w = sim.c.obj(&[
            (p.game.0, game),
            (p.parent.0, btn.clone()),
            (p.btn.0, btn),
            (p.selected.0, first),
            (cost, V::I(100)),
        ]);
        let events = |sim: &Sim<'_>| sim.c.log.iter().map(|e| e.0).collect::<Vec<_>>();
        for (i, (ok, closed)) in [(false, false), (true, false), (true, false), (true, true)]
            .into_iter()
            .enumerate()
        {
            let old = sim.c.get(&w, p.selected.0);
            sim.run(up, vec![w.clone()]);
            if !auth {
                // Selecting another item can rebuild the UI before the result.
                if ok {
                    sim.c.set(&w, p.selected.0, w.clone());
                }
                sim.run(up, vec![w.clone()]);
                assert_eq!(events(&sim), ["disable", "pay"]);
            } else {
                assert_eq!(events(&sim), ["pay"]);
            }
            let args = sim.c.take("pay").pop().unwrap();
            assert_eq!(args[2], V::I(100));
            assert_eq!(args[3], V::Clo(paid, Box::new(w.clone())));
            sim.c.log.clear();
            if closed {
                sim.c.set(&w, p.parent.0, V::Null);
            }
            sim.run(paid, vec![w.clone(), V::B(ok)]);
            if auth {
                // Host and solo keep vanilla's onClose even on a false result.
                assert_eq!(events(&sim), ["close"]);
                let V::Clo(f, env) = sim.c.get(&w, on_close) else {
                    panic!("missing onClose")
                };
                assert_eq!(f, apply);
                sim.run(f, vec![*env]);
                assert_eq!(
                    events(&sim),
                    ["close", "level", "use", "add", "refresh", "new"]
                );
                sim.c.log.clear();
                if ok {
                    break;
                }
                continue;
            }
            assert_eq!(sim.c.get(&w, on_close), V::Null);
            if !ok {
                assert_eq!(events(&sim), ["rebuild"]);
                assert_eq!(sim.c.get(&w, p.selected.0), old);
            } else {
                if closed {
                    assert_eq!(events(&sim), ["level", "use", "add", "refresh"]);
                } else {
                    assert_eq!(
                        events(&sim),
                        ["clear", "level", "use", "add", "refresh", "rebuild"]
                    );
                }
                assert_eq!(sim.c.take("use")[0][1], old);
                let new = &sim.c.take("add")[0][1];
                assert_eq!(sim.c.key_get(new, "level"), V::I(5 + i as i32));
                if !closed {
                    assert_eq!(&sim.c.get(&w, p.selected.0), new);
                }
            }
            sim.c.log.clear();
            sim.run(paid, vec![w.clone(), V::B(ok)]);
            assert!(sim.c.log.is_empty(), "duplicate reply");
        }
    }

    /// A paid closure that does something else is refused and left as it was.
    #[test]
    fn refuses_unexpected_shapes() {
        let Some(image) = game() else { return };
        let mut code = read(&image);
        let p = plan(&code).expect("plan");
        code.functions[p.paid].ops[p.set_close + 1] = Opcode::Nop;
        let before = write(&code);
        patch_guest_upgrade(&mut code);
        assert!(write(&code) == before);
    }
}
