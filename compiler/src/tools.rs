//! Performance tools: benchmark and binary profile.

use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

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
