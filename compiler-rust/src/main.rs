#![allow(dead_code)]
mod ast;
mod borrow;
mod check;
mod codegen;
mod const_eval;
mod expand;
mod interp;
mod loader;
mod range;
mod sexpr;
mod tools;
mod ty;

use std::path::PathBuf;
use std::process::{exit, Command};

fn parse_sanitize_spec(spec: &str) -> Result<Option<String>, String> {
    let s = spec.trim();
    if s.is_empty() || matches!(s.to_ascii_lowercase().as_str(), "0" | "off" | "none" | "no" | "false") {
        return Ok(None);
    }
    let normalized = match s.to_ascii_lowercase().as_str() {
        "1" | "on" | "yes" | "true" | "asan" | "asan+ubsan" | "address+undefined" => "address,undefined".to_string(),
        "ubsan" => "undefined".to_string(),
        "tsan" | "thread" => "thread".to_string(),
        _ => {
            let mut parts: Vec<&str> = Vec::new();
            for raw in s.split(',') {
                let p = raw.trim().to_ascii_lowercase();
                if p.is_empty() {
                    continue;
                }
                let mapped = match p.as_str() {
                    "address" | "asan" => "address",
                    "undefined" | "ubsan" => "undefined",
                    "thread" | "tsan" => "thread",
                    "leak" => "leak",
                    other => {
                        return Err(format!(
                            "unknown sanitizer '{}' (expected address, undefined, or thread)",
                            other
                        ))
                    }
                };
                if !parts.contains(&mapped) {
                    parts.push(mapped);
                }
            }
            if parts.is_empty() {
                return Err("empty sanitizer specification".into());
            }
            if parts.contains(&"thread") && (parts.contains(&"address") || parts.contains(&"leak")) {
                return Err("thread sanitizer cannot be combined with address or leak sanitizers".into());
            }
            parts.join(",")
        }
    };
    Ok(Some(normalized))
}

fn sanitize_from_env() -> Result<Option<String>, String> {
    match std::env::var("CRIPS_SANITIZE") {
        Ok(v) => parse_sanitize_spec(&v),
        Err(_) => Ok(None),
    }
}

fn report_diagnostics(prog: &check::ProgramInfo) -> bool {
    let mut any = false;
    for d in &prog.diagnostics {
        eprintln!("{}", d.render());
        if d.level == ty::Level::Error {
            any = true;
        }
    }
    any
}

fn compile_program(entry: &str) -> Result<check::ProgramInfo, i32> {
    let mut prog = match loader::compile_entry(entry) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {}", e);
            return Err(1);
        }
    };
    if report_diagnostics(&prog) {
        return Err(1);
    }
    borrow::check(&mut prog);
    if report_diagnostics(&prog) {
        return Err(1);
    }
    const_eval::analyze(&mut prog);
    if report_diagnostics(&prog) {
        return Err(1);
    }
    Ok(prog)
}

fn native_build_with(
    entry: &str,
    out: &str,
    sanitize_override: Option<Option<String>>,
) -> Result<PathBuf, i32> {
    let sanitizer = match sanitize_override {
        Some(s) => s,
        None => match sanitize_from_env() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: invalid CRIPS_SANITIZE: {}", e);
                return Err(1);
            }
        },
    };
    let prog = compile_program(entry)?;
    let cg = codegen::Codegen::new(&prog);
    let c_src = match cg.generate_c() {
        Ok(c) => c,
        Err(errs) => {
            for e in errs {
                eprintln!("error: {}", e);
            }
            return Err(1);
        }
    };
    let build_dir = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".crips-build");
    if let Err(e) = std::fs::create_dir_all(&build_dir) {
        eprintln!("error: cannot create build directory: {}", e);
        return Err(1);
    }
    let stem = PathBuf::from(out)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "main".into());
    let c_path = build_dir.join(format!("{}.c", stem));
    if let Err(e) = std::fs::write(&c_path, &c_src) {
        eprintln!("error: cannot write {}: {}", c_path.display(), e);
        return Err(1);
    }
    let out_path = PathBuf::from(out);
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let mut base_args: Vec<String> = vec![
        "-std=gnu11".into(),
        "-O3".into(),
        "-march=native".into(),
        "-flto".into(),
        "-fuse-ld=lld".into(),
        "-s".into(),
        "-fno-stack-protector".into(),
        "-fno-asynchronous-unwind-tables".into(),
        "-fno-unwind-tables".into(),
        "-pthread".into(),
        "-w".into(),
    ];
    let mut sanitize_args: Vec<String> = Vec::new();
    if let Some(spec) = &sanitizer {
        // Keep symbols/unwind info when instrumenting so sanitizer reports are
        // actionable; keep LTO/lld so the normal link path is exercised too.
        base_args.retain(|a| {
            a != "-s" && a != "-fno-asynchronous-unwind-tables" && a != "-fno-unwind-tables"
        });
        sanitize_args.push(format!("-fsanitize={}", spec));
        sanitize_args.push("-fno-omit-frame-pointer".into());
        sanitize_args.push("-g".into());
        if spec.split(',').any(|s| s == "undefined") {
            sanitize_args.push("-fno-sanitize-recover=all".into());
        }
    }
    let try_link = |args: &[String], extra: &[String]| -> std::io::Result<std::process::ExitStatus> {
        Command::new("clang")
            .args(args)
            .args(extra)
            .arg("-o")
            .arg(&out_path)
            .arg(&c_path)
            .arg("-lm")
            .status()
    };
    let mut status = try_link(&base_args, &sanitize_args);
    if !matches!(&status, Ok(s) if s.success()) {
        // Portable fallback if the host CPU target is rejected.
        let fallback: Vec<String> =
            base_args.iter().filter(|a| a.as_str() != "-march=native").cloned().collect();
        status = try_link(&fallback, &sanitize_args);
    }
    match status {
        Ok(s) if s.success() => Ok(out_path),
        Ok(_) => {
            eprintln!("error: native compilation failed (see {})", c_path.display());
            Err(1)
        }
        Err(e) => {
            eprintln!("error: failed to run clang: {}", e);
            Err(1)
        }
    }
}

fn native_build(entry: &str, out: &str) -> Result<PathBuf, i32> {
    native_build_with(entry, out, None)
}

fn parse_sanitize_flag(arg: &str) -> Option<Result<Option<String>, String>> {
    if arg == "--sanitize" {
        return Some(Ok(Some("address,undefined".into())));
    }
    if let Some(spec) = arg.strip_prefix("--sanitize=") {
        return Some(parse_sanitize_spec(spec));
    }
    None
}

fn cmd_run(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("usage: crips run [--interp] [--sanitize[=SPEC]] <file.crips> [args...]");
        return 2;
    }
    let mut interp_mode = false;
    let mut sanitize_override: Option<Option<String>> = None;
    let mut file_idx = 0;
    while file_idx < args.len() {
        if args[file_idx] == "--interp" {
            interp_mode = true;
            file_idx += 1;
        } else if let Some(parsed) = parse_sanitize_flag(&args[file_idx]) {
            match parsed {
                Ok(s) => sanitize_override = Some(s),
                Err(e) => {
                    eprintln!("crips run: {}", e);
                    return 2;
                }
            }
            file_idx += 1;
        } else {
            break;
        }
    }
    if file_idx >= args.len() {
        eprintln!("usage: crips run [--interp] [--sanitize[=SPEC]] <file.crips> [args...]");
        return 2;
    }
    let entry = &args[file_idx];
    let run_args = args[file_idx + 1..].to_vec();
    if interp_mode {
        let prog = match compile_program(entry) {
            Ok(p) => p,
            Err(c) => return c,
        };
        let mut it = interp::Interp::new(&prog, run_args);
        return match it.run_main() {
            Ok(code) => code,
            Err(e) => {
                eprintln!("error: {}", e);
                1
            }
        };
    }
    let stem = PathBuf::from(entry)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "main".into());
    let build_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(".crips-build");
    let bin = build_dir.join(format!("{}.run", stem));
    let out = bin.to_string_lossy().to_string();
    let built = match native_build_with(entry, &out, sanitize_override) {
        Ok(p) => p,
        Err(c) => return c,
    };
    match Command::new(&built).args(&run_args).status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("error: cannot run {}: {}", built.display(), e);
            1
        }
    }
}

fn cmd_build(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("usage: crips build <file.crips> [-o output] [--sanitize[=SPEC]]");
        return 2;
    }
    let mut entry: Option<String> = None;
    let mut out: Option<PathBuf> = None;
    let mut sanitize_override: Option<Option<String>> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "-o" && i + 1 < args.len() {
            out = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else if let Some(parsed) = parse_sanitize_flag(&args[i]) {
            match parsed {
                Ok(s) => sanitize_override = Some(s),
                Err(e) => {
                    eprintln!("crips build: {}", e);
                    return 2;
                }
            }
            i += 1;
        } else if args[i].starts_with('-') {
            eprintln!("crips build: unknown option {}", args[i]);
            return 2;
        } else if entry.is_none() {
            entry = Some(args[i].clone());
            i += 1;
        } else {
            eprintln!("crips build: unexpected argument {}", args[i]);
            return 2;
        }
    }
    let entry = match entry {
        Some(e) => e,
        None => {
            eprintln!("usage: crips build <file.crips> [-o output] [--sanitize[=SPEC]]");
            return 2;
        }
    };
    let out = out.unwrap_or_else(|| {
        PathBuf::from(
            PathBuf::from(&entry)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "main".into()),
        )
    });
    match native_build_with(&entry, &out.to_string_lossy(), sanitize_override) {
        Ok(_) => 0,
        Err(c) => c,
    }
}

fn cmd_test(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("usage: crips test <file.crips>");
        return 2;
    }
    let file = PathBuf::from(&args[0]);
    let prog = match compile_program(&file.to_string_lossy()) {
        Ok(p) => p,
        Err(c) => return c,
    };
    let tests = prog.tests.clone();
    let mut passed = 0;
    let mut failed = 0;
    for t in &tests {
        let mut it = interp::Interp::new(&prog, vec![]);
        match it.run_test(t) {
            Ok(()) => {
                println!("test {} ... ok", t.name);
                passed += 1;
            }
            Err(e) => {
                println!("test {} ... FAILED: {}", t.name, e);
                failed += 1;
            }
        }
    }
    if tests.is_empty() {
        println!("no tests");
        return 0;
    }
    println!("{} passed; {} failed", passed, failed);
    if failed > 0 { 1 } else { 0 }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: crips <command> [args...]");
        eprintln!("commands: check, build, run, test, bench, profile, version");
        exit(2);
    }
    let code = match args[1].as_str() {
        "version" | "--version" => {
            println!("crips 0.1.0");
            0
        }
        "check" => {
            if args.len() < 3 {
                eprintln!("usage: crips check <file.crips>");
                exit(2);
            }
            match compile_program(&args[2]) {
                Ok(prog) => {
                    println!(
                        "ok: {} set(s), {} blueprint(s), {} cane(s), {} contract(s), {} impl(s), {} test(s)",
                        prog.sets.len(),
                        prog.blueprints.len(),
                        prog.canes.len(),
                        prog.contracts.len(),
                        prog.impls.len(),
                        prog.tests.len()
                    );
                    0
                }
                Err(c) => c,
            }
        }
        "build" => cmd_build(&args[2..]),
        "run" => cmd_run(&args[2..]),
        "test" => cmd_test(&args[2..]),
        "bench" => tools::cmd_bench(&args[2..], &native_build),
        "profile" => tools::cmd_profile(&args[2..], &native_build),
        other => {
            eprintln!("crips: command '{}' not implemented yet", other);
            2
        }
    };
    exit(code);
}
