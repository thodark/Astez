use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;

use crate::heap::{Heap, HeapObj, NativeFunc};
use crate::value::Value;
use crate::vm::{RuntimeError, Vm};

pub fn register_extra_stdlib(vm: &mut Vm) {
    // Explicit garbage collector trigger
    vm.define_native("gc", native_gc);

    // `json` namespace
    let json_entries = vec![
        (
            vm.heap.alloc_str("parse"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "json.parse",
                func: json_parse,
            })),
        ),
        (
            vm.heap.alloc_str("stringify"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "json.stringify",
                func: json_stringify,
            })),
        ),
    ];
    let json_map = vm.heap.alloc_val(HeapObj::Map(json_entries));
    vm.define_global("json", json_map);

    // `os` namespace
    let os_entries = vec![
        (
            vm.heap.alloc_str("args"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "os.args",
                func: os_args,
            })),
        ),
        (
            vm.heap.alloc_str("env"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "os.env",
                func: os_env,
            })),
        ),
        (
            vm.heap.alloc_str("cwd"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "os.cwd",
                func: os_cwd,
            })),
        ),
        (
            vm.heap.alloc_str("platform"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "os.platform",
                func: os_platform,
            })),
        ),
        (
            vm.heap.alloc_str("exec"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "os.exec",
                func: os_exec,
            })),
        ),
    ];
    let os_map = vm.heap.alloc_val(HeapObj::Map(os_entries));
    vm.define_global("os", os_map);

    // `http` namespace (real pure-std HTTP/1.1 server & client!)
    let http_entries = vec![
        (
            vm.heap.alloc_str("get"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "http.get",
                func: http_get,
            })),
        ),
        (
            vm.heap.alloc_str("serve"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "http.serve",
                func: http_serve,
            })),
        ),
        (
            vm.heap.alloc_str("serve_once"),
            vm.heap.alloc_val(HeapObj::NativeFn(NativeFunc {
                name: "http.serve_once",
                func: http_serve_once,
            })),
        ),
    ];
    let http_map = vm.heap.alloc_val(HeapObj::Map(http_entries));
    vm.define_global("http", http_map);
}

fn native_gc(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if !args.is_empty() {
        return Err(RuntimeError::new("`gc` expects 0 arguments"));
    }
    let freed = vm.collect_garbage();
    Ok(vm.heap.make_int(freed as i64))
}

// ===========================================================================
// JSON Parser & Serializer (RFC 8259, pure Rust std)
// ===========================================================================

fn json_parse(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 1 {
        return Err(RuntimeError::new("`json.parse` expects 1 string argument"));
    }
    let src = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`json.parse` expects a string"))?
        .to_string();

    let mut parser = JsonParser::new(&src);
    match parser.parse_value(&mut vm.heap) {
        Ok(val) => {
            parser.skip_ws();
            if parser.pos < parser.bytes.len() {
                let err = vm.heap.alloc_str(format!(
                    "unexpected trailing character at byte {}",
                    parser.pos
                ));
                Ok(vm.heap.alloc_val(HeapObj::ResultErr(err)))
            } else {
                Ok(vm.heap.alloc_val(HeapObj::ResultOk(val)))
            }
        }
        Err(msg) => {
            let err = vm.heap.alloc_str(msg);
            Ok(vm.heap.alloc_val(HeapObj::ResultErr(err)))
        }
    }
}

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while matches!(
            self.bytes.get(self.pos),
            Some(b' ' | b'\t' | b'\r' | b'\n')
        ) {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, heap: &mut Heap) -> Result<Value, String> {
        self.skip_ws();
        let Some(b) = self.peek() else {
            return Err("unexpected end of JSON input".into());
        };
        match b {
            b'"' => {
                let s = self.parse_string()?;
                Ok(heap.alloc_str(s))
            }
            b'{' => self.parse_object(heap),
            b'[' => self.parse_array(heap),
            b't' => {
                if self.src[self.pos..].starts_with("true") {
                    self.pos += 4;
                    Ok(Value::TRUE)
                } else {
                    Err(format!("invalid token at byte {}", self.pos))
                }
            }
            b'f' => {
                if self.src[self.pos..].starts_with("false") {
                    self.pos += 5;
                    Ok(Value::FALSE)
                } else {
                    Err(format!("invalid token at byte {}", self.pos))
                }
            }
            b'n' => {
                if self.src[self.pos..].starts_with("null") {
                    self.pos += 4;
                    Ok(Value::NIL)
                } else {
                    Err(format!("invalid token at byte {}", self.pos))
                }
            }
            b'-' | b'0'..=b'9' => self.parse_number(heap),
            _ => Err(format!("unexpected character `{}` at byte {}", b as char, self.pos)),
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // opening `"`
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let ch = self.src[self.pos..].chars().next().unwrap();
            self.pos += ch.len_utf8();
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let esc = self.src[self.pos..]
                        .chars()
                        .next()
                        .ok_or_else(|| "unterminated JSON escape".to_string())?;
                    self.pos += esc.len_utf8();
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000C}'),
                        'u' => {
                            if self.pos + 4 > self.bytes.len() {
                                return Err("invalid \\u escape in JSON".into());
                            }
                            let hex = &self.src[self.pos..self.pos + 4];
                            self.pos += 4;
                            let code = u32::from_str_radix(hex, 16)
                                .map_err(|_| format!("invalid hex escape `\\u{}`", hex))?;
                            if let Some(c) = char::from_u32(code) {
                                out.push(c);
                            }
                        }
                        other => return Err(format!("invalid escape `\\{}` in JSON", other)),
                    }
                }
                c => out.push(c),
            }
        }
        Err("unterminated JSON string".into())
    }

    fn parse_number(&mut self, heap: &mut Heap) -> Result<Value, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let mut is_float = false;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let raw = &self.src[start..self.pos];
        if is_float {
            let f: f64 = raw
                .parse()
                .map_err(|_| format!("invalid JSON float `{}`", raw))?;
            Ok(Value::float(f))
        } else {
            let i: i64 = raw
                .parse()
                .map_err(|_| format!("invalid JSON integer `{}`", raw))?;
            Ok(heap.make_int(i))
        }
    }

    fn parse_array(&mut self, heap: &mut Heap) -> Result<Value, String> {
        self.pos += 1; // `[`
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(heap.alloc_val(HeapObj::List(items)));
        }
        loop {
            items.push(self.parse_value(heap)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(heap.alloc_val(HeapObj::List(items)));
                }
                _ => return Err(format!("expected `,` or `]` at byte {}", self.pos)),
            }
        }
    }

    fn parse_object(&mut self, heap: &mut Heap) -> Result<Value, String> {
        self.pos += 1; // `{`
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(heap.alloc_val(HeapObj::Map(entries)));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(format!("expected string key in JSON object at byte {}", self.pos));
            }
            let key_str = self.parse_string()?;
            let key = heap.alloc_str(key_str);
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected `:` after JSON key at byte {}", self.pos));
            }
            self.pos += 1;
            let val = self.parse_value(heap)?;
            entries.push((key, val));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(heap.alloc_val(HeapObj::Map(entries)));
                }
                _ => return Err(format!("expected `,` or `}}` at byte {}", self.pos)),
            }
        }
    }
}

fn json_stringify(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 1 {
        return Err(RuntimeError::new("`json.stringify` expects 1 argument"));
    }
    let mut out = String::new();
    stringify_value(&vm.heap, args[0], &mut out, 0)?;
    Ok(vm.heap.alloc_str(out))
}

fn json_escape_into(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn stringify_value(
    heap: &Heap,
    val: Value,
    out: &mut String,
    depth: usize,
) -> Result<(), RuntimeError> {
    if depth > 64 {
        return Err(RuntimeError::new(
            "`json.stringify`: maximum nesting depth exceeded (cyclic structure?)",
        ));
    }
    if val.is_nil() {
        out.push_str("null");
        return Ok(());
    }
    if let Some(b) = val.as_bool() {
        out.push_str(if b { "true" } else { "false" });
        return Ok(());
    }
    if let Some(i) = val.as_int() {
        out.push_str(&i.to_string());
        return Ok(());
    }
    if let Some(f) = val.as_float() {
        if f.is_finite() {
            out.push_str(&f.to_string());
        } else {
            out.push_str("null");
        }
        return Ok(());
    }
    if let Some(c) = val.as_char() {
        json_escape_into(&c.to_string(), out);
        return Ok(());
    }
    if let Some(id) = val.as_obj() {
        let obj = heap
            .try_get(id)
            .ok_or_else(|| RuntimeError::new("use-after-free: arena object was reclaimed on scope exit"))?;
        match obj {
            HeapObj::Str(s) => json_escape_into(s, out),
            HeapObj::BigInt(i) => out.push_str(&i.to_string()),
            HeapObj::BigUInt(u) => out.push_str(&u.to_string()),
            HeapObj::List(xs) | HeapObj::Tuple(xs) => {
                out.push('[');
                for (i, &x) in xs.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    stringify_value(heap, x, out, depth + 1)?;
                }
                out.push(']');
            }
            HeapObj::Map(entries) => {
                out.push('{');
                for (i, &(k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let ks = heap.format_display(k);
                    json_escape_into(&ks, out);
                    out.push(':');
                    stringify_value(heap, v, out, depth + 1)?;
                }
                out.push('}');
            }
            HeapObj::Instance { type_id, fields } => {
                out.push('{');
                if let HeapObj::TypeDef { field_names, .. } = heap.get(*type_id) {
                    for (i, fname) in field_names.iter().enumerate() {
                        if i > 0 {
                            out.push(',');
                        }
                        json_escape_into(fname, out);
                        out.push(':');
                        let fv = fields.get(i).copied().unwrap_or(Value::NIL);
                        stringify_value(heap, fv, out, depth + 1)?;
                    }
                }
                out.push('}');
            }
            HeapObj::ResultOk(inner) => stringify_value(heap, *inner, out, depth + 1)?,
            _ => json_escape_into(&heap.format_display(val), out),
        }
    }
    Ok(())
}

// ===========================================================================
// OS & Process Utilities (`os.args`, `os.env`, `os.cwd`, `os.platform`, `os.exec`)
// ===========================================================================

fn os_args(vm: &mut Vm, _args: &[Value]) -> Result<Value, RuntimeError> {
    let items: Vec<Value> = env::args().map(|a| vm.heap.alloc_str(a)).collect();
    Ok(vm.heap.alloc_val(HeapObj::List(items)))
}

fn os_env(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 1 {
        return Err(RuntimeError::new("`os.env` expects 1 string key"));
    }
    let key = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`os.env` expects a string key"))?;
    match env::var(key) {
        Ok(val) => Ok(vm.heap.alloc_str(val)),
        Err(_) => Ok(Value::NIL),
    }
}

fn os_cwd(vm: &mut Vm, _args: &[Value]) -> Result<Value, RuntimeError> {
    let cwd = env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(vm.heap.alloc_str(cwd))
}

fn os_platform(vm: &mut Vm, _args: &[Value]) -> Result<Value, RuntimeError> {
    Ok(vm.heap.alloc_str(env::consts::OS))
}

fn os_exec(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.is_empty() || args.len() > 2 {
        return Err(RuntimeError::new("`os.exec` expects `(program, [args])`"));
    }
    let prog = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`os.exec` program must be a string"))?
        .to_string();
    let mut cmd_args = Vec::new();
    if let Some(&arg_list) = args.get(1) {
        if let Some(id) = arg_list.as_obj() {
            if let HeapObj::List(xs) = vm.heap.get(id) {
                for &x in xs {
                    cmd_args.push(vm.heap.format_display(x));
                }
            }
        }
    }
    match Command::new(&prog).args(&cmd_args).output() {
        Ok(out) => {
            let code = vm.heap.make_int(out.status.code().unwrap_or(-1) as i64);
            let stdout = vm
                .heap
                .alloc_str(String::from_utf8_lossy(&out.stdout).into_owned());
            let stderr = vm
                .heap
                .alloc_str(String::from_utf8_lossy(&out.stderr).into_owned());
            let entries = vec![
                (vm.heap.alloc_str("code"), code),
                (vm.heap.alloc_str("status"), code),
                (vm.heap.alloc_str("stdout"), stdout),
                (vm.heap.alloc_str("stderr"), stderr),
            ];
            let m = vm.heap.alloc_val(HeapObj::Map(entries));
            Ok(vm.heap.alloc_val(HeapObj::ResultOk(m)))
        }
        Err(e) => {
            let msg = vm.heap.alloc_str(format!("exec `{}` failed: {}", prog, e));
            Ok(vm.heap.alloc_val(HeapObj::ResultErr(msg)))
        }
    }
}

// ===========================================================================
// Extended Filesystem Utilities (`fs.list_dir`, `fs.mkdir`, `fs.remove`)
// ===========================================================================

pub fn fs_list_dir(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 1 {
        return Err(RuntimeError::new("`fs.list_dir` expects 1 path argument"));
    }
    let path = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`fs.list_dir` expects a string path"))?
        .to_string();
    match fs::read_dir(&path) {
        Ok(rd) => {
            let mut names = Vec::new();
            for entry in rd.flatten() {
                names.push(vm.heap.alloc_str(entry.file_name().to_string_lossy().into_owned()));
            }
            let list = vm.heap.alloc_val(HeapObj::List(names));
            Ok(vm.heap.alloc_val(HeapObj::ResultOk(list)))
        }
        Err(e) => {
            let msg = vm.heap.alloc_str(format!("{}: {}", path, e));
            Ok(vm.heap.alloc_val(HeapObj::ResultErr(msg)))
        }
    }
}

pub fn fs_mkdir(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 1 {
        return Err(RuntimeError::new("`fs.mkdir` expects 1 path argument"));
    }
    let path = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`fs.mkdir` expects a string path"))?
        .to_string();
    match fs::create_dir_all(&path) {
        Ok(()) => Ok(vm.heap.alloc_val(HeapObj::ResultOk(Value::NIL))),
        Err(e) => {
            let msg = vm.heap.alloc_str(format!("{}: {}", path, e));
            Ok(vm.heap.alloc_val(HeapObj::ResultErr(msg)))
        }
    }
}

pub fn fs_remove(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 1 {
        return Err(RuntimeError::new("`fs.remove` expects 1 path argument"));
    }
    let path = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`fs.remove` expects a string path"))?
        .to_string();
    let res = if std::path::Path::new(&path).is_dir() {
        fs::remove_dir_all(&path)
    } else {
        fs::remove_file(&path)
    };
    match res {
        Ok(()) => Ok(vm.heap.alloc_val(HeapObj::ResultOk(Value::NIL))),
        Err(e) => {
            let msg = vm.heap.alloc_str(format!("{}: {}", path, e));
            Ok(vm.heap.alloc_val(HeapObj::ResultErr(msg)))
        }
    }
}

// ===========================================================================
// Pure-Std HTTP/1.1 Server & Client (`http.serve`, `http.serve_once`, `http.get`)
// ===========================================================================

fn handle_http_connection(
    vm: &mut Vm,
    mut stream: TcpStream,
    handler: Value,
) -> Result<(), RuntimeError> {
    let mut reader = BufReader::new(
        stream
            .try_clone()
            .map_err(|e| RuntimeError::new(format!("tcp clone error: {}", e)))?,
    );
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    let method = parts.first().copied().unwrap_or("GET").to_string();
    let path = parts.get(1).copied().unwrap_or("/").to_string();

    let mut content_length = 0usize;
    loop {
        let mut hline = String::new();
        if reader.read_line(&mut hline).unwrap_or(0) == 0 || hline.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = hline.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }

    let mut body_buf = vec![0u8; content_length];
    if content_length > 0 {
        let _ = reader.read_exact(&mut body_buf);
    }
    let body_str = String::from_utf8_lossy(&body_buf).into_owned();

    let req_entries = vec![
        (vm.heap.alloc_str("method"), vm.heap.alloc_str(method)),
        (vm.heap.alloc_str("path"), vm.heap.alloc_str(path)),
        (vm.heap.alloc_str("body"), vm.heap.alloc_str(body_str)),
    ];
    let req_val = vm.heap.alloc_val(HeapObj::Map(req_entries));

    let resp_val = vm.call_value(handler, &[req_val])?;
    let (status, content_type, resp_body) = extract_http_response(&vm.heap, resp_val);

    let reason = match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    };

    let raw_resp = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        reason,
        content_type,
        resp_body.len(),
        resp_body
    );
    let _ = stream.write_all(raw_resp.as_bytes());
    let _ = stream.flush();
    Ok(())
}

fn extract_http_response(heap: &Heap, val: Value) -> (i64, String, String) {
    if let Some(id) = val.as_obj() {
        if let HeapObj::Map(entries) = heap.get(id) {
            let mut status = 200i64;
            let mut ctype: Option<String> = None;
            let mut body = String::new();
            for &(k, v) in entries {
                if let Some(ks) = heap.as_str(k) {
                    match ks {
                        "status" => status = heap.as_int(v).unwrap_or(200),
                        "content_type" => ctype = Some(heap.format_display(v)),
                        "body" => body = heap.format_display(v),
                        _ => {}
                    }
                }
            }
            let ct = ctype.unwrap_or_else(|| {
                if body.trim_start().starts_with('{') || body.trim_start().starts_with('[') {
                    "application/json; charset=utf-8".into()
                } else {
                    "text/plain; charset=utf-8".into()
                }
            });
            return (status, ct, body);
        }
    }
    let body = heap.format_display(val);
    let ct = if body.trim_start().starts_with('{') || body.trim_start().starts_with('[') {
        "application/json; charset=utf-8".into()
    } else {
        "text/plain; charset=utf-8".into()
    };
    (200, ct, body)
}

fn http_serve(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 2 {
        return Err(RuntimeError::new(
            "`http.serve` expects `(addr, handler_fn)`",
        ));
    }
    let addr = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`http.serve` address must be a string"))?
        .to_string();
    let handler = args[1];
    let listener = TcpListener::bind(&addr)
        .map_err(|e| RuntimeError::new(format!("cannot bind `{}`: {}", addr, e)))?;

    for stream in listener.incoming().flatten() {
        handle_http_connection(vm, stream, handler)?;
        if vm.heap.should_collect() {
            vm.collect_garbage();
        }
    }
    Ok(Value::NIL)
}

fn http_serve_once(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 2 {
        return Err(RuntimeError::new(
            "`http.serve_once` expects `(addr, handler_fn)`",
        ));
    }
    let addr = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`http.serve_once` address must be a string"))?
        .to_string();
    let handler = args[1];
    let listener = TcpListener::bind(&addr)
        .map_err(|e| RuntimeError::new(format!("cannot bind `{}`: {}", addr, e)))?;

    if let Ok((stream, _)) = listener.accept() {
        handle_http_connection(vm, stream, handler)?;
    }
    Ok(Value::NIL)
}

fn http_get(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 1 {
        return Err(RuntimeError::new("`http.get` expects 1 URL string"));
    }
    let url = vm
        .heap
        .as_str(args[0])
        .ok_or_else(|| RuntimeError::new("`http.get` expects a string URL"))?
        .to_string();

    let stripped = url.strip_prefix("http://").unwrap_or(&url);
    let (host_port, path) = match stripped.find('/') {
        Some(idx) => (&stripped[..idx], &stripped[idx..]),
        None => (stripped, "/"),
    };
    let addr = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{}:80", host_port)
    };

    let mut stream = match TcpStream::connect(&addr) {
        Ok(s) => s,
        Err(e) => {
            let err = vm.heap.alloc_str(format!("connect `{}` failed: {}", addr, e));
            return Ok(vm.heap.alloc_val(HeapObj::ResultErr(err)));
        }
    };

    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: Astez/0.1\r\n\r\n",
        path, host_port
    );
    if let Err(e) = stream.write_all(req.as_bytes()) {
        let err = vm.heap.alloc_str(format!("write failed: {}", e));
        return Ok(vm.heap.alloc_val(HeapObj::ResultErr(err)));
    }

    let mut raw = String::new();
    if let Err(e) = stream.read_to_string(&mut raw) {
        let err = vm.heap.alloc_str(format!("read failed: {}", e));
        return Ok(vm.heap.alloc_val(HeapObj::ResultErr(err)));
    }

    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status: i64 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let entries = vec![
        (vm.heap.alloc_str("status"), vm.heap.make_int(status)),
        (vm.heap.alloc_str("body"), vm.heap.alloc_str(body.to_string())),
    ];
    let resp = vm.heap.alloc_val(HeapObj::Map(entries));
    Ok(vm.heap.alloc_val(HeapObj::ResultOk(resp)))
}

// ===========================================================================
// Extended Collection & String Methods
// ===========================================================================

pub fn str_replace(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 3 {
        return Err(RuntimeError::new("`str.replace` expects `(from, to)`"));
    }
    let s = vm.heap.as_str(args[0]).unwrap_or("").to_string();
    let from = vm.heap.as_str(args[1]).unwrap_or("").to_string();
    let to = vm.heap.as_str(args[2]).unwrap_or("").to_string();
    Ok(vm.heap.alloc_str(s.replace(&from, &to)))
}

pub fn str_starts_with(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 2 {
        return Err(RuntimeError::new("`str.starts_with` expects 1 prefix"));
    }
    let s = vm.heap.as_str(args[0]).unwrap_or("");
    let p = vm.heap.as_str(args[1]).unwrap_or("");
    Ok(Value::bool(s.starts_with(p)))
}

pub fn str_ends_with(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 2 {
        return Err(RuntimeError::new("`str.ends_with` expects 1 suffix"));
    }
    let s = vm.heap.as_str(args[0]).unwrap_or("");
    let p = vm.heap.as_str(args[1]).unwrap_or("");
    Ok(Value::bool(s.ends_with(p)))
}

pub fn list_reverse(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 1 {
        return Err(RuntimeError::new("`list.reverse` expects 0 arguments"));
    }
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected list"))?;
    if let HeapObj::List(xs) = vm.heap.get_mut(id) {
        xs.reverse();
    }
    Ok(Value::NIL)
}

pub fn list_contains(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 2 {
        return Err(RuntimeError::new("`list.contains` expects 1 value"));
    }
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected list"))?;
    let found = match vm.heap.get(id) {
        HeapObj::List(xs) => xs.iter().any(|&x| vm.heap.values_equal(x, args[1])),
        _ => false,
    };
    Ok(Value::bool(found))
}

pub fn list_slice(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 3 {
        return Err(RuntimeError::new("`list.slice` expects `(start, end)`"));
    }
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected list"))?;
    let s = vm.heap.as_int(args[1]).unwrap_or(0).max(0) as usize;
    let e = vm.heap.as_int(args[2]).unwrap_or(0).max(0) as usize;
    let sliced = match vm.heap.get(id) {
        HeapObj::List(xs) => {
            let end = e.min(xs.len());
            let start = s.min(end);
            xs[start..end].to_vec()
        }
        _ => Vec::new(),
    };
    Ok(vm.heap.alloc_val(HeapObj::List(sliced)))
}

pub fn map_values(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 1 {
        return Err(RuntimeError::new("`map.values` expects 0 arguments"));
    }
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected map"))?;
    let vals = match vm.heap.get(id) {
        HeapObj::Map(entries) => entries.iter().map(|&(_, v)| v).collect(),
        _ => Vec::new(),
    };
    Ok(vm.heap.alloc_val(HeapObj::List(vals)))
}

pub fn map_remove(vm: &mut Vm, args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() != 2 {
        return Err(RuntimeError::new("`map.remove` expects 1 key"));
    }
    let id = args[0]
        .as_obj()
        .ok_or_else(|| RuntimeError::new("expected map"))?;
    let pos = match vm.heap.get(id) {
        HeapObj::Map(entries) => entries
            .iter()
            .position(|&(k, _)| vm.heap.values_equal(k, args[1])),
        _ => None,
    };
    if let Some(p) = pos {
        vm.heap.map_invalidate(id);
        if let HeapObj::Map(entries) = vm.heap.get_mut(id) {
            let (_, v) = entries.remove(p);
            return Ok(v);
        }
    }
    Ok(Value::NIL)
}
