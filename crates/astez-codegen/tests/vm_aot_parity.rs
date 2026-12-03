use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use astez_bytecode::compile_program;
use astez_codegen::{build_native, BuildOptions};
use astez_diagnostics::FileId;
use astez_parser::parse_source;
use astez_vm::Vm;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn normalize_newlines(s: &str) -> String {
    let lf = s.replace("\r\n", "\n");
    lf.strip_suffix('\n').unwrap_or(&lf).to_string()
}

fn compile_and_run_both(src: &str) -> (Result<String, String>, bool, String, String) {
    let parsed = parse_source(src, FileId(0));
    assert!(
        parsed.diagnostics.is_empty(),
        "parse errors: {:?}",
        parsed.diagnostics
    );

    // 1. Register VM execution
    let compiled = compile_program(&parsed.program);
    assert!(
        compiled.diagnostics.is_empty(),
        "bytecode errors: {:?}",
        compiled.diagnostics
    );
    let mut vm = Vm::new();
    vm.enable_output_capture();
    let vm_res = vm.run_module(compiled.module);
    let vm_stdout = vm.take_captured_output().join("\n");
    let vm_out = match vm_res {
        Ok(_) => Ok(vm_stdout),
        Err(err) => Err(format!("{}|ERR:{}", vm_stdout, err.message)),
    };

    // 2. Native AOT execution
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let exe_path = std::env::temp_dir().join(format!(
        "astez_parity_{}_{}{}",
        std::process::id(),
        id,
        std::env::consts::EXE_SUFFIX
    ));
    let build = build_native(&parsed.program, &BuildOptions::new(exe_path.clone()))
        .expect("native AOT build failed");
    assert!(
        build.diagnostics.is_empty(),
        "AOT diagnostics: {:?}",
        build.diagnostics
    );

    let run = Command::new(&exe_path)
        .output()
        .expect("failed to execute native binary");
    let _ = std::fs::remove_file(&exe_path);

    let aot_stdout = normalize_newlines(&String::from_utf8_lossy(&run.stdout));
    let aot_stderr = String::from_utf8_lossy(&run.stderr).into_owned();
    (vm_out, run.status.success(), aot_stdout, aot_stderr)
}

fn assert_vm_aot_parity(src: &str) -> String {
    let (vm_out, aot_ok, aot_stdout, aot_stderr) = compile_and_run_both(src);
    let vm_stdout = vm_out.unwrap_or_else(|e| panic!("VM failed unexpectedly: {}", e));
    assert!(
        aot_ok,
        "Native AOT exited non-zero.\nstdout:\n{}\nstderr:\n{}",
        aot_stdout, aot_stderr
    );
    assert_eq!(
        vm_stdout, aot_stdout,
        "VM and Native AOT stdout diverged!\n--- VM ---\n{}\n--- AOT ---\n{}",
        vm_stdout, aot_stdout
    );
    aot_stdout
}

fn assert_both_error_with_flushed_stdout(src: &str, expected_stdout: &str) {
    let (vm_out, aot_ok, aot_stdout, _aot_stderr) = compile_and_run_both(src);
    let vm_err = vm_out.expect_err("expected VM runtime error, but VM succeeded");
    let vm_prefix = vm_err.split("|ERR:").next().unwrap_or("");
    assert!(!aot_ok, "expected Native AOT to exit non-zero, but it succeeded");
    assert_eq!(vm_prefix, expected_stdout, "VM pre-crash stdout mismatch");
    assert_eq!(
        aot_stdout, expected_stdout,
        "Native AOT pre-crash stdout mismatch (stdout buffer lost?)"
    );
}

#[test]
fn parity_float_formatting_and_special_values() {
    let src = r#"
a := 91.6915123456
b := 91691500000.0
c := 28.0
d := 0.0
nan_v := 0.0 / 0.0
inf_v := 1.0 / 0.0
ninf_v := -1.0 / 0.0
print(a)
print(b)
print(c)
print(d)
print(nan_v)
print(inf_v)
print(ninf_v)
print("v=$a b=$b c=$c n=$nan_v")
"#;
    let out = assert_vm_aot_parity(src);
    assert!(out.contains("91.6915123456"), "out:\n{}", out);
    assert!(out.contains("28.0"), "out:\n{}", out);
    assert!(out.contains("NaN"), "out:\n{}", out);
    assert!(out.contains("inf"), "out:\n{}", out);
    assert!(out.contains("-inf"), "out:\n{}", out);
}

#[test]
fn parity_fn_main_auto_run_once_and_no_double_run() {
    let auto_src = r#"
fn helper(x: i64) -> i64 = x * 2
fn main() {
    print("auto-main:$(helper(21))")
}
"#;
    let auto_out = assert_vm_aot_parity(auto_src);
    assert_eq!(auto_out, "auto-main:42");

    let explicit_src = r#"
fn main() {
    print("explicit-main-once")
}
main()
"#;
    let explicit_out = assert_vm_aot_parity(explicit_src);
    assert_eq!(explicit_out, "explicit-main-once");
}

#[test]
fn parity_floor_int_div_operator_and_line_comment() {
    let src = r#"
x := 10 // 3 should stay 10 because // is a comment
print(x)
print(10 div 3)
print(-7 div 2)
print(7 div -2)
print(-7 div -2)
print(10.9 div 3.0)
print(-7.1 div 2.0)
"#;
    let out = assert_vm_aot_parity(src);
    assert_eq!(out, "10\n3\n-4\n-4\n3\n3\n-4");
}

#[test]
fn parity_u64_literals_arithmetic_and_mixed_comparisons() {
    let src = r#"
max_u := 18446744073709551615
fnv_offset := 0xcbf29ce484222325
fnv_prime := 0x100000001b3
neg := -1
max_i := 9223372036854775807

print(max_u)
print(fnv_offset)
print("gt_neg=$(max_u > neg)")
print("lt_max=$(neg < max_u)")
print("gt_imax=$(max_u > max_i)")
print("eq_max=$(max_u == 18446744073709551615)")
print("neq_neg=$(max_u != neg)")
print("wrap=$(max_u + 1)")

mut h := fnv_offset
h = (h ^ 65) * fnv_prime
h = (h ^ 90) * fnv_prime
print("fnv=$h")
"#;
    let out = assert_vm_aot_parity(src);
    assert!(out.contains("18446744073709551615"), "out:\n{}", out);
    assert!(out.contains("gt_neg=true"), "out:\n{}", out);
    assert!(out.contains("lt_max=true"), "out:\n{}", out);
    assert!(out.contains("gt_imax=true"), "out:\n{}", out);
    assert!(out.contains("eq_max=true"), "out:\n{}", out);
    assert!(out.contains("neq_neg=true"), "out:\n{}", out);
    assert!(out.contains("wrap=0"), "out:\n{}", out);
}

#[test]
fn parity_div_by_zero_flushes_stdout_and_exits_cleanly() {
    let div_src = r#"
print("before_div0")
x := 10 / 0
print(x)
"#;
    assert_both_error_with_flushed_stdout(div_src, "before_div0");

    let idiv_src = r#"
print("before_idiv0")
x := 10 div 0
print(x)
"#;
    assert_both_error_with_flushed_stdout(idiv_src, "before_idiv0");

    let mod_src = r#"
print("before_mod0")
x := 10 % 0
print(x)
"#;
    assert_both_error_with_flushed_stdout(mod_src, "before_mod0");
}

#[test]
fn parity_bioaz_clinical_valid_and_validation_errors() {
    let clinical_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("libs")
        .join("bioaz")
        .join("src")
        .join("clinical.az");
    let clinical_src = std::fs::read_to_string(&clinical_path)
        .expect("failed to read libs/bioaz/src/clinical.az");

    let driver = r#"
fn show_f64(label: str, r: f64 ! str) {
    match r {
        Ok(v) => print("$label=Ok($v)")
        Err(e) => print("$label=Err($e)")
    }
}

fn show_i64(label: str, r: i64 ! str) {
    match r {
        Ok(v) => print("$label=Ok($v)")
        Err(e) => print("$label=Err($e)")
    }
}

nan_v := 0.0 / 0.0
inf_v := 1.0 / 0.0

show_f64("bmi_ok", bmi(70.0, 1.75))
show_f64("bmi_zero", bmi(70.0, 0.0))
show_f64("bmi_neg", bmi(70.0, -1.7))
show_f64("bmi_nan", bmi(nan_v, 1.75))
show_f64("egfr_ok", egfr_ckd_epi_2021(0.9, 45.0, false))
show_f64("egfr_neg_age", egfr_ckd_epi_2021(0.9, -30.0, false))
show_f64("qtc_ok", qtc_bazett(400.0, 1.0))
show_f64("map_bad", map_bp(80.0, 120.0))
show_i64("news2_ok", news2_score(16, 98.0, false, 120, 75, 36.8, true))
show_i64("news2_nan", news2_score(16, 98.0, false, 120, 75, nan_v, true))
show_i64("news2_inf", news2_score(16, inf_v, false, 120, 75, 36.8, true))
"#;

    let combined = format!("{}\n{}", clinical_src, driver);
    let out = assert_vm_aot_parity(&combined);
    assert!(out.contains("bmi_zero=Err("), "out:\n{}", out);
    assert!(out.contains("bmi_neg=Err("), "out:\n{}", out);
    assert!(out.contains("bmi_nan=Err("), "out:\n{}", out);
    assert!(out.contains("egfr_neg_age=Err("), "out:\n{}", out);
    assert!(out.contains("map_bad=Err("), "out:\n{}", out);
    assert!(out.contains("news2_ok=Ok(0)"), "out:\n{}", out);
    assert!(out.contains("news2_nan=Err("), "out:\n{}", out);
    assert!(out.contains("news2_inf=Err("), "out:\n{}", out);
}
