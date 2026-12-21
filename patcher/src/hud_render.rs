// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
use super::*;
use hlbc::types::ObjField;

pub(crate) fn patch(code: &mut Bytecode) {
    let mut outputs = None;
    optional_perf(code, "HUD buffers", |code| {
        outputs = Some(buffers(code)?);
        Ok(())
    });
    optional_perf(code, "empty HUD", empty);
    optional_perf(code, "output shader", |code| shader(code, outputs));
}

fn renderer(code: &Bytecode) -> Result<usize> {
    let f = method(code, obj_type(code, "gfx.Renderer")?, "render")?;
    let hud = field(code, obj_type(code, "GameMode")?, "huds")?;
    let draw = method(code, obj_type(code, "h2d.Object")?, "drawToTextures")?.findex;
    if f.ops.len() != 422
        || f.regs.len() <= 72
        || f.regs[57] != obj_type(code, "h2d.Layers")?
        || !matches!(f.ops[274],Opcode::Field{dst:Reg(57),obj:Reg(56),field} if field==hud.0)
        || !matches!(f.ops[386],Opcode::Call3{fun,arg0:Reg(57),arg1:Reg(20),arg2:Reg(70),..} if fun==draw)
        || jump_targets(f, 266) != [389]
        || !matches!(f.ops[389], Opcode::Call1 { arg0: Reg(0), .. })
    {
        bail!("unexpected HUD draw range")
    }
    fun_index(code, f.findex)
}

// Run this guard after buffers: earlier branches still point at end().
fn empty(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let fi = fun_index(
        code,
        method(code, obj_type(code, "gfx.Renderer")?, "render")?.findex,
    )?;
    let f = &code.functions[fi];
    let layers = obj_type(code, "h2d.Layers")?;
    let hud = field(code, obj_type(code, "GameMode")?, "huds")?.0;
    let (kids, at) = field(code, layers, "children")?;
    let (filter, ft) = field(code, layers, "filter")?;
    let (visible, bt) = field(code, layers, "visible")?;
    let (length, it) = field(code, at, "length")?;
    if f.regs.get(57) != Some(&layers)
        || !matches!(f.ops.get(274),Some(Field{dst:Reg(57),field,..}) if *field==hud)
        || !matches!(f.ops[266], JNull { reg: Reg(56), .. })
    {
        bail!("missing HUD gate")
    }
    let end = jump_targets(f, 266)[0];
    if end <= 275
        || !matches!(f.ops.get(end),Some(Call1{fun,arg0:Reg(0),..}) if fname(code,*fun)=="end")
        || !matches!(f.ops.get(end-1),Some(Call2{fun,arg0:Reg(57),..}) if fname(code,*fun)=="set_visible")
    {
        bail!("missing HUD end")
    }
    let zero = int_const(code, 0);
    let f = &mut code.functions[fi];
    let list = new_reg(f, at);
    let fx = new_reg(f, ft);
    let shown = new_reg(f, bt);
    let n = new_reg(f, it);
    let z = new_reg(f, it);
    let skip = (end - 275) as i32;
    // Leave any visible layer to vanilla so set_visible(false) still runs.
    insert_ops(
        f,
        275,
        vec![
            JNull {
                reg: Reg(57),
                offset: skip + 9,
            },
            Field {
                dst: fx,
                obj: Reg(57),
                field: filter,
            },
            JNotNull { reg: fx, offset: 7 },
            Field {
                dst: shown,
                obj: Reg(57),
                field: visible,
            },
            JTrue {
                cond: shown,
                offset: 5,
            },
            Field {
                dst: list,
                obj: Reg(57),
                field: kids,
            },
            JNull {
                reg: list,
                offset: 3,
            },
            Field {
                dst: n,
                obj: list,
                field: length,
            },
            Int { dst: z, ptr: zero },
            JEq {
                a: n,
                b: z,
                offset: skip,
            },
        ],
    );
    eprintln!("patched empty HUD guard");
    Ok(())
}

fn buffers(code: &mut Bytecode) -> Result<RefGlobal> {
    use Opcode::*;
    let fi = renderer(code)?;
    let dispose = game_dispose_fi(code)?;
    let f = &code.functions[fi];
    let arr = obj_type(code, "hl.types.ArrayObj")?;
    let (raw, rt) = field(code, arr, "array")?;
    let ldr = field_of_virtual(code, f.regs[6], "ldr")?.0;
    let depth = field_of_virtual(code, f.regs[6], "depth")?.0;
    let o = &f.ops;
    if f.regs[20] != arr
        || f.regs[70] != arr
        || !matches!(o[329],Int{ptr,..} if code.ints.get(ptr.0)==Some(&2))
        || !matches!(o[335],Field{dst:Reg(5),obj:Reg(6),field} if field==ldr)
        || !matches!(o[336],Int{dst:Reg(10),ptr} if code.ints.get(ptr.0)==Some(&0))
        || !matches!(o[340],Field{dst:Reg(5),obj:Reg(6),field} if field==depth)
        || !matches!(o[341],Int{dst:Reg(10),ptr} if code.ints.get(ptr.0)==Some(&1))
        || !matches!(
            o[332],
            UnsafeCast {
                dst: Reg(34),
                src: Reg(33)
            }
        )
        || !matches!(
            o[337],
            SetArray {
                array: Reg(34),
                index: Reg(10),
                src: Reg(5)
            }
        )
        || !matches!(
            o[342],
            SetArray {
                array: Reg(34),
                index: Reg(10),
                src: Reg(5)
            }
        )
        || !matches!(
            o[343],
            Call1 {
                dst: Reg(20),
                arg0: Reg(34),
                ..
            }
        )
        || !matches!(o[382], MakeEnum { dst: Reg(72), .. })
        || !matches!(
            o[385],
            Call1 {
                dst: Reg(70),
                arg0: Reg(71),
                ..
            }
        )
        || !(344..386).all(|i| {
            matches!(
                o[i],
                Int { .. }
                    | Float { .. }
                    | Type { .. }
                    | Call1 { .. }
                    | Call2 { .. }
                    | GetGlobal { .. }
                    | UnsafeCast { .. }
                    | Null { .. }
                    | MakeEnum { .. }
                    | SetArray { .. }
            )
        })
        || (0..422).any(|i| jump_targets(f, i).iter().any(|t| (329..=386).contains(t)))
    {
        bail!("unexpected HUD targets or outputs")
    }
    let targets = add_global(code, arr);
    let outputs = add_global(code, arr);
    let f = &mut code.functions[fi];
    let buf = new_reg(f, rt);
    // The constant output tree is shared, while both texture slots are
    // rewritten by the original stores even on a hit (including resizes).
    insert_ops(
        f,
        386,
        vec![SetGlobal {
            global: outputs,
            src: Reg(70),
        }],
    );
    insert_ops(
        f,
        344,
        vec![
            SetGlobal {
                global: targets,
                src: Reg(20),
            },
            GetGlobal {
                dst: Reg(70),
                global: outputs,
            },
            JNotNull {
                reg: Reg(70),
                offset: 43,
            },
        ],
    );
    insert_ops(
        f,
        343,
        vec![JNotNull {
            reg: Reg(20),
            offset: 2,
        }],
    );
    insert_ops(
        f,
        329,
        vec![
            GetGlobal {
                dst: Reg(20),
                global: targets,
            },
            JNull {
                reg: Reg(20),
                offset: 3,
            },
            Field {
                dst: buf,
                obj: Reg(20),
                field: raw,
            },
            UnsafeCast {
                dst: Reg(34),
                src: buf,
            },
            JAlways { offset: 4 },
        ],
    );
    forget_on_game_dispose(code, dispose, &[targets, outputs]);
    eprintln!("patched reusable HUD targets and outputs");
    Ok(outputs)
}

// Other drawToTextures clients may mutate their output array in place.
// Only memoize the default and our own immutable HUD descriptor.
fn shader(code: &mut Bytecode, outputs: Option<RefGlobal>) -> Result<()> {
    use Opcode::*;
    let t = obj_type(code, "h3d.pass.OutputShader")?;
    let f = method(code, t, "setOutput")?;
    let fi = fun_index(code, f.findex)?;
    let (current, list) = field(code, t, "currentOutput")?;
    let (slot, shader) = field(code, list, "s")?;
    let arr = obj_type(code, "hl.types.ArrayObj")?;
    let base = obj(code, t)?.fields.len();
    let names = ["_defShader", "_lastOut", "_lastShader"];
    if code
        .types
        .iter()
        .any(|v| matches!(v,hlbc::types::Type::Obj(o) if o.super_==Some(t)))
        || names.iter().any(|n| field(code, t, n).is_ok())
        || f.ops.len() != 19
        || f.regs.len() != 15
        || f.regs[4] != arr
        || (f.regs[1], f.regs[2], f.regs[12], f.regs[13])
            != (arr, obj_type(code, "String")?, list, shader)
        || !matches!(
            f.ops[0],
            JNotNull {
                reg: Reg(1),
                offset: 11
            }
        )
        || !matches!(f.ops[12],GetThis{dst:Reg(12),field} if field==current)
        || !matches!(f.ops[13], NullCheck { reg: Reg(12) })
        || !matches!(&f.ops[16],CallMethod{dst:Reg(13),args,..} if args==&[Reg(14),Reg(1),Reg(2)])
        || !matches!(f.ops[17],SetField{obj:Reg(12),field,src:Reg(13)} if field==slot)
        || !matches!(f.ops[18], Ret { ret: Reg(3) })
    {
        bail!("unexpected OutputShader layout")
    }
    let names = names.map(|name| asm::string_ref(code, name));
    let hlbc::types::Type::Obj(o) = &mut code.types[t.0] else {
        unreachable!()
    };
    for (name, ty) in names.into_iter().zip([shader, arr, shader]) {
        o.fields.push(ObjField { name, t: ty });
        o.own_fields.push(ObjField { name, t: ty });
    }
    let (default, last, cached) = (RefField(base), RefField(base + 1), RefField(base + 2));
    let f = &mut code.functions[fi];
    let input = new_reg(f, arr);
    let mut pre = asm::Asm::new();
    pre.op(Mov {
        dst: input,
        src: Reg(1),
    });
    pre.jmp(
        JNotNull {
            reg: Reg(2),
            offset: 0,
        },
        "slow",
    );
    pre.jmp(
        JNotNull {
            reg: input,
            offset: 0,
        },
        "custom",
    );
    pre.op(GetThis {
        dst: Reg(13),
        field: default,
    });
    pre.jmp(JAlways { offset: 0 }, "hit");
    pre.label("custom");
    pre.op(GetThis {
        dst: Reg(4),
        field: last,
    });
    pre.jmp(
        JNotEq {
            a: Reg(4),
            b: input,
            offset: 0,
        },
        "slow",
    );
    pre.op(GetThis {
        dst: Reg(13),
        field: cached,
    });
    pre.label("hit");
    pre.jmp(
        JNull {
            reg: Reg(13),
            offset: 0,
        },
        "slow",
    );
    for i in [12, 13, 17, 18] {
        pre.op(f.ops[i].clone())
    }
    pre.label("slow");
    let mut post = asm::Asm::new();
    post.jmp(
        JNotNull {
            reg: Reg(2),
            offset: 0,
        },
        "done",
    );
    post.jmp(
        JNotNull {
            reg: input,
            offset: 0,
        },
        "custom",
    );
    post.op(SetThis {
        field: default,
        src: Reg(13),
    });
    if let Some(global) = outputs {
        post.jmp(JAlways { offset: 0 }, "done");
        post.label("custom");
        post.op(GetGlobal {
            dst: Reg(4),
            global,
        });
        post.jmp(
            JNotEq {
                a: Reg(4),
                b: input,
                offset: 0,
            },
            "done",
        );
        post.op(SetThis {
            field: cached,
            src: Reg(13),
        });
        post.op(SetThis {
            field: last,
            src: input,
        });
    } else {
        post.label("custom");
    }
    post.label("done");
    insert_ops(f, 18, post.finish());
    insert_ops(f, 0, pre.finish());
    eprintln!("patched OutputShader.setOutput cache");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn hud_reuses_only_immutable_outputs_and_refreshes_both_targets() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let fi = renderer(&code).unwrap();
            let orig = code.functions[fi].ops[382].clone();
            code.functions[fi].ops[382] = Opcode::Nop;
            let before = write(&code);
            optional_perf(&mut code, "HUD buffers", |code| buffers(code).map(drop));
            assert!(before == write(&code));
            code.functions[fi].ops[382] = orig;
            let outputs = buffers(&mut code).unwrap();
            empty(&mut code).unwrap();
            shader(&mut code, Some(outputs)).unwrap();
            let code = read(&write(&code));
            let f = &code.functions[fi];
            let end = jump_targets(f, 266)[0];
            let draw = end - 3;
            check_flow(f);
            check_types(&code, f, 275..285);
            check_types(&code, f, 339..344);
            let arr = f.regs[20];
            let raw = field(&code, arr, "array").unwrap().0;
            let len = field(&code, arr, "length").unwrap().0;
            let hf = |name| field(&code, f.regs[57], name).unwrap().0;
            let tx = field(&code, f.regs[0], "textures").unwrap().0;
            let tex = |name| field_of_virtual(&code, f.regs[6], name).unwrap().0;
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |c, _, args| {
                    Some(match args {
                        [_, V::I(_)] => c.obj(&[]),
                        [data] => c.obj(&[(raw, data.clone())]),
                        _ => panic!("unexpected allocation"),
                    })
                },
                |c, _, args| {
                    c.log.push(("link", args.to_vec()));
                    c.obj(&[])
                },
            );
            let mut regs = vec![V::Null; f.regs.len()];
            assert_eq!(sim.span(f.findex, &mut regs, 275, &[285, end]), end);
            for (n, filter, visible, stop) in [
                (0, V::Null, false, end),
                (1, V::Null, false, 285),
                (0, V::I(1), false, 285),
                (0, V::Null, true, 285),
            ] {
                let list = sim.c.obj(&[(len, V::I(n))]);
                regs[57] = sim.c.obj(&[
                    (hf("children"), list),
                    (hf("filter"), filter),
                    (hf("visible"), V::B(visible)),
                ]);
                assert_eq!(sim.span(f.findex, &mut regs, 275, &[285, end]), stop);
            }
            let mut cached = None;
            for frame in 0..2 {
                let textures = sim
                    .c
                    .obj(&[(tex("ldr"), V::I(frame)), (tex("depth"), V::I(frame + 5))]);
                regs.fill(V::Null);
                regs[0] = sim.c.obj(&[(tx, textures)]);
                let before = sim.c.heap.len();
                sim.span(f.findex, &mut regs, 339, &[draw]);
                let data = sim.c.get(&regs[20], raw);
                assert_eq!(sim.c.key_get(&data, "i0"), V::I(frame));
                assert_eq!(sim.c.key_get(&data, "i1"), V::I(frame + 5));
                let pair = (regs[20].clone(), regs[70].clone());
                if let Some(ref prev) = cached {
                    assert_eq!(prev, &pair);
                    assert_eq!(before, sim.c.heap.len());
                }
                cached = Some(pair);
            }
            let output = sim.global(outputs);
            assert_ne!(output, V::Null);
            let pass = obj_type(&code, "h3d.pass.OutputShader").unwrap();
            let set = method(&code, pass, "setOutput").unwrap();
            check_flow(set);
            check_types(&code, set, 0..13);
            check_types(&code, set, 13 + 18..set.ops.len());
            let (current, list) = field(&code, pass, "currentOutput").unwrap();
            let slot = field(&code, list, "s").unwrap().0;
            let shaders = sim.c.obj(&[]);
            let cache = sim.c.obj(&[]);
            let obj = sim.c.obj(&[
                (current, shaders.clone()),
                (field(&code, pass, "shaderCache").unwrap().0, cache),
            ]);
            let mut bind = |arg, extra, miss: bool| {
                sim.run(set.findex, vec![obj.clone(), arg, extra]);
                assert_eq!(sim.c.take("link").len(), usize::from(miss));
                sim.c.get(&shaders, slot)
            };
            let def = bind(V::Null, V::Null, true);
            let hud = bind(output.clone(), V::Null, true);
            assert_ne!(def, hud);
            assert_eq!(bind(V::Null, V::Null, false), def);
            assert_eq!(bind(output.clone(), V::Null, false), hud);
            bind(output.clone(), V::S("extra".into()), true);
            bind(V::I(99), V::Null, true);
            bind(V::I(99), V::Null, true);
            assert_eq!(bind(output, V::Null, false), hud);
        }
    }
}
