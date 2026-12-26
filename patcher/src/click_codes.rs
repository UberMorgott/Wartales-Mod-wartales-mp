//! Use the game's LobbyCodeBox for both punch.rs and master/route.rs replies.
//! Its codeContainer already owns the hover tip, clipboard click and code_copied.
use super::*;
use crate::asm::Asm;
use crate::diag::static_fn;
use crate::job_xp::{const_str, str_global};
use Opcode::*;

const FILTER: &str = r"\[([A-Za-z0-9_]+)\]|[\s-]+";
const REPLY: &str = r" this reply code: ([0-9A-HJKMNP-TV-Z]{13})\.";

pub(crate) fn patch(code: &mut Bytecode) -> Result<()> {
    let st = obj_type(code, "String")?;
    let title = obj_type(code, "ui.win.TitleScreen")?;
    let open = fun_index(code, method(code, title, "joinWithCode2")?.findex)?;
    let f = &code.functions[open];
    // InputText.onChange truncates *before* formatText. Leave the existing
    // post-filter substr cap (32 in the mod), including for Ctrl+V.
    let (at, len) = f
        .ops
        .windows(2)
        .enumerate()
        .find_map(|(i, w)| match w {
            [ToDyn { dst, .. }, SetField { obj, field, src }]
                if dst == src
                    && field_of_virtual(code, f.regs[obj.0 as usize], "maxLen")
                        .ok()?
                        .0
                        == *field =>
            {
                Some((i, *dst))
            }
            _ => None,
        })
        .context("join maxLen")?;
    let fmt = f
        .ops
        .windows(2)
        .find_map(|w| match w {
            [StaticClosure { dst, fun }, SetField { obj, field, src }]
                if dst == src
                    && field_of_virtual(code, f.regs[obj.0 as usize], "formatText")
                        .ok()?
                        .0
                        == *field =>
            {
                Some(*fun)
            }
            _ => None,
        })
        .context("join formatText")?;
    let fmt = fun_index(code, fmt)?;
    let (pat, reg) = code.functions[fmt]
        .ops
        .iter()
        .enumerate()
        .find_map(|(i, op)| match op {
            GetGlobal { dst, global }
                if const_str(code, *global) == Some(r"\[([A-Za-z0-9_]+)\]") =>
            {
                Some((i, *dst))
            }
            _ => None,
        })
        .context("join filter")?;

    let msg = fun_index(
        code,
        static_fn(code, "ui.win.$TitleScreen", "message")?.findex,
    )?;
    let confirm = obj_type(code, "ui.win.Confirm")?;
    let ctor = method(code, confirm, "__constructor__")?.findex;
    let (at_dialog, dialog, v) = code.functions[msg]
        .ops
        .iter()
        .enumerate()
        .find_map(|(i, op)| match op {
            CallN { fun, args, dst } if *fun == ctor && args.get(1) == Some(&Reg(0)) => {
                Some((i, args[0], *dst))
            }
            _ => None,
        })
        .context("join Confirm")?;
    let bx = obj_type(code, "ui.comp.LobbyCodeBox")?;
    let new_box = method(code, bx, "__constructor__")?.findex;
    let set = method(code, bx, "setCode")?.findex;
    let obj = obj_type(code, "h2d.Object")?;
    // Calling Object.addChildAt directly skips Flow.properties and reflow.
    let flow = obj_type(code, "h2d.Flow")?;
    if !is_sub(code, confirm, flow) {
        bail!("Confirm is not a Flow");
    }
    let add = method(code, flow, "addChildAt")?.findex;
    let re = obj_type(code, "EReg")?;
    let new_re = method(code, re, "__constructor__")?.findex;
    let test = method(code, re, "match")?.findex;
    let matched = method(code, re, "matched")?.findex;
    let replace = method(code, re, "replace")?.findex;
    let bool_t = sig(code, test)?.1;
    let int_t = sig(code, matched)?.0[1];
    let filter = str_global(code, st, FILTER);
    let pattern = str_global(code, st, REPLY);
    let empty = str_global(code, st, "");
    let below = str_global(code, st, " the reply code below.");
    let one = int_const(code, 1);
    code.functions[open].ops[at] = Null { dst: len };
    code.functions[fmt].ops[pat] = GetGlobal {
        dst: reg,
        global: filter,
    };
    let f = &mut code.functions[msg];
    let text = Reg(0);
    let rx = new_reg(f, re);
    let lit = new_reg(f, st);
    let reply = new_reg(f, st);
    let found = new_reg(f, bool_t);
    let pos = new_reg(f, int_t);
    let widget = new_reg(f, bx);
    let parent = new_reg(f, obj);
    let mut a = Asm::new();
    a.op(Null { dst: reply });
    a.jmp(
        JNull {
            reg: text,
            offset: 0,
        },
        "show",
    );
    a.op(New { dst: rx });
    a.op(GetGlobal {
        dst: lit,
        global: pattern,
    });
    a.op(GetGlobal {
        dst: reply,
        global: empty,
    });
    a.call(v, new_re, &[rx, lit, reply]);
    a.op(Null { dst: reply });
    a.call(found, test, &[rx, text]);
    a.jmp(
        JFalse {
            cond: found,
            offset: 0,
        },
        "show",
    );
    a.op(Int { dst: pos, ptr: one });
    a.call(reply, matched, &[rx, pos]);
    a.op(GetGlobal {
        dst: lit,
        global: below,
    });
    a.call(text, replace, &[rx, text, lit]);
    a.label("show");
    let mut b = Asm::new();
    b.jmp(
        JNull {
            reg: reply,
            offset: 0,
        },
        "done",
    );
    b.op(New { dst: widget });
    b.op(Null { dst: parent });
    b.call(v, new_box, &[widget, parent]);
    b.call(v, set, &[widget, reply]);
    // Confirm.init builds text followed by buttons.
    b.op(Int { dst: pos, ptr: one });
    b.call(v, add, &[dialog, widget, pos]);
    b.label("done");
    insert_ops(f, at_dialog + 1, b.finish());
    insert_ops(f, at_dialog, a.finish());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::{check_flow, check_types, read, write, HLBOOT};

    #[test]
    fn code_widgets_and_paste_on_both_images() {
        for path in [HLBOOT, &HLBOOT.replace("hlboot", "sdlboot")] {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&bytes);
            patch(&mut code).unwrap();
            let code = read(&write(&code));
            let msg = static_fn(&code, "ui.win.$TitleScreen", "message").unwrap();
            check_flow(msg);
            check_types(&code, msg, 0..msg.ops.len());
            let bx = obj_type(&code, "ui.comp.LobbyCodeBox").unwrap();
            let set = method(&code, bx, "setCode").unwrap().findex;
            for window in [
                "ui.win.LoadMultiGame",
                "ui.win.CustomizeScreen",
                "ui.win.Pause",
            ] {
                let update = method(&code, obj_type(&code, window).unwrap(), "update").unwrap();
                assert!(calls(update, set));
            }
            assert!(calls(msg, set));
            let flow = obj_type(&code, "h2d.Flow").unwrap();
            assert!(calls(
                msg,
                method(&code, flow, "addChildAt").unwrap().findex
            ));
            let title = obj_type(&code, "ui.win.TitleScreen").unwrap();
            let open = method(&code, title, "joinWithCode2").unwrap();
            assert!(open.ops.windows(2).any(|ops| matches!(ops,
                [Null{dst},SetField{obj,field,src}] if dst==src && field_of_virtual(&code,open.regs[obj.0 as usize],"maxLen").unwrap().0==*field)));
            assert!(open.ops.iter().any(|op| matches!(op,StaticClosure{fun,..}
                if code.functions[fun_index(&code,*fun).unwrap()].ops.iter().any(|o|matches!(o,GetGlobal{global,..} if const_str(&code,*global)==Some(FILTER))))));
        }
    }
}
