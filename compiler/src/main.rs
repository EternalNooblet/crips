#![allow(dead_code)]
mod ast;
mod borrow;
mod check;
mod codegen;
mod expand;
mod fmt;
mod interp;
mod loader;
mod lsp;
mod range;
mod sexpr;
mod tools;
mod ty;

use std::path::PathBuf;
use std::process::{exit, Command};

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
    let actual = match tools::resolve_entry(entry) {
        Ok((p, _, _)) => p,
        Err(e) => {
            eprintln!("error: {}", e);
            return Err(1);
        }
    };
    let mut prog = match loader::compile_entry(&actual.to_string_lossy()) {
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
    Ok(prog)
}

fn native_build(entry: &str, out: &str) -> Result<PathBuf, i32> {
    let (actual_entry, pkg_dir, manifest) = match tools::resolve_entry(entry) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {}", e);
            return Err(1);
        }
    };
    let entry_str = actual_entry.to_string_lossy().to_string();
    let prog = compile_program(&entry_str)?;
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
    let sanitize = std::env::var("CRIPS_SANITIZE").map(|v| v == "1").unwrap_or(false);
    let base_args: Vec<String> = if sanitize {
        vec![
            "-std=gnu11".into(),
            "-O1".into(),
            "-g".into(),
            "-fsanitize=address,undefined".into(),
            "-fno-omit-frame-pointer".into(),
            "-fno-sanitize-recover=all".into(),
            "-pthread".into(),
            "-w".into(),
        ]
    } else {
        vec![
            "-std=gnu11".into(),
            "-O3".into(),
            "-march=native".into(),
            "-flto".into(),
            "-fuse-ld=lld".into(),
            "-s".into(),
            "-fno-asynchronous-unwind-tables".into(),
            "-fno-unwind-tables".into(),
            "-pthread".into(),
            "-w".into(),
        ]
    };
    let use_native = base_args.iter().any(|a| a == "-march=native");
    let try_link = |extra: &[String]| -> std::io::Result<std::process::ExitStatus> {
        Command::new("clang")
            .args(&base_args)
            .args(extra)
            .arg("-o")
            .arg(&out_path)
            .arg(&c_path)
            .arg("-lm")
            .status()
    };
    let mut status = try_link(&[]);
    if !matches!(&status, Ok(s) if s.success()) && use_native {
        // Portable fallback if the host CPU target is rejected.
        let fallback: Vec<String> = base_args.iter().filter(|a| a.as_str() != "-march=native").cloned().collect();
        status = Command::new("clang")
            .args(&fallback)
            .arg("-o")
            .arg(&out_path)
            .arg(&c_path)
            .arg("-lm")
            .status();
    }
    match status {
        Ok(s) if s.success() => {
            if let (Some(dir), Some(m)) = (&pkg_dir, &manifest) {
                if let Err(e) = tools::write_lockfile(&actual_entry, dir, m) {
                    eprintln!("warning: could not write crips.lock: {}", e);
                }
            }
            Ok(out_path)
        }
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

fn cmd_run(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("usage: crips run [--interp] <file.crips> [args...]");
        return 2;
    }
    let mut interp_mode = false;
    let mut file_idx = 0;
    if args[0] == "--interp" {
        interp_mode = true;
        file_idx = 1;
    }
    if file_idx >= args.len() {
        eprintln!("usage: crips run [--interp] <file.crips> [args...]");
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
    let built = match native_build(entry, &out) {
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
        eprintln!("usage: crips build <file.crips> [-o output]");
        return 2;
    }
    let entry = &args[0];
    let mut out = PathBuf::from(
        PathBuf::from(entry)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "main".into()),
    );
    let mut i = 1;
    while i < args.len() {
        if args[i] == "-o" && i + 1 < args.len() {
            out = PathBuf::from(&args[i + 1]);
            i += 2;
        } else {
            eprintln!("crips build: unknown option {}", args[i]);
            return 2;
        }
    }
    match native_build(entry, &out.to_string_lossy()) {
        Ok(_) => 0,
        Err(c) => c,
    }
}

fn collect_crips_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                collect_crips_files(&p, out);
            } else if p.extension().map(|e| e == "crips").unwrap_or(false) {
                out.push(p);
            }
        }
    }
}

fn cmd_test(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("usage: crips test <file.crips|package-dir>");
        return 2;
    }
    let arg = &args[0];
    let p = PathBuf::from(arg);
    let mut files: Vec<PathBuf> = Vec::new();
    if p.is_dir() {
        let actual = match tools::resolve_entry(arg) {
            Ok((e, _, _)) => e,
            Err(e) => {
                eprintln!("error: {}", e);
                return 1;
            }
        };
        files.push(actual);
        if p.join("tests").is_dir() {
            collect_crips_files(&p.join("tests"), &mut files);
        }
    } else {
        files.push(p);
    }
    let mut passed = 0;
    let mut failed = 0;
    let mut total = 0;
    for f in &files {
        let prog = match compile_program(&f.to_string_lossy()) {
            Ok(p) => p,
            Err(c) => return c,
        };
        let tests = prog.tests.clone();
        total += tests.len();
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
    }
    if total == 0 {
        println!("no tests");
        return 0;
    }
    println!("{} passed; {} failed", passed, failed);
    if failed > 0 { 1 } else { 0 }
}

fn cmd_fmt(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("usage: crips fmt [--check] <file.crips...>");
        return 2;
    }
    let mut check_only = false;
    let mut files: Vec<String> = Vec::new();
    for a in args {
        if a == "--check" {
            check_only = true;
        } else {
            files.push(a.clone());
        }
    }
    let mut changed = 0;
    for f in &files {
        let src = match std::fs::read_to_string(f) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("crips fmt: cannot read {}: {}", f, e);
                return 1;
            }
        };
        match fmt::format_source(&src, f) {
            Ok(formatted) => {
                if formatted != src {
                    if check_only {
                        println!("would reformat {}", f);
                        changed += 1;
                    } else if let Err(e) = std::fs::write(f, &formatted) {
                        eprintln!("crips fmt: cannot write {}: {}", f, e);
                        return 1;
                    } else {
                        println!("formatted {}", f);
                    }
                } else if !check_only {
                    println!("{} already formatted", f);
                }
            }
            Err(e) => {
                eprintln!("crips fmt: {}: {}", f, e);
                return 1;
            }
        }
    }
    if check_only && changed > 0 { 1 } else { 0 }
}

fn cmd_doc(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("usage: crips doc <file.crips|package-dir> [-o out.md]");
        return 2;
    }
    let entry = &args[0];
    let mut out_path: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "-o" && i + 1 < args.len() {
            out_path = Some(args[i + 1].clone());
            i += 2;
        } else {
            i += 1;
        }
    }
    let prog = match compile_program(entry) {
        Ok(p) => p,
        Err(c) => return c,
    };
    let doc = tools::generate_docs(&prog);
    match out_path {
        Some(p) => {
            if let Err(e) = std::fs::write(&p, &doc) {
                eprintln!("crips doc: cannot write {}: {}", p, e);
                return 1;
            }
            println!("wrote {}", p);
        }
        None => print!("{}", doc),
    }
    0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: crips <command> [args...]");
        eprintln!("commands: check, build, run, test, fmt, repl, doc, bench, new, lsp, version");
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
        "doc" => cmd_doc(&args[2..]),
        "repl" => {
            tools::run_repl();
            0
        }
        "new" => tools::cmd_new(&args[2..]),
        "bench" => tools::cmd_bench(&args[2..], &native_build),
        "fmt" => cmd_fmt(&args[2..]),
        "lsp" => {
            lsp::serve();
            0
        }
        other => {
            eprintln!("crips: command '{}' not implemented yet", other);
            2
        }
    };
    exit(code);
}
