# Use in a web page

`browser/` is the language server as a WebAssembly module, about 0.9 MB compressed.
It has everything that the native server has and no disk: the page says which files
there are and gives it the texts.

## Download

The release [`browser`](https://github.com/backmatter/tex-ls/releases/tag/browser) has the
module of each commit on main as `tex-ls-browser-<commit>.tar.gz`, for `--target web`.
`build.json` in it names the commit. A file there is never replaced, so its checksum can
be pinned.

## Build

```sh
cargo install --locked wasm-bindgen-cli --version 0.2.132
cargo build -p tex-ls-browser --profile browser --locked --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir page target/wasm32-unknown-unknown/browser/tex_ls_browser.wasm
```

The version of wasm-bindgen is the one in `Cargo.lock`.

## Use

```js
import init, { LanguageSession } from "./page/tex_ls_browser.js";

await init();
const session = new LanguageSession();
const ask = (method, params) => JSON.parse(session.dispatch(method, JSON.stringify(params)));

ask("initialize", { capabilities: {}, rootUri: "file:///paper" });
ask("textDocument/didOpen", {
  textDocument: { uri: "file:///paper/main.tex", languageId: "latex", version: 1, text },
});
const { items } = ask("textDocument/diagnostic", { textDocument: { uri: "file:///paper/main.tex" } });
```

`dispatch` takes the methods and parameters of the
[language server protocol](https://microsoft.github.io/language-server-protocol/)
as JSON and returns the result. A notification gives `null`. An error is thrown as
its text. Call `free()` when the session is no longer needed.

Every call is finished when it returns, and most take less than a millisecond. Run it
in a worker all the same, because opening a large project takes longer. There is
nothing to cancel, and an answer is about the texts as they were at the call.

Addresses are `file:` URIs with paths of your choice. The session sends no messages of
its own, so ask for `textDocument/diagnostic` or `workspace/diagnostic` after an edit.
A change in one file can change the findings in others.

## Files that are not open

Name the files of the project, so that images can be completed and a missing file can
be reported:

```js
ask("tex-ls/applyExternalInputs", {
  inputs: {
    kind: "files",
    backing: [["/paper/chapter.tex", "\\section{One}"]],
    locations: [["/paper/plot.pdf", { kind: { state: "present", value: "file" } }]],
  },
});
```

`backing` has the texts of files that are not open. A file that is open keeps the text
of the editor. `locations` says that a file or folder is `present` or `absent`. A
document that loads a file whose text is not there gets no reports about names,
because they may be in it.

`tex-ls/discoveryNeeds` returns the files that documents load and that nobody has
named yet: `{ "files": ["file:///paper/appendix.tex"] }`.

## What a name refers to

A hover is Markdown. A page that draws its own cards asks `tex-ls/about` with a
position, or with the name of a label:

```js
ask("tex-ls/about", { textDocument: { uri }, position: { line: 8, character: 12 } });
ask("tex-ls/about", { textDocument: { uri }, label: "fig:loss" });
```

```json
{
  "kind": "figure",
  "name": "fig:loss",
  "range": { "start": { "line": 8, "character": 9 }, "end": { "line": 8, "character": 17 } },
  "location": { "uri": "file:///paper/results.tex", "range": {} },
  "word": "Figure",
  "title": "The loss of $f_\\R$ over time",
  "macros": { "\\R": "\\mathbb{R}" },
  "pictures": [{ "uri": "file:///paper/figures/loss.pdf", "page": 1 }]
}
```

`kind` is `figure`, `table`, `section`, `equation`, `theorem`, `listing`, `algorithm`,
`item`, `slide`, `entry`, `term`, `file`, `picture` or `label`. What is not known is
left out, and `null` says that there is nothing. `title` and `text` are words without
commands, with formulas between dollars, and `macros` are the commands of the
project in them. `source` is the formula of an equation, or the first lines of a
file or a program. An entry has `authors`, `year` and `venue`. A `table` has its first rows:
`{ "header": [], "body": [[{ "text": "Ours", "columns": 1, "align": "left" }]], "rows": 83, "columns": 4 }`.
Nothing of a picture is read, only where it is.

## The outline of a document

`textDocument/documentSymbol` is about one file. `tex-ls/outline` has the titles of the
whole document around a file, in reading order: those of a chapter in a file of its own
stand where it is loaded.

```js
ask("tex-ls/outline", { textDocument: { uri } });
```

```json
[
  { "kind": "section", "level": 1, "word": "Chapter", "title": "Results", "location": { "uri": "file:///paper/main.tex", "range": {} } },
  { "kind": "section", "level": 2, "word": "Section", "title": "On $\\R$", "macros": { "\\R": "\\mathbb{R}" }, "location": { "uri": "file:///paper/results.tex", "range": {} } }
]
```

`level` is 0 for a part, 1 for a chapter, 2 for a section and so on to 6. The slides of a
talk have the kind `slide` and the level 7. Titles are as in `tex-ls/about`, and empty
where a slide has none.

## What TeX wrote

With the `.aux` and `.log` files of the last run, the numbers of labels are shown, and
the errors of TeX at their lines. Those of BibTeX and Biber come from the `.blg` file,
and `main.diagnostics.json` of texe takes the place of the log:

```js
ask("tex-ls/applyExternalInputs", {
  inputs: {
    kind: "compiler",
    artifacts: [["/paper/main.log", { state: "present", value: { text: log } }]],
  },
});
```

An artifact without a text is forgotten.

## Settings

```js
ask("tex-ls/updateSettings", {
  settings: {
    format: { wrap: "sentence" },
    lint: { ignore: ["times-variable"] },
    outline: { labels: false },
    inlayHints: { pages: true },
  },
});
```

These are the tables of [`tex-ls.toml`](../reference/configuration.md), and `outline`
and `inlayHints` of the [editor settings](../guide/editor-setup.md#settings). A call
replaces all of them, and what is absent has its default. The answer is
`{ "applied": true, "mistakes": [] }`. If something is wrong, nothing is applied and
`mistakes` says what.

## Packages

A page has no TeX installation. The module knows the names of everything in TeX Live,
and the commands, environments and options of about 900 packages and classes. A `.sty`
or `.cls` file of the project is read like any other file.
