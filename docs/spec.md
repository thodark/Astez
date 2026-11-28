# Đặc Tả Ngôn Ngữ Lập Trình Astez — v0.1 (Compact Brace Syntax)

Tài liệu này định nghĩa đặc tả từ vựng (Lexical) và cú pháp (Syntactic) chính thức của **Astez (`.az`)** — kết hợp **khối lệnh `{}` rõ ràng**, **không dấu chấm phẩy `;`**, **khai báo ngắn `:=`**, **hàm biểu thức `=`** và **lambda `u -> ...`**.

---

## 1. Quy tắc Từ vựng (Lexical Structure)

### 1.1 Mã hóa & Comment
- File nguồn có đuôi `.az`, mã hóa UTF-8.
- Comment dòng: `// ...`
- Comment khối (hỗ trợ lồng nhau): `/* ... */`

### 1.2 Không bắt buộc dấu chấm phẩy (`;`)
- Ký tự xuống dòng (`NEWLINE`) tự động kết thúc câu lệnh ở cấp ngoài và bên trong khối `{ ... }`.
- Xuống dòng được bỏ qua tự động bên trong `(...)`, `[...]`, và trước các toán tử nối tiếp như `|>`, `.`, `?.`.
- Dấu `;` vẫn được phép dùng khi muốn gộp nhiều lệnh ngắn trên cùng một dòng (`a := 1; b := 2`).

### 1.3 Từ khóa (Keywords)
```text
fn       mut      type     enum     trait    on       for
if       elif     else     while    in       match    return
break    continue import   from     as       pub      with
extern   unsafe   and      or       not      true     false
nil      self     weak     move
```

### 1.4 Literals & Nội suy chuỗi (`$`)
- **Số nguyên (`Int`):** `42`, `1_000_000`, `0xff_00`, `0b1010_0101`, `0o755`.
- **Số thực (`Float`):** `3.14`, `1e-5`, `2.5e+10` (phân biệt rõ với khoảng `0..10`).
- **Chuỗi & Nội suy `$`:**
  - Biến trực tiếp: `"Xin chào $name"`
  - Biểu thức bất kỳ: `"Tổng = $(a + b)"`
  - Dấu `$` đứng trước số hoặc khoảng trắng (`"$100"`) được giữ nguyên như ký tự thường; dùng `\$` để escape.
- **Ký tự (`Char`):** `'a'`, `'\n'`.
- **Map literal:** `{"a": 1, "b": 2}` hoặc `#{}` (map rỗng không nhầm với block rỗng `{}`).

---

## 2. Độ ưu tiên Toán tử (Thấp đến Cao)

| Mức | Toán tử | Tính kết hợp | Mô tả |
| :-: | :--- | :--- | :--- |
| 1 | `\|>` | Trái | Pipe (`users \|> filter(...)`) |
| 2 | `??` | Phải | Optional coalescing |
| 3 | `or` | Trái | Logic OR |
| 4 | `and` | Trái | Logic AND |
| 5 | `==` `!=` `<` `<=` `>` `>=` | Trái | So sánh |
| 6 | `..` `..=` | Không kết hợp | Khoảng nửa mở / đóng |
| 7 | `\|` | Trái | Bitwise OR |
| 8 | `^` | Trái | Bitwise XOR |
| 9 | `&` | Trái | Bitwise AND |
| 10 | `<<` `>>` | Trái | Dịch bit |
| 11 | `+` `-` | Trái | Cộng, trừ |
| 12 | `*` `/` `//` `%` | Trái | Nhân, chia, chia nguyên, chia dư |
| 13 | `**` | Phải | Lũy thừa |
| 14 | `-` `not` `~` | Tiền tố | Một ngôi |
| 15 | `f(...)` `.x` `?.x` `[i]` `!` | Hậu tố | Gọi hàm, trường, optional chain, chỉ mục, lan truyền lỗi (`Result`) |

---

## 3. Các cấu trúc đặc trưng siêu gọn của Astez

- **Khai báo biến:**
  - `x := 10` (bất biến mặc định)
  - `mut count := 0` (thay đổi được)
  - `port: u16 := 8080` (kiểu tĩnh tùy chọn)
  - `(a, b) := pair` (destructuring)
- **Hàm 1 dòng & Khối biểu thức:**
  - `fn square(x) = x * x`
  - Biểu thức cuối cùng trong `{ ... }` là giá trị trả về ngầm định (không cần lặp `return`).
- **Lambda cực gọn:**
  - 1 tham số: `u -> u.len > 2`
  - Nhiều tham số: `(a, b) -> a + b` hoặc `(a, b) -> { ... }`
- **Kiểu dữ liệu & Method (`type` / `on`):**
  - 1 dòng: `type Point { x: f64, y: f64 }`
  - Nhiều dòng:
    ```text
    type Vec3 {
        x: f64
        y: f64
        z: f64 = 0.0
    }
    on Vec3 {
        fn dot(self, other: Vec3) -> f64 =
            self.x * other.x + self.y * other.y + self.z * other.z
    }
    ```
- **Gradual Types:** `i64`, `f64`, `str`, `Vec<T>`, `[u8]`, `T?`, `Config ! IoError`, `fn(i64) -> i64`.

---

## 4. Hệ thống Module, Bộ nhớ & Thư viện chuẩn

### 4.1 Module đa file (`import` / `from ... import`)
- `import math_ops` hoặc `import math_ops as m` — tải `./math_ops.az` (hoặc `./math_ops/mod.az`).
- `from vec_ops import Vec2` hoặc `from math_ops import cube as c`.
- Từ khóa `pub` đánh dấu ký hiệu được export; truy cập ký hiệu riêng tư báo lỗi `E0151`, import vòng tròn báo lỗi `E0152`.
- Liên kết tự động ở tầng AST nên dùng được đồng nhất cho **Type Checker, Register VM, và Native AOT**.

### 4.2 Quản lý bộ nhớ lai (Arena O(1) + Cycle-Safe GC)
- `with arena as a { ... }`: cấp phát bump-pointer tất định, giải phóng O(1) khi ra khỏi block; ngăn thoát con trỏ ra ngoài phạm vi ở lúc biên dịch (`E0311`).
- Đối tượng động ngoài arena được thu gom tự động bởi **Mark-Sweep GC chống vòng tham chiếu** (hoặc gọi chủ động qua `gc()`).

### 4.3 Thư viện chuẩn tích hợp
- **`json`:** `json.parse(text) -> any ! str`, `json.stringify(val) -> str`
- **`http`:** `http.get(url) -> Map ! str`, `http.serve(addr, handler)`, `http.serve_once(addr, handler)`
- **`os`:** `os.args()`, `os.env(key)`, `os.cwd()`, `os.platform()`, `os.exec(cmd, args?)`
- **`fs`:** `fs.read`, `fs.write`, `fs.exists`, `fs.list_dir`, `fs.mkdir`, `fs.remove`
- **Đa luồng:** `spawn(() -> { ... })`, `chan()`, `.send()`, `.recv()`, `.join()` (chạy được trên cả VM lẫn Native AOT Win32/POSIX).

