use std::collections::HashMap;
use std::fmt::Write;
use std::fs::File;
use std::io::BufReader;
use std::sync::{Arc, Mutex};

use crate::concurrency::{ChannelHandle, TaskHandle};
use crate::value::{ObjId, Value};
use crate::vm::{RuntimeError, Vm};

#[derive(Clone)]
pub struct FileReaderHandle(pub Arc<Mutex<Option<BufReader<File>>>>);

impl std::fmt::Debug for FileReaderHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<file>")
    }
}

pub type NativeFnPtr = fn(&mut Vm, &[Value]) -> Result<Value, RuntimeError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpvalId(pub usize);

#[derive(Debug, Clone, Copy)]
pub enum Upvalue {
    Open(usize),
    Closed(Value),
}

#[derive(Debug, Clone)]
pub enum IterState {
    Range { cur: i64, end: i64, inclusive: bool },
    List { obj: ObjId, idx: usize },
    Tuple { obj: ObjId, idx: usize },
    Str { chars: Vec<char>, idx: usize },
    Map { obj: ObjId, idx: usize },
}

#[derive(Clone)]
pub struct NativeFunc {
    pub name: &'static str,
    pub func: NativeFnPtr,
}

impl std::fmt::Debug for NativeFunc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<native fn {}>", self.name)
    }
}

#[derive(Debug, Clone)]
pub enum HeapObj {
    Str(String),
    BigInt(i64),
    List(Vec<Value>),
    Tuple(Vec<Value>),
    Map(Vec<(Value, Value)>),
    Range {
        start: i64,
        end: i64,
        inclusive: bool,
    },
    Iterator(IterState),
    Closure {
        proto_idx: usize,
        upvalues: Vec<UpvalId>,
    },
    NativeFn(NativeFunc),
    BoundMethod {
        receiver: Value,
        method: Value,
    },
    TypeDef {
        name: String,
        field_names: Vec<String>,
        defaults: Vec<Option<Value>>,
        methods: HashMap<String, Value>,
    },
    Instance {
        type_id: ObjId,
        fields: Vec<Value>,
    },
    EnumVariant {
        tag: String,
        fields: Vec<Value>,
    },
    ResultOk(Value),
    ResultErr(Value),
    ArenaHandle(usize),
    Channel(ChannelHandle),
    Task(TaskHandle),
    FileReader(FileReaderHandle),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MapKey {
    Bits(u64),
    Int(i64),
    Str(String),
}

/// Deterministic slab-backed heap with free-list recycling, O(1) `with arena` bulk regions,
/// and an automatic cycle-safe Mark-Sweep collector for long-running dynamic workloads.
#[derive(Debug, Default)]
pub struct Heap {
    objects: Vec<Option<HeapObj>>,
    free_list: Vec<u32>,
    arena_regions: Vec<Vec<ObjId>>,
    map_indices: HashMap<ObjId, HashMap<MapKey, usize>>,
    live_count: usize,
    reclaimed_count: usize,
    gc_threshold: usize,
    gc_cycles: usize,
}

impl Heap {
    pub fn new() -> Self {
        Self {
            objects: Vec::with_capacity(256),
            free_list: Vec::new(),
            arena_regions: Vec::new(),
            map_indices: HashMap::new(),
            live_count: 0,
            reclaimed_count: 0,
            gc_threshold: 4096,
            gc_cycles: 0,
        }
    }

    pub fn live_count(&self) -> usize {
        self.live_count
    }

    pub fn reclaimed_count(&self) -> usize {
        self.reclaimed_count
    }

    pub fn gc_cycles(&self) -> usize {
        self.gc_cycles
    }

    #[inline(always)]
    pub fn should_collect(&self) -> bool {
        self.live_count >= self.gc_threshold && self.arena_regions.is_empty()
    }

    /// Cycle-safe iterative Mark-Sweep collector over non-arena heap objects.
    /// Returns the number of unreachable objects reclaimed back into `free_list`.
    pub fn collect_garbage(&mut self, root_values: &[Value], root_objs: &[ObjId]) -> usize {
        let len = self.objects.len();
        let mut marked = vec![false; len];
        let mut worklist: Vec<ObjId> = Vec::with_capacity(128);

        let mark_id = |id: ObjId, marked: &mut [bool], worklist: &mut Vec<ObjId>| {
            let idx = id.0 as usize;
            if idx < marked.len() && !marked[idx] {
                marked[idx] = true;
                worklist.push(id);
            }
        };

        for &v in root_values {
            if let Some(id) = v.as_obj() {
                mark_id(id, &mut marked, &mut worklist);
            }
        }
        for &id in root_objs {
            mark_id(id, &mut marked, &mut worklist);
        }
        // Objects tracked by an active `with arena` stay pinned until deterministic `exit_arena()`.
        for region in &self.arena_regions {
            for &id in region {
                mark_id(id, &mut marked, &mut worklist);
            }
        }

        // Iterative trace (no stack overflow on deep graphs or cyclic structures!)
        while let Some(id) = worklist.pop() {
            let Some(obj) = self.objects.get(id.0 as usize).and_then(|o| o.as_ref()) else {
                continue;
            };
            match obj {
                HeapObj::List(xs) | HeapObj::Tuple(xs) => {
                    for &v in xs {
                        if let Some(cid) = v.as_obj() {
                            mark_id(cid, &mut marked, &mut worklist);
                        }
                    }
                }
                HeapObj::Map(entries) => {
                    for &(k, v) in entries {
                        if let Some(cid) = k.as_obj() {
                            mark_id(cid, &mut marked, &mut worklist);
                        }
                        if let Some(cid) = v.as_obj() {
                            mark_id(cid, &mut marked, &mut worklist);
                        }
                    }
                }
                HeapObj::Iterator(
                    IterState::List { obj, .. }
                    | IterState::Tuple { obj, .. }
                    | IterState::Map { obj, .. },
                ) => {
                    mark_id(*obj, &mut marked, &mut worklist);
                }
                HeapObj::BoundMethod { receiver, method } => {
                    if let Some(cid) = receiver.as_obj() {
                        mark_id(cid, &mut marked, &mut worklist);
                    }
                    if let Some(cid) = method.as_obj() {
                        mark_id(cid, &mut marked, &mut worklist);
                    }
                }
                HeapObj::TypeDef {
                    defaults, methods, ..
                } => {
                    for d in defaults.iter().flatten() {
                        if let Some(cid) = d.as_obj() {
                            mark_id(cid, &mut marked, &mut worklist);
                        }
                    }
                    for &m in methods.values() {
                        if let Some(cid) = m.as_obj() {
                            mark_id(cid, &mut marked, &mut worklist);
                        }
                    }
                }
                HeapObj::Instance { type_id, fields } => {
                    mark_id(*type_id, &mut marked, &mut worklist);
                    for &v in fields {
                        if let Some(cid) = v.as_obj() {
                            mark_id(cid, &mut marked, &mut worklist);
                        }
                    }
                }
                HeapObj::EnumVariant { fields, .. } => {
                    for &v in fields {
                        if let Some(cid) = v.as_obj() {
                            mark_id(cid, &mut marked, &mut worklist);
                        }
                    }
                }
                HeapObj::ResultOk(v) | HeapObj::ResultErr(v) => {
                    if let Some(cid) = v.as_obj() {
                        mark_id(cid, &mut marked, &mut worklist);
                    }
                }
                _ => {}
            }
        }

        // Sweep unreachable slots back into the free list
        let mut freed = 0usize;
        for idx in 0..len {
            if !marked[idx] && self.objects[idx].is_some() {
                self.objects[idx] = None;
                self.map_indices.remove(&ObjId(idx as u32));
                self.free_list.push(idx as u32);
                self.live_count = self.live_count.saturating_sub(1);
                self.reclaimed_count += 1;
                freed += 1;
            }
        }
        self.gc_cycles += 1;
        self.gc_threshold = (self.live_count * 2).max(4096);
        freed
    }

    pub fn alloc(&mut self, obj: HeapObj) -> ObjId {
        self.live_count += 1;
        if let Some(slot) = self.free_list.pop() {
            self.objects[slot as usize] = Some(obj);
            ObjId(slot)
        } else {
            let id = ObjId(self.objects.len() as u32);
            self.objects.push(Some(obj));
            id
        }
    }

    pub fn alloc_val(&mut self, obj: HeapObj) -> Value {
        Value::obj(self.alloc(obj))
    }

    pub fn alloc_str(&mut self, s: impl Into<String>) -> Value {
        self.alloc_val(HeapObj::Str(s.into()))
    }

    /// Registers an existing heap object into the active arena region for bulk reclamation on exit.
    pub fn track_in_arena(&mut self, region_idx: usize, id: ObjId) {
        if let Some(region) = self.arena_regions.get_mut(region_idx) {
            region.push(id);
        }
    }

    pub fn enter_arena(&mut self) -> Value {
        let region_idx = self.arena_regions.len();
        self.arena_regions.push(Vec::new());
        let handle_id = self.alloc(HeapObj::ArenaHandle(region_idx));
        self.track_in_arena(region_idx, handle_id);
        Value::obj(handle_id)
    }

    /// Deterministically reclaims every object allocated in the top arena region in bulk.
    pub fn exit_arena(&mut self) -> usize {
        let Some(ids) = self.arena_regions.pop() else {
            return 0;
        };
        let mut freed = 0usize;
        for id in ids {
            let idx = id.0 as usize;
            if let Some(slot) = self.objects.get_mut(idx) {
                if slot.take().is_some() {
                    self.map_indices.remove(&id);
                    self.free_list.push(id.0);
                    self.live_count = self.live_count.saturating_sub(1);
                    self.reclaimed_count += 1;
                    freed += 1;
                }
            }
        }
        freed
    }

    pub fn arena_count(&self, region_idx: usize) -> usize {
        self.arena_regions
            .get(region_idx)
            .map(|r| r.len().saturating_sub(1))
            .unwrap_or(0)
    }

    #[inline(always)]
    pub fn make_int(&mut self, n: i64) -> Value {
        Value::try_int(n).unwrap_or_else(|| self.alloc_val(HeapObj::BigInt(n)))
    }

    #[inline(always)]
    pub fn get(&self, id: ObjId) -> &HeapObj {
        self.objects[id.0 as usize]
            .as_ref()
            .expect("attempted to access reclaimed arena object")
    }

    #[inline(always)]
    pub fn get_mut(&mut self, id: ObjId) -> &mut HeapObj {
        self.objects[id.0 as usize]
            .as_mut()
            .expect("attempted to mutate reclaimed arena object")
    }

    #[inline(always)]
    pub fn as_int(&self, v: Value) -> Option<i64> {
        if let Some(i) = v.as_int() {
            return Some(i);
        }
        if let Some(id) = v.as_obj() {
            if let HeapObj::BigInt(i) = self.get(id) {
                return Some(*i);
            }
        }
        None
    }

    #[inline(always)]
    pub fn as_number_f64(&self, v: Value) -> Option<f64> {
        if let Some(f) = v.as_float() {
            return Some(f);
        }
        self.as_int(v).map(|i| i as f64)
    }

    pub fn as_str(&self, v: Value) -> Option<&str> {
        let id = v.as_obj()?;
        match self.get(id) {
            HeapObj::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    #[inline]
    pub fn make_map_key(&self, v: Value) -> MapKey {
        if let Some(i) = self.as_int(v) {
            return MapKey::Int(i);
        }
        if let Some(s) = self.as_str(v) {
            return MapKey::Str(s.to_string());
        }
        MapKey::Bits(v.raw_bits())
    }

    /// Looks up a key in a `HeapObj::Map`, building an O(1) hash index automatically for maps > 32 entries.
    pub fn map_find(&mut self, map_id: ObjId, key: Value) -> Option<Value> {
        let len = match self.get(map_id) {
            HeapObj::Map(entries) => entries.len(),
            _ => return None,
        };
        if len <= 32 {
            if let HeapObj::Map(entries) = self.get(map_id) {
                for &(k, v) in entries {
                    if self.values_equal(k, key) {
                        return Some(v);
                    }
                }
            }
            return None;
        }
        if !self.map_indices.contains_key(&map_id) {
            let mut idx_map = HashMap::with_capacity(len * 2);
            if let Some(HeapObj::Map(entries)) = self.objects[map_id.0 as usize].as_ref() {
                for (i, &(k, _)) in entries.iter().enumerate() {
                    idx_map.insert(self.make_map_key(k), i);
                }
            }
            self.map_indices.insert(map_id, idx_map);
        }
        let mk = self.make_map_key(key);
        let pos = self.map_indices.get(&map_id).and_then(|m| m.get(&mk).copied());
        pos.and_then(|p| match self.get(map_id) {
            HeapObj::Map(entries) => entries.get(p).map(|&(_, v)| v),
            _ => None,
        })
    }

    /// Inserts or updates a key-value pair in a `HeapObj::Map` in O(1) amortized time.
    pub fn map_set(&mut self, map_id: ObjId, key: Value, val: Value) {
        let len = match self.get(map_id) {
            HeapObj::Map(entries) => entries.len(),
            _ => return,
        };
        if len < 32 && !self.map_indices.contains_key(&map_id) {
            let mut found = None;
            if let HeapObj::Map(entries) = self.get(map_id) {
                for (i, &(k, _)) in entries.iter().enumerate() {
                    if self.values_equal(k, key) {
                        found = Some(i);
                        break;
                    }
                }
            }
            if let HeapObj::Map(entries) = self.get_mut(map_id) {
                if let Some(pos) = found {
                    entries[pos].1 = val;
                } else {
                    entries.push((key, val));
                }
            }
            return;
        }
        if !self.map_indices.contains_key(&map_id) {
            let mut idx_map = HashMap::with_capacity(len * 2 + 8);
            if let Some(HeapObj::Map(entries)) = self.objects[map_id.0 as usize].as_ref() {
                for (i, &(k, _)) in entries.iter().enumerate() {
                    idx_map.insert(self.make_map_key(k), i);
                }
            }
            self.map_indices.insert(map_id, idx_map);
        }
        let mk = self.make_map_key(key);
        let existing = self.map_indices.get(&map_id).and_then(|m| m.get(&mk).copied());
        if let Some(pos) = existing {
            if let HeapObj::Map(entries) = self.get_mut(map_id) {
                entries[pos].1 = val;
            }
        } else {
            let new_idx = if let HeapObj::Map(entries) = self.get_mut(map_id) {
                let idx = entries.len();
                entries.push((key, val));
                idx
            } else {
                return;
            };
            if let Some(m) = self.map_indices.get_mut(&map_id) {
                m.insert(mk, new_idx);
            }
        }
    }

    pub fn map_invalidate(&mut self, map_id: ObjId) {
        self.map_indices.remove(&map_id);
    }

    pub fn type_name(&self, v: Value) -> String {
        if v.is_nil() {
            return "nil".into();
        }
        if v.is_bool() {
            return "bool".into();
        }
        if v.is_int() {
            return "int".into();
        }
        if v.is_float() {
            return "float".into();
        }
        if v.is_char() {
            return "char".into();
        }
        if let Some(id) = v.as_obj() {
            return match self.get(id) {
                HeapObj::Str(_) => "str".into(),
                HeapObj::BigInt(_) => "int".into(),
                HeapObj::List(_) => "list".into(),
                HeapObj::Tuple(_) => "tuple".into(),
                HeapObj::Map(_) => "map".into(),
                HeapObj::Range { .. } => "range".into(),
                HeapObj::Iterator(_) => "iterator".into(),
                HeapObj::Closure { .. } | HeapObj::NativeFn(_) | HeapObj::BoundMethod { .. } => {
                    "fn".into()
                }
                HeapObj::TypeDef { name, .. } => format!("type({})", name),
                HeapObj::Instance { type_id, .. } => match self.get(*type_id) {
                    HeapObj::TypeDef { name, .. } => name.clone(),
                    _ => "instance".into(),
                },
                HeapObj::EnumVariant { tag, .. } => tag.clone(),
                HeapObj::ResultOk(_) => "Ok".into(),
                HeapObj::ResultErr(_) => "Err".into(),
                HeapObj::ArenaHandle(_) => "Arena".into(),
                HeapObj::Channel(_) => "Channel".into(),
                HeapObj::Task(_) => "Task".into(),
                HeapObj::FileReader(_) => "File".into(),
            };
        }
        "unknown".into()
    }

    pub fn values_equal(&self, a: Value, b: Value) -> bool {
        if a == b {
            if let Some(fa) = a.as_float() {
                return !fa.is_nan();
            }
            return true;
        }
        if let (Some(ia), Some(ib)) = (self.as_int(a), self.as_int(b)) {
            return ia == ib;
        }
        if let (Some(fa), Some(fb)) = (self.as_number_f64(a), self.as_number_f64(b)) {
            return fa == fb;
        }
        if let (Some(ia), Some(ib)) = (a.as_obj(), b.as_obj()) {
            return match (self.get(ia), self.get(ib)) {
                (HeapObj::Str(sa), HeapObj::Str(sb)) => sa == sb,
                (HeapObj::BigInt(xa), HeapObj::BigInt(xb)) => xa == xb,
                (HeapObj::List(la), HeapObj::List(lb))
                | (HeapObj::Tuple(la), HeapObj::Tuple(lb)) => {
                    la.len() == lb.len()
                        && la
                            .iter()
                            .zip(lb.iter())
                            .all(|(&x, &y)| self.values_equal(x, y))
                }
                (HeapObj::ResultOk(x), HeapObj::ResultOk(y))
                | (HeapObj::ResultErr(x), HeapObj::ResultErr(y)) => self.values_equal(*x, *y),
                (
                    HeapObj::EnumVariant {
                        tag: ta,
                        fields: fa,
                    },
                    HeapObj::EnumVariant {
                        tag: tb,
                        fields: fb,
                    },
                ) => {
                    ta == tb
                        && fa.len() == fb.len()
                        && fa
                            .iter()
                            .zip(fb.iter())
                            .all(|(&x, &y)| self.values_equal(x, y))
                }
                _ => false,
            };
        }
        false
    }

    pub fn format_display(&self, v: Value) -> String {
        if let Some(s) = self.as_str(v) {
            return s.to_string();
        }
        self.format_repr(v)
    }

    pub fn format_repr(&self, v: Value) -> String {
        if v.is_nil() {
            return "nil".into();
        }
        if let Some(b) = v.as_bool() {
            return b.to_string();
        }
        if let Some(i) = v.as_int() {
            return i.to_string();
        }
        if let Some(f) = v.as_float() {
            if f.fract() == 0.0 && f.is_finite() {
                return format!("{:.1}", f);
            }
            return f.to_string();
        }
        if let Some(c) = v.as_char() {
            return format!("{}", c);
        }
        if let Some(id) = v.as_obj() {
            return match self.get(id) {
                HeapObj::Str(s) => format!("{:?}", s),
                HeapObj::BigInt(i) => i.to_string(),
                HeapObj::List(items) => {
                    let parts: Vec<String> =
                        items.iter().map(|&x| self.format_repr(x)).collect();
                    format!("[{}]", parts.join(", "))
                }
                HeapObj::Tuple(items) => {
                    let parts: Vec<String> =
                        items.iter().map(|&x| self.format_repr(x)).collect();
                    if items.len() == 1 {
                        format!("({},)", parts[0])
                    } else {
                        format!("({})", parts.join(", "))
                    }
                }
                HeapObj::Map(entries) => {
                    let parts: Vec<String> = entries
                        .iter()
                        .map(|&(k, val)| {
                            format!("{}: {}", self.format_repr(k), self.format_repr(val))
                        })
                        .collect();
                    format!("{{{}}}", parts.join(", "))
                }
                HeapObj::Range {
                    start,
                    end,
                    inclusive,
                } => {
                    if *inclusive {
                        format!("{}..={}", start, end)
                    } else {
                        format!("{}..{}", start, end)
                    }
                }
                HeapObj::Iterator(_) => "<iterator>".into(),
                HeapObj::Closure { proto_idx, .. } => format!("<fn#{}>", proto_idx),
                HeapObj::NativeFn(nf) => format!("<native fn {}>", nf.name),
                HeapObj::BoundMethod { .. } => "<bound method>".into(),
                HeapObj::TypeDef { name, .. } => format!("<type {}>", name),
                HeapObj::Instance { type_id, fields } => {
                    let mut s = String::new();
                    if let HeapObj::TypeDef {
                        name, field_names, ..
                    } = self.get(*type_id)
                    {
                        let _ = write!(s, "{}(", name);
                        for (i, fname) in field_names.iter().enumerate() {
                            if i > 0 {
                                s.push_str(", ");
                            }
                            let fv = fields.get(i).copied().unwrap_or(Value::NIL);
                            let _ = write!(s, "{}: {}", fname, self.format_repr(fv));
                        }
                        s.push(')');
                    } else {
                        s.push_str("<instance>");
                    }
                    s
                }
                HeapObj::EnumVariant { tag, fields } => {
                    if fields.is_empty() {
                        tag.clone()
                    } else {
                        let ps: Vec<String> =
                            fields.iter().map(|&x| self.format_repr(x)).collect();
                        format!("{}({})", tag, ps.join(", "))
                    }
                }
                HeapObj::ResultOk(inner) => format!("Ok({})", self.format_repr(*inner)),
                HeapObj::ResultErr(inner) => format!("Err({})", self.format_repr(*inner)),
                HeapObj::ArenaHandle(idx) => format!("<arena#{}>", idx),
                HeapObj::Channel(_) => "<channel>".into(),
                HeapObj::Task(_) => "<task>".into(),
                HeapObj::FileReader(_) => "<file>".into(),
            };
        }
        "<unknown>".into()
    }
}
