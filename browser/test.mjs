// Asks the module for a web page what an editor asks.
//
//     cargo build -p tex-ls-browser --profile browser --target wasm32-unknown-unknown
//     wasm-bindgen --target nodejs --out-dir target/page target/wasm32-unknown-unknown/browser/tex_ls_browser.wasm
//     node browser/test.mjs target/page
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { resolve } from "node:path";

const { LanguageSession } = createRequire(import.meta.url)(resolve(process.argv[2], "tex_ls_browser.js"));
const session = new LanguageSession();
const ask = (method, params) => JSON.parse(session.dispatch(method, JSON.stringify(params)));
const uri = "file:///paper/main.tex";
const text = "\\documentclass{article}\n\\begin{document}\n\\section{One}\\label{one}\n\\begin{itemize}\n\\item a\n\\end{itemize}\nSee \\ref{on\n\\end{document}\n";

ask("initialize", { capabilities: {}, rootUri: "file:///paper" });
ask("initialized", {});
ask("textDocument/didOpen", { textDocument: { uri, languageId: "latex", version: 1, text } });
const document = { textDocument: { uri } };
const results = [
  ask("textDocument/completion", { ...document, position: { line: 6, character: 11 } }),
  ask("textDocument/documentSymbol", document),
  ask("textDocument/didChange", { textDocument: { uri, version: 2 }, contentChanges: [{ text: text.replace("\\ref{on", "\\ref{one}") }] }),
  ask("textDocument/formatting", { ...document, options: { tabSize: 2, insertSpaces: true } }),
  ask("textDocument/hover", { ...document, position: { line: 0, character: 3 } }),
  ask("tex-ls/about", { ...document, position: { line: 6, character: 10 } }),
  ask("tex-ls/outline", document),
].map((answer) => JSON.stringify(answer));
assert.match(results[0], /"label":"one"/);
assert.match(results[1], /"name":"[^"]*One"/);
assert.match(results[3], /"newText":"\\n  "/);
assert.match(results[4], /documentclass/);
assert.match(results[5], /"kind":"section".*"title":"One"/);
assert.match(results[6], /"level":2.*"title":"One"/);
assert.throws(() => session.dispatch("textDocument/hover", "{"));
console.log("ok");
