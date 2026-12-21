// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.

use super::*;

pub(crate) fn soft(code: &mut Bytecode) -> Result<()> {
    let (game, cls) = class_global(code, "Game")?;
    let (prefs, pt) = field(code, cls, "PREFS")?;
    let (vsync, vt) = field_of_virtual(code, pt, "vsync")?;
    let apply = diag::static_fn(code, "gfx.$GraphicsControl", "applyVSync")?;
    let f = method(code, obj_type(code, "gfx.Renderer")?, "softVSync")?;
    let fi = fun_index(code, f.findex)?;
    let window = obj_type(code, "hxd.Window")?;
    let cap = field(code, window, "framerate")?.0;
    let set = method(code, window, "set_vsync")?.findex;
    if !matches!(code.types[vt.0], Type::I32)
        || !matches!(apply.ops.get(5..12),Some([Opcode::Field {dst, field,..},Opcode::Int {dst:one,ptr},
        Opcode::JNotEq {a,b,offset:2}, Opcode::Bool {value:hlbc::types::ValBool(true),..},Opcode::JAlways {offset:1},
        Opcode::Bool {value:hlbc::types::ValBool(false),..}, Opcode::Call2 {fun,..}])
        if *field==vsync && dst==a && one==b && code.ints.get(ptr.0)==Some(&1) && *fun==set)
        || f.ops.len() != 25
        || !matches!(f.ops[4],Opcode::Field {field,..} if field==cap)
        || !matches!(f.ops[21], Opcode::JAlways { offset: -7 })
        || !matches!(f.ops[24], Opcode::Ret { ret: Reg(1) })
    {
        bail!("unexpected softVSync or hardware sync setting")
    }
    let one = int_const(code, 1);
    let f = &mut code.functions[fi];
    let base = new_reg(f, cls);
    let settings = new_reg(f, pt);
    let mode = new_reg(f, vt);
    let hw = new_reg(f, vt);
    insert_ops(
        f,
        0,
        vec![
            Opcode::GetGlobal {
                dst: base,
                global: game,
            },
            Opcode::Field {
                dst: settings,
                obj: base,
                field: prefs,
            },
            Opcode::JNull {
                reg: settings,
                offset: 4,
            },
            Opcode::Field {
                dst: mode,
                obj: settings,
                field: vsync,
            },
            Opcode::Int { dst: hw, ptr: one },
            Opcode::JNotEq {
                a: mode,
                b: hw,
                offset: 1,
            },
            Opcode::Ret { ret: Reg(1) },
        ],
    );
    eprintln!("patched softVSync: skip software wait for hardware sync");
    Ok(())
}

pub(crate) fn present(code: &mut Bytecode) -> Result<()> {
    if obj_type(code, "sdl.Window").is_err() && obj_type(code, "dx.Window").is_ok() {
        return Ok(());
    }
    let t = obj_type(code, "sdl.Window")?;
    let f = method(code, t, "present")?;
    let fi = fun_index(code, f.findex)?;
    let vsync = field(code, t, "vsync")?.0;
    let o = &f.ops;
    if o.len()!=18 || !matches!(o[0], Opcode::GetThis {field,..} if field==vsync)
        || !matches!(o[1],Opcode::JFalse{offset:11,..}) || !matches!(o[4],Opcode::JFalse{offset:8,..})
        || !matches!(o[9],Opcode::JNotLt{a:Reg(4),b:Reg(6),offset:3})
        || !matches!(o[11],Opcode::Sub{dst:Reg(5),a:Reg(5),b:Reg(4)})
        || !matches!(o[12],Opcode::Call1{fun,arg0:Reg(5),..} if code.natives.iter().any(|n|n.findex==fun && s(code,n.name)=="sys_sleep"))
        || ![(8,Reg(6)),(10,Reg(5))].iter().all(|&(i,r)| matches!(o[i],Opcode::Float{dst,ptr} if dst==r && code.floats.get(ptr.0)==Some(&0.005)))
    {bail!("unexpected SDL present sleep")}
    let limit = float_const(code, 0.001);
    for i in [8, 10] {
        if let Opcode::Float { ptr, .. } = &mut code.functions[fi].ops[i] {
            *ptr = limit
        }
    }
    eprintln!("patched SDL Win32 present guard: 1 ms");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};
    #[test]
    fn guards_only_hardware_sync() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let old = code.globals.len();
            soft(&mut code).unwrap();
            present(&mut code).unwrap();
            let code = read(&write(&code));
            assert_eq!(code.globals.len(), old);
            let f = method(&code, obj_type(&code, "gfx.Renderer").unwrap(), "softVSync").unwrap();
            check_types(&code, f, 0..7);
            check_flow(f);
            let (game, cls) = class_global(&code, "Game").unwrap();
            let (prefs, pt) = field(&code, cls, "PREFS").unwrap();
            let vsync = field_of_virtual(&code, pt, "vsync").unwrap().0;
            let mut sim = Sim::new(&code, 0, |_, _, _| unreachable!(), |_, _, _| unreachable!());
            for (mode, stop) in [(0, 7), (1, 6), (2, 7)] {
                let settings = sim.c.obj(&[(vsync, V::I(mode))]);
                let base = sim.c.obj(&[(prefs, settings)]);
                sim.c.globals.insert(game.0, base);
                assert_eq!(
                    sim.span(f.findex, &mut vec![V::Null; f.regs.len()], 0, &[6, 7]),
                    stop
                );
            }
            if path != HLBOOT {
                let swap =
                    method(&code, obj_type(&code, "sdl.Window").unwrap(), "present").unwrap();
                for i in [8, 10] {
                    assert!(
                        matches!(swap.ops[i],Opcode::Float{ptr,..} if code.floats[ptr.0]==0.001)
                    )
                }
            }
        }
    }
}
