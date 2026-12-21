// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Take the scratch object out of its slot until the last use. A nested draw
// then gets a different object. The vanilla constructors reset every scalar.
use super::*;

fn borrow(code: &mut Bytecode, fi: usize, at: usize, release: usize, r: Reg) {
    use Opcode::*;
    let t = code.functions[fi].regs[r.0 as usize];
    let global = add_global(code, t);
    let f = &mut code.functions[fi];
    let nil = new_reg(f, t);
    // Keep incoming branches targeting the release, including the loop exit.
    let next = std::mem::replace(&mut f.ops[release], SetGlobal { global, src: r });
    insert_ops(f, release + 1, vec![next]);
    insert_ops(
        f,
        at,
        vec![
            GetGlobal { dst: r, global },
            JNull { reg: r, offset: 3 },
            Null { dst: nil },
            SetGlobal { global, src: nil },
            JAlways { offset: 1 },
        ],
    );
}

pub(crate) fn sphere(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let f = method(code, obj_type(code, "gfx.Renderer")?, "drawShadows")?;
    let fi = fun_index(code, f.findex)?;
    let t = obj_type(code, "h3d.col.Sphere")?;
    let ctor = method(code, t, "__constructor__")?;
    let o = &f.ops;
    if o.len() != 171
        || f.regs.get(19) != Some(&t)
        || !matches!(o[62], New { dst: Reg(19) })
        || !matches!(&o[89],CallN{fun,args,..} if *fun==ctor.findex && args.first()==Some(&Reg(19)))
        || !matches!(o[91], Null { dst: Reg(19) })
        || !matches!(&o[133],CallMethod{args,..} if args.last()==Some(&Reg(19)))
        || !matches!(o[170], Ret { .. })
        || jump_targets(f, 97) != [170]
        || (0..o.len()).any(|i| jump_targets(f, i).contains(&62))
        || ctor.ops.len() != 21
        || !ctor.ops[16..20]
            .iter()
            .all(|op| matches!(op, SetThis { .. }))
    {
        bail!("unexpected shadow culling sphere lifetime")
    }
    borrow(code, fi, 62, 170, Reg(19));
    eprintln!("patched Renderer shadow sphere reuse");
    Ok(())
}

pub(crate) fn bounds(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let t = obj_type(code, "h3d.col.Bounds")?;
    let ctor = method(code, t, "__constructor__")?;
    let load = method(code, t, "load")?.findex;
    let intersect = method(code, t, "intersection")?.findex;
    let f = method(
        code,
        obj_type(code, "h3d.pass.DirShadowMap")?,
        "calcShadowBounds",
    )?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    if o.len() != 1935
        || f.regs.get(14) != Some(&t)
        || !matches!(o[73], New { dst: Reg(14) })
        || !matches!(o[74],Call1{fun,arg0:Reg(14),..} if fun==ctor.findex)
        || ctor.ops.len() != 13
        || ctor
            .ops
            .iter()
            .filter(|op| matches!(op, SetThis { .. }))
            .count()
            != 6
        || !matches!(o[1440],Call3{fun,arg2:Reg(14),..} if fun==intersect)
        || !matches!(o[1904],Call2{fun,arg1:Reg(14),..} if fun==load)
        || !matches!(o[1917], GetThis { .. })
        || jump_targets(f, 72) != [1931]
        || (0..o.len()).any(|i| jump_targets(f, i).contains(&73))
    {
        bail!("unexpected shadow bounds lifetime")
    }
    // The separate Bounds at op 29 escapes into a closure and stays private.
    borrow(code, fi, 73, 1917, Reg(14));
    eprintln!("patched DirShadowMap scratch bounds");
    Ok(())
}

pub(crate) fn shrink(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let t = obj_type(code, "h3d.pass.DirShadowMap")?;
    let flag = field(code, t, "autoShrink")?.0;
    let f = method(code, t, "calcShadowBounds")?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    if o.len() != 1935
        || !matches!(o[22],GetThis{dst:Reg(11),field} if field==flag)
        || !matches!(
            o[23],
            JFalse {
                cond: Reg(11),
                offset: 30
            }
        )
        || ![11, 21]
            .iter()
            .all(|&i| matches!(o[i],Call2{fun,..} if fname(code,fun)=="allocF64"))
        || !(0..8).all(|k| {
            let i = 114 + 167 * k;
            matches!(o[i],Field{obj:Reg(0),field,..} if field==flag)
                && matches!(
                    o[i + 1],
                    JFalse {
                        cond: Reg(11),
                        offset: 99
                    }
                )
        })
        || !matches!(o[1435],GetThis{field,..} if field==flag)
        || jump_targets(f, 1436) != [1903]
        || (0..o.len()).any(|i| jump_targets(f, i).iter().any(|j| (2..24).contains(j)))
    {
        bail!("unexpected autoShrink branches")
    }
    // All eight corner reads and the final depth adjustment already check it.
    let f = &mut code.functions[fi];
    f.ops[2..24].rotate_right(2);
    f.ops[3] = JFalse {
        cond: Reg(11),
        offset: 50,
    };
    if let Some(dbg) = &mut f.debug_info {
        dbg[2..24].rotate_right(2)
    }
    if let Some(assigns) = &mut f.assigns {
        for (_, pos, _) in assigns {
            if (3..=22).contains(pos) {
                *pos += 2;
            }
        }
    }
    eprintln!("patched autoShrink scratch allocation guard");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};
    #[test]
    fn shadow_scratch_is_exclusive_and_reused() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            shrink(&mut code).unwrap();
            bounds(&mut code).unwrap();
            sphere(&mut code).unwrap();
            let code = read(&write(&code));
            let dir = obj_type(&code, "h3d.pass.DirShadowMap").unwrap();
            let calc = method(&code, dir, "calcShadowBounds").unwrap();
            let draw = method(
                &code,
                obj_type(&code, "gfx.Renderer").unwrap(),
                "drawShadows",
            )
            .unwrap();
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |_, _, _| unreachable!(),
                |_, _, _| unreachable!(),
            );
            for enabled in [false, true] {
                let mut regs = vec![V::Null; calc.regs.len()];
                regs[0] = sim
                    .c
                    .obj(&[(field(&code, dir, "autoShrink").unwrap().0, V::B(enabled))]);
                assert_eq!(
                    sim.span(calc.findex, &mut regs, 2, &[4, 54]),
                    if enabled { 4 } else { 54 }
                );
            }
            for (f, at, ret, dst) in [(calc, 73, 1922, 14), (draw, 62, 175, 19)] {
                check_flow(f);
                check_types(&code, f, at..at + 6);
                check_types(&code, f, ret..ret + 1);
                let mut regs = vec![V::Null; f.regs.len()];
                sim.span(f.findex, &mut regs, at, &[at + 6]);
                let first = regs[dst].clone();
                assert_ne!(first, V::Null);
                sim.span(f.findex, &mut regs, ret, &[ret + 1]);
                regs[dst] = V::Null;
                sim.span(f.findex, &mut regs, at, &[at + 6]);
                assert_eq!(regs[dst], first);
                sim.span(f.findex, &mut regs, at, &[at + 6]);
                assert_ne!(regs[dst], first);
            }
        }
    }
}
