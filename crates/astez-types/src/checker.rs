use std::collections::{HashMap, HashSet};

use astez_ast::*;
use astez_diagnostics::{Diagnostic, Span};

use crate::ty::Ty;

#[derive(Debug, Clone, Copy, Default)]
pub struct CheckOptions {
    /// When `true`, warns on untyped function parameters/returns (`az check --strict`).
    pub strict: bool,
    /// When `true`, records per-function native specialization readiness (`az check --perf`).
    pub perf_audit: bool,
}

#[derive(Debug, Clone)]
pub struct FnPerfInfo {
    pub name: String,
    pub is_native_ready: bool,
    pub dynamic_reasons: Vec<String>,
}

#[derive(Debug, Clone)]
struct TypeInfo {
    fields: Vec<(String, Ty)>,
    methods: HashMap<String, Ty>,
}

#[derive(Debug, Clone)]
struct EnumInfo {
    variants: HashMap<String, Vec<Ty>>,
}

#[derive(Debug, Clone)]
struct Binding {
    ty: Ty,
    is_mut: bool,
    from_arena_depth: Option<usize>,
    scope_arena_depth: usize,
}

/// Gradual type checker & zero-friction ownership verifier for Astez.
pub struct TypeChecker {
    options: CheckOptions,
    scopes: Vec<HashMap<String, Binding>>,
    types: HashMap<String, TypeInfo>,
    enums: HashMap<String, EnumInfo>,
    current_return_ty: Option<Ty>,
    current_self_ty: Option<Ty>,
    arena_depth: usize,
    pub diagnostics: Vec<Diagnostic>,
    pub perf_report: Vec<FnPerfInfo>,
    /// Count of local bindings statically proven single-owner (RC-elided in Perceus model).
    pub static_owned_bindings: usize,
    /// Count of bindings escaping into closures/shared containers (requiring local RC).
    pub shared_bindings: usize,
}

impl TypeChecker {
    pub fn new(options: CheckOptions) -> Self {
        let mut checker = Self {
            options,
            scopes: vec![HashMap::new()],
            types: HashMap::new(),
            enums: HashMap::new(),
            current_return_ty: None,
            current_self_ty: None,
            arena_depth: 0,
            diagnostics: Vec::new(),
            perf_report: Vec::new(),
            static_owned_bindings: 0,
            shared_bindings: 0,
        };
        checker.register_builtins();
        checker
    }

    fn register_builtins(&mut self) {
        let g = self.scopes.first_mut().unwrap();
        let any_fn = |min: usize, max: usize, ret: Ty| Binding {
            ty: Ty::Fn {
                params: vec![Ty::Any; max],
                min_arity: min,
                ret: Box::new(ret),
            },
            is_mut: false,
            from_arena_depth: None,
            scope_arena_depth: 0,
        };

        g.insert("print".into(), any_fn(0, 16, Ty::Nil));
        g.insert("input".into(), any_fn(0, 1, Ty::Str));
        g.insert("len".into(), any_fn(1, 1, Ty::Int));
        g.insert("str".into(), any_fn(1, 1, Ty::Str));
        g.insert("int".into(), any_fn(1, 1, Ty::Int));
        g.insert("float".into(), any_fn(1, 1, Ty::Float));
        g.insert("parse_int".into(), any_fn(1, 1, Ty::Optional(Box::new(Ty::Int))));
        g.insert("typeof".into(), any_fn(1, 1, Ty::Str));
        g.insert("ord".into(), any_fn(1, 1, Ty::Int));
        g.insert("chr".into(), any_fn(1, 1, Ty::Str));
        g.insert("bytes_to_str".into(), any_fn(1, 1, Ty::Str));
        g.insert("assert".into(), any_fn(1, 2, Ty::Nil));
        g.insert("range".into(), any_fn(1, 2, Ty::Range));
        g.insert("filter".into(), any_fn(2, 2, Ty::List(Box::new(Ty::Any))));
        g.insert("map".into(), any_fn(2, 2, Ty::List(Box::new(Ty::Any))));
        g.insert("each".into(), any_fn(2, 2, Ty::Nil));
        g.insert("reduce".into(), any_fn(3, 3, Ty::Any));
        g.insert("chan".into(), any_fn(0, 0, Ty::Any));
        g.insert("spawn".into(), any_fn(1, 16, Ty::Any));
        g.insert("gc".into(), any_fn(0, 0, Ty::Int));
        g.insert("heap_stats".into(), any_fn(0, 0, Ty::Tuple(vec![Ty::Int, Ty::Int])));
        g.insert(
            "Ok".into(),
            any_fn(
                1,
                1,
                Ty::Result {
                    ok: Box::new(Ty::Any),
                    err: Box::new(Ty::Any),
                },
            ),
        );
        g.insert(
            "Err".into(),
            any_fn(
                1,
                1,
                Ty::Result {
                    ok: Box::new(Ty::Any),
                    err: Box::new(Ty::Any),
                },
            ),
        );
        g.insert(
            "arena".into(),
            Binding {
                ty: Ty::Arena,
                is_mut: false,
                from_arena_depth: None,
                scope_arena_depth: 0,
            },
        );
        for ns in ["math", "time", "fs", "json", "os", "http"] {
            g.insert(
                ns.into(),
                Binding {
                    ty: Ty::Any,
                    is_mut: false,
                    from_arena_depth: None,
                    scope_arena_depth: 0,
                },
            );
        }
    }

    pub fn check_program(&mut self, program: &Program) {
        // Pass 1: Pre-register top-level types, enums, externs, and function signatures
        for stmt in &program.items {
            self.preregister_item(stmt);
        }
        // Pass 1b: Pre-register `on Type { ... }` methods
        for stmt in &program.items {
            if let StmtKind::OnDecl {
                target, methods, ..
            } = &stmt.kind
            {
                if let TypeKind::Named { name, .. } = &target.kind {
                    for m in methods {
                        if let StmtKind::FnDecl {
                            name: mname,
                            params,
                            return_ty,
                            ..
                        } = &m.kind
                        {
                            let fn_ty = self.build_fn_ty(params, return_ty, Some(&name.name));
                            if let Some(info) = self.types.get_mut(&name.name) {
                                info.methods.insert(mname.name.clone(), fn_ty);
                            }
                        }
                    }
                }
            }
        }

        // Pass 2: Full body type checking & ownership verification
        for stmt in &program.items {
            self.check_stmt(stmt);
        }
    }

    fn preregister_item(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::TypeDecl { name, fields, .. } => {
                let field_tys: Vec<(String, Ty)> = fields
                    .iter()
                    .map(|f| (f.name.name.clone(), Ty::from_ast(&f.ty)))
                    .collect();
                let min_arity = fields.iter().filter(|f| f.default.is_none()).count();
                let ctor_params: Vec<Ty> = field_tys.iter().map(|(_, t)| t.clone()).collect();
                self.types.insert(
                    name.name.clone(),
                    TypeInfo {
                        fields: field_tys,
                        methods: HashMap::new(),
                    },
                );
                self.define(
                    name.name.clone(),
                    Ty::Fn {
                        params: ctor_params,
                        min_arity,
                        ret: Box::new(Ty::Named {
                            name: name.name.clone(),
                            generics: Vec::new(),
                        }),
                    },
                    false,
                    None,
                );
            }
            StmtKind::EnumDecl { name, variants, .. } => {
                let mut vmap = HashMap::new();
                for v in variants {
                    let ftys: Vec<Ty> = v.fields.iter().map(Ty::from_ast).collect();
                    vmap.insert(v.name.name.clone(), ftys);
                }
                self.enums
                    .insert(name.name.clone(), EnumInfo { variants: vmap });
                self.define(
                    name.name.clone(),
                    Ty::Named {
                        name: name.name.clone(),
                        generics: Vec::new(),
                    },
                    false,
                    None,
                );
            }
            StmtKind::FnDecl {
                name,
                params,
                return_ty,
                ..
            } => {
                let fn_ty = self.build_fn_ty(params, return_ty, None);
                self.define(name.name.clone(), fn_ty, false, None);
            }
            StmtKind::ExternFn {
                name,
                params,
                return_ty,
                ..
            } => {
                let fn_ty = self.build_fn_ty(params, return_ty, None);
                self.define(name.name.clone(), fn_ty, false, None);
            }
            _ => {}
        }
    }

    fn build_fn_ty(
        &self,
        params: &[Param],
        return_ty: &Option<TypeExpr>,
        self_type_name: Option<&str>,
    ) -> Ty {
        let mut ptys = Vec::with_capacity(params.len());
        let mut min_arity = 0usize;
        for p in params {
            if p.default.is_none() {
                min_arity += 1;
            }
            if p.name.name == "self" {
                if let Some(sname) = self_type_name {
                    ptys.push(Ty::Named {
                        name: sname.to_string(),
                        generics: Vec::new(),
                    });
                    continue;
                }
            }
            ptys.push(p.ty.as_ref().map(Ty::from_ast).unwrap_or(Ty::Any));
        }
        let ret = return_ty.as_ref().map(Ty::from_ast).unwrap_or(Ty::Any);
        Ty::Fn {
            params: ptys,
            min_arity,
            ret: Box::new(ret),
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define(&mut self, name: String, ty: Ty, is_mut: bool, from_arena_depth: Option<usize>) {
        self.static_owned_bindings += 1;
        let scope_arena_depth = self.arena_depth;
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name,
                Binding {
                    ty,
                    is_mut,
                    from_arena_depth,
                    scope_arena_depth,
                },
            );
        }
    }

    fn root_binding_scope_depth(&self, expr: &Expr) -> Option<(String, usize)> {
        match &expr.kind {
            ExprKind::Ident(id) => self
                .lookup(&id.name)
                .map(|b| (id.name.clone(), b.scope_arena_depth)),
            ExprKind::Field { object, .. } | ExprKind::Index { object, .. } => {
                self.root_binding_scope_depth(object)
            }
            _ => None,
        }
    }

    fn merge_arena_depth(a: Option<usize>, b: Option<usize>) -> Option<usize> {
        match (a, b) {
            (Some(x), Some(y)) => Some(x.max(y)),
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) => None,
        }
    }

    fn lookup(&self, name: &str) -> Option<&Binding> {
        for scope in self.scopes.iter().rev() {
            if let Some(b) = scope.get(name) {
                return Some(b);
            }
        }
        None
    }

    fn error(&mut self, code: &str, msg: impl Into<String>, span: Span, label: impl Into<String>) {
        self.diagnostics.push(
            Diagnostic::error(msg)
                .with_code(code)
                .with_label(span, label),
        );
    }

    fn warning(&mut self, code: &str, msg: impl Into<String>, span: Span, label: impl Into<String>) {
        self.diagnostics.push(
            Diagnostic::warning(msg)
                .with_code(code)
                .with_label(span, label),
        );
    }

    fn check_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::VarDecl {
                is_mut,
                pattern,
                ty,
                value,
            } => {
                let (val_ty, val_arena) = self.check_expr_with_arena(value);
                let final_ty = if let Some(ann) = ty {
                    let expected = Ty::from_ast(ann);
                    if !val_ty.is_compatible_with(&expected) {
                        self.error(
                            "E0301",
                            format!("type mismatch: expected `{}`, found `{}`", expected, val_ty),
                            value.span,
                            format!("expected `{}` here", expected),
                        );
                    }
                    expected
                } else {
                    val_ty
                };
                self.bind_pattern(pattern, &final_ty, *is_mut, val_arena);
            }
            StmtKind::FnDecl {
                name,
                params,
                return_ty,
                body,
                ..
            } => {
                // Local (non-top-level) functions should be registered in their enclosing scope
                if self.scopes.len() > 1 {
                    let fn_ty = self.build_fn_ty(params, return_ty, None);
                    self.define(name.name.clone(), fn_ty, false, None);
                }
                self.check_fn(&name.name, params, return_ty, body, None, stmt.span);
            }
            StmtKind::OnDecl {
                target, methods, ..
            } => {
                let target_name = match &target.kind {
                    TypeKind::Named { name, .. } => Some(name.name.clone()),
                    _ => None,
                };
                for m in methods {
                    if let StmtKind::FnDecl {
                        name,
                        params,
                        return_ty,
                        body,
                        ..
                    } = &m.kind
                    {
                        let qualified = match &target_name {
                            Some(t) => format!("{}.{}", t, name.name),
                            None => name.name.clone(),
                        };
                        self.check_fn(
                            &qualified,
                            params,
                            return_ty,
                            body,
                            target_name.as_deref(),
                            m.span,
                        );
                    }
                }
            }
            StmtKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            } => {
                self.check_expr(condition);
                self.check_block(then_block);
                for (c, b) in elif_branches {
                    self.check_expr(c);
                    self.check_block(b);
                }
                if let Some(eb) = else_block {
                    self.check_block(eb);
                }
            }
            StmtKind::While { condition, body } => {
                self.check_expr(condition);
                self.check_block(body);
            }
            StmtKind::For {
                pattern,
                iter,
                body,
            } => {
                let iter_ty = self.check_expr(iter);
                let elem_ty = match iter_ty {
                    Ty::Range => Ty::Int,
                    Ty::List(inner) | Ty::Slice(inner) => *inner,
                    Ty::Str => Ty::Char,
                    Ty::Map(k, v) => Ty::Tuple(vec![*k, *v]),
                    _ => Ty::Any,
                };
                self.push_scope();
                self.bind_pattern(pattern, &elem_ty, false, None);
                self.check_block_no_scope(body);
                self.pop_scope();
            }
            StmtKind::Match { subject, arms } => {
                let subj_ty = self.check_expr(subject);
                self.check_match_arms(&subj_ty, arms, stmt.span);
            }
            StmtKind::With { expr, alias, body } => {
                let ctx_ty = self.check_expr(expr);
                let entering_arena = matches!(ctx_ty, Ty::Arena);
                if entering_arena {
                    self.arena_depth += 1;
                }
                self.push_scope();
                if let Some(id) = alias {
                    let depth = if entering_arena {
                        Some(self.arena_depth)
                    } else {
                        None
                    };
                    self.define(id.name.clone(), ctx_ty, false, depth);
                }
                self.check_block_no_scope(body);
                self.pop_scope();
                if entering_arena {
                    self.arena_depth -= 1;
                }
            }
            StmtKind::Return(opt_expr) => {
                let (actual_ty, val_arena) = match opt_expr {
                    Some(e) => self.check_expr_with_arena(e),
                    None => (Ty::Nil, None),
                };
                // Ownership rule E0311: arena-allocated values cannot escape their `with arena` block
                if let Some(d) = val_arena {
                    if d > 0 && self.arena_depth >= d {
                        self.error(
                            "E0311",
                            "cannot return arena-allocated value outside `with arena` scope",
                            stmt.span,
                            "this value is tied to an active `arena` that will be freed on return",
                        );
                    }
                }
                if let Some(expected) = &self.current_return_ty.clone() {
                    if !actual_ty.is_compatible_with(expected) {
                        self.error(
                            "E0303",
                            format!(
                                "return type mismatch: expected `{}`, found `{}`",
                                expected, actual_ty
                            ),
                            stmt.span,
                            format!("expected `{}`", expected),
                        );
                    }
                }
            }
            StmtKind::Assign { target, op, value } => {
                let (val_ty, val_arena) = self.check_expr_with_arena(value);
                self.check_assign_target(target, *op, &val_ty, val_arena, stmt.span);
            }
            StmtKind::ExprStmt(expr) => {
                self.check_expr(expr);
            }
            StmtKind::TypeDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::Import { .. }
            | StmtKind::ExternFn { .. }
            | StmtKind::Break(_)
            | StmtKind::Continue => {}
        }
    }

    fn check_fn(
        &mut self,
        name: &str,
        params: &[Param],
        return_ty: &Option<TypeExpr>,
        body: &FnBody,
        self_type_name: Option<&str>,
        fn_span: Span,
    ) {
        let mut dynamic_reasons = Vec::new();
        let prev_ret = self.current_return_ty.take();
        let prev_self = self.current_self_ty.take();

        if let Some(sname) = self_type_name {
            self.current_self_ty = Some(Ty::Named {
                name: sname.to_string(),
                generics: Vec::new(),
            });
        }

        let expected_ret = return_ty.as_ref().map(Ty::from_ast).unwrap_or(Ty::Any);
        if return_ty.is_none() {
            dynamic_reasons.push("untyped return value".into());
            if self.options.strict {
                self.warning(
                    "W0302",
                    format!("strict mode: function `{}` has no return type annotation", name),
                    fn_span,
                    "add `-> Type` for static compilation",
                );
            }
        }
        self.current_return_ty = Some(expected_ret.clone());

        self.push_scope();
        for p in params {
            let p_ty = if p.name.name == "self" {
                self.current_self_ty.clone().unwrap_or(Ty::Any)
            } else if let Some(ann) = &p.ty {
                Ty::from_ast(ann)
            } else {
                dynamic_reasons.push(format!("parameter `{}` is dynamic (`any`)", p.name.name));
                if self.options.strict {
                    self.warning(
                        "W0302",
                        format!(
                            "strict mode: parameter `{}` in `{}` lacks a type annotation",
                            p.name.name, name
                        ),
                        p.span,
                        "add `: Type` here",
                    );
                }
                Ty::Any
            };
            if let Some(def) = &p.default {
                let def_ty = self.check_expr(def);
                if !def_ty.is_compatible_with(&p_ty) {
                    self.error(
                        "E0301",
                        format!(
                            "default value for `{}` has type `{}`, expected `{}`",
                            p.name.name, def_ty, p_ty
                        ),
                        def.span,
                        "type mismatch in default value",
                    );
                }
            }
            self.define(p.name.name.clone(), p_ty, p.is_mut, None);
        }

        let body_ty = match body {
            FnBody::Expr(expr) => self.check_expr(expr),
            FnBody::Block(block) => self.check_block_tail(block),
        };

        if !matches!(expected_ret, Ty::Any | Ty::Void)
            && !matches!(body_ty, Ty::Void)
            && !body_ty.is_compatible_with(&expected_ret)
        {
            self.error(
                "E0303",
                format!(
                    "function `{}` body evaluates to `{}`, expected `{}`",
                    name, body_ty, expected_ret
                ),
                fn_span,
                format!("expected `{}`", expected_ret),
            );
        }

        self.pop_scope();
        self.current_return_ty = prev_ret;
        self.current_self_ty = prev_self;

        if self.options.perf_audit {
            self.perf_report.push(FnPerfInfo {
                name: name.to_string(),
                is_native_ready: dynamic_reasons.is_empty(),
                dynamic_reasons,
            });
        }
    }

    fn check_block(&mut self, block: &Block) -> Ty {
        self.push_scope();
        let ty = self.check_block_tail(block);
        self.pop_scope();
        ty
    }

    fn check_block_no_scope(&mut self, block: &Block) -> Ty {
        self.check_block_tail(block)
    }

    fn check_block_tail(&mut self, block: &Block) -> Ty {
        let len = block.stmts.len();
        for (idx, stmt) in block.stmts.iter().enumerate() {
            let is_last = idx + 1 == len;
            if is_last {
                match &stmt.kind {
                    StmtKind::ExprStmt(expr) => return self.check_expr(expr),
                    StmtKind::Return(_) => {
                        self.check_stmt(stmt);
                        return Ty::Void;
                    }
                    _ => {}
                }
            }
            self.check_stmt(stmt);
        }
        Ty::Void
    }

    fn check_assign_target(
        &mut self,
        target: &Expr,
        _op: AssignOp,
        val_ty: &Ty,
        val_arena: Option<usize>,
        span: Span,
    ) {
        match &target.kind {
            ExprKind::Ident(ident) => {
                if let Some(binding) = self.lookup(&ident.name).cloned() {
                    if !binding.is_mut {
                        self.error(
                            "E0201",
                            format!("cannot reassign immutable variable `{}`", ident.name),
                            ident.span,
                            "declared without `mut`",
                        );
                    }
                    if !val_ty.is_compatible_with(&binding.ty) {
                        self.error(
                            "E0301",
                            format!(
                                "cannot assign `{}` to variable `{}` of type `{}`",
                                val_ty, ident.name, binding.ty
                            ),
                            span,
                            format!("expected `{}`", binding.ty),
                        );
                    }
                    // Ownership escape check: cannot store inner-arena value into outer-scope variable
                    if let Some(va) = val_arena {
                        let dest_depth = binding
                            .from_arena_depth
                            .unwrap_or(binding.scope_arena_depth);
                        if dest_depth < va {
                            self.error(
                                "E0311",
                                format!(
                                    "arena-allocated value cannot escape into outer variable `{}`",
                                    ident.name
                                ),
                                span,
                                "allocated inside an inner `with arena` scope",
                            );
                        }
                    }
                }
            }
            ExprKind::Field { object, field } => {
                // Zero-friction ownership check: mutating `self.field` requires `mut self`!
                if matches!(object.kind, ExprKind::SelfRef) {
                    if let Some(self_binding) = self.lookup("self") {
                        if !self_binding.is_mut {
                            self.error(
                                "E0312",
                                format!(
                                    "cannot mutate field `.{}` on immutable `self`",
                                    field.name
                                ),
                                span,
                                "declare the receiver as `mut self` to allow mutation",
                            );
                        }
                    }
                }
                if let Some(va) = val_arena {
                    if let Some((root_name, root_depth)) = self.root_binding_scope_depth(object) {
                        if root_depth < va {
                            self.error(
                                "E0311",
                                format!(
                                    "arena-allocated value cannot escape into outer object `{}`",
                                    root_name
                                ),
                                span,
                                "allocated inside an inner `with arena` scope",
                            );
                        }
                    }
                }
                let obj_ty = self.check_expr(object);
                if let Ty::Named { name, .. } = obj_ty {
                    if let Some(info) = self.types.get(&name).cloned() {
                        if let Some((_, fty)) = info.fields.iter().find(|(n, _)| n == &field.name) {
                            if !val_ty.is_compatible_with(fty) {
                                self.error(
                                    "E0301",
                                    format!(
                                        "cannot assign `{}` to field `{}.{}` of type `{}`",
                                        val_ty, name, field.name, fty
                                    ),
                                    span,
                                    format!("expected `{}`", fty),
                                );
                            }
                        } else {
                            self.error(
                                "E0305",
                                format!("type `{}` has no field `.{}`", name, field.name),
                                field.span,
                                "unknown field",
                            );
                        }
                    }
                }
            }
            ExprKind::Index { object, index } => {
                if let Some(va) = val_arena {
                    if let Some((root_name, root_depth)) = self.root_binding_scope_depth(object) {
                        if root_depth < va {
                            self.error(
                                "E0311",
                                format!(
                                    "arena-allocated value cannot escape into outer container `{}`",
                                    root_name
                                ),
                                span,
                                "allocated inside an inner `with arena` scope",
                            );
                        }
                    }
                }
                self.check_expr(object);
                self.check_expr(index);
            }
            _ => {}
        }
    }

    fn bind_pattern(
        &mut self,
        pattern: &Pattern,
        ty: &Ty,
        is_mut: bool,
        arena_depth: Option<usize>,
    ) {
        match &pattern.kind {
            PatternKind::Wildcard => {}
            PatternKind::Ident(id) => {
                self.define(id.name.clone(), ty.clone(), is_mut, arena_depth);
            }
            PatternKind::Tuple(items) => {
                for (i, sub) in items.iter().enumerate() {
                    let sub_ty = match ty {
                        Ty::Tuple(ts) => ts.get(i).cloned().unwrap_or(Ty::Any),
                        _ => Ty::Any,
                    };
                    self.bind_pattern(sub, &sub_ty, is_mut, arena_depth);
                }
            }
            _ => {}
        }
    }

    fn check_match_arms(&mut self, subj_ty: &Ty, arms: &[MatchArm], match_span: Span) {
        let mut covered_variants = HashSet::new();
        let mut has_wildcard = false;

        for arm in arms {
            self.push_scope();
            self.bind_match_pattern(&arm.pattern, subj_ty, &mut covered_variants, &mut has_wildcard);
            if let Some(guard) = &arm.guard {
                self.check_expr(guard);
            }
            match &arm.body {
                MatchArmBody::Expr(e) => {
                    self.check_expr(e);
                }
                MatchArmBody::Block(b) => {
                    self.check_block_no_scope(b);
                }
            }
            self.pop_scope();
        }

        // Exhaustiveness warning for known enum subjects
        if !has_wildcard {
            if let Ty::Named { name, .. } = subj_ty {
                if let Some(enum_info) = self.enums.get(name) {
                    let missing: Vec<&String> = enum_info
                        .variants
                        .keys()
                        .filter(|v| !covered_variants.contains(v.as_str()))
                        .collect();
                    if !missing.is_empty() {
                        let missing_str = missing
                            .iter()
                            .map(|s| format!("{}.{}", name, s))
                            .collect::<Vec<_>>()
                            .join(", ");
                        self.warning(
                            "W0301",
                            format!("non-exhaustive `match` on enum `{}`", name),
                            match_span,
                            format!("missing variant(s): {}", missing_str),
                        );
                    }
                }
            }
        }
    }

    fn bind_match_pattern(
        &mut self,
        pattern: &Pattern,
        subj_ty: &Ty,
        covered: &mut HashSet<String>,
        has_wildcard: &mut bool,
    ) {
        match &pattern.kind {
            PatternKind::Wildcard => {
                *has_wildcard = true;
            }
            PatternKind::Ident(id) => {
                *has_wildcard = true;
                self.define(id.name.clone(), subj_ty.clone(), false, None);
            }
            PatternKind::Variant { path, fields } => {
                if let Some(last) = path.last() {
                    covered.insert(last.name.clone());
                }
                let field_tys: Vec<Ty> = if let Ty::Named { name, .. } = subj_ty {
                    if let Some(enum_info) = self.enums.get(name) {
                        path.last()
                            .and_then(|v| enum_info.variants.get(&v.name))
                            .cloned()
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                for (i, sub) in fields.iter().enumerate() {
                    let fty = field_tys.get(i).cloned().unwrap_or(Ty::Any);
                    self.bind_pattern(sub, &fty, false, None);
                }
            }
            PatternKind::Or(alts) => {
                for alt in alts {
                    self.bind_match_pattern(alt, subj_ty, covered, has_wildcard);
                }
            }
            PatternKind::Tuple(items) => {
                for sub in items {
                    self.bind_pattern(sub, &Ty::Any, false, None);
                }
            }
            PatternKind::Literal(_) | PatternKind::Range { .. } => {}
        }
    }

    fn check_expr(&mut self, expr: &Expr) -> Ty {
        self.check_expr_with_arena(expr).0
    }

    fn check_call_with_types(&mut self, callee: &Expr, args: &[(Ty, Span)], call_span: Span) -> Ty {
        let callee_ty = self.check_expr(callee);
        if let Ty::Fn {
            params,
            min_arity,
            ret,
        } = callee_ty
        {
            if args.len() < min_arity || args.len() > params.len() {
                self.error(
                    "E0302",
                    format!(
                        "wrong number of arguments: expected {}..={}, found {}",
                        min_arity,
                        params.len(),
                        args.len()
                    ),
                    call_span,
                    "argument count mismatch",
                );
            } else {
                for (i, ((at, aspan), pt)) in args.iter().zip(params.iter()).enumerate() {
                    if !at.is_compatible_with(pt) {
                        self.error(
                            "E0301",
                            format!(
                                "argument #{} type mismatch: expected `{}`, found `{}`",
                                i + 1,
                                pt,
                                at
                            ),
                            *aspan,
                            format!("expected `{}`", pt),
                        );
                    }
                }
            }
            return *ret;
        }
        Ty::Any
    }

    fn check_expr_with_arena(&mut self, expr: &Expr) -> (Ty, Option<usize>) {
        match &expr.kind {
            ExprKind::Literal(lit) => (
                match lit {
                    Literal::Int(_) | Literal::UInt(_) => Ty::Int,
                    Literal::Float(_) => Ty::Float,
                    Literal::Bool(_) => Ty::Bool,
                    Literal::Nil => Ty::Nil,
                    Literal::Str(_) => Ty::Str,
                    Literal::Char(_) => Ty::Char,
                },
                None,
            ),
            ExprKind::InterpString(parts) => {
                for p in parts {
                    if let StringPart::Expr(e) = p {
                        self.check_expr(e);
                    }
                }
                (Ty::Str, None)
            }
            ExprKind::Ident(id) => {
                if let Some(b) = self.lookup(&id.name) {
                    (b.ty.clone(), b.from_arena_depth)
                } else {
                    (Ty::Any, None)
                }
            }
            ExprKind::SelfRef => (self.current_self_ty.clone().unwrap_or(Ty::Any), None),
            ExprKind::Unary { op, operand } => {
                let t = self.check_expr(operand);
                match op {
                    UnaryOp::Neg => {
                        if !t.is_numeric() {
                            self.error(
                                "E0304",
                                format!("cannot apply unary `-` to `{}`", t),
                                expr.span,
                                "expected a number",
                            );
                        }
                        (t, None)
                    }
                    UnaryOp::Not => (Ty::Bool, None),
                    UnaryOp::BitNot => (Ty::Int, None),
                }
            }
            ExprKind::Binary { left, op, right } => {
                if matches!(op, BinaryOp::Pipe) {
                    let lt = self.check_expr(left);
                    return match &right.kind {
                        ExprKind::Call { callee, args } => {
                            let mut all_arg_tys = Vec::with_capacity(args.len() + 1);
                            all_arg_tys.push((lt, left.span));
                            for a in args {
                                all_arg_tys.push((self.check_expr(&a.value), a.span));
                            }
                            (self.check_call_with_types(callee, &all_arg_tys, expr.span), None)
                        }
                        _ => (
                            self.check_call_with_types(right, &[(lt, left.span)], expr.span),
                            None,
                        ),
                    };
                }
                let lt = self.check_expr(left);
                let rt = self.check_expr(right);
                let res = match op {
                    BinaryOp::Add => {
                        if matches!((&lt, &rt), (Ty::Str, Ty::Str)) {
                            Ty::Str
                        } else if lt.is_numeric() && rt.is_numeric() {
                            if matches!(lt, Ty::Float) || matches!(rt, Ty::Float) {
                                Ty::Float
                            } else if matches!(lt, Ty::Int) && matches!(rt, Ty::Int) {
                                Ty::Int
                            } else {
                                Ty::Any
                            }
                        } else {
                            self.error(
                                "E0304",
                                format!("cannot add `{}` and `{}`", lt, rt),
                                expr.span,
                                "incompatible operand types for `+`",
                            );
                            Ty::Any
                        }
                    }
                    BinaryOp::IntDiv => {
                        if !lt.is_numeric() || !rt.is_numeric() {
                            self.error(
                                "E0304",
                                format!(
                                    "operator `div` requires numeric operands, found `{}` and `{}`",
                                    lt, rt
                                ),
                                expr.span,
                                "expected numbers",
                            );
                            Ty::Any
                        } else {
                            Ty::Int
                        }
                    }
                    BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod | BinaryOp::Pow => {
                        if !lt.is_numeric() || !rt.is_numeric() {
                            self.error(
                                "E0304",
                                format!(
                                    "operator `{}` requires numeric operands, found `{}` and `{}`",
                                    op.as_str(),
                                    lt,
                                    rt
                                ),
                                expr.span,
                                "expected numbers",
                            );
                            Ty::Any
                        } else if matches!(lt, Ty::Float) || matches!(rt, Ty::Float) {
                            Ty::Float
                        } else if matches!(lt, Ty::Int) && matches!(rt, Ty::Int) {
                            Ty::Int
                        } else {
                            Ty::Any
                        }
                    }
                    BinaryOp::BitAnd
                    | BinaryOp::BitOr
                    | BinaryOp::BitXor
                    | BinaryOp::Shl
                    | BinaryOp::Shr => Ty::Int,
                    BinaryOp::Eq
                    | BinaryOp::Ne
                    | BinaryOp::Lt
                    | BinaryOp::Le
                    | BinaryOp::Gt
                    | BinaryOp::Ge
                    | BinaryOp::And
                    | BinaryOp::Or => Ty::Bool,
                    BinaryOp::Coalesce => match lt {
                        Ty::Optional(inner) => {
                            if rt.is_compatible_with(&inner) {
                                *inner
                            } else {
                                Ty::Any
                            }
                        }
                        Ty::Nil => rt,
                        _ => lt,
                    },
                    BinaryOp::Pipe => Ty::Any,
                };
                (res, None)
            }
            ExprKind::Range { start, end, .. } => {
                if let Some(s) = start {
                    self.check_expr(s);
                }
                if let Some(e) = end {
                    self.check_expr(e);
                }
                (Ty::Range, None)
            }
            ExprKind::Try(inner) => {
                let t = self.check_expr(inner);
                match t {
                    Ty::Result { ok, .. } => (*ok, None),
                    other => (other, None),
                }
            }
            ExprKind::Call { callee, args } => {
                // Detect `a.alloc(...)` where `a` is an `Arena` -> tag returned value with `arena_depth`,
                // and block arena values escaping into outer containers via `.push(...)` / `.insert(...)`.
                if let ExprKind::Field { object, field } = &callee.kind {
                    let (obj_ty, obj_arena) = self.check_expr_with_arena(object);
                    if matches!(obj_ty, Ty::Arena) && field.name == "alloc" {
                        for a in args {
                            self.check_expr(&a.value);
                        }
                        return (Ty::Any, obj_arena.or(Some(self.arena_depth)));
                    }
                    if matches!(
                        field.name.as_str(),
                        "push" | "insert" | "set" | "extend" | "append"
                    ) {
                        if let Some((root_name, root_depth)) = self.root_binding_scope_depth(object)
                        {
                            for a in args {
                                let (_, arg_arena) = self.check_expr_with_arena(&a.value);
                                if let Some(va) = arg_arena {
                                    if root_depth < va {
                                        self.error(
                                            "E0311",
                                            format!(
                                                "arena-allocated value cannot escape into outer container `{}` via `.{}()`",
                                                root_name, field.name
                                            ),
                                            a.span,
                                            "allocated inside an inner `with arena` scope",
                                        );
                                    }
                                }
                            }
                        }
                    }
                }

                // Named-argument constructor checking (e.g. `Config(port: 8080)`)
                let has_named = args.iter().any(|a| a.name.is_some());
                if has_named {
                    if let ExprKind::Ident(id) = &callee.kind {
                        if let Some(info) = self.types.get(&id.name).cloned() {
                            for (i, arg) in args.iter().enumerate() {
                                let at = self.check_expr(&arg.value);
                                if let Some(aname) = &arg.name {
                                    if let Some((_, fty)) =
                                        info.fields.iter().find(|(n, _)| n == &aname.name)
                                    {
                                        if !at.is_compatible_with(fty) {
                                            self.error(
                                                "E0301",
                                                format!(
                                                    "field `{}.{}` type mismatch: expected `{}`, found `{}`",
                                                    id.name, aname.name, fty, at
                                                ),
                                                arg.span,
                                                format!("expected `{}`", fty),
                                            );
                                        }
                                    } else {
                                        self.error(
                                            "E0305",
                                            format!(
                                                "type `{}` has no field `.{}`",
                                                id.name, aname.name
                                            ),
                                            arg.span,
                                            "unknown field name",
                                        );
                                    }
                                } else if let Some((_, fty)) = info.fields.get(i) {
                                    if !at.is_compatible_with(fty) {
                                        self.error(
                                            "E0301",
                                            format!(
                                                "argument #{} type mismatch: expected `{}`, found `{}`",
                                                i + 1,
                                                fty,
                                                at
                                            ),
                                            arg.span,
                                            format!("expected `{}`", fty),
                                        );
                                    }
                                }
                            }
                            return (
                                Ty::Named {
                                    name: id.name.clone(),
                                    generics: Vec::new(),
                                },
                                None,
                            );
                        }
                    }
                    // For non-struct named calls, still type-check argument expressions cleanly
                    let callee_ty = self.check_expr(callee);
                    for a in args {
                        self.check_expr(&a.value);
                    }
                    if let Ty::Fn { ret, .. } = callee_ty {
                        return (*ret, None);
                    }
                    return (Ty::Any, None);
                }

                let arg_tys: Vec<(Ty, Span)> = args
                    .iter()
                    .map(|a| (self.check_expr(&a.value), a.span))
                    .collect();
                (self.check_call_with_types(callee, &arg_tys, expr.span), None)
            }
            ExprKind::Field { object, field } | ExprKind::OptionalField { object, field } => {
                let is_opt = matches!(expr.kind, ExprKind::OptionalField { .. });
                let obj_ty = self.check_expr(object);
                let base_ty = match obj_ty {
                    Ty::Optional(inner) if is_opt => *inner,
                    other => other,
                };
                let resolved = match base_ty {
                    Ty::Named { name, .. } => {
                        if let Some(info) = self.types.get(&name) {
                            if let Some((_, fty)) = info.fields.iter().find(|(n, _)| n == &field.name)
                            {
                                fty.clone()
                            } else if let Some(mty) = info.methods.get(&field.name) {
                                // Strip leading `self` parameter for bound method call checking
                                match mty {
                                    Ty::Fn {
                                        params,
                                        min_arity,
                                        ret,
                                    } if !params.is_empty() => Ty::Fn {
                                        params: params[1..].to_vec(),
                                        min_arity: min_arity.saturating_sub(1),
                                        ret: ret.clone(),
                                    },
                                    other => other.clone(),
                                }
                            } else {
                                self.error(
                                    "E0305",
                                    format!(
                                        "type `{}` has no field or method `.{}`",
                                        name, field.name
                                    ),
                                    field.span,
                                    "unknown member",
                                );
                                Ty::Any
                            }
                        } else {
                            Ty::Any
                        }
                    }
                    Ty::Str | Ty::List(_) | Ty::Slice(_) | Ty::Tuple(_) | Ty::Map(_, _)
                        if field.name == "len" =>
                    {
                        Ty::Int
                    }
                    Ty::Str => match field.name.as_str() {
                        "byte_len" => Ty::Int,
                        "byte_at" => Ty::Fn {
                            params: vec![Ty::Int],
                            min_arity: 1,
                            ret: Box::new(Ty::Int),
                        },
                        "slice" => Ty::Fn {
                            params: vec![Ty::Int, Ty::Int],
                            min_arity: 2,
                            ret: Box::new(Ty::Str),
                        },
                        "upper" | "lower" | "trim" => Ty::Fn {
                            params: Vec::new(),
                            min_arity: 0,
                            ret: Box::new(Ty::Str),
                        },
                        "starts_with" | "ends_with" | "contains" => Ty::Fn {
                            params: vec![Ty::Str],
                            min_arity: 1,
                            ret: Box::new(Ty::Bool),
                        },
                        "split" => Ty::Fn {
                            params: vec![Ty::Str],
                            min_arity: 1,
                            ret: Box::new(Ty::List(Box::new(Ty::Str))),
                        },
                        "replace" => Ty::Fn {
                            params: vec![Ty::Str, Ty::Str],
                            min_arity: 2,
                            ret: Box::new(Ty::Str),
                        },
                        _ => Ty::Any,
                    },
                    Ty::List(inner) => match field.name.as_str() {
                        "push" => Ty::Fn {
                            params: vec![*inner],
                            min_arity: 1,
                            ret: Box::new(Ty::Void),
                        },
                        "pop" => Ty::Fn {
                            params: Vec::new(),
                            min_arity: 0,
                            ret: inner,
                        },
                        "clear" | "reverse" => Ty::Fn {
                            params: Vec::new(),
                            min_arity: 0,
                            ret: Box::new(Ty::Void),
                        },
                        "slice" => Ty::Fn {
                            params: vec![Ty::Int, Ty::Int],
                            min_arity: 2,
                            ret: Box::new(Ty::List(inner)),
                        },
                        "contains" => Ty::Fn {
                            params: vec![*inner],
                            min_arity: 1,
                            ret: Box::new(Ty::Bool),
                        },
                        _ => Ty::Any,
                    },
                    Ty::Map(k, v) => match field.name.as_str() {
                        "has" => Ty::Fn {
                            params: vec![*k],
                            min_arity: 1,
                            ret: Box::new(Ty::Bool),
                        },
                        "get" => Ty::Fn {
                            params: vec![*k, *v.clone()],
                            min_arity: 2,
                            ret: v,
                        },
                        "keys" => Ty::Fn {
                            params: Vec::new(),
                            min_arity: 0,
                            ret: Box::new(Ty::List(k)),
                        },
                        "values" => Ty::Fn {
                            params: Vec::new(),
                            min_arity: 0,
                            ret: Box::new(Ty::List(v)),
                        },
                        "remove" => Ty::Fn {
                            params: vec![*k],
                            min_arity: 1,
                            ret: Box::new(Ty::Bool),
                        },
                        _ => Ty::Any,
                    },
                    _ => Ty::Any,
                };
                if is_opt {
                    (Ty::Optional(Box::new(resolved)), None)
                } else {
                    (resolved, None)
                }
            }
            ExprKind::Index { object, index } => {
                let ot = self.check_expr(object);
                self.check_expr(index);
                let elem = match ot {
                    Ty::List(t) | Ty::Slice(t) => *t,
                    Ty::Str => Ty::Char,
                    Ty::Map(_, v) => *v,
                    _ => Ty::Any,
                };
                (elem, None)
            }
            ExprKind::List(items) => {
                let mut elem_ty = Ty::Any;
                let mut max_arena = None;
                for (i, it) in items.iter().enumerate() {
                    let (t, a) = self.check_expr_with_arena(it);
                    max_arena = Self::merge_arena_depth(max_arena, a);
                    if i == 0 {
                        elem_ty = t;
                    } else if elem_ty != t {
                        elem_ty = Ty::Any;
                    }
                }
                (Ty::List(Box::new(elem_ty)), max_arena)
            }
            ExprKind::Tuple(items) => {
                let mut ts = Vec::with_capacity(items.len());
                let mut max_arena = None;
                for it in items {
                    let (t, a) = self.check_expr_with_arena(it);
                    max_arena = Self::merge_arena_depth(max_arena, a);
                    ts.push(t);
                }
                (Ty::Tuple(ts), max_arena)
            }
            ExprKind::Map(entries) => {
                let mut max_arena = None;
                for (k, v) in entries {
                    let (_, ka) = self.check_expr_with_arena(k);
                    let (_, va) = self.check_expr_with_arena(v);
                    max_arena = Self::merge_arena_depth(max_arena, Self::merge_arena_depth(ka, va));
                }
                (Ty::Map(Box::new(Ty::Any), Box::new(Ty::Any)), max_arena)
            }
            ExprKind::Lambda { params, body } => {
                self.shared_bindings += 1;
                self.push_scope();
                let mut ptys = Vec::new();
                for p in params {
                    let pt = p.ty.as_ref().map(Ty::from_ast).unwrap_or(Ty::Any);
                    self.define(p.name.name.clone(), pt.clone(), p.is_mut, None);
                    ptys.push(pt);
                }
                let ret = match body {
                    LambdaBody::Expr(e) => self.check_expr(e),
                    LambdaBody::Block(b) => self.check_block_tail(b),
                };
                self.pop_scope();
                let min_arity = ptys.len();
                (
                    Ty::Fn {
                        params: ptys,
                        min_arity,
                        ret: Box::new(ret),
                    },
                    None,
                )
            }
            ExprKind::Block(b) | ExprKind::Unsafe(b) => (self.check_block(b), None),
            ExprKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            } => {
                self.check_expr(condition);
                let t1 = self.check_block(then_block);
                for (c, b) in elif_branches {
                    self.check_expr(c);
                    self.check_block(b);
                }
                let t2 = else_block
                    .as_ref()
                    .map(|b| self.check_block(b))
                    .unwrap_or(Ty::Nil);
                if t1 == t2 {
                    (t1, None)
                } else {
                    (Ty::Any, None)
                }
            }
        }
    }
}
