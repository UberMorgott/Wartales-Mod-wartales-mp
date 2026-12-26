// Copyright (c) 2026 Morgott. Licensed under CC BY-NC 4.0.
//
// Small helpers for appending hand-written functions: an op list with symbolic
// jump labels, a register list, and a function appender. Used by the
// chest_buttons, party_inventory, force_leave and tip_overflow passes.

use super::*;
use std::collections::HashMap;

/// A value of this type already carries its runtime type (HL `is_dynamic`): it
/// goes to a Dyn register or argument as is. `ToDyn` on it would allocate a
/// box around the pointer itself, which Std.string / Sys.println then read as
/// garbage. `ToDyn` is only for plain values (Int, Float, Bool, Bytes, ...).
/// `testutil::check_types` enforces it on every pass's new ops.
#[cfg(test)]
pub(crate) fn self_describing(t: &Type) -> bool {
    matches!(
        t,
        Type::Dyn
            | Type::Fun(_)
            | Type::Obj(_)
            | Type::Struct(_)
            | Type::Array
            | Type::Virtual { .. }
            | Type::DynObj
            | Type::Null(_)
            | Type::Enum { .. }
    )
}

/// Function-local assembler with symbolic jump labels.
pub(crate) struct Asm {
    ops: Vec<Opcode>,
    fix: Vec<(usize, &'static str)>,
    labels: HashMap<&'static str, usize>,
}

impl Asm {
    pub(crate) fn new() -> Self {
        Asm {
            ops: vec![],
            fix: vec![],
            labels: HashMap::new(),
        }
    }

    pub(crate) fn op(&mut self, o: Opcode) {
        self.ops.push(o);
    }

    pub(crate) fn call(&mut self, dst: Reg, fun: RefFun, args: &[Reg]) {
        self.op(match *args {
            [] => Opcode::Call0 { dst, fun },
            [arg0] => Opcode::Call1 { dst, fun, arg0 },
            [arg0, arg1] => Opcode::Call2 {
                dst,
                fun,
                arg0,
                arg1,
            },
            [arg0, arg1, arg2] => Opcode::Call3 {
                dst,
                fun,
                arg0,
                arg1,
                arg2,
            },
            _ => Opcode::CallN {
                dst,
                fun,
                args: args.to_vec(),
            },
        });
    }

    /// A jump op (offset placeholder) to `label`.
    pub(crate) fn jmp(&mut self, o: Opcode, label: &'static str) {
        self.fix.push((self.ops.len(), label));
        self.ops.push(o);
    }

    /// Marks the next op as `label`; a backward jump target gets a `Label` op.
    pub(crate) fn label(&mut self, l: &'static str) {
        assert!(
            self.labels.insert(l, self.ops.len()).is_none(),
            "label {l} twice"
        );
    }

    /// A loop head: `Label` op that backward jumps may target.
    pub(crate) fn loop_head(&mut self, l: &'static str) {
        self.label(l);
        self.ops.push(Opcode::Label);
    }

    pub(crate) fn finish(mut self) -> Vec<Opcode> {
        for (i, l) in std::mem::take(&mut self.fix) {
            let t = *self.labels.get(l).unwrap_or_else(|| panic!("label {l}"));
            let off = t as i32 - i as i32 - 1;
            match &mut self.ops[i] {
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
                | Opcode::JEq { offset, .. }
                | Opcode::JNotEq { offset, .. }
                | Opcode::JAlways { offset }
                | Opcode::Trap { offset, .. } => *offset = off,
                o => panic!("not a jump: {o:?}"),
            }
            if off < 0 {
                assert!(
                    matches!(self.ops[t], Opcode::Label),
                    "backward jump to a non-Label"
                );
            }
        }
        self.ops
    }
}

/// Register list of a new function (arguments first).
pub(crate) struct Regs(pub(crate) Vec<RefType>);

impl Regs {
    pub(crate) fn r(&mut self, t: RefType) -> Reg {
        self.0.push(t);
        Reg((self.0.len() - 1) as u32)
    }
}

/// Index of `value` in the string pool, appended when missing.
pub(crate) fn string_ref(code: &mut Bytecode, value: &str) -> hlbc::types::RefString {
    if let Some(i) = code.strings.iter().position(|v| v.as_str() == value) {
        return hlbc::types::RefString(i);
    }
    code.strings.push(hlbc::Str::from(value));
    hlbc::types::RefString(code.strings.len() - 1)
}

/// Appends a function `args -> ret` and returns its findex.
pub(crate) fn push_fn(
    code: &mut Bytecode,
    args: Vec<RefType>,
    ret: RefType,
    regs: Vec<RefType>,
    ops: Vec<Opcode>,
    dbg_file: usize,
) -> Result<RefFun> {
    let findex = next_findex(code)?;
    code.types.push(Type::Fun(TypeFun { args, ret }));
    let fun_t = RefType(code.types.len() - 1);
    let n = ops.len();
    code.functions.push(Function {
        name: hlbc::types::RefString(0),
        t: fun_t,
        findex,
        regs,
        ops,
        lname: None,
        debug_info: Some(vec![(dbg_file, 1); n]),
        assigns: Some(vec![]),
        parent: None,
    });
    Ok(findex)
}

/// Snapshot of the append-only pools, to roll back a pass that failed half way.
pub(crate) struct Snap(usize, usize, usize, usize, usize, usize, usize);

impl Snap {
    pub(crate) fn take(code: &Bytecode) -> Self {
        Snap(
            code.types.len(),
            code.functions.len(),
            code.globals.len(),
            code.strings.len(),
            code.ints.len(),
            code.floats.len(),
            code.constants.as_ref().map_or(0, |c| c.len()),
        )
    }

    pub(crate) fn restore(&self, code: &mut Bytecode) {
        code.types.truncate(self.0);
        code.functions.truncate(self.1);
        code.globals.truncate(self.2);
        code.strings.truncate(self.3);
        code.ints.truncate(self.4);
        code.floats.truncate(self.5);
        if let Some(c) = code.constants.as_mut() {
            c.truncate(self.6);
        }
        let ng = self.2;
        code.globals_initializers.retain(|g, _| g.0 < ng);
    }
}

/// Test helpers shared by the passes built on this module.
#[cfg(test)]
pub(crate) mod testutil {
    use super::*;

    pub(crate) type Breaker = (&'static str, Box<dyn Fn(&mut Bytecode)>);

    pub(crate) const HLBOOT: &str = r"D:\Steam\steamapps\common\Wartales\hlboot.dat";

    /// The installed game's bytecode image; None (the test is skipped) when absent.
    pub(crate) fn game() -> Option<Vec<u8>> {
        let image = std::fs::read(HLBOOT).ok();
        if image.is_none() {
            eprintln!("skipped: {HLBOOT} not found");
        }
        image
    }

    pub(crate) fn read(image: &[u8]) -> Bytecode {
        Bytecode::deserialize(&mut Cursor::new(image)).expect("read")
    }

    pub(crate) fn write(code: &Bytecode) -> Vec<u8> {
        let mut out = Vec::new();
        code.serialize(&mut out).expect("write");
        out
    }

    pub(crate) fn same(a: &Function, b: &Function) -> bool {
        format!("{:?}", a.ops) == format!("{:?}", b.ops) && a.regs == b.regs
    }

    /// Each Trap is closed by an EndTrap on its register, nothing jumps out of
    /// the protected block, and nothing falls through into the handler.
    pub(crate) fn traps_ok(f: &Function) -> usize {
        let n = f.ops.len();
        let mut traps = 0;
        for (i, op) in f.ops.iter().enumerate() {
            let Opcode::Trap { exc, .. } = *op else {
                continue;
            };
            traps += 1;
            let [handler] = jump_targets(f, i)[..] else {
                unreachable!()
            };
            let end = (i + 1..n)
                .find(|&j| matches!(f.ops[j], Opcode::EndTrap { exc: e } if e == exc))
                .expect("EndTrap");
            assert!(handler > end);
            assert!(matches!(
                f.ops[handler - 1],
                Opcode::Ret { .. } | Opcode::Rethrow { .. } | Opcode::JAlways { .. }
            ));
            for j in i + 1..end {
                assert!(!matches!(
                    f.ops[j],
                    Opcode::Ret { .. } | Opcode::Trap { .. }
                ));
                for t in jump_targets(f, j) {
                    assert!(
                        t > i && t <= end,
                        "fn@{} op {j} leaves the trap",
                        f.findex.0
                    );
                }
            }
        }
        traps
    }

    /// `from` may be stored where `to` is expected (same type, Dyn target, subclass,
    /// or both dynamic-ish pointers the VM converts implicitly: Null<T>/virtual/DynObj -> Dyn).
    pub(crate) fn assignable(code: &Bytecode, from: RefType, to: RefType) -> bool {
        let tf = &code.types[from.0];
        let tt = &code.types[to.0];
        from == to
            || tf == tt
            || matches!(tt, Type::Dyn)
            || (tf.get_type_obj().is_some()
                && tt.get_type_obj().is_some()
                && is_sub(code, from, to))
    }

    fn field_type(code: &Bytecode, t: RefType, f: RefField) -> RefType {
        match &code.types[t.0] {
            Type::Virtual { fields } => fields[f.0].t,
            _ => code.types[t.0].get_type_obj().expect("object").fields[f.0].t,
        }
    }

    fn callee(code: &Bytecode, f: RefFun) -> TypeFun {
        let t = code
            .functions
            .iter()
            .find(|g| g.findex == f)
            .map(|g| g.t)
            .or_else(|| code.natives.iter().find(|n| n.findex == f).map(|n| n.t))
            .expect("callee");
        t.as_fun(code).expect("fun type").clone()
    }

    fn call_ok(code: &Bytecode, f: &Function, dst: Reg, fun: RefFun, args: &[Reg]) -> bool {
        let rt = |r: &Reg| f.regs[r.0 as usize];
        let t = callee(code, fun);
        t.args.len() == args.len()
            && args
                .iter()
                .zip(&t.args)
                .all(|(r, a)| assignable(code, rt(r), *a))
            && (assignable(code, t.ret, rt(&dst)) || matches!(code.types[rt(&dst).0], Type::Void))
    }

    /// Register types agree with every field, global, call, closure and arithmetic op in `range`.
    pub(crate) fn check_types(code: &Bytecode, f: &Function, range: std::ops::Range<usize>) {
        let rt = |r: &Reg| f.regs[r.0 as usize];
        let is = |r: &Reg, want: fn(&Type) -> bool| want(&code.types[rt(r).0]);
        for i in range {
            let op = &f.ops[i];
            let ok = match op {
                Opcode::Field { dst, obj, field } => {
                    let ft = field_type(code, rt(obj), *field);
                    assignable(code, ft, rt(dst))
                        // virtual fields are read with a dynamic cast to the register type
                        || (matches!(code.types[rt(obj).0], Type::Virtual { .. })
                            && matches!(code.types[ft.0], Type::Dyn))
                }
                Opcode::GetThis { dst, field } => {
                    assignable(code, field_type(code, f.regs[0], *field), rt(dst))
                }
                Opcode::SetField { obj, field, src } => {
                    assignable(code, rt(src), field_type(code, rt(obj), *field))
                }
                Opcode::GetGlobal { dst, global } => {
                    assignable(code, code.globals[global.0], rt(dst))
                }
                Opcode::SetGlobal { global, src } => {
                    assignable(code, rt(src), code.globals[global.0])
                }
                Opcode::Mov { dst, src } => assignable(code, rt(src), rt(dst)),
                Opcode::Float { dst, .. } => is(dst, |t| matches!(t, Type::F64)),
                Opcode::Bool { dst, .. } | Opcode::Not { dst, .. } => {
                    is(dst, |t| matches!(t, Type::Bool))
                }
                Opcode::Int { dst, .. } | Opcode::Incr { dst } => {
                    is(dst, |t| matches!(t, Type::I32))
                }
                // `String` loads the raw UTF-16 bytes, not a String object: the
                // JIT trusts the register type, so a String register gets a
                // pointer into the char data and the first use is an access
                // violation. String objects come from constant globals (str_global).
                Opcode::String { dst, .. } => is(dst, |t| matches!(t, Type::Bytes)),
                Opcode::Add { dst, a, b }
                | Opcode::Sub { dst, a, b }
                | Opcode::Mul { dst, a, b }
                | Opcode::SDiv { dst, a, b }
                | Opcode::And { dst, a, b } => {
                    rt(dst) == rt(a)
                        && rt(a) == rt(b)
                        && is(dst, |t| matches!(t, Type::I32 | Type::F64))
                }
                Opcode::JSLt { a, b, .. }
                | Opcode::JSGte { a, b, .. }
                | Opcode::JSGt { a, b, .. }
                | Opcode::JSLte { a, b, .. }
                | Opcode::JULt { a, b, .. } => rt(a) == rt(b),
                Opcode::JEq { a, b, .. } | Opcode::JNotEq { a, b, .. } => {
                    assignable(code, rt(a), rt(b)) || assignable(code, rt(b), rt(a))
                }
                Opcode::JTrue { cond, .. } | Opcode::JFalse { cond, .. } => {
                    is(cond, |t| matches!(t, Type::Bool))
                }
                Opcode::Ref { dst, src } => {
                    matches!(code.types[rt(dst).0], Type::Ref(t) if t == rt(src))
                }
                Opcode::Call0 { dst, fun } => call_ok(code, f, *dst, *fun, &[]),
                Opcode::Call1 { dst, fun, arg0 } => call_ok(code, f, *dst, *fun, &[*arg0]),
                Opcode::Call2 {
                    dst,
                    fun,
                    arg0,
                    arg1,
                } => call_ok(code, f, *dst, *fun, &[*arg0, *arg1]),
                Opcode::Call3 {
                    dst,
                    fun,
                    arg0,
                    arg1,
                    arg2,
                } => call_ok(code, f, *dst, *fun, &[*arg0, *arg1, *arg2]),
                Opcode::Call4 {
                    dst,
                    fun,
                    arg0,
                    arg1,
                    arg2,
                    arg3,
                } => call_ok(code, f, *dst, *fun, &[*arg0, *arg1, *arg2, *arg3]),
                Opcode::CallN { dst, fun, args } => call_ok(code, f, *dst, *fun, args),
                Opcode::InstanceClosure { dst, fun, obj } => {
                    let t = callee(code, *fun);
                    let Type::Fun(ct) = &code.types[rt(dst).0] else {
                        panic!(
                            "fn@{} op {i}: closure into a non-function register",
                            f.findex.0
                        )
                    };
                    !t.args.is_empty()
                        && assignable(code, rt(obj), t.args[0])
                        && t.args[1..] == ct.args[..]
                        && t.ret == ct.ret
                }
                Opcode::MakeEnum {
                    dst,
                    construct,
                    args,
                } => match &code.types[rt(dst).0] {
                    Type::Enum { constructs, .. } => {
                        let c = &constructs[construct.0];
                        c.params.len() == args.len()
                            && args
                                .iter()
                                .zip(&c.params)
                                .all(|(r, p)| assignable(code, rt(r), *p))
                    }
                    _ => false,
                },
                Opcode::DynSet { obj, .. } => is(obj, |t| matches!(t, Type::DynObj | Type::Dyn)),
                // Boxing a String/object prints garbage (see self_describing).
                Opcode::ToDyn { src, .. } => !super::self_describing(&code.types[rt(src).0]),
                Opcode::Ret { ret } => {
                    let fr = f.t.as_fun(code).expect("fun").ret;
                    assignable(code, rt(ret), fr) || matches!(code.types[fr.0], Type::Void)
                }
                _ => true,
            };
            assert!(
                ok,
                "fn@{} op {i} {op:?}: register types do not match",
                f.findex.0
            );
        }
    }

    /// Ops that may run right after `pc`. Switch.end marks the end of the
    /// expression, not a dispatch edge.
    fn next_ops(f: &Function, pc: usize) -> Vec<usize> {
        let op = &f.ops[pc];
        let mut edges = jump_targets(f, pc);
        if matches!(op, Opcode::Switch { .. }) {
            edges.pop();
        }
        if !matches!(
            op,
            Opcode::JAlways { .. }
                | Opcode::Ret { .. }
                | Opcode::Throw { .. }
                | Opcode::Rethrow { .. }
        ) && pc + 1 < f.ops.len()
        {
            edges.push(pc + 1);
        }
        edges
    }

    /// Ops that can run from `from` on; `next` gives the edges to follow.
    fn reach(f: &Function, from: usize, next: impl Fn(usize) -> Vec<usize>) -> Vec<bool> {
        let mut seen = vec![false; f.ops.len()];
        let mut work = vec![from];
        while let Some(pc) = work.pop() {
            if !std::mem::replace(&mut seen[pc], true) {
                work.extend(next(pc));
            }
        }
        seen
    }

    pub(crate) fn unreachable_ops(f: &Function) -> Vec<usize> {
        let seen = reach(f, 0, |pc| next_ops(f, pc));
        (0..seen.len()).filter(|&i| !seen[i]).collect()
    }

    /// Loop pairs `[outer head, inner head, outer last, inner last]` whose op
    /// ranges overlap without nesting. HashLink v7's SSA JIT ends a loop at the
    /// last back edge to its head and frees the registers live across it there,
    /// so an inner loop that jumps straight back to the outer head from above
    /// its own last back edge runs its tail with clobbered registers. Leave the
    /// inner loop to a label after that edge and jump to the outer head there.
    pub(crate) fn overlapping_loops(f: &Function) -> Vec<[usize; 4]> {
        let mut last = std::collections::BTreeMap::new();
        for i in 0..f.ops.len() {
            for t in jump_targets(f, i).into_iter().filter(|&t| t <= i) {
                last.insert(t, i);
            }
        }
        let mut bad = vec![];
        for (&h1, &l1) in &last {
            for (&h2, &l2) in last.range(h1 + 1..) {
                if h2 <= l1 && l1 < l2 {
                    bad.push([h1, h2, l1, l2]);
                }
            }
        }
        bad
    }

    /// `(trap op, register)` for every register that is written inside a Trap,
    /// may be read from its handler on, and is not written on every path to the
    /// Trap. The SSA JIT does not save such a register: the handler reads
    /// garbage. Void registers hold nothing: the compiler returns unset ones.
    pub(crate) fn uninit_catch_regs(code: &Bytecode, f: &Function) -> Vec<(usize, u32)> {
        let n = f.ops.len();
        let is_trap = |op: &Opcode| matches!(op, Opcode::Trap { .. });
        if !f.ops.iter().any(is_trap) {
            return vec![];
        }
        let nargs = f.t.as_fun(code).expect("fun").args.len();
        // Every opcode names the register it writes `dst`, but Setref writes through it.
        let writes: Vec<Option<u32>> = f
            .ops
            .iter()
            .map(|op| match op {
                Opcode::Setref { .. } => None,
                _ => crate::coop_spectate::dst_of(op).map(|r| r.0),
            })
            .collect();
        let reads: Vec<Vec<u32>> = f
            .ops
            .iter()
            .zip(&writes)
            .map(|(op, w)| {
                // Trap writes its register; the compiler's EndTrap carries a flag, not a register.
                if matches!(op, Opcode::Trap { .. } | Opcode::EndTrap { .. }) {
                    return vec![];
                }
                let d = format!("{op:?}");
                let mut regs: Vec<u32> = d
                    .split("Reg(")
                    .skip(1)
                    .map(|p| p[..p.find(')').unwrap()].parse().unwrap())
                    .collect();
                if w.is_some() && !matches!(op, Opcode::Incr { .. } | Opcode::Decr { .. }) {
                    regs.remove(0); // dst comes first
                }
                regs
            })
            .collect();
        // The edges of `pc` on which `r` is still unwritten.
        let unwritten = |pc: usize, r: u32| {
            if writes[pc] == Some(r) {
                return vec![];
            }
            let mut e = next_ops(f, pc);
            if matches!(f.ops[pc], Opcode::Trap { exc, .. } if exc.0 == r) {
                e.retain(|&t| t == pc + 1);
            }
            e
        };
        let mut bad = vec![];
        for trap in (0..n).filter(|&i| is_trap(&f.ops[i])) {
            let Opcode::Trap { exc, .. } = f.ops[trap] else {
                unreachable!()
            };
            let handler = jump_targets(f, trap)[0];
            // Registers written in the protected block, up to the matching EndTrap.
            let mut inside = std::collections::BTreeSet::new();
            let mut seen = std::collections::HashSet::new();
            let mut work = vec![(trap + 1, 0usize)];
            while let Some((pc, depth)) = work.pop() {
                if !seen.insert((pc, depth)) {
                    continue;
                }
                inside.extend(writes[pc]);
                match f.ops[pc] {
                    Opcode::EndTrap { .. } if depth == 0 => {}
                    Opcode::EndTrap { .. } => work.push((pc + 1, depth - 1)),
                    Opcode::Trap { .. } => {
                        work.push((pc + 1, depth + 1));
                        work.push((jump_targets(f, pc)[0], depth));
                    }
                    _ => work.extend(next_ops(f, pc).into_iter().map(|t| (t, depth))),
                }
            }
            for r in inside {
                let void = matches!(code.types[f.regs[r as usize].0], Type::Void);
                if (r as usize) < nargs || r == exc.0 || void {
                    continue;
                }
                let live = reach(f, handler, |pc| unwritten(pc, r));
                if (0..n).any(|pc| live[pc] && reads[pc].contains(&r))
                    && reach(f, 0, |pc| unwritten(pc, r))[trap]
                {
                    bad.push((trap, r));
                }
            }
        }
        bad
    }
    /// Jumps stay in range, backward jumps land on a Label, the function ends in Ret.
    pub(crate) fn check_flow(f: &Function) {
        let n = f.ops.len();
        for i in 0..n {
            for t in jump_targets(f, i) {
                assert!(t < n, "fn@{} op {i} jumps out of range", f.findex.0);
                if t <= i {
                    assert!(
                        matches!(f.ops[t], Opcode::Label),
                        "fn@{} op {i}",
                        f.findex.0
                    );
                }
            }
        }
        assert!(matches!(f.ops[n - 1], Opcode::Ret { .. }));
        assert_eq!(f.debug_info.as_ref().map(|d| d.len()), Some(n));
    }

    /// `b` is `a` with `n` ops inserted at `at`: every original op and jump target kept.
    pub(crate) fn shifted(a: &Function, b: &Function, at: usize, n: usize) {
        assert_eq!(b.ops.len(), a.ops.len() + n);
        let map = |t: usize| if t < at { t } else { t + n };
        for i in 0..a.ops.len() {
            let tb: Vec<usize> = jump_targets(a, i).into_iter().map(map).collect();
            assert_eq!(jump_targets(b, map(i)), tb, "fn@{} op {i}", a.findex.0);
            if tb.is_empty() {
                assert_eq!(format!("{:?}", b.ops[map(i)]), format!("{:?}", a.ops[i]));
            }
        }
        assert_eq!(b.regs[..a.regs.len()], a.regs[..]);
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;

    fn func(ops: Vec<Opcode>) -> Function {
        Function {
            name: hlbc::types::RefString(0),
            t: RefType(0),
            findex: RefFun(0),
            regs: vec![RefType(1); 4],
            ops,
            lname: None,
            debug_info: None,
            assigns: None,
            parent: None,
        }
    }

    fn br(a: &mut Asm, l: &'static str) {
        a.jmp(
            Opcode::JTrue {
                cond: Reg(0),
                offset: 0,
            },
            l,
        );
    }

    fn go(a: &mut Asm, l: &'static str) {
        a.jmp(Opcode::JAlways { offset: 0 }, l);
    }

    fn ret(mut a: Asm) -> Function {
        a.op(Opcode::Ret { ret: Reg(0) });
        func(a.finish())
    }

    /// `for { [if continue;] for { .. } }`; the inner loop exits to `exit`.
    fn nested(exit: &'static str, early_continue: bool) -> Function {
        let mut a = Asm::new();
        a.loop_head("outer");
        br(&mut a, "end");
        if early_continue {
            br(&mut a, "outer");
        }
        a.loop_head("inner");
        br(&mut a, exit);
        br(&mut a, "inner");
        go(&mut a, "inner");
        a.label("next");
        go(&mut a, "outer");
        a.label("end");
        ret(a)
    }

    #[test]
    fn overlapping_loops_are_rejected() {
        // The pingCell shape: the inner exit is the outer loop's last back edge.
        let mut a = Asm::new();
        a.loop_head("outer");
        br(&mut a, "end");
        a.loop_head("inner");
        br(&mut a, "outer");
        go(&mut a, "inner");
        a.label("end");
        assert_eq!(overlapping_loops(&ret(a)), [[0, 2, 3, 4]]);

        assert!(overlapping_loops(&nested("next", false)).is_empty());
        assert!(overlapping_loops(&nested("next", true)).is_empty());
        // `continue outer` from inside the inner loop, with a later outer back edge.
        assert!(overlapping_loops(&nested("outer", false)).is_empty());

        let mut a = Asm::new();
        for (head, end) in [("a", "a_end"), ("b", "b_end")] {
            a.loop_head(head);
            br(&mut a, end);
            go(&mut a, head);
            a.label(end);
        }
        assert!(overlapping_loops(&ret(a)).is_empty());
    }

    #[test]
    fn catch_reads_only_registers_written_before_the_trap() {
        // `[r1 = null;] try { r1 = null } catch (r2) { [r1 = null;] use(r1) }`
        let f = |before: Option<bool>, in_catch: bool| {
            let mut a = Asm::new();
            if before == Some(false) {
                br(&mut a, "try"); // the write before the Trap does not dominate it
            }
            if before.is_some() {
                a.op(Opcode::Null { dst: Reg(1) });
            }
            a.label("try");
            let exc = Reg(2);
            a.jmp(Opcode::Trap { exc, offset: 0 }, "catch");
            a.op(Opcode::Null { dst: Reg(1) });
            a.op(Opcode::EndTrap { exc });
            go(&mut a, "end");
            a.label("catch");
            if in_catch {
                a.op(Opcode::Null { dst: Reg(1) });
            }
            a.op(Opcode::Throw { exc: Reg(1) });
            a.label("end");
            ret(a)
        };
        let bad = |f: &Function, nargs: usize, r: Type| {
            let fun = Type::Fun(TypeFun {
                args: vec![RefType(1); nargs],
                ret: RefType(1),
            });
            let mut code = Bytecode::default();
            code.types = vec![fun, r];
            uninit_catch_regs(&code, f)
        };
        assert_eq!(bad(&f(None, false), 1, Type::Dyn), [(0, 1)]);
        assert_eq!(bad(&f(Some(false), false), 1, Type::Dyn), [(2, 1)]);
        assert!(bad(&f(Some(true), false), 1, Type::Dyn).is_empty());
        assert!(bad(&f(None, true), 1, Type::Dyn).is_empty());
        assert!(bad(&f(None, false), 2, Type::Dyn).is_empty()); // r1 is an argument
        assert!(bad(&f(None, false), 1, Type::Void).is_empty());
    }

    /// Every function of both images, as the game ships them and fully patched
    /// (run with and without `--features harness`), is safe for the SSA JIT.
    #[test]
    fn no_jit_unsafe_shapes_in_either_image() {
        let mut bad = vec![];
        for name in ["hlboot.dat", "sdlboot.dat"] {
            let Ok(image) = std::fs::read(std::path::Path::new(HLBOOT).with_file_name(name)) else {
                eprintln!("skipped: {name} not found");
                continue;
            };
            let patched = patch_image(&image).expect("patch");
            for (kind, code) in [("vanilla", read(&image)), ("patched", read(&patched))] {
                for f in &code.functions {
                    let at = format!("{kind} {name} {}@{}", s(&code, f.name), f.findex.0);
                    for l in overlapping_loops(f) {
                        bad.push(format!("{at}: overlapping loops {l:?}"));
                    }
                    for (trap, r) in uninit_catch_regs(&code, f) {
                        bad.push(format!("{at}: catch of trap {trap} reads unset r{r}"));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{} found:\n{}", bad.len(), bad.join("\n"));
    }
}
