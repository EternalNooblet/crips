//! Tree-walking interpreter for conformance testing, REPL and `crips run`.
//! It consumes the checked AST plus the checker's resolution/type side tables.

use crate::ast::*;
use crate::check::*;
use crate::ty::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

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
    Task(Rc<RefCell<TaskState>>),
    Token(Rc<RefCell<CancelTokenState>>),
    Shared(Rc<RefCell<Value>>),
    Weak(std::rc::Weak<RefCell<Value>>),
    CellRef(Rc<RefCell<Value>>),
    RefCellRef(Rc<RefCell<(Value, i32, i32)>>),
    ArenaRef(Rc<RefCell<Vec<Value>>>),
    MapRef(Rc<RefCell<MapData>>),
    SetRef(Rc<RefCell<SetData>>),
    DequeRef(Rc<RefCell<VecDeque<Value>>>),
    ArrayRef(Rc<RefCell<Vec<Value>>>),
    Mutex(Rc<RefCell<MutexState>>),
    RwLock(Rc<RefCell<RwLockState>>),
    Guard(Rc<RefCell<GuardState>>),
    Simd(String, Vec<Value>),
    Void,
}

#[derive(Clone)]
pub struct CancelTokenState {
    canceled: bool,
    parent: Option<Rc<RefCell<CancelTokenState>>>,
}

#[derive(Clone)]
pub struct TaskState {
    result: Option<Value>,
    ty: Ty,
    token: Rc<RefCell<CancelTokenState>>,
}

fn token_is_cancelled(tok: &Rc<RefCell<CancelTokenState>>) -> bool {
    let mut cur = Some(tok.clone());
    while let Some(t) = cur {
        let b = t.borrow();
        if b.canceled {
            return true;
        }
        cur = b.parent.clone();
    }
    false
}

fn token_new(parent: Option<Rc<RefCell<CancelTokenState>>>) -> Rc<RefCell<CancelTokenState>> {
    Rc::new(RefCell::new(CancelTokenState { canceled: false, parent }))
}

fn cancelled_value() -> Value {
    Value::Record {
        canon: "Prelude.Cancelled".into(),
        fields: Rc::new(RefCell::new(vec![])),
    }
}

#[derive(Clone)]
pub struct MutexState {
    value: Value,
    locked: bool,
}

#[derive(Clone)]
pub struct RwLockState {
    value: Value,
    readers: usize,
    writer: bool,
}

#[derive(Clone)]
pub struct GuardState {
    kind: u8, // 0 mutex, 1 rw-read, 2 rw-write
    mutex: Option<Rc<RefCell<MutexState>>>,
    rwlock: Option<Rc<RefCell<RwLockState>>>,
    released: bool,
}

impl GuardState {
    fn release(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        match self.kind {
            0 => {
                if let Some(m) = &self.mutex {
                    m.borrow_mut().locked = false;
                }
            }
            1 => {
                if let Some(r) = &self.rwlock {
                    let mut st = r.borrow_mut();
                    st.readers = st.readers.saturating_sub(1);
                }
            }
            2 => {
                if let Some(r) = &self.rwlock {
                    r.borrow_mut().writer = false;
                }
            }
            _ => {}
        }
    }
}

fn guard_owner_value(g: &GuardState) -> Option<Value> {
    if g.released {
        return None;
    }
    match g.kind {
        0 => g.mutex.as_ref().map(|m| m.borrow().value.clone()),
        1 | 2 => g.rwlock.as_ref().map(|r| r.borrow().value.clone()),
        _ => None,
    }
}

fn maybe_some(v: Value) -> Value {
    Value::Choice {
        canon: "Prelude.Maybe".into(),
        case: "Some".into(),
        tag: 0,
        fields: Rc::new(vec![("value".into(), v)]),
    }
}

fn maybe_none() -> Value {
    Value::Choice {
        canon: "Prelude.Maybe".into(),
        case: "None".into(),
        tag: 1,
        fields: Rc::new(vec![]),
    }
}

struct MapEntry {
    key: Value,
    value: Value,
    hash: u64,
    next_bucket: Option<usize>,
    prev_order: Option<usize>,
    next_order: Option<usize>,
}

pub struct MapData {
    entries: Vec<Option<MapEntry>>,
    free: Vec<usize>,
    buckets: Vec<Option<usize>>,
    head: Option<usize>,
    tail: Option<usize>,
    len: usize,
}

impl MapData {
    fn new() -> Self {
        MapData {
            entries: Vec::new(),
            free: Vec::new(),
            buckets: Vec::new(),
            head: None,
            tail: None,
            len: 0,
        }
    }

    fn find_slot(&self, key: &Value, hash: u64) -> Option<usize> {
        if self.buckets.is_empty() {
            return None;
        }
        let mut cur = self.buckets[(hash as usize) & (self.buckets.len() - 1)];
        while let Some(idx) = cur {
            let ent = self.entries[idx].as_ref()?;
            if ent.hash == hash && val_eq(&ent.key, key) {
                return Some(idx);
            }
            cur = ent.next_bucket;
        }
        None
    }

    fn grow(&mut self, min_cap: usize) {
        let mut nc = 8usize;
        while nc < min_cap {
            nc <<= 1;
        }
        let mut nb: Vec<Option<usize>> = vec![None; nc];
        let mut cur = self.head;
        while let Some(idx) = cur {
            let (hash, next) = {
                let ent = self.entries[idx].as_ref().unwrap();
                (ent.hash, ent.next_order)
            };
            let b = (hash as usize) & (nc - 1);
            let old = nb[b];
            self.entries[idx].as_mut().unwrap().next_bucket = old;
            nb[b] = Some(idx);
            cur = next;
        }
        self.buckets = nb;
    }

    fn put(&mut self, key: &Value, value: &Value) -> bool {
        let hash = hash_value(key);
        if let Some(idx) = self.find_slot(key, hash) {
            self.entries[idx].as_mut().unwrap().value = deep_clone(value);
            return true;
        }
        if self.buckets.is_empty() || (self.len + 1) * 4 > self.buckets.len() * 3 {
            let nc = if self.buckets.is_empty() { 8 } else { self.buckets.len() * 2 };
            self.grow(nc);
        }
        let entry = MapEntry {
            key: deep_clone(key),
            value: deep_clone(value),
            hash,
            next_bucket: None,
            prev_order: self.tail,
            next_order: None,
        };
        let idx = if let Some(slot) = self.free.pop() {
            self.entries[slot] = Some(entry);
            slot
        } else {
            self.entries.push(Some(entry));
            self.entries.len() - 1
        };
        let b = (hash as usize) & (self.buckets.len() - 1);
        let old = self.buckets[b];
        self.entries[idx].as_mut().unwrap().next_bucket = old;
        self.buckets[b] = Some(idx);
        if let Some(t) = self.tail {
            self.entries[t].as_mut().unwrap().next_order = Some(idx);
        } else {
            self.head = Some(idx);
        }
        self.tail = Some(idx);
        self.len += 1;
        false
    }

    fn remove(&mut self, key: &Value) -> bool {
        let hash = hash_value(key);
        let idx = match self.find_slot(key, hash) {
            Some(i) => i,
            None => return false,
        };
        let (prev, next, next_bucket) = {
            let ent = self.entries[idx].as_ref().unwrap();
            (ent.prev_order, ent.next_order, ent.next_bucket)
        };
        if let Some(p) = prev {
            self.entries[p].as_mut().unwrap().next_order = next;
        } else {
            self.head = next;
        }
        if let Some(n) = next {
            self.entries[n].as_mut().unwrap().prev_order = prev;
        } else {
            self.tail = prev;
        }
        let b = (hash as usize) & (self.buckets.len() - 1);
        if self.buckets[b] == Some(idx) {
            self.buckets[b] = next_bucket;
        } else {
            let mut cur = self.buckets[b];
            while let Some(ci) = cur {
                let nb = self.entries[ci].as_ref().unwrap().next_bucket;
                if nb == Some(idx) {
                    self.entries[ci].as_mut().unwrap().next_bucket = next_bucket;
                    break;
                }
                cur = nb;
            }
        }
        self.entries[idx] = None;
        self.free.push(idx);
        self.len -= 1;
        true
    }

    fn at(&self, mut index: usize) -> Option<usize> {
        let mut cur = self.head;
        while let Some(idx) = cur {
            if index == 0 {
                return Some(idx);
            }
            index -= 1;
            cur = self.entries[idx].as_ref().unwrap().next_order;
        }
        None
    }

    fn clone_deep(&self) -> Self {
        let mut out = MapData::new();
        let mut cur = self.head;
        while let Some(idx) = cur {
            let ent = self.entries[idx].as_ref().unwrap();
            out.put(&ent.key, &ent.value);
            cur = ent.next_order;
        }
        out
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.free.clear();
        self.buckets.clear();
        self.head = None;
        self.tail = None;
        self.len = 0;
    }
}

pub struct SetData {
    map: MapData,
}

impl SetData {
    fn new() -> Self {
        SetData { map: MapData::new() }
    }
    fn len(&self) -> usize {
        self.map.len
    }
    fn insert(&mut self, value: &Value) -> bool {
        self.map.put(value, &Value::Unit)
    }
    fn contains(&self, value: &Value) -> bool {
        let hash = hash_value(value);
        self.map.find_slot(value, hash).is_some()
    }
    fn remove(&mut self, value: &Value) -> bool {
        self.map.remove(value)
    }
    fn at(&self, index: usize) -> Option<Value> {
        let idx = self.map.at(index)?;
        Some(self.map.entries[idx].as_ref().unwrap().key.clone())
    }
    fn clone_deep(&self) -> Self {
        let mut out = SetData::new();
        let mut cur = self.map.head;
        while let Some(idx) = cur {
            let ent = self.map.entries[idx].as_ref().unwrap();
            out.insert(&ent.key);
            cur = ent.next_order;
        }
        out
    }
    fn clear(&mut self) {
        self.map.clear();
    }
}

const HASH_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const HASH_PRIME: u64 = 0x0000_0100_0000_01b3;

fn hash_u64(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    x
}

fn hash_mix(h: u64, v: u64) -> u64 {
    h ^ hash_u64(v)
        .wrapping_add(0x9e37_79b9_7f4a_7c15)
        .wrapping_add(h << 6)
        .wrapping_add(h >> 2)
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = HASH_OFFSET;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(HASH_PRIME);
    }
    h
}

fn hash_f64(f: f64) -> u64 {
    let bits = if f == 0.0 { 0.0f64 } else { f }.to_bits();
    hash_u64(bits)
}

fn hash_value(v: &Value) -> u64 {
    match v {
        Value::Unit | Value::Void => hash_u64(0),
        Value::Bool(b) => hash_u64(if *b { 1 } else { 0 }),
        Value::Int(i) => hash_u64(*i as u64),
        Value::Float(f) => hash_f64(*f),
        Value::Char(c) => hash_u64(*c as u64),
        Value::Text(s) => hash_bytes(s.as_bytes()),
        Value::Bytes(b) => hash_bytes(&b.borrow()),
        Value::Record { fields, .. } => {
            let mut h = HASH_OFFSET;
            for (_, f) in fields.borrow().iter() {
                h = hash_mix(h, hash_value(f));
            }
            h
        }
        Value::Choice { tag, fields, .. } => {
            let mut h = hash_mix(HASH_OFFSET, *tag as u64);
            for (_, f) in fields.iter() {
                h = hash_mix(h, hash_value(f));
            }
            h
        }
        Value::List(items) => {
            let items = items.borrow();
            let mut h = hash_mix(HASH_OFFSET, items.len() as u64);
            for item in items.iter() {
                h = hash_mix(h, hash_value(item));
            }
            h
        }
        Value::Boxed(inner) => hash_value(&inner.borrow()),
        Value::Any { value, .. } => hash_value(value),
        Value::Range(a, b) => hash_mix(hash_mix(HASH_OFFSET, *a as u64), *b as u64),
        Value::Simd(_, lanes) => {
            let mut h = HASH_OFFSET;
            for lane in lanes {
                h = hash_mix(h, hash_value(lane));
            }
            h
        }
        other => hash_u64(match other {
            Value::Closure { .. } => 1,
            Value::CaneRef(_) => 2,
            Value::BuiltinRef(_) => 3,
            Value::Task(_) => 4,
            Value::Token(_) => 5,
            Value::Shared(_) => 6,
            Value::Weak(_) => 6,
            Value::CellRef(_) => 7,
            Value::RefCellRef(_) => 8,
            Value::ArenaRef(_) => 9,
            Value::MapRef(_) => 10,
            Value::SetRef(_) => 11,
            Value::DequeRef(_) => 12,
            Value::Mutex(_) => 13,
            Value::RwLock(_) => 14,
            Value::Guard(_) => 15,
            _ => 0,
        }),
    }
}

#[derive(Clone)]
pub struct Env(Rc<RefCell<Frame>>);

pub type PendingRelease = Rc<RefCell<Vec<(Value, Ty)>>>;

struct SharedToken {
    cell: Cell,
    ty: Ty,
    dead: std::cell::Cell<bool>,
    pending: PendingRelease,
}

impl Drop for SharedToken {
    fn drop(&mut self) {
        if self.dead.get() {
            return;
        }
        let val = self.cell.borrow().clone();
        self.pending.borrow_mut().push((val, self.ty.clone()));
    }
}

struct Frame {
    vars: HashMap<String, Cell>,
    shared: HashMap<String, Rc<SharedToken>>,
    parent: Option<Env>,
    pending: PendingRelease,
}

impl Env {
    fn root(pending: PendingRelease) -> Env {
        Env(Rc::new(RefCell::new(Frame {
            vars: HashMap::new(),
            shared: HashMap::new(),
            parent: None,
            pending,
        })))
    }
    fn child(&self) -> Env {
        let pending = self.0.borrow().pending.clone();
        Env(Rc::new(RefCell::new(Frame {
            vars: HashMap::new(),
            shared: HashMap::new(),
            parent: Some(self.clone()),
            pending,
        })))
    }
    fn declare(&self, name: &str, value: Value) {
        self.0.borrow_mut().vars.insert(name.to_string(), Rc::new(RefCell::new(value)));
    }
    fn declare_cell(&self, name: &str, cell: Cell) {
        self.0.borrow_mut().vars.insert(name.to_string(), cell);
    }
    fn track_shared(&self, name: &str, cell: Cell, ty: Ty) {
        let pending = self.0.borrow().pending.clone();
        let token = Rc::new(SharedToken {
            cell: cell.clone(),
            ty,
            dead: std::cell::Cell::new(false),
            pending,
        });
        let mut f = self.0.borrow_mut();
        f.vars.insert(name.to_string(), cell);
        f.shared.insert(name.to_string(), token);
    }
    fn set_shared_dead(&self, cell: &Cell, dead: bool) -> bool {
        let mut cur = Some(self.clone());
        while let Some(env) = cur {
            let parent = env.0.borrow().parent.clone();
            let f = env.0.borrow_mut();
            let mut found = false;
            for tok in f.shared.values() {
                if Rc::ptr_eq(&tok.cell, cell) {
                    tok.dead.set(dead);
                    found = true;
                }
            }
            drop(f);
            if found {
                return true;
            }
            cur = parent;
        }
        false
    }
    fn lookup_binding(&self, name: &str) -> Option<(Cell, Option<Rc<SharedToken>>)> {
        let frame = self.0.borrow();
        if let Some(c) = frame.vars.get(name) {
            let tok = frame.shared.get(name).cloned();
            return Some((c.clone(), tok));
        }
        match &frame.parent {
            Some(p) => p.lookup_binding(name),
            None => None,
        }
    }
    fn capture(&self, names: &[String]) -> Env {
        let pending = self.0.borrow().pending.clone();
        let mut vars = HashMap::new();
        let mut shared = HashMap::new();
        for name in names {
            if let Some((cell, tok)) = self.lookup_binding(name) {
                vars.insert(name.clone(), cell);
                if let Some(t) = tok {
                    shared.insert(name.clone(), t);
                }
            }
        }
        Env(Rc::new(RefCell::new(Frame {
            vars,
            shared,
            parent: None,
            pending,
        })))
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
    deadline: Option<Instant>,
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
    subst_stack: Vec<HashMap<String, Ty>>,
    drop_frames: Vec<Vec<DropEntry>>,
    pending: PendingRelease,
    captured_decls: HashSet<u32>,
    next_runtime_handle: i64,
    atomics: HashMap<i64, i64>,
    cancellations: HashMap<i64, bool>,
    chan_ints: HashMap<i64, VecDeque<i64>>,
    chan_texts: HashMap<i64, VecDeque<String>>,
    barriers: HashMap<i64, (i64, i64)>,
    decls_initialized: bool,
    root_token: Rc<RefCell<CancelTokenState>>,
    current_tokens: Vec<Rc<RefCell<CancelTokenState>>>,
    async_jobs: HashMap<i64, AsyncJobState>,
    smart_cells: HashMap<i64, i64>,
    smart_refcells: HashMap<i64, (i64, i32, i32)>,
    smart_shared: HashMap<i64, (i64, i64)>,
    smart_shared_weak: HashMap<i64, i64>,
    smart_arenas: HashMap<i64, Vec<i64>>,
    mem: HashMap<i64, u8>,
    alloc_sizes: HashMap<i64, usize>,
    next_addr: i64,
    addr_cells: HashMap<i64, Cell>,
    next_cell_addr: i64,
    pub steps: u64,
    pub max_steps: u64,
    pub step_limit: bool,
    pub ctfe_size_limit: usize,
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
        Value::Token(_) => "<token>".into(),
        Value::Shared(_) => "<shared>".into(),
        Value::Weak(_) => "<weak>".into(),
        Value::CellRef(_) => "<cell>".into(),
        Value::RefCellRef(_) => "<refcell>".into(),
        Value::ArenaRef(_) => "<arena>".into(),
        Value::MapRef(_) => "<map>".into(),
        Value::SetRef(_) => "<set>".into(),
        Value::DequeRef(_) => "<deque>".into(),
        Value::ArrayRef(items) => {
            let xs = items.borrow();
            format!("[{}]", xs.iter().map(display_value).collect::<Vec<_>>().join(" "))
        }
        Value::Simd(_, _) => "<simd>".into(),
        Value::Mutex(_) => "<mutex>".into(),
        Value::RwLock(_) => "<rwlock>".into(),
        Value::Guard(_) => "<guard>".into(),
    }
}

fn value_identity(v: &Value) -> Option<usize> {
    match v {
        Value::Record { fields, .. } => Some(Rc::as_ptr(fields) as usize),
        Value::Choice { fields, .. } => Some(Rc::as_ptr(fields) as usize),
        Value::List(items) => Some(Rc::as_ptr(items) as usize),
        Value::Boxed(inner) => Some(Rc::as_ptr(inner) as usize),
        Value::MapRef(m) => Some(Rc::as_ptr(m) as usize),
        Value::SetRef(s) => Some(Rc::as_ptr(s) as usize),
        Value::ArrayRef(items) => Some(Rc::as_ptr(items) as usize),
        _ => None,
    }
}

fn collect_free_names(exprs: &[Expr], locals: &mut HashSet<String>, out: &mut Vec<String>) {
    for e in exprs {
        match &e.kind {
            ExprKind::Var(name) => {
                if !locals.contains(name) && !out.contains(name) {
                    out.push(name.clone());
                }
            }
            ExprKind::Call(c, args) => {
                collect_free_names(std::slice::from_ref(&**c), locals, out);
                collect_free_names(args, locals, out);
            }
            ExprKind::Let { name, value, .. } => {
                collect_free_names(std::slice::from_ref(&**value), locals, out);
                locals.insert(name.clone());
            }
            ExprKind::Put { object, value, .. } => {
                if !locals.contains(object) && !out.contains(object) {
                    out.push(object.clone());
                }
                collect_free_names(std::slice::from_ref(&**value), locals, out);
            }
            ExprKind::Get { object, .. } => collect_free_names(std::slice::from_ref(&**object), locals, out),
            ExprKind::If { cond, then_branch, else_branch } => {
                collect_free_names(std::slice::from_ref(&**cond), locals, out);
                collect_free_names(std::slice::from_ref(&**then_branch), locals, out);
                collect_free_names(std::slice::from_ref(&**else_branch), locals, out);
            }
            ExprKind::Do(b) | ExprKind::Unsafe(b) | ExprKind::Loop { body: b } => {
                let mut inner = locals.clone();
                collect_free_names(b, &mut inner, out);
            }
            ExprKind::While { cond, body } => {
                collect_free_names(std::slice::from_ref(&**cond), locals, out);
                let mut inner = locals.clone();
                collect_free_names(body, &mut inner, out);
            }
            ExprKind::For { pattern, iter, body } => {
                collect_free_names(std::slice::from_ref(&**iter), locals, out);
                let mut inner = locals.clone();
                let mut names = Vec::new();
                pattern.bound_names(&mut names);
                for n in names {
                    inner.insert(n);
                }
                collect_free_names(body, &mut inner, out);
            }
            ExprKind::Match { scrutinee, arms } => {
                collect_free_names(std::slice::from_ref(&**scrutinee), locals, out);
                for arm in arms {
                    let mut inner = locals.clone();
                    let mut names = Vec::new();
                    arm.pattern.bound_names(&mut names);
                    for n in names {
                        inner.insert(n);
                    }
                    if let Some(g) = &arm.guard {
                        collect_free_names(std::slice::from_ref(g), &mut inner, out);
                    }
                    collect_free_names(&arm.body, &mut inner, out);
                }
            }
            ExprKind::Break(Some(v)) | ExprKind::Return(Some(v)) | ExprKind::Spawn(v)
            | ExprKind::Await(v) | ExprKind::Try(v) => {
                collect_free_names(std::slice::from_ref(&**v), locals, out);
            }
            ExprKind::Break(None) | ExprKind::Return(None) | ExprKind::Continue => {}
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
}

fn deep_clone(v: &Value) -> Value {
    match v {
        Value::Text(_) | Value::Unit | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Char(_) | Value::Range(_, _) => v.clone(),
        Value::Bytes(b) => Value::Bytes(Rc::new(RefCell::new(b.borrow().clone()))),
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
        Value::MapRef(m) => Value::MapRef(Rc::new(RefCell::new(m.borrow().clone_deep()))),
        Value::SetRef(s) => Value::SetRef(Rc::new(RefCell::new(s.borrow().clone_deep()))),
        Value::ArenaRef(a) => Value::ArenaRef(Rc::new(RefCell::new(a.borrow().iter().map(deep_clone).collect()))),
        Value::DequeRef(d) => Value::DequeRef(Rc::new(RefCell::new(d.borrow().iter().map(deep_clone).collect()))),
        Value::ArrayRef(items) => Value::ArrayRef(Rc::new(RefCell::new(items.borrow().iter().map(deep_clone).collect()))),
        Value::CellRef(c) => Value::CellRef(Rc::new(RefCell::new(deep_clone(&c.borrow())))),
        Value::RefCellRef(c) => {
            let b = c.borrow();
            Value::RefCellRef(Rc::new(RefCell::new((deep_clone(&b.0), 0, 0))))
        }
        Value::Any { contract, value } => Value::Any { contract: contract.clone(), value: Box::new(deep_clone(value)) },
        other => other.clone(),
    }
}

fn value_size(v: &Value) -> usize {
    let add = |a: usize, b: usize| a.saturating_add(b);
    match v {
        Value::Text(s) => add(1, s.len()),
        Value::Bytes(b) => add(1, b.borrow().len()),
        Value::Record { fields, .. } => fields
            .borrow()
            .iter()
            .fold(1usize, |acc, (_, v)| add(acc, value_size(v))),
        Value::Choice { fields, .. } => fields
            .iter()
            .fold(1usize, |acc, (_, v)| add(acc, value_size(v))),
        Value::List(items) => items
            .borrow()
            .iter()
            .fold(1usize, |acc, v| add(acc, value_size(v))),
        Value::Boxed(inner) => add(1, value_size(&inner.borrow())),
        Value::ArrayRef(items) => items
            .borrow()
            .iter()
            .fold(1usize, |acc, v| add(acc, value_size(v))),
        Value::ArenaRef(items) => items
            .borrow()
            .iter()
            .fold(1usize, |acc, v| add(acc, value_size(v))),
        Value::DequeRef(items) => items
            .borrow()
            .iter()
            .fold(1usize, |acc, v| add(acc, value_size(v))),
        Value::MapRef(m) => m
            .borrow()
            .entries
            .iter()
            .flatten()
            .fold(1usize, |acc, e| add(add(acc, value_size(&e.key)), value_size(&e.value))),
        Value::SetRef(s) => s
            .borrow()
            .map
            .entries
            .iter()
            .flatten()
            .fold(1usize, |acc, e| add(acc, value_size(&e.key))),
        Value::Any { value, .. } => add(1, value_size(value)),
        _ => 1,
    }
}

fn deep_clone_static(v: &Value) -> Value {
    match v {
        Value::CellRef(c) => Value::CellRef(c.clone()),
        Value::RefCellRef(c) => Value::RefCellRef(c.clone()),
        Value::Record { canon, fields } => Value::Record {
            canon: canon.clone(),
            fields: Rc::new(RefCell::new(
                fields
                    .borrow()
                    .iter()
                    .map(|(n, v)| (n.clone(), deep_clone_static(v)))
                    .collect(),
            )),
        },
        Value::Choice { canon, case, tag, fields } => Value::Choice {
            canon: canon.clone(),
            case: case.clone(),
            tag: *tag,
            fields: Rc::new(fields.iter().map(|(n, v)| (n.clone(), deep_clone_static(v))).collect()),
        },
        Value::List(items) => Value::List(Rc::new(RefCell::new(
            items.borrow().iter().map(deep_clone_static).collect(),
        ))),
        Value::Boxed(v) => Value::Boxed(Rc::new(RefCell::new(deep_clone_static(&v.borrow())))),
        Value::MapRef(m) => Value::MapRef(Rc::new(RefCell::new(m.borrow().clone_deep()))),
        Value::SetRef(s) => Value::SetRef(Rc::new(RefCell::new(s.borrow().clone_deep()))),
        Value::ArenaRef(a) => Value::ArenaRef(Rc::new(RefCell::new(
            a.borrow().iter().map(deep_clone_static).collect(),
        ))),
        Value::DequeRef(d) => Value::DequeRef(Rc::new(RefCell::new(
            d.borrow().iter().map(deep_clone_static).collect(),
        ))),
        Value::ArrayRef(items) => Value::ArrayRef(Rc::new(RefCell::new(
            items.borrow().iter().map(deep_clone_static).collect(),
        ))),
        Value::Any { contract, value } => Value::Any {
            contract: contract.clone(),
            value: Box::new(deep_clone_static(value)),
        },
        other => other.clone(),
    }
}

fn int_width_min(w: IntWidth) -> i128 {
    if w.signed() {
        -(1i128 << (w.bits() - 1))
    } else {
        0
    }
}

fn int_width_max(w: IntWidth) -> i128 {
    if w.signed() {
        (1i128 << (w.bits() - 1)) - 1
    } else {
        (1i128 << w.bits()) - 1
    }
}

fn int_width_fits(v: i128, w: IntWidth) -> bool {
    v >= int_width_min(w) && v <= int_width_max(w)
}

fn int_width_value(raw: i64, w: IntWidth) -> i128 {
    let bits = w.bits();
    let mask: u64 = if bits == 64 { u64::MAX } else { (1u64 << bits) - 1 };
    let low = (raw as u64) & mask;
    if w.signed() {
        if bits == 64 {
            raw as i128
        } else {
            let sign = 1u64 << (bits - 1);
            if low & sign != 0 {
                (low as i128) - (1i128 << bits)
            } else {
                low as i128
            }
        }
    } else {
        low as i128
    }
}

fn int_width_store(v: i128, w: IntWidth) -> i64 {
    let _ = w;
    v as i64
}

fn int_width_raw_from(v: i128, w: IntWidth) -> i64 {
    let bits = w.bits();
    let mask: u64 = if bits == 64 { u64::MAX } else { (1u64 << bits) - 1 };
    let raw = ((v as i64) as u64) & mask;
    if w.signed() && bits < 64 && (raw & (1u64 << (bits - 1))) != 0 {
        (raw | !mask) as i64
    } else {
        raw as i64
    }
}

fn conv_target_width(name: &str) -> Option<IntWidth> {
    Some(match name {
        "to-i8" => IntWidth::I8,
        "to-i16" => IntWidth::I16,
        "to-i32" => IntWidth::I32,
        "to-i64" => IntWidth::I64,
        "to-isize" => IntWidth::Isize,
        "to-u8" => IntWidth::U8,
        "to-u16" => IntWidth::U16,
        "to-u32" => IntWidth::U32,
        "to-u64" => IntWidth::U64,
        "to-usize" => IntWidth::Usize,
        _ => return None,
    })
}

fn asm_place_path(e: &Expr) -> Option<(String, Vec<String>)> {
    let mut fields = Vec::new();
    let mut cur = e;
    loop {
        match &cur.kind {
            ExprKind::Var(name) => {
                fields.reverse();
                return Some((name.clone(), fields));
            }
            ExprKind::Get { object, field } => {
                fields.push(field.clone());
                cur = object;
            }
            _ => return None,
        }
    }
}

fn asm_arg_slot_index(tok: &str) -> Option<usize> {
    let rest = tok.strip_prefix('%')?;
    if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
        rest.parse::<usize>().ok()
    } else {
        None
    }
}

fn asm_parse_imm(s: &str) -> Option<i64> {
    let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    let v = if let Some(h) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        i64::from_str_radix(h, 16).ok()?
    } else if let Some(b) = rest.strip_prefix("0b").or_else(|| rest.strip_prefix("0B")) {
        i64::from_str_radix(b, 2).ok()?
    } else if let Some(o) = rest.strip_prefix("0o").or_else(|| rest.strip_prefix("0O")) {
        i64::from_str_radix(o, 8).ok()?
    } else {
        rest.parse::<i64>().ok()?
    };
    Some(if neg { v.wrapping_neg() } else { v })
}

fn asm_arg_value(tok: &str, slots: &[Value]) -> R<Value> {
    if let Some(idx) = asm_arg_slot_index(tok) {
        if idx >= slots.len() {
            return Err(Trap::Panic(format!(
                "asm template references operand %{} but only {} operand(s) are declared",
                idx,
                slots.len()
            )));
        }
        return Ok(slots[idx].clone());
    }
    if let Some(imm) = tok.strip_prefix('$') {
        if let Some(v) = asm_parse_imm(imm) {
            return Ok(Value::Int(v));
        }
        return Err(Trap::Panic(format!(
            "unsupported asm immediate '{}' in the interpreter",
            tok
        )));
    }
    Err(Trap::Panic(format!(
        "unsupported asm operand '{}' in the interpreter (native-only)",
        tok
    )))
}

fn asm_set_arg(tok: &str, val: Value, slots: &mut [Value], info: &AsmInfo) -> R<()> {
    let idx = asm_arg_slot_index(tok).ok_or_else(|| {
        Trap::Panic(format!(
            "asm destination operand '{}' must be a %N operand in the interpreter",
            tok
        ))
    })?;
    if idx >= slots.len() {
        return Err(Trap::Panic(format!(
            "asm template references operand %{} but only {} operand(s) are declared",
            idx,
            slots.len()
        )));
    }
    let kind = info
        .operands
        .iter()
        .find(|op| op.operand_index == idx)
        .map(|op| op.kind);
    if matches!(kind, Some(AsmOperandKind::In)) {
        return Err(Trap::Panic(format!(
            "asm input operand %{} is read-only in the interpreter",
            idx
        )));
    }
    slots[idx] = val;
    Ok(())
}

fn asm_int_value(v: &Value, tok: &str) -> R<i64> {
    match v {
        Value::Int(i) => Ok(*i),
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Char(c) => Ok(*c as u32 as i64),
        other => Err(Trap::Panic(format!(
            "asm instruction expects an integer operand at '{}', found {}",
            tok,
            display_value(other)
        ))),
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
        (Value::ArrayRef(x), Value::ArrayRef(y)) => {
            let a = x.borrow();
            let b = y.borrow();
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(p, q)| val_eq(p, q))
        }
        (Value::Boxed(x), Value::Boxed(y)) => val_eq(&x.borrow(), &y.borrow()),
        (Value::Any { value: x, .. }, y) => val_eq(x, y),
        (x, Value::Any { value: y, .. }) => val_eq(x, y),
        (Value::Range(a1, b1), Value::Range(a2, b2)) => a1 == a2 && b1 == b2,
        (Value::Simd(k1, a), Value::Simd(k2, b)) => {
            k1 == k2 && a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| val_eq(x, y))
        }
        _ => false,
    }
}

fn simd_is_f32(kind: &str) -> bool {
    kind.starts_with("F32")
}

fn simd_float_lane(kind: &str, v: f64) -> f64 {
    if simd_is_f32(kind) {
        (v as f32) as f64
    } else {
        v
    }
}

fn simd_int_lane(kind: &str, v: i128) -> i64 {
    match kind {
        "I32x4" | "I32x8" => (v as i32) as i64,
        "U8x16" | "U8x32" => (v as u8) as i64,
        _ => v as i64,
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
        Value::ArrayRef(_) => "Array",
        Value::Task(_) => "Task",
        Value::Token(_) => "CancellationToken",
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
            subst_stack: Vec::new(),
            drop_frames: Vec::new(),
            pending: Rc::new(RefCell::new(Vec::new())),
            captured_decls: all_captured_decl_ids(prog),
            next_runtime_handle: 1,
            atomics: HashMap::new(),
            cancellations: HashMap::new(),
            chan_ints: HashMap::new(),
            chan_texts: HashMap::new(),
            barriers: HashMap::new(),
            decls_initialized: false,
            root_token: token_new(None),
            current_tokens: Vec::new(),
            async_jobs: HashMap::new(),
            smart_cells: HashMap::new(),
            smart_refcells: HashMap::new(),
            smart_shared: HashMap::new(),
            smart_shared_weak: HashMap::new(),
            smart_arenas: HashMap::new(),
            mem: HashMap::new(),
            alloc_sizes: HashMap::new(),
            next_addr: 0x10000,
            addr_cells: HashMap::new(),
            next_cell_addr: 0x10000000,
            steps: 0,
            max_steps: u64::MAX,
            step_limit: false,
            ctfe_size_limit: 0,
        }
    }

    fn tick(&mut self) -> R<()> {
        self.drain_pending()?;
        self.steps += 1;
        if self.step_limit && self.steps > self.max_steps {
            return Err(Trap::Panic("evaluation exceeded step limit".into()));
        }
        Ok(())
    }

    fn ctfe_check_size(&self, n: usize) -> R<()> {
        if self.ctfe_size_limit > 0 && n > self.ctfe_size_limit {
            return Err(Trap::Panic(format!(
                "compile-time value size limit exceeded ({} > {})",
                n, self.ctfe_size_limit
            )));
        }
        Ok(())
    }

    fn drain_pending(&mut self) -> R<()> {
        loop {
            let items: Vec<(Value, Ty)> = {
                let mut q = self.pending.borrow_mut();
                if q.is_empty() {
                    break;
                }
                std::mem::take(&mut *q)
            };
            let mut seen = HashSet::new();
            for (val, ty) in items.into_iter().rev() {
                self.release_value(&val, &ty, None, &mut seen)?;
            }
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
            Ty::Named(canon, args) if canon == "Prelude.Box" || canon == "Prelude.List" || canon == "Prelude.Array" => {
                args.first().map(|t| self.ty_needs_release_rec(t, seen)).unwrap_or(false)
            }
            Ty::Named(canon, args) if canon == "Prelude.Map" => {
                args.first().map(|t| self.ty_needs_release_rec(t, seen)).unwrap_or(false)
                    || args.get(1).map(|t| self.ty_needs_release_rec(t, seen)).unwrap_or(false)
            }
            Ty::Named(canon, args) if canon == "Prelude.Set" => {
                args.first().map(|t| self.ty_needs_release_rec(t, seen)).unwrap_or(false)
            }
            Ty::Named(canon, _) if matches!(canon.as_str(), "Prelude.MutexGuard" | "Prelude.RwLockReadGuard" | "Prelude.RwLockWriteGuard") => true,
            Ty::Named(canon, args) if canon == "Prelude.Mutex" || canon == "Prelude.RwLock" => {
                args.first().map(|t| self.ty_needs_release_rec(t, seen)).unwrap_or(false)
            }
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
            Ty::Named(c, _) if is_simd_canon(c) => true,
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
        env.set_shared_dead(&cell, true);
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
        if matches!(canon.as_str(), "Prelude.MutexGuard" | "Prelude.RwLockReadGuard" | "Prelude.RwLockWriteGuard") {
            if let Value::Guard(g) = val {
                g.borrow_mut().release();
            }
            return Ok(());
        }
        if canon == "Prelude.Mutex" {
            if let Value::Mutex(m) = val {
                let elem_ty = args.first().cloned().unwrap_or(Ty::Error);
                if self.ty_needs_release(&elem_ty) {
                    let inner = m.borrow().value.clone();
                    self.release_value(&inner, &elem_ty, None, seen)?;
                }
            }
            return Ok(());
        }
        if canon == "Prelude.RwLock" {
            if let Value::RwLock(r) = val {
                let elem_ty = args.first().cloned().unwrap_or(Ty::Error);
                if self.ty_needs_release(&elem_ty) {
                    let inner = r.borrow().value.clone();
                    self.release_value(&inner, &elem_ty, None, seen)?;
                }
            }
            return Ok(());
        }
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
        if canon == "Prelude.Map" {
            if let Value::MapRef(m) = val {
                let key_ty = args.first().cloned().unwrap_or(Ty::Error);
                let val_ty = args.get(1).cloned().unwrap_or(Ty::Error);
                let entries = {
                    let data = m.borrow();
                    let mut out = Vec::with_capacity(data.len);
                    let mut cur = data.head;
                    while let Some(idx) = cur {
                        let ent = data.entries[idx].as_ref().unwrap();
                        out.push((ent.key.clone(), ent.value.clone()));
                        cur = ent.next_order;
                    }
                    out
                };
                for (key, value) in entries {
                    if self.ty_needs_release(&key_ty) {
                        self.release_value(&key, &key_ty, None, seen)?;
                    }
                    if self.ty_needs_release(&val_ty) {
                        self.release_value(&value, &val_ty, None, seen)?;
                    }
                }
            }
            return Ok(());
        }
        if canon == "Prelude.Set" {
            if let Value::SetRef(s) = val {
                let elem_ty = args.first().cloned().unwrap_or(Ty::Error);
                let elems = {
                    let data = s.borrow();
                    let mut out = Vec::with_capacity(data.len());
                    let mut cur = data.map.head;
                    while let Some(idx) = cur {
                        let ent = data.map.entries[idx].as_ref().unwrap();
                        out.push(ent.key.clone());
                        cur = ent.next_order;
                    }
                    out
                };
                for elem in elems {
                    if self.ty_needs_release(&elem_ty) {
                        self.release_value(&elem, &elem_ty, None, seen)?;
                    }
                }
            }
            return Ok(());
        }
        if canon == "Prelude.Array" {
            if let Value::ArrayRef(items) = val {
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
            Value::ArrayRef(_) => Some(Ty::Named("Prelude.Array".into(), vec![Ty::Unit, array_len_ty(0)])),
            _ => None,
        }
    }

    fn finish_drop_frame(&mut self, res: R<Value>) -> R<Value> {
        let entries = self.drop_frames.pop().unwrap_or_default();
        if matches!(res, Err(Trap::Panic(_))) {
            return res;
        }
        let cleanup = self.run_drop_frame(entries);
        if cleanup.is_ok() {
            if let Err(e) = self.drain_pending() {
                return Err(e);
            }
        }
        match (res, cleanup) {
            (Ok(v), Ok(())) => Ok(v),
            (Ok(_), Err(e)) => Err(e),
            (Err(e), _) => Err(e),
        }
    }

    fn init_decls(&mut self) -> Result<(), String> {
        if self.decls_initialized {
            return Ok(());
        }
        self.decls_initialized = true;
        for (canon, is_static) in self.prog.decl_eval_order.clone() {
            let ci = if is_static {
                self.prog.statics.get(&canon).cloned()
            } else {
                self.prog.consts.get(&canon).cloned()
            };
            let ci = match ci {
                Some(c) => c,
                None => continue,
            };
            let env = Env::root(self.pending.clone());
            self.ret_stack.push(Ty::Unit);
            let res = self.eval_expr(&ci.value, &env);
            drop(env);
            self.ret_stack.pop();
            let value = match res {
                Ok(v) => v,
                Err(Trap::Panic(m)) => return Err(format!("panic: {}", m)),
                Err(_) => return Err("invalid control flow in static/const initializer".into()),
            };
            if let Err(e) = self.drain_pending() {
                return Err(match e {
                    Trap::Panic(m) => format!("panic: {}", m),
                    _ => "release failed during static/const initialization".into(),
                });
            }
            if is_static {
                self.statics.insert(canon, value);
            } else {
                self.consts.insert(canon, value);
            }
        }
        Ok(())
    }

    fn shutdown_statics(&mut self) -> Result<(), String> {
        let order = self.prog.static_init_order.clone();
        for canon in order.iter().rev() {
            let ci = match self.prog.statics.get(canon).cloned() {
                Some(c) => c,
                None => continue,
            };
            if let Some(v) = self.statics.remove(canon) {
                let mut seen = HashSet::new();
                if let Err(e) = self.release_value(&v, &ci.ty, None, &mut seen) {
                    return Err(match e {
                        Trap::Panic(m) => format!("panic: {}", m),
                        _ => "static release failed".into(),
                    });
                }
                if let Err(e) = self.drain_pending() {
                    return Err(match e {
                        Trap::Panic(m) => format!("panic: {}", m),
                        _ => "static release failed".into(),
                    });
                }
            }
        }
        self.decls_initialized = false;
        Ok(())
    }

    pub fn run_main(&mut self) -> Result<i32, String> {
        self.init_decls()?;
        let main = match self.prog.main_cane() {
            Some(c) => c.clone(),
            None => return Err("no main cane found".into()),
        };
        let empty = Env::root(self.pending.clone());
        let call = self.call_named(&main.canon, vec![], &empty);
        drop(empty);
        if let Err(e) = self.drain_pending() {
            return Err(match e {
                Trap::Panic(m) => format!("panic: {}", m),
                _ => "release failed".to_string(),
            });
        }
        let code = match call {
            Ok(v) => match &v {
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
            },
            Err(Trap::Panic(msg)) => return Err(format!("panic: {}", msg)),
            Err(_) => return Err("return escaped main".into()),
        };
        self.shutdown_statics()?;
        Ok(code)
    }

    pub fn eval_named_value(&mut self, canon: &str) -> Result<Value, String> {
        self.init_decls()?;
        let empty = Env::root(self.pending.clone());
        self.ret_stack.push(Ty::Unit);
        let res = self.call_named(canon, vec![], &empty);
        drop(empty);
        if let Err(e) = self.drain_pending() {
            return Err(match e {
                Trap::Panic(m) => format!("panic: {}", m),
                _ => "release failed".to_string(),
            });
        }
        self.ret_stack.pop();
        match res {
            Ok(v) => Ok(v),
            Err(Trap::Panic(m)) => Err(format!("panic: {}", m)),
            Err(Trap::Return(v)) => Ok(v),
            Err(_) => Err("break/continue outside loop".into()),
        }
    }

    pub fn run_test(&mut self, test: &TestInfo) -> Result<(), String> {
        self.init_decls()?;
        let env = Env::root(self.pending.clone());
        let saved_ret = self.ret_stack.clone();
        self.ret_stack.push(Ty::Unit);
        let res = self.eval_body(&test.body, &env);
        drop(env);
        if let Err(e) = self.drain_pending() {
            self.ret_stack = saved_ret;
            return Err(match e {
                Trap::Panic(m) => format!("panic: {}", m),
                _ => "release failed".to_string(),
            });
        }
        self.ret_stack = saved_ret;
        let outcome = match res {
            Ok(_) => Ok(()),
            Err(Trap::Panic(m)) => Err(format!("panic: {}", m)),
            Err(Trap::Return(_)) => Ok(()),
            Err(_) => Err("invalid control flow escaped test".into()),
        };
        if outcome.is_ok() {
            self.shutdown_statics()?;
        }
        outcome
    }

    pub fn eval_repl_form(&mut self, expr: &Expr) -> Result<Value, String> {
        let env = Env::root(self.pending.clone());
        self.ret_stack.push(Ty::Unit);
        let r = self.eval_expr(expr, &env);
        drop(env);
        if let Err(e) = self.drain_pending() {
            return Err(match e {
                Trap::Panic(m) => format!("panic: {}", m),
                _ => "release failed".to_string(),
            });
        }
        self.ret_stack.pop();
        match r {
            Ok(v) => Ok(v),
            Err(Trap::Panic(m)) => Err(format!("panic: {}", m)),
            Err(Trap::Return(v)) => Ok(v),
            Err(_) => Err("break/continue outside loop".into()),
        }
    }

    // ------------------------------------------------------------------

    fn apply_subst_stack(&self, mut ty: Ty) -> Ty {
        for m in &self.subst_stack {
            ty = subst_ty(&self.prog.resolve_ty(&ty), m);
        }
        self.prog.resolve_ty(&ty)
    }

    fn resolved_call_subst(&self, call_id: u32) -> HashMap<String, Ty> {
        let mut sub = self.prog.call_substs.get(&call_id).cloned().unwrap_or_default();
        for (_, v) in sub.iter_mut() {
            *v = self.apply_subst_stack(v.clone());
        }
        sub
    }

    fn call_named(&mut self, canon: &str, argvals: Vec<(Value, Option<Cell>)>, caller_env: &Env) -> R<Value> {
        self.call_named_with_subst(canon, argvals, caller_env, HashMap::new())
    }

    fn call_named_with_subst(
        &mut self,
        canon: &str,
        argvals: Vec<(Value, Option<Cell>)>,
        caller_env: &Env,
        subst: HashMap<String, Ty>,
    ) -> R<Value> {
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
        let frame = Env::root(self.pending.clone());
        self.drop_frames.push(Vec::new());
        // Bind params by signature names and modes. For edit params share the caller's cell.
        for (i, p) in info.sig.params.iter().enumerate() {
            let mut val = argvals.get(i).map(|(v, _)| v.clone()).unwrap_or(Value::Unit);
            let resolved_p = subst_ty(&self.prog.resolve_ty(&p.ty), &subst);
            let resolved_p = self.prog.resolve_ty(&resolved_p);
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
                        let ty = subst_ty(&self.prog.resolve_ty(&p.ty), &subst);
                        let ty = self.prog.resolve_ty(&ty);
                        self.push_drop_entry(&cell, &ty);
                    }
                }
            }
        }
        let _ = caller_env;
        let ret_ty = subst_ty(&self.prog.resolve_ty(&info.sig.ret), &subst);
        let ret_ty = self.prog.resolve_ty(&ret_ty);
        self.ret_stack.push(ret_ty);
        self.subst_stack.push(subst);
        let res = self.eval_body(&info.def.body, &frame);
        self.subst_stack.pop();
        self.ret_stack.pop();
        let res = self.finish_drop_frame(res);
        drop(frame);
        let res = match res {
            Ok(v) => self.drain_pending().map(|_| v),
            Err(e) => Err(e),
        };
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
                if !job.done && job.deadline.map(|d| Instant::now() >= d).unwrap_or(false) {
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
                if !job.done {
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
            | "crips_chan_int_new" | "crips_chan_text_new" | "crips_cond_new" => {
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
            | "crips_rwlock_write_unlock" | "crips_cond_wait"
            | "crips_cond_notify" | "crips_cond_notify_all" => Ok(Value::Bool(true)),
            "crips_cond_wait_timeout" => Ok(Value::Bool(false)),
            "crips_barrier_new" => {
                let count = int_arg(0)?.max(1);
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                self.barriers.insert(h, (count, 0));
                Ok(Value::Int(h))
            }
            "crips_barrier_wait" => {
                let h = int_arg(0)?;
                let slot = self.barriers.entry(h).or_insert((1, 0));
                slot.1 += 1;
                if slot.1 >= slot.0 {
                    slot.1 = 0;
                }
                Ok(Value::Bool(true))
            }
            "crips_atomic_load_ex" => {
                let h = int_arg(0)?;
                Ok(Value::Int(*self.atomics.get(&h).unwrap_or(&0)))
            }
            "crips_atomic_store_ex" => {
                let h = int_arg(0)?;
                let v = int_arg(1)?;
                self.atomics.insert(h, v);
                Ok(Value::Bool(true))
            }
            "crips_atomic_add_ex" => {
                let h = int_arg(0)?;
                let v = int_arg(1)?;
                let slot = self.atomics.entry(h).or_insert(0);
                *slot += v;
                Ok(Value::Int(*slot))
            }
            "crips_atomic_cas_ex" => {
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
            "crips_atomic_exchange_ex" => {
                let h = int_arg(0)?;
                let v = int_arg(1)?;
                let slot = self.atomics.entry(h).or_insert(0);
                let old = *slot;
                *slot = v;
                Ok(Value::Int(old))
            }
            "crips_atomic_fence" => Ok(Value::Bool(true)),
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
                let deadline = if name == "crips_async_read_file_timeout" {
                    let timeout_ms = int_arg(1)?;
                    if timeout_ms <= 0 {
                        Some(Instant::now())
                    } else {
                        Instant::now().checked_add(Duration::from_millis(timeout_ms as u64))
                    }
                } else {
                    None
                };
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                self.async_jobs.insert(
                    h,
                    AsyncJobState {
                        op: Some(AsyncFileOp::Read((*path).clone())),
                        deadline,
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
                let deadline = if name == "crips_async_write_file_timeout" {
                    let timeout_ms = int_arg(2)?;
                    if timeout_ms <= 0 {
                        Some(Instant::now())
                    } else {
                        Instant::now().checked_add(Duration::from_millis(timeout_ms as u64))
                    }
                } else {
                    None
                };
                let h = self.next_runtime_handle;
                self.next_runtime_handle += 1;
                self.async_jobs.insert(
                    h,
                    AsyncJobState {
                        op: Some(AsyncFileOp::Write((*path).clone(), (*content).clone())),
                        deadline,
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
            "crips_async_table_capacity" | "crips_async_table_used" => {
                Ok(Value::Int(if self.async_jobs.is_empty() { 0 } else { self.async_jobs.len() as i64 }))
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
        drop(frame);
        let res = match res {
            Ok(v) => self.drain_pending().map(|_| v),
            Err(e) => Err(e),
        };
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
            _ => self.value_ty_of(v).map(|vt| crate::check::match_impl_ty(&ty, &vt, &mut HashMap::new())).unwrap_or_else(|| match &ty {
                Ty::Unit => matches!(v, Value::Unit | Value::Void),
                Ty::Bool => matches!(v, Value::Bool(_)),
                Ty::Char => matches!(v, Value::Char(_)),
                Ty::Int(_) => matches!(v, Value::Int(_)),
                Ty::Float(_) => matches!(v, Value::Float(_)),
                Ty::Text => matches!(v, Value::Text(_)),
                Ty::Bytes => matches!(v, Value::Bytes(_)),
                Ty::View(t) | Ty::Edit(t) => self.value_matches_ty(v, t),
                Ty::Task(_) => matches!(v, Value::Task(_)),
                Ty::Any(_, _) => true,
                Ty::Named(canon, _) => match v {
                    Value::Record { canon: c, .. } => c == canon,
                    Value::Choice { canon: c, .. } => c == canon,
                    Value::List(_) => canon == "Prelude.List",
                    Value::Boxed(_) => canon == "Prelude.Box",
                    Value::ArrayRef(_) => canon == "Prelude.Array",
                    Value::Mutex(_) => canon == "Prelude.Mutex",
                    Value::RwLock(_) => canon == "Prelude.RwLock",
                    Value::Token(_) => canon == "Prelude.CancellationToken",
                    Value::Guard(_) => canon.starts_with("Prelude.") && canon.ends_with("Guard"),
                    _ => {
                        let short = canon.rsplit('.').next().unwrap_or(canon);
                        short == value_type_name(v)
                    }
                },
                _ => false,
            }),
        }
    }

    fn find_error_from_runtime(
        &self,
        err: &Value,
        conv: &TryConversion,
    ) -> Option<(usize, HashMap<String, Ty>)> {
        let target = match self.ret_stack.last().cloned() {
            Some(t) => {
                let t = self.apply_subst_stack(t);
                match t {
                    Ty::Named(n, a) if n == "Prelude.Outcome" && a.len() == 2 => a[1].clone(),
                    _ => self.apply_subst_stack(conv.target.clone()),
                }
            }
            None => self.apply_subst_stack(conv.target.clone()),
        };
        let target = self.prog.resolve_ty(&target);
        let src = self
            .value_ty_of(err)
            .map(|t| self.prog.resolve_ty(&t))
            .unwrap_or_else(|| self.apply_subst_stack(conv.source.clone()));
        let canon = self.prog.contract_by_short.get("Error-From").cloned();
        for (idx, imp) in self.prog.impls.iter().enumerate() {
            if let Some(c) = &canon {
                if imp.contract_canon != *c {
                    continue;
                }
            } else if imp.contract != "Error-From" {
                continue;
            }
            let mut map = HashMap::new();
            if !crate::check::match_impl_ty(&imp.ty, &src, &mut map) {
                continue;
            }
            let target_pat = if let Some(a) = imp.contract_args.first() {
                a.clone()
            } else if let Some(mm) = imp.methods.get("error-from") {
                mm.sig.ret.clone()
            } else {
                continue;
            };
            let rt = self.prog.resolve_ty(&subst_ty(&target_pat, &map));
            let ok = if matches!(target, Ty::Gen(_) | Ty::Error) {
                true
            } else if rt == target {
                true
            } else {
                let mut map2 = map.clone();
                crate::check::match_impl_ty(&target_pat, &target, &mut map2)
                    && {
                        map = map2;
                        true
                    }
            };
            if ok {
                return Some((idx, map));
            }
        }
        None
    }

    fn call_impl_at(
        &mut self,
        idx: usize,
        method: &str,
        argvals: Vec<(Value, Option<Cell>)>,
        subst: &HashMap<String, Ty>,
    ) -> R<Value> {
        let imp = match self.prog.impls.get(idx).cloned() {
            Some(i) => i,
            None => return Err(Trap::Panic(format!("missing implementation index {}", idx))),
        };
        let m = match imp.methods.get(method) {
            Some(m) => m.clone(),
            None => {
                return Err(Trap::Panic(format!(
                    "no implementation method {} for {}",
                    method, imp.key
                )))
            }
        };
        let receiver_val = match &argvals[0].0 {
            Value::Any { value, .. } => (**value).clone(),
            v => v.clone(),
        };
        let receiver_cell = argvals[0].1.clone();
        let mut subst = subst.clone();
        if subst.is_empty() {
            if let Some(cur) = self.subst_stack.last().cloned() {
                subst = cur;
            }
        }
        for (_, v) in subst.iter_mut() {
            *v = self.apply_subst_stack(v.clone());
        }
        self.depth += 1;
        if self.depth > 20000 {
            self.depth -= 1;
            return Err(Trap::Panic("call depth exceeded".into()));
        }
        let frame = Env::root(self.pending.clone());
        self.drop_frames.push(Vec::new());
        for (i, p) in m.sig.params.iter().enumerate() {
            let pty = crate::ty::subst_ty(&self.prog.resolve_ty(&p.ty), &subst);
            if i == 0 {
                if let Some(cell) = &receiver_cell {
                    if p.mode == Mode::View || p.mode == Mode::Edit {
                        frame.declare_cell(&p.name, cell.clone());
                        continue;
                    }
                }
                frame.declare(&p.name, receiver_val.clone());
                if p.mode == Mode::Take {
                    if let Some(cell_r) = frame.lookup(&p.name) {
                        self.push_drop_entry(&cell_r, &pty);
                    }
                }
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
                    self.push_drop_entry(&cell_r, &pty);
                }
            }
        }
        let ret_ty = crate::ty::subst_ty(&self.prog.resolve_ty(&m.sig.ret), &subst);
        self.ret_stack.push(ret_ty);
        self.subst_stack.push(subst);
        let res = self.eval_body(&m.def.body, &frame);
        self.subst_stack.pop();
        self.ret_stack.pop();
        let res = self.finish_drop_frame(res);
        drop(frame);
        let res = match res {
            Ok(v) => self.drain_pending().map(|_| v),
            Err(e) => Err(e),
        };
        self.depth -= 1;
        match res {
            Ok(v) => Ok(v),
            Err(Trap::Return(v)) => Ok(v),
            Err(e) => Err(e),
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
        let mut found: Option<(usize, ImplMethod)> = None;
        for (idx, imp) in self.prog.impls.iter().enumerate() {
            if imp.contract != contract {
                continue;
            }
            if let Some(m) = imp.methods.get(method) {
                if self.value_matches_ty(&receiver_val, &imp.ty) {
                    found = Some((idx, m.clone()));
                    break;
                }
            }
        }
        let (idx, m) = match found {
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
        let _ = &m;
        self.call_impl_at(idx, method, argvals, &HashMap::new())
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
                self.apply_builtin(&name, vals, &[], 0, Some(env))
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
            ExprKind::Let { mutable, name, ty, value } => {
                let declared_any = matches!(ty, Some(TypeExpr::Any(_, _, _)));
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
                        let is_captured = *mutable
                            && self
                                .prog
                                .let_decl_ids
                                .get(&e.id)
                                .map(|id| self.captured_decls.contains(id))
                                .unwrap_or(false);
                        if is_captured {
                            env.track_shared(name, cell, self.prog.resolve_ty(&vt));
                        } else {
                            self.push_drop_entry(&cell, &vt);
                        }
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
                    if let Some(cell) = env.lookup(object) {
                        env.set_shared_dead(&cell, false);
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
                        for (n, v) in binds {
                            child.declare(&n, v);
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
                let items: Vec<Value> = match &it {
                    Value::Range(a, b) => (*a..*b).map(Value::Int).collect(),
                    Value::List(l) => l.borrow().clone(),
                    Value::ArrayRef(a) => a.borrow().clone(),
                    _ => Vec::new(),
                };
                let is_builtin_iter = matches!(it, Value::Range(_, _) | Value::List(_) | Value::ArrayRef(_));
                if !is_builtin_iter {
                    if self.prog.call_impls.get(&e.id).is_none() {
                        return Err(Trap::Panic(format!("for over non-iterable {}", display_value(&it))));
                    }
                    let cell = Rc::new(RefCell::new(it));
                    loop {
                        let cur = cell.borrow().clone();
                        let res = self.call_impl_method("Iterator", "next", vec![(cur, Some(cell.clone()))], false)?;
                        let item = match res {
                            Value::Choice { canon, case, fields, .. } if canon == "Prelude.Maybe" && case == "Some" => {
                                fields.first().map(|(_, v)| v.clone()).unwrap_or(Value::Unit)
                            }
                            Value::Choice { canon, case, .. } if canon == "Prelude.Maybe" && case == "None" => break,
                            other => return Err(Trap::Panic(format!("iterator next returned {}", display_value(&other)))),
                        };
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
                    return Ok(Value::Unit);
                }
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
                let mut locals: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
                let mut free: Vec<String> = Vec::new();
                collect_free_names(body, &mut locals, &mut free);
                Ok(Value::Closure {
                    params: ps,
                    ret: ret_ty,
                    body: body.clone(),
                    env: env.capture(&free),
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
                            if let Some(conv) = self.prog.try_conversions.get(&e.id).cloned() {
                                let (idx, subst) = match conv.impl_idx {
                                    Some(i) => {
                                        let subst = conv
                                            .subst
                                            .iter()
                                            .map(|(k, v)| (k.clone(), self.apply_subst_stack(v.clone())))
                                            .collect::<HashMap<_, _>>();
                                        (Some(i), subst)
                                    }
                                    None => {
                                        match self.find_error_from_runtime(&err, &conv) {
                                            Some((i, m)) => (Some(i), m),
                                            None => (None, HashMap::new()),
                                        }
                                    }
                                };
                                if let Some(idx) = idx {
                                    let imp_ty = self.prog.impls.get(idx).map(|i| i.ty.clone()).unwrap_or(Ty::Error);
                                    let mut subst = subst;
                                    subst.entry("Self".to_string()).or_insert_with(|| self.prog.resolve_ty(&imp_ty));
                                    err = self.call_impl_at(idx, "error-from", vec![(err, None)], &subst)?;
                                } else {
                                    return Err(Trap::Panic("no Error-From implementation at runtime".into()));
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
                let parent = self.current_tokens.last().cloned().unwrap_or_else(|| self.root_token.clone());
                let child_token = token_new(Some(parent));
                self.current_tokens.push(child_token.clone());
                let call_res = self.call_value(v, vec![], env);
                self.current_tokens.pop();
                let result = call_res?;
                let result_ty = match self.prog.expr_type(e.id) {
                    Ty::Task(t) => (*t).clone(),
                    _ => self.value_ty_of(&result).unwrap_or(Ty::Error),
                };
                Ok(Value::Task(Rc::new(RefCell::new(TaskState {
                    result: Some(result),
                    ty: result_ty,
                    token: child_token,
                }))))
            }
            ExprKind::Await(inner) => {
                let v = self.eval_expr(inner, env)?;
                match v {
                    Value::Task(cell) => match cell.borrow_mut().result.take() {
                        Some(v) => Ok(v),
                        None => Err(Trap::Panic("await on a task that was already awaited".into())),
                    },
                    other => Err(Trap::Panic(format!("await on non-Task {}", display_value(&other)))),
                }
            }
        }
    }

    fn eval_count_var(&self, name: &str, args: &[Expr], env: &Env) -> Option<Value> {
        if !matches!(
            name,
            "rc-strong-count" | "arc-strong-count" | "rc-weak-count" | "arc-weak-count"
                | "weak-strong-count" | "weak-weak-count"
        ) {
            return None;
        }
        let a = args.first()?;
        let vname = match &a.kind {
            ExprKind::Var(n) => n,
            _ => return None,
        };
        let cell = env.lookup(vname)?;
        let b = cell.borrow();
        let strong = name.ends_with("strong-count");
        let n = match &*b {
            Value::Shared(rc) => if strong { Rc::strong_count(rc) } else { Rc::weak_count(rc) },
            Value::Weak(w) => if strong { w.strong_count() } else { w.weak_count() },
            _ => 0,
        };
        Some(Value::Int(n as i64))
    }

    fn eval_call(&mut self, call: &Expr, callee: &Expr, args: &[Expr], env: &Env) -> R<Value> {
        // Resolutions stored on the callee node id (Var) or call id (contract calls).
        let callee_res = self.prog.resolved.get(&callee.id).cloned();
        let call_res = self.prog.resolved.get(&call.id).cloned();
        let early_builtin = match &callee_res {
            Some(Resolve::Builtin(n)) => Some(n.clone()),
            _ => match &call_res {
                Some(Resolve::Builtin(n)) => Some(n.clone()),
                _ => None,
            },
        };
        if let Some(n) = early_builtin.as_deref() {
            if n == "asm" {
                return self.eval_asm_call(call, args, env);
            }
            if let Some(v) = self.eval_count_var(n, args, env) {
                return Ok(v);
            }
        }
        if early_builtin.as_deref() == Some("ptr-addr") {
            if let Some(a) = args.first() {
                match &a.kind {
                    ExprKind::Var(name) => {
                        if let Some(cell) = env.lookup(name) {
                            let addr = self.next_cell_addr;
                            self.next_cell_addr += 16;
                            self.addr_cells.insert(addr, cell);
                            return Ok(Value::Int(addr));
                        }
                        return Err(Trap::Panic(format!("ptr-addr: unbound '{}'", name)));
                    }
                    ExprKind::Get { object, field } => {
                        let base = self.eval_expr(object, env)?;
                        if let Value::Record { fields, .. } = base {
                            let fs = fields.borrow();
                            if let Some((_, v)) = fs.iter().find(|(n, _)| n == field) {
                                let addr = self.next_cell_addr;
                                self.next_cell_addr += 16;
                                let cell = Rc::new(RefCell::new(deep_clone(v)));
                                self.addr_cells.insert(addr, cell);
                                return Ok(Value::Int(addr));
                            }
                        }
                        return Err(Trap::Panic("ptr-addr: field not found".into()));
                    }
                    _ => return Err(Trap::Panic("ptr-addr requires a variable or field place".into())),
                }
            }
            return Err(Trap::Panic("ptr-addr expects 1 argument".into()));
        }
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
                "list" | "array" | "Array" => {
                    for a in args {
                        self.mark_moved_expr(a, env);
                    }
                }
                "array-filled" | "array-new" => {
                    if let Some(a) = args.last() {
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
                "set-at!" | "array-set-at!" => {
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
            return self.apply_builtin(name, vals, args, call.id, Some(env));
        }
        if let Some(Resolve::Builtin(name)) = &call_res {
            match name.as_str() {
                "list" | "array" | "Array" => {
                    for a in args {
                        self.mark_moved_expr(a, env);
                    }
                }
                "array-filled" | "array-new" => {
                    if let Some(a) = args.last() {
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
                "set-at!" | "array-set-at!" => {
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
            return self.apply_builtin(name, vals, args, call.id, Some(env));
        }
        if let Some(res) = call_res.clone() {
            match res {
                Resolve::ContractMethod { contract, method, dynamic, .. } => {
                    let modes = self.prog.call_modes.get(&call.id).cloned().unwrap_or_default();
                    let argvals = self.eval_args(args, &modes, env)?;
                    let subst = self.resolved_call_subst(call.id);
                    self.subst_stack.push(subst);
                    let r = self.call_impl_method(&contract, &method, argvals, dynamic);
                    self.subst_stack.pop();
                    return r;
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
        if let Some(Resolve::Cane { canon }) = self.prog.resolved.get(&callee.id).cloned() {
            let modes = self.prog.call_modes.get(&call.id).cloned().unwrap_or_default();
            let argvals = self.eval_args(args, &modes, env)?;
            let subst = self.resolved_call_subst(call.id);
            return self.call_named_with_subst(&canon, argvals, env, subst);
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

    /// Evaluate a top-level const/static initializer during compile-time
    /// validation, storing the result into the evaluator caches so dependent
    /// declarations can reference it.
    pub fn ctfe_eval_decl(&mut self, canon: &str, is_static: bool) -> Result<(), String> {
        let ci = if is_static {
            self.prog.statics.get(canon)
        } else {
            self.prog.consts.get(canon)
        }
        .cloned()
        .ok_or_else(|| format!("unknown declaration {}", canon))?;
        let env = Env::root(self.pending.clone());
        self.ret_stack.push(Ty::Unit);
        let res = self.eval_expr(&ci.value, &env);
        drop(env);
        let drained = self.drain_pending();
        self.ret_stack.pop();
        if let Err(e) = drained {
            return Err(match e {
                Trap::Panic(m) => format!("panic: {}", m),
                _ => "release failed during compile-time evaluation".to_string(),
            });
        }
        match res {
            Ok(v) => {
                let sz = value_size(&v);
                if self.ctfe_size_limit > 0 && sz > self.ctfe_size_limit {
                    return Err(format!(
                        "compile-time value size limit exceeded ({} > {})",
                        sz, self.ctfe_size_limit
                    ));
                }
                if is_static {
                    self.statics.insert(canon.to_string(), v);
                } else {
                    self.consts.insert(canon.to_string(), v);
                }
                Ok(())
            }
            Err(Trap::Panic(m)) => Err(format!("panic: {}", m)),
            Err(Trap::Return(_)) | Err(_) => {
                Err("invalid control flow during compile-time evaluation".to_string())
            }
        }
    }

    fn eval_const(&mut self, canon: &str) -> R<Value> {
        match self.consts.get(canon) {
            Some(v) => Ok(deep_clone_static(v)),
            None => Err(Trap::Panic(format!(
                "const '{}' referenced before initialization",
                canon
            ))),
        }
    }

    fn eval_static(&mut self, canon: &str) -> R<Value> {
        match self.statics.get(canon) {
            Some(v) => Ok(deep_clone_static(v)),
            None => Err(Trap::Panic(format!(
                "static '{}' referenced before initialization",
                canon
            ))),
        }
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
                let lookup = name.rsplit("::").next().unwrap_or(name);
                let cands = self.prog.constructor_candidates(lookup);
                for ci in cands {
                    if let Value::Any { value, .. } = val {
                        return self.match_pattern(pat, value, binds);
                    }
                    let matched = match (val, &ci.case) {
                        (Value::Choice { canon, case, fields, .. }, Some(cname)) => {
                            if canon != &ci.bp_canon || case != cname || fields.len() != subs.len() {
                                false
                            } else {
                                let mut tmp = Vec::new();
                                let mut ok = true;
                                for (sp, (_, fv)) in subs.iter().zip(fields.iter()) {
                                    if !self.match_pattern(sp, fv, &mut tmp) {
                                        ok = false;
                                        break;
                                    }
                                }
                                if ok {
                                    binds.extend(tmp);
                                }
                                ok
                            }
                        }
                        (Value::Record { canon, fields }, None) => {
                            if canon != &ci.bp_canon || fields.borrow().len() != subs.len() {
                                false
                            } else {
                                let fs = fields.borrow();
                                let mut tmp = Vec::new();
                                let mut ok = true;
                                for (sp, (_, fv)) in subs.iter().zip(fs.iter()) {
                                    if !self.match_pattern(sp, fv, &mut tmp) {
                                        ok = false;
                                        break;
                                    }
                                }
                                if ok {
                                    binds.extend(tmp);
                                }
                                ok
                            }
                        }
                        _ => false,
                    };
                    if matched {
                        return true;
                    }
                }
                false
            }
        }
    }

    // ------------------------------------------------------------------
    // Builtins
    // ------------------------------------------------------------------

    fn int_result(&self, call_id: u32, v: i128) -> R<Value> {
        if let Ty::Int(w) = self.prog.expr_type(call_id) {
            if !int_width_fits(v, w) {
                return Err(Trap::Panic("integer overflow".into()));
            }
            return Ok(Value::Int(int_width_store(v, w)));
        }
        Ok(Value::Int(v as i64))
    }

    fn int_operand(&self, val: &Value, w: Option<IntWidth>, what: &str) -> R<i128> {
        let raw = match val {
            Value::Int(i) => *i,
            Value::Char(c) => *c as i64,
            other => {
                return Err(Trap::Panic(format!(
                    "{} expects an integer, got {}",
                    what,
                    display_value(other)
                )))
            }
        };
        Ok(match w {
            Some(width) => int_width_value(raw, width),
            None => raw as i128,
        })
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
            Value::Char(c) => Ok(*c as u32 as f64),
            Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
            other => Err(Trap::Panic(format!("{} expects a number, got {}", what, display_value(other)))),
        }
    }

    fn scalar_to_f64(&self, v: &Value, ty: &Ty) -> f64 {
        match v {
            Value::Int(i) => match self.prog.resolve_ty(ty) {
                Ty::Int(w) => int_width_value(*i, w) as f64,
                _ => *i as f64,
            },
            Value::Float(f) => *f,
            Value::Char(c) => *c as u32 as f64,
            Value::Bool(b) => if *b { 1.0 } else { 0.0 },
            _ => 0.0,
        }
    }

    fn scalar_to_i128(&self, v: &Value, ty: &Ty) -> R<i128> {
        match v {
            Value::Int(i) => match self.prog.resolve_ty(ty) {
                Ty::Int(w) => Ok(int_width_value(*i, w)),
                _ => Ok(*i as i128),
            },
            Value::Char(c) => Ok(*c as u32 as i128),
            Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
            other => Err(Trap::Panic(format!("conversion expects a scalar, got {}", display_value(other)))),
        }
    }

    fn safe_convert(&self, name: &str, v: &Value, src_ty: &Ty) -> R<Value> {
        if name == "to-f64" || name == "to-f32" {
            let x = self.scalar_to_f64(v, src_ty);
            if name == "to-f32" {
                return Ok(Value::Float((x as f32) as f64));
            }
            return Ok(Value::Float(x));
        }
        if name == "to-char" {
            if let Value::Char(c) = v {
                return Ok(Value::Char(*c));
            }
            if matches!(v, Value::Float(_)) {
                return Err(Trap::Panic("float-to-char conversion out of range".into()));
            }
            let x = self.scalar_to_i128(v, src_ty)?;
            if !(0..=0x10FFFF).contains(&x) || (0xD800..=0xDFFF).contains(&x) {
                return Err(Trap::Panic("char conversion out of range".into()));
            }
            return Ok(Value::Char(char::from_u32(x as u32).unwrap()));
        }
        if name == "to-bool" {
            if let Value::Bool(b) = v {
                return Ok(Value::Bool(*b));
            }
            let x = self.scalar_to_i128(v, src_ty)?;
            return match x {
                0 => Ok(Value::Bool(false)),
                1 => Ok(Value::Bool(true)),
                _ => Err(Trap::Panic("bool conversion out of range".into())),
            };
        }
        let tw = conv_target_width(name)
            .ok_or_else(|| Trap::Panic(format!("unknown conversion {}", name)))?;
        if let Value::Float(f) = v {
            let t = f.trunc();
            let bits = tw.bits();
            let ok = if t.is_finite() {
                if tw.signed() {
                    let bound = (1u128 << (bits - 1)) as f64;
                    t >= -bound && t < bound
                } else {
                    let bound = (1u128 << bits) as f64;
                    t >= 0.0 && t < bound
                }
            } else {
                false
            };
            if !ok {
                return Err(Trap::Panic("float-to-integer conversion out of range".into()));
            }
            return Ok(Value::Int(int_width_raw_from(t as i128, tw)));
        }
        if let Value::Char(c) = v {
            if name == "to-char" {
                return Ok(Value::Char(*c));
            }
            let _ = c;
        }
        let x = self.scalar_to_i128(v, src_ty)?;
        Ok(Value::Int(int_width_raw_from(x, tw)))
    }

    fn as_text(&self, v: &Value) -> R<Rc<String>> {
        match v {
            Value::Text(s) => Ok(s.clone()),
            other => Err(Trap::Panic(format!("expected Text, got {}", display_value(other)))),
        }
    }

    fn mem_read_bytes(&self, addr: i64, n: usize) -> Vec<u8> {
        (0..n).map(|i| *self.mem.get(&(addr + i as i64)).unwrap_or(&0)).collect()
    }

    fn mem_write_bytes(&mut self, addr: i64, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            self.mem.insert(addr + i as i64, *b);
        }
    }

    fn scalar_size(&self, ty: &Ty) -> usize {
        let t = self.prog.resolve_ty(ty);
        match t.deref() {
            Ty::Bool => 1,
            Ty::Char => 4,
            Ty::Int(w) => (w.bits() / 8) as usize,
            Ty::Float(FloatWidth::F32) => 4,
            Ty::Float(FloatWidth::F64) => 8,
            Ty::Named(c, _) if c == "Prelude.RawPtr" => 8,
            Ty::Unit => 0,
            _ => 8,
        }
    }

    fn scalar_bytes(&self, ty: &Ty, v: &Value) -> R<Vec<u8>> {
        let t = self.prog.resolve_ty(ty);
        let t = t.deref();
        match t {
            Ty::Bool => match v {
                Value::Bool(b) => Ok(vec![if *b { 1 } else { 0 }]),
                _ => Err(Trap::Panic("pointer write type mismatch (Bool)".into())),
            },
            Ty::Char => match v {
                Value::Char(c) => Ok((*c as u32).to_le_bytes().to_vec()),
                _ => Err(Trap::Panic("pointer write type mismatch (Char)".into())),
            },
            Ty::Int(w) => {
                let bits = w.bits() as usize;
                let n = bits / 8;
                let raw = match v {
                    Value::Int(i) => *i as u64,
                    Value::Bool(b) => if *b { 1 } else { 0 },
                    Value::Char(c) => *c as u64,
                    _ => return Err(Trap::Panic("pointer write expects an integer".into())),
                };
                let bytes = raw.to_le_bytes();
                Ok(bytes[..n].to_vec())
            }
            Ty::Float(FloatWidth::F32) => match v {
                Value::Float(f) => Ok((*f as f32).to_bits().to_le_bytes().to_vec()),
                Value::Int(i) => Ok((*i as f32).to_bits().to_le_bytes().to_vec()),
                _ => Err(Trap::Panic("pointer write expects a float".into())),
            },
            Ty::Float(FloatWidth::F64) => match v {
                Value::Float(f) => Ok(f.to_bits().to_le_bytes().to_vec()),
                Value::Int(i) => Ok((*i as f64).to_bits().to_le_bytes().to_vec()),
                _ => Err(Trap::Panic("pointer write expects a float".into())),
            },
            Ty::Named(c, _) if c == "Prelude.RawPtr" => match v {
                Value::Int(i) => Ok((*i as u64).to_le_bytes().to_vec()),
                _ => Err(Trap::Panic("pointer write expects a RawPtr".into())),
            },
            Ty::Unit => Ok(Vec::new()),
            other => Err(Trap::Panic(format!("pointer access to type {} is not supported in the interpreter", ty_display(other)))),
        }
    }

    fn scalar_from_bytes(&self, ty: &Ty, bytes: &[u8]) -> R<Value> {
        let t = self.prog.resolve_ty(ty);
        let t = t.deref();
        match t {
            Ty::Bool => Ok(Value::Bool(bytes.first().copied().unwrap_or(0) != 0)),
            Ty::Char => {
                let mut b = [0u8; 4];
                for i in 0..4.min(bytes.len()) { b[i] = bytes[i]; }
                Ok(Value::Char(char::from_u32(u32::from_le_bytes(b)).unwrap_or('\0')))
            }
            Ty::Int(w) => {
                let n = (w.bits() / 8) as usize;
                let mut b = [0u8; 8];
                for i in 0..n.min(bytes.len()) { b[i] = bytes[i]; }
                let raw = u64::from_le_bytes(b);
                let val = if w.signed() && n < 8 {
                    let shift = 64 - n * 8;
                    ((raw << shift) as i64) >> shift
                } else {
                    raw as i64
                };
                Ok(Value::Int(val))
            }
            Ty::Float(FloatWidth::F32) => {
                let mut b = [0u8; 4];
                for i in 0..4.min(bytes.len()) { b[i] = bytes[i]; }
                Ok(Value::Float(f32::from_bits(u32::from_le_bytes(b)) as f64))
            }
            Ty::Float(FloatWidth::F64) => {
                let mut b = [0u8; 8];
                for i in 0..8.min(bytes.len()) { b[i] = bytes[i]; }
                Ok(Value::Float(f64::from_bits(u64::from_le_bytes(b))))
            }
            Ty::Named(c, _) if c == "Prelude.RawPtr" => Ok(Value::Int(u64::from_le_bytes({
                let mut b = [0u8; 8];
                for i in 0..8.min(bytes.len()) { b[i] = bytes[i]; }
                b
            }) as i64)),
            Ty::Unit => Ok(Value::Unit),
            other => Err(Trap::Panic(format!("pointer read of type {} is not supported in the interpreter", ty_display(other)))),
        }
    }

    fn eval_asm_call(&mut self, call: &Expr, args: &[Expr], env: &Env) -> R<Value> {
        let info = match self.prog.asm_calls.get(&call.id).cloned() {
            Some(info) => info,
            None => {
                let t = match args.first().map(|a| &a.kind) {
                    Some(ExprKind::Text(s)) => s.clone(),
                    _ => String::new(),
                };
                return self.eval_asm_legacy(&t);
            }
        };
        let mut slots: Vec<Value> = vec![Value::Int(0); info.num_operands];
        for op in &info.operands {
            match op.kind {
                AsmOperandKind::In => {
                    let v = self.eval_expr(&op.expr, env)?;
                    slots[op.operand_index] = v;
                }
                AsmOperandKind::Out | AsmOperandKind::InOut => {
                    let v = self.read_asm_place(&op.expr, env)?;
                    slots[op.operand_index] = v;
                }
            }
        }
        let statements: Vec<String> = info
            .template
            .split(|c: char| c == ';' || c == '\n')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        for stmt in &statements {
            self.exec_asm_statement(stmt, &mut slots, &info)?;
        }
        for op in &info.operands {
            if matches!(op.kind, AsmOperandKind::Out | AsmOperandKind::InOut) {
                let v = slots[op.operand_index].clone();
                self.write_asm_place(&op.expr, v, env)?;
            }
        }
        Ok(Value::Unit)
    }

    fn eval_asm_legacy(&self, template: &str) -> R<Value> {
        let t = template.trim();
        if t.is_empty()
            || t == "nop"
            || t.split(|c: char| c == ';' || c.is_whitespace())
                .all(|x| x.is_empty() || x == "nop")
        {
            Ok(Value::Unit)
        } else {
            Err(Trap::Panic("inline assembly is native-only".into()))
        }
    }

    fn read_asm_place(&mut self, expr: &Expr, env: &Env) -> R<Value> {
        let (name, path) = asm_place_path(expr)
            .ok_or_else(|| Trap::Panic("asm output operand must be a place".into()))?;
        let cell = env
            .lookup(&name)
            .ok_or_else(|| Trap::Panic(format!("unbound variable '{}'", name)))?;
        let mut cur = cell.borrow().clone();
        for field in &path {
            cur = match &cur {
                Value::Record { fields, .. } => {
                    let fs = fields.borrow();
                    fs.iter()
                        .find(|(n, _)| n == field)
                        .map(|(_, v)| v.clone())
                        .ok_or_else(|| Trap::Panic(format!("no field '{}' on '{}'", field, name)))?
                }
                Value::Any { value, .. } => match &**value {
                    Value::Record { fields, .. } => {
                        let fs = fields.borrow();
                        fs.iter()
                            .find(|(n, _)| n == field)
                            .map(|(_, v)| v.clone())
                            .ok_or_else(|| Trap::Panic(format!("no field '{}' on '{}'", field, name)))?
                    }
                    _ => return Err(Trap::Panic(format!("'{}' has no field '{}'", name, field))),
                },
                _ => return Err(Trap::Panic(format!("'{}' has no field '{}'", name, field))),
            };
        }
        Ok(cur)
    }

    fn write_asm_place(&mut self, expr: &Expr, value: Value, env: &Env) -> R<()> {
        let (name, path) = asm_place_path(expr)
            .ok_or_else(|| Trap::Panic("asm output operand must be a place".into()))?;
        let cell = env
            .lookup(&name)
            .ok_or_else(|| Trap::Panic(format!("unbound variable '{}'", name)))?;
        if path.is_empty() {
            *cell.borrow_mut() = value;
            return Ok(());
        }
        let root = cell.borrow().clone();
        fn set_path(v: &Value, path: &[String], value: Value, root: &str) -> Result<(), String> {
            match v {
                Value::Record { fields, .. } => {
                    let mut fs = fields.borrow_mut();
                    let slot = fs
                        .iter_mut()
                        .find(|(n, _)| n == &path[0])
                        .ok_or_else(|| format!("no field '{}' on '{}'", path[0], root))?;
                    if path.len() == 1 {
                        slot.1 = value;
                        Ok(())
                    } else {
                        set_path(&slot.1, &path[1..], value, root)
                    }
                }
                Value::Any { value: inner, .. } => set_path(inner, path, value, root),
                _ => Err(format!("'{}' has no field '{}'", root, path[0])),
            }
        }
        set_path(&root, &path, value, &name).map_err(Trap::Panic)
    }

    fn exec_asm_statement(&mut self, stmt: &str, slots: &mut [Value], info: &AsmInfo) -> R<()> {
        let tokens: Vec<&str> = stmt
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return Ok(());
        }
        let mn = tokens[0].to_ascii_lowercase();
        let base = match mn.as_str() {
            "mov" | "movq" | "movl" | "movw" | "movb" => "mov",
            "add" | "addq" | "addl" | "addw" | "addb" => "add",
            "sub" | "subq" | "subl" | "subw" | "subb" => "sub",
            "imul" | "imulq" | "imull" | "imulw" => "imul",
            "xor" | "xorq" | "xorl" | "xorw" | "xorb" => "xor",
            "and" | "andq" | "andl" | "andw" | "andb" => "and",
            "or" | "orq" | "orl" | "orw" | "orb" => "or",
            "shl" | "shlq" | "shll" | "sal" | "salq" | "sall" => "shl",
            "shr" | "shrq" | "shrl" => "shr",
            "inc" | "incq" | "incl" | "incw" | "incb" => "inc",
            "dec" | "decq" | "decl" | "decw" | "decb" => "dec",
            "neg" | "negq" | "negl" | "negw" | "negb" => "neg",
            "nop" => "nop",
            _ => {
                return Err(Trap::Panic(format!(
                    "inline assembly instruction '{}' is not supported by the interpreter (native-only)",
                    tokens[0]
                )))
            }
        };
        let ops = &tokens[1..];
        let need = |n: usize, ops: &[&str]| -> R<()> {
            if ops.len() != n {
                Err(Trap::Panic(format!(
                    "inline assembly '{}' expects {} operand(s) in the interpreter",
                    tokens[0], n
                )))
            } else {
                Ok(())
            }
        };
        match base {
            "nop" => {
                need(0, ops)?;
                Ok(())
            }
            "mov" => {
                need(2, ops)?;
                let src = asm_arg_value(ops[0], slots)?;
                asm_set_arg(ops[1], src, slots, info)
            }
            "add" | "sub" | "imul" | "xor" | "and" | "or" | "shl" | "shr" => {
                need(2, ops)?;
                let src = asm_arg_value(ops[0], slots)?;
                let dst = asm_arg_value(ops[1], slots)?;
                let a = asm_int_value(&dst, ops[1])?;
                let b = asm_int_value(&src, ops[0])?;
                let r = match base {
                    "add" => a.wrapping_add(b),
                    "sub" => a.wrapping_sub(b),
                    "imul" => a.wrapping_mul(b),
                    "xor" => a ^ b,
                    "and" => a & b,
                    "or" => a | b,
                    "shl" => a.wrapping_shl(b as u32),
                    "shr" => ((a as u64).wrapping_shr(b as u32)) as i64,
                    _ => unreachable!(),
                };
                asm_set_arg(ops[1], Value::Int(r), slots, info)
            }
            "inc" | "dec" | "neg" => {
                need(1, ops)?;
                let dst = asm_arg_value(ops[0], slots)?;
                let a = asm_int_value(&dst, ops[0])?;
                let r = match base {
                    "inc" => a.wrapping_add(1),
                    "dec" => a.wrapping_sub(1),
                    "neg" => a.wrapping_neg(),
                    _ => unreachable!(),
                };
                asm_set_arg(ops[0], Value::Int(r), slots, info)
            }
            _ => unreachable!(),
        }
    }

    fn apply_builtin(&mut self, name: &str, vals: Vec<Value>, args: &[Expr], call_id: u32, env: Option<&Env>) -> R<Value> {
        match name {
            "ptr-null" => Ok(Value::Int(0)),
            "ptr-from-int" | "ptr-to-int" | "ptr-cast" => {
                Ok(Value::Int(self.as_int(vals.first().unwrap_or(&Value::Int(0)), name)? as i64))
            }
            "ptr-add" | "ptr-offset" | "ptr-sub" => {
                let base = self.as_int(&vals[0], name)? as i64;
                let off = self.as_int(&vals[1], name)? as i64;
                let r = if name == "ptr-sub" { base.wrapping_sub(off) } else { base.wrapping_add(off) };
                Ok(Value::Int(r))
            }
            "ptr-diff" => {
                let a = self.as_int(&vals[0], "ptr-diff")? as i64;
                let b = self.as_int(&vals[1], "ptr-diff")? as i64;
                Ok(Value::Int(a.wrapping_sub(b)))
            }
            "ptr-eq?" => {
                let a = self.as_int(&vals[0], "ptr-eq?")? as i64;
                let b = self.as_int(&vals[1], "ptr-eq?")? as i64;
                Ok(Value::Bool(a == b))
            }
            "ptr-read" => {
                let addr = self.as_int(&vals[0], "ptr-read")? as i64;
                let ty = self.prog.expr_type(call_id);
                let ty = self.prog.resolve_ty(&ty);
                let n = self.scalar_size(&ty);
                if let Some(cell) = self.addr_cells.get(&addr).cloned() {
                    let cur = cell.borrow().clone();
                    let bytes = self.scalar_bytes(&ty, &cur)?;
                    return self.scalar_from_bytes(&ty, &bytes);
                }
                let bytes = self.mem_read_bytes(addr, n);
                self.scalar_from_bytes(&ty, &bytes)
            }
            "ptr-write!" => {
                let addr = self.as_int(&vals[0], "ptr-write!")? as i64;
                let pty = args.first().map(|a| self.prog.expr_type(a.id)).unwrap_or(Ty::Error);
                let inner = crate::check::raw_ptr_inner(&pty).unwrap_or(Ty::Error);
                let bytes = self.scalar_bytes(&inner, &vals[1])?;
                if let Some(cell) = self.addr_cells.get(&addr).cloned() {
                    let v = self.scalar_from_bytes(&inner, &bytes)?;
                    *cell.borrow_mut() = v;
                    return Ok(Value::Unit);
                }
                self.mem_write_bytes(addr, &bytes);
                Ok(Value::Unit)
            }
            "ptr-copy!" => {
                let dst = self.as_int(&vals[0], "ptr-copy!")? as i64;
                let src = self.as_int(&vals[1], "ptr-copy!")? as i64;
                let n = self.as_int(&vals[2], "ptr-copy!")?.max(0) as usize;
                let bytes = self.mem_read_bytes(src, n);
                self.mem_write_bytes(dst, &bytes);
                Ok(Value::Unit)
            }
            "alloc" => {
                let n = self.as_int(&vals[0], name)?.max(0) as usize;
                let addr = self.next_addr;
                self.next_addr = (addr + n as i64 + 15) & !15;
                self.alloc_sizes.insert(addr, n);
                for i in 0..n { self.mem.insert(addr + i as i64, 0); }
                Ok(Value::Int(addr))
            }
            "dealloc" => {
                let addr = self.as_int(&vals[0], name)? as i64;
                if let Some(n) = self.alloc_sizes.remove(&addr) {
                    for i in 0..n { self.mem.remove(&(addr + i as i64)); }
                }
                Ok(Value::Unit)
            }
            "realloc" => {
                let addr = self.as_int(&vals[0], name)? as i64;
                let n = self.as_int(&vals[1], name)?.max(0) as usize;
                let old = self.alloc_sizes.remove(&addr).unwrap_or(0);
                let bytes = self.mem_read_bytes(addr, old.min(n));
                for i in 0..old { self.mem.remove(&(addr + i as i64)); }
                let new_addr = self.next_addr;
                self.next_addr = (new_addr + n as i64 + 15) & !15;
                self.alloc_sizes.insert(new_addr, n);
                for i in 0..n { self.mem.insert(new_addr + i as i64, 0); }
                self.mem_write_bytes(new_addr, &bytes);
                Ok(Value::Int(new_addr))
            }
            "unchecked-add" | "unchecked-sub" | "unchecked-mul" | "unchecked-div" | "unchecked-rem" => {
                if vals.iter().any(|v| matches!(v, Value::Float(_))) {
                    let a = self.as_float(&vals[0], name)?;
                    let b = self.as_float(&vals[1], name)?;
                    let r = match name {
                        "unchecked-add" => a + b,
                        "unchecked-sub" => a - b,
                        "unchecked-mul" => a * b,
                        "unchecked-div" => a / b,
                        _ => a % b,
                    };
                    return Ok(Value::Float(r));
                }
                let a = self.as_int(&vals[0], name)?;
                let b = self.as_int(&vals[1], name)?;
                let r = match name {
                    "unchecked-add" => a.wrapping_add(b),
                    "unchecked-sub" => a.wrapping_sub(b),
                    "unchecked-mul" => a.wrapping_mul(b),
                    "unchecked-div" => if b == 0 { 0 } else { a.wrapping_div(b) },
                    _ => if b == 0 { 0 } else { a.wrapping_rem(b) },
                };
                Ok(Value::Int(r as i64))
            }
            "unchecked-neg" => match vals.first() {
                Some(Value::Float(f)) => Ok(Value::Float(-f)),
                _ => Ok(Value::Int(-self.as_int(&vals[0], "unchecked-neg")? as i64)),
            },
            "unchecked-at" => {
                let idx = self.as_int(&vals[1], "unchecked-at")? as i64;
                match &vals[0] {
                    Value::List(l) => {
                        let xs = l.borrow();
                        if idx < 0 || idx as usize >= xs.len() {
                            return Ok(Value::Unit);
                        }
                        Ok(deep_clone(&xs[idx as usize]))
                    }
                    Value::ArrayRef(a) => {
                        let xs = a.borrow();
                        if idx < 0 || idx as usize >= xs.len() {
                            return Ok(Value::Unit);
                        }
                        Ok(deep_clone(&xs[idx as usize]))
                    }
                    Value::Bytes(b) => {
                        let bs = b.borrow();
                        if idx < 0 || idx as usize >= bs.len() { return Ok(Value::Int(0)); }
                        Ok(Value::Int(bs[idx as usize] as i64))
                    }
                    Value::Text(s) => {
                        let ch = s.chars().nth(idx.max(0) as usize).unwrap_or('\0');
                        Ok(Value::Char(ch))
                    }
                    other => Err(Trap::Panic(format!("unchecked-at on {}", display_value(other)))),
                }
            }
            "unchecked-set-at!" => {
                let idx = self.as_int(&vals[1], "unchecked-set-at!")? as i64;
                match &vals[0] {
                    Value::List(l) => {
                        let mut xs = l.borrow_mut();
                        if idx >= 0 && (idx as usize) < xs.len() {
                            xs[idx as usize] = vals[2].clone();
                        }
                        Ok(Value::Unit)
                    }
                    Value::ArrayRef(a) => {
                        let old = if idx >= 0 {
                            a.borrow().get(idx as usize).cloned()
                        } else {
                            None
                        };
                        if let Some(o) = old {
                            self.release_old_value(&o);
                        }
                        let mut xs = a.borrow_mut();
                        if idx >= 0 && (idx as usize) < xs.len() {
                            xs[idx as usize] = vals[2].clone();
                        }
                        Ok(Value::Unit)
                    }
                    Value::Bytes(b) => {
                        let mut bs = b.borrow_mut();
                        if idx >= 0 && (idx as usize) < bs.len() {
                            let byte = self.as_int(&vals[2], "unchecked-set-at!")?;
                            bs[idx as usize] = (byte & 0xff) as u8;
                        }
                        Ok(Value::Unit)
                    }
                    other => Err(Trap::Panic(format!("unchecked-set-at! on {}", display_value(other)))),
                }
            }
            "unchecked-i8" | "unchecked-i16" | "unchecked-i32" | "unchecked-i64" | "unchecked-u8"
            | "unchecked-u16" | "unchecked-u32" | "unchecked-u64" | "unchecked-isize" | "unchecked-usize"
            | "unchecked-f32" | "unchecked-f64" | "unchecked-char" | "unchecked-bool" => {
                let v = vals.first().cloned().unwrap_or(Value::Unit);
                match name {
                    "unchecked-f32" | "unchecked-f64" => match v {
                        Value::Float(f) => Ok(Value::Float(f)),
                        Value::Int(i) => Ok(Value::Float(i as f64)),
                        Value::Char(c) => Ok(Value::Float(c as u32 as f64)),
                        Value::Bool(b) => Ok(Value::Float(if b { 1.0 } else { 0.0 })),
                        _ => Err(Trap::Panic(format!("{} expects a scalar", name))),
                    },
                    "unchecked-bool" => match v {
                        Value::Bool(b) => Ok(Value::Bool(b)),
                        Value::Int(i) => Ok(Value::Bool(i != 0)),
                        Value::Float(f) => Ok(Value::Bool(f != 0.0)),
                        Value::Char(c) => Ok(Value::Bool(c != '\0')),
                        _ => Ok(Value::Bool(true)),
                    },
                    "unchecked-char" => match v {
                        Value::Char(c) => Ok(Value::Char(c)),
                        Value::Int(i) => Ok(Value::Char(char::from_u32((i as u64 & 0x10ffff) as u32).unwrap_or('\0'))),
                        _ => Err(Trap::Panic(format!("{} expects a scalar", name))),
                    },
                    _ => {
                        let raw: i128 = match v {
                            Value::Int(i) => i as i128,
                            Value::Float(f) => f as i128,
                            Value::Char(c) => c as u32 as i128,
                            Value::Bool(b) => if b { 1 } else { 0 },
                            _ => 0,
                        };
                        let bits = match name {
                            "unchecked-i8" | "unchecked-u8" => 8,
                            "unchecked-i16" | "unchecked-u16" => 16,
                            "unchecked-i32" | "unchecked-u32" => 32,
                            _ => 64,
                        };
                        let mask = if bits == 64 { u64::MAX } else { (1u64 << bits) - 1 };
                        let mut val = (raw as i64 as u64) & mask;
                        let signed = matches!(name, "unchecked-i8" | "unchecked-i16" | "unchecked-i32" | "unchecked-i64" | "unchecked-isize");
                        if signed && bits < 64 {
                            let sign = 1u64 << (bits - 1);
                            if val & sign != 0 {
                                val |= !mask;
                            }
                        }
                        Ok(Value::Int(val as i64))
                    }
                }
            }
            "asm" => {
                let t = vals.first().map(display_value).unwrap_or_default();
                let t = t.trim();
                if t.is_empty() || t == "nop" || t.split(|c: char| c == ';' || c.is_whitespace()).all(|x| x.is_empty() || x == "nop") {
                    Ok(Value::Unit)
                } else {
                    Err(Trap::Panic("inline assembly is native-only".into()))
                }
            }
            "popcount" | "clz" | "ctz" | "byte-swap" => {
                let x = self.as_int(&vals[0], name)? as u64;
                let r = match name {
                    "popcount" => x.count_ones() as u64,
                    "clz" => x.leading_zeros() as u64,
                    "ctz" => x.trailing_zeros() as u64,
                    _ => x.swap_bytes(),
                };
                Ok(Value::Int(r as i64))
            }
            "fence" => Ok(Value::Unit),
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
                            "/" => acc / x,
                            _ => return Err(Trap::Panic("% requires integers".into())),
                        };
                    }
                    return Ok(Value::Float(acc));
                }
                let w = match self.prog.expr_type(call_id) {
                    Ty::Int(w) => Some(w),
                    _ => None,
                };
                let mut acc = self.int_operand(&vals[0], w, name)?;
                if vals.len() == 1 && name == "-" {
                    let neg = -acc;
                    if let Some(width) = w {
                        if !int_width_fits(neg, width) {
                            return Err(Trap::Panic("integer overflow".into()));
                        }
                        return Ok(Value::Int(int_width_store(neg, width)));
                    }
                    return self.int_result(call_id, neg);
                }
                for v in &vals[1..] {
                    let x = self.int_operand(v, w, name)?;
                    let min_signed = w.filter(|width| width.signed()).map(int_width_min);
                    acc = match name {
                        "+" => acc
                            .checked_add(x)
                            .ok_or_else(|| Trap::Panic("integer overflow".into()))?,
                        "-" => acc
                            .checked_sub(x)
                            .ok_or_else(|| Trap::Panic("integer overflow".into()))?,
                        "*" => acc
                            .checked_mul(x)
                            .ok_or_else(|| Trap::Panic("integer overflow".into()))?,
                        "/" => {
                            if x == 0 {
                                return Err(Trap::Panic("integer division by zero".into()));
                            }
                            if let Some(min) = min_signed {
                                if acc == min && x == -1 {
                                    return Err(Trap::Panic("integer overflow".into()));
                                }
                            }
                            acc / x
                        }
                        "%" => {
                            if x == 0 {
                                return Err(Trap::Panic("integer modulo by zero".into()));
                            }
                            if let Some(min) = min_signed {
                                if acc == min && x == -1 {
                                    0
                                } else {
                                    acc % x
                                }
                            } else {
                                acc % x
                            }
                        }
                        _ => unreachable!(),
                    };
                    if let Some(width) = w {
                        if !int_width_fits(acc, width) {
                            return Err(Trap::Panic("integer overflow".into()));
                        }
                    }
                }
                if let Some(width) = w {
                    Ok(Value::Int(int_width_store(acc, width)))
                } else {
                    Ok(Value::Int(acc as i64))
                }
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
                let ty = self.prog.resolve_ty(&self.prog.expr_type(call_id));
                if matches!(ty, Ty::Float(_)) || matches!(ty, Ty::Error) {
                    let a = self.as_float(&vals[0], name)?;
                    let b = self.as_float(&vals[1], name)?;
                    let r = if name == "min" {
                        if a.is_nan() {
                            if b.is_nan() { a } else { b }
                        } else if b.is_nan() {
                            a
                        } else if a < b { a } else { b }
                    } else {
                        if a.is_nan() {
                            if b.is_nan() { a } else { b }
                        } else if b.is_nan() {
                            a
                        } else if a > b { a } else { b }
                    };
                    Ok(Value::Float(r))
                } else if let Ty::Int(w) = ty {
                    let a = int_width_value(self.as_int(&vals[0], name)? as i64, w);
                    let b = int_width_value(self.as_int(&vals[1], name)? as i64, w);
                    let r = if name == "min" { a.min(b) } else { a.max(b) };
                    Ok(Value::Int(int_width_store(r, w)))
                } else {
                    let a = self.as_int(&vals[0], name)?;
                    let b = self.as_int(&vals[1], name)?;
                    Ok(Value::Int(if name == "min" { a.min(b) } else { a.max(b) } as i64))
                }
            }
            "abs" => {
                let aty = self.prog.resolve_ty(&self.prog.expr_type(call_id));
                match vals.first() {
                    Some(Value::Float(f)) => Ok(Value::Float(f.abs())),
                    Some(Value::Int(i)) => {
                        if let Ty::Int(w) = aty {
                            if !w.signed() {
                                return Ok(Value::Int(*i));
                            }
                            let v = int_width_value(*i, w);
                            if v == int_width_min(w) {
                                return Err(Trap::Panic("integer overflow".into()));
                            }
                            let r = if v < 0 { -v } else { v };
                            Ok(Value::Int(int_width_store(r, w)))
                        } else if *i == i64::MIN {
                            Err(Trap::Panic("integer overflow".into()))
                        } else {
                            Ok(Value::Int(i.wrapping_abs()))
                        }
                    }
                    _ => Err(Trap::Panic("abs expects a number".into())),
                }
            }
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
                self.ctfe_check_size(n)?;
                Ok(Value::Bytes(Rc::new(RefCell::new(vec![0u8; n]))))
            }
            "bytes-filled" => {
                let n = self.as_int(&vals[0], "bytes-filled")? as usize;
                self.ctfe_check_size(n)?;
                let v = self.as_int(&vals[1], "bytes-filled")? as u8;
                Ok(Value::Bytes(Rc::new(RefCell::new(vec![v; n]))))
            }
            "to-i8" | "to-i16" | "to-i32" | "to-i64" | "to-isize" | "to-u8" | "to-u16" | "to-u32"
            | "to-u64" | "to-usize" | "to-f64" | "to-f32" | "to-char" | "to-bool" => {
                let v = vals.first().cloned().unwrap_or(Value::Unit);
                let src_ty = args
                    .first()
                    .map(|a| self.prog.resolve_ty(&self.prog.expr_type(a.id)))
                    .unwrap_or(Ty::Error);
                self.safe_convert(name, &v, &src_ty)
            }
            "&" | "|" | "^" | "<<" | ">>" => {
                if name == "<<" || name == ">>" {
                    let rty = self.prog.resolve_ty(&self.prog.expr_type(call_id));
                    let w = match rty {
                        Ty::Int(w) => w,
                        _ => IntWidth::I64,
                    };
                    let left = vals.first().and_then(|v| match v {
                        Value::Int(i) => Some(*i),
                        Value::Char(c) => Some(*c as i64),
                        _ => None,
                    }).ok_or_else(|| Trap::Panic(format!("{} expects an integer", name)))?;
                    let count = self.as_int(&vals[1], name)?;
                    if count < 0 || count >= w.bits() as i128 {
                        return Err(Trap::Panic("shift count out of range".into()));
                    }
                    let bits = w.bits();
                    let mask: u64 = if bits == 64 { u64::MAX } else { (1u64 << bits) - 1 };
                    let count = count as u32;
                    let res = if name == "<<" {
                        let u = ((left as u64) & mask) << count;
                        let u = u & mask;
                        if w.signed() {
                            let mut r = u;
                            if bits < 64 && (r & (1u64 << (bits - 1))) != 0 {
                                r |= !mask;
                            }
                            r as i64
                        } else {
                            u as i64
                        }
                    } else if w.signed() {
                        let signed = int_width_value(left, w);
                        int_width_store(signed >> count, w)
                    } else {
                        (((left as u64) & mask) >> count) as i64
                    };
                    return Ok(Value::Int(res));
                }
                let a = self.as_int(&vals[0], name)?;
                let b = self.as_int(&vals[1], name)?;
                let r = match name {
                    "&" => a & b,
                    "|" => a | b,
                    "^" => a ^ b,
                    _ => unreachable!(),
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
                Some(Value::ArrayRef(a)) => Ok(Value::Int(a.borrow().len() as i64)),
                Some(Value::Text(s)) => Ok(Value::Int(s.chars().count() as i64)),
                Some(Value::Bytes(b)) => Ok(Value::Int(b.borrow().len() as i64)),
                other => Err(Trap::Panic(format!("len on {}", other.map(display_value).unwrap_or_default()))),
            },
            "empty?" => match vals.first() {
                Some(Value::List(l)) => Ok(Value::Bool(l.borrow().is_empty())),
                Some(Value::ArrayRef(a)) => Ok(Value::Bool(a.borrow().is_empty())),
                Some(Value::Text(s)) => Ok(Value::Bool(s.is_empty())),
                Some(Value::Bytes(b)) => Ok(Value::Bool(b.borrow().is_empty())),
                _ => Err(Trap::Panic("empty? expects a List, Array, Bytes or Text".into())),
            },
            "list" => {
                self.ctfe_check_size(vals.len())?;
                Ok(Value::List(Rc::new(RefCell::new(vals))))
            }
            "array" | "Array" => {
                self.ctfe_check_size(vals.len())?;
                Ok(Value::ArrayRef(Rc::new(RefCell::new(vals))))
            }
            "array-filled" | "array-new" => {
                let (n, fill_idx) = if vals.len() == 2 {
                    let n = self.as_int(&vals[0], name)?;
                    if n < 0 {
                        return Err(Trap::Panic(format!("{} length must be non-negative", name)));
                    }
                    (n as usize, 1usize)
                } else {
                    let ty = self.prog.resolve_ty(&self.prog.expr_type(call_id));
                    let n = array_len_of(&ty).ok_or_else(|| Trap::Panic("cannot resolve array length".into()))?;
                    (n, 0usize)
                };
                self.ctfe_check_size(n)?;
                let fill = vals.get(fill_idx).cloned().unwrap_or(Value::Unit);
                let borrowed = args
                    .get(fill_idx)
                    .map(|a| matches!(self.prog.resolve_ty(&self.prog.expr_type(a.id)), Ty::View(_) | Ty::Edit(_)))
                    .unwrap_or(false);
                if n == 0 {
                    if !borrowed {
                        self.release_old_value(&fill);
                    }
                    return Ok(Value::ArrayRef(Rc::new(RefCell::new(Vec::new()))));
                }
                let first = if borrowed { deep_clone(&fill) } else { fill };
                let mut xs = Vec::with_capacity(n);
                xs.push(first);
                for _ in 1..n {
                    let next = deep_clone(&xs[0]);
                    xs.push(next);
                }
                Ok(Value::ArrayRef(Rc::new(RefCell::new(xs))))
            }
            "array-len" | "array-is-empty?" => match vals.first() {
                Some(Value::ArrayRef(a)) => {
                    if name == "array-len" {
                        Ok(Value::Int(a.borrow().len() as i64))
                    } else {
                        Ok(Value::Bool(a.borrow().is_empty()))
                    }
                }
                other => Err(Trap::Panic(format!("{} expects an Array, got {}", name, other.map(display_value).unwrap_or_default()))),
            },
            "at" | "array-at" => {
                let idx = self.as_int(&vals[1], name)?;
                match &vals[0] {
                    Value::List(l) => {
                        let xs = l.borrow();
                        if idx < 0 || idx as usize >= xs.len() {
                            return Err(Trap::Panic(format!("list index {} out of bounds (len {})", idx, xs.len())));
                        }
                        Ok(deep_clone(&xs[idx as usize]))
                    }
                    Value::ArrayRef(a) => {
                        let xs = a.borrow();
                        if idx < 0 || idx as usize >= xs.len() {
                            return Err(Trap::Panic(format!("array index out of bounds: index {} (len {})", idx, xs.len())));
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
            "set-at!" | "array-set-at!" => {
                let idx = self.as_int(&vals[1], name)?;
                match &vals[0] {
                    Value::List(l) => {
                        let mut xs = l.borrow_mut();
                        if idx < 0 || idx as usize >= xs.len() {
                            return Err(Trap::Panic("set-at! index out of bounds".into()));
                        }
                        xs[idx as usize] = vals[2].clone();
                        Ok(Value::Unit)
                    }
                    Value::ArrayRef(a) => {
                        let old = {
                            let xs = a.borrow();
                            if idx < 0 || idx as usize >= xs.len() {
                                return Err(Trap::Panic(format!("array index out of bounds: index {} (len {})", idx, xs.len())));
                            }
                            xs[idx as usize].clone()
                        };
                        self.release_old_value(&old);
                        a.borrow_mut()[idx as usize] = vals[2].clone();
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
            "rc-new" | "arc-new" | "Rc" | "Arc" => {
                let v = vals.first().cloned().unwrap_or(Value::Unit);
                Ok(Value::Shared(Rc::new(RefCell::new(deep_clone(&v)))))
            }
            "rc-clone" | "arc-clone" => match vals.first() {
                Some(Value::Shared(rc)) => Ok(Value::Shared(rc.clone())),
                other => Err(Trap::Panic(format!("shared clone expects a shared pointer, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "rc-get" | "arc-get" => match vals.first() {
                Some(Value::Shared(rc)) => Ok(deep_clone(&rc.borrow())),
                other => Err(Trap::Panic(format!("shared get expects a shared pointer, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "rc-downgrade" | "arc-downgrade" => match vals.first() {
                Some(Value::Shared(rc)) => Ok(Value::Weak(Rc::downgrade(rc))),
                other => Err(Trap::Panic(format!("downgrade expects a shared pointer, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "rc-upgrade" | "arc-upgrade" => match vals.first() {
                Some(Value::Weak(w)) => match w.upgrade() {
                    Some(rc) => Ok(Value::Choice {
                        canon: "Prelude.Maybe".into(),
                        case: "Some".into(),
                        tag: 0,
                        fields: Rc::new(vec![("value".into(), Value::Shared(rc))]),
                    }),
                    None => Ok(Value::Choice {
                        canon: "Prelude.Maybe".into(),
                        case: "None".into(),
                        tag: 1,
                        fields: Rc::new(vec![]),
                    }),
                },
                other => Err(Trap::Panic(format!("upgrade expects a Weak, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "rc-strong-count" | "arc-strong-count" | "rc-weak-count" | "arc-weak-count" => match vals.first() {
                Some(Value::Shared(rc)) => Ok(Value::Int(if name.ends_with("strong-count") {
                    Rc::strong_count(rc) as i64
                } else {
                    Rc::weak_count(rc) as i64
                })),
                Some(Value::Weak(w)) => Ok(Value::Int(if name.ends_with("strong-count") {
                    w.strong_count() as i64
                } else {
                    w.weak_count() as i64
                })),
                _ => Ok(Value::Int(0)),
            },
            "weak-strong-count" | "weak-weak-count" => match vals.first() {
                Some(Value::Weak(w)) => Ok(Value::Int(if name.ends_with("strong-count") {
                    w.strong_count() as i64
                } else {
                    w.weak_count() as i64
                })),
                Some(Value::Shared(rc)) => Ok(Value::Int(if name.ends_with("strong-count") {
                    Rc::strong_count(rc) as i64
                } else {
                    Rc::weak_count(rc) as i64
                })),
                _ => Ok(Value::Int(0)),
            },
            "__token-new" => Ok(Value::Token(token_new(None))),
            "current-token" => Ok(Value::Token(
                self.current_tokens.last().cloned().unwrap_or_else(|| self.root_token.clone()),
            )),
            "__token-cancel!" => match vals.first() {
                Some(Value::Token(t)) => {
                    t.borrow_mut().canceled = true;
                    Ok(Value::Bool(true))
                }
                _ => Err(Trap::Panic("__token-cancel! expects a CancellationToken".into())),
            },
            "__token-cancelled?" => match vals.first() {
                Some(Value::Token(t)) => Ok(Value::Bool(token_is_cancelled(t))),
                _ => Err(Trap::Panic("__token-cancelled? expects a CancellationToken".into())),
            },
            "task-token" => match vals.first() {
                Some(Value::Task(st)) => Ok(Value::Token(st.borrow().token.clone())),
                _ => Err(Trap::Panic("task-token expects a Task".into())),
            },
            "task-cancel!" | "task-cancel" => match vals.first() {
                Some(Value::Task(st)) => {
                    let tok = st.borrow().token.clone();
                    tok.borrow_mut().canceled = true;
                    Ok(Value::Bool(true))
                }
                _ => Err(Trap::Panic(format!("{} expects a Task", name))),
            },
            "await-checked" => match vals.first() {
                Some(Value::Task(st)) => {
                    let (tok, ty, res) = {
                        let mut b = st.borrow_mut();
                        (b.token.clone(), b.ty.clone(), b.result.take())
                    };
                    let canceled = token_is_cancelled(&tok);
                    match res {
                        Some(v) => {
                            if canceled {
                                let mut seen = HashSet::new();
                                self.release_value(&v, &ty, None, &mut seen)?;
                                self.drain_pending()?;
                                Ok(outcome_err(cancelled_value()))
                            } else {
                                Ok(outcome_ok(v))
                            }
                        }
                        None => Err(Trap::Panic("await on a task that was already awaited".into())),
                    }
                }
                _ => Err(Trap::Panic("await-checked expects a Task".into())),
            },
            "Mutex" | "mutex-new" => {
                let v = vals.first().cloned().unwrap_or(Value::Unit);
                Ok(Value::Mutex(Rc::new(RefCell::new(MutexState { value: v, locked: false }))))
            }
            "RwLock" | "rwlock-new" => {
                let v = vals.first().cloned().unwrap_or(Value::Unit);
                Ok(Value::RwLock(Rc::new(RefCell::new(RwLockState { value: v, readers: 0, writer: false }))))
            }
            "mutex-lock" | "mutex-try-lock" => {
                let m = match vals.first().cloned().and_then(|v| match v {
                    Value::Mutex(m) => Some(m),
                    Value::Shared(rc) => match &*rc.borrow() {
                        Value::Mutex(m) => Some(m.clone()),
                        _ => None,
                    },
                    _ => None,
                }) {
                    Some(m) => m,
                    None => return Err(Trap::Panic(format!("{} expects a Mutex", name))),
                };
                let mut st = m.borrow_mut();
                if st.locked {
                    if name == "mutex-try-lock" {
                        return Ok(maybe_none());
                    }
                    return Err(Trap::Panic("mutex lock would deadlock: already locked".into()));
                }
                st.locked = true;
                drop(st);
                let g = Value::Guard(Rc::new(RefCell::new(GuardState {
                    kind: 0,
                    mutex: Some(m),
                    rwlock: None,
                    released: false,
                })));
                if name == "mutex-try-lock" {
                    Ok(maybe_some(g))
                } else {
                    Ok(g)
                }
            }
            "rwlock-read-lock" | "rwlock-read-try-lock" => {
                let r = match vals.first().cloned().and_then(|v| match v {
                    Value::RwLock(r) => Some(r),
                    Value::Shared(rc) => match &*rc.borrow() {
                        Value::RwLock(r) => Some(r.clone()),
                        _ => None,
                    },
                    _ => None,
                }) {
                    Some(r) => r,
                    None => return Err(Trap::Panic(format!("{} expects an RwLock", name))),
                };
                let mut st = r.borrow_mut();
                if st.writer {
                    if name.ends_with("try-lock") {
                        return Ok(maybe_none());
                    }
                    return Err(Trap::Panic("rwlock read lock would deadlock: writer active".into()));
                }
                st.readers += 1;
                drop(st);
                let g = Value::Guard(Rc::new(RefCell::new(GuardState {
                    kind: 1,
                    mutex: None,
                    rwlock: Some(r),
                    released: false,
                })));
                if name.ends_with("try-lock") {
                    Ok(maybe_some(g))
                } else {
                    Ok(g)
                }
            }
            "rwlock-write-lock" | "rwlock-write-try-lock" => {
                let r = match vals.first().cloned().and_then(|v| match v {
                    Value::RwLock(r) => Some(r),
                    Value::Shared(rc) => match &*rc.borrow() {
                        Value::RwLock(r) => Some(r.clone()),
                        _ => None,
                    },
                    _ => None,
                }) {
                    Some(r) => r,
                    None => return Err(Trap::Panic(format!("{} expects an RwLock", name))),
                };
                let mut st = r.borrow_mut();
                if st.writer || st.readers > 0 {
                    if name.ends_with("try-lock") {
                        return Ok(maybe_none());
                    }
                    return Err(Trap::Panic("rwlock write lock would deadlock: lock busy".into()));
                }
                st.writer = true;
                drop(st);
                let g = Value::Guard(Rc::new(RefCell::new(GuardState {
                    kind: 2,
                    mutex: None,
                    rwlock: Some(r),
                    released: false,
                })));
                if name.ends_with("try-lock") {
                    Ok(maybe_some(g))
                } else {
                    Ok(g)
                }
            }
            "mutex-guard-get" | "rwlock-read-guard-get" | "rwlock-write-guard-get" => {
                let g = match vals.first() {
                    Some(Value::Guard(g)) => g,
                    _ => return Err(Trap::Panic(format!("{} expects a guard", name))),
                };
                let gb = g.borrow();
                match guard_owner_value(&gb) {
                    Some(v) => Ok(v),
                    None => Err(Trap::Panic("use of released lock guard".into())),
                }
            }
            "mutex-guard-set!" | "rwlock-write-guard-set!" => {
                let g = match vals.first() {
                    Some(Value::Guard(g)) => g,
                    _ => return Err(Trap::Panic(format!("{} expects a guard", name))),
                };
                let newv = vals.get(1).cloned().unwrap_or(Value::Unit);
                let gb = g.borrow();
                if gb.released {
                    return Err(Trap::Panic("use of released lock guard".into()));
                }
                match gb.kind {
                    0 => {
                        let m = gb.mutex.as_ref().unwrap();
                        let old = std::mem::replace(&mut m.borrow_mut().value, newv);
                        drop(gb);
                        self.release_old_value(&old);
                    }
                    2 => {
                        let r = gb.rwlock.as_ref().unwrap();
                        let old = std::mem::replace(&mut r.borrow_mut().value, newv);
                        drop(gb);
                        self.release_old_value(&old);
                    }
                    _ => return Err(Trap::Panic("guard does not allow mutation".into())),
                }
                Ok(Value::Unit)
            }
            "guard-release!" => {
                if let Some(Value::Guard(g)) = vals.first() {
                    g.borrow_mut().release();
                }
                Ok(Value::Unit)
            }
            "mutex-with" => {
                let m = match vals.first().cloned().and_then(|v| match v {
                    Value::Mutex(m) => Some(m),
                    Value::Shared(rc) => match &*rc.borrow() {
                        Value::Mutex(m) => Some(m.clone()),
                        _ => None,
                    },
                    _ => None,
                }) {
                    Some(m) => m,
                    None => return Err(Trap::Panic("mutex-with expects a Mutex".into())),
                };
                let f = vals.get(1).cloned().ok_or_else(|| Trap::Panic("mutex-with expects a closure".into()))?;
                {
                    let mut st = m.borrow_mut();
                    if st.locked {
                        return Err(Trap::Panic("mutex lock would deadlock: already locked".into()));
                    }
                    st.locked = true;
                }
                let cell = Rc::new(RefCell::new(std::mem::replace(
                    &mut m.borrow_mut().value,
                    Value::Unit,
                )));
                let argval = cell.borrow().clone();
                let res = self.call_value(
                    f,
                    vec![(argval, Some(cell.clone()))],
                    env.ok_or_else(|| Trap::Panic("mutex-with outside evaluation context".into()))?,
                );
                {
                    let mut st = m.borrow_mut();
                    st.value = cell.borrow().clone();
                    st.locked = false;
                }
                res
            }
            "rwlock-read-with" => {
                let r = match vals.first().cloned().and_then(|v| match v {
                    Value::RwLock(r) => Some(r),
                    Value::Shared(rc) => match &*rc.borrow() {
                        Value::RwLock(r) => Some(r.clone()),
                        _ => None,
                    },
                    _ => None,
                }) {
                    Some(r) => r,
                    None => return Err(Trap::Panic("rwlock-read-with expects an RwLock".into())),
                };
                let f = vals.get(1).cloned().ok_or_else(|| Trap::Panic("rwlock-read-with expects a closure".into()))?;
                let val = {
                    let mut st = r.borrow_mut();
                    if st.writer {
                        return Err(Trap::Panic("rwlock read lock would deadlock: writer active".into()));
                    }
                    st.readers += 1;
                    st.value.clone()
                };
                let res = self.call_value(
                    f,
                    vec![(val, None)],
                    env.ok_or_else(|| Trap::Panic("rwlock-read-with outside evaluation context".into()))?,
                );
                {
                    let mut st = r.borrow_mut();
                    st.readers = st.readers.saturating_sub(1);
                }
                res
            }
            "rwlock-write-with" => {
                let r = match vals.first().cloned().and_then(|v| match v {
                    Value::RwLock(r) => Some(r),
                    Value::Shared(rc) => match &*rc.borrow() {
                        Value::RwLock(r) => Some(r.clone()),
                        _ => None,
                    },
                    _ => None,
                }) {
                    Some(r) => r,
                    None => return Err(Trap::Panic("rwlock-write-with expects an RwLock".into())),
                };
                let f = vals.get(1).cloned().ok_or_else(|| Trap::Panic("rwlock-write-with expects a closure".into()))?;
                {
                    let mut st = r.borrow_mut();
                    if st.writer || st.readers > 0 {
                        return Err(Trap::Panic("rwlock write lock would deadlock: lock busy".into()));
                    }
                    st.writer = true;
                }
                let cell = Rc::new(RefCell::new(std::mem::replace(
                    &mut r.borrow_mut().value,
                    Value::Unit,
                )));
                let argval = cell.borrow().clone();
                let res = self.call_value(
                    f,
                    vec![(argval, Some(cell.clone()))],
                    env.ok_or_else(|| Trap::Panic("rwlock-write-with outside evaluation context".into()))?,
                );
                {
                    let mut st = r.borrow_mut();
                    st.value = cell.borrow().clone();
                    st.writer = false;
                }
                res
            }
            "cell-new" | "Cell" => {
                let v = vals.first().cloned().unwrap_or(Value::Unit);
                Ok(Value::CellRef(Rc::new(RefCell::new(deep_clone(&v)))))
            }
            "cell-get" => match vals.first() {
                Some(Value::CellRef(c)) => Ok(deep_clone(&c.borrow())),
                other => Err(Trap::Panic(format!("cell-get expects a Cell, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "cell-set!" => match vals.first() {
                Some(Value::CellRef(c)) => {
                    let v = vals.get(1).cloned().unwrap_or(Value::Unit);
                    *c.borrow_mut() = deep_clone(&v);
                    Ok(Value::Unit)
                }
                other => Err(Trap::Panic(format!("cell-set! expects a Cell, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "refcell-new" | "RefCell" => {
                let v = vals.first().cloned().unwrap_or(Value::Unit);
                Ok(Value::RefCellRef(Rc::new(RefCell::new((deep_clone(&v), 0, 0)))))
            }
            "refcell-get" => match vals.first() {
                Some(Value::RefCellRef(c)) => {
                    let b = c.borrow();
                    if b.2 != 0 {
                        return Err(Trap::Panic("RefCell value is mutably borrowed".into()));
                    }
                    Ok(deep_clone(&b.0))
                }
                other => Err(Trap::Panic(format!("refcell-get expects a RefCell, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "refcell-set!" => match vals.first() {
                Some(Value::RefCellRef(c)) => {
                    let mut b = c.borrow_mut();
                    if b.1 != 0 || b.2 != 0 {
                        return Err(Trap::Panic("RefCell is borrowed".into()));
                    }
                    let v = vals.get(1).cloned().unwrap_or(Value::Unit);
                    b.0 = deep_clone(&v);
                    Ok(Value::Unit)
                }
                other => Err(Trap::Panic(format!("refcell-set! expects a RefCell, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "refcell-borrow-read!" => match vals.first() {
                Some(Value::RefCellRef(c)) => {
                    let mut b = c.borrow_mut();
                    if b.2 != 0 {
                        return Err(Trap::Panic("RefCell already mutably borrowed".into()));
                    }
                    b.1 += 1;
                    Ok(Value::Bool(true))
                }
                other => Err(Trap::Panic(format!("refcell borrow expects a RefCell, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "refcell-borrow-write!" => match vals.first() {
                Some(Value::RefCellRef(c)) => {
                    let mut b = c.borrow_mut();
                    if b.2 != 0 || b.1 != 0 {
                        return Err(Trap::Panic("RefCell already borrowed".into()));
                    }
                    b.2 = 1;
                    Ok(Value::Bool(true))
                }
                other => Err(Trap::Panic(format!("refcell borrow expects a RefCell, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "refcell-release-read!" => match vals.first() {
                Some(Value::RefCellRef(c)) => {
                    let mut b = c.borrow_mut();
                    if b.1 <= 0 {
                        Ok(Value::Bool(false))
                    } else {
                        b.1 -= 1;
                        Ok(Value::Bool(true))
                    }
                }
                other => Err(Trap::Panic(format!("refcell release expects a RefCell, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "refcell-release-write!" => match vals.first() {
                Some(Value::RefCellRef(c)) => {
                    let mut b = c.borrow_mut();
                    if b.2 == 0 {
                        Ok(Value::Bool(false))
                    } else {
                        b.2 = 0;
                        Ok(Value::Bool(true))
                    }
                }
                other => Err(Trap::Panic(format!("refcell release expects a RefCell, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "arena-new" | "Arena" => Ok(Value::ArenaRef(Rc::new(RefCell::new(Vec::new())))),
            "arena-push!" => match vals.first() {
                Some(Value::ArenaRef(a)) => {
                    let v = vals.get(1).cloned().unwrap_or(Value::Unit);
                    let mut items = a.borrow_mut();
                    let idx = items.len() as i64;
                    items.push(deep_clone(&v));
                    Ok(Value::Int(idx))
                }
                other => Err(Trap::Panic(format!("arena-push! expects an Arena, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "arena-get" => match vals.first() {
                Some(Value::ArenaRef(a)) => {
                    let i = self.as_int(vals.get(1).unwrap_or(&Value::Int(0)), "arena-get")? as i64;
                    let items = a.borrow();
                    if i < 0 || i as usize >= items.len() {
                        return Err(Trap::Panic("arena index out of bounds".into()));
                    }
                    Ok(deep_clone(&items[i as usize]))
                }
                other => Err(Trap::Panic(format!("arena-get expects an Arena, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "arena-set!" => match vals.first() {
                Some(Value::ArenaRef(a)) => {
                    let i = self.as_int(vals.get(1).unwrap_or(&Value::Int(0)), "arena-set!")? as i64;
                    let mut items = a.borrow_mut();
                    if i < 0 || i as usize >= items.len() {
                        Ok(Value::Bool(false))
                    } else {
                        let v = vals.get(2).cloned().unwrap_or(Value::Unit);
                        items[i as usize] = deep_clone(&v);
                        Ok(Value::Bool(true))
                    }
                }
                other => Err(Trap::Panic(format!("arena-set! expects an Arena, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "arena-len" => match vals.first() {
                Some(Value::ArenaRef(a)) => Ok(Value::Int(a.borrow().len() as i64)),
                other => Err(Trap::Panic(format!("arena-len expects an Arena, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "arena-clear!" => match vals.first() {
                Some(Value::ArenaRef(a)) => {
                    a.borrow_mut().clear();
                    Ok(Value::Unit)
                }
                other => Err(Trap::Panic(format!("arena-clear! expects an Arena, got {}", other.map(display_value).unwrap_or_default()))),
            },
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
                let float_lanes = canon.starts_with('F');
                let mut lanes = Vec::new();
                for v in vals.iter() {
                    if float_lanes {
                        let f = self.as_float(v, name)?;
                        lanes.push(Value::Float(simd_float_lane(canon, f)));
                    } else {
                        let i = self.as_int(v, name)?;
                        lanes.push(Value::Int(simd_int_lane(canon, i)));
                    }
                }
                Ok(Value::Simd(canon.into(), lanes))
            }
            "splat-f32x4" | "splat-f64x2" | "splat-i32x4" | "splat-i64x2" | "splat-u8x16"
            | "splat-f32x8" | "splat-f64x4" | "splat-i32x8" | "splat-i64x4" | "splat-u8x32" => {
                let (canon, count) = match name {
                    "splat-f32x4" => ("F32x4", 4),
                    "splat-f64x2" => ("F64x2", 2),
                    "splat-i32x4" => ("I32x4", 4),
                    "splat-i64x2" => ("I64x2", 2),
                    "splat-u8x16" => ("U8x16", 16),
                    "splat-f32x8" => ("F32x8", 8),
                    "splat-f64x4" => ("F64x4", 4),
                    "splat-i32x8" => ("I32x8", 8),
                    "splat-i64x4" => ("I64x4", 4),
                    _ => ("U8x32", 32),
                };
                let v = vals.first().cloned().unwrap_or(Value::Int(0));
                let lane = if canon.starts_with('F') {
                    Value::Float(simd_float_lane(canon, self.as_float(&v, name)?))
                } else {
                    Value::Int(simd_int_lane(canon, self.as_int(&v, name)?))
                };
                Ok(Value::Simd(canon.into(), vec![lane; count]))
            }
            "simd-add" | "simd-sub" | "simd-mul" | "simd-div" | "simd-min" | "simd-max" | "simd-dot" => {
                let (kind, a, b) = match (vals.first(), vals.get(1)) {
                    (Some(Value::Simd(k, a)), Some(Value::Simd(_, b))) => (k.clone(), a.clone(), b.clone()),
                    _ => return Err(Trap::Panic(format!("{} expects SIMD vectors", name))),
                };
                let float_lanes = kind.starts_with('F');
                let f32_lanes = simd_is_f32(&kind);
                let mut out = Vec::new();
                for (x, y) in a.iter().zip(b.iter()) {
                    if float_lanes {
                        let xf = self.as_float(x, name)?;
                        let yf = self.as_float(y, name)?;
                        let r = if f32_lanes {
                            let xf = xf as f32;
                            let yf = yf as f32;
                            let r = match name {
                                "simd-add" => xf + yf,
                                "simd-dot" => xf * yf,
                                "simd-sub" => xf - yf,
                                "simd-mul" => xf * yf,
                                "simd-div" => {
                                    if yf == 0.0 { return Err(Trap::Panic("SIMD division by zero".into())); }
                                    xf / yf
                                }
                                "simd-min" => xf.min(yf),
                                _ => xf.max(yf),
                            };
                            r as f64
                        } else {
                            match name {
                                "simd-add" => xf + yf,
                                "simd-dot" => xf * yf,
                                "simd-sub" => xf - yf,
                                "simd-mul" => xf * yf,
                                "simd-div" => {
                                    if yf == 0.0 { return Err(Trap::Panic("SIMD division by zero".into())); }
                                    xf / yf
                                }
                                "simd-min" => xf.min(yf),
                                _ => xf.max(yf),
                            }
                        };
                        out.push(Value::Float(r));
                    } else {
                        let xi = self.as_int(x, name)?;
                        let yi = self.as_int(y, name)?;
                        let r = match name {
                            "simd-add" => xi.wrapping_add(yi),
                            "simd-dot" => xi.wrapping_mul(yi),
                            "simd-sub" => xi.wrapping_sub(yi),
                            "simd-mul" => xi.wrapping_mul(yi),
                            "simd-div" => {
                                if yi == 0 { return Err(Trap::Panic("SIMD division by zero".into())); }
                                xi / yi
                            }
                            "simd-min" => xi.min(yi),
                            _ => xi.max(yi),
                        };
                        out.push(Value::Int(simd_int_lane(&kind, r)));
                    }
                }
                if name == "simd-dot" {
                    if float_lanes {
                        let mut acc = 0.0f64;
                        for l in &out {
                            if let Value::Float(f) = l {
                                acc = if f32_lanes {
                                    ((acc as f32) + (*f as f32)) as f64
                                } else {
                                    acc + *f
                                };
                            }
                        }
                        Ok(Value::Float(acc))
                    } else {
                        let mut acc = 0i128;
                        for l in &out {
                            if let Value::Int(i) = l { acc = acc.wrapping_add(*i as i128); }
                        }
                        Ok(Value::Int(simd_int_lane(&kind, acc)))
                    }
                } else {
                    Ok(Value::Simd(kind, out))
                }
            }
            "simd-fma" => {
                let (kind, a, b, c) = match (vals.first(), vals.get(1), vals.get(2)) {
                    (Some(Value::Simd(k, a)), Some(Value::Simd(_, b)), Some(Value::Simd(_, c))) => (k.clone(), a.clone(), b.clone(), c.clone()),
                    _ => return Err(Trap::Panic("simd-fma expects SIMD vectors".into())),
                };
                let float_lanes = kind.starts_with('F');
                if !float_lanes {
                    return Err(Trap::Panic("simd-fma requires a floating-point SIMD vector".into()));
                }
                let mut out = Vec::new();
                for i in 0..a.len() {
                    let x = self.as_float(&a[i], name)?;
                    let y = self.as_float(&b[i], name)?;
                    let z = self.as_float(&c[i], name)?;
                    let r = if simd_is_f32(&kind) {
                        ((x as f32) * (y as f32) + (z as f32)) as f64
                    } else {
                        x * y + z
                    };
                    out.push(Value::Float(r));
                }
                Ok(Value::Simd(kind, out))
            }
            "simd-neg" | "simd-sqrt" | "simd-abs" | "simd-reduce-add" => {
                let (kind, a) = match vals.first() {
                    Some(Value::Simd(k, a)) => (k.clone(), a.clone()),
                    _ => return Err(Trap::Panic(format!("{} expects a SIMD vector", name))),
                };
                let float_lanes = kind.starts_with('F');
                let f32_lanes = simd_is_f32(&kind);
                if name == "simd-sqrt" && !float_lanes {
                    return Err(Trap::Panic("simd-sqrt requires a floating-point SIMD vector".into()));
                }
                if name == "simd-reduce-add" {
                    if float_lanes {
                        let mut acc = 0.0f64;
                        for x in &a {
                            let xv = self.as_float(x, name)?;
                            acc = if f32_lanes {
                                ((acc as f32) + (xv as f32)) as f64
                            } else {
                                acc + xv
                            };
                        }
                        return Ok(Value::Float(acc));
                    }
                    let mut acc = 0i128;
                    for x in &a { acc = acc.wrapping_add(self.as_int(x, name)?); }
                    return Ok(Value::Int(simd_int_lane(&kind, acc)));
                }
                let mut out = Vec::new();
                for x in &a {
                    if float_lanes {
                        let xf = self.as_float(x, name)?;
                        let r = if f32_lanes {
                            let xf = xf as f32;
                            (match name {
                                "simd-neg" => -xf,
                                "simd-sqrt" => xf.sqrt(),
                                _ => xf.abs(),
                            }) as f64
                        } else {
                            match name {
                                "simd-neg" => -xf,
                                "simd-sqrt" => xf.sqrt(),
                                _ => xf.abs(),
                            }
                        };
                        out.push(Value::Float(r));
                    } else {
                        let xi = self.as_int(x, name)?;
                        let r = match name {
                            "simd-neg" => xi.wrapping_neg(),
                            _ => xi.abs(),
                        };
                        out.push(Value::Int(simd_int_lane(&kind, r)));
                    }
                }
                Ok(Value::Simd(kind, out))
            }
            "simd-lane" => match vals.first() {
                Some(Value::Simd(_, a)) => {
                    let i = self.as_int(vals.get(1).unwrap_or(&Value::Int(0)), name)? as i64;
                    if i < 0 || i as usize >= a.len() {
                        return Err(Trap::Panic("simd lane out of bounds".into()));
                    }
                    Ok(a[i as usize].clone())
                }
                _ => Err(Trap::Panic("simd-lane expects a SIMD vector".into())),
            },
            "simd-set-lane" => match vals.first() {
                Some(Value::Simd(kind, a)) => {
                    let i = self.as_int(vals.get(1).unwrap_or(&Value::Int(0)), name)? as i64;
                    let mut out = a.clone();
                    if i < 0 || i as usize >= out.len() {
                        return Err(Trap::Panic("simd lane out of bounds".into()));
                    }
                    let v = vals.get(2).cloned().unwrap_or(Value::Unit);
                    let lane = if kind.starts_with('F') {
                        Value::Float(simd_float_lane(&kind, self.as_float(&v, name)?))
                    } else {
                        Value::Int(simd_int_lane(&kind, self.as_int(&v, name)?))
                    };
                    out[i as usize] = lane;
                    Ok(Value::Simd(kind.clone(), out))
                }
                _ => Err(Trap::Panic("simd-set-lane expects a SIMD vector".into())),
            },
            "map-new" | "Map" | "HashMap" | "OrderedMap" | "hash-map-new" | "ordered-map-new" => {
                Ok(Value::MapRef(Rc::new(RefCell::new(MapData::new()))))
            }
            "map-put!" => match vals.first() {
                Some(Value::MapRef(m)) => {
                    let k = vals.get(1).cloned().unwrap_or(Value::Unit);
                    let v = vals.get(2).cloned().unwrap_or(Value::Unit);
                    Ok(Value::Bool(m.borrow_mut().put(&k, &v)))
                }
                other => Err(Trap::Panic(format!("map-put! expects a Map, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "map-get" | "map-get-or" => match vals.first() {
                Some(Value::MapRef(m)) => {
                    let k = vals.get(1).cloned().unwrap_or(Value::Unit);
                    let b = m.borrow();
                    let hash = hash_value(&k);
                    let found = b.find_slot(&k, hash);
                    if name == "map-get" {
                        if let Some(i) = found {
                            let val = b.entries[i].as_ref().unwrap().value.clone();
                            Ok(Value::Choice {
                                canon: "Prelude.Maybe".into(),
                                case: "Some".into(),
                                tag: 0,
                                fields: Rc::new(vec![("value".into(), deep_clone(&val))]),
                            })
                        } else {
                            Ok(Value::Choice {
                                canon: "Prelude.Maybe".into(),
                                case: "None".into(),
                                tag: 1,
                                fields: Rc::new(vec![]),
                            })
                        }
                    } else if let Some(i) = found {
                        let val = b.entries[i].as_ref().unwrap().value.clone();
                        Ok(deep_clone(&val))
                    } else {
                        Ok(deep_clone(vals.get(2).unwrap_or(&Value::Unit)))
                    }
                }
                other => Err(Trap::Panic(format!("{} expects a Map, got {}", name, other.map(display_value).unwrap_or_default()))),
            },
            "map-contains?" => match vals.first() {
                Some(Value::MapRef(m)) => {
                    let k = vals.get(1).cloned().unwrap_or(Value::Unit);
                    let b = m.borrow();
                    let hash = hash_value(&k);
                    Ok(Value::Bool(b.find_slot(&k, hash).is_some()))
                }
                other => Err(Trap::Panic(format!("map-contains? expects a Map, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "map-remove!" => match vals.first() {
                Some(Value::MapRef(m)) => {
                    let k = vals.get(1).cloned().unwrap_or(Value::Unit);
                    Ok(Value::Bool(m.borrow_mut().remove(&k)))
                }
                other => Err(Trap::Panic(format!("map-remove! expects a Map, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "map-len" | "map-clear!" | "map-key-at" | "map-value-at" => match vals.first() {
                Some(Value::MapRef(m)) => match name {
                    "map-len" => Ok(Value::Int(m.borrow().len as i64)),
                    "map-clear!" => {
                        m.borrow_mut().clear();
                        Ok(Value::Unit)
                    }
                    "map-key-at" => {
                        let i = self.as_int(vals.get(1).unwrap_or(&Value::Int(0)), name)? as i64;
                        let b = m.borrow();
                        if i < 0 {
                            return Err(Trap::Panic("map index out of bounds".into()));
                        }
                        let slot = match b.at(i as usize) {
                            Some(s) => s,
                            None => return Err(Trap::Panic("map index out of bounds".into())),
                        };
                        let key = b.entries[slot].as_ref().unwrap().key.clone();
                        Ok(deep_clone(&key))
                    }
                    _ => {
                        let i = self.as_int(vals.get(1).unwrap_or(&Value::Int(0)), name)? as i64;
                        let b = m.borrow();
                        if i < 0 {
                            return Err(Trap::Panic("map index out of bounds".into()));
                        }
                        let slot = match b.at(i as usize) {
                            Some(s) => s,
                            None => return Err(Trap::Panic("map index out of bounds".into())),
                        };
                        let val = b.entries[slot].as_ref().unwrap().value.clone();
                        Ok(deep_clone(&val))
                    }
                },
                other => Err(Trap::Panic(format!("{} expects a Map, got {}", name, other.map(display_value).unwrap_or_default()))),
            },
            "set-new" | "Set" | "HashSet" | "OrderedSet" | "hash-set-new" | "ordered-set-new" => {
                Ok(Value::SetRef(Rc::new(RefCell::new(SetData::new()))))
            }
            "set-insert!" => match vals.first() {
                Some(Value::SetRef(s)) => {
                    let v = vals.get(1).cloned().unwrap_or(Value::Unit);
                    Ok(Value::Bool(s.borrow_mut().insert(&v)))
                }
                other => Err(Trap::Panic(format!("set-insert! expects a Set, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "set-contains?" => match vals.first() {
                Some(Value::SetRef(s)) => {
                    let v = vals.get(1).cloned().unwrap_or(Value::Unit);
                    Ok(Value::Bool(s.borrow().contains(&v)))
                }
                other => Err(Trap::Panic(format!("set-contains? expects a Set, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "set-remove!" => match vals.first() {
                Some(Value::SetRef(s)) => {
                    let v = vals.get(1).cloned().unwrap_or(Value::Unit);
                    Ok(Value::Bool(s.borrow_mut().remove(&v)))
                }
                other => Err(Trap::Panic(format!("set-remove! expects a Set, got {}", other.map(display_value).unwrap_or_default()))),
            },
            "set-len" | "set-clear!" | "set-at" => match vals.first() {
                Some(Value::SetRef(s)) => match name {
                    "set-len" => Ok(Value::Int(s.borrow().len() as i64)),
                    "set-clear!" => {
                        s.borrow_mut().clear();
                        Ok(Value::Unit)
                    }
                    _ => {
                        let i = self.as_int(vals.get(1).unwrap_or(&Value::Int(0)), name)? as i64;
                        let b = s.borrow();
                        if i < 0 {
                            return Err(Trap::Panic("set index out of bounds".into()));
                        }
                        match b.at(i as usize) {
                            Some(v) => Ok(deep_clone(&v)),
                            None => Err(Trap::Panic("set index out of bounds".into())),
                        }
                    }
                },
                other => Err(Trap::Panic(format!("{} expects a Set, got {}", name, other.map(display_value).unwrap_or_default()))),
            },
            "deque-new" | "Deque" => Ok(Value::DequeRef(Rc::new(RefCell::new(VecDeque::new())))),
            "deque-push-back!" | "deque-push-front!" => match vals.first() {
                Some(Value::DequeRef(d)) => {
                    let v = vals.get(1).cloned().unwrap_or(Value::Unit);
                    let mut b = d.borrow_mut();
                    if name == "deque-push-back!" {
                        b.push_back(deep_clone(&v));
                    } else {
                        b.push_front(deep_clone(&v));
                    }
                    Ok(Value::Unit)
                }
                other => Err(Trap::Panic(format!("{} expects a Deque, got {}", name, other.map(display_value).unwrap_or_default()))),
            },
            "deque-pop-back" | "deque-pop-front" | "deque-peek-back" | "deque-peek-front" => match vals.first() {
                Some(Value::DequeRef(d)) => {
                    let mut b = d.borrow_mut();
                    let val = if name == "deque-pop-back" {
                        b.pop_back()
                    } else if name == "deque-pop-front" {
                        b.pop_front()
                    } else if name == "deque-peek-back" {
                        b.back().cloned()
                    } else {
                        b.front().cloned()
                    };
                    if let Some(v) = val {
                        Ok(Value::Choice {
                            canon: "Prelude.Maybe".into(),
                            case: "Some".into(),
                            tag: 0,
                            fields: Rc::new(vec![("value".into(), v)]),
                        })
                    } else {
                        Ok(Value::Choice {
                            canon: "Prelude.Maybe".into(),
                            case: "None".into(),
                            tag: 1,
                            fields: Rc::new(vec![]),
                        })
                    }
                }
                other => Err(Trap::Panic(format!("{} expects a Deque, got {}", name, other.map(display_value).unwrap_or_default()))),
            },
            "deque-len" | "deque-is-empty?" | "deque-clear!" | "deque-at" => match vals.first() {
                Some(Value::DequeRef(d)) => match name {
                    "deque-len" => Ok(Value::Int(d.borrow().len() as i64)),
                    "deque-is-empty?" => Ok(Value::Bool(d.borrow().is_empty())),
                    "deque-clear!" => {
                        d.borrow_mut().clear();
                        Ok(Value::Unit)
                    }
                    _ => {
                        let i = self.as_int(vals.get(1).unwrap_or(&Value::Int(0)), name)? as i64;
                        let b = d.borrow();
                        if i < 0 || i as usize >= b.len() {
                            return Err(Trap::Panic("deque index out of bounds".into()));
                        }
                        Ok(deep_clone(&b[i as usize]))
                    }
                },
                other => Err(Trap::Panic(format!("{} expects a Deque, got {}", name, other.map(display_value).unwrap_or_default()))),
            },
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
