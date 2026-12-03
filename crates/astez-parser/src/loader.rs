use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use astez_ast::*;
use astez_diagnostics::{Diagnostic, FileId, SourceMap, Span};

use crate::parse_source;

#[derive(Debug, Clone)]
pub struct LoadOutput {
    pub program: Program,
    pub diagnostics: Vec<Diagnostic>,
    pub loaded_files: Vec<PathBuf>,
}

/// Recursively loads `entry_path` and all `import` / `from ... import` dependencies into a
/// single linked [`Program`] ready for type-checking, bytecode VM, and Native AOT compilation.
pub fn load_project(entry_path: &Path, sources: &mut SourceMap) -> LoadOutput {
    let canonical = fs::canonicalize(entry_path).unwrap_or_else(|_| entry_path.to_path_buf());
    let start_dir = canonical
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let project_root = find_project_root(&start_dir);
    let project_src = project_root
        .as_ref()
        .map(|r| r.join("src"))
        .filter(|p| p.is_dir());
    let dep_paths = project_root
        .as_deref()
        .map(parse_manifest_deps)
        .unwrap_or_default();
    let lib_search_dirs = collect_lib_search_dirs(&start_dir);

    let mut loader = ModuleLoader {
        sources,
        diagnostics: Vec::new(),
        loaded_files: Vec::new(),
        in_progress: HashSet::new(),
        cached_modules: HashMap::new(),
        project_root,
        project_src,
        dep_paths,
        lib_search_dirs,
    };
    let program = loader.load_entry(entry_path);
    LoadOutput {
        program,
        diagnostics: loader.diagnostics,
        loaded_files: loader.loaded_files,
    }
}

/// Walks parent directories looking for an `az.toml` manifest to identify the project root.
fn find_project_root(start_dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(start_dir);
    while let Some(dir) = cur {
        if dir.join("az.toml").is_file() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

#[derive(Debug, Clone)]
struct ModuleExports {
    /// Map of original top-level symbol name -> `(mangled_name, is_pub)`.
    symbols: HashMap<String, (String, bool)>,
    /// Whether this module uses explicit `pub` modifiers (if true, non-pub items are private).
    has_explicit_pub: bool,
    /// Already-emitted statements belonging to this module (only emitted once globally).
    emitted: bool,
    /// Mangled statements of the module.
    stmts: Vec<Stmt>,
}

struct ModuleLoader<'a> {
    sources: &'a mut SourceMap,
    diagnostics: Vec<Diagnostic>,
    loaded_files: Vec<PathBuf>,
    in_progress: HashSet<PathBuf>,
    cached_modules: HashMap<PathBuf, ModuleExports>,
    project_root: Option<PathBuf>,
    project_src: Option<PathBuf>,
    dep_paths: HashMap<String, PathBuf>,
    lib_search_dirs: Vec<PathBuf>,
}

impl<'a> ModuleLoader<'a> {
    fn load_entry(&mut self, entry_path: &Path) -> Program {
        let canonical = fs::canonicalize(entry_path).unwrap_or_else(|_| entry_path.to_path_buf());
        let Ok(src) = fs::read_to_string(&canonical) else {
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "could not read source file `{}`",
                    entry_path.display()
                ))
                .with_code("E0150"),
            );
            return Program {
                items: Vec::new(),
                span: Span::dummy(),
            };
        };

        let fid = self
            .sources
            .add_file(entry_path.to_string_lossy().into_owned(), src.clone());
        self.loaded_files.push(canonical.clone());
        let parsed = parse_source(&src, fid);
        self.diagnostics.extend(parsed.diagnostics);
        if !self.diagnostics.is_empty() {
            return parsed.program;
        }

        let base_dir = canonical
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        self.in_progress.insert(canonical.clone());

        let mut merged_items = Vec::new();
        let mut ns_rewrites: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut direct_rewrites: HashMap<String, String> = HashMap::new();

        for stmt in parsed.program.items {
            match &stmt.kind {
                StmtKind::Import { path, items, alias } => {
                    self.process_import(
                        &base_dir,
                        path,
                        items,
                        alias,
                        stmt.span,
                        &mut merged_items,
                        &mut ns_rewrites,
                        &mut direct_rewrites,
                    );
                }
                _ => {
                    let mut rewritten = stmt;
                    rewrite_stmt(&mut rewritten, &ns_rewrites, &direct_rewrites);
                    merged_items.push(rewritten);
                }
            }
        }

        self.in_progress.remove(&canonical);
        Program {
            items: merged_items,
            span: parsed.program.span,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn process_import(
        &mut self,
        base_dir: &Path,
        path: &[Ident],
        items: &Option<Vec<ImportItem>>,
        alias: &Option<Ident>,
        import_span: Span,
        out_stmts: &mut Vec<Stmt>,
        ns_rewrites: &mut HashMap<String, HashMap<String, String>>,
        direct_rewrites: &mut HashMap<String, String>,
    ) {
        let Some(mod_file) = resolve_module_file(
            base_dir,
            self.project_src.as_deref(),
            self.project_root.as_deref(),
            &self.dep_paths,
            &self.lib_search_dirs,
            path,
        ) else {
            let mod_name = path
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join(".");
            self.diagnostics.push(
                Diagnostic::error(format!("module `{}` not found", mod_name))
                    .with_code("E0150")
                    .with_label(
                        import_span,
                        format!(
                            "could not find `{}.az` relative to `{}`",
                            mod_name.replace('.', "/"),
                            base_dir.display()
                        ),
                    ),
            );
            return;
        };

        let canonical = fs::canonicalize(&mod_file).unwrap_or(mod_file);
        if self.in_progress.contains(&canonical) {
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "circular import detected involving `{}`",
                    canonical.display()
                ))
                .with_code("E0152")
                .with_label(import_span, "cyclic module import"),
            );
            return;
        }

        if !self.cached_modules.contains_key(&canonical) {
            self.load_sub_module(&canonical, path, out_stmts);
        }

        // Emit module definitions once into the merged program
        let (symbols, has_explicit_pub) = {
            let Some(exported) = self.cached_modules.get_mut(&canonical) else {
                return;
            };
            if !exported.emitted {
                exported.emitted = true;
                out_stmts.extend(exported.stmts.clone());
            }
            (exported.symbols.clone(), exported.has_explicit_pub)
        };

        if let Some(import_items) = items {
            // `from mod import a, b as c`
            for item in import_items {
                if let Some((mangled, is_pub)) = symbols.get(&item.name.name) {
                    if has_explicit_pub && !is_pub {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "symbol `{}` is private (mark it `pub` to export)",
                                item.name.name
                            ))
                            .with_code("E0151")
                            .with_label(item.span, "private symbol"),
                        );
                        continue;
                    }
                    let local_name = item
                        .alias
                        .as_ref()
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| item.name.name.clone());
                    direct_rewrites.insert(local_name, mangled.clone());
                } else {
                    self.diagnostics.push(
                        Diagnostic::error(format!(
                            "symbol `{}` not found in module",
                            item.name.name
                        ))
                        .with_code("E0153")
                        .with_label(item.span, "not exported by module"),
                    );
                }
            }
        } else {
            // `import utils.math` or `import utils.math as m`
            let ns_name = alias
                .as_ref()
                .map(|a| a.name.clone())
                .unwrap_or_else(|| path.last().unwrap().name.clone());
            let mut visible = HashMap::new();
            for (orig, (mangled, is_pub)) in &symbols {
                if !has_explicit_pub || *is_pub {
                    visible.insert(orig.clone(), mangled.clone());
                }
            }
            ns_rewrites.insert(ns_name, visible);
        }
    }

    fn load_sub_module(&mut self, canonical: &PathBuf, path: &[Ident], out_stmts: &mut Vec<Stmt>) {
        let Ok(src) = fs::read_to_string(canonical) else {
            self.diagnostics.push(
                Diagnostic::error(format!("could not read module `{}`", canonical.display()))
                    .with_code("E0150"),
            );
            return;
        };
        let fid: FileId = self
            .sources
            .add_file(canonical.to_string_lossy().into_owned(), src.clone());
        self.loaded_files.push(canonical.clone());
        let parsed = parse_source(&src, fid);
        self.diagnostics.extend(parsed.diagnostics);
        if !self.diagnostics.is_empty() {
            return;
        }

        self.in_progress.insert(canonical.clone());
        let sub_dir = canonical
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();

        let prefix = format!(
            "__mod_{}__",
            path.iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join("_")
        );

        let mut ns_rewrites: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut direct_rewrites: HashMap<String, String> = HashMap::new();
        let mut symbols: HashMap<String, (String, bool)> = HashMap::new();
        let mut has_explicit_pub = false;

        // First collect all top-level definitions in this sub-module
        for stmt in &parsed.program.items {
            match &stmt.kind {
                StmtKind::FnDecl { name, is_pub, .. }
                | StmtKind::TypeDecl { name, is_pub, .. }
                | StmtKind::EnumDecl { name, is_pub, .. }
                | StmtKind::TraitDecl { name, is_pub, .. } => {
                    if *is_pub {
                        has_explicit_pub = true;
                    }
                    let mangled = format!("{}{}", prefix, name.name);
                    symbols.insert(name.name.clone(), (mangled.clone(), *is_pub));
                    direct_rewrites.insert(name.name.clone(), mangled);
                }
                StmtKind::VarDecl { pattern, .. } => {
                    if let PatternKind::Ident(id) = &pattern.kind {
                        let mangled = format!("{}{}", prefix, id.name);
                        symbols.insert(id.name.clone(), (mangled.clone(), true));
                        direct_rewrites.insert(id.name.clone(), mangled);
                    }
                }
                _ => {}
            }
        }

        let mut mod_stmts = Vec::new();
        for stmt in parsed.program.items {
            match &stmt.kind {
                StmtKind::Import {
                    path: sub_path,
                    items,
                    alias,
                } => {
                    self.process_import(
                        &sub_dir,
                        sub_path,
                        items,
                        alias,
                        stmt.span,
                        out_stmts,
                        &mut ns_rewrites,
                        &mut direct_rewrites,
                    );
                }
                _ => {
                    let mut rewritten = stmt;
                    mangle_top_decl(&mut rewritten, &prefix);
                    rewrite_stmt(&mut rewritten, &ns_rewrites, &direct_rewrites);
                    mod_stmts.push(rewritten);
                }
            }
        }

        self.in_progress.remove(canonical);
        self.cached_modules.insert(
            canonical.clone(),
            ModuleExports {
                symbols,
                has_explicit_pub,
                emitted: false,
                stmts: mod_stmts,
            },
        );
    }
}

/// Parses `[dependencies]` from `<project_root>/az.toml` (`name = "path"` or `name = { path = "..." }`).
fn parse_manifest_deps(project_root: &Path) -> HashMap<String, PathBuf> {
    let mut deps = HashMap::new();
    let Ok(raw) = fs::read_to_string(project_root.join("az.toml")) else {
        return deps;
    };
    let text = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
    let mut in_deps = false;
    for line in text.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_deps = trimmed == "[dependencies]";
            continue;
        }
        if !in_deps {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let name = k.trim().trim_matches('"').trim_matches('\'');
            let raw_val = v.trim();
            let dep_path = if raw_val.starts_with('{') && raw_val.ends_with('}') {
                let inner = &raw_val[1..raw_val.len() - 1];
                let mut found = None;
                for part in inner.split(',') {
                    if let Some((pk, pv)) = part.split_once('=') {
                        if pk.trim() == "path" {
                            found = Some(pv.trim().trim_matches('"').trim_matches('\''));
                        }
                    }
                }
                found
            } else {
                Some(raw_val.trim_matches('"').trim_matches('\''))
            };
            if let Some(p) = dep_path {
                if !name.is_empty() && !p.is_empty() {
                    let pbuf = PathBuf::from(p);
                    let resolved = if pbuf.is_absolute() {
                        pbuf
                    } else {
                        project_root.join(pbuf)
                    };
                    deps.insert(name.to_string(), resolved);
                }
            }
        }
    }
    deps
}

/// Collects library search directories (`libs/` in ancestors, `ASTEZ_LIB_PATH`, and next to `vyloz`).
fn collect_lib_search_dirs(start_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if p.is_dir() && !dirs.contains(&p) {
            dirs.push(p);
        }
    };

    let mut cur = Some(start_dir);
    while let Some(d) = cur {
        push_unique(d.join("libs"));
        cur = d.parent();
    }

    if let Some(env_paths) = std::env::var_os("ASTEZ_LIB_PATH") {
        for p in std::env::split_paths(&env_paths) {
            push_unique(p);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            push_unique(exe_dir.join("libs"));
            if let Some(p1) = exe_dir.parent() {
                push_unique(p1.join("libs"));
                if let Some(p2) = p1.parent() {
                    push_unique(p2.join("libs"));
                }
            }
        }
    }

    dirs
}

fn try_resolve_package_dir(pkg_dir: &Path, pkg_name: &str, sub_path: &[Ident]) -> Option<PathBuf> {
    if !pkg_dir.is_dir() {
        return None;
    }
    if sub_path.is_empty() {
        for candidate in [
            pkg_dir.join("src").join("mod.az"),
            pkg_dir.join("mod.az"),
            pkg_dir.join("src").join(format!("{}.az", pkg_name)),
            pkg_dir.join(format!("{}.az", pkg_name)),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        return None;
    }
    if let Some(found) = try_resolve_in_dir(&pkg_dir.join("src"), sub_path) {
        return Some(found);
    }
    try_resolve_in_dir(pkg_dir, sub_path)
}

fn try_resolve_in_dir(dir: &Path, path: &[Ident]) -> Option<PathBuf> {
    let mut rel = dir.to_path_buf();
    for part in path {
        rel.push(&part.name);
    }
    let as_file = rel.with_extension("az");
    if as_file.is_file() {
        return Some(as_file);
    }
    let as_dir_mod = rel.join("mod.az");
    if as_dir_mod.is_file() {
        return Some(as_dir_mod);
    }
    None
}

fn resolve_module_file(
    base_dir: &Path,
    project_src: Option<&Path>,
    project_root: Option<&Path>,
    dep_paths: &HashMap<String, PathBuf>,
    lib_search_dirs: &[PathBuf],
    path: &[Ident],
) -> Option<PathBuf> {
    if let Some(found) = try_resolve_in_dir(base_dir, path) {
        return Some(found);
    }
    if let Some(src_dir) = project_src {
        if let Some(found) = try_resolve_in_dir(src_dir, path) {
            return Some(found);
        }
    }
    if let Some(root_dir) = project_root {
        if let Some(found) = try_resolve_in_dir(root_dir, path) {
            return Some(found);
        }
    }
    if let Some(first) = path.first() {
        if let Some(dep_dir) = dep_paths.get(&first.name) {
            if let Some(found) = try_resolve_package_dir(dep_dir, &first.name, &path[1..]) {
                return Some(found);
            }
        }
        for libs_dir in lib_search_dirs {
            let pkg_dir = libs_dir.join(&first.name);
            if let Some(found) = try_resolve_package_dir(&pkg_dir, &first.name, &path[1..]) {
                return Some(found);
            }
            if let Some(found) = try_resolve_in_dir(libs_dir, path) {
                return Some(found);
            }
        }
    }
    None
}

fn mangle_top_decl(stmt: &mut Stmt, prefix: &str) {
    match &mut stmt.kind {
        StmtKind::FnDecl { name, .. }
        | StmtKind::TypeDecl { name, .. }
        | StmtKind::EnumDecl { name, .. }
        | StmtKind::TraitDecl { name, .. } => {
            name.name = format!("{}{}", prefix, name.name);
        }
        StmtKind::VarDecl { pattern, .. } => {
            if let PatternKind::Ident(id) = &mut pattern.kind {
                id.name = format!("{}{}", prefix, id.name);
            }
        }
        _ => {}
    }
}

fn rewrite_type(
    ty: &mut TypeExpr,
    ns: &HashMap<String, HashMap<String, String>>,
    direct: &HashMap<String, String>,
) {
    match &mut ty.kind {
        TypeKind::Named { name, generics } => {
            if let Some(mangled) = direct.get(&name.name) {
                name.name = mangled.clone();
            }
            for g in generics {
                rewrite_type(g, ns, direct);
            }
        }
        TypeKind::Slice(inner) | TypeKind::Optional(inner) => rewrite_type(inner, ns, direct),
        TypeKind::Result { ok, err } => {
            rewrite_type(ok, ns, direct);
            rewrite_type(err, ns, direct);
        }
        TypeKind::Tuple(items) => {
            for t in items {
                rewrite_type(t, ns, direct);
            }
        }
        TypeKind::Fn { params, ret } => {
            for p in params {
                rewrite_type(p, ns, direct);
            }
            rewrite_type(ret, ns, direct);
        }
    }
}

fn rewrite_block(
    blk: &mut Block,
    ns: &HashMap<String, HashMap<String, String>>,
    direct: &HashMap<String, String>,
) {
    for s in &mut blk.stmts {
        rewrite_stmt(s, ns, direct);
    }
}

fn rewrite_stmt(
    stmt: &mut Stmt,
    ns: &HashMap<String, HashMap<String, String>>,
    direct: &HashMap<String, String>,
) {
    match &mut stmt.kind {
        StmtKind::VarDecl { ty, value, .. } => {
            if let Some(t) = ty {
                rewrite_type(t, ns, direct);
            }
            rewrite_expr(value, ns, direct);
        }
        StmtKind::FnDecl {
            params,
            return_ty,
            body,
            ..
        } => {
            for p in params {
                if let Some(t) = &mut p.ty {
                    rewrite_type(t, ns, direct);
                }
                if let Some(d) = &mut p.default {
                    rewrite_expr(d, ns, direct);
                }
            }
            if let Some(rt) = return_ty {
                rewrite_type(rt, ns, direct);
            }
            match body {
                FnBody::Block(b) => rewrite_block(b, ns, direct),
                FnBody::Expr(e) => rewrite_expr(e, ns, direct),
            }
        }
        StmtKind::TypeDecl { fields, .. } => {
            for f in fields {
                rewrite_type(&mut f.ty, ns, direct);
                if let Some(d) = &mut f.default {
                    rewrite_expr(d, ns, direct);
                }
            }
        }
        StmtKind::EnumDecl { variants, .. } => {
            for v in variants {
                for ft in &mut v.fields {
                    rewrite_type(ft, ns, direct);
                }
            }
        }
        StmtKind::OnDecl {
            trait_ty,
            target,
            methods,
        } => {
            if let Some(tt) = trait_ty {
                rewrite_type(tt, ns, direct);
            }
            rewrite_type(target, ns, direct);
            for m in methods {
                rewrite_stmt(m, ns, direct);
            }
        }
        StmtKind::If {
            condition,
            then_block,
            elif_branches,
            else_block,
        } => {
            rewrite_expr(condition, ns, direct);
            rewrite_block(then_block, ns, direct);
            for (c, b) in elif_branches {
                rewrite_expr(c, ns, direct);
                rewrite_block(b, ns, direct);
            }
            if let Some(eb) = else_block {
                rewrite_block(eb, ns, direct);
            }
        }
        StmtKind::While { condition, body } => {
            rewrite_expr(condition, ns, direct);
            rewrite_block(body, ns, direct);
        }
        StmtKind::For { iter, body, .. } => {
            rewrite_expr(iter, ns, direct);
            rewrite_block(body, ns, direct);
        }
        StmtKind::Match { subject, arms } => {
            rewrite_expr(subject, ns, direct);
            for arm in arms {
                rewrite_pattern(&mut arm.pattern, ns, direct);
                if let Some(g) = &mut arm.guard {
                    rewrite_expr(g, ns, direct);
                }
                match &mut arm.body {
                    MatchArmBody::Expr(e) => rewrite_expr(e, ns, direct),
                    MatchArmBody::Block(b) => rewrite_block(b, ns, direct),
                }
            }
        }
        StmtKind::With { expr, body, .. } => {
            rewrite_expr(expr, ns, direct);
            rewrite_block(body, ns, direct);
        }
        StmtKind::Return(Some(e)) | StmtKind::Break(Some(e)) | StmtKind::ExprStmt(e) => {
            rewrite_expr(e, ns, direct);
        }
        StmtKind::Assign { target, value, .. } => {
            rewrite_expr(target, ns, direct);
            rewrite_expr(value, ns, direct);
        }
        _ => {}
    }
}

fn rewrite_pattern(
    pat: &mut Pattern,
    ns: &HashMap<String, HashMap<String, String>>,
    direct: &HashMap<String, String>,
) {
    match &mut pat.kind {
        PatternKind::Variant { path, fields } => {
            if path.len() >= 2 {
                if let Some(mod_map) = ns.get(&path[0].name) {
                    if let Some(mangled) = mod_map.get(&path[1].name) {
                        path[1].name = mangled.clone();
                        path.remove(0);
                    }
                }
            } else if let Some(first) = path.first_mut() {
                if let Some(mangled) = direct.get(&first.name) {
                    first.name = mangled.clone();
                }
            }
            for f in fields {
                rewrite_pattern(f, ns, direct);
            }
        }
        PatternKind::Or(alts) | PatternKind::Tuple(alts) => {
            for a in alts {
                rewrite_pattern(a, ns, direct);
            }
        }
        _ => {}
    }
}

fn rewrite_expr(
    expr: &mut Expr,
    ns: &HashMap<String, HashMap<String, String>>,
    direct: &HashMap<String, String>,
) {
    // Rewrite `mod_alias.symbol` -> `Ident(__mod_...__symbol)`
    if let ExprKind::Field { object, field } = &expr.kind {
        if let ExprKind::Ident(obj_id) = &object.kind {
            if let Some(mod_map) = ns.get(&obj_id.name) {
                if let Some(mangled) = mod_map.get(&field.name) {
                    expr.kind = ExprKind::Ident(Ident::new(mangled.clone(), expr.span));
                    return;
                }
            }
        }
    }

    match &mut expr.kind {
        ExprKind::Ident(id) => {
            if let Some(mangled) = direct.get(&id.name) {
                id.name = mangled.clone();
            }
        }
        ExprKind::InterpString(parts) => {
            for p in parts {
                if let StringPart::Expr(e) = p {
                    rewrite_expr(e, ns, direct);
                }
            }
        }
        ExprKind::Unary { operand, .. } | ExprKind::Try(operand) => {
            rewrite_expr(operand, ns, direct);
        }
        ExprKind::Binary { left, right, .. } => {
            rewrite_expr(left, ns, direct);
            rewrite_expr(right, ns, direct);
        }
        ExprKind::Range { start, end, .. } => {
            if let Some(s) = start {
                rewrite_expr(s, ns, direct);
            }
            if let Some(e) = end {
                rewrite_expr(e, ns, direct);
            }
        }
        ExprKind::Call { callee, args } => {
            rewrite_expr(callee, ns, direct);
            for a in args {
                rewrite_expr(&mut a.value, ns, direct);
            }
        }
        ExprKind::Field { object, .. } | ExprKind::OptionalField { object, .. } => {
            rewrite_expr(object, ns, direct);
        }
        ExprKind::Index { object, index } => {
            rewrite_expr(object, ns, direct);
            rewrite_expr(index, ns, direct);
        }
        ExprKind::List(items) | ExprKind::Tuple(items) => {
            for it in items {
                rewrite_expr(it, ns, direct);
            }
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                rewrite_expr(k, ns, direct);
                rewrite_expr(v, ns, direct);
            }
        }
        ExprKind::Lambda { body, .. } => match body {
            LambdaBody::Expr(e) => rewrite_expr(e, ns, direct),
            LambdaBody::Block(b) => rewrite_block(b, ns, direct),
        },
        ExprKind::Block(b) | ExprKind::Unsafe(b) => rewrite_block(b, ns, direct),
        ExprKind::If {
            condition,
            then_block,
            elif_branches,
            else_block,
        } => {
            rewrite_expr(condition, ns, direct);
            rewrite_block(then_block, ns, direct);
            for (c, b) in elif_branches {
                rewrite_expr(c, ns, direct);
                rewrite_block(b, ns, direct);
            }
            if let Some(eb) = else_block {
                rewrite_block(eb, ns, direct);
            }
        }
        _ => {}
    }
}
