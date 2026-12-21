// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.

use super::*;
use hlbc::types::ValBool;

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let t = obj_type(code, "battle.ui.win.SkillBar")?;
    let f = method(code, t, "update")?;
    let fi = fun_index(code, f.findex)?;
    let keys = method(code, t, "updateKeys")?;
    let slots = method(code, t, "getSkillSlots")?;
    let (defaults, arr) = field(code, t, "defaultSkillSlots")?;
    let regular = typed(code, t, "skillSlots", arr)?;
    let (dirty, bt) = field(code, t, "dirtySkills")?;
    let slot = obj_type(code, "ui.comp.SkillSlot")?;
    let (icon, it) = field(code, slot, "skillIcon")?;
    let (length, int) = field(code, arr, "length")?;
    let o = &f.ops;
    if o.len() != 306
        || f.regs.len() <= 32
        || f.regs[13] != slot
        || f.regs[8] != arr
        || f.regs[5] != bt
        || f.regs[6] != int
        || f.regs[9] != int
        || !matches!(code.types[bt.0], hlbc::types::Type::Bool)
        || !matches!(o[4],GetThis{field,dst:Reg(5)} if field==dirty)
        || !matches!(
            o[5],
            JFalse {
                cond: Reg(5),
                offset: 53
            }
        )
        || !matches!(o[57],Bool{dst:Reg(5),value} if !value.0)
        || !matches!(o[58],SetThis{field,src:Reg(5)} if field==dirty)
        || !matches!(o[63],Int{dst:Reg(6),ptr} if code.ints.get(ptr.0)==Some(&0))
        || !matches!(
            o[33..36],
            [
                Field {
                    obj: Reg(8),
                    dst: Reg(14),
                    ..
                },
                GetArray {
                    array: Reg(14),
                    dst: Reg(4),
                    ..
                },
                UnsafeCast {
                    src: Reg(4),
                    dst: Reg(13)
                }
            ]
        )
        || !matches!(o[131],Field{dst:Reg(31),obj:Reg(32),field} if field_name(code,f.regs[32],field)==Some("dragElement"))
        || !matches!(
            o[132],
            JNotNull {
                reg: Reg(31),
                offset: 1
            }
        )
        || !matches!(o[133],Call1{arg0:Reg(0),dst:Reg(2),fun} if fun==keys.findex)
        || (0..o.len()).any(|i| {
            jump_targets(f, i)
                .iter()
                .any(|j| matches!(j, 132 | 133 | 58))
        })
        || keys.ops.len() != 65
        || slots.ops.len() != 13
        || !matches!(keys.ops[2],Call1{fun,..} if fun==slots.findex)
        || !matches!(slots.ops[0],GetThis{field,..} if field==defaults)
        || !matches!(slots.ops[10],GetThis{field,..} if field==regular)
        || !matches!(keys.ops[46],Field{field,..} if field==icon)
        || !matches!(keys.ops[61],Call2{fun,..} if fname(code,fun)=="set_key")
    {
        bail!("unexpected skill key update")
    }
    let [valid, ld, ls, li] = append_fields(
        code,
        t,
        [
            ("mpKeysValid", bt),
            ("mpLastDefSlots", arr),
            ("mpLastSlots", arr),
            ("mpLastSlot0Icon", it),
        ],
    )?;
    let f = &mut code.functions[fi];
    let other = new_reg(f, arr);
    let prev = new_reg(f, arr);
    let now = new_reg(f, it);
    let old = new_reg(f, it);
    let mut a = asm::Asm::new();
    a.jmp(
        JNotNull {
            reg: Reg(31),
            offset: 0,
        },
        "drag",
    );
    // Empty or incomplete layouts must keep vanilla's search for the first key.
    a.op(GetThis {
        dst: Reg(8),
        field: defaults,
    });
    a.jmp(
        JNull {
            reg: Reg(8),
            offset: 0,
        },
        "slow",
    );
    a.op(f.ops[63].clone());
    a.op(Field {
        dst: Reg(9),
        obj: Reg(8),
        field: length,
    });
    a.jmp(
        JSGte {
            a: Reg(6),
            b: Reg(9),
            offset: 0,
        },
        "slow",
    );
    a.op(f.ops[33].clone());
    a.op(GetArray {
        dst: Reg(4),
        array: Reg(14),
        index: Reg(6),
    });
    a.op(f.ops[35].clone());
    a.jmp(
        JNull {
            reg: Reg(13),
            offset: 0,
        },
        "slow",
    );
    a.op(Field {
        dst: now,
        obj: Reg(13),
        field: icon,
    });
    a.op(GetThis {
        dst: other,
        field: regular,
    });
    a.op(GetThis {
        dst: Reg(5),
        field: valid,
    });
    a.jmp(
        JFalse {
            cond: Reg(5),
            offset: 0,
        },
        "refresh",
    );
    for (field, value, tmp) in [(ld, Reg(8), prev), (ls, other, prev), (li, now, old)] {
        a.op(GetThis { dst: tmp, field });
        a.jmp(
            JNotEq {
                a: value,
                b: tmp,
                offset: 0,
            },
            "refresh",
        );
    }
    a.jmp(JAlways { offset: 0 }, "done");
    a.label("refresh");
    a.op(f.ops[133].clone());
    for (field, src) in [(ld, Reg(8)), (ls, other), (li, now)] {
        a.op(SetThis { field, src });
    }
    a.op(Bool {
        dst: Reg(5),
        value: ValBool(true),
    });
    a.op(SetThis {
        field: valid,
        src: Reg(5),
    });
    a.jmp(JAlways { offset: 0 }, "done");
    a.label("slow");
    a.op(f.ops[133].clone());
    a.label("drag");
    a.op(f.ops[57].clone());
    a.op(SetThis {
        field: valid,
        src: Reg(5),
    });
    a.label("done");
    let mut ops = a.finish();
    insert_ops(f, 134, ops.split_off(2));
    f.ops[132..134].clone_from_slice(&ops);
    insert_ops(
        f,
        58,
        vec![SetThis {
            field: valid,
            src: Reg(5),
        }],
    );
    eprintln!("patched SkillBar key invalidation");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        asm::testutil::*,
        testsim::{Sim, V},
    };
    #[test]
    fn refreshes_after_drag_dirty_and_slot_changes() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(img) = std::fs::read(path) else {
                continue;
            };
            let mut c = read(&img);
            let bar = obj_type(&c, "battle.ui.win.SkillBar").unwrap();
            let fi = fun_index(&c, method(&c, bar, "update").unwrap().findex).unwrap();
            let old = std::mem::replace(&mut c.functions[fi].ops[133], Opcode::Nop);
            let before = write(&c);
            optional_perf(&mut c, "keys", patch);
            assert!(write(&c) == before);
            c.functions[fi].ops[133] = old;
            patch(&mut c).unwrap();
            let c = read(&write(&c));
            let f = &c.functions[fi];
            let end = f.ops.len() - 172;
            check_flow(f);
            check_types(&c, f, 133..end);
            let mut sim = Sim::new(
                &c,
                c.functions.len(),
                |s, fun, _| {
                    assert_eq!(fname(&c, fun), "updateKeys");
                    s.log.push(("update", vec![]));
                    Some(V::Null)
                },
                |_, _, _| unreachable!(),
            );
            let fld = |t, n| field(&c, t, n).unwrap().0;
            let a = f.regs[8];
            let slot = sim.c.obj(&[]);
            let defs = sim
                .c
                .arr(fld(a, "length"), fld(a, "array"), vec![slot.clone()]);
            let owner = sim.c.obj(&[
                (fld(bar, "mpKeysValid"), V::B(false)),
                (fld(bar, "defaultSkillSlots"), defs),
            ]);
            let mut r = vec![V::Null; f.regs.len()];
            r[0] = owner.clone();
            for step in 0..9 {
                let item = sim.c.obj(&[]);
                r[31] = V::Null;
                match step {
                    2 => sim.c.set(&owner, fld(bar, "skillSlots"), item),
                    3 => sim.c.set(&slot, fld(f.regs[13], "skillIcon"), item),
                    4 => r[31] = item,
                    6 => {
                        sim.span(f.findex, &mut r, 57, &[60]);
                    }
                    7 => {
                        let defs = sim
                            .c
                            .arr(fld(a, "length"), fld(a, "array"), vec![slot.clone()]);
                        sim.c.set(&owner, fld(bar, "defaultSkillSlots"), defs)
                    }
                    _ => (),
                }
                sim.span(f.findex, &mut r, 133, &[end]);
                assert_eq!(
                    sim.c.take("update").len(),
                    usize::from(!matches!(step, 1 | 4 | 8)),
                    "step {step}"
                );
            }
        }
    }
}
