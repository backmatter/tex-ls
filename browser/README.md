# tex-ls in a web page

    cargo build -p tex-ls-browser --profile browser --locked --target wasm32-unknown-unknown
    wasm-bindgen target/wasm32-unknown-unknown/browser/tex_ls_browser.wasm \
        --target web --out-dir OUT --out-name tex-ls

`wasm-bindgen` must have the version in `Cargo.lock`.

```js
import init, { LanguageSession } from "./tex-ls.js";
await init();
const session = new LanguageSession();
const ask = (method, params) => JSON.parse(session.dispatch(method, JSON.stringify(params)));
ask("initialize", { rootUri: "file:///project/", capabilities: {} });
ask("textDocument/didOpen", { textDocument: {
  uri: "file:///project/main.tex", languageId: "latex", version: 1, text: "\\section{One}" } });
ask("textDocument/documentSymbol", { textDocument: { uri: "file:///project/main.tex" } });
```

It speaks the language server protocol with these additions:

| Method | Parameters | |
|---|---|---|
| `tex-ls/registerFile` | `uri` | a file that exists and whose text is not known |
| `tex-ls/beginExternalRefresh` | | gives a `token` |
| `tex-ls/applyExternalInputs` | `token`, `inputs` | `locations` that are there or gone, and `backing` texts of files that are not open |
| `tex-ls/updateSettings` | `settings.format` | the `[format]` table, `applied` says whether it was right |

A problem ends in an exception with its text.
