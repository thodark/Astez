use astez_ast::*;
use astez_diagnostics::Diagnostic;
use astez_lexer::TokenKind;

use crate::Parser;

// Binding powers for Pratt parsing (higher binds tighter).
const BP_PIPE: u8 = 2;
const BP_COALESCE: u8 = 4;
const BP_OR: u8 = 6;
const BP_AND: u8 = 8;
const BP_COMPARE: u8 = 10;
const BP_RANGE: u8 = 12;
const BP_BIT_OR: u8 = 14;
const BP_BIT_XOR: u8 = 16;
const BP_BIT_AND: u8 = 18;
const BP_SHIFT: u8 = 20;
const BP_ADD: u8 = 22;
const BP_MUL: u8 = 24;
const BP_POW: u8 = 26;
const BP_UNARY: u8 = 28;
const BP_POSTFIX: u8 = 30;

impl<'a> Parser<'a> {
    pub(crate) fn parse_expr(&mut self) -> Result<Expr, ()> {
        self.parse_expr_bp(0)
    }

    pub(crate) fn parse_expr_bp(&mut self, min_bp: u8) -> Result<Expr, ()> {
        let mut lhs = self.parse_prefix()?;

        loop {
            // Allow multi-line method chaining (`.foo()`, `?.bar`)
            if min_bp <= BP_POSTFIX && self.check(&TokenKind::Newline) {
                let (nls, next) = self.peek_past_newlines();
                if matches!(next, Some(TokenKind::Dot | TokenKind::QuestionDot)) {
                    for _ in 0..nls {
                        self.bump();
                    }
                }
            }

            // Postfix operators bind tightest
            if min_bp <= BP_POSTFIX {
                match self.current().kind {
                    TokenKind::LParen => {
                        lhs = self.parse_call_postfix(lhs)?;
                        continue;
                    }
                    TokenKind::LBracket => {
                        lhs = self.parse_index_postfix(lhs)?;
                        continue;
                    }
                    TokenKind::Dot => {
                        self.bump();
                        let field = self.expect_ident("after '.'")?;
                        let span = lhs.span.merge(field.span);
                        lhs = Expr {
                            kind: ExprKind::Field {
                                object: Box::new(lhs),
                                field,
                            },
                            span,
                        };
                        continue;
                    }
                    TokenKind::QuestionDot => {
                        self.bump();
                        let field = self.expect_ident("after '?.'")?;
                        let span = lhs.span.merge(field.span);
                        lhs = Expr {
                            kind: ExprKind::OptionalField {
                                object: Box::new(lhs),
                                field,
                            },
                            span,
                        };
                        continue;
                    }
                    TokenKind::Bang => {
                        let bang = self.bump();
                        let span = lhs.span.merge(bang.span);
                        lhs = Expr {
                            kind: ExprKind::Try(Box::new(lhs)),
                            span,
                        };
                        continue;
                    }
                    _ => {}
                }
            }

            // Allow multi-line pipeline continuation (`\n    |> stage(...)`)
            if min_bp <= BP_PIPE && self.check(&TokenKind::Newline) {
                let (nls, next) = self.peek_past_newlines();
                if matches!(next, Some(TokenKind::PipeGt)) {
                    for _ in 0..nls {
                        self.bump();
                    }
                }
            }

            // Range operators `..` and `..=`
            if matches!(self.current().kind, TokenKind::DotDot | TokenKind::DotDotEq) {
                if BP_RANGE < min_bp {
                    break;
                }
                let tok = self.bump();
                let inclusive = tok.kind == TokenKind::DotDotEq;
                let end_expr = if self.can_start_expr() {
                    Some(Box::new(self.parse_expr_bp(BP_RANGE + 1)?))
                } else {
                    None
                };
                let end_span = end_expr.as_ref().map(|e| e.span).unwrap_or(tok.span);
                let span = lhs.span.merge(end_span);
                lhs = Expr {
                    kind: ExprKind::Range {
                        start: Some(Box::new(lhs)),
                        end: end_expr,
                        inclusive,
                    },
                    span,
                };
                continue;
            }

            // Standard infix binary operators
            let Some((op, l_bp, r_bp)) = Self::infix_binding_power(&self.current().kind) else {
                break;
            };
            if l_bp < min_bp {
                break;
            }
            self.bump();
            let rhs = self.parse_expr_bp(r_bp)?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    left: Box::new(lhs),
                    op,
                    right: Box::new(rhs),
                },
                span,
            };
        }

        Ok(lhs)
    }

    fn infix_binding_power(kind: &TokenKind) -> Option<(BinaryOp, u8, u8)> {
        Some(match kind {
            TokenKind::PipeGt => (BinaryOp::Pipe, BP_PIPE, BP_PIPE + 1),
            TokenKind::QuestionQuestion => (BinaryOp::Coalesce, BP_COALESCE + 1, BP_COALESCE),
            TokenKind::KwOr => (BinaryOp::Or, BP_OR, BP_OR + 1),
            TokenKind::KwAnd => (BinaryOp::And, BP_AND, BP_AND + 1),
            TokenKind::EqEq => (BinaryOp::Eq, BP_COMPARE, BP_COMPARE + 1),
            TokenKind::BangEq => (BinaryOp::Ne, BP_COMPARE, BP_COMPARE + 1),
            TokenKind::Lt => (BinaryOp::Lt, BP_COMPARE, BP_COMPARE + 1),
            TokenKind::LtEq => (BinaryOp::Le, BP_COMPARE, BP_COMPARE + 1),
            TokenKind::Gt => (BinaryOp::Gt, BP_COMPARE, BP_COMPARE + 1),
            TokenKind::GtEq => (BinaryOp::Ge, BP_COMPARE, BP_COMPARE + 1),
            TokenKind::Pipe => (BinaryOp::BitOr, BP_BIT_OR, BP_BIT_OR + 1),
            TokenKind::Caret => (BinaryOp::BitXor, BP_BIT_XOR, BP_BIT_XOR + 1),
            TokenKind::Amp => (BinaryOp::BitAnd, BP_BIT_AND, BP_BIT_AND + 1),
            TokenKind::Shl => (BinaryOp::Shl, BP_SHIFT, BP_SHIFT + 1),
            TokenKind::Shr => (BinaryOp::Shr, BP_SHIFT, BP_SHIFT + 1),
            TokenKind::Plus => (BinaryOp::Add, BP_ADD, BP_ADD + 1),
            TokenKind::Minus => (BinaryOp::Sub, BP_ADD, BP_ADD + 1),
            TokenKind::Star => (BinaryOp::Mul, BP_MUL, BP_MUL + 1),
            TokenKind::Slash => (BinaryOp::Div, BP_MUL, BP_MUL + 1),
            TokenKind::KwDiv => (BinaryOp::IntDiv, BP_MUL, BP_MUL + 1),
            TokenKind::Percent => (BinaryOp::Mod, BP_MUL, BP_MUL + 1),
            // Right-associative power: 2 ** 3 ** 2 == 2 ** (3 ** 2)
            TokenKind::StarStar => (BinaryOp::Pow, BP_POW + 1, BP_POW),
            _ => return None,
        })
    }

    fn can_start_expr(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::Ident(_)
                | TokenKind::IntLit(_)
                | TokenKind::UIntLit(_)
                | TokenKind::FloatLit(_)
                | TokenKind::StringLit(_)
                | TokenKind::StringStart(_)
                | TokenKind::CharLit(_)
                | TokenKind::KwTrue
                | TokenKind::KwFalse
                | TokenKind::KwNil
                | TokenKind::KwSelf
                | TokenKind::KwIf
                | TokenKind::KwNot
                | TokenKind::KwUnsafe
                | TokenKind::Minus
                | TokenKind::Tilde
                | TokenKind::LParen
                | TokenKind::LBracket
                | TokenKind::HashLBrace
                | TokenKind::DotDot
                | TokenKind::DotDotEq
        )
    }

    /// Checks whether `(` begins a lambda parameter list `(a, b) -> ...` instead of a grouping/tuple.
    fn is_lambda_params(&self) -> bool {
        if !self.check(&TokenKind::LParen) {
            return false;
        }
        let mut offset = 1;
        let mut depth = 1usize;
        while let Some(kind) = self.peek_kind(offset) {
            match kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return matches!(self.peek_kind(offset + 1), Some(TokenKind::Arrow));
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            offset += 1;
        }
        false
    }

    /// Checks whether `{ ... }` in expression position starts a map literal (`{ "k": v }`) vs a block.
    fn is_map_literal(&self) -> bool {
        if !self.check(&TokenKind::LBrace) {
            return false;
        }
        let mut offset = 1;
        while matches!(self.peek_kind(offset), Some(TokenKind::Newline)) {
            offset += 1;
        }
        let first_is_key = matches!(
            self.peek_kind(offset),
            Some(
                TokenKind::StringLit(_)
                    | TokenKind::IntLit(_)
                    | TokenKind::UIntLit(_)
                    | TokenKind::Ident(_)
                    | TokenKind::CharLit(_)
                    | TokenKind::KwTrue
                    | TokenKind::KwFalse
            )
        );
        first_is_key && matches!(self.peek_kind(offset + 1), Some(TokenKind::Colon))
    }

    fn parse_prefix(&mut self) -> Result<Expr, ()> {
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::IntLit(v) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Int(v)),
                    span: tok.span,
                })
            }
            TokenKind::UIntLit(v) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::UInt(v)),
                    span: tok.span,
                })
            }
            TokenKind::FloatLit(v) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Float(v)),
                    span: tok.span,
                })
            }
            TokenKind::StringLit(s) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Str(s)),
                    span: tok.span,
                })
            }
            TokenKind::StringStart(_) => self.parse_interp_string(),
            TokenKind::CharLit(c) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Char(c)),
                    span: tok.span,
                })
            }
            TokenKind::KwTrue => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Bool(true)),
                    span: tok.span,
                })
            }
            TokenKind::KwFalse => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Bool(false)),
                    span: tok.span,
                })
            }
            TokenKind::KwNil => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Nil),
                    span: tok.span,
                })
            }
            TokenKind::KwSelf => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::SelfRef,
                    span: tok.span,
                })
            }
            TokenKind::Ident(name) => {
                // Single-parameter lambda: `u -> expr` or `u -> { ... }`
                if matches!(self.peek_kind(1), Some(TokenKind::Arrow)) {
                    self.bump(); // ident
                    self.bump(); // `->`
                    let param = Param {
                        is_mut: false,
                        name: Ident::new(name, tok.span),
                        ty: None,
                        default: None,
                        span: tok.span,
                    };
                    return self.parse_lambda_body(tok.span, vec![param]);
                }
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Ident(Ident::new(name, tok.span)),
                    span: tok.span,
                })
            }
            TokenKind::Minus => {
                self.bump();
                let operand = self.parse_expr_bp(BP_UNARY)?;
                let span = tok.span.merge(operand.span);
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Neg,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokenKind::KwNot => {
                self.bump();
                let operand = self.parse_expr_bp(BP_UNARY)?;
                let span = tok.span.merge(operand.span);
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Not,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokenKind::Tilde => {
                self.bump();
                let operand = self.parse_expr_bp(BP_UNARY)?;
                let span = tok.span.merge(operand.span);
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::BitNot,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokenKind::DotDot | TokenKind::DotDotEq => {
                self.bump();
                let inclusive = tok.kind == TokenKind::DotDotEq;
                let end_expr = if self.can_start_expr() {
                    Some(Box::new(self.parse_expr_bp(BP_RANGE + 1)?))
                } else {
                    None
                };
                let end_span = end_expr.as_ref().map(|e| e.span).unwrap_or(tok.span);
                Ok(Expr {
                    kind: ExprKind::Range {
                        start: None,
                        end: end_expr,
                        inclusive,
                    },
                    span: tok.span.merge(end_span),
                })
            }
            TokenKind::LParen => {
                if self.is_lambda_params() {
                    let params = self.parse_params()?;
                    self.expect(&TokenKind::Arrow, "E0126")?;
                    self.parse_lambda_body(tok.span, params)
                } else {
                    self.parse_paren_or_tuple()
                }
            }
            TokenKind::LBracket => self.parse_list_literal(),
            TokenKind::HashLBrace => self.parse_map_literal(),
            TokenKind::LBrace => {
                if self.is_map_literal() {
                    self.parse_map_literal()
                } else {
                    let block = self.parse_block("for block expression")?;
                    let span = block.span;
                    Ok(Expr {
                        kind: ExprKind::Block(block),
                        span,
                    })
                }
            }
            TokenKind::KwIf => {
                self.bump(); // `if`
                let (condition, then_block, elif_branches, else_block) = self.parse_if_parts()?;
                let end = self.prev_span();
                Ok(Expr {
                    kind: ExprKind::If {
                        condition: Box::new(condition),
                        then_block,
                        elif_branches,
                        else_block,
                    },
                    span: tok.span.merge(end),
                })
            }
            TokenKind::KwUnsafe => {
                self.bump();
                let block = self.parse_block("after `unsafe`")?;
                let span = tok.span.merge(block.span);
                Ok(Expr {
                    kind: ExprKind::Unsafe(block),
                    span,
                })
            }
            _ => {
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "expected expression, found {}",
                        tok.kind.description()
                    ))
                    .with_code("E0121")
                    .with_label(tok.span, "expected an expression here"),
                );
                Err(())
            }
        }
    }

    fn parse_lambda_body(
        &mut self,
        start_span: astez_diagnostics::Span,
        params: Vec<Param>,
    ) -> Result<Expr, ()> {
        if self.check(&TokenKind::LBrace) {
            let block = self.parse_block("for lambda body")?;
            let span = start_span.merge(block.span);
            Ok(Expr {
                kind: ExprKind::Lambda {
                    params,
                    body: LambdaBody::Block(block),
                },
                span,
            })
        } else {
            let expr = self.parse_expr()?;
            let span = start_span.merge(expr.span);
            Ok(Expr {
                kind: ExprKind::Lambda {
                    params,
                    body: LambdaBody::Expr(Box::new(expr)),
                },
                span,
            })
        }
    }

    fn parse_interp_string(&mut self) -> Result<Expr, ()> {
        let start_tok = self.bump();
        let start_span = start_tok.span;
        let mut parts = Vec::new();
        if let TokenKind::StringStart(text) = start_tok.kind {
            if !text.is_empty() {
                parts.push(StringPart::Text(text));
            }
        }

        loop {
            let expr = self.parse_expr()?;
            parts.push(StringPart::Expr(expr));

            let next = self.current().clone();
            match next.kind {
                TokenKind::StringMid(text) => {
                    self.bump();
                    if !text.is_empty() {
                        parts.push(StringPart::Text(text));
                    }
                }
                TokenKind::StringEnd(text) => {
                    self.bump();
                    if !text.is_empty() {
                        parts.push(StringPart::Text(text));
                    }
                    return Ok(Expr {
                        kind: ExprKind::InterpString(parts),
                        span: start_span.merge(next.span),
                    });
                }
                _ => {
                    self.diagnostics.push(
                        Diagnostic::error(format!(
                            "unclosed string interpolation, found {}",
                            next.kind.description()
                        ))
                        .with_code("E0122")
                        .with_label(next.span, "expected `)` to close `$(...)` interpolation"),
                    );
                    return Err(());
                }
            }
        }
    }

    fn parse_paren_or_tuple(&mut self) -> Result<Expr, ()> {
        let start = self.bump().span; // `(`
        if self.check(&TokenKind::RParen) {
            let end = self.bump().span;
            return Ok(Expr {
                kind: ExprKind::Tuple(Vec::new()),
                span: start.merge(end),
            });
        }

        let first = self.parse_expr()?;
        if self.eat(&TokenKind::Comma) {
            let mut items = vec![first];
            while !self.is_eof() && !self.check(&TokenKind::RParen) {
                items.push(self.parse_expr()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let end = self.expect(&TokenKind::RParen, "E0110")?.span;
            Ok(Expr {
                kind: ExprKind::Tuple(items),
                span: start.merge(end),
            })
        } else {
            let end = self.expect(&TokenKind::RParen, "E0110")?.span;
            Ok(Expr {
                kind: first.kind,
                span: start.merge(end),
            })
        }
    }

    fn parse_list_literal(&mut self) -> Result<Expr, ()> {
        let start = self.bump().span; // `[`
        let mut items = Vec::new();
        while !self.is_eof() && !self.check(&TokenKind::RBracket) {
            items.push(self.parse_expr()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let end = self.expect(&TokenKind::RBracket, "E0123")?.span;
        Ok(Expr {
            kind: ExprKind::List(items),
            span: start.merge(end),
        })
    }

    fn parse_map_literal(&mut self) -> Result<Expr, ()> {
        let start = self.bump().span; // `{` or `#{`
        let mut entries = Vec::new();
        self.skip_newlines();
        while !self.is_eof() && !self.check(&TokenKind::RBrace) {
            let key = self.parse_expr()?;
            self.expect(&TokenKind::Colon, "E0124")?;
            let val = self.parse_expr()?;
            entries.push((key, val));
            let _ = self.eat(&TokenKind::Comma);
            self.skip_newlines();
        }
        let end = self.expect(&TokenKind::RBrace, "E0125")?.span;
        Ok(Expr {
            kind: ExprKind::Map(entries),
            span: start.merge(end),
        })
    }

    fn parse_call_postfix(&mut self, callee: Expr) -> Result<Expr, ()> {
        self.bump(); // `(`
        let mut args = Vec::new();
        while !self.is_eof() && !self.check(&TokenKind::RParen) {
            let arg_start = self.current().span;
            let is_named = matches!(self.current().kind, TokenKind::Ident(_))
                && matches!(self.peek_kind(1), Some(TokenKind::Colon));
            if is_named {
                let name = self.expect_ident("for argument name")?;
                self.bump(); // `:`
                let value = self.parse_expr()?;
                let span = arg_start.merge(value.span);
                args.push(CallArg {
                    name: Some(name),
                    value,
                    span,
                });
            } else {
                let value = self.parse_expr()?;
                let span = value.span;
                args.push(CallArg {
                    name: None,
                    value,
                    span,
                });
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let end = self.expect(&TokenKind::RParen, "E0110")?.span;
        let span = callee.span.merge(end);
        Ok(Expr {
            kind: ExprKind::Call {
                callee: Box::new(callee),
                args,
            },
            span,
        })
    }

    fn parse_index_postfix(&mut self, object: Expr) -> Result<Expr, ()> {
        self.bump(); // `[`
        let index = self.parse_expr()?;
        let end = self.expect(&TokenKind::RBracket, "E0123")?.span;
        let span = object.span.merge(end);
        Ok(Expr {
            kind: ExprKind::Index {
                object: Box::new(object),
                index: Box::new(index),
            },
            span,
        })
    }
}
