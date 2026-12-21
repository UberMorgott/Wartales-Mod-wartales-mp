// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Only cache the pass. Its RG16F fade rounds every frame, and drawMovementBitmap
// may write the scratch texture without calling updateMovementTexture.

use super::*;
use hlbc::types::ObjField;

const CACHE: &str = "_movementFadeFx";

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let battle = obj_type(code, "battle.Battle")?;
    let fx = obj_type(code, "h3d.pass.ScreenFx")?;
    let shader = obj_type(code, "shaders.DisappearShader")?;
    let owner = obj(code, battle)?;
    if owner.fields.iter().any(|f| s(code, f.name) == CACHE)
        || code
            .types
            .iter()
            .any(|t| matches!(t, hlbc::types::Type::Obj(o) if o.super_ == Some(battle)))
    {
        bail!("unexpected Battle layout");
    }
    let cache = RefField(owner.fields.len());
    let f = method(code, battle, "decreaseMovementTexture")?;
    let fi = fun_index(code, f.findex)?;
    let init = method(code, battle, "initMovementTextures")?;
    let ii = fun_index(code, init.findex)?;
    let dispose = method(code, battle, "disposeBattle")?;
    let di = fun_index(code, dispose.findex)?;
    let movement = field(code, battle, "movementTexture")?.0;
    let temp = field(code, battle, "tmpMovementTexture")?.0;
    let snow = field(code, battle, "hasSnowVertexDisplacement")?.0;
    let new_fx = method(code, fx, "__constructor__")?.findex;
    let new_shader = method(code, shader, "__constructor__")?.findex;
    let render = method(code, fx, "render")?.findex;
    let input = field(code, shader, "texture__")?.0;
    let red = field(code, shader, "snowIntensity__")?.0;
    let green = field(code, shader, "grassIntensity__")?.0;
    let o = &f.ops;
    if o.len() != 68
        || f.regs.get(6..8) != Some(&[fx, shader][..])
        || !matches!(o[4], GetThis {field,..} if field == movement)
        || !matches!(o[7], GetThis {dst:Reg(5),field} if field == snow)
        || !matches!(
            o[8],
            JFalse {
                cond: Reg(5),
                offset: 1
            }
        )
        || !matches!(o[9], Ret { .. })
        || !matches!(o[10], New { dst: Reg(6) })
        || !matches!(o[11], New { dst: Reg(7) })
        || !matches!(o[12], Call1 {fun,arg0:Reg(7),..} if fun==new_shader)
        || !matches!(o[13], Null { dst: Reg(8) })
        || !matches!(o[14], Call3 {fun,arg0:Reg(6),arg1:Reg(7),arg2:Reg(8),..} if fun==new_fx)
        || !matches!(o[26], GetThis {dst:Reg(4),field} if field == temp)
        || !matches!(o[27], SetField {obj:Reg(7),field,src:Reg(4)} if field == input)
        || !matches!(o[37], SetField {obj:Reg(7),field,..} if field == red)
        || !matches!(o[47], SetField {obj:Reg(7),field,..} if field == green)
        || !matches!(o[56], Call1 {fun,arg0:Reg(6),..} if fun==render)
        || (0..o.len()).any(|i| i != 8 && jump_targets(f, i).iter().any(|j| (10..=15).contains(j)))
        || !matches!(init.ops.get(149),Some(SetThis {field,..}) if *field==temp)
        || !matches!(dispose.ops.get(28),Some(GetThis {field,..}) if *field==movement)
        || !matches!(dispose.ops.get(33),Some(GetThis {field,..}) if *field==temp)
        || !matches!(method(code, fx, "dispose")?.ops.as_slice(), [Ret { .. }])
    {
        bail!("unexpected movement fade or disposal");
    }

    let name = asm::string_ref(code, CACHE);
    let hlbc::types::Type::Obj(owner) = &mut code.types[battle.0] else {
        unreachable!()
    };
    owner.own_fields.push(ObjField { name, t: fx });
    owner.fields.push(ObjField { name, t: fx });
    let f = &mut code.functions[fi];
    insert_ops(
        f,
        15,
        vec![SetThis {
            field: cache,
            src: Reg(6),
        }],
    );
    let no_snow = f.ops[8].clone();
    insert_ops(
        f,
        10,
        vec![
            GetThis {
                dst: Reg(6),
                field: cache,
            },
            JNotNull {
                reg: Reg(6),
                offset: 6,
            },
        ],
    );
    // The existing jump must reach the inserted lookup, not the old New.
    f.ops[8] = no_snow;
    // Drop the shader's scratch texture reference before replacement or teardown.
    for i in [ii, di] {
        let f = &mut code.functions[i];
        let old = new_reg(f, fx);
        insert_ops(
            f,
            0,
            vec![
                Null { dst: old },
                SetThis {
                    field: cache,
                    src: old,
                },
            ],
        );
    }
    eprintln!("patched Battle.decreaseMovementTexture: reuse ScreenFx and DisappearShader");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn fade_reuses_pass_but_refreshes_inputs_and_releases_on_dispose() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let battle = obj_type(&code, "battle.Battle").unwrap();
            let dispose = method(&code, battle, "disposeBattle").unwrap().findex;
            let di = fun_index(&code, dispose).unwrap();
            let old = std::mem::replace(&mut code.functions[di].ops[33], Opcode::Nop);
            let before = write(&code);
            optional_perf(&mut code, "battle fade", patch);
            assert!(write(&code) == before);
            code.functions[di].ops[33] = old;
            patch(&mut code).unwrap();
            let code = read(&write(&code));
            let f = method(&code, battle, "decreaseMovementTexture").unwrap();
            check_flow(f);
            check_types(&code, f, 8..18);
            let fld = |name| field(&code, battle, name).unwrap().0;
            let shader = field(&code, f.regs[6], "shader").unwrap().0;
            let param = |name| field(&code, f.regs[7], name).unwrap().0;
            let value = field_of_virtual(&code, f.regs[18], "value").unwrap().0;
            let call = |i: usize| diag::call_of(&f.ops[i]).unwrap().0;
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |c, fun, a| {
                    if fun == call(14) {
                        c.log.push(("shader", a.to_vec()));
                    } else if fun == call(16) {
                        c.set(&a[0], shader, a[1].clone());
                        c.log.push(("fx", a.to_vec()));
                    } else if fun == call(25) {
                        c.log.push(("copy", a.to_vec()));
                    } else if fun == call(35) {
                        let duration = match &a[0] {
                            V::S(name) if name == "SnowFootprintsDuration" => 2.,
                            V::S(name) if name == "GrassFootprintsDuration" => 4.,
                            _ => panic!("unexpected fade constant"),
                        };
                        return Some(c.obj(&[(value, V::F(duration))]));
                    } else {
                        panic!("unexpected call {fun:?}");
                    }
                    Some(V::Null)
                },
                |_, _, _| unreachable!(),
            );
            let obj = sim.c.obj(&[]);
            let mut regs = vec![V::Null; f.regs.len()];
            regs[0] = obj.clone();
            assert_eq!(sim.span(f.findex, &mut regs, 4, &[6, 9, 51]), 6);
            sim.c.set(&obj, fld("movementTexture"), V::I(1));
            sim.c
                .set(&obj, fld("hasSnowVertexDisplacement"), V::B(true));
            assert_eq!(sim.span(f.findex, &mut regs, 4, &[9, 51]), 9);
            assert_eq!(sim.c.get(&obj, fld(CACHE)), V::Null);
            sim.c
                .set(&obj, fld("hasSnowVertexDisplacement"), V::B(false));
            for n in 1..=3 {
                let dt = f64::from(n);
                regs.fill(V::Null);
                regs[0] = obj.clone();
                regs[2] = V::F(dt);
                sim.c.set(&obj, fld("tmpMovementTexture"), V::I(n));
                sim.span(f.findex, &mut regs, 4, &[51]);
                let fx = sim.c.get(&obj, fld(CACHE));
                assert_eq!(regs[6], fx);
                let sh = sim.c.get(&fx, shader);
                assert_eq!(sim.c.get(&sh, param("texture__")), V::I(n));
                assert_eq!(sim.c.get(&sh, param("snowIntensity__")), V::F(dt / 2.));
                assert_eq!(sim.c.get(&sh, param("grassIntensity__")), V::F(dt / 4.));
                assert_eq!(sim.c.take("copy").len(), 1);
                assert_eq!(sim.c.take("fx").len(), usize::from(n != 2));
                assert_eq!(sim.c.take("shader").len(), usize::from(n != 2));
                if n >= 2 {
                    let reset = if n == 2 {
                        &code.functions[di]
                    } else {
                        method(&code, battle, "initMovementTextures").unwrap()
                    };
                    let mut d = vec![V::Null; reset.regs.len()];
                    d[0] = obj.clone();
                    sim.span(reset.findex, &mut d, 0, &[2]);
                    assert_eq!(sim.c.get(&obj, fld(CACHE)), V::Null);
                }
            }
        }
    }
}
