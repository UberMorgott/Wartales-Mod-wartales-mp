// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.

//! Test builds only. The existing std.sys_profile_event takes (id, bytes, length).
//! Vanilla uses -8..=0. Keep its calls intact and reserve a separate positive range.

use super::*;
use crate::diag::static_fn;
use crate::net_guard::{insert_at_target, no_switch_to};

pub const MAGIC: i32 = 0x4000_0000;
pub const PRESENT: usize = 13;
pub const DRAW: usize = 14;
pub const ENGINE: usize = 15;
pub const ZONES: &[&str] = &[
    "frame",
    "update",
    "render",
    "world",
    "camp",
    "place",
    "battle",
    "ui",
    "load",
    "save",
    "network",
    "shader",
    "upload",
    "present",
    "draw",
    "engine",
    "scene3d",
    "scene2d",
    "culling",
    "gameplay",
    "asset",
    "save_list",
    "move_update",
    "transition",
    "start",
    "update_ui",
    "image_load",
    "soft_vsync",
];

// Count native submissions, including one per indirect/multi-draw API call.
// Driver methods can return without drawing or issue several draws.
fn draw_calls(code: &Bytecode) -> Vec<RefFun> {
    code.natives
        .iter()
        .filter(|n| {
            matches!(
                (s(code, n.lib), s(code, n.name)),
                (
                    "directx",
                    "draw_indexed" | "draw_indexed_instanced" | "draw_indexed_instanced_indirect"
                ) | (
                    "sdl",
                    "gl_draw_elements"
                        | "gl_draw_elements_instanced"
                        | "gl_multi_draw_elements_indirect"
                        | "gl_multi_draw_elements_indirect_count"
                        | "gl_draw_arrays"
                        | "gl_draw_arrays_instanced"
                )
            )
        })
        .map(|n| n.findex)
        .collect()
}

fn is_draw(op: &Opcode, draws: &[RefFun]) -> bool {
    matches!(op, Opcode::Call2 { fun, .. } | Opcode::Call3 { fun, .. }
        | Opcode::Call4 { fun, .. } | Opcode::CallN { fun, .. } if draws.contains(fun))
}

pub fn patch(code: &mut Bytecode) -> Result<()> {
    let int = prim_type(code, "I32", |t| matches!(t, Type::I32))?;
    let bytes = prim_type(code, "Bytes", |t| matches!(t, Type::Bytes))?;
    let void = prim_type(code, "Void", |t| matches!(t, Type::Void))?;
    let event = native(code, "sys_profile_event", &[int, bytes, int], void)?;
    if !code
        .natives
        .iter()
        .any(|n| n.findex == event && s(code, n.lib) == "std")
    {
        bail!("profiler: expected std.sys_profile_event");
    }
    let driver = if obj_type(code, "h3d.impl.DirectXDriver").is_ok() {
        "h3d.impl.DirectXDriver"
    } else {
        "h3d.impl.GlDriver"
    };
    let draws = draw_calls(code);
    let zero = int_const(code, 0);
    for (zone, class, name) in [
        (0, "hxd.App", "mainLoop"),
        (1, "Game", "update"),
        (2, "Game", "render"),
        (3, "world.World", "update"),
        (4, "world.camp.CampMode", "update"),
        (5, "ent.Place", "update"),
        (6, "battle.Battle", "update"),
        (7, "ui.GameUI", "update"),
        (8, "Game", "loadGame"),
        (9, "Game", "save"),
        (10, "hxbit.NetworkHost", "flush"),
        (11, driver, "compileShader"),
        // Both drivers route uploadTextureBitmap through uploadTexturePixels.
        (12, driver, "uploadTexturePixels"),
        (PRESENT, driver, "present"),
        (DRAW, driver, "draw"),
        (DRAW, driver, "drawInstanced"),
        (ENGINE, "h3d.Engine", "render"),
        (16, "h3d.scene.Scene", "render"),
        (17, "h2d.Scene", "render"),
        (18, "world.World", "updateCulling"),
        (18, "battle.Battle", "updateCulling"),
        (19, "world.World", "gameplayUpdate"),
        (20, "hxd.fmt.pak._FileSystem.PakEntry", "getBytes"),
        (20, "hxd.fmt.pak._FileSystem.PakEntry", "readBytes"),
        (21, "ui.win.$LoadGame", "loadGames"),
        (22, "world.World", "moveUpdate"),
        (23, "Game", "switchToMode"),
        (24, "Game", "start"),
        (25, "ui.BaseUI", "updateUI"),
        (26, "hxd.res.Image", "loadSync"),
        (27, "gfx.Renderer", "softVSync"),
    ] {
        let original = static_fn(code, class, name)?;
        let fi = fun_index(code, original.findex)?;
        let sites: Vec<_> = original
            .ops
            .iter()
            .enumerate()
            .filter_map(|(i, op)| {
                let hit = if zone == DRAW {
                    is_draw(op, &draws)
                } else {
                    matches!(op, Opcode::Ret { .. })
                };
                hit.then_some(i)
            })
            .collect();
        if sites.is_empty() || sites.iter().any(|&i| !no_switch_to(original, i)) {
            bail!("profiler: unexpected sites in {class}.{name}");
        }
        let id = MAGIC | ((zone as i32) << 1);
        let entry = int_const(code, id);
        let site = if zone == DRAW {
            entry
        } else {
            int_const(code, id | 1)
        };
        let f = &mut code.functions[fi];
        let arg0 = new_reg(f, int);
        let arg1 = new_reg(f, bytes);
        let arg2 = new_reg(f, int);
        let dst = new_reg(f, void);
        let marker = |ptr| {
            vec![
                Opcode::Int { dst: arg0, ptr },
                Opcode::Null { dst: arg1 },
                Opcode::Int {
                    dst: arg2,
                    ptr: zero,
                },
                Opcode::Call3 {
                    dst,
                    fun: event,
                    arg0,
                    arg1,
                    arg2,
                },
            ]
        };
        // Branches to a return/draw must run its marker. Back edges to op 0
        // must skip the entry marker. Exception unwinds are handled by the reader.
        for i in sites.into_iter().rev() {
            insert_at_target(f, i, marker(site));
        }
        if zone != DRAW {
            insert_ops(f, 0, marker(entry));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::{check_types, read, write, HLBOOT};

    fn marker(code: &Bytecode, f: &Function, end: usize, event: RefFun) -> i32 {
        check_types(code, f, end - 4..end);
        let [Opcode::Int { dst: id, ptr }, Opcode::Null { dst: data }, Opcode::Int {
            dst: len,
            ptr: zero,
        }, Opcode::Call3 {
            fun,
            arg0,
            arg1,
            arg2,
            ..
        }] = &f.ops[end - 4..end]
        else {
            panic!("missing marker in fn@{}", f.findex.0)
        };
        assert_eq!((*fun, arg0, arg1, arg2), (event, id, data, len));
        assert_eq!(code.ints[zero.0], 0);
        code.ints[ptr.0] ^ MAGIC
    }

    #[test]
    fn markers_cover_both_renderers_and_all_normal_returns() {
        for (file, expected_draw_sites) in [("hlboot.dat", 3), ("sdlboot.dat", 6)] {
            let path = std::path::Path::new(HLBOOT).with_file_name(file);
            if !path.exists() {
                eprintln!("skipped: {file} not installed");
                continue;
            }
            let mut code = read(&std::fs::read(path).unwrap());
            let event = code
                .natives
                .iter()
                .find(|n| s(&code, n.name) == "sys_profile_event")
                .unwrap()
                .findex;
            let vanilla = static_fn(&code, "hl.$Profile", "event").unwrap().findex;
            assert_eq!(
                code.functions
                    .iter()
                    .filter(|f| calls(f, event))
                    .map(|f| f.findex)
                    .collect::<Vec<_>>(),
                [vanilla]
            );
            patch(&mut code).unwrap();
            let code = read(&write(&code));
            let draws = draw_calls(&code);
            let mut entries = [0; ZONES.len()];
            for f in &code.functions {
                let drawing = f.ops.iter().any(|op| is_draw(op, &draws));
                if f.findex == vanilla || (!drawing && !calls(f, event)) {
                    continue;
                }
                let entry = if drawing {
                    (DRAW as i32) << 1
                } else {
                    let id = marker(&code, f, 4, event);
                    assert_eq!(id & 1, 0);
                    assert_ne!((id >> 1) as usize, DRAW);
                    entries[(id >> 1) as usize] += 1;
                    id
                };
                let site = |op: &Opcode| {
                    if drawing {
                        is_draw(op, &draws)
                    } else {
                        matches!(op, Opcode::Ret { .. })
                    }
                };
                let mut count = 0;
                for (i, op) in f.ops.iter().enumerate() {
                    if site(op) {
                        assert_eq!(marker(&code, f, i, event), entry | i32::from(!drawing));
                        entries[DRAW] += usize::from(drawing);
                        count += 1;
                    }
                    for t in jump_targets(f, i) {
                        assert!(!site(&f.ops[t]), "branch bypasses marker");
                    }
                }
                assert_eq!(
                    f.ops
                        .iter()
                        .filter(|op| matches!(op, Opcode::Call3 { fun, .. } if *fun == event))
                        .count(),
                    count + usize::from(!drawing)
                );
            }
            assert!(entries.iter().all(|&n| n > 0));
            assert_eq!(entries[DRAW], expected_draw_sites);
        }
    }
}
