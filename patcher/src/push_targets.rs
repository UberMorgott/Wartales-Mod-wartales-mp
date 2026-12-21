// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// initShaders selects a shader, flushing the pending engine target. Bind the
// final MRT before that call, keeping pushTarget's entire context-state tail.

use super::*;

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let ctx = obj_type(code, "h2d.RenderContext")?;
    let engine = obj_type(code, "h3d.Engine")?;
    let single = method(code, ctx, "pushTarget")?;
    let multi = method(code, ctx, "pushTargets")?;
    let fi = fun_index(code, multi.findex)?;
    let bind = method(code, engine, "pushTargets")?.findex;
    let push = method(code, engine, "pushTarget")?.findex;
    let pop = method(code, engine, "popTarget")?.findex;
    let init = method(code, ctx, "initShaders")?.findex;
    let (s, m) = (&single.ops, &multi.ops);
    if m.len() != 25
        || s.len() != 208
        || multi.regs.len() != 14
        || single.regs.len() != 30
        || !matches!(m[0], NullCheck { reg: Reg(1) })
        || !matches!(
            m[7],
            GetArray {
                dst: Reg(6),
                array: Reg(7),
                ..
            }
        )
        || !matches!(
            m[8],
            UnsafeCast {
                dst: Reg(5),
                src: Reg(6)
            }
        )
        || !matches!(m[13], CallN { fun, ref args, .. } if fun == single.findex && args == &[Reg(0),Reg(5),Reg(8),Reg(9),Reg(10),Reg(11)])
        || !matches!(m[16], JSGte { offset: 7, .. })
        || !matches!(m[19], Call1 { fun, .. } if fun == pop)
        || !matches!(m[23], Call3 {fun,arg1:Reg(1),arg2:Reg(13),..} if fun == bind)
        || !matches!(m[24], Ret { ret: Reg(2) })
        || !matches!(s[16], GetThis { dst: Reg(11), .. })
        || !matches!(s[17], NullCheck { reg: Reg(11) })
        || !matches!(s[20], Null { dst: Reg(13) })
        || !matches!(s[21], CallN {fun,ref args,..} if fun == push && args == &[Reg(11),Reg(1),Reg(2),Reg(3),Reg(13)])
        || !matches!(s[23], Call2 { fun,arg0:Reg(0),.. } if fun == init)
        || !matches!(s[193], SetThis { src: Reg(1), .. })
        || !matches!(s[207], Ret { ret: Reg(10) })
        || single.regs[1] != multi.regs[5]
        || single.regs[10] != multi.regs[2]
        || single.regs[11] != engine
        || single.regs[13] != multi.regs[13]
        || single.regs[19] != multi.regs[6]
        || single.regs[2..6] != multi.regs[8..12]
        || (22..s.len()).any(|i| jump_targets(single, i).iter().any(|&j| j < 22))
    {
        bail!("unexpected RenderContext target setup");
    }
    for (i, value, reg) in [(1, 0, 6), (5, 0, 7), (9, -1, 8), (13, -1, 9)] {
        if !matches!(s[i], Int {dst,ptr} if dst == Reg(reg) && code.ints.get(ptr.0) == Some(&value))
        {
            bail!("unexpected pushTarget default");
        }
    }
    let Int { ptr: one, .. } = m[15] else {
        bail!("missing single target threshold")
    };
    if code.ints.get(one.0) != Some(&1) {
        bail!("unexpected single target threshold");
    }

    // Keep the array in r1. Only the first texture needs a new register
    // when inlining the scalar method, and its internal jumps stay relative.
    let mut f = multi.clone();
    f.regs = single.regs.clone();
    f.regs[1] = multi.regs[1];
    let first = new_reg(&mut f, single.regs[1]);
    let raw = new_reg(&mut f, multi.regs[7]);
    let length = field(code, f.regs[1], "length")?.0;
    let array = field(code, f.regs[1], "array")?.0;
    if !matches!(m[2], Field {obj:Reg(1),field,..} if field == length)
        || !matches!(m[6], Field {obj:Reg(1),dst:Reg(7),field} if field == array)
    {
        bail!("unexpected target array layout");
    }
    f.ops = vec![
        NullCheck { reg: Reg(1) },
        s[1].clone(),
        Field {
            dst: Reg(7),
            obj: Reg(1),
            field: length,
        },
        JULt {
            a: Reg(6),
            b: Reg(7),
            offset: 2,
        },
        Null { dst: first },
        JAlways { offset: 3 },
        Field {
            dst: raw,
            obj: Reg(1),
            field: array,
        },
        GetArray {
            dst: Reg(19),
            array: raw,
            index: Reg(6),
        },
        UnsafeCast {
            dst: first,
            src: Reg(19),
        },
        Int {
            dst: Reg(6),
            ptr: one,
        },
        JSLt {
            a: Reg(6),
            b: Reg(7),
            offset: 6,
        },
        Null { dst: Reg(2) },
        Null { dst: Reg(3) },
        Null { dst: Reg(4) },
        Null { dst: Reg(5) },
        CallN {
            dst: Reg(10),
            fun: single.findex,
            args: vec![Reg(0), first, Reg(2), Reg(3), Reg(4), Reg(5)],
        },
        Ret { ret: Reg(10) },
    ];
    for i in [1, 5, 9, 13, 16, 17, 20] {
        f.ops.push(s[i].clone());
    }
    f.ops.push(Call3 {
        dst: Reg(10),
        fun: bind,
        arg0: Reg(11),
        arg1: Reg(1),
        arg2: Reg(13),
    });
    for mut op in s[22..].iter().cloned() {
        match &mut op {
            JNotNull { reg, .. }
            | NullCheck { reg }
            | Field { obj: reg, .. }
            | SetThis { src: reg, .. }
                if *reg == Reg(1) =>
            {
                *reg = first
            }
            _ => {}
        }
        if format!("{op:?}").contains("Reg(1)") {
            bail!("unmapped texture use in pushTarget");
        }
        f.ops.push(op);
    }
    if let (Some(src), Some(dst)) = (&single.debug_info, &mut f.debug_info) {
        if src.len() != s.len() || dst.len() != m.len() {
            bail!("unexpected target debug lengths");
        }
        dst.extend_from_slice(&src[22..]);
    } else {
        bail!("missing target debug info");
    }
    if let Some(a) = &mut f.assigns {
        a.clear();
    }
    code.functions[fi] = f;
    eprintln!("patched RenderContext.pushTargets: single engine bind for MRT");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn one_mrt_bind_before_shader_init() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let ctx = obj_type(&code, "h2d.RenderContext").unwrap();
            let multi = method(&code, ctx, "pushTargets").unwrap().findex;
            let single = method(&code, ctx, "pushTarget").unwrap().findex;
            let init = method(&code, ctx, "initShaders").unwrap().findex;
            let eng = obj_type(&code, "h3d.Engine").unwrap();
            let bind = method(&code, eng, "pushTargets").unwrap().findex;
            let rz = method(&code, eng, "setRenderZone").unwrap().findex;
            let fi = fun_index(&code, multi).unwrap();
            let old = std::mem::replace(&mut code.functions[fi].ops[19], Opcode::Nop);
            let before = write(&code);
            optional_perf(&mut code, "MRT", patch);
            assert!(before == write(&code));
            code.functions[fi].ops[19] = old;
            patch(&mut code).unwrap();
            let code = read(&write(&code));
            let f = &code.functions[fi];
            check_flow(f);
            check_types(&code, f, 0..f.ops.len());
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |c, fun, args| {
                    let name = if fun == single {
                        "single"
                    } else if fun == bind {
                        "mrt"
                    } else if fun == init {
                        "init"
                    } else if fun == rz {
                        "zone"
                    } else {
                        return None;
                    };
                    c.log.push((name, args.to_vec()));
                    Some(V::Null)
                },
                |_, _, _| unreachable!(),
            );
            let fld = |name| field(&code, ctx, name).unwrap().0;
            let base_t = field(&code, ctx, "baseShader").unwrap().1;
            let tex_t = field(&code, ctx, "curTarget").unwrap().1;
            let len = field(&code, f.regs[1], "length").unwrap().0;
            let arr = field(&code, f.regs[1], "array").unwrap().0;
            let c = &mut sim.c;
            let texture = c.obj(&[
                (field(&code, tex_t, "width").unwrap().0, V::I(128)),
                (field(&code, tex_t, "height").unwrap().0, V::I(64)),
            ]);
            let engine = c.obj(&[]);
            let vectors = ["halfPixelInverse__", "viewportA__", "viewportB__"]
                .map(|n| (field(&code, base_t, n).unwrap().0, c.obj(&[])));
            let base = c.obj(&vectors);
            let slot = c.obj(&[]);
            let stack = c.arr(len, arr, vec![slot]);
            let rc = c.obj(&[
                (fld("engine"), engine.clone()),
                (fld("baseShader"), base),
                (fld("targetsStack"), stack),
                (fld("targetsStackIndex"), V::I(0)),
                (fld("hasRenderZone"), V::B(true)),
                (fld("targetFlipY"), V::F(-1.)),
            ]);
            for n in 0..=2 {
                let targets = sim.c.arr(len, arr, vec![texture.clone(); n]);
                sim.run(multi, vec![rc.clone(), targets.clone()]);
                let calls = std::mem::take(&mut sim.c.log);
                if n < 2 {
                    let first = if n == 0 { V::Null } else { texture.clone() };
                    assert_eq!(
                        calls,
                        vec![(
                            "single",
                            vec![rc.clone(), first, V::Null, V::Null, V::Null, V::Null]
                        )]
                    );
                } else {
                    assert_eq!(calls[0], ("mrt", vec![engine.clone(), targets, V::Null]));
                    assert_eq!(
                        calls.iter().map(|call| call.0).collect::<Vec<_>>(),
                        ["mrt", "init", "zone"]
                    );
                    assert_eq!(sim.c.get(&rc, fld("curTarget")), texture);
                    assert_eq!(sim.c.get(&rc, fld("targetsStackIndex")), V::I(1));
                    assert_eq!(sim.c.get(&rc, fld("hasRenderZone")), V::B(false));
                    assert_eq!(sim.c.get(&rc, fld("viewA")), V::F(2. / 128.));
                    assert_eq!(sim.c.get(&rc, fld("viewD")), V::F(2. / 64.));
                }
            }
        }
    }
}
