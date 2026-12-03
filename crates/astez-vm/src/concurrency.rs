use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use crate::heap::{Heap, HeapObj};
use crate::value::{ObjId, Value};
use crate::vm::RuntimeError;

/// Thread-safe, self-contained value transferred across `chan` channels and `spawn` task boundaries.
/// Guarantees zero data races and zero shared mutable heap state across OS threads.
#[derive(Debug, Clone)]
pub enum SendValue {
    Nil,
    Bool(bool),
    Int(i64),
    UInt(u64),
    Float(f64),
    Char(char),
    Str(String),
    List(Vec<SendValue>),
    Tuple(Vec<SendValue>),
    Map(Vec<(SendValue, SendValue)>),
    ResultOk(Box<SendValue>),
    ResultErr(Box<SendValue>),
    EnumVariant { tag: String, fields: Vec<SendValue> },
    Instance {
        type_name: String,
        field_names: Vec<String>,
        fields: Vec<SendValue>,
    },
    /// Zero-upvalue function/constructor closure transferred by prototype index (e.g. enum constructors).
    ClosureProto(usize),
    Channel(ChannelHandle),
}

#[derive(Debug, Default)]
struct ChannelInner {
    queue: VecDeque<SendValue>,
    closed: bool,
}

/// Thread-safe MPMC message channel backed by `Mutex + Condvar`.
#[derive(Debug, Clone)]
pub struct ChannelHandle {
    inner: Arc<(Mutex<ChannelInner>, Condvar)>,
}

impl Default for ChannelHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl ChannelHandle {
    pub fn new() -> Self {
        Self {
            inner: Arc::new((Mutex::new(ChannelInner::default()), Condvar::new())),
        }
    }

    pub fn send(&self, val: SendValue) -> Result<(), RuntimeError> {
        let (lock, cvar) = &*self.inner;
        let mut guard = lock
            .lock()
            .map_err(|_| RuntimeError::new("channel mutex poisoned"))?;
        if guard.closed {
            return Err(RuntimeError::new("cannot send on a closed channel"));
        }
        guard.queue.push_back(val);
        cvar.notify_one();
        Ok(())
    }

    pub fn recv(&self) -> Result<Option<SendValue>, RuntimeError> {
        let (lock, cvar) = &*self.inner;
        let mut guard = lock
            .lock()
            .map_err(|_| RuntimeError::new("channel mutex poisoned"))?;
        loop {
            if let Some(v) = guard.queue.pop_front() {
                return Ok(Some(v));
            }
            if guard.closed {
                return Ok(None);
            }
            guard = cvar
                .wait(guard)
                .map_err(|_| RuntimeError::new("channel mutex poisoned"))?;
        }
    }

    pub fn try_recv(&self) -> Result<Option<SendValue>, RuntimeError> {
        let (lock, _) = &*self.inner;
        let mut guard = lock
            .lock()
            .map_err(|_| RuntimeError::new("channel mutex poisoned"))?;
        Ok(guard.queue.pop_front())
    }

    pub fn close(&self) -> Result<(), RuntimeError> {
        let (lock, cvar) = &*self.inner;
        let mut guard = lock
            .lock()
            .map_err(|_| RuntimeError::new("channel mutex poisoned"))?;
        guard.closed = true;
        cvar.notify_all();
        Ok(())
    }

    pub fn len(&self) -> usize {
        let (lock, _) = &*self.inner;
        lock.lock().map(|g| g.queue.len()).unwrap_or(0)
    }
}

/// Handle to a spawned concurrent OS task returning a [`SendValue`].
#[derive(Debug, Clone)]
pub struct TaskHandle {
    handle: Arc<Mutex<Option<JoinHandle<Result<SendValue, RuntimeError>>>>>,
    cached: Arc<Mutex<Option<SendValue>>>,
}

impl TaskHandle {
    pub fn new(handle: JoinHandle<Result<SendValue, RuntimeError>>) -> Self {
        Self {
            handle: Arc::new(Mutex::new(Some(handle))),
            cached: Arc::new(Mutex::new(None)),
        }
    }

    pub fn join(&self) -> Result<SendValue, RuntimeError> {
        if let Ok(c) = self.cached.lock() {
            if let Some(val) = c.clone() {
                return Ok(val);
            }
        }
        let handle = self
            .handle
            .lock()
            .map_err(|_| RuntimeError::new("task handle mutex poisoned"))?
            .take();
        if let Some(h) = handle {
            let res = h
                .join()
                .map_err(|_| RuntimeError::new("spawned task panicked"))??;
            if let Ok(mut c) = self.cached.lock() {
                *c = Some(res.clone());
            }
            Ok(res)
        } else {
            Ok(SendValue::Nil)
        }
    }
}

impl SendValue {
    /// Converts a VM [`Value`] into a thread-safe [`SendValue`].
    pub fn from_value(heap: &Heap, val: Value) -> Result<Self, RuntimeError> {
        if val.is_nil() {
            return Ok(SendValue::Nil);
        }
        if let Some(b) = val.as_bool() {
            return Ok(SendValue::Bool(b));
        }
        if let Some(i) = val.as_int() {
            return Ok(SendValue::Int(i));
        }
        if let Some(f) = val.as_float() {
            return Ok(SendValue::Float(f));
        }
        if let Some(c) = val.as_char() {
            return Ok(SendValue::Char(c));
        }
        let Some(id) = val.as_obj() else {
            return Ok(SendValue::Nil);
        };
        let obj = heap
            .try_get(id)
            .ok_or_else(|| RuntimeError::new("use-after-free: arena object was reclaimed on scope exit"))?;
        match obj {
            HeapObj::Str(s) => Ok(SendValue::Str(s.clone())),
            HeapObj::BigInt(i) => Ok(SendValue::Int(*i)),
            HeapObj::BigUInt(u) => Ok(SendValue::UInt(*u)),
            HeapObj::List(xs) => {
                let mut out = Vec::with_capacity(xs.len());
                for &x in xs {
                    out.push(Self::from_value(heap, x)?);
                }
                Ok(SendValue::List(out))
            }
            HeapObj::Tuple(xs) => {
                let mut out = Vec::with_capacity(xs.len());
                for &x in xs {
                    out.push(Self::from_value(heap, x)?);
                }
                Ok(SendValue::Tuple(out))
            }
            HeapObj::Map(entries) => {
                let mut out = Vec::with_capacity(entries.len());
                for &(k, v) in entries {
                    out.push((Self::from_value(heap, k)?, Self::from_value(heap, v)?));
                }
                Ok(SendValue::Map(out))
            }
            HeapObj::ResultOk(inner) => {
                Ok(SendValue::ResultOk(Box::new(Self::from_value(heap, *inner)?)))
            }
            HeapObj::ResultErr(inner) => {
                Ok(SendValue::ResultErr(Box::new(Self::from_value(heap, *inner)?)))
            }
            HeapObj::EnumVariant { tag, fields } => {
                let mut fs = Vec::with_capacity(fields.len());
                for &f in fields {
                    fs.push(Self::from_value(heap, f)?);
                }
                Ok(SendValue::EnumVariant {
                    tag: tag.clone(),
                    fields: fs,
                })
            }
            HeapObj::Instance { type_id, fields } => {
                let (type_name, field_names) = match heap.get(*type_id) {
                    HeapObj::TypeDef {
                        name, field_names, ..
                    } => (name.clone(), field_names.clone()),
                    _ => (String::from("<instance>"), Vec::new()),
                };
                let mut fs = Vec::with_capacity(fields.len());
                for &f in fields {
                    fs.push(Self::from_value(heap, f)?);
                }
                Ok(SendValue::Instance {
                    type_name,
                    field_names,
                    fields: fs,
                })
            }
            HeapObj::Closure {
                proto_idx,
                upvalues,
            } if upvalues.is_empty() => Ok(SendValue::ClosureProto(*proto_idx)),
            HeapObj::Channel(ch) => Ok(SendValue::Channel(ch.clone())),
            other => Err(RuntimeError::new(format!(
                "cannot send value `{:?}` across threads",
                other
            ))),
        }
    }

    /// Materializes a [`SendValue`] onto a target VM's [`Heap`].
    pub fn into_value(self, heap: &mut Heap) -> Value {
        let empty = HashMap::new();
        self.into_value_with_types(heap, &empty)
    }

    /// Materializes a [`SendValue`] onto a target VM's [`Heap`], resolving struct [`TypeDef`]s
    /// by name so `on Type { ... }` methods stay attached to transferred instances.
    pub fn into_value_with_types(
        self,
        heap: &mut Heap,
        type_lookup: &HashMap<String, ObjId>,
    ) -> Value {
        match self {
            SendValue::Nil => Value::NIL,
            SendValue::Bool(b) => Value::bool(b),
            SendValue::Int(i) => heap.make_int(i),
            SendValue::UInt(u) => heap.make_uint(u),
            SendValue::Float(f) => Value::float(f),
            SendValue::Char(c) => Value::char(c),
            SendValue::Str(s) => heap.alloc_str(s),
            SendValue::List(xs) => {
                let vs = xs
                    .into_iter()
                    .map(|x| x.into_value_with_types(heap, type_lookup))
                    .collect();
                heap.alloc_val(HeapObj::List(vs))
            }
            SendValue::Tuple(xs) => {
                let vs = xs
                    .into_iter()
                    .map(|x| x.into_value_with_types(heap, type_lookup))
                    .collect();
                heap.alloc_val(HeapObj::Tuple(vs))
            }
            SendValue::Map(entries) => {
                let vs = entries
                    .into_iter()
                    .map(|(k, v)| {
                        (
                            k.into_value_with_types(heap, type_lookup),
                            v.into_value_with_types(heap, type_lookup),
                        )
                    })
                    .collect();
                heap.alloc_val(HeapObj::Map(vs))
            }
            SendValue::ResultOk(inner) => {
                let v = inner.into_value_with_types(heap, type_lookup);
                heap.alloc_val(HeapObj::ResultOk(v))
            }
            SendValue::ResultErr(inner) => {
                let v = inner.into_value_with_types(heap, type_lookup);
                heap.alloc_val(HeapObj::ResultErr(v))
            }
            SendValue::EnumVariant { tag, fields } => {
                let fs = fields
                    .into_iter()
                    .map(|f| f.into_value_with_types(heap, type_lookup))
                    .collect();
                heap.alloc_val(HeapObj::EnumVariant { tag, fields: fs })
            }
            SendValue::Instance {
                type_name,
                field_names,
                fields,
            } => {
                let type_id = if let Some(&tid) = type_lookup.get(&type_name) {
                    tid
                } else {
                    let defaults = vec![None; field_names.len()];
                    let td_val = heap.alloc_val(HeapObj::TypeDef {
                        name: type_name,
                        field_names,
                        defaults,
                        methods: HashMap::new(),
                    });
                    td_val.as_obj().unwrap()
                };
                let fs = fields
                    .into_iter()
                    .map(|f| f.into_value_with_types(heap, type_lookup))
                    .collect();
                heap.alloc_val(HeapObj::Instance {
                    type_id,
                    fields: fs,
                })
            }
            SendValue::ClosureProto(proto_idx) => heap.alloc_val(HeapObj::Closure {
                proto_idx,
                upvalues: Vec::new(),
            }),
            SendValue::Channel(ch) => heap.alloc_val(HeapObj::Channel(ch)),
        }
    }
}
