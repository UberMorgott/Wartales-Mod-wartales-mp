// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// A fresh Style has no resources, so its indexOf check always invalidates
// BaseUI's shared sheet. Key the existing reuse branch by Resource identity.
// The new global holds no UI or Style reference.

use super::*;

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    use Opcode::*;
    let ui = obj_type(code, "ui.BaseUI")?;
    let (base, cls) = class_global(code, "ui.BaseUI")?;
    let (style, st) = field(code, ui, "style")?;
    let (data, css) = field(code, st, "data")?;
    let resources = field(code, st, "resources")?.0;
    let (shared, shared_t) = field(code, cls, "CSS_DATA")?;
    let resource = obj_type(code, "hxd.res.Resource")?;
    let loader = method(code, obj_type(code, "hxd.res.Loader")?, "loadCache")?.findex;
    let load = method(code, st, "load")?.findex;
    let fonts = method(code, ui, "reloadFonts")?.findex;
    let f = method(code, ui, "loadStyle")?;
    let fi = fun_index(code, f.findex)?;
    let dispose = game_dispose_fi(code)?;
    let o = &f.ops;
    // Bind the original allocation, three language arms, invalidation and
    // reuse exits together. Reject drift before editing either function.
    if shared_t != css
        || o.len() != 283
        || f.regs.len() <= 16
        || (f.regs[1], f.regs[2], f.regs[4], f.regs[12], f.regs[16])
            != (st, css, resource, resource, cls)
        || !matches!(o[0], GetThis {dst:Reg(1),field} if field == style)
        || !matches!(o[1], NullCheck { reg: Reg(1) })
        || !matches!(o[2], New { dst: Reg(2) })
        || !matches!(o[3], Call1 { arg0: Reg(2), .. })
        || !matches!(o[4], SetField {obj:Reg(1),field,src:Reg(2)} if field == data)
        || o[5..30]
            .iter()
            .any(|op| matches!(coop_spectate::dst_of(op), Some(Reg(1 | 2 | 12))))
        || o[30..270]
            .iter()
            .any(|op| coop_spectate::dst_of(op) == Some(Reg(4)))
        || ![13, 23, 29]
            .iter()
            .all(|&i| matches!(o[i], Call3 {dst:Reg(4),fun,..} if fun == loader))
        || !matches!(o[32], Field {field,..} if field == resources)
        || !matches!(o[35], Call3 { arg1: Reg(4), .. })
        || !matches!(o[37], JNotEq { offset: 19, .. })
        || !matches!(o[48], SetField {obj:Reg(16),field,src:Reg(2)} if field == shared)
        || !matches!(o[49], GetThis {dst:Reg(1),field} if field == style)
        || !matches!(o[56], SetField {obj:Reg(1),field,..} if field == resources)
        || !matches!(o[57], GetGlobal {dst:Reg(16),global} if global == base)
        || !matches!(o[58], Field {dst:Reg(2),obj:Reg(16),field} if field == shared)
        || !matches!(
            o[59],
            JNotNull {
                reg: Reg(2),
                offset: 211
            }
        )
        || !matches!(o[65], Call4 {fun,arg1:Reg(4),..} if fun == load)
        || !matches!(o[70], SetField {obj:Reg(16),field,src:Reg(2)} if field == shared)
        || !matches!(o[270], JAlways { offset: 10 })
        || !matches!(o[275], SetField {obj:Reg(1),field,src:Reg(2)} if field == data)
        || !matches!(o[280], Call2 { arg1: Reg(4), .. })
        || !matches!(o[281], Call1 {fun,arg0:Reg(0),..} if fun == fonts)
    {
        bail!("unexpected BaseUI.loadStyle cache layout");
    }

    let key = add_global(code, resource);
    let f = &mut code.functions[fi];
    let o = &mut f.ops;
    // Delay the fresh CssData allocation until a miss. The loader arms
    // preserve r1 (style), r2 (shared sheet) and r12 (previous resource).
    for i in 0..3 {
        o.swap(2 + i, 35 + i);
    }
    o[2] = o[57].clone();
    o[3] = o[58].clone();
    o[4] = GetGlobal {
        dst: Reg(12),
        global: key,
    };
    o[30] = JNull {
        reg: Reg(2),
        offset: 2,
    };
    o[31] = JNull {
        reg: Reg(12),
        offset: 1,
    };
    // Reset this Style's resource list even on hits: setLang can revisit
    // the same instance. Vanilla then assigns data, pushes once and reloads fonts.
    o[32] = JEq {
        a: Reg(12),
        b: Reg(4),
        offset: 16,
    };
    o[33] = Null { dst: Reg(12) };
    o[34] = SetGlobal {
        global: key,
        src: Reg(12),
    };
    // A thrown parse or font-definition load must never publish a partial hit.
    let done = std::mem::replace(
        &mut o[270],
        SetGlobal {
            global: key,
            src: Reg(4),
        },
    );
    insert_ops(f, 271, vec![done]);
    forget_on_game_dispose(code, dispose, &[key]);
    eprintln!("patched BaseUI.loadStyle: reuse CSS_DATA by resource");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};

    #[test]
    fn style_reuse_and_invalidation() {
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let ui = obj_type(&code, "ui.BaseUI").unwrap();
            let id = method(&code, ui, "loadStyle").unwrap().findex;
            let fi = fun_index(&code, id).unwrap();
            let saved = std::mem::replace(&mut code.functions[fi].ops[275], Opcode::Nop);
            let before = write(&code);
            optional_perf(&mut code, "CSS cache", patch);
            assert!(before == write(&code));
            code.functions[fi].ops[275] = saved;
            patch(&mut code).unwrap();
            let code = read(&write(&code));
            let f = &code.functions[fi];
            check_flow(f);
            check_types(&code, f, 0..5);
            check_types(&code, f, 30..38);
            check_types(&code, f, 270..272);
            let (base, cls) = class_global(&code, "ui.BaseUI").unwrap();
            let (style, st) = field(&code, ui, "style").unwrap();
            let data = field(&code, st, "data").unwrap().0;
            let resources = field(&code, st, "resources").unwrap().0;
            let rules = field(&code, f.regs[2], "rules").unwrap().0;
            let length = field(&code, f.regs[11], "length").unwrap().0;
            let lang = field(&code, f.regs[6], "LANG").unwrap().0;
            let Opcode::GetGlobal { global: main, .. } = f.ops[5] else {
                panic!()
            };
            let call = |i: usize| diag::call_of(&f.ops[i]).unwrap().0;
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |c, fun, a| {
                    Some(if fun == call(9) || fun == call(53) {
                        c.obj(&[])
                    } else if fun == call(13) {
                        let V::S(path) = &a[1] else { panic!() };
                        c.map("loader", path)
                    } else if fun == call(55) {
                        a[0].clone()
                    } else if fun == call(36) {
                        let empty = c.obj(&[(length, V::I(0))]);
                        c.set(&a[0], rules, empty);
                        V::Null
                    } else if fun == call(39) {
                        V::Null
                    } else if fun == call(65) {
                        c.log.push(("parse", vec![a[1].clone()]));
                        let list = c.get(&a[0], resources);
                        c.key_set(&list, "sheet".into(), a[1].clone());
                        V::Null
                    } else if fun == call(281) {
                        assert_eq!(c.key_get(&a[0], "sheet"), V::Null);
                        c.key_set(&a[0], "sheet".into(), a[1].clone());
                        V::I(1)
                    } else if fun == call(282) {
                        c.log.push(("fonts", a.to_vec()));
                        V::Null
                    } else {
                        panic!("unexpected call {fun:?}")
                    })
                },
                |_, _, _| unreachable!(),
            );
            let globals = sim.c.obj(&[]);
            let app = sim.c.obj(&[]);
            sim.c.globals.insert(base.0, globals.clone());
            sim.c.globals.insert(main.0, app.clone());
            let defs = ["DEFAULT_FONTS_DEF", "DIALOG_FONTS_DEF", "CSS_DATA"]
                .map(|n| field(&code, cls, n).unwrap().0);
            let mut prev = [V::Null, V::Null, V::Null];
            let mut instance = sim.c.obj(&[]);
            for (locale, path, fresh_ui, replace, miss) in [
                ("en", "ui/style.css", true, true, true),
                ("en", "ui/style.css", true, false, false),
                ("fr", "ui/style.css", false, false, false),
                ("zh", "ui/style_cjk.css", false, true, true),
                ("zh", "ui/style_cjk.css", true, false, false),
                ("ko", "ui/style_ko.css", false, true, true),
                ("ko", "ui/style_ko.css", false, true, true),
                ("en", "ui/style.css", false, false, true),
            ] {
                if replace {
                    let res = sim.c.obj(&[]);
                    sim.c.put("loader", path, res);
                }
                if fresh_ui {
                    let sheet = sim.c.obj(&[]);
                    instance = sim.c.obj(&[(style, sheet)]);
                }
                sim.c.set(&app, lang, V::S(locale.into()));
                sim.run(id, vec![instance.clone()]);
                let sheet = sim.c.get(&instance, style);
                let list = sim.c.get(&sheet, resources);
                let res = sim.c.map("loader", path);
                assert_eq!(sim.c.key_get(&list, "sheet"), res);
                assert_eq!(sim.c.take("parse").len(), usize::from(miss), "{locale}");
                assert_eq!(sim.c.take("fonts").len(), 1);
                let now = defs.map(|k| sim.c.get(&globals, k));
                assert_eq!(sim.c.get(&sheet, data), now[2]);
                for (a, b) in now.iter().zip(&prev) {
                    assert_eq!(a != b, miss);
                }
                prev = now;
            }
            let dispose = &code.functions[game_dispose_fi(&code).unwrap()];
            sim.span(
                dispose.findex,
                &mut vec![V::Null; dispose.regs.len()],
                0,
                &[2],
            );
            sim.run(id, vec![instance]);
            assert_eq!(sim.c.take("parse").len(), 1);
        }
    }
}
