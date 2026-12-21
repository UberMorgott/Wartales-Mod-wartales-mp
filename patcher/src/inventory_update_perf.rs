// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.

use super::*;
use hlbc::types::ValBool;

const GI: &str = "ui.comp.gameUIComp.GameInventory";

// Anchor on the unchanged tail so weight works with or without the chest pass.
fn update(code: &Bytecode) -> Result<(usize, usize, [usize; 2])> {
    use Opcode::*;
    let t = obj_type(code, GI)?;
    let f = method(code, t, "update")?;
    let v = f
        .ops
        .len()
        .checked_sub(263)
        .context("short inventory update")?;
    let rebuild = method(code, t, "rebuildInventory")?;
    let show = method(code, t, "showInventory")?;
    let invalidate = [
        fun_index(code, rebuild.findex)?,
        fun_index(code, show.findex)?,
    ];
    if invalidate.iter().any(|&i| code.functions[i].ops.is_empty())
        || f.regs.len() < 60
        || !matches!(code.types[f.regs[1].0], hlbc::types::Type::F64)
        || !matches!(code.types[f.regs[4].0], hlbc::types::Type::Bool)
        || !matches!(f.ops[v],GetThis{dst:Reg(18),field} if field==typed(code,t,"inventory",f.regs[18])?)
        || !matches!(f.ops[v + 1], NullCheck { reg: Reg(18) })
        || !matches!(f.ops[v+2],Field{dst:Reg(4),obj:Reg(18),field} if field==typed(code,f.regs[18],"visible",f.regs[4])?)
        || !matches!(
            f.ops[v + 3],
            JFalse {
                cond: Reg(4),
                offset: 240
            }
        )
    {
        bail!("unexpected inventory visibility guard")
    }
    Ok((fun_index(code, f.findex)?, v, invalidate))
}

fn reset_on_open(code: &mut Bytecode, invalidate: [usize; 2], opened: RefField, bt: RefType) {
    use Opcode::*;
    for i in invalidate {
        let f = &mut code.functions[i];
        let flag = new_reg(f, bt);
        insert_ops(
            f,
            0,
            vec![
                Bool {
                    dst: flag,
                    value: ValBool(false),
                },
                SetThis {
                    field: opened,
                    src: flag,
                },
            ],
        );
    }
}

// Stamp the previous visibility independently of the optional weight pass.
pub(crate) fn chest(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let (fi, v, invalidate) = update(code)?;
    let f = &code.functions[fi];
    let o = &f.ops;
    let (t, dt, bt) = (f.regs[0], f.regs[1], f.regs[4]);
    if v != 63
        || !matches!(o[3],Call1{fun,dst:Reg(4),..} if fname(code,fun)=="get_isMulti")
        || !matches!(
            o[4],
            JFalse {
                cond: Reg(4),
                offset: 50
            }
        )
        || !matches!(o[11], Call1 { arg0: Reg(7), .. })
        || !matches!(o[14],Call3{arg0:Reg(7),fun,..} if fname(code,fun)=="getTool")
        || !matches!(o[16],Call1{arg0:Reg(0),fun,..} if fname(code,fun)=="tryInitChestInventory")
        || !matches!(o[54], JAlways { offset: 8 })
        || (0..o.len()).any(|i| jump_targets(f, i).contains(&5))
    {
        bail!("expected camp_chest before inventory cadence")
    }
    let inventory = field(code, t, "inventory")?.0;
    let visible = field(code, f.regs[18], "visible")?.0;
    let [elapsed, init, opened] = append_fields(
        code,
        t,
        [("mpChestAcc", dt), ("mpChestInit", bt), ("mpChestOpen", bt)],
    )?;
    let zero = float_const(code, 0.0);
    let slow = float_const(code, 0.25);
    let fast = float_const(code, 0.1);
    let f = &mut code.functions[fi];
    let panel = new_reg(f, f.regs[18]);
    let open = new_reg(f, bt);
    let was = new_reg(f, bt);
    let acc = new_reg(f, dt);
    let limit = new_reg(f, dt);
    let guard = vec![
        GetThis {
            dst: panel,
            field: inventory,
        },
        NullCheck { reg: panel },
        Field {
            dst: open,
            obj: panel,
            field: visible,
        },
        GetThis {
            dst: was,
            field: opened,
        },
        SetThis {
            field: opened,
            src: open,
        },
        Float {
            dst: limit,
            ptr: slow,
        },
        JFalse {
            cond: open,
            offset: 2,
        },
        JFalse {
            cond: was,
            offset: 7,
        },
        Float {
            dst: limit,
            ptr: fast,
        },
        GetThis {
            dst: was,
            field: init,
        },
        JFalse {
            cond: was,
            offset: 4,
        },
        GetThis {
            dst: acc,
            field: elapsed,
        },
        Add {
            dst: acc,
            a: acc,
            b: Reg(1),
        },
        SetThis {
            field: elapsed,
            src: acc,
        },
        // Skip the co-op block and the solo hide branch.
        JSLt {
            a: acc,
            b: limit,
            offset: 4 + (v - 5) as i32,
        },
        Float {
            dst: acc,
            ptr: zero,
        },
        SetThis {
            field: elapsed,
            src: acc,
        },
        Bool {
            dst: was,
            value: ValBool(true),
        },
        SetThis {
            field: init,
            src: was,
        },
    ];
    insert_ops(f, 5, guard);
    // Re-entering co-op must refresh the button hidden by solo mode.
    insert_ops(
        f,
        4,
        vec![
            JTrue {
                cond: Reg(4),
                offset: 1,
            },
            SetThis {
                field: init,
                src: Reg(4),
            },
        ],
    );
    reset_on_open(code, invalidate, opened, bt);
    eprintln!("patched GameInventory chest polling after camp_chest");
    Ok(())
}

pub(crate) fn weight(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let (fi, v, invalidate) = update(code)?;
    let f = &code.functions[fi];
    let (t, dt, bt, pick) = (f.regs[0], f.regs[1], f.regs[4], f.regs[30]);
    let start = v + 4;
    let o = &f.ops[start..];
    let ui = obj_type(code, "ui.GameUI")?;
    let getter = method(code, ui, "getPickItem")?;
    if !matches!(code.types[pick.0], hlbc::types::Type::Virtual { .. })
        || sig(code, getter.findex)? != (vec![ui], pick)
        || !matches!(o[9],Call2{fun,..} if fname(code,fun)=="getInventoryWeight")
        || !matches!(o[24],Call2{fun,..} if fname(code,fun)=="setText")
        || !matches!(o[38],Call3{fun,..} if fname(code,fun)=="toggleClass")
        || !matches!(o[39],GetThis{dst:Reg(16),field} if field==typed(code,t,"inventoryDrop",f.regs[16])?)
        || !matches!(o[41..47],[GetThis{dst:Reg(5),field:g},NullCheck{reg:Reg(5)},Field{dst:Reg(31),obj:Reg(5),field:u},NullCheck{reg:Reg(31)},Call1{dst:Reg(30),arg0:Reg(31),fun},JNull{reg:Reg(30),..}] if g==typed(code,t,"game",f.regs[5])? && u==typed(code,f.regs[5],"ui",ui)? && f.regs[31]==ui && fun==getter.findex)
        || o[..41]
            .iter()
            .any(|op| coop_spectate::dst_of(op) == Some(Reg(30)))
        || (0..f.ops.len()).any(|i| {
            jump_targets(f, i)
                .iter()
                .any(|&j| (start - 1..=start).contains(&j) || (start + 41..start + 46).contains(&j))
        })
    {
        bail!("unexpected inventory weight block")
    }
    // Move the original pure getPickItem lookup. The drop controls still run every frame.
    let game_field = field(code, t, "game")?.0;
    let ui_field = field(code, f.regs[5], "ui")?.0;
    let get_pick = getter.findex;
    let [elapsed, opened, last] = append_fields(
        code,
        t,
        [("mpWeightAcc", dt), ("mpWasOpen", bt), ("mpLastPick", pick)],
    )?;
    let zero = float_const(code, 0.0);
    let fast = float_const(code, 0.1);
    let f = &mut code.functions[fi];
    let was = new_reg(f, bt);
    let acc = new_reg(f, dt);
    let limit = new_reg(f, dt);
    let old = new_reg(f, pick);
    let game = new_reg(f, f.regs[5]);
    let view = new_reg(f, ui);
    let guard = vec![
        GetThis {
            dst: game,
            field: game_field,
        },
        NullCheck { reg: game },
        Field {
            dst: view,
            obj: game,
            field: ui_field,
        },
        NullCheck { reg: view },
        Call1 {
            dst: Reg(30),
            arg0: view,
            fun: get_pick,
        },
        GetThis {
            dst: was,
            field: opened,
        },
        JFalse {
            cond: was,
            offset: 7,
        },
        GetThis {
            dst: old,
            field: last,
        },
        JNotEq {
            a: old,
            b: Reg(30),
            offset: 5,
        },
        GetThis {
            dst: acc,
            field: elapsed,
        },
        Add {
            dst: acc,
            a: acc,
            b: Reg(1),
        },
        SetThis {
            field: elapsed,
            src: acc,
        },
        Float {
            dst: limit,
            ptr: fast,
        },
        JSLt {
            a: acc,
            b: limit,
            offset: 5 + 39,
        },
        Float {
            dst: acc,
            ptr: zero,
        },
        SetThis {
            field: elapsed,
            src: acc,
        },
        Bool {
            dst: was,
            value: ValBool(true),
        },
        SetThis {
            field: opened,
            src: was,
        },
        SetThis {
            field: last,
            src: Reg(30),
        },
    ];
    f.ops[start + 41..start + 46].fill(Nop);
    insert_ops(f, start, guard);
    insert_ops(
        f,
        start - 1,
        vec![
            JTrue {
                cond: Reg(4),
                offset: 3,
            },
            SetThis {
                field: opened,
                src: Reg(4),
            },
            Null { dst: old },
            SetThis {
                field: last,
                src: old,
            },
        ],
    );
    reset_on_open(code, invalidate, opened, bt);
    eprintln!("patched GameInventory weight refresh on open, rebuild and pick changes");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn chest_and_weight_cadence() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let (fi, _, _) = update(&code).unwrap();
            let t = code.functions[fi].regs[0];
            let before = write(&code);
            optional_perf(&mut code, "chest before camp_chest", chest);
            assert!(before == write(&code));
            dialog_inventory::patch_dialog_inventory(&mut code);
            camp_chest::patch_camp_chest(&mut code);
            chest(&mut code).unwrap();
            let (_, v, _) = update(&code).unwrap();
            let saved = std::mem::replace(&mut code.functions[fi].ops[v + 13], Opcode::Nop);
            let before = write(&code);
            optional_perf(&mut code, "weight", weight);
            assert!(before == write(&code));
            code.functions[fi].ops[v + 13] = saved;
            weight(&mut code).unwrap();
            let c = read(&write(&code));
            let f = &c.functions[fi];
            check_flow(f);
            check_types(&c, f, 4..26);
            check_types(&c, f, v..v + 27);
            assert!(matches!(f.ops[32], Opcode::Call1 { arg0: Reg(7), .. }));
            assert!(matches!(f.ops[35],Opcode::Call3{fun,..} if fname(&c,fun)=="getTool"));
            assert!(
                matches!(f.ops[37],Opcode::Call1{fun,..} if fname(&c,fun)=="tryInitChestInventory")
            );
            let mut sim = Sim::new(
                &c,
                c.functions.len(),
                |ctx, fun, _| {
                    assert_eq!(fname(&c, fun), "getPickItem");
                    Some(ctx.map("ui", "pick"))
                },
                |_, _, _| unreachable!(),
            );
            let id = |ty, n| field(&c, ty, n).unwrap().0;
            let inv = sim.c.obj(&[]);
            let ui = sim.c.obj(&[]);
            let game = sim.c.obj(&[(id(f.regs[5], "ui"), ui)]);
            let panel = sim
                .c
                .obj(&[(id(t, "inventory"), inv.clone()), (id(t, "game"), game)]);
            let mut r = vec![V::Null; f.regs.len()];
            r[0] = panel.clone();
            let visible = id(f.regs[18], "visible");
            let start = v + 27;
            let drop = start + 39;
            let hidden = f.ops.len() - 19;
            let item = sim.c.obj(&[]);
            let mut frame = |sim: &mut Sim,
                             open: bool,
                             dt: f64,
                             picked: bool,
                             chest_due: bool,
                             weight_due: bool| {
                sim.c.set(&inv, visible, V::B(open));
                sim.c
                    .put("ui", "pick", if picked { item.clone() } else { V::Null });
                r[1] = V::F(dt);
                r[4] = V::B(true);
                r[18] = inv.clone();
                r[5] = panel.clone();
                r[31] = panel.clone();
                assert_eq!(
                    sim.span(f.findex, &mut r, 4, &[26, v]),
                    if chest_due { 26 } else { v }
                );
                assert_eq!(r[4], V::B(true));
                assert_eq!(r[18], inv);
                let want = if !open {
                    hidden
                } else if weight_due {
                    start
                } else {
                    drop
                };
                assert_eq!(sim.span(f.findex, &mut r, v, &[start, drop, hidden]), want);
                assert_eq!(r[5], panel);
                assert_eq!(r[31], panel);
                if open {
                    assert_eq!(r[30], sim.c.map("ui", "pick"));
                }
            };
            frame(&mut sim, false, 0.01, false, true, false);
            frame(&mut sim, false, 0.24, false, false, false);
            frame(&mut sim, false, 0.01, false, true, false);
            frame(&mut sim, true, 0.01, false, true, true);
            frame(&mut sim, true, 0.05, false, false, false);
            frame(&mut sim, true, 0.05, false, true, true);
            frame(&mut sim, true, 0.01, true, false, true);
            frame(&mut sim, true, 0.01, true, false, false);
            frame(&mut sim, true, 0.01, false, false, true);
            for name in ["rebuildInventory", "showInventory"] {
                let reset = method(&c, t, name).unwrap();
                check_flow(reset);
                check_types(&c, reset, 0..4);
                let mut regs = vec![V::Null; reset.regs.len()];
                regs[0] = panel.clone();
                sim.span(reset.findex, &mut regs, 0, &[4]);
                frame(&mut sim, true, 0.01, false, true, true);
            }
            frame(&mut sim, true, 0.01, true, false, true);
            frame(&mut sim, false, 0.01, false, false, false);
            assert_eq!(sim.c.get(&panel, id(t, "mpLastPick")), V::Null);
            frame(&mut sim, true, 0.01, false, true, true);
        }
    }
}
