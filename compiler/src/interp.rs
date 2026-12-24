//! Tree-walking interpreter for conformance testing, REPL and `crips run`.
//! It consumes the checked AST plus the checker's resolution/type side tables.

use crate::ast::*;
use crate::check::*;
use crate::ty::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

pub type Cell = Rc<RefCell<Value>>;

#[derive(Clone)]
pub enum Value {
    Unit,
    Bool(bool),
    Int(i64),
    Float(f64),
    Char(char),
    Text(Rc<String>),
    Bytes(Rc<RefCell<Vec<u8>>>),
    Record { canon: String, fields: Rc<RefCell<Vec<(String, Value)>>> },
    Choice { canon: String, case: String, tag: usize, fields: Rc<Vec<(String, Value)>> },
    List(Rc<RefCell<Vec<Value>>>),
    Boxed(Rc<RefCell<Value>>),
    Range(i64, i64),
    Closure { params: Vec<(String, Mode)>, ret: Ty, body: Vec<Expr>, env: Env },
    CaneRef(String),
    BuiltinRef(String),
    Any { contract: String, value: Box<Value> },
    Task(Rc<RefCell<Option<Value>>>),
    Void,
}

#[derive(Clone)]
pub struct Env(Rc<RefCell<Frame>>);

struct Frame {
    vars: HashMap<String, Cell>,
    parent: Option<Env>,
}

impl Env {
    fn root() -> Env {
        Env(Rc::new(RefCell::new(Frame { vars: HashMap::new(), parent: None })))
    }
    fn child(&self) -> Env {
        Env(Rc::new(RefCell::new(Frame { vars: HashMap::new(), parent: Some(self.clone()) })))
    }
    fn declare(&self, name: &str, value: Value) {
        self.0.borrow_mut().vars.insert(name.to_string(), Rc::new(RefCell::new(value)));
    }
    fn declare_cell(&self, name: &str, cell: Cell) {
        self.0.borrow_mut().vars.insert(name.to_string(), cell);
    }
    fn lookup(&self, name: &str) -> Option<Cell> {
        let frame = self.0.borrow();
        if let Some(c) = frame.vars.get(name) {
            return Some(c.clone());
        }
        match &frame.parent {
            Some(p) => p.lookup(name),
            None => None,
        }
    }
    fn get(&self, name: &str) -> Option<Value> {
        self.lookup(name).map(|c| c.borrow().clone())
    }
    fn set(&self, name: &str, value: Value) -> bool {
        if let Some(c) = self.lookup(name) {
            *c.borrow_mut() = value;
            true
        } else {
            false
        }
    }
}

enum Trap {
    Return(Value),
    Break(Option<Value>),
    Continue,
    Panic(String),
}

type R<T> = Result<T, Trap>;

struct DropEntry {
    cell: Cell,
    ty: Ty,
    dead: bool,
}

struct AsyncJobState {
    op: Option<AsyncFileOp>,
    expired: bool,
    done: bool,
    ok: bool,
    result_text: String,
    error: String,
}

enum AsyncFileOp {
    Read(String),
    Write(String, String),
}

pub struct Interp<'a> {
    pub prog: &'a ProgramInfo,
    pub run_args: Vec<String>,
    globals: HashMap<String, Value>,
    consts: HashMap<String, Value>,
    statics: HashMap<String, Value>,
    depth: usize,
    ret_stack: Vec<Ty>,
    drop_frames: Vec<Vec<DropEntry>>,
    next_runtime_handle: i64,
    atomics: HashMap<i64, i64>,
    cancellations: HashMap<i64, bool>,
    chan_ints: HashMap<i64, VecDeque<i64>>,
    chan_texts: HashMap<i64, VecDeque<String>>,
    async_jobs: HashMap<i64, AsyncJobState>,
    smart_cells: HashMap<i64, i64>,
    smart_refcells: HashMap<i64, (i64, i32, i32)>,
    smart_shared: HashMap<i64, (i64, i64)>,
    smart_shared_weak: HashMap<i64, i64>,
    smart_arenas: HashMap<i64, Vec<i64>>,
    pub steps: u64,
    pub max_steps: u64,
    pub step_limit: bool,
}

pub fn problem_value(code: &str, message: &str, context: Vec<Value>) -> Value {
    let ctx = Value::List(Rc::new(RefCell::new(context)));
    Value::Record {
        canon: "Prelude.Problem".into(),
        fields: Rc::new(RefCell::new(vec![
            ("code".into(), Value::Text(Rc::new(code.to_string()))),
            ("message".into(), Value::Text(Rc::new(message.to_string()))),
            ("context".into(), ctx),
        ])),
    }
}

pub fn outcome_ok(v: Value) -> Value {
    Value::Choice {
        canon: "Prelude.Outcome".into(),
        case: "Ok".into(),
        tag: 0,
        fields: Rc::new(vec![("value".into(), v)]),
    }
}

pub fn outcome_err(e: Value) -> Value {
    Value::Choice {
        canon: "Prelude.Outcome".into(),
        case: "Err".into(),
        tag: 1,
        fields: Rc::new(vec![("error".into(), e)]),
    }
}

pub fn display_value(v: &Value) -> String {
    match v {
        Value::Unit | Value::Void => "()".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => {
            if f.fract() == 0.0 && f.is_finite() {
                format!("{:.1}", f)
            } else {
                format!("{}", f)
            }
        }
        Value::Char(c) => c.to_string(),
        Value::Text(s) => (**s).clone(),
        Value::Bytes(b) => {
            let mut out = String::from("#b\"");
            for &c in b.borrow().iter() {
                if (32..127).contains(&c) {
                    out.push(c as char);
                } else {
                    out.push_str(&format!("\\x{:02x}", c));
                }
            }
            out.push('"');
            out
        }
        Value::Record { canon, fields } => {
            let short = canon.rsplit('.').next().unwrap_or(canon);
            let fs = fields.borrow();
            format!(
                "({}{})",
                short,
                fs.iter().map(|(_, v)| format!(" {}", display_value(v))).collect::<String>()
            )
        }
        Value::Choice { case, fields, .. } => {
            if fields.is_empty() {
                format!("({})", case)
            } else {
                format!(
                    "({}{})",
                    case,
                    fields.iter().map(|(_, v)| format!(" {}", display_value(v))).collect::<String>()
                )
            }
        }
        Value::List(items) => {
            let xs = items.borrow();
            format!(
                "[{}]",
                xs.iter().map(display_value).collect::<Vec<_>>().join(" ")
            )
        }
        Value::Boxed(v) => format!("(box {})", display_value(&v.borrow())),
        Value::Range(a, b) => format!("(range {} {})", a, b),
        Value::Closure { .. } => "<cane>".into(),
        Value::CaneRef(c) => format!("<cane {}>", c),
        Value::BuiltinRef(n) => format!("<cane {}>", n),
        Value::Any { value, .. } => display_value(value),
        Value::Task(_) => "<task>".into(),
    }
}

fn value_identity(v: &Value) -> Option<usize> {
    match v {
        Value::Record { fields, .. } => Some(Rc::as_ptr(fields) as usize),
        Value::Choice { fields, .. } => Some(Rc::as_ptr(fields) as usize),
        Value::List(items) => Some(Rc::as_ptr(items) as usize),
        Value::Boxed(inner) => Some(Rc::as_ptr(inner) as usize),
        _ => None,
    }
}

fn deep_clone(v: &Value) -> Value {
    match v {
        Value::Text(_) | Value::Bytes(_) | Value::Unit | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Char(_) | Value::Range(_, _) => v.clone(),
        Value::Record { canon, fields } => Value::Record {
            canon: canon.clone(),
            fields: Rc::new(RefCell::new(fields.borrow().iter().map(|(n, v)| (n.clone(), deep_clone(v))).collect())),
        },
        Value::Choice { canon, case, tag, fields } => Value::Choice {
            canon: canon.clone(),
            case: case.clone(),
            tag: *tag,
            fields: Rc::new(fields.iter().map(|(n, v)| (n.clone(), deep_clone(v))).collect()),
        },
        Value::List(items) => Value::List(Rc::new(RefCell::new(items.borrow().iter().map(deep_clone).collect()))),
        Value::Boxed(v) => Value::Boxed(Rc::new(RefCell::new(deep_clone(&v.borrow())))),
        Value::Any { contract, value } => Value::Any { contract: contract.clone(), value: Box::new(deep_clone(value)) },
        other => other.clone(),
    }
}

pub fn val_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Unit, Value::Unit) | (Value::Void, Value::Void) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Char(x), Value::Char(y)) => x == y,
        (Value::Text(x), Value::Text(y)) => x == y,
        (Value::Bytes(x), Value::Bytes(y)) => *x.borrow() == *y.borrow(),
        (Value::Record { canon: c1, fields: f1 }, Value::Record { canon: c2, fields: f2 }) => {
            c1 == c2 && {
                let a = f1.borrow();
                let b = f2.borrow();
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| val_eq(&x.1, &y.1))
            }
        }
        (Value::Choice { canon: c1, case: k1, fields: f1, .. }, Value::Choice { canon: c2, case: k2, fields: f2, .. }) => {
            c1 == c2 && k1 == k2 && {
                let a = f1;
                let b = f2;
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| val_eq(&x.1, &y.1))
            }
        }
        (Value::List(x), Value::List(y)) => {
            let a = x.borrow();
            let b = y.borrow();
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(p, q)| val_eq(p, q))
        }
        (Value::Boxed(x), Value::Boxed(y)) => val_eq(&x.borrow(), &y.borrow()),
        (Value::Any { value: x, .. }, y) => val_eq(x, y),
        (x, Value::Any { value: y, .. }) => val_eq(x, y),
        (Value::Range(a1, b1), Value::Range(a2, b2)) => a1 == a2 && b1 == b2,
        _ => false,
    }
}

fn value_type_name(v: &Value) -> &'static str {
    match v {
        Value::Unit | Value::Void => "()",
        Value::Bool(_) => "Bool",
        Value::Int(_) => "Int",
        Value::Float(_) => "Float",
        Value::Char(_) => "Char",
        Value::Text(_) => "Text",
        Value::Bytes(_) => "Bytes",
        Value::List(_) => "List",
        Value::Boxed(_) => "Box",
        _ => "value",
    }
}

impl<'a> Interp<'a> {
    pub fn new(prog: &'a ProgramInfo, run_args: Vec<String>) -> Self {
        Interp {
            prog,
            run_args,
            globals: HashMap::new(),
            consts: HashMap::new(),
            statics: HashMap::new(),
            depth: 0,
            ret_stack: Vec::new(),
            drop_frames: Vec::new(),
            next_runtime_handle: 1,
            atomics: HashMap::new(),
            cancellations: HashMap::new(),
            chan_ints: HashMap::new(),
            chan_texts: HashMap::new(),
            async_jobs: HashMap::new(),
            smart_cells: HashMap::new(),
            smart_refcells: HashMap::new(),
            smart_shared: HashMap::new(),
            smart_shared_weak: HashMap::new(),
            smart_arenas: HashMap::new(),
            steps: 0,
            max_steps: u64::MAX,
            step_limit: false,
        }
    }

    fn tick(&mut self) -> R<()> {
        self.steps += 1;
        if self.step_limit && self.steps > self.max_steps {
            return Err(Trap::Panic("evaluation exceeded step limit".into()));
        }
        Ok(())
    }

    fn release_impl_exists(&self, ty: &Ty) -> bool {
        for imp in &self.prog.impls {
            if imp.contract != "Release" || !imp.methods.contains_key("release") {
                continue;
            }
            let mut map = HashMap::new();
            if crate::check::match_impl_ty(&imp.ty, ty, &mut map) {
                return true;
            }
        }
        false
    }

    fn ty_needs_release(&self, ty: &Ty) -> bool {
        let mut seen = HashSet::new();
        self.ty_needs_release_rec(ty, &mut seen)
    }

    fn ty_needs_release_rec(&self, ty: &Ty, seen: &mut HashSet<String>) -> bool {
        let real = self.prog.resolve_ty(ty);
        let key = format!("{:?}", real);
        if !seen.insert(key) {
            return false;
        }
        match &real {
            Ty::Bytes => false,
            Ty::Named(canon, args) if canon == "Prelude.Box" || canon == "Prelude.List" => {
                args.first().map(|t| self.ty_needs_release_rec(t, seen)).unwrap_or(false)
            }
            Ty::Named(canon, _) if canon == "Prelude.Array" => false,
            Ty::Named(canon, args) => {
                if self.release_impl_exists(&real) {
                    return true;
                }
                let bp = match self.prog.blueprints.get(canon) {
                    Some(b) => b.clone(),
                    None => return false,
                };
                let mut map = HashMap::new();
                for (i, tp) in bp.type_params.iter().enumerate() {
                    map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
                }
                match &bp.kind {
                    BlueprintKindInfo::Record(fs) => fs
                        .iter()
                        .any(|f| self.ty_needs_release_rec(&subst_ty(&f.ty, &map), seen)),
                    BlueprintKindInfo::Choice(cs) => cs.iter().any(|c| {
                        c.fields.iter().any(|f| self.ty_needs_release_rec(&subst_ty(&f.ty, &map), seen))
                    }),
                }
            }
            _ => false,
        }
    }

    fn ty_is_copy(&self, ty: &Ty) -> bool {
        let t = self.prog.resolve_ty(ty);
        match &t {
            Ty::Named(c, _) => self.prog.blueprints.get(c).map(|b| b.is_copy).unwrap_or(false),
            _ => t.deref().is_copy(),
        }
    }

    fn mark_moved_expr(&mut self, e: &Expr, env: &Env) {
        let vt = self.prog.resolve_ty(&self.prog.expr_type(e.id));
        if self.ty_is_copy(&vt) || !self.ty_needs_release(&vt) {
            return;
        }
        let name = match &e.kind {
            ExprKind::Var(n) => n.clone(),
            _ => return,
        };
        let cell = match env.lookup(&name) {
            Some(c) => c,
            None => return,
        };
        for frame in self.drop_frames.iter_mut().rev() {
            for ent in frame.iter_mut() {
                if Rc::ptr_eq(&ent.cell, &cell) {
                    ent.dead = true;
                }
            }
        }
    }

    fn push_drop_entry(&mut self, cell: &Cell, ty: &Ty) {
        if !self.ty_needs_release(ty) {
            return;
        }
        if let Some(frame) = self.drop_frames.last_mut() {
            frame.push(DropEntry { cell: cell.clone(), ty: self.prog.resolve_ty(ty), dead: false });
        }
    }

    fn run_drop_frame(&mut self, entries: Vec<DropEntry>) -> R<()> {
        let mut seen = HashSet::new();
        for ent in entries.into_iter().rev() {
            if ent.dead {
                continue;
            }
            let val = ent.cell.borrow().clone();
            self.release_value(&val, &ent.ty, Some(ent.cell.clone()), &mut seen)?;
        }
        Ok(())
    }

    fn release_value(&mut self, val: &Value, ty: &Ty, cell: Option<Cell>, seen: &mut HashSet<usize>) -> R<()> {
        if let Some(id) = value_identity(val) {
            if !seen.insert(id) {
                return Ok(());
            }
        }
        let real = self.prog.resolve_ty(ty);
        if self.release_impl_exists(&real) {
            return self
                .call_impl_method("Release", "release", vec![(val.clone(), cell)], false)
                .map(|_| ());
        }
        let (canon, args) = match &real {
            Ty::Named(c, a) => (c.clone(), a.clone()),
            _ => return Ok(()),
        };
        if canon == "Prelude.List" {
            if let Value::List(items) = val {
                let elem_ty = args.first().cloned().unwrap_or(Ty::Error);
                if self.ty_needs_release(&elem_ty) {
                    let vs = items.borrow().clone();
                    for v in vs {
                        self.release_value(&v, &elem_ty, None, seen)?;
                    }
                }
            }
            return Ok(());
        }
        if canon == "Prelude.Box" {
            if let Value::Boxed(inner) = val {
                let elem_ty = args.first().cloned().unwrap_or(Ty::Error);
                if self.ty_needs_release(&elem_ty) {
                    let v = inner.borrow().clone();
                    self.release_value(&v, &elem_ty, None, seen)?;
                }
            }
            return Ok(());
        }
        let bp = match self.prog.blueprints.get(&canon).cloned() {
            Some(b) => b,
            None => return Ok(()),
        };
        let mut map = HashMap::new();
        for (i, tp) in bp.type_params.iter().enumerate() {
            map.insert(tp.clone(), args.get(i).cloned().unwrap_or(Ty::Error));
        }
        match (val, &bp.kind) {
            (
                Value::Record { fields, .. },
                BlueprintKindInfo::Record(defs),
            ) => {
                let fs = fields.borrow().clone();
                let to_release: Vec<(Value, Ty)> = defs
                    .iter()
                    .filter_map(|f| {
                        let fty = subst_ty(&f.ty, &map);
                        if self.ty_needs_release(&fty) {
                            fs.iter().find(|(n, _)| n == &f.name).map(|(_, v)| (v.clone(), fty))
                        } else {
                            None
                        }
                    })
                    .collect();
                for (v, ft) in to_release {
                    self.release_value(&v, &ft, None, seen)?;
                }
            }
            (
                Value::Choice { case, fields, .. },
                BlueprintKindInfo::Choice(cases),
            ) => {
                let c = match cases.iter().find(|c| &c.name == case) {
                    Some(c) => c.clone(),
                    None => return Ok(()),
                };
                let fs = fields.as_ref().clone();
                let to_release: Vec<(Value, Ty)> = c
                    .fields
                    .iter()
                    .filter_map(|f| {
                        let fty = subst_ty(&f.ty, &map);
                        if self.ty_needs_release(&fty) {
                            fs.iter().find(|(n, _)| n == &f.name).map(|(_, v)| (v.clone(), fty))
                        } else {
                            None
                        }
                    })
                    .collect();
                for (v, ft) in to_release {
                    self.release_value(&v, &ft, None, seen)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn release_old_value(&mut self, old: &Value) {
        if let Some(ty) = self.value_ty_of(old) {
            let mut seen = HashSet::new();
            let _ = self.release_value(old, &ty, None, &mut seen);
        }
    }

    fn value_ty_of(&self, v: &Value) -> Option<Ty> {
        match v {
            Value::Record { canon, .. } | Value::Choice { canon, .. } => {
                let n = self.prog.blueprints.get(canon).map(|b| b.type_params.len()).unwrap_or(0);
                Some(Ty::Named(canon.clone(), vec![Ty::Unit; n]))
            }
            Value::List(_) => Some(Ty::Named("Prelude.List".into(), vec![Ty::Unit])),
            Value::Boxed(_) => Some(Ty::Named("Prelude.Box".into(), vec![Ty::Unit])),
            _ => None,
        }
    }

    fn finish_drop_frame(&mut self, res: R<Value>) -> R<Value> {
        let entries = self.drop_frames.pop().unwrap_or_default();
        if matches!(res, Err(Trap::Panic(_))) {
            return res;
        }
        let cleanup = self.run_drop_frame(entries);
        match (res, cleanup) {
            (Ok(v), Ok(())) => Ok(v),
            (Ok(_), Err(e)) => Err(e),
            (Err(e), _) => Err(e),
        }
    }

    pub fn run_main(&mut self) -> Result<i32, String> {
        let main = match self.prog.main_cane() {
            Some(c) => c.clone(),
            None => return Err("no main cane found".into()),
        };
        let empty = Env::root();
        match self.call_named(&main.canon, vec![], &empty) {
            Ok(v) => {
                let code = match &v {
                    Value::Unit | Value::Void => 0,
                    Value::Int(i) => *i as i32,
                    Value::Choice { canon, case, fields, .. } if canon == "Prelude.Outcome" => {
                        if case == "Ok" {
                            match fields.first().map(|(_, v)| v) {
                                Some(Value::Int(i)) => *i as i32,
                                _ => 0,
                            }
                        } else {
                            let err = fields.first().map(|(_, v)| v.clone()).unwrap_or(Value::Unit);
                            eprintln!("{}", format_error(&err));
                            1
                        }
                    }
                    _ => 0,
                };
                Ok(code)
            }
            Err(Trap::Panic(msg)) => Err(format!("panic: {}", msg)),
            Err(_) => Err("return escaped main".into()),
        }
    }

    pub fn eval_named_value(&mut self, canon: &str) -> Result<Value, String> {
        let empty = Env::root();
        self.ret_stack.push(Ty::Unit);
        let res = self.call_named(canon, vec![], &empty);
        self.ret_stack.pop();
        match res {
            Ok(v) => Ok(v),
            Err(Trap::Panic(m)) => Err(format!("panic: {}", m)),
            Err(Trap::Return(v)) => Ok(v),
            Err(_) => Err("break/continue outside loop".into()),
        }
    }

    pub fn run_test(&mut self, test: &TestInfo) -> Result<(), String> {
        let env = Env::root();
        let saved_ret = self.ret_stack.clone();
        self.ret_stack.push(Ty::Unit);
        let res = self.eval_body(&test.body, &env);
        self.ret_stack = saved_ret;
        match res {
            Ok(_) => Ok(()),
            Err(Trap::Panic(m)) => Err(format!("panic: {}", m)),
            Err(Trap::Return(_)) => Ok(()),
            Err(_) => Err("invalid control flow escaped test".into()),
        }
    }

    pub fn eval_repl_form(&mut self, expr: &Expr) -> Result<Value, String> {
        let env = Env::root();
        self.ret_stack.push(Ty::Unit);
        let r = self.eval_expr(expr, &env);
        self.ret_stack.pop();
        match r {
            Ok(v) => Ok(v),
            Err(Trap::Panic(m)) => Err(format!("panic: {}", m)),
            Err(Trap::Return(v)) => Ok(v),
            Err(_) => Err("break/continue outside loop".into()),
        }
    }

    // ------------------------------------------------------------------

    fn call_named(&mut self, canon: &str, argvals: Vec<(Value, Option<Cell>)>, caller_env: &Env) -> R<Value> {
        let info = match self.prog.canes.get(canon) {
            Some(i) => i.clone(),
            None => return Err(Trap::Panic(format!("unknown cane {}", canon))),
        };
        if info.is_extern {
            return self.call_runtime_extern(&info.short, argvals);
        }
        self.depth += 1;
        if self.depth > 20000 {
            self.depth -= 1;
            return Err(Trap::Panic("call depth exceeded (possible infinite recursion)".into()));
        }
        let frame = Env::root();
        self.drop_frames.push(Vec::new());
        // Bind params by signature names and modes. For edit params share the caller's cell.
        for (i, p) in info.sig.params.iter().enumerate() {
            let mut val = argvals.get(i).map(|(v, _)| v.clone()).unwrap_or(Value::Unit);
            if let Ty::View(inner) = &p.ty {
                let _ = inner;
            }
            // Wrap concrete arguments passed to dynamic contract parameters.
            let resolved_p = self.prog.resolve_ty(&p.ty);
            if let Ty::Any(contract, _) = &resolved_p {
                let needs_wrap = !matches!(val, Value::Any { .. });
                if needs_wrap {
                    val = Value::Any { contract: contract.clone(), value: Box::new(val) };
                }
            }
            if p.mode == Mode::Edit {
                if let Some(Some(cell)) = argvals.get(i).map(|(_, c)| c.clone()) {
                    // If the value was evaluated fresh but has a cell, share it.
                    frame.declare_cell(&p.name, cell);
                    continue;
                }
                // The expression may have been a temp; store value in its own cell.
                frame.declare(&p.name, val);
                continue;
            }
            // For view params of non-copy type, pass a reference-like clone (Rc shares structure).
            frame.declare(&p.name, val.clone());
            let _ = &mut val;
        }
        if !info.is_extern {
            for p in &info.sig.params {
                if p.mode == Mode::Take {
                    if let Some(cell) = frame.lookup(&p.name) {
                        let ty = self.prog.resolve_ty(&p.ty);
                        self.push_drop_entry(&cell, &ty);
                    }
                }
            }
        }
        let _ = caller_env;
        self.ret_stack.push(self.prog.resolve_ty(&info.sig.ret));
        let res = self.eval_body(&info.def.body, &frame);
        self.ret_stack.pop();
        let res = self.finish_drop_frame(res);
        self.depth -= 1;
        match res {
            Ok(v) => Ok(v),
            Err(Trap::Return(v)) => Ok(v),
            Err(Trap::Break(_)) | Err(Trap::Continue) => Err(Trap::Panic("break/continue escaped a cane".into())),
            Err(e) => Err(e),
        }
    }

    fn call_runtime_extern(&mut self, name: &str, argvals: Vec<(Value, Option<Cell>)>) -> R<Value> {
        let arg = |i: usize| -> Value { argvals.get(i).map(|(v, _)| v.clone()).unwrap_or(Value::Unit) };
        let int_arg = |i: usize| -> R<i64> {
            match arg(i) {
                Value::Int(v) => Ok(v),
                other => Err(Trap::Panic(format!("{} expects Int, got {}", name, display_value(&other)))),
            }
        };

        let async_job_apply_expired = |jobs: &mut HashMap<i64, AsyncJobState>, handle: i64| {
            if let Some(job) = jobs.get_mut(&handle) {
                if !job.done && job.expired {
                    job.done = true;
                    job.ok = false;
                    job.error = "async operation timed out".to_string();
                    job.result_text.clear();
                    job.op = None;
                }
            }
        };
        let async_job_fail = |jobs: &mut HashMap<i64, AsyncJobState>, handle: i64, msg: &str| -> bool {
            if let Some(job) = jobs.get_mut(&handle) {
                if !job.done && !job.expired {
                    job.done = true;
                    job.ok = false;
                    job.error = msg.to_string();
                    job.result_text.clear();
                    job.op = None;
                    return true;
                }
            }
            false
        };
        let async_job_run = |jobs: &mut HashMap<i64, AsyncJobState>, handle: i64, apply_expired: &dyn Fn(&mut HashMap<i64, AsyncJobState>, i64)| {
            apply_expired(jobs, handle);
            let job = match jobs.get_mut(&handle) {
                Some(j) => j,
                None => return,
            };
            if job.done {
                return;
            }
            match job.op.take() {
                Some(AsyncFileOp::Read(path)) => match std::fs::read(&path) {
                    Ok(bytes) => {
                        job.done = true;
                        job.ok = true;
                        job.result_text = String::from_utf8_lossy(&bytes).into_owned();
                        job.error.clear();
                    }
                    Err(e) => {
                        job.done = true;
                        job.ok = false;
                        job.result_text.clear();
                        job.error = format!("cannot read file: {}", e);
                    }
                },
                Some(AsyncFileOp::Write(path, content)) => match std::fs::write(&path, content.as_bytes()) {
                    Ok(()) => {
                        job.done = true;
                        job.ok = true;
                        job.result_text.clear();
                        job.error.clear();
                    }
                    Err(e) => {
                        job.done = true;
                        job.ok = false;
                        job.result_text.clear();
                        job.error = format!("cannot write file: {}", e);
                    }
                },
                None => {
                    job.done = true;
                    job.ok = false;
                    job.result_text.clear();
                    job.error = "async operation failed".to_string();
                }
            }
        };
        match name {
            "crips_mutex_new" | "crips_rwlock_new" | "crips_cancel_new"
            | "crips_chan_int_new" | "crips_chan_text_new" => {
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                if name == "crips_cancel_new" {
                    self.cancellations.insert(h, false);
                } else if name == "crips_chan_int_new" {
                    self.chan_ints.insert(h, VecDeque::new());
                } else if name == "crips_chan_text_new" {
                    self.chan_texts.insert(h, VecDeque::new());
                }
                Ok(Value::Int(h))
            }
            "crips_mutex_lock" | "crips_mutex_unlock" | "crips_rwlock_read_lock"
            | "crips_rwlock_read_unlock" | "crips_rwlock_write_lock"
            | "crips_rwlock_write_unlock" => Ok(Value::Bool(true)),
            "crips_atomic_new" => {
                let v = int_arg(0)?;
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                self.atomics.insert(h, v);
                Ok(Value::Int(h))
            }
            "crips_atomic_load" => {
                let h = int_arg(0)?;
                Ok(Value::Int(*self.atomics.get(&h).unwrap_or(&0)))
            }
            "crips_atomic_store" => {
                let h = int_arg(0)?;
                let v = int_arg(1)?;
                self.atomics.insert(h, v);
                Ok(Value::Bool(true))
            }
            "crips_atomic_add" => {
                let h = int_arg(0)?;
                let v = int_arg(1)?;
                let slot = self.atomics.entry(h).or_insert(0);
                *slot += v;
                Ok(Value::Int(*slot))
            }
            "crips_atomic_cas" => {
                let h = int_arg(0)?;
                let expected = int_arg(1)?;
                let desired = int_arg(2)?;
                let slot = self.atomics.entry(h).or_insert(0);
                if *slot == expected {
                    *slot = desired;
                    Ok(Value::Bool(true))
                } else {
                    Ok(Value::Bool(false))
                }
            }
            "crips_cancel_request" => {
                let h = int_arg(0)?;
                self.cancellations.insert(h, true);
                Ok(Value::Bool(true))
            }
            "crips_cancel_is_cancelled" => {
                let h = int_arg(0)?;
                Ok(Value::Bool(*self.cancellations.get(&h).unwrap_or(&false)))
            }
            "crips_chan_int_send" => {
                let h = int_arg(0)?;
                let v = int_arg(1)?;
                self.chan_ints.entry(h).or_default().push_back(v);
                Ok(Value::Bool(true))
            }
            "crips_chan_int_recv" => {
                let h = int_arg(0)?;
                match self.chan_ints.get_mut(&h).and_then(|q| q.pop_front()) {
                    Some(v) => Ok(Value::Int(v)),
                    None => Err(Trap::Panic("channel receive would block in eager interpreter".into())),
                }
            }
            "crips_chan_text_send" => {
                let h = int_arg(0)?;
                let text = match arg(1) {
                    Value::Text(s) => (*s).clone(),
                    other => return Err(Trap::Panic(format!("channel send expects Text, got {}", display_value(&other)))),
                };
                self.chan_texts.entry(h).or_default().push_back(text);
                Ok(Value::Bool(true))
            }
            "crips_chan_text_recv" => {
                let h = int_arg(0)?;
                match self.chan_texts.get_mut(&h).and_then(|q| q.pop_front()) {
                    Some(s) => Ok(Value::Text(Rc::new(s))),
                    None => Err(Trap::Panic("channel receive would block in eager interpreter".into())),
                }
            }
            "crips_tcp_listen" | "crips_tcp_accept" | "crips_tcp_connect"
            | "crips_tcp_local_port" | "crips_tcp_send" | "crips_tcp_recv"
            | "crips_tcp_close" => Err(Trap::Panic(format!(
                "{} requires a native build (use `crips build`)",
                name
            ))),
            "crips_async_read_file" | "crips_async_read_file_timeout" => {
                let path = self.as_text(&arg(0))?;
                let expired = if name == "crips_async_read_file_timeout" {
                    int_arg(1)? <= 0
                } else {
                    false
                };
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                self.async_jobs.insert(
                    h,
                    AsyncJobState {
                        op: Some(AsyncFileOp::Read((*path).clone())),
                        expired,
                        done: false,
                        ok: false,
                        result_text: String::new(),
                        error: String::new(),
                    },
                );
                Ok(Value::Int(h))
            }
            "crips_async_write_file" | "crips_async_write_file_timeout" => {
                let path = self.as_text(&arg(0))?;
                let content = self.as_text(&arg(1))?;
                let expired = if name == "crips_async_write_file_timeout" {
                    int_arg(2)? <= 0
                } else {
                    false
                };
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                self.async_jobs.insert(
                    h,
                    AsyncJobState {
                        op: Some(AsyncFileOp::Write((*path).clone(), (*content).clone())),
                        expired,
                        done: false,
                        ok: false,
                        result_text: String::new(),
                        error: String::new(),
                    },
                );
                Ok(Value::Int(h))
            }
            "crips_async_tcp_connect" | "crips_async_tcp_accept"
            | "crips_async_tcp_send" | "crips_async_tcp_recv"
            | "crips_async_tcp_connect_timeout" | "crips_async_tcp_accept_timeout"
            | "crips_async_tcp_send_timeout" | "crips_async_tcp_recv_timeout"
            | "crips_async_udp_bind" | "crips_async_udp_local_port"
            | "crips_async_udp_local_addr" | "crips_async_udp_close"
            | "crips_async_udp_send_to" | "crips_async_udp_send_to_timeout"
            | "crips_async_udp_recv_from" | "crips_async_udp_recv_from_timeout"
            | "crips_async_dns_resolve" | "crips_async_dns_resolve_timeout" => Err(Trap::Panic(format!(
                "{} requires a native build (use `crips build`)",
                name
            ))),
            "crips_async_status" => {
                let h = int_arg(0)?;
                async_job_apply_expired(&mut self.async_jobs, h);
                let st = match self.async_jobs.get(&h) {
                    None => -1,
                    Some(j) if !j.done => 0,
                    Some(j) if j.ok => 1,
                    Some(_) => 2,
                };
                Ok(Value::Int(st))
            }
            "crips_async_try_await" => {
                let h = int_arg(0)?;
                async_job_run(&mut self.async_jobs, h, &async_job_apply_expired);
                let st = match self.async_jobs.get(&h) {
                    None => -1,
                    Some(j) if !j.done => 0,
                    Some(j) if j.ok => 1,
                    Some(_) => 2,
                };
                Ok(Value::Int(st))
            }
            "crips_async_is_done" => {
                let h = int_arg(0)?;
                async_job_apply_expired(&mut self.async_jobs, h);
                let done = self.async_jobs.get(&h).map(|j| j.done).unwrap_or(false);
                Ok(Value::Bool(done))
            }
            "crips_async_await" => {
                let h = int_arg(0)?;
                async_job_run(&mut self.async_jobs, h, &async_job_apply_expired);
                let rc = match self.async_jobs.get(&h) {
                    None => -1,
                    Some(j) if j.done => {
                        if j.ok { 0 } else { 1 }
                    }
                    Some(_) => 0,
                };
                Ok(Value::Int(rc))
            }
            "crips_async_await_timeout" => {
                let h = int_arg(0)?;
                let timeout_ms = int_arg(1)?;
                async_job_apply_expired(&mut self.async_jobs, h);
                let done = self.async_jobs.get(&h).map(|j| j.done).unwrap_or(false);
                let exists = self.async_jobs.contains_key(&h);
                if exists && !done {
                    if timeout_ms <= 0 {
                        let _ = async_job_fail(&mut self.async_jobs, h, "async operation timed out");
                    } else {
                        async_job_run(&mut self.async_jobs, h, &async_job_apply_expired);
                    }
                }
                let rc = match self.async_jobs.get(&h) {
                    None => -1,
                    Some(j) if j.done => {
                        if j.ok { 0 } else { 1 }
                    }
                    Some(_) => 0,
                };
                Ok(Value::Int(rc))
            }
            "crips_async_cancel" => {
                let h = int_arg(0)?;
                async_job_apply_expired(&mut self.async_jobs, h);
                let cancelled = async_job_fail(&mut self.async_jobs, h, "async operation cancelled");
                Ok(Value::Bool(cancelled))
            }
            "crips_async_error" => {
                let h = int_arg(0)?;
                async_job_apply_expired(&mut self.async_jobs, h);
                let msg = match self.async_jobs.get(&h) {
                    None => "invalid async job handle".to_string(),
                    Some(j) if j.done && !j.ok => j.error.clone(),
                    _ => String::new(),
                };
                Ok(Value::Text(Rc::new(msg)))
            }
            "crips_async_result_text" => {
                let h = int_arg(0)?;
                async_job_apply_expired(&mut self.async_jobs, h);
                let text = match self.async_jobs.get(&h) {
                    Some(j) if j.done && j.ok => j.result_text.clone(),
                    _ => String::new(),
                };
                Ok(Value::Text(Rc::new(text)))
            }
            "crips_async_take_fd" => {
                let h = int_arg(0)?;
                async_job_apply_expired(&mut self.async_jobs, h);
                let _ = self.async_jobs.get(&h);
                Ok(Value::Int(-1))
            }
            "crips_async_release" => {
                let h = int_arg(0)?;
                async_job_apply_expired(&mut self.async_jobs, h);
                let removable = self.async_jobs.get(&h).map(|j| j.done).unwrap_or(false);
                if removable {
                    self.async_jobs.remove(&h);
                    Ok(Value::Bool(true))
                } else {
                    Ok(Value::Bool(false))
                }
            }
            "crips_cell_new" => {
                let v = int_arg(0)?;
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                self.smart_cells.insert(h, v);
                Ok(Value::Int(h))
            }
            "crips_cell_get" => {
                let h = int_arg(0)?;
                Ok(Value::Int(*self.smart_cells.get(&h).unwrap_or(&0)))
            }
            "crips_cell_set" => {
                let h = int_arg(0)?;
                let v = int_arg(1)?;
                self.smart_cells.insert(h, v);
                Ok(Value::Bool(true))
            }
            "crips_refcell_new" => {
                let v = int_arg(0)?;
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                self.smart_refcells.insert(h, (v, 0, 0));
                Ok(Value::Int(h))
            }
            "crips_refcell_get" => {
                let h = int_arg(0)?;
                Ok(Value::Int(self.smart_refcells.get(&h).map(|x| x.0).unwrap_or(0)))
            }
            "crips_refcell_set" => {
                let h = int_arg(0)?;
                let v = int_arg(1)?;
                let slot = self.smart_refcells.entry(h).or_insert((0, 0, 0));
                if slot.1 != 0 || slot.2 != 0 {
                    Ok(Value::Bool(false))
                } else {
                    slot.0 = v;
                    Ok(Value::Bool(true))
                }
            }
            "crips_refcell_borrow_read" => {
                let h = int_arg(0)?;
                let slot = self.smart_refcells.entry(h).or_insert((0, 0, 0));
                if slot.2 != 0 {
                    Ok(Value::Bool(false))
                } else {
                    slot.1 += 1;
                    Ok(Value::Bool(true))
                }
            }
            "crips_refcell_borrow_write" => {
                let h = int_arg(0)?;
                let slot = self.smart_refcells.entry(h).or_insert((0, 0, 0));
                if slot.1 != 0 || slot.2 != 0 {
                    Ok(Value::Bool(false))
                } else {
                    slot.2 = 1;
                    Ok(Value::Bool(true))
                }
            }
            "crips_refcell_release_read" => {
                let h = int_arg(0)?;
                let slot = self.smart_refcells.entry(h).or_insert((0, 0, 0));
                if slot.1 <= 0 {
                    Ok(Value::Bool(false))
                } else {
                    slot.1 -= 1;
                    Ok(Value::Bool(true))
                }
            }
            "crips_refcell_release_write" => {
                let h = int_arg(0)?;
                let slot = self.smart_refcells.entry(h).or_insert((0, 0, 0));
                if slot.2 == 0 {
                    Ok(Value::Bool(false))
                } else {
                    slot.2 = 0;
                    Ok(Value::Bool(true))
                }
            }
            "crips_shared_i64_new" => {
                let v = int_arg(0)?;
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                self.smart_shared.insert(h, (1, v));
                Ok(Value::Int(h))
            }
            "crips_shared_i64_clone" => {
                let h = int_arg(0)?;
                match self.smart_shared.get_mut(&h) {
                    Some(slot) if slot.0 > 0 => {
                        slot.0 += 1;
                        Ok(Value::Int(h))
                    }
                    _ => Err(Trap::Panic("use of dropped shared pointer".into())),
                }
            }
            "crips_shared_i64_get" => {
                let h = int_arg(0)?;
                match self.smart_shared.get(&h) {
                    Some((n, v)) if *n > 0 => Ok(Value::Int(*v)),
                    _ => Err(Trap::Panic("use of dropped shared pointer".into())),
                }
            }
            "crips_shared_i64_strong" => {
                let h = int_arg(0)?;
                Ok(Value::Int(self.smart_shared.get(&h).map(|x| x.0).unwrap_or(0)))
            }
            "crips_shared_i64_drop" => {
                let h = int_arg(0)?;
                match self.smart_shared.get_mut(&h) {
                    Some(slot) if slot.0 > 0 => {
                        slot.0 -= 1;
                        Ok(Value::Bool(slot.0 == 0))
                    }
                    _ => Err(Trap::Panic("double drop of shared pointer".into())),
                }
            }
            "crips_shared_i64_downgrade" => {
                let h = int_arg(0)?;
                match self.smart_shared.get(&h) {
                    Some((n, _)) if *n > 0 => {
                        let w = self.smart_shared_weak.entry(h).or_insert(0);
                        *w += 1;
                        Ok(Value::Int(h))
                    }
                    _ => Err(Trap::Panic("downgrade of dropped shared pointer".into())),
                }
            }
            "crips_shared_i64_upgrade" => {
                let h = int_arg(0)?;
                if h == 0 {
                    return Ok(Value::Int(0));
                }
                let has_weak = self.smart_shared_weak.get(&h).copied().unwrap_or(0) > 0;
                if !has_weak {
                    return Ok(Value::Int(0));
                }
                match self.smart_shared.get_mut(&h) {
                    Some(slot) if slot.0 > 0 => {
                        slot.0 += 1;
                        Ok(Value::Int(h))
                    }
                    _ => Ok(Value::Int(0)),
                }
            }
            "crips_shared_i64_weak_count" => {
                let h = int_arg(0)?;
                Ok(Value::Int(if h == 0 { 0 } else { self.smart_shared_weak.get(&h).copied().unwrap_or(0) }))
            }
            "crips_shared_i64_weak_drop" => {
                let h = int_arg(0)?;
                if h == 0 {
                    return Ok(Value::Bool(false));
                }
                let w = self.smart_shared_weak.entry(h).or_insert(0);
                if *w <= 0 {
                    return Ok(Value::Bool(false));
                }
                *w -= 1;
                let zero = *w == 0;
                let strong_dead = self.smart_shared.get(&h).map(|x| x.0 <= 0).unwrap_or(true);
                Ok(Value::Bool(zero && strong_dead))
            }
            "crips_arena_new" => {
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                self.smart_arenas.insert(h, Vec::new());
                Ok(Value::Int(h))
            }
            "crips_arena_push" => {
                let h = int_arg(0)?;
                let v = int_arg(1)?;
                let a = self.smart_arenas.entry(h).or_default();
                a.push(v);
                Ok(Value::Int((a.len() - 1) as i64))
            }
            "crips_arena_get" => {
                let h = int_arg(0)?;
                let idx = int_arg(1)?;
                match self.smart_arenas.get(&h).and_then(|a| {
                    if idx >= 0 {
                        a.get(idx as usize).copied()
                    } else {
                        None
                    }
                }) {
                    Some(v) => Ok(Value::Int(v)),
                    None => Err(Trap::Panic("arena index out of bounds".into())),
                }
            }
            "crips_arena_set" => {
                let h = int_arg(0)?;
                let idx = int_arg(1)?;
                let v = int_arg(2)?;
                if idx < 0 {
                    return Ok(Value::Bool(false));
                }
                match self.smart_arenas.get_mut(&h).and_then(|a| a.get_mut(idx as usize)) {
                    Some(slot) => {
                        *slot = v;
                        Ok(Value::Bool(true))
                    }
                    None => Ok(Value::Bool(false)),
                }
            }
            "crips_arena_len" => {
                let h = int_arg(0)?;
                Ok(Value::Int(self.smart_arenas.get(&h).map(|a| a.len() as i64).unwrap_or(0)))
            }
            "crips_arena_clear" => {
                let h = int_arg(0)?;
                if let Some(a) = self.smart_arenas.get_mut(&h) {
                    a.clear();
                }
                Ok(Value::Bool(true))
            }
            _ => Err(Trap::Panic(format!(
                "extern cane '{}' can only be called in a native build (use `crips build`)",
                name
            ))),
        }
    }

    fn call_closure(
        &mut self,
        params: &[(String, Mode)],
        body: &[Expr],
        closure_env: &Env,
        argvals: Vec<(Value, Option<Cell>)>,
    ) -> R<Value> {
        self.depth += 1;
        if self.depth > 20000 {
            self.depth -= 1;
            return Err(Trap::Panic("call depth exceeded".into()));
        }
        let frame = closure_env.child();
        self.drop_frames.push(Vec::new());
        for (i, (name, mode)) in params.iter().enumerate() {
            if *mode == Mode::Edit {
                if let Some(Some(cell)) = argvals.get(i).map(|(_, c)| c.clone()) {
                    frame.declare_cell(name, cell);
                    continue;
                }
            }
            let v = argvals.get(i).map(|(v, _)| v.clone()).unwrap_or(Value::Unit);
            let vty = self.value_ty_of(&v);
            frame.declare(name, v);
            if *mode == Mode::Take {
                if let Some(cell) = frame.lookup(name) {
                    // Closure parameter types are not stored here; conservatively
                    // check the runtime value's canonical type for Release.
                    if let Some(t) = vty {
                        self.push_drop_entry(&cell, &t);
                    }
                }
            }
        }
        let saved_ret_len = self.ret_stack.len();
        // Use the current return type stack (the closure body type was checked separately);
        // pushing Unit is enough for `?` inside closures returning Outcome when outer ret known.
        if self.ret_stack.is_empty() {
            self.ret_stack.push(Ty::Unit);
        }
        let res = self.eval_body(body, &frame);
        let res = self.finish_drop_frame(res);
        self.ret_stack.truncate(saved_ret_len.max(1));
        self.depth -= 1;
        match res {
            Ok(v) => Ok(v),
            Err(Trap::Return(v)) => Ok(v),
            Err(e) => Err(e),
        }
    }

    fn call_cane_ref(&mut self, canon: &str, argvals: Vec<(Value, Option<Cell>)>, env: &Env) -> R<Value> {
        self.call_named(canon, argvals, env)
    }

    fn value_matches_ty(&self, v: &Value, ty: &Ty) -> bool {
        let ty = self.prog.resolve_ty(ty);
        match &ty {
            Ty::Gen(_) | Ty::Error => true,
            Ty::Unit => matches!(v, Value::Unit | Value::Void),
            Ty::Bool => matches!(v, Value::Bool(_)),
            Ty::Char => matches!(v, Value::Char(_)),
            Ty::Int(_) => matches!(v, Value::Int(_)),
            Ty::Float(_) => matches!(v, Value::Float(_)),
            Ty::Text => matches!(v, Value::Text(_)),
            Ty::Bytes => matches!(v, Value::Bytes(_)),
            Ty::View(t) | Ty::Edit(t) => self.value_matches_ty(v, t),
            Ty::Any(_, _) => true,
            Ty::Named(canon, _) => match v {
                Value::Record { canon: c, .. } => c == canon,
                Value::Choice { canon: c, .. } => c == canon,
                Value::List(_) => canon == "Prelude.List",
                Value::Boxed(_) => canon == "Prelude.Box",
                _ => {
                    let short = canon.rsplit('.').next().unwrap_or(canon);
                    short == value_type_name(v)
                }
            },
            _ => false,
        }
    }

    fn call_impl_method(&mut self, contract: &str, method: &str, argvals: Vec<(Value, Option<Cell>)>, dynamic: bool) -> R<Value> {
        let _ = dynamic;
        if argvals.is_empty() {
            return Err(Trap::Panic(format!("contract method '{}' needs a receiver", method)));
        }
        // Unwrap dynamic Any receiver.
        let receiver_val = match &argvals[0].0 {
            Value::Any { value, .. } => (**value).clone(),
            v => v.clone(),
        };
        let receiver_cell = argvals[0].1.clone();
        let mut found: Option<(ImplInfo, ImplMethod)> = None;
        for imp in &self.prog.impls {
            if imp.contract != contract {
                continue;
            }
            if let Some(m) = imp.methods.get(method) {
                if self.value_matches_ty(&receiver_val, &imp.ty) {
                    found = Some((imp.clone(), m.clone()));
                    break;
                }
            }
        }
        let (imp, m) = match found {
            Some(x) => x,
            None => {
                return Err(Trap::Panic(format!(
                    "no implementation of {} for {} (method {})",
                    contract,
                    value_type_name(&receiver_val),
                    method
                )))
            }
        };
        self.depth += 1;
        if self.depth > 20000 {
            self.depth -= 1;
            return Err(Trap::Panic("call depth exceeded".into()));
        }
        let frame = Env::root();
        self.drop_frames.push(Vec::new());
        for (i, p) in m.sig.params.iter().enumerate() {
            if i == 0 {
                if let Some(cell) = &receiver_cell {
                    if p.mode == Mode::Edit || p.mode == Mode::View {
                        // Share receiver cell only for edit; view methods should not replace it.
                        if p.mode == Mode::Edit {
                            frame.declare_cell(&p.name, cell.clone());
                            continue;
                        }
                    }
                }
                frame.declare(&p.name, receiver_val.clone());
                continue;
            }
            let (val, cell) = argvals.get(i).cloned().unwrap_or((Value::Unit, None));
            if p.mode == Mode::Edit {
                if let Some(c) = cell {
                    frame.declare_cell(&p.name, c);
                } else {
                    frame.declare(&p.name, val);
                }
            } else {
                frame.declare(&p.name, val);
            }
            if p.mode == Mode::Take {
                if let Some(cell_r) = frame.lookup(&p.name) {
                    let ty = self.prog.resolve_ty(&p.ty);
                    self.push_drop_entry(&cell_r, &ty);
                }
            }
        }
        self.ret_stack.push(self.prog.resolve_ty(&m.sig.ret));
        let res = self.eval_body(&m.def.body, &frame);
        self.ret_stack.pop();
        let res = self.finish_drop_frame(res);
        self.depth -= 1;
        let _ = imp;
        match res {
            Ok(v) => Ok(v),
            Err(Trap::Return(v)) => Ok(v),
            Err(e) => Err(e),
        }
    }

    fn eval_args(&mut self, args: &[Expr], modes: &[Mode], env: &Env) -> R<Vec<(Value, Option<Cell>)>> {
        let mut out = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let mode = modes.get(i).copied().unwrap_or(Mode::View);
            if mode == Mode::Take {
                self.mark_moved_expr(a, env);
            }
            if mode == Mode::Edit {
                if let ExprKind::Var(name) = &a.kind {
                    if let Some(cell) = env.lookup(name) {
                        let v = cell.borrow().clone();
                        out.push((v, Some(cell)));
                        continue;
                    }
                }
            }
            let v = self.eval_expr(a, env)?;
            out.push((v, None));
        }
        Ok(out)
    }

    fn call_value(&mut self, callee: Value, argvals: Vec<(Value, Option<Cell>)>, env: &Env) -> R<Value> {
        match callee {
            Value::Closure { params, body, env: cenv, .. } => self.call_closure(&params, &body, &cenv, argvals),
            Value::CaneRef(canon) => self.call_cane_ref(&canon, argvals, env),
            Value::BuiltinRef(name) => {
                let vals: Vec<Value> = argvals.into_iter().map(|(v, _)| v).collect();
                self.apply_builtin(&name, vals, &[])
            }
            other => Err(Trap::Panic(format!("cannot call {}", display_value(&other)))),
        }
    }

    // ------------------------------------------------------------------

    fn eval_body(&mut self, body: &[Expr], env: &Env) -> R<Value> {
        self.drop_frames.push(Vec::new());
        let mut last = Ok(Value::Unit);
        for e in body {
            match self.eval_expr(e, env) {
                Ok(v) => last = Ok(v),
                Err(t) => {
                    last = Err(t);
                    break;
                }
            }
        }
        self.finish_drop_frame(last)
    }

    fn eval_expr(&mut self, e: &Expr, env: &Env) -> R<Value> {
        self.tick()?;
        match &e.kind {
            ExprKind::Unit => Ok(Value::Unit),
            ExprKind::Bool(b) => Ok(Value::Bool(*b)),
            ExprKind::Char(c) => Ok(Value::Char(*c)),
            ExprKind::Text(s) => Ok(Value::Text(Rc::new(s.clone()))),
            ExprKind::Bytes(b) => Ok(Value::Bytes(Rc::new(RefCell::new(b.clone())))),
            ExprKind::Int(v, _) => Ok(Value::Int(*v as i64)),
            ExprKind::Float(v, _) => Ok(Value::Float(*v)),
            ExprKind::Var(name) => {
                if let Some(v) = env.get(name) {
                    return Ok(v);
                }
                match self.prog.resolved.get(&e.id).cloned() {
                    Some(Resolve::Const { canon }) => self.eval_const(&canon),
                    Some(Resolve::Static { canon }) => self.eval_static(&canon),
                    Some(Resolve::Cane { canon }) => Ok(Value::CaneRef(canon)),
                    Some(Resolve::Builtin(name)) => Ok(Value::BuiltinRef(name)),
                    Some(Resolve::Constructor { blueprint, case, .. }) => {
                        self.make_constructor(&blueprint, &case, vec![])
                    }
                    _ => Err(Trap::Panic(format!("unbound variable '{}'", name))),
                }
            }
            ExprKind::Call(callee, args) => self.eval_call(e, callee, args, env),
            ExprKind::Let { name, ty, value, .. } => {
                let declared_any = matches!(ty, Some(TypeExpr::Any(_, _)));
                if !declared_any {
                    self.mark_moved_expr(value, env);
                }
                let v = self.eval_expr(value, env)?;
                let v = if declared_any {
                    let mutable_origin = match &value.kind {
                        ExprKind::Var(_) => matches!(
                            self.prog.resolved.get(&value.id),
                            Some(Resolve::Local { mutable: true, .. })
                        ),
                        _ => false,
                    };
                    if mutable_origin {
                        v
                    } else {
                        deep_clone(&v)
                    }
                } else {
                    v
                };
                let vt = self
                    .prog
                    .let_decl_ty
                    .get(&e.id)
                    .cloned()
                    .unwrap_or_else(|| self.prog.expr_type(value.id));
                env.declare(name, v);
                if !declared_any {
                    if let Some(cell) = env.lookup(name) {
                        self.push_drop_entry(&cell, &vt);
                    }
                }
                Ok(Value::Unit)
            }
            ExprKind::Put { object, field, value } => {
                let v = self.eval_expr(value, env)?;
                if let Some(fname) = field {
                    let cell = env.lookup(object).ok_or_else(|| Trap::Panic(format!("unbound {}", object)))?;
                    let cur = cell.borrow().clone();
                    match cur {
                        Value::Record { fields, .. } => {
                            let old = {
                                let fs = fields.borrow();
                                fs.iter().find(|(n, _)| n == fname).map(|(_, v)| v.clone())
                            };
                            if let Some(o) = &old {
                                self.release_old_value(o);
                            }
                            let mut fs = fields.borrow_mut();
                            if let Some(slot) = fs.iter_mut().find(|(n, _)| n == fname) {
                                slot.1 = v;
                                Ok(Value::Unit)
                            } else {
                                Err(Trap::Panic(format!("no field '{}' on '{}'", fname, object)))
                            }
                        }
                        Value::Boxed(inner) => {
                            let old = inner.borrow().clone();
                            self.release_old_value(&old);
                            *inner.borrow_mut() = v;
                            Ok(Value::Unit)
                        }
                        _ => Err(Trap::Panic(format!("'{}' has no mutable field '{}'", object, fname))),
                    }
                } else {
                    let old = env.get(object);
                    if let Some(o) = &old {
                        self.release_old_value(o);
                    }
                    if !env.set(object, v) {
                        return Err(Trap::Panic(format!("unbound {}", object)));
                    }
                    Ok(Value::Unit)
                }
            }
            ExprKind::Get { object, field } => {
                let ov = self.eval_expr(object, env)?;
                match &ov {
                    Value::Record { canon, fields } => {
                        let fs = fields.borrow();
                        if let Some((_, v)) = fs.iter().find(|(n, _)| n == field) {
                            Ok(deep_clone(v))
                        } else {
                            Err(Trap::Panic(format!("no field '{}' on {}", field, canon)))
                        }
                    }
                    Value::Any { value, .. } => {
                        if let Value::Record { fields, .. } = &**value {
                            let fs = fields.borrow();
                            if let Some((_, v)) = fs.iter().find(|(n, _)| n == field) {
                                return Ok(deep_clone(v));
                            }
                        }
                        Err(Trap::Panic(format!("no field '{}'", field)))
                    }
                    _ => Err(Trap::Panic(format!("get on non-record value {}", display_value(&ov)))),
                }
            }
            ExprKind::If { cond, then_branch, else_branch } => {
                let c = self.eval_expr(cond, env)?;
                match c {
                    Value::Bool(true) => self.eval_expr(then_branch, env),
                    Value::Bool(false) => self.eval_expr(else_branch, env),
                    _ => Err(Trap::Panic("if condition is not a Bool".into())),
                }
            }
            ExprKind::Do(body) => {
                let child = env.child();
                self.eval_body(body, &child)
            }
            ExprKind::Match { scrutinee, arms } => {
                let s = self.eval_expr(scrutinee, env)?;
                for arm in arms {
                    let mut binds: Vec<(String, Value)> = Vec::new();
                    if self.match_pattern(&arm.pattern, &s, &mut binds) {
                        let child = env.child();
                        for (n, v) in &binds {
                            child.declare(n, v.clone());
                        }
                        if let Some(g) = &arm.guard {
                            let gv = self.eval_expr(g, &child)?;
                            if !matches!(gv, Value::Bool(true)) {
                                continue;
                            }
                        }
                        return self.eval_body(&arm.body, &child);
                    }
                }
                Err(Trap::Panic(format!("non-exhaustive match reached on {}", display_value(&s))))
            }
            ExprKind::While { cond, body } => {
                loop {
                    let c = self.eval_expr(cond, env)?;
                    match c {
                        Value::Bool(true) => {}
                        Value::Bool(false) => break,
                        _ => return Err(Trap::Panic("while condition is not a Bool".into())),
                    }
                    let child = env.child();
                    match self.eval_body(body, &child) {
                        Ok(_) => {}
                        Err(Trap::Break(_)) => break,
                        Err(Trap::Continue) => continue,
                        Err(e) => return Err(e),
                    }
                }
                Ok(Value::Unit)
            }
            ExprKind::Loop { body } => loop {
                let child = env.child();
                match self.eval_body(body, &child) {
                    Ok(_) => {}
                    Err(Trap::Break(v)) => return Ok(v.unwrap_or(Value::Unit)),
                    Err(Trap::Continue) => continue,
                    Err(e) => return Err(e),
                }
            },
            ExprKind::For { pattern, iter, body } => {
                let it = self.eval_expr(iter, env)?;
                let items: Vec<Value> = match it {
                    Value::Range(a, b) => (a..b).map(Value::Int).collect(),
                    Value::List(l) => l.borrow().clone(),
                    other => return Err(Trap::Panic(format!("for over non-iterable {}", display_value(&other)))),
                };
                for item in items {
                    let child = env.child();
                    let mut binds = Vec::new();
                    if !self.match_pattern(pattern, &item, &mut binds) {
                        return Err(Trap::Panic("for pattern did not match".into()));
                    }
                    for (n, v) in binds {
                        child.declare(&n, v);
                    }
                    match self.eval_body(body, &child) {
                        Ok(_) => {}
                        Err(Trap::Break(_)) => break,
                        Err(Trap::Continue) => continue,
                        Err(e) => return Err(e),
                    }
                }
                Ok(Value::Unit)
            }
            ExprKind::Break(v) => {
                let val = match v {
                    Some(v) => Some(self.eval_expr(v, env)?),
                    None => None,
                };
                Err(Trap::Break(val))
            }
            ExprKind::Continue => Err(Trap::Continue),
            ExprKind::Return(v) => {
                let ret_is_any = self
                    .ret_stack
                    .last()
                    .map(|t| matches!(self.prog.resolve_ty(t), Ty::Any(_, _)))
                    .unwrap_or(false);
                let val = match v {
                    Some(v) => {
                        if !ret_is_any {
                            self.mark_moved_expr(v, env);
                        }
                        self.eval_expr(v, env)?
                    }
                    None => Value::Unit,
                };
                Err(Trap::Return(val))
            }
            ExprKind::Lambda { params, ret, body, .. } => {
                let ps = params.iter().map(|p| (p.name.clone(), p.mode)).collect();
                let rty = ret.clone();
                let _ = rty;
                let rty = self
                    .prog
                    .expr_type(e.id);
                let ret_ty = match rty {
                    Ty::Cane(_, r) => *r,
                    _ => Ty::Unit,
                };
                Ok(Value::Closure {
                    params: ps,
                    ret: ret_ty,
                    body: body.clone(),
                    env: env.clone(),
                })
            }
            ExprKind::Try(inner) => {
                let v = self.eval_expr(inner, env)?;
                match v {
                    Value::Choice { ref canon, ref case, ref fields, .. } if canon == "Prelude.Outcome" => {
                        if case == "Ok" {
                            Ok(fields.first().map(|(_, v)| v.clone()).unwrap_or(Value::Unit))
                        } else {
                            let mut err = fields.first().map(|(_, v)| v.clone()).unwrap_or(Value::Unit);
                            // convert Text error to Problem when the current cane returns Problem errors
                            let expected_err = self.ret_stack.last().cloned().and_then(|t| match self.prog.resolve_ty(&t) {
                                Ty::Named(n, args) if n == "Prelude.Outcome" && args.len() == 2 => Some(self.prog.resolve_ty(&args[1])),
                                _ => None,
                            });
                            if let (Some(Ty::Named(n, _)), Value::Text(s)) = (&expected_err, &err) {
                                if n == "Prelude.Problem" {
                                    err = problem_value("error", s, vec![]);
                                }
                            }
                            Err(Trap::Return(outcome_err(err)))
                        }
                    }
                    other => Err(Trap::Panic(format!("? on non-Outcome {}", display_value(&other)))),
                }
            }
            ExprKind::Unsafe(body) => {
                let child = env.child();
                self.eval_body(body, &child)
            }
            ExprKind::Spawn(inner) => {
                // The interpreter runs structured tasks eagerly and stores the result.
                let v = self.eval_expr(inner, env)?;
                let result = self.call_value(
                    v,
                    vec![],
                    env,
                )?;
                Ok(Value::Task(Rc::new(RefCell::new(Some(result)))))
            }
            ExprKind::Await(inner) => {
                let v = self.eval_expr(inner, env)?;
                match v {
                    Value::Task(cell) => match cell.borrow_mut().take() {
                        Some(v) => Ok(v),
                        None => Err(Trap::Panic("await on a task that was already awaited".into())),
                    },
                    other => Err(Trap::Panic(format!("await on non-Task {}", display_value(&other)))),
                }
            }
        }
    }

    fn eval_call(&mut self, call: &Expr, callee: &Expr, args: &[Expr], env: &Env) -> R<Value> {
        // Resolutions stored on the callee node id (Var) or call id (contract calls).
        let callee_res = self.prog.resolved.get(&callee.id).cloned();
        let call_res = self.prog.resolved.get(&call.id).cloned();
        if let Some(Resolve::Builtin(name)) = &callee_res {
            // short-circuit boolean operators
            if name == "and" || name == "or" {
                let l = self.eval_expr(&args[0], env)?;
                let lb = matches!(l, Value::Bool(true));
                if name == "and" && !lb {
                    return Ok(Value::Bool(false));
                }
                if name == "or" && lb {
                    return Ok(Value::Bool(true));
                }
                return self.eval_expr(&args[1], env);
            }
            match name.as_str() {
                "list" => {
                    for a in args {
                        self.mark_moved_expr(a, env);
                    }
                }
                "box" => {
                    if let Some(a) = args.first() {
                        self.mark_moved_expr(a, env);
                    }
                }
                "push!" => {
                    if let Some(a) = args.get(1) {
                        self.mark_moved_expr(a, env);
                    }
                }
                "set-at!" => {
                    if let Some(a) = args.get(2) {
                        self.mark_moved_expr(a, env);
                    }
                }
                _ => {}
            }
            let mut vals = Vec::new();
            for a in args {
                vals.push(self.eval_expr(a, env)?);
            }
            return self.apply_builtin(name, vals, args);
        }
        if let Some(Resolve::Builtin(name)) = &call_res {
            match name.as_str() {
                "list" => {
                    for a in args {
                        self.mark_moved_expr(a, env);
                    }
                }
                "box" => {
                    if let Some(a) = args.first() {
                        self.mark_moved_expr(a, env);
                    }
                }
                "push!" => {
                    if let Some(a) = args.get(1) {
                        self.mark_moved_expr(a, env);
                    }
                }
                "set-at!" => {
                    if let Some(a) = args.get(2) {
                        self.mark_moved_expr(a, env);
                    }
                }
                _ => {}
            }
            let mut vals = Vec::new();
            for a in args {
                vals.push(self.eval_expr(a, env)?);
            }
            return self.apply_builtin(name, vals, args);
        }
        if let Some(res) = call_res.clone() {
            match res {
                Resolve::ContractMethod { contract, method, dynamic, .. } => {
                    let modes = self.prog.call_modes.get(&call.id).cloned().unwrap_or_default();
                    let argvals = self.eval_args(args, &modes, env)?;
                    return self.call_impl_method(&contract, &method, argvals, dynamic);
                }
                _ => {}
            }
        }
        if let Some(Resolve::Constructor { blueprint, case, .. }) = callee_res {
            for a in args {
                self.mark_moved_expr(a, env);
            }
            let mut vals = Vec::new();
            for a in args {
                vals.push(self.eval_expr(a, env)?);
            }
            return self.make_constructor(&blueprint, &case, vals);
        }
        if let Some(Resolve::Cane { canon }) = self.prog.resolved.get(&callee.id) {
            let modes = self.prog.call_modes.get(&call.id).cloned().unwrap_or_default();
            let argvals = self.eval_args(args, &modes, env)?;
            return self.call_cane_ref(canon, argvals, env);
        }
        if let Some(Resolve::Const { canon }) = self.prog.resolved.get(&callee.id) {
            let v = self.eval_const(&canon.clone())?;
            let modes = self.prog.call_modes.get(&call.id).cloned().unwrap_or_default();
            let argvals = self.eval_args(args, &modes, env)?;
            return self.call_value(v, argvals, env);
        }
        if std::env::var("CRIPS_DEBUG").is_ok() {
            eprintln!("DEBUG unresolved callee id={} kind={:?} resolved_for_id={:?} call_id={} call_res={:?}", callee.id, callee.kind, self.prog.resolved.get(&callee.id), call.id, self.prog.resolved.get(&call.id));
        }
        // General expression callee (local closure, lambda literal, etc.)
        let cv = self.eval_expr(callee, env)?;
        let modes = self.call_modes_for_value(call.id, &cv);
        let argvals = self.eval_args(args, &modes, env)?;
        self.call_value(cv, argvals, env)
    }

    fn call_modes_for_value(&self, call_id: u32, cv: &Value) -> Vec<Mode> {
        if let Some(m) = self.prog.call_modes.get(&call_id) {
            return m.clone();
        }
        match cv {
            Value::Closure { params, .. } => params.iter().map(|(_, m)| *m).collect(),
            Value::CaneRef(canon) => self
                .prog
                .canes
                .get(canon)
                .map(|c| c.sig.params.iter().map(|p| p.mode).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn make_constructor(&mut self, blueprint: &str, case: &Option<String>, vals: Vec<Value>) -> R<Value> {
        let bp = match self.prog.blueprints.get(blueprint) {
            Some(b) => b.clone(),
            None => return Err(Trap::Panic(format!("unknown blueprint {}", blueprint))),
        };
        match (&bp.kind, case) {
            (BlueprintKindInfo::Record(fields), None) => {
                let fs: Vec<(String, Value)> = fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| (f.name.clone(), vals.get(i).cloned().unwrap_or(Value::Unit)))
                    .collect();
                Ok(Value::Record {
                    canon: bp.canon.clone(),
                    fields: Rc::new(RefCell::new(fs)),
                })
            }
            (BlueprintKindInfo::Choice(cases), Some(case_name)) => {
                let c = cases
                    .iter()
                    .find(|c| &c.name == case_name)
                    .ok_or_else(|| Trap::Panic(format!("unknown case {}", case_name)))?;
                let fs: Vec<(String, Value)> = c
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| (f.name.clone(), vals.get(i).cloned().unwrap_or(Value::Unit)))
                    .collect();
                Ok(Value::Choice {
                    canon: bp.canon.clone(),
                    case: c.name.clone(),
                    tag: c.tag,
                    fields: Rc::new(fs),
                })
            }
            _ => Err(Trap::Panic(format!("bad constructor for {}", bp.short))),
        }
    }

    fn eval_const(&mut self, canon: &str) -> R<Value> {
        if let Some(v) = self.consts.get(canon) {
            return Ok(v.clone());
        }
        let ci = self
            .prog
            .consts
            .get(canon)
            .ok_or_else(|| Trap::Panic(format!("unknown const {}", canon)))?
            .clone();
        let env = Env::root();
        let v = self.eval_expr(&ci.value, &env)?;
        self.consts.insert(canon.to_string(), v.clone());
        Ok(v)
    }

    fn eval_static(&mut self, canon: &str) -> R<Value> {
        if let Some(v) = self.statics.get(canon) {
            return Ok(v.clone());
        }
        let ci = self
            .prog
            .statics
            .get(canon)
            .ok_or_else(|| Trap::Panic(format!("unknown static {}", canon)))?
            .clone();
        let env = Env::root();
        let v = self.eval_expr(&ci.value, &env)?;
        self.statics.insert(canon.to_string(), v.clone());
        Ok(v)
    }

    fn match_pattern(&self, pat: &Pattern, val: &Value, binds: &mut Vec<(String, Value)>) -> bool {
        match pat {
            Pattern::Wild(_) => true,
            Pattern::Var(name, _) => {
                binds.push((name.clone(), val.clone()));
                true
            }
            Pattern::Bool(b, _) => matches!(val, Value::Bool(x) if x == b),
            Pattern::Int(i, _) => matches!(val, Value::Int(x) if *x as i128 == *i),
            Pattern::Char(c, _) => matches!(val, Value::Char(x) if x == c),
            Pattern::Text(s, _) => matches!(val, Value::Text(x) if x.as_str() == s),
            Pattern::Or(alts, _) => {
                for a in alts {
                    let mut tmp = Vec::new();
                    if self.match_pattern(a, val, &mut tmp) {
                        binds.extend(tmp);
                        return true;
                    }
                }
                false
            }
            Pattern::Ctor(name, subs, _) => {
                let ci = match self.prog.constructors.get(name) {
                    Some(c) => c,
                    None => return false,
                };
                match (val, &ci.case) {
                    (Value::Choice { canon, case, fields, .. }, Some(cname)) => {
                        if canon != &ci.bp_canon || case != cname || fields.len() != subs.len() {
                            return false;
                        }
                        let mut tmp = Vec::new();
                        for (sp, (_, fv)) in subs.iter().zip(fields.iter()) {
                            if !self.match_pattern(sp, fv, &mut tmp) {
                                return false;
                            }
                        }
                        binds.extend(tmp);
                        true
                    }
                    (Value::Record { canon, fields }, None) => {
                        if canon != &ci.bp_canon || fields.borrow().len() != subs.len() {
                            return false;
                        }
                        let fs = fields.borrow();
                        let mut tmp = Vec::new();
                        for (sp, (_, fv)) in subs.iter().zip(fs.iter()) {
                            if !self.match_pattern(sp, fv, &mut tmp) {
                                return false;
                            }
                        }
                        binds.extend(tmp);
                        true
                    }
                    (Value::Any { value, .. }, _) => self.match_pattern(pat, value, binds),
                    _ => false,
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Builtins
    // ------------------------------------------------------------------

    fn int_result(&self, call_id: u32, v: i128) -> R<Value> {
        if let Ty::Int(w) = self.prog.expr_type(call_id) {
            let bits = w.bits() as u32;
            let ok = if w.signed() {
                let min = -(1i128 << (bits - 1));
                let max = (1i128 << (bits - 1)) - 1;
                v >= min && v <= max
            } else {
                v >= 0 && v < (1i128 << bits)
            };
            if !ok {
                return Err(Trap::Panic(format!("integer overflow: {} does not fit in {}", v, w.name())));
            }
        }
        Ok(Value::Int(v as i64))
    }

    fn as_int(&self, v: &Value, what: &str) -> R<i128> {
        match v {
            Value::Int(i) => Ok(*i as i128),
            Value::Char(c) => Ok(*c as i128),
            other => Err(Trap::Panic(format!("{} expects an integer, got {}", what, display_value(other)))),
        }
    }

    fn as_float(&self, v: &Value, what: &str) -> R<f64> {
        match v {
            Value::Float(f) => Ok(*f),
            Value::Int(i) => Ok(*i as f64),
            other => Err(Trap::Panic(format!("{} expects a number, got {}", what, display_value(other)))),
        }
    }

    fn as_text(&self, v: &Value) -> R<Rc<String>> {
        match v {
            Value::Text(s) => Ok(s.clone()),
            other => Err(Trap::Panic(format!("expected Text, got {}", display_value(other)))),
        }
    }

    fn apply_builtin(&mut self, name: &str, vals: Vec<Value>, _args: &[Expr]) -> R<Value> {
        let call_id = 0;
        match name {
            "+" | "-" | "*" | "/" | "%" => {
                if vals.is_empty() {
                    return Err(Trap::Panic("arithmetic needs operands".into()));
                }
                if vals.iter().any(|v| matches!(v, Value::Float(_))) {
                    let mut acc = self.as_float(&vals[0], name)?;
                    if vals.len() == 1 && name == "-" {
                        return Ok(Value::Float(-acc));
                    }
                    for v in &vals[1..] {
                        let x = self.as_float(v, name)?;
                        acc = match name {
                            "+" => acc + x,
                            "-" => acc - x,
                            "*" => acc * x,
                            "/" => {
                                if x == 0.0 {
                                    return Err(Trap::Panic("float division by zero".into()));
                                }
                                acc / x
                            }
                            _ => return Err(Trap::Panic("% requires integers".into())),
                        };
                    }
                    return Ok(Value::Float(acc));
                }
                let mut acc = self.as_int(&vals[0], name)?;
                if vals.len() == 1 && name == "-" {
                    return self.int_result(call_id, -acc);
                }
                for v in &vals[1..] {
                    let x = self.as_int(v, name)?;
                    acc = match name {
                        "+" => acc + x,
                        "-" => acc - x,
                        "*" => acc * x,
                        "/" => {
                            if x == 0 {
                                return Err(Trap::Panic("integer division by zero".into()));
                            }
                            acc / x
                        }
                        "%" => {
                            if x == 0 {
                                return Err(Trap::Panic("integer modulo by zero".into()));
                            }
                            acc % x
                        }
                        _ => unreachable!(),
                    };
                }
                Ok(Value::Int(acc as i64))
            }
            "<" | "<=" | ">" | ">=" => {
                if vals.len() != 2 {
                    return Err(Trap::Panic("comparison expects 2 operands".into()));
                }
                if matches!(vals[0], Value::Float(_)) || matches!(vals[1], Value::Float(_)) {
                    let a = self.as_float(&vals[0], name)?;
                    let b = self.as_float(&vals[1], name)?;
                    return Ok(Value::Bool(match name {
                        "<" => a < b,
                        "<=" => a <= b,
                        ">" => a > b,
                        _ => a >= b,
                    }));
                }
                if let (Value::Text(a), Value::Text(b)) = (&vals[0], &vals[1]) {
                    return Ok(Value::Bool(match name {
                        "<" => a < b,
                        "<=" => a <= b,
                        ">" => a > b,
                        _ => a >= b,
                    }));
                }
                if let (Value::Char(a), Value::Char(b)) = (&vals[0], &vals[1]) {
                    return Ok(Value::Bool(match name {
                        "<" => a < b,
                        "<=" => a <= b,
                        ">" => a > b,
                        _ => a >= b,
                    }));
                }
                let a = self.as_int(&vals[0], name)?;
                let b = self.as_int(&vals[1], name)?;
                Ok(Value::Bool(match name {
                    "<" => a < b,
                    "<=" => a <= b,
                    ">" => a > b,
                    _ => a >= b,
                }))
            }
            "==" => Ok(Value::Bool(vals.len() == 2 && val_eq(&vals[0], &vals[1]))),
            "!=" => Ok(Value::Bool(vals.len() == 2 && !val_eq(&vals[0], &vals[1]))),
            "not" => Ok(Value::Bool(!matches!(vals.first(), Some(Value::Bool(true))))),
            "min" | "max" => {
                if vals.len() != 2 {
                    return Err(Trap::Panic("min/max expect 2 operands".into()));
                }
                if matches!(vals[0], Value::Float(_)) || matches!(vals[1], Value::Float(_)) {
                    let a = self.as_float(&vals[0], name)?;
                    let b = self.as_float(&vals[1], name)?;
                    Ok(Value::Float(if name == "min" { a.min(b) } else { a.max(b) }))
                } else {
                    let a = self.as_int(&vals[0], name)?;
                    let b = self.as_int(&vals[1], name)?;
                    Ok(Value::Int(if name == "min" { a.min(b) } else { a.max(b) } as i64))
                }
            }
            "abs" => match vals.first() {
                Some(Value::Float(f)) => Ok(Value::Float(f.abs())),
                Some(Value::Int(i)) => Ok(Value::Int(i.wrapping_abs())),
                _ => Err(Trap::Panic("abs expects a number".into())),
            },
            "format" => {
                if vals.is_empty() {
                    return Err(Trap::Panic("format needs a template".into()));
                }
                let tpl = self.as_text(&vals[0])?;
                let mut out = String::new();
                let mut arg_idx = 1usize;
                let chars: Vec<char> = tpl.chars().collect();
                let mut i = 0;
                while i < chars.len() {
                    if chars[i] == '~' && i + 1 < chars.len() {
                        match chars[i + 1] {
                            'a' | 's' | 'd' => {
                                if arg_idx < vals.len() {
                                    out.push_str(&display_value(&vals[arg_idx]));
                                    arg_idx += 1;
                                }
                                i += 2;
                                continue;
                            }
                            '~' => {
                                out.push('~');
                                i += 2;
                                continue;
                            }
                            _ => {}
                        }
                    }
                    out.push(chars[i]);
                    i += 1;
                }
                if arg_idx < vals.len() {
                    for v in &vals[arg_idx..] {
                        out.push(' ');
                        out.push_str(&display_value(v));
                    }
                }
                Ok(Value::Text(Rc::new(out)))
            }
            "text-len" => {
                let s = self.as_text(vals.first().unwrap_or(&Value::Unit))?;
                Ok(Value::Int(s.chars().count() as i64))
            }
            "bytes-zero" => {
                let n = self.as_int(&vals[0], "bytes-zero")? as usize;
                Ok(Value::Bytes(Rc::new(RefCell::new(vec![0u8; n]))))
            }
            "bytes-filled" => {
                let n = self.as_int(&vals[0], "bytes-filled")? as usize;
                let v = self.as_int(&vals[1], "bytes-filled")? as u8;
                Ok(Value::Bytes(Rc::new(RefCell::new(vec![v; n]))))
            }
            "to-i64" | "to-u64" | "to-usize" | "to-u8" | "to-i32" | "to-u32" => match vals.first() {
                Some(Value::Int(i)) => Ok(Value::Int(*i)),
                Some(Value::Float(f)) => Ok(Value::Int(*f as i64)),
                Some(Value::Char(c)) => Ok(Value::Int(*c as i64)),
                Some(Value::Bool(b)) => Ok(Value::Int(if *b { 1 } else { 0 })),
                _ => Err(Trap::Panic(format!("{} expects a number", name))),
            },
            "to-f64" | "to-f32" => match vals.first() {
                Some(Value::Int(i)) => Ok(Value::Float(*i as f64)),
                Some(Value::Float(f)) => Ok(Value::Float(*f)),
                Some(Value::Char(c)) => Ok(Value::Float(*c as u32 as f64)),
                _ => Err(Trap::Panic(format!("{} expects a number", name))),
            },
            "&" | "|" | "^" | "<<" | ">>" => {
                let a = self.as_int(&vals[0], name)?;
                let b = self.as_int(&vals[1], name)?;
                let r = match name {
                    "&" => a & b,
                    "|" => a | b,
                    "^" => a ^ b,
                    "<<" => a << (b as u32),
                    _ => a >> (b as u32),
                };
                Ok(Value::Int(r as i64))
            }
            "text-concat" | "concat" => {
                let mut out = String::new();
                for v in &vals {
                    out.push_str(&self.as_text(v)?);
                }
                Ok(Value::Text(Rc::new(out)))
            }
            "text-concat-many" => {
                let mut out = String::new();
                match vals.first() {
                    Some(Value::List(l)) => {
                        for v in l.borrow().iter() {
                            out.push_str(self.as_text(v)?.as_str());
                        }
                    }
                    other => return Err(Trap::Panic(format!("text-concat-many expects List Text, got {:?}", other.map(display_value)))),
                }
                Ok(Value::Text(Rc::new(out)))
            }
            "read-text!" => {
                let p = self.as_text(vals.first().unwrap_or(&Value::Unit))?;
                match std::fs::read_to_string(p.as_str()) {
                    Ok(s) => Ok(Value::Text(Rc::new(s))),
                    Err(e) => Err(Trap::Panic(format!("cannot read {}: {}", p, e))),
                }
            }
            "write-text!" => {
                let p = self.as_text(&vals[0])?;
                let c = self.as_text(&vals[1])?;
                Ok(Value::Bool(std::fs::write(p.as_str(), c.as_bytes()).is_ok()))
            }
            "system" => {
                let cmd = self.as_text(vals.first().unwrap_or(&Value::Unit))?;
                let st = std::process::Command::new("sh").arg("-c").arg(cmd.as_str()).status();
                match st {
                    Ok(s) => Ok(Value::Int(s.code().unwrap_or(1) as i64)),
                    Err(_) => Ok(Value::Int(-1)),
                }
            }
            "text-trim" => {
                let s = self.as_text(vals.first().unwrap_or(&Value::Unit))?;
                Ok(Value::Text(Rc::new(s.trim().to_string())))
            }
            "text-contains" | "text-starts-with" | "text-ends-with" => {
                let a = self.as_text(&vals[0])?;
                let b = self.as_text(&vals[1])?;
                let r = match name {
                    "text-contains" => a.contains(b.as_str()),
                    "text-starts-with" => a.starts_with(b.as_str()),
                    _ => a.ends_with(b.as_str()),
                };
                Ok(Value::Bool(r))
            }
            "text-slice" | "slice" => {
                let s = self.as_text(&vals[0])?;
                let start = self.as_int(&vals[1], name)? as usize;
                let end = self.as_int(&vals[2], name)? as usize;
                let chars: Vec<char> = s.chars().collect();
                if start > end || end > chars.len() {
                    return Err(Trap::Panic("text slice out of bounds".into()));
                }
                let out: String = chars[start..end].iter().collect();
                Ok(Value::Text(Rc::new(out)))
            }
            "text-split" => {
                let s = self.as_text(&vals[0])?;
                let sep = self.as_text(&vals[1])?;
                let parts: Vec<Value> = if sep.is_empty() {
                    s.chars().map(|c| Value::Text(Rc::new(c.to_string()))).collect()
                } else {
                    s.split(sep.as_str()).map(|p| Value::Text(Rc::new(p.to_string()))).collect()
                };
                Ok(Value::List(Rc::new(RefCell::new(parts))))
            }
            "char-code" => match vals.first() {
                Some(Value::Char(c)) => Ok(Value::Int(*c as i64)),
                _ => Err(Trap::Panic("char-code expects a Char".into())),
            },
            "text-from-char" => match vals.first() {
                Some(Value::Char(c)) => Ok(Value::Text(Rc::new(c.to_string()))),
                _ => Err(Trap::Panic("text-from-char expects a Char".into())),
            },
            "int->text" => match vals.first() {
                Some(Value::Int(i)) => Ok(Value::Text(Rc::new(i.to_string()))),
                _ => Err(Trap::Panic("int->text expects an Int".into())),
            },
            "float->text" => match vals.first() {
                Some(Value::Float(f)) => Ok(Value::Text(Rc::new(f.to_string()))),
                _ => Err(Trap::Panic("float->text expects a Float".into())),
            },
            "parse-int" => {
                let s = self.as_text(vals.first().unwrap_or(&Value::Unit))?;
                match s.trim().parse::<i64>() {
                    Ok(i) => Ok(outcome_ok(Value::Int(i))),
                    Err(e) => Ok(outcome_err(problem_value("parse", &format!("invalid integer: {}", e), vec![]))),
                }
            }
            "parse-float" => {
                let s = self.as_text(vals.first().unwrap_or(&Value::Unit))?;
                match s.trim().parse::<f64>() {
                    Ok(f) => Ok(outcome_ok(Value::Float(f))),
                    Err(e) => Ok(outcome_err(problem_value("parse", &format!("invalid float: {}", e), vec![]))),
                }
            }
            "print" => {
                for v in &vals {
                    print!("{}", display_value(v));
                }
                use std::io::Write;
                let _ = std::io::stdout().flush();
                Ok(Value::Unit)
            }
            "println" => {
                if vals.is_empty() {
                    println!();
                } else {
                    let mut line = String::new();
                    for v in &vals {
                        line.push_str(&display_value(v));
                    }
                    println!("{}", line);
                }
                Ok(Value::Unit)
            }
            "eprintln" | "debug" => {
                if vals.is_empty() {
                    eprintln!();
                } else {
                    let mut line = String::new();
                    for v in &vals {
                        line.push_str(&display_value(v));
                    }
                    eprintln!("{}", line);
                }
                Ok(Value::Unit)
            }
            "read-file" => {
                let path = self.as_text(vals.first().unwrap_or(&Value::Unit))?;
                match std::fs::read_to_string(path.as_str()) {
                    Ok(s) => Ok(outcome_ok(Value::Text(Rc::new(s)))),
                    Err(e) => Ok(outcome_err(problem_value("io", &format!("cannot read {}: {}", path, e), vec![]))),
                }
            }
            "write-file" => {
                let path = self.as_text(&vals[0])?;
                let content = self.as_text(&vals[1])?;
                match std::fs::write(path.as_str(), content.as_bytes()) {
                    Ok(()) => Ok(outcome_ok(Value::Unit)),
                    Err(e) => Ok(outcome_err(problem_value("io", &format!("cannot write {}: {}", path, e), vec![]))),
                }
            }
            "args" => {
                let xs: Vec<Value> = self.run_args.iter().map(|a| Value::Text(Rc::new(a.clone()))).collect();
                Ok(Value::List(Rc::new(RefCell::new(xs))))
            }
            "len" => match vals.first() {
                Some(Value::List(l)) => Ok(Value::Int(l.borrow().len() as i64)),
                Some(Value::Text(s)) => Ok(Value::Int(s.chars().count() as i64)),
                Some(Value::Bytes(b)) => Ok(Value::Int(b.borrow().len() as i64)),
                other => Err(Trap::Panic(format!("len on {}", other.map(display_value).unwrap_or_default()))),
            },
            "empty?" => match vals.first() {
                Some(Value::List(l)) => Ok(Value::Bool(l.borrow().is_empty())),
                Some(Value::Text(s)) => Ok(Value::Bool(s.is_empty())),
                Some(Value::Bytes(b)) => Ok(Value::Bool(b.borrow().is_empty())),
                _ => Err(Trap::Panic("empty? expects a List or Text".into())),
            },
            "list" => Ok(Value::List(Rc::new(RefCell::new(vals)))),
            "at" => {
                let idx = self.as_int(&vals[1], "at")?;
                match &vals[0] {
                    Value::List(l) => {
                        let xs = l.borrow();
                        if idx < 0 || idx as usize >= xs.len() {
                            return Err(Trap::Panic(format!("list index {} out of bounds (len {})", idx, xs.len())));
                        }
                        Ok(deep_clone(&xs[idx as usize]))
                    }
                    Value::Text(s) => {
                        let chars: Vec<char> = s.chars().collect();
                        if idx < 0 || idx as usize >= chars.len() {
                            return Err(Trap::Panic(format!("text index {} out of bounds", idx)));
                        }
                        Ok(Value::Char(chars[idx as usize]))
                    }
                    Value::Bytes(b) => {
                        let bs = b.borrow();
                        if idx < 0 || idx as usize >= bs.len() {
                            return Err(Trap::Panic("bytes index out of bounds".into()));
                        }
                        Ok(Value::Int(bs[idx as usize] as i64))
                    }
                    other => Err(Trap::Panic(format!("at on {}", display_value(other)))),
                }
            }
            "set-at!" => {
                let idx = self.as_int(&vals[1], "set-at!")?;
                match &vals[0] {
                    Value::List(l) => {
                        let mut xs = l.borrow_mut();
                        if idx < 0 || idx as usize >= xs.len() {
                            return Err(Trap::Panic("set-at! index out of bounds".into()));
                        }
                        xs[idx as usize] = vals[2].clone();
                        Ok(Value::Unit)
                    }
                    Value::Bytes(b) => {
                        let mut bs = b.borrow_mut();
                        if idx < 0 || idx as usize >= bs.len() {
                            return Err(Trap::Panic("set-at! index out of bounds".into()));
                        }
                        let byte = self.as_int(&vals[2], "set-at!")?;
                        bs[idx as usize] = (byte & 0xff) as u8;
                        Ok(Value::Unit)
                    }
                    other => Err(Trap::Panic(format!("set-at! on {}", display_value(other)))),
                }
            }
            "push!" => match &vals[0] {
                Value::List(l) => {
                    l.borrow_mut().push(vals[1].clone());
                    Ok(Value::Unit)
                }
                other => Err(Trap::Panic(format!("push! on {}", display_value(other)))),
            },
            "pop!" => match &vals[0] {
                Value::List(l) => match l.borrow_mut().pop() {
                    Some(v) => Ok(v),
                    None => Err(Trap::Panic("pop! on empty list".into())),
                },
                other => Err(Trap::Panic(format!("pop! on {}", display_value(other)))),
            },
            "clear!" => match &vals[0] {
                Value::List(l) => {
                    l.borrow_mut().clear();
                    Ok(Value::Unit)
                }
                other => Err(Trap::Panic(format!("clear! on {}", display_value(other)))),
            },
            "box" => Ok(Value::Boxed(Rc::new(RefCell::new(vals.into_iter().next().unwrap_or(Value::Unit))))),
            "clone" => Ok(deep_clone(vals.first().unwrap_or(&Value::Unit))),
            "range" => {
                let a = self.as_int(&vals[0], "range")? as i64;
                let b = self.as_int(&vals[1], "range")? as i64;
                Ok(Value::Range(a, b))
            }
            "panic" => {
                let msg = vals.first().map(display_value).unwrap_or_else(|| "panic".into());
                Err(Trap::Panic(msg))
            }
            "assert" => {
                let ok = matches!(vals.first(), Some(Value::Bool(true)));
                if !ok {
                    let msg = if vals.len() > 1 {
                        format!("assertion failed: {}", display_value(&vals[1]))
                    } else {
                        "assertion failed".to_string()
                    };
                    return Err(Trap::Panic(msg));
                }
                Ok(Value::Unit)
            }
            "problem" => {
                let msg = vals.first().map(display_value).unwrap_or_default();
                let ctx: Vec<Value> = vals.iter().skip(1).map(|v| Value::Text(Rc::new(display_value(v)))).collect();
                Ok(problem_value("error", &msg, ctx))
            }
            "with-context" => {
                let mut p = vals.first().cloned().unwrap_or(Value::Unit);
                let extra = vals.get(1).map(display_value).unwrap_or_default();
                if let Value::Record { fields, .. } = &mut p {
                    let fs = fields.borrow_mut();
                    for (n, v) in fs.iter() {
                        if n == "context" {
                            if let Value::List(l) = v {
                                l.borrow_mut().push(Value::Text(Rc::new(extra.clone())));
                            }
                        }
                    }
                }
                Ok(p)
            }
            _ => Err(Trap::Panic(format!("builtin '{}' is not implemented in the interpreter", name))),
        }
    }
}

pub fn format_error(err: &Value) -> String {
    match err {
        Value::Record { canon, fields } => {
            if canon == "Prelude.Problem" {
                let fs = fields.borrow();
                let code = fs.iter().find(|(n, _)| n == "code").map(|(_, v)| display_value(v)).unwrap_or_default();
                let message = fs.iter().find(|(n, _)| n == "message").map(|(_, v)| display_value(v)).unwrap_or_default();
                let ctx = fs
                    .iter()
                    .find(|(n, _)| n == "context")
                    .map(|(_, v)| match v {
                        Value::List(l) => l
                            .borrow()
                            .iter()
                            .map(display_value)
                            .collect::<Vec<_>>()
                            .join(", "),
                        _ => String::new(),
                    })
                    .unwrap_or_default();
                if ctx.is_empty() {
                    format!("{}: {}", code, message)
                } else {
                    format!("{}: {} ({})", code, message, ctx)
                }
            } else {
                display_value(err)
            }
        }
        other => display_value(other),
    }
}
