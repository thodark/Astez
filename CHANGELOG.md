# Changelog

All notable changes to **Astez (`.az`)** and the **`vyloz`** toolchain are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [0.1.1] - 2026-11-29

Bug fixes, stdlib compatibility aliases, and developer-experience improvements discovered while building real-world multi-module Windows applications (`GhostMonitor`, 17 `.az` modules / 95 functions). **100% backward compatible with `0.1.0`.**

### Added
- **Stdlib Compatibility Aliases & Math Functions (`astez-vm`, `astez-codegen`):**
  - `time.now_ms()` as an alias for `time.ms()` (both VM and Native AOT).
  - `fs.read()` / `fs.write()` as aliases for `fs.read_text()` / `fs.write_text()`.
  - `math.PI`, `math.E`, `math.pow(x, y)`, `math.sin(x)`, and `math.cos(x)` in both VM and Native AOT.
  - `os.exec()` result map now exposes both `"code"` and `"status"` keys with the exit code.
- **Native AOT Unsigned Integer Types & Windows Calling Conventions (`astez-codegen`):**
  - Distinct C11 mappings for `u32` (`uint32_t`), `u64` (`uint64_t`), and `usize` (`size_t`) with matching `printf` specifiers.
  - Support for `extern "system"` / `extern "stdcall"` (`WINAPI` on Windows) and `extern "win32"` / `extern "windows"`.
- **Cross-Thread Struct Transfer (`astez-vm`):**
  - Struct `Instance` values can now be sent directly over `chan()` and returned from `spawn()` / `.join()` while preserving their live `TypeDef` and `on` methods.
- **Project-Aware Test Imports & Recursive Test Discovery (`astez-parser`, `astez-cli`):**
  - `import` statements inside `tests/` automatically fall back to `<project_root>/src/` when an `az.toml` manifest is present.
  - `vyloz test` recursively discovers `*_test.az` files across both `tests/` and `src/`.
- **Nested Quotes in String Interpolation (`astez-lexer`):**
  - Supports both unescaped (`"val=$(m["k"])"`) and escaped (`"val=$(m[\"k\"])"`) string literals inside `$(...)`.

### Fixed
- **VM `spawn()` Module Struct & Enum Constructors:** Snapshotting global slots into child OS threads now transfers `TypeDef` descriptors (including mangled module types `__mod_*__Type`, default field values, and `on` methods) and `Enum` constructors instead of dropping them as uninitialized.
- **Silent Detached Thread Errors:** Unhandled runtime errors inside `spawn()` now report immediately to `stderr` (`[astez spawn error] ...`) rather than failing silently and causing `chan.recv()` deadlocks.
- **Lexer `E0103` in Multi-Line `spawn(() -> { ... })` Lambdas:** Map literals (`#{ ... }`) now push `Delim::Brace` onto the lexer's delimiter stack so their closing `}` never pops the enclosing lambda's brace context and suppresses subsequent newlines.
- **Type Checker `Map` / `List` Unification (`E0301` / `E0303`):** Bare `Map` / `Dict` annotations now resolve to `Map<any, any>` (matching bare `List` → `List<any>`), and `Ty::is_compatible_with` checks `Map<K, V>` compatibility element-wise.
- **Windows UTF-8 BOM (`\uFEFF`) Handling (`E0001`):** Lexer and `az.toml` manifest loader transparently skip leading UTF-8 BOMs while preserving exact byte offsets in `SourceMap`.
- **Native AOT `<windows.h>` Prototype Conflicts:** Common Win32 APIs declared via `extern "C"` (e.g., `GetTickCount64`, `GetCurrentProcessId`) no longer emit conflicting C prototypes against `<windows.h>`, and `extern` call results are cleanly cast to their declared return type.

### Changed
- Synchronized `AGENTS.md`, `vyloz ai-prompt`, `docs/spec.md`, and `astez-lsp` stdlib completions with all runtime names and aliases.
- Expanded regression test suite to **52 passing tests** (48 Rust unit/integration tests + 4 `vyloz test` specs).

---

## [0.1.0] - 2026-11-28

Initial public release of the **Astez (`.az`)** programming language and **`vyloz`** toolchain — implemented in 10 pure safe Rust `std` crates (`unsafe_code = "forbid"`, zero external crate dependencies).

### Added
- **Language Frontend (`astez-diagnostics`, `astez-ast`, `astez-lexer`, `astez-parser`):**
  - Compact curly-brace `{}` syntax with newline-terminated statements (optional `;`), `:=` immutable-by-default bindings, `mut`, single-expression `fn f(x) = ...`, arrow lambdas `u -> ...`, `|>`, `??`, postfix `!` try operator, `$var`/`$(expr)` string interpolation, `type`/`on`, `enum`/`match` with guards, and nestable `/* ... */` comments.
  - Multi-file module system (`import`, `from ... import`, `as`, `pub` visibility `E0151`, circular import detection `E0152`).
  - Canonical source formatter (`vyloz fmt`) and Rust-style colored diagnostics.
- **Gradual Type & Ownership Checker (`astez-types`):**
  - Gradual typing (`any` + static types), `mut self` enforcement (`E0312`), compile-time `with arena` escape prevention (`E0311`), non-exhaustive `match` warnings (`W0301`), `--strict`, and `--perf` native-readiness audit.
- **Register Bytecode VM & Runtime (`astez-bytecode`, `astez-vm`):**
  - 32-bit fixed-width register ISA with O(1) global slot table and immediate opcodes (`ADD_IMM`, `SUB_IMM`, `LE_IMM`).
  - 64-bit NaN-boxed `Value` (8 bytes, 100% safe Rust).
  - Hybrid memory management: deterministic O(1) `with arena` bump regions + automatic cycle-safe Mark-Sweep GC (`gc()`).
  - Real multi-core OS threads (`spawn` / `chan`) with zero shared mutable heap state.
  - Built-in stdlib: `json` (RFC-8259), `http` (pure-`std` HTTP/1.1 server & client), `os`, `fs`, `math`, `time`, and functional pipeline helpers (`filter`, `map`, `each`, `reduce`).
- **Native AOT Compiler (`astez-codegen`):**
  - Specialized C11/GCC `-O3` backend producing ~60–80 KB standalone executables with unboxed value structs, bump-pointer arenas, typed dynamic `List`s, stack `Result !`, `??`, `|>`, Win32/POSIX OS threads, and `extern "C"` FFI.
- **IDE, LSP & AI Tooling (`astez-lsp`, `astez-cli`, `editors/vscode-astez`):**
  - Unified `vyloz` CLI (`run`, `build`, `test`, `fmt`, `new`, `repl`, `lsp`, `check`, `emit-c`, `disasm`, `lex`, `ast`, `ai-prompt`).
  - Zero-dependency JSON-RPC Language Server (`vyloz lsp`: diagnostics, completion, go-to-definition, symbol hover, formatting, rename).
  - Pre-packaged VS Code / Antigravity IDE extension (`editors/astez-lang-0.1.0.vsix`) with TextMate grammar, `.az` file icons, and Run/Test/Build/Format commands.

[0.1.1]: https://github.com/thodark/Astez/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/thodark/Astez/releases/tag/v0.1.0
