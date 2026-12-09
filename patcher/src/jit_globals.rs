//! Boxes primitive-typed globals into a single `Type::Obj` singleton global.
//!
//! HashLink's SSA JIT (shipped in Wartales rev 49727+) hardcodes pointer type
//! (`hlt_dyn` / 64-bit GP register) in `OGetGlobal` because Haxe places static
//! fields on `$Class` objects rather than emitting primitive `code.globals`.
//! Reading an `f64` global crashes the JIT at startup (`emit_vex:747`), and
//! reading an `i32`/`bool` global performs a 64-bit load across adjacent slots.
//!
//! Moving every primitive global referenced by `GetGlobal`/`SetGlobal` into
//! fields of one `$WmpGlobals` object allocated at `entrypoint` op 0 keeps all
//! `OGetGlobal` sites pointer-typed and lets `OField`/`OSetField` use the exact
//! primitive field type.

use crate::{add_global, fun_index, insert_ops, new_reg, skipped};
use hlbc::opcodes::Opcode;
use hlbc::types::{ObjField, RefField, RefGlobal, RefString, RefType, Type, TypeObj};
use hlbc::{Bytecode, Str};
use std::collections::{BTreeSet, HashMap, HashSet};

fn is_primitive(t: &Type) -> bool {
    matches!(
        t,
        Type::UI8 | Type::UI16 | Type::I32 | Type::I64 | Type::F32 | Type::F64 | Type::Bool
    )
}

fn add_string(code: &mut Bytecode, text: &str) -> RefString {
    if let Some(i) = code.strings.iter().position(|s| s.as_str() == text) {
        return RefString(i);
    }
    code.strings.push(Str::from(text));
    RefString(code.strings.len() - 1)
}

/// Returns every `(function index, op index, global)` where `GetGlobal` or
/// `SetGlobal` accesses a primitive-typed global.
pub(crate) fn offending(code: &Bytecode) -> Vec<(usize, usize, RefGlobal)> {
    let mut out = Vec::new();
    for (fi, f) in code.functions.iter().enumerate() {
        for (i, op) in f.ops.iter().enumerate() {
            let g = match *op {
                Opcode::GetGlobal { global, .. } | Opcode::SetGlobal { global, .. } => global,
                _ => continue,
            };
            if is_primitive(&code.types[code.globals[g.0].0]) {
                out.push((fi, i, g));
            }
        }
    }
    out
}

pub(crate) fn patch_jit_globals(code: &mut Bytecode) {
    let const_globals: HashSet<usize> = code
        .constants
        .iter()
        .flatten()
        .map(|c| c.global.0)
        .collect();
    let mut prim_globals = BTreeSet::new();
    for (_, _, g) in offending(code) {
        if !const_globals.contains(&g.0) {
            prim_globals.insert(g.0);
        }
    }
    if prim_globals.is_empty() {
        return;
    }

    let entry_fi = match fun_index(code, code.entrypoint) {
        Ok(i) => i,
        Err(e) => {
            skipped(format!("jit globals skipped: {e}"));
            return;
        }
    };

    let cls_name = add_string(code, "$WmpGlobals");
    let mut fields = Vec::with_capacity(prim_globals.len());
    let mut field_map: HashMap<usize, RefField> = HashMap::with_capacity(prim_globals.len());
    for g_idx in prim_globals {
        let fname = add_string(code, &format!("g{g_idx}"));
        let t = code.globals[g_idx];
        let fidx = RefField(fields.len());
        fields.push(ObjField { name: fname, t });
        field_map.insert(g_idx, fidx);
    }

    code.types.push(Type::Obj(TypeObj {
        name: cls_name,
        super_: None,
        global: RefGlobal(0),
        own_fields: fields.clone(),
        protos: Vec::new(),
        bindings: Vec::new(),
        fields,
    }));
    let state_t = RefType(code.types.len() - 1);
    let g_state = add_global(code, state_t);

    let mut fns_patched = 0usize;
    let mut ops_rewritten = 0usize;
    for f in &mut code.functions {
        let touched = f.ops.iter().any(|op| match *op {
            Opcode::GetGlobal { global, .. } | Opcode::SetGlobal { global, .. } => {
                field_map.contains_key(&global.0)
            }
            _ => false,
        });
        if !touched {
            continue;
        }
        fns_patched += 1;
        let r_state = new_reg(f, state_t);
        let old_len = f.ops.len();
        let mut old_to_new = Vec::with_capacity(old_len + 1);
        let mut new_ops = Vec::with_capacity(old_len + 8);
        let mut new_dbg = f
            .debug_info
            .as_ref()
            .map(|d| Vec::with_capacity(d.len() + 8));

        for (i, op) in f.ops.iter().enumerate() {
            old_to_new.push(new_ops.len());
            let dbg = f.debug_info.as_ref().map(|d| d[i]);
            match *op {
                Opcode::GetGlobal { dst, global } if field_map.contains_key(&global.0) => {
                    let field = field_map[&global.0];
                    new_ops.push(Opcode::GetGlobal {
                        dst: r_state,
                        global: g_state,
                    });
                    new_ops.push(Opcode::Field {
                        dst,
                        obj: r_state,
                        field,
                    });
                    if let (Some(nd), Some(di)) = (&mut new_dbg, dbg) {
                        nd.push(di);
                        nd.push(di);
                    }
                    ops_rewritten += 1;
                }
                Opcode::SetGlobal { global, src } if field_map.contains_key(&global.0) => {
                    let field = field_map[&global.0];
                    new_ops.push(Opcode::GetGlobal {
                        dst: r_state,
                        global: g_state,
                    });
                    new_ops.push(Opcode::SetField {
                        obj: r_state,
                        field,
                        src,
                    });
                    if let (Some(nd), Some(di)) = (&mut new_dbg, dbg) {
                        nd.push(di);
                        nd.push(di);
                    }
                    ops_rewritten += 1;
                }
                _ => {
                    new_ops.push(op.clone());
                    if let (Some(nd), Some(di)) = (&mut new_dbg, dbg) {
                        nd.push(di);
                    }
                }
            }
        }
        old_to_new.push(new_ops.len());

        for old_i in 0..old_len {
            let new_i = old_to_new[old_i];
            let fix = |off: &mut i32| {
                let old_target = (old_i as i64 + 1 + *off as i64) as usize;
                let new_target = old_to_new[old_target] as i64;
                *off = (new_target - new_i as i64 - 1) as i32;
            };
            match &mut new_ops[new_i] {
                Opcode::JTrue { offset, .. }
                | Opcode::JFalse { offset, .. }
                | Opcode::JNull { offset, .. }
                | Opcode::JNotNull { offset, .. }
                | Opcode::JSLt { offset, .. }
                | Opcode::JSGte { offset, .. }
                | Opcode::JSGt { offset, .. }
                | Opcode::JSLte { offset, .. }
                | Opcode::JULt { offset, .. }
                | Opcode::JUGte { offset, .. }
                | Opcode::JNotLt { offset, .. }
                | Opcode::JNotGte { offset, .. }
                | Opcode::JEq { offset, .. }
                | Opcode::JNotEq { offset, .. }
                | Opcode::JAlways { offset }
                | Opcode::Trap { offset, .. } => fix(offset),
                Opcode::Switch { offsets, end, .. } => {
                    for o in offsets.iter_mut() {
                        fix(o);
                    }
                    fix(end);
                }
                _ => {}
            }
        }

        if let Some(assigns) = &mut f.assigns {
            for (_, pos, scope_end) in assigns.iter_mut() {
                if *pos <= old_len {
                    *pos = old_to_new[*pos];
                }
                if *scope_end > 0 && (*scope_end as usize) <= old_len {
                    *scope_end = old_to_new[*scope_end as usize] as i32;
                }
            }
        }
        f.ops = new_ops;
        f.debug_info = new_dbg;
    }

    let entry_f = &mut code.functions[entry_fi];
    let r_init = new_reg(entry_f, state_t);
    insert_ops(
        entry_f,
        0,
        vec![
            Opcode::New { dst: r_init },
            Opcode::SetGlobal {
                global: g_state,
                src: r_init,
            },
        ],
    );

    eprintln!(
        "patched jit globals: boxed {} primitive globals into $WmpGlobals (global@{}) across {} functions ({} ops)",
        field_map.len(),
        g_state.0,
        fns_patched,
        ops_rewritten
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;

    #[test]
    fn no_primitive_globals_on_installed_game() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        assert!(
            offending(&orig).is_empty(),
            "vanilla game already has primitive globals"
        );
        let full = read(&crate::patch_image(&image).expect("patch"));
        assert_eq!(
            offending(&full),
            vec![],
            "patched image still has primitive globals"
        );
        let entry = &full.functions[fun_index(&full, full.entrypoint).unwrap()];
        assert!(matches!(entry.ops[0], Opcode::New { .. }));
        assert!(matches!(entry.ops[1], Opcode::SetGlobal { .. }));

        // Every backward jump in every function must land on a dominating Label
        // (HL 1.15 SSA JIT register_block_jump:1307 rejects non-dominating backedges).
        let mut bad_backedges = Vec::new();
        for f in &full.functions {
            let n = f.ops.len();
            let mut back = Vec::new();
            for i in 0..n {
                for t in crate::jump_targets(f, i) {
                    if t <= i {
                        back.push((i, t));
                    }
                }
            }
            if back.is_empty() {
                continue;
            }
            for (src, tgt) in back {
                if !matches!(f.ops[tgt], Opcode::Label) {
                    bad_backedges.push(format!("fn@{} op {src} -> {tgt} (not Label)", f.findex.0));
                    continue;
                }
                // Check if src is reachable from 0 without visiting tgt.
                let mut seen = vec![false; n];
                let mut stack = Vec::new();
                if tgt != 0 {
                    seen[0] = true;
                    stack.push(0usize);
                }
                let mut reached = false;
                while let Some(u) = stack.pop() {
                    if u == src {
                        reached = true;
                        break;
                    }
                    let op = &f.ops[u];
                    let falls = !matches!(
                        op,
                        Opcode::JAlways { .. }
                            | Opcode::Ret { .. }
                            | Opcode::Throw { .. }
                            | Opcode::Rethrow { .. }
                    );
                    if falls && u + 1 < n && u + 1 != tgt && !seen[u + 1] {
                        seen[u + 1] = true;
                        stack.push(u + 1);
                    }
                    for v in crate::jump_targets(f, u) {
                        if v < n && v != tgt && !seen[v] {
                            seen[v] = true;
                            stack.push(v);
                        }
                    }
                }
                if reached {
                    bad_backedges.push(format!(
                        "fn@{} op {src} -> {tgt} (non-dominating backedge)",
                        f.findex.0
                    ));
                }
            }
        }
        assert!(
            bad_backedges.is_empty(),
            "non-dominating backward jumps:\n{}",
            bad_backedges.join("\n")
        );
    }
}
