// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.

use super::*;

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let dispose = game_dispose_fi(code)?;
    let matrix = obj_type(code, "h3d.MatrixImpl")?;
    let f = method(code, obj_type(code, "world.PlaceView")?, "updateCameraPos")?;
    let fi = fun_index(code, f.findex)?;
    let ctor = method(code, matrix, "__constructor__")?;
    let rotation = method(code, matrix, "initRotation")?;
    let o = &f.ops;
    // initRotation rewrites the entire matrix. No callbacks can observe it.
    if o.len() != 104
        || f.regs.get(1) != Some(&matrix)
        || !matches!(o[0], New { dst: Reg(1) })
        || !matches!(o[1], Call1{fun,arg0:Reg(1),..} if fun == ctor.findex)
        || !matches!(ctor.ops.as_slice(), [Ret { .. }])
        || !matches!(o[9], Call4{fun,arg0:Reg(1),..} if fun == rotation.findex)
        || rotation.ops.len() != 49
        || !(0..16).all(|i| {
            rotation
                .ops
                .iter()
                .any(|op| matches!(op,SetThis{field,..} if field.0==i))
        })
        || !matches!(o[11], JNull { offset: 91, .. })
        || !matches!(o[103], Ret { .. })
        || !o[2..9].iter().chain(&o[10..103]).all(|op| {
            matches!(
                op,
                GetThis { .. }
                    | NullCheck { .. }
                    | Field { .. }
                    | Float { .. }
                    | JNull { .. }
                    | Mul { .. }
                    | Add { .. }
                    | Sub { .. }
                    | Neg { .. }
            ) || matches!(op, SetField { src, .. } if *src != Reg(1))
        })
    {
        bail!("unexpected PlaceView camera rotation")
    }
    let global = add_global(code, matrix);
    let f = &mut code.functions[fi];
    insert_ops(
        f,
        2,
        vec![SetGlobal {
            global,
            src: Reg(1),
        }],
    );
    insert_ops(
        f,
        0,
        vec![
            GetGlobal {
                global,
                dst: Reg(1),
            },
            JNotNull {
                reg: Reg(1),
                offset: 3,
            },
        ],
    );
    forget_on_game_dispose(code, dispose, &[global]);
    eprintln!("patched PlaceView camera rotation scratch");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn matrix_reused_until_dispose() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let view = obj_type(&code, "world.PlaceView").unwrap();
            let fi = fun_index(
                &code,
                method(&code, view, "updateCameraPos").unwrap().findex,
            )
            .unwrap();
            let saved = std::mem::replace(&mut code.functions[fi].ops[9], Opcode::Nop);
            let before = write(&code);
            optional_perf(&mut code, "camera", patch);
            assert!(before == write(&code));
            code.functions[fi].ops[9] = saved;
            patch(&mut code).unwrap();
            let code = read(&write(&code));
            let f = &code.functions[fi];
            check_flow(f);
            check_types(&code, f, 0..5);
            let dispose = &code.functions[game_dispose_fi(&code).unwrap()];
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |c, _, _| {
                    c.log.push(("ctor", vec![]));
                    Some(V::Null)
                },
                |_, _, _| unreachable!(),
            );
            let mut regs = vec![V::Null; f.regs.len()];
            sim.span(f.findex, &mut regs, 0, &[5]);
            let matrix = regs[1].clone();
            assert_ne!(matrix, V::Null);
            regs[1] = V::Null;
            sim.span(f.findex, &mut regs, 0, &[5]);
            assert_eq!(regs[1], matrix);
            assert_eq!(sim.c.take("ctor").len(), 1);
            sim.span(
                dispose.findex,
                &mut vec![V::Null; dispose.regs.len()],
                0,
                &[2],
            );
            sim.span(f.findex, &mut regs, 0, &[5]);
            assert_ne!(regs[1], matrix);
        }
    }
}
