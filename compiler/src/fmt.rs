//! Canonical, comment-preserving S-expression formatter for crips.
//!
//! The formatter is self-contained: it lexes the source directly, builds a
//! small concrete syntax tree with attached comments, and pretty-prints it
//! with a fixed 100-column width and two-space indentation.

const MAX_WIDTH: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokKind {
    LParen,
    RParen,
    Comment,
    Atom,
    Text,
    Bytes,
    Char,
    Quote,
    Quasiquote,
    Unquote,
    UnquoteSplice,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokKind,
    text: String,
    line: u32,
    col: u32,
    end_line: u32,
}

#[derive(Clone, Debug)]
struct Comment {
    text: String,
}

#[derive(Clone, Debug)]
struct ListData {
    items: Vec<Node>,
    closing_comments: Vec<Comment>,
}

#[derive(Clone, Debug)]
enum NodeKind {
    Atom(String),
    Text(String),
    Bytes(String),
    Char(String),
    Quote(String, Box<Node>),
    List(ListData),
}

#[derive(Clone, Debug)]
struct Node {
    leading: Vec<Comment>,
    kind: NodeKind,
    trailing: Option<Comment>,
    end_line: u32,
}

impl Node {
    fn atom_text(&self) -> Option<&str> {
        match &self.kind {
            NodeKind::Atom(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn is_atom(&self, name: &str) -> bool {
        matches!(&self.kind, NodeKind::Atom(s) if s == name)
    }
}

#[derive(Clone, Debug)]
struct FileAst {
    forms: Vec<Node>,
    eof_comments: Vec<Comment>,
}

/// Format crips source into its canonical form.
pub fn format_source(src: &str, file: &str) -> Result<String, String> {
    let mut current = format_once(src, file)?;
    // Canonicalisation may move an over-wide trailing comment onto its own
    // line, which can in turn make a header fit differently. Re-run until the
    // representation is a fixed point so the public result is idempotent.
    for _ in 0..32 {
        let next = format_once(&current, file)?;
        if next == current {
            return Ok(current);
        }
        current = next;
    }
    Ok(current)
}

fn format_once(src: &str, file: &str) -> Result<String, String> {
    let toks = lex(src, file)?;
    let ast = parse_file(&toks, file)?;
    let mut out = Out::new();
    let mut emitted_any = false;
    let mut carry: Vec<Comment> = Vec::new();

    for form in &ast.forms {
        if emitted_any {
            out.newline();
        }
        for c in &carry {
            out.write(&c.text);
            out.newline();
        }
        carry.clear();
        for c in &form.leading {
            out.write(&c.text);
            out.newline();
        }
        render_node_kind(form, &mut out, is_forced_set(form));
        if let Some(c) = &form.trailing {
            if out.col + 1 + c.text.chars().count() <= MAX_WIDTH {
                out.write(" ");
                out.write(&c.text);
            } else {
                // Degrade to an own-line comment attached to whatever follows
                // (or to the trailing comment block at EOF).
                carry.push(c.clone());
            }
        }
        out.newline();
        emitted_any = true;
    }

    if !carry.is_empty() || !ast.eof_comments.is_empty() {
        if emitted_any {
            out.newline();
        }
        for c in carry.iter().chain(ast.eof_comments.iter()) {
            out.write(&c.text);
            out.newline();
        }
    }

    let mut result = out.buf;
    if !result.is_empty() {
        while result.ends_with('\n') {
            result.pop();
        }
        result.push('\n');
    }
    Ok(result)
}

fn is_forced_set(node: &Node) -> bool {
    if let NodeKind::List(data) = &node.kind {
        if data.items.len() > 2 {
            return data.items[0].is_atom("set");
        }
    }
    false
}

// ----------------------------------------------------------------------
// Lexer
// ----------------------------------------------------------------------

fn bump(chars: &[char], i: &mut usize, line: &mut u32, col: &mut u32) {
    if *i < chars.len() {
        if chars[*i] == '\n' {
            *line += 1;
            *col = 1;
        } else {
            *col += 1;
        }
        *i += 1;
    }
}

fn lex_atom(chars: &[char], i: &mut usize, line: &mut u32, col: &mut u32) -> String {
    let mut s = String::new();
    while *i < chars.len() {
        let c = chars[*i];
        if c.is_whitespace() || matches!(c, '(' | ')' | '"' | ';') {
            break;
        }
        s.push(c);
        bump(chars, i, line, col);
    }
    s
}

fn clean_comment(raw: &str) -> String {
    let mut s = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\t' => s.push(' '),
            '\r' => {}
            _ => s.push(ch),
        }
    }
    s.trim_end().to_string()
}

fn lex(src: &str, file: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0usize;
    let mut line = 1u32;
    let mut col = 1u32;
    let mut toks = Vec::new();

    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            bump(&chars, &mut i, &mut line, &mut col);
            continue;
        }
        let start_line = line;
        let start_col = col;

        match c {
            '(' => {
                bump(&chars, &mut i, &mut line, &mut col);
                toks.push(Token {
                    kind: TokKind::LParen,
                    text: "(".into(),
                    line: start_line,
                    col: start_col,
                    end_line: start_line,
                });
            }
            ')' => {
                bump(&chars, &mut i, &mut line, &mut col);
                toks.push(Token {
                    kind: TokKind::RParen,
                    text: ")".into(),
                    line: start_line,
                    col: start_col,
                    end_line: start_line,
                });
            }
            ';' => {
                let mut raw = String::new();
                while i < chars.len() && chars[i] != '\n' {
                    raw.push(chars[i]);
                    bump(&chars, &mut i, &mut line, &mut col);
                }
                toks.push(Token {
                    kind: TokKind::Comment,
                    text: raw,
                    line: start_line,
                    col: start_col,
                    end_line: start_line,
                });
            }
            '\'' | '`' => {
                let kind = if c == '\'' { TokKind::Quote } else { TokKind::Quasiquote };
                bump(&chars, &mut i, &mut line, &mut col);
                toks.push(Token {
                    kind,
                    text: c.to_string(),
                    line: start_line,
                    col: start_col,
                    end_line: start_line,
                });
            }
            ',' => {
                let mut text = String::from(",");
                bump(&chars, &mut i, &mut line, &mut col);
                let kind = if i < chars.len() && chars[i] == '@' {
                    text.push('@');
                    bump(&chars, &mut i, &mut line, &mut col);
                    TokKind::UnquoteSplice
                } else {
                    TokKind::Unquote
                };
                toks.push(Token {
                    kind,
                    text,
                    line: start_line,
                    col: start_col,
                    end_line: start_line,
                });
            }
            '"' => {
                let mut raw = String::new();
                raw.push('"');
                bump(&chars, &mut i, &mut line, &mut col);
                loop {
                    if i >= chars.len() {
                        return Err(format!(
                            "{}:{}:{}: unterminated text literal",
                            file, start_line, start_col
                        ));
                    }
                    let ch = chars[i];
                    if ch == '"' {
                        raw.push('"');
                        bump(&chars, &mut i, &mut line, &mut col);
                        break;
                    }
                    if ch == '\\' {
                        raw.push('\\');
                        bump(&chars, &mut i, &mut line, &mut col);
                        if i >= chars.len() {
                            return Err(format!(
                                "{}:{}:{}: unterminated escape",
                                file, start_line, start_col
                            ));
                        }
                        raw.push(chars[i]);
                        bump(&chars, &mut i, &mut line, &mut col);
                    } else {
                        raw.push(ch);
                        bump(&chars, &mut i, &mut line, &mut col);
                    }
                }
                let end_line = line;
                toks.push(Token {
                    kind: TokKind::Text,
                    text: raw,
                    line: start_line,
                    col: start_col,
                    end_line,
                });
            }
            '#' => {
                if i + 1 < chars.len() && chars[i + 1] == '\\' {
                    let mut raw = String::new();
                    raw.push('#');
                    bump(&chars, &mut i, &mut line, &mut col);
                    raw.push('\\');
                    bump(&chars, &mut i, &mut line, &mut col);
                    if i >= chars.len() {
                        return Err(format!(
                            "{}:{}:{}: unfinished character literal",
                            file, start_line, start_col
                        ));
                    }
                    if chars[i].is_alphabetic() {
                        while i < chars.len()
                            && (chars[i].is_alphanumeric()
                                || chars[i] == '_'
                                || chars[i] == '-')
                        {
                            raw.push(chars[i]);
                            bump(&chars, &mut i, &mut line, &mut col);
                        }
                    } else {
                        raw.push(chars[i]);
                        bump(&chars, &mut i, &mut line, &mut col);
                    }
                    let end_line = line;
                    toks.push(Token {
                        kind: TokKind::Char,
                        text: raw,
                        line: start_line,
                        col: start_col,
                        end_line,
                    });
                } else if i + 2 < chars.len() && chars[i + 1] == 'b' && chars[i + 2] == '"' {
                    let mut raw = String::from("#b");
                    bump(&chars, &mut i, &mut line, &mut col);
                    bump(&chars, &mut i, &mut line, &mut col);
                    raw.push('"');
                    bump(&chars, &mut i, &mut line, &mut col);
                    loop {
                        if i >= chars.len() {
                            return Err(format!(
                                "{}:{}:{}: unterminated byte literal",
                                file, start_line, start_col
                            ));
                        }
                        let ch = chars[i];
                        if ch == '"' {
                            raw.push('"');
                            bump(&chars, &mut i, &mut line, &mut col);
                            break;
                        }
                        if ch == '\\' {
                            raw.push('\\');
                            bump(&chars, &mut i, &mut line, &mut col);
                            if i >= chars.len() {
                                return Err(format!(
                                    "{}:{}:{}: unterminated escape",
                                    file, start_line, start_col
                                ));
                            }
                            raw.push(chars[i]);
                            bump(&chars, &mut i, &mut line, &mut col);
                        } else {
                            raw.push(ch);
                            bump(&chars, &mut i, &mut line, &mut col);
                        }
                    }
                    let end_line = line;
                    toks.push(Token {
                        kind: TokKind::Bytes,
                        text: raw,
                        line: start_line,
                        col: start_col,
                        end_line,
                    });
                } else {
                    let raw = lex_atom(&chars, &mut i, &mut line, &mut col);
                    toks.push(Token {
                        kind: TokKind::Atom,
                        text: raw,
                        line: start_line,
                        col: start_col,
                        end_line: line,
                    });
                }
            }
            _ => {
                let raw = lex_atom(&chars, &mut i, &mut line, &mut col);
                toks.push(Token {
                    kind: TokKind::Atom,
                    text: raw,
                    line: start_line,
                    col: start_col,
                    end_line: line,
                });
            }
        }
    }

    Ok(toks)
}

// ----------------------------------------------------------------------
// Parser (tokens -> CST with comments)
// ----------------------------------------------------------------------

struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
    file: &'a str,
}

fn parse_file(toks: &[Token], file: &str) -> Result<FileAst, String> {
    let mut p = Parser { toks, pos: 0, file };
    let mut forms = Vec::new();
    let mut pending: Vec<Comment> = Vec::new();
    let mut prev_end_line: Option<u32> = None;

    loop {
        while p.pos < p.toks.len() && p.toks[p.pos].kind == TokKind::Comment {
            let t = p.toks[p.pos].clone();
            let c = Comment { text: clean_comment(&t.text) };
            if t.line == prev_end_line.unwrap_or(u32::MAX) && !forms.is_empty() {
                let last: &mut Node = forms.last_mut().unwrap();
                if last.trailing.is_none() {
                    last.trailing = Some(c);
                } else {
                    pending.push(c);
                }
            } else {
                pending.push(c);
            }
            p.pos += 1;
        }
        if p.pos >= p.toks.len() {
            return Ok(FileAst { forms, eof_comments: pending });
        }
        let t = p.toks[p.pos].clone();
        if t.kind == TokKind::RParen {
            return Err(format!(
                "{}:{}:{}: unexpected ')'",
                file, t.line, t.col
            ));
        }
        let leading = std::mem::take(&mut pending);
        let node = p.parse_node(leading)?;
        prev_end_line = Some(node.end_line);
        forms.push(node);
    }
}

impl<'a> Parser<'a> {
    fn parse_node(&mut self, leading: Vec<Comment>) -> Result<Node, String> {
        if self.pos >= self.toks.len() {
            return Err(format!("{}: unexpected end of input", self.file));
        }
        let tok = self.toks[self.pos].clone();
        self.pos += 1;

        match tok.kind {
            TokKind::Atom => Ok(Node {
                leading,
                kind: NodeKind::Atom(tok.text),
                trailing: None,
                end_line: tok.end_line,
            }),
            TokKind::Text => Ok(Node {
                leading,
                kind: NodeKind::Text(tok.text),
                trailing: None,
                end_line: tok.end_line,
            }),
            TokKind::Bytes => Ok(Node {
                leading,
                kind: NodeKind::Bytes(tok.text),
                trailing: None,
                end_line: tok.end_line,
            }),
            TokKind::Char => Ok(Node {
                leading,
                kind: NodeKind::Char(tok.text),
                trailing: None,
                end_line: tok.end_line,
            }),
            TokKind::LParen => self.parse_list(leading, tok),
            TokKind::Quote
            | TokKind::Quasiquote
            | TokKind::Unquote
            | TokKind::UnquoteSplice => {
                let line = tok.line;
                let col = tok.col;
                let prefix = tok.text.clone();
                let mut lead = leading;
                while self.pos < self.toks.len()
                    && self.toks[self.pos].kind == TokKind::Comment
                {
                    let ct = self.toks[self.pos].clone();
                    lead.push(Comment { text: clean_comment(&ct.text) });
                    self.pos += 1;
                }
                if self.pos >= self.toks.len() {
                    return Err(format!(
                        "{}:{}:{}: expected expression after quote",
                        self.file, line, col
                    ));
                }
                if self.toks[self.pos].kind == TokKind::RParen {
                    let rt = &self.toks[self.pos];
                    return Err(format!(
                        "{}:{}:{}: unexpected ')' after quote",
                        self.file, rt.line, rt.col
                    ));
                }
                let mut operand = self.parse_node(Vec::new())?;
                if !operand.leading.is_empty() {
                    let mut more = std::mem::take(&mut operand.leading);
                    lead.append(&mut more);
                }
                let own_trailing = operand.trailing.take();
                let end_line = operand.end_line;
                Ok(Node {
                    leading: lead,
                    kind: NodeKind::Quote(prefix, Box::new(operand)),
                    trailing: own_trailing,
                    end_line,
                })
            }
            TokKind::RParen => Err(format!(
                "{}:{}:{}: unexpected ')'",
                self.file, tok.line, tok.col
            )),
            TokKind::Comment => Err(format!(
                "{}:{}:{}: unexpected comment",
                self.file, tok.line, tok.col
            )),
        }
    }

    fn parse_list(&mut self, leading: Vec<Comment>, open: Token) -> Result<Node, String> {
        let mut items: Vec<Node> = Vec::new();
        let mut pending: Vec<Comment> = Vec::new();
        let mut prev_end_line: Option<u32> = None;

        loop {
            while self.pos < self.toks.len() && self.toks[self.pos].kind == TokKind::Comment {
                let ct = self.toks[self.pos].clone();
                let c = Comment { text: clean_comment(&ct.text) };
                if ct.line == prev_end_line.unwrap_or(u32::MAX) && !items.is_empty() {
                    let last: &mut Node = items.last_mut().unwrap();
                    if last.trailing.is_none() {
                        last.trailing = Some(c);
                    } else {
                        pending.push(c);
                    }
                } else {
                    pending.push(c);
                }
                self.pos += 1;
            }
            if self.pos >= self.toks.len() {
                return Err(format!(
                    "{}:{}:{}: unclosed list",
                    self.file, open.line, open.col
                ));
            }
            let t = self.toks[self.pos].clone();
            if t.kind == TokKind::RParen {
                self.pos += 1;
                return Ok(Node {
                    leading,
                    kind: NodeKind::List(ListData {
                        items,
                        closing_comments: pending,
                    }),
                    trailing: None,
                    end_line: t.line,
                });
            }
            let item_leading = std::mem::take(&mut pending);
            let node = self.parse_node(item_leading)?;
            prev_end_line = Some(node.end_line);
            items.push(node);
        }
    }
}

// ----------------------------------------------------------------------
// Pretty printer
// ----------------------------------------------------------------------

struct Out {
    buf: String,
    col: usize,
}

impl Out {
    fn new() -> Out {
        Out { buf: String::new(), col: 0 }
    }

    fn write(&mut self, s: &str) {
        self.buf.push_str(s);
        if let Some(pos) = s.rfind('\n') {
            self.col = s[pos + 1..].chars().count();
        } else {
            self.col += s.chars().count();
        }
    }

    fn write_indent(&mut self, n: usize) {
        for _ in 0..n {
            self.buf.push(' ');
        }
        self.col += n;
    }

    fn newline(&mut self) {
        self.buf.push('\n');
        self.col = 0;
    }
}

fn flat_node(node: &Node) -> Option<String> {
    match &node.kind {
        NodeKind::Atom(s)
        | NodeKind::Text(s)
        | NodeKind::Bytes(s)
        | NodeKind::Char(s) => {
            if s.contains('\n') {
                None
            } else {
                Some(s.clone())
            }
        }
        NodeKind::Quote(prefix, operand) => {
            if !operand.leading.is_empty() || operand.trailing.is_some() {
                return None;
            }
            let inner = flat_node(operand)?;
            let mut s = String::new();
            s.push_str(prefix);
            s.push_str(&inner);
            Some(s)
        }
        NodeKind::List(data) => {
            if !data.closing_comments.is_empty() {
                return None;
            }
            let mut s = String::from("(");
            for (i, item) in data.items.iter().enumerate() {
                if !item.leading.is_empty() || item.trailing.is_some() {
                    return None;
                }
                let inner = flat_node(item)?;
                if i > 0 {
                    s.push(' ');
                }
                s.push_str(&inner);
            }
            s.push(')');
            Some(s)
        }
    }
}

fn header_len(items: &[Node]) -> usize {
    let len = items.len();
    if len == 0 {
        return 0;
    }
    let head = match items[0].atom_text() {
        Some(h) => h,
        None => return 1,
    };
    let n = match head {
        "set" => 2,
        "cane" | "unsafe-cane" | "extern" => {
            if let Some(pos) = items.iter().position(|it| it.is_atom("->")) {
                if pos + 1 < len {
                    pos + 2
                } else {
                    pos + 1
                }
            } else {
                2
            }
        }
        "blueprint" | "contract" | "implement" | "test" | "let" | "var" | "if"
        | "while" | "match" => 2,
        "for" => 3,
        "macro" => {
            if len >= 3 && matches!(items[2].kind, NodeKind::List(_)) {
                3
            } else {
                2
            }
        }
        "static" => 3,
        "const" => 2,
        _ => 1,
    };
    n.min(len).max(1)
}

fn emit_leading_comments(comments: &[Comment], indent: usize, out: &mut Out) {
    for c in comments {
        if indent > 0 {
            out.write_indent(indent);
        }
        out.write(&c.text);
        out.newline();
    }
}

fn write_trailing_in_list(c: &Comment, child_indent: usize, out: &mut Out) {
    if out.col + 1 + c.text.chars().count() <= MAX_WIDTH {
        out.write(" ");
        out.write(&c.text);
    } else {
        out.newline();
        out.write_indent(child_indent);
        out.write(&c.text);
    }
}

fn finish_list(data: &ListData, open_col: usize, child_indent: usize, out: &mut Out) {
    if !data.closing_comments.is_empty() {
        out.newline();
        for c in &data.closing_comments {
            out.write_indent(child_indent);
            out.write(&c.text);
            out.newline();
        }
        out.write_indent(open_col);
        out.write(")");
    } else if data
        .items
        .last()
        .map(|it| it.trailing.is_some())
        .unwrap_or(false)
    {
        out.newline();
        out.write_indent(open_col);
        out.write(")");
    } else {
        out.write(")");
    }
}

fn render_node_kind(node: &Node, out: &mut Out, force_break: bool) {
    match &node.kind {
        NodeKind::Atom(s) => out.write(s),
        NodeKind::Text(s) => out.write(s),
        NodeKind::Bytes(s) => out.write(s),
        NodeKind::Char(s) => out.write(s),
        NodeKind::Quote(prefix, operand) => {
            if let Some(flat) = flat_node(node) {
                if out.col + flat.chars().count() <= MAX_WIDTH {
                    out.write(&flat);
                    return;
                }
            }
            out.write(prefix);
            render_node_kind(operand, out, false);
        }
        NodeKind::List(data) => render_list(node, data, out, force_break),
    }
}

fn render_list(node: &Node, data: &ListData, out: &mut Out, force_break: bool) {
    let open_col = out.col;
    if !force_break {
        if let Some(flat) = flat_node(node) {
            if open_col + flat.chars().count() <= MAX_WIDTH {
                out.write(&flat);
                return;
            }
        }
    }

    let child_indent = open_col + 2;

    if data.items.is_empty() {
        out.write("(");
        if data.closing_comments.is_empty() {
            out.newline();
            out.write_indent(open_col);
            out.write(")");
        } else {
            out.newline();
            for c in &data.closing_comments {
                out.write_indent(child_indent);
                out.write(&c.text);
                out.newline();
            }
            out.write_indent(open_col);
            out.write(")");
        }
        return;
    }

    let h0 = header_len(&data.items);
    let mut h = h0.min(data.items.len());
    if h > 1 {
        let mut ok = true;
        let mut cols = open_col + 1;
        for (i, item) in data.items[..h].iter().enumerate() {
            if !item.leading.is_empty() || item.trailing.is_some() {
                ok = false;
                break;
            }
            let flat = match flat_node(item) {
                Some(f) => f,
                None => {
                    ok = false;
                    break;
                }
            };
            if i > 0 {
                cols += 1;
            }
            cols += flat.chars().count();
            if cols > MAX_WIDTH {
                ok = false;
                break;
            }
        }
        if ok
            && h == data.items.len()
            && data.closing_comments.is_empty()
            && cols + 1 > MAX_WIDTH
        {
            ok = false;
        }
        if !ok {
            h = 1;
        }
    }

    if !data.items[0].leading.is_empty() {
        out.write("(");
        out.newline();
        for (idx, item) in data.items.iter().enumerate() {
            emit_leading_comments(&item.leading, child_indent, out);
            out.write_indent(child_indent);
            render_node_kind(item, out, false);
            if let Some(c) = &item.trailing {
                write_trailing_in_list(c, child_indent, out);
            }
            if idx + 1 < data.items.len() {
                out.newline();
            }
        }
        finish_list(data, open_col, child_indent, out);
        return;
    }

    out.write("(");
    for i in 0..h {
        if i > 0 {
            out.write(" ");
        }
        let item = &data.items[i];
        render_node_kind(item, out, false);
        if let Some(c) = &item.trailing {
            write_trailing_in_list(c, child_indent, out);
        }
    }
    for idx in h..data.items.len() {
        out.newline();
        let item = &data.items[idx];
        emit_leading_comments(&item.leading, child_indent, out);
        out.write_indent(child_indent);
        render_node_kind(item, out, false);
        if let Some(c) = &item.trailing {
            write_trailing_in_list(c, child_indent, out);
        }
    }
    finish_list(data, open_col, child_indent, out);
}

// ----------------------------------------------------------------------
// Tests
// ----------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn check_idempotent(src: &str) -> String {
        let a = format_source(src, "test.crips").expect("first format failed");
        let b = format_source(&a, "test.crips").expect("reformat failed");
        assert_eq!(a, b, "not idempotent:\nFIRST:\n{}\nSECOND:\n{}", a, b);
        if !a.is_empty() {
            assert!(a.ends_with('\n'), "missing trailing newline: {:?}", a);
            assert!(!a.ends_with("\n\n"), "double trailing newline: {:?}", a);
        }
        for (idx, line) in a.lines().enumerate() {
            assert!(
                !line.ends_with(' ') && !line.ends_with('\t'),
                "trailing whitespace at line {}: {:?}",
                idx + 1,
                line
            );
            assert!(
                !line.contains('\t'),
                "tab at line {}: {:?}",
                idx + 1,
                line
            );
        }
        a
    }

    #[test]
    fn empty_and_comment_only_files() {
        assert_eq!(format_source("", "t.crips").unwrap(), "");
        assert_eq!(format_source("  \n\t \n", "t.crips").unwrap(), "");
        let only = check_idempotent("; first\n\n  ; second   \n");
        assert_eq!(only, "; first\n; second\n");
    }

    #[test]
    fn top_level_forms_and_comments() {
        let src = "; module comment\n(set A (export x))\n; about B\n(set B (export y)) ; trailing\n";
        let out = check_idempotent(src);
        assert_eq!(
            out,
            "; module comment\n(set A\n  (export x))\n\n; about B\n(set B\n  (export y)) ; trailing\n"
        );
    }

    #[test]
    fn hello_and_bank_examples() {
        let hello = include_str!("../../examples/hello.crips");
        let bank = include_str!("../../examples/bank.crips");
        let h = check_idempotent(hello);
        let b = check_idempotent(bank);
        assert!(h.starts_with("(set Hello\n"), "hello output:\n{}", h);
        assert!(h.contains("(export main)"), "hello output:\n{}", h);
        assert!(h.contains("println"), "hello output:\n{}", h);
        assert!(b.starts_with("(set Bank\n"), "bank output:\n{}", b);
        assert!(
            b.contains("(export Account open withdraw spend)"),
            "bank output:\n{}",
            b
        );
        assert!(b.contains("(blueprint Account"), "bank output:\n{}", b);
        assert!(b.contains("(cane withdraw"), "bank output:\n{}", b);
        assert!(b.contains("(cane spend"), "bank output:\n{}", b);
        assert!(b.contains("(cane main"), "bank output:\n{}", b);
    }

    #[test]
    fn literals_and_quote_sugar_are_preserved() {
        let src = r##"(list #b"a\n\"b\x00" "hi\n\"there\"" #\x #\newline #\space 'sym `(a ,b ,@c) foo'bar)"##;
        let out = check_idempotent(src);
        for needle in [
            "#b\"a\\n\\\"b\\x00\"",
            "\"hi\\n\\\"there\\\"\"",
            "#\\x",
            "#\\newline",
            "#\\space",
            "'sym",
            "`(a ,b ,@c)",
            "foo'bar",
        ] {
            assert!(out.contains(needle), "missing {:?} in:\n{}", needle, out);
        }
    }

    #[test]
    fn multiline_string_token_stays_intact() {
        let src = "(foo \"line1\nline2\" bar)";
        let out = check_idempotent(src);
        assert!(out.contains("\"line1\nline2\""), "out:\n{}", out);
        assert!(out.starts_with("(foo\n"), "out:\n{}", out);
    }

    #[test]
    fn long_list_breaks_and_cane_header_stays() {
        let src = "(cane fibonacci ((n Int)) -> Int (let first (fibonacci (- n 1))) (let second (fibonacci (- n 2))) (+ first second))";
        let out = check_idempotent(src);
        assert!(
            out.starts_with("(cane fibonacci ((n Int)) -> Int\n  (let first"),
            "out:\n{}",
            out
        );
        assert!(out.lines().all(|l| l.chars().count() <= MAX_WIDTH), "out:\n{}", out);

        let wide = format!("(foo {} {})", "a".repeat(60), "b".repeat(60));
        let w = check_idempotent(&wide);
        assert!(w.starts_with("(foo\n  "), "out:\n{}", w);
        assert!(w.lines().all(|l| l.chars().count() <= MAX_WIDTH), "out:\n{}", w);
    }

    #[test]
    fn top_level_set_is_always_expanded() {
        let out = check_idempotent("(set Tiny (export main))");
        assert_eq!(out, "(set Tiny\n  (export main))\n");
    }

    #[test]
    fn nested_comments_and_closing_parens() {
        let src = "(foo bar ; note\n baz ; end\n)";
        let out = check_idempotent(src);
        assert_eq!(out, "(foo\n  bar ; note\n  baz ; end\n)\n");

        let src2 = "(foo ; after head\n  bar)\n";
        let out2 = check_idempotent(src2);
        assert_eq!(out2, "(foo ; after head\n  bar)\n");

        let src3 = "(foo\n  ; before a\n  a b)\n";
        let out3 = check_idempotent(src3);
        assert_eq!(out3, "(foo\n  ; before a\n  a\n  b)\n");

        let src4 = "(foo\n  ; before first\n  ; second line\n  a b)\n";
        let out4 = check_idempotent(src4);
        assert_eq!(out4, "(foo\n  ; before first\n  ; second line\n  a\n  b)\n");
    }

    #[test]
    fn long_trailing_comments_are_degraded_idempotently() {
        let long = "z".repeat(100);
        let src = format!("(foo\n  bar ;{}\n  baz)", long);
        let out = check_idempotent(&src);
        assert!(out.contains(&format!(";{}", long)), "out:\n{}", out);
        assert!(
            out.lines()
                .all(|l| l.chars().count() <= MAX_WIDTH || l.trim_start().starts_with(';')),
            "out:\n{}",
            out
        );

        let top = format!("(a b) ;{}", long);
        let top_out = check_idempotent(&top);
        assert_eq!(top_out, format!("(a b)\n\n;{}\n", long));
    }

    #[test]
    fn errors_are_reported_for_bad_syntax() {
        assert!(format_source("(a b", "x.crips").is_err());
        assert!(format_source("a )", "x.crips").is_err());
        assert!(format_source("\"unterminated", "x.crips").is_err());
        assert!(format_source("#b\"unterminated", "x.crips").is_err());
    }
}
