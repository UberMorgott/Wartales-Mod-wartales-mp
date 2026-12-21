// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Before the first boat, use Ocean.makeObject's black texture and keep
// publishing player-relative coordinates. After a wake, always run the
// noise/spread shader: there is no fixed frame count that proves extinction.
use super::*;
use hlbc::types::ObjField;

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let wr = obj_type(code, "gfx.WorldRenderer")?;
    let fx = obj_type(code, "h3d.pass.ScreenFx")?;
    let tex = obj_type(code, "h3d.mat.Texture")?;
    let boat = obj_type(code, "shaders.OceanTrail")?;
    let shift = obj_type(code, "shaders.RetargetOcean")?;
    let vec3 = obj_type(code, "h3d.VectorImpl")?;
    let size = typed(code, shift, "texelSize__", vec3)?;
    let new_screen = diag::static_fn(code, "h3d.pass.$ScreenFx", "__constructor__")?.findex;
    let new_boat = diag::static_fn(code, "shaders.$OceanTrail", "__constructor__")?.findex;
    let new_shift = diag::static_fn(code, "shaders.$RetargetOcean", "__constructor__")?;
    let draw = method(code, fx, "render")?.findex;
    let black = diag::static_fn(code, "h3d.mat.$Texture", "fromColor")?;
    let clear = method(code, tex, "clear")?;
    let f = method(code, wr, "renderOceanTrails")?;
    let fi = fun_index(code, f.findex)?;
    let dispose = method(code, wr, "dispose")?;
    let di = fun_index(code, dispose.findex)?;
    let names = ["_oceanStampFx", "_oceanShiftFx"];
    if code
        .types
        .iter()
        .any(|t| matches!(t,hlbc::types::Type::Obj(o) if o.super_==Some(wr)))
        || names.iter().any(|n| field(code, wr, n).is_ok())
        || !matches!(dispose.ops.first(), Some(Call1 { arg0: Reg(0), .. }))
        || !matches!(new_shift.ops.get(43),Some(SetThis{field,..}) if *field==size)
    {
        bail!("unexpected ocean field or lifecycle")
    }
    let o = &f.ops;
    let r = &f.regs;
    if o.len() != 349
        || r.len() <= 40
        || r[28] != fx
        || r[29] != boat
        || r[40] != shift
        || r[32] != vec3
        || r[7] != tex
        || r[17] != tex
        || !matches!(o[51],GetThis{dst:Reg(19),field} if field==typed(code,wr,"drawOnOceanStack",r[19])?)
        || !matches!(o[53],Field{obj:Reg(19),dst:Reg(18),field} if field==typed(code,r[19],"length",r[18])?)
        || !matches!(o[54],Int{dst:Reg(20),ptr} if code.ints.get(ptr.0)==Some(&0))
        || !matches!(
            o[55],
            JSGte {
                a: Reg(20),
                b: Reg(18),
                offset: 118
            }
        )
        || !matches!(o[63],CallN{ref args,..} if args.get(1)==Some(&Reg(17)))
        || !matches!(o[167],Call1{fun,arg0:Reg(28),..} if fun==draw)
        || !matches!(o[190], New { dst: Reg(32) })
        || !matches!(o[204],Call4{arg0:Reg(32),fun,..} if fname(code,fun)=="__constructor__")
        || !matches!(o[205],SetField{obj:Reg(40),src:Reg(32),field} if field==size)
        || !matches!(o[322],Call1{fun,arg0:Reg(28),..} if fun==draw)
        || !matches!(o[328],GetThis{dst:Reg(34),field} if field==typed(code,wr,"oceanParams",r[34])?)
        || !matches!(o[344],Call3{fun,arg1:Reg(7),arg2:Reg(34),..} if fname(code,fun)=="setTrailsTexture")
        || !matches!(o[347],SetThis{field,..} if field==typed(code,wr,"swapTrails",r[2])?)
        || (0..349).any(|i| {
            jump_targets(f, i)
                .into_iter()
                .any(|j| matches!(j,55|74..=79|182..=187))
        })
    {
        bail!("unexpected ocean draw or swap")
    }
    for (i, shader, ctor) in [(74, Reg(29), new_boat), (182, Reg(40), new_shift.findex)] {
        if !matches!(&o[i..i+6],[New{dst:Reg(28)},New{dst:d},Call1{fun,arg0,..},
            Null{dst:Reg(19)},Call3{fun:screen,arg0:Reg(28),arg1,arg2:Reg(19),..},Field{obj:Reg(28),..}]
            if *d==shader && *arg0==shader && *arg1==shader && *fun==ctor && *screen==new_screen)
        {
            bail!("unexpected ocean ScreenFx constructor")
        }
    }
    let (params, ret) = sig(code, clear.findex)?;
    let (from, output) = sig(code, black.findex)?;
    if params.len() != 4
        || params[..2] != [tex, r[20]]
        || ret != r[1]
        || from != params[1..3]
        || output != tex
        || !matches!(code.types[params[2].0], hlbc::types::Type::Ref(_))
        || !matches!(code.types[params[3].0], hlbc::types::Type::Ref(_))
    {
        bail!("unexpected Texture.clear or fromColor signature")
    }
    let (clear, black) = (clear.findex, black.findex);
    let base = obj(code, wr)?.fields.len();
    let [stamp, retarget] = [RefField(base), RefField(base + 1)];
    for n in names {
        let name = asm::string_ref(code, n);
        let hlbc::types::Type::Obj(o) = &mut code.types[wr.0] else {
            unreachable!()
        };
        o.own_fields.push(ObjField { name, t: fx });
        o.fields.push(ObjField { name, t: fx });
    }
    let f = &mut code.functions[fi];
    // RetargetOcean already owns this vector. Keep reinitializing all axes.
    f.ops[190] = Field {
        dst: Reg(32),
        obj: Reg(40),
        field: size,
    };
    for (i, field) in [(182, retarget), (74, stamp)] {
        insert_ops(
            f,
            i + 5,
            vec![SetThis {
                field,
                src: Reg(28),
            }],
        );
        insert_ops(
            f,
            i,
            vec![
                GetThis {
                    dst: Reg(28),
                    field,
                },
                JNotNull {
                    reg: Reg(28),
                    offset: 6,
                },
            ],
        );
    }
    // The first real stamp must blend onto opaque black, not uninitialized RT memory.
    let alpha = new_reg(f, params[2]);
    let layer = new_reg(f, params[3]);
    let publish = 328 + 6;
    insert_ops(
        f,
        55,
        vec![
            GetThis {
                dst: Reg(28),
                field: stamp,
            },
            JNotNull {
                reg: Reg(28),
                offset: 7,
            },
            JSLt {
                a: Reg(20),
                b: Reg(18),
                offset: 3,
            },
            Null { dst: alpha },
            Call2 {
                dst: Reg(7),
                fun: black,
                arg0: Reg(20),
                arg1: alpha,
            },
            JAlways {
                offset: publish - 55 + 3,
            },
            Null { dst: alpha },
            Null { dst: layer },
            Call4 {
                dst: Reg(1),
                fun: clear,
                arg0: Reg(17),
                arg1: Reg(20),
                arg2: alpha,
                arg3: layer,
            },
        ],
    );
    let d = &mut code.functions[di];
    let nil = new_reg(d, fx);
    insert_ops(
        d,
        0,
        vec![
            Null { dst: nil },
            SetThis {
                field: stamp,
                src: nil,
            },
            SetThis {
                field: retarget,
                src: nil,
            },
        ],
    );
    eprintln!("patched ocean trail passes and pre-wake idle path");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn blank_until_first_wake_then_keep_fading() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let wr = obj_type(&code, "gfx.WorldRenderer").unwrap();
            let id = method(&code, wr, "renderOceanTrails").unwrap().findex;
            let fi = fun_index(&code, id).unwrap();
            let saved = std::mem::replace(&mut code.functions[fi].ops[344], Opcode::Nop);
            let before = write(&code);
            optional_perf(&mut code, "ocean trails", patch);
            assert!(before == write(&code));
            code.functions[fi].ops[344] = saved;
            patch(&mut code).unwrap();
            let code = read(&write(&code));
            let f = &code.functions[fi];
            check_flow(f);
            check_types(&code, f, 55..65);
            check_types(&code, f, 205..206);
            let dispose = method(&code, wr, "dispose").unwrap();
            let fx = obj_type(&code, "h3d.pass.ScreenFx").unwrap();
            let screen = diag::static_fn(&code, "h3d.pass.$ScreenFx", "__constructor__")
                .unwrap()
                .findex;
            let shader = field(&code, fx, "shader").unwrap().0;
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |c, fun, args| {
                    if fun == screen {
                        c.set(&args[0], shader, args[1].clone())
                    }
                    match fname(&code, fun) {
                        "clear" => c.log.push(("clear", args.to_vec())),
                        "fromColor" => return Some(V::I(88)),
                        "__constructor__" => c.log.push(("new", args.to_vec())),
                        _ => panic!("unexpected call {fun:?}"),
                    }
                    Some(V::Null)
                },
                |_, _, _| unreachable!(),
            );
            let mut r = vec![V::Null; f.regs.len()];
            let instance = sim.c.obj(&[]);
            r[0] = instance.clone();
            r[17] = V::I(77);
            r[18] = V::I(0);
            r[20] = V::I(0);
            let run = |s: &mut Sim, r: &mut [V]| s.span(id, r, 55, &[65, 186, 343]);
            assert_eq!(run(&mut sim, &mut r), 343);
            assert_eq!(r[7], V::I(88));
            assert!(sim.c.take("clear").is_empty());
            r[18] = V::I(1);
            assert_eq!(run(&mut sim, &mut r), 65);
            assert_eq!(
                sim.c.take("clear"),
                vec![vec![V::I(77), V::I(0), V::Null, V::Null]]
            );
            for start in [83, 194] {
                sim.span(id, &mut r, start, &[start + 8]);
                let screen = r[28].clone();
                assert_eq!(sim.c.take("new").len(), 2);
                r[28] = V::Null;
                sim.span(id, &mut r, start, &[start + 8]);
                assert_eq!(r[28], screen);
                assert!(sim.c.take("new").is_empty());
            }
            r[18] = V::I(0);
            assert_eq!(run(&mut sim, &mut r), 186);
            r[18] = V::I(1);
            assert_eq!(run(&mut sim, &mut r), 65);
            assert!(sim.c.take("clear").is_empty());
            let mut d = vec![V::Null; dispose.regs.len()];
            d[0] = instance.clone();
            sim.span(dispose.findex, &mut d, 0, &[3]);
            for name in ["_oceanStampFx", "_oceanShiftFx"] {
                assert_eq!(
                    sim.c.get(&instance, field(&code, wr, name).unwrap().0),
                    V::Null
                );
            }
        }
    }
}
