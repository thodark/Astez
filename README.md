# Astez (`.az`)

<p align="center">
  <img src="./logo.png" alt="Astez Logo" width="220" />
</p>

**Astez** là ngôn ngữ lập trình đa dụng & lập trình hệ thống với **khối lệnh `{}` rõ ràng nhưng cú pháp siêu gọn** (không dấu `;`, khai báo `:=`, hàm biểu thức `=`, lambda `u -> ...`, nội suy `$name` / `$(expr)`), kết hợp **chế độ chạy tức thì trên Register VM** với **biên dịch AOT ra file `.exe` độc lập đạt tốc độ cấp C/Rust `-O3`**.

## Tính năng cốt lõi (Production Complete)

- **Cú pháp `{}` siêu gọn:** Không dấu `;`, `x := 10` (bất biến mặc định), `mut x := 0`, `fn square(x) = x * x`, `u -> u.len > 2`, `|>`, `??`, `!`, `$name` / `$(expr)`, `type`/`on`, `enum`/`match`.
- **Hệ thống Module đa file (`import` / `from ... import`):** Hỗ trợ `import math_ops as m`, `from vec_ops import Vec2`, kiểm tra quyền truy cập `pub` (`E0151`), phát hiện vòng lặp import (`E0152`), hoạt động đồng nhất trên **Type Checker, Register VM, và Native AOT**.
- **Quản lý bộ nhớ Lai: `with arena` O(1) + Cycle-Safe Mark-Sweep GC:** Trong khối `with arena as a { ... }` mọi đối tượng được giải phóng tất định O(1) (0 pause, kiểm tra thoát phạm vi `E0311`); ngoài arena, **Mark-Sweep GC tự động** dọn sạch cả vòng tham chiếu (`a["next"] = b; b["next"] = a`) — không bao giờ rò rỉ bộ nhớ, gọi thủ công qua `gc()`.
- **Gradual Typing + Zero-Friction Ownership (`astez-types`):** Code dynamic chạy ngay không cần gõ kiểu; vùng có kiểu tĩnh kiểm tra chặt, phát hiện thiếu `mut self` (`E0312`) và chặn rò rỉ khỏi `with arena` (`E0311`) mà **không cần lifetime `'a`**.
- **Register Bytecode VM + NaN-boxing 64-bit (`astez-vm`):** `Value` đúng 8 byte (100% safe Rust), Global Slot Array `O(1)`, lệnh immediate `ADD_IMM`/`SUB_IMM`/`LE_IMM`, REPL tương tác.
- **Native AOT Compiler + C FFI (`astez-codegen`):** `vyloz build --release` sinh file `.exe` độc lập ~60 KB chạy `-O3` hỗ trợ **unboxed structs, bump-pointer Arena, `List` động, `Result !`, `??`, `|>`, đa luồng OS thật (`spawn`/`chan` Win32/POSIX), và gọi trực tiếp `extern "C"`**.
- **Production Stdlib (Zero External Crates):**
  - `json`: `json.parse`, `json.stringify` (RFC-8259)
  - `http`: `http.serve`, `http.serve_once`, `http.get` (HTTP/1.1 thuần Rust `std`)
  - `os`: `os.args`, `os.env`, `os.cwd`, `os.platform`, `os.exec`
  - `fs`: `fs.read`, `fs.write`, `fs.exists`, `fs.list_dir`, `fs.mkdir`, `fs.remove`
  - `math`, `time`, `gc()`, `heap_stats()`, phương thức chuỗi/list/map mở rộng (`replace`, `starts_with`, `ends_with`, `reverse`, `contains`, `slice`, `values`, `remove`)
- **Structured Concurrency không dính `async`/`await`:** `spawn(() -> { ... })`, `chan()`, `.send()`, `.recv()`, `.join()` chạy đa luồng OS thật, an toàn data-race theo thiết kế.
- **Hệ sinh thái IDE & DX đầy đủ:** `vyloz fmt`, `vyloz test`, `vyloz new` (`az.toml`), Language Server `vyloz lsp` (diagnostics thời gian thực, **autocomplete + gợi ý method module**, **go-to-definition**, **symbol hover**, **formatting**, **rename**) và VS Code Extension có sẵn nút Run/Test/Build/Format tại [editors/vscode-astez](editors/vscode-astez/).

## Kiến trúc Workspace (10 Crates — Pure Rust `std`, Zero External Dependencies, `unsafe_code = "forbid"`)

| Crate | Vai trò |
| :--- | :--- |
| `astez-diagnostics` | `Span`, `SourceMap` UTF-8/CRLF và hiển thị lỗi có màu sắc |
| `astez-ast` | AST, bộ in cây AST và trình định dạng chuẩn `format_source` (`vyloz fmt`) |
| `astez-lexer` | Tokenizer cho `{}`, `:=`, `//`/`/* */`, nội suy `$name` / `$(expr)` |
| `astez-parser` | Recursive Descent + Pratt Parser, error recovery & Multi-File Module Loader (`load_project`) |
| `astez-types` | Gradual Type Checker, Ownership / Arena-escape verifier, `--strict` & `--perf` |
| `astez-bytecode` | Tập lệnh thanh ghi 32-bit, Global Slot Table, Compiler & Disassembler |
| `astez-vm` | Register VM NaN-boxing 64-bit, Arena + Cycle-Safe GC, `json`/`http`/`os`/`fs`, `spawn`/`chan` |
| `astez-codegen` | Native AOT C11/GCC Backend (`-O3`), Lists, `Result !`, `|>`, Win32/POSIX `spawn`/`chan`, C FFI |
| `astez-lsp` | Language Server Protocol (diagnostics, completion, definition, hover, formatting, rename) |
| `astez-cli` | Công cụ dòng lệnh `vyloz` thống nhất mọi tính năng |

## Các lệnh chính (`vyloz`)

```powershell
# Tạo dự án mới với az.toml
vyloz new myapp

# Chạy trên Register VM (hỗ trợ cả dự án nhiều file, HTTP/JSON, đa luồng)
vyloz run examples/hello.az
vyloz run examples/multi_module/main.az
vyloz run examples/web_and_json.az
vyloz repl

# Biên dịch AOT ra file .exe độc lập tốc độ C/Rust (-O3)
vyloz build --release examples/native_systems.az -o native_systems.exe
vyloz build --release examples/multi_module/main.az -o multi_module.exe
vyloz build --release examples/concurrency.az -o concurrency_native.exe

# Chạy test tích hợp, format code, kiểm toán native-readiness
vyloz test examples/stdlib_test.az
vyloz fmt --stdout examples/hello.az
vyloz check --perf examples/native_systems.az

# Soi bytecode hoặc mã C11 sinh ra
vyloz disasm examples/bench_fib.az
vyloz emit-c examples/native_systems.az
```

Xem đặc tả cú pháp đầy đủ tại [docs/spec.md](docs/spec.md) và hướng dẫn cài VS Code Extension tại [editors/vscode-astez/README.md](editors/vscode-astez/README.md).
