//! Hygienic, pure, sandboxed compile-time macro expander.
//!
//! Macros are `(macro name (args...) body...)` evaluated in a fuel-limited
//! pure evaluator over syntax values. Quasiquote tags template identifiers
//! with a fresh mark; binders introduced with that mark are alpha-renamed so
//! expansion cannot capture user bindings.

use crate::sexpr::{read_all, Span, Sexp, SexpKind};
use std::collections::HashMap;

const FUEL_LIMIT: u64 = 100_000;
const MAX_EXPANSION_DEPTH: usize = 128;

#[derive(Clone, Debug)]
struct MacroDef {
    params: Vec<String>,
    body: Vec<Sexp>,
    span: Span,
}

pub struct Expander {
    macros: HashMap<String, MacroDef>,
    marks: u32,
    gensyms: u32,
    fuel: u64,
    cur_mark: u32,
}

type Env = HashMap<String, Sexp>;

fn list(items: Vec<Sexp>, span: Span) -> Sexp {
    Sexp::list(items, span)
}

impl Expander {
    pub fn new() -> Self {
        Expander {
            macros: HashMap::new(),
            marks: 1,
            gensyms: 1,
            fuel: 0,
            cur_mark: 0,
        }
    }

    fn fresh_mark(&mut self) -> u32 {
        let m = self.marks;
        self.marks += 1;
        m
    }

    fn fresh_gensym(&mut self, base: &str) -> String {
        let n = self.gensyms;
        self.gensyms += 1;
        format!("{}#{}", base, n)
    }

    fn tick(&mut self, span: Span) -> Result<(), String> {
        self.fuel += 1;
        if self.fuel > FUEL_LIMIT {
            return Err(format!(
                "{}: macro exceeded compile-time fuel limit ({} steps)",
                span, FUEL_LIMIT
            ));
        }
        Ok(())
    }

    /// Collect and remove macro definitions from all files, then expand every
    /// remaining form.
    pub fn expand_program(&mut self, files: Vec<(String, Vec<Sexp>)>) -> Result<Vec<(String, Vec<Sexp>)>, String> {
        // Pass 1: collect macros and strip their definitions.
        let mut stripped = Vec::new();
        for (file, forms) in files {
            let mut out_forms = Vec::new();
            for form in forms {
                if form.head_atom() == Some("macro") || form.head_atom() == Some("syntax") {
                    self.collect_macro(&file, &form)?;
                } else if form.head_atom() == Some("set") {
                    let items = form.items().unwrap();
                    let mut new_items = Vec::new();
                    for (i, it) in items.iter().enumerate() {
                        if i >= 2 && (it.head_atom() == Some("macro") || it.head_atom() == Some("syntax")) {
                            self.collect_macro(&file, it)?;
                        } else {
                            new_items.push(it.clone());
                        }
                    }
                    out_forms.push(Sexp { kind: SexpKind::List(new_items), span: form.span, mark: form.mark });
                } else {
                    out_forms.push(form);
                }
            }
            stripped.push((file, out_forms));
        }
        // Pass 2: expand.
        let mut out = Vec::new();
        for (file, forms) in stripped {
            let mut expanded = Vec::new();
            for form in forms {
                expanded.push(self.expand_form(&file, form, 0)?);
            }
            out.push((file, expanded));
        }
        Ok(out)
    }

    fn collect_macro(&mut self, file: &str, form: &Sexp) -> Result<(), String> {
        let items = form.items().unwrap();
        if items.len() < 2 {
            return Err(format!("{}:{}: macro expects a name", file, form.span));
        }
        let name = items[1]
            .as_atom()
            .ok_or_else(|| format!("{}:{}: macro name must be a symbol", file, form.span))?
            .to_string();
        if items.len() < 3 {
            return Err(format!("{}:{}: macro expects a parameter list", file, form.span));
        }
        let params_items = items[2]
            .items()
            .ok_or_else(|| format!("{}:{}: macro parameters must be a list", file, form.span))?;
        let mut params = Vec::new();
        for p in params_items {
            params.push(
                p.as_atom()
                    .ok_or_else(|| format!("{}:{}: macro parameter must be a symbol", file, p.span))?
                    .to_string(),
            );
        }
        if self.macros.contains_key(&name) {
            return Err(format!("{}:{}: duplicate macro '{}'", file, form.span, name));
        }
        self.macros.insert(
            name,
            MacroDef { params, body: items[3..].to_vec(), span: form.span },
        );
        Ok(())
    }

    fn expand_form(&mut self, file: &str, se: Sexp, depth: usize) -> Result<Sexp, String> {
        if depth > MAX_EXPANSION_DEPTH {
            return Err(format!("{}:{}: macro expansion exceeded depth limit", file, se.span));
        }
        if let SexpKind::List(items) = &se.kind {
            if let Some(head) = items.first().and_then(|x| x.as_atom()) {
                if let Some(md) = self.macros.get(head).cloned() {
                    let args = &items[1..];
                    if args.len() != md.params.len() {
                        return Err(format!(
                            "{}:{}: macro '{}' expects {} argument(s), got {}",
                            file,
                            se.span,
                            head,
                            md.params.len(),
                            args.len()
                        ));
                    }
                    let mark = self.fresh_mark();
                    let mut env: Env = HashMap::new();
                    for (p, a) in md.params.iter().zip(args.iter()) {
                        env.insert(p.clone(), a.clone());
                    }
                    self.fuel = 0;
                    self.cur_mark = mark;
                    let mut result = Sexp::atom("()", se.span);
                    for b in &md.body {
                        result = self.eval(b, &mut env)?;
                    }
                    if result.is_atom("()") && md.body.is_empty() {
                        return Err(format!("{}:{}: macro '{}' produced no syntax", file, se.span, head));
                    }
                    let renamed = self.hygienize(&result, mark);
                    return self.expand_form(file, renamed, depth + 1);
                }
            }
            // Do not expand inside quote forms left from source (only macros use quote).
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(self.expand_form(file, it.clone(), depth)?);
            }
            Ok(Sexp { kind: SexpKind::List(out), span: se.span, mark: se.mark })
        } else {
            Ok(se)
        }
    }

    fn eval(&mut self, se: &Sexp, env: &mut Env) -> Result<Sexp, String> {
        self.tick(se.span)?;
        match &se.kind {
            SexpKind::Atom(a) => {
                if let Some(v) = env.get(a) {
                    return Ok(v.clone());
                }
                match a.as_str() {
                    "true" => Ok(Sexp { kind: SexpKind::Atom("true".into()), span: se.span, mark: 0 }),
                    "false" => Ok(Sexp { kind: SexpKind::Atom("false".into()), span: se.span, mark: 0 }),
                    "()" => Ok(Sexp::atom("()", se.span)),
                    _ => Err(format!(
                        "{}:{}: unbound macro variable '{}' (use quote to refer to symbols)",
                        se.span, "", a
                    )),
                }
            }
            SexpKind::Text(s) => Ok(Sexp { kind: SexpKind::Text(s.clone()), span: se.span, mark: 0 }),
            SexpKind::Char(c) => Ok(Sexp { kind: SexpKind::Char(*c), span: se.span, mark: 0 }),
            SexpKind::Bytes(b) => Ok(Sexp { kind: SexpKind::Bytes(b.clone()), span: se.span, mark: 0 }),
            SexpKind::List(items) => {
                if items.is_empty() {
                    return Ok(Sexp::atom("()", se.span));
                }
                let head = match items[0].as_atom() {
                    Some(h) => h,
                    None => return Err(format!("{}:{}: macro call head must be a symbol", se.span, "")),
                };
                match head {
                    "quote" => {
                        if items.len() != 2 {
                            return Err(format!("macro quote expects one argument at {}", se.span));
                        }
                        Ok(items[1].clone())
                    }
                    "quasiquote" => {
                        if items.len() != 2 {
                            return Err(format!("macro quasiquote expects one argument at {}", se.span));
                        }
                        let mark = self.cur_mark;
                        self.eval_qq(&items[1], env, 1, mark)
                    }
                    "unquote" | "unquote-splicing" => {
                        Err(format!("unquote outside quasiquote at {}", se.span))
                    }
                    "if" => {
                        if items.len() != 3 && items.len() != 4 {
                            return Err(format!("macro if expects 2 or 3 arguments at {}", se.span));
                        }
                        let c = self.eval(&items[1], env)?;
                        if self.truthy(&c, items[1].span)? {
                            self.eval(&items[2], env)
                        } else if items.len() == 4 {
                            self.eval(&items[3], env)
                        } else {
                            Ok(Sexp::atom("()", se.span))
                        }
                    }
                    "let" => {
                        if items.len() < 3 {
                            return Err(format!("macro let expects (let name value body...)", ));
                        }
                        let name = items[1]
                            .as_atom()
                            .ok_or_else(|| format!("macro let binding must be a symbol at {}", se.span))?
                            .to_string();
                        let val = self.eval(&items[2], env)?;
                        let old = env.insert(name.clone(), val);
                        let mut result = Sexp::atom("()", se.span);
                        for b in &items[3..] {
                            result = self.eval(b, env)?;
                        }
                        match old {
                            Some(v) => {
                                env.insert(name, v);
                            }
                            None => {
                                env.remove(&name);
                            }
                        }
                        Ok(result)
                    }
                    "begin" | "do" => {
                        let mut result = Sexp::atom("()", se.span);
                        for b in &items[1..] {
                            result = self.eval(b, env)?;
                        }
                        Ok(result)
                    }
                    "and" => {
                        for b in &items[1..] {
                            let v = self.eval(b, env)?;
                            if !self.truthy(&v, b.span)? {
                                return Ok(Sexp::atom("false", se.span));
                            }
                        }
                        Ok(Sexp::atom("true", se.span))
                    }
                    "or" => {
                        for b in &items[1..] {
                            let v = self.eval(b, env)?;
                            if self.truthy(&v, b.span)? {
                                return Ok(Sexp::atom("true", se.span));
                            }
                        }
                        Ok(Sexp::atom("false", se.span))
                    }
                    "not" => {
                        if items.len() != 2 {
                            return Err(format!("macro not expects one argument at {}", se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        if self.truthy(&v, items[1].span)? {
                            Ok(Sexp::atom("false", se.span))
                        } else {
                            Ok(Sexp::atom("true", se.span))
                        }
                    }
                    "list" => {
                        let mut out = Vec::new();
                        for it in &items[1..] {
                            out.push(self.eval(it, env)?);
                        }
                        Ok(list(out, se.span))
                    }
                    "cons" => {
                        if items.len() != 3 {
                            return Err(format!("macro cons expects two arguments at {}", se.span));
                        }
                        let a = self.eval(&items[1], env)?;
                        let b = self.eval(&items[2], env)?;
                        match b.kind {
                            SexpKind::List(mut xs) if !(xs.len() == 1 && xs[0].is_atom("()")) => {
                                xs.insert(0, a);
                                Ok(list(xs, se.span))
                            }
                            SexpKind::Atom(ref s) if s == "()" => Ok(list(vec![a], se.span)),
                            _ => Err(format!("macro cons expects a list as second argument at {}", se.span)),
                        }
                    }
                    "append" => {
                        let mut out = Vec::new();
                        for it in &items[1..] {
                            let v = self.eval(it, env)?;
                            match v.kind {
                                SexpKind::List(xs) => {
                                    if xs.len() == 1 && xs[0].is_atom("()") {
                                        continue;
                                    }
                                    out.extend(xs);
                                }
                                SexpKind::Atom(ref s) if s == "()" => {}
                                _ => return Err(format!("macro append expects lists at {}", se.span)),
                            }
                        }
                        Ok(list(out, se.span))
                    }
                    "car" | "first" => {
                        if items.len() != 2 {
                            return Err(format!("macro {} expects one argument at {}", head, se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        match v.kind {
                            SexpKind::List(xs) if !xs.is_empty() => Ok(xs[0].clone()),
                            _ => Err(format!("macro {} expects a non-empty list at {}", head, se.span)),
                        }
                    }
                    "cdr" | "rest" => {
                        if items.len() != 2 {
                            return Err(format!("macro {} expects one argument at {}", head, se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        match v.kind {
                            SexpKind::List(xs) if !xs.is_empty() => Ok(list(xs[1..].to_vec(), se.span)),
                            _ => Err(format!("macro {} expects a non-empty list at {}", head, se.span)),
                        }
                    }
                    "len" => {
                        if items.len() != 2 {
                            return Err(format!("macro len expects one argument at {}", se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        match v.kind {
                            SexpKind::List(xs) => {
                                let n = if xs.len() == 1 && xs[0].is_atom("()") { 0 } else { xs.len() };
                                Ok(Sexp::atom(&n.to_string(), se.span))
                            }
                            SexpKind::Text(s) => Ok(Sexp::atom(&s.chars().count().to_string(), se.span)),
                            SexpKind::Atom(a) => Ok(Sexp::atom(&a.chars().count().to_string(), se.span)),
                            _ => Err(format!("macro len expects a list or text at {}", se.span)),
                        }
                    }
                    "empty?" => {
                        if items.len() != 2 {
                            return Err(format!("macro empty? expects one argument at {}", se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        let empty = match &v.kind {
                            SexpKind::List(xs) => xs.is_empty() || (xs.len() == 1 && xs[0].is_atom("()")),
                            SexpKind::Atom(a) => a == "()",
                            SexpKind::Text(s) => s.is_empty(),
                            _ => false,
                        };
                        Ok(Sexp::atom(if empty { "true" } else { "false" }, se.span))
                    }
                    "atom?" => {
                        if items.len() != 2 {
                            return Err(format!("macro atom? expects one argument at {}", se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        let yes = !matches!(v.kind, SexpKind::List(_));
                        Ok(Sexp::atom(if yes { "true" } else { "false" }, se.span))
                    }
                    "symbol?" => {
                        if items.len() != 2 {
                            return Err(format!("macro symbol? expects one argument at {}", se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        let yes = match &v.kind {
                            SexpKind::Atom(a) => a.parse::<i64>().is_err() && a != "true" && a != "false",
                            _ => false,
                        };
                        Ok(Sexp::atom(if yes { "true" } else { "false" }, se.span))
                    }
                    "number?" => {
                        if items.len() != 2 {
                            return Err(format!("macro number? expects one argument at {}", se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        let yes = match &v.kind {
                            SexpKind::Atom(a) => a.parse::<f64>().is_ok(),
                            _ => false,
                        };
                        Ok(Sexp::atom(if yes { "true" } else { "false" }, se.span))
                    }
                    "text?" => {
                        if items.len() != 2 {
                            return Err(format!("macro text? expects one argument at {}", se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        Ok(Sexp::atom(if matches!(v.kind, SexpKind::Text(_)) { "true" } else { "false" }, se.span))
                    }
                    "to-text" => {
                        if items.len() != 2 {
                            return Err(format!("macro to-text expects one argument at {}", se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        let s = match &v.kind {
                            SexpKind::Atom(a) => a.clone(),
                            SexpKind::Text(s) => s.clone(),
                            SexpKind::Char(c) => c.to_string(),
                            _ => return Err(format!("macro to-text expects an atom or text at {}", se.span)),
                        };
                        Ok(Sexp { kind: SexpKind::Text(s), span: se.span, mark: 0 })
                    }
                    "from-text" => {
                        if items.len() != 2 {
                            return Err(format!("macro from-text expects one argument at {}", se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        match v.kind {
                            SexpKind::Text(s) => Ok(Sexp::atom(&s, se.span)),
                            SexpKind::Atom(a) => Ok(Sexp::atom(&a, se.span)),
                            _ => Err(format!("macro from-text expects text at {}", se.span)),
                        }
                    }
                    "concat" => {
                        let mut s = String::new();
                        for it in &items[1..] {
                            let v = self.eval(it, env)?;
                            match v.kind {
                                SexpKind::Text(x) => s.push_str(&x),
                                SexpKind::Atom(a) => s.push_str(&a),
                                _ => return Err(format!("macro concat expects atoms or text at {}", se.span)),
                            }
                        }
                        Ok(Sexp { kind: SexpKind::Text(s), span: se.span, mark: 0 })
                    }
                    "gensym" => {
                        let base = if items.len() >= 2 {
                            match self.eval(&items[1], env)?.kind {
                                SexpKind::Atom(a) => a,
                                SexpKind::Text(s) => s,
                                _ => "g".to_string(),
                            }
                        } else {
                            "g".to_string()
                        };
                        let g = self.fresh_gensym(&base);
                        Ok(Sexp::atom(&g, se.span))
                    }
                    "error" => {
                        let msg = if items.len() >= 2 {
                            match self.eval(&items[1], env)?.kind {
                                SexpKind::Text(s) => s,
                                SexpKind::Atom(a) => a,
                                _ => "macro error".into(),
                            }
                        } else {
                            "macro error".into()
                        };
                        Err(format!("{}: macro error: {}", se.span, msg))
                    }
                    "+" | "-" | "*" | "/" | "%" | "min" | "max" => {
                        let mut nums = Vec::new();
                        for it in &items[1..] {
                            let v = self.eval(it, env)?;
                            nums.push(self.int_of(&v, it.span)?);
                        }
                        if nums.is_empty() {
                            return Err(format!("macro {} expects numbers at {}", head, se.span));
                        }
                        let mut acc = nums[0];
                        for &n in &nums[1..] {
                            acc = match head {
                                "+" => acc.wrapping_add(n),
                                "-" => acc.wrapping_sub(n),
                                "*" => acc.wrapping_mul(n),
                                "/" => {
                                    if n == 0 {
                                        return Err(format!("macro division by zero at {}", se.span));
                                    }
                                    acc / n
                                }
                                "%" => {
                                    if n == 0 {
                                        return Err(format!("macro modulo by zero at {}", se.span));
                                    }
                                    acc % n
                                }
                                "min" => acc.min(n),
                                "max" => acc.max(n),
                                _ => unreachable!(),
                            };
                        }
                        if nums.len() == 1 && head == "-" {
                            acc = -acc;
                        }
                        Ok(Sexp::atom(&acc.to_string(), se.span))
                    }
                    "=" | "!=" | "<" | "<=" | ">" | ">=" => {
                        if items.len() != 3 {
                            return Err(format!("macro {} expects two arguments at {}", head, se.span));
                        }
                        let a = self.eval(&items[1], env)?;
                        let b = self.eval(&items[2], env)?;
                        let res = if head == "=" {
                            sexp_eq(&a, &b)
                        } else if head == "!=" {
                            !sexp_eq(&a, &b)
                        } else {
                            let x = self.int_of(&a, se.span)?;
                            let y = self.int_of(&b, se.span)?;
                            match head {
                                "<" => x < y,
                                "<=" => x <= y,
                                ">" => x > y,
                                _ => x >= y,
                            }
                        };
                        Ok(Sexp::atom(if res { "true" } else { "false" }, se.span))
                    }
                    _ => Err(format!("{}: unknown macro operation '{}'", se.span, head)),
                }
            }
        }
    }

    fn truthy(&self, v: &Sexp, span: Span) -> Result<bool, String> {
        match &v.kind {
            SexpKind::Atom(a) if a == "true" => Ok(true),
            SexpKind::Atom(a) if a == "false" => Ok(false),
            _ => Err(format!("{}: macro condition must be true or false", span)),
        }
    }

    fn int_of(&self, v: &Sexp, span: Span) -> Result<i64, String> {
        match &v.kind {
            SexpKind::Atom(a) => a
                .parse::<i64>()
                .map_err(|_| format!("{}: macro expected an integer, got '{}'", span, a)),
            _ => Err(format!("{}: macro expected an integer", span)),
        }
    }

    fn eval_qq(&mut self, se: &Sexp, env: &mut Env, depth: usize, mark: u32) -> Result<Sexp, String> {
        self.tick(se.span)?;
        match &se.kind {
            SexpKind::List(items) => {
                if items.first().and_then(|x| x.as_atom()) == Some("unquote") && depth == 1 {
                    if items.len() != 2 {
                        return Err(format!("{}: unquote expects one argument", se.span));
                    }
                    return self.eval(&items[1], env);
                }
                if items.first().and_then(|x| x.as_atom()) == Some("quasiquote") {
                    let inner = self.eval_qq(&items[1], env, depth + 1, mark)?;
                    return Ok(list(
                        vec![Sexp::atom("quasiquote", se.span), inner],
                        se.span,
                    ));
                }
                let mut out = Vec::new();
                for it in items {
                    if depth == 1
                        && it.head_atom() == Some("unquote-splicing")
                        && it.items().map(|x| x.len()) == Some(2)
                    {
                        let spliced = self.eval(&it.items().unwrap()[1], env)?;
                        match spliced.kind {
                            SexpKind::List(xs) => {
                                if !(xs.len() == 1 && xs[0].is_atom("()")) {
                                    out.extend(xs);
                                }
                            }
                            SexpKind::Atom(ref a) if a == "()" => {}
                            _ => {
                                return Err(format!(
                                    "{}: unquote-splicing expects a list",
                                    it.span
                                ))
                            }
                        }
                    } else {
                        out.push(self.eval_qq(it, env, depth, mark)?);
                    }
                }
                Ok(Sexp { kind: SexpKind::List(out), span: se.span, mark })
            }
            SexpKind::Atom(_) => Ok(Sexp { kind: se.kind.clone(), span: se.span, mark }),
            _ => Ok(Sexp { kind: se.kind.clone(), span: se.span, mark: 0 }),
        }
    }

    fn hygienize(&mut self, se: &Sexp, mark: u32) -> Sexp {
        let mut env: HashMap<String, String> = HashMap::new();
        self.rename(se, mark, &mut env)
    }

    fn rename(&mut self, se: &Sexp, mark: u32, env: &mut HashMap<String, String>) -> Sexp {
        match &se.kind {
            SexpKind::Atom(a) => {
                if se.mark == mark {
                    if let Some(new) = env.get(a) {
                        return Sexp::atom(new, se.span);
                    }
                }
                se.clone()
            }
            SexpKind::Text(_) | SexpKind::Bytes(_) | SexpKind::Char(_) => se.clone(),
            SexpKind::List(items) => {
                if items.is_empty() {
                    return se.clone();
                }
                let head = items[0].as_atom().unwrap_or("");
                // Sequence forms whose `let`/`var` extends over following siblings.
                if head == "do" || head == "unsafe" {
                    let mut new_env = env.clone();
                    let mut out = vec![items[0].clone()];
                    for it in &items[1..] {
                        out.push(self.rename_seq_form(it, mark, &mut new_env));
                    }
                    return Sexp { kind: SexpKind::List(out), span: se.span, mark: se.mark };
                }
                match head {
                    "let" | "var" if items.len() >= 3 => {
                        let val = self.rename(&items[2], mark, env);
                        let mut out = vec![items[0].clone()];
                        // binder itself does not need renaming at use site, but a fresh name avoids collisions
                        let name = items[1].as_atom().unwrap_or("");
                        let new_name = self.bind_name(items[1].clone(), name, mark, env);
                        out.push(new_name);
                        out.push(val);
                        for extra in &items[3..] {
                            out.push(self.rename(extra, mark, env));
                        }
                        Sexp { kind: SexpKind::List(out), span: se.span, mark: se.mark }
                    }
                    "cane" => {
                        // anonymous lambda: (cane ((p T)...) -> R body...)
                        let mut new_env = env.clone();
                        let mut out = vec![items[0].clone()];
                        if items.len() > 1 {
                            if let Some(params) = items[1].items() {
                                let mut new_params = Vec::new();
                                for p in params {
                                    if let Some(pi) = p.items() {
                                        let mut np = pi.to_vec();
                                        if !np.is_empty() {
                                            if let Some(pn) = np[0].as_atom() {
                                                let nn = self.bind_name(np[0].clone(), pn, mark, &mut new_env);
                                                np[0] = nn;
                                            }
                                        }
                                        new_params.push(Sexp::list(np, p.span));
                                    } else {
                                        new_params.push(p.clone());
                                    }
                                }
                                out.push(Sexp::list(new_params, items[1].span));
                            } else {
                                out.push(items[1].clone());
                            }
                        }
                        // copy ->, ret, where, then rename body sequentially
                        let mut i = 2;
                        while i < items.len() {
                            if items[i].head_atom() == Some("where") {
                                out.push(items[i].clone());
                                i += 1;
                                break;
                            }
                            out.push(items[i].clone());
                            i += 1;
                            if i >= 2 && i - 2 == 2 {
                                // after ret, next may be where or body
                            }
                            if i > 3 {
                                break;
                            }
                        }
                        while i < items.len() {
                            out.push(self.rename_seq_form(&items[i], mark, &mut new_env));
                            i += 1;
                        }
                        Sexp { kind: SexpKind::List(out), span: se.span, mark: se.mark }
                    }
                    "for" if items.len() >= 3 => {
                        let mut new_env = env.clone();
                        let mut pat = items[1].clone();
                        self.rename_pattern(&mut pat, mark, &mut new_env);
                        let iter = self.rename(&items[2], mark, env);
                        let mut out = vec![items[0].clone(), pat, iter];
                        for it in &items[3..] {
                            out.push(self.rename_seq_form(it, mark, &mut new_env));
                        }
                        Sexp { kind: SexpKind::List(out), span: se.span, mark: se.mark }
                    }
                    "match" if items.len() >= 2 => {
                        let scrut = self.rename(&items[1], mark, env);
                        let mut out = vec![items[0].clone(), scrut];
                        for arm in &items[2..] {
                            out.push(self.rename_arm(arm, mark, env));
                        }
                        Sexp { kind: SexpKind::List(out), span: se.span, mark: se.mark }
                    }
                    "quote" | "quasiquote" => se.clone(),
                    _ => {
                        let mut out = Vec::with_capacity(items.len());
                        for it in items {
                            out.push(self.rename(it, mark, env));
                        }
                        Sexp { kind: SexpKind::List(out), span: se.span, mark: se.mark }
                    }
                }
            }
        }
    }

    fn rename_seq_form(&mut self, it: &Sexp, mark: u32, env: &mut HashMap<String, String>) -> Sexp {
        // A let/var directly in a sequence extends env to later siblings.
        if let SexpKind::List(items) = &it.kind {
            let head = items.first().and_then(|x| x.as_atom()).unwrap_or("");
            if (head == "let" || head == "var") && items.len() == 3 {
                let val = self.rename(&items[2], mark, env);
                let name = items[1].as_atom().unwrap_or("");
                let new_name = self.bind_name(items[1].clone(), name, mark, env);
                return Sexp {
                    kind: SexpKind::List(vec![items[0].clone(), new_name, val]),
                    span: it.span,
                    mark: it.mark,
                };
            }
        }
        self.rename(it, mark, env)
    }

    fn bind_name(
        &mut self,
        node: Sexp,
        name: &str,
        mark: u32,
        env: &mut HashMap<String, String>,
    ) -> Sexp {
        if node.mark == mark && !name.is_empty() && name != "_" {
            let fresh = self.fresh_gensym(name);
            env.insert(name.to_string(), fresh.clone());
            Sexp::atom(&fresh, node.span)
        } else {
            node
        }
    }

    fn rename_pattern(&mut self, pat: &mut Sexp, mark: u32, env: &mut HashMap<String, String>) {
        match &mut pat.kind {
            SexpKind::Atom(a) => {
                if pat.mark == mark
                    && a != "_"
                    && a != "true"
                    && a != "false"
                    && crate::ast::parse_int_atom(a).is_none()
                    && !a.starts_with(':')
                {
                    if let Some(new) = env.get(a) {
                        *a = new.clone();
                    } else {
                        let fresh = self.fresh_gensym(a);
                        env.insert(a.clone(), fresh.clone());
                        *a = fresh;
                    }
                }
            }
            SexpKind::List(items) => {
                if items.first().and_then(|x| x.as_atom()) == Some("or") {
                    // keep simple: no binder introduction across or branches
                }
                for sub in items.iter_mut().skip(1) {
                    self.rename_pattern(sub, mark, env);
                }
            }
            _ => {}
        }
    }

    fn rename_arm(&mut self, arm: &Sexp, mark: u32, env: &HashMap<String, String>) -> Sexp {
        let items = match arm.items() {
            Some(x) if !x.is_empty() => x,
            _ => return arm.clone(),
        };
        let mut new_env = env.clone();
        let mut pat = items[0].clone();
        self.rename_pattern(&mut pat, mark, &mut new_env);
        let mut out = vec![pat];
        let mut i = 1;
        // optional guard (when ...)
        if i < items.len() && items[i].head_atom() == Some("when") {
            out.push(self.rename(&items[i], mark, &mut new_env));
            i += 1;
        }
        while i < items.len() {
            out.push(self.rename_seq_form(&items[i], mark, &mut new_env));
            i += 1;
        }
        Sexp { kind: SexpKind::List(out), span: arm.span, mark: arm.mark }
    }
}

fn sexp_eq(a: &Sexp, b: &Sexp) -> bool {
    match (&a.kind, &b.kind) {
        (SexpKind::Atom(x), SexpKind::Atom(y)) => x == y,
        (SexpKind::Text(x), SexpKind::Text(y)) => x == y,
        (SexpKind::Char(x), SexpKind::Char(y)) => x == y,
        (SexpKind::Bytes(x), SexpKind::Bytes(y)) => x == y,
        (SexpKind::List(x), SexpKind::List(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| sexp_eq(p, q))
        }
        _ => false,
    }
}

pub fn expand_files(files: Vec<(String, String)>) -> Result<Vec<(String, Vec<Sexp>)>, String> {
    let mut parsed = Vec::new();
    for (name, src) in files {
        let forms = read_all(&src, &name)?;
        parsed.push((name, forms));
    }
    let mut ex = Expander::new();
    ex.expand_program(parsed)
}
