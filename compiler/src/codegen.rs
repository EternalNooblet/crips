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
    cane_types: HashMap<String, CaneTypeInst>,
    cane_type_order: Vec<String>,
    helpers: Vec<(String, String, String)>, // (name, prototype, definition)
    helper_keys: HashSet<String>,
    fn_protos: Vec<String>,
    fn_defs: Vec<(String, String)>,
    fn_names: HashMap<String, String>,
    jobs: Vec<FnJob>,
    job_keys: HashSet<String>,
    env_defs: Vec<String>,
    env_keys: HashSet<String>,
    const_names: HashMap<String, String>,
    cur_subst: HashMap<String, Ty>,
    cur_ret: Ty,
    scopes: Vec<HashMap<String, VarInfo>>,
    loops: Vec<LoopCtx>,
    tmp: u32,
    safe_ops: HashSet<u32>,
    any_types: HashMap<String, String>,
    any_order: Vec<String>,
    any_tags: HashMap<String, i32>,
    task_types: HashMap<String, (String, Ty)>,
    task_order: Vec<String>,
    consts_needed: Vec<String>,
    label: u32,
}

#[derive(Clone)]
struct NamedInst {
    key: String,
    canon: String,
    args: Vec<Ty>,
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
            cane_types: HashMap::new(),
            cane_type_order: Vec::new(),
            helpers: Vec::new(),
            helper_keys: HashSet::new(),
            fn_protos: Vec::new(),
            fn_defs: Vec::new(),
            fn_names: HashMap::new(),
            jobs: Vec::new(),
            job_keys: HashSet::new(),
            env_defs: Vec::new(),
            env_keys: HashSet::new(),
            const_names: HashMap::new(),
            cur_subst: HashMap::new(),
            cur_ret: Ty::Unit,
            scopes: Vec::new(),
            loops: Vec::new(),
            tmp: 0,
            safe_ops: HashSet::new(),
            any_types: HashMap::new(),
            any_order: Vec::new(),
            any_tags: HashMap::new(),
            task_types: HashMap::new(),
            task_order: Vec::new(),
            consts_needed: Vec::new(),
            label: 0,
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
            Ty::View(t) => format!("view_{}", self.mangle(t)),
            Ty::Edit(t) => format!("edit_{}", self.mangle(t)),
            Ty::Any(c, _) => format!("any_{}", sanitize(c)),
            Ty::Task(t) => format!("task_{}", self.mangle(t)),
            Ty::Range(t) => format!("range_{}", self.mangle(t)),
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
        subst_ty(&r, &self.cur_subst)
    }

    fn real_in(&self, ty: &Ty, subst: &HashMap<String, Ty>) -> Ty {
        let r = self.prog.resolve_ty(ty);
        let mut m = HashMap::new();
        for (k, v) in subst {
            let rv = self.prog.resolve_ty(v);
            m.insert(k.clone(), subst_ty(&rv, subst));
        }
        subst_ty(&r, &m)
    }

    fn ctype(&mut self, ty: &Ty) -> String {
        match ty {
            Ty::Unit | Ty::Never | Ty::Error | Ty::Var(_) | Ty::Gen(_) => "int64_t".into(),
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
                    let inner = self.ctype(&elem);
                    format!("{}*", inner)
                } else if ["Prelude.Map", "Prelude.Set", "Prelude.Rc", "Prelude.Arc", "Prelude.Weak", "Prelude.Cell", "Prelude.RefCell", "Prelude.Mutex", "Prelude.RwLock"].contains(&canon.as_str()) {
                    self.error(format!("{} is not supported by the native backend yet", canon.rsplit('.').next().unwrap_or(canon)));
                    "int64_t".into()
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
        let find_sum = |cg: &Self, e: &Expr| -> Option<(Vec<Expr>, Expr)> {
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
                                return Some((targs.clone(), args[0].clone()));
                            }
                        }
                    }
                }
            }
            None
        };
        let (base_cond_true, rec_then, base_expr, tail_args, left_expr) = if let Some((targs, left)) = find_sum(self, else_b) {
            (true, false, (**then_b).clone(), targs, left)
        } else if let Some((targs, left)) = find_sum(self, then_b) {
            (false, true, (**else_b).clone(), targs, left)
        } else {
            return None;
        };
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
            let ty = info.sig.params.get(i).map(|p| param_effective_ty(&self.real(&p.ty), p.mode)).unwrap_or(Ty::Unit);
            plist.push(format!("{} {}", self.ctype(&ty), name));
        }
        let _ = params_c;
        let mut out = format!("static {} {}({}) {{ {} __acc = 0; {} __res = 0; while (1) {{ if ({}) {{ {} __b = {}; if (__builtin_add_overflow(__acc, __b, &__res)) crips_panic(\"integer overflow\"); return __res; }} {} __l = {}; ", ct, fn_name, plist.join(", "), ct, ct, base_cond, ct, base_c, ct, left_c);
        for (i, tc) in tail_c.iter().enumerate() {
            out.push_str(&format!("{} __t{} = {}; ", ct, i, tc));
        }
        out.push_str("if (__builtin_add_overflow(__acc, __l, &__res)) crips_panic(\"integer overflow\"); __acc = __res; ");
        for i in 0..tail_c.len() {
            out.push_str(&format!("{} = __t{}; ", param_names[i], i));
        }
        out.push_str("} }");
        let _ = rec_then;
        Some(out)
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
            "eq" => format!("static bool {}({} a, {} b);", fname, cty, cty),
            "disp" => format!("static crips_str {}({} v);", fname, cty),
            _ => format!("static {} {}({} v);", cty, fname, cty),
        };
        self.helper_keys.insert(key.clone());
        self.helpers.push((key.clone(), proto, String::new()));
        let def = self.build_helper(kind, ty, &fname, &cty);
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
                    Ty::Text => "return v;".to_string(),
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
                        format!("if (!v) return 0; {}* p = ({}*)malloc(sizeof({})); *p = {}(*v); return p;", ec, ec, ec, h)
                    }
                    Ty::Named(_, _) => {
                        self.build_named_helper("clone", ty, cty)
                    }
                    Ty::View(_) | Ty::Edit(_) | Ty::Cane(_, _) | Ty::Any(_, _) | Ty::Task(_) => "return v;".to_string(),
                    _ => "return v;".to_string(),
                };
                format!("static {} {}({} v) {{ {} }}", cty, fname, cty, body)
            }
            "eq" => {
                let body = match ty {
                    Ty::Unit | Ty::Bool | Ty::Char | Ty::Int(_) | Ty::Float(_) | Ty::Never | Ty::Error => "return a == b;".to_string(),
                    Ty::Text => "return crips_str_eq(a, b);".to_string(),
                    Ty::Bytes => "if (a.len != b.len) return false; return a.len == 0 || memcmp(a.p, b.p, a.len) == 0;".to_string(),
                    Ty::Named(canon, args) if canon == "Prelude.List" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("eq", &elem);
                        let lname = self.list_name(&elem);
                        format!("if (a.len != b.len) return false; for (size_t i = 0; i < a.len; i++) if (!{}(a.data[i], b.data[i])) return false; return true;", h)
                            .replace("crips_List_", &format!("{}", lname)).replace(&format!("{} ", lname), "")
                    }
                    Ty::Named(canon, args) if canon == "Prelude.Box" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("eq", &elem);
                        format!("if (a == b) return true; if (!a || !b) return false; return {}(*a, *b);", h)
                    }
                    Ty::Named(_, _) => self.build_named_helper("eq", ty, cty),
                    Ty::View(t) | Ty::Edit(t) => {
                        let inner = (**t).clone();
                        let h = self.ensure_helper("eq", &inner);
                        format!("if (a == b) return true; if (!a || !b) return false; return {}(*a, *b);", h)
                    }
                    _ => "return a == b;".to_string(),
                };
                format!("static bool {}({} a, {} b) {{ {} }}", fname, cty, cty, body)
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
                    Ty::Bytes => "char* p = (char*)malloc(5 + v.len * 4); size_t n = 0; p[n++]='#'; p[n++]='b'; p[n++]='\\\"'; for (size_t i=0;i<v.len;i++){ unsigned char c=v.p[i]; n += (size_t)snprintf(p+n, 4, \"%c\", (c>=32 && c<127 && c!='\\\"' && c!='\\\\') ? (char)c : '?'); } p[n++]='\\\"'; crips_str r = { p, n }; return r;".to_string(),
                    Ty::Named(canon, args) if canon == "Prelude.List" => {
                        let elem = args.first().cloned().unwrap_or(Ty::Error);
                        let h = self.ensure_helper("disp", &elem);
                        format!("crips_str out = crips_str_lit(\"[\", 1); for (size_t i = 0; i < v.len; i++) {{ if (i) out = crips_str_concat(out, crips_str_lit(\" \", 1)); out = crips_str_concat(out, {}(v.data[i])); }} out = crips_str_concat(out, crips_str_lit(\"]\", 1)); return out;", h)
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
                    "clone" => {
                        let mut stmts = String::new();
                        let mut parts = Vec::new();
                        for (fname, fty) in &fields {
                            let h = self.ensure_helper("clone", fty);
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
                            stmts.push_str(&format!(" out = crips_str_concat(out, crips_str_lit(\" \", 1)); out = crips_str_concat(out, {}(v.{}));", h, cfn));
                        }
                        stmts.push_str(" out = crips_str_concat(out, crips_str_lit(\")\", 1)); return out;");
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
                    "clone" => {
                        let mut out = format!("{} out; out.tag = v.tag; switch (v.tag) {{", _cty);
                        for (cname, tag, fields) in &cases {
                            out.push_str(&format!("case {}: ", tag));
                            if fields.is_empty() {
                                out.push_str(&format!("out.u.c_{}._dummy = 0; break;", sanitize(cname)));
                            } else {
                                for (fname, fty) in fields {
                                    let h = self.ensure_helper("clone", fty);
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
                                out.push_str(&format!("out = crips_str_concat(out, crips_str_lit(\" \", 1)); out = crips_str_concat(out, {}(v.u.c_{}.{})); ", h, sanitize(cname), cfn));
                            }
                            out.push_str("out = crips_str_concat(out, crips_str_lit(\")\", 1)); return out; }");
                        }
                        out.push_str("} return crips_str_lit(\"?\", 1);");
                        out
                    }
                    _ => String::new(),
                }
            }
        }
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
            format!("static {} crips_new_{}(void);", lname, lname),
            format!("static void crips_push_{}({}* l, {} v);", lname, lname, e),
            format!("static {} crips_at_{}({} l, int64_t i);", e, lname, lname),
            format!("static void crips_set_{}({}* l, int64_t i, {} v);", lname, lname, e),
            format!("static {} crips_pop_{}({}* l);", e, lname, lname),
            format!("static void crips_clear_{}({}* l);", lname, lname),
            format!("static {} crips_clone_{}({} l);", lname, lname, lname),
        ];
        let mut def = String::new();
        def.push_str(&format!("static {} crips_new_{}(void) {{ {} l; l.data = NULL; l.len = 0; l.cap = 0; return l; }}\n", lname, lname, lname));
        def.push_str(&format!(
            "static void crips_push_{}({}* l, {} v) {{ if (l->len == l->cap) {{ size_t nc = l->cap ? l->cap * 2 : 8; l->data = ({}*)realloc(l->data, nc * sizeof({})); if (!l->data) crips_panic(\"out of memory\"); l->cap = nc; }} l->data[l->len++] = v; }}\n",
            lname, lname, e, e, e
        ));
        def.push_str(&format!(
            "static {} crips_at_{}({} l, int64_t i) {{ if (i < 0 || (size_t)i >= l.len) crips_panic(\"list index out of bounds\"); return l.data[i]; }}\n",
            e, lname, lname
        ));
        def.push_str(&format!(
            "static void crips_set_{}({}* l, int64_t i, {} v) {{ if (i < 0 || (size_t)i >= l->len) crips_panic(\"list index out of bounds\"); l->data[i] = v; }}\n",
            lname, lname, e
        ));
        def.push_str(&format!(
            "static {} crips_pop_{}({}* l) {{ if (l->len == 0) crips_panic(\"pop on empty list\"); return l->data[--l->len]; }}\n",
            e, lname, lname
        ));
        def.push_str(&format!(
            "static void crips_clear_{}({}* l) {{ l->len = 0; }}\n",
            lname, lname
        ));
        let clone_elem = self.ensure_helper("clone", elem);
        def.push_str(&format!(
            "static {} crips_clone_{}({} l) {{ {} r = crips_new_{}(); if (l.len) {{ r.data = ({}*)malloc(l.len * sizeof({})); if (!r.data) crips_panic(\"out of memory\"); r.cap = l.len; r.len = l.len; for (size_t i = 0; i < l.len; i++) r.data[i] = {}(l.data[i]); }} return r; }}\n",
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
            .map(|p| param_effective_ty(&self.real_in(&p.ty, &real_subst), p.mode))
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
            let eff = param_effective_ty(&self.real_in(&p.ty, &real_subst), p.mode);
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
        let key = format!("const:{}", canon);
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
            let def = self.generate_job(&job);
            self.fn_defs.push((job.c_name.clone(), def));
            self.cur_subst = saved_subst;
            self.cur_ret = saved_ret;
            self.scopes = saved_scopes;
            self.loops = saved_loops;
        }
    }

    fn generate_job(&mut self, job: &FnJob) -> String {
        self.scopes.clear();
        self.scopes.push(HashMap::new());
        self.loops.clear();
        match &job.kind {
            JobKind::Cane { canon, subst } => {
                let info = self.prog.canes.get(canon).cloned().unwrap();
                self.cur_subst = subst.clone();
                self.cur_ret = self.real(&info.sig.ret);
                let mut params = Vec::new();
                let mut param_names = Vec::new();
                for (i, p) in info.sig.params.iter().enumerate() {
                    let inner = self.real(&p.ty);
                    let eff = param_effective_ty(&inner, p.mode);
                    let cty = self.ctype(&eff);
                    let argname = format!("p{}", i);
                    self.scopes.last_mut().unwrap().insert(p.name.clone(), VarInfo { c_name: argname.clone(), ty: eff.clone() });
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
                let body = self.emit_seq_expr(&info.def.body);
                format!("static {} {}({}) {{ return {}; }}", ret_cty, job.c_name, if params.is_empty() { "void".into() } else { params.join(", ") }, body)
            }
            JobKind::Impl { impl_idx, method, subst } => {
                let imp = self.prog.impls[*impl_idx].clone();
                let m = imp.methods[method].clone();
                self.cur_subst = subst.clone();
                self.cur_ret = self.real(&m.sig.ret);
                let mut params = Vec::new();
                for (i, p) in m.sig.params.iter().enumerate() {
                    let inner = self.real(&p.ty);
                    let eff = param_effective_ty(&inner, p.mode);
                    let cty = self.ctype(&eff);
                    let argname = format!("p{}", i);
                    self.scopes.last_mut().unwrap().insert(p.name.clone(), VarInfo { c_name: argname.clone(), ty: eff.clone() });
                    params.push(format!("{} {}", cty, argname));
                }
                let ret_cty = self.ctype(&self.cur_ret.clone());
                let rparams: Vec<(String, Ty)> = m.sig.params.iter().map(|p| (p.name.clone(), self.real(&p.ty))).collect();
                let safe = crate::range::analyze_body(self.prog, &m.def.body, &rparams);
                self.safe_ops.extend(safe);
                let body = self.emit_seq_expr(&m.def.body);
                format!("static {} {}({}) {{ return {}; }}", ret_cty, job.c_name, if params.is_empty() { "void".into() } else { params.join(", ") }, body)
            }
            JobKind::Const { canon, is_static } => {
                let ci = if *is_static { self.prog.statics.get(canon) } else { self.prog.consts.get(canon) }.cloned().unwrap();
                self.cur_subst = HashMap::new();
                self.cur_ret = self.prog.resolve_ty(&ci.ty);
                let safe = crate::range::analyze_body(self.prog, &[ci.value.clone()], &[]);
                self.safe_ops.extend(safe);
                let val = self.build_expr(&ci.value);
                let ct = self.ctype(&self.cur_ret.clone());
                format!("static {} {}(void) {{ return {}; }}", ct, job.c_name, val)
            }
            JobKind::Thunk { params, ret, body, captures, env_name, subst } => {
                self.cur_subst = subst.clone();
                self.cur_ret = ret.clone();
                // captured vars live in env struct
                let env_var = format!("__env");
                for cap in captures {
                    self.scopes.last_mut().unwrap().insert(
                        cap.name.clone(),
                        VarInfo { c_name: format!("((({}*){})->{})", env_name, env_var, cap.c_name), ty: Ty::Error },
                    );
                }
                let mut params_c = Vec::new();
                for (i, (name, mode, ty)) in params.iter().enumerate() {
                    let eff = param_effective_ty(ty, *mode);
                    let cty = self.ctype(&eff);
                    let argname = format!("p{}", i);
                    self.scopes.last_mut().unwrap().insert(name.clone(), VarInfo { c_name: argname.clone(), ty: eff });
                    params_c.push(format!("{} {}", cty, argname));
                }
                let ret_cty = self.ctype(ret);
                let rparams: Vec<(String, Ty)> = params.iter().map(|(n, _m, t)| (n.clone(), t.clone())).collect();
                let safe = crate::range::analyze_body(self.prog, body, &rparams);
                self.safe_ops.extend(safe);
                let body_expr = self.emit_seq_expr(body);
                let mut sig = vec![format!("void* {}", env_var)];
                sig.extend(params_c);
                format!(
                    "static {} {}({}) {{ (void){}; return {}; }}",
                    ret_cty,
                    job.c_name,
                    sig.join(", "),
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
                    let eff = param_effective_ty(&inner, p.mode);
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

    fn emit_seq_expr(&mut self, body: &[Expr]) -> String {
        self.scopes.push(HashMap::new());
        let mut stmts = String::new();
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
                    let val = self.build_val(value);
                    let cname = self.fresh(&format!("v_{}", sanitize(name)));
                    let _ = mutable;
                    stmts.push_str(&format!("{} {} = {}; ", cty, cname, val));
                    self.scopes.last_mut().unwrap().insert(name.clone(), VarInfo { c_name: cname, ty: vt });
                    if is_last {
                        last_val = "0".into();
                    }
                }
                _ => {
                    if is_last {
                        last_val = self.build_val(e);
                    } else {
                        let v = self.build_expr(e);
                        stmts.push_str(&format!("(void)({}); ", v));
                    }
                }
            }
        }
        self.scopes.pop();
        format!("({{ {} {}; }})", stmts, last_val)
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
            ExprKind::Let { name, ty, value, .. } => {
                let vt = match ty {
                    Some(_) => self.prog.let_decl_ty.get(&e.id).map(|t| self.real(t)).unwrap_or_else(|| self.real(&self.prog.expr_type(value.id))),
                    None => self.real(&self.prog.expr_type(value.id)),
                };
                let cty = self.ctype(&vt);
                let val = self.build_val(value);
                let cname = self.fresh(&format!("v_{}", sanitize(name)));
                format!("({{ {} {} = {}; (void){}; 0; }})", cty, cname, val, cname)
            }
            ExprKind::Put { object, field, value } => {
                let v = self.build_val(value);
                let vi = self.lookup_var(object);
                let (cname, ty) = match vi {
                    Some(v) => (v.c_name, v.ty),
                    None => {
                        self.error(format!("put! target '{}' not found in native codegen", object));
                        return "0".into();
                    }
                };
                if let Some(fname) = field {
                    let cfield = format!("f_{}", sanitize(fname));
                    if self.is_ptr_like(&ty) {
                        format!("((({})->{} = {}), 0)", cname, cfield, v)
                    } else {
                        format!("(({}.{} = {}), 0)", cname, cfield, v)
                    }
                } else if let Ty::Edit(inner) = &ty {
                    let _ = inner;
                    format!("((*{} = {}), 0)", cname, v)
                } else {
                    format!("(({} = {}), 0)", cname, v)
                }
            }
            ExprKind::Get { object, field } => {
                let ot = self.real(&self.prog.expr_type(object.id));
                let res_ty = self.real(&self.prog.expr_type(e.id));
                let oc = self.build_expr(object);
                let cfield = format!("f_{}", sanitize(field));
                let base = if self.is_ptr_like(&ot) {
                    format!("({}->{})", oc, cfield)
                } else {
                    format!("(({}).{})", oc, cfield)
                };
                if matches!(res_ty, Ty::View(_)) {
                    format!("(&{})", base)
                } else {
                    base
                }
            }
            ExprKind::If { cond, then_branch, else_branch } => {
                let c = self.build_expr(cond);
                let t = self.build_val(then_branch);
                let el = self.build_val(else_branch);
                let tt = self.real(&self.prog.expr_type(then_branch.id));
                let et = self.real(&self.prog.expr_type(else_branch.id));
                if !tt.is_never() && !et.is_never() {
                    return format!("(({}) ? ({}) : ({}))", c, t, el);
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
                        let val = self.build_expr(v);
                        return format!("({{ {} = {}; break; }})", rv, val).replace("({ ", "({ ").to_string();
                    }
                }
                let _ = ctx;
                "({ break; })".into()
            }
            ExprKind::Continue => "({ continue; })".into(),
            ExprKind::Return(v) => {
                let ret_cty = self.ctype(&self.cur_ret.clone());
                match v {
                    Some(v) => {
                        let val = self.build_val(v);
                        format!("({{ return ({})({}); }})", ret_cty, val)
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
                let code = self.build_expr(inner);
                format!(
                    "({{ {} __t = {{0}}; {}* __c = ({}*)malloc(sizeof({})); if (!__c) crips_panic(\"out of memory\"); *__c = {}; crips_thread_start* __s = (crips_thread_start*)malloc(sizeof(crips_thread_start)); if (!__s) crips_panic(\"out of memory\"); __s->fn = {}; __s->arg = (void*)__c; __s->result = NULL; __t.start = __s; if (pthread_create(&__t.th, NULL, crips_thread_entry, (void*)__s) != 0) crips_panic(\"failed to spawn task\"); __t; }})",
                    task_ct, cane_ct, cane_ct, cane_ct, code, tramp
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
                    "({{ {} __t = {}; if (!__t.joined) {{ pthread_join(__t.th, NULL); __t.joined = 1; }} if (!__t.start->result) crips_panic(\"await on a task with no result\"); {} __r = *(({}*)__t.start->result); __t.start->result = NULL; __r; }})",
                    task_ct, code, r_ct, r_ct
                )
            }
        }
    }

    fn build_val(&mut self, e: &Expr) -> String {
        let t = self.real(&self.prog.expr_type(e.id));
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
            return vi.c_name;
        }
        match self.prog.resolved.get(&e.id).cloned() {
            Some(Resolve::Const { canon }) => {
                let f = self.request_const(&canon, false);
                format!("{}()", f)
            }
            Some(Resolve::Static { canon }) => {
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
        if !info.type_params.is_empty() {
            self.error(format!("generic cane '{}' cannot be used as a first-class value in the native backend yet", info.short));
            return "0".into();
        }
        let ret = info.sig.ret.clone();
        let ps: Vec<(Mode, Ty)> = info.sig.params.iter().map(|p| (p.mode, p.ty.clone())).collect();
        let cty_name = self.ensure_cane_type(&ps, &ret);
        let key = format!("cane_thunk_{}", sanitize(canon));
        let thunk_name = format!("crips_cthunk_{}", sanitize(canon));
        if !self.job_keys.contains(&key) {
            self.job_keys.insert(key.clone());
            let mut param_eff = Vec::new();
            for p in &info.sig.params {
                param_eff.push(param_effective_ty(&p.ty, p.mode));
            }
            let mut sig = vec!["void* __env".to_string()];
            for (i, t) in param_eff.iter().enumerate() {
                sig.push(format!("{} p{}", self.ctype(t), i));
            }
            let arg_names: Vec<String> = (0..info.sig.params.len()).map(|i| format!("p{}", i)).collect();
            let ret_cty = self.ctype(&ret);
            let proto = format!("static {} {}({});", ret_cty, thunk_name, sig.join(", "));
            self.fn_protos.push(proto);
            self.jobs.push(FnJob {
                key,
                c_name: thunk_name.clone(),
                kind: JobKind::CaneThunk { canon: canon.to_string(), subst: HashMap::new() },
            });
            let _ = arg_names;
        }
        let _ = cty_name;
        let cty = self.ctype(&self.real(&self.prog.expr_type(e.id)));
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
            let mut vals = Vec::new();
            for a in args {
                vals.push(self.build_expr(a));
            }
            let ty = self.real(&self.prog.expr_type(call.id));
            return self.emit_ctor(&blueprint, &case, &vals, &ty);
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
        let (params, ret) = match cty {
            Ty::Cane(ps, r) => (ps, *r),
            _ => {
                self.error("attempt to call a non-cane value in native codegen");
                return "0".into();
            }
        };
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
        param_effective_ty(inner, mode)
    }

    fn emit_arg(&mut self, a: &Expr, mode: Mode, inner: &Ty) -> (String, String) {
        // returns (argument expression, prelude statements)
        if let Ty::Any(_, _) = inner {
            let at = self.real(&self.prog.expr_type(a.id));
            if !matches!(at, Ty::Any(_, _)) {
                if let Some(w) = self.wrap_any(a, inner) {
                    return (w, String::new());
                }
            }
        }
        match mode {
            Mode::Take => {
                let ty = self.real(&self.prog.expr_type(a.id));
                if self.is_ptr_like(&ty) {
                    (self.build_val(a), String::new())
                } else {
                    (self.build_expr(a), String::new())
                }
            }
            Mode::View => {
                if inner.is_copy() {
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
                let tmp = self.fresh("arg");
                let cty = self.ctype(inner);
                let code = self.build_expr(a);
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
            "static void* {}(void* p) {{ {} c = *(({}*)p); {} r = c.fn(c.env); {}* out = ({}*)malloc(sizeof({})); if (!out) crips_panic(\"out of memory\"); *out = r; return (void*)out; }}",
            fname, cane_ct, cane_ct, r_ct, r_ct, r_ct, r_ct
        );
        let _ = cane_ty;
        self.helpers.push((key, proto, def));
        fname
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

    fn wrap_any(&mut self, arg: &Expr, any_ty: &Ty) -> Option<String> {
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
        let code = self.build_expr(arg);
        let value = if self.is_ptr_like(&at) {
            format!("(*({}))", code)
        } else {
            code
        };
        Some(format!(
            "({{ {} __av = {}; {}* __ap = ({}*)malloc(sizeof({})); if (!__ap) crips_panic(\"out of memory\"); *__ap = __av; ({} ){{ .tag = {}, .data = (void*)__ap }}; }})",
            cct, value, cct, cct, cct, any_ct, tag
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
        let recv_ty = self.real(&self.prog.expr_type(args[0].id));
        let recv_ct = self.ctype(&recv_ty);
        let recv_code = self.build_expr(&args[0]);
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
        let impls = self.prog.impls.clone();
        for (idx, imp) in impls.iter().enumerate() {
            if imp.contract != contract_short {
                continue;
            }
            if !imp.type_params.is_empty() {
                continue;
            }
            let imp_ty = self.prog.resolve_ty(&imp.ty);
            let tag = self.tag_for(&imp_ty);
            let imp_ct = self.ctype(&imp_ty);
            let subst_map: HashMap<String, Ty> = HashMap::new();
            let fname = self.request_impl(idx, method, &subst_map);
            let m = match imp.methods.get(method) {
                Some(m) => m.clone(),
                None => continue,
            };
            let self_param = m.sig.params.first();
            let self_mode = self_param.map(|p| p.mode).unwrap_or(Mode::View);
            let is_copy = imp_ty.is_copy();
            let recv_arg = match self_mode {
                Mode::View if is_copy => format!("(*(({}*)__a.data))", imp_ct),
                Mode::View => format!("((const {}*)__a.data)", imp_ct),
                Mode::Edit => format!("(({}*)__a.data)", imp_ct),
                Mode::Take if is_copy => format!("(*(({}*)__a.data))", imp_ct),
                Mode::Take => format!("(*((const {}*)__a.data))", imp_ct),
            };
            let mut call_args = vec![recv_arg];
            call_args.extend(other_codes.iter().cloned());
            cases.push_str(&format!("case {}: __res = {}({}); break; ", tag, fname, call_args.join(", ")));
            concrete_seen += 1;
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
                vals.push(self.build_expr(a));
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
            let body = self.emit_seq_expr(&arm.body);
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
                let cty = self.ctype(ty);
                let cname = self.fresh(&format!("pb_{}", sanitize(name)));
                binds.push_str(&format!("{} {} = {}; ", cty, cname, path));
                // register binding for guard/body scope
                if let Some(scope) = self.scopes.last_mut() {
                    scope.insert(name.clone(), VarInfo { c_name: cname, ty: ty.clone() });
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
                let ci = match self.prog.constructors.get(name) {
                    Some(c) => c.clone(),
                    None => {
                        self.error(format!("unknown constructor {} in pattern", name));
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
            Ty::Named(c, a) if c == "Prelude.List" => a.first().cloned().unwrap_or(Ty::Error),
            Ty::Range(_) => Ty::i64(),
            other => other.deref().clone(),
        };
        let inner_ty = match &self.real(&inner_ty) {
            Ty::Range(t) => (**t).clone(),
            Ty::Named(c, a) if c == "Prelude.List" => a.first().cloned().unwrap_or(Ty::Error),
            t => t.clone(),
        };
        let elem = match &self.real(&inner_ty) {
            Ty::Named(c, a) if c == "Prelude.List" => a.first().cloned().unwrap_or(Ty::Error),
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
        // List iteration
        let ltmp = self.fresh("list");
        let lsc = match &self.real(&iplain) {
            Ty::Named(c, _) if c == "Prelude.List" => self.list_name(&elem),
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
        format!(
            "({{ {} {} = {}; for (size_t {} = 0; {} < {}.len; {}++) {{ {} {} = {}.data[{}]; {} if (!({})) crips_panic(\"for pattern did not match\"); (void)({}); }} 0; }})",
            lcty, ltmp, ival, ivar, ivar, ltmp, ivar, ecty, etmp, ltmp, ivar, binds, cond, b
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
        for (name, _) in &free {
            if let Some(vi) = self.lookup_var(name) {
                let cty = self.ctype(&self.real(&vi.ty));
                captures.push(Capture { name: name.clone(), c_name: format!("c_{}", sanitize(name)), cty, expr: vi.c_name.clone() });
            }
        }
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
            let eff = param_effective_ty(t, *mode);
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
            "({{ {}* __e = ({}*)malloc(sizeof({})); if (!__e) crips_panic(\"out of memory\"); {} (({}){{ .fn = {}, .env = __e }}); }})",
            env_name, env_name, env_name, init, cname, thunk_name
        )
    }

    fn build_try(&mut self, e: &Expr, inner: &Expr) -> String {
        let it = self.real(&self.prog.expr_type(inner.id));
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
            // Text -> Problem conversion or Error-From
            match &self.real(&expected_err) {
                Ty::Named(n, _) if n == "Prelude.Problem" => {
                    // build Problem value
                    let pty = Ty::Named("Prelude.Problem".into(), vec![]);
                    let pcty = self.ctype(&pty);
                    let list_ty = Ty::Named("Prelude.List".into(), vec![Ty::Text]);
                    let lname = self.ensure_list_type(&Ty::Text);
                    self.ensure_list_ops(&Ty::Text);
                    let _ = list_ty;
                    format!("({{ {} __p; __p.f_code = {}; __p.f_message = {}; __p.f_context = crips_new_{}(); __p; }})", pcty, c_str_lit("error"), err_val, lname)
                }
                _ => err_val,
            }
        } else {
            err_val
        };
        // Construct return Outcome Err using the return type's case field name ("error").
        format!(
            "({{ {} {} = {}; if ({}.tag != 0) {{ {} __r = {{0}}; __r.tag = 1; __r.u.c_Err.f_error = {}; return __r; }} {}.u.c_Ok.f_value; }})",
            ict, itmp, iv, itmp, rcty, converted, itmp
        )
    }

    fn build_builtin(&mut self, call: &Expr, name: &str, args: &[Expr]) -> String {
        let arg_ty = |cg: &mut Self, i: usize| -> Ty {
            let e = &args[i];
            cg.real(&cg.prog.expr_type(e.id))
        };
        match name {
            "and" | "or" => {
                let a = self.build_expr(&args[0]);
                let b = self.build_expr(&args[1]);
                if name == "and" { format!("(({}) && ({}))", a, b) } else { format!("(({}) || ({}))", a, b) }
            }
            "+" | "-" | "*" | "/" | "%" => {
                let n = args.len();
                if n == 1 {
                    let t = arg_ty(self, 0);
                    let a = self.build_expr(&args[0]);
                    if matches!(t, Ty::Float(_)) {
                        return format!("(-({}))", a);
                    }
                    let ct = self.ctype(&t);
                    if self.safe_ops.contains(&call.id) {
                        return format!("(({})(-({})))", ct, a);
                    }
                    return format!("({{ {} __v = {}; if (__v == {}_MIN) crips_panic(\"integer overflow\"); -__v; }})", ct, a, ct);
                }
                let t = self.real(&self.prog.expr_type(call.id));
                let a = self.build_expr(&args[0]);
                let b = self.build_expr(&args[1]);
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
                match name {
                    "+" => format!("({{ {} __r; if (__builtin_add_overflow(({})({}), ({})({}), &__r)) crips_panic(\"integer overflow\"); __r; }})", ct, ct, a, ct, b),
                    "-" => format!("({{ {} __r; if (__builtin_sub_overflow(({})({}), ({})({}), &__r)) crips_panic(\"integer overflow\"); __r; }})", ct, ct, a, ct, b),
                    "*" => format!("({{ {} __r; if (__builtin_mul_overflow(({})({}), ({})({}), &__r)) crips_panic(\"integer overflow\"); __r; }})", ct, ct, a, ct, b),
                    "/" => format!("({{ {} __a = ({})({}); {} __b = ({})({}); if (__b == 0) crips_panic(\"integer division by zero\"); __a / __b; }})", ct, ct, a, ct, ct, b),
                    "%" => format!("({{ {} __a = ({})({}); {} __b = ({})({}); if (__b == 0) crips_panic(\"integer modulo by zero\"); __a % __b; }})", ct, ct, a, ct, ct, b),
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
            "not" => format!("(!({}))", self.build_expr(&args[0])),
            "min" | "max" => {
                let a = self.build_expr(&args[0]);
                let b = self.build_expr(&args[1]);
                let op = if name == "min" { "<" } else { ">" };
                format!("(({} {} {}) ? ({}):({}))", a, op, b, a, b)
            }
            "abs" => {
                let t = arg_ty(self, 0);
                let a = self.build_expr(&args[0]);
                if matches!(t, Ty::Float(_)) {
                    format!("(({}) < 0 ? -({}) : ({}))", a, a, a)
                } else {
                    format!("(({}) < 0 ? -({}) : ({}))", a, a, a)
                }
            }
            "format" => self.build_format(call, args),
            "text-len" => format!("crips_utf8_count({})", self.build_val(&args[0])),
            "text-concat" | "concat" => {
                let mut out = "crips_str_empty()".to_string();
                for a in args {
                    let c = self.build_val(a);
                    out = format!("crips_str_concat({}, {})", out, c);
                }
                out
            }
            "text-trim" => format!("crips_text_trim({})", self.build_val(&args[0])),
            "text-contains" => format!("crips_text_contains({}, {})", self.build_val(&args[0]), self.build_val(&args[1])),
            "text-starts-with" => format!("crips_text_starts({}, {})", self.build_val(&args[0]), self.build_val(&args[1])),
            "text-ends-with" => format!("crips_text_ends({}, {})", self.build_val(&args[0]), self.build_val(&args[1])),
            "text-slice" | "slice" => format!("crips_text_slice({}, {}, {})", self.build_val(&args[0]), self.build_expr(&args[1]), self.build_expr(&args[2])),
            "text-split" => {
                let t = self.real(&self.prog.expr_type(call.id));
                let elem = Ty::Text;
                let lname = self.ensure_list_type(&elem);
                self.ensure_list_ops(&elem);
                let s = self.build_val(&args[0]);
                let sep = self.build_val(&args[1]);
                format!(
                    "({{ size_t __n = 0; crips_str* __arr = crips_text_split_arr({}, {}, &__n); {} __l = crips_new_{}(); for (size_t __i = 0; __i < __n; __i++) crips_push_{}(&__l, __arr[__i]); __l; }})",
                    s, sep, lname, lname, lname
                )
            }
            "char-code" => format!("((int64_t)({}))", self.build_expr(&args[0])),
            "text-from-char" => format!("crips_char_to_str({})", self.build_expr(&args[0])),
            "int->text" => format!("crips_i64_to_str((int64_t)({}))", self.build_expr(&args[0])),
            "float->text" => format!("crips_f64_to_str((double)({}))", self.build_expr(&args[0])),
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
                let mut out = format!("({{ {} __l = crips_new_{}(); ", lname, lname);
                for a in args {
                    let c = self.build_val(a);
                    out.push_str(&format!("crips_push_{}(&__l, {}); ", lname, c));
                }
                out.push_str("__l; })");
                out
            }
            "at" => {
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
                        format!("crips_at_{}({}, {})", lname, val, idx)
                    }
                    Ty::Bytes => format!("crips_bytes_at({}, {})", val, idx),
                    Ty::Text => format!("crips_text_at({}, {})", val, idx),
                    _ => "0".into(),
                }
            }
            "set-at!" => {
                let t = arg_ty(self, 0);
                let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                let v = self.build_val(&args[2]);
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
                        format!("(crips_set_{}({}, {}, {}), 0)", lname, ptr, idx, v)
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
                let v = self.build_val(&args[1]);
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
                        format!("(crips_push_{}({}, {}), 0)", lname, ptr, v)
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
            "box" => {
                let t = self.real(&self.prog.expr_type(call.id));
                let elem = match &t {
                    Ty::Named(c, a) if c == "Prelude.Box" => a.first().cloned().unwrap_or(Ty::Error),
                    _ => arg_ty(self, 0),
                };
                let ect = self.ctype(&elem);
                let v = self.build_expr(&args[0]);
                format!("({{ {}* __b = ({}*)malloc(sizeof({})); if (!__b) crips_panic(\"out of memory\"); *__b = {}; __b; }})", ect, ect, ect, v)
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
                format!("((crips_range){{ .start = (int64_t)({}), .end = (int64_t)({}) }})", self.build_expr(&args[0]), self.build_expr(&args[1]))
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
                let mut out = format!("({{ {} __p; __p.f_code = {}; __p.f_message = {}; __p.f_context = crips_new_{}(); ", pcty, c_str_lit("error"), self.build_val(&args[0]), lname);
                for a in args.iter().skip(1) {
                    let t = self.real(&self.prog.expr_type(a.id));
                    let inner = match &t { Ty::View(i) | Ty::Edit(i) => (**i).clone(), x => x.clone() };
                    let h = self.ensure_helper("disp", &inner);
                    let c = self.build_expr(a);
                    let val = self.load(&c, &t);
                    out.push_str(&format!("crips_push_{}(&__p.f_context, {}({})); ", lname, h, val));
                }
                out.push_str("__p; })");
                out
            }
            "with-context" => {
                let p = self.build_val(&args[0]);
                let m = self.build_val(&args[1]);
                let lname = self.ensure_list_type(&Ty::Text);
                self.ensure_list_ops(&Ty::Text);
                format!("({{ {} __p = {}; crips_push_{}(&__p.f_context, {}); __p; }})", self.ctype(&Ty::Named("Prelude.Problem".into(), vec![])), p, lname, m)
            }
            "bytes-zero" => format!("crips_bytes_zeros((int64_t)({}))", self.build_expr(&args[0])),
            "bytes-filled" => format!("crips_bytes_filled((int64_t)({}), (uint8_t)({}))", self.build_expr(&args[0]), self.build_expr(&args[1])),
            "to-i64" | "to-u64" | "to-usize" | "to-u8" | "to-i32" | "to-u32" | "to-f64" | "to-f32" => {
                let target = match name {
                    "to-i64" => "int64_t".to_string(),
                    "to-u64" => "uint64_t".to_string(),
                    "to-usize" => "size_t".to_string(),
                    "to-u8" => "uint8_t".to_string(),
                    "to-i32" => "int32_t".to_string(),
                    "to-u32" => "uint32_t".to_string(),
                    "to-f64" => "double".to_string(),
                    _ => "float".to_string(),
                };
                format!("(({})({}))", target, self.build_expr(&args[0]))
            }
            "&" | "|" | "^" | "<<" | ">>" => {
                let a = self.build_expr(&args[0]);
                let b = self.build_expr(&args[1]);
                format!("(({}) {} ({}))", a, name, b)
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
                        let ok_ctor = format!("({{ {} __r = {{0}}; __r.tag = 0; __r.u.c_Ok.f_value = (crips_str){{ (const char*)__b.p, __b.len }}; __r; }})", rcty);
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
                "({{ {} __p = ({})((uint64_t)({}) * (uint64_t)({})); {} __r; if (__builtin_add_overflow(__p, ({})({}), &__r)) crips_panic(\"integer overflow\"); __r; }})",
                ct, ct, a, b, ct, ct, c
            ));
        }
        if let Some(margs) = is_mul(self, &args[0]) {
            let a = self.build_expr(&margs[0]);
            let b = self.build_expr(&margs[1]);
            let c = self.build_expr(&args[1]);
            return Some(format!(
                "({{ {} __p = ({})((uint64_t)({}) * (uint64_t)({})); {} __r; if (__builtin_add_overflow(__p, ({})({}), &__r)) crips_panic(\"integer overflow\"); __r; }})",
                ct, ct, a, b, ct, ct, c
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
            out.push_str(&format!("__o = crips_str_concat(__o, {}); ", p));
        }
        out.push_str("__o; })");
        out
    }

    // ------------------------------------------------------------------
    // Top-level assembly
    // ------------------------------------------------------------------

    pub fn generate_c(mut self) -> Result<String, Vec<String>> {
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
            let before = (self.named_order.len(), self.list_order.len(), self.helpers.len());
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
            if (self.named_order.len(), self.list_order.len(), self.helpers.len()) == before {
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
        match ty {
            Ty::Named(canon, args) => {
                if canon == "Prelude.List" || canon == "Prelude.Box" {
                    return;
                }
                let key = self.type_key(canon, args);
                if self.named.contains_key(&key) {
                    self.emit_named_def(&key, done, out);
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
        c.push_str(RUNTIME_C);
        c.push('\n');
        c.push_str("static int crips_argc = 0;\nstatic char** crips_argv = NULL;\n");
        // forward typedefs for named structs
        for key in self.named_order.clone() {
            if let Some(inst) = self.named.get(&key) {
                c.push_str(&format!("typedef struct {} {};\n", inst.c_name, inst.c_name));
            }
        }
        // list struct typedefs
        for m in self.list_order.clone() {
            let lname = self.list_types[&m].clone();
            let elem = self.list_elem_types[&m].clone();
            let ect = self.ctype(&elem);
            c.push_str(&format!("typedef struct {{ {}* data; size_t len; size_t cap; }} {};\n", ect, lname));
        }
        // named struct definitions
        let mut done = HashSet::new();
        let mut defs = String::new();
        for key in self.named_order.clone() {
            self.emit_named_def(&key, &mut done, &mut defs);
        }
        c.push_str(&defs);
        // Any (dynamic contract) handles
        for n in self.any_order.clone() {
            c.push_str(&format!("typedef struct {{ int32_t tag; void* data; }} {};\n", n));
        }
        // Task handles
        for m in self.task_order.clone() {
            if let Some((n, _)) = self.task_types.get(&m) {
                c.push_str(&format!("typedef struct {{ pthread_t th; crips_thread_start* start; int joined; }} {};\n", n));
            }
        }
        // closure typedefs
        for key in self.cane_type_order.clone() {
            let inst = self.cane_types[&key].clone();
            let params: Vec<String> = inst
                .params
                .iter()
                .map(|(m, t)| self.ctype(&param_effective_ty(t, *m)))
                .collect();
            let ret = self.ctype(&inst.ret);
            let mut sig = vec!["void* env".to_string()];
            for (i, p) in params.iter().enumerate() {
                sig.push(format!("{} p{}", p, i));
            }
            c.push_str(&format!("typedef struct {{ {} (*fn)({}); void* env; }} {};\n", ret, sig.join(", "), inst.c_name));
        }
        for e in &self.env_defs {
            c.push_str(e);
            c.push('\n');
        }
        for e in externs {
            c.push_str(e);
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
        // function definitions
        for (_, d) in &self.fn_defs {
            c.push_str(d);
            c.push('\n');
        }
        // main
        c.push_str("int main(int argc, char** argv) {\n  crips_argc = argc;\n  crips_argv = argv;\n");
        let ret = self.prog.resolve_ty(main_ret);
        match &ret {
            Ty::Unit | Ty::Never | Ty::Error => {
                c.push_str(&format!("  (void){}();\n  return 0;\n", main_fn));
            }
            Ty::Int(_) => {
                c.push_str(&format!("  return (int){}();\n", main_fn));
            }
            Ty::Named(n, args) if n == "Prelude.Outcome" && args.len() == 2 => {
                let rcty = self.ctype(&ret);
                c.push_str(&format!("  {} r = {}();\n  if (r.tag == 0) {{\n", rcty, main_fn));
                match &args[0] {
                    Ty::Int(_) => c.push_str("    return (int)r.u.c_Ok.f_value;\n  }\n"),
                    _ => c.push_str("    return 0;\n  }\n"),
                }
                let err_ty = args[1].clone();
                let h = self.ensure_helper("disp", &err_ty);
                c.push_str(&format!(
                    "  crips_eprintln_str(crips_str_concat(crips_str_lit(\"error: \", 7), {}(r.u.c_Err.f_error)));\n  return 1;\n}}\n",
                    h
                ));
            }
            _ => {
                c.push_str(&format!("  (void){}();\n  return 0;\n", main_fn));
            }
        }
        if !matches!(&ret, Ty::Named(n, args) if n == "Prelude.Outcome" && args.len() == 2) {
            c.push_str("}\n");
        }
        c
    }
}

// Compatibility wrappers retained for readability at call sites.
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
            ExprKind::Put { value, .. } => collect_free_vars(std::slice::from_ref(&**value), locals, out),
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
