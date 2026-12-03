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
    pub link_libs: Vec<String>,
    pub lib_dirs: Vec<PathBuf>,
    pub cc_override: Option<String>,
    pub native_cpu: bool,
}

impl BuildOptions {
    pub fn new(output_path: PathBuf) -> Self {
        Self {
            output_path,
            release: false,
            keep_c: false,
            link_libs: Vec::new(),
            lib_dirs: Vec::new(),
            cc_override: None,
            native_cpu: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BuildResult {
    pub binary_path: PathBuf,
    pub c_path: Option<PathBuf>,
    pub c_source: String,
    pub diagnostics: Vec<Diagnostic>,
}

enum DetectedCompiler {
    GccLike(String),
    Msvc {
        cl_exe: PathBuf,
        include_env: String,
        lib_env: String,
        path_prefix: PathBuf,
    },
}

fn command_works(bin: &str, arg: &str) -> bool {
    Command::new(bin)
        .arg(arg)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn sorted_subdirs_desc(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort_by(|a, b| {
        let an = a.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let bn = b.file_name().and_then(|s| s.to_str()).unwrap_or("");
        bn.cmp(an)
    });
    dirs
}

#[cfg(windows)]
fn discover_msvc() -> Option<DetectedCompiler> {
    // 1. Locate newest Visual Studio MSVC toolset (`cl.exe` Hostx64\x64)
    let mut found_msvc: Option<(PathBuf, PathBuf, PathBuf, PathBuf)> = None;
    let vs_roots = [
        Path::new(r"C:\Program Files\Microsoft Visual Studio"),
        Path::new(r"C:\Program Files (x86)\Microsoft Visual Studio"),
    ];
    let editions = ["Community", "Professional", "Enterprise", "BuildTools"];

    'vs_search: for root in vs_roots {
        if !root.is_dir() {
            continue;
        }
        for ver_dir in sorted_subdirs_desc(root) {
            for ed in editions {
                let msvc_root = ver_dir.join(ed).join("VC").join("Tools").join("MSVC");
                if !msvc_root.is_dir() {
                    continue;
                }
                for tool_ver in sorted_subdirs_desc(&msvc_root) {
                    let bin_dir = tool_ver.join("bin").join("Hostx64").join("x64");
                    let cl_exe = bin_dir.join("cl.exe");
                    let inc_dir = tool_ver.join("include");
                    let lib_dir = tool_ver.join("lib").join("x64");
                    if cl_exe.is_file() && inc_dir.is_dir() && lib_dir.is_dir() {
                        found_msvc = Some((cl_exe, bin_dir, inc_dir, lib_dir));
                        break 'vs_search;
                    }
                }
            }
        }
    }

    let (cl_exe, bin_dir, msvc_inc, msvc_lib) = found_msvc?;

    // 2. Locate newest Windows 10/11 SDK headers and libraries
    let kits_inc_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\Include");
    let kits_lib_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\Lib");
    let mut sdk_inc_dirs = Vec::new();
    for sdk_ver in sorted_subdirs_desc(kits_inc_root) {
        let ucrt = sdk_ver.join("ucrt");
        let um = sdk_ver.join("um");
        let shared = sdk_ver.join("shared");
        if ucrt.is_dir() && um.is_dir() && shared.is_dir() {
            sdk_inc_dirs.push(ucrt);
            sdk_inc_dirs.push(um);
            sdk_inc_dirs.push(shared);
            break;
        }
    }
    let mut sdk_lib_dirs = Vec::new();
    for sdk_ver in sorted_subdirs_desc(kits_lib_root) {
        let ucrt = sdk_ver.join("ucrt").join("x64");
        let um = sdk_ver.join("um").join("x64");
        if ucrt.is_dir() && um.is_dir() {
            sdk_lib_dirs.push(ucrt);
            sdk_lib_dirs.push(um);
            break;
        }
    }

    if sdk_inc_dirs.is_empty() || sdk_lib_dirs.is_empty() {
        return None;
    }

    let mut inc_all = vec![msvc_inc];
    inc_all.extend(sdk_inc_dirs);
    let mut lib_all = vec![msvc_lib];
    lib_all.extend(sdk_lib_dirs);

    let join_paths = |ps: &[PathBuf]| -> String {
        std::env::join_paths(ps)
            .map(|os| os.to_string_lossy().into_owned())
            .unwrap_or_else(|_| {
                ps.iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(";")
            })
    };

    Some(DetectedCompiler::Msvc {
        cl_exe,
        include_env: join_paths(&inc_all),
        lib_env: join_paths(&lib_all),
        path_prefix: bin_dir,
    })
}

fn detect_compiler(opts: &BuildOptions) -> Result<DetectedCompiler, String> {
    let explicit = opts
        .cc_override
        .clone()
        .or_else(|| std::env::var("ASTEZ_CC").ok().filter(|s| !s.trim().is_empty()));

    if let Some(cc) = explicit {
        let lower = cc.to_ascii_lowercase();
        if lower == "cl" || lower.ends_with("cl.exe") {
            #[cfg(windows)]
            {
                if let Some(msvc) = discover_msvc() {
                    return Ok(msvc);
                }
            }
            return Ok(DetectedCompiler::GccLike(cc));
        }
        return Ok(DetectedCompiler::GccLike(cc));
    }

    if command_works("gcc", "--version") {
        return Ok(DetectedCompiler::GccLike("gcc".into()));
    }
    if command_works("clang", "--version") {
        return Ok(DetectedCompiler::GccLike("clang".into()));
    }

    #[cfg(windows)]
    {
        if let Some(msvc) = discover_msvc() {
            return Ok(msvc);
        }
    }

    Err("no C11 compiler found (`gcc`, `clang`, or MSVC `cl.exe`). Install MinGW/GCC, Clang, or Visual Studio C++ build tools, or set `ASTEZ_CC`.".into())
}

/// Compiles an Astez [`Program`] all the way to a standalone native binary via C11 + GCC/Clang/MSVC.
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

    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let c_path = if opts.keep_c {
        opts.output_path.with_extension("c")
    } else {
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

    let compiler = detect_compiler(opts)?;
    let mut obj_path_to_cleanup: Option<PathBuf> = None;

    let output = match &compiler {
        DetectedCompiler::GccLike(cc) => {
            let opt_flag = if opts.release { "-O3" } else { "-O1" };
            let mut cmd = Command::new(cc);
            cmd.arg("-std=c11").arg(opt_flag);
            if opts.native_cpu {
                cmd.arg("-march=native");
            }
            cmd.arg(&c_path).arg("-o").arg(&opts.output_path);
            for dir in &opts.lib_dirs {
                cmd.arg(format!("-L{}", dir.display()));
            }
            for lib in &opts.link_libs {
                cmd.arg(format!("-l{}", lib));
            }
            if cfg!(not(windows)) {
                cmd.arg("-lm").arg("-lpthread");
            }
            cmd.output().map_err(|e| {
                format!("failed to invoke `{}` for native AOT build: {}", cc, e)
            })?
        }
        DetectedCompiler::Msvc {
            cl_exe,
            include_env,
            lib_env,
            path_prefix,
        } => {
            let obj_path = std::env::temp_dir().join(format!(
                "astez_aot_{}_{}.obj",
                std::process::id(),
                seq
            ));
            obj_path_to_cleanup = Some(obj_path.clone());

            let opt_flag = if opts.release { "/O2" } else { "/Od" };
            let mut cmd = Command::new(cl_exe);
            cmd.arg("/nologo")
                .arg("/std:c11")
                .arg("/utf-8")
                .arg(opt_flag);
            if opts.native_cpu {
                cmd.arg("/arch:AVX2");
            }
            cmd.arg(format!("/Fo:{}", obj_path.display()))
                .arg(format!("/Fe:{}", opts.output_path.display()))
                .arg(&c_path);

            if !opts.lib_dirs.is_empty() || !opts.link_libs.is_empty() {
                cmd.arg("/link");
                for dir in &opts.lib_dirs {
                    cmd.arg(format!("/LIBPATH:{}", dir.display()));
                }
                for lib in &opts.link_libs {
                    if lib.to_ascii_lowercase().ends_with(".lib") {
                        cmd.arg(lib);
                    } else {
                        cmd.arg(format!("{}.lib", lib));
                    }
                }
            }

            let existing_path = std::env::var_os("PATH").unwrap_or_default();
            let mut new_path = path_prefix.as_os_str().to_os_string();
            new_path.push(";");
            new_path.push(existing_path);

            cmd.env("INCLUDE", include_env)
                .env("LIB", lib_env)
                .env("PATH", new_path);

            cmd.output().map_err(|e| {
                format!(
                    "failed to invoke MSVC `{}` for native AOT build: {}",
                    cl_exe.display(),
                    e
                )
            })?
        }
    };

    if !opts.keep_c {
        let _ = fs::remove_file(&c_path);
    }
    if let Some(obj) = obj_path_to_cleanup {
        let _ = fs::remove_file(obj);
    }

    if !output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "native C compiler failed:\n{}{}",
            stdout, stderr
        ));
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
