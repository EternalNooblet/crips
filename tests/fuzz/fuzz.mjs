#!/usr/bin/env node
// Deterministic fuzzing and differential oracle harness for crips.
//
// For each generated case (same seed + index => same source):
//   valid   : `crips check` exits 0, `crips test` (interpreter) runs all expected
//             tests and reports N passed; 0 failed, and `crips run --interp`
//             prints the oracle-computed output for `main`.
//   invalid : `crips check` and `crips test` reject the program with a normal
//             non-zero status (expected diagnostic substring when applicable).
// Every invocation is bounded by a timeout and treated as a harness failure on
// signal/panic/timeout.  The harness itself only uses repo-local work files.

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), "..", "..");
const BIN =
  process.env.CRIPS_BIN || path.join(ROOT, "compiler", "target", "debug", "crips");
const WORK_ROOT = path.join(ROOT, "tests", "fuzz", ".work");

function parseArgs(argv) {
  const opts = { seed: 20261224, count: 48, timeoutMs: 8000, keep: false, verbose: false };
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
  if (!Number.isInteger(opts.count) || opts.count < 1 || opts.count > 200) {
    throw new Error("--count must be an integer in 1..200");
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

function makeHelpers(seed) {
  const rng = makeRng(seed);
  return {
    rng,
    int(min, max) {
      return min + Math.floor(rng() * (max - min + 1));
    },
    pick(xs) {
      return xs[Math.floor(rng() * xs.length)];
    },
  };
}

function tagFor(seed, idx) {
  return `${Math.abs(seed) % 100000}N${idx}`;
}

// ---------------------------------------------------------------------------
// Valid program generators (randomized constants and occasional structure).
// Each returns { source, tests, mainExpected }.
// ---------------------------------------------------------------------------

const validGenerators = [
  function arithLoopsClosures(h, seed, idx) {
    const set = `FuzzV${tagFor(seed, idx)}`;
    const limit = h.int(3, 7);
    const b = h.int(1, 10);
    const k = h.int(2, 15);
    const sum = (limit * (limit + 1)) / 2;
    // main: for n in [0,limit): total += n+1 => sum; x = (apply-one add1 b) = b+1
    const expected = sum + b + 1;
    return {
      tests: 1,
      mainExpected: String(expected),
      source: `(set ${set}
  (export main)

  (cane add1 ((x (view Int))) -> Int (+ x 1))

  (cane apply-one ((f (view (Cane (Int) -> Int))) (x Int)) -> Int (f x))

  (test "arith loops closures ${idx}"
    (var i 0)
    (var total 0)
    (while (< i ${limit})
      (put! i (+ i 1))
      (put! total (+ total i)))
    (assert (== i ${limit}))
    (assert (== total ${sum}))
    (assert (== (apply-one add1 ${b}) ${b + 1}))
    (let k ${k})
    (let inc (cane ((x Int)) -> Int (+ x k)))
    (assert (== (inc ${b}) ${b + k}))
    (var j 0)
    (let got (loop (if (>= j ${limit}) (break j) (put! j (+ j 1)))))
    (assert (== got ${limit})))

  (cane main () -> ()
    (var total 0)
    (for n (range 0 ${limit})
      (put! total (+ total (+ n 1))))
    (let x (apply-one add1 ${b}))
    (println (format "~a" (+ total x)))))
`,
    };
  },

  function recordsChoices(h, seed, idx) {
    const set = `FuzzV${tagFor(seed, idx)}`;
    const px = h.int(1, 20);
    const py = h.int(1, 20);
    const dx = h.int(1, 9);
    const dy = h.int(1, 9);
    const w = h.int(2, 12);
    const hh = h.int(2, 12);
    const expected = px + dx + w * hh;
    return {
      tests: 1,
      mainExpected: String(expected),
      source: `(set ${set}
  (export main)

  (blueprint Point
    (x Int)
    (y Int))

  (blueprint Shape
    (case Circle (radius Int))
    (case Rect (width Int) (height Int)))

  (cane area ((s (view Shape))) -> Int
    (match s
      ((Circle r) (* r r))
      ((Rect w h) (* w h))))

  (cane shift ((p (take Point)) (dx Int) (dy Int)) -> Point
    (match p
      ((Point x y) (Point (+ x dx) (+ y dy)))))

  (cane shape-tag ((s (view Shape))) -> Int
    (match s
      ((Circle _) 1)
      ((Rect _ _) 2)))

  (test "records choices ${idx}"
    (var p (Point ${px} ${py}))
    (put! p x (+ (get p x) 1))
    (assert (== (get p x) ${px + 1}))
    (let q (shift p ${dx} ${dy}))
    (assert (== (get q x) ${px + 1 + dx}))
    (let qy (get q y))
    (assert (== qy ${py + dy}))
    (assert (== (area (Rect ${w} ${hh})) ${w * hh}))
    (assert (== (shape-tag (Circle ${w})) 1))
    (assert (== (shape-tag (Rect ${w} ${hh})) 2)))

  (cane main () -> ()
    (let q (shift (Point ${px} ${py}) ${dx} ${dy}))
    (let a (area (Rect ${w} ${hh})))
    (println (format "~a" (+ (get q x) a)))))
`,
    };
  },

  function contractsGenericsOutcome(h, seed, idx) {
    const set = `FuzzV${tagFor(seed, idx)}`;
    const px = h.int(1, 12);
    const py = h.int(1, 12);
    const pos = h.int(1, 15);
    const neg = -h.int(1, 9);
    const labelSum = px + py;
    // list labels: (1+2)=3, (4+5)=9; shout -> "3!" and "9!" => "3!9!"
    const expected = pos + 1;
    return {
      tests: 1,
      mainExpected: String(expected),
      source: `(set ${set}
  (export main)

  (blueprint Point
    (x Int)
    (y Int))

  (contract Label
    (cane label ((self (view Self))) -> Text)
    (cane shout ((self (view Self))) -> Text "bang!"))

  (implement Label Point
    (cane label ((self (view Point))) -> Text
      (format "~a" (+ (get self x) (get self y)))))

  (cane (shout-all T) ((xs (view (List T)))) -> Text
    (where (Label T))
    (var out "")
    (for x xs
      (put! out (text-concat out (shout x))))
    out)

  (cane check-pos ((n (view Int))) -> (Outcome Int Problem)
    (if (>= n 0)
        (Ok n)
        (Err (problem "negative" n))))

  (cane inc-pos ((n (view Int))) -> (Outcome Int Problem)
    (let v (? (check-pos n)))
    (Ok (+ v 1)))

  (test "contracts generics outcome ${idx}"
    (let p (Point ${px} ${py}))
    (assert (== (label p) "${labelSum}"))
    (assert (== (shout p) "bang!"))
    (let ps (list (Point 1 2) (Point 4 5)))
    (assert (== (shout-all ps) "bang!bang!"))
    (match (inc-pos ${pos})
      ((Ok v) (assert (== v ${pos + 1})))
      ((Err _) (assert false)))
    (match (inc-pos ${neg})
      ((Ok _) (assert false))
      ((Err p)
        (assert (== (get p message) "negative")))))

  (cane main () -> ()
    (match (inc-pos ${pos})
      ((Ok v) (println (format "~a" v)))
      ((Err _) (println "0")))))
`,
    };
  },

  function macrosHygieneLists(h, seed, idx) {
    const set = `FuzzV${tagFor(seed, idx)}`;
    const x = h.int(2, 12);
    const y = h.int(1, 9);
    const user = h.int(10, 99);
    const expected = 2 * x + 3;
    return {
      tests: 1,
      mainExpected: String(expected),
      source: `(set ${set}
  (export main)

  (macro twice (expr)
    \`(do
       (let __tmp ,expr)
       (+ __tmp __tmp)))

  (macro with-hidden (body)
    \`(do
       (let temp 999)
       ,body))

  (macro make-list3 (a b c)
    (let xs (list a b c)
      \`(list ,@xs)))

  (test "macros hygiene lists ${idx}"
    (let temp ${user})
    (assert (== (twice ${x}) ${2 * x}))
    (assert (== (with-hidden (+ temp ${y})) ${user + y}))
    (assert (== temp ${user}))
    (let xs (make-list3 ${x} ${y} 3))
    (assert (== (len xs) 3))
    (assert (== (at xs 0) ${x}))
    (assert (== (at xs 2) 3)))

  (cane main () -> ()
    (let xs (make-list3 ${x} ${y} 3))
    (println (format "~a" (+ (twice ${x}) (len xs))))))
`,
    };
  },

  function tasksViewsEdit(h, seed, idx) {
    const set = `FuzzV${tagFor(seed, idx)}`;
    const base = h.int(1, 20);
    const step = h.int(1, 9);
    const init = h.int(0, 40);
    const expected = base + step;
    return {
      tests: 1,
      mainExpected: String(expected),
      source: `(set ${set}
  (export main)

  (blueprint Counter
    (n Int))

  (cane bump ((c (edit Counter)) (by Int)) -> ()
    (put! c n (+ (get c n) by)))

  (cane read-n ((c (view Counter))) -> Int
    (get c n))

  (cane compute ((x (view Int))) -> Int
    (+ x ${step}))

  (test "tasks views edit ${idx}"
    (var c (Counter ${init}))
    (bump c ${step})
    (assert (== (read-n c) ${init + step}))
    (let base ${base})
    (let t (spawn (cane () -> Int (compute base))))
    (assert (== (await t) ${base + step}))
    (let t2 (spawn (cane () -> Int (+ base 1))))
    (let t3 (spawn (cane () -> Int (* base 2))))
    (assert (== (await t2) ${base + 1}))
    (assert (== (await t3) ${base * 2})))

  (cane main () -> ()
    (let base ${base})
    (let t (spawn (cane () -> Int (+ base ${step}))))
    (println (format "~a" (await t)))))
`,
    };
  },
];

// ---------------------------------------------------------------------------
// Invalid programs (expected rejection + optional diagnostic substring).
// ---------------------------------------------------------------------------

const invalidGenerators = [
  function useAfterMove(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const v = h.int(1, 99);
    return {
      expected: "was moved into `consume` and cannot be read here",
      source: `(set ${set}
  (blueprint Token (id Int))
  (cane consume ((t (take Token))) -> Int (get t id))
  (cane main () -> Int
    (let tok (Token ${v}))
    (let a (consume tok))
    (let b (consume tok))
    (+ a b)))
`,
    };
  },
  function editImmutable(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const v = h.int(0, 20);
    return {
      expected: "is not mutable",
      source: `(set ${set}
  (blueprint Counter (n Int))
  (cane bump ((c (edit Counter))) -> ()
    (put! c n (+ (get c n) 1)))
  (cane main () -> ()
    (let c (Counter ${v}))
    (bump c)))
`,
    };
  },
  function editConflictLiveView(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const v = h.int(1, 9);
    return {
      expected: "cannot be edited while `v` is still using a view of it",
      source: `(set ${set}
  (blueprint Point
    (x Int)
    (y Int))
  (cane view-of ((p (view Point))) -> (view Point) p)
  (cane mutate ((p (edit Point))) -> Int
    (put! p x ${v})
    (get p x))
  (cane main () -> Int
    (var p (Point 1 2))
    (let v (view-of p))
    (let n (mutate p))
    (+ n (get v x))))
`,
    };
  },
  function returnViewLocal(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const v = h.int(1, 99);
    return {
      expected: "destroyed when this cane returns",
      source: `(set ${set}
  (blueprint Point (x Int) (y Int))
  (cane make-view () -> (view Point)
    (let p (Point ${v} 2))
    p))
`,
    };
  },
  function returnViewTake(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const v = h.int(1, 99);
    return {
      expected: "was taken by value and is destroyed when this cane returns",
      source: `(set ${set}
  (blueprint Point (x Int) (y Int))
  (cane bad ((p (take Point))) -> (view Point)
    p))
`,
    };
  },
  function nonExhaustive(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const v = h.int(0, 2);
    return {
      expected: "non-exhaustive match on Color",
      source: `(set ${set}
  (blueprint Color
    (case Red)
    (case Green)
    (case Blue))
  (cane show-color ((c (view Color))) -> Text
    (match c
      ((Red) "red")
      ((Green) "green")))
  (cane main () -> Text (show-color (Blue))))
`,
    };
  },
  function typeMismatch(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const v = h.int(1, 50);
    return {
      expected: "operands have different types: Int and Text",
      source: `(set ${set}
  (cane main () -> Int
    (let n ${v})
    (+ n "x")))
`,
    };
  },
  function unknownName(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const name = `missing${idx}`;
    return {
      expected: `unknown name '${name}'`,
      source: `(set ${set}
  (cane main () -> Int
    ${name}))
`,
    };
  },
  function unsafeRequiresBlock(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const v = h.int(-50, -1);
    return {
      expected: "requires an unsafe block",
      source: `(set ${set}
  (extern "c" abs ((x Int)) -> Int)
  (cane main () -> Int
    (abs ${v})))
`,
    };
  },
  function taskNonTransfer(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const v = h.int(1, 50);
    return {
      expected: "cannot be moved into a spawned task because its type is not Transfer",
      source: `(set ${set}
  (cane run ((r (take (Rc Int)))) -> (Rc Int)
    (let task (spawn (cane () -> (Rc Int) (clone r))))
    (await task))
  (cane main () -> Int ${v}))
`,
    };
  },
  function taskNonShare(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const v = h.int(1, 20);
    return {
      expected: "is not Share and cannot be viewed from a spawned task",
      source: `(set ${set}
  (cane view-list ((xs (view (List Int)))) -> (view (List Int))
    xs)
  (cane run ((xs (take (List Int)))) -> Int
    (let v (view-list xs))
    (let task (spawn (cane () -> (List Int) (clone v))))
    (await task)
    (len xs))
  (cane main () -> Int ${v}))
`,
    };
  },
  function macroError(h, seed, idx) {
    const set = `FuzzI${tagFor(seed, idx)}`;
    const word = `fuzzboom${idx}`;
    return {
      expected: `macro error: ${word}`,
      source: `(set ${set}
  (macro boom ()
    (error "${word}"))
  (cane main () -> Int
    (boom)))
`,
    };
  },
];

const malformedGenerators = [
  function missingParen(h, seed, idx) {
    const set = `FuzzM${tagFor(seed, idx)}`;
    return {
      expected: null,
      source: `(set ${set}
  (export main)
  (cane main () -> ()
    (println "missing close"))
`,
    };
  },
  function extraParen(h, seed, idx) {
    const set = `FuzzM${tagFor(seed, idx)}`;
    return {
      expected: null,
      source: `(set ${set}
  (cane main () -> () ())))
`,
    };
  },
  function unterminatedText(h, seed, idx) {
    const set = `FuzzM${tagFor(seed, idx)}`;
    return {
      expected: null,
      source: `(set ${set}
  (cane main () -> ()
    (println "unterminated ${idx}))
`,
    };
  },
  function macroArity(h, seed, idx) {
    const set = `FuzzM${tagFor(seed, idx)}`;
    return {
      expected: "macro 'pair' expects 2 argument(s), got 1",
      source: `(set ${set}
  (macro pair (a b)
    \`(list ,a ,b))
  (cane main () -> Int
    (len (pair ${h.int(1, 9)}))))
`,
    };
  },
  function duplicateMacro(h, seed, idx) {
    const set = `FuzzM${tagFor(seed, idx)}`;
    return {
      expected: "duplicate macro 'same'",
      source: `(set ${set}
  (macro same (x) \`(list ,x))
  (macro same (y) \`(list ,y))
  (cane main () -> Int 0))
`,
    };
  },
];

// ---------------------------------------------------------------------------
// Runner.
// ---------------------------------------------------------------------------

function runCompiler(args, timeoutMs) {
  const res = spawnSync(BIN, args, {
    cwd: ROOT,
    encoding: "utf8",
    timeout: timeoutMs,
    maxBuffer: 8 * 1024 * 1024,
    env: { ...process.env, NO_COLOR: "1", CRIPS_DEBUG: "" },
  });
  const timedOut = res.error?.code === "ETIMEDOUT";
  const spawnError = res.error && !timedOut ? res.error : null;
  const crash =
    timedOut ||
    !!spawnError ||
    res.signal != null ||
    res.status == null ||
    /panicked at|thread 'main' panicked|RUST_BACKTRACE/.test(`${res.stderr || ""}${res.stdout || ""}`);
  return {
    args,
    status: res.status,
    signal: res.signal,
    stdout: res.stdout || "",
    stderr: res.stderr || "",
    timedOut,
    spawnError: spawnError ? String(spawnError) : null,
    crash,
  };
}

function summarizeFailure(label, res) {
  return [
    `${label}: command \`crips ${res.args.join(" ")}\` failed`,
    `  status=${res.status} signal=${res.signal} timedOut=${res.timedOut} crash=${res.crash}`,
    res.spawnError ? `  spawnError=${res.spawnError}` : "",
    res.stderr ? `  stderr: ${res.stderr.trim().slice(0, 800)}` : "",
    res.stdout ? `  stdout: ${res.stdout.trim().slice(0, 400)}` : "",
  ]
    .filter(Boolean)
    .join("\n");
}

function checkCase(idx, spec, file, opts) {
  const failures = [];
  const check = runCompiler(["check", file], opts.timeoutMs);
  if (check.crash) failures.push(summarizeFailure("crash/hang on check", check));

  if (spec.valid) {
    if (check.crash) return failures;
    if (check.status !== 0) {
      failures.push(`${summarizeFailure("valid check should exit 0", check)}`);
      return failures;
    }
    if (!check.stdout.includes("ok:")) {
      failures.push(`${summarizeFailure("valid check missing ok summary", check)}`);
    }

    const test = runCompiler(["test", file], opts.timeoutMs);
    if (test.crash) failures.push(summarizeFailure("crash/hang on test", test));
    else if (test.status !== 0) failures.push(summarizeFailure("valid test should exit 0", test));
    else {
      const summary = test.stdout.trim().split("\n").pop() || "";
      const expectedSummary = `${spec.tests} passed; 0 failed`;
      if (summary !== expectedSummary) {
        failures.push(
          `valid test summary mismatch: expected "${expectedSummary}", got "${summary}"\n${summarizeFailure("test output", test)}`,
        );
      }
    }

    // `crips test` is interpreter-only by CLI definition; `run --interp`
    // provides the differential execution of the generated main oracle.
    const run = runCompiler(["run", "--interp", file], opts.timeoutMs);
    if (run.crash) failures.push(summarizeFailure("crash/hang on run --interp", run));
    else if (run.status !== 0) failures.push(summarizeFailure("valid run --interp should exit 0", run));
    else if (run.stdout !== `${spec.mainExpected}\n`) {
      failures.push(
        `valid run --interp oracle mismatch: expected ${JSON.stringify(spec.mainExpected + "\n")}, got ${JSON.stringify(run.stdout)}`,
      );
    }
  } else {
    if (!check.crash) {
      if (check.status === 0) {
        failures.push(`${summarizeFailure("invalid program unexpectedly passed check", check)}`);
      } else {
        const output = `${check.stdout}\n${check.stderr}`;
        if (!output.trim()) {
          failures.push("invalid program produced no diagnostic output");
        }
        if (spec.expected && !output.includes(spec.expected)) {
          failures.push(
            `invalid diagnostic missing expected substring ${JSON.stringify(spec.expected)}\n${summarizeFailure("actual diagnostic", check)}`,
          );
        }
      }
    }
    const test = runCompiler(["test", file], opts.timeoutMs);
    if (test.crash) failures.push(summarizeFailure("crash/hang on invalid test", test));
    else if (test.status === 0) {
      failures.push(summarizeFailure("invalid program unexpectedly passed test", test));
    }
  }
  return failures;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (!fs.existsSync(BIN)) {
    throw new Error(`compiler binary not found at ${BIN}; build it with cargo build --manifest-path compiler/Cargo.toml`);
  }
  fs.mkdirSync(WORK_ROOT, { recursive: true });
  const runDir = fs.mkdtempSync(path.join(WORK_ROOT, "run-"));
  const helpers = makeHelpers(opts.seed);

  let validCount = 0;
  let invalidCount = 0;
  let passed = 0;
  const failures = [];
  const sourceCache = new Map(); // keep invalid/valid generators aligned deterministically

  try {
    for (let i = 0; i < opts.count; i++) {
      const mode = i % 4;
      const round = Math.floor(i / 4);
      let spec;
      let kind;
      if (mode === 0 || mode === 1) {
        const g =
          validGenerators[
            (round + (mode === 1 ? 2 : 0) + Math.abs(opts.seed)) % validGenerators.length
          ];
        kind = g.name;
        const out = g(helpers, opts.seed, i);
        spec = { valid: true, ...out };
        validCount++;
      } else if (mode === 2) {
        const g =
          invalidGenerators[
            (round + Math.abs(opts.seed)) % invalidGenerators.length
          ];
        kind = g.name;
        const out = g(helpers, opts.seed, i);
        spec = { valid: false, ...out };
        invalidCount++;
      } else {
        const g =
          malformedGenerators[
            (round + Math.abs(opts.seed)) % malformedGenerators.length
          ];
        kind = g.name;
        const out = g(helpers, opts.seed, i);
        spec = { valid: false, ...out };
        invalidCount++;
      }
      sourceCache.set(i, spec.source);
      const file = path.join(runDir, `case_${String(i).padStart(3, "0")}.crips`);
      fs.writeFileSync(file, spec.source, "utf8");
      const result = checkCase(i, spec, file, opts);
      if (result.length === 0) {
        passed++;
        if (opts.verbose) {
          console.log(`ok   [${String(i).padStart(3, "0")}] ${spec.valid ? "valid  " : "invalid"} ${kind}`);
        }
      } else {
        failures.push(...result.map((f) => `case ${i} (${kind}):\n${f}`));
        console.log(`FAIL [${String(i).padStart(3, "0")}] ${spec.valid ? "valid  " : "invalid"} ${kind}`);
      }
    }
  } finally {
    if (!opts.keep) {
      fs.rmSync(runDir, { recursive: true, force: true });
      try {
        fs.rmdirSync(WORK_ROOT);
      } catch {
        // Keep WORK_ROOT if something else is present.
      }
    } else {
      console.log(`kept work files in ${runDir}`);
    }
  }

  if (failures.length > 0) {
    console.error(`\n${failures.length} fuzz failure(s):\n`);
    for (const f of failures) console.error(f);
    console.error(
      `fuzz: seed=${opts.seed} count=${opts.count} valid=${validCount} invalid=${invalidCount} passed=${passed} failed=${opts.count - passed}`,
    );
    process.exit(1);
  }

  console.log(
    `fuzz: OK seed=${opts.seed} count=${opts.count} valid=${validCount} invalid=${invalidCount} passed=${passed} failed=0`,
  );
}

try {
  main();
} catch (err) {
  console.error(`fuzz harness error: ${err.message}`);
  process.exit(2);
}
