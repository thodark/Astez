use crate::span::{FileId, Span};

/// A single source file registered in [`SourceMap`].
#[derive(Debug, Clone)]
pub struct SourceFile {
    pub id: FileId,
    pub name: String,
    pub source: String,
    line_starts: Vec<usize>,
}

impl SourceFile {
    pub fn new(id: FileId, name: impl Into<String>, source: impl Into<String>) -> Self {
        let source = source.into();
        let mut line_starts = vec![0];
        for (idx, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self {
            id,
            name: name.into(),
            source,
            line_starts,
        }
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Converts a byte offset into a 1-based `(line, column)` pair (in Unicode scalar values).
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let mut clamped = offset.min(self.source.len());
        while clamped > 0 && !self.source.is_char_boundary(clamped) {
            clamped -= 1;
        }

        let line_idx = match self.line_starts.binary_search(&clamped) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let line_start = self.line_starts[line_idx];
        let col = self.source[line_start..clamped].chars().count() + 1;
        (line_idx + 1, col)
    }

    /// Returns the text of a 1-based line without trailing `\r` or `\n`.
    pub fn line_text(&self, line_1based: usize) -> &str {
        if line_1based == 0 || line_1based > self.line_starts.len() {
            return "";
        }
        let idx = line_1based - 1;
        let start = self.line_starts[idx];
        let end = if idx + 1 < self.line_starts.len() {
            self.line_starts[idx + 1]
        } else {
            self.source.len()
        };
        self.source[start..end].trim_end_matches(['\r', '\n'])
    }

    /// Returns the byte slice covered by `span` if valid.
    pub fn slice(&self, span: Span) -> &str {
        if span.file_id != self.id {
            return "";
        }
        let start = span.start.min(self.source.len());
        let end = span.end.min(self.source.len()).max(start);
        if self.source.is_char_boundary(start) && self.source.is_char_boundary(end) {
            &self.source[start..end]
        } else {
            ""
        }
    }
}

/// Collection of source files indexed by [`FileId`].
#[derive(Debug, Default, Clone)]
pub struct SourceMap {
    files: Vec<SourceFile>,
}

impl SourceMap {
    pub fn new() -> Self {
        Self { files: Vec::new() }
    }

    pub fn add_file(&mut self, name: impl Into<String>, source: impl Into<String>) -> FileId {
        let id = FileId(self.files.len() as u32);
        self.files.push(SourceFile::new(id, name, source));
        id
    }

    pub fn get(&self, id: FileId) -> Option<&SourceFile> {
        self.files.get(id.0 as usize)
    }
}
