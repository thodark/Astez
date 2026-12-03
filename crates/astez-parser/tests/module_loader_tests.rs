use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use astez_diagnostics::SourceMap;
use astez_parser::load_project;

static SEQ: AtomicUsize = AtomicUsize::new(0);

fn temp_project_dir(label: &str) -> PathBuf {
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "astez_mod_test_{}_{}_{}",
        label,
        std::process::id(),
        id
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn loads_multi_file_imports_and_aliases() {
    let dir = temp_project_dir("ok");
    fs::write(
        dir.join("math_ops.az"),
        r#"
pub fn square(x: i64) -> i64 = x * x
pub fn cube(x: i64) -> i64 = x * x * x
"#,
    )
    .unwrap();
    fs::write(
        dir.join("main.az"),
        r#"
import math_ops as m
from math_ops import cube as c

a := m.square(5)
b := c(3)
print(a + b)
"#,
    )
    .unwrap();

    let mut sm = SourceMap::new();
    let loaded = load_project(&dir.join("main.az"), &mut sm);
    let _ = fs::remove_dir_all(&dir);

    assert!(
        loaded.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        loaded.diagnostics
    );
    assert_eq!(loaded.loaded_files.len(), 2);
}

#[test]
fn rejects_private_symbol_import() {
    let dir = temp_project_dir("priv");
    fs::write(
        dir.join("secret.az"),
        r#"
pub fn visible() -> i64 = 1
fn hidden() -> i64 = 2
"#,
    )
    .unwrap();
    fs::write(
        dir.join("main.az"),
        r#"
from secret import hidden
print(hidden())
"#,
    )
    .unwrap();

    let mut sm = SourceMap::new();
    let loaded = load_project(&dir.join("main.az"), &mut sm);
    let _ = fs::remove_dir_all(&dir);

    assert!(
        loaded
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("E0151")),
        "expected E0151 private symbol error, got: {:?}",
        loaded.diagnostics
    );
}

#[test]
fn detects_circular_imports() {
    let dir = temp_project_dir("cycle");
    fs::write(dir.join("a.az"), "import b\npub fn fa() -> i64 = 1\n").unwrap();
    fs::write(dir.join("b.az"), "import a\npub fn fb() -> i64 = 2\n").unwrap();

    let mut sm = SourceMap::new();
    let loaded = load_project(&dir.join("a.az"), &mut sm);
    let _ = fs::remove_dir_all(&dir);

    assert!(
        loaded
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("E0152")),
        "expected E0152 circular import error, got: {:?}",
        loaded.diagnostics
    );
}

#[test]
fn resolves_imports_from_project_src_dir_when_running_tests_in_tests_dir() {
    let dir = temp_project_dir("tests_import_src");
    fs::create_dir_all(dir.join("src").join("sensors")).unwrap();
    fs::create_dir_all(dir.join("tests")).unwrap();
    fs::write(
        dir.join("az.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nentry = \"src/main.az\"\n",
    )
    .unwrap();
    fs::write(
        dir.join("src").join("sensors").join("cpu.az"),
        "pub fn load() -> i64 = 75\n",
    )
    .unwrap();
    fs::write(
        dir.join("tests").join("cpu_test.az"),
        "import sensors.cpu as c\nfn test_cpu() { assert(c.load() == 75) }\n",
    )
    .unwrap();

    let mut sm = SourceMap::new();
    let loaded = load_project(&dir.join("tests").join("cpu_test.az"), &mut sm);
    let _ = fs::remove_dir_all(&dir);

    assert!(
        loaded.diagnostics.is_empty(),
        "tests/ should resolve imports against src/ via az.toml: {:?}",
        loaded.diagnostics
    );
    assert_eq!(loaded.loaded_files.len(), 2);
}

#[test]
fn resolves_libraries_from_libs_dir_and_manifest_dependencies() {
    let dir = temp_project_dir("pkg_deps");
    // 1. Package inside `libs/bio_demo/src/mod.az` and `libs/bio_demo/src/seq.az`
    fs::create_dir_all(dir.join("libs").join("bio_demo").join("src")).unwrap();
    fs::write(
        dir.join("libs").join("bio_demo").join("src").join("seq.az"),
        "pub fn gc() -> i64 = 50\n",
    )
    .unwrap();
    fs::write(
        dir.join("libs").join("bio_demo").join("src").join("mod.az"),
        "from bio_demo.seq import gc\npub fn version() -> str = \"0.1.0\"\n",
    )
    .unwrap();

    // 2. External dependency declared in `az.toml` `[dependencies]`
    fs::create_dir_all(dir.join("ext_pkg").join("src")).unwrap();
    fs::write(
        dir.join("ext_pkg").join("src").join("mod.az"),
        "pub fn answer() -> i64 = 42\n",
    )
    .unwrap();

    fs::create_dir_all(dir.join("app")).unwrap();
    fs::write(
        dir.join("app").join("az.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nentry = \"main.az\"\n\n[dependencies]\next = \"../ext_pkg\"\n",
    )
    .unwrap();
    fs::write(
        dir.join("app").join("main.az"),
        "import bio_demo\nfrom bio_demo.seq import gc\nfrom ext import answer\nprint(bio_demo.version())\nprint(gc() + answer())\n",
    )
    .unwrap();

    let mut sm = SourceMap::new();
    let loaded = load_project(&dir.join("app").join("main.az"), &mut sm);
    let _ = fs::remove_dir_all(&dir);

    assert!(
        loaded.diagnostics.is_empty(),
        "expected clean library/dependency resolution, got: {:?}",
        loaded.diagnostics
    );
    assert_eq!(loaded.loaded_files.len(), 4);
}
