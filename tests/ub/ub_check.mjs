#!/usr/bin/env node
// Deterministic, Miri-style dynamic UB / contract checker for the crips v0.1
// safe/unsafe surface, plus an exhaustive small-state ownership/territory/task
// explorer.  The compiler currently has no raw-pointer language, so this
// harness models the runtime contracts directly:
//
//   - moves / use-after-move / Copy-by-value / reinitialization
//   - edit aliasing and shared-view exclusivity (NLL loan end transitions)
//   - stored views, dangling/stale views, view escape and hidden region origins
//   - checked overflow, division by zero, bounds and assert panics
//   - territory tree ordering, reverse-declaration release order, Release calls
//   - task Transfer/Share capture, one-shot await, view-loan lifetime until join,
//     and auto-join of un-awaited child tasks at scope/cane exit
//
// It imports and executes concrete source cases from tests/ub/ub_cases/ and
// tests/ub/panics/ with a small S-expression reader + abstract ownership
// interpreter, cross-checks the adversarial fixture corpus, and explores a
// finite transition system to exhaustion (complementing model_check.mjs, whose
// depth-4 bounded search uses fresh IDs and has fewer orthogonal state axes).
//
// Run from the repository root:
//   node tests/ub/ub_check.mjs
//
// No compiler source is modified or imported by this script.

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

// ---------------------------------------------------------------------------
// S-expression reader (small deterministic reader for concrete source cases).
// ---------------------------------------------------------------------------

function tokenizeSexpr(src) {
  const tokens = [];
  let i = 0;
  while (i < src.length) {
    const c = src[i];
    if (/\s/.test(c)) {
      i++;
      continue;
    }
    if (c === ";") {
      while (i < src.length && src[i] !== "\n") i++;
      continue;
    }
    if (c === "(" || c === ")") {
      tokens.push({ kind: c });
      i++;
      continue;
    }
    if (c === '"') {
      i++;
      let out = "";
      while (i < src.length) {
        const ch = src[i++];
        if (ch === '"') break;
        if (ch === "\\") {
          if (i >= src.length) throw new Error("unterminated string escape");
          const e = src[i++];
          if (e === "n") out += "\n";
          else if (e === "r") out += "\r";
          else if (e === "t") out += "\t";
          else if (e === '"') out += '"';
          else if (e === "\\") out += "\\";
          else if (e === "u" && src[i] === "{") {
            i++;
            let hex = "";
            while (i < src.length && src[i] !== "}") hex += src[i++];
            if (src[i] !== "}") throw new Error("unterminated unicode escape");
            i++;
            out += String.fromCodePoint(parseInt(hex, 16));
          } else out += e;
        } else {
          out += ch;
        }
      }
      tokens.push({ kind: "string", value: out });
      continue;
    }
    let start = i;
    while (i < src.length && !/[\s()]/.test(src[i]) && src[i] !== ";") i++;
    tokens.push({ kind: "atom", value: src.slice(start, i) });
  }
  return tokens;
}

function parseSexprs(src) {
  const tokens = tokenizeSexpr(src);
  let pos = 0;
  function parseOne() {
    if (pos >= tokens.length) throw new Error("unexpected EOF");
    const tok = tokens[pos++];
    if (tok.kind === "(") {
      const list = [];
      while (pos < tokens.length && tokens[pos].kind !== ")") {
        list.push(parseOne());
      }
      if (pos >= tokens.length) throw new Error("unclosed '('");
      pos++;
      return list;
    }
    if (tok.kind === ")") throw new Error("unexpected ')'");
    if (tok.kind === "string") return { str: tok.value };
    return tok.value;
  }
  const forms = [];
  while (pos < tokens.length) forms.push(parseOne());
  return forms;
}

function isTextNode(x) {
  return x && typeof x === "object" && typeof x.str === "string";
}

function isSymbolNode(x) {
  return typeof x === "string" && !/^-?[0-9]+$/.test(x) && x !== "true" && x !== "false";
}

// ---------------------------------------------------------------------------
// Types and marker contracts.
// ---------------------------------------------------------------------------

function namedTy(name, args = []) {
  return { tag: "named", name, args };
}
function viewTy(inner) {
  return { tag: "view", inner };
}
function editTy(inner) {
  return { tag: "edit", inner };
}
function takeTy(inner) {
  return { tag: "take", inner };
}

function parseTypeNode(node) {
  if (node === undefined) return namedTy("Error");
  if (typeof node === "string") return namedTy(node);
  if (isTextNode(node)) return namedTy("Text");
  if (Array.isArray(node)) {
    if (node.length === 0) return namedTy("Unit");
    const head = node[0];
    if (head === "view" || head === "edit" || head === "take") {
      return { tag: head, inner: parseTypeNode(node[1]) };
    }
    if (typeof head === "string") {
      return namedTy(head, node.slice(1).map(parseTypeNode));
    }
  }
  return namedTy("Error");
}

function typeKey(t) {
  if (!t) return "?";
  if (t.tag === "named") {
    return t.args && t.args.length ? `${t.name}<${t.args.map(typeKey).join(",")}>` : t.name;
  }
  return `${t.tag}(${typeKey(t.inner)})`;
}

const SCALAR_COPY_NAMES = new Set([
  "Unit",
  "Bool",
  "Char",
  "Int",
  "Float",
  "F32",
  "F64",
  "I8",
  "I16",
  "I32",
  "I64",
  "U8",
  "U16",
  "U32",
  "U64",
  "ISize",
  "USize",
]);

const TRANSFER_SCALAR_NAMES = new Set([
  "Unit",
  "Bool",
  "Char",
  "Int",
  "Float",
  "F32",
  "F64",
  "I8",
  "I16",
  "I32",
  "I64",
  "U8",
  "U16",
  "U32",
  "U64",
  "ISize",
  "USize",
  "Text",
  "Bytes",
  "Range",
]);

const SHARE_SCALAR_NAMES = TRANSFER_SCALAR_NAMES;

function parseProgram(src, label) {
  const meta = {};
  for (const line of src.split("\n")) {
    const m = /^\s*;;\s*ub-check:\s*(.*)$/.exec(line);
    if (m) {
      for (const part of m[1].trim().split(/\s+/)) {
        const eq = part.indexOf("=");
        if (eq > 0) meta[part.slice(0, eq)] = part.slice(eq + 1);
      }
    }
  }
  const forms = parseSexprs(src);
  const setForm = forms.find((f) => Array.isArray(f) && f[0] === "set");
  const items = setForm ? setForm.slice(2) : forms;
  const prog = {
    label,
    meta,
    setName: setForm ? setForm[1] : "Main",
    blueprints: {},
    canes: {},
    releaseMethods: {},
    copyTypes: new Set(),
    transferTypes: new Set(),
    shareTypes: new Set(),
  };

  function parseCane(node, fallbackName) {
    let idx = 1;
    let name = fallbackName;
    if (typeof node[1] === "string") {
      name = node[1];
      idx = 2;
    } else if (Array.isArray(node[1]) && Array.isArray(node[1][0])) {
      // anonymous cane: (cane ((x Int)) -> T body...)
      name = fallbackName || "<lambda>";
      idx = 1;
    } else if (Array.isArray(node[1])) {
      // generic named cane header (not used by the concrete model cases)
      name = fallbackName || "<generic>";
      idx = 2;
    }
    const paramsNode = node[idx++];
    if (node[idx] !== "->") throw new Error(`${label}: malformed cane ${name}: missing ->`);
    idx++;
    const retNode = node[idx++];
    const body = node.slice(idx);
    const params = (paramsNode || []).map((p) => {
      if (!Array.isArray(p) || typeof p[0] !== "string") {
        throw new Error(`${label}: malformed parameter in ${name}`);
      }
      let mode = "view";
      let tyNode = p[1];
      if (Array.isArray(tyNode) && ["view", "edit", "take"].includes(tyNode[0])) {
        mode = tyNode[0];
        tyNode = tyNode[1];
      }
      return { name: p[0], mode, ty: parseTypeNode(tyNode) };
    });
    return { name, params, ret: parseTypeNode(retNode), body, node };
  }

  for (const item of items) {
    if (!Array.isArray(item) || typeof item[0] !== "string") continue;
    const head = item[0];
    if (head === "blueprint") {
      const name = item[1];
      if (typeof name !== "string") continue;
      const fields = [];
      for (const f of item.slice(2)) {
        if (!Array.isArray(f) || typeof f[0] !== "string") continue;
        if (f[0] === "case") continue;
        fields.push({ name: f[0], ty: parseTypeNode(f[1]) });
      }
      prog.blueprints[name] = { name, fields };
    } else if (head === "implement") {
      const contract = item[1];
      const typeNode = item[2];
      const typeName = typeof typeNode === "string" ? typeNode : typeNode && typeNode[0];
      if (contract === "Copy" && typeof typeName === "string") {
        prog.copyTypes.add(typeName);
      } else if (contract === "Transfer" && typeof typeName === "string") {
        prog.transferTypes.add(typeName);
      } else if (contract === "Share" && typeof typeName === "string") {
        prog.shareTypes.add(typeName);
      } else if (contract === "Release" && typeof typeName === "string") {
        const caneNode = item.slice(3).find((x) => Array.isArray(x) && x[0] === "cane");
        if (caneNode) {
          const method = parseCane(caneNode, "release");
          prog.releaseMethods[typeName] = method;
        }
      }
    } else if (head === "cane") {
      const cane = parseCane(item, null);
      prog.canes[cane.name] = cane;
    }
  }
  return prog;
}

function isCopyType(prog, ty) {
  if (!ty) return false;
  if (ty.tag === "view" || ty.tag === "edit" || ty.tag === "take") return true;
  if (ty.tag !== "named") return false;
  if (SCALAR_COPY_NAMES.has(ty.name)) return true;
  if (prog.copyTypes.has(ty.name)) {
    const bp = prog.blueprints[ty.name];
    if (!bp) return true;
    return bp.fields.every((f) => isCopyType(prog, f.ty));
  }
  return false;
}

function isTransferType(prog, ty) {
  if (!ty) return false;
  if (ty.tag === "view") return isShareType(prog, ty.inner);
  if (ty.tag === "edit" || ty.tag === "take") return false;
  if (ty.tag !== "named") return false;
  if (TRANSFER_SCALAR_NAMES.has(ty.name)) return true;
  if (prog.transferTypes.has(ty.name)) return true;
  if (["Rc", "Weak", "RefCell", "Cell", "List", "Box", "Map", "Set"].includes(ty.name)) return false;
  if (ty.name === "Arc") {
    return ty.args.every((a) => isTransferType(prog, a) && isShareType(prog, a));
  }
  if (ty.name === "Mutex" || ty.name === "RwLock") {
    return ty.args.every((a) => isTransferType(prog, a));
  }
  const bp = prog.blueprints[ty.name];
  if (bp) {
    return bp.fields.every((f) => isTransferType(prog, f.ty));
  }
  return false;
}

function isShareType(prog, ty) {
  if (!ty) return false;
  if (ty.tag === "view") return isShareType(prog, ty.inner);
  if (ty.tag === "edit" || ty.tag === "take") return false;
  if (ty.tag !== "named") return false;
  if (SHARE_SCALAR_NAMES.has(ty.name)) return true;
  if (prog.shareTypes.has(ty.name)) return true;
  if (
    [
      "Rc",
      "Weak",
      "List",
      "Box",
      "Map",
      "Set",
      "Mutex",
      "RwLock",
      "Cell",
      "RefCell",
      "Task",
    ].includes(ty.name)
  ) {
    return false;
  }
  if (ty.name === "Arc") {
    return ty.args.every((a) => isTransferType(prog, a) && isShareType(prog, a));
  }
  const bp = prog.blueprints[ty.name];
  if (bp) {
    return bp.fields.every((f) => isShareType(prog, f.ty));
  }
  return false;
}

function isViewLikeTy(ty) {
  return ty && (ty.tag === "view" || ty.tag === "edit");
}

// ---------------------------------------------------------------------------
// Runtime values and traps.
// ---------------------------------------------------------------------------

class TrapSignal extends Error {
  constructor(kind, code, message) {
    super(`${kind}:${code}:${message}`);
    this.kind = kind;
    this.code = code;
    this.detail = message;
  }
}
class ReturnSignal {
  constructor(rv) {
    this.rv = rv;
  }
}

const UNIT_VAL = { kind: "unit", ty: namedTy("Unit") };
function mkInt(v) {
  return { kind: "int", v: BigInt(v), ty: namedTy("Int") };
}
function mkBool(v) {
  return { kind: "bool", v: !!v, ty: namedTy("Bool") };
}
function mkText(s) {
  return { kind: "text", v: String(s), ty: namedTy("Text") };
}
function mkUnit() {
  return UNIT_VAL;
}
function owned(value, ty) {
  return { kind: "owned", value, ty: ty || value.ty };
}
function placeRv(placeId) {
  return { kind: "place", placeId };
}
function viewRv(rootId, ty) {
  return { kind: "view", rootId, ty };
}

const I64_MIN = -(1n << 63n);
const I64_MAX = (1n << 63n) - 1n;

function displayValue(v) {
  if (!v) return "";
  if (v.kind === "unit") return "()";
  if (v.kind === "int") return v.v.toString();
  if (v.kind === "bool") return v.v ? "true" : "false";
  if (v.kind === "text") return v.v;
  if (v.kind === "list") return `[${v.items.map(displayValue).join(", ")}]`;
  if (v.kind === "record") return `${v.type}(${Object.entries(v.fields).map(([k, x]) => `${k}=${displayValue(x)}`).join(",")})`;
  if (v.kind === "box") return `box(${displayValue(v.inner)})`;
  if (v.kind === "task") return `<task ${v.id}>`;
  return String(v);
}

// ---------------------------------------------------------------------------
// Mini abstract ownership interpreter (concrete source cases).
// ---------------------------------------------------------------------------

class MiniRuntime {
  constructor(prog) {
    this.prog = prog;
    this.nextId = 1;
    this.territories = {};
    this.places = {};
    this.loans = {};
    this.tasks = {};
    this.output = [];
    this.releaseLog = [];
    this.closeOrder = [];
    this.rootTerritory = this.addTerritory(null, "root");
  }

  freshId() {
    return this.nextId++;
  }

  addTerritory(parent, kind) {
    const id = this.freshId();
    this.territories[id] = {
      id,
      parent,
      kind,
      open: true,
      bindings: [],
      tasks: [],
    };
    return id;
  }

  addPlace(terrId, spec) {
    const id = this.freshId();
    const p = {
      id,
      name: spec.name,
      territory: terrId,
      ty: spec.ty,
      mutable: !!spec.mutable,
      state: "live",
      value: spec.value !== undefined ? spec.value : undefined,
      isView: !!spec.isView,
      isEdit: !!spec.isEdit,
      rootId: spec.rootId ?? null,
      loanId: spec.loanId ?? null,
      paramMode: spec.paramMode ?? null,
      isParam: !!spec.isParam,
      synthetic: !!spec.synthetic,
      movedInto: "",
    };
    this.places[id] = p;
    if (!p.synthetic) {
      const t = this.territories[terrId];
      if (!t) throw new Error(`internal: missing territory ${terrId}`);
      t.bindings.push(id);
    }
    return id;
  }

  territoryOfPlace(pid) {
    const p = this.places[pid];
    return p ? this.territories[p.territory] : null;
  }

  resolveRootId(pid) {
    let p = this.places[pid];
    let guard = 0;
    while (p && (p.isView || p.isEdit) && p.rootId != null && guard++ < 16) {
      p = this.places[p.rootId];
    }
    return p ? p.id : null;
  }

  activeLoansOn(rootId) {
    return Object.values(this.loans).filter((l) => l.active && l.root === rootId);
  }

  addLoan(rootId, kind, opts = {}) {
    const root = this.places[rootId];
    if (!root) throw new Error(`internal: loan on unknown place ${rootId}`);
    if (root.state !== "live") {
      const code = root.state === "moved" ? "use_after_move" : "dangling_view";
      throw new TrapSignal("violation", code, `cannot borrow \`${root.name}\` (${root.state})`);
    }
    if (!this.territories[root.territory].open) {
      throw new TrapSignal("violation", "dangling_view", `\`${root.name}\` belongs to a closed territory`);
    }
    const existing = this.activeLoansOn(rootId);
    if (kind === "edit" && existing.length > 0) {
      throw new TrapSignal(
        "violation",
        "edit_conflict",
        `\`${root.name}\` cannot be edited while a view/edit loan is live`,
      );
    }
    if (kind === "view" && existing.some((l) => l.kind === "edit")) {
      throw new TrapSignal(
        "violation",
        "edit_conflict",
        `\`${root.name}\` cannot be viewed while edited`,
      );
    }
    const id = this.freshId();
    this.loans[id] = {
      id,
      root: rootId,
      kind,
      active: true,
      taskId: opts.taskId ?? null,
      bindingId: opts.bindingId ?? null,
    };
    return id;
  }

  validateReadPlace(pid) {
    const p = this.places[pid];
    if (!p) throw new TrapSignal("violation", "unknown_place", `unknown place ${pid}`);
    const terr = this.territories[p.territory];
    if (!terr || !terr.open) {
      throw new TrapSignal("violation", "use_after_close", `\`${p.name}\` belongs to a closed territory`);
    }
    if (p.isView) {
      const loan = this.loans[p.loanId];
      if (!loan || !loan.active) {
        throw new TrapSignal("violation", "stale_view", `view \`${p.name}\` is no longer active`);
      }
      const root = this.places[p.rootId];
      if (
        !root ||
        root.state !== "live" ||
        !this.territories[root.territory] ||
        !this.territories[root.territory].open
      ) {
        throw new TrapSignal("violation", "dangling_view", `view \`${p.name}\` points at a dead owner`);
      }
      if (this.activeLoansOn(root.id).some((l) => l.kind === "edit")) {
        throw new TrapSignal("violation", "read_while_edited", `\`${p.name}\` cannot be read while its owner is edited`);
      }
      return root;
    }
    if (p.isEdit) {
      const loan = this.loans[p.loanId];
      if (!loan || !loan.active) {
        throw new TrapSignal("violation", "stale_edit", `edit alias \`${p.name}\` is no longer active`);
      }
      const root = this.places[p.rootId];
      if (!root || root.state !== "live" || !this.territories[root.territory].open) {
        throw new TrapSignal("violation", "dangling_edit", `edit alias \`${p.name}\` points at a dead owner`);
      }
      return root;
    }
    if (p.state === "moved") {
      throw new TrapSignal(
        "violation",
        "use_after_move",
        `\`${p.name}\` was moved into ${p.movedInto || "a move"} and cannot be used here`,
      );
    }
    if (p.state === "uninit") {
      throw new TrapSignal("violation", "use_uninit", `\`${p.name}\` is not initialized`);
    }
    if (p.state !== "live") {
      throw new TrapSignal("violation", "use_after_close", `\`${p.name}\` is ${p.state}`);
    }
    if (this.activeLoansOn(p.id).some((l) => l.kind === "edit")) {
      throw new TrapSignal("violation", "read_while_edited", `\`${p.name}\` cannot be read while edited`);
    }
    return p;
  }

  readPlaceValue(pid) {
    const p = this.validateReadPlace(pid);
    return p.value;
  }

  movePlace(pid, dest) {
    const p = this.places[pid];
    if (!p) throw new TrapSignal("violation", "unknown_place", `unknown place ${pid}`);
    const terr = this.territories[p.territory];
    if (!terr || !terr.open) {
      throw new TrapSignal("violation", "use_after_close", `\`${p.name}\` belongs to a closed territory`);
    }
    if (p.isView || p.isEdit) {
      throw new TrapSignal("violation", "cannot_move_view", `cannot move the view \`${p.name}\` into ${dest}`);
    }
    if (p.state === "moved") {
      throw new TrapSignal(
        "violation",
        "use_after_move",
        `\`${p.name}\` was already moved into ${p.movedInto || "a previous move"}`,
      );
    }
    if (p.state === "uninit") {
      throw new TrapSignal("violation", "use_uninit", `\`${p.name}\` is not initialized`);
    }
    if (p.state !== "live") {
      throw new TrapSignal("violation", "use_after_close", `\`${p.name}\` is ${p.state}`);
    }
    if (isCopyType(this.prog, p.ty)) {
      return p.value;
    }
    if (this.activeLoansOn(p.id).length > 0) {
      throw new TrapSignal("violation", "move_while_borrowed", `\`${p.name}\` cannot be moved while borrowed`);
    }
    p.state = "moved";
    p.movedInto = dest;
    const val = p.value;
    p.value = undefined;
    return val;
  }

  writePlace(pid, newValue, fieldName) {
    const p = this.places[pid];
    if (!p) throw new TrapSignal("violation", "unknown_place", `unknown place ${pid}`);
    const terr = this.territories[p.territory];
    if (!terr || !terr.open) {
      throw new TrapSignal("violation", "use_after_close", `\`${p.name}\` belongs to a closed territory`);
    }
    let target;
    if (p.isView) {
      throw new TrapSignal("violation", "readonly_write", `cannot write through the read-only view '${p.name}'`);
    }
    if (p.isEdit) {
      const loan = this.loans[p.loanId];
      if (!loan || !loan.active) {
        throw new TrapSignal("violation", "stale_edit", `edit alias \`${p.name}\` is no longer active`);
      }
      target = this.places[p.rootId];
      if (!target || target.state !== "live" || !this.territories[target.territory].open) {
        throw new TrapSignal("violation", "dangling_edit", `edit alias \`${p.name}\` points at a dead owner`);
      }
    } else {
      if (!p.mutable) {
        throw new TrapSignal("violation", "not_mutable", `\`${p.name}\` is not mutable`);
      }
      if (this.activeLoansOn(p.id).length > 0) {
        throw new TrapSignal(
          "violation",
          "edit_conflict",
          `\`${p.name}\` cannot be edited while a view/edit loan is live`,
        );
      }
      target = p;
    }
    if (fieldName !== undefined) {
      if (!target.value || target.value.kind !== "record") {
        throw new TrapSignal("violation", "bad_field", `\`${target.name}\` is not a record`);
      }
      if (!(fieldName in target.value.fields)) {
        throw new TrapSignal("violation", "bad_field", `\`${target.name}\` has no field \`${fieldName}\``);
      }
      const old = target.value.fields[fieldName];
      this.releaseValue(old, old ? old.ty : null, target.territory);
      target.value.fields[fieldName] = newValue;
    } else {
      if (target.value !== undefined) {
        this.releaseValue(target.value, target.value.ty || target.ty, target.territory);
      }
      target.value = newValue;
      target.ty = newValue.ty || target.ty;
      target.state = "live";
      target.movedInto = "";
    }
  }

  invokeRelease(method, value, parentTerrId) {
    const synthId = this.freshId();
    this.places[synthId] = {
      id: synthId,
      name: "<release-self>",
      territory: parentTerrId,
      ty: value.ty,
      mutable: true,
      state: "live",
      value,
      isView: false,
      isEdit: false,
      rootId: null,
      loanId: null,
      paramMode: null,
      isParam: false,
      synthetic: true,
      movedInto: "",
    };
    const loanId = this.addLoan(synthId, "edit", {});
    const childTid = this.addTerritory(parentTerrId, "release-call");
    const selfPid = this.addPlace(childTid, {
      name: "self",
      ty: value.ty,
      mutable: true,
      isEdit: true,
      rootId: synthId,
      loanId,
      paramMode: "edit",
      isParam: true,
    });
    this.loans[loanId].bindingId = selfPid;
    const scope = { vars: new Map([["self", selfPid]]), parent: null };
    const ctx = {
      territory: childTid,
      scope,
      ret: method.ret,
      allowedRoots: new Map([[synthId, "edit"]]),
      takeParams: new Set(),
      caneName: method.name,
    };
    try {
      this.evalFunctionBody(method, ctx);
    } catch (e) {
      if (!(e instanceof ReturnSignal)) throw e;
    }
    this.closeTerritory(childTid);
    delete this.places[synthId];
  }

  releaseValue(value, ty, terrId) {
    if (value === undefined || value === null || !ty) return;
    if (isCopyType(this.prog, ty)) return;
    if (ty.tag === "view" || ty.tag === "edit" || ty.tag === "take") return;
    if (value.kind === "record") {
      const rel = this.prog.releaseMethods[value.type];
      if (rel) {
        this.invokeRelease(rel, value, terrId);
        return;
      }
      const bp = this.prog.blueprints[value.type];
      if (bp) {
        for (const f of bp.fields) {
          this.releaseValue(value.fields[f.name], f.ty, terrId);
        }
      }
      return;
    }
    if (value.kind === "list") {
      for (const it of value.items) this.releaseValue(it, it.ty, terrId);
      return;
    }
    if (value.kind === "box") {
      this.releaseValue(value.inner, value.inner.ty, terrId);
      return;
    }
  }

  closeTerritory(tid) {
    const t = this.territories[tid];
    if (!t || !t.open) return;
    for (const taskId of [...t.tasks]) {
      const task = this.tasks[taskId];
      if (task && !task.joined) {
        if (task.status === "running") this.finishTask(taskId);
        this.joinTask(taskId, { dropResult: true, auto: true });
      }
    }
    for (const other of Object.values(this.territories)) {
      if (other.parent === tid && other.open) {
        throw new TrapSignal(
          "violation",
          "child_territory_open",
          `child territory ${other.id} is still open while closing ${tid}`,
        );
      }
    }
    for (let i = t.bindings.length - 1; i >= 0; i--) {
      const p = this.places[t.bindings[i]];
      if (!p) continue;
      if (p.isView || p.isEdit) continue;
      if (p.state === "live" && !isCopyType(this.prog, p.ty)) {
        this.releaseLog.push({ territory: tid, binding: p.name, index: i });
        this.releaseValue(p.value, p.ty, tid);
      }
    }
    for (const loan of Object.values(this.loans)) {
      if (!loan.active) continue;
      if (loan.taskId != null) continue;
      const rootP = this.places[loan.root];
      const rootIn = rootP && rootP.territory === tid;
      let bindingIn = false;
      if (loan.bindingId != null) {
        const bp = this.places[loan.bindingId];
        bindingIn = !!bp && bp.territory === tid;
      }
      if (rootIn || bindingIn) loan.active = false;
    }
    for (const pid of t.bindings) {
      const p = this.places[pid];
      if (p) {
        p.state = "closed";
      }
    }
    t.open = false;
    this.closeOrder.push(tid);
    const violations = this.checkRuntimeInvariants();
    if (violations.length > 0) {
      throw new TrapSignal("violation", violations[0].code, violations[0].detail);
    }
  }

  checkRuntimeInvariants() {
    const violations = [];
    const add = (code, detail) => violations.push({ code, detail });
    const editCounts = new Map();
    const viewCounts = new Map();
    for (const loan of Object.values(this.loans)) {
      if (!loan.active) continue;
      const root = this.places[loan.root];
      if (!root) {
        add("active_loan_missing_root", `loan ${loan.id} has no root`);
        continue;
      }
      if (loan.taskId != null) {
        const task = this.tasks[loan.taskId];
        if (!task) add("task_loan_missing_task", `loan ${loan.id} references missing task`);
        else if (task.joined) add("task_loan_after_join", `task ${task.id} loan still active after join`);
      }
      if (!this.territories[root.territory] || !this.territories[root.territory].open) {
        add("active_loan_root_closed", `loan ${loan.id} rooted in closed territory`);
      }
      if (root.state !== "live") {
        add("active_loan_on_dead_binding", `loan ${loan.id} roots at ${root.name} (${root.state})`);
      }
      if (loan.kind === "edit") editCounts.set(root.id, (editCounts.get(root.id) || 0) + 1);
      else viewCounts.set(root.id, (viewCounts.get(root.id) || 0) + 1);
    }
    for (const [rootId, count] of editCounts) {
      if (count > 1) add("two_live_edits", `binding ${rootId} has ${count} live edits`);
      if ((viewCounts.get(rootId) || 0) > 0) add("edit_with_live_view", `binding ${rootId} has edit and view loans`);
    }
    for (const p of Object.values(this.places)) {
      if (p.synthetic) continue;
      const t = this.territories[p.territory];
      if (t && !t.open && p.state !== "closed") {
        add("closed_territory_live_binding", `binding ${p.name} is ${p.state} in closed territory ${t.id}`);
      }
      if (p.isView && p.state === "live") {
        const loan = this.loans[p.loanId];
        if (!loan || !loan.active) add("stale_live_view", `view ${p.name} is live without an active loan`);
        else {
          const root = this.places[p.rootId];
          if (!root || root.state !== "live" || !this.territories[root.territory].open) {
            add("dangling_view", `view ${p.name} points at a dead owner`);
          }
          if (this.activeLoansOn(p.rootId).some((l) => l.kind === "edit")) {
            add("view_while_edited", `view ${p.name} is live while its owner is edited`);
          }
        }
      }
      if (p.isEdit && p.state === "live") {
        const loan = this.loans[p.loanId];
        if (!loan || !loan.active) add("stale_live_edit", `edit alias ${p.name} is live without an active loan`);
      }
    }
    // Territory tree: no cycles, no dangling parent, child closes before parent,
    // closed territories have no open children or active rooted loans/tasks.
    for (const t of Object.values(this.territories)) {
      const seen = new Set();
      let cur = t;
      while (cur && cur.parent != null) {
        if (seen.has(cur.id)) {
          add("territory_cycle", `territory cycle at ${cur.id}`);
          break;
        }
        seen.add(cur.id);
        const parent = this.territories[cur.parent];
        if (!parent) {
          add("territory_missing_parent", `territory ${cur.id} missing parent ${cur.parent}`);
          break;
        }
        cur = parent;
      }
      if (!t.open) {
        for (const other of Object.values(this.territories)) {
          if (other.parent === t.id && other.open) {
            add("child_outlives_parent", `territory ${other.id} open while parent ${t.id} closed`);
          }
        }
        for (const other of Object.values(this.territories)) {
          if (other.parent === t.id) {
            const ci = this.closeOrder.indexOf(other.id);
            const pi = this.closeOrder.indexOf(t.id);
            if (ci < 0 || pi < 0 || ci > pi) {
              add("close_order_unsorted", `child ${other.id} not closed before parent ${t.id}`);
            }
          }
        }
        for (const pid of t.bindings) {
          const p = this.places[pid];
          if (p && p.state !== "closed") {
            add("closed_territory_live_binding", `binding ${p.name} is ${p.state} in closed territory ${t.id}`);
          }
        }
        for (const taskId of t.tasks) {
          const task = this.tasks[taskId];
          if (task && !task.joined) {
            add("closed_territory_unjoined_task", `territory ${t.id} closed with unjoined task ${taskId}`);
          }
        }
        for (const loan of Object.values(this.loans)) {
          if (!loan.active) continue;
          const root = this.places[loan.root];
          if (root && root.territory === t.id) {
            add("closed_territory_active_loan", `territory ${t.id} closed with active loan ${loan.id}`);
          }
        }
      }
    }
    // Tasks: child territory relation, joined implies done/closed, no child
    // outliving parent, task result type Transfer.
    for (const task of Object.values(this.tasks)) {
      const child = this.territories[task.childTerritory];
      const parent = this.territories[task.parentTerritory];
      if (!child || !parent) {
        add("task_missing_territory", `task ${task.id} missing territory`);
        continue;
      }
      if (child.parent !== task.parentTerritory) {
        add("task_tree_mismatch", `task ${task.id} child parent mismatch`);
      }
      if (task.joined) {
        if (task.status !== "done") add("joined_task_not_done", `joined task ${task.id} is ${task.status}`);
        if (child.open) add("joined_task_child_open", `joined task ${task.id} child still open`);
      }
      if (task.status === "running") {
        if (!child.open) add("running_task_child_closed", `running task ${task.id} child closed`);
        if (!parent.open) add("running_task_parent_closed", `running task ${task.id} parent closed`);
      }
      if (!parent.tasks.includes(task.id)) add("task_not_registered", `task ${task.id} missing from parent`);
      if (!isTransferType(this.prog, task.resultTy)) {
        add("task_result_non_transfer", `task ${task.id} result ${typeKey(task.resultTy)} is not Transfer`);
      }
      for (const loanId of task.viewLoanIds || []) {
        const loan = this.loans[loanId];
        if (!loan) continue;
        if (task.joined && loan.active) {
          add("task_view_loan_after_join", `task ${task.id} view loan ${loanId} still active after join`);
        }
        if (!task.joined && !loan.active) {
          add("task_view_loan_ended_early", `task ${task.id} view loan ${loanId} ended before join`);
        }
      }
    }
    return violations;
  }

  // -------------------------------------------------------------------------
  // Scopes/helpers.
  // -------------------------------------------------------------------------

  lookupPlace(scope, name) {
    let s = scope;
    while (s) {
      if (s.vars.has(name)) return s.vars.get(name);
      s = s.parent;
    }
    return null;
  }

  makeViewBinding(name, rootId, ctx, mutable, innerTy) {
    const root = this.places[rootId];
    if (!root) throw new TrapSignal("violation", "dangling_view", `unknown view root for \`${name}\``);
    if (root.state !== "live") {
      const code = root.state === "moved" ? "dangling_view" : "dangling_view";
      throw new TrapSignal("violation", code, `\`${root.name}\` is not live`);
    }
    if (!this.territories[root.territory].open) {
      throw new TrapSignal("violation", "dangling_view", `\`${root.name}\` belongs to a closed territory`);
    }
    if (this.activeLoansOn(rootId).some((l) => l.kind === "edit")) {
      throw new TrapSignal("violation", "edit_conflict", `\`${root.name}\` cannot be viewed while edited`);
    }
    const loanId = this.addLoan(rootId, "view", {});
    const pid = this.addPlace(ctx.territory, {
      name,
      ty: innerTy || root.ty,
      mutable,
      isView: true,
      rootId,
      loanId,
      paramMode: "view",
    });
    this.loans[loanId].bindingId = pid;
    return pid;
  }

  bindNew(name, expr, ctx, mutable, declaredTy) {
    const rv = this.evalExpr(expr, ctx);
    let pid;
    if (rv.kind === "place") {
      const p = this.places[rv.placeId];
      if (p.isView) {
        pid = this.makeViewBinding(name, p.rootId, ctx, mutable, declaredTy || p.ty);
      } else if (p.isEdit) {
        pid = this.makeViewBinding(name, p.rootId, ctx, mutable, declaredTy || p.ty);
      } else if (isCopyType(this.prog, p.ty)) {
        const val = this.readPlaceValue(p.id);
        pid = this.addPlace(ctx.territory, {
          name,
          ty: declaredTy || p.ty,
          mutable,
          value: val,
        });
      } else {
        const val = this.movePlace(p.id, `\`${name}\``);
        pid = this.addPlace(ctx.territory, {
          name,
          ty: declaredTy || p.ty,
          mutable,
          value: val,
        });
      }
    } else if (rv.kind === "view") {
      pid = this.makeViewBinding(name, rv.rootId, ctx, mutable, declaredTy || rv.ty);
    } else if (rv.kind === "owned") {
      pid = this.addPlace(ctx.territory, {
        name,
        ty: declaredTy || rv.ty || rv.value.ty,
        mutable,
        value: rv.value,
      });
      if (this.places[pid].ty.tag === "take") this.places[pid].ty = this.places[pid].ty.inner;
    } else {
      throw new Error(`internal: bad rv kind ${rv && rv.kind}`);
    }
    ctx.scope.vars.set(name, pid);
    return pid;
  }

  evalReadValue(expr, ctx) {
    const rv = this.evalExpr(expr, ctx);
    if (rv.kind === "place") return this.readPlaceValue(rv.placeId);
    if (rv.kind === "view") {
      const root = this.places[rv.rootId];
      if (!root || root.state !== "live" || !this.territories[root.territory].open) {
        throw new TrapSignal("violation", "dangling_view", "view points at a dead owner");
      }
      return root.value;
    }
    return rv.value;
  }

  evalOwnedValue(expr, ctx) {
    const rv = this.evalExpr(expr, ctx);
    if (rv.kind === "place") {
      const p = this.places[rv.placeId];
      if (p.isView || p.isEdit) {
        throw new TrapSignal("violation", "cannot_move_view", `cannot move the view \`${p.name}\``);
      }
      return this.movePlace(p.id, "value");
    }
    if (rv.kind === "view") {
      throw new TrapSignal("violation", "cannot_move_view", "cannot move a view as an owned value");
    }
    return rv.value;
  }

  resolveArgPlace(expr, ctx) {
    if (typeof expr === "string") {
      const pid = this.lookupPlace(ctx.scope, expr);
      if (pid == null) throw new TrapSignal("violation", "unknown_name", `unknown name '${expr}'`);
      const p = this.places[pid];
      const rootId = this.resolveRootId(pid);
      return { placeId: pid, rootId };
    }
    throw new TrapSignal("violation", "unsupported_view_argument", "view/edit argument must be a place");
  }

  evalFunctionBody(fn, ctx) {
    const body = fn.body || [];
    if (body.length === 0) return owned(mkUnit(), namedTy("Unit"));
    if (isViewLikeTy(fn.ret)) {
      for (let i = 0; i < body.length - 1; i++) {
        this.evalExpr(body[i], ctx);
      }
      return this.evalViewResult(body[body.length - 1], ctx);
    }
    for (let i = 0; i < body.length - 1; i++) {
      this.evalExpr(body[i], ctx);
    }
    return this.evalOwnedResult(body[body.length - 1], ctx);
  }

  evalOwnedResult(expr, ctx) {
    const rv = this.evalExpr(expr, ctx);
    if (rv.kind === "place") {
      const p = this.places[rv.placeId];
      if (p.isView || p.isEdit) {
        throw new TrapSignal("violation", "view_as_owned", "cannot return a view as an owned value");
      }
      const val = this.movePlace(p.id, "the caller");
      return owned(val, p.ty);
    }
    if (rv.kind === "view") {
      throw new TrapSignal("violation", "view_as_owned", "cannot return a view as an owned value");
    }
    return rv;
  }

  viewEscapeForRoot(rootId, ctx) {
    const root = this.places[rootId];
    if (!root) {
      throw new TrapSignal("violation", "view_escape_unknown", "this result points at an unknown owner");
    }
    if (!this.territories[root.territory].open) {
      throw new TrapSignal("violation", "dangling_view", "returned view points at a closed territory");
    }
    if (root.paramMode === "take") {
      throw new TrapSignal(
        "violation",
        "view_escape_take",
        `this result points into \`${root.name}\`, which was taken by value and is destroyed when this cane returns`,
      );
    }
    // Descendant local territory of the current function body?
    let cur = root.territory;
    let isDesc = false;
    let guard = 0;
    while (cur != null && guard++ < 64) {
      if (cur === ctx.territory) {
        isDesc = true;
        break;
      }
      const t = this.territories[cur];
      cur = t ? t.parent : null;
    }
    if (isDesc) {
      throw new TrapSignal(
        "violation",
        "view_escape_local",
        `this result points into \`${root.name}\`, which is destroyed when this cane returns`,
      );
    }
    throw new TrapSignal(
      "violation",
      "view_escape_unknown",
      "this result points into a value that does not survive the call",
    );
  }

  evalViewResult(expr, ctx) {
    if (Array.isArray(expr) && expr[0] === "if") {
      const cond = this.evalReadValue(expr[1], ctx);
      if (cond.kind !== "bool") throw new TrapSignal("violation", "type_error", "if condition is not Bool");
      return this.evalViewResult(cond.v ? expr[2] : expr[3], ctx);
    }
    if (Array.isArray(expr) && expr[0] === "do") {
      const rv = this.evalDo(expr, ctx);
      if (rv.kind === "view") {
        if (ctx.allowedRoots.has(rv.rootId)) return rv;
        return this.viewEscapeForRoot(rv.rootId, ctx);
      }
      if (rv.kind === "place") {
        const p = this.places[rv.placeId];
        if (p.isView || p.isEdit) {
          const rootId = p.rootId;
          if (ctx.allowedRoots.has(rootId)) return viewRv(rootId, p.ty);
          return this.viewEscapeForRoot(rootId, ctx);
        }
        if (p.paramMode === "take") return this.viewEscapeForRoot(p.id, ctx);
        if (ctx.allowedRoots.has(p.id)) return viewRv(p.id, p.ty);
        return this.viewEscapeForRoot(p.id, ctx);
      }
      throw new TrapSignal(
        "violation",
        "view_escape_unknown",
        "this result is a view but does not point into any input parameter",
      );
    }
    const rv = this.evalExpr(expr, ctx);
    if (rv.kind === "place") {
      const p = this.places[rv.placeId];
      if (p.isView || p.isEdit) {
        this.validateReadPlace(rv.placeId);
        const rootId = p.rootId;
        if (ctx.allowedRoots.has(rootId)) return viewRv(rootId, p.ty);
        return this.viewEscapeForRoot(rootId, ctx);
      }
      if (p.paramMode === "take") return this.viewEscapeForRoot(p.id, ctx);
      if (ctx.allowedRoots.has(p.id)) return viewRv(p.id, p.ty);
      return this.viewEscapeForRoot(p.id, ctx);
    }
    if (rv.kind === "view") {
      const root = this.places[rv.rootId];
      if (!root || root.state !== "live" || !this.territories[root.territory].open) {
        throw new TrapSignal("violation", "dangling_view", "returned view points at a dead owner");
      }
      if (ctx.allowedRoots.has(rv.rootId)) return rv;
      return this.viewEscapeForRoot(rv.rootId, ctx);
    }
    throw new TrapSignal(
      "violation",
      "view_escape_unknown",
      "this result is a view but does not point into any input parameter",
    );
  }

  evalReturn(expr, ctx) {
    if (isViewLikeTy(ctx.ret)) {
      const valueExpr = expr[1];
      if (valueExpr === undefined) {
        throw new TrapSignal("violation", "view_escape_unknown", "return of view without a value");
      }
      const rv = this.evalViewResult(valueExpr, ctx);
      throw new ReturnSignal(rv);
    }
    const valueExpr = expr[1];
    if (valueExpr === undefined) {
      throw new ReturnSignal(owned(mkUnit(), namedTy("Unit")));
    }
    const rv = this.evalOwnedResult(valueExpr, ctx);
    throw new ReturnSignal(rv);
  }

  evalDo(expr, parentCtx) {
    const childTid = this.addTerritory(parentCtx.territory, "do");
    const childScope = { vars: new Map(), parent: parentCtx.scope };
    const ctx = {
      territory: childTid,
      scope: childScope,
      ret: parentCtx.ret,
      allowedRoots: parentCtx.allowedRoots,
      takeParams: parentCtx.takeParams,
      caneName: parentCtx.caneName,
    };
    const forms = expr.slice(1);
    let rv = owned(mkUnit(), namedTy("Unit"));
    try {
      if (forms.length > 0) {
        for (let i = 0; i < forms.length - 1; i++) this.evalExpr(forms[i], ctx);
        rv = this.evalExpr(forms[forms.length - 1], ctx);
        if (rv.kind === "place") {
          const p = this.places[rv.placeId];
          if (p.territory === childTid || this.isDescendantTerritory(p.territory, childTid)) {
            if (p.isView || p.isEdit) {
              rv = viewRv(p.rootId, p.ty);
            } else if (isCopyType(this.prog, p.ty)) {
              rv = owned(this.readPlaceValue(p.id), p.ty);
            } else {
              rv = owned(this.movePlace(p.id, "do result"), p.ty);
            }
          } else if (p.isView || p.isEdit) {
            rv = viewRv(p.rootId, p.ty);
          }
        }
      }
    } catch (e) {
      if (e instanceof ReturnSignal) {
        this.closeTerritory(childTid);
      }
      throw e;
    }
    this.closeTerritory(childTid);
    return rv;
  }

  isDescendantTerritory(tid, ancestor) {
    let cur = tid;
    let guard = 0;
    while (cur != null && guard++ < 128) {
      if (cur === ancestor) return true;
      const t = this.territories[cur];
      cur = t ? t.parent : null;
    }
    return false;
  }

  callCane(cane, argNodes, callerCtx) {
    const childTid = this.addTerritory(callerCtx.territory, "cane");
    const scope = { vars: new Map(), parent: null };
    const calleeCtx = {
      territory: childTid,
      scope,
      ret: cane.ret,
      allowedRoots: new Map(),
      takeParams: new Set(),
      caneName: cane.name,
    };
    if (argNodes.length !== cane.params.length) {
      throw new TrapSignal(
        "violation",
        "arity_mismatch",
        `cane ${cane.name} expects ${cane.params.length} argument(s), got ${argNodes.length}`,
      );
    }
    for (let i = 0; i < cane.params.length; i++) {
      const param = cane.params[i];
      const arg = argNodes[i];
      if (param.mode === "view") {
        if (isCopyType(this.prog, param.ty)) {
          const val = this.evalReadValue(arg, callerCtx);
          const pid = this.addPlace(childTid, {
            name: param.name,
            ty: param.ty,
            mutable: false,
            value: val,
            paramMode: "view",
            isParam: true,
          });
          scope.vars.set(param.name, pid);
        } else {
          const { rootId } = this.resolveArgPlace(arg, callerCtx);
          const root = this.places[rootId];
          if (!root || root.state !== "live" || !this.territories[root.territory].open) {
            throw new TrapSignal("violation", "dangling_view", `cannot view \`${param.name}\` argument`);
          }
          if (this.activeLoansOn(rootId).some((l) => l.kind === "edit")) {
            throw new TrapSignal("violation", "edit_conflict", `\`${root.name}\` cannot be viewed while edited`);
          }
          const loanId = this.addLoan(rootId, "view", {});
          const pid = this.addPlace(childTid, {
            name: param.name,
            ty: param.ty,
            mutable: false,
            isView: true,
            rootId,
            loanId,
            paramMode: "view",
            isParam: true,
          });
          this.loans[loanId].bindingId = pid;
          scope.vars.set(param.name, pid);
          calleeCtx.allowedRoots.set(rootId, "view");
        }
      } else if (param.mode === "edit") {
        const { placeId, rootId } = this.resolveArgPlace(arg, callerCtx);
        const argPlace = this.places[placeId];
        const root = this.places[rootId];
        if (!root || root.state !== "live" || !this.territories[root.territory].open) {
          throw new TrapSignal("violation", "dangling_edit", "cannot edit a dead place");
        }
        if (argPlace.isView) {
          throw new TrapSignal("violation", "readonly_write", `cannot edit \`${argPlace.name}\` through a read-only view`);
        }
        if (argPlace.isEdit) {
          // Reborrowing an active edit alias is not modeled by the small interpreter.
          throw new TrapSignal("violation", "edit_conflict", `\`${argPlace.name}\` is already exclusively edited`);
        }
        if (!argPlace.mutable) {
          throw new TrapSignal(
            "violation",
            "not_mutable",
            `\`${argPlace.name}\` is not mutable; declare it with var or pass it as edit`,
          );
        }
        if (this.activeLoansOn(rootId).length > 0) {
          throw new TrapSignal(
            "violation",
            "edit_conflict",
            `\`${root.name}\` cannot be edited while a view/edit loan is live`,
          );
        }
        const loanId = this.addLoan(rootId, "edit", {});
        const pid = this.addPlace(childTid, {
          name: param.name,
          ty: param.ty,
          mutable: true,
          isEdit: true,
          rootId,
          loanId,
          paramMode: "edit",
          isParam: true,
        });
        this.loans[loanId].bindingId = pid;
        scope.vars.set(param.name, pid);
        calleeCtx.allowedRoots.set(rootId, "edit");
      } else if (param.mode === "take") {
        if (isCopyType(this.prog, param.ty)) {
          const val = this.evalReadValue(arg, callerCtx);
          const pid = this.addPlace(childTid, {
            name: param.name,
            ty: param.ty,
            mutable: false,
            value: val,
            paramMode: "take",
            isParam: true,
          });
          scope.vars.set(param.name, pid);
        } else {
          const rv = this.evalExpr(arg, callerCtx);
          let val;
          if (rv.kind === "place") {
            const p = this.places[rv.placeId];
            if (p.isView || p.isEdit) {
              throw new TrapSignal("violation", "cannot_move_view", `cannot move the view \`${p.name}\` into a take parameter`);
            }
            val = this.movePlace(p.id, `\`${cane.name}\``);
          } else if (rv.kind === "view") {
            throw new TrapSignal("violation", "cannot_move_view", "cannot move a view into a take parameter");
          } else {
            val = rv.value;
          }
          const pid = this.addPlace(childTid, {
            name: param.name,
            ty: param.ty,
            mutable: false,
            value: val,
            paramMode: "take",
            isParam: true,
          });
          calleeCtx.takeParams.add(pid);
          scope.vars.set(param.name, pid);
        }
      }
    }
    let resultRv;
    try {
      resultRv = this.evalFunctionBody(cane, calleeCtx);
    } catch (e) {
      if (e instanceof ReturnSignal) resultRv = e.rv;
      else throw e;
    }
    this.closeTerritory(childTid);
    return resultRv;
  }

  evalExpr(expr, ctx) {
    if (isTextNode(expr)) return owned(mkText(expr.str), namedTy("Text"));
    if (Array.isArray(expr)) {
      if (expr.length === 0) return owned(mkUnit(), namedTy("Unit"));
      const head = expr[0];
      if (typeof head === "string") {
        switch (head) {
          case "let":
          case "var": {
            let name;
            let valueExpr;
            let declaredTy = null;
            if (typeof expr[1] === "string" && expr.length === 3) {
              name = expr[1];
              valueExpr = expr[2];
            } else if (typeof expr[1] === "string" && expr.length === 4) {
              declaredTy = parseTypeNode(expr[1]);
              name = expr[2];
              valueExpr = expr[3];
            } else {
              declaredTy = parseTypeNode(expr[1]);
              name = expr[2];
              valueExpr = expr[3];
            }
            this.bindNew(name, valueExpr, ctx, head === "var", declaredTy);
            return owned(mkUnit(), namedTy("Unit"));
          }
          case "put!": {
            let targetName;
            let fieldName;
            let valueExpr;
            if (expr.length === 3) {
              targetName = expr[1];
              fieldName = undefined;
              valueExpr = expr[2];
            } else if (expr.length === 4) {
              targetName = expr[1];
              fieldName = expr[2];
              valueExpr = expr[3];
            } else {
              throw new TrapSignal("violation", "bad_form", "malformed put!");
            }
            const pid = this.lookupPlace(ctx.scope, targetName);
            if (pid == null) throw new TrapSignal("violation", "unknown_name", `unknown name '${targetName}'`);
            const newVal = this.evalOwnedValue(valueExpr, ctx);
            this.writePlace(pid, newVal, fieldName);
            return owned(mkUnit(), namedTy("Unit"));
          }
          case "get": {
            const objExpr = expr[1];
            const field = expr[2];
            let rec;
            if (typeof objExpr === "string") {
              const pid = this.lookupPlace(ctx.scope, objExpr);
              if (pid == null) throw new TrapSignal("violation", "unknown_name", `unknown name '${objExpr}'`);
              const rootPlace = this.validateReadPlace(pid);
              rec = rootPlace.value;
            } else {
              rec = this.evalReadValue(objExpr, ctx);
            }
            if (!rec || rec.kind !== "record") {
              throw new TrapSignal("violation", "bad_field", `cannot get field \`${field}\` of non-record`);
            }
            if (!(field in rec.fields)) {
              throw new TrapSignal("violation", "bad_field", `record ${rec.type} has no field \`${field}\``);
            }
            const fv = rec.fields[field];
            return owned(fv, fv.ty);
          }
          case "if": {
            const cond = this.evalReadValue(expr[1], ctx);
            if (cond.kind !== "bool") {
              throw new TrapSignal("violation", "type_error", "if condition is not Bool");
            }
            return this.evalExpr(cond.v ? expr[2] : expr[3], ctx);
          }
          case "do":
            return this.evalDo(expr, ctx);
          case "return":
            this.evalReturn(expr, ctx);
            break;
          case "while": {
            let iterations = 0;
            while (true) {
              const cond = this.evalReadValue(expr[1], ctx);
              if (cond.kind !== "bool") {
                throw new TrapSignal("violation", "type_error", "while condition is not Bool");
              }
              if (!cond.v) break;
              if (iterations++ > 100000) {
                throw new TrapSignal("violation", "loop_fuel", "while loop exceeded model fuel");
              }
              const bodyExpr = ["do", ...expr.slice(2)];
              this.evalDo(bodyExpr, ctx);
            }
            return owned(mkUnit(), namedTy("Unit"));
          }
          case "spawn":
            return this.evalSpawn(expr, ctx);
          case "await": {
            const tv = this.evalReadValue(expr[1], ctx);
            if (!tv || tv.kind !== "task") {
              throw new TrapSignal("violation", "type_error", "await expects a task handle");
            }
            const task = this.tasks[tv.id];
            if (!task) throw new TrapSignal("violation", "unknown_task", `unknown task ${tv.id}`);
            if (task.joined) {
              throw new TrapSignal("panic", "await_twice", `task ${task.id} was already awaited`);
            }
            if (task.status === "running") this.finishTask(task.id);
            const res = this.joinTask(task.id, { dropResult: false });
            return owned(res.value, res.ty);
          }
          case "unsafe":
            return this.evalDo(["do", ...expr.slice(1)], ctx);
          case "assert": {
            const cond = this.evalReadValue(expr[1], ctx);
            if (!cond || cond.kind !== "bool") {
              throw new TrapSignal("violation", "type_error", "assert expects Bool");
            }
            if (!cond.v) {
              let msg = "assertion failed";
              if (expr[2] !== undefined) {
                const m = this.evalReadValue(expr[2], ctx);
                if (m && m.kind === "text") msg = m.v;
              }
              throw new TrapSignal("panic", "assert", msg);
            }
            return owned(mkUnit(), namedTy("Unit"));
          }
          case "+":
          case "-":
          case "*":
          case "/":
          case "%": {
            if (head === "-" && expr.length === 2) {
              const a = this.intArg(expr[1], ctx);
              const r = -a;
              if (r < I64_MIN || r > I64_MAX) throw new TrapSignal("panic", "overflow", "integer overflow");
              return owned(mkInt(r), namedTy("Int"));
            }
            if (expr.length !== 3) {
              throw new TrapSignal("violation", "bad_form", `${head} expects 2 arguments`);
            }
            const a = this.intArg(expr[1], ctx);
            const b = this.intArg(expr[2], ctx);
            return owned(mkInt(this.checkedArith(head, a, b)), namedTy("Int"));
          }
          case "==":
          case "!=":
          case "<":
          case "<=":
          case ">":
          case ">=": {
            const a = this.evalReadValue(expr[1], ctx);
            const b = this.evalReadValue(expr[2], ctx);
            let res;
            if (a.kind === "int" && b.kind === "int") {
              if (head === "==") res = a.v === b.v;
              else if (head === "!=") res = a.v !== b.v;
              else if (head === "<") res = a.v < b.v;
              else if (head === "<=") res = a.v <= b.v;
              else if (head === ">") res = a.v > b.v;
              else res = a.v >= b.v;
            } else if (head === "==") res = displayValue(a) === displayValue(b);
            else if (head === "!=") res = displayValue(a) !== displayValue(b);
            else throw new TrapSignal("violation", "type_error", `${head} expects comparable values`);
            return owned(mkBool(res), namedTy("Bool"));
          }
          case "println": {
            const val = expr.length > 1 ? this.evalReadValue(expr[1], ctx) : mkUnit();
            this.output.push(displayValue(val));
            return owned(mkUnit(), namedTy("Unit"));
          }
          case "print": {
            const val = expr.length > 1 ? this.evalReadValue(expr[1], ctx) : mkUnit();
            if (this.output.length === 0) this.output.push("");
            this.output[this.output.length - 1] += displayValue(val);
            return owned(mkUnit(), namedTy("Unit"));
          }
          case "int->text": {
            const val = this.evalReadValue(expr[1], ctx);
            if (val.kind !== "int") throw new TrapSignal("violation", "type_error", "int->text expects Int");
            return owned(mkText(val.v.toString()), namedTy("Text"));
          }
          case "text-concat": {
            let out = "";
            for (const a of expr.slice(1)) {
              const v = this.evalReadValue(a, ctx);
              if (v.kind !== "text") throw new TrapSignal("violation", "type_error", "text-concat expects Text");
              out += v.v;
            }
            return owned(mkText(out), namedTy("Text"));
          }
          case "format": {
            const tmpl = this.evalReadValue(expr[1], ctx);
            if (tmpl.kind !== "text") throw new TrapSignal("violation", "type_error", "format template must be Text");
            const args = expr.slice(2).map((a) => this.evalReadValue(a, ctx));
            let out = "";
            let ai = 0;
            for (let i = 0; i < tmpl.v.length; i++) {
              if (tmpl.v[i] === "~" && tmpl.v[i + 1] === "a") {
                out += ai < args.length ? displayValue(args[ai++]) : "";
                i++;
              } else out += tmpl.v[i];
            }
            return owned(mkText(out), namedTy("Text"));
          }
          case "list": {
            const items = [];
            for (const a of expr.slice(1)) items.push(this.evalOwnedOrCopy(a, ctx));
            const elemTy = items.length ? items[0].ty : namedTy("Unknown");
            return owned({ kind: "list", items, ty: namedTy("List", [elemTy]) }, namedTy("List", [elemTy]));
          }
          case "at": {
            const seq = this.evalReadValue(expr[1], ctx);
            const idxVal = this.evalReadValue(expr[2], ctx);
            if (!seq || seq.kind !== "list") throw new TrapSignal("violation", "type_error", "at expects a List");
            if (!idxVal || idxVal.kind !== "int") throw new TrapSignal("violation", "type_error", "at index must be Int");
            if (idxVal.v < 0n || idxVal.v >= BigInt(seq.items.length)) {
              throw new TrapSignal("panic", "bounds", "list index out of bounds");
            }
            const item = seq.items[Number(idxVal.v)];
            return owned(item, item.ty);
          }
          case "len": {
            const val = this.evalReadValue(expr[1], ctx);
            if (val.kind === "list") return owned(mkInt(BigInt(val.items.length)), namedTy("Int"));
            if (val.kind === "text") return owned(mkInt(BigInt(val.v.length)), namedTy("Int"));
            throw new TrapSignal("violation", "type_error", "len expects List or Text");
          }
          case "box": {
            const inner = this.evalOwnedOrCopy(expr[1], ctx);
            const ty = namedTy("Box", [inner.ty]);
            return owned({ kind: "box", inner, ty }, ty);
          }
          case "clone": {
            const val = this.evalReadValue(expr[1], ctx);
            return owned(JSON.parse(JSON.stringify(val)), val.ty);
          }
          default:
            break;
        }
      }
    }
    if (Array.isArray(expr)) {
      const head = expr[0];
      if (typeof head === "string") {
        if (this.prog.canes[head]) {
          return this.callCane(this.prog.canes[head], expr.slice(1), ctx);
        }
        if (this.prog.blueprints[head]) {
          const bp = this.prog.blueprints[head];
          if (expr.length - 1 !== bp.fields.length) {
            throw new TrapSignal(
              "violation",
              "arity_mismatch",
              `constructor ${head} expects ${bp.fields.length} field(s)`,
            );
          }
          const fields = {};
          for (let i = 0; i < bp.fields.length; i++) {
            const f = bp.fields[i];
            if (isCopyType(this.prog, f.ty)) {
              fields[f.name] = this.evalReadValue(expr[i + 1], ctx);
            } else {
              fields[f.name] = this.evalOwnedValue(expr[i + 1], ctx);
            }
          }
          const ty = namedTy(head);
          return owned({ kind: "record", type: head, fields, ty }, ty);
        }
      }
    }
    if (typeof expr === "string") {
      if (expr === "true") return owned(mkBool(true), namedTy("Bool"));
      if (expr === "false") return owned(mkBool(false), namedTy("Bool"));
      if (/^-?[0-9]+$/.test(expr)) return owned(mkInt(BigInt(expr)), namedTy("Int"));
      const pid = this.lookupPlace(ctx.scope, expr);
      if (pid != null) return placeRv(pid);
      throw new TrapSignal("violation", "unknown_name", `unknown name '${expr}'`);
    }
    throw new TrapSignal("violation", "unsupported_expr", `cannot evaluate expression ${JSON.stringify(expr)}`);
  }

  intArg(expr, ctx) {
    const v = this.evalReadValue(expr, ctx);
    if (!v || v.kind !== "int") throw new TrapSignal("violation", "type_error", "arithmetic expects Int");
    return v.v;
  }

  checkedArith(op, a, b) {
    if (op === "+") {
      const r = a + b;
      if (r < I64_MIN || r > I64_MAX) throw new TrapSignal("panic", "overflow", "integer overflow");
      return r;
    }
    if (op === "-") {
      const r = a - b;
      if (r < I64_MIN || r > I64_MAX) throw new TrapSignal("panic", "overflow", "integer overflow");
      return r;
    }
    if (op === "*") {
      const r = a * b;
      if (r < I64_MIN || r > I64_MAX) throw new TrapSignal("panic", "overflow", "integer overflow");
      return r;
    }
    if (b === 0n) throw new TrapSignal("panic", "divzero", "integer division by zero");
    if (op === "/") {
      if (a === I64_MIN && b === -1n) throw new TrapSignal("panic", "overflow", "integer overflow");
      return a / b;
    }
    if (op === "%") {
      if (a === I64_MIN && b === -1n) throw new TrapSignal("panic", "overflow", "integer overflow");
      return a % b;
    }
    throw new Error(`internal: bad op ${op}`);
  }

  evalOwnedOrCopy(expr, ctx) {
    const rv = this.evalExpr(expr, ctx);
    if (rv.kind === "place") {
      const p = this.places[rv.placeId];
      if (p.isView || p.isEdit) {
        if (p.isView) return this.readPlaceValue(p.id);
        return this.readPlaceValue(p.id);
      }
      if (isCopyType(this.prog, p.ty)) return this.readPlaceValue(p.id);
      return this.movePlace(p.id, "value");
    }
    if (rv.kind === "view") {
      const root = this.places[rv.rootId];
      if (!root || root.state !== "live" || !this.territories[root.territory].open) {
        throw new TrapSignal("violation", "dangling_view", "view points at a dead owner");
      }
      return root.value;
    }
    return rv.value;
  }

  // -------------------------------------------------------------------------
  // Spawn / tasks / auto-join.
  // -------------------------------------------------------------------------

  parseSpawnClosure(expr) {
    if (Array.isArray(expr) && expr[0] === "cane") {
      let idx = 1;
      let name = "<task>";
      if (typeof expr[idx] === "string") {
        name = expr[idx++];
      }
      const paramsNode = expr[idx++];
      if (expr[idx] !== "->") throw new TrapSignal("violation", "bad_form", "malformed spawned closure");
      idx++;
      const ret = parseTypeNode(expr[idx++]);
      const body = expr.slice(idx);
      const params = (paramsNode || []).map((p) => {
        let mode = "view";
        let tyNode = p[1];
        if (Array.isArray(tyNode) && ["view", "edit", "take"].includes(tyNode[0])) {
          mode = tyNode[0];
          tyNode = tyNode[1];
        }
        return { name: p[0], mode, ty: parseTypeNode(tyNode) };
      });
      return { name, params, ret, body };
    }
    if (typeof expr === "string" && this.prog.canes[expr]) {
      return this.prog.canes[expr];
    }
    throw new TrapSignal("violation", "bad_form", "spawn expects a closure or named cane");
  }

  collectFreeVars(node, bound, out) {
    const add = (name) => {
      if (typeof name !== "string") return;
      if (/^-?[0-9]+$/.test(name) || name === "true" || name === "false") return;
      if (bound.has(name)) return;
      if (!out.includes(name)) out.push(name);
    };
    const collectBody = (forms, boundSet) => {
      const local = new Set(boundSet);
      for (const form of forms) {
        if (
          Array.isArray(form) &&
          (form[0] === "let" || form[0] === "var") &&
          typeof form[1] === "string"
        ) {
          const valueExpr = form.length === 3 ? form[2] : form[3];
          collect(valueExpr, local, out);
          local.add(form[1]);
        } else if (
          Array.isArray(form) &&
          (form[0] === "let" || form[0] === "var") &&
          Array.isArray(form[1]) &&
          typeof form[2] === "string"
        ) {
          collect(form[3], local, out);
          local.add(form[2]);
        } else {
          collect(form, local, out);
        }
      }
    };
    const collect = (e, boundSet, outArr) => {
      if (isTextNode(e)) return;
      if (typeof e === "string") {
        add(e);
        return;
      }
      if (!Array.isArray(e) || e.length === 0) return;
      const head = e[0];
      if (head === "let" || head === "var") {
        const name = typeof e[1] === "string" ? e[1] : e[2];
        const val = typeof e[1] === "string" ? e[2] : e[3];
        collect(val, boundSet, outArr);
        if (typeof name === "string") boundSet.add(name);
        return;
      }
      if (head === "get") {
        collect(e[1], boundSet, outArr);
        return;
      }
      if (head === "put!") {
        collect(e[1], boundSet, outArr);
        if (e.length === 4) collect(e[3], boundSet, outArr);
        else if (e.length === 3) collect(e[2], boundSet, outArr);
        return;
      }
      if (head === "do") {
        collectBody(e.slice(1), new Set(boundSet));
        return;
      }
      if (head === "while") {
        collect(e[1], boundSet, outArr);
        collectBody(e.slice(2), new Set(boundSet));
        return;
      }
      if (head === "cane") {
        let idx = 1;
        if (typeof e[idx] === "string") idx++;
        const params = e[idx] || [];
        const inner = new Set(boundSet);
        for (const p of params) if (Array.isArray(p) && typeof p[0] === "string") inner.add(p[0]);
        let bodyIdx = idx + 1;
        if (e[bodyIdx] === "->") bodyIdx += 2;
        collectBody(e.slice(bodyIdx), inner);
        return;
      }
      if (head === "if") {
        collect(e[1], boundSet, outArr);
        collect(e[2], boundSet, outArr);
        collect(e[3], boundSet, outArr);
        return;
      }
      if (head === "spawn" || head === "await" || head === "return" || head === "try" || head === "unsafe") {
        for (const x of e.slice(1)) collect(x, boundSet, outArr);
        return;
      }
      if (isSymbolNode(head)) add(head);
      for (const x of e.slice(1)) collect(x, boundSet, outArr);
    };
    collectBody(node, new Set(bound), out);
    return out;
  }

  evalSpawn(expr, ctx) {
    const closure = this.parseSpawnClosure(expr[1]);
    if (!isTransferType(this.prog, closure.ret)) {
      throw new TrapSignal(
        "violation",
        "task_result_non_transfer",
        `task result type ${typeKey(closure.ret)} is not Transfer`,
      );
    }
    const freeNames = this.collectFreeVars(closure.body, new Set(), []);
    const captures = [];
    for (const name of freeNames) {
      const pid = this.lookupPlace(ctx.scope, name);
      if (pid == null) continue;
      captures.push({ name, placeId: pid });
    }
    const taskId = this.freshId();
    const childTid = this.addTerritory(ctx.territory, "task");
    const task = {
      id: taskId,
      parentTerritory: ctx.territory,
      childTerritory: childTid,
      status: "running",
      joined: false,
      closure,
      resultTy: closure.ret,
      result: null,
      captureMap: new Map(),
      viewLoanIds: [],
    };
    for (const cap of captures) {
      const src = this.places[cap.placeId];
      if (!src) continue;
      if (!this.territories[src.territory].open) {
        throw new TrapSignal("violation", "use_after_close", `\`${src.name}\` belongs to a closed territory`);
      }
      if (src.isEdit) {
        throw new TrapSignal("violation", "task_edit_capture", `mutable edit alias \`${src.name}\` cannot cross a task boundary`);
      }
      if (src.isView) {
        const rootId = src.rootId;
        const root = this.places[rootId];
        if (!root || root.state !== "live" || !this.territories[root.territory].open) {
          throw new TrapSignal("violation", "dangling_view", `view \`${src.name}\` points at a dead owner`);
        }
        if (!isShareType(this.prog, root.ty)) {
          throw new TrapSignal(
            "violation",
            "task_non_share",
            `\`${src.name}\` is not Share and cannot be viewed from a spawned task`,
          );
        }
        if (this.activeLoansOn(rootId).some((l) => l.kind === "edit")) {
          throw new TrapSignal("violation", "edit_conflict", `\`${src.name}\` is being edited while captured by task`);
        }
        const loanId = this.addLoan(rootId, "view", { taskId });
        const capPid = this.addPlace(childTid, {
          name: cap.name,
          ty: src.ty,
          mutable: false,
          isView: true,
          rootId,
          loanId,
          paramMode: "view",
          isParam: true,
        });
        task.captureMap.set(cap.name, capPid);
        task.viewLoanIds.push(loanId);
      } else if (isCopyType(this.prog, src.ty)) {
        const val = this.readPlaceValue(src.id);
        const capPid = this.addPlace(childTid, {
          name: cap.name,
          ty: src.ty,
          mutable: false,
          value: val,
        });
        task.captureMap.set(cap.name, capPid);
      } else {
        if (!isTransferType(this.prog, src.ty)) {
          throw new TrapSignal(
            "violation",
            "task_non_transfer",
            `\`${src.name}\` cannot be moved into a spawned task because its type is not Transfer`,
          );
        }
        const val = this.movePlace(src.id, "a spawned task");
        const capPid = this.addPlace(childTid, {
          name: cap.name,
          ty: src.ty,
          mutable: false,
          value: val,
        });
        task.captureMap.set(cap.name, capPid);
      }
    }
    this.tasks[taskId] = task;
    this.territories[ctx.territory].tasks.push(taskId);
    const taskVal = { kind: "task", id: taskId, ty: namedTy("Task", [closure.ret]) };
    return owned(taskVal, taskVal.ty);
  }

  finishTask(taskId) {
    const task = this.tasks[taskId];
    if (!task || task.status !== "running") return;
    const childTid = task.childTerritory;
    const scope = { vars: new Map(task.captureMap), parent: null };
    const ctx = {
      territory: childTid,
      scope,
      ret: task.closure.ret,
      allowedRoots: new Map(),
      takeParams: new Set(),
      caneName: task.closure.name || "<task>",
    };
    let resultRv;
    try {
      resultRv = this.evalFunctionBody(task.closure, ctx);
    } catch (e) {
      if (e instanceof ReturnSignal) resultRv = e.rv;
      else throw e;
    }
    let result = null;
    if (resultRv && resultRv.kind === "owned") {
      result = { value: resultRv.value, ty: resultRv.ty || resultRv.value.ty };
    } else if (resultRv && resultRv.kind === "view") {
      throw new TrapSignal("violation", "task_result_non_transfer", "task returned a view result");
    } else {
      result = { value: mkUnit(), ty: namedTy("Unit") };
    }
    task.status = "done";
    task.result = result;
    this.closeTerritory(childTid);
  }

  joinTask(taskId, { dropResult = false, auto = false } = {}) {
    const task = this.tasks[taskId];
    if (!task) throw new TrapSignal("violation", "unknown_task", `unknown task ${taskId}`);
    if (task.joined) {
      if (auto) return { value: mkUnit(), ty: namedTy("Unit") };
      throw new TrapSignal("panic", "await_twice", `task ${taskId} was already awaited`);
    }
    if (task.status === "running") this.finishTask(taskId);
    for (const loanId of task.viewLoanIds) {
      const loan = this.loans[loanId];
      if (loan) loan.active = false;
    }
    task.joined = true;
    const res = task.result || { value: mkUnit(), ty: namedTy("Unit") };
    task.result = null;
    if (dropResult) {
      this.releaseValue(res.value, res.ty, task.parentTerritory);
    }
    return res;
  }

  // -------------------------------------------------------------------------
  // Top-level execution.
  // -------------------------------------------------------------------------

  runProgram() {
    const main = this.prog.canes.main;
    if (!main) throw new TrapSignal("violation", "missing_main", "program has no main cane");
    const ctx = {
      territory: this.rootTerritory,
      scope: { vars: new Map(), parent: null },
      ret: main.ret,
      allowedRoots: new Map(),
      takeParams: new Set(),
      caneName: "main",
    };
    try {
      this.evalFunctionBody(main, ctx);
    } catch (e) {
      if (!(e instanceof ReturnSignal)) throw e;
    }
    this.closeTerritory(this.rootTerritory);
    const violations = this.checkRuntimeInvariants();
    if (violations.length > 0) {
      throw new TrapSignal("violation", violations[0].code, violations[0].detail);
    }
  }
}

function runSourceFile(file) {
  const src = fs.readFileSync(file, "utf8");
  const prog = parseProgram(src, path.relative(ROOT, file));
  const rt = new MiniRuntime(prog);
  let result;
  try {
    rt.runProgram();
    result = { status: "ok", code: null, message: null, output: rt.output };
  } catch (e) {
    if (e instanceof TrapSignal) {
      result = { status: e.kind, code: e.code, message: e.detail, output: rt.output };
    } else {
      throw e;
    }
  }
  return { prog, result };
}

function checkSourceFile(file) {
  const { prog, result } = runSourceFile(file);
  const meta = prog.meta;
  if (meta.expect === "ok") {
    assert.equal(result.status, "ok", `${path.basename(file)}: expected ok, got ${result.status}:${result.code} ${result.message || ""}`);
    if (meta.output !== undefined) {
      const expected = meta.output === "" ? "" : meta.output.split("|").join("\n");
      assert.equal(result.output.join("\n"), expected, `${path.basename(file)}: output mismatch`);
    }
  } else if (meta.expect === "panic" || meta.expect === "violation") {
    assert.equal(
      result.status,
      meta.expect,
      `${path.basename(file)}: expected ${meta.expect}, got ${result.status}:${result.code} ${result.message || ""}`,
    );
    if (meta.code) assert.equal(result.code, meta.code, `${path.basename(file)}: expected code ${meta.code}, got ${result.code}`);
  } else {
    throw new Error(`${path.basename(file)}: missing ;; ub-check: expect=... metadata`);
  }
  return result;
}

function checkPanicSource(file, expectedCode) {
  const { result } = runSourceFile(file);
  assert.equal(result.status, "panic", `${path.basename(file)}: expected panic, got ${result.status}:${result.code}`);
  assert.equal(result.code, expectedCode, `${path.basename(file)}: expected panic code ${expectedCode}, got ${result.code}`);
  return result;
}

// ---------------------------------------------------------------------------
// Cross-check the concrete adversarial fixture corpus (imported by the audit).
// ---------------------------------------------------------------------------

function checkAdversarialCorpus() {
  const validDir = path.join(ROOT, "tests", "ub", "adversarial", "valid");
  const invalidDir = path.join(ROOT, "tests", "ub", "adversarial", "invalid");
  const validFiles = fs
    .readdirSync(validDir)
    .filter((f) => f.endsWith(".crips"))
    .sort();
  const invalidFiles = fs
    .readdirSync(invalidDir)
    .filter((f) => f.endsWith(".crips"))
    .sort();
  const features = {
    storedView: false,
    multipleReturnOrigins: false,
    closureViewCapture: false,
    contractViews: false,
    taskTransferShare: false,
    autoJoinUnawaited: false,
    releaseOrder: false,
  };
  const parse = (file) => parseSexprs(fs.readFileSync(file, "utf8"));
  const contains = (forms, pred) => (function walk(x) {
    if (Array.isArray(x)) return pred(x) || x.some(walk);
    return false;
  })(forms);

  for (const f of validFiles) {
    const full = path.join(validDir, f);
    const forms = parse(full);
    assert(fs.existsSync(full.replace(/\.crips$/, ".expected")), `${f}: missing .expected`);
    const text = JSON.stringify(forms);
    if (text.includes("view-of") || text.includes("view-point")) features.storedView = true;
    if (f.includes("multi_return_origins")) {
      assert(contains(forms, (x) => x[0] === "cane" && x[1] === "pick"), "multi_return_origins missing pick");
      features.multipleReturnOrigins = true;
    }
    if (f.includes("closure_view_capture")) {
      assert(contains(forms, (x) => x[0] === "cane" && x[1] === "apply-reader"), "closure fixture missing higher-order cane");
      features.closureViewCapture = true;
    }
    if (f.includes("contract_view_methods")) {
      assert(contains(forms, (x) => x[0] === "contract" && x[1] === "Peek"), "contract fixture missing contract");
      features.contractViews = true;
    }
    if (f.includes("task_capture_transfer_share")) {
      assert(contains(forms, (x) => x[0] === "spawn"), "task fixture missing spawn");
      features.taskTransferShare = true;
    }
    if (f.includes("autojoin_unawaited")) {
      assert(contains(forms, (x) => x[0] === "spawn"), "autojoin fixture missing spawn");
      features.autoJoinUnawaited = true;
    }
    if (f.includes("release_order")) {
      assert(contains(forms, (x) => x[0] === "implement" && x[1] === "Release"), "release fixture missing Release impl");
      features.releaseOrder = true;
    }
  }
  for (const f of invalidFiles) {
    const full = path.join(invalidDir, f);
    assert(fs.existsSync(full.replace(/\.crips$/, ".expected.txt")), `${f}: missing .expected.txt`);
    parse(full);
  }
  assert(Object.values(features).every(Boolean), `adversarial corpus missing feature: ${JSON.stringify(features)}`);
  assert(validFiles.length >= 8, "expected at least 8 valid adversarial fixtures");
  assert(invalidFiles.length >= 8, "expected at least 8 invalid adversarial fixtures");
  return { valid: validFiles.length, invalid: invalidFiles.length, features };
}

// ---------------------------------------------------------------------------
// Exhaustive small-state transition models (ownership/task + checked faults).
// ---------------------------------------------------------------------------

function failR(code, message) {
  return { ok: false, error: { code, message } };
}
function passR(state, extra = {}) {
  return { ok: true, state, ...extra };
}
function cloneR(s) {
  return structuredClone(s);
}
function panicR(state, code) {
  return passR({ ...cloneR(state), panic: { code } });
}

// Ownership/territory/task small-state model with fixed slots so the entire
// reachable graph is finite and explored exhaustively.  Complements
// model_check.mjs: the task view loan lasts until join (spec §6), auto-join
// runs un-awaited tasks, release/close order is checked, and panic states are
// absorbing checked faults.
const TYPE_INFO = {
  Int: { copy: true, transfer: true, share: true },
  Token: { copy: false, transfer: true, share: false },
  Shared: { copy: false, transfer: true, share: true },
  Rc: { copy: false, transfer: false, share: false },
  ViewPoint: { copy: false, transfer: false, share: false },
};

function tyCopyModel(ty) {
  return !!TYPE_INFO[ty]?.copy;
}
function tyTransferModel(ty) {
  if (ty.startsWith("view:")) return tyShareModel(ty.slice(5));
  return !!TYPE_INFO[ty]?.transfer;
}
function tyShareModel(ty) {
  if (ty.startsWith("view:")) return tyShareModel(ty.slice(5));
  return !!TYPE_INFO[ty]?.share;
}

function newOwnState() {
  return {
    territories: [
      {
        id: 0,
        parent: null,
        open: true,
        bindings: ["a", "imm", "rc", "sh", "v"],
        decl: ["a", "imm", "rc", "sh", "v"],
        tasks: [],
      },
    ],
    bindings: {
      a: {
        name: "a",
        territory: 0,
        ty: "Token",
        mutable: true,
        state: "live",
        isView: false,
        root: null,
        paramMode: null,
        movedInto: "",
        declIndex: 0,
      },
      imm: {
        name: "imm",
        territory: 0,
        ty: "Token",
        mutable: false,
        state: "live",
        isView: false,
        root: null,
        paramMode: null,
        movedInto: "",
        declIndex: 1,
      },
      rc: {
        name: "rc",
        territory: 0,
        ty: "Rc",
        mutable: true,
        state: "live",
        isView: false,
        root: null,
        paramMode: null,
        movedInto: "",
        declIndex: 2,
      },
      sh: {
        name: "sh",
        territory: 0,
        ty: "Shared",
        mutable: true,
        state: "live",
        isView: false,
        root: null,
        paramMode: null,
        movedInto: "",
        declIndex: 3,
      },
      v: {
        name: "v",
        territory: 0,
        ty: "view:Token",
        mutable: false,
        state: "uninit",
        isView: true,
        root: null,
        paramMode: null,
        movedInto: "",
        declIndex: 4,
      },
    },
    loans: [],
    tasks: [],
    releaseLog: [],
    closeOrder: [],
    panic: null,
  };
}

function stateLoansOn(s, root) {
  return s.loans.filter((l) => l.root === root);
}
function stateTerritoryOpen(s, tid) {
  const t = s.territories[tid];
  return !!t && t.open;
}
function stateRootOf(s, name) {
  let b = s.bindings[name];
  let guard = 0;
  while (b && b.isView && b.root && guard++ < 8) b = s.bindings[b.root];
  return b ? b.name : null;
}

function checkOwnInvariants(s, { allowPanic = true } = {}) {
  const violations = [];
  const add = (code, detail) => violations.push({ code, detail });
  if (s.panic) {
    if (!["overflow", "divzero", "bounds"].includes(s.panic.code)) {
      add("bad_panic_code", `unknown panic code ${s.panic.code}`);
    }
    return violations;
  }
  const editCounts = new Map();
  const viewCounts = new Map();
  for (const loan of s.loans) {
    if (!loan.active) continue;
    const root = s.bindings[loan.root];
    if (!root) {
      add("activeLoanMissingRoot", `loan root ${loan.root} missing`);
      continue;
    }
    if (!stateTerritoryOpen(s, root.territory)) {
      add("activeLoanRootTerritoryClosed", `loan on ${loan.root} rooted in closed territory`);
    }
    if (root.state !== "live") {
      add("activeLoanOnDeadBinding", `loan on ${loan.root} (${root.state})`);
    }
    if (loan.taskId != null) {
      const t = s.tasks[loan.taskId];
      if (!t) add("taskLoanMissingTask", `loan task ${loan.taskId} missing`);
      else if (t.joined) add("taskLoanAfterJoin", `task ${loan.taskId} loan active after join`);
    }
    if (loan.kind === "edit") editCounts.set(root.name, (editCounts.get(root.name) || 0) + 1);
    else viewCounts.set(root.name, (viewCounts.get(root.name) || 0) + 1);
  }
  for (const [root, count] of editCounts) {
    if (count > 1) add("twoLiveEdits", `${root} has ${count} live edits`);
    if ((viewCounts.get(root) || 0) > 0) add("editWithLiveView", `${root} has edit and view loans`);
  }
  for (const b of Object.values(s.bindings)) {
    const t = s.territories[b.territory];
    if (t && !t.open && b.state !== "closed") {
      add("closedTerritoryLiveBinding", `${b.name} ${b.state} in closed territory`);
    }
    if (b.isView && b.state === "live") {
      if (b.root == null) add("viewMissingRoot", `view ${b.name} has no root`);
      else {
        const root = s.bindings[b.root];
        if (!root || root.state !== "live" || !stateTerritoryOpen(s, root.territory)) {
          add("danglingView", `view ${b.name} roots at dead/closed ${b.root}`);
        }
        const hasLoan = s.loans.some((l) => l.active && l.owner === "v" && l.root === b.root && l.kind === "view");
        if (!hasLoan) add("staleView", `view ${b.name} has no active view loan`);
      }
    }
    if (b.isView && b.state === "stale") {
      const hasLoan = s.loans.some((l) => l.active && l.owner === "v" && l.root === b.root);
      if (hasLoan) add("staleViewStillLoaned", `stale view ${b.name} still has loan`);
    }
  }
  const validTerrIds = new Set(s.territories.map((t) => t.id));
  for (const t of s.territories) {
    if (!validTerrIds.has(t.id)) add("badTerritoryId", `bad territory id ${t.id}`);
    if (t.parent != null && !validTerrIds.has(t.parent)) {
      add("territoryMissingParent", `territory ${t.id} missing parent ${t.parent}`);
    }
    // cycle check
    const seen = new Set();
    let cur = t;
    while (cur && cur.parent != null) {
      if (seen.has(cur.id)) {
        add("territoryCycle", `cycle at territory ${cur.id}`);
        break;
      }
      seen.add(cur.id);
      const p = s.territories.find((x) => x.id === cur.parent);
      if (!p) break;
      cur = p;
    }
    if (!t.open) {
      for (const other of s.territories) {
        if (other.parent === t.id && other.open) {
          add("childTerritoryOutlivesParent", `territory ${other.id} open while parent ${t.id} closed`);
        }
      }
      for (const tid of t.tasks) {
        const task = s.tasks[tid];
        if (!task || !task.joined) add("closedTerritoryHasUnjoinedTask", `territory ${t.id} has unjoined task ${tid}`);
      }
      for (const loan of s.loans) {
        if (!loan.active) continue;
        const root = s.bindings[loan.root];
        if (root && root.territory === t.id) add("closedTerritoryHasActiveLoan", `territory ${t.id} loan ${loan.root}`);
      }
      for (const b of Object.values(s.bindings)) {
        if (b.territory === t.id && b.state !== "closed") {
          add("closedTerritoryLiveBinding", `${b.name} not closed in ${t.id}`);
        }
      }
    }
  }
  // Release log ordering: per territory, reverse declaration order, unique,
  // and only non-view owned bindings declared in that territory.
  const byTerr = new Map();
  for (const entry of s.releaseLog) {
    if (!byTerr.has(entry.territory)) byTerr.set(entry.territory, []);
    byTerr.get(entry.territory).push(entry);
  }
  for (const [tid, entries] of byTerr) {
    const t = s.territories.find((x) => x.id === tid);
    if (!t) {
      add("releaseUnknownTerritory", `release entry for unknown territory ${tid}`);
      continue;
    }
    let lastIdx = Infinity;
    const seen = new Set();
    for (const e of entries) {
      if (seen.has(e.binding)) add("releaseDuplicate", `duplicate release ${e.binding}`);
      seen.add(e.binding);
      if (!(typeof e.declIndex === "number") || e.declIndex < 0 || e.declIndex > t.decl.length) {
        add("releaseBadIndex", `bad release index for ${e.binding}`);
      }
      if (!(e.declIndex < lastIdx)) {
        add("releaseOrderUnsorted", `territory ${tid} release ${e.binding} at index ${e.declIndex} after ${lastIdx}`);
      }
      lastIdx = e.declIndex;
    }
  }
  // Close order: every child territory closes before its parent.
  const closeIndex = new Map();
  s.closeOrder.forEach((tid, i) => closeIndex.set(tid, i));
  for (const t of s.territories) {
    if (t.parent != null && closeIndex.has(t.id) && closeIndex.has(t.parent)) {
      if (!(closeIndex.get(t.id) < closeIndex.get(t.parent))) {
        add("territoryCloseOrderUnsorted", `child ${t.id} closed after parent ${t.parent}`);
      }
    }
    if (!t.open && !closeIndex.has(t.id)) {
      add("closedTerritoryMissingCloseLog", `territory ${t.id} closed without log`);
    }
  }
  for (const task of s.tasks) {
    const child = s.territories.find((x) => x.id === task.childTerritory);
    const parent = s.territories.find((x) => x.id === task.parentTerritory);
    if (!child || !parent) {
      add("taskMissingTerritory", `task ${task.id} missing territory`);
      continue;
    }
    if (child.parent !== task.parentTerritory) add("taskTreeMismatch", `task ${task.id} parent link mismatch`);
    if (!parent.tasks.includes(task.id)) add("taskNotRegistered", `task ${task.id} missing in parent`);
    if (task.joined) {
      if (task.status !== "done") add("joinedTaskNotDone", `task ${task.id} still ${task.status}`);
      if (child.open) add("joinedTaskChildOpen", `task ${task.id} child open`);
    }
    if (task.status === "running") {
      if (!child.open) add("runningTaskChildClosed", `task ${task.id} child closed`);
      if (!parent.open) add("runningTaskParentClosed", `task ${task.id} parent closed`);
    }
    if (!task.joined) {
      for (const root of task.viewRoots || []) {
        const has = s.loans.some((l) => l.active && l.taskId === task.id && l.root === root);
        if (!has) add("taskLoanEndedEarly", `task ${task.id} lost view loan on ${root} before join`);
      }
    }
  }
  return violations;
}

function assertOwnValid(s, label) {
  const bad = checkOwnInvariants(s);
  assert.equal(bad.length, 0, `${label}: invariant violation(s): ${JSON.stringify(bad)}`);
}

function ownRead(s, name) {
  const s2 = cloneR(s);
  const b = s2.bindings[name];
  if (!b) return failR("unknownBinding", `unknown ${name}`);
  if (!stateTerritoryOpen(s2, b.territory)) return failR("useAfterTerritoryClose", `${name} closed`);
  if (b.isView) {
    if (b.state === "stale") return failR("staleView", `view ${name} stale`);
    if (b.state !== "live") return failR("useOfUninitialized", `view ${name} not live`);
    if (!b.root || !s2.bindings[b.root] || s2.bindings[b.root].state !== "live") {
      return failR("danglingView", `view ${name} dangling`);
    }
    if (stateLoansOn(s2, b.root).some((l) => l.kind === "edit")) {
      return failR("readWhileEdited", `view ${name} while edited`);
    }
    return passR(s2);
  }
  if (b.state === "moved") {
    return failR("useAfterMove", `${name} moved into ${b.movedInto || "move"}`);
  }
  if (b.state !== "live") return failR("useOfUninitialized", `${name} ${b.state}`);
  if (stateLoansOn(s2, name).some((l) => l.kind === "edit")) {
    return failR("readWhileEdited", `${name} while edited`);
  }
  return passR(s2);
}

function ownWrite(s, name) {
  const s2 = cloneR(s);
  const b = s2.bindings[name];
  if (!b) return failR("unknownBinding", `unknown ${name}`);
  if (!stateTerritoryOpen(s2, b.territory)) return failR("useAfterTerritoryClose", `${name} closed`);
  if (b.isView) return failR("editReadOnlyView", `${name} is a view`);
  if (!b.mutable) return failR("notMutable", `${name} immutable`);
  if (stateLoansOn(s2, name).length > 0) return failR("editConflict", `${name} loaned`);
  b.state = "live";
  b.movedInto = "";
  return passR(s2);
}

function ownBorrowView(s, name) {
  const s2 = cloneR(s);
  const b = s2.bindings[name];
  if (!b) return failR("unknownBinding", `unknown ${name}`);
  if (!stateTerritoryOpen(s2, b.territory)) return failR("useAfterTerritoryClose", `${name} closed`);
  if (b.state !== "live") return failR(b.state === "moved" ? "useAfterMove" : "useOfUninitialized", `${name} ${b.state}`);
  const root = stateRootOf(s2, name);
  if (!root) return failR("danglingView", `${name} dangling`);
  if (stateLoansOn(s2, root).some((l) => l.kind === "edit")) return failR("editConflict", `${name} edited`);
  if (s2.loans.length >= 3) return failR("loanLimit", "active loan cap reached");
  s2.loans.push({ root, kind: "view", active: true, taskId: null, owner: null });
  return passR(s2);
}

function ownBorrowEdit(s, name) {
  const s2 = cloneR(s);
  const b = s2.bindings[name];
  if (!b) return failR("unknownBinding", `unknown ${name}`);
  if (!stateTerritoryOpen(s2, b.territory)) return failR("useAfterTerritoryClose", `${name} closed`);
  if (b.state !== "live") return failR(b.state === "moved" ? "useAfterMove" : "useOfUninitialized", `${name} ${b.state}`);
  if (b.isView) return failR("editReadOnlyView", `${name} is view`);
  if (!b.mutable) return failR("notMutable", `${name} immutable`);
  if (stateLoansOn(s2, name).length > 0) return failR("editConflict", `${name} loaned`);
  if (s2.loans.length >= 3) return failR("loanLimit", "active loan cap reached");
  s2.loans.push({ root: name, kind: "edit", active: true, taskId: null, owner: null });
  return passR(s2);
}

function ownWriteThroughEdit(s, name) {
  const s2 = cloneR(s);
  const loan = s2.loans.find((l) => l.active && l.kind === "edit" && l.root === name && l.taskId == null);
  if (!loan) return failR("noActiveEditLoan", `no edit loan on ${name}`);
  const root = s2.bindings[name];
  if (!root || root.state !== "live") return failR("danglingEdit", `${name} dead`);
  return passR(s2);
}

function ownMove(s, name, dest = "a take parameter") {
  const s2 = cloneR(s);
  const b = s2.bindings[name];
  if (!b) return failR("unknownBinding", `unknown ${name}`);
  if (!stateTerritoryOpen(s2, b.territory)) return failR("useAfterTerritoryClose", `${name} closed`);
  if (b.isView) return failR("cannotMoveView", `cannot move view ${name}`);
  if (tyCopyModel(b.ty)) {
    if (b.state !== "live") return failR(b.state === "moved" ? "useAfterMove" : "useOfUninitialized", `${name} ${b.state}`);
    return passR(s2);
  }
  if (b.state === "moved") return failR("useAfterMove", `${name} already moved`);
  if (b.state !== "live") return failR("useOfUninitialized", `${name} ${b.state}`);
  if (stateLoansOn(s2, name).length > 0) return failR("moveWhileBorrowed", `${name} borrowed`);
  b.state = "moved";
  b.movedInto = dest;
  return passR(s2);
}

function ownMakeStoredView(s) {
  const s2 = cloneR(s);
  const v = s2.bindings.v;
  if (v.state === "live") return failR("viewAlreadyLive", "stored view already live");
  const a = s2.bindings.a;
  if (a.state !== "live") return failR(a.state === "moved" ? "useAfterMove" : "useOfUninitialized", `a ${a.state}`);
  if (stateLoansOn(s2, "a").some((l) => l.kind === "edit")) return failR("editConflict", "a edited");
  if (s2.loans.length >= 3) return failR("loanLimit", "active loan cap");
  s2.loans.push({ root: "a", kind: "view", active: true, taskId: null, owner: "v" });
  v.state = "live";
  v.root = "a";
  return passR(s2);
}

function ownEndOldestLoan(s) {
  const s2 = cloneR(s);
  const active = s2.loans
    .map((l, idx) => ({ l, idx }))
    .filter(({ l }) => l.active && l.taskId == null)
    .sort((x, y) => x.l.root.localeCompare(y.l.root) || x.l.kind.localeCompare(y.l.kind) || x.idx - y.idx);
  if (active.length === 0) return failR("noActiveLoan", "no non-task loan");
  const { l } = active[0];
  l.active = false;
  if (l.owner === "v") {
    const v = s2.bindings.v;
    if (v.state === "live" && v.root === l.root) v.state = "stale";
  }
  s2.loans = s2.loans.filter((x) => x.active);
  return passR(s2);
}

function ownSpawn(s, captures, resultTy) {
  const s2 = cloneR(s);
  if (!stateTerritoryOpen(s2, 0)) return failR("useAfterTerritoryClose", "root closed");
  if (s2.tasks.length >= 2) return failR("taskLimit", "task cap reached");
  if (!tyTransferModel(resultTy)) return failR("taskResultNonTransfer", `${resultTy} not Transfer`);
  const taskId = s2.tasks.length;
  const childTid = s2.territories.length;
  const task = {
    id: taskId,
    parentTerritory: 0,
    childTerritory: childTid,
    status: "running",
    joined: false,
    resultTy,
    captures: [],
    viewRoots: [],
  };
  const childT = {
    id: childTid,
    parent: 0,
    open: true,
    bindings: captures.map((_, i) => `task${taskId}cap${i}`),
    decl: captures.map((_, i) => `task${taskId}cap${i}`),
    tasks: [],
  };
  for (const cap of captures) {
    const b = s2.bindings[cap.name];
    if (!b) return failR("unknownBinding", `unknown capture ${cap.name}`);
    if (!stateTerritoryOpen(s2, b.territory)) return failR("useAfterTerritoryClose", `${cap.name} closed`);
    if (cap.access === "copy") {
      if (!tyCopyModel(b.ty)) return failR("captureNotCopy", `${cap.name} not Copy`);
      task.captures.push({ name: b.name, access: "copy" });
    } else if (cap.access === "view") {
      if (b.state !== "live") return failR("useAfterMove", `${cap.name} not live`);
      const root = stateRootOf(s2, b.name);
      const rb = s2.bindings[root];
      if (!tyShareModel(rb.ty)) return failR("taskNonShare", `${cap.name} not Share`);
      if (stateLoansOn(s2, root).some((l) => l.kind === "edit")) return failR("editConflict", `${cap.name} edited`);
      if (s2.loans.length >= 3) return failR("loanLimit", "active loan cap");
      s2.loans.push({ root, kind: "view", active: true, taskId, owner: null });
      task.captures.push({ name: root, access: "view" });
      if (!task.viewRoots.includes(root)) task.viewRoots.push(root);
    } else if (cap.access === "move") {
      if (tyCopyModel(b.ty)) {
        task.captures.push({ name: b.name, access: "copy" });
      } else if (b.isView) {
        return failR("cannotMoveView", `cannot move view ${cap.name}`);
      } else if (b.state === "moved") {
        return failR("useAfterMove", `${cap.name} moved`);
      } else if (b.state !== "live") {
        return failR("useOfUninitialized", `${cap.name} ${b.state}`);
      } else if (!tyTransferModel(b.ty)) {
        return failR("taskNonTransfer", `${cap.name} not Transfer`);
      } else if (stateLoansOn(s2, b.name).length > 0) {
        return failR("moveWhileBorrowed", `${cap.name} borrowed`);
      } else {
        b.state = "moved";
        b.movedInto = "a spawned task";
        task.captures.push({ name: b.name, access: "move" });
      }
    } else {
      return failR("badCaptureAccess", cap.access);
    }
  }
  s2.tasks.push(task);
  s2.territories.push(childT);
  s2.territories[0].tasks.push(taskId);
  return passR(s2, { taskId, childTid });
}

function ownFinishTask(s, taskId) {
  const s2 = cloneR(s);
  const task = s2.tasks[taskId];
  if (!task) return failR("unknownTask", `unknown task ${taskId}`);
  if (task.status !== "running") return failR("taskAlreadyDone", `task ${taskId} already done`);
  task.status = "done";
  const child = s2.territories[task.childTerritory];
  if (child.open) {
    // Release captured moved values in reverse capture declaration order.
    for (let i = task.captures.length - 1; i >= 0; i--) {
      const cap = task.captures[i];
      if (cap.access === "move") {
        s2.releaseLog.push({
          territory: task.childTerritory,
          binding: `task${taskId}:${cap.name}`,
          declIndex: i,
        });
      }
    }
    child.open = false;
    s2.closeOrder.push(child.id);
  }
  return passR(s2);
}

function ownJoinTask(s, taskId, { auto = false, dropResult = false } = {}) {
  let s2 = cloneR(s);
  const task = s2.tasks[taskId];
  if (!task) return failR("unknownTask", `unknown task ${taskId}`);
  if (task.joined) return failR("awaitTwice", `task ${taskId} already joined`);
  if (task.status === "running") {
    const r = ownFinishTask(s2, taskId);
    if (!r.ok) return r;
    s2 = r.state;
  }
  for (const l of s2.loans) {
    if (l.active && l.taskId === taskId) l.active = false;
  }
  s2.loans = s2.loans.filter((l) => l.active);
  s2.tasks[taskId].joined = true;
  return passR(s2, { auto, dropResult, resultTy: task.resultTy });
}

function ownCloseRoot(s, { autoJoin = true } = {}) {
  let s2 = cloneR(s);
  const root = s2.territories[0];
  if (!root.open) return failR("territoryAlreadyClosed", "root already closed");
  const unjoined = root.tasks.filter((id) => !s2.tasks[id].joined);
  if (unjoined.length > 0 && !autoJoin) {
    return failR("unjoinedTasksAtExit", `root has ${unjoined.length} unjoined task(s)`);
  }
  if (autoJoin) {
    for (const id of unjoined) {
      const r = ownJoinTask(s2, id, { auto: true, dropResult: true });
      if (!r.ok) return r;
      s2 = r.state;
    }
  }
  for (const t of s2.territories) {
    if (t.parent === 0 && t.open) return failR("openChildTerritory", `child ${t.id} still open`);
  }
  // Release live non-Copy owned bindings in reverse declaration order.
  const closedRoot = s2.territories[0];
  for (let i = closedRoot.decl.length - 1; i >= 0; i--) {
    const name = closedRoot.decl[i];
    const b = s2.bindings[name];
    if (!b || b.isView) continue;
    if (b.state === "live" && !tyCopyModel(b.ty)) {
      s2.releaseLog.push({ territory: 0, binding: name, declIndex: i });
    }
  }
  for (const b of Object.values(s2.bindings)) {
    if (b.territory === 0) b.state = "closed";
  }
  s2.loans = s2.loans.filter((l) => !l.active || s2.bindings[l.root]?.territory !== 0);
  closedRoot.open = false;
  s2.closeOrder.push(0);
  return passR(s2);
}

function ownCheckFault(s, code) {
  if (s.panic) return failR("panicTerminal", "cannot continue after panic");
  return panicR(s, code);
}

function ownActions() {
  return [
    "readA",
    "writeA",
    "moveA",
    "borrowViewA",
    "borrowEditA",
    "writeEditA",
    "endOldestLoan",
    "makeStoredView",
    "useStoredView",
    "spawnMoveA",
    "spawnMoveRc",
    "spawnViewToken",
    "spawnViewShared",
    "finishOldestTask",
    "awaitOldestTask",
    "closeAutoJoin",
    "closeWithoutAutoJoin",
  ];
}

function applyOwnAction(s, action) {
  if (s.panic) return failR("panicTerminal", "cannot act after panic");
  switch (action) {
    case "readA":
      return ownRead(s, "a");
    case "writeA":
      return ownWrite(s, "a");
    case "moveA":
      return ownMove(s, "a", "consume");
    case "borrowViewA":
      return ownBorrowView(s, "a");
    case "borrowEditA":
      return ownBorrowEdit(s, "a");
    case "writeEditA":
      return ownWriteThroughEdit(s, "a");
    case "endOldestLoan":
      return ownEndOldestLoan(s);
    case "makeStoredView":
      return ownMakeStoredView(s);
    case "useStoredView":
      return ownRead(s, "v");
    case "spawnMoveA":
      return ownSpawn(s, [{ name: "a", access: "move" }], "Int");
    case "spawnMoveRc":
      return ownSpawn(s, [{ name: "rc", access: "move" }], "Int");
    case "spawnViewToken":
      return ownSpawn(s, [{ name: "a", access: "view" }], "Int");
    case "spawnViewShared":
      return ownSpawn(s, [{ name: "sh", access: "view" }], "Int");
    case "finishOldestTask": {
      const idx = s.tasks.findIndex((t) => t.status === "running");
      if (idx < 0) return failR("noRunningTask", "no running task");
      return ownFinishTask(s, idx);
    }
    case "awaitOldestTask": {
      const idx = s.tasks.findIndex((t) => !t.joined);
      if (idx < 0) return failR("noUnjoinedTask", "no unjoined task");
      return ownJoinTask(s, idx, {});
    }
    case "closeAutoJoin":
      return ownCloseRoot(s, { autoJoin: true });
    case "closeWithoutAutoJoin":
      return ownCloseRoot(s, { autoJoin: false });
    default:
      throw new Error(`unknown action ${action}`);
  }
}

function canonicalOwnKey(s) {
  if (s.panic) return JSON.stringify({ panic: s.panic.code });
  const loans = s.loans
    .filter((l) => l.active)
    .map((l) => `${l.root}:${l.kind}:${l.taskId == null ? "-" : l.taskId}:${l.owner || "-"}`)
    .sort();
  const obj = {
    territories: s.territories,
    bindings: s.bindings,
    loans,
    tasks: s.tasks,
    releaseLog: s.releaseLog,
    closeOrder: s.closeOrder,
  };
  return JSON.stringify(obj);
}

function exploreOwnership() {
  const initial = newOwnState();
  assertOwnValid(initial, "initial ownership state");
  const actions = ownActions();
  const queue = [{ state: initial, depth: 0, path: [] }];
  const seen = new Set([canonicalOwnKey(initial)]);
  let states = 1;
  let validEdges = 0;
  let rejectedEdges = 0;
  let maxDepth = 0;
  const panicCodes = new Set();
  const maxStates = 200000;
  while (queue.length > 0) {
    if (states > maxStates) throw new Error("ownership exploration exceeded state cap");
    const { state, depth, path } = queue.shift();
    maxDepth = Math.max(maxDepth, depth);
    if (state.panic) continue;
    for (const action of actions) {
      const r = applyOwnAction(state, action);
      if (!r.ok) {
        rejectedEdges++;
        continue;
      }
      validEdges++;
      if (r.state.panic) {
        panicCodes.add(r.state.panic.code);
        const key = canonicalOwnKey(r.state);
        if (!seen.has(key)) {
          seen.add(key);
          states++;
          // Panic terminal states are stored/seen but never expanded.
        }
        continue;
      }
      assertOwnValid(r.state, `own path ${[...path, action].join(" -> ")}`);
      const key = canonicalOwnKey(r.state);
      if (!seen.has(key)) {
        seen.add(key);
        states++;
        queue.push({ state: r.state, depth: depth + 1, path: [...path, action] });
      }
    }
  }
  return { states, validEdges, rejectedEdges, maxDepth, actions: actions.length, panicCodes: [...panicCodes] };
}

// Tiny exhaustive checked-fault model: int slot {zero, one, max}, list length
// {0,1}, divisor {0,1}.  Every reachable state is explored; overflow/div-zero/
// bounds always transition to an absorbing Panic terminal.
function newFaultState() {
  return { intSlot: "zero", listLen: 0, divisor: 0, panic: null, checksRun: 0 };
}
function faultActions() {
  return ["addOne", "setDivisorOne", "setDivisorZero", "divideOne", "pushItem", "popItem", "atZero"];
}
function applyFaultAction(s, action) {
  if (s.panic) return failR("panicTerminal", "cannot act after panic");
  const s2 = cloneR(s);
  switch (action) {
    case "addOne":
      if (s2.intSlot === "max") return panicR(s2, "overflow");
      if (s2.intSlot === "zero") s2.intSlot = "one";
      else if (s2.intSlot === "one") s2.intSlot = "max";
      s2.checksRun++;
      return passR(s2);
    case "setDivisorOne":
      s2.divisor = 1;
      return passR(s2);
    case "setDivisorZero":
      s2.divisor = 0;
      return passR(s2);
    case "divideOne":
      if (s2.divisor === 0) return panicR(s2, "divzero");
      s2.checksRun++;
      return passR(s2);
    case "pushItem":
      if (s2.listLen >= 1) return failR("listFull", "list cap");
      s2.listLen = 1;
      return passR(s2);
    case "popItem":
      if (s2.listLen === 0) return failR("listEmpty", "empty list");
      s2.listLen = 0;
      return passR(s2);
    case "atZero":
      if (s2.listLen === 0) return panicR(s2, "bounds");
      s2.checksRun++;
      return passR(s2);
    default:
      throw new Error(`unknown fault action ${action}`);
  }
}
function canonicalFaultKey(s) {
  if (s.panic) return JSON.stringify({ panic: s.panic.code });
  return JSON.stringify({ intSlot: s.intSlot, listLen: s.listLen, divisor: s.divisor });
}
function exploreFaults() {
  const initial = newFaultState();
  const actions = faultActions();
  const queue = [{ state: initial, depth: 0 }];
  const seen = new Set([canonicalFaultKey(initial)]);
  let states = 1;
  let validEdges = 0;
  let rejectedEdges = 0;
  let maxDepth = 0;
  const panics = new Map();
  while (queue.length > 0) {
    const { state, depth } = queue.shift();
    maxDepth = Math.max(maxDepth, depth);
    if (state.panic) continue;
    for (const action of actions) {
      const r = applyFaultAction(state, action);
      if (!r.ok) {
        rejectedEdges++;
        continue;
      }
      validEdges++;
      if (r.state.panic) {
        panics.set(r.state.panic.code, (panics.get(r.state.panic.code) || 0) + 1);
        const key = canonicalFaultKey(r.state);
        if (!seen.has(key)) {
          seen.add(key);
          states++;
        }
        continue;
      }
      const key = canonicalFaultKey(r.state);
      if (!seen.has(key)) {
        seen.add(key);
        states++;
        queue.push({ state: r.state, depth: depth + 1 });
      }
    }
  }
  return { states, validEdges, rejectedEdges, maxDepth, actions: actions.length, panics: Object.fromEntries(panics) };
}

// Sample contract assertions complementing the exhaustive exploration, matching
// the bad transitions named in docs/SEMANTICS.md with explicit panic paths.
function checkTransitionContracts() {
  let checks = 0;
  const expectOk = (r, label) => {
    assert.equal(r.ok, true, `${label}: ${JSON.stringify(r.error)}`);
    assertOwnValid(r.state, label);
    return r;
  };
  const expectReject = (r, code, label) => {
    assert.equal(r.ok, false, `${label}: should reject`);
    assert.equal(r.error.code, code, `${label}: expected ${code}, got ${r.error.code}`);
  };

  // Task view loan persists after finish until join, blocking parent edit.
  {
    let s = newOwnState();
    s.bindings.sh.mutable = true;
    const sp = expectOk(ownSpawn(s, [{ name: "sh", access: "view" }], "Int"), "spawn shared view");
    s = sp.state;
    expectReject(ownBorrowEdit(s, "sh"), "editConflict", "edit during running task view");
    const fin = expectOk(ownFinishTask(s, sp.taskId), "finish task before join");
    s = fin.state;
    expectReject(ownBorrowEdit(s, "sh"), "editConflict", "edit between finish and join");
    const joined = expectOk(ownJoinTask(s, sp.taskId, {}), "join task");
    expectOk(ownBorrowEdit(joined.state, "sh"), "edit after join releases task loan");
    checks += 4;
  }
  // Auto-join un-awaited task and close/ release ordering.
  {
    let s = newOwnState();
    const sp = expectOk(ownSpawn(s, [{ name: "sh", access: "view" }], "Int"), "spawn for autojoin");
    s = sp.state;
    expectReject(ownCloseRoot(s, { autoJoin: false }), "unjoinedTasksAtExit", "premature close");
    const closed = expectOk(ownCloseRoot(s, { autoJoin: true }), "autojoin close");
    assert.equal(closed.state.territories[0].open, false);
    assert.equal(closed.state.tasks[sp.taskId].joined, true);
    assert.deepEqual(
      closed.state.releaseLog.filter((e) => e.territory === 0).map((e) => e.binding),
      ["sh", "rc", "imm", "a"],
      "reverse declaration release order",
    );
    checks += 5;
  }
  // Panic terminal absorbing and checked-fault paths.
  {
    const f = newFaultState();
    const p = applyFaultAction(f, "addOne"); // zero->one
    assert.equal(p.ok, true);
    const p2 = applyFaultAction(p.state, "addOne"); // one->max
    assert.equal(p2.ok, true);
    const p3 = applyFaultAction(p2.state, "addOne"); // max->overflow
    assert.equal(p3.state.panic.code, "overflow");
    expectReject(applyFaultAction(p3.state, "addOne"), "panicTerminal", "overflow absorbing");
    checks += 3;
  }
  // Negative invariant meta-tests: tampering a valid transitioned state is
  // detected by the invariant checker (unsorted release, dangling view,
  // territory cycle, premature parent close).
  {
    let s = newOwnState();
    const closed = expectOk(ownCloseRoot(s, { autoJoin: true }), "close root for tamper").state;
    const tampered = cloneR(closed);
    tampered.releaseLog = [...tampered.releaseLog].reverse();
    assert(
      checkOwnInvariants(tampered).some((v) => v.code === "releaseOrderUnsorted"),
      "invariant checker must flag unsorted release order",
    );
    checks += 1;

    let s2 = newOwnState();
    const vs = expectOk(ownMakeStoredView(s2), "stored view for tamper").state;
    const t2 = cloneR(vs);
    t2.territories[0].open = false;
    t2.closeOrder.push(0);
    assert(
      checkOwnInvariants(t2).some((v) => v.code === "danglingView" || v.code === "activeLoanRootTerritoryClosed" || v.code === "closedTerritoryHasActiveLoan"),
      "invariant checker must flag dangling view / closed territory loan",
    );
    checks += 1;

    let s3 = newOwnState();
    const sp = expectOk(ownSpawn(s3, [{ name: "sh", access: "view" }], "Int"), "spawn for tamper").state;
    const t3 = cloneR(sp);
    t3.territories[0].open = false;
    assert(
      checkOwnInvariants(t3).some((v) => v.code === "childTerritoryOutlivesParent" || v.code === "taskLoanAfterJoin" || v.code === "closedTerritoryHasUnjoinedTask"),
      "invariant checker must flag open child / unjoined task in closed parent",
    );
    checks += 1;

    const t4 = cloneR(newOwnState());
    t4.territories[0].parent = 0;
    assert(
      checkOwnInvariants(t4).some((v) => v.code === "territoryCycle"),
      "invariant checker must flag territory cycle",
    );
    checks += 1;
  }
  return checks;
}

// ---------------------------------------------------------------------------
// Main.
// ---------------------------------------------------------------------------

function main() {
  const started = Date.now();
  // 1. Concrete source-case suite from tests/ub/ub_cases/.
  const sourceDir = path.join(ROOT, "tests", "ub", "ub_cases");
  const sourceFiles = fs
    .readdirSync(sourceDir)
    .filter((f) => f.endsWith(".crips"))
    .sort();
  assert(sourceFiles.length >= 8, "expected at least 8 concrete source cases");
  let ok = 0;
  let panics = 0;
  let violations = 0;
  for (const f of sourceFiles) {
    const result = checkSourceFile(path.join(sourceDir, f));
    if (result.status === "ok") ok++;
    else if (result.status === "panic") panics++;
    else violations++;
  }

  // 2. Existing panic-path source cases imported by name.
  const panicDir = path.join(ROOT, "tests", "ub", "panics");
  const panicSources = [
    ["overflow.crips", "overflow"],
    ["divzero.crips", "divzero"],
    ["bounds.crips", "bounds"],
    ["assert_fail.crips", "assert"],
  ];
  for (const [name, code] of panicSources) {
    checkPanicSource(path.join(panicDir, name), code);
  }

  // 3. Adversarial fixture corpus cross-check.
  const corpus = checkAdversarialCorpus();

  // 4. Exhaustive small-state explorations + contract assertions.
  const contractChecks = checkTransitionContracts();
  const ownStats = exploreOwnership();
  const faultStats = exploreFaults();
  assert(ownStats.states > 200, `ownership exploration should be richer than a toy graph (got ${ownStats.states})`);
  assert(ownStats.maxDepth >= 5, `ownership exploration depth ${ownStats.maxDepth} should exceed model_check depth 4`);
  assert(faultStats.panics.overflow > 0 && faultStats.panics.divzero > 0 && faultStats.panics.bounds > 0, "fault exploration must reach all checked panic classes");
  assert(ownStats.panicCodes.length === 0, "ownership model should not spontaneously panic");
  const elapsed = Date.now() - started;

  console.log("ub_check: OK");
  console.log(
    `  concrete source cases: ${sourceFiles.length + panicSources.length}/${sourceFiles.length + panicSources.length} ` +
      `(ub_cases ok=${ok} panic=${panics} violation=${violations}; imported panics=${panicSources.length})`,
  );
  console.log(
    `  adversarial corpus cross-check: valid=${corpus.valid}, invalid=${corpus.invalid}, features=${Object.keys(corpus.features).length}/${Object.keys(corpus.features).length}`,
  );
  console.log(
    `  exhaustive ownership/territory/task exploration: actions=${ownStats.actions}, states=${ownStats.states}, valid_edges=${ownStats.validEdges}, rejected_edges=${ownStats.rejectedEdges}, max_depth=${ownStats.maxDepth}`,
  );
  console.log(
    `  exhaustive checked-fault exploration: actions=${faultStats.actions}, states=${faultStats.states}, valid_edges=${faultStats.validEdges}, rejected_edges=${faultStats.rejectedEdges}, max_depth=${faultStats.maxDepth}, panics=${JSON.stringify(faultStats.panics)}`,
  );
  console.log(
    `  contract assertions: ${contractChecks} sample + ${sourceFiles.length + panicSources.length} source + ${corpus.valid + corpus.invalid} corpus files; elapsed=${elapsed}ms`,
  );
  console.log(
    "  invariants checked: moves/use-after-move, edit exclusivity, view escape/liveness, checked overflow/divzero/bounds panics, territory tree/close order/release order, task Transfer/Share + view-loan-until-join + auto-join",
  );
}

try {
  main();
} catch (err) {
  console.error(`ub_check: FAILED: ${err && err.stack ? err.stack : err}`);
  process.exit(1);
}
