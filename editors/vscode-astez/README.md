# Astez (`.az`) Editor Extension for VS Code & Antigravity IDE

Syntax highlighting, custom `.az` file icons, bracket matching, formatting, and one-click `vyloz` commands (**Run**, **Test**, **Build Release**, **Format**) for the **Astez (`.az`)** programming language.

## Installation

### Option 1: Install from Pre-Built `.vsix` (Recommended)

**Antigravity IDE:**
```bash
antigravity-ide --install-extension editors/astez-lang-0.1.0.vsix --force
```

**VS Code:**
```bash
code --install-extension editors/astez-lang-0.1.0.vsix --force
```

Then reload the window (`Ctrl+Shift+P` → **Developer: Reload Window**).

### Option 2: Local Copy

Copy `editors/vscode-astez` into your editor's extensions directory:
- **Antigravity IDE:** `~/.antigravity-ide/extensions/astez.astez-lang-0.1.0`
- **VS Code:** `~/.vscode/extensions/astez.astez-lang-0.1.0`

## Features & Commands

- **Syntax Highlighting:** Full TextMate grammar for `.az` (`:=`, `fn`, `type`, `on`, `enum`, `match`, `with arena`, `$var`/`$(expr)` interpolation, `|>`, `??`, stdlib modules).
- **Custom File Icons:** Crisp Astez icon in File Explorer and Editor Tabs.
- **Editor Commands (`Ctrl+Shift+P`):**
  - `Astez: Run Current File (vyloz run)` (also available as the `▶` button in the editor toolbar)
  - `Astez: Run Tests (vyloz test)`
  - `Astez: Build Native Release Binary (vyloz build --release)`
  - `Astez: Format File (vyloz fmt)` + Document Formatter integration
- **Settings:** Configure `astez.executablePath` if `vyloz` is not on your `PATH`.

## Language Server (`vyloz lsp`)

Astez ships with a zero-dependency JSON-RPC Language Server over stdio providing real-time diagnostics, autocomplete (including module member completions), go-to-definition, symbol hover, formatting, and rename:

```bash
vyloz lsp
```
