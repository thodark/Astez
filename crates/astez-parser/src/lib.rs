mod expr;
pub mod loader;
mod pattern;
mod stmt;
mod ty;

use astez_ast::{Ident, Program};
use astez_diagnostics::{Diagnostic, FileId, Span};
use astez_lexer::{lex, Token, TokenKind};
pub use loader::{load_project, LoadOutput};

/// Output of parsing a source file or token stream.
#[derive(Debug, Clone)]
pub struct ParseOutput {
    pub program: Program,
    pub diagnostics: Vec<Diagnostic>,
}

/// Lexes and parses Astez source text in a single convenience call.
pub fn parse_source(source: &str, file_id: FileId) -> ParseOutput {
    let lex_out = lex(source, file_id);
    let mut parse_out = parse(&lex_out.tokens);
    let mut all_diags = lex_out.diagnostics;
    all_diags.append(&mut parse_out.diagnostics);
    ParseOutput {
        program: parse_out.program,
        diagnostics: all_diags,
    }
}

/// Parses a slice of tokens (ending in [`TokenKind::Eof`]) into an AST [`Program`].
pub fn parse(tokens: &[Token]) -> ParseOutput {
    let mut parser = Parser::new(tokens);
    let program = parser.parse_program();
    ParseOutput {
        program,
        diagnostics: parser.diagnostics,
    }
}

pub(crate) struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self {
            tokens,
            pos: 0,
            diagnostics: Vec::new(),
        }
    }

    pub(crate) fn current(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("token stream must contain Eof"))
    }

    pub(crate) fn prev_span(&self) -> Span {
        if self.pos > 0 {
            self.tokens[self.pos - 1].span
        } else {
            self.current().span
        }
    }

    pub(crate) fn prev_kind(&self) -> Option<&TokenKind> {
        if self.pos > 0 {
            Some(&self.tokens[self.pos - 1].kind)
        } else {
            None
        }
    }

    pub(crate) fn peek_kind(&self, offset: usize) -> Option<&TokenKind> {
        self.tokens.get(self.pos + offset).map(|t| &t.kind)
    }

    /// Peeks past any consecutive `Newline` tokens, returning `(newline_count, next_kind)`.
    pub(crate) fn peek_past_newlines(&self) -> (usize, Option<&TokenKind>) {
        let mut offset = 0;
        while matches!(self.peek_kind(offset), Some(TokenKind::Newline)) {
            offset += 1;
        }
        (offset, self.peek_kind(offset))
    }

    pub(crate) fn is_eof(&self) -> bool {
        matches!(self.current().kind, TokenKind::Eof)
    }

    pub(crate) fn check(&self, kind: &TokenKind) -> bool {
        &self.current().kind == kind
    }

    pub(crate) fn bump(&mut self) -> Token {
        let tok = self.current().clone();
        if !self.is_eof() {
            self.pos += 1;
        }
        tok
    }

    pub(crate) fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.check(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub(crate) fn skip_newlines(&mut self) {
        while self.check(&TokenKind::Newline) || self.check(&TokenKind::Semicolon) {
            self.bump();
        }
    }

    pub(crate) fn expect(&mut self, kind: &TokenKind, code: &str) -> Result<Token, ()> {
        if self.check(kind) {
            Ok(self.bump())
        } else {
            let found = self.current().clone();
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "expected {}, found {}",
                    kind.description(),
                    found.kind.description()
                ))
                .with_code(code)
                .with_label(found.span, format!("expected {} here", kind.description())),
            );
            Err(())
        }
    }

    pub(crate) fn expect_ident(&mut self, context: &str) -> Result<Ident, ()> {
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::Ident(name) => {
                self.bump();
                Ok(Ident::new(name, tok.span))
            }
            _ => {
                self.diagnostics.push(
                    Diagnostic::error(format!(
                        "expected identifier {}, found {}",
                        context,
                        tok.kind.description()
                    ))
                    .with_code("E0101")
                    .with_label(tok.span, format!("expected identifier {}", context)),
                );
                Err(())
            }
        }
    }

    pub(crate) fn expect_lbrace(&mut self, context: &str) -> Result<Token, ()> {
        if self.check(&TokenKind::LBrace) {
            Ok(self.bump())
        } else {
            let found = self.current().clone();
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "expected '{{' {}, found {}",
                    context,
                    found.kind.description()
                ))
                .with_code("E0102")
                .with_label(found.span, "expected '{' here")
                .with_help("wrap block bodies in `{ ... }`"),
            );
            Err(())
        }
    }

    /// Consumes the terminator at the end of a simple statement (`NEWLINE`, `;`, `EOF`, or before `}`).
    pub(crate) fn consume_stmt_end(&mut self) {
        if matches!(self.prev_kind(), Some(TokenKind::RBrace)) {
            self.eat(&TokenKind::Newline);
            self.eat(&TokenKind::Semicolon);
            return;
        }
        if self.eat(&TokenKind::Newline) || self.eat(&TokenKind::Semicolon) {
            return;
        }
        if self.is_eof() || self.check(&TokenKind::RBrace) {
            return;
        }
        let tok = self.current().clone();
        self.diagnostics.push(
            Diagnostic::error(format!(
                "expected newline or ';' after statement, found {}",
                tok.kind.description()
            ))
            .with_code("E0103")
            .with_label(tok.span, "unexpected token at end of statement"),
        );
        self.synchronize();
    }

    /// Advances past broken tokens until the next likely statement boundary so parsing can continue.
    pub(crate) fn synchronize(&mut self) {
        let mut brace_depth = 0usize;
        while !self.is_eof() {
            if self.check(&TokenKind::LBrace) {
                brace_depth += 1;
                self.bump();
                continue;
            }
            if self.check(&TokenKind::RBrace) {
                if brace_depth > 0 {
                    brace_depth -= 1;
                    self.bump();
                    if brace_depth == 0 {
                        return;
                    }
                    continue;
                }
                return;
            }
            if brace_depth == 0 {
                if self.eat(&TokenKind::Newline) || self.eat(&TokenKind::Semicolon) {
                    return;
                }
                if matches!(
                    self.current().kind,
                    TokenKind::KwFn
                        | TokenKind::KwType
                        | TokenKind::KwEnum
                        | TokenKind::KwTrait
                        | TokenKind::KwOn
                        | TokenKind::KwMut
                        | TokenKind::KwIf
                        | TokenKind::KwWhile
                        | TokenKind::KwFor
                        | TokenKind::KwMatch
                        | TokenKind::KwWith
                        | TokenKind::KwReturn
                        | TokenKind::KwImport
                        | TokenKind::KwFrom
                        | TokenKind::KwPub
                        | TokenKind::KwExtern
                ) {
                    return;
                }
            }
            self.bump();
        }
    }

    fn parse_program(&mut self) -> Program {
        let start = self.current().span;
        let mut items = Vec::new();
        self.skip_newlines();

        while !self.is_eof() {
            if self.check(&TokenKind::RBrace) {
                let tok = self.bump();
                self.diagnostics.push(
                    Diagnostic::error("unexpected `}` at top level")
                        .with_code("E0104")
                        .with_label(tok.span, "unmatched closing brace"),
                );
                self.skip_newlines();
                continue;
            }
            match self.parse_stmt() {
                Ok(stmt) => items.push(stmt),
                Err(()) => self.synchronize(),
            }
            self.skip_newlines();
        }

        let end = self.prev_span();
        Program {
            items,
            span: start.merge(end),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astez_ast::format_program;

    #[test]
    fn parses_scripting_style_braces_lambdas_and_pipes() {
        let src = r#"
fn greet(name, times = 1) {
    for i in 0..times {
        print("Xin chào $name! (#$(i + 1))")
    }
}

fn square(x) = x * x

users := ["An", "Bình", "Chi"]
users
    |> filter(u -> u.len > 2)
    |> each(u -> greet(u, 2))
"#;
        let out = parse_source(src, FileId(0));
        assert!(
            out.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            out.diagnostics
        );
        assert_eq!(out.program.items.len(), 4);
        let printed = format_program(&out.program);
        assert!(printed.contains("FnDecl greet(name, times = <default>)"));
        assert!(printed.contains("ExprBody"));
        assert!(printed.contains("Lambda(u)"));
        assert!(printed.contains("Binary(|>)"));
        assert!(printed.contains("InterpString"));
    }

    #[test]
    fn parses_systems_style_type_on_result_and_arena() {
        let src = r#"
type Vec3 {
    x: f64
    y: f64
    z: f64 = 0.0
}

on Vec3 {
    fn dot(self, other: Vec3) -> f64 =
        self.x * other.x + self.y * other.y + self.z * other.z

    fn scale(mut self, f: f64) {
        self.x *= f
        self.y *= f
        self.z *= f
    }
}

fn read_config(path: str) -> Config ! IoError {
    text := fs.read_text(path)!
    port := parse_int(text) ?? 8080
    Config(port: port)
}

fn process_packets(buf: [u8]) {
    with arena as a {
        frame := a.alloc(PacketHeader, buf)
        handle(frame)
    }
}
"#;
        let out = parse_source(src, FileId(0));
        assert!(
            out.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            out.diagnostics
        );
        assert_eq!(out.program.items.len(), 4);
        let printed = format_program(&out.program);
        assert!(printed.contains("TypeDecl Vec3"));
        assert!(printed.contains("OnDecl Vec3"));
        assert!(printed.contains("Config ! IoError"));
        assert!(printed.contains("Try(!)"));
        assert!(printed.contains("NamedArg(port)"));
        assert!(printed.contains("With as a"));
    }

    #[test]
    fn parses_enum_match_if_expr_and_extern_c() {
        let src = r#"
extern "C" fn puts(s: ptr<u8>) -> i32

enum Status<T> {
    Ok(T)
    Err(str)
}

fn check_status(st: Status<i64>) {
    label := if true { "ok" } else { "no" }
    match st {
        Status.Ok(v) if v > 0 => print("positive $v ($label)")
        Status.Ok(0) => print("zero")
        Status.Err(msg) => {
            print("error: $msg")
            return
        }
        _ => {}
    }
}
"#;
        let out = parse_source(src, FileId(0));
        assert!(
            out.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            out.diagnostics
        );
        assert_eq!(out.program.items.len(), 3);
        let printed = format_program(&out.program);
        assert!(printed.contains("ExternFn \"C\" puts"));
        assert!(printed.contains("EnumDecl Status<T>"));
        assert!(printed.contains("Match"));
    }

    #[test]
    fn recovers_cleanly_from_multiple_syntax_errors() {
        let src = r#"
fn bad_one(a, b)
    return a + b

valid := 42

fn bad_two(x: ) {
    return x
}
"#;
        let out = parse_source(src, FileId(0));
        assert!(
            out.diagnostics.len() >= 2,
            "expected at least 2 diagnostics, got {:?}",
            out.diagnostics
        );
        let printed = format_program(&out.program);
        assert!(printed.contains("Var valid"));
    }

    #[test]
    fn parses_compact_one_line_types_and_multi_param_lambdas() {
        let src = r#"
type Point { x: f64, y: f64 }
add := (a, b) -> a + b
mut count: i64 := 0
(first, second) := (1, 2)
"#;
        let out = parse_source(src, FileId(0));
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        let printed = format_program(&out.program);
        assert!(printed.contains("TypeDecl Point"));
        assert!(printed.contains("Lambda(a, b)"));
        assert!(printed.contains("MutVar count: i64"));
        assert!(printed.contains("Var (first, second)"));
    }
}
