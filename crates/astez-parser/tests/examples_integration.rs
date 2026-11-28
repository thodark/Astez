use std::fs;
use std::path::PathBuf;

use astez_ast::format_program;
use astez_diagnostics::{render_all, SourceMap};
use astez_parser::parse_source;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn parses_hello_example_cleanly() {
    let path = workspace_root().join("examples").join("hello.az");
    let src = fs::read_to_string(&path).expect("failed to read examples/hello.az");
    let mut sm = SourceMap::new();
    let fid = sm.add_file("examples/hello.az", src.clone());

    let out = parse_source(&src, fid);
    assert!(
        out.diagnostics.is_empty(),
        "unexpected diagnostics:\n{}",
        render_all(&out.diagnostics, &sm, false)
    );
    let tree = format_program(&out.program);
    assert!(tree.contains("FnDecl greet(name, times = <default>)"));
    assert!(tree.contains("FnDecl square(x)"));
    assert!(tree.contains("Lambda(u)"));
    assert!(tree.contains("Binary(|>)"));
}

#[test]
fn parses_systems_example_cleanly() {
    let path = workspace_root().join("examples").join("systems.az");
    let src = fs::read_to_string(&path).expect("failed to read examples/systems.az");
    let mut sm = SourceMap::new();
    let fid = sm.add_file("examples/systems.az", src.clone());

    let out = parse_source(&src, fid);
    assert!(
        out.diagnostics.is_empty(),
        "unexpected diagnostics:\n{}",
        render_all(&out.diagnostics, &sm, false)
    );
    let tree = format_program(&out.program);
    assert!(tree.contains("ExternFn \"C\" puts"));
    assert!(tree.contains("pub TypeDecl Vec3"));
    assert!(tree.contains("OnDecl Vec3"));
    assert!(tree.contains("pub EnumDecl Status<T>"));
    assert!(tree.contains("With as a"));
}

#[test]
fn reports_and_recovers_from_syntax_error_example() {
    let path = workspace_root().join("examples").join("syntax_error.az");
    let src = fs::read_to_string(&path).expect("failed to read examples/syntax_error.az");
    let mut sm = SourceMap::new();
    let fid = sm.add_file("examples/syntax_error.az", src.clone());

    let out = parse_source(&src, fid);
    assert_eq!(
        out.diagnostics.len(),
        2,
        "expected exactly 2 clean diagnostics, got:\n{}",
        render_all(&out.diagnostics, &sm, false)
    );
    let tree = format_program(&out.program);
    assert!(tree.contains("Var still_parsed"));
}
