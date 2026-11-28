# Astez (`.az`) VS Code Extension

Syntax highlighting, bracket matching, comment toggling, and file icon (`AZ`) for **Astez (`.az`)** files.

## Cài nhanh vào VS Code (Local)

```powershell
# Copy thư mục extension vào thư mục extensions của VS Code
Copy-Item -Recurse -Force ".\editors\vscode-astez" "$env:USERPROFILE\.vscode\extensions\astez-lang-0.1.0"
```

Sau đó mở lại VS Code (hoặc `Ctrl+Shift+P` → **Developer: Reload Window**) là toàn bộ file `.az` sẽ có màu cú pháp chuẩn và icon `AZ`!

## Chạy Astez Language Server (LSP)

Astez tích hợp sẵn Language Server JSON-RPC qua stdio:

```powershell
vyloz lsp
```
