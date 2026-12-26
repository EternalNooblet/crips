// Measures crips against the recorded Blood and Rust baselines.
// Usage: node benchmarks/measure_crips.mjs [--runs N]
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), "..");
const runsIdx = process.argv.indexOf("--runs");
const RUNS = runsIdx >= 0 ? parseInt(process.argv[runsIdx + 1], 10) : 7;
const names = ["fib", "sieve", "mandelbrot", "matmul", "text"];
const expected = {
  fib: "9227465",
  sieve: "664579",
  mandelbrot: "58231414",
  matmul: "329107716048",
  text: "1581327011706",
};
const selfCompiler = path.join(root, "build/cripsc2");
const compiler = process.env.CRIPS_COMPILER
  || (fs.existsSync(selfCompiler) ? selfCompiler : path.join(root, "compiler-rust/target/release/crips"));
const outDir = path.join(root, "benchmarks/out");
const binDir = path.join(root, "benchmarks/target/crips");
fs.mkdirSync(outDir, { recursive: true });
fs.mkdirSync(binDir, { recursive: true });

function median(xs) {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
}

const result = {
  schema: 1,
  language: "crips",
  compiler: execFileSync(compiler, ["--version"]).toString().trim(),
  clang: execFileSync("clang", ["--version"]).toString().split("\n")[0].trim(),
  runs: RUNS,
  warmup: 1,
  flags: "-O3 -march=native -flto -fuse-ld=lld -s -fno-stack-protector -fno-asynchronous-unwind-tables -fno-unwind-tables -pthread -w -falign-functions=64 -fno-plt",
  workloads: {},
};

for (const name of names) {
  const src = path.join(root, "benchmarks/crips", name + ".crips");
  const bin = path.join(binDir, name);
  // Clean build for compile timing.
  try { fs.rmSync(bin, { force: true }); } catch {}
  const t0 = process.hrtime.bigint();
  execFileSync(compiler, ["build", src, "-o", bin], { stdio: "pipe" });
  const compileMs = Number(process.hrtime.bigint() - t0) / 1e6;
  const size = fs.statSync(bin).size;
  const checksum = execFileSync(bin).toString().trim();
  if (checksum !== expected[name]) {
    throw new Error(`${name}: checksum ${checksum} != ${expected[name]}`);
  }
  const times = [];
  for (let i = 0; i < RUNS + 1; i++) {
    const t = process.hrtime.bigint();
    const out = execFileSync(bin).toString().trim();
    const ms = Number(process.hrtime.bigint() - t) / 1e6;
    if (out !== expected[name]) throw new Error(`${name}: output changed`);
    if (i > 0) times.push(ms);
  }
  result.workloads[name] = {
    checksum,
    median_ms: +median(times).toFixed(3),
    min_ms: +Math.min(...times).toFixed(3),
    max_ms: +Math.max(...times).toFixed(3),
    runs_ms: times.map((x) => +x.toFixed(3)),
    binary_bytes: size,
    compile_ms: +compileMs.toFixed(1),
  };
  console.log(
    `${name.padEnd(11)} median ${result.workloads[name].median_ms.toFixed(2).padStart(7)} ms  size ${String(size).padStart(5)} B  compile ${compileMs.toFixed(1).padStart(6)} ms  checksum ${checksum}`
  );
}

fs.writeFileSync(path.join(outDir, "baseline-crips.json"), JSON.stringify(result, null, 2) + "\n");

// Comparison with baselines
const blood = JSON.parse(fs.readFileSync(path.join(outDir, "baseline-blood.json"), "utf8"));
const rust = JSON.parse(fs.readFileSync(path.join(outDir, "baseline-rust.json"), "utf8"));
const rows = names.map((n) => {
  const c = result.workloads[n];
  const b = blood.workloads[n];
  const r = rust.workloads[n];
  return {
    name: n,
    crips_ms: c.median_ms,
    blood_ms: b.median_ms,
    rust_ms: r.median_ms,
    vs_blood: b.median_ms / c.median_ms,
    vs_rust: r.median_ms / c.median_ms,
    crips_bytes: c.binary_bytes,
    blood_bytes: b.binary_bytes,
    rust_bytes: r.binary_bytes,
    crips_compile_ms: c.compile_ms,
    blood_compile_ms: b.compile_ms,
    rust_compile_ms: r.compile_ms,
  };
});
const geomean = (xs) => Math.exp(xs.reduce((a, x) => a + Math.log(x), 0) / xs.length);
const summary = {
  geomean_speedup_vs_blood: +geomean(rows.map((r) => r.vs_blood)).toFixed(3),
  geomean_speedup_vs_rust: +geomean(rows.map((r) => r.vs_rust)).toFixed(3),
  geomean_size_ratio_vs_blood: +geomean(rows.map((r) => r.blood_bytes / r.crips_bytes)).toFixed(2),
  geomean_size_ratio_vs_rust: +geomean(rows.map((r) => r.rust_bytes / r.crips_bytes)).toFixed(2),
  geomean_compile_speedup_vs_blood: +geomean(rows.map((r) => r.blood_compile_ms / r.crips_compile_ms)).toFixed(2),
  geomean_compile_speedup_vs_rust: +geomean(rows.map((r) => r.rust_compile_ms / r.crips_compile_ms)).toFixed(2),
  rows,
};
fs.writeFileSync(path.join(outDir, "comparison.json"), JSON.stringify(summary, null, 2) + "\n");
console.log("\nComparison (speedup > 1 means crips is faster):");
for (const r of rows) {
  console.log(
    `${r.name.padEnd(11)} crips ${r.crips_ms.toFixed(1).padStart(6)} ms | Blood ${r.blood_ms.toFixed(1).padStart(6)} ms (${r.vs_blood.toFixed(2)}x) | Rust ${r.rust_ms.toFixed(1).padStart(6)} ms (${r.vs_rust.toFixed(2)}x) | bytes ${r.crips_bytes} vs ${r.blood_bytes}/${r.rust_bytes}`
  );
}
console.log(
  `Geomean speedup vs Blood ${summary.geomean_speedup_vs_blood}x, vs Rust ${summary.geomean_speedup_vs_rust}x; size advantage vs Blood ${summary.geomean_size_ratio_vs_blood}x, vs Rust ${summary.geomean_size_ratio_vs_rust}x; compile speedup vs Blood ${summary.geomean_compile_speedup_vs_blood}x, vs Rust ${summary.geomean_compile_speedup_vs_rust}x`
);
let gateOk = true;
for (const r of rows) {
  if (!(r.crips_ms < r.blood_ms && r.crips_ms < r.rust_ms)) {
    console.error(`benchmark gate failed: ${r.name} runtime is not faster than both baselines`);
    gateOk = false;
  }
  if (!(r.crips_bytes < r.blood_bytes && r.crips_bytes < r.rust_bytes)) {
    console.error(`benchmark gate failed: ${r.name} binary is not smaller than both baselines`);
    gateOk = false;
  }
}
if (!gateOk) process.exit(1);
