// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Two levels avoid a temporary concatenated key and embedded NULs in hbget.
// Keep Resource.load on hits: it observes loader replacement and prefab reloads.
use super::*;

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let f = diag::static_fn(code, "st.$Group", "getSystemicDef")?;
    let fi = fun_index(code, f.findex)?;
    let dispose = game_dispose_fi(code)?;
    let string = obj_type(code, "String")?;
    let map = obj_type(code, "haxe.ds.StringMap")?;
    let ctor = diag::static_fn(code, "haxe.ds.$StringMap", "__constructor__")?.findex;
    let get = method(code, map, "get")?.findex;
    let set = method(code, map, "set")?.findex;
    let prefab = obj_type(code, "hrt.prefab.Prefab")?;
    let (resource, cls) = class_global(code, "hrt.prefab.Resource")?;
    let load = method(code, obj_type(code, "hrt.prefab.Resource")?, "load")?.findex;
    let (version, int) = field(code, cls, "CACHE_VERSION")?;
    let o = &f.ops;
    if f.regs.len() != 21
        || o.len() != 50
        || sig(code, f.findex)? != (vec![string, string], prefab)
        || f.regs[7] != prefab
        || f.regs[18] != cls
        || !matches!(code.types[int.0], hlbc::types::Type::I32)
        || !matches!(code.types[f.regs[8].0], hlbc::types::Type::Void)
        || sig(code, get)? != (vec![map, string], f.regs[14])
        || sig(code, set)? != (vec![map, string, f.regs[14]], f.regs[8])
        || !matches!(o[19], SetEnumField { src: Reg(1), .. })
        || !matches!(o[37..45],[Call0{dst:Reg(16),..},NullCheck{reg:Reg(16)},GetGlobal{dst:Reg(17),..},
             GetGlobal{dst:Reg(18),global},Call3{dst:Reg(15),arg0:Reg(16),arg1:Reg(17),arg2:Reg(18),..},
             SafeCast{dst:Reg(19),src:Reg(15)},NullCheck{reg:Reg(19)},Call1{dst:Reg(7),fun,arg0:Reg(19)}] if global==resource && fun==load)
        || !matches!(
            o[47],
            Call3 {
                arg2: Reg(0),
                dst: Reg(7),
                ..
            }
        )
        || !matches!(o[48], CallClosure { dst: Reg(7), .. })
        || !matches!(o[49], Ret { ret: Reg(7) })
        || (0..50).any(|i| jump_targets(f, i).iter().any(|&j| j >= 37))
    {
        bail!("unexpected systemic prefab lookup")
    }
    let cache = add_global(code, map);
    let root = add_global(code, prefab);
    let epoch = add_global(code, int);
    let f = &mut code.functions[fi];
    let all = new_reg(f, map);
    let region = new_reg(f, map);
    let src = new_reg(f, prefab);
    let old = new_reg(f, prefab);
    let now = new_reg(f, int);
    let prev = new_reg(f, int);
    let mut a = asm::Asm::new();
    for op in &f.ops[37..45] {
        a.op(op.clone())
    }
    a.op(Mov {
        dst: src,
        src: Reg(7),
    });
    a.op(Null { dst: region });
    for reg in [Reg(0), Reg(1)] {
        a.jmp(JNull { reg, offset: 0 }, "scan");
    }
    a.op(Field {
        dst: now,
        obj: Reg(18),
        field: version,
    });
    a.op(GetGlobal {
        dst: all,
        global: cache,
    });
    a.jmp(
        JNull {
            reg: all,
            offset: 0,
        },
        "reset",
    );
    a.op(GetGlobal {
        dst: prev,
        global: epoch,
    });
    a.jmp(
        JNotEq {
            a: prev,
            b: now,
            offset: 0,
        },
        "reset",
    );
    a.op(GetGlobal {
        dst: old,
        global: root,
    });
    a.jmp(
        JEq {
            a: src,
            b: old,
            offset: 0,
        },
        "lookup",
    );
    a.label("reset");
    a.op(New { dst: all });
    a.call(Reg(8), ctor, &[all]);
    a.op(SetGlobal {
        global: cache,
        src: all,
    });
    a.op(SetGlobal { global: root, src });
    a.op(SetGlobal {
        global: epoch,
        src: now,
    });
    a.label("lookup");
    a.call(Reg(14), get, &[all, Reg(0)]);
    a.op(UnsafeCast {
        dst: region,
        src: Reg(14),
    });
    a.jmp(
        JNotNull {
            reg: region,
            offset: 0,
        },
        "find",
    );
    a.op(New { dst: region });
    a.call(Reg(8), ctor, &[region]);
    a.call(Reg(8), set, &[all, Reg(0), region]);
    a.jmp(JAlways { offset: 0 }, "scan");
    a.label("find");
    a.call(Reg(14), get, &[region, Reg(1)]);
    a.jmp(
        JNull {
            reg: Reg(14),
            offset: 0,
        },
        "scan",
    );
    a.op(UnsafeCast {
        dst: Reg(7),
        src: Reg(14),
    });
    a.op(Ret { ret: Reg(7) });
    a.label("scan");
    // A miss still performs the original recursive search. Do not cache null.
    f.ops[37..44].fill(Nop);
    f.ops[44] = Mov { dst: Reg(7), src };
    insert_ops(
        f,
        49,
        vec![
            JNull {
                reg: region,
                offset: 2,
            },
            JNull {
                reg: Reg(7),
                offset: 1,
            },
            Call3 {
                dst: Reg(8),
                fun: set,
                arg0: region,
                arg1: Reg(1),
                arg2: Reg(7),
            },
        ],
    );
    insert_ops(f, 0, a.finish());
    forget_on_game_dispose(code, dispose, &[cache, root]);
    eprintln!("patched Group systemic definitions by prefab, version, region and id");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};
    #[test]
    fn keys_and_resource_changes() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let fi = fun_index(
                &code,
                diag::static_fn(&code, "st.$Group", "getSystemicDef")
                    .unwrap()
                    .findex,
            )
            .unwrap();
            let saved = std::mem::replace(&mut code.functions[fi].ops[47], Opcode::Nop);
            let before = write(&code);
            optional_perf(&mut code, "systemic", patch);
            assert!(before == write(&code));
            code.functions[fi].ops[47] = saved;
            patch(&mut code).unwrap();
            let code = read(&write(&code));
            let f = &code.functions[fi];
            let scan = f.ops.len() - 53;
            check_flow(f);
            check_types(&code, f, 0..scan);
            check_types(&code, f, scan + 49..f.ops.len());
            let (resource, cls) = class_global(&code, "hrt.prefab.Resource").unwrap();
            let version = field(&code, cls, "CACHE_VERSION").unwrap().0;
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |c, fun, a| {
                    Some(match fname(&code, fun) {
                        "get_loader" | "loadCache" => V::I(1),
                        "load" => c.map("state", "root"),
                        "__constructor__" => V::Null,
                        "get" => c.key_get(&a[0], &format!("{:?}", a[1])),
                        "set" => {
                            c.key_set(&a[0], format!("{:?}", a[1]), a[2].clone());
                            V::Null
                        }
                        n => panic!("unexpected call {n}"),
                    })
                },
                |_, _, _| unreachable!(),
            );
            let obj = sim.c.obj(&[]);
            sim.c.globals.insert(resource.0, obj.clone());
            for (region, id, v, root, hit) in [
                ("ab", "c", 1, 1, false),
                ("a", "bc", 1, 1, false),
                ("ab", "c", 1, 1, true),
                ("ab", "d", 1, 1, false),
                ("ab", "c", 2, 1, false),
                ("ab", "c", 2, 1, true),
                ("ab", "c", 2, 2, false),
                ("ab", "c", 2, 2, true),
            ] {
                sim.c.set(&obj, version, V::I(v));
                sim.c.put("state", "root", V::I(root));
                let mut r = vec![V::Null; f.regs.len()];
                r[0] = V::S(region.into());
                r[1] = V::S(id.into());
                let result = V::S(format!("{region}/{id}/{v}/{root}"));
                let stop = sim.span(f.findex, &mut r, 0, &[scan - 1, scan]);
                assert_eq!(stop == scan - 1, hit);
                if hit {
                    assert_eq!(r[7], result)
                } else {
                    r[7] = result;
                    sim.span(f.findex, &mut r, scan + 49, &[scan + 52]);
                }
            }
        }
    }
}
