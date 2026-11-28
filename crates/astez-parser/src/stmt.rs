use astez_ast::*;
use astez_diagnostics::Diagnostic;
use astez_lexer::TokenKind;

use crate::Parser;

impl<'a> Parser<'a> {
    pub(crate) fn parse_stmt(&mut self) -> Result<Stmt, ()> {
        match &self.current().kind {
            TokenKind::KwPub => self.parse_pub_decl(),
            TokenKind::KwFn => self.parse_fn_decl(false),
            TokenKind::KwType => self.parse_type_decl(false),
            TokenKind::KwEnum => self.parse_enum_decl(false),
            TokenKind::KwTrait => self.parse_trait_decl(false),
            TokenKind::KwOn => self.parse_on_decl(),
            TokenKind::KwExtern => self.parse_extern_fn(),
            TokenKind::KwImport => self.parse_import(),
            TokenKind::KwFrom => self.parse_from_import(),
            TokenKind::KwMut => self.parse_var_decl(true),
            TokenKind::KwIf => self.parse_if_stmt(),
            TokenKind::KwWhile => self.parse_while_stmt(),
            TokenKind::KwFor => self.parse_for_stmt(),
            TokenKind::KwMatch => self.parse_match_stmt(),
            TokenKind::KwWith => self.parse_with_stmt(),
            TokenKind::KwReturn => self.parse_return_stmt(),
            TokenKind::KwBreak => self.parse_break_stmt(),
            TokenKind::KwContinue => self.parse_continue_stmt(),
            _ if self.is_short_var_decl() => self.parse_var_decl(false),
            _ => self.parse_expr_or_assign_stmt(),
        }
    }

    /// Detects immutable short declarations: `x := expr`, `x: T := expr`, `(a, b) := expr`.
    fn is_short_var_decl(&self) -> bool {
        match &self.current().kind {
            TokenKind::Ident(_) => match self.peek_kind(1) {
                Some(TokenKind::ColonEq) => true,
                Some(TokenKind::Colon) => {
                    let mut offset = 2;
                    let mut angle_depth = 0usize;
                    let mut paren_depth = 0usize;
                    let mut bracket_depth = 0usize;
                    while let Some(kind) = self.peek_kind(offset) {
                        match kind {
                            TokenKind::Lt => angle_depth += 1,
                            TokenKind::Gt => angle_depth = angle_depth.saturating_sub(1),
                            TokenKind::LParen => paren_depth += 1,
                            TokenKind::RParen => paren_depth = paren_depth.saturating_sub(1),
                            TokenKind::LBracket => bracket_depth += 1,
                            TokenKind::RBracket => bracket_depth = bracket_depth.saturating_sub(1),
                            TokenKind::ColonEq
                                if angle_depth == 0 && paren_depth == 0 && bracket_depth == 0 =>
                            {
                                return true;
                            }
                            TokenKind::Newline
                            | TokenKind::Semicolon
                            | TokenKind::LBrace
                            | TokenKind::RBrace
                            | TokenKind::Eq
                            | TokenKind::Eof => return false,
                            _ => {}
                        }
                        offset += 1;
                    }
                    false
                }
                _ => false,
            },
            TokenKind::LParen => {
                let mut offset = 1;
                let mut depth = 1usize;
                while let Some(kind) = self.peek_kind(offset) {
                    match kind {
                        TokenKind::LParen => depth += 1,
                        TokenKind::RParen => {
                            depth -= 1;
                            if depth == 0 {
                                return matches!(self.peek_kind(offset + 1), Some(TokenKind::ColonEq));
                            }
                        }
                        TokenKind::Eof => return false,
                        _ => {}
                    }
                    offset += 1;
                }
                false
            }
            _ => false,
        }
    }

    fn parse_pub_decl(&mut self) -> Result<Stmt, ()> {
        let pub_tok = self.bump();
        let mut stmt = match &self.current().kind {
            TokenKind::KwFn => self.parse_fn_decl(true)?,
            TokenKind::KwType => self.parse_type_decl(true)?,
            TokenKind::KwEnum => self.parse_enum_decl(true)?,
            TokenKind::KwTrait => self.parse_trait_decl(true)?,
            other => {
                let span = self.current().span;
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "`pub` can only precede `fn`, `type`, `enum`, or `trait`, found {}",
                        other.description()
                    ))
                    .with_code("E0105")
                    .with_label(span, "expected declaration after `pub`"),
                );
                return Err(());
            }
        };
        stmt.span = pub_tok.span.merge(stmt.span);
        Ok(stmt)
    }

    pub(crate) fn parse_block(&mut self, context: &str) -> Result<Block, ()> {
        let open = self.expect_lbrace(context)?;
        let mut stmts = Vec::new();
        self.skip_newlines();

        while !self.is_eof() && !self.check(&TokenKind::RBrace) {
            match self.parse_stmt() {
                Ok(s) => stmts.push(s),
                Err(()) => self.synchronize(),
            }
            self.skip_newlines();
        }

        let close = self.expect(&TokenKind::RBrace, "E0125")?;
        Ok(Block {
            stmts,
            span: open.span.merge(close.span),
        })
    }

    pub(crate) fn parse_type_params(&mut self) -> Result<Vec<Ident>, ()> {
        let mut params = Vec::new();
        if !self.eat(&TokenKind::Lt) {
            return Ok(params);
        }
        while !self.is_eof() && !self.check(&TokenKind::Gt) {
            params.push(self.expect_ident("for type parameter")?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Gt, "E0108")?;
        Ok(params)
    }

    pub(crate) fn parse_params(&mut self) -> Result<Vec<Param>, ()> {
        self.expect(&TokenKind::LParen, "E0109")?;
        let mut params = Vec::new();
        while !self.is_eof() && !self.check(&TokenKind::RParen) {
            params.push(self.parse_param()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "E0110")?;
        Ok(params)
    }

    fn parse_param(&mut self) -> Result<Param, ()> {
        let start = self.current().span;
        let is_mut = self.eat(&TokenKind::KwMut);

        let name = match &self.current().kind {
            TokenKind::KwSelf => {
                let tok = self.bump();
                Ident::new("self", tok.span)
            }
            _ => self.expect_ident("for parameter")?,
        };

        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };

        let default = if self.eat(&TokenKind::Eq) {
            Some(self.parse_expr()?)
        } else {
            None
        };

        let end = self.prev_span();
        Ok(Param {
            is_mut,
            name,
            ty,
            default,
            span: start.merge(end),
        })
    }

    fn parse_fn_decl(&mut self, is_pub: bool) -> Result<Stmt, ()> {
        let start = self.bump().span; // `fn`
        let name = self.expect_ident("for function name")?;
        let type_params = self.parse_type_params()?;
        let params = self.parse_params()?;
        let return_ty = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };

        let (body, end_span) = if self.eat(&TokenKind::Eq) {
            self.skip_newlines();
            let expr = self.parse_expr()?;
            let sp = expr.span;
            self.consume_stmt_end();
            (FnBody::Expr(expr), sp)
        } else {
            let block = self.parse_block("after function signature")?;
            let sp = block.span;
            (FnBody::Block(block), sp)
        };

        Ok(Stmt {
            kind: StmtKind::FnDecl {
                is_pub,
                name,
                type_params,
                params,
                return_ty,
                body,
            },
            span: start.merge(end_span),
        })
    }

    fn parse_type_decl(&mut self, is_pub: bool) -> Result<Stmt, ()> {
        let start = self.bump().span; // `type`
        let name = self.expect_ident("for type name")?;
        let type_params = self.parse_type_params()?;
        self.expect_lbrace("after type header")?;

        let mut fields = Vec::new();
        self.skip_newlines();
        while !self.is_eof() && !self.check(&TokenKind::RBrace) {
            let f_start = self.current().span;
            let f_pub = self.eat(&TokenKind::KwPub);
            let f_name = self.expect_ident("for type field")?;
            self.expect(&TokenKind::Colon, "E0111")?;
            let ty = self.parse_type()?;
            let default = if self.eat(&TokenKind::Eq) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            let f_end = self.prev_span();
            fields.push(TypeField {
                is_pub: f_pub,
                name: f_name,
                ty,
                default,
                span: f_start.merge(f_end),
            });
            if !self.eat(&TokenKind::Comma) {
                self.skip_newlines();
            } else {
                self.skip_newlines();
            }
        }
        let close = self.expect(&TokenKind::RBrace, "E0125")?;

        Ok(Stmt {
            kind: StmtKind::TypeDecl {
                is_pub,
                name,
                type_params,
                fields,
            },
            span: start.merge(close.span),
        })
    }

    fn parse_enum_decl(&mut self, is_pub: bool) -> Result<Stmt, ()> {
        let start = self.bump().span; // `enum`
        let name = self.expect_ident("for enum name")?;
        let type_params = self.parse_type_params()?;
        self.expect_lbrace("after enum header")?;

        let mut variants = Vec::new();
        self.skip_newlines();
        while !self.is_eof() && !self.check(&TokenKind::RBrace) {
            let v_start = self.current().span;
            let v_name = self.expect_ident("for enum variant")?;
            let mut fields = Vec::new();
            if self.eat(&TokenKind::LParen) {
                while !self.is_eof() && !self.check(&TokenKind::RParen) {
                    fields.push(self.parse_type()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen, "E0110")?;
            }
            let v_end = self.prev_span();
            variants.push(EnumVariant {
                name: v_name,
                fields,
                span: v_start.merge(v_end),
            });
            let _ = self.eat(&TokenKind::Comma);
            self.skip_newlines();
        }
        let close = self.expect(&TokenKind::RBrace, "E0125")?;

        Ok(Stmt {
            kind: StmtKind::EnumDecl {
                is_pub,
                name,
                type_params,
                variants,
            },
            span: start.merge(close.span),
        })
    }

    fn parse_trait_decl(&mut self, is_pub: bool) -> Result<Stmt, ()> {
        let start = self.bump().span; // `trait`
        let name = self.expect_ident("for trait name")?;
        let type_params = self.parse_type_params()?;
        self.expect_lbrace("after trait header")?;

        let mut methods = Vec::new();
        self.skip_newlines();
        while !self.is_eof() && !self.check(&TokenKind::RBrace) {
            let m_start = self.expect(&TokenKind::KwFn, "E0112")?.span;
            let m_name = self.expect_ident("for trait method")?;
            let m_tps = self.parse_type_params()?;
            let params = self.parse_params()?;
            let return_ty = if self.eat(&TokenKind::Arrow) {
                Some(self.parse_type()?)
            } else {
                None
            };
            let default_body = if self.eat(&TokenKind::Eq) {
                self.skip_newlines();
                let expr = self.parse_expr()?;
                self.consume_stmt_end();
                Some(FnBody::Expr(expr))
            } else if self.check(&TokenKind::LBrace) {
                Some(FnBody::Block(
                    self.parse_block("after trait method signature")?,
                ))
            } else {
                self.consume_stmt_end();
                None
            };
            let m_end = self.prev_span();
            methods.push(TraitMethod {
                name: m_name,
                type_params: m_tps,
                params,
                return_ty,
                default_body,
                span: m_start.merge(m_end),
            });
            self.skip_newlines();
        }
        let close = self.expect(&TokenKind::RBrace, "E0125")?;

        Ok(Stmt {
            kind: StmtKind::TraitDecl {
                is_pub,
                name,
                type_params,
                methods,
            },
            span: start.merge(close.span),
        })
    }

    fn parse_on_decl(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `on`
        let first_ty = self.parse_type()?;
        let (trait_ty, target) = if self.eat(&TokenKind::KwFor) {
            let target = self.parse_type()?;
            (Some(first_ty), target)
        } else {
            (None, first_ty)
        };

        self.expect_lbrace("after `on` header")?;

        let mut methods = Vec::new();
        self.skip_newlines();
        while !self.is_eof() && !self.check(&TokenKind::RBrace) {
            let is_pub = self.eat(&TokenKind::KwPub);
            if self.check(&TokenKind::KwFn) {
                methods.push(self.parse_fn_decl(is_pub)?);
            } else {
                let tok = self.current().clone();
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "expected `fn` inside `on` block, found {}",
                        tok.kind.description()
                    ))
                    .with_code("E0113")
                    .with_label(tok.span, "only methods (`fn`) are allowed inside `on`"),
                );
                self.synchronize();
            }
            self.skip_newlines();
        }
        let close = self.expect(&TokenKind::RBrace, "E0125")?;

        Ok(Stmt {
            kind: StmtKind::OnDecl {
                trait_ty,
                target,
                methods,
            },
            span: start.merge(close.span),
        })
    }

    fn parse_extern_fn(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `extern`
        let abi = match &self.current().kind {
            TokenKind::StringLit(s) => {
                let s = s.clone();
                self.bump();
                s
            }
            _ => "C".to_string(),
        };
        self.expect(&TokenKind::KwFn, "E0114")?;
        let name = self.expect_ident("for extern function name")?;
        let params = self.parse_params()?;
        let return_ty = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let end = self.prev_span();
        self.consume_stmt_end();
        Ok(Stmt {
            kind: StmtKind::ExternFn {
                abi,
                name,
                params,
                return_ty,
            },
            span: start.merge(end),
        })
    }

    fn parse_module_path(&mut self) -> Result<Vec<Ident>, ()> {
        let mut path = vec![self.expect_ident("for module name")?];
        while self.eat(&TokenKind::Dot) {
            path.push(self.expect_ident("in module path")?);
        }
        Ok(path)
    }

    fn parse_import(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `import`
        let path = self.parse_module_path()?;
        let alias = if self.eat(&TokenKind::KwAs) {
            Some(self.expect_ident("for import alias")?)
        } else {
            None
        };
        let end = self.prev_span();
        self.consume_stmt_end();
        Ok(Stmt {
            kind: StmtKind::Import {
                path,
                items: None,
                alias,
            },
            span: start.merge(end),
        })
    }

    fn parse_from_import(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `from`
        let path = self.parse_module_path()?;
        self.expect(&TokenKind::KwImport, "E0115")?;

        let mut items = Vec::new();
        loop {
            let item_start = self.current().span;
            let name = self.expect_ident("for imported symbol")?;
            let alias = if self.eat(&TokenKind::KwAs) {
                Some(self.expect_ident("for import alias")?)
            } else {
                None
            };
            let item_end = self.prev_span();
            items.push(ImportItem {
                name,
                alias,
                span: item_start.merge(item_end),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let end = self.prev_span();
        self.consume_stmt_end();
        Ok(Stmt {
            kind: StmtKind::Import {
                path,
                items: Some(items),
                alias: None,
            },
            span: start.merge(end),
        })
    }

    fn parse_var_decl(&mut self, is_mut: bool) -> Result<Stmt, ()> {
        let start = self.current().span;
        if is_mut {
            self.bump(); // `mut`
        }
        let pattern = self.parse_pattern()?;
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::ColonEq, "E0116")?;
        let value = self.parse_expr()?;
        let end = value.span;
        self.consume_stmt_end();
        Ok(Stmt {
            kind: StmtKind::VarDecl {
                is_mut,
                pattern,
                ty,
                value,
            },
            span: start.merge(end),
        })
    }

    pub(crate) fn parse_if_parts(
        &mut self,
    ) -> Result<(Expr, Block, Vec<(Expr, Block)>, Option<Block>), ()> {
        let condition = self.parse_expr()?;
        let then_block = self.parse_block("after `if` condition")?;

        let mut elif_branches = Vec::new();
        loop {
            let (nls, next) = self.peek_past_newlines();
            if matches!(next, Some(TokenKind::KwElif)) {
                for _ in 0..nls {
                    self.bump();
                }
                self.bump(); // `elif`
                let cond = self.parse_expr()?;
                let blk = self.parse_block("after `elif` condition")?;
                elif_branches.push((cond, blk));
            } else {
                break;
            }
        }

        let (nls, next) = self.peek_past_newlines();
        let else_block = if matches!(next, Some(TokenKind::KwElse)) {
            for _ in 0..nls {
                self.bump();
            }
            self.bump(); // `else`
            Some(self.parse_block("after `else`")?)
        } else {
            None
        };

        Ok((condition, then_block, elif_branches, else_block))
    }

    fn parse_if_stmt(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `if`
        let (condition, then_block, elif_branches, else_block) = self.parse_if_parts()?;
        let end = self.prev_span();
        Ok(Stmt {
            kind: StmtKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            },
            span: start.merge(end),
        })
    }

    fn parse_while_stmt(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `while`
        let condition = self.parse_expr()?;
        let body = self.parse_block("after `while` condition")?;
        let span = start.merge(body.span);
        Ok(Stmt {
            kind: StmtKind::While { condition, body },
            span,
        })
    }

    fn parse_for_stmt(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `for`
        let pattern = self.parse_pattern()?;
        self.expect(&TokenKind::KwIn, "E0117")?;
        let iter = self.parse_expr()?;
        let body = self.parse_block("after `for` iterable")?;
        let span = start.merge(body.span);
        Ok(Stmt {
            kind: StmtKind::For {
                pattern,
                iter,
                body,
            },
            span,
        })
    }

    fn parse_match_stmt(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `match`
        let subject = self.parse_expr()?;
        self.expect_lbrace("after `match` expression")?;

        let mut arms = Vec::new();
        self.skip_newlines();
        while !self.is_eof() && !self.check(&TokenKind::RBrace) {
            let arm_start = self.current().span;
            let pattern = self.parse_pattern()?;
            let guard = if self.eat(&TokenKind::KwIf) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            self.expect(&TokenKind::FatArrow, "E0118")?;

            let body = if self.check(&TokenKind::LBrace) {
                MatchArmBody::Block(self.parse_block("for match arm")?)
            } else if self.check(&TokenKind::KwReturn)
                || self.check(&TokenKind::KwBreak)
                || self.check(&TokenKind::KwContinue)
            {
                let stmt = self.parse_stmt()?;
                let s_span = stmt.span;
                MatchArmBody::Block(Block {
                    stmts: vec![stmt],
                    span: s_span,
                })
            } else {
                let expr = self.parse_expr()?;
                MatchArmBody::Expr(expr)
            };

            let arm_end = self.prev_span();
            arms.push(MatchArm {
                pattern,
                guard,
                body,
                span: arm_start.merge(arm_end),
            });
            let _ = self.eat(&TokenKind::Comma);
            self.skip_newlines();
        }

        let close = self.expect(&TokenKind::RBrace, "E0125")?;
        Ok(Stmt {
            kind: StmtKind::Match { subject, arms },
            span: start.merge(close.span),
        })
    }

    fn parse_with_stmt(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `with`
        let expr = self.parse_expr()?;
        let alias = if self.eat(&TokenKind::KwAs) {
            Some(self.expect_ident("after `as` in `with` statement")?)
        } else {
            None
        };
        let body = self.parse_block("after `with` header")?;
        let span = start.merge(body.span);
        Ok(Stmt {
            kind: StmtKind::With { expr, alias, body },
            span,
        })
    }

    fn parse_return_stmt(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `return`
        let value = if self.check(&TokenKind::Newline)
            || self.check(&TokenKind::Semicolon)
            || self.check(&TokenKind::RBrace)
            || self.is_eof()
        {
            None
        } else {
            Some(self.parse_expr()?)
        };
        let end = self.prev_span();
        self.consume_stmt_end();
        Ok(Stmt {
            kind: StmtKind::Return(value),
            span: start.merge(end),
        })
    }

    fn parse_break_stmt(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span; // `break`
        let value = if self.check(&TokenKind::Newline)
            || self.check(&TokenKind::Semicolon)
            || self.check(&TokenKind::RBrace)
            || self.is_eof()
        {
            None
        } else {
            Some(self.parse_expr()?)
        };
        let end = self.prev_span();
        self.consume_stmt_end();
        Ok(Stmt {
            kind: StmtKind::Break(value),
            span: start.merge(end),
        })
    }

    fn parse_continue_stmt(&mut self) -> Result<Stmt, ()> {
        let span = self.bump().span;
        self.consume_stmt_end();
        Ok(Stmt {
            kind: StmtKind::Continue,
            span,
        })
    }

    fn parse_expr_or_assign_stmt(&mut self) -> Result<Stmt, ()> {
        let expr = self.parse_expr()?;
        let assign_op = match self.current().kind {
            TokenKind::Eq => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::AddAssign),
            TokenKind::MinusEq => Some(AssignOp::SubAssign),
            TokenKind::StarEq => Some(AssignOp::MulAssign),
            TokenKind::SlashEq => Some(AssignOp::DivAssign),
            TokenKind::PercentEq => Some(AssignOp::ModAssign),
            _ => None,
        };

        if let Some(op) = assign_op {
            self.bump();
            let value = self.parse_expr()?;
            let span = expr.span.merge(value.span);
            self.consume_stmt_end();
            Ok(Stmt {
                kind: StmtKind::Assign {
                    target: expr,
                    op,
                    value,
                },
                span,
            })
        } else {
            let span = expr.span;
            self.consume_stmt_end();
            Ok(Stmt {
                kind: StmtKind::ExprStmt(expr),
                span,
            })
        }
    }
}
