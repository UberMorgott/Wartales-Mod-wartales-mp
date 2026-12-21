// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
use super::*;

pub(crate) fn fx_trails_skip(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let fx = obj_type(code, "hrt.prefab.fx.FXAnimation")?;
    let (trails, arr) = field(code, fx, "trails")?;
    let len = field(code, arr, "length")?.0;
    let site = |name, at: usize, end: usize| -> Result<_> {
        let f = method(code, fx, name)?;
        let o = &f.ops;
        if o.len() <= end
            || !matches!(o[at..at+13],
            [GetThis{dst,field:fl},JNull{reg,offset:2},Mov{dst:list,src},JAlways{offset:5},
             Int{ptr,..},Type{..},Call2{fun,..},UnsafeCast{..},Call1{dst:empty,..},Label,
             NullCheck{reg:checked},Field{obj,field,dst:size},JSGte{b,..}]
             if fl==trails && dst==reg && src==reg && list==empty && checked==list && obj==list
             && field==len && b==size && code.ints.get(ptr.0)==Some(&0)
             && code.natives.iter().any(|n| n.findex==fun && s(code,n.name)=="alloc_array"))
            || jump_targets(f, at + 12) != [end]
            || jump_targets(f, end - 1) != [at + 9]
            || (0..o.len()).any(|i| {
                i != at + 1
                    && jump_targets(f, i)
                        .iter()
                        .any(|j| (at + 2..at + 9).contains(j))
            })
        {
            bail!("{name}: unexpected trail loop")
        }
        Ok((fun_index(code, f.findex)?, at + 1, (end - at - 2) as i32))
    };
    let sites = [
        site("syncRec", 261, 286)?,
        site("setTimeInternal", 182, 211)?,
    ];
    for (fi, i, to) in sites {
        let ops = &mut code.functions[fi].ops;
        if let JNull { offset, .. } = &mut ops[i] {
            *offset = to
        }
        // Fall through from Mov to Label. Keeping JAlways would leave an
        // unreachable second definition of the loop array at the SSA join.
        ops[i + 2..i + 8].fill(Nop);
    }
    eprintln!("patched FXAnimation null trails");
    Ok(())
}

pub(crate) fn wait_alive(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let t = obj_type(code, "st.Controller")?;
    let (queue, arr) = field(code, t, "waitGameAlive")?;
    let length = field(code, arr, "length")?.0;
    let f = method(code, t, "update")?;
    let fi = fun_index(code, f.findex)?;
    // The co-op barrier adds barrierTick(this) before the vanilla update.
    let start = match f.ops.as_slice() {
        [Call1 { arg0: Reg(0), .. }, rest @ ..] if rest.len() == 27 => 1,
        ops if ops.len() == 27 => 0,
        _ => bail!("unexpected Controller.update entry"),
    };
    let o = &f.ops[start..];
    if !matches!(o[2], JTrue { offset: 23, .. })
        || !matches!(o[3],GetThis{dst:Reg(4),field} if field==queue)
        || !matches!(o[9],SetThis{field,..} if field==queue)
        || !matches!(o[11..15],[NullCheck{reg:Reg(4)},Field{obj:Reg(4),dst,field},Int{dst:zero,ptr},JSGte{a,b,offset:8}]
           if field==length && a==zero && b==dst && code.ints.get(ptr.0)==Some(&0))
        || !matches!(o[24],Call2{fun,arg0:Reg(4),..} if fname(code,fun)=="concat")
        || !matches!(o[25],SetThis{field,..} if field==queue)
        || !matches!(o[26], Ret { .. })
    {
        bail!("unexpected Controller.update queue")
    }
    // Reuse the vanilla empty test before replacing the queue. Nonempty queues
    // still detach, dispatch, and merge re-entrant additions in vanilla order.
    let mut guard = o[11..15].to_vec();
    if let JSGte { offset, .. } = &mut guard[3] {
        *offset = 22
    }
    insert_ops(&mut code.functions[fi], start + 4, guard);
    eprintln!("patched empty waitGameAlive queue");
    Ok(())
}

pub(crate) fn mounts(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let (group, cls) = class_global(code, "st.Group")?;
    let (mounts, map) = field(code, cls, "cachedMounts")?;
    let clear = method(code, map, "clear")?.findex;
    let f = method(
        code,
        obj_type(code, "st.player.Simulation")?,
        "regularUpdate",
    )?;
    let fi = fun_index(code, f.findex)?;
    if map != obj_type(code, "haxe.ds.StringMap")?
        || !matches!(f.ops.get(..4),Some([New{dst:Reg(2)},Call1{dst:Reg(3),arg0:Reg(2),..},
          GetGlobal{dst:Reg(4),global},SetField{obj:Reg(4),field,src:Reg(2)}]) if *global==group && *field==mounts)
        || f.regs.get(2) != Some(&map)
        || f.regs.get(4) != Some(&cls)
        || sig(code, clear)? != (vec![map], f.regs[3])
    {
        bail!("unexpected mount reset")
    }
    let guard = vec![
        f.ops[2].clone(),
        Field {
            dst: Reg(2),
            obj: Reg(4),
            field: mounts,
        },
        JNull {
            reg: Reg(2),
            offset: 2,
        },
        Call1 {
            dst: Reg(3),
            fun: clear,
            arg0: Reg(2),
        },
        JAlways { offset: 4 },
    ];
    insert_ops(&mut code.functions[fi], 0, guard);
    eprintln!("patched Simulation mount map reuse");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};
    #[test]
    fn empty_paths_keep_live_work() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let fx = obj_type(&code, "hrt.prefab.fx.FXAnimation").unwrap();
            let id = method(&code, fx, "setTimeInternal").unwrap().findex;
            let fi = fun_index(&code, id).unwrap();
            let orig = std::mem::replace(&mut code.functions[fi].ops[194], Opcode::Nop);
            let before = write(&code);
            optional_perf(&mut code, "trails", fx_trails_skip);
            assert!(before == write(&code));
            code.functions[fi].ops[194] = orig;
            fx_trails_skip(&mut code).unwrap();
            barrier::patch_barrier(&mut code);
            wait_alive(&mut code).unwrap();
            mounts(&mut code).unwrap();
            let code = read(&write(&code));
            let (group, cls) = class_global(&code, "st.Group").unwrap();
            let (mount, map) = field(&code, cls, "cachedMounts").unwrap();
            let clear = method(&code, map, "clear").unwrap().findex;
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |c, fun, a| {
                    if fun == clear {
                        c.log.push(("clear", a.to_vec()));
                    } else {
                        assert_eq!(fname(&code, fun), "update");
                        c.log.push(("update", a.to_vec()));
                    }
                    Some(V::Null)
                },
                |_, _, _| unreachable!(),
            );
            let (trails, array) = field(&code, fx, "trails").unwrap();
            let len = field(&code, array, "length").unwrap().0;
            let raw = field(&code, array, "array").unwrap().0;
            for (name, at, end) in [("syncRec", 261, 286), ("setTimeInternal", 182, 211)] {
                let f = method(&code, fx, name).unwrap();
                check_flow(f);
                assert!(unreachable_ops(f).is_empty());
                let item = sim.c.obj(&[]);
                let scale = field(
                    &code,
                    obj_type(&code, "hrt.prefab.l3d.TrailObj").unwrap(),
                    "timeScale",
                )
                .unwrap()
                .0;
                for (v, live) in [
                    (V::Null, false),
                    (sim.c.arr(len, raw, vec![]), false),
                    (sim.c.arr(len, raw, vec![item.clone()]), true),
                ] {
                    let mut r = vec![V::Null; f.regs.len()];
                    r[0] = sim.c.obj(&[(trails, v)]);
                    r[2] = V::F(0.25);
                    let before = sim.c.heap.len();
                    sim.span(f.findex, &mut r, at - 1, &[end]);
                    assert_eq!(sim.c.heap.len(), before);
                    if name == "syncRec" {
                        assert_eq!(
                            sim.c.get(&item, scale),
                            if live { V::F(0.0) } else { V::Null }
                        );
                    } else {
                        let calls = sim.c.take("update");
                        assert_eq!(calls.len(), usize::from(live));
                        if live {
                            assert_eq!(calls[0], [item.clone(), V::F(0.25)]);
                        }
                    }
                }
            }
            let ctrl = obj_type(&code, "st.Controller").unwrap();
            let (q, arr) = field(&code, ctrl, "waitGameAlive").unwrap();
            let length = field(&code, arr, "length").unwrap().0;
            let f = method(&code, ctrl, "update").unwrap();
            check_flow(f);
            assert!(matches!(f.ops[0], Opcode::Call1 { arg0: Reg(0), .. }));
            check_types(&code, f, 5..9);
            for (count, want) in [(0, 31), (1, 9)] {
                let list = sim.c.obj(&[(length, V::I(count))]);
                let mut r = vec![V::Null; f.regs.len()];
                r[0] = sim.c.obj(&[(q, list.clone())]);
                assert_eq!(sim.span(f.findex, &mut r, 4, &[9, 31]), want);
                assert_eq!(sim.c.get(&r[0], q), list);
            }
            let f = method(
                &code,
                obj_type(&code, "st.player.Simulation").unwrap(),
                "regularUpdate",
            )
            .unwrap();
            check_flow(f);
            check_types(&code, f, 0..5);
            for (v, want) in [(V::Null, 5), (sim.c.obj(&[]), 9)] {
                let state = sim.c.obj(&[(mount, v.clone())]);
                sim.c.globals.insert(group.0, state);
                assert_eq!(
                    sim.span(f.findex, &mut vec![V::Null; f.regs.len()], 0, &[5, 9]),
                    want
                );
                let calls = sim.c.take("clear");
                if want == 9 {
                    assert_eq!(calls, vec![vec![v]])
                } else {
                    assert!(calls.is_empty())
                }
            }
        }
    }
}
