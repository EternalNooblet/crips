#!/usr/bin/env node
// Deterministic seeded FFI-binding fuzzer with native + interpreter oracles.
//
// Generates random crips programs that declare `extern "c"` bindings to the
// runtime's FFI-safe primitives (Cell, Arena, Text channel, shared/weak refcount)
// with Int/Bool/Text arguments and returns, compiles them natively, runs both the
// native binary and the interpreter, and compares both outputs to a JS oracle.
//
// Usage:
//   node tests/fuzz/ffi_fuzz.mjs [--seed N] [--count N]
//                                [--timeout-ms N] [--keep] [--verbose]
// Defaults: seed=20261224, count=24, timeout=8000ms (max count 64).

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), "..", "..");
const BIN = process.env.CRIPS_BIN || path.join(ROOT, "compiler", "target", "debug", "crips");
const WORK_ROOT = path.join(ROOT, "tests", "fuzz", ".work-ffi");

function parseArgs(argv) {
  const opts = { seed: 20261224, count: 24, timeoutMs: 8000, keep: false, verbose: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--seed") opts.seed = Number(argv[++i]);
    else if (a === "--count") opts.count = Number(argv[++i]);
    else if (a === "--timeout-ms") opts.timeoutMs = Number(argv[++i]);
    else if (a === "--keep") opts.keep = true;
    else if (a === "--verbose") opts.verbose = true;
    else throw new Error(`unknown argument ${a}`);
  }
  if (!Number.isInteger(opts.seed)) throw new Error("--seed must be an integer");
  if (!Number.isInteger(opts.count) || opts.count < 1 || opts.count > 64) {
    throw new Error("--count must be an integer in 1..64");
  }
  if (!Number.isInteger(opts.timeoutMs) || opts.timeoutMs < 100 || opts.timeoutMs > 60000) {
    throw new Error("--timeout-ms must be an integer in 100..60000");
  }
  return opts;
}

function makeRng(seed) {
  let t = (seed >>> 0) || 0x9e3779b9;
  return () => {
    t += 0x6d2b79f5;
    let r = Math.imul(t ^ (t >>> 15), 1 | t);
    r ^= r + Math.imul(r ^ (r >>> 7), 61 | r);
    return ((r ^ (r >>> 14)) >>> 0) / 4294967296;
  };
}

function pick(rng, xs) {
  return xs[Math.floor(rng() * xs.length)];
}

function randInt(rng) {
  // Keep values well inside signed 64-bit and decimal formatting stable.
  let t = (rng() * 0xffffffff) >>> 0;
  const v = t % 2000000 - 1000000;
  return v === -0 ? 0 : v;
}

function cripsStr(s) {
  let out = '"';
  for (const ch of s) {
    if (ch === "\\") out += "\\\\";
    else if (ch === '"') out += '\\"';
    else if (ch === "\n") out += "\\n";
    else out += ch;
  }
  return out + '"';
}

function randText(rng, idx) {
  const alphabet = "abcdefghijklmnopqrstuvwxyz0123456789_-:\\\"";
  const len = 1 + Math.floor(rng() * 14);
  let s = `t${idx}:`;
  for (let i = 0; i < len; i++) s += alphabet[Math.floor(rng() * alphabet.length)];
  return s;
}

function generateCell(rng, set) {
  const lines = [];
  const expected = [];
  const ops = [];
  const c0 = randInt(rng);
  const c1 = randInt(rng);
  lines.push(`    (let c0 (unsafe (crips_cell_new ${c0})))`);
  lines.push(`    (let c1 (unsafe (crips_cell_new ${c1})))`);
  let v0 = c0;
  let v1 = c1;
  lines.push(`    (println (format "init=~a/~a" (unsafe (crips_cell_get c0)) (unsafe (crips_cell_get c1))))`);
  expected.push(`init=${v0}/${v1}`);
  const count = 6 + Math.floor(rng() * 7);
  for (let i = 0; i < count; i++) {
    const which = rng() < 0.5 ? 0 : 1;
    const target = which === 0 ? "c0" : "c1";
    if (rng() < 0.55) {
      const v = randInt(rng);
      lines.push(`    (unsafe (crips_cell_set ${target} ${v}))`);
      if (which === 0) v0 = v;
      else v1 = v;
      ops.push(`set${which}`);
    } else {
      lines.push(`    (println (format "g=~a" (unsafe (crips_cell_get ${target}))))`);
      expected.push(`g=${which === 0 ? v0 : v1}`);
      ops.push(`get${which}`);
    }
  }
  lines.push(`    (println (format "final=~a/~a" (unsafe (crips_cell_get c0)) (unsafe (crips_cell_get c1))))`);
  expected.push(`final=${v0}/${v1}`);
  return {
    source: `(set ${set}
  (export main)
  (extern "c" crips_cell_new ((v Int)) -> Int)
  (extern "c" crips_cell_get ((h Int)) -> Int)
  (extern "c" crips_cell_set ((h Int) (v Int)) -> Bool)

  (cane main () -> ()
${lines.join("\n")}))\n`,
    expected,
    note: `cell ops=${ops.join(",")}`,
  };
}

function generateArena(rng, set) {
  const lines = [];
  const expected = [];
  lines.push("    (let a (unsafe (crips_arena_new)))");
  let arr = [];
  const pushes = 1 + Math.floor(rng() * 8);
  for (let i = 0; i < pushes; i++) {
    const v = randInt(rng);
    lines.push(`    (let i${i} (unsafe (crips_arena_push a ${v})))`);
    arr.push(v);
    lines.push(`    (println (format "p${i}=~a" i${i}))`);
    expected.push(`p${i}=${i}`);
  }
  lines.push(`    (println (format "len=~a" (unsafe (crips_arena_len a))))`);
  expected.push(`len=${arr.length}`);
  for (let i = 0; i < 3; i++) {
    const idx = Math.floor(rng() * arr.length);
    const v = randInt(rng);
    lines.push(`    (println (format "set${i}=~a" (if (unsafe (crips_arena_set a ${idx} ${v})) 1 0)))`);
    arr[idx] = v;
    expected.push(`set${i}=1`);
  }
  const badIdx = arr.length + 1 + Math.floor(rng() * 5);
  lines.push(`    (println (format "bad=~a" (if (unsafe (crips_arena_set a ${badIdx} 99)) 1 0)))`);
  expected.push("bad=0");
  for (let i = 0; i < arr.length; i++) {
    lines.push(`    (println (format "a${i}=~a" (unsafe (crips_arena_get a ${i}))))`);
    expected.push(`a${i}=${arr[i]}`);
  }
  lines.push(`    (unsafe (crips_arena_clear a))`);
  lines.push(`    (println (format "cleared=~a" (unsafe (crips_arena_len a))))`);
  expected.push("cleared=0");
  return {
    source: `(set ${set}
  (export main)
  (extern "c" crips_arena_new () -> Int)
  (extern "c" crips_arena_push ((h Int) (v Int)) -> Int)
  (extern "c" crips_arena_get ((h Int) (idx Int)) -> Int)
  (extern "c" crips_arena_set ((h Int) (idx Int) (v Int)) -> Bool)
  (extern "c" crips_arena_len ((h Int)) -> Int)
  (extern "c" crips_arena_clear ((h Int)) -> Bool)

  (cane main () -> ()
${lines.join("\n")}))\n`,
    expected,
    note: `arena n=${arr.length}`,
  };
}

function generateTextShared(rng, set) {
  const lines = [];
  const expected = [];
  lines.push("    (let ch (unsafe (crips_chan_text_new)))");
  const n = 2 + Math.floor(rng() * 5);
  const texts = [];
  for (let i = 0; i < n; i++) {
    const t = randText(rng, i);
    texts.push(t);
    lines.push(`    (println (format "send${i}=~a" (if (unsafe (crips_chan_text_send ch ${cripsStr(t)})) 1 0)))`);
    expected.push(`send${i}=1`);
  }
  // Receive in a second order when even, otherwise FIFO.
  const order = Array.from({ length: n }, (_, i) => i);
  if (n % 2 === 0) order.reverse();
  for (let k = 0; k < order.length; k++) {
    // Text channels are FIFO, so the oracle follows FIFO regardless of loop index.
    lines.push(`    (println (format "recv${k}=~a" (unsafe (crips_chan_text_recv ch))))`);
    expected.push(`recv${k}=${texts[k]}`);
  }
  const v = randInt(rng);
  lines.push(`    (let s (unsafe (crips_shared_i64_new ${v})))`);
  lines.push(`    (let s2 (unsafe (crips_shared_i64_clone s)))`);
  lines.push(`    (let w (unsafe (crips_shared_i64_downgrade s)))`);
  lines.push(`    (println (format "shared=~a/~a/~a" (unsafe (crips_shared_i64_get s2)) (unsafe (crips_shared_i64_strong s)) (unsafe (crips_shared_i64_weak_count w))))`);
  expected.push(`shared=${v}/2/1`);
  lines.push(`    (let u (unsafe (crips_shared_i64_upgrade w)))`);
  lines.push(`    (println (format "up=~a" (if (> u 0) 1 0)))`);
  expected.push("up=1");
  lines.push(`    (println (format "drop-u=~a" (if (unsafe (crips_shared_i64_drop u)) 1 0)))`);
  expected.push("drop-u=0");
  lines.push(`    (println (format "drop-s2=~a" (if (unsafe (crips_shared_i64_drop s2)) 1 0)))`);
  expected.push("drop-s2=0");
  lines.push(`    (println (format "drop-s=~a" (if (unsafe (crips_shared_i64_drop s)) 1 0)))`);
  expected.push("drop-s=1");
  lines.push(`    (println (format "dead-up=~a" (unsafe (crips_shared_i64_upgrade w))))`);
  expected.push("dead-up=0");
  lines.push(`    (println (format "weak-drop=~a" (if (unsafe (crips_shared_i64_weak_drop w)) 1 0)))`);
  expected.push("weak-drop=1");
  return {
    source: `(set ${set}
  (export main)
  (extern "c" crips_chan_text_new () -> Int)
  (extern "c" crips_chan_text_send ((h Int) (value Text)) -> Bool)
  (extern "c" crips_chan_text_recv ((h Int)) -> Text)
  (extern "c" crips_shared_i64_new ((v Int)) -> Int)
  (extern "c" crips_shared_i64_clone ((h Int)) -> Int)
  (extern "c" crips_shared_i64_get ((h Int)) -> Int)
  (extern "c" crips_shared_i64_strong ((h Int)) -> Int)
  (extern "c" crips_shared_i64_drop ((h Int)) -> Bool)
  (extern "c" crips_shared_i64_downgrade ((h Int)) -> Int)
  (extern "c" crips_shared_i64_upgrade ((h Int)) -> Int)
  (extern "c" crips_shared_i64_weak_count ((h Int)) -> Int)
  (extern "c" crips_shared_i64_weak_drop ((h Int)) -> Bool)

  (cane main () -> ()
${lines.join("\n")}))\n`,
    expected,
    note: `text n=${n} reversed-order=${n % 2 === 0}`,
  };
}

function makeCase(seed, idx) {
  const rng = makeRng((seed ^ (idx * 0x9e3779b9)) >>> 0);
  const set = `FfiFuzz_${Math.abs(seed) % 100000}_${idx}`;
  const fam = idx % 3;
  if (fam === 0) return generateCell(rng, set);
  if (fam === 1) return generateArena(rng, set);
  return generateTextShared(rng, set);
}

function runWithTimeout(cmd, args, opts, timeoutMs) {
  const r = spawnSync(cmd, args, { ...opts, encoding: "utf8", timeout: timeoutMs });
  return r;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (!fs.existsSync(BIN)) {
    console.error(`ffi_fuzz: missing compiler binary ${BIN}`);
    process.exit(1);
  }
  fs.mkdirSync(WORK_ROOT, { recursive: true });
  let passed = 0;
  let failed = 0;
  for (let i = 0; i < opts.count; i++) {
    const c = makeCase(opts.seed, i);
    const dir = path.join(WORK_ROOT, `case-${i}`);
    fs.rmSync(dir, { recursive: true, force: true });
    fs.mkdirSync(dir, { recursive: true });
    const src = path.join(dir, "main.crips");
    const bin = path.join(dir, "main.bin");
    fs.writeFileSync(src, c.source);
    const expected = c.expected.join("\n") + "\n";

    const build = runWithTimeout(BIN, ["build", "main.crips", "-o", "main.bin"], { cwd: dir }, opts.timeoutMs);
    if (build.status !== 0) {
      console.error(`ffi_fuzz: case ${i} (${c.note}) build failed`);
      console.error(build.stderr || build.stdout || build.error);
      failed++;
      continue;
    }
    const native = runWithTimeout(bin, [], { cwd: dir }, opts.timeoutMs);
    const interp = runWithTimeout(BIN, ["run", "--interp", "main.crips"], { cwd: dir }, opts.timeoutMs);
    let ok = true;
    if (native.status !== 0 || native.stdout !== expected) {
      ok = false;
      console.error(`ffi_fuzz: case ${i} (${c.note}) native mismatch/status=${native.status}`);
      console.error(`expected:\n${expected}actual:\n${native.stdout}${native.stderr}`);
    }
    if (interp.status !== 0 || interp.stdout !== expected) {
      ok = false;
      console.error(`ffi_fuzz: case ${i} (${c.note}) interp mismatch/status=${interp.status}`);
      console.error(`expected:\n${expected}actual:\n${interp.stdout}${interp.stderr}`);
    }
    if (ok) {
      passed++;
      if (opts.verbose) console.log(`ok case ${i} (${c.note})`);
    } else {
      failed++;
    }
    if (!opts.keep) fs.rmSync(dir, { recursive: true, force: true });
  }
  if (!opts.keep) fs.rmSync(WORK_ROOT, { recursive: true, force: true });
  console.log(`ffi_fuzz: ${failed === 0 ? "OK" : "FAIL"} seed=${opts.seed} count=${opts.count} passed=${passed} failed=${failed}`);
  process.exit(failed === 0 ? 0 : 1);
}

main();
