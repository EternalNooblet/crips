import { spawn } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(__dirname, '..');
const bin = process.env.CRIPS_BIN || path.join(repo, 'compiler', 'target', 'debug', 'crips');

const SAMPLE = `(set Demo
  (export add main)
  (const answer 42)
  (blueprint Point (x Int) (y Int))
  (contract Describe
    (cane describe ((self (view Self))) -> Text))
  (implement Describe Point
    (cane describe ((self (view Point))) -> Text "point"))
  (test "adds numbers" (assert (== (add 1 2) 3)))
  (cane add ((a Int) (b Int)) -> Int
    (let sum (+ a b))
    sum)
  (cane main () -> ()
    (let p (Point 1 2))
    (let total (add answer 1))
    (println (format "~a ~a" total (describe p)))))
`;

const DOC2 = `(set Other
  (cane run () -> ()
    (println "hi")))
`;

const DOC3 = `(set Shapes2
  (blueprint Widget (x Int))
  (cane make () -> Widget
    (Widget 1)))
`;

const URI = 'file:///lsp_smoke.crips';
const URI2 = 'file:///lsp_smoke_other.crips';
const URI3 = 'file:///lsp_smoke_shapes.crips';

function posOf(text, needle, offset = 0, which = 'first') {
  let idx = which === 'last' ? text.lastIndexOf(needle) : text.indexOf(needle);
  if (idx < 0) throw new Error(`needle not found: ${needle}`);
  idx += offset;
  const before = text.slice(0, idx);
  const lines = before.split('\n');
  return { line: lines.length - 1, character: lines[lines.length - 1].length };
}

function assert(cond, msg) {
  if (!cond) throw new Error(`assertion failed: ${msg}`);
}

function main() {
  const child = spawn(bin, ['lsp'], { stdio: ['pipe', 'pipe', 'pipe'] });
  let nextId = 1;
  const pending = new Map();
  const notifications = [];
  let buf = Buffer.alloc(0);
  let stderr = '';

  child.stderr.on('data', (d) => { stderr += d.toString(); });

  child.stdout.on('data', (chunk) => {
    buf = Buffer.concat([buf, chunk]);
    for (;;) {
      const sep = buf.indexOf('\r\n\r\n');
      if (sep < 0) break;
      const header = buf.slice(0, sep).toString('utf8');
      const m = /Content-Length:\s*(\d+)/i.exec(header);
      if (!m) throw new Error(`bad LSP header: ${header}`);
      const len = Number(m[1]);
      const start = sep + 4;
      if (buf.length < start + len) break;
      const body = buf.slice(start, start + len).toString('utf8');
      buf = buf.slice(start + len);
      const msg = JSON.parse(body);
      if (msg.id !== undefined && pending.has(msg.id)) {
        const p = pending.get(msg.id);
        pending.delete(msg.id);
        p.resolve(msg);
      } else {
        notifications.push(msg);
      }
    }
  });

  function send(obj) {
    const body = JSON.stringify(obj);
    child.stdin.write(`Content-Length: ${Buffer.byteLength(body, 'utf8')}\r\n\r\n${body}`);
  }

  function notify(method, params) {
    send({ jsonrpc: '2.0', method, params });
  }

  function request(method, params) {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      pending.set(id, { resolve, reject });
      send({ jsonrpc: '2.0', id, method, params });
      setTimeout(() => {
        if (pending.has(id)) {
          pending.delete(id);
          reject(new Error(`timeout waiting for ${method}`));
        }
      }, 10000);
    });
  }

  async function run() {
    const init = await request('initialize', {
      processId: process.pid,
      rootUri: `file://${repo}`,
      capabilities: {},
    });
    const caps = init.result && init.result.capabilities;
    assert(caps, 'initialize returns capabilities');
    assert(caps.hoverProvider, 'hover capability advertised');
    assert(caps.definitionProvider, 'definition capability advertised');
    assert(caps.referencesProvider, 'references capability advertised');
    assert(caps.renameProvider && caps.renameProvider.prepareProvider, 'rename capability advertised');
    assert(caps.documentSymbolProvider, 'documentSymbol capability advertised');
    assert(caps.completionProvider, 'completion capability advertised');
    assert(caps.documentFormattingProvider, 'formatting capability preserved');
    notify('initialized', {});

    const open = (uri, text) => notify('textDocument/didOpen', {
      textDocument: { uri, languageId: 'crips', version: 1, text },
    });
    open(URI, SAMPLE);
    open(URI2, DOC2);
    open(URI3, DOC3);

    // formatting still works
    const fmt = await request('textDocument/formatting', {
      textDocument: { uri: URI },
      options: { tabSize: 2, insertSpaces: true },
    });
    assert(Array.isArray(fmt.result) && fmt.result.length === 1, 'formatting returns edit');
    assert(typeof fmt.result[0].newText === 'string' && fmt.result[0].newText.length > 0, 'formatted text present');

    // diagnostics notification delivered for didOpen
    const diagNote = notifications.find(
      (n) => n.method === 'textDocument/publishDiagnostics' && n.params.uri === URI,
    );
    assert(diagNote, 'publishDiagnostics notification present');
    assert(Array.isArray(diagNote.params.diagnostics), 'diagnostics is array');
    assert(diagNote.params.diagnostics.length === 0, `sample has no diagnostics, got ${JSON.stringify(diagNote.params.diagnostics)}`);

    // hover: cane usage
    const addUse = posOf(SAMPLE, '(add answer 1)', 1);
    const hoverCane = await request('textDocument/hover', { textDocument: { uri: URI }, position: addUse });
    assert(hoverCane.result && hoverCane.result.contents && hoverCane.result.contents.value, 'hover returns markdown contents');
    const caneHover = hoverCane.result.contents.value;
    assert(caneHover.includes('cane') && caneHover.includes('signature'), `cane hover kind/signature: ${caneHover}`);
    assert(caneHover.includes('ownership') && caneHover.includes('view') && caneHover.includes('Int'), `cane hover ownership/type: ${caneHover}`);

    // hover: parameter usage
    const aUse = posOf(SAMPLE, '(+ a b)', 3);
    const hoverParam = await request('textDocument/hover', { textDocument: { uri: URI }, position: aUse });
    const paramHover = hoverParam.result && hoverParam.result.contents.value;
    assert(paramHover && paramHover.includes('parameter') && paramHover.includes('view'), `param hover: ${paramHover}`);

    // hover: local usage
    const sumUse = posOf(SAMPLE, 'sum)', 0);
    const hoverLocal = await request('textDocument/hover', { textDocument: { uri: URI }, position: sumUse });
    const localHover = hoverLocal.result && hoverLocal.result.contents.value;
    assert(localHover && localHover.includes('local') && localHover.includes('Int') && localHover.includes('take'), `local hover: ${localHover}`);

    // hover: parameter and local definitions themselves
    const aDefHoverPos = posOf(SAMPLE, '(a Int)', 1);
    const hoverParamDef = await request('textDocument/hover', { textDocument: { uri: URI }, position: aDefHoverPos });
    const paramDefHover = hoverParamDef.result && hoverParamDef.result.contents.value;
    assert(paramDefHover && paramDefHover.includes('parameter'), `param definition hover: ${paramDefHover}`);
    const sumDefHoverPos = posOf(SAMPLE, '(let sum', 5);
    const hoverLocalDef = await request('textDocument/hover', { textDocument: { uri: URI }, position: sumDefHoverPos });
    const localDefHover = hoverLocalDef.result && hoverLocalDef.result.contents.value;
    assert(localDefHover && localDefHover.includes('local') && localDefHover.includes('sum'), `local definition hover: ${localDefHover}`);

    // hover: blueprint type annotation (not an AST expr occurrence)
    const pointTypeUse = posOf(SAMPLE, '(view Point)', 6);
    const hoverBp = await request('textDocument/hover', { textDocument: { uri: URI }, position: pointTypeUse });
    const bpHover = hoverBp.result && hoverBp.result.contents.value;
    assert(bpHover && bpHover.includes('blueprint') && bpHover.includes('Point'), `blueprint hover: ${bpHover}`);

    // definition: cane usage -> cane declaration
    const addDefPos = posOf(SAMPLE, '(cane add', 6);
    const defCane = await request('textDocument/definition', { textDocument: { uri: URI }, position: addUse });
    assert(defCane.result && defCane.result.range.start.line === addDefPos.line, 'cane definition location');

    // definition: local usage -> let binding line
    const sumDef = posOf(SAMPLE, '(let sum', 5);
    const defLocal = await request('textDocument/definition', { textDocument: { uri: URI }, position: sumUse });
    assert(defLocal.result && defLocal.result.uri === URI, 'local definition location');
    assert(defLocal.result.range.start.line === sumDef.line, `local definition line ${defLocal.result.range.start.line} == ${sumDef.line}`);

    // definition: param usage -> param in cane signature
    const aDef = posOf(SAMPLE, '(a Int)', 1);
    const defParam = await request('textDocument/definition', { textDocument: { uri: URI }, position: aUse });
    assert(defParam.result && defParam.result.range.start.line === aDef.line, 'param definition location');

    // definition: const usage -> const declaration
    const answerUse = posOf(SAMPLE, 'answer', 0, 'last');
    const answerDef = posOf(SAMPLE, 'answer', 0);
    const defConst = await request('textDocument/definition', { textDocument: { uri: URI }, position: answerUse });
    assert(defConst.result && defConst.result.range.start.line === answerDef.line, 'const definition location');

    // definition: blueprint via constructor and via type annotation
    const pointCtorUse = posOf(SAMPLE, '(Point 1 2)', 1);
    const pointDef = posOf(SAMPLE, '(blueprint Point', 11);
    const defBp = await request('textDocument/definition', { textDocument: { uri: URI }, position: pointCtorUse });
    assert(defBp.result && defBp.result.range.start.line === pointDef.line, 'blueprint definition via constructor');
    const defBpType = await request('textDocument/definition', { textDocument: { uri: URI }, position: pointTypeUse });
    assert(defBpType.result && defBpType.result.range.start.line === pointDef.line, 'blueprint definition via type token');

    // definition: contract method call -> contract method declaration
    const describeUse = posOf(SAMPLE, '(describe p)', 1);
    const describeDef = posOf(SAMPLE, '(cane describe', 6);
    const defMethod = await request('textDocument/definition', { textDocument: { uri: URI }, position: describeUse });
    assert(defMethod.result && defMethod.result.range.start.line === describeDef.line, `contract method definition: ${JSON.stringify(defMethod.result)}`);

    // definition: graceful null for builtin
    const printlnPos = posOf(SAMPLE, '(println', 1);
    const defBuiltin = await request('textDocument/definition', { textDocument: { uri: URI }, position: printlnPos });
    assert(defBuiltin.result === null || defBuiltin.result === undefined, 'builtin definition is null');

    // references: cane add in current doc
    const refsAdd = await request('textDocument/references', {
      textDocument: { uri: URI },
      position: addUse,
      context: { includeDeclaration: true },
    });
    assert(Array.isArray(refsAdd.result), 'references returns array');
    assert(refsAdd.result.length >= 3, `add references count ${refsAdd.result.length}`);
    assert(refsAdd.result.some((l) => l.range.start.line === posOf(SAMPLE, '(cane add', 6).line), 'add references include declaration');
    const refsAddNoDecl = await request('textDocument/references', {
      textDocument: { uri: URI },
      position: addUse,
      context: { includeDeclaration: false },
    });
    assert(refsAddNoDecl.result.length === refsAdd.result.length - 1, 'includeDeclaration false excludes declaration');

    // references: blueprint includes type annotations
    const refsPoint = await request('textDocument/references', {
      textDocument: { uri: URI },
      position: pointTypeUse,
      context: { includeDeclaration: true },
    });
    assert(refsPoint.result.length >= 4, `point references include type/ctor/def, got ${refsPoint.result.length}`);

    // references: cross-document for builtin println
    const refsPrintln = await request('textDocument/references', {
      textDocument: { uri: URI },
      position: printlnPos,
      context: { includeDeclaration: true },
    });
    assert(refsPrintln.result.some((l) => l.uri === URI), 'println refs in doc1');
    assert(refsPrintln.result.some((l) => l.uri === URI2), 'println refs in doc2');

    // document symbols
    const symbols = await request('textDocument/documentSymbol', { textDocument: { uri: URI } });
    assert(Array.isArray(symbols.result), 'documentSymbol returns array');
    const names = symbols.result.map((s) => s.name);
    for (const want of ['add', 'main', 'answer', 'Point', 'Describe', 'adds numbers']) {
      assert(names.includes(want), `document symbols include ${want}: ${names.join(', ')}`);
    }
    const kindOf = (n) => symbols.result.find((s) => s.name === n).kind;
    assert(kindOf('add') === 12, 'cane kind Function');
    assert(kindOf('Point') === 23, 'blueprint kind Struct');
    assert(kindOf('Describe') === 11, 'contract kind Interface');
    assert(kindOf('answer') === 14, 'const kind Constant');

    // completion
    const comp = await request('textDocument/completion', {
      textDocument: { uri: URI },
      position: addUse,
    });
    const items = Array.isArray(comp.result) ? comp.result : comp.result && comp.result.items;
    assert(Array.isArray(items), 'completion returns items');
    const labels = items.map((i) => i.label);
    for (const want of ['let', 'cane', 'blueprint', 'Point', 'add', 'answer', 'println']) {
      assert(labels.includes(want), `completion includes ${want}`);
    }

    // prepareRename + rename local (same length so we can re-hover the same position)
    const prepLocal = await request('textDocument/prepareRename', {
      textDocument: { uri: URI },
      position: sumUse,
    });
    assert(prepLocal.result && prepLocal.result.placeholder === 'sum', `prepareRename placeholder: ${JSON.stringify(prepLocal.result)}`);

    // invalid identifiers and collisions rejected
    for (const bad of ['1bad', 'let', 'bad name', '', 'a.b']) {
      const badRename = await request('textDocument/rename', {
        textDocument: { uri: URI },
        position: sumUse,
        newName: bad,
      });
      assert(badRename.result === null || badRename.error, `invalid rename ${JSON.stringify(bad)} rejected`);
    }
    const colliding = await request('textDocument/rename', {
      textDocument: { uri: URI },
      position: sumUse,
      newName: 'a',
    });
    assert(colliding.result === null || colliding.error, 'local collision rename rejected');

    const renameLocal = await request('textDocument/rename', {
      textDocument: { uri: URI },
      position: sumUse,
      newName: 'sxm',
    });
    assert(renameLocal.result && renameLocal.result.changes, `rename returns WorkspaceEdit: ${JSON.stringify(renameLocal)}`);
    const localEdits = renameLocal.result.changes[URI];
    assert(Array.isArray(localEdits) && localEdits.length === 2, `local rename edits count ${localEdits && localEdits.length}`);
    assert(localEdits.every((e) => e.newText === 'sxm'), 'local rename newText');
    // server's internal open document was updated: same coordinates now hover sxm
    const hoverRenamed = await request('textDocument/hover', { textDocument: { uri: URI }, position: sumUse });
    const renamedHover = hoverRenamed.result && hoverRenamed.result.contents.value;
    assert(renamedHover && renamedHover.includes('sxm') && renamedHover.includes('local'), `internal doc updated after rename: ${renamedHover}`);

    // top-level rename collision (const answer -> existing cane add) rejected
    const answerDefPos = posOf(SAMPLE, 'answer', 0);
    const collideTop = await request('textDocument/rename', {
      textDocument: { uri: URI },
      position: answerDefPos,
      newName: 'add',
    });
    assert(collideTop.result === null || collideTop.error, 'top-level collision rename rejected');

    // top-level rename const answer -> result updates def + usage
    const renameTop = await request('textDocument/rename', {
      textDocument: { uri: URI },
      position: answerDefPos,
      newName: 'result',
    });
    assert(renameTop.result && renameTop.result.changes && renameTop.result.changes[URI], 'top-level rename edit');
    assert(renameTop.result.changes[URI].length === 2, `top-level rename edits count ${renameTop.result.changes[URI].length}`);

    // rename blueprint updates declaration, type annotation, and constructor
    const widgetUse = posOf(DOC3, '(Widget 1)', 1);
    const renameBp = await request('textDocument/rename', {
      textDocument: { uri: URI3 },
      position: widgetUse,
      newName: 'Gadget',
    });
    assert(renameBp.result && renameBp.result.changes && renameBp.result.changes[URI3], 'blueprint rename edit');
    assert(renameBp.result.changes[URI3].length >= 3, `blueprint rename edits count ${renameBp.result.changes[URI3].length}`);
    assert(renameBp.result.changes[URI3].every((e) => e.newText === 'Gadget'), 'blueprint rename newText');
    const hoverBpRenamed = await request('textDocument/hover', { textDocument: { uri: URI3 }, position: widgetUse });
    const gadgetHover = hoverBpRenamed.result && hoverBpRenamed.result.contents.value;
    assert(gadgetHover && gadgetHover.includes('Gadget') && gadgetHover.includes('blueprint'), `blueprint internal doc updated: ${gadgetHover}`);

    // prepareRename rejects builtin
    const prepBuiltin = await request('textDocument/prepareRename', {
      textDocument: { uri: URI },
      position: printlnPos,
    });
    assert(prepBuiltin.result === null || prepBuiltin.error, 'builtin prepareRename rejected');

    await request('shutdown', null);
    notify('exit', null);
  }

  return run()
    .then(() => {
      console.log('LSP smoke test passed');
    })
    .catch((err) => {
      console.error(`LSP smoke test failed: ${err.message}`);
      if (stderr) console.error(`server stderr:\n${stderr}`);
      process.exitCode = 1;
    })
    .finally(() => {
      try { child.kill(); } catch (_) {}
    });
}

main();
