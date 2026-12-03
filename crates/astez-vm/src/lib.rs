pub mod concurrency;
pub mod heap;
pub mod std_extra;
pub mod stdlib;
pub mod value;
pub mod vm;

pub use concurrency::{ChannelHandle, SendValue, TaskHandle};
pub use heap::{Heap, HeapObj};
pub use value::{ObjId, Value};
pub use vm::{RuntimeError, Vm};

#[cfg(test)]
mod tests {
    use astez_bytecode::compile_program;
    use astez_diagnostics::FileId;
    use astez_parser::parse_source;

    use super::*;

    fn eval_and_capture(src: &str) -> (Value, Vec<String>, Vm) {
        let parsed = parse_source(src, FileId(0));
        assert!(
            parsed.diagnostics.is_empty(),
            "parse errors: {:?}",
            parsed.diagnostics
        );
        let compiled = compile_program(&parsed.program);
        assert!(
            compiled.diagnostics.is_empty(),
            "compile errors: {:?}",
            compiled.diagnostics
        );
        let mut vm = Vm::new();
        vm.enable_output_capture();
        let val = vm.run_module(compiled.module).expect("runtime error");
        let out = vm.take_captured_output();
        (val, out, vm)
    }

    #[test]
    fn value_is_exact_8_bytes_nan_boxed() {
        assert_eq!(std::mem::size_of::<Value>(), 8);
        assert_eq!(Value::try_int(-42).unwrap().as_int(), Some(-42));
        assert_eq!(Value::try_int(0).unwrap().as_int(), Some(0));
        assert_eq!(
            Value::try_int(1_000_000_000).unwrap().as_int(),
            Some(1_000_000_000)
        );
        assert_eq!(Value::float(-3.14).as_float(), Some(-3.14));
        assert!(Value::float(f64::NAN).is_float());
        assert!(Value::NIL.is_nil());
        assert!(Value::UNINIT.is_uninit());
        assert_eq!(Value::bool(true).as_bool(), Some(true));
    }

    #[test]
    fn executes_hello_az_pipeline_and_interpolation() {
        let src = r#"
fn greet(name, times = 1) {
    for i in 0..times {
        print("Xin chào $name! (#$(i + 1))")
    }
}

users := ["An", "Bình", "Chi", "Dũng"]
users
    |> filter(u -> u.len > 2)
    |> each(u -> greet(u, 2))
"#;
        let (_, out, _) = eval_and_capture(src);
        assert_eq!(
            out,
            vec![
                "Xin chào Bình! (#1)",
                "Xin chào Bình! (#2)",
                "Xin chào Chi! (#1)",
                "Xin chào Chi! (#2)",
                "Xin chào Dũng! (#1)",
                "Xin chào Dũng! (#2)",
            ]
        );
    }

    #[test]
    fn executes_recursive_fibonacci() {
        let src = r#"
fn fib(n) {
    if n <= 1 {
        return n
    }
    fib(n - 1) + fib(n - 2)
}

fib(20)
"#;
        let (val, _, _) = eval_and_capture(src);
        assert_eq!(val.as_int(), Some(6765));
    }

    #[test]
    fn executes_closures_and_mutable_upvalues() {
        let src = r#"
fn make_counter(start) {
    mut n := start
    () -> {
        n += 1
        n
    }
}

c := make_counter(10)
a := c()
b := c()
d := c()
a + b + d
"#;
        let (val, _, _) = eval_and_capture(src);
        assert_eq!(val.as_int(), Some(11 + 12 + 13));
    }

    #[test]
    fn executes_types_defaults_named_args_enums_and_match() {
        let src = r#"
type Vec3 {
    x: f64
    y: f64
    z: f64 = 0.0
}

on Vec3 {
    fn dot(self, other: Vec3) -> f64 =
        self.x * other.x + self.y * other.y + self.z * other.z

    fn scale(mut self, f: f64) {
        self.x *= f
        self.y *= f
        self.z *= f
    }
}

v1 := Vec3(1.0, 2.0)
v2 := Vec3(y: 5.0, x: 4.0, z: 6.0)
v1.scale(2.0)
print(v1.z)
print(v1.dot(v2))
"#;
        let (_, out, _) = eval_and_capture(src);
        assert_eq!(out, vec!["0.0", "28.0"]);
    }

    #[test]
    fn executes_result_try_propagation_and_coalesce() {
        let src = r#"
fn safe_div(a, b) {
    if b == 0 {
        return Err("div by zero")
    }
    Ok(a / b)
}

fn pipeline(x, y) {
    q := safe_div(x, y)!
    Ok(q + 10)
}

match pipeline(20, 4) {
    Ok(v) => print("ok=$v")
    Err(e) => print("err=$e")
}

match pipeline(20, 0) {
    Ok(v) => print("ok=$v")
    Err(e) => print("err=$e")
}

port := parse_int("not-a-num") ?? 8080
print("port=$port")
"#;
        let (_, out, _) = eval_and_capture(src);
        assert_eq!(out, vec!["ok=15", "err=div by zero", "port=8080"]);
    }

    #[test]
    fn reclaims_arena_objects_deterministically_on_scope_exit() {
        let src = r#"
type Packet {
    id: i64
    size: i64
}

with arena as a {
    for i in 0..50 {
        p := a.alloc(Packet, i, i * 8)
    }
    print("allocated=$(a.count)")
}

(live, reclaimed) := heap_stats()
print("reclaimed=$reclaimed")
"#;
        let (_, out, vm) = eval_and_capture(src);
        assert_eq!(out[0], "allocated=50");
        // 50 Packet instances + 1 ArenaHandle reclaimed deterministically on exit
        assert!(
            vm.heap.reclaimed_count() >= 51,
            "expected >= 51 reclaimed objects, got {}",
            vm.heap.reclaimed_count()
        );
    }

    #[test]
    fn enforces_immutability_at_compile_time() {
        let src = "x := 10\nx = 20\n";
        let parsed = parse_source(src, FileId(0));
        let compiled = compile_program(&parsed.program);
        assert!(!compiled.diagnostics.is_empty());
        assert_eq!(compiled.diagnostics[0].code.as_deref(), Some("E0201"));
    }

    #[test]
    fn executes_multithreaded_spawn_and_channels() {
        let src = r#"
fn fib(n) {
    if n <= 1 { return n }
    fib(n - 1) + fib(n - 2)
}

ch := chan()
t1 := spawn(() -> {
    res := fib(20)
    ch.send(res)
    res * 2
})
t2 := spawn(() -> {
    ch.send(100)
    42
})

a := ch.recv()
b := ch.recv()
r1 := t1.join()
r2 := t2.join()
(a + b) + r1 + r2
"#;
        let (val, _, _) = eval_and_capture(src);
        assert_eq!(val.as_int(), Some((6765 + 100) + (6765 * 2) + 42));
    }

    #[test]
    fn collects_cyclic_garbage_automatically_and_manually() {
        let src = r#"
fn make_cycle() {
    a := #{ "name": "node_a" }
    b := #{ "name": "node_b", "ref": a }
    a["ref"] = b
}

for i in 0..200 {
    make_cycle()
}

freed := gc()
print("freed=$freed")
freed > 0
"#;
        let (val, _, vm) = eval_and_capture(src);
        assert_eq!(val.as_bool(), Some(true));
        assert!(
            vm.heap.reclaimed_count() >= 400,
            "expected cyclic maps to be reclaimed, got {}",
            vm.heap.reclaimed_count()
        );
    }

    #[test]
    fn executes_json_os_and_extended_collection_stdlib() {
        let src = r#"
data := #{ "lang": "Astez", "fast": true, "nums": [1, 2, 3] }
raw := json.stringify(data)
parsed := json.parse(raw)!
print(parsed["lang"])
print(parsed["fast"])
print(parsed["nums"].len)

s := "hello astez world"
print(s.starts_with("hello"))
print(s.ends_with("world"))
print(s.replace("astez", "vyloz"))

xs := [10, 20, 30, 40]
print(xs.contains(30))
print(xs.slice(1, 3).len)
xs.reverse()
print(xs[0])

plat := os.platform()
print(plat.len > 0)
"#;
        let (_, out, _) = eval_and_capture(src);
        assert_eq!(
            out,
            vec![
                "Astez",
                "true",
                "3",
                "true",
                "true",
                "hello vyloz world",
                "true",
                "2",
                "40",
                "true",
            ]
        );
    }

    #[test]
    fn executes_real_http_server_and_client_across_threads() {
        let src = r#"
ready := chan()
srv := spawn(() -> {
    ready.send("up")
    http.serve_once("127.0.0.1:18921", req -> #{
        "status": 200,
        "content_type": "application/json",
        "body": json.stringify(#{ "ok": true, "path": req["path"] })
    })!
})

ready.recv()
time.sleep(40)
resp := http.get("http://127.0.0.1:18921/api/ping")!
srv.join()
body := json.parse(resp["body"])!
print(resp["status"])
print(body["path"])
print(body["ok"])
"#;
        let (_, out, _) = eval_and_capture(src);
        assert_eq!(out, vec!["200", "/api/ping", "true"]);
    }

    #[test]
    fn transfers_structs_methods_and_enums_across_spawn_threads() {
        let src = r#"
type BoxVal {
    v: i64
    tag: str = "default"
}

on BoxVal {
    fn doubled(self) -> i64 = self.v * 2
}

enum Msg {
    Data(i64)
    Empty
}

fn make_box(n: i64) -> BoxVal = BoxVal(n, "worker")

ch := chan()
t := spawn(() -> {
    cfg := #{ "ready": true }
    ch.send(cfg["ready"])
    mut b := make_box(21)
    m := Msg.Data(b.doubled())
    match m {
        Msg.Data(x) => {
            ch.send(BoxVal(x, "from_thread"))
            x
        }
        Msg.Empty => 0
    }
})

ready := ch.recv()
received_box := ch.recv()
joined := t.join()
print("$ready|$(received_box.v)|$(received_box.doubled())|$(received_box.tag)|$joined")
"#;
        let (_, out, _) = eval_and_capture(src);
        assert_eq!(out, vec!["true|42|84|from_thread|42"]);
    }

    #[test]
    fn supports_stdlib_aliases_bom_nested_interp_and_multiline_spawn_with_maps() {
        let src = "\u{FEFF}
m := #{ \"k\": \"ok\" }
print(\"a=$(m[\"k\"]) b=$(m[\\\"k\\\"])\")

t1 := time.ms()
t2 := time.now_ms()
assert(t2 >= t1)

assert(math.PI == math.pi)
assert(math.pow(2.0, 3.0) == 8.0)
assert(math.cos(0.0) == 1.0)

// Verify multi-line spawn lambda containing `#{}` followed by `while`
ch := chan()
t := spawn(() -> {
    meta := #{ \"worker\": 1 }
    ch.send(meta[\"worker\"])
    mut i := 0
    while i < 3 {
        i += 1
    }
    i
})
assert(ch.recv() == 1)
assert(t.join() == 3)
print(\"all_ok\")
";
        let (_, out, _) = eval_and_capture(src);
        assert_eq!(out, vec!["a=ok b=ok", "all_ok"]);
    }

    #[test]
    fn reproduces_ghostmonitor_imported_struct_in_spawn_and_os_exec_keys() {
        let dir = std::env::temp_dir().join(format!(
            "astez_spawn_mod_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("box.az"),
            "pub type Box { v: i64 }\non Box { pub fn get(self) -> i64 = self.v }\npub fn make(v: i64) -> Box = Box(v)\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("main.az"),
            r#"
import box as b
t := spawn(() -> {
    x := b.make(42)
    x.get()
})
print(t.join())
"#,
        )
        .unwrap();

        let mut sm = astez_diagnostics::SourceMap::new();
        let loaded = astez_parser::load_project(&dir.join("main.az"), &mut sm);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);

        let compiled = compile_program(&loaded.program);
        assert!(compiled.diagnostics.is_empty(), "{:?}", compiled.diagnostics);

        let mut vm = Vm::new();
        vm.enable_output_capture();
        vm.run_module(compiled.module).expect("imported struct in spawn failed");
        assert_eq!(vm.take_captured_output(), vec!["42"]);
    }

    #[test]
    fn executes_module_with_over_256_constants_and_method_binding() {
        let mut src = String::new();
        for i in 0..280 {
            src.push_str(&format!("fn f_{i}() -> i64 = {i}\n"));
        }
        src.push_str(
            r#"
type Boxed {
    x: i64
}
on Boxed {
    fn inc(mut self, d: i64) {
        self.x += d
    }
}
enum Tag {
    A
    B(i64)
}
b := Boxed(10)
b.inc(5)
b.x += 2
opt := b?.x
t1 := Tag.A
t2 := Tag.B(b.x)
mut out := 0
match t1 {
    Tag.A => { out += 100 }
    Tag.B(v) => { out += v }
}
match t2 {
    Tag.A => {}
    Tag.B(v) => { out += v }
}
print("$(f_279()) $opt $out")
"#,
        );
        let (_, out, _) = eval_and_capture(&src);
        assert_eq!(out, vec!["279 17 117"]);
    }

    #[test]
    fn traps_smuggled_arena_object_with_generational_obj_id_even_after_slot_reuse() {
        let src = r#"
type Node {
    x: i64
}
holder := []
with arena as a {
    p := a.alloc(Node, 99)
    holder.push(p)
}
// Overwrite the recycled slab slot with a fresh string allocation
s := "reallocated_string_slot"
// Reading .x on dangling arena handle must fail with use-after-free, NOT "unknown string field"
holder[0].x
"#;
        let parsed = parse_source(src, FileId(0));
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let compiled = compile_program(&parsed.program);
        assert!(compiled.diagnostics.is_empty(), "{:?}", compiled.diagnostics);
        let mut vm = Vm::new();
        let err = vm
            .run_module(compiled.module)
            .expect_err("expected use-after-free error on dangling arena ref");
        assert!(
            err.message.contains("use-after-free"),
            "unexpected error message: {}",
            err.message
        );
    }

    #[test]
    fn executes_u64_literals_floor_div_and_auto_main() {
        let src = r#"
fn main() {
    max_u := 18446744073709551615
    h := 0xcbf29ce484222325
    assert(max_u > 9223372036854775807, "u64 > i64::MAX")
    assert(max_u > -1, "u64 > -1")
    assert((max_u ^ max_u) == 0, "u64 xor zero")
    assert(10 div 3 == 3 and -7 div 2 == -4 and 10.9 div 3.0 == 3, "div floor")
    print("$(max_u) $(h) $(10 div 3)")
}
"#;
        let (_, out, _) = eval_and_capture(src);
        assert_eq!(out, vec!["18446744073709551615 14695981039346656037 3"]);
    }
}
