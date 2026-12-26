# Finding mistakes

```sh
tex-ls check              # the project in this folder
tex-ls check chapters     # only what is in these files or folders
tex-ls check --all        # also remarks and hints about style
tex-ls check - < part.tex # standard input; --stdin-filepath says which file it is
```

`check` always reads the whole project, because a label or a command can be
defined in any file. An error or a warning means that something is wrong, and
`check` ends with status 1. Remarks (`information`) and hints are about better
ways and taste. An editor shows them in open files, and `check` with `--all`.

`tex-ls explain` lists all rules, and `tex-ls explain RULE` is about one. The
reference shows each with an example: [LaTeX](../reference/linter-rules.md),
[bibliographies](../reference/bib-linter-rules.md).

The project is the folder with the `tex-ls.toml` or the main file. In a folder
without one, such as `chapters`, it is the closest folder above it whose main file
loads something from there. `--root` names another one.

## When it stays quiet

A wrong report costs more trust than a missing one, so tex-ls only reports what it
can be sure of.

- `undefined-reference` and `undefined-citation` need a complete document. If a file is
  missing, that is reported instead, and the names are not. A missing bibliography
  only affects citations. If none of them is there, the `.bbl` file next to the
  document takes their place.
- A file that a document only prints, with `\verbatiminput` or `\lstinputlisting`,
  is not checked.
- A name that is built while TeX runs cannot be judged. Commands of your own that
  put a fixed text in front of a label are understood:
  `\newcommand{\figref}[1]{Figure~\ref{fig:#1}}`. For others there is
  [`[commands]`](../reference/configuration.md#commands).
- `undefined-command` looks at everything that the class and the packages load. If
  one of them cannot be read, it reports nothing. Without a TeX installation, that
  is so if the names of a package are not in the list that tex-ls brings along.
- `package-not-found`, `class-not-found` and `file-not-found` know the files of the project, those of the
  TeX installation, and the names of everything in TeX Live.
- Braces and environments are not counted in packages, or where the branches of a
  condition nest differently. A macro that stands for `\begin{equation}` or for its
  end counts as what it stands for.

- What only works in a formula, in a table or in a list is reported where it is
  certain what TeX is doing. Behind a command of your own that may start a formula or
  change the meaning of characters, tex-ls says nothing until the paragraph, the
  environment or the file ends.

## Repairs

`tex-ls check --fix` makes the repairs that are certain: they leave the printed
document as it is, or make it what was certainly meant. `--unsafe-fixes` adds
those that change what is printed, such as a space that no longer allows a line
to end. In an editor, each is a quick fix, and *Fix all* makes the certain ones.

## Comments

A comment turns a rule off for a part of the file:

```tex
% tex-ls skip deprecated-command: this is how the template does it
{\bf Title}
```

| For | Comment |
| --- | --- |
| what follows, or the line it is behind | `% tex-ls skip RULE` |
| a part of the file | `% tex-ls off RULE` … `% tex-ls on RULE` |
| the whole file | `% tex-ls skip-file RULE` |

There can be several rules, with blanks or commas between them. Without a rule,
they are for all of them and for the
[formatter](formatting.md#turning-it-off). `% tex-ls-lint` is only for rules, and
`% tex-ls-format` only for the formatter. Behind a colon there is room for a
reason. In a bibliography, use `@comment{tex-ls skip RULE}`.

`inert-suppression` reports a comment that does nothing, for example because its
rule finds nothing there any more. Open braces, environments, conditions and entries
are always reported, because everything behind them is in doubt.

Some rules had other names in earlier versions, such as `undefined-ref` for
`undefined-reference`. Comments and settings may keep them. `tex-ls explain` says
what the name is now.

To choose rules for a project, see
[the configuration](../reference/configuration.md#lint). `--select RULE,..` and
`--ignore RULE,..` do so for one run.

## For programs

`--output` chooses the form, and `--json` is short for one of them.

| Form | What it is |
| --- | --- |
| `full` | with the line of the source, as in a terminal |
| `concise` | `path:line:column: severity: message [rule]`, as everywhere else |
| `json` | one list with everything, including repairs |
| `github` | annotations for the lines of a pull request |

```json
[
  {
    "path": "paper.tex",
    "line": 4, "column": 5, "endLine": 4, "endColumn": 8,
    "severity": "information",
    "code": "ellipsis",
    "message": "`...` has the wrong spacing; use `\\dots`",
    "fix": {
      "title": "Replace with \\dots{}",
      "safe": true,
      "edits": [{ "path": "paper.tex", "line": 4, "column": 5, "endLine": 4, "endColumn": 8, "newText": "\\dots{}" }]
    }
  }
]
```

Lines and columns count from one, and columns are bytes. `fix` is absent if there
is no repair, and `help` if there is nothing to add: it says what to do. `code` and
`message` are those of Shipout and texe where they find the same mistake. `related` is another place that the message is about. The status is
0 if nothing is shown, 1 if something is, and 2 if the command was wrong.
