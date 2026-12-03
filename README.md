# Astez (`.az`)

<p align="center">
  <img src="./logo.png" alt="Astez Logo" width="220" />
</p>

<p align="center">
  <strong>Compact curly-brace ergonomics meets C/Rust-class native speed.</strong><br/>
  A general-purpose &amp; systems programming language with instant Register VM execution, <code>-O3</code> Native AOT compilation, deterministic O(1) arenas, cycle-safe GC, real OS threads, and an integrated LSP — built in <strong>100% safe Rust</strong> with <strong>zero external crate dependencies</strong>.
</p>

<p align="center">
  <a href="https://github.com/thodark/Astez/actions/workflows/ci.yml"><img src="https://github.com/thodark/Astez/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <img src="https://img.shields.io/badge/language-Astez%20(.az)-7c3aed?style=flat-square" alt="Astez" />
  <img src="https://img.shields.io/badge/CLI-vyloz%20v0.2.0-2563eb?style=flat-square" alt="CLI vyloz" />
  <img src="https://img.shields.io/badge/rust-100%25%20safe%20(forbid%20unsafe)-orange?style=flat-square" alt="100% Safe Rust" />
  <img src="https://img.shields.io/badge/dependencies-0%20crates-16a34a?style=flat-square" alt="Zero Dependencies" />
  <img src="https://img.shields.io/badge/libraries-25%20official-0ea5e9?style=flat-square" alt="25 Official Libraries" />
  <img src="https://img.shields.io/badge/tests-87%20passing-10b981?style=flat-square" alt="Tests Passing" />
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
- **Multi-File Module & Library Ecosystem:** `import math_ops as m`, `from vec_ops import Vec2`, reusable libraries in `libs/<pkg>/` or `az.toml [dependencies]` (`vyloz new --lib <name>`), `pub` visibility enforcement (`E0151`), and circular-import detection (`E0152`) — working uniformly across the Type Checker, Register VM, and Native AOT compiler.
- **64-bit NaN-Boxed Register VM (`astez-vm`):** Compact 8-byte `Value` representation (100% safe Rust), O(1) global slot table, immediate instructions (`ADD_IMM`, `SUB_IMM`, `LE_IMM`), and interactive REPL (`vyloz repl`).
- **Native AOT Compiler + C FFI (`astez-codegen`):** `vyloz build --release` lowers Astez to specialized C11 and compiles via **GCC, Clang, or MSVC `cl.exe`** (auto-detected on Windows) with `-l`/`-L` C library linking (`-O3` / `/O2`, `--native-cpu`) into standalone binaries supporting unboxed value structs, bump-pointer arenas, typed dynamic `List<T>`, native open-addressing `Map<K, V>`, streaming `fs.open` `File` handles, `Result !`, `??`, `|>`, real Win32/POSIX OS threads (`spawn`/`chan`), and direct `extern "C"` FFI.
- **Zero-Dependency Production Stdlib & First Official Library (`bioaz`):**
  - `json` — RFC-8259 `json.parse` & `json.stringify`
  - `http` — Pure-`std` HTTP/1.1 `http.serve`, `http.serve_once`, `http.get`
  - `os` — `os.args`, `os.env`, `os.cwd`, `os.platform`, `os.exec`
  - `fs` — `fs.open` (buffered streaming `.read_line()`/`.close()`), `fs.read`, `fs.write`, `fs.exists`, `fs.list_dir`, `fs.mkdir`, `fs.remove`
  - `math` (`sqrt`, `pow`, `sin`, `cos`, `log`, `log2`, `log10`, `exp`, `abs`, `floor`, `ceil`, `min`, `max`), `time`, `ord`/`chr`/`bytes_to_str`, `gc()`, `heap_stats()`, plus rich `str`/`list`/`map` methods
  - **`bioaz` + 25 Official Libraries ([libs/README.md](libs/README.md)):** Full reusable ecosystem spanning bioinformatics (`bioaz` — with validated `Result !` clinical scoring), chemistry (`chemaz`), medical imaging (`medimg`), epidemiology (`epidemic`), DSP (`signalaz`), stats/ML/linalg (`statz`, `linalg`, `mlaz`, `numaz`, `randaz`), algorithms & data structures (`sortaz`, `dsaz`, `graphaz`, `textalg`), parsing/text (`csvaz`, `cfgaz`, `strx`, `pathaz`), hashing/codecs/BWT (`hashaz`, `codecaz`, `compressaz`), and date/finance/geo/CLI (`dateaz`, `finaz`, `geoaz`, `termaz`), plus the full-featured genomics CLI app **GeneScope** ([apps/genescope/](apps/genescope/)).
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

### Bioinformatics Gene-Decoding Benchmark (`bioaz` vs pure Python 3.13, Windows x86_64 MSVC `/O2 /arch:AVX2`)

See [examples/bioaz_genome_bench.az](examples/bioaz_genome_bench.az) vs [examples/bioaz_genome_bench.py](examples/bioaz_genome_bench.py) on a 1.5 Mbp synthetic FASTQ/genome workload (comparing against pure Python 3.13, not C-extension libraries like NumPy or `pysam`; identical decoded biological outputs verified across all stages):

| Stage | Python 3.13 | Astez Native AOT (`--release --native-cpu`) | Speedup |
| :--- | :---: | :---: | :---: |
| 1. Streaming FASTQ QC (10,000 reads, 1.5M bp + `with arena`) | 184.12 ms | **53.37 ms** | **3.5×** |
| 2. 6-Frame Genome ORF Decoding & Translation (120 kb, 378 ORFs) | 120.76 ms | **6.66 ms** | **18.1×** |
| 3. Canonical 2-Bit 21-mer Spectrum Counting (119,980 unique) | 49.40 ms | **7.67 ms** | **6.4×** |
| 4. 100× Smith-Waterman Alignment (3M DP cells) + SNP Ti/Tv | 376.61 ms | **13.79 ms** (4-thread `spawn`: **4.78 ms**) | **27.3×** (4-thread: **78.8×**) |
| **Total (Stages 1–4)** | **730.88 ms** | **81.49 ms** | **9.0×** |

---

## Installation & Quick Start

### Prerequisites
- **Rust toolchain** (`rustc` + `cargo`)
- **C11 compiler** (`gcc`, `clang`, or **Visual Studio MSVC `cl.exe`** — auto-detected on Windows; only required for `vyloz build` native AOT binaries)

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
vyloz run examples/ecosystem_25_libs_demo.az

# Compile to standalone native -O3 executables
vyloz build --release examples/native_systems.az -o native_systems
vyloz build --release examples/multi_module/main.az -o multi_module
vyloz build --release examples/concurrency.az -o concurrency_native
vyloz build --release examples/ecosystem_25_libs_demo.az -o eco25

# Test on Register VM or verify parity across BOTH Register VM and Native AOT
vyloz test examples/stdlib_test.az
vyloz test --both libs
vyloz test --both apps/genescope/tests/genescope_test.az
vyloz fmt --stdout examples/hello.az
vyloz check --perf examples/native_systems.az
vyloz disasm examples/bench_fib.az
vyloz emit-c examples/native_systems.az

# Scaffold a new project or reusable library
vyloz new my_app
vyloz new --lib my_lib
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

## Known Limitations & Safety Notes

- **HTTP / TLS:** Built-in `http` (`http.get`, `http.serve`, `http.serve_once`) uses pure-`std` HTTP/1.1 without native TLS/HTTPS. For encrypted endpoints or protected health information (PHI), place services behind a TLS reverse proxy (e.g., Caddy, Nginx, Envoy).
- **`json.stringify` Backend Support:** `json.stringify` is currently supported on the Register VM (`json.parse` + dynamic `any` maps/lists); calling `json.stringify` in Native AOT emits a compile-time error.
- **Clinical Disclaimer (`bioaz.clinical`):** Clinical formulas (`news2_score`, `egfr_ckd_epi_2021`, `qtc_bazett`, `bmi`, etc.) validate finite/physiological bounds via `Result !`, but are intended strictly for **research, education, and internal tooling** — not as certified Clinical Decision Support Software (CDSS) for direct patient care.

---

## Documentation & License

- **License:** MIT ([LICENSE](LICENSE))
- [GeneScope Full-Featured Genomics App (`apps/genescope/`)](apps/genescope/)
- [Language Specification (`docs/spec.md`)](docs/spec.md)
- [25 Official Libraries (`libs/README.md`)](libs/README.md)
- [Changelog (`CHANGELOG.md`)](CHANGELOG.md)
- [AI Coding Guide (`AGENTS.md`)](AGENTS.md)
- [Editor Extension Guide (`editors/vscode-astez/README.md`)](editors/vscode-astez/README.md)
- [Examples (`examples/`)](examples/)
