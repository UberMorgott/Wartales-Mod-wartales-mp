// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Cache formatting only. Skipping updates would coalesce opposing gold
// deltas before the achievement counters see them and change food smoothing.
use super::*;
use crate::asm::{string_ref, Asm};
use hlbc::types::ObjField;

const BAR: &str = "ui.comp.gameUIComp.ResourcesBar";

// A null string means cold, including when all input values start at zero.
// Replay the setter on hits so a replacement label still gets its text.
fn cache(
    f: &mut Function,
    start: usize,
    setter: usize,
    prelude: Vec<Opcode>,
    text: RefField,
    keys: &[(RefField, Reg)],
) {
    let cached = new_reg(f, f.regs[12]);
    let mut a = Asm::new();
    for op in prelude {
        a.op(op);
    }
    a.op(Opcode::GetThis {
        dst: cached,
        field: text,
    });
    a.jmp(
        Opcode::JNull {
            reg: cached,
            offset: 0,
        },
        "miss",
    );
    let mut publish = Vec::new();
    for &(field, src) in keys {
        let old = new_reg(f, f.regs[src.0 as usize]);
        a.op(Opcode::GetThis { dst: old, field });
        a.jmp(
            Opcode::JNotEq {
                a: old,
                b: src,
                offset: 0,
            },
            "miss",
        );
        publish.push(Opcode::SetThis { field, src });
    }
    publish.push(Opcode::SetThis {
        field: text,
        src: Reg(12),
    });
    a.op(Opcode::Mov {
        dst: Reg(12),
        src: cached,
    });
    a.op(Opcode::JAlways {
        offset: (setter - start + publish.len()) as i32,
    });
    a.label("miss");
    insert_ops(f, setter, publish);
    insert_ops(f, start, a.finish());
}

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let bar = obj_type(code, BAR)?;
    if code
        .types
        .iter()
        .any(|t| matches!(t,hlbc::types::Type::Obj(o) if o.super_==Some(bar)))
    {
        bail!("ResourcesBar has a subclass");
    }
    let f = method(code, bar, "update")?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    let int = prim_type(code, "i32", |t| matches!(t, hlbc::types::Type::I32))?;
    let string = obj_type(code, "String")?;
    let (main, main_t) = class_global(code, "Main")?;
    let lang = typed(code, main_t, "LANG", string)?;
    let counter = obj_type(code, "ui.comp.Counter")?;
    let fmt = obj_type(code, "ui.comp.FmtText")?;
    let value = typed(code, counter, "value", int)?;
    let food = typed(code, bar, "food", counter)?;
    let daily = typed(code, bar, "dailyFood", int)?;
    let due = typed(code, bar, "goldDue", fmt)?;
    let mission = typed(code, bar, "goldMission", fmt)?;
    let label = method(code, counter, "set_label")?.findex;
    let set_text = method(code, fmt, "setText")?.findex;
    if o.len() != 404
        || f.regs.len() <= 31
        || (f.regs[7], f.regs[12], f.regs[15], f.regs[16], f.regs[31])
            != (int, string, counter, int, fmt)
        || !matches!(o[63],GetThis{dst:Reg(7),field} if field==daily)
        || o[65..93]
            .iter()
            .any(|op| coop_spectate::dst_of(op) == Some(Reg(7)))
        || !matches!(o[64],GetThis{dst:Reg(15),field} if field==food)
        || !matches!(o[74],GetThis{dst:Reg(24),field} if field==food)
        || !matches!(o[76],Field{dst:Reg(16),obj:Reg(24),field} if field==value)
        || !matches!(o[88],Field{dst:Reg(28),obj:Reg(21),field} if field_of_virtual(code,f.regs[21],"short_days_label")?.0==field)
        || !matches!(
            o[92],
            CallClosure {
                dst: Reg(12),
                fun: Reg(28),
                ..
            }
        )
        || !matches!(o[93],Call2{fun,arg0:Reg(15),arg1:Reg(12),..} if fun==label)
        || !matches!(o[111],GetThis{dst:Reg(31),field} if field==due)
        || !matches!(o[114],Field{dst:Reg(16),obj:Reg(6),field} if field_of_virtual(code,f.regs[6],"goldDue")?==(field,int))
        || !matches!(o[138], Call2 { dst: Reg(16), .. })
        || !matches!(o[139],GetThis{dst:Reg(31),field} if field==mission)
        || !matches!(
            o[142],
            Mov {
                dst: Reg(22),
                src: Reg(16)
            }
        )
        || ![119, 147]
            .into_iter()
            .all(|i| matches!(o[i],Call2{fun,arg0:Reg(31),arg1:Reg(12),..} if fun==set_text))
    {
        bail!("unexpected ResourcesBar.update layout");
    }
    for (i, amount) in [(82, Reg(16)), (115, Reg(16)), (143, Reg(22))] {
        if !matches!(o[i..i+4],[
            Ref { dst: Reg(13), src },
            Call2 { fun: itos, dst: Reg(26), arg0: input, arg1: Reg(13) },
            Call2 { fun: alloc, dst: Reg(27), arg0: Reg(26), arg1: length },
            Call2 { fun: concat, dst: Reg(12), arg0: Reg(12), arg1: Reg(27) },
        ] if src==amount && input==amount && length==amount
            && code.natives.iter().any(|n| n.findex==itos && s(code,n.name)=="itos")
            && s(code, code.functions[fun_index(code,alloc)?].name)=="__alloc__"
            && s(code, code.functions[fun_index(code,concat)?].name)=="__add__")
        {
            bail!("unexpected resource formatting at op {i}");
        }
    }
    for i in 0..o.len() {
        for target in jump_targets(f, i) {
            if (65..=93).contains(&target) && !((65..93).contains(&i) && target > 65 && target < 93)
                || (115..=119).contains(&target)
                || (142..=147).contains(&target)
            {
                bail!("unexpected jump in resource formatting");
            }
        }
    }
    let fields = [
        ("_lastFoodVal", int),
        ("_lastDailyFood", int),
        ("_lastLang", string),
        ("_lastGoldDue", int),
        ("_lastMissionGold", int),
        ("_daysLabel", string),
        ("_dueLabel", string),
        ("_missionLabel", string),
    ];
    let obj = obj(code, bar)?;
    if fields
        .iter()
        .any(|(n, _)| obj.fields.iter().any(|x| s(code, x.name) == *n))
    {
        bail!("ResourcesBar cache field collision");
    }
    let base = obj.fields.len();
    let [qty, rate, locale, owed, reward, days_txt, due_txt, mission_txt] =
        std::array::from_fn(|i| RefField(base + i));
    for (name, t) in fields {
        let name = string_ref(code, name);
        let hlbc::types::Type::Obj(obj) = &mut code.types[bar.0] else {
            unreachable!()
        };
        obj.own_fields.push(ObjField { name, t });
        obj.fields.push(ObjField { name, t });
    }
    let f = &mut code.functions[fi];
    cache(f, 142, 147, vec![], mission_txt, &[(reward, Reg(16))]);
    // itos writes the resulting length back through a reference to r16.
    let amount = new_reg(f, int);
    cache(
        f,
        115,
        119,
        vec![Mov {
            dst: amount,
            src: Reg(16),
        }],
        due_txt,
        &[(owed, amount)],
    );
    let actual = new_reg(f, int);
    let cls = new_reg(f, main_t);
    let language = new_reg(f, string);
    cache(
        f,
        65,
        93,
        vec![
            NullCheck { reg: Reg(15) },
            Field {
                dst: actual,
                obj: Reg(15),
                field: value,
            },
            GetGlobal {
                dst: cls,
                global: main,
            },
            Field {
                dst: language,
                obj: cls,
                field: lang,
            },
        ],
        days_txt,
        &[(qty, actual), (rate, Reg(7)), (locale, language)],
    );
    eprintln!("patched ResourcesBar.update: cache food and gold labels");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn labels_follow_amounts_and_language() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&bytes);
            let bar = obj_type(&code, BAR).unwrap();
            let id = method(&code, bar, "update").unwrap().findex;
            let fi = fun_index(&code, id).unwrap();
            let saved = std::mem::replace(&mut code.functions[fi].ops[147], Opcode::Nop);
            let before = write(&code);
            optional_perf(&mut code, "resource bar", patch);
            assert!(before == write(&code));
            code.functions[fi].ops[147] = saved;
            patch(&mut code).unwrap();
            let code = read(&write(&code));
            let f = &code.functions[fi];
            check_flow(f);
            let (main, cls) = class_global(&code, "Main").unwrap();
            let lang = field(&code, cls, "LANG").unwrap().0;
            let value = field(&code, f.regs[15], "value").unwrap().0;
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |_, _, _| unreachable!(),
                |_, _, _| unreachable!(),
            );
            let app = sim.c.obj(&[]);
            sim.c.globals.insert(main.0, app.clone());
            let mut r = vec![V::Null; f.regs.len()];
            r[0] = sim.c.obj(&[]);
            r[15] = sim.c.obj(&[]);
            for (name, prelude, keys) in [
                ("_daysLabel", 4, 3),
                ("_dueLabel", 1, 1),
                ("_missionLabel", 0, 1),
            ] {
                let text = field(&code, bar, name).unwrap().0;
                let get = f
                    .ops
                    .iter()
                    .position(|op| matches!(op,Opcode::GetThis{field,..} if *field==text))
                    .unwrap();
                let set = f
                    .ops
                    .iter()
                    .position(|op| matches!(op,Opcode::SetThis{field,..} if *field==text))
                    .unwrap();
                let miss = jump_targets(f, get + 1)[0];
                let hit = set + 1;
                assert!(matches!(f.ops[hit], Opcode::Call2 { arg1: Reg(12), .. }));
                check_types(&code, f, get - prelude..miss);
                check_types(&code, f, set - keys..hit);
                let mut last = V::Null;
                for (qty, daily, language, refresh) in [
                    (0, 0, "en", true),
                    (0, 0, "en", false),
                    (17, 0, "en", true),
                    (17, 0, "en", false),
                    (17, 3, "en", keys == 3),
                    (17, 3, "ko", keys == 3),
                    (17, 3, "ko", false),
                ] {
                    sim.c.set(&app, lang, V::S(language.into()));
                    sim.c.set(&r[15], value, V::I(qty));
                    r[7] = V::I(daily);
                    r[16] = V::I(qty);
                    r[12] = V::Null;
                    let stop = sim.span(id, &mut r, get - prelude, &[hit, miss]);
                    assert_eq!(stop == miss, refresh, "{name} {qty} {daily} {language}");
                    if refresh {
                        // Stand in for vanilla formatting, including the itos length out-parameter.
                        if name == "_dueLabel" {
                            r[16] = V::I(2);
                        }
                        last = V::S(format!("{name}-{qty}-{daily}-{language}"));
                        r[12] = last.clone();
                        sim.span(id, &mut r, set - keys, &[hit]);
                    }
                    assert_eq!(r[12], last);
                }
            }
        }
    }
}
