pub mod token;

use astez_diagnostics::{Diagnostic, FileId, Span};
pub use token::{Token, TokenKind};

/// Result of lexing a source file. Always produces a token stream ending in [`TokenKind::Eof`].
#[derive(Debug, Clone)]
pub struct LexOutput {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Tokenizes Astez source code with semicolon-free brace blocks (`{}`),
/// `//` & nestable `/* ... */` comments, and `$name` / `$(expr)` string interpolation.
pub fn lex(source: &str, file_id: FileId) -> LexOutput {
    let mut lexer = Lexer::new(source, file_id);
    lexer.run();
    LexOutput {
        tokens: lexer.tokens,
        diagnostics: lexer.diagnostics,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delim {
    Paren,
    Bracket,
    Brace,
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    file_id: FileId,
    pos: usize,

    tokens: Vec<Token>,
    diagnostics: Vec<Diagnostic>,

    /// Delimiter stack: newlines are suppressed only when the innermost enclosing
    /// delimiter is `(` or `[`, and re-enabled inside `{ ... }` (e.g. `spawn(() -> { ... })`).
    delim_stack: Vec<Delim>,
    /// Stack of active `$( ... )` string interpolation contexts; each entry tracks
    /// nested `()` depth inside that interpolation expression.
    interp_stack: Vec<usize>,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str, file_id: FileId) -> Self {
        // Silently skip leading UTF-8 BOM (\u{FEFF}) common on Windows editors/PowerShell,
        // preserving exact byte offsets into `SourceMap`.
        let start_pos = if src.starts_with('\u{FEFF}') { 3 } else { 0 };
        Self {
            src,
            bytes: src.as_bytes(),
            file_id,
            pos: start_pos,
            tokens: Vec::new(),
            diagnostics: Vec::new(),
            delim_stack: Vec::new(),
            interp_stack: Vec::new(),
        }
    }

    fn suppresses_newline(&self) -> bool {
        !self.interp_stack.is_empty()
            || matches!(
                self.delim_stack.last(),
                Some(Delim::Paren | Delim::Bracket)
            )
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek_byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_byte_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn peek_char_at(&self, byte_offset: usize) -> Option<char> {
        self.src.get(self.pos + byte_offset..)?.chars().next()
    }

    fn bump_char(&mut self) -> Option<char> {
        let ch = self.peek_char()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn span(&self, start: usize, end: usize) -> Span {
        Span::new(self.file_id, start, end)
    }

    fn emit(&mut self, kind: TokenKind, start: usize, end: usize) {
        self.tokens.push(Token::new(kind, self.span(start, end)));
    }

    fn last_kind(&self) -> Option<&TokenKind> {
        self.tokens.last().map(|t| &t.kind)
    }

    fn run(&mut self) {
        while !self.is_eof() {
            self.skip_inline_spaces();
            if self.is_eof() {
                break;
            }

            let b = self.peek_byte().unwrap();
            match b {
                b'/' if self.peek_byte_at(1) == Some(b'/') => {
                    self.skip_line_comment();
                }
                b'/' if self.peek_byte_at(1) == Some(b'*') => {
                    self.skip_block_comment();
                }
                b'\r' | b'\n' => {
                    let start = self.pos;
                    self.consume_newline();
                    if !self.suppresses_newline() {
                        if !matches!(
                            self.last_kind(),
                            None | Some(TokenKind::Newline | TokenKind::LBrace)
                        ) {
                            self.emit(TokenKind::Newline, start, self.pos);
                        }
                    }
                }
                b'"' => {
                    self.lex_string(false);
                }
                b'\\' if !self.interp_stack.is_empty() && self.peek_byte_at(1) == Some(b'"') => {
                    self.lex_escaped_interp_string();
                }
                b'\'' => {
                    self.lex_char();
                }
                b'0'..=b'9' => {
                    self.lex_number();
                }
                _ => {
                    let ch = self.peek_char().unwrap();
                    if ch == '_' || ch.is_alphabetic() {
                        self.lex_ident_or_keyword();
                    } else {
                        self.lex_punctuation_or_operator();
                    }
                }
            }
        }

        let eof = self.pos;
        if !matches!(self.last_kind(), None | Some(TokenKind::Newline)) {
            self.emit(TokenKind::Newline, eof, eof);
        }
        self.emit(TokenKind::Eof, eof, eof);
    }

    fn skip_inline_spaces(&mut self) {
        while matches!(self.peek_byte(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    fn skip_line_comment(&mut self) {
        self.pos += 2; // `//`
        while let Some(b) = self.peek_byte() {
            if b == b'\r' || b == b'\n' {
                break;
            }
            self.pos += 1;
        }
    }

    fn skip_block_comment(&mut self) {
        let start = self.pos;
        self.pos += 2; // `/*`
        let mut depth = 1usize;

        while !self.is_eof() && depth > 0 {
            if self.peek_byte() == Some(b'/') && self.peek_byte_at(1) == Some(b'*') {
                depth += 1;
                self.pos += 2;
            } else if self.peek_byte() == Some(b'*') && self.peek_byte_at(1) == Some(b'/') {
                depth -= 1;
                self.pos += 2;
            } else {
                self.pos += 1;
            }
        }

        if depth > 0 {
            self.diagnostics.push(
                Diagnostic::error("unterminated block comment")
                    .with_code("E0008")
                    .with_label(self.span(start, self.pos), "block comment opened here is never closed")
                    .with_help("close the comment with `*/`"),
            );
        }
    }

    fn consume_newline(&mut self) {
        if self.peek_byte() == Some(b'\r') {
            self.pos += 1;
        }
        if self.peek_byte() == Some(b'\n') {
            self.pos += 1;
        }
    }

    fn lex_ident_or_keyword(&mut self) {
        let start = self.pos;
        while let Some(ch) = self.peek_char() {
            if ch == '_' || ch.is_alphanumeric() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        let text = &self.src[start..self.pos];
        let kind = TokenKind::keyword_from_str(text)
            .unwrap_or_else(|| TokenKind::Ident(text.to_string()));
        self.emit(kind, start, self.pos);
    }

    fn lex_ident_only(&mut self) {
        let start = self.pos;
        while let Some(ch) = self.peek_char() {
            if ch == '_' || ch.is_alphanumeric() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        let text = &self.src[start..self.pos];
        self.emit(TokenKind::Ident(text.to_string()), start, self.pos);
    }

    fn lex_number(&mut self) {
        let start = self.pos;

        if self.peek_byte() == Some(b'0') {
            match self.peek_byte_at(1) {
                Some(b'x' | b'X') => {
                    self.pos += 2;
                    self.lex_radix_int(start, 16, "hexadecimal", |b| b.is_ascii_hexdigit());
                    return;
                }
                Some(b'b' | b'B') => {
                    self.pos += 2;
                    self.lex_radix_int(start, 2, "binary", |b| matches!(b, b'0' | b'1'));
                    return;
                }
                Some(b'o' | b'O') => {
                    self.pos += 2;
                    self.lex_radix_int(start, 8, "octal", |b| matches!(b, b'0'..=b'7'));
                    return;
                }
                _ => {}
            }
        }

        let mut is_float = false;
        while matches!(self.peek_byte(), Some(b'0'..=b'9' | b'_')) {
            self.pos += 1;
        }

        // Only consume `.` as decimal point when followed by a digit (keeps `0..10` and `5.abs()` valid!)
        if self.peek_byte() == Some(b'.')
            && matches!(self.peek_byte_at(1), Some(b'0'..=b'9'))
        {
            is_float = true;
            self.pos += 1;
            while matches!(self.peek_byte(), Some(b'0'..=b'9' | b'_')) {
                self.pos += 1;
            }
        }

        if matches!(self.peek_byte(), Some(b'e' | b'E')) {
            let mut lookahead = 1;
            if matches!(self.peek_byte_at(lookahead), Some(b'+' | b'-')) {
                lookahead += 1;
            }
            if matches!(self.peek_byte_at(lookahead), Some(b'0'..=b'9')) {
                is_float = true;
                self.pos += lookahead;
                while matches!(self.peek_byte(), Some(b'0'..=b'9' | b'_')) {
                    self.pos += 1;
                }
            }
        }

        let raw = &self.src[start..self.pos];
        let clean: String = raw.chars().filter(|&c| c != '_').collect();
        if is_float {
            match clean.parse::<f64>() {
                Ok(val) => self.emit(TokenKind::FloatLit(val), start, self.pos),
                Err(_) => {
                    self.diagnostics.push(
                        Diagnostic::error(format!("invalid float literal `{}`", raw))
                            .with_code("E0005")
                            .with_label(self.span(start, self.pos), "cannot parse as f64"),
                    );
                    self.emit(TokenKind::FloatLit(0.0), start, self.pos);
                }
            }
        } else {
            match clean.parse::<i64>() {
                Ok(val) => self.emit(TokenKind::IntLit(val), start, self.pos),
                Err(_) => match clean.parse::<u64>() {
                    Ok(uval) => self.emit(TokenKind::UIntLit(uval), start, self.pos),
                    Err(_) => {
                        self.diagnostics.push(
                            Diagnostic::error(format!("integer literal `{}` overflows u64", raw))
                                .with_code("E0005")
                                .with_label(
                                    self.span(start, self.pos),
                                    "value out of range for i64/u64",
                                ),
                        );
                        self.emit(TokenKind::IntLit(0), start, self.pos);
                    }
                },
            }
        }
    }

    fn lex_radix_int(
        &mut self,
        start: usize,
        radix: u32,
        label: &str,
        is_digit: impl Fn(u8) -> bool,
    ) {
        let digits_start = self.pos;
        while let Some(b) = self.peek_byte() {
            if is_digit(b) || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        let digits: String = self.src[digits_start..self.pos]
            .chars()
            .filter(|&c| c != '_')
            .collect();
        if digits.is_empty() {
            self.diagnostics.push(
                Diagnostic::error(format!("expected digits after {} literal prefix", label))
                    .with_code("E0005")
                    .with_label(self.span(start, self.pos), "missing digits"),
            );
            self.emit(TokenKind::IntLit(0), start, self.pos);
            return;
        }
        match i64::from_str_radix(&digits, radix) {
            Ok(val) => self.emit(TokenKind::IntLit(val), start, self.pos),
            Err(_) => match u64::from_str_radix(&digits, radix) {
                Ok(uval) => self.emit(TokenKind::UIntLit(uval), start, self.pos),
                Err(_) => {
                    self.diagnostics.push(
                        Diagnostic::error(format!("invalid {} literal", label))
                            .with_code("E0005")
                            .with_label(self.span(start, self.pos), "value overflows u64"),
                    );
                    self.emit(TokenKind::IntLit(0), start, self.pos);
                }
            },
        }
    }

    /// Scans a string literal supporting `$ident` and `$(expr)` interpolation.
    fn lex_string(&mut self, mut resuming: bool) {
        let mut start = self.pos;
        if !resuming {
            self.pos += 1; // opening `"`
        }

        'outer: loop {
            let mut buf = String::new();

            while let Some(ch) = self.peek_char() {
                match ch {
                    '"' => {
                        self.pos += 1;
                        let kind = if resuming {
                            TokenKind::StringEnd(buf)
                        } else {
                            TokenKind::StringLit(buf)
                        };
                        self.emit(kind, start, self.pos);
                        return;
                    }
                    '$' => {
                        if self.peek_byte_at(1) == Some(b'(') {
                            self.pos += 2; // consume `$(`
                            let kind = if resuming {
                                TokenKind::StringMid(buf)
                            } else {
                                TokenKind::StringStart(buf)
                            };
                            self.emit(kind, start, self.pos);
                            self.interp_stack.push(0);
                            return;
                        } else if let Some(next_ch) = self.peek_char_at(1) {
                            if next_ch == '_' || next_ch.is_alphabetic() {
                                self.pos += 1; // consume `$`
                                let kind = if resuming {
                                    TokenKind::StringMid(buf)
                                } else {
                                    TokenKind::StringStart(buf)
                                };
                                self.emit(kind, start, self.pos);
                                self.lex_ident_only();
                                resuming = true;
                                start = self.pos;
                                continue 'outer;
                            } else {
                                buf.push('$');
                                self.pos += 1;
                            }
                        } else {
                            buf.push('$');
                            self.pos += 1;
                        }
                    }
                    '\\' => {
                        self.pos += 1;
                        if let Some(escaped) = self.lex_escape_sequence() {
                            buf.push(escaped);
                        }
                    }
                    '\n' | '\r' => {
                        self.diagnostics.push(
                            Diagnostic::error("unterminated string literal")
                                .with_code("E0004")
                                .with_label(self.span(start, self.pos), "string reaches end of line")
                                .with_help("close the string with `\"`"),
                        );
                        let kind = if resuming {
                            TokenKind::StringEnd(buf)
                        } else {
                            TokenKind::StringLit(buf)
                        };
                        self.emit(kind, start, self.pos);
                        return;
                    }
                    _ => {
                        buf.push(ch);
                        self.pos += ch.len_utf8();
                    }
                }
            }

            self.diagnostics.push(
                Diagnostic::error("unterminated string literal")
                    .with_code("E0004")
                    .with_label(self.span(start, self.pos), "reached end of file inside string"),
            );
            let kind = if resuming {
                TokenKind::StringEnd(buf)
            } else {
                TokenKind::StringLit(buf)
            };
            self.emit(kind, start, self.pos);
            return;
        }
    }

    /// Scans an escaped string literal `\"...\"` nested inside a `$(...)` interpolation
    /// (e.g. `"val=$(m[\"k\"])"`), complementing unescaped `"val=$(m["k"])"`.
    fn lex_escaped_interp_string(&mut self) {
        let start = self.pos;
        self.pos += 2; // opening `\"`
        let mut buf = String::new();
        while let Some(ch) = self.peek_char() {
            if ch == '\\' && self.peek_byte_at(1) == Some(b'"') {
                self.pos += 2; // closing `\"`
                self.emit(TokenKind::StringLit(buf), start, self.pos);
                return;
            }
            if ch == '\\' {
                self.pos += 1;
                if let Some(escaped) = self.lex_escape_sequence() {
                    buf.push(escaped);
                }
                continue;
            }
            if ch == '\n' || ch == '\r' {
                break;
            }
            buf.push(ch);
            self.pos += ch.len_utf8();
        }
        self.diagnostics.push(
            Diagnostic::error("unterminated string literal inside interpolation")
                .with_code("E0004")
                .with_label(self.span(start, self.pos), "expected closing `\\\"`"),
        );
        self.emit(TokenKind::StringLit(buf), start, self.pos);
    }

    fn lex_escape_sequence(&mut self) -> Option<char> {
        let esc_start = self.pos.saturating_sub(1);
        let ch = self.bump_char()?;
        match ch {
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            '0' => Some('\0'),
            '\\' => Some('\\'),
            '"' => Some('"'),
            '\'' => Some('\''),
            '$' => Some('$'),
            other => {
                self.diagnostics.push(
                    Diagnostic::error(format!("unknown escape sequence `\\{}`", other))
                        .with_code("E0006")
                        .with_label(
                            self.span(esc_start, self.pos),
                            "supported escapes: \\n, \\r, \\t, \\0, \\\\, \\\", \\', \\$",
                        ),
                );
                Some(other)
            }
        }
    }

    fn lex_char(&mut self) {
        let start = self.pos;
        self.pos += 1; // opening `'`
        let ch = match self.bump_char() {
            Some('\\') => self.lex_escape_sequence().unwrap_or('\0'),
            Some('\'') => {
                self.diagnostics.push(
                    Diagnostic::error("empty character literal")
                        .with_code("E0007")
                        .with_label(self.span(start, self.pos), "character literal cannot be empty"),
                );
                self.emit(TokenKind::CharLit('\0'), start, self.pos);
                return;
            }
            Some(c) => c,
            None => {
                self.diagnostics.push(
                    Diagnostic::error("unterminated character literal")
                        .with_code("E0007")
                        .with_label(self.span(start, self.pos), "expected closing `'`"),
                );
                self.emit(TokenKind::CharLit('\0'), start, self.pos);
                return;
            }
        };

        if self.peek_byte() == Some(b'\'') {
            self.pos += 1;
        } else {
            self.diagnostics.push(
                Diagnostic::error("unterminated character literal")
                    .with_code("E0007")
                    .with_label(self.span(start, self.pos), "expected closing `'`"),
            );
        }
        self.emit(TokenKind::CharLit(ch), start, self.pos);
    }

    fn lex_punctuation_or_operator(&mut self) {
        let start = self.pos;
        let b = self.peek_byte().unwrap();
        let next = self.peek_byte_at(1);

        let kind = match (b, next) {
            (b':', Some(b'=')) => {
                self.pos += 2;
                TokenKind::ColonEq
            }
            (b'#', Some(b'{')) => {
                self.pos += 2;
                self.delim_stack.push(Delim::Brace);
                TokenKind::HashLBrace
            }
            (b'+', Some(b'=')) => {
                self.pos += 2;
                TokenKind::PlusEq
            }
            (b'-', Some(b'=')) => {
                self.pos += 2;
                TokenKind::MinusEq
            }
            (b'-', Some(b'>')) => {
                self.pos += 2;
                TokenKind::Arrow
            }
            (b'*', Some(b'*')) => {
                self.pos += 2;
                TokenKind::StarStar
            }
            (b'*', Some(b'=')) => {
                self.pos += 2;
                TokenKind::StarEq
            }
            (b'/', Some(b'=')) => {
                self.pos += 2;
                TokenKind::SlashEq
            }
            (b'%', Some(b'=')) => {
                self.pos += 2;
                TokenKind::PercentEq
            }
            (b'=', Some(b'=')) => {
                self.pos += 2;
                TokenKind::EqEq
            }
            (b'=', Some(b'>')) => {
                self.pos += 2;
                TokenKind::FatArrow
            }
            (b'!', Some(b'=')) => {
                self.pos += 2;
                TokenKind::BangEq
            }
            (b'<', Some(b'=')) => {
                self.pos += 2;
                TokenKind::LtEq
            }
            (b'<', Some(b'<')) => {
                self.pos += 2;
                TokenKind::Shl
            }
            (b'>', Some(b'=')) => {
                self.pos += 2;
                TokenKind::GtEq
            }
            (b'>', Some(b'>')) => {
                self.pos += 2;
                TokenKind::Shr
            }
            (b'|', Some(b'>')) => {
                self.pos += 2;
                TokenKind::PipeGt
            }
            (b'?', Some(b'?')) => {
                self.pos += 2;
                TokenKind::QuestionQuestion
            }
            (b'?', Some(b'.')) => {
                self.pos += 2;
                TokenKind::QuestionDot
            }
            (b'.', Some(b'.')) => {
                if self.peek_byte_at(2) == Some(b'=') {
                    self.pos += 3;
                    TokenKind::DotDotEq
                } else {
                    self.pos += 2;
                    TokenKind::DotDot
                }
            }
            // Single-byte tokens
            (b'+', _) => {
                self.pos += 1;
                TokenKind::Plus
            }
            (b'-', _) => {
                self.pos += 1;
                TokenKind::Minus
            }
            (b'*', _) => {
                self.pos += 1;
                TokenKind::Star
            }
            (b'/', _) => {
                self.pos += 1;
                TokenKind::Slash
            }
            (b'%', _) => {
                self.pos += 1;
                TokenKind::Percent
            }
            (b'&', _) => {
                self.pos += 1;
                TokenKind::Amp
            }
            (b'|', _) => {
                self.pos += 1;
                TokenKind::Pipe
            }
            (b'^', _) => {
                self.pos += 1;
                TokenKind::Caret
            }
            (b'~', _) => {
                self.pos += 1;
                TokenKind::Tilde
            }
            (b'=', _) => {
                self.pos += 1;
                TokenKind::Eq
            }
            (b'<', _) => {
                self.pos += 1;
                TokenKind::Lt
            }
            (b'>', _) => {
                self.pos += 1;
                TokenKind::Gt
            }
            (b'?', _) => {
                self.pos += 1;
                TokenKind::Question
            }
            (b'!', _) => {
                self.pos += 1;
                TokenKind::Bang
            }
            (b'(', _) => {
                self.pos += 1;
                self.delim_stack.push(Delim::Paren);
                if let Some(depth) = self.interp_stack.last_mut() {
                    *depth += 1;
                }
                TokenKind::LParen
            }
            (b')', _) => {
                self.pos += 1;
                if matches!(self.interp_stack.last(), Some(&0)) {
                    self.interp_stack.pop();
                    self.lex_string(true);
                    return;
                }
                if let Some(depth) = self.interp_stack.last_mut() {
                    *depth = depth.saturating_sub(1);
                }
                if matches!(self.delim_stack.last(), Some(Delim::Paren)) {
                    self.delim_stack.pop();
                }
                TokenKind::RParen
            }
            (b'[', _) => {
                self.pos += 1;
                self.delim_stack.push(Delim::Bracket);
                TokenKind::LBracket
            }
            (b']', _) => {
                self.pos += 1;
                if matches!(self.delim_stack.last(), Some(Delim::Bracket)) {
                    self.delim_stack.pop();
                }
                TokenKind::RBracket
            }
            (b'{', _) => {
                self.pos += 1;
                self.delim_stack.push(Delim::Brace);
                TokenKind::LBrace
            }
            (b'}', _) => {
                self.pos += 1;
                if matches!(self.delim_stack.last(), Some(Delim::Brace)) {
                    self.delim_stack.pop();
                }
                TokenKind::RBrace
            }
            (b',', _) => {
                self.pos += 1;
                TokenKind::Comma
            }
            (b':', _) => {
                self.pos += 1;
                TokenKind::Colon
            }
            (b'.', _) => {
                self.pos += 1;
                TokenKind::Dot
            }
            (b';', _) => {
                self.pos += 1;
                TokenKind::Semicolon
            }
            (b'@', _) => {
                self.pos += 1;
                TokenKind::At
            }
            _ => {
                let ch = self.bump_char().unwrap();
                self.diagnostics.push(
                    Diagnostic::error(format!("unexpected character `{}`", ch))
                        .with_code("E0001")
                        .with_label(self.span(start, self.pos), "unrecognized token"),
                );
                return;
            }
        };

        self.emit(kind, start, self.pos);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> (Vec<TokenKind>, Vec<Diagnostic>) {
        let out = lex(src, FileId(0));
        (
            out.tokens.into_iter().map(|t| t.kind).collect(),
            out.diagnostics,
        )
    }

    #[test]
    fn lexes_braces_and_nested_block_comments() {
        let src = "\
// line comment
/* outer /* inner */ still comment */
fn main() {
    x := 42
}
";
        let (toks, diags) = kinds(src);
        assert!(diags.is_empty(), "unexpected diagnostics: {:?}", diags);
        assert_eq!(
            toks,
            vec![
                TokenKind::KwFn,
                TokenKind::Ident("main".into()),
                TokenKind::LParen,
                TokenKind::RParen,
                TokenKind::LBrace,
                TokenKind::Ident("x".into()),
                TokenKind::ColonEq,
                TokenKind::IntLit(42),
                TokenKind::Newline,
                TokenKind::RBrace,
                TokenKind::Newline,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn lexes_dollar_string_interpolation_and_keeps_literal_prices() {
        let src = r#"msg := "Xin chào $name! (#$(i + 1)) — giá $100""#;
        let (toks, diags) = kinds(src);
        assert!(diags.is_empty(), "unexpected diagnostics: {:?}", diags);
        assert_eq!(
            toks,
            vec![
                TokenKind::Ident("msg".into()),
                TokenKind::ColonEq,
                TokenKind::StringStart("Xin chào ".into()),
                TokenKind::Ident("name".into()),
                TokenKind::StringMid("! (#".into()),
                TokenKind::Ident("i".into()),
                TokenKind::Plus,
                TokenKind::IntLit(1),
                TokenKind::StringEnd(") — giá $100".into()),
                TokenKind::Newline,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn distinguishes_range_from_float() {
        let (toks, diags) = kinds("for i in 0..10 { x := 3.14 }\n");
        assert!(diags.is_empty(), "unexpected diagnostics: {:?}", diags);
        assert!(toks.contains(&TokenKind::IntLit(0)));
        assert!(toks.contains(&TokenKind::DotDot));
        assert!(toks.contains(&TokenKind::IntLit(10)));
        assert!(toks.contains(&TokenKind::FloatLit(3.14)));
    }

    #[test]
    fn reports_unterminated_block_comment() {
        let (_, diags) = kinds("/* never closed\nx := 1\n");
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code.as_deref(), Some("E0008"));
    }

    #[test]
    fn skips_utf8_bom_and_supports_nested_interp_quotes_and_hash_map_in_spawn() {
        let bom_src = "\u{FEFF}x := 1\n";
        let (toks, diags) = kinds(bom_src);
        assert!(diags.is_empty(), "BOM should not error: {:?}", diags);
        assert_eq!(toks[0], TokenKind::Ident("x".into()));

        // Both unescaped `"..."` and escaped `\"...\"` inside `$(...)`
        let interp_unescaped = r#"s := "v=$(m["k"])""#;
        let (t1, d1) = kinds(interp_unescaped);
        assert!(d1.is_empty(), "unescaped nested quote failed: {:?}", d1);
        assert!(t1.contains(&TokenKind::StringLit("k".into())));

        let interp_escaped = r#"s := "v=$(m[\"k\"])""#;
        let (t2, d2) = kinds(interp_escaped);
        assert!(d2.is_empty(), "escaped nested quote failed: {:?}", d2);
        assert!(t2.contains(&TokenKind::StringLit("k".into())));

        // `#{...}` map literal inside `spawn(() -> { ... })` must NOT pop lambda's Brace delimiter
        let spawn_src = "spawn(() -> {\n    cfg := #{ \"a\": 1 }\n    ready.send(true)\n    while true { break }\n})\n";
        let (t3, d3) = kinds(spawn_src);
        assert!(d3.is_empty(), "spawn + map lex failed: {:?}", d3);
        // Must have a Newline between `ready.send(true)` and `while`!
        let while_pos = t3.iter().position(|k| *k == TokenKind::KwWhile).unwrap();
        assert_eq!(
            t3[while_pos - 1],
            TokenKind::Newline,
            "expected Newline before `while` after map literal inside spawn lambda"
        );
    }
}
