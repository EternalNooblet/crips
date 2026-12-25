//! Abstract syntax tree and conversion from expanded s-expressions.

use crate::sexpr::{read_all, Span, Sexp, SexpKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    View,
    Edit,
    Take,
}

impl Mode {
    pub fn name(&self) -> &'static str {
        match self {
            Mode::View => "view",
            Mode::Edit => "edit",
            Mode::Take => "take",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeExpr {
    Named(String, Vec<TypeExpr>),
    View(Box<TypeExpr>),
    Edit(Box<TypeExpr>),
    Take(Box<TypeExpr>),
    Cane(Vec<(Mode, TypeExpr)>, Box<TypeExpr>),
    Any(String, Vec<TypeExpr>, Vec<(String, TypeExpr, Span)>),
    Projection(String, String),
    Infer,
}

impl TypeExpr {
    pub fn name(&self) -> String {
        match self {
            TypeExpr::Named(n, args) => {
                if args.is_empty() {
                    n.clone()
                } else {
                    format!(
                        "({} {})",
                        n,
                        args.iter().map(|a| a.name()).collect::<Vec<_>>().join(" ")
                    )
                }
            }
            TypeExpr::View(t) => format!("(view {})", t.name()),
            TypeExpr::Edit(t) => format!("(edit {})", t.name()),
            TypeExpr::Take(t) => format!("(take {})", t.name()),
            TypeExpr::Cane(params, ret) => {
                let ps = params
                    .iter()
                    .map(|(m, t)| match m {
                        Mode::View => t.name(),
                        _ => format!("({} {})", m.name(), t.name()),
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("(cane ({}) -> {})", ps, ret.name())
            }
            TypeExpr::Any(c, args, assoc) => {
                let mut parts: Vec<String> = args.iter().map(|a| a.name()).collect();
                for (n, t, _) in assoc {
                    parts.push(format!("(associated {} {})", n, t.name()));
                }
                if parts.is_empty() {
                    format!("(any {})", c)
                } else {
                    format!("(any {} {})", c, parts.join(" "))
                }
            }
            TypeExpr::Projection(owner, name) => format!("{}::{}", owner, name),
            TypeExpr::Infer => "_".to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct TypeParam {
    pub name: String,
    pub default: Option<TypeExpr>,
}

#[derive(Clone, Debug)]
pub struct FieldDef {
    pub name: String,
    pub ty: TypeExpr,
    pub is_private: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct CaseDef {
    pub name: String,
    pub fields: Vec<FieldDef>,
    pub is_private: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum BlueprintKind {
    Record(Vec<FieldDef>),
    Choice(Vec<CaseDef>),
}

#[derive(Clone, Debug)]
pub struct BlueprintDef {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub kind: BlueprintKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub mode: Mode,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Bound {
    pub contract: String,
    pub args: Vec<TypeExpr>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct CaneDef {
    pub name: String,
    pub type_params: Vec<String>,
    pub params: Vec<Param>,
    pub ret: TypeExpr,
    pub wheres: Vec<Bound>,
    pub body: Vec<Expr>,
    pub is_unsafe: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct AssociatedDecl {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct ContractDef {
    pub name: String,
    pub type_params: Vec<String>,
    pub associated: Vec<AssociatedDecl>,
    pub methods: Vec<CaneDef>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct AssociatedBinding {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct ImplementDef {
    pub contract: String,
    pub contract_args: Vec<TypeExpr>,
    pub ty: TypeExpr,
    pub associated: Vec<AssociatedBinding>,
    pub wheres: Vec<Bound>,
    pub methods: Vec<CaneDef>,
    pub is_unsafe: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct ExternDef {
    pub abi: String,
    pub name: String,
    pub params: Vec<(String, TypeExpr)>,
    pub ret: TypeExpr,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct UseDecl {
    pub set: String,
    pub alias: Option<String>,
    pub items: Option<Vec<String>>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum Item {
    Blueprint(BlueprintDef),
    Cane(CaneDef),
    Contract(ContractDef),
    Implement(ImplementDef),
    Const { name: String, ty: Option<TypeExpr>, value: Expr, span: Span },
    Static { name: String, ty: TypeExpr, value: Expr, span: Span },
    Test { name: String, body: Vec<Expr>, span: Span },
    Extern(ExternDef),
}

#[derive(Clone, Debug)]
pub struct FileAst {
    pub file: String,
    pub set_name: String,
    pub exports: Vec<String>,
    pub uses: Vec<UseDecl>,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Wild(Span),
    Var(String, Span),
    Bool(bool, Span),
    Int(i128, Span),
    Char(char, Span),
    Text(String, Span),
    Ctor(String, Vec<Pattern>, Span),
    Or(Vec<Pattern>, Span),
}

impl Pattern {
    pub fn span(&self) -> Span {
        match self {
            Pattern::Wild(s)
            | Pattern::Var(_, s)
            | Pattern::Bool(_, s)
            | Pattern::Int(_, s)
            | Pattern::Char(_, s)
            | Pattern::Text(_, s)
            | Pattern::Ctor(_, _, s)
            | Pattern::Or(_, s) => *s,
        }
    }
    pub fn bound_names(&self, out: &mut Vec<String>) {
        match self {
            Pattern::Var(n, _) => out.push(n.clone()),
            Pattern::Ctor(_, ps, _) | Pattern::Or(ps, _) => {
                for p in ps {
                    p.bound_names(out);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Vec<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub id: u32,
    pub span: Span,
    pub kind: ExprKind,
}

static NEXT_EXPR_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

#[derive(Clone, Debug)]
pub enum ExprKind {
    Unit,
    Bool(bool),
    Int(i128, Option<String>),
    Float(f64, Option<String>),
    Char(char),
    Text(String),
    Bytes(Vec<u8>),
    Var(String),
    Call(Box<Expr>, Vec<Expr>),
    Let { mutable: bool, name: String, ty: Option<TypeExpr>, value: Box<Expr> },
    Put { object: String, field: Option<String>, value: Box<Expr> },
    Get { object: Box<Expr>, field: String },
    If { cond: Box<Expr>, then_branch: Box<Expr>, else_branch: Box<Expr> },
    Do(Vec<Expr>),
    Match { scrutinee: Box<Expr>, arms: Vec<MatchArm> },
    While { cond: Box<Expr>, body: Vec<Expr> },
    Loop { body: Vec<Expr> },
    For { pattern: Pattern, iter: Box<Expr>, body: Vec<Expr> },
    Break(Option<Box<Expr>>),
    Continue,
    Return(Option<Box<Expr>>),
    Lambda {
        params: Vec<Param>,
        ret: TypeExpr,
        wheres: Vec<Bound>,
        body: Vec<Expr>,
    },
    Try(Box<Expr>),
    Unsafe(Vec<Expr>),
    Spawn(Box<Expr>),
    Await(Box<Expr>),
}

struct Builder {
    next_id: u32,
}

impl Builder {
    fn expr(&mut self, span: Span, kind: ExprKind) -> Expr {
        let id = NEXT_EXPR_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let _ = self.next_id;
        Expr { id, span, kind }
    }
}

fn err<T>(file: &str, span: Span, msg: impl AsRef<str>) -> Result<T, String> {
    Err(format!("{}:{}: {}", file, span, msg.as_ref()))
}

pub fn parse_type(se: &Sexp, file: &str) -> Result<TypeExpr, String> {
    match &se.kind {
        SexpKind::Atom(a) => {
            if a == "_" {
                Ok(TypeExpr::Infer)
            } else if let Some((owner, name)) = a.split_once("::") {
                if owner.is_empty() || name.is_empty() || name.contains("::") {
                    return err(file, se.span, format!("malformed associated type projection '{}'", a));
                }
                Ok(TypeExpr::Projection(owner.to_string(), name.to_string()))
            } else {
                Ok(TypeExpr::Named(a.clone(), vec![]))
            }
        }
        SexpKind::List(items) => {
            if items.is_empty() {
                return Ok(TypeExpr::Named("Unit".to_string(), vec![]));
            }
            let head = items[0].as_atom().unwrap_or("");
            match head {
                "view" => {
                    if items.len() != 2 {
                        return err(file, se.span, "(view T) expects one type");
                    }
                    Ok(TypeExpr::View(Box::new(parse_type(&items[1], file)?)))
                }
                "edit" => {
                    if items.len() != 2 {
                        return err(file, se.span, "(edit T) expects one type");
                    }
                    Ok(TypeExpr::Edit(Box::new(parse_type(&items[1], file)?)))
                }
                "take" => {
                    if items.len() != 2 {
                        return err(file, se.span, "(take T) expects one type");
                    }
                    Ok(TypeExpr::Take(Box::new(parse_type(&items[1], file)?)))
                }
                "any" => {
                    if items.len() < 2 || items[1].as_atom().is_none() {
                        return err(file, se.span, "(any Contract) expects a contract name");
                    }
                    let name = items[1].as_atom().unwrap().to_string();
                    let mut args = Vec::new();
                    let mut assoc = Vec::new();
                    for it in &items[2..] {
                        if it.head_atom() == Some("associated") {
                            let ai = it
                                .items()
                                .ok_or_else(|| format!("{}:{}: associated binding expects a list", file, it.span))?;
                            if ai.len() != 3 {
                                return err(file, it.span, "(associated Name Type) expects two arguments");
                            }
                            let an = ai[1]
                                .as_atom()
                                .ok_or_else(|| format!("{}:{}: associated name must be a symbol", file, ai[1].span))?
                                .to_string();
                            assoc.push((an, parse_type(&ai[2], file)?, it.span));
                        } else {
                            args.push(parse_type(it, file)?);
                        }
                    }
                    Ok(TypeExpr::Any(name, args, assoc))
                }
                h if h.contains("::") => {
                    let (owner, name) = h.split_once("::").unwrap();
                    if owner.is_empty() || name.is_empty() || owner.contains("::") || name.contains("::") {
                        return err(file, se.span, format!("malformed associated type projection '{}'", h));
                    }
                    if items.len() != 1 {
                        return err(file, se.span, "associated type projection takes no type arguments");
                    }
                    Ok(TypeExpr::Projection(owner.to_string(), name.to_string()))
                }
                "cane" | "Cane" => {
                    // (cane (T (edit U)) -> R) possibly with -> omitted
                    if items.len() < 2 {
                        return err(file, se.span, "cane type needs parameters");
                    }
                    let param_items = items[1]
                        .items()
                        .ok_or_else(|| format!("{}:{}: cane type parameters must be a list", file, se.span))?;
                    let mut params = Vec::new();
                    for p in param_items {
                        match &p.kind {
                            SexpKind::List(inner)
                                if inner.len() == 2
                                    && matches!(
                                        inner[0].as_atom(),
                                        Some("edit") | Some("take") | Some("view")
                                    ) =>
                            {
                                let m = match inner[0].as_atom().unwrap() {
                                    "edit" => Mode::Edit,
                                    "take" => Mode::Take,
                                    _ => Mode::View,
                                };
                                params.push((m, parse_type(&inner[1], file)?));
                            }
                            _ => params.push((Mode::View, parse_type(p, file)?)),
                        }
                    }
                    let ret = if items.len() >= 4 && items[2].is_atom("->") {
                        parse_type(&items[3], file)?
                    } else if items.len() == 3 {
                        parse_type(&items[2], file)?
                    } else {
                        return err(file, se.span, "cane type expects -> ReturnType");
                    };
                    Ok(TypeExpr::Cane(params, Box::new(ret)))
                }
                _ => {
                    if head.is_empty() {
                        return err(file, se.span, "type name must be a symbol");
                    }
                    let mut args = Vec::new();
                    for it in &items[1..] {
                        args.push(parse_type(it, file)?);
                    }
                    Ok(TypeExpr::Named(head.to_string(), args))
                }
            }
        }
        _ => err(file, se.span, "expected a type"),
    }
}

fn parse_params(se: &Sexp, file: &str) -> Result<Vec<Param>, String> {
    let items = se
        .items()
        .ok_or_else(|| format!("{}:{}: parameter list must be a list", file, se.span))?;
    let mut params = Vec::new();
    for p in items {
        let pi = match p.items() {
            Some(x) => x,
            None => return err(file, p.span, "parameter must be (name Type)"),
        };
        if pi.len() != 2 {
            return err(file, p.span, "parameter must be (name Type)");
        }
        let name = pi[0]
            .as_atom()
            .ok_or_else(|| format!("{}:{}: parameter name must be a symbol", file, p.span))?
            .to_string();
        let (mode, ty) = match &pi[1].kind {
            SexpKind::List(inner)
                if inner.len() == 2
                    && matches!(inner[0].as_atom(), Some("take") | Some("edit") | Some("view")) =>
            {
                let m = match inner[0].as_atom().unwrap() {
                    "take" => Mode::Take,
                    "edit" => Mode::Edit,
                    _ => Mode::View,
                };
                (m, parse_type(&inner[1], file)?)
            }
            _ => (Mode::View, parse_type(&pi[1], file)?),
        };
        params.push(Param { name, mode, ty, span: p.span });
    }
    Ok(params)
}

fn parse_wheres(se: &Sexp, file: &str) -> Result<Vec<Bound>, String> {
    // (where (Show T) (Eq T))
    let items = se
        .items()
        .ok_or_else(|| format!("{}:{}: where expects a list", file, se.span))?;
    let mut out = Vec::new();
    for b in items.iter().skip(1) {
        let bi = match b.items() {
            Some(x) if !x.is_empty() => x,
            _ => return err(file, b.span, "bound must be (Contract Type...)"),
        };
        let contract = bi[0]
            .as_atom()
            .ok_or_else(|| format!("{}:{}: contract name expected", file, b.span))?
            .to_string();
        let mut args = Vec::new();
        for a in &bi[1..] {
            args.push(parse_type(a, file)?);
        }
        out.push(Bound { contract, args, span: b.span });
    }
    Ok(out)
}

fn parse_type_param_list(se: &Sexp, file: &str) -> Result<(String, Vec<TypeParam>), String> {
    // Either atom name, or list (Name T (U Default))
    match &se.kind {
        SexpKind::Atom(a) => Ok((a.clone(), vec![])),
        SexpKind::List(items) => {
            if items.is_empty() {
                return err(file, se.span, "empty generic header");
            }
            let name = items[0]
                .as_atom()
                .ok_or_else(|| format!("{}:{}: definition name must be a symbol", file, se.span))?
                .to_string();
            let mut tps = Vec::new();
            for it in &items[1..] {
                match &it.kind {
                    SexpKind::Atom(a) => tps.push(TypeParam { name: a.clone(), default: None }),
                    SexpKind::List(pair) if pair.len() == 2 => {
                        let pn = pair[0]
                            .as_atom()
                            .ok_or_else(|| format!("{}:{}: type parameter name expected", file, it.span))?
                            .to_string();
                        let d = parse_type(&pair[1], file)?;
                        tps.push(TypeParam { name: pn, default: Some(d) });
                    }
                    _ => return err(file, it.span, "bad type parameter"),
                }
            }
            Ok((name, tps))
        }
        _ => err(file, se.span, "expected a name or (name TypeParams...)"),
    }
}

fn parse_pattern(se: &Sexp, file: &str) -> Result<Pattern, String> {
    match &se.kind {
        SexpKind::Atom(a) => {
            if a == "_" {
                Ok(Pattern::Wild(se.span))
            } else if a == "true" {
                Ok(Pattern::Bool(true, se.span))
            } else if a == "false" {
                Ok(Pattern::Bool(false, se.span))
            } else if let Some((v, _)) = parse_int_atom(a) {
                Ok(Pattern::Int(v as i128, se.span))
            } else if a == "()" {
                Ok(Pattern::Ctor("()".into(), vec![], se.span))
            } else {
                Ok(Pattern::Var(a.clone(), se.span))
            }
        }
        SexpKind::Text(s) => Ok(Pattern::Text(s.clone(), se.span)),
        SexpKind::Char(c) => Ok(Pattern::Char(*c, se.span)),
        SexpKind::Bytes(_) => err(file, se.span, "byte patterns are not supported"),
        SexpKind::List(items) => {
            if items.is_empty() {
                return Ok(Pattern::Ctor("()".into(), vec![], se.span));
            }
            let head = items[0]
                .as_atom()
                .ok_or_else(|| format!("{}:{}: pattern constructor must be a symbol", file, se.span))?;
            if head == "or" {
                let mut ps = Vec::new();
                for it in &items[1..] {
                    ps.push(parse_pattern(it, file)?);
                }
                if ps.is_empty() {
                    return err(file, se.span, "(or) needs at least one pattern");
                }
                return Ok(Pattern::Or(ps, se.span));
            }
            let mut ps = Vec::new();
            for it in &items[1..] {
                ps.push(parse_pattern(it, file)?);
            }
            Ok(Pattern::Ctor(head.to_string(), ps, se.span))
        }
    }
}

fn parse_arm(se: &Sexp, file: &str, b: &mut Builder) -> Result<MatchArm, String> {
    let items = se
        .items()
        .ok_or_else(|| format!("{}:{}: match arm must be a list", file, se.span))?;
    if items.len() < 2 {
        return err(file, se.span, "match arm needs a pattern and a body");
    }
    let pat = parse_pattern(&items[0], file)?;
    let mut idx = 1;
    let mut guard = None;
    if let Some(gi) = items[1].items() {
        if gi.len() == 2 && gi[0].is_atom("when") {
            guard = Some(parse_expr(&gi[1], file, b)?);
            idx = 2;
        }
    }
    if idx >= items.len() {
        return err(file, se.span, "match arm is missing a body");
    }
    let mut body = Vec::new();
    for it in &items[idx..] {
        body.push(parse_expr(it, file, b)?);
    }
    Ok(MatchArm { pattern: pat, guard, body, span: se.span })
}

pub fn parse_int_atom(a: &str) -> Option<(i128, Option<String>)> {
    let (digits, suffix) = split_suffix(a);
    let (neg, rest) = if let Some(r) = digits.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = digits.strip_prefix('+') {
        (false, r)
    } else {
        (false, digits)
    };
    let cleaned: String = rest.chars().filter(|c| *c != '_').collect();
    if cleaned.is_empty() {
        return None;
    }
    let val = if let Some(h) = cleaned.strip_prefix("0x").or_else(|| cleaned.strip_prefix("0X")) {
        i128::from_str_radix(h, 16).ok()?
    } else if let Some(bn) = cleaned.strip_prefix("0b").or_else(|| cleaned.strip_prefix("0B")) {
        i128::from_str_radix(bn, 2).ok()?
    } else if let Some(on) = cleaned.strip_prefix("0o").or_else(|| cleaned.strip_prefix("0O")) {
        i128::from_str_radix(on, 8).ok()?
    } else {
        if !cleaned.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        cleaned.parse::<i128>().ok()?
    };
    Some((if neg { -val } else { val }, suffix.map(|s| s.to_string())))
}

fn split_suffix(a: &str) -> (&str, Option<&str>) {
    const SUFFIXES: &[&str] = &[
        "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "isize", "usize", "f32", "f64",
    ];
    for s in SUFFIXES {
        if let Some(rest) = a.strip_suffix(s) {
            if !rest.is_empty() && !rest.ends_with(|c: char| c.is_ascii_alphabetic()) {
                return (rest, Some(s));
            }
        }
    }
    (a, None)
}

fn parse_float_atom(a: &str) -> Option<(f64, Option<String>)> {
    let (digits, suffix) = split_suffix(a);
    if !(digits.contains('.') || digits.contains('e') || digits.contains('E')) {
        return None;
    }
    let cleaned: String = digits.chars().filter(|c| *c != '_').collect();
    cleaned.parse::<f64>().ok().map(|v| (v, suffix.map(|s| s.to_string())))
}

fn parse_expr(se: &Sexp, file: &str, b: &mut Builder) -> Result<Expr, String> {
    match &se.kind {
        SexpKind::Text(s) => Ok(b.expr(se.span, ExprKind::Text(s.clone()))),
        SexpKind::Char(c) => Ok(b.expr(se.span, ExprKind::Char(*c))),
        SexpKind::Bytes(v) => Ok(b.expr(se.span, ExprKind::Bytes(v.clone()))),
        SexpKind::Atom(a) => {
            if a == "true" {
                return Ok(b.expr(se.span, ExprKind::Bool(true)));
            }
            if a == "false" {
                return Ok(b.expr(se.span, ExprKind::Bool(false)));
            }
            if a == "()" || a == "unit" {
                return Ok(b.expr(se.span, ExprKind::Unit));
            }
            if let Some((v, suffix)) = parse_int_atom(a) {
                return Ok(b.expr(se.span, ExprKind::Int(v, suffix)));
            }
            if let Some((v, suffix)) = parse_float_atom(a) {
                return Ok(b.expr(se.span, ExprKind::Float(v, suffix)));
            }
            Ok(b.expr(se.span, ExprKind::Var(a.clone())))
        }
        SexpKind::List(items) => {
            if items.is_empty() {
                return Ok(b.expr(se.span, ExprKind::Unit));
            }
            let head = items[0].as_atom();
            match head {
                Some("do") => {
                    let mut body = Vec::new();
                    for it in &items[1..] {
                        body.push(parse_expr(it, file, b)?);
                    }
                    Ok(b.expr(se.span, ExprKind::Do(body)))
                }
                Some("let") | Some("var") => {
                    let mutable = head == Some("var");
                    if items.len() != 3 && items.len() != 4 {
                        return err(file, se.span, "let/var expect (let name [Type] value)");
                    }
                    let name = items[1]
                        .as_atom()
                        .ok_or_else(|| format!("{}:{}: binding name must be a symbol", file, se.span))?
                        .to_string();
                    let (ty, value_item) = if items.len() == 4 {
                        (Some(parse_type(&items[2], file)?), &items[3])
                    } else {
                        (None, &items[2])
                    };
                    let value = parse_expr(value_item, file, b)?;
                    Ok(b.expr(se.span, ExprKind::Let { mutable, name, ty, value: Box::new(value) }))
                }
                Some("put!") => {
                    if items.len() != 3 && items.len() != 4 {
                        return err(file, se.span, "put! expects (put! target value) or (put! object field value)");
                    }
                    let object = items[1]
                        .as_atom()
                        .ok_or_else(|| format!("{}:{}: put! target must be a binding name", file, se.span))?
                        .to_string();
                    let (field, value) = if items.len() == 3 {
                        (None, &items[2])
                    } else {
                        let f = items[2]
                            .as_atom()
                            .ok_or_else(|| format!("{}:{}: put! field must be a symbol", file, se.span))?
                            .to_string();
                        (Some(f), &items[3])
                    };
                    let value = parse_expr(value, file, b)?;
                    Ok(b.expr(se.span, ExprKind::Put { object, field, value: Box::new(value) }))
                }
                Some("get") => {
                    if items.len() != 3 {
                        return err(file, se.span, "get expects (get object field)");
                    }
                    let field = items[2]
                        .as_atom()
                        .ok_or_else(|| format!("{}:{}: field name must be a symbol", file, se.span))?
                        .to_string();
                    let object = parse_expr(&items[1], file, b)?;
                    Ok(b.expr(se.span, ExprKind::Get { object: Box::new(object), field }))
                }
                Some("if") => {
                    if items.len() != 4 {
                        return err(file, se.span, "if expects (if cond then else)");
                    }
                    let cond = parse_expr(&items[1], file, b)?;
                    let then_branch = parse_expr(&items[2], file, b)?;
                    let else_branch = parse_expr(&items[3], file, b)?;
                    Ok(b.expr(
                        se.span,
                        ExprKind::If {
                            cond: Box::new(cond),
                            then_branch: Box::new(then_branch),
                            else_branch: Box::new(else_branch),
                        },
                    ))
                }
                Some("match") => {
                    if items.len() < 2 {
                        return err(file, se.span, "match expects a scrutinee");
                    }
                    let scrutinee = parse_expr(&items[1], file, b)?;
                    let mut arms = Vec::new();
                    for it in &items[2..] {
                        arms.push(parse_arm(it, file, b)?);
                    }
                    Ok(b.expr(se.span, ExprKind::Match { scrutinee: Box::new(scrutinee), arms }))
                }
                Some("while") => {
                    if items.len() < 3 {
                        return err(file, se.span, "while expects (while cond body...)");
                    }
                    let cond = parse_expr(&items[1], file, b)?;
                    let mut body = Vec::new();
                    for it in &items[2..] {
                        body.push(parse_expr(it, file, b)?);
                    }
                    Ok(b.expr(se.span, ExprKind::While { cond: Box::new(cond), body }))
                }
                Some("loop") => {
                    let mut body = Vec::new();
                    for it in &items[1..] {
                        body.push(parse_expr(it, file, b)?);
                    }
                    Ok(b.expr(se.span, ExprKind::Loop { body }))
                }
                Some("for") => {
                    if items.len() < 3 {
                        return err(file, se.span, "for expects (for pattern iterable body...)");
                    }
                    let pattern = parse_pattern(&items[1], file)?;
                    let iter = parse_expr(&items[2], file, b)?;
                    let mut body = Vec::new();
                    for it in &items[3..] {
                        body.push(parse_expr(it, file, b)?);
                    }
                    Ok(b.expr(se.span, ExprKind::For { pattern, iter: Box::new(iter), body }))
                }
                Some("break") => {
                    if items.len() > 2 {
                        return err(file, se.span, "break expects zero or one value");
                    }
                    let v = if items.len() == 2 {
                        Some(Box::new(parse_expr(&items[1], file, b)?))
                    } else {
                        None
                    };
                    Ok(b.expr(se.span, ExprKind::Break(v)))
                }
                Some("continue") => Ok(b.expr(se.span, ExprKind::Continue)),
                Some("return") => {
                    if items.len() > 2 {
                        return err(file, se.span, "return expects zero or one value");
                    }
                    let v = if items.len() == 2 {
                        Some(Box::new(parse_expr(&items[1], file, b)?))
                    } else {
                        None
                    };
                    Ok(b.expr(se.span, ExprKind::Return(v)))
                }
                Some("?") => {
                    if items.len() != 2 {
                        return err(file, se.span, "? expects (? expr)");
                    }
                    let e = parse_expr(&items[1], file, b)?;
                    Ok(b.expr(se.span, ExprKind::Try(Box::new(e))))
                }
                Some("unsafe") => {
                    let mut body = Vec::new();
                    for it in &items[1..] {
                        body.push(parse_expr(it, file, b)?);
                    }
                    Ok(b.expr(se.span, ExprKind::Unsafe(body)))
                }
                Some("spawn") => {
                    if items.len() != 2 {
                        return err(file, se.span, "spawn expects (spawn expr)");
                    }
                    let inner = parse_expr(&items[1], file, b)?;
                    Ok(b.expr(se.span, ExprKind::Spawn(Box::new(inner))))
                }
                Some("await") => {
                    if items.len() != 2 {
                        return err(file, se.span, "await expects (await expr)");
                    }
                    let inner = parse_expr(&items[1], file, b)?;
                    Ok(b.expr(se.span, ExprKind::Await(Box::new(inner))))
                }
                Some("cane") => {
                    // anonymous cane: (cane ((x T) ...) -> R body...)
                    if items.len() < 2 {
                        return err(file, se.span, "cane expects parameters");
                    }
                    let params = parse_params(&items[1], file)?;
                    let mut idx = 2;
                    if idx >= items.len() || !items[idx].is_atom("->") {
                        return err(file, se.span, "anonymous cane expects -> ReturnType");
                    }
                    idx += 1;
                    if idx >= items.len() {
                        return err(file, se.span, "missing return type");
                    }
                    let ret = parse_type(&items[idx], file)?;
                    idx += 1;
                    let mut wheres = Vec::new();
                    if idx < items.len() && items[idx].head_atom() == Some("where") {
                        wheres = parse_wheres(&items[idx], file)?;
                        idx += 1;
                    }
                    let mut body = Vec::new();
                    for it in &items[idx..] {
                        body.push(parse_expr(it, file, b)?);
                    }
                    Ok(b.expr(se.span, ExprKind::Lambda { params, ret, wheres, body }))
                }
                _ => {
                    // function call: head may be a symbol or an expression list.
                    let callee = if items[0].as_atom().is_some() {
                        parse_expr(&items[0], file, b)?
                    } else {
                        parse_expr(&items[0], file, b)?
                    };
                    let mut args = Vec::new();
                    for it in &items[1..] {
                        args.push(parse_expr(it, file, b)?);
                    }
                    Ok(b.expr(se.span, ExprKind::Call(Box::new(callee), args)))
                }
            }
        }
    }
}

fn clone_expr_fresh(e: &Expr) -> Expr {
    let id = NEXT_EXPR_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let kind = match &e.kind {
        ExprKind::Unit => ExprKind::Unit,
        ExprKind::Bool(b) => ExprKind::Bool(*b),
        ExprKind::Int(v, s) => ExprKind::Int(*v, s.clone()),
        ExprKind::Float(v, s) => ExprKind::Float(*v, s.clone()),
        ExprKind::Char(c) => ExprKind::Char(*c),
        ExprKind::Text(s) => ExprKind::Text(s.clone()),
        ExprKind::Bytes(b) => ExprKind::Bytes(b.clone()),
        ExprKind::Var(n) => ExprKind::Var(n.clone()),
        ExprKind::Call(c, args) => ExprKind::Call(
            Box::new(clone_expr_fresh(c)),
            args.iter().map(clone_expr_fresh).collect(),
        ),
        ExprKind::Let { mutable, name, ty, value } => ExprKind::Let {
            mutable: *mutable,
            name: name.clone(),
            ty: ty.clone(),
            value: Box::new(clone_expr_fresh(value)),
        },
        ExprKind::Put { object, field, value } => ExprKind::Put {
            object: object.clone(),
            field: field.clone(),
            value: Box::new(clone_expr_fresh(value)),
        },
        ExprKind::Get { object, field } => ExprKind::Get {
            object: Box::new(clone_expr_fresh(object)),
            field: field.clone(),
        },
        ExprKind::If { cond, then_branch, else_branch } => ExprKind::If {
            cond: Box::new(clone_expr_fresh(cond)),
            then_branch: Box::new(clone_expr_fresh(then_branch)),
            else_branch: Box::new(clone_expr_fresh(else_branch)),
        },
        ExprKind::Do(body) => ExprKind::Do(body.iter().map(clone_expr_fresh).collect()),
        ExprKind::Match { scrutinee, arms } => ExprKind::Match {
            scrutinee: Box::new(clone_expr_fresh(scrutinee)),
            arms: arms
                .iter()
                .map(|a| MatchArm {
                    pattern: a.pattern.clone(),
                    guard: a.guard.as_ref().map(clone_expr_fresh),
                    body: a.body.iter().map(clone_expr_fresh).collect(),
                    span: a.span,
                })
                .collect(),
        },
        ExprKind::While { cond, body } => ExprKind::While {
            cond: Box::new(clone_expr_fresh(cond)),
            body: body.iter().map(clone_expr_fresh).collect(),
        },
        ExprKind::Loop { body } => ExprKind::Loop { body: body.iter().map(clone_expr_fresh).collect() },
        ExprKind::For { pattern, iter, body } => ExprKind::For {
            pattern: pattern.clone(),
            iter: Box::new(clone_expr_fresh(iter)),
            body: body.iter().map(clone_expr_fresh).collect(),
        },
        ExprKind::Break(v) => ExprKind::Break(v.as_ref().map(|x| Box::new(clone_expr_fresh(x)))),
        ExprKind::Continue => ExprKind::Continue,
        ExprKind::Return(v) => ExprKind::Return(v.as_ref().map(|x| Box::new(clone_expr_fresh(x)))),
        ExprKind::Lambda { params, ret, wheres, body } => ExprKind::Lambda {
            params: params.clone(),
            ret: ret.clone(),
            wheres: wheres.clone(),
            body: body.iter().map(clone_expr_fresh).collect(),
        },
        ExprKind::Try(v) => ExprKind::Try(Box::new(clone_expr_fresh(v))),
        ExprKind::Unsafe(body) => ExprKind::Unsafe(body.iter().map(clone_expr_fresh).collect()),
        ExprKind::Spawn(v) => ExprKind::Spawn(Box::new(clone_expr_fresh(v))),
        ExprKind::Await(v) => ExprKind::Await(Box::new(clone_expr_fresh(v))),
    };
    Expr { id, span: e.span, kind }
}

pub fn clone_body_fresh(body: &[Expr]) -> Vec<Expr> {
    body.iter().map(clone_expr_fresh).collect()
}

fn parse_cane(se: &Sexp, items: &[Sexp], file: &str, b: &mut Builder, allow_body: bool) -> Result<CaneDef, String> {
    // items: ["cane", name-or-(name T...), params, "->", ret, [top-level where...], body...]
    // Contract methods may omit the body.
    if items.len() < 4 {
        return err(file, se.span, "cane expects name, parameters and -> ReturnType");
    }
    let (name, type_params) = parse_type_param_list(&items[1], file)?;
    let type_params: Vec<String> = type_params.into_iter().map(|t| t.name).collect();
    let params = parse_params(&items[2], file)?;
    if !items[3].is_atom("->") {
        return err(file, items[3].span, "expected -> after cane parameters");
    }
    if items.len() < 5 {
        return err(file, se.span, "missing cane return type");
    }
    let ret = parse_type(&items[4], file)?;
    let mut idx = 5;
    let mut wheres = Vec::new();
    if idx < items.len() && items[idx].head_atom() == Some("where") {
        wheres = parse_wheres(&items[idx], file)?;
        idx += 1;
    }
    let mut body = Vec::new();
    for it in &items[idx..] {
        body.push(parse_expr(it, file, b)?);
    }
    if !allow_body && !body.is_empty() {
        // handled by caller context
    }
    Ok(CaneDef { name, type_params, params, ret, wheres, body, is_unsafe: false, span: se.span })
}

fn is_case_clause(c: &Sexp) -> bool {
    if c.head_atom() == Some("case") {
        return true;
    }
    if let Some(items) = c.items() {
        if items.len() >= 2 && items[0].is_atom("private") && items[1].is_atom("case") {
            return true;
        }
    }
    false
}

fn parse_blueprint(se: &Sexp, items: &[Sexp], file: &str) -> Result<BlueprintDef, String> {
    if items.len() < 2 {
        return err(file, se.span, "blueprint expects a name");
    }
    let (name, type_params) = parse_type_param_list(&items[1], file)?;
    let clauses = &items[2..];
    let is_choice = clauses.first().map(is_case_clause).unwrap_or(false);
    if is_choice {
        let mut cases = Vec::new();
        for c in clauses {
            let ci = match c.items() {
                Some(x) => x,
                None => return err(file, c.span, "blueprint clauses must be lists"),
            };
            let (case_private, start) = if ci.first().and_then(|x| x.as_atom()) == Some("case") {
                (false, 1usize)
            } else if ci.len() >= 2
                && ci[0].is_atom("private")
                && ci[1].is_atom("case")
            {
                (true, 2usize)
            } else {
                return err(file, c.span, "choices cannot mix fields and cases");
            };
            if ci.len() < start + 1 {
                return err(file, c.span, "case expects a name");
            }
            let cname = ci[start]
                .as_atom()
                .ok_or_else(|| format!("{}:{}: case name must be a symbol", file, c.span))?
                .to_string();
            let mut fields = Vec::new();
            for f in &ci[start + 1..] {
                let fd = parse_field(f, file)?;
                if fd.is_private {
                    return err(file, f.span, "per-field visibility inside a choice case is not supported");
                }
                fields.push(fd);
            }
            cases.push(CaseDef { name: cname, fields, is_private: case_private, span: c.span });
        }
        Ok(BlueprintDef { name, type_params, kind: BlueprintKind::Choice(cases), span: se.span })
    } else {
        let mut fields = Vec::new();
        for f in clauses {
            if is_case_clause(f) {
                return err(file, f.span, "records cannot mix fields and cases");
            }
            fields.push(parse_field(f, file)?);
        }
        Ok(BlueprintDef { name, type_params, kind: BlueprintKind::Record(fields), span: se.span })
    }
}

fn parse_field(f: &Sexp, file: &str) -> Result<FieldDef, String> {
    let fi = match f.items() {
        Some(x) if x.len() == 2 => (x, false),
        Some(x) if x.len() == 3 && x[0].is_atom("private") => (&x[1..], true),
        _ => return err(file, f.span, "field must be (name Type) or (private name Type)"),
    };
    let (x, is_private) = fi;
    let name = x[0]
        .as_atom()
        .ok_or_else(|| format!("{}:{}: field name must be a symbol", file, f.span))?
        .to_string();
    let ty = parse_type(&x[1], file)?;
    Ok(FieldDef { name, ty, is_private, span: f.span })
}

fn parse_contract_method(se: &Sexp, file: &str, b: &mut Builder) -> Result<CaneDef, String> {
    let items = se
        .items()
        .ok_or_else(|| format!("{}:{}: contract methods must be lists", file, se.span))?;
    if items.first().and_then(|x| x.as_atom()) != Some("cane") {
        return err(file, se.span, "contract members must be cane declarations");
    }
    parse_cane(se, items, file, b, true)
}

fn parse_implement(se: &Sexp, items: &[Sexp], file: &str, b: &mut Builder, is_unsafe: bool) -> Result<ImplementDef, String> {
    if items.len() < 3 {
        return err(file, se.span, "implement expects (implement Contract Type ...)");
    }
    let (contract, contract_args) = match &items[1].kind {
        SexpKind::Atom(a) => (a.clone(), Vec::new()),
        SexpKind::List(inner) if !inner.is_empty() => {
            let cname = inner[0]
                .as_atom()
                .ok_or_else(|| format!("{}:{}: contract name expected", file, items[1].span))?
                .to_string();
            let mut cargs = Vec::new();
            for a in &inner[1..] {
                cargs.push(parse_type(a, file)?);
            }
            (cname, cargs)
        }
        _ => return err(file, items[1].span, "contract name expected"),
    };
    let ty = parse_type(&items[2], file)?;
    let mut idx = 3;
    let mut wheres = Vec::new();
    let mut associated = Vec::new();
    while idx < items.len() {
        match items[idx].head_atom() {
            Some("associated") => {
                let bi = items[idx].items().unwrap();
                if bi.len() != 3 {
                    return err(file, items[idx].span, "associated binding expects (associated Name Type)");
                }
                let name = bi[1]
                    .as_atom()
                    .ok_or_else(|| format!("{}:{}: associated name must be a symbol", file, bi[1].span))?
                    .to_string();
                let bty = parse_type(&bi[2], file)?;
                associated.push(AssociatedBinding { name, ty: bty, span: items[idx].span });
                idx += 1;
            }
            Some("where") => {
                wheres = parse_wheres(&items[idx], file)?;
                idx += 1;
            }
            _ => break,
        }
    }
    let mut methods = Vec::new();
    for it in &items[idx..] {
        let mi = match it.items() {
            Some(x) => x,
            None => return err(file, it.span, "implement members must be canes"),
        };
        if mi.first().and_then(|x| x.as_atom()) != Some("cane") {
            return err(file, it.span, "implement members must be canes");
        }
        let mut c = parse_cane(it, mi, file, b, true)?;
        if c.body.is_empty() {
            return err(file, it.span, "implemented cane needs a body");
        }
        // contract methods are not prefixed with unsafe here
        c.is_unsafe = false;
        methods.push(c);
    }
    Ok(ImplementDef { contract, contract_args, ty, associated, wheres, methods, is_unsafe, span: se.span })
}

fn parse_use(se: &Sexp, items: &[Sexp], file: &str) -> Result<UseDecl, String> {
    if items.len() < 2 {
        return err(file, se.span, "use expects a set name");
    }
    let set = items[1]
        .as_atom()
        .ok_or_else(|| format!("{}:{}: set name must be a symbol", file, se.span))?
        .to_string();
    let mut alias = None;
    let mut names = None;
    let mut i = 2;
    while i < items.len() {
        if items[i].is_atom("as") {
            if i + 1 >= items.len() {
                return err(file, se.span, "use as expects an alias");
            }
            alias = Some(
                items[i + 1]
                    .as_atom()
                    .ok_or_else(|| format!("{}:{}: alias must be a symbol", file, se.span))?
                    .to_string(),
            );
            i += 2;
        } else if let Some(inner) = items[i].items() {
            let mut ns = Vec::new();
            for n in inner {
                ns.push(
                    n.as_atom()
                        .ok_or_else(|| format!("{}:{}: import name must be a symbol", file, n.span))?
                        .to_string(),
                );
            }
            names = Some(ns);
            i += 1;
        } else {
            return err(file, items[i].span, "bad use clause");
        }
    }
    Ok(UseDecl { set, alias, items: names, span: se.span })
}

fn parse_decl(se: &Sexp, file: &str, b: &mut Builder) -> Result<Option<Item>, String> {
    let items = match se.items() {
        Some(x) if !x.is_empty() => x,
        _ => return err(file, se.span, "top-level form must be a list"),
    };
    let head = items[0]
        .as_atom()
        .ok_or_else(|| format!("{}:{}: top-level form must start with a keyword", file, se.span))?;
    match head {
        "blueprint" => Ok(Some(Item::Blueprint(parse_blueprint(se, items, file)?))),
        "cane" => {
            let c = parse_cane(se, items, file, b, true)?;
            if c.body.is_empty() {
                return err(file, se.span, "cane definition needs a body");
            }
            Ok(Some(Item::Cane(c)))
        }
        "unsafe-cane" => {
            let mut items2 = items.to_vec();
            items2[0] = Sexp::atom("cane", items[0].span);
            let mut c = parse_cane(se, &items2, file, b, true)?;
            c.is_unsafe = true;
            if c.body.is_empty() {
                return err(file, se.span, "unsafe cane needs a body");
            }
            Ok(Some(Item::Cane(c)))
        }
        "contract" => {
            if items.len() < 2 {
                return err(file, se.span, "contract expects a name");
            }
            let (name, tps) = parse_type_param_list(&items[1], file)?;
            let mut methods = Vec::new();
            let mut associated = Vec::new();
            for m in &items[2..] {
                if m.head_atom() == Some("associated") {
                    let ai = m
                        .items()
                        .ok_or_else(|| format!("{}:{}: considered associated declaration malformed", file, m.span))?;
                    if ai.len() != 2 {
                        return err(file, m.span, "associated declaration expects (associated Name)");
                    }
                    let aname = ai[1]
                        .as_atom()
                        .ok_or_else(|| format!("{}:{}: associated name must be a symbol", file, ai[1].span))?
                        .to_string();
                    associated.push(AssociatedDecl { name: aname, span: m.span });
                } else {
                    methods.push(parse_contract_method(m, file, b)?);
                }
            }
            Ok(Some(Item::Contract(ContractDef {
                name,
                type_params: tps.into_iter().map(|t| t.name).collect(),
                associated,
                methods,
                span: se.span,
            })))
        }
        "implement" => Ok(Some(Item::Implement(parse_implement(se, items, file, b, false)?))),
        "unsafe-implement" => Ok(Some(Item::Implement(parse_implement(se, items, file, b, true)?))),
        "const" | "static" => {
            if head == "const" {
                if items.len() != 3 && items.len() != 4 {
                    return err(file, se.span, "const expects (const Name [Type] value)");
                }
                let name = items[1]
                    .as_atom()
                    .ok_or_else(|| format!("{}:{}: const name must be a symbol", file, se.span))?
                    .to_string();
                let (ty, v) = if items.len() == 3 {
                    (None, &items[2])
                } else {
                    (Some(parse_type(&items[2], file)?), &items[3])
                };
                let value = parse_expr(v, file, b)?;
                Ok(Some(Item::Const { name, ty, value, span: se.span }))
            } else {
                if items.len() != 4 {
                    return err(file, se.span, "static expects (static Name Type value)");
                }
                let name = items[1]
                    .as_atom()
                    .ok_or_else(|| format!("{}:{}: static name must be a symbol", file, se.span))?
                    .to_string();
                let ty = parse_type(&items[2], file)?;
                let value = parse_expr(&items[3], file, b)?;
                Ok(Some(Item::Static { name, ty, value, span: se.span }))
            }
        }
        "test" => {
            if items.len() < 2 {
                return err(file, se.span, "test expects a name string");
            }
            let name = match &items[1].kind {
                SexpKind::Text(s) => s.clone(),
                _ => return err(file, items[1].span, "test name must be a text literal"),
            };
            let mut body = Vec::new();
            for it in &items[2..] {
                body.push(parse_expr(it, file, b)?);
            }
            Ok(Some(Item::Test { name, body, span: se.span }))
        }
        "extern" => {
            // (extern [abi] name ((p T) ...) -> R)
            let mut idx = 1;
            let mut abi = "c".to_string();
            if let SexpKind::Text(s) = items.get(idx).map(|x| &x.kind).unwrap_or(&SexpKind::Atom(String::new())) {
                abi = s.clone();
                idx += 1;
            }
            if items.len() < idx + 3 {
                return err(file, se.span, "extern expects name, parameters and -> ReturnType");
            }
            let name = items[idx]
                .as_atom()
                .ok_or_else(|| format!("{}:{}: extern name must be a symbol", file, se.span))?
                .to_string();
            let param_items = items[idx + 1]
                .items()
                .ok_or_else(|| format!("{}:{}: extern parameters must be a list", file, se.span))?;
            let mut params = Vec::new();
            for p in param_items {
                let pi = p
                    .items()
                    .ok_or_else(|| format!("{}:{}: extern parameter must be (name Type)", file, p.span))?;
                if pi.len() != 2 {
                    return err(file, p.span, "extern parameter must be (name Type)");
                }
                let pn = pi[0]
                    .as_atom()
                    .ok_or_else(|| format!("{}:{}: extern parameter name must be a symbol", file, p.span))?
                    .to_string();
                params.push((pn, parse_type(&pi[1], file)?));
            }
            if !items[idx + 2].is_atom("->") || items.len() < idx + 4 {
                return err(file, se.span, "extern expects -> ReturnType");
            }
            let ret = parse_type(&items[idx + 3], file)?;
            Ok(Some(Item::Extern(ExternDef { abi, name, params, ret, span: se.span })))
        }
        _ => err(file, se.span, format!("unknown top-level declaration '{}'", head)),
    }
}

pub fn parse_set_from_sexps(file: &str, forms: Vec<Sexp>) -> Result<FileAst, String> {
    let mut b = Builder { next_id: 1 };
    if forms.len() == 1 && forms[0].head_atom() == Some("set") {
        let se = &forms[0];
        let items = se.items().unwrap();
        if items.len() < 2 {
            return err(file, se.span, "set expects a name");
        }
        let set_name = items[1]
            .as_atom()
            .ok_or_else(|| format!("{}:{}: set name must be a symbol", file, se.span))?
            .to_string();
        let mut exports = Vec::new();
        let mut uses = Vec::new();
        let mut out_items = Vec::new();
        for it in &items[2..] {
            match it.head_atom() {
                Some("export") => {
                    let ei = it.items().unwrap();
                    for e in &ei[1..] {
                        exports.push(
                            e.as_atom()
                                .ok_or_else(|| format!("{}:{}: export name must be a symbol", file, e.span))?
                                .to_string(),
                        );
                    }
                }
                Some("use") => {
                    let ui = it.items().unwrap();
                    uses.push(parse_use(it, ui, file)?);
                }
                _ => {
                    if let Some(item) = parse_decl(it, file, &mut b)? {
                        out_items.push(item);
                    }
                }
            }
        }
        Ok(FileAst { file: file.to_string(), set_name, exports, uses, items: out_items })
    } else {
        // bare top-level declarations: implicit Main set, everything exported
        let mut uses = Vec::new();
        let mut items = Vec::new();
        let mut exports = Vec::new();
        for it in &forms {
            if it.head_atom() == Some("use") {
                uses.push(parse_use(it, it.items().unwrap(), file)?);
                continue;
            }
            if let Some(item) = parse_decl(it, file, &mut b)? {
                match &item {
                    Item::Blueprint(x) => exports.push(x.name.clone()),
                    Item::Cane(x) => exports.push(x.name.clone()),
                    Item::Contract(x) => exports.push(x.name.clone()),
                    Item::Const { name, .. } | Item::Static { name, .. } => exports.push(name.clone()),
                    _ => {}
                }
                items.push(item);
            }
        }
        Ok(FileAst { file: file.to_string(), set_name: "Main".into(), exports, uses, items })
    }
}

pub fn parse_source(file: &str, src: &str) -> Result<Vec<Sexp>, String> {
    read_all(src, file)
}
