use crate::ast::*;

/// Formats an Astez [`Program`] into canonical, idiomatic `.az` source code (`az fmt`).
pub fn format_source(program: &Program) -> String {
    let mut f = Formatter::default();
    for (idx, stmt) in program.items.iter().enumerate() {
        if idx > 0 && needs_blank_before(stmt) {
            f.out.push('\n');
        }
        f.stmt(stmt);
    }
    f.out
}

fn needs_blank_before(stmt: &Stmt) -> bool {
    matches!(
        stmt.kind,
        StmtKind::FnDecl { .. }
            | StmtKind::TypeDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::OnDecl { .. }
    )
}

#[derive(Default)]
struct Formatter {
    out: String,
    level: usize,
}

impl Formatter {
    fn pad(&mut self) {
        for _ in 0..self.level {
            self.out.push_str("    ");
        }
    }

    fn fmt_type(ty: &TypeExpr) -> String {
        match &ty.kind {
            TypeKind::Named { name, generics } => {
                if generics.is_empty() {
                    name.name.clone()
                } else {
                    let gs = generics
                        .iter()
                        .map(Self::fmt_type)
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{}<{}>", name.name, gs)
                }
            }
            TypeKind::Slice(inner) => format!("[{}]", Self::fmt_type(inner)),
            TypeKind::Optional(inner) => format!("{}?", Self::fmt_type(inner)),
            TypeKind::Result { ok, err } => {
                format!("{} ! {}", Self::fmt_type(ok), Self::fmt_type(err))
            }
            TypeKind::Tuple(items) => {
                let ps = items
                    .iter()
                    .map(Self::fmt_type)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({})", ps)
            }
            TypeKind::Fn { params, ret } => {
                let ps = params
                    .iter()
                    .map(Self::fmt_type)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("fn({}) -> {}", ps, Self::fmt_type(ret))
            }
        }
    }

    fn fmt_param(&self, p: &Param) -> String {
        let mut s = String::new();
        if p.is_mut {
            s.push_str("mut ");
        }
        s.push_str(&p.name.name);
        if let Some(ty) = &p.ty {
            s.push_str(": ");
            s.push_str(&Self::fmt_type(ty));
        }
        if let Some(def) = &p.default {
            s.push_str(" = ");
            s.push_str(&self.fmt_expr(def));
        }
        s
    }

    fn fmt_pattern(&self, pat: &Pattern) -> String {
        match &pat.kind {
            PatternKind::Wildcard => "_".into(),
            PatternKind::Ident(id) => id.name.clone(),
            PatternKind::Literal(lit) => Self::fmt_lit(lit),
            PatternKind::Tuple(items) => {
                let ps = items
                    .iter()
                    .map(|p| self.fmt_pattern(p))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({})", ps)
            }
            PatternKind::Variant { path, fields } => {
                let head = path
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if fields.is_empty() {
                    head
                } else {
                    let fs = fields
                        .iter()
                        .map(|p| self.fmt_pattern(p))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{}({})", head, fs)
                }
            }
            PatternKind::Range {
                start,
                end,
                inclusive,
            } => format!(
                "{}{}{}",
                self.fmt_expr(start),
                if *inclusive { "..=" } else { ".." },
                self.fmt_expr(end)
            ),
            PatternKind::Or(alts) => alts
                .iter()
                .map(|p| self.fmt_pattern(p))
                .collect::<Vec<_>>()
                .join(" | "),
        }
    }

    fn fmt_lit(lit: &Literal) -> String {
        match lit {
            Literal::Int(v) => v.to_string(),
            Literal::UInt(v) => v.to_string(),
            Literal::Float(v) => {
                if v.fract() == 0.0 {
                    format!("{:.1}", v)
                } else {
                    v.to_string()
                }
            }
            Literal::Bool(b) => b.to_string(),
            Literal::Nil => "nil".into(),
            Literal::Str(s) => format!("{:?}", s),
            Literal::Char(c) => format!("{:?}", c),
        }
    }

    fn block(&mut self, blk: &Block) {
        if blk.stmts.is_empty() {
            self.out.push_str("{}");
            return;
        }
        self.out.push_str("{\n");
        self.level += 1;
        for s in &blk.stmts {
            self.stmt(s);
        }
        self.level -= 1;
        self.pad();
        self.out.push('}');
    }

    fn stmt(&mut self, stmt: &Stmt) {
        self.pad();
        match &stmt.kind {
            StmtKind::VarDecl {
                is_mut,
                pattern,
                ty,
                value,
            } => {
                if *is_mut {
                    self.out.push_str("mut ");
                }
                self.out.push_str(&self.fmt_pattern(pattern));
                if let Some(t) = ty {
                    self.out.push_str(": ");
                    self.out.push_str(&Self::fmt_type(t));
                }
                self.out.push_str(" := ");
                let val_str = self.fmt_expr(value);
                self.out.push_str(&val_str);
                self.out.push('\n');
            }
            StmtKind::FnDecl {
                is_pub,
                name,
                type_params,
                params,
                return_ty,
                body,
            } => {
                if *is_pub {
                    self.out.push_str("pub ");
                }
                self.out.push_str("fn ");
                self.out.push_str(&name.name);
                if !type_params.is_empty() {
                    let tps = type_params
                        .iter()
                        .map(|t| t.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.out.push_str(&format!("<{}>", tps));
                }
                let ps = params
                    .iter()
                    .map(|p| self.fmt_param(p))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.out.push_str(&format!("({})", ps));
                if let Some(rt) = return_ty {
                    self.out.push_str(" -> ");
                    self.out.push_str(&Self::fmt_type(rt));
                }
                match body {
                    FnBody::Expr(e) => {
                        self.out.push_str(" = ");
                        let es = self.fmt_expr(e);
                        self.out.push_str(&es);
                        self.out.push('\n');
                    }
                    FnBody::Block(b) => {
                        self.out.push(' ');
                        self.block(b);
                        self.out.push('\n');
                    }
                }
            }
            StmtKind::TypeDecl {
                is_pub,
                name,
                type_params,
                fields,
            } => {
                if *is_pub {
                    self.out.push_str("pub ");
                }
                self.out.push_str("type ");
                self.out.push_str(&name.name);
                if !type_params.is_empty() {
                    let tps = type_params
                        .iter()
                        .map(|t| t.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.out.push_str(&format!("<{}>", tps));
                }
                self.out.push_str(" {\n");
                self.level += 1;
                for f in fields {
                    self.pad();
                    if f.is_pub {
                        self.out.push_str("pub ");
                    }
                    self.out.push_str(&f.name.name);
                    self.out.push_str(": ");
                    self.out.push_str(&Self::fmt_type(&f.ty));
                    if let Some(def) = &f.default {
                        self.out.push_str(" = ");
                        let ds = self.fmt_expr(def);
                        self.out.push_str(&ds);
                    }
                    self.out.push('\n');
                }
                self.level -= 1;
                self.pad();
                self.out.push_str("}\n");
            }
            StmtKind::EnumDecl {
                is_pub,
                name,
                type_params,
                variants,
            } => {
                if *is_pub {
                    self.out.push_str("pub ");
                }
                self.out.push_str("enum ");
                self.out.push_str(&name.name);
                if !type_params.is_empty() {
                    let tps = type_params
                        .iter()
                        .map(|t| t.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.out.push_str(&format!("<{}>", tps));
                }
                self.out.push_str(" {\n");
                self.level += 1;
                for v in variants {
                    self.pad();
                    self.out.push_str(&v.name.name);
                    if !v.fields.is_empty() {
                        let fs = v
                            .fields
                            .iter()
                            .map(Self::fmt_type)
                            .collect::<Vec<_>>()
                            .join(", ");
                        self.out.push_str(&format!("({})", fs));
                    }
                    self.out.push('\n');
                }
                self.level -= 1;
                self.pad();
                self.out.push_str("}\n");
            }
            StmtKind::TraitDecl {
                is_pub,
                name,
                methods,
                ..
            } => {
                if *is_pub {
                    self.out.push_str("pub ");
                }
                self.out.push_str(&format!("trait {} {{\n", name.name));
                self.level += 1;
                for m in methods {
                    self.pad();
                    let ps = m
                        .params
                        .iter()
                        .map(|p| self.fmt_param(p))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.out.push_str(&format!("fn {}({})", m.name.name, ps));
                    if let Some(rt) = &m.return_ty {
                        self.out.push_str(" -> ");
                        self.out.push_str(&Self::fmt_type(rt));
                    }
                    self.out.push('\n');
                }
                self.level -= 1;
                self.pad();
                self.out.push_str("}\n");
            }
            StmtKind::OnDecl {
                trait_ty,
                target,
                methods,
            } => {
                self.out.push_str("on ");
                if let Some(tr) = trait_ty {
                    self.out.push_str(&Self::fmt_type(tr));
                    self.out.push_str(" for ");
                }
                self.out.push_str(&Self::fmt_type(target));
                self.out.push_str(" {\n");
                self.level += 1;
                for (i, m) in methods.iter().enumerate() {
                    if i > 0 {
                        self.out.push('\n');
                    }
                    self.stmt(m);
                }
                self.level -= 1;
                self.pad();
                self.out.push_str("}\n");
            }
            StmtKind::ExternFn {
                abi,
                name,
                params,
                return_ty,
            } => {
                let ps = params
                    .iter()
                    .map(|p| self.fmt_param(p))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.out
                    .push_str(&format!("extern {:?} fn {}({})", abi, name.name, ps));
                if let Some(rt) = return_ty {
                    self.out.push_str(" -> ");
                    self.out.push_str(&Self::fmt_type(rt));
                }
                self.out.push('\n');
            }
            StmtKind::Import { path, items, alias } => {
                let mp = path
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if let Some(its) = items {
                    let list = its
                        .iter()
                        .map(|it| match &it.alias {
                            Some(al) => format!("{} as {}", it.name.name, al.name),
                            None => it.name.name.clone(),
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.out.push_str(&format!("from {} import {}\n", mp, list));
                } else if let Some(al) = alias {
                    self.out
                        .push_str(&format!("import {} as {}\n", mp, al.name));
                } else {
                    self.out.push_str(&format!("import {}\n", mp));
                }
            }
            StmtKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            } => {
                let c = self.fmt_expr(condition);
                self.out.push_str(&format!("if {} ", c));
                self.block(then_block);
                for (ec, eb) in elif_branches {
                    let ecs = self.fmt_expr(ec);
                    self.out.push_str(&format!(" elif {} ", ecs));
                    self.block(eb);
                }
                if let Some(eb) = else_block {
                    self.out.push_str(" else ");
                    self.block(eb);
                }
                self.out.push('\n');
            }
            StmtKind::While { condition, body } => {
                let c = self.fmt_expr(condition);
                self.out.push_str(&format!("while {} ", c));
                self.block(body);
                self.out.push('\n');
            }
            StmtKind::For {
                pattern,
                iter,
                body,
            } => {
                let p = self.fmt_pattern(pattern);
                let it = self.fmt_expr(iter);
                self.out.push_str(&format!("for {} in {} ", p, it));
                self.block(body);
                self.out.push('\n');
            }
            StmtKind::Match { subject, arms } => {
                let s = self.fmt_expr(subject);
                self.out.push_str(&format!("match {} {{\n", s));
                self.level += 1;
                for arm in arms {
                    self.pad();
                    let p = self.fmt_pattern(&arm.pattern);
                    self.out.push_str(&p);
                    if let Some(g) = &arm.guard {
                        let gs = self.fmt_expr(g);
                        self.out.push_str(&format!(" if {}", gs));
                    }
                    self.out.push_str(" => ");
                    match &arm.body {
                        MatchArmBody::Expr(e) => {
                            let es = self.fmt_expr(e);
                            self.out.push_str(&es);
                        }
                        MatchArmBody::Block(b) => self.block(b),
                    }
                    self.out.push('\n');
                }
                self.level -= 1;
                self.pad();
                self.out.push_str("}\n");
            }
            StmtKind::With { expr, alias, body } => {
                let e = self.fmt_expr(expr);
                self.out.push_str(&format!("with {}", e));
                if let Some(al) = alias {
                    self.out.push_str(&format!(" as {}", al.name));
                }
                self.out.push(' ');
                self.block(body);
                self.out.push('\n');
            }
            StmtKind::Return(opt) => {
                if let Some(e) = opt {
                    let es = self.fmt_expr(e);
                    self.out.push_str(&format!("return {}\n", es));
                } else {
                    self.out.push_str("return\n");
                }
            }
            StmtKind::Break(opt) => {
                if let Some(e) = opt {
                    let es = self.fmt_expr(e);
                    self.out.push_str(&format!("break {}\n", es));
                } else {
                    self.out.push_str("break\n");
                }
            }
            StmtKind::Continue => self.out.push_str("continue\n"),
            StmtKind::Assign { target, op, value } => {
                let t = self.fmt_expr(target);
                let v = self.fmt_expr(value);
                self.out.push_str(&format!("{} {} {}\n", t, op.as_str(), v));
            }
            StmtKind::ExprStmt(e) => {
                let es = self.fmt_expr(e);
                self.out.push_str(&es);
                self.out.push('\n');
            }
        }
    }

    fn fmt_expr(&self, expr: &Expr) -> String {
        match &expr.kind {
            ExprKind::Literal(l) => Self::fmt_lit(l),
            ExprKind::InterpString(parts) => {
                let mut s = String::from("\"");
                for p in parts {
                    match p {
                        StringPart::Text(t) => {
                            for ch in t.chars() {
                                match ch {
                                    '\\' => s.push_str("\\\\"),
                                    '"' => s.push_str("\\\""),
                                    '\n' => s.push_str("\\n"),
                                    '\t' => s.push_str("\\t"),
                                    '$' => s.push_str("\\$"),
                                    _ => s.push(ch),
                                }
                            }
                        }
                        StringPart::Expr(e) => match &e.kind {
                            ExprKind::Ident(id) => {
                                s.push('$');
                                s.push_str(&id.name);
                            }
                            _ => {
                                s.push_str("$(");
                                s.push_str(&self.fmt_expr(e));
                                s.push(')');
                            }
                        },
                    }
                }
                s.push('"');
                s
            }
            ExprKind::Ident(id) => id.name.clone(),
            ExprKind::SelfRef => "self".into(),
            ExprKind::Unary { op, operand } => match op {
                UnaryOp::Not => format!("not {}", self.fmt_expr(operand)),
                _ => format!("{}{}", op.as_str(), self.fmt_expr(operand)),
            },
            ExprKind::Binary { left, op, right } => {
                format!(
                    "{} {} {}",
                    self.fmt_expr(left),
                    op.as_str(),
                    self.fmt_expr(right)
                )
            }
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => format!(
                "{}{}{}",
                start.as_ref().map(|e| self.fmt_expr(e)).unwrap_or_default(),
                if *inclusive { "..=" } else { ".." },
                end.as_ref().map(|e| self.fmt_expr(e)).unwrap_or_default()
            ),
            ExprKind::Try(inner) => format!("{}!", self.fmt_expr(inner)),
            ExprKind::Call { callee, args } => {
                let as_str = args
                    .iter()
                    .map(|a| match &a.name {
                        Some(n) => format!("{}: {}", n.name, self.fmt_expr(&a.value)),
                        None => self.fmt_expr(&a.value),
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{}({})", self.fmt_expr(callee), as_str)
            }
            ExprKind::Field { object, field } => {
                format!("{}.{}", self.fmt_expr(object), field.name)
            }
            ExprKind::OptionalField { object, field } => {
                format!("{}?.{}", self.fmt_expr(object), field.name)
            }
            ExprKind::Index { object, index } => {
                format!("{}[{}]", self.fmt_expr(object), self.fmt_expr(index))
            }
            ExprKind::List(items) => {
                let ps = items
                    .iter()
                    .map(|e| self.fmt_expr(e))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("[{}]", ps)
            }
            ExprKind::Tuple(items) => {
                let ps = items
                    .iter()
                    .map(|e| self.fmt_expr(e))
                    .collect::<Vec<_>>()
                    .join(", ");
                if items.len() == 1 {
                    format!("({},)", ps)
                } else {
                    format!("({})", ps)
                }
            }
            ExprKind::Map(entries) => {
                if entries.is_empty() {
                    return "#{}".into();
                }
                let ps = entries
                    .iter()
                    .map(|(k, v)| format!("{}: {}", self.fmt_expr(k), self.fmt_expr(v)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{{{}}}", ps)
            }
            ExprKind::Lambda { params, body } => {
                let phead = if params.len() == 1
                    && params[0].ty.is_none()
                    && !params[0].is_mut
                    && params[0].default.is_none()
                {
                    params[0].name.name.clone()
                } else {
                    let ps = params
                        .iter()
                        .map(|p| self.fmt_param(p))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("({})", ps)
                };
                match body {
                    LambdaBody::Expr(e) => format!("{} -> {}", phead, self.fmt_expr(e)),
                    LambdaBody::Block(b) => {
                        let mut sub = Formatter {
                            out: String::new(),
                            level: self.level,
                        };
                        sub.block(b);
                        format!("{} -> {}", phead, sub.out)
                    }
                }
            }
            ExprKind::Block(b) => {
                let mut sub = Formatter {
                    out: String::new(),
                    level: self.level,
                };
                sub.block(b);
                sub.out
            }
            ExprKind::If {
                condition,
                then_block,
                else_block,
                ..
            } => {
                let mut sub = Formatter {
                    out: String::new(),
                    level: self.level,
                };
                sub.out
                    .push_str(&format!("if {} ", self.fmt_expr(condition)));
                sub.block(then_block);
                if let Some(eb) = else_block {
                    sub.out.push_str(" else ");
                    sub.block(eb);
                }
                sub.out
            }
            ExprKind::Unsafe(b) => {
                let mut sub = Formatter {
                    out: String::new(),
                    level: self.level,
                };
                sub.out.push_str("unsafe ");
                sub.block(b);
                sub.out
            }
        }
    }
}
