//! Source loading: entry file, imports, embedded prelude/stdlib.

use crate::ast::{parse_set_from_sexps, parse_source, FileAst};
use crate::check::{check_files, ProgramInfo, PRELUDE_SRC};
use crate::expand::expand_files;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub struct LoadedSources {
    pub files: Vec<(String, String)>, // (display name, source)
    pub entry_idx: usize,
}

fn push_vendor_roots(base: &Path, roots: &mut Vec<PathBuf>) {
    let vendor = base.join(".crips").join("vendor");
    if let Ok(rd) = std::fs::read_dir(&vendor) {
        let mut deps: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .filter(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| !n.starts_with('.'))
                    .unwrap_or(false)
            })
            .collect();
        deps.sort();
        for dep in deps {
            roots.push(dep.join("lib"));
            roots.push(dep.join("src"));
            roots.push(dep.join("sets"));
            roots.push(dep);
        }
    }
}

pub fn lib_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("CRIPS_HOME") {
        dirs.push(PathBuf::from(home).join("lib"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // target/release/crips -> compiler/target/release -> project root
            for up in [2usize, 3, 4] {
                let mut p = dir.to_path_buf();
                for _ in 0..up {
                    p = p.parent().map(|x| x.to_path_buf()).unwrap_or(p);
                }
                dirs.push(p.join("lib"));
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("lib"));
        dirs.push(cwd.join("compiler").join("lib"));
        push_vendor_roots(&cwd, &mut dirs);
    }
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("lib"));
    dirs
}

fn find_set_file(set_name: &str, near: &Path) -> Option<PathBuf> {
    let mut names: Vec<String> = Vec::new();
    let rel = set_name.replace('.', "/");
    names.push(format!("{}.crips", set_name));
    names.push(format!("{}.crips", rel));
    if let Some(last) = set_name.rsplit('.').next() {
        names.push(format!("{}.crips", last));
        names.push(format!("{}/mod.crips", rel));
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(dir) = near.parent() {
        roots.push(dir.to_path_buf());
        roots.push(dir.join("lib"));
        roots.push(dir.join("sets"));
    }
    // Walk up from the entry so package-root lib/src/sets and vendored
    // dependencies (`.crips/vendor/<name>-<version>/lib`) are resolvable.
    let mut cur = if near.is_dir() {
        Some(near.to_path_buf())
    } else {
        near.parent().map(|p| p.to_path_buf())
    };
    while let Some(dir) = cur {
        roots.push(dir.join("lib"));
        roots.push(dir.join("src"));
        roots.push(dir.join("sets"));
        roots.push(dir.clone());
        push_vendor_roots(&dir, &mut roots);
        cur = dir.parent().map(|p| p.to_path_buf());
    }
    roots.extend(lib_dirs());
    // also the project lib directory next to this crate
    roots.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("lib"));
    for root in &roots {
        for n in &names {
            let p = root.join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn extract_uses(src: &str, file: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(forms) = parse_source(file, src) {
        for f in &forms {
            if f.head_atom() == Some("set") {
                if let Some(items) = f.items() {
                    for it in items.iter().skip(2) {
                        if it.head_atom() == Some("use") {
                            if let Some(ui) = it.items() {
                                if let Some(atom) = ui.get(1).and_then(|x| x.as_atom()) {
                                    out.push(atom.to_string());
                                }
                            }
                        }
                    }
                }
            } else if f.head_atom() == Some("use") {
                if let Some(ui) = f.items() {
                    if let Some(atom) = ui.get(1).and_then(|x| x.as_atom()) {
                        out.push(atom.to_string());
                    }
                }
            }
        }
    }
    out
}

fn set_name_of(src: &str, file: &str) -> Option<String> {
    let forms = parse_source(file, src).ok()?;
    if forms.len() == 1 && forms[0].head_atom() == Some("set") {
        forms[0].items()?.get(1)?.as_atom().map(|s| s.to_string())
    } else {
        Some("Main".to_string())
    }
}

pub fn load_program(entry: &str) -> Result<LoadedSources, String> {
    let entry_path = PathBuf::from(entry);
    let entry_src = std::fs::read_to_string(&entry_path)
        .map_err(|e| format!("cannot read {}: {}", entry, e))?;
    let entry_set = set_name_of(&entry_src, entry).unwrap_or_else(|| "Main".into());
    let mut files: Vec<(String, String)> = Vec::new();
    let mut seen_sets: HashMap<String, String> = HashMap::new();
    let mut stack: HashSet<String> = HashSet::new();
    let use_prelude = entry_set != "Prelude";
    if use_prelude {
        files.push(("Prelude.crips".to_string(), PRELUDE_SRC.to_string()));
        seen_sets.insert("Prelude".to_string(), "Prelude.crips".to_string());
    }
    let mut entry_idx = 0usize;
    fn visit(
        path: &Path,
        display: &str,
        src: String,
        files: &mut Vec<(String, String)>,
        seen_sets: &mut HashMap<String, String>,
        stack: &mut HashSet<String>,
        entry_idx: &mut usize,
        is_entry: bool,
    ) -> Result<(), String> {
        let set_name = set_name_of(&src, display).unwrap_or_else(|| "Main".into());
        if let Some(prev) = seen_sets.get(&set_name) {
            if !is_entry {
                return Ok(());
            }
            if prev != display {
                return Err(format!("set '{}' is defined in both {} and {}", set_name, prev, display));
            }
        }
        seen_sets.insert(set_name.clone(), display.to_string());
        if !stack.insert(set_name.clone()) {
            return Err(format!("import cycle involving set '{}'", set_name));
        }
        let uses = extract_uses(&src, display);
        let idx = files.len();
        files.push((display.to_string(), src));
        if is_entry {
            *entry_idx = idx;
        }
        for u in uses {
            if u == set_name {
                continue;
            }
            if seen_sets.contains_key(&u) {
                continue;
            }
            match find_set_file(&u, path) {
                Some(p) => {
                    let s = std::fs::read_to_string(&p)
                        .map_err(|e| format!("cannot read {}: {}", p.display(), e))?;
                    visit(&p, &p.display().to_string(), s, files, seen_sets, stack, entry_idx, false)?;
                }
                None => {
                    return Err(format!("cannot find set '{}' (used by {})", u, display));
                }
            }
        }
        stack.remove(&set_name);
        Ok(())
    }
    visit(&entry_path, &entry_path.display().to_string(), entry_src, &mut files, &mut seen_sets, &mut stack, &mut entry_idx, true)?;
    Ok(LoadedSources { files, entry_idx })
}

pub fn compile_entry(entry: &str) -> Result<ProgramInfo, String> {
    let loaded = load_program(entry)?;
    let expanded = expand_files(loaded.files)?;
    let mut asts: Vec<FileAst> = Vec::new();
    for (name, forms) in expanded {
        asts.push(parse_set_from_sexps(&name, forms)?);
    }
    Ok(check_files(asts))
}

pub fn compile_source(name: &str, src: &str) -> Result<ProgramInfo, String> {
    let mut files: Vec<(String, String)> = Vec::new();
    if !src.contains("(set Prelude") {
        files.push(("Prelude.crips".to_string(), PRELUDE_SRC.to_string()));
    }
    files.push((name.to_string(), src.to_string()));
    let expanded = expand_files(files)?;
    let mut asts = Vec::new();
    for (n, forms) in expanded {
        asts.push(parse_set_from_sexps(&n, forms)?);
    }
    Ok(check_files(asts))
}
