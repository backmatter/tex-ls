# Formatting

The formatter indents, lines up tables, tidies blanks and, if you ask for it,
fills paragraphs. It handles documents (`.tex`, `.ltx`, `.tikz`), packages and
classes (`.sty`, `.cls`, `.def` and their relatives), their documented sources
(`.dtx`), and bibliographies (`.bib`).

```sh
tex-ls format paper.tex      # change a file
tex-ls format .              # change every file of the project
tex-ls format --diff .       # change nothing, show what would change
tex-ls format --check .      # change nothing, list the files that would change
tex-ls format - < paper.tex  # from standard input to standard output
```

`--check` and `--diff` end with status 1 if something would change.
`--stdin-filepath PATH` says which file standard input is, so that its settings
apply and a bibliography is formatted as one.

## Paragraphs

Line ends in a paragraph stay as they are, so the first run changes little. To
fill paragraphs, choose a width or another mode:

```sh
tex-ls format --line-width 80 paper.tex  # lines of up to 80 characters
tex-ls format --wrap sentence paper.tex  # a line for each sentence
```

The [configuration](../reference/configuration.md#format) has the same settings
under `[format]`, and options of the command line take precedence. `tex-ls init`
writes a file with the common ones.

## What it does not touch

Only blanks and line ends change, and only where TeX does not print the
difference. In a bibliography, the types of entries and the names of fields are
also written in small letters. So a command that tex-ls does not know cannot be damaged, and a
second run changes nothing.

- What TeX reads as it is stays: `verbatim`, `lstlisting`, `\verb`, URLs and
  comments. Declare environments of your own that work like them in
  [`[environments]`](../reference/configuration.md#environments).
- Definitions, TikZ pictures and other programs keep their shape. They move as a
  whole.
- In a `.dtx` file, the documentation is formatted behind its `%`. The code of the
  package stays.
- A file with an unbalanced brace or environment is left alone, and so is one
  that is not UTF-8. The command says so and goes on with the others.
- A file that a document prints as it is, with `\verbatiminput` or
  `\lstinputlisting`, is only formatted if you name it.
- Files that `\input` loads under a foreign name, such as `table.txt`, belong to
  the document but are not formatted.
- Files that [`exclude`](../reference/configuration.md#exclude) or `.gitignore`
  leaves out are only formatted if you name them.

Changes of the text itself, such as `$$a$$` to `\[a\]`, are
[repairs](linting.md#repairs): `tex-ls check --fix`.

## Turning it off

```tex
% tex-ls-format skip: lined up by hand
\begin{tabular}{ll}
  a   &   b \\
  ccc &   d \\
\end{tabular}
```

| For | Comment |
| --- | --- |
| what follows | `% tex-ls-format skip` |
| a part of the file | `% tex-ls-format off` … `% tex-ls-format on` |
| the whole file | `% tex-ls-format skip-file` |

Behind a colon there is room for a reason. `% tex-ls skip` and its relatives,
without `-format`, turn off the [rules](linting.md#comments) as well.
