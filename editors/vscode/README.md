# tex-ls for VS Code

Write LaTeX and BibTeX with autocomplete, a linter that suggests repairs, and a
formatter. tex-ls reads your whole project, so labels, citations and your own
commands work across all files.

![Typing a citation, a reference and a wrong label that gets a quick fix, then lining up a table](https://raw.githubusercontent.com/backmatter/tex-ls/main/editors/vscode/images/demo.gif)

- **Nothing to set up.** Install it and open a `.tex` or `.bib` file. The language
  server is included, and you do not need a TeX installation.
- **Fast.** A project of 1,000 files opens in a few hundredths of a second, and
  most answers take well under a millisecond
  ([how it was measured](https://github.com/backmatter/tex-ls/blob/main/docs/development/performance.md)).
- **Quiet when unsure.** It reports a mistake only if it can be sure of it.
- **Careful with your text.** The formatter changes only blanks and line ends,
  never what is printed.

tex-ls does not create or show PDFs. Use it next to the tools that do.

## What you get

### Suggestions that know the place

After `\cite{` you see the entries of your bibliography, after `\ref{` your labels,
and after `\usepackage{` the packages. Commands of your own count too: if `\figref`
wraps `\ref`, it is offered your figures. Choosing a command from a package that is
not loaded yet adds the `\usepackage`. If its argument is something to choose from,
the next list opens by itself.

### Less to type

`\[`, `$` and `\left(` get their other half. **Enter** in a list starts the next
`\item`, and **Enter** again ends the list. **Enter** behind a `\begin{...}` that has
no `\end` yet adds it. `\begin{figure}` and `\begin{table}` come with places for the
picture, the caption and the label. Change the name in `\begin`, and `\end` follows.

### Mistakes, with a fix

Undefined references and citations, misspelled commands, environments without an
end, missing files, and more. Click the light bulb to repair one, or run
**tex-ls: Fix All Safe Issues** for the whole file.

![A misspelled label is underlined, and the quick fix offers the right one](https://raw.githubusercontent.com/backmatter/tex-ls/main/editors/vscode/images/quick-fix.png)

### Find and rename across files

**Go to Definition**, **Find All References** and **Rename Symbol** work for labels,
citations, commands and environments, in every file of the document.

![All uses of an equation's label, in three files](https://raw.githubusercontent.com/backmatter/tex-ls/main/editors/vscode/images/references.png)

### Formatting

**Format Document** indents, lines up tables and tidies blanks in LaTeX and BibTeX
files. To do it whenever you save, add this to your settings:

```json
"[latex]": { "editor.formatOnSave": true },
"[bibtex]": { "editor.formatOnSave": true }
```

### And also

- Hover shows what a command or a package is.
- The **Outline** shows sections, figures, tables, theorems and labels.
- Code in `lstlisting`, `minted` and similar environments has the colors of its
  language, for about 25 languages.
- After a run of TeX, its errors and warnings appear at their lines.
- **Show in PDF Viewer** opens your viewer at the line you are in
  ([how to set it up](https://github.com/backmatter/tex-ls/blob/main/docs/guide/vscode.md#show-a-line-in-your-pdf-viewer)).

## Get started

1. Click **Install**.
2. Open the folder of your document, then a `.tex` or `.bib` file.

If VS Code asks whether you trust the folder, allow it if it is your own project
or comes from someone you trust. tex-ls starts automatically.

It runs on Linux, macOS and Windows, on Intel/AMD and ARM64, and over Remote SSH, WSL
and development containers. It does not run in the browser version of VS Code.

## Useful commands

Open the **Command Palette** from the **View** menu and type `tex-ls`.

| Command | When to use it |
| --- | --- |
| Fix All Safe Issues | Apply the fixes tex-ls considers safe to the current file. You can undo them together. |
| Show in PDF Viewer | Jump from the source to the same place in the PDF. |
| Restart Language Server | Restart tex-ls if suggestions or error messages stop updating. |
| Show Language Server Output | Open the logs when you need help with a problem. |
| Inspect Project | See which files tex-ls thinks belong to your document. This technical report can help diagnose missing references. |

## Settings

The defaults are enough to get started. For preferences, open **Settings** and
search for `tex-ls`. A `tex-ls.toml` in your project shares formatting and checking
rules with coauthors; see the
[configuration reference](https://github.com/backmatter/tex-ls/blob/main/docs/reference/configuration.md).

If you see duplicate suggestions or error messages, another LaTeX extension may
be providing the same features. Disable its overlapping features, or disable
that extension for this workspace. If your build extension already reports compiler
errors, set `tex-ls.diagnostics.compiler` to `false`; source linting and label
numbers remain available.

For a project-local or pinned toolchain, set `tex-ls.texmf.roots` in workspace
settings and enable `tex-ls.texmf.explicitOnly`. Relative roots use the workspace
folder; automatic refresh picks up installed or removed packages. These TEXMF
settings can be overridden per workspace folder, including in remote workspaces.
A `[build]`-only `tex-ls.toml` does not override editor formatting widths.

### Typing

The help with lists and environments when you press **Enter** can be turned off, and
so can changing `\begin` and `\end` together:

```json
"[latex]": { "editor.formatOnType": false, "editor.linkedEditing": false }
```

### Colors

tex-ls distinguishes commands, references, resource paths, math structure,
comments, literal content, and ordinary text. Your theme chooses their colors.
Enable semantic highlighting if your theme disables it:

```json
"editor.semanticHighlighting.enabled": true
```

Themes can customize `texText`, `texLiteral`, `texPath`, and `texMath` with
`editor.semanticTokenColorCustomizations`. The extension supplies font defaults
for `texBold`, `texItalic`, and `declaration`. Use language-qualified selectors,
such as `texText:latex` or `*.texBold:latex`, to override them.

## Help

If something is not working, [report the problem](https://github.com/backmatter/tex-ls/issues).
Include your operating system, what you expected, and what happened.
A short example that shows the problem helps.

For offline installation, remote computers, and other setup options, see the
[additional setup guide](https://github.com/backmatter/tex-ls/blob/main/docs/guide/vscode.md).

tex-ls is free and [open source](https://github.com/backmatter/tex-ls). If it helps
you, a [rating](https://marketplace.visualstudio.com/items?itemName=backmatter.tex-ls&ssr=false#review-details)
helps others to find it.
