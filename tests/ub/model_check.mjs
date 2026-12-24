#!/usr/bin/env node
// Lightweight, machine-checkable model of the crips safe-core ownership,
// territory, loan, view-escape, and structured-task transition rules.
//
// Scope (honest): this is a bounded executable model, not a full mechanized
// soundness proof.  It (1) applies the transition rules to concrete scenarios,
// (2) explores all legal transition sequences up to a fixed depth and checks
// territory/loan/task invariants, and (3) includes expected-rejection examples
// for the bad transitions described in docs/SEMANTICS.md.
//
// Run from the repository root:
//   node tests/ub/model_check.mjs
//
// No compiler source is inspected or modified by this script.

import assert from "node:assert/strict";

// ---------------------------------------------------------------------------
// Abstract types and marker rules (Plan sections 5.4, 9.3; compiler ty.rs).
// ---------------------------------------------------------------------------
//
// Int    : Copy, Transfer, Share
// Token  : move-only, Transfer, !Share   (e.g. a plain user blueprint)
// Shared : move-only, Transfer, Share    (e.g. Arc<T> / immutable shared data)
// Rc     : move-only, !Transfer, !Share  (task-confined)
// View<T>: read-only loan; Share iff T is Share; Transfer iff T is Share
// Edit<T>: exclusive loan; neither Share nor Transfer
//
// Edit<T> is represented in binding types only by borrow state, not as a
// stand-alone value type here.

const COPY_TYPES = new Set(["Int"]);
const TRANSFER_TYPES = new Set(["Int", "Token", "Shared"]);
const SHARE_TYPES = new Set(["Int", "Shared"]);

function isViewType(ty) {
  return typeof ty === "string" && ty.startsWith("View<") && ty.endsWith(">");
}
function viewInner(ty) {
  return ty.slice("View<".length, -1);
}
function viewTypeOf(inner) {
  return `View<${inner}>`;
}
function isCopyType(ty) {
  return COPY_TYPES.has(ty);
}
function isTransfer(ty) {
  if (TRANSFER_TYPES.has(ty)) return true;
  if (isViewType(ty)) return isShare(viewInner(ty));
  return false;
}
function isShare(ty) {
  if (SHARE_TYPES.has(ty)) return true;
  if (isViewType(ty)) return isShare(viewInner(ty));
  return false;
}

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------
//
// bindings[id] = {
//   id, name, territory, ty, mutable, state: 'live'|'moved'|'uninit'|'closed',
//   isView, root (owner binding id for stored views), loanId, paramMode:
//   null|'view'|'edit'|'take', movedInto
// }
// loans[id] = { id, root, kind: 'view'|'edit', active, taskId }
// tasks[id] = {
//   id, handle, parentTerritory, childTerritory, status: 'running'|'done',
//   joined, resultTy, captures
// }
// territories[id] = { id, parent, open, tasks: [taskId], bindings: [bid] }

function newState() {
  const s = {
    nextId: 1000,
    territories: {},
    bindings: {},
    loans: {},
    tasks: {},
  };
  addTerritory(s, 1, null);
  // Fixed bindings used by the transition scenarios.
  // A=1, IMM=2, RC=3, SH=4, TAKE=5, VPARAM=6, EPARAM=7, LOCAL=8
  addBinding(s, { id: 1, name: "a", territory: 1, ty: "Token", mutable: true });
  addBinding(s, { id: 2, name: "imm", territory: 1, ty: "Token", mutable: false });
  addBinding(s, { id: 3, name: "r", territory: 1, ty: "Rc", mutable: true });
  addBinding(s, { id: 4, name: "sh", territory: 1, ty: "Shared", mutable: false });
  addBinding(s, {
    id: 5,
    name: "take-param",
    territory: 1,
    ty: "Token",
    mutable: false,
    paramMode: "take",
  });
  addBinding(s, {
    id: 6,
    name: "view-param",
    territory: 1,
    ty: "Token",
    mutable: false,
    paramMode: "view",
  });
  addBinding(s, {
    id: 7,
    name: "edit-param",
    territory: 1,
    ty: "Token",
    mutable: true,
    paramMode: "edit",
  });
  addBinding(s, {
    id: 8,
    name: "local",
    territory: 1,
    ty: "Token",
    mutable: true,
    paramMode: null,
  });
  return s;
}

const A = 1;
const IMM = 2;
const RC = 3;
const SH = 4;
const TAKE = 5;
const VPARAM = 6;
const EPARAM = 7;
const LOCAL = 8;

function addTerritory(s, id, parent) {
  if (id == null) id = s.nextId++;
  s.territories[id] = {
    id,
    parent,
    open: true,
    tasks: [],
    bindings: [],
  };
  return id;
}

function addBinding(s, spec) {
  const b = {
    id: spec.id,
    name: spec.name,
    territory: spec.territory,
    ty: spec.ty,
    mutable: !!spec.mutable,
    state: "live",
    isView: !!spec.isView,
    root: spec.root ?? null,
    loanId: spec.loanId ?? null,
    paramMode: spec.paramMode ?? null,
    movedInto: "",
  };
  s.bindings[b.id] = b;
  s.territories[b.territory].bindings.push(b.id);
  return b.id;
}

function fail(code, message) {
  return { ok: false, error: { code, message } };
}
function pass(state, extra = {}) {
  return { ok: true, state, ...extra };
}
function clone(s) {
  return structuredClone(s);
}
function territoryOpen(s, terrId) {
  const t = s.territories[terrId];
  return !!t && t.open;
}
function activeLoansOn(s, rootId) {
  return Object.values(s.loans).filter((l) => l.active && l.root === rootId);
}
function rootOf(s, bid) {
  let b = s.bindings[bid];
  let guard = 0;
  while (b && b.isView && b.root != null && guard++ < 8) {
    b = s.bindings[b.root];
  }
  return b ? b.id : null;
}

// ---------------------------------------------------------------------------
// Transition rules.
// ---------------------------------------------------------------------------

// Read a binding or stored view.  No use-after-move, no read during edit.
function readBinding(state, bid) {
  const s = clone(state);
  const b = s.bindings[bid];
  if (!b) return fail("unknownBinding", `unknown binding ${bid}`);
  if (!territoryOpen(s, b.territory)) {
    return fail("useAfterTerritoryClose", `\`${b.name}\` belongs to a closed territory`);
  }
  if (b.state === "moved") {
    const where = b.movedInto || "move";
    return fail("useAfterMove", `\`${b.name}\` was moved into ${where} and cannot be read here`);
  }
  if (b.state !== "live") {
    return fail("useOfUninitialized", `\`${b.name}\` is not initialized`);
  }
  if (b.isView) {
    const loan = s.loans[b.loanId];
    if (!loan || !loan.active || loan.kind !== "view") {
      return fail("staleView", `view \`${b.name}\` is no longer live`);
    }
    const root = s.bindings[loan.root];
    if (!root || root.state !== "live" || !territoryOpen(s, root.territory)) {
      return fail("danglingView", `view \`${b.name}\` points at a dead owner`);
    }
    if (activeLoansOn(s, root.id).some((l) => l.kind === "edit")) {
      return fail("readWhileEdited", `\`${b.name}\` cannot be read while its owner is edited`);
    }
    return pass(s);
  }
  if (activeLoansOn(s, b.id).some((l) => l.kind === "edit")) {
    return fail("readWhileEdited", `\`${b.name}\` cannot be read while \`edit\` is active`);
  }
  return pass(s);
}

// put! on a binding.  Requires mutability; conflicts with any live loan
// (view or edit) on the binding.  Reinitializes a moved place.
function writeBinding(state, bid) {
  const s = clone(state);
  const b = s.bindings[bid];
  if (!b) return fail("unknownBinding", `unknown binding ${bid}`);
  if (!territoryOpen(s, b.territory)) {
    return fail("useAfterTerritoryClose", `\`${b.name}\` belongs to a closed territory`);
  }
  if (b.isView) {
    return fail("editReadOnlyView", `\`${b.name}\` is a view and cannot be replaced directly`);
  }
  if (!b.mutable) {
    return fail("notMutable", `\`${b.name}\` is not mutable`);
  }
  if (activeLoansOn(s, b.id).length > 0) {
    return fail("editConflict", `\`${b.name}\` cannot be edited while a view/edit loan is live`);
  }
  b.state = "live";
  b.movedInto = "";
  return pass(s);
}

// Borrow a shared read-only view (call argument or stored view computation).
function borrowView(state, bid) {
  const s = clone(state);
  const b = s.bindings[bid];
  if (!b) return fail("unknownBinding", `unknown binding ${bid}`);
  if (!territoryOpen(s, b.territory)) {
    return fail("useAfterTerritoryClose", `\`${b.name}\` belongs to a closed territory`);
  }
  if (b.state !== "live") {
    return fail(
      b.state === "moved" ? "useAfterMove" : "useOfUninitialized",
      `\`${b.name}\` cannot be viewed because it is ${b.state}`,
    );
  }
  const rootId = rootOf(s, bid);
  const root = s.bindings[rootId];
  if (!root || root.state !== "live") {
    return fail("danglingView", `\`${b.name}\` has no live owner to view`);
  }
  if (activeLoansOn(s, rootId).some((l) => l.kind === "edit")) {
    return fail("editConflict", `\`${b.name}\` cannot be viewed while edited`);
  }
  const id = s.nextId++;
  s.loans[id] = { id, root: rootId, kind: "view", active: true, taskId: null };
  return pass(s, { loanId: id });
}

// Borrow an exclusive edit loan.  Requires a mutable owned place (or an
// editable parameter) and excludes all other live loans.
function borrowEdit(state, bid) {
  const s = clone(state);
  const b = s.bindings[bid];
  if (!b) return fail("unknownBinding", `unknown binding ${bid}`);
  if (!territoryOpen(s, b.territory)) {
    return fail("useAfterTerritoryClose", `\`${b.name}\` belongs to a closed territory`);
  }
  if (b.state !== "live") {
    return fail(
      b.state === "moved" ? "useAfterMove" : "useOfUninitialized",
      `\`${b.name}\` cannot be edited because it is ${b.state}`,
    );
  }
  if (b.isView) {
    // We do not model edit-through-edit-view reborrowing in this small model.
    return fail("editReadOnlyView", `cannot edit \`${b.name}\` through a read-only view`);
  }
  if (!b.mutable) {
    return fail("notMutable", `\`${b.name}\` is not mutable`);
  }
  if (activeLoansOn(s, b.id).length > 0) {
    return fail(
      "editConflict",
      `\`${b.name}\` cannot be edited while another view/edit loan of it is live`,
    );
  }
  const id = s.nextId++;
  s.loans[id] = { id, root: b.id, kind: "edit", active: true, taskId: null };
  return pass(s, { loanId: id });
}

// Explicit write through an active exclusive edit loan.
function writeEditLoan(state, loanId) {
  const s = clone(state);
  const loan = s.loans[loanId];
  if (!loan || !loan.active || loan.kind !== "edit") {
    return fail("noActiveEditLoan", "write requires an active exclusive edit loan");
  }
  const root = s.bindings[loan.root];
  if (!root || root.state !== "live" || !territoryOpen(s, root.territory)) {
    return fail("danglingEdit", "edit loan points at a dead owner");
  }
  return pass(s);
}

// Non-lexical lifetime end: the loan is dead from this program point on.
function endLoan(state, loanId) {
  const s = clone(state);
  const loan = s.loans[loanId];
  if (!loan || !loan.active) {
    return fail("noActiveLoan", `loan ${loanId} is not active`);
  }
  loan.active = false;
  return pass(s);
}

// Store a named read-only view binding that depends on an owner binding.
function makeStoredView(state, ownerBid, name = "v") {
  const s = clone(state);
  const owner = s.bindings[ownerBid];
  if (!owner) return fail("unknownBinding", `unknown binding ${ownerBid}`);
  if (!territoryOpen(s, owner.territory) || owner.state !== "live") {
    return fail("useAfterMove", `\`${owner.name}\` is not live and cannot be viewed`);
  }
  if (activeLoansOn(s, ownerBid).some((l) => l.kind === "edit")) {
    return fail("editConflict", `\`${owner.name}\` cannot be viewed while edited`);
  }
  const loanId = s.nextId++;
  s.loans[loanId] = {
    id: loanId,
    root: ownerBid,
    kind: "view",
    active: true,
    taskId: null,
  };
  const bid = s.nextId++;
  addBinding(s, {
    id: bid,
    name,
    territory: owner.territory,
    ty: viewTypeOf(owner.ty),
    mutable: false,
    isView: true,
    root: ownerBid,
    loanId,
  });
  return pass(s, { bindingId: bid, loanId });
}

// Move an owned value into a take parameter or return it from its cane.
// Copy values are copied instead of moving.  A live view/edit loan blocks the
// move; a view value cannot itself be moved into a take parameter.
function moveBinding(state, bid, dest = "a take parameter") {
  const s = clone(state);
  const b = s.bindings[bid];
  if (!b) return fail("unknownBinding", `unknown binding ${bid}`);
  if (!territoryOpen(s, b.territory)) {
    return fail("useAfterTerritoryClose", `\`${b.name}\` belongs to a closed territory`);
  }
  if (isCopyType(b.ty)) return pass(s); // Copy: value copied, place stays live.
  if (b.isView) {
    return fail("cannotMoveView", `cannot move the view \`${b.name}\` into ${dest}`);
  }
  if (b.state === "moved") {
    return fail(
      "useAfterMove",
      `\`${b.name}\` was already moved into ${b.movedInto || "a previous move"}`,
    );
  }
  if (b.state !== "live") {
    return fail("useOfUninitialized", `\`${b.name}\` is not initialized`);
  }
  if (activeLoansOn(s, b.id).length > 0) {
    return fail("moveWhileBorrowed", `\`${b.name}\` cannot be moved while borrowed`);
  }
  b.state = "moved";
  b.movedInto = dest;
  return pass(s);
}

// Return an owned value from a cane.
function returnOwned(state, bid) {
  const s = clone(state);
  const b = s.bindings[bid];
  if (!b) return fail("unknownBinding", `unknown binding ${bid}`);
  if (b.isView || isViewType(b.ty)) {
    return fail("viewAsOwned", "cannot return a view as an owned value");
  }
  return moveBinding(state, bid, "the caller");
}

// Return a view from a cane.  The result must point into a view/edit input
// parameter (never into a local or a take parameter).
function returnView(state, bid) {
  const s = clone(state);
  const b = s.bindings[bid];
  if (!b) return fail("unknownBinding", `unknown binding ${bid}`);
  if (!territoryOpen(s, b.territory)) {
    return fail("useAfterTerritoryClose", `\`${b.name}\` belongs to a closed territory`);
  }
  if (b.isView) {
    const loan = s.loans[b.loanId];
    if (!loan || !loan.active) {
      return fail("staleView", `view \`${b.name}\` is no longer live`);
    }
  }
  const rootId = b.isView ? b.root : b.id;
  const root = s.bindings[rootId];
  if (!root || root.state !== "live" || !territoryOpen(s, root.territory)) {
    return fail("danglingView", "returned view does not point at a live owner");
  }
  if (root.paramMode === null || root.paramMode === "local") {
    return fail(
      "viewEscapeLocal",
      `this result points into \`${root.name}\`, which is destroyed when this cane returns`,
    );
  }
  if (root.paramMode === "take") {
    return fail(
      "viewEscapeTake",
      `this result points into \`${root.name}\`, which was taken by value and is destroyed when this cane returns`,
    );
  }
  if (root.paramMode === "view" || root.paramMode === "edit") {
    return pass(s, { regionDep: rootId });
  }
  return fail("viewEscapeUnknown", "this result points into a value that does not survive");
}

// Spawn a structured child task.  captures: [{ bid, access: 'copy'|'view'|'move' }].
// View captures require Share; moved captures require Transfer.  The child
// territory is tracked by the parent and must be joined (explicitly or by the
// parent's automatic scope-exit join) before the parent territory closes.
function spawnTask(state, parentTerritory, captures, resultTy) {
  const s = clone(state);
  const parent = s.territories[parentTerritory];
  if (!parent || !parent.open) {
    return fail("useAfterTerritoryClose", "cannot spawn from a closed territory");
  }
  if (!isTransfer(resultTy)) {
    return fail(
      "taskResultNonTransfer",
      `task result type ${resultTy} is not Transfer`,
    );
  }
  const taskId = s.nextId++;
  const childTerritory = addTerritory(s, s.nextId++, parentTerritory);
  const task = {
    id: taskId,
    parentTerritory,
    childTerritory,
    status: "running",
    joined: false,
    resultTy,
    captures: [],
  };
  for (const cap of captures) {
    const b = s.bindings[cap.bid];
    if (!b) return fail("unknownBinding", `unknown captured binding ${cap.bid}`);
    if (!territoryOpen(s, b.territory)) {
      return fail("useAfterTerritoryClose", `\`${b.name}\` belongs to a closed territory`);
    }
    if (cap.access === "copy") {
      if (!isCopyType(b.ty)) {
        return fail("captureNotCopy", `\`${b.name}\` is not Copy`);
      }
      task.captures.push({ bid: b.id, access: "copy" });
    } else if (cap.access === "view") {
      if (b.state !== "live") {
        return fail("useAfterMove", `\`${b.name}\` is not live and cannot be viewed by task`);
      }
      const rootId = rootOf(s, b.id);
      const root = s.bindings[rootId];
      if (!isShare(root.ty)) {
        return fail(
          "taskNonShare",
          `\`${b.name}\` is not Share and cannot be viewed from a spawned task`,
        );
      }
      if (activeLoansOn(s, rootId).some((l) => l.kind === "edit")) {
        return fail("editConflict", `\`${b.name}\` is being edited while captured by task`);
      }
      const loanId = s.nextId++;
      s.loans[loanId] = {
        id: loanId,
        root: rootId,
        kind: "view",
        active: true,
        taskId,
      };
      task.captures.push({ bid: rootId, access: "view", loanId });
    } else if (cap.access === "move") {
      if (isCopyType(b.ty)) {
        task.captures.push({ bid: b.id, access: "copy" });
        continue;
      }
      if (b.isView) {
        return fail("cannotMoveView", `cannot move the view \`${b.name}\` into a spawned task`);
      }
      if (b.state === "moved") {
        return fail("useAfterMove", `\`${b.name}\` was already moved`);
      }
      if (b.state !== "live") {
        return fail("useOfUninitialized", `\`${b.name}\` is not initialized`);
      }
      if (!isTransfer(b.ty)) {
        return fail(
          "taskNonTransfer",
          `\`${b.name}\` cannot be moved into a spawned task because its type is not Transfer`,
        );
      }
      if (activeLoansOn(s, b.id).length > 0) {
        return fail("moveWhileBorrowed", `\`${b.name}\` cannot be moved while borrowed`);
      }
      b.state = "moved";
      b.movedInto = "a spawned task";
      task.captures.push({ bid: b.id, access: "move" });
    } else {
      return fail("badCaptureAccess", `unknown capture access ${cap.access}`);
    }
  }
  s.tasks[taskId] = task;
  parent.tasks.push(taskId);
  return pass(s, { taskId, childTerritory });
}

function endTaskViewLoans(s, taskId) {
  for (const loan of Object.values(s.loans)) {
    if (loan.active && loan.taskId === taskId) loan.active = false;
  }
}

// Mark a running task completed and close its child territory.
function finishTask(state, taskId) {
  const s = clone(state);
  const task = s.tasks[taskId];
  if (!task) return fail("unknownTask", `unknown task ${taskId}`);
  if (task.joined) return fail("taskAlreadyJoined", `task ${taskId} is already joined`);
  if (task.status !== "running") {
    return fail("taskAlreadyDone", `task ${taskId} already finished`);
  }
  task.status = "done";
  endTaskViewLoans(s, taskId);
  closeTerritoryBody(s, task.childTerritory);
  return pass(s);
}

// Await a task: if still running, block until it completes, then join.
function awaitTask(state, taskId) {
  const s = clone(state);
  const task = s.tasks[taskId];
  if (!task) return fail("unknownTask", `unknown task ${taskId}`);
  if (task.joined) return fail("awaitTwice", `task ${taskId} was already awaited`);
  if (task.status === "running") {
    task.status = "done";
    endTaskViewLoans(s, taskId);
    closeTerritoryBody(s, task.childTerritory);
  }
  task.joined = true;
  return pass(s);
}

function closeTerritoryBody(s, terrId) {
  const t = s.territories[terrId];
  if (!t || !t.open) return;
  t.open = false;
  for (const bid of t.bindings) {
    const b = s.bindings[bid];
    b.state = "closed";
  }
  for (const loan of Object.values(s.loans)) {
    if (loan.active && loan.root != null) {
      const rb = s.bindings[loan.root];
      if (rb && rb.territory === terrId) loan.active = false;
    }
  }
}

// Close a territory with structured-task semantics.
// autoJoin=true models the specified scope-exit auto-join: every child task of
// this territory is awaited (and its result dropped) before release.
// autoJoin=false exposes the unsound shortcut and rejects if tasks are pending;
// it is used only to demonstrate why auto-join is required.
function closeTerritory(state, terrId, { autoJoin = true } = {}) {
  let s = clone(state);
  const t = s.territories[terrId];
  if (!t) return fail("unknownTerritory", `unknown territory ${terrId}`);
  if (!t.open) return fail("territoryAlreadyClosed", `territory ${terrId} is already closed`);
  const unjoined = t.tasks.filter((id) => !s.tasks[id].joined);
  if (unjoined.length > 0 && !autoJoin) {
    return fail(
      "unjoinedTasksAtExit",
      `territory ${terrId} has ${unjoined.length} unjoined task(s)`,
    );
  }
  if (autoJoin) {
    for (const id of unjoined) {
      const r = awaitTask(s, id);
      if (!r.ok) return r;
      s = r.state;
    }
  }
  // A parent territory cannot close before nested child territories that were
  // spawned from it (all such children were joined above).
  for (const tid of Object.keys(s.territories)) {
    const child = s.territories[tid];
    if (child.parent === terrId && child.open) {
      // Auto-join finishes children; with autoJoin=false this could be an
      // invariant violation, so reject in production rules.
      return fail("openChildTerritory", `child territory ${tid} is still open`);
    }
  }
  closeTerritoryBody(s, terrId);
  return pass(s);
}

// ---------------------------------------------------------------------------
// Invariants.
// ---------------------------------------------------------------------------

function checkInvariants(s) {
  const violations = [];
  const add = (code, detail) => violations.push({ code, detail });

  // Active loans must root in a live binding in an open territory.  In
  // particular, a view/edit can never keep pointing at moved or closed data.
  const editCounts = new Map();
  const viewCounts = new Map();
  for (const loan of Object.values(s.loans)) {
    if (!loan.active) continue;
    const root = s.bindings[loan.root];
    if (!root) {
      add("activeLoanMissingRoot", `loan ${loan.id} has no root binding`);
      continue;
    }
    if (!territoryOpen(s, root.territory)) {
      add("activeLoanRootTerritoryClosed", `loan ${loan.id} rooted in closed territory`);
    }
    if (root.state !== "live") {
      add("activeLoanOnDeadBinding", `loan ${loan.id} roots at ${root.name} (${root.state})`);
    }
    if (loan.kind === "edit") {
      editCounts.set(root.id, (editCounts.get(root.id) || 0) + 1);
    } else {
      viewCounts.set(root.id, (viewCounts.get(root.id) || 0) + 1);
    }
  }
  for (const [rootId, count] of editCounts) {
    if (count > 1) add("twoLiveEdits", `binding ${rootId} has ${count} live edit loans`);
    if ((viewCounts.get(rootId) || 0) > 0) {
      add("editWithLiveView", `binding ${rootId} has edit and view loans simultaneously`);
    }
  }

  // Stored views must not claim another territory's lifetime without a live
  // root; a stale view is allowed to exist only if the loan is inactive.
  for (const b of Object.values(s.bindings)) {
    if (!territoryOpen(s, b.territory) && b.state !== "closed") {
      add("closedTerritoryLiveBinding", `binding ${b.name} is ${b.state} in closed territory`);
    }
    if (b.isView && b.loanId != null) {
      const loan = s.loans[b.loanId];
      if (!loan) add("viewMissingLoan", `view ${b.name} has no loan record`);
      else if (loan.active && !territoryOpen(s, b.territory)) {
        add("activeViewInClosedTerritory", `view ${b.name} active across territory close`);
      }
    }
  }

  // Structured tasks: every joined task is complete and its child territory is
  // closed; every closed territory has no unjoined or running child tasks;
  // every running task's child territory is open and its parent is open.
  for (const task of Object.values(s.tasks)) {
    const child = s.territories[task.childTerritory];
    const parent = s.territories[task.parentTerritory];
    if (!child || !parent) {
      add("taskMissingTerritory", `task ${task.id} lacks parent/child territory`);
      continue;
    }
    if (!parent.tasks.includes(task.id)) {
      add("taskNotRegisteredInParent", `task ${task.id} missing from parent task list`);
    }
    if (task.joined) {
      if (task.status !== "done") {
        add("joinedTaskNotDone", `joined task ${task.id} is still ${task.status}`);
      }
      if (child.open) {
        add("joinedTaskChildOpen", `joined task ${task.id} child territory still open`);
      }
    }
    if (task.status === "running") {
      if (!child.open) add("runningTaskChildClosed", `running task ${task.id} child closed`);
      if (!parent.open) add("runningTaskParentClosed", `running task ${task.id} parent closed`);
    }
    if (child.parent !== task.parentTerritory) {
      add("taskTerritoryTreeMismatch", `task ${task.id} child parent link mismatch`);
    }
  }
  for (const t of Object.values(s.territories)) {
    if (!t.open) {
      for (const id of t.tasks) {
        const task = s.tasks[id];
        if (!task || !task.joined) {
          add("closedTerritoryHasUnjoinedTask", `territory ${t.id} closed with task ${id} unjoined`);
        }
      }
      for (const lid of Object.keys(s.loans)) {
        const loan = s.loans[lid];
        if (!loan.active) continue;
        const root = s.bindings[loan.root];
        if (root && root.territory === t.id) {
          add("closedTerritoryHasActiveLoan", `territory ${t.id} closed with loan ${lid}`);
        }
      }
    }
    if (t.parent != null) {
      const p = s.territories[t.parent];
      if (!p) add("territoryMissingParent", `territory ${t.id} has missing parent`);
      else if (p.open === false && t.open) {
        add("childTerritoryOutlivesParent", `territory ${t.id} open while parent closed`);
      }
    }
  }

  return violations;
}

function assertValid(s, label) {
  const bad = checkInvariants(s);
  assert.equal(
    bad.length,
    0,
    `${label}: invariant violation(s): ${JSON.stringify(bad)}`,
  );
}

// ---------------------------------------------------------------------------
// Expected-rejection checks (sample bad transitions).
// ---------------------------------------------------------------------------

function expectReject(result, code, label) {
  assert.equal(result.ok, false, `${label}: transition should be rejected`);
  assert.equal(result.error.code, code, `${label}: expected ${code}, got ${result.error.code}`);
}

function expectOk(result, label) {
  assert.equal(result.ok, true, `${label}: transition should pass (${JSON.stringify(result.error)})`);
  assertValid(result.state, label);
  return result;
}

function checkSampleTransitions() {
  let checks = 0;

  // 1. No use-after-move; Copy values are not moved; mutable place can be
  //    reinitialized with put!.
  {
    let s = newState();
    const r = expectOk(moveBinding(s, A, "consume"), "move owned Token");
    s = r.state;
    expectReject(readBinding(s, A), "useAfterMove", "read after move");
    expectReject(moveBinding(s, A, "consume"), "useAfterMove", "second move");
    expectReject(borrowView(s, A), "useAfterMove", "view after move");
    s = expectOk(writeBinding(s, A), "reinitialize moved mutable binding").state;
    expectOk(readBinding(s, A), "read after reinit");
    checks += 7;
  }

  // 2. Immutability: put! and edit-borrow require a mutable place.
  {
    const s = newState();
    expectReject(writeBinding(s, IMM), "notMutable", "write immutable");
    expectReject(borrowEdit(s, IMM), "notMutable", "edit immutable");
    expectOk(readBinding(s, IMM), "read immutable");
    // Copy scalar pass is a copy, so moving an Int binding leaves it usable.
    const s2 = clone(s);
    s2.bindings[A].ty = "Int";
    const r = expectOk(moveBinding(s2, A, "take copy"), "copy pass");
    expectOk(readBinding(r.state, A), "read after copy pass");
    checks += 5;
  }

  // 3. Views vs edits: shared views coexist; edit excludes everything; NLL
  //    expiry lets later edits through.
  {
    let s = newState();
    const v1 = expectOk(borrowView(s, A), "view1");
    const v2 = expectOk(borrowView(v1.state, A), "view2");
    s = v2.state;
    expectReject(borrowEdit(s, A), "editConflict", "edit with live view");
    expectReject(moveBinding(s, A, "consume"), "moveWhileBorrowed", "move with live view");
    expectReject(writeBinding(s, A), "editConflict", "write with live view");
    s = expectOk(endLoan(s, v1.loanId), "end view1").state;
    expectReject(borrowEdit(s, A), "editConflict", "edit with view2 live");
    s = expectOk(endLoan(s, v2.loanId), "end view2 (last use)").state;
    const e = expectOk(borrowEdit(s, A), "edit after views end");
    s = e.state;
    expectReject(readBinding(s, A), "readWhileEdited", "read while edited");
    expectReject(borrowView(s, A), "editConflict", "view while edited");
    expectReject(moveBinding(s, A, "consume"), "moveWhileBorrowed", "move while edited");
    s = expectOk(endLoan(s, e.loanId), "end edit loan").state;
    expectOk(readBinding(s, A), "read after edit ends");
    checks += 10;
  }

  // 4. Exclusive edit loan permits write through the loan and survives read
  //    checks through that loan's owner only.
  {
    let s = newState();
    const e = expectOk(borrowEdit(s, A), "edit A");
    s = e.state;
    expectOk(writeEditLoan(s, e.loanId), "write through edit loan");
    expectReject(writeEditLoan(expectOk(endLoan(s, e.loanId), "end edit").state, e.loanId),
      "noActiveEditLoan", "stale edit loan write");
    checks += 2;
  }

  // 5. Stored views: owner cannot move; expired view cannot be read; move is
  //    allowed after NLL end.
  {
    let s = newState();
    const v = expectOk(makeStoredView(s, A, "v"), "store view of a");
    s = v.state;
    expectOk(readBinding(s, v.bindingId), "read stored view");
    expectReject(moveBinding(s, A, "consume"), "moveWhileBorrowed", "move viewed owner");
    expectReject(borrowEdit(s, A), "editConflict", "edit viewed owner");
    expectReject(borrowEdit(s, v.bindingId), "editReadOnlyView", "edit through read-only view");
    expectReject(writeBinding(s, v.bindingId), "editReadOnlyView", "write view binding");
    s = expectOk(endLoan(s, v.loanId), "expire view").state;
    expectReject(readBinding(s, v.bindingId), "staleView", "read stale stored view");
    s = expectOk(moveBinding(s, A, "consume"), "move owner after view expiry").state;
    expectReject(readBinding(s, A), "useAfterMove", "owner moved");
    checks += 8;
  }

  // 6. View escapes on return: locals and take params are rejected; view/edit
  //    params are accepted and record a region dependency.
  {
    let s = newState();
    expectReject(returnView(s, LOCAL), "viewEscapeLocal", "return local view");
    expectReject(returnView(s, TAKE), "viewEscapeTake", "return take-param view");
    const rv = expectOk(returnView(s, VPARAM), "return view-param view");
    assert.equal(rv.regionDep, VPARAM, "region dependency is view param");
    const re = expectOk(returnView(s, EPARAM), "return edit-param view");
    assert.equal(re.regionDep, EPARAM, "region dependency is edit param");
    const v = expectOk(makeStoredView(s, LOCAL, "localView"), "store view of local");
    expectReject(returnView(v.state, v.bindingId), "viewEscapeLocal", "return stored local view");
    // Make a real view-valued binding and confirm returning it as owned fails.
    const own = newState();
    own.bindings[VPARAM].ty = viewTypeOf("Token");
    expectReject(returnOwned(own, VPARAM), "viewAsOwned", "return view as owned");
    checks += 7;
  }

  // 7. Structured tasks: Transfer/Share capture rules, moved captures, task
  //    result Transfer, double await, and explicit/automatic joining.
  {
    let s = newState();
    const sp = expectOk(spawnTask(s, 1, [{ bid: A, access: "move" }], "Int"), "spawn move Token");
    s = sp.state;
    assert.equal(s.bindings[A].state, "moved", "spawned capture is moved out of parent");
    expectReject(readBinding(s, A), "useAfterMove", "parent uses task-moved value");
    const done = expectOk(awaitTask(s, sp.taskId), "await task");
    s = done.state;
    assert.equal(s.tasks[sp.taskId].joined, true, "task joined");
    expectReject(awaitTask(s, sp.taskId), "awaitTwice", "double await");
    checks += 4;

    const s2 = newState();
    expectReject(spawnTask(s2, 1, [{ bid: RC, access: "move" }], "Int"),
      "taskNonTransfer", "spawn Rc move");
    expectReject(spawnTask(s2, 1, [{ bid: A, access: "view" }], "Int"),
      "taskNonShare", "spawn non-Share Token view");
    expectReject(spawnTask(s2, 1, [], "Rc"), "taskResultNonTransfer", "Rc task result");
    expectOk(spawnTask(s2, 1, [{ bid: SH, access: "view" }], "Int"), "spawn Share view");
    const copyState = newState();
    copyState.bindings[A].ty = "Int";
    const cp = expectOk(spawnTask(copyState, 1, [{ bid: A, access: "copy" }], "Int"), "spawn copy Int");
    assert.equal(cp.state.bindings[A].state, "live", "copy capture leaves owner live");
    checks += 6;

    // Shared captures create a live read loan until the task is joined; an
    // exclusive edit conflicts while the task can still read the value.
    let s3 = clone(s2);
    s3.bindings[SH].mutable = true;
    const sv = expectOk(spawnTask(s3, 1, [{ bid: SH, access: "view" }], "Int"), "spawn shared view");
    expectReject(borrowEdit(sv.state, SH), "editConflict", "edit while task views shared");
    const joined = expectOk(awaitTask(sv.state, sv.taskId), "join view task");
    expectOk(borrowEdit(joined.state, SH), "edit after task join");

    // Explicit premature close is rejected; auto-join finishes the task and
    // closes both parent and child territories with no invariant violations.
    let s4 = newState();
    const sp4 = expectOk(spawnTask(s4, 1, [{ bid: SH, access: "view" }], "Int"), "spawn for close");
    expectReject(closeTerritory(sp4.state, 1, { autoJoin: false }),
      "unjoinedTasksAtExit", "close without join");
    const closed = expectOk(closeTerritory(sp4.state, 1, { autoJoin: true }), "auto-join close");
    assert.equal(closed.state.territories[1].open, false, "root closed");
    assert.equal(closed.state.tasks[sp4.taskId].joined, true, "auto-joined task joined");
    assert.equal(closed.state.territories[sp4.childTerritory].open, false, "child closed");
    expectReject(readBinding(closed.state, SH), "useAfterTerritoryClose", "read after close");
    checks += 8;

    // Negative meta-test: the invariant checker catches an unsound "close
    // without joining" transition if one were accidentally admitted.
    let tampered = clone(sp4.state);
    tampered.territories[1].open = false;
    tampered.bindings[1].state = "closed";
    const violations = checkInvariants(tampered);
    assert(
      violations.some((v) => v.code === "closedTerritoryHasUnjoinedTask"),
      `invariant checker must flag premature close: ${JSON.stringify(violations)}`,
    );
    checks += 1;
  }

  // 8. Small finite grid of binding status x loan state x mutability, checking
  //    that read/edit/move predicates match the specification table.
  {
    const statuses = ["live", "moved", "uninit", "closed"];
    for (const status of statuses) {
      for (const mutable of [false, true]) {
        for (const loanState of ["none", "view", "edit"]) {
          const s = newState();
          const b = s.bindings[A];
          b.mutable = mutable;
          b.state = status === "closed" ? "live" : status;
          if (status === "closed") closeTerritoryBody(s, 1);
          if (loanState !== "none" && status === "live") {
            const id = s.nextId++;
            s.loans[id] = { id, root: A, kind: loanState, active: true, taskId: null };
          }
          const live = status === "live";
          const readShouldPass = live && loanState !== "edit";
          const editShouldPass = live && mutable && loanState === "none";
          const moveShouldPass = live && loanState === "none";
          const rr = readBinding(s, A);
          const er = borrowEdit(s, A);
          const mr = moveBinding(s, A, "test");
          assert.equal(rr.ok, readShouldPass, `grid read ${status}/${mutable}/${loanState}`);
          assert.equal(er.ok, editShouldPass, `grid edit ${status}/${mutable}/${loanState}`);
          assert.equal(mr.ok, moveShouldPass, `grid move ${status}/${mutable}/${loanState}`);
          checks += 3;
        }
      }
    }
  }

  return checks;
}

// ---------------------------------------------------------------------------
// Bounded exhaustive transition exploration.
// ---------------------------------------------------------------------------

function transitionActions(s) {
  // State-independent action names; each maps to a deterministic rule call.
  const actions = [
    "readA",
    "writeA",
    "viewA",
    "editA",
    "moveA",
    "endOldestLoan",
    "spawnMoveA",
    "spawnMoveR",
    "spawnViewToken",
    "spawnViewShared",
    "awaitOldestTask",
    "closeAutoJoin",
  ];
  return actions;
}

function applyAction(state, action) {
  switch (action) {
    case "readA":
      return readBinding(state, A);
    case "writeA":
      return writeBinding(state, A);
    case "viewA":
      return borrowView(state, A);
    case "editA":
      return borrowEdit(state, A);
    case "moveA":
      return moveBinding(state, A, "consume");
    case "endOldestLoan": {
      const active = Object.values(state.loans)
        .filter((l) => l.active)
        .sort((a, b) => a.id - b.id);
      if (active.length === 0) return fail("noActiveLoan", "no active loan to end");
      return endLoan(state, active[0].id);
    }
    case "spawnMoveA":
      return spawnTask(state, 1, [{ bid: A, access: "move" }], "Int");
    case "spawnMoveR":
      return spawnTask(state, 1, [{ bid: RC, access: "move" }], "Int");
    case "spawnViewToken":
      return spawnTask(state, 1, [{ bid: A, access: "view" }], "Int");
    case "spawnViewShared":
      return spawnTask(state, 1, [{ bid: SH, access: "view" }], "Int");
    case "awaitOldestTask": {
      const tasks = Object.values(state.tasks)
        .filter((t) => !t.joined)
        .sort((a, b) => a.id - b.id);
      if (tasks.length === 0) return fail("unknownTask", "no unjoined task");
      return awaitTask(state, tasks[0].id);
    }
    case "closeAutoJoin":
      if (!state.territories[1].open) return fail("territoryAlreadyClosed", "root closed");
      return closeTerritory(state, 1, { autoJoin: true });
    default:
      throw new Error(`unknown action ${action}`);
  }
}

function normalizeKey(s) {
  // Compact deterministic key.  nextId is included; bounded depth keeps the
  // state space small, and including it avoids conflating distinct handles.
  return JSON.stringify(s);
}

function explore({ maxDepth = 4 } = {}) {
  const initial = newState();
  assertValid(initial, "initial state");
  const queue = [{ state: initial, depth: 0, path: [] }];
  const seen = new Set([normalizeKey(initial)]);
  let states = 1;
  let validEdges = 0;
  let rejectedEdges = 0;
  let maxDepthReached = 0;

  while (queue.length > 0) {
    const { state, depth, path } = queue.shift();
    maxDepthReached = Math.max(maxDepthReached, depth);
    if (depth >= maxDepth) continue;
    for (const action of transitionActions(state)) {
      const r = applyAction(state, action);
      if (!r.ok) {
        rejectedEdges++;
        continue;
      }
      validEdges++;
      assertValid(r.state, `path ${[...path, action].join(" -> ")}`);
      const key = normalizeKey(r.state);
      if (!seen.has(key)) {
        seen.add(key);
        states++;
        queue.push({ state: r.state, depth: depth + 1, path: [...path, action] });
      }
    }
  }
  return { states, validEdges, rejectedEdges, maxDepthReached, actions: transitionActions(initial).length };
}

// ---------------------------------------------------------------------------
// Abstract stackful work-stealing + joining-worker-help scheduler model.
// ---------------------------------------------------------------------------
//
// Models a tiny spawn/join task graph:
//   task 0: spawn 1, spawn 2, join 1, join 2, finish
//   task 1: finish
//   task 2: spawn 3, join 3, finish
//   task 3: finish
//
// Workers own double-ended queues (tail push/pop), idle workers may steal from
// the head of another worker's queue or consume the shared injector queue, and
// a worker blocked in join helps by taking a queued task onto a nested stack.
// The state space is finite; we exhaustively explore all interleavings for 1..3
// workers and check queue/stack ownership, join-before-target-done, no stuck
// nonterminal states, eventual completion, and that helping/stealing occur.

const SCHED_SCRIPTS = [
  [
    { op: "spawn", child: 1 },
    { op: "spawn", child: 2 },
    { op: "join", target: 1 },
    { op: "join", target: 2 },
    { op: "finish" },
  ],
  [{ op: "finish" }],
  [
    { op: "spawn", child: 3 },
    { op: "join", target: 3 },
    { op: "finish" },
  ],
  [{ op: "finish" }],
];

function schedInitial(n) {
  return {
    pc: [0, 0, 0, 0],
    spawned: [true, false, false, false],
    done: [false, false, false, false],
    queues: Array.from({ length: n }, () => []),
    injector: [0],
    stacks: Array.from({ length: n }, () => []),
  };
}

function schedKey(s) {
  return JSON.stringify(s);
}

function schedClone(s) {
  return {
    pc: s.pc.slice(),
    spawned: s.spawned.slice(),
    done: s.done.slice(),
    queues: s.queues.map((q) => q.slice()),
    injector: s.injector.slice(),
    stacks: s.stacks.map((st) => st.slice()),
  };
}

function schedLocations(s) {
  const locs = new Map();
  const add = (id, loc) => {
    if (!locs.has(id)) locs.set(id, []);
    locs.get(id).push(loc);
  };
  for (let w = 0; w < s.stacks.length; w++) {
    for (const id of s.stacks[w]) add(id, `stack${w}`);
    for (const id of s.queues[w]) add(id, `queue${w}`);
  }
  for (const id of s.injector) add(id, "injector");
  return locs;
}

function schedInvariants(s) {
  const bad = [];
  const locs = schedLocations(s);
  for (let id = 0; id < SCHED_SCRIPTS.length; id++) {
    const where = locs.get(id) || [];
    if (s.done[id] && (where.length || !s.spawned[id])) {
      bad.push(`doneTask${id}Location`);
    }
    if (s.spawned[id] && !s.done[id] && where.length !== 1) {
      bad.push(`liveTask${id}LocationCount${where.length}`);
    }
    if (!s.spawned[id] && (where.length || s.pc[id] !== 0 || s.done[id])) {
      bad.push(`unspawnedTask${id}Active`);
    }
    if (s.done[id] && s.pc[id] !== SCHED_SCRIPTS[id].length) {
      bad.push(`doneTask${id}IncompleteScript`);
    }
    for (let j = 0; j < SCHED_SCRIPTS[id].length; j++) {
      const st = SCHED_SCRIPTS[id][j];
      if (st.op === "join" && s.pc[id] > j && !s.done[st.target]) {
        bad.push(`joinTask${id}CompletedBeforeTarget${st.target}`);
      }
    }
  }
  for (let w = 0; w < s.stacks.length; w++) {
    if (new Set(s.stacks[w]).size !== s.stacks[w].length) {
      bad.push(`duplicateStackTask${w}`);
    }
  }
  return bad;
}

function schedTransitions(s) {
  const out = [];
  const n = s.stacks.length;

  // Idle workers launch queued work (own queue tail, steal another head, or injector head).
  for (let w = 0; w < n; w++) {
    if (s.stacks[w].length !== 0) continue;
    const tryLaunch = (label, mutate) => {
      const ns = schedClone(s);
      const id = mutate(ns);
      if (id == null) return;
      ns.stacks[w].push(id);
      out.push({ label, state: ns, kinds: [label.includes("steal") ? "steal" : "launch"] });
    };
    if (s.queues[w].length > 0) {
      tryLaunch(`launch ${w} own`, (ns) => ns.queues[w].pop());
    }
    for (let v = 0; v < n; v++) {
      if (v === w) continue;
      if (s.queues[v].length > 0) {
        tryLaunch(`launch ${w} steal ${v}`, (ns) => ns.queues[v].shift());
      }
    }
    if (s.injector.length > 0) {
      tryLaunch(`launch ${w} injector`, (ns) => ns.injector.shift());
    }
  }

  // Running workers execute their top task's next script step.
  for (let w = 0; w < n; w++) {
    const st = s.stacks[w];
    if (st.length === 0) continue;
    const t = st[st.length - 1];
    const step = SCHED_SCRIPTS[t][s.pc[t]];
    if (!step) continue;
    if (step.op === "spawn") {
      const ns = schedClone(s);
      const child = step.child;
      if (ns.spawned[child]) {
        out.push({ label: `bad double spawn ${child}`, state: ns, kinds: ["invalid"] });
        continue;
      }
      ns.spawned[child] = true;
      ns.queues[w].push(child);
      ns.pc[t]++;
      out.push({ label: `step ${w} spawn ${child}`, state: ns, kinds: ["step"] });
    } else if (step.op === "finish") {
      const ns = schedClone(s);
      ns.pc[t]++;
      ns.done[t] = true;
      ns.stacks[w].pop();
      out.push({ label: `step ${w} finish ${t}`, state: ns, kinds: ["step"] });
    } else if (step.op === "join") {
      const target = step.target;
      if (s.done[target]) {
        const ns = schedClone(s);
        ns.pc[t]++;
        out.push({ label: `step ${w} join ${target} done`, state: ns, kinds: ["step"] });
      } else {
        // Join cannot complete; worker helps by taking a queued task if any.
        if (s.queues[w].length > 0) {
          const ns = schedClone(s);
          const child = ns.queues[w].pop();
          ns.stacks[w].push(child);
          out.push({ label: `help ${w} own ${child}`, state: ns, kinds: ["help"] });
        }
        for (let v = 0; v < n; v++) {
          if (v === w) continue;
          if (s.queues[v].length > 0) {
            const ns = schedClone(s);
            const child = ns.queues[v].shift();
            ns.stacks[w].push(child);
            out.push({ label: `help ${w} steal ${v} ${child}`, state: ns, kinds: ["help", "steal"] });
          }
        }
        if (s.injector.length > 0) {
          const ns = schedClone(s);
          const child = ns.injector.shift();
          ns.stacks[w].push(child);
          out.push({ label: `help ${w} injector ${child}`, state: ns, kinds: ["help"] });
        }
      }
    }
  }
  return out;
}

function checkSchedulerModel() {
  let checks = 0;
  const summary = [];
  for (const n of [1, 2, 3]) {
    const initial = schedInitial(n);
    assert.equal(schedInvariants(initial).length, 0, `scheduler ${n}: initial invariant`);
    checks++;
    const queue = [initial];
    const seen = new Set([schedKey(initial)]);
    let states = 1;
    let edges = 0;
    let terminalAllDone = 0;
    let sawHelp = false;
    let sawSteal = false;
    let sawNestedHelp = false;
    while (queue.length > 0) {
      const s = queue.shift();
      const bad = schedInvariants(s);
      assert.equal(bad.length, 0, `scheduler ${n}: invariant violations ${JSON.stringify(bad)} state=${schedKey(s)}`);
      checks++;
      const transitions = schedTransitions(s);
      const allDone = s.done.every(Boolean);
      if (allDone) {
        terminalAllDone++;
        assert.equal(s.stacks.every((st) => st.length === 0), true, `scheduler ${n}: all done but stack nonempty`);
        assert.equal(s.queues.every((q) => q.length === 0), true, `scheduler ${n}: all done but queue nonempty`);
        assert.equal(s.injector.length, 0, `scheduler ${n}: all done but injector nonempty`);
        continue;
      }
      assert(transitions.length > 0, `scheduler ${n}: stuck nonterminal state ${schedKey(s)}`);
      for (const tr of transitions) {
        assert(!tr.kinds.includes("invalid"), `scheduler ${n}: invalid transition ${tr.label}`);
        edges++;
        if (tr.kinds.includes("help")) sawHelp = true;
        if (tr.kinds.includes("steal")) sawSteal = true;
        if (tr.kinds.includes("help") && tr.state.stacks.some((st) => st.length >= 3)) sawNestedHelp = true;
        const key = schedKey(tr.state);
        if (!seen.has(key)) {
          seen.add(key);
          states++;
          queue.push(tr.state);
        }
      }
    }
    assert(terminalAllDone > 0, `scheduler ${n}: no completed terminal state reachable`);
    assert(sawHelp, `scheduler ${n}: joining-worker help was never exercised`);
    if (n >= 2) assert(sawSteal, `scheduler ${n}: work stealing was never exercised`);
    assert(sawNestedHelp, `scheduler ${n}: nested helping stack was never exercised`);
    checks += 5;
    summary.push({ n, states, edges, terminalAllDone, sawSteal, sawHelp, sawNestedHelp });
  }
  return { checks, summary };
}

// ---------------------------------------------------------------------------
// Main.
// ---------------------------------------------------------------------------

const sampleChecks = checkSampleTransitions();
const schedulerModel = checkSchedulerModel();
const stats = explore({ maxDepth: 4 });
// The model must have exercised real branching, not just rejected everything.
assert(stats.states > 10, "exploration should reach multiple legal states");
assert(stats.validEdges > 20, "exploration should include legal transitions");
assert(stats.rejectedEdges > 20, "exploration should include rejected transitions");

console.log("model_check: OK");
console.log(`  sample transition assertions: ${sampleChecks}`);
console.log(
  `  bounded exploration: depth=${stats.maxDepthReached}, actions=${stats.actions}, states=${stats.states}, valid_edges=${stats.validEdges}, rejected_edges=${stats.rejectedEdges}`,
);
console.log(
  `  work-stealing scheduler model: assertions=${schedulerModel.checks} ` +
    schedulerModel.summary.map((x) => `workers=${x.n}:states=${x.states}/edges=${x.edges}/done=${x.terminalAllDone}/steal=${x.sawSteal}/help=${x.sawHelp}/nested=${x.sawNestedHelp}`).join(" "),
);
console.log("  invariants checked: no use-after-move/close, edit exclusivity, view roots live, view escape, task Transfer/Share, auto-join, scheduler ownership/join/progress");
