//! Territory / ownership / view checker: moves, edit exclusivity, view escapes,
//! stored view lifetimes, region schemes, and task Transfer/Share rules.

use crate::ast::*;
use crate::check::*;
use crate::sexpr::Span;
use crate::ty::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct BVar {
    id: u32,
    name: String,
    ty: Ty,
    mutable: bool,
    mode: Mode,
    is_param: bool,
    param_index: Option<usize>,
    is_ref: bool,
    edit_ref: bool,
    deps: HashSet<u32>,
    moved: bool,
    moved_into: String,
    depth: usize,
    live_until: Option<usize>,
    holds_views: bool,
}

#[derive(Clone)]
struct Val {
    ty: Ty,
    is_ref: bool,
    edit_ref: bool,
    roots: HashSet<u32>,
    holds_views: bool,
}

impl Default for Val {
    fn default() -> Self {
        Val { ty: Ty::Unit, is_ref: false, edit_ref: false, roots: HashSet::new(), holds_views: false }
    }
}

#[derive(Clone)]
struct Frame {
    vars: HashMap<String, BVar>,
    depth: usize,
}

#[derive(Clone, Default)]
struct MovedState {
    // Binding id -> description of where it was moved (for diagnostics).
    moved: HashMap<u32, String>,
}

impl MovedState {
    fn merge(&mut self, other: &MovedState) {
        for (id, into) in &other.moved {
            match self.moved.get(id) {
                Some(existing) if !existing.is_empty() => {}
                _ => {
                    self.moved.insert(*id, into.clone());
                }
            }
        }
    }
    fn same_ids(&self, other: &MovedState) -> bool {
        self.moved.len() == other.moved.len()
            && self.moved.keys().all(|id| other.moved.contains_key(id))
    }
}

#[derive(Clone)]
struct LoopCtx {
    carried: HashSet<u32>,
    breaks: Vec<MovedState>,
    continues: Vec<MovedState>,
}

struct LoopProbe {
    cond_after: Option<MovedState>,
    fallthrough: Option<MovedState>,
    continues: Vec<MovedState>,
    breaks: Vec<MovedState>,
}

enum LoopKind<'a> {
    While(&'a Expr),
    Forever,
    For(&'a Pattern),
}

struct Bc<'a> {
    prog: &'a ProgramInfo,
    file: String,
    scopes: Vec<Frame>,
    next_id: u32,
    errors: Vec<Diagnostic>,
    cur_ret: Ty,
    ret_origins: HashSet<u32>,
    param_ids: Vec<u32>,
    param_modes: Vec<Mode>,
    param_names: Vec<String>,
    param_indices: HashMap<u32, usize>,
    root_names: HashMap<u32, String>,
    cur_cane: Option<String>,
    regions: HashMap<String, Vec<usize>>,
    unsafe_depth: u32,
    lambda_depth: usize,
    collect_errors: bool,
    loop_ctx: Vec<LoopCtx>,
}

fn ty_contains_view(prog: &ProgramInfo, ty: &Ty) -> bool {
    fn rec(prog: &ProgramInfo, ty: &Ty, seen: &mut HashSet<String>) -> bool {
        let r = prog.resolve_ty(ty);
        match &r {
            Ty::View(_) | Ty::Edit(_) => true,
            Ty::Named(c, args) => {
                if matches!(
                    c.as_str(),
                    "Prelude.List"
                        | "Prelude.Box"
                        | "Prelude.Array"
                        | "Prelude.Map"
                        | "Prelude.Set"
                        | "Prelude.Deque"
                        | "Prelude.Rc"
                        | "Prelude.Arc"
                        | "Prelude.Weak"
                        | "Prelude.Cell"
                        | "Prelude.RefCell"
                        | "Prelude.Arena"
                ) {
                    return args.iter().any(|a| rec(prog, a, seen));
                }
                if !seen.insert(c.clone()) {
                    return false;
                }
                if let Some(bp) = prog.blueprints.get(c) {
                    let mut map = HashMap::new();
                    for (i, tp) in bp.type_params.iter().enumerate() {
                        map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
                    }
                    match &bp.kind {
                        BlueprintKindInfo::Record(fs) => {
                            fs.iter().any(|f| rec(prog, &subst_ty(&f.ty, &map), seen))
                        }
                        BlueprintKindInfo::Choice(cs) => cs
                            .iter()
                            .any(|case| case.fields.iter().any(|f| rec(prog, &subst_ty(&f.ty, &map), seen))),
                    }
                } else {
                    false
                }
            }
            Ty::Cane(_, _) => true,
            Ty::Task(t) => rec(prog, t, seen),
            _ => false,
        }
    }
    rec(prog, ty, &mut HashSet::new())
}

fn ty_is_copy(prog: &ProgramInfo, ty: &Ty) -> bool {
    let t = ty.deref();
    if t.is_copy() {
        return true;
    }
    match t {
        Ty::Named(c, _) if is_simd_canon(c) => true,
        Ty::Named(c, _) => prog.blueprints.get(c).map(|b| b.is_copy).unwrap_or(false),
        _ => false,
    }
}

fn borrow_pass(prog: &ProgramInfo, collect_errors: bool) -> (HashMap<String, Vec<usize>>, Vec<Diagnostic>) {
    let mut bc_regions: HashMap<String, Vec<usize>> = HashMap::new();
    let mut diags: Vec<Diagnostic> = Vec::new();
    // canes in deterministic order
    let mut canes: Vec<CaneInfo> = prog.canes.values().cloned().collect();
    canes.sort_by(|a, b| a.canon.cmp(&b.canon));
    for c in &canes {
        if c.is_extern {
            continue;
        }
        let fi = *prog.file_of_set.get(&c.set).unwrap_or(&0);
        let file = prog.contexts.get(fi).map(|x| x.file.clone()).unwrap_or_default();
        let mut bc = Bc {
            prog,
            file,
            scopes: Vec::new(),
            next_id: 1,
            errors: Vec::new(),
            cur_ret: c.sig.ret.clone(),
            ret_origins: HashSet::new(),
            param_ids: Vec::new(),
            param_modes: Vec::new(),
            param_names: Vec::new(),
            param_indices: HashMap::new(),
            root_names: HashMap::new(),
            cur_cane: Some(c.canon.clone()),
            regions: HashMap::new(),
            unsafe_depth: 0,
            lambda_depth: 0,
            collect_errors,
            loop_ctx: Vec::new(),
        };
        bc.check_function(&c.sig, &c.def.body, c.def.is_unsafe);
        if let Some(r) = bc.regions.remove(&c.canon) {
            let mut r = r;
            r.sort();
            r.dedup();
            bc_regions.insert(c.canon.clone(), r);
        }
        diags.extend(bc.errors);
    }
    // impl methods
    let impls = prog.impls.clone();
    for (ii, imp) in impls.iter().enumerate() {
        let fi = *prog.file_of_set.get(&imp.set).unwrap_or(&0);
        let file = prog.contexts.get(fi).map(|x| x.file.clone()).unwrap_or_default();
        let mut names: Vec<String> = imp.methods.keys().cloned().collect();
        names.sort();
        for mname in names {
            let m = &imp.methods[&mname];
            let sig = m.sig.clone();
            let key = format!("impl#{}#{}", ii, mname);
            let mut bc = Bc {
                prog,
                file: file.clone(),
                scopes: Vec::new(),
                next_id: 1,
                errors: Vec::new(),
                cur_ret: sig.ret.clone(),
                ret_origins: HashSet::new(),
                param_ids: Vec::new(),
                param_modes: Vec::new(),
                param_names: Vec::new(),
                param_indices: HashMap::new(),
                root_names: HashMap::new(),
                cur_cane: Some(key.clone()),
                regions: HashMap::new(),
                unsafe_depth: 0,
                lambda_depth: 0,
                collect_errors,
                loop_ctx: Vec::new(),
            };
            bc.check_function(&sig, &m.def.body, m.def.is_unsafe);
            if let Some(r) = bc.regions.remove(&key) {
                let mut r = r;
                r.sort();
                r.dedup();
                bc_regions.insert(key, r);
            }
            diags.extend(bc.errors);
        }
    }
    // tests
    let tests = prog.tests.clone();
    for t in &tests {
        let mut bc = Bc {
            prog,
            file: t.file.clone(),
            scopes: Vec::new(),
            next_id: 1,
            errors: Vec::new(),
            cur_ret: Ty::Unit,
            ret_origins: HashSet::new(),
            param_ids: Vec::new(),
            param_modes: Vec::new(),
            param_names: Vec::new(),
            param_indices: HashMap::new(),
            root_names: HashMap::new(),
            cur_cane: None,
            regions: HashMap::new(),
            unsafe_depth: 0,
            lambda_depth: 0,
            collect_errors,
            loop_ctx: Vec::new(),
        };
        bc.push_scope();
        bc.check_body(&t.body);
        bc.pop_scope();
        diags.extend(bc.errors);
    }
    (bc_regions, diags)
}

pub fn check(prog: &mut ProgramInfo) {
    // Solve hidden region schemes across all sets to a fixed point. Each pass
    // only overwrites schemes from the previous pass, so over-approximations
    // from unresolved calls shrink as callee schemes become precise.
    let mut prev: Option<HashMap<String, Vec<usize>>> = None;
    for _ in 0..64 {
        let (regions, _) = borrow_pass(prog, false);
        if prev.as_ref() == Some(&regions) {
            break;
        }
        prog.regions = regions.clone();
        prev = Some(regions);
    }
    let (regions, diags) = borrow_pass(prog, true);
    prog.regions = regions;
    for ci in prog.canes.values_mut() {
        if let Some(deps) = prog.regions.get(&ci.canon) {
            ci.view_deps = deps.clone();
        }
    }
    prog.diagnostics.extend(diags);
}

impl<'a> Bc<'a> {
    fn err(&mut self, span: Span, code: &'static str, msg: impl Into<String>) {
        if !self.collect_errors {
            return;
        }
        self.errors.push(Diagnostic {
            file: self.file.clone(),
            line: span.line,
            col: span.col,
            level: Level::Error,
            message: msg.into(),
            code: Some(code),
        });
    }

    fn push_scope(&mut self) {
        let depth = self.scopes.len() + 1;
        self.scopes.push(Frame { vars: HashMap::new(), depth });
    }
    fn pop_scope(&mut self) {
        self.scopes.pop();
    }
    fn depth(&self) -> usize {
        self.scopes.len()
    }

    fn lookup(&self, name: &str) -> Option<&BVar> {
        for f in self.scopes.iter().rev() {
            if let Some(v) = f.vars.get(name) {
                return Some(v);
            }
        }
        None
    }
    fn lookup_mut(&mut self, name: &str) -> Option<&mut BVar> {
        for f in self.scopes.iter_mut().rev() {
            if f.vars.contains_key(name) {
                return f.vars.get_mut(name);
            }
        }
        None
    }
    fn lookup_id(&self, id: u32) -> Option<&BVar> {
        for f in self.scopes.iter().rev() {
            for v in f.vars.values() {
                if v.id == id {
                    return Some(v);
                }
            }
        }
        None
    }
    fn declare(&mut self, mut b: BVar) {
        self.root_names.insert(b.id, b.name.clone());
        if let Some(f) = self.scopes.last_mut() {
            f.vars.insert(b.name.clone(), b);
        }
    }

    fn fresh_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn snapshot_moved(&self, ids: &HashSet<u32>) -> MovedState {
        moved_from_frames(&self.scopes, ids)
    }

    fn record_loop_exit(&mut self, is_continue: bool) {
        let carried = match self.loop_ctx.last() {
            Some(ctx) => ctx.carried.clone(),
            None => return,
        };
        let state = self.snapshot_moved(&carried);
        if let Some(ctx) = self.loop_ctx.last_mut() {
            if is_continue {
                ctx.continues.push(state);
            } else {
                ctx.breaks.push(state);
            }
        }
    }

    fn declare_for_bindings(&mut self, pattern: &Pattern) {
        let mut names = Vec::new();
        pattern.bound_names(&mut names);
        for n in names {
            let id = self.fresh_id();
            let depth = self.depth();
            self.declare(BVar {
                id,
                name: n,
                ty: Ty::Error,
                mutable: false,
                mode: Mode::Take,
                is_param: false,
                param_index: None,
                is_ref: false,
                edit_ref: false,
                deps: HashSet::new(),
                moved: false,
                moved_into: String::new(),
                depth,
                live_until: None,
                holds_views: false,
            });
        }
    }

    fn run_loop_iteration(
        &mut self,
        kind: &LoopKind<'_>,
        body: &[Expr],
        base: &[Frame],
        carried: &HashSet<u32>,
        head: &MovedState,
        report: bool,
    ) -> LoopProbe {
        let prev_collect = self.collect_errors;
        let saved_regions = if report { None } else { Some(self.regions.clone()) };
        let saved_ret_origins = if report { None } else { Some(self.ret_origins.clone()) };
        let saved_next_id = self.next_id;
        if !report {
            self.collect_errors = false;
        }
        self.scopes = scopes_with_moved(base, head);
        self.loop_ctx.push(LoopCtx {
            carried: carried.clone(),
            breaks: Vec::new(),
            continues: Vec::new(),
        });
        let mut cond_after = None;
        if let LoopKind::While(cond) = kind {
            self.check_expr(cond, &[], Mode::View);
            cond_after = Some(self.snapshot_moved(carried));
        }
        self.push_scope();
        if let LoopKind::For(pattern) = kind {
            self.declare_for_bindings(pattern);
        }
        self.check_body(body);
        let falls_through = body_falls_through(self.prog, body);
        let fallthrough = if falls_through {
            Some(self.snapshot_moved(carried))
        } else {
            None
        };
        self.pop_scope();
        let ctx = self.loop_ctx.pop().expect("loop context");
        if !report {
            self.collect_errors = prev_collect;
            if let Some(r) = saved_regions {
                self.regions = r;
            }
            if let Some(r) = saved_ret_origins {
                self.ret_origins = r;
            }
            self.next_id = saved_next_id;
        }
        LoopProbe {
            cond_after,
            fallthrough,
            continues: ctx.continues,
            breaks: ctx.breaks,
        }
    }

    fn check_loop(&mut self, kind: LoopKind<'_>, body: &[Expr]) {
        // Repeated-iteration move-state fixed point: moves carried around the
        // backedge (body fallthrough and continue paths) are merged into the
        // loop-head state until stable. Break paths flow to the after-loop
        // state; while/for also keep entry and condition-exit states.
        let base = self.scopes.clone();
        let carried = frame_ids(&base);
        let base_moved = moved_from_frames(&base, &carried);
        let mut head = base_moved.clone();
        for _ in 0..64 {
            let probe = self.run_loop_iteration(&kind, body, &base, &carried, &head, false);
            let mut next = head.clone();
            if let Some(f) = &probe.fallthrough {
                next.merge(f);
            }
            for k in &probe.continues {
                next.merge(k);
            }
            let stable = next.same_ids(&head);
            head = next;
            if stable {
                break;
            }
        }
        let final_probe = self.run_loop_iteration(&kind, body, &base, &carried, &head, true);
        let mut exit = MovedState::default();
        match &kind {
            LoopKind::Forever => {
                for b in &final_probe.breaks {
                    exit.merge(b);
                }
            }
            LoopKind::While(_) | LoopKind::For(_) => {
                exit.merge(&base_moved);
                if let Some(c) = &final_probe.cond_after {
                    exit.merge(c);
                }
                if let Some(f) = &final_probe.fallthrough {
                    exit.merge(f);
                }
                for k in &final_probe.continues {
                    exit.merge(k);
                }
                for b in &final_probe.breaks {
                    exit.merge(b);
                }
            }
        }
        self.scopes = scopes_with_moved(&base, &exit);
    }

    fn check_function(&mut self, sig: &FnSig, body: &[Expr], is_unsafe: bool) {
        self.push_scope();
        for (i, p) in sig.params.iter().enumerate() {
            let id = self.fresh_id();
            self.param_ids.push(id);
            self.param_modes.push(p.mode);
            self.param_names.push(p.name.clone());
            self.param_indices.insert(id, i);
            let eff_ty = match p.mode {
                Mode::View => {
                    if ty_is_copy(self.prog, &p.ty) {
                        p.ty.clone()
                    } else {
                        Ty::View(Box::new(p.ty.clone()))
                    }
                }
                Mode::Edit => Ty::Edit(Box::new(p.ty.clone())),
                Mode::Take => p.ty.clone(),
            };
            let is_ref = p.mode == Mode::View && !ty_is_copy(self.prog, &p.ty)
                || p.mode == Mode::Edit;
            let mut deps = HashSet::new();
            deps.insert(id);
            self.declare(BVar {
                id,
                name: p.name.clone(),
                ty: eff_ty,
                mutable: p.mode == Mode::Edit,
                mode: p.mode,
                is_param: true,
                param_index: Some(i),
                is_ref,
                edit_ref: p.mode == Mode::Edit,
                deps,
                moved: false,
                moved_into: String::new(),
                depth: 1,
                live_until: None,
                holds_views: false,
            });
        }
        if is_unsafe {
            self.unsafe_depth += 1;
        }
        let body_val = self.check_body(body);
        let ret_ty = self.prog.resolve_ty(&sig.ret);
        let direct_view = matches!(ret_ty, Ty::View(_) | Ty::Edit(_));
        let contains_view = ty_contains_view(self.prog, &ret_ty);
        if direct_view || contains_view || body_val.holds_views {
            let mut roots = body_val.roots.clone();
            if roots.is_empty() && (direct_view || contains_view || body_val.holds_views) {
                if let Some(last) = body.last() {
                    roots = self.roots_of_expr(last, &body_val);
                }
            }
            if (!roots.is_empty() || direct_view) && !(body_val.ty.is_never() && roots.is_empty()) {
                self.check_view_escape(last_span(body), &roots);
                self.ret_origins.extend(roots);
            }
        }
        if is_unsafe {
            self.unsafe_depth -= 1;
        }
        self.pop_scope();
    }

    fn check_body(&mut self, body: &[Expr]) -> Val {
        let last = body.len().saturating_sub(1);
        let mut last_val = Val { ty: Ty::Unit, ..Default::default() };
        for (i, e) in body.iter().enumerate() {
            // expire stored view bindings whose last use was before this form index
            self.expire_refs(body, i);
            let is_last = i == body.len().saturating_sub(1);
            match &e.kind {
                ExprKind::Let { mutable, name, ty: declared_ty, value } => {
                    let declared_any = matches!(declared_ty, Some(TypeExpr::Any(_, _)));
                    let v = self.check_expr_single(value, body, i, if declared_any { Mode::View } else { Mode::Take });
                    let ty = self.prog.resolve_ty(&self.prog.expr_type(value.id));
                    let is_ref = if declared_any { false } else { v.is_ref || matches!(ty, Ty::View(_) | Ty::Edit(_)) };
                    let edit_ref = if declared_any { false } else { v.edit_ref || matches!(ty, Ty::Edit(_)) };
                    let holds_views = !is_ref
                        && !declared_any
                        && (v.holds_views || (!v.roots.is_empty() && ty_contains_view(self.prog, &ty)));
                    let id = self.fresh_id();
                    let mut binding_ty = ty.clone();
                    if let Some(TypeExpr::Any(c, _args)) = declared_ty {
                        binding_ty = Ty::Any(c.clone(), vec![]);
                    } else if is_ref && !matches!(ty, Ty::View(_) | Ty::Edit(_)) {
                        if edit_ref {
                            binding_ty = Ty::Edit(Box::new(ty.clone()));
                        } else {
                            binding_ty = Ty::View(Box::new(ty.clone()));
                        }
                    }
                    let depth = self.depth();
                    if is_ref || holds_views {
                        for dep in &v.roots {
                            if let Some(owner) = self.lookup_id(*dep) {
                                if owner.depth > depth {
                                    let oname = owner.name.clone();
                                    self.err(
                                        e.span,
                                        "escape",
                                        format!("`{}` points into `{}`, which is destroyed at the end of this block", name, oname),
                                    );
                                }
                            }
                        }
                    }
                    let live_until = last_use_in_body(body, name, i);
                    self.declare(BVar {
                        id,
                        name: name.clone(),
                        ty: binding_ty,
                        mutable: *mutable,
                        mode: Mode::Take,
                        is_param: false,
                        param_index: None,
                        is_ref,
                        edit_ref,
                        deps: if is_ref || holds_views { v.roots.clone() } else { HashSet::new() },
                        moved: false,
                        moved_into: String::new(),
                        depth,
                        live_until,
                        holds_views,
                    });
                    if is_last {
                        last_val = Val { ty: Ty::Unit, ..Default::default() };
                    }
                }
                _ => {
                    let v = self.check_expr_single(e, body, i, Mode::View);
                    if is_last {
                        let _ = last;
                        last_val = v;
                    }
                }
            }
        }
        last_val
    }

    fn expire_refs(&mut self, body: &[Expr], i: usize) {
        // A stored view binding is live while later forms still mention it.
        for f in self.scopes.iter_mut() {
            for v in f.vars.values_mut() {
                if (v.is_ref || v.holds_views) && !v.is_param {
                    if let Some(u) = v.live_until {
                        if u < i {
                            v.live_until = Some(0); // mark dead
                        }
                    }
                }
            }
        }
    }

    fn ref_is_live(&self, v: &BVar) -> bool {
        if !(v.is_ref || v.holds_views) {
            return false;
        }
        if v.is_param {
            return true;
        }
        match v.live_until {
            Some(u) if u == 0 => false,
            Some(_) => true,
            None => false,
        }
    }

    fn conflict_check(&mut self, span: Span, owner_id: u32, owner_name: &str, action: &str, editing: bool) {
        let mut conflict: Option<String> = None;
        for f in &self.scopes {
            for v in f.vars.values() {
                if v.id == owner_id {
                    continue;
                }
                if !self.ref_is_live(v) || !v.deps.contains(&owner_id) {
                    continue;
                }
                if editing || v.edit_ref {
                    conflict = Some(v.name.clone());
                    break;
                }
            }
            if conflict.is_some() {
                break;
            }
        }
        if let Some(cname) = conflict {
            self.err(
                span,
                "borrow",
                format!("`{}` cannot be {} while `{}` is still using a view of it", owner_name, action, cname),
            );
        }
    }

    fn active_edit_refs_on(&self, owner_id: u32, except_id: Option<u32>) -> Option<String> {
        for f in &self.scopes {
            for v in f.vars.values() {
                if Some(v.id) == except_id {
                    continue;
                }
                if self.ref_is_live(v) && v.edit_ref && v.deps.contains(&owner_id) {
                    return Some(v.name.clone());
                }
            }
        }
        None
    }

    fn place_root(&self, e: &Expr) -> Option<(u32, String)> {
        match &e.kind {
            ExprKind::Var(name) => {
                let b = self.lookup(name)?;
                if b.is_ref {
                    // root through the view's dependencies (choose first)
                    let dep = b.deps.iter().next().copied()?;
                    let ob = self.lookup_id(dep)?;
                    Some((ob.id, ob.name.clone()))
                } else {
                    Some((b.id, b.name.clone()))
                }
            }
            ExprKind::Get { object, .. } => self.place_root(object),
            _ => None,
        }
    }

    fn roots_of_expr(&self, e: &Expr, val: &Val) -> HashSet<u32> {
        if val.is_ref || val.holds_views {
            return val.roots.clone();
        }
        match &e.kind {
            ExprKind::Var(name) => {
                if let Some(b) = self.lookup(name) {
                    if b.is_ref || b.holds_views {
                        if !b.deps.is_empty() {
                            return b.deps.clone();
                        }
                    }
                    let mut s = HashSet::new();
                    s.insert(b.id);
                    return s;
                }
                HashSet::new()
            }
            ExprKind::Get { object, .. } => {
                self.roots_of_expr(object, &Val { ty: Ty::Unit, ..Default::default() })
            }
            ExprKind::Do(body) | ExprKind::Unsafe(body) | ExprKind::Loop { body } => body
                .last()
                .map(|last| self.roots_of_expr(last, &Val { ty: Ty::Unit, ..Default::default() }))
                .unwrap_or_default(),
            ExprKind::If { then_branch, else_branch, .. } => {
                let mut roots = self.roots_of_expr(then_branch, &Val { ty: Ty::Unit, ..Default::default() });
                roots.extend(self.roots_of_expr(else_branch, &Val { ty: Ty::Unit, ..Default::default() }));
                roots
            }
            ExprKind::Match { arms, .. } => {
                let mut roots = HashSet::new();
                for arm in arms {
                    if let Some(last) = arm.body.last() {
                        roots.extend(self.roots_of_expr(last, &Val { ty: Ty::Unit, ..Default::default() }));
                    }
                }
                roots
            }
            ExprKind::Try(inner) => self.roots_of_expr(inner, &Val { ty: Ty::Unit, ..Default::default() }),
            _ => val.roots.clone(),
        }
    }

    fn check_expr_single(&mut self, e: &Expr, body: &[Expr], idx: usize, expected: Mode) -> Val {
        let saved = self.cur_body_ctx(body, idx);
        let _ = saved;
        self.check_expr(e, &[], expected)
    }

    fn cur_body_ctx(&self, _body: &[Expr], _idx: usize) -> usize {
        _idx
    }

    fn check_expr(&mut self, e: &Expr, _body: &[Expr], expected: Mode) -> Val {
        let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
        match &e.kind {
            ExprKind::Unit
            | ExprKind::Bool(_)
            | ExprKind::Int(_, _)
            | ExprKind::Float(_, _)
            | ExprKind::Char(_)
            | ExprKind::Text(_)
            | ExprKind::Bytes(_) => Val { ty, ..Default::default() },
            ExprKind::Var(name) => {
                let b = match self.lookup(name).cloned() {
                    Some(b) => b,
                    None => {
                        // const / static / cane value: not a place
                        return Val { ty, ..Default::default() };
                    }
                };
                if b.moved {
                    if b.moved_into.is_empty() {
                        self.err(e.span, "move", format!("`{}` was moved and cannot be used again here", name));
                    } else {
                        self.err(
                            e.span,
                            "move",
                            format!("`{}` was moved into {} and cannot be read here", name, b.moved_into),
                        );
                    }
                    return Val { ty, ..Default::default() };
                }
                if b.is_ref || b.holds_views {
                    // reading through a view or view-holding value: no exclusive edit may be live on the same owner
                    for dep in &b.deps {
                        if let Some(other) = self.active_edit_refs_on(*dep, Some(b.id)) {
                            self.err(
                                e.span,
                                "borrow",
                                format!("`{}` cannot be read while `{}` is editing it", name, other),
                            );
                        }
                    }
                    return Val {
                        ty,
                        is_ref: b.is_ref,
                        edit_ref: b.edit_ref,
                        roots: b.deps.clone(),
                        holds_views: b.holds_views,
                    };
                }
                if let Some(other) = self.active_edit_refs_on(b.id, None) {
                    self.err(
                        e.span,
                        "borrow",
                        format!("`{}` cannot be read while `{}` is editing it", name, other),
                    );
                }
                if expected == Mode::Take && !ty_is_copy(self.prog, &b.ty) && b.mode != Mode::View {
                    if let Some(v) = self.lookup_mut(name) {
                        v.moved = true;
                        v.moved_into = String::new();
                    }
                }
                Val { ty, ..Default::default() }
            }
            ExprKind::Let { name, value, ty, .. } => {
                // nested let in expression position (do blocks handle their own sequence)
                let declared_any = matches!(ty, Some(TypeExpr::Any(_, _)));
                let v = self.check_expr(value, &[], if declared_any { Mode::View } else { Mode::Take });
                let vty = self.prog.resolve_ty(&self.prog.expr_type(value.id));
                let is_ref = if declared_any { false } else { v.is_ref || matches!(vty, Ty::View(_) | Ty::Edit(_)) };
                let holds_views = !is_ref
                    && !declared_any
                    && (v.holds_views || (!v.roots.is_empty() && ty_contains_view(self.prog, &vty)));
                let id = self.fresh_id();
                let depth = self.depth();
                let binding_ty = match ty {
                    Some(TypeExpr::Any(c, _)) => Ty::Any(c.clone(), vec![]),
                    _ => vty.clone(),
                };
                self.declare(BVar {
                    id,
                    name: name.clone(),
                    ty: binding_ty,
                    mutable: matches!(e.kind, ExprKind::Let { mutable: true, .. }),
                    mode: Mode::Take,
                    is_param: false,
                    param_index: None,
                    is_ref,
                    edit_ref: if declared_any { false } else { matches!(vty, Ty::Edit(_)) || v.edit_ref },
                    deps: if is_ref || holds_views { v.roots } else { HashSet::new() },
                    moved: false,
                    moved_into: String::new(),
                    depth,
                    live_until: None,
                    holds_views,
                });
                Val { ty: Ty::Unit, ..Default::default() }
            }
            ExprKind::Put { object, field, value } => {
                let b = match self.lookup(object).cloned() {
                    Some(b) => b,
                    None => return Val { ty: Ty::Unit, ..Default::default() },
                };
                if !b.mutable {
                    self.err(e.span, "borrow", format!("`{}` is not mutable", object));
                }
                if b.is_ref && !b.edit_ref {
                    self.err(e.span, "borrow", format!("`{}` is a read-only view and cannot be written", object));
                }
                let root_id = if b.is_ref { b.deps.iter().next().copied().unwrap_or(b.id) } else { b.id };
                self.conflict_check(e.span, root_id, object, "edited", true);
                let field_ty = field
                    .as_deref()
                    .and_then(|f| self.field_type_of(&b.ty, f));
                let view_field = field_ty
                    .as_ref()
                    .map(|ft| ty_contains_view(self.prog, ft))
                    .unwrap_or(false);
                let v = self.check_expr(value, &[], if view_field { Mode::View } else { Mode::Take });
                if let Some(fname) = field.as_deref() {
                    if view_field || v.is_ref || v.holds_views {
                        let direct_view_field = field_ty
                            .as_ref()
                            .map(|ft| matches!(self.prog.resolve_ty(ft), Ty::View(_) | Ty::Edit(_)))
                            .unwrap_or(false);
                        let roots = self.view_roots_for(value, &v, view_field || v.is_ref || v.holds_views);
                        if direct_view_field {
                            self.validate_stored_view_roots(value.span, fname, &roots);
                        } else if !roots.is_empty() {
                            self.validate_stored_view_roots(value.span, fname, &roots);
                        }
                    }
                }
                if field.is_none() {
                    if let Some(vb) = self.lookup_mut(object) {
                        vb.moved = false;
                    }
                }
                Val { ty: Ty::Unit, ..Default::default() }
            }
            ExprKind::Get { object, field: _ } => {
                let v = self.check_expr(object, &[], Mode::View);
                let result_has_view = ty_contains_view(self.prog, &ty);
                if !result_has_view {
                    return Val { ty, ..Default::default() };
                }
                let dep_roots: HashSet<u32> = if v.is_ref || v.holds_views {
                    v.roots.clone()
                } else {
                    self.roots_of_expr(object, &Val { ty: Ty::Unit, ..Default::default() })
                };
                if matches!(ty, Ty::View(_) | Ty::Edit(_)) {
                    let edit_ref = matches!(ty, Ty::Edit(_));
                    Val {
                        ty,
                        is_ref: true,
                        edit_ref,
                        roots: dep_roots,
                        holds_views: false,
                    }
                } else {
                    Val { ty, is_ref: false, edit_ref: false, roots: dep_roots, holds_views: true }
                }
            }
            ExprKind::Call(callee, args) => self.check_call(e, callee, args),
            ExprKind::If { cond, then_branch, else_branch } => {
                self.check_expr(cond, &[], Mode::View);
                let scopes0 = self.scopes.clone();
                let t = self.check_expr(then_branch, &[], Mode::View);
                let then_state = self.scopes.clone();
                self.scopes = scopes0.clone();
                let f = self.check_expr(else_branch, &[], Mode::View);
                let else_state = self.scopes.clone();
                let tt = self.prog.resolve_ty(&self.prog.expr_type(then_branch.id));
                let et = self.prog.resolve_ty(&self.prog.expr_type(else_branch.id));
                if tt.is_never() {
                    self.scopes = else_state;
                } else if et.is_never() {
                    self.scopes = then_state;
                } else {
                    self.merge_states(&scopes0, &then_state, &else_state);
                }
                let mut roots = t.roots.clone();
                roots.extend(f.roots.iter().copied());
                Val {
                    ty,
                    is_ref: t.is_ref || f.is_ref,
                    edit_ref: t.edit_ref || f.edit_ref,
                    roots,
                    holds_views: t.holds_views || f.holds_views,
                }
            }
            ExprKind::Do(body) => {
                self.push_scope();
                let mut v = self.check_body(body);
                let cur_ret = self.prog.resolve_ty(&self.cur_ret);
                if v.roots.is_empty()
                    && !v.is_ref
                    && !v.holds_views
                    && (matches!(cur_ret, Ty::View(_) | Ty::Edit(_)) || ty_contains_view(self.prog, &cur_ret))
                {
                    if let Some(last) = body.last() {
                        v.roots = self.roots_of_expr(last, &v);
                    }
                }
                self.pop_scope();
                v
            }
            ExprKind::Unsafe(body) => {
                self.unsafe_depth += 1;
                self.push_scope();
                let mut v = self.check_body(body);
                let cur_ret = self.prog.resolve_ty(&self.cur_ret);
                if v.roots.is_empty()
                    && !v.is_ref
                    && !v.holds_views
                    && (matches!(cur_ret, Ty::View(_) | Ty::Edit(_)) || ty_contains_view(self.prog, &cur_ret))
                {
                    if let Some(last) = body.last() {
                        v.roots = self.roots_of_expr(last, &v);
                    }
                }
                self.pop_scope();
                self.unsafe_depth -= 1;
                v
            }
            ExprKind::Match { scrutinee, arms } => {
                self.check_expr(scrutinee, &[], Mode::View);
                let scopes0 = self.scopes.clone();
                let mut result_roots = HashSet::new();
                let mut any_ref = false;
                let mut any_edit = false;
                let mut any_holds = false;
                let mut merged = scopes0.clone();
                let mut first = true;
                for arm in arms {
                    self.scopes = scopes0.clone();
                    self.push_scope();
                    let mut names = Vec::new();
                    arm.pattern.bound_names(&mut names);
                    for n in names {
                        let id = self.fresh_id();
                        let depth = self.depth();
                        // visible from the arm body; use 0 live_until as plain owned binding
                        self.declare(BVar {
                            id,
                            name: n.clone(),
                            ty: Ty::Error,
                            mutable: false,
                            mode: Mode::Take,
                            is_param: false,
                            param_index: None,
                            is_ref: false,
                            edit_ref: false,
                            deps: HashSet::new(),
                            moved: false,
                            moved_into: String::new(),
                            depth,
                            live_until: None,
                            holds_views: false,
                        });
                    }
                    if let Some(g) = &arm.guard {
                        self.check_expr(g, &[], Mode::View);
                    }
                    let falls_through = body_falls_through(self.prog, &arm.body);
                    let v = self.check_body(&arm.body);
                    result_roots.extend(v.roots);
                    any_ref |= v.is_ref;
                    any_edit |= v.edit_ref;
                    any_holds |= v.holds_views;
                    self.pop_scope();
                    if falls_through {
                        if first {
                            merged = self.scopes.clone();
                            first = false;
                        } else {
                            for (i, sc) in self.scopes.iter().enumerate() {
                                if let Some(ms) = merged.get_mut(i) {
                                    for (k, v) in &sc.vars {
                                        if let Some(old) = ms.vars.get_mut(k) {
                                            if v.moved {
                                                old.moved = true;
                                                if old.moved_into.is_empty() {
                                                    old.moved_into = v.moved_into.clone();
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                self.scopes = merged;
                Val {
                    ty,
                    is_ref: any_ref,
                    edit_ref: any_edit,
                    roots: result_roots,
                    holds_views: any_holds,
                }
            }
            ExprKind::While { cond, body } => {
                self.check_loop(LoopKind::While(cond), body);
                Val { ty: Ty::Unit, ..Default::default() }
            }
            ExprKind::Loop { body } => {
                self.check_loop(LoopKind::Forever, body);
                Val { ty, ..Default::default() }
            }
            ExprKind::For { pattern, iter, body } => {
                self.check_expr(iter, &[], Mode::View);
                self.check_loop(LoopKind::For(pattern), body);
                Val { ty: Ty::Unit, ..Default::default() }
            }
            ExprKind::Break(v) => {
                if let Some(v) = v {
                    self.check_expr(v, &[], Mode::Take);
                }
                self.record_loop_exit(false);
                Val { ty: Ty::Never, ..Default::default() }
            }
            ExprKind::Continue => {
                self.record_loop_exit(true);
                Val { ty: Ty::Never, ..Default::default() }
            }
            ExprKind::Return(v) => {
                let ret = self.prog.resolve_ty(&self.cur_ret);
                let direct_view = matches!(ret, Ty::View(_) | Ty::Edit(_));
                let contains_view = ty_contains_view(self.prog, &ret);
                let in_lambda = self.lambda_depth > 0;
                if direct_view {
                    let val = if let Some(v) = v {
                        self.check_expr(v, &[], Mode::View)
                    } else {
                        Val { ty: Ty::Unit, ..Default::default() }
                    };
                    let roots = if val.roots.is_empty() {
                        if let Some(v) = v {
                            self.roots_of_expr(v, &val)
                        } else {
                            HashSet::new()
                        }
                    } else {
                        val.roots
                    };
                    if in_lambda {
                        self.check_lambda_view_escape(e.span, &ret, &roots);
                    } else {
                        self.check_view_escape(e.span, &roots);
                        self.ret_origins.extend(roots);
                    }
                } else if let Some(v) = v {
                    let val = self.check_expr(v, &[], Mode::Take);
                    if !in_lambda
                        && val.is_ref
                        && !ty_is_copy(self.prog, &ret)
                        && matches!(self.prog.resolve_ty(&self.prog.expr_type(v.id)), Ty::View(_))
                    {
                        self.err(e.span, "escape", "cannot return a view as an owned value");
                    }
                    if contains_view || val.holds_views {
                        let roots = if val.roots.is_empty() {
                            if val.is_ref || val.holds_views || contains_view {
                                self.roots_of_expr(v, &val)
                            } else {
                                HashSet::new()
                            }
                        } else {
                            val.roots.clone()
                        };
                        if !roots.is_empty() {
                            if in_lambda {
                                self.check_lambda_view_escape(e.span, &ret, &roots);
                            } else {
                                self.check_view_escape(e.span, &roots);
                                self.ret_origins.extend(roots);
                            }
                        }
                    }
                }
                Val { ty: Ty::Never, ..Default::default() }
            }
            ExprKind::Lambda { params, body, .. } => {
                // check closure body in a child scope; outer captured vars remain visible.
                // loop contexts are per-function: a break/continue inside a closure
                // must not be recorded on an enclosing loop's exits.
                let saved_loops = std::mem::take(&mut self.loop_ctx);
                let mut free = Vec::new();
                collect_vars(e, &mut HashSet::new(), &mut free);
                let mut captured_roots = HashSet::new();
                for name in free {
                    if let Some(b) = self.lookup(&name).cloned() {
                        if b.is_ref || b.holds_views {
                            captured_roots.extend(b.deps.iter().copied());
                        }
                    }
                }
                let lty = self.prog.expr_type(e.id);
                let (param_specs, lret) = match lty {
                    Ty::Cane(ps, r) => (ps, (*r).clone()),
                    _ => (Vec::new(), Ty::Error),
                };
                self.push_scope();
                for (i, p) in params.iter().enumerate() {
                    let (mode, inner) = param_specs
                        .get(i)
                        .cloned()
                        .unwrap_or((p.mode, Ty::Error));
                    let eff_ty = match mode {
                        Mode::View => {
                            if ty_is_copy(self.prog, &inner) {
                                inner.clone()
                            } else {
                                Ty::View(Box::new(inner.clone()))
                            }
                        }
                        Mode::Edit => Ty::Edit(Box::new(inner.clone())),
                        Mode::Take => inner.clone(),
                    };
                    let is_ref = (mode == Mode::View && !ty_is_copy(self.prog, &inner)) || mode == Mode::Edit;
                    let id = self.fresh_id();
                    let mut deps = HashSet::new();
                    deps.insert(id);
                    let depth = self.depth();
                    self.declare(BVar {
                        id,
                        name: p.name.clone(),
                        ty: eff_ty,
                        mutable: mode == Mode::Edit,
                        mode,
                        is_param: true,
                        param_index: None,
                        is_ref,
                        edit_ref: mode == Mode::Edit,
                        deps,
                        moved: false,
                        moved_into: String::new(),
                        depth,
                        live_until: None,
                        holds_views: false,
                    });
                }
                let saved_ret = std::mem::replace(&mut self.cur_ret, lret.clone());
                self.lambda_depth += 1;
                let body_val = self.check_body(body);
                let resolved_lret = self.prog.resolve_ty(&lret);
                let direct_view = matches!(resolved_lret, Ty::View(_) | Ty::Edit(_));
                let contains_view = ty_contains_view(self.prog, &resolved_lret);
                let mut roots = body_val.roots.clone();
                if roots.is_empty() && (direct_view || contains_view || body_val.holds_views) {
                    if let Some(last) = body.last() {
                        roots = self.roots_of_expr(last, &body_val);
                    }
                }
                if direct_view || contains_view || body_val.holds_views {
                    if (!roots.is_empty() || direct_view) && !(body_val.ty.is_never() && roots.is_empty()) {
                        self.check_lambda_view_escape(last_span(body), &resolved_lret, &roots);
                    }
                }
                self.lambda_depth -= 1;
                self.cur_ret = saved_ret;
                self.pop_scope();
                self.loop_ctx = saved_loops;
                Val {
                    ty: ty.clone(),
                    is_ref: false,
                    edit_ref: false,
                    roots: captured_roots.clone(),
                    holds_views: !captured_roots.is_empty(),
                }
            }
            ExprKind::Try(inner) => {
                let v = self.check_expr(inner, &[], Mode::View);
                v
            }
            ExprKind::Spawn(inner) => {
                self.check_spawn(e, inner);
                Val { ty, ..Default::default() }
            }
            ExprKind::Await(inner) => {
                self.check_expr(inner, &[], Mode::View);
                Val { ty, ..Default::default() }
            }
        }
    }

    fn view_roots_for(&self, e: &Expr, val: &Val, fallback: bool) -> HashSet<u32> {
        let mut roots = val.roots.clone();
        if roots.is_empty() && fallback {
            roots = self.roots_of_expr(e, val);
        }
        roots
    }

    fn field_type_of(&self, ty: &Ty, field: &str) -> Option<Ty> {
        let resolved = self.prog.resolve_ty(ty);
        let inner = resolved.deref();
        if let Ty::Named(canon, args) = inner {
            let bp = self.prog.blueprints.get(canon)?;
            let fields = match &bp.kind {
                BlueprintKindInfo::Record(fs) => fs,
                BlueprintKindInfo::Choice(_) => return None,
            };
            let f = fields.iter().find(|f| f.name == field)?;
            let mut map = HashMap::new();
            for (i, tp) in bp.type_params.iter().enumerate() {
                map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
            }
            Some(subst_ty(&f.ty, &map))
        } else {
            None
        }
    }

    fn validate_stored_view_roots(&mut self, span: Span, field: &str, roots: &HashSet<u32>) {
        if roots.is_empty() {
            self.err(
                span,
                "escape",
                format!("stored view in field `{}` must point into a view or edit parameter", field),
            );
            return;
        }
        let mut ordered: Vec<u32> = roots.iter().copied().collect();
        ordered.sort_unstable();
        for r in ordered {
            if let Some(b) = self.lookup_id(r) {
                if b.is_param && matches!(b.mode, Mode::View | Mode::Edit) {
                    continue;
                }
                if b.is_param && b.mode == Mode::Take {
                    self.err(
                        span,
                        "escape",
                        format!(
                            "stored view in field `{}` cannot point into take parameter `{}`, which is destroyed when this cane returns",
                            field, b.name
                        ),
                    );
                } else {
                    self.err(
                        span,
                        "escape",
                        format!(
                            "cannot store a view of local `{}` in field `{}`; the stored view could outlive its owner",
                            b.name, field
                        ),
                    );
                }
            } else if let Some(name) = self.root_names.get(&r).cloned() {
                self.err(
                    span,
                    "escape",
                    format!(
                        "cannot store a view of local `{}` in field `{}`; the stored view could outlive its owner",
                        name, field
                    ),
                );
            } else {
                self.err(
                    span,
                    "escape",
                    format!("stored view in field `{}` does not point into a surviving value", field),
                );
            }
        }
    }

    fn check_lambda_view_escape(&mut self, span: Span, ret: &Ty, roots: &HashSet<u32>) {
        let direct_view = matches!(self.prog.resolve_ty(ret), Ty::View(_) | Ty::Edit(_));
        if roots.is_empty() {
            if direct_view {
                self.err(
                    span,
                    "escape",
                    "this closure returns a view but does not point into a view/edit parameter",
                );
            }
            return;
        }
        let mut ordered: Vec<u32> = roots.iter().copied().collect();
        ordered.sort_unstable();
        for r in ordered {
            if let Some(b) = self.lookup_id(r) {
                if b.is_param && matches!(b.mode, Mode::View | Mode::Edit) {
                    continue;
                }
                if b.is_param && b.mode == Mode::Take {
                    self.err(
                        span,
                        "escape",
                        format!(
                            "closure cannot return a view of take parameter `{}`; it is destroyed when this cane or closure returns",
                            b.name
                        ),
                    );
                } else {
                    self.err(
                        span,
                        "escape",
                        format!(
                            "cannot return a view of local `{}` from a closure; the view could outlive its owner",
                            b.name
                        ),
                    );
                }
            } else if let Some(name) = self.root_names.get(&r).cloned() {
                self.err(
                    span,
                    "escape",
                    format!(
                        "cannot return a view of local `{}` from a closure; the view could outlive its owner",
                        name
                    ),
                );
            } else {
                self.err(
                    span,
                    "escape",
                    "this closure returns a view that does not survive the call",
                );
            }
        }
    }

    fn check_view_escape(&mut self, span: Span, roots: &HashSet<u32>) {
        if roots.is_empty() {
            self.err(span, "escape", "this result is a view but does not point into any input parameter");
            return;
        }
        for r in roots {
            if let Some(b) = self.lookup_id(*r) {
                if !b.is_param {
                    self.err(
                        span,
                        "escape",
                        format!("this result points into `{}`, which is destroyed when this cane returns", b.name),
                    );
                } else if b.mode == Mode::Take {
                    self.err(
                        span,
                        "escape",
                        format!("this result points into `{}`, which was taken by value and is destroyed when this cane returns", b.name),
                    );
                } else if b.mode == Mode::View && !b.is_ref {
                    // Copy view param; returning a view to a copied scalar is not meaningful
                } else if b.mode == Mode::View {
                    if let Some(idx) = self.param_indices.get(r) {
                        self.regions.entry(self.cur_cane.clone().unwrap_or_default()).or_default().push(*idx);
                    }
                } else if b.mode == Mode::Edit {
                    if let Some(idx) = self.param_indices.get(r) {
                        self.regions.entry(self.cur_cane.clone().unwrap_or_default()).or_default().push(*idx);
                    }
                }
            } else if let Some(name) = self.root_names.get(r).cloned() {
                self.err(
                    span,
                    "escape",
                    format!("this result points into `{}`, which is destroyed when this cane returns", name),
                );
            } else {
                self.err(span, "escape", "this result points into a value that does not survive the call");
            }
        }
    }

    fn check_spawn(&mut self, e: &Expr, inner: &Expr) {
        // Inspect free variables captured by the spawned closure.
        let mut free = Vec::new();
        let mut locals: HashSet<String> = HashSet::new();
        if let ExprKind::Lambda { params, .. } = &inner.kind {
            for p in params {
                locals.insert(p.name.clone());
            }
        }
        collect_vars(inner, &mut locals, &mut free);
        for name in free {
            if let Some(b) = self.lookup(&name).cloned() {
                let t = self.prog.resolve_ty(&b.ty);
                if b.is_ref || b.mode == Mode::View || matches!(t, Ty::View(_) | Ty::Edit(_)) {
                    let inner_ty = t.deref().clone();
                    if !crate::ty::is_share(&inner_ty, &self.prog.blueprints, &self.prog.impls) {
                        self.err(
                            e.span,
                            "task",
                            format!("`{}` is not Share and cannot be viewed from a spawned task", name),
                        );
                    }
                } else if !ty_is_copy(self.prog, &t) {
                    if !crate::ty::is_transfer(&t, &self.prog.blueprints, &self.prog.impls) {
                        self.err(
                            e.span,
                            "task",
                            format!("`{}` cannot be moved into a spawned task because its type is not Transfer", name),
                        );
                    }
                    if let Some(v) = self.lookup_mut(&name) {
                        v.moved = true;
                        v.moved_into = "a spawned task".to_string();
                    }
                }
            }
        }
    }

    fn merge_states(&mut self, base: &[Frame], a: &[Frame], b: &[Frame]) {
        let mut out = base.to_vec();
        for lvl in 0..base.len() {
            for (k, bv) in &base[lvl].vars {
                let av = a.get(lvl).and_then(|f| f.vars.get(k)).cloned().unwrap_or_else(|| bv.clone());
                let ev = b.get(lvl).and_then(|f| f.vars.get(k)).cloned().unwrap_or_else(|| bv.clone());
                if let Some(slot) = out.get_mut(lvl).and_then(|f| f.vars.get_mut(k)) {
                    slot.moved = av.moved || ev.moved;
                    slot.moved_into = if av.moved { av.moved_into } else { ev.moved_into };
                }
            }
        }
        self.scopes = out;
    }

    fn check_call(&mut self, e: &Expr, callee: &Expr, args: &[Expr]) -> Val {
        let ty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
        // Determine call kind & argument modes.
        let callee_res = self.prog.resolved.get(&callee.id).cloned();
        let call_res = self.prog.resolved.get(&e.id).cloned();
        let mut canonical: Option<CaneInfo> = None;
        let mut builtin: Option<String> = None;
        let mut is_ctor = false;
        let mut is_contract = false;
        let mut modes: Vec<Mode> = Vec::new();
        match &callee_res {
            Some(Resolve::Builtin(n)) => builtin = Some(n.clone()),
            Some(Resolve::Cane { canon }) => {
                if let Some(ci) = self.prog.canes.get(canon).cloned() {
                    modes = ci.sig.params.iter().map(|p| p.mode).collect();
                    canonical = Some(ci);
                }
            }
            Some(Resolve::Constructor { .. }) => is_ctor = true,
            _ => {}
        }
        if canonical.is_none() && builtin.is_none() && !is_ctor {
            match &call_res {
                Some(Resolve::Builtin(n)) => builtin = Some(n.clone()),
                Some(Resolve::ContractMethod { .. }) => {
                    is_contract = true;
                    modes = self.prog.call_modes.get(&e.id).cloned().unwrap_or_default();
                }
                _ => {}
            }
        }
        if builtin.is_none() && !is_ctor && !is_contract && canonical.is_none() {
            // General closure call: modes from callee type
            let ct = self.prog.resolve_ty(&self.prog.expr_type(callee.id));
            if let Ty::Cane(ps, _) = ct {
                modes = ps.iter().map(|(m, _)| *m).collect();
            }
        }
        // Builtin-derived effects
        if let Some(bn) = &builtin {
            return self.check_builtin(e, bn, args, &ty);
        }
        if is_ctor {
            let ctor_info = match &callee_res {
                Some(Resolve::Constructor { blueprint, case, .. }) => Some((blueprint.clone(), case.clone())),
                _ => match &call_res {
                    Some(Resolve::Constructor { blueprint, case, .. }) => Some((blueprint.clone(), case.clone())),
                    _ => None,
                },
            };
            let mut field_defs: Vec<(String, Ty)> = Vec::new();
            if let Some((blueprint, case)) = ctor_info {
                if let Some(bp) = self.prog.blueprints.get(&blueprint).cloned() {
                    let mut map = HashMap::new();
                    if let Ty::Named(_, targs) = &ty {
                        for (i, tp) in bp.type_params.iter().enumerate() {
                            map.insert(tp.clone(), targs.get(i).cloned().unwrap_or(Ty::Error));
                        }
                    }
                    match (&bp.kind, &case) {
                        (BlueprintKindInfo::Record(fs), None) => {
                            for f in fs {
                                field_defs.push((f.name.clone(), subst_ty(&f.ty, &map)));
                            }
                        }
                        (BlueprintKindInfo::Choice(cs), Some(cn)) => {
                            if let Some(c) = cs.iter().find(|c| &c.name == cn) {
                                for f in &c.fields {
                                    field_defs.push((f.name.clone(), subst_ty(&f.ty, &map)));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            let mut ctor_roots = HashSet::new();
            for (i, a) in args.iter().enumerate() {
                let aty = self.prog.resolve_ty(&self.prog.expr_type(a.id));
                let field = field_defs.get(i).cloned();
                let direct_view_field = field
                    .as_ref()
                    .map(|(_, ft)| matches!(self.prog.resolve_ty(ft), Ty::View(_) | Ty::Edit(_)))
                    .unwrap_or(false);
                let mode = if direct_view_field || ty_is_copy(self.prog, &aty) {
                    Mode::View
                } else {
                    Mode::Take
                };
                let v = self.check_expr(a, &[], mode);
                if let Some((fname, fty)) = field {
                    let field_has_view = ty_contains_view(self.prog, &fty);
                    if field_has_view {
                        let roots = self.view_roots_for(a, &v, direct_view_field || v.is_ref || v.holds_views);
                        if direct_view_field {
                            self.validate_stored_view_roots(a.span, &fname, &roots);
                        } else if !roots.is_empty() {
                            self.validate_stored_view_roots(a.span, &fname, &roots);
                        }
                        ctor_roots.extend(roots);
                    } else if v.holds_views {
                        let roots = self.view_roots_for(a, &v, true);
                        if !roots.is_empty() {
                            self.validate_stored_view_roots(a.span, &fname, &roots);
                            ctor_roots.extend(roots);
                        }
                    }
                }
            }
            return Val {
                ty,
                is_ref: false,
                edit_ref: false,
                roots: ctor_roots.clone(),
                holds_views: !ctor_roots.is_empty(),
            };
        }
        // user cane / contract method / closure
        let mut callee_roots: HashSet<u32> = HashSet::new();
        if builtin.is_none() && !is_contract && canonical.is_none() {
            if let ExprKind::Var(name) = &callee.kind {
                if let Some(b) = self.lookup(name).cloned() {
                    if b.is_ref || b.holds_views {
                        callee_roots = b.deps.clone();
                    }
                }
            } else {
                let cv = self.check_expr(callee, &[], Mode::View);
                if cv.is_ref || cv.holds_views {
                    callee_roots = cv.roots;
                }
            }
        }
        let mut prelude_loans: Vec<(u32, bool)> = Vec::new();
        let mut result_roots: HashSet<u32> = HashSet::new();
        let mut arg_roots: Vec<HashSet<u32>> = vec![HashSet::new(); args.len()];
        for (i, a) in args.iter().enumerate() {
            let mode = modes.get(i).copied().unwrap_or(Mode::View);
            match mode {
                Mode::Take => {
                    let aty = self.prog.resolve_ty(&self.prog.expr_type(a.id));
                    if let Some((rid, rname)) = self.place_root(a) {
                        if let Some(b) = self.lookup_id(rid) {
                            if b.is_ref && !ty_is_copy(self.prog, &b.ty) {
                                self.err(a.span, "move", format!("cannot move the view `{}` into a take parameter", rname));
                            }
                        }
                        self.conflict_check(a.span, rid, &rname, "moved", true);
                    }
                    let v = self.check_expr(a, &[], Mode::Take);
                    let _ = aty;
                    if let Some((rid, rname)) = place_root_named(self, a) {
                        let copy_ty = self.lookup(&rname).map(|b| ty_is_copy(self.prog, &b.ty)).unwrap_or(false);
                        if let Some(vb) = self.lookup_mut(&rname) {
                            if !vb.is_ref && !copy_ty {
                                vb.moved = true;
                                vb.moved_into = canonical
                                    .as_ref()
                                    .map(|c| format!("`{}`", c.short))
                                    .unwrap_or_else(|| "the call".to_string());
                                let _ = rid;
                            }
                        }
                    }
                }
                Mode::Edit => {
                    let place = self.place_root(a);
                    let (rid, rname) = match place {
                        Some(p) => p,
                        None => {
                            // unique temporary allowed; check expression only
                            let _ = self.check_expr(a, &[], Mode::Take);
                            (0, String::new())
                        }
                    };
                    if rid != 0 {
                        let b = self.lookup_id(rid).cloned();
                        if let Some(b) = &b {
                            if b.is_ref && !b.edit_ref {
                                self.err(a.span, "borrow", format!("cannot edit `{}` through a read-only view", rname));
                            }
                        }
                        // argument itself must be a mutable place (var or edit param)
                        if let Some(name) = var_name_of(a) {
                            if let Some(vb) = self.lookup(&name).cloned() {
                                if !vb.mutable {
                                    self.err(a.span, "borrow", format!("`{}` is not mutable; declare it with var or pass it as edit", name));
                                }
                            }
                        }
                        self.conflict_check(a.span, rid, &rname, "edited", true);
                        // conflicts with other args in the same call
                        for (lr, ledge) in &prelude_loans {
                            if *lr == rid && (*ledge || true) {
                                self.err(a.span, "borrow", format!("`{}` is borrowed mutably and cannot be borrowed again in the same call", rname));
                            }
                        }
                        prelude_loans.push((rid, true));
                        let v = self.check_expr(a, &[], Mode::View);
                        let mut ar = v.roots;
                        ar.insert(rid);
                        arg_roots[i].extend(ar.iter().copied());
                        result_roots.extend(ar);
                    } else {
                        let v = self.check_expr(a, &[], Mode::Take);
                        arg_roots[i].extend(v.roots.iter().copied());
                        result_roots.extend(v.roots);
                    }
                }
                Mode::View => {
                    let place = self.place_root(a);
                    if let Some((rid, rname)) = &place {
                        self.conflict_check(a.span, *rid, rname, "borrowed", false);
                        if let Some(other) = self.active_edit_refs_on(*rid, None) {
                            self.err(a.span, "borrow", format!("`{}` cannot be borrowed while `{}` is editing it", rname, other));
                        }
                        for (lr, ledge) in &prelude_loans {
                            if lr == rid && *ledge {
                                self.err(a.span, "borrow", format!("`{}` is being edited and cannot also be borrowed", rname));
                            }
                        }
                        if let Some(rid) = place.as_ref().map(|p| p.0) {
                            prelude_loans.push((rid, false));
                        }
                    }
                    let v = self.check_expr(a, &[], Mode::View);
                    if v.is_ref || v.holds_views {
                        arg_roots[i].extend(v.roots.iter().copied());
                        result_roots.extend(v.roots);
                    } else if let Some(p) = place {
                        arg_roots[i].insert(p.0);
                        result_roots.insert(p.0);
                    }
                }
            }
        }
        // Refine dependencies using the callee's inferred hidden region scheme when available.
        let ret_real = ty.clone();
        let ret_is_view = matches!(ret_real, Ty::View(_) | Ty::Edit(_));
        let ret_has_views = ty_contains_view(self.prog, &ret_real);
        let scheme_key: Option<String> = match &callee_res {
            Some(Resolve::Cane { canon }) => {
                if self.prog.canes.get(canon).map(|c| !c.is_extern).unwrap_or(false) {
                    Some(canon.clone())
                } else {
                    None
                }
            }
            _ => match &call_res {
                Some(Resolve::ContractMethod { method, .. }) => {
                    self.prog.call_impls.get(&e.id).map(|idx| format!("impl#{}#{}", idx, method))
                }
                _ => None,
            },
        };
        let mut roots = HashSet::new();
        let mut used_scheme = false;
        if let Some(key) = scheme_key {
            if let Some(deps) = self.prog.regions.get(&key) {
                if !deps.is_empty() {
                    for idx in deps {
                        if let Some(rs) = arg_roots.get(*idx) {
                            roots.extend(rs.iter().copied());
                        }
                    }
                    used_scheme = true;
                }
            }
        }
        if !used_scheme {
            roots.extend(result_roots);
        }
        if ret_is_view || ret_has_views || used_scheme {
            roots.extend(callee_roots.iter().copied());
        }
        if ret_is_view {
            let edit_ref = matches!(ret_real, Ty::Edit(_));
            return Val {
                ty: ret_real,
                is_ref: true,
                edit_ref,
                roots,
                holds_views: false,
            };
        }
        if ret_has_views && !roots.is_empty() {
            return Val {
                ty: ret_real,
                is_ref: false,
                edit_ref: false,
                roots,
                holds_views: true,
            };
        }
        Val { ty, ..Default::default() }
    }

    fn check_builtin(&mut self, e: &Expr, name: &str, args: &[Expr], ty: &Ty) -> Val {
        let mut result_roots = HashSet::new();
        match name {
            "asm" => {
                if let Some(info) = self.prog.asm_calls.get(&e.id).cloned() {
                    for op in &info.operands {
                        match op.kind {
                            AsmOperandKind::In => {
                                self.check_expr(&op.expr, &[], Mode::View);
                            }
                            AsmOperandKind::Out | AsmOperandKind::InOut => {
                                if let Some((rid, rname)) = self.place_root(&op.expr) {
                                    if let Some(name) = var_name_of(&op.expr) {
                                        if let Some(vb) = self.lookup(&name).cloned() {
                                            if !vb.mutable {
                                                self.err(
                                                    op.expr.span,
                                                    "borrow",
                                                    format!("`{}` is not mutable", name),
                                                );
                                            }
                                            if vb.is_ref && !vb.edit_ref {
                                                self.err(
                                                    op.expr.span,
                                                    "borrow",
                                                    format!(
                                                        "cannot write through read-only view `{}`",
                                                        name
                                                    ),
                                                );
                                            }
                                        }
                                    }
                                    self.conflict_check(op.expr.span, rid, &rname, "edited", true);
                                }
                                self.check_expr(&op.expr, &[], Mode::View);
                            }
                        }
                    }
                } else {
                    for a in args {
                        self.check_expr(a, &[], Mode::View);
                    }
                }
                Val { ty: ty.clone(), ..Default::default() }
            }
            "push!" | "pop!" | "clear!" | "set-at!" | "array-set-at!" => {
                if let Some(a0) = args.first() {
                    if let Some((rid, rname)) = self.place_root(a0) {
                        self.conflict_check(a0.span, rid, &rname, "edited", true);
                        if let Some(b) = self.lookup(&rname) {
                            if !b.mutable {
                                self.err(a0.span, "borrow", format!("`{}` is not mutable", rname));
                            }
                        }
                        if let Some(a2) = args.get(2) {
                            self.check_expr(a2, &[], Mode::Take);
                        }
                        if let Some(a1) = args.get(1) {
                            self.check_expr(a1, &[], Mode::View);
                        }
                        if name == "push!" {
                            if let Some(a1) = args.get(1) {
                                self.check_expr(a1, &[], Mode::Take);
                            }
                        }
                    }
                }
                Val { ty: ty.clone(), ..Default::default() }
            }
            "list" | "array" | "Array" => {
                let elem = match ty {
                    Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Array" => {
                        a.first().cloned()
                    }
                    _ => None,
                };
                let elem_label = if name == "list" { "list element" } else { "array element" };
                let direct_view_elem = elem
                    .as_ref()
                    .map(|e| matches!(self.prog.resolve_ty(e), Ty::View(_) | Ty::Edit(_)))
                    .unwrap_or(false);
                let elem_has_view = elem
                    .as_ref()
                    .map(|e| ty_contains_view(self.prog, e))
                    .unwrap_or(false);
                let mut result_roots = HashSet::new();
                for a in args {
                    let aty = self.prog.resolve_ty(&self.prog.expr_type(a.id));
                    let v = self.check_expr(a, &[], if ty_is_copy(self.prog, &aty) { Mode::View } else { Mode::Take });
                    if elem_has_view {
                        let roots = self.view_roots_for(a, &v, direct_view_elem || v.is_ref || v.holds_views);
                        if direct_view_elem {
                            self.validate_stored_view_roots(a.span, elem_label, &roots);
                        } else if !roots.is_empty() {
                            self.validate_stored_view_roots(a.span, elem_label, &roots);
                        }
                        result_roots.extend(roots);
                    } else if v.holds_views {
                        let roots = self.view_roots_for(a, &v, true);
                        if !roots.is_empty() {
                            self.validate_stored_view_roots(a.span, elem_label, &roots);
                            result_roots.extend(roots);
                        }
                    }
                }
                Val {
                    ty: ty.clone(),
                    is_ref: false,
                    edit_ref: false,
                    roots: result_roots.clone(),
                    holds_views: !result_roots.is_empty(),
                }
            }
            "array-filled" | "array-new" => {
                let elem = match ty {
                    Ty::Named(c, a) if c == "Prelude.Array" => a.first().cloned(),
                    _ => None,
                };
                let direct_view_elem = elem
                    .as_ref()
                    .map(|e| matches!(self.prog.resolve_ty(e), Ty::View(_) | Ty::Edit(_)))
                    .unwrap_or(false);
                let elem_has_view = elem
                    .as_ref()
                    .map(|e| ty_contains_view(self.prog, e))
                    .unwrap_or(false);
                let val_idx = if args.len() == 2 { 1 } else { 0 };
                let mut result_roots = HashSet::new();
                for (i, a) in args.iter().enumerate() {
                    let aty = self.prog.resolve_ty(&self.prog.expr_type(a.id));
                    let mode = if i == val_idx && !ty_is_copy(self.prog, &aty) {
                        Mode::Take
                    } else {
                        Mode::View
                    };
                    let v = self.check_expr(a, &[], mode);
                    if i == val_idx && elem_has_view {
                        let roots = self.view_roots_for(a, &v, direct_view_elem || v.is_ref || v.holds_views);
                        if direct_view_elem {
                            self.validate_stored_view_roots(a.span, "array element", &roots);
                        } else if !roots.is_empty() {
                            self.validate_stored_view_roots(a.span, "array element", &roots);
                        }
                        result_roots.extend(roots);
                    }
                }
                Val {
                    ty: ty.clone(),
                    is_ref: false,
                    edit_ref: false,
                    roots: result_roots.clone(),
                    holds_views: !result_roots.is_empty(),
                }
            }
            "copy" | "clone" | "box" => {
                for a in args {
                    let aty = self.prog.resolve_ty(&self.prog.expr_type(a.id));
                    let m = if name == "box" && !ty_is_copy(self.prog, &aty) { Mode::Take } else { Mode::View };
                    self.check_expr(a, &[], m);
                }
                Val { ty: ty.clone(), ..Default::default() }
            }
            "at" | "array-at" => {
                if let Some(a0) = args.first() {
                    let v = self.check_expr(a0, &[], Mode::View);
                    if v.is_ref {
                        result_roots = v.roots;
                    }
                }
                if let Some(a1) = args.get(1) {
                    self.check_expr(a1, &[], Mode::View);
                }
                Val {
                    ty: ty.clone(),
                    is_ref: matches!(ty, Ty::View(_)),
                    edit_ref: matches!(ty, Ty::Edit(_)),
                    roots: result_roots,
                    holds_views: false,
                }
            }
            "get" => Val { ty: ty.clone(), ..Default::default() },
            _ => {
                for a in args {
                    self.check_expr(a, &[], Mode::View);
                }
                Val { ty: ty.clone(), ..Default::default() }
            }
        }
    }
}

fn frame_ids(frames: &[Frame]) -> HashSet<u32> {
    let mut ids = HashSet::new();
    for f in frames {
        for v in f.vars.values() {
            ids.insert(v.id);
        }
    }
    ids
}

fn moved_from_frames(frames: &[Frame], ids: &HashSet<u32>) -> MovedState {
    let mut state = MovedState::default();
    for f in frames {
        for v in f.vars.values() {
            if ids.contains(&v.id) && v.moved {
                state.moved.insert(v.id, v.moved_into.clone());
            }
        }
    }
    state
}

fn scopes_with_moved(base: &[Frame], state: &MovedState) -> Vec<Frame> {
    let mut out = base.to_vec();
    for f in &mut out {
        for v in f.vars.values_mut() {
            if let Some(into) = state.moved.get(&v.id) {
                v.moved = true;
                v.moved_into = into.clone();
            } else {
                v.moved = false;
                v.moved_into.clear();
            }
        }
    }
    out
}

fn body_falls_through(prog: &ProgramInfo, body: &[Expr]) -> bool {
    for e in body {
        if prog.resolve_ty(&prog.expr_type(e.id)).is_never() {
            return false;
        }
    }
    true
}

fn last_span(body: &[Expr]) -> Span {
    body.last().map(|e| e.span).unwrap_or(Span::new(1, 1))
}

fn var_name_of(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Var(n) => Some(n.clone()),
        ExprKind::Get { object, .. } => var_name_of(object),
        _ => None,
    }
}

fn place_root_named<'a>(bc: &Bc<'a>, e: &Expr) -> Option<(u32, String)> {
    match &e.kind {
        ExprKind::Var(name) => {
            let b = bc.lookup(name)?;
            Some((b.id, b.name.clone()))
        }
        ExprKind::Get { object, .. } => place_root_named(bc, object),
        _ => None,
    }
}

fn last_use_in_body(body: &[Expr], name: &str, from: usize) -> Option<usize> {
    let mut last = None;
    for i in (from + 1)..body.len() {
        if expr_mentions_var(&body[i], name) {
            last = Some(i);
        }
    }
    last
}

fn expr_mentions_var(e: &Expr, name: &str) -> bool {
    match &e.kind {
        ExprKind::Var(n) => n == name,
        ExprKind::Call(c, args) => expr_mentions_var(c, name) || args.iter().any(|a| expr_mentions_var(a, name)),
        ExprKind::Let { value, .. } => expr_mentions_var(value, name),
        ExprKind::Put { object, value, .. } => object == name || expr_mentions_var(value, name),
        ExprKind::Get { object, .. } => expr_mentions_var(object, name),
        ExprKind::If { cond, then_branch, else_branch } => {
            expr_mentions_var(cond, name) || expr_mentions_var(then_branch, name) || expr_mentions_var(else_branch, name)
        }
        ExprKind::Do(b) | ExprKind::Unsafe(b) | ExprKind::Loop { body: b } => b.iter().any(|x| expr_mentions_var(x, name)),
        ExprKind::Match { scrutinee, arms } => {
            expr_mentions_var(scrutinee, name)
                || arms.iter().any(|arm| {
                    arm.guard.as_ref().map(|g| expr_mentions_var(g, name)).unwrap_or(false)
                        || arm.body.iter().any(|x| expr_mentions_var(x, name))
                })
        }
        ExprKind::While { cond, body } => expr_mentions_var(cond, name) || body.iter().any(|x| expr_mentions_var(x, name)),
        ExprKind::For { iter, body, .. } => expr_mentions_var(iter, name) || body.iter().any(|x| expr_mentions_var(x, name)),
        ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Try(v) | ExprKind::Spawn(v) | ExprKind::Await(v) => {
            expr_mentions_var(v, name)
        }
        ExprKind::Lambda { body, .. } => body.iter().any(|x| expr_mentions_var(x, name)),
        _ => false,
    }
}

fn collect_vars(e: &Expr, locals: &mut HashSet<String>, out: &mut Vec<String>) {
    match &e.kind {
        ExprKind::Var(n) => {
            if !locals.contains(n) && !out.contains(n) {
                out.push(n.clone());
            }
        }
        ExprKind::Call(c, args) => {
            collect_vars(c, locals, out);
            for a in args {
                collect_vars(a, locals, out);
            }
        }
        ExprKind::Let { name, value, .. } => {
            collect_vars(value, locals, out);
            locals.insert(name.clone());
        }
        ExprKind::Put { object, value, .. } => {
            if !locals.contains(object) && !out.contains(object) {
                out.push(object.clone());
            }
            collect_vars(value, locals, out);
        }
        ExprKind::Get { object, .. } => collect_vars(object, locals, out),
        ExprKind::If { cond, then_branch, else_branch } => {
            collect_vars(cond, locals, out);
            collect_vars(then_branch, locals, out);
            collect_vars(else_branch, locals, out);
        }
        ExprKind::Do(b) | ExprKind::Unsafe(b) | ExprKind::Loop { body: b } => {
            let mut inner = locals.clone();
            for x in b {
                collect_vars(x, &mut inner, out);
            }
        }
        ExprKind::While { cond, body } => {
            collect_vars(cond, locals, out);
            let mut inner = locals.clone();
            for x in body {
                collect_vars(x, &mut inner, out);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_vars(scrutinee, locals, out);
            for arm in arms {
                let mut inner = locals.clone();
                let mut names = Vec::new();
                arm.pattern.bound_names(&mut names);
                for n in names {
                    inner.insert(n);
                }
                if let Some(g) = &arm.guard {
                    collect_vars(g, &mut inner, out);
                }
                for x in &arm.body {
                    collect_vars(x, &mut inner, out);
                }
            }
        }
        ExprKind::For { pattern, iter, body } => {
            collect_vars(iter, locals, out);
            let mut inner = locals.clone();
            let mut names = Vec::new();
            pattern.bound_names(&mut names);
            for n in names {
                inner.insert(n);
            }
            for x in body {
                collect_vars(x, &mut inner, out);
            }
        }
        ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Try(v) | ExprKind::Spawn(v) | ExprKind::Await(v) => {
            collect_vars(v, locals, out)
        }
        ExprKind::Lambda { params, body, .. } => {
            let mut inner = locals.clone();
            for p in params {
                inner.insert(p.name.clone());
            }
            for x in body {
                collect_vars(x, &mut inner, out);
            }
        }
        _ => {}
    }
}
