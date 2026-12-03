use std::collections::HashMap;
use std::fmt;
use std::time::Instant;

use astez_bytecode::{CompiledModule, Constant, FnProto, Instr, OpCode};

use crate::concurrency::{SendValue, TaskHandle};
use crate::heap::{Heap, HeapObj, IterState, NativeFunc, UpvalId, Upvalue};
use crate::std_extra;
use crate::stdlib;
use crate::value::{ObjId, Value};

#[derive(Debug, Clone)]
pub struct RuntimeError {
    pub message: String,
    pub stack_trace: Vec<String>,
}

impl RuntimeError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stack_trace: Vec::new(),
        }
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "runtime error: {}", self.message)?;
        for frame in &self.stack_trace {
            writeln!(f, "  in {}", frame)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct CallFrame {
    proto_idx: usize,
    closure_id: Option<ObjId>,
    base: usize,
    pc: usize,
    ret_reg: usize,
}

/// High-speed register-based bytecode VM with 64-bit NaN-boxing, O(1) indexed global slots,
/// deterministic `with arena` heap reclamation, and native `Result !` error propagation.
pub struct Vm {
    pub heap: Heap,
    protos: Vec<FnProto>,
    global_slots: Vec<Value>,
    global_names: Vec<String>,
    global_name_to_slot: HashMap<String, u16>,
    stack: Vec<Value>,
    frames: Vec<CallFrame>,
    upvalues: Vec<Upvalue>,
    open_upvals: Vec<(usize, UpvalId)>,
    start_instant: Instant,
    output_capture: Option<Vec<String>>,
}

impl Default for Vm {
    fn default() -> Self {
        Self::new()
    }
}

impl Vm {
    pub fn new() -> Self {
        let mut vm = Self {
            heap: Heap::new(),
            protos: Vec::new(),
            global_slots: Vec::with_capacity(64),
            global_names: Vec::with_capacity(64),
            global_name_to_slot: HashMap::new(),
            stack: Vec::with_capacity(4096),
            frames: Vec::with_capacity(128),
            upvalues: Vec::new(),
            open_upvals: Vec::new(),
            start_instant: Instant::now(),
            output_capture: None,
        };
        stdlib::register_stdlib(&mut vm);
        vm
    }

    pub fn enable_output_capture(&mut self) {
        self.output_capture = Some(Vec::new());
    }

    pub fn take_captured_output(&mut self) -> Vec<String> {
        self.output_capture
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    pub fn write_output(&mut self, line: &str) {
        if let Some(buf) = &mut self.output_capture {
            buf.push(line.to_string());
        } else {
            println!("{}", line);
        }
    }

    pub fn elapsed_secs(&self) -> f64 {
        self.start_instant.elapsed().as_secs_f64()
    }

    pub fn elapsed_ms(&self) -> i64 {
        self.start_instant.elapsed().as_millis() as i64
    }

    fn intern_global_slot(&mut self, name: &str) -> u16 {
        if let Some(&slot) = self.global_name_to_slot.get(name) {
            return slot;
        }
        let slot = self.global_slots.len() as u16;
        self.global_slots.push(Value::UNINIT);
        self.global_names.push(name.to_string());
        self.global_name_to_slot.insert(name.to_string(), slot);
        slot
    }

    pub fn define_global(&mut self, name: impl Into<String>, value: Value) {
        let name = name.into();
        let slot = self.intern_global_slot(&name);
        self.global_slots[slot as usize] = value;
    }

    pub fn define_native(
        &mut self,
        name: &'static str,
        func: fn(&mut Vm, &[Value]) -> Result<Value, RuntimeError>,
    ) {
        let val = self
            .heap
            .alloc_val(HeapObj::NativeFn(NativeFunc { name, func }));
        self.define_global(name, val);
    }

    /// Spawns a closure on a real OS thread with its own isolated child VM (zero shared mutable
    /// heap state, zero data races). Transfers captured upvalues, global closures/channels/values,
    /// and arguments safely across the thread boundary.
    pub fn spawn_closure(
        &self,
        callee: Value,
        args: &[Value],
    ) -> Result<TaskHandle, RuntimeError> {
        let Some(id) = callee.as_obj() else {
            return Err(RuntimeError::new("`spawn` requires a function or lambda"));
        };
        let (target_proto, upval_ids) = match self.heap.get(id) {
            HeapObj::Closure {
                proto_idx,
                upvalues,
            } => (*proto_idx, upvalues.clone()),
            _ => return Err(RuntimeError::new("`spawn` requires an Astez function or lambda")),
        };

        let mut send_upvals = Vec::with_capacity(upval_ids.len());
        for uid in upval_ids {
            let v = match self.upvalues[uid.0] {
                Upvalue::Open(slot) => self.stack[slot],
                Upvalue::Closed(v) => v,
            };
            send_upvals.push(SendValue::from_value(&self.heap, v)?);
        }

        let mut send_args = Vec::with_capacity(args.len());
        for &a in args {
            send_args.push(SendValue::from_value(&self.heap, a)?);
        }

        // Snapshot global slots: transfer builtins, closures, TypeDefs (including mangled module
        // struct constructors & methods), Enum namespaces, and SendValues cleanly across threads.
        enum GlobalSnap {
            KeepBuiltin,
            Closure(usize),
            TypeDef {
                name: String,
                field_names: Vec<String>,
                defaults: Vec<Option<SendValue>>,
                methods: Vec<(String, usize)>,
            },
            Val(SendValue),
            Uninit,
        }
        let mut global_snaps = Vec::with_capacity(self.global_slots.len());
        for (slot_idx, &v) in self.global_slots.iter().enumerate() {
            let name = &self.global_names[slot_idx];
            if v.is_uninit() {
                global_snaps.push((name.clone(), GlobalSnap::Uninit));
            } else if let Some(oid) = v.as_obj() {
                match self.heap.get(oid) {
                    HeapObj::NativeFn(_) => {
                        global_snaps.push((name.clone(), GlobalSnap::KeepBuiltin));
                    }
                    HeapObj::Closure { proto_idx, upvalues } if upvalues.is_empty() => {
                        global_snaps.push((name.clone(), GlobalSnap::Closure(*proto_idx)));
                    }
                    HeapObj::TypeDef {
                        name: tname,
                        field_names,
                        defaults,
                        methods,
                    } => {
                        let snap_defaults: Vec<Option<SendValue>> = defaults
                            .iter()
                            .map(|opt| opt.and_then(|d| SendValue::from_value(&self.heap, d).ok()))
                            .collect();
                        let mut snap_methods = Vec::with_capacity(methods.len());
                        for (mname, &mval) in methods {
                            if let Some(moid) = mval.as_obj() {
                                if let HeapObj::Closure { proto_idx, .. } = self.heap.get(moid) {
                                    snap_methods.push((mname.clone(), *proto_idx));
                                }
                            }
                        }
                        global_snaps.push((
                            name.clone(),
                            GlobalSnap::TypeDef {
                                name: tname.clone(),
                                field_names: field_names.clone(),
                                defaults: snap_defaults,
                                methods: snap_methods,
                            },
                        ));
                    }
                    HeapObj::Map(_)
                        if matches!(
                            name.as_str(),
                            "math" | "time" | "fs" | "json" | "os" | "http"
                        ) =>
                    {
                        global_snaps.push((name.clone(), GlobalSnap::KeepBuiltin));
                    }
                    _ => {
                        if let Ok(sv) = SendValue::from_value(&self.heap, v) {
                            global_snaps.push((name.clone(), GlobalSnap::Val(sv)));
                        } else {
                            global_snaps.push((name.clone(), GlobalSnap::Uninit));
                        }
                    }
                }
            } else if let Ok(sv) = SendValue::from_value(&self.heap, v) {
                global_snaps.push((name.clone(), GlobalSnap::Val(sv)));
            } else {
                global_snaps.push((name.clone(), GlobalSnap::Uninit));
            }
        }

        let protos_clone = self.protos.clone();

        let join = std::thread::spawn(move || -> Result<SendValue, RuntimeError> {
            let mut child = Vm::new();
            child.protos = protos_clone;

            // Rebuild global table preserving exact slot indices used in the compiled bytecode!
            let builtin_snapshot: HashMap<String, Value> = child
                .global_names
                .iter()
                .enumerate()
                .map(|(i, n)| (n.clone(), child.global_slots[i]))
                .collect();

            child.global_slots.clear();
            child.global_names.clear();
            child.global_name_to_slot.clear();

            // Pass 1: materialize builtins, closures, and TypeDefs (collect type_lookup first)
            let mut type_lookup: HashMap<String, ObjId> = HashMap::new();
            let mut deferred_vals: Vec<(usize, SendValue)> = Vec::new();

            for (slot_idx, (name, snap)) in global_snaps.into_iter().enumerate() {
                let val = match snap {
                    GlobalSnap::KeepBuiltin => builtin_snapshot
                        .get(&name)
                        .copied()
                        .unwrap_or(Value::UNINIT),
                    GlobalSnap::Closure(pidx) => child.heap.alloc_val(HeapObj::Closure {
                        proto_idx: pidx,
                        upvalues: Vec::new(),
                    }),
                    GlobalSnap::TypeDef {
                        name: tname,
                        field_names,
                        defaults,
                        methods,
                    } => {
                        let mat_defaults: Vec<Option<Value>> = defaults
                            .into_iter()
                            .map(|opt| opt.map(|sv| sv.into_value(&mut child.heap)))
                            .collect();
                        let mut mat_methods = HashMap::with_capacity(methods.len());
                        for (mname, pidx) in methods {
                            let clos = child.heap.alloc_val(HeapObj::Closure {
                                proto_idx: pidx,
                                upvalues: Vec::new(),
                            });
                            mat_methods.insert(mname, clos);
                        }
                        let td_val = child.heap.alloc_val(HeapObj::TypeDef {
                            name: tname.clone(),
                            field_names,
                            defaults: mat_defaults,
                            methods: mat_methods,
                        });
                        if let Some(tid) = td_val.as_obj() {
                            type_lookup.insert(tname, tid);
                            type_lookup.insert(name.clone(), tid);
                        }
                        td_val
                    }
                    GlobalSnap::Val(sv) => {
                        deferred_vals.push((slot_idx, sv));
                        Value::UNINIT
                    }
                    GlobalSnap::Uninit => Value::UNINIT,
                };
                child.global_names.push(name.clone());
                child.global_slots.push(val);
                child.global_name_to_slot.insert(name, slot_idx as u16);
            }

            // Pass 2: materialize global SendValues with resolved TypeDef lookup
            for (slot_idx, sv) in deferred_vals {
                child.global_slots[slot_idx] = sv.into_value_with_types(&mut child.heap, &type_lookup);
            }

            let mut child_upvals = Vec::with_capacity(send_upvals.len());
            for sv in send_upvals {
                let v = sv.into_value_with_types(&mut child.heap, &type_lookup);
                let uid = UpvalId(child.upvalues.len());
                child.upvalues.push(Upvalue::Closed(v));
                child_upvals.push(uid);
            }

            let clos = child.heap.alloc_val(HeapObj::Closure {
                proto_idx: target_proto,
                upvalues: child_upvals,
            });
            let c_args: Vec<Value> = send_args
                .into_iter()
                .map(|a| a.into_value_with_types(&mut child.heap, &type_lookup))
                .collect();

            match child.call_value(clos, &c_args) {
                Ok(result) => match SendValue::from_value(&child.heap, result) {
                    Ok(sv) => Ok(sv),
                    Err(err) => {
                        eprintln!("[astez spawn error] {}", err);
                        Err(err)
                    }
                },
                Err(err) => {
                    eprintln!("[astez spawn error] {}", err);
                    Err(err)
                }
            }
        });

        Ok(TaskHandle::new(join))
    }

    /// Materializes a [`SendValue`] onto this VM's heap while reattaching live `TypeDef`
    /// descriptors so transferred struct instances preserve their `on` methods.
    pub fn materialize_send_value(&mut self, sv: SendValue) -> Value {
        let mut type_lookup = HashMap::new();
        for (idx, &v) in self.global_slots.iter().enumerate() {
            if let Some(oid) = v.as_obj() {
                if let HeapObj::TypeDef { name, .. } = self.heap.get(oid) {
                    type_lookup.insert(name.clone(), oid);
                    type_lookup.insert(self.global_names[idx].clone(), oid);
                }
            }
        }
        sv.into_value_with_types(&mut self.heap, &type_lookup)
    }

    /// Runs a cycle-safe Mark-Sweep garbage collection pass using all live VM roots
    /// (operand stack, global slots, active call-frame closures, and closed upvalues).
    pub fn collect_garbage(&mut self) -> usize {
        let mut root_vals =
            Vec::with_capacity(self.stack.len() + self.global_slots.len() + self.upvalues.len());
        root_vals.extend_from_slice(&self.stack);
        root_vals.extend_from_slice(&self.global_slots);
        for up in &self.upvalues {
            if let Upvalue::Closed(v) = *up {
                root_vals.push(v);
            }
        }
        let mut root_objs = Vec::with_capacity(self.frames.len());
        for frame in &self.frames {
            if let Some(cid) = frame.closure_id {
                root_objs.push(cid);
            }
        }
        self.heap.collect_garbage(&root_vals, &root_objs)
    }

    /// Returns names of all global `test_*` functions currently defined in the VM.
    pub fn list_test_functions(&self) -> Vec<(String, Value)> {
        let mut tests = Vec::new();
        for (idx, name) in self.global_names.iter().enumerate() {
            if name.starts_with("test_") {
                let val = self.global_slots[idx];
                if !val.is_uninit() {
                    tests.push((name.clone(), val));
                }
            }
        }
        tests
    }

    /// Loads a [`CompiledModule`], remapping module-local global indices to O(1) VM global slots
    /// once at load time, and runs its entry chunk.
    pub fn run_module(&mut self, mut module: CompiledModule) -> Result<Value, RuntimeError> {
        let slot_remap: Vec<u16> = module
            .global_names
            .iter()
            .map(|name| self.intern_global_slot(name))
            .collect();

        let proto_offset = self.protos.len();
        for proto in &mut module.protos {
            for c in &mut proto.constants {
                if let Constant::Proto(idx) = c {
                    *idx += proto_offset;
                }
            }
            for instr in &mut proto.code {
                let op = instr.opcode();
                if matches!(op, OpCode::GetGlobal | OpCode::SetGlobal) {
                    let vm_slot = slot_remap[instr.bx() as usize];
                    *instr = Instr::abx(op, instr.a(), vm_slot);
                }
            }
        }
        let main_idx = module.main_proto + proto_offset;
        self.protos.extend(module.protos);

        let base = self.stack.len();
        let max_regs = self.protos[main_idx].max_regs as usize;
        self.stack.resize(base + max_regs.max(1), Value::NIL);

        let target_depth = self.frames.len();
        self.frames.push(CallFrame {
            proto_idx: main_idx,
            closure_id: None,
            base,
            pc: 0,
            ret_reg: base,
        });

        let result = self.run_until_depth(target_depth);
        match result {
            Ok(val) => {
                self.stack.truncate(base);
                Ok(val)
            }
            Err(mut err) => {
                while self.frames.len() > target_depth {
                    let frame = self.frames.pop().unwrap();
                    err.stack_trace.push(self.protos[frame.proto_idx].name.clone());
                }
                self.stack.truncate(base);
                Err(err)
            }
        }
    }

    pub fn call_value(&mut self, callee: Value, args: &[Value]) -> Result<Value, RuntimeError> {
        let Some(id) = callee.as_obj() else {
            return Err(RuntimeError::new(format!(
                "value of type `{}` is not callable",
                self.heap.type_name(callee)
            )));
        };

        let obj_val = self
            .heap
            .try_get(id)
            .cloned()
            .ok_or_else(|| RuntimeError::new("use-after-free: arena object was reclaimed on scope exit"))?;
        match obj_val {
            HeapObj::NativeFn(nf) => (nf.func)(self, args),
            HeapObj::BoundMethod { receiver, method } => {
                let mut full_args = Vec::with_capacity(args.len() + 1);
                full_args.push(receiver);
                full_args.extend_from_slice(args);
                self.call_value(method, &full_args)
            }
            HeapObj::TypeDef {
                name,
                field_names,
                defaults,
                ..
            } => {
                if args.len() > field_names.len() {
                    return Err(RuntimeError::new(format!(
                        "type `{}` has {} field(s), got {}",
                        name,
                        field_names.len(),
                        args.len()
                    )));
                }
                let mut fields: Vec<Value> = defaults
                    .iter()
                    .map(|d| d.unwrap_or(Value::NIL))
                    .collect();
                for (i, &arg) in args.iter().enumerate() {
                    fields[i] = arg;
                }
                Ok(self.heap.alloc_val(HeapObj::Instance {
                    type_id: id,
                    fields,
                }))
            }
            HeapObj::Closure { proto_idx, .. } => {
                let proto = &self.protos[proto_idx];
                if args.len() < proto.min_arity as usize || args.len() > proto.arity as usize {
                    return Err(RuntimeError::new(format!(
                        "function `{}` expects {}..={} argument(s), got {}",
                        proto.name,
                        proto.min_arity,
                        proto.arity,
                        args.len()
                    )));
                }

                let base = self.stack.len();
                let reg_count = (proto.max_regs as usize).max(proto.arity as usize).max(1);
                self.stack.resize(base + reg_count, Value::NIL);
                for (i, &arg) in args.iter().enumerate() {
                    self.stack[base + i] = arg;
                }

                let target_depth = self.frames.len();
                self.frames.push(CallFrame {
                    proto_idx,
                    closure_id: Some(id),
                    base,
                    pc: 0,
                    ret_reg: base,
                });

                let res = self.run_until_depth(target_depth);
                self.stack.truncate(base);
                res
            }
            _ => Err(RuntimeError::new(format!(
                "value of type `{}` is not callable",
                self.heap.type_name(callee)
            ))),
        }
    }

    fn call_named(
        &mut self,
        callee: Value,
        pairs: &[(Value, Value)],
    ) -> Result<Value, RuntimeError> {
        let Some(id) = callee.as_obj() else {
            return Err(RuntimeError::new("named call target is not callable"));
        };

        let obj_val = self
            .heap
            .try_get(id)
            .cloned()
            .ok_or_else(|| RuntimeError::new("use-after-free: arena object was reclaimed on scope exit"))?;
        match obj_val {
            HeapObj::TypeDef {
                name,
                field_names,
                defaults,
                ..
            } => {
                let mut fields: Vec<Value> = defaults
                    .iter()
                    .map(|d| d.unwrap_or(Value::NIL))
                    .collect();
                for (i, &(k, v)) in pairs.iter().enumerate() {
                    if k.is_nil() {
                        if i < fields.len() {
                            fields[i] = v;
                        }
                    } else if let Some(fname) = self.heap.as_str(k) {
                        if let Some(pos) = field_names.iter().position(|n| n == fname) {
                            fields[pos] = v;
                        } else {
                            return Err(RuntimeError::new(format!(
                                "type `{}` has no field `{}`",
                                name, fname
                            )));
                        }
                    }
                }
                Ok(self.heap.alloc_val(HeapObj::Instance {
                    type_id: id,
                    fields,
                }))
            }
            HeapObj::Closure { proto_idx, .. } => {
                let param_names = self.protos[proto_idx].param_names.clone();
                let arity = self.protos[proto_idx].arity as usize;
                let mut args = vec![Value::NIL; arity];
                for (i, &(k, v)) in pairs.iter().enumerate() {
                    if k.is_nil() {
                        if i < arity {
                            args[i] = v;
                        }
                    } else if let Some(pname) = self.heap.as_str(k) {
                        if let Some(pos) = param_names.iter().position(|n| n == pname) {
                            args[pos] = v;
                        } else {
                            return Err(RuntimeError::new(format!(
                                "function `{}` has no parameter `{}`",
                                self.protos[proto_idx].name, pname
                            )));
                        }
                    }
                }
                self.call_value(callee, &args)
            }
            _ => {
                let positional: Vec<Value> = pairs.iter().map(|&(_, v)| v).collect();
                self.call_value(callee, &positional)
            }
        }
    }

    fn capture_upvalue(&mut self, stack_slot: usize) -> UpvalId {
        for &(slot, id) in &self.open_upvals {
            if slot == stack_slot {
                return id;
            }
        }
        let id = UpvalId(self.upvalues.len());
        self.upvalues.push(Upvalue::Open(stack_slot));
        self.open_upvals.push((stack_slot, id));
        id
    }

    fn close_upvalues_from(&mut self, min_slot: usize) {
        let mut i = 0;
        while i < self.open_upvals.len() {
            let (slot, id) = self.open_upvals[i];
            if slot >= min_slot {
                let val = self.stack[slot];
                self.upvalues[id.0] = Upvalue::Closed(val);
                self.open_upvals.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn constant_to_value(&mut self, constant: &Constant) -> Value {
        match constant {
            Constant::Int(v) => self.heap.make_int(*v),
            Constant::UInt(v) => self.heap.make_uint(*v),
            Constant::Float(v) => Value::float(*v),
            Constant::Bool(b) => Value::bool(*b),
            Constant::Nil => Value::NIL,
            Constant::Char(c) => Value::char(*c),
            Constant::Str(s) => self.heap.alloc_str(s.clone()),
            Constant::Proto(_) | Constant::TypeDesc(_) => Value::NIL,
        }
    }

    fn run_until_depth(&mut self, target_depth: usize) -> Result<Value, RuntimeError> {
        loop {
            let frame_idx = self.frames.len() - 1;
            let (proto_idx, base, pc) = {
                let f = &mut self.frames[frame_idx];
                let pc = f.pc;
                f.pc += 1;
                (f.proto_idx, f.base, pc)
            };

            let instr = self.protos[proto_idx].code[pc];
            let op = instr.opcode();

            match op {
                OpCode::Move => {
                    let val = self.stack[base + instr.b() as usize];
                    self.stack[base + instr.a() as usize] = val;
                }
                OpCode::LoadNil => {
                    self.stack[base + instr.a() as usize] = Value::NIL;
                }
                OpCode::LoadBool => {
                    self.stack[base + instr.a() as usize] = Value::bool(instr.b() != 0);
                }
                OpCode::LoadInt => {
                    let v = Value::try_int(instr.sbx() as i64).unwrap();
                    self.stack[base + instr.a() as usize] = v;
                }
                OpCode::LoadConst => {
                    let c = self.protos[proto_idx].constants[instr.bx() as usize].clone();
                    let v = self.constant_to_value(&c);
                    self.stack[base + instr.a() as usize] = v;
                }
                // O(1) indexed global array load — zero hashing!
                OpCode::GetGlobal => {
                    let slot = instr.bx() as usize;
                    let val = self.global_slots[slot];
                    if val.is_uninit() {
                        return Err(RuntimeError::new(format!(
                            "undefined variable `{}`",
                            self.global_names[slot]
                        )));
                    }
                    self.stack[base + instr.a() as usize] = val;
                }
                OpCode::SetGlobal => {
                    let slot = instr.bx() as usize;
                    self.global_slots[slot] = self.stack[base + instr.a() as usize];
                }
                OpCode::GetUpval => {
                    let closure_id = self.frames[frame_idx]
                        .closure_id
                        .expect("GetUpval outside closure");
                    let up_id = match self.heap.get(closure_id) {
                        HeapObj::Closure { upvalues, .. } => upvalues[instr.b() as usize],
                        _ => unreachable!(),
                    };
                    let val = match self.upvalues[up_id.0] {
                        Upvalue::Open(slot) => self.stack[slot],
                        Upvalue::Closed(v) => v,
                    };
                    self.stack[base + instr.a() as usize] = val;
                }
                OpCode::SetUpval => {
                    let closure_id = self.frames[frame_idx]
                        .closure_id
                        .expect("SetUpval outside closure");
                    let up_id = match self.heap.get(closure_id) {
                        HeapObj::Closure { upvalues, .. } => upvalues[instr.b() as usize],
                        _ => unreachable!(),
                    };
                    let val = self.stack[base + instr.a() as usize];
                    match &mut self.upvalues[up_id.0] {
                        Upvalue::Open(slot) => self.stack[*slot] = val,
                        Upvalue::Closed(v) => *v = val,
                    }
                }
                OpCode::CloseUpvals => {
                    self.close_upvalues_from(base + instr.a() as usize);
                }
                OpCode::Closure => {
                    let child_proto_idx =
                        match self.protos[proto_idx].constants[instr.bx() as usize] {
                            Constant::Proto(p) => p,
                            _ => unreachable!(),
                        };
                    let descs = self.protos[child_proto_idx].upvalues.clone();
                    let enclosing_closure = self.frames[frame_idx].closure_id;
                    let mut captured = Vec::with_capacity(descs.len());
                    for desc in descs {
                        if desc.is_local {
                            captured.push(self.capture_upvalue(base + desc.index as usize));
                        } else {
                            let enc_id = enclosing_closure.expect("missing enclosing closure");
                            let up_id = match self.heap.get(enc_id) {
                                HeapObj::Closure { upvalues, .. } => upvalues[desc.index as usize],
                                _ => unreachable!(),
                            };
                            captured.push(up_id);
                        }
                    }
                    let clos = self.heap.alloc_val(HeapObj::Closure {
                        proto_idx: child_proto_idx,
                        upvalues: captured,
                    });
                    self.stack[base + instr.a() as usize] = clos;
                }
                // Immediate integer fast paths (1 instruction, NaN-boxed i48!)
                OpCode::AddImm => {
                    let lv = self.stack[base + instr.b() as usize];
                    let imm = instr.c() as i8 as i64;
                    let res = if let Some(u) = self.heap.as_uint(lv) {
                        self.heap.make_uint(u.wrapping_add(imm as u64))
                    } else if let Some(a) = self.heap.as_int(lv) {
                        Value::try_int(a.wrapping_add(imm))
                            .unwrap_or_else(|| self.heap.make_int(a.wrapping_add(imm)))
                    } else if let Some(a) = self.heap.as_number_f64(lv) {
                        Value::float(a + imm as f64)
                    } else {
                        return Err(RuntimeError::new("cannot add integer to non-numeric value"));
                    };
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::SubImm => {
                    let lv = self.stack[base + instr.b() as usize];
                    let imm = instr.c() as i8 as i64;
                    let res = if let Some(u) = self.heap.as_uint(lv) {
                        self.heap.make_uint(u.wrapping_sub(imm as u64))
                    } else if let Some(a) = self.heap.as_int(lv) {
                        Value::try_int(a.wrapping_sub(imm))
                            .unwrap_or_else(|| self.heap.make_int(a.wrapping_sub(imm)))
                    } else if let Some(a) = self.heap.as_number_f64(lv) {
                        Value::float(a - imm as f64)
                    } else {
                        return Err(RuntimeError::new(
                            "cannot subtract integer from non-numeric value",
                        ));
                    };
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::LtImm => {
                    let lv = self.stack[base + instr.b() as usize];
                    let imm = instr.c() as i8 as i64;
                    let cmp = if let Some(a) = self.heap.as_i128(lv) {
                        a < imm as i128
                    } else if let Some(a) = self.heap.as_number_f64(lv) {
                        a < imm as f64
                    } else {
                        return Err(RuntimeError::new("cannot compare non-numeric value"));
                    };
                    self.stack[base + instr.a() as usize] = Value::bool(cmp);
                }
                OpCode::LeImm => {
                    let lv = self.stack[base + instr.b() as usize];
                    let imm = instr.c() as i8 as i64;
                    let cmp = if let Some(a) = self.heap.as_i128(lv) {
                        a <= imm as i128
                    } else if let Some(a) = self.heap.as_number_f64(lv) {
                        a <= imm as f64
                    } else {
                        return Err(RuntimeError::new("cannot compare non-numeric value"));
                    };
                    self.stack[base + instr.a() as usize] = Value::bool(cmp);
                }
                OpCode::Add => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    let res = if self.heap.as_uint(lv).is_some() || self.heap.as_uint(rv).is_some() {
                        if let (Some(a), Some(b)) = (self.heap.as_i128(lv), self.heap.as_i128(rv)) {
                            self.heap.make_uint((a as u64).wrapping_add(b as u64))
                        } else {
                            return Err(RuntimeError::new("cannot add `u64` and non-integer"));
                        }
                    } else if let (Some(a), Some(b)) = (self.heap.as_int(lv), self.heap.as_int(rv)) {
                        Value::try_int(a.wrapping_add(b))
                            .unwrap_or_else(|| self.heap.make_int(a.wrapping_add(b)))
                    } else if let (Some(a), Some(b)) =
                        (self.heap.as_number_f64(lv), self.heap.as_number_f64(rv))
                    {
                        Value::float(a + b)
                    } else if let (Some(a), Some(b)) = (self.heap.as_str(lv), self.heap.as_str(rv))
                    {
                        let mut s = String::with_capacity(a.len() + b.len());
                        s.push_str(a);
                        s.push_str(b);
                        self.heap.alloc_str(s)
                    } else {
                        return Err(RuntimeError::new(format!(
                            "cannot add `{}` and `{}`",
                            self.heap.type_name(lv),
                            self.heap.type_name(rv)
                        )));
                    };
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::Sub => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    let res = if self.heap.as_uint(lv).is_some() || self.heap.as_uint(rv).is_some() {
                        if let (Some(a), Some(b)) = (self.heap.as_i128(lv), self.heap.as_i128(rv)) {
                            self.heap.make_uint((a as u64).wrapping_sub(b as u64))
                        } else {
                            return Err(RuntimeError::new("cannot subtract `u64` and non-integer"));
                        }
                    } else if let (Some(a), Some(b)) = (self.heap.as_int(lv), self.heap.as_int(rv)) {
                        Value::try_int(a.wrapping_sub(b))
                            .unwrap_or_else(|| self.heap.make_int(a.wrapping_sub(b)))
                    } else if let (Some(a), Some(b)) =
                        (self.heap.as_number_f64(lv), self.heap.as_number_f64(rv))
                    {
                        Value::float(a - b)
                    } else {
                        return Err(RuntimeError::new(format!(
                            "cannot subtract `{}` and `{}`",
                            self.heap.type_name(lv),
                            self.heap.type_name(rv)
                        )));
                    };
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::Mul => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    let res = if self.heap.as_uint(lv).is_some() || self.heap.as_uint(rv).is_some() {
                        if let (Some(a), Some(b)) = (self.heap.as_i128(lv), self.heap.as_i128(rv)) {
                            self.heap.make_uint((a as u64).wrapping_mul(b as u64))
                        } else {
                            return Err(RuntimeError::new("cannot multiply `u64` and non-integer"));
                        }
                    } else if let (Some(a), Some(b)) = (self.heap.as_int(lv), self.heap.as_int(rv)) {
                        self.heap.make_int(a.wrapping_mul(b))
                    } else if let (Some(a), Some(b)) =
                        (self.heap.as_number_f64(lv), self.heap.as_number_f64(rv))
                    {
                        Value::float(a * b)
                    } else {
                        return Err(RuntimeError::new(format!(
                            "cannot multiply `{}` and `{}`",
                            self.heap.type_name(lv),
                            self.heap.type_name(rv)
                        )));
                    };
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::Div => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    let res = if self.heap.as_uint(lv).is_some() || self.heap.as_uint(rv).is_some() {
                        let (Some(a), Some(b)) = (self.heap.as_i128(lv), self.heap.as_i128(rv)) else {
                            return Err(RuntimeError::new("cannot divide non-numeric value"));
                        };
                        let ub = b as u64;
                        if ub == 0 {
                            return Err(RuntimeError::new("division by zero"));
                        }
                        self.heap.make_uint((a as u64) / ub)
                    } else if let (Some(a), Some(b)) = (self.heap.as_int(lv), self.heap.as_int(rv)) {
                        if b == 0 {
                            return Err(RuntimeError::new("division by zero"));
                        }
                        self.heap.make_int(a.wrapping_div(b))
                    } else if let (Some(a), Some(b)) =
                        (self.heap.as_number_f64(lv), self.heap.as_number_f64(rv))
                    {
                        Value::float(a / b)
                    } else {
                        return Err(RuntimeError::new(format!(
                            "cannot divide `{}` by `{}`",
                            self.heap.type_name(lv),
                            self.heap.type_name(rv)
                        )));
                    };
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::IntDiv => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    let res = if self.heap.as_uint(lv).is_some() || self.heap.as_uint(rv).is_some() {
                        let (Some(a), Some(b)) = (self.heap.as_i128(lv), self.heap.as_i128(rv)) else {
                            return Err(RuntimeError::new("cannot divide non-numeric value"));
                        };
                        let ub = b as u64;
                        if ub == 0 {
                            return Err(RuntimeError::new("division by zero"));
                        }
                        self.heap.make_uint((a as u64) / ub)
                    } else if let (Some(a), Some(b)) = (self.heap.as_int(lv), self.heap.as_int(rv)) {
                        if b == 0 {
                            return Err(RuntimeError::new("division by zero"));
                        }
                        let mut q = a.wrapping_div(b);
                        let r = a.wrapping_rem(b);
                        if r != 0 && ((a ^ b) < 0) {
                            q = q.wrapping_sub(1);
                        }
                        self.heap.make_int(q)
                    } else if let (Some(a), Some(b)) =
                        (self.heap.as_number_f64(lv), self.heap.as_number_f64(rv))
                    {
                        if b == 0.0 {
                            return Err(RuntimeError::new("division by zero"));
                        }
                        self.heap.make_int((a / b).floor() as i64)
                    } else {
                        return Err(RuntimeError::new(format!(
                            "cannot integer-divide `{}` by `{}`",
                            self.heap.type_name(lv),
                            self.heap.type_name(rv)
                        )));
                    };
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::Mod => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    let res = if self.heap.as_uint(lv).is_some() || self.heap.as_uint(rv).is_some() {
                        let (Some(a), Some(b)) = (self.heap.as_i128(lv), self.heap.as_i128(rv)) else {
                            return Err(RuntimeError::new("invalid operands for `%`"));
                        };
                        let ub = b as u64;
                        if ub == 0 {
                            return Err(RuntimeError::new("modulo by zero"));
                        }
                        self.heap.make_uint((a as u64) % ub)
                    } else if let (Some(a), Some(b)) = (self.heap.as_int(lv), self.heap.as_int(rv)) {
                        if b == 0 {
                            return Err(RuntimeError::new("modulo by zero"));
                        }
                        self.heap.make_int(a.wrapping_rem(b))
                    } else if let (Some(a), Some(b)) =
                        (self.heap.as_number_f64(lv), self.heap.as_number_f64(rv))
                    {
                        Value::float(a % b)
                    } else {
                        return Err(RuntimeError::new("invalid operands for `%`"));
                    };
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::Pow => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    let res = if let (Some(a), Some(b)) = (lv.as_int(), rv.as_int()) {
                        if b >= 0 {
                            self.heap.make_int(a.wrapping_pow(b as u32))
                        } else {
                            Value::float((a as f64).powf(b as f64))
                        }
                    } else if let (Some(a), Some(b)) =
                        (self.heap.as_number_f64(lv), self.heap.as_number_f64(rv))
                    {
                        Value::float(a.powf(b))
                    } else {
                        return Err(RuntimeError::new("invalid operands for `**`"));
                    };
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::Neg => {
                    let v = self.stack[base + instr.b() as usize];
                    let res = if let Some(u) = self.heap.as_uint(v) {
                        self.heap.make_int((u as i64).wrapping_neg())
                    } else if let Some(i) = self.heap.as_int(v) {
                        self.heap.make_int(i.wrapping_neg())
                    } else if let Some(f) = v.as_float() {
                        Value::float(-f)
                    } else {
                        return Err(RuntimeError::new("cannot negate non-numeric value"));
                    };
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::Not => {
                    let v = self.stack[base + instr.b() as usize];
                    self.stack[base + instr.a() as usize] = Value::bool(!v.is_truthy());
                }
                OpCode::BitNot => {
                    let v = self.stack[base + instr.b() as usize];
                    if let Some(u) = self.heap.as_uint(v) {
                        self.stack[base + instr.a() as usize] = self.heap.make_uint(!u);
                    } else {
                        let i = self
                            .heap
                            .as_int(v)
                            .ok_or_else(|| RuntimeError::new("`~` expects an integer"))?;
                        self.stack[base + instr.a() as usize] = self.heap.make_int(!i);
                    }
                }
                OpCode::BitAnd
                | OpCode::BitOr
                | OpCode::BitXor
                | OpCode::Shl
                | OpCode::Shr => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    if self.heap.as_uint(lv).is_some() || self.heap.as_uint(rv).is_some() {
                        let (Some(a), Some(b)) = (self.heap.as_i128(lv), self.heap.as_i128(rv))
                        else {
                            return Err(RuntimeError::new("bitwise operators expect integers"));
                        };
                        let ua = a as u64;
                        let ub = b as u64;
                        let out = match op {
                            OpCode::BitAnd => ua & ub,
                            OpCode::BitOr => ua | ub,
                            OpCode::BitXor => ua ^ ub,
                            OpCode::Shl => ua.wrapping_shl(ub as u32),
                            OpCode::Shr => ua.wrapping_shr(ub as u32),
                            _ => unreachable!(),
                        };
                        self.stack[base + instr.a() as usize] = self.heap.make_uint(out);
                    } else {
                        let (Some(a), Some(b)) = (self.heap.as_int(lv), self.heap.as_int(rv))
                        else {
                            return Err(RuntimeError::new("bitwise operators expect integers"));
                        };
                        let out = match op {
                            OpCode::BitAnd => a & b,
                            OpCode::BitOr => a | b,
                            OpCode::BitXor => a ^ b,
                            OpCode::Shl => a.wrapping_shl(b as u32),
                            OpCode::Shr => a.wrapping_shr(b as u32),
                            _ => unreachable!(),
                        };
                        self.stack[base + instr.a() as usize] = self.heap.make_int(out);
                    }
                }
                OpCode::Eq => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    self.stack[base + instr.a() as usize] =
                        Value::bool(self.heap.values_equal(lv, rv));
                }
                OpCode::Ne => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    self.stack[base + instr.a() as usize] =
                        Value::bool(!self.heap.values_equal(lv, rv));
                }
                OpCode::Lt | OpCode::Le | OpCode::Gt | OpCode::Ge => {
                    let lv = self.stack[base + instr.b() as usize];
                    let rv = self.stack[base + instr.c() as usize];
                    let cmp = if let (Some(a), Some(b)) = (self.heap.as_i128(lv), self.heap.as_i128(rv)) {
                        match op {
                            OpCode::Lt => a < b,
                            OpCode::Le => a <= b,
                            OpCode::Gt => a > b,
                            OpCode::Ge => a >= b,
                            _ => unreachable!(),
                        }
                    } else if let (Some(a), Some(b)) =
                        (self.heap.as_number_f64(lv), self.heap.as_number_f64(rv))
                    {
                        match op {
                            OpCode::Lt => a < b,
                            OpCode::Le => a <= b,
                            OpCode::Gt => a > b,
                            OpCode::Ge => a >= b,
                            _ => unreachable!(),
                        }
                    } else if let (Some(a), Some(b)) = (self.heap.as_str(lv), self.heap.as_str(rv))
                    {
                        match op {
                            OpCode::Lt => a < b,
                            OpCode::Le => a <= b,
                            OpCode::Gt => a > b,
                            OpCode::Ge => a >= b,
                            _ => unreachable!(),
                        }
                    } else {
                        return Err(RuntimeError::new(format!(
                            "cannot compare `{}` and `{}`",
                            self.heap.type_name(lv),
                            self.heap.type_name(rv)
                        )));
                    };
                    self.stack[base + instr.a() as usize] = Value::bool(cmp);
                }
                OpCode::Jmp => {
                    let offset = instr.sj_val() as isize;
                    let f = &mut self.frames[frame_idx];
                    f.pc = (f.pc as isize + offset) as usize;
                }
                OpCode::JmpIfFalse => {
                    if !self.stack[base + instr.a() as usize].is_truthy() {
                        let offset = instr.sbx() as isize;
                        let f = &mut self.frames[frame_idx];
                        f.pc = (f.pc as isize + offset) as usize;
                    }
                }
                OpCode::JmpIfTrue => {
                    if self.stack[base + instr.a() as usize].is_truthy() {
                        let offset = instr.sbx() as isize;
                        let f = &mut self.frames[frame_idx];
                        f.pc = (f.pc as isize + offset) as usize;
                    }
                }
                OpCode::JmpIfNotNil => {
                    if !self.stack[base + instr.a() as usize].is_nil() {
                        let offset = instr.sbx() as isize;
                        let f = &mut self.frames[frame_idx];
                        f.pc = (f.pc as isize + offset) as usize;
                    }
                }
                OpCode::Call => {
                    let call_slot = base + instr.a() as usize;
                    let argc = instr.b() as usize;
                    let callee = self.stack[call_slot];

                    if let Some(id) = callee.as_obj() {
                        if let Some(HeapObj::Closure {
                            proto_idx: child_proto,
                            ..
                        }) = self.heap.try_get(id)
                        {
                            let child_proto = *child_proto;
                            let p = &self.protos[child_proto];
                            if argc < p.min_arity as usize || argc > p.arity as usize {
                                return Err(RuntimeError::new(format!(
                                    "function `{}` expects {}..={} argument(s), got {}",
                                    p.name, p.min_arity, p.arity, argc
                                )));
                            }
                            let new_base = call_slot + 1;
                            let need_len = new_base
                                + (p.max_regs as usize).max(p.arity as usize).max(1);
                            if self.stack.len() < need_len {
                                self.stack.resize(need_len, Value::NIL);
                            }
                            for reg in argc..(p.arity as usize) {
                                self.stack[new_base + reg] = Value::NIL;
                            }
                            self.frames.push(CallFrame {
                                proto_idx: child_proto,
                                closure_id: Some(id),
                                base: new_base,
                                pc: 0,
                                ret_reg: call_slot,
                            });
                            continue;
                        }
                    }

                    let args: Vec<Value> =
                        self.stack[call_slot + 1..call_slot + 1 + argc].to_vec();
                    let ret = self.call_value(callee, &args)?;
                    self.stack[call_slot] = ret;
                    if self.heap.should_collect() {
                        self.collect_garbage();
                    }
                }
                OpCode::CallNamed => {
                    let call_slot = base + instr.a() as usize;
                    let count = instr.b() as usize;
                    let callee = self.stack[call_slot];
                    let mut pairs = Vec::with_capacity(count);
                    for i in 0..count {
                        let k = self.stack[call_slot + 1 + i * 2];
                        let v = self.stack[call_slot + 1 + i * 2 + 1];
                        pairs.push((k, v));
                    }
                    let ret = self.call_named(callee, &pairs)?;
                    self.stack[call_slot] = ret;
                }
                OpCode::UnwrapOrReturn => {
                    let val = self.stack[base + instr.b() as usize];
                    if let Some(id) = val.as_obj() {
                        let obj = self.heap.try_get(id).ok_or_else(|| {
                            RuntimeError::new("use-after-free: arena object was reclaimed on scope exit")
                        })?;
                        match obj {
                            HeapObj::ResultOk(inner) => {
                                self.stack[base + instr.a() as usize] = *inner;
                            }
                            HeapObj::ResultErr(_) => {
                                self.close_upvalues_from(base);
                                let popped = self.frames.pop().unwrap();
                                if self.frames.len() == target_depth {
                                    return Ok(val);
                                }
                                self.stack[popped.ret_reg] = val;
                            }
                            _ => {
                                self.stack[base + instr.a() as usize] = val;
                            }
                        }
                    } else {
                        self.stack[base + instr.a() as usize] = val;
                    }
                }
                OpCode::Return | OpCode::ReturnNil => {
                    let ret_val = if op == OpCode::Return {
                        self.stack[base + instr.a() as usize]
                    } else {
                        Value::NIL
                    };
                    self.close_upvalues_from(base);
                    let popped = self.frames.pop().unwrap();
                    if self.frames.len() == target_depth {
                        return Ok(ret_val);
                    }
                    self.stack[popped.ret_reg] = ret_val;
                }
                OpCode::MakeList => {
                    let start = base + instr.b() as usize;
                    let count = instr.c() as usize;
                    let items = self.stack[start..start + count].to_vec();
                    self.stack[base + instr.a() as usize] =
                        self.heap.alloc_val(HeapObj::List(items));
                    if self.heap.should_collect() {
                        self.collect_garbage();
                    }
                }
                OpCode::MakeTuple => {
                    let start = base + instr.b() as usize;
                    let count = instr.c() as usize;
                    let items = self.stack[start..start + count].to_vec();
                    self.stack[base + instr.a() as usize] =
                        self.heap.alloc_val(HeapObj::Tuple(items));
                }
                OpCode::MakeMap => {
                    let start = base + instr.b() as usize;
                    let count = instr.c() as usize;
                    let mut entries = Vec::with_capacity(count);
                    for i in 0..count {
                        entries.push((self.stack[start + i * 2], self.stack[start + i * 2 + 1]));
                    }
                    self.stack[base + instr.a() as usize] =
                        self.heap.alloc_val(HeapObj::Map(entries));
                    if self.heap.should_collect() {
                        self.collect_garbage();
                    }
                }
                OpCode::MakeRange | OpCode::MakeRangeIncl => {
                    let s = self
                        .heap
                        .as_int(self.stack[base + instr.b() as usize])
                        .ok_or_else(|| RuntimeError::new("range start must be an integer"))?;
                    let e = self
                        .heap
                        .as_int(self.stack[base + instr.c() as usize])
                        .ok_or_else(|| RuntimeError::new("range end must be an integer"))?;
                    self.stack[base + instr.a() as usize] = self.heap.alloc_val(HeapObj::Range {
                        start: s,
                        end: e,
                        inclusive: op == OpCode::MakeRangeIncl,
                    });
                }
                OpCode::Concat => {
                    let start = base + instr.b() as usize;
                    let count = instr.c() as usize;
                    let mut buf = String::new();
                    for i in 0..count {
                        buf.push_str(&self.heap.format_display(self.stack[start + i]));
                    }
                    self.stack[base + instr.a() as usize] = self.heap.alloc_str(buf);
                }
                OpCode::GetIndex => {
                    let obj = self.stack[base + instr.b() as usize];
                    let idx = self.stack[base + instr.c() as usize];
                    let res = self.get_index(obj, idx)?;
                    self.stack[base + instr.a() as usize] = res;
                }
                OpCode::SetIndex => {
                    let obj = self.stack[base + instr.a() as usize];
                    let idx = self.stack[base + instr.b() as usize];
                    let val = self.stack[base + instr.c() as usize];
                    self.set_index(obj, idx, val)?;
                }
                OpCode::GetField
                | OpCode::GetOptField
                | OpCode::GetFieldReg
                | OpCode::GetOptFieldReg => {
                    let obj = self.stack[base + instr.b() as usize];
                    if (op == OpCode::GetOptField || op == OpCode::GetOptFieldReg) && obj.is_nil() {
                        self.stack[base + instr.a() as usize] = Value::NIL;
                        continue;
                    }
                    let field = if op == OpCode::GetField || op == OpCode::GetOptField {
                        match &self.protos[proto_idx].constants[instr.c() as usize] {
                            Constant::Str(s) => s.clone(),
                            _ => unreachable!(),
                        }
                    } else {
                        let name_val = self.stack[base + instr.c() as usize];
                        self.heap
                            .as_str(name_val)
                            .ok_or_else(|| RuntimeError::new("field name register is not a string"))?
                            .to_string()
                    };
                    let val = self.get_field(obj, &field)?;
                    self.stack[base + instr.a() as usize] = val;
                }
                OpCode::SetField | OpCode::SetFieldReg => {
                    let obj = self.stack[base + instr.a() as usize];
                    let field = if op == OpCode::SetField {
                        match &self.protos[proto_idx].constants[instr.b() as usize] {
                            Constant::Str(s) => s.clone(),
                            _ => unreachable!(),
                        }
                    } else {
                        let name_val = self.stack[base + instr.b() as usize];
                        self.heap
                            .as_str(name_val)
                            .ok_or_else(|| RuntimeError::new("field name register is not a string"))?
                            .to_string()
                    };
                    let val = self.stack[base + instr.c() as usize];
                    self.set_field(obj, &field, val)?;
                }
                OpCode::IterInit => {
                    let src = self.stack[base + instr.b() as usize];
                    let iter_val = self.make_iterator(src)?;
                    self.stack[base + instr.a() as usize] = iter_val;
                }
                OpCode::IterNext => {
                    let item_reg = base + instr.a() as usize;
                    let iter_val = self.stack[item_reg + 1];
                    match self.step_iterator(iter_val)? {
                        Some(next_item) => {
                            self.stack[item_reg] = next_item;
                        }
                        None => {
                            let offset = instr.sbx() as isize;
                            let f = &mut self.frames[frame_idx];
                            f.pc = (f.pc as isize + offset) as usize;
                        }
                    }
                }
                OpCode::DefType => {
                    let desc = match &self.protos[proto_idx].constants[instr.bx() as usize] {
                        Constant::TypeDesc(d) => d.clone(),
                        _ => unreachable!(),
                    };
                    let defaults: Vec<Option<Value>> = desc
                        .field_defaults
                        .iter()
                        .map(|opt| opt.as_ref().map(|c| self.constant_to_value(c)))
                        .collect();
                    let ty_val = self.heap.alloc_val(HeapObj::TypeDef {
                        name: desc.name,
                        field_names: desc.field_names,
                        defaults,
                        methods: HashMap::new(),
                    });
                    self.stack[base + instr.a() as usize] = ty_val;
                }
                OpCode::BindMethod | OpCode::BindMethodReg => {
                    let ty_val = self.stack[base + instr.a() as usize];
                    let m_name = if op == OpCode::BindMethod {
                        match &self.protos[proto_idx].constants[instr.b() as usize] {
                            Constant::Str(s) => s.clone(),
                            _ => unreachable!(),
                        }
                    } else {
                        let name_val = self.stack[base + instr.b() as usize];
                        self.heap
                            .as_str(name_val)
                            .ok_or_else(|| RuntimeError::new("method name register is not a string"))?
                            .to_string()
                    };
                    let method_val = self.stack[base + instr.c() as usize];
                    let Some(id) = ty_val.as_obj() else {
                        return Err(RuntimeError::new("`on` target is not a type"));
                    };
                    if let HeapObj::TypeDef { methods, .. } = self.heap.get_mut(id) {
                        methods.insert(m_name, method_val);
                    } else {
                        return Err(RuntimeError::new("`on` target is not a type"));
                    }
                }
                OpCode::MakeEnum | OpCode::MakeEnumReg => {
                    let tag = if op == OpCode::MakeEnum {
                        match &self.protos[proto_idx].constants[instr.b() as usize] {
                            Constant::Str(s) => s.clone(),
                            _ => unreachable!(),
                        }
                    } else {
                        let tag_val = self.stack[base + instr.b() as usize];
                        self.heap
                            .as_str(tag_val)
                            .ok_or_else(|| RuntimeError::new("enum tag register is not a string"))?
                            .to_string()
                    };
                    let slot = base + instr.a() as usize;
                    let argc = instr.c() as usize;
                    let fields = self.stack[slot + 1..slot + 1 + argc].to_vec();
                    self.stack[slot] = self
                        .heap
                        .alloc_val(HeapObj::EnumVariant { tag, fields });
                }
                OpCode::MatchVariant | OpCode::MatchVariantReg => {
                    let val = self.stack[base + instr.b() as usize];
                    let expected_tag: String = if op == OpCode::MatchVariant {
                        match &self.protos[proto_idx].constants[instr.c() as usize] {
                            Constant::Str(s) => s.clone(),
                            _ => unreachable!(),
                        }
                    } else {
                        let tag_val = self.stack[base + instr.c() as usize];
                        self.heap
                            .as_str(tag_val)
                            .ok_or_else(|| RuntimeError::new("variant tag register is not a string"))?
                            .to_string()
                    };
                    let expected_tag = expected_tag.as_str();
                    let matched = if let Some(id) = val.as_obj() {
                        let obj = self.heap.try_get(id).ok_or_else(|| {
                            RuntimeError::new("use-after-free: arena object was reclaimed on scope exit")
                        })?;
                        match obj {
                            HeapObj::EnumVariant { tag, .. } => {
                                tag == expected_tag
                                    || tag.ends_with(&format!(".{}", expected_tag))
                            }
                            HeapObj::ResultOk(_) => {
                                expected_tag == "Ok" || expected_tag.ends_with(".Ok")
                            }
                            HeapObj::ResultErr(_) => {
                                expected_tag == "Err" || expected_tag.ends_with(".Err")
                            }
                            _ => false,
                        }
                    } else {
                        false
                    };
                    self.stack[base + instr.a() as usize] = Value::bool(matched);
                }
                OpCode::GetVariantField => {
                    let val = self.stack[base + instr.b() as usize];
                    let idx = instr.c() as usize;
                    let field = if let Some(id) = val.as_obj() {
                        let obj = self.heap.try_get(id).ok_or_else(|| {
                            RuntimeError::new("use-after-free: arena object was reclaimed on scope exit")
                        })?;
                        match obj {
                            HeapObj::EnumVariant { fields, .. } => {
                                fields.get(idx).copied().unwrap_or(Value::NIL)
                            }
                            HeapObj::ResultOk(inner) | HeapObj::ResultErr(inner) if idx == 0 => {
                                *inner
                            }
                            _ => Value::NIL,
                        }
                    } else {
                        Value::NIL
                    };
                    self.stack[base + instr.a() as usize] = field;
                }
                OpCode::ArenaEnter => {
                    let handle = self.heap.enter_arena();
                    self.stack[base + instr.a() as usize] = handle;
                }
                OpCode::ArenaExit => {
                    self.heap.exit_arena();
                }
            }
        }
    }

    fn get_index(&mut self, obj: Value, idx: Value) -> Result<Value, RuntimeError> {
        let Some(id) = obj.as_obj() else {
            return Err(RuntimeError::new(format!(
                "cannot index type `{}`",
                self.heap.type_name(obj)
            )));
        };
        let obj_val = self
            .heap
            .try_get(id)
            .ok_or_else(|| RuntimeError::new("use-after-free: arena object was reclaimed on scope exit"))?;
        match obj_val {
            HeapObj::List(xs) | HeapObj::Tuple(xs) => {
                let raw = self
                    .heap
                    .as_int(idx)
                    .ok_or_else(|| RuntimeError::new("list/tuple index must be an integer"))?;
                let len = xs.len() as i64;
                let real = if raw < 0 { len + raw } else { raw };
                if real < 0 || real >= len {
                    return Err(RuntimeError::new(format!(
                        "index {} out of bounds (len {})",
                        raw, len
                    )));
                }
                Ok(xs[real as usize])
            }
            HeapObj::Str(s) => {
                let raw = self
                    .heap
                    .as_int(idx)
                    .ok_or_else(|| RuntimeError::new("string index must be an integer"))?;
                let chars: Vec<char> = s.chars().collect();
                let len = chars.len() as i64;
                let real = if raw < 0 { len + raw } else { raw };
                if real < 0 || real >= len {
                    return Err(RuntimeError::new(format!(
                        "string index {} out of bounds (len {})",
                        raw, len
                    )));
                }
                Ok(Value::char(chars[real as usize]))
            }
            HeapObj::Map(_) => Ok(self.heap.map_find(id, idx).unwrap_or(Value::NIL)),
            _ => Err(RuntimeError::new(format!(
                "cannot index type `{}`",
                self.heap.type_name(obj)
            ))),
        }
    }

    fn set_index(&mut self, obj: Value, idx: Value, val: Value) -> Result<(), RuntimeError> {
        let Some(id) = obj.as_obj() else {
            return Err(RuntimeError::new("cannot assign index on non-collection"));
        };
        let obj_val = self
            .heap
            .try_get(id)
            .ok_or_else(|| RuntimeError::new("use-after-free: arena object was reclaimed on scope exit"))?;
        match obj_val {
            HeapObj::List(_) => {
                let raw = self
                    .heap
                    .as_int(idx)
                    .ok_or_else(|| RuntimeError::new("list index must be an integer"))?;
                if let Some(HeapObj::List(xs)) = self.heap.try_get_mut(id) {
                    let len = xs.len() as i64;
                    let real = if raw < 0 { len + raw } else { raw };
                    if real < 0 || real >= len {
                        return Err(RuntimeError::new(format!(
                            "list index {} out of bounds (len {})",
                            raw, len
                        )));
                    }
                    xs[real as usize] = val;
                }
                Ok(())
            }
            HeapObj::Map(_) => {
                self.heap.map_set(id, idx, val);
                Ok(())
            }
            _ => Err(RuntimeError::new(format!(
                "type `{}` does not support index assignment",
                self.heap.type_name(obj)
            ))),
        }
    }

    fn get_field(&mut self, obj: Value, field: &str) -> Result<Value, RuntimeError> {
        let Some(id) = obj.as_obj() else {
            return Err(RuntimeError::new(format!(
                "cannot access field `.{}` on `{}`",
                field,
                self.heap.type_name(obj)
            )));
        };

        let obj_val = self
            .heap
            .try_get(id)
            .cloned()
            .ok_or_else(|| RuntimeError::new("use-after-free: arena object was reclaimed on scope exit"))?;
        match obj_val {
            HeapObj::Channel(ch) => match field {
                "send" => Ok(self.bind_native(obj, "chan.send", stdlib::chan_send)),
                "recv" => Ok(self.bind_native(obj, "chan.recv", stdlib::chan_recv)),
                "close" => Ok(self.bind_native(obj, "chan.close", stdlib::chan_close)),
                "len" => Ok(self.heap.make_int(ch.len() as i64)),
                _ => Err(RuntimeError::new(format!("unknown channel field `.{}`", field))),
            },
            HeapObj::Task(_) => match field {
                "join" => Ok(self.bind_native(obj, "task.join", stdlib::task_join)),
                _ => Err(RuntimeError::new(format!("unknown task field `.{}`", field))),
            },
            HeapObj::ArenaHandle(region_idx) => match field {
                "alloc" => Ok(self.bind_native(obj, "arena.alloc", stdlib::arena_alloc)),
                "count" => Ok(self.heap.make_int(self.heap.arena_count(region_idx) as i64)),
                _ => Err(RuntimeError::new(format!("unknown arena field `.{}`", field))),
            },
            HeapObj::FileReader(_) => match field {
                "read_line" => Ok(self.bind_native(obj, "file.read_line", stdlib::file_read_line)),
                "close" => Ok(self.bind_native(obj, "file.close", stdlib::file_close)),
                _ => Err(RuntimeError::new(format!("unknown file field `.{}`", field))),
            },
            HeapObj::Str(s) => match field {
                "len" => Ok(self.heap.make_int(s.chars().count() as i64)),
                "byte_len" => Ok(self.heap.make_int(s.len() as i64)),
                "byte_at" => Ok(self.bind_native(obj, "str.byte_at", stdlib::str_byte_at)),
                "slice" => Ok(self.bind_native(obj, "str.slice", stdlib::str_slice)),
                "upper" => Ok(self.bind_native(obj, "str.upper", stdlib::str_upper)),
                "lower" => Ok(self.bind_native(obj, "str.lower", stdlib::str_lower)),
                "trim" => Ok(self.bind_native(obj, "str.trim", stdlib::str_trim)),
                "contains" => Ok(self.bind_native(obj, "str.contains", stdlib::str_contains)),
                "split" => Ok(self.bind_native(obj, "str.split", stdlib::str_split)),
                "replace" => Ok(self.bind_native(obj, "str.replace", std_extra::str_replace)),
                "starts_with" => {
                    Ok(self.bind_native(obj, "str.starts_with", std_extra::str_starts_with))
                }
                "ends_with" => {
                    Ok(self.bind_native(obj, "str.ends_with", std_extra::str_ends_with))
                }
                _ => Err(RuntimeError::new(format!("unknown string field `.{}`", field))),
            },
            HeapObj::List(xs) => match field {
                "len" => Ok(self.heap.make_int(xs.len() as i64)),
                "push" => Ok(self.bind_native(obj, "list.push", stdlib::list_push)),
                "pop" => Ok(self.bind_native(obj, "list.pop", stdlib::list_pop)),
                "clear" => Ok(self.bind_native(obj, "list.clear", stdlib::list_clear)),
                "join" => Ok(self.bind_native(obj, "list.join", stdlib::list_join)),
                "reverse" => Ok(self.bind_native(obj, "list.reverse", std_extra::list_reverse)),
                "contains" => {
                    Ok(self.bind_native(obj, "list.contains", std_extra::list_contains))
                }
                "slice" => Ok(self.bind_native(obj, "list.slice", std_extra::list_slice)),
                _ => Err(RuntimeError::new(format!("unknown list field `.{}`", field))),
            },
            HeapObj::Tuple(xs) => match field {
                "len" => Ok(self.heap.make_int(xs.len() as i64)),
                _ => Err(RuntimeError::new(format!("unknown tuple field `.{}`", field))),
            },
            HeapObj::Map(entries) => {
                for (k, v) in &entries {
                    if self.heap.as_str(*k) == Some(field) {
                        return Ok(*v);
                    }
                }
                match field {
                    "len" => Ok(self.heap.make_int(entries.len() as i64)),
                    "keys" => Ok(self.bind_native(obj, "map.keys", stdlib::map_keys)),
                    "values" => Ok(self.bind_native(obj, "map.values", std_extra::map_values)),
                    "has" => Ok(self.bind_native(obj, "map.has", stdlib::map_has)),
                    "get" => Ok(self.bind_native(obj, "map.get", stdlib::map_get)),
                    "remove" => Ok(self.bind_native(obj, "map.remove", std_extra::map_remove)),
                    _ => Err(RuntimeError::new(format!(
                        "map has no key or method `.{}`",
                        field
                    ))),
                }
            }
            HeapObj::Instance { type_id, fields } => {
                let (field_pos, method_val, type_name) = match self.heap.get(type_id) {
                    HeapObj::TypeDef {
                        name,
                        field_names,
                        methods,
                        ..
                    } => (
                        field_names.iter().position(|n| n == field),
                        methods.get(field).copied(),
                        name.clone(),
                    ),
                    _ => return Err(RuntimeError::new("corrupt instance type")),
                };
                if let Some(pos) = field_pos {
                    return Ok(fields[pos]);
                }
                if let Some(method) = method_val {
                    return Ok(self.heap.alloc_val(HeapObj::BoundMethod {
                        receiver: obj,
                        method,
                    }));
                }
                Err(RuntimeError::new(format!(
                    "type `{}` has no field or method `.{}`",
                    type_name, field
                )))
            }
            _ => Err(RuntimeError::new(format!(
                "cannot access field `.{}` on `{}`",
                field,
                self.heap.type_name(obj)
            ))),
        }
    }

    fn bind_native(
        &mut self,
        receiver: Value,
        name: &'static str,
        func: fn(&mut Vm, &[Value]) -> Result<Value, RuntimeError>,
    ) -> Value {
        let nf = self
            .heap
            .alloc_val(HeapObj::NativeFn(NativeFunc { name, func }));
        self.heap.alloc_val(HeapObj::BoundMethod {
            receiver,
            method: nf,
        })
    }

    fn set_field(&mut self, obj: Value, field: &str, val: Value) -> Result<(), RuntimeError> {
        let Some(id) = obj.as_obj() else {
            return Err(RuntimeError::new("cannot set field on primitive value"));
        };
        let obj_val = self
            .heap
            .try_get(id)
            .cloned()
            .ok_or_else(|| RuntimeError::new("use-after-free: arena object was reclaimed on scope exit"))?;
        match obj_val {
            HeapObj::Instance { type_id, .. } => {
                let (pos, type_name) = match self.heap.get(type_id) {
                    HeapObj::TypeDef {
                        name, field_names, ..
                    } => (field_names.iter().position(|n| n == field), name.clone()),
                    _ => return Err(RuntimeError::new("corrupt instance type")),
                };
                let Some(pos) = pos else {
                    return Err(RuntimeError::new(format!(
                        "type `{}` has no field `.{}`",
                        type_name, field
                    )));
                };
                if let HeapObj::Instance { fields, .. } = self.heap.get_mut(id) {
                    fields[pos] = val;
                }
                Ok(())
            }
            HeapObj::Map(_) => {
                let key = self.heap.alloc_str(field.to_string());
                self.set_index(obj, key, val)
            }
            _ => Err(RuntimeError::new(format!(
                "cannot set field `.{}` on `{}`",
                field,
                self.heap.type_name(obj)
            ))),
        }
    }

    fn make_iterator(&mut self, src: Value) -> Result<Value, RuntimeError> {
        let Some(id) = src.as_obj() else {
            return Err(RuntimeError::new(format!(
                "cannot iterate over `{}`",
                self.heap.type_name(src)
            )));
        };
        let state = match self.heap.get(id) {
            HeapObj::Range {
                start,
                end,
                inclusive,
            } => IterState::Range {
                cur: *start,
                end: *end,
                inclusive: *inclusive,
            },
            HeapObj::List(_) => IterState::List { obj: id, idx: 0 },
            HeapObj::Tuple(_) => IterState::Tuple { obj: id, idx: 0 },
            HeapObj::Str(s) => IterState::Str {
                chars: s.chars().collect(),
                idx: 0,
            },
            HeapObj::Map(_) => IterState::Map { obj: id, idx: 0 },
            _ => {
                return Err(RuntimeError::new(format!(
                    "cannot iterate over `{}`",
                    self.heap.type_name(src)
                )));
            }
        };
        Ok(self.heap.alloc_val(HeapObj::Iterator(state)))
    }

    fn step_iterator(&mut self, iter_val: Value) -> Result<Option<Value>, RuntimeError> {
        let id = iter_val
            .as_obj()
            .ok_or_else(|| RuntimeError::new("expected iterator"))?;
        enum StepResult {
            Done,
            Val(Value),
            Int(i64),
            TuplePair(Value, Value),
        }

        let step = match self.heap.get_mut(id) {
            HeapObj::Iterator(IterState::Range {
                cur,
                end,
                inclusive,
            }) => {
                let active = if *inclusive { *cur <= *end } else { *cur < *end };
                if active {
                    let v = *cur;
                    *cur += 1;
                    StepResult::Int(v)
                } else {
                    StepResult::Done
                }
            }
            HeapObj::Iterator(IterState::Str { chars, idx }) => {
                if *idx < chars.len() {
                    let ch = chars[*idx];
                    *idx += 1;
                    StepResult::Val(Value::char(ch))
                } else {
                    StepResult::Done
                }
            }
            HeapObj::Iterator(IterState::List { obj, idx }) => {
                let target = *obj;
                let cur = *idx;
                *idx += 1;
                if let HeapObj::List(xs) = self.heap.get(target) {
                    if cur < xs.len() {
                        StepResult::Val(xs[cur])
                    } else {
                        StepResult::Done
                    }
                } else {
                    StepResult::Done
                }
            }
            HeapObj::Iterator(IterState::Tuple { obj, idx }) => {
                let target = *obj;
                let cur = *idx;
                *idx += 1;
                if let HeapObj::Tuple(xs) = self.heap.get(target) {
                    if cur < xs.len() {
                        StepResult::Val(xs[cur])
                    } else {
                        StepResult::Done
                    }
                } else {
                    StepResult::Done
                }
            }
            HeapObj::Iterator(IterState::Map { obj, idx }) => {
                let target = *obj;
                let cur = *idx;
                *idx += 1;
                if let HeapObj::Map(entries) = self.heap.get(target) {
                    if cur < entries.len() {
                        let (k, v) = entries[cur];
                        StepResult::TuplePair(k, v)
                    } else {
                        StepResult::Done
                    }
                } else {
                    StepResult::Done
                }
            }
            _ => return Err(RuntimeError::new("corrupt iterator")),
        };

        Ok(match step {
            StepResult::Done => None,
            StepResult::Val(v) => Some(v),
            StepResult::Int(n) => Some(self.heap.make_int(n)),
            StepResult::TuplePair(k, v) => Some(self.heap.alloc_val(HeapObj::Tuple(vec![k, v]))),
        })
    }
}
