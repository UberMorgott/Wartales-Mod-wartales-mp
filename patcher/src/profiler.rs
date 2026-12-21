// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.

//! Test builds only. The existing std.sys_profile_event takes (id, bytes, length).
//! Vanilla uses -8..=0. Keep its calls intact and reserve a separate positive range.

use super::*;
use crate::diag::static_fn;

pub const MAGIC: i32 = 0x4000_0000;
// Standalone lifecycle events, outside the paired timing zones.
pub const DRIVER_DISPOSE: i32 = MAGIC | 0x10000;
pub const SHUTDOWN: i32 = MAGIC | 0x10001;
pub const PRESENT: usize = 13;
pub const DRAW: usize = 14;
pub const ENGINE: usize = 15;
// Only bounded, per-pass scopes. Never issue GPU queries per object or draw.
pub const GPU_PASSES: &[usize] = &[
    16, 17, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 91, 2,
];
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
    "shadow",
    "depth",
    "terrain",
    "opaque",
    "transparent",
    "lighting",
    "post",
    "sao",
    "ssr",
    "volumetric",
    "taa",
    "bloom",
    "hud_texture",
    "sync_rec",
    "emit_rec",
    "pbr",
    "skin",
    "subskin",
    "weighted_skin",
    "particles",
    "fx_sync",
    "sync2d",
    "draw2d",
    "hud_sync",
    "health_bars",
    "unit_thumb",
    "text_build",
    "sprite_batch",
    "flow_reflow",
    "camp_status",
    "status_icons",
    "status_build",
    "camp_entity",
    "camp_hud",
    "grid_update",
    "camp_window",
    "weather",
    "player",
    "state_update",
    "regular_update",
    "world_camera",
    "place_view",
    "battle_hud",
    "storage",
    "file_bytes",
    "read_save",
    "inflate",
    "hxbit_load",
    "load_places",
    "world_init",
    "camp_init",
    "grid_init",
    "mesh_init",
    "mesh_prefab",
    "prefab_load",
    "prefab_make",
    "hmd_load",
    "hmd_object",
    "hmd_skin",
    "model_load",
    "texture_load",
    "image_pixels",
    "resource",
    "engine_begin",
    "enter_mode",
    "leave_mode",
    "mode_enter",
    "mode_switch",
    "mode_leave",
    "mode_dispose",
    "camp_create",
    "stop_all",
    "save_bytes",
    "make_save",
    "serialize",
    "clean_models",
    "discard_textures",
    "world_switched",
    "inventory_rebuild",
    "region_hud",
    "resources_bar",
    "progress_bar",
    "inventory",
    "player_marker",
    "flag_marker",
    "game_ui_regular",
    "game_render_call",
    "textures_to_tile",
    "camp_grass",
    "grid_enter",
    "grid_dispose",
    "fade_end",
    "base_ui_ctor",
    "load_style",
    "reload_fonts",
    "domkit_load",
    "parse_sheet",
    "css_add",
    "scene_ctor",
    "renderer_ctor",
    "renderer_init",
    "update_roads",
    "comptoirs",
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

// Time the roots of recursive scene walks once. The PBR renderer uses one
// renderPass function for seven different queues, identified by get(name).
fn call_sites(code: &Bytecode, f: &Function, zone: usize) -> Result<Vec<(usize, usize)>> {
    let mut sites = Vec::new();
    if zone == 1 {
        // Game.update invokes the deferred change of mode through fadeParams.onEnd.
        for (i, ops) in f.ops.windows(3).enumerate() {
            let [Opcode::Field { dst, obj, field }, Opcode::NullCheck { reg }, Opcode::CallClosure { fun, args, .. }] =
                ops
            else {
                continue;
            };
            if dst == reg && dst == fun && args.is_empty() {
                if let Type::Virtual { fields } = &code.types[f.regs[obj.0 as usize].0] {
                    if s(code, fields[field.0].name) == "onEnd" {
                        sites.push((i + 2, 119));
                    }
                }
            }
        }
        if sites.len() != 1 {
            bail!("profiler: expected one fade callback");
        }
    }
    // Keep BasePlayer.globalUpdate (DLC ownership checks) byte-identical.
    if zone == 1 || zone == 16 {
        let (class, targets): (_, &[_]) = if zone == 1 {
            ("ent.BasePlayer", &[("globalUpdate", 65)])
        } else {
            ("h3d.scene.Object", &[("syncRec", 41), ("emitRec", 42)])
        };
        for &(name, sub) in targets {
            let target = static_fn(code, class, name)?.findex;
            let mut calls = f
                .ops
                .iter()
                .enumerate()
                .filter(|(_, op)| matches!(op, Opcode::Call2 { fun, .. } if *fun == target));
            let (Some((at, _)), None) = (calls.next(), calls.next()) else {
                bail!("profiler: expected one {class}.{name} call");
            };
            sites.push((at, sub));
        }
    } else if zone == 43 {
        let render = static_fn(code, "h3d.scene.pbr.Renderer", "renderPass")?.findex;
        let get = static_fn(code, "h3d.scene.Renderer", "get")?.findex;
        let string = obj_type(code, "String")?;
        let queues = [
            ("depthPrepass", 29),
            ("terrain", 30),
            ("default", 31),
            ("alpha", 32),
            ("additive", 32),
            ("forward", 31),
            ("forwardAlpha", 32),
        ];
        for (i, op) in f.ops.iter().enumerate() {
            let Opcode::Call4 { fun, arg2, .. } = op else {
                continue;
            };
            if *fun != render {
                continue;
            }
            let Some(&(name, sub)) = queues.get(sites.len()) else {
                bail!("profiler: unexpected extra PBR pass");
            };
            let key = existing_str(code, string, name)?;
            if !matches!(f.ops.get(i.saturating_sub(3)..i), Some([
                Opcode::GetGlobal { dst, global },
                Opcode::Call2 { fun, arg1, dst: list, .. },
                Opcode::GetThis { .. } | Opcode::Null { .. },
            ]) if *global == key && dst == arg1 && *fun == get && list == arg2)
            {
                bail!("profiler: expected PBR queue {name}");
            }
            sites.push((i, sub));
        }
        if sites.len() != queues.len() {
            bail!("profiler: missing PBR passes");
        }
    }
    Ok(sites)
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
    // runMainLoop and the quit callbacks can exit without disposing the driver.
    // Conversely, present disposes and recreates it on device loss.
    let exit = native(code, "sys_exit", &[int], void)?;
    let dispose = code
        .natives
        .iter()
        .find(|n| s(code, n.lib) == "directx" && s(code, n.name) == "dispose_driver")
        .map(|n| n.findex);
    if driver == "h3d.impl.DirectXDriver"
        && !calls(
            static_fn(code, driver, "dispose")?,
            dispose.context("missing dispose_driver")?,
        )
    {
        bail!("profiler: unexpected DirectXDriver.dispose");
    }
    let shutdown = int_const(code, SHUTDOWN);
    let release = int_const(code, DRIVER_DISPOSE);
    let zero = int_const(code, 0);
    let markers_for = |f: &mut Function| {
        let arg0 = new_reg(f, int);
        let arg1 = new_reg(f, bytes);
        let arg2 = new_reg(f, int);
        let dst = new_reg(f, void);
        move |ptr| {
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
        }
    };
    for f in &mut code.functions {
        let mut marker = None;
        for i in (0..f.ops.len()).rev() {
            let ptr = match f.ops[i] {
                Opcode::Call1 { fun, .. } if fun == exit => shutdown,
                Opcode::Call1 { fun, .. } if Some(fun) == dispose => release,
                _ => continue,
            };
            // A branch targeting the native call must execute the marker too.
            let ops = marker.get_or_insert_with(|| markers_for(f))(ptr);
            let len = ops.len();
            insert_ops(f, i + 1, ops);
            f.ops[i..=i + len].rotate_left(1);
        }
    }
    let ids: Vec<_> = (0..2 * ZONES.len())
        .map(|id| int_const(code, MAGIC | id as i32))
        .collect();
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
        (28, "gfx.Renderer", "drawShadows"),
        (28, "h3d.scene.pbr.LightSystem", "drawShadows"),
        (33, "h3d.scene.pbr.Renderer", "lighting"),
        (34, "h3d.scene.pbr.Renderer", "endPbr"),
        (34, "h3d.pass.FXAA", "apply"),
        (35, "prefab.rfx.Sao", "begin"),
        (35, "hrt.prefab.rfx.Sao", "begin"),
        (36, "h3d.pass.SSR", "apply"),
        (36, "hrt.prefab.rfx.SSR", "execute"),
        (36, "hrt.prefab.rfx.HierarchicalSSR", "end"),
        (37, "prefab.VolumetricLighting", "begin"),
        (37, "hrt.prefab.rfx.VolumetricLighting", "execute"),
        (37, "h3d.scene.pbr.Froxels", "apply"),
        (38, "hrt.prefab.rfx.TemporalFiltering", "end"),
        (39, "hrt.prefab.rfx.Bloom", "end"),
        (39, "hrt.prefab.rfx.TemporalBloom", "end"),
        (40, "h2d.Object", "drawToTextures"),
        (43, "gfx.Renderer", "render"),
        (44, "h3d.scene.Skin", "syncJoints"),
        (45, "gfx.SubSkin", "syncJoints"),
        (45, "h3d.scene.SubSkin", "syncJoints"),
        (46, "gfx.WeightedSubSkin", "syncJoints"),
        (47, "h3d.parts.GpuParticles", "sync"),
        (47, "h2d.Particles", "sync"),
        (48, "hrt.prefab.fx.FXAnimation", "syncRec"),
        (49, "h2d.Scene", "sync"),
        (50, "h2d.Scene", "drawContent"),
        (51, "ui.comp.Hud", "sync"),
        (52, "ui.comp.HealthBars", "sync"),
        (53, "ui.comp.UnitThumb", "sync"),
        (54, "h2d.Text", "rebuild"),
        (55, "h2d.SpriteBatch", "flush"),
        (56, "h2d.Flow", "reflow"),
        (57, "world.camp.CampUnitStatus", "sync"),
        (58, "world.camp.CampUnitStatus", "getStatusIcons"),
        (59, "world.camp.CampUnitStatus", "rebuild"),
        (60, "world.camp.CampEntryEntity", "update"),
        (61, "world.camp.CampEntryEntity", "initHud"),
        (62, "world.GridGameMode", "update"),
        (63, "world.camp.CampWindow", "update"),
        (64, "st.MeteoManager", "localUpdate"),
        (66, "st.GameState", "update"),
        (67, "st.GameState", "regularUpdate"),
        (68, "world.World", "updateCamera"),
        (69, "world.PlaceView", "update"),
        (70, "battle.ui.comp.LiteUnitHud", "sync"),
        (71, "mpman.$Storage", "read"),
        (72, "sys.io.$File", "getBytes"),
        (73, "st.$GameState", "readSave"),
        (74, "haxe.zip.$Uncompress", "run"),
        (75, "hxbit.$Serializer", "load"),
        (76, "Game", "loadPlaces"),
        (77, "world.World", "init"),
        (78, "world.camp.CampMode", "init"),
        (79, "world.GridGameMode", "init"),
        (80, "world.WorldMesh", "init"),
        (81, "world.WorldMesh", "makePrefab"),
        (82, "hrt.prefab.Resource", "load"),
        (83, "hrt.prefab.Prefab", "make"),
        (83, "hrt.prefab.Object3D", "make"),
        (84, "hxd.fmt.hmd.Library", "load"),
        (85, "hxd.fmt.hmd.Library", "makeObject"),
        (86, "hxd.fmt.hmd.Library", "loadSkin"),
        (87, "h3d.prim.ModelCache", "loadModel"),
        (88, "h3d.prim.ModelCache", "loadTexture"),
        (89, "hxd.res.Image", "getPixels"),
        (90, "hxd.res.Loader", "loadCache"),
        (91, "h3d.Engine", "begin"),
        (92, "Game", "enterMode"),
        (93, "Game", "leaveMode"),
        (94, "GameMode", "onEnter"),
        (95, "GameMode", "onSwitched"),
        (96, "GameMode", "onLeave"),
        (97, "GameMode", "dispose"),
        (98, "st.player.Camp", "createMode"),
        (99, "st.GameState", "stopAll"),
        (100, "st.GameState", "getSaveBytes"),
        (101, "st.GameState", "makeSave"),
        (102, "hxbit.$Serializer", "save"),
        (103, "h3d.prim.ModelCache", "cleanModels"),
        (104, "Game", "disposeSomeTextures"),
        (105, "world.World", "onSwitched"),
        (106, "ui.GameUI", "rebuildInventory"),
        (107, "ui.comp.gameUIComp.RegionHud", "update"),
        (108, "ui.comp.gameUIComp.ResourcesBar", "update"),
        (109, "ui.comp.gameUIComp.HudProgressBar", "update"),
        (110, "ui.comp.gameUIComp.GameInventory", "update"),
        (111, "ui.comp.PlayerMarker", "update"),
        (112, "ui.comp.FlagMarker", "update"),
        (113, "ui.GameUI", "regularUpdate"),
        (114, "h3d.scene.pbr.Renderer", "draw"),
        (115, "h2d.Object", "drawTo"),
        (116, "world.camp.CampMode", "updateGrassTexture"),
        (117, "world.GridGameMode", "onEnter"),
        (118, "world.GridGameMode", "dispose"),
        (120, "ui.$BaseUI", "__constructor__"),
        (121, "ui.BaseUI", "loadStyle"),
        (122, "ui.BaseUI", "reloadFonts"),
        (123, "h2d.domkit.Style", "load"),
        (124, "domkit.CssParser", "parseSheet"),
        (125, "domkit.CssData", "add"),
        (126, "h3d.scene.$Scene", "__constructor__"),
        (127, "gfx.$Renderer", "__constructor__"),
        (128, "GameMode", "initRenderer"),
        (129, "world.World", "updateRoads"),
        (130, "world.World", "updateComptoirs"),
    ] {
        let original = static_fn(code, class, name)?;
        let fi = fun_index(code, original.findex)?;
        let mut sites: Vec<_> = original
            .ops
            .iter()
            .enumerate()
            .filter_map(|(i, op)| {
                let hit = if zone == DRAW {
                    is_draw(op, &draws)
                } else {
                    matches!(op, Opcode::Ret { .. })
                };
                hit.then_some((i, zone))
            })
            .collect();
        if sites.is_empty() {
            bail!("profiler: missing sites in {class}.{name}");
        }
        sites.extend(call_sites(code, original, zone)?);
        sites.sort_unstable();
        let f = &mut code.functions[fi];
        let emit = markers_for(f);
        let marker = |index: usize, exit: bool| emit(ids[2 * index + usize::from(exit)]);
        // Branches to a return/draw must run its marker. Back edges to op 0
        // must skip the entry marker. Exception unwinds are handled by the reader.
        for (i, sub) in sites.into_iter().rev() {
            if sub != zone {
                // Jumps around the call must also skip its exit marker.
                insert_ops(f, i + 1, marker(sub, true));
            }
            // Sites are calls or returns, never relative branches. Keep the
            // original target index (including Switch arms) at the marker.
            let ops = marker(sub, sub == zone && zone != DRAW);
            let len = ops.len();
            insert_ops(f, i + 1, ops);
            f.ops[i..=i + len].rotate_left(1);
        }
        if zone != DRAW {
            insert_ops(f, 0, marker(zone, false));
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
            let target = |name| {
                code.natives
                    .iter()
                    .find(|n| s(&code, n.name) == name)
                    .map(|n| n.findex)
            };
            let exit = target("sys_exit").unwrap();
            let dispose = target("dispose_driver");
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
            let mut shutdowns = 0;
            let mut disposals = 0;
            for f in &code.functions {
                let drawing = f.ops.iter().any(|op| is_draw(op, &draws));
                let mut lifecycle = false;
                for (i, op) in f.ops.iter().enumerate() {
                    let Opcode::Call1 { fun, .. } = op else {
                        continue;
                    };
                    let expected = if *fun == exit {
                        shutdowns += 1;
                        SHUTDOWN
                    } else if Some(*fun) == dispose {
                        disposals += 1;
                        DRIVER_DISPOSE
                    } else {
                        continue;
                    };
                    assert_eq!(marker(&code, f, i, event) ^ MAGIC, expected);
                    assert!((0..f.ops.len()).all(|j| !jump_targets(f, j).contains(&i)));
                    lifecycle = true;
                }
                if lifecycle || f.findex == vanilla || (!drawing && !calls(f, event)) {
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
                let mut inside = Vec::new();
                for (i, op) in f.ops.iter().enumerate() {
                    if site(op) {
                        assert_eq!(marker(&code, f, i, event), entry | i32::from(!drawing));
                        entries[DRAW] += usize::from(drawing);
                        count += 1;
                    }
                    if !drawing && i > 3 && matches!(op, Opcode::Call3 { fun, .. } if *fun == event)
                    {
                        let id = marker(&code, f, i + 1, event);
                        if id & 1 == 0 {
                            assert!(matches!(
                                f.ops[i + 1],
                                Opcode::Call2 { .. }
                                    | Opcode::Call4 { .. }
                                    | Opcode::CallClosure { .. }
                            ));
                            assert_eq!(marker(&code, f, i + 6, event), id | 1);
                            inside.push(i + 1..=i + 5);
                            entries[(id >> 1) as usize] += 1;
                            count += 2;
                        }
                    }
                }
                for i in 0..f.ops.len() {
                    for t in jump_targets(f, i) {
                        assert!(!site(&f.ops[t]), "branch bypasses marker");
                        assert!(
                            !inside.iter().any(|r| r.contains(&t)),
                            "branch enters call scope"
                        );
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
            assert!(shutdowns > 0);
            assert_eq!(disposals, usize::from(file == "hlboot.dat"));
            assert_eq!(entries[DRAW], expected_draw_sites);
            assert_eq!(&entries[29..=32], &[1, 1, 2, 3]);
            assert_eq!(&entries[41..=42], &[1, 1]);
        }
    }
}
