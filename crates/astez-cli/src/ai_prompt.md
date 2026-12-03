# Astez (`.az`) — Complete AI Coding & Vibecoding Guide

You are writing **Astez** (`.az`), a curly-brace, semicolon-free general-purpose & systems programming language with gradual typing, O(1) arenas, cycle-safe GC, real multi-threaded concurrency, and native `-O3` AOT compilation via the **`vyloz`** CLI toolchain.

---

## 1. Golden Rules (Avoid Mistakes from Python/Rust/JS)

| Do NOT write | Write this in Astez (`.az`) |
| :--- | :--- |
| `let x = 10;` / `const x = 10;` / `var x = 10;` | `x := 10` (immutable by default, **NO semicolons**) |
| `let mut x = 0;` | `mut x := 0` |
| `x: int = 10` | `x: i64 := 10` (types: `i64`, `f64`, `bool`, `str`, `T?`, `T ! E`) |
| `def f(x):` / `function f(x)` | `fn f(x) { ... }` or 1-line `fn f(x) = x * x` |
| `x => x * 2` or `\|x\| x * 2` | `x -> x * 2` or `(a, b) -> { ... }` (`=>` is ONLY for `match` arms!) |
| `struct Foo` / `impl Foo` | `type Foo { x: f64, y: f64 }` and `on Foo { fn ... }` |
| `&&` / `\|\|` / `!cond` | `and` / `or` / `not cond` (postfix `!` is Result unwrap/try!) |
| `a // b` (Python floor div) | `a div b` (`//` is ALWAYS a line comment!) |
| `result?` (Rust try) | `result!` (Astez uses postfix `!` to unwrap `Ok` or early-return `Err`) |
| `None` / `null` / `undefined` | `nil` |
| `{}` for an empty map | `#{}` or `#{ "k": 1 }` (`{}` alone is an empty block; `#{ ... }` is always a Map!) |
| `async fn` / `await` | `t := spawn(() -> { ... })` + `t.join()` + `ch := chan()` |
| `self.x = 1` inside `fn f(self)` | Use `mut self`: `fn f(mut self) { self.x = 1 }` |
| Returning arena-allocated objects out of `with arena` | Only return primitives/owned copies; arena pointers cannot escape (`E0311`) |

---

## 2. Syntax Quick Reference

### Variables, Comments, Strings & Operators
```astez
// Line comment (`//` is comment only; use `div` for floor integer division)
/* Nested /* block */ comment */
x := 42                  // immutable
big_u64 := 18446744073709551615 // u64 literals up to u64::MAX supported
q := 10 div 3            // 3 (floor integer division; -7 div 2 == -4)
mut count: i64 := 0      // mutable with optional static type
count += 1
(a, b) := (10, 20)       // tuple destructuring

name := "Astez"
msg := "Hello $name! 2+2=$(2 + 2), price=$100"
port := parse_int("bad") ?? 8080   // optional coalescing
```

### Functions, Lambdas & Pipes
```astez
fn square(x: i64) -> i64 = x * x

fn greet(who: str, times: i64 = 1) {
    for i in 0..times {
        print("Hi $who #$(i + 1)")
    }
}

// Last expression in a block is returned implicitly
fn fib(n: i64) -> i64 {
    if n <= 1 { return n }
    fib(n - 1) + fib(n - 2)
}

// Pipe operator |> injects left side as FIRST argument of right call
nums := [1, 2, 3, 4, 5]
evens := nums
    |> filter(n -> n % 2 == 0)
    |> map(n -> n * 10)
```

### Types, Methods (`type` / `on`), Enums & Pattern Matching (`match`)
```astez
pub type Vec3 {
    x: f64
    y: f64
    z: f64 = 0.0
}

on Vec3 {
    pub fn dot(self, other: Vec3) -> f64 =
        self.x * other.x + self.y * other.y + self.z * other.z

    pub fn scale(mut self, f: f64) {
        self.x *= f
        self.y *= f
        self.z *= f
    }
}

v1 := Vec3(1.0, 2.0)               // z defaults to 0.0
v2 := Vec3(y: 4.0, x: 3.0, z: 5.0) // named arguments
v1.scale(2.0)

enum Shape {
    Circle(f64)
    Rect(f64, f64)
}

fn area(s: Shape) -> f64 {
    match s {
        Shape.Circle(r) => 3.14159 * r * r
        Shape.Rect(w, h) => w * h
    }
}
```

### Error Handling (`Ok` / `Err` + postfix `!`)
```astez
fn safe_div(a: i64, b: i64) -> i64 ! str {
    if b == 0 { return Err("division by zero") }
    Ok(a / b)
}

fn compute(x: i64, y: i64) -> i64 ! str {
    q := safe_div(x, y)!   // unwraps Ok, or early-returns Err
    Ok(q + 10)
}

match compute(20, 4) {
    Ok(val) => print("result = $val")
    Err(e) => print("error: $e")
}
```

### Multi-File Modules (`import` / `from ... import`)
```astez
// math_ops.az
pub fn add(a: i64, b: i64) -> i64 = a + b

// main.az
import math_ops as m
from math_ops import add
print(m.add(2, 3) + add(4, 5))
```

### Arenas (`with arena`), Cycle-Safe GC, Concurrency (`spawn`/`chan`) & C FFI
```astez
// O(1) deterministic bump-pointer arena (zero GC pauses)
with arena as a {
    for i in 0..1000 {
        p := a.alloc(Vec3, 1.0, 2.0, 3.0)
    }
}

// Multi-core OS threads with channels (no async/await, zero data races)
ch := chan()
t := spawn(() -> {
    ch.send("done")
    42
})
msg := ch.recv()
res := t.join()

// Direct C FFI (in native AOT builds)
extern "C" fn puts(s: ptr<u8>) -> i32
```

---

## 3. Built-in Standard Library (Zero External Dependencies)

- **Core:** `print(args...)`, `len(x)`, `str(x)`, `int(x)`, `float(x)`, `ord(c)`, `chr(n)`, `bytes_to_str(bytes)`, `parse_int(s) -> i64?`, `typeof(x)`, `assert(cond, msg?)`, `range(start, end)`, `Ok(v)`, `Err(e)`, `gc() -> i64`, `heap_stats() -> (live, reclaimed)`
- **Collections:** `filter(list, pred)`, `map(list, f)`, `each(list, f)`, `reduce(list, init, f)`
  - `str` methods: `.len`, `.byte_len`, `.byte_at(i)`, `.slice(start, end)`, `.upper()`, `.lower()`, `.trim()`, `.split(sep)`, `.contains(sub)`, `.replace(old, new)`, `.starts_with(pre)`, `.ends_with(suf)`
  - `list` methods: `.len`, `.push(v)`, `.pop()`, `.clear()`, `.join(sep)`, `.reverse()`, `.contains(v)`, `.slice(start, end)`
  - `map` methods: `.len`, `.keys()`, `.values()`, `.has(k)`, `.get(k, default)`, `.remove(k)`
- **`json`:** `json.parse(text) -> any ! str`, `json.stringify(val) -> str`
- **`http`:** `http.get(url) -> Map ! str` (returns `#{"status", "body"}`), `http.serve(addr, req -> resp)`, `http.serve_once(addr, req -> resp)` (`req` has `"method"`, `"path"`, `"body"`; `resp` is string or `#{"status", "content_type", "body"}`)
- **`os`:** `os.args()`, `os.env(key)`, `os.cwd() -> str`, `os.platform()`, `os.exec(cmd, args?) -> Map ! str` (`#{"code", "status", "stdout", "stderr"}`)
- **`fs`:** `fs.open(path) -> File ! str` (`.read_line()`, `.close()`), `fs.read_text(path)` / `fs.read(path)`, `fs.write_text(path, content)` / `fs.write(path, content)`, `fs.exists(path)`, `fs.list_dir(path)`, `fs.mkdir(path)`, `fs.remove(path)`
- **`math`:** `math.sqrt`, `math.abs`, `math.pow`, `math.sin`, `math.cos`, `math.log`, `math.log2`, `math.log10`, `math.exp`, `math.floor`, `math.ceil`, `math.min`, `math.max`, `math.pi` / `math.PI`, `math.e` / `math.E`
- **`time`:** `time.now() -> f64`, `time.ms() -> i64` (alias `time.now_ms()`), `time.sleep(ms: i64)`
- **Libraries & Packages:** Place reusable libraries in `libs/<pkg>/` (`src/mod.az`) or `[dependencies]` in `az.toml`; scaffold with `vyloz new --lib <name>`. Built-in bioinformatics library: `bioaz` (`bioaz.seq`, `bioaz.fastq`, `bioaz.kmer`, `bioaz.align`, `bioaz.clinical` — clinical functions validate finite/physiological bounds and return `f64 ! str` / `i64 ! str`).
- **Entrypoint:** If a top-level `fn main()` exists and is not called explicitly at top level, both VM and Native AOT execute `main()` once automatically.

---

## 4. Toolchain Commands & Vibecoding Loop (`vyloz`)

**ALWAYS verify generated `.az` code using the compiler-in-the-loop workflow:**
1. `vyloz check <file.az>` — fast static syntax, gradual type, and ownership check (fix any `E0xxx` diagnostics immediately).
2. `vyloz run <file.az>` — execute on the Register VM (supports dynamic typing, JSON, HTTP, OS, FS, multi-file imports, multi-threading, GC).
3. `vyloz test [--aot | --both] [file_or_dir]` — runs all `fn test_*()` functions on the VM, Native AOT (`--aot`), or both backends with output parity verification (`--both`).
4. `vyloz build --release [--native-cpu] [-l <lib>] <file.az> -o app.exe` — AOT-compiles via GCC, Clang, or MSVC `cl.exe` to a tiny standalone native binary (supports `i64`/`u8`/`u32`/`u64`/`f64`/`bool`/`str`, `type`/`on`, `enum`/`match`, `with arena`, typed `List<T>`, `Map<K, V>`, `File` streaming, `Result !`, `??`, `|>`, `spawn`/`chan`, and `extern "C"`).
5. `vyloz fmt <file.az>` — canonically formats `.az` source.
