// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Co-op party inventory: item costs paid from every player's inventory.
//
// Vanilla already has a "with chest" cost path: PlayerInventory.useList(inv,
// list, checkChest = true, cb) pays each `{item, count, quality}` entry from the
// player's own inventory, then the camp chest, then the boat chest (stolen
// stacks first), on the host (a client RPCs BasePlayer.useList when its own
// inventory is short). Crafting, brewing, repairs, healing, alter, boat work and
// Confession dialogs use it; their displays count with hasItemWithChest /
// countWithChest. Classic dialogs pay from the acting player's own inventory only.
//
// Consume (all checkChest callers): useList gets the prologue
//
//   if (checkChest) list = partyPrepare(this, list);
//
// partyPrepare (host only, else returns `list`) checks the WHOLE list first:
// global entries (`isGlobal`) must be held (PlayerInventory.hasItem, as vanilla
// will check them), and every other entry must be covered by own + chest + boat
// (vanilla's own sources) + the other players' inventories. Any shortfall (or a
// party-needing item listed twice) returns `list` untouched, so vanilla fails as
// before and nothing is consumed. Otherwise the part vanilla cannot cover is
// taken from the other players in `state.players` order (Inventory.use with
// stolen stacks first), and a new list asks vanilla for exactly own + chest +
// boat of those entries (entries are never mutated: callers may pass cdb data).
// Vanilla then pays and succeeds. Order: own -> chest -> boat -> other players.
//
// The host's copy of that inventory is lowered at once (partyReserve): the owner
// takes the items a round trip later, and until then a second cost would be paid
// with the same ones.
//
// Inventory.use on another player's inventory now sends the entry's quality too
// (vanilla sends null, and the owner took any stack of that kind).
//
// Dialogs (Dialog.hx): Classic dialogs are treated like Confession ones (vanilla
// type 11143): the choice is allowed when the acting player has the item or the
// party has it (GlobalInventory flags global|me|others|chest, never equipped),
// the cost labels count chest + other players (Fmt.formatItemCost flags
// 256 -> 260), the "same type as" substitution looks at the party too
// (getFormattedItem), and the cost is paid with checkChest = true. Tavern event
// dialogs keep their own tavern stock path.
//
// A player who left (`BasePlayer.connected` false) stays in `state.players`, but
// nobody can take items out of their inventory: partyPrepare skips them, and so do
// the counts below (F_LIVE).
//
// Displays: hasItemWithChest / countWithChest also count the other players
// (patch_party_counts); the injury heal panel's remedy list and the injury
// tooltip's "remedy available" test (inlined GlobalInventory iterations, flags
// player|chest) and with-chest cost buttons (Button.syncText, Debrief) do too
// (patch_party_lists). The heal itself pays with useList(checkChest = true).
// Recipe ingredient rows (ItemsRecipe: Grimoire cells, item tooltips) test with
// hasItemWithChest instead of the own inventory (patch_party_recipes); crafting
// already pays with useList(checkChest = true). Grimoire learn costs stay own-only:
// the host pays them per entry with tryUse on the acting player's inventory.
//
// Activities (patch_party_activities): fishing hooks and lockpicks were counted,
// required and consumed from the acting player's own inventory only. Their counters
// and gates now use countWithChest / hasItemWithChest, and the consuming call goes to
// partyTryUse / partyUse (same signatures as PlayerInventory.tryUse / use): the
// vanilla call when the own inventory holds enough, else a one-entry
// useList(inv, [{item, count}], checkChest = true, cb) — host: partyPrepare + vanilla
// (own -> chest -> boat -> other players); client: vanilla RPCs it to the host.
//
// Validated before editing; a mismatch skips the pass (logged).

use super::asm::*;
use super::*;
use hlbc::types::{RefGlobal, RefInt, ValBool};

/// GlobalInventory item-count flags (GlobalInventory.getItemCount).
const F_GLOBAL: i32 = 1;
const F_PLAYER: i32 = 2;
const F_OTHERS: i32 = 4;
const F_CHEST: i32 = 256;
/// Ours (vanilla uses bits 0-9): F_OTHERS skips players who are not connected.
const F_LIVE: i32 = 1 << 20;
/// The other players a cost can be paid from.
const F_PARTY: i32 = F_OTHERS | F_LIVE;

struct T {
    void: RefType,
    bool_: RefType,
    i32_: RefType,
    dyn_: RefType,
    str_: RefType,
}

struct Consume {
    use_list_fi: usize,
    inv_t: RefType,
    list_t: RefType,
    entry_t: RefType,
    entry_count: RefField,
    entry_item: RefField,
    entry_quality: RefField,
    null_i32: RefType,
    ref_i32: RefType,
    ref_bool: RefType,
    null_bool: RefType,
    type_t: RefType,
    arr_t: RefType,
    alloc: RefFun,
    wrap: RefFun,
    push: RefFun,
    arr_len: RefField,
    arr_raw: (RefField, RefType),
    game_cls: (RefGlobal, RefType),
    game_inst: (RefField, RefType),
    game_auth: RefField,
    game_state: (RefField, RefType),
    get_camp: (RefFun, RefType),
    get_tool: (RefFun, RefType),
    chest_s: RefGlobal,
    light_s: RefGlobal,
    tool_inv: RefField,
    boat_inv: RefField,
    players: (RefField, RefType),
    proxy_array: (RefField, RefType),
    player_t: RefType,
    player_inv: RefField,
    player_conn: RefField,
    count: RefFun,
    use_: RefFun,
    is_global: RefFun,
    has_item: RefFun,
    dbg_file: usize,
}

fn fun_t(code: &Bytecode, f: RefFun) -> Result<TypeFun> {
    let t = code
        .functions
        .iter()
        .find(|g| g.findex == f)
        .map(|g| g.t)
        .or_else(|| code.natives.iter().find(|n| n.findex == f).map(|n| n.t))
        .with_context(|| format!("function @{} not found", f.0))?;
    t.as_fun(code)
        .cloned()
        .with_context(|| format!("function @{} is not a function", f.0))
}

fn types(code: &Bytecode) -> Result<T> {
    let prim = |what, pred: fn(&Type) -> bool| prim_type(code, what, pred);
    Ok(T {
        void: prim("void", |t| matches!(t, Type::Void))?,
        bool_: prim("Bool", |t| matches!(t, Type::Bool))?,
        i32_: prim("I32", |t| matches!(t, Type::I32))?,
        dyn_: prim("Dyn", |t| matches!(t, Type::Dyn))?,
        str_: obj_type(code, "String")?,
    })
}

/// The static `PlayerInventory.useList(inv, list, checkChest, cb)`.
fn find_use_list<'a>(code: &'a Bytecode, t: &T, inv_t: RefType) -> Result<&'a Function> {
    let arr_obj = obj_type(code, "hl.types.ArrayObj")?;
    let hits: Vec<&Function> = code
        .functions
        .iter()
        .filter(|f| {
            s(code, f.name) == "useList"
                && f.t.as_fun(code).is_some_and(|ft| {
                    ft.args.len() == 4
                        && ft.args[0] == inv_t
                        && ft.args[1] == arr_obj
                        && ft.args[2] == t.bool_
                        && ft.ret == t.void
                })
        })
        .collect();
    match hits[..] {
        [f] => Ok(f),
        _ => bail!("expected one PlayerInventory.useList, found {}", hits.len()),
    }
}

fn plan_consume(code: &Bytecode, t: &T) -> Result<Consume> {
    let m = consume_refs(code, t)?;
    if matches!(
        code.functions[m.use_list_fi].ops.first(),
        Some(Opcode::JFalse { cond: Reg(2), .. })
    ) {
        bail!("already applied");
    }
    Ok(m)
}

/// useList and the types / functions its host path uses (patched or not).
fn consume_refs(code: &Bytecode, t: &T) -> Result<Consume> {
    let inv_t = obj_type(code, "st.Inventory")?;
    let ul = find_use_list(code, t, inv_t)?;
    let use_list_fi = fun_index(code, ul.findex)?;
    let list_t = ul.regs[1];
    // The host path: count(this, item, quality, null) per entry, chest via getTool("Chest").
    let mut entry_t = None;
    let mut get_tool = None;
    let mut get_camp = None;
    let mut boat_inv = None;
    let mut tool_inv = None;
    let mut is_global = None;
    let mut has_item = None;
    let mut push = None;
    let mut alloc = None;
    let mut wrap = None;
    let mut light_s = None;
    let mut count = None;
    for (i, op) in ul.ops.iter().enumerate() {
        match op {
            Opcode::ToVirtual { dst, .. } if entry_t.is_none() => {
                entry_t = Some(ul.regs[dst.0 as usize])
            }
            Opcode::Call1 { fun, .. } if fname(code, *fun) == "get_camp" => {
                get_camp = Some((*fun, fun_t(code, *fun)?.ret))
            }
            Opcode::Call3 { fun, .. } if fname(code, *fun) == "getTool" => {
                get_tool = Some((*fun, fun_t(code, *fun)?.ret))
            }
            Opcode::Field { obj, field, .. }
                if field_name(code, ul.regs[obj.0 as usize], *field) == Some("boatInventory") =>
            {
                boat_inv = Some(*field)
            }
            Opcode::Field {
                obj: o_r,
                field,
                dst,
            } if field_name(code, ul.regs[o_r.0 as usize], *field) == Some("inventory")
                && ul.regs[dst.0 as usize] == inv_t
                && super::obj(code, ul.regs[o_r.0 as usize])
                    .map(|o| s(code, o.name))
                    .ok()
                    == Some("st.item.Tool") =>
            {
                tool_inv = Some(*field)
            }
            Opcode::Call2 { fun, .. } if fname(code, *fun) == "isGlobal" => is_global = Some(*fun),
            Opcode::Call4 { fun, .. } if fname(code, *fun) == "hasItem" && has_item.is_none() => {
                has_item = Some(*fun)
            }
            Opcode::Call4 { fun, .. } if fname(code, *fun) == "count" && count.is_none() => {
                count = Some(*fun)
            }
            Opcode::Call2 { fun, .. } if fname(code, *fun) == "push" && push.is_none() => {
                push = Some(*fun)
            }
            Opcode::Call2 { fun, arg0, .. }
                if alloc.is_none()
                    && matches!(code.types[ul.regs[arg0.0 as usize].0], Type::Type) =>
            {
                alloc = Some(*fun);
                // UnsafeCast; Call1 wrap(array) -> ArrayObj
                if let Some(Opcode::Call1 { fun: w, .. }) = ul.ops.get(i + 2) {
                    wrap = Some(*w);
                }
            }
            Opcode::JNotEq { b, .. } if light_s.is_none() => {
                if let Some(Opcode::GetGlobal { global, dst }) = ul.ops.get(i.wrapping_sub(1)) {
                    if dst == b && job_xp::const_str(code, *global) == Some("Light") {
                        light_s = Some(*global);
                    }
                }
            }
            _ => {}
        }
    }
    let entry_t = entry_t.context("useList: no entry virtual")?;
    let ef = |n: &str| field_of_virtual(code, entry_t, n);
    let (entry_count, ct) = ef("count")?;
    let (entry_item, it) = ef("item")?;
    let (entry_quality, null_i32) = ef("quality")?;
    if ct != t.i32_
        || it != t.str_
        || !matches!(code.types[null_i32.0], Type::Null(x) if x == t.i32_)
    {
        bail!("useList entry is not {{count: Int, item: String, quality: Null<Int>}}");
    }
    let (get_tool, get_camp) = (
        get_tool.context("useList: no getTool")?,
        get_camp.context("useList: no get_camp")?,
    );
    let count = count.context("useList: no Inventory.count")?;
    let cft = fun_t(code, count)?;
    if cft.args.len() != 4
        || cft.args[0] != inv_t
        || cft.args[1] != t.str_
        || cft.args[2] != null_i32
        || cft.ret != t.i32_
    {
        bail!("Inventory.count signature changed");
    }
    let ref_bool = cft.args[3];
    let has_item = has_item.context("useList: no hasItem")?;
    let ht = fun_t(code, has_item)?;
    if ht.args.len() != 4 || ht.args[0] != inv_t || ht.args[1] != t.str_ || ht.ret != t.bool_ {
        bail!("PlayerInventory.hasItem signature changed");
    }
    let ref_i32 = ht.args[2];
    if !matches!(code.types[ref_i32.0], Type::Ref(x) if x == t.i32_) || ht.args[3] != null_i32 {
        bail!("PlayerInventory.hasItem arguments changed");
    }
    let is_global = is_global.context("useList: no isGlobal")?;
    let gt = fun_t(code, is_global)?;
    if gt.args != [inv_t, t.str_] {
        bail!("PlayerInventory.isGlobal signature changed");
    }
    let null_bool = gt.ret;
    let use_ = proto(code, inv_t, "use")?;
    let ut = fun_t(code, use_)?;
    if ut.args != [inv_t, t.str_, t.bool_, null_i32, null_i32] {
        bail!("Inventory.use signature changed");
    }
    let alloc = alloc.context("useList: no alloc_array")?;
    let wrap = wrap.context("useList: no array wrap")?;
    let wt = fun_t(code, wrap)?;
    if wt.ret != list_t || wt.args.len() != 1 {
        bail!("array wrap is not (Array) -> ArrayObj");
    }
    let arr_t = wt.args[0];
    let at = fun_t(code, alloc)?;
    let type_t = at.args[0];
    let push = push.context("useList: no push")?;
    let (arr_len, _) = field(code, list_t, "length")?;
    let arr_raw = field(code, list_t, "array")?;
    let gs = game_refs(code)?;
    let (players, players_t) = field(code, gs.2 .1, "players")?;
    let proxy_array = field(code, players_t, "array")?;
    let player_t = obj_type(code, "ent.BasePlayer")?;
    let (player_inv, pit) = field(code, player_t, "inventory")?;
    if pit != inv_t {
        bail!("BasePlayer.inventory is not st.Inventory");
    }
    let player_conn = connected_field(code, player_t)?;
    let dbg_file = ul
        .debug_info
        .as_ref()
        .and_then(|d| d.first())
        .map(|x| x.0)
        .unwrap_or(0);
    Ok(Consume {
        use_list_fi,
        inv_t,
        list_t,
        entry_t,
        entry_count,
        entry_item,
        entry_quality,
        null_i32,
        ref_i32,
        ref_bool,
        null_bool,
        type_t,
        arr_t,
        alloc,
        wrap,
        push,
        arr_len,
        arr_raw,
        game_cls: gs.0,
        game_inst: gs.1,
        game_auth: gs.3,
        game_state: gs.2,
        get_camp,
        get_tool,
        chest_s: existing_str(code, t.str_, "Chest")?,
        light_s: light_s.context("useList: no \"Light\" test")?,
        tool_inv: tool_inv.context("useList: no Tool.inventory")?,
        boat_inv: boat_inv.context("useList: no boatInventory")?,
        players: (players, players_t),
        proxy_array,
        player_t,
        player_inv,
        player_conn,
        count,
        use_,
        is_global,
        has_item,
        dbg_file,
    })
}

type GameRefs = (
    (RefGlobal, RefType),
    (RefField, RefType),
    (RefField, RefType),
    RefField,
);

/// `BasePlayer.connected`: false once a client is lost (replicated by the host).
fn connected_field(code: &Bytecode, player_t: RefType) -> Result<RefField> {
    let (f, t) = field(code, player_t, "connected")?;
    if !matches!(code.types[t.0], Type::Bool) {
        bail!("BasePlayer.connected is not Bool");
    }
    Ok(f)
}

/// Where a GlobalInventory iteration has reached another player.
struct Guard {
    fi: usize,
    at: usize,
    /// The next player of the loop.
    next: usize,
    player: Reg,
    flags: Reg,
    conn: RefField,
    i32_: RefType,
    bool_: RefType,
}

/// Flag edits and the two loops they reach.
type Guarded<T> = (Vec<T>, [Guard; 2]);

/// The `flags & 4` loop over `state.players` in function `fi`:
/// `if (p == me) continue; NullCheck p; <at>`.
fn plan_guard(code: &Bytecode, fi: usize) -> Result<Guard> {
    let f = &code.functions[fi];
    let o = &f.ops;
    let what = s(code, f.name);
    let player_t = obj_type(code, "ent.BasePlayer")?;
    let conn = connected_field(code, player_t)?;
    let mut hits = vec![];
    for i in 0..o.len().saturating_sub(2) {
        let (Some((c, F_OTHERS)), Opcode::And { dst, a, b }, Opcode::JNotEq { a: x, b: y, .. }) =
            (int_value(code, &o[i]), &o[i + 1], &o[i + 2])
        else {
            continue;
        };
        if *b != c || x != dst || *y != c {
            continue;
        }
        let end = jump_targets(f, i + 2)[0].min(o.len());
        for j in i + 3..end.saturating_sub(2) {
            let (Opcode::UnsafeCast { dst: p, .. }, Opcode::JEq { a: q, b: me, .. }) =
                (&o[j], &o[j + 1])
            else {
                continue;
            };
            if p == q
                && f.regs[p.0 as usize] == player_t
                && f.regs[me.0 as usize] == player_t
                && matches!(o[j + 2], Opcode::NullCheck { reg } if reg == *p)
            {
                hits.push(Guard {
                    fi,
                    at: j + 3,
                    next: jump_targets(f, j + 1)[0],
                    player: *p,
                    flags: *a,
                    conn,
                    i32_: f.regs[c.0 as usize],
                    bool_: prim_type(code, "Bool", |t| matches!(t, Type::Bool))?,
                });
            }
        }
    }
    let n = hits.len();
    let (Some(g), 1) = (hits.pop(), n) else {
        bail!("{what}: {n} other-players loops (want 1)");
    };
    if matches!(o[g.at], Opcode::Field { field, obj, .. } if field == conn && obj == g.player) {
        bail!("{what}: already applied");
    }
    if g.next <= g.at || (0..o.len()).any(|i| jump_targets(f, i).contains(&g.at)) {
        bail!("{what}: other-players loop shape");
    }
    Ok(g)
}

/// `if (!p.connected && (flags & F_LIVE) == F_LIVE) continue;`. Vanilla callers
/// (script conditions on unique items) never set F_LIVE and keep counting everyone.
fn apply_guard(code: &mut Bytecode, g: &Guard) {
    let live = int_const(code, F_LIVE);
    let f = &mut code.functions[g.fi];
    let (b, k, x) = (new_reg(f, g.bool_), new_reg(f, g.i32_), new_reg(f, g.i32_));
    insert_ops(
        f,
        g.at,
        vec![
            Opcode::Field {
                dst: b,
                obj: g.player,
                field: g.conn,
            },
            Opcode::JTrue { cond: b, offset: 3 },
            Opcode::Int { dst: k, ptr: live },
            Opcode::And {
                dst: x,
                a: g.flags,
                b: k,
            },
            // op at + 4 -> next + 5
            Opcode::JEq {
                a: x,
                b: k,
                offset: (g.next - g.at) as i32,
            },
        ],
    );
}

/// `$Game` class global, `inst`, `state`, `isAuth`.
fn game_refs(code: &Bytecode) -> Result<GameRefs> {
    let game_t = obj_type(code, "Game")?;
    let o = obj(code, game_t)?;
    let _ = o;
    let cls = obj(code, obj_type(code, "Game")?)?;
    let g = RefGlobal(
        cls.global
            .0
            .checked_sub(1)
            .context("Game: no class global")?,
    );
    let cls_t = code.globals[g.0];
    let (inst, inst_t) = field(code, cls_t, "inst")?;
    if inst_t != game_t {
        bail!("$Game.inst is not Game");
    }
    let state = field(code, game_t, "state")?;
    let (auth, at) = field(code, game_t, "isAuth")?;
    if !matches!(code.types[at.0], Type::Bool) {
        bail!("Game.isAuth is not Bool");
    }
    Ok(((g, cls_t), (inst, inst_t), state, auth))
}

/// The inventory cells as `Inventory.count` / `_use` read and write them.
struct Cells {
    content: RefField,
    proxy_array: (RefField, RefType),
    /// `{chk, count, k: st.Item}` and the view `get_count` takes.
    cell_t: RefType,
    view_t: RefType,
    get_count: RefFun,
    k: (RefField, RefType),
    kind: RefField,
    /// `st.Item`'s quality getter, a virtual call.
    quality: RefField,
    count: RefField,
    chk: RefField,
    /// `chk = count * mul ^ key`
    mul: RefInt,
    key: RefInt,
}

fn plan_cells(code: &Bytecode, t: &T, m: &Consume) -> Result<Cells> {
    let (content, content_t) = field(code, m.inv_t, "content")?;
    let proxy_array = field(code, content_t, "array")?;
    let f = &code.functions[fun_index(code, m.count)?];
    let views: Vec<RefType> = f
        .ops
        .iter()
        .filter_map(|op| match op {
            Opcode::ToVirtual { dst, .. } => Some(f.regs[dst.0 as usize]),
            _ => None,
        })
        .collect();
    let [cell_t, view_t] = views[..] else {
        bail!("Inventory.count: {} casts (want 2)", views.len());
    };
    let get_count = f
        .ops
        .iter()
        .find_map(|op| match op {
            Opcode::Call1 { fun, .. } if fname(code, *fun) == "get_count" => Some(*fun),
            _ => None,
        })
        .context("Inventory.count: no get_count")?;
    let k = field_of_virtual(code, cell_t, "k")?;
    let quality = f
        .ops
        .iter()
        .find_map(|op| match op {
            Opcode::CallMethod { dst, field, args }
                if args.len() == 1
                    && f.regs[args[0].0 as usize] == k.1
                    && f.regs[dst.0 as usize] == t.i32_ =>
            {
                Some(*field)
            }
            _ => None,
        })
        .context("Inventory.count: no quality test")?;
    let (kind, kind_t) = field(code, k.1, "kind")?;
    let (count, count_t) = field_of_virtual(code, cell_t, "count")?;
    let (chk, chk_t) = field_of_virtual(code, cell_t, "chk")?;
    let gt = fun_t(code, get_count)?;
    if kind_t != t.str_
        || count_t != t.i32_
        || chk_t != t.i32_
        || gt.args != [view_t]
        || gt.ret != t.i32_
    {
        bail!("inventory cell layout changed");
    }
    let u = method(code, m.inv_t, "_use")?;
    let (mul, key) = u
        .ops
        .windows(5)
        .find_map(|w| match w {
            [Opcode::Int { ptr: mul, .. }, Opcode::Mul { .. }, Opcode::Int { ptr: key, .. }, Opcode::Xor { .. }, Opcode::SetField { obj, field, .. }]
                if u.regs[obj.0 as usize] == cell_t && *field == chk =>
            {
                Some((*mul, *key))
            }
            _ => None,
        })
        .context("Inventory._use: no cell checksum")?;
    Ok(Cells {
        content,
        proxy_array,
        cell_t,
        view_t,
        get_count,
        k,
        kind,
        quality,
        count,
        chk,
        mul,
        key,
    })
}

/// `partyReserve(inv, item, left, quality)`: lowers this machine's copy of `inv` to
/// `left` items. For another player's inventory `use` only sends the request, so
/// until the owner's answer the host would count, and spend, the same items again.
/// No sync bit is set: the copy stays local and the owner's next sync replaces it.
/// Nothing to do when `use` ran here (the count already is `left`).
/// shortcut: a sync the owner sent just before the request arrives restores the old
/// count for one round trip; counting requests in flight would need an owner reply.
fn add_party_reserve(code: &mut Bytecode, t: &T, m: &Consume, l: &Cells) -> Result<RefFun> {
    let args = vec![m.inv_t, t.str_, t.i32_, m.null_i32];
    let content_t = field(code, m.inv_t, "content")?.1;
    let mut g = Regs(args.clone());
    let (item, left, q) = (Reg(1), Reg(2), Reg(3));
    let (n, i, zero, have, take, x, y) = (
        g.r(t.i32_),
        g.r(t.i32_),
        g.r(t.i32_),
        g.r(t.i32_),
        g.r(t.i32_),
        g.r(t.i32_),
        g.r(t.i32_),
    );
    let (rb, content, proxy, arr, raw, d) = (
        g.r(m.ref_bool),
        g.r(content_t),
        g.r(l.proxy_array.1),
        g.r(m.list_t),
        g.r(m.arr_raw.1),
        g.r(t.dyn_),
    );
    let (cell, view, k, kind, none, v) = (
        g.r(l.cell_t),
        g.r(l.view_t),
        g.r(l.k.1),
        g.r(t.str_),
        g.r(l.cell_t),
        g.r(t.void),
    );
    let zc = int_const(code, 0);
    let mut a = Asm::new();
    a.op(Opcode::Null { dst: rb });
    a.op(Opcode::Call4 {
        dst: n,
        fun: m.count,
        arg0: Reg(0),
        arg1: item,
        arg2: q,
        arg3: rb,
    });
    a.op(Opcode::Sub {
        dst: n,
        a: n,
        b: left,
    });
    a.op(Opcode::Field {
        dst: content,
        obj: Reg(0),
        field: l.content,
    });
    a.jmp(
        Opcode::JNull {
            reg: content,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::Field {
        dst: proxy,
        obj: content,
        field: l.proxy_array.0,
    });
    a.op(Opcode::SafeCast {
        dst: arr,
        src: proxy,
    });
    a.jmp(
        Opcode::JNull {
            reg: arr,
            offset: 0,
        },
        "ret",
    );
    a.op(Opcode::Field {
        dst: raw,
        obj: arr,
        field: m.arr_raw.0,
    });
    a.op(Opcode::Field {
        dst: i,
        obj: arr,
        field: m.arr_len,
    });
    a.op(Opcode::Int { dst: zero, ptr: zc });
    a.op(Opcode::Null { dst: none });
    // from the last cell, as _use does
    a.loop_head("l");
    for x in [n, i] {
        a.jmp(
            Opcode::JSGte {
                a: zero,
                b: x,
                offset: 0,
            },
            "ret",
        );
    }
    a.op(Opcode::Decr { dst: i });
    a.op(Opcode::GetArray {
        dst: d,
        array: raw,
        index: i,
    });
    a.jmp(Opcode::JNull { reg: d, offset: 0 }, "next");
    a.op(Opcode::ToVirtual { dst: cell, src: d });
    a.op(Opcode::Field {
        dst: k,
        obj: cell,
        field: l.k.0,
    });
    a.jmp(Opcode::JNull { reg: k, offset: 0 }, "next");
    a.op(Opcode::Field {
        dst: kind,
        obj: k,
        field: l.kind,
    });
    a.jmp(
        Opcode::JNotEq {
            a: kind,
            b: item,
            offset: 0,
        },
        "next",
    );
    a.jmp(Opcode::JNull { reg: q, offset: 0 }, "take");
    a.op(Opcode::SafeCast { dst: x, src: q });
    a.op(Opcode::CallMethod {
        dst: y,
        field: l.quality,
        args: vec![k],
    });
    a.jmp(
        Opcode::JNotEq {
            a: x,
            b: y,
            offset: 0,
        },
        "next",
    );
    a.label("take");
    a.op(Opcode::ToVirtual {
        dst: view,
        src: cell,
    });
    a.op(Opcode::Call1 {
        dst: have,
        fun: l.get_count,
        arg0: view,
    });
    a.op(Opcode::Mov {
        dst: take,
        src: have,
    });
    a.jmp(
        Opcode::JSGte {
            a: n,
            b: have,
            offset: 0,
        },
        "set",
    );
    a.op(Opcode::Mov { dst: take, src: n });
    a.label("set");
    a.op(Opcode::Sub {
        dst: have,
        a: have,
        b: take,
    });
    a.op(Opcode::Sub {
        dst: n,
        a: n,
        b: take,
    });
    a.op(Opcode::Int { dst: x, ptr: l.mul });
    a.op(Opcode::Mul {
        dst: x,
        a: have,
        b: x,
    });
    a.op(Opcode::Int { dst: y, ptr: l.key });
    a.op(Opcode::Xor { dst: x, a: x, b: y });
    a.op(Opcode::SetField {
        obj: cell,
        field: l.chk,
        src: x,
    });
    a.op(Opcode::SetField {
        obj: cell,
        field: l.count,
        src: have,
    });
    a.jmp(
        Opcode::JSLt {
            a: zero,
            b: have,
            offset: 0,
        },
        "next",
    );
    a.op(Opcode::SetArray {
        array: raw,
        index: i,
        src: none,
    });
    a.label("next");
    a.jmp(Opcode::JAlways { offset: 0 }, "l");
    a.label("ret");
    a.op(Opcode::Ret { ret: v });
    push_fn(code, args, t.void, g.0, a.finish(), m.dbg_file)
}

/// Registers of partyPrepare.
struct R {
    gc: Reg,
    game: Reg,
    b: Reg,
    st: Reg,
    camp: Reg,
    name: Reg,
    rbn: Reg,
    tool: Reg,
    chest: Reg,
    boat: Reg,
    players: Reg,
    pad: Reg,
    parr: Reg,
    pn: Reg,
    j: Reg,
    raw: Reg,
    d: Reg,
    p: Reg,
    pinv: Reg,
    n: Reg,
    i: Reg,
    i2: Reg,
    zero: Reg,
    c: Reg,
    c2: Reg,
    item: Reg,
    item2: Reg,
    cnt: Reg,
    q: Reg,
    isg: Reg,
    tmp: Reg,
    rc: Reg,
    have: Reg,
    k: Reg,
    need: Reg,
    party: Reg,
    any: Reg,
    light: Reg,
    out: Reg,
    ty: Reg,
    arr: Reg,
    take: Reg,
    nq: Reg,
    e: Reg,
    v: Reg,
}

/// `d = list[idx]` as an entry `c`; null -> `skip`.
fn load_entry(a: &mut Asm, m: &Consume, r: &R, idx: Reg, c: Reg, skip: &'static str) {
    a.op(Opcode::Field {
        dst: r.raw,
        obj: Reg(1),
        field: m.arr_raw.0,
    });
    a.op(Opcode::GetArray {
        dst: r.d,
        array: r.raw,
        index: idx,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.d,
            offset: 0,
        },
        skip,
    );
    a.op(Opcode::ToVirtual { dst: c, src: r.d });
}

/// `pinv = players[j].inventory`; null, `this` or a player who left -> `skip`
/// (nobody is there to run the owner-routed `use`).
fn load_player(a: &mut Asm, m: &Consume, r: &R, skip: &'static str) {
    a.op(Opcode::Field {
        dst: r.raw,
        obj: r.parr,
        field: m.arr_raw.0,
    });
    a.op(Opcode::GetArray {
        dst: r.d,
        array: r.raw,
        index: r.j,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.d,
            offset: 0,
        },
        skip,
    );
    a.op(Opcode::UnsafeCast { dst: r.p, src: r.d });
    a.op(Opcode::Field {
        dst: r.b,
        obj: r.p,
        field: m.player_conn,
    });
    a.jmp(
        Opcode::JFalse {
            cond: r.b,
            offset: 0,
        },
        skip,
    );
    a.op(Opcode::Field {
        dst: r.pinv,
        obj: r.p,
        field: m.player_inv,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.pinv,
            offset: 0,
        },
        skip,
    );
    a.jmp(
        Opcode::JEq {
            a: r.pinv,
            b: Reg(0),
            offset: 0,
        },
        skip,
    );
}

/// `x = inv.count(item, q, null)`.
fn count(a: &mut Asm, m: &Consume, r: &R, x: Reg, inv: Reg) {
    a.op(Opcode::Null { dst: r.rbn });
    a.op(Opcode::Call4 {
        dst: x,
        fun: m.count,
        arg0: inv,
        arg1: r.item,
        arg2: r.q,
        arg3: r.rbn,
    });
}

/// `have = this.count + chest?.count + boat?.count` (vanilla's own sources).
fn emit_have(a: &mut Asm, m: &Consume, r: &R, no_chest: &'static str, no_boat: &'static str) {
    count(a, m, r, r.have, Reg(0));
    a.jmp(
        Opcode::JNull {
            reg: r.chest,
            offset: 0,
        },
        no_chest,
    );
    count(a, m, r, r.k, r.chest);
    a.op(Opcode::Add {
        dst: r.have,
        a: r.have,
        b: r.k,
    });
    a.label(no_chest);
    a.jmp(
        Opcode::JNull {
            reg: r.boat,
            offset: 0,
        },
        no_boat,
    );
    count(a, m, r, r.k, r.boat);
    a.op(Opcode::Add {
        dst: r.have,
        a: r.have,
        b: r.k,
    });
    a.label(no_boat);
}

/// Entry `i` fields; entries vanilla handles without counting go to `pass`.
fn emit_entry(a: &mut Asm, m: &Consume, r: &R, pass: &'static str, global: &'static str) {
    a.op(Opcode::Field {
        dst: r.item,
        obj: r.c,
        field: m.entry_item,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.item,
            offset: 0,
        },
        pass,
    );
    a.op(Opcode::Field {
        dst: r.cnt,
        obj: r.c,
        field: m.entry_count,
    });
    a.jmp(
        Opcode::JSGte {
            a: r.zero,
            b: r.cnt,
            offset: 0,
        },
        pass,
    );
    a.jmp(
        Opcode::JEq {
            a: r.item,
            b: r.light,
            offset: 0,
        },
        pass,
    );
    a.op(Opcode::Field {
        dst: r.q,
        obj: r.c,
        field: m.entry_quality,
    });
    a.op(Opcode::Call2 {
        dst: r.isg,
        fun: m.is_global,
        arg0: Reg(0),
        arg1: r.item,
    });
    a.op(Opcode::SafeCast {
        dst: r.b,
        src: r.isg,
    });
    a.jmp(
        Opcode::JTrue {
            cond: r.b,
            offset: 0,
        },
        global,
    );
}

fn add_party_prepare(code: &mut Bytecode, t: &T, m: &Consume, l: &Cells) -> Result<RefFun> {
    let reserve = add_party_reserve(code, t, m, l)?;
    let mut g = Regs(vec![m.inv_t, m.list_t]);
    let r = R {
        gc: g.r(m.game_cls.1),
        game: g.r(m.game_inst.1),
        b: g.r(t.bool_),
        st: g.r(m.game_state.1),
        camp: g.r(m.get_camp.1),
        name: g.r(t.str_),
        rbn: g.r(m.ref_bool),
        tool: g.r(m.get_tool.1),
        chest: g.r(m.inv_t),
        boat: g.r(m.inv_t),
        players: g.r(m.players.1),
        pad: g.r(m.proxy_array.1),
        parr: g.r(m.list_t),
        pn: g.r(t.i32_),
        j: g.r(t.i32_),
        raw: g.r(m.arr_raw.1),
        d: g.r(t.dyn_),
        p: g.r(m.player_t),
        pinv: g.r(m.inv_t),
        n: g.r(t.i32_),
        i: g.r(t.i32_),
        i2: g.r(t.i32_),
        zero: g.r(t.i32_),
        c: g.r(m.entry_t),
        c2: g.r(m.entry_t),
        item: g.r(t.str_),
        item2: g.r(t.str_),
        cnt: g.r(t.i32_),
        q: g.r(m.null_i32),
        isg: g.r(m.null_bool),
        tmp: g.r(t.i32_),
        rc: g.r(m.ref_i32),
        have: g.r(t.i32_),
        k: g.r(t.i32_),
        need: g.r(t.i32_),
        party: g.r(t.i32_),
        any: g.r(t.bool_),
        light: g.r(t.str_),
        out: g.r(m.list_t),
        ty: g.r(m.type_t),
        arr: g.r(m.arr_t),
        take: g.r(t.i32_),
        nq: g.r(m.null_i32),
        e: g.r(m.entry_t),
        v: g.r(t.void),
    };
    let zc = int_const(code, 0);
    let mut a = Asm::new();
    // host only; chest / boat exactly as useList resolves them with checkChest
    a.op(Opcode::GetGlobal {
        dst: r.gc,
        global: m.game_cls.0,
    });
    a.op(Opcode::Field {
        dst: r.game,
        obj: r.gc,
        field: m.game_inst.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.game,
            offset: 0,
        },
        "keep",
    );
    a.op(Opcode::Field {
        dst: r.b,
        obj: r.game,
        field: m.game_auth,
    });
    a.jmp(
        Opcode::JFalse {
            cond: r.b,
            offset: 0,
        },
        "keep",
    );
    a.op(Opcode::Field {
        dst: r.st,
        obj: r.game,
        field: m.game_state.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.st,
            offset: 0,
        },
        "keep",
    );
    a.op(Opcode::Call1 {
        dst: r.camp,
        fun: m.get_camp.0,
        arg0: r.st,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.camp,
            offset: 0,
        },
        "keep",
    );
    a.op(Opcode::GetGlobal {
        dst: r.name,
        global: m.chest_s,
    });
    a.op(Opcode::Null { dst: r.rbn });
    a.op(Opcode::Call3 {
        dst: r.tool,
        fun: m.get_tool.0,
        arg0: r.camp,
        arg1: r.name,
        arg2: r.rbn,
    });
    a.op(Opcode::Null { dst: r.chest });
    a.jmp(
        Opcode::JNull {
            reg: r.tool,
            offset: 0,
        },
        "nochest",
    );
    a.op(Opcode::Field {
        dst: r.chest,
        obj: r.tool,
        field: m.tool_inv,
    });
    a.label("nochest");
    a.op(Opcode::Field {
        dst: r.boat,
        obj: r.camp,
        field: m.boat_inv,
    });
    a.op(Opcode::Field {
        dst: r.players,
        obj: r.st,
        field: m.players.0,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.players,
            offset: 0,
        },
        "keep",
    );
    a.op(Opcode::Field {
        dst: r.pad,
        obj: r.players,
        field: m.proxy_array.0,
    });
    a.op(Opcode::SafeCast {
        dst: r.parr,
        src: r.pad,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.parr,
            offset: 0,
        },
        "keep",
    );
    a.op(Opcode::Field {
        dst: r.pn,
        obj: r.parr,
        field: m.arr_len,
    });
    a.op(Opcode::GetGlobal {
        dst: r.light,
        global: m.light_s,
    });
    a.op(Opcode::Int {
        dst: r.zero,
        ptr: zc,
    });
    a.op(Opcode::Bool {
        dst: r.any,
        value: ValBool(false),
    });
    a.op(Opcode::Field {
        dst: r.n,
        obj: Reg(1),
        field: m.arr_len,
    });

    // ---- pass 1: the whole list must be payable, else leave it to vanilla
    a.op(Opcode::Int { dst: r.i, ptr: zc });
    a.loop_head("l1");
    a.jmp(
        Opcode::JSGte {
            a: r.i,
            b: r.n,
            offset: 0,
        },
        "l1done",
    );
    load_entry(&mut a, m, &r, r.i, r.c, "n1");
    emit_entry(&mut a, m, &r, "n1", "g1");
    emit_have(&mut a, m, &r, "h1c", "h1b");
    a.jmp(
        Opcode::JSGte {
            a: r.have,
            b: r.cnt,
            offset: 0,
        },
        "n1",
    );
    a.op(Opcode::Sub {
        dst: r.need,
        a: r.cnt,
        b: r.have,
    });
    // the same item twice: leave it to vanilla
    a.op(Opcode::Int { dst: r.i2, ptr: zc });
    a.loop_head("dl");
    a.jmp(
        Opcode::JSGte {
            a: r.i2,
            b: r.n,
            offset: 0,
        },
        "ddone",
    );
    a.jmp(
        Opcode::JEq {
            a: r.i2,
            b: r.i,
            offset: 0,
        },
        "dn",
    );
    load_entry(&mut a, m, &r, r.i2, r.c2, "dn");
    a.op(Opcode::Field {
        dst: r.item2,
        obj: r.c2,
        field: m.entry_item,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.item2,
            offset: 0,
        },
        "dn",
    );
    a.jmp(
        Opcode::JEq {
            a: r.item2,
            b: r.item,
            offset: 0,
        },
        "keep",
    );
    a.label("dn");
    a.op(Opcode::Incr { dst: r.i2 });
    a.jmp(Opcode::JAlways { offset: 0 }, "dl");
    a.label("ddone");
    // party = sum of the other players' counts
    a.op(Opcode::Int {
        dst: r.party,
        ptr: zc,
    });
    a.op(Opcode::Int { dst: r.j, ptr: zc });
    a.loop_head("pl");
    a.jmp(
        Opcode::JSGte {
            a: r.j,
            b: r.pn,
            offset: 0,
        },
        "pdone",
    );
    load_player(&mut a, m, &r, "pn");
    count(&mut a, m, &r, r.k, r.pinv);
    a.op(Opcode::Add {
        dst: r.party,
        a: r.party,
        b: r.k,
    });
    a.label("pn");
    a.op(Opcode::Incr { dst: r.j });
    a.jmp(Opcode::JAlways { offset: 0 }, "pl");
    a.label("pdone");
    a.jmp(
        Opcode::JSLt {
            a: r.party,
            b: r.need,
            offset: 0,
        },
        "keep",
    );
    a.op(Opcode::Bool {
        dst: r.any,
        value: ValBool(true),
    });
    a.jmp(Opcode::JAlways { offset: 0 }, "n1");
    // global entry: vanilla pays it from the global inventory; it must be there
    a.label("g1");
    a.op(Opcode::Mov {
        dst: r.tmp,
        src: r.cnt,
    });
    a.op(Opcode::Ref {
        dst: r.rc,
        src: r.tmp,
    });
    a.op(Opcode::Call4 {
        dst: r.b,
        fun: m.has_item,
        arg0: Reg(0),
        arg1: r.item,
        arg2: r.rc,
        arg3: r.q,
    });
    a.jmp(
        Opcode::JFalse {
            cond: r.b,
            offset: 0,
        },
        "keep",
    );
    a.label("n1");
    a.op(Opcode::Incr { dst: r.i });
    a.jmp(Opcode::JAlways { offset: 0 }, "l1");
    a.label("l1done");
    a.jmp(
        Opcode::JFalse {
            cond: r.any,
            offset: 0,
        },
        "keep",
    );

    // ---- pass 2: take the shortfall from the other players, ask vanilla for the rest
    a.op(Opcode::Type {
        dst: r.ty,
        ty: m.entry_t,
    });
    a.op(Opcode::Call2 {
        dst: r.arr,
        fun: m.alloc,
        arg0: r.ty,
        arg1: r.zero,
    });
    a.op(Opcode::Call1 {
        dst: r.out,
        fun: m.wrap,
        arg0: r.arr,
    });
    a.op(Opcode::Int { dst: r.i, ptr: zc });
    a.loop_head("l2");
    a.jmp(
        Opcode::JSGte {
            a: r.i,
            b: r.n,
            offset: 0,
        },
        "l2done",
    );
    a.op(Opcode::Field {
        dst: r.raw,
        obj: Reg(1),
        field: m.arr_raw.0,
    });
    a.op(Opcode::GetArray {
        dst: r.d,
        array: r.raw,
        index: r.i,
    });
    a.jmp(
        Opcode::JNull {
            reg: r.d,
            offset: 0,
        },
        "same",
    );
    a.op(Opcode::ToVirtual { dst: r.c, src: r.d });
    emit_entry(&mut a, m, &r, "same", "same");
    emit_have(&mut a, m, &r, "h2c", "h2b");
    a.jmp(
        Opcode::JSGte {
            a: r.have,
            b: r.cnt,
            offset: 0,
        },
        "same",
    );
    a.op(Opcode::Sub {
        dst: r.need,
        a: r.cnt,
        b: r.have,
    });
    a.op(Opcode::Int { dst: r.j, ptr: zc });
    a.loop_head("cl");
    a.jmp(
        Opcode::JSGte {
            a: r.j,
            b: r.pn,
            offset: 0,
        },
        "cdone",
    );
    a.jmp(
        Opcode::JSGte {
            a: r.zero,
            b: r.need,
            offset: 0,
        },
        "cdone",
    );
    load_player(&mut a, m, &r, "cn");
    count(&mut a, m, &r, r.k, r.pinv);
    a.jmp(
        Opcode::JSGte {
            a: r.zero,
            b: r.k,
            offset: 0,
        },
        "cn",
    );
    a.op(Opcode::Mov {
        dst: r.take,
        src: r.need,
    });
    a.jmp(
        Opcode::JSGte {
            a: r.k,
            b: r.need,
            offset: 0,
        },
        "ctake",
    );
    a.op(Opcode::Mov {
        dst: r.take,
        src: r.k,
    });
    a.label("ctake");
    a.op(Opcode::ToDyn {
        dst: r.nq,
        src: r.take,
    });
    a.op(Opcode::Bool {
        dst: r.b,
        value: ValBool(true),
    });
    a.op(Opcode::CallN {
        dst: r.v,
        fun: m.use_,
        args: vec![r.pinv, r.item, r.b, r.nq, r.q],
    });
    a.op(Opcode::Sub {
        dst: r.k,
        a: r.k,
        b: r.take,
    });
    a.op(Opcode::Call4 {
        dst: r.v,
        fun: reserve,
        arg0: r.pinv,
        arg1: r.item,
        arg2: r.k,
        arg3: r.q,
    });
    a.op(Opcode::Sub {
        dst: r.need,
        a: r.need,
        b: r.take,
    });
    a.label("cn");
    a.op(Opcode::Incr { dst: r.j });
    a.jmp(Opcode::JAlways { offset: 0 }, "cl");
    a.label("cdone");
    // omit count: 0: vanilla useList (no chest/boat) fails _useList -> hasItem after foreign spend
    a.jmp(
        Opcode::JSGte {
            a: r.zero,
            b: r.have,
            offset: 0,
        },
        "n2",
    );
    a.op(Opcode::New { dst: r.e });
    a.op(Opcode::SetField {
        obj: r.e,
        field: m.entry_item,
        src: r.item,
    });
    a.op(Opcode::SetField {
        obj: r.e,
        field: m.entry_count,
        src: r.have,
    });
    a.op(Opcode::SetField {
        obj: r.e,
        field: m.entry_quality,
        src: r.q,
    });
    a.op(Opcode::Call2 {
        dst: r.k,
        fun: m.push,
        arg0: r.out,
        arg1: r.e,
    });
    a.jmp(Opcode::JAlways { offset: 0 }, "n2");
    a.label("same");
    a.op(Opcode::Call2 {
        dst: r.k,
        fun: m.push,
        arg0: r.out,
        arg1: r.d,
    });
    a.label("n2");
    a.op(Opcode::Incr { dst: r.i });
    a.jmp(Opcode::JAlways { offset: 0 }, "l2");
    a.label("l2done");
    a.op(Opcode::Ret { ret: r.out });
    a.label("keep");
    a.op(Opcode::Ret { ret: Reg(1) });
    push_fn(
        code,
        vec![m.inv_t, m.list_t],
        m.list_t,
        g.0,
        a.finish(),
        m.dbg_file,
    )
}

fn apply_consume(code: &mut Bytecode, t: &T, m: &Consume, l: &Cells) -> Result<RefFun> {
    let prep = add_party_prepare(code, t, m, l)?;
    let f = &mut code.functions[m.use_list_fi];
    insert_ops(
        f,
        0,
        vec![
            Opcode::JFalse {
                cond: Reg(2),
                offset: 1,
            },
            Opcode::Call2 {
                dst: Reg(1),
                fun: prep,
                arg0: Reg(0),
                arg1: Reg(1),
            },
        ],
    );
    eprintln!(
        "patched party inventory fn@{}: with-chest costs also paid by the other players (partyPrepare fn@{})",
        f.findex.0, prep.0
    );
    Ok(prep)
}

/// A no-argument constructor value stored in a global: the init code does
/// `SetGlobal(g, v); SetField($Enum.<name>, v)`.
fn enum_value_global(code: &Bytecode, enum_t: RefType, name: &str) -> Result<RefGlobal> {
    for f in &code.functions {
        for w in f.ops.windows(2) {
            if let [Opcode::SetGlobal { global, src }, Opcode::SetField {
                obj,
                field,
                src: s2,
            }] = w
            {
                if src == s2
                    && code.globals.get(global.0) == Some(&enum_t)
                    && field_name(code, f.regs[obj.0 as usize], *field) == Some(name)
                {
                    return Ok(*global);
                }
            }
        }
    }
    bail!("enum value {name} not found")
}

/// One op edit: replace op `at` of function `fi` by `op`.
struct Edit {
    fi: usize,
    at: usize,
    op: Opcode,
    what: &'static str,
}

struct Dialog {
    edits: Vec<Edit>,
    /// (function index, op index) of the Int ops whose value becomes `value`.
    ints: Vec<(usize, usize, i32)>,
}

fn int_value(code: &Bytecode, op: &Opcode) -> Option<(Reg, i32)> {
    match op {
        Opcode::Int { dst, ptr } => code.ints.get(ptr.0).map(|v| (*dst, *v)),
        _ => None,
    }
}

/// `Int` op setting `reg` most recently before `at`.
fn int_set_before(code: &Bytecode, f: &Function, reg: Reg, at: usize) -> Option<(usize, i32)> {
    (0..at)
        .rev()
        .find_map(|i| match int_value(code, &f.ops[i]) {
            Some((d, v)) if d == reg => Some((i, v)),
            _ => {
                if crate::chest_buttons::uses_reg(&f.ops[i], reg.0)
                    && !matches!(f.ops[i], Opcode::NullCheck { .. })
                {
                    // another writer of `reg` in between: stop looking
                    Some((usize::MAX, 0))
                } else {
                    None
                }
            }
        })
        .filter(|(i, _)| *i != usize::MAX)
}

fn call_target(op: &Opcode) -> Option<(RefFun, Vec<Reg>)> {
    match op {
        Opcode::Call1 { fun, arg0, .. } => Some((*fun, vec![*arg0])),
        Opcode::Call2 {
            fun, arg0, arg1, ..
        } => Some((*fun, vec![*arg0, *arg1])),
        Opcode::Call3 {
            fun,
            arg0,
            arg1,
            arg2,
            ..
        } => Some((*fun, vec![*arg0, *arg1, *arg2])),
        Opcode::Call4 {
            fun,
            arg0,
            arg1,
            arg2,
            arg3,
            ..
        } => Some((*fun, vec![*arg0, *arg1, *arg2, *arg3])),
        Opcode::CallN { fun, args, .. } => Some((*fun, args.clone())),
        _ => None,
    }
}

fn plan_dialog(code: &Bytecode, use_list: RefFun) -> Result<Dialog> {
    let dlg_t = obj_type(code, "ui.win.Dialog")?;
    let (type_f, type_t) = field(code, dlg_t, "type")?;
    if !matches!(code.types[type_t.0], Type::Enum { .. }) {
        bail!("Dialog.type is not an enum");
    }
    let confession = enum_value_global(code, type_t, "Confession")?;
    let tavern = enum_value_global(code, type_t, "TavernEvent")?;
    let gi_t = obj_type(code, "st.player.GlobalInventory")?;
    let has_count = method(code, gi_t, "hasItemCount")?.findex;
    let get_count = method(code, gi_t, "getItemCount")?.findex;
    let fmt_cost = code
        .functions
        .iter()
        .find(|f| s(code, f.name) == "formatItemCost")
        .context("Fmt.formatItemCost not found")?;
    let fmt_item = code
        .functions
        .iter()
        .find(|f| s(code, f.name) == "getFormattedItem")
        .context("Dialog.getFormattedItem not found")?;
    let cost_list = code
        .functions
        .iter()
        .find(|f| s(code, f.name) == "getChoiceItemsCost")
        .context("Dialog.getChoiceItemsCost not found")?;
    let cost_fns = [fmt_cost.findex, fmt_item.findex, cost_list.findex];

    let mut edits = vec![];
    let mut ints = vec![];

    // displayChoices: the Confession tests deciding chest/party scope -> "not a tavern event".
    let dc = method(code, dlg_t, "displayChoices")?;
    let dci = fun_index(code, dc.findex)?;
    let o = &dc.ops;
    let (mut allowed, mut scopes) = (0, 0);
    for i in 0..o.len().saturating_sub(6) {
        let (Opcode::GetThis { dst: a, field }, Opcode::GetGlobal { dst: b, global }) =
            (&o[i], &o[i + 1])
        else {
            continue;
        };
        if *field != type_f {
            continue;
        }
        if *global == tavern {
            if matches!(o[i + 2], Opcode::JEq { .. }) {
                bail!("already applied");
            }
            continue;
        }
        if *global != confession {
            continue;
        }
        let Opcode::JNotEq {
            a: ja,
            b: jb,
            offset,
        } = o[i + 2]
        else {
            continue;
        };
        if ja != *a || jb != *b {
            continue;
        }
        // (a) `allowed` fallback: the skipped block asks GlobalInventory.hasItemCount
        if offset > 2 {
            let end = i + 3 + offset as usize;
            let calls_count = o[i + 3..end.min(o.len())]
                .iter()
                .any(|x| matches!(call_target(x), Some((f, _)) if f == has_count));
            if calls_count {
                // vanilla flags 7 | 256
                let sevens: Vec<usize> = (i + 3..end)
                    .filter(|&k| {
                        matches!(int_value(code, &o[k]), Some((_, v)) if v == F_GLOBAL | F_PLAYER | F_OTHERS)
                    })
                    .collect();
                let [k] = sevens[..] else {
                    bail!("displayChoices: allowed flags changed");
                };
                ints.push((dci, k, F_GLOBAL | F_PLAYER | F_PARTY));
                edits.push(Edit {
                    fi: dci,
                    at: i + 1,
                    op: Opcode::GetGlobal {
                        dst: *b,
                        global: tavern,
                    },
                    what: "allowed scope",
                });
                edits.push(Edit {
                    fi: dci,
                    at: i + 2,
                    op: Opcode::JEq {
                        a: ja,
                        b: jb,
                        offset,
                    },
                    what: "allowed scope",
                });
                allowed += 1;
            }
            continue;
        }
        // (b) checkChest argument: `type == Confession` -> `type != TavernEvent`
        if let (
            2,
            Opcode::Bool {
                dst: x,
                value: ValBool(true),
            },
            Opcode::JAlways { offset: 1 },
            Opcode::Bool {
                dst: y,
                value: ValBool(false),
            },
            Opcode::ToDyn { dst: dd, src: z },
        ) = (offset, &o[i + 3], &o[i + 4], &o[i + 5], &o[i + 6])
        {
            if x != y || y != z {
                continue;
            }
            let fed = o[i + 7..(i + 16).min(o.len())]
                .iter()
                .any(|op| matches!(call_target(op), Some((f, args)) if cost_fns.contains(&f) && args.contains(dd)));
            if !fed {
                continue;
            }
            edits.push(Edit {
                fi: dci,
                at: i + 1,
                op: Opcode::GetGlobal {
                    dst: *b,
                    global: tavern,
                },
                what: "checkChest scope",
            });
            edits.push(Edit {
                fi: dci,
                at: i + 3,
                op: Opcode::Bool {
                    dst: *x,
                    value: ValBool(false),
                },
                what: "checkChest scope",
            });
            edits.push(Edit {
                fi: dci,
                at: i + 5,
                op: Opcode::Bool {
                    dst: *x,
                    value: ValBool(true),
                },
                what: "checkChest scope",
            });
            scopes += 1;
        }
    }
    if allowed != 1 || scopes != 3 {
        bail!("displayChoices: {allowed} allowed / {scopes} checkChest sites (want 1 / 3)");
    }

    // Choice cost payment: useList(player.inventory, items, type == Confession, cb) -> checkChest = true.
    let mut pays = 0;
    for (fi, f) in code.functions.iter().enumerate() {
        for (i, op) in f.ops.iter().enumerate() {
            let Opcode::Call4 { fun, arg2, .. } = op else {
                continue;
            };
            if *fun != use_list || i < 5 {
                continue;
            }
            if let (
                Opcode::GetGlobal { global, .. },
                Opcode::JNotEq { offset: 2, .. },
                Opcode::Bool {
                    dst: x,
                    value: ValBool(true),
                },
                Opcode::JAlways { offset: 1 },
                Opcode::Bool {
                    dst: y,
                    value: ValBool(false),
                },
            ) = (
                &f.ops[i - 5],
                &f.ops[i - 4],
                &f.ops[i - 3],
                &f.ops[i - 2],
                &f.ops[i - 1],
            ) {
                if *global == confession && x == arg2 && y == arg2 {
                    edits.push(Edit {
                        fi,
                        at: i - 1,
                        op: Opcode::Bool {
                            dst: *y,
                            value: ValBool(true),
                        },
                        what: "cost payment",
                    });
                    pays += 1;
                }
            }
        }
    }
    if pays != 1 {
        bail!("{pays} dialog cost payments found (want 1)");
    }

    // getActionCost (host, picks the item a "same type as" cost really takes):
    // checkChest = (dialogType == Confession) -> (dialogType != TavernEvent), as in
    // displayChoices, so display and payment resolve the same item.
    let gac = code
        .functions
        .iter()
        .find(|f| s(code, f.name) == "getActionCost")
        .context("Dialog.getActionCost not found")?;
    let gaci = fun_index(code, gac.findex)?;
    let go = &gac.ops;
    let mut acs = 0;
    for i in 0..go.len().saturating_sub(6) {
        if let (
            Opcode::GetGlobal { dst: b, global },
            Opcode::JNotEq {
                a: ja,
                b: jb,
                offset: 2,
            },
            Opcode::Bool {
                dst: x,
                value: ValBool(true),
            },
            Opcode::JAlways { offset: 1 },
            Opcode::Bool {
                dst: y,
                value: ValBool(false),
            },
            Opcode::ToDyn { dst: dd, src: z },
        ) = (
            &go[i],
            &go[i + 1],
            &go[i + 2],
            &go[i + 3],
            &go[i + 4],
            &go[i + 5],
        ) {
            if *global != confession || jb != b || x != y || y != z {
                continue;
            }
            let fed = go[i + 6..(i + 8).min(go.len())]
                .iter()
                .any(|op| matches!(call_target(op), Some((f, args)) if f == fmt_item.findex && args.contains(dd)));
            if !fed {
                continue;
            }
            let _ = ja;
            edits.push(Edit {
                fi: gaci,
                at: i,
                op: Opcode::GetGlobal {
                    dst: *b,
                    global: tavern,
                },
                what: "action cost scope",
            });
            edits.push(Edit {
                fi: gaci,
                at: i + 2,
                op: Opcode::Bool {
                    dst: *x,
                    value: ValBool(false),
                },
                what: "action cost scope",
            });
            edits.push(Edit {
                fi: gaci,
                at: i + 4,
                op: Opcode::Bool {
                    dst: *x,
                    value: ValBool(true),
                },
                what: "action cost scope",
            });
            acs += 1;
        }
    }
    if acs != 1 {
        bail!("getActionCost: {acs} checkChest sites (want 1)");
    }

    // getFormattedItem, when the caller passes checkChest: the item is "found" when
    // the party holds it (global|player|others|chest, counted around the passed
    // player, not the local one), and the same-type match also looks at the other
    // players. Without checkChest (tavern events) it stays vanilla.
    let gfi = fun_index(code, fmt_item.findex)?;
    let fmt_ops = &fmt_item.ops;
    let first_count = fmt_ops
        .iter()
        .position(|op| matches!(call_target(op), Some((f, _)) if f == has_count))
        .context("getFormattedItem: no hasItemCount")?;
    let Some((_, args)) = call_target(&fmt_ops[first_count]) else {
        unreachable!()
    };
    let (ii, v) = int_set_before(code, fmt_item, args[4], first_count)
        .context("getFormattedItem: flags not constant")?;
    if v != F_CHEST {
        bail!("getFormattedItem: chest flags {v}");
    }
    ints.push((gfi, ii, F_GLOBAL | F_PLAYER | F_PARTY | F_CHEST));
    let pl = args[5];
    let pi = (0..first_count)
        .rev()
        .find(|&i| matches!(fmt_ops[i], Opcode::Null { dst } if dst == pl))
        .context("getFormattedItem: player argument is not null")?;
    if fmt_item.regs[pl.0 as usize] != fmt_item.regs[0] {
        bail!("getFormattedItem: player argument type");
    }
    edits.push(Edit {
        fi: gfi,
        at: pi,
        op: Opcode::Mov {
            dst: pl,
            src: Reg(0),
        },
        what: "found around the passed player",
    });
    // same-type filter: `filter |= 256` when checkChest -> `|= 260`
    let second = fmt_ops
        .iter()
        .enumerate()
        .skip(first_count + 1)
        .filter_map(|(i, op)| match int_value(code, op) {
            Some((r, F_CHEST)) => match fmt_ops.get(i + 1) {
                Some(Opcode::Or { b, .. }) if *b == r => Some(i),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    let [or_at] = second[..] else {
        bail!(
            "getFormattedItem: {} same-type chest flags (want 1)",
            second.len()
        );
    };
    ints.push((gfi, or_at, F_CHEST | F_PARTY));
    // formatItemCost: the chest count also counts the other players.
    let fci = fun_index(code, fmt_cost.findex)?;
    let c_at = fmt_cost
        .ops
        .iter()
        .position(|op| matches!(call_target(op), Some((f, _)) if f == get_count))
        .context("formatItemCost: no getItemCount")?;
    let Some((_, args)) = call_target(&fmt_cost.ops[c_at]) else {
        unreachable!()
    };
    let (ii, v) = int_set_before(code, fmt_cost, args[3], c_at)
        .context("formatItemCost: flags not constant")?;
    if v != F_CHEST {
        bail!("formatItemCost: chest flags {v}");
    }
    ints.push((fci, ii, F_CHEST | F_PARTY));
    Ok(Dialog { edits, ints })
}

fn apply_dialog(code: &mut Bytecode, d: Dialog) {
    for (fi, at, value) in &d.ints {
        let ptr: RefInt = int_const(code, *value);
        if let Opcode::Int { ptr: p, .. } = &mut code.functions[*fi].ops[*at] {
            *p = ptr;
        }
    }
    let n = d.edits.len();
    for e in d.edits {
        let _ = e.what;
        code.functions[e.fi].ops[e.at] = e.op;
    }
    eprintln!(
        "patched party inventory dialogs: classic dialogs use the party scope ({n} op edits, {} flag constants)",
        d.ints.len()
    );
}

/// `(fi, at, op)`: Inventory.use without authority sends `netUse(item, stolenFirst,
/// count, null)` though netUse carries the quality to the owner's `_use`, which then
/// takes any stack of that kind. The `Null` becomes the caller's quality.
fn plan_quality(code: &Bytecode, m: &Consume) -> Result<(usize, usize, Opcode)> {
    let fi = fun_index(code, m.use_)?;
    let f = &code.functions[fi];
    let at = f
        .ops
        .iter()
        .position(|op| matches!(op, Opcode::CallN { fun, .. } if fname(code, *fun) == "netUse"))
        .context("Inventory.use: no netUse")?;
    let Some((_, args)) = call_target(&f.ops[at]) else {
        unreachable!()
    };
    let (Some(&q), 5) = (args.last(), args.len()) else {
        bail!("Inventory.use: netUse arguments changed");
    };
    match f.ops[at - 1] {
        Opcode::Null { dst } if dst == q && f.regs[q.0 as usize] == m.null_i32 => Ok((
            fi,
            at - 1,
            Opcode::Mov {
                dst: q,
                src: Reg(4),
            },
        )),
        Opcode::Mov { dst, src: Reg(4) } if dst == q => bail!("Inventory.use: already applied"),
        _ => bail!("Inventory.use: netUse quality is not null"),
    }
}

/// Pays with-chest costs from the other players too and gives Classic dialogs the
/// party scope, or leaves `code` untouched and logs why.
pub(crate) fn patch_party_inventory(code: &mut Bytecode) {
    let t = match types(code) {
        Ok(t) => t,
        Err(e) => {
            crate::skipped(format!("party inventory skipped: {e:#}"));
            return;
        }
    };
    let m = match plan_consume(code, &t) {
        Ok(m) => m,
        Err(e) => {
            crate::skipped(format!("party inventory skipped: {e:#}"));
            return;
        }
    };
    let (quality, cells) =
        match plan_quality(code, &m).and_then(|q| Ok((q, plan_cells(code, &t, &m)?))) {
            Ok(p) => p,
            Err(e) => {
                crate::skipped(format!("party inventory skipped: {e:#}"));
                return;
            }
        };
    let use_list = code.functions[m.use_list_fi].findex;
    let dialog = plan_dialog(code, use_list);
    let snap = Snap::take(code);
    let before = code.functions[m.use_list_fi].clone();
    if let Err(e) = apply_consume(code, &t, &m, &cells) {
        crate::skipped(format!("party inventory skipped: {e:#}"));
        code.functions[m.use_list_fi] = before;
        snap.restore(code);
        return;
    }
    let (fi, at, op) = quality;
    code.functions[fi].ops[at] = op;
    match dialog {
        Ok(d) => apply_dialog(code, d),
        Err(e) => crate::skipped(format!("party inventory dialogs skipped: {e:#}")),
    }
}

/// `(fi, at)` of the `Int 2` (player) in the flags of `name`'s GlobalInventory call.
fn plan_count_flags(
    code: &Bytecode,
    name: &str,
    target: RefFun,
    flags_arg: usize,
) -> Result<(usize, usize)> {
    let hits: Vec<usize> = code
        .functions
        .iter()
        .enumerate()
        .filter(|(_, f)| s(code, f.name) == name)
        .map(|(i, _)| i)
        .collect();
    let [fi] = hits[..] else {
        bail!("expected one {name}, found {}", hits.len());
    };
    let f = &code.functions[fi];
    let at = f
        .ops
        .iter()
        .position(|op| matches!(call_target(op), Some((g, _)) if g == target))
        .with_context(|| format!("{name}: no GlobalInventory call"))?;
    let Some((_, args)) = call_target(&f.ops[at]) else {
        unreachable!()
    };
    let flags = *args
        .get(flags_arg)
        .with_context(|| format!("{name}: flags argument"))?;
    // flags = 1 | 2 | 256 built as Int/Or pairs
    for i in (1..at).rev() {
        if let (Some((x, v)), Opcode::Or { dst, a, b }) =
            (int_value(code, &f.ops[i]), &f.ops[i + 1])
        {
            if *dst == flags && *a == flags && *b == x {
                match v {
                    2 => return Ok((fi, i)),
                    v if v == F_PLAYER | F_PARTY => bail!("already applied"),
                    _ => {}
                }
            }
        }
    }
    bail!("{name}: player flag not found")
}

/// hasItemWithChest / countWithChest (crafting, repair, healing, boat displays) also
/// count the other players' inventories, matching what partyPrepare lets them pay
/// with. Skipped (logged) on mismatch.
pub(crate) fn patch_party_counts(code: &mut Bytecode) {
    let plan = || -> Result<Guarded<(usize, usize)>> {
        let gi_t = obj_type(code, "st.player.GlobalInventory")?;
        let has_count = method(code, gi_t, "hasItemCount")?.findex;
        let get_count = method(code, gi_t, "getItemCount")?.findex;
        let best = method(code, gi_t, "findBestMatch")?.findex;
        Ok((
            vec![
                plan_count_flags(code, "hasItemWithChest", has_count, 4)?,
                plan_count_flags(code, "countWithChest", get_count, 3)?,
            ],
            [
                plan_guard(code, fun_index(code, get_count)?)?,
                plan_guard(code, fun_index(code, best)?)?,
            ],
        ))
    };
    match plan() {
        Ok((sites, guards)) => {
            let ptr = int_const(code, F_PLAYER | F_PARTY);
            for (fi, at) in &sites {
                if let Opcode::Int { ptr: p, .. } = &mut code.functions[*fi].ops[*at] {
                    *p = ptr;
                }
            }
            for g in &guards {
                apply_guard(code, g);
            }
            eprintln!(
                "patched party counts fn@{} fn@{}: with-chest counts include the other players",
                code.functions[sites[0].0].findex.0, code.functions[sites[1].0].findex.0
            );
        }
        Err(e) => crate::skipped(format!("party counts skipped: {e:#}")),
    }
}

/// `(fi, at)` of the `Int 2` (player) in `this.name`'s inlined GlobalInventory item
/// iteration `flags = 2 | 256` (player + chest). The iteration must also have the
/// other-players branch (`flags & 4`), so adding 4 lists their inventories (never
/// equipped: that is 8 / 16).
fn plan_iter_flags(code: &Bytecode, class: &str, name: &str) -> Result<(usize, usize)> {
    let f = method(code, obj_type(code, class)?, name)?;
    let fi = fun_index(code, f.findex)?;
    let o = &f.ops;
    let mut sites = vec![];
    for i in 0..o.len().saturating_sub(2) {
        let (Some((ra, va)), Some((rb, vb)), Opcode::Or { dst, a, b }) = (
            int_value(code, &o[i]),
            int_value(code, &o[i + 1]),
            &o[i + 2],
        ) else {
            continue;
        };
        if *dst != ra || *a != ra || *b != rb || vb != F_CHEST {
            continue;
        }
        match va {
            F_PLAYER => sites.push((i, ra)),
            v if v == F_PLAYER | F_PARTY => bail!("{class}.{name}: already applied"),
            _ => {}
        }
    }
    let [(at, flags)] = sites[..] else {
        bail!(
            "{class}.{name}: {} player|chest flag sites (want 1)",
            sites.len()
        );
    };
    let others = o.windows(2).skip(at + 3).any(|w| {
        matches!(
            (int_value(code, &w[0]), &w[1]),
            (Some((c, F_OTHERS)), Opcode::And { a, b, .. }) if *a == flags && *b == c
        )
    });
    if !others {
        bail!("{class}.{name}: no other-players branch");
    }
    Ok((fi, at))
}

/// `(fi, at)` of the `Int 256` flags of `Button.syncText`'s with-chest
/// `GlobalInventory.getItemCount` (cost buttons with `checkChest`, e.g. Debrief).
fn plan_button_flags(code: &Bytecode) -> Result<(usize, usize)> {
    let gi_t = obj_type(code, "st.player.GlobalInventory")?;
    let get_count = method(code, gi_t, "getItemCount")?.findex;
    let f = method(code, obj_type(code, "ui.comp.Button")?, "syncText")?;
    let fi = fun_index(code, f.findex)?;
    let calls: Vec<usize> = f
        .ops
        .iter()
        .enumerate()
        .filter(|(_, op)| matches!(call_target(op), Some((g, _)) if g == get_count))
        .map(|(i, _)| i)
        .collect();
    let [c_at] = calls[..] else {
        bail!(
            "Button.syncText: {} getItemCount calls (want 1)",
            calls.len()
        );
    };
    let Some((_, args)) = call_target(&f.ops[c_at]) else {
        unreachable!()
    };
    let (ii, v) =
        int_set_before(code, f, args[3], c_at).context("Button.syncText: flags not constant")?;
    match v {
        F_CHEST => Ok((fi, ii)),
        v if v == F_CHEST | F_PARTY => bail!("Button.syncText: already applied"),
        v => bail!("Button.syncText: chest flags {v}"),
    }
}

/// The injury heal panel's remedy list and the injury tooltip's "remedy available"
/// test (both own + chest) also look at the other players' inventories, and with-chest
/// cost buttons (Debrief heal / repair) count them too. Paying is partyPrepare's job
/// (InjuryHealPanel.heal and Debrief use useList with checkChest). Skipped (logged)
/// on mismatch.
pub(crate) fn patch_party_lists(code: &mut Bytecode) {
    // (function index, op index, new flags value)
    let plan = || -> Result<Guarded<(usize, usize, i32)>> {
        let heal = plan_iter_flags(code, "ui.win.InjuryHealPanel", "init")?;
        let tip = plan_iter_flags(code, "battle.ui.comp.StatusIcon", "getTipContent")?;
        let button = plan_button_flags(code)?;
        Ok((
            vec![
                (heal.0, heal.1, F_PLAYER | F_PARTY),
                (tip.0, tip.1, F_PLAYER | F_PARTY),
                (button.0, button.1, F_CHEST | F_PARTY),
            ],
            [plan_guard(code, heal.0)?, plan_guard(code, tip.0)?],
        ))
    };
    match plan() {
        Ok((sites, guards)) => {
            for (fi, at, value) in &sites {
                let ptr = int_const(code, *value);
                if let Opcode::Int { ptr: p, .. } = &mut code.functions[*fi].ops[*at] {
                    *p = ptr;
                }
            }
            for g in &guards {
                apply_guard(code, g);
            }
            eprintln!(
                "patched party lists fn@{} fn@{} fn@{}: remedies and cost buttons include the other players",
                code.functions[sites[0].0].findex.0,
                code.functions[sites[1].0].findex.0,
                code.functions[sites[2].0].findex.0
            );
        }
        Err(e) => crate::skipped(format!("party lists skipped: {e:#}")),
    }
}

/// `(fi, at, with_chest)`: the own-inventory `PlayerInventory.hasItem` call in
/// `ItemsRecipe.hasItem`'s `checkChest = false` branch, and the `hasItemWithChest`
/// (same signature) to call instead.
fn plan_recipe_has(code: &Bytecode) -> Result<(usize, usize, RefFun)> {
    let wc: Vec<&Function> = code
        .functions
        .iter()
        .filter(|f| s(code, f.name) == "hasItemWithChest")
        .collect();
    let [wc] = wc[..] else {
        bail!("expected one hasItemWithChest, found {}", wc.len());
    };
    let wc_t = fun_t(code, wc.findex)?;
    let f = method(code, obj_type(code, "ui.win.ItemsRecipe")?, "hasItem")?;
    let fi = fun_index(code, f.findex)?;
    let mut own = vec![];
    let mut chest = 0;
    for (i, op) in f.ops.iter().enumerate() {
        let Opcode::Call4 { fun, .. } = op else {
            continue;
        };
        if *fun == wc.findex {
            chest += 1;
        } else if fname(code, *fun) == "hasItem" && fun_t(code, *fun)? == wc_t {
            own.push(i);
        }
    }
    match (&own[..], chest) {
        ([at], 1) => Ok((fi, *at, wc.findex)),
        ([], 2) => bail!("ItemsRecipe.hasItem: already applied"),
        _ => bail!(
            "ItemsRecipe.hasItem: {} own / {chest} with-chest calls (want 1 / 1)",
            own.len()
        ),
    }
}

/// Recipe ingredient rows (`ItemsRecipe`: Grimoire recipe cells and their learn
/// tooltip, item tooltips' recipe) mark an ingredient missing from the player's own
/// inventory only; they now count like `hasItemWithChest` (global + every player +
/// chest + boat), matching what crafting pays with (useList checkChest + partyPrepare).
/// Display only. Skipped (logged) on mismatch.
pub(crate) fn patch_party_recipes(code: &mut Bytecode) {
    match plan_recipe_has(code) {
        Ok((fi, at, with_chest)) => {
            if let Opcode::Call4 { fun, .. } = &mut code.functions[fi].ops[at] {
                *fun = with_chest;
            }
            eprintln!(
                "patched party recipes fn@{}: recipe ingredient rows include chest and the other players",
                code.functions[fi].findex.0
            );
        }
        Err(e) => crate::skipped(format!("party recipes skipped: {e:#}")),
    }
}

/// PlayerInventory statics used by the activity pass, matched by name and signature.
struct InvFns {
    count: RefFun,
    count_wc: RefFun,
    has: RefFun,
    has_wc: RefFun,
    try_use: RefFun,
    use_: RefFun,
    cb_t: RefType,
}

/// The one function named `name` with exactly these argument types.
fn static_fn(code: &Bytecode, name: &str, args: &[RefType]) -> Result<RefFun> {
    let hits: Vec<RefFun> = code
        .functions
        .iter()
        .filter(|f| {
            s(code, f.name) == name && f.t.as_fun(code).is_some_and(|ft| ft.args[..] == args[..])
        })
        .map(|f| f.findex)
        .collect();
    match hits[..] {
        [f] => Ok(f),
        _ => bail!("expected one {name}{args:?}, found {}", hits.len()),
    }
}

fn inv_fns(code: &Bytecode, t: &T, m: &Consume) -> Result<InvFns> {
    let cb_t = fun_t(code, code.functions[m.use_list_fi].findex)?.args[3];
    let (inv, st) = (m.inv_t, t.str_);
    Ok(InvFns {
        count: static_fn(code, "count", &[inv, st])?,
        count_wc: static_fn(code, "countWithChest", &[inv, st])?,
        has: static_fn(code, "hasItem", &[inv, st, m.ref_i32, m.null_i32])?,
        has_wc: static_fn(code, "hasItemWithChest", &[inv, st, m.ref_i32, m.null_i32])?,
        try_use: static_fn(code, "tryUse", &[inv, st, m.ref_i32, cb_t])?,
        use_: static_fn(code, "use", &[inv, st, t.bool_, m.ref_i32])?,
        cb_t,
    })
}

/// Op indices of `f`'s direct calls to `target`.
fn calls_to(f: &Function, target: RefFun) -> Vec<usize> {
    f.ops
        .iter()
        .enumerate()
        .filter(|(_, op)| matches!(call_target(op), Some((g, _)) if g == target))
        .map(|(i, _)| i)
        .collect()
}

/// `(fi, at)` of the single call of `class.name` to `own`; with no such call and a
/// call to `party` instead, the pass was already applied.
fn one_call(
    code: &Bytecode,
    class: &str,
    name: &str,
    own: RefFun,
    party: RefFun,
) -> Result<(usize, usize)> {
    let f = method(code, obj_type(code, class)?, name)?;
    let fi = fun_index(code, f.findex)?;
    match calls_to(f, own)[..] {
        [at] => Ok((fi, at)),
        [] if !calls_to(f, party).is_empty() => bail!("{class}.{name}: already applied"),
        ref v => bail!("{class}.{name}: {} calls to fn@{} (want 1)", v.len(), own.0),
    }
}

/// Calls of `f` to `target` whose item argument (`item_arg`) was just loaded from
/// the string global `g` (a `GetGlobal` into that register at most 4 ops before).
fn calls_with_item(f: &Function, target: RefFun, item_arg: usize, g: RefGlobal) -> Vec<usize> {
    calls_to(f, target)
        .into_iter()
        .filter(|&at| {
            let Some((_, args)) = call_target(&f.ops[at]) else {
                return false;
            };
            let r = args[item_arg];
            f.ops[at.saturating_sub(4)..at]
                .iter()
                .rev()
                .find_map(|op| match op {
                    Opcode::GetGlobal { dst, global } if *dst == r => Some(*global == g),
                    _ => None,
                })
                .unwrap_or(false)
        })
        .collect()
}

/// The planned activity edits: `(fi, at, new callee)` swaps, and the `tryUse` / `use`
/// sites that get partyTryUse / partyUse (appended when applying).
struct Acts {
    swaps: Vec<(usize, usize, RefFun)>,
    try_use: (usize, usize),
    use_: (usize, usize),
}

fn plan_activities(code: &Bytecode, t: &T, f: &InvFns) -> Result<Acts> {
    const FISH: &str = "ui.win.FishingAction";
    const PICK: &str = "ui.win.LockPick";
    let mut swaps = vec![
        // fishing: hook counter, cast gate, hook kind choice
        one_call(code, FISH, "updateCounters", f.count, f.count_wc).map(|x| (x, f.count_wc))?,
        one_call(code, FISH, "canFishing", f.has, f.has_wc).map(|x| (x, f.has_wc))?,
        one_call(code, FISH, "setFishhook", f.has, f.has_wc).map(|x| (x, f.has_wc))?,
        // lock picking: lockpick counter, the count deciding use / last-pick break
        one_call(code, PICK, "updateLockPickCount", f.count, f.count_wc)
            .map(|x| (x, f.count_wc))?,
        one_call(code, PICK, "startState", f.count, f.count_wc).map(|x| (x, f.count_wc))?,
    ]
    .into_iter()
    .map(|((fi, at), g)| (fi, at, g))
    .collect::<Vec<_>>();
    let try_use = one_call(code, FISH, "startState", f.try_use, f.try_use)?;
    let use_ = one_call(code, PICK, "startState", f.use_, f.use_)?;
    let lp = existing_str(code, t.str_, "LockPick")?;
    // Chest.tryUnlock's lockpick closure: "no lockpick -> sound, stop" tests
    let tu = method(code, obj_type(code, "ent.p.Chest")?, "tryUnlock")?;
    let mut picks = vec![];
    for op in &tu.ops {
        if let Opcode::InstanceClosure { fun, .. } | Opcode::StaticClosure { fun, .. } = op {
            let ci = fun_index(code, *fun)?;
            let c = &code.functions[ci];
            let own = calls_with_item(c, f.has, 1, lp);
            if !own.is_empty() {
                picks.push((ci, own));
            } else if !calls_with_item(c, f.has_wc, 1, lp).is_empty() {
                bail!("Chest.tryUnlock: already applied");
            }
        }
    }
    let [(ci, ref own)] = picks[..] else {
        bail!(
            "Chest.tryUnlock: {} lockpick closures (want 1)",
            picks.len()
        );
    };
    if own.len() != 2 {
        bail!("Chest.tryUnlock: {} lockpick tests (want 2)", own.len());
    }
    swaps.extend(own.iter().map(|&at| (ci, at, f.has_wc)));
    // crime cave HUD lockpick counter
    let cc = method(code, obj_type(code, "world.CrimeCaveContent")?, "update")?;
    let ci = fun_index(code, cc.findex)?;
    match calls_with_item(cc, f.count, 1, lp)[..] {
        [at] => swaps.push((ci, at, f.count_wc)),
        ref v => bail!(
            "CrimeCaveContent.update: {} lockpick counts (want 1)",
            v.len()
        ),
    }
    Ok(Acts {
        swaps,
        try_use,
        use_,
    })
}

/// `partyTryUse(inv, item, count, cb)` (PlayerInventory.tryUse's signature) or
/// `partyUse(inv, item, stolenFirst, count)` (PlayerInventory.use's): the vanilla
/// call when `inv` alone holds `count` (default 1), else
/// `useList(inv, [{item, count, quality: null}], true, cb or noop)`, which pays
/// own -> chest -> boat -> other players (partyPrepare) on the host, or RPCs it
/// there from a client.
fn add_party_use(
    code: &mut Bytecode,
    t: &T,
    m: &Consume,
    f: &InvFns,
    with_cb: bool,
    noop: RefFun,
) -> Result<RefFun> {
    let args = if with_cb {
        vec![m.inv_t, t.str_, m.ref_i32, f.cb_t]
    } else {
        vec![m.inv_t, t.str_, t.bool_, m.ref_i32]
    };
    let cnt = Reg(if with_cb { 2 } else { 3 });
    let mut g = Regs(args.clone());
    let n = g.r(t.i32_);
    let own = g.r(t.i32_);
    let v = g.r(t.void);
    let ty = g.r(m.type_t);
    let arr = g.r(m.arr_t);
    let list = g.r(m.list_t);
    let e = g.r(m.entry_t);
    let q = g.r(m.null_i32);
    let k = g.r(t.i32_);
    let b = g.r(t.bool_);
    let cb = if with_cb { Reg(3) } else { g.r(f.cb_t) };
    let one = int_const(code, 1);
    let zero = int_const(code, 0);
    let use_list = code.functions[m.use_list_fi].findex;
    let mut a = Asm::new();
    a.jmp(
        Opcode::JNotNull {
            reg: cnt,
            offset: 0,
        },
        "deref",
    );
    a.op(Opcode::Int { dst: n, ptr: one });
    a.jmp(Opcode::JAlways { offset: 0 }, "have");
    a.label("deref");
    a.op(Opcode::Unref { dst: n, src: cnt });
    a.label("have");
    a.op(Opcode::Call2 {
        dst: own,
        fun: f.count,
        arg0: Reg(0),
        arg1: Reg(1),
    });
    a.jmp(
        Opcode::JSLt {
            a: own,
            b: n,
            offset: 0,
        },
        "party",
    );
    a.op(Opcode::Call4 {
        dst: v,
        fun: if with_cb { f.try_use } else { f.use_ },
        arg0: Reg(0),
        arg1: Reg(1),
        arg2: Reg(2),
        arg3: Reg(3),
    });
    a.op(Opcode::Ret { ret: v });
    a.label("party");
    a.op(Opcode::Type {
        dst: ty,
        ty: m.entry_t,
    });
    a.op(Opcode::Int { dst: k, ptr: zero });
    a.op(Opcode::Call2 {
        dst: arr,
        fun: m.alloc,
        arg0: ty,
        arg1: k,
    });
    a.op(Opcode::Call1 {
        dst: list,
        fun: m.wrap,
        arg0: arr,
    });
    a.op(Opcode::New { dst: e });
    a.op(Opcode::SetField {
        obj: e,
        field: m.entry_item,
        src: Reg(1),
    });
    a.op(Opcode::SetField {
        obj: e,
        field: m.entry_count,
        src: n,
    });
    a.op(Opcode::Null { dst: q });
    a.op(Opcode::SetField {
        obj: e,
        field: m.entry_quality,
        src: q,
    });
    a.op(Opcode::Call2 {
        dst: k,
        fun: m.push,
        arg0: list,
        arg1: e,
    });
    if !with_cb {
        a.op(Opcode::StaticClosure { dst: cb, fun: noop });
    }
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::Call4 {
        dst: v,
        fun: use_list,
        arg0: Reg(0),
        arg1: list,
        arg2: b,
        arg3: cb,
    });
    a.op(Opcode::Ret { ret: v });
    push_fn(code, args, t.void, g.0, a.finish(), m.dbg_file)
}

/// Test harness: `pay(inv, item, quality)`, a with-chest cost of one `item`; its
/// callback prints "harness: pay true|false".
#[cfg(feature = "harness")]
pub(crate) fn add_harness_pay(code: &mut Bytecode, println: RefFun) -> Result<RefFun> {
    let t = types(code)?;
    let m = consume_refs(code, &t)?;
    let f = inv_fns(code, &t, &m)?;
    let done = add_noop_cb(code, &t, &f, m.dbg_file)?;
    let (yes, no) = (
        job_xp::str_global(code, t.str_, "harness: pay true"),
        job_xp::str_global(code, t.str_, "harness: pay false"),
    );
    let fi = fun_index(code, done)?;
    let g = &mut code.functions[fi];
    let (v, msg) = (Reg(1), new_reg(g, t.str_));
    g.ops = vec![
        Opcode::GetGlobal {
            dst: msg,
            global: yes,
        },
        Opcode::JTrue {
            cond: Reg(0),
            offset: 1,
        },
        Opcode::GetGlobal {
            dst: msg,
            global: no,
        },
        Opcode::Call1 {
            dst: v,
            fun: println,
            arg0: msg,
        },
        Opcode::Ret { ret: v },
    ];
    g.debug_info = Some(vec![(m.dbg_file, 1); g.ops.len()]);
    let args = vec![m.inv_t, t.str_, m.null_i32];
    let mut r = Regs(args.clone());
    let (v, n, ty, arr, list, e, b, cb) = (
        r.r(t.void),
        r.r(t.i32_),
        r.r(m.type_t),
        r.r(m.arr_t),
        r.r(m.list_t),
        r.r(m.entry_t),
        r.r(t.bool_),
        r.r(f.cb_t),
    );
    let (zero, one) = (int_const(code, 0), int_const(code, 1));
    let mut a = Asm::new();
    a.op(Opcode::Type {
        dst: ty,
        ty: m.entry_t,
    });
    a.op(Opcode::Int { dst: n, ptr: zero });
    a.call(arr, m.alloc, &[ty, n]);
    a.call(list, m.wrap, &[arr]);
    a.op(Opcode::New { dst: e });
    a.op(Opcode::Int { dst: n, ptr: one });
    for (field, src) in [
        (m.entry_item, Reg(1)),
        (m.entry_count, n),
        (m.entry_quality, Reg(2)),
    ] {
        a.op(Opcode::SetField { obj: e, field, src });
    }
    a.call(n, m.push, &[list, e]);
    a.op(Opcode::Bool {
        dst: b,
        value: ValBool(true),
    });
    a.op(Opcode::StaticClosure { dst: cb, fun: done });
    let use_list = code.functions[m.use_list_fi].findex;
    a.op(Opcode::Call4 {
        dst: v,
        fun: use_list,
        arg0: Reg(0),
        arg1: list,
        arg2: b,
        arg3: cb,
    });
    a.op(Opcode::Ret { ret: v });
    push_fn(code, args, t.void, r.0, a.finish(), m.dbg_file)
}

/// `(Bool) -> Void` that does nothing (useList's callback for partyUse).
fn add_noop_cb(code: &mut Bytecode, t: &T, f: &InvFns, dbg_file: usize) -> Result<RefFun> {
    let ret = Reg(1);
    let noop = push_fn(
        code,
        vec![t.bool_],
        t.void,
        vec![t.bool_, t.void],
        vec![Opcode::Ret { ret }],
        dbg_file,
    )?;
    // closures must carry the callback's own function type
    let fi = fun_index(code, noop)?;
    code.functions[fi].t = f.cb_t;
    code.types.pop();
    Ok(noop)
}

/// Fishing hooks and lockpicks are counted, required and consumed from the party
/// (own inventory + camp chest + boat chest + the other players), like the with-chest
/// costs above. Fishing: the hook counter (`updateCounters`), the cast gate
/// (`canFishing`) and the hook kind (`setFishhook`) use countWithChest /
/// hasItemWithChest; the host's hook wear-out `tryUse` becomes partyTryUse. Lock
/// picking: the "pick the lock" gate in Chest.tryUnlock, the lockpick counters
/// (LockPick, crime cave HUD) and the count deciding the use use the party; the
/// per-attempt `use` becomes partyUse. Own inventory first (vanilla call), the rest
/// through useList(checkChest = true) + partyPrepare. Skipped (logged) on mismatch.
pub(crate) fn patch_party_activities(code: &mut Bytecode) {
    let plan = || -> Result<(T, Consume, InvFns, Acts)> {
        let t = types(code)?;
        let m = consume_refs(code, &t)?;
        let f = inv_fns(code, &t, &m)?;
        let acts = plan_activities(code, &t, &f)?;
        Ok((t, m, f, acts))
    };
    let (t, m, f, acts) = match plan() {
        Ok(p) => p,
        Err(e) => {
            crate::skipped(format!("party activities skipped: {e:#}"));
            return;
        }
    };
    let snap = Snap::take(code);
    let added = (|| -> Result<(RefFun, RefFun)> {
        let noop = add_noop_cb(code, &t, &f, m.dbg_file)?;
        let tu = add_party_use(code, &t, &m, &f, true, noop)?;
        let us = add_party_use(code, &t, &m, &f, false, noop)?;
        Ok((tu, us))
    })();
    let (tu, us) = match added {
        Ok(x) => x,
        Err(e) => {
            snap.restore(code);
            crate::skipped(format!("party activities skipped: {e:#}"));
            return;
        }
    };
    let edits = acts.swaps.iter().copied().chain([
        (acts.try_use.0, acts.try_use.1, tu),
        (acts.use_.0, acts.use_.1, us),
    ]);
    for (fi, at, g) in edits {
        match &mut code.functions[fi].ops[at] {
            Opcode::Call2 { fun, .. } | Opcode::Call4 { fun, .. } => *fun = g,
            _ => unreachable!("planned call site"),
        }
    }
    eprintln!(
        "patched party activities: fishing hooks and lockpicks counted and used from the party ({} call sites, partyTryUse fn@{} partyUse fn@{})",
        acts.swaps.len() + 2,
        tu.0,
        us.0
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::testutil::*;
    use crate::testsim::{Sim, V};
    use std::collections::HashMap;

    /// DX11 and OpenGL images; none (nothing is tested) without the game.
    fn images() -> Vec<Vec<u8>> {
        [HLBOOT, r"D:\Steam\steamapps\common\Wartales\sdlboot.dat"]
            .iter()
            .filter_map(|p| std::fs::read(p).ok())
            .collect()
    }

    /// Ops `apply_guard` inserts.
    const GUARD: usize = 5;

    /// `b` is `a` plus the guard; whether the patched loop skips a player.
    fn check_guard(a: &Bytecode, b: &Bytecode, fi: usize) {
        let g = plan_guard(a, fi).expect("guard");
        let f = &b.functions[fi];
        check_types(b, f, g.at..g.at + GUARD);
        check_flow(f);
        assert!(unreachable_ops(f).is_empty());
        assert!(plan_guard(b, fi).is_err());
        let skips = |connected: bool, flags: i32| {
            let mut sim = Sim::new(b, b.functions.len(), |_, _, _| None, |_, _, _| V::Null);
            let mut r = vec![V::Null; f.regs.len()];
            r[g.player.0 as usize] = sim.c.obj(&[(g.conn, V::B(connected))]);
            r[g.flags.0 as usize] = V::I(flags);
            let (next, body) = (g.next + GUARD, g.at + GUARD);
            sim.span(f.findex, &mut r, g.at, &[next, body]) == next
        };
        for flags in [6, 7 | 256, 1023] {
            assert!(!skips(true, flags) && !skips(false, flags), "vanilla flags");
            assert!(!skips(true, flags | F_LIVE), "connected player");
            assert!(skips(false, flags | F_LIVE), "player who left");
        }
    }

    /// The guarded function without its guard: the original ops, except a changed flag.
    fn unguard(a: &Bytecode, b: &Bytecode, fi: usize) -> Function {
        let g = plan_guard(a, fi).expect("guard");
        let (orig, new) = (&a.functions[fi], &b.functions[fi]);
        assert_eq!(new.ops.len(), orig.ops.len() + GUARD);
        let mut f = orig.clone();
        for i in 0..f.ops.len() {
            let k = if i < g.at { i } else { i + GUARD };
            let to: Vec<usize> = jump_targets(orig, i)
                .iter()
                .map(|&t| if t < g.at { t } else { t + GUARD })
                .collect();
            assert_eq!(jump_targets(new, k), to);
            if to.is_empty() {
                f.ops[i] = new.ops[k].clone();
            }
        }
        f
    }

    /// A host with `players`: `(connected, cells of (quality, count))`, the first one
    /// is the host. `use` runs at once on the host's own inventory and is only
    /// logged for the others (their machine has not answered yet).
    struct Party<'a> {
        sim: Sim<'a>,
        m: &'a Consume,
        l: &'a Cells,
        invs: Vec<V>,
    }

    fn int(v: V) -> i32 {
        match v {
            V::I(n) => n,
            o => panic!("not an int: {o:?}"),
        }
    }

    /// `(quality, count)` of every filled cell; the checksums must be right.
    fn cells(c: &crate::testsim::Core, m: &Consume, l: &Cells, inv: &V) -> Vec<(i32, i32)> {
        let arr = c.get(&c.get(inv, l.content), l.proxy_array.0);
        let raw = c.get(&arr, m.arr_raw.0);
        (0..int(c.get(&arr, m.arr_len)))
            .map(|i| c.key_get(&raw, &format!("i{i}")))
            .filter(|v| *v != V::Null)
            .map(|v| {
                let n = int(c.get(&v, l.count));
                assert_eq!(int(c.get(&v, l.chk)), (n * 31) ^ 1533205357);
                (int(c.key_get(&c.get(&v, l.k.0), "quality")), n)
            })
            .collect()
    }

    impl<'a> Party<'a> {
        fn new(
            code: &'a Bytecode,
            orig_n: usize,
            m: &'a Consume,
            l: &'a Cells,
            players: &[(bool, &[(i32, i32)])],
        ) -> Self {
            let (len, raw) = (m.arr_len, m.arr_raw.0);
            let stub = move |c: &mut crate::testsim::Core, f: RefFun, a: &[V]| {
                Some(match f {
                    f if f == m.count => V::I(
                        cells(c, m, l, &a[0])
                            .iter()
                            .filter(|(q, _)| a[2] == V::Null || a[2] == V::I(*q))
                            .map(|(_, n)| n)
                            .sum(),
                    ),
                    f if f == m.use_ => {
                        c.log.push(("use", a.to_vec()));
                        V::Null
                    }
                    f if f == m.is_global => V::B(false),
                    f if f == m.get_camp.0 => c.obj(&[]),
                    f if f == m.get_tool.0 || f == m.alloc => V::Null,
                    f if f == m.wrap => c.arr(len, raw, vec![]),
                    f if f == l.get_count => c.get(&a[0], l.count),
                    f if f == m.push => {
                        let n = int(c.get(&a[0], len));
                        let items = c.get(&a[0], raw);
                        c.key_set(&items, format!("i{n}"), a[1].clone());
                        c.set(&a[0], len, V::I(n + 1));
                        V::I(n + 1)
                    }
                    _ => return None,
                })
            };
            let method = move |c: &mut crate::testsim::Core, f: usize, a: &[V]| {
                assert_eq!(f, l.quality.0);
                c.key_get(&a[0], "quality")
            };
            let mut sim = Sim::new(code, orig_n, stub, method);
            let c = &mut sim.c;
            let (mut invs, mut list) = (vec![], vec![]);
            for (connected, held) in players {
                let mut slots = vec![V::Null];
                for (q, n) in *held {
                    let k = c.obj(&[(l.kind, V::S("Cure".into()))]);
                    c.key_set(&k, "quality".into(), V::I(*q));
                    slots.push(c.obj(&[
                        (l.k.0, k),
                        (l.count, V::I(*n)),
                        (l.chk, V::I((n * 31) ^ 1533205357)),
                    ]));
                }
                let arr = c.arr(len, raw, slots);
                let content = c.obj(&[(l.proxy_array.0, arr)]);
                let inv = c.obj(&[(l.content, content)]);
                list.push(c.obj(&[
                    (m.player_inv, inv.clone()),
                    (m.player_conn, V::B(*connected)),
                ]));
                invs.push(inv);
            }
            let arr = c.arr(len, raw, list);
            let proxy = c.obj(&[(m.proxy_array.0, arr)]);
            let state = c.obj(&[(m.players.0, proxy)]);
            let game = c.obj(&[(m.game_auth, V::B(true)), (m.game_state.0, state)]);
            let cls = c.obj(&[(m.game_inst.0, game)]);
            c.globals = HashMap::from([(m.game_cls.0 .0, cls)]);
            Party { sim, m, l, invs }
        }

        /// A cost of `need` cures paid by the host: the part asked from vanilla (None:
        /// the list is untouched; Some(0): entry omitted) and what was used from whom.
        fn pay(&mut self, need: i32, quality: V) -> (Option<i32>, Vec<(usize, i32)>) {
            let (m, c) = (self.m, &mut self.sim.c);
            let entry = c.obj(&[
                (m.entry_item, V::S("Cure".into())),
                (m.entry_count, V::I(need)),
                (m.entry_quality, quality),
            ]);
            let cost = c.arr(m.arr_len, m.arr_raw.0, vec![entry]);
            let prologue = &self.sim.code.functions[m.use_list_fi].ops[1];
            let prep = call_target(prologue).expect("partyPrepare call").0;
            let out = self.sim.run(prep, vec![self.invs[0].clone(), cost.clone()]);
            let c = &mut self.sim.c;
            let left = (out != cost).then(|| {
                let n = int(c.get(&out, m.arr_len));
                if n == 0 {
                    0
                } else {
                    assert_eq!(n, 1);
                    let e = c.key_get(&c.get(&out, m.arr_raw.0), "i0");
                    let cnt = int(c.get(&e, m.entry_count));
                    assert!(cnt > 0, "partyPrepare emitted count {cnt}");
                    cnt
                }
            });
            let used = c.take("use").into_iter().map(|a| {
                let who = self.invs.iter().position(|i| *i == a[0]);
                (who.unwrap(), int(a[3].clone()))
            });
            (left, used.collect())
        }

        fn cells(&self, player: usize) -> Vec<(i32, i32)> {
            cells(&self.sim.c, self.m, self.l, &self.invs[player])
        }
    }

    /// The patched image with what `Party` needs, for both renderers.
    fn patched_parties(test: impl Fn(&Bytecode, usize, &Consume, &Cells)) {
        for image in images() {
            let mut code = read(&image);
            let n = code.functions.len();
            patch_party_inventory(&mut code);
            let t = types(&code).unwrap();
            let m = consume_refs(&code, &t).unwrap();
            let l = plan_cells(&code, &t, &m).unwrap();
            test(&code, n, &m, &l);
        }
    }

    /// One cure held by another player pays once, before their machine has answered.
    #[test]
    fn unanswered_use_is_not_spent_twice() {
        patched_parties(|code, n, m, l| {
            let mut p = Party::new(code, n, m, l, &[(true, &[]), (true, &[(0, 1)])]);
            assert_eq!(p.pay(1, V::Null), (Some(0), vec![(1, 1)]));
            assert_eq!(p.cells(1), []);
            assert_eq!(p.pay(1, V::Null), (None, vec![]));

            // several cells, a partly used stack, the next player in turn
            let held: [(bool, &[(i32, i32)]); 3] =
                [(true, &[]), (true, &[(0, 2), (0, 3)]), (true, &[(0, 4)])];
            let mut p = Party::new(code, n, m, l, &held);
            assert_eq!(p.pay(4, V::Null), (Some(0), vec![(1, 4)]));
            assert_eq!(p.cells(1), [(0, 1)]);
            assert_eq!(p.pay(4, V::Null), (Some(0), vec![(1, 1), (2, 3)]));
            assert_eq!(p.pay(2, V::Null), (None, vec![]));
            assert_eq!(p.cells(2), [(0, 1)]);

            // only the asked quality is set aside
            let mut p = Party::new(code, n, m, l, &[(true, &[]), (true, &[(0, 1), (2, 1)])]);
            assert_eq!(p.pay(1, V::I(0)), (Some(0), vec![(1, 1)]));
            assert_eq!(p.cells(1), [(2, 1)]);
            assert_eq!(p.pay(1, V::I(0)), (None, vec![]));
        });
    }

    /// When `use` ran on this machine (a guest's cost paid from the host's own
    /// inventory) nothing more is taken.
    #[test]
    fn reserve_keeps_an_already_lowered_count() {
        patched_parties(|code, n, m, l| {
            let mut p = Party::new(code, n, m, l, &[(true, &[(0, 2)])]);
            let reserve = code.functions[n].findex;
            let args = |left| vec![p.invs[0].clone(), V::S("Cure".into()), V::I(left), V::Null];
            let (same, less) = (args(2), args(1));
            p.sim.run(reserve, same);
            assert_eq!(p.cells(0), [(0, 2)]);
            p.sim.run(reserve, less);
            assert_eq!(p.cells(0), [(0, 1)]);
        });
    }
    /// Without authority, Inventory.use sends the requested quality to the owner.
    #[test]
    fn remote_use_keeps_quality() {
        for image in images() {
            let mut code = read(&image);
            patch_party_inventory(&mut code);
            let m = consume_refs(&code, &types(&code).unwrap()).unwrap();
            let (host, _) = field(&code, m.inv_t, "__host").unwrap();
            for q in [V::I(0), V::I(2), V::Null] {
                let stub = |c: &mut crate::testsim::Core, f: RefFun, a: &[V]| {
                    Some(match fname(&code, f) {
                        "hasAuthority" => V::B(false),
                        "netUse" => {
                            c.log.push(("netUse", a.to_vec()));
                            V::Null
                        }
                        n => panic!("{n}"),
                    })
                };
                let mut sim = Sim::new(&code, 0, stub, |_, _, _| V::Null);
                let h = sim.c.obj(&[]);
                let inv = sim.c.obj(&[(host, h)]);
                let args = vec![inv, V::S("Ale".into()), V::B(true), V::I(1), q];
                sim.run(m.use_, args.clone());
                assert_eq!(sim.c.take("netUse"), [args]);
            }
        }
    }

    /// Items of a player who left never pay: vanilla gets the untouched list (and
    /// refuses it) unless the connected players cover the cost.
    #[test]
    fn disconnected_player_does_not_pay() {
        patched_parties(|code, n, m, l| {
            let pay = |players: &[(bool, i32)], need| {
                let held: Vec<[(i32, i32); 1]> = players.iter().map(|(_, k)| [(0, *k)]).collect();
                let players: Vec<(bool, &[(i32, i32)])> = players
                    .iter()
                    .zip(&held)
                    .map(|((on, _), h)| (*on, &h[..]))
                    .collect();
                Party::new(code, n, m, l, &players).pay(need, V::Null)
            };
            assert_eq!(pay(&[(true, 1), (true, 2)], 3), (Some(1), vec![(1, 2)]));
            assert_eq!(pay(&[(true, 1), (false, 2)], 3), (None, vec![]));
            assert_eq!(
                pay(&[(true, 0), (false, 5), (true, 1)], 1),
                (Some(0), vec![(2, 1)])
            );
            assert_eq!(pay(&[(true, 0), (false, 5), (true, 1)], 2), (None, vec![]));
        });
    }

    /// Entries paid entirely by other players (`have == 0`) are omitted from the list
    /// passed to vanilla (avoiding `count: 0` failing `_useList -> hasItem` when
    /// `chest == null && boat == null`), while own/partial costs keep their entries.
    #[test]
    fn party_prepare_omits_zero_count_entries() {
        patched_parties(|code, n, m, l| {
            let prep = call_target(&code.functions[m.use_list_fi].ops[1])
                .expect("partyPrepare call")
                .0;
            let run = |p: &mut Party<'_>, entries: &[(&str, i32, V)]| {
                let items: Vec<V> = entries
                    .iter()
                    .map(|(item, cnt, q)| {
                        p.sim.c.obj(&[
                            (m.entry_item, V::S((*item).into())),
                            (m.entry_count, V::I(*cnt)),
                            (m.entry_quality, q.clone()),
                        ])
                    })
                    .collect();
                let cost = p.sim.c.arr(m.arr_len, m.arr_raw.0, items);
                let out = p.sim.run(prep, vec![p.invs[0].clone(), cost.clone()]);
                let untouched = out == cost;
                let len = int(p.sim.c.get(&out, m.arr_len));
                let raw = p.sim.c.get(&out, m.arr_raw.0);
                let left: Vec<(V, i32)> = (0..len)
                    .map(|i| {
                        let e = p.sim.c.key_get(&raw, &format!("i{i}"));
                        (
                            p.sim.c.get(&e, m.entry_item),
                            int(p.sim.c.get(&e, m.entry_count)),
                        )
                    })
                    .collect();
                let used: Vec<(usize, i32)> = p
                    .sim
                    .c
                    .take("use")
                    .into_iter()
                    .map(|a| {
                        let who = p.invs.iter().position(|i| *i == a[0]).unwrap();
                        (who, int(a[3].clone()))
                    })
                    .collect();
                (untouched, left, used)
            };

            // fully paid by another player (have == 0, chest == null, boat == null):
            // omitted from `out` (old code emitted `{Cure, 0}`, len 1)
            let mut p = Party::new(code, n, m, l, &[(true, &[]), (true, &[(0, 2)])]);
            let (untouched, left, used) = run(&mut p, &[("Cure", 2, V::Null)]);
            assert!(!untouched);
            assert!(left.is_empty());
            assert_eq!(used, [(1, 2)]);
            assert_eq!(p.cells(1), []);

            // mixed list: foreign-paid entry omitted, untouched entry kept
            let mut p = Party::new(code, n, m, l, &[(true, &[]), (true, &[(0, 1)])]);
            let (untouched, left, used) =
                run(&mut p, &[("Cure", 1, V::Null), ("Light", 1, V::Null)]);
            assert!(!untouched);
            assert_eq!(left, [(V::S("Light".into()), 1)]);
            assert_eq!(used, [(1, 1)]);

            // partial own + foreign: positive remainder kept for vanilla
            let mut p = Party::new(code, n, m, l, &[(true, &[(0, 1)]), (true, &[(0, 2)])]);
            let (untouched, left, used) = run(&mut p, &[("Cure", 3, V::Null)]);
            assert!(!untouched);
            assert_eq!(left, [(V::S("Cure".into()), 1)]);
            assert_eq!(used, [(1, 2)]);
            assert_eq!(p.cells(1), []);

            // solo / own items sufficient: original list returned untouched
            let mut p = Party::new(code, n, m, l, &[(true, &[(0, 3)])]);
            let (untouched, left, used) = run(&mut p, &[("Cure", 2, V::Null)]);
            assert!(untouched);
            assert_eq!(left, [(V::S("Cure".into()), 2)]);
            assert!(used.is_empty());
            assert_eq!(p.cells(0), [(0, 3)]);

            // co-op with own items sufficient: untouched, other player not charged
            let mut p = Party::new(code, n, m, l, &[(true, &[(0, 2)]), (true, &[(0, 2)])]);
            let (untouched, left, used) = run(&mut p, &[("Cure", 2, V::Null)]);
            assert!(untouched);
            assert_eq!(left, [(V::S("Cure".into()), 2)]);
            assert!(used.is_empty());
            assert_eq!(p.cells(1), [(0, 2)]);
        });
    }
    /// Patches a copy of the installed game (skipped when absent): useList only gains
    /// its two-op prologue, partyPrepare is well typed, the dialog functions change
    /// only at the planned ops, nothing else changes, the image round-trips, and a
    /// second pass changes nothing.
    #[test]
    fn patches_installed_game() {
        for image in images() {
            patches_installed_game_on(&image);
        }
    }

    fn patches_installed_game_on(image: &[u8]) {
        let orig = read(image);
        let t = types(&orig).expect("types");
        let m = plan_consume(&orig, &t).expect("plan consume");
        let ul = orig.functions[m.use_list_fi].findex;
        let d = plan_dialog(&orig, ul).expect("plan dialog");
        assert_eq!(d.edits.len(), 16);
        assert_eq!(d.ints.len(), 4);
        let (qfi, qat, _) = plan_quality(&orig, &m).expect("plan quality");
        let edited: Vec<(usize, usize)> = d
            .edits
            .iter()
            .map(|e| (e.fi, e.at))
            .chain(d.ints.iter().map(|(fi, at, _)| (*fi, *at)))
            .chain([(qfi, qat)])
            .collect();
        let mut code = read(image);
        patch_party_inventory(&mut code);
        let patched = write(&code);
        let back = read(&patched);

        let nf = orig.functions.len();
        assert_eq!(back.functions.len(), nf + 2); // partyReserve, partyPrepare
        assert_eq!(back.types[..orig.types.len()], orig.types[..]);
        assert_eq!(back.ints[..orig.ints.len()], orig.ints[..]);
        assert_eq!(back.globals[..orig.globals.len()], orig.globals[..]);
        for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            if i == m.use_list_fi {
                shifted(a, b, 0, 2);
                assert!(matches!(
                    b.ops[0],
                    Opcode::JFalse {
                        cond: Reg(2),
                        offset: 1
                    }
                ));
                assert!(
                    matches!(b.ops[1], Opcode::Call2 { dst: Reg(1), arg0: Reg(0), arg1: Reg(1), fun } if fun.0 == nf_findex(&back, nf + 1))
                );
                check_types(&back, b, 0..2);
                continue;
            }
            assert_eq!(a.regs, b.regs, "fn#{i}");
            assert_eq!(a.ops.len(), b.ops.len(), "fn#{i}");
            for (k, (x, y)) in a.ops.iter().zip(&b.ops).enumerate() {
                let same = format!("{x:?}") == format!("{y:?}");
                assert_eq!(
                    same,
                    !edited.contains(&(i, k)),
                    "fn#{i} op {k}: {x:?} -> {y:?}"
                );
            }
            if edited.iter().any(|(fi, _)| *fi == i) {
                check_types(&back, b, 0..b.ops.len());
            }
        }
        for f in &back.functions[nf..] {
            check_types(&back, f, 0..f.ops.len());
            check_flow(f);
            assert!(unreachable_ops(f).is_empty());
        }
        // flag constants
        for (fi, at, v) in &d.ints {
            let Opcode::Int { ptr, .. } = back.functions[*fi].ops[*at] else {
                panic!("not an Int");
            };
            assert_eq!(back.ints[ptr.0], *v);
        }

        let mut again = read(&patched);
        assert!(plan_consume(&again, &t).is_err());
        assert!(plan_dialog(&again, ul).is_err());
        patch_party_inventory(&mut again);
        assert!(write(&again) == patched);
    }

    fn nf_findex(code: &Bytecode, i: usize) -> usize {
        code.functions[i].findex.0
    }

    /// hasItemWithChest / countWithChest: only their `Int 2` flag becomes the party
    /// scope, getItemCount / findBestMatch only gain the guard; idempotent.
    #[test]
    fn patches_counts() {
        for image in images() {
            patches_counts_on(&image);
        }
    }

    fn patches_counts_on(image: &[u8]) {
        let orig = read(image);
        let mut code = read(image);
        patch_party_counts(&mut code);
        let patched = write(&code);
        let back = read(&patched);
        assert_eq!(back.ints[..orig.ints.len()], orig.ints[..]);
        let mut changed = 0;
        let mut guarded = vec![];
        for (fi, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            let mut b = b.clone();
            if a.ops.len() != b.ops.len() {
                check_guard(&orig, &back, fi);
                guarded.push(s(&orig, a.name));
                b = unguard(&orig, &back, fi);
            }
            for (x, y) in a.ops.iter().zip(&b.ops) {
                if format!("{x:?}") != format!("{y:?}") {
                    let (Opcode::Int { dst: d1, ptr: p1 }, Opcode::Int { dst: d2, ptr: p2 }) =
                        (x, y)
                    else {
                        panic!("unexpected edit {x:?} -> {y:?}");
                    };
                    assert_eq!(d1, d2);
                    assert_eq!((orig.ints[p1.0], back.ints[p2.0]), (2, F_PLAYER | F_PARTY));
                    assert!(["hasItemWithChest", "countWithChest"].contains(&s(&orig, a.name)));
                    changed += 1;
                }
            }
        }
        assert_eq!(changed, 2);
        assert_eq!(guarded, ["getItemCount", "findBestMatch"]);
        let mut again = read(&patched);
        patch_party_counts(&mut again);
        assert!(write(&again) == patched);
    }

    /// Heal panel / injury tooltip: player -> party flag and the guard;
    /// Button.syncText: chest -> chest + party; idempotent.
    #[test]
    fn patches_lists() {
        for image in images() {
            patches_lists_on(&image);
        }
    }

    fn patches_lists_on(image: &[u8]) {
        let orig = read(image);
        let mut code = read(image);
        patch_party_lists(&mut code);
        let patched = write(&code);
        let back = read(&patched);
        assert_eq!(back.ints[..orig.ints.len()], orig.ints[..]);
        let mut changed = vec![];
        let mut guarded = vec![];
        for (fi, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            let mut b = b.clone();
            if a.ops.len() != b.ops.len() {
                check_guard(&orig, &back, fi);
                guarded.push(s(&orig, a.name));
                b = unguard(&orig, &back, fi);
            }
            for (x, y) in a.ops.iter().zip(&b.ops) {
                if format!("{x:?}") != format!("{y:?}") {
                    let (Opcode::Int { dst: d1, ptr: p1 }, Opcode::Int { dst: d2, ptr: p2 }) =
                        (x, y)
                    else {
                        panic!("unexpected edit {x:?} -> {y:?}");
                    };
                    assert_eq!(d1, d2);
                    changed.push((
                        s(&orig, a.name).to_string(),
                        orig.ints[p1.0],
                        back.ints[p2.0],
                    ));
                }
            }
        }
        changed.sort();
        assert_eq!(
            changed,
            [
                ("getTipContent".to_string(), 2, F_PLAYER | F_PARTY),
                ("init".to_string(), 2, F_PLAYER | F_PARTY),
                ("syncText".to_string(), 256, F_CHEST | F_PARTY),
            ]
        );
        guarded.sort();
        assert_eq!(guarded, ["getTipContent", "init"]);
        let mut again = read(&patched);
        assert!(plan_iter_flags(&again, "ui.win.InjuryHealPanel", "init").is_err());
        assert!(plan_button_flags(&again).is_err());
        patch_party_lists(&mut again);
        assert!(write(&again) == patched);
    }

    /// ItemsRecipe.hasItem: only its own-inventory hasItem call becomes
    /// hasItemWithChest; idempotent.
    #[test]
    fn patches_recipes() {
        for image in images() {
            patches_recipes_on(&image);
        }
    }

    fn patches_recipes_on(image: &[u8]) {
        let orig = read(image);
        let (fi, at, wc) = plan_recipe_has(&orig).expect("plan");
        let mut code = read(image);
        patch_party_recipes(&mut code);
        let patched = write(&code);
        let back = read(&patched);
        assert_eq!(back.functions.len(), orig.functions.len());
        let mut changed = vec![];
        for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            assert_eq!(a.regs, b.regs);
            assert_eq!(a.ops.len(), b.ops.len());
            for (k, (x, y)) in a.ops.iter().zip(&b.ops).enumerate() {
                if format!("{x:?}") != format!("{y:?}") {
                    changed.push((i, k));
                }
            }
        }
        assert_eq!(changed, [(fi, at)]);
        assert!(matches!(back.functions[fi].ops[at], Opcode::Call4 { fun, .. } if fun == wc));
        check_types(&back, &back.functions[fi], 0..back.functions[fi].ops.len());
        let mut again = read(&patched);
        assert!(plan_recipe_has(&again).is_err());
        patch_party_recipes(&mut again);
        assert!(write(&again) == patched);
    }

    /// Activities: only the planned call sites change (same-signature callees), three
    /// well-typed functions are appended (noop, partyTryUse, partyUse), the image
    /// round-trips, a second pass changes nothing; also after the useList prologue.
    #[test]
    fn patches_activities() {
        for image in images() {
            patches_activities_on(&image);
        }
    }

    fn patches_activities_on(image: &[u8]) {
        let orig = read(image);
        let t = types(&orig).expect("types");
        let m = consume_refs(&orig, &t).expect("refs");
        let f = inv_fns(&orig, &t, &m).expect("inv fns");
        let acts = plan_activities(&orig, &t, &f).expect("plan");
        assert_eq!(acts.swaps.len(), 8);
        let mut planned: Vec<(usize, usize)> = acts
            .swaps
            .iter()
            .map(|(fi, at, _)| (*fi, *at))
            .chain([acts.try_use, acts.use_])
            .collect();
        planned.sort();
        let mut code = read(image);
        patch_party_activities(&mut code);
        let patched = write(&code);
        let back = read(&patched);
        let nf = orig.functions.len();
        assert_eq!(back.functions.len(), nf + 3);
        assert_eq!(back.types[..orig.types.len()], orig.types[..]);
        let mut changed = vec![];
        for (i, (a, b)) in orig.functions.iter().zip(&back.functions).enumerate() {
            assert_eq!(a.regs, b.regs);
            assert_eq!(a.ops.len(), b.ops.len());
            for (k, (x, y)) in a.ops.iter().zip(&b.ops).enumerate() {
                if format!("{x:?}") != format!("{y:?}") {
                    changed.push((i, k));
                }
            }
            if planned.iter().any(|(fi, _)| *fi == i) {
                check_types(&back, b, 0..b.ops.len());
            }
        }
        assert_eq!(changed, planned);
        let (tu, us) = (back.functions[nf + 1].findex, back.functions[nf + 2].findex);
        let at = |(fi, k): (usize, usize)| call_target(&back.functions[fi].ops[k]).unwrap().0;
        assert_eq!(at(acts.try_use), tu);
        assert_eq!(at(acts.use_), us);
        assert_eq!(fun_t(&back, tu).unwrap(), fun_t(&orig, f.try_use).unwrap());
        assert_eq!(fun_t(&back, us).unwrap(), fun_t(&orig, f.use_).unwrap());
        assert_eq!(back.functions[nf].t, f.cb_t);
        for g in &back.functions[nf..] {
            check_types(&back, g, 0..g.ops.len());
            check_flow(g);
        }
        let mut again = read(&patched);
        assert!(plan_activities(&again, &t, &f).is_err());
        patch_party_activities(&mut again);
        assert!(write(&again) == patched);

        // after the consume pass (useList prologue): same plan, same edits
        let mut code = read(image);
        patch_party_inventory(&mut code);
        let m2 = consume_refs(&code, &t).expect("refs after consume");
        let f2 = inv_fns(&code, &t, &m2).expect("inv fns after consume");
        let acts2 = plan_activities(&code, &t, &f2).expect("plan after consume");
        assert_eq!(acts2.swaps, acts.swaps);
        patch_party_activities(&mut code);
        let _ = read(&write(&code));
    }
}
