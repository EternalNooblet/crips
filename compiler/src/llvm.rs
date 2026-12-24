//! Direct textual LLVM IR lowering for the scalar/Text core subset.
//!
//! The default native backend still lowers the full language to C11 and lets
//! clang/LLVM optimize it.  This module is the first direct LLVM IR backend:
//! it emits LLVM IR itself (without a C intermediate) for non-generic canes
//! over Unit/Bool/Int/Text, checked arithmetic, control flow, recursion and
//! Text printing/conversion.  Unsupported constructs produce explicit errors.

use crate::ast::*;
use crate::check::*;
use crate::ty::*;
use std::collections::{HashMap, HashSet, VecDeque};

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

fn escape_llvm_bytes(bytes: &[u8]) -> String {
    let mut out = String::new();
    for b in bytes {
        out.push_str(&format!("\\{:02X}", b));
    }
    out
}

fn cstr_global(name: &str, bytes: &[u8]) -> String {
    let escaped = escape_llvm_bytes(bytes);
    format!(
        "@{} = private unnamed_addr constant [{} x i8] c\"{}\\00\"",
        name,
        bytes.len() + 1,
        escaped
    )
}

struct Strings {
    globals: Vec<String>,
    next: u32,
}

impl Strings {
    fn new() -> Self {
        Strings {
            globals: Vec::new(),
            next: 0,
        }
    }

    fn intern_text(&mut self, s: &str) -> String {
        let id = self.next;
        self.next += 1;
        let lit = format!("crips_lit_{}", id);
        let cstr = format!("crips_str_{}", id);
        let escaped = escape_llvm_bytes(s.as_bytes());
        self.globals.push(format!(
            "@{} = private unnamed_addr constant [{} x i8] c\"{}\\00\"",
            lit,
            s.len() + 1,
            escaped
        ));
        self.globals.push(format!(
            "@{} = private unnamed_addr constant %crips_str {{ ptr @{}, i64 {} }}",
            cstr,
            lit,
            s.len()
        ));
        cstr
    }

    fn global_name(&mut self, bytes: &[u8]) -> String {
        let id = self.next;
        self.next += 1;
        let name = format!("crips_g_{}", id);
        self.globals.push(cstr_global(&name, bytes));
        name
    }
}

#[derive(Clone)]
struct Val {
    repr: String,
    ty: Ty,
}

#[derive(Clone)]
struct Slot {
    ptr: String,
    ty: Ty,
    mutable: bool,
}

#[derive(Clone)]
struct LoopCtx {
    break_label: String,
    continue_label: String,
    result_alloca: Option<String>,
    result_ty: Ty,
}

fn llvm_int_ty(w: IntWidth) -> &'static str {
    match w.bits() {
        8 => "i8",
        16 => "i16",
        32 => "i32",
        _ => "i64",
    }
}

fn llvm_float_ty(w: FloatWidth) -> &'static str {
    match w {
        FloatWidth::F64 => "double",
        FloatWidth::F32 => "float",
    }
}

fn int_lit_repr(v: i128, w: IntWidth) -> String {
    if w.signed() {
        format!("{}", v)
    } else {
        format!("{}", (v as u128) & int_mask(w))
    }
}

fn float_lit_repr(v: f64, w: FloatWidth) -> Result<String, String> {
    match w {
        FloatWidth::F64 => {
            if !v.is_finite() {
                return Err("non-finite float literal is not supported".into());
            }
            Ok(format!("{:.17e}", v))
        }
        FloatWidth::F32 => {
            let f = v as f32;
            if !f.is_finite() {
                return Err("non-finite f32 literal is not supported".into());
            }
            Ok(format!("{:.9e}", f))
        }
    }
}

fn inner_ty(ty: &Ty) -> Ty {
    match ty {
        Ty::View(t) | Ty::Edit(t) => inner_ty(t),
        _ => ty.clone(),
    }
}

struct Types {
    defs: Vec<String>,
    helpers: Vec<String>,
    extra_fns: Vec<String>,
    names: HashMap<String, String>,
    in_progress: HashSet<String>,
    cane_thunks: HashSet<String>,
    next_id: u32,
}

impl Types {
    fn new() -> Self {
        Types {
            defs: Vec::new(),
            helpers: Vec::new(),
            extra_fns: Vec::new(),
            names: HashMap::new(),
            in_progress: HashSet::new(),
            cane_thunks: HashSet::new(),
            next_id: 0,
        }
    }

    fn fresh_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    fn render(&self) -> String {
        let mut out = String::new();
        for d in &self.defs {
            out.push_str(d);
        }
        out
    }

    fn render_helpers(&self) -> String {
        let mut out = String::new();
        for h in &self.helpers {
            out.push_str(h);
        }
        out
    }

    fn render_extra_fns(&self) -> String {
        let mut out = String::new();
        for f in &self.extra_fns {
            out.push_str(f);
            if !f.ends_with('\n') {
                out.push('\n');
            }
        }
        out
    }

    fn ensure_list_type(&mut self, prog: &ProgramInfo, elem: &Ty) -> Result<String, String> {
        let elem = prog.resolve_ty(elem);
        if matches!(
            elem,
            Ty::Unit | Ty::Never | Ty::Error | Ty::View(_) | Ty::Edit(_)
        ) {
            return Err(format!(
                "direct LLVM backend does not support List elements of type {} yet",
                ty_display(&elem)
            ));
        }
        let key = sanitize(&ty_key(prog, &elem));
        let map_key = format!("list:{}", key);
        if let Some(n) = self.names.get(&map_key) {
            return Ok(n.clone());
        }
        let elem_lty = llvm_ty(prog, self, &elem)?;
        if elem_lty == "void" {
            return Err(format!(
                "direct LLVM backend does not support List elements of type {} yet",
                ty_display(&elem)
            ));
        }
        let lty = format!("%crips_list_{}", key);
        self.names.insert(map_key, lty.clone());
        self.defs
            .push(format!("{} = type {{ ptr, i64, i64 }}\n", lty));
        self.helpers
            .extend(list_helper_defs(&lty, &elem_lty, &key));
        Ok(lty)
    }

    fn ensure_outcome_type(
        &mut self,
        prog: &ProgramInfo,
        ok_ty: &Ty,
        err_ty: &Ty,
    ) -> Result<String, String> {
        let ok = prog.resolve_ty(ok_ty);
        let err = prog.resolve_ty(err_ty);
        if matches!(ok, Ty::Error | Ty::View(_) | Ty::Edit(_))
            || matches!(err, Ty::Error | Ty::View(_) | Ty::Edit(_))
        {
            return Err(format!(
                "direct LLVM backend does not support Outcome<{}, {}> yet",
                ty_display(&ok),
                ty_display(&err)
            ));
        }
        let ok_key = sanitize(&ty_key(prog, &ok));
        let err_key = sanitize(&ty_key(prog, &err));
        let map_key = format!("outcome:{}:{}", ok_key, err_key);
        if let Some(n) = self.names.get(&map_key) {
            return Ok(n.clone());
        }
        let ok_lty = llvm_ty_payload(prog, self, &ok)?;
        let err_lty = llvm_ty_payload(prog, self, &err)?;
        let lty = format!("%crips_outcome_{}_{}", ok_key, err_key);
        self.names.insert(map_key, lty.clone());
        self.defs.push(format!(
            "{} = type {{ i32, {}, {} }}\n",
            lty, ok_lty, err_lty
        ));
        Ok(lty)
    }

    fn ensure_named(&mut self, prog: &ProgramInfo, canon: &str) -> Result<String, String> {
        if let Some(n) = self.names.get(canon) {
            return Ok(n.clone());
        }
        let bp = match prog.blueprints.get(canon) {
            Some(b) => b.clone(),
            None => {
                return Err(format!(
                    "direct LLVM backend: unknown blueprint '{}'",
                    canon
                ))
            }
        };
        if !bp.type_params.is_empty() {
            return Err(format!(
                "direct LLVM backend does not support generic blueprint '{}' yet",
                bp.short
            ));
        }
        if !self.in_progress.insert(canon.to_string()) {
            return Err(format!(
                "direct LLVM backend does not support recursive blueprint '{}' by value yet",
                bp.short
            ));
        }
        let mut field_tys: Vec<String> = Vec::new();
        let res = match &bp.kind {
            BlueprintKindInfo::Record(fields) => {
                push_field_llvm_tys(prog, self, &bp.short, fields, &mut field_tys)
            }
            BlueprintKindInfo::Choice(cases) => {
                let mut r = Ok(());
                for c in cases {
                    r = push_field_llvm_tys(prog, self, &bp.short, &c.fields, &mut field_tys);
                    if r.is_err() {
                        break;
                    }
                }
                r
            }
        };
        if let Err(e) = res {
            self.in_progress.remove(canon);
            return Err(e);
        }
        let body = match &bp.kind {
            BlueprintKindInfo::Record(fields) => {
                if fields.is_empty() {
                    "{ i8 }".to_string()
                } else {
                    format!("{{ {} }}", field_tys.join(", "))
                }
            }
            BlueprintKindInfo::Choice(_) => {
                let mut parts = vec!["i32".to_string()];
                parts.extend(field_tys.into_iter());
                format!("{{ {} }}", parts.join(", "))
            }
        };
        let name = format!("%crips_bp_{}", sanitize(canon));
        self.names.insert(canon.to_string(), name.clone());
        self.in_progress.remove(canon);
        self.defs.push(format!("{} = type {}\n", name, body));
        Ok(name)
    }
}

fn push_field_llvm_tys(
    prog: &ProgramInfo,
    types: &mut Types,
    bp_short: &str,
    fields: &[FieldInfo],
    out: &mut Vec<String>,
) -> Result<(), String> {
    for f in fields {
        let ft = prog.resolve_ty(&f.ty);
        if matches!(
            ft,
            Ty::View(_) | Ty::Edit(_) | Ty::Unit | Ty::Never | Ty::Error
        ) {
            return Err(format!(
                "direct LLVM backend does not support field '{}' of type {} in blueprint '{}' yet",
                f.name,
                ty_display(&ft),
                bp_short
            ));
        }
        out.push(llvm_ty(prog, types, &ft)?);
    }
    Ok(())
}

fn ty_key(prog: &ProgramInfo, ty: &Ty) -> String {
    let ty = prog.resolve_ty(ty);
    match &ty {
        Ty::Unit => "unit".into(),
        Ty::Bool => "bool".into(),
        Ty::Char => "char".into(),
        Ty::Int(w) => w.name().into(),
        Ty::Float(FloatWidth::F64) => "f64".into(),
        Ty::Float(FloatWidth::F32) => "f32".into(),
        Ty::Text => "text".into(),
        Ty::View(t) => format!("view_{}", ty_key(prog, t)),
        Ty::Edit(t) => format!("edit_{}", ty_key(prog, t)),
        Ty::Named(canon, args) => {
            let mut s = sanitize(canon.rsplit('.').next().unwrap_or(canon));
            for a in args {
                s.push('_');
                s.push_str(&ty_key(prog, a));
            }
            s
        }
        Ty::Cane(ps, r) => {
            let mut s = "cane".to_string();
            for (m, t) in ps {
                s.push('_');
                s.push_str(m.name());
                s.push('_');
                s.push_str(&ty_key(prog, t));
            }
            s.push_str("_to_");
            s.push_str(&ty_key(prog, r));
            s
        }
        other => sanitize(&ty_display(other)),
    }
}

fn llvm_ty_payload(
    prog: &ProgramInfo,
    types: &mut Types,
    ty: &Ty,
) -> Result<String, String> {
    let r = prog.resolve_ty(ty);
    if matches!(r, Ty::Unit | Ty::Never) {
        return Ok("i8".into());
    }
    let lty = llvm_ty(prog, types, &r)?;
    if lty == "void" {
        return Ok("i8".into());
    }
    Ok(lty)
}

fn list_helper_defs(lty: &str, elem: &str, key: &str) -> Vec<String> {
    let base = format!("crips_ir_list_{}", key);
    let mut out = Vec::new();

    let mut s = String::new();
    s.push_str(&format!(
        "define internal void @{}_push(ptr %lp, {} %v) {{\nentry:\n",
        base, elem
    ));
    s.push_str(&format!(
        "  %lenp = getelementptr inbounds {}, ptr %lp, i32 0, i32 1\n  %capp = getelementptr inbounds {}, ptr %lp, i32 0, i32 2\n  %datap = getelementptr inbounds {}, ptr %lp, i32 0, i32 0\n",
        lty, lty, lty
    ));
    s.push_str("  %len = load i64, ptr %lenp\n  %cap = load i64, ptr %capp\n  %full = icmp eq i64 %len, %cap\n  br i1 %full, label %grow, label %store\ngrow:\n  %capzero = icmp eq i64 %cap, 0\n  %cap2 = mul i64 %cap, 2\n  %newcap0 = select i1 %capzero, i64 8, i64 %cap2\n");
    s.push_str(&format!(
        "  %elem_sz_ptr = getelementptr {}, ptr null, i64 1\n",
        elem
    ));
    s.push_str("  %elem_sz = ptrtoint ptr %elem_sz_ptr to i64\n  %bytes = mul i64 %newcap0, %elem_sz\n  %olddata = load ptr, ptr %datap\n  %newdata = call ptr @realloc(ptr %olddata, i64 %bytes)\n  store ptr %newdata, ptr %datap\n  store i64 %newcap0, ptr %capp\n  br label %store\nstore:\n  %len_cur = load i64, ptr %lenp\n  %data_cur = load ptr, ptr %datap\n");
    s.push_str(&format!(
        "  %slot = getelementptr {}, ptr %data_cur, i64 %len_cur\n  store {} %v, ptr %slot\n  %len_next = add i64 %len_cur, 1\n  store i64 %len_next, ptr %lenp\n  ret void\n}}\n\n",
        elem, elem
    ));
    out.push(s);

    let mut s = String::new();
    s.push_str(&format!(
        "define internal {} @{}_at({} %l, i64 %i) {{\nentry:\n",
        elem, base, lty
    ));
    s.push_str(&format!(
        "  %len = extractvalue {} %l, 1\n  %neg = icmp slt i64 %i, 0\n  %ge = icmp sge i64 %i, %len\n  %bad = or i1 %neg, %ge\n  br i1 %bad, label %panic, label %ok\npanic:\n  call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @crips_msg_list_bounds)\n  call void @abort()\n  unreachable\nok:\n  %data = extractvalue {} %l, 0\n  %slot = getelementptr {}, ptr %data, i64 %i\n  %v = load {}, ptr %slot\n  ret {} %v\n}}\n\n",
        lty, lty, elem, elem, elem
    ));
    out.push(s);

    let mut s = String::new();
    s.push_str(&format!(
        "define internal void @{}_set(ptr %lp, i64 %i, {} %v) {{\nentry:\n",
        base, elem
    ));
    s.push_str(&format!(
        "  %lenp = getelementptr inbounds {}, ptr %lp, i32 0, i32 1\n  %datap = getelementptr inbounds {}, ptr %lp, i32 0, i32 0\n  %len = load i64, ptr %lenp\n  %neg = icmp slt i64 %i, 0\n  %ge = icmp sge i64 %i, %len\n  %bad = or i1 %neg, %ge\n  br i1 %bad, label %panic, label %ok\npanic:\n  call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @crips_msg_list_bounds)\n  call void @abort()\n  unreachable\nok:\n  %data = load ptr, ptr %datap\n  %slot = getelementptr {}, ptr %data, i64 %i\n  store {} %v, ptr %slot\n  ret void\n}}\n\n",
        lty, lty, elem, elem
    ));
    out.push(s);

    let mut s = String::new();
    s.push_str(&format!(
        "define internal {} @{}_pop(ptr %lp) {{\nentry:\n",
        elem, base
    ));
    s.push_str(&format!(
        "  %lenp = getelementptr inbounds {}, ptr %lp, i32 0, i32 1\n  %datap = getelementptr inbounds {}, ptr %lp, i32 0, i32 0\n  %len = load i64, ptr %lenp\n  %empty = icmp eq i64 %len, 0\n  br i1 %empty, label %panic, label %ok\npanic:\n  call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @crips_msg_pop_empty)\n  call void @abort()\n  unreachable\nok:\n  %newlen = sub i64 %len, 1\n  store i64 %newlen, ptr %lenp\n  %data = load ptr, ptr %datap\n  %slot = getelementptr {}, ptr %data, i64 %newlen\n  %v = load {}, ptr %slot\n  ret {} %v\n}}\n\n",
        lty, lty, elem, elem, elem
    ));
    out.push(s);

    let mut s = String::new();
    s.push_str(&format!(
        "define internal {} @{}_clone({} %l) {{\nentry:\n",
        lty, base, lty
    ));
    s.push_str(&format!(
        "  %data = extractvalue {} %l, 0\n  %len = extractvalue {} %l, 1\n  %empty = icmp eq i64 %len, 0\n  br i1 %empty, label %empty_ret, label %copy\nempty_ret:\n  %z = insertvalue {} zeroinitializer, i64 0, 1\n  ret {} %z\ncopy:\n",
        lty, lty, lty, lty
    ));
    s.push_str(&format!(
        "  %elem_sz_ptr = getelementptr {}, ptr null, i64 1\n",
        elem
    ));
    s.push_str("  %elem_sz = ptrtoint ptr %elem_sz_ptr to i64\n  %bytes = mul i64 %len, %elem_sz\n  %newdata = call ptr @malloc(i64 %bytes)\n  call ptr @memcpy(ptr %newdata, ptr %data, i64 %bytes)\n");
    s.push_str(&format!(
        "  %r0 = insertvalue {} zeroinitializer, ptr %newdata, 0\n  %r1 = insertvalue {} %r0, i64 %len, 1\n  %r2 = insertvalue {} %r1, i64 %len, 2\n  ret {} %r2\n}}\n\n",
        lty, lty, lty, lty
    ));
    out.push(s);

    out
}

fn llvm_ty(prog: &ProgramInfo, types: &mut Types, ty: &Ty) -> Result<String, String> {
    match ty {
        Ty::Unit | Ty::Never => Ok("void".into()),
        Ty::Bool => Ok("i1".into()),
        Ty::Char => Ok("i32".into()),
        Ty::Int(w) => Ok(llvm_int_ty(*w).into()),
        Ty::Float(w) => Ok(llvm_float_ty(*w).into()),
        Ty::Text => Ok("%crips_str".into()),
        Ty::Cane(_, _) => Ok("%crips_closure".into()),
        Ty::View(t) | Ty::Edit(t) => llvm_ty(prog, types, t),
        Ty::Named(canon, args) => {
            if canon == "Prelude.List" {
                if args.len() != 1 {
                    return Err(format!(
                        "List expects 1 type argument, got {}",
                        args.len()
                    ));
                }
                return types.ensure_list_type(prog, &args[0]);
            }
            if canon == "Prelude.Outcome" {
                if args.len() != 2 {
                    return Err(format!(
                        "Outcome expects 2 type arguments, got {}",
                        args.len()
                    ));
                }
                return types.ensure_outcome_type(prog, &args[0], &args[1]);
            }
            let bp = prog.blueprints.get(canon).ok_or_else(|| {
                format!("direct LLVM backend: unknown blueprint '{}'", canon)
            })?;
            if !bp.type_params.is_empty() || !args.is_empty() {
                return Err(format!(
                    "direct LLVM backend does not support generic blueprint '{}' yet",
                    bp.short
                ));
            }
            types.ensure_named(prog, canon)
        }
        other => Err(format!(
            "direct LLVM backend does not support type {} yet",
            ty_display(other)
        )),
    }
}

fn named_blueprint(
    prog: &ProgramInfo,
    ty: &Ty,
    what: &str,
) -> Result<(String, BlueprintInfo), String> {
    let ty = inner_ty(&prog.resolve_ty(ty));
    let (canon, args) = match &ty {
        Ty::Named(c, a) => (c.clone(), a.clone()),
        other => {
            return Err(format!(
                "direct LLVM backend {} expects a blueprint value, found {}",
                what,
                ty_display(other)
            ))
        }
    };
    let bp = prog
        .blueprints
        .get(&canon)
        .cloned()
        .ok_or_else(|| format!("direct LLVM backend: unknown blueprint '{}'", canon))?;
    if !bp.type_params.is_empty() || !args.is_empty() {
        return Err(format!(
            "direct LLVM backend does not support generic blueprint '{}' yet",
            bp.short
        ));
    }
    Ok((canon, bp))
}

fn record_blueprint(
    prog: &ProgramInfo,
    ty: &Ty,
    what: &str,
) -> Result<(String, BlueprintInfo, Vec<FieldInfo>), String> {
    let (canon, bp) = named_blueprint(prog, ty, what)?;
    let kind = bp.kind.clone();
    match kind {
        BlueprintKindInfo::Record(fields) => Ok((canon, bp, fields)),
        BlueprintKindInfo::Choice(_) => Err(format!(
            "direct LLVM backend {} expects a record blueprint, found choice '{}'",
            what, bp.short
        )),
    }
}

fn list_elem_ty(prog: &ProgramInfo, ty: &Ty) -> Result<Ty, String> {
    let ty = inner_ty(&prog.resolve_ty(ty));
    match ty {
        Ty::Named(c, args) if c == "Prelude.List" && args.len() == 1 => {
            Ok(prog.resolve_ty(&args[0]))
        }
        other => Err(format!(
            "direct LLVM backend expects a List value, found {}",
            ty_display(&other)
        )),
    }
}

fn outcome_parts(prog: &ProgramInfo, ty: &Ty) -> Result<(Ty, Ty), String> {
    let ty = inner_ty(&prog.resolve_ty(ty));
    match ty {
        Ty::Named(c, args) if c == "Prelude.Outcome" && args.len() == 2 => Ok((
            prog.resolve_ty(&args[0]),
            prog.resolve_ty(&args[1]),
        )),
        other => Err(format!(
            "direct LLVM backend expects an Outcome value, found {}",
            ty_display(&other)
        )),
    }
}

fn int_mask(w: IntWidth) -> u128 {
    match w.bits() {
        8 => 0xff,
        16 => 0xffff,
        32 => 0xffff_ffff,
        _ => u64::MAX as u128,
    }
}

struct Backend<'a> {
    prog: &'a ProgramInfo,
    strings: Strings,
    reachable: Vec<String>,
    fn_names: HashMap<String, String>,
}

pub fn generate_llvm(prog: &ProgramInfo) -> Result<String, Vec<String>> {
    let main_info = match prog.main_cane() {
        Some(m) => m.clone(),
        None => return Err(vec!["no main cane found for native build".into()]),
    };
    let mut b = Backend {
        prog,
        strings: Strings::new(),
        reachable: Vec::new(),
        fn_names: HashMap::new(),
    };
    if let Err(e) = b.collect_reachable(&main_info.canon) {
        return Err(vec![e]);
    }

    let mut out = String::new();
    out.push_str("; crips direct LLVM IR backend\n");
    out.push_str("%crips_str = type { ptr, i64 }\n");
    out.push_str("%crips_closure = type { ptr, ptr }\n");
    out.push_str(&cstr_global("crips_fmt_s_nl", b"%.*s\n"));
    out.push('\n');
    out.push_str(&cstr_global("crips_fmt_s", b"%.*s"));
    out.push('\n');
    out.push_str(&cstr_global("crips_fmt_nl", b"\n"));
    out.push('\n');
    out.push_str(&cstr_global("crips_fmt_d", b"%lld"));
    out.push('\n');
    out.push_str(&cstr_global("crips_fmt_u", b"%llu"));
    out.push('\n');
    out.push_str(&cstr_global("crips_fmt_f", b"%.15g"));
    out.push('\n');
    out.push_str(&cstr_global("crips_fmt_err_nl", b"error: %.*s\n"));
    out.push('\n');
    out.push_str(&cstr_global("crips_msg_arith", b"panic: arithmetic error"));
    out.push('\n');
    out.push_str(&cstr_global("crips_msg_assert", b"assertion failed"));
    out.push('\n');
    out.push_str(&cstr_global("crips_msg_match", b"panic: non-exhaustive match"));
    out.push('\n');
    out.push_str(&cstr_global(
        "crips_msg_list_bounds",
        b"panic: list index out of bounds",
    ));
    out.push('\n');
    out.push_str(&cstr_global("crips_msg_pop_empty", b"panic: pop on empty list"));
    out.push('\n');
    out.push_str(&cstr_global(
        "crips_msg_for_pattern",
        b"panic: for pattern did not match",
    ));
    out.push('\n');
    out.push_str(&cstr_global("crips_true_lit", b"true"));
    out.push('\n');
    out.push_str(&cstr_global("crips_false_lit", b"false"));
    out.push('\n');
    out.push_str("@crips_true = private constant %crips_str { ptr @crips_true_lit, i64 4 }\n");
    out.push_str("@crips_false = private constant %crips_str { ptr @crips_false_lit, i64 5 }\n");
    out.push_str("declare ptr @malloc(i64)\n");
    out.push_str("declare ptr @realloc(ptr, i64)\n");
    out.push_str("declare void @free(ptr)\n");
    out.push_str("declare ptr @memcpy(ptr, ptr, i64)\n");
    out.push_str("declare i32 @memcmp(ptr, ptr, i64)\n");
    out.push_str("declare i32 @snprintf(ptr, i64, ptr, ...)\n");
    out.push_str("declare i32 @dprintf(i32, ptr, ...)\n");
    out.push_str("declare i32 @puts(ptr)\n");
    out.push_str("declare void @abort()\n\n");

    // Text/Int/Float/Char helper functions used by conversions and text ops.
    out.push_str(
        "define internal %crips_str @crips_ir_i64_to_str(i64 %v) {\nentry:\n  %buf = call ptr @malloc(i64 32)\n  %n = call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 32, ptr @crips_fmt_d, i64 %v)\n  %n64 = sext i32 %n to i64\n  %s0 = insertvalue %crips_str zeroinitializer, ptr %buf, 0\n  %s1 = insertvalue %crips_str %s0, i64 %n64, 1\n  ret %crips_str %s1\n}\n",
    );
    out.push_str(
        "define internal %crips_str @crips_ir_u64_to_str(i64 %v) {\nentry:\n  %buf = call ptr @malloc(i64 32)\n  %n = call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 32, ptr @crips_fmt_u, i64 %v)\n  %n64 = sext i32 %n to i64\n  %s0 = insertvalue %crips_str zeroinitializer, ptr %buf, 0\n  %s1 = insertvalue %crips_str %s0, i64 %n64, 1\n  ret %crips_str %s1\n}\n",
    );
    out.push_str(
        "define internal %crips_str @crips_ir_f64_to_str(double %v) {\nentry:\n  %buf = call ptr @malloc(i64 64)\n  %n = call i32 (ptr, i64, ptr, ...) @snprintf(ptr %buf, i64 64, ptr @crips_fmt_f, double %v)\n  %n64 = sext i32 %n to i64\n  %s0 = insertvalue %crips_str zeroinitializer, ptr %buf, 0\n  %s1 = insertvalue %crips_str %s0, i64 %n64, 1\n  ret %crips_str %s1\n}\n",
    );
    out.push_str(
        "define internal %crips_str @crips_ir_bool_to_str(i1 %v) {\nentry:\n  br i1 %v, label %t, label %f\nt:\n  %ts = load %crips_str, ptr @crips_true\n  br label %m\nf:\n  %fs = load %crips_str, ptr @crips_false\n  br label %m\nm:\n  %r = phi %crips_str [ %ts, %t ], [ %fs, %f ]\n  ret %crips_str %r\n}\n",
    );
    out.push_str(
        "define internal %crips_str @crips_ir_char_to_str(i32 %c) {\nentry:\n  %buf = call ptr @malloc(i64 5)\n  %lt80 = icmp ult i32 %c, 128\n  br i1 %lt80, label %ascii, label %multi\nascii:\n  %a8 = trunc i32 %c to i8\n  store i8 %a8, ptr %buf\n  br label %done\nmulti:\n  %lt800 = icmp ult i32 %c, 2048\n  br i1 %lt800, label %two, label %three_check\ntwo:\n  %t0s = lshr i32 %c, 6\n  %t0o = or i32 %t0s, 192\n  %t0 = trunc i32 %t0o to i8\n  store i8 %t0, ptr %buf\n  %t1s = and i32 %c, 63\n  %t1o = or i32 %t1s, 128\n  %t1 = trunc i32 %t1o to i8\n  %p1 = getelementptr i8, ptr %buf, i64 1\n  store i8 %t1, ptr %p1\n  br label %done\nthree_check:\n  %lt10000 = icmp ult i32 %c, 65536\n  br i1 %lt10000, label %three, label %four\nthree:\n  %h0s = lshr i32 %c, 12\n  %h0o = or i32 %h0s, 224\n  %h0 = trunc i32 %h0o to i8\n  store i8 %h0, ptr %buf\n  %h1s = lshr i32 %c, 6\n  %h1m = and i32 %h1s, 63\n  %h1o = or i32 %h1m, 128\n  %h1 = trunc i32 %h1o to i8\n  %q1 = getelementptr i8, ptr %buf, i64 1\n  store i8 %h1, ptr %q1\n  %h2m = and i32 %c, 63\n  %h2o = or i32 %h2m, 128\n  %h2 = trunc i32 %h2o to i8\n  %q2 = getelementptr i8, ptr %buf, i64 2\n  store i8 %h2, ptr %q2\n  br label %done\nfour:\n  %f0s = lshr i32 %c, 18\n  %f0o = or i32 %f0s, 240\n  %f0 = trunc i32 %f0o to i8\n  store i8 %f0, ptr %buf\n  %f1s = lshr i32 %c, 12\n  %f1m = and i32 %f1s, 63\n  %f1o = or i32 %f1m, 128\n  %f1 = trunc i32 %f1o to i8\n  %r1 = getelementptr i8, ptr %buf, i64 1\n  store i8 %f1, ptr %r1\n  %f2s = lshr i32 %c, 6\n  %f2m = and i32 %f2s, 63\n  %f2o = or i32 %f2m, 128\n  %f2 = trunc i32 %f2o to i8\n  %r2 = getelementptr i8, ptr %buf, i64 2\n  store i8 %f2, ptr %r2\n  %f3m = and i32 %c, 63\n  %f3o = or i32 %f3m, 128\n  %f3 = trunc i32 %f3o to i8\n  %r3 = getelementptr i8, ptr %buf, i64 3\n  store i8 %f3, ptr %r3\n  br label %done\ndone:\n  %len = phi i64 [ 1, %ascii ], [ 2, %two ], [ 3, %three ], [ 4, %four ]\n  %end = getelementptr i8, ptr %buf, i64 %len\n  store i8 0, ptr %end\n  %s0 = insertvalue %crips_str zeroinitializer, ptr %buf, 0\n  %s1 = insertvalue %crips_str %s0, i64 %len, 1\n  ret %crips_str %s1\n}\n",
    );
    out.push_str(
        "define internal i1 @crips_ir_is_space(i8 %b) {\nentry:\n  %a = icmp eq i8 %b, 32\n  %b1 = icmp eq i8 %b, 9\n  %c = icmp eq i8 %b, 10\n  %d = icmp eq i8 %b, 13\n  %x = or i1 %a, %b1\n  %y = or i1 %c, %d\n  %r = or i1 %x, %y\n  ret i1 %r\n}\n",
    );
    out.push_str(
        "define internal %crips_str @crips_ir_concat(%crips_str %a, %crips_str %b) {\nentry:\n  %ap = extractvalue %crips_str %a, 0\n  %al = extractvalue %crips_str %a, 1\n  %bp = extractvalue %crips_str %b, 0\n  %bl = extractvalue %crips_str %b, 1\n  %len = add i64 %al, %bl\n  %n1 = add i64 %len, 1\n  %buf = call ptr @malloc(i64 %n1)\n  call ptr @memcpy(ptr %buf, ptr %ap, i64 %al)\n  %off = getelementptr i8, ptr %buf, i64 %al\n  call ptr @memcpy(ptr %off, ptr %bp, i64 %bl)\n  %endp = getelementptr i8, ptr %buf, i64 %len\n  store i8 0, ptr %endp\n  %s0 = insertvalue %crips_str zeroinitializer, ptr %buf, 0\n  %s1 = insertvalue %crips_str %s0, i64 %len, 1\n  ret %crips_str %s1\n}\n",
    );
    out.push_str(
        "define internal i64 @crips_ir_utf8_count(%crips_str %s) {\nentry:\n  %p = extractvalue %crips_str %s, 0\n  %len = extractvalue %crips_str %s, 1\n  br label %loop\nloop:\n  %i = phi i64 [ 0, %entry ], [ %i2, %body ]\n  %c = phi i64 [ 0, %entry ], [ %c2, %body ]\n  %cond = icmp slt i64 %i, %len\n  br i1 %cond, label %body, label %done\nbody:\n  %addr = getelementptr i8, ptr %p, i64 %i\n  %byte = load i8, ptr %addr\n  %u = zext i8 %byte to i32\n  %masked = and i32 %u, 192\n  %notcont = icmp ne i32 %masked, 128\n  %inc = zext i1 %notcont to i64\n  %c2 = add i64 %c, %inc\n  %i2 = add i64 %i, 1\n  br label %loop\ndone:\n  ret i64 %c\n}\n",
    );
    out.push_str(
        "define internal i32 @crips_ir_text_cmp(%crips_str %a, %crips_str %b) {\nentry:\n  %ap = extractvalue %crips_str %a, 0\n  %al = extractvalue %crips_str %a, 1\n  %bp = extractvalue %crips_str %b, 0\n  %bl = extractvalue %crips_str %b, 1\n  %al_lt_bl = icmp slt i64 %al, %bl\n  %n = select i1 %al_lt_bl, i64 %al, i64 %bl\n  %n_zero = icmp eq i64 %n, 0\n  br i1 %n_zero, label %tie, label %do_cmp\ndo_cmp:\n  %c = call i32 @memcmp(ptr %ap, ptr %bp, i64 %n)\n  %ceq = icmp eq i32 %c, 0\n  br i1 %ceq, label %tie, label %done\ntie:\n  %t_lt = icmp slt i64 %al, %bl\n  %t_gt = icmp sgt i64 %al, %bl\n  %t1 = select i1 %t_lt, i32 -1, i32 0\n  %t2 = select i1 %t_gt, i32 1, i32 %t1\n  br label %done\ndone:\n  %r = phi i32 [ %c, %do_cmp ], [ %t2, %tie ]\n  ret i32 %r\n}\n",
    );
    out.push_str(
        "define internal %crips_str @crips_ir_text_trim(%crips_str %s) {\nentry:\n  %p = extractvalue %crips_str %s, 0\n  %len = extractvalue %crips_str %s, 1\n  br label %head\nhead:\n  %hs = phi i64 [ 0, %entry ], [ %hs_next, %head_step ]\n  %hlt = icmp slt i64 %hs, %len\n  br i1 %hlt, label %head_check, label %tail_init\nhead_check:\n  %haddr = getelementptr i8, ptr %p, i64 %hs\n  %hb = load i8, ptr %haddr\n  %his = call i1 @crips_ir_is_space(i8 %hb)\n  br i1 %his, label %head_step, label %tail_init\nhead_step:\n  %hs_next = add i64 %hs, 1\n  br label %head\ntail_init:\n  %hs_final = phi i64 [ %hs, %head ], [ %hs, %head_check ]\n  br label %tail\ntail:\n  %es = phi i64 [ %len, %tail_init ], [ %es_prev, %tail_step ]\n  %egt = icmp sgt i64 %es, %hs_final\n  br i1 %egt, label %tail_check, label %done\ntail_check:\n  %em1 = sub i64 %es, 1\n  %eaddr = getelementptr i8, ptr %p, i64 %em1\n  %eb = load i8, ptr %eaddr\n  %eis = call i1 @crips_ir_is_space(i8 %eb)\n  br i1 %eis, label %tail_step, label %done\ntail_step:\n  %es_prev = sub i64 %es, 1\n  br label %tail\ndone:\n  %end = phi i64 [ %es, %tail ], [ %es, %tail_check ]\n  %out_len = sub i64 %end, %hs_final\n  %start_ptr = getelementptr i8, ptr %p, i64 %hs_final\n  %r0 = insertvalue %crips_str zeroinitializer, ptr %start_ptr, 0\n  %r1 = insertvalue %crips_str %r0, i64 %out_len, 1\n  ret %crips_str %r1\n}\n\n",
    );

    let prog_ref = b.prog;
    let mut types = Types::new();
    let mut fns_out = String::new();
    for canon in &b.reachable {
        let ci = match prog_ref.canes.get(canon) {
            Some(c) => c.clone(),
            None => return Err(vec![format!("internal error: missing cane {}", canon)]),
        };
        let fname = b.fn_names.get(canon).cloned().unwrap_or_default();
        match lower_function(prog_ref, &mut b.strings, &mut types, &ci, &fname) {
            Ok(def) => {
                fns_out.push_str(&def);
                fns_out.push('\n');
            }
            Err(e) => return Err(vec![format!("{}: {}", ci.short, e)]),
        }
    }

    // main wrapper
    let main_fn = b.fn_names.get(&main_info.canon).cloned().unwrap_or_default();
    let main_ret = b.prog.resolve_ty(&main_info.sig.ret);
    let mut main_out = String::new();
    main_out.push_str("define i32 @main() {\nentry:\n");
    match &main_ret {
        Ty::Unit | Ty::Never => {
            main_out.push_str(&format!("  call void @{}()\n  ret i32 0\n}}\n", main_fn));
        }
        Ty::Int(w) => {
            let ity = llvm_int_ty(*w);
            main_out.push_str(&format!(
                "  %r = call {} @{}()\n  %rc = trunc {} %r to i32\n  ret i32 %rc\n}}\n",
                ity, main_fn, ity
            ));
        }
        Ty::Bool => {
            main_out.push_str(&format!(
                "  %r = call i1 @{}()\n  %rc = zext i1 %r to i32\n  ret i32 %rc\n}}\n",
                main_fn
            ));
        }
        Ty::Float(_) => {
            let fty = llvm_ty(prog, &mut types, &main_ret).map_err(|e| vec![e])?;
            main_out.push_str(&format!(
                "  call {} @{}()\n  ret i32 0\n}}\n",
                fty, main_fn
            ));
        }
        Ty::Named(n, args) if n == "Prelude.Outcome" && args.len() == 2 => {
            let out_lty = llvm_ty(prog, &mut types, &main_ret).map_err(|e| vec![e])?;
            let ok_ty = prog.resolve_ty(&args[0]);
            let err_ty = prog.resolve_ty(&args[1]);
            main_out.push_str(&format!(
                "  %r = call {} @{}()\n  %tag = extractvalue {} %r, 0\n  %isok = icmp eq i32 %tag, 0\n  br i1 %isok, label %main_ok, label %main_err\nmain_ok:\n",
                out_lty, main_fn, out_lty
            ));
            match &ok_ty {
                Ty::Int(w) => {
                    let it = llvm_int_ty(*w);
                    main_out.push_str(&format!(
                        "  %okv = extractvalue {} %r, 1\n",
                        out_lty
                    ));
                    match w.bits() {
                        32 => main_out.push_str("  ret i32 %okv\n"),
                        64 => main_out.push_str(
                            "  %rc = trunc i64 %okv to i32\n  ret i32 %rc\n",
                        ),
                        b if b < 32 => {
                            let op = if w.signed() { "sext" } else { "zext" };
                            main_out.push_str(&format!(
                                "  %rc = {} {} %okv to i32\n  ret i32 %rc\n",
                                op, it
                            ));
                        }
                        _ => main_out.push_str("  ret i32 0\n"),
                    }
                }
                _ => main_out.push_str("  ret i32 0\n"),
            }
            main_out.push_str("main_err:\n");
            let err_named = err_ty == Ty::Text
                || matches!(&err_ty, Ty::Named(c, a) if c == "Prelude.Problem" && a.is_empty());
            if err_ty == Ty::Text {
                main_out.push_str(&format!(
                    "  %errv = extractvalue {} %r, 2\n  %errp = extractvalue %crips_str %errv, 0\n  %errl = extractvalue %crips_str %errv, 1\n  %errl32 = trunc i64 %errl to i32\n  call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @crips_fmt_err_nl, i32 %errl32, ptr %errp)\n",
                    out_lty
                ));
            } else if err_named {
                let plty = llvm_ty(prog, &mut types, &err_ty).map_err(|e| vec![e])?;
                main_out.push_str(&format!(
                    "  %errv = extractvalue {} %r, 2\n  %errmsg = extractvalue {} %errv, 1\n  %errp = extractvalue %crips_str %errmsg, 0\n  %errl = extractvalue %crips_str %errmsg, 1\n  %errl32 = trunc i64 %errl to i32\n  call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @crips_fmt_err_nl, i32 %errl32, ptr %errp)\n",
                    out_lty, plty
                ));
            }
            main_out.push_str("  ret i32 1\n}\n");
        }
        Ty::Named(_, _) => {
            let vty = llvm_ty(prog, &mut types, &main_ret).map_err(|e| vec![e])?;
            main_out.push_str(&format!(
                "  call {} @{}()\n  ret i32 0\n}}\n",
                vty, main_fn
            ));
        }
        other => {
            return Err(vec![format!(
                "direct LLVM backend does not support main returning {}",
                ty_display(other)
            )]);
        }
    }

    let mut out = out;
    let tdefs = types.render();
    if !tdefs.is_empty() {
        out.push_str(&tdefs);
        out.push('\n');
    }
    let helper_defs = types.render_helpers();
    if !helper_defs.is_empty() {
        out.push_str(&helper_defs);
    }
    out.push_str(&fns_out);
    let extra_fns = types.render_extra_fns();
    if !extra_fns.is_empty() {
        out.push_str(&extra_fns);
    }
    out.push_str(&main_out);

    for g in &b.strings.globals {
        out.push_str(g);
        out.push('\n');
    }
    Ok(out)
}

impl<'a> Backend<'a> {
    fn collect_reachable(&mut self, main_canon: &str) -> Result<(), String> {
        let mut q = VecDeque::new();
        let mut seen = HashSet::new();
        q.push_back(main_canon.to_string());
        seen.insert(main_canon.to_string());
        let mut order = Vec::new();
        while let Some(canon) = q.pop_front() {
            let ci = self
                .prog
                .canes
                .get(&canon)
                .ok_or_else(|| format!("internal error: missing cane {}", canon))?;
            if !ci.type_params.is_empty() {
                return Err(format!(
                    "direct LLVM backend does not support generic cane '{}' yet",
                    ci.short
                ));
            }
            if ci.is_extern {
                return Err(format!(
                    "direct LLVM backend does not support extern cane '{}' yet",
                    ci.short
                ));
            }
            let name = format!("crips_{}", sanitize(&canon));
            self.fn_names.insert(canon.clone(), name);
            order.push(canon.clone());
            let mut calls = Vec::new();
            for e in &ci.def.body {
                collect_calls(self.prog, e, &mut calls);
            }
            for c in calls {
                if seen.insert(c.clone()) {
                    q.push_back(c);
                }
            }
        }
        self.reachable = order;
        Ok(())
    }
}

fn collect_calls(prog: &ProgramInfo, e: &Expr, out: &mut Vec<String>) {
    match &e.kind {
        ExprKind::Var(_) => {
            if let Some(Resolve::Cane { canon }) = prog.resolved.get(&e.id) {
                if !out.contains(canon) {
                    out.push(canon.clone());
                }
            }
        }
        ExprKind::Call(callee, args) => {
            if let Some(Resolve::Cane { canon }) = prog.resolved.get(&callee.id) {
                if !out.contains(canon) {
                    out.push(canon.clone());
                }
            }
            collect_calls(prog, callee, out);
            for a in args {
                collect_calls(prog, a, out);
            }
        }
        ExprKind::Let { value, .. } | ExprKind::Put { value, .. } => collect_calls(prog, value, out),
        ExprKind::Get { object, .. } => collect_calls(prog, object, out),
        ExprKind::If { cond, then_branch, else_branch } => {
            collect_calls(prog, cond, out);
            collect_calls(prog, then_branch, out);
            collect_calls(prog, else_branch, out);
        }
        ExprKind::Do(body) | ExprKind::Unsafe(body) | ExprKind::Loop { body } => {
            for x in body {
                collect_calls(prog, x, out);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_calls(prog, scrutinee, out);
            for a in arms {
                if let Some(g) = &a.guard {
                    collect_calls(prog, g, out);
                }
                for x in &a.body {
                    collect_calls(prog, x, out);
                }
            }
        }
        ExprKind::While { cond, body } => {
            collect_calls(prog, cond, out);
            for x in body {
                collect_calls(prog, x, out);
            }
        }
        ExprKind::For { iter, body, .. } => {
            collect_calls(prog, iter, out);
            for x in body {
                collect_calls(prog, x, out);
            }
        }
        ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Try(v) | ExprKind::Spawn(v) | ExprKind::Await(v) => {
            collect_calls(prog, v, out);
        }
        ExprKind::Lambda { body, .. } => {
            for x in body {
                collect_calls(prog, x, out);
            }
        }
        _ => {}
    }
}

struct FnLower<'a> {
    prog: &'a ProgramInfo,
    strings: &'a mut Strings,
    types: &'a mut Types,
    fname: String,
    ret_ty: Ty,
    body: String,
    entry_allocas: String,
    vars: Vec<HashMap<String, Slot>>,
    loops: Vec<LoopCtx>,
    tmp: u32,
    lbl: u32,
    cur_label: String,
    terminated: bool,
    cur_ret_ty: Ty,
}

fn add_free_name(name: &str, locals: &HashSet<String>, out: &mut Vec<String>) {
    if !locals.contains(name) && !out.iter().any(|n| n == name) {
        out.push(name.to_string());
    }
}

fn collect_free_names(exprs: &[Expr], locals: &mut HashSet<String>, out: &mut Vec<String>) {
    for e in exprs {
        collect_free_expr(e, locals, out);
    }
}

fn collect_free_expr(e: &Expr, locals: &mut HashSet<String>, out: &mut Vec<String>) {
    match &e.kind {
        ExprKind::Var(name) => add_free_name(name, locals, out),
        ExprKind::Call(callee, args) => {
            collect_free_expr(callee, locals, out);
            collect_free_names(args, locals, out);
        }
        ExprKind::Let { name, value, .. } => {
            collect_free_expr(value, locals, out);
            locals.insert(name.clone());
        }
        ExprKind::Put { object, value, .. } => {
            add_free_name(object, locals, out);
            collect_free_expr(value, locals, out);
        }
        ExprKind::Get { object, .. } => collect_free_expr(object, locals, out),
        ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            collect_free_expr(cond, locals, out);
            let mut l1 = locals.clone();
            collect_free_expr(then_branch, &mut l1, out);
            let mut l2 = locals.clone();
            collect_free_expr(else_branch, &mut l2, out);
        }
        ExprKind::Do(b) | ExprKind::Unsafe(b) | ExprKind::Loop { body: b } => {
            let mut inner = locals.clone();
            collect_free_names(b, &mut inner, out);
        }
        ExprKind::While { cond, body } => {
            collect_free_expr(cond, locals, out);
            let mut inner = locals.clone();
            collect_free_names(body, &mut inner, out);
        }
        ExprKind::For {
            pattern,
            iter,
            body,
        } => {
            collect_free_expr(iter, locals, out);
            let mut inner = locals.clone();
            let mut names = Vec::new();
            pattern.bound_names(&mut names);
            for n in names {
                inner.insert(n);
            }
            collect_free_names(body, &mut inner, out);
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_free_expr(scrutinee, locals, out);
            for arm in arms {
                let mut inner = locals.clone();
                let mut names = Vec::new();
                arm.pattern.bound_names(&mut names);
                for n in names {
                    inner.insert(n);
                }
                if let Some(g) = &arm.guard {
                    collect_free_expr(g, &mut inner, out);
                }
                collect_free_names(&arm.body, &mut inner, out);
            }
        }
        ExprKind::Break(Some(v))
        | ExprKind::Return(Some(v))
        | ExprKind::Try(v)
        | ExprKind::Spawn(v)
        | ExprKind::Await(v) => collect_free_expr(v, locals, out),
        ExprKind::Lambda { params, body, .. } => {
            let mut inner = locals.clone();
            for p in params {
                inner.insert(p.name.clone());
            }
            collect_free_names(body, &mut inner, out);
        }
        _ => {}
    }
}

fn build_lambda_thunk(
    prog: &ProgramInfo,
    strings: &mut Strings,
    types: &mut Types,
    thunk_name: &str,
    params: &[(String, Ty)],
    ret_ty: &Ty,
    body: &[Expr],
    captures: &[(String, Ty)],
    env_type: &str,
) -> Result<String, String> {
    let ret_lty = llvm_ty(prog, types, ret_ty)?;
    let mut param_ltys = Vec::new();
    for (_, pty) in params {
        param_ltys.push(llvm_ty(prog, types, pty)?);
    }
    let mut sig_params = vec!["ptr %env".to_string()];
    for (i, lty) in param_ltys.iter().enumerate() {
        sig_params.push(format!("{} %p{}", lty, i));
    }
    let mut fl = FnLower {
        prog,
        strings,
        types,
        fname: thunk_name.to_string(),
        ret_ty: ret_ty.clone(),
        body: String::new(),
        entry_allocas: String::new(),
        vars: vec![HashMap::new()],
        loops: Vec::new(),
        tmp: 0,
        lbl: 0,
        cur_label: "entry".into(),
        terminated: false,
        cur_ret_ty: ret_ty.clone(),
    };
    for (i, (cname, cty)) in captures.iter().enumerate() {
        let cty = prog.resolve_ty(cty);
        let clty = fl.lty(&cty)?;
        let alloca = fl.alloc_alloca(&cty)?;
        fl.entry_allocas
            .push_str(&format!("  {} = alloca {}\n", alloca, clty));
        let fld = fl.fresh_tmp();
        fl.ins(&format!(
            "{} = getelementptr inbounds {}, ptr %env, i32 0, i32 {}",
            fld, env_type, i
        ));
        let v = fl.fresh_tmp();
        fl.ins(&format!("{} = load {}, ptr {}", v, clty, fld));
        fl.ins(&format!("store {} {}, ptr {}", clty, v, alloca));
        fl.vars.last_mut().unwrap().insert(
            cname.clone(),
            Slot {
                ptr: alloca,
                ty: cty,
                mutable: false,
            },
        );
    }
    for (i, (pname, pty)) in params.iter().enumerate() {
        let pty = prog.resolve_ty(pty);
        let plty = fl.lty(&pty)?;
        let alloca = fl.alloc_alloca(&pty)?;
        fl.entry_allocas
            .push_str(&format!("  {} = alloca {}\n", alloca, plty));
        fl.ins(&format!("store {} %p{}, ptr {}", plty, i, alloca));
        fl.vars.last_mut().unwrap().insert(
            pname.clone(),
            Slot {
                ptr: alloca,
                ty: pty,
                mutable: false,
            },
        );
    }
    let result = fl.lower_block(body)?;
    if !fl.terminated {
        if ret_lty == "void" {
            fl.emit_term("ret void");
        } else {
            let v = result
                .ok_or_else(|| "non-void closure body produced no value".to_string())?;
            let v = fl.coerce(v, ret_ty)?;
            let lty = fl.lty(ret_ty)?;
            fl.emit_term(&format!("ret {} {}", lty, v.repr));
        }
    }
    let mut out = String::new();
    out.push_str(&format!(
        "define internal {} @{}({}) {{\n",
        ret_lty,
        thunk_name,
        sig_params.join(", ")
    ));
    out.push_str("entry:\n");
    out.push_str(&fl.entry_allocas);
    out.push_str(&fl.body);
    out.push_str("}\n");
    Ok(out)
}

fn lower_function(
    prog: &ProgramInfo,
    strings: &mut Strings,
    types: &mut Types,
    ci: &CaneInfo,
    fname: &str,
) -> Result<String, String> {
    let ret_ty = prog.resolve_ty(&ci.sig.ret);
    let ret_llvm = llvm_ty(prog, types, &ret_ty)?;
    let mut params = Vec::new();
    let mut param_slots = Vec::new();
    for (i, p) in ci.sig.params.iter().enumerate() {
        let inner = prog.resolve_ty(&p.ty);
        let eff = match p.mode {
            Mode::View => {
                if inner.is_copy() {
                    inner.clone()
                } else {
                    return Err(format!(
                        "direct LLVM backend only supports view parameters of copy types (param '{}' has {})",
                        p.name,
                        ty_display(&inner)
                    ));
                }
            }
            Mode::Edit => {
                return Err(format!(
                    "direct LLVM backend does not support edit parameters yet (param '{}')",
                    p.name
                ));
            }
            Mode::Take => inner.clone(),
        };
        let lty = llvm_ty(prog, types, &eff)?;
        let pname = format!("p{}", i);
        params.push(format!("{} %{}", lty, pname));
        param_slots.push((p.name.clone(), eff, pname));
    }
    let sig = format!(
        "define internal {} @{}({})",
        ret_llvm,
        fname,
        params.join(", ")
    );
    let mut fl = FnLower {
        prog,
        strings,
        types,
        fname: fname.to_string(),
        ret_ty: ret_ty.clone(),
        body: String::new(),
        entry_allocas: String::new(),
        vars: vec![HashMap::new()],
        loops: Vec::new(),
        tmp: 0,
        lbl: 0,
        cur_label: "entry".into(),
        terminated: false,
        cur_ret_ty: ret_ty.clone(),
    };
    for (name, ty, pname) in param_slots {
        let a = fl.alloc_alloca(&ty)?;
        let lty = fl.lty(&ty)?;
        fl.entry_allocas
            .push_str(&format!("  {} = alloca {}\n", a, lty));
        fl.ins(&format!(
            "store {} %{}, ptr {}",
            lty,
            pname.trim_start_matches('%'),
            a
        ));
        fl.vars
            .last_mut()
            .unwrap()
            .insert(name, Slot { ptr: a, ty, mutable: false });
    }
    let result = fl.lower_block(&ci.def.body)?;
    if !fl.terminated {
        if ret_llvm == "void" {
            fl.emit_term("ret void");
        } else {
            let v = match result {
                Some(v) => fl.coerce(v, &ret_ty)?,
                None => return Err("non-void cane body produced no value".into()),
            };
            let lty = fl.lty(&ret_ty)?;
            fl.emit_term(&format!("ret {} {}", lty, v.repr));
        }
    }
    let mut out = String::new();
    out.push_str(&format!("{} {{\n", sig));
    out.push_str("entry:\n");
    out.push_str(&fl.entry_allocas);
    out.push_str(&fl.body);
    out.push_str("}\n");
    Ok(out)
}

impl<'a> FnLower<'a> {
    fn lty(&mut self, ty: &Ty) -> Result<String, String> {
        llvm_ty(self.prog, self.types, ty)
    }

    fn ensure_list(&mut self, elem: &Ty) -> Result<(Ty, String, String), String> {
        let elem = self.prog.resolve_ty(elem);
        let list_ty = Ty::Named("Prelude.List".into(), vec![elem.clone()]);
        let lty = self.lty(&list_ty)?;
        let key = sanitize(&ty_key(self.prog, &elem));
        Ok((list_ty, lty, key))
    }

    fn text_lit_value(&mut self, s: &str) -> Result<Val, String> {
        let g = self.strings.intern_text(s);
        let tmp = self.fresh_tmp();
        self.ins(&format!("{} = load %crips_str, ptr @{}", tmp, g));
        Ok(Val {
            repr: tmp,
            ty: Ty::Text,
        })
    }

    fn empty_list_value(&mut self, list_ty: &Ty, lty: &str) -> Result<Val, String> {
        let tmp = self.fresh_tmp();
        self.ins(&format!(
            "{} = insertvalue {} zeroinitializer, i64 0, 1",
            tmp, lty
        ));
        Ok(Val {
            repr: tmp,
            ty: list_ty.clone(),
        })
    }

    fn list_push_call(
        &mut self,
        key: &str,
        elem_ty: &Ty,
        list_ptr: &str,
        val: &Val,
    ) -> Result<(), String> {
        let elem_lty = self.lty(elem_ty)?;
        self.ins(&format!(
            "call void @crips_ir_list_{}_push(ptr {}, {} {})",
            key, list_ptr, elem_lty, val.repr
        ));
        Ok(())
    }

    fn make_list_temp(&mut self, elem: &Ty) -> Result<(Ty, String, String, String), String> {
        let (list_ty, lty, key) = self.ensure_list(elem)?;
        let a = self.alloc_alloca(&list_ty)?;
        self.entry_allocas
            .push_str(&format!("  {} = alloca {}\n", a, lty));
        let empty = self.empty_list_value(&list_ty, &lty)?;
        self.ins(&format!("store {} {}, ptr {}", lty, empty.repr, a));
        Ok((list_ty, lty, key, a))
    }

    fn build_problem_val(
        &mut self,
        code: Val,
        message: Val,
        context: Val,
    ) -> Result<Val, String> {
        let pty = Ty::Named("Prelude.Problem".into(), vec![]);
        let lty = self.lty(&pty)?;
        let (_, _, fields) = record_blueprint(self.prog, &pty, "problem")?;
        let code = self.coerce(code, &Ty::Text)?;
        let message = self.coerce(message, &Ty::Text)?;
        let list_ty = Ty::Named("Prelude.List".into(), vec![Ty::Text]);
        let context = self.coerce(context, &list_ty)?;
        let text_lty = self.lty(&Ty::Text)?;
        let ctx_lty = self.lty(&list_ty)?;
        let mut cur: Option<String> = None;
        for (idx, f) in fields.iter().enumerate() {
            let (v, flty) = match f.name.as_str() {
                "code" => (&code, &text_lty),
                "message" => (&message, &text_lty),
                "context" => (&context, &ctx_lty),
                other => {
                    return Err(format!(
                        "direct LLVM backend does not support Problem field '{}'",
                        other
                    ))
                }
            };
            let tmp = self.fresh_tmp();
            if let Some(prev) = &cur {
                self.ins(&format!(
                    "{} = insertvalue {} {}, {} {}, {}",
                    tmp, lty, prev, flty, v.repr, idx
                ));
            } else {
                self.ins(&format!(
                    "{} = insertvalue {} zeroinitializer, {} {}, {}",
                    tmp, lty, flty, v.repr, idx
                ));
            }
            cur = Some(tmp);
        }
        let repr = cur.ok_or_else(|| "Problem has no fields".to_string())?;
        Ok(Val { repr, ty: pty })
    }

    fn build_outcome_val(
        &mut self,
        result_ty: &Ty,
        is_ok: bool,
        payload: Option<Val>,
    ) -> Result<Val, String> {
        let result_ty = self.prog.resolve_ty(result_ty);
        let (ok_ty, err_ty) = outcome_parts(self.prog, &result_ty)?;
        let lty = self.lty(&result_ty)?;
        let (field_ty, field_idx, tag) = if is_ok {
            (ok_ty, 1usize, 0i32)
        } else {
            (err_ty, 2usize, 1i32)
        };
        let field_r = self.prog.resolve_ty(&field_ty);
        let payload_llvm = llvm_ty_payload(self.prog, self.types, &field_r)?;
        let payload_repr = if matches!(field_r, Ty::Unit | Ty::Never) {
            if let Some(v) = payload {
                let _ = self.coerce(v, &field_r)?;
            }
            "0".to_string()
        } else {
            let v = payload
                .ok_or_else(|| format!("Outcome payload missing for {}", ty_display(&field_r)))?;
            let v = self.coerce(v, &field_r)?;
            v.repr
        };
        let t0 = self.fresh_tmp();
        self.ins(&format!(
            "{} = insertvalue {} zeroinitializer, i32 {}, 0",
            t0, lty, tag
        ));
        let t1 = self.fresh_tmp();
        self.ins(&format!(
            "{} = insertvalue {} {}, {} {}, {}",
            t1, lty, t0, payload_llvm, payload_repr, field_idx
        ));
        Ok(Val {
            repr: t1,
            ty: result_ty,
        })
    }

    fn make_named_cane_closure(
        &mut self,
        _e: &Expr,
        canon: &str,
    ) -> Result<Option<Val>, String> {
        let ci = self
            .prog
            .canes
            .get(canon)
            .cloned()
            .ok_or_else(|| format!("unknown cane '{}'", canon))?;
        if !ci.type_params.is_empty() {
            return Err(format!(
                "direct LLVM backend does not support generic cane '{}' as a value yet",
                ci.short
            ));
        }
        let mut p_modes = Vec::new();
        let mut p_tys = Vec::new();
        let mut p_ltys = Vec::new();
        for p in &ci.sig.params {
            let inner = self.prog.resolve_ty(&p.ty);
            let eff = match p.mode {
                Mode::View => {
                    if inner.is_copy() {
                        inner.clone()
                    } else {
                        return Err(format!(
                            "direct LLVM backend does not support view parameter of non-copy type for named cane '{}'",
                            ci.short
                        ));
                    }
                }
                Mode::Edit => {
                    return Err(format!(
                        "direct LLVM backend does not support edit parameters for named cane '{}'",
                        ci.short
                    ))
                }
                Mode::Take => inner.clone(),
            };
            let lty = self.lty(&eff)?;
            if lty == "void" {
                return Err(format!(
                    "direct LLVM backend does not support Unit parameters for named cane '{}' yet",
                    ci.short
                ));
            }
            p_modes.push(p.mode);
            p_tys.push(eff);
            p_ltys.push(lty);
        }
        let ret_ty = self.prog.resolve_ty(&ci.sig.ret);
        let ret_lty = self.lty(&ret_ty)?;
        let closure_ty = Ty::Cane(
            p_modes
                .iter()
                .copied()
                .zip(p_tys.iter().cloned())
                .collect(),
            Box::new(ret_ty.clone()),
        );
        let closure_lty = self.lty(&closure_ty)?;
        let thunk_name = format!("crips_ir_cane_thunk_{}", sanitize(canon));
        if self.types.cane_thunks.insert(canon.to_string()) {
            let target = format!("crips_{}", sanitize(canon));
            let mut sig = vec!["ptr %env".to_string()];
            for (i, lty) in p_ltys.iter().enumerate() {
                sig.push(format!("{} %p{}", lty, i));
            }
            let args = p_ltys
                .iter()
                .enumerate()
                .map(|(i, l)| format!("{} %p{}", l, i))
                .collect::<Vec<_>>()
                .join(", ");
            let mut def = String::new();
            def.push_str(&format!(
                "define internal {} @{}({}) {{\nentry:\n",
                ret_lty,
                thunk_name,
                sig.join(", ")
            ));
            if ret_lty == "void" {
                def.push_str(&format!(
                    "  call void @{}({})\n  ret void\n}}\n\n",
                    target, args
                ));
            } else {
                def.push_str(&format!(
                    "  %r = call {} @{}({})\n  ret {} %r\n}}\n\n",
                    ret_lty, target, args, ret_lty
                ));
            }
            self.types.extra_fns.push(def);
        }
        let t0 = self.fresh_tmp();
        self.ins(&format!(
            "{} = insertvalue {} zeroinitializer, ptr @{}, 0",
            t0, closure_lty, thunk_name
        ));
        let t1 = self.fresh_tmp();
        self.ins(&format!(
            "{} = insertvalue {} {}, ptr null, 1",
            t1, closure_lty, t0
        ));
        Ok(Some(Val {
            repr: t1,
            ty: closure_ty,
        }))
    }

    fn lower_lambda(
        &mut self,
        e: &Expr,
        params: &[Param],
        body: &[Expr],
    ) -> Result<Option<Val>, String> {
        let raw_ty = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(e.id)));
        let (ps, ret_ty) = match raw_ty {
            Ty::Cane(ps, r) => (ps, (*r).clone()),
            other => {
                return Err(format!(
                    "direct LLVM backend cannot lower lambda of type {}",
                    ty_display(&other)
                ))
            }
        };
        if params.len() != ps.len() {
            return Err(format!(
                "direct LLVM backend: lambda parameter count mismatch ({} vs {})",
                params.len(),
                ps.len()
            ));
        }
        let mut p_specs: Vec<(String, Ty)> = Vec::new();
        for (i, p) in params.iter().enumerate() {
            let (mode, pty_ref) = &ps[i];
            if matches!(mode, Mode::Edit) {
                return Err(
                    "direct LLVM backend does not support edit parameters in closures yet".into(),
                );
            }
            let pty = self.prog.resolve_ty(pty_ref);
            if self.lty(&pty)? == "void" {
                return Err(format!(
                    "direct LLVM backend does not support Unit parameter '{}' in closures yet",
                    p.name
                ));
            }
            p_specs.push((p.name.clone(), pty));
        }
        let ret_ty = self.prog.resolve_ty(&ret_ty);
        let _ = self.lty(&ret_ty)?;

        let mut locals: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
        let mut free_names = Vec::new();
        collect_free_names(body, &mut locals, &mut free_names);
        let mut captures: Vec<(String, Ty, Val)> = Vec::new();
        for name in free_names {
            if let Some(slot) = self.lookup_slot(&name) {
                let cty = inner_ty(&self.prog.resolve_ty(&slot.ty));
                if self.lty(&cty)? == "void" {
                    return Err(format!(
                        "direct LLVM backend does not support capturing Unit value '{}' yet",
                        name
                    ));
                }
                let lty = self.lty(&cty)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = load {}, ptr {}", tmp, lty, slot.ptr));
                let raw = Val {
                    repr: tmp,
                    ty: cty.clone(),
                };
                let cloned = self.clone_value(&raw, &cty)?;
                captures.push((name, cty, cloned));
            }
        }

        let id = self.types.fresh_id();
        let thunk_name = format!("crips_lambda_{}", id);
        let env_type = if captures.is_empty() {
            String::new()
        } else {
            let mut field_ltys = Vec::new();
            for (_, cty, _) in &captures {
                field_ltys.push(self.lty(cty)?);
            }
            let env_name = format!("%crips_env_{}", id);
            self.types
                .defs
                .push(format!("{} = type {{ {} }}\n", env_name, field_ltys.join(", ")));
            env_name
        };
        let capture_meta: Vec<(String, Ty)> = captures
            .iter()
            .map(|(n, t, _)| (n.clone(), t.clone()))
            .collect();
        let thunk_def = build_lambda_thunk(
            self.prog,
            &mut *self.strings,
            &mut *self.types,
            &thunk_name,
            &p_specs,
            &ret_ty,
            body,
            &capture_meta,
            &env_type,
        )?;
        self.types.extra_fns.push(thunk_def);

        let env_repr = if captures.is_empty() {
            "null".to_string()
        } else {
            let sz_ptr = self.fresh_tmp();
            self.ins(&format!(
                "{} = getelementptr {}, ptr null, i64 1",
                sz_ptr, env_type
            ));
            let sz = self.fresh_tmp();
            self.ins(&format!("{} = ptrtoint ptr {} to i64", sz, sz_ptr));
            let envp = self.fresh_tmp();
            self.ins(&format!("{} = call ptr @malloc(i64 {})", envp, sz));
            for (i, (_, cty, val)) in captures.iter().enumerate() {
                let lty = self.lty(cty)?;
                let fld = self.fresh_tmp();
                self.ins(&format!(
                    "{} = getelementptr inbounds {}, ptr {}, i32 0, i32 {}",
                    fld, env_type, envp, i
                ));
                self.ins(&format!("store {} {}, ptr {}", lty, val.repr, fld));
            }
            envp
        };
        let closure_ty = Ty::Cane(ps, Box::new(ret_ty));
        let closure_lty = self.lty(&closure_ty)?;
        let c0 = self.fresh_tmp();
        self.ins(&format!(
            "{} = insertvalue {} zeroinitializer, ptr @{}, 0",
            c0, closure_lty, thunk_name
        ));
        let c1 = self.fresh_tmp();
        self.ins(&format!(
            "{} = insertvalue {} {}, ptr {}, 1",
            c1, closure_lty, c0, env_repr
        ));
        Ok(Some(Val {
            repr: c1,
            ty: closure_ty,
        }))
    }

    fn clone_value(&mut self, val: &Val, ty: &Ty) -> Result<Val, String> {
        let ty = self.prog.resolve_ty(ty);
        match &ty {
            Ty::Unit
            | Ty::Bool
            | Ty::Char
            | Ty::Int(_)
            | Ty::Float(_)
            | Ty::Text
            | Ty::Cane(_, _) => Ok(Val {
                repr: val.repr.clone(),
                ty,
            }),
            Ty::View(t) | Ty::Edit(t) => self.clone_value(val, t),
            Ty::Named(canon, args) if canon == "Prelude.List" && args.len() == 1 => {
                let elem = self.prog.resolve_ty(&args[0]);
                let (list_ty, lty, key) = self.ensure_list(&elem)?;
                let v = self.coerce(val.clone(), &list_ty)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call {} @crips_ir_list_{}_clone({} {})",
                    tmp, lty, key, lty, v.repr
                ));
                Ok(Val {
                    repr: tmp,
                    ty: list_ty,
                })
            }
            Ty::Named(canon, args) if canon == "Prelude.Outcome" && args.len() == 2 => {
                let (ok_ty, err_ty) = outcome_parts(self.prog, &ty)?;
                let lty = self.lty(&ty)?;
                let tag = self.fresh_tmp();
                self.ins(&format!(
                    "{} = extractvalue {} {}, 0",
                    tag, lty, val.repr
                ));
                let ok_lty = llvm_ty_payload(self.prog, self.types, &ok_ty)?;
                let err_lty = llvm_ty_payload(self.prog, self.types, &err_ty)?;
                let ok_raw = self.fresh_tmp();
                self.ins(&format!(
                    "{} = extractvalue {} {}, 1",
                    ok_raw, lty, val.repr
                ));
                let ok_val = if matches!(
                    self.prog.resolve_ty(&ok_ty),
                    Ty::Unit | Ty::Never
                ) {
                    None
                } else {
                    Some(self.clone_value(
                        &Val {
                            repr: ok_raw,
                            ty: ok_ty.clone(),
                        },
                        &ok_ty,
                    )?)
                };
                let err_raw = self.fresh_tmp();
                self.ins(&format!(
                    "{} = extractvalue {} {}, 2",
                    err_raw, lty, val.repr
                ));
                let err_val = if matches!(
                    self.prog.resolve_ty(&err_ty),
                    Ty::Unit | Ty::Never
                ) {
                    None
                } else {
                    Some(self.clone_value(
                        &Val {
                            repr: err_raw,
                            ty: err_ty.clone(),
                        },
                        &err_ty,
                    )?)
                };
                let t0 = self.fresh_tmp();
                self.ins(&format!(
                    "{} = insertvalue {} zeroinitializer, i32 {}, 0",
                    t0, lty, tag
                ));
                let mut cur = t0;
                if let Some(v) = ok_val {
                    let t = self.fresh_tmp();
                    self.ins(&format!(
                        "{} = insertvalue {} {}, {} {}, 1",
                        t, lty, cur, ok_lty, v.repr
                    ));
                    cur = t;
                }
                if let Some(v) = err_val {
                    let t = self.fresh_tmp();
                    self.ins(&format!(
                        "{} = insertvalue {} {}, {} {}, 2",
                        t, lty, cur, err_lty, v.repr
                    ));
                    cur = t;
                }
                Ok(Val { repr: cur, ty })
            }
            Ty::Named(_, _) => {
                let (_, bp) = named_blueprint(self.prog, &ty, "clone")?;
                let lty = self.lty(&ty)?;
                match &bp.kind {
                    BlueprintKindInfo::Record(fields) => {
                        if fields.is_empty() {
                            return Ok(Val {
                                repr: val.repr.clone(),
                                ty,
                            });
                        }
                        let mut cur: Option<String> = None;
                        for (i, f) in fields.iter().enumerate() {
                            let fty = self.prog.resolve_ty(&f.ty);
                            let ta = self.fresh_tmp();
                            self.ins(&format!(
                                "{} = extractvalue {} {}, {}",
                                ta, lty, val.repr, i
                            ));
                            let cv = self.clone_value(
                                &Val {
                                    repr: ta,
                                    ty: fty.clone(),
                                },
                                &fty,
                            )?;
                            let flty = self.lty(&fty)?;
                            let tmp = self.fresh_tmp();
                            if let Some(prev) = &cur {
                                self.ins(&format!(
                                    "{} = insertvalue {} {}, {} {}, {}",
                                    tmp, lty, prev, flty, cv.repr, i
                                ));
                            } else {
                                self.ins(&format!(
                                    "{} = insertvalue {} zeroinitializer, {} {}, {}",
                                    tmp, lty, flty, cv.repr, i
                                ));
                            }
                            cur = Some(tmp);
                        }
                        Ok(Val {
                            repr: cur.unwrap(),
                            ty,
                        })
                    }
                    BlueprintKindInfo::Choice(cases) => {
                        let tag = self.fresh_tmp();
                        self.ins(&format!(
                            "{} = extractvalue {} {}, 0",
                            tag, lty, val.repr
                        ));
                        let t0 = self.fresh_tmp();
                        self.ins(&format!(
                            "{} = insertvalue {} zeroinitializer, i32 {}, 0",
                            t0, lty, tag
                        ));
                        let mut cur = t0;
                        let mut slot = 1usize;
                        for c in cases {
                            for f in &c.fields {
                                let fty = self.prog.resolve_ty(&f.ty);
                                let ta = self.fresh_tmp();
                                self.ins(&format!(
                                    "{} = extractvalue {} {}, {}",
                                    ta, lty, val.repr, slot
                                ));
                                let cv = self.clone_value(
                                    &Val {
                                        repr: ta,
                                        ty: fty.clone(),
                                    },
                                    &fty,
                                )?;
                                let flty = self.lty(&fty)?;
                                let tmp = self.fresh_tmp();
                                self.ins(&format!(
                                    "{} = insertvalue {} {}, {} {}, {}",
                                    tmp, lty, cur, flty, cv.repr, slot
                                ));
                                cur = tmp;
                                slot += 1;
                            }
                        }
                        Ok(Val { repr: cur, ty })
                    }
                }
            }
            other => Err(format!(
                "direct LLVM backend cannot clone value of type {} yet",
                ty_display(other)
            )),
        }
    }

    fn fresh_tmp(&mut self) -> String {
        self.tmp += 1;
        format!("%t{}", self.tmp)
    }

    fn fresh_label(&mut self, tag: &str) -> String {
        self.lbl += 1;
        format!("{}_{}", tag, self.lbl)
    }

    fn alloc_alloca(&mut self, ty: &Ty) -> Result<String, String> {
        let _ = self.lty(ty)?;
        self.tmp += 1;
        Ok(format!("%a{}", self.tmp))
    }

    fn emit_inst(&mut self, line: &str) {
        if self.terminated {
            let l = self.fresh_label("dead");
            self.body.push_str(&format!("{}:\n", l));
            self.cur_label = l;
            self.terminated = false;
        }
        self.body.push_str("  ");
        self.body.push_str(line);
        self.body.push('\n');
    }

    fn emit_term(&mut self, line: &str) {
        if self.terminated {
            let l = self.fresh_label("dead");
            self.body.push_str(&format!("{}:\n", l));
            self.cur_label = l;
            self.terminated = false;
        }
        self.body.push_str("  ");
        self.body.push_str(line);
        self.body.push('\n');
        self.terminated = true;
    }

    fn emit_label(&mut self, label: &str) {
        self.body.push_str(&format!("{}:\n", label));
        self.cur_label = label.to_string();
        self.terminated = false;
    }

    fn lower_block(&mut self, body: &[Expr]) -> Result<Option<Val>, String> {
        self.vars.push(HashMap::new());
        let mut last = None;
        for (i, e) in body.iter().enumerate() {
            let v = self.lower_expr(e)?;
            if i + 1 == body.len() {
                last = v;
            }
        }
        self.vars.pop();
        Ok(last)
    }

    fn lookup_slot(&self, name: &str) -> Option<Slot> {
        for scope in self.vars.iter().rev() {
            if let Some(s) = scope.get(name) {
                return Some(s.clone());
            }
        }
        None
    }

    fn coerce(&mut self, v: Val, target: &Ty) -> Result<Val, String> {
        let target = self.prog.resolve_ty(target);
        let src = self.prog.resolve_ty(&v.ty);
        if src == target {
            return Ok(Val { repr: v.repr, ty: target });
        }
        match (&src, &target) {
            (Ty::Int(s), Ty::Int(t)) => {
                let s_ty = llvm_int_ty(*s);
                let t_ty = llvm_int_ty(*t);
                if s_ty == t_ty {
                    return Ok(Val { repr: v.repr, ty: target });
                }
                let dst = self.fresh_tmp();
                let op = if s.bits() > t.bits() {
                    "trunc"
                } else if s.signed() {
                    "sext"
                } else {
                    "zext"
                };
                self.emit_inst(&format!(
                    "{} = {} {} {} to {}",
                    dst, op, s_ty, v.repr, t_ty
                ));
                Ok(Val { repr: dst, ty: target })
            }
            (Ty::Unit | Ty::Never, Ty::Unit) => Ok(Val { repr: String::new(), ty: Ty::Unit }),
            (Ty::Float(s), Ty::Float(t)) => {
                if s == t {
                    return Ok(Val { repr: v.repr, ty: target });
                }
                let s_ty = llvm_float_ty(*s);
                let t_ty = llvm_float_ty(*t);
                let dst = self.fresh_tmp();
                let op = if s == &FloatWidth::F32 && t == &FloatWidth::F64 {
                    "fpext"
                } else {
                    "fptrunc"
                };
                self.emit_inst(&format!(
                    "{} = {} {} {} to {}",
                    dst, op, s_ty, v.repr, t_ty
                ));
                Ok(Val { repr: dst, ty: target })
            }
            (Ty::Int(s), Ty::Float(t)) => {
                let s_ty = llvm_int_ty(*s);
                let t_ty = llvm_float_ty(*t);
                let op = if s.signed() { "sitofp" } else { "uitofp" };
                let dst = self.fresh_tmp();
                self.emit_inst(&format!("{} = {} {} {} to {}", dst, op, s_ty, v.repr, t_ty));
                Ok(Val { repr: dst, ty: target })
            }
            (Ty::Char, Ty::Float(t)) => {
                let t_ty = llvm_float_ty(*t);
                let dst = self.fresh_tmp();
                self.emit_inst(&format!("{} = uitofp i32 {} to {}", dst, v.repr, t_ty));
                Ok(Val { repr: dst, ty: target })
            }
            (Ty::View(a), _) | (Ty::Edit(a), _) => {
                self.coerce(Val { repr: v.repr, ty: (**a).clone() }, &target)
            }
            _ => Err(format!(
                "cannot coerce {} to {} in direct LLVM backend",
                ty_display(&src),
                ty_display(&target)
            )),
        }
    }

    fn lower_expr(&mut self, e: &Expr) -> Result<Option<Val>, String> {
        match &e.kind {
            ExprKind::Unit => Ok(None),
            ExprKind::Bool(b) => Ok(Some(Val {
                repr: if *b { "true".into() } else { "false".into() },
                ty: Ty::Bool,
            })),
            ExprKind::Char(c) => Ok(Some(Val {
                repr: format!("{}", *c as u32),
                ty: Ty::Char,
            })),
            ExprKind::Float(v, suffix) => {
                let ety = self.prog.resolve_ty(&self.prog.expr_type(e.id));
                let w = match &ety {
                    Ty::Float(w) => *w,
                    _ => match suffix.as_deref() {
                        Some("f32") => FloatWidth::F32,
                        _ => FloatWidth::F64,
                    },
                };
                let repr = float_lit_repr(*v, w)?;
                Ok(Some(Val {
                    repr,
                    ty: Ty::Float(w),
                }))
            }
            ExprKind::Int(v, _) => {
                let ety = self.prog.resolve_ty(&self.prog.expr_type(e.id));
                let w = match &ety {
                    Ty::Int(w) => *w,
                    _ => IntWidth::I64,
                };
                let repr = int_lit_repr(*v, w);
                Ok(Some(Val {
                    repr,
                    ty: Ty::Int(w),
                }))
            }
            ExprKind::Text(s) => {
                let g = self.strings.intern_text(s);
                let tmp = self.fresh_tmp();
                self.emit_inst(&format!("{} = load %crips_str, ptr @{}", tmp, g));
                Ok(Some(Val { repr: tmp, ty: Ty::Text }))
            }
            ExprKind::Var(name) => self.lower_var(e, name),
            ExprKind::Let { mutable, name, ty, value } => {
                let vty = if ty.is_some() {
                    self.prog
                        .let_decl_ty
                        .get(&e.id)
                        .cloned()
                        .unwrap_or_else(|| self.prog.expr_type(value.id))
                } else {
                    self.prog.expr_type(value.id)
                };
                let vty = self.prog.resolve_ty(&vty);
                let val = self
                    .lower_expr(value)?
                    .ok_or_else(|| format!("let '{}' initializer has no value", name))?;
                let val = self.coerce(val, &vty)?;
                let lty = self.lty(&vty)?;
                let a = self.alloc_alloca(&vty)?;
                self.entry_allocas
                    .push_str(&format!("  {} = alloca {}\n", a, lty));
                self.ins(&format!("store {} {}, ptr {}", lty, val.repr, a));
                self.vars.last_mut().unwrap().insert(
                    name.clone(),
                    Slot {
                        ptr: a,
                        ty: vty,
                        mutable: *mutable,
                    },
                );
                Ok(None)
            }
            ExprKind::Put { object, field, value } => {
                let slot = self
                    .lookup_slot(object)
                    .ok_or_else(|| format!("put! target '{}' not found", object))?;
                if !slot.mutable {
                    return Err(format!("put! target '{}' is not mutable", object));
                }
                if let Some(fname) = field {
                    let (canon, bp, fields) =
                        record_blueprint(self.prog, &slot.ty, "put!")?;
                    let idx = fields
                        .iter()
                        .position(|f| &f.name == fname)
                        .ok_or_else(|| {
                            format!(
                                "direct LLVM backend: blueprint '{}' has no field '{}'",
                                bp.short, fname
                            )
                        })?;
                    let fty = self.prog.resolve_ty(&fields[idx].ty);
                    let val = self
                        .lower_expr(value)?
                        .ok_or_else(|| "put! value has no value".to_string())?;
                    let val = self.coerce(val, &fty)?;
                    let obj_ty = Ty::Named(canon, vec![]);
                    let obj_lty = self.lty(&obj_ty)?;
                    let flty = self.lty(&fty)?;
                    let fptr = self.fresh_tmp();
                    self.ins(&format!(
                        "{} = getelementptr inbounds {}, ptr {}, i32 0, i32 {}",
                        fptr, obj_lty, slot.ptr, idx
                    ));
                    self.ins(&format!("store {} {}, ptr {}", flty, val.repr, fptr));
                    return Ok(None);
                }
                let val = self
                    .lower_expr(value)?
                    .ok_or_else(|| "put! value has no value".to_string())?;
                let val = self.coerce(val, &slot.ty)?;
                let lty = self.lty(&slot.ty)?;
                self.ins(&format!("store {} {}, ptr {}", lty, val.repr, slot.ptr));
                Ok(None)
            }
            ExprKind::Get { object, field } => self.lower_get(e, object, field),
            ExprKind::If { cond, then_branch, else_branch } => {
                self.lower_if(e, cond, then_branch, else_branch)
            }
            ExprKind::Match { scrutinee, arms } => self.lower_match(e, scrutinee, arms),
            ExprKind::Do(body) | ExprKind::Unsafe(body) => self.lower_block(body),
            ExprKind::While { cond, body } => self.lower_while(cond, body),
            ExprKind::Loop { body } => self.lower_loop(e, body),
            ExprKind::For { pattern, iter, body } => self.lower_for(pattern, iter, body),
            ExprKind::Break(v) => {
                let ctx = self
                    .loops
                    .last()
                    .cloned()
                    .ok_or_else(|| "break outside loop".to_string())?;
                if let Some(v) = v {
                    if let Some(a) = &ctx.result_alloca {
                        let val = self
                            .lower_expr(v)?
                            .ok_or_else(|| "break value has no value".to_string())?;
                        let val = self.coerce(val, &ctx.result_ty)?;
                        let lty = self.lty(&ctx.result_ty)?;
                        self.ins(&format!("store {} {}, ptr {}", lty, val.repr, a));
                    } else {
                        let _ = self.lower_expr(v)?;
                    }
                }
                self.emit_term(&format!("br label %{}", ctx.break_label));
                Ok(None)
            }
            ExprKind::Continue => {
                let ctx = self
                    .loops
                    .last()
                    .cloned()
                    .ok_or_else(|| "continue outside loop".to_string())?;
                self.emit_term(&format!("br label %{}", ctx.continue_label));
                Ok(None)
            }
            ExprKind::Return(v) => {
                let rty = self.ret_ty.clone();
                let lret = self.lty(&rty)?;
                match v {
                    Some(v) => {
                        let val = self
                            .lower_expr(v)?
                            .ok_or_else(|| "return value has no value".to_string())?;
                        let val = self.coerce(val, &rty)?;
                        self.emit_term(&format!("ret {} {}", lret, val.repr));
                    }
                    None => {
                        if lret == "void" {
                            self.emit_term("ret void");
                        } else {
                            return Err("return without value in non-void cane".into());
                        }
                    }
                }
                Ok(None)
            }
            ExprKind::Lambda { params, body, .. } => self.lower_lambda(e, params, body),
            ExprKind::Try(inner) => self.lower_try(inner),
            ExprKind::Call(callee, args) => self.lower_call(e, callee, args),
            other => Err(format!(
                "direct LLVM backend does not support expression {:?} yet",
                std::mem::discriminant(other)
            )),
        }
    }

    fn ins(&mut self, line: &str) {
        self.emit_inst(line);
    }

    fn lower_var(&mut self, e: &Expr, name: &str) -> Result<Option<Val>, String> {
        match self.prog.resolved.get(&e.id).cloned() {
            Some(Resolve::Const { canon }) => {
                let ci = self
                    .prog
                    .consts
                    .get(&canon)
                    .cloned()
                    .ok_or_else(|| format!("unknown const '{}'", canon))?;
                let ty = self.prog.resolve_ty(&ci.ty);
                let w = match &ty {
                    Ty::Int(w) => Some(*w),
                    _ => None,
                };
                match &ci.value.kind {
                    ExprKind::Int(v, _) => {
                        let w = w.unwrap_or(IntWidth::I64);
                        Ok(Some(Val { repr: int_lit_repr(*v, w), ty: Ty::Int(w) }))
                    }
                    ExprKind::Bool(b) => Ok(Some(Val {
                        repr: if *b { "true".into() } else { "false".into() },
                        ty: Ty::Bool,
                    })),
                    ExprKind::Float(v, suffix) => {
                        let fw = match &ty {
                            Ty::Float(w) => *w,
                            _ => match suffix.as_deref() {
                                Some("f32") => FloatWidth::F32,
                                _ => FloatWidth::F64,
                            },
                        };
                        Ok(Some(Val {
                            repr: float_lit_repr(*v, fw)?,
                            ty: Ty::Float(fw),
                        }))
                    }
                    ExprKind::Char(c) => Ok(Some(Val {
                        repr: format!("{}", *c as u32),
                        ty: Ty::Char,
                    })),
                    ExprKind::Text(s) => {
                        let g = self.strings.intern_text(s);
                        let tmp = self.fresh_tmp();
                        self.ins(&format!("{} = load %crips_str, ptr @{}", tmp, g));
                        Ok(Some(Val { repr: tmp, ty: Ty::Text }))
                    }
                    _ => Err(format!(
                        "direct LLVM backend only inlines literal consts (const '{}')",
                        canon
                    )),
                }
            }
            Some(Resolve::Cane { canon }) => self.make_named_cane_closure(e, &canon),
            Some(Resolve::Constructor { blueprint, case, tag }) => {
                let hint = self.prog.resolve_ty(&self.prog.expr_type(e.id));
                self.lower_constructor(&[], &blueprint, &case, tag, &hint)
            }
            Some(Resolve::Local { .. }) | None => {
                let slot = self
                    .lookup_slot(name)
                    .ok_or_else(|| format!("unknown local variable '{}'", name))?;
                let lty = self.lty(&slot.ty)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = load {}, ptr {}", tmp, lty, slot.ptr));
                Ok(Some(Val { repr: tmp, ty: slot.ty }))
            }
            Some(other) => Err(format!(
                "direct LLVM backend cannot use variable '{}' resolved as {:?}",
                name, other
            )),
        }
    }

    fn lower_get(
        &mut self,
        _e: &Expr,
        object: &Expr,
        field: &str,
    ) -> Result<Option<Val>, String> {
        let obj = self
            .lower_expr(object)?
            .ok_or_else(|| "field access object has no value".to_string())?;
        let (canon, bp, fields) = record_blueprint(self.prog, &obj.ty, "get")?;
        let idx = fields
            .iter()
            .position(|f| &f.name == field)
            .ok_or_else(|| {
                format!(
                    "direct LLVM backend: blueprint '{}' has no field '{}'",
                    bp.short, field
                )
            })?;
        let fty = self.prog.resolve_ty(&fields[idx].ty);
        let obj_ty = Ty::Named(canon, vec![]);
        let obj_lty = self.lty(&obj_ty)?;
        let tmp = self.fresh_tmp();
        self.ins(&format!(
            "{} = extractvalue {} {}, {}",
            tmp, obj_lty, obj.repr, idx
        ));
        Ok(Some(Val { repr: tmp, ty: fty }))
    }

    fn lower_try(&mut self, inner: &Expr) -> Result<Option<Val>, String> {
        let inner_val = self
            .lower_expr(inner)?
            .ok_or_else(|| "? expects an Outcome value".to_string())?;
        let inner_ty = self.prog.resolve_ty(&inner_val.ty);
        let (ok_ty, err_ty) = outcome_parts(self.prog, &inner_ty)?;
        let ret_ty = self.prog.resolve_ty(&self.ret_ty);
        let (_, ret_err_ty) = outcome_parts(self.prog, &ret_ty)
            .map_err(|_| "? requires enclosing cane returning Outcome".to_string())?;
        let expected_err = self.prog.resolve_ty(&ret_err_ty);
        let in_lty = self.lty(&inner_ty)?;
        let ret_lty = self.lty(&ret_ty)?;
        let tag = self.fresh_tmp();
        self.ins(&format!(
            "{} = extractvalue {} {}, 0",
            tag, in_lty, inner_val.repr
        ));
        let is_err = self.fresh_tmp();
        self.ins(&format!("{} = icmp eq i32 {}, 1", is_err, tag));
        let err_l = self.fresh_label("try_err");
        let ok_l = self.fresh_label("try_ok");
        self.emit_term(&format!(
            "br i1 {}, label %{}, label %{}",
            is_err, err_l, ok_l
        ));
        self.emit_label(&err_l);
        let err_tmp = self.fresh_tmp();
        self.ins(&format!(
            "{} = extractvalue {} {}, 2",
            err_tmp, in_lty, inner_val.repr
        ));
        let err_val = Val {
            repr: err_tmp,
            ty: err_ty.clone(),
        };
        let err_ty_r = self.prog.resolve_ty(&err_ty);
        let converted = if err_ty_r == expected_err {
            err_val
        } else if err_ty_r == Ty::Text
            && matches!(&expected_err, Ty::Named(c, a) if c == "Prelude.Problem" && a.is_empty())
        {
            let list_ty = Ty::Named("Prelude.List".into(), vec![Ty::Text]);
            let list_lty = self.lty(&list_ty)?;
            let ctx = self.empty_list_value(&list_ty, &list_lty)?;
            let code = self.text_lit_value("error")?;
            self.build_problem_val(code, err_val, ctx)?
        } else {
            return Err(format!(
                "direct LLVM backend ? cannot convert error {} into {}",
                ty_display(&err_ty),
                ty_display(&expected_err)
            ));
        };
        let out_err = self.build_outcome_val(&ret_ty, false, Some(converted))?;
        self.emit_term(&format!("ret {} {}", ret_lty, out_err.repr));
        self.emit_label(&ok_l);
        let ok_r = self.prog.resolve_ty(&ok_ty);
        if matches!(ok_r, Ty::Unit | Ty::Never) {
            return Ok(None);
        }
        let ok_tmp = self.fresh_tmp();
        self.ins(&format!(
            "{} = extractvalue {} {}, 1",
            ok_tmp, in_lty, inner_val.repr
        ));
        Ok(Some(Val {
            repr: ok_tmp,
            ty: ok_ty,
        }))
    }

    fn lower_constructor(
        &mut self,
        args: &[Expr],
        blueprint: &str,
        case: &Option<String>,
        _tag: usize,
        result_hint: &Ty,
    ) -> Result<Option<Val>, String> {
        if blueprint == "Prelude.Outcome" {
            let result_ty = self.prog.resolve_ty(result_hint);
            let (ok_ty, err_ty) = outcome_parts(self.prog, &result_ty)?;
            let case_name = case.as_deref().ok_or_else(|| {
                "direct LLVM backend: Outcome constructor missing case".to_string()
            })?;
            if args.len() != 1 {
                return Err(format!(
                    "direct LLVM backend: Outcome constructor '{}' expects 1 argument, got {}",
                    case_name,
                    args.len()
                ));
            }
            match case_name {
                "Ok" => {
                    let payload = if matches!(
                        self.prog.resolve_ty(&ok_ty),
                        Ty::Unit | Ty::Never
                    ) {
                        let _ = self.lower_expr(&args[0])?;
                        None
                    } else {
                        let v = self
                            .lower_expr(&args[0])?
                            .ok_or_else(|| "Ok payload has no value".to_string())?;
                        Some(v)
                    };
                    let val = self.build_outcome_val(&result_ty, true, payload)?;
                    return Ok(Some(val));
                }
                "Err" => {
                    let payload = if matches!(
                        self.prog.resolve_ty(&err_ty),
                        Ty::Unit | Ty::Never
                    ) {
                        let _ = self.lower_expr(&args[0])?;
                        None
                    } else {
                        let v = self
                            .lower_expr(&args[0])?
                            .ok_or_else(|| "Err payload has no value".to_string())?;
                        Some(v)
                    };
                    let val = self.build_outcome_val(&result_ty, false, payload)?;
                    return Ok(Some(val));
                }
                other => {
                    return Err(format!(
                        "direct LLVM backend: unknown Outcome case '{}'",
                        other
                    ))
                }
            }
        }
        let bp = self
            .prog
            .blueprints
            .get(blueprint)
            .cloned()
            .ok_or_else(|| format!("direct LLVM backend: unknown blueprint '{}'", blueprint))?;
        if !bp.type_params.is_empty() {
            return Err(format!(
                "direct LLVM backend does not support generic blueprint '{}' yet",
                bp.short
            ));
        }
        let (fields, payload_indices, tag_entry): (
            Vec<FieldInfo>,
            Vec<usize>,
            Option<u32>,
        ) = match (case, &bp.kind) {
            (None, BlueprintKindInfo::Record(fs)) => {
                (fs.clone(), (0..fs.len()).collect(), None)
            }
            (Some(cname), BlueprintKindInfo::Choice(cases)) => {
                let mut base = 1usize;
                let mut found = None;
                for c in cases {
                    if &c.name == cname {
                        found = Some((c.clone(), base));
                        break;
                    }
                    base += c.fields.len();
                }
                let (c, base) = match found {
                    Some(x) => x,
                    None => {
                        return Err(format!(
                            "direct LLVM backend: choice blueprint '{}' has no case '{}'",
                            bp.short, cname
                        ))
                    }
                };
                let indices = (0..c.fields.len()).map(|i| base + i).collect();
                (c.fields.clone(), indices, Some(c.tag as u32))
            }
            _ => {
                return Err(format!(
                    "direct LLVM backend: constructor for blueprint '{}' does not match blueprint kind",
                    bp.short
                ))
            }
        };
        if args.len() != fields.len() {
            return Err(format!(
                "direct LLVM backend: constructor '{}' expects {} argument(s), got {}",
                bp.short,
                fields.len(),
                args.len()
            ));
        }
        let mut vals = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let fty = self.prog.resolve_ty(&fields[i].ty);
            let v = self
                .lower_expr(a)?
                .ok_or_else(|| format!("constructor argument {} has no value", i))?;
            let v = self.coerce(v, &fty)?;
            vals.push((v, fty, payload_indices[i]));
        }
        let result_ty = Ty::Named(blueprint.to_string(), vec![]);
        let lty = self.lty(&result_ty)?;
        let mut cur: Option<String> = None;
        if let Some(tag) = tag_entry {
            let t = self.fresh_tmp();
            self.ins(&format!(
                "{} = insertvalue {} zeroinitializer, i32 {}, 0",
                t, lty, tag
            ));
            cur = Some(t);
        } else if vals.is_empty() {
            let t = self.fresh_tmp();
            self.ins(&format!(
                "{} = insertvalue {} zeroinitializer, i8 0, 0",
                t, lty
            ));
            cur = Some(t);
        }
        for (v, fty, idx) in vals {
            let flty = self.lty(&fty)?;
            let t = self.fresh_tmp();
            if let Some(prev) = &cur {
                self.ins(&format!(
                    "{} = insertvalue {} {}, {} {}, {}",
                    t, lty, prev, flty, v.repr, idx
                ));
            } else {
                self.ins(&format!(
                    "{} = insertvalue {} zeroinitializer, {} {}, {}",
                    t, lty, flty, v.repr, idx
                ));
            }
            cur = Some(t);
        }
        let repr = cur.ok_or_else(|| {
            format!(
                "direct LLVM backend: constructor for '{}' produced no value",
                bp.short
            )
        })?;
        Ok(Some(Val {
            repr,
            ty: result_ty,
        }))
    }

    fn lower_if(
        &mut self,
        e: &Expr,
        cond: &Expr,
        then_branch: &Expr,
        else_branch: &Expr,
    ) -> Result<Option<Val>, String> {
        let c = self
            .lower_expr(cond)?
            .ok_or_else(|| "if condition has no value".to_string())?;
        let c = self.coerce(c, &Ty::Bool)?;
        let then_l = self.fresh_label("then");
        let else_l = self.fresh_label("else");
        let merge_l = self.fresh_label("merge");
        self.emit_term(&format!(
            "br i1 {}, label %{}, label %{}",
            c.repr, then_l, else_l
        ));
        let rty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
        let rllvm = self.lty(&rty)?;

        self.emit_label(&then_l);
        let tv = self.lower_expr(then_branch)?;
        let then_term = self.terminated;
        let then_end = self.cur_label.clone();
        if !then_term {
            self.emit_term(&format!("br label %{}", merge_l));
        }

        self.emit_label(&else_l);
        let ev = self.lower_expr(else_branch)?;
        let else_term = self.terminated;
        let else_end = self.cur_label.clone();
        if !else_term {
            self.emit_term(&format!("br label %{}", merge_l));
        }

        if then_term && else_term {
            self.emit_label(&merge_l);
            self.emit_term("unreachable");
            return Ok(None);
        }

        self.emit_label(&merge_l);
        if rllvm == "void" {
            return Ok(None);
        }
        let mut incoming: Vec<(Val, String)> = Vec::new();
        if !then_term {
            let v = tv.ok_or_else(|| "then branch produced no value".to_string())?;
            let v = self.coerce(v, &rty)?;
            incoming.push((v, then_end));
        }
        if !else_term {
            let v = ev.ok_or_else(|| "else branch produced no value".to_string())?;
            let v = self.coerce(v, &rty)?;
            incoming.push((v, else_end));
        }
        if incoming.is_empty() {
            return Err("if expression has no value-producing branch".into());
        }
        if incoming.len() == 1 {
            let v = incoming.remove(0).0;
            return Ok(Some(v));
        }
        let tmp = self.fresh_tmp();
        let parts: Vec<String> = incoming
            .iter()
            .map(|(v, l)| format!("[ {}, %{} ]", v.repr, l))
            .collect();
        self.ins(&format!(
            "{} = phi {} {}",
            tmp,
            rllvm,
            parts.join(", ")
        ));
        Ok(Some(Val { repr: tmp, ty: rty }))
    }

    fn bind_pattern_var(&mut self, name: &str, val: &Val) -> Result<(), String> {
        let existing = self.vars.last().and_then(|s| s.get(name).cloned());
        if let Some(slot) = existing {
            if self.prog.resolve_ty(&slot.ty) != self.prog.resolve_ty(&val.ty) {
                return Err(format!(
                    "direct LLVM backend: pattern binding '{}' has inconsistent types",
                    name
                ));
            }
            let lty = self.lty(&slot.ty)?;
            self.ins(&format!("store {} {}, ptr {}", lty, val.repr, slot.ptr));
            return Ok(());
        }
        let ty = self.prog.resolve_ty(&val.ty);
        let lty = self.lty(&ty)?;
        let a = self.alloc_alloca(&ty)?;
        self.entry_allocas
            .push_str(&format!("  {} = alloca {}\n", a, lty));
        self.ins(&format!("store {} {}, ptr {}", lty, val.repr, a));
        self.vars.last_mut().unwrap().insert(
            name.to_string(),
            Slot {
                ptr: a,
                ty,
                mutable: false,
            },
        );
        Ok(())
    }

    fn emit_pattern_match(
        &mut self,
        pat: &Pattern,
        val: &Val,
        ok_l: &str,
        fail_l: &str,
    ) -> Result<(), String> {
        let ty = self.prog.resolve_ty(&val.ty);
        match pat {
            Pattern::Wild(_) => {
                self.emit_term(&format!("br label %{}", ok_l));
                Ok(())
            }
            Pattern::Var(name, _) => {
                self.bind_pattern_var(name, val)?;
                self.emit_term(&format!("br label %{}", ok_l));
                Ok(())
            }
            Pattern::Bool(b, _) => {
                if ty != Ty::Bool {
                    return Err(format!(
                        "boolean pattern cannot match {} in direct LLVM backend",
                        ty_display(&ty)
                    ));
                }
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = icmp eq i1 {}, {}",
                    tmp,
                    val.repr,
                    if *b { "true" } else { "false" }
                ));
                self.emit_term(&format!(
                    "br i1 {}, label %{}, label %{}",
                    tmp, ok_l, fail_l
                ));
                Ok(())
            }
            Pattern::Int(v, _) => match &ty {
                Ty::Int(w) => {
                    let t = llvm_int_ty(*w);
                    let tmp = self.fresh_tmp();
                    self.ins(&format!(
                        "{} = icmp eq {} {}, {}",
                        tmp,
                        t,
                        val.repr,
                        int_lit_repr(*v, *w)
                    ));
                    self.emit_term(&format!(
                        "br i1 {}, label %{}, label %{}",
                        tmp, ok_l, fail_l
                    ));
                    Ok(())
                }
                other => Err(format!(
                    "integer pattern cannot match {} in direct LLVM backend",
                    ty_display(other)
                )),
            },
            Pattern::Char(c, _) => {
                if ty != Ty::Char {
                    return Err(format!(
                        "character pattern cannot match {} in direct LLVM backend",
                        ty_display(&ty)
                    ));
                }
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = icmp eq i32 {}, {}",
                    tmp, val.repr, *c as u32
                ));
                self.emit_term(&format!(
                    "br i1 {}, label %{}, label %{}",
                    tmp, ok_l, fail_l
                ));
                Ok(())
            }
            Pattern::Text(s, _) => {
                if ty != Ty::Text {
                    return Err(format!(
                        "text pattern cannot match {} in direct LLVM backend",
                        ty_display(&ty)
                    ));
                }
                let g = self.strings.intern_text(s);
                let lit = self.fresh_tmp();
                self.ins(&format!("{} = load %crips_str, ptr @{}", lit, g));
                let cmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call i32 @crips_ir_text_cmp(%crips_str {}, %crips_str {})",
                    cmp, val.repr, lit
                ));
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = icmp eq i32 {}, 0", tmp, cmp));
                self.emit_term(&format!(
                    "br i1 {}, label %{}, label %{}",
                    tmp, ok_l, fail_l
                ));
                Ok(())
            }
            Pattern::Or(alts, _) => {
                if alts.is_empty() {
                    self.emit_term(&format!("br label %{}", fail_l));
                    return Ok(());
                }
                let last = alts.len() - 1;
                for (i, a) in alts.iter().enumerate() {
                    if i == last {
                        self.emit_pattern_match(a, val, ok_l, fail_l)?;
                    } else {
                        let next_l = self.fresh_label("pat_or_next");
                        self.emit_pattern_match(a, val, ok_l, &next_l)?;
                        self.emit_label(&next_l);
                    }
                }
                Ok(())
            }
            Pattern::Ctor(name, subpats, _) => {
                self.emit_ctor_pattern(name, subpats, val, &ty, ok_l, fail_l)
            }
        }
    }

    fn emit_subpatterns(
        &mut self,
        pats: &[Pattern],
        vals: &[Val],
        ok_l: &str,
        fail_l: &str,
    ) -> Result<(), String> {
        if pats.is_empty() {
            self.emit_term(&format!("br label %{}", ok_l));
            return Ok(());
        }
        let last = pats.len() - 1;
        for (i, p) in pats.iter().enumerate() {
            if i == last {
                self.emit_pattern_match(p, &vals[i], ok_l, fail_l)?;
            } else {
                let next_l = self.fresh_label("pat_field");
                self.emit_pattern_match(p, &vals[i], &next_l, fail_l)?;
                self.emit_label(&next_l);
            }
        }
        Ok(())
    }

    fn emit_ctor_pattern(
        &mut self,
        name: &str,
        subpats: &[Pattern],
        val: &Val,
        ty: &Ty,
        ok_l: &str,
        fail_l: &str,
    ) -> Result<(), String> {
        let ci = self
            .prog
            .constructors
            .get(name)
            .cloned()
            .ok_or_else(|| format!("direct LLVM backend: unknown pattern constructor '{}'", name))?;
        let ty_r = inner_ty(&self.prog.resolve_ty(ty));
        if let Ty::Named(canon, _) = &ty_r {
            if canon == "Prelude.Outcome" {
                if ci.bp_canon != "Prelude.Outcome" {
                    return Err(format!(
                        "direct LLVM backend: pattern constructor '{}' does not match {}",
                        name,
                        ty_display(&ty_r)
                    ));
                }
                let (ok_ty, err_ty) = outcome_parts(self.prog, &ty_r)?;
                let case_name = ci.case.as_deref().ok_or_else(|| {
                    "direct LLVM backend: Outcome pattern missing case".to_string()
                })?;
                let (field_ty, field_idx, tag) = match case_name {
                    "Ok" => (ok_ty, 1usize, 0i32),
                    "Err" => (err_ty, 2usize, 1i32),
                    other => {
                        return Err(format!(
                            "direct LLVM backend: unknown Outcome case '{}'",
                            other
                        ))
                    }
                };
                if subpats.len() != 1 {
                    return Err(format!(
                        "direct LLVM backend: Outcome pattern '{}' expects 1 field, got {}",
                        case_name,
                        subpats.len()
                    ));
                }
                let struct_lty = self.lty(&ty_r)?;
                let tag_tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = extractvalue {} {}, 0",
                    tag_tmp, struct_lty, val.repr
                ));
                let match_tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = icmp eq i32 {}, {}",
                    match_tmp, tag_tmp, tag
                ));
                let payload_l = self.fresh_label("pat_case");
                self.emit_term(&format!(
                    "br i1 {}, label %{}, label %{}",
                    match_tmp, payload_l, fail_l
                ));
                self.emit_label(&payload_l);
                let ftmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = extractvalue {} {}, {}",
                    ftmp, struct_lty, val.repr, field_idx
                ));
                let fval = Val {
                    repr: ftmp,
                    ty: field_ty,
                };
                return self.emit_subpatterns(subpats, &[fval], ok_l, fail_l);
            }
        }
        let (canon, bp) = named_blueprint(self.prog, ty, "pattern")?;
        if canon != ci.bp_canon {
            return Err(format!(
                "direct LLVM backend: pattern constructor '{}' does not match {}",
                name,
                ty_display(ty)
            ));
        }
        let struct_lty = self.lty(ty)?;
        match (&ci.case, &bp.kind) {
            (None, BlueprintKindInfo::Record(fields)) => {
                if subpats.len() != fields.len() {
                    return Err(format!(
                        "direct LLVM backend: record pattern '{}' expects {} field(s), got {}",
                        name,
                        fields.len(),
                        subpats.len()
                    ));
                }
                if subpats.is_empty() {
                    self.emit_term(&format!("br label %{}", ok_l));
                    return Ok(());
                }
                let mut fvals = Vec::new();
                for (i, f) in fields.iter().enumerate() {
                    let fty = self.prog.resolve_ty(&f.ty);
                    let tmp = self.fresh_tmp();
                    self.ins(&format!(
                        "{} = extractvalue {} {}, {}",
                        tmp, struct_lty, val.repr, i
                    ));
                    fvals.push(Val { repr: tmp, ty: fty });
                }
                self.emit_subpatterns(subpats, &fvals, ok_l, fail_l)
            }
            (Some(cname), BlueprintKindInfo::Choice(cases)) => {
                let found = cases
                    .iter()
                    .enumerate()
                    .find(|(_, c)| &c.name == cname)
                    .map(|(i, c)| (i, c.clone()));
                let (case_idx, c) = match found {
                    Some(x) => x,
                    None => {
                        return Err(format!(
                            "direct LLVM backend: choice blueprint '{}' has no case '{}'",
                            bp.short, cname
                        ))
                    }
                };
                if subpats.len() != c.fields.len() {
                    return Err(format!(
                        "direct LLVM backend: choice pattern '{}' expects {} field(s), got {}",
                        cname,
                        c.fields.len(),
                        subpats.len()
                    ));
                }
                let tag_tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = extractvalue {} {}, 0",
                    tag_tmp, struct_lty, val.repr
                ));
                let match_tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = icmp eq i32 {}, {}",
                    match_tmp, tag_tmp, c.tag
                ));
                if subpats.is_empty() {
                    self.emit_term(&format!(
                        "br i1 {}, label %{}, label %{}",
                        match_tmp, ok_l, fail_l
                    ));
                    return Ok(());
                }
                let payload_l = self.fresh_label("pat_case");
                self.emit_term(&format!(
                    "br i1 {}, label %{}, label %{}",
                    match_tmp, payload_l, fail_l
                ));
                self.emit_label(&payload_l);
                let mut base = 1usize;
                for earlier in cases.iter().take(case_idx) {
                    base += earlier.fields.len();
                }
                let mut fvals = Vec::new();
                for (j, f) in c.fields.iter().enumerate() {
                    let fty = self.prog.resolve_ty(&f.ty);
                    let tmp = self.fresh_tmp();
                    self.ins(&format!(
                        "{} = extractvalue {} {}, {}",
                        tmp,
                        struct_lty,
                        val.repr,
                        base + j
                    ));
                    fvals.push(Val { repr: tmp, ty: fty });
                }
                self.emit_subpatterns(subpats, &fvals, ok_l, fail_l)
            }
            _ => Err(format!(
                "direct LLVM backend: pattern constructor '{}' does not match blueprint '{}'",
                name, bp.short
            )),
        }
    }

    fn lower_match(
        &mut self,
        e: &Expr,
        scrutinee: &Expr,
        arms: &[MatchArm],
    ) -> Result<Option<Val>, String> {
        let raw = self
            .lower_expr(scrutinee)?
            .ok_or_else(|| "match scrutinee has no value".to_string())?;
        let sty = inner_ty(&self.prog.resolve_ty(&raw.ty));
        let scrut = self.coerce(raw, &sty)?;
        let rty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
        let rllvm = self.lty(&rty)?;
        let result_alloca = if rllvm == "void" {
            None
        } else {
            let a = self.alloc_alloca(&rty)?;
            self.entry_allocas
                .push_str(&format!("  {} = alloca {}\n", a, rllvm));
            Some(a)
        };
        let merge_l = self.fresh_label("match_end");
        let mut arm_l = self.fresh_label("match_arm");
        self.emit_term(&format!("br label %{}", arm_l));
        let mut live = false;
        for arm in arms {
            let next_l = self.fresh_label("match_next");
            self.emit_label(&arm_l);
            self.vars.push(HashMap::new());
            let matched_l = self.fresh_label("match_matched");
            self.emit_pattern_match(&arm.pattern, &scrut, &matched_l, &next_l)?;
            self.emit_label(&matched_l);
            if let Some(g) = &arm.guard {
                let gv = self
                    .lower_expr(g)?
                    .ok_or_else(|| "match guard has no value".to_string())?;
                let gv = self.coerce(gv, &Ty::Bool)?;
                let body_l = self.fresh_label("match_body");
                self.emit_term(&format!(
                    "br i1 {}, label %{}, label %{}",
                    gv.repr, body_l, next_l
                ));
                self.emit_label(&body_l);
            }
            let bv = self.lower_block(&arm.body)?;
            if !self.terminated {
                live = true;
                if let Some(a) = &result_alloca {
                    let v = bv.ok_or_else(|| "match arm produced no value".to_string())?;
                    let v = self.coerce(v, &rty)?;
                    let lty = self.lty(&rty)?;
                    self.ins(&format!("store {} {}, ptr {}", lty, v.repr, a));
                }
                self.emit_term(&format!("br label %{}", merge_l));
            }
            self.vars.pop();
            arm_l = next_l;
        }
        self.emit_label(&arm_l);
        self.ins("call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @crips_msg_match)");
        self.emit_term("call void @abort()\n  unreachable");
        self.emit_label(&merge_l);
        if let Some(a) = result_alloca {
            if live {
                let tmp = self.fresh_tmp();
                let lty = self.lty(&rty)?;
                self.ins(&format!("{} = load {}, ptr {}", tmp, lty, a));
                Ok(Some(Val { repr: tmp, ty: rty }))
            } else {
                self.emit_term("unreachable");
                Ok(None)
            }
        } else {
            if !live {
                self.emit_term("unreachable");
            }
            Ok(None)
        }
    }

    fn lower_while(&mut self, cond: &Expr, body: &[Expr]) -> Result<Option<Val>, String> {
        let cond_l = self.fresh_label("while_cond");
        let body_l = self.fresh_label("while_body");
        let end_l = self.fresh_label("while_end");
        self.emit_term(&format!("br label %{}", cond_l));
        self.emit_label(&cond_l);
        let c = self
            .lower_expr(cond)?
            .ok_or_else(|| "while condition has no value".to_string())?;
        let c = self.coerce(c, &Ty::Bool)?;
        self.emit_term(&format!(
            "br i1 {}, label %{}, label %{}",
            c.repr, body_l, end_l
        ));
        self.emit_label(&body_l);
        self.loops.push(LoopCtx {
            break_label: end_l.clone(),
            continue_label: cond_l.clone(),
            result_alloca: None,
            result_ty: Ty::Unit,
        });
        let _ = self.lower_block(body)?;
        self.loops.pop();
        if !self.terminated {
            self.emit_term(&format!("br label %{}", cond_l));
        }
        self.emit_label(&end_l);
        Ok(None)
    }

    fn lower_loop(&mut self, e: &Expr, body: &[Expr]) -> Result<Option<Val>, String> {
        let rty = self.prog.resolve_ty(&self.prog.expr_type(e.id));
        let rllvm = self.lty(&rty)?;
        let body_l = self.fresh_label("loop_body");
        let end_l = self.fresh_label("loop_end");
        let result_alloca = if rllvm == "void" {
            None
        } else {
            let a = self.alloc_alloca(&rty)?;
            self.entry_allocas
                .push_str(&format!("  {} = alloca {}\n", a, rllvm));
            Some(a)
        };
        self.emit_term(&format!("br label %{}", body_l));
        self.emit_label(&body_l);
        self.loops.push(LoopCtx {
            break_label: end_l.clone(),
            continue_label: body_l.clone(),
            result_alloca: result_alloca.clone(),
            result_ty: rty.clone(),
        });
        let _ = self.lower_block(body)?;
        self.loops.pop();
        if !self.terminated {
            self.emit_term(&format!("br label %{}", body_l));
        }
        self.emit_label(&end_l);
        if let Some(a) = result_alloca {
            let tmp = self.fresh_tmp();
            self.ins(&format!("{} = load {}, ptr {}", tmp, rllvm, a));
            Ok(Some(Val { repr: tmp, ty: rty }))
        } else {
            Ok(None)
        }
    }

    fn lower_for(
        &mut self,
        pattern: &Pattern,
        iter: &Expr,
        body: &[Expr],
    ) -> Result<Option<Val>, String> {
        let is_range = matches!(
            &iter.kind,
            ExprKind::Call(callee, args)
                if args.len() == 2
                    && matches!(
                        self.prog.resolved.get(&callee.id),
                        Some(Resolve::Builtin(n)) if n == "range"
                    )
        );
        if is_range {
            let range_args = match &iter.kind {
                ExprKind::Call(_, args) => args,
                _ => unreachable!(),
            };
            match pattern {
                Pattern::Wild(_) | Pattern::Var(_, _) => {}
                Pattern::Ctor(name, _, _) => {
                    return Err(format!(
                        "direct LLVM backend for-loop does not support pattern '{}' yet",
                        name
                    ))
                }
                _ => {
                    return Err(
                        "direct LLVM backend for-loop pattern must be a variable or _ yet".into(),
                    )
                }
            }
            let start_raw = self
                .lower_expr(&range_args[0])?
                .ok_or_else(|| "range start has no value".to_string())?;
            let start = self.coerce(start_raw, &Ty::i64())?;
            let end_raw = self
                .lower_expr(&range_args[1])?
                .ok_or_else(|| "range end has no value".to_string())?;
            let end = self.coerce(end_raw, &Ty::i64())?;
            let iv_ptr = self.alloc_alloca(&Ty::i64())?;
            let end_ptr = self.alloc_alloca(&Ty::i64())?;
            self.entry_allocas.push_str(&format!(
                "  {} = alloca i64\n  {} = alloca i64\n",
                iv_ptr, end_ptr
            ));
            self.ins(&format!("store i64 {}, ptr {}", start.repr, iv_ptr));
            self.ins(&format!("store i64 {}, ptr {}", end.repr, end_ptr));
            let cond_l = self.fresh_label("for_cond");
            let body_l = self.fresh_label("for_body");
            let inc_l = self.fresh_label("for_inc");
            let end_l = self.fresh_label("for_end");
            self.emit_term(&format!("br label %{}", cond_l));
            self.emit_label(&cond_l);
            let iv = self.fresh_tmp();
            let ev = self.fresh_tmp();
            let cmp = self.fresh_tmp();
            self.ins(&format!("{} = load i64, ptr {}", iv, iv_ptr));
            self.ins(&format!("{} = load i64, ptr {}", ev, end_ptr));
            self.ins(&format!("{} = icmp slt i64 {}, {}", cmp, iv, ev));
            self.emit_term(&format!(
                "br i1 {}, label %{}, label %{}",
                cmp, body_l, end_l
            ));
            self.emit_label(&body_l);
            self.vars.push(HashMap::new());
            if let Pattern::Var(name, _) = pattern {
                self.vars.last_mut().unwrap().insert(
                    name.clone(),
                    Slot {
                        ptr: iv_ptr.clone(),
                        ty: Ty::i64(),
                        mutable: false,
                    },
                );
            }
            self.loops.push(LoopCtx {
                break_label: end_l.clone(),
                continue_label: inc_l.clone(),
                result_alloca: None,
                result_ty: Ty::Unit,
            });
            let _ = self.lower_block(body)?;
            self.loops.pop();
            self.vars.pop();
            if !self.terminated {
                self.emit_term(&format!("br label %{}", inc_l));
            }
            self.emit_label(&inc_l);
            let cur = self.fresh_tmp();
            let nxt = self.fresh_tmp();
            self.ins(&format!("{} = load i64, ptr {}", cur, iv_ptr));
            self.ins(&format!("{} = add i64 {}, 1", nxt, cur));
            self.ins(&format!("store i64 {}, ptr {}", nxt, iv_ptr));
            self.emit_term(&format!("br label %{}", cond_l));
            self.emit_label(&end_l);
            return Ok(None);
        }

        let list_raw = self
            .lower_expr(iter)?
            .ok_or_else(|| "for iterable has no value".to_string())?;
        let iter_ty = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(iter.id)));
        let elem = list_elem_ty(self.prog, &iter_ty).map_err(|_| {
            "direct LLVM backend for loops only support (range a b) or List values yet".to_string()
        })?;
        let (list_ty, lty, _key) = self.ensure_list(&elem)?;
        let list_val = self.coerce(list_raw, &list_ty)?;
        let data = self.fresh_tmp();
        let len = self.fresh_tmp();
        self.ins(&format!(
            "{} = extractvalue {} {}, 0",
            data, lty, list_val.repr
        ));
        self.ins(&format!(
            "{} = extractvalue {} {}, 1",
            len, lty, list_val.repr
        ));
        let idx_ptr = self.alloc_alloca(&Ty::i64())?;
        self.entry_allocas
            .push_str(&format!("  {} = alloca i64\n", idx_ptr));
        self.ins(&format!("store i64 0, ptr {}", idx_ptr));
        let cond_l = self.fresh_label("for_list_cond");
        let body_l = self.fresh_label("for_list_body");
        let inc_l = self.fresh_label("for_list_inc");
        let end_l = self.fresh_label("for_list_end");
        let mismatch_l = self.fresh_label("for_list_pattern_fail");
        self.emit_term(&format!("br label %{}", cond_l));
        self.emit_label(&cond_l);
        let iv = self.fresh_tmp();
        let cmp = self.fresh_tmp();
        self.ins(&format!("{} = load i64, ptr {}", iv, idx_ptr));
        self.ins(&format!("{} = icmp slt i64 {}, {}", cmp, iv, len));
        self.emit_term(&format!(
            "br i1 {}, label %{}, label %{}",
            cmp, body_l, end_l
        ));
        self.emit_label(&body_l);
        self.vars.push(HashMap::new());
        let elem_lty = self.lty(&elem)?;
        let slot_ptr = self.fresh_tmp();
        self.ins(&format!(
            "{} = getelementptr {}, ptr {}, i64 {}",
            slot_ptr, elem_lty, data, iv
        ));
        let elem_tmp = self.fresh_tmp();
        self.ins(&format!(
            "{} = load {}, ptr {}",
            elem_tmp, elem_lty, slot_ptr
        ));
        let elem_val = Val {
            repr: elem_tmp,
            ty: elem.clone(),
        };
        let matched_l = self.fresh_label("for_list_matched");
        self.emit_pattern_match(pattern, &elem_val, &matched_l, &mismatch_l)?;
        self.emit_label(&matched_l);
        self.loops.push(LoopCtx {
            break_label: end_l.clone(),
            continue_label: inc_l.clone(),
            result_alloca: None,
            result_ty: Ty::Unit,
        });
        let _ = self.lower_block(body)?;
        self.loops.pop();
        self.vars.pop();
        if !self.terminated {
            self.emit_term(&format!("br label %{}", inc_l));
        }
        self.emit_label(&mismatch_l);
        self.ins("call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @crips_msg_for_pattern)");
        self.emit_term("call void @abort()\n  unreachable");
        self.emit_label(&inc_l);
        let cur_i = self.fresh_tmp();
        let nxt_i = self.fresh_tmp();
        self.ins(&format!("{} = load i64, ptr {}", cur_i, idx_ptr));
        self.ins(&format!("{} = add i64 {}, 1", nxt_i, cur_i));
        self.ins(&format!("store i64 {}, ptr {}", nxt_i, idx_ptr));
        self.emit_term(&format!("br label %{}", cond_l));
        self.emit_label(&end_l);
        Ok(None)
    }

    fn lower_call(
        &mut self,
        call: &Expr,
        callee: &Expr,
        args: &[Expr],
    ) -> Result<Option<Val>, String> {
        if let Some(Resolve::Builtin(name)) = self.prog.resolved.get(&callee.id).cloned() {
            return self.lower_builtin(call, &name, args);
        }
        if let Some(Resolve::Constructor { blueprint, case, tag }) =
            self.prog.resolved.get(&callee.id).cloned()
        {
            let hint = self.prog.resolve_ty(&self.prog.expr_type(call.id));
            return self.lower_constructor(args, &blueprint, &case, tag, &hint);
        }
        if let Some(Resolve::Cane { canon }) = self.prog.resolved.get(&callee.id).cloned() {
            let ci = self
                .prog
                .canes
                .get(&canon)
                .cloned()
                .ok_or_else(|| format!("unknown cane '{}'", canon))?;
            if !ci.type_params.is_empty() {
                return Err(format!("generic cane '{}' is unsupported", ci.short));
            }
            let fname = format!("crips_{}", sanitize(&canon));
            let mut vals = Vec::new();
            for (i, a) in args.iter().enumerate() {
                let p = ci
                    .sig
                    .params
                    .get(i)
                    .ok_or_else(|| format!("too many arguments to '{}'", ci.short))?;
                let inner = self.prog.resolve_ty(&p.ty);
                let expected = match p.mode {
                    Mode::View => {
                        if inner.is_copy() {
                            inner.clone()
                        } else {
                            return Err(format!(
                                "direct LLVM backend does not support view argument of non-copy type for '{}'",
                                ci.short
                            ));
                        }
                    }
                    Mode::Edit => return Err("direct LLVM backend does not support edit arguments".into()),
                    Mode::Take => inner.clone(),
                };
                let lty = self.lty(&expected)?;
                let val = self
                    .lower_expr(a)?
                    .ok_or_else(|| format!("argument {} to '{}' has no value", i, ci.short))?;
                let val = self.coerce(val, &expected)?;
                vals.push(format!("{} {}", lty, val.repr));
            }
            let rty = self.prog.resolve_ty(&ci.sig.ret);
            let lret = self.lty(&rty)?;
            if lret == "void" {
                self.ins(&format!("call void @{}({})", fname, vals.join(", ")));
                return Ok(None);
            } else {
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call {} @{}({})",
                    tmp,
                    lret,
                    fname,
                    vals.join(", ")
                ));
                return Ok(Some(Val { repr: tmp, ty: rty }));
            }
        }
        let cty = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(callee.id)));
        if let Ty::Cane(ps, ret) = cty {
            let closure_ty = Ty::Cane(ps.clone(), ret.clone());
            let raw = self
                .lower_expr(callee)?
                .ok_or_else(|| "closure callee has no value".to_string())?;
            let closure = self.coerce(raw, &closure_ty)?;
            return self.lower_indirect_call(call, &closure, &ps, &ret, args);
        }
        if let Some(other) = self.prog.resolved.get(&call.id) {
            Err(format!(
                "direct LLVM backend does not support call resolved as {:?}",
                other
            ))
        } else {
            Err("direct LLVM backend only supports cane, builtin, and closure calls".into())
        }
    }

    fn lower_indirect_call(
        &mut self,
        call: &Expr,
        closure: &Val,
        ps: &[(Mode, Ty)],
        ret: &Ty,
        args: &[Expr],
    ) -> Result<Option<Val>, String> {
        if args.len() != ps.len() {
            return Err(format!(
                "direct LLVM backend: closure expects {} argument(s), got {}",
                ps.len(),
                args.len()
            ));
        }
        let closure_ty = Ty::Cane(ps.to_vec(), Box::new(ret.clone()));
        let closure_lty = self.lty(&closure_ty)?;
        let fnptr = self.fresh_tmp();
        let envp = self.fresh_tmp();
        self.ins(&format!(
            "{} = extractvalue {} {}, 0",
            fnptr, closure_lty, closure.repr
        ));
        self.ins(&format!(
            "{} = extractvalue {} {}, 1",
            envp, closure_lty, closure.repr
        ));
        let mut operands = vec![format!("ptr {}", envp)];
        for (i, a) in args.iter().enumerate() {
            let (mode, pty) = &ps[i];
            if matches!(mode, Mode::Edit) {
                return Err(
                    "direct LLVM backend does not support edit parameters in closure calls yet"
                        .into(),
                );
            }
            let expected = self.prog.resolve_ty(pty);
            let lty = self.lty(&expected)?;
            if lty == "void" {
                return Err(format!(
                    "direct LLVM backend does not support Unit closure argument {} yet",
                    i
                ));
            }
            let av = self
                .lower_expr(a)?
                .ok_or_else(|| format!("closure argument {} has no value", i))?;
            let av = self.coerce(av, &expected)?;
            operands.push(format!("{} {}", lty, av.repr));
        }
        let rty = self.prog.resolve_ty(&self.prog.expr_type(call.id));
        let rty = if matches!(rty, Ty::Error) {
            ret.clone()
        } else {
            rty
        };
        let lret = self.lty(&rty)?;
        if lret == "void" {
            self.ins(&format!(
                "call void {}({})",
                fnptr,
                operands.join(", ")
            ));
            Ok(None)
        } else {
            let tmp = self.fresh_tmp();
            self.ins(&format!(
                "{} = call {} {}({})",
                tmp,
                lret,
                fnptr,
                operands.join(", ")
            ));
            Ok(Some(Val { repr: tmp, ty: rty }))
        }
    }

    fn lower_builtin(
        &mut self,
        call: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<Val>, String> {
        match name {
            "+" | "-" | "*" | "/" | "%" => self.lower_arith(call, name, args),
            "<" | "<=" | ">" | ">=" | "==" | "!=" => self.lower_cmp(call, name, args),
            "not" => {
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "not expects a value".to_string())?;
                let a = self.coerce(a, &Ty::Bool)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = xor i1 {}, true", tmp, a.repr));
                Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
            }
            "and" | "or" => self.lower_bool_short(name, args),
            "int->text" => {
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "int->text expects a value".to_string())?;
                let ty = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(args[0].id)));
                match ty {
                    Ty::Int(_) => {
                        let txt = self.val_to_text(a)?;
                        Ok(Some(txt))
                    }
                    _ => Err("int->text expects an integer".into()),
                }
            }
            "float->text" => {
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "float->text expects a value".to_string())?;
                let ty = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(args[0].id)));
                match ty {
                    Ty::Float(_) => {
                        let txt = self.val_to_text(a)?;
                        Ok(Some(txt))
                    }
                    _ => Err("float->text expects a float".into()),
                }
            }
            "format" => self.lower_format(args),
            "text-concat" | "concat" => self.lower_text_concat(args),
            "text-trim" => {
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "text-trim expects a Text value".to_string())?;
                let a = self.coerce(a, &Ty::Text)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call %crips_str @crips_ir_text_trim(%crips_str {})",
                    tmp, a.repr
                ));
                Ok(Some(Val { repr: tmp, ty: Ty::Text }))
            }
            "text-len" | "len" => {
                let ty = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(args[0].id)));
                match &ty {
                    Ty::Text => {
                        let a = self
                            .lower_expr(&args[0])?
                            .ok_or_else(|| format!("{} expects a Text value", name))?;
                        let a = self.coerce(a, &Ty::Text)?;
                        let tmp = self.fresh_tmp();
                        self.ins(&format!(
                            "{} = call i64 @crips_ir_utf8_count(%crips_str {})",
                            tmp, a.repr
                        ));
                        Ok(Some(Val { repr: tmp, ty: Ty::i64() }))
                    }
                    Ty::Named(c, list_args)
                        if name == "len" && c == "Prelude.List" && list_args.len() == 1 =>
                    {
                        let elem = list_args[0].clone();
                        let (list_ty, lty, _key) = self.ensure_list(&elem)?;
                        let a = self
                            .lower_expr(&args[0])?
                            .ok_or_else(|| "len expects a List value".to_string())?;
                        let a = self.coerce(a, &list_ty)?;
                        let tmp = self.fresh_tmp();
                        self.ins(&format!(
                            "{} = extractvalue {} {}, 1",
                            tmp, lty, a.repr
                        ));
                        Ok(Some(Val { repr: tmp, ty: Ty::i64() }))
                    }
                    _ => Err(format!(
                        "direct LLVM backend {} only supports Text{} yet",
                        name,
                        if name == "len" { " and List" } else { "" }
                    )),
                }
            }
            "empty?" => {
                let ty = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(args[0].id)));
                match &ty {
                    Ty::Text => {
                        let a = self
                            .lower_expr(&args[0])?
                            .ok_or_else(|| "empty? expects a Text value".to_string())?;
                        let a = self.coerce(a, &Ty::Text)?;
                        let len = self.fresh_tmp();
                        let tmp = self.fresh_tmp();
                        self.ins(&format!(
                            "{} = extractvalue %crips_str {}, 1",
                            len, a.repr
                        ));
                        self.ins(&format!("{} = icmp eq i64 {}, 0", tmp, len));
                        Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
                    }
                    Ty::Named(c, list_args)
                        if c == "Prelude.List" && list_args.len() == 1 =>
                    {
                        let elem = list_args[0].clone();
                        let (list_ty, lty, _key) = self.ensure_list(&elem)?;
                        let a = self
                            .lower_expr(&args[0])?
                            .ok_or_else(|| "empty? expects a List value".to_string())?;
                        let a = self.coerce(a, &list_ty)?;
                        let len = self.fresh_tmp();
                        let tmp = self.fresh_tmp();
                        self.ins(&format!(
                            "{} = extractvalue {} {}, 1",
                            len, lty, a.repr
                        ));
                        self.ins(&format!("{} = icmp eq i64 {}, 0", tmp, len));
                        Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
                    }
                    _ => Err(
                        "direct LLVM backend empty? only supports Text and List values yet".into(),
                    ),
                }
            }
            "char-code" => {
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "char-code expects a Char value".to_string())?;
                let a = self.coerce(a, &Ty::Char)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = zext i32 {} to i64", tmp, a.repr));
                Ok(Some(Val { repr: tmp, ty: Ty::i64() }))
            }
            "text-from-char" => {
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "text-from-char expects a Char value".to_string())?;
                let a = self.coerce(a, &Ty::Char)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call %crips_str @crips_ir_char_to_str(i32 {})",
                    tmp, a.repr
                ));
                Ok(Some(Val { repr: tmp, ty: Ty::Text }))
            }
            "to-f64" | "to-f32" => {
                let target = if name == "to-f64" {
                    Ty::Float(FloatWidth::F64)
                } else {
                    Ty::Float(FloatWidth::F32)
                };
                let src_ty =
                    inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(args[0].id)));
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| format!("{} expects a value", name))?;
                match src_ty {
                    Ty::Float(_) | Ty::Int(_) | Ty::Char => {
                        let v = self.coerce(a, &target)?;
                        Ok(Some(v))
                    }
                    other => Err(format!(
                        "direct LLVM backend {} cannot convert {}",
                        name,
                        ty_display(&other)
                    )),
                }
            }
            "list" => {
                let expr_ty = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(call.id)));
                let elem = list_elem_ty(self.prog, &expr_ty)?;
                let (list_ty, lty, key, temp) = self.make_list_temp(&elem)?;
                for a in args {
                    let v = self
                        .lower_expr(a)?
                        .ok_or_else(|| "list element has no value".to_string())?;
                    let v = self.coerce(v, &elem)?;
                    self.list_push_call(&key, &elem, &temp, &v)?;
                }
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = load {}, ptr {}", tmp, lty, temp));
                Ok(Some(Val { repr: tmp, ty: list_ty }))
            }
            "clone" => {
                let arg_ty = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(args[0].id)));
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "clone expects a value".to_string())?;
                let a = self.coerce(a, &arg_ty)?;
                let out = self.clone_value(&a, &arg_ty)?;
                Ok(Some(out))
            }
            "at" => {
                let ty0 = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(args[0].id)));
                let elem = list_elem_ty(self.prog, &ty0).map_err(|_| {
                    "direct LLVM backend at only supports List values yet".to_string()
                })?;
                let (list_ty, lty, key) = self.ensure_list(&elem)?;
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "at expects a List value".to_string())?;
                let a = self.coerce(a, &list_ty)?;
                let idx_raw = self
                    .lower_expr(&args[1])?
                    .ok_or_else(|| "at index has no value".to_string())?;
                let idx = self.coerce(idx_raw, &Ty::i64())?;
                let elem_lty = self.lty(&elem)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call {} @crips_ir_list_{}_at({} {}, i64 {})",
                    tmp, elem_lty, key, lty, a.repr, idx.repr
                ));
                Ok(Some(Val { repr: tmp, ty: elem }))
            }
            "set-at!" => {
                let obj_name = match &args[0].kind {
                    ExprKind::Var(n) => n.clone(),
                    _ => {
                        return Err(
                            "direct LLVM backend set-at! requires a mutable list variable".into(),
                        )
                    }
                };
                let slot = self
                    .lookup_slot(&obj_name)
                    .ok_or_else(|| format!("set-at! target '{}' not found", obj_name))?;
                if !slot.mutable {
                    return Err(format!("set-at! target '{}' is not mutable", obj_name));
                }
                let elem = list_elem_ty(self.prog, &slot.ty)?;
                let (_, lty, key) = self.ensure_list(&elem)?;
                let idx_raw = self
                    .lower_expr(&args[1])?
                    .ok_or_else(|| "set-at! index has no value".to_string())?;
                let idx = self.coerce(idx_raw, &Ty::i64())?;
                let v_raw = self
                    .lower_expr(&args[2])?
                    .ok_or_else(|| "set-at! value has no value".to_string())?;
                let v = self.coerce(v_raw, &elem)?;
                let elem_lty = self.lty(&elem)?;
                self.ins(&format!(
                    "call void @crips_ir_list_{}_set(ptr {}, i64 {}, {} {})",
                    key, slot.ptr, idx.repr, elem_lty, v.repr
                ));
                let _ = lty;
                Ok(None)
            }
            "push!" => {
                let obj_name = match &args[0].kind {
                    ExprKind::Var(n) => n.clone(),
                    _ => {
                        return Err(
                            "direct LLVM backend push! requires a mutable list variable".into(),
                        )
                    }
                };
                let slot = self
                    .lookup_slot(&obj_name)
                    .ok_or_else(|| format!("push! target '{}' not found", obj_name))?;
                if !slot.mutable {
                    return Err(format!("push! target '{}' is not mutable", obj_name));
                }
                let elem = list_elem_ty(self.prog, &slot.ty)?;
                let (_, _lty, key) = self.ensure_list(&elem)?;
                let v_raw = self
                    .lower_expr(&args[1])?
                    .ok_or_else(|| "push! value has no value".to_string())?;
                let v = self.coerce(v_raw, &elem)?;
                self.list_push_call(&key, &elem, &slot.ptr, &v)?;
                Ok(None)
            }
            "pop!" => {
                let obj_name = match &args[0].kind {
                    ExprKind::Var(n) => n.clone(),
                    _ => {
                        return Err(
                            "direct LLVM backend pop! requires a mutable list variable".into(),
                        )
                    }
                };
                let slot = self
                    .lookup_slot(&obj_name)
                    .ok_or_else(|| format!("pop! target '{}' not found", obj_name))?;
                if !slot.mutable {
                    return Err(format!("pop! target '{}' is not mutable", obj_name));
                }
                let elem = list_elem_ty(self.prog, &slot.ty)?;
                let (_, _lty, key) = self.ensure_list(&elem)?;
                let elem_lty = self.lty(&elem)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call {} @crips_ir_list_{}_pop(ptr {})",
                    tmp, elem_lty, key, slot.ptr
                ));
                Ok(Some(Val { repr: tmp, ty: elem }))
            }
            "clear!" => {
                let obj_name = match &args[0].kind {
                    ExprKind::Var(n) => n.clone(),
                    _ => {
                        return Err(
                            "direct LLVM backend clear! requires a mutable list variable".into(),
                        )
                    }
                };
                let slot = self
                    .lookup_slot(&obj_name)
                    .ok_or_else(|| format!("clear! target '{}' not found", obj_name))?;
                if !slot.mutable {
                    return Err(format!("clear! target '{}' is not mutable", obj_name));
                }
                let elem = list_elem_ty(self.prog, &slot.ty)?;
                let (_, lty, _key) = self.ensure_list(&elem)?;
                let lenp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = getelementptr inbounds {}, ptr {}, i32 0, i32 1",
                    lenp, lty, slot.ptr
                ));
                self.ins(&format!("store i64 0, ptr {}", lenp));
                Ok(None)
            }
            "problem" => {
                if args.is_empty() {
                    return Err("problem expects a message".into());
                }
                let msg_raw = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "problem message has no value".to_string())?;
                let msg = self.coerce(msg_raw, &Ty::Text)?;
                let (list_ty, list_lty, key, temp) = self.make_list_temp(&Ty::Text)?;
                for a in &args[1..] {
                    let v = self
                        .lower_expr(a)?
                        .ok_or_else(|| "problem context argument has no value".to_string())?;
                    let t = self.val_to_text(v)?;
                    self.list_push_call(&key, &Ty::Text, &temp, &t)?;
                }
                let ctx = self.fresh_tmp();
                self.ins(&format!("{} = load {}, ptr {}", ctx, list_lty, temp));
                let code = self.text_lit_value("error")?;
                let prob = self.build_problem_val(
                    code,
                    msg,
                    Val {
                        repr: ctx,
                        ty: list_ty,
                    },
                )?;
                Ok(Some(prob))
            }
            "with-context" => {
                let pty = Ty::Named("Prelude.Problem".into(), vec![]);
                let plty = self.lty(&pty)?;
                let p_raw = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "with-context expects a Problem".to_string())?;
                let p = self.coerce(p_raw, &pty)?;
                let msg_raw = self
                    .lower_expr(&args[1])?
                    .ok_or_else(|| "with-context context has no value".to_string())?;
                let msg = self.coerce(msg_raw, &Ty::Text)?;
                let code_tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = extractvalue {} {}, 0",
                    code_tmp, plty, p.repr
                ));
                let oldmsg_tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = extractvalue {} {}, 1",
                    oldmsg_tmp, plty, p.repr
                ));
                let oldctx_tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = extractvalue {} {}, 2",
                    oldctx_tmp, plty, p.repr
                ));
                let (list_ty, list_lty, key, temp) = self.make_list_temp(&Ty::Text)?;
                self.ins(&format!("store {} {}, ptr {}", list_lty, oldctx_tmp, temp));
                self.list_push_call(&key, &Ty::Text, &temp, &msg)?;
                let ctx = self.fresh_tmp();
                self.ins(&format!("{} = load {}, ptr {}", ctx, list_lty, temp));
                let prob = self.build_problem_val(
                    Val {
                        repr: code_tmp,
                        ty: Ty::Text,
                    },
                    Val {
                        repr: oldmsg_tmp,
                        ty: Ty::Text,
                    },
                    Val {
                        repr: ctx,
                        ty: list_ty,
                    },
                )?;
                Ok(Some(prob))
            }
            "print" | "println" | "eprintln" => {
                let fd = if name == "eprintln" { 2 } else { 1 };
                if args.is_empty() && name == "println" {
                    self.ins(&format!(
                        "call i32 (i32, ptr, ...) @dprintf(i32 {}, ptr @crips_fmt_nl)",
                        fd
                    ));
                    return Ok(None);
                }
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| format!("{} expects a Text value", name))?;
                let a = self.coerce(a, &Ty::Text)?;
                let ptr = self.fresh_tmp();
                let len = self.fresh_tmp();
                let len32 = self.fresh_tmp();
                self.ins(&format!("{} = extractvalue %crips_str {}, 0", ptr, a.repr));
                self.ins(&format!("{} = extractvalue %crips_str {}, 1", len, a.repr));
                self.ins(&format!("{} = trunc i64 {} to i32", len32, len));
                let fmt = if name == "println" {
                    "crips_fmt_s_nl"
                } else {
                    "crips_fmt_s"
                };
                self.ins(&format!(
                    "call i32 (i32, ptr, ...) @dprintf(i32 {}, ptr @{}, i32 {}, ptr {})",
                    fd, fmt, len32, ptr
                ));
                Ok(None)
            }
            "panic" => {
                if let Some(a) = args.first() {
                    let a = self
                        .lower_expr(a)?
                        .ok_or_else(|| "panic expects a Text value".to_string())?;
                    let a = self.coerce(a, &Ty::Text)?;
                    let ptr = self.fresh_tmp();
                    let len = self.fresh_tmp();
                    let len32 = self.fresh_tmp();
                    self.ins(&format!("{} = extractvalue %crips_str {}, 0", ptr, a.repr));
                    self.ins(&format!("{} = extractvalue %crips_str {}, 1", len, a.repr));
                    self.ins(&format!("{} = trunc i64 {} to i32", len32, len));
                    self.ins(&format!(
                        "call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @crips_fmt_s_nl, i32 {}, ptr {})",
                        len32, ptr
                    ));
                }
                self.emit_term("call void @abort()\n  unreachable");
                Ok(None)
            }
            "assert" => {
                let c = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "assert expects a Bool".to_string())?;
                let c = self.coerce(c, &Ty::Bool)?;
                let fail_l = self.fresh_label("assert_fail");
                let ok_l = self.fresh_label("assert_ok");
                self.emit_term(&format!(
                    "br i1 {}, label %{}, label %{}",
                    c.repr, ok_l, fail_l
                ));
                self.emit_label(&fail_l);
                self.ins("call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @crips_msg_assert)");
                self.emit_term("call void @abort()\n  unreachable");
                self.emit_label(&ok_l);
                Ok(None)
            }
            "min" | "max" | "abs" => self.lower_minmax(call, name, args),
            other => Err(format!(
                "direct LLVM backend does not support builtin '{}' yet",
                other
            )),
        }
    }

    fn val_to_text(&mut self, v: Val) -> Result<Val, String> {
        let ty = self.prog.resolve_ty(&v.ty);
        match ty {
            Ty::View(inner) | Ty::Edit(inner) => {
                let inner = self.prog.resolve_ty(&inner);
                self.val_to_text(Val { repr: v.repr, ty: inner })
            }
            Ty::Text => self.coerce(v, &Ty::Text),
            Ty::Bool => {
                let v = self.coerce(v, &Ty::Bool)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call %crips_str @crips_ir_bool_to_str(i1 {})",
                    tmp, v.repr
                ));
                Ok(Val { repr: tmp, ty: Ty::Text })
            }
            Ty::Int(w) => {
                let signed = w.signed();
                let target = if signed {
                    Ty::Int(IntWidth::I64)
                } else {
                    Ty::Int(IntWidth::U64)
                };
                let v = self.coerce(v, &target)?;
                let tmp = self.fresh_tmp();
                let f = if signed {
                    "crips_ir_i64_to_str"
                } else {
                    "crips_ir_u64_to_str"
                };
                self.ins(&format!(
                    "{} = call %crips_str @{}(i64 {})",
                    tmp, f, v.repr
                ));
                Ok(Val { repr: tmp, ty: Ty::Text })
            }
            Ty::Float(w) => {
                let target = Ty::Float(w);
                let v = self.coerce(v, &target)?;
                let d = if w == FloatWidth::F32 {
                    let tmp = self.fresh_tmp();
                    self.ins(&format!("{} = fpext float {} to double", tmp, v.repr));
                    tmp
                } else {
                    v.repr
                };
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call %crips_str @crips_ir_f64_to_str(double {})",
                    tmp, d
                ));
                Ok(Val { repr: tmp, ty: Ty::Text })
            }
            Ty::Char => {
                let v = self.coerce(v, &Ty::Char)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call %crips_str @crips_ir_char_to_str(i32 {})",
                    tmp, v.repr
                ));
                Ok(Val { repr: tmp, ty: Ty::Text })
            }
            other => Err(format!(
                "direct LLVM backend cannot format value of type {} yet",
                ty_display(&other)
            )),
        }
    }

    fn lower_format(&mut self, args: &[Expr]) -> Result<Option<Val>, String> {
        if args.is_empty() {
            return Err("format expects a Text template".into());
        }
        let tpl = match &args[0].kind {
            ExprKind::Text(s) => s.clone(),
            _ => return Err("direct LLVM backend format requires a literal template".into()),
        };
        let mut parts: Vec<Val> = Vec::new();
        let mut lit = String::new();
        let mut arg_idx = 1usize;
        let chars: Vec<char> = tpl.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            if chars[i] == '~' && i + 1 < chars.len() {
                match chars[i + 1] {
                    'a' | 's' | 'd' => {
                        if !lit.is_empty() {
                            let g = self.strings.intern_text(&lit);
                            let tmp = self.fresh_tmp();
                            self.ins(&format!("{} = load %crips_str, ptr @{}", tmp, g));
                            parts.push(Val { repr: tmp, ty: Ty::Text });
                            lit.clear();
                        }
                        if arg_idx < args.len() {
                            let raw = self
                                .lower_expr(&args[arg_idx])?
                                .ok_or_else(|| "format argument has no value".to_string())?;
                            let txt = self.val_to_text(raw)?;
                            parts.push(txt);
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
            lit.push(chars[i]);
            i += 1;
        }
        if !lit.is_empty() {
            let g = self.strings.intern_text(&lit);
            let tmp = self.fresh_tmp();
            self.ins(&format!("{} = load %crips_str, ptr @{}", tmp, g));
            parts.push(Val { repr: tmp, ty: Ty::Text });
        }
        if arg_idx < args.len() {
            for a in &args[arg_idx..] {
                let sp = self.strings.intern_text(" ");
                let tmps = self.fresh_tmp();
                self.ins(&format!("{} = load %crips_str, ptr @{}", tmps, sp));
                parts.push(Val { repr: tmps, ty: Ty::Text });
                let raw = self
                    .lower_expr(a)?
                    .ok_or_else(|| "format argument has no value".to_string())?;
                let txt = self.val_to_text(raw)?;
                parts.push(txt);
            }
        }
        if parts.is_empty() {
            let g = self.strings.intern_text("");
            let tmp = self.fresh_tmp();
            self.ins(&format!("{} = load %crips_str, ptr @{}", tmp, g));
            return Ok(Some(Val { repr: tmp, ty: Ty::Text }));
        }
        let mut acc = parts.remove(0);
        for p in parts {
            let tmp = self.fresh_tmp();
            self.ins(&format!(
                "{} = call %crips_str @crips_ir_concat(%crips_str {}, %crips_str {})",
                tmp, acc.repr, p.repr
            ));
            acc = Val { repr: tmp, ty: Ty::Text };
        }
        Ok(Some(acc))
    }

    fn lower_text_concat(&mut self, args: &[Expr]) -> Result<Option<Val>, String> {
        if args.is_empty() {
            let g = self.strings.intern_text("");
            let tmp = self.fresh_tmp();
            self.ins(&format!("{} = load %crips_str, ptr @{}", tmp, g));
            return Ok(Some(Val { repr: tmp, ty: Ty::Text }));
        }
        let first = self
            .lower_expr(&args[0])?
            .ok_or_else(|| "text-concat expects Text values".to_string())?;
        let mut acc = self.coerce(first, &Ty::Text)?;
        for a in &args[1..] {
            let v = self
                .lower_expr(a)?
                .ok_or_else(|| "text-concat expects Text values".to_string())?;
            let v = self.coerce(v, &Ty::Text)?;
            let tmp = self.fresh_tmp();
            self.ins(&format!(
                "{} = call %crips_str @crips_ir_concat(%crips_str {}, %crips_str {})",
                tmp, acc.repr, v.repr
            ));
            acc = Val { repr: tmp, ty: Ty::Text };
        }
        Ok(Some(acc))
    }

    fn lower_arith(
        &mut self,
        call: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<Val>, String> {
        let rty = self.prog.resolve_ty(&self.prog.expr_type(call.id));
        if let Ty::Float(fw) = &rty {
            let ft = llvm_float_ty(*fw);
            if args.len() == 1 {
                if name != "-" {
                    return Err(format!("unary '{}' is not supported on Float", name));
                }
                let a = self
                    .lower_expr(&args[0])?
                    .ok_or_else(|| "unary - expects a value".to_string())?;
                let a = self.coerce(a, &rty)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = fneg {} {}", tmp, ft, a.repr));
                return Ok(Some(Val { repr: tmp, ty: rty }));
            }
            if args.len() != 2 {
                return Err(format!("'{}' expects 1 or 2 values", name));
            }
            let a = self
                .lower_expr(&args[0])?
                .ok_or_else(|| format!("'{}' expects values", name))?;
            let b = self
                .lower_expr(&args[1])?
                .ok_or_else(|| format!("'{}' expects values", name))?;
            let a = self.coerce(a, &rty)?;
            let b = self.coerce(b, &rty)?;
            let op = match name {
                "+" => "fadd",
                "-" => "fsub",
                "*" => "fmul",
                "/" => "fdiv",
                _ => {
                    return Err(format!(
                        "direct LLVM backend does not support float arithmetic '{}'",
                        name
                    ))
                }
            };
            let tmp = self.fresh_tmp();
            self.ins(&format!(
                "{} = {} {} {}, {}",
                tmp, op, ft, a.repr, b.repr
            ));
            return Ok(Some(Val { repr: tmp, ty: rty }));
        }
        let w = match &rty {
            Ty::Int(w) => *w,
            _ => return Err(format!("direct LLVM backend: '{}' expects numeric operands", name)),
        };
        if args.len() == 1 {
            if name != "-" {
                return Err(format!("unary '{}' is not supported", name));
            }
            let a = self
                .lower_expr(&args[0])?
                .ok_or_else(|| "unary - expects a value".to_string())?;
            let a = self.coerce(a, &rty)?;
            let zero = format!("0");
            let intr = if w.signed() { "ssub" } else { "usub" };
            return self.emit_checked_binop(intr, &zero, &a.repr, w, &rty).map(Some);
        }
        if args.len() != 2 {
            return Err(format!("'{}' expects 1 or 2 values", name));
        }
        let a = self
            .lower_expr(&args[0])?
            .ok_or_else(|| format!("'{}' expects values", name))?;
        let b = self
            .lower_expr(&args[1])?
            .ok_or_else(|| format!("'{}' expects values", name))?;
        let a = self.coerce(a, &rty)?;
        let b = self.coerce(b, &rty)?;
        match name {
            "+" | "-" | "*" => {
                let intr = match (name, w.signed()) {
                    ("+", true) => "sadd",
                    ("+", false) => "uadd",
                    ("-", true) => "ssub",
                    ("-", false) => "usub",
                    ("*", true) => "smul",
                    ("*", false) => "umul",
                    _ => unreachable!(),
                };
                self.emit_checked_binop(intr, &a.repr, &b.repr, w, &rty).map(Some)
            }
            "/" | "%" => self.emit_divrem(name, &a.repr, &b.repr, w, &rty).map(Some),
            _ => Err(format!("unsupported arithmetic '{}'", name)),
        }
    }

    fn emit_panic_block(&mut self, label: &str, msg_global: &str) {
        self.emit_label(label);
        if !msg_global.is_empty() {
            self.ins(&format!(
                "call i32 (i32, ptr, ...) @dprintf(i32 2, ptr @{})",
                msg_global
            ));
        }
        self.emit_term("call void @abort()\n  unreachable");
    }

    fn emit_checked_binop(
        &mut self,
        op: &str,
        a: &str,
        b: &str,
        w: IntWidth,
        rty: &Ty,
    ) -> Result<Val, String> {
        let t = llvm_int_ty(w);
        let bits = w.bits();
        let tmp = self.fresh_tmp();
        self.ins(&format!(
            "{} = call {{ {}, i1 }} @llvm.{}.with.overflow.i{}({} {}, {} {})",
            tmp, t, op, bits, t, a, t, b
        ));
        let res = self.fresh_tmp();
        let ov = self.fresh_tmp();
        self.ins(&format!(
            "{} = extractvalue {{ {}, i1 }} {}, 0",
            res, t, tmp
        ));
        self.ins(&format!(
            "{} = extractvalue {{ {}, i1 }} {}, 1",
            ov, t, tmp
        ));
        let panic_l = self.fresh_label("arith_panic");
        let ok_l = self.fresh_label("arith_ok");
        self.emit_term(&format!(
            "br i1 {}, label %{}, label %{}",
            ov, panic_l, ok_l
        ));
        self.emit_panic_block(&panic_l, "crips_msg_arith");
        self.emit_label(&ok_l);
        Ok(Val { repr: res, ty: rty.clone() })
    }

    fn emit_divrem(
        &mut self,
        name: &str,
        a: &str,
        b: &str,
        w: IntWidth,
        rty: &Ty,
    ) -> Result<Val, String> {
        let t = llvm_int_ty(w);
        let bits = w.bits();
        let zero = self.fresh_tmp();
        self.ins(&format!("{} = icmp eq {} {}, 0", zero, t, b));
        let zero_l = self.fresh_label("div_zero");
        let chk_l = self.fresh_label("div_chk");
        self.emit_term(&format!(
            "br i1 {}, label %{}, label %{}",
            zero, zero_l, chk_l
        ));
        self.emit_panic_block(&zero_l, "crips_msg_arith");
        self.emit_label(&chk_l);
        if w.signed() {
            let minv = -(1i128 << (bits - 1));
            let is_min = self.fresh_tmp();
            let is_neg1 = self.fresh_tmp();
            self.ins(&format!("{} = icmp eq {} {}, {}", is_min, t, a, minv));
            self.ins(&format!("{} = icmp eq {} {}, -1", is_neg1, t, b));
            let both = self.fresh_tmp();
            self.ins(&format!("{} = and i1 {}, {}", both, is_min, is_neg1));
            let ovf_l = self.fresh_label("div_ovf");
            let ok_l = self.fresh_label("div_ok");
            self.emit_term(&format!(
                "br i1 {}, label %{}, label %{}",
                both, ovf_l, ok_l
            ));
            self.emit_panic_block(&ovf_l, "crips_msg_arith");
            self.emit_label(&ok_l);
        }
        let op = match (name, w.signed()) {
            ("/", true) => "sdiv",
            ("/", false) => "udiv",
            ("%", true) => "srem",
            ("%", false) => "urem",
            _ => unreachable!(),
        };
        let res = self.fresh_tmp();
        self.ins(&format!("{} = {} {} {}, {}", res, op, t, a, b));
        Ok(Val { repr: res, ty: rty.clone() })
    }

    fn lower_cmp(
        &mut self,
        call: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<Val>, String> {
        let aty = inner_ty(&self.prog.resolve_ty(&self.prog.expr_type(args[0].id)));
        let a = self
            .lower_expr(&args[0])?
            .ok_or_else(|| format!("'{}' expects values", name))?;
        let b = self
            .lower_expr(&args[1])?
            .ok_or_else(|| format!("'{}' expects values", name))?;
        let _ = call;
        match &aty {
            Ty::Bool => {
                let op = match name {
                    "==" => "eq",
                    "!=" => "ne",
                    _ => return Err(format!("unsupported Bool comparison '{}'", name)),
                };
                let a = self.coerce(a, &Ty::Bool)?;
                let b = self.coerce(b, &Ty::Bool)?;
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = icmp {} i1 {}, {}", tmp, op, a.repr, b.repr));
                Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
            }
            Ty::Int(w) => {
                let a = self.coerce(a, &aty)?;
                let b = self.coerce(b, &aty)?;
                let t = llvm_int_ty(*w);
                let op = match name {
                    "==" => "eq",
                    "!=" => "ne",
                    "<" => if w.signed() { "slt" } else { "ult" },
                    "<=" => if w.signed() { "sle" } else { "ule" },
                    ">" => if w.signed() { "sgt" } else { "ugt" },
                    ">=" => if w.signed() { "sge" } else { "uge" },
                    _ => unreachable!(),
                };
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = icmp {} {} {}, {}", tmp, op, t, a.repr, b.repr));
                Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
            }
            Ty::Char => {
                let a = self.coerce(a, &Ty::Char)?;
                let b = self.coerce(b, &Ty::Char)?;
                let op = match name {
                    "==" => "eq",
                    "!=" => "ne",
                    "<" => "ult",
                    "<=" => "ule",
                    ">" => "ugt",
                    ">=" => "uge",
                    _ => unreachable!(),
                };
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = icmp {} i32 {}, {}", tmp, op, a.repr, b.repr));
                Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
            }
            Ty::Float(w) => {
                let target = Ty::Float(*w);
                let a = self.coerce(a, &target)?;
                let b = self.coerce(b, &target)?;
                let t = llvm_float_ty(*w);
                let pred = match name {
                    "==" => "oeq",
                    "!=" => "une",
                    "<" => "olt",
                    "<=" => "ole",
                    ">" => "ogt",
                    ">=" => "oge",
                    _ => unreachable!(),
                };
                let tmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = fcmp {} {} {}, {}",
                    tmp, pred, t, a.repr, b.repr
                ));
                Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
            }
            Ty::Text => {
                let a = self.coerce(a, &Ty::Text)?;
                let b = self.coerce(b, &Ty::Text)?;
                let cmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call i32 @crips_ir_text_cmp(%crips_str {}, %crips_str {})",
                    cmp, a.repr, b.repr
                ));
                let pred = match name {
                    "==" => "eq",
                    "!=" => "ne",
                    "<" => "slt",
                    "<=" => "sle",
                    ">" => "sgt",
                    ">=" => "sge",
                    _ => unreachable!(),
                };
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = icmp {} i32 {}, 0", tmp, pred, cmp));
                Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
            }
            Ty::Cane(_, _) => {
                if name != "==" && name != "!=" {
                    return Err(format!(
                        "direct LLVM backend does not support '{}' on closures",
                        name
                    ));
                }
                let a = self.coerce(a, &aty)?;
                let b = self.coerce(b, &aty)?;
                let cond = self.emit_eq_cond(&aty, &a.repr, &b.repr)?;
                if name == "==" {
                    Ok(Some(Val {
                        repr: cond,
                        ty: Ty::Bool,
                    }))
                } else {
                    let tmp = self.fresh_tmp();
                    self.ins(&format!("{} = xor i1 {}, true", tmp, cond));
                    Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
                }
            }
            Ty::Named(_, _) => {
                if name != "==" && name != "!=" {
                    return Err(format!(
                        "direct LLVM backend does not support '{}' on {}",
                        name,
                        ty_display(&aty)
                    ));
                }
                let a = self.coerce(a, &aty)?;
                let b = self.coerce(b, &aty)?;
                let cond = self.emit_eq_cond(&aty, &a.repr, &b.repr)?;
                if name == "==" {
                    Ok(Some(Val {
                        repr: cond,
                        ty: Ty::Bool,
                    }))
                } else {
                    let tmp = self.fresh_tmp();
                    self.ins(&format!("{} = xor i1 {}, true", tmp, cond));
                    Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
                }
            }
            other => Err(format!(
                "direct LLVM backend does not support '{}' on {}",
                name,
                ty_display(other)
            )),
        }
    }

    fn emit_eq_cond(&mut self, ty: &Ty, a: &str, b: &str) -> Result<String, String> {
        let ty = self.prog.resolve_ty(ty);
        match &ty {
            Ty::View(t) | Ty::Edit(t) => self.emit_eq_cond(t, a, b),
            Ty::Unit => Ok("true".into()),
            Ty::Bool => {
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = icmp eq i1 {}, {}", tmp, a, b));
                Ok(tmp)
            }
            Ty::Char => {
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = icmp eq i32 {}, {}", tmp, a, b));
                Ok(tmp)
            }
            Ty::Int(w) => {
                let t = llvm_int_ty(*w);
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = icmp eq {} {}, {}", tmp, t, a, b));
                Ok(tmp)
            }
            Ty::Float(w) => {
                let t = llvm_float_ty(*w);
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = fcmp oeq {} {}, {}", tmp, t, a, b));
                Ok(tmp)
            }
            Ty::Text => {
                let cmp = self.fresh_tmp();
                self.ins(&format!(
                    "{} = call i32 @crips_ir_text_cmp(%crips_str {}, %crips_str {})",
                    cmp, a, b
                ));
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = icmp eq i32 {}, 0", tmp, cmp));
                Ok(tmp)
            }
            Ty::Cane(_, _) => {
                let lty = self.lty(&ty)?;
                let fa = self.fresh_tmp();
                let fb = self.fresh_tmp();
                let ea = self.fresh_tmp();
                let eb = self.fresh_tmp();
                self.ins(&format!("{} = extractvalue {} {}, 0", fa, lty, a));
                self.ins(&format!("{} = extractvalue {} {}, 0", fb, lty, b));
                let feq = self.fresh_tmp();
                self.ins(&format!("{} = icmp eq ptr {}, {}", feq, fa, fb));
                self.ins(&format!("{} = extractvalue {} {}, 1", ea, lty, a));
                self.ins(&format!("{} = extractvalue {} {}, 1", eb, lty, b));
                let eeq = self.fresh_tmp();
                self.ins(&format!("{} = icmp eq ptr {}, {}", eeq, ea, eb));
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = and i1 {}, {}", tmp, feq, eeq));
                Ok(tmp)
            }
            Ty::Named(canon, args) => {
                if canon == "Prelude.List" && args.len() == 1 {
                    return self.emit_list_eq(&args[0], a, b);
                }
                if canon == "Prelude.Outcome" && args.len() == 2 {
                    let lty = self.lty(&ty)?;
                    let ok_ty = self.prog.resolve_ty(&args[0]);
                    let err_ty = self.prog.resolve_ty(&args[1]);
                    let tag_a = self.fresh_tmp();
                    let tag_b = self.fresh_tmp();
                    self.ins(&format!(
                        "{} = extractvalue {} {}, 0",
                        tag_a, lty, a
                    ));
                    self.ins(&format!(
                        "{} = extractvalue {} {}, 0",
                        tag_b, lty, b
                    ));
                    let mut acc = self.fresh_tmp();
                    self.ins(&format!(
                        "{} = icmp eq i32 {}, {}",
                        acc, tag_a, tag_b
                    ));
                    for (idx, fty) in [(1usize, ok_ty), (2usize, err_ty)] {
                        if matches!(
                            self.prog.resolve_ty(&fty),
                            Ty::Unit | Ty::Never
                        ) {
                            continue;
                        }
                        let ta = self.fresh_tmp();
                        let tb = self.fresh_tmp();
                        self.ins(&format!(
                            "{} = extractvalue {} {}, {}",
                            ta, lty, a, idx
                        ));
                        self.ins(&format!(
                            "{} = extractvalue {} {}, {}",
                            tb, lty, b, idx
                        ));
                        let c = self.emit_eq_cond(&fty, &ta, &tb)?;
                        let next = self.fresh_tmp();
                        self.ins(&format!(
                            "{} = and i1 {}, {}",
                            next, acc, c
                        ));
                        acc = next;
                    }
                    return Ok(acc);
                }
                let (_, bp) = named_blueprint(self.prog, &ty, "equality")?;
                let lty = self.lty(&ty)?;
                let mut acc: Option<String> = None;
                let add = |slf: &mut Self, acc: &mut Option<String>, c: String| {
                    *acc = match acc.take() {
                        None => Some(c),
                        Some(prev) => {
                            let tmp = slf.fresh_tmp();
                            slf.ins(&format!("{} = and i1 {}, {}", tmp, prev, c));
                            Some(tmp)
                        }
                    };
                };
                match &bp.kind {
                    BlueprintKindInfo::Record(fields) => {
                        for (i, f) in fields.iter().enumerate() {
                            let fty = self.prog.resolve_ty(&f.ty);
                            let ta = self.fresh_tmp();
                            let tb = self.fresh_tmp();
                            self.ins(&format!(
                                "{} = extractvalue {} {}, {}",
                                ta, lty, a, i
                            ));
                            self.ins(&format!(
                                "{} = extractvalue {} {}, {}",
                                tb, lty, b, i
                            ));
                            let c = self.emit_eq_cond(&fty, &ta, &tb)?;
                            add(self, &mut acc, c);
                        }
                    }
                    BlueprintKindInfo::Choice(cases) => {
                        let tag_a = self.fresh_tmp();
                        let tag_b = self.fresh_tmp();
                        self.ins(&format!(
                            "{} = extractvalue {} {}, 0",
                            tag_a, lty, a
                        ));
                        self.ins(&format!(
                            "{} = extractvalue {} {}, 0",
                            tag_b, lty, b
                        ));
                        let tag_eq = self.fresh_tmp();
                        self.ins(&format!(
                            "{} = icmp eq i32 {}, {}",
                            tag_eq, tag_a, tag_b
                        ));
                        add(self, &mut acc, tag_eq);
                        let mut slot = 1usize;
                        for c in cases {
                            for f in &c.fields {
                                let fty = self.prog.resolve_ty(&f.ty);
                                let ta = self.fresh_tmp();
                                let tb = self.fresh_tmp();
                                self.ins(&format!(
                                    "{} = extractvalue {} {}, {}",
                                    ta, lty, a, slot
                                ));
                                self.ins(&format!(
                                    "{} = extractvalue {} {}, {}",
                                    tb, lty, b, slot
                                ));
                                let ec = self.emit_eq_cond(&fty, &ta, &tb)?;
                                add(self, &mut acc, ec);
                                slot += 1;
                            }
                        }
                    }
                }
                Ok(acc.unwrap_or_else(|| "true".to_string()))
            }
            other => Err(format!(
                "direct LLVM backend does not support equality on {}",
                ty_display(other)
            )),
        }
    }

    fn emit_list_eq(&mut self, elem: &Ty, a: &str, b: &str) -> Result<String, String> {
        let elem = self.prog.resolve_ty(elem);
        let (_, lty, _key) = self.ensure_list(&elem)?;
        let elem_lty = self.lty(&elem)?;
        let data_a = self.fresh_tmp();
        let len_a = self.fresh_tmp();
        let data_b = self.fresh_tmp();
        let len_b = self.fresh_tmp();
        self.ins(&format!("{} = extractvalue {} {}, 0", data_a, lty, a));
        self.ins(&format!("{} = extractvalue {} {}, 1", len_a, lty, a));
        self.ins(&format!("{} = extractvalue {} {}, 0", data_b, lty, b));
        self.ins(&format!("{} = extractvalue {} {}, 1", len_b, lty, b));
        let result_ptr = self.alloc_alloca(&Ty::Bool)?;
        let idx_ptr = self.alloc_alloca(&Ty::i64())?;
        self.entry_allocas.push_str(&format!(
            "  {} = alloca i1\n  {} = alloca i64\n",
            result_ptr, idx_ptr
        ));
        let len_eq = self.fresh_tmp();
        self.ins(&format!(
            "{} = icmp eq i64 {}, {}",
            len_eq, len_a, len_b
        ));
        self.ins(&format!("store i1 {}, ptr {}", len_eq, result_ptr));
        self.ins(&format!("store i64 0, ptr {}", idx_ptr));
        let cond_l = self.fresh_label("list_eq_cond");
        let body_l = self.fresh_label("list_eq_body");
        let done_l = self.fresh_label("list_eq_done");
        self.emit_term(&format!(
            "br i1 {}, label %{}, label %{}",
            len_eq, cond_l, done_l
        ));
        self.emit_label(&cond_l);
        let iv = self.fresh_tmp();
        let cmp = self.fresh_tmp();
        self.ins(&format!("{} = load i64, ptr {}", iv, idx_ptr));
        self.ins(&format!("{} = icmp slt i64 {}, {}", cmp, iv, len_a));
        self.emit_term(&format!(
            "br i1 {}, label %{}, label %{}",
            cmp, body_l, done_l
        ));
        self.emit_label(&body_l);
        let slot_a = self.fresh_tmp();
        let ea = self.fresh_tmp();
        let slot_b = self.fresh_tmp();
        let eb = self.fresh_tmp();
        self.ins(&format!(
            "{} = getelementptr {}, ptr {}, i64 {}",
            slot_a, elem_lty, data_a, iv
        ));
        self.ins(&format!("{} = load {}, ptr {}", ea, elem_lty, slot_a));
        self.ins(&format!(
            "{} = getelementptr {}, ptr {}, i64 {}",
            slot_b, elem_lty, data_b, iv
        ));
        self.ins(&format!("{} = load {}, ptr {}", eb, elem_lty, slot_b));
        let ec = self.emit_eq_cond(&elem, &ea, &eb)?;
        let prev = self.fresh_tmp();
        self.ins(&format!("{} = load i1, ptr {}", prev, result_ptr));
        let acc = self.fresh_tmp();
        self.ins(&format!("{} = and i1 {}, {}", acc, prev, ec));
        self.ins(&format!("store i1 {}, ptr {}", acc, result_ptr));
        let nxt = self.fresh_tmp();
        self.ins(&format!("{} = add i64 {}, 1", nxt, iv));
        self.ins(&format!("store i64 {}, ptr {}", nxt, idx_ptr));
        self.emit_term(&format!("br label %{}", cond_l));
        self.emit_label(&done_l);
        let rv = self.fresh_tmp();
        self.ins(&format!("{} = load i1, ptr {}", rv, result_ptr));
        Ok(rv)
    }

    fn lower_bool_short(&mut self, name: &str, args: &[Expr]) -> Result<Option<Val>, String> {
        let a = self
            .lower_expr(&args[0])?
            .ok_or_else(|| format!("'{}' expects Bool values", name))?;
        let a = self.coerce(a, &Ty::Bool)?;
        let rhs_l = self.fresh_label("bool_rhs");
        let merge_l = self.fresh_label("bool_merge");
        if name == "and" {
            self.emit_term(&format!(
                "br i1 {}, label %{}, label %{}",
                a.repr, rhs_l, merge_l
            ));
        } else {
            self.emit_term(&format!(
                "br i1 {}, label %{}, label %{}",
                a.repr, merge_l, rhs_l
            ));
        }
        let short_end = self.cur_label.clone();
        self.emit_label(&rhs_l);
        let b = self
            .lower_expr(&args[1])?
            .ok_or_else(|| format!("'{}' expects a Bool value", name))?;
        let b = self.coerce(b, &Ty::Bool)?;
        let rhs_end = self.cur_label.clone();
        self.emit_term(&format!("br label %{}", merge_l));
        self.emit_label(&merge_l);
        let short_val = if name == "and" { "false" } else { "true" };
        let tmp = self.fresh_tmp();
        self.ins(&format!(
            "{} = phi i1 [ {}, %{} ], [ {}, %{} ]",
            tmp, short_val, short_end, b.repr, rhs_end
        ));
        Ok(Some(Val { repr: tmp, ty: Ty::Bool }))
    }

    fn lower_minmax(
        &mut self,
        call: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<Val>, String> {
        let rty = self.prog.resolve_ty(&self.prog.expr_type(call.id));
        if let Ty::Float(fw) = &rty {
            let ft = llvm_float_ty(*fw);
            let a = self
                .lower_expr(&args[0])?
                .ok_or_else(|| format!("'{}' expects a value", name))?;
            let a = self.coerce(a, &rty)?;
            if name == "abs" {
                let zero = float_lit_repr(0.0, *fw)?;
                let cmp = self.fresh_tmp();
                let neg = self.fresh_tmp();
                let tmp = self.fresh_tmp();
                self.ins(&format!("{} = fcmp olt {} {}, {}", cmp, ft, a.repr, zero));
                self.ins(&format!("{} = fneg {} {}", neg, ft, a.repr));
                self.ins(&format!(
                    "{} = select i1 {}, {} {}, {} {}",
                    tmp, cmp, ft, neg, ft, a.repr
                ));
                return Ok(Some(Val { repr: tmp, ty: rty }));
            }
            let b = self
                .lower_expr(&args[1])?
                .ok_or_else(|| format!("'{}' expects values", name))?;
            let b = self.coerce(b, &rty)?;
            let pred = if name == "min" { "olt" } else { "ogt" };
            let cmp = self.fresh_tmp();
            let tmp = self.fresh_tmp();
            self.ins(&format!(
                "{} = fcmp {} {} {}, {}",
                cmp, pred, ft, a.repr, b.repr
            ));
            self.ins(&format!(
                "{} = select i1 {}, {} {}, {} {}",
                tmp, cmp, ft, a.repr, ft, b.repr
            ));
            return Ok(Some(Val { repr: tmp, ty: rty }));
        }
        let w = match &rty {
            Ty::Int(w) => *w,
            _ => return Err(format!("'{}' expects a number", name)),
        };
        let t = llvm_int_ty(w);
        let a = self
            .lower_expr(&args[0])?
            .ok_or_else(|| format!("'{}' expects a value", name))?;
        if name == "abs" {
            let a = self.coerce(a, &rty)?;
            let zero = "0".to_string();
            let cmp = self.fresh_tmp();
            let op = if w.signed() { "slt" } else { "ult" };
            self.ins(&format!("{} = icmp {} {} {}, {}", cmp, op, t, a.repr, zero));
            let neg_l = self.fresh_label("abs_neg");
            let merge_l = self.fresh_label("abs_merge");
            self.emit_term(&format!(
                "br i1 {}, label %{}, label %{}",
                cmp, neg_l, merge_l
            ));
            let pos_end = self.cur_label.clone();
            self.emit_label(&neg_l);
            let neg = self.emit_checked_binop(
                if w.signed() { "ssub" } else { "usub" },
                &zero,
                &a.repr,
                w,
                &rty,
            )?;
            let neg_end = self.cur_label.clone();
            self.emit_term(&format!("br label %{}", merge_l));
            self.emit_label(&merge_l);
            let tmp = self.fresh_tmp();
            self.ins(&format!(
                "{} = phi {} [ {}, %{} ], [ {}, %{} ]",
                tmp, t, a.repr, pos_end, neg.repr, neg_end
            ));
            return Ok(Some(Val { repr: tmp, ty: rty }));
        }
        let b = self
            .lower_expr(&args[1])?
            .ok_or_else(|| format!("'{}' expects values", name))?;
        let a = self.coerce(a, &rty)?;
        let b = self.coerce(b, &rty)?;
        let cmp = self.fresh_tmp();
        let op = match (name, w.signed()) {
            ("min", true) => "slt",
            ("min", false) => "ult",
            ("max", true) => "sgt",
            ("max", false) => "ugt",
            _ => unreachable!(),
        };
        self.ins(&format!("{} = icmp {} {} {}, {}", cmp, op, t, a.repr, b.repr));
        let pick_a = self.fresh_label("pick_a");
        let pick_b = self.fresh_label("pick_b");
        let merge_l = self.fresh_label("minmax_merge");
        self.emit_term(&format!(
            "br i1 {}, label %{}, label %{}",
            cmp, pick_a, pick_b
        ));
        let a_end = pick_a.clone();
        self.emit_label(&pick_a);
        self.emit_term(&format!("br label %{}", merge_l));
        self.emit_label(&pick_b);
        let b_end = pick_b.clone();
        self.emit_term(&format!("br label %{}", merge_l));
        self.emit_label(&merge_l);
        let tmp = self.fresh_tmp();
        self.ins(&format!(
            "{} = phi {} [ {}, %{} ], [ {}, %{} ]",
            tmp, t, a.repr, a_end, b.repr, b_end
        ));
        Ok(Some(Val { repr: tmp, ty: rty }))
    }
}
