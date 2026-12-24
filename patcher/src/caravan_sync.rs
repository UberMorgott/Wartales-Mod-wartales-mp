// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Co-op trade caravans invisible / broken on clients (vanilla co-op bug):
//
//   A. ent.roaming.Caravan.update:
//      The host picks a road spline and replicates `splinePath` (`{ id, direction,
//      offset }`), but clients never hydrate `this.spline` from `splinePath.id`
//      when `setSpline` RPC arrived before `world.mesh.roadSplines` was ready or
//      the caravan synced on join. `Caravan.update` immediately bails when
//      `this.spline == null`, so the caravan never runs `super.update` and never
//      moves/renders properly on the client.
//      Fix: right after `this.spline` is loaded (and after the `fleeing` early
//      branch), if `this.spline == null` on a client (`!this.game.isAuth`), and
//      `this.splinePath != null && this.splinePath.id != null`, and
//      `this.game.world != null && world.mesh != null && world.mesh.roadSplines != null`
//      (required because `ent.Roaming._setSpline` dereferences all three without
//      null checks), call `this._setSpline(this.splinePath.id)` and re-read
//      `this.spline`. If still `null`, the vanilla `JNull -> Ret` retries next frame.
//
//   B. ent.roaming.Caravan.getUnitsFollowers:
//      On a client before `netGenerateUnits()` completes, `super.getUnitsFollowers()`
//      returns `null`. `Caravan.getUnitsFollowers` immediately does `NullCheck` on
//      the result (throwing) instead of returning `null` so `Roaming.initFollowers`
//      bails and `Roaming.update` requests `netGenerateUnits()`.
//      Fix: right after `super.getUnitsFollowers()` (before the loop `Label`),
//      return `null` if the super result is `null`, preserving the loop target.
//
// Validated before editing; on any mismatch the whole pass is skipped (logged).

use super::asm::{Asm, Snap};
use super::*;

struct Plan {
    update_fi: usize,
    /// Op index of `JNull reg_spline -> ret` in `Caravan.update`.
    update_jnull_at: usize,
    spline_reg: Reg,
    followers_fi: usize,
    /// Op index of `Label` right after `super.getUnitsFollowers` in `Caravan.getUnitsFollowers`.
    followers_label_at: usize,
    followers_super_reg: Reg,
    game_t: RefType,
    world_t: RefType,
    mesh_t: RefType,
    smap_t: RefType,
    str_t: RefType,
    spline_path_t: RefType,
    bool_t: RefType,
    void_t: RefType,
    f_game: RefField,
    f_is_auth: RefField,
    f_world: RefField,
    f_mesh: RefField,
    f_road_splines: RefField,
    f_spline: RefField,
    f_spline_path: RefField,
    f_sp_id: RefField,
    set_spline: RefFun,
}

fn check_sig(
    code: &Bytecode,
    f: &Function,
    want_args: &[RefType],
    want_ret: RefType,
    what: &str,
) -> Result<()> {
    let ft = f.t.as_fun(code).context("method type")?;
    if ft.args != want_args || ft.ret != want_ret {
        bail!("{what}: unexpected signature on fn@{}", f.findex.0);
    }
    Ok(())
}

fn plan(code: &Bytecode) -> Result<Plan> {
    let caravan_t = obj_type(code, "ent.roaming.Caravan")?;
    let roaming_t = obj_type(code, "ent.Roaming")?;
    if !is_sub(code, caravan_t, roaming_t) {
        bail!("ent.roaming.Caravan is not a subclass of ent.Roaming");
    }
    let game_t = obj_type(code, "Game")?;
    let world_t = obj_type(code, "world.World")?;
    let mesh_t = obj_type(code, "world.WorldMesh")?;
    let smap_t = obj_type(code, "haxe.ds.StringMap")?;
    let str_t = obj_type(code, "String")?;
    let spline_t = obj_type(code, "prefab.Spline")?;
    let arr_t = obj_type(code, "hl.types.ArrayObj")?;
    let bool_t = prim_type(code, "bool", |t| matches!(t, Type::Bool))?;
    let void_t = prim_type(code, "void", |t| matches!(t, Type::Void))?;
    let f64_t = prim_type(code, "f64", |t| matches!(t, Type::F64))?;

    let f_fleeing = typed(code, caravan_t, "fleeing", bool_t)?;
    let f_spline = typed(code, caravan_t, "spline", spline_t)?;
    let (f_spline_path, spline_path_t) = field(code, caravan_t, "splinePath")?;
    let f_sp_id = typed(code, spline_path_t, "id", str_t)?;
    let f_game = typed(code, caravan_t, "game", game_t)?;
    let f_is_auth = typed(code, game_t, "isAuth", bool_t)?;
    let f_world = typed(code, game_t, "world", world_t)?;
    let f_mesh = typed(code, world_t, "mesh", mesh_t)?;
    let f_road_splines = typed(code, mesh_t, "roadSplines", smap_t)?;

    let roaming_update = method(code, roaming_t, "update")?;
    check_sig(
        code,
        roaming_update,
        &[roaming_t, f64_t],
        void_t,
        "ent.Roaming.update",
    )?;
    let set_spline = method(code, roaming_t, "_setSpline")?;
    check_sig(
        code,
        set_spline,
        &[roaming_t, str_t],
        void_t,
        "ent.Roaming._setSpline",
    )?;
    let roaming_followers = method(code, roaming_t, "getUnitsFollowers")?;
    check_sig(
        code,
        roaming_followers,
        &[roaming_t],
        arr_t,
        "ent.Roaming.getUnitsFollowers",
    )?;

    // Part A: ent.roaming.Caravan.update
    let caravan_update = method(code, caravan_t, "update")?;
    check_sig(
        code,
        caravan_update,
        &[caravan_t, f64_t],
        void_t,
        "ent.roaming.Caravan.update",
    )?;
    let update_fi = fun_index(code, caravan_update.findex)?;
    let update_hits: Vec<(usize, Reg)> = caravan_update
        .ops
        .windows(2)
        .enumerate()
        .filter_map(|(i, w)| match w {
            [Opcode::GetThis { dst, field }, Opcode::JNull { reg, .. }]
                if *field == f_spline && dst == reg =>
            {
                Some((i, *dst))
            }
            _ => None,
        })
        .collect();
    let [(at_get, spline_reg)] = update_hits[..] else {
        bail!(
            "expected 1 spline null check in Caravan.update, found {}",
            update_hits.len()
        );
    };
    let update_jnull_at = at_get + 1;
    if caravan_update.regs.get(spline_reg.0 as usize) != Some(&spline_t) {
        bail!("Caravan.update spline register has unexpected type");
    }
    if at_get < 4
        || !matches!(
            caravan_update.ops[at_get - 4..at_get],
            [
                Opcode::GetThis { dst: f0, field: ff },
                Opcode::JFalse { cond: f1, .. },
                Opcode::Call2 { fun, arg0: Reg(0), arg1: Reg(1), .. },
                Opcode::Ret { .. },
            ] if ff == f_fleeing && f0 == f1 && fun == roaming_update.findex
        )
        || jump_targets(caravan_update, at_get - 3) != [at_get]
    {
        bail!("unexpected fleeing branch before spline check in Caravan.update");
    }
    if !matches!(caravan_update.ops.last(), Some(Opcode::Ret { .. }))
        || jump_targets(caravan_update, update_jnull_at) != [caravan_update.ops.len() - 1]
    {
        bail!("Caravan.update spline JNull does not target final Ret");
    }
    if (0..caravan_update.ops.len())
        .any(|i| jump_targets(caravan_update, i).contains(&update_jnull_at))
    {
        bail!("unexpected jump to Caravan.update op {update_jnull_at}");
    }

    // Part B: ent.roaming.Caravan.getUnitsFollowers
    let caravan_followers = method(code, caravan_t, "getUnitsFollowers")?;
    check_sig(
        code,
        caravan_followers,
        &[caravan_t],
        arr_t,
        "ent.roaming.Caravan.getUnitsFollowers",
    )?;
    let followers_fi = fun_index(code, caravan_followers.findex)?;
    let follower_hits: Vec<(usize, Reg)> = caravan_followers
        .ops
        .iter()
        .enumerate()
        .filter_map(|(i, op)| match *op {
            Opcode::Call1 {
                dst,
                fun,
                arg0: Reg(0),
            } if fun == roaming_followers.findex => Some((i, dst)),
            _ => None,
        })
        .collect();
    let [(call_at, followers_super_reg)] = follower_hits[..] else {
        bail!(
            "expected 1 super.getUnitsFollowers call in Caravan.getUnitsFollowers, found {}",
            follower_hits.len()
        );
    };
    let followers_label_at = call_at + 1;
    if caravan_followers.regs.get(followers_super_reg.0 as usize) != Some(&arr_t) {
        bail!("Caravan.getUnitsFollowers super result register has unexpected type");
    }
    if !matches!(
        caravan_followers.ops.get(followers_label_at..=followers_label_at + 1),
        Some([Opcode::Label, Opcode::NullCheck { reg }]) if *reg == followers_super_reg
    ) {
        bail!("unexpected loop head in Caravan.getUnitsFollowers");
    }
    if !net_guard::no_switch_to(caravan_followers, followers_label_at) {
        bail!("unexpected switch targeting Caravan.getUnitsFollowers loop head");
    }

    Ok(Plan {
        update_fi,
        update_jnull_at,
        spline_reg,
        followers_fi,
        followers_label_at,
        followers_super_reg,
        game_t,
        world_t,
        mesh_t,
        smap_t,
        str_t,
        spline_path_t,
        bool_t,
        void_t,
        f_game,
        f_is_auth,
        f_world,
        f_mesh,
        f_road_splines,
        f_spline,
        f_spline_path,
        f_sp_id,
        set_spline: set_spline.findex,
    })
}

fn apply(code: &mut Bytecode, p: &Plan) {
    // Part A: hydrate client spline from splinePath.id when world.mesh.roadSplines is ready.
    {
        let f = &mut code.functions[p.update_fi];
        let r_game = new_reg(f, p.game_t);
        let r_auth = new_reg(f, p.bool_t);
        let r_sp = new_reg(f, p.spline_path_t);
        let r_id = new_reg(f, p.str_t);
        let r_world = new_reg(f, p.world_t);
        let r_mesh = new_reg(f, p.mesh_t);
        let r_roads = new_reg(f, p.smap_t);
        let r_void = new_reg(f, p.void_t);

        let mut a = Asm::new();
        a.jmp(
            Opcode::JNotNull {
                reg: p.spline_reg,
                offset: 0,
            },
            "done",
        );
        a.op(Opcode::GetThis {
            dst: r_game,
            field: p.f_game,
        });
        a.jmp(
            Opcode::JNull {
                reg: r_game,
                offset: 0,
            },
            "done",
        );
        a.op(Opcode::Field {
            dst: r_auth,
            obj: r_game,
            field: p.f_is_auth,
        });
        a.jmp(
            Opcode::JTrue {
                cond: r_auth,
                offset: 0,
            },
            "done",
        );
        a.op(Opcode::GetThis {
            dst: r_sp,
            field: p.f_spline_path,
        });
        a.jmp(
            Opcode::JNull {
                reg: r_sp,
                offset: 0,
            },
            "done",
        );
        a.op(Opcode::Field {
            dst: r_id,
            obj: r_sp,
            field: p.f_sp_id,
        });
        a.jmp(
            Opcode::JNull {
                reg: r_id,
                offset: 0,
            },
            "done",
        );
        a.op(Opcode::Field {
            dst: r_world,
            obj: r_game,
            field: p.f_world,
        });
        a.jmp(
            Opcode::JNull {
                reg: r_world,
                offset: 0,
            },
            "done",
        );
        a.op(Opcode::Field {
            dst: r_mesh,
            obj: r_world,
            field: p.f_mesh,
        });
        a.jmp(
            Opcode::JNull {
                reg: r_mesh,
                offset: 0,
            },
            "done",
        );
        a.op(Opcode::Field {
            dst: r_roads,
            obj: r_mesh,
            field: p.f_road_splines,
        });
        a.jmp(
            Opcode::JNull {
                reg: r_roads,
                offset: 0,
            },
            "done",
        );
        a.op(Opcode::Call2 {
            dst: r_void,
            fun: p.set_spline,
            arg0: Reg(0),
            arg1: r_id,
        });
        a.op(Opcode::GetThis {
            dst: p.spline_reg,
            field: p.f_spline,
        });
        a.label("done");
        insert_ops(f, p.update_jnull_at, a.finish());
        eprintln!(
            "patched caravan sync fn@{} op {} (Caravan.update): client spline hydration",
            f.findex.0, p.update_jnull_at
        );
    }

    // Part B: preserve null return from super.getUnitsFollowers() before loop Label.
    {
        let f = &mut code.functions[p.followers_fi];
        insert_ops(
            f,
            p.followers_label_at,
            vec![
                Opcode::JNotNull {
                    reg: p.followers_super_reg,
                    offset: 1,
                },
                Opcode::Ret {
                    ret: p.followers_super_reg,
                },
            ],
        );
        eprintln!(
            "patched caravan sync fn@{} op {} (Caravan.getUnitsFollowers): null guard",
            f.findex.0, p.followers_label_at
        );
    }
}

/// Fixes co-op client trade caravan spline hydration and null follower list handling,
/// or leaves `code` untouched and logs why.
pub(crate) fn patch_caravan_sync(code: &mut Bytecode) {
    let snap = Snap::take(code);
    match plan(code) {
        Ok(p) => apply(code, &p),
        Err(e) => {
            snap.restore(code);
            crate::skipped(format!("caravan sync skipped: {e:#}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::{
        check_flow, check_types, read, same, shifted, unreachable_ops, write, Breaker, HLBOOT,
    };
    use crate::testsim::{Sim, V};

    const SDLBOOT: &str = r"D:\Steam\steamapps\common\Wartales\sdlboot.dat";
    const UPDATE_INS_LEN: usize = 17;
    const FOLLOWERS_INS_LEN: usize = 2;

    fn images() -> Vec<(&'static str, Vec<u8>)> {
        [("hlboot", HLBOOT), ("sdlboot", SDLBOOT)]
            .into_iter()
            .filter_map(|(tag, path)| std::fs::read(path).ok().map(|b| (tag, b)))
            .collect()
    }

    #[test]
    fn patches_both_images() {
        for (tag, image) in images() {
            let orig = read(&image);
            let p = plan(&orig).unwrap_or_else(|e| panic!("{tag}: {e:#}"));
            let mut code = read(&image);
            patch_caravan_sync(&mut code);
            let patched = write(&code);
            let back = read(&patched);

            assert_eq!(back.functions.len(), orig.functions.len(), "{tag}");
            assert_eq!(back.types, orig.types, "{tag}");
            for i in 0..orig.functions.len() {
                let changed = !same(&orig.functions[i], &back.functions[i]);
                let want = i == p.update_fi || i == p.followers_fi;
                assert_eq!(changed, want, "{tag} fn index {i}");
            }

            let (ua, ub) = (&orig.functions[p.update_fi], &back.functions[p.update_fi]);
            shifted(ua, ub, p.update_jnull_at, UPDATE_INS_LEN);
            check_flow(ub);
            check_types(
                &back,
                ub,
                p.update_jnull_at..p.update_jnull_at + UPDATE_INS_LEN,
            );
            assert!(
                unreachable_ops(ub).is_empty(),
                "{tag} Caravan.update dead ops"
            );

            let (fa, fb) = (
                &orig.functions[p.followers_fi],
                &back.functions[p.followers_fi],
            );
            shifted(fa, fb, p.followers_label_at, FOLLOWERS_INS_LEN);
            check_flow(fb);
            check_types(
                &back,
                fb,
                p.followers_label_at..p.followers_label_at + FOLLOWERS_INS_LEN,
            );
            assert!(
                unreachable_ops(fb).is_empty(),
                "{tag} Caravan.getUnitsFollowers dead ops"
            );
            assert!(
                crate::jit_names::offending(&back).is_empty(),
                "{tag} jit_names offending"
            );

            // Idempotent: second pass refuses cleanly and changes nothing.
            let mut again = read(&patched);
            assert!(plan(&again).is_err(), "{tag} double plan should fail");
            patch_caravan_sync(&mut again);
            assert!(write(&again) == patched, "{tag} double patch mutated bytes");
        }
    }

    #[test]
    fn refuses_unexpected_shapes() {
        for (tag, image) in images() {
            let orig = read(&image);
            let p = plan(&orig).unwrap_or_else(|e| panic!("{tag}: {e:#}"));
            let (ufi, uat, ffi, fat) = (
                p.update_fi,
                p.update_jnull_at,
                p.followers_fi,
                p.followers_label_at,
            );
            let breakers: [Breaker; 2] = [
                (
                    "Caravan.update spline JNull",
                    Box::new(move |c: &mut Bytecode| c.functions[ufi].ops[uat] = Opcode::Nop),
                ),
                (
                    "Caravan.getUnitsFollowers Label",
                    Box::new(move |c: &mut Bytecode| c.functions[ffi].ops[fat] = Opcode::Nop),
                ),
            ];
            for (name, break_it) in breakers {
                let mut code = read(&image);
                break_it(&mut code);
                let before = write(&code);
                assert!(plan(&code).is_err(), "{tag} {name}: plan should fail");
                patch_caravan_sync(&mut code);
                assert!(
                    write(&code) == before,
                    "{tag} {name}: failed pass must leave bytecode unchanged"
                );
            }
        }
    }

    #[test]
    fn behaviour_update_and_followers() {
        for (tag, image) in images() {
            let orig = read(&image);
            let p = plan(&orig).unwrap_or_else(|e| panic!("{tag}: {e:#}"));
            let mut code = read(&image);
            patch_caravan_sync(&mut code);

            let roaming_t = obj_type(&code, "ent.Roaming").unwrap();
            let caravan_t = obj_type(&code, "ent.roaming.Caravan").unwrap();
            let f_fleeing = field(&code, caravan_t, "fleeing").unwrap().0;
            let roaming_update = method(&code, roaming_t, "update").unwrap().findex;
            let roaming_followers = method(&code, roaming_t, "getUnitsFollowers")
                .unwrap()
                .findex;
            let arr_t = obj_type(&code, "hl.types.ArrayObj").unwrap();
            let f_arr_len = field(&code, arr_t, "length").unwrap().0;
            let f_arr_raw = field(&code, arr_t, "array").unwrap().0;

            let upd_fn = code.functions[p.update_fi].findex;
            let upd_after_jnull = p.update_jnull_at + UPDATE_INS_LEN + 1;
            let upd_ret = code.functions[p.update_fi].ops.len() - 1;
            let upd_nregs = code.functions[p.update_fi].regs.len();

            // Helper to simulate Caravan.update from op 0 until either the post-JNull body or final Ret.
            let run_update = |is_auth: bool,
                              fleeing: bool,
                              has_spline: bool,
                              has_sp: bool,
                              has_id: bool,
                              has_world: bool,
                              has_mesh: bool,
                              has_roads: bool,
                              road_ready: bool|
             -> (usize, Vec<Vec<V>>, Vec<Vec<V>>, V) {
                let f_spline = p.f_spline;
                let set_spline = p.set_spline;
                let mut sim = Sim::new(
                    &code,
                    code.functions.len(),
                    move |c, fun, args| {
                        if fun == set_spline {
                            c.log.push(("setSpline", args.to_vec()));
                            if road_ready {
                                let sp = c.obj(&[]);
                                c.set(&args[0], f_spline, sp);
                            } else {
                                c.set(&args[0], f_spline, V::Null);
                            }
                            return Some(V::Null);
                        }
                        if fun == roaming_update {
                            c.log.push(("superUpdate", args.to_vec()));
                            return Some(V::Null);
                        }
                        None
                    },
                    |_, _, _| unreachable!(),
                );
                let roads = if has_roads { sim.c.obj(&[]) } else { V::Null };
                let mesh = if has_mesh {
                    sim.c.obj(&[(p.f_road_splines, roads)])
                } else {
                    V::Null
                };
                let world = if has_world {
                    sim.c.obj(&[(p.f_mesh, mesh)])
                } else {
                    V::Null
                };
                let game = sim
                    .c
                    .obj(&[(p.f_is_auth, V::B(is_auth)), (p.f_world, world)]);
                let sp = if has_sp {
                    let id = if has_id {
                        V::S("road_1".into())
                    } else {
                        V::Null
                    };
                    sim.c.obj(&[(p.f_sp_id, id)])
                } else {
                    V::Null
                };
                let init_spline = if has_spline { sim.c.obj(&[]) } else { V::Null };
                let caravan = sim.c.obj(&[
                    (p.f_game, game),
                    (f_fleeing, V::B(fleeing)),
                    (p.f_spline, init_spline),
                    (p.f_spline_path, sp),
                ]);
                let mut regs = vec![V::Null; upd_nregs];
                regs[0] = caravan;
                regs[1] = V::F(0.016);
                let stop = sim.span(upd_fn, &mut regs, 0, &[upd_after_jnull, upd_ret, 4]);
                let set_calls = sim.c.take("setSpline");
                let super_calls = sim.c.take("superUpdate");
                (
                    stop,
                    set_calls,
                    super_calls,
                    regs[p.spline_reg.0 as usize].clone(),
                )
            };

            // 1. Client with null splinePath / id / world / mesh / roadSplines: defers safely without calling _setSpline.
            for (sp_ok, id_ok, w, m, r) in [
                (false, false, true, true, true),
                (true, false, true, true, true),
                (true, true, false, false, false),
                (true, true, true, false, false),
                (true, true, true, true, false),
            ] {
                let (stop, sc, _, sp) =
                    run_update(false, false, false, sp_ok, id_ok, w, m, r, true);
                assert_eq!(stop, upd_ret, "{tag} defer ({sp_ok},{id_ok},{w},{m},{r})");
                assert!(
                    sc.is_empty(),
                    "{tag} must not call _setSpline when ({sp_ok},{id_ok},{w},{m},{r})"
                );
                assert_eq!(sp, V::Null, "{tag}");
            }

            // 2. Client with ready world.mesh.roadSplines, road not in map yet: calls _setSpline, retries next frame.
            let (stop, sc, _, sp) =
                run_update(false, false, false, true, true, true, true, true, false);
            assert_eq!(stop, upd_ret, "{tag} road not ready");
            assert_eq!(sc.len(), 1, "{tag}");
            assert_eq!(sc[0][1], V::S("road_1".into()), "{tag}");
            assert_eq!(sp, V::Null, "{tag}");

            // 3. Client with ready world.mesh.roadSplines and road found: hydrates spline and proceeds past JNull!
            let (stop, sc, _, sp) =
                run_update(false, false, false, true, true, true, true, true, true);
            assert_eq!(stop, upd_after_jnull, "{tag} road ready proceeds");
            assert_eq!(sc.len(), 1, "{tag}");
            assert_eq!(sc[0][1], V::S("road_1".into()), "{tag}");
            assert_ne!(sp, V::Null, "{tag} reg7 refreshed");

            // 4. Host (isAuth == true): never calls _setSpline, keeps vanilla early return.
            let (stop, sc, _, _) =
                run_update(true, false, false, true, true, true, true, true, true);
            assert_eq!(stop, upd_ret, "{tag} host stays vanilla");
            assert!(sc.is_empty(), "{tag} host must not call _setSpline");

            // 5. Client with existing spline: fast path skips _setSpline and proceeds.
            let (stop, sc, _, sp) =
                run_update(false, false, true, true, true, true, true, true, true);
            assert_eq!(stop, upd_after_jnull, "{tag} fast path");
            assert!(sc.is_empty(), "{tag} fast path skips _setSpline");
            assert_ne!(sp, V::Null, "{tag}");

            // 6. Client fleeing: takes vanilla fleeing branch (super.update -> op 4 Ret), never touches _setSpline.
            let (stop, sc, sup, _) =
                run_update(false, true, false, true, true, true, true, true, true);
            assert_eq!(stop, 4, "{tag} fleeing branch");
            assert!(sc.is_empty(), "{tag}");
            assert_eq!(sup.len(), 1, "{tag}");

            // Part B: Caravan.getUnitsFollowers
            let orig_gf = &orig.functions[p.followers_fi];
            let Opcode::Call2 {
                fun: fn_alloc_raw, ..
            } = orig_gf.ops[2]
            else {
                panic!("{tag} alloc_raw");
            };
            let Opcode::Call1 {
                fun: fn_alloc_arr, ..
            } = orig_gf.ops[4]
            else {
                panic!("{tag} alloc_arr");
            };
            let Opcode::Call2 {
                fun: fn_has_tag, ..
            } = orig_gf.ops[21]
            else {
                panic!("{tag} has_tag");
            };
            let Opcode::Call2 { fun: fn_push, .. } = orig_gf.ops[24] else {
                panic!("{tag} push");
            };
            let gf_fn = code.functions[p.followers_fi].findex;

            // B1. super.getUnitsFollowers returns null -> Caravan.getUnitsFollowers returns null!
            {
                let mut sim = Sim::new(
                    &code,
                    code.functions.len(),
                    move |c, fun, _| {
                        if fun == fn_alloc_raw {
                            return Some(c.obj(&[]));
                        }
                        if fun == fn_alloc_arr {
                            return Some(c.arr(f_arr_len, f_arr_raw, vec![]));
                        }
                        if fun == roaming_followers {
                            return Some(V::Null);
                        }
                        None
                    },
                    |_, _, _| unreachable!(),
                );
                let caravan = sim.c.obj(&[]);
                assert_eq!(sim.run(gf_fn, vec![caravan]), V::Null, "{tag} null super");
            }

            // B2. super.getUnitsFollowers returns [guard, pony] -> filters pony, returns [guard]!
            {
                let mut sim = Sim::new(
                    &code,
                    code.functions.len(),
                    move |c, fun, args| {
                        if fun == fn_alloc_raw {
                            return Some(c.obj(&[]));
                        }
                        if fun == fn_alloc_arr {
                            return Some(c.arr(f_arr_len, f_arr_raw, vec![]));
                        }
                        if fun == roaming_followers {
                            let guard = c.obj(&[]);
                            let pony = c.obj(&[]);
                            c.put("pony", &format!("{pony:?}"), V::B(true));
                            c.put("guard", "u", guard.clone());
                            return Some(c.arr(f_arr_len, f_arr_raw, vec![guard, pony]));
                        }
                        if fun == fn_has_tag {
                            return Some(V::B(
                                c.map("pony", &format!("{:?}", args[0])) == V::B(true),
                            ));
                        }
                        if fun == fn_push {
                            c.log.push(("push", vec![args[1].clone()]));
                            return Some(V::I(1));
                        }
                        None
                    },
                    |_, _, _| unreachable!(),
                );
                let caravan = sim.c.obj(&[]);
                let ret = sim.run(gf_fn, vec![caravan]);
                assert_ne!(ret, V::Null, "{tag} non-null super returns array");
                let guard = sim.c.map("guard", "u");
                assert_eq!(sim.c.take("push"), vec![vec![guard]], "{tag} filtered loop");
            }
        }
    }
}
