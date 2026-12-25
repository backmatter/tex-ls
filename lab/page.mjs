// Runs the language worker of Citet, as it is built there, on a module made
// from browser/, and sends it what the editor sends while someone writes.
//
//     node lab/page.mjs WORKER.js FOLDER_WITH_MODULE PROJECT
import { readFile, readdir } from "node:fs/promises";
import { join, relative, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [worker, module, project] = process.argv.slice(2).map((path) => resolve(path));
const waiting = new Map();
let failed;
globalThis.location = { href: pathToFileURL(worker).href };
globalThis.__texLsAssets = {
  bindings: pathToFileURL(join(module, "tex-ls.js")).href,
  wasm: pathToFileURL(join(module, "tex-ls_bg.wasm")).href,
};
globalThis.fetch = async (url) =>
  new Response(await readFile(new URL(url.url ?? url)), { headers: { "content-type": "application/wasm" } });
globalThis.postMessage = (message) => {
  if (message.type === "error" && message.id === undefined) failed = message.message;
  if ("id" in message) {
    waiting.get(message.id)?.(message);
    waiting.delete(message.id);
  }
};
await import(pathToFileURL(worker).href);

let revision = 0;
let number = 0;
const send = (message) => globalThis.onmessage({ data: message });
const change = (message) => send({ ...message, projectRevision: ++revision });
const wait = (message) =>
  new Promise((done, stop) => {
    if (failed) stop(new Error(failed));
    waiting.set(++number, done);
    send({ ...message, id: number });
  });

const files = (await readdir(project, { recursive: true, withFileTypes: true }))
  .filter((file) => file.isFile())
  .map((file) => relative(project, join(file.parentPath, file.name)));
const texts = new Map();
for (const path of files.filter((path) => /\.(tex|bib|sty|cls)$/.test(path)))
  texts.set(path, (await readFile(join(project, path), "utf8")).replaceAll("\r\n", "\n"));

const start = performance.now();
send({ type: "initialize", projectRevision: 0 });
change({ type: "files", paths: files });
for (const path of files.filter((path) => !texts.has(path))) change({ type: "asset", path });
for (const [path, text] of texts) change({ type: "open", path, text, version: 0 });
const ready = await wait({ type: "ready" });
const times = { open: performance.now() - start };

const main = [...texts].filter(([, text]) => text.includes("\\begin{document}")).sort((a, b) => b[1].length - a[1].length)[0][0];
let lines = texts.get(main).split("\n");
let version = 0;
const ask = async (query, line, column, more = {}) => {
  const answer = await wait({ type: "query", projectRevision: revision, query, path: main, version, line, column, ...more });
  if (answer.type === "error") throw new Error(`${query} ${more.language?.method ?? ""}: ${answer.message}`);
  return answer;
};
const time = async (name, count, work) => {
  const all = [];
  let last;
  for (let round = 0; round < count; round++) {
    last = await work(round);
    all.push(last.engineMs);
  }
  times[name] = all.sort((a, b) => a - b)[count >> 1];
  return last.result;
};
const seen = {};
const at = Math.max(1, lines.findIndex((line) => line.includes("\\begin{document}")) + 2);
// Types a line, and asks for completions after each letter.
const typed = "\\ref{sec";
change({ type: "patch", path: main, version: ++version, patches: [{ from: lines.slice(0, at - 1).join("\n").length, to: lines.slice(0, at - 1).join("\n").length, insert: "\n" }] });
let offset = lines.slice(0, at - 1).join("\n").length + 1;
let column = 1;
seen.completions = (
  await time("type and complete", typed.length, async () => {
    const letter = typed[column - 1];
    change({ type: "patch", path: main, version: ++version, patches: [{ from: offset, to: offset, insert: letter }] });
    offset++;
    column++;
    return ask("completion", at, column);
  })
).items.length;
change({ type: "patch", path: main, version: ++version, patches: [{ from: offset, to: offset, insert: "}" }] });
const language = (method, params = {}) => ({ language: { method, params, format: {} } });
seen.diagnostics = (await time("diagnostics", 5, () => ask("diagnostics", 1, 1))).length;
seen.colors = (await time("colors", 5, () => ask("language", 1, 1, language("textDocument/semanticTokens/full")))).data.length / 5;
seen.outline = (await time("outline", 5, () => ask("language", 1, 1, language("textDocument/documentSymbol")))).length;
seen.symbols = (await time("symbols", 5, () => ask("language", 1, 1, language("workspace/symbol", { query: "a" })))).length;
seen.folds = (await time("folds", 5, () => ask("language", 1, 1, language("textDocument/foldingRange")))).length;
seen.links = (await time("links", 5, () => ask("language", 1, 1, language("textDocument/documentLink")))).length;
const whole = { options: { tabSize: 2, insertSpaces: true } };
try {
  seen.edits = (await time("format", 3, () => ask("language", 1, 1, language("textDocument/formatting", whole)))).length;
} catch (error) {
  seen.edits = error.message;
}
const label = lines.findIndex((line) => /\\label\{[^}]+\}/.test(line));
if (label >= 0) {
  const place = [label + 2, lines[label].indexOf("\\label{") + 9];
  seen.hover = (await time("hover", 5, () => ask("hover", ...place)))?.contents.length;
  seen.references = (await time("references", 5, () => ask("references", ...place))).length;
  seen.definition = (await time("definition", 5, () => ask("definition", ...place))).length;
  await ask("language", ...place, language("textDocument/prepareRename"));
  const renamed = await ask("language", ...place, language("textDocument/rename", { newName: "new-name" }));
  seen.renamed = Object.values(renamed.result?.changes ?? {}).flat().length || renamed.result?.documentChanges?.length;
  for (const method of ["documentHighlight", "signatureHelp", "linkedEditingRange"]) await ask("language", ...place, language(`textDocument/${method}`));
  const position = { line: place[0] - 1, character: place[1] - 1 };
  await ask("language", ...place, language("textDocument/selectionRange", { positions: [position] }));
  await ask("language", ...place, language("textDocument/codeAction", { range: { start: position, end: position }, context: { diagnostics: [] } }));
}
if (failed) throw new Error(failed);
console.log(`${texts.size} files, ${main}`);
console.log(Object.entries(times).map(([name, value]) => `${name} ${value.toFixed(2)} ms`).join("  "));
console.log(JSON.stringify(seen), `${(ready.metrics.engineMemoryBytes / 1e6).toFixed(0)} MB`);
process.exit(0);
