pub mod diagnostic;
pub mod render;
pub mod source_map;
pub mod span;

pub use diagnostic::{Diagnostic, Label, Severity};
pub use render::{render_all, render_diagnostic};
pub use source_map::{SourceFile, SourceMap};
pub use span::{FileId, Span};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_clean_error_snippet_with_crlf() {
        let mut sm = SourceMap::new();
        let src = "fn add(a, b)\r\n    return a + b\r\n";
        let fid = sm.add_file("demo.az", src);
        let span = Span::point(fid, 12);

        let diag = Diagnostic::error("expected ':' after function signature")
            .with_code("E0102")
            .with_label(span, "expected ':' here")
            .with_help("add ':' at the end of the line to open an indented block");

        let rendered = render_diagnostic(&diag, &sm, false);
        assert!(rendered.contains("error[E0102]: expected ':' after function signature"));
        assert!(rendered.contains("--> demo.az:1:13"));
        assert!(rendered.contains("1 | fn add(a, b)"));
        assert!(rendered.contains("^ expected ':' here"));
        assert!(rendered.contains("help: add ':' at the end of the line"));
    }

    #[test]
    fn handles_utf8_columns_correctly() {
        let mut sm = SourceMap::new();
        let src = "let tên = \"Xin chào\"\n";
        let fid = sm.add_file("vn.az", src);
        let file = sm.get(fid).unwrap();
        let eq_offset = src.find('=').unwrap();
        let (line, col) = file.line_col(eq_offset);
        assert_eq!(line, 1);
        // "let tên " has 8 Unicode chars -> '=' is column 9
        assert_eq!(col, 9);
    }
}
