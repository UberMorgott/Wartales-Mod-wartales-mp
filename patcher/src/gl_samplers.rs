// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Sampler values belong to a linked program. Assign them once on the
// selectShader cache miss, retaining uploadBuffer's texture binding logic.

use super::*;

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    use hlbc::types::Type;
    use Opcode::*;
    let Ok(driver) = obj_type(code, "h3d.impl.GlDriver") else {
        return Ok(());
    };
    let select = method(code, driver, "selectShader")?;
    let upload = method(code, driver, "uploadBuffer")?;
    let set = method(code, driver, "setProgram")?.findex;
    let init = method(code, driver, "initShader")?.findex;
    let si = fun_index(code, select.findex)?;
    let ui = fun_index(code, upload.findex)?;
    let o = &select.ops;
    let u = &upload.ops;
    if o.len() != 318
        || u.len() != 614
        || select.regs.len() <= 23
        || upload.regs.len() <= 29
        || (7..o.len()).any(|i| jump_targets(select, i).contains(&311))
        || !matches!(
            o[6],
            JNotNull {
                reg: Reg(5),
                offset: 304
            }
        )
        || !matches!(o[86],Call1{fun,..} if code.natives.iter().any(|n| n.findex==fun && s(code,n.name)=="gl_link_program"))
        || ![167, 172]
            .iter()
            .all(|&i| matches!(o[i], CallN{fun,..} if fun==init))
        || !matches!(o[310],Call1{fun,..} if fname(code,fun)=="releaseData")
        || !matches!(o[315],Call2{dst:Reg(6),arg0:Reg(0),arg1:Reg(5),fun} if fun==set)
        || !matches!(o[316],Bool{dst:Reg(23),value} if value.0)
        || !matches!(o[317], Ret { ret: Reg(23) })
    {
        bail!("unexpected GL link or program binding");
    }
    let program = select.regs[5];
    let shader = upload.regs[2];
    let vertex = typed(code, program, "vertex", shader)?;
    let fragment = typed(code, program, "fragment", shader)?;
    let (textures, list) = field(code, shader, "textures")?;
    let (array, raw) = field(code, list, "array")?;
    let (length, int) = field(code, list, "length")?;
    let entry = upload.regs[23];
    let (location, loc) = field_of_virtual(code, entry, "u")?;
    let (kind, ty) = field_of_virtual(code, entry, "t")?;
    let void = select.regs[6];
    let uniform = native(code, "gl_uniform1i", &[loc, int], void)?;
    if !matches!(code.types[int.0], Type::I32)
        // SDL declares the native location as Null<Int> on build 27409922.
        || !matches!(code.types[loc.0],Type::Null(inner) if inner==int)
        || !matches!(code.types[void.0], Type::Void)
        || !matches!(&code.types[ty.0],Type::Enum{constructs,..} if constructs.get(11).is_some_and(|c|s(code,c.name)=="TRWTexture"))
        || !matches!(
            u[115],
            ToVirtual {
                dst: Reg(23),
                src: Reg(21)
            }
        )
        || !matches!(u[203], Field{obj:Reg(23),field,..} if field==kind)
        || !matches!(u[206],Int{ptr,..} if code.ints.get(ptr.0)==Some(&11))
        || !matches!(u[207], JNotEq { offset: 118, .. })
        || !matches!(u[331], Field{field,..} if field==vertex)
        || !matches!(u[333], Field{field,..} if field==textures)
        || !matches!(u[335], Field{field,..} if field==length)
        || !matches!(
            u[336],
            Add {
                dst: Reg(15),
                a: Reg(15),
                b: Reg(14)
            }
        )
        || !matches!(
            u[338],
            Mov {
                dst: Reg(15),
                src: Reg(14)
            }
        )
        || !matches!(u[385], Field{dst:Reg(7),obj:Reg(23),field} if field==location)
        || !matches!(u[386],Call2{fun,arg0:Reg(7),arg1:Reg(15),..} if fun==uniform)
    {
        bail!("unexpected GL texture slot mapping");
    }

    let dyn_t = upload.regs[21];
    let zero = int_const(code, 0);
    let start = int_const(code, -1);
    let rw = int_const(code, 11);
    let f = &mut code.functions[si];
    let [stage, items, buf, dyn_val, item, mode, unit, slot, i, n, index, image] = [
        shader, list, raw, dyn_t, entry, ty, loc, int, int, int, int, int,
    ]
    .map(|t| new_reg(f, t));
    let mut a = asm::Asm::new();
    a.op(f.ops[315].clone());
    a.op(Int {
        dst: slot,
        ptr: start,
    });
    a.op(Int {
        dst: image,
        ptr: rw,
    });
    // Every entry reserves a slot, even a null location or TRWTexture.
    // Fragment slots start at vertex.textures.length.
    for (field, head, done) in [(vertex, "vs", "fs_start"), (fragment, "fs", "done")] {
        a.op(Field {
            dst: stage,
            obj: Reg(5),
            field,
        });
        a.jmp(
            JNull {
                reg: stage,
                offset: 0,
            },
            done,
        );
        a.op(Field {
            dst: items,
            obj: stage,
            field: textures,
        });
        a.op(NullCheck { reg: items });
        a.op(Field {
            dst: n,
            obj: items,
            field: length,
        });
        a.op(Field {
            dst: buf,
            obj: items,
            field: array,
        });
        a.op(Int { dst: i, ptr: zero });
        a.loop_head(head);
        a.jmp(
            JSGte {
                a: i,
                b: n,
                offset: 0,
            },
            done,
        );
        a.op(GetArray {
            dst: dyn_val,
            array: buf,
            index: i,
        });
        a.op(Incr { dst: i });
        a.op(Incr { dst: slot });
        a.op(ToVirtual {
            dst: item,
            src: dyn_val,
        });
        a.op(NullCheck { reg: item });
        a.op(Field {
            dst: unit,
            obj: item,
            field: location,
        });
        a.jmp(
            JNull {
                reg: unit,
                offset: 0,
            },
            head,
        );
        a.op(Field {
            dst: mode,
            obj: item,
            field: kind,
        });
        a.op(NullCheck { reg: mode });
        a.op(EnumIndex {
            dst: index,
            value: mode,
        });
        a.jmp(
            JEq {
                a: index,
                b: image,
                offset: 0,
            },
            head,
        );
        a.call(Reg(6), uniform, &[unit, slot]);
        a.jmp(JAlways { offset: 0 }, head);
        a.label(done);
    }
    a.op(f.ops[316].clone());
    a.op(f.ops[317].clone());
    // insert_ops retargets the cache-hit jump past this entire block.
    insert_ops(f, 311, a.finish());
    code.functions[ui].ops[385..387].fill(Nop);
    eprintln!("patched GL sampler assignments at program link");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn link_only_assigns_sampler_slots() {
        if let Some(bytes) = game() {
            let mut code = read(&bytes);
            patch(&mut code).unwrap();
            assert!(write(&code) == bytes);
        }
        let Ok(bytes) = std::fs::read(r"D:\Steam\steamapps\common\Wartales\sdlboot.dat") else {
            return;
        };
        let mut code = read(&bytes);
        let driver = obj_type(&code, "h3d.impl.GlDriver").unwrap();
        let ui = fun_index(&code, method(&code, driver, "uploadBuffer").unwrap().findex).unwrap();
        let saved = std::mem::replace(&mut code.functions[ui].ops[386], Opcode::Nop);
        let before = write(&code);
        optional_perf(&mut code, "GL samplers", patch);
        assert!(write(&code) == before);
        code.functions[ui].ops[386] = saved;
        patch(&mut code).unwrap();
        let code = read(&write(&code));
        let f = method(&code, driver, "selectShader").unwrap();
        let u = &code.functions[ui];
        let end = f.ops.len() - 7;
        check_flow(f);
        check_types(&code, f, 311..end);
        assert_eq!(jump_targets(f, 6), vec![end]);
        let uniform = diag::call_of(&f.ops[end - 4]).unwrap().0;
        assert!(!calls(u, uniform));
        let set = method(&code, driver, "setProgram").unwrap().findex;
        let mut sim = Sim::new(
            &code,
            code.functions.len(),
            |c, fun, a| {
                if fun == set {
                    c.log.push(("set", a.to_vec()));
                } else {
                    assert_eq!(fun, uniform);
                    c.log.push(("uniform", a.to_vec()));
                }
                Some(V::Null)
            },
            |_, _, _| unreachable!(),
        );
        let vertex = field(&code, f.regs[5], "vertex").unwrap().0;
        let fragment = field(&code, f.regs[5], "fragment").unwrap().0;
        let (textures, list) = field(&code, u.regs[2], "textures").unwrap();
        let length = field(&code, list, "length").unwrap().0;
        let array = field(&code, list, "array").unwrap().0;
        let location = field_of_virtual(&code, u.regs[23], "u").unwrap().0;
        let kind = field_of_virtual(&code, u.regs[23], "t").unwrap().0;
        let mut stage = |slots: Vec<(V, i32)>| {
            let items = slots
                .into_iter()
                .map(|(loc, ty)| {
                    let t = sim.c.enm(ty, vec![]);
                    sim.c.obj(&[(location, loc), (kind, t)])
                })
                .collect();
            let entries = sim.c.arr(length, array, items);
            sim.c.obj(&[(textures, entries)])
        };
        let vs = stage(vec![(V::I(0), 10), (V::Null, 10), (V::I(8), 11)]);
        let fs = stage(vec![(V::I(6), 10), (V::I(3), 10)]);
        let program = sim.c.obj(&[(vertex, vs), (fragment, fs)]);
        let mut regs = vec![V::Null; f.regs.len()];
        regs[5] = program.clone();
        sim.span(f.findex, &mut regs, 311, &[end - 1]);
        assert_eq!(sim.c.log[0].0, "set");
        assert_eq!(
            sim.c.take("uniform"),
            vec![
                vec![V::I(0), V::I(0)],
                vec![V::I(6), V::I(3)],
                vec![V::I(3), V::I(4)]
            ]
        );
        sim.c.set(&program, fragment, V::Null);
        sim.span(f.findex, &mut regs, 311, &[end - 1]);
        assert_eq!(sim.c.take("uniform"), vec![vec![V::I(0), V::I(0)]]);
    }
}
