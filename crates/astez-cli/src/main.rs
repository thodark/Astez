use std::env;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use astez_ast::{format_program, format_source};
use astez_bytecode::{compile_program, disassemble_module};
use astez_codegen::{build_native, default_output_path, emit_c, BuildOptions};
use astez_diagnostics::{render_all, SourceMap};
use astez_lexer::lex;
use astez_parser::{load_project, parse_source};
use astez_types::{check_program, CheckOptions};
use astez_vm::Vm;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const AI_PROMPT: &str = include_str!("ai_prompt.md");

fn main() -> ExitCode {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let mut no_color = env::var_os("NO_COLOR").is_some();
    let mut strict = false;
    let mut perf_audit = false;
    let mut release = false;
    let mut keep_c = false;
    let mut native_cpu = false;
    let mut is_lib = false;
    let mut fmt_check = false;
    let mut fmt_stdout = false;
    let mut output_override: Option<PathBuf> = None;
    let mut link_libs: Vec<String> = Vec::new();
    let mut lib_dirs: Vec<PathBuf> = Vec::new();
    let mut cc_override: Option<String> = None;
    let mut args = Vec::new();

    let mut i = 0;
    while i < raw_args.len() {
        match raw_args[i].as_str() {
            "--no-color" => no_color = true,
            "--strict" => strict = true,
            "--perf" => perf_audit = true,
            "--release" => release = true,
            "--keep-c" => keep_c = true,
            "--native-cpu" => native_cpu = true,
            "--lib" => is_lib = true,
            "--check" => fmt_check = true,
            "--stdout" => fmt_stdout = true,
            "-l" | "--link" => {
                if let Some(val) = raw_args.get(i + 1) {
                    link_libs.push(val.clone());
                    i += 1;
                } else {
                    eprintln!("error: missing library name after `-l`");
                    return ExitCode::FAILURE;
                }
            }
            "-L" | "--lib-dir" => {
                if let Some(val) = raw_args.get(i + 1) {
                    lib_dirs.push(PathBuf::from(val));
                    i += 1;
                } else {
                    eprintln!("error: missing directory path after `-L`");
                    return ExitCode::FAILURE;
                }
            }
            "--cc" => {
                if let Some(val) = raw_args.get(i + 1) {
                    cc_override = Some(val.clone());
                    i += 1;
                } else {
                    eprintln!("error: missing compiler path after `--cc`");
                    return ExitCode::FAILURE;
                }
            }
            "-o" | "--output" => {
                if let Some(val) = raw_args.get(i + 1) {
                    output_override = Some(PathBuf::from(val));
                    i += 1;
                } else {
                    eprintln!("error: missing path after `-o`");
                    return ExitCode::FAILURE;
                }
            }
            _ => args.push(raw_args[i].clone()),
        }
        i += 1;
    }

    let use_color = !no_color && std::io::stderr().is_terminal();

    if args.is_empty() {
        print_help();
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "-V" | "--version" | "version" => {
            println!(
                "astez (vyloz) {} (Register VM + Native AOT + Concurrency + LSP)",
                VERSION
            );
            ExitCode::SUCCESS
        }
        "-h" | "--help" | "help" => {
            print_help();
            ExitCode::SUCCESS
        }
        "repl" => cmd_repl(use_color),
        "ai-prompt" | "llms" => {
            print!("{}", AI_PROMPT);
            ExitCode::SUCCESS
        }
        "lsp" => match astez_lsp::run_stdio_server() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("lsp error: {}", e);
                ExitCode::FAILURE
            }
        },
        "new" => {
            let Some(name) = args.get(1) else {
                eprintln!("error: missing project name\nusage: vyloz new [--lib] <project_name>");
                return ExitCode::FAILURE;
            };
            cmd_new(name, is_lib)
        }
        "fmt" => {
            let Some(path) = args.get(1) else {
                eprintln!("error: missing input file\nusage: vyloz fmt [--check|--stdout] <file.az>");
                return ExitCode::FAILURE;
            };
            cmd_fmt(path, fmt_check, fmt_stdout, use_color)
        }
        "test" => cmd_test(args.get(1).map(|s| s.as_str()), use_color),
        "lex" => {
            let Some(path) = args.get(1) else {
                eprintln!("error: missing input file\nusage: vyloz lex <file.az>");
                return ExitCode::FAILURE;
            };
            cmd_lex(path, use_color)
        }
        "ast" => {
            let Some(path) = args.get(1) else {
                eprintln!("error: missing input file\nusage: vyloz ast <file.az>");
                return ExitCode::FAILURE;
            };
            cmd_ast(path, use_color)
        }
        "disasm" => {
            let Some(path) = args.get(1) else {
                eprintln!("error: missing input file\nusage: vyloz disasm <file.az>");
                return ExitCode::FAILURE;
            };
            cmd_disasm(path, use_color)
        }
        "emit-c" => {
            let Some(path) = args.get(1) else {
                eprintln!("error: missing input file\nusage: vyloz emit-c <file.az>");
                return ExitCode::FAILURE;
            };
            cmd_emit_c(path, use_color)
        }
        "build" => {
            let path = match args.get(1).cloned().or_else(manifest_entry) {
                Some(p) => p,
                None => {
                    eprintln!(
                        "error: missing input file (and no `az.toml` found)\nusage: vyloz build [--release] [-o out.exe] <file.az>"
                    );
                    return ExitCode::FAILURE;
                }
            };
            cmd_build(
                &path,
                release,
                keep_c,
                native_cpu,
                output_override,
                link_libs,
                lib_dirs,
                cc_override,
                use_color,
            )
        }
        "check" => {
            let path = match args.get(1).cloned().or_else(manifest_entry) {
                Some(p) => p,
                None => {
                    eprintln!(
                        "error: missing input file\nusage: vyloz check [--strict] [--perf] <file.az>"
                    );
                    return ExitCode::FAILURE;
                }
            };
            cmd_check(&path, CheckOptions { strict, perf_audit }, use_color)
        }
        "run" => {
            let path = match args.get(1).cloned().or_else(manifest_entry) {
                Some(p) => p,
                None => {
                    eprintln!(
                        "error: missing input file (and no `az.toml` found)\nusage: vyloz run <file.az>"
                    );
                    return ExitCode::FAILURE;
                }
            };
            cmd_run(&path, use_color)
        }
        other => {
            if other.ends_with(".az") {
                return cmd_run(other, use_color);
            }
            eprintln!("error: unknown command `{}`\n", other);
            print_help();
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    println!(
        "\
Astez ({version}) — The Astez (.az) Programming Language Toolchain (CLI: `vyloz`)

USAGE:
    vyloz <COMMAND> [OPTIONS] [FILE.az]
    vyloz <file.az>           Shorthand for `vyloz run <file.az>`

COMMANDS:
    run    [file.az]          Run on the Astez Register VM (uses az.toml entry if omitted)
    build  [file.az]          AOT-compile to a standalone native executable (.exe)
    test   [file.az | dir]    Discover and run all `test_*` functions
    fmt    <file.az>          Format an Astez source file canonically
    new    [--lib] <name>     Create a new Astez app or reusable library project
    repl                      Start the interactive Astez REPL
    ai-prompt                 Print compact Astez AI/LLM vibecoding spec (pipe to clipboard)
    lsp                       Start the Astez Language Server over stdio (JSON-RPC)
    check  [file.az]          Run parser, gradual type & ownership checker, and compiler
    emit-c <file.az>          Print the specialized native C11 IR for a file
    disasm <file.az>          Compile and print 32-bit register bytecode disassembly
    lex    <file.az>          Dump the token stream
    ast    <file.az>          Parse a file and print its formatted AST
    version                   Print toolchain version

OPTIONS:
    --release                 Enable full native optimization (`-O3` / `/O2`) in `vyloz build`
    --native-cpu              Enable host CPU vectorization (`-march=native` / `/arch:AVX2`)
    -l, --link <lib>          Link an external C library (e.g. `-l z -l hts`)
    -L, --lib-dir <dir>       Add a library search path for native linking
    --cc <compiler>           Override native C compiler (`gcc`, `clang`, `cl`)
    -o, --output <path>       Output path for `vyloz build`
    --keep-c                  Keep the generated `.c` file alongside the native binary
    --lib                     Scaffold a library (`src/mod.az`) in `vyloz new`
    --strict                  Warn on untyped function parameters/returns in `vyloz check`
    --perf                    Print native-specialization & ownership readiness report
    --check / --stdout        Check formatting or print formatted code in `vyloz fmt`
    --no-color                Disable ANSI colors in diagnostics",
        version = VERSION
    );
}

/// Reads `entry = "..."` from `az.toml` in the current directory if present.
fn manifest_entry() -> Option<String> {
    let raw = fs::read_to_string("az.toml").ok()?;
    let text = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("entry") {
            let rest = rest.trim_start();
            if let Some(val) = rest.strip_prefix('=') {
                let val = val.trim().trim_matches('"');
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

/// Parses `[native]` `libs = [...]` and `lib_dirs = [...]` from `az.toml` if present.
fn parse_manifest_native() -> (Vec<String>, Vec<PathBuf>) {
    let Ok(raw) = fs::read_to_string("az.toml") else {
        return (Vec::new(), Vec::new());
    };
    let text = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
    let mut in_native = false;
    let mut libs = Vec::new();
    let mut lib_dirs = Vec::new();
    for line in text.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_native = trimmed == "[native]";
            continue;
        }
        if !in_native {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if val.starts_with('[') && val.ends_with(']') {
                let inner = &val[1..val.len() - 1];
                let items: Vec<String> = inner
                    .split(',')
                    .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if key == "libs" {
                    libs.extend(items);
                } else if key == "lib_dirs" {
                    lib_dirs.extend(items.into_iter().map(PathBuf::from));
                }
            }
        }
    }
    (libs, lib_dirs)
}

fn cmd_new(name: &str, is_lib: bool) -> ExitCode {
    let root = Path::new(name);
    if root.exists() {
        eprintln!("error: directory `{}` already exists", name);
        return ExitCode::FAILURE;
    }
    let src_dir = root.join("src");
    let tests_dir = root.join("tests");
    if let Err(e) = fs::create_dir_all(&src_dir).and_then(|_| fs::create_dir_all(&tests_dir)) {
        eprintln!("error: failed to create project directories: {}", e);
        return ExitCode::FAILURE;
    }

    let pkg_name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(name);

    if is_lib {
        let manifest = format!(
            "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nkind = \"lib\"\nentry = \"src/mod.az\"\n",
            pkg_name
        );
        let mod_az = format!(
            "// {} — Astez library\n\npub fn version() -> str = \"0.1.0\"\n\npub fn hello(who: str) -> str = \"Hello $who from {}!\"\n",
            pkg_name, pkg_name
        );
        let test_az = format!(
            "// Run with: vyloz test\nfrom {} import version, hello\n\nfn test_{}_basic() {{\n    assert(version() == \"0.1.0\", \"version check\")\n    assert(hello(\"Astez\").contains(\"{}\"), \"hello check\")\n}}\n",
            pkg_name, pkg_name.replace('-', "_"), pkg_name
        );
        let readme = format!(
            "# {}\n\nReusable Astez library.\n\n```astez\nimport {}\nprint({}.hello(\"World\"))\n```\n",
            pkg_name, pkg_name, pkg_name
        );
        if let Err(e) = fs::write(root.join("az.toml"), manifest)
            .and_then(|_| fs::write(src_dir.join("mod.az"), mod_az))
            .and_then(|_| fs::write(tests_dir.join(format!("{}_test.az", pkg_name)), test_az))
            .and_then(|_| fs::write(root.join("README.md"), readme))
            .and_then(|_| fs::write(root.join("AGENTS.md"), AI_PROMPT))
        {
            eprintln!("error: failed to write library files: {}", e);
            return ExitCode::FAILURE;
        }
        println!("created Astez library `{}/` (entry: `src/mod.az`)", name);
        println!("  cd {} && vyloz test", name);
        return ExitCode::SUCCESS;
    }

    let manifest = format!(
        "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nentry = \"src/main.az\"\n",
        pkg_name
    );
    let main_az = format!(
        "// {} — Astez project\n\nfn greet(who: str) -> str = \"Hello $who from {}!\"\n\nprint(greet(\"Astez\"))\n",
        pkg_name, pkg_name
    );
    let test_az = "\
// Run with: vyloz test

fn add(a: i64, b: i64) -> i64 = a + b

fn test_add() {
    assert(add(2, 3) == 5, \"2 + 3 should equal 5\")
}
";

    if let Err(e) = fs::write(root.join("az.toml"), manifest)
        .and_then(|_| fs::write(src_dir.join("main.az"), main_az))
        .and_then(|_| fs::write(tests_dir.join("basic_test.az"), test_az))
        .and_then(|_| fs::write(root.join("AGENTS.md"), AI_PROMPT))
    {
        eprintln!("error: failed to write project files: {}", e);
        return ExitCode::FAILURE;
    }

    println!("created Astez project `{}/` (with AGENTS.md for AI vibecoding)", name);
    println!("  cd {} && vyloz run", name);
    println!("  cd {} && vyloz test", name);
    println!("  cd {} && vyloz build --release", name);
    ExitCode::SUCCESS
}

fn cmd_fmt(path: &str, check_only: bool, to_stdout: bool, use_color: bool) -> ExitCode {
    let Ok((sm, fid, source)) = load_file(path) else {
        return ExitCode::FAILURE;
    };
    let parsed = parse_source(&source, fid);
    if !parsed.diagnostics.is_empty() {
        eprintln!("{}", render_all(&parsed.diagnostics, &sm, use_color));
        return ExitCode::FAILURE;
    }
    let formatted = format_source(&parsed.program);
    if to_stdout {
        print!("{}", formatted);
        return ExitCode::SUCCESS;
    }
    if check_only {
        if formatted != source {
            eprintln!("fmt check failed: `{}` is not formatted", path);
            return ExitCode::FAILURE;
        }
        println!("fmt ok: `{}`", path);
        return ExitCode::SUCCESS;
    }
    if let Err(e) = fs::write(path, formatted) {
        eprintln!("error: failed to write `{}`: {}", path, e);
        return ExitCode::FAILURE;
    }
    println!("formatted `{}`", path);
    ExitCode::SUCCESS
}

fn discover_test_files(target: Option<&str>) -> Vec<PathBuf> {
    if let Some(t) = target {
        let p = PathBuf::from(t);
        if p.is_file() {
            return vec![p];
        }
        if p.is_dir() {
            return collect_test_az_in_dir(&p);
        }
    }
    let mut files = Vec::new();
    let tests_dir = Path::new("tests");
    if tests_dir.is_dir() {
        files.extend(collect_test_az_in_dir(tests_dir));
    }
    let src_dir = Path::new("src");
    if src_dir.is_dir() {
        files.extend(collect_test_az_in_dir(src_dir));
    }
    let examples_dir = Path::new("examples");
    if files.is_empty() && examples_dir.is_dir() {
        files.extend(collect_test_az_in_dir(examples_dir));
    }
    files.sort();
    files.dedup();
    files
}

fn collect_test_az_in_dir(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_test_az_recursive(dir, &mut out);
    out.sort();
    out
}

fn collect_test_az_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if !matches!(name, "target" | ".git" | "node_modules") {
                        collect_test_az_recursive(&p, out);
                    }
                }
            } else if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if name.ends_with("_test.az") {
                        out.push(p);
                    }
                }
            }
        }
    }
}

fn cmd_test(target: Option<&str>, use_color: bool) -> ExitCode {
    let files = discover_test_files(target);
    if files.is_empty() {
        eprintln!("no test files found (name test files `*_test.az` or pass `<file.az>`)");
        return ExitCode::FAILURE;
    }

    let mut total_passed = 0usize;
    let mut total_failed = 0usize;

    for path in files {
        let path_str = path.to_string_lossy().into_owned();
        let Ok((sm, program, _)) = load_linked(&path_str, use_color) else {
            total_failed += 1;
            continue;
        };
        let type_out = check_program(&program, CheckOptions::default());
        if type_out.has_errors() {
            eprintln!("{}", render_all(&type_out.diagnostics, &sm, use_color));
            total_failed += 1;
            continue;
        }
        let compiled = compile_program(&program);
        if !compiled.diagnostics.is_empty() {
            eprintln!("{}", render_all(&compiled.diagnostics, &sm, use_color));
            total_failed += 1;
            continue;
        }

        let mut vm = Vm::new();
        if let Err(err) = vm.run_module(compiled.module) {
            eprintln!("failed loading `{}`:\n{}", path_str, err);
            total_failed += 1;
            continue;
        }

        let tests = vm.list_test_functions();
        println!("running {} test(s) in `{}`", tests.len(), path_str);
        for (tname, func_val) in tests {
            match vm.call_value(func_val, &[]) {
                Ok(_) => {
                    println!("  test {} ... ok", tname);
                    total_passed += 1;
                }
                Err(err) => {
                    println!("  test {} ... FAILED", tname);
                    eprintln!("    {}", err.message);
                    total_failed += 1;
                }
            }
        }
    }

    let status = if total_failed == 0 { "ok" } else { "FAILED" };
    println!(
        "\ntest result: {}. {} passed; {} failed",
        status, total_passed, total_failed
    );
    if total_failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn load_linked(path: &str, use_color: bool) -> Result<(SourceMap, astez_ast::Program, usize), ExitCode> {
    let mut sm = SourceMap::new();
    let loaded = load_project(Path::new(path), &mut sm);
    if !loaded.diagnostics.is_empty() {
        eprintln!("{}", render_all(&loaded.diagnostics, &sm, use_color));
        return Err(ExitCode::FAILURE);
    }
    let module_count = loaded.loaded_files.len();
    Ok((sm, loaded.program, module_count))
}

fn load_file(path: &str) -> Result<(SourceMap, astez_diagnostics::FileId, String), ExitCode> {
    let source = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: could not read `{}`: {}", path, err);
            return Err(ExitCode::FAILURE);
        }
    };
    let mut sm = SourceMap::new();
    let fid = sm.add_file(path, source.clone());
    Ok((sm, fid, source))
}

fn cmd_lex(path: &str, use_color: bool) -> ExitCode {
    let Ok((sm, fid, source)) = load_file(path) else {
        return ExitCode::FAILURE;
    };
    let out = lex(&source, fid);
    let file = sm.get(fid).unwrap();

    for tok in &out.tokens {
        let (line, col) = file.line_col(tok.span.start);
        println!("{:>4}:{:<3}  {}", line, col, tok.kind);
    }

    if !out.diagnostics.is_empty() {
        eprintln!("\n{}", render_all(&out.diagnostics, &sm, use_color));
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn cmd_ast(path: &str, use_color: bool) -> ExitCode {
    let Ok((sm, fid, source)) = load_file(path) else {
        return ExitCode::FAILURE;
    };
    let out = parse_source(&source, fid);

    if !out.diagnostics.is_empty() {
        eprintln!("{}", render_all(&out.diagnostics, &sm, use_color));
        return ExitCode::FAILURE;
    }

    print!("{}", format_program(&out.program));
    ExitCode::SUCCESS
}

fn cmd_emit_c(path: &str, use_color: bool) -> ExitCode {
    let Ok((sm, program, _)) = load_linked(path, use_color) else {
        return ExitCode::FAILURE;
    };
    let type_out = check_program(&program, CheckOptions::default());
    if type_out.has_errors() {
        eprintln!("{}", render_all(&type_out.diagnostics, &sm, use_color));
        return ExitCode::FAILURE;
    }
    let emitted = emit_c(&program);
    if !emitted.diagnostics.is_empty() {
        eprintln!("{}", render_all(&emitted.diagnostics, &sm, use_color));
        return ExitCode::FAILURE;
    }
    print!("{}", emitted.c_source);
    ExitCode::SUCCESS
}

#[allow(clippy::too_many_arguments)]
fn cmd_build(
    path: &str,
    release: bool,
    keep_c: bool,
    native_cpu: bool,
    output_override: Option<PathBuf>,
    mut link_libs: Vec<String>,
    mut lib_dirs: Vec<PathBuf>,
    cc_override: Option<String>,
    use_color: bool,
) -> ExitCode {
    let Ok((sm, program, module_count)) = load_linked(path, use_color) else {
        return ExitCode::FAILURE;
    };
    let type_out = check_program(&program, CheckOptions::default());
    if type_out.has_errors() {
        eprintln!("{}", render_all(&type_out.diagnostics, &sm, use_color));
        return ExitCode::FAILURE;
    }

    let (manifest_libs, manifest_dirs) = parse_manifest_native();
    link_libs.extend(manifest_libs);
    lib_dirs.extend(manifest_dirs);

    let output_path = output_override.unwrap_or_else(|| default_output_path(Path::new(path)));
    let opts = BuildOptions {
        output_path,
        release,
        keep_c,
        link_libs,
        lib_dirs,
        cc_override,
        native_cpu,
    };

    match build_native(&program, &opts) {
        Ok(res) => {
            if !res.diagnostics.is_empty() {
                eprintln!("{}", render_all(&res.diagnostics, &sm, use_color));
                return ExitCode::FAILURE;
            }
            let size_kb = fs::metadata(&res.binary_path)
                .map(|m| m.len() as f64 / 1024.0)
                .unwrap_or(0.0);
            let mode = if release { "release (-O3)" } else { "dev (-O1)" };
            let mod_note = if module_count > 1 {
                format!(", {} modules", module_count)
            } else {
                String::new()
            };
            println!(
                "built native binary `{}` ({:.1} KB, {}{})",
                res.binary_path.display(),
                size_kb,
                mode,
                mod_note
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("build error: {}", err);
            ExitCode::FAILURE
        }
    }
}

fn cmd_check(path: &str, opts: CheckOptions, use_color: bool) -> ExitCode {
    let Ok((sm, program, module_count)) = load_linked(path, use_color) else {
        eprintln!("check failed: parse/module error(s) in `{}`", path);
        return ExitCode::FAILURE;
    };

    let type_out = check_program(&program, opts);
    if !type_out.diagnostics.is_empty() {
        eprintln!("{}", render_all(&type_out.diagnostics, &sm, use_color));
    }
    if type_out.has_errors() {
        eprintln!("check failed: type/ownership error(s) in `{}`", path);
        return ExitCode::FAILURE;
    }

    let compiled = compile_program(&program);
    if !compiled.diagnostics.is_empty() {
        eprintln!("{}", render_all(&compiled.diagnostics, &sm, use_color));
        eprintln!(
            "check failed: {} compile diagnostic(s) in `{}`",
            compiled.diagnostics.len(),
            path
        );
        return ExitCode::FAILURE;
    }

    let mod_note = if module_count > 1 {
        format!(", {} module(s)", module_count)
    } else {
        String::new()
    };
    println!(
        "ok: `{}` ({} item(s), {} fn(s), {} RC-elided binding(s){})",
        path,
        program.items.len(),
        compiled.module.protos.len(),
        type_out.static_owned_bindings,
        mod_note
    );

    if opts.perf_audit {
        println!("\n=== Native Specialization & Ownership Audit ===");
        for info in &type_out.perf_report {
            if info.is_native_ready {
                println!("  [NATIVE-READY] fn {}", info.name);
            } else {
                println!(
                    "  [DYNAMIC]      fn {} ({})",
                    info.name,
                    info.dynamic_reasons.join("; ")
                );
            }
        }
        println!(
            "  Ownership: {} statically owned (0 RC overhead), {} closure/shared",
            type_out.static_owned_bindings, type_out.shared_bindings
        );
    }

    ExitCode::SUCCESS
}

fn cmd_disasm(path: &str, use_color: bool) -> ExitCode {
    let Ok((sm, program, _)) = load_linked(path, use_color) else {
        return ExitCode::FAILURE;
    };
    let compiled = compile_program(&program);
    if !compiled.diagnostics.is_empty() {
        eprintln!("{}", render_all(&compiled.diagnostics, &sm, use_color));
        return ExitCode::FAILURE;
    }
    print!("{}", disassemble_module(&compiled.module));
    ExitCode::SUCCESS
}

fn cmd_run(path: &str, use_color: bool) -> ExitCode {
    let Ok((sm, program, _)) = load_linked(path, use_color) else {
        return ExitCode::FAILURE;
    };
    let type_out = check_program(&program, CheckOptions::default());
    if type_out.has_errors() {
        eprintln!("{}", render_all(&type_out.diagnostics, &sm, use_color));
        return ExitCode::FAILURE;
    }
    let compiled = compile_program(&program);
    if !compiled.diagnostics.is_empty() {
        eprintln!("{}", render_all(&compiled.diagnostics, &sm, use_color));
        return ExitCode::FAILURE;
    }

    let mut vm = Vm::new();
    match vm.run_module(compiled.module) {
        Ok(_) => ExitCode::SUCCESS,
        Err(err) => {
            eprint!("{}", err);
            ExitCode::FAILURE
        }
    }
}

fn brace_balance(text: &str) -> isize {
    let mut depth = 0isize;
    let mut in_str = false;
    let mut escaped = false;
    for ch in text.chars() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            _ => {}
        }
    }
    depth
}

fn cmd_repl(use_color: bool) -> ExitCode {
    println!(
        "Astez {} REPL — type `:help` for commands, `:quit` or Ctrl+C to exit",
        VERSION
    );
    let mut vm = Vm::new();
    let mut sm = SourceMap::new();
    let mut buffer = String::new();
    let mut line_num = 1usize;

    loop {
        let prompt = if buffer.is_empty() { "vyloz> " } else { "..> " };
        print!("{}", prompt);
        let _ = io::stdout().flush();

        let mut line = String::new();
        match io::stdin().read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                eprintln!("error reading stdin: {}", e);
                return ExitCode::FAILURE;
            }
        }

        let trimmed = line.trim();
        if buffer.is_empty() {
            match trimmed {
                "" => continue,
                ":quit" | ":exit" | ":q" => break,
                ":help" | ":h" => {
                    println!("REPL commands:");
                    println!("  :help   Show this help");
                    println!("  :quit   Exit the REPL");
                    println!("Tip: multi-line `{{ ... }}` blocks continue automatically on `..>`");
                    continue;
                }
                _ => {}
            }
        }

        buffer.push_str(&line);
        if brace_balance(&buffer) > 0 {
            continue;
        }

        let chunk_name = format!("<repl:{}>", line_num);
        line_num += 1;
        let fid = sm.add_file(chunk_name, buffer.clone());
        let parsed = parse_source(&buffer, fid);
        buffer.clear();

        if !parsed.diagnostics.is_empty() {
            eprintln!("{}", render_all(&parsed.diagnostics, &sm, use_color));
            continue;
        }
        let compiled = compile_program(&parsed.program);
        if !compiled.diagnostics.is_empty() {
            eprintln!("{}", render_all(&compiled.diagnostics, &sm, use_color));
            continue;
        }

        match vm.run_module(compiled.module) {
            Ok(val) if !val.is_nil() => {
                println!("=> {}", vm.heap.format_repr(val));
            }
            Ok(_) => {}
            Err(err) => {
                eprint!("{}", err);
            }
        }
    }

    ExitCode::SUCCESS
}
