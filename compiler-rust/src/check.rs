//! Type checker, contract solver, exhaustiveness checker and definition registry.

use crate::ast::*;
use crate::sexpr::Span;
use crate::ty::*;
use std::collections::{HashMap, HashSet};

pub const PRELUDE_SRC: &str = include_str!("../../lib/Prelude.crips");

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetItem {
    Blueprint(String),
    Cane(String),
    Contract(String),
    Const(String),
    Static(String),
    Extern(String),
}

#[derive(Clone, Debug)]
pub struct SetInfo {
    pub name: String,
    pub exports: HashSet<String>,
    pub items: HashMap<String, SetItem>,
}

#[derive(Clone, Debug)]
pub struct ConstInfo {
    pub canon: String,
    pub name: String,
    pub set: String,
    pub ty: Ty,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TryConversion {
    pub impl_idx: Option<usize>,
    pub subst: HashMap<String, Ty>,
    pub source: Ty,
    pub target: Ty,
}

#[derive(Clone, Debug)]
pub struct TestInfo {
    pub file: String,
    pub set: String,
    pub name: String,
    pub body: Vec<Expr>,
}

#[derive(Clone, Debug)]
pub struct ConstructorInfo {
    pub bp_canon: String,
    pub bp_short: String,
    pub case: Option<String>,
    pub tag: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsmOperandKind {
    Out,
    In,
    InOut,
}

#[derive(Clone, Debug)]
pub struct AsmOperand {
    pub kind: AsmOperandKind,
    pub constraint: String,
    pub expr: Expr,
    pub span: Span,
    pub operand_index: usize,
}

#[derive(Clone, Debug)]
pub struct AsmInfo {
    pub template: String,
    pub operands: Vec<AsmOperand>,
    pub clobbers: Vec<String>,
    pub num_operands: usize,
}

#[derive(Clone, Debug)]
pub struct FileCtx {
    pub file_idx: usize,
    pub file: String,
    pub set: String,
    pub namespaces: HashMap<String, String>,
    pub imports: HashMap<String, (String, String)>,
}

#[derive(Clone, Debug)]
pub struct ProgramInfo {
    pub files: Vec<FileAst>,
    pub prelude_file_idx: usize,
    pub sets: HashMap<String, SetInfo>,
    pub contexts: Vec<FileCtx>,
    pub blueprints: HashMap<String, BlueprintInfo>,
    pub bp_by_short: HashMap<String, String>,
    pub canes: HashMap<String, CaneInfo>,
    pub contracts: HashMap<String, ContractInfo>,
    pub contract_by_short: HashMap<String, String>,
    pub impls: Vec<ImplInfo>,
    pub consts: HashMap<String, ConstInfo>,
    pub statics: HashMap<String, ConstInfo>,
    pub decl_eval_order: Vec<(String, bool)>,
    pub static_init_order: Vec<String>,
    pub tests: Vec<TestInfo>,
    pub constructors: HashMap<String, Vec<ConstructorInfo>>,
    pub asm_calls: HashMap<u32, AsmInfo>,
    pub expr_ty: HashMap<u32, Ty>,
    pub resolved: HashMap<u32, Resolve>,
    pub call_modes: HashMap<u32, Vec<Mode>>,
    pub call_impls: HashMap<u32, usize>,
    pub call_substs: HashMap<u32, HashMap<String, Ty>>,
    pub try_conversions: HashMap<u32, TryConversion>,
    pub let_decl_ty: HashMap<u32, Ty>,
    pub let_decl_ids: HashMap<u32, u32>,
    pub put_decl_ids: HashMap<u32, u32>,
    pub diagnostics: Vec<Diagnostic>,
    pub regions: HashMap<String, Vec<usize>>,
    pub final_subs: Vec<Option<Ty>>,
    pub entry: Option<String>,
    pub file_of_set: HashMap<String, usize>,
}

impl ProgramInfo {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.level == Level::Error)
    }

    pub fn resolve_ty(&self, t: &Ty) -> Ty {
        match t {
            Ty::Var(v) => {
                if let Some(Some(b)) = self.final_subs.get(*v as usize) {
                    self.resolve_ty(b)
                } else {
                    t.clone()
                }
            }
            Ty::Named(n, args) => Ty::Named(n.clone(), args.iter().map(|a| self.resolve_ty(a)).collect()),
            Ty::Assoc { contract, self_ty, name } => {
                let st = self.resolve_ty(self_ty);
                for imp in &self.impls {
                    if imp.contract_canon != *contract {
                        continue;
                    }
                    let binding = match imp.associated.get(name) {
                        Some(b) => b.clone(),
                        None => continue,
                    };
                    let mut m = HashMap::new();
                    if match_impl_ty(&imp.ty, &st, &mut m) {
                        return self.resolve_ty(&subst_ty(&binding, &m));
                    }
                }
                Ty::Assoc {
                    contract: contract.clone(),
                    self_ty: Box::new(st),
                    name: name.clone(),
                }
            }
            Ty::View(t) => Ty::View(Box::new(self.resolve_ty(t))),
            Ty::Edit(t) => Ty::Edit(Box::new(self.resolve_ty(t))),
            Ty::Any(c, args) => Ty::Any(c.clone(), args.iter().map(|a| self.resolve_ty(a)).collect()),
            Ty::Task(t) => Ty::Task(Box::new(self.resolve_ty(t))),
            Ty::Range(t) => Ty::Range(Box::new(self.resolve_ty(t))),
            Ty::Cane(ps, r) => Ty::Cane(
                ps.iter().map(|(m, t)| (*m, self.resolve_ty(t))).collect(),
                Box::new(self.resolve_ty(r)),
            ),
            _ => t.clone(),
        }
    }

    pub fn expr_type(&self, id: u32) -> Ty {
        self.expr_ty.get(&id).map(|t| self.resolve_ty(t)).unwrap_or(Ty::Error)
    }

    pub fn find_cane_by_name(&self, name: &str) -> Option<&CaneInfo> {
        if let Some(c) = self.canes.get(name) {
            return Some(c);
        }
        self.canes.values().find(|c| c.canon == name)
    }

    pub fn main_cane(&self) -> Option<&CaneInfo> {
        if let Some(e) = &self.entry {
            return self.canes.get(e);
        }
        self.canes.values().find(|c| c.short == "main" && c.set == "Main")
            .or_else(|| self.canes.values().find(|c| c.short == "main"))
    }

    pub fn find_impl(&self, contract_short: &str, ty: &Ty) -> Option<&ImplInfo> {
        self.impls.iter().find(|imp| {
            if imp.contract != contract_short {
                return false;
            }
            let mut map = HashMap::new();
            match_impl_ty(&imp.ty, ty, &mut map)
        })
    }

    pub fn constructor_candidates(&self, name: &str) -> Vec<ConstructorInfo> {
        self.constructors.get(name).cloned().unwrap_or_default()
    }

    pub fn find_constructor_for_bp(&self, name: &str, bp_canon: Option<&str>) -> Option<ConstructorInfo> {
        let cands = self.constructors.get(name)?.clone();
        if let Some(bp) = bp_canon {
            if let Some(c) = cands.iter().find(|c| c.bp_canon == bp) {
                return Some(c.clone());
            }
        }
        if cands.len() == 1 {
            return Some(cands[0].clone());
        }
        None
    }

    pub fn constructor_by_bp_case(&self, bp_canon: &str, case: &str) -> Option<ConstructorInfo> {
        self.constructors
            .values()
            .flatten()
            .find(|c| c.bp_canon == bp_canon && (c.case.as_deref() == Some(case) || c.bp_short == case))
            .cloned()
    }
}

/// Match an impl head type (which may contain Gen placeholders) against a concrete type.
pub fn container_args(ty: &Ty, short: &str) -> Option<Vec<Ty>> {
    let t = ty.deref();
    if let Ty::Named(c, a) = t {
        if c == &format!("Prelude.{}", short) {
            return Some(a.clone());
        }
    }
    None
}

pub fn container_inner(ty: &Ty, short: &str) -> Option<Ty> {
    let t = ty.deref();
    if let Ty::Named(c, a) = t {
        if c == &format!("Prelude.{}", short) {
            return Some(a.first().cloned().unwrap_or(Ty::Error));
        }
    }
    None
}

pub fn raw_ptr_inner(ty: &Ty) -> Option<Ty> {
    let t = ty.deref();
    if let Ty::Named(c, a) = t {
        if c == "Prelude.RawPtr" {
            return Some(a.first().cloned().unwrap_or(Ty::Unit));
        }
    }
    None
}

pub fn match_impl_ty(pattern: &Ty, concrete: &Ty, map: &mut HashMap<String, Ty>) -> bool {
    match pattern {
        Ty::Gen(g) => {
            if let Some(existing) = map.get(g) {
                existing == concrete
            } else {
                map.insert(g.clone(), concrete.clone());
                true
            }
        }
        Ty::Named(a, pa) => match concrete {
            Ty::Named(b, ca) if a == b && pa.len() == ca.len() => {
                pa.iter().zip(ca.iter()).all(|(p, c)| match_impl_ty(p, c, map))
            }
            _ => false,
        },
        Ty::View(t) => match concrete {
            Ty::View(c) => match_impl_ty(t, c, map),
            _ => false,
        },
        Ty::Edit(t) => match concrete {
            Ty::Edit(c) => match_impl_ty(t, c, map),
            _ => false,
        },
        Ty::Any(c, pa) => match concrete {
            Ty::Any(d, ca) if c == d && pa.len() == ca.len() => {
                pa.iter().zip(ca.iter()).all(|(p, c)| match_impl_ty(p, c, map))
            }
            _ => false,
        },
        Ty::Task(t) => match concrete {
            Ty::Task(c) => match_impl_ty(t, c, map),
            _ => false,
        },
        Ty::Range(t) => match concrete {
            Ty::Range(c) => match_impl_ty(t, c, map),
            _ => false,
        },
        _ => pattern == concrete,
    }
}

#[derive(Clone, Debug)]
struct LocalBinding {
    ty: Ty,
    mutable: bool,
    is_param: bool,
    mode: Mode,
    decl_id: u32,
}

pub struct Checker {
    prog: ProgramInfo,
    subs: Vec<Option<Ty>>,
    next_decl: u32,
    scopes: Vec<HashMap<String, LocalBinding>>,
    cur_file_idx: usize,
    cur_cane_ret: Option<Ty>,
    cur_wheres: Vec<BoundInfo>,
    cur_type_params: Vec<String>,
    cur_self_ty: Option<Ty>,
    cur_contract_canon: Option<String>,
    cur_impl_assoc: HashMap<String, Ty>,
    expected_type: Option<Ty>,
    unsafe_depth: u32,
    loop_stack: Vec<Ty>,
    break_types: Vec<Vec<Ty>>,
    in_generic_body: bool,
    pending_defaults: Vec<(u32, Ty)>,
    pending_array_lens: Vec<(u32, Span)>,
    released_guards: HashSet<u32>,
}

fn is_builtin_name(name: &str) -> bool {
    matches!(
        name,
        "+" | "-" | "*" | "/" | "%" | "<" | "<=" | ">" | ">=" | "==" | "!=" | "and" | "or" | "not"
            | "min" | "max" | "abs" | "format" | "text-len" | "text-concat" | "text-slice"
            | "text-split" | "text-contains" | "text-starts-with" | "text-ends-with" | "text-trim"
            | "char-code" | "text-from-char" | "int->text" | "float->text" | "parse-int"
            | "parse-float" | "print" | "println" | "eprintln" | "read-file" | "write-file"
            | "args" | "len" | "empty?" | "list" | "at" | "set-at!" | "push!" | "pop!" | "clear!"
            | "array" | "Array" | "array-new" | "array-filled" | "array-len" | "array-at" | "array-set-at!" | "array-is-empty?"
            | "box" | "clone" | "range" | "panic" | "assert" | "problem" | "with-context"
            | "debug" | "concat" | "slice" | "bytes-zero" | "bytes-filled" | "to-i8" | "to-i16" | "to-i64"
            | "to-isize" | "to-u8" | "to-u16" | "to-u32" | "to-u64" | "to-usize" | "to-f64" | "to-f32"
            | "to-i32" | "to-char" | "to-bool" | "&" | "|" | "^" | "<<"
            | ">>" | "text-concat-many" | "read-text!" | "write-text!" | "system"
            | "ptr-null" | "ptr-from-int" | "ptr-to-int" | "ptr-add" | "ptr-sub" | "ptr-offset"
            | "ptr-diff" | "ptr-eq?" | "ptr-read" | "ptr-write!" | "ptr-copy!" | "ptr-addr" | "ptr-cast"
            | "alloc" | "dealloc" | "realloc"
            | "unchecked-add" | "unchecked-sub" | "unchecked-mul" | "unchecked-div" | "unchecked-rem"
            | "unchecked-neg" | "unchecked-at" | "unchecked-set-at!"
            | "unchecked-i8" | "unchecked-i16" | "unchecked-i32" | "unchecked-i64"
            | "unchecked-u8" | "unchecked-u16" | "unchecked-u32" | "unchecked-u64"
            | "unchecked-isize" | "unchecked-usize" | "unchecked-f32" | "unchecked-f64"
            | "unchecked-char" | "unchecked-bool"
            | "asm" | "popcount" | "clz" | "ctz" | "byte-swap" | "fence"
            | "Rc" | "Arc" | "Cell" | "RefCell" | "Arena" | "Box"
            | "rc-new" | "rc-clone" | "rc-get" | "rc-strong-count" | "rc-weak-count" | "rc-downgrade" | "rc-upgrade"
            | "arc-new" | "arc-clone" | "arc-get" | "arc-strong-count" | "arc-weak-count" | "arc-downgrade" | "arc-upgrade"
            | "weak-strong-count" | "weak-weak-count"
            | "cell-new" | "cell-get" | "cell-set!"
            | "refcell-new" | "refcell-get" | "refcell-set!"
            | "refcell-borrow-read!" | "refcell-borrow-write!"
            | "refcell-release-read!" | "refcell-release-write!"
            | "arena-new" | "arena-push!" | "arena-get" | "arena-set!" | "arena-len" | "arena-clear!"
            | "Map" | "Set" | "Deque" | "HashMap" | "OrderedMap" | "HashSet" | "OrderedSet"
            | "map-new" | "hash-map-new" | "ordered-map-new" | "map-put!" | "map-get" | "map-get-or" | "map-contains?" | "map-remove!"
            | "map-len" | "map-clear!" | "map-key-at" | "map-value-at"
            | "set-new" | "hash-set-new" | "ordered-set-new" | "set-insert!" | "set-contains?" | "set-remove!" | "set-len" | "set-clear!" | "set-at"
            | "deque-new" | "deque-push-back!" | "deque-push-front!" | "deque-pop-back" | "deque-pop-front"
            | "deque-peek-back" | "deque-peek-front" | "deque-len" | "deque-clear!" | "deque-at" | "deque-is-empty?"
            | "Mutex" | "RwLock" | "MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard"
            | "mutex-guard-get" | "mutex-guard-set!"
            | "rwlock-read-guard-get" | "rwlock-write-guard-get" | "rwlock-write-guard-set!"
            | "mutex-lock" | "mutex-try-lock" | "mutex-with"
            | "rwlock-read-lock" | "rwlock-read-try-lock" | "rwlock-read-with"
            | "rwlock-write-lock" | "rwlock-write-try-lock" | "rwlock-write-with"
            | "mutex-new" | "rwlock-new" | "guard-release!"
            | "__token-new" | "__token-cancel!" | "__token-cancelled?"
            | "current-token" | "task-token" | "task-cancel!" | "task-cancel" | "await-checked"
            | "F32x4" | "F64x2" | "I32x4" | "I64x2" | "U8x16" | "Vec4f" | "Vec2d" | "Vec4i"
            | "F32x8" | "F64x4" | "I32x8" | "I64x4" | "U8x32"
            | "splat-f32x4" | "splat-f64x2" | "splat-i32x4" | "splat-i64x2" | "splat-u8x16"
            | "splat-f32x8" | "splat-f64x4" | "splat-i32x8" | "splat-i64x4" | "splat-u8x32"
            | "simd-add" | "simd-sub" | "simd-mul" | "simd-div" | "simd-neg" | "simd-sqrt"
            | "simd-abs" | "simd-min" | "simd-max" | "simd-fma" | "simd-lane" | "simd-set-lane"
            | "simd-reduce-add" | "simd-dot"
    )
}

fn unsafe_builtin(name: &str) -> bool {
    matches!(
        name,
        "ptr-null" | "ptr-from-int" | "ptr-to-int" | "ptr-add" | "ptr-sub" | "ptr-offset"
            | "ptr-diff" | "ptr-eq?" | "ptr-read" | "ptr-write!" | "ptr-copy!" | "ptr-addr" | "ptr-cast"
            | "alloc" | "dealloc" | "realloc"
            | "unchecked-add" | "unchecked-sub" | "unchecked-mul" | "unchecked-div" | "unchecked-rem"
            | "unchecked-neg" | "unchecked-at" | "unchecked-set-at!"
            | "unchecked-i8" | "unchecked-i16" | "unchecked-i32" | "unchecked-i64"
            | "unchecked-u8" | "unchecked-u16" | "unchecked-u32" | "unchecked-u64"
            | "unchecked-isize" | "unchecked-usize" | "unchecked-f32" | "unchecked-f64"
            | "unchecked-char" | "unchecked-bool"
            | "asm" | "popcount" | "clz" | "ctz" | "byte-swap" | "fence"
    )
}

fn array_type_len(te: &TypeExpr) -> Option<usize> {
    if let TypeExpr::Named(s, args) = te {
        if args.is_empty() && !s.starts_with('-') {
            return s.parse::<usize>().ok();
        }
    }
    None
}

fn canonical_container_name(n: &str) -> &'static str {
    match n {
        "List" | "Vec" => "List",
        "Box" => "Box",
        "Map" | "HashMap" | "OrderedMap" => "Map",
        "Set" | "HashSet" | "OrderedSet" => "Set",
        "Array" => "Array",
        "Rc" => "Rc",
        "Arc" => "Arc",
        "Weak" => "Weak",
        "Cell" => "Cell",
        "RefCell" => "RefCell",
        "Mutex" => "Mutex",
        "RwLock" => "RwLock",
        "MutexGuard" => "MutexGuard",
        "RwLockReadGuard" => "RwLockReadGuard",
        "RwLockWriteGuard" => "RwLockWriteGuard",
        "Arena" => "Arena",
        "Deque" => "Deque",
        "RawPtr" | "Ptr" => "RawPtr",
        _ => "List",
    }
}

fn asm_scalar_ty(ty: &Ty) -> bool {
    match ty {
        Ty::Bool
        | Ty::Char
        | Ty::Int(_)
        | Ty::Float(_)
        | Ty::Error
        | Ty::Never
        | Ty::Var(_)
        | Ty::Gen(_) => true,
        Ty::Named(c, _) => c == "Prelude.RawPtr",
        _ => false,
    }
}

fn asm_place_key(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Var(name) => Some(name.clone()),
        ExprKind::Get { object, field } => {
            let mut key = asm_place_key(object)?;
            key.push('.');
            key.push_str(field);
            Some(key)
        }
        _ => None,
    }
}

pub fn asm_constraint_is_pure_memory(s: &str) -> bool {
    let base = s.trim_start_matches(|c| c == '=' || c == '+' || c == '&');
    !base.is_empty() && base.chars().all(|c| c == 'm' || c == 'o')
}

fn asm_matching_constraint(s: &str) -> Option<usize> {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
        s.parse::<usize>().ok()
    } else {
        None
    }
}

fn validate_asm_constraint(kind: AsmOperandKind, s: &str) -> Result<(), String> {
    let label = match kind {
        AsmOperandKind::Out => "out",
        AsmOperandKind::In => "input",
        AsmOperandKind::InOut => "in-out",
    };
    if s.is_empty() {
        return Err(format!("asm {} constraint must not be empty", label));
    }
    let bytes = s.as_bytes();
    if bytes.iter().any(|b| !(33..=126).contains(b) || *b == b'"' || *b == b'\\') {
        return Err(format!("asm {} constraint '{}' contains invalid whitespace or characters", label, s));
    }
    match kind {
        AsmOperandKind::Out => {
            if !s.starts_with('=') {
                if s.starts_with('+') {
                    return Err("asm out constraint must start with '=' (use in-out for '+')".into());
                }
                return Err(format!("asm out constraint '{}' must start with '='", s));
            }
            let rest = &s[1..];
            if rest.is_empty() {
                return Err("asm out constraint must name a register, memory, or immediate constraint after '='".into());
            }
            if rest.starts_with('=') || rest.starts_with('+') {
                return Err(format!("asm out constraint '{}' has a duplicate output prefix", s));
            }
            let base = rest.strip_prefix('&').unwrap_or(rest);
            if base.is_empty() {
                return Err(format!("asm out constraint '{}' needs a constraint after '&'", s));
            }
        }
        AsmOperandKind::InOut => {
            if !s.starts_with('+') {
                if s.starts_with('=') {
                    return Err("asm in-out constraint must start with '+' (use out for '=')".into());
                }
                return Err(format!("asm in-out constraint '{}' must start with '+'", s));
            }
            let rest = &s[1..];
            if rest.is_empty() {
                return Err("asm in-out constraint must name a register or memory constraint after '+'".into());
            }
            if rest.starts_with('=') || rest.starts_with('+') {
                return Err(format!("asm in-out constraint '{}' has a duplicate output prefix", s));
            }
            let base = rest.strip_prefix('&').unwrap_or(rest);
            if base.is_empty() {
                return Err(format!("asm in-out constraint '{}' needs a constraint after '&'", s));
            }
        }
        AsmOperandKind::In => {
            if s.starts_with('=') {
                return Err("asm input constraint must not start with '='; use an out operand".into());
            }
            if s.starts_with('+') {
                return Err("asm input constraint must not start with '+'; use an in-out operand".into());
            }
            if s.starts_with('&') {
                return Err("asm early-clobber '&' is not valid on an input constraint".into());
            }
        }
    }
    Ok(())
}

fn validate_asm_clobber(s: &str) -> Result<(), String> {
    if s.is_empty() {
        return Err("asm clobber name must not be empty".into());
    }
    if s.bytes().any(|b| !(33..=126).contains(&b) || b == b'"' || b == b'\\') {
        return Err(format!("asm clobber '{}' contains invalid whitespace or characters", s));
    }
    Ok(())
}

fn validate_asm_template(template: &str, num_operands: usize) -> Result<(), String> {
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            i += 1;
            continue;
        }
        i += 1;
        if i >= bytes.len() {
            return Err("asm template ends with '%'; use '%%' for a literal '%'".into());
        }
        if bytes[i] == b'%' {
            i += 1;
            continue;
        }
        if bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        if i >= bytes.len() || !bytes[i].is_ascii_digit() {
            return Err("asm template has an invalid '%' escape; use %0, %1, ... for operands or '%%' for a literal '%'".into());
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let digits = std::str::from_utf8(&bytes[start..i]).unwrap_or("");
        let idx = digits.parse::<usize>().unwrap_or(usize::MAX);
        if idx >= num_operands {
            return Err(format!(
                "asm template references operand %{} but only {} operand(s) are declared",
                digits, num_operands
            ));
        }
    }
    Ok(())
}

impl Checker {
    pub fn new(files: Vec<FileAst>) -> Self {
        let prog = ProgramInfo {
            files,
            prelude_file_idx: 0,
            sets: HashMap::new(),
            contexts: Vec::new(),
            blueprints: HashMap::new(),
            bp_by_short: HashMap::new(),
            canes: HashMap::new(),
            contracts: HashMap::new(),
            contract_by_short: HashMap::new(),
            impls: Vec::new(),
            consts: HashMap::new(),
            statics: HashMap::new(),
            decl_eval_order: Vec::new(),
            static_init_order: Vec::new(),
            tests: Vec::new(),
            constructors: HashMap::new(),
            asm_calls: HashMap::new(),
            expr_ty: HashMap::new(),
            resolved: HashMap::new(),
            call_modes: HashMap::new(),
            call_impls: HashMap::new(),
            call_substs: HashMap::new(),
            try_conversions: HashMap::new(),
            let_decl_ty: HashMap::new(),
            let_decl_ids: HashMap::new(),
            put_decl_ids: HashMap::new(),
            diagnostics: Vec::new(),
            regions: HashMap::new(),
            final_subs: Vec::new(),
            entry: None,
            file_of_set: HashMap::new(),
        };
        Checker {
            prog,
            subs: Vec::new(),
            next_decl: 1,
            scopes: Vec::new(),
            cur_file_idx: 0,
            cur_cane_ret: None,
            cur_wheres: Vec::new(),
            cur_type_params: Vec::new(),
            cur_self_ty: None,
            cur_contract_canon: None,
            cur_impl_assoc: HashMap::new(),
            expected_type: None,
            unsafe_depth: 0,
            loop_stack: Vec::new(),
            break_types: Vec::new(),
            in_generic_body: false,
            pending_defaults: Vec::new(),
            pending_array_lens: Vec::new(),
            released_guards: HashSet::new(),
        }
    }

    fn err(&mut self, span: Span, msg: impl Into<String>) {
        let file = self
            .prog
            .contexts
            .get(self.cur_file_idx)
            .map(|c| c.file.clone())
            .unwrap_or_else(|| "<input>".into());
        self.prog.diagnostics.push(Diagnostic {
            file,
            line: span.line,
            col: span.col,
            level: Level::Error,
            message: msg.into(),
            code: None,
        });
    }

    fn err_at(&mut self, file: &str, span: Span, msg: impl Into<String>) {
        self.prog.diagnostics.push(Diagnostic {
            file: file.to_string(),
            line: span.line,
            col: span.col,
            level: Level::Error,
            message: msg.into(),
            code: None,
        });
    }

    fn fresh_var(&mut self) -> Ty {
        let id = self.subs.len() as u32;
        self.subs.push(None);
        Ty::Var(id)
    }

    pub fn check(mut self) -> ProgramInfo {
        self.register_sets();
        self.resolve_reexports_pre_context();
        self.build_contexts();
        self.resolve_reexports();
        self.register_blueprint_shells();
        self.resolve_blueprints();
        self.check_recursive_layouts();
        self.register_contracts();
        self.register_canes();
        self.register_impls();
        // Copy-optimized value types require every field to be Copy.
        let copy_conflicts: Vec<(String, String)> = self
            .prog
            .impls
            .iter()
            .filter(|imp| imp.contract == "Copy")
            .filter_map(|imp| {
                let t = self.prog.resolve_ty(&imp.ty);
                if let Ty::Named(canon, args) = &t {
                    if let Some(bp) = self.prog.blueprints.get(canon).cloned() {
                        let mut map = HashMap::new();
                        for (i, tp) in bp.type_params.iter().enumerate() {
                            map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
                        }
                        let mut fields: Vec<Ty> = Vec::new();
                        match &bp.kind {
                            BlueprintKindInfo::Record(fs) => {
                                for f in fs {
                                    fields.push(subst_ty(&f.ty, &map));
                                }
                            }
                            BlueprintKindInfo::Choice(cs) => {
                                for c in cs {
                                    for f in &c.fields {
                                        fields.push(subst_ty(&f.ty, &map));
                                    }
                                }
                            }
                        }
                        let ok = fields.iter().all(|ft| {
                            let r = self.prog.resolve_ty(ft);
                            match &r {
                                Ty::Named(c, _) => self.prog.blueprints.get(c).map(|b| b.is_copy).unwrap_or(false),
                                Ty::Gen(_) | Ty::Var(_) | Ty::Error => false,
                                other => other.is_copy(),
                            }
                        });
                        if !ok {
                            return Some((imp.set.clone(), ty_display(&t)));
                        }
                    }
                }
                None
            })
            .collect();
        for (set, t) in copy_conflicts {
            let fi = *self.prog.file_of_set.get(&set).unwrap_or(&0);
            let f = self.prog.files.get(fi).map(|x| x.file.clone()).unwrap_or_default();
            self.err_at(&f, Span::new(1, 1), format!("Copy blueprint '{}' has a non-Copy field", t));
        }
        // Release types may not also be Copy (deterministic cleanup requires ownership).
        let release_conflicts: Vec<(String, String)> = self
            .prog
            .impls
            .iter()
            .filter(|imp| imp.contract == "Release")
            .filter_map(|imp| {
                let t = self.prog.resolve_ty(&imp.ty);
                let is_copy = match &t {
                    Ty::Named(c, _) => self.prog.blueprints.get(c).map(|b| b.is_copy).unwrap_or(false),
                    other => other.is_copy(),
                };
                if is_copy {
                    Some((imp.set.clone(), ty_display(&t)))
                } else {
                    None
                }
            })
            .collect();
        for (set, t) in release_conflicts {
            let fi = *self.prog.file_of_set.get(&set).unwrap_or(&0);
            let f = self.prog.files.get(fi).map(|x| x.file.clone()).unwrap_or_default();
            self.err_at(&f, Span::new(1, 1), format!("type '{}' implements Release and cannot also be Copy", t));
        }
        self.initialize_builtins();
        self.check_all_bodies();
        self.find_entry();
        // Apply blueprint parameter defaults only to inference variables that remain unconstrained.
        let pend = std::mem::take(&mut self.pending_defaults);
        for (v, d) in pend {
            let cur = self.resolve(&Ty::Var(v));
            if cur.is_var() {
                let d = self.resolve(&d);
                if let Ty::Var(_) = d {
                    // keep default that still mentions other inference variables if any
                }
                self.unify(&cur, &d);
            }
        }
        let pending_lens = std::mem::take(&mut self.pending_array_lens);
        for (id, span) in pending_lens {
            let ty = self.prog.expr_ty.get(&id).cloned().unwrap_or(Ty::Error);
            let resolved = self.resolve(&ty);
            if matches!(resolved, Ty::Named(_, _)) && array_len_of(&resolved).is_none() {
                self.err(
                    span,
                    "cannot infer array length; annotate the binding with (Array T N) or use (array-filled N value)",
                );
            }
        }
        self.prog.final_subs = self.subs.clone();
        self.prog
    }

    // ------------------------------------------------------------------
    // Registration
    // ------------------------------------------------------------------

    fn register_sets(&mut self) {
        let files = self.prog.files.clone();
        for (fi, file) in files.iter().enumerate() {
            if self.prog.sets.contains_key(&file.set_name) {
                self.err_at(&file.file, Span::new(1, 1), format!("duplicate set '{}'", file.set_name));
                continue;
            }
            let mut items = HashMap::new();
            for it in &file.items {
                let mut name = String::new();
                let kind = match it {
                    Item::Blueprint(b) => {
                        name = b.name.clone();
                        SetItem::Blueprint(format!("{}.{}", file.set_name, b.name))
                    }
                    Item::Cane(c) => {
                        name = c.name.clone();
                        SetItem::Cane(format!("{}.{}", file.set_name, c.name))
                    }
                    Item::Contract(c) => {
                        name = c.name.clone();
                        SetItem::Contract(format!("{}.{}", file.set_name, c.name))
                    }
                    Item::Const { name: n, .. } => {
                        name = n.clone();
                        SetItem::Const(format!("{}.{}", file.set_name, n))
                    }
                    Item::Static { name: n, .. } => {
                        name = n.clone();
                        SetItem::Static(format!("{}.{}", file.set_name, n))
                    }
                    Item::Extern(e) => {
                        name = e.name.clone();
                        SetItem::Extern(format!("{}.{}", file.set_name, e.name))
                    }
                    Item::Implement(_) | Item::Test { .. } => continue,
                };
                if items.contains_key(&name) {
                    self.err_at(&file.file, Span::new(1, 1), format!("duplicate declaration '{}' in set '{}'", name, file.set_name));
                }
                items.insert(name, kind);
            }
            let exports: HashSet<String> = file.exports.iter().cloned().collect();
            self.prog.sets.insert(
                file.set_name.clone(),
                SetInfo { name: file.set_name.clone(), exports, items },
            );
            self.prog.file_of_set.insert(file.set_name.clone(), fi);
            if file.set_name == "Prelude" && fi == 0 {
                self.prog.prelude_file_idx = fi;
            }
        }
    }

    fn build_contexts(&mut self) {
        let files = self.prog.files.clone();
        let sets = self.prog.sets.clone();
        let mut contexts = Vec::new();
        for (fi, file) in files.iter().enumerate() {
            let mut namespaces = HashMap::new();
            let mut imports = HashMap::new();
            for u in &file.uses {
                let target = match sets.get(&u.set) {
                    Some(s) => s,
                    None => {
                        self.err_at(&file.file, u.span, format!("unknown set '{}'", u.set));
                        continue;
                    }
                };
                if u.set == file.set_name {
                    self.err_at(&file.file, u.span, "a set cannot import itself");
                    continue;
                }
                if let Some(items) = &u.items {
                    for item in items {
                        if !target.items.contains_key(item) {
                            self.err_at(&file.file, u.span, format!("set '{}' has no item '{}'", u.set, item));
                            continue;
                        }
                        if !target.exports.contains(item) && u.set != "Prelude" {
                            self.err_at(&file.file, u.span, format!("'{}' is not exported by set '{}'", item, u.set));
                            continue;
                        }
                        if let Some((prev_set, _)) = imports.get(item) {
                            if prev_set != &u.set {
                                self.err_at(&file.file, u.span, format!("name collision on import '{}'", item));
                            }
                        }
                        if namespaces.values().any(|_| false) {}
                        imports.insert(item.clone(), (u.set.clone(), item.clone()));
                    }
                    if let Some(alias) = &u.alias {
                        namespaces.insert(alias.clone(), u.set.clone());
                    }
                } else {
                    let alias = u.alias.clone().unwrap_or_else(|| u.set.clone());
                    namespaces.insert(alias.clone(), u.set.clone());
                    if u.alias.is_none() {
                        namespaces.insert(u.set.clone(), u.set.clone());
                        if let Some(last) = u.set.rsplit('.').next() {
                            namespaces.entry(last.to_string()).or_insert_with(|| u.set.clone());
                        }
                    }
                }
            }
            // imports colliding with local items are errors
            if let Some(set) = sets.get(&file.set_name) {
                for (name, (imp_set, imp_item)) in &imports {
                    if let Some(local) = set.items.get(name) {
                        let same_reexport = sets
                            .get(imp_set)
                            .and_then(|s| s.items.get(imp_item))
                            .map(|it| it == local)
                            .unwrap_or(false);
                        if !same_reexport {
                            self.err_at(&file.file, Span::new(1, 1), format!("imported name '{}' collides with a declaration in set '{}'", name, file.set_name));
                        }
                    }
                }
            }
            contexts.push(FileCtx {
                file_idx: fi,
                file: file.file.clone(),
                set: file.set_name.clone(),
                namespaces,
                imports,
            });
        }
        self.prog.contexts = contexts;
    }

    fn resolve_reexports_pre_context(&mut self) {
        let files = self.prog.files.clone();
        for file in &files {
            let local_items: HashSet<String> = self
                .prog
                .sets
                .get(&file.set_name)
                .map(|s| s.items.keys().cloned().collect())
                .unwrap_or_default();
            for e in &file.exports {
                if local_items.contains(e) {
                    continue;
                }
                let mut found: Option<SetItem> = None;
                for u in &file.uses {
                    if u.set == file.set_name {
                        continue;
                    }
                    let target = match self.prog.sets.get(&u.set) {
                        Some(s) => s,
                        None => continue,
                    };
                    let wants = match &u.items {
                        Some(items) => items.iter().any(|n| n == e),
                        None => target.items.contains_key(e),
                    };
                    if !wants {
                        continue;
                    }
                    if target.exports.contains(e) || u.set == "Prelude" {
                        if let Some(it) = target.items.get(e) {
                            found = Some(it.clone());
                            break;
                        }
                    }
                }
                if let Some(item) = found {
                    if let Some(si) = self.prog.sets.get_mut(&file.set_name) {
                        si.items.insert(e.clone(), item);
                    }
                }
            }
        }
    }

    fn resolve_reexports(&mut self) {
        let files = self.prog.files.clone();
        for (fi, file) in files.iter().enumerate() {
            let ctx = match self.prog.contexts.get(fi).cloned() {
                Some(c) => c,
                None => continue,
            };
            let local_items: HashSet<String> = self
                .prog
                .sets
                .get(&file.set_name)
                .map(|s| s.items.keys().cloned().collect())
                .unwrap_or_default();
            for e in &file.exports {
                if local_items.contains(e) {
                    continue;
                }
                let imported = ctx.imports.get(e).cloned();
                let mut resolved: Option<SetItem> = None;
                if let Some((set, item)) = imported {
                    if let Some(si) = self.prog.sets.get(&set) {
                        resolved = si.items.get(&item).cloned();
                    }
                }
                if resolved.is_none() {
                    if let Some((set, item)) = self.prelude_map().get(e).cloned() {
                        if let Some(si) = self.prog.sets.get(&set) {
                            resolved = si.items.get(&item).cloned();
                        }
                    }
                }
                match resolved {
                    Some(item) => {
                        if let Some(si) = self.prog.sets.get_mut(&file.set_name) {
                            si.items.insert(e.clone(), item);
                        }
                    }
                    None => {
                        self.err_at(&file.file, Span::new(1, 1), format!("export of unknown item '{}'", e));
                    }
                }
            }
        }
    }

    fn prelude_map(&self) -> HashMap<String, (String, String)> {
        let mut out = HashMap::new();
        if let Some(set) = self.prog.sets.get("Prelude") {
            for (name, _) in &set.items {
                if set.exports.contains(name) || name == "Prelude" {
                    out.insert(name.clone(), ("Prelude".to_string(), name.clone()));
                }
            }
        }
        out
    }

    fn set_item_lookup(&mut self, set: &str, name: &str, span: Span, same_set: bool, what: &str) -> Option<SetItem> {
        let si = match self.prog.sets.get(set) {
            Some(s) => s,
            None => {
                self.err(span, format!("unknown set '{}'", set));
                return None;
            }
        };
        if !same_set && set != "Prelude" && !si.exports.contains(name) {
            self.err(span, format!("'{}' is not exported by set '{}'", name, set));
            return None;
        }
        match si.items.get(name) {
            Some(it) => Some(it.clone()),
            None => {
                self.err(span, format!("set '{}' has no {} '{}'", set, what, name));
                None
            }
        }
    }

    fn resolve_named_item(&mut self, name: &str, span: Span) -> Option<(String, SetItem)> {
        if let Some(rest) = name.strip_prefix("@crips:") {
            if let Some((set, item)) = rest.rsplit_once(':') {
                let si = match self.prog.sets.get(set) {
                    Some(s) => s,
                    None => {
                        self.err(span, format!("macro definition-site set '{}' is not loaded", set));
                        return None;
                    }
                };
                return match si.items.get(item) {
                    Some(it) => Some((format!("{}.{}", set, item), it.clone())),
                    None => {
                        self.err(
                            span,
                            format!("macro definition-site set '{}' has no item '{}'", set, item),
                        );
                        None
                    }
                };
            }
        }
        if let Some(rest) = name.strip_prefix("@crips-import:") {
            if let Some((set, item)) = rest.rsplit_once(':') {
                if !self.prog.sets.contains_key(set) {
                    self.err(span, format!("macro definition-site set '{}' is not loaded", set));
                    return None;
                }
                return match self.set_item_lookup(set, item, span, false, "item") {
                    Some(it) => Some((format!("{}.{}", set, item), it)),
                    None => None,
                };
            }
        }
        // Returns (canonical item name, item) honoring local set, imports, prelude and namespace qualifiers.
        let ctx = self.prog.contexts[self.cur_file_idx].clone();
        if let Some(dot) = name.rfind('.') {
            let (prefix, suffix) = (&name[..dot], &name[dot + 1..]);
            if let Some(set) = ctx.namespaces.get(prefix) {
                let same = *set == ctx.set;
                return match self.set_item_lookup(set, suffix, span, same, "item") {
                    Some(it) => Some((format!("{}.{}", set, suffix), it)),
                    None => None,
                };
            }
            // also check full name as a local/imported symbol (sets may use dots in names)
        }
        if let Some((set, item)) = ctx.imports.get(name) {
            let same = *set == ctx.set;
            return match self.set_item_lookup(set, item, span, same, "item") {
                Some(it) => Some((format!("{}.{}", set, item), it)),
                None => None,
            };
        }
        if let Some(set) = self.prog.sets.get(&ctx.set) {
            if let Some(it) = set.items.get(name) {
                return Some((format!("{}.{}", ctx.set, name), it.clone()));
            }
        }
        let prelude = self.prelude_map();
        if let Some((set, item)) = prelude.get(name) {
            return match self.set_item_lookup(set, item, span, false, "item") {
                Some(it) => Some((format!("{}.{}", set, item), it)),
                None => None,
            };
        }
        None
    }

    fn register_blueprint_shells(&mut self) {
        // Builtin generic containers as synthetic Prelude blueprints.
        for (short, params) in [
            ("List", vec!["T"]),
            ("Box", vec!["T"]),
            ("Map", vec!["K", "V"]),
            ("Set", vec!["T"]),
            ("Array", vec!["T", "N"]),
            ("Rc", vec!["T"]),
            ("Arc", vec!["T"]),
            ("Weak", vec!["T"]),
            ("Cell", vec!["T"]),
            ("RefCell", vec!["T"]),
            ("Mutex", vec!["T"]),
            ("RwLock", vec!["T"]),
            ("MutexGuard", vec!["T"]),
            ("RwLockReadGuard", vec!["T"]),
            ("RwLockWriteGuard", vec!["T"]),
            ("Arena", vec!["T"]),
            ("Deque", vec!["T"]),
            ("RawPtr", vec!["T"]),
        ] {
            let canon = format!("Prelude.{}", short);
            self.prog.blueprints.insert(
                canon.clone(),
                BlueprintInfo {
                    canon: canon.clone(),
                    short: short.to_string(),
                    set: "Prelude".into(),
                    span: Span::new(1, 1),
                    type_params: params.iter().map(|s| s.to_string()).collect(),
                    defaults: vec![None; params.len()],
                    kind: BlueprintKindInfo::Record(vec![]),
                    is_copy: false,
                },
            );
            self.prog.bp_by_short.insert(short.to_string(), canon);
        }
        let files = self.prog.files.clone();
        for (fi, file) in files.iter().enumerate() {
            for it in &file.items {
                if let Item::Blueprint(bp) = it {
                    let canon = format!("{}.{}", file.set_name, bp.name);
                    self.prog.bp_by_short.entry(bp.name.clone()).or_insert(canon.clone());
                    self.prog.blueprints.insert(
                        canon.clone(),
                        BlueprintInfo {
                            canon,
                            short: bp.name.clone(),
                            set: file.set_name.clone(),
                            type_params: bp.type_params.iter().map(|t| t.name.clone()).collect(),
                            defaults: vec![None; bp.type_params.len()],
                            kind: BlueprintKindInfo::Record(vec![]),
                            is_copy: false,
                            span: bp.span,
                        },
                    );
                    let _ = fi;
                }
            }
        }
    }

    fn resolve_projection(&mut self, owner: &str, name: &str, tparams: &HashMap<String, Ty>) -> Ty {
        let owner_ty = if owner == "Self" {
            match tparams.get("Self") {
                Some(t) => t.clone(),
                None => {
                    match &self.cur_self_ty {
                        Some(t) => t.clone(),
                        None => {
                            self.err(Span::new(1, 1), "'Self' is only valid inside contracts and implementations");
                            return Ty::Error;
                        }
                    }
                }
            }
        } else if let Some(t) = tparams.get(owner) {
            t.clone()
        } else if let Some(canon) = self.lookup_blueprint(owner) {
            Ty::Named(canon, vec![])
        } else {
            self.err(Span::new(1, 1), format!("unknown projection owner '{}'", owner));
            return Ty::Error;
        };
        if owner == "Self" && self.cur_impl_assoc.contains_key(name) {
            return self.cur_impl_assoc.get(name).cloned().unwrap_or(Ty::Error);
        }
        if let Some(cc) = self.cur_contract_canon.clone() {
            if let Some(ci) = self.prog.contracts.get(&cc) {
                if ci.associated.iter().any(|a| a == name) {
                    return self.normalize_assoc_ty(&cc, &owner_ty, name);
                }
            }
        }
        // Find contracts that declare this associated name and match owner.
        let owner_res = self.resolve(&owner_ty);
        if let Ty::Any(cname, cargs) = &owner_res {
            let ci = self
                .prog
                .contract_by_short
                .get(cname)
                .and_then(|c| self.prog.contracts.get(c))
                .cloned()
                .or_else(|| self.prog.contracts.get(cname).cloned());
            if let Some(ci) = ci {
                if let Some(pos) = ci.associated.iter().position(|a| a == name) {
                    let idx = ci.type_params.len() + pos;
                    if let Some(t) = cargs.get(idx) {
                        return t.clone();
                    }
                    self.err(
                        Span::new(1, 1),
                        format!("dynamic handle for contract '{}' does not fix associated type '{}'", contract_name_short(&ci), name),
                    );
                    return Ty::Error;
                }
            }
        }
        let mut candidate_contracts: Vec<String> = Vec::new();
        if let Ty::Gen(g) = &owner_res {
            for b in &self.cur_wheres {
                if let Some(cc) = self.prog.contract_by_short.get(&b.contract).cloned() {
                    if let Some(ci) = self.prog.contracts.get(&cc) {
                        if ci.associated.iter().any(|a| a == name)
                            && b.args.iter().any(|a| matches!(a, Ty::Gen(x) if x == g) || a == &owner_res)
                        {
                            if !candidate_contracts.contains(&cc) {
                                candidate_contracts.push(cc);
                            }
                        }
                    }
                }
            }
        } else {
            let impls = self.prog.impls.clone();
            for imp in &impls {
                if !imp.associated.contains_key(name) {
                    continue;
                }
                let mut m = HashMap::new();
                if match_impl_ty(&imp.ty, &owner_res, &mut m) {
                    if !candidate_contracts.contains(&imp.contract_canon) {
                        candidate_contracts.push(imp.contract_canon.clone());
                    }
                }
            }
        }
        if candidate_contracts.is_empty() {
            self.err(
                Span::new(1, 1),
                format!(
                    "associated type projection '{}::{}' is outside any matching contract bound or concrete implementation",
                    owner, name
                ),
            );
            return Ty::Error;
        }
        if candidate_contracts.len() > 1 {
            let names: Vec<String> = candidate_contracts
                .iter()
                .filter_map(|c| self.prog.contracts.get(c).map(|x| x.short.clone()))
                .collect();
            self.err(
                Span::new(1, 1),
                format!("ambiguous associated type projection '{}::{}' (candidates: {})", owner, name, names.join(", ")),
            );
            return Ty::Error;
        }
        self.normalize_assoc_ty(&candidate_contracts[0], &owner_res, name)
    }

    fn normalize_assoc_ty(&mut self, contract_canon: &str, self_ty: &Ty, name: &str) -> Ty {
        let resolved_self = self.resolve(self_ty);
        if let Ty::Assoc { .. } = &resolved_self {
            return resolved_self;
        }
        if let Ty::Any(cname, cargs) = &resolved_self {
            let ci = self
                .prog
                .contracts
                .get(contract_canon)
                .cloned()
                .or_else(|| {
                    self.prog
                        .contract_by_short
                        .get(cname)
                        .and_then(|c| self.prog.contracts.get(c))
                        .cloned()
                });
            if let Some(ci) = ci {
                if let Some(pos) = ci.associated.iter().position(|a| a == name) {
                    if let Some(t) = cargs.get(ci.type_params.len() + pos) {
                        return t.clone();
                    }
                }
            }
        }
        let impls = self.prog.impls.clone();
        for imp in &impls {
            if imp.contract_canon != contract_canon {
                continue;
            }
            let binding = match imp.associated.get(name) {
                Some(b) => b.clone(),
                None => continue,
            };
            let mut m = HashMap::new();
            if match_impl_ty(&imp.ty, &resolved_self, &mut m) {
                let concrete = subst_ty(&binding, &m);
                let r = self.resolve(&concrete);
                if let Ty::Assoc { ref contract, ref self_ty, name: ref nm } = r {
                    if contract == contract_canon && self.resolve(self_ty) == resolved_self && nm == name {
                        self.err(Span::new(1, 1), format!("recursive associated type binding for '{}'", name));
                        return Ty::Error;
                    }
                }
                return self.resolve(&r);
            }
        }
        Ty::Assoc {
            contract: contract_canon.to_string(),
            self_ty: Box::new(resolved_self),
            name: name.to_string(),
        }
    }

    fn resolve_type(&mut self, te: &TypeExpr, tparams: &HashMap<String, Ty>) -> Ty {
        match te {
            TypeExpr::Projection(owner, name) => self.resolve_projection(owner, name, tparams),
            TypeExpr::Infer => self.fresh_var(),
            TypeExpr::Named(n, args) => {
                if args.is_empty() {
                    if let Some(t) = tparams.get(n) {
                        return t.clone();
                    }
                    match n.as_str() {
                        "Int" | "i64" => return Ty::Int(IntWidth::I64),
                        "Float" | "f64" => return Ty::Float(FloatWidth::F64),
                        "F32" | "f32" => return Ty::Float(FloatWidth::F32),
                        "Bool" => return Ty::Bool,
                        "Char" => return Ty::Char,
                        "Text" | "String" => return Ty::Text,
                        "Bytes" => return Ty::Bytes,
                        "Unit" => return Ty::Unit,
                        "Never" => return Ty::Never,
                        "Byte" => return Ty::Int(IntWidth::U8),
                        "U8" | "u8" => return Ty::Int(IntWidth::U8),
                        "U16" | "u16" => return Ty::Int(IntWidth::U16),
                        "U32" | "u32" => return Ty::Int(IntWidth::U32),
                        "U64" | "u64" => return Ty::Int(IntWidth::U64),
                        "I8" | "i8" => return Ty::Int(IntWidth::I8),
                        "I16" | "i16" => return Ty::Int(IntWidth::I16),
                        "I32" | "i32" => return Ty::Int(IntWidth::I32),
                        "ISize" | "isize" => return Ty::Int(IntWidth::Isize),
                        "USize" | "usize" => return Ty::Int(IntWidth::Usize),
                        "F32x4" | "Vec4f" => return Ty::Named("Prelude.F32x4".into(), vec![]),
                        "F64x2" | "Vec2d" => return Ty::Named("Prelude.F64x2".into(), vec![]),
                        "I32x4" | "Vec4i" => return Ty::Named("Prelude.I32x4".into(), vec![]),
                        "I64x2" => return Ty::Named("Prelude.I64x2".into(), vec![]),
                        "U8x16" => return Ty::Named("Prelude.U8x16".into(), vec![]),
                        "F32x8" => return Ty::Named("Prelude.F32x8".into(), vec![]),
                        "F64x4" => return Ty::Named("Prelude.F64x4".into(), vec![]),
                        "I32x8" => return Ty::Named("Prelude.I32x8".into(), vec![]),
                        "I64x4" => return Ty::Named("Prelude.I64x4".into(), vec![]),
                        "U8x32" => return Ty::Named("Prelude.U8x32".into(), vec![]),
                        _ => {}
                    }
                }
                if n == "Task" {
                    let span = Span::new(1, 1);
                    if args.len() != 1 {
                        self.err(span, format!("Task expects 1 type argument, got {}", args.len()));
                        for a in args {
                            let _ = self.resolve_type(a, tparams);
                        }
                        return Ty::Error;
                    }
                    let inner = self.resolve_type(&args[0], tparams);
                    return Ty::Task(Box::new(inner));
                }
                if n == "Array" {
                    let span = Span::new(1, 1);
                    if args.len() != 2 {
                        self.err(span, format!("Array expects 2 type argument(s), got {}", args.len()));
                        for a in args {
                            let _ = self.resolve_type(a, tparams);
                        }
                        return Ty::Error;
                    }
                    let elem = self.resolve_type(&args[0], tparams);
                    let len = match array_type_len(&args[1]) {
                        Some(len) => len,
                        None => {
                            self.err(
                                span,
                                format!(
                                    "Array length must be a non-negative integer literal, found {}",
                                    args[1].name()
                                ),
                            );
                            0
                        }
                    };
                    return Ty::Named("Prelude.Array".into(), vec![elem, array_len_ty(len)]);
                }
                if let Some(arity) = builtin_container(n) {
                    let canon = format!("Prelude.{}", canonical_container_name(n));
                    if args.len() != arity {
                        let span = Span::new(1, 1);
                        self.err(span, format!("{} expects {} type argument(s), got {}", n, arity, args.len()));
                    }
                    let targs: Vec<Ty> = args.iter().map(|a| self.resolve_type(a, tparams)).collect();
                    return Ty::Named(canon, targs);
                }
                // blueprint lookup
                let canon = self.lookup_blueprint(n);
                let canon = match canon {
                    Some(c) => c,
                    None => {
                        // maybe it is a type parameter written as a qualified/unknown
                        let span = Span::new(1, 1);
                        self.err(span, format!("unknown type '{}'", n));
                        return Ty::Error;
                    }
                };
                let bp = self.prog.blueprints.get(&canon).cloned().unwrap();
                if args.len() > bp.type_params.len() {
                    let span = Span::new(1, 1);
                    self.err(span, format!("type '{}' expects at most {} type argument(s), got {}", bp.short, bp.type_params.len(), args.len()));
                }
                let mut map: HashMap<String, Ty> = HashMap::new();
                let mut targs: Vec<Ty> = Vec::new();
                for (i, a) in args.iter().enumerate() {
                    let t = self.resolve_type(a, tparams);
                    if let Some(p) = bp.type_params.get(i) {
                        map.insert(p.clone(), t.clone());
                    }
                    targs.push(t);
                }
                // fill defaults
                for i in args.len()..bp.type_params.len() {
                    let def = bp.defaults.get(i).cloned().flatten();
                    match def {
                        Some(d) => {
                            let t = subst_ty(&d, &map);
                            map.insert(bp.type_params[i].clone(), t.clone());
                            targs.push(t);
                        }
                        None => {
                            let span = Span::new(1, 1);
                            self.err(span, format!("type '{}' expects {} type argument(s)", bp.short, bp.type_params.len()));
                            targs.push(Ty::Error);
                        }
                    }
                }
                Ty::Named(canon, targs)
            }
            TypeExpr::View(t) => Ty::View(Box::new(self.resolve_type(t, tparams))),
            TypeExpr::Edit(t) => Ty::Edit(Box::new(self.resolve_type(t, tparams))),
            TypeExpr::Take(_) => {
                let span = Span::new(1, 1);
                self.err(span, "(take T) is only allowed as a parameter mode");
                Ty::Error
            }
            TypeExpr::Any(contract, args, assoc_bindings) => {
                let ci_opt = self.resolve_contract_info(contract);
                let ci = match ci_opt {
                    Some(c) => c,
                    None => {
                        let span = Span::new(1, 1);
                        self.err(span, format!("unknown contract '{}'", contract));
                        return Ty::Error;
                    }
                };
                if !contract.starts_with("@crips") && !self.contract_accessible(&ci.canon) {
                    let span = Span::new(1, 1);
                    self.err(
                        span,
                        format!("contract '{}' is private to set '{}' or not imported here", ci.short, ci.set),
                    );
                }
                let canon = ci.canon.clone();
                let mut targs: Vec<Ty> = args.iter().map(|a| self.resolve_type(a, tparams)).collect();
                if let Some(ci) = self.prog.contracts.get(&canon).cloned() {
                    if targs.len() != ci.type_params.len() {
                        let span = Span::new(1, 1);
                        self.err(span, format!("contract '{}' expects {} type argument(s), got {}", contract, ci.type_params.len(), targs.len()));
                    }
                    if !ci.associated.is_empty() || !assoc_bindings.is_empty() {
                        let mut bound: HashMap<String, Ty> = HashMap::new();
                        for (an, aty, _asp) in assoc_bindings {
                            if !ci.associated.iter().any(|x| x == an) {
                                let span = Span::new(1, 1);
                                self.err(span, format!("contract '{}' has no associated type '{}'", contract, an));
                                continue;
                            }
                            if bound.contains_key(an) {
                                let span = Span::new(1, 1);
                                self.err(span, format!("duplicate associated binding '{}' in dynamic handle", an));
                                continue;
                            }
                            let resolved = self.resolve_type(aty, tparams);
                            bound.insert(an.clone(), resolved);
                        }
                        for an in &ci.associated {
                            match bound.get(an) {
                                Some(t) => targs.push(t.clone()),
                                None => {
                                    let span = Span::new(1, 1);
                                    self.err(
                                        span,
                                        format!(
                                            "dynamic handle for contract '{}' must fix associated type '{}' with (associated {} Type)",
                                            contract, an, an
                                        ),
                                    );
                                    targs.push(Ty::Error);
                                }
                            }
                        }
                    }
                }
                let stored_contract = if contract.starts_with("@crips") {
                    ci.short.clone()
                } else {
                    contract.clone()
                };
                Ty::Any(stored_contract, targs)
            }
            TypeExpr::Cane(params, ret) => {
                let mut ps = Vec::new();
                for (m, t) in params {
                    let mut inner = t.clone();
                    let mut mode = *m;
                    if let TypeExpr::Take(inner_t) = &inner {
                        mode = Mode::Take;
                        inner = (**inner_t).clone();
                    } else if let TypeExpr::Edit(inner_t) = &inner {
                        mode = Mode::Edit;
                        inner = (**inner_t).clone();
                    } else if let TypeExpr::View(inner_t) = &inner {
                        mode = Mode::View;
                        inner = (**inner_t).clone();
                    }
                    let ty = self.resolve_type(&inner, tparams);
                    ps.push((mode, ty));
                }
                let r = self.resolve_type(ret, tparams);
                Ty::Cane(ps, Box::new(r))
            }
        }
    }

    fn visit_layout_ty(
        &mut self,
        ty: &Ty,
        active: &mut Vec<(String, String)>,
        path: &str,
        root_bp: &str,
        root_span: Span,
    ) -> bool {
        match ty {
            Ty::Named(canon, args) => {
                if canon == "Prelude.Array" {
                    if let Some(elem) = args.first() {
                        return self.visit_layout_ty(elem, active, path, root_bp, root_span);
                    }
                    return false;
                }
                if is_indirection_canon(canon) {
                    return false;
                }
                let bp = match self.prog.blueprints.get(canon) {
                    Some(b) => b.clone(),
                    None => return false,
                };
                if active.iter().any(|(c, _)| c == canon) {
                    let mut cycle = active
                        .iter()
                        .map(|(_, p)| p.clone())
                        .collect::<Vec<_>>();
                    cycle.push(path.to_string());
                    cycle.push(format!("{} (recursive)", bp.short));
                    let ff = match self.prog.blueprints.get(root_bp) {
                        Some(b) => self.prog.file_of_set.get(&b.set).copied().unwrap_or(0),
                        None => 0,
                    };
                    let fname = self.prog.files.get(ff).map(|f| f.file.clone()).unwrap_or_else(|| "<input>".into());
                    self.err_at(
                        &fname,
                        root_span,
                        format!(
                            "blueprint '{}' has infinite size via field path '{}'; use an indirection such as Box, Rc, Arc, List, or Map",
                            root_bp.rsplit('.').next().unwrap_or(root_bp),
                            cycle.join(" -> ")
                        ),
                    );
                    return true;
                }
                active.push((canon.clone(), format!("{}.{}", bp.short, path)));
                let mut map = HashMap::new();
                for (i, tp) in bp.type_params.iter().enumerate() {
                    map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Gen(tp.clone())));
                }
                let mut found = false;
                match &bp.kind {
                    BlueprintKindInfo::Record(fs) => {
                        for f in fs {
                            let ft = subst_ty(&f.ty, &map);
                            let child_path = if path.is_empty() { f.name.clone() } else { format!("{}.{}", path, f.name) };
                            if self.visit_layout_ty(&ft, active, &child_path, root_bp, root_span) {
                                found = true;
                            }
                        }
                    }
                    BlueprintKindInfo::Choice(cs) => {
                        for c in cs {
                            for f in &c.fields {
                                let ft = subst_ty(&f.ty, &map);
                                let child_path = if path.is_empty() {
                                    format!("{}.{}", c.name, f.name)
                                } else {
                                    format!("{}.{}.{}", path, c.name, f.name)
                                };
                                if self.visit_layout_ty(&ft, active, &child_path, root_bp, root_span) {
                                    found = true;
                                }
                            }
                        }
                    }
                }
                active.pop();
                found
            }
            Ty::Var(_) | Ty::Gen(_) | Ty::ArrayLen(_) => false,
            _ => false,
        }
    }

    fn check_recursive_layouts(&mut self) {
        let files = self.prog.files.clone();
        for file in &files {
            for it in &file.items {
                if let Item::Blueprint(bp) = it {
                    let canon = format!("{}.{}", file.set_name, bp.name);
                    if !self.prog.blueprints.contains_key(&canon) {
                        continue;
                    }
                    let mut active = Vec::new();
                    let mut path = String::new();
                    let root = self.prog.blueprints.get(&canon).cloned().unwrap();
                    let root_span = root.span;
                    let _ = &mut path;
                    active.push((canon.clone(), canon.rsplit('.').next().unwrap_or(&canon).to_string()));
                    match &root.kind {
                        BlueprintKindInfo::Record(fs) => {
                            let fs = fs.clone();
                            for f in &fs {
                                let ft = &f.ty;
                                self.visit_layout_ty(ft, &mut active, &f.name, &canon, root_span);
                            }
                        }
                        BlueprintKindInfo::Choice(cs) => {
                            let cs = cs.clone();
                            for c in &cs {
                                for f in &c.fields {
                                    let child = format!("{}.{}", c.name, f.name);
                                    self.visit_layout_ty(&f.ty, &mut active, &child, &canon, root_span);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn current_set_name(&self) -> String {
        self.prog
            .contexts
            .get(self.cur_file_idx)
            .map(|c| c.set.clone())
            .unwrap_or_default()
    }

    fn blueprint_accessible(&self, canon: &str) -> bool {
        let bp = match self.prog.blueprints.get(canon) {
            Some(b) => b,
            None => return false,
        };
        let ctx = match self.prog.contexts.get(self.cur_file_idx) {
            Some(c) => c,
            None => return true,
        };
        if bp.set == ctx.set || bp.set == "Prelude" {
            return true;
        }
        if let Some((set, item)) = ctx.imports.get(&bp.short) {
            if set == &bp.set && item == &bp.short {
                if let Some(si) = self.prog.sets.get(set) {
                    return si.exports.contains(item);
                }
            }
        }
        false
    }

    fn expected_bp_canon(&mut self) -> Option<String> {
        let exp = self.expected_type.clone()?;
        match self.resolve(&exp) {
            Ty::Named(c, _) => Some(c),
            _ => None,
        }
    }

    fn resolve_constructor_expected(
        &mut self,
        name: &str,
        expected_bp: Option<&str>,
        span: Span,
    ) -> Option<ConstructorInfo> {
        if let Some((qual, ctor)) = name.split_once("::") {
            let canon = match self.lookup_blueprint(qual) {
                Some(c) => c,
                None => {
                    self.err(span, format!("unknown blueprint '{}' in constructor '{}'", qual, name));
                    return None;
                }
            };
            if let Some(ci) = self.prog.constructor_by_bp_case(&canon, ctor) {
                return Some(ci);
            }
            self.err(span, format!("blueprint '{}' has no constructor '{}'", qual, ctor));
            return None;
        }
        let mut cands: Vec<ConstructorInfo> = self
            .prog
            .constructors
            .get(name)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|c| self.blueprint_accessible(&c.bp_canon))
            .collect();
        if let Some(eb) = expected_bp {
            cands.retain(|c| c.bp_canon == eb);
        }
        if cands.is_empty() {
            return None;
        }
        if cands.len() > 1 {
            let mut names = Vec::new();
            for c in &cands {
                let bp = self.prog.blueprints.get(&c.bp_canon).cloned();
                if let Some(bp) = bp {
                    let fi = self.prog.file_of_set.get(&bp.set).copied().unwrap_or(0);
                    let fp = self.prog.files.get(fi).map(|f| f.file.clone()).unwrap_or_else(|| bp.set.clone());
                    names.push(format!("{} ({}:{}:{})", bp.short, fp, bp.span.line, bp.span.col));
                }
            }
            self.err(
                span,
                format!(
                    "ambiguous constructor '{}': candidates {}; qualify as (Blueprint::Constructor ...) or add a type annotation",
                    name,
                    names.join(", ")
                ),
            );
            return None;
        }
        Some(cands.remove(0))
    }

    fn check_ctor_visibility(&mut self, ci: &ConstructorInfo, span: Span) -> bool {
        let bp = match self.prog.blueprints.get(&ci.bp_canon).cloned() {
            Some(b) => b,
            None => return false,
        };
        let cur_set = self.current_set_name();
        if bp.set == cur_set || bp.set == "Prelude" {
            return true;
        }
        match &ci.case {
            Some(cname) => {
                if let BlueprintKindInfo::Choice(cases) = &bp.kind {
                    if let Some(case) = cases.iter().find(|c| &c.name == cname) {
                        if case.is_private {
                            self.err(
                                span,
                                format!(
                                    "case '{}' of blueprint '{}' is private to set '{}'",
                                    cname, bp.short, bp.set
                                ),
                            );
                            return false;
                        }
                    }
                }
            }
            None => {
                if let BlueprintKindInfo::Record(fields) = &bp.kind {
                    if fields.iter().any(|f| f.is_private) {
                        self.err(
                            span,
                            format!(
                                "blueprint '{}' has private fields and cannot be constructed or pattern-matched outside set '{}'",
                                bp.short, bp.set
                            ),
                        );
                        return false;
                    }
                }
            }
        }
        true
    }

    fn check_field_visibility(&mut self, bp: &BlueprintInfo, field: &str, span: Span, op: &str) {
        if bp.set == self.current_set_name() || bp.set == "Prelude" {
            return;
        }
        if let BlueprintKindInfo::Record(fields) = &bp.kind {
            if let Some(f) = fields.iter().find(|f| f.name == field) {
                if f.is_private {
                    self.err(
                        span,
                        format!(
                            "field '{}' of blueprint '{}' is private to set '{}' and cannot be accessed via {}",
                            field, bp.short, bp.set, op
                        ),
                    );
                }
            }
        }
    }

    fn lookup_blueprint(&mut self, name: &str) -> Option<String> {
        if let Some(rest) = name.strip_prefix("@crips:") {
            if let Some((set, item)) = rest.rsplit_once(':') {
                if let Some(si) = self.prog.sets.get(set) {
                    if let Some(SetItem::Blueprint(canon)) = si.items.get(item) {
                        return Some(canon.clone());
                    }
                }
            }
            return None;
        }
        if let Some(rest) = name.strip_prefix("@crips-import:") {
            if let Some((set, item)) = rest.rsplit_once(':') {
                if let Some(si) = self.prog.sets.get(set) {
                    if *&set == "Prelude" || si.exports.contains(item) {
                        if let Some(SetItem::Blueprint(canon)) = si.items.get(item) {
                            return Some(canon.clone());
                        }
                    }
                }
            }
            return None;
        }
        let ctx = self.prog.contexts.get(self.cur_file_idx).cloned();
        if let Some(ctx) = ctx {
            if let Some(dot) = name.rfind('.') {
                let (prefix, suffix) = (&name[..dot], &name[dot + 1..]);
                if let Some(set) = ctx.namespaces.get(prefix) {
                    if let Some(si) = self.prog.sets.get(set) {
                        if let Some(SetItem::Blueprint(canon)) = si.items.get(suffix) {
                            if *set == ctx.set || set == "Prelude" || si.exports.contains(suffix) {
                                return Some(canon.clone());
                            }
                        }
                    }
                }
            }
            if let Some(si) = self.prog.sets.get(&ctx.set) {
                if let Some(SetItem::Blueprint(canon)) = si.items.get(name) {
                    return Some(canon.clone());
                }
            }
            if let Some((set, item)) = ctx.imports.get(name) {
                if let Some(si) = self.prog.sets.get(set) {
                    if *set == ctx.set || set == "Prelude" || si.exports.contains(item) {
                        if let Some(SetItem::Blueprint(canon)) = si.items.get(item) {
                            return Some(canon.clone());
                        }
                    }
                }
            }
            let pm = self.prelude_map();
            if let Some((set, item)) = pm.get(name) {
                if let Some(si) = self.prog.sets.get(set) {
                    if let Some(SetItem::Blueprint(canon)) = si.items.get(item) {
                        return Some(canon.clone());
                    }
                }
            }
            return None;
        }
        let matches: Vec<String> = self
            .prog
            .blueprints
            .values()
            .filter(|b| b.short == name)
            .map(|b| b.canon.clone())
            .collect();
        if matches.len() == 1 {
            Some(matches[0].clone())
        } else {
            None
        }
    }

    fn resolve_blueprints(&mut self) {
        let files = self.prog.files.clone();
        for (fi, file) in files.iter().enumerate() {
            self.cur_file_idx = fi;
            for it in &file.items {
                if let Item::Blueprint(bp) = it {
                    let canon = format!("{}.{}", file.set_name, bp.name);
                    let mut tparams = HashMap::new();
                    let mut defaults = Vec::new();
                    for tp in &bp.type_params {
                        tparams.insert(tp.name.clone(), Ty::Gen(tp.name.clone()));
                    }
                    for tp in &bp.type_params {
                        let d = match &tp.default {
                            Some(d) => Some(self.resolve_type(d, &tparams)),
                            None => None,
                        };
                        defaults.push(d);
                    }
                    let kind = match &bp.kind {
                        BlueprintKind::Record(fields) => {
                            let mut fs = Vec::new();
                            for f in fields {
                                let ty = self.resolve_type(&f.ty, &tparams);
                                if fs.iter().any(|x: &FieldInfo| x.name == f.name) {
                                    self.err_at(&file.file, f.span, format!("duplicate field '{}'", f.name));
                                }
                                fs.push(FieldInfo { name: f.name.clone(), ty, span: f.span, is_private: f.is_private });
                            }
                            BlueprintKindInfo::Record(fs)
                        }
                        BlueprintKind::Choice(cases) => {
                            let mut cs = Vec::new();
                            let mut seen_case_names: HashSet<String> = HashSet::new();
                            for (tag, c) in cases.iter().enumerate() {
                                if !seen_case_names.insert(c.name.clone()) {
                                    self.err_at(&file.file, c.span, format!("duplicate case '{}'", c.name));
                                }
                                let mut fs = Vec::new();
                                for f in &c.fields {
                                    let ty = self.resolve_type(&f.ty, &tparams);
                                    if fs.iter().any(|x: &FieldInfo| x.name == f.name) {
                                        self.err_at(&file.file, f.span, format!("duplicate field '{}' in case '{}'", f.name, c.name));
                                    }
                                    fs.push(FieldInfo { name: f.name.clone(), ty, span: f.span, is_private: false });
                                }
                                let ci = ConstructorInfo {
                                    bp_canon: canon.clone(),
                                    bp_short: bp.name.clone(),
                                    case: Some(c.name.clone()),
                                    tag,
                                };
                                self.prog.constructors.entry(c.name.clone()).or_default().push(ci);
                                cs.push(CaseInfo { name: c.name.clone(), fields: fs, tag, span: c.span, is_private: c.is_private });
                            }
                            if cases.is_empty() {
                                self.err_at(&file.file, bp.span, "a choice blueprint needs at least one case");
                            }
                            BlueprintKindInfo::Choice(cs)
                        }
                    };
                    let bpinfo = BlueprintInfo {
                        canon: canon.clone(),
                        short: bp.name.clone(),
                        set: file.set_name.clone(),
                        type_params: bp.type_params.iter().map(|t| t.name.clone()).collect(),
                        defaults,
                        kind,
                        is_copy: false,
                        span: bp.span,
                    };
                    if !bp.type_params.is_empty() && bp.type_params.iter().any(|t| t.default.is_some()) {
                        // defaults referencing later params are already resolved to Gen; fine
                    }
                    self.prog.blueprints.insert(canon.clone(), bpinfo);
                    if matches!(bp.kind, BlueprintKind::Record(_)) {
                        self.prog
                            .constructors
                            .entry(bp.name.clone())
                            .or_default()
                            .push(ConstructorInfo {
                                bp_canon: canon.clone(),
                                bp_short: bp.name.clone(),
                                case: None,
                                tag: 0,
                            });
                    }
                }
            }
        }
    }

    fn resolve_params(&mut self, params: &[Param], tparams: &HashMap<String, Ty>) -> Vec<ParamInfo> {
        let mut out = Vec::new();
        for p in params {
            let ty = self.resolve_type(&p.ty, tparams);
            if out.iter().any(|x: &ParamInfo| x.name == p.name) {
                self.err(p.span, format!("duplicate parameter '{}'", p.name));
            }
            out.push(ParamInfo { name: p.name.clone(), mode: p.mode, ty });
        }
        out
    }

    fn resolve_wheres(&mut self, wheres: &[Bound], tparams: &HashMap<String, Ty>) -> Vec<BoundInfo> {
        let mut out = Vec::new();
        for b in wheres {
            if !self.prog.contract_by_short.contains_key(&b.contract) {
                self.err(b.span, format!("unknown contract '{}' in where clause", b.contract));
                continue;
            }
            let args: Vec<Ty> = b.args.iter().map(|a| self.resolve_type(a, tparams)).collect();
            out.push(BoundInfo { contract: b.contract.clone(), args });
        }
        out
    }

    fn register_contracts(&mut self) {
        let files = self.prog.files.clone();
        for file in &files {
            for it in &file.items {
                if let Item::Contract(c) = it {
                    if self.prog.contract_by_short.contains_key(&c.name) {
                        self.err_at(&file.file, c.span, format!("duplicate contract name '{}'", c.name));
                        continue;
                    }
                    let canon = format!("{}.{}", file.set_name, c.name);
                    let mut seen_assoc = HashSet::new();
                    for a in &c.associated {
                        if !seen_assoc.insert(a.name.clone()) {
                            self.err_at(&file.file, a.span, format!("duplicate associated type '{}'", a.name));
                        }
                        if c.methods.iter().any(|m| m.name == a.name) {
                            self.err_at(&file.file, a.span, format!("associated type '{}' collides with a method name", a.name));
                        }
                    }
                    self.prog.contract_by_short.insert(c.name.clone(), canon.clone());
                    self.prog.contracts.insert(
                        canon.clone(),
                        ContractInfo {
                            canon,
                            short: c.name.clone(),
                            set: file.set_name.clone(),
                            type_params: c.type_params.clone(),
                            associated: c.associated.iter().map(|a| a.name.clone()).collect(),
                            methods: vec![],
                            span: c.span,
                        },
                    );
                }
            }
        }
        // Resolve contract methods (Self is a type variable Gen("Self")).
        let files = self.prog.files.clone();
        for (fi, file) in files.iter().enumerate() {
            self.cur_file_idx = fi;
            for it in &file.items {
                if let Item::Contract(c) = it {
                    let canon = format!("{}.{}", file.set_name, c.name);
                    self.cur_contract_canon = Some(canon.clone());
                    self.cur_impl_assoc.clear();
                    let mut tparams = HashMap::new();
                    for tp in &c.type_params {
                        tparams.insert(tp.clone(), Ty::Gen(tp.clone()));
                    }
                    tparams.insert("Self".to_string(), Ty::Gen("Self".to_string()));
                    let mut methods = Vec::new();
                    for m in &c.methods {
                        let mut mtparams = tparams.clone();
                        for tp in &m.type_params {
                            mtparams.insert(tp.clone(), Ty::Gen(tp.clone()));
                        }
                        let wheres = self.resolve_wheres(&m.wheres, &mtparams);
                        let saved_wheres = std::mem::replace(&mut self.cur_wheres, wheres.clone());
                        let params = self.resolve_params(&m.params, &mtparams);
                        let ret = self.resolve_type(&m.ret, &mtparams);
                        self.cur_wheres = saved_wheres;
                        if methods.iter().any(|x: &ContractMethodInfo| x.name == m.name) {
                            self.err_at(&file.file, m.span, format!("duplicate contract method '{}'", m.name));
                        }
                        methods.push(ContractMethodInfo {
                            name: m.name.clone(),
                            sig: FnSig { params, ret },
                            wheres,
                            has_default: !m.body.is_empty(),
                            body: m.body.clone(),
                        });
                    }
                    if let Some(ci) = self.prog.contracts.get_mut(&canon) {
                        ci.methods = methods;
                    }
                    self.cur_contract_canon = None;
                }
            }
        }
    }

    fn register_canes(&mut self) {
        let files = self.prog.files.clone();
        for (fi, file) in files.iter().enumerate() {
            self.cur_file_idx = fi;
            for it in &file.items {
                match it {
                    Item::Cane(c) => {
                        let canon = format!("{}.{}", file.set_name, c.name);
                        let mut tparams = HashMap::new();
                        for tp in &c.type_params {
                            tparams.insert(tp.clone(), Ty::Gen(tp.clone()));
                        }
                        let wheres = self.resolve_wheres(&c.wheres, &tparams);
                        let saved_wheres = std::mem::replace(&mut self.cur_wheres, wheres.clone());
                        let params = self.resolve_params(&c.params, &tparams);
                        let ret = self.resolve_type(&c.ret, &tparams);
                        if contains_lock_guard(&ret) {
                            self.err_at(
                                &file.file,
                                c.span,
                                "lock guard cannot escape a cane return; use mutex-with/rwlock-*-with or keep the guard in scope",
                            );
                        }
                        self.cur_wheres = saved_wheres;
                        if c.ret.name() == "Self" {
                            self.err_at(&file.file, c.span, "Self is only valid inside contracts and implementations");
                        }
                        let info = CaneInfo {
                            canon: canon.clone(),
                            short: c.name.clone(),
                            set: file.set_name.clone(),
                            type_params: c.type_params.clone(),
                            sig: FnSig { params, ret },
                            wheres,
                            is_unsafe: c.is_unsafe,
                            def: c.clone(),
                            view_deps: vec![],
                            is_extern: false,
                            abi: String::new(),
                        };
                        self.prog.canes.insert(canon, info);
                    }
                    Item::Extern(e) => {
                        let canon = format!("{}.{}", file.set_name, e.name);
                        let tparams = HashMap::new();
                        let mut params = Vec::new();
                        for (n, t) in &e.params {
                            let ty = self.resolve_type(t, &tparams);
                            params.push(ParamInfo { name: n.clone(), mode: Mode::View, ty });
                        }
                        let ret = self.resolve_type(&e.ret, &tparams);
                        let def = CaneDef {
                            name: e.name.clone(),
                            type_params: vec![],
                            params: vec![],
                            ret: TypeExpr::Infer,
                            wheres: vec![],
                            body: vec![],
                            is_unsafe: true,
                            span: e.span,
                        };
                        let info = CaneInfo {
                            canon: canon.clone(),
                            short: e.name.clone(),
                            set: file.set_name.clone(),
                            type_params: vec![],
                            sig: FnSig { params, ret },
                            wheres: vec![],
                            is_unsafe: true,
                            def,
                            view_deps: vec![],
                            is_extern: true,
                            abi: e.abi.clone(),
                        };
                        self.prog.canes.insert(canon, info);
                    }
                    Item::Const { name, ty, value, span } => {
                        let canon = format!("{}.{}", file.set_name, name);
                        let tparams = HashMap::new();
                        let resolved = ty.as_ref().map(|t| self.resolve_type(t, &tparams));
                        self.prog.consts.insert(
                            canon.clone(),
                            ConstInfo {
                                canon,
                                name: name.clone(),
                                set: file.set_name.clone(),
                                ty: resolved.unwrap_or(Ty::Error),
                                value: value.clone(),
                                span: *span,
                            },
                        );
                        let _ = span;
                    }
                    Item::Static { name, ty, value, span } => {
                        let canon = format!("{}.{}", file.set_name, name);
                        let tparams = HashMap::new();
                        let resolved = self.resolve_type(ty, &tparams);
                        self.prog.statics.insert(
                            canon.clone(),
                            ConstInfo {
                                canon,
                                name: name.clone(),
                                set: file.set_name.clone(),
                                ty: resolved,
                                value: value.clone(),
                                span: *span,
                            },
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    fn register_impls(&mut self) {
        let files = self.prog.files.clone();
        for (fi, file) in files.iter().enumerate() {
            self.cur_file_idx = fi;
            for it in &file.items {
                if let Item::Implement(imp) = it {
                    let contract_canon = match self.prog.contract_by_short.get(&imp.contract) {
                        Some(c) => c.clone(),
                        None => {
                            self.err_at(&file.file, imp.span, format!("unknown contract '{}'", imp.contract));
                            continue;
                        }
                    };
                    let contract = self.prog.contracts.get(&contract_canon).cloned().unwrap();
                    // collect implicit type params in impl type
                    let mut tparams: HashMap<String, Ty> = HashMap::new();
                    collect_impl_gens(&imp.ty, &mut tparams);
                    for ca in &imp.contract_args {
                        collect_impl_gens(ca, &mut tparams);
                    }
                    // A short uppercase name that resolves to a declared blueprint is a type, not a generic param.
                    tparams.retain(|k, _| !self.prog.bp_by_short.contains_key(k));
                    let ty = self.resolve_type(&imp.ty, &tparams);
                    let contract_args_resolved: Vec<Ty> = imp
                        .contract_args
                        .iter()
                        .map(|t| self.resolve_type(t, &tparams))
                        .collect();
                    if !imp.contract_args.is_empty() && !contract.type_params.is_empty() && contract_args_resolved.len() != contract.type_params.len() {
                        self.err_at(
                            &file.file,
                            imp.span,
                            format!(
                                "contract '{}' expects {} type argument(s), got {}",
                                imp.contract,
                                contract.type_params.len(),
                                contract_args_resolved.len()
                            ),
                        );
                    }
                    // Orphan/local coherence check.
                    let contract_set = contract.set.clone();
                    let type_set = impl_owner_set(&self.prog, &ty);
                    if file.set_name != contract_set && file.set_name != type_set {
                        let req = if contract_set == type_set {
                            format!("set '{}'", contract_set)
                        } else {
                            format!("set '{}' or set '{}'", contract_set, type_set)
                        };
                        self.err_at(
                            &file.file,
                            imp.span,
                            format!(
                                "orphan implementation of contract '{}' (set '{}') for type '{}' (set '{}'); implement it in {}",
                                imp.contract,
                                contract_set,
                                ty_display(&ty),
                                type_set,
                                req
                            ),
                        );
                    }
                    if contract.short == "Transfer" || contract.short == "Share" {
                        if !imp.is_unsafe {
                            self.err_at(
                                &file.file,
                                imp.span,
                                format!("{} marker implementation must use unsafe-implement", contract.short),
                            );
                        }
                        if !imp.contract_args.is_empty() {
                            self.err_at(
                                &file.file,
                                imp.span,
                                format!("{} marker contract takes no type arguments", contract.short),
                            );
                        }
                        let local_ok = match &ty {
                            Ty::Named(canon, _) => self
                                .prog
                                .blueprints
                                .get(canon)
                                .map(|bp| bp.set == file.set_name)
                                .unwrap_or(false),
                            _ => false,
                        };
                        if !local_ok {
                            self.err_at(
                                &file.file,
                                imp.span,
                                format!(
                                    "{} can only be implemented for a local user blueprint with unsafe-implement",
                                    contract.short
                                ),
                            );
                        }
                    }
                    self.cur_contract_canon = Some(contract_canon.clone());
                    self.cur_impl_assoc.clear();
                    let wheres = self.resolve_wheres(&imp.wheres, &tparams);
                    let saved_wheres_impl = std::mem::replace(&mut self.cur_wheres, wheres.clone());
                    let mut assoc_map: HashMap<String, Ty> = HashMap::new();
                    let mut seen_assoc: HashSet<String> = HashSet::new();
                    for ab in &imp.associated {
                        if !contract.associated.iter().any(|a| a == &ab.name) {
                            self.err_at(
                                &file.file,
                                ab.span,
                                format!("contract '{}' has no associated type '{}'", imp.contract, ab.name),
                            );
                            continue;
                        }
                        if !seen_assoc.insert(ab.name.clone()) {
                            self.err_at(&file.file, ab.span, format!("duplicate associated binding '{}'", ab.name));
                            continue;
                        }
                        let bty = self.resolve_type(&ab.ty, &tparams);
                        assoc_map.insert(ab.name.clone(), bty);
                        let resolved_bty = self.resolve(&assoc_map[&ab.name]);
                        self.cur_impl_assoc.insert(ab.name.clone(), resolved_bty);
                    }
                    for an in &contract.associated {
                        if !assoc_map.contains_key(an) {
                            self.err_at(
                                &file.file,
                                imp.span,
                                format!(
                                    "implementation of '{}' for {} is missing associated type '{}'",
                                    imp.contract,
                                    ty_display(&ty),
                                    an
                                ),
                            );
                        }
                    }
                    // Self in method types resolves to impl ty
                    let mut method_tparams = tparams.clone();
                    method_tparams.insert("Self".to_string(), ty.clone());
                    let mut methods: HashMap<String, ImplMethod> = HashMap::new();
                    for m in &imp.methods {
                        let mut mt = method_tparams.clone();
                        for tp in &m.type_params {
                            mt.insert(tp.clone(), Ty::Gen(tp.clone()));
                        }
                        let mw = self.resolve_wheres(&m.wheres, &mt);
                        let mut all_w = wheres.clone();
                        all_w.extend(mw);
                        let saved_mw = std::mem::replace(&mut self.cur_wheres, all_w);
                        let params = self.resolve_params(&m.params, &mt);
                        let ret = self.resolve_type(&m.ret, &mt);
                        if contains_lock_guard(&ret) {
                            self.err_at(
                                &file.file,
                                m.span,
                                "lock guard cannot escape a cane return; use mutex-with/rwlock-*-with or keep the guard in scope",
                            );
                        }
                        self.cur_wheres = saved_mw;
                        if !contract.methods.iter().any(|cm| cm.name == m.name) {
                            self.err_at(&file.file, m.span, format!("contract '{}' has no method '{}'", imp.contract, m.name));
                            continue;
                        }
                        methods.insert(
                            m.name.clone(),
                            ImplMethod {
                                def: m.clone(),
                                sig: FnSig { params, ret },
                                type_params: m.type_params.clone(),
                            },
                        );
                    }
                    // Inherit default methods from contract.
                    for cm in &contract.methods {
                        if !methods.contains_key(&cm.name) {
                            if cm.has_default {
                                let def = CaneDef {
                                    name: cm.name.clone(),
                                    type_params: vec![],
                                    params: vec![],
                                    ret: TypeExpr::Infer,
                                    wheres: vec![],
                                    body: clone_body_fresh(&cm.body),
                                    is_unsafe: false,
                                    span: imp.span,
                                };
                                let mut smap = HashMap::new();
                                smap.insert("Self".to_string(), ty.clone());
                                let sig = FnSig {
                                    params: cm
                                        .sig
                                        .params
                                        .iter()
                                        .map(|p| ParamInfo {
                                            name: p.name.clone(),
                                            mode: p.mode,
                                            ty: rewrite_assoc_for_impl(
                                                &subst_ty(&p.ty, &smap),
                                                &ty,
                                                &contract_canon,
                                                &assoc_map,
                                            ),
                                        })
                                        .collect(),
                                    ret: rewrite_assoc_for_impl(
                                        &subst_ty(&cm.sig.ret, &smap),
                                        &ty,
                                        &contract_canon,
                                        &assoc_map,
                                    ),
                                };
                                methods.insert(
                                    cm.name.clone(),
                                    ImplMethod {
                                        def,
                                        sig,
                                        type_params: vec![],
                                    },
                                );
                            } else {
                                self.err_at(&file.file, imp.span, format!("implementation of '{}' for {} is missing method '{}'", imp.contract, ty_display(&ty), cm.name));
                            }
                        }
                    }
                    self.cur_contract_canon = None;
                    self.cur_impl_assoc.clear();
                    self.cur_wheres = saved_wheres_impl;
                    if imp.contract == "Release" {
                        for (mname, mm) in &methods {
                            if mname != "release" {
                                continue;
                            }
                            let release_sig_ok = mm.sig.params.len() == 1
                                && mm.sig.params[0].mode == Mode::Edit
                                && self.prog.resolve_ty(&mm.sig.ret) == Ty::Unit
                                && mm.type_params.is_empty();
                            if !release_sig_ok {
                                self.err_at(
                                    &file.file,
                                    mm.def.span,
                                    "Release cane must have signature ((self (edit Self))) -> ()",
                                );
                            }
                        }
                    }
                    if contract.short == "Error-From" {
                        if contract_args_resolved.len() != 1 {
                            self.err_at(
                                &file.file,
                                imp.span,
                                "Error-From implementation requires one target type argument, e.g. (implement (Error-From Problem) Text ...)",
                            );
                        }
                        if let Some(mm) = methods.get("error-from") {
                            let target_ok = if let Some(t) = contract_args_resolved.first() {
                                self.resolve(&mm.sig.ret) == self.resolve(t)
                            } else {
                                true
                            };
                            let ok = mm.sig.params.len() == 1
                                && mm.sig.params[0].mode == Mode::Take
                                && self.resolve(&mm.sig.params[0].ty) == self.resolve(&ty)
                                && target_ok;
                            if !ok {
                                self.err_at(
                                    &file.file,
                                    mm.def.span,
                                    "Error-From cane must have signature ((self (take Self))) -> Target returning the target error type",
                                );
                            }
                        }
                    }
                    let mut tp_names: Vec<String> = tparams.keys().cloned().collect();
                    tp_names.sort();
                    let key = if contract_args_resolved.is_empty() {
                        format!("{}@{}", imp.contract, ty_display(&ty))
                    } else {
                        format!(
                            "{}<{}>@{}",
                            imp.contract,
                            contract_args_resolved
                                .iter()
                                .map(ty_display)
                                .collect::<Vec<_>>()
                                .join(","),
                            ty_display(&ty)
                        )
                    };
                    if self.prog.impls.iter().any(|x| x.key == key) {
                        self.err_at(&file.file, imp.span, format!("overlapping implementation {}", key));
                        continue;
                    }
                    let mut overlap_with: Option<usize> = None;
                    for (idx, prev) in self.prog.impls.iter().enumerate() {
                        if prev.contract_canon == contract_canon
                            && impl_heads_overlap(
                                &prev.ty,
                                &prev.contract_args,
                                &ty,
                                &contract_args_resolved,
                            )
                        {
                            overlap_with = Some(idx);
                            break;
                        }
                    }
                    if let Some(idx) = overlap_with {
                        let prev = &self.prog.impls[idx];
                        let pf = self.prog.file_of_set.get(&prev.set).copied().unwrap_or(0);
                        let pfile = self.prog.files.get(pf).map(|f| f.file.clone()).unwrap_or_else(|| prev.set.clone());
                        self.err_at(
                            &file.file,
                            imp.span,
                            format!(
                                "overlapping implementation of '{}' for {}; previous implementation at {}:{}:{}",
                                imp.contract,
                                ty_display(&ty),
                                pfile,
                                prev.span.line,
                                prev.span.col
                            ),
                        );
                        continue;
                    }
                    if imp.contract == "Copy" {
                        if let Ty::Named(canon, _) = &ty {
                            if let Some(bp) = self.prog.blueprints.get_mut(canon) {
                                bp.is_copy = true;
                            }
                        } else {
                            self.err_at(&file.file, imp.span, "Copy can only be implemented for user blueprints");
                        }
                    }
                    self.prog.impls.push(ImplInfo {
                        key,
                        contract: imp.contract.clone(),
                        contract_canon,
                        contract_args: contract_args_resolved,
                        ty,
                        type_params: tp_names,
                        wheres,
                        associated: assoc_map,
                        methods,
                        set: file.set_name.clone(),
                        span: imp.span,
                        is_unsafe: imp.is_unsafe,
                    });
                }
            }
        }
    }

    fn initialize_builtins(&mut self) {
        // nothing extra: builtins are dispatched by name in check_call
    }

    // ------------------------------------------------------------------
    // Type body checking
    // ------------------------------------------------------------------

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }
    fn pop_scope(&mut self) {
        self.scopes.pop();
    }
    fn bind_local(&mut self, name: &str, b: LocalBinding, span: Span, allow_shadow: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            if scope.contains_key(name) && !allow_shadow {
                // checked by caller for messaging
            }
            scope.insert(name.to_string(), b);
        } else {
            self.err(span, "internal: no scope");
        }
    }
    fn lookup_local(&self, name: &str) -> Option<LocalBinding> {
        for scope in self.scopes.iter().rev() {
            if let Some(b) = scope.get(name) {
                return Some(b.clone());
            }
        }
        None
    }
    fn lookup_local_mut(&mut self, name: &str) -> Option<&mut LocalBinding> {
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                return scope.get_mut(name);
            }
        }
        None
    }

    fn check_all_bodies(&mut self) {
        // consts / statics first so their types are known to canes
        let consts: Vec<ConstInfo> = self.prog.consts.values().cloned().collect();
        for c in consts {
            let fi = *self.prog.file_of_set.get(&c.set).unwrap_or(&0);
            self.cur_file_idx = fi;
            self.scopes.clear();
            self.push_scope();
            self.cur_cane_ret = Some(c.ty.clone());
            self.cur_wheres.clear();
            self.cur_type_params.clear();
            self.cur_self_ty = None;
            self.unsafe_depth = 0;
            self.loop_stack.clear();
            self.break_types.clear();
            let vt = self.check_expr(&c.value);
            if c.ty == Ty::Error {
                let t = self.resolve(&vt);
                if let Some(ci) = self.prog.consts.get_mut(&c.canon) {
                    ci.ty = t;
                }
            } else if !self.coerce(&c.value, vt, c.ty.clone()) {
                let span = c.value.span;
                self.err(span, "const value does not match its declared type");
            }
            self.pop_scope();
        }
        let statics: Vec<ConstInfo> = self.prog.statics.values().cloned().collect();
        for c in statics {
            let fi = *self.prog.file_of_set.get(&c.set).unwrap_or(&0);
            self.cur_file_idx = fi;
            self.scopes.clear();
            self.push_scope();
            self.cur_cane_ret = Some(c.ty.clone());
            self.cur_wheres.clear();
            self.cur_type_params.clear();
            self.cur_self_ty = None;
            self.unsafe_depth = 0;
            self.loop_stack.clear();
            self.break_types.clear();
            let vt = self.check_expr(&c.value);
            if !self.coerce(&c.value, vt, c.ty.clone()) {
                let span = c.value.span;
                self.err(span, "static value does not match its declared type");
            }
            self.pop_scope();
        }
        // canes
        let canons: Vec<String> = self.prog.canes.keys().cloned().collect();
        for canon in canons {
            let info = self.prog.canes.get(&canon).cloned().unwrap();
            if info.is_extern {
                continue;
            }
            let fi = *self.prog.file_of_set.get(&info.set).unwrap_or(&0);
            self.cur_file_idx = fi;
            self.check_cane_body(&info, None);
        }
        // contract defaults
        let contracts: Vec<ContractInfo> = self.prog.contracts.values().cloned().collect();
        for c in contracts {
            let fi = *self.prog.file_of_set.get(&c.set).unwrap_or(&0);
            self.cur_file_idx = fi;
            for m in &c.methods {
                if m.has_default {
                    self.check_method_default(&c, m);
                }
            }
        }
        // impl methods
        let impls = self.prog.impls.clone();
        for (ii, imp) in impls.iter().enumerate() {
            let fi = *self.prog.file_of_set.get(&imp.set).unwrap_or(&0);
            self.cur_file_idx = fi;
            let contract = self.prog.contracts.get(&imp.contract_canon).cloned().unwrap();
            let names: Vec<String> = imp.methods.keys().cloned().collect();
            for mname in names {
                let m = imp.methods.get(&mname).cloned().unwrap();
                self.check_impl_method(imp, &contract, &mname, &m);
            }
            let _ = ii;
        }
        // tests
        let files = self.prog.files.clone();
        for (fi, file) in files.iter().enumerate() {
            self.cur_file_idx = fi;
            for it in &file.items {
                if let Item::Test { name, body, span } = it {
                    self.scopes.clear();
                    self.cur_cane_ret = Some(Ty::Unit);
                    self.cur_wheres.clear();
                    self.cur_type_params.clear();
                    self.cur_self_ty = None;
                    self.unsafe_depth = 0;
                    self.loop_stack.clear();
                    self.break_types.clear();
                    self.push_scope();
                    let t = self.check_body(body);
                    if !t.is_unit() && !t.is_never() && !t.is_error() {
                        self.err_at(&file.file, *span, format!("test '{}' must evaluate to ()", name));
                    }
                    self.pop_scope();
                    self.prog.tests.push(TestInfo {
                        file: file.file.clone(),
                        set: file.set_name.clone(),
                        name: name.clone(),
                        body: body.clone(),
                    });
                }
            }
        }
    }

    fn setup_body_params(&mut self, params: &[ParamInfo], ret: &Ty, wheres: &[BoundInfo], type_params: &[String], self_ty: Option<Ty>) {
        self.scopes.clear();
        self.push_scope();
        self.cur_cane_ret = Some(ret.clone());
        self.cur_wheres = wheres.to_vec();
        self.cur_type_params = type_params.to_vec();
        self.cur_self_ty = self_ty;
        self.unsafe_depth = 0;
        self.loop_stack.clear();
        self.break_types.clear();
        self.in_generic_body = !type_params.is_empty();
        for p in params {
            let ty = match p.mode {
                Mode::View => {
                    if self.ty_is_copy(&p.ty) {
                        p.ty.clone()
                    } else {
                        Ty::View(Box::new(p.ty.clone()))
                    }
                }
                Mode::Edit => Ty::Edit(Box::new(p.ty.clone())),
                Mode::Take => p.ty.clone(),
            };
            let decl_id = self.next_decl;
            self.next_decl += 1;
            self.bind_local(
                &p.name,
                LocalBinding { ty, mutable: p.mode == Mode::Edit, is_param: true, mode: p.mode, decl_id },
                Span::new(1, 1),
                true,
            );
        }
    }

    fn check_cane_body(&mut self, info: &CaneInfo, _self_ty: Option<Ty>) {
        self.check_cane_def(&info.def, &info.sig, &info.wheres, &info.type_params, None, Some(&info.canon));
    }

    fn check_cane_def(
        &mut self,
        def: &CaneDef,
        sig: &FnSig,
        wheres: &[BoundInfo],
        type_params: &[String],
        self_ty: Option<Ty>,
        canon: Option<&str>,
    ) {
        let mut tps = type_params.to_vec();
        for t in &def.type_params {
            if !tps.contains(t) {
                tps.push(t.clone());
            }
        }
        self.setup_body_params(&sig.params, &sig.ret, wheres, &tps, self_ty);
        if def.is_unsafe {
            self.unsafe_depth += 1;
        }
        let body_ty = self.check_body_with_expected(&def.body, Some(sig.ret.clone()));
        if !self.coerce_body(&def.body, body_ty, sig.ret.clone(), def.span) {
            self.err(def.span, format!("cane '{}' body type does not match return type {}", def.name, ty_display(&sig.ret)));
        }
        if def.is_unsafe {
            self.unsafe_depth -= 1;
        }
        self.pop_scope();
        if let Some(c) = canon {
            // region scheme computed by borrow pass; placeholder here
            let _ = c;
        }
    }

    fn check_method_default(&mut self, contract: &ContractInfo, m: &ContractMethodInfo) {
        let mut tps = contract.type_params.clone();
        tps.push("Self".into());
        // self param typed as view Self; use Gen("Self")
        let sig = m.sig.clone();
        let mut def = CaneDef {
            name: m.name.clone(),
            type_params: vec![],
            params: vec![],
            ret: TypeExpr::Infer,
            wheres: vec![],
            body: m.body.clone(),
            is_unsafe: false,
            span: Span::new(1, 1),
        };
        def.name = m.name.clone();
        self.cur_contract_canon = Some(contract.canon.clone());
        self.cur_impl_assoc.clear();
        let mut ws = m.wheres.clone();
        let mut bound_args: Vec<Ty> = contract.type_params.iter().map(|tp| Ty::Gen(tp.clone())).collect();
        bound_args.push(Ty::Gen("Self".into()));
        ws.push(BoundInfo { contract: contract.short.clone(), args: bound_args });
        self.check_cane_def(&def, &sig, &ws, &tps, Some(Ty::Gen("Self".into())), None);
        self.cur_contract_canon = None;
        self.cur_impl_assoc.clear();
    }

    fn check_impl_method(&mut self, imp: &ImplInfo, _contract: &ContractInfo, mname: &str, m: &ImplMethod) {
        let mut tps = imp.type_params.clone();
        for t in &m.type_params {
            if !tps.contains(t) {
                tps.push(t.clone());
            }
        }
        // The impl method def may not carry explicit type params on self; build a temporary CaneDef with body.
        let def = CaneDef {
            name: mname.to_string(),
            type_params: m.type_params.clone(),
            params: vec![],
            ret: TypeExpr::Infer,
            wheres: vec![],
            body: m.def.body.clone(),
            is_unsafe: m.def.is_unsafe,
            span: m.def.span,
        };
        self.cur_contract_canon = Some(imp.contract_canon.clone());
        self.cur_impl_assoc = imp.associated.clone();
        self.check_cane_def(&def, &m.sig, &imp.wheres, &tps, Some(imp.ty.clone()), None);
        self.cur_contract_canon = None;
        self.cur_impl_assoc.clear();
    }

    fn coerce_body(&mut self, body: &[Expr], actual: Ty, expected: Ty, span: Span) -> bool {
        if body.is_empty() {
            let a = self.resolve(&actual);
            let e = self.resolve(&expected);
            if a == Ty::Unit || e == Ty::Unit || a == Ty::Never || e == Ty::Never {
                return true;
            }
            self.err(span, format!("expected {} but the body is empty", ty_display(&e)));
            return false;
        }
        let last = body.last().unwrap();
        let ok = self.coerce(last, actual.clone(), expected.clone());
        if !ok {
            let a = self.resolve(&actual);
            let e = self.resolve(&expected);
            self.err(span, format!("expected {} but found {}", ty_display(&e), ty_display(&a)));
        }
        ok
    }

    fn find_entry(&mut self) {
        if let Some(c) = self.prog.canes.values().find(|c| c.short == "main" && c.set != "Prelude") {
            let ret = c.sig.ret.clone();
            let ok_ret = ret.is_unit()
                || ret == Ty::i64()
                || matches!(&ret, Ty::Named(n, args) if n == "Prelude.Outcome" && !args.is_empty() && (args[0].is_unit() || args[0].is_error()));
            if !ok_ret && !ret.is_error() {
                // be permissive but record entry
            }
            self.prog.entry = Some(c.canon.clone());
        }
    }

    // ------------------------------------------------------------------
    // Unification
    // ------------------------------------------------------------------

    fn resolve(&mut self, t: &Ty) -> Ty {
        match t {
            Ty::Var(v) => {
                if let Some(Some(b)) = self.subs.get(*v as usize).cloned() {
                    let r = self.resolve(&b);
                    self.subs[*v as usize] = Some(r.clone());
                    r
                } else {
                    t.clone()
                }
            }
            Ty::Named(n, args) => Ty::Named(n.clone(), args.iter().map(|a| self.resolve(a)).collect()),
            Ty::Assoc { contract, self_ty, name } => {
                let st = self.resolve(self_ty);
                self.normalize_assoc_ty(contract, &st, name)
            }
            Ty::View(t) => Ty::View(Box::new(self.resolve(t))),
            Ty::Edit(t) => Ty::Edit(Box::new(self.resolve(t))),
            Ty::Any(c, args) => Ty::Any(c.clone(), args.iter().map(|a| self.resolve(a)).collect()),
            Ty::Task(t) => Ty::Task(Box::new(self.resolve(t))),
            Ty::Range(t) => Ty::Range(Box::new(self.resolve(t))),
            Ty::Cane(ps, r) => Ty::Cane(
                ps.iter().map(|(m, t)| (*m, self.resolve(t))).collect(),
                Box::new(self.resolve(r)),
            ),
            _ => t.clone(),
        }
    }

    fn occurs(&mut self, v: u32, t: &Ty) -> bool {
        match self.resolve(t) {
            Ty::Var(x) => x == v,
            Ty::Named(_, args) | Ty::Any(_, args) => {
                args.iter().any(|a| self.occurs(v, a))
            }
            Ty::Assoc { self_ty, .. } => self.occurs(v, self_ty.as_ref()),
            Ty::View(t) | Ty::Edit(t) | Ty::Task(t) | Ty::Range(t) => self.occurs(v, &t),
            Ty::Cane(ps, r) => ps.iter().any(|(_, t)| self.occurs(v, t)) || self.occurs(v, &r),
            _ => false,
        }
    }

    fn unify(&mut self, a: &Ty, b: &Ty) -> bool {
        let a = self.resolve(a);
        let b = self.resolve(b);
        if a == b {
            return true;
        }
        match (&a, &b) {
            (Ty::Never, _) | (_, Ty::Never) => true,
            (Ty::Error, _) | (_, Ty::Error) => true,
            (Ty::Var(v), _) => {
                if self.occurs(*v, &b) {
                    return false;
                }
                self.subs[*v as usize] = Some(b);
                true
            }
            (_, Ty::Var(v)) => {
                if self.occurs(*v, &a) {
                    return false;
                }
                self.subs[*v as usize] = Some(a);
                true
            }
            (Ty::Named(n1, a1), Ty::Named(n2, a2)) => {
                if n1 != n2 || a1.len() != a2.len() {
                    return false;
                }
                let mut ok = true;
                for (x, y) in a1.iter().zip(a2.iter()) {
                    if !self.unify(x, y) {
                        ok = false;
                    }
                }
                ok
            }
            (Ty::Int(w1), Ty::Int(w2)) => w1 == w2,
            (Ty::Float(w1), Ty::Float(w2)) => w1 == w2,
            (Ty::Assoc { contract: c1, self_ty: s1, name: n1 }, Ty::Assoc { contract: c2, self_ty: s2, name: n2 }) => {
                c1 == c2 && n1 == n2 && self.unify(s1, s2)
            }
            (Ty::View(x), Ty::View(y)) | (Ty::Edit(x), Ty::Edit(y)) => self.unify(x, y),
            (Ty::Task(x), Ty::Task(y)) => self.unify(x, y),
            (Ty::Range(x), Ty::Range(y)) => self.unify(x, y),
            (Ty::Any(c1, a1), Ty::Any(c2, a2)) => {
                if c1 != c2 || a1.len() != a2.len() {
                    return false;
                }
                a1.iter().zip(a2.iter()).all(|(x, y)| self.unify(x, y))
            }
            (Ty::Cane(p1, r1), Ty::Cane(p2, r2)) => {
                if p1.len() != p2.len() {
                    return false;
                }
                for ((m1, t1), (m2, t2)) in p1.iter().zip(p2.iter()) {
                    if m1 != m2 || !self.unify(t1, t2) {
                        return false;
                    }
                }
                self.unify(r1, r2)
            }
            _ => false,
        }
    }

    fn unify_join(&mut self, a: &Ty, b: &Ty) -> Ty {
        let ra = self.resolve(a);
        let rb = self.resolve(b);
        if ra == Ty::Never {
            return rb;
        }
        if rb == Ty::Never {
            return ra;
        }
        if ra == Ty::Unit && rb == Ty::Unit {
            return Ty::Unit;
        }
        if !self.unify(&ra, &rb) {
            // allow joining view with owned Copy
            if ra.is_view_like() && ra.deref().is_copy() && self.unify(ra.deref(), &rb) {
                return self.resolve(ra.deref());
            }
            if rb.is_view_like() && rb.deref().is_copy() && self.unify(&ra, rb.deref()) {
                return self.resolve(&ra);
            }
            return Ty::Error;
        }
        self.resolve(&ra)
    }

    fn is_unsuffixed_int(&self, e: &Expr) -> bool {
        matches!(e.kind, ExprKind::Int(_, None))
    }
    fn is_unsuffixed_float(&self, e: &Expr) -> bool {
        matches!(e.kind, ExprKind::Float(_, None))
    }

    fn coerce(&mut self, expr: &Expr, actual: Ty, expected: Ty) -> bool {
        let exp = self.resolve(&expected);
        if let Some(_) = self.int_lit_value(expr) {
            if let Ty::Int(w) = &exp {
                self.prog.expr_ty.insert(expr.id, exp.clone());
                let v = self.int_lit_value(expr).unwrap();
                if !int_fits(v, *w) {
                    self.err(expr.span, format!("integer literal {} does not fit in {}", v, w.name()));
                }
                return true;
            }
        }
        if self.is_unsuffixed_float(expr) {
            if let Ty::Float(_) = &exp {
                self.prog.expr_ty.insert(expr.id, exp.clone());
                return true;
            }
        }
        let act = self.resolve(&actual);
        if self.unify(&act, &exp) {
            return true;
        }
        if act.is_view_like() {
            let inner = act.deref().clone();
            if self.unify(&inner, &exp) {
                return true;
            }
        }
        if exp.is_view_like() {
            let inner = exp.deref().clone();
            if self.unify(&act, &inner) {
                return true;
            }
        }
        if act.is_view_like() && exp.is_view_like() {
            let ai = act.deref().clone();
            let ei = exp.deref().clone();
            if self.unify(&ai, &ei) {
                return true;
            }
        }
        // Concrete value coerced to a dynamic contract handle (any Contract).
        if let Ty::Any(contract, exp_args) = &exp {
            let exp_args: Vec<Ty> = exp_args.iter().map(|a| self.resolve(a)).collect();
            let inner = self.resolve(act.deref());
            if let Ty::Any(actual_contract, actual_args) = &inner {
                if self.same_contract(contract, actual_contract)
                    && actual_args.len() == exp_args.len()
                {
                    let mut ok = true;
                    for (a, b) in actual_args.iter().zip(exp_args.iter()) {
                        let ar = self.resolve(a);
                        let br = self.resolve(b);
                        if matches!(ar, Ty::Error) || matches!(br, Ty::Error) {
                            continue;
                        }
                        if ar != br && !self.unify(&ar, &br) {
                            ok = false;
                            break;
                        }
                    }
                    if ok {
                        return true;
                    }
                }
                return false;
            }
            let ci = match self.resolve_contract_info(contract) {
                Some(c) => c,
                None => return false,
            };
            let total = ci.type_params.len() + ci.associated.len();
            if exp_args.len() != total && !exp_args.iter().any(|t| matches!(t, Ty::Error)) {
                return false;
            }
            let targs: Vec<Ty> = exp_args.iter().take(ci.type_params.len()).cloned().collect();
            let assoc: Vec<Ty> = exp_args.iter().skip(ci.type_params.len()).cloned().collect();
            if self
                .impl_matches_contract_args(contract, &inner, &targs, Some(&assoc))
                .is_some()
            {
                return true;
            }
        }
        false
    }

    fn int_lit_value(&self, e: &Expr) -> Option<i128> {
        if let ExprKind::Int(v, None) = &e.kind {
            Some(*v)
        } else {
            None
        }
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    fn set_ty(&mut self, e: &Expr, ty: Ty) -> Ty {
        self.prog.expr_ty.insert(e.id, ty.clone());
        ty
    }

    fn check_body(&mut self, body: &[Expr]) -> Ty {
        let mut last = Ty::Unit;
        for e in body {
            last = self.check_expr(e);
        }
        last
    }

    fn check_block(&mut self, body: &[Expr]) -> Ty {
        self.push_scope();
        let t = self.check_body(body);
        self.pop_scope();
        t
    }

    fn check_expr(&mut self, e: &Expr) -> Ty {
        let ty = self.check_expr_inner(e);
        self.set_ty(e, ty)
    }

    fn find_error_from(&mut self, source: &Ty, target: &Ty, span: Span) -> Option<TryConversion> {
        let contract_canon = match self.prog.contract_by_short.get("Error-From") {
            Some(c) => c.clone(),
            None => return None,
        };
        let mut matches: Vec<(usize, HashMap<String, Ty>)> = Vec::new();
        let impls = self.prog.impls.clone();
        for (idx, imp) in impls.iter().enumerate() {
            if imp.contract_canon != contract_canon {
                continue;
            }
            let mut m = HashMap::new();
            if !match_impl_ty(&imp.ty, source, &mut m) {
                continue;
            }
            let target_ty = if let Some(a) = imp.contract_args.first() {
                subst_ty(a, &m)
            } else if let Some(mm) = imp.methods.get("error-from") {
                subst_ty(&mm.sig.ret, &m)
            } else {
                Ty::Error
            };
            let target_r = self.resolve(&target_ty);
            let target_r = self.resolve(&target_r);
            if target_r == *target || self.unify(&target_r, target) {
                matches.push((idx, m));
            }
        }
        if matches.len() == 1 {
            let (idx, subst) = matches.remove(0);
            return Some(TryConversion {
                impl_idx: Some(idx),
                subst,
                source: source.clone(),
                target: target.clone(),
            });
        }
        if matches.len() > 1 {
            let mut names = Vec::new();
            for (idx, _) in &matches {
                let imp = &self.prog.impls[*idx];
                names.push(format!("{} for {}", imp.contract, ty_display(&imp.ty)));
            }
            self.err(
                span,
                format!(
                    "ambiguous Error-From conversion from {} to {}: candidates {}",
                    ty_display(source),
                    ty_display(target),
                    names.join(", ")
                ),
            );
            return None;
        }
        // Generic contexts: accept a matching `(where (Error-From Target Source))` bound.
        let st = self.resolve(source);
        let tt = self.resolve(target);
        for b in self.cur_wheres.clone() {
            let bcanon = self
                .prog
                .contract_by_short
                .get(&b.contract)
                .cloned()
                .unwrap_or_else(|| b.contract.clone());
            if bcanon != contract_canon {
                continue;
            }
            if b.args.len() >= 2 {
                let bt = self.resolve(&b.args[0]);
                let bs = self.resolve(&b.args[1]);
                if bt == tt && bs == st {
                    return Some(TryConversion {
                        impl_idx: None,
                        subst: HashMap::new(),
                        source: source.clone(),
                        target: target.clone(),
                    });
                }
            }
        }
        None
    }

    fn check_expr_with_expected(&mut self, e: &Expr, expected: Option<Ty>) -> Ty {
        let prev = std::mem::replace(&mut self.expected_type, expected);
        let ty = self.check_expr(e);
        self.expected_type = prev;
        ty
    }

    fn check_body_with_expected(&mut self, body: &[Expr], expected: Option<Ty>) -> Ty {
        if body.is_empty() {
            return Ty::Unit;
        }
        let mut last = Ty::Unit;
        for (i, e) in body.iter().enumerate() {
            if i + 1 == body.len() {
                last = self.check_expr_with_expected(e, expected.clone());
            } else {
                last = self.check_expr(e);
            }
        }
        last
    }

    fn resolve_forced(&mut self, t: Ty) -> Ty {
        self.resolve(&t)
    }

    fn check_expr_inner(&mut self, e: &Expr) -> Ty {
        match &e.kind {
            ExprKind::Unit => Ty::Unit,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Char(_) => Ty::Char,
            ExprKind::Text(_) => Ty::Text,
            ExprKind::Bytes(_) => Ty::Bytes,
            ExprKind::Int(_, suffix) => {
                let w = match suffix.as_deref() {
                    Some(s) => IntWidth::from_suffix(s).unwrap_or(IntWidth::I64),
                    None => IntWidth::I64,
                };
                Ty::Int(w)
            }
            ExprKind::Float(_, suffix) => {
                let w = match suffix.as_deref() {
                    Some("f32") => FloatWidth::F32,
                    _ => FloatWidth::F64,
                };
                Ty::Float(w)
            }
            ExprKind::Var(name) => self.check_var(e, name),
            ExprKind::Call(callee, args) => self.check_call(e, callee, args),
            ExprKind::Let { mutable, name, ty, value } => {
                let declared = ty.as_ref().map(|t| {
                    let mut tparams = HashMap::new();
                    for tp in &self.cur_type_params {
                        tparams.insert(tp.clone(), Ty::Gen(tp.clone()));
                    }
                    if let Some(st) = &self.cur_self_ty {
                        tparams.insert("Self".to_string(), st.clone());
                    }
                    self.resolve_type(t, &tparams)
                });
                let vt = if let Some(dt) = &declared {
                    self.check_expr_with_expected(value, Some(dt.clone()))
                } else {
                    self.check_expr(value)
                };
                let bind_ty = if let Some(dt) = declared {
                    if !self.coerce(value, vt.clone(), dt.clone()) {
                        let a = self.resolve(&vt);
                        let d = self.resolve(&dt);
                        self.err(e.span, format!("binding '{}' declared as {} but value has type {}", name, ty_display(&d), ty_display(&a)));
                    }
                    let d = self.resolve(&dt);
                    self.prog.let_decl_ty.insert(e.id, d.clone());
                    d
                } else {
                    vt.clone()
                };
                if let Some(scope) = self.scopes.last() {
                    if scope.contains_key(name) {
                        self.err(e.span, format!("cannot shadow '{}' in the same scope", name));
                    }
                }
                let decl_id = self.next_decl;
                self.next_decl += 1;
                self.prog.let_decl_ids.insert(e.id, decl_id);
                // Do not bind views of temporaries as mutable values etc.; checker keeps type.
                self.bind_local(
                    name,
                    LocalBinding { ty: bind_ty, mutable: *mutable, is_param: false, mode: Mode::Take, decl_id },
                    e.span,
                    false,
                );
                Ty::Unit
            }
            ExprKind::Put { object, field, value } => {
                let vt = self.check_expr(value);
                let binding = match self.lookup_local(object) {
                    Some(b) => b,
                    None => {
                        self.err(e.span, format!("put! target '{}' is not a local binding", object));
                        return Ty::Unit;
                    }
                };
                self.prog.put_decl_ids.insert(e.id, binding.decl_id);
                if !binding.mutable {
                    self.err(e.span, format!("'{}' is not mutable; declare it with var or pass it as edit", object));
                }
                if binding.ty.is_view_like() && !matches!(binding.ty, Ty::Edit(_)) {
                    self.err(e.span, format!("cannot write through the read-only view '{}'", object));
                }
                if let Some(fname) = field {
                    let obj_ty = binding.ty.clone();
                    let inner = self.resolve(obj_ty.deref());
                    match &inner {
                        Ty::Named(canon, targs) => {
                            let bp = self.prog.blueprints.get(canon).cloned();
                            match bp.and_then(|b| {
                                let fields = match &b.kind {
                                    BlueprintKindInfo::Record(f) => Some(f.clone()),
                                    _ => None,
                                };
                                fields.map(|fs| (b, fs))
                            }) {
                                Some((b, fs)) => {
                                    if let Some(f) = fs.iter().find(|f| &f.name == fname) {
                                        let mut map = HashMap::new();
                                        for (i, tp) in b.type_params.iter().enumerate() {
                                            map.insert(tp.clone(), targs.get(i).cloned().unwrap_or(Ty::Error));
                                        }
                                        self.check_field_visibility(&b, fname, e.span, "put!");
                                        let fty = subst_ty(&f.ty, &map);
                                        if !self.coerce(value, vt, fty) {
                                            self.err(e.span, format!("put! value does not match field '{}'", fname));
                                        }
                                    } else {
                                        self.err(e.span, format!("blueprint '{}' has no field '{}'", b.short, fname));
                                    }
                                }
                                None => self.err(e.span, format!("type {} has no editable fields", ty_display(&inner))),
                            }
                        }
                        other => self.err(e.span, format!("cannot set field '{}' on {}", fname, ty_display(&other))),
                    }
                } else if !self.coerce(value, vt, binding.ty.clone()) {
                    self.err(e.span, format!("put! value does not match type of '{}'", object));
                }
                Ty::Unit
            }
            ExprKind::Get { object, field } => {
                let ot = self.check_expr(object);
                let inner = self.resolve(ot.deref());
                match inner {
                    Ty::Named(canon, targs) => {
                        let bp = match self.prog.blueprints.get(&canon).cloned() {
                            Some(b) => b,
                            None => return Ty::Error,
                        };
                        let fields = match &bp.kind {
                            BlueprintKindInfo::Record(f) => f.clone(),
                            BlueprintKindInfo::Choice(_) => {
                                self.err(e.span, format!("cannot use get on choice blueprint '{}'", bp.short));
                                return Ty::Error;
                            }
                        };
                        match fields.iter().find(|f| &f.name == field) {
                            Some(f) => {
                                self.check_field_visibility(&bp, field, e.span, "get");
                                let mut map = HashMap::new();
                                for (i, tp) in bp.type_params.iter().enumerate() {
                                    map.insert(tp.clone(), targs.get(i).cloned().unwrap_or(Ty::Error));
                                }
                                let fty = subst_ty(&f.ty, &map);
                                if ot.is_view_like() && !self.ty_is_copy(&fty) {
                                    Ty::View(Box::new(fty))
                                } else {
                                    fty
                                }
                            }
                            None => {
                                self.err(e.span, format!("blueprint '{}' has no field '{}'", bp.short, field));
                                Ty::Error
                            }
                        }
                    }
                    other => {
                        self.err(e.span, format!("get expects a record, found {}", ty_display(&other)));
                        Ty::Error
                    }
                }
            }
            ExprKind::If { cond, then_branch, else_branch } => {
                let ct = self.check_expr(cond);
                let cr = self.resolve(&ct);
                if !(cr == Ty::Bool || cr == Ty::Error || cr == Ty::Never) {
                    self.err(cond.span, format!("if condition must be Bool, found {}", ty_display(&cr)));
                }
                let tt = self.check_expr(then_branch);
                let et = self.check_expr(else_branch);
                let joined = self.unify_join(&tt, &et);
                if joined == Ty::Error {
                    let rt = self.resolve(&tt);
                    let re = self.resolve(&et);
                    self.err(e.span, format!("if branches have different types: {} and {}", ty_display(&rt), ty_display(&re)));
                }
                joined
            }
            ExprKind::Do(body) => self.check_block(body),
            ExprKind::Match { scrutinee, arms } => {
                let st = self.check_expr(scrutinee);
                let mut result = Ty::Never;
                let mut first = true;
                let st_inner = self.resolve(st.deref());
                for arm in arms {
                    self.push_scope();
                    let mut bindings: Vec<(String, Ty, Span)> = Vec::new();
                    self.check_pattern(&arm.pattern, st_inner.clone(), &mut bindings);
                    for (name, ty, sp) in bindings {
                        let decl_id = self.next_decl;
                        self.next_decl += 1;
                        if self.scopes.last().unwrap().contains_key(&name) {
                            self.err(sp, format!("duplicate binding '{}' in pattern", name));
                        }
                        self.bind_local(
                            &name,
                            LocalBinding { ty, mutable: false, is_param: false, mode: Mode::Take, decl_id },
                            sp,
                            true,
                        );
                    }
                    if let Some(g) = &arm.guard {
                        let gt = self.check_expr(g);
                        let gr = self.resolve(&gt);
                        if !(gr == Ty::Bool || gr == Ty::Error) {
                            self.err(g.span, format!("match guard must be Bool, found {}", ty_display(&gr)));
                        }
                    }
                    let bt = self.check_body(&arm.body);
                    if first {
                        result = bt;
                        first = false;
                    } else {
                        let j = self.unify_join(&result, &bt);
                        if j == Ty::Error {
                            self.err(arm.span, "match arms have incompatible types");
                        } else {
                            result = j;
                        }
                    }
                    self.pop_scope();
                }
                if arms.is_empty() {
                    result = Ty::Never;
                }
                self.check_exhaustive(e, st_inner, arms);
                result
            }
            ExprKind::While { cond, body } => {
                let ct = self.check_expr(cond);
                let cr = self.resolve(&ct);
                if !(cr == Ty::Bool || cr == Ty::Error) {
                    self.err(cond.span, "while condition must be Bool");
                }
                self.loop_stack.push(Ty::Unit);
                self.break_types.push(vec![]);
                self.check_block(body);
                let breaks = self.break_types.pop().unwrap();
                for b in breaks {
                    let r = self.resolve(&b);
                    if !(r == Ty::Unit || r == Ty::Never || r == Ty::Error) {
                        self.err(e.span, "break value in while loop must be ()");
                    }
                }
                self.loop_stack.pop();
                Ty::Unit
            }
            ExprKind::Loop { body } => {
                let result_ty = self.fresh_var();
                self.loop_stack.push(result_ty.clone());
                self.break_types.push(vec![]);
                self.check_block(body);
                let breaks = self.break_types.pop().unwrap();
                self.loop_stack.pop();
                if breaks.is_empty() {
                    // loop without break: Never unless context expects unit
                    Ty::Never
                } else {
                    let mut acc = breaks[0].clone();
                    for b in &breaks[1..] {
                        acc = self.unify_join(&acc, b);
                    }
                    self.resolve(&acc)
                }
            }
            ExprKind::For { pattern, iter, body } => {
                let it = self.check_expr(iter);
                let it_inner = it.deref().clone();
                let ir = self.resolve(&it_inner);
                let mut elem_ty = match &ir {
                    Ty::Range(t) => (**t).clone(),
                    Ty::Named(canon, args) if canon == "Prelude.List" || canon == "Prelude.Array" => {
                        args.first().cloned().unwrap_or(Ty::Error)
                    }
                    Ty::Error => Ty::Error,
                    _ => Ty::Error,
                };
                if elem_ty == Ty::Error && !matches!(ir, Ty::Error) {
                    let mut found = None;
                    let impls = self.prog.impls.clone();
                    for (idx, imp) in impls.iter().enumerate() {
                        if imp.contract != "Iterator" {
                            continue;
                        }
                        let mut m = HashMap::new();
                        if match_impl_ty(&imp.ty, &ir, &mut m) {
                            if let Some(method) = imp.methods.get("next") {
                                let mut map = m.clone();
                                map.insert("Self".to_string(), imp.ty.clone());
                                let ret = self.resolve(&subst_ty(&method.sig.ret, &map));
                                if let Ty::Named(c, args) = &ret {
                                    if c == "Prelude.Maybe" && args.len() == 1 {
                                        found = Some((idx, m, args[0].clone()));
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    if let Some((idx, m, elem)) = found {
                        self.prog.call_impls.insert(e.id, idx);
                        self.prog.call_substs.insert(e.id, m);
                        elem_ty = elem;
                    } else {
                        self.err(iter.span, format!("for expects a range, list, array, or Iterator implementation, found {}", ty_display(&ir)));
                    }
                }
                self.push_scope();
                let mut bindings = Vec::new();
                self.check_pattern(pattern, elem_ty, &mut bindings);
                for (name, ty, sp) in bindings {
                    let decl_id = self.next_decl;
                    self.next_decl += 1;
                    self.bind_local(
                        &name,
                        LocalBinding { ty, mutable: false, is_param: false, mode: Mode::Take, decl_id },
                        sp,
                        true,
                    );
                }
                self.loop_stack.push(Ty::Unit);
                self.break_types.push(vec![]);
                let _ = self.check_body(body);
                let breaks = self.break_types.pop().unwrap();
                for b in breaks {
                    let r = self.resolve(&b);
                    if !(r == Ty::Unit || r == Ty::Never || r == Ty::Error) {
                        self.err(e.span, "break value in for loop must be ()");
                    }
                }
                self.loop_stack.pop();
                self.pop_scope();
                Ty::Unit
            }
            ExprKind::Break(v) => {
                if self.loop_stack.is_empty() {
                    self.err(e.span, "break outside of a loop");
                    return Ty::Never;
                }
                let ty = if let Some(v) = v {
                    let vt = self.check_expr(v);
                    if let Some(expected) = self.loop_stack.last().cloned() {
                        if !self.coerce(v, vt.clone(), expected.clone()) {
                            self.err(e.span, "break value does not match the loop result type");
                        }
                    }
                    vt
                } else {
                    Ty::Unit
                };
                self.break_types.last_mut().unwrap().push(ty);
                Ty::Never
            }
            ExprKind::Continue => {
                if self.loop_stack.is_empty() {
                    self.err(e.span, "continue outside of a loop");
                }
                Ty::Never
            }
            ExprKind::Return(v) => {
                let vt = match v {
                    Some(v) => {
                        let expected = self.cur_cane_ret.clone().unwrap_or(Ty::Unit);
                        let t = self.check_expr_with_expected(v, Some(expected.clone()));
                        let exp_r = self.resolve(&expected);
                        if !self.coerce(v, t.clone(), expected) {
                            let t_r = self.resolve(&t);
                            self.err(e.span, format!("return type mismatch: expected {}, found {}", ty_display(&exp_r), ty_display(&t_r)));
                        }
                        t
                    }
                    None => {
                        if let Some(expected) = self.cur_cane_ret.clone() {
                            let exp_r = self.resolve(&expected);
                            if !exp_r.is_unit() && !exp_r.is_error() {
                                self.err(e.span, format!("return without a value in a cane returning {}", ty_display(&exp_r)));
                            }
                        }
                        Ty::Unit
                    }
                };
                let _ = vt;
                Ty::Never
            }
            ExprKind::Lambda { params, ret, wheres, body } => {
                let mut tparams = HashMap::new();
                for tp in &self.cur_type_params {
                    tparams.insert(tp.clone(), Ty::Gen(tp.clone()));
                }
                if let Some(s) = &self.cur_self_ty {
                    tparams.insert("Self".to_string(), s.clone());
                }
                let mut pinfos = Vec::new();
                let wbounds = self.resolve_wheres(wheres, &tparams);
                let saved_wheres_res = std::mem::replace(&mut self.cur_wheres, wbounds.clone());
                for p in params {
                    let ty = match &p.ty {
                        TypeExpr::Infer => self.fresh_var(),
                        _ => self.resolve_type(&p.ty, &tparams),
                    };
                    pinfos.push(ParamInfo { name: p.name.clone(), mode: p.mode, ty });
                }
                let rty = match ret {
                    TypeExpr::Infer => self.fresh_var(),
                    _ => self.resolve_type(ret, &tparams),
                };
                self.cur_wheres = saved_wheres_res;
                // check closure body in a nested function context, keeping outer scopes visible for captures
                let saved_ret = self.cur_cane_ret.clone();
                let saved_wheres = std::mem::replace(&mut self.cur_wheres, wbounds.clone());
                let saved_loop = std::mem::take(&mut self.loop_stack);
                let saved_breaks = std::mem::take(&mut self.break_types);
                let saved_tps = self.cur_type_params.clone();
                self.setup_capture_scopes(&pinfos);
                self.cur_cane_ret = Some(rty.clone());
                let body_ty = self.check_body_with_expected(body, Some(rty.clone()));
                if let Some(last) = body.last() {
                    if !self.coerce(last, body_ty.clone(), rty.clone()) {
                        let r = self.resolve(&rty);
                        let b = self.resolve(&body_ty);
                        self.err(e.span, format!("closure returns {} but declares {}", ty_display(&b), ty_display(&r)));
                    }
                }
                self.pop_scope();
                self.cur_cane_ret = saved_ret;
                self.cur_wheres = saved_wheres;
                self.loop_stack = saved_loop;
                self.break_types = saved_breaks;
                self.cur_type_params = saved_tps;
                let ps: Vec<(Mode, Ty)> = pinfos.iter().map(|p| (p.mode, p.ty.clone())).collect();
                Ty::Cane(ps, Box::new(self.resolve(&rty)))
            }
            ExprKind::Try(inner) => {
                let it = self.check_expr(inner);
                let ir = self.resolve(it.deref());
                let (ok_ty, err_ty) = match &ir {
                    Ty::Named(n, args) if n == "Prelude.Outcome" && args.len() == 2 => {
                        (args[0].clone(), args[1].clone())
                    }
                    Ty::Error => return Ty::Error,
                    other => {
                        self.err(e.span, format!("? expects an Outcome, found {}", ty_display(other)));
                        return Ty::Error;
                    }
                };
                let ret = self.cur_cane_ret.clone().unwrap_or(Ty::Unit);
                let ret_r = self.resolve(&ret);
                match &ret_r {
                    Ty::Named(n, args) if n == "Prelude.Outcome" && args.len() == 2 => {
                        let e2 = args[1].clone();
                        let er = self.resolve(&err_ty);
                        let e2r = self.resolve(&e2);
                        if er != e2r && !self.unify(&er, &e2r) {
                            match self.find_error_from(&er, &e2r, e.span) {
                                Some(conv) => {
                                    self.prog.try_conversions.insert(e.id, conv);
                                }
                                None => {
                                    if er != Ty::Error && e2r != Ty::Error {
                                        self.err(e.span, format!("? cannot convert error {} into {}", ty_display(&er), ty_display(&e2r)));
                                    }
                                }
                            }
                        }
                    }
                    Ty::Error => {}
                    other => {
                        self.err(e.span, format!("? requires the enclosing cane to return Outcome, but it returns {}", ty_display(other)));
                    }
                }
                ok_ty
            }
            ExprKind::Unsafe(body) => {
                self.unsafe_depth += 1;
                let t = self.check_block(body);
                self.unsafe_depth -= 1;
                t
            }
            ExprKind::Spawn(inner) => {
                let it = self.check_expr(inner);
                let ir = self.resolve(&it);
                match ir {
                    Ty::Cane(ps, r) if ps.is_empty() => Ty::Task(r),
                    Ty::Error => Ty::Error,
                    other => {
                        self.err(e.span, format!("spawn expects a zero-argument cane, found {}", ty_display(&other)));
                        Ty::Error
                    }
                }
            }
            ExprKind::Await(inner) => {
                let held_guards: Vec<String> = self
                    .scopes
                    .iter()
                    .flat_map(|scope| scope.iter())
                    .filter_map(|(name, b)| {
                        let ty = self.prog.resolve_ty(&b.ty);
                        if contains_lock_guard(&ty) && !self.released_guards.contains(&b.decl_id) {
                            Some(name.clone())
                        } else {
                            None
                        }
                    })
                    .collect();
                for name in held_guards {
                    self.err(
                        e.span,
                        format!(
                            "cannot await while holding lock guard `{}`; use mutex-with/rwlock-*-with or release the guard first",
                            name
                        ),
                    );
                }
                let it = self.check_expr(inner);
                let ir = self.resolve(&it);
                match ir {
                    Ty::Task(t) => (*t).clone(),
                    Ty::Error => Ty::Error,
                    other => {
                        self.err(e.span, format!("await expects a Task, found {}", ty_display(&other)));
                        Ty::Error
                    }
                }
            }
        }
    }

    fn setup_capture_scopes(&mut self, params: &[ParamInfo]) {
        // Keep the outer scopes visible (closures capture them) but add a parameter scope.
        self.push_scope();
        self.cur_cane_ret = Some(Ty::Unit); // will be overwritten by caller logic? set from body ret below
        for p in params {
            let ty = match p.mode {
                Mode::View => {
                    if self.ty_is_copy(&p.ty) {
                        p.ty.clone()
                    } else {
                        Ty::View(Box::new(p.ty.clone()))
                    }
                }
                Mode::Edit => Ty::Edit(Box::new(p.ty.clone())),
                Mode::Take => p.ty.clone(),
            };
            let decl_id = self.next_decl;
            self.next_decl += 1;
            self.bind_local(
                &p.name,
                LocalBinding { ty, mutable: p.mode == Mode::Edit, is_param: true, mode: p.mode, decl_id },
                Span::new(1, 1),
                true,
            );
        }
    }

    fn resolve_contract_info(&self, selector: &str) -> Option<ContractInfo> {
        if let Some(rest) = selector.strip_prefix("@crips:") {
            if let Some((set, item)) = rest.rsplit_once(':') {
                if let Some(si) = self.prog.sets.get(set) {
                    if let Some(SetItem::Contract(canon)) = si.items.get(item) {
                        return self.prog.contracts.get(canon).cloned();
                    }
                }
            }
            return None;
        }
        if let Some(rest) = selector.strip_prefix("@crips-import:") {
            if let Some((set, item)) = rest.rsplit_once(':') {
                if let Some(si) = self.prog.sets.get(set) {
                    if set != "Prelude" && !si.exports.contains(item) {
                        return None;
                    }
                    if let Some(SetItem::Contract(canon)) = si.items.get(item) {
                        return self.prog.contracts.get(canon).cloned();
                    }
                }
            }
            return None;
        }
        if let Some(ci) = self.prog.contracts.get(selector) {
            return Some(ci.clone());
        }
        let short = selector.rsplit('.').next().unwrap_or(selector);
        self.prog
            .contract_by_short
            .get(short)
            .or_else(|| self.prog.contract_by_short.get(selector))
            .and_then(|c| self.prog.contracts.get(c))
            .cloned()
    }

    fn contract_accessible(&self, canon: &str) -> bool {
        let ci = match self.prog.contracts.get(canon) {
            Some(c) => c,
            None => return false,
        };
        let ctx = match self.prog.contexts.get(self.cur_file_idx) {
            Some(c) => c,
            None => return true,
        };
        if ci.set == ctx.set || ci.set == "Prelude" {
            return true;
        }
        if let Some((set, item)) = ctx.imports.get(&ci.short) {
            if set == &ci.set && item == &ci.short {
                if let Some(si) = self.prog.sets.get(set) {
                    return si.exports.contains(item);
                }
            }
        }
        false
    }

    fn same_contract(&self, a: &str, b: &str) -> bool {
        if a == b {
            return true;
        }
        match (self.resolve_contract_info(a), self.resolve_contract_info(b)) {
            (Some(ca), Some(cb)) => ca.canon == cb.canon,
            _ => {
                let sa = a.rsplit('.').next().unwrap_or(a);
                let sb = b.rsplit('.').next().unwrap_or(b);
                sa == sb
            }
        }
    }

    fn impl_matches_contract_args(
        &self,
        contract: &str,
        ty: &Ty,
        contract_args: &[Ty],
        assoc_args: Option<&[Ty]>,
    ) -> Option<(usize, HashMap<String, Ty>)> {
        let short = contract.rsplit('.').next().unwrap_or(contract);
        if short == "Transfer" {
            if crate::ty::is_transfer_ctx(ty, &self.prog.blueprints, &self.prog.impls, &self.cur_wheres) {
                return Some((usize::MAX, HashMap::new()));
            }
            return None;
        }
        if short == "Share" {
            if crate::ty::is_share_ctx(ty, &self.prog.blueprints, &self.prog.impls, &self.cur_wheres) {
                return Some((usize::MAX, HashMap::new()));
            }
            return None;
        }
        let ci = self.resolve_contract_info(contract);
        let resolvable_ty = |t: &Ty| {
            matches!(t, Ty::Error | Ty::Var(_) | Ty::Gen(_))
        };
        for (idx, imp) in self.prog.impls.iter().enumerate() {
            if let Some(c) = &ci {
                if imp.contract_canon != c.canon {
                    continue;
                }
            } else if imp.contract != contract && imp.contract_canon != contract && imp.contract != short {
                continue;
            }
            let mut map = HashMap::new();
            if !match_impl_ty(&imp.ty, ty, &mut map) {
                continue;
            }
            if let Some(c) = &ci {
                if contract_args.len() != c.type_params.len() {
                    if !contract_args.iter().any(|t| matches!(t, Ty::Error)) {
                        continue;
                    }
                }
                if !c.type_params.is_empty() {
                    if imp.contract_args.len() != c.type_params.len() {
                        continue;
                    }
                    let mut ok = true;
                    for (pat, actual) in imp.contract_args.iter().zip(contract_args.iter()) {
                        if resolvable_ty(actual) {
                            continue;
                        }
                        if !match_impl_ty(pat, actual, &mut map) {
                            ok = false;
                            break;
                        }
                    }
                    if !ok {
                        continue;
                    }
                }
                if let Some(assoc_expected) = assoc_args {
                    if assoc_expected.len() != c.associated.len() {
                        if !assoc_expected.iter().any(|t| matches!(t, Ty::Error)) {
                            continue;
                        }
                    }
                    let mut ok = true;
                    for (ai, an) in c.associated.iter().enumerate() {
                        let actual = match assoc_expected.get(ai) {
                            Some(t) => t,
                            None => {
                                ok = false;
                                break;
                            }
                        };
                        if resolvable_ty(actual) {
                            continue;
                        }
                        let pat = match imp.associated.get(an) {
                            Some(p) => p,
                            None => {
                                ok = false;
                                break;
                            }
                        };
                        if !match_impl_ty(pat, actual, &mut map) {
                            ok = false;
                            break;
                        }
                    }
                    if !ok {
                        continue;
                    }
                }
            } else if !contract_args.is_empty() || assoc_args.is_some() {
                continue;
            }
            return Some((idx, map));
        }
        None
    }

    fn impl_exists(&self, contract: &str, ty: &Ty) -> bool {
        self.impl_matches_contract_args(contract, ty, &[], None).is_some()
    }

    fn ty_is_copy(&self, ty: &Ty) -> bool {
        let t = self.prog.resolve_ty(ty);
        match &t {
            Ty::Named(c, _) if c == "Prelude.RawPtr" || is_simd_canon(c) => true,
            Ty::Named(c, _) => self.prog.blueprints.get(c).map(|b| b.is_copy).unwrap_or(false),
            other => other.deref().is_copy(),
        }
    }

    fn check_var(&mut self, e: &Expr, name: &str) -> Ty {
        if let Some(b) = self.lookup_local(name) {
            self.prog.resolved.insert(
                e.id,
                Resolve::Local {
                    name: name.to_string(),
                    mutable: b.mutable,
                    is_param: b.is_param,
                    mode: b.mode,
                    decl_id: b.decl_id,
                },
            );
            return b.ty;
        }
        if let Some((canon, item)) = self.resolve_named_item(name, e.span) {
            match item {
                SetItem::Const(c) => {
                    let ci = self.prog.consts.get(&c).cloned();
                    if let Some(ci) = ci {
                        self.prog.resolved.insert(e.id, Resolve::Const { canon: canon.clone() });
                        return ci.ty;
                    }
                }
                SetItem::Static(c) => {
                    let ci = self.prog.statics.get(&c).cloned();
                    if let Some(ci) = ci {
                        self.prog.resolved.insert(e.id, Resolve::Static { canon: canon.clone() });
                        return ci.ty;
                    }
                }
                SetItem::Cane(c) | SetItem::Extern(c) => {
                    if let Some(ci) = self.prog.canes.get(&c).cloned() {
                        self.prog.resolved.insert(e.id, Resolve::Cane { canon: c.clone() });
                        if !ci.type_params.is_empty() {
                            let map: HashMap<String, Ty> = ci
                                .type_params
                                .iter()
                                .map(|tp| (tp.clone(), self.fresh_var()))
                                .collect();
                            let ps = ci
                                .sig
                                .params
                                .iter()
                                .map(|p| (p.mode, subst_ty(&p.ty, &map)))
                                .collect();
                            return Ty::Cane(ps, Box::new(subst_ty(&ci.sig.ret, &map)));
                        }
                        let ps = ci.sig.params.iter().map(|p| (p.mode, p.ty.clone())).collect();
                        return Ty::Cane(ps, Box::new(ci.sig.ret.clone()));
                    }
                }
                SetItem::Blueprint(_) | SetItem::Contract(_) => {
                    self.err(e.span, format!("'{}' is a type, not a value", name));
                    return Ty::Error;
                }
            }
        }
        let expected_bp = self.expected_bp_canon();
        if let Some(ci) = self.resolve_constructor_expected(name, expected_bp.as_deref(), e.span) {
            let ok_vis = self.check_ctor_visibility(&ci, e.span);
            if !ok_vis {
                return Ty::Error;
            }
            // Constructors need arguments unless zero-arg; allow zero-arg as value.
            let bp = self.prog.blueprints.get(&ci.bp_canon).cloned().unwrap();
            let nfields = match (&ci.case, &bp.kind) {
                (Some(c), BlueprintKindInfo::Choice(cases)) => cases.iter().find(|x| &x.name == c).map(|x| x.fields.len()).unwrap_or(0),
                (None, BlueprintKindInfo::Record(f)) => f.len(),
                _ => 0,
            };
            if nfields == 0 {
                let map: HashMap<String, Ty> = bp
                    .type_params
                    .iter()
                    .map(|tp| (tp.clone(), self.fresh_var()))
                    .collect();
                let targs: Vec<Ty> = bp.type_params.iter().map(|tp| map.get(tp).cloned().unwrap_or(Ty::Error)).collect();
                self.prog.resolved.insert(
                    e.id,
                    Resolve::Constructor { blueprint: bp.canon.clone(), case: ci.case.clone(), tag: ci.tag },
                );
                return Ty::Named(bp.canon.clone(), targs);
            }
        }
        self.err(e.span, format!("unknown name '{}'", name));
        Ty::Error
    }

    fn check_call(&mut self, call: &Expr, callee: &Expr, args: &[Expr]) -> Ty {
        if let ExprKind::Var(name) = &callee.kind {
            if let Some((qualifier, method)) = name.split_once("::") {
            if !qualifier.is_empty() && !method.is_empty() && !method.contains("::") {
                if let Some(canon) = self.lookup_blueprint(qualifier) {
                    if self.prog.constructor_by_bp_case(&canon, method).is_some() {
                        let eb = self.expected_bp_canon();
                        if let Some(ci) = self.resolve_constructor_expected(name, eb.as_deref(), callee.span) {
                            self.prog.resolved.insert(
                                callee.id,
                                Resolve::Constructor {
                                    blueprint: ci.bp_canon.clone(),
                                    case: ci.case.clone(),
                                    tag: ci.tag,
                                },
                            );
                            return self.check_ctor_call(call, &ci, args);
                        }
                        return Ty::Error;
                    }
                }
                return self.try_qualified_contract_call(call, qualifier, method, args, callee.span);
            }
        }
            // local binding shadows everything
            if self.lookup_local(name).is_some() {
                let cty = self.check_var(callee, name);
                self.set_ty(callee, cty.clone());
                return self.check_callee_value(call, &cty, args);
            }
            if let Some((_canon, item)) = self.resolve_named_item(name, callee.span) {
                match item {
                    SetItem::Cane(c) | SetItem::Extern(c) => {
                        let ci = self.prog.canes.get(&c).cloned().unwrap();
                        self.prog.resolved.insert(callee.id, Resolve::Cane { canon: c.clone() });
                        return self.check_direct_cane_call(call, &ci, args, callee.span);
                    }
                    SetItem::Blueprint(canon) => {
                        let bp = self.prog.blueprints.get(&canon).cloned().unwrap();
                        let ci = ConstructorInfo { bp_canon: canon, bp_short: bp.short.clone(), case: None, tag: 0 };
                        if !self.check_ctor_visibility(&ci, callee.span) {
                            return Ty::Error;
                        }
                        self.prog.resolved.insert(
                            callee.id,
                            Resolve::Constructor { blueprint: ci.bp_canon.clone(), case: None, tag: 0 },
                        );
                        return self.check_ctor_call(call, &ci, args);
                    }
                    SetItem::Const(_) | SetItem::Static(_) => {
                        let cty = self.check_var(callee, name);
                        return self.check_callee_value(call, &cty, args);
                    }
                    SetItem::Contract(_) => {}
                }
            }
            let eb = self.expected_bp_canon();
            if let Some(ci) = self.resolve_constructor_expected(name, eb.as_deref(), callee.span) {
                if !self.check_ctor_visibility(&ci, callee.span) {
                    return Ty::Error;
                }
                self.prog.resolved.insert(
                    callee.id,
                    Resolve::Constructor { blueprint: ci.bp_canon.clone(), case: ci.case.clone(), tag: ci.tag },
                );
                return self.check_ctor_call(call, &ci, args);
            }
            let has_accessible_ctor = self
                .prog
                .constructors
                .get(name)
                .map(|v| v.iter().any(|c| self.blueprint_accessible(&c.bp_canon)))
                .unwrap_or(false);
            if has_accessible_ctor {
                return Ty::Error;
            }
            if is_builtin_name(name) {
                // set/imported/local blueprints etc. were handled above; contract methods are not builtins
                self.prog.resolved.insert(callee.id, Resolve::Builtin(name.clone()));
                return self.check_builtin_call(call, name, args);
            }
            if let Some(t) = self.try_contract_call(call, name, args, callee.span) {
                return t;
            }
            // maybe callee is a const cane value etc.
            let cty = self.check_var(callee, name);
            self.set_ty(callee, cty.clone());
            return self.check_callee_value(call, &cty, args);
        }
        let cty = self.check_expr(callee);
        self.check_callee_value(call, &cty, args)
    }

    fn check_callee_value(&mut self, call: &Expr, cty: &Ty, args: &[Expr]) -> Ty {
        let ct = self.resolve(cty);
        let ct = match ct {
            Ty::View(inner) | Ty::Edit(inner) => self.resolve(&inner),
            other => other,
        };
        match ct {
            Ty::Cane(ps, ret) => {
                if ps.len() != args.len() {
                    self.err(call.span, format!("cane expects {} argument(s), got {}", ps.len(), args.len()));
                    return (*ret).clone();
                }
                let mut modes = Vec::new();
                for (i, arg) in args.iter().enumerate() {
                    let (mode, pty) = ps[i].clone();
                    modes.push(mode);
                    let at = self.check_expr(arg);
                    let at_r = self.resolve(&at);
                    let pty_r = self.resolve(&pty);
                    match mode {
                        Mode::View => {
                            if !self.coerce(arg, at_r.clone(), pty_r.clone()) && !self.unify(at_r.deref(), &pty_r) {
                                self.err(arg.span, format!("argument {} has type {}, expected {}", i + 1, ty_display(&at_r), ty_display(&pty_r)));
                            }
                        }
                        Mode::Edit => {
                            match &at_r {
                                Ty::Edit(_) => {
                                    if !self.unify(at_r.deref(), &pty_r) {
                                        self.err(arg.span, format!("argument {} has type {}, expected edit {}", i + 1, ty_display(&at_r), ty_display(&pty_r)));
                                    }
                                }
                                Ty::Error | Ty::Never => {}
                                _ => {
                                    if !self.coerce(arg, at_r.clone(), pty_r.clone()) {
                                        self.err(arg.span, format!("argument {} has type {}, expected {}", i + 1, ty_display(&at_r), ty_display(&pty_r)));
                                    }
                                }
                            }
                        }
                        Mode::Take => {
                            if at_r.is_view_like() && !pty_r.is_copy() {
                                self.err(arg.span, "cannot move a view into a take parameter");
                            }
                            if !self.coerce(arg, at_r.clone(), pty_r.clone()) {
                                self.err(arg.span, format!("argument {} has type {}, expected {}", i + 1, ty_display(&at_r), ty_display(&pty_r)));
                            }
                        }
                    }
                }
                self.prog.call_modes.insert(call.id, modes);
                (*ret).clone()
            }
            Ty::Error => {
                for a in args {
                    self.check_expr(a);
                }
                Ty::Error
            }
            other => {
                self.err(call.span, format!("cannot call a value of type {}", ty_display(&other)));
                for a in args {
                    self.check_expr(a);
                }
                Ty::Error
            }
        }
    }

    fn check_direct_cane_call(&mut self, call: &Expr, ci: &CaneInfo, args: &[Expr], span: Span) -> Ty {
        if ci.is_unsafe && self.unsafe_depth == 0 {
            self.err(span, format!("calling unsafe cane '{}' requires an unsafe block", ci.short));
        }
        if ci.sig.params.len() != args.len() {
            self.err(span, format!("cane '{}' expects {} argument(s), got {}", ci.short, ci.sig.params.len(), args.len()));
            for a in args {
                self.check_expr(a);
            }
            return ci.sig.ret.clone();
        }
        let mut map: HashMap<String, Ty> = HashMap::new();
        for tp in &ci.type_params {
            let v = self.fresh_var();
            map.insert(tp.clone(), v);
        }
        let mut modes = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let p = &ci.sig.params[i];
            let pty = subst_ty(&p.ty, &map);
            modes.push(p.mode);
            let at = self.check_expr(arg);
            let at_r = self.resolve(&at);
            let pty_r = self.resolve(&pty);
            match p.mode {
                Mode::View => {
                    if self.coerce(arg, at_r.clone(), pty_r.clone()) {
                    } else if self.unify(at_r.deref(), &pty_r) {
                    } else {
                        self.err(arg.span, format!("argument '{}' of '{}' has type {}, expected {}", p.name, ci.short, ty_display(&at_r), ty_display(&pty_r)));
                    }
                }
                Mode::Edit => match &at_r {
                    Ty::Edit(_) => {
                        if !self.unify(at_r.deref(), &pty_r) {
                            self.err(arg.span, format!("argument '{}' of '{}' has type {}, expected edit {}", p.name, ci.short, ty_display(&at_r), ty_display(&pty_r)));
                        }
                    }
                    Ty::Error | Ty::Never => {}
                    _ => {
                        if !self.coerce(arg, at_r.clone(), pty_r.clone()) {
                            self.err(arg.span, format!("argument '{}' of '{}' has type {}, expected {}", p.name, ci.short, ty_display(&at_r), ty_display(&pty_r)));
                        }
                    }
                },
                Mode::Take => {
                    if at_r.is_view_like() && !pty_r.is_copy() {
                        self.err(arg.span, format!("cannot move a view into take parameter '{}'", p.name));
                    }
                    if !self.coerce(arg, at_r.clone(), pty_r.clone()) {
                        self.err(arg.span, format!("argument '{}' of '{}' has type {}, expected {}", p.name, ci.short, ty_display(&at_r), ty_display(&pty_r)));
                    }
                }
            }
        }
        let ret = subst_ty(&ci.sig.ret, &map);
        // check bounds
        self.check_bounds(&ci.wheres, &map, span, &ci.short);
        self.prog.call_modes.insert(call.id, modes);
        let resolved_subst: HashMap<String, Ty> = map
            .iter()
            .map(|(k, v)| (k.clone(), self.resolve(v)))
            .collect();
        self.prog.call_substs.insert(call.id, resolved_subst);
        self.resolve(&ret)
    }

    fn check_bounds(&mut self, wheres: &[BoundInfo], map: &HashMap<String, Ty>, span: Span, what: &str) {
        for b in wheres {
            let args: Vec<Ty> = b.args.iter().map(|a| subst_ty(a, map)).collect();
            let ci = self.resolve_contract_info(&b.contract);
            let n_tp = ci.as_ref().map(|c| c.type_params.len()).unwrap_or(0);
            let (self_ty, contract_args): (Ty, Vec<Ty>) = if args.is_empty() {
                (Ty::Error, Vec::new())
            } else if n_tp == 0 {
                (args[0].clone(), Vec::new())
            } else if args.len() > 1 {
                let self_ty = args.last().cloned().unwrap_or(Ty::Error);
                let cargs = args[..args.len() - 1].to_vec();
                (self_ty, cargs)
            } else {
                (args[0].clone(), Vec::new())
            };
            let st = self.resolve(&self_ty);
            if matches!(st, Ty::Var(_) | Ty::Error | Ty::Gen(_)) {
                continue; // bound carried by an enclosing generic
            }
            let contract_args: Vec<Ty> = contract_args.iter().map(|t| self.resolve(t)).collect();
            let ok = if n_tp > 0 && contract_args.len() != n_tp {
                false
            } else {
                self.impl_matches_contract_args(&b.contract, &st, &contract_args, None)
                    .is_some()
            };
            if !ok {
                self.err(span, format!("{} requires {} to implement {}", what, ty_display(&st), b.contract));
            }
        }
    }

    fn check_scoped_lock_closure(
        &mut self,
        name: &str,
        guard: &Ty,
        elem: &Ty,
        args: &[Expr],
        resolved: &[Ty],
        want_mode: Option<Mode>,
    ) -> Ty {
        let cty = resolved.get(1).cloned().unwrap_or(Ty::Error);
        let inner = cty.deref().clone();
        match inner {
            Ty::Cane(ps, ret) => {
                if ps.len() != 1 {
                    self.err(args.get(1).map(|a| a.span).unwrap_or(Span::new(1, 1)), format!("{} expects a one-argument closure", name));
                    return (*ret).clone();
                }
                let (mode, pty) = ps[0].clone();
                if let Some(want) = want_mode {
                    if mode != want {
                        self.err(
                            args.get(1).map(|a| a.span).unwrap_or(Span::new(1, 1)),
                            format!("{} closure parameter must use {} mode", name, want.name()),
                        );
                    }
                }
                if !self.unify(pty.deref(), elem) {
                    let pr = self.resolve(pty.deref());
                    self.err(
                        args.get(1).map(|a| a.span).unwrap_or(Span::new(1, 1)),
                        format!("{} closure parameter has type {}, expected {}", name, ty_display(&pr), ty_display(elem)),
                    );
                }
                let _ = guard;
                (*ret).clone()
            }
            Ty::Error => Ty::Error,
            other => {
                self.err(
                    args.get(1).map(|a| a.span).unwrap_or(Span::new(1, 1)),
                    format!("{} expects a closure, found {}", name, ty_display(&other)),
                );
                Ty::Error
            }
        }
    }

    fn check_ctor_call(&mut self, call: &Expr, ci: &ConstructorInfo, args: &[Expr]) -> Ty {
        let bp = match self.prog.blueprints.get(&ci.bp_canon).cloned() {
            Some(b) => b,
            None => return Ty::Error,
        };
        let fields: Vec<FieldInfo> = match (&ci.case, &bp.kind) {
            (None, BlueprintKindInfo::Record(fs)) => fs.clone(),
            (Some(c), BlueprintKindInfo::Choice(cases)) => cases.iter().find(|x| &x.name == c).map(|x| x.fields.clone()).unwrap_or_default(),
            _ => vec![],
        };
        if fields.len() != args.len() {
            self.err(call.span, format!("constructor '{}' expects {} argument(s), got {}", ci.bp_short, fields.len(), args.len()));
        }
        let mut map: HashMap<String, Ty> = HashMap::new();
        for tp in &bp.type_params {
            let v = self.fresh_var();
            map.insert(tp.clone(), v);
        }
        for (i, arg) in args.iter().enumerate() {
            if let Some(f) = fields.get(i) {
                let fty = subst_ty(&f.ty, &map);
                let at = self.check_expr_with_expected(arg, Some(fty.clone()));
                let fty_r = self.resolve(&fty);
                if !self.coerce(arg, at.clone(), fty_r.clone()) {
                    let at_r = self.resolve(&at);
                    self.err(arg.span, format!("argument '{}' of '{}' has type {}, expected {}", f.name, ci.bp_short, ty_display(&at_r), ty_display(&fty_r)));
                }
            } else {
                let _ = self.check_expr(arg);
            }
        }
        // Apply defaults later (after context unification) for still-unresolved params.
        for (i, tp) in bp.type_params.iter().enumerate() {
            if let Some(Some(def)) = bp.defaults.get(i) {
                let cur = self.resolve(&map[tp]);
                if let Ty::Var(v) = cur {
                    let d = subst_ty(def, &map);
                    self.pending_defaults.push((v, d));
                }
            }
        }
        let targs: Vec<Ty> = bp.type_params.iter().map(|tp| self.resolve(&map[tp])).collect();
        let ret = Ty::Named(bp.canon.clone(), targs);
        self.resolve(&ret)
    }

    fn try_contract_call(&mut self, call: &Expr, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        self.try_contract_call_filtered(call, name, args, span, None)
    }

    fn try_contract_call_filtered(
        &mut self,
        call: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
        only_contract: Option<&str>,
    ) -> Option<Ty> {
        let mut contracts: Vec<ContractInfo> = self
            .prog
            .contracts
            .values()
            .filter(|c| {
                only_contract
                    .map(|o| c.canon == o || c.short == o)
                    .unwrap_or_else(|| self.contract_accessible(&c.canon))
                    && c.method(name).is_some()
            })
            .cloned()
            .collect();
        contracts.sort_by(|a, b| a.canon.cmp(&b.canon));
        if contracts.is_empty() {
            return None;
        }
        // Check argument expressions once (no expected types yet).
        let mut arg_tys: Vec<Ty> = Vec::new();
        for a in args {
            arg_tys.push(self.check_expr(a));
        }
        if args.is_empty() {
            self.err(span, format!("contract method '{}' needs a receiver argument", name));
            return Some(Ty::Error);
        }
        let receiver = self.resolve(arg_tys[0].deref());
        let mut applicable: Vec<ContractInfo> = Vec::new();
        for contract in &contracts {
            let method = match contract.method(name) {
                Some(m) => m,
                None => continue,
            };
            if method.sig.params.len() != args.len() {
                continue;
            }
            let mut ok = false;
            match &receiver {
                Ty::Any(cname, _) => {
                    if cname == &contract.short
                        || cname == &contract.canon
                        || cname.rsplit('.').next() == Some(contract.short.as_str())
                    {
                        ok = true;
                    }
                }
                Ty::Gen(g) => {
                    if self.cur_wheres.iter().any(|b| {
                        (b.contract == contract.short || b.contract == contract.canon)
                            && b.args.last().map(|t| t == &Ty::Gen(g.clone())).unwrap_or(false)
                    }) {
                        ok = true;
                    }
                }
                _ => {
                    for imp in &self.prog.impls {
                        if imp.contract != contract.short && imp.contract_canon != contract.canon {
                            continue;
                        }
                        let mut m = HashMap::new();
                        if match_impl_ty(&imp.ty, &receiver.deref().clone(), &mut m) {
                            ok = true;
                            break;
                        }
                    }
                }
            }
            if ok {
                applicable.push(contract.clone());
            }
        }
        if applicable.is_empty() {
            return None;
        }
        if applicable.len() > 1 {
            let mut names = Vec::new();
            for c in &applicable {
                let fi = self.prog.file_of_set.get(&c.set).copied().unwrap_or(0);
                let fp = self.prog.files.get(fi).map(|f| f.file.clone()).unwrap_or_else(|| c.set.clone());
                names.push(format!("{} ({}:{}:{})", c.short, fp, c.span.line, c.span.col));
            }
            self.err(
                span,
                format!(
                    "ambiguous contract method '{}': candidates {}; qualify the call as (Contract::method ...)",
                    name,
                    names.join(", ")
                ),
            );
            return Some(Ty::Error);
        }
        let contracts = applicable;
        // Resolve the single applicable contract.
        for contract in &contracts {
            let method = contract.method(name).unwrap();
            if method.sig.params.len() != args.len() {
                continue;
            }
            let receiver = self.resolve(arg_tys[0].deref());
            // Dynamic dispatch
            if let Ty::Any(cname, cargs) = &receiver {
                if cname == &contract.short
                    || cname == &contract.canon
                    || cname.rsplit('.').next() == Some(contract.short.as_str())
                {
                    if method.has_default == false {}
                    let mut map: HashMap<String, Ty> = HashMap::new();
                    for (i, tp) in contract.type_params.iter().enumerate() {
                        map.insert(tp.clone(), cargs.get(i).cloned().unwrap_or(Ty::Error));
                    }
                    let mut assoc_map: HashMap<String, Ty> = HashMap::new();
                    for (i, an) in contract.associated.iter().enumerate() {
                        if let Some(t) = cargs.get(contract.type_params.len() + i) {
                            assoc_map.insert(an.clone(), t.clone());
                        } else {
                            self.err(
                                span,
                                format!(
                                    "dynamic handle for contract '{}' does not fix associated type '{}'",
                                    contract.short, an
                                ),
                            );
                            assoc_map.insert(an.clone(), Ty::Error);
                        }
                    }
                    map.insert("Self".to_string(), receiver.clone());
                    let ret = rewrite_assoc_any(&subst_ty(&method.sig.ret, &map), &contract.canon, &assoc_map);
                    // if return depends on Self, disallow dynamic dispatch
                    fn contains_self(t: &Ty) -> bool {
                        match t {
                            Ty::Gen(g) => g == "Self",
                            Ty::Named(_, a) | Ty::Any(_, a) => a.iter().any(contains_self),
                            Ty::Assoc { .. } => false,
                            Ty::View(t) | Ty::Edit(t) | Ty::Task(t) | Ty::Range(t) => contains_self(t),
                            Ty::Cane(ps, r) => ps.iter().any(|(_, t)| contains_self(t)) || contains_self(r),
                            _ => false,
                        }
                    }
                    if contains_self(&method.sig.ret) {
                        self.err(span, format!("contract method '{}' returns Self and cannot be dispatched dynamically", name));
                    }
                    let mut modes = Vec::new();
                    for (i, p) in method.sig.params.iter().enumerate().skip(1) {
                        let pty = self.resolve(&rewrite_assoc_any(&subst_ty(&p.ty, &map), &contract.canon, &assoc_map));
                        let at = self.resolve(&arg_tys[i]);
                        if !self.unify(at.deref(), &pty) {
                            self.err(args[i].span, format!("argument {} of '{}' has type {}, expected {}", i + 1, name, ty_display(&at), ty_display(&pty)));
                        }
                    }
                    for p in &method.sig.params {
                        modes.push(p.mode);
                    }
                    self.prog.call_modes.insert(call.id, modes);
                    self.prog.resolved.insert(
                        call.id,
                        Resolve::ContractMethod { contract: contract.short.clone(), method: name.to_string(), dynamic: true, bound: false },
                    );
                    return Some(self.resolve(&ret));
                }
            }
            // Generic bound dispatch: receiver is a Gen type param with matching where bound.
            if let Ty::Gen(g) = &receiver {
                let has_bound = self.cur_wheres.iter().any(|b| {
                    b.contract == contract.short && b.args.last().map(|t| t == &Ty::Gen(g.clone())).unwrap_or(false)
                });
                if has_bound {
                    let mut map: HashMap<String, Ty> = HashMap::new();
                    if let Some(b) = self.cur_wheres.iter().find(|b| b.contract == contract.short && b.args.last().map(|t| t == &Ty::Gen(g.clone())).unwrap_or(false)) {
                        for (i, tp) in contract.type_params.iter().enumerate() {
                            map.insert(tp.clone(), b.args.get(i).cloned().unwrap_or(Ty::Error));
                        }
                    }
                    map.insert("Self".to_string(), receiver.clone());
                    let mut modes = Vec::new();
                    for (i, p) in method.sig.params.iter().enumerate() {
                        let pty = self.resolve(&subst_ty(&p.ty, &map));
                        let at = self.resolve(&arg_tys[i]);
                        if i == 0 {
                            // receiver itself is a view; just check type
                            if !self.unify(at.deref(), &pty) && !pty.is_view_like() {
                                self.err(args[0].span, format!("receiver of '{}' has type {}, expected {}", name, ty_display(&at), ty_display(&pty)));
                            }
                        } else if !self.unify(at.deref(), &pty) {
                            self.err(args[i].span, format!("argument {} of '{}' has type {}, expected {}", i + 1, name, ty_display(&at), ty_display(&pty)));
                        }
                        modes.push(p.mode);
                    }
                    // bounds from contract method wheres
                    let wmap = map.clone();
                    self.check_bounds(&method.wheres, &wmap, span, name);
                    self.prog.call_modes.insert(call.id, modes);
                    let ret = subst_ty(&method.sig.ret, &map);
                    self.prog.resolved.insert(
                        call.id,
                        Resolve::ContractMethod { contract: contract.short.clone(), method: name.to_string(), dynamic: false, bound: true },
                    );
                    return Some(self.resolve(&ret));
                }
            }
            // Static dispatch: find an impl for the receiver type.
            let mut matched: Option<(usize, HashMap<String, Ty>)> = None;
            for (idx, imp) in self.prog.impls.iter().enumerate() {
                if imp.contract != contract.short {
                    continue;
                }
                let mut m = HashMap::new();
                if match_impl_ty(&imp.ty, &receiver.deref().clone(), &mut m) {
                    matched = Some((idx, m));
                    break;
                }
            }
            let (idx, impl_map) = match matched {
                Some(x) => x,
                None => continue,
            };
            let imp = self.prog.impls[idx].clone();
            let m = match imp.methods.get(name) {
                Some(m) => m.clone(),
                None => continue,
            };
            // contract type params map: infer from Self? For generic contracts, map type params from impl? skipped.
            let mut map = impl_map;
            map.insert("Self".to_string(), if imp.ty.is_view_like() { imp.ty.deref().clone() } else { imp.ty.clone() });
            for (i, tp) in contract.type_params.iter().enumerate() {
                if let Some(arg) = imp.contract_args.get(i) {
                    let resolved_arg = subst_ty(arg, &map);
                    map.insert(tp.clone(), resolved_arg);
                } else {
                    map.entry(tp.clone()).or_insert(Ty::Error);
                }
            }
            let mut modes = Vec::new();
            for (i, p) in m.sig.params.iter().enumerate() {
                if i >= args.len() {
                    break;
                }
                let pty = self.resolve(&subst_ty(&p.ty, &map));
                let at = self.resolve(&arg_tys[i]);
                if i == 0 {
                    if !self.unify(at.deref(), &pty) && !pty.is_view_like() {
                        // self param typed view of impl type; ok
                    }
                } else if p.mode == Mode::View {
                    if !(self.coerce(&args[i], at.clone(), pty.clone()) || self.unify(at.deref(), &pty)) {
                        self.err(args[i].span, format!("argument {} of '{}' has type {}, expected {}", i + 1, name, ty_display(&at), ty_display(&pty)));
                    }
                } else if p.mode == Mode::Edit {
                    if !self.unify(at.deref(), &pty) {
                        self.err(args[i].span, format!("argument {} of '{}' has type {}, expected edit {}", i + 1, name, ty_display(&at), ty_display(&pty)));
                    }
                } else if !self.coerce(&args[i], at.clone(), pty.clone()) {
                    self.err(args[i].span, format!("argument {} of '{}' has type {}, expected {}", i + 1, name, ty_display(&at), ty_display(&pty)));
                }
                modes.push(p.mode);
            }
            // bounds check (impl wheres and method wheres)
            self.check_bounds(&imp.wheres, &map, span, name);
            let ret = subst_ty(&m.sig.ret, &map);
            self.prog.call_modes.insert(call.id, modes);
            self.prog.call_impls.insert(call.id, idx);
            let resolved_subst: HashMap<String, Ty> = map
                .iter()
                .map(|(k, v)| (k.clone(), self.resolve(v)))
                .collect();
            self.prog.call_substs.insert(call.id, resolved_subst);
            self.prog.resolved.insert(
                call.id,
                Resolve::ContractMethod { contract: contract.short.clone(), method: name.to_string(), dynamic: false, bound: false },
            );
            return Some(self.resolve(&ret));
        }
        None
    }

    // ------------------------------------------------------------------
    // Builtins
    // ------------------------------------------------------------------

    fn try_qualified_contract_call(
        &mut self,
        call: &Expr,
        qualifier: &str,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Ty {
        let contract = self.resolve_contract_info(qualifier);
        let contract = match contract {
            Some(c) => {
                if !qualifier.starts_with("@crips") && !self.contract_accessible(&c.canon) {
                    self.err(
                        span,
                        format!(
                            "contract '{}' is private to set '{}' or not imported here",
                            c.short, c.set
                        ),
                    );
                    for a in args {
                        self.check_expr(a);
                    }
                    return Ty::Error;
                }
                c
            }
            None => {
                self.err(span, format!("unknown contract '{}' in qualified method call", qualifier));
                for a in args {
                    self.check_expr(a);
                }
                return Ty::Error;
            }
        };
        if contract.method(name).is_none() {
            self.err(
                span,
                format!("contract '{}' has no method '{}'", contract.short, name),
            );
            for a in args {
                self.check_expr(a);
            }
            return Ty::Error;
        }
        let canon = contract.canon.clone();
        match self.try_contract_call_filtered(call, name, args, span, Some(&canon)) {
            Some(t) => t,
            None => {
                self.err(
                    span,
                    format!(
                        "no applicable implementation of '{}' method '{}' for the receiver",
                        contract.short, name
                    ),
                );
                Ty::Error
            }
        }
    }

    fn check_asm_output_place(&mut self, expr: &Expr) -> Result<(), String> {
        let mut cur = expr;
        loop {
            match &cur.kind {
                ExprKind::Var(name) => {
                    if let Some(b) = self.lookup_local(name) {
                        if !b.mutable {
                            return Err(format!(
                                "asm output operand '{}' is not mutable; declare it with var or pass it as edit",
                                name
                            ));
                        }
                        if matches!(b.ty, Ty::View(_)) {
                            return Err(format!("cannot write asm output through read-only view '{}'", name));
                        }
                    } else {
                        return Err("asm output operand must be a mutable variable or edit parameter".into());
                    }
                    return Ok(());
                }
                ExprKind::Get { object, .. } => cur = object,
                _ => return Err("asm output operand must be a mutable variable or field place".into()),
            }
        }
    }

    fn check_asm_call(&mut self, call: &Expr, args: &[Expr]) -> Ty {
        if args.is_empty() {
            self.err(call.span, "asm expects a template text and optional operand clauses");
            return Ty::Unit;
        }
        let template = match &args[0].kind {
            ExprKind::Text(t) => t.clone(),
            _ => {
                self.err(args[0].span, "asm expects a literal text template");
                return Ty::Unit;
            }
        };
        struct Pending {
            kind: AsmOperandKind,
            constraint: String,
            expr: Expr,
            span: Span,
        }
        let mut raw_ops: Vec<Pending> = Vec::new();
        let mut clobbers: Vec<String> = Vec::new();
        for clause in &args[1..] {
            let (tag, parts, tag_span) = match &clause.kind {
                ExprKind::Call(callee, parts) => match &callee.kind {
                    ExprKind::Var(tag) => (tag.clone(), parts.as_slice(), callee.span),
                    _ => {
                        self.err(clause.span, "asm clause must start with a symbol");
                        continue;
                    }
                },
                _ => {
                    self.err(clause.span, "asm operands must be clauses like (in \"r\" value)");
                    continue;
                }
            };
            match tag.as_str() {
                "out" | "in" | "in-out" => {
                    if parts.len() != 2 {
                        self.err(
                            clause.span,
                            format!("asm ({}) expects a constraint text and an operand", tag),
                        );
                        continue;
                    }
                    let constraint = match &parts[0].kind {
                        ExprKind::Text(s) => s.clone(),
                        _ => {
                            self.err(parts[0].span, format!("asm {} constraint must be a literal text", tag));
                            continue;
                        }
                    };
                    let kind = match tag.as_str() {
                        "out" => AsmOperandKind::Out,
                        "in" => AsmOperandKind::In,
                        _ => AsmOperandKind::InOut,
                    };
                    if let Err(msg) = validate_asm_constraint(kind, &constraint) {
                        self.err(parts[0].span, msg);
                    }
                    let expr = parts[1].clone();
                    let t = self.check_expr(&expr);
                    let rt = self.resolve(&t);
                    let scalar = rt.deref().clone();
                    if !asm_scalar_ty(&scalar) {
                        self.err(
                            expr.span,
                            format!("asm operands must have a scalar type, found {}", ty_display(&scalar)),
                        );
                    }
                    if matches!(kind, AsmOperandKind::Out | AsmOperandKind::InOut) {
                        if let Err(msg) = self.check_asm_output_place(&expr) {
                            self.err(expr.span, msg);
                        }
                    } else if asm_constraint_is_pure_memory(&constraint) && asm_place_key(&expr).is_none() {
                        self.err(
                            expr.span,
                            format!(
                                "asm input constraint '{}' requires an addressable variable or field place",
                                constraint
                            ),
                        );
                    }
                    raw_ops.push(Pending { kind, constraint, expr, span: tag_span });
                }
                "clobber" => {
                    if parts.is_empty() {
                        self.err(clause.span, "asm (clobber ...) expects at least one clobber name");
                    }
                    for p in parts {
                        match &p.kind {
                            ExprKind::Text(s) => {
                                if let Err(msg) = validate_asm_clobber(s) {
                                    self.err(p.span, msg);
                                } else {
                                    clobbers.push(s.clone());
                                }
                            }
                            _ => self.err(p.span, "asm clobber names must be literal texts"),
                        }
                    }
                }
                _ => {
                    self.err(
                        clause.span,
                        format!("unknown asm clause '{}'; expected in, out, in-out, or clobber", tag),
                    );
                }
            }
        }
        let out_count = raw_ops
            .iter()
            .filter(|op| matches!(op.kind, AsmOperandKind::Out | AsmOperandKind::InOut))
            .count();
        let in_count = raw_ops.iter().filter(|op| op.kind == AsmOperandKind::In).count();
        let num_operands = out_count + in_count;
        let mut seen_outputs: HashMap<String, Span> = HashMap::new();
        for op in &raw_ops {
            if op.kind == AsmOperandKind::In {
                if let Some(m) = asm_matching_constraint(&op.constraint) {
                    if m >= out_count {
                        self.err(
                            op.expr.span,
                            format!(
                                "asm input matching constraint '{}' must refer to an output operand",
                                op.constraint
                            ),
                        );
                    }
                }
            } else if let Some(key) = asm_place_key(&op.expr) {
                if seen_outputs.contains_key(&key) {
                    self.err(
                        op.expr.span,
                        format!(
                            "asm output place '{}' appears more than once; use one in-out operand instead",
                            key
                        ),
                    );
                } else {
                    seen_outputs.insert(key, op.expr.span);
                }
            }
        }
        if let Err(msg) = validate_asm_template(&template, num_operands) {
            self.err(args[0].span, msg);
        }
        let mut operands: Vec<AsmOperand> = Vec::with_capacity(raw_ops.len());
        let mut next_out = 0usize;
        let mut next_in = out_count;
        for p in raw_ops {
            let operand_index = match p.kind {
                AsmOperandKind::Out | AsmOperandKind::InOut => {
                    let idx = next_out;
                    next_out += 1;
                    idx
                }
                AsmOperandKind::In => {
                    let idx = next_in;
                    next_in += 1;
                    idx
                }
            };
            operands.push(AsmOperand {
                kind: p.kind,
                constraint: p.constraint,
                expr: p.expr,
                span: p.span,
                operand_index,
            });
        }
        self.prog.asm_calls.insert(
            call.id,
            AsmInfo { template, operands, clobbers, num_operands },
        );
        Ty::Unit
    }

    fn check_builtin_call(&mut self, call: &Expr, name: &str, args: &[Expr]) -> Ty {
        if name == "asm" {
            if self.unsafe_depth == 0 {
                self.err(call.span, "calling unsafe builtin 'asm' requires an unsafe block");
            }
            return self.check_asm_call(call, args);
        }
        let arg_tys: Vec<Ty> = args.iter().map(|a| self.check_expr(a)).collect();
        let resolved: Vec<Ty> = arg_tys.iter().map(|t| self.resolve(t)).collect();
        if unsafe_builtin(name) && self.unsafe_depth == 0 {
            self.err(call.span, format!("calling unsafe builtin '{}' requires an unsafe block", name));
        }
        match name {
            "+" | "-" | "*" | "/" | "%" => {
                if args.is_empty() || args.len() > 2 {
                    self.err(call.span, format!("{} expects 1 or 2 arguments", name));
                    return Ty::Error;
                }
                if args.len() == 1 {
                    if name != "-" {
                        self.err(call.span, format!("{} expects 2 arguments", name));
                    }
                    let t = self.adapt_numeric(args, &resolved, 0);
                    return t;
                }
                let t = self.adapt_numeric2(args, &resolved, name);
                if name == "%" {
                    let rt = self.resolve(&t);
                    if !rt.is_int() && !rt.is_error() {
                        self.err(call.span, format!("% requires integers, found {}", ty_display(&rt)));
                    }
                }
                t
            }
            "<" | "<=" | ">" | ">=" => {
                if args.len() != 2 {
                    self.err(call.span, format!("{} expects 2 arguments", name));
                    return Ty::Bool;
                }
                let t = self.adapt_numeric2(args, &resolved, name);
                let rt = self.resolve(&t);
                if !rt.is_numeric() && !rt.is_error() {
                    self.err(call.span, format!("{} requires numbers, found {}", name, ty_display(&rt)));
                }
                Ty::Bool
            }
            "==" | "!=" => {
                if args.len() != 2 {
                    self.err(call.span, format!("{} expects 2 arguments", name));
                    return Ty::Bool;
                }
                if !self.unify_read(&resolved[0], &resolved[1]) {
                    // numeric literal adaptation
                    self.adapt_numeric2(args, &resolved, name);
                }
                Ty::Bool
            }
            "and" | "or" => {
                if args.len() != 2 {
                    self.err(call.span, format!("{} expects 2 arguments", name));
                }
                for (i, t) in resolved.iter().enumerate() {
                    if !(t == &Ty::Bool || t == &Ty::Error) {
                        self.err(args[i].span, format!("{} requires Bool arguments, found {}", name, ty_display(t)));
                    }
                }
                Ty::Bool
            }
            "not" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    if !(t == &Ty::Bool || t == &Ty::Error) {
                        self.err(call.span, "not requires a Bool argument");
                    }
                }
                Ty::Bool
            }
            "min" | "max" => {
                if args.len() != 2 {
                    self.err(call.span, format!("{} expects 2 arguments", name));
                    return Ty::Error;
                }
                self.adapt_numeric2(args, &resolved, name)
            }
            "abs" => {
                self.expect_arity(call, name, args, 1);
                self.adapt_numeric(&args, &resolved, 0)
            }
            "format" => {
                if args.is_empty() {
                    self.err(call.span, "format needs a format text");
                    return Ty::Text;
                }
                let ft = resolved[0].deref().clone();
                if !(ft == Ty::Text || ft == Ty::Error) {
                    self.err(args[0].span, format!("format expects a Text template, found {}", ty_display(&ft)));
                }
                Ty::Text
            }
            "text-len" | "text-trim" | "int->text" | "float->text" => {
                self.expect_arity(call, name, args, 1);
                match name {
                    "text-len" => {
                        self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                        Ty::Int(IntWidth::I64)
                    }
                    "text-trim" => {
                        self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                        Ty::Text
                    }
                    "int->text" => {
                        if let Some(t) = resolved.first() {
                            if !t.is_int() && !t.is_error() {
                                self.err(args[0].span, "int->text expects an integer");
                            }
                        }
                        Ty::Text
                    }
                    _ => {
                        if let Some(t) = resolved.first() {
                            if !t.is_float() && !t.is_error() {
                                self.err(args[0].span, "float->text expects a float");
                            }
                        }
                        Ty::Text
                    }
                }
            }
            "text-from-char" => {
                self.expect_arity(call, name, args, 1);
                self.expect_arg_type(args, &resolved, 0, Ty::Char, name);
                Ty::Text
            }
            "char-code" => {
                self.expect_arity(call, name, args, 1);
                self.expect_arg_type(args, &resolved, 0, Ty::Char, name);
                Ty::Int(IntWidth::I64)
            }
            "text-concat" => {
                for (i, t) in resolved.iter().enumerate() {
                    if !(t.deref() == &Ty::Text || t == &Ty::Error) {
                        self.err(args[i].span, format!("text-concat expects Text arguments, found {}", ty_display(t)));
                    }
                }
                Ty::Text
            }
            "text-contains" | "text-starts-with" | "text-ends-with" => {
                self.expect_arity(call, name, args, 2);
                self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                self.expect_arg_type(args, &resolved, 1, Ty::Text, name);
                Ty::Bool
            }
            "text-slice" => {
                self.expect_arity(call, name, args, 3);
                self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                self.expect_int(args, &resolved, 1, name);
                self.expect_int(args, &resolved, 2, name);
                Ty::Text
            }
            "text-split" => {
                self.expect_arity(call, name, args, 2);
                self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                self.expect_arg_type(args, &resolved, 1, Ty::Text, name);
                Ty::Named("Prelude.List".into(), vec![Ty::Text])
            }
            "print" | "println" | "eprintln" | "debug" => {
                if name == "println" && args.is_empty() {
                    return Ty::Unit;
                }
                if args.len() != 1 {
                    self.err(call.span, format!("{} expects 1 Text argument", name));
                }
                for (i, t) in resolved.iter().enumerate() {
                    if !(t.deref() == &Ty::Text || t == &Ty::Error) {
                        self.err(args[i].span, format!("{} expects Text, found {} (use format)", name, ty_display(t)));
                    }
                }
                Ty::Unit
            }
            "read-file" => {
                self.expect_arity(call, name, args, 1);
                self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                Ty::Named("Prelude.Outcome".into(), vec![Ty::Text, Ty::Named("Prelude.Problem".into(), vec![])])
            }
            "write-file" => {
                self.expect_arity(call, name, args, 2);
                self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                self.expect_arg_type(args, &resolved, 1, Ty::Text, name);
                Ty::Named("Prelude.Outcome".into(), vec![Ty::Unit, Ty::Named("Prelude.Problem".into(), vec![])])
            }
            "args" => {
                self.expect_arity(call, name, args, 0);
                Ty::Named("Prelude.List".into(), vec![Ty::Text])
            }
            "len" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    let inner = t.deref().clone();
                    match &inner {
                        Ty::Text | Ty::Bytes => {}
                        Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Array" => {
                            let _ = a;
                        }
                        Ty::Error => {}
                        other => self.err(args[0].span, format!("len expects a List, Array, Bytes or Text, found {}", ty_display(other))),
                    }
                }
                Ty::Int(IntWidth::I64)
            }
            "empty?" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    let inner = t.deref().clone();
                    match &inner {
                        Ty::Text | Ty::Bytes => {}
                        Ty::Named(c, _) if c == "Prelude.List" || c == "Prelude.Array" => {}
                        Ty::Error => {}
                        other => self.err(args[0].span, format!("empty? expects a List, Array, Bytes or Text, found {}", ty_display(other))),
                    }
                }
                Ty::Bool
            }
            "list" => {
                let elem = self.fresh_var();
                let elem = self.resolve(&elem);
                for (i, t) in resolved.iter().enumerate() {
                    if !self.coerce(&args[i], t.clone(), elem.clone()) {
                        // specialize element type if elem still unbound
                        let er = self.resolve(&elem);
                        if er.is_var() {
                            self.unify(&elem, t.deref());
                        } else {
                            let tr = self.resolve(t);
                            self.err(args[i].span, format!("list elements must have the same type: expected {}, found {}", ty_display(&er), ty_display(&tr)));
                        }
                    }
                }
                Ty::Named("Prelude.List".into(), vec![self.resolve(&elem)])
            }
            "array" | "Array" => {
                let elem = self.fresh_var();
                let elem = self.resolve(&elem);
                for (i, t) in resolved.iter().enumerate() {
                    if !self.coerce(&args[i], t.clone(), elem.clone()) {
                        let er = self.resolve(&elem);
                        if er.is_var() {
                            self.unify(&elem, t.deref());
                        } else {
                            let tr = self.resolve(t);
                            self.err(
                                args[i].span,
                                format!("array elements must have the same type: expected {}, found {}", ty_display(&er), ty_display(&tr)),
                            );
                        }
                    }
                }
                Ty::Named("Prelude.Array".into(), vec![self.resolve(&elem), array_len_ty(args.len())])
            }
            "array-filled" | "array-new" => {
                if name == "array-filled" {
                    self.expect_arity(call, name, args, 2);
                } else if args.is_empty() || args.len() > 2 {
                    self.err(call.span, "array-new expects 1 or 2 argument(s)");
                }
                if args.is_empty() || args.len() > 2 {
                    return Ty::Error;
                }
                let (len, val_idx) = if args.len() == 2 {
                    let len = match &args[0].kind {
                        ExprKind::Int(v, _) if *v >= 0 && *v <= usize::MAX as i128 => *v as usize,
                        _ => {
                            self.err(args[0].span, format!("{} length must be a non-negative integer literal", name));
                            0
                        }
                    };
                    (Some(len), 1)
                } else {
                    (None, 0)
                };
                let elem = resolved.get(val_idx).map(|t| t.deref().clone()).unwrap_or(Ty::Error);
                let len_ty = match len {
                    Some(n) => array_len_ty(n),
                    None => {
                        self.pending_array_lens.push((call.id, call.span));
                        self.fresh_var()
                    }
                };
                Ty::Named("Prelude.Array".into(), vec![elem, len_ty])
            }
            "array-len" | "array-is-empty?" => {
                self.expect_arity(call, name, args, 1);
                match resolved.first().and_then(|t| container_inner(t, "Array")) {
                    Some(_) => {
                        if name == "array-len" {
                            Ty::i64()
                        } else {
                            Ty::Bool
                        }
                    }
                    None => {
                        if !matches!(resolved.first(), Some(Ty::Error)) {
                            let found = resolved.first().map(ty_display).unwrap_or_else(|| "<none>".into());
                            self.err(call.span, format!("{} expects an Array, found {}", name, found));
                        }
                        Ty::Error
                    }
                }
            }
            "array-at" => {
                self.expect_arity(call, name, args, 2);
                if args.len() != 2 {
                    return Ty::Error;
                }
                self.expect_int(args, &resolved, 1, name);
                match resolved.first().and_then(|t| container_inner(t, "Array")) {
                    Some(elem) => elem,
                    None => {
                        if !matches!(resolved.first(), Some(Ty::Error)) {
                            let found = resolved.first().map(ty_display).unwrap_or_else(|| "<none>".into());
                            self.err(call.span, format!("array-at expects an Array, found {}", found));
                        }
                        Ty::Error
                    }
                }
            }
            "array-set-at!" => {
                self.expect_arity(call, name, args, 3);
                if args.len() != 3 {
                    return Ty::Unit;
                }
                self.expect_mutable_place(&args[0], name);
                self.expect_int(args, &resolved, 1, name);
                match resolved.first().and_then(|t| container_inner(t, "Array")) {
                    Some(elem) => {
                        if !self.coerce(&args[2], resolved[2].clone(), elem.clone()) {
                            self.err(args[2].span, "array-set-at! value does not match array element type");
                        }
                    }
                    None => {
                        if !matches!(resolved.first(), Some(Ty::Error)) {
                            let found = resolved.first().map(ty_display).unwrap_or_else(|| "<none>".into());
                            self.err(call.span, format!("array-set-at! expects an Array, found {}", found));
                        }
                    }
                }
                Ty::Unit
            }
            "at" => {
                self.expect_arity(call, name, args, 2);
                if args.len() != 2 {
                    return Ty::Error;
                }
                self.expect_int(args, &resolved, 1, name);
                let inner = resolved[0].deref().clone();
                match inner {
                    Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Array" => a.first().cloned().unwrap_or(Ty::Error),
                    Ty::Text => Ty::Char,
                    Ty::Bytes => Ty::Int(IntWidth::U8),
                    Ty::Error => Ty::Error,
                    other => {
                        self.err(args[0].span, format!("at expects a List, Array, Bytes or Text, found {}", ty_display(&other)));
                        Ty::Error
                    }
                }
            }
            "set-at!" => {
                self.expect_arity(call, name, args, 3);
                if args.len() != 3 {
                    return Ty::Unit;
                }
                self.expect_mutable_place(&args[0], name);
                self.expect_int(args, &resolved, 1, name);
                let inner = resolved[0].deref().clone();
                match inner {
                    Ty::Named(c, a) if c == "Prelude.List" || c == "Prelude.Array" => {
                        let elem = a.first().cloned().unwrap_or(Ty::Error);
                        if !self.coerce(&args[2], resolved[2].clone(), elem.clone()) {
                            if c == "Prelude.Array" {
                                self.err(args[2].span, "set-at! value does not match array element type");
                            } else {
                                self.err(args[2].span, "set-at! value does not match list element type");
                            }
                        }
                    }
                    Ty::Bytes => {
                        if !self.coerce(&args[2], resolved[2].clone(), Ty::Int(IntWidth::U8)) {
                            self.err(args[2].span, "set-at! value for Bytes must be U8");
                        }
                    }
                    Ty::Error => {}
                    other => self.err(args[0].span, format!("set-at! expects a List, Array or Bytes, found {}", ty_display(&other))),
                }
                Ty::Unit
            }
            "push!" => {
                self.expect_arity(call, name, args, 2);
                if args.len() != 2 {
                    return Ty::Unit;
                }
                self.expect_mutable_place(&args[0], name);
                let inner = resolved[0].deref().clone();
                match inner {
                    Ty::Named(c, a) if c == "Prelude.List" => {
                        let elem = a.first().cloned().unwrap_or(Ty::Error);
                        if !self.coerce(&args[1], resolved[1].clone(), elem.clone()) {
                            self.err(args[1].span, "push! value does not match list element type");
                        }
                    }
                    Ty::Error => {}
                    other => self.err(args[0].span, format!("push! expects a List, found {}", ty_display(&other))),
                }
                Ty::Unit
            }
            "pop!" => {
                self.expect_arity(call, name, args, 1);
                if args.is_empty() {
                    return Ty::Error;
                }
                self.expect_mutable_place(&args[0], name);
                let inner = resolved[0].deref().clone();
                match inner {
                    Ty::Named(c, a) if c == "Prelude.List" => a.first().cloned().unwrap_or(Ty::Error),
                    Ty::Error => Ty::Error,
                    other => {
                        self.err(args[0].span, format!("pop! expects a List, found {}", ty_display(&other)));
                        Ty::Error
                    }
                }
            }
            "clear!" => {
                self.expect_arity(call, name, args, 1);
                if args.is_empty() {
                    return Ty::Unit;
                }
                self.expect_mutable_place(&args[0], name);
                let inner = resolved[0].deref().clone();
                match inner {
                    Ty::Named(c, _) if c == "Prelude.List" => {}
                    Ty::Error => {}
                    other => self.err(args[0].span, format!("clear! expects a List, found {}", ty_display(&other))),
                }
                Ty::Unit
            }
            "box" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    Ty::Named("Prelude.Box".into(), vec![t.deref().clone()])
                } else {
                    Ty::Error
                }
            }
            "clone" => {
                self.expect_arity(call, name, args, 1);
                resolved.first().cloned().unwrap_or(Ty::Error)
            }
            "range" => {
                if args.len() != 2 {
                    self.err(call.span, "range expects (range start end)");
                }
                self.expect_int(args, &resolved, 0, name);
                if args.len() > 1 {
                    self.expect_int(args, &resolved, 1, name);
                }
                Ty::Range(Box::new(Ty::i64()))
            }
            "panic" => {
                self.expect_arity(call, name, args, 1);
                self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                Ty::Never
            }
            "assert" => {
                if args.is_empty() || args.len() > 2 {
                    self.err(call.span, "assert expects (assert condition) or (assert condition message)");
                }
                if let Some(t) = resolved.first() {
                    let tr = self.resolve(t.deref());
                    if !(tr == Ty::Bool || tr == Ty::Error) {
                        self.err(args[0].span, format!("assert condition must be Bool, found {}", ty_display(&tr)));
                    }
                }
                if args.len() > 1 {
                    self.expect_arg_type(args, &resolved, 1, Ty::Text, name);
                }
                Ty::Unit
            }
            "problem" => {
                if args.is_empty() {
                    self.err(call.span, "problem expects a message");
                }
                if let Some(t) = resolved.first() {
                    if !(t.deref() == &Ty::Text || t == &Ty::Error) {
                        self.err(args[0].span, "problem message must be Text");
                    }
                }
                Ty::Named("Prelude.Problem".into(), vec![])
            }
            "with-context" => {
                self.expect_arity(call, name, args, 2);
                self.expect_arg_type(args, &resolved, 0, Ty::Named("Prelude.Problem".into(), vec![]), name);
                self.expect_arg_type(args, &resolved, 1, Ty::Text, name);
                Ty::Named("Prelude.Problem".into(), vec![])
            }
            "parse-int" | "parse-float" => {
                self.expect_arity(call, name, args, 1);
                self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                let ok_ty = if name == "parse-int" { Ty::i64() } else { Ty::f64() };
                Ty::Named(
                    "Prelude.Outcome".into(),
                    vec![ok_ty, Ty::Named("Prelude.Problem".into(), vec![])],
                )
            }
            "bytes-zero" => {
                self.expect_arity(call, name, args, 1);
                self.expect_int(args, &resolved, 0, name);
                Ty::Bytes
            }
            "bytes-filled" => {
                self.expect_arity(call, name, args, 2);
                self.expect_int(args, &resolved, 0, name);
                if args.len() > 1 {
                    if !self.coerce(&args[1], resolved[1].clone(), Ty::Int(IntWidth::U8)) {
                        self.err(args[1].span, "bytes-filled expects a U8 fill value");
                    }
                }
                Ty::Bytes
            }
            "to-i8" | "to-i16" | "to-i32" | "to-i64" | "to-isize" | "to-u8" | "to-u16" | "to-u32"
            | "to-u64" | "to-usize" | "to-f64" | "to-f32" | "to-char" | "to-bool" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    let inner = self.resolve(t.deref());
                    let ok = inner.is_numeric() || inner == Ty::Char || inner == Ty::Bool || inner == Ty::Error;
                    if !ok {
                        self.err(args[0].span, format!("{} expects a scalar, found {}", name, ty_display(&inner)));
                    }
                    if matches!(name, "to-char" | "to-bool") {
                        let scalar_ok = inner.is_numeric() || inner == Ty::Char || inner == Ty::Bool || inner == Ty::Error;
                        if !scalar_ok {
                            self.err(args[0].span, format!("{} expects a scalar", name));
                        }
                    }
                }
                match name {
                    "to-i8" => Ty::Int(IntWidth::I8),
                    "to-i16" => Ty::Int(IntWidth::I16),
                    "to-i32" => Ty::Int(IntWidth::I32),
                    "to-i64" => Ty::Int(IntWidth::I64),
                    "to-isize" => Ty::Int(IntWidth::Isize),
                    "to-u8" => Ty::Int(IntWidth::U8),
                    "to-u16" => Ty::Int(IntWidth::U16),
                    "to-u32" => Ty::Int(IntWidth::U32),
                    "to-u64" => Ty::Int(IntWidth::U64),
                    "to-usize" => Ty::Int(IntWidth::Usize),
                    "to-f64" => Ty::Float(FloatWidth::F64),
                    "to-f32" => Ty::Float(FloatWidth::F32),
                    "to-char" => Ty::Char,
                    _ => Ty::Bool,
                }
            }
            "&" | "|" | "^" => {
                if args.len() != 2 {
                    self.err(call.span, format!("{} expects 2 arguments", name));
                    return Ty::Error;
                }
                let t = self.adapt_numeric2(args, &resolved, name);
                let rt = self.resolve(&t);
                if !rt.is_int() && !rt.is_error() {
                    self.err(call.span, format!("{} requires integers, found {}", name, ty_display(&rt)));
                }
                t
            }
            "<<" | ">>" => {
                if args.len() != 2 {
                    self.err(call.span, format!("{} expects 2 arguments", name));
                    return Ty::Error;
                }
                let lt = self.resolve(resolved[0].deref());
                let rt = self.resolve(resolved[1].deref());
                let lt = if lt.is_var() {
                    self.unify(&lt, &Ty::i64());
                    Ty::i64()
                } else {
                    lt
                };
                if !lt.is_int() && lt != Ty::Error {
                    self.err(args[0].span, format!("{} requires an integer left operand, found {}", name, ty_display(&lt)));
                }
                if !rt.is_int() && rt != Ty::Error {
                    self.err(args[1].span, format!("{} requires an integer shift count, found {}", name, ty_display(&rt)));
                }
                lt
            }
            "text-concat-many" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    let inner = self.resolve(t.deref());
                    match inner {
                        Ty::Named(c, a) if c == "Prelude.List" && a.first().map(|x| x == &Ty::Text).unwrap_or(false) => {}
                        Ty::Error => {}
                        other => self.err(args[0].span, format!("text-concat-many expects (List Text), found {}", ty_display(&other))),
                    }
                }
                Ty::Text
            }
            "read-text!" => {
                self.expect_arity(call, name, args, 1);
                self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                Ty::Text
            }
            "write-text!" => {
                self.expect_arity(call, name, args, 2);
                self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                self.expect_arg_type(args, &resolved, 1, Ty::Text, name);
                Ty::Bool
            }
            "system" => {
                self.expect_arity(call, name, args, 1);
                self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                Ty::Int(IntWidth::I64)
            }
            "concat" | "slice" => {
                // aliases for text-concat/text-slice
                if name == "concat" {
                    for (i, t) in resolved.iter().enumerate() {
                        if !(t.deref() == &Ty::Text || t == &Ty::Error) {
                            self.err(args[i].span, "concat expects Text arguments");
                        }
                    }
                    Ty::Text
                } else {
                    self.expect_arity(call, name, args, 3);
                    self.expect_arg_type(args, &resolved, 0, Ty::Text, name);
                    self.expect_int(args, &resolved, 1, name);
                    self.expect_int(args, &resolved, 2, name);
                    Ty::Text
                }
            }
            "ptr-null" => {
                self.expect_arity(call, name, args, 0);
                let v = self.fresh_var();
                Ty::Named("Prelude.RawPtr".into(), vec![v])
            }
            "ptr-from-int" => {
                self.expect_arity(call, name, args, 1);
                self.expect_int(args, &resolved, 0, name);
                Ty::Named("Prelude.RawPtr".into(), vec![Ty::Int(IntWidth::U8)])
            }
            "ptr-to-int" => {
                self.expect_arity(call, name, args, 1);
                if resolved.first().and_then(raw_ptr_inner).is_none() {
                    self.err(call.span, format!("{} expects a RawPtr argument", name));
                }
                Ty::Int(IntWidth::I64)
            }
            "ptr-cast" => {
                self.expect_arity(call, name, args, 1);
                if resolved.first().and_then(raw_ptr_inner).is_none() {
                    self.err(call.span, format!("{} expects a RawPtr argument", name));
                }
                let v = self.fresh_var();
                Ty::Named("Prelude.RawPtr".into(), vec![v])
            }
            "ptr-add" | "ptr-sub" | "ptr-offset" => {
                self.expect_arity(call, name, args, 2);
                let inner = resolved.first().and_then(raw_ptr_inner);
                match inner {
                    Some(t) => {
                        self.expect_int(args, &resolved, 1, name);
                        Ty::Named("Prelude.RawPtr".into(), vec![t])
                    }
                    None => {
                        self.err(args.first().map(|a| a.span).unwrap_or(call.span), format!("{} expects a RawPtr first argument", name));
                        Ty::Error
                    }
                }
            }
            "ptr-diff" => {
                self.expect_arity(call, name, args, 2);
                if resolved.first().and_then(raw_ptr_inner).is_none() || resolved.get(1).and_then(raw_ptr_inner).is_none() {
                    self.err(call.span, "ptr-diff expects two RawPtr arguments");
                }
                Ty::i64()
            }
            "ptr-eq?" => {
                self.expect_arity(call, name, args, 2);
                if resolved.first().and_then(raw_ptr_inner).is_none() || resolved.get(1).and_then(raw_ptr_inner).is_none() {
                    self.err(call.span, "ptr-eq? expects two RawPtr arguments");
                }
                Ty::Bool
            }
            "ptr-read" => {
                self.expect_arity(call, name, args, 1);
                match resolved.first().and_then(raw_ptr_inner) {
                    Some(t) => t,
                    None => {
                        self.err(args.first().map(|a| a.span).unwrap_or(call.span), "ptr-read expects a RawPtr argument");
                        Ty::Error
                    }
                }
            }
            "ptr-write!" => {
                self.expect_arity(call, name, args, 2);
                match resolved.first().and_then(raw_ptr_inner) {
                    Some(t) => {
                        if args.len() > 1 && !self.coerce(&args[1], resolved[1].clone(), t.clone()) {
                            self.err(args[1].span, format!("ptr-write! value does not match pointee type {}", ty_display(&t)));
                        }
                        Ty::Unit
                    }
                    None => {
                        self.err(args.first().map(|a| a.span).unwrap_or(call.span), "ptr-write! expects a RawPtr first argument");
                        Ty::Unit
                    }
                }
            }
            "ptr-copy!" => {
                self.expect_arity(call, name, args, 3);
                if resolved.first().and_then(raw_ptr_inner).is_none() || resolved.get(1).and_then(raw_ptr_inner).is_none() {
                    self.err(call.span, "ptr-copy! expects two RawPtr arguments");
                }
                self.expect_int(args, &resolved, 2, name);
                Ty::Unit
            }
            "ptr-addr" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    Ty::Named("Prelude.RawPtr".into(), vec![t.deref().clone()])
                } else {
                    Ty::Error
                }
            }
            "alloc" => {
                self.expect_arity(call, name, args, 1);
                self.expect_int(args, &resolved, 0, name);
                Ty::Named("Prelude.RawPtr".into(), vec![Ty::Int(IntWidth::U8)])
            }
            "dealloc" => {
                self.expect_arity(call, name, args, 1);
                if resolved.first().and_then(raw_ptr_inner).is_none() {
                    self.err(call.span, "dealloc expects a RawPtr argument");
                }
                Ty::Unit
            }
            "realloc" => {
                self.expect_arity(call, name, args, 2);
                let inner = resolved.first().and_then(raw_ptr_inner);
                self.expect_int(args, &resolved, 1, name);
                match inner {
                    Some(t) => Ty::Named("Prelude.RawPtr".into(), vec![t]),
                    None => {
                        self.err(call.span, "realloc expects a RawPtr first argument");
                        Ty::Error
                    }
                }
            }
            "unchecked-add" | "unchecked-sub" | "unchecked-mul" | "unchecked-div" | "unchecked-rem" => {
                if args.len() != 2 {
                    self.err(call.span, format!("{} expects 2 arguments", name));
                    return Ty::Error;
                }
                let t = self.adapt_numeric2(args, &resolved, name);
                if name == "unchecked-rem" {
                    let rt = self.resolve(&t);
                    if !rt.is_int() && !rt.is_error() {
                        self.err(call.span, format!("{} requires integers", name));
                    }
                }
                t
            }
            "unchecked-neg" => {
                self.expect_arity(call, name, args, 1);
                self.adapt_numeric(args, &resolved, 0)
            }
            "unchecked-at" => {
                self.expect_arity(call, name, args, 2);
                self.expect_int(args, &resolved, 1, name);
                match resolved.first().map(|t| t.deref().clone()) {
                    Some(Ty::Named(c, a)) if c == "Prelude.List" || c == "Prelude.Array" => a.first().cloned().unwrap_or(Ty::Error),
                    Some(Ty::Bytes) => Ty::Int(IntWidth::U8),
                    Some(Ty::Text) => Ty::Char,
                    Some(Ty::Error) | None => Ty::Error,
                    Some(other) => {
                        self.err(args[0].span, format!("unchecked-at expects a List, Array, Bytes or Text, found {}", ty_display(&other)));
                        Ty::Error
                    }
                }
            }
            "unchecked-set-at!" => {
                self.expect_arity(call, name, args, 3);
                self.expect_int(args, &resolved, 1, name);
                if args.len() == 3 {
                    match resolved.first().map(|t| t.deref().clone()) {
                        Some(Ty::Named(c, a)) if c == "Prelude.List" || c == "Prelude.Array" => {
                            let elem = a.first().cloned().unwrap_or(Ty::Error);
                            if !self.coerce(&args[2], resolved[2].clone(), elem) {
                                if c == "Prelude.Array" {
                                    self.err(args[2].span, "unchecked-set-at! value does not match array element type");
                                } else {
                                    self.err(args[2].span, "unchecked-set-at! value does not match list element type");
                                }
                            }
                        }
                        Some(Ty::Bytes) => {
                            if !self.coerce(&args[2], resolved[2].clone(), Ty::Int(IntWidth::U8)) {
                                self.err(args[2].span, "unchecked-set-at! value for Bytes must be U8");
                            }
                        }
                        Some(Ty::Error) | None => {}
                        Some(other) => self.err(args[0].span, format!("unchecked-set-at! expects a List, Array or Bytes, found {}", ty_display(&other))),
                    }
                }
                Ty::Unit
            }
            "unchecked-i8" | "unchecked-i16" | "unchecked-i32" | "unchecked-i64" | "unchecked-u8"
            | "unchecked-u16" | "unchecked-u32" | "unchecked-u64" | "unchecked-isize" | "unchecked-usize"
            | "unchecked-f32" | "unchecked-f64" | "unchecked-char" | "unchecked-bool" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    let inner = t.deref();
                    if !(inner.is_numeric() || matches!(inner, Ty::Char | Ty::Bool | Ty::Error | Ty::Var(_))) {
                        self.err(args[0].span, format!("{} expects a scalar value", name));
                    }
                }
                match name {
                    "unchecked-i8" => Ty::Int(IntWidth::I8),
                    "unchecked-i16" => Ty::Int(IntWidth::I16),
                    "unchecked-i32" => Ty::Int(IntWidth::I32),
                    "unchecked-i64" => Ty::Int(IntWidth::I64),
                    "unchecked-u8" => Ty::Int(IntWidth::U8),
                    "unchecked-u16" => Ty::Int(IntWidth::U16),
                    "unchecked-u32" => Ty::Int(IntWidth::U32),
                    "unchecked-u64" => Ty::Int(IntWidth::U64),
                    "unchecked-isize" => Ty::Int(IntWidth::Isize),
                    "unchecked-usize" => Ty::Int(IntWidth::Usize),
                    "unchecked-f32" => Ty::Float(FloatWidth::F32),
                    "unchecked-f64" => Ty::Float(FloatWidth::F64),
                    "unchecked-char" => Ty::Char,
                    _ => Ty::Bool,
                }
            }
            "popcount" | "clz" | "ctz" | "byte-swap" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    if !t.deref().is_int() && !t.is_error() {
                        self.err(args[0].span, format!("{} expects an integer", name));
                    }
                }
                Ty::i64()
            }
            "fence" => {
                self.expect_arity(call, name, args, 0);
                Ty::Unit
            }
            "Rc" | "Arc" | "Cell" | "RefCell" | "Box" => {
                self.expect_arity(call, name, args, 1);
                let inner = resolved.first().map(|t| t.deref().clone()).unwrap_or(Ty::Error);
                Ty::Named(format!("Prelude.{}", name), vec![inner])
            }
            "Arena" => {
                self.expect_arity(call, name, args, 0);
                let v = self.fresh_var();
                Ty::Named("Prelude.Arena".into(), vec![v])
            }
            "rc-new" | "arc-new" | "cell-new" | "refcell-new" => {
                self.expect_arity(call, name, args, 1);
                let inner = resolved.first().map(|t| t.deref().clone()).unwrap_or(Ty::Error);
                let cname = match name {
                    "rc-new" => "Rc",
                    "arc-new" => "Arc",
                    "cell-new" => "Cell",
                    _ => "RefCell",
                };
                Ty::Named(format!("Prelude.{}", cname), vec![inner])
            }
            "rc-clone" | "arc-clone" => {
                self.expect_arity(call, name, args, 1);
                let short = if name == "rc-clone" { "Rc" } else { "Arc" };
                match resolved.first().and_then(|t| container_inner(t, short)) {
                    Some(_) => resolved[0].deref().clone(),
                    None => {
                        self.err(call.span, format!("{} expects a {}", name, short));
                        Ty::Error
                    }
                }
            }
            "rc-get" | "arc-get" | "rc-downgrade" | "arc-downgrade" | "rc-strong-count" | "arc-strong-count"
            | "rc-weak-count" | "arc-weak-count" => {
                self.expect_arity(call, name, args, 1);
                let is_arc = name.starts_with("arc-");
                let short = if is_arc { "Arc" } else { "Rc" };
                match resolved.first().and_then(|t| container_inner(t, short)) {
                    Some(inner) => {
                        if name.ends_with("-get") {
                            inner
                        } else if name.ends_with("-count") {
                            Ty::i64()
                        } else {
                            Ty::Named("Prelude.Weak".into(), vec![inner])
                        }
                    }
                    None => {
                        self.err(call.span, format!("{} expects a {}", name, short));
                        Ty::Error
                    }
                }
            }
            "rc-upgrade" | "arc-upgrade" => {
                self.expect_arity(call, name, args, 1);
                match resolved.first().and_then(|t| container_inner(t, "Weak")) {
                    Some(inner) => {
                        let short = if name == "rc-upgrade" { "Rc" } else { "Arc" };
                        Ty::Named(
                            "Prelude.Maybe".into(),
                            vec![Ty::Named(format!("Prelude.{}", short), vec![inner])],
                        )
                    }
                    None => {
                        self.err(call.span, format!("{} expects a Weak", name));
                        Ty::Error
                    }
                }
            }
            "weak-strong-count" | "weak-weak-count" => {
                self.expect_arity(call, name, args, 1);
                if resolved.first().and_then(|t| container_inner(t, "Weak")).is_none() {
                    self.err(call.span, format!("{} expects a Weak", name));
                }
                Ty::i64()
            }
            "cell-get" | "refcell-get" => {
                self.expect_arity(call, name, args, 1);
                let short = if name == "cell-get" { "Cell" } else { "RefCell" };
                match resolved.first().and_then(|t| container_inner(t, short)) {
                    Some(inner) => inner,
                    None => {
                        self.err(call.span, format!("{} expects a {}", name, short));
                        Ty::Error
                    }
                }
            }
            "cell-set!" | "refcell-set!" => {
                self.expect_arity(call, name, args, 2);
                let short = if name == "cell-set!" { "Cell" } else { "RefCell" };
                match resolved.first().and_then(|t| container_inner(t, short)) {
                    Some(inner) => {
                        if args.len() > 1 && !self.coerce(&args[1], resolved[1].clone(), inner.clone()) {
                            self.err(args[1].span, format!("{} value does not match element type", name));
                        }
                        Ty::Unit
                    }
                    None => {
                        self.err(call.span, format!("{} expects a {}", name, short));
                        Ty::Unit
                    }
                }
            }
            "refcell-borrow-read!" | "refcell-borrow-write!" | "refcell-release-read!" | "refcell-release-write!" => {
                self.expect_arity(call, name, args, 1);
                if resolved.first().and_then(|t| container_inner(t, "RefCell")).is_none() {
                    self.err(call.span, format!("{} expects a RefCell", name));
                }
                Ty::Bool
            }
            "arena-new" => {
                self.expect_arity(call, name, args, 0);
                let v = self.fresh_var();
                Ty::Named("Prelude.Arena".into(), vec![v])
            }
            "arena-push!" => {
                self.expect_arity(call, name, args, 2);
                match resolved.first().and_then(|t| container_inner(t, "Arena")) {
                    Some(inner) => {
                        if args.len() > 1 {
                            if inner.is_var() {
                                self.unify(&inner, resolved[1].deref());
                            } else if !self.coerce(&args[1], resolved[1].clone(), inner.clone()) {
                                self.err(args[1].span, "arena-push! value does not match arena element type");
                            }
                        }
                        Ty::i64()
                    }
                    None => {
                        self.err(call.span, "arena-push! expects an Arena");
                        Ty::Error
                    }
                }
            }
            "arena-set!" => {
                self.expect_arity(call, name, args, 3);
                match resolved.first().and_then(|t| container_inner(t, "Arena")) {
                    Some(inner) => {
                        if args.len() > 2 {
                            if inner.is_var() {
                                self.unify(&inner, resolved[2].deref());
                            } else if !self.coerce(&args[2], resolved[2].clone(), inner.clone()) {
                                self.err(args[2].span, "arena-set! value does not match arena element type");
                            }
                        }
                        if args.len() > 1 {
                            self.expect_int(args, &resolved, 1, name);
                        }
                        Ty::Bool
                    }
                    None => {
                        self.err(call.span, "arena-set! expects an Arena");
                        Ty::Bool
                    }
                }
            }
            "arena-get" => {
                self.expect_arity(call, name, args, 2);
                self.expect_int(args, &resolved, 1, name);
                match resolved.first().and_then(|t| container_inner(t, "Arena")) {
                    Some(inner) => inner,
                    None => {
                        self.err(call.span, "arena-get expects an Arena");
                        Ty::Error
                    }
                }
            }
            "arena-len" => {
                self.expect_arity(call, name, args, 1);
                if resolved.first().and_then(|t| container_inner(t, "Arena")).is_none() {
                    self.err(call.span, "arena-len expects an Arena");
                }
                Ty::i64()
            }
            "arena-clear!" => {
                self.expect_arity(call, name, args, 1);
                if resolved.first().and_then(|t| container_inner(t, "Arena")).is_none() {
                    self.err(call.span, "arena-clear! expects an Arena");
                }
                Ty::Unit
            }
            "__token-new" | "current-token" => {
                self.expect_arity(call, name, args, 0);
                Ty::Named("Prelude.CancellationToken".into(), vec![])
            }
            "__token-cancel!" | "__token-cancelled?" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    let inner = t.deref().clone();
                    if !matches!(&inner, Ty::Named(c, _) if c == "Prelude.CancellationToken") && inner != Ty::Error {
                        self.err(call.span, format!("{} expects a CancellationToken", name));
                    }
                }
                Ty::Bool
            }
            "task-token" => {
                self.expect_arity(call, name, args, 1);
                match resolved.first().map(|t| t.deref().clone()) {
                    Some(Ty::Task(_)) | Some(Ty::Error) => {}
                    Some(other) => self.err(call.span, format!("task-token expects a Task, found {}", ty_display(&other))),
                    None => {}
                }
                Ty::Named("Prelude.CancellationToken".into(), vec![])
            }
            "task-cancel!" | "task-cancel" => {
                self.expect_arity(call, name, args, 1);
                match resolved.first().map(|t| t.deref().clone()) {
                    Some(Ty::Task(_)) | Some(Ty::Error) => {}
                    Some(other) => self.err(call.span, format!("{} expects a Task, found {}", name, ty_display(&other))),
                    None => {}
                }
                Ty::Bool
            }
            "await-checked" => {
                self.expect_arity(call, name, args, 1);
                match resolved.first().map(|t| t.deref().clone()) {
                    Some(Ty::Task(inner)) => Ty::Named(
                        "Prelude.Outcome".into(),
                        vec![(*inner).clone(), Ty::Named("Prelude.Cancelled".into(), vec![])],
                    ),
                    Some(Ty::Error) => Ty::Error,
                    Some(other) => {
                        self.err(call.span, format!("await-checked expects a Task, found {}", ty_display(&other)));
                        Ty::Error
                    }
                    None => Ty::Error,
                }
            }
            "Mutex" | "mutex-new" | "RwLock" | "rwlock-new" => {
                self.expect_arity(call, name, args, 1);
                let elem = resolved
                    .first()
                    .map(|t| t.deref().clone())
                    .unwrap_or(Ty::Error);
                if name == "Mutex" || name == "mutex-new" {
                    Ty::Named("Prelude.Mutex".into(), vec![elem])
                } else {
                    Ty::Named("Prelude.RwLock".into(), vec![elem])
                }
            }
            "mutex-lock" | "mutex-try-lock" | "mutex-with" => {
                let need = if name == "mutex-with" { 2 } else { 1 };
                self.expect_arity(call, name, args, need);
                let elem = match resolved.first().and_then(|t| lock_type_elem(t, "Mutex")) {
                    Some(e) => e,
                    None => {
                        self.err(call.span, format!("{} expects a Mutex or Arc<Mutex>", name));
                        Ty::Error
                    }
                };
                let guard = Ty::Named("Prelude.MutexGuard".into(), vec![elem.clone()]);
                if name == "mutex-with" {
                    self.check_scoped_lock_closure(name, &guard, &elem, args, &resolved, None)
                } else if name == "mutex-try-lock" {
                    Ty::Named("Prelude.Maybe".into(), vec![guard])
                } else {
                    guard
                }
            }
            "rwlock-read-lock" | "rwlock-read-try-lock" | "rwlock-read-with"
            | "rwlock-write-lock" | "rwlock-write-try-lock" | "rwlock-write-with" => {
                let is_read = name.starts_with("rwlock-read");
                let is_try = name.ends_with("try-lock");
                let is_with = name.ends_with("-with");
                let need = if is_with { 2 } else { 1 };
                self.expect_arity(call, name, args, need);
                let elem = match resolved.first().and_then(|t| lock_type_elem(t, "RwLock")) {
                    Some(e) => e,
                    None => {
                        self.err(call.span, format!("{} expects an RwLock or Arc<RwLock>", name));
                        Ty::Error
                    }
                };
                let gname = if is_read { "Prelude.RwLockReadGuard" } else { "Prelude.RwLockWriteGuard" };
                let guard = Ty::Named(gname.into(), vec![elem.clone()]);
                if is_with {
                    let mode = if is_read { Some(Mode::View) } else { Some(Mode::Edit) };
                    self.check_scoped_lock_closure(name, &guard, &elem, args, &resolved, mode)
                } else if is_try {
                    Ty::Named("Prelude.Maybe".into(), vec![guard])
                } else {
                    guard
                }
            }
            "mutex-guard-get" | "mutex-guard-set!" | "rwlock-read-guard-get"
            | "rwlock-write-guard-get" | "rwlock-write-guard-set!" => {
                let is_set = name.ends_with("-set!");
                self.expect_arity(call, name, args, if is_set { 2 } else { 1 });
                let (gshort, read_only) = if name.starts_with("mutex") {
                    ("MutexGuard", false)
                } else if name.starts_with("rwlock-read") {
                    ("RwLockReadGuard", true)
                } else {
                    ("RwLockWriteGuard", false)
                };
                let elem = match resolved.first().and_then(|t| container_inner(t, gshort)) {
                    Some(e) => e,
                    None => {
                        self.err(call.span, format!("{} expects a {}", name, gshort));
                        Ty::Error
                    }
                };
                if is_set {
                    if read_only {
                        self.err(call.span, "rwlock-read-guard-get is read-only; use rwlock-write-guard-set! on a write guard");
                    }
                    if let Some(vt) = resolved.get(1) {
                        if !self.coerce(&args[1], vt.clone(), elem.clone()) {
                            self.err(args[1].span, "guard set value does not match guarded type");
                        }
                    }
                    Ty::Unit
                } else if self.ty_is_copy(&elem) {
                    elem
                } else {
                    Ty::View(Box::new(elem))
                }
            }
            "guard-release!" => {
                self.expect_arity(call, name, args, 1);
                if let Some(t) = resolved.first() {
                    let inner = t.deref().clone();
                    let ok = matches!(&inner, Ty::Named(c, _) if matches!(c.as_str(), "Prelude.MutexGuard" | "Prelude.RwLockReadGuard" | "Prelude.RwLockWriteGuard"));
                    if !ok && inner != Ty::Error {
                        self.err(call.span, "guard-release! expects a lock guard");
                    }
                }
                if let Some(a0) = args.first() {
                    if let ExprKind::Var(vname) = &a0.kind {
                        if let Some(b) = self.lookup_local(vname) {
                            let t = self.resolve(&b.ty);
                            if contains_lock_guard(&t) {
                                self.released_guards.insert(b.decl_id);
                            }
                        }
                    }
                }
                Ty::Unit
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
                let info_ty = Ty::Named(format!("Prelude.{}", canon), vec![]);
                let (_, lanes, scalar) = simd_info(&info_ty).unwrap();
                self.expect_arity(call, name, args, lanes);
                for (i, t) in resolved.iter().enumerate().take(lanes) {
                    if *t == Ty::Error {
                        continue;
                    }
                    if !self.coerce(&args[i], t.clone(), scalar.clone()) {
                        self.err(
                            args[i].span,
                            format!(
                                "{} lane {} expects {}, found {}",
                                name,
                                i + 1,
                                ty_display(&scalar),
                                ty_display(t)
                            ),
                        );
                    }
                }
                info_ty
            }
            "splat-f32x4" | "splat-f64x2" | "splat-i32x4" | "splat-i64x2" | "splat-u8x16"
            | "splat-f32x8" | "splat-f64x4" | "splat-i32x8" | "splat-i64x4" | "splat-u8x32" => {
                self.expect_arity(call, name, args, 1);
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
                let ty = Ty::Named(format!("Prelude.{}", canon), vec![]);
                let (_, _, scalar) = simd_info(&ty).unwrap();
                if let Some(t) = resolved.first() {
                    if *t != Ty::Error && !self.coerce(&args[0], t.clone(), scalar.clone()) {
                        self.err(
                            args[0].span,
                            format!(
                                "{} expects {}, found {}",
                                name,
                                ty_display(&scalar),
                                ty_display(t)
                            ),
                        );
                    }
                }
                ty
            }
            "simd-add" | "simd-sub" | "simd-mul" | "simd-div" | "simd-min" | "simd-max" | "simd-dot" => {
                self.expect_arity(call, name, args, 2);
                let left = resolved.first().cloned().unwrap_or(Ty::Error);
                if simd_info(&left).is_none() {
                    self.err(call.span, format!("{} expects SIMD vector arguments", name));
                    return Ty::Error;
                }
                if let Some(right) = resolved.get(1) {
                    if !self.unify(&left, right) {
                        self.err(args[1].span, format!("{} arguments must have the same SIMD vector type", name));
                    }
                }
                if name == "simd-dot" {
                    let (_, _, scalar) = simd_info(&left).unwrap();
                    scalar
                } else {
                    self.resolve(&left)
                }
            }
            "simd-fma" => {
                self.expect_arity(call, name, args, 3);
                let left = resolved.first().cloned().unwrap_or(Ty::Error);
                let info = simd_info(&left);
                if info.is_none() {
                    self.err(call.span, "simd-fma expects SIMD vector arguments");
                    return Ty::Error;
                }
                if !matches!(info.as_ref().unwrap().2, Ty::Float(_)) {
                    self.err(call.span, "simd-fma requires a floating-point SIMD vector");
                }
                for i in 1..args.len().min(3) {
                    if !self.unify(&left, &resolved[i]) {
                        self.err(args[i].span, "simd-fma arguments must have the same SIMD vector type");
                    }
                }
                self.resolve(&left)
            }
            "simd-neg" | "simd-sqrt" | "simd-abs" | "simd-reduce-add" => {
                self.expect_arity(call, name, args, 1);
                let v = resolved.first().cloned().unwrap_or(Ty::Error);
                match simd_info(&v) {
                    Some((_, _, scalar)) => {
                        if name == "simd-sqrt" && !matches!(scalar, Ty::Float(_)) {
                            self.err(call.span, "simd-sqrt requires a floating-point SIMD vector");
                        }
                        if name == "simd-reduce-add" {
                            scalar
                        } else {
                            v
                        }
                    }
                    None => {
                        self.err(call.span, format!("{} expects a SIMD vector", name));
                        Ty::Error
                    }
                }
            }
            "simd-lane" => {
                self.expect_arity(call, name, args, 2);
                let v = resolved.first().cloned().unwrap_or(Ty::Error);
                self.expect_int(args, &resolved, 1, name);
                match simd_info(&v) {
                    Some((short, lanes, scalar)) => {
                        self.check_simd_lane_index(args, name, short, lanes, 1);
                        scalar
                    }
                    None => {
                        self.err(call.span, "simd-lane expects a SIMD vector");
                        Ty::Error
                    }
                }
            }
            "simd-set-lane" => {
                self.expect_arity(call, name, args, 3);
                let v = resolved.first().cloned().unwrap_or(Ty::Error);
                self.expect_int(args, &resolved, 1, name);
                match simd_info(&v) {
                    Some((short, lanes, scalar)) => {
                        self.check_simd_lane_index(args, name, short, lanes, 1);
                        if args.len() > 2 && resolved[2] != Ty::Error {
                            let t = resolved[2].clone();
                            if !self.coerce(&args[2], t.clone(), scalar.clone()) {
                                self.err(
                                    args[2].span,
                                    format!(
                                        "simd-set-lane value for {} expects {}, found {}",
                                        short,
                                        ty_display(&scalar),
                                        ty_display(&t)
                                    ),
                                );
                            }
                        }
                        self.resolve(&v)
                    }
                    None => {
                        self.err(call.span, "simd-set-lane expects a SIMD vector");
                        Ty::Error
                    }
                }
            }
            "Map" | "HashMap" | "OrderedMap" | "map-new" | "hash-map-new" | "ordered-map-new" => {
                self.expect_arity(call, name, args, 0);
                let k = self.fresh_var();
                let v = self.fresh_var();
                Ty::Named("Prelude.Map".into(), vec![k, v])
            }
            "Set" | "HashSet" | "OrderedSet" | "set-new" | "hash-set-new" | "ordered-set-new" => {
                self.expect_arity(call, name, args, 0);
                let v = self.fresh_var();
                Ty::Named("Prelude.Set".into(), vec![v])
            }
            "Deque" | "deque-new" => {
                self.expect_arity(call, name, args, 0);
                let v = self.fresh_var();
                Ty::Named("Prelude.Deque".into(), vec![v])
            }
            "map-put!" | "map-remove!" | "map-contains?" | "map-get" | "map-get-or" => {
                let expected_n = match name {
                    "map-get-or" => 3,
                    "map-put!" => 3,
                    _ => 2,
                };
                self.expect_arity(call, name, args, expected_n);
                match resolved.first().and_then(|t| container_args(t, "Map")) {
                    Some(cs) if cs.len() >= 2 => {
                        let k = cs[0].clone();
                        let v = cs[1].clone();
                        if args.len() > 1 {
                            if k.is_var() {
                                self.unify(&k, resolved[1].deref());
                            } else if !self.coerce(&args[1], resolved[1].clone(), k.clone()) {
                                self.err(args[1].span, format!("{} key type mismatch", name));
                            }
                        }
                        if args.len() > 2 && name == "map-put!" {
                            if v.is_var() {
                                self.unify(&v, resolved[2].deref());
                            } else if !self.coerce(&args[2], resolved[2].clone(), v.clone()) {
                                self.err(args[2].span, "map-put! value type mismatch");
                            }
                        }
                        if args.len() > 2 && name == "map-get-or" {
                            if v.is_var() {
                                self.unify(&v, resolved[2].deref());
                            } else if !self.coerce(&args[2], resolved[2].clone(), v.clone()) {
                                self.err(args[2].span, "map-get-or default type mismatch");
                            }
                        }
                        match name {
                            "map-get" => Ty::Named("Prelude.Maybe".into(), vec![v]),
                            "map-get-or" => v,
                            "map-put!" | "map-remove!" | "map-contains?" => Ty::Bool,
                            _ => Ty::Bool,
                        }
                    }
                    _ => {
                        self.err(call.span, format!("{} expects a Map", name));
                        Ty::Error
                    }
                }
            }
            "map-len" | "map-clear!" | "map-key-at" | "map-value-at" => {
                let n = if name == "map-clear!" { 1 } else if name == "map-len" { 1 } else { 2 };
                self.expect_arity(call, name, args, n);
                match resolved.first().and_then(|t| container_args(t, "Map")) {
                    Some(cs) if cs.len() >= 2 => {
                        if name == "map-key-at" || name == "map-value-at" {
                            self.expect_int(args, &resolved, 1, name);
                        }
                        match name {
                            "map-len" => Ty::i64(),
                            "map-clear!" => Ty::Unit,
                            "map-key-at" => cs[0].clone(),
                            _ => cs[1].clone(),
                        }
                    }
                    _ => {
                        self.err(call.span, format!("{} expects a Map", name));
                        Ty::Error
                    }
                }
            }
            "set-insert!" | "set-contains?" | "set-remove!" => {
                self.expect_arity(call, name, args, 2);
                match resolved.first().and_then(|t| container_inner(t, "Set")) {
                    Some(elem) => {
                        if elem.is_var() {
                            self.unify(&elem, resolved[1].deref());
                        } else if !self.coerce(&args[1], resolved[1].clone(), elem.clone()) {
                            self.err(args[1].span, format!("{} element type mismatch", name));
                        }
                        Ty::Bool
                    }
                    None => {
                        self.err(call.span, format!("{} expects a Set", name));
                        Ty::Error
                    }
                }
            }
            "set-len" | "set-clear!" | "set-at" => {
                let n = if name == "set-at" { 2 } else { 1 };
                self.expect_arity(call, name, args, n);
                match resolved.first().and_then(|t| container_inner(t, "Set")) {
                    Some(elem) => match name {
                        "set-len" => Ty::i64(),
                        "set-clear!" => Ty::Unit,
                        _ => {
                            self.expect_int(args, &resolved, 1, name);
                            elem
                        }
                    },
                    None => {
                        self.err(call.span, format!("{} expects a Set", name));
                        Ty::Error
                    }
                }
            }
            "deque-push-back!" | "deque-push-front!" => {
                self.expect_arity(call, name, args, 2);
                match resolved.first().and_then(|t| container_inner(t, "Deque")) {
                    Some(elem) => {
                        if elem.is_var() {
                            self.unify(&elem, resolved[1].deref());
                        } else if !self.coerce(&args[1], resolved[1].clone(), elem.clone()) {
                            self.err(args[1].span, format!("{} element type mismatch", name));
                        }
                        Ty::Unit
                    }
                    None => {
                        self.err(call.span, format!("{} expects a Deque", name));
                        Ty::Error
                    }
                }
            }
            "deque-pop-back" | "deque-pop-front" | "deque-peek-back" | "deque-peek-front" => {
                self.expect_arity(call, name, args, 1);
                match resolved.first().and_then(|t| container_inner(t, "Deque")) {
                    Some(elem) => Ty::Named("Prelude.Maybe".into(), vec![elem]),
                    None => {
                        self.err(call.span, format!("{} expects a Deque", name));
                        Ty::Error
                    }
                }
            }
            "deque-len" | "deque-clear!" | "deque-at" | "deque-is-empty?" => {
                let n = if name == "deque-at" { 2 } else { 1 };
                self.expect_arity(call, name, args, n);
                match resolved.first().and_then(|t| container_inner(t, "Deque")) {
                    Some(elem) => match name {
                        "deque-len" => Ty::i64(),
                        "deque-clear!" => Ty::Unit,
                        "deque-is-empty?" => Ty::Bool,
                        _ => {
                            self.expect_int(args, &resolved, 1, name);
                            elem
                        }
                    },
                    None => {
                        self.err(call.span, format!("{} expects a Deque", name));
                        Ty::Error
                    }
                }
            }
            _ => {
                self.err(call.span, format!("unknown builtin '{}'", name));
                Ty::Error
            }
        }
    }

    fn expect_arity(&mut self, call: &Expr, name: &str, args: &[Expr], n: usize) {
        if args.len() != n {
            self.err(call.span, format!("{} expects {} argument(s)", name, n));
        }
    }
    fn expect_arg_type(&mut self, args: &[Expr], resolved: &[Ty], idx: usize, expected: Ty, name: &str) {
        if let Some(t) = resolved.get(idx) {
            let inner = self.resolve(t.deref());
            if !(inner == expected || inner == Ty::Error) {
                self.err(args[idx].span, format!("{} expects {} for argument {}, found {}", name, ty_display(&expected), idx + 1, ty_display(&inner)));
            }
        }
    }
    fn expect_int(&mut self, args: &[Expr], resolved: &[Ty], idx: usize, name: &str) {
        if let Some(t) = resolved.get(idx) {
            let inner = self.resolve(t.deref());
            match inner {
                Ty::Int(_) | Ty::Var(_) | Ty::Error => {}
                _ => self.err(args[idx].span, format!("{} expects an integer for argument {}", name, idx + 1)),
            }
        }
    }
    fn check_simd_lane_index(&mut self, args: &[Expr], name: &str, short: &str, lanes: usize, idx: usize) {
        if let Some(arg) = args.get(idx) {
            if let ExprKind::Int(v, _) = &arg.kind {
                if *v < 0 || *v >= lanes as i128 {
                    self.err(
                        arg.span,
                        format!("{} index {} out of bounds for {} ({} lanes)", name, v, short, lanes),
                    );
                }
            }
        }
    }
    fn expect_mutable_place(&mut self, arg: &Expr, name: &str) {
        if let ExprKind::Var(vname) = &arg.kind {
            match self.lookup_local(vname) {
                Some(b) => {
                    if !b.mutable || matches!(b.ty, Ty::View(_)) {
                        self.err(arg.span, format!("{} requires a mutable place, but '{}' is not mutable", name, vname));
                    }
                }
                None => {
                    self.err(arg.span, format!("{} requires a mutable local binding", name));
                }
            }
        } else {
            self.err(arg.span, format!("{} requires a mutable local binding", name));
        }
    }

    fn adapt_numeric(&mut self, args: &[Expr], resolved: &[Ty], idx: usize) -> Ty {
        if let Some(t) = resolved.get(idx) {
            let r = self.resolve(t.deref());
            if r.is_numeric() || r.is_var() || r == Ty::Error {
                return r;
            }
            self.err(args[idx].span, format!("expected a number, found {}", ty_display(&r)));
        }
        Ty::Error
    }

    fn adapt_numeric2(&mut self, args: &[Expr], resolved: &[Ty], what: &str) -> Ty {
        if args.len() < 2 {
            return Ty::Error;
        }
        let a0 = self.resolve(resolved[0].deref());
        let a1 = self.resolve(resolved[1].deref());
        let int0 = self.int_lit_value(&args[0]);
        let int1 = self.int_lit_value(&args[1]);
        let flt0 = self.is_unsuffixed_float(&args[0]);
        let flt1 = self.is_unsuffixed_float(&args[1]);
        // both unsuffixed literals: default
        if int0.is_some() && int1.is_some() {
            return Ty::i64();
        }
        if flt0 && flt1 {
            return Ty::f64();
        }
        if let Some(v) = int0 {
            if a1.is_int() {
                self.prog.expr_ty.insert(args[0].id, a1.clone());
                if let Ty::Int(w) = a1 {
                    if !int_fits(v, w) {
                        self.err(args[0].span, format!("integer literal {} does not fit in {}", v, w.name()));
                    }
                }
                return a1;
            }
            if a1.is_var() {
                self.unify(&a1, &Ty::i64());
                return Ty::i64();
            }
            self.err(args[0].span, format!("{} operands have different types: integer literal and {}", what, ty_display(&a1)));
            return Ty::Error;
        }
        if let Some(v) = int1 {
            if a0.is_int() {
                self.prog.expr_ty.insert(args[1].id, a0.clone());
                if let Ty::Int(w) = a0 {
                    if !int_fits(v, w) {
                        self.err(args[1].span, format!("integer literal {} does not fit in {}", v, w.name()));
                    }
                }
                return a0;
            }
            if a0.is_var() {
                self.unify(&a0, &Ty::i64());
                return Ty::i64();
            }
            self.err(args[1].span, format!("{} operands have different types: {} and integer literal", what, ty_display(&a0)));
            return Ty::Error;
        }
        if flt0 {
            if a1.is_float() || a1.is_int() {
                if a1.is_float() {
                    self.prog.expr_ty.insert(args[0].id, a1.clone());
                }
                return a1;
            }
            if a1.is_var() {
                self.unify(&a1, &Ty::f64());
                return Ty::f64();
            }
            self.err(args[0].span, format!("{} operands have different types", what));
            return Ty::Error;
        }
        if flt1 {
            if a0.is_float() || a0.is_int() {
                if a0.is_float() {
                    self.prog.expr_ty.insert(args[1].id, a0.clone());
                }
                return a0;
            }
            if a0.is_var() {
                self.unify(&a0, &Ty::f64());
                return Ty::f64();
            }
            self.err(args[1].span, format!("{} operands have different types", what));
            return Ty::Error;
        }
        if self.unify(&a0, &a1) {
            let r = self.resolve(&a0);
            if r.is_numeric() || r.is_var() || r == Ty::Error {
                if r.is_var() {
                    self.unify(&r, &Ty::i64());
                    return Ty::i64();
                }
                return r;
            }
            self.err(args[0].span, format!("{} requires numeric operands, found {}", what, ty_display(&r)));
            return Ty::Error;
        }
        self.err(args[0].span, format!("{} operands have different types: {} and {}", what, ty_display(&a0), ty_display(&a1)));
        Ty::Error
    }

    fn unify_read(&mut self, a: &Ty, b: &Ty) -> bool {
        let da = self.resolve(a.deref());
        let db = self.resolve(b.deref());
        self.unify(&da, &db)
    }

    // ------------------------------------------------------------------
    // Patterns
    // ------------------------------------------------------------------

    fn check_pattern(&mut self, pat: &Pattern, ty: Ty, bindings: &mut Vec<(String, Ty, Span)>) {
        let ty = self.resolve(&ty);
        match pat {
            Pattern::Wild(_) => {}
            Pattern::Var(name, span) => {
                bindings.push((name.clone(), ty, *span));
            }
            Pattern::Bool(b, span) => {
                if !(ty == Ty::Bool || ty == Ty::Var(0) || matches!(ty, Ty::Var(_)) || ty == Ty::Error) {
                    self.err(*span, format!("boolean pattern cannot match {}", ty_display(&ty)));
                }
            }
            Pattern::Int(_, span) => {
                if !(ty.is_int() || matches!(ty, Ty::Var(_)) || ty == Ty::Error) {
                    self.err(*span, format!("integer pattern cannot match {}", ty_display(&ty)));
                }
                if matches!(ty, Ty::Var(_)) {
                    self.unify(&ty, &Ty::i64());
                }
            }
            Pattern::Char(_, span) => {
                if !(ty == Ty::Char || ty == Ty::Error) {
                    self.err(*span, format!("character pattern cannot match {}", ty_display(&ty)));
                }
            }
            Pattern::Text(_, span) => {
                if !(ty == Ty::Text || ty == Ty::Error) {
                    self.err(*span, format!("text pattern cannot match {}", ty_display(&ty)));
                }
            }
            Pattern::Ctor(name, subpats, span) => {
                let eb = match &ty {
                    Ty::Named(c, _) => Some(c.clone()),
                    _ => None,
                };
                let ci = match self.resolve_constructor_expected(name, eb.as_deref(), *span) {
                    Some(c) => c,
                    None => {
                        self.err(*span, format!("unknown constructor '{}' in pattern", name));
                        for sp in subpats {
                            self.check_pattern(sp, Ty::Error, bindings);
                        }
                        return;
                    }
                };
                if !self.check_ctor_visibility(&ci, *span) {
                    for sp in subpats {
                        self.check_pattern(sp, Ty::Error, bindings);
                    }
                    return;
                }
                let bp = self.prog.blueprints.get(&ci.bp_canon).cloned().unwrap();
                let map: HashMap<String, Ty> = bp
                    .type_params
                    .iter()
                    .map(|tp| (tp.clone(), self.fresh_var()))
                    .collect();
                let targs: Vec<Ty> = bp.type_params.iter().map(|tp| map.get(tp).cloned().unwrap_or(Ty::Error)).collect();
                let expected = Ty::Named(bp.canon.clone(), targs.clone());
                if !(self.unify(&ty, &expected) || ty == Ty::Error) {
                    self.err(*span, format!("pattern '{}' cannot match {}", name, ty_display(&ty)));
                }
                let fields: Vec<FieldInfo> = match (&ci.case, &bp.kind) {
                    (None, BlueprintKindInfo::Record(f)) => f.clone(),
                    (Some(c), BlueprintKindInfo::Choice(cases)) => cases.iter().find(|x| &x.name == c).map(|x| x.fields.clone()).unwrap_or_default(),
                    _ => vec![],
                };
                if fields.len() != subpats.len() {
                    self.err(*span, format!("constructor '{}' has {} field(s), pattern has {}", name, fields.len(), subpats.len()));
                }
                for (i, sp) in subpats.iter().enumerate() {
                    let fty = fields.get(i).map(|f| self.resolve(&subst_ty(&f.ty, &map))).unwrap_or(Ty::Error);
                    self.check_pattern(sp, fty, bindings);
                }
            }
            Pattern::Or(alts, span) => {
                let mut first: Option<Vec<(String, Ty, Span)>> = None;
                for a in alts {
                    let mut bs = Vec::new();
                    self.check_pattern(a, ty.clone(), &mut bs);
                    if let Some(prev) = &first {
                        if prev.len() != bs.len() || prev.iter().zip(bs.iter()).any(|(x, y)| x.0 != y.0) {
                            self.err(*span, "or-pattern alternatives must bind the same names");
                        }
                    } else {
                        first = Some(bs);
                    }
                }
                if let Some(bs) = first {
                    bindings.extend(bs);
                }
            }
        }
    }

    fn check_exhaustive(&mut self, expr: &Expr, scrut_ty: Ty, arms: &[MatchArm]) {
        let ty = self.resolve(scrut_ty.deref());
        let rows: Vec<(&Pattern, bool)> = arms.iter().map(|a| (&a.pattern, a.guard.is_some())).collect();
        // unreachable check: an unguarded wildcard/var makes later arms unreachable
        let mut seen_catch_all = false;
        for (p, guarded) in &rows {
            if seen_catch_all {
                self.err(p.span(), "unreachable match arm: earlier arm already matches everything");
            }
            if !guarded && matches!(p, Pattern::Wild(_) | Pattern::Var(_, _)) {
                seen_catch_all = true;
            }
        }
        let total: Vec<&Pattern> = rows.iter().filter(|(_, g)| !g).map(|(p, _)| *p).collect();
        if let Ty::Named(canon, _) = &ty {
            if let Some(bp) = self.prog.blueprints.get(canon).cloned() {
                if bp.set != self.current_set_name() {
                    if let BlueprintKindInfo::Choice(cases) = &bp.kind {
                        if cases.iter().any(|c| c.is_private) {
                            let has_catch_all = total
                                .iter()
                                .any(|p| matches!(p, Pattern::Wild(_) | Pattern::Var(_, _)));
                            if !has_catch_all {
                                self.err(
                                    expr.span,
                                    format!(
                                        "non-exhaustive match on {}: private cases of blueprint '{}' require a catch-all '_' arm outside set '{}'",
                                        ty_display(&ty),
                                        bp.short,
                                        bp.set
                                    ),
                                );
                                return;
                            }
                        }
                    }
                }
            }
        }
        if !self.exhaustive_ty(&ty, &total) {
            self.err(expr.span, format!("non-exhaustive match on {}", ty_display(&ty)));
        }
    }

    fn ctor_name_matches_bp(&mut self, pname: &str, bp_canon: &str, case: &str) -> bool {
        if pname == case {
            return true;
        }
        if let Some((qual, ctor)) = pname.split_once("::") {
            if ctor == case {
                if let Some(c) = self.lookup_blueprint(qual) {
                    return c == bp_canon;
                }
            }
            return false;
        }
        self.prog
            .blueprints
            .get(bp_canon)
            .map(|b| b.short == pname)
            .unwrap_or(false)
    }

    fn exhaustive_ty(&mut self, ty: &Ty, pats: &[&Pattern]) -> bool {
        let pats = expand_or(pats);
        if pats.iter().any(|p| matches!(p, Pattern::Wild(_) | Pattern::Var(_, _))) {
            return true;
        }
        let ty_r = self.resolve(ty);
        match &ty_r {
            Ty::Error | Ty::Var(_) | Ty::Never => true,
            Ty::Bool => {
                let has_t = pats.iter().any(|p| matches!(p, Pattern::Bool(true, _)));
                let has_f = pats.iter().any(|p| matches!(p, Pattern::Bool(false, _)));
                has_t && has_f
            }
            Ty::Int(_) => false, // only wildcard covers all ints
            Ty::Char => false,
            Ty::Text => false,
            Ty::Named(canon, targs) => {
                let bp = self.prog.blueprints.get(canon).cloned();
                match bp.map(|b| (b, targs.clone())) {
                    Some((b, targs)) => {
                        let mut map = HashMap::new();
                        for (i, tp) in b.type_params.iter().enumerate() {
                            map.insert(tp.clone(), targs.get(i).cloned().unwrap_or(Ty::Error));
                        }
                        match &b.kind {
                            BlueprintKindInfo::Record(fields) => {
                                // project each row to field patterns
                                let fty: Vec<Ty> = fields.iter().map(|f| subst_ty(&f.ty, &map)).collect();
                                let rows: Vec<Vec<&Pattern>> = pats
                                    .iter()
                                    .map(|p| match p {
                                        Pattern::Ctor(_, subs, _) => subs.iter().collect(),
                                        _ => vec![],
                                    })
                                    .collect();
                                if rows.iter().any(|r| r.is_empty()) {
                                    return true;
                                }
                                self.exhaustive_tuple(&fty, &rows)
                            }
                            BlueprintKindInfo::Choice(cases) => {
                                for c in cases {
                                    let cty: Vec<Ty> = c.fields.iter().map(|f| subst_ty(&f.ty, &map)).collect();
                                    let mut rows: Vec<Vec<&Pattern>> = Vec::new();
                                    for p in &pats {
                                        match p {
                                            Pattern::Ctor(n, subs, _) if self.ctor_name_matches_bp(n, canon, &c.name) => {
                                                if cty.is_empty() {
                                                    rows.push(vec![]);
                                                } else {
                                                    rows.push(subs.iter().collect());
                                                }
                                            }
                                            _ => {}
                                        }
                                    }
                                    if cty.is_empty() {
                                        if !rows.iter().any(|r| r.is_empty() || r.len() == 0) {
                                            return false;
                                        }
                                        if rows.is_empty() {
                                            return false;
                                        }
                                    } else if !self.exhaustive_tuple(&cty, &rows) {
                                        return false;
                                    }
                                }
                                true
                            }
                        }
                    }
                    None => false,
                }
            }
            _ => pats.iter().any(|p| matches!(p, Pattern::Wild(_) | Pattern::Var(_, _))),
        }
    }

    fn exhaustive_tuple(&mut self, tys: &[Ty], rows: &[Vec<&Pattern>]) -> bool {
        if tys.is_empty() {
            return !rows.is_empty();
        }
        if rows.is_empty() {
            return false;
        }
        if rows.iter().any(|r| matches!(r.first(), Some(Pattern::Wild(_)) | Some(Pattern::Var(_, _)))) {
            // wildcard in first column: remaining columns must be exhaustive for default rows
            let rest: Vec<Vec<&Pattern>> = rows
                .iter()
                .filter(|r| matches!(r.first(), Some(Pattern::Wild(_)) | Some(Pattern::Var(_, _))))
                .map(|r| r[1..].to_vec())
                .collect();
            if self.exhaustive_tuple(&tys[1..], &rest) {
                return true;
            }
        }
        let first = &tys[0];
        match first {
            Ty::Bool => {
                for b in [true, false] {
                    let sub: Vec<Vec<&Pattern>> = rows
                        .iter()
                        .filter_map(|r| match r.first() {
                            Some(Pattern::Bool(x, _)) if *x == b => Some(r[1..].to_vec()),
                            _ => None,
                        })
                        .collect();
                    if !self.exhaustive_tuple(&tys[1..], &sub) {
                        return false;
                    }
                }
                true
            }
            Ty::Named(canon, _) => {
                let bp = match self.prog.blueprints.get(canon).cloned() {
                    Some(b) => b,
                    None => return false,
                };
                match &bp.kind {
                    BlueprintKindInfo::Record(fields) => {
                        let mut expanded: Vec<Vec<&Pattern>> = Vec::new();
                        for r in rows {
                            match r.first() {
                                Some(Pattern::Ctor(_, subs, _)) => {
                                    let mut nr = subs.iter().collect::<Vec<_>>();
                                    nr.extend_from_slice(&r[1..]);
                                    expanded.push(nr);
                                }
                                _ => {}
                            }
                        }
                        // field types need substitution args (approx: use field Gens -> ignore)
                        let mut new_tys: Vec<Ty> = fields.iter().map(|f| f.ty.clone()).collect();
                        new_tys.extend_from_slice(&tys[1..]);
                        if fields.is_empty() {
                            self.exhaustive_tuple(&tys[1..], rows)
                        } else {
                            self.exhaustive_tuple(&new_tys, &expanded)
                        }
                    }
                    BlueprintKindInfo::Choice(cases) => {
                        let mut any_patterns = false;
                        for c in cases {
                            let mut expanded: Vec<Vec<&Pattern>> = Vec::new();
                            for r in rows {
                                if let Some(Pattern::Ctor(n, subs, _)) = r.first() {
                                    if self.ctor_name_matches_bp(n, canon, &c.name) {
                                        let mut nr = subs.iter().collect::<Vec<_>>();
                                        nr.extend_from_slice(&r[1..]);
                                        expanded.push(nr);
                                    }
                                }
                            }
                            if !expanded.is_empty() {
                                any_patterns = true;
                                let mut new_tys: Vec<Ty> = c.fields.iter().map(|f| f.ty.clone()).collect();
                                new_tys.extend_from_slice(&tys[1..]);
                                if !self.exhaustive_tuple(&new_tys, &expanded) {
                                    return false;
                                }
                            } else {
                                return false;
                            }
                        }
                        any_patterns
                    }
                }
            }
            Ty::Int(_) | Ty::Char | Ty::Text | Ty::Float(_) => false,
            Ty::Var(_) | Ty::Error | Ty::Never => true,
            _ => false,
        }
    }
}

fn expand_or<'a>(pats: &[&'a Pattern]) -> Vec<&'a Pattern> {
    let mut out: Vec<&Pattern> = Vec::new();
    for p in pats {
        expand_or_into(p, &mut out);
    }
    out
}

fn expand_or_into<'a>(p: &'a Pattern, out: &mut Vec<&'a Pattern>) {
    match p {
        Pattern::Or(alts, _) => {
            for a in alts {
                expand_or_into(a, out);
            }
        }
        _ => out.push(p),
    }
}

fn int_fits(v: i128, w: IntWidth) -> bool {
    if w.signed() {
        let bits = w.bits();
        let min = -(1i128 << (bits - 1));
        let max = (1i128 << (bits - 1)) - 1;
        v >= min && v <= max
    } else {
        let bits = w.bits();
        if bits == 128 {
            v >= 0
        } else {
            let max = (1i128 << bits) - 1;
            v >= 0 && v <= max
        }
    }
}

fn contract_name_short(ci: &ContractInfo) -> String {
    ci.short.clone()
}

fn lock_type_elem(ty: &Ty, lock_short: &str) -> Option<Ty> {
    if let Some(e) = container_inner(ty, lock_short) {
        return Some(e);
    }
    if let Some(arc_inner) = container_inner(ty, "Arc") {
        if let Some(e) = container_inner(&arc_inner, lock_short) {
            return Some(e);
        }
    }
    None
}

pub(crate) fn contains_lock_guard(ty: &Ty) -> bool {
    match ty {
        Ty::Named(c, args) => {
            if matches!(
                c.as_str(),
                "Prelude.MutexGuard" | "Prelude.RwLockReadGuard" | "Prelude.RwLockWriteGuard"
            ) {
                return true;
            }
            args.iter().any(contains_lock_guard)
        }
        Ty::View(t) | Ty::Edit(t) | Ty::Task(t) | Ty::Range(t) => contains_lock_guard(t),
        Ty::Any(_, args) => args.iter().any(contains_lock_guard),
        Ty::Cane(ps, r) => ps.iter().any(|(_, t)| contains_lock_guard(t)) || contains_lock_guard(r),
        Ty::Assoc { self_ty, .. } => contains_lock_guard(self_ty),
        _ => false,
    }
}

fn impl_owner_set(prog: &ProgramInfo, ty: &Ty) -> String {
    match ty {
        Ty::Named(canon, _) => {
            if let Some(bp) = prog.blueprints.get(canon) {
                bp.set.clone()
            } else if canon.starts_with("Prelude.") {
                "Prelude".to_string()
            } else {
                "Prelude".to_string()
            }
        }
        Ty::View(t) | Ty::Edit(t) | Ty::Task(t) | Ty::Range(t) => impl_owner_set(prog, t),
        Ty::Unit
        | Ty::Bool
        | Ty::Char
        | Ty::Int(_)
        | Ty::Float(_)
        | Ty::Text
        | Ty::Bytes
        | Ty::Never
        | Ty::Error
        | Ty::Var(_)
        | Ty::Gen(_)
        | Ty::Assoc { .. }
        | Ty::Cane(_, _)
        | Ty::Any(_, _)
        | Ty::ArrayLen(_) => "Prelude".to_string(),
    }
}

fn rewrite_assoc_any(ty: &Ty, contract_canon: &str, assoc: &HashMap<String, Ty>) -> Ty {
    match ty {
        Ty::Assoc { contract, self_ty, name } => {
            let st = rewrite_assoc_any(self_ty, contract_canon, assoc);
            if contract == contract_canon {
                if let Some(b) = assoc.get(name) {
                    return b.clone();
                }
            }
            Ty::Assoc { contract: contract.clone(), self_ty: Box::new(st), name: name.clone() }
        }
        Ty::Named(n, args) => Ty::Named(n.clone(), args.iter().map(|a| rewrite_assoc_any(a, contract_canon, assoc)).collect()),
        Ty::View(t) => Ty::View(Box::new(rewrite_assoc_any(t, contract_canon, assoc))),
        Ty::Edit(t) => Ty::Edit(Box::new(rewrite_assoc_any(t, contract_canon, assoc))),
        Ty::Task(t) => Ty::Task(Box::new(rewrite_assoc_any(t, contract_canon, assoc))),
        Ty::Range(t) => Ty::Range(Box::new(rewrite_assoc_any(t, contract_canon, assoc))),
        Ty::Any(c, args) => Ty::Any(c.clone(), args.iter().map(|a| rewrite_assoc_any(a, contract_canon, assoc)).collect()),
        Ty::Cane(ps, r) => Ty::Cane(
            ps.iter().map(|(m, t)| (*m, rewrite_assoc_any(t, contract_canon, assoc))).collect(),
            Box::new(rewrite_assoc_any(r, contract_canon, assoc)),
        ),
        _ => ty.clone(),
    }
}

fn rewrite_assoc_for_impl(ty: &Ty, impl_ty: &Ty, contract_canon: &str, assoc: &HashMap<String, Ty>) -> Ty {
    match ty {
        Ty::Assoc { contract, self_ty, name } => {
            let st = rewrite_assoc_for_impl(self_ty, impl_ty, contract_canon, assoc);
            if contract == contract_canon && &st == impl_ty {
                if let Some(b) = assoc.get(name) {
                    return b.clone();
                }
            }
            Ty::Assoc { contract: contract.clone(), self_ty: Box::new(st), name: name.clone() }
        }
        Ty::Named(n, args) => Ty::Named(
            n.clone(),
            args.iter().map(|a| rewrite_assoc_for_impl(a, impl_ty, contract_canon, assoc)).collect(),
        ),
        Ty::View(t) => Ty::View(Box::new(rewrite_assoc_for_impl(t, impl_ty, contract_canon, assoc))),
        Ty::Edit(t) => Ty::Edit(Box::new(rewrite_assoc_for_impl(t, impl_ty, contract_canon, assoc))),
        Ty::Task(t) => Ty::Task(Box::new(rewrite_assoc_for_impl(t, impl_ty, contract_canon, assoc))),
        Ty::Range(t) => Ty::Range(Box::new(rewrite_assoc_for_impl(t, impl_ty, contract_canon, assoc))),
        Ty::Any(c, args) => Ty::Any(
            c.clone(),
            args.iter().map(|a| rewrite_assoc_for_impl(a, impl_ty, contract_canon, assoc)).collect(),
        ),
        Ty::Cane(ps, r) => Ty::Cane(
            ps.iter().map(|(m, t)| (*m, rewrite_assoc_for_impl(t, impl_ty, contract_canon, assoc))).collect(),
            Box::new(rewrite_assoc_for_impl(r, impl_ty, contract_canon, assoc)),
        ),
        _ => ty.clone(),
    }
}

fn impl_heads_overlap(ty_a: &Ty, args_a: &[Ty], ty_b: &Ty, args_b: &[Ty]) -> bool {
    if !patterns_overlap(ty_a, ty_b) {
        return false;
    }
    if !args_a.is_empty() && !args_b.is_empty() {
        if args_a.len() != args_b.len() {
            return true;
        }
        return args_a.iter().zip(args_b.iter()).all(|(a, b)| patterns_overlap(a, b));
    }
    true
}

fn patterns_overlap(a: &Ty, b: &Ty) -> bool {
    fn unify(a: &Ty, b: &Ty, lm: &mut HashMap<String, Ty>, rm: &mut HashMap<String, Ty>, depth: usize) -> bool {
        if depth > 64 {
            return true;
        }
        if let Ty::Gen(n) = a {
            if let Some(prev) = lm.get(n).cloned() {
                return unify(&prev, b, lm, rm, depth + 1);
            }
            lm.insert(n.clone(), b.clone());
            return true;
        }
        if let Ty::Gen(n) = b {
            if let Some(prev) = rm.get(n).cloned() {
                return unify(a, &prev, lm, rm, depth + 1);
            }
            rm.insert(n.clone(), a.clone());
            return true;
        }
        match (a, b) {
            (Ty::View(x), Ty::View(y)) | (Ty::Edit(x), Ty::Edit(y)) => unify(x, y, lm, rm, depth + 1),
            (Ty::Task(x), Ty::Task(y)) => unify(x, y, lm, rm, depth + 1),
            (Ty::Range(x), Ty::Range(y)) => unify(x, y, lm, rm, depth + 1),
            (Ty::Named(n1, a1), Ty::Named(n2, a2)) => {
                n1 == n2 && a1.len() == a2.len() && a1.iter().zip(a2.iter()).all(|(x, y)| unify(x, y, lm, rm, depth + 1))
            }
            (Ty::Any(c1, a1), Ty::Any(c2, a2)) => {
                c1 == c2 && a1.len() == a2.len() && a1.iter().zip(a2.iter()).all(|(x, y)| unify(x, y, lm, rm, depth + 1))
            }
            (Ty::Assoc { contract: c1, self_ty: s1, name: n1 }, Ty::Assoc { contract: c2, self_ty: s2, name: n2 }) => {
                c1 == c2 && n1 == n2 && unify(s1, s2, lm, rm, depth + 1)
            }
            (Ty::Cane(p1, r1), Ty::Cane(p2, r2)) => {
                p1.len() == p2.len()
                    && p1.iter().zip(p2.iter()).all(|((m1, t1), (m2, t2))| m1 == m2 && unify(t1, t2, lm, rm, depth + 1))
                    && unify(r1, r2, lm, rm, depth + 1)
            }
            (Ty::Var(_), _) | (_, Ty::Var(_)) => false,
            (Ty::Error, _) | (_, Ty::Error) => false,
            _ => a == b,
        }
    }
    let mut lm = HashMap::new();
    let mut rm = HashMap::new();
    unify(a, b, &mut lm, &mut rm, 0)
}

fn collect_impl_gens(te: &TypeExpr, out: &mut HashMap<String, Ty>) {
    match te {
        TypeExpr::Named(n, args) => {
            if args.is_empty() {
                let is_builtin_type = matches!(
                    n.as_str(),
                    "Int" | "i64" | "Float" | "f64" | "F32" | "f32" | "Bool" | "Char" | "Text"
                        | "String" | "Bytes" | "Unit" | "Never" | "Byte" | "U8" | "U16" | "U32"
                        | "U64" | "I8" | "I16" | "I32" | "ISize" | "USize" | "u8" | "u16" | "u32"
                        | "u64" | "i8" | "i16" | "i32" | "isize" | "usize" | "Self"
                );
                if !is_builtin_type && n.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false) && n.len() <= 2 {
                    out.entry(n.clone()).or_insert_with(|| Ty::Gen(n.clone()));
                }
            }
            for a in args {
                collect_impl_gens(a, out);
            }
        }
        TypeExpr::View(t) | TypeExpr::Edit(t) | TypeExpr::Take(t) => collect_impl_gens(t, out),
        TypeExpr::Cane(ps, r) => {
            for (_, t) in ps {
                collect_impl_gens(t, out);
            }
            collect_impl_gens(r, out);
        }
        TypeExpr::Any(_, args, assoc) => {
            for a in args {
                collect_impl_gens(a, out);
            }
            for (_, t, _) in assoc {
                collect_impl_gens(t, out);
            }
        }
        TypeExpr::Projection(_, _) | TypeExpr::Infer => {}
    }
}

/// Collect `decl_id`s of local bindings declared outside, but referenced from
/// inside, a lambda expression in `exprs`. Used to box mutable locals shared
/// with closures.
pub fn captured_decl_ids(exprs: &[Expr], prog: &ProgramInfo) -> HashSet<u32> {
    let mut out = HashSet::new();
    let mut depths: HashMap<u32, usize> = HashMap::new();
    for e in exprs {
        collect_captured_decl_ids_expr(e, 0, prog, &mut depths, &mut out);
    }
    out
}

fn collect_captured_decl_ids_expr(
    e: &Expr,
    depth: usize,
    prog: &ProgramInfo,
    depths: &mut HashMap<u32, usize>,
    out: &mut HashSet<u32>,
) {
    match &e.kind {
        ExprKind::Var(_) => {
            if let Some(Resolve::Local { decl_id, .. }) = prog.resolved.get(&e.id) {
                if depths.get(decl_id).map(|d| *d < depth).unwrap_or(false) {
                    out.insert(*decl_id);
                }
            }
        }
        ExprKind::Call(callee, args) => {
            collect_captured_decl_ids_expr(callee, depth, prog, depths, out);
            for a in args {
                collect_captured_decl_ids_expr(a, depth, prog, depths, out);
            }
        }
        ExprKind::Let { value, .. } => {
            if let Some(id) = prog.let_decl_ids.get(&e.id) {
                depths.insert(*id, depth);
            }
            collect_captured_decl_ids_expr(value, depth, prog, depths, out);
        }
        ExprKind::Put { value, .. } => {
            if let Some(id) = prog.put_decl_ids.get(&e.id) {
                if depths.get(id).map(|d| *d < depth).unwrap_or(false) {
                    out.insert(*id);
                }
            }
            collect_captured_decl_ids_expr(value, depth, prog, depths, out);
        }
        ExprKind::Get { object, .. } => collect_captured_decl_ids_expr(object, depth, prog, depths, out),
        ExprKind::If { cond, then_branch, else_branch } => {
            collect_captured_decl_ids_expr(cond, depth, prog, depths, out);
            collect_captured_decl_ids_expr(then_branch, depth, prog, depths, out);
            collect_captured_decl_ids_expr(else_branch, depth, prog, depths, out);
        }
        ExprKind::Do(body) | ExprKind::Unsafe(body) | ExprKind::Loop { body } => {
            for x in body {
                collect_captured_decl_ids_expr(x, depth, prog, depths, out);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_captured_decl_ids_expr(scrutinee, depth, prog, depths, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    collect_captured_decl_ids_expr(g, depth, prog, depths, out);
                }
                for x in &arm.body {
                    collect_captured_decl_ids_expr(x, depth, prog, depths, out);
                }
            }
        }
        ExprKind::While { cond, body } => {
            collect_captured_decl_ids_expr(cond, depth, prog, depths, out);
            for x in body {
                collect_captured_decl_ids_expr(x, depth, prog, depths, out);
            }
        }
        ExprKind::For { iter, body, .. } => {
            collect_captured_decl_ids_expr(iter, depth, prog, depths, out);
            for x in body {
                collect_captured_decl_ids_expr(x, depth, prog, depths, out);
            }
        }
        ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Try(v)
        | ExprKind::Spawn(v) | ExprKind::Await(v) => {
            collect_captured_decl_ids_expr(v, depth, prog, depths, out);
        }
        ExprKind::Break(None) | ExprKind::Return(None) | ExprKind::Continue => {}
        ExprKind::Lambda { body, .. } => {
            for x in body {
                collect_captured_decl_ids_expr(x, depth + 1, prog, depths, out);
            }
        }
        _ => {}
    }
}

/// Collect captured local declaration ids across every function-like body in
/// the checked program (used by the interpreter's shared-cell cleanup model).
pub fn all_captured_decl_ids(prog: &ProgramInfo) -> HashSet<u32> {
    let mut out = HashSet::new();
    for c in prog.canes.values() {
        out.extend(captured_decl_ids(&c.def.body, prog));
    }
    for imp in &prog.impls {
        for m in imp.methods.values() {
            out.extend(captured_decl_ids(&m.def.body, prog));
        }
    }
    for c in prog.consts.values() {
        out.extend(captured_decl_ids(std::slice::from_ref(&c.value), prog));
    }
    for c in prog.statics.values() {
        out.extend(captured_decl_ids(std::slice::from_ref(&c.value), prog));
    }
    for t in &prog.tests {
        out.extend(captured_decl_ids(&t.body, prog));
    }
    for c in prog.contracts.values() {
        for m in &c.methods {
            out.extend(captured_decl_ids(&m.body, prog));
        }
    }
    out
}

/// Entry point used by the driver.
pub fn check_files(files: Vec<FileAst>) -> ProgramInfo {
    let checker = Checker::new(files);
    checker.check()
}
