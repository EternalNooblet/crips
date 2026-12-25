//! Type representation, definitions and substitution helpers.

use crate::ast::{BlueprintKind, CaneDef, Expr, Mode, Pattern, TypeExpr};
use std::collections::HashMap;

pub fn is_simd_canon(c: &str) -> bool {
    matches!(
        c,
        "Prelude.F32x4"
            | "Prelude.F64x2"
            | "Prelude.I32x4"
            | "Prelude.I64x2"
            | "Prelude.U8x16"
            | "Prelude.F32x8"
            | "Prelude.F64x4"
            | "Prelude.I32x8"
            | "Prelude.I64x4"
            | "Prelude.U8x32"
            | "Prelude.Vec4f"
            | "Prelude.Vec2d"
            | "Prelude.Vec4i"
    )
}

/// (canonical short name, lane count, scalar element type)
pub fn simd_info(ty: &Ty) -> Option<(&'static str, usize, Ty)> {
    let c = match ty.deref() {
        Ty::Named(c, _) => c.as_str(),
        _ => return None,
    };
    Some(match c {
        "Prelude.F32x4" | "Prelude.Vec4f" => ("F32x4", 4, Ty::Float(FloatWidth::F32)),
        "Prelude.F64x2" | "Prelude.Vec2d" => ("F64x2", 2, Ty::Float(FloatWidth::F64)),
        "Prelude.I32x4" | "Prelude.Vec4i" => ("I32x4", 4, Ty::Int(IntWidth::I32)),
        "Prelude.I64x2" => ("I64x2", 2, Ty::Int(IntWidth::I64)),
        "Prelude.U8x16" => ("U8x16", 16, Ty::Int(IntWidth::U8)),
        "Prelude.F32x8" => ("F32x8", 8, Ty::Float(FloatWidth::F32)),
        "Prelude.F64x4" => ("F64x4", 4, Ty::Float(FloatWidth::F64)),
        "Prelude.I32x8" => ("I32x8", 8, Ty::Int(IntWidth::I32)),
        "Prelude.I64x4" => ("I64x4", 4, Ty::Int(IntWidth::I64)),
        "Prelude.U8x32" => ("U8x32", 32, Ty::Int(IntWidth::U8)),
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IntWidth {
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    Isize,
    Usize,
}

impl IntWidth {
    pub fn bits(&self) -> u32 {
        match self {
            IntWidth::I8 | IntWidth::U8 => 8,
            IntWidth::I16 | IntWidth::U16 => 16,
            IntWidth::I32 | IntWidth::U32 => 32,
            IntWidth::I64 | IntWidth::U64 => 64,
            IntWidth::Isize | IntWidth::Usize => 64,
        }
    }
    pub fn signed(&self) -> bool {
        matches!(self, IntWidth::I8 | IntWidth::I16 | IntWidth::I32 | IntWidth::I64 | IntWidth::Isize)
    }
    pub fn name(&self) -> &'static str {
        match self {
            IntWidth::I8 => "i8",
            IntWidth::I16 => "i16",
            IntWidth::I32 => "i32",
            IntWidth::I64 => "i64",
            IntWidth::U8 => "u8",
            IntWidth::U16 => "u16",
            IntWidth::U32 => "u32",
            IntWidth::U64 => "u64",
            IntWidth::Isize => "isize",
            IntWidth::Usize => "usize",
        }
    }
    pub fn c_name(&self) -> &'static str {
        match self {
            IntWidth::I8 => "int8_t",
            IntWidth::I16 => "int16_t",
            IntWidth::I32 => "int32_t",
            IntWidth::I64 => "int64_t",
            IntWidth::U8 => "uint8_t",
            IntWidth::U16 => "uint16_t",
            IntWidth::U32 => "uint32_t",
            IntWidth::U64 => "uint64_t",
            IntWidth::Isize => "intptr_t",
            IntWidth::Usize => "size_t",
        }
    }
    pub fn from_suffix(s: &str) -> Option<IntWidth> {
        Some(match s {
            "i8" => IntWidth::I8,
            "i16" => IntWidth::I16,
            "i32" => IntWidth::I32,
            "i64" => IntWidth::I64,
            "u8" => IntWidth::U8,
            "u16" => IntWidth::U16,
            "u32" => IntWidth::U32,
            "u64" => IntWidth::U64,
            "isize" => IntWidth::Isize,
            "usize" => IntWidth::Usize,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatWidth {
    F32,
    F64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ty {
    Unit,
    Bool,
    Char,
    Int(IntWidth),
    Float(FloatWidth),
    Text,
    Bytes,
    Never,
    Error,
    Var(u32),
    Gen(String),
    Named(String, Vec<Ty>),
    View(Box<Ty>),
    Edit(Box<Ty>),
    Cane(Vec<(Mode, Ty)>, Box<Ty>),
    Any(String, Vec<Ty>),
    Task(Box<Ty>),
    Range(Box<Ty>),
    /// Compile-time length argument for fixed-size `(Array T N)`.
    ArrayLen(usize),
}

impl Ty {
    pub fn i64() -> Ty {
        Ty::Int(IntWidth::I64)
    }
    pub fn u64() -> Ty {
        Ty::Int(IntWidth::U64)
    }
    pub fn f64() -> Ty {
        Ty::Float(FloatWidth::F64)
    }
    pub fn is_var(&self) -> bool {
        matches!(self, Ty::Var(_))
    }
    pub fn is_never(&self) -> bool {
        matches!(self, Ty::Never)
    }
    pub fn is_error(&self) -> bool {
        matches!(self, Ty::Error)
    }
    pub fn deref(&self) -> &Ty {
        match self {
            Ty::View(t) | Ty::Edit(t) => t,
            _ => self,
        }
    }
    pub fn is_view_like(&self) -> bool {
        matches!(self, Ty::View(_) | Ty::Edit(_))
    }
    /// Copy types: scalars, unit, views and dynamic handles.
    pub fn is_copy(&self) -> bool {
        match self {
            Ty::Unit
            | Ty::Bool
            | Ty::Char
            | Ty::Int(_)
            | Ty::Float(_)
            | Ty::Never
            | Ty::Error
            | Ty::View(_)
            | Ty::Edit(_)
            | Ty::Any(_, _)
            | Ty::Range(_)
            | Ty::ArrayLen(_) => true,
            Ty::Named(c, _) if c == "Prelude.RawPtr" || is_simd_canon(c) => true,
            _ => false,
        }
    }
    pub fn is_numeric(&self) -> bool {
        matches!(self, Ty::Int(_) | Ty::Float(_))
    }
    pub fn is_int(&self) -> bool {
        matches!(self, Ty::Int(_))
    }
    pub fn is_float(&self) -> bool {
        matches!(self, Ty::Float(_))
    }
    pub fn is_text(&self) -> bool {
        matches!(self, Ty::Text)
    }
    pub fn is_bool(&self) -> bool {
        matches!(self, Ty::Bool)
    }
    pub fn is_unit(&self) -> bool {
        matches!(self, Ty::Unit)
    }
    pub fn is_any(&self) -> bool {
        matches!(self, Ty::Any(_, _))
    }
}

pub fn subst_ty(ty: &Ty, map: &HashMap<String, Ty>) -> Ty {
    match ty {
        Ty::Gen(n) => map.get(n).cloned().unwrap_or_else(|| ty.clone()),
        Ty::Named(n, args) => {
            Ty::Named(n.clone(), args.iter().map(|a| subst_ty(a, map)).collect())
        }
        Ty::View(t) => Ty::View(Box::new(subst_ty(t, map))),
        Ty::Edit(t) => Ty::Edit(Box::new(subst_ty(t, map))),
        Ty::Cane(ps, r) => Ty::Cane(
            ps.iter().map(|(m, t)| (*m, subst_ty(t, map))).collect(),
            Box::new(subst_ty(r, map)),
        ),
        Ty::Any(c, args) => Ty::Any(c.clone(), args.iter().map(|a| subst_ty(a, map)).collect()),
        Ty::Task(t) => Ty::Task(Box::new(subst_ty(t, map))),
        Ty::Range(t) => Ty::Range(Box::new(subst_ty(t, map))),
        _ => ty.clone(),
    }
}

pub fn free_gens(ty: &Ty, out: &mut Vec<String>) {
    match ty {
        Ty::Gen(n) => {
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
        Ty::Named(_, args) | Ty::Any(_, args) => {
            for a in args {
                free_gens(a, out);
            }
        }
        Ty::View(t) | Ty::Edit(t) | Ty::Task(t) | Ty::Range(t) => free_gens(t, out),
        Ty::Cane(ps, r) => {
            for (_, t) in ps {
                free_gens(t, out);
            }
            free_gens(r, out);
        }
        _ => {}
    }
}

pub fn ty_display(ty: &Ty) -> String {
    match ty {
        Ty::Unit => "()".into(),
        Ty::Bool => "Bool".into(),
        Ty::Char => "Char".into(),
        Ty::Int(w) => match w {
            IntWidth::I64 => "Int".into(),
            _ => w.name().into(),
        },
        Ty::Float(w) => match w {
            FloatWidth::F64 => "Float".into(),
            FloatWidth::F32 => "F32".into(),
        },
        Ty::Text => "Text".into(),
        Ty::Bytes => "Bytes".into(),
        Ty::Never => "Never".into(),
        Ty::Error => "<error>".into(),
        Ty::Var(v) => format!("?{}", v),
        Ty::Gen(g) => g.clone(),
        Ty::Named(n, args) => {
            let short = n.rsplit('.').next().unwrap_or(n);
            if args.is_empty() {
                short.to_string()
            } else {
                format!(
                    "({} {})",
                    short,
                    args.iter().map(ty_display).collect::<Vec<_>>().join(" ")
                )
            }
        }
        Ty::View(t) => format!("(view {})", ty_display(t)),
        Ty::Edit(t) => format!("(edit {})", ty_display(t)),
        Ty::Cane(ps, r) => format!(
            "(cane ({}) -> {})",
            ps.iter()
                .map(|(m, t)| match m {
                    Mode::View => ty_display(t),
                    _ => format!("({} {})", m.name(), ty_display(t)),
                })
                .collect::<Vec<_>>()
                .join(" "),
            ty_display(r)
        ),
        Ty::Any(c, args) => {
            if args.is_empty() {
                format!("(any {})", c)
            } else {
                format!(
                    "(any {} {})",
                    c,
                    args.iter().map(ty_display).collect::<Vec<_>>().join(" ")
                )
            }
        }
        Ty::Task(t) => format!("(Task {})", ty_display(t)),
        Ty::Range(t) => format!("(Range {})", ty_display(t)),
        Ty::ArrayLen(n) => n.to_string(),
    }
}

/// Compile-time length argument stored in `(Array T N)` type arguments.
pub fn array_len_ty(n: usize) -> Ty {
    Ty::ArrayLen(n)
}

/// Extract the fixed length from a resolved `(Array T N)` type.
pub fn array_len_of(ty: &Ty) -> Option<usize> {
    if let Ty::Named(c, args) = ty.deref() {
        if c == "Prelude.Array" {
            if let Some(Ty::ArrayLen(n)) = args.get(1) {
                return Some(*n);
            }
        }
    }
    None
}

/// Extract the element type from a resolved `(Array T N)` type.
pub fn array_elem_ty(ty: &Ty) -> Option<Ty> {
    if let Ty::Named(c, args) = ty.deref() {
        if c == "Prelude.Array" {
            return args.first().cloned();
        }
    }
    None
}

#[derive(Clone, Debug)]
pub struct ParamInfo {
    pub name: String,
    pub mode: Mode,
    pub ty: Ty,
}

#[derive(Clone, Debug)]
pub struct BoundInfo {
    pub contract: String, // short contract name
    pub args: Vec<Ty>,
}

#[derive(Clone, Debug)]
pub struct FnSig {
    pub params: Vec<ParamInfo>,
    pub ret: Ty,
}

#[derive(Clone, Debug)]
pub struct CaneInfo {
    pub canon: String,
    pub short: String,
    pub set: String,
    pub type_params: Vec<String>,
    pub sig: FnSig,
    pub wheres: Vec<BoundInfo>,
    pub is_unsafe: bool,
    pub def: CaneDef,
    /// Hidden region scheme: indexes of input parameters a returned view may point into.
    pub view_deps: Vec<usize>,
    pub is_extern: bool,
    pub abi: String,
}

#[derive(Clone, Debug)]
pub struct FieldInfo {
    pub name: String,
    pub ty: Ty,
}

#[derive(Clone, Debug)]
pub struct CaseInfo {
    pub name: String,
    pub fields: Vec<FieldInfo>,
    pub tag: usize,
}

#[derive(Clone, Debug)]
pub enum BlueprintKindInfo {
    Record(Vec<FieldInfo>),
    Choice(Vec<CaseInfo>),
}

#[derive(Clone, Debug)]
pub struct BlueprintInfo {
    pub canon: String,
    pub short: String,
    pub set: String,
    pub type_params: Vec<String>,
    pub defaults: Vec<Option<Ty>>,
    pub kind: BlueprintKindInfo,
    pub is_copy: bool,
}

impl BlueprintInfo {
    pub fn case(&self, name: &str) -> Option<&CaseInfo> {
        match &self.kind {
            BlueprintKindInfo::Choice(cases) => cases.iter().find(|c| c.name == name),
            _ => None,
        }
    }
    pub fn fields(&self) -> Option<&[FieldInfo]> {
        match &self.kind {
            BlueprintKindInfo::Record(f) => Some(f),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ContractMethodInfo {
    pub name: String,
    pub sig: FnSig,
    pub wheres: Vec<BoundInfo>,
    pub has_default: bool,
    pub body: Vec<Expr>,
}

#[derive(Clone, Debug)]
pub struct ContractInfo {
    pub canon: String,
    pub short: String,
    pub set: String,
    pub type_params: Vec<String>,
    pub methods: Vec<ContractMethodInfo>,
}

impl ContractInfo {
    pub fn method(&self, name: &str) -> Option<&ContractMethodInfo> {
        self.methods.iter().find(|m| m.name == name)
    }
}

#[derive(Clone, Debug)]
pub struct ImplMethod {
    pub def: CaneDef,
    pub sig: FnSig,
    pub type_params: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ImplInfo {
    pub key: String,
    pub contract: String,
    pub contract_canon: String,
    pub ty: Ty,
    pub type_params: Vec<String>,
    pub wheres: Vec<BoundInfo>,
    pub methods: HashMap<String, ImplMethod>,
    pub set: String,
}

#[derive(Clone, Debug)]
pub enum Resolve {
    Local { name: String, mutable: bool, is_param: bool, mode: Mode, decl_id: u32 },
    Cane { canon: String },
    Extern { name: String, abi: String },
    Constructor { blueprint: String, case: Option<String>, tag: usize },
    Builtin(String),
    ContractMethod { contract: String, method: String, dynamic: bool, bound: bool },
    Const { canon: String },
    Static { canon: String },
    TypeName(String),
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub level: Level,
    pub message: String,
    pub code: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

impl Diagnostic {
    pub fn render(&self) -> String {
        let lvl = match self.level {
            Level::Error => "error",
            Level::Warning => "warning",
        };
        match &self.code {
            Some(c) => format!("{}:{}:{}: {}[{}]: {}", self.file, self.line, self.col, lvl, c, self.message),
            None => format!("{}:{}:{}: {}: {}", self.file, self.line, self.col, lvl, self.message),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RegionScheme {
    /// Indexes of parameters that the returned view may point into.
    pub view_deps: Vec<usize>,
}

/// Marker checks for cross-task transfer.
pub fn is_transfer(ty: &Ty, blueprints: &HashMap<String, BlueprintInfo>, impls: &[ImplInfo]) -> bool {
    match ty {
        Ty::Unit
        | Ty::Bool
        | Ty::Char
        | Ty::Int(_)
        | Ty::Float(_)
        | Ty::Text
        | Ty::Bytes
        | Ty::Never
        | Ty::Range(_) => true,
        Ty::View(t) => is_share(t, blueprints, impls),
        Ty::Edit(_) | Ty::Cane(_, _) | Ty::Any(_, _) | Ty::Error | Ty::Var(_) | Ty::Gen(_) => false,
        Ty::Task(t) => is_transfer(t, blueprints, impls),
        Ty::ArrayLen(_) => true,
        Ty::Named(canon, args) => {
            let short = canon.rsplit('.').next().unwrap_or(canon);
            match short {
                "Rc" | "Weak" | "RefCell" | "Cell" | "RawPtr" => false,
                "Array" => args.first().map(|a| is_transfer(a, blueprints, impls)).unwrap_or(false),
                "Arc" => args.iter().all(|a| is_transfer(a, blueprints, impls) && is_share(a, blueprints, impls)),
                "Mutex" | "RwLock" => args.iter().all(|a| is_transfer(a, blueprints, impls)),
                "F32x4" | "F64x2" | "I32x4" | "I64x2" | "U8x16" | "F32x8" | "F64x4" | "I32x8" | "I64x4" | "U8x32" => true,
                _ => {
                    if impls.iter().any(|i| i.contract == "Transfer" && i.ty == *ty) {
                        return true;
                    }
                    match blueprints.get(canon) {
                        Some(bp) => match &bp.kind {
                            BlueprintKindInfo::Record(fs) => {
                                fs.iter().all(|f| is_transfer(&subst_blueprint_ty(bp, &f.ty), blueprints, impls))
                            }
                            BlueprintKindInfo::Choice(cs) => cs.iter().all(|c| {
                                c.fields
                                    .iter()
                                    .all(|f| is_transfer(&subst_blueprint_ty(bp, &f.ty), blueprints, impls))
                            }),
                        },
                        None => false,
                    }
                }
            }
        }
    }
}

pub fn is_share(ty: &Ty, blueprints: &HashMap<String, BlueprintInfo>, impls: &[ImplInfo]) -> bool {
    match ty {
        Ty::Unit
        | Ty::Bool
        | Ty::Char
        | Ty::Int(_)
        | Ty::Float(_)
        | Ty::Text
        | Ty::Bytes
        | Ty::Never
        | Ty::Range(_) => true,
        Ty::View(t) => is_share(t, blueprints, impls),
        Ty::Edit(_) | Ty::Cane(_, _) | Ty::Any(_, _) | Ty::Error | Ty::Var(_) | Ty::Gen(_) => false,
        Ty::Task(_) | Ty::ArrayLen(_) => false,
        Ty::Named(canon, args) => {
            let short = canon.rsplit('.').next().unwrap_or(canon);
            match short {
                "Arc" => args.iter().all(|a| is_transfer(a, blueprints, impls) && is_share(a, blueprints, impls)),
                "F32x4" | "F64x2" | "I32x4" | "I64x2" | "U8x16" | "F32x8" | "F64x4" | "I32x8" | "I64x4" | "U8x32" => true,
                "Rc" | "List" | "Box" | "Map" | "Set" | "Array" | "Deque" | "Mutex" | "RwLock" | "Cell" | "RefCell" | "RawPtr" => false,
                _ => {
                    if impls.iter().any(|i| i.contract == "Share" && i.ty == *ty) {
                        return true;
                    }
                    match blueprints.get(canon) {
                        Some(bp) => match &bp.kind {
                            BlueprintKindInfo::Record(fs) => {
                                fs.iter().all(|f| is_share(&subst_blueprint_ty(bp, &f.ty), blueprints, impls))
                            }
                            BlueprintKindInfo::Choice(cs) => cs.iter().all(|c| {
                                c.fields
                                    .iter()
                                    .all(|f| is_share(&subst_blueprint_ty(bp, &f.ty), blueprints, impls))
                            }),
                        },
                        None => false,
                    }
                }
            }
        }
    }
}

pub fn subst_blueprint_ty(bp: &BlueprintInfo, ty: &Ty) -> Ty {
    let mut map = HashMap::new();
    for (i, p) in bp.type_params.iter().enumerate() {
        map.insert(p.clone(), Ty::Gen(format!("__bp{}", i)));
    }
    subst_ty(ty, &map)
}

/// Checks BlueprintKind at the AST boundary (kept for convenience).
pub fn blueprint_is_record(kind: &BlueprintKind) -> bool {
    matches!(kind, BlueprintKind::Record(_))
}

pub fn pattern_span(p: &Pattern) -> crate::sexpr::Span {
    p.span()
}

/// Names that are built-in generic containers provided by the compiler runtime.
pub fn builtin_container(name: &str) -> Option<usize> {
    match name {
        "List" | "Vec" => Some(1),
        "Box" => Some(1),
        "Map" | "HashMap" | "OrderedMap" => Some(2),
        "Set" | "HashSet" | "OrderedSet" => Some(1),
        "Array" => Some(2),
        "Rc" => Some(1),
        "Arc" => Some(1),
        "Weak" => Some(1),
        "Cell" => Some(1),
        "RefCell" => Some(1),
        "Mutex" => Some(1),
        "RwLock" => Some(1),
        "Arena" => Some(1),
        "Deque" => Some(1),
        "RawPtr" | "Ptr" => Some(1),
        _ => None,
    }
}

pub fn type_expr_has_take(t: &TypeExpr) -> bool {
    match t {
        TypeExpr::Take(_) => true,
        TypeExpr::Named(_, args) => args.iter().any(type_expr_has_take),
        TypeExpr::View(t) | TypeExpr::Edit(t) => type_expr_has_take(t),
        TypeExpr::Cane(ps, r) => ps.iter().any(|(_, t)| type_expr_has_take(t)) || type_expr_has_take(r),
        TypeExpr::Any(_, args) => args.iter().any(type_expr_has_take),
        TypeExpr::Infer => false,
    }
}
