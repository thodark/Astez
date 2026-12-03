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
                release: true,
                ..BuildOptions::new(exe_path.clone())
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
        assert!(stdout.contains("dot=28.0 fib20=6765"), "stdout: {}", stdout);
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
                release: true,
                ..BuildOptions::new(exe_path.clone())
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
                release: true,
                ..BuildOptions::new(exe_path.clone())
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
                release: true,
                ..BuildOptions::new(exe_path.clone())
            },
        )
        .expect("win32 FFI native build failed");
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

        let run = Command::new(&exe_path).output().expect("failed to run");
        let _ = std::fs::remove_file(&exe_path);
        assert!(run.status.success());
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(stdout.contains("win32_ok pid="), "stdout: {}", stdout);
        assert!(stdout.contains("pow=16.0"), "stdout: {}", stdout);
    }

    #[test]
    fn compiles_and_executes_bio_maps_bytes_streaming_and_struct_results() {
        let temp_txt = std::env::temp_dir().join(format!(
            "astez_bio_stream_{}.txt",
            std::process::id()
        ));
        let temp_txt_escaped = temp_txt.to_string_lossy().replace('\\', "/");
        let src = format!(
            r#"
type Summary {{
    lines: i64
    total_len: i64
}}

fn count_file(path: str) -> Summary ! str {{
    f := fs.open(path)!
    mut lines: i64 := 0
    mut total_len: i64 := 0
    mut line := f.read_line()
    while line != nil {{
        lines += 1
        total_len += line.len
        line = f.read_line()
    }}
    f.close()
    Ok(Summary(lines, total_len))
}}

buf: List<u8> := []
buf.push(65)
buf.push(67)
buf.push(71)
buf.push(84)
dna := bytes_to_str(buf)
assert(dna == "ACGT", "bytes_to_str")
assert(dna.byte_at(1) == 67, "byte_at")
assert(dna.slice(1, 3) == "CG", "slice")

counts: Map<i64, i64> := #{{}}
counts[10] += 3
counts[10] += 2
counts[20] = 7
assert(counts.len == 2, "map len")
assert(counts.get(10, 0) == 5, "map get")
assert(counts.has(20), "map has")

str_counts: Map<str, i64> := #{{"ATG": 4}}
str_counts["ATG"] += 1
assert(str_counts["ATG"] == 5, "str map")

fs.write_text("{path}", "ACGT\nTGCA\n")!
sum := count_file("{path}")!
print("dna=$dna lines=$(sum.lines) total=$(sum.total_len) log2=$(math.log2(8.0))")
"#,
            path = temp_txt_escaped
        );

        let parsed = parse_source(&src, FileId(0));
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);

        let exe_path = std::env::temp_dir().join(format!(
            "astez_bio_aot_test_{}.exe",
            std::process::id()
        ));
        let res = build_native(
            &parsed.program,
            &BuildOptions {
                release: true,
                ..BuildOptions::new(exe_path.clone())
            },
        )
        .expect("bio AOT build failed");
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

        let run = Command::new(&exe_path).output().expect("failed to run");
        let _ = std::fs::remove_file(&exe_path);
        let _ = std::fs::remove_file(&temp_txt);
        assert!(
            run.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(
            stdout.contains("dna=ACGT lines=2 total=8 log2=3.0"),
            "stdout: {}",
            stdout
        );
    }

    #[test]
    fn compiles_and_executes_native_implicit_tail_if_and_match_returns() {
        let src = r#"
enum Kind {
    Pos(i64)
    Neg(i64)
    Zero
}

fn sigmoid_like(x: f64) -> f64 {
    if x >= 0.0 {
        1.0 / (1.0 + math.exp(-x))
    } elif x < -10.0 {
        0.0
    } else {
        ex := math.exp(x)
        ex / (1.0 + ex)
    }
}

fn eval_kind(k: Kind) -> i64 {
    match k {
        Kind.Pos(v) => v * 2
        Kind.Neg(v) => {
            neg := -v
            neg
        }
        Kind.Zero => 0
    }
}

s1 := sigmoid_like(0.0)
s2 := sigmoid_like(-2.0)
a := eval_kind(Kind.Pos(7))
b := eval_kind(Kind.Neg(5))
c := eval_kind(Kind.Zero)
assert(s1 == 0.5, "s1")
assert(s2 > 0.11 and s2 < 0.13, "s2")
assert(a == 14 and b == -5 and c == 0, "kind")
print("tail_ok")
"#;
        let parsed = parse_source(src, FileId(0));
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);

        let exe_path = std::env::temp_dir().join(format!(
            "astez_tail_ret_test_{}.exe",
            std::process::id()
        ));
        let res = build_native(
            &parsed.program,
            &BuildOptions {
                release: true,
                ..BuildOptions::new(exe_path.clone())
            },
        )
        .expect("tail return AOT build failed");
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

        let run = Command::new(&exe_path).output().expect("failed to run");
        let _ = std::fs::remove_file(&exe_path);
        assert!(
            run.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(stdout.contains("tail_ok"), "stdout: {}", stdout);
    }

    #[test]
    fn compiles_and_executes_native_os_args_and_platform() {
        let src = r#"
argv := os.args()
plat := os.platform()
assert(argv.len >= 3, "argv len")
print("len=$(argv.len) a1=$(argv[1]) a2=$(argv[2]) plat=$plat")
"#;
        let parsed = parse_source(src, FileId(0));
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);

        let exe_path = std::env::temp_dir().join(format!(
            "astez_os_args_test_{}.exe",
            std::process::id()
        ));
        let res = build_native(
            &parsed.program,
            &BuildOptions {
                release: true,
                ..BuildOptions::new(exe_path.clone())
            },
        )
        .expect("os args AOT build failed");
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

        let run = Command::new(&exe_path)
            .args(["decode", "--min-aa"])
            .output()
            .expect("failed to run");
        let _ = std::fs::remove_file(&exe_path);
        assert!(
            run.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(
            stdout.contains("len=3 a1=decode a2=--min-aa plat="),
            "stdout: {}",
            stdout
        );
    }
}
