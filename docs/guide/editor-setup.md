# Editor setup

## VS Code

Open **Extensions**, search for **tex-ls** by **Backmatter**, and click
**Install**. Open the folder of your document and allow workspace trust for your
own projects. The extension brings the language server with it. See the
[extension guide](../../editors/vscode/README.md).

## Neovim

Install tex-ls with [Homebrew, an installer, or a download](../../README.md#install).
To install it with Mason, add the Backmatter registry:

```lua
require("mason").setup({
  registries = {
    "github:backmatter/mason-registry",
    "github:mason-org/mason-registry",
  },
})
```

Run `:MasonInstall tex-ls`. Mason adds its programs to Neovim's PATH.

With Neovim 0.11 or later:

```lua
vim.lsp.config["tex-ls"] = {
  cmd = { "tex-ls", "lsp" },
  filetypes = { "tex", "latex", "plaintex", "bib" },
  root_markers = { "tex-ls.toml", ".git" },
}
vim.lsp.enable("tex-ls")
```

## Other editors

Configure a language server for LaTeX and BibTeX that runs `tex-ls lsp` over
standard input and output. Open the folder of the project. A file that you open on
its own brings the files next to it and above it, and the document that it names
in `% !TeX root = ../main.tex`.

If the editor does not report files that change on disk, tex-ls looks for them
itself. A package that you install while it runs is noticed as well.

## What it does

- **Completion** knows what its place expects: commands, environments, labels,
  citations, packages and classes, their options, files, colors, glossary terms,
  the types, fields and strings of a bibliography, and the words behind `% !TeX` and
  `% tex-ls`. A file is found by a part of its name, in subfolders as well. A command of a package that
  is not loaded adds the `\usepackage`. An environment brings its `\end`.
- **Hover, signature help and definitions** cover your own commands and those of
  the installed packages, which are read as they are. The comment above a
  definition is shown with it. Colors and TikZ styles lead to their definition, and
  references find where they are used. A package shows what it says about itself and a
  link to its documentation. A reference shows the caption, the first rows, the formula
  or the first lines of what it refers to, and a citation its source.
- **References, highlights and rename** follow a name through all files of its
  documents, through `xr`, `subfiles`, and commands of your own that wrap `\label`
  or `\ref`. A rename refuses a name that is taken, and one that LaTeX or a package
  defines and the project only changes.
- **Outline and symbol search** show sections, floats, theorems, labels, commands
  and environments.
- **[Mistakes](linting.md)** in all files of the project, with quick fixes. *Ignore*
  adds a comment that turns the rule off, here or in the whole file.
- **[Formatting](formatting.md)** of a file or a selection, and of an environment
  when you type the `}` of its `\end`.
- **Files that are renamed** keep working: the commands that load them change.
- **Links** lead to loaded files, packages, themes, TikZ libraries, bibliography
  styles, images and URLs.
- Folding, growing selections, color pickers, names of `\begin` and `\end` that
  change together, one more column for a table, other environments with the same
  arguments, and the numbers of labels from the last run of TeX.

All of this also works in `.dtx` files, in packages and in classes.

## Settings

The project's own settings are in
[`tex-ls.toml`](../reference/configuration.md). An editor can send others as
`initializationOptions` or with `workspace/didChangeConfiguration`, bare or below
the key `tex-ls`. They can change while it runs, and each folder of a window can
have its own. These are the defaults:

```json
{
  "lineWidth": null,
  "indentWidth": null,
  "texmf": { "enabled": true, "roots": [], "useKpsewhich": true, "explicitOnly": false },
  "diagnostics": { "compiler": true },
  "outline": {
    "sections": true, "frames": true, "floats": true, "theorems": true,
    "labels": true, "macros": true, "environments": true,
    "labelledEquations": true, "unlabelledEquations": false, "items": false,
    "environmentNames": {}
  },
  "inlayHints": {
    "definitions": true, "references": true, "sourceContext": false,
    "pages": false, "names": false, "maxLength": 32
  },
  "forwardSearch": { "executable": null, "args": [], "ipcDir": null }
}
```

`lineWidth` and `indentWidth` are for projects whose `tex-ls.toml` does not say
anything about them. The tab size of an editor that
indents with spaces goes before `indentWidth`. The formatter never writes tabs.

`environmentNames` gives environments of your own a place in the outline:
`{ "exercise": "Exercise" }`. `sourceContext` shows what a label is about when
there is no number for it yet.

### The TeX installation

tex-ls asks `kpsewhich` where TeX keeps its files and reads the packages that a
document loads. It keeps the answer in the user's cache folder. Without a TeX
installation, it knows the names of everything in TeX Live, and what about 900
common packages and classes define. The same goes for MiKTeX, which has no such
lists of files: name its folder in `roots` to have the installed files read.

- `roots` are more folders with packages. They go first. A relative path starts at
  the folder of the project. A tree inside of a folder is only for that folder.
- `useKpsewhich: false` looks in the usual places and does not start a program.
- `explicitOnly: true` looks only in `roots`. That is for projects with a TeX of
  their own.
- `enabled: false` looks nowhere.

### Messages of TeX

After a run of TeX, its errors and warnings appear at their lines, until the lines
change. Those of BibTeX and Biber are at their entries. If
[texe](https://github.com/backmatter/texe) has built the document, its diagnostics
are read instead of the log: they are at the exact place, lead to related ones, and
some have a quick fix. What tex-ls reports itself is not shown again. Set
`diagnostics.compiler` to `false` if another extension shows them. See
[`[build]`](../reference/configuration.md#build) if TeX writes to a folder of its
own.

## Between source and PDF

Let TeX write SyncTeX data, for example with `latexmk -pdf -synctex=1`.

### From the source to the PDF

Name your viewer in the settings:

```json
{ "forwardSearch": { "executable": "zathura", "args": ["--synctex-forward", "%l:1:%f", "%p"] } }
```

`%f` is the source file, `%p` the PDF, `%l` the line, and `%%` a percent sign. An
argument between double quotes is passed on without them and without any
replacement.

| Viewer | Program | Arguments |
| --- | --- | --- |
| zathura | `zathura` | `["--synctex-forward", "%l:1:%f", "%p"]` |
| Okular | `okular` | `["--unique", "file:%p#src:%l%f"]` |
| SumatraPDF | `SumatraPDF` | `["-reuse-instance", "%p", "-forward-search", "%f", "%l"]` |
| Skim | `displayline` | `["%l", "%p", "%f"]` |
| Evince | `evince-synctex` | `["-f", "%l", "%p", "\"code -g %f:%l\""]` |
| qpdfview | `qpdfview` | `["--unique", "%p#src:%f:%l:1"]` |

Then bind a key to `workspace/executeCommand` with the command
`tex-ls.forwardSearch` and the argument
`{"uri": "file:///path/main.tex", "position": {"line": 2, "character": 0}}`. In
Neovim:

```lua
vim.keymap.set("n", "<leader>v", function()
  local client = vim.lsp.get_clients({ name = "tex-ls", bufnr = 0 })[1]
  local position = vim.lsp.util.make_position_params(0, client.offset_encoding)
  client:exec_cmd({
    title = "Show in PDF",
    command = "tex-ls.forwardSearch",
    arguments = { { uri = position.textDocument.uri, position = position.position } },
  })
end)
```

The answer has an `outcome`: `launched`, `unconfigured`, `missingPdf`,
`ambiguousRoot` with `candidates` (set `root` in `[build]`), `unsupportedSource` or
`launchFailed` with a `message`.

### From the PDF to the source

Let the viewer run this, with its own placeholders for the file and the line:

```sh
tex-ls inverse-search --input FILE --line1 LINE
```

For zathura:

```sh
zathura --synctex-editor-command "tex-ls inverse-search --input %{input} --line1 %{line}"
```

`--line0` is for viewers that count from zero. The project has to be open in an
editor that supports `window/showDocument`. Viewer and server meet in a folder that
only you can read: `forwardSearch.ipcDir`, `TEX_LS_IPC_DIR`, or the one of your
system. `--ipc-dir` names it for the command.

## Colors

Colors come as semantic tokens. Commands, names, settings and comments have the
types that every theme knows. An editor can ask for more precise ones:

| Type | What it is |
| --- | --- |
| `texText` | ordinary text and what is printed in a formula |
| `texLiteral` | what TeX reads as it is |
| `texPath` | files and URLs |
| `texMath` | what makes up a formula or a table, such as `$`, `^` and `&` |

`texBold` and `texItalic` say how text is printed, and `declaration` marks where a
name is defined.

Code in `lstlisting`, `minted` and their relatives has the colors of its language,
for about 25 languages. An editor that colors C, C++, JavaScript, TypeScript, JSON,
CSS and HTML itself says so with `experimental.texEmbeddedHighlighting`, and
tex-ls leaves those to it.

## While you type

With formatting while typing (`textDocument/onTypeFormatting`), a new line in a list
starts the next `\item`, one behind an `\item` without a text ends the list, and one
behind a `\begin{...}` without its other half adds the `\end`. An `\end{...}` goes below
its `\begin`.

In an editor with snippets, choosing `figure` or `table` behind `\begin{` also writes
the caption, the label, and the picture or the `tabular`, each with a place to fill in.

An editor that knows the command `editor.action.triggerSuggest`, as VS Code does, can
say so with `experimental.texSuggestArguments`. The completion of `\cite` then ends in
empty braces and opens the list of keys.

## If something is wrong

Run the command `tex-ls.inspectProject` with `[{"uri": "file:///path/main.tex"}]`,
or **tex-ls: Inspect Project** in VS Code. It shows the documents that a file is
part of, the files and packages in them, the settings that apply, and whether a TeX
installation was found. `tex-ls check` in a terminal shows what the server sees.

If a chapter seems to belong to no document, name its main file: with
`% !TeX root = ../main.tex` in its first lines, or with `root` in
[`[build]`](../reference/configuration.md#build).
