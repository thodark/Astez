# AGENTS.md — Astez (`.az`) Language Guide for AI Assistants

When editing or creating `.az` files in this repository, follow the **Astez** language specification below and ALWAYS verify your changes with `vyloz check` / `vyloz run` / `vyloz test`.

- **CLI binary:** `vyloz` (`vyloz run`, `vyloz build --release`, `vyloz test [--aot|--both]`, `vyloz check`, `vyloz fmt`, `vyloz ai-prompt`)
- **Syntax essentials:**
  - Curly braces `{}` blocks, **no semicolons** (newline-terminated).
  - Bindings: `x := 10` (immutable), `mut x := 0` (mutable), optional static types `x: i64 := 10`.
  - Functions: `fn add(a: i64, b: i64) -> i64 = a + b` or `fn f(x) { ... }` (implicit last-expr return). Top-level `fn main()` auto-runs once across both VM and AOT if not called at top level.
  - Math & Integers: Use `div` for floor integer division (`//` is strictly a line comment). Full `u64` literals up to `18446744073709551615` (`u64::MAX`) are supported.
  - Lambdas: `u -> u.len > 2`, `(a, b) -> { ... }` (`=>` is only for `match` arms).
  - Types & Methods: `type Vec3 { x: f64, y: f64 }` and `on Vec3 { fn dot(self, o: Vec3) -> f64 = ... }`; mutating methods MUST take `mut self`.
  - Enums & Match: `enum Shape { Circle(f64), Rect(f64, f64) }` + `match s { Shape.Circle(r) => ... }`.
  - Maps: `#{}` (empty map) or `#{"k": v}` (to avoid ambiguity with `{}` blocks).
  - Strings: `"Hello $name, sum=$(a + b), val=$(m["k"])"` (supports nested `"..."` and `\"...\"` inside `$(...)`).
  - Errors & Optionals: `Ok(v)` / `Err(e)`, postfix `!` unwraps `Ok` or early-returns `Err`; `??` coalesces `nil`.
  - Logic: `and`, `or`, `not` (not `&&`/`||`/`!`).
  - Modules & Libraries: `import foo as f`, `from bar import Baz`, `pub` exports (`tests/` resolves from `src/`, and reusable libraries resolve from `libs/<pkg>/` or `az.toml` `[dependencies]`; scaffold with `vyloz new --lib <name>`). Includes `bioaz` (`bioaz.seq`, `bioaz.fastq`, `bioaz.kmer`, `bioaz.align`, `bioaz.clinical`, where `bioaz.clinical` validates inputs and returns `f64 ! str` / `i64 ! str`).
  - Memory & Concurrency: `with arena as a { ... }` (O(1) deterministic arena), `gc()` (cycle-safe mark-sweep), `spawn(() -> { ... })`, `chan()` (`.send`, `.recv`, `.join`).
  - Stdlib: `ord`, `chr`, `bytes_to_str`, `str.byte_at`/`.slice`/`.byte_len`, `list.clear`, `map.get`, `json` (`parse`, `stringify`), `http` (`get`, `serve`, `serve_once`), `os` (`args`, `env`, `cwd`, `platform`, `exec` -> `#{"code", "status", "stdout", "stderr"}`), `fs` (`open` -> `.read_line()`/`.close()`, `read_text`/`read`, `write_text`/`write`, `exists`, `list_dir`, `mkdir`, `remove`), `math` (`pi`/`PI`, `e`/`E`, `sqrt`, `abs`, `pow`, `sin`, `cos`, `log`, `log2`, `log10`, `exp`, `floor`, `ceil`, `min`, `max`), `time` (`now`, `ms`/`now_ms`, `sleep`).
- Run `vyloz ai-prompt` for the full reference sheet.
