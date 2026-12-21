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
//
// The host checks no ownership on the RPCs behind them (GridData.netMoveEntry,
// Camp.sendToCamp / sendToReserve: State.networkAllow accepts every RPC, the
// impls test only geometry / flags), so a non-owner's request is already
// accepted and replicated; only the local gates refuse it.
//
// G1 accepts all units: vanilla permits unowned tavern staff and co-op adds
// every owned unit. TavernEntryEntity.canDrag still checks edit mode and job
// after its super call. G2..G4 remain party-only (isPlayer). All four edits
// keep the original registers and control flow. Battle checks are untouched.
//
// Sites are matched structurally (CampEntryEntity.canDrag, CampWindow.syncReserve's
// tip/click closures, Camp.removeUnit); exactly one call per site and four in all
// are required, else the pass is skipped (logged).

use super::*;
use hlbc::types::ValBool;

/// Human labels for the four gated call sites, in order: G1..G4.
const LABELS: [&str; 4] = [
    "CampEntryEntity.canDrag",
    "CampWindow.syncReserve tip",
    "CampWindow.syncReserve click",
    "Camp.removeUnit",
];

struct Plan {
    /// (function index, op index) per LABELS entry, in order.
    sites: Vec<(usize, usize)>,
    is_player: RefFun,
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

    Ok(Plan {
        sites: vec![g1, g2, g3, g4],
        is_player: player.findex,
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

    /// Exactly four single-op changes. A second pass is a no-op.
    #[test]
    fn patches_installed_game() {
        let Some(image) = game() else { return };
        let orig = read(&image);
        let p = plan(&orig).expect("plan");
        assert_eq!(p.sites.len(), 4);
        let fis: Vec<usize> = p.sites.iter().map(|s| s.0).collect();
        let mut code = read(&image);
        patch_camp_any_unit(&mut code);
        let patched = write(&code);
        let back = read(&patched);

        assert_eq!(back.functions.len(), orig.functions.len());
        for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            let same = format!("{:?}", a.ops) == format!("{:?}", b.ops)
                && a.regs == b.regs
                && a.debug_info == b.debug_info;
            assert_eq!(same, !fis.contains(&i), "function #{i} (fn@{})", a.findex.0);
        }
        for (gate, &(fi, at)) in p.sites.iter().enumerate() {
            let (a, b) = (&orig.functions[fi], &back.functions[fi]);
            assert_eq!(a.ops.len(), b.ops.len());
            assert_eq!(a.regs, b.regs);
            for (i, (x, y)) in a.ops.iter().zip(&b.ops).enumerate() {
                let differs = format!("{x:?}") != format!("{y:?}");
                assert_eq!(differs, i == at, "fn@{} op {i}", a.findex.0);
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
                other => panic!("unexpected site ops {other:?}"),
            }
        }

        let mut again = read(&patched);
        assert!(plan(&again).is_err());
        patch_camp_any_unit(&mut again);
        assert!(write(&again) == patched);
    }

    #[test]
    fn drag_accepts_unowned_staff_and_owned_units() {
        use crate::testsim::{Sim, V};
        for path in [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"] {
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

    /// A missing site (here: G2 already gone) refuses the whole pass and leaves
    /// the image as it was.
    #[test]
    fn refuses_missing_site() {
        let Some(image) = game() else { return };
        let p = plan(&read(&image)).expect("plan");
        let mut code = read(&image);
        let (fi, at) = p.sites[1];
        if let Opcode::Call1 { fun, .. } = &mut code.functions[fi].ops[at] {
            *fun = p.is_player;
        }
        let before = write(&code);
        assert!(plan(&code).is_err());
        patch_camp_any_unit(&mut code);
        assert!(write(&code) == before);
    }
}
