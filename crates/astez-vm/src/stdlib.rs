use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::concurrency::{ChannelHandle, SendValue};
use crate::heap::{FileReaderHandle, HeapObj, NativeFunc};
use crate::std_extra;
use crate::value::Value;
use crate::vm::{RuntimeError, Vm};

pub fn register_stdlib(vm: &mut Vm) {
    vm.define_native("print", native_print);
    vm.define_native("input", native_input);
    vm.define_native("len", native_len);
    vm.define_native("str", native_str);
    vm.define_native("int", native_int);
    vm.define_native("parse_int", native_parse_int);
    vm.define_native("float", native_float);
    vm.define_native("typeof", native_typeof);
    vm.define_native("ord", native_ord);
    vm.define_native("chr", native_chr);
    vm.define_native("bytes_to_str", native_bytes_to_str);
    vm.define_native("assert", native_assert);
    vm.define_native("range", native_range);

    // Result constructors (`Ok(v)` / `Err(e)`) for `!` error propagation
    vm.define_native("Ok", native_ok);
    vm.define_native("Err", native_err);

    // Heap / Arena introspection & Structured Concurrency (`chan`, `spawn`)
    vm.define_native("heap_stats", native_heap_stats);
    vm.define_native("chan", native_chan);
    vm.define_native("spawn", native_spawn);

    // Functional pipeline helpers
    vm.define_native("filter", native_filter);
    vm.define_native("map", native_map);
    vm.define_native("each", native_each);
    vm.define_native("reduce", native_reduce);

    // `math` namespace (supports both `pi`/`e` and `PI`/`E`, plus `pow`/`sin`/`cos`)
    let math_entries = vec![
        (vm.heap.alloc_str("pi"), Value::float(std::f64::consts::PI)),
        (vm.heap.alloc_str("PI"), Value::float(std::f64::consts::PI)),
        (vm.heap.alloc_str("e"), Value::float(std::f64::consts::E)),
        (vm.heap.alloc_str("E"), Value::float(std::f64::consts::E)),
        (
            vm.heap.alloc_str("sqrt"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.sqrt",
                func: math_sqrt,
            })),
        ),
        (
            vm.heap.alloc_str("pow"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.pow",
                func: math_pow,
            })),
        ),
        (
            vm.heap.alloc_str("sin"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.sin",
                func: math_sin,
            })),
        ),
        (
            vm.heap.alloc_str("cos"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.cos",
                func: math_cos,
            })),
        ),
        (
            vm.heap.alloc_str("abs"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.abs",
                func: math_abs,
            })),
        ),
        (
            vm.heap.alloc_str("floor"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.floor",
                func: math_floor,
            })),
        ),
        (
            vm.heap.alloc_str("ceil"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.ceil",
                func: math_ceil,
            })),
        ),
        (
            vm.heap.alloc_str("min"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.min",
                func: math_min,
            })),
        ),
        (
            vm.heap.alloc_str("max"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.max",
                func: math_max,
            })),
        ),
        (
            vm.heap.alloc_str("log"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.log",
                func: math_log,
            })),
        ),
        (
            vm.heap.alloc_str("log2"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.log2",
                func: math_log2,
            })),
        ),
        (
            vm.heap.alloc_str("log10"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.log10",
                func: math_log10,
            })),
        ),
        (
            vm.heap.alloc_str("exp"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "math.exp",
                func: math_exp,
            })),
        ),
    ];
    let math_map = vm.heap.alloc_val(HeapObj::Map(math_entries));
    vm.define_global("math", math_map);

    // `time` namespace (`ms` and alias `now_ms`)
    let time_entries = vec![
        (
            vm.heap.alloc_str("now"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "time.now",
                func: time_now,
            })),
        ),
        (
            vm.heap.alloc_str("ms"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "time.ms",
                func: time_ms,
            })),
        ),
        (
            vm.heap.alloc_str("now_ms"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "time.now_ms",
                func: time_ms,
            })),
        ),
        (
            vm.heap.alloc_str("sleep"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "time.sleep",
                func: time_sleep,
            })),
        ),
    ];
    let time_map = vm.heap.alloc_val(HeapObj::Map(time_entries));
    vm.define_global("time", time_map);

    // `fs` namespace (`read_text`/`write_text` + short aliases `read`/`write`)
    let fs_entries = vec![
        (
            vm.heap.alloc_str("read_text"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "fs.read_text",
                func: fs_read_text,
            })),
        ),
        (
            vm.heap.alloc_str("read"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "fs.read",
                func: fs_read_text,
            })),
        ),
        (
            vm.heap.alloc_str("write_text"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "fs.write_text",
                func: fs_write_text,
            })),
        ),
        (
            vm.heap.alloc_str("write"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "fs.write",
                func: fs_write_text,
            })),
        ),
        (
            vm.heap.alloc_str("exists"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "fs.exists",
                func: fs_exists,
            })),
        ),
        (
            vm.heap.alloc_str("list_dir"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "fs.list_dir",
                func: std_extra::fs_list_dir,
            })),
        ),
        (
            vm.heap.alloc_str("mkdir"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "fs.mkdir",
                func: std_extra::fs_mkdir,
            })),
        ),
        (
            vm.heap.alloc_str("remove"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "fs.remove",
                func: std_extra::fs_remove,
            })),
        ),
        (
            vm.heap.alloc_str("open"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "fs.open",
                func: fs_open,
            })),
        ),
    ];
    let fs_map = vm.heap.alloc_val(HeapObj::Map(fs_entries));
    vm.define_global("fs", fs_map);

    std_extra::register_extra_stdlib(vm);
}

fn expect_arity(name: &str, args: &[Value], expected: usize) -> Result<(), RuntimeError> {
    if args.len() != expected {
        return Err(RuntimeError::new(format!(
            "`{}` expected {} argument(s), got {}",
            name,
            expected,
            args.len()
        )));
    }
    Ok(())
}

fn native_ok(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("Ok", args, 1)?;
    Ok(vm.heap.alloc_val(HeapObj::ResultOk(args[0])))
}

fn native_err(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("Err", args, 1)?;
    Ok(vm.heap.alloc_val(HeapObj::ResultErr(args[0])))
}

fn native_heap_stats(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("heap_stats", args, 0)?;
    let live = vm.heap.make_int(vm.heap.live_count() as i64);
    let reclaimed = vm.heap.make_int(vm.heap.reclaimed_count() as i64);
    Ok(vm.heap.alloc_val(HeapObj::Tuple(vec![live, reclaimed])))
}

pub fn arena_alloc(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() < 2 {
        return Err(RuntimeError::new(
            "`arena.alloc` expects at least a type/constructor and optional arguments",
        ));
    }
    let region_idx = match args[0].as_obj().map(|id| vm.heap.get(id)) {
        Some(HeapObj::ArenaHandle(idx)) => *idx,
        _ => return Err(RuntimeError::new("expected an active Arena handle")),
    };
    let ctor = args[1];
    let ctor_args = &args[2..];
    let created = vm.call_value(ctor, ctor_args)?;
    if let Some(obj_id) = created.as_obj() {
        vm.heap.track_in_arena(region_idx, obj_id);
    }
    Ok(created)
}

fn native_print(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    let line = args
        .iter()
        .map(|&v| vm.heap.format_display(v))
        .collect::<Vec<_>>()
        .join(" ");
    vm.write_output(&line);
    Ok(Value::NIL)
}

fn native_input(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if let Some(&prompt) = args.first() {
        print!("{}", vm.heap.format_display(prompt));
        let _ = io::stdout().flush();
    }
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .map_err(|e| RuntimeError::new(format!("input failed: {}", e)))?;
    let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
    Ok(vm.heap.alloc_str(trimmed))
}

fn native_len(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("len", args, 1)?;
    let Some(id) = args[0].as_obj() else {
        return Err(RuntimeError::new(format!(
            "`len` does not support type `{}`",
            vm.heap.type_name(args[0])
        )));
    };
    let n = match vm.heap.get(id) {
        HeapObj::Str(s) => s.chars().count(),
        HeapObj::List(xs) | HeapObj::Tuple(xs) => xs.len(),
        HeapObj::Map(entries) => entries.len(),
        HeapObj::Range {
            start,
            end,
            inclusive,
        } => {
            if *inclusive {
                (*end - *start + 1).max(0) as usize
            } else {
                (*end - *start).max(0) as usize
            }
        }
        _ => {
            return Err(RuntimeError::new(format!(
                "`len` does not support type `{}`",
                vm.heap.type_name(args[0])
            )));
        }
    };
    Ok(vm.heap.make_int(n as i64))
}

fn native_str(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("str", args, 1)?;
    let text = vm.heap.format_display(args[0]);
    Ok(vm.heap.alloc_str(text))
}

fn native_int(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("int", args, 1)?;
    let v = args[0];
    if let Some(i) = vm.heap.as_int(v) {
        return Ok(vm.heap.make_int(i));
    }
    if let Some(f) = v.as_float() {
        return Ok(vm.heap.make_int(f as i64));
    }
    if let Some(b) = v.as_bool() {
        return Ok(vm.heap.make_int(i64::from(b)));
    }
    if let Some(s) = vm.heap.as_str(v) {
        return match s.trim().parse::<i64>() {
            Ok(i) => Ok(vm.heap.make_int(i)),
            Err(_) => Err(RuntimeError::new(format!("cannot convert `{}` to int", s))),
        };
    }
    Err(RuntimeError::new(format!(
        "cannot convert `{}` to int",
        vm.heap.type_name(v)
    )))
}

/// Optional integer parser: returns `int` on success or `nil` on failure (works great with `??`).
fn native_parse_int(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("parse_int", args, 1)?;
    let Some(s) = vm.heap.as_str(args[0]) else {
        return Ok(Value::NIL);
    };
    match s.trim().parse::<i64>() {
        Ok(i) => Ok(vm.heap.make_int(i)),
        Err(_) => Ok(Value::NIL),
    }
}

fn native_float(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("float", args, 1)?;
    let v = args[0];
    if let Some(f) = vm.heap.as_number_f64(v) {
        return Ok(Value::float(f));
    }
    if let Some(s) = vm.heap.as_str(v) {
        return match s.trim().parse::<f64>() {
            Ok(f) => Ok(Value::float(f)),
            Err(_) => Err(RuntimeError::new(format!(
                "cannot convert `{}` to float",
                s
            ))),
        };
    }
    Err(RuntimeError::new(format!(
        "cannot convert `{}` to float",
        vm.heap.type_name(v)
    )))
}

fn native_typeof(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("typeof", args, 1)?;
    let name = vm.heap.type_name(args[0]);
    Ok(vm.heap.alloc_str(name))
}

fn native_ord(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("ord", args, 1)?;
    let v = args[0];
    if let Some(c) = v.as_char() {
        return Ok(vm.heap.make_int(c as u32 as i64));
    }
    if let Some(s) = vm.heap.as_str(v) {
        let b = s.as_bytes().first().copied().unwrap_or(0) as i64;
        return Ok(vm.heap.make_int(b));
    }
    Err(RuntimeError::new("`ord` expects a char or string"))
}

fn native_chr(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("chr", args, 1)?;
    let code = vm
        .heap
        .as_int(args[0])
        .ok_or_else(|| RuntimeError::new("`chr` expects an integer code point"))?;
    let ch = u32::try_from(code)
        .ok()
        .and_then(char::from_u32)
        .ok_or_else(|| RuntimeError::new(format!("invalid character code {}", code)))?;
    let mut s = String::with_capacity(4);
    s.push(ch);
    Ok(vm.heap.alloc_str(s))
}

fn native_bytes_to_str(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("bytes_to_str", args, 1)?;
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("`bytes_to_str` expects a list of byte integers"))?;
    let bytes: Vec<u8> = match vm.heap.get(id) {
        HeapObj::List(xs) => xs
            .iter()
            .map(|&v| vm.heap.as_int(v).unwrap_or(0) as u8)
            .collect(),
        _ => {
            return Err(RuntimeError::new(
                "`bytes_to_str` expects a list of byte integers",
            ))
        }
    };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(vm.heap.alloc_str(text))
}

fn native_assert(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.is_empty() || args.len() > 2 {
        return Err(RuntimeError::new("`assert` expects 1 or 2 arguments"));
    }
    if !args[0].is_truthy() {
        let msg = args
            .get(1)
            .map(|&m| vm.heap.format_display(m))
            .unwrap_or_else(|| "assertion failed".into());
        return Err(RuntimeError::new(msg));
    }
    Ok(Value::NIL)
}

fn native_range(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    let (start, end) = match args.len() {
        1 => {
            let e = vm
                .heap
                .as_int(args[0])
                .ok_or_else(|| RuntimeError::new("`range` expects integer arguments"))?;
            (0, e)
        }
        2 => {
            let s = vm
                .heap
                .as_int(args[0])
                .ok_or_else(|| RuntimeError::new("`range` expects integer arguments"))?;
            let e = vm
                .heap
                .as_int(args[1])
                .ok_or_else(|| RuntimeError::new("`range` expects integer arguments"))?;
            (s, e)
        }
        _ => return Err(RuntimeError::new("`range` expects 1 or 2 arguments")),
    };
    Ok(vm.heap.alloc_val(HeapObj::Range {
        start,
        end,
        inclusive: false,
    }))
}

fn extract_items(vm: &Vm, val: Value, fn_name: &str) -> Result<Vec<Value>, RuntimeError> {
    let Some(id) = val.as_obj() else {
        return Err(RuntimeError::new(format!(
            "`{}` expected an iterable, got `{}`",
            fn_name,
            vm.heap.type_name(val)
        )));
    };
    match vm.heap.get(id) {
        HeapObj::List(xs) | HeapObj::Tuple(xs) => Ok(xs.clone()),
        HeapObj::Range {
            start,
            end,
            inclusive,
        } => {
            let mut out = Vec::new();
            let mut cur = *start;
            while if *inclusive { cur <= *end } else { cur < *end } {
                if let Some(v) = Value::try_int(cur) {
                    out.push(v);
                }
                cur += 1;
            }
            Ok(out)
        }
        _ => Err(RuntimeError::new(format!(
            "`{}` expected a list, tuple, or range, got `{}`",
            fn_name,
            vm.heap.type_name(val)
        ))),
    }
}

fn native_filter(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("filter", args, 2)?;
    let items = extract_items(vm, args[0], "filter")?;
    let pred = args[1];
    let mut kept = Vec::new();
    for item in items {
        let res = vm.call_value(pred, &[item])?;
        if res.is_truthy() {
            kept.push(item);
        }
    }
    Ok(vm.heap.alloc_val(HeapObj::List(kept)))
}

fn native_map(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("map", args, 2)?;
    let items = extract_items(vm, args[0], "map")?;
    let func = args[1];
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(vm.call_value(func, &[item])?);
    }
    Ok(vm.heap.alloc_val(HeapObj::List(out)))
}

fn native_each(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("each", args, 2)?;
    let items = extract_items(vm, args[0], "each")?;
    let func = args[1];
    for item in items {
        vm.call_value(func, &[item])?;
    }
    Ok(Value::NIL)
}

fn native_reduce(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("reduce", args, 3)?;
    let items = extract_items(vm, args[0], "reduce")?;
    let mut acc = args[1];
    let func = args[2];
    for item in items {
        acc = vm.call_value(func, &[acc, item])?;
    }
    Ok(acc)
}

fn math_sqrt(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.sqrt", args, 1)?;
    let x = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.sqrt` expects a number"))?;
    Ok(Value::float(x.sqrt()))
}

fn math_pow(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.pow", args, 2)?;
    let a = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.pow` expects numbers"))?;
    let b = vm
        .heap
        .as_number_f64(args[1])
        .ok_or_else(|| RuntimeError::new("`math.pow` expects numbers"))?;
    Ok(Value::float(a.powf(b)))
}

fn math_sin(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.sin", args, 1)?;
    let x = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.sin` expects a number"))?;
    Ok(Value::float(x.sin()))
}

fn math_cos(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.cos", args, 1)?;
    let x = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.cos` expects a number"))?;
    Ok(Value::float(x.cos()))
}

fn math_abs(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.abs", args, 1)?;
    if let Some(i) = vm.heap.as_int(args[0]) {
        return Ok(vm.heap.make_int(i.abs()));
    }
    let x = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.abs` expects a number"))?;
    Ok(Value::float(x.abs()))
}

fn math_floor(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.floor", args, 1)?;
    let x = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.floor` expects a number"))?;
    Ok(vm.heap.make_int(x.floor() as i64))
}

fn math_ceil(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.ceil", args, 1)?;
    let x = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.ceil` expects a number"))?;
    Ok(vm.heap.make_int(x.ceil() as i64))
}

fn math_min(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.min", args, 2)?;
    if let (Some(a), Some(b)) = (vm.heap.as_int(args[0]), vm.heap.as_int(args[1])) {
        return Ok(vm.heap.make_int(a.min(b)));
    }
    let a = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.min` expects numbers"))?;
    let b = vm
        .heap
        .as_number_f64(args[1])
        .ok_or_else(|| RuntimeError::new("`math.min` expects numbers"))?;
    Ok(Value::float(a.min(b)))
}

fn math_max(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.max", args, 2)?;
    if let (Some(a), Some(b)) = (vm.heap.as_int(args[0]), vm.heap.as_int(args[1])) {
        return Ok(vm.heap.make_int(a.max(b)));
    }
    let a = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.max` expects numbers"))?;
    let b = vm
        .heap
        .as_number_f64(args[1])
        .ok_or_else(|| RuntimeError::new("`math.max` expects numbers"))?;
    Ok(Value::float(a.max(b)))
}

fn math_log(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.log", args, 1)?;
    let x = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.log` expects a number"))?;
    Ok(Value::float(x.ln()))
}

fn math_log2(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.log2", args, 1)?;
    let x = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.log2` expects a number"))?;
    Ok(Value::float(x.log2()))
}

fn math_log10(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.log10", args, 1)?;
    let x = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.log10` expects a number"))?;
    Ok(Value::float(x.log10()))
}

fn math_exp(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("math.exp", args, 1)?;
    let x = vm
        .heap
        .as_number_f64(args[0])
        .ok_or_else(|| RuntimeError::new("`math.exp` expects a number"))?;
    Ok(Value::float(x.exp()))
}

fn time_now(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("time.now", args, 0)?;
    Ok(Value::float(vm.elapsed_secs()))
}

fn time_ms(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("time.ms", args, 0)?;
    Ok(vm.heap.make_int(vm.elapsed_ms()))
}

fn time_sleep(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("time.sleep", args, 1)?;
    let ms = vm
        .heap
        .as_int(args[0])
        .ok_or_else(|| RuntimeError::new("`time.sleep` expects integer milliseconds"))?;
    if ms > 0 {
        std::thread::sleep(Duration::from_millis(ms as u64));
    }
    Ok(Value::NIL)
}

fn native_chan(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if !args.is_empty() {
        return Err(RuntimeError::new("`chan` takes 0 arguments"));
    }
    Ok(vm.heap.alloc_val(HeapObj::Channel(ChannelHandle::new())))
}

fn native_spawn(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.is_empty() {
        return Err(RuntimeError::new("`spawn` expects a function/closure argument"));
    }
    let task = vm.spawn_closure(args[0], &args[1..])?;
    Ok(vm.heap.alloc_val(HeapObj::Task(task)))
}

pub fn chan_send(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("chan.send", args, 2)?;
    let ch = match args[0].as_obj().map(|id| vm.heap.get(id)) {
        Some(HeapObj::Channel(ch)) => ch.clone(),
        _ => return Err(RuntimeError::new("expected a channel")),
    };
    let send_val = SendValue::from_value(&vm.heap, args[1])?;
    ch.send(send_val)?;
    Ok(Value::NIL)
}

pub fn chan_recv(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("chan.recv", args, 1)?;
    let ch = match args[0].as_obj().map(|id| vm.heap.get(id)) {
        Some(HeapObj::Channel(ch)) => ch.clone(),
        _ => return Err(RuntimeError::new("expected a channel")),
    };
    match ch.recv()? {
        Some(sv) => Ok(vm.materialize_send_value(sv)),
        None => Ok(Value::NIL),
    }
}

pub fn chan_close(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("chan.close", args, 1)?;
    let ch = match args[0].as_obj().map(|id| vm.heap.get(id)) {
        Some(HeapObj::Channel(ch)) => ch.clone(),
        _ => return Err(RuntimeError::new("expected a channel")),
    };
    ch.close()?;
    Ok(Value::NIL)
}

pub fn task_join(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("task.join", args, 1)?;
    let task = match args[0].as_obj().map(|id| vm.heap.get(id)) {
        Some(HeapObj::Task(t)) => t.clone(),
        _ => return Err(RuntimeError::new("expected a task handle")),
    };
    let sv = task.join()?;
    Ok(vm.materialize_send_value(sv))
}

fn fs_read_text(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("fs.read_text", args, 1)?;
    let path = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`fs.read_text` expects a string path"))?
        .to_string();
    match fs::read_to_string(&path) {
        Ok(content) => {
            let s = vm.heap.alloc_str(content);
            Ok(vm.heap.alloc_val(HeapObj::ResultOk(s)))
        }
        Err(e) => {
            let msg = vm.heap.alloc_str(format!("{}: {}", path, e));
            Ok(vm.heap.alloc_val(HeapObj::ResultErr(msg)))
        }
    }
}

fn fs_write_text(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("fs.write_text", args, 2)?;
    let path = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`fs.write_text` expects a string path"))?
        .to_string();
    let content = vm.heap.format_display(args[1]);
    match fs::write(&path, content) {
        Ok(()) => Ok(vm.heap.alloc_val(HeapObj::ResultOk(Value::NIL))),
        Err(e) => {
            let msg = vm.heap.alloc_str(format!("{}: {}", path, e));
            Ok(vm.heap.alloc_val(HeapObj::ResultErr(msg)))
        }
    }
}

fn fs_exists(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("fs.exists", args, 1)?;
    let path = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`fs.exists` expects a string path"))?;
    Ok(Value::bool(std::path::Path::new(path).exists()))
}

fn fs_open(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("fs.open", args, 1)?;
    let path = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`fs.open` expects a string path"))?
        .to_string();
    match File::open(&path) {
        Ok(file) => {
            let reader = BufReader::with_capacity(64 * 1024, file);
            let handle = vm
                .heap
                .alloc_val(HeapObj::FileReader(FileReaderHandle(Arc::new(Mutex::new(
                    Some(reader),
                )))));
            Ok(vm.heap.alloc_val(HeapObj::ResultOk(handle)))
        }
        Err(e) => {
            let msg = vm.heap.alloc_str(format!("{}: {}", path, e));
            Ok(vm.heap.alloc_val(HeapObj::ResultErr(msg)))
        }
    }
}

pub fn file_read_line(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("file.read_line", args, 1)?;
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected File handle"))?;
    let handle = match vm.heap.get(id) {
        HeapObj::FileReader(h) => h.clone(),
        _ => return Err(RuntimeError::new("expected File handle")),
    };
    let mut guard = handle
        .0
        .lock()
        .map_err(|_| RuntimeError::new("file handle lock poisoned"))?;
    let Some(reader) = guard.as_mut() else {
        return Ok(Value::NIL);
    };
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(0) => Ok(Value::NIL),
        Ok(_) => {
            while line.ends_with('\n') || line.ends_with('\r') {
                line.pop();
            }
            Ok(vm.heap.alloc_str(line))
        }
        Err(e) => Err(RuntimeError::new(format!("read_line failed: {}", e))),
    }
}

pub fn file_close(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("file.close", args, 1)?;
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected File handle"))?;
    let handle = match vm.heap.get(id) {
        HeapObj::FileReader(h) => h.clone(),
        _ => return Err(RuntimeError::new("expected File handle")),
    };
    if let Ok(mut guard) = handle.0.lock() {
        *guard = None;
    }
    Ok(Value::NIL)
}

pub fn str_byte_at(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("str.byte_at", args, 2)?;
    let s = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("expected string"))?;
    let raw = vm
        .heap
        .as_int(args[1])
        .ok_or_else(|| RuntimeError::new("`str.byte_at` expects integer index"))?;
    let bytes = s.as_bytes();
    let len = bytes.len() as i64;
    let real = if raw < 0 { len + raw } else { raw };
    if real < 0 || real >= len {
        return Err(RuntimeError::new(format!(
            "byte_at index {} out of bounds (len {})",
            raw, len
        )));
    }
    Ok(vm.heap.make_int(bytes[real as usize] as i64))
}

pub fn str_slice(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("str.slice", args, 3)?;
    let s = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("expected string"))?;
    let raw_start = vm
        .heap
        .as_int(args[1])
        .ok_or_else(|| RuntimeError::new("`str.slice` expects integer start"))?;
    let raw_end = vm
        .heap
        .as_int(args[2])
        .ok_or_else(|| RuntimeError::new("`str.slice` expects integer end"))?;
    let bytes = s.as_bytes();
    let len = bytes.len() as i64;
    let start = raw_start.clamp(0, len) as usize;
    let end = raw_end.clamp(0, len) as usize;
    let sub = if end <= start {
        String::new()
    } else {
        String::from_utf8_lossy(&bytes[start..end]).into_owned()
    };
    Ok(vm.heap.alloc_str(sub))
}

// Built-in method dispatchers on Strings, Lists, Maps
pub fn str_upper(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("str.upper", args, 1)?;
    let s = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("expected string"))?
        .to_uppercase();
    Ok(vm.heap.alloc_str(s))
}

pub fn str_lower(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("str.lower", args, 1)?;
    let s = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("expected string"))?
        .to_lowercase();
    Ok(vm.heap.alloc_str(s))
}

pub fn str_trim(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("str.trim", args, 1)?;
    let s = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("expected string"))?
        .trim()
        .to_string();
    Ok(vm.heap.alloc_str(s))
}

pub fn str_contains(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("str.contains", args, 2)?;
    let hay = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("expected string"))?;
    let needle = vm
        .heap
        .as_str(args[1])
        .ok_or_else(|| RuntimeError::new("`str.contains` expects a string argument"))?;
    Ok(Value::bool(hay.contains(needle)))
}

pub fn str_split(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("str.split", args, 2)?;
    let hay = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("expected string"))?
        .to_string();
    let sep = vm
        .heap
        .as_str(args[1])
        .ok_or_else(|| RuntimeError::new("`str.split` expects a string separator"))?
        .to_string();
    let parts: Vec<Value> = hay
        .split(&sep)
        .map(|p| vm.heap.alloc_str(p.to_string()))
        .collect();
    Ok(vm.heap.alloc_val(HeapObj::List(parts)))
}

pub fn list_push(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("list.push", args, 2)?;
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected list"))?;
    if let HeapObj::List(xs) = vm.heap.get_mut(id) {
        xs.push(args[1]);
        Ok(Value::NIL)
    } else {
        Err(RuntimeError::new("expected list"))
    }
}

pub fn list_pop(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("list.pop", args, 1)?;
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected list"))?;
    if let HeapObj::List(xs) = vm.heap.get_mut(id) {
        Ok(xs.pop().unwrap_or(Value::NIL))
    } else {
        Err(RuntimeError::new("expected list"))
    }
}

pub fn list_clear(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("list.clear", args, 1)?;
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected list"))?;
    if let HeapObj::List(xs) = vm.heap.get_mut(id) {
        xs.clear();
        Ok(Value::NIL)
    } else {
        Err(RuntimeError::new("expected list"))
    }
}

pub fn list_join(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("list.join", args, 2)?;
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected list"))?;
    let sep = vm
        .heap
        .as_str(args[1])
        .ok_or_else(|| RuntimeError::new("`list.join` expects a string separator"))?
        .to_string();
    let items = match vm.heap.get(id) {
        HeapObj::List(xs) => xs.clone(),
        _ => return Err(RuntimeError::new("expected list")),
    };
    let joined = items
        .iter()
        .map(|&v| vm.heap.format_display(v))
        .collect::<Vec<_>>()
        .join(&sep);
    Ok(vm.heap.alloc_str(joined))
}

pub fn map_keys(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("map.keys", args, 1)?;
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected map"))?;
    let keys = match vm.heap.get(id) {
        HeapObj::Map(entries) => entries.iter().map(|&(k, _)| k).collect(),
        _ => return Err(RuntimeError::new("expected map")),
    };
    Ok(vm.heap.alloc_val(HeapObj::List(keys)))
}

pub fn map_has(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("map.has", args, 2)?;
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected map"))?;
    if !matches!(vm.heap.get(id), HeapObj::Map(_)) {
        return Err(RuntimeError::new("expected map"));
    }
    let found = vm.heap.map_find(id, args[1]).is_some();
    Ok(Value::bool(found))
}

pub fn map_get(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    expect_arity("map.get", args, 3)?;
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected map"))?;
    if !matches!(vm.heap.get(id), HeapObj::Map(_)) {
        return Err(RuntimeError::new("expected map"));
    }
    Ok(vm.heap.map_find(id, args[1]).unwrap_or(args[2]))
}
