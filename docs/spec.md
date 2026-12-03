# Astez (`.az`) Language Specification

This document defines the lexical, syntactic, semantic, and toolchain specification of **Astez (`.az`)** — a compact curly-brace, semicolon-free programming language designed to combine scripting-level readability with systems-level native performance.

---

## 1. Lexical Structure

### 1.1 Encoding & Comments
- Source files use the `.az` extension and UTF-8 encoding.
- Line comments: `// ...` (`//` is strictly a line comment; use `div` for floor integer division)
- Block comments (nestable): `/* ... /* ... */ ... */`

### 1.2 Newline-Terminated Statements (Optional Semicolons)
- Statements are terminated automatically by newlines at top level and inside `{ ... }` blocks.
- Newlines are automatically ignored inside `(...)` and `[...]` (except inside nested `{ ... }` blocks such as multi-line lambdas inside `spawn(() -> { ... })`), and before continuation operators (`|>`, `.`, `?.`).
- Semicolons (`;`) remain valid for combining multiple short statements on a single line (`a := 1; b := 2`).

### 1.3 Keywords
```text
fn       mut      type     enum     trait    on       for
if       elif     else     while    loop     in       match
return   break    continue import   from     as       pub
with     extern   unsafe   and      or       not      div
true     false    nil      self     weak     move
```

### 1.4 Literals & String Interpolation (`$`)
- **Integers:** `42`, `1_000_000`, `0xff_00`, `0b1010_0101`, `0o755`, including full 64-bit unsigned (`u64`) literals up to `18446744073709551615` (`0xcbf29ce484222325`) in both the Register VM and Native AOT.
- **Floats:** `3.14`, `1e-5`, `2.5e+10` (cleanly disambiguated from range literals like `0..10`).
- **String Interpolation:**
  - Identifier interpolation: `"Hello $name"`
  - Arbitrary expression interpolation: `"Sum = $(a + b)"`
  - A `$` followed by digits or whitespace (`"$100"`) stays literal; escape with `\$`.
- **Characters:** `'a'`, `'\n'`.
- **Maps:** `#{}` (empty map, avoiding ambiguity with `{}` blocks) or `#{"a": 1, "b": 2}`.

---

## 2. Operator Precedence (Lowest to Highest)

| Precedence | Operators | Associativity | Description |
| :-: | :--- | :--- | :--- |
| 1 | `\|>` | Left | Pipe (injects LHS as first argument of RHS call) |
| 2 | `??` | Right | Optional coalescing (fallback when LHS is `nil`) |
| 3 | `or` | Left | Logical OR |
| 4 | `and` | Left | Logical AND |
| 5 | `==` `!=` `<` `<=` `>` `>=` | Left | Comparison |
| 6 | `..` `..=` | Non-associative | Exclusive / inclusive ranges |
| 7 | `\|` | Left | Bitwise OR |
| 8 | `^` | Left | Bitwise XOR |
| 9 | `&` | Left | Bitwise AND |
| 10 | `<<` `>>` | Left | Bit shifts |
| 11 | `+` `-` | Left | Addition, subtraction |
| 12 | `*` `/` `div` `%` | Left | Multiplication, division, floor integer division, modulo |
| 13 | `**` | Right | Exponentiation |
| 14 | `-` `not` `~` | Prefix | Unary negation, logical NOT, bitwise NOT |
| 15 | `f(...)` `.x` `?.x` `[i]` `!` | Postfix | Call, member access, optional chain, index, `Result` unwrap/try |

---

## 3. Core Language Constructs

### 3.1 Bindings & Gradual Types
```astez
x := 10                  // immutable by default
mut count := 0           // mutable binding
port: u16 := 8080        // optional static type annotation
(a, b) := (1, 2)         // tuple destructuring
```
Supported type syntax includes primitives (`i8`..`i64`, `u8`..`u64`, `isize`, `usize`, `f32`, `f64`, `bool`, `str`, `char`, `void`, `any`), generics (`Vec<T>`, `ptr<u8>`), slices (`[u8]`), optionals (`T?`), results (`T ! E`), tuples (`(A, B)`), and function types (`fn(i64) -> i64`).

### 3.2 Functions & Lambdas
```astez
// Single-expression function
fn square(x: i64) -> i64 = x * x

// Block function with implicit last-expression return
fn clamp(x: i64, lo: i64, hi: i64) -> i64 {
    if x < lo { return lo }
    if x > hi { return hi }
    x
}

// Entrypoint: if a top-level `fn main()` is defined and not explicitly called
// at top level, both the Register VM and Native AOT run `main()` once automatically.

// Lambdas (`->` for lambdas, `=>` exclusively for match arms)
evens := [1, 2, 3, 4] |> filter(n -> n % 2 == 0)
sum := reduce([1, 2, 3], 0, (acc, n) -> acc + n)
```

### 3.3 Types, Methods (`type` / `on`), Enums & `match`
```astez
pub type Vec3 {
    x: f64
    y: f64
    z: f64 = 0.0
}

on Vec3 {
    pub fn dot(self, other: Vec3) -> f64 =
        self.x * other.x + self.y * other.y + self.z * other.z

    // Mutating methods require explicit `mut self` (checked at compile time: E0312)
    pub fn scale(mut self, factor: f64) {
        self.x *= factor
        self.y *= factor
        self.z *= factor
    }
}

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

### 3.4 Error Handling (`Ok` / `Err` + Postfix `!`)
```astez
fn safe_div(a: i64, b: i64) -> i64 ! str {
    if b == 0 { return Err("division by zero") }
    Ok(a / b)
}

fn compute(x: i64, y: i64) -> i64 ! str {
    q := safe_div(x, y)!   // unwraps Ok or early-returns Err
    Ok(q + 10)
}
```

---

## 4. Modules, Memory Management & Concurrency

### 4.1 Multi-File Modules (`import` / `from ... import`)
- `import math_ops` or `import math_ops as m` resolves `./math_ops.az` (or `./math_ops/mod.az`) relative to the importing file, project `src/`, `az.toml` `[dependencies]`, or `libs/<pkg>/` (`ASTEZ_LIB_PATH`).
- `from vec_ops import Vec2` or `from math_ops import cube as c` imports specific symbols directly.
- Marking declarations with `pub` enables explicit module encapsulation; importing non-`pub` items triggers `E0151`. Circular imports are rejected with `E0152`.
- Modules are linked at the AST level, so multi-file projects and libraries (e.g. `bioaz`) work identically across `vyloz check`, `vyloz run`, `vyloz test`, and `vyloz build --release`.

### 4.2 Hybrid Memory Management (O(1) Arena + Cycle-Safe GC)
- **Deterministic Arenas (`with arena as a { ... }`):** Objects allocated via `a.alloc(Type, ...)` live in a linear bump-pointer arena and are freed in O(1) when exiting the block. Returning or assigning arena values outside the block is rejected statically (`E0311`).
- **Cycle-Safe Mark-Sweep GC:** Dynamic heap objects outside arenas are automatically collected by a cycle-safe mark-sweep garbage collector (also invocable manually via `gc() -> i64`).

### 4.3 Structured Concurrency (`spawn` / `chan`)
- `spawn(() -> { ... })` runs a closure on a real OS thread with isolated state (no data races, no colored `async`/`await` functions).
- `chan()` creates a thread-safe message channel with `.send(v)`, `.recv()`, and `.close()`; tasks resolve via `.join()`.
- Supported on both the Register VM and Native AOT (`Win32` / `POSIX` threads).

### 4.4 C Foreign Function Interface
```astez
extern "C" fn puts(msg: ptr<u8>) -> i32
```
Zero-overhead direct C ABI calls in Native AOT builds (with `-l <lib>`, `-L <dir>`, or `[native] libs` in `az.toml`, compiled via GCC, Clang, or MSVC `cl.exe`).

---

## 5. Standard Library Reference

- **Built-ins:** `print`, `input`, `len`, `str`, `int`, `float`, `ord`, `chr`, `bytes_to_str`, `parse_int`, `typeof`, `assert`, `range`, `Ok`, `Err`, `spawn`, `chan`, `gc`, `heap_stats`
- **Functional:** `filter`, `map`, `each`, `reduce`
- **Methods:**
  - `str`: `.len`, `.byte_len`, `.byte_at(i)`, `.slice(start, end)`, `.upper()`, `.lower()`, `.trim()`, `.split(sep)`, `.contains(sub)`, `.replace(old, new)`, `.starts_with(pre)`, `.ends_with(suf)`
  - `list`: `.len`, `.push(v)`, `.pop()`, `.clear()`, `.join(sep)`, `.reverse()`, `.contains(v)`, `.slice(start, end)`
  - `map`: `.len`, `.keys()`, `.values()`, `.has(k)`, `.get(k, default)`, `.remove(k)`
- **`json`:** `json.parse(text) -> any ! str`, `json.stringify(val) -> str`
- **`http`:** `http.get(url) -> Map ! str`, `http.serve(addr, handler)`, `http.serve_once(addr, handler)`
- **`os`:** `os.args()`, `os.env(key)`, `os.cwd() -> str`, `os.platform()`, `os.exec(cmd, args?) -> Map ! str` (`code`, `status`, `stdout`, `stderr`)
- **`fs`:** `fs.open(path) -> File ! str` (`.read_line()`, `.close()`), `fs.read_text` / `fs.read`, `fs.write_text` / `fs.write`, `fs.exists`, `fs.list_dir`, `fs.mkdir`, `fs.remove`
- **`math`:** `sqrt`, `abs`, `pow`, `sin`, `cos`, `log`, `log2`, `log10`, `exp`, `floor`, `ceil`, `min`, `max`, `pi` / `PI`, `e` / `E`
- **`time`:** `time.now()`, `time.ms()` / `time.now_ms()`, `time.sleep(ms)`
