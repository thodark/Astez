use std::collections::HashMap;
use std::fmt::Write;

use astez_ast::*;
use astez_diagnostics::{Diagnostic, Span};

use crate::runtime_c::AZ_RUNTIME_HEADER;
use crate::types::CType;

#[derive(Debug, Clone)]
pub struct CodegenOutput {
    pub c_source: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// Lowers an Astez [`Program`] into specialized, unboxed native C11 source code.
/// Supports structs, `on` methods, enums, `match`, dynamic Lists, `Result !`, `??`,
/// pipelines `|>`, `with arena` bump-pointer regions, `extern "C"`, and native OS `spawn`/`chan`.
pub fn emit_c(program: &Program) -> CodegenOutput {
    let mut emitter = CEmitter::new();
    emitter.emit_program(program);
    CodegenOutput {
        c_source: emitter.out,
        diagnostics: emitter.diagnostics,
    }
}

#[derive(Debug, Clone)]
struct StructMeta {
    fields: Vec<(String, CType, Option<Expr>)>,
}

#[derive(Debug, Clone)]
struct EnumMeta {
    variants: Vec<(String, Vec<CType>)>,
}

#[derive(Debug, Clone)]
struct FnSig {
    c_name: String,
    params: Vec<(String, CType, bool, Option<Expr>)>,
    ret: CType,
    is_extern: bool,
    self_by_ptr: bool,
}

struct CEmitter {
    out: String,
    /// Lifted thread worker functions emitted right before `int main(void)`.
    lifted_workers: String,
    indent: usize,
    structs: HashMap<String, StructMeta>,
    enums: HashMap<String, EnumMeta>,
    enum_names: Vec<String>,
    functions: HashMap<String, FnSig>,
    methods: HashMap<(String, String), FnSig>,
    scopes: Vec<HashMap<String, CType>>,
    current_fn_ret: CType,
    current_self_is_ptr: bool,
    current_self_type: Option<String>,
    tmp_counter: usize,
    diagnostics: Vec<Diagnostic>,
}

impl CEmitter {
    fn new() -> Self {
        Self {
            out: String::with_capacity(8192),
            lifted_workers: String::new(),
            indent: 0,
            structs: HashMap::new(),
            enums: HashMap::new(),
            enum_names: Vec::new(),
            functions: HashMap::new(),
            methods: HashMap::new(),
            scopes: vec![HashMap::new()],
            current_fn_ret: CType::Void,
            current_self_is_ptr: false,
            current_self_type: None,
            tmp_counter: 0,
            diagnostics: Vec::new(),
        }
    }

    fn next_tmp(&mut self, prefix: &str) -> String {
        let id = self.tmp_counter;
        self.tmp_counter += 1;
        format!("az__{}_{}", prefix, id)
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define_var(&mut self, name: &str, ty: CType) {
        if let Some(s) = self.scopes.last_mut() {
            s.insert(name.to_string(), ty);
        }
    }

    fn lookup_var(&self, name: &str) -> Option<&CType> {
        for scope in self.scopes.iter().rev() {
            if let Some(t) = scope.get(name) {
                return Some(t);
            }
        }
        None
    }

    fn all_visible_vars(&self) -> Vec<(String, CType)> {
        let mut seen = HashMap::new();
        for scope in &self.scopes {
            for (k, v) in scope {
                seen.insert(k.clone(), v.clone());
            }
        }
        let mut list: Vec<(String, CType)> = seen.into_iter().collect();
        list.sort_by(|a, b| a.0.cmp(&b.0));
        list
    }

    fn error(&mut self, msg: impl Into<String>, span: Span) {
        self.diagnostics.push(
            Diagnostic::error(msg)
                .with_code("E0401")
                .with_label(span, "not yet supported by native AOT backend"),
        );
    }

    fn pad(&mut self) {
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
    }

    fn writeln_indented(&mut self, line: &str) {
        self.pad();
        self.out.push_str(line);
        self.out.push('\n');
    }

    fn c_ident(name: &str) -> String {
        match name {
            "int" | "float" | "double" | "char" | "long" | "short" | "signed" | "unsigned"
            | "struct" | "union" | "enum" | "default" | "switch" | "case" | "register"
            | "volatile" | "static" | "auto" | "goto" | "sizeof" | "typedef" => {
                format!("az_v_{}", name)
            }
            _ => name.to_string(),
        }
    }

    fn escape_c_str(s: &str) -> String {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        for ch in s.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\0' => out.push_str("\\0"),
                _ => out.push(ch),
            }
        }
        out.push('"');
        out
    }

    fn emit_program(&mut self, program: &Program) {
        self.out.push_str(AZ_RUNTIME_HEADER);

        for stmt in &program.items {
            if let StmtKind::EnumDecl { name, .. } = &stmt.kind {
                self.enum_names.push(name.name.clone());
            }
        }

        // Structs (`type`)
        for stmt in &program.items {
            if let StmtKind::TypeDecl { name, fields, .. } = &stmt.kind {
                let mut fmeta = Vec::new();
                let _ = writeln!(self.out, "typedef struct Az_{} {{", name.name);
                for f in fields {
                    let cty = CType::from_ast(&f.ty, &self.enum_names);
                    let _ = writeln!(self.out, "    {} {};", cty.to_c(), Self::c_ident(&f.name.name));
                    fmeta.push((f.name.name.clone(), cty, f.default.clone()));
                }
                let _ = writeln!(self.out, "}} Az_{};", name.name);
                let _ = writeln!(
                    self.out,
                    "AZ_DEF_LIST(AzList_Az_{0}, Az_{0})\n",
                    name.name
                );
                self.structs.insert(name.name.clone(), StructMeta { fields: fmeta });
            }
        }

        // Enums (tagged C unions)
        for stmt in &program.items {
            if let StmtKind::EnumDecl { name, variants, .. } = &stmt.kind {
                let mut vmeta = Vec::new();
                let _ = writeln!(self.out, "typedef enum {{");
                for (idx, v) in variants.iter().enumerate() {
                    let _ = writeln!(self.out, "    Az_{}_Tag_{} = {},", name.name, v.name.name, idx);
                }
                let _ = writeln!(self.out, "}} Az_{}_Tag;", name.name);

                let _ = writeln!(self.out, "typedef struct Az_{} {{", name.name);
                let _ = writeln!(self.out, "    Az_{}_Tag tag;", name.name);
                let has_payload = variants.iter().any(|v| !v.fields.is_empty());
                if has_payload {
                    let _ = writeln!(self.out, "    union {{");
                    for v in variants {
                        let ftys: Vec<CType> = v
                            .fields
                            .iter()
                            .map(|t| CType::from_ast(t, &self.enum_names))
                            .collect();
                        if !ftys.is_empty() {
                            let _ = writeln!(self.out, "        struct {{");
                            for (fi, fty) in ftys.iter().enumerate() {
                                let _ = writeln!(self.out, "            {} f{};", fty.to_c(), fi);
                            }
                            let _ = writeln!(self.out, "        }} {};", v.name.name);
                        }
                        vmeta.push((v.name.name.clone(), ftys));
                    }
                    let _ = writeln!(self.out, "    }} as;");
                } else {
                    for v in variants {
                        vmeta.push((v.name.name.clone(), Vec::new()));
                    }
                }
                let _ = writeln!(self.out, "}} Az_{};\n", name.name);

                for (vname, ftys) in &vmeta {
                    let params_str: Vec<String> = ftys
                        .iter()
                        .enumerate()
                        .map(|(i, t)| format!("{} f{}", t.to_c(), i))
                        .collect();
                    let sig_params = if params_str.is_empty() {
                        "void".to_string()
                    } else {
                        params_str.join(", ")
                    };
                    let _ = writeln!(
                        self.out,
                        "static inline Az_{} az_enum_{}_{}({}) {{",
                        name.name, name.name, vname, sig_params
                    );
                    let _ = writeln!(self.out, "    Az_{} _v;", name.name);
                    let _ = writeln!(self.out, "    _v.tag = Az_{}_Tag_{};", name.name, vname);
                    for i in 0..ftys.len() {
                        let _ = writeln!(self.out, "    _v.as.{}.f{} = f{};", vname, i, i);
                    }
                    let _ = writeln!(self.out, "    return _v;\n}}\n");
                }

                self.enums.insert(name.name.clone(), EnumMeta { variants: vmeta });
            }
        }

        // Externs, functions, methods
        let call_arg_hints = self.collect_call_arg_hints(program);

        for stmt in &program.items {
            match &stmt.kind {
                StmtKind::ExternFn {
                    abi,
                    name,
                    params,
                    return_ty,
                } => {
                    let ps: Vec<(String, CType, bool, Option<Expr>)> = params
                        .iter()
                        .map(|p| {
                            let ty = p
                                .ty
                                .as_ref()
                                .map(|t| CType::from_ast(t, &self.enum_names))
                                .unwrap_or(CType::I64);
                            (p.name.name.clone(), ty, p.is_mut, p.default.clone())
                        })
                        .collect();
                    let ret = return_ty
                        .as_ref()
                        .map(|t| CType::from_ast(t, &self.enum_names))
                        .unwrap_or(CType::Void);
                    let is_libc_builtin = matches!(
                        name.name.as_str(),
                        "puts"
                            | "printf"
                            | "putchar"
                            | "strlen"
                            | "strcmp"
                            | "memcpy"
                            | "memset"
                            | "malloc"
                            | "calloc"
                            | "realloc"
                            | "free"
                            | "exit"
                            | "abort"
                    );
                    let is_win32_builtin = matches!(
                        name.name.as_str(),
                        "GetTickCount"
                            | "GetTickCount64"
                            | "Sleep"
                            | "GetCurrentProcessId"
                            | "GetCurrentThreadId"
                            | "GetLastError"
                            | "GetSystemTimes"
                            | "GlobalMemoryStatusEx"
                            | "QueryPerformanceCounter"
                            | "QueryPerformanceFrequency"
                            | "GetStdHandle"
                            | "SetConsoleOutputCP"
                            | "GetModuleHandleA"
                            | "GetModuleHandleW"
                            | "LoadLibraryA"
                            | "LoadLibraryW"
                            | "GetProcAddress"
                            | "FreeLibrary"
                            | "ExitProcess"
                            | "GetEnvironmentVariableA"
                            | "GetComputerNameA"
                            | "GetSystemInfo"
                            | "GetNativeSystemInfo"
                            | "MessageBoxA"
                            | "OutputDebugStringA"
                            | "Beep"
                            | "CreateFileA"
                            | "ReadFile"
                            | "WriteFile"
                            | "CloseHandle"
                    ) || matches!(abi.as_str(), "win32" | "windows");

                    if !is_libc_builtin {
                        let pstr: Vec<String> = ps
                            .iter()
                            .map(|(pn, pt, _, _)| format!("{} {}", pt.to_c(), Self::c_ident(pn)))
                            .collect();
                        let param_list = if pstr.is_empty() {
                            "void".into()
                        } else {
                            pstr.join(", ")
                        };
                        if is_win32_builtin {
                            // `<windows.h>` is already included on `_WIN32`; avoid re-declaring
                            // Win32 APIs with conflicting C types (e.g. `ULONGLONG WINAPI` vs `int64_t`).
                            let _ = writeln!(self.out, "#ifndef _WIN32");
                            let _ = writeln!(
                                self.out,
                                "extern {} {}({});",
                                ret.to_c(),
                                name.name,
                                param_list
                            );
                            let _ = writeln!(self.out, "#endif");
                        } else if matches!(abi.as_str(), "system" | "stdcall") {
                            let _ = writeln!(self.out, "#ifdef _WIN32");
                            let _ = writeln!(
                                self.out,
                                "extern {} WINAPI {}({});",
                                ret.to_c(),
                                name.name,
                                param_list
                            );
                            let _ = writeln!(self.out, "#else");
                            let _ = writeln!(
                                self.out,
                                "extern {} {}({});",
                                ret.to_c(),
                                name.name,
                                param_list
                            );
                            let _ = writeln!(self.out, "#endif");
                        } else {
                            let _ = writeln!(
                                self.out,
                                "extern {} {}({});",
                                ret.to_c(),
                                name.name,
                                param_list
                            );
                        }
                    }
                    self.functions.insert(
                        name.name.clone(),
                        FnSig {
                            c_name: name.name.clone(),
                            params: ps,
                            ret,
                            is_extern: true,
                            self_by_ptr: false,
                        },
                    );
                }
                StmtKind::FnDecl {
                    name,
                    params,
                    return_ty,
                    body,
                    ..
                } => {
                    let hints = call_arg_hints.get(&name.name);
                    let ps: Vec<(String, CType, bool, Option<Expr>)> = params
                        .iter()
                        .enumerate()
                        .map(|(i, p)| {
                            let ty = p
                                .ty
                                .as_ref()
                                .map(|t| CType::from_ast(t, &self.enum_names))
                                .or_else(|| hints.and_then(|h| h.get(i).cloned()))
                                .unwrap_or(CType::I64);
                            (p.name.name.clone(), ty, p.is_mut, p.default.clone())
                        })
                        .collect();
                    let ret = return_ty
                        .as_ref()
                        .map(|t| CType::from_ast(t, &self.enum_names))
                        .unwrap_or_else(|| self.infer_fn_return_type(&ps, body));
                    let c_name = if name.name == "main" {
                        "az_user_main".to_string()
                    } else {
                        format!("az_fn_{}", name.name)
                    };
                    self.functions.insert(
                        name.name.clone(),
                        FnSig {
                            c_name,
                            params: ps,
                            ret,
                            is_extern: false,
                            self_by_ptr: false,
                        },
                    );
                }
                StmtKind::OnDecl {
                    target, methods, ..
                } => {
                    if let TypeKind::Named { name: tname, .. } = &target.kind {
                        for m in methods {
                            if let StmtKind::FnDecl {
                                name: mname,
                                params,
                                return_ty,
                                body,
                                ..
                            } = &m.kind
                            {
                                let self_by_ptr = params
                                    .first()
                                    .map(|p| p.name.name == "self" && p.is_mut)
                                    .unwrap_or(false);
                                let ps: Vec<(String, CType, bool, Option<Expr>)> = params
                                    .iter()
                                    .map(|p| {
                                        if p.name.name == "self" {
                                            let st = if p.is_mut {
                                                CType::StructPtr(tname.name.clone())
                                            } else {
                                                CType::Struct(tname.name.clone())
                                            };
                                            ("self".into(), st, p.is_mut, None)
                                        } else {
                                            let ty = p
                                                .ty
                                                .as_ref()
                                                .map(|t| CType::from_ast(t, &self.enum_names))
                                                .unwrap_or(CType::I64);
                                            (p.name.name.clone(), ty, p.is_mut, p.default.clone())
                                        }
                                    })
                                    .collect();
                                let ret = return_ty
                                    .as_ref()
                                    .map(|t| CType::from_ast(t, &self.enum_names))
                                    .unwrap_or_else(|| self.infer_fn_return_type(&ps, body));
                                let c_name = format!("az_m_{}_{}", tname.name, mname.name);
                                self.methods.insert(
                                    (tname.name.clone(), mname.name.clone()),
                                    FnSig {
                                        c_name,
                                        params: ps,
                                        ret,
                                        is_extern: false,
                                        self_by_ptr,
                                    },
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        // Forward declarations
        self.out.push_str("\n/* Forward declarations */\n");
        let fn_sigs: Vec<FnSig> = self
            .functions
            .values()
            .filter(|s| !s.is_extern)
            .cloned()
            .collect();
        for sig in &fn_sigs {
            self.emit_fn_prototype(sig);
            self.out.push_str(";\n");
        }
        let method_sigs: Vec<FnSig> = self.methods.values().cloned().collect();
        for sig in &method_sigs {
            self.emit_fn_prototype(sig);
            self.out.push_str(";\n");
        }
        self.out.push('\n');

        // Function & method definitions
        for stmt in &program.items {
            match &stmt.kind {
                StmtKind::FnDecl { name, body, .. } => {
                    if let Some(sig) = self.functions.get(&name.name).cloned() {
                        self.emit_fn_def(&sig, body, None);
                    }
                }
                StmtKind::OnDecl {
                    target, methods, ..
                } => {
                    if let TypeKind::Named { name: tname, .. } = &target.kind {
                        for m in methods {
                            if let StmtKind::FnDecl {
                                name: mname, body, ..
                            } = &m.kind
                            {
                                if let Some(sig) = self
                                    .methods
                                    .get(&(tname.name.clone(), mname.name.clone()))
                                    .cloned()
                                {
                                    self.emit_fn_def(&sig, body, Some(tname.name.clone()));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        // Buffer `main()` body separately so lifted OS thread worker functions are spliced BEFORE `int main(void)`!
        let saved_out = std::mem::take(&mut self.out);
        self.out.push_str("int main(int az__main_argc, char** az__main_argv) {\n");
        self.indent = 1;
        self.writeln_indented("az_rt_init(az__main_argc, az__main_argv);");
        self.push_scope();
        self.current_fn_ret = CType::I32;

        for stmt in &program.items {
            match &stmt.kind {
                StmtKind::FnDecl { .. }
                | StmtKind::TypeDecl { .. }
                | StmtKind::EnumDecl { .. }
                | StmtKind::TraitDecl { .. }
                | StmtKind::OnDecl { .. }
                | StmtKind::ExternFn { .. }
                | StmtKind::Import { .. } => {}
                _ => self.emit_stmt(stmt),
            }
        }

        if program.should_auto_call_main() {
            self.writeln_indented("az_user_main();");
        }
        self.writeln_indented("return 0;");
        self.pop_scope();
        self.indent = 0;
        self.out.push_str("}\n");

        let main_body = std::mem::take(&mut self.out);
        self.out = saved_out;
        if !self.lifted_workers.is_empty() {
            self.out.push_str("/* Lifted OS thread workers (`spawn`) */\n");
            self.out.push_str(&self.lifted_workers);
            self.out.push('\n');
        }
        self.out.push_str(&main_body);
    }

    fn collect_call_arg_hints(&self, program: &Program) -> HashMap<String, Vec<CType>> {
        let mut hints: HashMap<String, Vec<CType>> = HashMap::new();
        fn visit_expr(e: &Expr, hints: &mut HashMap<String, Vec<CType>>) {
            match &e.kind {
                ExprKind::Call { callee, args } => {
                    if let ExprKind::Ident(id) = &callee.kind {
                        let tys: Vec<CType> = args
                            .iter()
                            .map(|a| match &a.value.kind {
                                ExprKind::Literal(Literal::Float(_)) => CType::F64,
                                ExprKind::Literal(Literal::Str(_)) => CType::Str,
                                ExprKind::Literal(Literal::Bool(_)) => CType::Bool,
                                _ => CType::I64,
                            })
                            .collect();
                        hints.entry(id.name.clone()).or_insert(tys);
                    }
                    for a in args {
                        visit_expr(&a.value, hints);
                    }
                }
                ExprKind::Binary { left, right, .. } => {
                    visit_expr(left, hints);
                    visit_expr(right, hints);
                }
                ExprKind::Unary { operand, .. } | ExprKind::Try(operand) => {
                    visit_expr(operand, hints)
                }
                ExprKind::InterpString(parts) => {
                    for p in parts {
                        if let StringPart::Expr(sub) = p {
                            visit_expr(sub, hints);
                        }
                    }
                }
                ExprKind::Lambda { body, .. } => match body {
                    LambdaBody::Expr(sub) => visit_expr(sub, hints),
                    LambdaBody::Block(b) => {
                        for s in &b.stmts {
                            visit_stmt(s, hints);
                        }
                    }
                },
                _ => {}
            }
        }
        fn visit_stmt(s: &Stmt, hints: &mut HashMap<String, Vec<CType>>) {
            match &s.kind {
                StmtKind::VarDecl { value, .. } | StmtKind::ExprStmt(value) => {
                    visit_expr(value, hints)
                }
                StmtKind::Return(Some(e)) => visit_expr(e, hints),
                StmtKind::If {
                    condition,
                    then_block,
                    elif_branches,
                    else_block,
                } => {
                    visit_expr(condition, hints);
                    for st in &then_block.stmts {
                        visit_stmt(st, hints);
                    }
                    for (c, b) in elif_branches {
                        visit_expr(c, hints);
                        for st in &b.stmts {
                            visit_stmt(st, hints);
                        }
                    }
                    if let Some(eb) = else_block {
                        for st in &eb.stmts {
                            visit_stmt(st, hints);
                        }
                    }
                }
                StmtKind::For { body, .. }
                | StmtKind::While { body, .. }
                | StmtKind::With { body, .. } => {
                    for st in &body.stmts {
                        visit_stmt(st, hints);
                    }
                }
                _ => {}
            }
        }
        for item in &program.items {
            visit_stmt(item, &mut hints);
        }
        hints
    }

    fn infer_fn_return_type(&self, params: &[(String, CType, bool, Option<Expr>)], body: &FnBody) -> CType {
        match body {
            FnBody::Expr(e) => self.quick_infer_expr(e, params),
            FnBody::Block(blk) => {
                for s in &blk.stmts {
                    if let StmtKind::Return(Some(e)) = &s.kind {
                        return self.quick_infer_expr(e, params);
                    }
                }
                if let Some(last) = blk.stmts.last() {
                    if let StmtKind::ExprStmt(e) = &last.kind {
                        let t = self.quick_infer_expr(e, params);
                        if t != CType::Void {
                            return t;
                        }
                    }
                }
                CType::Void
            }
        }
    }

    fn quick_infer_expr(&self, expr: &Expr, params: &[(String, CType, bool, Option<Expr>)]) -> CType {
        match &expr.kind {
            ExprKind::Literal(Literal::Int(_)) => CType::I64,
            ExprKind::Literal(Literal::UInt(_)) => CType::U64,
            ExprKind::Literal(Literal::Float(_)) => CType::F64,
            ExprKind::Literal(Literal::Bool(_)) => CType::Bool,
            ExprKind::Literal(Literal::Str(_)) | ExprKind::InterpString(_) => CType::Str,
            ExprKind::Literal(Literal::Char(_)) => CType::Char,
            ExprKind::Ident(id) => params
                .iter()
                .find(|(n, _, _, _)| n == &id.name)
                .map(|(_, t, _, _)| t.clone())
                .unwrap_or(CType::I64),
            ExprKind::Call { callee, args } => {
                if let ExprKind::Ident(id) = &callee.kind {
                    if id.name == "print" || id.name == "assert" {
                        return CType::Void;
                    }
                    if id.name == "Ok" {
                        let inner = args
                            .first()
                            .map(|a| self.quick_infer_expr(&a.value, params))
                            .unwrap_or(CType::I64);
                        return CType::Result(Box::new(inner));
                    }
                    if id.name == "Err" {
                        return CType::Result(Box::new(CType::I64));
                    }
                }
                CType::I64
            }
            ExprKind::Binary { left, op, right } => match op {
                BinaryOp::Eq
                | BinaryOp::Ne
                | BinaryOp::Lt
                | BinaryOp::Le
                | BinaryOp::Gt
                | BinaryOp::Ge
                | BinaryOp::And
                | BinaryOp::Or => CType::Bool,
                BinaryOp::IntDiv => {
                    let lt = self.quick_infer_expr(left, params);
                    let rt = self.quick_infer_expr(right, params);
                    if lt == CType::U64 || rt == CType::U64 {
                        CType::U64
                    } else {
                        CType::I64
                    }
                }
                _ => {
                    let lt = self.quick_infer_expr(left, params);
                    let rt = self.quick_infer_expr(right, params);
                    if lt.is_float() || rt.is_float() {
                        CType::F64
                    } else if lt == CType::U64 || rt == CType::U64 {
                        CType::U64
                    } else {
                        CType::I64
                    }
                }
            },
            _ => CType::I64,
        }
    }

    fn emit_fn_prototype(&mut self, sig: &FnSig) {
        let params_str: Vec<String> = sig
            .params
            .iter()
            .map(|(n, t, _, _)| format!("{} {}", t.to_c(), Self::c_ident(n)))
            .collect();
        let ps = if params_str.is_empty() {
            "void".to_string()
        } else {
            params_str.join(", ")
        };
        let _ = write!(self.out, "static {} {}({})", sig.ret.to_c(), sig.c_name, ps);
    }

    fn emit_fn_def(&mut self, sig: &FnSig, body: &FnBody, self_type: Option<String>) {
        self.emit_fn_prototype(sig);
        self.out.push_str(" {\n");
        self.indent = 1;
        self.push_scope();
        self.current_fn_ret = sig.ret.clone();
        self.current_self_is_ptr = sig.self_by_ptr;
        self.current_self_type = self_type;

        for (pname, pty, _, _) in &sig.params {
            self.define_var(pname, pty.clone());
        }

        match body {
            FnBody::Expr(expr) => {
                let (code, _) = self.emit_expr(expr);
                if sig.ret == CType::Void {
                    self.writeln_indented(&format!("{};", code));
                } else {
                    self.writeln_indented(&format!("return {};", code));
                }
            }
            FnBody::Block(block) => {
                self.emit_block_stmts(block, sig.ret != CType::Void);
            }
        }

        self.pop_scope();
        self.current_self_is_ptr = false;
        self.current_self_type = None;
        self.indent = 0;
        self.out.push_str("}\n\n");
    }

    fn emit_block_stmts(&mut self, block: &Block, is_tail: bool) {
        let len = block.stmts.len();
        for (idx, stmt) in block.stmts.iter().enumerate() {
            if is_tail && idx + 1 == len {
                self.emit_tail_stmt(stmt);
            } else {
                self.emit_stmt(stmt);
            }
        }
    }

    fn emit_tail_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::ExprStmt(expr) => {
                if let ExprKind::Call { callee, args } = &expr.kind {
                    if let ExprKind::Ident(id) = &callee.kind {
                        if id.name == "print" {
                            self.emit_print_stmt(args);
                            return;
                        }
                    }
                }
                let (code, ty) = self.emit_expr(expr);
                if !code.is_empty() {
                    if ty == CType::Void {
                        self.writeln_indented(&format!("{};", code));
                    } else {
                        self.writeln_indented(&format!("return {};", code));
                    }
                }
            }
            StmtKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            } => self.emit_if_stmt(condition, then_block, elif_branches, else_block, true),
            StmtKind::Match { subject, arms } => self.emit_match_stmt(subject, arms, true),
            _ => self.emit_stmt(stmt),
        }
    }

    fn emit_if_stmt(
        &mut self,
        condition: &Expr,
        then_block: &Block,
        elif_branches: &[(Expr, Block)],
        else_block: &Option<Block>,
        is_tail: bool,
    ) {
        let (cond, _) = self.emit_expr(condition);
        self.writeln_indented(&format!("if ({}) {{", cond));
        self.indent += 1;
        self.push_scope();
        self.emit_block_stmts(then_block, is_tail);
        self.pop_scope();
        self.indent -= 1;

        for (ec, eb) in elif_branches {
            let (econd, _) = self.emit_expr(ec);
            self.writeln_indented(&format!("}} else if ({}) {{", econd));
            self.indent += 1;
            self.push_scope();
            self.emit_block_stmts(eb, is_tail);
            self.pop_scope();
            self.indent -= 1;
        }

        if let Some(else_blk) = else_block {
            self.writeln_indented("} else {");
            self.indent += 1;
            self.push_scope();
            self.emit_block_stmts(else_blk, is_tail);
            self.pop_scope();
            self.indent -= 1;
        }
        self.writeln_indented("}");
    }

    fn emit_match_stmt(&mut self, subject: &Expr, arms: &[MatchArm], is_tail: bool) {
        let (subj_code, subj_ty) = self.emit_expr(subject);
        let subj_var = self.next_tmp("match");
        self.writeln_indented("{");
        self.indent += 1;
        self.writeln_indented(&format!(
            "{} {} = {};",
            subj_ty.to_c(),
            subj_var,
            subj_code
        ));
        let mut first = true;
        for arm in arms {
            let prefix = if first { "if" } else { "} else if" };
            first = false;
            let (cond, bindings) =
                self.build_match_cond(&arm.pattern, &subj_var, &subj_ty, &arm.guard);
            self.writeln_indented(&format!("{} ({}) {{", prefix, cond));
            self.indent += 1;
            self.push_scope();
            for (bname, bty, bexpr) in bindings {
                self.define_var(&bname, bty.clone());
                self.writeln_indented(&format!(
                    "{} {} = {};",
                    bty.to_c(),
                    Self::c_ident(&bname),
                    bexpr
                ));
            }
            match &arm.body {
                MatchArmBody::Expr(e) => {
                    if let ExprKind::Call { callee, args } = &e.kind {
                        if let ExprKind::Ident(id) = &callee.kind {
                            if id.name == "print" {
                                self.emit_print_stmt(args);
                                self.pop_scope();
                                self.indent -= 1;
                                continue;
                            }
                        }
                    }
                    let (c, ty) = self.emit_expr(e);
                    if !c.is_empty() {
                        if is_tail && ty != CType::Void {
                            self.writeln_indented(&format!("return {};", c));
                        } else {
                            self.writeln_indented(&format!("{};", c));
                        }
                    }
                }
                MatchArmBody::Block(b) => {
                    self.emit_block_stmts(b, is_tail);
                }
            }
            self.pop_scope();
            self.indent -= 1;
        }
        if !first {
            self.writeln_indented("}");
        }
        self.indent -= 1;
        self.writeln_indented("}");
    }

    fn emit_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::VarDecl {
                pattern, ty, value, ..
            } => {
                // Dynamic map literal initialization: `m := #{}` or `m: Map<i64, i64> := #{ "a": 1 }`
                if let ExprKind::Map(entries) = &value.kind {
                    if let PatternKind::Ident(id) = &pattern.kind {
                        let explicit_map = ty
                            .as_ref()
                            .map(|t| CType::from_ast(t, &self.enum_names));
                        let (k_ty, v_ty) = match explicit_map {
                            Some(CType::Map(k, v)) => (*k, *v),
                            _ => {
                                if let Some((k0, v0)) = entries.first() {
                                    let (_, kt) = self.emit_expr(k0);
                                    let (_, vt) = self.emit_expr(v0);
                                    (kt, vt)
                                } else {
                                    (CType::I64, CType::I64)
                                }
                            }
                        };
                        let map_ty = CType::Map(Box::new(k_ty), Box::new(v_ty));
                        let cname = Self::c_ident(&id.name);
                        let prefix = map_ty.map_c_prefix();
                        self.define_var(&id.name, map_ty.clone());
                        self.writeln_indented(&format!(
                            "{} {} = {}_new();",
                            map_ty.to_c(),
                            cname,
                            prefix
                        ));
                        for (k, v) in entries {
                            let (kc, _) = self.emit_expr(k);
                            let (vc, _) = self.emit_expr(v);
                            self.writeln_indented(&format!("{}_set(&{}, {}, {});", prefix, cname, kc, vc));
                        }
                        return;
                    }
                }

                // Dynamic list literal initialization: `xs := [1, 2, 3]`
                if let ExprKind::List(items) = &value.kind {
                    if let PatternKind::Ident(id) = &pattern.kind {
                        let explicit_elem = ty.as_ref().and_then(|t| match CType::from_ast(t, &self.enum_names) {
                            CType::List(e) => Some(*e),
                            _ => None,
                        });
                        let mut emitted = Vec::new();
                        let mut elem_ty = explicit_elem.unwrap_or(CType::I64);
                        for (i, item) in items.iter().enumerate() {
                            let (c, t) = self.emit_expr(item);
                            if i == 0 && ty.is_none() {
                                elem_ty = t;
                            }
                            emitted.push(c);
                        }
                        let list_ty = CType::List(Box::new(elem_ty.clone()));
                        let cname = Self::c_ident(&id.name);
                        let ltype = CType::list_c_name(&elem_ty);
                        self.define_var(&id.name, list_ty);
                        self.writeln_indented(&format!(
                            "{0} {1} = {0}_new({2});",
                            ltype,
                            cname,
                            emitted.len().max(4)
                        ));
                        for item_c in emitted {
                            if elem_ty.is_int()
                                || elem_ty.is_float()
                                || matches!(elem_ty, CType::Bool | CType::Char)
                            {
                                self.writeln_indented(&format!(
                                    "{}_push(&{}, ({})({}));",
                                    ltype,
                                    cname,
                                    elem_ty.to_c(),
                                    item_c
                                ));
                            } else {
                                self.writeln_indented(&format!(
                                    "{}_push(&{}, {});",
                                    ltype, cname, item_c
                                ));
                            }
                        }
                        return;
                    }
                }

                let (expr_code, inferred_ty) = self.emit_expr(value);
                let final_ty = ty
                    .as_ref()
                    .map(|t| CType::from_ast(t, &self.enum_names))
                    .unwrap_or(inferred_ty);
                if let PatternKind::Ident(id) = &pattern.kind {
                    self.define_var(&id.name, final_ty.clone());
                    self.writeln_indented(&format!(
                        "{} {} = {};",
                        final_ty.to_c(),
                        Self::c_ident(&id.name),
                        expr_code
                    ));
                } else if matches!(pattern.kind, PatternKind::Wildcard) {
                    if !expr_code.is_empty() {
                        self.writeln_indented(&format!("(void)({});", expr_code));
                    }
                } else {
                    self.error("tuple destructuring in native codegen", stmt.span);
                }
            }
            StmtKind::Assign { target, op, value } => {
                if let ExprKind::Index { object, index } = &target.kind {
                    let (oc, ot) = self.emit_expr(object);
                    let (ic, _) = self.emit_expr(index);
                    let (rc, _) = self.emit_expr(value);
                    if let CType::Map(_, _) = ot {
                        let prefix = ot.map_c_prefix();
                        match op {
                            AssignOp::Assign => {
                                self.writeln_indented(&format!(
                                    "{}_set(&{}, {}, {});",
                                    prefix, oc, ic, rc
                                ));
                            }
                            _ => {
                                let bin_op = match op {
                                    AssignOp::AddAssign => "+",
                                    AssignOp::SubAssign => "-",
                                    AssignOp::MulAssign => "*",
                                    AssignOp::DivAssign => "/",
                                    AssignOp::ModAssign => "%",
                                    AssignOp::Assign => "+",
                                };
                                let key_tmp = self.next_tmp("mk");
                                let key_ty = if prefix == "az_map_str_i64" {
                                    "const char*"
                                } else {
                                    "int64_t"
                                };
                                self.writeln_indented(&format!("{} {} = {};", key_ty, key_tmp, ic));
                                self.writeln_indented(&format!(
                                    "{0}_set(&{1}, {2}, {0}_get(&{1}, {2}, 0) {3} ({4}));",
                                    prefix, oc, key_tmp, bin_op, rc
                                ));
                            }
                        }
                        return;
                    }
                    if matches!(ot, CType::List(_)) {
                        self.writeln_indented(&format!(
                            "{}.data[{}] {} {};",
                            oc,
                            ic,
                            op.as_str(),
                            rc
                        ));
                    } else {
                        self.writeln_indented(&format!("{}[{}] {} {};", oc, ic, op.as_str(), rc));
                    }
                    return;
                }
                let (lhs, lt) = self.emit_expr(target);
                let (rhs, _) = self.emit_expr(value);
                if matches!(op, AssignOp::DivAssign) && !lt.is_float() {
                    let div_fn = if matches!(lt, CType::U64 | CType::USize) {
                        "az_div_u64"
                    } else {
                        "az_div_i64"
                    };
                    self.writeln_indented(&format!("{} = {}({}, {});", lhs, div_fn, lhs, rhs));
                } else if matches!(op, AssignOp::ModAssign) && !lt.is_float() {
                    let mod_fn = if matches!(lt, CType::U64 | CType::USize) {
                        "az_mod_u64"
                    } else {
                        "az_mod_i64"
                    };
                    self.writeln_indented(&format!("{} = {}({}, {});", lhs, mod_fn, lhs, rhs));
                } else {
                    self.writeln_indented(&format!("{} {} {};", lhs, op.as_str(), rhs));
                }
            }
            StmtKind::Return(opt_expr) => {
                if let Some(e) = opt_expr {
                    let (code, _) = self.emit_expr(e);
                    self.writeln_indented(&format!("return {};", code));
                } else {
                    self.writeln_indented("return;");
                }
            }
            StmtKind::Break(_) => self.writeln_indented("break;"),
            StmtKind::Continue => self.writeln_indented("continue;"),
            StmtKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            } => self.emit_if_stmt(condition, then_block, elif_branches, else_block, false),
            StmtKind::While { condition, body } => {
                let (cond, _) = self.emit_expr(condition);
                self.writeln_indented(&format!("while ({}) {{", cond));
                self.indent += 1;
                self.push_scope();
                for s in &body.stmts {
                    self.emit_stmt(s);
                }
                self.pop_scope();
                self.indent -= 1;
                self.writeln_indented("}");
            }
            StmtKind::For {
                pattern,
                iter,
                body,
            } => {
                let var_name = match &pattern.kind {
                    PatternKind::Ident(id) => id.name.clone(),
                    PatternKind::Wildcard => self.next_tmp("i"),
                    _ => {
                        self.error("complex `for` pattern in native codegen", pattern.span);
                        return;
                    }
                };
                if let ExprKind::Range {
                    start,
                    end,
                    inclusive,
                } = &iter.kind
                {
                    let s_code = start
                        .as_ref()
                        .map(|e| self.emit_expr(e).0)
                        .unwrap_or_else(|| "0".into());
                    let e_code = end
                        .as_ref()
                        .map(|e| self.emit_expr(e).0)
                        .unwrap_or_else(|| "0".into());
                    let cmp = if *inclusive { "<=" } else { "<" };
                    let cname = Self::c_ident(&var_name);
                    let end_tmp = self.next_tmp("end");
                    self.writeln_indented(&format!(
                        "for (int64_t {} = {}, {} = {}; {} {} {}; ++{}) {{",
                        cname, s_code, end_tmp, e_code, cname, cmp, end_tmp, cname
                    ));
                    self.indent += 1;
                    self.push_scope();
                    self.define_var(&var_name, CType::I64);
                    for s in &body.stmts {
                        self.emit_stmt(s);
                    }
                    self.pop_scope();
                    self.indent -= 1;
                    self.writeln_indented("}");
                } else if let ExprKind::List(items) = &iter.kind {
                    if items.is_empty() {
                        return;
                    }
                    let mut elems = Vec::new();
                    let mut elem_ty = CType::I64;
                    for (i, it) in items.iter().enumerate() {
                        let (c, t) = self.emit_expr(it);
                        if i == 0 {
                            elem_ty = t;
                        }
                        elems.push(c);
                    }
                    let arr_name = self.next_tmp("arr");
                    let idx_name = self.next_tmp("idx");
                    self.writeln_indented(&format!(
                        "{} {}[] = {{ {} }};",
                        elem_ty.to_c(),
                        arr_name,
                        elems.join(", ")
                    ));
                    self.writeln_indented(&format!(
                        "for (size_t {} = 0; {} < {}; ++{}) {{",
                        idx_name,
                        idx_name,
                        elems.len(),
                        idx_name
                    ));
                    self.indent += 1;
                    self.push_scope();
                    self.define_var(&var_name, elem_ty.clone());
                    self.writeln_indented(&format!(
                        "{} {} = {}[{}];",
                        elem_ty.to_c(),
                        Self::c_ident(&var_name),
                        arr_name,
                        idx_name
                    ));
                    for s in &body.stmts {
                        self.emit_stmt(s);
                    }
                    self.pop_scope();
                    self.indent -= 1;
                    self.writeln_indented("}");
                } else {
                    // Dynamic `AzList_*` or `str` iteration (evaluate iterable once!)
                    let (iter_code, iter_ty) = self.emit_expr(iter);
                    if let CType::List(elem_ty) = iter_ty {
                        let list_tmp = self.next_tmp("list");
                        let idx_name = self.next_tmp("idx");
                        self.writeln_indented(&format!(
                            "{} {} = {};",
                            CType::list_c_name(&elem_ty),
                            list_tmp,
                            iter_code
                        ));
                        self.writeln_indented(&format!(
                            "for (int64_t {} = 0; {} < {}.len; ++{}) {{",
                            idx_name, idx_name, list_tmp, idx_name
                        ));
                        self.indent += 1;
                        self.push_scope();
                        self.define_var(&var_name, (*elem_ty).clone());
                        self.writeln_indented(&format!(
                            "{} {} = {}.data[{}];",
                            elem_ty.to_c(),
                            Self::c_ident(&var_name),
                            list_tmp,
                            idx_name
                        ));
                        for s in &body.stmts {
                            self.emit_stmt(s);
                        }
                        self.pop_scope();
                        self.indent -= 1;
                        self.writeln_indented("}");
                    } else if matches!(iter_ty, CType::Str) {
                        let str_tmp = self.next_tmp("str");
                        let len_tmp = self.next_tmp("slen");
                        let idx_name = self.next_tmp("idx");
                        self.writeln_indented(&format!("const char* {} = {};", str_tmp, iter_code));
                        self.writeln_indented(&format!(
                            "int64_t {} = az_str_len({});",
                            len_tmp, str_tmp
                        ));
                        self.writeln_indented(&format!(
                            "for (int64_t {} = 0; {} < {}; ++{}) {{",
                            idx_name, idx_name, len_tmp, idx_name
                        ));
                        self.indent += 1;
                        self.push_scope();
                        self.define_var(&var_name, CType::Char);
                        self.writeln_indented(&format!(
                            "int32_t {} = (int32_t)(uint8_t){}[{}];",
                            Self::c_ident(&var_name),
                            str_tmp,
                            idx_name
                        ));
                        for s in &body.stmts {
                            self.emit_stmt(s);
                        }
                        self.pop_scope();
                        self.indent -= 1;
                        self.writeln_indented("}");
                    } else {
                        self.error("unsupported iterable in native `for`", iter.span);
                    }
                }
            }
            StmtKind::With { expr, alias, body } => {
                let is_arena = matches!(&expr.kind, ExprKind::Ident(id) if id.name == "arena");
                if is_arena {
                    let aname = alias
                        .as_ref()
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| self.next_tmp("arena"));
                    let cname = Self::c_ident(&aname);
                    self.writeln_indented("{");
                    self.indent += 1;
                    self.push_scope();
                    self.define_var(&aname, CType::Arena);
                    self.writeln_indented(&format!(
                        "AzArena {} = az_arena_new(4 * 1024 * 1024);",
                        cname
                    ));
                    for s in &body.stmts {
                        self.emit_stmt(s);
                    }
                    self.writeln_indented(&format!("az_arena_free(&{});", cname));
                    self.pop_scope();
                    self.indent -= 1;
                    self.writeln_indented("}");
                } else {
                    self.error("only `with arena` is supported in native AOT mode", stmt.span);
                }
            }
            StmtKind::Match { subject, arms } => self.emit_match_stmt(subject, arms, false),
            StmtKind::ExprStmt(expr) => {
                if let ExprKind::Call { callee, args } = &expr.kind {
                    if let ExprKind::Ident(id) = &callee.kind {
                        if id.name == "print" {
                            self.emit_print_stmt(args);
                            return;
                        }
                    }
                }
                let (code, _) = self.emit_expr(expr);
                if !code.is_empty() {
                    self.writeln_indented(&format!("{};", code));
                }
            }
            _ => {}
        }
    }

    fn build_match_cond(
        &mut self,
        pattern: &Pattern,
        subj_var: &str,
        subj_ty: &CType,
        guard: &Option<Expr>,
    ) -> (String, Vec<(String, CType, String)>) {
        let mut bindings = Vec::new();
        let base_cond = match &pattern.kind {
            PatternKind::Wildcard => "true".to_string(),
            PatternKind::Ident(id) => {
                bindings.push((id.name.clone(), subj_ty.clone(), subj_var.to_string()));
                "true".to_string()
            }
            PatternKind::Literal(lit) => {
                let (lc, _) = self.emit_literal(lit);
                if matches!(subj_ty, CType::Str) {
                    format!("(az_str_cmp({}, {}) == 0)", subj_var, lc)
                } else {
                    format!("({} == {})", subj_var, lc)
                }
            }
            PatternKind::Variant { path, fields } => {
                let vname = path.last().map(|p| p.name.clone()).unwrap_or_default();

                // Native `Result` match: `Ok(v)` / `Err(e)`
                if let CType::Result(ok_ty) = subj_ty {
                    if vname == "Ok" {
                        if let Some(sub) = fields.first() {
                            let access = match ok_ty.as_ref() {
                                CType::F64 => format!("{}.ok_f64", subj_var),
                                CType::Str => format!("{}.ok_str", subj_var),
                                CType::File => format!("((AzFile*){}.ok_ptr)", subj_var),
                                CType::Struct(sn) => format!("(*(Az_{}*){}.ok_ptr)", sn, subj_var),
                                CType::StructPtr(sn) => format!("((Az_{}*){}.ok_ptr)", sn, subj_var),
                                CType::List(el) => format!(
                                    "(*({}*){}.ok_ptr)",
                                    CType::list_c_name(el),
                                    subj_var
                                ),
                                _ => format!("{}.ok_i64", subj_var),
                            };
                            if let PatternKind::Ident(id) = &sub.kind {
                                bindings.push((id.name.clone(), (**ok_ty).clone(), access));
                            }
                        }
                        return (format!("({}.is_ok)", subj_var), bindings);
                    } else if vname == "Err" {
                        if let Some(sub) = fields.first() {
                            if let PatternKind::Ident(id) = &sub.kind {
                                bindings.push((
                                    id.name.clone(),
                                    CType::Str,
                                    format!("{}.err", subj_var),
                                ));
                            }
                        }
                        return (format!("(!{}.is_ok)", subj_var), bindings);
                    }
                }

                let enum_name = match subj_ty {
                    CType::Enum(en) => en.clone(),
                    _ => path.first().map(|p| p.name.clone()).unwrap_or_default(),
                };
                let mut conds = vec![format!(
                    "({}.tag == Az_{}_Tag_{})",
                    subj_var, enum_name, vname
                )];
                let ftys = self
                    .enums
                    .get(&enum_name)
                    .and_then(|em| em.variants.iter().find(|(vn, _)| vn == &vname))
                    .map(|(_, ts)| ts.clone())
                    .unwrap_or_default();

                for (i, sub) in fields.iter().enumerate() {
                    let access = format!("{}.as.{}.f{}", subj_var, vname, i);
                    let fty = ftys.get(i).cloned().unwrap_or(CType::I64);
                    match &sub.kind {
                        PatternKind::Ident(id) => {
                            bindings.push((id.name.clone(), fty, access));
                        }
                        PatternKind::Literal(lit) => {
                            let (lc, _) = self.emit_literal(lit);
                            conds.push(format!("({} == {})", access, lc));
                        }
                        PatternKind::Wildcard => {}
                        _ => {}
                    }
                }
                conds.join(" && ")
            }
            _ => "true".to_string(),
        };

        if let Some(g) = guard {
            self.push_scope();
            for (bn, bt, _) in &bindings {
                self.define_var(bn, bt.clone());
            }
            let (gcode, _) = self.emit_expr(g);
            self.pop_scope();
            let mut inlined_guard = gcode;
            for (bn, _, bexpr) in &bindings {
                inlined_guard = inlined_guard.replace(bn, bexpr);
            }
            (format!("({}) && ({})", base_cond, inlined_guard), bindings)
        } else {
            (base_cond, bindings)
        }
    }

    fn emit_print_stmt(&mut self, args: &[CallArg]) {
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                self.writeln_indented("putchar(' ');");
            }
            let (code, ty) = self.emit_expr(&arg.value);
            match ty {
                CType::I64 => self.writeln_indented(&format!("az_print_i64({});", code)),
                CType::I32 | CType::U8 | CType::U32 => {
                    self.writeln_indented(&format!("az_print_i64((int64_t)({}));", code))
                }
                CType::U64 | CType::USize => self.writeln_indented(&format!(
                    "printf(\"%llu\", (unsigned long long)({}));",
                    code
                )),
                CType::F64 => self.writeln_indented(&format!("az_print_f64({});", code)),
                CType::Bool => self.writeln_indented(&format!("az_print_bool({});", code)),
                CType::Str | CType::Ptr(_) => {
                    self.writeln_indented(&format!("az_print_str({});", code))
                }
                CType::Char => self.writeln_indented(&format!("az_print_char({});", code)),
                _ => self.writeln_indented(&format!("printf(\"<value>\"); /* {} */", code)),
            }
        }
        self.writeln_indented("putchar('\\n');");
    }

    fn emit_literal(&self, lit: &Literal) -> (String, CType) {
        match lit {
            Literal::Int(v) => (format!("{}LL", v), CType::I64),
            Literal::UInt(v) => (format!("{}ULL", v), CType::U64),
            Literal::Float(v) => {
                let s = if v.fract() == 0.0 {
                    format!("{:.1}", v)
                } else {
                    v.to_string()
                };
                (s, CType::F64)
            }
            Literal::Bool(b) => (if *b { "true" } else { "false" }.into(), CType::Bool),
            Literal::Nil => ("NULL".into(), CType::Ptr(Box::new(CType::Void))),
            Literal::Str(s) => (Self::escape_c_str(s), CType::Str),
            Literal::Char(c) => (format!("(int32_t){}", *c as u32), CType::Char),
        }
    }

    fn emit_expr(&mut self, expr: &Expr) -> (String, CType) {
        match &expr.kind {
            ExprKind::Literal(lit) => self.emit_literal(lit),
            ExprKind::InterpString(parts) => {
                let mut fmt_str = String::new();
                let mut fmt_args = Vec::new();
                for part in parts {
                    match part {
                        StringPart::Text(t) => {
                            fmt_str.push_str(&t.replace('%', "%%"));
                        }
                        StringPart::Expr(sub) => {
                            let (code, ty) = self.emit_expr(sub);
                            fmt_str.push_str(ty.printf_spec());
                            match ty {
                                CType::I64 => fmt_args.push(format!("(long long)({})", code)),
                                CType::U64 | CType::USize => {
                                    fmt_args.push(format!("(unsigned long long)({})", code))
                                }
                                CType::U32 => fmt_args.push(format!("(unsigned int)({})", code)),
                                CType::F64 => fmt_args.push(format!("az_fmt_f64((double)({}))", code)),
                                CType::Bool => {
                                    fmt_args.push(format!("(({}) ? \"true\" : \"false\")", code))
                                }
                                _ => fmt_args.push(code),
                            }
                        }
                    }
                }
                if fmt_args.is_empty() {
                    (Self::escape_c_str(&fmt_str), CType::Str)
                } else {
                    (
                        format!(
                            "az_fmt({}, {})",
                            Self::escape_c_str(&fmt_str),
                            fmt_args.join(", ")
                        ),
                        CType::Str,
                    )
                }
            }
            ExprKind::Ident(id) => {
                let ty = self.lookup_var(&id.name).cloned().unwrap_or(CType::I64);
                (Self::c_ident(&id.name), ty)
            }
            ExprKind::SelfRef => {
                let ty = match &self.current_self_type {
                    Some(t) if self.current_self_is_ptr => CType::StructPtr(t.clone()),
                    Some(t) => CType::Struct(t.clone()),
                    None => CType::I64,
                };
                ("self".into(), ty)
            }
            ExprKind::Unary { op, operand } => {
                let (c, t) = self.emit_expr(operand);
                match op {
                    UnaryOp::Neg => (format!("(-({}))", c), t),
                    UnaryOp::Not => (format!("(!({}))", c), CType::Bool),
                    UnaryOp::BitNot => (format!("(~({}))", c), CType::I64),
                }
            }
            ExprKind::Binary { left, op, right } => {
                // Pipe operator `lhs |> f(a)` -> `f(lhs, a)`; `lhs |> f` -> `f(lhs)`
                if matches!(op, BinaryOp::Pipe) {
                    return match &right.kind {
                        ExprKind::Call { callee, args } => {
                            let mut all = Vec::with_capacity(args.len() + 1);
                            all.push(CallArg {
                                name: None,
                                value: (**left).clone(),
                                span: left.span,
                            });
                            all.extend(args.iter().cloned());
                            self.emit_call(callee, &all, expr.span)
                        }
                        _ => {
                            let arg = CallArg {
                                name: None,
                                value: (**left).clone(),
                                span: left.span,
                            };
                            self.emit_call(right, &[arg], expr.span)
                        }
                    };
                }

                // Optional coalescing `opt ?? fallback`
                if matches!(op, BinaryOp::Coalesce) {
                    let (lc, lt) = self.emit_expr(left);
                    let (rc, rt) = self.emit_expr(right);
                    if matches!(lt, CType::OptInt) {
                        let tmp = self.next_tmp("opt");
                        self.writeln_indented(&format!("AzOptInt {} = {};", tmp, lc));
                        return (
                            format!("({}.has_val ? {}.val : ({}))", tmp, tmp, rc),
                            CType::I64,
                        );
                    }
                    return (format!("(({}) ? ({}) : ({}))", lc, lc, rc), rt);
                }

                let (lc, lt) = self.emit_expr(left);
                let (rc, rt) = self.emit_expr(right);
                match op {
                    BinaryOp::Add if matches!(lt, CType::Str) && matches!(rt, CType::Str) => {
                        (format!("az_str_concat({}, {})", lc, rc), CType::Str)
                    }
                    BinaryOp::Pow => {
                        if lt.is_float() || rt.is_float() {
                            (format!("pow((double)({}), (double)({}))", lc, rc), CType::F64)
                        } else {
                            (format!("az_pow_i64({}, {})", lc, rc), CType::I64)
                        }
                    }
                    BinaryOp::And => (format!("(({}) && ({}))", lc, rc), CType::Bool),
                    BinaryOp::Or => (format!("(({}) || ({}))", lc, rc), CType::Bool),
                    BinaryOp::Eq
                    | BinaryOp::Ne
                    | BinaryOp::Lt
                    | BinaryOp::Le
                    | BinaryOp::Gt
                    | BinaryOp::Ge => {
                        if matches!(lt, CType::Str) && matches!(rt, CType::Str) {
                            let cmp = format!("az_str_cmp({}, {}) {} 0", lc, rc, op.as_str());
                            (format!("({})", cmp), CType::Bool)
                        } else if lt == CType::U64 && rt == CType::U64 {
                            (
                                format!("((uint64_t)({}) {} (uint64_t)({}))", lc, op.as_str(), rc),
                                CType::Bool,
                            )
                        } else if lt == CType::U64 && rt.is_int() && !matches!(rt, CType::USize) {
                            (
                                format!(
                                    "(az_cmp_u64_i64((uint64_t)({}), (int64_t)({})) {} 0)",
                                    lc, rc, op.as_str()
                                ),
                                CType::Bool,
                            )
                        } else if rt == CType::U64 && lt.is_int() && !matches!(lt, CType::USize) {
                            (
                                format!(
                                    "(az_cmp_i64_u64((int64_t)({}), (uint64_t)({})) {} 0)",
                                    lc, rc, op.as_str()
                                ),
                                CType::Bool,
                            )
                        } else {
                            (format!("(({}) {} ({}))", lc, op.as_str(), rc), CType::Bool)
                        }
                    }
                    BinaryOp::IntDiv => {
                        if lt.is_float() || rt.is_float() {
                            (
                                format!("az_idiv_f64((double)({}), (double)({}))", lc, rc),
                                CType::I64,
                            )
                        } else if lt == CType::U64 || rt == CType::U64 {
                            (
                                format!("az_div_u64((uint64_t)({}), (uint64_t)({}))", lc, rc),
                                CType::U64,
                            )
                        } else {
                            (
                                format!("az_idiv_i64((int64_t)({}), (int64_t)({}))", lc, rc),
                                CType::I64,
                            )
                        }
                    }
                    BinaryOp::Div => {
                        if lt.is_float() || rt.is_float() {
                            (format!("az_div_f64((double)({}), (double)({}))", lc, rc), CType::F64)
                        } else if lt == CType::U64 || rt == CType::U64 {
                            (
                                format!("az_div_u64((uint64_t)({}), (uint64_t)({}))", lc, rc),
                                CType::U64,
                            )
                        } else {
                            (
                                format!("az_div_i64((int64_t)({}), (int64_t)({}))", lc, rc),
                                CType::I64,
                            )
                        }
                    }
                    BinaryOp::Mod => {
                        if lt.is_float() || rt.is_float() {
                            (
                                format!("fmod((double)({}), (double)({}))", lc, rc),
                                CType::F64,
                            )
                        } else if lt == CType::U64 || rt == CType::U64 {
                            (
                                format!("az_mod_u64((uint64_t)({}), (uint64_t)({}))", lc, rc),
                                CType::U64,
                            )
                        } else {
                            (
                                format!("az_mod_i64((int64_t)({}), (int64_t)({}))", lc, rc),
                                CType::I64,
                            )
                        }
                    }
                    _ => {
                        if lt.is_float() || rt.is_float() {
                            (format!("(({}) {} ({}))", lc, op.as_str(), rc), CType::F64)
                        } else if lt == CType::U64 || rt == CType::U64 {
                            (
                                format!("((uint64_t)({}) {} (uint64_t)({}))", lc, op.as_str(), rc),
                                CType::U64,
                            )
                        } else {
                            (format!("(({}) {} ({}))", lc, op.as_str(), rc), CType::I64)
                        }
                    }
                }
            }
            ExprKind::Try(inner) => {
                let (ic, it) = self.emit_expr(inner);
                if let CType::Result(ok_ty) = it {
                    let tmp = self.next_tmp("try");
                    self.writeln_indented(&format!("AzResult {} = {};", tmp, ic));
                    if matches!(self.current_fn_ret, CType::Result(_)) {
                        self.writeln_indented(&format!("if (!{0}.is_ok) return {0};", tmp));
                    } else {
                        self.writeln_indented(&format!(
                            "if (!{0}.is_ok) {{ fflush(stdout); fprintf(stderr, \"uncaught Err: %s\\n\", {0}.err ? {0}.err : \"\"); exit(1); }}",
                            tmp
                        ));
                    }
                    let field = match ok_ty.as_ref() {
                        CType::F64 => format!("{}.ok_f64", tmp),
                        CType::Str => format!("{}.ok_str", tmp),
                        CType::File => format!("((AzFile*){}.ok_ptr)", tmp),
                        CType::Struct(sn) => format!("(*(Az_{}*){}.ok_ptr)", sn, tmp),
                        CType::StructPtr(sn) => format!("((Az_{}*){}.ok_ptr)", sn, tmp),
                        CType::List(el) => format!("(*({}*){}.ok_ptr)", CType::list_c_name(el), tmp),
                        CType::Void => "(int64_t)0".into(),
                        _ => format!("{}.ok_i64", tmp),
                    };
                    (field, *ok_ty)
                } else {
                    (ic, it)
                }
            }
            ExprKind::Field { object, field } => {
                if let ExprKind::Ident(id) = &object.kind {
                    if id.name == "math" && matches!(field.name.as_str(), "pi" | "PI") {
                        return ("3.14159265358979323846".into(), CType::F64);
                    }
                    if id.name == "math" && matches!(field.name.as_str(), "e" | "E") {
                        return ("2.71828182845904523536".into(), CType::F64);
                    }
                    if self.enums.contains_key(&id.name) {
                        return (
                            format!("az_enum_{}_{}()", id.name, field.name),
                            CType::Enum(id.name.clone()),
                        );
                    }
                }
                let (oc, ot) = self.emit_expr(object);
                match ot {
                    CType::Arena if field.name == "count" => {
                        (format!("{}.count", oc), CType::I64)
                    }
                    CType::List(_) | CType::Map(_, _) if field.name == "len" => {
                        (format!("{}.len", oc), CType::I64)
                    }
                    CType::Struct(sname) => {
                        let fty = self
                            .structs
                            .get(&sname)
                            .and_then(|m| m.fields.iter().find(|(n, _, _)| n == &field.name))
                            .map(|(_, t, _)| t.clone())
                            .unwrap_or(CType::I64);
                        (format!("{}.{}", oc, Self::c_ident(&field.name)), fty)
                    }
                    CType::StructPtr(sname) => {
                        let fty = self
                            .structs
                            .get(&sname)
                            .and_then(|m| m.fields.iter().find(|(n, _, _)| n == &field.name))
                            .map(|(_, t, _)| t.clone())
                            .unwrap_or(CType::I64);
                        (format!("{}->{}", oc, Self::c_ident(&field.name)), fty)
                    }
                    CType::Str if matches!(field.name.as_str(), "len" | "byte_len") => {
                        (format!("az_str_len({})", oc), CType::I64)
                    }
                    _ => (format!("{}.{}", oc, Self::c_ident(&field.name)), CType::I64),
                }
            }
            ExprKind::Call { callee, args } => self.emit_call(callee, args, expr.span),
            ExprKind::Index { object, index } => {
                let (oc, ot) = self.emit_expr(object);
                let (ic, _) = self.emit_expr(index);
                match &ot {
                    CType::List(elem_ty) => (format!("{}.data[{}]", oc, ic), (**elem_ty).clone()),
                    CType::Map(_, val_ty) => {
                        let prefix = ot.map_c_prefix();
                        (format!("{}_get(&{}, {}, 0)", prefix, oc, ic), (**val_ty).clone())
                    }
                    CType::Str => (
                        format!("(int32_t)az_str_byte_at({}, {})", oc, ic),
                        CType::Char,
                    ),
                    _ => (format!("{}[{}]", oc, ic), CType::I64),
                }
            }
            ExprKind::Map(entries) => {
                let (k_ty, v_ty) = if let Some((k0, v0)) = entries.first() {
                    let (_, kt) = self.emit_expr(k0);
                    let (_, vt) = self.emit_expr(v0);
                    (kt, vt)
                } else {
                    (CType::I64, CType::I64)
                };
                let map_ty = CType::Map(Box::new(k_ty), Box::new(v_ty));
                let prefix = map_ty.map_c_prefix();
                let tmp = self.next_tmp("map");
                self.writeln_indented(&format!("{} {} = {}_new();", map_ty.to_c(), tmp, prefix));
                for (k, v) in entries {
                    let (kc, _) = self.emit_expr(k);
                    let (vc, _) = self.emit_expr(v);
                    self.writeln_indented(&format!("{}_set(&{}, {}, {});", prefix, tmp, kc, vc));
                }
                (tmp, map_ty)
            }
            ExprKind::List(items) => {
                let mut emitted = Vec::new();
                let mut elem_ty = CType::I64;
                for (i, item) in items.iter().enumerate() {
                    let (c, t) = self.emit_expr(item);
                    if i == 0 {
                        elem_ty = t;
                    }
                    emitted.push(c);
                }
                let list_ty = CType::List(Box::new(elem_ty.clone()));
                let ltype = CType::list_c_name(&elem_ty);
                let tmp = self.next_tmp("list");
                self.writeln_indented(&format!(
                    "{0} {1} = {0}_new({2});",
                    ltype,
                    tmp,
                    emitted.len().max(4)
                ));
                for item_c in emitted {
                    if elem_ty.is_int()
                        || elem_ty.is_float()
                        || matches!(elem_ty, CType::Bool | CType::Char)
                    {
                        self.writeln_indented(&format!(
                            "{}_push(&{}, ({})({}));",
                            ltype,
                            tmp,
                            elem_ty.to_c(),
                            item_c
                        ));
                    } else {
                        self.writeln_indented(&format!("{}_push(&{}, {});", ltype, tmp, item_c));
                    }
                }
                (tmp, list_ty)
            }
            ExprKind::Block(block) => {
                self.push_scope();
                let len = block.stmts.len();
                let mut out = ("0".into(), CType::Void);
                for (idx, s) in block.stmts.iter().enumerate() {
                    if idx + 1 == len {
                        if let StmtKind::ExprStmt(e) = &s.kind {
                            out = self.emit_expr(e);
                            continue;
                        }
                    }
                    self.emit_stmt(s);
                }
                self.pop_scope();
                out
            }
            ExprKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            } => {
                let tail_expr = |this: &mut Self, blk: &Block| {
                    blk.stmts
                        .last()
                        .and_then(|s| match &s.kind {
                            StmtKind::ExprStmt(e) => Some(this.emit_expr(e)),
                            _ => None,
                        })
                        .unwrap_or_else(|| ("0".into(), CType::I64))
                };
                let (cc, _) = self.emit_expr(condition);
                let (tc, tt) = tail_expr(self, then_block);
                let mut acc = else_block
                    .as_ref()
                    .map(|b| tail_expr(self, b).0)
                    .unwrap_or_else(|| "0".into());
                for (ec, eb) in elif_branches.iter().rev() {
                    let (ecc, _) = self.emit_expr(ec);
                    let (ebc, _) = tail_expr(self, eb);
                    acc = format!("(({}) ? ({}) : ({}))", ecc, ebc, acc);
                }
                (format!("(({}) ? ({}) : ({}))", cc, tc, acc), tt)
            }
            ExprKind::Unsafe(block) => {
                let mut parts = Vec::new();
                for s in &block.stmts {
                    if let StmtKind::ExprStmt(e) = &s.kind {
                        parts.push(self.emit_expr(e).0);
                    }
                }
                (format!("({{ {}; }})", parts.join("; ")), CType::I64)
            }
            _ => {
                self.error("expression kind not yet lowered in native AOT mode", expr.span);
                ("0".into(), CType::I64)
            }
        }
    }

    fn emit_call(&mut self, callee: &Expr, args: &[CallArg], span: Span) -> (String, CType) {
        if let ExprKind::Field { object, field } = &callee.kind {
            if let ExprKind::Ident(ns) = &object.kind {
                match (ns.name.as_str(), field.name.as_str()) {
                    ("time", "ms" | "now_ms") => return ("az_time_ms()".into(), CType::I64),
                    ("time", "now") => return ("az_time_now()".into(), CType::F64),
                    ("time", "sleep") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        return (format!("az_time_sleep({})", a), CType::Void);
                    }
                    ("math", "sqrt") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        return (format!("sqrt((double)({}))", a), CType::F64);
                    }
                    ("math", "pow") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        let (b, _) = self.emit_expr(&args[1].value);
                        return (format!("pow((double)({}), (double)({}))", a, b), CType::F64);
                    }
                    ("math", "sin") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        return (format!("sin((double)({}))", a), CType::F64);
                    }
                    ("math", "cos") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        return (format!("cos((double)({}))", a), CType::F64);
                    }
                    ("math", "abs") => {
                        let (a, t) = self.emit_expr(&args[0].value);
                        if t.is_float() {
                            return (format!("fabs({})", a), CType::F64);
                        }
                        return (format!("llabs({})", a), CType::I64);
                    }
                    ("math", "floor") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        return (format!("(int64_t)floor((double)({}))", a), CType::I64);
                    }
                    ("math", "ceil") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        return (format!("(int64_t)ceil((double)({}))", a), CType::I64);
                    }
                    ("math", "min") => {
                        let (a, ta) = self.emit_expr(&args[0].value);
                        let (b, _) = self.emit_expr(&args[1].value);
                        return (format!("(({a}) < ({b}) ? ({a}) : ({b}))"), ta);
                    }
                    ("math", "max") => {
                        let (a, ta) = self.emit_expr(&args[0].value);
                        let (b, _) = self.emit_expr(&args[1].value);
                        return (format!("(({a}) > ({b}) ? ({a}) : ({b}))"), ta);
                    }
                    ("math", "log") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        return (format!("log((double)({}))", a), CType::F64);
                    }
                    ("math", "log2") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        return (format!("log2((double)({}))", a), CType::F64);
                    }
                    ("math", "log10") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        return (format!("log10((double)({}))", a), CType::F64);
                    }
                    ("math", "exp") => {
                        let (a, _) = self.emit_expr(&args[0].value);
                        return (format!("exp((double)({}))", a), CType::F64);
                    }
                    ("fs", "open") => {
                        let (p, _) = self.emit_expr(&args[0].value);
                        return (
                            format!("az_fs_open({})", p),
                            CType::Result(Box::new(CType::File)),
                        );
                    }
                    ("fs", "read_text" | "read") => {
                        let (p, _) = self.emit_expr(&args[0].value);
                        return (
                            format!("az_fs_read_text({})", p),
                            CType::Result(Box::new(CType::Str)),
                        );
                    }
                    ("fs", "write_text" | "write") => {
                        let (p, _) = self.emit_expr(&args[0].value);
                        let (c, _) = self.emit_expr(&args[1].value);
                        return (
                            format!("az_fs_write_text({}, {})", p, c),
                            CType::Result(Box::new(CType::Void)),
                        );
                    }
                    ("fs", "exists") => {
                        let (p, _) = self.emit_expr(&args[0].value);
                        return (format!("az_fs_exists({})", p), CType::Bool);
                    }
                    ("fs", "remove") => {
                        let (p, _) = self.emit_expr(&args[0].value);
                        return (
                            format!("az_fs_remove({})", p),
                            CType::Result(Box::new(CType::Void)),
                        );
                    }
                    ("os", "args") => {
                        return ("az_os_args()".into(), CType::List(Box::new(CType::Str)));
                    }
                    ("os", "platform") => {
                        return ("az_os_platform()".into(), CType::Str);
                    }
                    _ => {}
                }

                if self.enums.contains_key(&ns.name) {
                    let emitted: Vec<String> =
                        args.iter().map(|a| self.emit_expr(&a.value).0).collect();
                    return (
                        format!("az_enum_{}_{}({})", ns.name, field.name, emitted.join(", ")),
                        CType::Enum(ns.name.clone()),
                    );
                }
            }

            let (obj_code, obj_ty) = self.emit_expr(object);

            // File streaming methods `.read_line()`, `.close()`
            if matches!(obj_ty, CType::File) {
                match field.name.as_str() {
                    "read_line" => return (format!("az_file_read_line({})", obj_code), CType::Str),
                    "close" => return (format!("az_file_close({})", obj_code), CType::Void),
                    _ => {}
                }
            }

            // String methods `.byte_at(i)`, `.slice(s, e)`, `.upper()`, `.lower()`, `.trim()`, etc.
            if matches!(obj_ty, CType::Str) {
                match field.name.as_str() {
                    "byte_at" => {
                        let (i, _) = self.emit_expr(&args[0].value);
                        return (format!("az_str_byte_at({}, {})", obj_code, i), CType::I64);
                    }
                    "slice" => {
                        let (s, _) = self.emit_expr(&args[0].value);
                        let (e, _) = self.emit_expr(&args[1].value);
                        return (format!("az_str_slice({}, {}, {})", obj_code, s, e), CType::Str);
                    }
                    "upper" => return (format!("az_str_upper({})", obj_code), CType::Str),
                    "lower" => return (format!("az_str_lower({})", obj_code), CType::Str),
                    "trim" => return (format!("az_str_trim({})", obj_code), CType::Str),
                    "starts_with" => {
                        let (p, _) = self.emit_expr(&args[0].value);
                        return (format!("az_str_starts_with({}, {})", obj_code, p), CType::Bool);
                    }
                    "ends_with" => {
                        let (p, _) = self.emit_expr(&args[0].value);
                        return (format!("az_str_ends_with({}, {})", obj_code, p), CType::Bool);
                    }
                    "contains" => {
                        let (p, _) = self.emit_expr(&args[0].value);
                        return (format!("az_str_contains({}, {})", obj_code, p), CType::Bool);
                    }
                    "split" => {
                        let (sep, _) = self.emit_expr(&args[0].value);
                        return (
                            format!("az_str_split({}, {})", obj_code, sep),
                            CType::List(Box::new(CType::Str)),
                        );
                    }
                    "replace" => {
                        let (o, _) = self.emit_expr(&args[0].value);
                        let (n, _) = self.emit_expr(&args[1].value);
                        return (format!("az_str_replace({}, {}, {})", obj_code, o, n), CType::Str);
                    }
                    _ => {}
                }
            }

            // Dynamic list methods `.push(v)`, `.pop()`, `.clear()`, `.reverse()`, `.slice(s, e)`
            if let CType::List(elem_ty) = &obj_ty {
                let ltype = CType::list_c_name(elem_ty);
                match field.name.as_str() {
                    "push" => {
                        let (v, _) = self.emit_expr(&args[0].value);
                        if elem_ty.is_int()
                            || elem_ty.is_float()
                            || matches!(elem_ty.as_ref(), CType::Bool | CType::Char)
                        {
                            return (
                                format!("{}_push(&{}, ({})({}))", ltype, obj_code, elem_ty.to_c(), v),
                                CType::Void,
                            );
                        }
                        return (format!("{}_push(&{}, {})", ltype, obj_code, v), CType::Void);
                    }
                    "pop" => {
                        return (
                            format!("{}_pop(&{})", ltype, obj_code),
                            (**elem_ty).clone(),
                        );
                    }
                    "clear" => {
                        return (format!("{}_clear(&{})", ltype, obj_code), CType::Void);
                    }
                    "reverse" => {
                        return (format!("{}_reverse(&{})", ltype, obj_code), CType::Void);
                    }
                    "slice" => {
                        let (s, _) = self.emit_expr(&args[0].value);
                        let (e, _) = self.emit_expr(&args[1].value);
                        return (
                            format!("{}_slice(&{}, {}, {})", ltype, obj_code, s, e),
                            obj_ty.clone(),
                        );
                    }
                    _ => {}
                }
            }

            // Native HashMap methods `.has(k)`, `.get(k, def)`, `.keys()`, `.remove(k)`
            if let CType::Map(k_ty, v_ty) = &obj_ty {
                let prefix = obj_ty.map_c_prefix();
                match field.name.as_str() {
                    "has" => {
                        let (k, _) = self.emit_expr(&args[0].value);
                        return (format!("{}_has(&{}, {})", prefix, obj_code, k), CType::Bool);
                    }
                    "get" => {
                        let (k, _) = self.emit_expr(&args[0].value);
                        let (d, _) = self.emit_expr(&args[1].value);
                        return (
                            format!("{}_get(&{}, {}, {})", prefix, obj_code, k, d),
                            (**v_ty).clone(),
                        );
                    }
                    "keys" => {
                        return (
                            format!("{}_keys(&{})", prefix, obj_code),
                            CType::List(k_ty.clone()),
                        );
                    }
                    "remove" => {
                        let (k, _) = self.emit_expr(&args[0].value);
                        return (format!("{}_remove(&{}, {})", prefix, obj_code, k), CType::Bool);
                    }
                    _ => {}
                }
            }

            // Native Channel methods `.send(v)` and `.recv()`
            if matches!(obj_ty, CType::Chan) {
                match field.name.as_str() {
                    "send" => {
                        let (v, vt) = self.emit_expr(&args[0].value);
                        if matches!(vt, CType::Str) {
                            return (format!("az_chan_send_str({}, {})", obj_code, v), CType::Void);
                        } else {
                            return (format!("az_chan_send_i64({}, {})", obj_code, v), CType::Void);
                        }
                    }
                    "recv" => {
                        return (format!("az_chan_recv_str({})", obj_code), CType::Str);
                    }
                    _ => {}
                }
            }

            // Native Task `.join()`
            if matches!(obj_ty, CType::Task) && field.name == "join" {
                return (format!("az_task_join({})", obj_code), CType::I64);
            }

            // Bump-pointer `arena.alloc(TypeName, args...)`
            if matches!(obj_ty, CType::Arena) && field.name == "alloc" {
                if let Some(first_arg) = args.first() {
                    if let ExprKind::Ident(type_id) = &first_arg.value.kind {
                        if let Some(meta) = self.structs.get(&type_id.name).cloned() {
                            let init = self.emit_struct_literal(&type_id.name, &meta, &args[1..]);
                            let ptr_tmp = self.next_tmp("aptr");
                            let c_struct = format!("Az_{}", type_id.name);
                            self.writeln_indented(&format!(
                                "{0}* {1} = ({0}*)az_arena_alloc_raw(&{2}, sizeof({0}), AZ_ALIGNOF({0}));",
                                c_struct, ptr_tmp, obj_code
                            ));
                            self.writeln_indented(&format!("*{} = {};", ptr_tmp, init));
                            return (ptr_tmp, CType::StructPtr(type_id.name.clone()));
                        }
                    }
                }
                self.error("invalid `arena.alloc(Type, ...)` arguments", span);
                return ("NULL".into(), CType::Ptr(Box::new(CType::Void)));
            }

            // Struct method call `v.dot(other)` / `v.scale(2.0)`
            let struct_name = match &obj_ty {
                CType::Struct(n) | CType::StructPtr(n) => Some(n.clone()),
                _ => None,
            };
            if let Some(sname) = struct_name {
                if let Some(sig) = self.methods.get(&(sname.clone(), field.name.clone())).cloned() {
                    let receiver = match (&obj_ty, sig.self_by_ptr) {
                        (CType::Struct(_), true) => format!("&{}", obj_code),
                        (CType::StructPtr(_), false) => format!("(*{})", obj_code),
                        _ => obj_code,
                    };
                    let mut all_args = vec![receiver];
                    all_args.extend(self.resolve_call_args(&sig, args, true));
                    return (
                        format!("{}({})", sig.c_name, all_args.join(", ")),
                        sig.ret,
                    );
                }
            }
        }

        if let ExprKind::Ident(id) = &callee.kind {
            match id.name.as_str() {
                "assert" => {
                    let cond = self.emit_expr(&args[0].value).0;
                    let msg = args
                        .get(1)
                        .map(|a| self.emit_expr(&a.value).0)
                        .unwrap_or_else(|| "\"assertion failed\"".into());
                    return (format!("az_assert({}, {})", cond, msg), CType::Void);
                }
                "len" => {
                    let (v, vt) = self.emit_expr(&args[0].value);
                    return match vt {
                        CType::Str => (format!("az_str_len({})", v), CType::I64),
                        CType::List(_) | CType::Map(_, _) => (format!("{}.len", v), CType::I64),
                        _ => ("0".into(), CType::I64),
                    };
                }
                "int" => {
                    let (v, vt) = self.emit_expr(&args[0].value);
                    return match vt {
                        CType::Str => (format!("(int64_t)atoll({})", v), CType::I64),
                        _ => (format!("(int64_t)({})", v), CType::I64),
                    };
                }
                "float" => {
                    let (v, vt) = self.emit_expr(&args[0].value);
                    return match vt {
                        CType::Str => (format!("atof({})", v), CType::F64),
                        _ => (format!("(double)({})", v), CType::F64),
                    };
                }
                "str" => {
                    let (v, vt) = self.emit_expr(&args[0].value);
                    return match vt {
                        CType::Str => (v, CType::Str),
                        CType::Bool => (format!("(({}) ? \"true\" : \"false\")", v), CType::Str),
                        CType::Char => (format!("az_chr((int64_t)({}))", v), CType::Str),
                        CType::F64 => (
                            format!("az_str_dup(az_fmt_f64((double)({})))", v),
                            CType::Str,
                        ),
                        CType::U64 | CType::USize => (
                            format!(
                                "az_str_dup(az_fmt(\"%llu\", (unsigned long long)({})))",
                                v
                            ),
                            CType::Str,
                        ),
                        _ => (
                            format!("az_str_dup(az_fmt(\"%lld\", (long long)({})))", v),
                            CType::Str,
                        ),
                    };
                }
                "ord" => {
                    let (v, vt) = self.emit_expr(&args[0].value);
                    return match vt {
                        CType::Str => (format!("az_ord_str({})", v), CType::I64),
                        _ => (format!("(int64_t)({})", v), CType::I64),
                    };
                }
                "chr" => {
                    let (v, _) = self.emit_expr(&args[0].value);
                    return (format!("az_chr((int64_t)({}))", v), CType::Str);
                }
                "bytes_to_str" => {
                    let (v, vt) = self.emit_expr(&args[0].value);
                    return match vt {
                        CType::List(elem) if matches!(elem.as_ref(), CType::U8) => {
                            (format!("az_bytes_u8_to_str({})", v), CType::Str)
                        }
                        _ => (format!("az_bytes_i64_to_str({})", v), CType::Str),
                    };
                }
                "parse_int" => {
                    let s = self.emit_expr(&args[0].value).0;
                    return (format!("az_parse_int({})", s), CType::OptInt);
                }
                "input" => {
                    let prompt = args
                        .first()
                        .map(|a| self.emit_expr(&a.value).0)
                        .unwrap_or_else(|| "\"\"".into());
                    return (format!("az_input({})", prompt), CType::Str);
                }
                "Ok" => {
                    let (v, vt) = self.emit_expr(&args[0].value);
                    let call = match &vt {
                        CType::F64 => format!("az_ok_f64({})", v),
                        CType::Str => format!("az_ok_str({})", v),
                        CType::File => format!("az_ok_ptr((void*)({}))", v),
                        CType::Struct(sname) => {
                            let tmp = self.next_tmp("okb");
                            self.writeln_indented(&format!("Az_{} {} = {};", sname, tmp, v));
                            format!("az_ok_box(sizeof(Az_{}), &{})", sname, tmp)
                        }
                        CType::List(elem) => {
                            let ltype = CType::list_c_name(elem);
                            let tmp = self.next_tmp("okb");
                            self.writeln_indented(&format!("{} {} = {};", ltype, tmp, v));
                            format!("az_ok_box(sizeof({}), &{})", ltype, tmp)
                        }
                        _ => format!("az_ok_i64({})", v),
                    };
                    return (call, CType::Result(Box::new(vt)));
                }
                "Err" => {
                    let (v, _) = self.emit_expr(&args[0].value);
                    return (
                        format!("az_err_str({})", v),
                        CType::Result(Box::new(CType::I64)),
                    );
                }
                "chan" => {
                    return ("az_chan_new()".into(), CType::Chan);
                }
                "spawn" => {
                    if let Some(first) = args.first() {
                        if let ExprKind::Lambda { body, .. } = &first.value.kind {
                            return self.emit_spawn_worker(body);
                        }
                    }
                    self.error("`spawn` in native AOT expects a lambda `() -> { ... }`", span);
                    return ("(AzTask){0}".into(), CType::Task);
                }
                _ => {}
            }

            if let Some(meta) = self.structs.get(&id.name).cloned() {
                let lit = self.emit_struct_literal(&id.name, &meta, args);
                return (lit, CType::Struct(id.name.clone()));
            }

            if let Some(sig) = self.functions.get(&id.name).cloned() {
                let emitted = self.resolve_call_args(&sig, args, false);
                let raw_call = format!("{}({})", sig.c_name, emitted.join(", "));
                let call = if sig.is_extern && !matches!(sig.ret, CType::Void) {
                    format!("(({})({}))", sig.ret.to_c(), raw_call)
                } else {
                    raw_call
                };
                return (call, sig.ret);
            }
        }

        self.error("unresolved callable in native AOT mode", span);
        ("0".into(), CType::I64)
    }

    fn resolve_call_args(&mut self, sig: &FnSig, args: &[CallArg], skip_self: bool) -> Vec<String> {
        let start = usize::from(skip_self);
        let expected_params = &sig.params[start..];
        let mut out: Vec<Option<String>> = vec![None; expected_params.len()];
        for (i, arg) in args.iter().enumerate() {
            let pos = if let Some(aname) = &arg.name {
                expected_params.iter().position(|(n, _, _, _)| n == &aname.name)
            } else if i < out.len() {
                Some(i)
            } else {
                None
            };
            let code = if let Some(p) = pos {
                match (&arg.value.kind, &expected_params[p].1) {
                    (ExprKind::List(items), CType::List(el)) if items.is_empty() => {
                        format!("{}_new(4)", CType::list_c_name(el))
                    }
                    (ExprKind::Map(entries), map_ty @ CType::Map(_, _)) if entries.is_empty() => {
                        format!("{}_new(16)", map_ty.map_c_prefix())
                    }
                    _ => self.emit_expr(&arg.value).0,
                }
            } else {
                self.emit_expr(&arg.value).0
            };
            if let Some(p) = pos {
                out[p] = Some(code);
            }
        }
        let mut final_args = Vec::with_capacity(expected_params.len());
        for (i, (_, pty, _, def)) in expected_params.iter().enumerate() {
            if let Some(val) = out[i].take() {
                final_args.push(val);
            } else if let Some(def_expr) = def {
                final_args.push(self.emit_expr(def_expr).0);
            } else {
                let zero = match pty {
                    CType::F64 => "0.0",
                    CType::Bool => "false",
                    CType::Str | CType::Ptr(_) => "NULL",
                    _ => "0",
                };
                final_args.push(zero.into());
            }
        }
        final_args
    }

    /// Lifts `spawn(() -> { ... })` into a real Win32 / POSIX OS thread worker function!
    fn emit_spawn_worker(&mut self, body: &LambdaBody) -> (String, CType) {
        let worker_id = self.next_tmp("worker");
        let ctx_type = format!("Ctx_{}", worker_id);
        let captures: Vec<(String, CType)> = self
            .all_visible_vars()
            .into_iter()
            .filter(|(_, ty)| {
                matches!(
                    ty,
                    CType::I64
                        | CType::I32
                        | CType::U8
                        | CType::U32
                        | CType::U64
                        | CType::USize
                        | CType::F64
                        | CType::Bool
                        | CType::Str
                        | CType::Chan
                        | CType::List(_)
                        | CType::Struct(_)
                )
            })
            .collect();

        // Emit context struct & worker body into a fresh temporary buffer, then move to `lifted_workers`
        let saved_out = std::mem::take(&mut self.out);
        let saved_indent = self.indent;

        let _ = writeln!(self.out, "typedef struct {} {{", ctx_type);
        let _ = writeln!(self.out, "    int64_t* result_slot;");
        for (cname, cty) in &captures {
            let _ = writeln!(self.out, "    {} {};", cty.to_c(), Self::c_ident(cname));
        }
        let _ = writeln!(self.out, "}} {};", ctx_type);

        let _ = writeln!(self.out, "#ifdef _WIN32");
        let _ = writeln!(self.out, "static DWORD WINAPI {}(LPVOID _raw) {{", worker_id);
        let _ = writeln!(self.out, "#else");
        let _ = writeln!(self.out, "static void* {}(void* _raw) {{", worker_id);
        let _ = writeln!(self.out, "#endif");

        self.indent = 1;
        self.writeln_indented(&format!("{0}* _ctx = ({0}*)_raw;", ctx_type));
        self.push_scope();
        for (cname, cty) in &captures {
            self.define_var(cname, cty.clone());
            self.writeln_indented(&format!(
                "{} {} = _ctx->{};",
                cty.to_c(),
                Self::c_ident(cname),
                Self::c_ident(cname)
            ));
        }

        match body {
            LambdaBody::Expr(e) => {
                let (c, _) = self.emit_expr(e);
                self.writeln_indented(&format!("*_ctx->result_slot = (int64_t)({});", c));
            }
            LambdaBody::Block(blk) => {
                let len = blk.stmts.len();
                for (i, s) in blk.stmts.iter().enumerate() {
                    if i + 1 == len {
                        if let StmtKind::ExprStmt(e) = &s.kind {
                            let (c, t) = self.emit_expr(e);
                            if t != CType::Void {
                                self.writeln_indented(&format!(
                                    "*_ctx->result_slot = (int64_t)({});",
                                    c
                                ));
                            } else {
                                self.writeln_indented(&format!("{};", c));
                            }
                            continue;
                        }
                    }
                    self.emit_stmt(s);
                }
            }
        }

        self.pop_scope();
        self.writeln_indented("free(_ctx);");
        self.writeln_indented("return 0;");
        self.indent = 0;
        self.out.push_str("}\n\n");

        let worker_code = std::mem::replace(&mut self.out, saved_out);
        self.indent = saved_indent;
        self.lifted_workers.push_str(&worker_code);

        // Emit thread spawn at call site
        let ctx_var = self.next_tmp("ctx");
        let res_var = self.next_tmp("res");
        let task_var = self.next_tmp("task");
        self.writeln_indented(&format!("int64_t* {} = (int64_t*)calloc(1, sizeof(int64_t));", res_var));
        self.writeln_indented(&format!(
            "{0}* {1} = ({0}*)malloc(sizeof({0}));",
            ctx_type, ctx_var
        ));
        self.writeln_indented(&format!("{}->result_slot = {};", ctx_var, res_var));
        for (cname, _) in &captures {
            let ci = Self::c_ident(cname);
            self.writeln_indented(&format!("{}->{} = {};", ctx_var, ci, ci));
        }
        self.writeln_indented(&format!("AzTask {}; {}.result_slot = {};", task_var, task_var, res_var));
        self.out.push_str("#ifdef _WIN32\n");
        self.writeln_indented(&format!(
            "{}.handle = CreateThread(NULL, 0, {}, {}, 0, NULL);",
            task_var, worker_id, ctx_var
        ));
        self.out.push_str("#else\n");
        self.writeln_indented(&format!(
            "pthread_create(&{}.handle, NULL, {}, {});",
            task_var, worker_id, ctx_var
        ));
        self.out.push_str("#endif\n");

        (task_var, CType::Task)
    }

    fn emit_struct_literal(
        &mut self,
        name: &str,
        meta: &StructMeta,
        args: &[CallArg],
    ) -> String {
        let mut field_exprs: Vec<Option<String>> = vec![None; meta.fields.len()];
        for (i, arg) in args.iter().enumerate() {
            let (code, _) = self.emit_expr(&arg.value);
            if let Some(aname) = &arg.name {
                if let Some(pos) = meta.fields.iter().position(|(n, _, _)| n == &aname.name) {
                    field_exprs[pos] = Some(code);
                }
            } else if i < field_exprs.len() {
                field_exprs[i] = Some(code);
            }
        }
        let mut inits = Vec::with_capacity(meta.fields.len());
        for (i, (fname, fty, default_expr)) in meta.fields.iter().enumerate() {
            let val = if let Some(v) = field_exprs[i].take() {
                v
            } else if let Some(def) = default_expr {
                self.emit_expr(def).0
            } else {
                match fty {
                    CType::F64 => "0.0".into(),
                    CType::Bool => "false".into(),
                    CType::Str | CType::Ptr(_) => "NULL".into(),
                    _ => "0".into(),
                }
            };
            inits.push(format!(".{} = {}", Self::c_ident(fname), val));
        }
        format!("(Az_{}){{ {} }}", name, inits.join(", "))
    }
}
