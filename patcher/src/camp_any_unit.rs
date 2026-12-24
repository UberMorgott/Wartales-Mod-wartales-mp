// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Co-op: in camp any player may move any party unit, assign it to a camp tool
// (workshop, kitchen, guard, rest slot...) and send it between camp and reserve.
//
// Vanilla gates these camp actions on `st.Unit.isControllable()`, which outside
// battle is `isOwnedBy(game.me)`, i.e. unowned or owned by me. The gates are
// client-side UI only:
//
//   G1 CampEntryEntity.canDrag (CampEntryEntity.hx:739)
//        case Unit(u): return u.isControllable();
//      the drag gate; one drag both moves a unit and assigns it (a drop on a
//      tool is GridData.moveEntry(..., assigned = Tool(t))).
//   G2 CampMode reserve thumbnail tip closure (CampMode.hx:115)
//        the "send to camp" action is added only if u.isControllable()
//   G3 CampMode reserve thumbnail click closure (CampMode.hx:137)
//        if (u.isControllable()) { camp.sendToCamp(u); syncReserve(); }
//   G4 Camp.removeUnit (Camp.hx:1338)
//        if (u.isControllable()) camp.sendToReserve(u, null);
//   G5 ui.win.tavern.TavernMenu.assignUnit
//        In co-op (`this.game != null && this.game.get_isMulti()`), set
//        `conds.allUnits = true` on the ChooseUnit condition object so any
//        player can assign any party companion in the tavern. Solo stays vanilla.
//
// The host checks no ownership on the RPCs behind them (GridData.netMoveEntry,
// Camp.sendToCamp / sendToReserve: State.networkAllow accepts every RPC, the
// impls test only geometry / flags), so a non-owner's request is already
// accepted and replicated; only the local gates refuse it.
//
// G1 accepts all units: vanilla permits unowned tavern staff and co-op adds
// every owned unit. TavernEntryEntity.canDrag still checks edit mode and job
// after its super call. G2..G4 remain party-only (isPlayer). G5 sets
// `conds.allUnits = true` in co-op only, leaving `customUnits`, `onEval`,
// `isAvailable`, `getAssignReasons` and solo behavior untouched. Battle checks
// are untouched.
//
// Sites are matched structurally (CampEntryEntity.canDrag, CampWindow.syncReserve's
// tip/click closures, Camp.removeUnit, TavernMenu.assignUnit); every site must
// match cleanly, else the pass is skipped (logged).

use super::asm::Asm;
use super::*;
use hlbc::types::ValBool;

/// Human labels for the four gated call sites, in order: G1..G4.
const LABELS: [&str; 4] = [
    "CampEntryEntity.canDrag",
    "CampWindow.syncReserve tip",
    "CampWindow.syncReserve click",
    "Camp.removeUnit",
];

struct TavernPlan {
    fi: usize,
    /// Op index of `ToVirtual` on the `conds` object right after `DynSet["trait"]`.
    at: usize,
    conds_reg: Reg,
    game_t: RefType,
    bool_t: RefType,
    null_bool_t: RefType,
    menu_game: RefField,
    get_is_multi: RefFun,
    all_units_str: RefString,
}

struct Plan {
    /// (function index, op index) per LABELS entry, in order.
    sites: Vec<(usize, usize)>,
    is_player: RefFun,
    tavern: TavernPlan,
}

fn only_ctrl_call(f: &Function, is_ctrl: RefFun, what: &str) -> Result<usize> {
    let hits: Vec<usize> = f
        .ops
        .iter()
        .enumerate()
        .filter_map(|(i, op)| {
            matches!(op, Opcode::Call1 { fun, .. } if *fun == is_ctrl).then_some(i)
        })
        .collect();
    let [at] = hits[..] else {
        bail!("{} isControllable calls in {what}, expected 1", hits.len());
    };
    Ok(at)
}

fn plan(code: &Bytecode) -> Result<Plan> {
    let bool_t = prim_type(code, "bool", |t| matches!(t, Type::Bool))?;
    let void_t = prim_type(code, "void", |t| matches!(t, Type::Void))?;
    let obj2_t = obj_type(code, "h2d.Object")?;
    let unit_t = obj_type(code, "st.Unit")?;
    let ctrl = method(code, unit_t, "isControllable")?;
    let player = method(code, unit_t, "isPlayer")?;
    for f in [ctrl, player] {
        if fun_args(code, f) != [unit_t] || f.t.as_fun(code).map(|t| t.ret) != Some(bool_t) {
            bail!("st.Unit fn@{} is not (st.Unit) -> bool", f.findex.0);
        }
    }
    let is_ctrl = ctrl.findex;

    // G1: CampEntryEntity.canDrag
    let can_drag = method(
        code,
        obj_type(code, "world.camp.CampEntryEntity")?,
        "canDrag",
    )?;
    let g1 = (
        fun_index(code, can_drag.findex)?,
        only_ctrl_call(can_drag, is_ctrl, LABELS[0])?,
    );
    if !matches!(can_drag.ops.get(g1.1.saturating_sub(2)..=g1.1 + 1),
        Some([Opcode::EnumField { dst: unit, .. }, Opcode::NullCheck { reg },
              Opcode::Call1 { dst, arg0, .. }, Opcode::Ret { ret }])
            if unit == reg && unit == arg0 && dst == ret)
    {
        bail!("unexpected unit branch in CampEntryEntity.canDrag");
    }

    // G2 & G3: CampWindow.syncReserve's reserve thumbnail tip (-> h2d.Object) and click (-> Void) closures
    let sync_res = method(
        code,
        obj_type(code, "world.camp.CampWindow")?,
        "syncReserve",
    )?;
    let (mut tips, mut clicks) = (Vec::new(), Vec::new());
    let mut seen = Vec::new();
    for op in &sync_res.ops {
        let Opcode::InstanceClosure { fun, .. } = op else {
            continue;
        };
        let fi = fun_index(code, *fun)?;
        if seen.contains(&fi) {
            continue;
        }
        seen.push(fi);
        let f = &code.functions[fi];
        let hits: Vec<usize> = f
            .ops
            .iter()
            .enumerate()
            .filter_map(|(i, o)| {
                matches!(o, Opcode::Call1 { fun, .. } if *fun == is_ctrl).then_some(i)
            })
            .collect();
        if hits.is_empty() {
            continue;
        }
        let ret = f.t.as_fun(code).map(|t| t.ret);
        for at in hits {
            if ret == Some(obj2_t) {
                tips.push((fi, at));
            } else if ret == Some(void_t) {
                clicks.push((fi, at));
            } else {
                bail!(
                    "unexpected isControllable closure fn@{} in syncReserve",
                    f.findex.0
                );
            }
        }
    }
    let [g2] = tips[..] else {
        bail!(
            "{} isControllable calls in {}, expected 1",
            tips.len(),
            LABELS[1]
        );
    };
    let [g3] = clicks[..] else {
        bail!(
            "{} isControllable calls in {}, expected 1",
            clicks.len(),
            LABELS[2]
        );
    };

    // G4: Camp.removeUnit
    let remove_unit = method(code, obj_type(code, "st.player.Camp")?, "removeUnit")?;
    let g4 = (
        fun_index(code, remove_unit.findex)?,
        only_ctrl_call(remove_unit, is_ctrl, LABELS[3])?,
    );

    // G5: ui.win.tavern.TavernMenu.assignUnit — conds.allUnits = true in co-op
    let tavern_menu_t = obj_type(code, "ui.win.tavern.TavernMenu")?;
    let game_t = obj_type(code, "Game")?;
    let null_bool_t = prim_type(
        code,
        "Null<bool>",
        |t| matches!(t, Type::Null(inner) if *inner == bool_t),
    )?;
    let menu_game = typed(code, tavern_menu_t, "game", game_t)?;
    let get_is_multi = method(code, game_t, "get_isMulti")?;
    if fun_args(code, get_is_multi) != [game_t]
        || get_is_multi.t.as_fun(code).map(|t| t.ret) != Some(bool_t)
    {
        bail!(
            "Game.get_isMulti fn@{} is not (Game) -> bool",
            get_is_multi.findex.0
        );
    }
    let trait_str = string_index(code, "trait")?;
    let all_units_str = string_index(code, "allUnits")?;
    let assign_unit = method(code, tavern_menu_t, "assignUnit")?;
    let tavern_fi = fun_index(code, assign_unit.findex)?;
    let conds_hits: Vec<(usize, Reg)> = assign_unit
        .ops
        .windows(3)
        .enumerate()
        .filter_map(|(i, w)| match w {
            [Opcode::New { dst: o0 }, Opcode::DynSet {
                obj: o1,
                field,
                src: _,
            }, Opcode::ToVirtual { dst: virt, src: o2 }]
                if o0 == o1 && o1 == o2 && *field == trait_str =>
            {
                let dyn_ok = matches!(
                    assign_unit.regs.get(o0.0 as usize).map(|t| &code.types[t.0]),
                    Some(Type::DynObj)
                );
                let virt_ok = matches!(
                    assign_unit.regs.get(virt.0 as usize).map(|t| &code.types[t.0]),
                    Some(Type::Virtual { fields })
                        if fields.iter().any(|f| s(code, f.name) == "trait")
                            && fields.iter().any(|f| s(code, f.name) == "allUnits" && f.t == null_bool_t)
                );
                (dyn_ok && virt_ok).then_some((i + 2, *o0))
            }
            _ => None,
        })
        .collect();
    let [(tavern_at, conds_reg)] = conds_hits[..] else {
        bail!(
            "expected 1 conds DynSet[\"trait\"] -> ToVirtual in TavernMenu.assignUnit, found {}",
            conds_hits.len()
        );
    };
    if (0..assign_unit.ops.len()).any(|i| jump_targets(assign_unit, i).contains(&tavern_at)) {
        bail!("unexpected jump to TavernMenu.assignUnit op {tavern_at}");
    }

    Ok(Plan {
        sites: vec![g1, g2, g3, g4],
        is_player: player.findex,
        tavern: TavernPlan {
            fi: tavern_fi,
            at: tavern_at,
            conds_reg,
            game_t,
            bool_t,
            null_bool_t,
            menu_game,
            get_is_multi: get_is_multi.findex,
            all_units_str,
        },
    })
}

fn apply(code: &mut Bytecode, p: &Plan) {
    for (gate, (&(fi, i), label)) in p.sites.iter().zip(LABELS).enumerate() {
        let f = &mut code.functions[fi];
        let Opcode::Call1 { dst, arg0, .. } = f.ops[i] else {
            unreachable!()
        };
        f.ops[i] = if gate == 0 {
            Opcode::Bool {
                dst,
                value: ValBool(true),
            }
        } else {
            Opcode::Call1 {
                dst,
                fun: p.is_player,
                arg0,
            }
        };
        eprintln!(
            "patched camp any unit fn@{} op {i} ({label}): isControllable -> {}",
            f.findex.0,
            if gate == 0 { "true" } else { "isPlayer" }
        );
    }

    // G5: TavernMenu.assignUnit — if (this.game != null && this.game.get_isMulti()) conds.allUnits = true;
    let t = &p.tavern;
    let f = &mut code.functions[t.fi];
    let r_game = new_reg(f, t.game_t);
    let r_multi = new_reg(f, t.bool_t);
    let r_nb = new_reg(f, t.null_bool_t);
    let mut a = Asm::new();
    a.op(Opcode::GetThis {
        dst: r_game,
        field: t.menu_game,
    });
    a.jmp(
        Opcode::JNull {
            reg: r_game,
            offset: 0,
        },
        "done",
    );
    a.op(Opcode::Call1 {
        dst: r_multi,
        fun: t.get_is_multi,
        arg0: r_game,
    });
    a.jmp(
        Opcode::JFalse {
            cond: r_multi,
            offset: 0,
        },
        "done",
    );
    a.op(Opcode::Bool {
        dst: r_multi,
        value: ValBool(true),
    });
    a.op(Opcode::ToDyn {
        dst: r_nb,
        src: r_multi,
    });
    a.op(Opcode::DynSet {
        obj: t.conds_reg,
        field: t.all_units_str,
        src: r_nb,
    });
    a.label("done");
    insert_ops(f, t.at, a.finish());
    eprintln!(
        "patched camp any unit fn@{} op {} (TavernMenu.assignUnit): co-op conds.allUnits = true",
        f.findex.0, t.at
    );
}

/// Lets any co-op player drag / assign / reserve any party unit in camp, or
/// leaves `code` untouched and logs why.
pub(crate) fn patch_camp_any_unit(code: &mut Bytecode) {
    match plan(code) {
        Ok(p) => apply(code, &p),
        Err(e) => crate::skipped(format!("camp any unit skipped: {e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;

    const SDLBOOT: &str = r"D:\Steam\steamapps\common\Wartales\sdlboot.dat";
    const TAVERN_INS_LEN: usize = 7;

    /// Four single-op camp changes plus the TavernMenu.assignUnit co-op splice on
    /// both HL and SDL images. A second pass is a no-op.
    #[test]
    fn patches_installed_game() {
        for (tag, path) in [("hlboot", HLBOOT), ("sdlboot", SDLBOOT)] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let orig = read(&image);
            let p = plan(&orig).unwrap_or_else(|e| panic!("{tag}: {e:#}"));
            assert_eq!(p.sites.len(), 4, "{tag}");
            let mut fis: Vec<usize> = p.sites.iter().map(|s| s.0).collect();
            fis.push(p.tavern.fi);
            let mut code = read(&image);
            patch_camp_any_unit(&mut code);
            let patched = write(&code);
            let back = read(&patched);

            assert_eq!(back.functions.len(), orig.functions.len(), "{tag}");
            for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
                let same_fn = format!("{:?}", a.ops) == format!("{:?}", b.ops)
                    && a.regs == b.regs
                    && a.debug_info == b.debug_info;
                assert_eq!(
                    same_fn,
                    !fis.contains(&i),
                    "{tag} function #{i} (fn@{})",
                    a.findex.0
                );
            }
            for (gate, &(fi, at)) in p.sites.iter().enumerate() {
                let (a, b) = (&orig.functions[fi], &back.functions[fi]);
                assert_eq!(a.ops.len(), b.ops.len(), "{tag}");
                assert_eq!(a.regs, b.regs, "{tag}");
                for (i, (x, y)) in a.ops.iter().zip(&b.ops).enumerate() {
                    let differs = format!("{x:?}") != format!("{y:?}");
                    assert_eq!(differs, i == at, "{tag} fn@{} op {i}", a.findex.0);
                }
                match (&a.ops[at], &b.ops[at]) {
                    (
                        Opcode::Call1 { dst, .. },
                        Opcode::Bool {
                            dst: result,
                            value: ValBool(true),
                        },
                    ) if gate == 0 => assert_eq!(dst, result),
                    (
                        Opcode::Call1 {
                            dst: d0, arg0: r0, ..
                        },
                        Opcode::Call1 {
                            dst: d1,
                            fun,
                            arg0: r1,
                        },
                    ) if gate != 0 => {
                        assert_eq!((d0, r0), (d1, r1));
                        assert_eq!(*fun, p.is_player);
                    }
                    other => panic!("{tag} unexpected site ops {other:?}"),
                }
            }

            let (ta, tb) = (&orig.functions[p.tavern.fi], &back.functions[p.tavern.fi]);
            shifted(ta, tb, p.tavern.at, TAVERN_INS_LEN);
            check_flow(tb);
            check_types(&back, tb, p.tavern.at..p.tavern.at + TAVERN_INS_LEN);
            assert!(
                unreachable_ops(tb).is_empty(),
                "{tag} TavernMenu.assignUnit dead ops"
            );
            assert!(
                crate::jit_names::offending(&back).is_empty(),
                "{tag} jit_names offending"
            );

            let mut again = read(&patched);
            assert!(plan(&again).is_err(), "{tag} double plan should fail");
            patch_camp_any_unit(&mut again);
            assert!(write(&again) == patched, "{tag} double patch mutated bytes");
        }
    }

    #[test]
    fn drag_accepts_unowned_staff_and_owned_units() {
        use crate::testsim::{Sim, V};
        for path in [HLBOOT, SDLBOOT] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let p = plan(&code).unwrap();
            apply(&mut code, &p);
            let drag = &code.functions[p.sites[0].0];
            let entry = field(&code, drag.regs[0], "entry").unwrap().0;
            let Opcode::Field { field: content, .. } = drag.ops[2] else {
                panic!("expected grid entry content read");
            };
            let owner = field(&code, obj_type(&code, "st.Unit").unwrap(), "owner")
                .unwrap()
                .0;
            let mut sim = Sim::new(
                &code,
                code.functions.len(),
                |_, _, _| None,
                |_, _, _| unreachable!(),
            );
            for player in [V::Null, sim.c.obj(&[])] {
                let unit = sim.c.obj(&[(owner, player)]);
                let value = sim.c.enm(0, vec![unit]);
                let grid = sim.c.obj(&[(content, value)]);
                let entity = sim.c.obj(&[(entry, grid)]);
                assert_eq!(sim.run(drag.findex, vec![entity]), V::B(true));
            }
        }
    }

    /// TavernMenu.assignUnit sets conds.allUnits = true in co-op and leaves it
    /// unset in solo (or when this.game is null), on both HL and SDL images.
    #[test]
    fn tavern_assign_sets_all_units_in_coop_only() {
        use crate::testsim::{Sim, V};
        for (tag, path) in [("hlboot", HLBOOT), ("sdlboot", SDLBOOT)] {
            let Ok(image) = std::fs::read(path) else {
                continue;
            };
            let mut code = read(&image);
            let p = plan(&code).unwrap_or_else(|e| panic!("{tag}: {e:#}"));
            apply(&mut code, &p);

            let t = &p.tavern;
            let f = &code.functions[t.fi];
            let fn_id = f.findex;
            let nregs = f.regs.len();
            let start = t.at - 2; // New { dst: conds_reg }
            let stop = t.at + TAVERN_INS_LEN + 1; // right after ToVirtual
            let Opcode::ToVirtual { dst: virt_reg, .. } = f.ops[t.at + TAVERN_INS_LEN] else {
                panic!("{tag} expected shifted ToVirtual");
            };
            let get_is_multi = t.get_is_multi;

            for (label, has_game, is_multi, want_all) in [
                ("coop", true, true, V::B(true)),
                ("solo", true, false, V::Null),
                ("null_game", false, true, V::Null),
            ] {
                let mut sim = Sim::new(
                    &code,
                    code.functions.len(),
                    move |_, fun, _| (fun == get_is_multi).then_some(V::B(is_multi)),
                    |_, _, _| unreachable!(),
                );
                let game = if has_game { sim.c.obj(&[]) } else { V::Null };
                let menu = sim.c.obj(&[(t.menu_game, game)]);
                let mut regs = vec![V::Null; nregs];
                regs[0] = menu;
                regs[1] = V::S("Cook".into());
                let pc = sim.span(fn_id, &mut regs, start, &[stop]);
                assert_eq!(pc, stop, "{tag} {label}");
                let conds = &regs[virt_reg.0 as usize];
                assert_eq!(
                    sim.c.key_get(conds, "dtrait"),
                    V::S("Cook".into()),
                    "{tag} {label}"
                );
                assert_eq!(sim.c.key_get(conds, "dallUnits"), want_all, "{tag} {label}");
            }
        }
    }

    /// A missing site (G2 or TavernMenu.assignUnit) refuses the whole pass and
    /// leaves the image as it was.
    #[test]
    fn refuses_missing_site() {
        let Some(image) = game() else { return };
        let p = plan(&read(&image)).expect("plan");
        let (g2_fi, g2_at) = p.sites[1];
        let (tav_fi, tav_at) = (p.tavern.fi, p.tavern.at);
        let is_player = p.is_player;
        let breakers: [Breaker; 2] = [
            (
                "G2 syncReserve tip",
                Box::new(move |code: &mut Bytecode| {
                    if let Opcode::Call1 { fun, .. } = &mut code.functions[g2_fi].ops[g2_at] {
                        *fun = is_player;
                    }
                }),
            ),
            (
                "G5 TavernMenu.assignUnit",
                Box::new(move |code: &mut Bytecode| {
                    code.functions[tav_fi].ops[tav_at] = Opcode::Nop;
                }),
            ),
        ];
        for (name, break_it) in breakers {
            let mut code = read(&image);
            break_it(&mut code);
            let before = write(&code);
            assert!(plan(&code).is_err(), "{name}");
            patch_camp_any_unit(&mut code);
            assert!(write(&code) == before, "{name}");
        }
    }
}
