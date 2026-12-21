// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Keep GC.clear's fresh entities array so GC.update can re-enable collection.
// Only the two controller fades may reuse the vanilla gc(false) cooldown.
// Game construction, the title screen and battle camera still force collection.

use super::*;
use hlbc::types::ValBool;

fn site(code: &Bytecode, name: &str, clear: RefFun) -> Result<(usize, usize)> {
    let sync = method(code, obj_type(code, "st.Controller")?, name)?;
    let fade = method(code, obj_type(code, "Game")?, "fadeIn")?;
    let fi = diag::closure_passed_to(code, fun_index(code, sync.findex)?, fade.findex)?;
    // Diagnostic probes may precede the call.
    let mut calls = code.functions[fi]
        .ops
        .iter()
        .enumerate()
        .filter(|(_, op)| matches!(op, Opcode::Call0 { fun, .. } if *fun == clear));
    let (at, _) = calls
        .next()
        .with_context(|| format!("{name}: missing GC.clear"))?;
    if calls.next().is_some() {
        bail!("{name}: multiple GC.clear calls");
    }
    Ok((fi, at))
}

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    let clear = diag::static_fn(code, "lib.$GC", "clear")?;
    let gc = diag::static_fn(code, "lib.$GC", "gc")?;
    let (global, cls) = class_global(code, "lib.GC")?;
    let entities = field(code, cls, "entities")?.0;
    let cooldown = field(code, cls, "GC_COOLDOWN")?.0;
    let [Opcode::Int { ptr, .. }, Opcode::Type { .. }, Opcode::Call2 { .. }, Opcode::UnsafeCast { .. }, Opcode::Call1 { dst: arr, .. }, Opcode::GetGlobal {
        dst: base,
        global: g,
    }, Opcode::SetField {
        obj,
        field: fld,
        src,
    }, Opcode::Bool {
        dst,
        value: ValBool(true),
    }, Opcode::Call1 { fun, arg0, .. }, Opcode::Ret { .. }] = clear.ops.as_slice()
    else {
        bail!("unexpected GC.clear body");
    };
    if code.ints.get(ptr.0) != Some(&0)
        || *g != global
        || base != obj
        || *fld != entities
        || arr != src
        || dst != arg0
        || *fun != gc.findex
        || !matches!(
            gc.ops.get(3),
            Some(Opcode::JTrue {
                cond: Reg(0),
                offset: 8
            })
        )
        || !matches!(gc.ops.get(9..12), Some([Opcode::Field { dst, field, .. },
            Opcode::JNotLt { b, offset: 1, .. }, Opcode::Ret { .. }])
            if *field == cooldown && dst == b)
    {
        bail!("unexpected GC.clear or cooldown");
    }
    let enter = site(code, "syncEnterMode", clear.findex)?;
    let leave = site(code, "syncLeaveMode", clear.findex)?;
    if enter.0 == leave.0 {
        bail!("shared mode fade");
    }

    let mut soft = clear.clone();
    soft.findex = next_findex(code)?;
    soft.name = RefString(0);
    soft.parent = None;
    soft.ops[7] = Opcode::Bool {
        dst: *dst,
        value: ValBool(false),
    };
    let target = soft.findex;
    code.functions.push(soft);
    for (fi, at) in [enter, leave] {
        let Opcode::Call0 { fun, .. } = &mut code.functions[fi].ops[at] else {
            unreachable!()
        };
        *fun = target;
    }
    eprintln!("patched transition GC: syncEnterMode and syncLeaveMode use GC.gc(false)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn mode_fades_obey_cooldown_and_release_entities() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&bytes);
            let clear = diag::static_fn(&code, "lib.$GC", "clear").unwrap().findex;
            let leave = site(&code, "syncLeaveMode", clear).unwrap();
            let saved = code.functions[leave.0].ops[leave.1].clone();
            code.functions[leave.0].ops[leave.1] = Opcode::Nop;
            let before = write(&code);
            optional_perf(&mut code, "transition GC", patch);
            assert!(
                write(&code) == before,
                "missing leave site must roll back both edits"
            );
            code.functions[leave.0].ops[leave.1] = saved;
            patch(&mut code).unwrap();
            let code = read(&write(&code));
            let soft = code.functions.last().unwrap();
            check_types(&code, soft, 0..soft.ops.len());
            for name in ["syncEnterMode", "syncLeaveMode"] {
                site(&code, name, soft.findex).unwrap();
            }
            let (global, cls) = class_global(&code, "lib.GC").unwrap();
            let fld = |name| field(&code, cls, name).unwrap().0;
            let len = field(&code, soft.regs[0], "length").unwrap().0;
            let Opcode::Call1 { fun: wrap, .. } = soft.ops[4] else {
                panic!()
            };
            let update = diag::static_fn(&code, "lib.$GC", "update").unwrap();
            for (func, elapsed, collect) in [
                (soft.findex, 29., false),
                (soft.findex, 30., true),
                (clear, 1., true),
            ] {
                let mut sim = Sim::new(
                    &code,
                    0,
                    |c, f, args| {
                        if f == wrap {
                            return Some(c.obj(&[(len, V::I(0))]));
                        }
                        let n = code.natives.iter().find(|n| n.findex == f)?;
                        match s(&code, n.name) {
                            "sys_time" => return Some(V::F(100. + elapsed)),
                            "alloc_array" => assert_eq!(args[1], V::I(0)),
                            "gc_major" => c.log.push(("major", vec![])),
                            "gc_enable" => c.log.push(("enable", args.to_vec())),
                            _ => panic!("unexpected native"),
                        }
                        Some(V::Null)
                    },
                    |_, _, _| unreachable!(),
                );
                let state = sim.c.obj(&[
                    (fld("enabled"), V::B(true)),
                    (fld("GC_COOLDOWN"), V::F(30.)),
                    (fld("MAX_DISABLE_TIMER"), V::F(45.)),
                    (fld("lastGC"), V::F(100.)),
                ]);
                sim.c.globals.insert(global.0, state.clone());
                sim.run(func, vec![]);
                assert_eq!(sim.c.take("major").len(), usize::from(collect));
                assert_eq!(sim.c.get(&state, fld("nextGC")), V::F(-1.));
                sim.run(update.findex, vec![]);
                assert_eq!(sim.c.take("enable"), vec![vec![V::B(true)]]);
            }
        }
    }
}
