// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Guard: wartales-mp never changes DLC ownership. After the full patch chain the
// DLL runs (the one-byte patches of winmm/src/hlpatch.rs, then patch_image),
// every DLC function is byte-identical to the game's, and no other function
// gains or loses a call to one (the gate sites: Place.doEnter, Region.discover,
// dialogs, ...).

// The DLL's own one-byte patch table, compiled in here for the test only.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../winmm/src/hlpatch.rs"]
mod hlpatch;

#[cfg(test)]
mod tests {
    use crate::asm::testutil::{game, read};
    use crate::*;

    /// The vanilla DLC model: Steam ownership (`hasDLC`, `getDlcs`), each
    /// player's synced, signed list (`setDlcs*`, `checkSignature`, `hasDlc`,
    /// `BasePlayer.globalUpdate`), the party-wide gate (`hasFeature*`,
    /// `getPlayersWithoutDlc`), the save's "used DLC" marker (`insertWtdc`,
    /// `clearWtdc`, `set_wtdc*`) and the load checks (`checkDLCs`, `hasDLCs`,
    /// `LobbyState.missingDlcs` / `canStart`).
    const DLC_FNS: &[&str] = &[
        "hasDlc",
        "checkSignature",
        "getDlcSignature",
        "setDlcs",
        "setDlcs__impl",
        "set_pwtdc",
        "set_pwtdcSignature",
        "hasFeature",
        "hasFeatureConst",
        "hasFeatureCraft",
        "consumeFeature",
        "getPlayersWithoutDlc",
        "insertWtdc",
        "clearWtdc",
        "set_wtdc",
        "set_wtdcSignature",
        "missingDlcs",
        "checkDLCs",
        "hasDLCs",
        "getDlcs",
        "hasDLC",
    ];

    fn same(a: &Function, b: &Function) -> bool {
        format!("{:?}", a.ops) == format!("{:?}", b.ops)
            && a.regs == b.regs
            && a.debug_info == b.debug_info
    }

    /// Functions `f` refers to directly (calls and closures).
    fn refs(f: &Function) -> Vec<RefFun> {
        f.ops
            .iter()
            .filter_map(|op| match op {
                Opcode::Call0 { fun, .. }
                | Opcode::Call1 { fun, .. }
                | Opcode::Call2 { fun, .. }
                | Opcode::Call3 { fun, .. }
                | Opcode::Call4 { fun, .. }
                | Opcode::CallN { fun, .. }
                | Opcode::StaticClosure { fun, .. }
                | Opcode::InstanceClosure { fun, .. } => Some(*fun),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn dlc_untouched() {
        let Some(image) = game() else { return };
        check_image(image);
    }

    #[test]
    fn dlc_untouched_opengl() {
        let path = std::path::Path::new(crate::asm::testutil::HLBOOT).with_file_name("sdlboot.dat");
        if let Ok(image) = std::fs::read(path) {
            check_image(image);
        }
    }

    fn check_image(image: Vec<u8>) {
        let mut img = image.clone();
        super::hlpatch::apply(&mut img).expect("hlpatch");
        let orig = read(&image);
        let back = read(&patch_image(&img).expect("patch chain"));
        for (class, name) in [
            ("st.player.Fief", "isAvailable"),
            ("st.player.fief.FiefCity", "checkEnter"),
        ] {
            let t = obj_type(&orig, class).unwrap();
            let a = method(&orig, t, name).unwrap();
            let b = method(&back, t, name).unwrap();
            assert_eq!(a.findex, b.findex);
            assert!(same(a, b), "{class}.{name} changed");
        }

        let bp_t = obj_type(&orig, "ent.BasePlayer").unwrap();
        let lobby_t = obj_type(&orig, "LobbyState").unwrap();
        let mut dlc: Vec<usize> = (0..orig.functions.len())
            .filter(|&i| DLC_FNS.contains(&s(&orig, orig.functions[i].name)))
            .collect();
        for (t, name) in [(bp_t, "globalUpdate"), (lobby_t, "canStart")] {
            let f = method(&orig, t, name).unwrap().findex;
            dlc.push(orig.functions.iter().position(|g| g.findex == f).unwrap());
        }
        // Every name resolves: a rename in a game update must fail here, not pass.
        for name in DLC_FNS {
            assert!(
                dlc.iter()
                    .any(|&i| s(&orig, orig.functions[i].name) == *name),
                "{name} not found"
            );
        }
        for &i in &dlc {
            let (a, b) = (&orig.functions[i], &back.functions[i]);
            assert_eq!(a.findex, b.findex);
            assert!(
                same(a, b),
                "DLC fn {}@{} changed",
                s(&orig, a.name),
                a.findex.0
            );
        }

        // No function gains or loses a direct reference to a DLC function.
        let dlc_f: Vec<RefFun> = dlc.iter().map(|&i| orig.functions[i].findex).collect();
        let count = |f: &Function| refs(f).iter().filter(|r| dlc_f.contains(r)).count();
        for (a, b) in orig.functions.iter().zip(&back.functions) {
            assert_eq!(
                count(a),
                count(b),
                "fn {}@{}: DLC calls changed",
                s(&orig, a.name),
                a.findex.0
            );
        }
        for b in &back.functions[orig.functions.len()..] {
            assert_eq!(count(b), 0, "new fn@{} calls a DLC fn", b.findex.0);
        }
        eprintln!(
            "{} DLC fns byte-identical after the full patch chain",
            dlc.len()
        );
    }
}
