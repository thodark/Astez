pub mod checker;
pub mod ty;

use astez_ast::Program;
use astez_diagnostics::Diagnostic;

pub use checker::{CheckOptions, FnPerfInfo, TypeChecker};
pub use ty::Ty;

#[derive(Debug, Clone)]
pub struct CheckOutput {
    pub diagnostics: Vec<Diagnostic>,
    pub perf_report: Vec<FnPerfInfo>,
    pub static_owned_bindings: usize,
    pub shared_bindings: usize,
}

impl CheckOutput {
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| matches!(d.severity, astez_diagnostics::Severity::Error))
    }
}

/// Runs gradual type checking, ownership verification, and optional `--strict` / `--perf` analysis.
pub fn check_program(program: &Program, options: CheckOptions) -> CheckOutput {
    let mut checker = TypeChecker::new(options);
    checker.check_program(program);
    CheckOutput {
        diagnostics: checker.diagnostics,
        perf_report: checker.perf_report,
        static_owned_bindings: checker.static_owned_bindings,
        shared_bindings: checker.shared_bindings,
    }
}
