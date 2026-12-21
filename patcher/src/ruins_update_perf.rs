// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.

use super::*;
use hlbc::types::ValBool;

// Ruins inherits PlaceView.dispose. Keep both caches local to the view.
fn resets(code: &Bytecode, t: RefType) -> Result<[usize; 2]> {
    let find = |name| fun_index(code, method(code, t, name)?.findex);
    Ok([find("showRoom")?, find("onLeave")?])
}

pub(crate) fn light(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let t = obj_type(code, "world.Ruins")?;
    let reset = resets(code, t)?;
    let f = method(code, t, "update")?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    let counter = obj_type(code, "ui.comp.Counter")?;
    let value = field(code, counter, "value")?.0;
    let light = typed(code, t, "lightCounter", counter)?;
    let inventory = obj_type(code, "st.player.GlobalInventory")?;
    let current = method(code, inventory, "getCurrentLight")?.findex;
    if o.len() != 758
        || f.regs.len() != 70
        || !matches!(code.types[f.regs[1].0], hlbc::types::Type::F64)
        || !matches!(code.types[f.regs[14].0], hlbc::types::Type::Bool)
        || f.regs[63] != counter
        || f.regs[64] != inventory
        || !matches!(o[708],GetThis{dst:Reg(63),field} if field==light)
        || !matches!(o[709], NullCheck { reg: Reg(63) })
        || !matches!(o[714],Call1{dst:Reg(64),fun,..} if fname(code,fun)=="get_inventory")
        || !matches!(o[716], Null { dst: Reg(66) })
        || !matches!(o[717],Call2{dst:Reg(22),fun,arg0:Reg(64),arg1:Reg(66)} if fun==current)
        || !matches!(&o[718],CallMethod{args,..} if args[..]==[Reg(63),Reg(22)])
        || !matches!(o[719], GetThis { dst: Reg(5), .. })
        || !matches!(o[721],Field{obj:Reg(5),field,..} if field_name(code,f.regs[5],field)==Some("isAuth"))
        || !matches!(o[723],GetThis{dst:Reg(63),field} if field==light)
        || !matches!(o[725],Field{dst:Reg(22),obj:Reg(63),field} if field==value)
        || !matches!(o[726],Int{dst:Reg(23),ptr} if code.ints.get(ptr.0)==Some(&0))
        || !matches!(
            o[727],
            JNotEq {
                a: Reg(22),
                b: Reg(23),
                offset: 29
            }
        )
        || (0..o.len()).any(|i| jump_targets(f, i).iter().any(|j| (710..719).contains(j)))
    {
        bail!("unexpected Ruins light counter or flee check")
    }
    let (dt, bt) = (f.regs[1], f.regs[14]);
    let [acc, init] = append_fields(code, t, [("mpLightAcc", dt), ("mpLightInit", bt)])?;
    let period = float_const(code, 0.15);
    let zero = float_const(code, 0.0);
    let f = &mut code.functions[fi];
    let elapsed = new_reg(f, dt);
    let limit = new_reg(f, dt);
    let valid = new_reg(f, bt);
    // Always recheck an empty counter before allowing the host to flee.
    // The skip lands at the original op 719, before every authority check.
    insert_ops(
        f,
        710,
        vec![
            GetThis {
                dst: valid,
                field: init,
            },
            JFalse {
                cond: valid,
                offset: 9,
            },
            f.ops[725].clone(),
            f.ops[726].clone(),
            JEq {
                a: Reg(22),
                b: Reg(23),
                offset: 6,
            },
            GetThis {
                dst: elapsed,
                field: acc,
            },
            Add {
                dst: elapsed,
                a: elapsed,
                b: Reg(1),
            },
            Float {
                dst: limit,
                ptr: period,
            },
            JSGte {
                a: elapsed,
                b: limit,
                offset: 2,
            },
            SetThis {
                field: acc,
                src: elapsed,
            },
            JAlways { offset: 13 },
            Float {
                dst: elapsed,
                ptr: zero,
            },
            SetThis {
                field: acc,
                src: elapsed,
            },
            Bool {
                dst: valid,
                value: ValBool(true),
            },
            SetThis {
                field: init,
                src: valid,
            },
        ],
    );
    for i in reset {
        let f = &mut code.functions[i];
        let r = new_reg(f, bt);
        insert_ops(
            f,
            0,
            vec![
                Bool {
                    dst: r,
                    value: ValBool(false),
                },
                SetThis {
                    field: init,
                    src: r,
                },
            ],
        );
    }
    eprintln!("patched Ruins positive light counter cadence");
    Ok(())
}

pub(crate) fn collider(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let t = obj_type(code, "world.Ruins")?;
    let reset = resets(code, t)?;
    let f = method(code, t, "update")?;
    let fi = fun_index(code, f.findex)?;
    let mesh = obj_type(code, "h3d.scene.Mesh")?;
    let col = obj_type(code, "h3d.col.Collider")?;
    let get = method(code, obj_type(code, "h3d.scene.Object")?, "getCollider")?.findex;
    let o = &f.ops;
    if o.len() <= 20
        || f.regs.get(12..14) != Some(&[mesh, col][..])
        || !matches!(o[8],GetThis{field,..} if field_name(code,t,field)==Some("elementLightsConstraints"))
        || !matches!(
            o[15],
            JNull {
                reg: Reg(12),
                offset: 215
            }
        )
        || !matches!(o[16], NullCheck { reg: Reg(12) })
        || !matches!(o[17],Call1{dst:Reg(13),fun,arg0:Reg(12)} if fun==get)
        || !matches!(o[18], NullCheck { reg: Reg(13) })
        || !matches!(&o[20],CallMethod{args,..} if args.first()==Some(&Reg(13)))
        || (0..o.len()).any(|i| jump_targets(f, i).contains(&17))
    {
        bail!("unexpected Ruins light constraint")
    }
    let [key, result] = append_fields(code, t, [("mpLightMesh", mesh), ("mpLightCol", col)])?;
    let f = &mut code.functions[fi];
    let cached = new_reg(f, mesh);
    // ObjectCollider.rayIntersection still resolves the current inverse transform.
    insert_ops(
        f,
        18,
        vec![
            SetThis {
                field: key,
                src: Reg(12),
            },
            SetThis {
                field: result,
                src: Reg(13),
            },
        ],
    );
    insert_ops(
        f,
        17,
        vec![
            GetThis {
                dst: cached,
                field: key,
            },
            JNotEq {
                a: cached,
                b: Reg(12),
                offset: 2,
            },
            GetThis {
                dst: Reg(13),
                field: result,
            },
            JNotNull {
                reg: Reg(13),
                offset: 3,
            },
        ],
    );
    for i in reset {
        let f = &mut code.functions[i];
        let m = new_reg(f, mesh);
        let c = new_reg(f, col);
        insert_ops(
            f,
            0,
            vec![
                Null { dst: m },
                SetThis { field: key, src: m },
                Null { dst: c },
                SetThis {
                    field: result,
                    src: c,
                },
            ],
        );
    }
    eprintln!("patched Ruins light constraint collider cache");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn room_scoped_light_and_collider() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let t = obj_type(&code, "world.Ruins").unwrap();
            let fi = fun_index(&code, method(&code, t, "update").unwrap().findex).unwrap();
            for (at, pass) in [
                (717, light as fn(&mut Bytecode) -> Result<()>),
                (17, collider),
            ] {
                let saved = std::mem::replace(&mut code.functions[fi].ops[at], Opcode::Nop);
                let before = write(&code);
                optional_perf(&mut code, "ruins", pass);
                assert!(before == write(&code));
                code.functions[fi].ops[at] = saved;
                pass(&mut code).unwrap();
            }
            let code = read(&write(&code));
            let f = &code.functions[fi];
            check_flow(f);
            check_types(&code, f, 17..24);
            check_types(&code, f, 714..731);
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |c, fun, args| {
                    assert_eq!(fname(&code, fun), "getCollider");
                    c.log.push(("collider", args.to_vec()));
                    Some(c.obj(&[]))
                },
                |_, _, _| unreachable!(),
            );
            let (light, ct) = field(&code, t, "lightCounter").unwrap();
            let value = field(&code, ct, "value").unwrap().0;
            let game = field(&code, t, "game").unwrap().0;
            let auth = field(&code, f.regs[5], "isAuth").unwrap().0;
            let host = sim.c.obj(&[(auth, V::B(true))]);
            let ctr = sim.c.obj(&[(value, V::I(4))]);
            let mut regs = vec![V::Null; f.regs.len()];
            regs[0] = sim.c.obj(&[(light, ctr.clone()), (game, host)]);
            let a = sim.c.obj(&[]);
            let b = sim.c.obj(&[]);
            for (mesh, miss) in [(&a, true), (&a, false), (&b, true)] {
                regs[12] = mesh.clone();
                regs[13] = V::Null;
                sim.span(f.findex, &mut regs, 17, &[24]);
                assert_ne!(regs[13], V::Null);
                assert_eq!(sim.c.take("collider").len(), usize::from(miss));
            }
            // The six added collider ops shift the original 708 to 714.
            for (dt, stop) in [(0.01, 731), (0.1, 740), (0.05, 731), (0.01, 740)] {
                regs[1] = V::F(dt);
                assert_eq!(sim.span(f.findex, &mut regs, 714, &[731, 740]), stop);
                assert_eq!(sim.span(f.findex, &mut regs, 740, &[749, 778]), 778);
            }
            sim.c.set(&ctr, value, V::I(0));
            assert_eq!(sim.span(f.findex, &mut regs, 714, &[731, 740]), 731);
            assert_eq!(sim.span(f.findex, &mut regs, 740, &[749, 778]), 749);
            sim.c.set(&ctr, value, V::I(4));
            for i in resets(&code, t).unwrap() {
                let reset = &code.functions[i];
                let mut r = vec![V::Null; reset.regs.len()];
                r[0] = regs[0].clone();
                sim.span(reset.findex, &mut r, 0, &[6]);
                sim.span(f.findex, &mut regs, 17, &[24]);
                assert_eq!(sim.c.take("collider").len(), 1);
                assert_eq!(sim.span(f.findex, &mut regs, 714, &[731, 740]), 731);
            }
        }
    }
}
