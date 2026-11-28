pub mod build;
pub mod emit;
pub mod runtime_c;
pub mod types;

pub use build::{build_native, default_output_path, BuildOptions, BuildResult};
pub use emit::{emit_c, CodegenOutput};

#[cfg(test)]
mod tests {
    use std::process::Command;

    use astez_diagnostics::FileId;
    use astez_parser::parse_source;

    use super::*;

    #[test]
    fn compiles_and_executes_native_fib_and_unboxed_struct() {
        let src = r#"
extern "C" fn puts(s: ptr<u8>) -> i32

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

fn fib(n) {
    if n <= 1 {
        return n
    }
    fib(n - 1) + fib(n - 2)
}

puts("hello-from-c-ffi")
v1 := Vec3(1.0, 2.0)
v2 := Vec3(y: 5.0, x: 4.0, z: 6.0)
v1.scale(2.0)
print("dot=$(v1.dot(v2)) fib20=$(fib(20))")
"#;
        let parsed = parse_source(src, FileId(0));
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);

        let exe_path = std::env::temp_dir().join(format!(
            "astez_native_test_{}.exe",
            std::process::id()
        ));
        let res = build_native(
            &parsed.program,
            &BuildOptions {
                output_path: exe_path.clone(),
                release: true,
                keep_c: false,
            },
        )
        .expect("native build failed");
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

        let run = Command::new(&exe_path)
            .output()
            .expect("failed to execute compiled Astez native binary");
        let _ = std::fs::remove_file(&exe_path);
        assert!(run.status.success());
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(stdout.contains("hello-from-c-ffi"), "stdout: {}", stdout);
        assert!(stdout.contains("dot=28 fib20=6765"), "stdout: {}", stdout);
    }

    #[test]
    fn compiles_and_executes_native_bump_arena_and_enum_match() {
        let src = r#"
type Packet {
    seq: i64
    bytes: i64
}

enum Status {
    Ok(i64)
    Err(str)
}

with arena as a {
    mut sum := 0
    for i in 0..1000 {
        p := a.alloc(Packet, i, 64)
        sum += p.bytes
    }
    print("arena_count=$(a.count) sum=$sum")
}

st := Status.Ok(77)
match st {
    Status.Ok(v) if v > 50 => print("matched=$v")
    Status.Err(m) => print("err=$m")
    _ => {}
}
"#;
        let parsed = parse_source(src, FileId(0));
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);

        let exe_path = std::env::temp_dir().join(format!(
            "astez_arena_test_{}.exe",
            std::process::id()
        ));
        let res = build_native(
            &parsed.program,
            &BuildOptions {
                output_path: exe_path.clone(),
                release: true,
                keep_c: false,
            },
        )
        .expect("native arena build failed");
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

        let run = Command::new(&exe_path).output().expect("failed to run");
        let _ = std::fs::remove_file(&exe_path);
        assert!(run.status.success());
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(stdout.contains("arena_count=1000 sum=64000"), "stdout: {}", stdout);
        assert!(stdout.contains("matched=77"), "stdout: {}", stdout);
    }

    #[test]
    fn compiles_and_executes_native_lists_result_try_and_multicore_threads() {
        let src = r#"
fn safe_div(a: i64, b: i64) -> i64 ! str {
    if b == 0 {
        return Err("zero")
    }
    Ok(a / b)
}

fn calc(x: i64, y: i64) -> i64 ! str {
    q := safe_div(x, y)!
    Ok(q + 5)
}

fn double(x: i64) -> i64 = x * 2

xs := [10, 20, 30]
xs.push(40)
mut sum := 0
for n in xs {
    sum += n |> double
}

port := parse_int("9090") ?? 8080

match calc(20, 4) {
    Ok(v) => print("sum=$sum port=$port ok=$v")
    Err(e) => print("err=$e")
}

match calc(20, 0) {
    Ok(v) => print("ok=$v")
    Err(e) => print("caught=$e")
}

ch := chan()
t1 := spawn(() -> {
    ch.send("native-thread-ok")
    123
})
msg := ch.recv()
joined := t1.join()
print("msg=$msg joined=$joined")
"#;
        let parsed = parse_source(src, FileId(0));
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);

        let exe_path = std::env::temp_dir().join(format!(
            "astez_full_aot_test_{}.exe",
            std::process::id()
        ));
        let res = build_native(
            &parsed.program,
            &BuildOptions {
                output_path: exe_path.clone(),
                release: true,
                keep_c: false,
            },
        )
        .expect("native full build failed");
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

        let run = Command::new(&exe_path).output().expect("failed to run");
        let _ = std::fs::remove_file(&exe_path);
        assert!(run.status.success());
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(stdout.contains("sum=200 port=9090 ok=10"), "stdout: {}", stdout);
        assert!(stdout.contains("caught=zero"), "stdout: {}", stdout);
        assert!(stdout.contains("msg=native-thread-ok joined=123"), "stdout: {}", stdout);
    }

    #[cfg(windows)]
    #[test]
    fn compiles_win32_extern_c_without_windows_h_prototype_conflict() {
        let src = r#"
extern "C" fn GetTickCount64() -> i64
extern "system" fn GetCurrentProcessId() -> u32

t := GetTickCount64()
pid := GetCurrentProcessId()
assert(t > 0, "tick count should be positive")
assert(pid > 0, "pid should be positive")
print("win32_ok pid=$pid pow=$(math.pow(2.0, 4.0)) ms=$(time.now_ms())")
"#;
        let parsed = parse_source(src, FileId(0));
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);

        let exe_path = std::env::temp_dir().join(format!(
            "astez_win32_ffi_test_{}.exe",
            std::process::id()
        ));
        let res = build_native(
            &parsed.program,
            &BuildOptions {
                output_path: exe_path.clone(),
                release: true,
                keep_c: false,
            },
        )
        .expect("win32 FFI native build failed");
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

        let run = Command::new(&exe_path).output().expect("failed to run");
        let _ = std::fs::remove_file(&exe_path);
        assert!(run.status.success());
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(stdout.contains("win32_ok pid="), "stdout: {}", stdout);
        assert!(stdout.contains("pow=16"), "stdout: {}", stdout);
    }
}
