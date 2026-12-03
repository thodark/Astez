use astez_diagnostics::FileId;
use astez_parser::parse_source;
use astez_types::{check_program, CheckOptions};

fn check(src: &str, opts: CheckOptions) -> astez_types::CheckOutput {
    let parsed = parse_source(src, FileId(0));
    assert!(
        parsed.diagnostics.is_empty(),
        "unexpected parse errors: {:?}",
        parsed.diagnostics
    );
    check_program(&parsed.program, opts)
}

#[test]
fn gradual_typing_allows_dynamic_and_catches_static_mismatch() {
    let ok = check(
        r#"
fn add(a, b) = a + b
x: i64 := 10
y := add(x, 20)
"#,
        CheckOptions::default(),
    );
    assert!(!ok.has_errors(), "{:?}", ok.diagnostics);

    let bad = check("x: i64 := \"not a number\"\n", CheckOptions::default());
    assert!(bad.has_errors());
    assert_eq!(bad.diagnostics[0].code.as_deref(), Some("E0301"));
}

#[test]
fn catches_invalid_binary_operands_and_wrong_return_type() {
    let bad = check(
        r#"
fn broken(a: i64) -> i64 {
    bad_sum := a + "hello"
    return "wrong"
}
"#,
        CheckOptions::default(),
    );
    let codes: Vec<_> = bad
        .diagnostics
        .iter()
        .filter_map(|d| d.code.as_deref())
        .collect();
    assert!(codes.contains(&"E0304"), "expected E0304 in {:?}", codes);
    assert!(codes.contains(&"E0303"), "expected E0303 in {:?}", codes);
}

#[test]
fn enforces_mut_self_ownership_without_lifetimes() {
    let bad = check(
        r#"
type Counter {
    val: i64
}
on Counter {
    fn bad_inc(self) {
        self.val += 1
    }
}
"#,
        CheckOptions::default(),
    );
    assert!(bad.has_errors());
    assert_eq!(bad.diagnostics[0].code.as_deref(), Some("E0312"));
}

#[test]
fn prevents_arena_value_escape() {
    let bad = check(
        r#"
type Node {
    id: i64
}
fn leak() -> Node {
    with arena as a {
        n := a.alloc(Node, 1)
        return n
    }
}
"#,
        CheckOptions::default(),
    );
    assert!(bad.has_errors());
    assert_eq!(bad.diagnostics[0].code.as_deref(), Some("E0311"));

    // Container escape via `.push(...)`
    let bad_push = check(
        r#"
type Node {
    id: i64
}
holder := []
with arena as a {
    p := a.alloc(Node, 1)
    holder.push(p)
}
"#,
        CheckOptions::default(),
    );
    assert!(bad_push.has_errors());
    assert_eq!(bad_push.diagnostics[0].code.as_deref(), Some("E0311"));

    // Container escape via index assignment `holder[0] = p`
    let bad_index = check(
        r#"
type Node {
    id: i64
}
holder := [nil]
with arena as a {
    p := a.alloc(Node, 1)
    holder[0] = p
}
"#,
        CheckOptions::default(),
    );
    assert!(bad_index.has_errors());
    assert_eq!(bad_index.diagnostics[0].code.as_deref(), Some("E0311"));

    // Valid usage when container itself lives inside the same arena scope
    let ok_local = check(
        r#"
type Node {
    id: i64
}
with arena as a {
    local_list := []
    p := a.alloc(Node, 1)
    local_list.push(p)
}
"#,
        CheckOptions::default(),
    );
    assert!(!ok_local.has_errors(), "{:?}", ok_local.diagnostics);
}

#[test]
fn warns_on_non_exhaustive_enum_match() {
    let out = check(
        r#"
enum Color {
    Red
    Green
    Blue
}
fn describe(c: Color) {
    match c {
        Color.Red => print("r")
        Color.Green => print("g")
    }
}
"#,
        CheckOptions::default(),
    );
    assert!(!out.has_errors());
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("W0301")),
        "expected W0301 warning, got {:?}",
        out.diagnostics
    );
}

#[test]
fn perf_audit_classifies_native_ready_vs_dynamic_functions() {
    let out = check(
        r#"
fn fast_add(a: i64, b: i64) -> i64 = a + b
fn dyn_add(a, b) = a + b
"#,
        CheckOptions {
            strict: false,
            perf_audit: true,
        },
    );
    assert!(!out.has_errors());
    assert_eq!(out.perf_report.len(), 2);
    assert!(out.perf_report[0].is_native_ready);
    assert!(!out.perf_report[1].is_native_ready);
}

#[test]
fn checks_named_struct_args_and_pipe_operator_cleanly() {
    let ok = check(
        r#"
type Config {
    host: str = "localhost"
    port: i64 = 8080
}
cfg := Config(port: 9000)
xs := [1, 2, 3] |> filter(x -> x > 1) |> map(x -> x * 2)
"#,
        CheckOptions::default(),
    );
    assert!(!ok.has_errors(), "{:?}", ok.diagnostics);

    let bad = check(
        r#"
type Config {
    host: str = "localhost"
    port: i64 = 8080
}
cfg := Config(port: "oops")
"#,
        CheckOptions::default(),
    );
    assert!(bad.has_errors());
    assert_eq!(bad.diagnostics[0].code.as_deref(), Some("E0301"));
}

#[test]
fn unifies_bare_map_and_list_annotations_with_generic_forms() {
    let out = check(
        r#"
fn wrap(m: Map, xs: List) -> Map {
    #{ "items": xs, "nested": m }
}

res := wrap(#{ "a": 1 }, [10, 20, 30])
"#,
        CheckOptions::default(),
    );
    assert!(
        !out.has_errors(),
        "bare Map/List annotations should unify with Map<any, any>/List<any>: {:?}",
        out.diagnostics
    );
}
