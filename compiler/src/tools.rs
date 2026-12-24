//! Tooling: REPL, docs generator, packages, bench, hashing.

use crate::borrow;
use crate::check::{check_files, ProgramInfo};
use crate::interp::{display_value, Interp};
use crate::loader;
use crate::sexpr::SexpKind;
use crate::ty::*;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

// ----------------------------------------------------------------------
// SHA-256 (std only)
// ----------------------------------------------------------------------

pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) = (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|x| format!("{:08x}", x)).collect()
}

// ----------------------------------------------------------------------
// Compile helpers
// ----------------------------------------------------------------------

pub fn compile_source_checked(name: &str, src: &str) -> Result<ProgramInfo, String> {
    let mut prog = loader::compile_source(name, src)?;
    if prog.has_errors() {
        return Ok(prog);
    }
    borrow::check(&mut prog);
    Ok(prog)
}

pub fn report(prog: &ProgramInfo) -> bool {
    let mut any = false;
    for d in &prog.diagnostics {
        eprintln!("{}", d.render());
        if d.level == Level::Error {
            any = true;
        }
    }
    any
}

// ----------------------------------------------------------------------
// REPL
// ----------------------------------------------------------------------

fn balanced(s: &str) -> bool {
    let mut depth = 0i32;
    let mut chars = s.chars().peekable();
    let mut in_str = false;
    while let Some(c) = chars.next() {
        if in_str {
            if c == '\\' {
                chars.next();
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            ';' => {
                while let Some(&n) = chars.peek() {
                    if n == '\n' {
                        break;
                    }
                    chars.next();
                }
            }
            '"' => in_str = true,
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
    }
    depth <= 0 && !in_str
}

fn is_declaration(input: &str) -> bool {
    let t = input.trim_start();
    if !t.starts_with('(') {
        return false;
    }
    let rest = t[1..].trim_start();
    let head: String = rest.chars().take_while(|c| !c.is_whitespace() && *c != '(' && *c != ')').collect();
    matches!(
        head.as_str(),
        "blueprint" | "cane" | "unsafe-cane" | "contract" | "implement" | "const" | "static" | "test" | "extern" | "macro" | "use"
    )
}

pub fn run_repl() {
    println!("crips 0.1.0 REPL — :help for commands, :quit to exit");
    let mut defs = String::new();
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        print!("crips> ");
        let _ = std::io::stdout().flush();
        let line = match lines.next() {
            Some(Ok(l)) => l,
            _ => break,
        };
        let mut input = line.trim().to_string();
        if input.is_empty() {
            continue;
        }
        if input == ":q" || input == ":quit" || input == ":exit" {
            break;
        }
        if input == ":help" {
            println!("Enter expressions to evaluate them, or top-level declarations (cane, blueprint, const, macro, contract, implement, use, static, extern).");
            println!(":quit to exit. Declarations persist for the session.");
            continue;
        }
        while !balanced(&input) {
            print!("  ... ");
            let _ = std::io::stdout().flush();
            match lines.next() {
                Some(Ok(l)) => {
                    input.push('\n');
                    input.push_str(&l);
                }
                _ => break,
            }
        }
        if is_declaration(&input) {
            let candidate = format!("{}\n{}\n", defs, input);
            match compile_source_checked("repl.crips", &candidate) {
                Ok(prog) => {
                    if report(&prog) {
                        println!("(not defined)");
                    } else {
                        defs = candidate;
                        println!("defined");
                    }
                }
                Err(e) => println!("error: {}", e),
            }
        } else {
            let src = format!("{}\n(cane __repl_main () -> _ {})\n", defs, input);
            match compile_source_checked("repl.crips", &src) {
                Ok(prog) => {
                    if report(&prog) {
                        continue;
                    }
                    let canon = prog.canes.values().find(|c| c.short == "__repl_main").map(|c| c.canon.clone());
                    match canon {
                        Some(canon) => {
                            let mut it = Interp::new(&prog, vec![]);
                            match it.eval_named_value(&canon) {
                                Ok(v) => println!("{}", display_value(&v)),
                                Err(e) => println!("error: {}", e),
                            }
                        }
                        None => println!("error: could not evaluate expression"),
                    }
                }
                Err(e) => println!("error: {}", e),
            }
        }
    }
}

// ----------------------------------------------------------------------
// Documentation generator
// ----------------------------------------------------------------------

pub fn generate_docs(prog: &ProgramInfo) -> String {
    let mut out = String::new();
    out.push_str("# crips API documentation\n\n");
    out.push_str("Generated by `crips doc`. Hidden lifetime schemes are shown as `view deps`.\n\n");
    for set in prog.sets.keys() {
        if set == "Prelude" {
            continue;
        }
        out.push_str(&format!("## Set `{}`\n\n", set));
        let si = &prog.sets[set];
        out.push_str("Exports: ");
        if si.exports.is_empty() {
            out.push_str("_none_\n\n");
        } else {
            let mut ex: Vec<&String> = si.exports.iter().collect();
            ex.sort();
            out.push_str(&ex.iter().map(|s| format!("`{}`", s)).collect::<Vec<_>>().join(", "));
            out.push_str("\n\n");
        }
        let mut bps: Vec<&BlueprintInfo> = prog.blueprints.values().filter(|b| &b.set == set).collect();
        bps.sort_by(|a, b| a.short.cmp(&b.short));
        for bp in bps {
            let tparams = if bp.type_params.is_empty() {
                String::new()
            } else {
                format!("<{}>", bp.type_params.join(", "))
            };
            out.push_str(&format!("### Blueprint `{}`{}\n\n", bp.short, tparams));
            match &bp.kind {
                BlueprintKindInfo::Record(fields) => {
                    out.push_str("Record.\n\n");
                    for f in fields {
                        out.push_str(&format!("- `{}`: `{}`\n", f.name, ty_display(&f.ty)));
                    }
                    if !fields.is_empty() {
                        out.push('\n');
                    }
                }
                BlueprintKindInfo::Choice(cases) => {
                    out.push_str("Choice.\n\n");
                    for c in cases {
                        out.push_str(&format!("- `({})`\n", c.name));
                        for f in &c.fields {
                            out.push_str(&format!("  - `{}`: `{}`\n", f.name, ty_display(&f.ty)));
                        }
                    }
                    out.push('\n');
                }
            }
        }
        let mut canes: Vec<&CaneInfo> = prog.canes.values().filter(|c| &c.set == set).collect();
        canes.sort_by(|a, b| a.short.cmp(&b.short));
        for c in canes {
            let tparams = if c.type_params.is_empty() {
                String::new()
            } else {
                format!("<{}>", c.type_params.join(", "))
            };
            let params = c
                .sig
                .params
                .iter()
                .map(|p| match p.mode {
                    crate::ast::Mode::View => format!("({} {})", p.name, ty_display(&p.ty)),
                    m => format!("({} ({} {}))", p.name, m.name(), ty_display(&p.ty)),
                })
                .collect::<Vec<_>>()
                .join(" ");
            let ret = ty_display(&c.sig.ret);
            out.push_str(&format!("### Cane `{}`{}\n\n", c.short, tparams));
            out.push_str(&format!("```scheme\n(cane {} ({}) -> {})\n```\n\n", c.short, params, ret));
            if matches!(c.sig.ret, Ty::View(_) | Ty::Edit(_)) {
                let mut deps: Vec<usize> = c.view_deps.clone();
                deps.sort();
                deps.dedup();
                let names: Vec<String> = deps
                    .iter()
                    .filter_map(|i| c.sig.params.get(*i).map(|p| p.name.clone()))
                    .collect();
                out.push_str(&format!("Region scheme (`view deps`): {}\n\n", if names.is_empty() { "none".into() } else { names.join(", ") }));
            }
            if c.is_unsafe {
                out.push_str("_Unsafe cane: caller must satisfy its documented safety contract._\n\n");
            }
        }
        let mut contracts: Vec<&ContractInfo> = prog.contracts.values().filter(|c| &c.set == set).collect();
        contracts.sort_by(|a, b| a.short.cmp(&b.short));
        for c in contracts {
            out.push_str(&format!("### Contract `{}`\n\n", c.short));
            for m in &c.methods {
                let ps = m
                    .sig
                    .params
                    .iter()
                    .map(|p| format!("({} {})", p.name, ty_display(&p.ty)))
                    .collect::<Vec<_>>()
                    .join(" ");
                out.push_str(&format!("- `({} {}) -> {}`{}\n", m.name, ps, ty_display(&m.sig.ret), if m.has_default { " (default)" } else { "" }));
            }
            out.push('\n');
        }
        let impls: Vec<&ImplInfo> = prog.impls.iter().filter(|i| i.set == *set).collect();
        if !impls.is_empty() {
            out.push_str("Implementations: ");
            out.push_str(&impls.iter().map(|i| format!("`{}` for `{}`", i.contract, ty_display(&i.ty))).collect::<Vec<_>>().join(", "));
            out.push_str("\n\n");
        }
    }
    let mut set_names: Vec<&String> = prog.sets.keys().collect();
    set_names.sort();
    let _ = set_names;
    out
}

// ----------------------------------------------------------------------
// Packages
// ----------------------------------------------------------------------

pub struct Manifest {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub deps: Vec<(String, Option<String>)>,
}

pub fn parse_manifest(path: &Path) -> Result<Manifest, String> {
    let src = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let forms = crate::sexpr::read_all(&src, &path.display().to_string())
        .map_err(|e| format!("bad manifest: {}", e))?;
    let form = forms
        .into_iter()
        .find(|f| f.head_atom() == Some("package"))
        .ok_or_else(|| "manifest must contain a (package ...) form".to_string())?;
    let items = form.items().ok_or("bad package form")?;
    let mut m = Manifest {
        name: path.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "app".into()),
        version: "0.1.0".into(),
        entry: "src/main.crips".into(),
        deps: Vec::new(),
    };
    for it in items.iter().skip(1) {
        let name = it.head_atom().unwrap_or("");
        let ii = it.items().unwrap_or(&[]);
        match name {
            "name" => {
                if let Some(SexpKind::Text(s)) = ii.get(1).map(|x| &x.kind) {
                    m.name = s.clone();
                } else if let Some(a) = ii.get(1).and_then(|x| x.as_atom()) {
                    m.name = a.to_string();
                }
            }
            "version" => {
                if let Some(SexpKind::Text(s)) = ii.get(1).map(|x| &x.kind) {
                    m.version = s.clone();
                } else if let Some(a) = ii.get(1).and_then(|x| x.as_atom()) {
                    m.version = a.to_string();
                }
            }
            "entry" => {
                if let Some(SexpKind::Text(s)) = ii.get(1).map(|x| &x.kind) {
                    m.entry = s.clone();
                } else if let Some(a) = ii.get(1).and_then(|x| x.as_atom()) {
                    m.entry = a.to_string();
                }
            }
            "deps" => {
                for d in ii.iter().skip(1) {
                    if d.head_atom() == Some("dep") {
                        let di = d.items().unwrap_or(&[]);
                        let dname = match di.get(1).map(|x| &x.kind) {
                            Some(SexpKind::Text(s)) => s.clone(),
                            _ => di.get(1).and_then(|x| x.as_atom()).unwrap_or("").to_string(),
                        };
                        let mut ver = None;
                        for x in di.iter().skip(2) {
                            if x.head_atom() == Some("version") {
                                if let Some(xi) = x.items() {
                                    if let Some(SexpKind::Text(s)) = xi.get(1).map(|y| &y.kind) {
                                        ver = Some(s.clone());
                                    }
                                }
                            }
                        }
                        m.deps.push((dname, ver));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(m)
}

pub fn resolve_entry(arg: &str) -> Result<(PathBuf, Option<PathBuf>, Option<Manifest>), String> {
    let p = PathBuf::from(arg);
    if p.is_dir() {
        let mf = p.join("crips.pkg");
        let manifest = parse_manifest(&mf)?;
        let entry = p.join(&manifest.entry);
        if !entry.is_file() {
            return Err(format!("entry file {} does not exist", entry.display()));
        }
        Ok((entry, Some(p), Some(manifest)))
    } else {
        Ok((p, None, None))
    }
}

pub fn write_lockfile(entry: &Path, pkg_dir: &Path, manifest: &Manifest) -> Result<(), String> {
    let loaded = loader::load_program(&entry.to_string_lossy())?;
    let mut files: Vec<(String, String)> = Vec::new();
    let mut entry_hash = String::new();
    for (name, src) in &loaded.files {
        if name == "Prelude.crips" && src.contains("(set Prelude") && !Path::new(name).exists() {
            continue;
        }
        let h = sha256_hex(src.as_bytes());
        if name.ends_with(&entry.file_name().unwrap_or_default().to_string_lossy().to_string()) && entry_hash.is_empty() {
            entry_hash = h.clone();
        }
        files.push((name.clone(), h));
    }
    if entry_hash.is_empty() {
        let src = std::fs::read_to_string(entry).unwrap_or_default();
        entry_hash = sha256_hex(src.as_bytes());
    }
    files.sort();
    let mut out = String::from("(lock\n  (version 1)\n");
    out.push_str(&format!("  (package \"{}\")\n", manifest.name));
    out.push_str(&format!("  (version \"{}\")\n", manifest.version));
    out.push_str(&format!("  (entry-hash \"{}\")\n", entry_hash));
    out.push_str("  (files\n");
    for (n, h) in files {
        out.push_str(&format!("    (file \"{}\" \"{}\")\n", n.replace('\\', "/"), h));
    }
    out.push_str("  ))\n");
    let lock_path = pkg_dir.join("crips.lock");
    std::fs::write(&lock_path, out).map_err(|e| format!("cannot write {}: {}", lock_path.display(), e))?;
    Ok(())
}

pub fn cmd_new(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("usage: crips new <dir>");
        return 2;
    }
    let dir = Path::new(&args[0]);
    if dir.exists() {
        eprintln!("crips new: {} already exists", dir.display());
        return 1;
    }
    let name = dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "app".into());
    if let Err(e) = std::fs::create_dir_all(dir.join("src")).and_then(|_| std::fs::create_dir_all(dir.join("tests"))) {
        eprintln!("crips new: {}", e);
        return 1;
    }
    let manifest = format!("(package\n  (name \"{}\")\n  (version \"0.1.0\")\n  (entry \"src/main.crips\")\n  (deps))\n", name);
    let main = "(set Main\n  (export main)\n\n  (cane main () -> ()\n    (println \"hello from crips\")))\n";
    let test = "(test \"addition works\"\n  (assert (== (+ 2 2) 4)))\n";
    let _ = std::fs::write(dir.join("crips.pkg"), manifest);
    let _ = std::fs::write(dir.join("src/main.crips"), main);
    let _ = std::fs::write(dir.join("tests/basic.crips"), test);
    println!("Created {} package.\n  crips run {}\n  crips test {}", name, dir.display(), dir.display());
    0
}

pub fn cmd_bench(args: &[String], build_native: &dyn Fn(&str, &str) -> Result<PathBuf, i32>) -> i32 {
    if args.is_empty() {
        eprintln!("usage: crips bench <file.crips> [--runs N]");
        return 2;
    }
    let mut runs = 5usize;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--runs" && i + 1 < args.len() {
            runs = args[i + 1].parse().unwrap_or(5);
            i += 2;
        } else {
            i += 1;
        }
    }
    let entry = &args[0];
    let build_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(".crips-build");
    let _ = std::fs::create_dir_all(&build_dir);
    let bin = build_dir.join("bench-run");
    let out = bin.to_string_lossy().to_string();
    match build_native(entry, &out) {
        Ok(_) => {}
        Err(c) => return c,
    }
    let mut times = Vec::new();
    for r in 0..(runs + 1) {
        let t0 = Instant::now();
        match Command::new(&bin).output() {
            Ok(o) => {
                if !o.status.success() {
                    eprintln!("crips bench: run failed: {}", String::from_utf8_lossy(&o.stderr));
                    return 1;
                }
            }
            Err(e) => {
                eprintln!("crips bench: cannot execute: {}", e);
                return 1;
            }
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if r > 0 {
            times.push(ms);
        }
    }
    let mut sorted = times.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = sorted[sorted.len() / 2];
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    let min = sorted[0];
    println!("bench {}: median {:.2} ms, mean {:.2} ms, min {:.2} ms ({} runs)", entry, median, mean, min, runs);
    0
}
