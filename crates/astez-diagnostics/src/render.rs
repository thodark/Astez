use std::fmt::Write;

use crate::diagnostic::{Diagnostic, Severity};
use crate::source_map::SourceMap;

struct Palette {
    bold: &'static str,
    red: &'static str,
    yellow: &'static str,
    cyan: &'static str,
    blue: &'static str,
    green: &'static str,
    reset: &'static str,
}

impl Palette {
    fn enabled(use_color: bool) -> Self {
        if use_color {
            Self {
                bold: "\x1b[1m",
                red: "\x1b[1;31m",
                yellow: "\x1b[1;33m",
                cyan: "\x1b[1;36m",
                blue: "\x1b[1;34m",
                green: "\x1b[1;32m",
                reset: "\x1b[0m",
            }
        } else {
            Self {
                bold: "",
                red: "",
                yellow: "",
                cyan: "",
                blue: "",
                green: "",
                reset: "",
            }
        }
    }

    fn severity_color(&self, severity: Severity) -> &'static str {
        match severity {
            Severity::Error => self.red,
            Severity::Warning => self.yellow,
            Severity::Note => self.cyan,
        }
    }
}

/// Renders a single [`Diagnostic`] into a human-friendly Rust-style snippet.
pub fn render_diagnostic(diag: &Diagnostic, sources: &SourceMap, use_color: bool) -> String {
    let p = Palette::enabled(use_color);
    let sev_color = p.severity_color(diag.severity);
    let mut out = String::new();

    // Header: error[E0102]: message
    let _ = write!(out, "{}{}", sev_color, diag.severity.as_str());
    if let Some(code) = &diag.code {
        let _ = write!(out, "[{}]", code);
    }
    let _ = writeln!(
        out,
        "{}{}: {}{}",
        p.reset, p.bold, diag.message, p.reset
    );

    // Determine gutter width from the maximum line number referenced in labels.
    let mut max_line = 1usize;
    for label in &diag.labels {
        if let Some(file) = sources.get(label.span.file_id) {
            let (line, _) = file.line_col(label.span.start);
            max_line = max_line.max(line);
        }
    }
    let gutter_w = max_line.to_string().len();

    // Render each label
    for (idx, label) in diag.labels.iter().enumerate() {
        let Some(file) = sources.get(label.span.file_id) else {
            continue;
        };
        let (start_line, start_col) = file.line_col(label.span.start);
        let (end_line, end_col) = file.line_col(label.span.end);

        if idx == 0 {
            let _ = writeln!(
                out,
                "{:>width$}{}-->{} {}:{}:{}",
                "",
                p.blue,
                p.reset,
                file.name,
                start_line,
                start_col,
                width = gutter_w
            );
        } else {
            let _ = writeln!(
                out,
                "{:>width$}{}:::{} {}:{}:{}",
                "",
                p.blue,
                p.reset,
                file.name,
                start_line,
                start_col,
                width = gutter_w
            );
        }

        let _ = writeln!(
            out,
            "{:>width$} {}|{}",
            "",
            p.blue,
            p.reset,
            width = gutter_w
        );

        let line_text = file.line_text(start_line);
        let display_line = line_text.replace('\t', "    ");
        let _ = writeln!(
            out,
            "{}{:>width$}{} {}|{} {}",
            p.blue,
            start_line,
            p.reset,
            p.blue,
            p.reset,
            display_line,
            width = gutter_w
        );

        // Compute visual prefix accounting for tabs expanded to 4 spaces.
        let prefix_chars = start_col.saturating_sub(1);
        let visual_indent: usize = line_text
            .chars()
            .take(prefix_chars)
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();

        let caret_len = if start_line == end_line {
            let raw_span_chars = end_col.saturating_sub(start_col);
            let visual_span: usize = line_text
                .chars()
                .skip(prefix_chars)
                .take(raw_span_chars)
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum();
            visual_span.max(1)
        } else {
            let remaining: usize = line_text
                .chars()
                .skip(prefix_chars)
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum();
            remaining.max(1)
        };

        let marker_char = if label.is_primary { '^' } else { '-' };
        let marker_color = if label.is_primary { sev_color } else { p.blue };
        let carets: String = std::iter::repeat(marker_char).take(caret_len).collect();

        let _ = write!(
            out,
            "{:>width$} {}|{} {}{}{}{}",
            "",
            p.blue,
            p.reset,
            " ".repeat(visual_indent),
            marker_color,
            carets,
            p.reset,
            width = gutter_w
        );
        if let Some(msg) = &label.message {
            let _ = write!(out, " {}{}{}", marker_color, msg, p.reset);
        }
        let _ = writeln!(out);
    }

    if !diag.labels.is_empty() && (!diag.notes.is_empty() || diag.help.is_some()) {
        let _ = writeln!(
            out,
            "{:>width$} {}|{}",
            "",
            p.blue,
            p.reset,
            width = gutter_w
        );
    }

    for note in &diag.notes {
        let _ = writeln!(
            out,
            "{:>width$} {}={} {}note{}: {}",
            "",
            p.blue,
            p.reset,
            p.cyan,
            p.reset,
            note,
            width = gutter_w
        );
    }

    if let Some(help) = &diag.help {
        let _ = writeln!(
            out,
            "{:>width$} {}={} {}help{}: {}",
            "",
            p.blue,
            p.reset,
            p.green,
            p.reset,
            help,
            width = gutter_w
        );
    }

    out
}

/// Renders a list of diagnostics separated by blank lines.
pub fn render_all(diagnostics: &[Diagnostic], sources: &SourceMap, use_color: bool) -> String {
    diagnostics
        .iter()
        .map(|d| render_diagnostic(d, sources, use_color))
        .collect::<Vec<_>>()
        .join("\n")
}
