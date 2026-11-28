use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use astez_ast::Program;
use astez_diagnostics::Diagnostic;

use crate::emit::emit_c;

static TEMP_SEQ: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone)]
pub struct BuildOptions {
    pub output_path: PathBuf,
    pub release: bool,
    pub keep_c: bool,
}

#[derive(Debug, Clone)]
pub struct BuildResult {
    pub binary_path: PathBuf,
    pub c_path: Option<PathBuf>,
    pub c_source: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// Compiles an Astez [`Program`] all the way to a standalone native binary via C11 + GCC.
pub fn build_native(program: &Program, opts: &BuildOptions) -> Result<BuildResult, String> {
    let emitted = emit_c(program);
    if !emitted.diagnostics.is_empty() {
        return Ok(BuildResult {
            binary_path: opts.output_path.clone(),
            c_path: None,
            c_source: emitted.c_source,
            diagnostics: emitted.diagnostics,
        });
    }

    let c_path = if opts.keep_c {
        opts.output_path.with_extension("c")
    } else {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "astez_aot_{}_{}.c",
            std::process::id(),
            seq
        ))
    };

    if let Some(parent) = opts.output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create output directory: {}", e))?;
        }
    }

    fs::write(&c_path, &emitted.c_source)
        .map_err(|e| format!("failed to write C intermediate `{}`: {}", c_path.display(), e))?;

    let opt_flag = if opts.release { "-O3" } else { "-O1" };
    let mut cmd = Command::new("gcc");
    cmd.arg("-std=c11")
        .arg(opt_flag)
        .arg(&c_path)
        .arg("-o")
        .arg(&opts.output_path);

    if cfg!(not(windows)) {
        cmd.arg("-lm").arg("-lpthread");
    }

    let output = cmd.output().map_err(|e| {
        format!(
            "failed to invoke `gcc` for native AOT build (is MinGW/GCC on PATH?): {}",
            e
        )
    })?;

    if !opts.keep_c {
        let _ = fs::remove_file(&c_path);
    }

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("native C compiler (`gcc`) failed:\n{}", stderr));
    }

    Ok(BuildResult {
        binary_path: opts.output_path.clone(),
        c_path: if opts.keep_c { Some(c_path) } else { None },
        c_source: emitted.c_source,
        diagnostics: Vec::new(),
    })
}

pub fn default_output_path(source_path: &Path) -> PathBuf {
    let stem = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("astez_out");
    let ext = if cfg!(windows) { "exe" } else { "" };
    let mut out = PathBuf::from(stem);
    if !ext.is_empty() {
        out.set_extension(ext);
    }
    out
}
