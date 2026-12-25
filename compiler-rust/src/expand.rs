//! Hygienic, pure, sandboxed compile-time macro expander.
//!
//! Macros are `(macro name (args...) body...)` evaluated in a fuel-limited
//! pure evaluator over syntax values. Quasiquote tags template identifiers
//! with a fresh introduction scope and the macro's definition-site context;
//! binders introduced with that scope are alpha-renamed so expansion cannot
//! capture user bindings. Free template identifiers are resolved against the
//! definition-site environment and rewritten to hidden canonical spellings
//! understood by the checker resolver.

use crate::sexpr::{read_all, DefContext, Hygiene, HygieneTag, Span, Sexp, SexpKind};
use std::collections::{BTreeMap, HashMap, HashSet};

const FUEL_LIMIT: u64 = 100_000;
const MAX_EXPANSION_DEPTH: usize = 128;

#[derive(Clone, Debug)]
struct MacroDef {
    params: Vec<String>,
    body: Vec<Sexp>,
    span: Span,
    def: DefContext,
}

pub struct Expander {
    macros: HashMap<String, MacroDef>,
    marks: u32,
    gensyms: u32,
    fuel: u64,
    cur_mark: u32,
    cur_def: Option<DefContext>,
    constructors: HashSet<String>,
    contract_methods: HashSet<String>,
    macro_names: HashSet<String>,
}

type Env = HashMap<String, Sexp>;

fn list(items: Vec<Sexp>, span: Span) -> Sexp {
    Sexp::list(items, span)
}

#[derive(Clone, Debug, Default)]
struct UseSummary {
    set: String,
    alias: Option<String>,
    items: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default)]
struct SetSummary {
    file: String,
    decls: Vec<String>,
    exports: Vec<String>,
    uses: Vec<UseSummary>,
    blueprint_cases: Vec<(String, String)>, // (blueprint, case)
    contracts: Vec<String>,
    contract_methods: Vec<(String, String)>, // (contract, method)
}

fn set_name_of_forms(forms: &[Sexp]) -> String {
    if forms.len() == 1 && forms[0].head_atom() == Some("set") {
        forms[0]
            .items()
            .and_then(|items| items.get(1))
            .and_then(|x| x.as_atom())
            .unwrap_or("Main")
            .to_string()
    } else {
        "Main".to_string()
    }
}

fn member_forms(forms: &[Sexp]) -> Vec<&Sexp> {
    if forms.len() == 1 && forms[0].head_atom() == Some("set") {
        forms[0]
            .items()
            .map(|items| items.iter().skip(2).collect())
            .unwrap_or_default()
    } else {
        forms.iter().collect()
    }
}

fn parse_use_syntax(se: &Sexp) -> Option<UseSummary> {
    let items = se.items()?;
    if items.first()?.as_atom() != Some("use") {
        return None;
    }
    let set = items.get(1)?.as_atom()?.to_string();
    let mut alias = None;
    let mut names = None;
    let mut i = 2;
    while i < items.len() {
        if items[i].is_atom("as") {
            if i + 1 >= items.len() {
                break;
            }
            alias = items[i + 1].as_atom().map(|s| s.to_string());
            i += 2;
        } else if let Some(inner) = items[i].items() {
            let mut ns = Vec::new();
            let mut ok = true;
            for n in inner {
                match n.as_atom() {
                    Some(a) => ns.push(a.to_string()),
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                names = Some(ns);
            }
            i += 1;
        } else {
            break;
        }
    }
    Some(UseSummary { set, alias, items: names })
}

fn header_syntax_name(se: &Sexp) -> Option<&str> {
    if let Some(a) = se.as_atom() {
        return Some(a);
    }
    se.items()?.first()?.as_atom()
}

fn decl_syntax_name(form: &Sexp) -> Option<&str> {
    let items = form.items()?;
    match items.first()?.as_atom()? {
        "blueprint" | "cane" | "unsafe-cane" | "contract" => {
            items.get(1).and_then(header_syntax_name)
        }
        "const" | "static" => items.get(1).and_then(|x| x.as_atom()),
        "extern" => {
            let mut idx = 1;
            if matches!(items.get(idx).map(|x| &x.kind), Some(SexpKind::Text(_))) {
                idx += 1;
            }
            items.get(idx).and_then(|x| x.as_atom())
        }
        _ => None,
    }
}

fn collect_summaries(files: &[(String, Vec<Sexp>)]) -> HashMap<String, SetSummary> {
    let mut summaries: HashMap<String, SetSummary> = HashMap::new();
    for (file, forms) in files {
        let set_name = set_name_of_forms(forms);
        let summary = summaries.entry(set_name).or_insert_with(|| SetSummary {
            file: file.clone(),
            ..SetSummary::default()
        });
        for member in member_forms(forms) {
            let items = match member.items() {
                Some(x) if !x.is_empty() => x,
                _ => continue,
            };
            match items[0].as_atom() {
                Some("use") => {
                    if let Some(u) = parse_use_syntax(member) {
                        summary.uses.push(u);
                    }
                }
                Some("export") => {
                    for e in &items[1..] {
                        if let Some(name) = e.as_atom() {
                            summary.exports.push(name.to_string());
                        }
                    }
                }
                Some("blueprint") => {
                    if let Some(bp_name) = items.get(1).and_then(header_syntax_name) {
                        summary.decls.push(bp_name.to_string());
                        for clause in items.iter().skip(2) {
                            let ci = match clause.items() {
                                Some(x) if !x.is_empty() => x,
                                _ => continue,
                            };
                            let case_idx = match ci.first().and_then(|x| x.as_atom()) {
                                Some("case") => 1,
                                Some("private") if ci.get(1).and_then(|x| x.as_atom()) == Some("case") => 2,
                                _ => continue,
                            };
                            if let Some(case_name) = ci.get(case_idx).and_then(|x| x.as_atom()) {
                                summary
                                    .blueprint_cases
                                    .push((bp_name.to_string(), case_name.to_string()));
                            }
                        }
                    }
                }
                Some("contract") => {
                    if let Some(cname) = items.get(1).and_then(header_syntax_name) {
                        summary.decls.push(cname.to_string());
                        summary.contracts.push(cname.to_string());
                        for member in items.iter().skip(2) {
                            let mi = match member.items() {
                                Some(x) if !x.is_empty() => x,
                                _ => continue,
                            };
                            if mi.first().and_then(|x| x.as_atom()) != Some("cane") {
                                continue;
                            }
                            if let Some(mname) = mi.get(1).and_then(header_syntax_name) {
                                summary
                                    .contract_methods
                                    .push((cname.to_string(), mname.to_string()));
                            }
                        }
                    }
                }
                _ => {
                    if let Some(name) = decl_syntax_name(member) {
                        summary.decls.push(name.to_string());
                    }
                }
            }
        }
    }
    summaries
}

fn collect_global_names(
    files: &[(String, Vec<Sexp>)],
) -> (HashSet<String>, HashSet<String>, HashSet<String>) {
    let mut constructors = HashSet::new();
    let mut contract_methods = HashSet::new();
    let mut macro_names = HashSet::new();
    for (_, forms) in files {
        for member in member_forms(forms) {
            let items = match member.items() {
                Some(x) if !x.is_empty() => x,
                _ => continue,
            };
            match items[0].as_atom() {
                Some("macro") | Some("syntax") => {
                    if let Some(name) = items.get(1).and_then(|x| x.as_atom()) {
                        macro_names.insert(name.to_string());
                    }
                }
                Some("blueprint") => {
                    for clause in items.iter().skip(2) {
                        if clause.head_atom() == Some("case") {
                            if let Some(name) = clause
                                .items()
                                .and_then(|ci| ci.get(1))
                                .and_then(|x| x.as_atom())
                            {
                                constructors.insert(name.to_string());
                            }
                        }
                    }
                }
                Some("contract") => {
                    for method in items.iter().skip(2) {
                        if method.head_atom() == Some("cane") {
                            if let Some(name) = method
                                .items()
                                .and_then(|mi| mi.get(1))
                                .and_then(header_syntax_name)
                            {
                                contract_methods.insert(name.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    (constructors, contract_methods, macro_names)
}

fn build_def_context(
    set_name: &str,
    file: &str,
    summaries: &HashMap<String, SetSummary>,
) -> DefContext {
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut namespaces: BTreeMap<String, String> = BTreeMap::new();
    let mut local_decls: Vec<String> = Vec::new();
    let mut exports: Vec<String> = Vec::new();
    let mut constructors: Vec<(String, String)> = Vec::new();
    let mut contract_methods: Vec<(String, String)> = Vec::new();

    if let Some(pre) = summaries.get("Prelude") {
        for e in &pre.exports {
            names.insert(e.clone(), format!("Prelude.{}", e));
        }
        for (bp, case) in &pre.blueprint_cases {
            if pre.exports.contains(bp) || bp == "Prelude" {
                constructors.push((case.clone(), format!("@crips-import:Prelude:{}", bp)));
            }
        }
        for (contract, method) in &pre.contract_methods {
            if pre.exports.contains(contract) {
                contract_methods.push((
                    method.clone(),
                    format!("@crips-import:Prelude:{}", contract),
                ));
            }
        }
    }
    if let Some(s) = summaries.get(set_name) {
        let mut decls: Vec<String> = s.decls.clone();
        decls.sort();
        decls.dedup();
        for d in &decls {
            names.insert(d.clone(), format!("{}.{}", set_name, d));
        }
        for (bp, case) in &s.blueprint_cases {
            constructors.push((case.clone(), format!("@crips:{}:{}", set_name, bp)));
        }
        for (contract, method) in &s.contract_methods {
            contract_methods.push((
                method.clone(),
                format!("@crips:{}:{}", set_name, contract),
            ));
        }
        for u in &s.uses {
            if u.set == set_name {
                continue;
            }
            let target = summaries.get(&u.set);
            if let Some(items) = &u.items {
                for item in items {
                    names.insert(item.clone(), format!("{}.{}", u.set, item));
                    if let Some(target) = target {
                        if target.blueprint_cases.iter().any(|(bp, _)| bp == item) {
                            for (bp, case) in &target.blueprint_cases {
                                if bp == item {
                                    constructors.push((
                                        case.clone(),
                                        format!("@crips-import:{}:{}", u.set, bp),
                                    ));
                                }
                            }
                        }
                        if target.contracts.iter().any(|c| c == item) {
                            for (contract, method) in &target.contract_methods {
                                if contract == item {
                                    contract_methods.push((
                                        method.clone(),
                                        format!("@crips-import:{}:{}", u.set, contract),
                                    ));
                                }
                            }
                        }
                    }
                }
                if let Some(alias) = &u.alias {
                    namespaces.insert(alias.clone(), u.set.clone());
                }
            } else {
                let alias = u.alias.clone().unwrap_or_else(|| u.set.clone());
                namespaces.insert(alias, u.set.clone());
                if u.alias.is_none() {
                    namespaces.insert(u.set.clone(), u.set.clone());
                    if let Some(last) = u.set.rsplit('.').next() {
                        namespaces
                            .entry(last.to_string())
                            .or_insert_with(|| u.set.clone());
                    }
                }
            }
        }
        local_decls = decls;
        let mut ex = s.exports.clone();
        ex.sort();
        ex.dedup();
        exports = ex;
    }

    DefContext {
        set: set_name.to_string(),
        file: file.to_string(),
        names: names.into_iter().collect(),
        namespaces: namespaces.into_iter().collect(),
        local_decls,
        exports,
        constructors,
        contract_methods,
    }
}

impl Expander {
    pub fn new() -> Self {
        Expander {
            macros: HashMap::new(),
            marks: 1,
            gensyms: 1,
            fuel: 0,
            cur_mark: 0,
            cur_def: None,
            constructors: HashSet::new(),
            contract_methods: HashSet::new(),
            macro_names: HashSet::new(),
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
        // Pre-pass: collect syntactic set/import/declaration summaries and
        // program-wide global names before collecting any macro contexts.
        let summaries = collect_summaries(&files);
        let (constructors, contract_methods, macro_names) = collect_global_names(&files);
        self.constructors = constructors;
        self.contract_methods = contract_methods;
        self.macro_names = macro_names;

        // Pass 1: collect macros (with definition-site context) and strip them.
        let mut stripped = Vec::new();
        for (file, forms) in files {
            let set_name = set_name_of_forms(&forms);
            let def = build_def_context(&set_name, &file, &summaries);
            let mut out_forms = Vec::new();
            for form in forms {
                if form.head_atom() == Some("macro") || form.head_atom() == Some("syntax") {
                    self.collect_macro(&file, &form, &def)?;
                } else if form.head_atom() == Some("set") {
                    let items = form.items().unwrap();
                    let mut new_items = Vec::new();
                    for (i, it) in items.iter().enumerate() {
                        if i >= 2 && (it.head_atom() == Some("macro") || it.head_atom() == Some("syntax")) {
                            self.collect_macro(&file, it, &def)?;
                        } else {
                            new_items.push(it.clone());
                        }
                    }
                    out_forms.push(Sexp {
                        kind: SexpKind::List(new_items),
                        span: form.span,
                        hygiene: form.hygiene.clone(),
                    });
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

    fn collect_macro(&mut self, file: &str, form: &Sexp, def: &DefContext) -> Result<(), String> {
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
            MacroDef { params, body: items[3..].to_vec(), span: form.span, def: def.clone() },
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
                    self.cur_def = Some(md.def.clone());
                    let mut result = Sexp::atom("()", se.span);
                    for b in &md.body {
                        result = self.eval(b, &mut env)?;
                    }
                    if result.is_atom("()") && md.body.is_empty() {
                        return Err(format!("{}:{}: macro '{}' produced no syntax", file, se.span, head));
                    }
                    let renamed = self.hygienize(&result, mark, &md.def)?;
                    return self.expand_form(file, renamed, depth + 1);
                }
            }
            // Do not expand inside quote forms left from source (only macros use quote).
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(self.expand_form(file, it.clone(), depth)?);
            }
            Ok(Sexp { kind: SexpKind::List(out), span: se.span, hygiene: se.hygiene.clone() })
        } else {
            Ok(se)
        }
    }

    fn current_template_hygiene(&self) -> Hygiene {
        match (&self.cur_def, self.cur_mark) {
            (Some(def), m) if m != 0 => Hygiene::template(m, def),
            _ => Hygiene::default(),
        }
    }

    fn template_sexp(&self, kind: SexpKind, span: Span) -> Sexp {
        Sexp { kind, span, hygiene: self.current_template_hygiene() }
    }

    /// Tag a syntax tree constructed by the macro evaluator (e.g. `quote`)
    /// as template-introduced for the current macro invocation.
    fn tag_current_tree(&self, se: &Sexp) -> Sexp {
        let kind = match &se.kind {
            SexpKind::List(items) => {
                SexpKind::List(items.iter().map(|it| self.tag_current_tree(it)).collect())
            }
            other => other.clone(),
        };
        self.template_sexp(kind, se.span)
    }

    fn eval(&mut self, se: &Sexp, env: &mut Env) -> Result<Sexp, String> {
        self.tick(se.span)?;
        match &se.kind {
            SexpKind::Atom(a) => {
                if let Some(v) = env.get(a) {
                    return Ok(v.clone());
                }
                match a.as_str() {
                    "true" => Ok(Sexp { kind: SexpKind::Atom("true".into()), span: se.span, hygiene: Hygiene::default() }),
                    "false" => Ok(Sexp { kind: SexpKind::Atom("false".into()), span: se.span, hygiene: Hygiene::default() }),
                    "()" => Ok(Sexp::atom("()", se.span)),
                    _ => Err(format!(
                        "{}:{}: unbound macro variable '{}' (use quote to refer to symbols)",
                        se.span, "", a
                    )),
                }
            }
            SexpKind::Text(s) => Ok(Sexp { kind: SexpKind::Text(s.clone()), span: se.span, hygiene: Hygiene::default() }),
            SexpKind::Char(c) => Ok(Sexp { kind: SexpKind::Char(*c), span: se.span, hygiene: Hygiene::default() }),
            SexpKind::Bytes(b) => Ok(Sexp { kind: SexpKind::Bytes(b.clone()), span: se.span, hygiene: Hygiene::default() }),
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
                        Ok(self.tag_current_tree(&items[1]))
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
                        Ok(self.template_sexp(SexpKind::List(out), se.span))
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
                                Ok(self.template_sexp(SexpKind::List(xs), se.span))
                            }
                            SexpKind::Atom(ref s) if s == "()" => {
                                Ok(self.template_sexp(SexpKind::List(vec![a]), se.span))
                            }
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
                        Ok(self.template_sexp(SexpKind::List(out), se.span))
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
                        Ok(Sexp { kind: SexpKind::Text(s), span: se.span, hygiene: Hygiene::default() })
                    }
                    "from-text" => {
                        if items.len() != 2 {
                            return Err(format!("macro from-text expects one argument at {}", se.span));
                        }
                        let v = self.eval(&items[1], env)?;
                        match v.kind {
                            SexpKind::Text(s) => Ok(Sexp {
                                kind: SexpKind::Atom(s),
                                span: se.span,
                                hygiene: self.current_template_hygiene(),
                            }),
                            SexpKind::Atom(a) => Ok(Sexp {
                                kind: SexpKind::Atom(a),
                                span: se.span,
                                hygiene: self.current_template_hygiene(),
                            }),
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
                        Ok(Sexp { kind: SexpKind::Text(s), span: se.span, hygiene: Hygiene::default() })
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
                        Ok(Sexp {
                            kind: SexpKind::Atom(g),
                            span: se.span,
                            hygiene: self.current_template_hygiene(),
                        })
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
                    if items.len() != 2 {
                        return Err(format!("{}: nested quasiquote expects one argument", se.span));
                    }
                    let inner = self.eval_qq(&items[1], env, depth + 1, mark)?;
                    let head = self.template_atom("quasiquote", se.span, mark);
                    return Ok(self.template_list(vec![head, inner], se.span, mark));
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
                Ok(self.template_list(out, se.span, mark))
            }
            SexpKind::Atom(a) => Ok(self.template_atom(a, se.span, mark)),
            SexpKind::Text(s) => Ok(self.template_sexp(
                SexpKind::Text(s.clone()),
                se.span,
            )),
            SexpKind::Bytes(b) => Ok(self.template_sexp(
                SexpKind::Bytes(b.clone()),
                se.span,
            )),
            SexpKind::Char(c) => Ok(self.template_sexp(
                SexpKind::Char(*c),
                se.span,
            )),
        }
    }

    fn template_hygiene_for(&self, mark: u32) -> Hygiene {
        match &self.cur_def {
            Some(def) => Hygiene::template(mark, def),
            None => Hygiene::default(),
        }
    }

    fn template_atom(&self, name: &str, span: Span, mark: u32) -> Sexp {
        Sexp {
            kind: SexpKind::Atom(name.to_string()),
            span,
            hygiene: self.template_hygiene_for(mark),
        }
    }

    fn template_list(&self, items: Vec<Sexp>, span: Span, mark: u32) -> Sexp {
        Sexp {
            kind: SexpKind::List(items),
            span,
            hygiene: self.template_hygiene_for(mark),
        }
    }

    fn hygienize(&mut self, se: &Sexp, mark: u32, def: &DefContext) -> Result<Sexp, String> {
        let names = def.names.iter().cloned().collect();
        let namespaces = def.namespaces.iter().cloned().collect();
        let local_decls = def.local_decls.iter().cloned().collect();
        let mut constructors: HashMap<String, Vec<String>> = HashMap::new();
        for (case, owner) in &def.constructors {
            constructors.entry(case.clone()).or_default().push(owner.clone());
        }
        let mut contract_methods: HashMap<String, Vec<String>> = HashMap::new();
        for (method, contract) in &def.contract_methods {
            contract_methods
                .entry(method.clone())
                .or_default()
                .push(contract.clone());
        }
        let macro_names = self.macro_names.clone();
        let mut h = Hygienizer {
            exp: self,
            mark,
            def: def.clone(),
            names,
            namespaces,
            local_decls,
            constructors,
            contract_methods,
            macro_names,
        };
        let mut ctx = RenameCtx::root();
        h.rename_node(se, &mut ctx)
    }
}

#[derive(Clone)]
struct RenameCtx {
    /// Template-introduced lexical binders: original -> fresh gensym.
    names: HashMap<String, String>,
    /// Original spellings bound in the current lexical block (for duplicate
    /// error preservation and shadowing boundaries).
    block_bound: HashSet<String>,
    /// Template-introduced type parameter binders: original -> fresh.
    types: HashMap<String, String>,
}

impl RenameCtx {
    fn root() -> Self {
        RenameCtx {
            names: HashMap::new(),
            block_bound: HashSet::new(),
            types: HashMap::new(),
        }
    }

    fn nested_block(&self) -> Self {
        RenameCtx {
            names: self.names.clone(),
            block_bound: HashSet::new(),
            types: self.types.clone(),
        }
    }
}

struct Hygienizer<'a> {
    exp: &'a mut Expander,
    mark: u32,
    def: DefContext,
    names: HashMap<String, String>,
    namespaces: HashMap<String, String>,
    local_decls: HashSet<String>,
    constructors: HashMap<String, Vec<String>>,
    contract_methods: HashMap<String, Vec<String>>,
    macro_names: HashSet<String>,
}

impl<'a> Hygienizer<'a> {
    fn is_template(&self, se: &Sexp) -> bool {
        se.hygiene.has_scope(self.mark)
    }

    fn fresh_gensym(&mut self, base: &str) -> String {
        self.exp.fresh_gensym(base)
    }

    fn fresh_atom(&self, node: &Sexp, name: &str) -> Sexp {
        let mut hygiene = node.hygiene.clone();
        hygiene.tag = HygieneTag::Binder;
        hygiene.canonical = None;
        Sexp {
            kind: SexpKind::Atom(name.to_string()),
            span: node.span,
            hygiene,
        }
    }

    fn tagged_atom(&self, node: &Sexp, tag: HygieneTag) -> Sexp {
        let mut hygiene = node.hygiene.clone();
        hygiene.tag = tag;
        hygiene.canonical = None;
        Sexp {
            kind: SexpKind::Atom(node.as_atom().unwrap_or("").to_string()),
            span: node.span,
            hygiene,
        }
    }

    fn canonical_atom(&self, node: &Sexp, hidden: String, canonical: String, is_local: bool) -> Sexp {
        let mut hygiene = node.hygiene.clone();
        hygiene.tag = if is_local {
            HygieneTag::CanonicalLocal
        } else {
            HygieneTag::CanonicalImport
        };
        hygiene.canonical = Some(canonical);
        Sexp {
            kind: SexpKind::Atom(hidden),
            span: node.span,
            hygiene,
        }
    }

    fn rebuild_list(&self, se: &Sexp, items: Vec<Sexp>) -> Sexp {
        Sexp {
            kind: SexpKind::List(items),
            span: se.span,
            hygiene: se.hygiene.clone(),
        }
    }

    fn unbound_error(&self, node: &Sexp, name: &str) -> String {
        format!(
            "{}:{}: unbound definition-site identifier '{}' in macro template (set '{}')",
            self.def.file, node.span, name, self.def.set
        )
    }

    fn lookup_def_target(&self, name: &str) -> Option<(String, String, bool)> {
        if let Some(dot) = name.rfind('.') {
            let prefix = &name[..dot];
            let suffix = &name[dot + 1..];
            if let Some(target_set) = self.namespaces.get(prefix) {
                let local = target_set == &self.def.set && self.local_decls.contains(suffix);
                let canonical = format!("{}.{}", target_set, suffix);
                let hidden = if local {
                    format!("@crips:{}:{}", target_set, suffix)
                } else {
                    format!("@crips-import:{}:{}", target_set, suffix)
                };
                return Some((hidden, canonical, local));
            }
        }
        if let Some(canonical) = self.names.get(name) {
            let suffix = format!(".{}", name);
            if let Some(target_set) = canonical.strip_suffix(&suffix) {
                let local = target_set == self.def.set && self.local_decls.contains(name);
                let hidden = if local {
                    format!("@crips:{}:{}", target_set, name)
                } else {
                    format!("@crips-import:{}:{}", target_set, name)
                };
                return Some((hidden, canonical.clone(), local));
            }
        }
        None
    }

    fn rename_expr_atom(
        &mut self,
        se: &Sexp,
        ctx: &RenameCtx,
        callee: bool,
    ) -> Result<Sexp, String> {
        let name = match se.as_atom() {
            Some(n) => n,
            None => return Ok(se.clone()),
        };
        if !self.is_template(se) {
            return Ok(se.clone());
        }
        if let Some(fresh) = ctx.names.get(name) {
            return Ok(self.fresh_atom(se, fresh));
        }
        if name.starts_with("@crips") {
            return Ok(se.clone());
        }
        if is_literal_atom(name) {
            return Ok(self.tagged_atom(se, HygieneTag::Builtin));
        }
        if let Some((qualifier, rest)) = name.split_once("::") {
            if !qualifier.is_empty() && !rest.is_empty() && !rest.contains("::") {
                if qualifier == "Self" {
                    return Ok(self.tagged_atom(se, HygieneTag::Builtin));
                }
                if let Some((hidden, canonical, local)) = self.lookup_def_target(qualifier) {
                    return Ok(self.canonical_atom(
                        se,
                        format!("{}::{}", hidden, rest),
                        format!("{}::{}", canonical, rest),
                        local,
                    ));
                }
            }
        }
        if callee && !self.macro_names.contains(name) {
            if let Some(owners) = self.contract_methods.get(name) {
                let unique: HashSet<&String> = owners.iter().collect();
                if unique.len() == 1 {
                    let owner = owners[0].clone();
                    let local = owner.starts_with("@crips:");
                    return Ok(self.canonical_atom(
                        se,
                        format!("{}::{}", owner, name),
                        format!("{}::{}", owner, name),
                        local,
                    ));
                }
                return Err(format!(
                    "{}:{}: ambiguous definition-site contract method '{}' in macro template",
                    self.def.file, se.span, name
                ));
            }
        }
        if let Some(owners) = self.constructors.get(name) {
            let unique: HashSet<&String> = owners.iter().collect();
            if unique.len() == 1 {
                let owner = owners[0].clone();
                let local = owner.starts_with("@crips:");
                return Ok(self.canonical_atom(
                    se,
                    format!("{}::{}", owner, name),
                    format!("{}::{}", owner, name),
                    local,
                ));
            }
            return Err(format!(
                "{}:{}: ambiguous definition-site constructor '{}' in macro template",
                self.def.file, se.span, name
            ));
        }
        if callee && self.macro_names.contains(name) {
            return Ok(self.tagged_atom(se, HygieneTag::Global));
        }
        if let Some((hidden, canonical, local)) = self.lookup_def_target(name) {
            return Ok(self.canonical_atom(se, hidden, canonical, local));
        }
        if is_syntax_keyword(name) || is_builtin_expr(name) || is_builtin_type(name) {
            return Ok(self.tagged_atom(se, HygieneTag::Builtin));
        }
        if self.macro_names.contains(name) {
            return Ok(self.tagged_atom(se, HygieneTag::Global));
        }
        Err(self.unbound_error(se, name))
    }

    fn rename_type_atom(&mut self, se: &Sexp, ctx: &RenameCtx) -> Result<Sexp, String> {
        let name = match se.as_atom() {
            Some(n) => n,
            None => return Ok(se.clone()),
        };
        if !self.is_template(se) {
            return Ok(se.clone());
        }
        if let Some((owner, rest)) = name.split_once("::") {
            if !owner.is_empty() && !rest.is_empty() && !rest.contains("::") {
                if owner == "Self" {
                    return Ok(self.tagged_atom(se, HygieneTag::Builtin));
                }
                if let Some(fresh) = ctx.types.get(owner) {
                    if fresh == owner {
                        return Ok(self.tagged_atom(se, HygieneTag::Builtin));
                    }
                    let mut out = se.clone();
                    out.kind = SexpKind::Atom(format!("{}::{}", fresh, rest));
                    out.hygiene.tag = HygieneTag::Binder;
                    out.hygiene.canonical = None;
                    return Ok(out);
                }
                if let Some((hidden, canonical, local)) = self.lookup_def_target(owner) {
                    return Ok(self.canonical_atom(
                        se,
                        format!("{}::{}", hidden, rest),
                        format!("{}::{}", canonical, rest),
                        local,
                    ));
                }
            }
        }
        if let Some(fresh) = ctx.types.get(name) {
            if fresh == name {
                return Ok(se.clone());
            }
            return Ok(self.fresh_atom(se, fresh));
        }
        if name.starts_with("@crips") {
            return Ok(se.clone());
        }
        if name == "_" || name == "()" || looks_like_number(name) {
            return Ok(self.tagged_atom(se, HygieneTag::Builtin));
        }
        if name == "Self" || is_builtin_type(name) {
            return Ok(self.tagged_atom(se, HygieneTag::Builtin));
        }
        if let Some((hidden, canonical, local)) = self.lookup_def_target(name) {
            return Ok(self.canonical_atom(se, hidden, canonical, local));
        }
        Err(self.unbound_error(se, name))
    }

    fn rename_type(&mut self, se: &Sexp, ctx: &RenameCtx) -> Result<Sexp, String> {
        match &se.kind {
            SexpKind::Atom(_) => self.rename_type_atom(se, ctx),
            SexpKind::List(items) => {
                if items.is_empty() {
                    return Ok(se.clone());
                }
                let head = items.first().and_then(|x| x.as_atom()).unwrap_or("");
                match head {
                    "view" | "edit" | "take" => {
                        let mut out = vec![items[0].clone()];
                        for it in &items[1..] {
                            out.push(self.rename_type(it, ctx)?);
                        }
                        Ok(self.rebuild_list(se, out))
                    }
                    "any" => {
                        let mut out = vec![items[0].clone()];
                        if items.len() > 1 {
                            if items[1].as_atom().is_some() {
                                out.push(self.tagged_atom(&items[1], HygieneTag::Global));
                            } else {
                                out.push(self.rename_type(&items[1], ctx)?);
                            }
                        }
                        for it in &items[2..] {
                            out.push(self.rename_type(it, ctx)?);
                        }
                        Ok(self.rebuild_list(se, out))
                    }
                    "cane" | "Cane" => {
                        let mut out = vec![items[0].clone()];
                        if items.len() > 1 {
                            if let Some(params) = items[1].items() {
                                let mut np = Vec::new();
                                for p in params {
                                    let is_mode = matches!(p.head_atom(), Some("view") | Some("edit") | Some("take"))
                                        && p.items().map(|x| x.len()) == Some(2);
                                    if is_mode {
                                        let pi = p.items().unwrap();
                                        let mode = if pi[0].as_atom().is_some() {
                                            self.tagged_atom(&pi[0], HygieneTag::Builtin)
                                        } else {
                                            pi[0].clone()
                                        };
                                        let realm = self.rename_type(&pi[1], ctx)?;
                                        np.push(self.rebuild_list(p, vec![mode, realm]));
                                    } else {
                                        np.push(self.rename_type(p, ctx)?);
                                    }
                                }
                                out.push(Sexp {
                                    kind: SexpKind::List(np),
                                    span: items[1].span,
                                    hygiene: items[1].hygiene.clone(),
                                });
                            } else {
                                out.push(items[1].clone());
                            }
                        }
                        for it in &items[2..] {
                            if it.is_atom("->") {
                                out.push(it.clone());
                            } else {
                                out.push(self.rename_type(it, ctx)?);
                            }
                        }
                        Ok(self.rebuild_list(se, out))
                    }
                    _ => {
                        let mut out = Vec::with_capacity(items.len());
                        if items[0].as_atom().is_some() {
                            out.push(self.rename_type_atom(&items[0], ctx)?);
                        } else {
                            out.push(self.rename_type(&items[0], ctx)?);
                        }
                        for it in &items[1..] {
                            out.push(self.rename_type(it, ctx)?);
                        }
                        Ok(self.rebuild_list(se, out))
                    }
                }
            }
            _ => Ok(se.clone()),
        }
    }

    fn bind_binder_atom(&mut self, node: &Sexp, ctx: &mut RenameCtx) -> Sexp {
        let name = match node.as_atom() {
            Some(n) => n,
            None => return node.clone(),
        };
        if !self.is_template(node) || !is_binder_name(name) {
            return node.clone();
        }
        if ctx.block_bound.contains(name) {
            if let Some(fresh) = ctx.names.get(name).cloned() {
                return self.fresh_atom(node, &fresh);
            }
        }
        let fresh = self.fresh_gensym(name);
        ctx.names.insert(name.to_string(), fresh.clone());
        ctx.block_bound.insert(name.to_string());
        self.fresh_atom(node, &fresh)
    }

    fn rename_node(&mut self, se: &Sexp, ctx: &mut RenameCtx) -> Result<Sexp, String> {
        match &se.kind {
            SexpKind::Atom(_) => self.rename_expr_atom(se, ctx, false),
            SexpKind::Text(_) | SexpKind::Bytes(_) | SexpKind::Char(_) => Ok(se.clone()),
            SexpKind::List(items) => {
                if items.is_empty() {
                    return Ok(se.clone());
                }
                let head = items.first().and_then(|x| x.as_atom()).unwrap_or("");
                match head {
                    "quote" => Ok(se.clone()),
                    "quasiquote" => self.rename_quasiquote(se, ctx),
                    "do" | "unsafe" => {
                        let mut block = ctx.nested_block();
                        let mut out = Vec::with_capacity(items.len());
                        out.push(items[0].clone());
                        for it in &items[1..] {
                            out.push(self.rename_node(it, &mut block)?);
                        }
                        Ok(self.rebuild_list(se, out))
                    }
                    "let" | "var" if items.len() >= 3 => self.rename_let(se, items, ctx),
                    "put!" => self.rename_put(se, items, ctx),
                    "get" => self.rename_get(se, items, ctx),
                    "if" | "spawn" | "await" | "?" | "break" | "return" => {
                        let mut out = Vec::with_capacity(items.len());
                        out.push(items[0].clone());
                        for it in &items[1..] {
                            out.push(self.rename_node(it, ctx)?);
                        }
                        Ok(self.rebuild_list(se, out))
                    }
                    "while" => {
                        let mut out = vec![items[0].clone()];
                        if items.len() > 1 {
                            out.push(self.rename_node(&items[1], ctx)?);
                        }
                        let mut body = ctx.nested_block();
                        for it in &items[2..] {
                            out.push(self.rename_node(it, &mut body)?);
                        }
                        Ok(self.rebuild_list(se, out))
                    }
                    "loop" | "test" => {
                        let mut out = vec![items[0].clone()];
                        let start = if head == "test" {
                            if items.len() > 1 {
                                out.push(items[1].clone());
                            }
                            2
                        } else {
                            1
                        };
                        let mut body = ctx.nested_block();
                        for it in items.iter().skip(start) {
                            out.push(self.rename_node(it, &mut body)?);
                        }
                        Ok(self.rebuild_list(se, out))
                    }
                    "continue" => Ok(se.clone()),
                    "match" if items.len() >= 2 => self.rename_match(se, items, ctx),
                    "for" if items.len() >= 3 => self.rename_for(se, items, ctx),
                    "cane" if items.len() >= 3 && items[2].is_atom("->") => {
                        self.rename_anon_cane(se, items, ctx)
                    }
                    "cane" | "unsafe-cane" => self.rename_decl_cane(se, items, ctx),
                    "blueprint" => self.rename_blueprint(se, items, ctx),
                    "contract" => self.rename_contract(se, items, ctx),
                    "implement" => self.rename_implement(se, items, ctx),
                    "const" | "static" => self.rename_const_static(se, items, ctx),
                    "extern" => self.rename_extern(se, items, ctx),
                    "set" => self.rename_set(se, items, ctx),
                    "use" | "export" | "macro" | "syntax" => Ok(se.clone()),
                    _ => {
                        let mut out = Vec::with_capacity(items.len());
                        if items[0].as_atom().is_some() {
                            out.push(self.rename_expr_atom(&items[0], ctx, true)?);
                        } else {
                            out.push(self.rename_node(&items[0], ctx)?);
                        }
                        for it in &items[1..] {
                            out.push(self.rename_node(it, ctx)?);
                        }
                        Ok(self.rebuild_list(se, out))
                    }
                }
            }
        }
    }

    fn rename_let(&mut self, se: &Sexp, items: &[Sexp], ctx: &mut RenameCtx) -> Result<Sexp, String> {
        let mut out = vec![items[0].clone()];
        let typed = items.len() == 4;
        let value_idx = if typed { 3 } else { 2 };
        let ty = if typed {
            Some(self.rename_type(&items[2], ctx)?)
        } else {
            None
        };
        let value = self.rename_node(&items[value_idx], ctx)?;
        let binder = self.bind_binder_atom(&items[1], ctx);
        out.push(binder);
        if let Some(t) = ty {
            out.push(t);
        }
        out.push(value);
        if items.len() > 4 {
            for it in &items[4..] {
                out.push(self.rename_node(it, ctx)?);
            }
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_put(&mut self, se: &Sexp, items: &[Sexp], ctx: &mut RenameCtx) -> Result<Sexp, String> {
        let mut out = vec![items[0].clone()];
        if items.len() < 2 {
            return Ok(se.clone());
        }
        if items[1].as_atom().is_some() {
            out.push(self.rename_expr_atom(&items[1], ctx, false)?);
        } else {
            out.push(self.rename_node(&items[1], ctx)?);
        }
        if items.len() == 3 {
            out.push(self.rename_node(&items[2], ctx)?);
        } else if items.len() >= 4 {
            if items[2].as_atom().is_some() {
                out.push(self.tagged_atom(&items[2], HygieneTag::Global));
            } else {
                out.push(self.rename_node(&items[2], ctx)?);
            }
            out.push(self.rename_node(&items[3], ctx)?);
            for it in &items[4..] {
                out.push(self.rename_node(it, ctx)?);
            }
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_get(&mut self, se: &Sexp, items: &[Sexp], ctx: &mut RenameCtx) -> Result<Sexp, String> {
        let mut out = vec![items[0].clone()];
        if items.len() < 2 {
            return Ok(se.clone());
        }
        out.push(self.rename_node(&items[1], ctx)?);
        if items.len() > 2 {
            if items[2].as_atom().is_some() {
                out.push(self.tagged_atom(&items[2], HygieneTag::Global));
            } else {
                out.push(self.rename_node(&items[2], ctx)?);
            }
        }
        for it in items.iter().skip(3) {
            out.push(self.rename_node(it, ctx)?);
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_match(&mut self, se: &Sexp, items: &[Sexp], ctx: &mut RenameCtx) -> Result<Sexp, String> {
        let mut out = vec![items[0].clone()];
        out.push(self.rename_node(&items[1], ctx)?);
        for arm in &items[2..] {
            out.push(self.rename_arm(arm, ctx)?);
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_arm(&mut self, arm: &Sexp, outer: &RenameCtx) -> Result<Sexp, String> {
        let items = match arm.items() {
            Some(x) if !x.is_empty() => x,
            _ => return Ok(arm.clone()),
        };
        let mut arm_ctx = outer.nested_block();
        let mut pat_map: HashMap<String, String> = HashMap::new();
        let new_pat = self.rename_pattern(&items[0], &mut pat_map, outer)?;
        for (orig, fresh) in &pat_map {
            arm_ctx.names.insert(orig.clone(), fresh.clone());
            arm_ctx.block_bound.insert(orig.clone());
        }
        let mut out = vec![new_pat];
        let mut i = 1;
        if i < items.len() && items[i].head_atom() == Some("when") {
            out.push(self.rename_when(&items[i], &mut arm_ctx)?);
            i += 1;
        }
        while i < items.len() {
            out.push(self.rename_node(&items[i], &mut arm_ctx)?);
            i += 1;
        }
        Ok(self.rebuild_list(arm, out))
    }

    fn rename_when(&mut self, se: &Sexp, ctx: &mut RenameCtx) -> Result<Sexp, String> {
        let items = match se.items() {
            Some(x) if !x.is_empty() => x,
            _ => return Ok(se.clone()),
        };
        let mut out = vec![items[0].clone()];
        for it in &items[1..] {
            out.push(self.rename_node(it, ctx)?);
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_for(&mut self, se: &Sexp, items: &[Sexp], ctx: &mut RenameCtx) -> Result<Sexp, String> {
        let mut pat_map: HashMap<String, String> = HashMap::new();
        let outer = ctx.clone();
        let new_pat = self.rename_pattern(&items[1], &mut pat_map, &outer)?;
        let iter = self.rename_node(&items[2], ctx)?;
        let mut body_ctx = ctx.nested_block();
        for (orig, fresh) in &pat_map {
            body_ctx.names.insert(orig.clone(), fresh.clone());
            body_ctx.block_bound.insert(orig.clone());
        }
        let mut out = vec![items[0].clone(), new_pat, iter];
        for it in &items[3..] {
            out.push(self.rename_node(it, &mut body_ctx)?);
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_pattern(
        &mut self,
        pat: &Sexp,
        pat_map: &mut HashMap<String, String>,
        ctx: &RenameCtx,
    ) -> Result<Sexp, String> {
        match &pat.kind {
            SexpKind::Atom(a) => {
                if self.is_template(pat) && is_pattern_binder_name(a) {
                    let fresh = if let Some(f) = pat_map.get(a) {
                        f.clone()
                    } else {
                        let f = self.fresh_gensym(a);
                        pat_map.insert(a.clone(), f.clone());
                        f
                    };
                    Ok(self.fresh_atom(pat, &fresh))
                } else if self.is_template(pat) {
                    Ok(self.tagged_atom(pat, HygieneTag::Builtin))
                } else {
                    Ok(pat.clone())
                }
            }
            SexpKind::List(items) => {
                if items.is_empty() {
                    return Ok(pat.clone());
                }
                let mut out = Vec::with_capacity(items.len());
                let head = &items[0];
                if let Some(atom) = head.as_atom() {
                    if !self.is_template(head) || atom == "or" || atom == "_" || is_literal_atom(atom) {
                        out.push(head.clone());
                    } else if let Some((qualifier, rest)) = atom.split_once("::") {
                        if let Some((hidden, canonical, local)) = self.lookup_def_target(qualifier) {
                            out.push(self.canonical_atom(
                                head,
                                format!("{}::{}", hidden, rest),
                                format!("{}::{}", canonical, rest),
                                local,
                            ));
                        } else {
                            out.push(head.clone());
                        }
                    } else if let Some(owners) = self.constructors.get(atom) {
                        let unique: HashSet<&String> = owners.iter().collect();
                        if unique.len() == 1 {
                            let owner = owners[0].clone();
                            let local = owner.starts_with("@crips:");
                            out.push(self.canonical_atom(
                                head,
                                format!("{}::{}", owner, atom),
                                format!("{}::{}", owner, atom),
                                local,
                            ));
                        } else {
                            return Err(format!(
                                "{}:{}: ambiguous definition-site constructor '{}' in macro pattern",
                                self.def.file, head.span, atom
                            ));
                        }
                    } else if let Some((hidden, canonical, local)) = self.lookup_def_target(atom) {
                        out.push(self.canonical_atom(
                            head,
                            format!("{}::{}", hidden, atom),
                            format!("{}::{}", canonical, atom),
                            local,
                        ));
                    } else {
                        return Err(self.unbound_error(head, atom));
                    }
                } else {
                    out.push(self.rename_pattern(head, pat_map, ctx)?);
                }
                for it in &items[1..] {
                    out.push(self.rename_pattern(it, pat_map, ctx)?);
                }
                Ok(self.rebuild_list(pat, out))
            }
            _ => Ok(pat.clone()),
        }
    }

    fn rename_quasiquote(&mut self, se: &Sexp, ctx: &mut RenameCtx) -> Result<Sexp, String> {
        let items = match se.items() {
            Some(x) if !x.is_empty() => x,
            _ => return Ok(se.clone()),
        };
        let mut out = vec![items[0].clone()];
        if items.len() > 1 {
            out.push(self.rename_qq_node(&items[1], 1, ctx)?);
        }
        for it in items.iter().skip(2) {
            out.push(it.clone());
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_qq_node(
        &mut self,
        se: &Sexp,
        depth: usize,
        ctx: &mut RenameCtx,
    ) -> Result<Sexp, String> {
        match &se.kind {
            SexpKind::List(items) => {
                if items.is_empty() {
                    return Ok(se.clone());
                }
                let head = items.first().and_then(|x| x.as_atom()).unwrap_or("");
                if head == "unquote" || head == "unquote-splicing" {
                    if depth == 1 {
                        let mut out = vec![items[0].clone()];
                        if items.len() == 2 {
                            out.push(self.rename_node(&items[1], ctx)?);
                        } else {
                            for it in &items[1..] {
                                out.push(self.rename_qq_node(it, 1, ctx)?);
                            }
                        }
                        return Ok(self.rebuild_list(se, out));
                    }
                    return Ok(se.clone());
                }
                if head == "quasiquote" {
                    let mut out = vec![items[0].clone()];
                    for it in &items[1..] {
                        out.push(self.rename_qq_node(it, depth + 1, ctx)?);
                    }
                    return Ok(self.rebuild_list(se, out));
                }
                if head == "quote" {
                    return Ok(se.clone());
                }
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(self.rename_qq_node(it, depth, ctx)?);
                }
                Ok(self.rebuild_list(se, out))
            }
            _ => Ok(se.clone()),
        }
    }

    fn rename_params_list(
        &mut self,
        params_se: &Sexp,
        body_ctx: &mut RenameCtx,
    ) -> Result<Sexp, String> {
        let params = match params_se.items() {
            Some(x) => x,
            None => return Ok(params_se.clone()),
        };
        let mut out = Vec::with_capacity(params.len());
        for p in params {
            if let Some(pi) = p.items() {
                if pi.is_empty() {
                    out.push(p.clone());
                    continue;
                }
                let mut np = Vec::with_capacity(pi.len());
                np.push(self.bind_binder_atom(&pi[0], body_ctx));
                for it in pi.iter().skip(1) {
                    np.push(self.rename_type(it, body_ctx)?);
                }
                out.push(self.rebuild_list(p, np));
            } else {
                out.push(p.clone());
            }
        }
        Ok(self.rebuild_list(params_se, out))
    }

    fn rename_anon_cane(
        &mut self,
        se: &Sexp,
        items: &[Sexp],
        ctx: &RenameCtx,
    ) -> Result<Sexp, String> {
        let mut out = vec![items[0].clone()];
        let mut body_ctx = ctx.nested_block();
        if items.len() > 1 {
            out.push(self.rename_params_list(&items[1], &mut body_ctx)?);
        }
        let mut i = 2;
        if i < items.len() && items[i].is_atom("->") {
            out.push(items[i].clone());
            i += 1;
            if i < items.len() {
                out.push(self.rename_type(&items[i], ctx)?);
                i += 1;
            }
        }
        if i < items.len() && items[i].head_atom() == Some("where") {
            out.push(self.rename_wheres(&items[i], ctx)?);
            i += 1;
        }
        while i < items.len() {
            out.push(self.rename_node(&items[i], &mut body_ctx)?);
            i += 1;
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_decl_cane(
        &mut self,
        se: &Sexp,
        items: &[Sexp],
        outer: &RenameCtx,
    ) -> Result<Sexp, String> {
        let mut decl_ctx = outer.nested_block();
        let mut out = vec![items[0].clone()];
        if items.len() > 1 {
            out.push(self.rename_type_header(&items[1], &mut decl_ctx)?);
        }
        let mut body_ctx = decl_ctx.nested_block();
        if items.len() > 2 {
            out.push(self.rename_params_list(&items[2], &mut body_ctx)?);
        }
        let mut i = 3;
        if i < items.len() && items[i].is_atom("->") {
            out.push(items[i].clone());
            i += 1;
            if i < items.len() {
                out.push(self.rename_type(&items[i], &decl_ctx)?);
                i += 1;
            }
        }
        if i < items.len() && items[i].head_atom() == Some("where") {
            out.push(self.rename_wheres(&items[i], &decl_ctx)?);
            i += 1;
        }
        while i < items.len() {
            out.push(self.rename_node(&items[i], &mut body_ctx)?);
            i += 1;
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_type_header(
        &mut self,
        header: &Sexp,
        ctx: &mut RenameCtx,
    ) -> Result<Sexp, String> {
        match &header.kind {
            SexpKind::Atom(_) => Ok(header.clone()),
            SexpKind::List(items) => {
                if items.is_empty() {
                    return Ok(header.clone());
                }
                let mut out = Vec::with_capacity(items.len());
                out.push(items[0].clone());
                for p in &items[1..] {
                    match &p.kind {
                        SexpKind::Atom(name) => {
                            if self.is_template(p) && is_binder_name(name) {
                                let fresh = self.fresh_gensym(name);
                                ctx.types.insert(name.clone(), fresh.clone());
                                out.push(self.fresh_atom(p, &fresh));
                            } else {
                                out.push(p.clone());
                            }
                        }
                        SexpKind::List(pair) if pair.len() >= 2 => {
                            let mut np = Vec::with_capacity(pair.len());
                            if let Some(name) = pair[0].as_atom() {
                                if self.is_template(&pair[0]) && is_binder_name(name) {
                                    let fresh = self.fresh_gensym(name);
                                    ctx.types.insert(name.to_string(), fresh.clone());
                                    np.push(self.fresh_atom(&pair[0], &fresh));
                                } else {
                                    np.push(pair[0].clone());
                                }
                            } else {
                                np.push(pair[0].clone());
                            }
                            for extra in &pair[1..] {
                                np.push(self.rename_type(extra, ctx)?);
                            }
                            out.push(self.rebuild_list(p, np));
                        }
                        _ => out.push(p.clone()),
                    }
                }
                Ok(self.rebuild_list(header, out))
            }
            _ => Ok(header.clone()),
        }
    }

    fn rename_wheres(&mut self, se: &Sexp, ctx: &RenameCtx) -> Result<Sexp, String> {
        let items = match se.items() {
            Some(x) if !x.is_empty() => x,
            _ => return Ok(se.clone()),
        };
        let mut out = vec![items[0].clone()];
        for bound in &items[1..] {
            if let Some(bi) = bound.items() {
                let mut nb = Vec::with_capacity(bi.len());
                if !bi.is_empty() {
                    if bi[0].as_atom().is_some() {
                        nb.push(self.tagged_atom(&bi[0], HygieneTag::Global));
                    } else {
                        nb.push(bi[0].clone());
                    }
                }
                for t in bi.iter().skip(1) {
                    nb.push(self.rename_type(t, ctx)?);
                }
                out.push(self.rebuild_list(bound, nb));
            } else {
                out.push(bound.clone());
            }
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_field(&mut self, field: &Sexp, ctx: &RenameCtx) -> Result<Sexp, String> {
        match field.items() {
            Some(fi) => {
                let mut out = Vec::with_capacity(fi.len());
                if !fi.is_empty() {
                    out.push(fi[0].clone());
                }
                for it in fi.iter().skip(1) {
                    out.push(self.rename_type(it, ctx)?);
                }
                Ok(self.rebuild_list(field, out))
            }
            None => Ok(field.clone()),
        }
    }

    fn rename_blueprint(&mut self, se: &Sexp, items: &[Sexp], ctx: &RenameCtx) -> Result<Sexp, String> {
        let mut decl_ctx = ctx.nested_block();
        let mut out = vec![items[0].clone()];
        if items.len() > 1 {
            out.push(self.rename_type_header(&items[1], &mut decl_ctx)?);
        }
        for clause in &items[2..] {
            if clause.head_atom() == Some("case") {
                if let Some(ci) = clause.items() {
                    let mut nc = Vec::new();
                    if !ci.is_empty() {
                        nc.push(ci[0].clone());
                    }
                    if ci.len() > 1 {
                        nc.push(ci[1].clone());
                    }
                    for f in ci.iter().skip(2) {
                        nc.push(self.rename_field(f, &decl_ctx)?);
                    }
                    out.push(self.rebuild_list(clause, nc));
                } else {
                    out.push(clause.clone());
                }
            } else if clause.items().is_some() {
                out.push(self.rename_field(clause, &decl_ctx)?);
            } else {
                out.push(clause.clone());
            }
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_contract(&mut self, se: &Sexp, items: &[Sexp], ctx: &RenameCtx) -> Result<Sexp, String> {
        let mut decl_ctx = ctx.nested_block();
        let mut out = vec![items[0].clone()];
        if items.len() > 1 {
            out.push(self.rename_type_header(&items[1], &mut decl_ctx)?);
        }
        for method in &items[2..] {
            if method.head_atom() == Some("cane") {
                if let Some(mi) = method.items() {
                    out.push(self.rename_decl_cane(method, mi, &decl_ctx)?);
                } else {
                    out.push(method.clone());
                }
            } else {
                out.push(method.clone());
            }
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_implement(&mut self, se: &Sexp, items: &[Sexp], ctx: &RenameCtx) -> Result<Sexp, String> {
        let mut out = vec![items[0].clone()];
        if items.len() > 1 {
            out.push(items[1].clone());
        }
        if items.len() > 2 {
            out.push(self.rename_type(&items[2], ctx)?);
        }
        let mut i = 3;
        if i < items.len() && items[i].head_atom() == Some("where") {
            out.push(self.rename_wheres(&items[i], ctx)?);
            i += 1;
        }
        while i < items.len() {
            if items[i].head_atom() == Some("cane") {
                if let Some(mi) = items[i].items() {
                    out.push(self.rename_decl_cane(&items[i], mi, ctx)?);
                } else {
                    out.push(items[i].clone());
                }
            } else {
                out.push(items[i].clone());
            }
            i += 1;
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_const_static(
        &mut self,
        se: &Sexp,
        items: &[Sexp],
        ctx: &RenameCtx,
    ) -> Result<Sexp, String> {
        let mut out = vec![items[0].clone()];
        if items.len() > 1 {
            out.push(items[1].clone());
        }
        if items.len() == 3 {
            let mut ectx = ctx.nested_block();
            out.push(self.rename_node(&items[2], &mut ectx)?);
        } else if items.len() >= 4 {
            out.push(self.rename_type(&items[2], ctx)?);
            let mut ectx = ctx.nested_block();
            out.push(self.rename_node(&items[3], &mut ectx)?);
            for it in items.iter().skip(4) {
                out.push(self.rename_node(it, &mut ectx)?);
            }
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_extern(&mut self, se: &Sexp, items: &[Sexp], ctx: &RenameCtx) -> Result<Sexp, String> {
        let mut out = vec![items[0].clone()];
        let mut idx = 1;
        if idx < items.len() && matches!(items[idx].kind, SexpKind::Text(_)) {
            out.push(items[idx].clone());
            idx += 1;
        }
        if idx < items.len() {
            out.push(items[idx].clone());
            idx += 1;
        }
        if idx < items.len() {
            if let Some(params) = items[idx].items() {
                let mut np = Vec::with_capacity(params.len());
                for p in params {
                    if let Some(pi) = p.items() {
                        let mut npi = Vec::with_capacity(pi.len());
                        if !pi.is_empty() {
                            npi.push(pi[0].clone());
                        }
                        for t in pi.iter().skip(1) {
                            npi.push(self.rename_type(t, ctx)?);
                        }
                        np.push(self.rebuild_list(p, npi));
                    } else {
                        np.push(p.clone());
                    }
                }
                out.push(self.rebuild_list(&items[idx], np));
            } else {
                out.push(items[idx].clone());
            }
            idx += 1;
        }
        while idx < items.len() {
            if items[idx].is_atom("->") {
                out.push(items[idx].clone());
            } else {
                out.push(self.rename_type(&items[idx], ctx)?);
            }
            idx += 1;
        }
        Ok(self.rebuild_list(se, out))
    }

    fn rename_set(&mut self, se: &Sexp, items: &[Sexp], ctx: &RenameCtx) -> Result<Sexp, String> {
        let mut out = vec![items[0].clone()];
        if items.len() > 1 {
            out.push(items[1].clone());
        }
        let mut body = ctx.nested_block();
        for it in items.iter().skip(2) {
            out.push(self.rename_node(it, &mut body)?);
        }
        Ok(self.rebuild_list(se, out))
    }
}

fn looks_like_number(a: &str) -> bool {
    let b = a
        .strip_prefix('-')
        .or_else(|| a.strip_prefix('+'))
        .unwrap_or(a);
    let mut chars = b.chars();
    match chars.next() {
        Some(c) if c.is_ascii_digit() => true,
        Some('.') => chars.next().map(|c| c.is_ascii_digit()).unwrap_or(false),
        _ => false,
    }
}

fn is_binder_name(name: &str) -> bool {
    !name.is_empty()
        && name != "_"
        && name != "true"
        && name != "false"
        && name != "()"
        && name != "unit"
        && !name.starts_with(':')
        && !looks_like_number(name)
}

fn is_pattern_binder_name(name: &str) -> bool {
    !name.is_empty()
        && name != "_"
        && name != "true"
        && name != "false"
        && name != "()"
        && !name.starts_with(':')
        && !looks_like_number(name)
}

fn is_literal_atom(name: &str) -> bool {
    matches!(name, "true" | "false" | "()" | "unit" | "_")
        || name.starts_with(':')
        || looks_like_number(name)
}

fn is_syntax_keyword(name: &str) -> bool {
    matches!(
        name,
        "do"
            | "unsafe"
            | "let"
            | "var"
            | "put!"
            | "get"
            | "if"
            | "match"
            | "while"
            | "loop"
            | "for"
            | "break"
            | "continue"
            | "return"
            | "spawn"
            | "await"
            | "?"
            | "cane"
            | "Cane"
            | "unsafe-cane"
            | "quote"
            | "quasiquote"
            | "unquote"
            | "unquote-splicing"
            | "set"
            | "use"
            | "export"
            | "as"
            | "macro"
            | "syntax"
            | "blueprint"
            | "contract"
            | "implement"
            | "const"
            | "static"
            | "test"
            | "extern"
            | "case"
            | "where"
            | "when"
            | "->"
            | "view"
            | "edit"
            | "take"
            | "any"
            | "or"
            | "Self"
    )
}

fn is_builtin_expr(name: &str) -> bool {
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
            | "debug" | "concat" | "slice" | "bytes-zero" | "bytes-filled" | "to-i64" | "to-u64" | "to-usize"
            | "to-u8" | "to-f64" | "to-f32" | "to-i32" | "to-u32" | "&" | "|" | "^" | "<<" | ">>"
            | "text-concat-many" | "read-text!" | "write-text!" | "system"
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
            | "map-new" | "hash-map-new" | "ordered-map-new" | "map-put!" | "map-get" | "map-get-or"
            | "map-contains?" | "map-remove!" | "map-len" | "map-clear!" | "map-key-at" | "map-value-at"
            | "set-new" | "hash-set-new" | "ordered-set-new" | "set-insert!" | "set-contains?"
            | "set-remove!" | "set-len" | "set-clear!" | "set-at"
            | "deque-new" | "deque-push-back!" | "deque-push-front!" | "deque-pop-back" | "deque-pop-front"
            | "deque-peek-back" | "deque-peek-front" | "deque-len" | "deque-clear!" | "deque-at" | "deque-is-empty?"
            | "F32x4" | "F64x2" | "I32x4" | "I64x2" | "U8x16" | "Vec4f" | "Vec2d" | "Vec4i"
            | "F32x8" | "F64x4" | "I32x8" | "I64x4" | "U8x32"
            | "splat-f32x4" | "splat-f64x2" | "splat-i32x4" | "splat-i64x2" | "splat-u8x16"
            | "splat-f32x8" | "splat-f64x4" | "splat-i32x8" | "splat-i64x4" | "splat-u8x32"
            | "simd-add" | "simd-sub" | "simd-mul" | "simd-div" | "simd-neg" | "simd-sqrt"
            | "simd-abs" | "simd-min" | "simd-max" | "simd-fma" | "simd-lane" | "simd-set-lane"
            | "simd-reduce-add" | "simd-dot"
            | "List" | "Vec" | "Mutex" | "RwLock" | "RawPtr" | "Ptr" | "Weak"
    )
}

fn is_builtin_type(name: &str) -> bool {
    matches!(
        name,
        "Int" | "i64" | "Float" | "f64" | "F32" | "f32" | "Bool" | "Char" | "Text"
            | "String" | "Bytes" | "Unit" | "Never" | "Byte" | "U8" | "u8" | "U16" | "u16"
            | "U32" | "u32" | "U64" | "u64" | "I8" | "i8" | "I16" | "i16" | "I32" | "i32"
            | "ISize" | "isize" | "USize" | "usize"
            | "F32x4" | "Vec4f" | "F64x2" | "Vec2d" | "I32x4" | "Vec4i" | "I64x2" | "U8x16"
            | "F32x8" | "F64x4" | "I32x8" | "I64x4" | "U8x32"
            | "Task" | "Array" | "Range"
            | "List" | "Vec" | "Box" | "Map" | "HashMap" | "OrderedMap" | "Set" | "HashSet"
            | "OrderedSet" | "Deque" | "Rc" | "Arc" | "Weak" | "Cell" | "RefCell" | "Mutex"
            | "RwLock" | "Arena" | "RawPtr" | "Ptr"
    )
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
