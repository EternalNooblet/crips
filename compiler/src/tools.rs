//! Tooling: REPL, docs generator, packages, bench, hashing.

use crate::borrow;
use crate::check::{check_files, ProgramInfo};
use crate::interp::{display_value, Interp};
use crate::loader;
use crate::sexpr::{Sexp, SexpKind};
use crate::ty::*;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

fn sexpr_field_string(x: &Sexp) -> Option<String> {
    match &x.kind {
        SexpKind::Text(s) => Some(s.clone()),
        _ => x.as_atom().map(|s| s.to_string()),
    }
}

pub fn parse_manifest_str(src: &str, label: &str, fallback_name: &str) -> Result<Manifest, String> {
    let forms = crate::sexpr::read_all(src, label)
        .map_err(|e| format!("bad manifest: {}", e))?;
    let form = forms
        .into_iter()
        .find(|f| f.head_atom() == Some("package"))
        .ok_or_else(|| "manifest must contain a (package ...) form".to_string())?;
    let items = form.items().ok_or("bad package form")?;
    let mut m = Manifest {
        name: fallback_name.to_string(),
        version: "0.1.0".into(),
        entry: "src/main.crips".into(),
        deps: Vec::new(),
    };
    for it in items.iter().skip(1) {
        let name = it.head_atom().unwrap_or("");
        let ii = it.items().unwrap_or(&[]);
        match name {
            "name" => {
                if let Some(s) = ii.get(1).and_then(sexpr_field_string) {
                    m.name = s;
                }
            }
            "version" => {
                if let Some(s) = ii.get(1).and_then(sexpr_field_string) {
                    m.version = s;
                }
            }
            "entry" => {
                if let Some(s) = ii.get(1).and_then(sexpr_field_string) {
                    m.entry = s;
                }
            }
            "deps" => {
                for d in ii.iter().skip(1) {
                    if d.head_atom() == Some("dep") {
                        let di = d.items().unwrap_or(&[]);
                        let dname = di.get(1).and_then(sexpr_field_string).unwrap_or_default();
                        let mut ver = None;
                        for x in di.iter().skip(2) {
                            if x.head_atom() == Some("version") {
                                if let Some(s) = x.items().and_then(|xi| xi.get(1)).and_then(sexpr_field_string) {
                                    ver = Some(s);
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

pub fn parse_manifest(path: &Path) -> Result<Manifest, String> {
    let src = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let fallback = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "app".into());
    parse_manifest_str(&src, &path.display().to_string(), &fallback)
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
    let existing = parse_lockfile(&pkg_dir.join("crips.lock")).ok().flatten();
    let lock = Lockfile {
        package: manifest.name.clone(),
        version: manifest.version.clone(),
        entry_hash,
        files,
        deps: existing.map(|l| l.deps).unwrap_or_default(),
    };
    let lock_path = pkg_dir.join("crips.lock");
    atomic_write(&lock_path, render_lockfile(&lock).as_bytes())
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

// ----------------------------------------------------------------------
// Package registry: content-addressed blobs, manifests, lockfiles
// ----------------------------------------------------------------------

fn sexpr_items(x: &Sexp) -> &[Sexp] {
    x.items().unwrap_or(&[])
}

fn sexpr_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {}", parent.display(), e))?;
        }
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("tmp");
    let pid = std::process::id();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{}.tmp-{}-{}", fname, pid, nonce));
    {
        let mut f = std::fs::File::create(&tmp).map_err(|e| format!("cannot create {}: {}", tmp.display(), e))?;
        f.write_all(data).map_err(|e| format!("cannot write {}: {}", tmp.display(), e))?;
        let _ = f.sync_all();
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("cannot write {}: {}", path.display(), e));
    }
    Ok(())
}

fn validate_pkg_component(s: &str, what: &str) -> Result<(), String> {
    if s.is_empty() {
        return Err(format!("{} must not be empty", what));
    }
    if s == "." || s == ".." || s.contains('/') || s.contains('\\') {
        return Err(format!("invalid {} '{}'", what, s));
    }
    if !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-') {
        return Err(format!("invalid {} '{}'", what, s));
    }
    Ok(())
}

fn collect_package_files(
    dir: &Path,
    rel_prefix: &str,
    out: &mut Vec<(String, String)>,
) -> Result<(), String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("cannot read directory {}: {}", dir.display(), e))?;
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for ent in entries {
        let name = ent.file_name().to_string_lossy().to_string();
        let path = ent.path();
        if path.is_dir() {
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            let child = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{}/{}", rel_prefix, name)
            };
            collect_package_files(&path, &child, out)?;
        } else if path.is_file() {
            if name.starts_with('.') || name == "crips.lock" {
                continue;
            }
            let rel = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{}/{}", rel_prefix, name)
            };
            let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
            let text = String::from_utf8(bytes)
                .map_err(|_| format!("package file '{}' is not valid UTF-8", rel))?;
            out.push((rel, text));
        }
    }
    Ok(())
}

pub fn package_archive(dir: &Path, manifest: &Manifest) -> Result<String, String> {
    let mut files = Vec::new();
    collect_package_files(dir, "", &mut files)?;
    if !files.iter().any(|(p, _)| p == "crips.pkg") {
        return Err(format!("{} has no crips.pkg", dir.display()));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::from("(crips-package\n");
    out.push_str(&format!("  (name {})\n", sexpr_quote(&manifest.name)));
    out.push_str(&format!("  (version {})\n", sexpr_quote(&manifest.version)));
    out.push_str(&format!("  (entry {})\n", sexpr_quote(&manifest.entry)));
    let mut deps = manifest.deps.clone();
    deps.sort_by(|a, b| a.0.cmp(&b.0));
    out.push_str("  (deps\n");
    for (n, v) in &deps {
        out.push_str(&format!("    (dep {}", sexpr_quote(n)));
        if let Some(ver) = v {
            out.push_str(&format!(" (version {})", sexpr_quote(ver)));
        }
        out.push_str(")\n");
    }
    out.push_str("  )\n");
    out.push_str("  (files\n");
    for (path, content) in &files {
        let h = sha256_hex(content.as_bytes());
        out.push_str(&format!(
            "    (file {} {} {})\n",
            sexpr_quote(path),
            sexpr_quote(&h),
            sexpr_quote(content)
        ));
    }
    out.push_str("  )\n)\n");
    Ok(out)
}

fn package_dir_hash(dir: &Path) -> Result<String, String> {
    let manifest = parse_manifest(&dir.join("crips.pkg"))?;
    let archive = package_archive(dir, &manifest)?;
    Ok(sha256_hex(archive.as_bytes()))
}

struct ArchiveFile {
    path: String,
    content: String,
}

struct PackageArchive {
    name: String,
    version: String,
    entry: String,
    deps: Vec<(String, Option<String>)>,
    files: Vec<ArchiveFile>,
}

fn safe_rel_path(p: &str) -> bool {
    if p.is_empty() || p.contains('\\') {
        return false;
    }
    let path = Path::new(p);
    if path.is_absolute() {
        return false;
    }
    let mut any = false;
    for c in path.components() {
        match c {
            Component::Normal(_) => any = true,
            _ => return false,
        }
    }
    any
}

fn parse_package_archive(blob: &str, label: &str) -> Result<PackageArchive, String> {
    let forms = crate::sexpr::read_all(blob, label).map_err(|e| format!("bad package archive: {}", e))?;
    let form = forms
        .into_iter()
        .find(|f| f.head_atom() == Some("crips-package"))
        .ok_or_else(|| "package archive must contain (crips-package ...)".to_string())?;
    let items = form.items().ok_or("bad package archive")?;
    let mut name = String::new();
    let mut version = String::new();
    let mut entry = "src/main.crips".to_string();
    let mut deps = Vec::new();
    let mut files = Vec::new();
    for it in items.iter().skip(1) {
        match it.head_atom() {
            Some("name") => {
                if let Some(s) = sexpr_items(it).get(1).and_then(sexpr_field_string) {
                    name = s;
                }
            }
            Some("version") => {
                if let Some(s) = sexpr_items(it).get(1).and_then(sexpr_field_string) {
                    version = s;
                }
            }
            Some("entry") => {
                if let Some(s) = sexpr_items(it).get(1).and_then(sexpr_field_string) {
                    entry = s;
                }
            }
            Some("deps") => {
                for d in sexpr_items(it).iter().skip(1) {
                    if d.head_atom() == Some("dep") {
                        let di = sexpr_items(d);
                        let dn = di.get(1).and_then(sexpr_field_string).unwrap_or_default();
                        let mut ver = None;
                        for x in di.iter().skip(2) {
                            if x.head_atom() == Some("version") {
                                ver = sexpr_items(x).get(1).and_then(sexpr_field_string);
                            }
                        }
                        deps.push((dn, ver));
                    }
                }
            }
            Some("files") => {
                for f in sexpr_items(it).iter().skip(1) {
                    if f.head_atom() != Some("file") {
                        return Err("bad file entry in package archive".into());
                    }
                    let fi = sexpr_items(f);
                    let path = fi.get(1).and_then(sexpr_field_string).unwrap_or_default();
                    let hash = fi.get(2).and_then(sexpr_field_string).unwrap_or_default();
                    let content = fi.get(3).and_then(sexpr_field_string).unwrap_or_default();
                    if !safe_rel_path(&path) {
                        return Err(format!("unsafe path '{}' in package archive", path));
                    }
                    let actual = sha256_hex(content.as_bytes());
                    if actual != hash {
                        return Err(format!("file hash mismatch for '{}' in package archive", path));
                    }
                    files.push(ArchiveFile { path, content });
                }
            }
            _ => {}
        }
    }
    if name.is_empty() || version.is_empty() {
        return Err("package archive missing name or version".into());
    }
    if !files.iter().any(|f| f.path == "crips.pkg") {
        return Err("package archive missing crips.pkg".into());
    }
    Ok(PackageArchive { name, version, entry, deps, files })
}

// ----------------------------------------------------------------------
// Registry metadata index
// ----------------------------------------------------------------------

#[derive(Clone, Debug)]
struct RegistryEntry {
    name: String,
    version: String,
    hash: String,
    entry: String,
    deps: Vec<(String, Option<String>)>,
    file_count: usize,
    bytes: u64,
}

#[derive(Clone, Debug)]
enum Registry {
    Local(PathBuf),
    Http(String),
}

fn registry_root(arg: Option<&str>) -> Result<Registry, String> {
    let raw = arg
        .map(|s| s.to_string())
        .or_else(|| std::env::var("CRIPS_REGISTRY").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| ".crips-registry".to_string());
    if raw.starts_with("http://") || raw.starts_with("https://") {
        return Ok(Registry::Http(raw.trim_end_matches('/').to_string()));
    }
    let local = if let Some(rest) = raw.strip_prefix("file://") {
        if let Some(rest2) = rest.strip_prefix("localhost/") {
            format!("/{}", rest2)
        } else {
            rest.to_string()
        }
    } else {
        raw
    };
    let p = PathBuf::from(local);
    if p.is_absolute() {
        Ok(Registry::Local(p))
    } else {
        let cwd = std::env::current_dir().map_err(|e| format!("cannot determine current directory: {}", e))?;
        Ok(Registry::Local(cwd.join(p)))
    }
}

fn http_parse_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let (tls, rest, default_port) = if let Some(rest) = url.strip_prefix("http://") {
        (false, rest, 80u16)
    } else if let Some(rest) = url.strip_prefix("https://") {
        (true, rest, 443u16)
    } else {
        return Err(format!("unsupported registry URL '{}'", url));
    };
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().map_err(|_| format!("bad port in URL '{}'", url))?),
        None => (hostport.to_string(), default_port),
    };
    if host.is_empty() {
        return Err(format!("missing host in URL '{}'", url));
    }
    Ok((tls, host, port, path))
}

fn parse_http_response(resp: Vec<u8>, url: &str) -> Result<(u16, Vec<u8>), String> {
    let sep = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| format!("malformed HTTP response from {}", url))?;
    let head = String::from_utf8_lossy(&resp[..sep]).to_string();
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed HTTP status from {}", url))?;
    let mut data = resp[sep + 4..].to_vec();
    if let Some(cl) = head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        if k.eq_ignore_ascii_case("content-length") {
            v.trim().parse::<usize>().ok()
        } else {
            None
        }
    }) {
        data.truncate(cl);
    }
    Ok((status, data))
}

fn http_request(method: &str, url: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let (use_tls, host, port, path) = http_parse_url(url)?;
    let addr = format!("{}:{}", host, port);
    let mut auth_header = String::new();
    if let Ok(token) = std::env::var("CRIPS_REGISTRY_TOKEN") {
        if !token.is_empty() && !token.contains('\r') && !token.contains('\n') {
            auth_header = format!("Authorization: Bearer {}\r\n", token);
        }
    }
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n{}Content-Length: {}\r\nContent-Type: application/octet-stream\r\n\r\n",
        method,
        path,
        host,
        port,
        auth_header,
        body.len()
    );
    let mut resp = Vec::new();
    if use_tls {
        let mut stream = crate::tls::TlsStream::connect(&host, port, &addr)
            .map_err(|e| format!("HTTPS request to {} failed: {}", url, e))?;
        stream
            .write_all(req.as_bytes())
            .and_then(|_| stream.write_all(body))
            .and_then(|_| stream.flush())
            .map_err(|e| format!("HTTPS request to {} failed: {}", url, e))?;
        stream
            .read_to_end(&mut resp)
            .map_err(|e| format!("reading HTTPS response from {} failed: {}", url, e))?;
    } else {
        let mut stream = TcpStream::connect(&addr).map_err(|e| format!("cannot connect to {}: {}", addr, e))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));
        stream
            .write_all(req.as_bytes())
            .and_then(|_| stream.write_all(body))
            .and_then(|_| stream.flush())
            .map_err(|e| format!("HTTP request to {} failed: {}", url, e))?;
        stream
            .read_to_end(&mut resp)
            .map_err(|e| format!("reading HTTP response from {} failed: {}", url, e))?;
    }
    parse_http_response(resp, url)
}

fn http_url(base: &str, path: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), path.trim_start_matches('/'))
}

fn parse_registry_index(src: &str, label: &str) -> Result<Vec<RegistryEntry>, String> {
    let forms = crate::sexpr::read_all(src, label).map_err(|e| format!("bad registry index: {}", e))?;
    let mut entries = Vec::new();
    for form in forms {
        if form.head_atom() == Some("crips-registry") {
            for it in sexpr_items(&form).iter().skip(1) {
                if it.head_atom() == Some("package") {
                    entries.push(parse_registry_entry_form(it, label)?);
                }
            }
        } else if form.head_atom() == Some("package") {
            entries.push(parse_registry_entry_form(&form, label)?);
        }
    }
    Ok(entries)
}

fn render_registry_entry(e: &RegistryEntry, indent: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{}(package {} {} {}\n",
        indent,
        sexpr_quote(&e.name),
        sexpr_quote(&e.version),
        sexpr_quote(&e.hash)
    ));
    out.push_str(&format!("{}  (entry {})\n", indent, sexpr_quote(&e.entry)));
    out.push_str(&format!("{}  (files {})\n", indent, e.file_count));
    out.push_str(&format!("{}  (bytes {})\n", indent, e.bytes));
    let mut deps = e.deps.clone();
    deps.sort_by(|a, b| a.0.cmp(&b.0));
    for (n, v) in &deps {
        out.push_str(&format!("{}  (dep {}", indent, sexpr_quote(n)));
        if let Some(ver) = v {
            out.push_str(&format!(" (version {})", sexpr_quote(ver)));
        }
        out.push_str(")\n");
    }
    out.push_str(&format!("{})", indent));
    out
}

fn version_cmp(a: &str, b: &str) -> Ordering {
    let pa: Vec<u64> = a.split('.').map(|s| s.parse::<u64>().unwrap_or(0)).collect();
    let pb: Vec<u64> = b.split('.').map(|s| s.parse::<u64>().unwrap_or(0)).collect();
    pa.cmp(&pb).then_with(|| a.cmp(b))
}

fn parse_registry_entry_form(form: &Sexp, label: &str) -> Result<RegistryEntry, String> {
    if form.head_atom() != Some("package") {
        return Err(format!("{}: expected (package ...) entry", label));
    }
    let items = sexpr_items(form);
    if items.len() < 4 {
        return Err(format!("{}: package entry expects name, version and hash", label));
    }
    let name = sexpr_field_string(&items[1]).ok_or_else(|| format!("{}: bad package name", label))?;
    let version = sexpr_field_string(&items[2]).ok_or_else(|| format!("{}: bad package version", label))?;
    let hash = sexpr_field_string(&items[3]).ok_or_else(|| format!("{}: bad package hash", label))?;
    let mut entry = "src/main.crips".to_string();
    let mut deps = Vec::new();
    let mut file_count = 0usize;
    let mut bytes = 0u64;
    for it in items.iter().skip(4) {
        match it.head_atom() {
            Some("entry") => {
                if let Some(s) = sexpr_items(it).get(1).and_then(sexpr_field_string) {
                    entry = s;
                }
            }
            Some("files") => {
                file_count = sexpr_items(it)
                    .get(1)
                    .and_then(|x| sexpr_field_string(x))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
            }
            Some("bytes") => {
                bytes = sexpr_items(it)
                    .get(1)
                    .and_then(|x| sexpr_field_string(x))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
            }
            Some("dep") => {
                let di = sexpr_items(it);
                let dn = di.get(1).and_then(sexpr_field_string).unwrap_or_default();
                let mut ver = None;
                for x in di.iter().skip(2) {
                    if x.head_atom() == Some("version") {
                        ver = sexpr_items(x).get(1).and_then(sexpr_field_string);
                    }
                }
                deps.push((dn, ver));
            }
            _ => {}
        }
    }
    Ok(RegistryEntry { name, version, hash, entry, deps, file_count, bytes })
}

fn load_registry_entries(root: &Registry) -> Result<Vec<RegistryEntry>, String> {
    match root {
        Registry::Local(path) => {
            let path = path.join("index.sexpr");
            if !path.exists() {
                return Ok(Vec::new());
            }
            let src = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
            parse_registry_index(&src, &path.display().to_string())
        }
        Registry::Http(base) => {
            let url = http_url(base, "index.sexpr");
            match http_request("GET", &url, &[]) {
                Ok((200, body)) => {
                    let src = String::from_utf8(body).map_err(|_| "registry index is not valid UTF-8".to_string())?;
                    parse_registry_index(&src, &url)
                }
                Ok((404, _)) => Ok(Vec::new()),
                Ok((status, _)) => Err(format!("registry {} returned HTTP {}", url, status)),
                Err(e) => Err(e),
            }
        }
    }
}

fn render_registry_index(entries: &[RegistryEntry]) -> String {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| version_cmp(&a.version, &b.version)));
    let mut out = String::from("(crips-registry\n  (version 1)\n");
    for e in &sorted {
        out.push_str(&render_registry_entry(e, "  "));
        out.push('\n');
    }
    out.push_str(")\n");
    out
}

fn save_registry_entries(root: &Registry, entries: &[RegistryEntry]) -> Result<(), String> {
    match root {
        Registry::Local(path) => {
            std::fs::create_dir_all(path).map_err(|e| format!("cannot create registry {}: {}", path.display(), e))?;
            atomic_write(&path.join("index.sexpr"), render_registry_index(entries).as_bytes())
        }
        Registry::Http(base) => {
            let url = http_url(base, "index.sexpr");
            let body = render_registry_index(entries);
            let (status, resp) = http_request("PUT", &url, body.as_bytes())?;
            if (200..300).contains(&status) {
                Ok(())
            } else {
                Err(format!(
                    "HTTP registry refused index update ({}) at {}: {}",
                    status,
                    url,
                    String::from_utf8_lossy(&resp)
                ))
            }
        }
    }
}

fn write_registry_version_meta(root: &Registry, e: &RegistryEntry) -> Result<(), String> {
    validate_pkg_component(&e.name, "package name")?;
    validate_pkg_component(&e.version, "package version")?;
    let mut txt = render_registry_entry(e, "");
    txt.push('\n');
    match root {
        Registry::Local(path) => {
            let dir = path.join("packages").join(&e.name);
            let path = dir.join(format!("{}.sexpr", e.version));
            atomic_write(&path, txt.as_bytes())
        }
        Registry::Http(base) => {
            let url = http_url(base, &format!("packages/{}/{}.sexpr", e.name, e.version));
            let (status, resp) = http_request("PUT", &url, txt.as_bytes())?;
            if (200..300).contains(&status) {
                Ok(())
            } else {
                Err(format!(
                    "HTTP registry refused metadata update ({}) at {}: {}",
                    status,
                    url,
                    String::from_utf8_lossy(&resp)
                ))
            }
        }
    }
}

fn store_blob(root: &Registry, hash: &str, bytes: &[u8]) -> Result<(), String> {
    match root {
        Registry::Local(path) => {
            let dir = path.join("blobs");
            std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
            let path = dir.join(hash);
            if path.exists() {
                let existing = std::fs::read(&path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
                let actual = sha256_hex(&existing);
                if actual != hash {
                    return Err(format!("registry blob {} is corrupt (hash {})", path.display(), actual));
                }
                if existing != bytes {
                    return Err(format!("registry blob collision for {}", hash));
                }
                return Ok(());
            }
            atomic_write(&path, bytes)
        }
        Registry::Http(base) => {
            let url = http_url(base, &format!("blobs/{}", hash));
            let put = |bytes: &[u8]| -> Result<(), String> {
                let (status, resp) = http_request("PUT", &url, bytes)?;
                if (200..300).contains(&status) {
                    Ok(())
                } else {
                    Err(format!(
                        "HTTP registry refused blob upload ({}) at {}: {}",
                        status,
                        url,
                        String::from_utf8_lossy(&resp)
                    ))
                }
            };
            if let Ok((200, existing)) = http_request("GET", &url, &[]) {
                let actual = sha256_hex(&existing);
                if actual != hash {
                    return Err(format!("registry blob {} is corrupt (hash {})", url, actual));
                }
                if existing != bytes {
                    return Err(format!("registry blob collision for {}", hash));
                }
                return Ok(());
            }
            put(bytes)
        }
    }
}

fn read_blob(root: &Registry, hash: &str) -> Result<Vec<u8>, String> {
    if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("invalid content hash '{}'", hash));
    }
    let bytes = match root {
        Registry::Local(path) => {
            let path = path.join("blobs").join(hash);
            std::fs::read(&path)
                .map_err(|e| format!("cannot fetch blob {} from registry: {}", hash, e))?
        }
        Registry::Http(base) => {
            let url = http_url(base, &format!("blobs/{}", hash));
            match http_request("GET", &url, &[])? {
                (200, body) => body,
                (status, _) => return Err(format!("cannot fetch blob {} from registry: HTTP {}", hash, status)),
            }
        }
    };
    let actual = sha256_hex(&bytes);
    if actual != hash {
        return Err(format!("registry blob hash mismatch: expected {} got {}", hash, actual));
    }
    Ok(bytes)
}

fn resolve_registry_entry(
    entries: &[RegistryEntry],
    name: &str,
    version: Option<&str>,
) -> Result<RegistryEntry, String> {
    let mut matches: Vec<&RegistryEntry> = entries.iter().filter(|e| e.name == name).collect();
    if matches.is_empty() {
        return Err(format!("package '{}' not found in registry", name));
    }
    if let Some(v) = version {
        matches.retain(|e| e.version == v);
        if matches.is_empty() {
            return Err(format!("package '{}@{}' not found in registry", name, v));
        }
        return Ok(matches[0].clone());
    }
    matches.sort_by(|a, b| version_cmp(&a.version, &b.version));
    Ok((*matches.last().unwrap()).clone())
}

fn load_verified_archive(root: &Registry, entry: &RegistryEntry) -> Result<PackageArchive, String> {
    let meta_src: Option<(String, String)> = match root {
        Registry::Local(path) => {
            let meta_path = path.join("packages").join(&entry.name).join(format!("{}.sexpr", entry.version));
            if meta_path.exists() {
                let src = std::fs::read_to_string(&meta_path)
                    .map_err(|e| format!("cannot read {}: {}", meta_path.display(), e))?;
                Some((src, meta_path.display().to_string()))
            } else {
                None
            }
        }
        Registry::Http(base) => {
            let url = http_url(base, &format!("packages/{}/{}.sexpr", entry.name, entry.version));
            match http_request("GET", &url, &[])? {
                (200, body) => Some((
                    String::from_utf8(body).map_err(|_| "registry metadata is not valid UTF-8".to_string())?,
                    url,
                )),
                (404, _) => None,
                (status, _) => return Err(format!("cannot fetch registry metadata from {}: HTTP {}", url, status)),
            }
        }
    };
    if let Some((src, label)) = meta_src {
        let forms = crate::sexpr::read_all(&src, &label).map_err(|e| format!("bad registry metadata: {}", e))?;
        let meta = forms
            .iter()
            .find(|f| f.head_atom() == Some("package"))
            .ok_or_else(|| format!("{}: missing package metadata", label))
            .and_then(|f| parse_registry_entry_form(f, &label))?;
        if meta.hash != entry.hash || meta.name != entry.name || meta.version != entry.version {
            return Err(format!(
                "registry metadata hash mismatch for '{}@{}': index {} metadata {}",
                entry.name, entry.version, entry.hash, meta.hash
            ));
        }
    }
    let bytes = read_blob(root, &entry.hash)?;
    let blob = String::from_utf8(bytes).map_err(|_| "registry package blob is not valid UTF-8".to_string())?;
    let archive = parse_package_archive(&blob, &format!("registry-blob:{}", entry.hash))?;
    if archive.name != entry.name || archive.version != entry.version {
        return Err(format!(
            "registry entry '{}@{}' does not match archive '{}@{}'",
            entry.name, entry.version, archive.name, archive.version
        ));
    }
    Ok(archive)
}

fn extract_archive(
    pkg_dir: &Path,
    archive: &PackageArchive,
    hash: &str,
) -> Result<PathBuf, String> {
    validate_pkg_component(&archive.name, "package name")?;
    validate_pkg_component(&archive.version, "package version")?;
    let vendor = pkg_dir.join(".crips").join("vendor");
    std::fs::create_dir_all(&vendor).map_err(|e| format!("cannot create {}: {}", vendor.display(), e))?;
    let final_dir = vendor.join(format!("{}-{}", archive.name, archive.version));
    if final_dir.is_dir() {
        if let Ok(h) = package_dir_hash(&final_dir) {
            if h == hash {
                return Ok(final_dir);
            }
        }
    }
    let pid = std::process::id();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = vendor.join(format!(".tmp-{}-{}-{}-{}", archive.name, archive.version, pid, nonce));
    if let Err(e) = std::fs::create_dir_all(&tmp) {
        return Err(format!("cannot create {}: {}", tmp.display(), e));
    }
    let cleanup = |p: &Path| {
        let _ = std::fs::remove_dir_all(p);
    };
    for f in &archive.files {
        if !safe_rel_path(&f.path) {
            cleanup(&tmp);
            return Err(format!("unsafe path '{}' in package archive", f.path));
        }
        let dest = tmp.join(&f.path);
        if let Some(parent) = dest.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                cleanup(&tmp);
                return Err(format!("cannot create {}: {}", parent.display(), e));
            }
        }
        if let Err(e) = std::fs::write(&dest, f.content.as_bytes()) {
            cleanup(&tmp);
            return Err(format!("cannot write {}: {}", dest.display(), e));
        }
    }
    let actual = match package_dir_hash(&tmp) {
        Ok(h) => h,
        Err(e) => {
            cleanup(&tmp);
            return Err(format!("cannot hash extracted package: {}", e));
        }
    };
    if actual != hash {
        cleanup(&tmp);
        return Err(format!(
            "extracted package hash mismatch for '{}@{}': expected {} got {}",
            archive.name, archive.version, hash, actual
        ));
    }
    let mut backup: Option<PathBuf> = None;
    if final_dir.exists() {
        let bak = vendor.join(format!(".old-{}-{}-{}-{}", archive.name, archive.version, pid, nonce));
        if let Err(e) = std::fs::rename(&final_dir, &bak) {
            cleanup(&tmp);
            return Err(format!("cannot replace {}: {}", final_dir.display(), e));
        }
        backup = Some(bak);
    }
    if let Err(e) = std::fs::rename(&tmp, &final_dir) {
        cleanup(&tmp);
        if let Some(bak) = &backup {
            let _ = std::fs::rename(bak, &final_dir);
        }
        return Err(format!("cannot install {}: {}", final_dir.display(), e));
    }
    if let Some(bak) = backup {
        let _ = std::fs::remove_dir_all(bak);
    }
    Ok(final_dir)
}

fn install_from_registry(
    root: &Registry,
    pkg_dir: &Path,
    name: &str,
    version: Option<&str>,
    installed: &mut BTreeMap<String, (String, String)>,
    log: &mut Vec<(String, String, String)>,
) -> Result<(String, String), String> {
    validate_pkg_component(name, "package name")?;
    if let Some(v) = version {
        validate_pkg_component(v, "package version")?;
    }
    if let Some((v, h)) = installed.get(name) {
        if let Some(req) = version {
            if req != v {
                return Err(format!(
                    "version conflict for dependency '{}': already selected {}, requested {}",
                    name, v, req
                ));
            }
        }
        return Ok((v.clone(), h.clone()));
    }
    let entries = load_registry_entries(root)?;
    let entry = resolve_registry_entry(&entries, name, version)?;
    let archive = load_verified_archive(root, &entry)?;
    extract_archive(pkg_dir, &archive, &entry.hash)?;
    let resolved = (entry.version.clone(), entry.hash.clone());
    installed.insert(name.to_string(), resolved.clone());
    log.push((name.to_string(), entry.version.clone(), entry.hash.clone()));
    for (dn, dv) in &archive.deps {
        if dn.is_empty() {
            continue;
        }
        install_from_registry(root, pkg_dir, dn, dv.as_deref(), installed, log)?;
    }
    Ok(resolved)
}

// ----------------------------------------------------------------------
// Lockfile
// ----------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Lockfile {
    pub package: String,
    pub version: String,
    pub entry_hash: String,
    pub files: Vec<(String, String)>,
    pub deps: Vec<(String, String, String)>,
}

fn parse_lockfile(path: &Path) -> Result<Option<Lockfile>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let src = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let label = path.display().to_string();
    let forms = crate::sexpr::read_all(&src, &label).map_err(|e| format!("bad lockfile: {}", e))?;
    let form = forms
        .into_iter()
        .find(|f| f.head_atom() == Some("lock"))
        .ok_or_else(|| format!("{}: missing (lock ...) form", label))?;
    let mut lock = Lockfile::default();
    for it in sexpr_items(&form).iter().skip(1) {
        match it.head_atom() {
            Some("package") => {
                lock.package = sexpr_items(it).get(1).and_then(sexpr_field_string).unwrap_or_default();
            }
            Some("version") => {
                lock.version = sexpr_items(it).get(1).and_then(sexpr_field_string).unwrap_or_default();
            }
            Some("entry-hash") => {
                lock.entry_hash = sexpr_items(it).get(1).and_then(sexpr_field_string).unwrap_or_default();
            }
            Some("files") => {
                for f in sexpr_items(it).iter().skip(1) {
                    if f.head_atom() == Some("file") {
                        let fi = sexpr_items(f);
                        let n = fi.get(1).and_then(sexpr_field_string).unwrap_or_default();
                        let h = fi.get(2).and_then(sexpr_field_string).unwrap_or_default();
                        lock.files.push((n, h));
                    }
                }
            }
            Some("deps") => {
                for d in sexpr_items(it).iter().skip(1) {
                    if d.head_atom() == Some("dep") {
                        let di = sexpr_items(d);
                        let n = di.get(1).and_then(sexpr_field_string).unwrap_or_default();
                        let v = di.get(2).and_then(sexpr_field_string).unwrap_or_default();
                        let h = di.get(3).and_then(sexpr_field_string).unwrap_or_default();
                        if !n.is_empty() {
                            lock.deps.push((n, v, h));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Some(lock))
}

fn render_lockfile(lock: &Lockfile) -> String {
    let mut out = String::from("(lock\n  (version 1)\n");
    out.push_str(&format!("  (package {})\n", sexpr_quote(&lock.package)));
    out.push_str(&format!("  (version {})\n", sexpr_quote(&lock.version)));
    out.push_str(&format!("  (entry-hash {})\n", sexpr_quote(&lock.entry_hash)));
    let mut files = lock.files.clone();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    out.push_str("  (files\n");
    for (n, h) in files {
        out.push_str(&format!(
            "    (file {} {})\n",
            sexpr_quote(&n.replace('\\', "/")),
            sexpr_quote(&h)
        ));
    }
    out.push_str("  )\n");
    let mut deps = lock.deps.clone();
    deps.sort_by(|a, b| a.0.cmp(&b.0));
    out.push_str("  (deps\n");
    for (n, v, h) in deps {
        out.push_str(&format!(
            "    (dep {} {} {})\n",
            sexpr_quote(&n),
            sexpr_quote(&v),
            sexpr_quote(&h)
        ));
    }
    out.push_str("  ))\n");
    out
}

fn base_lockfile(pkg_dir: &Path, manifest: &Manifest) -> Result<Lockfile, String> {
    let entry_path = pkg_dir.join(&manifest.entry);
    let entry_hash = std::fs::read_to_string(&entry_path)
        .map(|s| sha256_hex(s.as_bytes()))
        .unwrap_or_default();
    let mut files = Vec::new();
    let mut collected = Vec::new();
    collect_package_files(pkg_dir, "", &mut collected)?;
    for (rel, content) in collected {
        files.push((rel, sha256_hex(content.as_bytes())));
    }
    files.sort();
    Ok(Lockfile {
        package: manifest.name.clone(),
        version: manifest.version.clone(),
        entry_hash,
        files,
        deps: Vec::new(),
    })
}

fn merge_lock_deps(
    pkg_dir: &Path,
    manifest: &Manifest,
    installed: &BTreeMap<String, (String, String)>,
) -> Result<(), String> {
    let lock_path = pkg_dir.join("crips.lock");
    let mut lock = match parse_lockfile(&lock_path)? {
        Some(l) => l,
        None => base_lockfile(pkg_dir, manifest)?,
    };
    lock.package = manifest.name.clone();
    lock.version = manifest.version.clone();
    for (name, (version, hash)) in installed {
        if let Some(d) = lock.deps.iter_mut().find(|d| &d.0 == name) {
            d.1 = version.clone();
            d.2 = hash.clone();
        } else {
            lock.deps.push((name.clone(), version.clone(), hash.clone()));
        }
    }
    lock.deps.sort_by(|a, b| a.0.cmp(&b.0));
    atomic_write(&lock_path, render_lockfile(&lock).as_bytes())
}

fn verify_vendor_dep(pkg_dir: &Path, name: &str, version: &str, expected: &str) -> Result<(), String> {
    let dir = pkg_dir
        .join(".crips")
        .join("vendor")
        .join(format!("{}-{}", name, version));
    if !dir.is_dir() {
        return Err(format!(
            "vendored dependency '{}@{}' not found at {}; run `crips install`",
            name,
            version,
            dir.display()
        ));
    }
    let actual = package_dir_hash(&dir)
        .map_err(|e| format!("cannot verify vendored dependency '{}@{}': {}", name, version, e))?;
    if actual != expected {
        return Err(format!(
            "hash mismatch for vendored dependency '{}@{}': expected {} got {}",
            name, version, expected, actual
        ));
    }
    Ok(())
}

pub fn verify_package_deps(pkg_dir: &Path, manifest: &Manifest) -> Result<(), String> {
    let lock = parse_lockfile(&pkg_dir.join("crips.lock"))?;
    let lock = match lock {
        Some(l) => l,
        None => {
            if manifest.deps.is_empty() {
                return Ok(());
            }
            return Err(format!(
                "{} has dependencies but no crips.lock; run `crips install`",
                pkg_dir.display()
            ));
        }
    };
    for (dn, dv) in &manifest.deps {
        match lock.deps.iter().find(|x| &x.0 == dn) {
            None => {
                return Err(format!(
                    "dependency '{}' is missing from crips.lock; run `crips install`",
                    dn
                ))
            }
            Some((_, lv, lh)) => {
                if let Some(req) = dv {
                    if req != lv {
                        return Err(format!(
                            "dependency '{}' version {} does not match locked version {}",
                            dn, req, lv
                        ));
                    }
                }
                verify_vendor_dep(pkg_dir, dn, lv, lh)?;
            }
        }
    }
    for (dn, lv, lh) in &lock.deps {
        verify_vendor_dep(pkg_dir, dn, lv, lh)?;
    }
    Ok(())
}

pub fn nearest_package(entry: &Path) -> Result<Option<(PathBuf, Manifest)>, String> {
    let mut cur = if entry.is_dir() {
        Some(entry.to_path_buf())
    } else {
        entry.parent().map(|p| p.to_path_buf())
    };
    while let Some(dir) = cur {
        let mf = dir.join("crips.pkg");
        if mf.is_file() {
            let manifest = parse_manifest(&mf)?;
            return Ok(Some((dir, manifest)));
        }
        cur = dir.parent().map(|p| p.to_path_buf());
    }
    Ok(None)
}

// ----------------------------------------------------------------------
// Registry CLI commands
// ----------------------------------------------------------------------

struct RegArgs {
    registry: Option<String>,
    positional: Vec<String>,
}

fn parse_reg_args(args: &[String]) -> Result<RegArgs, String> {
    let mut registry = None;
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--registry" {
            if i + 1 >= args.len() {
                return Err("--registry requires a directory or URL".into());
            }
            registry = Some(args[i + 1].clone());
            i += 2;
        } else if let Some(v) = args[i].strip_prefix("--registry=") {
            registry = Some(v.to_string());
            i += 1;
        } else {
            positional.push(args[i].clone());
            i += 1;
        }
    }
    Ok(RegArgs { registry, positional })
}

fn parse_package_spec(spec: &str) -> (String, Option<String>) {
    if let Some(idx) = spec.rfind('@') {
        if idx > 0 {
            let name = spec[..idx].to_string();
            let ver = if idx + 1 < spec.len() {
                Some(spec[idx + 1..].to_string())
            } else {
                None
            };
            return (name, ver);
        }
    }
    (spec.to_string(), None)
}

pub fn cmd_publish(args: &[String]) -> i32 {
    let parsed = match parse_reg_args(args) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("crips publish: {}", e);
            return 2;
        }
    };
    if parsed.positional.is_empty() {
        eprintln!("usage: crips publish <pkg-dir> [--registry <dir-or-url>]");
        return 2;
    }
    let pkg_dir = PathBuf::from(&parsed.positional[0]);
    match publish_package(&pkg_dir, parsed.registry.as_deref()) {
        Ok((name, version, hash)) => {
            println!("published {} {} {}", name, version, hash);
            0
        }
        Err(e) => {
            eprintln!("crips publish: {}", e);
            1
        }
    }
}

fn publish_package(
    pkg_dir: &Path,
    reg_arg: Option<&str>,
) -> Result<(String, String, String), String> {
    let manifest = parse_manifest(&pkg_dir.join("crips.pkg"))?;
    validate_pkg_component(&manifest.name, "package name")?;
    validate_pkg_component(&manifest.version, "package version")?;
    let entry_path = pkg_dir.join(&manifest.entry);
    if !entry_path.is_file() {
        return Err(format!("entry file {} does not exist", entry_path.display()));
    }
    let blob = package_archive(pkg_dir, &manifest)?;
    let parsed_archive = parse_package_archive(&blob, &format!("{}@{}", manifest.name, manifest.version))?;
    let bytes = blob.as_bytes();
    let hash = sha256_hex(bytes);
    let root = registry_root(reg_arg)?;
    let mut entries = load_registry_entries(&root)?;
    if let Some(existing) = entries
        .iter()
        .find(|e| e.name == manifest.name && e.version == manifest.version)
    {
        if existing.hash != hash {
            return Err(format!(
                "package {}@{} is already published with hash {}; refusing to overwrite immutable version",
                manifest.name, manifest.version, existing.hash
            ));
        }
    }
    store_blob(&root, &hash, bytes)?;
    let entry = RegistryEntry {
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        hash: hash.clone(),
        entry: manifest.entry.clone(),
        deps: manifest.deps.clone(),
        file_count: parsed_archive.files.len(),
        bytes: bytes.len() as u64,
    };
    write_registry_version_meta(&root, &entry)?;
    entries.retain(|e| !(e.name == entry.name && e.version == entry.version));
    entries.push(entry);
    save_registry_entries(&root, &entries)?;
    Ok((manifest.name, manifest.version, hash))
}

pub fn cmd_install(args: &[String]) -> i32 {
    let parsed = match parse_reg_args(args) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("crips install: {}", e);
            return 2;
        }
    };
    if parsed.positional.is_empty() {
        eprintln!("usage: crips install <name[@version]> [--registry <dir-or-url>]");
        return 2;
    }
    let (name, version) = parse_package_spec(&parsed.positional[0]);
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("crips install: cannot determine current directory: {}", e);
            return 1;
        }
    };
    let manifest = match parse_manifest(&cwd.join("crips.pkg")) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("crips install: {}", e);
            return 1;
        }
    };
    let root = match registry_root(parsed.registry.as_deref()) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("crips install: {}", e);
            return 1;
        }
    };
    let mut installed = BTreeMap::new();
    let mut log = Vec::new();
    if let Err(e) = install_from_registry(
        &root,
        &cwd,
        &name,
        version.as_deref(),
        &mut installed,
        &mut log,
    ) {
        eprintln!("crips install: {}", e);
        return 1;
    }
    if let Err(e) = merge_lock_deps(&cwd, &manifest, &installed) {
        eprintln!("crips install: {}", e);
        return 1;
    }
    for (n, v, h) in log {
        println!("installed {} {} {}", n, v, h);
    }
    0
}

pub fn cmd_add(args: &[String]) -> i32 {
    let parsed = match parse_reg_args(args) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("crips add: {}", e);
            return 2;
        }
    };
    if parsed.positional.is_empty() {
        eprintln!("usage: crips add <name[@version]> [--registry <dir-or-url>]");
        return 2;
    }
    let (name, version) = parse_package_spec(&parsed.positional[0]);
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("crips add: cannot determine current directory: {}", e);
            return 1;
        }
    };
    let mf_path = cwd.join("crips.pkg");
    let manifest = match parse_manifest(&mf_path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("crips add: {}", e);
            return 1;
        }
    };
    let root = match registry_root(parsed.registry.as_deref()) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("crips add: {}", e);
            return 1;
        }
    };
    let mut installed = BTreeMap::new();
    let mut log = Vec::new();
    if let Err(e) = install_from_registry(
        &root,
        &cwd,
        &name,
        version.as_deref(),
        &mut installed,
        &mut log,
    ) {
        eprintln!("crips add: {}", e);
        return 1;
    }
    let resolved_version = match installed.get(&name) {
        Some((v, _)) => v.clone(),
        None => {
            eprintln!("crips add: internal error: installed package missing from resolution");
            return 1;
        }
    };
    let src = match std::fs::read_to_string(&mf_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("crips add: cannot read {}: {}", mf_path.display(), e);
            return 1;
        }
    };
    let new_src = match update_manifest_dep(&src, &manifest, &name, &resolved_version) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("crips add: {}", e);
            return 1;
        }
    };
    if let Err(e) = atomic_write(&mf_path, new_src.as_bytes()) {
        eprintln!("crips add: {}", e);
        return 1;
    }
    let new_manifest = match parse_manifest(&mf_path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("crips add: {}", e);
            return 1;
        }
    };
    if let Err(e) = merge_lock_deps(&cwd, &new_manifest, &installed) {
        eprintln!("crips add: {}", e);
        return 1;
    }
    for (n, v, h) in log {
        println!("installed {} {} {}", n, v, h);
    }
    println!("added {} {} to crips.pkg", name, resolved_version);
    0
}

pub fn cmd_search(args: &[String]) -> i32 {
    let parsed = match parse_reg_args(args) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("crips search: {}", e);
            return 2;
        }
    };
    let query = parsed.positional.join(" ").to_lowercase();
    let root = match registry_root(parsed.registry.as_deref()) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("crips search: {}", e);
            return 1;
        }
    };
    let entries = match load_registry_entries(&root) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("crips search: {}", e);
            return 1;
        }
    };
    let mut matched: Vec<RegistryEntry> = entries
        .into_iter()
        .filter(|e| {
            if query.is_empty() {
                return true;
            }
            let hay = format!("{}@{} {} {}", e.name, e.version, e.name, e.version).to_lowercase();
            if hay.contains(&query) {
                return true;
            }
            e.deps
                .iter()
                .any(|(n, v)| format!("{}@{}", n, v.as_deref().unwrap_or("*")).to_lowercase().contains(&query))
        })
        .collect();
    matched.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| version_cmp(&a.version, &b.version)));
    if matched.is_empty() {
        println!("no packages found");
        return 0;
    }
    for e in matched {
        println!("{} {} {}", e.name, e.version, e.hash);
    }
    0
}

fn registry_server_rel_path(path: &str) -> Option<PathBuf> {
    let clean = path.split('?').next().unwrap_or(path);
    let p = clean.strip_prefix('/')?;
    if p == "index.sexpr" {
        return Some(PathBuf::from("index.sexpr"));
    }
    let parts: Vec<&str> = p.split('/').collect();
    match parts.as_slice() {
        ["blobs", h] if h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()) => {
            Some(PathBuf::from("blobs").join(h))
        }
        ["packages", n, f] if f.ends_with(".sexpr") => {
            let ver = f.strip_suffix(".sexpr")?;
            validate_pkg_component(n, "package name").ok()?;
            validate_pkg_component(ver, "package version").ok()?;
            Some(PathBuf::from("packages").join(n).join(f))
        }
        _ => None,
    }
}

fn registry_http_response<W: Write + ?Sized>(stream: &mut W, status: u16, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        status,
        reason,
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn token_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn registry_authorized(lines: &[&str], token: Option<&str>) -> bool {
    let want = match token {
        Some(t) if !t.is_empty() => t,
        _ => return true,
    };
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            if k.eq_ignore_ascii_case("authorization") {
                let v = v.trim();
                if let Some(rest) = v.strip_prefix("Bearer ") {
                    return token_eq(rest.as_bytes(), want.as_bytes());
                }
                if let Some(rest) = v.strip_prefix("bearer ") {
                    return token_eq(rest.as_bytes(), want.as_bytes());
                }
            }
        }
    }
    false
}

fn handle_registry_conn<S: Read + Write>(stream: &mut S, dir: &Path, token: Option<&str>) {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    while header_end.is_none() {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                }
            }
            Err(_) => break,
        }
    }
    let he = match header_end {
        Some(x) => x,
        None => return,
    };
    let head = String::from_utf8_lossy(&buf[..he]).to_string();
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut first_parts = first.split_whitespace();
    let method = first_parts.next().unwrap_or("").to_string();
    let path = first_parts.next().unwrap_or("/").to_string();
    let header_lines: Vec<&str> = lines.collect();
    let content_len = header_lines
        .iter()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .next()
        .unwrap_or(0);
    while buf.len() < he + content_len {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }
    let body = &buf[he..buf.len().min(he + content_len)];
    if method == "PUT" && !registry_authorized(&header_lines, token) {
        registry_http_response(stream, 401, b"unauthorized: missing or invalid bearer token");
        return;
    }
    let rel = registry_server_rel_path(&path);
    match (method.as_str(), rel) {
        ("GET", Some(rel)) => {
            let full = dir.join(&rel);
            match std::fs::read(&full) {
                Ok(data) => registry_http_response(stream, 200, &data),
                Err(_) => registry_http_response(stream, 404, b"not found"),
            }
        }
        ("PUT", Some(rel)) => {
            let full = dir.join(&rel);
            if let Some(parent) = full.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match atomic_write(&full, body) {
                Ok(()) => registry_http_response(stream, 200, b"ok"),
                Err(e) => registry_http_response(stream, 400, e.as_bytes()),
            }
        }
        ("GET", None) | ("PUT", None) => registry_http_response(stream, 404, b"not found"),
        _ => registry_http_response(stream, 405, b"method not allowed"),
    }
}

pub fn cmd_serve_registry(args: &[String]) -> i32 {
    let mut dir = PathBuf::from(".crips-registry");
    let mut port: u16 = 8080;
    let mut tls_cert: Option<String> = None;
    let mut tls_key: Option<String> = None;
    let mut token: Option<String> = std::env::var("CRIPS_SERVE_TOKEN").ok().filter(|s| !s.is_empty());
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--port" && i + 1 < args.len() {
            match args[i + 1].parse::<u16>() {
                Ok(p) => port = p,
                Err(_) => {
                    eprintln!("crips serve-registry: invalid port {}", args[i + 1]);
                    return 2;
                }
            }
            i += 2;
        } else if (args[i] == "--token" || args[i] == "--auth-token") && i + 1 < args.len() {
            token = Some(args[i + 1].clone());
            i += 2;
        } else if args[i] == "--tls-cert" && i + 1 < args.len() {
            tls_cert = Some(args[i + 1].clone());
            i += 2;
        } else if args[i] == "--tls-key" && i + 1 < args.len() {
            tls_key = Some(args[i + 1].clone());
            i += 2;
        } else if args[i] == "--bind" && i + 1 < args.len() {
            // Bind address is parsed below as host:port via --addr if present.
            i += 2;
        } else if args[i] == "--addr" && i + 1 < args.len() {
            i += 2;
        } else if !args[i].starts_with("--") {
            dir = PathBuf::from(&args[i]);
            i += 1;
        } else {
            eprintln!("crips serve-registry: unknown option {}", args[i]);
            return 2;
        }
    }
    let acceptor = match (tls_cert, tls_key) {
        (Some(cert), Some(key)) => match crate::tls::TlsAcceptor::new(&cert, &key) {
            Ok(a) => Some(a),
            Err(e) => {
                eprintln!("crips serve-registry: {}", e);
                return 1;
            }
        },
        (None, None) => None,
        _ => {
            eprintln!("crips serve-registry: --tls-cert and --tls-key must be supplied together");
            return 2;
        }
    };
    let bind_override = args
        .windows(2)
        .find(|w| w[0] == "--addr")
        .map(|w| w[1].clone());
    let addr = bind_override.unwrap_or_else(|| format!("127.0.0.1:{}", port));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("crips serve-registry: cannot create {}: {}", dir.display(), e);
        return 1;
    }
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("crips serve-registry: cannot bind {}: {}", addr, e);
            return 1;
        }
    };
    let local = listener.local_addr().map(|a| a.to_string()).unwrap_or(addr);
    let scheme = if acceptor.is_some() { "https" } else { "http" };
    let auth_note = if token.is_some() { " (write auth enabled)" } else { "" };
    println!("serving registry at {}://{} ({}){}", scheme, local, dir.display(), auth_note);
    let _ = std::io::stdout().flush();
    for conn in listener.incoming() {
        let mut stream = match conn {
            Ok(s) => s,
            Err(_) => continue,
        };
        if let Some(acc) = &acceptor {
            match acc.accept(stream) {
                Ok(mut tls_stream) => handle_registry_conn(&mut tls_stream, &dir, token.as_deref()),
                Err(e) => eprintln!("crips serve-registry: TLS handshake failed: {}", e),
            }
        } else {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
            handle_registry_conn(&mut stream, &dir, token.as_deref());
        }
    }
    0
}

// ----------------------------------------------------------------------
// Manifest editing for `crips add`
// ----------------------------------------------------------------------

fn find_form_anywhere(src: &str, target: &str) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut in_str = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => {
                in_str = true;
                i += 1;
            }
            b';' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'(' => {
                let start = i;
                let mut j = i + 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                let ns = j;
                while j < bytes.len()
                    && !bytes[j].is_ascii_whitespace()
                    && bytes[j] != b'('
                    && bytes[j] != b')'
                {
                    j += 1;
                }
                if ns < j && &src[ns..j] == target {
                    return Some(start);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn find_matching_paren(src: &str, open: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut i = open;
    let mut depth = 0i32;
    let mut in_str = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b';' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn render_deps_form(deps: &[(String, Option<String>)], indent: &str) -> String {
    let mut s = format!("{}(deps", indent);
    if deps.is_empty() {
        s.push(')');
        return s;
    }
    for (n, v) in deps {
        s.push_str(&format!("\n{}  (dep {}", indent, sexpr_quote(n)));
        if let Some(ver) = v {
            s.push_str(&format!(" (version {})", sexpr_quote(ver)));
        }
        s.push(')');
    }
    s.push_str(&format!("\n{})", indent));
    s
}

fn update_manifest_dep(
    src: &str,
    manifest: &Manifest,
    name: &str,
    version: &str,
) -> Result<String, String> {
    let mut deps = manifest.deps.clone();
    if let Some(d) = deps.iter_mut().find(|d| d.0 == name) {
        d.1 = Some(version.to_string());
    } else {
        deps.push((name.to_string(), Some(version.to_string())));
    }
    if let Some(start) = find_form_anywhere(src, "deps") {
        let close = find_matching_paren(src, start)
            .ok_or_else(|| "unbalanced (deps ...) in crips.pkg".to_string())?;
        let line_start = src[..start].rfind('\n').map(|x| x + 1).unwrap_or(0);
        let indent: String = src[line_start..start]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let replacement = render_deps_form(&deps, &indent);
        return Ok(format!("{}{}{}", &src[..start], replacement, &src[close + 1..]));
    }
    let pkg_start = find_form_anywhere(src, "package")
        .ok_or_else(|| "crips.pkg has no (package ...) form".to_string())?;
    let pkg_close = find_matching_paren(src, pkg_start)
        .ok_or_else(|| "unbalanced (package ...) in crips.pkg".to_string())?;
    let deps_form = render_deps_form(&deps, "  ");
    let mut out = String::new();
    out.push_str(&src[..pkg_close]);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&deps_form);
    out.push('\n');
    out.push_str(&src[pkg_close..]);
    Ok(out)
}

// ----------------------------------------------------------------------
// Profile and doc-check tooling
// ----------------------------------------------------------------------

fn rd_u16(data: &[u8], off: usize, le: bool) -> Option<u16> {
    let b: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
    Some(if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
}

fn rd_u32(data: &[u8], off: usize, le: bool) -> Option<u32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
}

fn rd_u64(data: &[u8], off: usize, le: bool) -> Option<u64> {
    let b: [u8; 8] = data.get(off..off + 8)?.try_into().ok()?;
    Some(if le { u64::from_le_bytes(b) } else { u64::from_be_bytes(b) })
}

fn elf_sections(data: &[u8]) -> Vec<(String, u64)> {
    if data.len() < 16 || &data[0..4] != b"\x7fELF" {
        return Vec::new();
    }
    let class = data[4];
    let le = data[5] == 1;
    let (shoff, shentsize, shnum, shstrndx) = if class == 2 {
        (
            match rd_u64(data, 0x28, le) {
                Some(v) => v as usize,
                None => return Vec::new(),
            },
            rd_u16(data, 0x3a, le).unwrap_or(0) as usize,
            rd_u16(data, 0x3c, le).unwrap_or(0) as usize,
            rd_u16(data, 0x3e, le).unwrap_or(0) as usize,
        )
    } else if class == 1 {
        (
            rd_u32(data, 0x20, le).unwrap_or(0) as usize,
            rd_u16(data, 0x2e, le).unwrap_or(0) as usize,
            rd_u16(data, 0x30, le).unwrap_or(0) as usize,
            rd_u16(data, 0x32, le).unwrap_or(0) as usize,
        )
    } else {
        return Vec::new();
    };
    if shentsize == 0 || shnum == 0 || shstrndx >= shnum {
        return Vec::new();
    }
    let section_offset_size = |idx: usize| -> Option<(usize, usize)> {
        let base = shoff.checked_add(idx.checked_mul(shentsize)?)?;
        if class == 2 {
            let off = rd_u64(data, base + 24, le)? as usize;
            let size = rd_u64(data, base + 32, le)? as usize;
            Some((off, size))
        } else {
            let off = rd_u32(data, base + 16, le)? as usize;
            let size = rd_u32(data, base + 20, le)? as usize;
            Some((off, size))
        }
    };
    let (str_off, str_size) = match section_offset_size(shstrndx) {
        Some(x) => x,
        None => return Vec::new(),
    };
    if str_off >= data.len() || str_size == 0 || str_off + str_size > data.len() {
        return Vec::new();
    }
    let strtab = &data[str_off..str_off + str_size];
    let mut out = Vec::new();
    for idx in 0..shnum {
        let base = match shoff.checked_add(idx * shentsize) {
            Some(b) if b + shentsize <= data.len() => b,
            _ => break,
        };
        let name_off = rd_u32(data, base, le).unwrap_or(0) as usize;
        let (off, size) = match section_offset_size(idx) {
            Some(x) => x,
            None => continue,
        };
        let _ = off;
        if name_off >= strtab.len() {
            continue;
        }
        let end = strtab[name_off..]
            .iter()
            .position(|&b| b == 0)
            .map(|p| name_off + p)
            .unwrap_or(strtab.len());
        let name = String::from_utf8_lossy(&strtab[name_off..end]).to_string();
        if !name.is_empty() && size > 0 {
            out.push((name, size as u64));
        }
    }
    out
}

pub fn cmd_profile(
    args: &[String],
    build_native: &dyn Fn(&str, &str) -> Result<PathBuf, i32>,
) -> i32 {
    if args.is_empty() {
        eprintln!("usage: crips profile <file.crips> [--runs N]");
        return 2;
    }
    let mut runs = 5usize;
    let mut entry: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--runs" && i + 1 < args.len() {
            runs = args[i + 1].parse().unwrap_or(5);
            i += 2;
        } else if let Some(v) = args[i].strip_prefix("--runs=") {
            runs = v.parse().unwrap_or(5);
            i += 1;
        } else if args[i].starts_with('-') {
            eprintln!("crips profile: unknown option {}", args[i]);
            return 2;
        } else if entry.is_none() {
            entry = Some(args[i].clone());
            i += 1;
        } else {
            eprintln!("crips profile: unexpected argument {}", args[i]);
            return 2;
        }
    }
    let entry = match entry {
        Some(e) => e,
        None => {
            eprintln!("usage: crips profile <file.crips> [--runs N]");
            return 2;
        }
    };
    if runs == 0 {
        runs = 1;
    }
    let build_dir = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".crips-build");
    if let Err(e) = std::fs::create_dir_all(&build_dir) {
        eprintln!("crips profile: cannot create build directory: {}", e);
        return 1;
    }
    let bin = build_dir.join("profile-run");
    let out = bin.to_string_lossy().to_string();
    if let Err(c) = build_native(&entry, &out) {
        return c;
    }
    let data = std::fs::read(&bin).unwrap_or_default();
    let total = data.len() as u64;
    println!("profile {}: binary {} ({} bytes)", entry, bin.display(), total);
    let sections = elf_sections(&data);
    if sections.is_empty() {
        println!("  sections: (not an ELF binary)");
    } else {
        println!("  sections:");
        for (name, size) in sections {
            println!("    {} {} bytes", name, size);
        }
    }
    let mut times = Vec::new();
    for r in 0..(runs + 1) {
        let t0 = Instant::now();
        match Command::new(&bin).output() {
            Ok(o) => {
                if !o.status.success() {
                    eprintln!("crips profile: run failed: {}", String::from_utf8_lossy(&o.stderr));
                    return 1;
                }
            }
            Err(e) => {
                eprintln!("crips profile: cannot execute: {}", e);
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
    println!(
        "profile {}: median {:.3} ms, mean {:.3} ms, min {:.3} ms ({} runs)",
        entry, median, mean, min, runs
    );
    0
}

fn extract_markdown_blocks(src: &str) -> Vec<(usize, String, String)> {
    let mut out = Vec::new();
    let mut in_block = false;
    let mut lang = String::new();
    let mut start = 0usize;
    let mut body = String::new();
    for (idx, line) in src.lines().enumerate() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("```") {
            if !in_block {
                in_block = true;
                lang = rest
                    .trim()
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_lowercase();
                start = idx + 2;
                body.clear();
            } else {
                out.push((start, lang.clone(), std::mem::take(&mut body)));
                in_block = false;
            }
        } else if in_block {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

fn compile_doc_example(label: &str, block: &str) -> Result<ProgramInfo, String> {
    let forms = crate::sexpr::read_all(block, label)?;
    if forms.is_empty() {
        return compile_source_checked(label, block);
    }
    let has_set = forms.iter().any(|f| f.head_atom() == Some("set"));
    if has_set {
        return compile_source_checked(label, block);
    }
    let decl_heads = [
        "blueprint",
        "cane",
        "unsafe-cane",
        "contract",
        "implement",
        "const",
        "static",
        "test",
        "extern",
        "macro",
        "use",
    ];
    let all_decls = forms
        .iter()
        .all(|f| f.head_atom().map(|h| decl_heads.contains(&h)).unwrap_or(false));
    let src = if all_decls {
        format!("(set DocExample\n{})\n", block)
    } else {
        let indented = block
            .lines()
            .map(|l| format!("      {}", l))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "(set DocExample\n  (export main)\n  (cane main () -> _\n    (do\n{}\n)))\n",
            indented
        )
    };
    compile_source_checked(label, &src)
}

pub fn cmd_doc_check(file: &str) -> i32 {
    let path = Path::new(file);
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("crips doc: cannot read {}: {}", file, e);
            return 1;
        }
    };
    let blocks = extract_markdown_blocks(&src);
    let mut checked = 0usize;
    let mut failed = 0usize;
    for (line, lang, body) in blocks {
        if !matches!(lang.as_str(), "scheme" | "crips" | "scm" | "lisp") {
            continue;
        }
        if body.trim().is_empty() {
            continue;
        }
        checked += 1;
        let label = format!("{}:{}", file, line);
        match compile_doc_example(&label, &body) {
            Ok(prog) => {
                let mut bad = false;
                for d in &prog.diagnostics {
                    if d.level == Level::Error {
                        eprintln!("{}", d.render());
                        bad = true;
                    }
                }
                if bad {
                    println!("doc check: {} FAILED", label);
                    failed += 1;
                } else {
                    println!("doc check: {} ok", label);
                }
            }
            Err(e) => {
                eprintln!("doc check: {}: {}", label, e);
                println!("doc check: {} FAILED", label);
                failed += 1;
            }
        }
    }
    println!("doc check: {} passed, {} failed", checked - failed, failed);
    if failed > 0 { 1 } else { 0 }
}
