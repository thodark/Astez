use astez_ast::*;
use astez_diagnostics::Diagnostic;
use astez_lexer::TokenKind;

use crate::Parser;

impl<'a> Parser<'a> {
    /// Parses a binding or match pattern, including `a | b` or-patterns.
    pub(crate) fn parse_pattern(&mut self) -> Result<Pattern, ()> {
        let first = self.parse_single_pattern()?;
        if !self.check(&TokenKind::Pipe) {
            return Ok(first);
        }

        let start = first.span;
        let mut alts = vec![first];
        while self.eat(&TokenKind::Pipe) {
            alts.push(self.parse_single_pattern()?);
        }
        let end = alts.last().unwrap().span;
        Ok(Pattern {
            kind: PatternKind::Or(alts),
            span: start.merge(end),
        })
    }

    fn parse_single_pattern(&mut self) -> Result<Pattern, ()> {
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::Ident(ref name) if name == "_" => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Wildcard,
                    span: tok.span,
                })
            }
            TokenKind::Ident(name) => {
                self.bump();
                let first = Ident::new(name, tok.span);
                let mut path = vec![first];
                while self.eat(&TokenKind::Dot) {
                    path.push(self.expect_ident("in variant pattern")?);
                }

                if self.eat(&TokenKind::LParen) {
                    let mut fields = Vec::new();
                    while !self.is_eof() && !self.check(&TokenKind::RParen) {
                        fields.push(self.parse_pattern()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    let end = self.expect(&TokenKind::RParen, "E0110")?.span;
                    Ok(Pattern {
                        kind: PatternKind::Variant { path, fields },
                        span: tok.span.merge(end),
                    })
                } else if path.len() > 1 {
                    let end = path.last().unwrap().span;
                    Ok(Pattern {
                        kind: PatternKind::Variant {
                            path,
                            fields: Vec::new(),
                        },
                        span: tok.span.merge(end),
                    })
                } else {
                    let ident = path.into_iter().next().unwrap();
                    Ok(Pattern {
                        kind: PatternKind::Ident(ident),
                        span: tok.span,
                    })
                }
            }
            TokenKind::LParen => {
                self.bump();
                let mut items = Vec::new();
                while !self.is_eof() && !self.check(&TokenKind::RParen) {
                    items.push(self.parse_pattern()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                let end = self.expect(&TokenKind::RParen, "E0110")?.span;
                Ok(Pattern {
                    kind: PatternKind::Tuple(items),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::IntLit(v) => {
                self.bump();
                self.maybe_range_pattern(Literal::Int(v), tok.span)
            }
            TokenKind::UIntLit(v) => {
                self.bump();
                self.maybe_range_pattern(Literal::UInt(v), tok.span)
            }
            TokenKind::Minus => {
                self.bump();
                let next = self.current().clone();
                match next.kind {
                    TokenKind::IntLit(v) => {
                        self.bump();
                        self.maybe_range_pattern(Literal::Int(-v), tok.span.merge(next.span))
                    }
                    TokenKind::FloatLit(v) => {
                        self.bump();
                        Ok(Pattern {
                            kind: PatternKind::Literal(Literal::Float(-v)),
                            span: tok.span.merge(next.span),
                        })
                    }
                    _ => {
                        self.diagnostics.push(
                            Diagnostic::error("expected numeric literal after `-` in pattern")
                                .with_code("E0128")
                                .with_label(next.span, "expected number"),
                        );
                        Err(())
                    }
                }
            }
            TokenKind::FloatLit(v) => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Float(v)),
                    span: tok.span,
                })
            }
            TokenKind::StringLit(s) => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Str(s)),
                    span: tok.span,
                })
            }
            TokenKind::CharLit(c) => {
                self.bump();
                self.maybe_range_pattern(Literal::Char(c), tok.span)
            }
            TokenKind::KwTrue => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Bool(true)),
                    span: tok.span,
                })
            }
            TokenKind::KwFalse => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Bool(false)),
                    span: tok.span,
                })
            }
            TokenKind::KwNil => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Nil),
                    span: tok.span,
                })
            }
            _ => {
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "expected pattern, found {}",
                        tok.kind.description()
                    ))
                    .with_code("E0128")
                    .with_label(tok.span, "expected a pattern here"),
                );
                Err(())
            }
        }
    }

    fn maybe_range_pattern(
        &mut self,
        start_lit: Literal,
        start_span: astez_diagnostics::Span,
    ) -> Result<Pattern, ()> {
        if matches!(self.current().kind, TokenKind::DotDot | TokenKind::DotDotEq) {
            let op_tok = self.bump();
            let inclusive = op_tok.kind == TokenKind::DotDotEq;
            let end_expr = self.parse_expr()?;
            let span = start_span.merge(end_expr.span);
            let start_expr = Expr {
                kind: ExprKind::Literal(start_lit),
                span: start_span,
            };
            Ok(Pattern {
                kind: PatternKind::Range {
                    start: Box::new(start_expr),
                    end: Box::new(end_expr),
                    inclusive,
                },
                span,
            })
        } else {
            Ok(Pattern {
                kind: PatternKind::Literal(start_lit),
                span: start_span,
            })
        }
    }
}
