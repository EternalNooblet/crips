//! Lightweight interval analysis used to elide provably-unnecessary overflow
//! checks while keeping full checked semantics for unproven arithmetic.

use crate::ast::*;
use crate::check::{AsmOperandKind, ProgramInfo};
use crate::ty::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Iv {
    lo: i128,
    hi: i128,
}

#[derive(Clone, Debug)]
struct Binding {
    iv: Iv,
    ty: Ty,
}

pub fn analyze_body(prog: &ProgramInfo, body: &[Expr], params: &[(String, Ty)]) -> HashSet<u32> {
    let mut a = Analyzer {
        prog,
        safe: HashSet::new(),
        scopes: vec![HashMap::new()],
        record: true,
        const_cache: HashMap::new(),
        const_stack: HashSet::new(),
    };
    for (name, ty) in params {
        let ty = prog.resolve_ty(ty);
        let iv = type_iv(&ty).unwrap_or(Iv { lo: i128::MIN / 4, hi: i128::MAX / 4 });
        a.scopes[0].insert(name.clone(), Binding { iv, ty });
    }
    let _ = a.analyze_seq(body);
    a.safe
}

struct Analyzer<'a> {
    prog: &'a ProgramInfo,
    safe: HashSet<u32>,
    scopes: Vec<HashMap<String, Binding>>,
    record: bool,
    const_cache: HashMap<String, Iv>,
    const_stack: HashSet<String>,
}

fn range_place_root(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Var(name) => Some(name.clone()),
        ExprKind::Get { object, .. } => range_place_root(object),
        _ => None,
    }
}

fn type_iv(ty: &Ty) -> Option<Iv> {
    match ty {
        Ty::Int(w) => {
            let bits = w.bits() as i128;
            if w.signed() {
                let min = -(1i128 << (bits - 1));
                let max = (1i128 << (bits - 1)) - 1;
                Some(Iv { lo: min, hi: max })
            } else {
                Some(Iv { lo: 0, hi: (1i128 << bits) - 1 })
            }
        }
        _ => None,
    }
}

fn clamp(iv: Iv, ty: &Ty) -> Iv {
    match type_iv(ty) {
        Some(b) => Iv { lo: iv.lo.max(b.lo), hi: iv.hi.min(b.hi) },
        None => iv,
    }
}

fn join(a: Iv, b: Iv) -> Iv {
    Iv { lo: a.lo.min(b.lo), hi: a.hi.max(b.hi) }
}

fn fits(iv: Iv, ty: &Ty) -> bool {
    match type_iv(ty) {
        Some(b) => iv.lo >= b.lo && iv.hi <= b.hi,
        None => false,
    }
}

impl<'a> Analyzer<'a> {
    fn lookup(&self, name: &str) -> Option<Binding> {
        for s in self.scopes.iter().rev() {
            if let Some(b) = s.get(name) {
                return Some(b.clone());
            }
        }
        None
    }

    fn set_var(&mut self, name: &str, iv: Iv) {
        for s in self.scopes.iter_mut().rev() {
            if let Some(b) = s.get_mut(name) {
                b.iv = clamp(iv, &b.ty.clone());
                return;
            }
        }
    }

    fn declare(&mut self, name: &str, iv: Iv, ty: Ty) {
        if let Some(s) = self.scopes.last_mut() {
            s.insert(name.to_string(), Binding { iv: clamp(iv, &ty), ty });
        }
    }

    fn ty_of(&self, e: &Expr) -> Ty {
        self.prog.expr_type(e.id)
    }

    fn analyze_seq(&mut self, body: &[Expr]) -> Option<Iv> {
        let mut last = None;
        for e in body {
            last = self.analyze_expr(e);
        }
        last
    }

    fn int_iv_of(&mut self, e: &Expr) -> Option<Iv> {
        self.analyze_expr(e)
    }

    fn analyze_expr(&mut self, e: &Expr) -> Option<Iv> {
        match &e.kind {
            ExprKind::Int(v, _) => {
                let ty = self.ty_of(e);
                let iv = Iv { lo: *v, hi: *v };
                if type_iv(&ty).is_some() {
                    Some(clamp(iv, &ty))
                } else {
                    Some(iv)
                }
            }
            ExprKind::Bool(_) | ExprKind::Float(_, _) | ExprKind::Text(_) | ExprKind::Char(_) | ExprKind::Bytes(_) | ExprKind::Unit => None,
            ExprKind::Var(name) => {
                if let Some(b) = self.lookup(name) {
                    return Some(b.iv);
                }
                if let Some(res) = self.prog.resolved.get(&e.id) {
                    match res {
                        Resolve::Const { canon } | Resolve::Static { canon } => {
                            if let Some(iv) = self.const_iv(canon) {
                                let ty = self.ty_of(e);
                                return Some(match type_iv(&ty) {
                                    Some(tb) => Iv { lo: iv.lo.max(tb.lo), hi: iv.hi.min(tb.hi) },
                                    None => iv,
                                });
                            }
                        }
                        _ => {}
                    }
                }
                type_iv(&self.ty_of(e))
            }
            ExprKind::Let { name, value, .. } => {
                let iv = self.analyze_expr(value);
                let ty = self.ty_of(value);
                let iv = iv.unwrap_or_else(|| type_iv(&ty).unwrap_or(Iv { lo: i128::MIN / 4, hi: i128::MAX / 4 }));
                self.declare(name, iv, ty);
                None
            }
            ExprKind::Put { object, field, value } => {
                let iv = self.analyze_expr(value);
                if field.is_none() {
                    if let Some(iv) = iv {
                        self.set_var(object, iv);
                    } else if let Some(b) = self.lookup(object) {
                        let full = type_iv(&b.ty).unwrap_or(Iv { lo: i128::MIN / 4, hi: i128::MAX / 4 });
                        self.set_var(object, full);
                    }
                }
                None
            }
            ExprKind::Get { object, field } => {
                let _ = self.analyze_expr(object);
                let ty = self.ty_of(e);
                if let Some(tb) = type_iv(&ty) {
                    // Known fields of Problem etc are not integers; fall back to full type range.
                    let _ = field;
                    return Some(tb);
                }
                None
            }
            ExprKind::Call(callee, args) => self.analyze_call(e, callee, args),
            ExprKind::If { cond, then_branch, else_branch } => {
                let _ = self.analyze_expr(cond);
                let base = self.scopes.clone();
                self.apply_facts(cond, true);
                let t = self.analyze_expr(then_branch);
                let then_scopes = self.scopes.clone();
                self.scopes = base.clone();
                self.apply_facts(cond, false);
                let f = self.analyze_expr(else_branch);
                let else_scopes = self.scopes.clone();
                self.merge_scopes(&base, &then_scopes, &else_scopes);
                match (t, f) {
                    (Some(a), Some(b)) => Some(join(a, b)),
                    _ => {
                        let ty = self.ty_of(e);
                        type_iv(&ty)
                    }
                }
            }
            ExprKind::Do(body) => {
                self.scopes.push(HashMap::new());
                let r = self.analyze_seq(body);
                self.scopes.pop();
                r
            }
            ExprKind::Unsafe(body) => {
                self.scopes.push(HashMap::new());
                let r = self.analyze_seq(body);
                self.scopes.pop();
                r
            }
            ExprKind::While { cond, body } => {
                self.analyze_while(e, cond, body);
                None
            }
            ExprKind::Loop { body } => {
                self.scopes.push(HashMap::new());
                let _ = self.analyze_seq(body);
                self.scopes.pop();
                None
            }
            ExprKind::For { pattern, iter, body } => {
                let _ = self.analyze_expr(iter);
                let elem_ty = match self.prog.resolve_ty(&self.prog.expr_type(iter.id)) {
                    Ty::Range(t) => *t,
                    Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Array" => a.first().cloned().unwrap_or(Ty::Error),
                    _ => Ty::Error,
                };
                self.scopes.push(HashMap::new());
                let mut names = Vec::new();
                pattern.bound_names(&mut names);
                for n in names {
                    let iv = type_iv(&elem_ty).unwrap_or(Iv { lo: i128::MIN / 4, hi: i128::MAX / 4 });
                    self.declare(&n, iv, elem_ty.clone());
                }
                let _ = self.analyze_seq(body);
                self.scopes.pop();
                None
            }
            ExprKind::Match { scrutinee, arms } => {
                let _ = self.analyze_expr(scrutinee);
                let base = self.scopes.clone();
                let mut result: Option<Iv> = None;
                let mut merged: Option<Vec<HashMap<String, Binding>>> = None;
                for arm in arms {
                    self.scopes = base.clone();
                    self.scopes.push(HashMap::new());
                    // bind pattern names to scrutinee type bounds
                    let sty = self.prog.resolve_ty(&self.prog.expr_type(scrutinee.id));
                    let mut names = Vec::new();
                    arm.pattern.bound_names(&mut names);
                    for n in names {
                        let iv = type_iv(sty.deref()).unwrap_or(Iv { lo: i128::MIN / 4, hi: i128::MAX / 4 });
                        self.declare(&n, iv, sty.deref().clone());
                    }
                    if let Some(g) = &arm.guard {
                        let _ = self.analyze_expr(g);
                    }
                    let r = self.analyze_seq(&arm.body);
                    result = Some(match (result, r) {
                        (None, x) => x.unwrap_or(Iv { lo: 0, hi: 0 }),
                        (Some(a), Some(b)) => join(a, b),
                        (Some(a), None) => a,
                    });
                    self.scopes.pop();
                    if let Some(m) = &mut merged {
                        for (i, sc) in self.scopes.iter().enumerate() {
                            if let Some(ms) = m.get_mut(i) {
                                for (k, v) in sc {
                                    if let Some(old) = ms.get_mut(k) {
                                        old.iv = join(old.iv, v.iv);
                                    }
                                }
                            }
                        }
                    } else {
                        merged = Some(self.scopes.clone());
                    }
                }
                if let Some(m) = merged {
                    self.scopes = m;
                } else {
                    self.scopes = base;
                }
                result
            }
            ExprKind::Break(v) | ExprKind::Return(v) => {
                if let Some(v) = v {
                    let _ = self.analyze_expr(v);
                }
                None
            }
            _ => None,
        }
    }

    fn merge_scopes(
        &mut self,
        base: &[HashMap<String, Binding>],
        then_s: &[HashMap<String, Binding>],
        else_s: &[HashMap<String, Binding>],
    ) {
        let mut out = base.to_vec();
        for lvl in 0..base.len() {
            for (k, b) in &base[lvl] {
                let t = then_s.get(lvl).and_then(|s| s.get(k)).map(|b| b.iv).unwrap_or(b.iv);
                let e = else_s.get(lvl).and_then(|s| s.get(k)).map(|b| b.iv).unwrap_or(b.iv);
                if let Some(slot) = out.get_mut(lvl).and_then(|s| s.get_mut(k)) {
                    slot.iv = join(t, e);
                }
            }
        }
        self.scopes = out;
    }

    fn apply_facts(&mut self, cond: &Expr, truth: bool) {
        // Handle (not e), (and a b), and simple comparisons between a variable and an interval.
        match &cond.kind {
            ExprKind::Call(callee, args) => {
                let name = match &callee.kind {
                    ExprKind::Var(n) => {
                        match self.prog.resolved.get(&callee.id).or_else(|| self.prog.resolved.get(&cond.id)) {
                            Some(Resolve::Builtin(b)) => b.clone(),
                            _ => n.clone(),
                        }
                    }
                    _ => String::new(),
                };
                if name == "not" && args.len() == 1 {
                    self.apply_facts(&args[0], !truth);
                    return;
                }
                if name == "and" && truth && args.len() == 2 {
                    self.apply_facts(&args[0], true);
                    self.apply_facts(&args[1], true);
                    return;
                }
                if args.len() != 2 {
                    return;
                }
                let op = name.as_str();
                if !matches!(op, "<" | "<=" | ">" | ">=" | "==") {
                    return;
                }
                // Try variable on left, interval on right.
                let mut facts: Vec<(String, Iv)> = Vec::new();
                if let ExprKind::Var(v) = &args[0].kind {
                    if let Some(b) = self.lookup(v) {
                        if let Some(r) = self.interval_in(&args[1]) {
                            if let Some(new_iv) = refine_iv(b.iv, op, r, truth) {
                                facts.push((v.clone(), new_iv));
                            }
                        }
                    }
                }
                if facts.is_empty() {
                    if let ExprKind::Var(v) = &args[1].kind {
                        if let Some(b) = self.lookup(v) {
                            if let Some(l) = self.interval_in(&args[0]) {
                                let rev = match op {
                                    "<" => ">",
                                    "<=" => ">=",
                                    ">" => "<",
                                    ">=" => "<=",
                                    x => x,
                                };
                                if let Some(new_iv) = refine_iv(b.iv, rev, l, truth) {
                                    facts.push((v.clone(), new_iv));
                                }
                            }
                        }
                    }
                }
                for (v, iv) in facts {
                    let cur = self.lookup(&v).map(|b| b.iv);
                    if let Some(cur) = cur {
                        if truth {
                            let inter = Iv { lo: cur.lo.max(iv.lo), hi: cur.hi.min(iv.hi) };
                            if inter.lo <= inter.hi {
                                self.set_var(&v, inter);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn interval_in(&mut self, e: &Expr) -> Option<Iv> {
        let saved = self.record;
        self.record = false;
        let r = self.analyze_expr(e);
        self.record = saved;
        r
    }

    fn analyze_while(&mut self, e: &Expr, cond: &Expr, body: &[Expr]) {
        let _ = e;
        // Analyze condition without recording safe ops (its values change across iterations).
        let saved_record = self.record;
        self.record = false;
        let _ = self.analyze_expr(cond);
        self.record = saved_record;

        let entry_scopes = self.scopes.clone();
        // Estimate max iterations from guard on a simple incrementing counter.
        let n = self.estimate_iterations(cond, body, &entry_scopes);

        // Collect monotone updates `put! v (+ v E)` / `(- v E)` in the body (outside nested loops).
        let mut deltas: Vec<(String, Iv)> = Vec::new();
        let mut ref_scopes = entry_scopes.clone();
        let saved = self.scopes.clone();
        self.scopes = ref_scopes.clone();
        self.apply_facts(cond, true);
        ref_scopes = self.scopes.clone();
        self.scopes = saved;

        let mut updates = Vec::new();
        collect_monotone_updates(body, &mut updates);
        let saved_record = self.record;
        self.record = false;
        let saved_scopes = self.scopes.clone();
        self.scopes = ref_scopes;
        for (v, delta_expr, neg) in &updates {
            let iv = self.analyze_expr(delta_expr);
            if let Some(iv) = iv {
                let d = if *neg { Iv { lo: -iv.hi, hi: -iv.lo } } else { iv };
                if let Some(existing) = deltas.iter_mut().find(|(n, _)| n == v) {
                    existing.1 = join(existing.1, d);
                } else {
                    deltas.push((v.clone(), d));
                }
            }
        }
        self.scopes = saved_scopes;
        self.record = saved_record;

        // Build widened loop-head environment for accumulators with a known iteration bound.
        let mut head_scopes = entry_scopes.clone();
        if let Some(n) = n {
            for (v, d) in &deltas {
                // find binding in head_scopes
                for sc in head_scopes.iter_mut().rev() {
                    if let Some(b) = sc.get_mut(v) {
                        let old = b.iv;
                        let lo_delta = d.lo.min(0);
                        let hi_delta = d.hi.max(0);
                        if let (Some(lo), Some(hi)) = (lo_delta.checked_mul(n), hi_delta.checked_mul(n)) {
                            if let (Some(nlo), Some(nhi)) = (old.lo.checked_add(lo), old.hi.checked_add(hi)) {
                                let widened = Iv { lo: nlo, hi: nhi };
                                if fits(widened, &b.ty) {
                                    b.iv = widened;
                                } else {
                                    b.iv = type_iv(&b.ty).unwrap_or(Iv { lo: i128::MIN / 4, hi: i128::MAX / 4 });
                                }
                            }
                        }
                        break;
                    }
                }
            }
        }

        // Second pass: analyze body with widened head + guard facts, recording safe ops.
        let saved_scopes = self.scopes.clone();
        self.scopes = head_scopes;
        self.apply_facts(cond, true);
        let head_with_guard = self.scopes.clone();
        // mark safe ops in condition using head_with_guard (values of condition lie in head ranges)
        let saved_record = self.record;
        self.record = true;
        let _ = self.analyze_expr(cond);
        self.record = saved_record;
        // analyze body
        self.scopes = head_with_guard.clone();
        self.scopes.push(HashMap::new());
        let saved_record = self.record;
        self.record = true;
        let _ = self.analyze_seq(body);
        self.record = saved_record;
        self.scopes.pop();
        let body_scopes = self.scopes.clone();
        // After loop, conservatively widen any variable modified in the body to full type bounds.
        self.scopes = saved_scopes;
        let mut modified = HashSet::new();
        collect_put_vars(body, &mut modified);
        for (lvl, sc) in self.scopes.iter_mut().enumerate() {
            for (k, b) in sc.iter_mut() {
                if modified.contains(k) {
                    let t = type_iv(&b.ty);
                    if let Some(t) = t {
                        let _ = lvl;
                        b.iv = t;
                    }
                }
            }
        }
        let _ = body_scopes;
    }

    fn estimate_iterations(&mut self, cond: &Expr, body: &[Expr], _scopes: &[HashMap<String, Binding>]) -> Option<i128> {
        // cond is (op var K) where var is incremented by exactly 1 in the body.
        let (op, var, kexpr) = match &cond.kind {
            ExprKind::Call(callee, args) if args.len() == 2 => {
                let name = match &callee.kind {
                    ExprKind::Var(n) => n.clone(),
                    _ => return None,
                };
                let (op, var, k) = if let ExprKind::Var(v) = &args[0].kind {
                    (name.clone(), v.clone(), &args[1])
                } else if let ExprKind::Var(v) = &args[1].kind {
                    let rev = match name.as_str() {
                        "<" => ">",
                        "<=" => ">=",
                        ">" => "<",
                        ">=" => "<=",
                        _ => return None,
                    };
                    (rev.to_string(), v.clone(), &args[0])
                } else {
                    return None;
                };
                if !matches!(op.as_str(), "<" | "<=") {
                    return None;
                }
                (op, var, k)
            }
            _ => return None,
        };
        let b = self.lookup(&var)?;
        let k = self.interval_in(kexpr)?;
        if k.lo != k.hi {
            return None;
        }
        let k = k.hi;
        // check var is incremented by 1 (possibly conditionally) and not reassigned otherwise
        let mut has_incr = false;
        for u in collect_all_put_vars(body) {
            if u == var {
                has_incr = true;
            }
        }
        if !has_incr {
            return None;
        }
        // Verify the update is exactly (+ var 1)
        let mut ok = false;
        collect_increments(body, &var, &mut ok);
        if !ok {
            return None;
        }
        let n = if op == "<" { k - b.iv.lo } else { k - b.iv.lo + 1 };
        if n < 0 {
            Some(0)
        } else {
            Some(n.min(1_000_000_000_000))
        }
    }

    fn const_iv(&mut self, canon: &str) -> Option<Iv> {
        if let Some(iv) = self.const_cache.get(canon) {
            return Some(*iv);
        }
        if !self.const_stack.insert(canon.to_string()) {
            return None;
        }
        let ci = self.prog.consts.get(canon).or_else(|| self.prog.statics.get(canon)).cloned();
        let r = match ci {
            Some(ci) => {
                let saved_scopes = std::mem::take(&mut self.scopes);
                let saved_record = self.record;
                self.scopes = vec![HashMap::new()];
                self.record = false;
                let iv = self.analyze_expr(&ci.value);
                self.record = saved_record;
                self.scopes = saved_scopes;
                iv.map(|iv| match type_iv(&self.prog.resolve_ty(&ci.ty)) {
                    Some(tb) => Iv { lo: iv.lo.max(tb.lo), hi: iv.hi.min(tb.hi) },
                    None => iv,
                })
            }
            None => None,
        };
        self.const_stack.remove(canon);
        if let Some(iv) = r {
            self.const_cache.insert(canon.to_string(), iv);
        }
        r
    }

    fn analyze_call(&mut self, e: &Expr, callee: &Expr, args: &[Expr]) -> Option<Iv> {
        let is_asm = matches!(self.prog.resolved.get(&callee.id), Some(Resolve::Builtin(n)) if n == "asm")
            || matches!(self.prog.resolved.get(&e.id), Some(Resolve::Builtin(n)) if n == "asm");
        if is_asm {
            if let Some(info) = self.prog.asm_calls.get(&e.id) {
                for op in &info.operands {
                    match op.kind {
                        AsmOperandKind::In => {
                            let _ = self.analyze_expr(&op.expr);
                        }
                        AsmOperandKind::Out | AsmOperandKind::InOut => {
                            if let Some(name) = range_place_root(&op.expr) {
                                if let Some(b) = self.lookup(&name) {
                                    let full = type_iv(&b.ty)
                                        .unwrap_or(Iv { lo: i128::MIN / 4, hi: i128::MAX / 4 });
                                    self.set_var(&name, full);
                                }
                            }
                        }
                    }
                }
            }
            return None;
        }
        // Evaluate arguments first.
        let arg_ivs: Vec<Option<Iv>> = args.iter().map(|a| self.analyze_expr(a)).collect();
        let name = match &callee.kind {
            ExprKind::Var(n) => match self.prog.resolved.get(&callee.id).or_else(|| self.prog.resolved.get(&e.id)) {
                Some(Resolve::Builtin(b)) => b.clone(),
                Some(Resolve::Cane { .. }) | Some(Resolve::ContractMethod { .. }) => {
                    let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
                    return type_iv(&ty);
                }
                _ => {
                    if is_builtin_name_range(n) {
                        n.clone()
                    } else {
                        let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
                        return type_iv(&ty);
                    }
                }
            },
            _ => {
                let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
                return type_iv(&ty);
            }
        };
        let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
        match name.as_str() {
            "+" | "-" | "*" => {
                if args.len() == 1 {
                    let iv = arg_ivs[0]?;
                    let res = if name == "-" { Iv { lo: -iv.hi, hi: -iv.lo } } else { iv };
                    if self.record && fits(res, &ty) && type_iv(&ty).is_some() {
                        self.safe.insert(e.id);
                    }
                    return Some(match type_iv(&ty) {
                        Some(_) => clamp(res, &ty),
                        None => res,
                    });
                }
                let a = arg_ivs.get(0).cloned().flatten()?;
                let b = arg_ivs.get(1).cloned().flatten()?;
                let res = match name.as_str() {
                    "+" => Iv { lo: a.lo.checked_add(b.lo)?, hi: a.hi.checked_add(b.hi)? },
                    "-" => Iv { lo: a.lo.checked_sub(b.hi)?, hi: a.hi.checked_sub(b.lo)? },
                    "*" => {
                        let cands = [
                            a.lo.checked_mul(b.lo)?,
                            a.lo.checked_mul(b.hi)?,
                            a.hi.checked_mul(b.lo)?,
                            a.hi.checked_mul(b.hi)?,
                        ];
                        Iv { lo: *cands.iter().min().unwrap(), hi: *cands.iter().max().unwrap() }
                    }
                    _ => return None,
                };
                let ok = fits(res, &ty) && type_iv(&ty).is_some();
                if ok && self.record {
                    self.safe.insert(e.id);
                }
                Some(if ok { res } else { type_iv(&ty).unwrap_or(res) })
            }
            "%" => {
                let a = arg_ivs.get(0).cloned().flatten()?;
                let b = arg_ivs.get(1).cloned().flatten()?;
                if b.lo == b.hi && b.lo > 0 && a.lo >= 0 {
                    return Some(Iv { lo: 0, hi: b.hi - 1 });
                }
                type_iv(&ty)
            }
            "/" => {
                let a = arg_ivs.get(0).cloned().flatten()?;
                let b = arg_ivs.get(1).cloned().flatten()?;
                if b.lo == b.hi && b.lo > 0 && a.lo >= 0 {
                    return Some(Iv { lo: a.lo / b.hi, hi: a.hi / b.lo });
                }
                type_iv(&ty)
            }
            "&" => {
                let a = arg_ivs.get(0).cloned().flatten()?;
                let b = arg_ivs.get(1).cloned().flatten()?;
                if b.lo == b.hi && b.lo >= 0 {
                    return Some(Iv { lo: 0, hi: b.hi });
                }
                if a.lo == a.hi && a.lo >= 0 {
                    return Some(Iv { lo: 0, hi: a.hi });
                }
                if a.lo >= 0 && b.lo >= 0 {
                    return Some(Iv { lo: 0, hi: a.hi.min(b.hi) });
                }
                type_iv(&ty)
            }
            "|" | "^" => type_iv(&ty),
            "min" => {
                let a = arg_ivs.get(0).cloned().flatten()?;
                let b = arg_ivs.get(1).cloned().flatten()?;
                Some(Iv { lo: a.lo.min(b.lo), hi: a.hi.min(b.hi) })
            }
            "max" => {
                let a = arg_ivs.get(0).cloned().flatten()?;
                let b = arg_ivs.get(1).cloned().flatten()?;
                Some(Iv { lo: a.lo.max(b.lo), hi: a.hi.max(b.hi) })
            }
            "abs" => {
                let a = arg_ivs.get(0).cloned().flatten()?;
                let lo = if a.lo >= 0 { a.lo } else if a.hi <= 0 { -a.hi } else { 0 };
                let hi = a.lo.abs().max(a.hi.abs());
                Some(Iv { lo, hi })
            }
            "len" => Some(Iv { lo: 0, hi: i64::MAX as i128 }),
            "at" => {
                let target = self.prog.resolve_ty(&self.prog.expr_type(args[0].id));
                match target.deref() {
                    Ty::Bytes => Some(Iv { lo: 0, hi: 255 }),
                    Ty::Text => Some(Iv { lo: 0, hi: 0x10FFFF }),
                    Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Array" => {
                        type_iv(&a.first().cloned().unwrap_or(Ty::Error))
                    }
                    _ => type_iv(&ty),
                }
            }
            "to-i64" | "to-u64" | "to-usize" | "to-u8" | "to-i32" | "to-u32" | "to-f64" | "to-f32" => {
                let a = arg_ivs.get(0).cloned().flatten()?;
                if name.starts_with("to-f") {
                    return None;
                }
                let tb = type_iv(&ty)?;
                if a.lo >= tb.lo && a.hi <= tb.hi {
                    Some(a)
                } else {
                    Some(tb)
                }
            }
            "bytes-zero" | "bytes-filled" => {
                let n = arg_ivs.get(0).cloned().flatten()?;
                let _ = n;
                None
            }
            _ => type_iv(&ty),
        }
    }
}

fn is_builtin_name_range(n: &str) -> bool {
    matches!(
        n,
        "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "min" | "max" | "abs" | "len" | "at"
            | "to-i64" | "to-u64" | "to-usize" | "to-u8" | "to-i32" | "to-u32" | "to-f64" | "to-f32"
            | "bytes-zero" | "bytes-filled"
    )
}

fn refine_iv(cur: Iv, op: &str, r: Iv, truth: bool) -> Option<Iv> {
    let (op, r) = if truth {
        (op, r)
    } else {
        let neg = match op {
            "<" => ">=",
            "<=" => ">",
            ">" => "<=",
            ">=" => "<",
            "==" => "!=",
            _ => return None,
        };
        if neg == "!=" {
            return None;
        }
        (neg, r)
    };
    let iv = match op {
        "<" => Iv { lo: cur.lo, hi: cur.hi.min(r.hi - 1) },
        "<=" => Iv { lo: cur.lo, hi: cur.hi.min(r.hi) },
        ">" => Iv { lo: cur.lo.max(r.lo + 1), hi: cur.hi },
        ">=" => Iv { lo: cur.lo.max(r.lo), hi: cur.hi },
        "==" => {
            if r.lo == r.hi {
                Iv { lo: r.lo.max(cur.lo), hi: r.hi.min(cur.hi) }
            } else {
                Iv { lo: cur.lo.max(r.lo), hi: cur.hi.min(r.hi) }
            }
        }
        _ => return None,
    };
    Some(iv)
}

fn collect_monotone_updates<'a>(body: &'a [Expr], out: &mut Vec<(String, &'a Expr, bool)>) {
    for e in body {
        collect_updates_expr(e, out);
    }
}

fn collect_updates_expr<'a>(e: &'a Expr, out: &mut Vec<(String, &'a Expr, bool)>) {
    match &e.kind {
        ExprKind::Put { object, field: None, value } => {
            if let ExprKind::Call(callee, args) = &value.kind {
                if args.len() == 2 {
                    let name = match &callee.kind {
                        ExprKind::Var(n) => n.as_str(),
                        _ => "",
                    };
                    if name == "+" || name == "-" {
                        if let ExprKind::Var(v) = &args[0].kind {
                            if v == object {
                                out.push((object.clone(), &args[1], name == "-"));
                            }
                        }
                    }
                }
            }
        }
        ExprKind::Do(b) | ExprKind::Unsafe(b) => {
            for x in b {
                collect_updates_expr(x, out);
            }
        }
        ExprKind::If { then_branch, else_branch, .. } => {
            collect_updates_expr(then_branch, out);
            collect_updates_expr(else_branch, out);
        }
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                for x in &arm.body {
                    collect_updates_expr(x, out);
                }
            }
        }
        ExprKind::While { .. } | ExprKind::For { .. } | ExprKind::Loop { .. } => {}
        _ => {}
    }
}

fn collect_put_vars(body: &[Expr], out: &mut HashSet<String>) {
    for v in collect_all_put_vars(body) {
        out.insert(v);
    }
}

fn collect_all_put_vars(body: &[Expr]) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(e: &Expr, out: &mut Vec<String>) {
        match &e.kind {
            ExprKind::Put { object, field: None, .. } => out.push(object.clone()),
            ExprKind::Do(b) | ExprKind::Unsafe(b) | ExprKind::Loop { body: b } => {
                for x in b {
                    walk(x, out);
                }
            }
            ExprKind::While { cond, body } => {
                walk(cond, out);
                for x in body {
                    walk(x, out);
                }
            }
            ExprKind::For { iter, body, .. } => {
                walk(iter, out);
                for x in body {
                    walk(x, out);
                }
            }
            ExprKind::If { cond, then_branch, else_branch } => {
                walk(cond, out);
                walk(then_branch, out);
                walk(else_branch, out);
            }
            ExprKind::Match { scrutinee, arms } => {
                walk(scrutinee, out);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        walk(g, out);
                    }
                    for x in &arm.body {
                        walk(x, out);
                    }
                }
            }
            ExprKind::Call(c, args) => {
                walk(c, out);
                for a in args {
                    walk(a, out);
                }
            }
            ExprKind::Let { value, .. } => walk(value, out),
            ExprKind::Get { object, .. } => walk(object, out),
            ExprKind::Put { value, .. } => walk(value, out),
            ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Try(v) | ExprKind::Spawn(v) | ExprKind::Await(v) => walk(v, out),
            _ => {}
        }
    }
    for x in body {
        walk(x, &mut out);
    }
    out
}

fn collect_increments(body: &[Expr], var: &str, ok: &mut bool) {
    let mut found = false;
    let mut bad = false;
    fn walk(e: &Expr, var: &str, found: &mut bool, bad: &mut bool) {
        match &e.kind {
            ExprKind::Put { object, field: None, value } if object == var => {
                match &value.kind {
                    ExprKind::Call(callee, args) if args.len() == 2 => {
                        let name = match &callee.kind {
                            ExprKind::Var(n) => n.as_str(),
                            _ => "",
                        };
                        let one = match &args[1].kind {
                            ExprKind::Int(1, _) => true,
                            _ => false,
                        };
                        let self_left = matches!(&args[0].kind, ExprKind::Var(v) if v == var);
                        if name == "+" && one && self_left {
                            *found = true;
                        } else {
                            *bad = true;
                        }
                    }
                    _ => *bad = true,
                }
            }
            ExprKind::Put { object, field: Some(_), .. } if object == var => *bad = true,
            ExprKind::Do(b) | ExprKind::Unsafe(b) => {
                for x in b {
                    walk(x, var, found, bad);
                }
            }
            ExprKind::If { cond, then_branch, else_branch } => {
                walk(cond, var, found, bad);
                walk(then_branch, var, found, bad);
                walk(else_branch, var, found, bad);
            }
            ExprKind::Match { scrutinee, arms } => {
                walk(scrutinee, var, found, bad);
                for arm in arms {
                    for x in &arm.body {
                        walk(x, var, found, bad);
                    }
                }
            }
            ExprKind::While { .. } | ExprKind::For { .. } | ExprKind::Loop { .. } => {}
            ExprKind::Call(c, args) => {
                walk(c, var, found, bad);
                for a in args {
                    walk(a, var, found, bad);
                }
            }
            ExprKind::Let { value, .. } => walk(value, var, found, bad),
            ExprKind::Get { object, .. } => walk(object, var, found, bad),
            ExprKind::Put { value, .. } => walk(value, var, found, bad),
            _ => {}
        }
    }
    for e in body {
        walk(e, var, &mut found, &mut bad);
    }
    *ok = found && !bad;
}
