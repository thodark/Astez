# Astez (`.az`)

<p align="center">
  <img src="./logo.png" alt="Astez Logo" width="220" />
</p>

<p align="center">
  <strong>Compact curly-brace ergonomics meets C/Rust-class native speed.</strong><br/>
  A general-purpose &amp; systems programming language with instant Register VM execution, <code>-O3</code> Native AOT compilation, deterministic O(1) arenas, cycle-safe GC, real OS threads, and an integrated LSP — built in <strong>100% safe Rust</strong> with <strong>zero external crate dependencies</strong>.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/language-Astez%20(.az)-7c3aed?style=flat-square" alt="Astez" />
  <img src="https://img.shields.io/badge/CLI-vyloz-2563eb?style=flat-square" alt="CLI vyloz" />
  <img src="https://img.shields.io/badge/rust-100%25%20safe%20(forbid%20unsafe)-orange?style=flat-square" alt="100% Safe Rust" />
  <img src="https://img.shields.io/badge/dependencies-0%20crates-16a34a?style=flat-square" alt="Zero Dependencies" />
  <img src="https://img.shields.io/badge/tests-52%20passing-10b981?style=flat-square" alt="Tests Passing" />
</p>

---

## Why Astez?

Astez gives you **clear `{}` blocks with zero syntactic clutter** — no semicolons, immutable-by-default `:=` bindings, one-line functions `fn f(x) = ...`, arrow lambdas `u -> ...`, pipe operators `|>`, and `$name` / `$(expr)` string interpolation — while scaling seamlessly from quick scripting on a 64-bit NaN-boxed Register VM to standalone `-O3` native executables (~60–80 KB).

```astez
// Scripting-grade clarity...
type Vec3 { x: f64, y: f64, z: f64 = 0.0 }

on Vec3 {
    fn dot(self, other: Vec3) -> f64 =
        self.x * other.x + self.y * other.y + self.z * other.z

    fn scale(mut self, k: f64) {
        self.x *= k; self.y *= k; self.z *= k
    }
}

// ...with deterministic O(1) arenas, Result propagation (!), and real OS threads
with arena as a {
    v := a.alloc(Vec3, 1.0, 2.0, 3.0)
    print("dot = $(v.dot(Vec3(4.0, 5.0, 6.0)))")
}

ch := chan()
worker := spawn(() -> {
    ch.send("computed on a real OS thread!")
    42
})
print("$(ch.recv()) -> $(worker.join())")
```

---

## Highlights

- **Compact `{}` Syntax:** No semicolons required, `x := 10` (immutable by default), `mut x := 0`, `fn square(x) = x * x`, `u -> u.len > 2`, `|>`, `??`, postfix `!` error propagation, `$var` / `$(expr)` interpolation, `type`/`on`, `enum`/`match` with guards.
- **Gradual Typing & Zero-Friction Ownership (`astez-types`):** Dynamic scripts run immediately; typed functions are statically verified with compile-time `mut self` checks (`E0312`), non-exhaustive `match` warnings (`W0301`), and arena escape prevention (`E0311`) — **no lifetime annotations (`'a`) required**.
- **Hybrid Memory Management (O(1) Arena + Cycle-Safe GC):** Objects inside `with arena as a { ... }` are bump-allocated and reclaimed deterministically in O(1) on scope exit (zero GC pauses). Objects outside arenas are automatically collected by a **cycle-safe Mark-Sweep GC** (`gc()`).
- **Multi-File Module System:** `import math_ops as m` and `from vec_ops import Vec2` with `pub` visibility enforcement (`E0151`) and circular-import detection (`E0152`) — working uniformly across the Type Checker, Register VM, and Native AOT compiler.
- **64-bit NaN-Boxed Register VM (`astez-vm`):** Compact 8-byte `Value` representation (100% safe Rust), O(1) global slot table, immediate instructions (`ADD_IMM`, `SUB_IMM`, `LE_IMM`), and interactive REPL (`vyloz repl`).
- **Native AOT Compiler + C FFI (`astez-codegen`):** `vyloz build --release` lowers Astez to specialized C11 and compiles via GCC `-O3` into standalone ~60–80 KB binaries supporting unboxed value structs, bump-pointer arenas, typed dynamic `List`s, `Result !`, `??`, `|>`, real Win32/POSIX OS threads (`spawn`/`chan`), and direct `extern "C"` FFI.
- **Zero-Dependency Production Stdlib:**
  - `json` — RFC-8259 `json.parse` & `json.stringify`
  - `http` — Pure-`std` HTTP/1.1 `http.serve`, `http.serve_once`, `http.get`
  - `os` — `os.args`, `os.env`, `os.cwd`, `os.platform`, `os.exec`
  - `fs` — `fs.read`, `fs.write`, `fs.exists`, `fs.list_dir`, `fs.mkdir`, `fs.remove`
  - `math`, `time`, `gc()`, `heap_stats()`, plus rich `str`/`list`/`map` methods
- **Full Developer & IDE Ecosystem:** Built-in formatter (`vyloz fmt`), test runner (`vyloz test`), project scaffolding (`vyloz new` with `az.toml` & `AGENTS.md`), zero-dependency JSON-RPC Language Server (`vyloz lsp`: diagnostics, completion, go-to-definition, symbol hover, formatting, rename), and ready-to-install VS Code / Antigravity IDE extension ([editors/astez-lang-0.1.0.vsix](editors/astez-lang-0.1.0.vsix)).

---

## Measured Benchmarks (Windows x86_64, GCC `-O3`)

| Benchmark | Register VM (`vyloz run`) | Native AOT (`vyloz build --release`) | Binary Size |
| :--- | :---: | :---: | :---: |
| Recursive `fib(30)` | 315 ms | **5 ms** (~63× faster) | 58.9 KB |
| Recursive `fib(40)` | — | **712 ms** | 60.1 KB |
| 10,000,000 × `Vec3.dot` (unboxed struct) | — | **36.1 ms** | 60.1 KB |
| 100,000 × Bump-Pointer `with arena` allocs | — | **0.86 ms** | 60.1 KB |
| 3 Parallel OS Threads × `fib(24)` (`spawn`/`chan`) | 17 ms | **< 1 ms** (`0 ms`) | 78.3 KB |
| Multi-file project (3 `.az` modules linked) | Instant | Native `-O3` | 73.5 KB |

---

## Installation & Quick Start

### Prerequisites
- **Rust toolchain** (`rustc` + `cargo`)
- **GCC / Clang** on `PATH` (only required for `vyloz build` native AOT binaries)

### Build & Install `vyloz`
```bash
git clone https://github.com/thodark/Astez.git
cd Astez
cargo install --path crates/astez-cli
vyloz --version
```

### Run Examples & Compile Native Binaries
```bash
# Run on the Register VM
vyloz run examples/hello.az
vyloz run examples/multi_module/main.az
vyloz run examples/web_and_json.az
vyloz run examples/concurrency.az

# Compile to standalone native -O3 executables
vyloz build --release examples/native_systems.az -o native_systems
vyloz build --release examples/multi_module/main.az -o multi_module
vyloz build --release examples/concurrency.az -o concurrency_native

# Test, format, audit native-readiness, or inspect IR/bytecode
vyloz test examples/stdlib_test.az
vyloz fmt --stdout examples/hello.az
vyloz check --perf examples/native_systems.az
vyloz disasm examples/bench_fib.az
vyloz emit-c examples/native_systems.az

# Scaffold a new project (generates az.toml, src/main.az, tests/, and AGENTS.md)
vyloz new my_app
cd my_app && vyloz run
```

---

## Workspace Architecture (10 Crates — Pure Rust `std`, `unsafe_code = "forbid"`)

| Crate | Responsibility |
| :--- | :--- |
| `astez-diagnostics` | `Span`, UTF-8/CRLF `SourceMap`, and Rust-style colored diagnostic renderer |
| `astez-ast` | Full AST definitions, tree dumper (`vyloz ast`), and canonical formatter (`vyloz fmt`) |
| `astez-lexer` | Brace-delimited tokenizer supporting `:=`, nested `/* */`, and `$var`/`$(expr)` strings |
| `astez-parser` | Recursive Descent + Pratt parser with error recovery & multi-file module loader (`load_project`) |
| `astez-types` | Gradual type checker, `mut self` & arena-escape ownership verifier, `--strict` & `--perf` |
| `astez-bytecode` | Fixed-width 32-bit register ISA, O(1) global slot table, compiler & disassembler |
| `astez-vm` | 64-bit NaN-boxed Register VM, O(1) arenas, cycle-safe GC, `json`/`http`/`os`/`fs`, OS threads |
| `astez-codegen` | Specialized C11/GCC AOT backend (`-O3`), dynamic lists, `Result !`, Win32/POSIX threads, C FFI |
| `astez-lsp` | Zero-dependency JSON-RPC Language Server (diagnostics, completion, definition, hover, fmt, rename) |
| `astez-cli` | Unified `vyloz` CLI binary (`run`, `build`, `test`, `fmt`, `new`, `repl`, `lsp`, `check`, `ai-prompt`) |

---

## Editor Support & AI-Assisted Coding

- **VS Code / Antigravity IDE Extension:** Install the pre-packaged VSIX ([editors/astez-lang-0.1.0.vsix](editors/astez-lang-0.1.0.vsix)) for syntax highlighting, custom `.az` file icons, Run/Test/Build/Format commands, and formatting integration. See [editors/vscode-astez/README.md](editors/vscode-astez/README.md).
- **AI / LLM Coding Support:** Every project scaffolded by `vyloz new` includes an `AGENTS.md` language guide, and you can export the compact LLM specification anytime with:
  ```bash
  vyloz ai-prompt
  ```

---

## Documentation

- [Language Specification (`docs/spec.md`)](docs/spec.md)
- [Changelog (`CHANGELOG.md`)](CHANGELOG.md)
- [AI Coding Guide (`AGENTS.md`)](AGENTS.md)
- [Editor Extension Guide (`editors/vscode-astez/README.md`)](editors/vscode-astez/README.md)
- [Examples (`examples/`)](examples/)
