use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};

use astez_ast::{format_source, Param, PatternKind, Program, StmtKind, TypeExpr, TypeKind};
use astez_diagnostics::{Diagnostic, Severity, SourceMap, Span};
use astez_parser::parse_source;
use astez_types::{check_program, CheckOptions};

/// Runs the zero-dependency JSON-RPC Language Server for Astez over stdio (`vyloz lsp`).
pub fn run_stdio_server() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    let mut server = LspServer::new();

    while let Some(body) = read_lsp_message(&mut reader)? {
        let responses = server.handle_message(&body);
        for resp in responses {
            write_lsp_message(&mut writer, &resp)?;
        }
        if server.should_exit {
            break;
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct SymbolInfo {
    name: String,
    /// LSP CompletionItemKind (3=Function, 2=Method, 22=Struct, 13=Enum, 6=Variable)
    completion_kind: u8,
    signature: String,
    start_line: usize,
    start_col: usize,
    end_line: usize,
    end_col: usize,
}

#[derive(Debug, Clone)]
struct DocumentState {
    text: String,
    symbols: Vec<SymbolInfo>,
}

pub struct LspServer {
    documents: HashMap<String, DocumentState>,
    pub should_exit: bool,
}

impl Default for LspServer {
    fn default() -> Self {
        Self::new()
    }
}

impl LspServer {
    pub fn new() -> Self {
        Self {
            documents: HashMap::new(),
            should_exit: false,
        }
    }

    /// Processes one raw JSON-RPC request/notification and returns zero or more JSON payloads to send.
    pub fn handle_message(&mut self, msg: &str) -> Vec<String> {
        let method = extract_json_string(msg, "method").unwrap_or_default();
        let id = extract_json_raw_field(msg, "id");

        match method.as_str() {
            "initialize" => {
                let id_str = id.unwrap_or_else(|| "null".into());
                vec![format!(
                    r#"{{"jsonrpc":"2.0","id":{},"result":{{"capabilities":{{"textDocumentSync":1,"hoverProvider":true,"completionProvider":{{"triggerCharacters":[".",":"]}},"definitionProvider":true,"documentFormattingProvider":true,"renameProvider":true}},"serverInfo":{{"name":"astez-lsp","version":"0.2.0"}}}}}}"#,
                    id_str
                )]
            }
            "initialized" => Vec::new(),
            "shutdown" => {
                let id_str = id.unwrap_or_else(|| "null".into());
                vec![format!(
                    r#"{{"jsonrpc":"2.0","id":{},"result":null}}"#,
                    id_str
                )]
            }
            "exit" => {
                self.should_exit = true;
                Vec::new()
            }
            "textDocument/didOpen" | "textDocument/didChange" => {
                if let (Some(uri), Some(text)) = (
                    extract_json_string(msg, "uri"),
                    extract_json_string(msg, "text"),
                ) {
                    let (diag_notif, symbols) = self.analyze_document(&uri, &text);
                    self.documents.insert(uri, DocumentState { text, symbols });
                    return vec![diag_notif];
                }
                Vec::new()
            }
            "textDocument/didClose" => {
                if let Some(uri) = extract_json_string(msg, "uri") {
                    self.documents.remove(&uri);
                }
                Vec::new()
            }
            "textDocument/hover" => {
                let id_str = id.unwrap_or_else(|| "null".into());
                if let Some(md) = self.compute_hover(msg) {
                    vec![format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":{{"contents":{{"kind":"markdown","value":{}}}}}}}"#,
                        id_str,
                        json_escape(&md)
                    )]
                } else {
                    vec![format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":null}}"#,
                        id_str
                    )]
                }
            }
            "textDocument/completion" => {
                let id_str = id.unwrap_or_else(|| "null".into());
                let items_json = self.compute_completion(msg);
                vec![format!(
                    r#"{{"jsonrpc":"2.0","id":{},"result":{{"isIncomplete":false,"items":[{}]}}}}"#,
                    id_str, items_json
                )]
            }
            "textDocument/definition" => {
                let id_str = id.unwrap_or_else(|| "null".into());
                if let Some(loc_json) = self.compute_definition(msg) {
                    vec![format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":{}}}"#,
                        id_str, loc_json
                    )]
                } else {
                    vec![format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":null}}"#,
                        id_str
                    )]
                }
            }
            "textDocument/formatting" => {
                let id_str = id.unwrap_or_else(|| "null".into());
                if let Some(edits_json) = self.compute_formatting(msg) {
                    vec![format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":[{}]}}"#,
                        id_str, edits_json
                    )]
                } else {
                    vec![format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":[]}}"#,
                        id_str
                    )]
                }
            }
            "textDocument/rename" => {
                let id_str = id.unwrap_or_else(|| "null".into());
                if let Some(edit_json) = self.compute_rename(msg) {
                    vec![format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":{}}}"#,
                        id_str, edit_json
                    )]
                } else {
                    vec![format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":null}}"#,
                        id_str
                    )]
                }
            }
            _ => {
                if let Some(id_str) = id {
                    vec![format!(
                        r#"{{"jsonrpc":"2.0","id":{},"result":null}}"#,
                        id_str
                    )]
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn analyze_document(&self, uri: &str, text: &str) -> (String, Vec<SymbolInfo>) {
        let mut sm = SourceMap::new();
        let fid = sm.add_file(uri, text);
        let parsed = parse_source(text, fid);
        let mut all_diags: Vec<Diagnostic> = parsed.diagnostics;
        if all_diags.is_empty() {
            let typed = check_program(&parsed.program, CheckOptions::default());
            all_diags.extend(typed.diagnostics);
        }

        let file = sm.get(fid).unwrap();
        let symbols = index_symbols(&parsed.program, file);

        let mut items = Vec::new();
        for d in &all_diags {
            let (sl, sc, el, ec) = if let Some(lbl) = d.labels.first() {
                span_to_lsp_range(lbl.span, file)
            } else {
                (0, 0, 0, 1)
            };
            let sev = match d.severity {
                Severity::Error => 1,
                Severity::Warning => 2,
                Severity::Note => 3,
            };
            let code_json = d
                .code
                .as_deref()
                .map(json_escape)
                .unwrap_or_else(|| "\"AZ\"".into());
            items.push(format!(
                r#"{{"range":{{"start":{{"line":{},"character":{}}},"end":{{"line":{},"character":{}}}}},"severity":{},"code":{},"source":"astez","message":{}}}"#,
                sl,
                sc,
                el,
                ec,
                sev,
                code_json,
                json_escape(&d.message)
            ));
        }

        let notif = format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{{"uri":{},"diagnostics":[{}]}}}}"#,
            json_escape(uri),
            items.join(",")
        );
        (notif, symbols)
    }

    fn compute_hover(&self, msg: &str) -> Option<String> {
        let uri = extract_json_string(msg, "uri")?;
        let doc = self.documents.get(&uri)?;
        let line_idx: usize = extract_json_raw_field(msg, "line")?.parse().ok()?;
        let char_idx: usize = extract_json_raw_field(msg, "character")?.parse().ok()?;

        let line = doc.text.lines().nth(line_idx)?;
        let word = word_at_column(line, char_idx)?;

        // Check user-defined symbol in this document first.
        if let Some(sym) = doc.symbols.iter().find(|s| s.name == word) {
            return Some(format!(
                "```astez\n{}\n```\n\nDefined at line {}",
                sym.signature,
                sym.start_line + 1
            ));
        }

        keyword_or_builtin_doc(&word).map(|s| s.to_string())
    }

    fn compute_completion(&self, msg: &str) -> String {
        let Some(uri) = extract_json_string(msg, "uri") else {
            return String::new();
        };
        let Some(doc) = self.documents.get(&uri) else {
            return String::new();
        };
        let line_idx: usize = extract_json_raw_field(msg, "line")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let char_idx: usize = extract_json_raw_field(msg, "character")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);

        let line = doc.text.lines().nth(line_idx).unwrap_or("");
        let prefix_chars: Vec<char> = line.chars().take(char_idx).collect();
        let before: String = prefix_chars.iter().collect();

        // Member completion after `<module>.`
        if let Some(dot_pos) = before.rfind('.') {
            let after_dot = &before[dot_pos + 1..];
            if after_dot.chars().all(|c| c == '_' || c.is_alphanumeric()) {
                let lhs = before[..dot_pos].trim_end();
                let ns: String = lhs
                    .chars()
                    .rev()
                    .take_while(|c| *c == '_' || c.is_alphanumeric())
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                if let Some(members) = stdlib_module_members(&ns) {
                    return members
                        .iter()
                        .filter(|(m, _)| m.starts_with(after_dot))
                        .map(|(m, detail)| {
                            format!(
                                r#"{{"label":{},"kind":2,"detail":{}}}"#,
                                json_escape(m),
                                json_escape(detail)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                }
            }
        }

        // Word prefix filter
        let word_prefix: String = before
            .chars()
            .rev()
            .take_while(|c| *c == '_' || c.is_alphanumeric())
            .collect::<String>()
            .chars()
            .rev()
            .collect();

        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();

        // 1. User-defined symbols in current file
        for sym in &doc.symbols {
            if sym.name.starts_with(&word_prefix) && seen.insert(sym.name.clone()) {
                items.push(format!(
                    r#"{{"label":{},"kind":{},"detail":{}}}"#,
                    json_escape(&sym.name),
                    sym.completion_kind,
                    json_escape(&sym.signature)
                ));
            }
        }

        // 2. Stdlib namespaces & built-ins
        for (label, kind, detail) in BUILTIN_COMPLETIONS {
            if label.starts_with(&word_prefix) && seen.insert((*label).to_string()) {
                items.push(format!(
                    r#"{{"label":{},"kind":{},"detail":{}}}"#,
                    json_escape(label),
                    kind,
                    json_escape(detail)
                ));
            }
        }

        // 3. Keywords
        for kw in ASTEZ_KEYWORDS {
            if kw.starts_with(&word_prefix) && seen.insert((*kw).to_string()) {
                items.push(format!(
                    r#"{{"label":{},"kind":14,"detail":"keyword"}}"#,
                    json_escape(kw)
                ));
            }
        }

        items.join(",")
    }

    fn compute_definition(&self, msg: &str) -> Option<String> {
        let uri = extract_json_string(msg, "uri")?;
        let doc = self.documents.get(&uri)?;
        let line_idx: usize = extract_json_raw_field(msg, "line")?.parse().ok()?;
        let char_idx: usize = extract_json_raw_field(msg, "character")?.parse().ok()?;

        let line = doc.text.lines().nth(line_idx)?;
        let word = word_at_column(line, char_idx)?;
        let sym = doc.symbols.iter().find(|s| s.name == word)?;

        Some(format!(
            r#"{{"uri":{},"range":{{"start":{{"line":{},"character":{}}},"end":{{"line":{},"character":{}}}}}}}"#,
            json_escape(&uri),
            sym.start_line,
            sym.start_col,
            sym.end_line,
            sym.end_col
        ))
    }

    fn compute_formatting(&self, msg: &str) -> Option<String> {
        let uri = extract_json_string(msg, "uri")?;
        let doc = self.documents.get(&uri)?;
        let mut sm = SourceMap::new();
        let fid = sm.add_file(&uri, &doc.text);
        let parsed = parse_source(&doc.text, fid);
        if !parsed.diagnostics.is_empty() {
            return None;
        }
        let formatted = format_source(&parsed.program);
        let line_count = doc.text.lines().count();
        let last_line_len = doc.text.lines().last().map(|l| l.chars().count()).unwrap_or(0);
        Some(format!(
            r#"{{"range":{{"start":{{"line":0,"character":0}},"end":{{"line":{},"character":{}}}}},"newText":{}}}"#,
            line_count,
            last_line_len,
            json_escape(&formatted)
        ))
    }

    fn compute_rename(&self, msg: &str) -> Option<String> {
        let uri = extract_json_string(msg, "uri")?;
        let new_name = extract_json_string(msg, "newName")?;
        if new_name.is_empty() {
            return None;
        }
        let doc = self.documents.get(&uri)?;
        let line_idx: usize = extract_json_raw_field(msg, "line")?.parse().ok()?;
        let char_idx: usize = extract_json_raw_field(msg, "character")?.parse().ok()?;

        let line = doc.text.lines().nth(line_idx)?;
        let old_name = word_at_column(line, char_idx)?;
        let occurrences = find_identifier_occurrences(&doc.text, &old_name);
        if occurrences.is_empty() {
            return None;
        }

        let edits: Vec<String> = occurrences
            .into_iter()
            .map(|(l, start_c, end_c)| {
                format!(
                    r#"{{"range":{{"start":{{"line":{},"character":{}}},"end":{{"line":{},"character":{}}}}},"newText":{}}}"#,
                    l,
                    start_c,
                    l,
                    end_c,
                    json_escape(&new_name)
                )
            })
            .collect();

        Some(format!(
            r#"{{"changes":{{{}:[{}]}}}}"#,
            json_escape(&uri),
            edits.join(",")
        ))
    }
}

fn span_to_lsp_range(
    span: Span,
    file: &astez_diagnostics::SourceFile,
) -> (usize, usize, usize, usize) {
    let (l1, c1) = file.line_col(span.start);
    let (l2, c2) = file.line_col(span.end.max(span.start + 1));
    (
        l1.saturating_sub(1),
        c1.saturating_sub(1),
        l2.saturating_sub(1),
        c2.saturating_sub(1),
    )
}

fn format_type_expr(ty: &TypeExpr) -> String {
    match &ty.kind {
        TypeKind::Named { name, generics } => {
            if generics.is_empty() {
                name.name.clone()
            } else {
                format!(
                    "{}<{}>",
                    name.name,
                    generics
                        .iter()
                        .map(format_type_expr)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeKind::Optional(inner) => format!("{}?", format_type_expr(inner)),
        TypeKind::Result { ok, err } => {
            format!("{} ! {}", format_type_expr(ok), format_type_expr(err))
        }
        TypeKind::Tuple(elems) => format!(
            "({})",
            elems
                .iter()
                .map(format_type_expr)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TypeKind::Fn { params, ret } => format!(
            "fn({}) -> {}",
            params
                .iter()
                .map(format_type_expr)
                .collect::<Vec<_>>()
                .join(", "),
            format_type_expr(ret)
        ),
        TypeKind::Slice(inner) => format!("[{}]", format_type_expr(inner)),
    }
}

fn format_fn_signature(
    is_pub: bool,
    name: &str,
    params: &[Param],
    return_ty: Option<&TypeExpr>,
    owner: Option<&str>,
) -> String {
    let params_str: Vec<String> = params
        .iter()
        .map(|p| {
            let mut s = String::new();
            if p.is_mut {
                s.push_str("mut ");
            }
            s.push_str(&p.name.name);
            if let Some(t) = &p.ty {
                s.push_str(": ");
                s.push_str(&format_type_expr(t));
            }
            s
        })
        .collect();
    let ret = return_ty
        .map(|t| format!(" -> {}", format_type_expr(t)))
        .unwrap_or_default();
    let pub_kw = if is_pub { "pub " } else { "" };
    match owner {
        Some(o) => format!(
            "{}fn {}.{}({}){}",
            pub_kw,
            o,
            name,
            params_str.join(", "),
            ret
        ),
        None => format!("{}fn {}({}){}", pub_kw, name, params_str.join(", "), ret),
    }
}

fn index_symbols(program: &Program, file: &astez_diagnostics::SourceFile) -> Vec<SymbolInfo> {
    let mut out = Vec::new();
    for stmt in &program.items {
        let (sl, sc, el, ec) = span_to_lsp_range(stmt.span, file);
        match &stmt.kind {
            StmtKind::FnDecl {
                is_pub,
                name,
                params,
                return_ty,
                ..
            } => {
                out.push(SymbolInfo {
                    name: name.name.clone(),
                    completion_kind: 3,
                    signature: format_fn_signature(
                        *is_pub,
                        &name.name,
                        params,
                        return_ty.as_ref(),
                        None,
                    ),
                    start_line: sl,
                    start_col: sc,
                    end_line: el,
                    end_col: ec,
                });
            }
            StmtKind::TypeDecl { name, fields, .. } => {
                let field_strs: Vec<String> = fields
                    .iter()
                    .map(|fl| format!("{}: {}", fl.name.name, format_type_expr(&fl.ty)))
                    .collect();
                out.push(SymbolInfo {
                    name: name.name.clone(),
                    completion_kind: 22,
                    signature: format!("type {} {{ {} }}", name.name, field_strs.join(", ")),
                    start_line: sl,
                    start_col: sc,
                    end_line: el,
                    end_col: ec,
                });
            }
            StmtKind::EnumDecl { name, variants, .. } => {
                let var_strs: Vec<String> =
                    variants.iter().map(|v| v.name.name.clone()).collect();
                out.push(SymbolInfo {
                    name: name.name.clone(),
                    completion_kind: 13,
                    signature: format!("enum {} {{ {} }}", name.name, var_strs.join(", ")),
                    start_line: sl,
                    start_col: sc,
                    end_line: el,
                    end_col: ec,
                });
            }
            StmtKind::OnDecl {
                target, methods, ..
            } => {
                let target_str = format_type_expr(target);
                for m in methods {
                    if let StmtKind::FnDecl {
                        is_pub,
                        name,
                        params,
                        return_ty,
                        ..
                    } = &m.kind
                    {
                        let (ml, mc, mel, mec) = span_to_lsp_range(m.span, file);
                        out.push(SymbolInfo {
                            name: name.name.clone(),
                            completion_kind: 2,
                            signature: format_fn_signature(
                                *is_pub,
                                &name.name,
                                params,
                                return_ty.as_ref(),
                                Some(&target_str),
                            ),
                            start_line: ml,
                            start_col: mc,
                            end_line: mel,
                            end_col: mec,
                        });
                    }
                }
            }
            StmtKind::VarDecl {
                is_mut,
                pattern,
                ty,
                ..
            } => {
                if let PatternKind::Ident(ident) = &pattern.kind {
                    let mut_kw = if *is_mut { "mut " } else { "" };
                    let ty_str = ty
                        .as_ref()
                        .map(|t| format!(": {}", format_type_expr(t)))
                        .unwrap_or_default();
                    out.push(SymbolInfo {
                        name: ident.name.clone(),
                        completion_kind: 6,
                        signature: format!("{}{}{}", mut_kw, ident.name, ty_str),
                        start_line: sl,
                        start_col: sc,
                        end_line: el,
                        end_col: ec,
                    });
                }
            }
            StmtKind::ExternFn {
                abi,
                name,
                params,
                return_ty,
            } => {
                let param_strs: Vec<String> = params
                    .iter()
                    .map(|p| {
                        let t = p
                            .ty
                            .as_ref()
                            .map(format_type_expr)
                            .unwrap_or_else(|| "any".into());
                        format!("{}: {}", p.name.name, t)
                    })
                    .collect();
                let ret = return_ty
                    .as_ref()
                    .map(|t| format!(" -> {}", format_type_expr(t)))
                    .unwrap_or_default();
                out.push(SymbolInfo {
                    name: name.name.clone(),
                    completion_kind: 3,
                    signature: format!(
                        "extern \"{}\" fn {}({}){}",
                        abi,
                        name.name,
                        param_strs.join(", "),
                        ret
                    ),
                    start_line: sl,
                    start_col: sc,
                    end_line: el,
                    end_col: ec,
                });
            }
            _ => {}
        }
    }
    out
}

/// Finds all whole-word identifier occurrences outside strings and comments.
fn find_identifier_occurrences(text: &str, target: &str) -> Vec<(usize, usize, usize)> {
    let mut results = Vec::new();
    let is_word = |c: char| c == '_' || c.is_alphanumeric();
    let mut in_block_comment = 0usize;

    for (line_idx, line) in text.lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        let mut in_string = false;
        let mut escaped = false;
        while i < chars.len() {
            if in_block_comment > 0 {
                if i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '*' {
                    in_block_comment += 1;
                    i += 2;
                    continue;
                }
                if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '/' {
                    in_block_comment -= 1;
                    i += 2;
                    continue;
                }
                i += 1;
                continue;
            }
            if in_string {
                if escaped {
                    escaped = false;
                } else if chars[i] == '\\' {
                    escaped = true;
                } else if chars[i] == '"' {
                    in_string = false;
                }
                i += 1;
                continue;
            }
            if i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '/' {
                break;
            }
            if i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '*' {
                in_block_comment += 1;
                i += 2;
                continue;
            }
            if chars[i] == '"' {
                in_string = true;
                i += 1;
                continue;
            }
            if is_word(chars[i]) {
                let start = i;
                while i < chars.len() && is_word(chars[i]) {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                if word == target {
                    results.push((line_idx, start, i));
                }
            } else {
                i += 1;
            }
        }
    }
    results
}

fn word_at_column(line: &str, col: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let idx = if col < chars.len() {
        col
    } else {
        chars.len() - 1
    };
    let is_word = |c: char| c == '_' || c.is_alphanumeric();
    if !is_word(chars[idx]) {
        return None;
    }
    let mut start = idx;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    Some(chars[start..end].iter().collect())
}

const ASTEZ_KEYWORDS: &[&str] = &[
    "fn", "mut", "type", "enum", "on", "if", "else", "for", "in", "while", "loop", "match",
    "return", "break", "continue", "with", "arena", "as", "import", "from", "pub", "extern",
    "true", "false", "nil", "and", "or", "not",
];

const BUILTIN_COMPLETIONS: &[(&str, u8, &str)] = &[
    ("print", 3, "fn print(args...)"),
    ("len", 3, "fn len(x) -> i64"),
    ("str", 3, "fn str(x) -> str"),
    ("int", 3, "fn int(x) -> i64"),
    ("float", 3, "fn float(x) -> f64"),
    ("ord", 3, "fn ord(c: str | char) -> i64"),
    ("chr", 3, "fn chr(code: i64) -> str"),
    ("bytes_to_str", 3, "fn bytes_to_str(bytes: List<u8>) -> str"),
    ("parse_int", 3, "fn parse_int(s: str) -> i64?"),
    ("assert", 3, "fn assert(cond: bool, msg?: str)"),
    ("Ok", 4, "Result Ok(value)"),
    ("Err", 4, "Result Err(error)"),
    ("spawn", 3, "fn spawn(closure, args...) -> Task"),
    ("chan", 3, "fn chan() -> Channel"),
    ("filter", 3, "fn filter(list, pred) -> List"),
    ("map", 3, "fn map(list, f) -> List"),
    ("each", 3, "fn each(list, f)"),
    ("reduce", 3, "fn reduce(list, init, f)"),
    ("range", 3, "fn range(start, end) -> List<i64>"),
    ("gc", 3, "fn gc() -> i64 (cycle-safe mark-sweep)"),
    ("heap_stats", 3, "fn heap_stats() -> (live, reclaimed)"),
    ("json", 9, "module json (parse, stringify)"),
    ("http", 9, "module http (serve, serve_once, get)"),
    ("os", 9, "module os (args, env, cwd, platform, exec)"),
    ("fs", 9, "module fs (read, write, exists, list_dir, mkdir, remove)"),
    ("math", 9, "module math (sqrt, sin, cos, abs, pow, floor, ceil, PI)"),
    ("time", 9, "module time (now_ms, sleep)"),
];

fn stdlib_module_members(ns: &str) -> Option<&'static [(&'static str, &'static str)]> {
    Some(match ns {
        "json" => &[
            ("parse", "fn json.parse(text: str) -> any ! str"),
            ("stringify", "fn json.stringify(val) -> str"),
        ],
        "http" => &[
            ("get", "fn http.get(url: str) -> Map ! str"),
            (
                "serve",
                "fn http.serve(addr: str, handler: fn(req) -> Map | str)",
            ),
            (
                "serve_once",
                "fn http.serve_once(addr: str, handler: fn(req) -> Map | str) -> Ok(true) ! str",
            ),
        ],
        "os" => &[
            ("args", "fn os.args() -> List<str>"),
            ("env", "fn os.env(key: str) -> str?"),
            ("cwd", "fn os.cwd() -> str"),
            ("platform", "fn os.platform() -> str"),
            (
                "exec",
                "fn os.exec(cmd: str, args?: List<str>) -> Map ! str (keys: code, status, stdout, stderr)",
            ),
        ],
        "fs" => &[
            ("read_text", "fn fs.read_text(path: str) -> str ! str"),
            ("read", "fn fs.read(path: str) -> str ! str (alias for fs.read_text)"),
            ("write_text", "fn fs.write_text(path: str, content: str) -> nil ! str"),
            ("write", "fn fs.write(path: str, content: str) -> nil ! str (alias for fs.write_text)"),
            ("exists", "fn fs.exists(path: str) -> bool"),
            ("list_dir", "fn fs.list_dir(path: str) -> List<str> ! str"),
            ("mkdir", "fn fs.mkdir(path: str) -> nil ! str"),
            ("remove", "fn fs.remove(path: str) -> nil ! str"),
            ("open", "fn fs.open(path: str) -> File ! str"),
        ],
        "math" => &[
            ("sqrt", "fn math.sqrt(x: f64) -> f64"),
            ("abs", "fn math.abs(x) -> number"),
            ("pow", "fn math.pow(x: f64, y: f64) -> f64"),
            ("sin", "fn math.sin(x: f64) -> f64"),
            ("cos", "fn math.cos(x: f64) -> f64"),
            ("log", "fn math.log(x: f64) -> f64"),
            ("log2", "fn math.log2(x: f64) -> f64"),
            ("log10", "fn math.log10(x: f64) -> f64"),
            ("exp", "fn math.exp(x: f64) -> f64"),
            ("floor", "fn math.floor(x: f64) -> i64"),
            ("ceil", "fn math.ceil(x: f64) -> i64"),
            ("min", "fn math.min(a, b)"),
            ("max", "fn math.max(a, b)"),
            ("pi", "const math.pi: f64 = 3.141592653589793"),
            ("PI", "const math.PI: f64 = 3.141592653589793"),
            ("e", "const math.e: f64 = 2.718281828459045"),
        ],
        "time" => &[
            ("now", "fn time.now() -> f64 (elapsed seconds)"),
            ("ms", "fn time.ms() -> i64 (elapsed milliseconds)"),
            ("now_ms", "fn time.now_ms() -> i64 (alias for time.ms)"),
            ("sleep", "fn time.sleep(ms: i64)"),
        ],
        _ => return None,
    })
}

fn keyword_or_builtin_doc(word: &str) -> Option<&'static str> {
    Some(match word {
        "fn" => "**Astez keyword `fn`**\n\nDeclares a function: `fn name(a, b) { ... }` or single-expression `fn square(x) = x * x`.",
        "mut" => "**Astez keyword `mut`**\n\nMarks a binding or method receiver (`mut self`) as mutable. Bindings with `:=` are immutable by default.",
        "type" => "**Astez keyword `type`**\n\nDeclares an unboxed value struct (`type Vec3 { x: f64, y: f64 }`).",
        "enum" => "**Astez keyword `enum`**\n\nDeclares a tagged sum type / algebraic data type matched exhaustively with `match`.",
        "on" => "**Astez keyword `on`**\n\nAttaches methods to a type (`on Vec3 { fn dot(self, other: Vec3) -> f64 = ... }`).",
        "import" | "from" => "**Astez Module System (`import` / `from ... import`)**\n\nLoads `.az` modules relative to the current file (e.g. `import math_ops`, `from utils.vec import Vec3 as V`). Works across VM, Type Checker, and Native AOT.",
        "pub" => "**Astez keyword `pub`**\n\nExports a function, type, or enum from a module.",
        "with" | "arena" => "**Astez Arena Region (`with arena as a { ... }`)**\n\nAllocates objects in a linear bump-pointer arena reclaimed deterministically in O(1) on scope exit — zero GC pauses.",
        "spawn" => "**`spawn(fn, args...) -> Task`**\n\nSpawns a closure on a real concurrent OS thread with isolated state (zero data races). Call `.join()` to await the result.",
        "chan" => "**`chan() -> Channel`**\n\nCreates a thread-safe message channel with `.send(val)`, `.recv()`, and `.close()`.",
        "Ok" | "Err" => "**`Result` constructor (`Ok(val)` / `Err(err)`)**\n\nUse postfix `!` (`expr!`) to unwrap `Ok` or early-return `Err`.",
        "extern" => "**Astez FFI (`extern \"C\" fn ...`)**\n\nDeclares a zero-overhead foreign C ABI function callable directly in native AOT builds.",
        "json" => "**Stdlib module `json`**\n\n- `json.parse(text) -> any ! str`\n- `json.stringify(val) -> str`",
        "http" => "**Stdlib module `http`**\n\n- `http.get(url) -> Map ! str`\n- `http.serve(addr, handler)`\n- `http.serve_once(addr, handler)`",
        "os" => "**Stdlib module `os`**\n\n- `os.args()`, `os.env(key)`, `os.cwd()`, `os.platform()`, `os.exec(cmd, args)`",
        "fs" => "**Stdlib module `fs`**\n\n- `fs.read`, `fs.write`, `fs.exists`, `fs.list_dir`, `fs.mkdir`, `fs.remove`",
        "gc" => "**`gc() -> i64`**\n\nRuns the cycle-safe mark-sweep garbage collector on heap objects outside active `with arena` regions and returns the number of freed objects.",
        _ => return None,
    })
}

fn read_lsp_message(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            content_length = rest.trim().parse().ok();
        }
    }
    let Some(len) = content_length else {
        return Ok(None);
    };
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn write_lsp_message(writer: &mut impl Write, payload: &str) -> io::Result<()> {
    write!(
        writer,
        "Content-Length: {}\r\n\r\n{}",
        payload.len(),
        payload
    )?;
    writer.flush()
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Lightweight JSON string extractor (handles standard escapes) for zero-dependency LSP.
fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\"", key);
    let idx = json.find(&needle)?;
    let rest = &json[idx + needle.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    if !after.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = after[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

fn extract_json_raw_field(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\"", key);
    let idx = json.find(&needle)?;
    let rest = &json[idx + needle.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    if after.starts_with('"') {
        let s = extract_json_string(json, key)?;
        return Some(json_escape(&s));
    }
    let end = after
        .find([',', '}', ']', ' ', '\r', '\n'])
        .unwrap_or(after.len());
    Some(after[..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsp_initializes_publishes_diagnostics_and_serves_hover() {
        let mut srv = LspServer::new();

        let init_resp =
            srv.handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
        assert_eq!(init_resp.len(), 1);
        assert!(init_resp[0].contains("astez-lsp"));
        assert!(init_resp[0].contains("\"hoverProvider\":true"));
        assert!(init_resp[0].contains("\"completionProvider\""));
        assert!(init_resp[0].contains("\"definitionProvider\":true"));
        assert!(init_resp[0].contains("\"documentFormattingProvider\":true"));
        assert!(init_resp[0].contains("\"renameProvider\":true"));

        let open_resp = srv.handle_message(
            r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///test.az","text":"with arena as a {\n    x: i64 := \"bad\"\n}\n"}}}"#,
        );
        assert_eq!(open_resp.len(), 1);
        assert!(open_resp[0].contains("publishDiagnostics"));
        assert!(open_resp[0].contains("E0301"));

        let hover_resp = srv.handle_message(
            r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///test.az"},"position":{"line":0,"character":6}}}"#,
        );
        assert_eq!(hover_resp.len(), 1);
        assert!(hover_resp[0].contains("Arena Region"));
    }

    #[test]
    fn lsp_supports_completion_definition_symbol_hover_formatting_and_rename() {
        let mut srv = LspServer::new();
        let doc = "fn compute_total(a: i64, b: i64) -> i64 = a + b\nx := compute_total(3, 4)\njson.\n";
        let open_msg = format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"file:///app.az","text":{}}}}}}}"#,
            json_escape(doc)
        );
        srv.handle_message(&open_msg);

        // Symbol hover on call site `compute_total` (line 1, col 7)
        let hover = srv.handle_message(
            r#"{"jsonrpc":"2.0","id":10,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///app.az"},"position":{"line":1,"character":7}}}"#,
        );
        assert!(
            hover[0].contains("fn compute_total(a: i64, b: i64) -> i64"),
            "unexpected hover: {}",
            hover[0]
        );

        // Go-to-definition from line 1 -> line 0
        let def = srv.handle_message(
            r#"{"jsonrpc":"2.0","id":11,"method":"textDocument/definition","params":{"textDocument":{"uri":"file:///app.az"},"position":{"line":1,"character":7}}}"#,
        );
        assert!(
            def[0].contains(r#""line":0"#),
            "expected definition at line 0, got: {}",
            def[0]
        );

        // Stdlib member completion after `json.` (line 2, col 5)
        let comp = srv.handle_message(
            r#"{"jsonrpc":"2.0","id":12,"method":"textDocument/completion","params":{"textDocument":{"uri":"file:///app.az"},"position":{"line":2,"character":5}}}"#,
        );
        assert!(comp[0].contains("parse") && comp[0].contains("stringify"));

        // Rename `compute_total` -> `sum_two`
        let rename = srv.handle_message(
            r#"{"jsonrpc":"2.0","id":13,"method":"textDocument/rename","params":{"textDocument":{"uri":"file:///app.az"},"position":{"line":1,"character":7},"newName":"sum_two"}}"#,
        );
        assert!(rename[0].contains("sum_two"));
        assert!(rename[0].contains(r#""line":0"#) && rename[0].contains(r#""line":1"#));

        // Document formatting on valid document
        let valid_open = r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///app.az"},"contentChanges":[{"text":"fn add(a:i64,b:i64)->i64=a+b\n"}]}}"#;
        srv.handle_message(valid_open);
        let fmt = srv.handle_message(
            r#"{"jsonrpc":"2.0","id":14,"method":"textDocument/formatting","params":{"textDocument":{"uri":"file:///app.az"}}}"#,
        );
        assert!(
            fmt[0].contains("fn add(a: i64, b: i64) -> i64 = a + b"),
            "unexpected fmt: {}",
            fmt[0]
        );
    }
}
