//! Compile-time evaluation and dependency analysis for `const`/`static`.

use crate::ast::*;
use crate::check::{ConstInfo, ProgramInfo};
use crate::interp::Interp;
use crate::sexpr::Span;
use crate::ty::{Diagnostic, Level, Resolve};
use std::collections::{HashMap, HashSet};

const CTFE_STEP_LIMIT: u64 = 1_000_000;
const CTFE_DEPTH_LIMIT: usize = 256;
const CTFE_SIZE_LIMIT: usize = 65_536;

fn is_handle_builtin(name: &str) -> bool {
    matches!(
        name,
        "rc-new" | "arc-new" | "Rc" | "Arc" | "cell-new" | "Cell" | "refcell-new" | "RefCell"
            | "mutex-new" | "Mutex" | "rwlock-new" | "RwLock"
    )
}

fn pure_builtin(name: &str) -> bool {
    matches!(
        name,
        "+" | "-" | "*" | "/" | "%" | "<" | "<=" | ">" | ">=" | "==" | "!=" | "and" | "or"
            | "not" | "min" | "max" | "abs" | "format" | "text-len" | "text-concat"
            | "text-slice" | "text-split" | "text-contains" | "text-starts-with"
            | "text-ends-with" | "text-trim" | "char-code" | "text-from-char" | "int->text"
            | "float->text" | "parse-int" | "parse-float" | "concat" | "slice" | "bytes-zero"
            | "bytes-filled" | "to-i8" | "to-i16" | "to-i32" | "to-i64" | "to-isize" | "to-u8"
            | "to-u16" | "to-u32" | "to-u64" | "to-usize" | "to-f32" | "to-f64" | "to-char"
            | "to-bool" | "&" | "|" | "^" | "<<" | ">>" | "len" | "empty?" | "list" | "at"
            | "array" | "Array" | "array-new" | "array-filled" | "array-len" | "array-at"
            | "array-is-empty?" | "box" | "clone" | "range" | "problem" | "with-context"
            | "text-concat-many" | "panic" | "assert" | "map-new" | "hash-map-new"
            | "ordered-map-new" | "Map" | "HashMap" | "OrderedMap" | "map-get" | "map-get-or"
            | "map-contains?" | "map-len" | "map-key-at" | "map-value-at" | "set-new"
            | "hash-set-new" | "ordered-set-new" | "Set" | "HashSet" | "OrderedSet"
            | "set-contains?" | "set-len" | "set-at" | "deque-new" | "Deque" | "deque-len"
            | "deque-at" | "deque-peek-back" | "deque-peek-front" | "deque-is-empty?"
            | "rc-new" | "arc-new" | "Rc" | "Arc" | "cell-new" | "Cell" | "refcell-new"
            | "RefCell" | "mutex-new" | "Mutex" | "rwlock-new" | "RwLock" | "rc-get" | "arc-get"
    )
}

fn is_builtin_expr_allowed(name: &str) -> bool {
    pure_builtin(name)
}

fn whitelisted_cane(canon: &str) -> bool {
    matches!(
        canon,
        "Prelude.is-ok" | "Prelude.is-err" | "Prelude.is-some" | "Prelude.is-none"
    )
}

struct ValidateCtx<'a> {
    prog: &'a ProgramInfo,
    deps: Vec<(String, bool)>,
    has_handle: bool,
    depth: usize,
}

impl<'a> ValidateCtx<'a> {
    fn fail(&self, span: Span, msg: impl Into<String>) -> Result<(), String> {
        let _ = span;
        Err(msg.into())
    }

    fn validate_pattern_bindings(pat: &Pattern, locals: &mut HashSet<String>) {
        let mut names = Vec::new();
        pat.bound_names(&mut names);
        for n in names {
            locals.insert(n);
        }
    }

    fn validate_expr(
        &mut self,
        e: &Expr,
        locals: &mut HashSet<String>,
    ) -> Result<(), String> {
        self.depth += 1;
        if self.depth > CTFE_DEPTH_LIMIT {
            return Err("compile-time initializer exceeds expression depth limit".into());
        }
        let res = self.validate_expr_inner(e, locals);
        self.depth -= 1;
        res
    }

    fn validate_expr_inner(
        &mut self,
        e: &Expr,
        locals: &mut HashSet<String>,
    ) -> Result<(), String> {
        match &e.kind {
            ExprKind::Unit
            | ExprKind::Bool(_)
            | ExprKind::Int(_, _)
            | ExprKind::Float(_, _)
            | ExprKind::Char(_)
            | ExprKind::Text(_)
            | ExprKind::Bytes(_) => Ok(()),
            ExprKind::Var(name) => {
                if locals.contains(name) {
                    return Ok(());
                }
                match self.prog.resolved.get(&e.id) {
                    Some(Resolve::Const { canon }) => {
                        self.deps.push((canon.clone(), false));
                        Ok(())
                    }
                    Some(Resolve::Static { canon }) => {
                        self.deps.push((canon.clone(), true));
                        Ok(())
                    }
                    Some(Resolve::Constructor { .. }) => Ok(()),
                    Some(Resolve::Cane { canon }) => {
                        if whitelisted_cane(canon) {
                            Ok(())
                        } else {
                            Err(format!(
                                "reference to non-whitelisted cane '{}' is not allowed in a compile-time initializer",
                                Self::cane_short(canon)
                            ))
                        }
                    }
                    Some(Resolve::Builtin(b)) => {
                        if is_builtin_expr_allowed(b) && !is_handle_builtin(b) {
                            Ok(())
                        } else {
                            Err(format!(
                                "builtin '{}' cannot be used as a value in a compile-time initializer",
                                b
                            ))
                        }
                    }
                    Some(Resolve::Extern { .. }) => {
                        Err("extern canes are not allowed in compile-time initializers".into())
                    }
                    Some(Resolve::ContractMethod { .. }) => {
                        Err("contract methods are not allowed in compile-time initializers".into())
                    }
                    Some(Resolve::Local { .. }) => Ok(()),
                    Some(Resolve::TypeName(_)) => {
                        Err(format!("type name '{}' is not a value", name))
                    }
                    None => Err(format!("unknown value '{}' in compile-time initializer", name)),
                }
            }
            ExprKind::Call(callee, args) => {
                let cname = match &callee.kind {
                    ExprKind::Var(n) => n.clone(),
                    _ => {
                        return Err(
                            "indirect calls are not allowed in compile-time initializers".into(),
                        )
                    }
                };
                if locals.contains(&cname) {
                    return Err(format!(
                        "calling local closure '{}' is not allowed in a compile-time initializer",
                        cname
                    ));
                }
                let cres = self
                    .prog
                    .resolved
                    .get(&callee.id)
                    .or_else(|| self.prog.resolved.get(&e.id))
                    .cloned();
                match cres {
                    Some(Resolve::Builtin(b)) => {
                        if !is_builtin_expr_allowed(&b) {
                            return Err(format!(
                                "builtin '{}' is not allowed in compile-time initializers (only pure/whitelisted operations are supported)",
                                b
                            ));
                        }
                        if is_handle_builtin(&b) {
                            self.has_handle = true;
                        }
                        for a in args {
                            self.validate_expr(a, locals)?;
                        }
                        Ok(())
                    }
                    Some(Resolve::Cane { canon }) => {
                        if cname.starts_with("__") || !whitelisted_cane(&canon) {
                            return Err(format!(
                                "calling non-whitelisted cane '{}' is not allowed in a compile-time initializer",
                                Self::cane_short(&canon)
                            ));
                        }
                        for a in args {
                            self.validate_expr(a, locals)?;
                        }
                        Ok(())
                    }
                    Some(Resolve::Constructor { .. }) => {
                        for a in args {
                            self.validate_expr(a, locals)?;
                        }
                        Ok(())
                    }
                    Some(Resolve::ContractMethod { .. }) => Err(
                        "contract method calls are not allowed in compile-time initializers".into(),
                    ),
                    Some(Resolve::Extern { .. }) => {
                        Err("extern calls are not allowed in compile-time initializers".into())
                    }
                    _ => Err(format!(
                        "call to '{}' is not whitelisted for compile-time evaluation",
                        cname
                    )),
                }
            }
            ExprKind::Let { name, value, .. } => {
                self.validate_expr(value, locals)?;
                locals.insert(name.clone());
                Ok(())
            }
            ExprKind::Put { .. } => {
                Err("mutation (put!) is not allowed in compile-time initializers".into())
            }
            ExprKind::Get { object, .. } => self.validate_expr(object, locals),
            ExprKind::If { cond, then_branch, else_branch } => {
                self.validate_expr(cond, locals)?;
                let mut tl = locals.clone();
                self.validate_expr(then_branch, &mut tl)?;
                let mut el = locals.clone();
                self.validate_expr(else_branch, &mut el)
            }
            ExprKind::Do(body) => {
                let mut inner = locals.clone();
                for x in body {
                    self.validate_expr(x, &mut inner)?;
                }
                Ok(())
            }
            ExprKind::Match { scrutinee, arms } => {
                self.validate_expr(scrutinee, locals)?;
                for arm in arms {
                    let mut al = locals.clone();
                    Self::validate_pattern_bindings(&arm.pattern, &mut al);
                    if let Some(g) = &arm.guard {
                        self.validate_expr(g, &mut al)?;
                    }
                    for x in &arm.body {
                        self.validate_expr(x, &mut al)?;
                    }
                }
                Ok(())
            }
            ExprKind::While { cond, body } => {
                self.validate_expr(cond, locals)?;
                let mut bl = locals.clone();
                for x in body {
                    self.validate_expr(x, &mut bl)?;
                }
                Ok(())
            }
            ExprKind::Loop { body } => {
                let mut bl = locals.clone();
                for x in body {
                    self.validate_expr(x, &mut bl)?;
                }
                Ok(())
            }
            ExprKind::For { pattern, iter, body } => {
                self.validate_expr(iter, locals)?;
                let mut bl = locals.clone();
                Self::validate_pattern_bindings(pattern, &mut bl);
                for x in body {
                    self.validate_expr(x, &mut bl)?;
                }
                Ok(())
            }
            ExprKind::Break(v) => {
                if let Some(v) = v {
                    self.validate_expr(v, locals)?;
                }
                Ok(())
            }
            ExprKind::Continue => Ok(()),
            ExprKind::Return(_) => {
                Err("return is not allowed in compile-time initializers".into())
            }
            ExprKind::Lambda { .. } => {
                Err("closures are not allowed in compile-time initializers".into())
            }
            ExprKind::Try(_) => {
                Err("? is not allowed in compile-time initializers".into())
            }
            ExprKind::Unsafe(_) => {
                Err("unsafe blocks are not allowed in compile-time initializers".into())
            }
            ExprKind::Spawn(_) | ExprKind::Await(_) => {
                Err("tasks (spawn/await) are not allowed in compile-time initializers".into())
            }
        }
    }

    fn cane_short(canon: &str) -> &str {
        canon.rsplit('.').next().unwrap_or(canon)
    }
}

fn make_diag(prog: &ProgramInfo, ci: &ConstInfo, msg: String) -> Diagnostic {
    let fi = prog.file_of_set.get(&ci.set).copied().unwrap_or(0);
    let file = prog
        .files
        .get(fi)
        .map(|f| f.file.clone())
        .unwrap_or_else(|| ci.set.clone());
    Diagnostic {
        file,
        line: ci.span.line,
        col: ci.span.col,
        level: Level::Error,
        message: msg,
        code: Some("const"),
    }
}

pub fn analyze(prog: &mut ProgramInfo) {
    // Deterministic declaration order: loaded file order, then item order.
    let mut decls: Vec<(String, bool, ConstInfo)> = Vec::new();
    for file in &prog.files {
        for item in &file.items {
            match item {
                Item::Const { name, .. } => {
                    let canon = format!("{}.{}", file.set_name, name);
                    if let Some(ci) = prog.consts.get(&canon).cloned() {
                        decls.push((canon, false, ci));
                    }
                }
                Item::Static { name, .. } => {
                    let canon = format!("{}.{}", file.set_name, name);
                    if let Some(ci) = prog.statics.get(&canon).cloned() {
                        decls.push((canon, true, ci));
                    }
                }
                _ => {}
            }
        }
    }
    if decls.is_empty() {
        return;
    }
    let rank: HashMap<String, usize> = decls
        .iter()
        .enumerate()
        .map(|(i, (c, _, _))| (c.clone(), i))
        .collect();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut deps_map: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    let mut handle_map: HashMap<String, bool> = HashMap::new();

    fn ty_contains_lock_handle(prog: &ProgramInfo, ty: &crate::ty::Ty, seen: &mut HashSet<String>) -> bool {
        let t = prog.resolve_ty(ty);
        match &t {
            crate::ty::Ty::Named(c, args) => {
                let short = c.rsplit('.').next().unwrap_or(c);
                if matches!(short, "Mutex" | "RwLock") {
                    return true;
                }
                if !seen.insert(c.clone()) {
                    return false;
                }
                if let Some(bp) = prog.blueprints.get(c) {
                    let mut map = HashMap::new();
                    for (i, p) in bp.type_params.iter().enumerate() {
                        map.insert(p.clone(), args.get(i).cloned().unwrap_or(crate::ty::Ty::Error));
                    }
                    let r = match &bp.kind {
                        crate::ty::BlueprintKindInfo::Record(fs) => fs
                            .iter()
                            .any(|f| ty_contains_lock_handle(prog, &crate::ty::subst_ty(&f.ty, &map), seen)),
                        crate::ty::BlueprintKindInfo::Choice(cs) => cs.iter().any(|c| {
                            c.fields.iter().any(|f| {
                                ty_contains_lock_handle(prog, &crate::ty::subst_ty(&f.ty, &map), seen)
                            })
                        }),
                    };
                    seen.remove(c);
                    r
                } else {
                    args.iter().any(|a| ty_contains_lock_handle(prog, a, seen))
                }
            }
            crate::ty::Ty::View(t) | crate::ty::Ty::Edit(t) | crate::ty::Ty::Task(t) | crate::ty::Ty::Range(t) => {
                ty_contains_lock_handle(prog, t, seen)
            }
            crate::ty::Ty::Cane(ps, r) => {
                ps.iter().any(|(_, t)| ty_contains_lock_handle(prog, t, seen))
                    || ty_contains_lock_handle(prog, r, seen)
            }
            crate::ty::Ty::Any(_, args) => args.iter().any(|a| ty_contains_lock_handle(prog, a, seen)),
            _ => false,
        }
    }
    for (canon, is_static, ci) in &decls {
        if *is_static {
            let ty = prog.resolve_ty(&ci.ty);
            let outer_shared = matches!(
                &ty,
                crate::ty::Ty::Named(c, _)
                    if matches!(c.rsplit('.').next().unwrap_or(c), "Arc" | "Rc" | "Cell" | "RefCell")
            );
            if !outer_shared && ty_contains_lock_handle(prog, &ty, &mut HashSet::new()) {
                diagnostics.push(make_diag(
                    prog,
                    ci,
                    format!(
                        "static '{}' cannot store Mutex/RwLock by value; wrap it in Arc/Rc/Cell/RefCell",
                        ci.name
                    ),
                ));
            }
        }
        let mut ctx = ValidateCtx {
            prog,
            deps: Vec::new(),
            has_handle: false,
            depth: 0,
        };
        let mut locals = HashSet::new();
        match ctx.validate_expr(&ci.value, &mut locals) {
            Ok(()) => {
                if !is_static && ctx.has_handle {
                    diagnostics.push(make_diag(
                        prog,
                        ci,
                        format!(
                            "const '{}' initializer cannot create or use shared handles; use static for synchronized/shared values",
                            ci.name
                        ),
                    ));
                }
                deps_map.insert(canon.clone(), ctx.deps);
                handle_map.insert(canon.clone(), ctx.has_handle);
            }
            Err(msg) => {
                diagnostics.push(make_diag(
                    prog,
                    ci,
                    format!(
                        "{} '{}' initializer is not compile-time evaluable: {}",
                        if *is_static { "static" } else { "const" },
                        ci.name,
                        msg
                    ),
                ));
            }
        }
    }
    if !diagnostics.is_empty() {
        prog.diagnostics.extend(diagnostics);
        return;
    }

    // Propagate handle creation through dependencies (a const may not alias a
    // shared-handle static either).
    let mut changed = true;
    while changed {
        changed = false;
        for (canon, deps) in &deps_map {
            if *handle_map.get(canon).unwrap_or(&false) {
                continue;
            }
            let inherited = deps
                .iter()
                .any(|(d, _)| *handle_map.get(d).unwrap_or(&false));
            if inherited {
                handle_map.insert(canon.clone(), true);
                changed = true;
            }
        }
    }
    for (canon, is_static, ci) in &decls {
        if !is_static && *handle_map.get(canon).unwrap_or(&false) {
            diagnostics.push(make_diag(
                prog,
                ci,
                format!(
                    "const '{}' initializer cannot depend on shared handles",
                    ci.name
                ),
            ));
        }
    }
    if !diagnostics.is_empty() {
        prog.diagnostics.extend(diagnostics);
        return;
    }

    // Cycle detection (DFS with path) over all const/static declarations.
    let mut state: HashMap<String, u8> = HashMap::new(); // 0 new, 1 active, 2 done
    let mut cycle_diag: Option<Diagnostic> = None;
    fn dfs(
        node: &str,
        deps_map: &HashMap<String, Vec<(String, bool)>>,
        rank: &HashMap<String, usize>,
        info: &HashMap<String, ConstInfo>,
        prog: &ProgramInfo,
        state: &mut HashMap<String, u8>,
        stack: &mut Vec<String>,
        diag: &mut Option<Diagnostic>,
    ) {
        if diag.is_some() {
            return;
        }
        state.insert(node.to_string(), 1);
        stack.push(node.to_string());
        let mut deps = deps_map.get(node).cloned().unwrap_or_default();
        deps.sort_by_key(|(d, _)| rank.get(d).copied().unwrap_or(usize::MAX));
        for (d, _) in deps {
            if !deps_map.contains_key(&d) {
                continue;
            }
            match state.get(&d).copied().unwrap_or(0) {
                0 => dfs(&d, deps_map, rank, info, prog, state, stack, diag),
                1 => {
                    let start = stack.iter().position(|x| x == &d).unwrap_or(0);
                    let mut path: Vec<String> = stack[start..]
                        .iter()
                        .map(|c| {
                            info.get(c)
                                .map(|i| i.name.clone())
                                .unwrap_or_else(|| c.rsplit('.').next().unwrap_or(c).to_string())
                        })
                        .collect();
                    path.push(
                        info.get(&d)
                            .map(|i| i.name.clone())
                            .unwrap_or_else(|| d.rsplit('.').next().unwrap_or(&d).to_string()),
                    );
                    let ci = info.get(node).or_else(|| info.get(&d));
                    if let Some(ci) = ci {
                        *diag = Some(make_diag(
                            prog,
                            ci,
                            format!("initialization cycle: {}", path.join(" -> ")),
                        ));
                    }
                    return;
                }
                _ => {}
            }
        }
        stack.pop();
        state.insert(node.to_string(), 2);
    }
    let info_map: HashMap<String, ConstInfo> = decls
        .iter()
        .map(|(c, _, ci)| (c.clone(), ci.clone()))
        .collect();
    for (canon, _, _) in &decls {
        if state.get(canon).copied().unwrap_or(0) == 0 {
            let mut stack = Vec::new();
            dfs(
                canon,
                &deps_map,
                &rank,
                &info_map,
                prog,
                &mut state,
                &mut stack,
                &mut cycle_diag,
            );
            if cycle_diag.is_some() {
                break;
            }
        }
    }
    if let Some(d) = cycle_diag {
        prog.diagnostics.push(d);
        return;
    }

    // Topological order with stable declaration-order tie-breaking. Dependencies
    // must initialize before dependents.
    let mut indeg: HashMap<String, usize> = decls
        .iter()
        .map(|(c, _, _)| (c.clone(), 0))
        .collect();
    let mut rdeps: HashMap<String, Vec<String>> = HashMap::new();
    for (canon, deps) in &deps_map {
        let mut unique: HashSet<String> = HashSet::new();
        for (d, _) in deps {
            if deps_map.contains_key(d) && unique.insert(d.clone()) {
                *indeg.get_mut(canon).unwrap() += 1;
                rdeps.entry(d.clone()).or_default().push(canon.clone());
            }
        }
    }
    let mut ready: Vec<(usize, String)> = indeg
        .iter()
        .filter(|(_, &d)| d == 0)
        .map(|(c, _)| (rank[c], c.clone()))
        .collect();
    ready.sort();
    let mut order: Vec<(String, bool)> = Vec::new();
    let kind_map: HashMap<String, bool> = decls
        .iter()
        .map(|(c, s, _)| (c.clone(), *s))
        .collect();
    while let Some((_, c)) = if ready.is_empty() {
        None
    } else {
        Some(ready.remove(0))
    } {
        order.push((c.clone(), *kind_map.get(&c).unwrap_or(&false)));
        if let Some(dependents) = rdeps.get(&c).cloned() {
            for dep in dependents {
                if let Some(v) = indeg.get_mut(&dep) {
                    *v -= 1;
                    if *v == 0 {
                        ready.push((rank[&dep], dep));
                    }
                }
            }
            ready.sort();
        }
    }
    if order.len() != decls.len() {
        let ci = &decls[0].2;
        prog.diagnostics.push(make_diag(
            prog,
            ci,
            "initialization dependency graph contains a cycle".to_string(),
        ));
        return;
    }

    // Compile-time evaluation with the tree-walking evaluator, using the same
    // checked AST/resolution tables and fuel limit as the interpreter.
    let mut eval_errors: Vec<(String, ConstInfo, String)> = Vec::new();
    {
        let mut it = Interp::new(prog, Vec::new());
        it.step_limit = true;
        it.max_steps = CTFE_STEP_LIMIT;
        it.ctfe_size_limit = CTFE_SIZE_LIMIT;
        for (canon, is_static) in &order {
            if let Err(err) = it.ctfe_eval_decl(canon, *is_static) {
                if let Some(ci) = info_map.get(canon) {
                    eval_errors.push((canon.clone(), ci.clone(), err));
                }
                break;
            }
        }
    }
    if !eval_errors.is_empty() {
        for (_, ci, err) in eval_errors {
            prog.diagnostics.push(make_diag(
                prog,
                &ci,
                format!(
                    "{} '{}' initializer failed compile-time evaluation: {}",
                    if prog.statics.contains_key(&ci.canon) { "static" } else { "const" },
                    ci.name,
                    err
                ),
            ));
        }
        return;
    }
    prog.decl_eval_order = order.clone();
    prog.static_init_order = order
        .into_iter()
        .filter(|(_, is_static)| *is_static)
        .map(|(c, _)| c)
        .collect();
}
