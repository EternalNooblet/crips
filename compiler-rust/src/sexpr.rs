//! S-expression reader: spans, tokens, parsing, quote sugar.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Span {
    pub line: u32,
    pub col: u32,
}

impl Span {
    pub fn new(line: u32, col: u32) -> Self {
        Span { line, col }
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.col)
    }
}

/// Syntactic definition-site environment captured when a macro is collected.
///
/// This is attached to every template-introduced syntax node through
/// `Hygiene::def`.  It records the defining set/file plus the syntactic
/// item/import/alias environment visible at the definition point so free
/// template identifiers can be resolved there even when the macro is used
/// from another set.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct DefContext {
    /// Defining set name ("Main" for implicit-set files).
    pub set: String,
    /// Display name of the defining source file.
    pub file: String,
    /// Unqualified spellings visible at the definition point mapped to their
    /// canonical qualified item names `Set.name` (local declarations,
    /// selective imports, and Prelude exports).
    pub names: Vec<(String, String)>,
    /// Namespace/alias spellings visible at the definition point mapped to
    /// target set names (`use Set`, `use Set as Alias`, etc.).
    pub namespaces: Vec<(String, String)>,
    /// Item names declared in the defining set (private and exported).
    pub local_decls: Vec<String>,
    /// Names exported by the defining set.
    pub exports: Vec<String>,
    /// Template constructor/case spellings (case name -> hidden qualified
    /// blueprint identifier such as `@crips:Set:Blueprint` or
    /// `@crips-import:Set:Blueprint`).
    pub constructors: Vec<(String, String)>,
    /// Template contract-method spellings (method name -> hidden qualified
    /// contract identifier).
    pub contract_methods: Vec<(String, String)>,
}

/// Classification attached to syntax nodes during macro hygiene processing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HygieneTag {
    /// Ordinary user/source syntax.
    User,
    /// Syntax introduced by a macro template (scope/context attached).
    Template,
    /// Alpha-renamed template binder or reference to one.
    Binder,
    /// Template free identifier canonicalized to a definition-set local item
    /// (`@crips:<Set>:<name>`).
    CanonicalLocal,
    /// Template free identifier canonicalized to an imported/prelude item
    /// (`@crips-import:<Set>:<name>`).
    CanonicalImport,
    /// Builtin/keyword/literal/type spelling left unchanged.
    Builtin,
    /// Program-wide global symbol (constructor, contract method, macro name).
    Global,
    /// Free template identifier found unbound at the definition site.
    Unbound,
}

impl Default for HygieneTag {
    fn default() -> Self {
        HygieneTag::User
    }
}

/// Hygiene metadata carried by every syntax object.
#[derive(Clone, Debug, Default)]
pub struct Hygiene {
    /// Macro introduction scopes covering this node, outermost first.
    pub scopes: Vec<u32>,
    /// Definition-site context for macro-template-introduced nodes.
    pub def: Option<DefContext>,
    /// Classification of this node.
    pub tag: HygieneTag,
    /// Canonical `Set.name` target for canonicalized identifiers.
    pub canonical: Option<String>,
}

impl Hygiene {
    pub fn has_scope(&self, scope: u32) -> bool {
        self.scopes.iter().any(|&s| s == scope)
    }

    pub fn add_scope(&mut self, scope: u32) {
        if scope != 0 && !self.has_scope(scope) {
            self.scopes.push(scope);
        }
    }

    pub fn template(scope: u32, def: &DefContext) -> Hygiene {
        Hygiene {
            scopes: vec![scope],
            def: Some(def.clone()),
            tag: HygieneTag::Template,
            canonical: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Sexp {
    pub kind: SexpKind,
    pub span: Span,
    /// Hygiene metadata: introduction scopes and definition-site context.
    pub hygiene: Hygiene,
}

#[derive(Clone, Debug)]
pub enum SexpKind {
    Atom(String),
    Text(String),
    Bytes(Vec<u8>),
    Char(char),
    List(Vec<Sexp>),
}

impl Sexp {
    pub fn atom(s: &str, span: Span) -> Sexp {
        Sexp { kind: SexpKind::Atom(s.to_string()), span, hygiene: Hygiene::default() }
    }
    pub fn list(items: Vec<Sexp>, span: Span) -> Sexp {
        Sexp { kind: SexpKind::List(items), span, hygiene: Hygiene::default() }
    }
    pub fn with_hygiene(mut self, hygiene: Hygiene) -> Sexp {
        self.hygiene = hygiene;
        self
    }
    pub fn has_scope(&self, scope: u32) -> bool {
        self.hygiene.has_scope(scope)
    }
    pub fn as_atom(&self) -> Option<&str> {
        match &self.kind {
            SexpKind::Atom(s) => Some(s.as_str()),
            _ => None,
        }
    }
    pub fn is_atom(&self, name: &str) -> bool {
        matches!(&self.kind, SexpKind::Atom(s) if s == name)
    }
    pub fn head_atom(&self) -> Option<&str> {
        match &self.kind {
            SexpKind::List(items) => items.first().and_then(|s| s.as_atom()),
            _ => None,
        }
    }
    pub fn items(&self) -> Option<&[Sexp]> {
        match &self.kind {
            SexpKind::List(items) => Some(items),
            _ => None,
        }
    }
    /// Plain rendering used by quote and diagnostics.
    pub fn render(&self) -> String {
        match &self.kind {
            SexpKind::Atom(s) => s.clone(),
            SexpKind::Text(s) => format!("{:?}", s),
            SexpKind::Bytes(b) => {
                let mut out = String::from("#b\"");
                for &c in b {
                    match c {
                        b'\\' => out.push_str("\\\\"),
                        b'"' => out.push_str("\\\""),
                        b'\n' => out.push_str("\\n"),
                        b'\t' => out.push_str("\\t"),
                        32..=126 => out.push(c as char),
                        _ => out.push_str(&format!("\\x{:02x}", c)),
                    }
                }
                out.push('"');
                out
            }
            SexpKind::Char(c) => match c {
                ' ' => "#\\space".to_string(),
                '\n' => "#\\newline".to_string(),
                '\t' => "#\\tab".to_string(),
                _ => format!("#\\{}", c),
            },
            SexpKind::List(items) => {
                let mut out = String::from("(");
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    out.push_str(&it.render());
                }
                out.push(')');
                out
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    LParen,
    RParen,
    Quote,
    Quasiquote,
    Unquote,
    UnquoteSplice,
    Atom(String),
    Text(String),
    Bytes(Vec<u8>),
    Char(char),
}

#[derive(Clone, Debug)]
struct LTok {
    tok: Tok,
    span: Span,
}

pub fn read_all(src: &str, file: &str) -> Result<Vec<Sexp>, String> {
    let toks = lex(src, file)?;
    let mut pos = 0usize;
    let mut out = Vec::new();
    while pos < toks.len() {
        out.push(parse_one(&toks, &mut pos, file)?);
    }
    Ok(out)
}

fn lex(src: &str, file: &str) -> Result<Vec<LTok>, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0usize;
    let mut line = 1u32;
    let mut col = 1u32;
    let mut toks = Vec::new();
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
        let sp = Span::new(line, col);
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
        match c {
            '(' => {
                toks.push(LTok { tok: Tok::LParen, span: sp });
                advance(&mut i, &mut line, &mut col, &chars);
            }
            ')' => {
                toks.push(LTok { tok: Tok::RParen, span: sp });
                advance(&mut i, &mut line, &mut col, &chars);
            }
            '\'' => {
                toks.push(LTok { tok: Tok::Quote, span: sp });
                advance(&mut i, &mut line, &mut col, &chars);
            }
            '`' => {
                toks.push(LTok { tok: Tok::Quasiquote, span: sp });
                advance(&mut i, &mut line, &mut col, &chars);
            }
            ',' => {
                advance(&mut i, &mut line, &mut col, &chars);
                if i < chars.len() && chars[i] == '@' {
                    advance(&mut i, &mut line, &mut col, &chars);
                    toks.push(LTok { tok: Tok::UnquoteSplice, span: sp });
                } else {
                    toks.push(LTok { tok: Tok::Unquote, span: sp });
                }
            }
            '"' => {
                advance(&mut i, &mut line, &mut col, &chars);
                let mut s = String::new();
                loop {
                    if i >= chars.len() {
                        return Err(format!("{}:{}: unterminated text literal", file, sp));
                    }
                    let ch = chars[i];
                    if ch == '"' {
                        advance(&mut i, &mut line, &mut col, &chars);
                        break;
                    }
                    if ch == '\\' {
                        advance(&mut i, &mut line, &mut col, &chars);
                        if i >= chars.len() {
                            return Err(format!("{}:{}: unterminated escape", file, sp));
                        }
                        let e = chars[i];
                        advance(&mut i, &mut line, &mut col, &chars);
                        match e {
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            'r' => s.push('\r'),
                            '0' => s.push('\0'),
                            '\\' => s.push('\\'),
                            '"' => s.push('"'),
                            'u' => {
                                if i >= chars.len() || chars[i] != '{' {
                                    return Err(format!("{}:{}: expected {{ after \\u", file, sp));
                                }
                                advance(&mut i, &mut line, &mut col, &chars);
                                let mut hex = String::new();
                                while i < chars.len() && chars[i] != '}' {
                                    hex.push(chars[i]);
                                    advance(&mut i, &mut line, &mut col, &chars);
                                }
                                if i >= chars.len() {
                                    return Err(format!("{}:{}: unterminated \\u escape", file, sp));
                                }
                                advance(&mut i, &mut line, &mut col, &chars);
                                let code = u32::from_str_radix(&hex, 16)
                                    .map_err(|_| format!("{}:{}: bad unicode escape", file, sp))?;
                                let ch2 = char::from_u32(code)
                                    .ok_or_else(|| format!("{}:{}: invalid unicode scalar", file, sp))?;
                                s.push(ch2);
                            }
                            _ => return Err(format!("{}:{}: unknown escape \\{}", file, sp, e)),
                        }
                    } else {
                        s.push(ch);
                        advance(&mut i, &mut line, &mut col, &chars);
                    }
                }
                toks.push(LTok { tok: Tok::Text(s), span: sp });
            }
            '#' => {
                if i + 1 < chars.len() && chars[i + 1] == '\\' {
                    advance(&mut i, &mut line, &mut col, &chars);
                    advance(&mut i, &mut line, &mut col, &chars);
                    if i >= chars.len() {
                        return Err(format!("{}:{}: unfinished character literal", file, sp));
                    }
                    // Named characters: #\space, #\newline, #\tab, #\return, #\nul
                    let start = i;
                    if chars[i].is_alphabetic() {
                        let mut name = String::new();
                        while i < chars.len()
                            && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-')
                        {
                            name.push(chars[i]);
                            advance(&mut i, &mut line, &mut col, &chars);
                        }
                        let ch = match name.as_str() {
                            "space" => ' ',
                            "newline" => '\n',
                            "tab" => '\t',
                            "return" => '\r',
                            "nul" => '\0',
                            _ if name.chars().count() == 1 => name.chars().next().unwrap(),
                            _ => {
                                return Err(format!("{}:{}: unknown character name #\\{}", file, sp, name))
                            }
                        };
                        toks.push(LTok { tok: Tok::Char(ch), span: sp });
                    } else {
                        let ch = chars[start];
                        advance(&mut i, &mut line, &mut col, &chars);
                        toks.push(LTok { tok: Tok::Char(ch), span: sp });
                    }
                } else if i + 2 < chars.len() && chars[i + 1] == 'b' && chars[i + 2] == '"' {
                    advance(&mut i, &mut line, &mut col, &chars);
                    advance(&mut i, &mut line, &mut col, &chars);
                    advance(&mut i, &mut line, &mut col, &chars);
                    let mut b = Vec::new();
                    loop {
                        if i >= chars.len() {
                            return Err(format!("{}:{}: unterminated byte literal", file, sp));
                        }
                        let ch = chars[i];
                        if ch == '"' {
                            advance(&mut i, &mut line, &mut col, &chars);
                            break;
                        }
                        if ch == '\\' {
                            advance(&mut i, &mut line, &mut col, &chars);
                            if i >= chars.len() {
                                return Err(format!("{}:{}: unterminated escape", file, sp));
                            }
                            let e = chars[i];
                            advance(&mut i, &mut line, &mut col, &chars);
                            match e {
                                'n' => b.push(b'\n'),
                                't' => b.push(b'\t'),
                                'r' => b.push(b'\r'),
                                '0' => b.push(0),
                                '\\' => b.push(b'\\'),
                                '"' => b.push(b'"'),
                                'x' => {
                                    if i + 1 >= chars.len() {
                                        return Err(format!("{}:{}: bad \\x escape", file, sp));
                                    }
                                    let mut hex = String::new();
                                    hex.push(chars[i]);
                                    hex.push(chars[i + 1]);
                                    advance(&mut i, &mut line, &mut col, &chars);
                                    advance(&mut i, &mut line, &mut col, &chars);
                                    let v = u8::from_str_radix(&hex, 16)
                                        .map_err(|_| format!("{}:{}: bad \\x escape", file, sp))?;
                                    b.push(v);
                                }
                                _ => return Err(format!("{}:{}: unknown byte escape \\{}", file, sp, e)),
                            }
                        } else {
                            let mut buf = [0u8; 4];
                            let s = ch.encode_utf8(&mut buf);
                            b.extend_from_slice(s.as_bytes());
                            advance(&mut i, &mut line, &mut col, &chars);
                        }
                    }
                    toks.push(LTok { tok: Tok::Bytes(b), span: sp });
                } else {
                    // fall through to atom
                    let atom = lex_atom(&chars, &mut i, &mut line, &mut col);
                    toks.push(LTok { tok: Tok::Atom(atom), span: sp });
                }
            }
            _ => {
                let atom = lex_atom(&chars, &mut i, &mut line, &mut col);
                toks.push(LTok { tok: Tok::Atom(atom), span: sp });
            }
        }
    }
    Ok(toks)
}

fn lex_atom(chars: &[char], i: &mut usize, line: &mut u32, col: &mut u32) -> String {
    let mut s = String::new();
    while *i < chars.len() {
        let c = chars[*i];
        if c.is_whitespace() || matches!(c, '(' | ')' | '"' | ';') {
            break;
        }
        // Quote characters only terminate atoms at the start of a token in this grammar.
        s.push(c);
        if c == '\n' {
            *line += 1;
            *col = 1;
        } else {
            *col += 1;
        }
        *i += 1;
    }
    s
}

fn parse_one(toks: &[LTok], pos: &mut usize, file: &str) -> Result<Sexp, String> {
    if *pos >= toks.len() {
        return Err(format!("{}: unexpected end of input", file));
    }
    let t = toks[*pos].clone();
    *pos += 1;
    match t.tok {
        Tok::LParen => {
            let mut items = Vec::new();
            loop {
                if *pos >= toks.len() {
                    return Err(format!("{}:{}: unclosed list", file, t.span));
                }
                if toks[*pos].tok == Tok::RParen {
                    *pos += 1;
                    break;
                }
                items.push(parse_one(toks, pos, file)?);
            }
            Ok(Sexp::list(items, t.span))
        }
        Tok::RParen => Err(format!("{}:{}: unexpected ')'", file, t.span)),
        Tok::Quote => {
            let x = parse_one(toks, pos, file)?;
            let sp = t.span;
            Ok(Sexp::list(vec![Sexp::atom("quote", sp), x], sp))
        }
        Tok::Quasiquote => {
            let x = parse_one(toks, pos, file)?;
            let sp = t.span;
            Ok(Sexp::list(vec![Sexp::atom("quasiquote", sp), x], sp))
        }
        Tok::Unquote => {
            let x = parse_one(toks, pos, file)?;
            let sp = t.span;
            Ok(Sexp::list(vec![Sexp::atom("unquote", sp), x], sp))
        }
        Tok::UnquoteSplice => {
            let x = parse_one(toks, pos, file)?;
            let sp = t.span;
            Ok(Sexp::list(vec![Sexp::atom("unquote-splicing", sp), x], sp))
        }
        Tok::Atom(s) => Ok(Sexp::atom(&s, t.span)),
        Tok::Text(s) => Ok(Sexp { kind: SexpKind::Text(s), span: t.span, hygiene: Hygiene::default() }),
        Tok::Bytes(b) => Ok(Sexp { kind: SexpKind::Bytes(b), span: t.span, hygiene: Hygiene::default() }),
        Tok::Char(c) => Ok(Sexp { kind: SexpKind::Char(c), span: t.span, hygiene: Hygiene::default() }),
    }
}
