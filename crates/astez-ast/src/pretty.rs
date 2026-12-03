use std::fmt::Write;

use crate::ast::*;

/// Renders an AST [`Program`] into a readable indented tree representation.
pub fn format_program(program: &Program) -> String {
    let mut p = Printer::default();
    p.line("Program");
    p.indent();
    for stmt in &program.items {
        p.fmt_stmt(stmt);
    }
    p.dedent();
    p.out
}

#[derive(Default)]
struct Printer {
    out: String,
    level: usize,
}

impl Printer {
    fn indent(&mut self) {
        self.level += 1;
    }

    fn dedent(&mut self) {
        self.level = self.level.saturating_sub(1);
    }

    fn pad(&mut self) {
        for _ in 0..self.level {
            self.out.push_str("  ");
        }
    }

    fn line(&mut self, text: &str) {
        self.pad();
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn fmt_block(&mut self, label: &str, block: &Block) {
        self.line(label);
        self.indent();
        for s in &block.stmts {
            self.fmt_stmt(s);
        }
        self.dedent();
    }

    fn fmt_fn_body(&mut self, body: &FnBody) {
        match body {
            FnBody::Block(b) => self.fmt_block("Body", b),
            FnBody::Expr(e) => {
                self.line("ExprBody");
                self.indent();
                self.fmt_expr(e);
                self.dedent();
            }
        }
    }

    fn fmt_type_inline(ty: &TypeExpr) -> String {
        match &ty.kind {
            TypeKind::Named { name, generics } => {
                if generics.is_empty() {
                    name.name.clone()
                } else {
                    let args = generics
                        .iter()
                        .map(Self::fmt_type_inline)
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{}<{}>", name.name, args)
                }
            }
            TypeKind::Slice(inner) => format!("[{}]", Self::fmt_type_inline(inner)),
            TypeKind::Optional(inner) => format!("{}?", Self::fmt_type_inline(inner)),
            TypeKind::Result { ok, err } => {
                format!("{} ! {}", Self::fmt_type_inline(ok), Self::fmt_type_inline(err))
            }
            TypeKind::Tuple(items) => {
                let parts = items
                    .iter()
                    .map(Self::fmt_type_inline)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({})", parts)
            }
            TypeKind::Fn { params, ret } => {
                let ps = params
                    .iter()
                    .map(Self::fmt_type_inline)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("fn({}) -> {}", ps, Self::fmt_type_inline(ret))
            }
        }
    }

    fn fmt_param_inline(param: &Param) -> String {
        let mut s = String::new();
        if param.is_mut {
            s.push_str("mut ");
        }
        s.push_str(&param.name.name);
        if let Some(ty) = &param.ty {
            let _ = write!(s, ": {}", Self::fmt_type_inline(ty));
        }
        if param.default.is_some() {
            s.push_str(" = <default>");
        }
        s
    }

    fn fmt_pattern_inline(pat: &Pattern) -> String {
        match &pat.kind {
            PatternKind::Wildcard => "_".to_string(),
            PatternKind::Ident(id) => id.name.clone(),
            PatternKind::Literal(lit) => Self::fmt_lit_inline(lit),
            PatternKind::Tuple(items) => {
                let inner = items
                    .iter()
                    .map(Self::fmt_pattern_inline)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({})", inner)
            }
            PatternKind::Variant { path, fields } => {
                let name = path
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if fields.is_empty() {
                    name
                } else {
                    let fs = fields
                        .iter()
                        .map(Self::fmt_pattern_inline)
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{}({})", name, fs)
                }
            }
            PatternKind::Range { inclusive, .. } => {
                if *inclusive {
                    "<range..=>".to_string()
                } else {
                    "<range..>".to_string()
                }
            }
            PatternKind::Or(pats) => pats
                .iter()
                .map(Self::fmt_pattern_inline)
                .collect::<Vec<_>>()
                .join(" | "),
        }
    }

    fn fmt_lit_inline(lit: &Literal) -> String {
        match lit {
            Literal::Int(v) => v.to_string(),
            Literal::UInt(v) => v.to_string(),
            Literal::Float(v) => v.to_string(),
            Literal::Bool(v) => v.to_string(),
            Literal::Nil => "nil".to_string(),
            Literal::Str(s) => format!("{:?}", s),
            Literal::Char(c) => format!("{:?}", c),
        }
    }

    fn fmt_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::VarDecl {
                is_mut,
                pattern,
                ty,
                value,
            } => {
                let kw = if *is_mut { "MutVar" } else { "Var" };
                let ty_str = ty
                    .as_ref()
                    .map(|t| format!(": {}", Self::fmt_type_inline(t)))
                    .unwrap_or_default();
                self.line(&format!(
                    "{} {}{}",
                    kw,
                    Self::fmt_pattern_inline(pattern),
                    ty_str
                ));
                self.indent();
                self.fmt_expr(value);
                self.dedent();
            }
            StmtKind::FnDecl {
                is_pub,
                name,
                type_params,
                params,
                return_ty,
                body,
            } => {
                let vis = if *is_pub { "pub " } else { "" };
                let tps = if type_params.is_empty() {
                    String::new()
                } else {
                    format!(
                        "<{}>",
                        type_params
                            .iter()
                            .map(|t| t.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                let ps = params
                    .iter()
                    .map(Self::fmt_param_inline)
                    .collect::<Vec<_>>()
                    .join(", ");
                let ret = return_ty
                    .as_ref()
                    .map(|t| format!(" -> {}", Self::fmt_type_inline(t)))
                    .unwrap_or_default();
                self.line(&format!("{}FnDecl {}{}({}){}", vis, name.name, tps, ps, ret));
                self.indent();
                self.fmt_fn_body(body);
                self.dedent();
            }
            StmtKind::TypeDecl {
                is_pub,
                name,
                type_params,
                fields,
            } => {
                let vis = if *is_pub { "pub " } else { "" };
                let tps = if type_params.is_empty() {
                    String::new()
                } else {
                    format!(
                        "<{}>",
                        type_params
                            .iter()
                            .map(|t| t.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                self.line(&format!("{}TypeDecl {}{}", vis, name.name, tps));
                self.indent();
                for f in fields {
                    let fvis = if f.is_pub { "pub " } else { "" };
                    self.line(&format!(
                        "Field {}{}: {}",
                        fvis,
                        f.name.name,
                        Self::fmt_type_inline(&f.ty)
                    ));
                }
                self.dedent();
            }
            StmtKind::EnumDecl {
                is_pub,
                name,
                type_params,
                variants,
            } => {
                let vis = if *is_pub { "pub " } else { "" };
                let tps = if type_params.is_empty() {
                    String::new()
                } else {
                    format!(
                        "<{}>",
                        type_params
                            .iter()
                            .map(|t| t.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                self.line(&format!("{}EnumDecl {}{}", vis, name.name, tps));
                self.indent();
                for v in variants {
                    if v.fields.is_empty() {
                        self.line(&format!("Variant {}", v.name.name));
                    } else {
                        let fs = v
                            .fields
                            .iter()
                            .map(Self::fmt_type_inline)
                            .collect::<Vec<_>>()
                            .join(", ");
                        self.line(&format!("Variant {}({})", v.name.name, fs));
                    }
                }
                self.dedent();
            }
            StmtKind::TraitDecl {
                is_pub,
                name,
                type_params,
                methods,
            } => {
                let vis = if *is_pub { "pub " } else { "" };
                let tps = if type_params.is_empty() {
                    String::new()
                } else {
                    format!(
                        "<{}>",
                        type_params
                            .iter()
                            .map(|t| t.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                self.line(&format!("{}TraitDecl {}{}", vis, name.name, tps));
                self.indent();
                for m in methods {
                    let ps = m
                        .params
                        .iter()
                        .map(Self::fmt_param_inline)
                        .collect::<Vec<_>>()
                        .join(", ");
                    let ret = m
                        .return_ty
                        .as_ref()
                        .map(|t| format!(" -> {}", Self::fmt_type_inline(t)))
                        .unwrap_or_default();
                    self.line(&format!("Method {}({}){}", m.name.name, ps, ret));
                    if let Some(body) = &m.default_body {
                        self.indent();
                        self.fmt_fn_body(body);
                        self.dedent();
                    }
                }
                self.dedent();
            }
            StmtKind::OnDecl {
                trait_ty,
                target,
                methods,
            } => {
                if let Some(tr) = trait_ty {
                    self.line(&format!(
                        "OnDecl {} for {}",
                        Self::fmt_type_inline(tr),
                        Self::fmt_type_inline(target)
                    ));
                } else {
                    self.line(&format!("OnDecl {}", Self::fmt_type_inline(target)));
                }
                self.indent();
                for m in methods {
                    self.fmt_stmt(m);
                }
                self.dedent();
            }
            StmtKind::Import { path, items, alias } => {
                let mod_path = path
                    .iter()
                    .map(|i| i.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if let Some(items) = items {
                    let names = items
                        .iter()
                        .map(|it| match &it.alias {
                            Some(al) => format!("{} as {}", it.name.name, al.name),
                            None => it.name.name.clone(),
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.line(&format!("FromImport {} -> [{}]", mod_path, names));
                } else if let Some(al) = alias {
                    self.line(&format!("Import {} as {}", mod_path, al.name));
                } else {
                    self.line(&format!("Import {}", mod_path));
                }
            }
            StmtKind::ExternFn {
                abi,
                name,
                params,
                return_ty,
            } => {
                let ps = params
                    .iter()
                    .map(Self::fmt_param_inline)
                    .collect::<Vec<_>>()
                    .join(", ");
                let ret = return_ty
                    .as_ref()
                    .map(|t| format!(" -> {}", Self::fmt_type_inline(t)))
                    .unwrap_or_default();
                self.line(&format!("ExternFn {:?} {}({}){}", abi, name.name, ps, ret));
            }
            StmtKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            } => {
                self.fmt_if(condition, then_block, elif_branches, else_block);
            }
            StmtKind::While { condition, body } => {
                self.line("While");
                self.indent();
                self.fmt_expr(condition);
                self.fmt_block("Body", body);
                self.dedent();
            }
            StmtKind::For {
                pattern,
                iter,
                body,
            } => {
                self.line(&format!("For {}", Self::fmt_pattern_inline(pattern)));
                self.indent();
                self.line("In");
                self.indent();
                self.fmt_expr(iter);
                self.dedent();
                self.fmt_block("Body", body);
                self.dedent();
            }
            StmtKind::Match { subject, arms } => {
                self.line("Match");
                self.indent();
                self.fmt_expr(subject);
                for arm in arms {
                    self.line(&format!("Arm {}", Self::fmt_pattern_inline(&arm.pattern)));
                    self.indent();
                    if let Some(guard) = &arm.guard {
                        self.line("Guard");
                        self.indent();
                        self.fmt_expr(guard);
                        self.dedent();
                    }
                    match &arm.body {
                        MatchArmBody::Expr(e) => self.fmt_expr(e),
                        MatchArmBody::Block(b) => self.fmt_block("Block", b),
                    }
                    self.dedent();
                }
                self.dedent();
            }
            StmtKind::With { expr, alias, body } => {
                if let Some(al) = alias {
                    self.line(&format!("With as {}", al.name));
                } else {
                    self.line("With");
                }
                self.indent();
                self.fmt_expr(expr);
                self.fmt_block("Body", body);
                self.dedent();
            }
            StmtKind::Return(expr) => {
                self.line("Return");
                if let Some(e) = expr {
                    self.indent();
                    self.fmt_expr(e);
                    self.dedent();
                }
            }
            StmtKind::Break(expr) => {
                self.line("Break");
                if let Some(e) = expr {
                    self.indent();
                    self.fmt_expr(e);
                    self.dedent();
                }
            }
            StmtKind::Continue => self.line("Continue"),
            StmtKind::Assign { target, op, value } => {
                self.line(&format!("Assign ({})", op.as_str()));
                self.indent();
                self.fmt_expr(target);
                self.fmt_expr(value);
                self.dedent();
            }
            StmtKind::ExprStmt(expr) => {
                self.line("ExprStmt");
                self.indent();
                self.fmt_expr(expr);
                self.dedent();
            }
        }
    }

    fn fmt_if(
        &mut self,
        condition: &Expr,
        then_block: &Block,
        elif_branches: &[(Expr, Block)],
        else_block: &Option<Block>,
    ) {
        self.line("If");
        self.indent();
        self.line("Cond");
        self.indent();
        self.fmt_expr(condition);
        self.dedent();
        self.fmt_block("Then", then_block);
        for (cond, blk) in elif_branches {
            self.line("Elif");
            self.indent();
            self.fmt_expr(cond);
            self.fmt_block("Then", blk);
            self.dedent();
        }
        if let Some(eb) = else_block {
            self.fmt_block("Else", eb);
        }
        self.dedent();
    }

    fn fmt_expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Literal(lit) => self.line(&format!("Literal({})", Self::fmt_lit_inline(lit))),
            ExprKind::InterpString(parts) => {
                self.line("InterpString");
                self.indent();
                for part in parts {
                    match part {
                        StringPart::Text(t) => self.line(&format!("Text({:?})", t)),
                        StringPart::Expr(e) => self.fmt_expr(e),
                    }
                }
                self.dedent();
            }
            ExprKind::Ident(id) => self.line(&format!("Ident({})", id.name)),
            ExprKind::SelfRef => self.line("Self"),
            ExprKind::Unary { op, operand } => {
                self.line(&format!("Unary({})", op.as_str()));
                self.indent();
                self.fmt_expr(operand);
                self.dedent();
            }
            ExprKind::Binary { left, op, right } => {
                self.line(&format!("Binary({})", op.as_str()));
                self.indent();
                self.fmt_expr(left);
                self.fmt_expr(right);
                self.dedent();
            }
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                self.line(if *inclusive { "Range(..=)" } else { "Range(..)" });
                self.indent();
                if let Some(s) = start {
                    self.fmt_expr(s);
                }
                if let Some(e) = end {
                    self.fmt_expr(e);
                }
                self.dedent();
            }
            ExprKind::Try(inner) => {
                self.line("Try(!)");
                self.indent();
                self.fmt_expr(inner);
                self.dedent();
            }
            ExprKind::Call { callee, args } => {
                self.line("Call");
                self.indent();
                self.fmt_expr(callee);
                for arg in args {
                    if let Some(name) = &arg.name {
                        self.line(&format!("NamedArg({})", name.name));
                        self.indent();
                        self.fmt_expr(&arg.value);
                        self.dedent();
                    } else {
                        self.fmt_expr(&arg.value);
                    }
                }
                self.dedent();
            }
            ExprKind::Field { object, field } => {
                self.line(&format!("Field(.{})", field.name));
                self.indent();
                self.fmt_expr(object);
                self.dedent();
            }
            ExprKind::OptionalField { object, field } => {
                self.line(&format!("OptionalField(?.{})", field.name));
                self.indent();
                self.fmt_expr(object);
                self.dedent();
            }
            ExprKind::Index { object, index } => {
                self.line("Index");
                self.indent();
                self.fmt_expr(object);
                self.fmt_expr(index);
                self.dedent();
            }
            ExprKind::List(items) => {
                self.line("List");
                self.indent();
                for it in items {
                    self.fmt_expr(it);
                }
                self.dedent();
            }
            ExprKind::Map(entries) => {
                self.line("Map");
                self.indent();
                for (k, v) in entries {
                    self.line("Entry");
                    self.indent();
                    self.fmt_expr(k);
                    self.fmt_expr(v);
                    self.dedent();
                }
                self.dedent();
            }
            ExprKind::Tuple(items) => {
                self.line("Tuple");
                self.indent();
                for it in items {
                    self.fmt_expr(it);
                }
                self.dedent();
            }
            ExprKind::Lambda { params, body } => {
                let ps = params
                    .iter()
                    .map(Self::fmt_param_inline)
                    .collect::<Vec<_>>()
                    .join(", ");
                self.line(&format!("Lambda({})", ps));
                self.indent();
                match body {
                    LambdaBody::Expr(e) => self.fmt_expr(e),
                    LambdaBody::Block(b) => self.fmt_block("Body", b),
                }
                self.dedent();
            }
            ExprKind::Block(block) => self.fmt_block("Block", block),
            ExprKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            } => self.fmt_if(condition, then_block, elif_branches, else_block),
            ExprKind::Unsafe(block) => self.fmt_block("Unsafe", block),
        }
    }
}
