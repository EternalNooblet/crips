#![allow(dead_code)]
mod ast;
mod borrow;
mod check;
mod codegen;
mod expand;
mod interp;
mod loader;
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
    Ok(prog)
}

fn native_build(entry: &str, out: &str) -> Result<PathBuf, i32> {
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
    let base_args: Vec<String> = vec![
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
    ];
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
    if !matches!(&status, Ok(s) if s.success()) {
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
