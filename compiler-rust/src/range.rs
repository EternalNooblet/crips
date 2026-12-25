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
    let param_ivs: Vec<Option<Iv>> = vec![None; params.len()];
    run_body(prog, body, params, &param_ivs, true, false, None).safe
}

struct AnalysisResult {
    safe: HashSet<u32>,
    call_bounds: HashMap<String, Vec<Option<Iv>>>,
    ret: Option<Iv>,
}

fn run_body(
    prog: &ProgramInfo,
    body: &[Expr],
    params: &[(String, Ty)],
    param_ivs: &[Option<Iv>],
    record: bool,
    record_calls: bool,
    summaries: Option<&HashMap<(String, i128), Iv>>,
) -> AnalysisResult {
    let param_names: Vec<String> = params.iter().map(|(n, _)| n.clone()).collect();
    let (list_cands, bad_lists) = collect_list_candidates(prog, body, &param_names);
    let list_cands: HashMap<String, Ty> = list_cands
        .into_iter()
        .filter(|(n, _)| !bad_lists.contains(n))
        .collect();
    let mut a = Analyzer {
        prog,
        safe: HashSet::new(),
        scopes: vec![HashMap::new()],
        record,
        const_cache: HashMap::new(),
        const_stack: HashSet::new(),
        list_cands,
        list_state: HashMap::new(),
        summaries,
        record_calls,
        call_bounds: HashMap::new(),
    };
    for (i, (name, ty)) in params.iter().enumerate() {
        let ty = prog.resolve_ty(ty);
        let full = type_iv(&ty).unwrap_or(Iv { lo: i128::MIN / 4, hi: i128::MAX / 4 });
        let iv = match param_ivs.get(i).copied().flatten() {
            Some(iv) => clamp(iv, &ty),
            None => full,
        };
        a.scopes[0].insert(name.clone(), Binding { iv, ty });
    }
    let ret = a.analyze_seq(body);
    AnalysisResult { safe: a.safe, call_bounds: a.call_bounds, ret }
}

struct Analyzer<'a> {
    prog: &'a ProgramInfo,
    safe: HashSet<u32>,
    scopes: Vec<HashMap<String, Binding>>,
    record: bool,
    const_cache: HashMap<String, Iv>,
    const_stack: HashSet<String>,
    list_cands: HashMap<String, Ty>,
    list_state: HashMap<String, Iv>,
    summaries: Option<&'a HashMap<(String, i128), Iv>>,
    record_calls: bool,
    call_bounds: HashMap<String, Vec<Option<Iv>>>,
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

fn compare_iv_truth(op: &str, a: Iv, b: Iv) -> Option<bool> {
    match op {
        "<" => {
            if a.hi < b.lo {
                Some(true)
            } else if a.lo >= b.hi {
                Some(false)
            } else {
                None
            }
        }
        "<=" => {
            if a.hi <= b.lo {
                Some(true)
            } else if a.lo > b.hi {
                Some(false)
            } else {
                None
            }
        }
        ">" => compare_iv_truth("<", b, a),
        ">=" => compare_iv_truth("<=", b, a),
        "==" => {
            if a.hi < b.lo || b.hi < a.lo {
                Some(false)
            } else if a.lo == a.hi && b.lo == b.hi && a.lo == b.lo {
                Some(true)
            } else {
                None
            }
        }
        "!=" => compare_iv_truth("==", a, b).map(|x| !x),
        _ => None,
    }
}

fn find_scope_binding<'m>(scopes: &'m [HashMap<String, Binding>], name: &str) -> Option<&'m Binding> {
    for s in scopes.iter().rev() {
        if let Some(b) = s.get(name) {
            return Some(b);
        }
    }
    None
}

fn set_scope_binding_iv(scopes: &mut [HashMap<String, Binding>], name: &str, iv: Iv) {
    for s in scopes.iter_mut().rev() {
        if let Some(b) = s.get_mut(name) {
            b.iv = clamp(iv, &b.ty.clone());
            return;
        }
    }
}

fn join_list_states(a: &HashMap<String, Iv>, b: &HashMap<String, Iv>) -> HashMap<String, Iv> {
    let mut out = a.clone();
    for (k, iv) in b {
        if let Some(old) = out.get_mut(k) {
            *old = join(*old, *iv);
        } else {
            out.insert(k.clone(), *iv);
        }
    }
    out
}

fn builtin_name(prog: &ProgramInfo, call: &Expr, callee: &Expr) -> Option<String> {
    match prog.resolved.get(&callee.id).or_else(|| prog.resolved.get(&call.id)) {
        Some(Resolve::Builtin(b)) => Some(b.clone()),
        _ => None,
    }
}

fn walk_exprs<'a, F: FnMut(&'a Expr)>(e: &'a Expr, f: &mut F) {
    f(e);
    match &e.kind {
        ExprKind::Call(callee, args) => {
            walk_exprs(callee, f);
            for a in args {
                walk_exprs(a, f);
            }
        }
        ExprKind::Let { value, .. } => walk_exprs(value, f),
        ExprKind::Put { value, .. } => walk_exprs(value, f),
        ExprKind::Get { object, .. } => walk_exprs(object, f),
        ExprKind::If { cond, then_branch, else_branch } => {
            walk_exprs(cond, f);
            walk_exprs(then_branch, f);
            walk_exprs(else_branch, f);
        }
        ExprKind::Do(body) | ExprKind::Unsafe(body) | ExprKind::Loop { body } => {
            for x in body {
                walk_exprs(x, f);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            walk_exprs(scrutinee, f);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    walk_exprs(g, f);
                }
                for x in &arm.body {
                    walk_exprs(x, f);
                }
            }
        }
        ExprKind::While { cond, body } => {
            walk_exprs(cond, f);
            for x in body {
                walk_exprs(x, f);
            }
        }
        ExprKind::For { iter, body, .. } => {
            walk_exprs(iter, f);
            for x in body {
                walk_exprs(x, f);
            }
        }
        ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Try(v) | ExprKind::Spawn(v) | ExprKind::Await(v) => {
            walk_exprs(v, f)
        }
        ExprKind::Lambda { body, .. } => {
            for x in body {
                walk_exprs(x, f);
            }
        }
        _ => {}
    }
}

fn collect_decl_names(e: &Expr, counts: &mut HashMap<String, usize>) {
    match &e.kind {
        ExprKind::Let { name, .. } => {
            *counts.entry(name.clone()).or_insert(0) += 1;
        }
        ExprKind::For { pattern, .. } => {
            let mut names = Vec::new();
            pattern.bound_names(&mut names);
            for n in names {
                *counts.entry(n).or_insert(0) += 1;
            }
        }
        ExprKind::Lambda { params, .. } => {
            for p in params {
                *counts.entry(p.name.clone()).or_insert(0) += 1;
            }
        }
        _ => {}
    }
    walk_exprs(e, &mut |x| {
        if x.id != e.id {
            match &x.kind {
                ExprKind::Let { name, .. } => {
                    *counts.entry(name.clone()).or_insert(0) += 1;
                }
                ExprKind::For { pattern, .. } => {
                    let mut names = Vec::new();
                    pattern.bound_names(&mut names);
                    for n in names {
                        *counts.entry(n).or_insert(0) += 1;
                    }
                }
                ExprKind::Lambda { params, .. } => {
                    for p in params {
                        *counts.entry(p.name.clone()).or_insert(0) += 1;
                    }
                }
                _ => {}
            }
        }
    });
}

fn collect_var_names(e: &Expr, out: &mut HashSet<String>) {
    walk_exprs(e, &mut |x| {
        if let ExprKind::Var(n) = &x.kind {
            out.insert(n.clone());
        }
    });
}

fn list_write_info<'a>(prog: &ProgramInfo, e: &'a Expr, cands: &HashMap<String, Ty>) -> Option<(String, bool, &'a Expr)> {
    if let ExprKind::Call(callee, args) = &e.kind {
        let name = builtin_name(prog, e, callee)?;
        let (obj, val, set_at) = match name.as_str() {
            "set-at!" if args.len() >= 3 => (&args[0], &args[2], true),
            "push!" if args.len() >= 2 => (&args[0], &args[1], false),
            _ => return None,
        };
        if let ExprKind::Var(n) = &obj.kind {
            if cands.contains_key(n) {
                return Some((n.clone(), set_at, val));
            }
        }
    }
    None
}

fn collect_list_writes<'a>(
    prog: &ProgramInfo,
    body: &'a [Expr],
    cands: &HashMap<String, Ty>,
) -> Vec<(String, bool, &'a Expr)> {
    let mut out = Vec::new();
    for e in body {
        walk_exprs(e, &mut |x| {
            if let Some(w) = list_write_info(prog, x, cands) {
                out.push(w);
            }
        });
    }
    out
}

fn collect_modified_lists(prog: &ProgramInfo, body: &[Expr], cands: &HashMap<String, Ty>) -> HashSet<String> {
    collect_list_writes(prog, body, cands).into_iter().map(|(n, _, _)| n).collect()
}

fn is_at_of_list(prog: &ProgramInfo, e: &Expr, target: &str) -> bool {
    if let ExprKind::Call(callee, args) = &e.kind {
        if args.len() == 2 && builtin_name(prog, e, callee).as_deref() == Some("at") {
            if let ExprKind::Var(n) = &args[0].kind {
                return n == target;
            }
        }
    }
    false
}

fn additive_delta<'a>(prog: &ProgramInfo, e: &'a Expr, target: &str) -> Option<&'a Expr> {
    if let ExprKind::Call(callee, args) = &e.kind {
        if args.len() == 2 && builtin_name(prog, e, callee).as_deref() == Some("+") {
            if is_at_of_list(prog, &args[0], target) {
                return Some(&args[1]);
            }
            if is_at_of_list(prog, &args[1], target) {
                return Some(&args[0]);
            }
        }
    }
    None
}

fn classify_list_loop_writes(
    prog: &ProgramInfo,
    body: &[Expr],
    cands: &HashMap<String, Ty>,
) -> (HashSet<String>, HashSet<String>, HashSet<String>, HashSet<String>) {
    let writes = collect_list_writes(prog, body, cands);
    let modified: HashSet<String> = writes.iter().map(|(n, _, _)| n.clone()).collect();
    let mut additive: HashSet<String> = HashSet::new();
    let mut overwrite: HashSet<String> = HashSet::new();
    let mut unsupported: HashSet<String> = HashSet::new();
    for (name, set_at, val) in writes {
        let mut vars = HashSet::new();
        collect_var_names(val, &mut vars);
        let touches_modified = vars.iter().any(|v| modified.contains(v));
        if !touches_modified {
            overwrite.insert(name);
            continue;
        }
        let ok = if set_at {
            match additive_delta(prog, val, &name) {
                Some(delta) => {
                    let mut dvars = HashSet::new();
                    collect_var_names(delta, &mut dvars);
                    !dvars.iter().any(|v| modified.contains(v))
                }
                None => false,
            }
        } else {
            false
        };
        if ok {
            additive.insert(name);
        } else {
            unsupported.insert(name);
        }
    }
    (modified, additive, overwrite, unsupported)
}

fn collect_list_candidates(
    prog: &ProgramInfo,
    body: &[Expr],
    param_names: &[String],
) -> (HashMap<String, Ty>, HashSet<String>) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for p in param_names {
        *counts.entry(p.clone()).or_insert(0) += 1;
    }
    for e in body {
        collect_decl_names(e, &mut counts);
    }
    let mut raw: Vec<(String, bool, Ty, u32)> = Vec::new();
    for e in body {
        walk_exprs(e, &mut |x| {
            if let ExprKind::Let { name, mutable, value, .. } = &x.kind {
                if !*mutable {
                    return;
                }
                if let ExprKind::Call(callee, args) = &value.kind {
                    if args.is_empty() && builtin_name(prog, value, callee).as_deref() == Some("list") {
                        if let Ty::Named(c, ta) = prog.expr_type(value.id) {
                            if c == "Prelude.List" {
                                if let Some(elem) = ta.first().cloned() {
                                    if type_iv(&elem).is_some() {
                                        raw.push((name.clone(), *mutable, elem, x.id));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });
    }
    let mut cands = HashMap::new();
    for (name, _m, elem, _id) in raw {
        if counts.get(&name).copied().unwrap_or(0) == 1 {
            cands.insert(name, elem);
        }
    }
    // Scan for disallowed uses of the candidate variables.
    let mut bad: HashSet<String> = HashSet::new();
    if !cands.is_empty() {
        fn walk(
            prog: &ProgramInfo,
            e: &Expr,
            cands: &HashMap<String, Ty>,
            bad: &mut HashSet<String>,
        ) {
            match &e.kind {
                ExprKind::Var(n) => {
                    if cands.contains_key(n) {
                        bad.insert(n.clone());
                    }
                }
                ExprKind::Call(callee, args) => {
                    let bn = builtin_name(prog, e, callee);
                    let allowed_obj = matches!(
                        bn.as_deref(),
                        Some("at" | "set-at!" | "push!" | "len" | "empty?" | "pop!" | "clear!")
                    );
                    // Walk the callee itself normally (a candidate used as callee is suspicious).
                    walk(prog, callee, cands, bad);
                    if allowed_obj && !args.is_empty() {
                        if let ExprKind::Var(n) = &args[0].kind {
                            if cands.contains_key(n) {
                                // allowed direct object use
                            } else {
                                walk(prog, &args[0], cands, bad);
                            }
                        } else {
                            walk(prog, &args[0], cands, bad);
                        }
                        for a in args.iter().skip(1) {
                            walk(prog, a, cands, bad);
                        }
                    } else {
                        for a in args {
                            walk(prog, a, cands, bad);
                        }
                    }
                }
                ExprKind::Let { value, .. } => walk(prog, value, cands, bad),
                ExprKind::Put { object, field, value } => {
                    if cands.contains_key(object) {
                        bad.insert(object.clone());
                    }
                    let _ = field;
                    walk(prog, value, cands, bad);
                }
                ExprKind::Get { object, .. } => walk(prog, object, cands, bad),
                ExprKind::If { cond, then_branch, else_branch } => {
                    walk(prog, cond, cands, bad);
                    walk(prog, then_branch, cands, bad);
                    walk(prog, else_branch, cands, bad);
                }
                ExprKind::Do(body) | ExprKind::Unsafe(body) | ExprKind::Loop { body } => {
                    for x in body {
                        walk(prog, x, cands, bad);
                    }
                }
                ExprKind::Match { scrutinee, arms } => {
                    walk(prog, scrutinee, cands, bad);
                    for arm in arms {
                        if let Some(g) = &arm.guard {
                            walk(prog, g, cands, bad);
                        }
                        for x in &arm.body {
                            walk(prog, x, cands, bad);
                        }
                    }
                }
                ExprKind::While { cond, body } => {
                    walk(prog, cond, cands, bad);
                    for x in body {
                        walk(prog, x, cands, bad);
                    }
                }
                ExprKind::For { iter, body, .. } => {
                    walk(prog, iter, cands, bad);
                    for x in body {
                        walk(prog, x, cands, bad);
                    }
                }
                ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Try(v) | ExprKind::Spawn(v) | ExprKind::Await(v) => {
                    walk(prog, v, cands, bad)
                }
                ExprKind::Lambda { body, .. } => {
                    for x in body {
                        walk(prog, x, cands, bad);
                    }
                }
                _ => {}
            }
        }
        for e in body {
            walk(prog, e, &cands, &mut bad);
        }
    }
    (cands, bad)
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
                let truth = self.cond_truth(cond);
                if truth == Some(true) {
                    let base_list = self.list_state.clone();
                    let _ = base_list;
                    self.apply_facts(cond, true);
                    let t = self.analyze_expr(then_branch);
                    return t.or_else(|| {
                        let ty = self.ty_of(e);
                        type_iv(&ty)
                    });
                }
                if truth == Some(false) {
                    self.apply_facts(cond, false);
                    let f = self.analyze_expr(else_branch);
                    return f.or_else(|| {
                        let ty = self.ty_of(e);
                        type_iv(&ty)
                    });
                }
                let base = self.scopes.clone();
                let base_list = self.list_state.clone();
                self.apply_facts(cond, true);
                let t = self.analyze_expr(then_branch);
                let then_scopes = self.scopes.clone();
                let then_list = self.list_state.clone();
                self.scopes = base.clone();
                self.list_state = base_list;
                self.apply_facts(cond, false);
                let f = self.analyze_expr(else_branch);
                let else_scopes = self.scopes.clone();
                let else_list = self.list_state.clone();
                self.merge_scopes(&base, &then_scopes, &else_scopes);
                self.list_state = join_list_states(&then_list, &else_list);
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
                let modified = collect_modified_lists(self.prog, body, &self.list_cands);
                self.widen_lists_full(&modified);
                self.scopes.push(HashMap::new());
                let _ = self.analyze_seq(body);
                self.scopes.pop();
                self.widen_lists_full(&modified);
                None
            }
            ExprKind::For { pattern, iter, body } => {
                let _ = self.analyze_expr(iter);
                let elem_ty = match self.prog.resolve_ty(&self.prog.expr_type(iter.id)) {
                    Ty::Range(t) => *t,
                    Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Array" => a.first().cloned().unwrap_or(Ty::Error),
                    _ => Ty::Error,
                };
                let modified = collect_modified_lists(self.prog, body, &self.list_cands);
                self.widen_lists_full(&modified);
                self.scopes.push(HashMap::new());
                let mut names = Vec::new();
                pattern.bound_names(&mut names);
                for n in names {
                    let iv = type_iv(&elem_ty).unwrap_or(Iv { lo: i128::MIN / 4, hi: i128::MAX / 4 });
                    self.declare(&n, iv, elem_ty.clone());
                }
                let _ = self.analyze_seq(body);
                self.scopes.pop();
                self.widen_lists_full(&modified);
                None
            }
            ExprKind::Match { scrutinee, arms } => {
                let _ = self.analyze_expr(scrutinee);
                let base = self.scopes.clone();
                let base_list = self.list_state.clone();
                let mut result: Option<Iv> = None;
                let mut merged: Option<Vec<HashMap<String, Binding>>> = None;
                let mut merged_list: Option<HashMap<String, Iv>> = None;
                for arm in arms {
                    self.scopes = base.clone();
                    self.list_state = base_list.clone();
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
                    let arm_list = self.list_state.clone();
                    merged_list = Some(match merged_list.take() {
                        Some(prev) => join_list_states(&prev, &arm_list),
                        None => arm_list,
                    });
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
                self.list_state = merged_list.unwrap_or(base_list);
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

    fn widen_lists_full(&mut self, names: &HashSet<String>) {
        for name in names {
            if let Some(ty) = self.list_cands.get(name).cloned() {
                if let Some(full) = type_iv(&ty) {
                    self.list_state.insert(name.clone(), full);
                }
            }
        }
    }

    fn list_read_iv(&self, name: &str) -> Option<Iv> {
        let ty = self.list_cands.get(name)?;
        if let Some(iv) = self.list_state.get(name) {
            Some(clamp(*iv, ty))
        } else {
            type_iv(ty)
        }
    }

    fn update_list(&mut self, name: &str, iv: Option<Iv>) {
        let ty = match self.list_cands.get(name) {
            Some(t) => t.clone(),
            None => return,
        };
        let full = match type_iv(&ty) {
            Some(f) => f,
            None => return,
        };
        let v = match iv {
            Some(x) if fits(x, &ty) => x,
            _ => full,
        };
        let new = match self.list_state.get(name) {
            Some(old) => join(*old, v),
            None => v,
        };
        self.list_state.insert(name.to_string(), clamp(new, &ty));
    }

    fn collect_guard_bounds(&mut self, cond: &Expr, out: &mut HashMap<String, (Option<i128>, Option<i128>)>) {
        let add = |out: &mut HashMap<String, (Option<i128>, Option<i128>)>, name: &str, lo: Option<i128>, hi: Option<i128>| {
            let e = out.entry(name.to_string()).or_insert((None, None));
            if let Some(lo) = lo {
                e.0 = Some(match e.0 {
                    Some(old) => old.max(lo),
                    None => lo,
                });
            }
            if let Some(hi) = hi {
                e.1 = Some(match e.1 {
                    Some(old) => old.min(hi),
                    None => hi,
                });
            }
        };
        match &cond.kind {
            ExprKind::Call(callee, args) => {
                let name = match builtin_name(self.prog, cond, callee) {
                    Some(n) => n,
                    None => return,
                };
                if name == "and" && args.len() == 2 {
                    self.collect_guard_bounds(&args[0], out);
                    self.collect_guard_bounds(&args[1], out);
                    return;
                }
                if !matches!(name.as_str(), "<" | "<=" | ">" | ">=") || args.len() != 2 {
                    return;
                }
                let op = name.as_str();
                if let ExprKind::Var(v) = &args[0].kind {
                    if self.lookup(v).is_some() {
                        if let Some(r) = self.interval_in(&args[1]) {
                            match op {
                                "<" => add(out, v, None, Some(r.hi - 1)),
                                "<=" => add(out, v, None, Some(r.hi)),
                                ">" => add(out, v, Some(r.lo + 1), None),
                                ">=" => add(out, v, Some(r.lo), None),
                                _ => {}
                            }
                            return;
                        }
                    }
                }
                if let ExprKind::Var(v) = &args[1].kind {
                    if self.lookup(v).is_some() {
                        if let Some(l) = self.interval_in(&args[0]) {
                            match op {
                                "<" => add(out, v, Some(l.lo + 1), None),
                                "<=" => add(out, v, Some(l.lo), None),
                                ">" => add(out, v, None, Some(l.hi - 1)),
                                ">=" => add(out, v, None, Some(l.hi)),
                                _ => {}
                            }
                            return;
                        }
                    }
                }
                if let Some(v) = square_var(self.prog, &args[0]) {
                    if let Some(r) = self.interval_in(&args[1]) {
                        let bound = match op {
                            "<" => isqrt(r.hi - 1),
                            "<=" => isqrt(r.hi),
                            _ => -1,
                        };
                        if bound >= 0 {
                            add(out, &v, None, Some(bound));
                        }
                        return;
                    }
                }
                if let Some(v) = square_var(self.prog, &args[1]) {
                    if let Some(l) = self.interval_in(&args[0]) {
                        let bound = match op {
                            ">" => isqrt(l.hi - 1),
                            ">=" => isqrt(l.hi),
                            _ => -1,
                        };
                        if bound >= 0 {
                            add(out, &v, None, Some(bound));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn cond_truth(&mut self, cond: &Expr) -> Option<bool> {
        match &cond.kind {
            ExprKind::Bool(b) => Some(*b),
            ExprKind::Call(callee, args) => {
                let name = match &callee.kind {
                    ExprKind::Var(n) => match self.prog.resolved.get(&callee.id).or_else(|| self.prog.resolved.get(&cond.id)) {
                        Some(Resolve::Builtin(b)) => b.clone(),
                        _ => n.clone(),
                    },
                    _ => return None,
                };
                if name == "not" && args.len() == 1 {
                    return self.cond_truth(&args[0]).map(|b| !b);
                }
                if name == "and" && args.len() == 2 {
                    let a = self.cond_truth(&args[0]);
                    let b = self.cond_truth(&args[1]);
                    if a == Some(false) || b == Some(false) {
                        return Some(false);
                    }
                    if a == Some(true) && b == Some(true) {
                        return Some(true);
                    }
                    return None;
                }
                if name == "or" && args.len() == 2 {
                    let a = self.cond_truth(&args[0]);
                    let b = self.cond_truth(&args[1]);
                    if a == Some(true) || b == Some(true) {
                        return Some(true);
                    }
                    if a == Some(false) && b == Some(false) {
                        return Some(false);
                    }
                    return None;
                }
                if args.len() == 2 && matches!(name.as_str(), "<" | "<=" | ">" | ">=" | "==" | "!=") {
                    let a = self.interval_in(&args[0])?;
                    let b = self.interval_in(&args[1])?;
                    return compare_iv_truth(&name, a, b);
                }
                None
            }
            _ => None,
        }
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
                        let inter = Iv { lo: cur.lo.max(iv.lo), hi: cur.hi.min(iv.hi) };
                        if inter.lo <= inter.hi {
                            self.set_var(&v, inter);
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
        let cond_mod = collect_modified_lists(self.prog, std::slice::from_ref(cond), &self.list_cands);
        if !cond_mod.is_empty() {
            self.widen_lists_full(&cond_mod);
        }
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

        // Derive loop-invariant variable bounds from the loop guard itself.
        let mut guard_bounds: HashMap<String, (Option<i128>, Option<i128>)> = HashMap::new();
        self.collect_guard_bounds(cond, &mut guard_bounds);
        // Build widened loop-head environment for accumulators with a known iteration bound.
        let mut head_scopes = entry_scopes.clone();
        let mut monotone_vars: HashSet<String> = HashSet::new();
        if let Some(n) = n {
            for (v, d) in &deltas {
                if !var_only_monotone(body, v) {
                    continue;
                }
                monotone_vars.insert(v.clone());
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
        let mut guard_vals: HashMap<String, Iv> = HashMap::new();
        for (v, (glo, ghi)) in &guard_bounds {
            let b = match find_scope_binding(&head_scopes, v) {
                Some(b) => b.clone(),
                None => continue,
            };
            let tb = match type_iv(&b.ty) {
                Some(t) => t,
                None => continue,
            };
            let (nondec, noninc) = match deltas.iter().find(|(name, _)| name == v) {
                Some((_, d)) if var_only_monotone(body, v) => (d.lo >= 0, d.hi <= 0),
                _ => (false, false),
            };
            let cur = b.iv;
            let mut lo = tb.lo;
            let mut hi = tb.hi;
            if let Some(gl) = glo {
                lo = lo.max(*gl);
            } else if nondec {
                lo = cur.lo.max(tb.lo);
            }
            if let Some(gh) = ghi {
                hi = hi.min(*gh);
            } else if noninc {
                hi = cur.hi.min(tb.hi);
            }
            if lo <= hi && lo >= tb.lo && hi <= tb.hi {
                guard_vals.insert(v.clone(), Iv { lo, hi });
            }
        }
        for (v, iv) in &guard_vals {
            set_scope_binding_iv(&mut head_scopes, v, *iv);
        }
        // Any other variable modified in the body may change non-monotonically
        // across iterations. Iterate a small fixed point at the loop head; if it
        // does not stabilize, widen to the full type range.
        let mut body_modified = HashSet::new();
        collect_put_vars(body, &mut body_modified);
        let non_mono: Vec<String> = body_modified
            .iter()
            .filter(|v| !monotone_vars.contains(*v) && !guard_vals.contains_key(*v))
            .cloned()
            .collect();
        if !non_mono.is_empty() {
            let mut head_vals: HashMap<String, Iv> = HashMap::new();
            for v in &non_mono {
                if let Some(b) = find_scope_binding(&head_scopes, v) {
                    head_vals.insert(v.clone(), b.iv);
                }
            }
            let mut converged = non_mono.iter().all(|v| !head_vals.contains_key(v));
            if !converged {
                for iter in 0..=4 {
                    let mut test_scopes = head_scopes.clone();
                    for (v, iv) in &head_vals {
                        set_scope_binding_iv(&mut test_scopes, v, *iv);
                    }
                    let saved_scopes = self.scopes.clone();
                    let saved_record = self.record;
                    let saved_safe = self.safe.clone();
                    let saved_list = self.list_state.clone();
                    self.scopes = test_scopes;
                    self.apply_facts(cond, true);
                    self.scopes.push(HashMap::new());
                    self.record = false;
                    let _ = self.analyze_seq(body);
                    self.scopes.pop();
                    let out_scopes = self.scopes.clone();
                    self.scopes = saved_scopes;
                    self.record = saved_record;
                    self.safe = saved_safe;
                    self.list_state = saved_list;
                    let mut changed = false;
                    for v in &non_mono {
                        if let Some(cur) = head_vals.get(v).copied() {
                            if let Some(ob) = find_scope_binding(&out_scopes, v) {
                                let ty = ob.ty.clone();
                                let next = clamp(join(cur, ob.iv), &ty);
                                if next != cur {
                                    head_vals.insert(v.clone(), next);
                                    changed = true;
                                }
                            } else if let Some(b) = find_scope_binding(&head_scopes, v) {
                                let ty = b.ty.clone();
                                if let Some(full) = type_iv(&ty) {
                                    if full != cur {
                                        head_vals.insert(v.clone(), full);
                                        changed = true;
                                    }
                                }
                            }
                        }
                    }
                    if !changed {
                        converged = true;
                        break;
                    }
                    if iter == 4 {
                        break;
                    }
                }
            }
            if !converged {
                for v in &non_mono {
                    if let Some(b) = find_scope_binding(&head_scopes, v) {
                        let ty = b.ty.clone();
                        if let Some(full) = type_iv(&ty) {
                            head_vals.insert(v.clone(), full);
                        }
                    }
                }
            }
            for (v, iv) in &head_vals {
                set_scope_binding_iv(&mut head_scopes, v, *iv);
            }
        }

        // Second pass: analyze body with widened head + guard facts, recording safe ops.
        let saved_scopes = self.scopes.clone();
        self.scopes = head_scopes;
        self.apply_facts(cond, true);
        let head_with_guard = self.scopes.clone();

        // Trial pass (without recording) to derive list element ranges across iterations.
        let entry_list = self.list_state.clone();
        let trial_safe = self.safe.clone();
        let trial_record = self.record;
        self.scopes = head_with_guard.clone();
        self.scopes.push(HashMap::new());
        self.record = false;
        let _ = self.analyze_seq(body);
        let trial_list = self.list_state.clone();
        self.record = trial_record;
        self.scopes = head_with_guard.clone();
        self.safe = trial_safe;

        let (modified_lists, additive_lists, _overwrite_lists, unsupported_lists) =
            classify_list_loop_writes(self.prog, body, &self.list_cands);
        let mut head_list = entry_list.clone();
        let mut keys: HashSet<String> = entry_list.keys().cloned().collect();
        keys.extend(trial_list.keys().cloned());
        keys.extend(modified_lists.iter().cloned());
        for key in keys {
            let ty = match self.list_cands.get(&key).cloned() {
                Some(t) => t,
                None => continue,
            };
            let full = match type_iv(&ty) {
                Some(f) => f,
                None => continue,
            };
            let modified = modified_lists.contains(&key);
            if !modified {
                if let Some(iv) = entry_list.get(&key).copied() {
                    head_list.insert(key, clamp(iv, &ty));
                }
                continue;
            }
            if unsupported_lists.contains(&key) {
                head_list.insert(key, full);
                continue;
            }
            let is_additive = additive_lists.contains(&key);
            let entry_iv = entry_list.get(&key).copied();
            let trial_iv = trial_list.get(&key).copied();
            let new_iv = if is_additive {
                match (n, entry_iv) {
                    (Some(iter_n), Some(s0)) => {
                        let s1 = trial_iv.unwrap_or(s0);
                        let dlo = (s1.lo - s0.lo).min(0);
                        let dhi = (s1.hi - s0.hi).max(0);
                        match (dlo.checked_mul(iter_n), dhi.checked_mul(iter_n)) {
                            (Some(mlo), Some(mhi)) => match (s0.lo.checked_add(mlo), s0.hi.checked_add(mhi)) {
                                (Some(lo), Some(hi)) => {
                                    let iv = Iv { lo, hi };
                                    if fits(iv, &ty) {
                                        iv
                                    } else {
                                        full
                                    }
                                }
                                _ => full,
                            },
                            _ => full,
                        }
                    }
                    _ => full,
                }
            } else {
                match trial_iv {
                    Some(iv) if fits(iv, &ty) => iv,
                    _ => full,
                }
            };
            head_list.insert(key, new_iv);
        }
        self.list_state = head_list;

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
        let callee_res = self.prog.resolved.get(&callee.id).or_else(|| self.prog.resolved.get(&e.id)).cloned();
        if let Some(Resolve::Cane { canon }) = &callee_res {
            if self.record_calls {
                let ptypes: Vec<Ty> = self
                    .prog
                    .canes
                    .get(canon)
                    .map(|ci| ci.sig.params.iter().map(|p| self.prog.resolve_ty(&p.ty)).collect())
                    .unwrap_or_default();
                let nparams = ptypes.len();
                if args.len() == nparams {
                    let entry = self
                        .call_bounds
                        .entry(canon.clone())
                        .or_insert_with(|| vec![None; nparams]);
                    if entry.len() < nparams {
                        entry.resize(nparams, None);
                    }
                    for i in 0..nparams {
                        let fallback = type_iv(&ptypes[i]);
                        let iv = arg_ivs
                            .get(i)
                            .copied()
                            .flatten()
                            .or_else(|| type_iv(&self.prog.expr_type(args[i].id)))
                            .or(fallback);
                        if let Some(iv) = iv {
                            entry[i] = Some(match entry[i] {
                                Some(old) => join(old, iv),
                                None => iv,
                            });
                        }
                    }
                }
            }
            if let Some(summaries) = self.summaries {
                if let Some(iv) = summary_call_iv(self.prog, canon, &arg_ivs, summaries) {
                    return Some(iv);
                }
            }
            let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
            return type_iv(&ty);
        }
        if let Some(Resolve::ContractMethod { .. }) = &callee_res {
            let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
            return type_iv(&ty);
        }
        let name = match &callee_res {
            Some(Resolve::Builtin(b)) => b.clone(),
            Some(_) => {
                if let ExprKind::Var(n) = &callee.kind {
                    if is_builtin_name_range(n) {
                        n.clone()
                    } else {
                        let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
                        return type_iv(&ty);
                    }
                } else {
                    let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
                    return type_iv(&ty);
                }
            }
            None => {
                if let ExprKind::Var(n) = &callee.kind {
                    if is_builtin_name_range(n) {
                        n.clone()
                    } else {
                        let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
                        return type_iv(&ty);
                    }
                } else {
                    let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
                    return type_iv(&ty);
                }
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
                if let ExprKind::Var(n) = &args[0].kind {
                    if let Some(iv) = self.list_read_iv(n) {
                        return Some(iv);
                    }
                }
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
            "set-at!" => {
                if args.len() >= 3 {
                    if let ExprKind::Var(n) = &args[0].kind {
                        if self.list_cands.contains_key(n) {
                            let v = arg_ivs.get(2).copied().flatten();
                            self.update_list(n, v);
                        }
                    }
                }
                type_iv(&ty)
            }
            "push!" => {
                if args.len() >= 2 {
                    if let ExprKind::Var(n) = &args[0].kind {
                        if self.list_cands.contains_key(n) {
                            let v = arg_ivs.get(1).copied().flatten();
                            self.update_list(n, v);
                        }
                    }
                }
                type_iv(&ty)
            }
            "to-i8" | "to-i16" | "to-i32" | "to-i64" | "to-isize" | "to-u8" | "to-u16" | "to-u32"
            | "to-u64" | "to-usize" | "to-f64" | "to-f32" | "to-char" | "to-bool" => {
                let a = arg_ivs.get(0).cloned().flatten()?;
                if name.starts_with("to-f") || name == "to-char" || name == "to-bool" {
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

fn summary_call_iv(
    prog: &ProgramInfo,
    canon: &str,
    arg_ivs: &[Option<Iv>],
    summaries: &HashMap<(String, i128), Iv>,
) -> Option<Iv> {
    let info = prog.canes.get(canon)?;
    if info.type_params.len() > 0 || info.sig.params.len() != 1 || arg_ivs.len() != 1 {
        return None;
    }
    let pty = prog.resolve_ty(&info.sig.params[0].ty);
    let tb = type_iv(&pty)?;
    let aiv = arg_ivs[0]?;
    let hi = aiv.hi.min(tb.hi);
    if hi < tb.lo {
        return None;
    }
    let rty = prog.resolve_ty(&info.sig.ret);
    let iv = summaries.get(&(canon.to_string(), hi))?;
    Some(clamp(*iv, &rty))
}

fn is_builtin_name_range(n: &str) -> bool {
    matches!(
        n,
        "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<" | ">>" | "min" | "max" | "abs" | "len" | "at"
            | "to-i8" | "to-i16" | "to-i32" | "to-i64" | "to-isize" | "to-u8" | "to-u16" | "to-u32"
            | "to-u64" | "to-usize" | "to-f64" | "to-f32" | "to-char" | "to-bool"
            | "bytes-zero" | "bytes-filled"
    )
}

fn scan_cane_uses_expr(
    prog: &ProgramInfo,
    e: &Expr,
    lambda_depth: usize,
    unbounded: &mut HashSet<String>,
) {
    match &e.kind {
        ExprKind::Call(callee, args) => {
            let direct = prog
                .resolved
                .get(&callee.id)
                .or_else(|| prog.resolved.get(&e.id))
                .and_then(|r| match r {
                    Resolve::Cane { canon } => Some(canon.clone()),
                    _ => None,
                });
            if let (Some(canon), ExprKind::Var(_)) = (&direct, &callee.kind) {
                if lambda_depth > 0 {
                    unbounded.insert(canon.clone());
                }
            } else {
                scan_cane_uses_expr(prog, callee, lambda_depth, unbounded);
            }
            for a in args {
                scan_cane_uses_expr(prog, a, lambda_depth, unbounded);
            }
        }
        ExprKind::Var(_) => {
            if let Some(Resolve::Cane { canon }) = prog.resolved.get(&e.id) {
                unbounded.insert(canon.clone());
            }
        }
        ExprKind::Let { value, .. } => scan_cane_uses_expr(prog, value, lambda_depth, unbounded),
        ExprKind::Put { value, .. } => scan_cane_uses_expr(prog, value, lambda_depth, unbounded),
        ExprKind::Get { object, .. } => scan_cane_uses_expr(prog, object, lambda_depth, unbounded),
        ExprKind::If { cond, then_branch, else_branch } => {
            scan_cane_uses_expr(prog, cond, lambda_depth, unbounded);
            scan_cane_uses_expr(prog, then_branch, lambda_depth, unbounded);
            scan_cane_uses_expr(prog, else_branch, lambda_depth, unbounded);
        }
        ExprKind::Do(body) | ExprKind::Unsafe(body) | ExprKind::Loop { body } => {
            for x in body {
                scan_cane_uses_expr(prog, x, lambda_depth, unbounded);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            scan_cane_uses_expr(prog, scrutinee, lambda_depth, unbounded);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    scan_cane_uses_expr(prog, g, lambda_depth, unbounded);
                }
                for x in &arm.body {
                    scan_cane_uses_expr(prog, x, lambda_depth, unbounded);
                }
            }
        }
        ExprKind::While { cond, body } => {
            scan_cane_uses_expr(prog, cond, lambda_depth, unbounded);
            for x in body {
                scan_cane_uses_expr(prog, x, lambda_depth, unbounded);
            }
        }
        ExprKind::For { iter, body, .. } => {
            scan_cane_uses_expr(prog, iter, lambda_depth, unbounded);
            for x in body {
                scan_cane_uses_expr(prog, x, lambda_depth, unbounded);
            }
        }
        ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Try(v) | ExprKind::Spawn(v) | ExprKind::Await(v) => {
            scan_cane_uses_expr(prog, v, lambda_depth, unbounded)
        }
        ExprKind::Lambda { body, .. } => {
            for x in body {
                scan_cane_uses_expr(prog, x, lambda_depth + 1, unbounded);
            }
        }
        _ => {}
    }
}

fn is_simple_summary_expr(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Unit | ExprKind::Bool(_) | ExprKind::Int(_, _) | ExprKind::Var(_) => true,
        ExprKind::Call(callee, args) => {
            is_simple_summary_expr(callee) && args.iter().all(is_simple_summary_expr)
        }
        ExprKind::If { cond, then_branch, else_branch } => {
            is_simple_summary_expr(cond) && is_simple_summary_expr(then_branch) && is_simple_summary_expr(else_branch)
        }
        _ => false,
    }
}

fn is_simple_summary_body(body: &[Expr]) -> bool {
    body.len() == 1 && is_simple_summary_expr(&body[0])
}

pub fn analyze_program(prog: &ProgramInfo) -> HashSet<u32> {
    // Determine canes whose calls cannot be bounded by direct call-site analysis.
    let mut unbounded: HashSet<String> = HashSet::new();
    for (canon, info) in &prog.canes {
        if info.is_extern || !info.type_params.is_empty() {
            if !info.is_extern {
                unbounded.insert(canon.clone());
            }
            continue;
        }
        let exported = prog
            .sets
            .get(&info.set)
            .map(|s| s.exports.contains(&info.short))
            .unwrap_or(false);
        if exported && prog.entry.as_deref() != Some(canon.as_str()) {
            unbounded.insert(canon.clone());
        }
        if exported && prog.entry.as_deref() == Some(canon.as_str()) && !info.sig.params.is_empty() {
            unbounded.insert(canon.clone());
        }
        if info.is_unsafe {
            // Unsafe functions can contain mutation of shared state; still safe for
            // arithmetic ranges if called directly, so leave bounded.
        }
    }
    for info in prog.canes.values() {
        for e in &info.def.body {
            scan_cane_uses_expr(prog, e, 0, &mut unbounded);
        }
    }
    for imp in &prog.impls {
        for m in imp.methods.values() {
            for e in &m.def.body {
                scan_cane_uses_expr(prog, e, 0, &mut unbounded);
            }
        }
    }
    for ci in prog.consts.values().chain(prog.statics.values()) {
        scan_cane_uses_expr(prog, &ci.value, 0, &mut unbounded);
    }
    for c in prog.contracts.values() {
        for m in &c.methods {
            for e in &m.body {
                scan_cane_uses_expr(prog, e, 0, &mut unbounded);
            }
        }
    }

    let mut accum: HashMap<String, Vec<Option<Iv>>> = HashMap::new();
    let mut queue: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut queued: HashSet<String> = HashSet::new();
    let enqueue = |canon: &str, queue: &mut std::collections::VecDeque<String>, queued: &mut HashSet<String>| {
        if queued.insert(canon.to_string()) {
            queue.push_back(canon.to_string());
        }
    };

    // Seed: entry, all unbounded canes, and all impl/const bodies (fixed full param ranges).
    if let Some(entry) = &prog.entry {
        if prog.canes.get(entry).map(|c| !c.is_extern).unwrap_or(false) {
            enqueue(entry, &mut queue, &mut queued);
        }
    }
    let mut canons: Vec<String> = prog.canes.keys().cloned().collect();
    canons.sort();
    for canon in &canons {
        let info = &prog.canes[canon];
        if info.is_extern {
            continue;
        }
        if unbounded.contains(canon) {
            enqueue(canon, &mut queue, &mut queued);
        }
    }

    let mut failed = false;
    let mut steps = 0usize;
    let process_calls = |prog: &ProgramInfo,
                         accum: &mut HashMap<String, Vec<Option<Iv>>>,
                         queue: &mut std::collections::VecDeque<String>,
                         queued: &mut HashSet<String>,
                         calls: HashMap<String, Vec<Option<Iv>>>| {
        for (target, ivs) in calls {
            let tinfo = match prog.canes.get(&target) {
                Some(t) => t,
                None => continue,
            };
            if tinfo.is_extern || unbounded.contains(&target) {
                continue;
            }
            let entry = accum.entry(target.clone()).or_insert_with(|| vec![None; tinfo.sig.params.len()]);
            if entry.len() != tinfo.sig.params.len() {
                entry.resize(tinfo.sig.params.len(), None);
            }
            let mut changed = false;
            for i in 0..entry.len() {
                let iv = match ivs.get(i).copied().flatten() {
                    Some(iv) => iv,
                    None => {
                        let ty = prog.resolve_ty(&tinfo.sig.params.get(i).map(|p| p.ty.clone()).unwrap_or(Ty::Error));
                        match type_iv(&ty) {
                            Some(full) => full,
                            None => continue,
                        }
                    }
                };
                let new = match entry[i] {
                    Some(old) => join(old, iv),
                    None => iv,
                };
                if entry[i] != Some(new) {
                    entry[i] = Some(new);
                    changed = true;
                }
            }
            if changed && queued.insert(target.clone()) {
                queue.push_back(target.clone());
            }
        }
    };

    // Analyze fixed-parameter bodies once first.
    for imp in &prog.impls {
        for m in imp.methods.values() {
            let params: Vec<(String, Ty)> = m
                .sig
                .params
                .iter()
                .map(|p| (p.name.clone(), prog.resolve_ty(&p.ty)))
                .collect();
            let ivs = vec![None; params.len()];
            let res = run_body(prog, &m.def.body, &params, &ivs, false, true, None);
            process_calls(prog, &mut accum, &mut queue, &mut queued, res.call_bounds);
        }
    }
    for c in prog.contracts.values() {
        for m in &c.methods {
            let params: Vec<(String, Ty)> = m
                .sig
                .params
                .iter()
                .map(|p| (p.name.clone(), prog.resolve_ty(&p.ty)))
                .collect();
            let ivs = vec![None; params.len()];
            let res = run_body(prog, &m.body, &params, &ivs, false, true, None);
            process_calls(prog, &mut accum, &mut queue, &mut queued, res.call_bounds);
        }
    }
    for ci in prog.consts.values().chain(prog.statics.values()) {
        let res = run_body(prog, std::slice::from_ref(&ci.value), &[], &[], false, true, None);
        process_calls(prog, &mut accum, &mut queue, &mut queued, res.call_bounds);
    }

    while let Some(f) = queue.pop_front() {
        queued.remove(&f);
        steps += 1;
        if steps > 20000 {
            failed = true;
            break;
        }
        let info = match prog.canes.get(&f) {
            Some(i) => i,
            None => continue,
        };
        if info.is_extern {
            continue;
        }
        let params: Vec<(String, Ty)> = info
            .sig
            .params
            .iter()
            .map(|p| (p.name.clone(), prog.resolve_ty(&p.ty)))
            .collect();
        let ivs: Vec<Option<Iv>> = if unbounded.contains(&f) {
            vec![None; params.len()]
        } else {
            let cur = accum.get(&f).cloned().unwrap_or_else(|| vec![None; params.len()]);
            (0..params.len()).map(|i| cur.get(i).copied().flatten()).collect()
        };
        let res = run_body(prog, &info.def.body, &params, &ivs, false, true, None);
        process_calls(prog, &mut accum, &mut queue, &mut queued, res.call_bounds);
    }

    let mut param_bounds: HashMap<String, Vec<Iv>> = HashMap::new();
    if !failed {
        for (canon, ivs) in &accum {
            let info = match prog.canes.get(canon) {
                Some(i) => i,
                None => continue,
            };
            if unbounded.contains(canon) || info.is_extern {
                continue;
            }
            let mut out = Vec::new();
            let mut ok = true;
            for (i, p) in info.sig.params.iter().enumerate() {
                let ty = prog.resolve_ty(&p.ty);
                match ivs.get(i).copied().flatten() {
                    Some(iv) if fits(clamp(iv, &ty), &ty) => out.push(clamp(iv, &ty)),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && out.len() == info.sig.params.len() {
                param_bounds.insert(canon.clone(), out);
            }
        }
    }

    // Precompute return-value summaries for simple single-parameter recursive canes
    // with a small bounded input range.
    let mut summaries: HashMap<(String, i128), Iv> = HashMap::new();
    for canon in &canons {
        let info = match prog.canes.get(canon) {
            Some(i) => i,
            None => continue,
        };
        if info.is_extern || !info.type_params.is_empty() || info.sig.params.len() != 1 {
            continue;
        }
        if unbounded.contains(canon) {
            continue;
        }
        if !is_simple_summary_body(&info.def.body) {
            continue;
        }
        let pty = prog.resolve_ty(&info.sig.params[0].ty);
        let tb = match type_iv(&pty) {
            Some(t) => t,
            None => continue,
        };
        let rty = prog.resolve_ty(&info.sig.ret);
        if type_iv(&rty).is_none() {
            continue;
        }
        let hi = match param_bounds.get(canon).and_then(|v| v.first()).copied() {
            Some(iv) => iv.hi.min(tb.hi),
            None => continue,
        };
        if hi < tb.lo || hi - tb.lo > 256 {
            continue;
        }
        let params = vec![(info.sig.params[0].name.clone(), pty.clone())];
        for k in tb.lo..=hi {
            let ivs = vec![Some(Iv { lo: tb.lo, hi: k })];
            let res = run_body(prog, &info.def.body, &params, &ivs, false, false, Some(&summaries));
            if let Some(iv) = res.ret {
                let clamped = clamp(iv, &rty);
                summaries.insert((canon.clone(), k), clamped);
            } else {
                break;
            }
        }
    }

    // Final pass: record proven-safe arithmetic in all canes.
    let mut safe = HashSet::new();
    for canon in &canons {
        let info = match prog.canes.get(canon) {
            Some(i) => i,
            None => continue,
        };
        if info.is_extern {
            continue;
        }
        let params: Vec<(String, Ty)> = info
            .sig
            .params
            .iter()
            .map(|p| (p.name.clone(), prog.resolve_ty(&p.ty)))
            .collect();
        let ivs: Vec<Option<Iv>> = if unbounded.contains(canon) {
            vec![None; params.len()]
        } else {
            match param_bounds.get(canon) {
                Some(v) => v.iter().map(|iv| Some(*iv)).collect(),
                None => vec![None; params.len()],
            }
        };
        let res = run_body(prog, &info.def.body, &params, &ivs, true, false, Some(&summaries));
        safe.extend(res.safe);
    }
    let _ = enqueue;
    safe
}

fn square_var(prog: &ProgramInfo, e: &Expr) -> Option<String> {
    if let ExprKind::Call(callee, args) = &e.kind {
        if args.len() == 2 && builtin_name(prog, e, callee).as_deref() == Some("*") {
            if let (ExprKind::Var(a), ExprKind::Var(b)) = (&args[0].kind, &args[1].kind) {
                if a == b {
                    return Some(a.clone());
                }
            }
        }
    }
    None
}

fn isqrt(n: i128) -> i128 {
    if n < 0 {
        return -1;
    }
    let mut lo: i128 = 0;
    let mut hi: i128 = 1i128 << 64;
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if mid == 0 || mid <= n / mid {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

fn var_only_monotone(body: &[Expr], var: &str) -> bool {
    fn walk(e: &Expr, var: &str, in_nested_loop: bool, ok: &mut bool) {
        match &e.kind {
            ExprKind::Put { object, field: None, value } if object == var => {
                if in_nested_loop {
                    *ok = false;
                    return;
                }
                let is_mono = match &value.kind {
                    ExprKind::Call(callee, args) if args.len() == 2 => {
                        let name = match &callee.kind {
                            ExprKind::Var(n) => n.as_str(),
                            _ => "",
                        };
                        let self_left = matches!(&args[0].kind, ExprKind::Var(v) if v == var);
                        matches!(name, "+" | "-") && self_left
                    }
                    _ => false,
                };
                if !is_mono {
                    *ok = false;
                }
            }
            ExprKind::Put { value, .. } | ExprKind::Let { value, .. } => {
                walk(value, var, in_nested_loop, ok)
            }
            ExprKind::Call(c, args) => {
                walk(c, var, in_nested_loop, ok);
                for a in args {
                    walk(a, var, in_nested_loop, ok);
                }
            }
            ExprKind::Get { object, .. } => walk(object, var, in_nested_loop, ok),
            ExprKind::If { cond, then_branch, else_branch } => {
                walk(cond, var, in_nested_loop, ok);
                walk(then_branch, var, in_nested_loop, ok);
                walk(else_branch, var, in_nested_loop, ok);
            }
            ExprKind::Do(b) | ExprKind::Unsafe(b) => {
                for x in b {
                    walk(x, var, in_nested_loop, ok);
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                walk(scrutinee, var, in_nested_loop, ok);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        walk(g, var, in_nested_loop, ok);
                    }
                    for x in &arm.body {
                        walk(x, var, in_nested_loop, ok);
                    }
                }
            }
            ExprKind::While { cond, body } => {
                walk(cond, var, true, ok);
                for x in body {
                    walk(x, var, true, ok);
                }
            }
            ExprKind::Loop { body } => {
                for x in body {
                    walk(x, var, true, ok);
                }
            }
            ExprKind::For { iter, body, .. } => {
                walk(iter, var, true, ok);
                for x in body {
                    walk(x, var, true, ok);
                }
            }
            ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Try(v) | ExprKind::Spawn(v) | ExprKind::Await(v) => {
                walk(v, var, in_nested_loop, ok)
            }
            _ => {}
        }
    }
    let mut ok = true;
    for e in body {
        walk(e, var, false, &mut ok);
        if !ok {
            return false;
        }
    }
    ok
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
