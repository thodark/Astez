use astez_ast::*;
use astez_diagnostics::Diagnostic;
use astez_lexer::TokenKind;

use crate::Parser;

impl<'a> Parser<'a> {
    /// Parses a type expression, including Result unions (`T ! E`) and Optionals (`T?`).
    pub(crate) fn parse_type(&mut self) -> Result<TypeExpr, ()> {
        let mut ty = self.parse_primary_type()?;

        while self.eat(&TokenKind::Question) {
            let span = ty.span.merge(self.prev_span());
            ty = TypeExpr {
                kind: TypeKind::Optional(Box::new(ty)),
                span,
            };
        }

        if self.eat(&TokenKind::Bang) {
            let err = self.parse_type()?;
            let span = ty.span.merge(err.span);
            ty = TypeExpr {
                kind: TypeKind::Result {
                    ok: Box::new(ty),
                    err: Box::new(err),
                },
                span,
            };
        }

        Ok(ty)
    }

    fn parse_primary_type(&mut self) -> Result<TypeExpr, ()> {
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::LBracket => {
                self.bump();
                let inner = self.parse_type()?;
                let end = self.expect(&TokenKind::RBracket, "E0123")?.span;
                Ok(TypeExpr {
                    kind: TypeKind::Slice(Box::new(inner)),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::LParen => {
                self.bump();
                let mut items = Vec::new();
                while !self.is_eof() && !self.check(&TokenKind::RParen) {
                    items.push(self.parse_type()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                let end = self.expect(&TokenKind::RParen, "E0110")?.span;
                Ok(TypeExpr {
                    kind: TypeKind::Tuple(items),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::KwFn => {
                self.bump();
                self.expect(&TokenKind::LParen, "E0109")?;
                let mut params = Vec::new();
                while !self.is_eof() && !self.check(&TokenKind::RParen) {
                    params.push(self.parse_type()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen, "E0110")?;
                self.expect(&TokenKind::Arrow, "E0126")?;
                let ret = self.parse_type()?;
                let span = tok.span.merge(ret.span);
                Ok(TypeExpr {
                    kind: TypeKind::Fn {
                        params,
                        ret: Box::new(ret),
                    },
                    span,
                })
            }
            TokenKind::Ident(name) => {
                self.bump();
                let name_ident = Ident::new(name, tok.span);
                let mut generics = Vec::new();
                if self.eat(&TokenKind::Lt) {
                    while !self.is_eof() && !self.check(&TokenKind::Gt) {
                        generics.push(self.parse_type()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::Gt, "E0108")?;
                }
                let end = self.prev_span();
                Ok(TypeExpr {
                    kind: TypeKind::Named {
                        name: name_ident,
                        generics,
                    },
                    span: tok.span.merge(end),
                })
            }
            _ => {
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "expected type annotation, found {}",
                        tok.kind.description()
                    ))
                    .with_code("E0127")
                    .with_label(tok.span, "expected a type here"),
                );
                Err(())
            }
        }
    }
}
