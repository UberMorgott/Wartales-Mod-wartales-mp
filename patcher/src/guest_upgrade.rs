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
// removeChildren() first, as close() does in vanilla. In addition:
//   - FakeInventory.updatePlayerInventory returns early on ItemSlotMode.ViewOnly:
//     a read-only list must never write its stale snapshot back to me.inventory,
//     which otherwise resurrects items moved out and deletes items moved in
//     (e.g. via all_inv) while the window is open.
//   - upgrade() checks PlayerInventory.getExactCount(me.inventory, selectedItem)
//     before calling tryUse (for both Host and Guest): if the item was already
//     moved out, it clears selectedItem, rebuilds, and returns without paying
//     Gold. On a Guest, it also records the item in global `upgrade_lock`
//     (cleared on Game.dispose and in paid() for both ok and !ok), and
//     st.Inventory._networkOperation refuses slot ops on `upgrade_lock` during
//     the 1-RTT tryUse window.
//   - applyUpgrade keeps PlayerInventory.getExactCount(me.inventory, selectedItem)
//     before useExactItem / addItem as defense-in-depth: if a peer still moved
//     the item out before applyUpgrade, it skips the swap and continues with
//     next = null (no host localUseExactItem throw, no guest newItem dupe).
// Its X then reaches the host, which closes both windows and runs the script on.
//
// Validated before editing; a mismatch skips the pass (logged).

use super::*;

struct Plan {
    upgrade: usize,
    game_reg: Reg,
    item_reg: Reg,
    inv_reg: Reg,
    ret: Reg,
    paid: usize,
    /// Op `onClose = applyUpgrade`, the register of applyUpgrade's captures.
    set_close: usize,
    env: Reg,
    apply: usize,
    /// First op of the `useExactItem(me.inventory, selectedItem, &1, null)` setup.
    use_at: usize,
    use_inv: Reg,
    use_item: Reg,
    get_exact: RefFun,
    make: usize,
    ctor: usize,
    next: Reg,
    fake_upd: usize,
    fake_mode: (RefField, RefType),
    view_only: i32,
    dispose: usize,
    net_op: usize,
    /// Op right after the 5-op `cell.k` load window in `st.Inventory._networkOperation`.
    net_op_at: usize,
    net_op_item: Reg,
    conv_t: RefType,
    game: (RefField, RefType),
    is_auth: RefField,
    bool_t: RefType,
    i32_t: RefType,
    void_t: RefType,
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
    let inv_t = obj_type(code, "st.Inventory")?;
    let fake_inv_t = obj_type(code, "ui.comp.FakeInventory")?;
    let bool_t = prim_type(code, "bool", |t| matches!(t, Type::Bool))?;
    let i32_t = prim_type(code, "i32", |t| matches!(t, Type::I32))?;
    let void_t = prim_type(code, "void", |t| matches!(t, Type::Void))?;
    let game = field(code, conv_t, "game")?;
    let selected = field(code, conv_t, "selectedItem")?;
    let on_close = field(code, conv_t, "onClose")?.0;
    let btn = field(code, conv_t, "upgradeBtn")?;
    let fake_mode = field(code, fake_inv_t, "mode")?;
    let Type::Enum { constructs, .. } = &code.types[fake_mode.1 .0] else {
        bail!("FakeInventory.mode is not an enum");
    };
    let view_only = constructs
        .iter()
        .position(|c| s(code, c.name) == "ViewOnly" && c.params.is_empty())
        .context("ItemSlotMode.ViewOnly not found")? as i32;
    let fake_upd = fun_index(code, proto(code, fake_inv_t, "updatePlayerInventory")?)?;
    let fu = &code.functions[fake_upd];
    if sig(code, fu.findex)? != (vec![fake_inv_t], void_t)
        || (0..fu.ops.len()).any(|i| jump_targets(fu, i).contains(&0))
    {
        bail!("FakeInventory.updatePlayerInventory: unexpected signature or jump to op 0");
    }
    let get_exact = diag::static_fn(
        code,
        "st.player._PlayerInventory.$PlayerInventory_Impl_",
        "getExactCount",
    )?
    .findex;
    if sig(code, get_exact)? != (vec![inv_t, selected.1], i32_t) {
        bail!("PlayerInventory.getExactCount: unexpected signature");
    }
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

    let dispose = crate::game_dispose_fi(code)?;
    let net_op_fn = method(code, inv_t, "_networkOperation")?;
    if sig(code, net_op_fn.findex)?.1 != bool_t {
        bail!("st.Inventory._networkOperation does not return Bool");
    }
    let net_op = fun_index(code, net_op_fn.findex)?;
    let cell_k_hits: Vec<(usize, Reg)> = net_op_fn
        .ops
        .windows(5)
        .enumerate()
        .filter_map(|(start, w)| match *w {
            [Opcode::JNotNull {
                reg: cell,
                offset: 2,
            }, Opcode::Null { dst: item0 }, Opcode::JAlways { offset: 2 }, Opcode::NullCheck { reg: checked }, Opcode::Field {
                dst: item1,
                obj,
                field: k_field,
            }] if cell == checked
                && cell == obj
                && item0 == item1
                && net_op_fn.regs[item1.0 as usize] == selected.1
                && matches!(
                    &code.types[net_op_fn.regs[cell.0 as usize].0],
                    Type::Virtual { fields }
                        if fields.get(k_field.0).is_some_and(|f| s(code, f.name) == "k")
                ) =>
            {
                Some((start + 5, item1))
            }
            _ => None,
        })
        .collect();
    let [(net_op_at, net_op_item)] = cell_k_hits[..] else {
        bail!(
            "st.Inventory._networkOperation: {} cell.k load windows (want 1)",
            cell_k_hits.len()
        );
    };
    if (0..net_op_fn.ops.len()).any(|i| {
        !(net_op_at - 5..net_op_at).contains(&i)
            && jump_targets(net_op_fn, i)
                .iter()
                .any(|&t| (net_op_at - 2..net_op_at).contains(&t))
    }) {
        bail!("st.Inventory._networkOperation: external jump into cell.k load");
    }

    let me = field(code, game_t, "me")?;
    let inv_field = typed(code, me.1, "inventory", inv_t)?;
    let up = method(code, conv_t, "upgrade")?;
    let (paid, this) = closure(up)?;
    let [Opcode::GetThis {
        dst: item_reg,
        field: sel,
    }, Opcode::JNull { reg, .. }, Opcode::GetThis {
        dst: game_reg,
        field: gf,
    }, Opcode::NullCheck { reg: checked }, Opcode::Field {
        dst: me_reg,
        obj: me_obj,
        field: me_f,
    }, Opcode::NullCheck { reg: me_checked }, Opcode::Field {
        dst: inv_reg,
        obj: inv_obj,
        field: inv_f,
    }, .., Opcode::InstanceClosure { dst, .. }, Opcode::Call4 { fun, arg3, .. }, Opcode::Ret { ret }] =
        up.ops[..]
    else {
        bail!("upgrade(): unexpected shape")
    };
    if this != Reg(0)
        || sel != selected.0
        || item_reg != reg
        || gf != game.0
        || game_reg != checked
        || me_obj != game_reg
        || me_f != me.0
        || me_checked != me_reg
        || inv_obj != me_reg
        || inv_f != inv_field
        || up.regs[inv_reg.0 as usize] != inv_t
        || dst != arg3
        || fname(code, fun) != "tryUse"
        || jump_targets(up, 1) != [up.ops.len() - 1]
        || (0..up.ops.len()).any(|i| jump_targets(up, i).iter().any(|&t| (4..=7).contains(&t)))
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
    let uses: Vec<(usize, Reg, Reg)> = g
        .ops
        .iter()
        .enumerate()
        .filter_map(|(i, o)| match *o {
            Opcode::Call4 {
                fun, arg0, arg1, ..
            } if i < make && fname(code, fun) == "useExactItem" => Some((i, arg0, arg1)),
            _ => None,
        })
        .collect();
    let [(use_call, use_inv, use_item)] = uses[..] else {
        bail!("applyUpgrade: {} useExactItem calls (want 1)", uses.len());
    };
    let prep = use_call
        .checked_sub(3)
        .and_then(|start| g.ops.get(start..use_call))
        .context("applyUpgrade: useExactItem too early")?;
    let use_at = use_call - 3;
    if !matches!(
        prep,
        [
            Opcode::Int { dst: c, .. },
            Opcode::Ref { dst: r, src },
            Opcode::Null { .. },
        ] if src == c && matches!(g.ops[use_call], Opcode::Call4 { arg2, .. } if arg2 == *r)
    ) || g.regs[use_inv.0 as usize] != inv_t
        || g.regs[use_item.0 as usize] != selected.1
        || (0..g.ops.len()).any(|i| {
            jump_targets(g, i)
                .iter()
                .any(|&t| (use_at..=use_call).contains(&t))
        })
        || !g.ops[use_call + 1..make]
            .iter()
            .any(|o| matches!(o, Opcode::Call3 { fun, .. } if fname(code, *fun) == "addItem"))
    {
        bail!("applyUpgrade: unexpected useExactItem/addItem shape");
    }
    Ok(Plan {
        upgrade: fun_index(code, up.findex)?,
        game_reg,
        item_reg,
        inv_reg,
        ret,
        paid,
        set_close: n - 3,
        env,
        apply,
        use_at,
        use_inv,
        use_item,
        get_exact,
        make,
        ctor,
        next,
        fake_upd,
        fake_mode,
        view_only,
        dispose,
        net_op,
        net_op_at,
        net_op_item,
        conv_t,
        game,
        is_auth: typed(code, game_t, "isAuth", bool_t)?,
        bool_t,
        i32_t,
        void_t,
        parent: field(code, conv_t, "parent")?,
        selected,
        btn,
        set_enable,
        rebuild: method(code, conv_t, "rebuild")?.findex,
        clear,
    })
}

fn apply(code: &mut Bytecode, p: &Plan) -> Result<()> {
    let [pending] = append_fields(code, p.conv_t, [("mpUpgradeItem", p.selected.1)])?;
    let upgrade_lock = add_global(code, p.selected.1);
    crate::forget_on_game_dispose(code, p.dispose, &[upgrade_lock]);
    let view_only_int = int_const(code, p.view_only);
    let zero_int = int_const(code, 0);

    // Part 1: ViewOnly FakeInventory never writes its stale snapshot back to me.inventory.
    let f = &mut code.functions[p.fake_upd];
    let (m, idx, vo, v) = (
        new_reg(f, p.fake_mode.1),
        new_reg(f, p.i32_t),
        new_reg(f, p.i32_t),
        new_reg(f, p.void_t),
    );
    let mut a = asm::Asm::new();
    a.op(Opcode::GetThis {
        dst: m,
        field: p.fake_mode.0,
    });
    a.jmp(Opcode::JNull { reg: m, offset: 0 }, "cont");
    a.op(Opcode::EnumIndex { dst: idx, value: m });
    a.op(Opcode::Int {
        dst: vo,
        ptr: view_only_int,
    });
    a.jmp(
        Opcode::JNotEq {
            a: idx,
            b: vo,
            offset: 0,
        },
        "cont",
    );
    a.op(Opcode::Ret { ret: v });
    a.label("cont");
    insert_ops(f, 0, a.finish());

    // Part A: Guest in-flight guard, pre-payment item presence check (Host + Guest),
    // and Guest lock + button disable right after `inv_reg = me.inventory`.
    let f = &mut code.functions[p.upgrade];
    let (b, btn, cur) = (
        new_reg(f, p.bool_t),
        new_reg(f, p.btn.1),
        new_reg(f, p.selected.1),
    );
    let (cnt, zero, v) = (
        new_reg(f, p.i32_t),
        new_reg(f, p.i32_t),
        new_reg(f, p.void_t),
    );
    let mut a = asm::Asm::new();
    a.op(Opcode::Field {
        dst: b,
        obj: p.game_reg,
        field: p.is_auth,
    });
    a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "check_present");
    a.op(Opcode::GetThis {
        dst: cur,
        field: pending,
    });
    a.jmp(
        Opcode::JNull {
            reg: cur,
            offset: 0,
        },
        "check_present",
    );
    a.op(Opcode::Ret { ret: p.ret });
    a.label("check_present");
    a.jmp(
        Opcode::JNull {
            reg: p.inv_reg,
            offset: 0,
        },
        "missing",
    );
    a.call(cnt, p.get_exact, &[p.inv_reg, p.item_reg]);
    a.op(Opcode::Int {
        dst: zero,
        ptr: zero_int,
    });
    a.jmp(
        Opcode::JSGt {
            a: cnt,
            b: zero,
            offset: 0,
        },
        "present",
    );
    a.label("missing");
    a.op(Opcode::Null { dst: cur });
    a.op(Opcode::SetThis {
        field: p.selected.0,
        src: cur,
    });
    a.call(v, p.rebuild, &[Reg(0)]);
    a.op(Opcode::Ret { ret: p.ret });
    a.label("present");
    a.jmp(Opcode::JTrue { cond: b, offset: 0 }, "end");
    a.op(Opcode::SetThis {
        field: pending,
        src: p.item_reg,
    });
    a.op(Opcode::SetGlobal {
        global: upgrade_lock,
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
    insert_ops(f, 7, a.finish());

    let apply_fun = code.functions[p.apply].findex;
    let f = &mut code.functions[p.paid];
    let (v, b) = (new_reg(f, p.void_t), new_reg(f, p.bool_t));
    let (game, parent) = (new_reg(f, p.game.1), new_reg(f, p.parent.1));
    let (item, cur) = (new_reg(f, p.selected.1), new_reg(f, p.selected.1));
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
    // Part B: clear upgrade_lock on both ok and !ok (before synchronous applyUpgrade).
    a.op(Opcode::GetGlobal {
        dst: cur,
        global: upgrade_lock,
    });
    a.jmp(
        Opcode::JNotEq {
            a: cur,
            b: item,
            offset: 0,
        },
        "keep_lock",
    );
    a.op(Opcode::Null { dst: cur });
    a.op(Opcode::SetGlobal {
        global: upgrade_lock,
        src: cur,
    });
    a.label("keep_lock");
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
    let (v, w) = (new_reg(f, p.void_t), new_reg(f, p.conv_t));
    let (parent, item) = (new_reg(f, p.parent.1), new_reg(f, p.selected.1));
    let (cnt, zero) = (new_reg(f, p.i32_t), new_reg(f, p.i32_t));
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

    // Part 2: skip useExactItem + addItem if selectedItem left me.inventory concurrently.
    let mut g = asm::Asm::new();
    g.jmp(
        Opcode::JNull {
            reg: p.use_inv,
            offset: 0,
        },
        "missing",
    );
    g.jmp(
        Opcode::JNull {
            reg: p.use_item,
            offset: 0,
        },
        "missing",
    );
    g.call(cnt, p.get_exact, &[p.use_inv, p.use_item]);
    g.op(Opcode::Int {
        dst: zero,
        ptr: zero_int,
    });
    g.jmp(
        Opcode::JSGt {
            a: cnt,
            b: zero,
            offset: 0,
        },
        "ok",
    );
    g.label("missing");
    g.op(Opcode::Null { dst: p.next });
    // After inserting k ops at p.use_at, this last op sits at p.use_at + k - 1
    // and the Guest/Host handler starts at p.ctor + k: offset = p.ctor - p.use_at.
    g.op(Opcode::JAlways {
        offset: p.ctor as i32 - p.use_at as i32,
    });
    g.label("ok");
    insert_ops(f, p.use_at, g.finish());

    // Part C: refuse slot ops on the item currently locked in-flight by a guest upgrade.
    let f = &mut code.functions[p.net_op];
    let (lock, ret_b) = (new_reg(f, p.selected.1), new_reg(f, p.bool_t));
    let mut a = asm::Asm::new();
    a.op(Opcode::GetGlobal {
        dst: lock,
        global: upgrade_lock,
    });
    a.jmp(
        Opcode::JNull {
            reg: lock,
            offset: 0,
        },
        "allow",
    );
    a.jmp(
        Opcode::JNotEq {
            a: p.net_op_item,
            b: lock,
            offset: 0,
        },
        "allow",
    );
    a.op(Opcode::Bool {
        dst: ret_b,
        value: hlbc::types::ValBool(false),
    });
    a.op(Opcode::Ret { ret: ret_b });
    a.label("allow");
    insert_ops(f, p.net_op_at, a.finish());

    eprintln!(
        "patched guest upgrade: upgrade fn@{}, paid fn@{}, apply fn@{}, fake_upd fn@{}, net_op fn@{}, dispose fn@{}: guest keeps shared window, ViewOnly skips writeback, pre-payment + applyUpgrade item checks, in-flight upgrade lock",
        code.functions[p.upgrade].findex.0,
        code.functions[p.paid].findex.0,
        apply_fun.0,
        code.functions[p.fake_upd].findex.0,
        code.functions[p.net_op].findex.0,
        code.functions[p.dispose].findex.0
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
            assert_eq!(back.globals.len(), orig.globals.len() + 1);
            for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
                let ours =
                    [p.upgrade, p.paid, p.apply, p.fake_upd, p.net_op, p.dispose].contains(&i);
                assert_eq!(same(a, b), !ours, "fn@{}", a.findex.0);
                if ours {
                    check_flow(b);
                    check_types(&back, b, 0..b.ops.len());
                    assert!(
                        unreachable_ops(b).is_empty(),
                        "{name} fn@{} has unreachable ops",
                        b.findex.0
                    );
                    assert!(
                        overlapping_loops(b).is_empty(),
                        "{name} fn@{} has overlapping loops",
                        b.findex.0
                    );
                }
            }
            shifted(
                &orig.functions[p.net_op],
                &back.functions[p.net_op],
                p.net_op_at,
                5,
            );
            shifted(&orig.functions[p.dispose], &back.functions[p.dispose], 0, 2);
            assert_eq!(
                crate::jit_names::offending(&back).len(),
                crate::jit_names::offending(&orig).len(),
                "{name}: jit_names"
            );
            assert_eq!(
                crate::jit_globals::offending(&back).len(),
                crate::jit_globals::offending(&orig).len(),
                "{name}: jit_globals"
            );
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
                    "getExactCount" => return Some(V::I(1)),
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

    fn virtual_k_field(code: &Bytecode, f: &Function) -> RefField {
        f.ops
            .iter()
            .find_map(|o| match *o {
                Opcode::ToVirtual { dst, .. } => match &code.types[f.regs[dst.0 as usize].0] {
                    Type::Virtual { fields } => fields
                        .iter()
                        .position(|fld| s(code, fld.name) == "k")
                        .map(RefField),
                    _ => None,
                },
                _ => None,
            })
            .expect("virtual .k field")
    }

    /// ViewOnly FakeInventory never writes its snapshot back to me.inventory
    /// (preventing resurrection of moved-out items and deletion of moved-in items),
    /// while editable modes keep vanilla writeback.
    #[test]
    fn fake_inventory_view_only_skips_writeback() {
        for name in ["hlboot.dat", "sdlboot.dat"] {
            let Ok(image) = std::fs::read(std::path::Path::new(HLBOOT).with_file_name(name)) else {
                continue;
            };
            let orig = read(&image);
            let p = plan(&orig).unwrap();
            let mut code = read(&image);
            patch_guest_upgrade(&mut code);
            let back = read(&write(&code));

            let run = |bc: &Bytecode, mode_idx: Option<i32>| {
                let fake_t = obj_type(bc, "ui.comp.FakeInventory").unwrap();
                let f_inv = field(bc, fake_t, "inventory").unwrap().0;
                let f_fake = field(bc, fake_t, "fakeInventory").unwrap().0;
                let f_start = field(bc, fake_t, "startItems").unwrap().0;
                let f_filter = field(bc, fake_t, "filterItems").unwrap().0;
                let arr_t = obj_type(bc, "hl.types.ArrayObj").unwrap();
                let arr_len = field(bc, arr_t, "length").unwrap().0;
                let arr_raw = field(bc, arr_t, "array").unwrap().0;
                let upd = bc.functions[p.fake_upd].findex;
                let k_f = virtual_k_field(bc, &bc.functions[p.fake_upd]);
                let filter_fn = bc.functions[p.upgrade].findex;

                let mut sim = Sim::new(
                    bc,
                    0,
                    move |c, f, a| {
                        if f == filter_fn {
                            return Some(V::B(true));
                        }
                        match fname(bc, f) {
                            "getAllItems" => Some(c.map("inv", "all")),
                            "insertStartItems" => {
                                let si = c.get(&a[0], f_start);
                                let V::I(n) = c.get(&si, arr_len) else {
                                    panic!("startItems.length not I32");
                                };
                                let raw = c.get(&si, arr_raw);
                                c.key_set(&raw, format!("i{n}"), a[1].clone());
                                c.set(&si, arr_len, V::I(n + 1));
                                Some(V::Null)
                            }
                            "getStackCount" => Some(c.key_get(&a[1], "fake_count")),
                            "setStackCount" => {
                                c.log.push(("setStackCount", a.to_vec()));
                                Some(V::Null)
                            }
                            other => panic!("unexpected {other}"),
                        }
                    },
                    |_, _, _| unreachable!(),
                );
                let inv = sim.c.obj(&[]);
                let fake = sim.c.obj(&[]);
                let moved_out = sim.c.obj(&[]);
                sim.c.key_set(&moved_out, "fake_count".into(), V::I(1));
                let moved_in = sim.c.obj(&[]);
                sim.c.key_set(&moved_in, "fake_count".into(), V::I(0));
                let moved_in_entry = sim.c.obj(&[(k_f, moved_in.clone())]);
                let all_items = sim.c.arr(arr_len, arr_raw, vec![moved_in_entry]);
                sim.c.put("inv", "all", all_items);
                let start_items = sim.c.arr(arr_len, arr_raw, vec![moved_out.clone()]);
                let mode = match mode_idx {
                    Some(i) => sim.c.enm(i, vec![]),
                    None => V::Null,
                };
                let fi = sim.c.obj(&[
                    (p.fake_mode.0, mode),
                    (f_inv, inv.clone()),
                    (f_fake, fake),
                    (f_start, start_items),
                    (f_filter, V::Fun(filter_fn)),
                ]);
                sim.run(upd, vec![fi]);
                (sim.c.take("setStackCount"), inv, moved_out, moved_in)
            };

            // Patched ViewOnly: neither resurrects moved_out nor deletes moved_in.
            let (calls, _, _, _) = run(&back, Some(p.view_only));
            assert!(
                calls.is_empty(),
                "{name}: ViewOnly must skip writeback: {calls:?}"
            );

            // Unpatched ViewOnly both resurrects moved_out (1) and deletes moved_in (0).
            let (old_calls, inv, moved_out, moved_in) = run(&orig, Some(p.view_only));
            assert_eq!(
                old_calls,
                vec![
                    vec![inv.clone(), moved_out, V::I(1)],
                    vec![inv, moved_in, V::I(0)],
                ],
                "{name}: expected vanilla writeback bug"
            );

            // Non-ViewOnly (and null mode) still writes back normally.
            let other_mode = if p.view_only == 0 { 1 } else { 0 };
            for m in [Some(other_mode), None] {
                let (calls, inv, moved_out, moved_in) = run(&back, m);
                assert_eq!(
                    calls,
                    vec![
                        vec![inv.clone(), moved_out, V::I(1)],
                        vec![inv, moved_in, V::I(0)],
                    ],
                    "{name}: mode {m:?} must keep writeback"
                );
            }
        }
    }

    /// If selectedItem was moved out of me.inventory before applyUpgrade runs,
    /// neither host nor guest calls useExactItem (host assert) or addItem (dupe);
    /// when selectedItem is present, both still upgrade identically.
    #[test]
    fn apply_upgrade_skips_when_selected_item_moved_out() {
        for name in ["hlboot.dat", "sdlboot.dat"] {
            let Ok(image) = std::fs::read(std::path::Path::new(HLBOOT).with_file_name(name)) else {
                continue;
            };
            let orig = read(&image);
            let p = plan(&orig).unwrap();
            let mut code = read(&image);
            patch_guest_upgrade(&mut code);
            let back = read(&write(&code));

            let me = field(&back, p.game.1, "me").unwrap();
            let inv_f = field(&back, me.1, "inventory").unwrap().0;
            let ui_f = field(&back, p.game.1, "ui").unwrap().0;
            let cost_f = field(&back, p.conv_t, "cost").unwrap().0;
            let on_close_f = field(&back, p.conv_t, "onClose").unwrap().0;
            let inv_t = obj_type(&back, "st.Inventory").unwrap();
            let content_f = field(&back, inv_t, "content").unwrap();
            let content_arr_f = field(&back, content_f.1, "array").unwrap().0;
            let arr_t = obj_type(&back, "hl.types.ArrayObj").unwrap();
            let arr_len = field(&back, arr_t, "length").unwrap().0;
            let arr_raw = field(&back, arr_t, "array").unwrap().0;
            let inv_get_exact_fi =
                fun_index(&back, proto(&back, inv_t, "getExactCount").unwrap()).unwrap();
            let k_f = virtual_k_field(&back, &back.functions[inv_get_exact_fi]);

            let run = |bc: &Bytecode, auth: bool, present: bool, closed: bool| {
                let up = bc.functions[p.upgrade].findex;
                let paid = bc.functions[p.paid].findex;
                let apply = bc.functions[p.apply].findex;
                let mut sim = Sim::new(
                    bc,
                    0,
                    move |c, f, a| {
                        if f == apply || fname(bc, f) == "getExactCount" {
                            return None;
                        }
                        let event = match fname(bc, f) {
                            "tryUse" => "pay",
                            "set_enable" => "disable",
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
                            "isGlobal" => return Some(V::B(false)),
                            "get_count" => return Some(V::I(1)),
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
                let other = sim.c.obj(&[]);
                let item = sim.c.obj(&[]);
                sim.c.key_set(&item, "level".into(), V::I(7));
                // Item is present when upgrade() is clicked, then moved out before paid/applyUpgrade.
                let entries = vec![
                    sim.c.obj(&[(k_f, other.clone())]),
                    sim.c.obj(&[(k_f, item.clone())]),
                ];
                let arr = sim.c.arr(arr_len, arr_raw, entries);
                let content = sim.c.obj(&[(content_arr_f, arr)]);
                let inventory = sim.c.obj(&[(content_f.0, content.clone())]);
                let player = sim.c.obj(&[(inv_f, inventory)]);
                let btn = sim.c.obj(&[]);
                let game =
                    sim.c
                        .obj(&[(me.0, player), (ui_f, btn.clone()), (p.is_auth, V::B(auth))]);
                let prev_close = sim.c.obj(&[]);
                let w = sim.c.obj(&[
                    (p.game.0, game),
                    (p.parent.0, btn.clone()),
                    (p.btn.0, btn),
                    (p.selected.0, item.clone()),
                    (cost_f, V::I(100)),
                    (on_close_f, prev_close),
                ]);
                sim.run(up, vec![w.clone()]);
                assert_eq!(sim.c.take("pay").len(), 1);
                sim.c.log.clear();
                if !present {
                    let cell = sim.c.obj(&[(k_f, other)]);
                    let moved = sim.c.arr(arr_len, arr_raw, vec![cell]);
                    sim.c.set(&content, content_arr_f, moved);
                }
                if closed {
                    sim.c.set(&w, p.parent.0, V::Null);
                }
                sim.run(paid, vec![w.clone(), V::B(true)]);
                if auth {
                    let V::Clo(f, env) = sim.c.get(&w, on_close_f) else {
                        panic!("missing onClose");
                    };
                    assert_eq!(f, apply);
                    sim.run(f, vec![*env]);
                }
                let events: Vec<&'static str> = sim.c.log.iter().map(|e| e.0).collect();
                let new_args = sim.c.take("new");
                let sel = sim.c.get(&w, p.selected.0);
                (events, new_args, sel, item)
            };

            // Guest, item moved out (window open): skips useExactItem & addItem, clears selection, rebuilds.
            let (ev, _, sel, _) = run(&back, false, false, false);
            assert_eq!(
                ev,
                ["clear", "level", "rebuild"],
                "{name}: guest moved-out open"
            );
            assert_eq!(sel, V::Null, "{name}: guest selection cleared");

            // Guest, item moved out (window already closed): skips useExactItem & addItem, no rebuild.
            let (ev, _, _, _) = run(&back, false, false, true);
            assert_eq!(ev, ["level"], "{name}: guest moved-out closed");

            // Host, item moved out: skips useExactItem (would throw!) & addItem, reopens with null selection.
            let (ev, new_args, _, _) = run(&back, true, false, false);
            assert_eq!(ev, ["close", "level", "new"], "{name}: host moved-out");
            assert_eq!(
                new_args[0][1],
                V::Null,
                "{name}: host reopens with null selection"
            );

            // Unpatched applyUpgrade still called useExactItem + addItem even when item was absent.
            let (old_ev, _, _, _) = run(&orig, true, false, false);
            assert_eq!(
                old_ev,
                ["close", "level", "use", "add", "refresh", "new"],
                "{name}: expected unpatched applyUpgrade to call use/add when absent"
            );

            // Present item: host (and solo) & guest upgrade identically through real getExactCount.
            let (ev, new_args, _, item) = run(&back, true, true, false);
            assert_eq!(
                ev,
                ["close", "level", "use", "add", "refresh", "new"],
                "{name}: host present"
            );
            assert_ne!(new_args[0][1], V::Null);
            assert_ne!(new_args[0][1], item);

            let (ev, _, sel, item) = run(&back, false, true, false);
            assert_eq!(
                ev,
                ["clear", "level", "use", "add", "refresh", "rebuild"],
                "{name}: guest present"
            );
            assert_ne!(sel, V::Null);
            assert_ne!(sel, item);
        }
    }

    /// Pre-click move-out (Host and Guest): if selectedItem is already absent
    /// from me.inventory (or inventory is null), upgrade() clears selectedItem,
    /// calls rebuild(), and never calls tryUse (0 Gold spent) or locks the item.
    #[test]
    fn pre_click_move_out_skips_payment() {
        for name in ["hlboot.dat", "sdlboot.dat"] {
            let Ok(image) = std::fs::read(std::path::Path::new(HLBOOT).with_file_name(name)) else {
                continue;
            };
            let orig = read(&image);
            let p = plan(&orig).unwrap();
            let mut code = read(&image);
            patch_guest_upgrade(&mut code);
            let back = read(&write(&code));
            let lock_global = RefGlobal(orig.globals.len());
            let pending_f = field(&back, p.conv_t, "mpUpgradeItem").unwrap().0;
            let me = field(&back, p.game.1, "me").unwrap();
            let inv_f = field(&back, me.1, "inventory").unwrap().0;
            let cost_f = field(&back, p.conv_t, "cost").unwrap().0;
            let up = back.functions[p.upgrade].findex;

            for auth in [true, false] {
                for has_inv in [true, false] {
                    let mut sim = Sim::new(
                        &back,
                        0,
                        |c, f, a| {
                            let event = match fname(&back, f) {
                                "getExactCount" => return Some(V::I(0)),
                                "rebuild" => "rebuild",
                                "tryUse" => "pay",
                                "set_enable" => "disable",
                                other => panic!("unexpected {other}"),
                            };
                            c.log.push((event, a.to_vec()));
                            Some(V::Null)
                        },
                        |c, _, _| c.obj(&[]),
                    );
                    let inventory = if has_inv { sim.c.obj(&[]) } else { V::Null };
                    let player = sim.c.obj(&[(inv_f, inventory)]);
                    let btn = sim.c.obj(&[]);
                    let game = sim.c.obj(&[(me.0, player), (p.is_auth, V::B(auth))]);
                    let item = sim.c.obj(&[]);
                    let w = sim.c.obj(&[
                        (p.game.0, game),
                        (p.parent.0, btn.clone()),
                        (p.btn.0, btn),
                        (p.selected.0, item),
                        (cost_f, V::I(100)),
                    ]);
                    sim.run(up, vec![w.clone()]);
                    let events: Vec<&'static str> = sim.c.log.iter().map(|e| e.0).collect();
                    assert_eq!(
                        events,
                        ["rebuild"],
                        "{name}: auth={auth} has_inv={has_inv} must skip tryUse"
                    );
                    assert_eq!(sim.c.get(&w, p.selected.0), V::Null);
                    assert_eq!(sim.c.get(&w, pending_f), V::Null);
                    assert_eq!(sim.global(lock_global), V::Null);
                }
            }
        }
    }

    /// In-flight 1-RTT lock: Guest upgrade() locks `L` in `upgrade_lock`,
    /// `_networkOperation` refuses slots holding `L` while allowing other items
    /// and empty cells, `paid(true)` (open or closed) and `paid(false)` clear
    /// the lock, and `Game.dispose` also clears it. Host never sets the lock.
    #[test]
    fn in_flight_upgrade_lock_blocks_net_op_and_clears_on_paid_and_dispose() {
        for name in ["hlboot.dat", "sdlboot.dat"] {
            let Ok(image) = std::fs::read(std::path::Path::new(HLBOOT).with_file_name(name)) else {
                continue;
            };
            let orig = read(&image);
            let p = plan(&orig).unwrap();
            let mut code = read(&image);
            patch_guest_upgrade(&mut code);
            let back = read(&write(&code));
            let lock_global = RefGlobal(orig.globals.len());
            assert_eq!(back.globals[lock_global.0], p.selected.1);

            let net_op_fn = &back.functions[p.net_op];
            let Opcode::Field {
                obj: cell_reg,
                field: k_field,
                ..
            } = net_op_fn.ops[p.net_op_at - 1]
            else {
                panic!("expected cell.k Field at net_op_at - 1");
            };
            let Opcode::Ret { ret: ret_b } = net_op_fn.ops[p.net_op_at + 4] else {
                panic!("expected Ret at net_op_at + 4");
            };

            let up = back.functions[p.upgrade].findex;
            let paid = back.functions[p.paid].findex;
            let apply = back.functions[p.apply].findex;
            let dispose_fn = &back.functions[p.dispose];
            let me = field(&back, p.game.1, "me").unwrap();
            let inv_f = field(&back, me.1, "inventory").unwrap().0;
            let ui_f = field(&back, p.game.1, "ui").unwrap().0;
            let cost_f = field(&back, p.conv_t, "cost").unwrap().0;

            let mut sim = Sim::new(
                &back,
                0,
                |c, f, a| {
                    if f == apply {
                        return None;
                    }
                    let event = match fname(&back, f) {
                        "getExactCount" => return Some(V::I(1)),
                        "tryUse" => "pay",
                        "set_enable" => "disable",
                        "removeChildren" => "clear",
                        "rebuild" => "rebuild",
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

            let net_op_allows = |sim: &mut Sim<'_>, cell: V| -> bool {
                let mut r = vec![V::Null; net_op_fn.regs.len()];
                r[cell_reg.0 as usize] = cell;
                r[ret_b.0 as usize] = V::B(true);
                let pc = sim.span(
                    net_op_fn.findex,
                    &mut r,
                    p.net_op_at - 5,
                    &[p.net_op_at + 4, p.net_op_at + 5],
                );
                if pc == p.net_op_at + 4 {
                    assert_eq!(r[ret_b.0 as usize], V::B(false));
                    false
                } else {
                    assert_eq!(pc, p.net_op_at + 5);
                    true
                }
            };

            let inventory = sim.c.obj(&[]);
            let player = sim.c.obj(&[(inv_f, inventory)]);
            let btn = sim.c.obj(&[]);
            let game = sim.c.obj(&[
                (me.0, player),
                (ui_f, btn.clone()),
                (p.is_auth, V::B(false)),
            ]);
            let item_l = sim.c.obj(&[]);
            sim.c.key_set(&item_l, "level".into(), V::I(5));
            let item_other = sim.c.obj(&[]);
            let cell_l = sim.c.obj(&[(k_field, item_l.clone())]);
            let cell_other = sim.c.obj(&[(k_field, item_other)]);
            let w = sim.c.obj(&[
                (p.game.0, game.clone()),
                (p.parent.0, btn.clone()),
                (p.btn.0, btn.clone()),
                (p.selected.0, item_l.clone()),
                (cost_f, V::I(100)),
            ]);

            // Before click: unlocked.
            assert!(net_op_allows(&mut sim, cell_l.clone()), "{name}: unlocked");

            // Guest clicks upgrade on L -> locked; L blocked, other & null allowed.
            sim.run(up, vec![w.clone()]);
            assert_eq!(sim.c.take("pay").len(), 1);
            assert_eq!(sim.global(lock_global), item_l);
            assert!(!net_op_allows(&mut sim, cell_l.clone()), "{name}: L locked");
            assert!(
                net_op_allows(&mut sim, cell_other),
                "{name}: other item allowed"
            );
            assert!(
                net_op_allows(&mut sim, V::Null),
                "{name}: empty cell allowed"
            );

            // paid(true) (open window) clears lock -> L allowed again.
            sim.c.log.clear();
            sim.run(paid, vec![w.clone(), V::B(true)]);
            assert_eq!(sim.global(lock_global), V::Null);
            assert!(
                net_op_allows(&mut sim, cell_l.clone()),
                "{name}: unlocked after paid(true)"
            );

            // Closed window keeps lock active until paid(true) runs, then clears it.
            sim.c.log.clear();
            sim.c.set(&w, p.selected.0, item_l.clone());
            sim.run(up, vec![w.clone()]);
            assert_eq!(sim.global(lock_global), item_l);
            sim.c.set(&w, p.parent.0, V::Null);
            assert!(
                !net_op_allows(&mut sim, cell_l.clone()),
                "{name}: stays locked while window closed"
            );
            sim.run(paid, vec![w.clone(), V::B(true)]);
            assert_eq!(sim.global(lock_global), V::Null);
            assert!(
                net_op_allows(&mut sim, cell_l.clone()),
                "{name}: unlocked after closed paid(true)"
            );

            // paid(false) clears lock -> L allowed again.
            sim.c.log.clear();
            sim.c.set(&w, p.parent.0, btn);
            sim.c.set(&w, p.selected.0, item_l.clone());
            sim.run(up, vec![w.clone()]);
            assert_eq!(sim.global(lock_global), item_l);
            assert!(!net_op_allows(&mut sim, cell_l.clone()));
            sim.run(paid, vec![w.clone(), V::B(false)]);
            assert_eq!(sim.global(lock_global), V::Null);
            assert!(
                net_op_allows(&mut sim, cell_l.clone()),
                "{name}: unlocked after paid(false)"
            );

            // Game.dispose clears an in-flight upgrade_lock to null.
            sim.c.log.clear();
            sim.c.set(&w, p.selected.0, item_l.clone());
            sim.run(up, vec![w.clone()]);
            assert_eq!(sim.global(lock_global), item_l);
            assert!(!net_op_allows(&mut sim, cell_l.clone()));
            let mut d = vec![V::Null; dispose_fn.regs.len()];
            assert_eq!(sim.span(dispose_fn.findex, &mut d, 0, &[2]), 2);
            assert_eq!(sim.global(lock_global), V::Null);
            assert!(
                net_op_allows(&mut sim, cell_l.clone()),
                "{name}: unlocked after Game.dispose"
            );

            // Host upgrade() never sets upgrade_lock.
            sim.c.log.clear();
            sim.c.set(&game, p.is_auth, V::B(true));
            sim.c.set(&w, p.selected.0, item_l);
            sim.run(up, vec![w]);
            assert_eq!(sim.c.take("pay").len(), 1);
            assert_eq!(sim.global(lock_global), V::Null);
            assert!(net_op_allows(&mut sim, cell_l), "{name}: host never locks");
        }
    }
}
