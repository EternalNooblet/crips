//! Minimal Language Server Protocol server over stdio (JSON-RPC 2.0 / LSP 3.17 subset).
//! Supports: initialize, shutdown, exit, textDocument didOpen/didChange/didClose with
//! publishDiagnostics from the real type + ownership checker, documentFormatting, hover,
//! definition, references, prepareRename/rename, documentSymbol, and completion.

use crate::ast::{BlueprintKind, Expr, ExprKind, FileAst, Item, Mode, Param, Pattern};
use crate::sexpr::Span;
use crate::tools;
use crate::ty::{ty_display, BlueprintInfo, BlueprintKindInfo, FnSig, ParamInfo, Resolve, Ty};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, BufRead, Read, Write};

#[derive(Clone, Debug)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_arr(&self) -> Option<&[J]> {
        match self {
            J::Arr(a) => Some(a),
            _ => None,
        }
    }
    fn as_num(&self) -> Option<f64> {
        match self {
            J::Num(n) => Some(*n),
            _ => None,
        }
    }
    fn as_bool(&self) -> Option<bool> {
        match self {
            J::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> P<'a> {
    fn skip(&mut self) {
        while self.i < self.b.len() && (self.b[self.i] as char).is_whitespace() {
            self.i += 1;
        }
    }
    fn parse(&mut self) -> Option<J> {
        self.skip();
        if self.i >= self.b.len() {
            return None;
        }
        match self.b[self.i] {
            b'{' => {
                self.i += 1;
                let mut pairs = Vec::new();
                loop {
                    self.skip();
                    if self.i >= self.b.len() {
                        return None;
                    }
                    if self.b[self.i] == b'}' {
                        self.i += 1;
                        break;
                    }
                    let key = match self.parse()? {
                        J::Str(s) => s,
                        _ => return None,
                    };
                    self.skip();
                    if self.i >= self.b.len() || self.b[self.i] != b':' {
                        return None;
                    }
                    self.i += 1;
                    let val = self.parse()?;
                    pairs.push((key, val));
                    self.skip();
                    if self.i < self.b.len() && self.b[self.i] == b',' {
                        self.i += 1;
                    }
                }
                Some(J::Obj(pairs))
            }
            b'[' => {
                self.i += 1;
                let mut arr = Vec::new();
                loop {
                    self.skip();
                    if self.i >= self.b.len() {
                        return None;
                    }
                    if self.b[self.i] == b']' {
                        self.i += 1;
                        break;
                    }
                    arr.push(self.parse()?);
                    self.skip();
                    if self.i < self.b.len() && self.b[self.i] == b',' {
                        self.i += 1;
                    }
                }
                Some(J::Arr(arr))
            }
            b'"' => {
                self.i += 1;
                let mut s = String::new();
                while self.i < self.b.len() {
                    let c = self.b[self.i];
                    self.i += 1;
                    if c == b'"' {
                        return Some(J::Str(s));
                    }
                    if c == b'\\' {
                        if self.i >= self.b.len() {
                            return None;
                        }
                        let e = self.b[self.i];
                        self.i += 1;
                        match e {
                            b'"' => s.push('"'),
                            b'\\' => s.push('\\'),
                            b'/' => s.push('/'),
                            b'n' => s.push('\n'),
                            b'r' => s.push('\r'),
                            b't' => s.push('\t'),
                            b'b' => s.push('\u{0008}'),
                            b'f' => s.push('\u{000c}'),
                            b'u' => {
                                if self.i + 4 > self.b.len() {
                                    return None;
                                }
                                let hex = std::str::from_utf8(&self.b[self.i..self.i + 4]).ok()?;
                                let code = u32::from_str_radix(hex, 16).ok()?;
                                self.i += 4;
                                // handle surrogate pairs
                                if (0xD800..=0xDBFF).contains(&code) && self.i + 6 <= self.b.len() && self.b[self.i] == b'\\' && self.b[self.i + 1] == b'u' {
                                    let hex2 = std::str::from_utf8(&self.b[self.i + 2..self.i + 6]).ok()?;
                                    let low = u32::from_str_radix(hex2, 16).ok()?;
                                    self.i += 6;
                                    let combined = 0x10000 + (((code - 0xD800) << 10) | (low - 0xDC00));
                                    if let Some(ch) = char::from_u32(combined) {
                                        s.push(ch);
                                    }
                                } else if let Some(ch) = char::from_u32(code) {
                                    s.push(ch);
                                }
                            }
                            _ => s.push(e as char),
                        }
                    } else {
                        // decode UTF-8 sequence
                        let start = self.i - 1;
                        let blen = if c < 0x80 { 1 } else if c < 0xE0 { 2 } else if c < 0xF0 { 3 } else { 4 };
                        let end = (start + blen).min(self.b.len());
                        if let Ok(st) = std::str::from_utf8(&self.b[start..end]) {
                            s.push_str(st);
                            self.i = end;
                        }
                    }
                }
                None
            }
            b't' => {
                if self.b[self.i..].starts_with(b"true") {
                    self.i += 4;
                    Some(J::Bool(true))
                } else {
                    None
                }
            }
            b'f' => {
                if self.b[self.i..].starts_with(b"false") {
                    self.i += 5;
                    Some(J::Bool(false))
                } else {
                    None
                }
            }
            b'n' => {
                if self.b[self.i..].starts_with(b"null") {
                    self.i += 4;
                    Some(J::Null)
                } else {
                    None
                }
            }
            _ => {
                let start = self.i;
                while self.i < self.b.len() && matches!(self.b[self.i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
                    self.i += 1;
                }
                let st = std::str::from_utf8(&self.b[start..self.i]).ok()?;
                st.parse::<f64>().ok().map(J::Num)
            }
        }
    }
}

fn send(out: &mut dyn Write, body: &str) {
    let _ = write!(out, "Content-Length: {}\r\n\r\n{}", body.as_bytes().len(), body);
    let _ = out.flush();
}

fn diagnostic_json(file: &str, prog: &crate::check::ProgramInfo) -> String {
    let mut items = Vec::new();
    for d in &prog.diagnostics {
        let line = d.line.saturating_sub(1);
        let col = d.col.saturating_sub(1);
        items.push(format!(
            "{{\"range\":{{\"start\":{{\"line\":{},\"character\":{}}},\"end\":{{\"line\":{},\"character\":{}}}}},\"severity\":{},\"source\":\"crips\",\"message\":\"{}\"}}",
            line,
            col,
            line,
            col + 1,
            if d.level == crate::ty::Level::Error { 1 } else { 2 },
            json_escape(&format!("{}: {}", file, d.message))
        ));
    }
    format!("[{}]", items.join(","))
}

const KEYWORDS: &[&str] = &[
    "set", "export", "use", "as", "blueprint", "case", "cane", "unsafe-cane", "contract",
    "implement", "const", "static", "test", "extern", "where", "or", "let", "var", "put!", "get",
    "if", "match", "when", "do", "while", "loop", "for", "break", "continue", "return", "unsafe",
    "spawn", "await", "true", "false", "unit", "view", "edit", "take", "any", "->", "_", "macro",
    "syntax",
];

const BUILTINS: &[&str] = &[
    "+", "-", "*", "/", "%", "<", "<=", ">", ">=", "==", "!=", "and", "or", "not", "min", "max",
    "abs", "format", "text-len", "text-concat", "text-slice", "text-split", "text-contains",
    "text-starts-with", "text-ends-with", "text-trim", "char-code", "text-from-char", "int->text",
    "float->text", "parse-int", "parse-float", "print", "println", "eprintln", "read-file",
    "write-file", "args", "len", "empty?", "list", "at", "set-at!", "push!", "pop!", "clear!",
    "box", "clone", "range", "panic", "assert", "problem", "with-context", "debug", "concat",
    "slice", "bytes-zero", "bytes-filled", "to-i64", "to-u64", "to-usize", "to-u8", "to-f64",
    "to-f32", "to-i32", "to-u32", "&", "|", "^", "<<", ">>", "text-concat-many", "read-text!",
    "write-text!", "system",
];

const BUILTIN_TYPES: &[&str] = &[
    "Int", "Float", "Bool", "Char", "Text", "Bytes", "Unit", "Never", "U8", "U16", "U32", "U64",
    "I8", "I16", "I32", "I64", "F32", "F64", "USize", "ISize", "Byte", "String",
];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum SymKey {
    Top(String),
    Case(String, String),
    Method(String, String),
    Test(String, String),
    Local(String),
    Builtin(String),
    Unknown(String),
}

#[derive(Clone, Debug)]
struct SymMeta {
    name: String,
    full: String,
    kind: String,
    signature: String,
    ownership: Option<String>,
    renameable: bool,
    completion_kind: u32,
}

#[derive(Clone, Debug)]
struct Tok {
    text: String,
    line: u32,
    col: u32,
    len: usize,
}

#[derive(Clone, Debug)]
struct Occ {
    key: SymKey,
    name: String,
    line: u32,
    col: u32,
    len: usize,
    is_def: bool,
}

#[derive(Clone, Debug)]
struct OccLite {
    text: String,
    line: u32,
    col: u32,
    len: usize,
    is_def: bool,
}

#[derive(Clone, Debug)]
struct Loc {
    file: String,
    line: u32,
    col: u32,
    len: usize,
}

#[derive(Clone, Debug)]
struct Edit {
    line: u32,
    col: u32,
    len: usize,
    new_text: String,
}

struct DocIndex {
    tokens: Vec<Tok>,
    occs: Vec<Occ>,
    defs: HashMap<SymKey, Vec<Loc>>,
    metas: HashMap<SymKey, SymMeta>,
    local_names: Vec<(String, SymKey)>,
    set_name: String,
}

fn loc_range_json(line: u32, col: u32, len: usize) -> String {
    let l = line.saturating_sub(1);
    let c = col.saturating_sub(1);
    format!(
        "{{\"start\":{{\"line\":{},\"character\":{}}},\"end\":{{\"line\":{},\"character\":{}}}}}",
        l,
        c,
        l,
        c + len as u32
    )
}

fn range_between_json(l1: u32, c1: u32, l2: u32, c2: u32) -> String {
    format!(
        "{{\"start\":{{\"line\":{},\"character\":{}}},\"end\":{{\"line\":{},\"character\":{}}}}}",
        l1.saturating_sub(1),
        c1.saturating_sub(1),
        l2.saturating_sub(1),
        c2.saturating_sub(1)
    )
}

fn location_json(uri: &str, line: u32, col: u32, len: usize) -> String {
    format!(
        "{{\"uri\":\"{}\",\"range\":{}}}",
        json_escape(uri),
        loc_range_json(line, col, len)
    )
}

fn lex_tokens(src: &str) -> Vec<Tok> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut line = 1u32;
    let mut col = 1u32;
    let advance = |i: &mut usize, line: &mut u32, col: &mut u32, chars: &[char]| {
        if *i < chars.len() {
            if chars[*i] == '\n' {
                *line += 1;
                *col = 1;
            } else {
                *col += 1;
            }
            *i += 1;
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            advance(&mut i, &mut line, &mut col, &chars);
            continue;
        }
        if c == ';' {
            while i < chars.len() && chars[i] != '\n' {
                advance(&mut i, &mut line, &mut col, &chars);
            }
            continue;
        }
        if c == '"' {
            advance(&mut i, &mut line, &mut col, &chars);
            while i < chars.len() {
                let ch = chars[i];
                advance(&mut i, &mut line, &mut col, &chars);
                if ch == '\\' {
                    if i < chars.len() {
                        advance(&mut i, &mut line, &mut col, &chars);
                    }
                } else if ch == '"' {
                    break;
                }
            }
            continue;
        }
        if c == '#' && i + 1 < chars.len() && chars[i + 1] == '\\' {
            advance(&mut i, &mut line, &mut col, &chars);
            advance(&mut i, &mut line, &mut col, &chars);
            if i < chars.len() && chars[i].is_alphabetic() {
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-')
                {
                    advance(&mut i, &mut line, &mut col, &chars);
                }
            } else if i < chars.len() {
                advance(&mut i, &mut line, &mut col, &chars);
            }
            continue;
        }
        if c == '#' && i + 2 < chars.len() && chars[i + 1] == 'b' && chars[i + 2] == '"' {
            advance(&mut i, &mut line, &mut col, &chars);
            advance(&mut i, &mut line, &mut col, &chars);
            advance(&mut i, &mut line, &mut col, &chars);
            while i < chars.len() {
                let ch = chars[i];
                advance(&mut i, &mut line, &mut col, &chars);
                if ch == '\\' {
                    if i < chars.len() {
                        advance(&mut i, &mut line, &mut col, &chars);
                    }
                } else if ch == '"' {
                    break;
                }
            }
            continue;
        }
        if matches!(c, '(' | ')' | '\'' | '`' | ',') {
            advance(&mut i, &mut line, &mut col, &chars);
            continue;
        }
        let start_line = line;
        let start_col = col;
        let mut text = String::new();
        while i < chars.len() {
            let ch = chars[i];
            if ch.is_whitespace() || matches!(ch, '(' | ')' | '"' | ';') {
                break;
            }
            text.push(ch);
            advance(&mut i, &mut line, &mut col, &chars);
        }
        if !text.is_empty() {
            let len = text.chars().count();
            out.push(Tok { text, line: start_line, col: start_col, len });
        } else {
            advance(&mut i, &mut line, &mut col, &chars);
        }
    }
    out
}

fn first_token_at_or_after(tokens: &[Tok], line: u32, col: u32) -> usize {
    let mut i = 0usize;
    while i < tokens.len() && (tokens[i].line, tokens[i].col) < (line, col) {
        i += 1;
    }
    i
}

fn token_at_start(tokens: &[Tok], span: Span) -> Option<usize> {
    let i = first_token_at_or_after(tokens, span.line, span.col);
    if i < tokens.len() && tokens[i].line == span.line && tokens[i].col == span.col {
        Some(i)
    } else {
        None
    }
}

fn find_token_after_name(tokens: &[Tok], span: Span, name: &str, skip: usize) -> Option<usize> {
    let mut i = first_token_at_or_after(tokens, span.line, span.col);
    let mut skipped = 0usize;
    let limit = (i + 256).min(tokens.len());
    while i < limit {
        if skipped < skip {
            skipped += 1;
            i += 1;
            continue;
        }
        if tokens[i].text == name {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn token_at_position(tokens: &[Tok], line0: u32, col0: u32) -> Option<usize> {
    let line = line0 + 1;
    let col = col0 + 1;
    for (i, t) in tokens.iter().enumerate() {
        if t.line == line && col >= t.col && col < t.col + t.len as u32 {
            return Some(i);
        }
    }
    None
}

fn format_type_mode(mode: Mode, ty: &str) -> String {
    match mode {
        Mode::View => format!("(view {})", ty),
        Mode::Edit => format!("(edit {})", ty),
        Mode::Take => format!("(take {})", ty),
    }
}

fn param_type_with_mode(prog: &crate::check::ProgramInfo, mode: Mode, ty: &Ty) -> String {
    format_type_mode(mode, &ty_display(&prog.resolve_ty(ty)))
}

fn cane_signature(
    prog: &crate::check::ProgramInfo,
    name: &str,
    type_params: &[String],
    sig: &FnSig,
) -> String {
    let header = if type_params.is_empty() {
        name.to_string()
    } else {
        format!("({} {})", name, type_params.join(" "))
    };
    let ps = sig
        .params
        .iter()
        .map(|p| format!("({} {})", p.name, param_type_with_mode(prog, p.mode, &p.ty)))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "(cane {} ({}) -> {})",
        header,
        ps,
        ty_display(&prog.resolve_ty(&sig.ret))
    )
}

fn ownership_from_sig(sig: &FnSig) -> String {
    sig.params
        .iter()
        .map(|p| format!("{}: {}", p.name, p.mode.name()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn blueprint_signature(prog: &crate::check::ProgramInfo, bp: &BlueprintInfo) -> String {
    let header = if bp.type_params.is_empty() {
        bp.short.clone()
    } else {
        format!("({} {})", bp.short, bp.type_params.join(" "))
    };
    match &bp.kind {
        BlueprintKindInfo::Record(fields) => {
            let fs = fields
                .iter()
                .map(|f| format!("({} {})", f.name, ty_display(&prog.resolve_ty(&f.ty))))
                .collect::<Vec<_>>()
                .join(" ");
            if fs.is_empty() {
                format!("(blueprint {})", header)
            } else {
                format!("(blueprint {} {})", header, fs)
            }
        }
        BlueprintKindInfo::Choice(cases) => {
            let cs = cases
                .iter()
                .map(|c| {
                    let fs = c
                        .fields
                        .iter()
                        .map(|f| format!("({} {})", f.name, ty_display(&prog.resolve_ty(&f.ty))))
                        .collect::<Vec<_>>()
                        .join(" ");
                    if fs.is_empty() {
                        format!("(case {})", c.name)
                    } else {
                        format!("(case {} {})", c.name, fs)
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            format!("(blueprint {} {})", header, cs)
        }
    }
}

fn build_global_meta(prog: &crate::check::ProgramInfo) -> HashMap<SymKey, SymMeta> {
    let mut m: HashMap<SymKey, SymMeta> = HashMap::new();
    for (canon, c) in &prog.canes {
        let sig = cane_signature(prog, &c.short, &c.type_params, &c.sig);
        let ownership = ownership_from_sig(&c.sig);
        let kind = if c.is_extern {
            "extern cane"
        } else if c.is_unsafe {
            "unsafe cane"
        } else {
            "cane"
        };
        m.insert(
            SymKey::Top(canon.clone()),
            SymMeta {
                name: c.short.clone(),
                full: canon.clone(),
                kind: kind.to_string(),
                signature: sig,
                ownership: if ownership.is_empty() { None } else { Some(ownership) },
                renameable: true,
                completion_kind: 3,
            },
        );
    }
    for (canon, bp) in &prog.blueprints {
        let sig = blueprint_signature(prog, bp);
        m.insert(
            SymKey::Top(canon.clone()),
            SymMeta {
                name: bp.short.clone(),
                full: canon.clone(),
                kind: "blueprint".to_string(),
                signature: sig,
                ownership: None,
                renameable: true,
                completion_kind: 22,
            },
        );
        if let BlueprintKindInfo::Choice(cases) = &bp.kind {
            for c in cases {
                let fields = c
                    .fields
                    .iter()
                    .map(|f| format!("({} {})", f.name, ty_display(&prog.resolve_ty(&f.ty))))
                    .collect::<Vec<_>>()
                    .join(" ");
                let sig = if fields.is_empty() {
                    format!("(case {})", c.name)
                } else {
                    format!("(case {} {})", c.name, fields)
                };
                m.insert(
                    SymKey::Case(canon.clone(), c.name.clone()),
                    SymMeta {
                        name: c.name.clone(),
                        full: format!("{}::{}", canon, c.name),
                        kind: "constructor".to_string(),
                        signature: sig,
                        ownership: Some("take".to_string()),
                        renameable: true,
                        completion_kind: 4,
                    },
                );
            }
        }
    }
    for (canon, c) in &prog.contracts {
        let header = if c.type_params.is_empty() {
            c.short.clone()
        } else {
            format!("({} {})", c.short, c.type_params.join(" "))
        };
        let methods = c
            .methods
            .iter()
            .map(|mm| mm.name.clone())
            .collect::<Vec<_>>()
            .join(" ");
        let sig = if methods.is_empty() {
            format!("(contract {})", header)
        } else {
            format!("(contract {} {})", header, methods)
        };
        m.insert(
            SymKey::Top(canon.clone()),
            SymMeta {
                name: c.short.clone(),
                full: canon.clone(),
                kind: "contract".to_string(),
                signature: sig,
                ownership: None,
                renameable: true,
                completion_kind: 8,
            },
        );
        for cm in &c.methods {
            let sig = cane_signature(prog, &cm.name, &[], &cm.sig);
            let ownership = ownership_from_sig(&cm.sig);
            m.insert(
                SymKey::Method(canon.clone(), cm.name.clone()),
                SymMeta {
                    name: cm.name.clone(),
                    full: format!("{}::{}", canon, cm.name),
                    kind: "contract method".to_string(),
                    signature: sig,
                    ownership: if ownership.is_empty() { None } else { Some(ownership) },
                    renameable: true,
                    completion_kind: 2,
                },
            );
        }
    }
    for imp in &prog.impls {
        for (mname, im) in &imp.methods {
            let key = SymKey::Method(imp.contract_canon.clone(), mname.clone());
            m.entry(key).or_insert_with(|| {
                let sig = cane_signature(prog, mname, &im.type_params, &im.sig);
                let ownership = ownership_from_sig(&im.sig);
                SymMeta {
                    name: mname.clone(),
                    full: format!("{}::{}", imp.contract_canon, mname),
                    kind: "contract method".to_string(),
                    signature: sig,
                    ownership: if ownership.is_empty() { None } else { Some(ownership) },
                    renameable: true,
                    completion_kind: 2,
                }
            });
        }
    }
    for (canon, c) in &prog.consts {
        let t = ty_display(&prog.resolve_ty(&c.ty));
        m.insert(
            SymKey::Top(canon.clone()),
            SymMeta {
                name: c.name.clone(),
                full: canon.clone(),
                kind: "const".to_string(),
                signature: format!("{}: {}", c.name, t),
                ownership: None,
                renameable: true,
                completion_kind: 21,
            },
        );
    }
    for (canon, c) in &prog.statics {
        let t = ty_display(&prog.resolve_ty(&c.ty));
        m.insert(
            SymKey::Top(canon.clone()),
            SymMeta {
                name: c.name.clone(),
                full: canon.clone(),
                kind: "static".to_string(),
                signature: format!("{}: {}", c.name, t),
                ownership: None,
                renameable: true,
                completion_kind: 6,
            },
        );
    }
    for t in &prog.tests {
        m.insert(
            SymKey::Test(t.file.clone(), t.name.clone()),
            SymMeta {
                name: t.name.clone(),
                full: format!("test \"{}\"", t.name),
                kind: "test".to_string(),
                signature: format!("(test \"{}\")", t.name),
                ownership: None,
                renameable: false,
                completion_kind: 3,
            },
        );
    }
    for b in BUILTINS {
        m.insert(
            SymKey::Builtin((*b).to_string()),
            SymMeta {
                name: (*b).to_string(),
                full: (*b).to_string(),
                kind: "builtin".to_string(),
                signature: format!("(builtin {})", b),
                ownership: None,
                renameable: false,
                completion_kind: 3,
            },
        );
    }
    for t in BUILTIN_TYPES {
        m.insert(
            SymKey::Builtin((*t).to_string()),
            SymMeta {
                name: (*t).to_string(),
                full: (*t).to_string(),
                kind: "builtin type".to_string(),
                signature: (*t).to_string(),
                ownership: None,
                renameable: false,
                completion_kind: 7,
            },
        );
    }
    m
}

fn resolve_name_key(prog: &crate::check::ProgramInfo, file_set: &str, name: &str) -> SymKey {
    if name.contains('.') {
        let k = SymKey::Top(name.to_string());
        if prog.canes.contains_key(name)
            || prog.blueprints.contains_key(name)
            || prog.contracts.contains_key(name)
            || prog.consts.contains_key(name)
            || prog.statics.contains_key(name)
        {
            return k;
        }
    }
    let set_canon = format!("{}.{}", file_set, name);
    if prog.canes.contains_key(&set_canon)
        || prog.blueprints.contains_key(&set_canon)
        || prog.contracts.contains_key(&set_canon)
        || prog.consts.contains_key(&set_canon)
        || prog.statics.contains_key(&set_canon)
    {
        return SymKey::Top(set_canon);
    }
    if let Some(c) = prog
        .canes
        .values()
        .find(|c| c.short == name || c.canon == name)
    {
        return SymKey::Top(c.canon.clone());
    }
    if let Some(b) = prog
        .blueprints
        .values()
        .find(|b| b.short == name || b.canon == name)
    {
        return SymKey::Top(b.canon.clone());
    }
    if let Some(c) = prog
        .contracts
        .values()
        .find(|c| c.short == name || c.canon == name)
    {
        return SymKey::Top(c.canon.clone());
    }
    if let Some(c) = prog.consts.values().find(|c| c.name == name || c.canon == name) {
        return SymKey::Top(c.canon.clone());
    }
    if let Some(c) = prog.statics.values().find(|c| c.name == name || c.canon == name) {
        return SymKey::Top(c.canon.clone());
    }
    if let Some(ci) = prog.constructors.get(name) {
        return match &ci.case {
            Some(c) => SymKey::Case(ci.bp_canon.clone(), c.clone()),
            None => SymKey::Top(ci.bp_canon.clone()),
        };
    }
    if BUILTINS.contains(&name) || BUILTIN_TYPES.contains(&name) {
        return SymKey::Builtin(name.to_string());
    }
    SymKey::Unknown(name.to_string())
}

struct IndexBuilder<'a> {
    prog: &'a crate::check::ProgramInfo,
    uri: String,
    file_set: String,
    tokens: Vec<Tok>,
    occs: Vec<Occ>,
    defs: HashMap<SymKey, Vec<Loc>>,
    metas: HashMap<SymKey, SymMeta>,
    local_names: Vec<(String, SymKey)>,
    scopes: Vec<HashMap<String, SymKey>>,
    next_local: u32,
}

impl<'a> IndexBuilder<'a> {
    fn new(
        prog: &'a crate::check::ProgramInfo,
        uri: &str,
        src: &str,
        file_set: &str,
    ) -> Self {
        IndexBuilder {
            prog,
            uri: uri.to_string(),
            file_set: file_set.to_string(),
            tokens: lex_tokens(src),
            occs: Vec::new(),
            defs: HashMap::new(),
            metas: HashMap::new(),
            local_names: Vec::new(),
            scopes: Vec::new(),
            next_local: 0,
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn bind(&mut self, name: String, key: SymKey) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, key);
        }
    }

    fn lookup(&self, name: &str) -> Option<SymKey> {
        for scope in self.scopes.iter().rev() {
            if let Some(k) = scope.get(name) {
                return Some(k.clone());
            }
        }
        None
    }

    fn add_occ_token(&mut self, key: SymKey, ti: usize, is_def: bool) {
        let t = match self.tokens.get(ti) {
            Some(t) => t.clone(),
            None => return,
        };
        if let Some(existing) = self
            .occs
            .iter_mut()
            .find(|o| o.key == key && o.line == t.line && o.col == t.col)
        {
            if is_def {
                existing.is_def = true;
            }
        } else {
            self.occs.push(Occ {
                key: key.clone(),
                name: t.text.clone(),
                line: t.line,
                col: t.col,
                len: t.len,
                is_def,
            });
        }
        if is_def {
            let loc = Loc {
                file: self.uri.clone(),
                line: t.line,
                col: t.col,
                len: t.len,
            };
            let v = self.defs.entry(key).or_default();
            if !v.iter().any(|x| x.line == loc.line && x.col == loc.col) {
                v.push(loc);
            }
        }
    }

    fn add_occ_span(&mut self, key: SymKey, name: &str, span: Span, is_def: bool) {
        let ti = token_at_start(&self.tokens, span)
            .or_else(|| find_token_after_name(&self.tokens, span, name, 0));
        if let Some(ti) = ti {
            self.add_occ_token(key, ti, is_def);
        }
    }

    fn new_local_at_token(
        &mut self,
        tok_idx: Option<usize>,
        name: &str,
        kind: &str,
        signature: &str,
        ownership: &str,
        completion_kind: u32,
    ) -> SymKey {
        self.next_local += 1;
        let (line, col) = tok_idx
            .and_then(|i| self.tokens.get(i))
            .map(|t| (t.line, t.col))
            .unwrap_or((0, 0));
        let key = SymKey::Local(format!(
            "{}:{}:{}#{}",
            self.uri, line, col, self.next_local
        ));
        let meta = SymMeta {
            name: name.to_string(),
            full: name.to_string(),
            kind: kind.to_string(),
            signature: signature.to_string(),
            ownership: if ownership.is_empty() {
                None
            } else {
                Some(ownership.to_string())
            },
            renameable: true,
            completion_kind,
        };
        self.metas.insert(key.clone(), meta);
        self.local_names.push((name.to_string(), key.clone()));
        if let Some(ti) = tok_idx {
            self.add_occ_token(key.clone(), ti, true);
        }
        key
    }

    fn index_params(&mut self, params: &[Param], sig_params: Option<&[ParamInfo]>) {
        for (i, p) in params.iter().enumerate() {
            let ty_str = if let Some(sp) = sig_params.and_then(|s| s.get(i)) {
                ty_display(&self.prog.resolve_ty(&sp.ty))
            } else {
                p.ty.name()
            };
            let sig = format!("{}: {}", p.name, format_type_mode(p.mode, &ty_str));
            let tok = find_token_after_name(&self.tokens, p.span, &p.name, 0);
            let key = self.new_local_at_token(
                tok,
                &p.name,
                "parameter",
                &sig,
                p.mode.name(),
                6,
            );
            self.bind(p.name.clone(), key);
        }
    }

    fn resolve_ctor_key(&self, name: &str) -> SymKey {
        if let Some(ci) = self.prog.constructors.get(name) {
            return match &ci.case {
                Some(c) => SymKey::Case(ci.bp_canon.clone(), c.clone()),
                None => SymKey::Top(ci.bp_canon.clone()),
            };
        }
        resolve_name_key(self.prog, &self.file_set, name)
    }

    fn map_resolve(&self, r: &Resolve, name: &str, span: Span) -> SymKey {
        match r {
            Resolve::Local { .. } => {
                if let Some((_, k)) = self.local_names.iter().rev().find(|(n, _)| n == name) {
                    k.clone()
                } else {
                    SymKey::Local(format!("{}:{}:{}#anon", self.uri, span.line, span.col))
                }
            }
            Resolve::Cane { canon } => SymKey::Top(canon.clone()),
            Resolve::Extern { name: n, .. } => resolve_name_key(self.prog, &self.file_set, n),
            Resolve::Constructor { blueprint, case, .. } => match case {
                Some(c) => SymKey::Case(blueprint.clone(), c.clone()),
                None => SymKey::Top(blueprint.clone()),
            },
            Resolve::Builtin(name) => SymKey::Builtin(name.clone()),
            Resolve::ContractMethod { contract, method, .. } => {
                let canon = self
                    .prog
                    .contract_by_short
                    .get(contract)
                    .cloned()
                    .unwrap_or_else(|| contract.clone());
                SymKey::Method(canon, method.clone())
            }
            Resolve::Const { canon } | Resolve::Static { canon } => {
                SymKey::Top(canon.clone())
            }
            Resolve::TypeName(n) => SymKey::Top(n.clone()),
        }
    }

    fn resolve_var_key(&self, e: &Expr, name: &str, parent_call: Option<u32>) -> SymKey {
        if let Some(k) = self.lookup(name) {
            return k;
        }
        if let Some(r) = self.prog.resolved.get(&e.id) {
            return self.map_resolve(r, name, e.span);
        }
        if let Some(pid) = parent_call {
            if let Some(r) = self.prog.resolved.get(&pid) {
                if matches!(r, Resolve::ContractMethod { .. }) {
                    return self.map_resolve(r, name, e.span);
                }
            }
        }
        resolve_name_key(self.prog, &self.file_set, name)
    }

    fn visit_pattern(&mut self, pat: &Pattern) {
        self.visit_pattern_inner(pat, false);
    }

    fn visit_pattern_inner(&mut self, pat: &Pattern, reuse: bool) {
        match pat {
            Pattern::Var(name, span) => {
                if reuse {
                    if let Some(key) = self.lookup(name) {
                        let ti = token_at_start(&self.tokens, *span)
                            .or_else(|| find_token_after_name(&self.tokens, *span, name, 0));
                        if let Some(ti) = ti {
                            self.add_occ_token(key, ti, true);
                        }
                        return;
                    }
                }
                let sig = format!("{}: unknown", name);
                let tok = token_at_start(&self.tokens, *span)
                    .or_else(|| find_token_after_name(&self.tokens, *span, name, 0));
                let key = self.new_local_at_token(
                    tok,
                    name,
                    "pattern binding",
                    &sig,
                    "take (immutable)",
                    6,
                );
                self.bind(name.clone(), key);
            }
            Pattern::Ctor(name, subpats, span) => {
                let key = self.resolve_ctor_key(name);
                let tok = find_token_after_name(&self.tokens, *span, name, 0);
                if let Some(ti) = tok {
                    self.add_occ_token(key, ti, false);
                }
                for p in subpats {
                    self.visit_pattern_inner(p, reuse);
                }
            }
            Pattern::Or(alts, _) => {
                for (i, a) in alts.iter().enumerate() {
                    self.visit_pattern_inner(a, reuse || i > 0);
                }
            }
            _ => {}
        }
    }

    fn visit_body(&mut self, body: &[Expr]) {
        for e in body {
            self.visit_expr(e, None);
        }
    }

    fn visit_expr(&mut self, e: &Expr, parent_call: Option<u32>) {
        match &e.kind {
            ExprKind::Unit
            | ExprKind::Bool(_)
            | ExprKind::Int(_, _)
            | ExprKind::Float(_, _)
            | ExprKind::Char(_)
            | ExprKind::Text(_)
            | ExprKind::Bytes(_)
            | ExprKind::Continue => {}
            ExprKind::Var(name) => {
                let key = self.resolve_var_key(e, name, parent_call);
                self.add_occ_span(key, name, e.span, false);
            }
            ExprKind::Call(callee, args) => {
                if let ExprKind::Var(name) = &callee.kind {
                    let key = self.resolve_var_key(callee, name, Some(e.id));
                    self.add_occ_span(key, name, callee.span, false);
                } else {
                    self.visit_expr(callee, None);
                }
                for a in args {
                    self.visit_expr(a, None);
                }
            }
            ExprKind::Let {
                mutable,
                name,
                ty: _,
                value,
            } => {
                self.visit_expr(value, None);
                let declared_ty = self
                    .prog
                    .let_decl_ty
                    .get(&e.id)
                    .map(|t| self.prog.resolve_ty(t));
                let value_ty = self
                    .prog
                    .expr_ty
                    .get(&value.id)
                    .map(|t| self.prog.resolve_ty(t));
                let final_ty = declared_ty.or(value_ty).unwrap_or(Ty::Error);
                let sig = format!("{}: {}", name, ty_display(&final_ty));
                let own = if *mutable {
                    "take (mutable)"
                } else {
                    "take (immutable)"
                };
                let tok = find_token_after_name(&self.tokens, e.span, name, 1);
                let key = self.new_local_at_token(
                    tok,
                    name,
                    if *mutable { "mutable local" } else { "local" },
                    &sig,
                    own,
                    6,
                );
                self.bind(name.clone(), key);
            }
            ExprKind::Put {
                object,
                field: _,
                value,
            } => {
                self.visit_expr(value, None);
                if let Some(ti) = find_token_after_name(&self.tokens, e.span, object, 1) {
                    let key = self
                        .lookup(object)
                        .unwrap_or_else(|| resolve_name_key(self.prog, &self.file_set, object));
                    self.add_occ_token(key, ti, false);
                }
            }
            ExprKind::Get { object, field: _ } => {
                self.visit_expr(object, None);
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.visit_expr(cond, None);
                self.visit_expr(then_branch, None);
                self.visit_expr(else_branch, None);
            }
            ExprKind::Do(body) => {
                self.push_scope();
                self.visit_body(body);
                self.pop_scope();
            }
            ExprKind::Match { scrutinee, arms } => {
                self.visit_expr(scrutinee, None);
                for arm in arms {
                    self.push_scope();
                    self.visit_pattern(&arm.pattern);
                    if let Some(g) = &arm.guard {
                        self.visit_expr(g, None);
                    }
                    self.visit_body(&arm.body);
                    self.pop_scope();
                }
            }
            ExprKind::While { cond, body } => {
                self.visit_expr(cond, None);
                self.push_scope();
                self.visit_body(body);
                self.pop_scope();
            }
            ExprKind::Loop { body } => {
                self.push_scope();
                self.visit_body(body);
                self.pop_scope();
            }
            ExprKind::For {
                pattern,
                iter,
                body,
            } => {
                self.visit_expr(iter, None);
                self.push_scope();
                self.visit_pattern(pattern);
                self.visit_body(body);
                self.pop_scope();
            }
            ExprKind::Break(v) => {
                if let Some(v) = v {
                    self.visit_expr(v, None);
                }
            }
            ExprKind::Return(v) => {
                if let Some(v) = v {
                    self.visit_expr(v, None);
                }
            }
            ExprKind::Lambda {
                params,
                ret: _,
                wheres: _,
                body,
            } => {
                let sig_ps = match self
                    .prog
                    .expr_ty
                    .get(&e.id)
                    .map(|t| self.prog.resolve_ty(t))
                {
                    Some(Ty::Cane(ps, _)) => Some(ps),
                    _ => None,
                };
                self.push_scope();
                for (i, p) in params.iter().enumerate() {
                    let (mode, ty_str) = if let Some(ps) = &sig_ps {
                        if let Some((m, t)) = ps.get(i) {
                            (*m, ty_display(t))
                        } else {
                            (p.mode, p.ty.name())
                        }
                    } else {
                        (p.mode, p.ty.name())
                    };
                    let sig = format!("{}: {}", p.name, format_type_mode(mode, &ty_str));
                    let tok = find_token_after_name(&self.tokens, p.span, &p.name, 0);
                    let key = self.new_local_at_token(
                        tok,
                        &p.name,
                        "parameter",
                        &sig,
                        mode.name(),
                        6,
                    );
                    self.bind(p.name.clone(), key);
                }
                self.visit_body(body);
                self.pop_scope();
            }
            ExprKind::Try(inner) | ExprKind::Spawn(inner) | ExprKind::Await(inner) => {
                self.visit_expr(inner, None);
            }
            ExprKind::Unsafe(body) => {
                self.push_scope();
                self.visit_body(body);
                self.pop_scope();
            }
        }
    }

    fn index_file(&mut self, file: &FileAst) {
        for it in &file.items {
            match it {
                Item::Blueprint(bp) => {
                    let canon = format!("{}.{}", file.set_name, bp.name);
                    if let Some(ti) =
                        find_token_after_name(&self.tokens, bp.span, &bp.name, 1)
                    {
                        self.add_occ_token(SymKey::Top(canon.clone()), ti, true);
                    }
                    if let BlueprintKind::Choice(cases) = &bp.kind {
                        for c in cases {
                            if let Some(ti) =
                                find_token_after_name(&self.tokens, c.span, &c.name, 1)
                            {
                                self.add_occ_token(
                                    SymKey::Case(canon.clone(), c.name.clone()),
                                    ti,
                                    true,
                                );
                            }
                        }
                    }
                }
                Item::Cane(c) => {
                    let canon = format!("{}.{}", file.set_name, c.name);
                    if let Some(ti) = find_token_after_name(&self.tokens, c.span, &c.name, 1) {
                        self.add_occ_token(SymKey::Top(canon.clone()), ti, true);
                    }
                    let sig_params = self.prog.canes.get(&canon).map(|ci| ci.sig.params.clone());
                    self.push_scope();
                    self.index_params(&c.params, sig_params.as_deref());
                    self.visit_body(&c.body);
                    self.pop_scope();
                }
                Item::Contract(c) => {
                    let canon = format!("{}.{}", file.set_name, c.name);
                    if let Some(ti) = find_token_after_name(&self.tokens, c.span, &c.name, 1) {
                        self.add_occ_token(SymKey::Top(canon.clone()), ti, true);
                    }
                    for m in &c.methods {
                        let key = SymKey::Method(canon.clone(), m.name.clone());
                        if let Some(ti) =
                            find_token_after_name(&self.tokens, m.span, &m.name, 1)
                        {
                            self.add_occ_token(key, ti, true);
                        }
                        let sig_params = self
                            .prog
                            .contracts
                            .get(&canon)
                            .and_then(|ci| ci.method(&m.name))
                            .map(|cm| cm.sig.params.clone());
                        self.push_scope();
                        self.index_params(&m.params, sig_params.as_deref());
                        self.visit_body(&m.body);
                        self.pop_scope();
                    }
                }
                Item::Implement(imp) => {
                    let contract_canon = self
                        .prog
                        .contract_by_short
                        .get(&imp.contract)
                        .cloned()
                        .unwrap_or_else(|| format!("{}.{}", file.set_name, imp.contract));
                    if let Some(ti) =
                        find_token_after_name(&self.tokens, imp.span, &imp.contract, 1)
                    {
                        self.add_occ_token(SymKey::Top(contract_canon.clone()), ti, false);
                    }
                    for m in &imp.methods {
                        let key = SymKey::Method(contract_canon.clone(), m.name.clone());
                        if let Some(ti) =
                            find_token_after_name(&self.tokens, m.span, &m.name, 1)
                        {
                            self.add_occ_token(key, ti, true);
                        }
                        let sig_params = self
                            .prog
                            .impls
                            .iter()
                            .find_map(|info| {
                                if info.contract_canon != contract_canon {
                                    return None;
                                }
                                info.methods.get(&m.name).and_then(|im| {
                                    if im.def.span == m.span {
                                        Some(im.sig.params.clone())
                                    } else {
                                        None
                                    }
                                })
                            })
                            .or_else(|| {
                                self.prog.impls.iter().find_map(|info| {
                                    info.methods.get(&m.name).and_then(|im| {
                                        if im.def.span == m.span {
                                            Some(im.sig.params.clone())
                                        } else {
                                            None
                                        }
                                    })
                                })
                            });
                        self.push_scope();
                        self.index_params(&m.params, sig_params.as_deref());
                        self.visit_body(&m.body);
                        self.pop_scope();
                    }
                }
                Item::Const {
                    name,
                    ty: _,
                    value,
                    span,
                } => {
                    let canon = format!("{}.{}", file.set_name, name);
                    if let Some(ti) = find_token_after_name(&self.tokens, *span, name, 1) {
                        self.add_occ_token(SymKey::Top(canon), ti, true);
                    }
                    self.push_scope();
                    self.visit_expr(value, None);
                    self.pop_scope();
                }
                Item::Static {
                    name,
                    ty: _,
                    value,
                    span,
                } => {
                    let canon = format!("{}.{}", file.set_name, name);
                    if let Some(ti) = find_token_after_name(&self.tokens, *span, name, 1) {
                        self.add_occ_token(SymKey::Top(canon), ti, true);
                    }
                    self.push_scope();
                    self.visit_expr(value, None);
                    self.pop_scope();
                }
                Item::Test {
                    name: _,
                    body,
                    span: _,
                } => {
                    self.push_scope();
                    self.visit_body(body);
                    self.pop_scope();
                }
                Item::Extern(e) => {
                    let canon = format!("{}.{}", file.set_name, e.name);
                    if let Some(ti) = find_token_after_name(&self.tokens, e.span, &e.name, 1) {
                        self.add_occ_token(SymKey::Top(canon), ti, true);
                    }
                }
            }
        }
    }
}

fn build_index(uri: &str, src: &str, prog: &crate::check::ProgramInfo) -> DocIndex {
    let file_idx = prog
        .files
        .iter()
        .position(|f| f.file == uri)
        .unwrap_or_else(|| prog.files.len().saturating_sub(1));
    let file_set = prog
        .files
        .get(file_idx)
        .map(|f| f.set_name.clone())
        .unwrap_or_default();
    let mut b = IndexBuilder::new(prog, uri, src, &file_set);
    if let Some(file) = prog.files.get(file_idx) {
        b.index_file(file);
    }
    DocIndex {
        tokens: b.tokens,
        occs: b.occs,
        defs: b.defs,
        metas: b.metas,
        local_names: b.local_names,
        set_name: file_set,
    }
}

fn get_meta<'a>(
    key: &SymKey,
    gmeta: &'a HashMap<SymKey, SymMeta>,
    idx: &'a DocIndex,
) -> Option<&'a SymMeta> {
    gmeta.get(key).or_else(|| idx.metas.get(key))
}

fn symbol_at(
    idx: &DocIndex,
    prog: &crate::check::ProgramInfo,
    gmeta: &HashMap<SymKey, SymMeta>,
    line0: u32,
    col0: u32,
) -> Option<(SymKey, Tok, SymMeta)> {
    let ti = token_at_position(&idx.tokens, line0, col0)?;
    let tok = idx.tokens[ti].clone();
    if let Some(o) = idx
        .occs
        .iter()
        .find(|o| o.line == tok.line && o.col == tok.col)
    {
        if let Some(m) = get_meta(&o.key, gmeta, idx) {
            return Some((o.key.clone(), tok, m.clone()));
        }
    }
    let key = resolve_name_key(prog, &idx.set_name, &tok.text);
    if let Some(m) = get_meta(&key, gmeta, idx) {
        return Some((key, tok, m.clone()));
    }
    None
}

fn hover_markdown(meta: &SymMeta) -> String {
    let mut s = format!("**{}** `{}`\n\n- kind: {}", meta.kind, meta.full, meta.kind);
    if !meta.signature.is_empty() {
        s.push_str(&format!("\n- signature: `{}`", meta.signature));
    }
    if let Some(o) = &meta.ownership {
        if !o.is_empty() {
            s.push_str(&format!("\n- ownership: {}", o));
        }
    }
    s
}

fn hover_result(uri: &str, text: &str, line0: u32, col0: u32) -> String {
    let prog = match tools::compile_source_checked(uri, text) {
        Ok(p) => p,
        Err(_) => return "null".to_string(),
    };
    let gmeta = build_global_meta(&prog);
    let idx = build_index(uri, text, &prog);
    let (_key, tok, meta) = match symbol_at(&idx, &prog, &gmeta, line0, col0) {
        Some(x) => x,
        None => return "null".to_string(),
    };
    let md = hover_markdown(&meta);
    format!(
        "{{\"contents\":{{\"kind\":\"markdown\",\"value\":\"{}\"}},\"range\":{}}}",
        json_escape(&md),
        loc_range_json(tok.line, tok.col, tok.len)
    )
}

fn definition_result(
    uri: &str,
    text: &str,
    line0: u32,
    col0: u32,
    others: &[(String, String)],
) -> String {
    let prog = match tools::compile_source_checked(uri, text) {
        Ok(p) => p,
        Err(_) => return "null".to_string(),
    };
    let gmeta = build_global_meta(&prog);
    let idx = build_index(uri, text, &prog);
    let (key, _tok, _meta) = match symbol_at(&idx, &prog, &gmeta, line0, col0) {
        Some(x) => x,
        None => return "null".to_string(),
    };
    if let Some(defs) = idx.defs.get(&key) {
        if let Some(loc) = defs.first() {
            return location_json(uri, loc.line, loc.col, loc.len);
        }
    }
    for (u, t) in others {
        if let Ok(p) = tools::compile_source_checked(u, t) {
            let i = build_index(u, t, &p);
            if let Some(defs) = i.defs.get(&key) {
                if let Some(loc) = defs.first() {
                    return location_json(u, loc.line, loc.col, loc.len);
                }
            }
        }
    }
    "null".to_string()
}

fn needs_type_scan(key: &SymKey, meta: &SymMeta) -> bool {
    matches!(key, SymKey::Top(_)) && (meta.kind == "blueprint" || meta.kind == "contract")
}

fn token_is_symbol(tok: &str, old: &str) -> bool {
    if tok == old {
        return true;
    }
    if let Some(prefix) = tok.strip_suffix(old) {
        prefix.ends_with('.')
    } else {
        false
    }
}

fn rename_token_text(tok: &str, old: &str, new: &str) -> Option<String> {
    if tok == old {
        Some(new.to_string())
    } else if let Some(prefix) = tok.strip_suffix(old) {
        if prefix.ends_with('.') {
            Some(format!("{}{}", prefix, new))
        } else {
            None
        }
    } else {
        None
    }
}

fn symbol_occurrences(idx: &DocIndex, key: &SymKey, meta: &SymMeta) -> Vec<OccLite> {
    let mut out: Vec<OccLite> = idx
        .occs
        .iter()
        .filter(|o| &o.key == key)
        .map(|o| OccLite {
            text: o.name.clone(),
            line: o.line,
            col: o.col,
            len: o.len,
            is_def: o.is_def,
        })
        .collect();
    if needs_type_scan(key, meta) {
        for t in &idx.tokens {
            if !token_is_symbol(&t.text, &meta.name) {
                continue;
            }
            if out.iter().any(|o| o.line == t.line && o.col == t.col) {
                continue;
            }
            if idx
                .occs
                .iter()
                .any(|o| o.line == t.line && o.col == t.col && &o.key != key)
            {
                continue;
            }
            let is_def = idx
                .defs
                .get(key)
                .map(|v| v.iter().any(|l| l.line == t.line && l.col == t.col))
                .unwrap_or(false);
            out.push(OccLite {
                text: t.text.clone(),
                line: t.line,
                col: t.col,
                len: t.len,
                is_def,
            });
        }
    }
    out
}

fn references_result(
    uri: &str,
    text: &str,
    line0: u32,
    col0: u32,
    include_decl: bool,
    others: &[(String, String)],
) -> String {
    let prog = match tools::compile_source_checked(uri, text) {
        Ok(p) => p,
        Err(_) => return "[]".to_string(),
    };
    let gmeta = build_global_meta(&prog);
    let idx = build_index(uri, text, &prog);
    let (key, _tok, meta) = match symbol_at(&idx, &prog, &gmeta, line0, col0) {
        Some(x) => x,
        None => return "[]".to_string(),
    };
    let mut locs: Vec<(String, u32, u32, usize)> = Vec::new();
    for o in symbol_occurrences(&idx, &key, &meta) {
        if include_decl || !o.is_def {
            locs.push((uri.to_string(), o.line, o.col, o.len));
        }
    }
    for (u, t) in others {
        if let Ok(p) = tools::compile_source_checked(u, t) {
            let i = build_index(u, t, &p);
            for o in symbol_occurrences(&i, &key, &meta) {
                if include_decl || !o.is_def {
                    locs.push((u.clone(), o.line, o.col, o.len));
                }
            }
        }
    }
    locs.sort_by(|a, b| {
        (a.0.as_str(), a.1, a.2).cmp(&(b.0.as_str(), b.1, b.2))
    });
    locs.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1 && a.2 == b.2);
    let items: Vec<String> = locs
        .iter()
        .map(|(u, l, c, len)| location_json(u, *l, *c, *len))
        .collect();
    format!("[{}]", items.join(","))
}

fn is_valid_ident(s: &str) -> bool {
    if s.is_empty() || KEYWORDS.contains(&s) {
        return false;
    }
    let mut cs = s.chars();
    let first = match cs.next() {
        Some(c) => c,
        None => return false,
    };
    if !(first.is_alphabetic() || first == '_') {
        return false;
    }
    cs.all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '?' | '!'))
}

fn rename_collision(
    prog: &crate::check::ProgramInfo,
    idx: &DocIndex,
    key: &SymKey,
    meta: &SymMeta,
    new_name: &str,
) -> bool {
    let old = meta.name.as_str();
    if new_name == old {
        return false;
    }
    if BUILTINS.contains(&new_name) || BUILTIN_TYPES.contains(&new_name) {
        return true;
    }
    match key {
        SymKey::Top(canon) => {
            let set = canon.rsplit_once('.').map(|(s, _)| s).unwrap_or("");
            if let Some(si) = prog.sets.get(set) {
                if si.items.contains_key(new_name) {
                    return true;
                }
            }
            if prog
                .canes
                .values()
                .any(|c| c.set == set && c.short == new_name && c.short != old)
            {
                return true;
            }
            if prog
                .blueprints
                .values()
                .any(|b| b.set == set && b.short == new_name && b.short != old)
            {
                return true;
            }
            if prog
                .contracts
                .values()
                .any(|c| c.set == set && c.short == new_name && c.short != old)
            {
                return true;
            }
            if prog
                .consts
                .values()
                .any(|c| c.set == set && c.name == new_name && c.name != old)
            {
                return true;
            }
            if prog
                .statics
                .values()
                .any(|c| c.set == set && c.name == new_name && c.name != old)
            {
                return true;
            }
            if prog.constructors.contains_key(new_name) && new_name != old {
                return true;
            }
            false
        }
        SymKey::Method(contract_canon, old_method) => {
            if let Some(c) = prog.contracts.get(contract_canon) {
                if c.methods
                    .iter()
                    .any(|m| m.name == new_name && m.name != *old_method)
                {
                    return true;
                }
            }
            if prog.impls.iter().any(|i| {
                i.contract_canon == *contract_canon
                    && i.methods.contains_key(new_name)
                    && new_name != old_method.as_str()
            }) {
                return true;
            }
            false
        }
        SymKey::Case(bp_canon, old_case) => {
            if let Some(bp) = prog.blueprints.get(bp_canon) {
                if let BlueprintKindInfo::Choice(cases) = &bp.kind {
                    if cases
                        .iter()
                        .any(|c| c.name == new_name && c.name != *old_case)
                    {
                        return true;
                    }
                }
            }
            if prog.constructors.contains_key(new_name) && new_name != old_case.as_str() {
                return true;
            }
            false
        }
        SymKey::Local(_) => idx
            .local_names
            .iter()
            .any(|(n, k)| n == new_name && k != key),
        _ => false,
    }
}

fn prepare_rename_result(uri: &str, text: &str, line0: u32, col0: u32) -> String {
    let prog = match tools::compile_source_checked(uri, text) {
        Ok(p) => p,
        Err(_) => return "null".to_string(),
    };
    let gmeta = build_global_meta(&prog);
    let idx = build_index(uri, text, &prog);
    let (key, tok, meta) = match symbol_at(&idx, &prog, &gmeta, line0, col0) {
        Some(x) => x,
        None => return "null".to_string(),
    };
    if !meta.renameable
        || matches!(
            key,
            SymKey::Builtin(_) | SymKey::Test(_, _) | SymKey::Unknown(_)
        )
    {
        return "null".to_string();
    }
    format!(
        "{{\"range\":{},\"placeholder\":\"{}\"}}",
        loc_range_json(tok.line, tok.col, tok.len),
        json_escape(&meta.name)
    )
}

fn apply_edits(text: &str, edits: &[Edit]) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut line_starts: Vec<usize> = vec![0];
    for (i, c) in chars.iter().enumerate() {
        if *c == '\n' {
            line_starts.push(i + 1);
        }
    }
    let mut sorted: Vec<&Edit> = edits.iter().collect();
    sorted.sort_by(|a, b| (b.line, b.col).cmp(&(a.line, a.col)));
    let mut out = chars;
    for e in sorted {
        let li = match (e.line as usize).checked_sub(1) {
            Some(x) if x < line_starts.len() => x,
            _ => continue,
        };
        let start = line_starts[li] + (e.col.saturating_sub(1) as usize);
        if start > out.len() {
            continue;
        }
        let end = (start + e.len).min(out.len());
        let repl: Vec<char> = e.new_text.chars().collect();
        out.splice(start..end, repl);
    }
    out.into_iter().collect()
}

fn workspace_edit_json(edits: &HashMap<String, Vec<Edit>>) -> String {
    let sorted: BTreeMap<&String, &Vec<Edit>> = edits.iter().collect();
    let mut parts = Vec::new();
    for (uri, es) in sorted {
        let mut list: Vec<&Edit> = es.iter().collect();
        list.sort_by(|a, b| (a.line, a.col).cmp(&(b.line, b.col)));
        let arr: Vec<String> = list
            .iter()
            .map(|e| {
                format!(
                    "{{\"range\":{},\"newText\":\"{}\"}}",
                    loc_range_json(e.line, e.col, e.len),
                    json_escape(&e.new_text)
                )
            })
            .collect();
        parts.push(format!("\"{}\":[{}]", json_escape(uri), arr.join(",")));
    }
    format!("{{\"changes\":{{{}}}}}", parts.join(","))
}

fn add_edit(
    edits: &mut HashMap<String, Vec<Edit>>,
    uri: &str,
    line: u32,
    col: u32,
    len: usize,
    new_text: String,
) {
    let v = edits.entry(uri.to_string()).or_default();
    if !v.iter().any(|e| e.line == line && e.col == col) {
        v.push(Edit {
            line,
            col,
            len,
            new_text,
        });
    }
}

fn rename_result(
    uri: &str,
    text: &str,
    line0: u32,
    col0: u32,
    new_name: &str,
    others: &[(String, String)],
) -> (String, Vec<(String, String)>) {
    let prog = match tools::compile_source_checked(uri, text) {
        Ok(p) => p,
        Err(_) => return ("null".to_string(), Vec::new()),
    };
    let gmeta = build_global_meta(&prog);
    let idx = build_index(uri, text, &prog);
    let (key, _tok, meta) = match symbol_at(&idx, &prog, &gmeta, line0, col0) {
        Some(x) => x,
        None => return ("null".to_string(), Vec::new()),
    };
    if !meta.renameable
        || matches!(
            key,
            SymKey::Builtin(_) | SymKey::Test(_, _) | SymKey::Unknown(_)
        )
        || !is_valid_ident(new_name)
        || rename_collision(&prog, &idx, &key, &meta, new_name)
    {
        return ("null".to_string(), Vec::new());
    }
    let old = meta.name.clone();
    let mut edits: HashMap<String, Vec<Edit>> = HashMap::new();
    for o in symbol_occurrences(&idx, &key, &meta) {
        if let Some(nt) = rename_token_text(&o.text, &old, new_name) {
            add_edit(&mut edits, uri, o.line, o.col, o.len, nt);
        }
    }
    for (u, t) in others {
        if let Ok(p) = tools::compile_source_checked(u, t) {
            let i = build_index(u, t, &p);
            for o in symbol_occurrences(&i, &key, &meta) {
                if let Some(nt) = rename_token_text(&o.text, &old, new_name) {
                    add_edit(&mut edits, u, o.line, o.col, o.len, nt);
                }
            }
        }
    }
    if edits.is_empty() {
        return ("null".to_string(), Vec::new());
    }
    let mut updated = Vec::new();
    for (u, es) in &edits {
        let original = if u == uri {
            Some(text.to_string())
        } else {
            others
                .iter()
                .find(|(ou, _)| ou == u)
                .map(|(_, ot)| ot.clone())
        };
        if let Some(orig) = original {
            let nt = apply_edits(&orig, es);
            updated.push((u.clone(), nt));
        }
    }
    (workspace_edit_json(&edits), updated)
}

fn completion_item(label: &str, kind: u32, detail: &str) -> String {
    format!(
        "{{\"label\":\"{}\",\"kind\":{},\"detail\":\"{}\"}}",
        json_escape(label),
        kind,
        json_escape(detail)
    )
}

fn push_completion(
    items: &mut Vec<String>,
    seen: &mut HashSet<String>,
    label: &str,
    kind: u32,
    detail: &str,
) {
    if seen.insert(label.to_string()) {
        items.push(completion_item(label, kind, detail));
    }
}

fn completion_result(uri: &str, text: &str) -> String {
    let mut items: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for k in KEYWORDS {
        push_completion(&mut items, &mut seen, k, 14, "keyword");
    }
    for b in BUILTINS {
        push_completion(&mut items, &mut seen, b, 3, "builtin");
    }
    for t in BUILTIN_TYPES {
        push_completion(&mut items, &mut seen, t, 7, "type");
    }
    if let Ok(prog) = tools::compile_source_checked(uri, text) {
        let gmeta = build_global_meta(&prog);
        let idx = build_index(uri, text, &prog);
        let mut syms: Vec<&SymMeta> = gmeta.values().collect();
        syms.sort_by(|a, b| a.name.cmp(&b.name));
        for m in syms {
            push_completion(
                &mut items,
                &mut seen,
                &m.name,
                m.completion_kind,
                &m.signature,
            );
        }
        let mut locals: Vec<&SymMeta> = idx.metas.values().collect();
        locals.sort_by(|a, b| a.name.cmp(&b.name));
        for m in locals {
            push_completion(
                &mut items,
                &mut seen,
                &m.name,
                m.completion_kind,
                &m.signature,
            );
        }
    }
    format!(
        "{{\"isIncomplete\":false,\"items\":[{}]}}",
        items.join(",")
    )
}

fn document_symbol_json(
    name: &str,
    detail: &str,
    kind: u32,
    span: Span,
    tok_idx: Option<usize>,
    tokens: &[Tok],
) -> String {
    let (sel_line, sel_col, sel_len) = match tok_idx.and_then(|i| tokens.get(i)) {
        Some(t) => (t.line, t.col, t.len),
        None => (span.line, span.col, 1),
    };
    let range = if (span.line, span.col) <= (sel_line, sel_col) {
        range_between_json(span.line, span.col, sel_line, sel_col + sel_len as u32)
    } else {
        loc_range_json(sel_line, sel_col, sel_len)
    };
    let selection = loc_range_json(sel_line, sel_col, sel_len);
    format!(
        "{{\"name\":\"{}\",\"detail\":\"{}\",\"kind\":{},\"range\":{},\"selectionRange\":{}}}",
        json_escape(name),
        json_escape(detail),
        kind,
        range,
        selection
    )
}

fn document_symbols_result(uri: &str, text: &str) -> String {
    let prog = match tools::compile_source_checked(uri, text) {
        Ok(p) => p,
        Err(_) => return "[]".to_string(),
    };
    let file = match prog
        .files
        .iter()
        .find(|f| f.file == uri)
        .or_else(|| prog.files.last())
    {
        Some(f) => f,
        None => return "[]".to_string(),
    };
    let tokens = lex_tokens(text);
    let mut syms = Vec::new();
    for item in &file.items {
        match item {
            Item::Blueprint(bp) => {
                let tok = find_token_after_name(&tokens, bp.span, &bp.name, 1);
                syms.push(document_symbol_json(
                    &bp.name,
                    "blueprint",
                    23,
                    bp.span,
                    tok,
                    &tokens,
                ));
            }
            Item::Cane(c) => {
                let tok = find_token_after_name(&tokens, c.span, &c.name, 1);
                let detail = if c.is_unsafe { "unsafe cane" } else { "cane" };
                syms.push(document_symbol_json(
                    &c.name,
                    detail,
                    12,
                    c.span,
                    tok,
                    &tokens,
                ));
            }
            Item::Contract(c) => {
                let tok = find_token_after_name(&tokens, c.span, &c.name, 1);
                syms.push(document_symbol_json(
                    &c.name,
                    "contract",
                    11,
                    c.span,
                    tok,
                    &tokens,
                ));
            }
            Item::Const { name, span, .. } => {
                let tok = find_token_after_name(&tokens, *span, name, 1);
                syms.push(document_symbol_json(
                    name, "const", 14, *span, tok, &tokens,
                ));
            }
            Item::Static { name, span, .. } => {
                let tok = find_token_after_name(&tokens, *span, name, 1);
                syms.push(document_symbol_json(
                    name, "static", 13, *span, tok, &tokens,
                ));
            }
            Item::Test { name, span, .. } => {
                let tok = find_token_after_name(&tokens, *span, "test", 0);
                syms.push(document_symbol_json(
                    name, "test", 12, *span, tok, &tokens,
                ));
            }
            Item::Extern(e) => {
                let tok = find_token_after_name(&tokens, e.span, &e.name, 1);
                syms.push(document_symbol_json(
                    &e.name, "extern", 12, e.span, tok, &tokens,
                ));
            }
            Item::Implement(_) => {}
        }
    }
    format!("[{}]", syms.join(","))
}

pub fn serve() {
    let stdin = io::stdin();
    let mut reader = io::BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut docs: HashMap<String, String> = HashMap::new();
    let mut shutdown = false;
    loop {
        // Read headers
        let mut content_length: usize = 0;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => return,
                Ok(_) => {
                    let t = line.trim();
                    if t.is_empty() {
                        break;
                    }
                    if let Some(rest) = t.strip_prefix("Content-Length:") {
                        content_length = rest.trim().parse().unwrap_or(0);
                    }
                }
                Err(_) => return,
            }
        }
        if content_length == 0 {
            continue;
        }
        let mut buf = vec![0u8; content_length];
        if reader.read_exact(&mut buf).is_err() {
            return;
        }
        let body = String::from_utf8_lossy(&buf).to_string();
        let mut p = P { b: body.as_bytes(), i: 0 };
        let msg = match p.parse() {
            Some(m) => m,
            None => continue,
        };
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("").to_string();
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(J::Null);
        let respond = |out: &mut dyn Write, id: &Option<J>, result: String| {
            if let Some(id) = id {
                let idj = match id {
                    J::Num(n) => format!("{}", *n as i64),
                    J::Str(s) => format!("\"{}\"", json_escape(s)),
                    _ => "null".to_string(),
                };
                let body = format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{}}}", idj, result);
                send(out, &body);
            }
        };
        let notify = |out: &mut dyn Write, method: &str, params: String| {
            let body = format!("{{\"jsonrpc\":\"2.0\",\"method\":\"{}\",\"params\":{}}}", method, params);
            send(out, &body);
        };
        match method.as_str() {
            "initialize" => {
                respond(
                    &mut out,
                    &id,
                    "{\"capabilities\":{\"textDocumentSync\":{\"openClose\":true,\"change\":1},\"documentFormattingProvider\":true,\"hoverProvider\":true,\"definitionProvider\":true,\"referencesProvider\":true,\"renameProvider\":{\"prepareProvider\":true},\"documentSymbolProvider\":true,\"completionProvider\":{\"triggerCharacters\":[\"(\",\".\",\"#\"]}},\"serverInfo\":{\"name\":\"crips\",\"version\":\"0.1.0\"}}".to_string(),
                );
            }
            "initialized" => {}
            "shutdown" => {
                shutdown = true;
                respond(&mut out, &id, "null".to_string());
            }
            "exit" => {
                std::process::exit(if shutdown { 0 } else { 1 });
            }
            "textDocument/didOpen" => {
                if let Some(td) = params.get("textDocument") {
                    let uri = td.get("uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let text = td.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    docs.insert(uri.clone(), text.clone());
                    let diags = match tools::compile_source_checked(&uri, &text) {
                        Ok(prog) => diagnostic_json(&uri, &prog),
                        Err(e) => format!("[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":0,\"character\":1}}}},\"severity\":1,\"source\":\"crips\",\"message\":\"{}\"}}]", json_escape(&e)),
                    };
                    notify(&mut out, "textDocument/publishDiagnostics", format!("{{\"uri\":\"{}\",\"diagnostics\":{}}}", json_escape(&uri), diags));
                }
            }
            "textDocument/didChange" => {
                if let Some(td) = params.get("textDocument") {
                    let uri = td.get("uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let mut text = docs.get(&uri).cloned().unwrap_or_default();
                    if let Some(changes) = params.get("contentChanges").and_then(|c| c.as_arr()) {
                        if let Some(last) = changes.last() {
                            if let Some(t) = last.get("text").and_then(|x| x.as_str()) {
                                text = t.to_string();
                            }
                        }
                    }
                    docs.insert(uri.clone(), text.clone());
                    let diags = match tools::compile_source_checked(&uri, &text) {
                        Ok(prog) => diagnostic_json(&uri, &prog),
                        Err(e) => format!("[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":0,\"character\":1}}}},\"severity\":1,\"source\":\"crips\",\"message\":\"{}\"}}]", json_escape(&e)),
                    };
                    notify(&mut out, "textDocument/publishDiagnostics", format!("{{\"uri\":\"{}\",\"diagnostics\":{}}}", json_escape(&uri), diags));
                }
            }
            "textDocument/didClose" => {
                if let Some(td) = params.get("textDocument") {
                    let uri = td.get("uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    docs.remove(&uri);
                    notify(&mut out, "textDocument/publishDiagnostics", format!("{{\"uri\":\"{}\",\"diagnostics\":[]}}", json_escape(&uri)));
                }
            }
            "textDocument/didSave" => {
                if let Some(td) = params.get("textDocument") {
                    let uri = td.get("uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    if let Some(text) = docs.get(&uri).cloned() {
                        let diags = match tools::compile_source_checked(&uri, &text) {
                            Ok(prog) => diagnostic_json(&uri, &prog),
                            Err(e) => format!("[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":0,\"character\":1}}}},\"severity\":1,\"source\":\"crips\",\"message\":\"{}\"}}]", json_escape(&e)),
                        };
                        notify(&mut out, "textDocument/publishDiagnostics", format!("{{\"uri\":\"{}\",\"diagnostics\":{}}}", json_escape(&uri), diags));
                    }
                }
            }
            "textDocument/hover" => {
                let uri = params.get("textDocument").and_then(|td| td.get("uri")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
                let ch = params.get("position").and_then(|p| p.get("character")).and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
                if let Some(text) = docs.get(&uri).cloned() {
                    let res = hover_result(&uri, &text, line, ch);
                    respond(&mut out, &id, res);
                } else {
                    respond(&mut out, &id, "null".to_string());
                }
            }
            "textDocument/definition" => {
                let uri = params.get("textDocument").and_then(|td| td.get("uri")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
                let ch = params.get("position").and_then(|p| p.get("character")).and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
                if let Some(text) = docs.get(&uri).cloned() {
                    let others: Vec<(String, String)> = docs.iter().filter(|(u, _)| *u != &uri).map(|(u, t)| (u.clone(), t.clone())).collect();
                    let res = definition_result(&uri, &text, line, ch, &others);
                    respond(&mut out, &id, res);
                } else {
                    respond(&mut out, &id, "null".to_string());
                }
            }
            "textDocument/references" => {
                let uri = params.get("textDocument").and_then(|td| td.get("uri")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
                let ch = params.get("position").and_then(|p| p.get("character")).and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
                let include_decl = params.get("context").and_then(|c| c.get("includeDeclaration")).and_then(|x| x.as_bool()).unwrap_or(true);
                if let Some(text) = docs.get(&uri).cloned() {
                    let others: Vec<(String, String)> = docs.iter().filter(|(u, _)| *u != &uri).map(|(u, t)| (u.clone(), t.clone())).collect();
                    let res = references_result(&uri, &text, line, ch, include_decl, &others);
                    respond(&mut out, &id, res);
                } else {
                    respond(&mut out, &id, "[]".to_string());
                }
            }
            "textDocument/prepareRename" => {
                let uri = params.get("textDocument").and_then(|td| td.get("uri")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
                let ch = params.get("position").and_then(|p| p.get("character")).and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
                if let Some(text) = docs.get(&uri).cloned() {
                    let res = prepare_rename_result(&uri, &text, line, ch);
                    respond(&mut out, &id, res);
                } else {
                    respond(&mut out, &id, "null".to_string());
                }
            }
            "textDocument/rename" => {
                let uri = params.get("textDocument").and_then(|td| td.get("uri")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
                let ch = params.get("position").and_then(|p| p.get("character")).and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
                let new_name = params.get("newName").and_then(|x| x.as_str()).unwrap_or("").to_string();
                if let Some(text) = docs.get(&uri).cloned() {
                    let others: Vec<(String, String)> = docs.iter().filter(|(u, _)| *u != &uri).map(|(u, t)| (u.clone(), t.clone())).collect();
                    let (res, updated) = rename_result(&uri, &text, line, ch, &new_name, &others);
                    for (u, nt) in updated {
                        docs.insert(u, nt);
                    }
                    respond(&mut out, &id, res);
                } else {
                    respond(&mut out, &id, "null".to_string());
                }
            }
            "textDocument/documentSymbol" => {
                let uri = params.get("textDocument").and_then(|td| td.get("uri")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                if let Some(text) = docs.get(&uri).cloned() {
                    let res = document_symbols_result(&uri, &text);
                    respond(&mut out, &id, res);
                } else {
                    respond(&mut out, &id, "[]".to_string());
                }
            }
            "textDocument/completion" => {
                let uri = params.get("textDocument").and_then(|td| td.get("uri")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let text = docs.get(&uri).cloned().unwrap_or_default();
                let res = completion_result(&uri, &text);
                respond(&mut out, &id, res);
            }
            "textDocument/formatting" => {
                if let Some(td) = params.get("textDocument") {
                    let uri = td.get("uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let text = docs.get(&uri).cloned().unwrap_or_default();
                    match crate::fmt::format_source(&text, &uri) {
                        Ok(formatted) => {
                            let lines = text.split('\n').count();
                            let last_line = text.split('\n').last().map(|l| l.chars().count()).unwrap_or(0);
                            let edit = format!(
                                "[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":{},\"character\":{}}}}},\"newText\":\"{}\"}}]",
                                lines,
                                last_line,
                                json_escape(&formatted)
                            );
                            respond(&mut out, &id, edit);
                        }
                        Err(_) => respond(&mut out, &id, "null".to_string()),
                    }
                } else {
                    respond(&mut out, &id, "null".to_string());
                }
            }
            _ => {
                if id.is_some() {
                    if let Some(idv) = &id {
                        let idj = match idv {
                            J::Num(n) => format!("{}", *n as i64),
                            J::Str(s) => format!("\"{}\"", json_escape(s)),
                            _ => "null".to_string(),
                        };
                        let body = format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":-32601,\"message\":\"method not found\"}}}}", idj);
                        send(&mut out, &body);
                    }
                }
            }
        }
    }
}
