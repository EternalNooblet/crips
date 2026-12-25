//! Native backend: lowers typed/canonical AST to C11 (compiled by clang/LLVM).
//! Values are unboxed, generics are monomorphized, and arithmetic is checked.

use crate::ast::*;
use crate::check::*;
use crate::ty::*;
use std::collections::{HashMap, HashSet};

const RUNTIME_C: &str = include_str!("runtime.c");

pub struct Codegen<'a> {
    pub prog: &'a ProgramInfo,
    pub errors: Vec<String>,
    named: HashMap<String, NamedInst>,
    named_order: Vec<String>,
    list_types: HashMap<String, String>,
    list_elem_types: HashMap<String, Ty>,
    list_order: Vec<String>,
    builtin_types: HashMap<String, BuiltinTypeInst>,
    builtin_order: Vec<String>,
    cane_types: HashMap<String, CaneTypeInst>,
    cane_type_order: Vec<String>,
    emitted_cane_types: HashSet<String>,
    helpers: Vec<(String, String, String)>, // (name, prototype, definition)
    helper_keys: HashSet<String>,
    drop_protos: Vec<String>,
    drop_defs: Vec<String>,
    drop_seen: HashSet<String>,
    fn_protos: Vec<String>,
    fn_defs: Vec<(String, String)>,
    fn_names: HashMap<String, String>,
    jobs: Vec<FnJob>,
    job_keys: HashSet<String>,
    env_defs: Vec<String>,
    env_dtors: Vec<String>,
    env_keys: HashSet<String>,
    const_names: HashMap<String, String>,
    cur_subst: HashMap<String, Ty>,
    cur_ret: Ty,
    scopes: Vec<HashMap<String, VarInfo>>,
    loops: Vec<LoopCtx>,
    task_scopes: Vec<(String, bool)>,
    tmp: u32,
    safe_ops: HashSet<u32>,
    any_types: HashMap<String, String>,
    any_order: Vec<String>,
    any_tags: HashMap<String, i32>,
    task_types: HashMap<String, (String, Ty)>,
    task_order: Vec<String>,
    consts_needed: Vec<String>,
    label: u32,
    cell_decls: HashSet<u32>,
    static_drops: Vec<(String, String)>,
}

#[derive(Clone)]
struct NamedInst {
    key: String,
    canon: String,
    args: Vec<Ty>,
    c_name: String,
}

#[derive(Clone)]
struct BuiltinTypeInst {
    key: String,
    kind: String,
    elem: Ty,
    elem2: Ty,
    array_len: usize,
    c_name: String,
}

#[derive(Clone)]
struct CaneTypeInst {
    key: String,
    c_name: String,
    params: Vec<(Mode, Ty)>,
    ret: Ty,
}

#[derive(Clone)]
struct VarInfo {
    c_name: String,
    ty: Ty,
    guard: Option<String>,
    mutable: bool,
    is_cell: bool,
}

#[derive(Clone)]
struct LoopCtx {
    result_var: Option<String>,
    result_ty: Ty,
}

#[derive(Clone)]
enum JobKind {
    Cane { canon: String, subst: HashMap<String, Ty> },
    Impl { impl_idx: usize, method: String, subst: HashMap<String, Ty> },
    Const { canon: String, is_static: bool },
    Thunk {
        params: Vec<(String, Mode, Ty)>,
        ret: Ty,
        body: Vec<Expr>,
        captures: Vec<Capture>,
        env_name: String,
        subst: HashMap<String, Ty>,
    },
    CaneThunk {
        canon: String,
        subst: HashMap<String, Ty>,
    },
}

#[derive(Clone)]
struct Capture {
    name: String,
    c_name: String,
    cty: String,
    expr: String, // expression in enclosing function at closure creation
    ty: Ty,
    is_cell: bool,
}

#[derive(Clone)]
struct FnJob {
    key: String,
    c_name: String,
    kind: JobKind,
}

fn sanitize(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    out
}

fn c_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            b'\r' => out.push_str("\\r"),
            32..=126 => out.push(b as char),
            _ => out.push_str(&format!("\\{:03o}", b)),
        }
    }
    out
}

fn c_str_lit(s: &str) -> String {
    format!("crips_str_lit(\"{}\", {})", c_escape(s), s.as_bytes().len())
}

impl<'a> Codegen<'a> {
    pub fn new(prog: &'a ProgramInfo) -> Self {
        Codegen {
            prog,
            errors: Vec::new(),
            named: HashMap::new(),
            named_order: Vec::new(),
            list_types: HashMap::new(),
            list_elem_types: HashMap::new(),
            list_order: Vec::new(),
            builtin_types: HashMap::new(),
            builtin_order: Vec::new(),
            cane_types: HashMap::new(),
            cane_type_order: Vec::new(),
            emitted_cane_types: HashSet::new(),
            helpers: Vec::new(),
            helper_keys: HashSet::new(),
            drop_protos: Vec::new(),
            drop_defs: Vec::new(),
            drop_seen: HashSet::new(),
            fn_protos: Vec::new(),
            fn_defs: Vec::new(),
            fn_names: HashMap::new(),
            jobs: Vec::new(),
            job_keys: HashSet::new(),
            env_defs: Vec::new(),
            env_dtors: Vec::new(),
            env_keys: HashSet::new(),
            const_names: HashMap::new(),
            cur_subst: HashMap::new(),
            cur_ret: Ty::Unit,
            scopes: Vec::new(),
            loops: Vec::new(),
            task_scopes: Vec::new(),
            tmp: 0,
            safe_ops: HashSet::new(),
            any_types: HashMap::new(),
            any_order: Vec::new(),
            any_tags: HashMap::new(),
            task_types: HashMap::new(),
            task_order: Vec::new(),
            consts_needed: Vec::new(),
            label: 0,
            cell_decls: HashSet::new(),
            static_drops: Vec::new(),
        }
    }

    fn fresh(&mut self, base: &str) -> String {
        let n = self.tmp;
        self.tmp += 1;
        format!("__{}{}", base, n)
    }

    fn mangle(&mut self, ty: &Ty) -> String {
        match ty {
            Ty::Unit => "unit".into(),
            Ty::Bool => "bool".into(),
            Ty::Char => "char".into(),
            Ty::Int(w) => w.name().to_string(),
            Ty::Float(FloatWidth::F64) => "f64".into(),
            Ty::Float(FloatWidth::F32) => "f32".into(),
            Ty::Text => "text".into(),
            Ty::Bytes => "bytes".into(),
            Ty::Never => "never".into(),
            Ty::Error => "err".into(),
            Ty::Var(_) => "var".into(),
            Ty::Gen(g) => format!("g_{}", sanitize(g)),
            Ty::Named(canon, args) => {
                let base = sanitize(canon);
                if args.is_empty() {
                    base
                } else {
                    let mut parts = Vec::new();
                    for a in args.clone() {
                        parts.push(self.mangle(&a));
                    }
                    format!("{}_{}", base, parts.join("_"))
                }
            }
            Ty::Assoc { contract, self_ty, name } => {
                format!("assoc_{}_{}_{}", sanitize(contract), self.mangle(self_ty), sanitize(name))
            }
            Ty::View(t) => format!("view_{}", self.mangle(t)),
            Ty::Edit(t) => format!("edit_{}", self.mangle(t)),
            Ty::Any(c, _) => format!("any_{}", sanitize(c)),
            Ty::Task(t) => format!("task_{}", self.mangle(t)),
            Ty::Range(t) => format!("range_{}", self.mangle(t)),
            Ty::ArrayLen(n) => format!("len{}", n),
            Ty::Cane(ps, r) => {
                let mut s = String::from("cane");
                for (m, t) in ps.clone() {
                    s.push('_');
                    s.push_str(m.name());
                    s.push('_');
                    s.push_str(&self.mangle(&t));
                }
                s.push_str("_to_");
                s.push_str(&self.mangle(r));
                s
            }
        }
    }

    fn real(&self, ty: &Ty) -> Ty {
        let r = self.prog.resolve_ty(ty);
        let s = subst_ty(&r, &self.cur_subst);
        self.prog.resolve_ty(&s)
    }

    fn real_in(&self, ty: &Ty, subst: &HashMap<String, Ty>) -> Ty {
        let r = self.prog.resolve_ty(ty);
        let mut m = HashMap::new();
        for (k, v) in subst {
            let rv = self.prog.resolve_ty(v);
            m.insert(k.clone(), subst_ty(&rv, subst));
        }
        let s = subst_ty(&r, &m);
        self.prog.resolve_ty(&s)
    }

    fn ctype(&mut self, ty: &Ty) -> String {
        match ty {
            Ty::Unit | Ty::Never | Ty::Error | Ty::Var(_) | Ty::Gen(_) | Ty::ArrayLen(_) => "int64_t".into(),
            Ty::Bool => "bool".into(),
            Ty::Char => "uint32_t".into(),
            Ty::Int(w) => w.c_name().to_string(),
            Ty::Float(FloatWidth::F64) => "double".into(),
            Ty::Float(FloatWidth::F32) => "float".into(),
            Ty::Text => "crips_str".into(),
            Ty::Bytes => "crips_bytes".into(),
            Ty::View(t) => {
                let inner = self.ctype(t);
                format!("const {}*", inner)
            }
            Ty::Edit(t) => {
                let inner = self.ctype(t);
                format!("{}*", inner)
            }
            Ty::Named(canon, args) => {
                if canon == "Prelude.List" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    self.ensure_list_type(&elem)
                } else if canon == "Prelude.Box" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    let inner = self.ctype(&elem);
                    format!("{}*", inner)
                } else if canon == "Prelude.Array" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    let len = match args.get(1) {
                        Some(Ty::ArrayLen(n)) => *n,
                        _ => 0,
                    };
                    let base = self.ensure_builtin_array_type(&elem, len);
                    format!("{}*", base)
                } else if canon == "Prelude.RawPtr" {
                    "uintptr_t".into()
                } else if let Some((short, _, _)) = simd_info(&Ty::Named(canon.clone(), args.clone())) {
                    format!("crips_{}", short)
                } else if canon == "Prelude.Rc" || canon == "Prelude.Arc" || canon == "Prelude.Weak" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    let base = self.ensure_builtin_type("Shared", &elem);
                    format!("{}*", base)
                } else if canon == "Prelude.Cell" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    let base = self.ensure_builtin_type("Cell", &elem);
                    format!("{}*", base)
                } else if canon == "Prelude.CancellationToken" {
                    "crips_cancel_token*".into()
                } else if canon == "Prelude.Mutex" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    self.ensure_builtin_type("Mutex", &elem)
                } else if canon == "Prelude.RwLock" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    self.ensure_builtin_type("RwLock", &elem)
                } else if ["Prelude.MutexGuard", "Prelude.RwLockReadGuard", "Prelude.RwLockWriteGuard"]
                    .contains(&canon.as_str())
                {
                    "crips_guard".into()
                } else if canon == "Prelude.RefCell" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    let base = self.ensure_builtin_type("RefCell", &elem);
                    format!("{}*", base)
                } else if canon == "Prelude.Arena" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    let base = self.ensure_builtin_type("Arena", &elem);
                    format!("{}*", base)
                } else if canon == "Prelude.Map" {
                    let k = args.first().cloned().unwrap_or(Ty::Error);
                    let v = args.get(1).cloned().unwrap_or(Ty::Error);
                    let base = self.ensure_builtin_type2("Map", &k, &v);
                    format!("{}*", base)
                } else if canon == "Prelude.Set" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    let base = self.ensure_builtin_type("Set", &elem);
                    format!("{}*", base)
                } else if canon == "Prelude.Deque" {
                    let elem = args.first().cloned().unwrap_or(Ty::Error);
                    let base = self.ensure_builtin_type("Deque", &elem);
                    format!("{}*", base)
                } else {
                    let key = self.type_key(canon, args);
                    if !self.named.contains_key(&key) {
                        let short = canon.rsplit('.').next().unwrap_or(canon);
                        let c_name = format!("crips_{}_{}", sanitize(short), sanitize(&key));
                        if !self.prog.blueprints.contains_key(canon) {
                            self.error(format!("unknown blueprint {} in native codegen", canon));
                        }
                        self.named.insert(
                            key.clone(),
                            NamedInst { key: key.clone(), canon: canon.clone(), args: args.clone(), c_name: c_name.clone() },
                        );
                        self.named_order.push(key.clone());
                    }
                    self.named[&key].c_name.clone()
                }
            }
            Ty::Assoc { name, contract, self_ty } => {
                self.error(format!(
                    "unresolved associated type '{}::{}' for {} in native codegen",
                    contract.rsplit('.').next().unwrap_or(contract),
                    name,
                    ty_display(self_ty)
                ));
                "int64_t".into()
            }
            Ty::Range(_) => "crips_range".into(),
            Ty::Cane(ps, ret) => self.ensure_cane_type(ps, ret),
            Ty::Any(c, args) => {
                let mut key = sanitize(c);
                for a in args {
                    key.push('_');
                    let m = self.mangle(a);
                    key.push_str(&m);
                }
                if let Some(n) = self.any_types.get(&key) {
                    return n.clone();
                }
                let name = format!("crips_Any_{}", sanitize(&key));
                self.any_types.insert(key, name.clone());
                self.any_order.push(name.clone());
                name
            }
            Ty::Task(t) => {
                let m = self.mangle(t);
                if let Some((n, _)) = self.task_types.get(&m) {
                    return n.clone();
                }
                let name = format!("crips_Task_{}", sanitize(&m));
                self.task_types.insert(m.clone(), (name.clone(), (**t).clone()));
                self.task_order.push(m);
                name
            }
        }
    }

    fn type_key(&mut self, canon: &str, args: &[Ty]) -> String {
        let mut parts = vec![sanitize(canon)];
        for a in args {
            parts.push(self.mangle(a));
        }
        parts.join("_")
    }

    fn error(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        if !self.errors.contains(&m) {
            self.errors.push(m);
        }
    }

    fn ensure_builtin_type(&mut self, kind: &str, elem: &Ty) -> String {
        self.ensure_builtin_type2(kind, elem, &Ty::Error)
    }

    fn ensure_builtin_type2(&mut self, kind: &str, elem: &Ty, elem2: &Ty) -> String {
        let m1 = self.mangle(elem);
        let m2 = if matches!(elem2, Ty::Error) { String::new() } else { format!("_{}", self.mangle(elem2)) };
        let key = format!("{}_{}{}", sanitize(kind), m1, m2);
        if let Some(inst) = self.builtin_types.get(&key) {
            return inst.c_name.clone();
        }
        let c_name = format!("crips_{}_{}{}", sanitize(kind), sanitize(&m1), if m2.is_empty() { String::new() } else { sanitize(&m2) });
        self.builtin_types.insert(
            key.clone(),
            BuiltinTypeInst {
                key: key.clone(),
                kind: kind.to_string(),
                elem: elem.clone(),
                elem2: elem2.clone(),
                array_len: 0,
                c_name: c_name.clone(),
            },
        );
        self.builtin_order.push(key);
        let _ = self.ctype(elem);
        if !matches!(elem2, Ty::Error) {
            let _ = self.ctype(elem2);
        }
        c_name
    }

    fn ensure_builtin_array_type(&mut self, elem: &Ty, len: usize) -> String {
        let m = self.mangle(elem);
        let key = format!("Array_{}_{}", m, len);
        if let Some(inst) = self.builtin_types.get(&key) {
            return inst.c_name.clone();
        }
        let c_name = format!("crips_Array_{}_{}", sanitize(&m), len);
        self.builtin_types.insert(
            key.clone(),
            BuiltinTypeInst {
                key: key.clone(),
                kind: "Array".to_string(),
                elem: elem.clone(),
                elem2: Ty::Error,
                array_len: len,
                c_name: c_name.clone(),
            },
        );
        self.builtin_order.push(key);
        let _ = self.ctype(elem);
        c_name
    }

    fn cane_sig_ready_before_named_defs(&self, ty: &Ty) -> bool {
        let r = self.prog.resolve_ty(ty);
        match r {
            Ty::Unit
            | Ty::Bool
            | Ty::Char
            | Ty::Int(_)
            | Ty::Float(_)
            | Ty::Text
            | Ty::Bytes
            | Ty::Never
            | Ty::Error
            | Ty::Range(_)
            | Ty::View(_)
            | Ty::Edit(_) => true,
            Ty::Named(c, _)
                if c == "Prelude.RawPtr"
                    || is_simd_canon(&c)
                    || matches!(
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
                    ) =>
            {
                true
            }
            Ty::Cane(ps, ret) => {
                ps.iter().all(|(_, t)| self.cane_sig_ready_before_named_defs(t))
                    && self.cane_sig_ready_before_named_defs(&ret)
            }
            _ => false,
        }
    }

    fn ensure_cane_type(&mut self, ps: &[(Mode, Ty)], ret: &Ty) -> String {
        let mut key = String::new();
        for (m, t) in ps {
            key.push_str(m.name());
            key.push('_');
            let mg = self.mangle(t);
            key.push_str(&mg);
            key.push('_');
        }
        key.push_str("to_");
        let rm = self.mangle(ret);
        key.push_str(&rm);
        if let Some(inst) = self.cane_types.get(&key) {
            return inst.c_name.clone();
        }
        let c_name = format!("crips_Cane_{}", sanitize(&key));
        self.cane_types.insert(
            key.clone(),
            CaneTypeInst { key: key.clone(), c_name: c_name.clone(), params: ps.to_vec(), ret: ret.clone() },
        );
        self.cane_type_order.push(key);
        c_name
    }

    fn emit_cane_typedef(&mut self, key: &str, out: &mut String) {
        if self.emitted_cane_types.contains(key) {
            return;
        }
        self.emitted_cane_types.insert(key.to_string());
        let inst = match self.cane_types.get(key) {
            Some(i) => i.clone(),
            None => return,
        };
        let params: Vec<String> = inst
            .params
            .iter()
            .map(|(m, t)| self.ctype(&self.param_eff(t, *m)))
            .collect();
        let ret = self.ctype(&inst.ret);
        let mut sig = vec!["void* env".to_string()];
        for (i, p) in params.iter().enumerate() {
            sig.push(format!("{} p{}", p, i));
        }
        out.push_str(&format!(
            "typedef struct {{ {} (*fn)({}); void* env; }} {};\n",
            ret,
            sig.join(", "),
            inst.c_name
        ));
    }

    fn ensure_list_type(&mut self, elem: &Ty) -> String {
        let m = self.mangle(elem);
        if let Some(n) = self.list_types.get(&m) {
            return n.clone();
        }
        let name = format!("crips_List_{}", sanitize(&m));
        self.list_types.insert(m.clone(), name.clone());
        self.list_elem_types.insert(m.clone(), elem.clone());
        self.list_order.push(m.clone());
        // register elem type
        let _ = self.ctype(elem);
        name
    }

    fn list_name(&mut self, elem: &Ty) -> String {
        self.ensure_list_type(elem)
    }

    // ------------------------------------------------------------------
    // Helper functions (clone / eq / display / list operations)
    // ------------------------------------------------------------------

    /// Tail-recursion accumulator optimization for self-recursive unsigned `+`.
    /// For unsigned addition all terms are non-negative, so reassociating checked
    /// additions (a + b) + c preserves both the value and the overflow condition.
    fn try_emit_accum_loop(
        &mut self,
        info: &CaneInfo,
        fn_name: &str,
        params_c: &[String],
        param_names: &[String],
        ret_cty: &str,
    ) -> Option<String> {
        let ret = self.cur_ret.clone();
        let unsigned = match &ret {
            Ty::Int(w) if !w.signed() => true,
            _ => false,
        };
        if !unsigned || info.type_params.len() > 0 || info.def.body.len() != 1 {
            return None;
        }
        let ife = &info.def.body[0];
        let (cond, then_b, else_b) = match &ife.kind {
            ExprKind::If { cond, then_branch, else_branch } => (cond, then_branch, else_branch),
            _ => return None,
        };
        let find_sum = |cg: &Self, e: &Expr| -> Option<(Vec<Expr>, Expr, u32)> {
            if let ExprKind::Call(callee, args) = &e.kind {
                if args.len() == 2 {
                    let name = match &callee.kind {
                        ExprKind::Var(n) => match cg.prog.resolved.get(&callee.id).or_else(|| cg.prog.resolved.get(&e.id)) {
                            Some(Resolve::Builtin(b)) => b.clone(),
                            _ => n.clone(),
                        },
                        _ => String::new(),
                    };
                    if name == "+" {
                        if let ExprKind::Call(c2, targs) = &args[1].kind {
                            let is_self = match &c2.kind {
                                ExprKind::Var(_) => matches!(
                                    cg.prog.resolved.get(&c2.id),
                                    Some(Resolve::Cane { canon }) if canon == &info.canon
                                ),
                                _ => false,
                            };
                            if is_self && targs.len() == info.sig.params.len() {
                                return Some((targs.clone(), args[0].clone(), e.id));
                            }
                        }
                    }
                }
            }
            None
        };
        let (base_cond_true, rec_then, base_expr, tail_args, left_expr, sum_id) = if let Some((targs, left, sid)) = find_sum(self, else_b) {
            (true, false, (**then_b).clone(), targs, left, sid)
        } else if let Some((targs, left, sid)) = find_sum(self, then_b) {
            (false, true, (**else_b).clone(), targs, left, sid)
        } else {
            return None;
        };
        let accum_safe = self.safe_ops.contains(&sum_id);
        // `params_c` is formatted "ct p0" strings; keep signature for caller; build body expression.
        let _ = params_c;
        let cond_c = self.build_expr(cond);
        let base_c = self.build_expr(&base_expr);
        let left_c = self.build_expr(&left_expr);
        let mut tail_c = Vec::new();
        for a in &tail_args {
            tail_c.push(self.build_expr(a));
        }
        let base_cond = if base_cond_true { cond_c } else { format!("(!({}))", cond_c) };
        let ct = ret_cty;
        let mut s = format!(
            "static {} {}({}) {{ (void)0; ",
            ct,
            fn_name,
            {
                let names: Vec<String> = (0..info.sig.params.len()).map(|i| format!("p{}", i)).collect();
                // The signature is re-created by caller from `params_c`; here we only need names bound as parameters.
                // Use the real parameter list from the signature strings captured in self via caller.
                let _ = names;
                String::new()
            }
        );
        // Better: return an expression body to be wrapped by caller? Caller expects complete function def,
        // so reconstruct parameter declarations from params_c stored in `self.scopes`.
        s.clear();
        let mut plist = Vec::new();
        for (i, name) in param_names.iter().enumerate() {
            let ty = info.sig.params.get(i).map(|p| self.param_eff(&self.real(&p.ty), p.mode)).unwrap_or(Ty::Unit);
            plist.push(format!("{} {}", self.ctype(&ty), name));
        }
        let _ = params_c;
        let mut out = if accum_safe {
            format!(
                "static {} {}({}) {{ {} __acc = 0; while (1) {{ if ({}) {{ return __acc + {}; }} {} __l = {}; ",
                ct, fn_name, plist.join(", "), ct, base_cond, base_c, ct, left_c
            )
        } else {
            format!(
                "static {} {}({}) {{ {} __acc = 0; {} __res = 0; while (1) {{ if ({}) {{ {} __b = {}; if (__builtin_add_overflow(__acc, __b, &__res)) crips_panic(\"integer overflow\"); return __res; }} {} __l = {}; ",
                ct, fn_name, plist.join(", "), ct, ct, base_cond, ct, base_c, ct, left_c
            )
        };
        for (i, tc) in tail_c.iter().enumerate() {
            out.push_str(&format!("{} __t{} = {}; ", ct, i, tc));
        }
        if accum_safe {
            out.push_str("__acc = __acc + __l; ");
        } else {
            out.push_str("if (__builtin_add_overflow(__acc, __l, &__res)) crips_panic(\"integer overflow\"); __acc = __res; ");
        }
        for i in 0..tail_c.len() {
            out.push_str(&format!("{} = __t{}; ", param_names[i], i));
        }
        out.push_str("} }");
        let _ = rec_then;
        Some(out)
    }

    fn release_impl_for(&self, ty: &Ty) -> Option<(usize, HashMap<String, Ty>)> {
        for (idx, imp) in self.prog.impls.iter().enumerate() {
            if imp.contract != "Release" || !imp.methods.contains_key("release") {
                continue;
            }
            let mut m = HashMap::new();
            if match_impl_ty(&imp.ty, ty, &mut m) {
                return Some((idx, m));
            }
        }
        None
    }

    fn ty_needs_drop(&self, ty: &Ty) -> bool {
        let mut seen = HashSet::new();
        self.ty_needs_drop_rec(ty, &mut seen)
    }

    fn ty_needs_drop_rec(&self, ty: &Ty, seen: &mut HashSet<String>) -> bool {
        let real = self.prog.resolve_ty(ty);
        let key = format!("{:?}", real);
        if !seen.insert(key) {
            return false;
        }
        match &real {
            Ty::Text => true,
            Ty::Bytes => true,
            Ty::Cane(_, _) => true,
            Ty::Named(canon, _)
                if canon == "Prelude.Box"
                    || canon == "Prelude.List"
                    || canon == "Prelude.Rc"
                    || canon == "Prelude.Arc"
                    || canon == "Prelude.Weak"
                    || canon == "Prelude.Cell"
                    || canon == "Prelude.RefCell"
                    || canon == "Prelude.Arena"
                    || canon == "Prelude.Map"
                    || canon == "Prelude.Set"
                    || canon == "Prelude.Deque"
                    || canon == "Prelude.Array" =>
            {
                true
            }
            Ty::Named(canon, _)
                if matches!(
                    canon.as_str(),
                    "Prelude.Mutex"
                        | "Prelude.RwLock"
                        | "Prelude.MutexGuard"
                        | "Prelude.RwLockReadGuard"
                        | "Prelude.RwLockWriteGuard"
                ) =>
            {
                true
            }
            Ty::Named(canon, args) => {
                if self.release_impl_for(&real).is_some() {
                    return true;
                }
                let bp = match self.prog.blueprints.get(canon) {
                    Some(b) => b,
                    None => return false,
                };
                let mut map = HashMap::new();
                for (i, tp) in bp.type_params.iter().enumerate() {
                    map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
                }
                match &bp.kind {
                    BlueprintKindInfo::Record(fields) => fields
                        .iter()
                        .any(|f| self.ty_needs_drop_rec(&subst_ty(&f.ty, &map), seen)),
                    BlueprintKindInfo::Choice(cases) => cases.iter().any(|c| {
                        c.fields.iter().any(|f| self.ty_needs_drop_rec(&subst_ty(&f.ty, &map), seen))
                    }),
                }
            }
            _ => false,
        }
    }

    fn ty_has_text(&self, ty: &Ty) -> bool {
        let mut seen = HashSet::new();
        self.ty_has_text_rec(ty, &mut seen)
    }

    fn ty_has_text_rec(&self, ty: &Ty, seen: &mut HashSet<String>) -> bool {
        let real = self.real(ty);
        let key = format!("{:?}", real);
        if !seen.insert(key) {
            return false;
        }
        match &real {
            Ty::Text => true,
            Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Box" || c == "Prelude.Array" => {
                a.first().map(|t| self.ty_has_text_rec(t, seen)).unwrap_or(false)
            }
            Ty::Named(c, _)
                if c == "Prelude.RawPtr"
                    || c == "Prelude.Rc"
                    || c == "Prelude.Arc"
                    || c == "Prelude.Weak"
                    || c == "Prelude.Cell"
                    || c == "Prelude.RefCell"
                    || c == "Prelude.Arena"
                    || c == "Prelude.Map"
                    || c == "Prelude.Set"
                    || c == "Prelude.Deque" =>
            {
                false
            }
            Ty::Named(c, args) => {
                let bp = match self.prog.blueprints.get(c) {
                    Some(b) => b,
                    None => return false,
                };
                let mut map = HashMap::new();
                for (i, tp) in bp.type_params.iter().enumerate() {
                    map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
                }
                match &bp.kind {
                    BlueprintKindInfo::Record(fs) => fs
                        .iter()
                        .any(|f| self.ty_has_text_rec(&subst_ty(&f.ty, &map), seen)),
                    BlueprintKindInfo::Choice(cs) => cs
                        .iter()
                        .any(|c| c.fields.iter().any(|f| self.ty_has_text_rec(&subst_ty(&f.ty, &map), seen))),
                }
            }
            _ => false,
        }
    }

    fn ensure_walk_helper(&mut self, ty: &Ty, escape: bool) -> String {
        let real = self.real(ty);
        if !self.ty_has_text(&real) {
            return String::new();
        }
        if matches!(real, Ty::Text) {
            return if escape { "crips_text_escape_val".into() } else { "crips_text_adopt_val".into() };
        }
        let m = self.mangle(&real);
        let prefix = if escape { "esc" } else { "adopt" };
        let key = format!("{}_{}", prefix, m);
        let fname = format!("crips_{}_{}", prefix, sanitize(&m));
        if self.helper_keys.contains(&key) {
            return fname;
        }
        let cty = self.ctype(&real);
        let proto = if escape {
            format!("static {} {}({} v, int to_caller);", cty, fname, cty)
        } else {
            format!("static {} {}({} v);", cty, fname, cty)
        };
        self.helper_keys.insert(key.clone());
        self.helpers.push((key.clone(), proto, String::new()));
        let body = self.build_walk_body(&real, escape);
        let def = if escape {
            format!("static {} {}({} v, int to_caller) {{ (void)to_caller; {} return v; }}", cty, fname, cty, body)
        } else {
            format!("static {} {}({} v) {{ {} return v; }}", cty, fname, cty, body)
        };
        if let Some(h) = self.helpers.iter_mut().find(|(k, _, _)| k == &key) {
            h.2 = def;
        }
        fname
    }

    fn build_walk_body(&mut self, ty: &Ty, escape: bool) -> String {
        let call_args = if escape { ", to_caller" } else { "" };
        match ty {
            Ty::Named(c, args) if c == "Prelude.List" => {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let h = self.ensure_walk_helper(&elem, escape);
                if h.is_empty() {
                    return String::new();
                }
                format!(
                    "for (size_t __wi = 0; __wi < v.len; __wi++) v.data[__wi] = {}(v.data[__wi]{}); ",
                    h, call_args
                )
            }
            Ty::Named(c, args) if c == "Prelude.Box" => {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let h = self.ensure_walk_helper(&elem, escape);
                if h.is_empty() {
                    return String::new();
                }
                format!("if (v) *v = {}(*v{}); ", h, call_args)
            }
            Ty::Named(c, args) if c == "Prelude.Array" => {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let h = self.ensure_walk_helper(&elem, escape);
                if h.is_empty() {
                    return String::new();
                }
                format!(
                    "if (v) for (size_t __wi = 0; __wi < v->len; __wi++) v->data[__wi] = {}(v->data[__wi]{}); ",
                    h, call_args
                )
            }
            Ty::Named(c, args) => {
                let bp = match self.prog.blueprints.get(c).cloned() {
                    Some(b) => b,
                    None => return String::new(),
                };
                let mut map = HashMap::new();
                for (i, tp) in bp.type_params.iter().enumerate() {
                    map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
                }
                match &bp.kind {
                    BlueprintKindInfo::Record(fields) => {
                        let fs: Vec<(String, Ty)> = fields
                            .iter()
                            .map(|f| (f.name.clone(), subst_ty(&f.ty, &map)))
                            .collect();
                        let mut body = String::new();
                        for (name, fty) in fs {
                            let h = self.ensure_walk_helper(&fty, escape);
                            if !h.is_empty() {
                                let cfn = format!("f_{}", sanitize(&name));
                                body.push_str(&format!("v.{} = {}(v.{}{}); ", cfn, h, cfn, call_args));
                            }
                        }
                        body
                    }
                    BlueprintKindInfo::Choice(cases) => {
                        let cs: Vec<(String, usize, Vec<(String, Ty)>)> = cases
                            .iter()
                            .map(|c| {
                                (
                                    c.name.clone(),
                                    c.tag,
                                    c.fields.iter().map(|f| (f.name.clone(), subst_ty(&f.ty, &map))).collect(),
                                )
                            })
                            .collect();
                        let mut body = String::from("switch (v.tag) { ");
                        for (cname, tag, fields) in cs {
                            let mut case_body = String::new();
                            for (fname, fty) in fields {
                                let h = self.ensure_walk_helper(&fty, escape);
                                if !h.is_empty() {
                                    let cfn = format!("f_{}", sanitize(&fname));
                                    case_body.push_str(&format!(
                                        "v.u.c_{}.{} = {}(v.u.c_{}.{}{}); ",
                                        sanitize(&cname), cfn, h, sanitize(&cname), cfn, call_args
                                    ));
                                }
                            }
                            body.push_str(&format!("case {}: {{ {} break; }} ", tag, case_body));
                        }
                        body.push_str("} ");
                        body
                    }
                }
            }
            _ => String::new(),
        }
    }

    fn walk_wrap(&mut self, ty: &Ty, expr: &str, escape: bool, to_caller: bool) -> String {
        if !self.ty_has_text(ty) {
            return expr.to_string();
        }
        let real = self.real(ty);
        if matches!(real, Ty::Text) {
            return if escape {
                format!("crips_text_escape_val({}, {})", expr, if to_caller { 1 } else { 0 })
            } else {
                format!("crips_text_adopt_val({})", expr)
            };
        }
        let h = self.ensure_walk_helper(&real, escape);
        if escape {
            format!("{}({}, {})", h, expr, if to_caller { 1 } else { 0 })
        } else {
            format!("{}({})", h, expr)
        }
    }

    fn ensure_drop_helper(&mut self, ty: &Ty) -> String {
        let real = self.real(ty);
        if !self.ty_needs_drop(&real) {
            return String::new();
        }
        let m = self.mangle(&real);
        let key = format!("drop_{}", m);
        let fname = format!("crips_drop_{}", sanitize(&m));
        if self.drop_seen.contains(&key) {
            return fname;
        }
        self.drop_seen.insert(key);
        let cty = self.ctype(&real);
        let guard = format!("crips_DropGuard_{}", sanitize(&m));
        let cleanup = format!("crips_dropguard_{}", sanitize(&m));
        self.drop_protos.push(format!("static void {}({}* v);", fname, cty));
        let mut body = String::new();
        if let Some((idx, mut map)) = self.release_impl_for(&real) {
            map.insert("Self".to_string(), real.clone());
            let f = self.request_impl(idx, "release", &map);
            body.push_str(&format!("{}(v); ", f));
        }
        if matches!(&real, Ty::Text) {
            body.push_str("crips_text_release(v); ");
        } else if matches!(&real, Ty::Cane(_, _)) {
            body.push_str("if (v && v->env) { crips_env_release(v->env); v->env = NULL; } ");
        } else if matches!(&real, Ty::Bytes) {
            body.push_str("crips_xfree(v->p); v->p = NULL; v->len = 0; ");
        } else if let Ty::Named(canon, args) = &real {
            if canon == "Prelude.Box" {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let h = self.ensure_drop_helper(&self.real(&elem));
                if h.is_empty() {
                    body.push_str("if (v && *v) { crips_xfree(*v); *v = NULL; } ");
                } else {
                    body.push_str(&format!(
                        "if (v && *v) {{ {}(*v); crips_xfree(*v); *v = NULL; }} ",
                        h
                    ));
                }
            } else if canon == "Prelude.List" {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let h = self.ensure_drop_helper(&self.real(&elem));
                body.push_str("if (v->data) { ");
                if !h.is_empty() {
                    body.push_str(&format!(
                        "for (size_t __di = 0; __di < v->len; __di++) {{ {}(&v->data[__di]); }} ",
                        h
                    ));
                }
                body.push_str("crips_xfree(v->data); } v->data = NULL; v->len = 0; v->cap = 0; ");
            } else if canon == "Prelude.Rc" || canon == "Prelude.Arc" {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Shared", &elem);
                let h = self.ensure_drop_helper(&self.real(&elem));
                body.push_str(&format!(
                    "if (v && *v) {{ {}* __p = *v; *v = NULL; if (atomic_fetch_sub(&__p->strong, 1) == 1) {{ ",
                    base
                ));
                if !h.is_empty() {
                    body.push_str(&format!("{}(&__p->value); ", h));
                }
                body.push_str("if (atomic_load(&__p->weak) == 0) crips_xfree(__p); } } ");
            } else if canon == "Prelude.Weak" {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Shared", &elem);
                body.push_str(&format!(
                    "if (v && *v) {{ {}* __p = *v; *v = NULL; if (atomic_fetch_sub(&__p->weak, 1) == 1 && atomic_load(&__p->strong) == 0) crips_xfree(__p); }} ",
                    base
                ));
            } else if canon == "Prelude.Cell" || canon == "Prelude.RefCell" {
                let kind = if canon == "Prelude.Cell" { "Cell" } else { "RefCell" };
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type(kind, &elem);
                let h = self.ensure_drop_helper(&self.real(&elem));
                body.push_str(&format!(
                    "if (v && *v) {{ {}* __p = *v; *v = NULL; if (atomic_fetch_sub(&__p->refs, 1) == 1) {{ ",
                    base
                ));
                if !h.is_empty() {
                    body.push_str(&format!("{}(&__p->value); ", h));
                }
                body.push_str("crips_xfree(__p); } } ");
            } else if canon == "Prelude.Arena" {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Arena", &elem);
                let h = self.ensure_drop_helper(&self.real(&elem));
                body.push_str(&format!("if (v && *v) {{ {}* __p = *v; *v = NULL; ", base));
                if !h.is_empty() {
                    body.push_str(&format!(
                        "for (size_t __ai = 0; __ai < __p->len; __ai++) {{ {}(&__p->data[__ai]); }} ",
                        h
                    ));
                }
                body.push_str("crips_xfree(__p->data); crips_xfree(__p); } ");
            } else if canon == "Prelude.Map" {
                let k = args.first().cloned().unwrap_or(Ty::Error);
                let val = args.get(1).cloned().unwrap_or(Ty::Error);
                let base = self.ensure_map_ops(&k, &val);
                body.push_str(&format!(
                    "if (v && *v) {{ {}* __p = *v; *v = NULL; {}_clear(__p); crips_xfree(__p); }} ",
                    base, base
                ));
            } else if canon == "Prelude.Set" {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let base = self.ensure_set_ops(&elem);
                body.push_str(&format!(
                    "if (v && *v) {{ {}* __p = *v; *v = NULL; {}_clear(__p); crips_xfree(__p); }} ",
                    base, base
                ));
            } else if canon == "Prelude.Deque" {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Deque", &elem);
                let h = self.ensure_drop_helper(&self.real(&elem));
                let bp = format!("{}*", base);
                body.push_str(&format!("if (v && *v) {{ {} __p = *v; *v = NULL; ", bp));
                if !h.is_empty() {
                    body.push_str(&format!(
                        "for (size_t __di = 0; __di < __p->len; __di++) {{ size_t __dq = (__p->head + __di) % (__p->cap ? __p->cap : 1); {}(&__p->data[__dq]); }} ",
                        h
                    ));
                }
                body.push_str("crips_xfree(__p->data); crips_xfree(__p); } ");
            } else if canon == "Prelude.Array" {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let len = match args.get(1) {
                    Some(Ty::ArrayLen(n)) => *n,
                    _ => 0,
                };
                let base = self.ensure_builtin_array_type(&elem, len);
                let h = self.ensure_drop_helper(&self.real(&elem));
                let bp = format!("{}*", base);
                body.push_str(&format!("if (v && *v) {{ {} __p = *v; *v = NULL; ", bp));
                if !h.is_empty() {
                    body.push_str(&format!(
                        "for (size_t __ai = 0; __ai < __p->len; __ai++) {{ {}(&__p->data[__ai]); }} ",
                        h
                    ));
                }
                body.push_str("crips_xfree(__p->data); crips_xfree(__p); } ");
            } else if matches!(
                canon.as_str(),
                "Prelude.MutexGuard" | "Prelude.RwLockReadGuard" | "Prelude.RwLockWriteGuard"
            ) {
                body.push_str("if (v) { crips_guard_release(v); } ");
            } else if canon == "Prelude.Mutex" || canon == "Prelude.RwLock" {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let h = self.ensure_drop_helper(&self.real(&elem));
                if !h.is_empty() {
                    body.push_str(&format!("if (v) {{ {}(&v->value); }} ", h));
                }
                if canon == "Prelude.Mutex" {
                    body.push_str("if (v && v->mu) { pthread_mutex_destroy(v->mu); crips_xfree(v->mu); v->mu = NULL; } ");
                } else {
                    body.push_str("if (v && v->rw) { pthread_rwlock_destroy(v->rw); crips_xfree(v->rw); v->rw = NULL; } ");
                }
            }
        }
        if let Ty::Named(canon, args) = &real {
            if let Some(bp) = self.prog.blueprints.get(canon).cloned() {
                let mut map = HashMap::new();
                for (i, tp) in bp.type_params.iter().enumerate() {
                    map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
                }
                match &bp.kind {
                    BlueprintKindInfo::Record(fields) => {
                        for f in fields {
                            let ft = self.real(&subst_ty(&f.ty, &map));
                            let h = self.ensure_drop_helper(&ft);
                            if !h.is_empty() {
                                body.push_str(&format!("{}(&v->f_{}); ", h, sanitize(&f.name)));
                            }
                        }
                    }
                    BlueprintKindInfo::Choice(cases) => {
                        if !cases.is_empty() {
                            body.push_str("switch (v->tag) { ");
                            for c in cases {
                                body.push_str(&format!("case {}: ", c.tag));
                                for f in &c.fields {
                                    let ft = self.real(&subst_ty(&f.ty, &map));
                                    let h = self.ensure_drop_helper(&ft);
                                    if !h.is_empty() {
                                        body.push_str(&format!("{}(&v->u.c_{}.f_{}); ", h, sanitize(&c.name), sanitize(&f.name)));
                                    }
                                }
                                body.push_str("break; ");
                            }
                            body.push_str("} ");
                        }
                    }
                }
            }
        }
        self.drop_defs.push(format!(
            "typedef struct {{ {} value; int alive; }} {};\nstatic void {}({}* g) {{ if (g->alive) {{ g->alive = 0; {}(&g->value); }} }}\nstatic void {}({}* v) {{ if (!v) return; {} }}\n",
            cty, guard, cleanup, guard, fname, fname, cty, body
        ));
        fname
    }

    fn make_guard(&mut self, ty: &Ty, init_expr: &str) -> Option<(String, String, String)> {
        let real = self.real(ty);
        if !self.ty_needs_drop(&real) {
            return None;
        }
        self.ensure_drop_helper(&real);
        let init_expr = self.walk_wrap(&real, init_expr, false, false);
        let m = sanitize(&self.mangle(&real));
        let guard_ty = format!("crips_DropGuard_{}", m);
        let cleanup = format!("crips_dropguard_{}", m);
        let gv = self.fresh("dg");
        let stmt = format!(
            "__attribute__((cleanup({}))) {} {} = {{ .value = {}, .alive = 1 }}; ",
            cleanup, guard_ty, gv, init_expr
        );
        let c_name = format!("{}.value", gv);
        Some((stmt, c_name, gv))
    }

    fn moved_mark_stmt(&self, e: &Expr) -> String {
        if let ExprKind::Var(name) = &e.kind {
            if let Some(vi) = self.lookup_var(name) {
                if vi.is_cell {
                    return String::new();
                }
                if let Some(g) = vi.guard {
                    return format!("{}.alive = 0; ", g);
                }
            }
        }
        String::new()
    }

    fn ensure_cell_drop_wrapper(&mut self, ty: &Ty) -> String {
        let real = self.real(ty);
        if !self.ty_needs_drop(&real) {
            return "NULL".into();
        }
        let drop_h = self.ensure_drop_helper(&real);
        if drop_h.is_empty() {
            return "NULL".into();
        }
        let m = self.mangle(&real);
        let key = format!("celldrop_{}", m);
        let fname = format!("crips_celldrop_{}", sanitize(&m));
        if self.helper_keys.contains(&key) {
            return fname;
        }
        let ct = self.ctype(&real);
        self.helper_keys.insert(key.clone());
        let proto = format!("static void {}(void* p);", fname);
        let def = format!("static void {}(void* p) {{ {}* v = ({}*)p; {}(v); }}", fname, ct, ct, drop_h);
        self.helpers.push((key, proto, def));
        fname
    }

    fn cell_clone_read(&mut self, vi: &VarInfo) -> Option<String> {
        let real = self.real(&vi.ty);
        if self.is_ptr_like(&real) || !self.ty_needs_drop(&real) {
            return None;
        }
        let h = self.ensure_helper("clone", &real);
        let ct = self.ctype(&real);
        let p = vi.c_name.clone();
        let cv = self.fresh("cv");
        Some(format!(
            "({{ crips_cell_lock({p}); {ct} {cv} = {h}(*({p})); crips_cell_unlock({p}); {cv}; }})",
            p = p,
            ct = ct,
            cv = cv
        ))
    }

    fn build_owned_expr(&mut self, e: &Expr) -> String {
        if let ExprKind::Var(name) = &e.kind {
            if let Some(vi) = self.lookup_var(name) {
                if vi.is_cell {
                    if let Some(clone) = self.cell_clone_read(&vi) {
                        return clone;
                    }
                }
            }
        }
        self.build_expr(e)
    }

    fn build_owned_val(&mut self, e: &Expr) -> String {
        if let ExprKind::Var(name) = &e.kind {
            if let Some(vi) = self.lookup_var(name) {
                if vi.is_cell {
                    if let Some(clone) = self.cell_clone_read(&vi) {
                        return clone;
                    }
                }
            }
        }
        self.build_val(e)
    }

    fn build_owned_expected_val(&mut self, e: &Expr, expected: &Ty) -> String {
        let et = self.real(expected);
        if !matches!(et, Ty::Any(_, _)) {
            if let ExprKind::Var(name) = &e.kind {
                if let Some(vi) = self.lookup_var(name) {
                    if vi.is_cell {
                        if let Some(clone) = self.cell_clone_read(&vi) {
                            return clone;
                        }
                    }
                }
            }
        }
        self.build_expected_val(e, expected)
    }

    fn maybe_clone_value(&mut self, ty: &Ty, expr: String) -> String {
        let r = self.real(ty);
        if !self.is_ptr_like(&r) && self.ty_needs_drop(&r) {
            let h = self.ensure_helper("clone", &r);
            format!("{}({})", h, expr)
        } else {
            expr
        }
    }

    /// Value being stored into an owned destination. If the source expression
    /// is a borrowed view of a non-Copy type, deep-clone it so the destination
    /// owns an independent value; then adopt it out of the temporary frame.
    fn stored_value(&mut self, src: &Expr, expected: &Ty, code: String) -> String {
        let exp = self.real(expected);
        let at = self.real(&self.prog.expr_type(src.id));
        let borrowed = matches!(at, Ty::View(_) | Ty::Edit(_));
        let code = if borrowed && !self.is_ptr_like(&exp) && self.ty_needs_drop(&exp) {
            let h = self.ensure_helper("clone", &exp);
            format!("{}({})", h, code)
        } else {
            code
        };
        self.walk_wrap(&exp, &code, false, false)
    }

    fn drop_value_stmt(&mut self, ty: &Ty, expr: &str) -> String {
        let real = self.real(ty);
        let h = self.ensure_drop_helper(&real);
        if h.is_empty() {
            String::new()
        } else {
            format!("{}(&({})); ", h, expr)
        }
    }

    fn guard_cleanup_pre(&self, e: &Expr) -> String {
        // Disable cleanup for a local captured by a closure (capture copies the value).
        if let Some(name) = place_var_name(e) {
            if let Some(vi) = self.lookup_var(&name) {
                if let Some(g) = vi.guard {
                    return format!("{}.alive = 0; ", g);
                }
            }
        }
        String::new()
    }

    fn ensure_helper(&mut self, kind: &str, ty: &Ty) -> String {
        let m = self.mangle(ty);
        let key = format!("{}_{}", kind, m);
        let fname = format!("crips_{}_{}", kind, sanitize(&m));
        if self.helper_keys.contains(&key) {
            return fname;
        }
        let cty = self.ctype(ty);
        let proto = match kind {
            "clone" => format!("static {} {}({} v);", cty, fname, cty),
            "eq" => format!("static inline __attribute__((always_inline)) bool {}({} a, {} b);", fname, cty, cty),
            "hash" => format!("static inline __attribute__((always_inline)) uint64_t {}({} v);", fname, cty),
            "disp" => format!("static crips_str {}({} v);", fname, cty),
            _ => format!("static {} {}({} v);", cty, fname, cty),
        };
        self.helper_keys.insert(key.clone());
        self.helpers.push((key.clone(), proto, String::new()));
        let mut def = self.build_helper(kind, ty, &fname, &cty);
        if kind == "eq" || kind == "hash" {
            def = def.replacen("static ", "static inline __attribute__((always_inline)) ", 1);
        }
        if let Some(h) = self.helpers.iter_mut().find(|(k, _, _)| k == &key) {
            h.2 = def;
        }
        fname
    }

    fn build_helper(&mut self, kind: &str, ty: &Ty, fname: &str, cty: &str) -> String {
        match kind {
            "clone" => {
                let body = match ty {
                    Ty::Unit | Ty::Bool | Ty::Char | Ty::Int(_) | Ty::Float(_) | Ty::Never | Ty::Error | Ty::Range(_) => "return v;".to_string(),
                    Ty::Text => "return crips_str_clone(v);".to_string(),
                    Ty::Bytes => "return crips_bytes_clone(v);".to_string(),
                    Ty::Named(canon, args) if canon == "Prelude.List" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let helper = self.ensure_list_clone(&elem);
                        format!("return {}(v);", helper)
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Box" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone", &elem);
                        let ec = self.ctype(&elem);
                        format!("if (!v) return 0; {}* p = ({}*)crips_xmalloc(sizeof({})); *p = {}(*v); return p;", ec, ec, ec, h)
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Mutex" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone", &elem);
                        format!(
                            "{} r; r.mu = crips_mutex_init(); r.value = {}(v.value); return r;",
                            cty, h
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.RwLock" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone", &elem);
                        format!(
                            "{} r; r.rw = crips_rwlock_init(); r.value = {}(v.value); return r;",
                            cty, h
                        )
                    }
                    Ty::Named(canon, _)
                        if matches!(
                            canon.as_str(),
                            "Prelude.MutexGuard" | "Prelude.RwLockReadGuard" | "Prelude.RwLockWriteGuard"
                        ) =>
                    {
                        "return v;".to_string()
                    }
                    Ty::Named(canon, _) if canon == "Prelude.RawPtr" || is_simd_canon(canon) => "return v;".to_string(),
                    Ty::Named(canon, _) if canon == "Prelude.Rc" || canon == "Prelude.Arc" => {
                        "if (v) atomic_fetch_add(&v->strong, 1); return v;".to_string()
                    }
                    Ty::Named(canon, _) if canon == "Prelude.Weak" => {
                        "if (v) atomic_fetch_add(&v->weak, 1); return v;".to_string()
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Cell" || canon == "Prelude.RefCell" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone", &elem);
                        let flags = if canon == "Prelude.RefCell" { " r->borrowing = 0; r->writing = 0; " } else { "" };
                        format!(
                            "if (!v) return 0; {} r = ({} )crips_xmalloc(sizeof(*v)); r->refs = 1; r->value = {}(v->value); {} return r;",
                            cty, cty, h, flags
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Arena" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone", &elem);
                        let e = self.ctype(&elem);
                        format!(
                            "if (!v) return 0; {} r = ({} )crips_xmalloc(sizeof(*v)); r->len = v->len; r->cap = v->len; r->data = ({}*)crips_xmalloc((v->len ? v->len : 1) * sizeof({})); for (size_t i = 0; i < v->len; i++) r->data[i] = {}(v->data[i]); return r;",
                            cty, cty, e, e, h
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Map" => {
                        let k = args.first().cloned().unwrap_or(Ty::Error);
                        let val = args.get(1).cloned().unwrap_or(Ty::Error);
                        let base = self.ensure_map_ops(&k, &val);
                        let hk = self.ensure_helper("clone", &k);
                        let hv = self.ensure_helper("clone", &val);
                        let kt = self.ctype(&k);
                        let vt = self.ctype(&val);
                        format!(
                            "if (!v) return 0; {}* r = ({}*)crips_xcalloc(1, sizeof(*r)); for ({}_node* n = v->head; n; n = n->next) {{ {} ck = {}(n->key); {} cv = {}(n->val); {}(r, ck, cv); }} return r;",
                            base, base, base, kt, hk, vt, hv, format!("{}_put_owned", base)
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Set" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let base = self.ensure_set_ops(&elem);
                        let h = self.ensure_helper("clone", &elem);
                        let e = self.ctype(&elem);
                        format!(
                            "if (!v) return 0; {}* r = ({}*)crips_xcalloc(1, sizeof(*r)); for ({}_node* n = v->head; n; n = n->next) {{ {} cv = {}(n->value); (void){}_insert_owned(r, cv); }} return r;",
                            base, base, base, e, h, base
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Deque" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone", &elem);
                        let e = self.ctype(&elem);
                        format!(
                            "if (!v) return 0; {} r = ({} )crips_xmalloc(sizeof(*v)); r->len = v->len; r->cap = v->cap; r->head = 0; r->data = ({}*)crips_xmalloc((v->cap ? v->cap : 1) * sizeof({})); for (size_t i = 0; i < v->len; i++) {{ size_t si = (v->head + i) % (v->cap ? v->cap : 1); r->data[i] = {}(v->data[si]); }} return r;",
                            cty, cty, e, e, h
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Array" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone", &elem);
                        let e = self.ctype(&elem);
                        format!(
                            "if (!v) return 0; {} r = ({} )crips_xmalloc(sizeof(*v)); r->len = v->len; r->data = ({}*)crips_xmalloc((v->len ? v->len : 1) * sizeof({})); for (size_t i = 0; i < v->len; i++) r->data[i] = {}(v->data[i]); return r;",
                            cty, cty, e, e, h
                        )
                    }
                    Ty::Named(_, _) => {
                        self.build_named_helper("clone", ty, cty)
                    }
                    Ty::Cane(_, _) => "if (v.env) crips_env_retain(v.env); return v;".to_string(),
                    Ty::View(_) | Ty::Edit(_) | Ty::Any(_, _) | Ty::Task(_) => "return v;".to_string(),
                    _ => "return v;".to_string(),
                };
                format!("static {} {}({} v) {{ {} }}", cty, fname, cty, body)
            }
            "clone_static" => {
                let body = match ty {
                    Ty::Named(canon, _) if canon == "Prelude.Cell" || canon == "Prelude.RefCell" => {
                        "if (v) atomic_fetch_add(&v->refs, 1); return v;".to_string()
                    }
                    Ty::Named(canon, args) if canon == "Prelude.List" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone_static", &elem);
                        let e = self.ctype(&elem);
                        format!(
                            "{} r; r.len = v.len; r.cap = v.len; r.data = ({}*)crips_xmalloc((v.len ? v.len : 1) * sizeof({})); for (size_t i = 0; i < v.len; i++) r.data[i] = {}(v.data[i]); return r;",
                            cty, e, e, h
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Box" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone_static", &elem);
                        let ec = self.ctype(&elem);
                        format!("if (!v) return 0; {}* p = ({}*)crips_xmalloc(sizeof({})); *p = {}(*v); return p;", ec, ec, ec, h)
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Arena" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone_static", &elem);
                        let e = self.ctype(&elem);
                        format!(
                            "if (!v) return 0; {} r = ({} )crips_xmalloc(sizeof(*v)); r->len = v->len; r->cap = v->len; r->data = ({}*)crips_xmalloc((v->len ? v->len : 1) * sizeof({})); for (size_t i = 0; i < v->len; i++) r->data[i] = {}(v->data[i]); return r;",
                            cty, cty, e, e, h
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Map" => {
                        let k = args.first().cloned().unwrap_or(Ty::Error);
                        let val = args.get(1).cloned().unwrap_or(Ty::Error);
                        let base = self.ensure_map_ops(&k, &val);
                        let hk = self.ensure_helper("clone_static", &k);
                        let hv = self.ensure_helper("clone_static", &val);
                        let kt = self.ctype(&k);
                        let vt = self.ctype(&val);
                        format!(
                            "if (!v) return 0; {}* r = ({}*)crips_xcalloc(1, sizeof(*r)); for ({}_node* n = v->head; n; n = n->next) {{ {} ck = {}(n->key); {} cv = {}(n->val); {}(r, ck, cv); }} return r;",
                            base, base, base, kt, hk, vt, hv, format!("{}_put_owned", base)
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Set" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let base = self.ensure_set_ops(&elem);
                        let h = self.ensure_helper("clone_static", &elem);
                        let e = self.ctype(&elem);
                        format!(
                            "if (!v) return 0; {}* r = ({}*)crips_xcalloc(1, sizeof(*r)); for ({}_node* n = v->head; n; n = n->next) {{ {} cv = {}(n->value); (void){}_insert_owned(r, cv); }} return r;",
                            base, base, base, e, h, base
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Deque" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone_static", &elem);
                        let e = self.ctype(&elem);
                        format!(
                            "if (!v) return 0; {} r = ({} )crips_xmalloc(sizeof(*v)); r->len = v->len; r->cap = v->cap; r->head = 0; r->data = ({}*)crips_xmalloc((v->cap ? v->cap : 1) * sizeof({})); for (size_t i = 0; i < v->len; i++) {{ size_t si = (v->head + i) % (v->cap ? v->cap : 1); r->data[i] = {}(v->data[si]); }} return r;",
                            cty, cty, e, e, h
                        )
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Array" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("clone_static", &elem);
                        let e = self.ctype(&elem);
                        format!(
                            "if (!v) return 0; {} r = ({} )crips_xmalloc(sizeof(*v)); r->len = v->len; r->data = ({}*)crips_xmalloc((v->len ? v->len : 1) * sizeof({})); for (size_t i = 0; i < v->len; i++) r->data[i] = {}(v.data[i]); return r;",
                            cty, cty, e, e, h
                        )
                    }
                    Ty::Named(canon, _) if canon == "Prelude.RawPtr" || is_simd_canon(canon) => {
                        "return v;".to_string()
                    }
                    Ty::Named(canon, _) if canon == "Prelude.Rc" || canon == "Prelude.Arc" => {
                        "if (v) atomic_fetch_add(&v->strong, 1); return v;".to_string()
                    }
                    Ty::Named(canon, _) if canon == "Prelude.Weak" => {
                        "if (v) atomic_fetch_add(&v->weak, 1); return v;".to_string()
                    }
                    Ty::Named(_, _) => self.build_named_helper("clone_static", ty, cty),
                    _ => {
                        let h = self.ensure_helper("clone", ty);
                        format!("return {}(v);", h)
                    }
                };
                format!("static {} {}({} v) {{ {} }}", cty, fname, cty, body)
            }
            "eq" => {
                let body = match ty {
                    Ty::Unit | Ty::Bool | Ty::Char | Ty::Int(_) | Ty::Float(_) | Ty::Never | Ty::Error => "return a == b;".to_string(),
                    Ty::Range(_) => "return a.start == b.start && a.end == b.end;".to_string(),
                    Ty::Text => "return crips_str_eq(a, b);".to_string(),
                    Ty::Bytes => "if (a.len != b.len) return false; return a.len == 0 || memcmp(a.p, b.p, a.len) == 0;".to_string(),
                    Ty::Named(canon, args) if canon == "Prelude.List" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("eq", &elem);
                        let lname = self.list_name(&elem);
                        format!("if (a.len != b.len) return false; for (size_t i = 0; i < a.len; i++) if (!{}(a.data[i], b.data[i])) return false; return true;", h)
                            .replace("crips_List_", &format!("{}", lname)).replace(&format!("{} ", lname), "")
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Array" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("eq", &elem);
                        format!("if (a == b) return true; if (!a || !b) return false; if (a->len != b->len) return false; for (size_t i = 0; i < a->len; i++) if (!{}(a->data[i], b->data[i])) return false; return true;", h)
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Box" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("eq", &elem);
                        format!("if (a == b) return true; if (!a || !b) return false; return {}(*a, *b);", h)
                    }
                    Ty::Named(canon, _) if canon == "Prelude.RawPtr" => "return a == b;".to_string(),
                    Ty::Named(canon, _) if is_simd_canon(canon) => "return memcmp(&a, &b, sizeof(a)) == 0;".to_string(),
                    Ty::Named(_, _) => self.build_named_helper("eq", ty, cty),
                    Ty::View(t) | Ty::Edit(t) => {
                        let inner = (**t).clone();
                        let h = self.ensure_helper("eq", &inner);
                        format!("if (a == b) return true; if (!a || !b) return false; return {}(*a, *b);", h)
                    }
                    Ty::Cane(_, _) => "return a.fn == b.fn && a.env == b.env;".to_string(),
                    _ => "return a == b;".to_string(),
                };
                format!("static bool {}({} a, {} b) {{ {} }}", fname, cty, cty, body)
            }
            "hash" => {
                let body = self.build_hash_body(ty);
                format!("static uint64_t {}({} v) {{ {} }}", fname, cty, body)
            }
            "disp" => {
                let body = match ty {
                    Ty::Unit => "return crips_str_lit(\"()\", 2);".to_string(),
                    Ty::Bool => "return crips_bool_to_str(v);".to_string(),
                    Ty::Char => "return crips_char_to_str(v);".to_string(),
                    Ty::Int(w) => {
                        if w.signed() {
                            "return crips_i64_to_str((int64_t)v);".to_string()
                        } else {
                            "return crips_u64_to_str((uint64_t)v);".to_string()
                        }
                    }
                    Ty::Float(_) => "return crips_f64_to_str((double)v);".to_string(),
                    Ty::Text => "return v;".to_string(),
                    Ty::Named(canon, _) if canon == "Prelude.RawPtr" => "return crips_u64_to_str((uint64_t)v);".to_string(),
                    Ty::Bytes => "crips_str r = crips_str_alloc_owned(5 + v.len * 4); char* p = (char*)r.p; size_t n = 0; p[n++]='#'; p[n++]='b'; p[n++]='\\\"'; for (size_t i=0;i<v.len;i++){ unsigned char c=v.p[i]; n += (size_t)snprintf(p+n, 4, \"%c\", (c>=32 && c<127 && c!='\\\"' && c!='\\\\') ? (char)c : '?'); } p[n++]='\\\"'; r.len = n; return r;".to_string(),
                    Ty::Named(canon, args) if canon == "Prelude.List" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("disp", &elem);
                        format!("crips_str out = crips_str_lit(\"[\", 1); for (size_t i = 0; i < v.len; i++) {{ if (i) crips_str_append(&out, crips_str_lit(\" \", 1)); crips_str_append(&out, {}(v.data[i])); }} crips_str_append(&out, crips_str_lit(\"]\", 1)); return out;", h)
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Array" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("disp", &elem);
                        format!("crips_str out = crips_str_lit(\"[\", 1); if (v) for (size_t i = 0; i < v->len; i++) {{ if (i) crips_str_append(&out, crips_str_lit(\" \", 1)); crips_str_append(&out, {}(v->data[i])); }} crips_str_append(&out, crips_str_lit(\"]\", 1)); return out;", h)
                    }
                    Ty::Named(_, _) => self.build_named_helper("disp", ty, cty),
                    _ => "return crips_str_lit(\"?\", 1);".to_string(),
                };
                format!("static crips_str {}({} v) {{ {} }}", fname, cty, body)
            }
            _ => format!("static {} {}({} v) {{ return v; }}", cty, fname, cty),
        }
    }

    fn build_named_helper(&mut self, kind: &str, ty: &Ty, _cty: &str) -> String {
        let (canon, args) = match ty {
            Ty::Named(c, a) => (c.clone(), a.clone()),
            _ => return String::new(),
        };
        let bp = match self.prog.blueprints.get(&canon).cloned() {
            Some(b) => b,
            None => return String::new(),
        };
        let mut map = HashMap::new();
        for (i, tp) in bp.type_params.iter().enumerate() {
            map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
        }
        match &bp.kind {
            BlueprintKindInfo::Record(fields) => {
                let fields: Vec<(String, Ty)> = fields
                    .iter()
                    .map(|f| (f.name.clone(), subst_ty(&f.ty, &map)))
                    .collect();
                match kind {
                    "clone" | "clone_static" => {
                        let hk = if kind == "clone_static" { "clone_static" } else { "clone" };
                        let mut stmts = String::new();
                        let mut parts = Vec::new();
                        for (fname, fty) in &fields {
                            let h = self.ensure_helper(hk, fty);
                            let cfn = format!("f_{}", sanitize(fname));
                            stmts.push_str(&format!("out.{} = {}(v.{}); ", cfn, h, cfn));
                            parts.push(cfn);
                        }
                        let _ = parts;
                        format!("{} out; {}return out;", _cty, stmts)
                    }
                    "eq" => {
                        let mut parts = Vec::new();
                        for (fname, fty) in &fields {
                            let h = self.ensure_helper("eq", fty);
                            let cfn = format!("f_{}", sanitize(fname));
                            parts.push(format!("{}(a.{}, b.{})", h, cfn, cfn));
                        }
                        if parts.is_empty() { "return true;".into() } else { format!("return {};", parts.join(" && ")) }
                    }
                    "disp" => {
                        let short = bp.short.clone();
                        let mut stmts = format!("crips_str out = crips_str_lit(\"({}\", {});", short, short.len() + 1);
                        for (fname, fty) in &fields {
                            let h = self.ensure_helper("disp", fty);
                            let cfn = format!("f_{}", sanitize(fname));
                            stmts.push_str(&format!(" crips_str_append(&out, crips_str_lit(\" \", 1)); crips_str_append(&out, {}(v.{}));", h, cfn));
                        }
                        stmts.push_str(" crips_str_append(&out, crips_str_lit(\")\", 1)); return out;");
                        stmts
                    }
                    _ => String::new(),
                }
            }
            BlueprintKindInfo::Choice(cases) => {
                let cases: Vec<(String, usize, Vec<(String, Ty)>)> = cases
                    .iter()
                    .map(|c| {
                        (
                            c.name.clone(),
                            c.tag,
                            c.fields.iter().map(|f| (f.name.clone(), subst_ty(&f.ty, &map))).collect(),
                        )
                    })
                    .collect();
                match kind {
                    "clone" | "clone_static" => {
                        let hk = if kind == "clone_static" { "clone_static" } else { "clone" };
                        let mut out = format!("{} out; out.tag = v.tag; switch (v.tag) {{", _cty);
                        for (cname, tag, fields) in &cases {
                            out.push_str(&format!("case {}: ", tag));
                            if fields.is_empty() {
                                out.push_str(&format!("out.u.c_{}._dummy = 0; break;", sanitize(cname)));
                            } else {
                                for (fname, fty) in fields {
                                    let h = self.ensure_helper(hk, fty);
                                    let cfn = format!("f_{}", sanitize(fname));
                                    out.push_str(&format!("out.u.c_{}.{} = {}(v.u.c_{}.{}); ", sanitize(cname), cfn, h, sanitize(cname), cfn));
                                }
                                out.push_str("break;");
                            }
                        }
                        out.push_str("} return out;");
                        out
                    }
                    "eq" => {
                        let mut out = String::from("if (a.tag != b.tag) return false; switch (a.tag) {");
                        for (cname, tag, fields) in &cases {
                            out.push_str(&format!("case {}: ", tag));
                            if fields.is_empty() {
                                out.push_str("return true;");
                            } else {
                                let mut parts = Vec::new();
                                for (fname, fty) in fields {
                                    let h = self.ensure_helper("eq", fty);
                                    let cfn = format!("f_{}", sanitize(fname));
                                    parts.push(format!("{}(a.u.c_{}.{}, b.u.c_{}.{})", h, sanitize(cname), cfn, sanitize(cname), cfn));
                                }
                                out.push_str(&format!("return {};", parts.join(" && ")));
                            }
                        }
                        out.push_str("} return false;");
                        out
                    }
                    "disp" => {
                        let mut out = String::from("switch (v.tag) {");
                        for (cname, tag, fields) in &cases {
                            out.push_str(&format!("case {}: {{ crips_str out = crips_str_lit(\"({}\", {}); ", tag, cname, cname.len() + 1));
                            for (fname, fty) in fields {
                                let h = self.ensure_helper("disp", fty);
                                let cfn = format!("f_{}", sanitize(fname));
                                out.push_str(&format!("crips_str_append(&out, crips_str_lit(\" \", 1)); crips_str_append(&out, {}(v.u.c_{}.{})); ", h, sanitize(cname), cfn));
                            }
                            out.push_str("crips_str_append(&out, crips_str_lit(\")\", 1)); return out; }");
                        }
                        out.push_str("} return crips_str_lit(\"?\", 1);");
                        out
                    }
                    _ => String::new(),
                }
            }
        }
    }

    fn build_hash_body(&mut self, ty: &Ty) -> String {
        match ty {
            Ty::Unit => "return crips_h_u64(0ULL);".into(),
            Ty::Bool => "return crips_h_u64(v ? 1ULL : 0ULL);".into(),
            Ty::Char => "return crips_h_u64((uint64_t)v);".into(),
            Ty::Int(_) => "return crips_h_u64((uint64_t)v);".into(),
            Ty::Float(FloatWidth::F64) => "return crips_h_f64((double)v);".into(),
            Ty::Float(FloatWidth::F32) => "return crips_h_f32((float)v);".into(),
            Ty::Text => "return crips_h_str(v);".into(),
            Ty::Bytes => "return crips_h_bytes(v.p, v.len);".into(),
            Ty::Range(_) => "uint64_t h = 0xcbf29ce484222325ULL; h = crips_h_mix(h, (uint64_t)v.start); h = crips_h_mix(h, (uint64_t)v.end); return h;".into(),
            Ty::View(t) | Ty::Edit(t) => {
                let inner = (**t).clone();
                let h = self.ensure_helper("hash", &inner);
                format!("if (!v) return crips_h_u64(0ULL); return {}(*v);", h)
            }
            Ty::Task(_) => "return crips_h_u64((uint64_t)(uintptr_t)v);".into(),
            Ty::Cane(_, _) => {
                "return crips_h_mix(crips_h_u64((uint64_t)(uintptr_t)v.fn), (uint64_t)(uintptr_t)v.env);".into()
            }
            Ty::Named(canon, args) if canon == "Prelude.List" => {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let h = self.ensure_helper("hash", &elem);
                format!(
                    "uint64_t h = crips_h_mix(0xcbf29ce484222325ULL, (uint64_t)v.len); for (size_t i = 0; i < v.len; i++) {{ h = crips_h_mix(h, {}(v.data[i])); }} return h;",
                    h
                )
            }
            Ty::Named(canon, args) if canon == "Prelude.Box" => {
                let elem = args.first().cloned().unwrap_or(Ty::Error);
                let h = self.ensure_helper("hash", &elem);
                format!("if (!v) return crips_h_u64(0ULL); return {}(*v);", h)
            }
            Ty::Named(canon, _) if canon == "Prelude.RawPtr" || canon == "Prelude.Ptr" => {
                "return crips_h_u64((uint64_t)v);".into()
            }
            Ty::Named(canon, _) if is_simd_canon(canon) => {
                "return crips_h_bytes((const uint8_t*)&v, sizeof(v));".into()
            }
            Ty::Named(canon, args) => {
                let bp = match self.prog.blueprints.get(canon).cloned() {
                    Some(b) => b,
                    None => return "return crips_h_u64(0ULL);".into(),
                };
                let mut map = HashMap::new();
                for (i, tp) in bp.type_params.iter().enumerate() {
                    map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
                }
                match &bp.kind {
                    BlueprintKindInfo::Record(fields) => {
                        let mut s = String::from("uint64_t h = 0xcbf29ce484222325ULL; ");
                        for f in fields {
                            let ft = subst_ty(&f.ty, &map);
                            let fh = self.ensure_helper("hash", &ft);
                            s.push_str(&format!(
                                "h = crips_h_mix(h, {}(v.f_{})); ",
                                fh,
                                sanitize(&f.name)
                            ));
                        }
                        s.push_str("return h;");
                        s
                    }
                    BlueprintKindInfo::Choice(cases) => {
                        let mut s = String::from("switch (v.tag) { ");
                        for c in cases {
                            s.push_str(&format!(
                                "case {}: {{ uint64_t h = crips_h_mix(0xcbf29ce484222325ULL, (uint64_t){}); ",
                                c.tag, c.tag
                            ));
                            for f in &c.fields {
                                let ft = subst_ty(&f.ty, &map);
                                let fh = self.ensure_helper("hash", &ft);
                                s.push_str(&format!(
                                    "h = crips_h_mix(h, {}(v.u.c_{}.f_{})); ",
                                    fh,
                                    sanitize(&c.name),
                                    sanitize(&f.name)
                                ));
                            }
                            s.push_str("return h; } ");
                        }
                        s.push_str("} return crips_h_u64(0ULL);");
                        s
                    }
                }
            }
            _ => "return crips_h_u64((uint64_t)(uintptr_t)&v);".into(),
        }
    }

    fn ensure_map_ops(&mut self, k: &Ty, val: &Ty) -> String {
        let base = self.ensure_builtin_type2("Map", k, val);
        let key = format!("mapops_{}", base);
        if self.helper_keys.contains(&key) {
            return base;
        }
        self.helper_keys.insert(key.clone());
        let kt = self.ctype(k);
        let vt = self.ctype(val);
        let node = format!("{}_node", base);
        let hk = self.ensure_helper("hash", k);
        let eqk = self.ensure_helper("eq", k);
        let dk = self.ensure_drop_helper(k);
        let dv = self.ensure_drop_helper(val);
        let drop_new_key = if dk.is_empty() { String::new() } else { format!("{}(&key);", dk) };
        let drop_node_key = if dk.is_empty() { String::new() } else { format!("{}(&n->key);", dk) };
        let drop_node_val = if dv.is_empty() { String::new() } else { format!("{}(&n->val);", dv) };
        let protos = vec![
            format!("static bool {}_put_owned({}* p, {} key, {} val);", base, base, kt, vt),
            format!("static bool {}_remove({}* p, {} key);", base, base, kt),
            format!("static void {}_clear({}* p);", base, base),
            format!("static {}* {}_lookup(const {}* p, {} key);", node, base, base, kt),
            format!("static {}* {}_at(const {}* p, int64_t i);", node, base, base),
        ];
        let tmpl = r#"
static void $BASE_grow($BASE* p, size_t min_cap) {
    size_t nc = 8;
    while (nc < min_cap) nc <<= 1;
    $NODE** nb = ($NODE**)crips_xcalloc(nc, sizeof($NODE*));
    for ($NODE* n = p->head; n; n = n->next) {
        size_t bi = (size_t)(n->hash & (uint64_t)(nc - 1));
        n->next_bucket = nb[bi];
        nb[bi] = n;
    }
    crips_xfree(p->buckets);
    p->buckets = nb;
    p->bucket_cap = nc;
}
static $NODE* $BASE_lookup(const $BASE* p, $KT key) {
    if (!p || p->bucket_cap == 0) return NULL;
    uint64_t h = $HK(key);
    size_t bi = (size_t)(h & (uint64_t)(p->bucket_cap - 1));
    for ($NODE* n = p->buckets[bi]; n; n = n->next_bucket) {
        if (n->hash == h && $EQ(n->key, key)) return n;
    }
    return NULL;
}
static bool $BASE_put_owned($BASE* p, $KT key, $VT val) {
    if (!p) crips_panic("null Map");
    uint64_t h = $HK(key);
    size_t bi = 0;
    if (p->bucket_cap) {
        bi = (size_t)(h & (uint64_t)(p->bucket_cap - 1));
        for ($NODE* n = p->buckets[bi]; n; n = n->next_bucket) {
            if (n->hash == h && $EQ(n->key, key)) {
                $DROP_NODE_VAL
                n->val = val;
                $DROP_NEW_KEY
                return true;
            }
        }
    }
    if (p->bucket_cap == 0 || (p->len + 1) * 4 > p->bucket_cap * 3) {
        $BASE_grow(p, p->bucket_cap ? p->bucket_cap * 2 : 8);
        bi = (size_t)(h & (uint64_t)(p->bucket_cap - 1));
    }
    $NODE* nn = ($NODE*)crips_xmalloc(sizeof($NODE));
    nn->key = key;
    nn->val = val;
    nn->hash = h;
    nn->next_bucket = p->buckets[bi];
    p->buckets[bi] = nn;
    nn->prev = p->tail;
    nn->next = NULL;
    if (p->tail) p->tail->next = nn; else p->head = nn;
    p->tail = nn;
    p->len++;
    return false;
}
static bool $BASE_remove($BASE* p, $KT key) {
    if (!p) crips_panic("null Map");
    $NODE* n = $BASE_lookup(p, key);
    if (!n) return false;
    size_t bi = (size_t)(n->hash & (uint64_t)(p->bucket_cap - 1));
    $NODE** pp = &p->buckets[bi];
    while (*pp && *pp != n) pp = &(*pp)->next_bucket;
    if (*pp == n) *pp = n->next_bucket;
    if (n->prev) n->prev->next = n->next; else p->head = n->next;
    if (n->next) n->next->prev = n->prev; else p->tail = n->prev;
    $DROP_NODE_KEY
    $DROP_NODE_VAL
    crips_xfree(n);
    p->len--;
    return true;
}
static void $BASE_clear($BASE* p) {
    if (!p) return;
    $NODE* n = p->head;
    while (n) {
        $NODE* nx = n->next;
        $DROP_NODE_KEY
        $DROP_NODE_VAL
        crips_xfree(n);
        n = nx;
    }
    crips_xfree(p->buckets);
    p->buckets = NULL;
    p->bucket_cap = 0;
    p->len = 0;
    p->head = NULL;
    p->tail = NULL;
}
static $NODE* $BASE_at(const $BASE* p, int64_t i) {
    if (!p || i < 0) return NULL;
    $NODE* n = p->head;
    while (n && i > 0) { n = n->next; i--; }
    return n;
}
"#;
        let def = tmpl
            .replace("$BASE", &base)
            .replace("$NODE", &node)
            .replace("$KT", &kt)
            .replace("$VT", &vt)
            .replace("$HK", &hk)
            .replace("$EQ", &eqk)
            .replace("$DROP_NEW_KEY", &drop_new_key)
            .replace("$DROP_NODE_KEY", &drop_node_key)
            .replace("$DROP_NODE_VAL", &drop_node_val);
        for (i, proto) in protos.into_iter().enumerate() {
            self.helpers.push((format!("{}_sig{}", key, i), proto, String::new()));
        }
        self.helpers.push((format!("{}_def", key), String::new(), def));
        base
    }

    fn ensure_set_ops(&mut self, elem: &Ty) -> String {
        let base = self.ensure_builtin_type("Set", elem);
        let key = format!("setops_{}", base);
        if self.helper_keys.contains(&key) {
            return base;
        }
        self.helper_keys.insert(key.clone());
        let et = self.ctype(elem);
        let node = format!("{}_node", base);
        let h = self.ensure_helper("hash", elem);
        let eq = self.ensure_helper("eq", elem);
        let d = self.ensure_drop_helper(elem);
        let drop_new = if d.is_empty() { String::new() } else { format!("{}(&val);", d) };
        let drop_node = if d.is_empty() { String::new() } else { format!("{}(&n->value);", d) };
        let protos = vec![
            format!("static bool {}_insert_owned({}* p, {} val);", base, base, et),
            format!("static bool {}_remove({}* p, {} val);", base, base, et),
            format!("static void {}_clear({}* p);", base, base),
            format!("static {}* {}_lookup(const {}* p, {} val);", node, base, base, et),
            format!("static {}* {}_at(const {}* p, int64_t i);", node, base, base),
        ];
        let tmpl = r#"
static void $BASE_grow($BASE* p, size_t min_cap) {
    size_t nc = 8;
    while (nc < min_cap) nc <<= 1;
    $NODE** nb = ($NODE**)crips_xcalloc(nc, sizeof($NODE*));
    for ($NODE* n = p->head; n; n = n->next) {
        size_t bi = (size_t)(n->hash & (uint64_t)(nc - 1));
        n->next_bucket = nb[bi];
        nb[bi] = n;
    }
    crips_xfree(p->buckets);
    p->buckets = nb;
    p->bucket_cap = nc;
}
static $NODE* $BASE_lookup(const $BASE* p, $ET val) {
    if (!p || p->bucket_cap == 0) return NULL;
    uint64_t h = $HK(val);
    size_t bi = (size_t)(h & (uint64_t)(p->bucket_cap - 1));
    for ($NODE* n = p->buckets[bi]; n; n = n->next_bucket) {
        if (n->hash == h && $EQ(n->value, val)) return n;
    }
    return NULL;
}
static bool $BASE_insert_owned($BASE* p, $ET val) {
    if (!p) crips_panic("null Set");
    uint64_t h = $HK(val);
    size_t bi = 0;
    if (p->bucket_cap) {
        bi = (size_t)(h & (uint64_t)(p->bucket_cap - 1));
        for ($NODE* n = p->buckets[bi]; n; n = n->next_bucket) {
            if (n->hash == h && $EQ(n->value, val)) {
                $DROP_NEW
                return true;
            }
        }
    }
    if (p->bucket_cap == 0 || (p->len + 1) * 4 > p->bucket_cap * 3) {
        $BASE_grow(p, p->bucket_cap ? p->bucket_cap * 2 : 8);
        bi = (size_t)(h & (uint64_t)(p->bucket_cap - 1));
    }
    $NODE* nn = ($NODE*)crips_xmalloc(sizeof($NODE));
    nn->value = val;
    nn->hash = h;
    nn->next_bucket = p->buckets[bi];
    p->buckets[bi] = nn;
    nn->prev = p->tail;
    nn->next = NULL;
    if (p->tail) p->tail->next = nn; else p->head = nn;
    p->tail = nn;
    p->len++;
    return false;
}
static bool $BASE_remove($BASE* p, $ET val) {
    if (!p) crips_panic("null Set");
    $NODE* n = $BASE_lookup(p, val);
    if (!n) return false;
    size_t bi = (size_t)(n->hash & (uint64_t)(p->bucket_cap - 1));
    $NODE** pp = &p->buckets[bi];
    while (*pp && *pp != n) pp = &(*pp)->next_bucket;
    if (*pp == n) *pp = n->next_bucket;
    if (n->prev) n->prev->next = n->next; else p->head = n->next;
    if (n->next) n->next->prev = n->prev; else p->tail = n->prev;
    $DROP_NODE
    crips_xfree(n);
    p->len--;
    return true;
}
static void $BASE_clear($BASE* p) {
    if (!p) return;
    $NODE* n = p->head;
    while (n) {
        $NODE* nx = n->next;
        $DROP_NODE
        crips_xfree(n);
        n = nx;
    }
    crips_xfree(p->buckets);
    p->buckets = NULL;
    p->bucket_cap = 0;
    p->len = 0;
    p->head = NULL;
    p->tail = NULL;
}
static $NODE* $BASE_at(const $BASE* p, int64_t i) {
    if (!p || i < 0) return NULL;
    $NODE* n = p->head;
    while (n && i > 0) { n = n->next; i--; }
    return n;
}
"#;
        let def = tmpl
            .replace("$BASE", &base)
            .replace("$NODE", &node)
            .replace("$ET", &et)
            .replace("$HK", &h)
            .replace("$EQ", &eq)
            .replace("$DROP_NEW", &drop_new)
            .replace("$DROP_NODE", &drop_node);
        for (i, proto) in protos.into_iter().enumerate() {
            self.helpers.push((format!("{}_sig{}", key, i), proto, String::new()));
        }
        self.helpers.push((format!("{}_def", key), String::new(), def));
        base
    }

    fn ensure_list_ops(&mut self, elem: &Ty) {
        let lname = self.ensure_list_type(elem);
        let key = format!("listops_{}", sanitize(&lname));
        if self.helper_keys.contains(&key) {
            return;
        }
        self.helper_keys.insert(key.clone());
        let e = self.ctype(elem);
        let sigs = vec![
            format!("static inline __attribute__((always_inline)) {} crips_new_{}(void);", lname, lname),
            format!("static inline __attribute__((always_inline)) void crips_push_{}({}* l, {} v);", lname, lname, e),
            format!("static inline __attribute__((always_inline)) {} crips_at_{}({} l, int64_t i);", e, lname, lname),
            format!("static inline __attribute__((always_inline)) void crips_set_{}({}* l, int64_t i, {} v);", lname, lname, e),
            format!("static inline __attribute__((always_inline)) {} crips_pop_{}({}* l);", e, lname, lname),
            format!("static inline __attribute__((always_inline)) void crips_clear_{}({}* l);", lname, lname),
            format!("static {} crips_clone_{}({} l);", lname, lname, lname),
        ];
        let mut def = String::new();
        def.push_str(&format!("static inline __attribute__((always_inline)) {} crips_new_{}(void) {{ {} l; l.data = NULL; l.len = 0; l.cap = 0; return l; }}\n", lname, lname, lname));
        def.push_str(&format!(
            "static inline __attribute__((always_inline)) void crips_push_{}({}* l, {} v) {{ if (l->len == l->cap) {{ size_t nc = l->cap ? l->cap * 2 : 8; l->data = ({}*)crips_xrealloc(l->data, nc * sizeof({})); l->cap = nc; }} l->data[l->len++] = v; }}\n",
            lname, lname, e, e, e
        ));
        def.push_str(&format!(
            "static inline __attribute__((always_inline)) {} crips_at_{}({} l, int64_t i) {{ if (i < 0 || (size_t)i >= l.len) crips_panic(\"list index out of bounds\"); return l.data[i]; }}\n",
            e, lname, lname
        ));
        def.push_str(&format!(
            "static inline __attribute__((always_inline)) void crips_set_{}({}* l, int64_t i, {} v) {{ if (i < 0 || (size_t)i >= l->len) crips_panic(\"list index out of bounds\"); l->data[i] = v; }}\n",
            lname, lname, e
        ));
        def.push_str(&format!(
            "static inline __attribute__((always_inline)) {} crips_pop_{}({}* l) {{ if (l->len == 0) crips_panic(\"pop on empty list\"); return l->data[--l->len]; }}\n",
            e, lname, lname
        ));
        def.push_str(&format!(
            "static inline __attribute__((always_inline)) void crips_clear_{}({}* l) {{ l->len = 0; }}\n",
            lname, lname
        ));
        let clone_elem = self.ensure_helper("clone", elem);
        def.push_str(&format!(
            "static {} crips_clone_{}({} l) {{ {} r = crips_new_{}(); if (l.len) {{ r.data = ({}*)crips_xmalloc(l.len * sizeof({})); r.cap = l.len; r.len = l.len; for (size_t i = 0; i < l.len; i++) r.data[i] = {}(l.data[i]); }} return r; }}\n",
            lname, lname, lname, lname, lname, e, e, clone_elem
        ));
        for s in sigs {
            self.helpers.push((format!("{}_sig{}", key, self.helpers.len()), s, String::new()));
        }
        self.helpers.push((format!("{}_def", key), String::new(), def));
    }

    fn ensure_list_clone(&mut self, elem: &Ty) -> String {
        self.ensure_list_ops(elem);
        let lname = self.list_name(elem);
        format!("crips_clone_{}", lname)
    }

    // ------------------------------------------------------------------
    // Function/job management
    // ------------------------------------------------------------------

    fn request_cane(&mut self, canon: &str, subst: &HashMap<String, Ty>) -> String {
        let info = match self.prog.canes.get(canon) {
            Some(i) => i.clone(),
            None => {
                self.error(format!("unknown cane {} in native codegen", canon));
                return "0".into();
            }
        };
        if info.is_extern {
            return format!("crips_extern_{}", sanitize(&info.short));
        }
        let mut keys: Vec<String> = info.type_params.clone();
        keys.sort();
        let mut sub_parts = Vec::new();
        let mut real_subst = HashMap::new();
        for k in &keys {
            let v = subst.get(k).cloned().unwrap_or(Ty::Unit);
            let rv = self.prog.resolve_ty(&v);
            sub_parts.push(self.mangle(&rv));
            real_subst.insert(k.clone(), rv);
        }
        let name = if sub_parts.is_empty() {
            format!("crips_fn_{}", sanitize(canon))
        } else {
            format!("crips_fn_{}_{}", sanitize(canon), sanitize(&sub_parts.join("_")))
        };
        let key = format!("cane:{}:{}", canon, sub_parts.join("_"));
        if self.fn_names.contains_key(&key) {
            return name;
        }
        self.fn_names.insert(key.clone(), name.clone());
        // prototype
        let param_eff = info
            .sig
            .params
            .iter()
            .map(|p| self.param_eff(&self.real_in(&p.ty, &real_subst), p.mode))
            .collect::<Vec<_>>();
        let mut pc = Vec::new();
        for t in &param_eff {
            pc.push(self.ctype(t));
        }
        let rt = self.ctype(&self.real_in(&info.sig.ret, &real_subst));
        let proto = format!(
            "static {} {}({});",
            rt,
            name,
            if pc.is_empty() {
                "void".to_string()
            } else {
                pc.iter().enumerate().map(|(i, c)| format!("{} p{}", c, i)).collect::<Vec<_>>().join(", ")
            }
        );
        self.fn_protos.push(proto);
        self.jobs.push(FnJob {
            key,
            c_name: name.clone(),
            kind: JobKind::Cane { canon: canon.to_string(), subst: real_subst },
        });
        name
    }

    fn request_impl(&mut self, impl_idx: usize, method: &str, subst: &HashMap<String, Ty>) -> String {
        let imp = match self.prog.impls.get(impl_idx) {
            Some(i) => i.clone(),
            None => return "0".into(),
        };
        let m = match imp.methods.get(method) {
            Some(m) => m.clone(),
            None => {
                self.error(format!("implementation {} has no method {}", imp.key, method));
                return "0".into();
            }
        };
        let mut real_subst: HashMap<String, Ty> = HashMap::new();
        let mut subs: Vec<String> = subst.iter().map(|(k, v)| format!("{}={}", sanitize(k), self.mangle(v))).collect();
        subs.sort();
        for (k, v) in subst {
            real_subst.insert(k.clone(), self.prog.resolve_ty(v));
        }
        let mang = sanitize(&subs.join("_"));
        let name = format!("crips_impl_{}_{}_{}", impl_idx, sanitize(method), mang);
        let key = format!("impl:{}:{}:{}", impl_idx, method, subs.join("_"));
        if self.fn_names.contains_key(&key) {
            return name;
        }
        self.fn_names.insert(key.clone(), name.clone());
        let mut pc = Vec::new();
        for p in &m.sig.params {
            let eff = self.param_eff(&self.real_in(&p.ty, &real_subst), p.mode);
            pc.push(self.ctype(&eff));
        }
        let rt = self.ctype(&self.real_in(&m.sig.ret, &real_subst));
        let proto = format!(
            "static {} {}({});",
            rt,
            name,
            if pc.is_empty() {
                "void".to_string()
            } else {
                pc.iter().enumerate().map(|(i, c)| format!("{} p{}", c, i)).collect::<Vec<_>>().join(", ")
            }
        );
        self.fn_protos.push(proto);
        self.jobs.push(FnJob {
            key,
            c_name: name.clone(),
            kind: JobKind::Impl { impl_idx, method: method.to_string(), subst: real_subst },
        });
        name
    }

    fn request_const(&mut self, canon: &str, is_static: bool) -> String {
        let name = format!("crips_{}_{}", if is_static { "static" } else { "const" }, sanitize(canon));
        let key = format!("const:{}:{}", is_static, canon);
        if self.fn_names.contains_key(&key) {
            return name;
        }
        self.fn_names.insert(key.clone(), name.clone());
        let ci = if is_static { self.prog.statics.get(canon) } else { self.prog.consts.get(canon) }.cloned();
        let ty = ci.map(|c| c.ty).unwrap_or(Ty::Error);
        let rt = self.ctype(&ty);
        self.fn_protos.push(format!("static {} {}(void);", rt, name));
        self.jobs.push(FnJob {
            key,
            c_name: name.clone(),
            kind: JobKind::Const { canon: canon.to_string(), is_static },
        });
        name
    }

    fn process_jobs(&mut self) {
        let mut idx = 0;
        while idx < self.jobs.len() {
            let job = self.jobs[idx].clone();
            idx += 1;
            let saved_subst = std::mem::replace(&mut self.cur_subst, HashMap::new());
            let saved_ret = std::mem::replace(&mut self.cur_ret, Ty::Unit);
            let saved_scopes = std::mem::take(&mut self.scopes);
            let saved_loops = std::mem::take(&mut self.loops);
            let saved_tasks = std::mem::take(&mut self.task_scopes);
            let def = self.generate_job(&job);
            self.fn_defs.push((job.c_name.clone(), def));
            self.cur_subst = saved_subst;
            self.cur_ret = saved_ret;
            self.scopes = saved_scopes;
            self.loops = saved_loops;
            self.task_scopes = saved_tasks;
        }
    }

    fn generate_job(&mut self, job: &FnJob) -> String {
        self.scopes.clear();
        self.scopes.push(HashMap::new());
        self.loops.clear();
        self.cell_decls = HashSet::new();
        match &job.kind {
            JobKind::Cane { canon, subst } => {
                let info = self.prog.canes.get(canon).cloned().unwrap();
                self.cur_subst = subst.clone();
                self.cur_ret = self.real(&info.sig.ret);
                let mut params = Vec::new();
                let mut param_names = Vec::new();
                let mut guards = String::new();
                for (i, p) in info.sig.params.iter().enumerate() {
                    let inner = self.real(&p.ty);
                    let eff = self.param_eff(&inner, p.mode);
                    let cty = self.ctype(&eff);
                    let argname = format!("p{}", i);
                    if p.mode == Mode::Take {
                        if let Some((stmt, cname, gv)) = self.make_guard(&inner, &argname) {
                            guards.push_str(&stmt);
                            self.scopes.last_mut().unwrap().insert(
                                p.name.clone(),
                                VarInfo { c_name: cname, ty: inner.clone(), guard: Some(gv), mutable: false, is_cell: false },
                            );
                        } else {
                            self.scopes.last_mut().unwrap().insert(
                                p.name.clone(),
                                VarInfo { c_name: argname.clone(), ty: eff.clone(), guard: None, mutable: p.mode == Mode::Edit, is_cell: false },
                            );
                        }
                    } else {
                        self.scopes.last_mut().unwrap().insert(
                            p.name.clone(),
                            VarInfo { c_name: argname.clone(), ty: eff.clone(), guard: None, mutable: p.mode == Mode::Edit, is_cell: false },
                        );
                    }
                    params.push(format!("{} {}", cty, argname));
                    param_names.push(argname);
                }
                let ret_cty = self.ctype(&self.cur_ret.clone());
                let rparams: Vec<(String, Ty)> = info.sig.params.iter().map(|p| (p.name.clone(), self.real(&p.ty))).collect();
                let safe = crate::range::analyze_body(self.prog, &info.def.body, &rparams);
                self.safe_ops.extend(safe);
                if let Some(loop_def) = self.try_emit_accum_loop(&info, &job.c_name, &params, &param_names, &ret_cty) {
                    return loop_def;
                }
                self.cell_decls = captured_decl_ids(&info.def.body, self.prog);
                let ptr_ret = self.is_ptr_like(&self.cur_ret.clone());
                let body = self.emit_seq_expr_mode(&info.def.body, ptr_ret, true);
                format!("static {} {}({}) {{ {} return {}; }}", ret_cty, job.c_name, if params.is_empty() { "void".into() } else { params.join(", ") }, guards, body)
            }
            JobKind::Impl { impl_idx, method, subst } => {
                let imp = self.prog.impls[*impl_idx].clone();
                let m = imp.methods[method].clone();
                self.cur_subst = subst.clone();
                self.cur_ret = self.real(&m.sig.ret);
                let mut params = Vec::new();
                let mut guards = String::new();
                for (i, p) in m.sig.params.iter().enumerate() {
                    let inner = self.real(&p.ty);
                    let eff = self.param_eff(&inner, p.mode);
                    let cty = self.ctype(&eff);
                    let argname = format!("p{}", i);
                    if p.mode == Mode::Take {
                        if let Some((stmt, cname, gv)) = self.make_guard(&inner, &argname) {
                            guards.push_str(&stmt);
                            self.scopes.last_mut().unwrap().insert(
                                p.name.clone(),
                                VarInfo { c_name: cname, ty: inner.clone(), guard: Some(gv), mutable: false, is_cell: false },
                            );
                        } else {
                            self.scopes.last_mut().unwrap().insert(
                                p.name.clone(),
                                VarInfo { c_name: argname.clone(), ty: eff.clone(), guard: None, mutable: p.mode == Mode::Edit, is_cell: false },
                            );
                        }
                    } else {
                        self.scopes.last_mut().unwrap().insert(
                            p.name.clone(),
                            VarInfo { c_name: argname.clone(), ty: eff.clone(), guard: None, mutable: p.mode == Mode::Edit, is_cell: false },
                        );
                    }
                    params.push(format!("{} {}", cty, argname));
                }
                let ret_cty = self.ctype(&self.cur_ret.clone());
                let rparams: Vec<(String, Ty)> = m.sig.params.iter().map(|p| (p.name.clone(), self.real(&p.ty))).collect();
                let safe = crate::range::analyze_body(self.prog, &m.def.body, &rparams);
                self.safe_ops.extend(safe);
                self.cell_decls = captured_decl_ids(&m.def.body, self.prog);
                let ptr_ret = self.is_ptr_like(&self.cur_ret.clone());
                let body = self.emit_seq_expr_mode(&m.def.body, ptr_ret, true);
                format!("static {} {}({}) {{ {} return {}; }}", ret_cty, job.c_name, if params.is_empty() { "void".into() } else { params.join(", ") }, guards, body)
            }
            JobKind::Const { canon, is_static } => {
                let ci = if *is_static { self.prog.statics.get(canon) } else { self.prog.consts.get(canon) }.cloned().unwrap();
                self.cur_subst = HashMap::new();
                let ty = self.real(&self.prog.resolve_ty(&ci.ty));
                self.cur_ret = ty.clone();
                let safe = crate::range::analyze_body(self.prog, &[ci.value.clone()], &[]);
                self.safe_ops.extend(safe);
                self.cell_decls = captured_decl_ids(std::slice::from_ref(&ci.value), self.prog);
                let val = self.build_expr(&ci.value);
                let ct = self.ctype(&ty);
                let clone = self.ensure_helper("clone_static", &ty);
                let drop_h = if *is_static { self.ensure_drop_helper(&ty) } else { String::new() };
                let storage = format!("{}_storage", job.c_name);
                let init = format!("{}_init", job.c_name);
                if *is_static {
                    self.static_drops.push((storage.clone(), drop_h));
                }
                format!(
                    "static {} {}; static void {}(void) {{ crips_tmp_frame __init_tf = {{0}}; crips_tmp_push(&__init_tf, 1); {} __val = {}; crips_tmp_park_and_pop(&__init_tf); {} = __val; }} static {} {}(void) {{ return {}({}); }}",
                    ct, storage, init, ct, val, storage, ct, job.c_name, clone, storage
                )
            }
            JobKind::Thunk { params, ret, body, captures, env_name, subst } => {
                self.cur_subst = subst.clone();
                self.cur_ret = ret.clone();
                self.cell_decls = captured_decl_ids(body, self.prog);
                // captured vars live in env struct
                let env_var = format!("__env");
                for cap in captures {
                    if cap.is_cell {
                        let field = format!("((({}*){})->{})", env_name, env_var, cap.c_name);
                        self.scopes.last_mut().unwrap().insert(
                            cap.name.clone(),
                            VarInfo { c_name: field, ty: cap.ty.clone(), guard: None, mutable: true, is_cell: true },
                        );
                    } else {
                        let cap_ty = self.real(&cap.ty);
                        self.scopes.last_mut().unwrap().insert(
                            cap.name.clone(),
                            VarInfo { c_name: format!("((({}*){})->{})", env_name, env_var, cap.c_name), ty: cap_ty, guard: None, mutable: false, is_cell: false },
                        );
                    }
                }
                let mut params_c = Vec::new();
                let mut guards = String::new();
                for (i, (name, mode, ty)) in params.iter().enumerate() {
                    let eff = self.param_eff(ty, *mode);
                    let cty = self.ctype(&eff);
                    let argname = format!("p{}", i);
                    if *mode == Mode::Take {
                        if let Some((stmt, cname, gv)) = self.make_guard(ty, &argname) {
                            guards.push_str(&stmt);
                            self.scopes.last_mut().unwrap().insert(
                                name.clone(),
                                VarInfo { c_name: cname, ty: ty.clone(), guard: Some(gv), mutable: false, is_cell: false },
                            );
                        } else {
                            self.scopes.last_mut().unwrap().insert(
                                name.clone(),
                                VarInfo { c_name: argname.clone(), ty: eff, guard: None, mutable: false, is_cell: false },
                            );
                        }
                    } else {
                        self.scopes.last_mut().unwrap().insert(
                            name.clone(),
                            VarInfo { c_name: argname.clone(), ty: eff, guard: None, mutable: *mode == Mode::Edit, is_cell: false },
                        );
                    }
                    params_c.push(format!("{} {}", cty, argname));
                }
                let ret_cty = self.ctype(ret);
                let rparams: Vec<(String, Ty)> = params.iter().map(|(n, _m, t)| (n.clone(), t.clone())).collect();
                let safe = crate::range::analyze_body(self.prog, body, &rparams);
                self.safe_ops.extend(safe);
                let ptr_ret = self.is_ptr_like(&self.cur_ret.clone());
                let body_expr = self.emit_seq_expr_mode(body, ptr_ret, true);
                let mut sig = vec![format!("void* {}", env_var)];
                sig.extend(params_c);
                format!(
                    "static {} {}({}) {{ {} (void){}; return {}; }}",
                    ret_cty,
                    job.c_name,
                    sig.join(", "),
                    guards,
                    env_var,
                    body_expr
                )
            }
            JobKind::CaneThunk { canon, subst } => {
                let info = self.prog.canes[canon].clone();
                self.cur_subst = subst.clone();
                self.cur_ret = self.real(&info.sig.ret);
                let mut params_c = Vec::new();
                let mut call_args = Vec::new();
                for (i, p) in info.sig.params.iter().enumerate() {
                    let inner = self.real(&p.ty);
                    let eff = self.param_eff(&inner, p.mode);
                    let cty = self.ctype(&eff);
                    let argname = format!("p{}", i);
                    params_c.push(format!("{} {}", cty, argname));
                    let _ = p.mode;
                    call_args.push(argname);
                }
                let mut sig = vec!["void* __env".to_string()];
                sig.extend(params_c);
                let (cname, _) = (self.request_cane(canon, subst), ());
                format!(
                    "static {} {}({}) {{ (void)__env; return {}({}); }}",
                    self.ctype(&self.cur_ret.clone()),
                    job.c_name,
                    sig.join(", "),
                    cname,
                    call_args.join(", ")
                )
            }
        }
    }

    // ------------------------------------------------------------------
    // Expression codegen
    // ------------------------------------------------------------------

    fn lookup_var(&self, name: &str) -> Option<VarInfo> {
        for s in self.scopes.iter().rev() {
            if let Some(v) = s.get(name) {
                return Some(v.clone());
            }
        }
        None
    }

    fn is_ptr_like(&self, ty: &Ty) -> bool {
        matches!(ty, Ty::View(_) | Ty::Edit(_))
    }

    fn load(&self, code: &str, ty: &Ty) -> String {
        if self_ptr_like(ty) {
            format!("(*({}))", code)
        } else {
            code.to_string()
        }
    }

    fn type_is_copy(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Named(canon, _) => self.prog.blueprints.get(canon).map(|b| b.is_copy).unwrap_or_else(|| ty.is_copy()),
            _ => ty.is_copy(),
        }
    }

    fn build_expected_val(&mut self, a: &Expr, expected: &Ty) -> String {
        let et = self.real(expected);
        let at = self.real(&self.prog.expr_type(a.id));
        if matches!(et, Ty::Any(_, _)) && !matches!(at, Ty::Any(_, _)) {
            if let Some(w) = self.wrap_any(a, &et, true) {
                return w;
            }
        }
        self.build_val(a)
    }

    fn field_ty_of(&self, obj_ty: &Ty, field: &str) -> Option<Ty> {
        let inner = self.real(obj_ty.deref());
        if let Ty::Named(canon, args) = inner {
            let bp = self.prog.blueprints.get(&canon)?;
            let fields = match &bp.kind {
                BlueprintKindInfo::Record(fs) => fs,
                _ => return None,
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

    fn emit_seq_expr(&mut self, body: &[Expr]) -> String {
        self.emit_seq_expr_mode(body, false, false)
    }

    fn build_ret_expr(&mut self, e: &Expr) -> String {
        let t = self.real(&self.prog.expr_type(e.id));
        if !self.is_ptr_like(&t) {
            return self.build_val(e);
        }
        match &e.kind {
            ExprKind::If { cond, then_branch, else_branch } => {
                let c = self.build_expr(cond);
                let tt = self.real(&self.prog.expr_type(then_branch.id));
                let et = self.real(&self.prog.expr_type(else_branch.id));
                let tval = if tt.is_never() { self.build_expr(then_branch) } else { self.build_ret_expr(then_branch) };
                let eval = if et.is_never() { self.build_expr(else_branch) } else { self.build_ret_expr(else_branch) };
                if !tt.is_never() && !et.is_never() {
                    return format!("(({}) ? ({}) : ({}))", c, tval, eval);
                }
                let rcty = self.ctype(&t);
                let rv = self.fresh("ifv");
                let then_stmt = if tt.is_never() { format!("{};", tval) } else { format!("{} = {};", rv, tval) };
                let else_stmt = if et.is_never() { format!("{};", eval) } else { format!("{} = {};", rv, eval) };
                format!("({{ {} {} = {{0}}; if ({}) {{ {} }} else {{ {} }} {}; }})", rcty, rv, c, then_stmt, else_stmt, rv)
            }
            ExprKind::Match { scrutinee, arms } => self.build_match_mode(e, scrutinee, arms, true),
            ExprKind::Do(body) => self.emit_seq_expr_mode(body, true, false),
            ExprKind::Unsafe(body) => self.emit_seq_expr_mode(body, true, false),
            _ => self.build_expr(e),
        }
    }

    fn body_may_alloc_text(&self, body: &[Expr]) -> bool {
        body.iter().any(|e| self.expr_may_alloc_text(e))
    }

    fn expr_may_alloc_text(&self, e: &Expr) -> bool {
        let ty = self.real(&self.prog.expr_type(e.id));
        if self.ty_has_text(&ty)
            && !matches!(e.kind, ExprKind::Var(_) | ExprKind::Text(_) | ExprKind::Unit)
        {
            return true;
        }
        match &e.kind {
            ExprKind::Call(c, args) => {
                if self.expr_may_alloc_text(c) {
                    return true;
                }
                args.iter().any(|a| self.expr_may_alloc_text(a))
            }
            ExprKind::Let { value, .. } => self.expr_may_alloc_text(value),
            ExprKind::Put { object: _, field: _, value } => self.expr_may_alloc_text(value),
            ExprKind::Get { object, .. } => self.expr_may_alloc_text(object),
            ExprKind::If { cond, then_branch, else_branch } => {
                self.expr_may_alloc_text(cond)
                    || self.expr_may_alloc_text(then_branch)
                    || self.expr_may_alloc_text(else_branch)
            }
            ExprKind::Do(b) | ExprKind::Unsafe(b) => self.body_may_alloc_text(b),
            ExprKind::Match { scrutinee, arms } => {
                self.expr_may_alloc_text(scrutinee)
                    || arms.iter().any(|a| {
                        a.guard.as_ref().map(|g| self.expr_may_alloc_text(g)).unwrap_or(false)
                            || self.body_may_alloc_text(&a.body)
                    })
            }
            ExprKind::While { cond, body } => {
                self.expr_may_alloc_text(cond) || self.body_may_alloc_text(body)
            }
            ExprKind::Loop { body } => self.body_may_alloc_text(body),
            ExprKind::For { iter, body, .. } => {
                self.expr_may_alloc_text(iter) || self.body_may_alloc_text(body)
            }
            ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Try(v)
            | ExprKind::Spawn(v) | ExprKind::Await(v) => self.expr_may_alloc_text(v),
            ExprKind::Lambda { body, .. } => self.body_may_alloc_text(body),
            _ => false,
        }
    }

    fn emit_seq_expr_mode(&mut self, body: &[Expr], view_ret: bool, fn_body: bool) -> String {
        self.scopes.push(HashMap::new());
        let tasklist = self.fresh("tasks");
        self.task_scopes.push((tasklist.clone(), false));
        let need_frame = self.body_may_alloc_text(body);
        let tf = self.fresh("tf");
        let mut stmts = if need_frame {
            format!(
                "__attribute__((cleanup(crips_tmp_frame_cleanup))) crips_tmp_frame {} = {{0}}; crips_tmp_push(&{}, {}); ",
                tf, tf, if fn_body { 1 } else { 0 }
            )
        } else {
            String::new()
        };
        let mut last_val = String::from("0");
        for (i, e) in body.iter().enumerate() {
            let is_last = i + 1 == body.len();
            match &e.kind {
                ExprKind::Let { mutable, name, ty, value } => {
                    let vt = match ty {
                        Some(_) => self.prog.let_decl_ty.get(&e.id).map(|t| self.real(t)).unwrap_or_else(|| self.real(&self.prog.expr_type(value.id))),
                        None => self.real(&self.prog.expr_type(value.id)),
                    };
                    let cty = self.ctype(&vt);
                    let declared_any = matches!(vt, Ty::Any(_, _));
                    let decl_id = self.prog.let_decl_ids.get(&e.id).copied();
                    let is_cell = *mutable && decl_id.map(|id| self.cell_decls.contains(&id)).unwrap_or(false);
                    if !declared_any {
                        stmts.push_str(&self.moved_mark_stmt(value));
                    }
                    let val = if self.is_ptr_like(&vt) {
                        self.build_ret_expr(value)
                    } else {
                        self.build_owned_expected_val(value, &vt)
                    };
                    if is_cell {
                        let val = if self.ty_has_text(&vt) {
                            self.walk_wrap(&vt, &val, false, false)
                        } else {
                            val
                        };
                        let drop_fn = self.ensure_cell_drop_wrapper(&vt);
                        let cname = self.fresh(&format!("cell_{}", sanitize(name)));
                        let gv = self.fresh("cg");
                        stmts.push_str(&format!(
                            "{}* {} = ({}*)crips_cell_alloc(sizeof({}), {}); *{} = {}; ",
                            cty, cname, cty, cty, drop_fn, cname, val
                        ));
                        stmts.push_str(&format!(
                            "__attribute__((cleanup(crips_cell_guard_cleanup))) crips_cell_guard {} = {{ (void**)&{} }}; ",
                            gv, cname
                        ));
                        self.scopes.last_mut().unwrap().insert(
                            name.clone(),
                            VarInfo { c_name: cname, ty: vt, guard: None, mutable: *mutable, is_cell: true },
                        );
                    } else if let Some((gstmt, cname, gv)) = self.make_guard(&vt, &val) {
                        stmts.push_str(&gstmt);
                        self.scopes.last_mut().unwrap().insert(
                            name.clone(),
                            VarInfo { c_name: cname, ty: vt, guard: Some(gv), mutable: *mutable, is_cell: false },
                        );
                    } else {
                        let cname = self.fresh(&format!("v_{}", sanitize(name)));
                        stmts.push_str(&format!("{} {} = {}; ", cty, cname, val));
                        self.scopes.last_mut().unwrap().insert(
                            name.clone(),
                            VarInfo { c_name: cname, ty: vt, guard: None, mutable: *mutable, is_cell: false },
                        );
                    }
                    if is_last {
                        last_val = "0".into();
                    }
                }
                _ => {
                    if is_last {
                        let lt = self.real(&self.prog.expr_type(e.id));
                        if lt.is_never() {
                            let code = self.build_expr(e);
                            stmts.push_str(&format!("(void)({}); ", code));
                            last_val = "0".into();
                        } else {
                            stmts.push_str(&self.moved_mark_stmt(e));
                            let raw = if view_ret && self.is_ptr_like(&lt) {
                                self.build_ret_expr(e)
                            } else {
                                self.build_owned_val(e)
                            };
                            last_val = if need_frame && self.ty_has_text(&lt) {
                                self.walk_wrap(&lt, &raw, true, fn_body)
                            } else {
                                raw
                            };
                        }
                    } else {
                        let v = self.build_expr(e);
                        stmts.push_str(&format!("(void)({}); ", v));
                    }
                }
            }
        }
        let (tasklist, task_used) = self.task_scopes.pop().unwrap_or((tasklist, false));
        self.scopes.pop();
        if task_used {
            format!(
                "({{ __attribute__((cleanup(crips_tasklist_cleanup))) crips_tasklist {} = {{0}}; {} {}; }})",
                tasklist, stmts, last_val
            )
        } else {
            format!("({{ {} {}; }})", stmts, last_val)
        }
    }

    fn build_expr(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Unit => "0".into(),
            ExprKind::Bool(b) => if *b { "true".into() } else { "false".into() },
            ExprKind::Char(c) => format!("(uint32_t){}", *c as u32),
            ExprKind::Int(v, _) => {
                let ty = self.real(&self.prog.expr_type(e.id));
                match ty {
                    Ty::Int(w) => {
                        if w.signed() {
                            if *v == i128::MIN { format!("({}LL)", *v + 1) } else { format!("(({}){})", w.c_name(), *v) }
                        } else {
                            format!("(({}){}ULL)", w.c_name(), *v)
                        }
                    }
                    _ => format!("((int64_t){})", *v),
                }
            }
            ExprKind::Float(v, _) => {
                let ty = self.real(&self.prog.expr_type(e.id));
                match ty {
                    Ty::Float(FloatWidth::F32) => format!("((float){:?}f)", *v as f32),
                    _ => format!("((double){:?})", v),
                }
            }
            ExprKind::Text(s) => c_str_lit(s),
            ExprKind::Bytes(b) => {
                let bytes = b.iter().map(|x| format!("{}", x)).collect::<Vec<_>>().join(", ");
                format!("crips_bytes_from_lit((const uint8_t[]){{{}}}, {})", bytes, b.len())
            }
            ExprKind::Var(name) => self.build_var(e, name),
            ExprKind::Call(callee, args) => self.build_call(e, callee, args),
            ExprKind::Let { mutable, name, ty, value } => {
                let vt = match ty {
                    Some(_) => self.prog.let_decl_ty.get(&e.id).map(|t| self.real(t)).unwrap_or_else(|| self.real(&self.prog.expr_type(value.id))),
                    None => self.real(&self.prog.expr_type(value.id)),
                };
                let cty = self.ctype(&vt);
                let declared_any = matches!(vt, Ty::Any(_, _));
                let decl_id = self.prog.let_decl_ids.get(&e.id).copied();
                let is_cell = *mutable && decl_id.map(|id| self.cell_decls.contains(&id)).unwrap_or(false);
                let pre = if declared_any { String::new() } else { self.moved_mark_stmt(value) };
                let val = self.build_owned_expected_val(value, &vt);
                if is_cell {
                    let val = if self.ty_has_text(&vt) {
                        self.walk_wrap(&vt, &val, false, false)
                    } else {
                        val
                    };
                    let drop_fn = self.ensure_cell_drop_wrapper(&vt);
                    let cname = self.fresh(&format!("cell_{}", sanitize(name)));
                    let gv = self.fresh("cg");
                    format!(
                        "({{ {} {}* {} = ({}*)crips_cell_alloc(sizeof({}), {}); *{} = {}; __attribute__((cleanup(crips_cell_guard_cleanup))) crips_cell_guard {} = {{ (void**)&{} }}; (void){}; 0; }})",
                        pre, cty, cname, cty, cty, drop_fn, cname, val, gv, cname, gv
                    )
                } else if let Some((gstmt, _cname, gv)) = self.make_guard(&vt, &val) {
                    format!("({{ {}{} (void){}; 0; }})", pre, gstmt, gv)
                } else {
                    let cname = self.fresh(&format!("v_{}", sanitize(name)));
                    format!("({{ {}{} {} = {}; (void){}; 0; }})", pre, cty, cname, val, cname)
                }
            }
            ExprKind::Put { object, field, value } => {
                let vi = match self.lookup_var(object) {
                    Some(v) => v,
                    None => {
                        self.error(format!("put! target '{}' not found in native codegen", object));
                        return "0".into();
                    }
                };
                let guard = vi.guard.clone();
                let cname = vi.c_name.clone();
                let ty = vi.ty.clone();
                let expected = if let Some(fname) = field {
                    self.field_ty_of(&ty, fname).unwrap_or_else(|| self.real(&self.prog.expr_type(value.id)))
                } else {
                    self.real(ty.deref())
                };
                let at = self.real(&self.prog.expr_type(value.id));
                let borrowed = matches!(at, Ty::View(_) | Ty::Edit(_));
                let expected_real = self.real(&expected);
                let pre = if matches!(expected_real, Ty::Any(_, _)) || borrowed { String::new() } else { self.moved_mark_stmt(value) };
                let v = if self.is_ptr_like(&expected_real) {
                    self.build_ret_expr(value)
                } else {
                    let v = self.build_owned_expected_val(value, &expected);
                    self.stored_value(value, &expected, v)
                };
                if vi.is_cell {
                    let p = vi.c_name;
                    let target = if let Some(fname) = field {
                        let cfield = format!("f_{}", sanitize(fname));
                        format!("((*({})).{})", p, cfield)
                    } else {
                        format!("(*({}))", p)
                    };
                    let drop_old = self.drop_value_stmt(&expected, &target);
                    let cty = self.ctype(&expected_real);
                    let nv = self.fresh("nv");
                    return format!(
                        "({{ crips_cell_lock({p}); {} {} {} = {}; {} {} = {}; crips_cell_unlock({p}); 0; }})",
                        pre, cty, nv, v, drop_old, target, nv, p = p
                    );
                }
                let (target, ptr_like) = if let Some(fname) = field {
                    let cfield = format!("f_{}", sanitize(fname));
                    if self.is_ptr_like(&ty) {
                        (format!("({}->{})", cname, cfield), false)
                    } else {
                        (format!("{}.{}", cname, cfield), false)
                    }
                } else if matches!(ty, Ty::Edit(_)) {
                    (format!("*{}", cname), false)
                } else {
                    (cname.clone(), false)
                };
                let _ = ptr_like;
                if field.is_none() {
                    if let Some(g) = &guard {
                        let real = self.real(&expected);
                        let cty = self.ctype(&real);
                        let drop_fn = self.ensure_drop_helper(&real);
                        let drop_old = if drop_fn.is_empty() {
                            String::new()
                        } else {
                            format!(
                                "if ({}.alive) {{ {}.alive = 0; {}(&({}.value)); }} ",
                                g, g, drop_fn, g
                            )
                        };
                        return format!(
                            "({{ {} {} __nv = {}; {} {} = __nv; {}.alive = 1; 0; }})",
                            pre, cty, v, drop_old, target, g
                        );
                    }
                }
                let drop_old = self.drop_value_stmt(&expected, &target);
                if drop_old.is_empty() && pre.is_empty() {
                    format!("(({} = {}), 0)", target, v)
                } else {
                    let cty = self.ctype(&self.real(&expected));
                    format!(
                        "({{ {} {} __nv = {}; {} {} = __nv; 0; }})",
                        pre, cty, v, drop_old, target
                    )
                }
            }
            ExprKind::Get { object, field } => {
                let ot = self.real(&self.prog.expr_type(object.id));
                let res_ty = self.real(&self.prog.expr_type(e.id));
                let cfield = format!("f_{}", sanitize(field));
                let base = if self.is_ptr_like(&ot) {
                    let oc = self.build_expr(object);
                    format!("({}->{})", oc, cfield)
                } else if let Some(lv) = self.build_lvalue(object) {
                    format!("(({}).{})", lv, cfield)
                } else {
                    let oc = self.build_expr(object);
                    format!("(({}).{})", oc, cfield)
                };
                let field_ty = self.field_ty_of(&ot, field).map(|t| self.real(&t));
                let stored_view = matches!(field_ty, Some(Ty::View(_) | Ty::Edit(_)));
                if matches!(res_ty, Ty::View(_) | Ty::Edit(_)) {
                    if stored_view {
                        base
                    } else {
                        format!("(&{})", base)
                    }
                } else {
                    self.maybe_clone_value(&res_ty, base)
                }
            }
            ExprKind::If { cond, then_branch, else_branch } => {
                let c = self.build_expr(cond);
                let t = self.build_owned_val(then_branch);
                let el = self.build_owned_val(else_branch);
                let tt = self.real(&self.prog.expr_type(then_branch.id));
                let et = self.real(&self.prog.expr_type(else_branch.id));
                if !tt.is_never() && !et.is_never() {
                    let rty = self.real(&self.prog.expr_type(e.id));
                    let pre = if !self.is_ptr_like(&rty) && self.ty_needs_drop(&rty) {
                        format!("{}{}", self.moved_mark_stmt(then_branch), self.moved_mark_stmt(else_branch))
                    } else {
                        String::new()
                    };
                    if pre.is_empty() {
                        return format!("(({}) ? ({}) : ({}))", c, t, el);
                    }
                    return format!("({{ {} (({}) ? ({}) : ({})); }})", pre, c, t, el);
                }
                let rty = self.real(&self.prog.expr_type(e.id));
                let rcty = self.ctype(&rty);
                let rv = self.fresh("ifr");
                let then_stmt = if tt.is_never() { format!("{};", t) } else { format!("{} = {};", rv, t) };
                let else_stmt = if et.is_never() { format!("{};", el) } else { format!("{} = {};", rv, el) };
                format!("({{ {} {} = {{0}}; if ({}) {{ {} }} else {{ {} }} {}; }})", rcty, rv, c, then_stmt, else_stmt, rv)
            }
            ExprKind::Do(body) => self.emit_seq_expr(body),
            ExprKind::Match { scrutinee, arms } => self.build_match(e, scrutinee, arms),
            ExprKind::While { cond, body } => {
                let c = self.build_expr(cond);
                self.loops.push(LoopCtx { result_var: None, result_ty: Ty::Unit });
                let b = self.emit_seq_expr(body);
                self.loops.pop();
                format!("({{ while ({}) {{ (void)({}); }} 0; }})", c, b)
            }
            ExprKind::Loop { body } => {
                let rty = self.real(&self.prog.expr_type(e.id));
                let cty = self.ctype(&rty);
                let rv = self.fresh("loopres");
                self.loops.push(LoopCtx { result_var: Some(rv.clone()), result_ty: rty });
                let b = self.emit_seq_expr(body);
                self.loops.pop();
                format!("({{ {} {} = {{0}}; while (1) {{ (void)({}); }} {}; }})", cty, rv, b, rv)
            }
            ExprKind::For { pattern, iter, body } => self.build_for(e, pattern, iter, body),
            ExprKind::Break(v) => {
                let ctx = self.loops.last().cloned();
                if let (Some(v), Some(ctx)) = (v, &ctx) {
                    if let Some(rv) = &ctx.result_var {
                        let pre = if !self.is_ptr_like(&ctx.result_ty) && self.ty_needs_drop(&ctx.result_ty) {
                            self.moved_mark_stmt(v)
                        } else {
                            String::new()
                        };
                        let val = self.build_owned_val(v);
                        let val = self.walk_wrap(&ctx.result_ty, &val, true, true);
                        return format!("({{ {} {} = {}; break; }})", pre, rv, val);
                    }
                }
                let _ = ctx;
                "({ break; })".into()
            }
            ExprKind::Continue => "({ continue; })".into(),
            ExprKind::Return(v) => {
                let ret_cty = self.ctype(&self.cur_ret.clone());
                let expected = self.cur_ret.clone();
                let exp_real = self.real(&expected);
                match v {
                    Some(v) => {
                        if self.is_ptr_like(&exp_real) {
                            let val = self.build_ret_expr(v);
                            return format!("({{ return ({})({}); }})", ret_cty, val);
                        }
                        let pre = if matches!(exp_real, Ty::Any(_, _)) { String::new() } else { self.moved_mark_stmt(v) };
                        let val = self.build_owned_expected_val(v, &expected);
                        let val = if matches!(exp_real, Ty::Any(_, _)) {
                            self.clear_any_origin(val, &exp_real)
                        } else {
                            val
                        };
                        let val = self.walk_wrap(&exp_real, &val, true, true);
                        format!("({{ {} return ({})({}); }})", pre, ret_cty, val)
                    }
                    None => format!("({{ return ({})(0); }})", ret_cty),
                }
            }
            ExprKind::Lambda { params, body, .. } => self.build_lambda(e, params, body),
            ExprKind::Try(inner) => self.build_try(e, inner),
            ExprKind::Unsafe(body) => self.emit_seq_expr(body),
            ExprKind::Spawn(inner) => {
                let rty = self.real(&self.prog.expr_type(e.id));
                let task_ct = self.ctype(&rty);
                let r = match &rty {
                    Ty::Task(t) => (**t).clone(),
                    _ => Ty::Error,
                };
                let it = self.real(&self.prog.expr_type(inner.id));
                let cane_ct = self.ctype(&it);
                let (rt_ct, rc_ct) = (self.ctype(&r), self.ctype(&it));
                let _ = rc_ct;
                let tramp = self.ensure_task_tramp(&r, &it, &cane_ct);
                let spawn_pre = String::new();
                let mut code = self.build_expr(inner);
                if let ExprKind::Var(vn) = &inner.kind {
                    if self.lookup_var(vn).is_some() && matches!(&it, Ty::Cane(_, _)) {
                        let h = self.ensure_helper("clone", &it);
                        code = format!("{}({})", h, code);
                    }
                }
                let scope_reg = if let Some((tl, used)) = self.task_scopes.last_mut() {
                    *used = true;
                    format!("crips_tasklist_add(&{}, __tc); ", tl)
                } else {
                    String::new()
                };
                format!(
                    "({{ {} {}* __c = ({}*)crips_xmalloc(sizeof({})); *__c = {}; crips_task_core* __tc = crips_task_spawn({}, (void*)__c); {} ({} )__tc; }})",
                    spawn_pre, cane_ct, cane_ct, cane_ct, code, tramp, scope_reg, task_ct
                )
            }
            ExprKind::Await(inner) => {
                let ity = self.real(&self.prog.expr_type(inner.id));
                let task_ct = self.ctype(&ity);
                let r = match &ity {
                    Ty::Task(t) => (**t).clone(),
                    _ => Ty::Error,
                };
                let r_ct = self.ctype(&r);
                let code = self.build_expr(inner);
                format!(
                    "({{ {} __t = {}; crips_task_join(__t); if (!__t || !__t->result) crips_panic(\"await on a task with no result\"); {} __r = *(({}*)__t->result); crips_xfree(__t->result); __t->result = NULL; __r; }})",
                    task_ct, code, r_ct, r_ct
                )
            }
        }
    }

    fn build_val(&mut self, e: &Expr) -> String {
        let t = if let ExprKind::Var(name) = &e.kind {
            if let Some(vi) = self.lookup_var(name) {
                self.real(&vi.ty)
            } else {
                self.real(&self.prog.expr_type(e.id))
            }
        } else {
            self.real(&self.prog.expr_type(e.id))
        };
        let c = self.build_expr(e);
        if self.is_ptr_like(&t) {
            format!("(*({}))", c)
        } else {
            c
        }
    }

    fn build_lvalue(&mut self, e: &Expr) -> Option<String> {
        match &e.kind {
            ExprKind::Var(name) => {
                let vi = self.lookup_var(name)?;
                if matches!(vi.ty, Ty::View(_) | Ty::Edit(_)) {
                    return None;
                }
                if vi.is_cell {
                    return Some(format!("(*({}))", vi.c_name));
                }
                Some(vi.c_name)
            }
            ExprKind::Get { object, field } => {
                let ot = self.real(&self.prog.expr_type(object.id));
                let cfield = format!("f_{}", sanitize(field));
                if self.is_ptr_like(&ot) {
                    let oc = self.build_expr(object);
                    Some(format!("({}->{})", oc, cfield))
                } else if let Some(lv) = self.build_lvalue(object) {
                    Some(format!("({}.{})", lv, cfield))
                } else {
                    let oc = self.build_expr(object);
                    Some(format!("(({}).{})", oc, cfield))
                }
            }
            _ => None,
        }
    }

    fn build_var(&mut self, e: &Expr, name: &str) -> String {
        if let Some(vi) = self.lookup_var(name) {
            if vi.is_cell {
                let real = self.real(&vi.ty);
                let ct = self.ctype(&real);
                let p = vi.c_name.clone();
                let cv = self.fresh("cv");
                return format!(
                    "({{ crips_cell_lock({p}); {ct} {cv} = *({p}); crips_cell_unlock({p}); {cv}; }})",
                    p = p,
                    ct = ct,
                    cv = cv
                );
            }
            return vi.c_name;
        }
        match self.prog.resolved.get(&e.id).cloned() {
            Some(Resolve::Const { canon }) => {
                if let Some(ci) = self.prog.consts.get(&canon).cloned() {
                    if matches!(
                        ci.value.kind,
                        ExprKind::Int(..)
                            | ExprKind::Float(..)
                            | ExprKind::Bool(..)
                            | ExprKind::Char(..)
                            | ExprKind::Unit
                    ) {
                        return self.build_expr(&ci.value);
                    }
                }
                let f = self.request_const(&canon, false);
                format!("{}()", f)
            }
            Some(Resolve::Static { canon }) => {
                if let Some(ci) = self.prog.statics.get(&canon).cloned() {
                    if matches!(
                        ci.value.kind,
                        ExprKind::Int(..)
                            | ExprKind::Float(..)
                            | ExprKind::Bool(..)
                            | ExprKind::Char(..)
                            | ExprKind::Unit
                    ) {
                        return self.build_expr(&ci.value);
                    }
                }
                let f = self.request_const(&canon, true);
                format!("{}()", f)
            }
            Some(Resolve::Cane { canon }) => {
                // create a closure value wrapping the named cane
                let cty = self.real(&self.prog.expr_type(e.id));
                match cty {
                    Ty::Cane(_, _) => {
                        let info = self.prog.canes.get(&canon).cloned().unwrap();
                        let subst: HashMap<String, Ty> = info.type_params.iter().map(|tp| (tp.clone(), Ty::Unit)).collect();
                        let _ = subst;
                        self.make_named_cane_closure(e, &canon)
                    }
                    _ => "0".into(),
                }
            }
            Some(Resolve::Constructor { blueprint, case, .. }) => {
                let ty = self.real(&self.prog.expr_type(e.id));
                self.emit_ctor(&blueprint, &case, &[], &ty)
            }
            _ => {
                self.error(format!("unbound variable '{}' in native codegen", name));
                "0".into()
            }
        }
    }

    fn make_named_cane_closure(&mut self, e: &Expr, canon: &str) -> String {
        let info = self.prog.canes[canon].clone();
        let cty_actual = self.real(&self.prog.expr_type(e.id));
        let mut subst: HashMap<String, Ty> = HashMap::new();
        if !info.type_params.is_empty() {
            if let Ty::Cane(actual_ps, actual_ret) = &cty_actual {
                let mut m: HashMap<String, Ty> = HashMap::new();
                for (i, p) in info.sig.params.iter().enumerate() {
                    if let Some((_, at)) = actual_ps.get(i) {
                        let _ = match_impl_ty(&p.ty, at, &mut m);
                    }
                }
                let _ = match_impl_ty(&info.sig.ret, actual_ret, &mut m);
                for tp in &info.type_params {
                    let v = m.get(tp).cloned().unwrap_or(Ty::Error);
                    subst.insert(tp.clone(), self.prog.resolve_ty(&v));
                }
            } else {
                self.error(format!(
                    "generic cane '{}' cannot be specialized from non-cane type {}",
                    info.short,
                    ty_display(&cty_actual)
                ));
                return "0".into();
            }
        }
        let ret = self.real_in(&info.sig.ret, &subst);
        let ps: Vec<(Mode, Ty)> = info
            .sig
            .params
            .iter()
            .map(|p| (p.mode, self.real_in(&p.ty, &subst)))
            .collect();
        let cty_name = self.ensure_cane_type(&ps, &ret);
        let mut sub_parts: Vec<String> = Vec::new();
        for tp in &info.type_params {
            let v = subst.get(tp).cloned().unwrap_or(Ty::Unit);
            sub_parts.push(self.mangle(&v));
        }
        let suffix = sanitize(&sub_parts.join("_"));
        let (key, thunk_name) = if info.type_params.is_empty() {
            (
                format!("cane_thunk_{}", sanitize(canon)),
                format!("crips_cthunk_{}", sanitize(canon)),
            )
        } else {
            (
                format!("cane_thunk_{}_{}", sanitize(canon), suffix),
                format!("crips_cthunk_{}_{}", sanitize(canon), suffix),
            )
        };
        if !self.job_keys.contains(&key) {
            self.job_keys.insert(key.clone());
            let mut sig = vec!["void* __env".to_string()];
            for (i, p) in info.sig.params.iter().enumerate() {
                let inner = self.real_in(&p.ty, &subst);
                let eff = self.param_eff(&inner, p.mode);
                sig.push(format!("{} p{}", self.ctype(&eff), i));
            }
            let ret_cty = self.ctype(&ret);
            let proto = format!("static {} {}({});", ret_cty, thunk_name, sig.join(", "));
            self.fn_protos.push(proto);
            self.jobs.push(FnJob {
                key,
                c_name: thunk_name.clone(),
                kind: JobKind::CaneThunk { canon: canon.to_string(), subst: subst.clone() },
            });
        }
        let _ = cty_name;
        let cty = self.ctype(&cty_actual);
        format!("(({}){{ .fn = {}, .env = NULL }})", cty, thunk_name)
    }

    fn build_call(&mut self, call: &Expr, callee: &Expr, args: &[Expr]) -> String {
        let callee_res = self.prog.resolved.get(&callee.id).cloned();
        let call_res = self.prog.resolved.get(&call.id).cloned();
        if let Some(Resolve::Builtin(name)) = callee_res.clone().or_else(|| match call_res.clone() {
            Some(Resolve::Builtin(n)) => Some(Resolve::Builtin(n)),
            _ => None,
        }) {
            // and/or short circuit
            if name == "and" || name == "or" {
                let a = self.build_expr(&args[0]);
                let b = self.build_expr(&args[1]);
                return if name == "and" { format!("(({}) && ({}))", a, b) } else { format!("(({}) || ({}))", a, b) };
            }
            return self.build_builtin(call, &name, args);
        }
        if let Some(Resolve::Constructor { blueprint, case, .. }) = callee_res {
            let ty = self.real(&self.prog.expr_type(call.id));
            let expected_fields: Vec<Ty> = if let Ty::Named(canon, args) = &ty {
                self.prog
                    .blueprints
                    .get(canon)
                    .map(|bp| {
                        let mut map = HashMap::new();
                        for (i, tp) in bp.type_params.iter().enumerate() {
                            map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
                        }
                        match (&bp.kind, &case) {
                            (BlueprintKindInfo::Record(fs), None) => {
                                fs.iter().map(|f| subst_ty(&f.ty, &map)).collect()
                            }
                            (BlueprintKindInfo::Choice(cases), Some(cn)) => cases
                                .iter()
                                .find(|c| &c.name == cn)
                                .map(|c| c.fields.iter().map(|f| subst_ty(&f.ty, &map)).collect())
                                .unwrap_or_default(),
                            _ => Vec::new(),
                        }
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let mut vals = Vec::new();
            let mut mark_pre = String::new();
            for (i, a) in args.iter().enumerate() {
                let at = self.real(&self.prog.expr_type(a.id));
                if let Some(exp) = expected_fields.get(i) {
                    let exp = self.real(exp);
                    if matches!(exp, Ty::Any(_, _)) {
                        if !matches!(at, Ty::Any(_, _)) {
                            if let Some(w) = self.wrap_any(a, &exp, false) {
                                vals.push(w);
                                continue;
                            }
                        } else {
                            let raw = self.build_expr(a);
                            let cleared = self.clear_any_origin(raw, &exp);
                            vals.push(cleared);
                            continue;
                        }
                    }
                    if !self.type_is_copy(&exp) && !matches!(at, Ty::View(_) | Ty::Edit(_)) {
                        mark_pre.push_str(&self.moved_mark_stmt(a));
                    }
                }
                let mut code = self.build_owned_expr(a);
                if let Some(exp) = expected_fields.get(i) {
                    let exp = self.real(exp);
                    if self.is_ptr_like(&exp) {
                        code = self.build_ret_expr(a);
                    } else if matches!(at, Ty::View(_) | Ty::Edit(_)) {
                        let mut val = self.build_val(a);
                        if !self.type_is_copy(&exp) {
                            let h = self.ensure_helper("clone", &exp);
                            val = format!("{}({})", h, val);
                        }
                        code = val;
                    }
                }
                vals.push(code);
            }
            let ctor = self.emit_ctor(&blueprint, &case, &vals, &ty);
            return if mark_pre.is_empty() {
                ctor
            } else {
                format!("({{ {} {}; }})", mark_pre, ctor)
            };
        }
        if let Some(Resolve::Cane { canon }) = self.prog.resolved.get(&callee.id).cloned() {
            return self.build_cane_call(call, &canon, args);
        }
        if let Some(Resolve::ContractMethod { contract, method, dynamic, bound }) = call_res.clone() {
            if dynamic {
                return self.build_dynamic_call(call, &contract, &method, args);
            }
            return self.build_method_call(call, &contract, &method, args, bound);
        }
        // general callee value
        let cv = self.build_expr(callee);
        let cty = self.real(&self.prog.expr_type(callee.id));
        let (params, ret, cv_is_ptr) = match cty {
            Ty::Cane(ps, r) => (ps, *r, false),
            Ty::View(inner) | Ty::Edit(inner) => match *inner {
                Ty::Cane(ps, r) => (ps, *r, true),
                _ => {
                    self.error("attempt to call a non-cane value in native codegen");
                    return "0".into();
                }
            },
            _ => {
                self.error("attempt to call a non-cane value in native codegen");
                return "0".into();
            }
        };
        let cv = if cv_is_ptr { format!("(*({}))", cv) } else { cv };
        let modes: Vec<Mode> = params.iter().map(|(m, _)| *m).collect();
        let formal: Vec<(Mode, Ty)> = params.iter().map(|(m, t)| (*m, t.clone())).collect();
        let mut pre = String::new();
        let mut codes = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let (m, t) = formal.get(i).cloned().unwrap_or((Mode::View, Ty::Error));
            let _ = ret;
            let (code, p) = self.emit_arg(a, m, &t);
            pre.push_str(&p);
            codes.push(code);
        }
        let cname = self.ctype(&Ty::Cane(params.clone(), Box::new(ret.clone())));
        let _ = cname;
        let call_expr = format!("({{ {} __cl = {}; __cl.fn(__cl.env{}); }})", cname, cv, if codes.is_empty() { String::new() } else { format!(", {}", codes.join(", ")) });
        if pre.is_empty() {
            call_expr
        } else {
            format!("({{ {} {}; }})", pre, call_expr)
        }
    }

    fn param_effective(&self, inner: &Ty, mode: Mode) -> Ty {
        self.param_eff(inner, mode)
    }

    fn param_eff(&self, inner: &Ty, mode: Mode) -> Ty {
        match mode {
            Mode::View => {
                if self.type_is_copy(inner) {
                    inner.clone()
                } else {
                    Ty::View(Box::new(inner.clone()))
                }
            }
            Mode::Edit => Ty::Edit(Box::new(inner.clone())),
            Mode::Take => inner.clone(),
        }
    }

    fn emit_arg(&mut self, a: &Expr, mode: Mode, inner: &Ty) -> (String, String) {
        // returns (argument expression, prelude statements)
        if let Ty::Any(_, _) = inner {
            let at = self.real(&self.prog.expr_type(a.id));
            if !matches!(at, Ty::Any(_, _)) {
                if let Some(w) = self.wrap_any(a, inner, true) {
                    if mode == Mode::Edit {
                        let any_ct = self.ctype(inner);
                        let tmp = self.fresh("anya");
                        return (format!("&{}", tmp), format!("{} {} = {}; ", any_ct, tmp, w));
                    }
                    return (w, String::new());
                }
            }
        }
        match mode {
            Mode::Take => {
                let ty = self.real(&self.prog.expr_type(a.id));
                let pre = self.moved_mark_stmt(a);
                if self.is_ptr_like(&ty) {
                    (self.build_val(a), pre)
                } else {
                    (self.build_owned_expr(a), pre)
                }
            }
            Mode::View => {
                if self.type_is_copy(inner) {
                    let ty = self.real(&self.prog.expr_type(a.id));
                    let code = self.build_expr(a);
                    if self.is_ptr_like(&ty) {
                        return (format!("(*({}))", code), String::new());
                    }
                    return (code, String::new());
                }
                let at = self.real(&self.prog.expr_type(a.id));
                if matches!(at, Ty::View(_) | Ty::Edit(_)) {
                    let code = self.build_expr(a);
                    return (code, String::new());
                }
                if let Some(lv) = self.build_lvalue(a) {
                    return (format!("(&({}))", lv), String::new());
                }
                let code = self.build_expr(a);
                if self.ty_needs_drop(inner) {
                    if let Some((gstmt, cname, _gv)) = self.make_guard(inner, &code) {
                        return (format!("(&({}))", cname), gstmt);
                    }
                }
                let tmp = self.fresh("arg");
                let cty = self.ctype(inner);
                (format!("(&{})", tmp), format!("{} {} = {}; ", cty, tmp, code))
            }
            Mode::Edit => {
                let at = self.real(&self.prog.expr_type(a.id));
                if matches!(at, Ty::Edit(_)) {
                    let code = self.build_expr(a);
                    return (code, String::new());
                }
                if let Some(lv) = self.build_lvalue(a) {
                    return (format!("(&({}))", lv), String::new());
                }
                let tmp = self.fresh("arg");
                let cty = self.ctype(inner);
                let code = self.build_expr(a);
                (format!("(&{})", tmp), format!("{} {} = {}; ", cty, tmp, code))
            }
        }
    }

    fn ensure_task_tramp(&mut self, r: &Ty, cane_ty: &Ty, cane_ct: &str) -> String {
        let m = self.mangle(r);
        let key = format!("tasktramp_{}", sanitize(&m));
        let fname = format!("crips_task_tramp_{}", sanitize(&m));
        if self.helper_keys.contains(&key) {
            return fname;
        }
        self.helper_keys.insert(key.clone());
        let r_ct = self.ctype(r);
        let proto = format!("static void* {}(void* p);", fname);
        let def = format!(
            "static void* {}(void* p) {{ {} c = *(({}*)p); crips_xfree(p); {} r = c.fn(c.env); if (c.env) crips_env_release(c.env); {}* out = ({}*)crips_xmalloc(sizeof({})); *out = r; return (void*)out; }}",
            fname, cane_ct, cane_ct, r_ct, r_ct, r_ct, r_ct
        );
        let _ = cane_ty;
        self.helpers.push((key, proto, def));
        fname
    }

    fn maybe_tags(&self) -> (usize, usize) {
        let mut some = 0usize;
        let mut none = 1usize;
        if let Some(bp) = self.prog.blueprints.get("Prelude.Maybe") {
            if let BlueprintKindInfo::Choice(cases) = &bp.kind {
                for c in cases {
                    if c.name == "Some" {
                        some = c.tag;
                    } else if c.name == "None" {
                        none = c.tag;
                    }
                }
            }
        }
        (some, none)
    }

    fn tag_for(&mut self, ty: &Ty) -> i32 {
        let key = self.mangle(ty);
        if let Some(t) = self.any_tags.get(&key) {
            return *t;
        }
        let tag = self.any_tags.len() as i32 + 1;
        self.any_tags.insert(key, tag);
        tag
    }

    fn place_is_mutable(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Var(name) => self.lookup_var(name).map(|v| v.mutable).unwrap_or(false),
            ExprKind::Get { object, .. } => self.place_is_mutable(object),
            _ => false,
        }
    }

    fn clear_any_origin(&mut self, expr: String, any_ty: &Ty) -> String {
        let cty = self.ctype(any_ty);
        format!("({{ {} __q = {}; __q.origin = NULL; __q; }})", cty, expr)
    }

    fn wrap_any(&mut self, arg: &Expr, any_ty: &Ty, allow_origin: bool) -> Option<String> {
        let at = self.real(&self.prog.expr_type(arg.id));
        if matches!(at, Ty::Any(_, _)) {
            return None;
        }
        let concrete = match &at {
            Ty::View(t) | Ty::Edit(t) => (**t).clone(),
            t => t.clone(),
        };
        let any_ct = self.ctype(any_ty);
        let cct = self.ctype(&concrete);
        let tag = self.tag_for(&concrete);
        let origin_expr = if allow_origin && self.place_is_mutable(arg) {
            self.build_lvalue(arg)
                .map(|lv| format!("(void*)&({})", lv))
                .unwrap_or_else(|| "NULL".to_string())
        } else {
            "NULL".to_string()
        };
        let code = self.build_expr(arg);
        let value = if self.is_ptr_like(&at) {
            format!("(*({}))", code)
        } else {
            code
        };
        Some(format!(
            "({{ {} __av = {}; {}* __ap = ({}*)crips_xmalloc(sizeof({})); *__ap = __av; ({} ){{ .tag = {}, .data = (void*)__ap, .origin = {} }}; }})",
            cct, value, cct, cct, cct, any_ct, tag, origin_expr
        ))
    }

    fn build_dynamic_call(&mut self, call: &Expr, contract_short: &str, method: &str, args: &[Expr]) -> String {
        let contract = match self.prog.contracts.values().find(|c| c.short == contract_short).cloned() {
            Some(c) => c,
            None => {
                self.error(format!("unknown contract {} in dynamic call", contract_short));
                return "0".into();
            }
        };
        let cm = match contract.method(method) {
            Some(m) => m.clone(),
            None => {
                self.error(format!("contract {} has no method {}", contract_short, method));
                return "0".into();
            }
        };
        let recv_raw_ty = self.real(&self.prog.expr_type(args[0].id));
        let recv_code_raw = self.build_expr(&args[0]);
        let (recv_ty, recv_code) = match recv_raw_ty {
            Ty::View(inner) | Ty::Edit(inner) => ((*inner).clone(), format!("(*({}))", recv_code_raw)),
            other => (other, recv_code_raw),
        };
        let recv_ct = self.ctype(&recv_ty);
        let mut subst: HashMap<String, Ty> = HashMap::new();
        if let Ty::Any(_, cargs) = &recv_ty {
            for (i, tp) in contract.type_params.iter().enumerate() {
                subst.insert(tp.clone(), cargs.get(i).cloned().unwrap_or(Ty::Error));
            }
        }
        let rty = self.real(&self.prog.expr_type(call.id));
        let rcty = self.ctype(&rty);
        let mut pre = String::new();
        let mut other_codes = Vec::new();
        for (i, a) in args.iter().enumerate().skip(1) {
            let p = match cm.sig.params.get(i) {
                Some(p) => p,
                None => continue,
            };
            let inner = subst_ty(&self.prog.resolve_ty(&p.ty), &subst);
            let (code, pr) = self.emit_arg(a, p.mode, &inner);
            pre.push_str(&pr);
            other_codes.push(code);
        }
        let mut cases = String::new();
        let mut concrete_seen = 0;
        let mut seen_tags: HashSet<i32> = HashSet::new();
        let impls = self.prog.impls.clone();
        let candidates = collect_program_types(self.prog);
        for (idx, imp) in impls.iter().enumerate() {
            if imp.contract != contract_short {
                continue;
            }
            let mut targets: Vec<(Ty, HashMap<String, Ty>)> = Vec::new();
            if imp.type_params.is_empty() {
                let t = self.prog.resolve_ty(&imp.ty);
                if is_concrete_ty(&t) {
                    targets.push((t, HashMap::new()));
                }
            } else {
                for cand in &candidates {
                    let mut m = HashMap::new();
                    if match_impl_ty(&imp.ty, cand, &mut m) && imp.type_params.iter().all(|tp| m.contains_key(tp)) {
                        targets.push((cand.clone(), m));
                    }
                }
            }
            for (cand, mut subst_map) in targets {
                let tag = self.tag_for(&cand);
                if !seen_tags.insert(tag) {
                    continue;
                }
                let imp_ct = self.ctype(&cand);
                subst_map.insert("Self".to_string(), cand.clone());
                let fname = self.request_impl(idx, method, &subst_map);
                let m = match imp.methods.get(method) {
                    Some(m) => m.clone(),
                    None => continue,
                };
                let self_param = m.sig.params.first();
                let self_mode = self_param.map(|p| p.mode).unwrap_or(Mode::View);
                let is_copy = self.type_is_copy(&cand);
                let recv_arg = match self_mode {
                    Mode::View if is_copy => format!("(*(({}*)__a.data))", imp_ct),
                    Mode::View => format!("((const {}*)__a.data)", imp_ct),
                    Mode::Edit => format!("(({}*)__a.data)", imp_ct),
                    Mode::Take if is_copy => format!("(*(({}*)__a.data))", imp_ct),
                    Mode::Take => format!("(*((const {}*)__a.data))", imp_ct),
                };
                let mut call_args = vec![recv_arg];
                call_args.extend(other_codes.iter().cloned());
                let writeback = if self_mode == Mode::Edit {
                    format!(
                        "if (__a.origin) *(({}*)__a.origin) = *(({}*)__a.data); ",
                        imp_ct, imp_ct
                    )
                } else {
                    String::new()
                };
                cases.push_str(&format!(
                    "case {}: __res = {}({}); {} break; ",
                    tag,
                    fname,
                    call_args.join(", "),
                    writeback
                ));
                concrete_seen += 1;
            }
        }
        if concrete_seen == 0 {
            self.error(format!("dynamic dispatch of {} has no concrete implementations in the native backend", contract_short));
            return "0".into();
        }
        format!(
            "({{ {} __a = {}; {} __res = {{0}}; {} switch (__a.tag) {{ {} default: crips_panic(\"no matching implementation for dynamic dispatch\"); }} __res; }})",
            recv_ct, recv_code, rcty, pre, cases
        )
    }

    fn build_cane_call(&mut self, call: &Expr, canon: &str, args: &[Expr]) -> String {
        let info = self.prog.canes[canon].clone();
        if info.is_extern {
            let mut vals = Vec::new();
            for a in args {
                vals.push(self.build_val(a));
            }
            let ret_ty = self.real(&info.sig.ret);
            let ret_cty = self.ctype(&ret_ty);
            let mut params_c = Vec::new();
            for p in &info.sig.params {
                let pt = self.real(&p.ty);
                params_c.push(self.ctype(&pt));
            }
            let cname = format!("crips_extern_{}", sanitize(&info.short));
            return format!("(({} (*)({})){})({})", ret_cty, params_c.join(", "), cname, vals.join(", "));
        }
        // Build substitution map for generic type params.
        let mut subst: HashMap<String, Ty> = HashMap::new();
        if let Some(m) = self.prog.call_substs.get(&call.id) {
            for (k, v) in m {
                subst.insert(k.clone(), self.real(v));
            }
        }
        let cname = self.request_cane(canon, &subst);
        if info.is_unsafe {
            // unsafety already checked statically; mark with a no-op helper for traceability
        }
        let mut pre = String::new();
        let mut codes = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let p = &info.sig.params[i];
            let inner = subst_ty(&p.ty, &subst);
            let (code, pr) = self.emit_arg(a, p.mode, &inner);
            pre.push_str(&pr);
            codes.push(code);
        }
        let call_expr = format!("{}({})", cname, codes.join(", "));
        if pre.is_empty() {
            call_expr
        } else {
            format!("({{ {} {}; }})", pre, call_expr)
        }
    }

    fn build_method_call(&mut self, call: &Expr, _contract: &str, method: &str, args: &[Expr], bound: bool) -> String {
        let (idx, mut subst) = if bound {
            // Resolve implementation from the concrete receiver type at this instantiation.
            let recv_ty = self.real(&self.prog.expr_type(args[0].id));
            let recv_inner = match &recv_ty {
                Ty::View(t) | Ty::Edit(t) => (**t).clone(),
                t => t.clone(),
            };
            let imp = self
                .prog
                .impls
                .iter()
                .enumerate()
                .find(|(_, imp)| imp.contract == _contract && {
                    let mut m = HashMap::new();
                    match_impl_ty(&imp.ty, &recv_inner, &mut m)
                });
            match imp {
                Some((i, imp)) => {
                    let mut m = HashMap::new();
                    match_impl_ty(&imp.ty, &recv_inner, &mut m);
                    (i, m)
                }
                None => {
                    self.error(format!("no implementation of {} for {} in native codegen", _contract, ty_display(&recv_inner)));
                    return "0".into();
                }
            }
        } else {
            let idx = match self.prog.call_impls.get(&call.id) {
                Some(i) => *i,
                None => {
                    self.error(format!("missing implementation for method {}", method));
                    return "0".into();
                }
            };
            let mut m = HashMap::new();
            if let Some(sub) = self.prog.call_substs.get(&call.id) {
                for (k, v) in sub {
                    m.insert(k.clone(), self.real(v));
                }
            }
            (idx, m)
        };
        let imp = self.prog.impls[idx].clone();
        let m = match imp.methods.get(method) {
            Some(m) => m.clone(),
            None => {
                self.error(format!("no method {} on impl {}", method, imp.key));
                return "0".into();
            }
        };
        // ensure Self mapping if not present
        if !subst.contains_key("Self") {
            subst.insert("Self".to_string(), imp.ty.clone());
        }
        // strip impl type params that map to patterns with Gen? values already concrete
        let cname = self.request_impl(idx, method, &subst);
        let mut pre = String::new();
        let mut codes = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let p = match m.sig.params.get(i) {
                Some(p) => p,
                None => continue,
            };
            let inner = subst_ty(&self.prog.resolve_ty(&p.ty), &subst);
            let (code, pr) = self.emit_arg(a, p.mode, &inner);
            pre.push_str(&pr);
            codes.push(code);
        }
        let call_expr = format!("{}({})", cname, codes.join(", "));
        if pre.is_empty() {
            call_expr
        } else {
            format!("({{ {} {}; }})", pre, call_expr)
        }
    }

    fn emit_ctor(&mut self, blueprint: &str, case: &Option<String>, vals: &[String], ty: &Ty) -> String {
        let cty = self.ctype(ty);
        let (canon, args) = match ty {
            Ty::Named(c, a) => (c.clone(), a.clone()),
            _ => (blueprint.to_string(), vec![]),
        };
        let bp = match self.prog.blueprints.get(&canon).or_else(|| self.prog.blueprints.get(blueprint)) {
            Some(b) => b.clone(),
            None => {
                self.error(format!("unknown blueprint {}", blueprint));
                return "0".into();
            }
        };
        let mut map = HashMap::new();
        for (i, tp) in bp.type_params.iter().enumerate() {
            map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
        }
        match (&bp.kind, case) {
            (BlueprintKindInfo::Record(fields), None) => {
                if fields.is_empty() {
                    return format!("(({}){{0}})", cty);
                }
                let init = fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| format!(".f_{} = {}", sanitize(&f.name), vals.get(i).cloned().unwrap_or_else(|| "0".into())))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("(({}){{ {} }})", cty, init)
            }
            (BlueprintKindInfo::Choice(cases), Some(case_name)) => {
                let c = cases.iter().find(|c| &c.name == case_name).cloned();
                match c {
                    Some(c) => {
                        let mut init = format!(".tag = {}", c.tag);
                        let fields_init = if c.fields.is_empty() {
                            String::from("._dummy = 0")
                        } else {
                            c.fields
                                .iter()
                                .enumerate()
                                .map(|(i, f)| format!(".f_{} = {}", sanitize(&f.name), vals.get(i).cloned().unwrap_or_else(|| "0".into())))
                                .collect::<Vec<_>>()
                                .join(", ")
                        };
                        init.push_str(&format!(", .u = {{ .c_{} = {{ {} }} }}", sanitize(case_name), fields_init));
                        format!("(({}){{ {} }})", cty, init)
                    }
                    None => {
                        self.error(format!("unknown case {} on {}", case_name, bp.short));
                        "0".into()
                    }
                }
            }
            _ => "0".into(),
        }
    }

    fn build_match(&mut self, e: &Expr, scrutinee: &Expr, arms: &[MatchArm]) -> String {
        self.build_match_mode(e, scrutinee, arms, false)
    }

    fn build_match_mode(&mut self, e: &Expr, scrutinee: &Expr, arms: &[MatchArm], view_ret: bool) -> String {
        let sty = self.real(&self.prog.expr_type(scrutinee.id));
        let inner_ty = match &sty {
            Ty::View(t) | Ty::Edit(t) => (**t).clone(),
            t => t.clone(),
        };
        let scty = self.ctype(&inner_ty);
        let stmp = self.fresh("matchv");
        let rty = self.real(&self.prog.expr_type(e.id));
        let rcty = self.ctype(&rty);
        let rtmp = self.fresh("matchr");
        let end = self.fresh("matchend");
        let sc = self.build_expr(scrutinee);
        let mut out = format!("({{ {} {} = {}; {} {} = {{0}}; ", scty, stmp, self.load(&sc, &sty), rcty, rtmp);
        for arm in arms {
            self.scopes.push(HashMap::new());
            let mut binds_stmts = String::new();
            let cond = self.pattern_cond(&arm.pattern, &stmp, &inner_ty, &mut binds_stmts);
            let g = if let Some(g) = &arm.guard {
                let gv = self.build_expr(g);
                format!(" && ({})", gv)
            } else {
                String::new()
            };
            let body = if view_ret && self.is_ptr_like(&rty) {
                if arm.body.last().map(|x| self.is_ptr_like(&self.real(&self.prog.expr_type(x.id)))).unwrap_or(false) {
                    self.emit_seq_expr_mode(&arm.body, true, false)
                } else {
                    self.emit_seq_expr(&arm.body)
                }
            } else {
                self.emit_seq_expr(&arm.body)
            };
            out.push_str(&format!(
                "if (({}){}) {{ {} {} = {}; goto {}; }} ",
                cond, g, binds_stmts, rtmp, body, end
            ));
            self.scopes.pop();
        }
        out.push_str(&format!("crips_panic(\"non-exhaustive match\"); {}:; {}; }})", end, rtmp));
        out
    }

    fn pattern_cond(&mut self, pat: &Pattern, path: &str, ty: &Ty, binds: &mut String) -> String {
        match pat {
            Pattern::Wild(_) => "1".into(),
            Pattern::Var(name, _) => {
                let init = self.maybe_clone_value(ty, path.to_string());
                if let Some((gstmt, cname, gv)) = self.make_guard(ty, &init) {
                    binds.push_str(&gstmt);
                    if let Some(scope) = self.scopes.last_mut() {
                        scope.insert(name.clone(), VarInfo { c_name: cname, ty: ty.clone(), guard: Some(gv), mutable: false, is_cell: false });
                    }
                } else {
                    let cty = self.ctype(ty);
                    let cname = self.fresh(&format!("pb_{}", sanitize(name)));
                    binds.push_str(&format!("{} {} = {}; ", cty, cname, init));
                    if let Some(scope) = self.scopes.last_mut() {
                        scope.insert(name.clone(), VarInfo { c_name: cname, ty: ty.clone(), guard: None, mutable: false, is_cell: false });
                    }
                }
                "1".into()
            }
            Pattern::Bool(b, _) => format!("({} == {})", path, if *b { "true" } else { "false" }),
            Pattern::Int(v, _) => format!("({} == (({}){}))", path, self.ctype(ty), v),
            Pattern::Char(c, _) => format!("({} == (uint32_t){})", path, *c as u32),
            Pattern::Text(s, _) => format!("crips_str_eq({}, {})", path, c_str_lit(s)),
            Pattern::Or(alts, _) => {
                let conds: Vec<String> = alts.iter().map(|a| self.pattern_cond(a, path, ty, binds)).collect();
                format!("({})", conds.join(" || "))
            }
            Pattern::Ctor(name, subs, _) => {
                let expected_bp = match ty {
                    Ty::Named(c, _) => Some(c.as_str()),
                    _ => None,
                };
                let lookup = name.rsplit("::").next().unwrap_or(name);
                let ci = match self.prog.find_constructor_for_bp(lookup, expected_bp) {
                    Some(c) => c,
                    None => {
                        self.error(format!("unknown or ambiguous constructor {} in pattern", name));
                        return "0".into();
                    }
                };
                let (canon, args) = match ty {
                    Ty::Named(c, a) if c == &ci.bp_canon => (c.clone(), a.clone()),
                    _ => (ci.bp_canon.clone(), vec![]),
                };
                let bp = match self.prog.blueprints.get(&canon) {
                    Some(b) => b.clone(),
                    None => return "0".into(),
                };
                let mut map = HashMap::new();
                for (i, tp) in bp.type_params.iter().enumerate() {
                    map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
                }
                match (&ci.case, &bp.kind) {
                    (None, BlueprintKindInfo::Record(fields)) => {
                        let mut conds = Vec::new();
                        for (i, sp) in subs.iter().enumerate() {
                            if let Some(f) = fields.get(i) {
                                let ft = subst_ty(&f.ty, &map);
                                let child = format!("({}.f_{})", path, sanitize(&f.name));
                                conds.push(self.pattern_cond(sp, &child, &ft, binds));
                            }
                        }
                        if conds.is_empty() { "1".into() } else { format!("({})", conds.join(" && ")) }
                    }
                    (Some(cname), BlueprintKindInfo::Choice(cases)) => {
                        let c = cases.iter().find(|c| &c.name == cname).cloned();
                        match c {
                            Some(c) => {
                                let mut conds = vec![format!("(({}).tag == {})", path, c.tag)];
                                for (i, sp) in subs.iter().enumerate() {
                                    if let Some(f) = c.fields.get(i) {
                                        let ft = subst_ty(&f.ty, &map);
                                        let child = format!("(({}).u.c_{}.f_{})", path, sanitize(cname), sanitize(&f.name));
                                        let c2 = self.pattern_cond(sp, &child, &ft, binds);
                                        if c2 != "1" {
                                            conds.push(c2);
                                        }
                                    }
                                }
                                format!("({})", conds.join(" && "))
                            }
                            None => "0".into(),
                        }
                    }
                    _ => "0".into(),
                }
            }
        }
    }

    fn build_for(&mut self, _e: &Expr, pattern: &Pattern, iter: &Expr, body: &[Expr]) -> String {
        let it = self.real(&self.prog.expr_type(iter.id));
        let ic = self.build_expr(iter);
        let ival = self.load(&ic, &it);
        let iplain = self.real(&self.prog.expr_type(iter.id));
        let inner_ty = match &iplain {
            Ty::Range(t) => (**t).clone(),
            Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Array" => a.first().cloned().unwrap_or(Ty::Error),
            Ty::Range(_) => Ty::i64(),
            other => other.deref().clone(),
        };
        let inner_ty = match &self.real(&inner_ty) {
            Ty::Range(t) => (**t).clone(),
            Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Array" => a.first().cloned().unwrap_or(Ty::Error),
            t => t.clone(),
        };
        let elem = match &self.real(&inner_ty) {
            Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Array" => a.first().cloned().unwrap_or(Ty::Error),
            t => t.clone(),
        };
        let is_range = matches!(self.real(&iplain), Ty::Range(_));
        if is_range {
            let itmp = self.fresh("iter");
            let cty = self.ctype(&inner_ty);
            let ivar = self.fresh("i");
            self.loops.push(LoopCtx { result_var: None, result_ty: Ty::Unit });
            self.scopes.push(HashMap::new());
            let mut binds = String::new();
            let cond = self.pattern_cond(pattern, &ivar, &inner_ty, &mut binds);
            let b = self.emit_seq_expr(body);
            self.scopes.pop();
            self.loops.pop();
            return format!(
                "({{ {} {} = {}; for ({} {} = {}.start; {} < {}.end; {}++) {{ {} if (!({})) crips_panic(\"for pattern did not match\"); (void)({}); }} 0; }})",
                cty, itmp, ival, cty, ivar, itmp, ivar, itmp, ivar, binds, cond, b
            );
        }
        if let Some(impl_idx) = self.prog.call_impls.get(&_e.id).copied() {
            let imp = self.prog.impls[impl_idx].clone();
            if let Some(method) = imp.methods.get("next").cloned() {
                let subst = self.prog.call_substs.get(&_e.id).cloned().unwrap_or_default();
                let mut map = subst.clone();
                map.insert("Self".to_string(), imp.ty.clone());
                let ret_ty = self.real_in(&method.sig.ret, &map);
                if let Ty::Named(_, targs) = &ret_ty {
                    if let Some(elem) = targs.first().cloned() {
                        let base_ty = match &iplain {
                            Ty::View(t) | Ty::Edit(t) => (**t).clone(),
                            t => t.clone(),
                        };
                        let ict = self.ctype(&base_ty);
                        let mct = self.ctype(&ret_ty);
                        let ect = self.ctype(&elem);
                        let next_fn = self.request_impl(impl_idx, "next", &subst);
                        let (some_tag, none_tag) = self.maybe_tags();
                        let mvar = self.fresh("itm");
                        let elvar = self.fresh("el");
                        let tf = self.fresh("tf");
                        self.loops.push(LoopCtx { result_var: None, result_ty: Ty::Unit });
                        self.scopes.push(HashMap::new());
                        let mut binds = String::new();
                        let cond = self.pattern_cond(pattern, &elvar, &elem, &mut binds);
                        let b = self.emit_seq_expr(body);
                        self.scopes.pop();
                        self.loops.pop();
                        let _ = some_tag;
                        return format!(
                            "({{ {} __it = {}; for (;;) {{ __attribute__((cleanup(crips_tmp_frame_cleanup))) crips_tmp_frame {} = {{0}}; crips_tmp_push(&{}, 0); {} {} = {}(&__it); if ({}.tag == {}) {{ break; }} {} {} = {}.u.c_Some.f_value; {} if (!({})) crips_panic(\"for pattern did not match\"); (void)({}); }} 0; }})",
                            ict, ival, tf, tf, mct, mvar, next_fn, mvar, none_tag, ect, elvar, mvar, binds, cond, b
                        );
                    }
                }
            }
        }
        // Array iteration
        let iplain_arr = self.real(iplain.deref());
        if let Ty::Named(c, _) = &iplain_arr {
            if c == "Prelude.Array" {
                let act = self.ctype(&iplain_arr);
                let atmp = self.fresh("arr");
                let ivar = self.fresh("i");
                let etmp = self.fresh("el");
                let ecty = self.ctype(&elem);
                self.loops.push(LoopCtx { result_var: None, result_ty: Ty::Unit });
                self.scopes.push(HashMap::new());
                let mut binds = String::new();
                let cond = self.pattern_cond(pattern, &etmp, &elem, &mut binds);
                let b = self.emit_seq_expr(body);
                self.scopes.pop();
                self.loops.pop();
                let elem_needs_drop = self.ty_needs_drop(&elem);
                let elem_expr = if elem_needs_drop {
                    let h = self.ensure_helper("clone", &elem);
                    format!("{}({}->data[{}])", h, atmp, ivar)
                } else {
                    format!("{}->data[{}]", atmp, ivar)
                };
                return format!(
                    "({{ {} {} = ({} )({}); for (size_t {} = 0; {} < ({} ? {}->len : 0); {}++) {{ {} {} = {}; {} if (!({})) crips_panic(\"for pattern did not match\"); (void)({}); }} 0; }})",
                    act, atmp, act, ival, ivar, ivar, atmp, atmp, ivar, ecty, etmp, elem_expr, binds, cond, b
                );
            }
        }
        // List iteration
        let ltmp = self.fresh("list");
        let lsc = match &self.real(&iplain) {
            Ty::Named(c, _) if c == "Prelude.List" || c == "Prelude.Array" => self.list_name(&elem),
            _ => self.list_name(&elem),
        };
        let lcty = lsc;
        let ivar = self.fresh("i");
        let etmp = self.fresh("el");
        let ecty = self.ctype(&elem);
        self.loops.push(LoopCtx { result_var: None, result_ty: Ty::Unit });
        self.scopes.push(HashMap::new());
        let mut binds = String::new();
        let cond = self.pattern_cond(pattern, &etmp, &elem, &mut binds);
        let b = self.emit_seq_expr(body);
        self.scopes.pop();
        self.loops.pop();
        let elem_needs_drop = self.ty_needs_drop(&elem);
        format!(
            "({{ {} {} = {}; for (size_t {} = 0; {} < {}.len; {}++) {{ {} {} = {}; {} if (!({})) crips_panic(\"for pattern did not match\"); (void)({}); }} 0; }})",
            lcty,
            ltmp,
            ival,
            ivar,
            ivar,
            ltmp,
            ivar,
            ecty,
            etmp,
            if elem_needs_drop {
                let h = self.ensure_helper("clone", &elem);
                format!("{}({}.data[{}])", h, ltmp, ivar)
            } else {
                format!("{}.data[{}]", ltmp, ivar)
            },
            binds,
            cond,
            b
        )
    }

    fn build_lambda(&mut self, e: &Expr, params: &[Param], body: &[Expr]) -> String {
        let real_ty = self.real(&self.prog.expr_type(e.id));
        let (ps, ret) = match &real_ty {
            Ty::Cane(ps, r) => (ps.clone(), (**r).clone()),
            _ => {
                self.error("cannot determine closure type in native codegen");
                return "0".into();
            }
        };
        let cname = self.ctype(&real_ty);
        // Collect free variables of the closure body.
        let mut free: Vec<(String, Ty)> = Vec::new();
        let mut locals: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
        collect_free_vars(body, &mut locals, &mut free);
        // Types of captured variables from checker table: find a Var expr with that name in body; we approximate by using the local binding's type.
        let mut captures: Vec<Capture> = Vec::new();
        let mut cap_guard_pre = String::new();
        for (name, _) in &free {
            if let Some(vi) = self.lookup_var(name) {
                let vi_real = self.real(&vi.ty);
                if vi.is_cell {
                    let val_ct = self.ctype(&vi_real);
                    let cty = format!("{}*", val_ct);
                    let expr = format!("({})crips_cell_retain((void*)({}))", cty, vi.c_name);
                    captures.push(Capture {
                        name: name.clone(),
                        c_name: format!("c_{}", sanitize(name)),
                        cty,
                        expr,
                        ty: vi_real,
                        is_cell: true,
                    });
                    continue;
                }
                let cty = self.ctype(&vi_real);
                let mut expr = vi.c_name.clone();
                if !self.is_ptr_like(&vi_real) && self.ty_needs_drop(&vi_real) {
                    let h = self.ensure_helper("clone", &vi_real);
                    expr = format!("{}({})", h, expr);
                } else if matches!(vi_real, Ty::Any(_, _)) {
                    expr = self.clear_any_origin(expr, &vi_real);
                }
                if self.ty_has_text(&vi_real) {
                    expr = self.walk_wrap(&vi_real, &expr, false, false);
                }
                captures.push(Capture { name: name.clone(), c_name: format!("c_{}", sanitize(name)), cty, expr, ty: vi_real, is_cell: false });
            }
        }
        let _ = &mut cap_guard_pre;
        // Build env struct.
        let env_id = self.fresh("envt");
        let env_name = format!("crips_Env_{}", env_id);
        let mut env_def = format!("typedef struct {{ ");
        if captures.is_empty() {
            env_def.push_str("int _dummy; ");
        }
        for c in &captures {
            env_def.push_str(&format!("{} {}; ", c.cty, c.c_name));
        }
        env_def.push_str(&format!("}} {};", env_name));
        let dtor_name = format!("crips_env_dtor_{}", env_id);
        let mut dtor_body = String::new();
        for c in &captures {
            if c.is_cell {
                dtor_body.push_str(&format!("crips_cell_release(e->{}); ", c.c_name));
                continue;
            }
            let cty_real = self.real(&c.ty);
            if self.ty_needs_drop(&cty_real) {
                let h = self.ensure_drop_helper(&cty_real);
                if !h.is_empty() {
                    dtor_body.push_str(&format!("{}(&e->{}); ", h, c.c_name));
                }
            }
        }
        self.env_dtors.push(format!(
            "static void {}(void* __p) {{ {}* e = ({}*)__p; (void)e; {} }}",
            dtor_name, env_name, env_name, dtor_body
        ));
        if self.env_keys.insert(env_name.clone()) {
            self.env_defs.push(env_def);
        }
        // Build thunk function.
        let thunk_name = format!("crips_thunk_{}", env_id);
        // Parameter types are already in real form (real_ty was substituted), but body expr types need current subst.
        let param_infos: Vec<(String, Mode, Ty)> = params
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let name = p.name.clone();
                let _ = i;
                (name, p.mode, ps.get(i).map(|(_, t)| t.clone()).unwrap_or(Ty::Error))
            })
            .collect();
        // Effective parameter types for prototype and thunk scope.
        let mut sig_parts = vec!["void* __env".to_string()];
        for (i, (_n, mode, t)) in param_infos.iter().enumerate() {
            let eff = self.param_eff(t, *mode);
            sig_parts.push(format!("{} p{}", self.ctype(&eff), i));
        }
        let ret_cty = self.ctype(&ret);
        self.fn_protos.push(format!("static {} {}({});", ret_cty, thunk_name, sig_parts.join(", ")));
        let key = format!("thunk:{}", thunk_name);
        if !self.job_keys.contains(&key) {
            self.job_keys.insert(key.clone());
            let mut caps_for_job = captures.clone();
            // captured vars need their types for the thunk scope; scope injection uses ty Error but if used as value in operations we need real types.
            // Rebuild capture types from name lookup (already cty string available).
            for c in &mut caps_for_job {
                // store type through a lookup by re-finding in free list using existing vi info
                if let Some(vi) = self.lookup_var(&c.name) {
                    c.cty = c.cty.clone();
                    let _ = vi;
                }
            }
            self.jobs.push(FnJob {
                key,
                c_name: thunk_name.clone(),
                kind: JobKind::Thunk {
                    params: param_infos,
                    ret,
                    body: body.to_vec(),
                    captures: caps_for_job,
                    env_name: env_name.clone(),
                    subst: self.cur_subst.clone(),
                },
            });
        }
        // Closure value expression.
        let mut init = String::new();
        for c in &captures {
            init.push_str(&format!("__e->{} = {}; ", c.c_name, c.expr));
        }
        format!(
            "({{ {}{}* __e = ({}*)crips_env_alloc(sizeof({}), {}); {} (({}){{ .fn = {}, .env = __e }}); }})",
            cap_guard_pre, env_name, env_name, env_name, dtor_name, init, cname, thunk_name
        )
    }

    fn build_try(&mut self, e: &Expr, inner: &Expr) -> String {
        let it = self.real(&self.prog.expr_type(inner.id));
        let mark = if matches!(self.real(&it), Ty::Named(n, _) if n == "Prelude.Outcome") {
            self.moved_mark_stmt(inner)
        } else {
            String::new()
        };
        let ic = self.build_expr(inner);
        let iv = self.load(&ic, &it);
        let itmp = self.fresh("tryv");
        let ict = self.ctype(&match &it {
            Ty::View(t) | Ty::Edit(t) => (**t).clone(),
            t => t.clone(),
        });
        let ret = self.cur_ret.clone();
        let rcty = self.ctype(&ret);
        // Current ret must be Outcome.
        let (_, ret_args) = match &ret {
            Ty::Named(n, a) if n == "Prelude.Outcome" && a.len() == 2 => (n.clone(), a.clone()),
            _ => {
                self.error("? in a native cane that does not return Outcome");
                return "0".into();
            }
        };
        let ok_inner = match &it {
            Ty::Named(n, a) if n == "Prelude.Outcome" && a.len() == 2 => a[0].clone(),
            _ => Ty::Error,
        };
        let err_ty = match &it {
            Ty::Named(n, a) if n == "Prelude.Outcome" && a.len() == 2 => a[1].clone(),
            _ => Ty::Error,
        };
        let expected_err = ret_args[1].clone();
        let _ = ok_inner;
        let err_val = format!("{}.u.c_Err.f_error", itmp);
        let converted = if self.real(&err_ty) != self.real(&expected_err) {
            if let Some(conv) = self.prog.try_conversions.get(&e.id).cloned() {
                let (idx, mut subst) = if let Some(idx) = conv.impl_idx {
                    (idx, conv.subst.iter().map(|(k, v)| (k.clone(), self.real(v))).collect::<HashMap<_, _>>())
                } else {
                    let src = self.real(&conv.source);
                    let tgt = self.real(&conv.target);
                    let impls = self.prog.impls.clone();
                    let mut found = None;
                    for (idx, imp) in impls.iter().enumerate() {
                        if imp.contract != "Error-From" {
                            continue;
                        }
                        let mut m = HashMap::new();
                        if !match_impl_ty(&imp.ty, &src, &mut m) {
                            continue;
                        }
                        let target_ty = if let Some(a) = imp.contract_args.first() {
                            subst_ty(a, &m)
                        } else if let Some(mm) = imp.methods.get("error-from") {
                            subst_ty(&mm.sig.ret, &m)
                        } else {
                            Ty::Error
                        };
                        let target_r = self.real(&self.prog.resolve_ty(&target_ty));
                        if target_r == tgt {
                            found = Some((idx, m));
                            break;
                        }
                    }
                    match found {
                        Some(x) => x,
                        None => {
                            self.error(format!(
                                "no Error-From implementation from {} to {} in native codegen",
                                ty_display(&src),
                                ty_display(&tgt)
                            ));
                            return "0".into();
                        }
                    }
                };
                let imp_ty = self.prog.impls[idx].ty.clone();
                if !subst.contains_key("Self") {
                    subst.insert("Self".to_string(), self.real(&imp_ty));
                }
                let fname = self.request_impl(idx, "error-from", &subst);
                format!("{}({})", fname, err_val)
            } else {
                self.error(format!(
                    "? conversion from {} to {} is missing a resolved implementation",
                    ty_display(&err_ty),
                    ty_display(&expected_err)
                ));
                err_val
            }
        } else {
            err_val
        };
        // Construct return Outcome Err using the return type's case field name ("error").
        let escaped_err = self.walk_wrap(&ret, "__r", true, true);
        format!(
            "({{ {}{} {} = {}; if ({}.tag != 0) {{ {} __r = {{0}}; __r.tag = 1; __r.u.c_Err.f_error = {}; return {}; }} {}.u.c_Ok.f_value; }})",
            mark, ict, itmp, iv, itmp, rcty, converted, escaped_err, itmp
        )
    }

    fn asm_lvalue(&mut self, e: &Expr) -> Option<String> {
        match &e.kind {
            ExprKind::Var(name) => {
                let vi = self.lookup_var(name)?;
                let t = self.real(&vi.ty);
                if vi.is_cell {
                    if self.is_ptr_like(&t) {
                        return Some(format!("(**({}))", vi.c_name));
                    }
                    return Some(format!("(*({}))", vi.c_name));
                }
                if self.is_ptr_like(&t) {
                    Some(format!("(*({}))", vi.c_name))
                } else {
                    Some(vi.c_name)
                }
            }
            ExprKind::Get { object, field } => {
                let ot = self.real(&self.prog.expr_type(object.id));
                let cfield = format!("f_{}", sanitize(field));
                if self.is_ptr_like(&ot) {
                    let oc = self.build_expr(object);
                    Some(format!("({}->{})", oc, cfield))
                } else if let Some(lv) = self.asm_lvalue(object) {
                    Some(format!("({}.{})", lv, cfield))
                } else {
                    let oc = self.build_expr(object);
                    Some(format!("(({}).{})", oc, cfield))
                }
            }
            _ => None,
        }
    }

    fn build_asm(&mut self, call: &Expr) -> String {
        let info = match self.prog.asm_calls.get(&call.id).cloned() {
            Some(i) => i,
            None => {
                self.error("asm call is missing checked operand metadata");
                return "0".into();
            }
        };
        let mut outputs = Vec::new();
        let mut inputs = Vec::new();
        for op in &info.operands {
            match op.kind {
                AsmOperandKind::Out | AsmOperandKind::InOut => {
                    let lv = match self.asm_lvalue(&op.expr) {
                        Some(v) => v,
                        None => {
                            self.error("asm output operand is not an addressable place in native codegen");
                            "0".into()
                        }
                    };
                    outputs.push(format!("\"{}\"({})", c_escape(&op.constraint), lv));
                }
                AsmOperandKind::In => {
                    let code = if asm_constraint_is_pure_memory(&op.constraint) {
                        match self.asm_lvalue(&op.expr) {
                            Some(lv) => lv,
                            None => self.build_val(&op.expr),
                        }
                    } else {
                        self.build_val(&op.expr)
                    };
                    inputs.push(format!("\"{}\"({})", c_escape(&op.constraint), code));
                }
            }
        }
        let mut asm_stmt = format!("__asm__ volatile(\"{}\"", c_escape(&info.template));
        if !outputs.is_empty() || !inputs.is_empty() || !info.clobbers.is_empty() {
            asm_stmt.push_str(&format!(" : {}", outputs.join(", ")));
            asm_stmt.push_str(&format!(" : {}", inputs.join(", ")));
        }
        if !info.clobbers.is_empty() {
            let clobbers = info
                .clobbers
                .iter()
                .map(|c| format!("\"{}\"", c_escape(c)))
                .collect::<Vec<_>>()
                .join(", ");
            asm_stmt.push_str(&format!(" : {}", clobbers));
        }
        asm_stmt.push(')');
        format!("({{ {}; (int64_t)0; }})", asm_stmt)
    }

    fn build_builtin(&mut self, call: &Expr, name: &str, args: &[Expr]) -> String {
        let arg_ty = |cg: &mut Self, i: usize| -> Ty {
            let e = &args[i];
            cg.real(&cg.prog.expr_type(e.id))
        };
        match name {
            "and" | "or" => {
                let a = self.build_val(&args[0]);
                let b = self.build_val(&args[1]);
                if name == "and" { format!("(({}) && ({}))", a, b) } else { format!("(({}) || ({}))", a, b) }
            }
            "+" | "-" | "*" | "/" | "%" => {
                let n = args.len();
                if n == 1 {
                    let t = arg_ty(self, 0);
                    let a = self.build_val(&args[0]);
                    if matches!(t, Ty::Float(_)) {
                        return format!("(-({}))", a);
                    }
                    let ct = self.ctype(&t);
                    if self.safe_ops.contains(&call.id) {
                        return format!("(({})(-({})))", ct, a);
                    }
                    if let Ty::Int(w) = t {
                        if w.signed() {
                            return format!(
                                "({{ {} __v = ({})({}); if (__v == {}) crips_panic(\"integer overflow\"); -__v; }})",
                                ct, ct, a, int_min_macro(w)
                            );
                        }
                        return format!(
                            "({{ {} __v = ({})({}); if (__v != 0) crips_panic(\"integer overflow\"); ({})(0); }})",
                            ct, ct, a, ct
                        );
                    }
                    return format!("({{ {} __v = {}; if (__v == {}_MIN) crips_panic(\"integer overflow\"); -__v; }})", ct, a, ct);
                }
                let t = self.real(&self.prog.expr_type(call.id));
                let a = self.build_val(&args[0]);
                let b = self.build_val(&args[1]);
                if matches!(t, Ty::Float(_)) {
                    return format!("(({}) {} ({}))", a, if name == "%" { "" } else { name }, b);
                }
                let ct = self.ctype(&t);
                if self.safe_ops.contains(&call.id) && matches!(name, "+" | "-" | "*") {
                    return format!("(({})(({}) {} ({})))", ct, a, name, b);
                }
                // Fuse checked multiply-add into one overflow check (matches best-in-class backends).
                if name == "+" && args.len() == 2 && matches!(t, Ty::Int(_)) && !self.safe_ops.contains(&call.id) {
                    if let Some(fused) = self.try_fused_mul_add(args, &ct) {
                        return fused;
                    }
                }
                let signed_min = match t {
                    Ty::Int(w) if w.signed() => Some(int_min_macro(w)),
                    _ => None,
                };
                match name {
                    "+" => format!("({{ {} __r; if (__builtin_add_overflow(({})({}), ({})({}), &__r)) crips_panic(\"integer overflow\"); __r; }})", ct, ct, a, ct, b),
                    "-" => format!("({{ {} __r; if (__builtin_sub_overflow(({})({}), ({})({}), &__r)) crips_panic(\"integer overflow\"); __r; }})", ct, ct, a, ct, b),
                    "*" => format!("({{ {} __r; if (__builtin_mul_overflow(({})({}), ({})({}), &__r)) crips_panic(\"integer overflow\"); __r; }})", ct, ct, a, ct, b),
                    "/" => {
                        if let Some(min) = signed_min {
                            format!("({{ {} __a = ({})({}); {} __b = ({})({}); if (__b == 0) crips_panic(\"integer division by zero\"); if (__a == {} && __b == -1) crips_panic(\"integer overflow\"); __a / __b; }})", ct, ct, a, ct, ct, b, min)
                        } else {
                            format!("({{ {} __a = ({})({}); {} __b = ({})({}); if (__b == 0) crips_panic(\"integer division by zero\"); __a / __b; }})", ct, ct, a, ct, ct, b)
                        }
                    }
                    "%" => {
                        if let Some(min) = signed_min {
                            format!("({{ {} __a = ({})({}); {} __b = ({})({}); if (__b == 0) crips_panic(\"integer modulo by zero\"); {} __r = (__a == {} && __b == -1) ? ({})(0) : ({})(__a % __b); __r; }})", ct, ct, a, ct, ct, b, ct, min, ct, ct)
                        } else {
                            format!("({{ {} __a = ({})({}); {} __b = ({})({}); if (__b == 0) crips_panic(\"integer modulo by zero\"); __a % __b; }})", ct, ct, a, ct, ct, b)
                        }
                    }
                    _ => "0".into(),
                }
            }
            "<" | "<=" | ">" | ">=" => {
                let t = arg_ty(self, 0);
                let a = self.build_val(&args[0]);
                let b = self.build_val(&args[1]);
                if matches!(t, Ty::Text) {
                    let cmp = format!("crips_str_cmp({}, {})", a, b);
                    let op = match name { "<" => "<", "<=" => "<=", ">" => ">", _ => ">=" };
                    return format!("(({}) {} 0)", cmp, op);
                }
                format!("(({}) {} ({}))", a, name, b)
            }
            "==" | "!=" => {
                let t = arg_ty(self, 0);
                let t = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let a = self.build_val(&args[0]);
                let b = self.build_val(&args[1]);
                let h = self.ensure_helper("eq", &t);
                if name == "==" {
                    format!("{}({}, {})", h, a, b)
                } else {
                    format!("(!{}({}, {}))", h, a, b)
                }
            }
            "not" => format!("(!({}))", self.build_val(&args[0])),
            "min" | "max" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let a = self.build_val(&args[0]);
                let b = self.build_val(&args[1]);
                if matches!(rt, Ty::Float(_)) {
                    let fct = if matches!(rt, Ty::Float(FloatWidth::F32)) { "float" } else { "double" };
                    let op = if name == "min" { "<" } else { ">" };
                    return format!(
                        "({{ {f} __a = ({f})({a}); {f} __b = ({f})({b}); (isnan(__a) ? (isnan(__b) ? __a : __b) : (isnan(__b) ? __a : (__a {op} __b ? __a : __b))); }})",
                        f = fct, a = a, b = b, op = op
                    );
                }
                let op = if name == "min" { "<" } else { ">" };
                format!("(({} {} {}) ? ({}):({}))", a, op, b, a, b)
            }
            "abs" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let a = self.build_val(&args[0]);
                if matches!(rt, Ty::Float(_)) {
                    let f = if matches!(rt, Ty::Float(FloatWidth::F32)) { "fabsf" } else { "fabs" };
                    return format!("{}((double)({}))", f, a);
                }
                if let Ty::Int(w) = rt {
                    let ct = self.ctype(&Ty::Int(w));
                    if !w.signed() {
                        return format!("(({})({}))", ct, a);
                    }
                    return format!(
                        "({{ {ct} __a = ({ct})({a}); if (__a == {min}) crips_panic(\"integer overflow\"); (__a < 0 ? -__a : __a); }})",
                        ct = ct, a = a, min = int_min_macro(w)
                    );
                }
                format!("(({}) < 0 ? -({}) : ({}))", a, a, a)
            }
            "format" => self.build_format(call, args),
            "text-len" => format!("crips_utf8_count({})", self.build_val(&args[0])),
            "text-concat" | "concat" => {
                if args.is_empty() {
                    return "crips_str_empty()".into();
                }
                let mut body = String::from("crips_str __c = crips_str_empty(); ");
                for a in args {
                    let c = self.build_val(a);
                    body.push_str(&format!("crips_str_append(&__c, {}); ", c));
                }
                body.push_str("__c;");
                format!("({{ {} }})", body)
            }
            "text-trim" => format!("crips_text_trim({})", self.build_val(&args[0])),
            "text-contains" => format!("crips_text_contains({}, {})", self.build_val(&args[0]), self.build_val(&args[1])),
            "text-starts-with" => format!("crips_text_starts({}, {})", self.build_val(&args[0]), self.build_val(&args[1])),
            "text-ends-with" => format!("crips_text_ends({}, {})", self.build_val(&args[0]), self.build_val(&args[1])),
            "text-slice" | "slice" => format!("crips_text_slice({}, {}, {})", self.build_val(&args[0]), self.build_val(&args[1]), self.build_val(&args[2])),
            "text-split" => {
                let t = self.real(&self.prog.expr_type(call.id));
                let elem = Ty::Text;
                let lname = self.ensure_list_type(&elem);
                self.ensure_list_ops(&elem);
                let s = self.build_val(&args[0]);
                let sep = self.build_val(&args[1]);
                format!(
                    "({{ size_t __n = 0; crips_str* __arr = crips_text_split_arr({}, {}, &__n); {} __l = crips_new_{}(); for (size_t __i = 0; __i < __n; __i++) crips_push_{}(&__l, __arr[__i]); crips_xfree(__arr); __l; }})",
                    s, sep, lname, lname, lname
                )
            }
            "char-code" => format!("((int64_t)({}))", self.build_val(&args[0])),
            "text-from-char" => format!("crips_char_to_str({})", self.build_val(&args[0])),
            "int->text" => format!("crips_i64_to_str((int64_t)({}))", self.build_val(&args[0])),
            "float->text" => format!("crips_f64_to_str((double)({}))", self.build_val(&args[0])),
            "print" => format!("(crips_print_str({}), 0)", self.build_val(&args[0])),
            "println" => {
                if args.is_empty() {
                    "(crips_println_str(crips_str_empty()), 0)".into()
                } else {
                    format!("(crips_println_str({}), 0)", self.build_val(&args[0]))
                }
            }
            "eprintln" | "debug" => {
                if args.is_empty() {
                    "(crips_eprintln_str(crips_str_empty()), 0)".into()
                } else {
                    format!("(crips_eprintln_str({}), 0)", self.build_val(&args[0]))
                }
            }
            "args" => {
                let lname = self.ensure_list_type(&Ty::Text);
                self.ensure_list_ops(&Ty::Text);
                format!("({{ {} __l = crips_new_{}(); for (int __i = 1; __i < crips_argc; __i++) crips_push_{}(&__l, crips_str_from_cstr(crips_argv[__i])); __l; }})", lname, lname, lname)
            }
            "len" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                match &inner {
                    Ty::Text => format!("crips_utf8_count({})", val),
                    Ty::Bytes => format!("((int64_t)({}).len)", val),
                    Ty::Named(c, _) if c == "Prelude.List" => format!("((int64_t)({}).len)", val),
                    Ty::Named(c, args2) if c == "Prelude.Array" => {
                        let elem = args2.first().cloned().unwrap_or(Ty::Error);
                        let len = match args2.get(1) {
                            Some(Ty::ArrayLen(n)) => *n,
                            _ => 0,
                        };
                        let base = self.ensure_builtin_array_type(&elem, len);
                        let bp = format!("{}*", base);
                        format!("({{ {} __p = ({})({}); __p ? (int64_t)__p->len : (int64_t)0; }})", bp, bp, val)
                    }
                    _ => "0".into(),
                }
            }
            "empty?" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                match &inner {
                    Ty::Text => format!("(({}).len == 0)", val),
                    Ty::Bytes => format!("(({}).len == 0)", val),
                    Ty::Named(c, _) if c == "Prelude.List" => format!("(({}).len == 0)", val),
                    Ty::Named(c, args2) if c == "Prelude.Array" => {
                        let elem = args2.first().cloned().unwrap_or(Ty::Error);
                        let len = match args2.get(1) {
                            Some(Ty::ArrayLen(n)) => *n,
                            _ => 0,
                        };
                        let base = self.ensure_builtin_array_type(&elem, len);
                        let bp = format!("{}*", base);
                        format!("({{ {} __p = ({})({}); !__p || __p->len == 0; }})", bp, bp, val)
                    }
                    _ => "false".into(),
                }
            }
            "list" => {
                let t = self.real(&self.prog.expr_type(call.id));
                let elem = match &t {
                    Ty::Named(c, a) if c == "Prelude.List" => a.first().cloned().unwrap_or(Ty::Error),
                    _ => Ty::Error,
                };
                let lname = self.ensure_list_type(&elem);
                self.ensure_list_ops(&elem);
                let mut pre = String::new();
                if !self.type_is_copy(&elem) {
                    for a in args {
                        let at = self.real(&self.prog.expr_type(a.id));
                        if !matches!(at, Ty::View(_) | Ty::Edit(_)) {
                            pre.push_str(&self.moved_mark_stmt(a));
                        }
                    }
                }
                let elem_is_view = matches!(elem, Ty::View(_) | Ty::Edit(_));
                let mut body = format!("{} __l = crips_new_{}(); ", lname, lname);
                for a in args {
                    let mut c = if elem_is_view { self.build_expr(a) } else { self.build_owned_val(a) };
                    let at = self.real(&self.prog.expr_type(a.id));
                    if !elem_is_view && !self.type_is_copy(&elem) && matches!(at, Ty::View(_) | Ty::Edit(_)) {
                        let h = self.ensure_helper("clone", &elem);
                        c = format!("{}({})", h, c);
                    }
                    body.push_str(&format!("crips_push_{}(&__l, {}); ", lname, c));
                }
                body.push_str("__l;");
                format!("({{ {}{} }})", pre, body)
            }
            "array" | "Array" => {
                let t = self.real(&self.prog.expr_type(call.id));
                let elem = array_elem_ty(&t).unwrap_or(Ty::Error);
                let len = array_len_of(&t).unwrap_or(args.len());
                let base = self.ensure_builtin_array_type(&elem, len);
                let bp = format!("{}*", base);
                let ect = self.ctype(&elem);
                let mut pre = String::new();
                if !self.type_is_copy(&elem) {
                    for a in args {
                        let at = self.real(&self.prog.expr_type(a.id));
                        if !matches!(at, Ty::View(_) | Ty::Edit(_)) {
                            pre.push_str(&self.moved_mark_stmt(a));
                        }
                    }
                }
                let mut body = format!(
                    "{} __a = ({} )crips_xmalloc(sizeof(*__a)); __a->len = {}; __a->data = ({}*)crips_xmalloc((__a->len ? __a->len : 1) * sizeof({})); ",
                    bp, bp, len, ect, ect
                );
                let elem_is_view = matches!(elem, Ty::View(_) | Ty::Edit(_));
                for (i, a) in args.iter().enumerate() {
                    let mut c = if elem_is_view { self.build_expr(a) } else { self.build_owned_val(a) };
                    let at = self.real(&self.prog.expr_type(a.id));
                    if !elem_is_view && !self.type_is_copy(&elem) && matches!(at, Ty::View(_) | Ty::Edit(_)) {
                        let h = self.ensure_helper("clone", &elem);
                        c = format!("{}({})", h, c);
                    }
                    c = self.stored_value(a, &elem, c);
                    body.push_str(&format!("__a->data[{}] = {}; ", i, c));
                }
                body.push_str("__a;");
                format!("({{ {}{} }})", pre, body)
            }
            "array-filled" | "array-new" => {
                let t = self.real(&self.prog.expr_type(call.id));
                let elem = array_elem_ty(&t).unwrap_or(Ty::Error);
                let len = array_len_of(&t).unwrap_or(0);
                let fill_idx = if args.len() == 2 { 1 } else { 0 };
                let base = self.ensure_builtin_array_type(&elem, len);
                let bp = format!("{}*", base);
                let ect = self.ctype(&elem);
                let fill_arg = &args[fill_idx];
                let fill_ty = self.real(&self.prog.expr_type(fill_arg.id));
                let borrowed = matches!(fill_ty, Ty::View(_) | Ty::Edit(_));
                let pre = if !self.type_is_copy(&elem) && !borrowed {
                    self.moved_mark_stmt(fill_arg)
                } else {
                    String::new()
                };
                let elem_is_view = matches!(elem, Ty::View(_) | Ty::Edit(_));
                let fill_val = if elem_is_view { self.build_expr(fill_arg) } else { self.build_owned_val(fill_arg) };
                let fill_code = self.stored_value(fill_arg, &elem, fill_val);
                let drop_elem = self.ensure_drop_helper(&self.real(&elem));
                let init = format!(
                    "{} __a = ({} )crips_xmalloc(sizeof(*__a)); __a->len = {}; __a->data = ({}*)crips_xmalloc((__a->len ? __a->len : 1) * sizeof({})); ",
                    bp, bp, len, ect, ect
                );
                if len == 0 {
                    let eval = if borrowed {
                        format!("(void)({}); ", fill_code)
                    } else if !drop_elem.is_empty() {
                        format!("{} __fill = {}; {}(&__fill); ", ect, fill_code, drop_elem)
                    } else {
                        format!("(void)({}); ", fill_code)
                    };
                    format!("({{ {}{} {} __a; }})", pre, eval, init)
                } else {
                    let mut body = format!("{}{} __fill = {}; __a->data[0] = __fill; ", init, ect, fill_code);
                    if self.type_is_copy(&elem) {
                        body.push_str("for (size_t __i = 1; __i < __a->len; __i++) __a->data[__i] = __a->data[0]; ");
                    } else {
                        let clone = self.ensure_helper("clone", &elem);
                        body.push_str(&format!(
                            "for (size_t __i = 1; __i < __a->len; __i++) __a->data[__i] = {}(__a->data[0]); ",
                            clone
                        ));
                    }
                    body.push_str("__a;");
                    format!("({{ {}{} }})", pre, body)
                }
            }
            "array-len" | "array-is-empty?" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let elem = array_elem_ty(&inner).unwrap_or(Ty::Error);
                let len = array_len_of(&inner).unwrap_or(0);
                let base = self.ensure_builtin_array_type(&elem, len);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                if name == "array-len" {
                    format!("({{ {} __p = ({})({}); __p ? (int64_t)__p->len : (int64_t)0; }})", bp, bp, val)
                } else {
                    format!("({{ {} __p = ({})({}); !__p || __p->len == 0; }})", bp, bp, val)
                }
            }
            "at" | "array-at" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let idx = self.build_expr(&args[1]);
                match &inner {
                    Ty::Named(c, a2) if c == "Prelude.List" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let lname = self.ensure_list_type(&elem);
                        self.ensure_list_ops(&elem);
                        let raw = format!("crips_at_{}({}, {})", lname, val, idx);
                        let read = self.maybe_clone_value(&elem, raw);
                        let _ = lname;
                        read
                    }
                    Ty::Named(c, a2) if c == "Prelude.Array" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let len = match a2.get(1) {
                            Some(Ty::ArrayLen(n)) => *n,
                            _ => 0,
                        };
                        let base = self.ensure_builtin_array_type(&elem, len);
                        let bp = format!("{}*", base);
                        let raw = format!(
                            "({{ {} __p = ({})({}); int64_t __i = (int64_t)({}); if (!__p || __i < 0 || (size_t)__i >= __p->len) crips_panic(\"array index out of bounds\"); __p->data[__i]; }})",
                            bp, bp, val, idx
                        );
                        self.maybe_clone_value(&elem, raw)
                    }
                    Ty::Bytes => format!("crips_bytes_at({}, {})", val, idx),
                    Ty::Text => format!("crips_text_at({}, {})", val, idx),
                    _ => "0".into(),
                }
            }
            "set-at!" | "array-set-at!" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let (elem, moved) = match &inner {
                    Ty::Named(c, a2) if c == "Prelude.List" || c == "Prelude.Array" => {
                        (a2.first().cloned().unwrap_or(Ty::Error), true)
                    }
                    _ => (Ty::Error, false),
                };
                let at2 = self.real(&self.prog.expr_type(args[2].id));
                let borrowed2 = matches!(at2, Ty::View(_) | Ty::Edit(_));
                let pre = if moved && !self.type_is_copy(&elem) && !borrowed2 { self.moved_mark_stmt(&args[2]) } else { String::new() };
                let v = self.build_owned_val(&args[2]);
                let v = self.stored_value(&args[2], &elem, v);
                let idx = self.build_expr(&args[1]);
                match &inner {
                    Ty::Named(c, a2) if c == "Prelude.List" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let lname = self.ensure_list_type(&elem);
                        self.ensure_list_ops(&elem);
                        let ptr = match &t {
                            Ty::Edit(_) => self.build_expr(&args[0]),
                            _ => match self.build_lvalue(&args[0]) {
                                Some(lv) => format!("(&({}))", lv),
                                None => {
                                    let tmp = self.fresh("l");
                                    let e0 = self.build_expr(&args[0]);
                                    // fallback shouldn't occur for mutable places
                                    let _ = tmp;
                                    self.error("set-at! requires an addressable list in native codegen");
                                    e0
                                }
                            },
                        };
                        format!("({{ {}(crips_set_{}({}, {}, {}), 0); }})", pre, lname, ptr, idx, v)
                    }
                    Ty::Named(c, a2) if c == "Prelude.Array" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let len = match a2.get(1) {
                            Some(Ty::ArrayLen(n)) => *n,
                            _ => 0,
                        };
                        let base = self.ensure_builtin_array_type(&elem, len);
                        let bp = format!("{}*", base);
                        let drop = self.ensure_drop_helper(&self.real(&elem));
                        let drop_old = if drop.is_empty() { String::new() } else { format!("{}(&__p->data[__i]); ", drop) };
                        let raw0 = self.build_expr(&args[0]);
                        let mv = self.load(&raw0, &t);
                        format!(
                            "({{ {}{} __p = ({})({}); int64_t __i = (int64_t)({}); if (!__p || __i < 0 || (size_t)__i >= __p->len) crips_panic(\"array index out of bounds\"); {}__p->data[__i] = {}; 0; }})",
                            pre, bp, bp, mv, idx, drop_old, v
                        )
                    }
                    Ty::Bytes => {
                        let t0 = self.real(&self.prog.expr_type(args[0].id));
                        let b0 = self.build_expr(&args[0]);
                        let b = if self.is_ptr_like(&t0) { format!("(*({}))", b0) } else { b0 };
                        format!("(crips_bytes_set({}, {}, (uint8_t)({})), 0)", b, idx, v)
                    }
                    _ => "0".into(),
                }
            }
            "push!" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let moved_elem = match &inner {
                    Ty::Named(c, a2) if c == "Prelude.List" => a2.first().cloned().unwrap_or(Ty::Error),
                    _ => Ty::Error,
                };
                let at1 = self.real(&self.prog.expr_type(args[1].id));
                let borrowed1 = matches!(at1, Ty::View(_) | Ty::Edit(_));
                let pre = if !self.type_is_copy(&moved_elem) && !borrowed1 { self.moved_mark_stmt(&args[1]) } else { String::new() };
                let v = self.build_owned_val(&args[1]);
                let v = self.stored_value(&args[1], &moved_elem, v);
                match &inner {
                    Ty::Named(c, a2) if c == "Prelude.List" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let lname = self.ensure_list_type(&elem);
                        self.ensure_list_ops(&elem);
                        let ptr = match &t {
                            Ty::Edit(_) => self.build_expr(&args[0]),
                            _ => match self.build_lvalue(&args[0]) {
                                Some(lv) => format!("(&({}))", lv),
                                None => {
                                    self.error("push! requires an addressable list in native codegen");
                                    "0".into()
                                }
                            },
                        };
                        if pre.is_empty() {
                            format!("(crips_push_{}({}, {}), 0)", lname, ptr, v)
                        } else {
                            format!("({{ {}(crips_push_{}({}, {}), 0); }})", pre, lname, ptr, v)
                        }
                    }
                    _ => "0".into(),
                }
            }
            "pop!" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                match &inner {
                    Ty::Named(c, a2) if c == "Prelude.List" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let lname = self.ensure_list_type(&elem);
                        self.ensure_list_ops(&elem);
                        let ptr = match &t {
                            Ty::Edit(_) => self.build_expr(&args[0]),
                            _ => match self.build_lvalue(&args[0]) {
                                Some(lv) => format!("(&({}))", lv),
                                None => {
                                    self.error("pop! requires an addressable list in native codegen");
                                    "0".into()
                                }
                            },
                        };
                        format!("crips_pop_{}({})", lname, ptr)
                    }
                    _ => "0".into(),
                }
            }
            "clear!" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                match &inner {
                    Ty::Named(c, a2) if c == "Prelude.List" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let lname = self.ensure_list_type(&elem);
                        self.ensure_list_ops(&elem);
                        let ptr = match &t {
                            Ty::Edit(_) => self.build_expr(&args[0]),
                            _ => match self.build_lvalue(&args[0]) {
                                Some(lv) => format!("(&({}))", lv),
                                None => "0".into(),
                            },
                        };
                        format!("(crips_clear_{}({}), 0)", lname, ptr)
                    }
                    _ => "0".into(),
                }
            }
            "box" | "Box" => {
                let t = self.real(&self.prog.expr_type(call.id));
                let elem = match &t {
                    Ty::Named(c, a) if c == "Prelude.Box" => a.first().cloned().unwrap_or(Ty::Error),
                    _ => arg_ty(self, 0),
                };
                let ect = self.ctype(&elem);
                let at0 = self.real(&self.prog.expr_type(args[0].id));
                let borrowed0 = matches!(at0, Ty::View(_) | Ty::Edit(_));
                let pre = if !self.type_is_copy(&elem) && !borrowed0 { self.moved_mark_stmt(&args[0]) } else { String::new() };
                let v = self.build_owned_expr(&args[0]);
                let v = self.stored_value(&args[0], &elem, v);
                format!("({{ {}{}* __b = ({}*)crips_xmalloc(sizeof({})); *__b = {}; __b; }})", pre, ect, ect, ect, v)
            }
            "clone" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let h = self.ensure_helper("clone", &inner);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                format!("{}({})", h, val)
            }
            "range" => {
                format!("((crips_range){{ .start = (int64_t)({}), .end = (int64_t)({}) }})", self.build_val(&args[0]), self.build_val(&args[1]))
            }
            "panic" => format!("crips_panic_str({})", self.build_val(&args[0])),
            "assert" => {
                let c = self.build_expr(&args[0]);
                let msg = if args.len() > 1 {
                    let m = self.build_val(&args[1]);
                    format!("crips_eprintln_str(crips_str_concat(crips_str_lit(\"assertion failed: \", 18), {})); ", m)
                } else {
                    String::new()
                };
                format!("({{ if (!({})) {{ {} crips_panic(\"assertion failed\"); }} 0; }})", c, msg)
            }
            "problem" => {
                let pty = Ty::Named("Prelude.Problem".into(), vec![]);
                let pcty = self.ctype(&pty);
                let lname = self.ensure_list_type(&Ty::Text);
                self.ensure_list_ops(&Ty::Text);
                let msg = self.build_val(&args[0]);
                let mut out = format!("({{ {} __p; __p.f_code = {}; __p.f_message = crips_str_clone({}); __p.f_context = crips_new_{}(); ", pcty, c_str_lit("error"), msg, lname);
                for a in args.iter().skip(1) {
                    let t = self.real(&self.prog.expr_type(a.id));
                    let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                    let h = self.ensure_helper("disp", &inner);
                    let c = self.build_expr(a);
                    let val = self.load(&c, &t);
                    out.push_str(&format!("crips_push_{}(&__p.f_context, crips_str_clone({}({}))); ", lname, h, val));
                }
                out.push_str("__p; })");
                out
            }
            "with-context" => {
                let p = self.build_val(&args[0]);
                let m = self.build_val(&args[1]);
                let lname = self.ensure_list_type(&Ty::Text);
                self.ensure_list_ops(&Ty::Text);
                let pty = Ty::Named("Prelude.Problem".into(), vec![]);
                let clone = self.ensure_helper("clone", &pty);
                format!("({{ {} __p = {}({}); crips_push_{}(&__p.f_context, crips_str_clone({})); __p; }})", self.ctype(&pty), clone, p, lname, m)
            }
            "bytes-zero" => format!("crips_bytes_zeros((int64_t)({}))", self.build_val(&args[0])),
            "bytes-filled" => format!("crips_bytes_filled((int64_t)({}), (uint8_t)({}))", self.build_val(&args[0]), self.build_val(&args[1])),
            "to-i8" | "to-i16" | "to-i32" | "to-i64" | "to-isize" | "to-u8" | "to-u16" | "to-u32"
            | "to-u64" | "to-usize" | "to-f64" | "to-f32" | "to-char" | "to-bool" => {
                let a = self.build_val(&args[0]);
                let src_ty = self.real(&self.prog.expr_type(args[0].id));
                let src_inner = match &src_ty {
                    Ty::View(t) | Ty::Edit(t) => (**t).clone(),
                    x => x.clone(),
                };
                let rt = self.real(&self.prog.expr_type(call.id));
                let ct = self.ctype(&rt);
                if name == "to-char" {
                    if matches!(src_inner, Ty::Float(_)) {
                        return "({{ crips_panic(\"float-to-char conversion out of range\"); 0; }})".into();
                    }
                    if matches!(src_inner, Ty::Char) {
                        return format!("((uint32_t)({}))", a);
                    }
                    return format!("crips_conv_to_char((uint64_t)({}))", a);
                }
                if name == "to-bool" {
                    if matches!(src_inner, Ty::Bool) {
                        return format!("((bool)({}))", a);
                    }
                    if matches!(src_inner, Ty::Float(_)) {
                        return format!("({{ double __v = (double)({}); (__v == 0.0 ? false : (__v == 1.0 ? true : (crips_panic(\"bool conversion out of range\"), false))); }})", a);
                    }
                    return format!("({{ uint64_t __v = (uint64_t)({}); (__v == 0 ? false : (__v == 1 ? true : (crips_panic(\"bool conversion out of range\"), false))); }})", a);
                }
                if name == "to-f64" || name == "to-f32" {
                    if matches!(src_ty, Ty::View(_) | Ty::Edit(_)) {
                        let inner_ct = self.ctype(&src_inner);
                        return format!("(({})(({})({})))", ct, inner_ct, a);
                    }
                    return format!("(({})({}))", ct, a);
                }
                let tw = match &rt {
                    Ty::Int(w) => *w,
                    _ => IntWidth::I64,
                };
                if matches!(src_inner, Ty::Float(_)) {
                    return format!(
                        "(({ct})(crips_f64_to_int_bits((double)({a}), {bits}, {signed})))",
                        ct = ct, a = a, bits = tw.bits(), signed = if tw.signed() { 1 } else { 0 }
                    );
                }
                let ut = int_unsigned_c_type(tw);
                format!("(({ct})({ut})(uint64_t)({a}))", ct = ct, ut = ut, a = a)
            }
            "&" | "|" | "^" => {
                let a = self.build_val(&args[0]);
                let b = self.build_val(&args[1]);
                format!("(({}) {} ({}))", a, name, b)
            }
            "<<" | ">>" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let w = match &rt {
                    Ty::Int(w) => *w,
                    _ => IntWidth::I64,
                };
                let ct = self.ctype(&Ty::Int(w));
                let ut = int_unsigned_c_type(w);
                let a = self.build_val(&args[0]);
                let b = self.build_val(&args[1]);
                let bits = w.bits();
                let mask = if bits == 64 {
                    "~0ULL".to_string()
                } else {
                    format!("((1ULL << {}) - 1ULL)", bits)
                };
                if name == "<<" {
                    format!(
                        "({{ {ct} __a = ({ct})({a}); int64_t __n = (int64_t)({b}); if (__n < 0 || __n >= {bits}) crips_panic(\"shift count out of range\"); {ut} __u = ({ut})__a; __u = ({ut})(__u << (unsigned)__n); {ct} __r; memcpy(&__r, &__u, sizeof(__r)); __r; }})",
                        ct = ct, ut = ut, a = a, b = b, bits = bits
                    )
                } else if w.signed() {
                    format!(
                        "({{ {ct} __a = ({ct})({a}); int64_t __n = (int64_t)({b}); if (__n < 0 || __n >= {bits}) crips_panic(\"shift count out of range\"); uint64_t __u = ((uint64_t)__a) & {mask}; if (__a < 0) __u |= ~{mask}; __u >>= (unsigned)__n; {ut} __u2 = ({ut})(__u & {mask}); {ct} __r; memcpy(&__r, &__u2, sizeof(__r)); __r; }})",
                        ct = ct, ut = ut, a = a, b = b, bits = bits, mask = mask
                    )
                } else {
                    format!(
                        "({{ {ct} __a = ({ct})({a}); int64_t __n = (int64_t)({b}); if (__n < 0 || __n >= {bits}) crips_panic(\"shift count out of range\"); {ut} __u = ({ut})__a; __u >>= (unsigned)__n; ({ct})__u; }})",
                        ct = ct, ut = ut, a = a, b = b, bits = bits
                    )
                }
            }
            "text-concat-many" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let elem = match &inner {
                    Ty::Named(c, a) if c == "Prelude.List" => a.first().cloned().unwrap_or(Ty::Error),
                    _ => Ty::Text,
                };
                let lname = self.ensure_list_type(&elem);
                self.ensure_list_ops(&elem);
                let val = self.build_val(&args[0]);
                format!("crips_str_concat_many(({}).data, ({}).len)", val, val)
            }
            "read-text!" => format!("crips_read_text_panic({})", self.build_val(&args[0])),
            "write-text!" => format!("crips_write_text({}, {})", self.build_val(&args[0]), self.build_val(&args[1])),
            "system" => format!("crips_system({})", self.build_val(&args[0])),
            "read-file" | "write-file" | "parse-int" | "parse-float" => {
                let rty = self.real(&self.prog.expr_type(call.id));
                let rcty = self.ctype(&rty);
                let problem = |cg: &mut Self, msg: String| -> String {
                    let pty = Ty::Named("Prelude.Problem".into(), vec![]);
                    let pcty = cg.ctype(&pty);
                    let lname = cg.ensure_list_type(&Ty::Text);
                    cg.ensure_list_ops(&Ty::Text);
                    format!("({{ {} __p; __p.f_code = {}; __p.f_message = {}; __p.f_context = crips_new_{}(); __p; }})", pcty, c_str_lit("error"), msg, lname)
                };
                match name {
                    "read-file" => {
                        let path = self.build_val(&args[0]);
                        let err = problem(self, c_str_lit("cannot read file"));
                        let ok_val_t = match &rty { Ty::Named(_, a) if a.len() == 2 => a[0].clone(), _ => Ty::Text };
                        let _ = ok_val_t;
                        let ok_ctor = format!("({{ {} __r = {{0}}; __r.tag = 0; __r.u.c_Ok.f_value = crips_str_from_raw_owned((char*)__b.p, __b.len); __r; }})", rcty);
                        let err_ctor = format!("({{ {} __r = {{0}}; __r.tag = 1; __r.u.c_Err.f_error = {}; __r; }})", rcty, err);
                        return format!("({{ int __ok = 0; crips_bytes __b = crips_read_file({}, &__ok); __ok ? {} : {}; }})", path, ok_ctor, err_ctor);
                    }
                    "write-file" => {
                        let path = self.build_val(&args[0]);
                        let content = self.build_val(&args[1]);
                        let err = problem(self, c_str_lit("cannot write file"));
                        let ok_ctor = format!("({{ {} __r = {{0}}; __r.tag = 0; __r.u.c_Ok.f_value = 0; __r; }})", rcty);
                        let err_ctor = format!("({{ {} __r = {{0}}; __r.tag = 1; __r.u.c_Err.f_error = {}; __r; }})", rcty, err);
                        return format!("({{ int __ok = crips_write_file({}, {}); __ok ? {} : {}; }})", path, content, ok_ctor, err_ctor);
                    }
                    "parse-int" => {
                        let s = self.build_val(&args[0]);
                        let err = problem(self, c_str_lit("invalid integer"));
                        let ok_ctor = format!("({{ {} __r = {{0}}; __r.tag = 0; __r.u.c_Ok.f_value = __v; __r; }})", rcty);
                        let err_ctor = format!("({{ {} __r = {{0}}; __r.tag = 1; __r.u.c_Err.f_error = {}; __r; }})", rcty, err);
                        return format!("({{ int64_t __v = 0; int __ok = crips_parse_i64({}, &__v); __ok ? {} : {}; }})", s, ok_ctor, err_ctor);
                    }
                    _ => {
                        let s = self.build_val(&args[0]);
                        let err = problem(self, c_str_lit("invalid float"));
                        let ok_ctor = format!("({{ {} __r = {{0}}; __r.tag = 0; __r.u.c_Ok.f_value = __v; __r; }})", rcty);
                        let err_ctor = format!("({{ {} __r = {{0}}; __r.tag = 1; __r.u.c_Err.f_error = {}; __r; }})", rcty, err);
                        return format!("({{ double __v = 0; int __ok = crips_parse_f64({}, &__v); __ok ? {} : {}; }})", s, ok_ctor, err_ctor);
                    }
                }
            }
            "ptr-null" => "((uintptr_t)0)".into(),
            "ptr-from-int" => {
                let a = self.build_expr(&args[0]);
                format!("((uintptr_t)(int64_t)({}))", a)
            }
            "ptr-to-int" => {
                let a = self.build_expr(&args[0]);
                format!("((int64_t)(uintptr_t)({}))", a)
            }
            "ptr-cast" => {
                let a = self.build_expr(&args[0]);
                format!("((uintptr_t)({}))", a)
            }
            "ptr-add" | "ptr-offset" => {
                let a = self.build_expr(&args[0]);
                let b = self.build_expr(&args[1]);
                format!("((uintptr_t)((uintptr_t)({}) + (intptr_t)(int64_t)({})))", a, b)
            }
            "ptr-sub" => {
                let a = self.build_expr(&args[0]);
                let b = self.build_expr(&args[1]);
                format!("((uintptr_t)((uintptr_t)({}) - (intptr_t)(int64_t)({})))", a, b)
            }
            "ptr-diff" => {
                let a = self.build_expr(&args[0]);
                let b = self.build_expr(&args[1]);
                format!("((int64_t)((intptr_t)(uintptr_t)({}) - (intptr_t)(uintptr_t)({})))", a, b)
            }
            "ptr-eq?" => {
                let a = self.build_expr(&args[0]);
                let b = self.build_expr(&args[1]);
                format!("((uintptr_t)({}) == (uintptr_t)({}))", a, b)
            }
            "ptr-read" => {
                let p = self.build_expr(&args[0]);
                let rt = self.real(&self.prog.expr_type(call.id));
                let ct = self.ctype(&rt);
                format!("(*(({}*)(uintptr_t)({})))", ct, p)
            }
            "ptr-write!" => {
                let pt = arg_ty(self, 0);
                let t = raw_ptr_inner(&pt).unwrap_or(Ty::Unit);
                let ct = self.ctype(&t);
                let p = self.build_expr(&args[0]);
                let v = self.build_val(&args[1]);
                format!("({{ *(({}*)(uintptr_t)({})) = ({})({}); (int64_t)0; }})", ct, p, ct, v)
            }
            "ptr-copy!" => {
                let d = self.build_expr(&args[0]);
                let s = self.build_expr(&args[1]);
                let n = self.build_expr(&args[2]);
                format!(
                    "(memmove((void*)(uintptr_t)({}), (const void*)(uintptr_t)({}), (size_t)(int64_t)({})), (int64_t)0)",
                    d, s, n
                )
            }
            "ptr-addr" => {
                if let Some(lv) = self.build_lvalue(&args[0]) {
                    format!("((uintptr_t)(&({})))", lv)
                } else {
                    let c = self.build_expr(&args[0]);
                    format!("((uintptr_t)({}))", c)
                }
            }
            "alloc" => {
                let n = self.build_expr(&args[0]);
                format!("((uintptr_t)malloc((size_t)(int64_t)({})))", n)
            }
            "dealloc" => {
                let p = self.build_expr(&args[0]);
                format!("(free((void*)(uintptr_t)({})), (int64_t)0)", p)
            }
            "realloc" => {
                let p = self.build_expr(&args[0]);
                let n = self.build_expr(&args[1]);
                format!("((uintptr_t)realloc((void*)(uintptr_t)({}), (size_t)(int64_t)({})))", p, n)
            }
            "unchecked-add" | "unchecked-sub" | "unchecked-mul" | "unchecked-div" | "unchecked-rem" => {
                let t = self.real(&self.prog.expr_type(call.id));
                let ct = self.ctype(&t);
                let a = self.build_val(&args[0]);
                let b = self.build_val(&args[1]);
                let op = match name {
                    "unchecked-add" => "+",
                    "unchecked-sub" => "-",
                    "unchecked-mul" => "*",
                    "unchecked-div" => "/",
                    _ => "%",
                };
                if matches!(t, Ty::Float(_)) && op == "%" {
                    "0.0".into()
                } else {
                    format!("(({})(({}) {} ({})))", ct, a, op, b)
                }
            }
            "unchecked-neg" => {
                let t = self.real(&self.prog.expr_type(call.id));
                let ct = self.ctype(&t);
                let a = self.build_val(&args[0]);
                format!("(({})(-({})))", ct, a)
            }
            "unchecked-at" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let idx = self.build_expr(&args[1]);
                match &inner {
                    Ty::Named(c, a2) if c == "Prelude.List" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let lname = self.ensure_list_type(&elem);
                        self.ensure_list_ops(&elem);
                        let raw = format!("({{ {} __ul = {}; __ul.data[(size_t)(int64_t)({})]; }})", lname, val, idx);
                        self.maybe_clone_value(&elem, raw)
                    }
                    Ty::Named(c, a2) if c == "Prelude.Array" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let len = match a2.get(1) {
                            Some(Ty::ArrayLen(n)) => *n,
                            _ => 0,
                        };
                        let base = self.ensure_builtin_array_type(&elem, len);
                        let bp = format!("{}*", base);
                        let raw = format!(
                            "({{ {} __p = ({})({}); __p->data[(size_t)(int64_t)({})]; }})",
                            bp, bp, val, idx
                        );
                        self.maybe_clone_value(&elem, raw)
                    }
                    Ty::Bytes => {
                        format!("({{ crips_bytes __ub = {}; (int64_t)__ub.p[(size_t)(int64_t)({})]; }})", val, idx)
                    }
                    Ty::Text => format!("crips_text_at({}, {})", val, idx),
                    _ => "0".into(),
                }
            }
            "unchecked-set-at!" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let idx = self.build_expr(&args[1]);
                match &inner {
                    Ty::Named(c, a2) if c == "Prelude.List" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let lname = self.ensure_list_type(&elem);
                        self.ensure_list_ops(&elem);
                        let ptr = match self.build_lvalue(&args[0]) {
                            Some(lv) => format!("(&({}))", lv),
                            None => {
                                if matches!(t, Ty::Edit(_)) {
                                    self.build_expr(&args[0])
                                } else {
                                    self.error("unchecked-set-at! requires an addressable list in native codegen");
                                    "0".into()
                                }
                            }
                        };
                        let v = self.build_val(&args[2]);
                        format!("({{ {}* __ul = {}; __ul->data[(size_t)(int64_t)({})] = {}; (int64_t)0; }})", lname, ptr, idx, v)
                    }
                    Ty::Named(c, a2) if c == "Prelude.Array" => {
                        let elem = a2.first().cloned().unwrap_or(Ty::Error);
                        let len = match a2.get(1) {
                            Some(Ty::ArrayLen(n)) => *n,
                            _ => 0,
                        };
                        let base = self.ensure_builtin_array_type(&elem, len);
                        let bp = format!("{}*", base);
                        let drop = self.ensure_drop_helper(&self.real(&elem));
                        let drop_old = if drop.is_empty() { String::new() } else { format!("{}(&__p->data[__i]); ", drop) };
                        let raw0 = self.build_expr(&args[0]);
                        let mv = self.load(&raw0, &t);
                        let raw_v = self.build_val(&args[2]);
                        let v = self.stored_value(&args[2], &elem, raw_v);
                        format!(
                            "({{ {} __p = ({})({}); size_t __i = (size_t)(int64_t)({}); {}__p->data[__i] = {}; (int64_t)0; }})",
                            bp, bp, mv, idx, drop_old, v
                        )
                    }
                    Ty::Bytes => {
                        let b0 = self.build_expr(&args[0]);
                        let b = if self.is_ptr_like(&t) { format!("(*({}))", b0) } else { b0 };
                        let v = self.build_val(&args[2]);
                        format!("({{ crips_bytes __ub = {}; __ub.p[(size_t)(int64_t)({})] = (uint8_t)({}); (int64_t)0; }})", b, idx, v)
                    }
                    _ => "0".into(),
                }
            }
            "unchecked-i8" | "unchecked-i16" | "unchecked-i32" | "unchecked-i64" | "unchecked-u8"
            | "unchecked-u16" | "unchecked-u32" | "unchecked-u64" | "unchecked-isize" | "unchecked-usize"
            | "unchecked-f32" | "unchecked-f64" | "unchecked-char" | "unchecked-bool" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let ct = self.ctype(&rt);
                let a = self.build_expr(&args[0]);
                format!("(({})({}))", ct, a)
            }
            "asm" => self.build_asm(call),
            "popcount" | "clz" | "ctz" | "byte-swap" => {
                let a = self.build_expr(&args[0]);
                let expr = match name {
                    "popcount" => format!("__builtin_popcountll((unsigned long long)(uint64_t)({}))", a),
                    "clz" => format!("((uint64_t)({}) == 0 ? 64 : __builtin_clzll((unsigned long long)(uint64_t)({})))", a, a),
                    "ctz" => format!("((uint64_t)({}) == 0 ? 64 : __builtin_ctzll((unsigned long long)(uint64_t)({})))", a, a),
                    _ => format!("__builtin_bswap64((unsigned long long)(uint64_t)({}))", a),
                };
                format!("((int64_t)({}))", expr)
            }
            "fence" => "(__sync_synchronize(), (int64_t)0)".into(),
            "rc-new" | "arc-new" | "Rc" | "Arc" | "cell-new" | "Cell" | "refcell-new" | "RefCell" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let (kind, short) = if name.contains("rc-") || name == "Rc" || name == "Arc" {
                    if name == "arc-new" || name == "Arc" { ("Shared", "Arc") } else { ("Shared", "Rc") }
                } else if name.contains("refcell") || name == "RefCell" {
                    ("RefCell", "RefCell")
                } else {
                    ("Cell", "Cell")
                };
                let _ = short;
                let elem = container_inner(&rt, short).unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type(kind, &elem);
                let ct = self.ctype(&rt);
                let v = self.build_val(&args[0]);
                let h = self.ensure_helper("clone", &elem);
                let cloned = format!("{}({})", h, v);
                let cloned = self.walk_wrap(&elem, &cloned, false, false);
                let init = if kind == "Shared" {
                    "atomic_init(&__p->strong, 1); atomic_init(&__p->weak, 0); "
                } else if kind == "RefCell" {
                    "atomic_init(&__p->refs, 1); __p->borrowing = 0; __p->writing = 0; "
                } else if kind == "Cell" {
                    "atomic_init(&__p->refs, 1); "
                } else {
                    ""
                };
                let _ = ct;
                let bp = format!("{}*", base);
                format!(
                    "({{ {} __p = ({} )crips_xmalloc(sizeof(*__p)); {}__p->value = {}; __p; }})",
                    bp, bp, init, cloned
                )
            }
            "rc-clone" | "arc-clone" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let short = if name == "rc-clone" { "Rc" } else { "Arc" };
                let elem = container_inner(&rt, short).unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Shared", &elem);
                let bp = format!("{}*", base);
                let ct = self.ctype(&rt);
                let t = arg_ty(self, 0);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                format!(
                    "({{ {} __r = ({})({}); if (__r) atomic_fetch_add(&__r->strong, 1); ({} )__r; }})",
                    ct, bp, val, ct
                )
            }
            "rc-get" | "arc-get" => {
                let short = if name == "rc-get" { "Rc" } else { "Arc" };
                let t = arg_ty(self, 0);
                let inner = container_inner(&t, short).unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Shared", &inner);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let h = self.ensure_helper("clone", &inner);
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null shared pointer\"); {}(__p->value); }})",
                    bp, bp, val, h
                )
            }
            "rc-downgrade" | "arc-downgrade" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let elem = container_inner(&rt, "Weak").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Shared", &elem);
                let bp = format!("{}*", base);
                let ct = self.ctype(&rt);
                let t = arg_ty(self, 0);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                format!(
                    "({{ {} __p = ({})({}); if (__p) atomic_fetch_add(&__p->weak, 1); ({} )__p; }})",
                    bp, bp, val, ct
                )
            }
            "rc-upgrade" | "arc-upgrade" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let short = if name == "rc-upgrade" { "Rc" } else { "Arc" };
                let t = arg_ty(self, 0);
                let weak_inner = container_inner(&t, "Weak").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Shared", &weak_inner);
                let out_inner = Ty::Named(format!("Prelude.{}", short), vec![weak_inner.clone()]);
                let inner_ct = self.ctype(&out_inner);
                let maybe_ct = self.ctype(&rt);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let (some_tag, none_tag) = self.maybe_tags();
                format!(
                    "({{ {} __r = {{0}}; {}* __p = ({}*)({}); int __ok = 0; if (__p) {{ int64_t __cur = atomic_load(&__p->strong); while (__cur > 0) {{ if (atomic_compare_exchange_weak(&__p->strong, &__cur, __cur + 1)) {{ __ok = 1; break; }} }} }} if (__ok) {{ __r.tag = {}; __r.u.c_Some.f_value = ({} )__p; }} else {{ __r.tag = {}; }} __r; }})",
                    maybe_ct, base, base, val, some_tag, inner_ct, none_tag
                )
            }
            "rc-strong-count" | "arc-strong-count" | "rc-weak-count" | "arc-weak-count"
            | "weak-strong-count" | "weak-weak-count" => {
                let t = arg_ty(self, 0);
                let (short, field) = if name.ends_with("strong-count") {
                    let short = if name.starts_with("arc-") { "Arc" } else if name.starts_with("rc-") { "Rc" } else { "Weak" };
                    (short, "strong")
                } else {
                    let short = if name.starts_with("arc-") { "Arc" } else if name.starts_with("rc-") { "Rc" } else { "Weak" };
                    (short, "weak")
                };
                let inner = container_inner(&t, short).unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Shared", &inner);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                format!(
                    "({{ {} __p = ({})({}); __p ? (int64_t)atomic_load(&__p->{}) : (int64_t)0; }})",
                    bp, bp, val, field
                )
            }
            "cell-get" | "refcell-get" => {
                let short = if name == "cell-get" { "Cell" } else { "RefCell" };
                let t = arg_ty(self, 0);
                let inner = container_inner(&t, short).unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type(short, &inner);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let h = self.ensure_helper("clone", &inner);
                let check = if short == "RefCell" {
                    "if (__p->writing) crips_panic(\"RefCell value is mutably borrowed\"); "
                } else {
                    ""
                };
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null {}\"); {}{}(__p->value); }})",
                    bp, bp, val, short, check, h
                )
            }
            "cell-set!" | "refcell-set!" => {
                let short = if name == "cell-set!" { "Cell" } else { "RefCell" };
                let t = arg_ty(self, 0);
                let inner = container_inner(&t, short).unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type(short, &inner);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let nv = self.build_val(&args[1]);
                let h = self.ensure_helper("clone", &inner);
                let nv = self.walk_wrap(&inner, &format!("{}({})", h, nv), false, false);
                let drop_h = self.ensure_drop_helper(&inner);
                let drop_old = if drop_h.is_empty() { String::new() } else { format!("{}(&__p->value); ", drop_h) };
                let check = if short == "RefCell" {
                    "if (__p->writing || __p->borrowing) crips_panic(\"RefCell is borrowed\"); "
                } else {
                    ""
                };
                let ect = self.ctype(&inner);
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null {}\"); {} {} __nv = {}; {}__p->value = __nv; (int64_t)0; }})",
                    bp, bp, val, short, check, ect, nv, drop_old
                )
            }
            "refcell-borrow-read!" | "refcell-borrow-write!" | "refcell-release-read!" | "refcell-release-write!" => {
                let t = arg_ty(self, 0);
                let inner = container_inner(&t, "RefCell").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("RefCell", &inner);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let body = match name {
                    "refcell-borrow-read!" => "if (__p->writing) crips_panic(\"RefCell already mutably borrowed\"); __p->borrowing++; true;",
                    "refcell-borrow-write!" => "if (__p->writing || __p->borrowing) crips_panic(\"RefCell already borrowed\"); __p->writing = 1; true;",
                    "refcell-release-read!" => "__p->borrowing > 0 ? (__p->borrowing--, true) : false;",
                    _ => "__p->writing ? (__p->writing = 0, true) : false;",
                };
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null RefCell\"); {} }})",
                    bp, bp, val, body
                )
            }
            "arena-new" | "Arena" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let elem = container_inner(&rt, "Arena").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Arena", &elem);
                let bp = format!("{}*", base);
                format!(
                    "({{ {} __p = ({} )crips_xmalloc(sizeof(*__p)); __p->data = NULL; __p->len = 0; __p->cap = 0; __p; }})",
                    bp, bp
                )
            }
            "arena-push!" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Arena").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Arena", &elem);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let nv = self.build_val(&args[1]);
                let h = self.ensure_helper("clone", &elem);
                let nv = self.walk_wrap(&elem, &format!("{}({})", h, nv), false, false);
                let ect = self.ctype(&elem);
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Arena\"); {} __nv = {}; if (__p->len == __p->cap) {{ size_t __nc = __p->cap ? __p->cap * 2 : 8; __p->data = ({}*)crips_xrealloc(__p->data, __nc * sizeof({})); __p->cap = __nc; }} int64_t __idx = (int64_t)__p->len; __p->data[__p->len++] = __nv; __idx; }})",
                    bp, bp, val, ect, nv, ect, ect
                )
            }
            "arena-get" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Arena").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Arena", &elem);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let idx = self.build_expr(&args[1]);
                let h = self.ensure_helper("clone", &elem);
                format!(
                    "({{ {} __p = ({})({}); int64_t __i = (int64_t)({}); if (!__p || __i < 0 || (size_t)__i >= __p->len) crips_panic(\"arena index out of bounds\"); {}(__p->data[__i]); }})",
                    bp, bp, val, idx, h
                )
            }
            "arena-set!" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Arena").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Arena", &elem);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let idx = self.build_expr(&args[1]);
                let nv = self.build_val(&args[2]);
                let h = self.ensure_helper("clone", &elem);
                let nv = self.walk_wrap(&elem, &format!("{}({})", h, nv), false, false);
                let drop_h = self.ensure_drop_helper(&elem);
                let drop_old = if drop_h.is_empty() { String::new() } else { format!("{}(&__p->data[__i]); ", drop_h) };
                let ect = self.ctype(&elem);
                format!(
                    "({{ {} __p = ({})({}); int64_t __i = (int64_t)({}); bool __ok = false; if (__p && __i >= 0 && (size_t)__i < __p->len) {{ {} __nv = {}; {}__p->data[__i] = __nv; __ok = true; }} __ok; }})",
                    bp, bp, val, idx, ect, nv, drop_old
                )
            }
            "arena-len" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Arena").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Arena", &elem);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                format!("({{ {} __p = ({})({}); __p ? (int64_t)__p->len : (int64_t)0; }})", bp, bp, val)
            }
            "arena-clear!" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Arena").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Arena", &elem);
                let bp = format!("{}*", base);
                let a = self.build_expr(&args[0]);
                let val = self.load(&a, &t);
                let drop_h = self.ensure_drop_helper(&elem);
                let loop_drop = if drop_h.is_empty() {
                    String::new()
                } else {
                    format!("for (size_t __ci = 0; __ci < __p->len; __ci++) {}(&__p->data[__ci]); ", drop_h)
                };
                format!(
                    "({{ {} __p = ({})({}); if (__p) {{ {}__p->len = 0; }} (int64_t)0; }})",
                    bp, bp, val, loop_drop
                )
            }
            "__token-new" => "({ crips_cancel_token* __tok = crips_token_new(NULL); __tok; })".into(),
            "current-token" => "(crips_task_current_token())".into(),
            "__token-cancel!" => {
                let a = self.build_val(&args[0]);
                format!("(crips_token_request((crips_cancel_token*)({})))", a)
            }
            "__token-cancelled?" => {
                let a = self.build_val(&args[0]);
                format!("(crips_token_is_cancelled((crips_cancel_token*)({})))", a)
            }
            "task-token" => {
                let a = self.build_val(&args[0]);
                format!("(((crips_task_core*)({}))->token)", a)
            }
            "task-cancel!" | "task-cancel" => {
                let a = self.build_val(&args[0]);
                format!("(crips_token_request(((crips_task_core*)({}))->token))", a)
            }
            "await-checked" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let rct = self.ctype(&rt);
                let argty = self.real(&self.prog.expr_type(args[0].id));
                let inner = match &argty {
                    Ty::Task(t) => (**t).clone(),
                    _ => Ty::Error,
                };
                let tct = self.ctype(&inner);
                let cancel_ty = Ty::Named("Prelude.Cancelled".into(), vec![]);
                let cct = self.ctype(&cancel_ty);
                let a = self.build_val(&args[0]);
                let drop_h = self.ensure_drop_helper(&inner);
                let drop_cancel = if drop_h.is_empty() {
                    String::new()
                } else {
                    format!(
                        "{{ {tct} __discard = *(({tct}*)__t->result); {h}(&__discard); }} ",
                        tct = tct,
                        h = drop_h
                    )
                };
                format!(
                    "({{ crips_task_core* __t = (crips_task_core*)({a}); crips_task_join(__t); if (!__t || !__t->result) crips_panic(\"await on a task with no result\"); {rct} __r = {{0}}; if (crips_token_is_cancelled(__t->token)) {{ __r.tag = 1; __r.u.c_Err.f_error = ({cct}){{0}}; {drop_cancel}crips_xfree(__t->result); __t->result = NULL; }} else {{ __r.tag = 0; __r.u.c_Ok.f_value = *(({tct}*)__t->result); crips_xfree(__t->result); __t->result = NULL; }} __r; }})",
                    a = a, rct = rct, cct = cct, tct = tct, drop_cancel = drop_cancel
                )
            }
            "Mutex" | "mutex-new" | "RwLock" | "rwlock-new" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let (elem, is_mutex) = match &rt {
                    Ty::Named(c, a) if c == "Prelude.Mutex" => (a.first().cloned().unwrap_or(Ty::Error), true),
                    Ty::Named(c, a) if c == "Prelude.RwLock" => (a.first().cloned().unwrap_or(Ty::Error), false),
                    _ => (Ty::Error, true),
                };
                let ct = self.ctype(&rt);
                let val = self.build_owned_expected_val(&args[0], &elem);
                if is_mutex {
                    format!(
                        "({{ {ct} __m; __m.mu = crips_mutex_init(); __m.value = {val}; __m; }})",
                        ct = ct, val = val
                    )
                } else {
                    format!(
                        "({{ {ct} __l; __l.rw = crips_rwlock_init(); __l.value = {val}; __l; }})",
                        ct = ct, val = val
                    )
                }
            }
            "mutex-lock" | "mutex-try-lock" | "rwlock-read-lock" | "rwlock-read-try-lock"
            | "rwlock-write-lock" | "rwlock-write-try-lock" => {
                let argt = arg_ty(self, 0);
                let raw = argt.deref().clone();
                let (inner, is_arc) = if let Ty::Named(c, a) = &raw {
                    if c == "Prelude.Arc" {
                        (a.first().cloned().unwrap_or(Ty::Error), true)
                    } else {
                        (raw.clone(), false)
                    }
                } else {
                    (raw.clone(), false)
                };
                let lct = self.ctype(&inner);
                let ptr_code = if is_arc {
                    let arc_ptr_ct = self.ctype(&raw);
                    let acode = self.build_expr(&args[0]);
                    format!("(&((({})({}))->value))", arc_ptr_ct, acode)
                } else if matches!(argt, Ty::View(_) | Ty::Edit(_)) {
                    format!("({}*)({})", lct, self.build_expr(&args[0]))
                } else if let Some(lv) = self.build_lvalue(&args[0]) {
                    format!("(&({}))", lv)
                } else {
                    let code = self.build_expr(&args[0]);
                    format!("(&({}))", code)
                };
                let is_mutex = name.starts_with("mutex");
                let is_try = name.ends_with("try-lock");
                let is_read = name.starts_with("rwlock-read");
                let lock_fn = if is_mutex {
                    if is_try { "crips_guard_try_mutex" } else { "crips_guard_lock_mutex" }
                } else if is_read {
                    if is_try { "crips_guard_try_rwread" } else { "crips_guard_lock_rwread" }
                } else if is_try {
                    "crips_guard_try_rwwrite"
                } else {
                    "crips_guard_lock_rwwrite"
                };
                let field = if is_mutex { "mu" } else { "rw" };
                if is_try {
                    let rty = self.real(&self.prog.expr_type(call.id));
                    let rct = self.ctype(&rty);
                    let call_args = if is_mutex {
                        "(void*)__lp, __lp->mu, &__g".to_string()
                    } else {
                        "(void*)__lp, __lp->rw, &__g".to_string()
                    };
                    format!(
                        "({{ {lct}* __lp = {ptr}; crips_guard __g; int __ok = {fn}({call_args}); {rct} __r = {{0}}; if (__ok) {{ __r.tag = 0; __r.u.c_Some.f_value = __g; }} else {{ __r.tag = 1; }} __r; }})",
                        lct = lct, ptr = ptr_code, fn = lock_fn, call_args = call_args, rct = rct
                    )
                } else {
                    format!(
                        "({{ {lct}* __lp = {ptr}; {fn}((void*)__lp, __lp->{field}); }})",
                        lct = lct, ptr = ptr_code, fn = lock_fn, field = field
                    )
                }
            }
            "mutex-guard-get" | "rwlock-read-guard-get" | "rwlock-write-guard-get" => {
                let gty = arg_ty(self, 0);
                let inner = gty.deref().clone();
                let elem = container_inner(&inner, "MutexGuard")
                    .or_else(|| container_inner(&inner, "RwLockReadGuard"))
                    .or_else(|| container_inner(&inner, "RwLockWriteGuard"))
                    .unwrap_or(Ty::Error);
                let is_mutex = matches!(&inner, Ty::Named(c, _) if c == "Prelude.MutexGuard");
                let (pre, gptr) = if matches!(gty, Ty::View(_) | Ty::Edit(_)) {
                    (String::new(), format!("(crips_guard*)({})", self.build_expr(&args[0])))
                } else if let Some(lv) = self.build_lvalue(&args[0]) {
                    (String::new(), format!("(&({}))", lv))
                } else {
                    let tmp = self.fresh("tg");
                    let code = self.build_expr(&args[0]);
                    (format!("crips_guard {} = {}; ", tmp, code), format!("(&{})", tmp))
                };
                let lock_ty = if is_mutex {
                    Ty::Named("Prelude.Mutex".into(), vec![elem.clone()])
                } else {
                    Ty::Named("Prelude.RwLock".into(), vec![elem.clone()])
                };
                let lct = self.ctype(&lock_ty);
                let rt = self.real(&self.prog.expr_type(call.id));
                let val = format!("((({}*)(__gp->owner))->value)", lct);
                let expr = if matches!(rt, Ty::View(_) | Ty::Edit(_)) {
                    format!("(&{})", val)
                } else if self.type_is_copy(&elem) {
                    val
                } else {
                    let h = self.ensure_helper("clone", &elem);
                    format!("{}({})", h, val)
                };
                format!(
                    "({{ {pre}crips_guard* __gp = {gptr}; if (!__gp || __gp->released) crips_panic(\"use of released lock guard\"); {expr}; }})",
                    pre = pre, gptr = gptr, expr = expr
                )
            }
            "mutex-guard-set!" | "rwlock-write-guard-set!" => {
                let gty = arg_ty(self, 0);
                let inner = gty.deref().clone();
                let elem = container_inner(&inner, "MutexGuard")
                    .or_else(|| container_inner(&inner, "RwLockWriteGuard"))
                    .unwrap_or(Ty::Error);
                let is_mutex = matches!(&inner, Ty::Named(c, _) if c == "Prelude.MutexGuard");
                let (pre, gptr) = if matches!(gty, Ty::View(_) | Ty::Edit(_)) {
                    (String::new(), format!("(crips_guard*)({})", self.build_expr(&args[0])))
                } else if let Some(lv) = self.build_lvalue(&args[0]) {
                    (String::new(), format!("(&({}))", lv))
                } else {
                    let tmp = self.fresh("tg");
                    let code = self.build_expr(&args[0]);
                    (format!("crips_guard {} = {}; ", tmp, code), format!("(&{})", tmp))
                };
                let lock_ty = if is_mutex {
                    Ty::Named("Prelude.Mutex".into(), vec![elem.clone()])
                } else {
                    Ty::Named("Prelude.RwLock".into(), vec![elem.clone()])
                };
                let lct = self.ctype(&lock_ty);
                let ect = self.ctype(&elem);
                let drop_h = self.ensure_drop_helper(&elem);
                let drop_old = if drop_h.is_empty() { String::new() } else { format!("{}(&__o->value); ", drop_h) };
                let val = self.build_owned_expected_val(&args[1], &elem);
                format!(
                    "({{ {pre}crips_guard* __gp = {gptr}; if (!__gp || __gp->released) crips_panic(\"use of released lock guard\"); {lct}* __o = ({lct}*)(__gp->owner); {ect} __nv = {val}; {drop}__o->value = __nv; (int64_t)0; }})",
                    pre = pre, gptr = gptr, lct = lct, ect = ect, val = val, drop = drop_old
                )
            }
            "guard-release!" => {
                let (pre, gptr) = if let Some(lv) = self.build_lvalue(&args[0]) {
                    (String::new(), format!("(&({}))", lv))
                } else {
                    (String::new(), format!("(crips_guard*)({})", self.build_expr(&args[0])))
                };
                format!("({{ {pre}crips_guard* __gp = {gptr}; crips_guard_release(__gp); (int64_t)0; }})", pre = pre, gptr = gptr)
            }
            "mutex-with" | "rwlock-read-with" | "rwlock-write-with" => {
                let is_mutex = name == "mutex-with";
                let is_read = name == "rwlock-read-with";
                let argt = arg_ty(self, 0);
                let raw = argt.deref().clone();
                let (lock_raw, is_arc) = if let Ty::Named(c, a) = &raw {
                    if c == "Prelude.Arc" {
                        (a.first().cloned().unwrap_or(Ty::Error), true)
                    } else {
                        (raw.clone(), false)
                    }
                } else {
                    (raw.clone(), false)
                };
                let lock_inner = lock_raw.clone();
                let elem = container_inner(&lock_inner, if is_mutex { "Mutex" } else { "RwLock" }).unwrap_or(Ty::Error);
                let lct = self.ctype(&lock_inner);
                let ptr_code = if is_arc {
                    let arc_ptr_ct = self.ctype(&raw);
                    let acode = self.build_expr(&args[0]);
                    format!("(&((({})({}))->value))", arc_ptr_ct, acode)
                } else if matches!(argt, Ty::View(_) | Ty::Edit(_)) {
                    format!("({}*)({})", lct, self.build_expr(&args[0]))
                } else if let Some(lv) = self.build_lvalue(&args[0]) {
                    format!("(&({}))", lv)
                } else {
                    let code = self.build_expr(&args[0]);
                    format!("(&({}))", code)
                };
                let cty = self.real(&self.prog.expr_type(args[1].id));
                let cty_inner = match &cty {
                    Ty::View(t) | Ty::Edit(t) => (**t).clone(),
                    x => x.clone(),
                };
                let cct = self.ctype(&cty_inner);
                let mode = match &cty_inner {
                    Ty::Cane(ps, _) => ps.first().map(|(m, _)| *m).unwrap_or(Mode::View),
                    _ => Mode::View,
                };
                let arg_expr = match mode {
                    Mode::Edit => "(&__lp->value)".to_string(),
                    Mode::View => {
                        if self.type_is_copy(&elem) {
                            "__lp->value".to_string()
                        } else {
                            "(&__lp->value)".to_string()
                        }
                    }
                    Mode::Take => "__lp->value".to_string(),
                };
                let ret = self.real(&self.prog.expr_type(call.id));
                let rct = self.ctype(&ret);
                let fcode = self.build_expr(&args[1]);
                let lock_stmt = if is_mutex {
                    "crips_mutex_lock_blocking(__lp->mu); "
                } else if is_read {
                    "crips_rwlock_read_lock_blocking(__lp->rw); "
                } else {
                    "crips_rwlock_write_lock_blocking(__lp->rw); "
                };
                let unlock_stmt = if is_mutex {
                    "pthread_mutex_unlock(__lp->mu); "
                } else {
                    "pthread_rwlock_unlock(__lp->rw); "
                };
                format!(
                    "({{ {lct}* __lp = {ptr}; {lock}{cct} __f = {fcode}; {rct} __res = __f.fn(__f.env, {arg}); {unlock}__res; }})",
                    lct = lct, ptr = ptr_code, lock = lock_stmt, cct = cct, fcode = fcode, rct = rct, arg = arg_expr, unlock = unlock_stmt
                )
            }
            "F32x4" | "F64x2" | "I32x4" | "I64x2" | "U8x16" | "Vec4f" | "Vec2d" | "Vec4i"
            | "F32x8" | "F64x4" | "I32x8" | "I64x4" | "U8x32" => {
                let canon = match name {
                    "F32x4" | "Vec4f" => "F32x4",
                    "F64x2" | "Vec2d" => "F64x2",
                    "I32x4" | "Vec4i" => "I32x4",
                    "I64x2" => "I64x2",
                    "U8x16" => "U8x16",
                    "F32x8" => "F32x8",
                    "F64x4" => "F64x4",
                    "I32x8" => "I32x8",
                    "I64x4" => "I64x4",
                    _ => "U8x32",
                };
                let vty = Ty::Named(format!("Prelude.{}", canon), vec![]);
                let (_, lanes, scalar) = simd_info(&vty).unwrap();
                let vct = self.ctype(&vty);
                let sct = self.ctype(&scalar);
                let mut parts = Vec::new();
                for i in 0..lanes {
                    let e = args.get(i).map(|a| self.build_val(a)).unwrap_or_else(|| "0".into());
                    parts.push(format!("({})({})", sct, e));
                }
                format!("(({}){{ {} }})", vct, parts.join(", "))
            }
            "splat-f32x4" | "splat-f64x2" | "splat-i32x4" | "splat-i64x2" | "splat-u8x16"
            | "splat-f32x8" | "splat-f64x4" | "splat-i32x8" | "splat-i64x4" | "splat-u8x32" => {
                let canon = match name {
                    "splat-f32x4" => "F32x4",
                    "splat-f64x2" => "F64x2",
                    "splat-i32x4" => "I32x4",
                    "splat-i64x2" => "I64x2",
                    "splat-u8x16" => "U8x16",
                    "splat-f32x8" => "F32x8",
                    "splat-f64x4" => "F64x4",
                    "splat-i32x8" => "I32x8",
                    "splat-i64x4" => "I64x4",
                    _ => "U8x32",
                };
                let vty = Ty::Named(format!("Prelude.{}", canon), vec![]);
                let (_, lanes, scalar) = simd_info(&vty).unwrap();
                let vct = self.ctype(&vty);
                let sct = self.ctype(&scalar);
                let e = self.build_val(&args[0]);
                let elems = vec!["__s"; lanes].join(", ");
                format!("({{ {} __s = ({})({}); (({}){{ {} }}); }})", sct, sct, e, vct, elems)
            }
            "simd-add" | "simd-sub" | "simd-mul" | "simd-div" | "simd-neg" | "simd-sqrt"
            | "simd-abs" | "simd-min" | "simd-max" | "simd-fma" | "simd-lane" | "simd-set-lane"
            | "simd-reduce-add" | "simd-dot" => {
                let t = arg_ty(self, 0);
                let (short, lanes, scalar) = match simd_info(&t) {
                    Some(x) => x,
                    None => {
                        self.error("SIMD operation on non-vector value");
                        ("F32x4", 4, Ty::Float(FloatWidth::F32))
                    }
                };
                let vty = Ty::Named(format!("Prelude.{}", short), vec![]);
                let vct = self.ctype(&vty);
                let sct = self.ctype(&scalar);
                let is_float = short.starts_with('F');
                let a = self.build_expr(&args[0]);
                match name {
                    "simd-neg" => format!("({{ {} __a = {}; -__a; }})", vct, a),
                    "simd-sqrt" | "simd-abs" | "simd-min" | "simd-max" | "simd-fma" => {
                        let b = if name != "simd-sqrt" && name != "simd-abs" { Some(self.build_expr(&args[1])) } else { None };
                        let c = if name == "simd-fma" { Some(self.build_expr(&args[2])) } else { None };
                        let mut pre = format!("{} __a = {}; ", vct, a);
                        if let Some(b) = &b { pre.push_str(&format!("{} __b = {}; ", vct, b)); }
                        if let Some(c) = &c { pre.push_str(&format!("{} __c = {}; ", vct, c)); }
                        let op = match name {
                            "simd-sqrt" => if short.starts_with("F32") { format!("sqrtf((float)__a[__i])") } else { format!("sqrt((double)__a[__i])") },
                            "simd-abs" => if is_float { format!("({})fabs((double)__a[__i])", sct) } else { "(__a[__i] < 0 ? -__a[__i] : __a[__i])".to_string() },
                            "simd-min" => format!("(__a[__i] < __b[__i] ? __a[__i] : __b[__i])"),
                            "simd-max" => format!("(__a[__i] > __b[__i] ? __a[__i] : __b[__i])"),
                            _ => format!("(__a[__i] * __b[__i] + __c[__i])"),
                        };
                        format!("({{ {} {} __r = __a; for (int __i = 0; __i < {}; __i++) __r[__i] = ({})({}); __r; }})", pre, vct, lanes, sct, op)
                    }
                    "simd-add" | "simd-sub" | "simd-mul" | "simd-div" => {
                        let b = self.build_expr(&args[1]);
                        let op = match name { "simd-add" => "+", "simd-sub" => "-", "simd-mul" => "*", _ => "/" };
                        format!("({{ {} __a = {}; {} __b = {}; __a {} __b; }})", vct, a, vct, b, op)
                    }
                    "simd-lane" => {
                        let idx = self.build_expr(&args[1]);
                        format!("({{ {} __a = {}; int64_t __i = (int64_t)({}); if (__i < 0 || __i >= {}) crips_panic(\"simd lane out of bounds\"); ({})(__a[__i]); }})", vct, a, idx, lanes, sct)
                    }
                    "simd-set-lane" => {
                        let idx = self.build_expr(&args[1]);
                        let val = self.build_val(&args[2]);
                        format!("({{ {} __a = {}; int64_t __i = (int64_t)({}); if (__i < 0 || __i >= {}) crips_panic(\"simd lane out of bounds\"); __a[__i] = ({})({}); __a; }})", vct, a, idx, lanes, sct, val)
                    }
                    "simd-reduce-add" | "simd-dot" => {
                        let dot = if name == "simd-dot" { Some(self.build_expr(&args[1])) } else { None };
                        let mut pre = format!("{} __a = {}; ", vct, a);
                        if let Some(b) = &dot { pre.push_str(&format!("{} __b = {}; ", vct, b)); }
                        let acc = if is_float { format!("{} __s = 0; for (int __i = 0; __i < {}; __i++) __s += ({})({}{}); __s;", sct, lanes, sct, if dot.is_some() { "__a[__i] * __b[__i]" } else { "__a[__i]" }, "") } else { format!("{} __s = 0; for (int __i = 0; __i < {}; __i++) __s += ({})({}); __s;", sct, lanes, sct, if dot.is_some() { "__a[__i] * __b[__i]" } else { "__a[__i]" }) };
                        format!("({{ {}{} }})", pre, acc)
                    }
                    _ => "0".into(),
                }
            }
            "map-new" | "Map" | "HashMap" | "OrderedMap" | "hash-map-new" | "ordered-map-new" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let cs = container_args(&rt, "Map").unwrap_or_default();
                let k = cs.first().cloned().unwrap_or(Ty::Error);
                let v = cs.get(1).cloned().unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type2("Map", &k, &v);
                let bp = format!("{}*", base);
                format!("({{ {} __p = ({}*)crips_xcalloc(1, sizeof(*__p)); __p; }})", bp, base)
            }
            "set-new" | "Set" | "HashSet" | "OrderedSet" | "hash-set-new" | "ordered-set-new" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let elem = container_inner(&rt, "Set").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Set", &elem);
                let bp = format!("{}*", base);
                format!("({{ {} __p = ({}*)crips_xcalloc(1, sizeof(*__p)); __p; }})", bp, base)
            }
            "deque-new" | "Deque" => {
                let rt = self.real(&self.prog.expr_type(call.id));
                let elem = container_inner(&rt, "Deque").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Deque", &elem);
                let bp = format!("{}*", base);
                format!("({{ {} __p = ({} )crips_xmalloc(sizeof(*__p)); __p->data = NULL; __p->len = 0; __p->cap = 0; __p->head = 0; __p; }})", bp, bp)
            }
            "map-put!" => {
                let t = arg_ty(self, 0);
                let cs = container_args(&t, "Map").unwrap_or_default();
                let k = cs.first().cloned().unwrap_or(Ty::Error);
                let v = cs.get(1).cloned().unwrap_or(Ty::Error);
                let base = self.ensure_map_ops(&k, &v);
                let bp = format!("{}*", base);
                let kt = self.ctype(&k);
                let vt = self.ctype(&v);
                let hk = self.ensure_helper("clone", &k);
                let hv = self.ensure_helper("clone", &v);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                let key = self.build_val(&args[1]);
                let val = self.build_val(&args[2]);
                let nk = self.walk_wrap(&k, &format!("{}({})", hk, key), false, false);
                let nv = self.walk_wrap(&v, &format!("{}({})", hv, val), false, false);
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Map\"); {} __nk = {}; {} __nv = {}; {}_put_owned(__p, __nk, __nv); }})",
                    bp, bp, mv, kt, nk, vt, nv, base
                )
            }
            "map-get" | "map-get-or" => {
                let t = arg_ty(self, 0);
                let cs = container_args(&t, "Map").unwrap_or_default();
                let k = cs.first().cloned().unwrap_or(Ty::Error);
                let v = cs.get(1).cloned().unwrap_or(Ty::Error);
                let base = self.ensure_map_ops(&k, &v);
                let bp = format!("{}*", base);
                let node = format!("{}_node", base);
                let kt = self.ctype(&k);
                let vt = self.ctype(&v);
                let hv = self.ensure_helper("clone", &v);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                let key = self.build_val(&args[1]);
                let (some_tag, none_tag) = self.maybe_tags();
                if name == "map-get" {
                    let rt = self.real(&self.prog.expr_type(call.id));
                    let mct = self.ctype(&rt);
                    format!(
                        "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Map\"); {} __k = {}; {}* __n = {}_lookup(__p, __k); {} __r = {{0}}; if (__n) {{ __r.tag = {}; __r.u.c_Some.f_value = {}(__n->val); }} else {{ __r.tag = {}; }} __r; }})",
                        bp, bp, mv, kt, key, node, base, mct, some_tag, hv, none_tag
                    )
                } else {
                    let defv = self.build_val(&args[2]);
                    format!(
                        "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Map\"); {} __k = {}; {} __d = {}; {}* __n = {}_lookup(__p, __k); __n ? {}(__n->val) : {}(__d); }})",
                        bp, bp, mv, kt, key, vt, defv, node, base, hv, hv
                    )
                }
            }
            "map-contains?" => {
                let t = arg_ty(self, 0);
                let cs = container_args(&t, "Map").unwrap_or_default();
                let k = cs.first().cloned().unwrap_or(Ty::Error);
                let v = cs.get(1).cloned().unwrap_or(Ty::Error);
                let base = self.ensure_map_ops(&k, &v);
                let bp = format!("{}*", base);
                let node = format!("{}_node", base);
                let kt = self.ctype(&k);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                let key = self.build_val(&args[1]);
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Map\"); {} __k = {}; {}* __n = {}_lookup(__p, __k); __n != NULL; }})",
                    bp, bp, mv, kt, key, node, base
                )
            }
            "map-remove!" => {
                let t = arg_ty(self, 0);
                let cs = container_args(&t, "Map").unwrap_or_default();
                let k = cs.first().cloned().unwrap_or(Ty::Error);
                let v = cs.get(1).cloned().unwrap_or(Ty::Error);
                let base = self.ensure_map_ops(&k, &v);
                let bp = format!("{}*", base);
                let kt = self.ctype(&k);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                let key = self.build_val(&args[1]);
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Map\"); {} __k = {}; {}_remove(__p, __k); }})",
                    bp, bp, mv, kt, key, base
                )
            }
            "map-len" | "map-clear!" => {
                let t = arg_ty(self, 0);
                let cs = container_args(&t, "Map").unwrap_or_default();
                let k = cs.first().cloned().unwrap_or(Ty::Error);
                let v = cs.get(1).cloned().unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type2("Map", &k, &v);
                let bp = format!("{}*", base);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                if name == "map-len" {
                    format!("({{ {} __p = ({})({}); __p ? (int64_t)__p->len : (int64_t)0; }})", bp, bp, mv)
                } else {
                    let ops = self.ensure_map_ops(&k, &v);
                    format!("({{ {} __p = ({})({}); if (__p) {}_clear(__p); (int64_t)0; }})", bp, bp, mv, ops)
                }
            }
            "map-key-at" | "map-value-at" => {
                let t = arg_ty(self, 0);
                let cs = container_args(&t, "Map").unwrap_or_default();
                let k = cs.first().cloned().unwrap_or(Ty::Error);
                let v = cs.get(1).cloned().unwrap_or(Ty::Error);
                let base = self.ensure_map_ops(&k, &v);
                let bp = format!("{}*", base);
                let node = format!("{}_node", base);
                let elem = if name == "map-key-at" { k } else { v };
                let h = self.ensure_helper("clone", &elem);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                let idx = self.build_expr(&args[1]);
                let field = if name == "map-key-at" { "key" } else { "val" };
                format!(
                    "({{ {} __p = ({})({}); int64_t __i = (int64_t)({}); {}* __n = {}_at(__p, __i); if (!__n) crips_panic(\"map index out of bounds\"); {}(__n->{}); }})",
                    bp, bp, mv, idx, node, base, h, field
                )
            }
            "set-insert!" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Set").unwrap_or(Ty::Error);
                let base = self.ensure_set_ops(&elem);
                let bp = format!("{}*", base);
                let et = self.ctype(&elem);
                let h = self.ensure_helper("clone", &elem);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                let v = self.build_val(&args[1]);
                let nv = self.walk_wrap(&elem, &format!("{}({})", h, v), false, false);
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Set\"); {} __nv = {}; {}_insert_owned(__p, __nv); }})",
                    bp, bp, mv, et, nv, base
                )
            }
            "set-contains?" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Set").unwrap_or(Ty::Error);
                let base = self.ensure_set_ops(&elem);
                let bp = format!("{}*", base);
                let node = format!("{}_node", base);
                let et = self.ctype(&elem);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                let v = self.build_val(&args[1]);
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Set\"); {} __nv = {}; {}* __n = {}_lookup(__p, __nv); __n != NULL; }})",
                    bp, bp, mv, et, v, node, base
                )
            }
            "set-remove!" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Set").unwrap_or(Ty::Error);
                let base = self.ensure_set_ops(&elem);
                let bp = format!("{}*", base);
                let et = self.ctype(&elem);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                let v = self.build_val(&args[1]);
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Set\"); {} __nv = {}; {}_remove(__p, __nv); }})",
                    bp, bp, mv, et, v, base
                )
            }
            "set-len" | "set-clear!" | "set-at" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Set").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Set", &elem);
                let bp = format!("{}*", base);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                match name {
                    "set-len" => format!("({{ {} __p = ({})({}); __p ? (int64_t)__p->len : (int64_t)0; }})", bp, bp, mv),
                    "set-clear!" => {
                        let ops = self.ensure_set_ops(&elem);
                        format!("({{ {} __p = ({})({}); if (__p) {}_clear(__p); (int64_t)0; }})", bp, bp, mv, ops)
                    }
                    _ => {
                        let ops = self.ensure_set_ops(&elem);
                        let node = format!("{}_node", ops);
                        let idx = self.build_expr(&args[1]);
                        let h = self.ensure_helper("clone", &elem);
                        format!(
                            "({{ {} __p = ({})({}); int64_t __i = (int64_t)({}); {}* __n = {}_at(__p, __i); if (!__n) crips_panic(\"set index out of bounds\"); {}(__n->value); }})",
                            bp, bp, mv, idx, node, ops, h
                        )
                    }
                }
            }
            "deque-push-back!" | "deque-push-front!" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Deque").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Deque", &elem);
                let bp = format!("{}*", base);
                let et = self.ctype(&elem);
                let h = self.ensure_helper("clone", &elem);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                let v = self.build_val(&args[1]);
                let nv = self.walk_wrap(&elem, &format!("{}({})", h, v), false, false);
                let push = if name == "deque-push-back!" {
                    "__p->data[(__p->head + __p->len) % __p->cap] = __nv; __p->len++;"
                } else {
                    "__p->head = (__p->head + __p->cap - 1) % __p->cap; __p->data[__p->head] = __nv; __p->len++;"
                };
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Deque\"); {} __nv = {}; if (__p->len == __p->cap) {{ size_t __oldcap = __p->cap; size_t __nc = __oldcap ? __oldcap * 2 : 8; {}* __nd = ({}*)crips_xmalloc(__nc * sizeof({})); for (size_t __i = 0; __i < __p->len; __i++) __nd[__i] = __p->data[(__p->head + __i) % (__oldcap ? __oldcap : 1)]; crips_xfree(__p->data); __p->data = __nd; __p->cap = __nc; __p->head = 0; }} {} (int64_t)0; }})",
                    bp, bp, mv, et, nv, et, et, et, push
                )
            }
            "deque-pop-back" | "deque-pop-front" | "deque-peek-back" | "deque-peek-front" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Deque").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Deque", &elem);
                let bp = format!("{}*", base);
                let rt = self.real(&self.prog.expr_type(call.id));
                let mct = self.ctype(&rt);
                let h = self.ensure_helper("clone", &elem);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                let (some_tag, none_tag) = self.maybe_tags();
                let is_back = name.ends_with("back");
                let is_peek = name.contains("peek");
                let val_expr = if is_back {
                    if is_peek {
                        format!("{}(__p->data[(__p->head + __p->len - 1) % __p->cap])", h)
                    } else {
                        "__p->data[(__p->head + --__p->len) % __p->cap]".to_string()
                    }
                } else if is_peek {
                    format!("{}(__p->data[__p->head])", h)
                } else {
                    "__p->data[__p->head]".to_string()
                };
                let pop_adjust = if !is_peek && !is_back {
                    "__p->head = (__p->head + 1) % __p->cap; __p->len--; "
                } else {
                    ""
                };
                let _ = is_back;
                format!(
                    "({{ {} __p = ({})({}); if (!__p) crips_panic(\"null Deque\"); {} __r = {{0}}; if (__p->len == 0) {{ __r.tag = {}; }} else {{ __r.tag = {}; __r.u.c_Some.f_value = {}; {} }} __r; }})",
                    bp, bp, mv, mct, none_tag, some_tag, val_expr, pop_adjust
                )
            }
            "deque-len" | "deque-is-empty?" | "deque-clear!" | "deque-at" => {
                let t = arg_ty(self, 0);
                let elem = container_inner(&t, "Deque").unwrap_or(Ty::Error);
                let base = self.ensure_builtin_type("Deque", &elem);
                let bp = format!("{}*", base);
                let ma = self.build_expr(&args[0]);
                let mv = self.load(&ma, &t);
                match name {
                    "deque-len" => format!("({{ {} __p = ({})({}); __p ? (int64_t)__p->len : (int64_t)0; }})", bp, bp, mv),
                    "deque-is-empty?" => format!("({{ {} __p = ({})({}); !__p || __p->len == 0; }})", bp, bp, mv),
                    "deque-clear!" => {
                        let d = self.ensure_drop_helper(&elem);
                        let mut body = format!("({{ {} __p = ({})({}); if (__p) {{ ", bp, bp, mv);
                        if !d.is_empty() {
                            body.push_str(&format!(
                                "for (size_t __i = 0; __i < __p->len; __i++) {{ {}(&__p->data[(__p->head + __i) % (__p->cap ? __p->cap : 1)]); }} ",
                                d
                            ));
                        }
                        body.push_str("__p->len = 0; __p->head = 0; } (int64_t)0; })");
                        body
                    }
                    _ => {
                        let idx = self.build_expr(&args[1]);
                        let h = self.ensure_helper("clone", &elem);
                        format!(
                            "({{ {} __p = ({})({}); int64_t __i = (int64_t)({}); if (!__p || __i < 0 || (size_t)__i >= __p->len) crips_panic(\"deque index out of bounds\"); {}(__p->data[(__p->head + (size_t)__i) % __p->cap]); }})",
                            bp, bp, mv, idx, h
                        )
                    }
                }
            }
            _ => {
                self.error(format!("builtin '{}' is not supported by the native backend yet", name));
                "0".into()
            }
        }
    }

    fn try_fused_mul_add(&mut self, args: &[Expr], ct: &str) -> Option<String> {
        let is_mul = |cg: &Self, e: &Expr| -> Option<Vec<Expr>> {
            if let ExprKind::Call(callee, margs) = &e.kind {
                if margs.len() == 2 {
                    let name = match &callee.kind {
                        ExprKind::Var(n) => match cg.prog.resolved.get(&callee.id).or_else(|| cg.prog.resolved.get(&e.id)) {
                            Some(Resolve::Builtin(b)) => b.clone(),
                            _ => n.clone(),
                        },
                        _ => String::new(),
                    };
                    if name == "*" {
                        return Some(margs.clone());
                    }
                }
            }
            None
        };
        if let Some(margs) = is_mul(self, &args[1]) {
            let c = self.build_expr(&args[0]);
            let a = self.build_expr(&margs[0]);
            let b = self.build_expr(&margs[1]);
            return Some(format!(
                "({{ {} __p; if (__builtin_mul_overflow(({})({}), ({})({}), &__p)) crips_panic(\"integer overflow\"); {} __r; if (__builtin_add_overflow(__p, ({})({}), &__r)) crips_panic(\"integer overflow\"); __r; }})",
                ct, ct, a, ct, b, ct, ct, c
            ));
        }
        if let Some(margs) = is_mul(self, &args[0]) {
            let a = self.build_expr(&margs[0]);
            let b = self.build_expr(&margs[1]);
            let c = self.build_expr(&args[1]);
            return Some(format!(
                "({{ {} __p; if (__builtin_mul_overflow(({})({}), ({})({}), &__p)) crips_panic(\"integer overflow\"); {} __r; if (__builtin_add_overflow(__p, ({})({}), &__r)) crips_panic(\"integer overflow\"); __r; }})",
                ct, ct, a, ct, b, ct, ct, c
            ));
        }
        None
    }

    fn build_format(&mut self, _call: &Expr, args: &[Expr]) -> String {
        if args.is_empty() {
            return "crips_str_empty()".into();
        }
        let tpl = match &args[0].kind {
            ExprKind::Text(s) => s.clone(),
            _ => {
                self.error("format requires a literal template in native builds");
                return "crips_str_empty()".into();
            }
        };
        let mut parts: Vec<String> = Vec::new();
        let mut arg_idx = 1usize;
        let bytes: Vec<char> = tpl.chars().collect();
        let mut lit = String::new();
        let mut i = 0;
        let mut flush = |lit: &mut String, parts: &mut Vec<String>, cg: &mut Self| {
            if !lit.is_empty() {
                parts.push(c_str_lit(lit));
                lit.clear();
            }
            let _ = cg;
        };
        while i < bytes.len() {
            if bytes[i] == '~' && i + 1 < bytes.len() {
                match bytes[i + 1] {
                    'a' | 's' | 'd' => {
                        flush(&mut lit, &mut parts, self);
                        if arg_idx < args.len() {
                            let a = &args[arg_idx];
                            let at = self.real(&self.prog.expr_type(a.id));
                            let inner = match &at { Ty::View(t) | Ty::Edit(t) => (**t).clone(), t => t.clone() };
                            let h = self.ensure_helper("disp", &inner);
                            let code = self.build_expr(a);
                            let val = self.load(&code, &at);
                            parts.push(format!("{}({})", h, val));
                            arg_idx += 1;
                        }
                        i += 2;
                        continue;
                    }
                    '~' => {
                        lit.push('~');
                        i += 2;
                        continue;
                    }
                    _ => {}
                }
            }
            lit.push(bytes[i]);
            i += 1;
        }
        flush(&mut lit, &mut parts, self);
        if arg_idx < args.len() {
            for a in &args[arg_idx..] {
                let at = self.real(&self.prog.expr_type(a.id));
                let inner = match &at { Ty::View(t) | Ty::Edit(t) => (**t).clone(), t => t.clone() };
                let h = self.ensure_helper("disp", &inner);
                let code = self.build_expr(a);
                let val = self.load(&code, &at);
                parts.push(c_str_lit(" "));
                parts.push(format!("{}({})", h, val));
            }
        }
        let mut out = String::from("({ crips_str __o = crips_str_empty(); ");
        for p in parts {
            out.push_str(&format!("crips_str_append(&__o, {}); ", p));
        }
        out.push_str("__o; })");
        out
    }

    // ------------------------------------------------------------------
    // Top-level assembly
    // ------------------------------------------------------------------

    pub fn generate_c(mut self) -> Result<String, Vec<String>> {
        let prog_safe = crate::range::analyze_program(self.prog);
        self.safe_ops.extend(prog_safe);
        let main_info = self.prog.main_cane().cloned();
        let main_canon = match &main_info {
            Some(m) => m.canon.clone(),
            None => {
                self.error("no main cane found for native build");
                String::new()
            }
        };
        let main_fn = if !main_canon.is_empty() {
            self.request_cane(&main_canon, &HashMap::new())
        } else {
            String::new()
        };
        for (canon, is_static) in self.prog.decl_eval_order.clone() {
            let _ = self.request_const(&canon, is_static);
        }
        self.process_jobs();
        // Ensure all helpers/types needed by jobs and lists are complete.
        self.complete_types();
        if self.errors.is_empty() {
            let main_ret = self.prog.resolve_ty(&main_info.as_ref().map(|m| m.sig.ret.clone()).unwrap_or(Ty::Unit));
            if !self.has_main_ok(main_ret.clone()) {
                // nothing
            }
        }
        if !self.errors.is_empty() {
            return Err(self.errors.clone());
        }
        let main_ret = self.prog.resolve_ty(&main_info.as_ref().map(|m| m.sig.ret.clone()).unwrap_or(Ty::Unit));
        // ensure display helper for error type of main Outcome
        if let Ty::Named(n, args) = &main_ret {
            if n == "Prelude.Outcome" && args.len() == 2 {
                let err = args[1].clone();
                self.ensure_helper("disp", &err);
            }
        }
        let externs = self.extern_decls();
        Ok(self.assemble(&main_fn, &main_ret, &externs))
    }

    fn has_main_ok(&self, _ty: Ty) -> bool {
        true
    }

    fn complete_types(&mut self) {
        loop {
            let before = (self.named_order.len(), self.list_order.len(), self.builtin_order.len(), self.helpers.len());
            let keys = self.named_order.clone();
            for key in keys {
                let inst = match self.named.get(&key) {
                    Some(i) => i.clone(),
                    None => continue,
                };
                let bp = match self.prog.blueprints.get(&inst.canon).cloned() {
                    Some(b) => b,
                    None => continue,
                };
                let mut map = HashMap::new();
                for (i, tp) in bp.type_params.iter().enumerate() {
                    map.insert(tp.clone(), inst.args.get(i).cloned().unwrap_or(Ty::Error));
                }
                match &bp.kind {
                    BlueprintKindInfo::Record(fields) => {
                        for f in fields {
                            let ft = subst_ty(&f.ty, &map);
                            let _ = self.ctype(&ft);
                        }
                    }
                    BlueprintKindInfo::Choice(cases) => {
                        for c in cases {
                            for f in &c.fields {
                                let ft = subst_ty(&f.ty, &map);
                                let _ = self.ctype(&ft);
                            }
                        }
                    }
                }
            }
            let elems: Vec<Ty> = self.list_order.iter().filter_map(|m| self.list_elem_types.get(m).cloned()).collect();
            for e in elems {
                self.ensure_list_ops(&e);
                let _ = self.ensure_helper("clone", &e);
            }
            let bin_elems: Vec<(Ty, Ty)> = self
                .builtin_order
                .iter()
                .filter_map(|k| self.builtin_types.get(k).map(|i| (i.elem.clone(), i.elem2.clone())))
                .collect();
            for (e, e2) in bin_elems {
                let _ = self.ctype(&e);
                if !matches!(e2, Ty::Error) {
                    let _ = self.ctype(&e2);
                }
            }
            if (self.named_order.len(), self.list_order.len(), self.builtin_order.len(), self.helpers.len()) == before {
                break;
            }
        }
    }

    fn extern_decls(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let canes: Vec<CaneInfo> = self.prog.canes.values().filter(|c| c.is_extern).cloned().collect();
        for c in canes {
            let mut pcs = Vec::new();
            for p in &c.sig.params {
                let pt = self.prog.resolve_ty(&p.ty);
                pcs.push(self.ctype(&pt));
            }
            let rt = self.prog.resolve_ty(&c.sig.ret);
            let rct = self.ctype(&rt);
        let decl = format!(
            "extern {} crips_extern_{}({}) __asm__(\"{}\");",
            rct,
            sanitize(&c.short),
            if pcs.is_empty() { "void".to_string() } else { pcs.iter().enumerate().map(|(i, c)| format!("{} p{}", c, i)).collect::<Vec<_>>().join(", ") },
            c.short
        );
        out.push(decl);
        }
        out
    }

    fn emit_ty_deps(&mut self, ty: &Ty, done: &mut HashSet<String>, out: &mut String) {
        let real = self.real(ty);
        match real {
            Ty::Named(canon, args) => {
                if canon == "Prelude.List" || canon == "Prelude.Box" || canon == "Prelude.Array" {
                    return;
                }
                let key = self.type_key(&canon, &args);
                if self.named.contains_key(&key) {
                    self.emit_named_def(&key, done, out);
                }
            }
            Ty::Cane(ps, ret) => {
                let cname = self.ensure_cane_type(&ps, &ret);
                let key = self
                    .cane_types
                    .iter()
                    .find(|(_, inst)| inst.c_name == cname)
                    .map(|(k, _)| k.clone());
                for (_, t) in &ps {
                    self.emit_ty_deps(t, done, out);
                }
                self.emit_ty_deps(&ret, done, out);
                if let Some(k) = key {
                    self.emit_cane_typedef(&k, out);
                }
            }
            Ty::View(inner) | Ty::Edit(inner) => {
                if matches!(self.prog.resolve_ty(&inner), Ty::Cane(_, _)) {
                    self.emit_ty_deps(&inner, done, out);
                }
            }
            _ => {}
        }
    }

    fn emit_named_def(&mut self, key: &str, done: &mut HashSet<String>, out: &mut String) {
        if done.contains(key) {
            return;
        }
        done.insert(key.to_string());
        let inst = match self.named.get(key) {
            Some(i) => i.clone(),
            None => return,
        };
        let bp = match self.prog.blueprints.get(&inst.canon).cloned() {
            Some(b) => b,
            None => return,
        };
        let mut map = HashMap::new();
        for (i, tp) in bp.type_params.iter().enumerate() {
            map.insert(tp.clone(), inst.args.get(i).cloned().unwrap_or(Ty::Error));
        }
        let real_fields = |fields: &[FieldInfo]| -> Vec<(String, Ty)> {
            fields.iter().map(|f| (f.name.clone(), subst_ty(&f.ty, &map))).collect()
        };
        match &bp.kind {
            BlueprintKindInfo::Record(fields) => {
                let fs = real_fields(fields);
                let mut field_defs = Vec::new();
                for (n, t) in &fs {
                    self.emit_ty_deps(t, done, out);
                    field_defs.push((n.clone(), self.ctype(t)));
                }
                let mut s = format!("struct {} {{ ", inst.c_name);
                if field_defs.is_empty() {
                    s.push_str("int _dummy; ");
                }
                for (n, c) in field_defs {
                    s.push_str(&format!("{} f_{}; ", c, sanitize(&n)));
                }
                s.push_str("};\n");
                out.push_str(&s);
            }
            BlueprintKindInfo::Choice(cases) => {
                let mut s = format!("struct {} {{ int32_t tag; union {{ ", inst.c_name);
                for c in cases {
                    let fs = real_fields(&c.fields);
                    let mut fdefs = Vec::new();
                    for (n, t) in &fs {
                        self.emit_ty_deps(t, done, out);
                        fdefs.push((n.clone(), self.ctype(t)));
                    }
                    s.push_str(&format!("struct {{ "));
                    if fdefs.is_empty() {
                        s.push_str("int _dummy; ");
                    }
                    for (n, ct) in fdefs {
                        s.push_str(&format!("{} f_{}; ", ct, sanitize(&n)));
                    }
                    s.push_str(&format!("}} c_{}; ", sanitize(&c.name)));
                }
                s.push_str("} u; };\n");
                out.push_str(&s);
            }
        }
    }

    fn assemble(&mut self, main_fn: &str, main_ret: &Ty, externs: &[String]) -> String {
        let mut c = String::new();
        let need_conc = self
            .prog
            .canes
            .values()
            .any(|x| x.is_extern && x.short.starts_with("crips_"));
        if need_conc {
            c.push_str("#define CRIPS_USE_CONCURRENCY 1\n");
        }
        c.push_str(RUNTIME_C);
        c.push('\n');
        c.push_str("typedef float crips_F32x4 __attribute__((vector_size(16)));\n");
        c.push_str("typedef double crips_F64x2 __attribute__((vector_size(16)));\n");
        c.push_str("typedef int32_t crips_I32x4 __attribute__((vector_size(16)));\n");
        c.push_str("typedef int64_t crips_I64x2 __attribute__((vector_size(16)));\n");
        c.push_str("typedef uint8_t crips_U8x16 __attribute__((vector_size(16)));\n");
        c.push_str("typedef float crips_F32x8 __attribute__((vector_size(32)));\n");
        c.push_str("typedef double crips_F64x4 __attribute__((vector_size(32)));\n");
        c.push_str("typedef int32_t crips_I32x8 __attribute__((vector_size(32)));\n");
        c.push_str("typedef int64_t crips_I64x4 __attribute__((vector_size(32)));\n");
        c.push_str("typedef uint8_t crips_U8x32 __attribute__((vector_size(32)));\n");
        c.push_str("static int crips_argc = 0;\nstatic char** crips_argv = NULL;\n");
        // forward typedefs for named structs
        for key in self.named_order.clone() {
            if let Some(inst) = self.named.get(&key) {
                c.push_str(&format!("typedef struct {} {};\n", inst.c_name, inst.c_name));
            }
        }
        for key in self.builtin_order.clone() {
            if let Some(inst) = self.builtin_types.get(&key) {
                c.push_str(&format!("typedef struct {} {};\n", inst.c_name, inst.c_name));
            }
        }
        // list struct forward declarations then definitions (nested lists need ordering)
        for m in self.list_order.clone() {
            let lname = self.list_types[&m].clone();
            c.push_str(&format!("typedef struct {} {};\n", lname, lname));
        }
        // Task handles are shared pointers to a runtime task core and must be
        // visible before named structs/containers that store them.
        for m in self.task_order.clone() {
            if let Some((n, _)) = self.task_types.get(&m) {
                c.push_str(&format!("typedef crips_task_core* {};\n", n));
            }
        }
        for m in self.list_order.clone() {
            let lname = self.list_types[&m].clone();
            let elem = self.list_elem_types[&m].clone();
            let ect = self.ctype(&elem);
            c.push_str(&format!("struct {} {{ {}* data; size_t len; size_t cap; }};\n", lname, ect));
        }
        // Closure typedefs whose signatures only reference pointers/scalars or
        // already-defined container/list structs must be visible before named
        // structs that store closure fields (e.g. a record holding a
        // view-returning closure).
        for key in self.cane_type_order.clone() {
            let inst = match self.cane_types.get(&key) {
                Some(i) => i.clone(),
                None => continue,
            };
            let ready = inst.params.iter().all(|(_, t)| self.cane_sig_ready_before_named_defs(t))
                && self.cane_sig_ready_before_named_defs(&inst.ret);
            if !ready {
                continue;
            }
            let mut tc = String::new();
            self.emit_cane_typedef(&key, &mut tc);
            c.push_str(&tc);
        }
        // named struct definitions
        let mut done = HashSet::new();
        let mut defs = String::new();
        for key in self.named_order.clone() {
            self.emit_named_def(&key, &mut done, &mut defs);
        }
        c.push_str(&defs);
        // Emit lock structs before other generic containers so Shared<Mutex<T>>
        // and Shared<RwLock<T>> have complete inline value fields.
        for key in self.builtin_order.clone() {
            let inst = match self.builtin_types.get(&key) {
                Some(i) => i.clone(),
                None => continue,
            };
            let ect = self.ctype(&inst.elem);
            if inst.kind == "Mutex" {
                c.push_str(&format!(
                    "struct {} {{ pthread_mutex_t* mu; {} value; }};\n",
                    inst.c_name, ect
                ));
            } else if inst.kind == "RwLock" {
                c.push_str(&format!(
                    "struct {} {{ pthread_rwlock_t* rw; {} value; }};\n",
                    inst.c_name, ect
                ));
            }
        }
        // compiler-native generic container definitions
        for key in self.builtin_order.clone() {
            let inst = match self.builtin_types.get(&key) {
                Some(i) => i.clone(),
                None => continue,
            };
            if inst.kind == "Mutex" || inst.kind == "RwLock" {
                continue;
            }
            let ect = self.ctype(&inst.elem);
            let def = match inst.kind.as_str() {
                "Shared" => format!(
                    "struct {} {{ _Atomic int64_t strong; _Atomic int64_t weak; {} value; }};\n",
                    inst.c_name, ect
                ),
                "Cell" => format!("struct {} {{ _Atomic int64_t refs; {} value; }};\n", inst.c_name, ect),
                "RefCell" => format!(
                    "struct {} {{ _Atomic int64_t refs; {} value; int64_t borrowing; int64_t writing; }};\n",
                    inst.c_name, ect
                ),
                "Arena" => format!(
                    "struct {} {{ {}* data; size_t len; size_t cap; }};\n",
                    inst.c_name, ect
                ),
                "Map" => {
                    let kt = self.ctype(&inst.elem);
                    let vt = self.ctype(&inst.elem2);
                    let node = format!("{}_node", inst.c_name);
                    format!(
                        "typedef struct {node} {{ {kt} key; {vt} val; uint64_t hash; struct {node}* next_bucket; struct {node}* prev; struct {node}* next; }} {node};\nstruct {} {{ {node}** buckets; size_t bucket_cap; size_t len; {node}* head; {node}* tail; }};\n",
                        inst.c_name, node = node, kt = kt, vt = vt
                    )
                }
                "Set" => {
                    let node = format!("{}_node", inst.c_name);
                    format!(
                        "typedef struct {node} {{ {et} value; uint64_t hash; struct {node}* next_bucket; struct {node}* prev; struct {node}* next; }} {node};\nstruct {} {{ {node}** buckets; size_t bucket_cap; size_t len; {node}* head; {node}* tail; }};\n",
                        inst.c_name, node = node, et = ect
                    )
                }
                "Deque" => format!(
                    "struct {} {{ {}* data; size_t len; size_t cap; size_t head; }};\n",
                    inst.c_name, ect
                ),
                "Array" => format!(
                    "struct {} {{ {}* data; size_t len; }};\n",
                    inst.c_name, ect
                ),
                "Mutex" => format!(
                    "struct {} {{ pthread_mutex_t* mu; {} value; }};\n",
                    inst.c_name, ect
                ),
                "RwLock" => format!(
                    "struct {} {{ pthread_rwlock_t* rw; {} value; }};\n",
                    inst.c_name, ect
                ),
                _ => String::new(),
            };
            c.push_str(&def);
        }
        // Any (dynamic contract) handles
        for n in self.any_order.clone() {
            c.push_str(&format!("typedef struct {{ int32_t tag; void* data; void* origin; }} {};\n", n));
        }
        // closure typedefs
        for key in self.cane_type_order.clone() {
            if self.emitted_cane_types.contains(&key) {
                continue;
            }
            let mut tc = String::new();
            self.emit_cane_typedef(&key, &mut tc);
            c.push_str(&tc);
        }
        for e in &self.env_defs {
            c.push_str(e);
            c.push('\n');
        }
        for e in externs {
            c.push_str(e);
            c.push('\n');
        }
        // deterministic drop/Release helper prototypes (needed by container helpers)
        for p in &self.drop_protos {
            c.push_str(p);
            c.push('\n');
        }
        // helper prototypes then definitions
        for (_, proto, _) in &self.helpers {
            if !proto.is_empty() {
                c.push_str(proto);
                c.push('\n');
            }
        }
        for (_, _, def) in &self.helpers {
            if !def.is_empty() {
                c.push_str(def);
                if !def.ends_with('\n') {
                    c.push('\n');
                }
            }
        }
        // function prototypes
        for p in &self.fn_protos {
            c.push_str(p);
            c.push('\n');
        }
        // deterministic drop/Release lowering helpers
        for d in &self.drop_defs {
            c.push_str(d);
            c.push('\n');
        }
        // closure-environment destructors (released at runtime cleanup)
        for d in &self.env_dtors {
            c.push_str(d);
            c.push('\n');
        }
        // function definitions
        for (_, d) in &self.fn_defs {
            c.push_str(d);
            c.push('\n');
        }
        // deterministic eager startup initialization and reverse-order exit drops
        let mut init_calls = String::new();
        for (canon, is_static) in &self.prog.decl_eval_order {
            let kind = if *is_static { "static" } else { "const" };
            init_calls.push_str(&format!("  crips_{}_{}_init();\n", kind, sanitize(canon)));
        }
        let mut drop_calls = String::new();
        for (storage, h) in self.static_drops.clone().into_iter().rev() {
            if !h.is_empty() {
                drop_calls.push_str(&format!("  {}(&{});\n", h, storage));
            }
        }
        c.push_str(&format!(
            "static void crips_statics_init(void) {{\n  static int __done = 0;\n  if (__done) return;\n  __done = 1;\n{}}}\nstatic void crips_statics_shutdown(void) {{\n  static int __done = 0;\n  if (__done) return;\n  __done = 1;\n{}}}\n",
            init_calls, drop_calls
        ));
        // main
        c.push_str("int main(int argc, char** argv) {\n  crips_argc = argc;\n  crips_argv = argv;\n  crips_statics_init();\n");
        let ret = self.prog.resolve_ty(main_ret);
        match &ret {
            Ty::Unit | Ty::Never | Ty::Error => {
                c.push_str(&format!("  (void){}();\n  crips_statics_shutdown();\n  crips_runtime_cleanup();\n  return 0;\n", main_fn));
            }
            Ty::Int(_) => {
                c.push_str(&format!(
                    "  int __mc = (int){}();\n  crips_statics_shutdown();\n  crips_runtime_cleanup();\n  return __mc;\n",
                    main_fn
                ));
            }
            Ty::Named(n, args) if n == "Prelude.Outcome" && args.len() == 2 => {
                let _ = args;
            }
            _ => {
                c.push_str(&format!("  (void){}();\n  crips_statics_shutdown();\n  crips_runtime_cleanup();\n  return 0;\n", main_fn));
            }
        }
        if let Ty::Named(n, args) = &ret {
            if n == "Prelude.Outcome" && args.len() == 2 {
                let rcty = self.ctype(&ret);
                c.push_str(&format!("  {} r = {}();\n  if (r.tag == 0) {{\n", rcty, main_fn));
                match &args[0] {
                    Ty::Int(_) => c.push_str("    int __mc = (int)r.u.c_Ok.f_value;\n    crips_statics_shutdown();\n    crips_runtime_cleanup();\n    return __mc;\n  }\n"),
                    _ => c.push_str("    crips_statics_shutdown();\n    crips_runtime_cleanup();\n    return 0;\n  }\n"),
                }
                let err_ty = args[1].clone();
                let h = self.ensure_helper("disp", &err_ty);
                c.push_str(&format!(
                    "  crips_eprintln_str(crips_str_concat(crips_str_lit(\"error: \", 7), {}(r.u.c_Err.f_error)));\n  crips_statics_shutdown();\n  crips_runtime_cleanup();\n  return 1;\n}}\n",
                    h
                ));
            }
        }
        if !matches!(&ret, Ty::Named(n, args) if n == "Prelude.Outcome" && args.len() == 2) {
            c.push_str("}\n");
        }
        c
    }
}

// Compatibility wrappers retained for readability at call sites.
fn int_min_macro(w: IntWidth) -> &'static str {
    match w {
        IntWidth::I8 => "INT8_MIN",
        IntWidth::I16 => "INT16_MIN",
        IntWidth::I32 => "INT32_MIN",
        IntWidth::I64 => "INT64_MIN",
        IntWidth::Isize => "INTPTR_MIN",
        IntWidth::U8 => "0",
        IntWidth::U16 => "0",
        IntWidth::U32 => "0",
        IntWidth::U64 => "0",
        IntWidth::Usize => "0",
    }
}

fn int_unsigned_c_type(w: IntWidth) -> &'static str {
    match w {
        IntWidth::I8 | IntWidth::U8 => "uint8_t",
        IntWidth::I16 | IntWidth::U16 => "uint16_t",
        IntWidth::I32 | IntWidth::U32 => "uint32_t",
        IntWidth::I64 | IntWidth::U64 => "uint64_t",
        IntWidth::Isize | IntWidth::Usize => "uintptr_t",
    }
}

fn self_ptr_like(ty: &Ty) -> bool {
    matches!(ty, Ty::View(_) | Ty::Edit(_))
}

pub fn param_effective_ty(inner: &Ty, mode: Mode) -> Ty {
    match mode {
        Mode::View => {
            if inner.is_copy() {
                inner.clone()
            } else {
                Ty::View(Box::new(inner.clone()))
            }
        }
        Mode::Edit => Ty::Edit(Box::new(inner.clone())),
        Mode::Take => inner.clone(),
    }
}

fn place_var_name(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Var(n) => Some(n.clone()),
        ExprKind::Get { object, .. } => place_var_name(object),
        _ => None,
    }
}

fn collect_program_types(prog: &ProgramInfo) -> Vec<Ty> {
    fn is_concrete(ty: &Ty) -> bool {
        match ty {
            Ty::Var(_) | Ty::Gen(_) | Ty::Error | Ty::Never | Ty::ArrayLen(_) => false,
            Ty::Named(c, args) if c == "Prelude.Array" => args.first().map(is_concrete).unwrap_or(false),
            Ty::Named(_, args) | Ty::Any(_, args) => args.iter().all(is_concrete),
            Ty::View(t) | Ty::Edit(t) | Ty::Task(t) | Ty::Range(t) => is_concrete(t),
            Ty::Cane(ps, r) => ps.iter().all(|(_, t)| is_concrete(t)) && is_concrete(r),
            _ => true,
        }
    }
    fn add_nested(ty: &Ty, out: &mut Vec<Ty>) {
        if out.iter().any(|x| x == ty) {
            return;
        }
        out.push(ty.clone());
        match ty {
            Ty::Named(_, args) | Ty::Any(_, args) => {
                for a in args {
                    add_nested(a, out);
                }
            }
            Ty::View(t) | Ty::Edit(t) | Ty::Task(t) | Ty::Range(t) => add_nested(t, out),
            Ty::Cane(ps, r) => {
                for (_, t) in ps {
                    add_nested(t, out);
                }
                add_nested(r, out);
            }
            _ => {}
        }
    }
    let mut raw: Vec<Ty> = Vec::new();
    for t in prog.expr_ty.values() {
        raw.push(t.clone());
    }
    for t in prog.let_decl_ty.values() {
        raw.push(t.clone());
    }
    for m in prog.call_substs.values() {
        for t in m.values() {
            raw.push(t.clone());
        }
    }
    for c in prog.canes.values() {
        for p in &c.sig.params {
            raw.push(p.ty.clone());
        }
        raw.push(c.sig.ret.clone());
    }
    for ct in prog.contracts.values() {
        for m in &ct.methods {
            for p in &m.sig.params {
                raw.push(p.ty.clone());
            }
            raw.push(m.sig.ret.clone());
        }
    }
    for imp in &prog.impls {
        raw.push(imp.ty.clone());
        for m in imp.methods.values() {
            for p in &m.sig.params {
                raw.push(p.ty.clone());
            }
            raw.push(m.sig.ret.clone());
        }
    }
    for c in prog.consts.values().chain(prog.statics.values()) {
        raw.push(c.ty.clone());
    }
    for bp in prog.blueprints.values() {
        match &bp.kind {
            BlueprintKindInfo::Record(fs) => {
                for f in fs {
                    raw.push(f.ty.clone());
                }
            }
            BlueprintKindInfo::Choice(cs) => {
                for c in cs {
                    for f in &c.fields {
                        raw.push(f.ty.clone());
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for t in raw {
        let r = prog.resolve_ty(&t);
        add_nested(&r, &mut out);
    }
    out.into_iter().filter(is_concrete).collect()
}

fn is_concrete_ty(ty: &Ty) -> bool {
    match ty {
        Ty::Var(_) | Ty::Gen(_) | Ty::Error | Ty::Never | Ty::ArrayLen(_) => false,
        Ty::Named(c, args) if c == "Prelude.Array" => args.first().map(is_concrete_ty).unwrap_or(false),
        Ty::Named(_, args) | Ty::Any(_, args) => args.iter().all(is_concrete_ty),
        Ty::View(t) | Ty::Edit(t) | Ty::Task(t) | Ty::Range(t) => is_concrete_ty(t),
        Ty::Cane(ps, r) => ps.iter().all(|(_, t)| is_concrete_ty(t)) && is_concrete_ty(r),
        _ => true,
    }
}

fn collect_free_vars(exprs: &[Expr], locals: &mut HashSet<String>, out: &mut Vec<(String, Ty)>) {
    for e in exprs {
        match &e.kind {
            ExprKind::Var(name) => {
                if !locals.contains(name) && !out.iter().any(|(n, _)| n == name) {
                    out.push((name.clone(), Ty::Error));
                }
            }
            ExprKind::Let { name, value, .. } => {
                collect_free_vars(std::slice::from_ref(&**value), locals, out);
                locals.insert(name.clone());
            }
            ExprKind::Call(c, args) => {
                collect_free_vars(std::slice::from_ref(&**c), locals, out);
                collect_free_vars(args, locals, out);
            }
            ExprKind::Get { object, .. } => collect_free_vars(std::slice::from_ref(&**object), locals, out),
            ExprKind::Put { object, value, .. } => {
                if !locals.contains(object) && !out.iter().any(|(n, _)| n == object) {
                    out.push((object.clone(), Ty::Error));
                }
                collect_free_vars(std::slice::from_ref(&**value), locals, out);
            }
            ExprKind::If { cond, then_branch, else_branch } => {
                collect_free_vars(std::slice::from_ref(&**cond), locals, out);
                collect_free_vars(std::slice::from_ref(&**then_branch), locals, out);
                collect_free_vars(std::slice::from_ref(&**else_branch), locals, out);
            }
            ExprKind::Do(b) | ExprKind::Unsafe(b) | ExprKind::Loop { body: b } => {
                let mut inner_locals = locals.clone();
                collect_free_vars(b, &mut inner_locals, out);
            }
            ExprKind::While { cond, body } => {
                collect_free_vars(std::slice::from_ref(&**cond), locals, out);
                let mut inner_locals = locals.clone();
                collect_free_vars(body, &mut inner_locals, out);
            }
            ExprKind::For { pattern, iter, body } => {
                collect_free_vars(std::slice::from_ref(&**iter), locals, out);
                let mut inner_locals = locals.clone();
                let mut names = Vec::new();
                pattern.bound_names(&mut names);
                for n in names {
                    inner_locals.insert(n);
                }
                collect_free_vars(body, &mut inner_locals, out);
            }
            ExprKind::Match { scrutinee, arms } => {
                collect_free_vars(std::slice::from_ref(&**scrutinee), locals, out);
                for arm in arms {
                    let mut inner_locals = locals.clone();
                    let mut names = Vec::new();
                    arm.pattern.bound_names(&mut names);
                    for n in names {
                        inner_locals.insert(n);
                    }
                    if let Some(g) = &arm.guard {
                        collect_free_vars(std::slice::from_ref(g), &mut inner_locals, out);
                    }
                    collect_free_vars(&arm.body, &mut inner_locals, out);
                }
            }
            ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Spawn(v) | ExprKind::Await(v) | ExprKind::Try(v) => {
                collect_free_vars(std::slice::from_ref(&**v), locals, out);
            }
            ExprKind::Break(None) | ExprKind::Return(None) | ExprKind::Continue => {}
            ExprKind::Lambda { params, body, .. } => {
                let mut inner = locals.clone();
                for p in params {
                    inner.insert(p.name.clone());
                }
                collect_free_vars(body, &mut inner, out);
            }
            _ => {}
        }
    }
}
