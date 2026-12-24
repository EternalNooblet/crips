#!/usr/bin/env node
// Deterministic seeded fuzzing for package manifest/lockfile parsing and LSP
// JSON-RPC framing.
//
// Package cases: writes malformed/edge-case `crips.pkg` and `crips.lock` files
// into repo-local package dirs, runs `crips check <dir>` with a timeout, and
// requires either a clean acceptance (`ok:`) or a clean rejection (`error:`,
// non-zero) with no compiler panic/hang/signal.  Guaranteed-malformed families
// require rejection.
//
// LSP cases: exercises a long-lived `crips lsp` session with malformed JSON
// bodies, wrong JSON shapes, bogus params, unknown methods (-32601 error), and
// then verifies the server remains responsive; malformed framing/header cases
// run in bounded short-lived processes (stdin closed) and must terminate
// cleanly without panic/signal/timeout.
//
// Usage:
//   node tests/fuzz/registry_fuzz.mjs [--seed N] [--count N]
//                                     [--timeout-ms N] [--keep] [--verbose]
// Defaults: seed=20261224, count=24, timeout=5000ms (count = cases per
// manifest/lockfile suite, max 64).

import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), "..", "..");
const BIN = process.env.CRIPS_BIN || path.join(ROOT, "compiler", "target", "debug", "crips");

function parseArgs(argv) {
  const opts = { seed: 20261224, count: 24, timeoutMs: 5000, keep: false, verbose: false };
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

const VALID_MANIFEST = `(package
  (name "fuzzpkg")
  (version "0.1.0")
  (entry "src/main.crips")
  (deps))
`;

const VALID_LOCK = `(lock
  (version 1)
  (package "fuzzpkg")
  (version "0.1.0")
  (entry-hash "deadbeef")
  (files
    (file "crips.pkg" "deadbeef")
    (file "src/main.crips" "deadbeef")
  )
  (deps
  ))
`;

const MAIN_SOURCE = `(set Main
  (export main)
  (cane main () -> ()
    ()))
`;

function invalidUtf8Buffer(prefix, suffix, rng) {
  const bytes = [];
  for (const ch of prefix) bytes.push(...Buffer.from(ch, "utf8"));
  bytes.push(0xff, 0xfe, 0x80 + Math.floor(rng() * 0x40));
  for (const ch of suffix) bytes.push(...Buffer.from(ch, "utf8"));
  return Buffer.from(bytes);
}

// Returns { name, manifest (string|Buffer), lock (string|Buffer|null), expectedFail, expectedSubstr? }
function makeManifestCase(idx, rng) {
  const family = idx % 10;
  switch (family) {
    case 0: {
      const cut = Math.max(1, Math.floor(rng() * (VALID_MANIFEST.length - 2)));
      return {
        name: "truncated-manifest",
        manifest: VALID_MANIFEST.slice(0, cut),
        lock: null,
        expectedFail: true,
      };
    }
    case 1:
      return {
        name: "extra-close-paren",
        manifest: `${VALID_MANIFEST})\n`,
        lock: null,
        expectedFail: true,
      };
    case 2:
      return {
        name: "unterminated-string",
        manifest: `(package (name "fuzzpkg) (version "0.1.0"))\n`,
        lock: null,
        expectedFail: true,
      };
    case 3:
      return {
        name: "invalid-utf8-manifest",
        manifest: invalidUtf8Buffer("(package (name \"", "\"))\n", rng),
        lock: null,
        expectedFail: true,
      };
    case 4:
      return {
        name: "missing-package-form",
        manifest: `(not-a-package\n  (name "fuzzpkg")\n  (version "0.1.0"))\n`,
        lock: null,
        expectedFail: true,
        expectedSubstr: "manifest must contain a (package ...) form",
      };
    case 5:
      return {
        name: "comment-only-manifest",
        manifest: `;; no form here ${idx}\n`,
        lock: null,
        expectedFail: true,
      };
    case 6:
      return {
        name: "bad-escape-manifest",
        manifest: `(package\n  (name "bad\\q")\n  (version "0.1.0")\n  (entry "src/main.crips"))\n`,
        lock: null,
        expectedFail: true,
      };
    case 7:
      return {
        name: "seeded-token-mutation",
        manifest: (() => {
          const arr = [...VALID_MANIFEST];
          const swaps = 1 + Math.floor(rng() * 4);
          for (let k = 0; k < swaps; k++) {
            const pos = Math.floor(rng() * arr.length);
            arr[pos] = pick(rng, ["(", ")", '"', ";", "\n", "x", "0", "\\"]);
          }
          return arr.join("");
        })(),
        lock: null,
        expectedFail: false, // parse may accept or reject; both must be clean
      };
    case 8: {
      const variants = [
        `(package (name "fuzzpkg") (version "0.1.0") (entry "src/main.crips") (deps) (unknown-field 1 2))\n`,
        `(package (name "fuzzpkg") (unknown "x") (entry "src/main.crips") (deps))\n`,
        `(package\n  (name "fuzzpkg-${idx}-${"x".repeat(32)}")\n  (version "9.9.9")\n  (entry "src/main.crips")\n  (deps))\n`,
        `(package (name fuzzpkg) (version 0.1.0) (entry src/main.crips) (deps))\n`,
      ];
      return {
        name: "lenient-manifest-shape",
        manifest: variants[idx % variants.length],
        lock: null,
        expectedFail: false,
      };
    }
    default:
      return {
        name: "deps-without-lock",
        manifest: `(package\n  (name "fuzzpkg")\n  (version "0.1.0")\n  (entry "src/main.crips")\n  (deps\n    (dep "ghost" (version "1.0.0"))))\n`,
        lock: null,
        expectedFail: true,
        expectedSubstr: "has dependencies but no crips.lock",
      };
  }
}

function makeLockCase(idx, rng) {
  const family = idx % 10;
  switch (family) {
    case 0: {
      const cut = Math.max(1, Math.floor(rng() * (VALID_LOCK.length - 2)));
      return {
        name: "truncated-lock",
        manifest: VALID_MANIFEST,
        lock: VALID_LOCK.slice(0, cut),
        expectedFail: true,
      };
    }
    case 1:
      return {
        name: "missing-lock-form",
        manifest: VALID_MANIFEST,
        lock: `(notlock (version 1))\n`,
        expectedFail: true,
        expectedSubstr: "missing (lock ...) form",
      };
    case 2:
      return {
        name: "extra-close-paren-lock",
        manifest: VALID_MANIFEST,
        lock: `${VALID_LOCK})\n`,
        expectedFail: true,
      };
    case 3:
      return {
        name: "lock-dep-missing-vendor",
        manifest: VALID_MANIFEST,
        lock: VALID_LOCK.replace(
          "(deps\n  ))",
          `(deps\n    (dep "ghost" "1.0.0" "deadbeef")\n  ))`,
        ),
        expectedFail: true,
        expectedSubstr: "vendored dependency 'ghost@1.0.0' not found",
      };
    case 4:
      return {
        name: "manifest-dep-missing-from-lock",
        manifest: `(package\n  (name "fuzzpkg")\n  (version "0.1.0")\n  (entry "src/main.crips")\n  (deps\n    (dep "missing" (version "1.0.0"))))\n`,
        lock: VALID_LOCK,
        expectedFail: true,
        expectedSubstr: "dependency 'missing' is missing from crips.lock",
      };
    case 5:
      return {
        name: "invalid-utf8-lock",
        manifest: VALID_MANIFEST,
        lock: invalidUtf8Buffer("(lock (version 1) (package \"", "\"))\n", rng),
        expectedFail: true,
      };
    case 6:
      return {
        name: "binary-garbage-lock",
        manifest: VALID_MANIFEST,
        lock: Buffer.from([0, 1, 2, 255, 10, 40, 41, 0, 123, 125]),
        expectedFail: true,
      };
    case 7:
      return {
        name: "seeded-lock-token-mutation",
        manifest: VALID_MANIFEST,
        lock: (() => {
          const arr = [...VALID_LOCK];
          const swaps = 1 + Math.floor(rng() * 4);
          for (let k = 0; k < swaps; k++) {
            const pos = Math.floor(rng() * arr.length);
            arr[pos] = pick(rng, ["(", ")", '"', ";", "\n", "x", "9", "\\"]);
          }
          return arr.join("");
        })(),
        expectedFail: false,
      };
    case 8: {
      const variants = [
        `;; lock comment\n${VALID_LOCK}`,
        VALID_LOCK.replace("(deps\n  ))", `(deps\n    (dep "dup" "1.0.0" "h")\n    (dep "dup" "1.0.0" "h")\n  ))`),
        `(lock\n  (package "fuzzpkg")\n  (files (file 1 2))\n  (deps))\n`,
      ];
      // Duplicate/bogus deps reject cleanly; comment/unknown numeric fields may be accepted.
      const variant = variants[idx % variants.length];
      const hasMissingDep = variant.includes('(dep "dup"');
      return {
        name: "lenient-or-bad-lock-shape",
        manifest: VALID_MANIFEST,
        lock: variant,
        expectedFail: hasMissingDep,
        expectedSubstr: hasMissingDep ? "not found" : undefined,
      };
    }
    default:
      return {
        name: "valid-lock-whitespace",
        manifest: VALID_MANIFEST,
        lock: `  \n${VALID_LOCK}\n; trailing comment\n`,
        expectedFail: false,
      };
  }
}

function runCompiler(args, timeoutMs) {
  const res = spawnSync(BIN, args, {
    cwd: ROOT,
    encoding: "utf8",
    timeout: timeoutMs,
    maxBuffer: 4 * 1024 * 1024,
    env: { ...process.env, NO_COLOR: "1", CRIPS_DEBUG: "" },
  });
  const timedOut = res.error?.code === "ETIMEDOUT";
  const spawnError = res.error && !timedOut ? res.error : null;
  const combined = `${res.stderr || ""}\n${res.stdout || ""}`;
  const crash =
    timedOut ||
    !!spawnError ||
    res.signal != null ||
    res.status == null ||
    /panicked at|thread 'main' panicked|RUST_BACKTRACE/.test(combined);
  return {
    status: res.status,
    signal: res.signal,
    stdout: res.stdout || "",
    stderr: res.stderr || "",
    combined,
    timedOut,
    spawnError: spawnError ? String(spawnError) : null,
    crash,
  };
}

function checkPackageOutcome(label, spec, res) {
  const failures = [];
  if (res.crash) {
    failures.push(
      `${label}: crash/hang status=${res.status} signal=${res.signal} timedOut=${res.timedOut} spawnError=${res.spawnError}\n${res.combined.slice(0, 800)}`,
    );
    return failures;
  }
  if (spec.expectedFail) {
    if (res.status === 0) {
      failures.push(`${label}: malformed input unexpectedly accepted\n${res.stdout.slice(0, 400)}`);
    } else {
      if (!/error:/i.test(res.combined)) failures.push(`${label}: rejection lacked clean error: output\n${res.combined.slice(0, 500)}`);
      if (spec.expectedSubstr && !res.combined.includes(spec.expectedSubstr)) {
        failures.push(`${label}: missing diagnostic ${JSON.stringify(spec.expectedSubstr)}\n${res.combined.slice(0, 500)}`);
      }
    }
  } else {
    if (res.status === 0) {
      if (!res.stdout.includes("ok:")) failures.push(`${label}: accepted without ok summary\n${res.stdout.slice(0, 400)}`);
    } else if (!/error:/i.test(res.combined)) {
      failures.push(`${label}: clean rejection missing error: output\n${res.combined.slice(0, 500)}`);
    }
  }
  return failures;
}

// ---------------------------------------------------------------------------
// LSP JSON-RPC framing fuzz.
// ---------------------------------------------------------------------------

function frame(payload) {
  const body = Buffer.isBuffer(payload) ? payload : Buffer.from(payload, "utf8");
  return Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, "utf8"), body]);
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function runLspSession(seed, timeoutMs, failures, verbose) {
  const rng = makeRng((seed ^ 0x51a7c0de) >>> 0);
  const child = spawn(BIN, ["lsp"], { cwd: ROOT, stdio: ["pipe", "pipe", "pipe"] });
  let stderr = "";
  let stdoutBuf = Buffer.alloc(0);
  let protocolError = null;
  const pending = new Map();
  let nextId = 1;
  let receivedFrames = 0;

  child.stderr.on("data", (d) => {
    stderr += d.toString("utf8");
  });
  child.stdout.on("data", (chunk) => {
    stdoutBuf = Buffer.concat([stdoutBuf, chunk]);
    for (;;) {
      const sep = stdoutBuf.indexOf("\r\n\r\n");
      if (sep < 0) break;
      const header = stdoutBuf.slice(0, sep).toString("utf8");
      const m = /Content-Length:\s*(\d+)/i.exec(header);
      if (!m) {
        protocolError = `bad LSP response header: ${header}`;
        stdoutBuf = Buffer.alloc(0);
        break;
      }
      const len = Number(m[1]);
      const start = sep + 4;
      if (stdoutBuf.length < start + len) break;
      const body = stdoutBuf.slice(start, start + len).toString("utf8");
      stdoutBuf = stdoutBuf.slice(start + len);
      let msg;
      try {
        msg = JSON.parse(body);
      } catch (e) {
        protocolError = `invalid JSON response: ${body.slice(0, 160)}`;
        continue;
      }
      receivedFrames++;
      if (msg.id !== undefined && pending.has(msg.id)) {
        const p = pending.get(msg.id);
        pending.delete(msg.id);
        clearTimeout(p.timer);
        p.resolve(msg);
      }
    }
  });
  child.on("exit", (code, signal) => {
    for (const [id, p] of pending) {
      clearTimeout(p.timer);
      pending.delete(id);
      p.reject(new Error(`server exited early (code=${code}, signal=${signal}) waiting for request ${id}`));
    }
  });

  const request = (method, params) => {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        if (pending.has(id)) {
          pending.delete(id);
          reject(new Error(`timeout waiting for response to ${method} id=${id}`));
        }
      }, timeoutMs);
      pending.set(id, { resolve, reject, timer });
      child.stdin.write(frame(JSON.stringify({ jsonrpc: "2.0", id, method, params })));
    });
  };
  const notify = (method, params) => {
    child.stdin.write(frame(JSON.stringify({ jsonrpc: "2.0", method, params })));
  };
  const sendRawBody = (payload) => {
    child.stdin.write(frame(payload));
  };

  try {
    const init = await request("initialize", { processId: process.pid, rootUri: `file://${ROOT}`, capabilities: {} });
    if (!init.result || !init.result.capabilities) {
      failures.push(`lsp: initialize missing capabilities: ${JSON.stringify(init)}`);
    }
    notify("initialized", {});

    // Unknown method must return a clean JSON-RPC -32601 error.
    const unknown = await request("fuzz/unknownMethod", {});
    if (!unknown.error || unknown.error.code !== -32601) {
      failures.push(`lsp: unknown method did not return -32601: ${JSON.stringify(unknown)}`);
    }

    // Malformed JSON bodies wrapped in valid Content-Length framing; server may
    // ignore them, but must remain alive and answer the next valid request.
    const malformedBodies = [
      "{",
      "not json at all",
      "{\"jsonrpc\":\"2.0\",\"id\":999,\"method\":\"textDocument/hover\"",
      "{\"jsonrpc\":\"2.0\",\"id\":999,\"method\":\"x\",\"params\":{\"a\":\"\\uZZZZ\"}}",
      "{\"jsonrpc\":\"2.0\",\"id\":999,\"method\":\"x\",\"params\":{\"a\":}]}",
      "\"just-a-string\"",
      "42",
      "null",
      "[]",
      "true",
      Buffer.from([0x7b, 0x22, 0xff, 0xfe, 0x22, 0x3a, 0x31, 0x7d]),
      (() => {
        let s = "{\"jsonrpc\":\"2.0\",\"method\":\"x\",\"params\":";
        const depth = 8 + Math.floor(rng() * 24);
        s += "[".repeat(depth) + "0" + "]".repeat(depth) + "}";
        return s;
      })(),
      (() => {
        // Seeded malformed body: truncate a valid notification at a random byte.
        const base = JSON.stringify({
          jsonrpc: "2.0",
          method: "textDocument/didOpen",
          params: { textDocument: { uri: "file:///fuzz.crips", languageId: "crips", version: 1, text: `(set X ${seed})` } },
        });
        return base.slice(0, Math.max(1, Math.floor(rng() * (base.length - 1))));
      })(),
    ];
    for (let i = 0; i < malformedBodies.length; i++) {
      sendRawBody(malformedBodies[i]);
      // Wrong-shape / bogus-params valid requests also exercise clean error/null paths.
      const bogus =
        i % 4 === 0
          ? await request("textDocument/hover", null)
          : i % 4 === 1
            ? await request("textDocument/documentSymbol", { textDocument: { uri: "file:///missing.crips" } })
            : i % 4 === 2
              ? await request("textDocument/formatting", { textDocument: null, options: {} })
              : await request("textDocument/rename", {
                  textDocument: { uri: "file:///missing.crips" },
                  position: { line: -1, character: 999999 },
                  newName: null,
                });
      if (!("result" in bogus) && !("error" in bogus)) {
        failures.push(`lsp: bogus request ${i} produced neither result nor error: ${JSON.stringify(bogus)}`);
      }
    }

    // Server still functional after malformed frames: open a valid document,
    // receive diagnostics, and answer a formatting request.
    notify("textDocument/didOpen", {
      textDocument: {
        uri: "file:///registry_fuzz.crips",
        languageId: "crips",
        version: 1,
        text: `(set Fuzz\n  (export main)\n  (cane main () -> ()\n    ()))\n`,
      },
    });
    const fmt = await request("textDocument/formatting", {
      textDocument: { uri: "file:///registry_fuzz.crips" },
      options: { tabSize: 2, insertSpaces: true },
    });
    if (!Array.isArray(fmt.result)) {
      failures.push(`lsp: formatting after malformed frames did not return edit array: ${JSON.stringify(fmt)}`);
    }

    if (protocolError) failures.push(`lsp: ${protocolError}`);

    await request("shutdown", null);
    notify("exit", null);
    await new Promise((resolve) => {
      const timer = setTimeout(() => {
        failures.push("lsp: server did not exit after shutdown/exit");
        try { child.kill("SIGKILL"); } catch (_) {}
        resolve();
      }, timeoutMs);
      child.once("exit", () => {
        clearTimeout(timer);
        resolve();
      });
    });
  } catch (e) {
    failures.push(`lsp session error: ${e.message}`);
    try { child.kill("SIGKILL"); } catch (_) {}
  }
  if (/panicked at|thread 'main' panicked|RUST_BACKTRACE/.test(stderr)) {
    failures.push(`lsp: server panic stderr: ${stderr.slice(0, 500)}`);
  }
  if (verbose) {
    console.log(`lsp session: seed=${seed} malformed_bodies=${12} frames=${receivedFrames} stderr_bytes=${stderr.length}`);
  }
  return receivedFrames;
}

async function runLspFramingCases(timeoutMs, failures, verbose) {
  const cases = [
    ["header-only-eof", Buffer.from("Content-Length: 10\r\n\r\n", "utf8")],
    ["nonnumeric-content-length", Buffer.from("Content-Length: abc\r\n\r\n{}", "utf8")],
    ["missing-content-length", Buffer.from("X-Other: 1\r\n\r\n{}", "utf8")],
    ["lowercase-content-length", Buffer.from("content-length: 2\r\n\r\n{}", "utf8")],
    ["negative-content-length", Buffer.from("Content-Length: -5\r\n\r\n{}", "utf8")],
    ["duplicate-content-length", Buffer.from("Content-Length: 0\r\nContent-Length: 2\r\n\r\n{}", "utf8")],
    ["spaced-content-length", Buffer.from("Content-Length:   2  \r\n\r\n{}", "utf8")],
    ["body-shorter-than-header", Buffer.from("Content-Length: 2\r\n\r\n{}extra", "utf8")],
    ["lf-only-framing", Buffer.from("Content-Length: 2\n\n{}", "utf8")],
    ["empty-input", Buffer.alloc(0)],
    ["huge-moderate-length-eof", Buffer.from("Content-Length: 1048576\r\n\r\n{\"jsonrpc\":\"2.0\"}", "utf8")],
    ["invalid-json-frame", frame("{bad json")],
  ];
  let pass = 0;
  for (const [name, bytes] of cases) {
    const res = await new Promise((resolve) => {
      const child = spawn(BIN, ["lsp"], { cwd: ROOT, stdio: ["pipe", "pipe", "pipe"] });
      let stdout = "";
      let stderr = "";
      let timedOut = false;
      child.stdout.on("data", (d) => (stdout += d.toString("utf8")));
      child.stderr.on("data", (d) => (stderr += d.toString("utf8")));
      const timer = setTimeout(() => {
        timedOut = true;
        try { child.kill("SIGKILL"); } catch (_) {}
      }, timeoutMs);
      child.on("error", (e) => {
        clearTimeout(timer);
        resolve({ error: String(e) });
      });
      child.on("exit", (code, signal) => {
        clearTimeout(timer);
        resolve({ code, signal, stdout, stderr, timedOut });
      });
      try {
        if (bytes.length > 0) child.stdin.write(bytes);
        child.stdin.end();
      } catch (e) {
        // Process may have exited early on stdin; exit handler records it.
      }
    });
    const bad =
      res.timedOut ||
      res.signal != null ||
      res.error ||
      res.code == null ||
      /panicked at|thread 'main' panicked|RUST_BACKTRACE/.test(`${res.stderr || ""}${res.stdout || ""}`);
    if (bad) {
      failures.push(
        `lsp framing ${name}: crash/hang timeout=${res.timedOut} signal=${res.signal} code=${res.code} error=${res.error || ""}\n${(res.stderr || "").slice(0, 400)}`,
      );
    } else {
      pass++;
      if (verbose) console.log(`lsp framing ${name}: clean exit code=${res.code}`);
    }
  }
  return { total: cases.length, pass };
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (!fs.existsSync(BIN)) {
    throw new Error(`compiler binary not found at ${BIN}; build with cargo build --manifest-path compiler/Cargo.toml`);
  }
  const work = path.join(ROOT, "tests", "fuzz", `.work-registry-${process.pid}`);
  fs.rmSync(work, { recursive: true, force: true });
  fs.mkdirSync(work, { recursive: true });
  const failures = [];
  let manifestTotal = 0;
  let manifestPass = 0;
  let lockTotal = 0;
  let lockPass = 0;
  let accepted = 0;
  let rejected = 0;
  let lspFrames = 0;
  let framing = { total: 0, pass: 0 };

  try {
    // Manifest cases.
    for (let i = 0; i < opts.count; i++) {
      manifestTotal++;
      const rng = makeRng((opts.seed + 0x1000 * i + 17) >>> 0);
      const spec = makeManifestCase(i, rng);
      const dir = path.join(work, `manifest_${String(i).padStart(3, "0")}`);
      fs.mkdirSync(path.join(dir, "src"), { recursive: true });
      fs.writeFileSync(path.join(dir, "src", "main.crips"), MAIN_SOURCE, "utf8");
      fs.writeFileSync(path.join(dir, "crips.pkg"), spec.manifest);
      if (spec.lock != null) fs.writeFileSync(path.join(dir, "crips.lock"), spec.lock);
      const res = runCompiler(["check", dir], opts.timeoutMs);
      const bad = checkPackageOutcome(`manifest[${i}] ${spec.name}`, spec, res);
      if (bad.length > 0) {
        failures.push(...bad);
        console.log(`FAIL manifest[${String(i).padStart(3, "0")}] ${spec.name}`);
      } else {
        manifestPass++;
        if (res.status === 0) accepted++;
        else rejected++;
        if (opts.verbose) console.log(`ok   manifest[${String(i).padStart(3, "0")}] ${spec.name} exit=${res.status}`);
      }
    }

    // Lockfile cases.
    for (let i = 0; i < opts.count; i++) {
      lockTotal++;
      const rng = makeRng((opts.seed + 0x2000 * i + 31) >>> 0);
      const spec = makeLockCase(i, rng);
      const dir = path.join(work, `lock_${String(i).padStart(3, "0")}`);
      fs.mkdirSync(path.join(dir, "src"), { recursive: true });
      fs.writeFileSync(path.join(dir, "src", "main.crips"), MAIN_SOURCE, "utf8");
      fs.writeFileSync(path.join(dir, "crips.pkg"), spec.manifest);
      fs.writeFileSync(path.join(dir, "crips.lock"), spec.lock);
      const res = runCompiler(["check", dir], opts.timeoutMs);
      const bad = checkPackageOutcome(`lockfile[${i}] ${spec.name}`, spec, res);
      if (bad.length > 0) {
        failures.push(...bad);
        console.log(`FAIL lockfile[${String(i).padStart(3, "0")}] ${spec.name}`);
      } else {
        lockPass++;
        if (res.status === 0) accepted++;
        else rejected++;
        if (opts.verbose) console.log(`ok   lockfile[${String(i).padStart(3, "0")}] ${spec.name} exit=${res.status}`);
      }
    }

    // LSP long-lived + short framing cases.
    lspFrames = await runLspSession(opts.seed, opts.timeoutMs, failures, opts.verbose);
    framing = await runLspFramingCases(opts.timeoutMs, failures, opts.verbose);
    if (lspFrames <= 0) failures.push("lsp: no response frames received");
    if (framing.pass !== framing.total) failures.push(`lsp framing: ${framing.pass}/${framing.total} clean`);

    if (opts.keep) console.log(`kept work files in ${work}`);
  } finally {
    if (!opts.keep) fs.rmSync(work, { recursive: true, force: true });
  }

  if (failures.length > 0) {
    console.error(`\n${failures.length} registry/LSP fuzz failure(s):\n`);
    for (const f of failures) console.error(f);
    console.error(
      `registry_fuzz: FAILED seed=${opts.seed} count=${opts.count} manifest=${manifestPass}/${manifestTotal} lockfile=${lockPass}/${lockTotal} accepted=${accepted} rejected=${rejected}`,
    );
    process.exit(1);
  }
  console.log(
    `registry_fuzz: OK seed=${opts.seed} count=${opts.count} manifest=${manifestPass}/${manifestTotal} lockfile=${lockPass}/${lockTotal} accepted=${accepted} rejected=${rejected} lsp_frames=${lspFrames} lsp_framing=${framing.pass}/${framing.total}`,
  );
}

main().catch((err) => {
  console.error(`registry_fuzz harness error: ${err && err.message ? err.message : err}`);
  process.exit(2);
});
