---
name: latex
description: Find, check, repair, rename and format in LaTeX projects. Use when working on .tex or .bib files, before searching them with grep.
---

`tex-ls` reads the whole project in milliseconds and follows `\input`,
bibliographies, `xr` and macros that wrap `\label` or `\ref`. Text search does
not. It needs no configuration. With a TeX installation it also knows which
packages, commands and options there are.

| To | Run |
|---|---|
| see everything that is broken | `tex-ls check` |
| see remarks about style as well | `tex-ls check --all` |
| make the repairs that are certain | `tex-ls check --fix` |
| learn what a rule is about | `tex-ls explain dollar-display-math` |
| see how a file is built | `tex-ls outline main.tex` |
| find a section, label, key or macro by part of its name | `tex-ls symbols intro` |
| find where a name is defined | `tex-ls def sec:intro` |
| find every use | `tex-ls refs '\norm'` |
| rename everywhere | `tex-ls rename old new --write` |
| indent and line up tables | `tex-ls format main.tex` |

- Results are `path:line:column: kind: text`. `--json` gives the same facts.
- Exit status 1 means that problems, or no match, were found. 2 means that the
  command was wrong.
- `rename` without `--write` shows the edits. It refuses a name that is taken.
- Run `check` after editing. An edit in one file can break another one.
- After `file ... was not found`, names in that document are not checked until
  the file exists.
- `check` shows errors and warnings: something is wrong. `--all` adds better ways
  and taste. Do not change these unless you were asked to.
- `format` changes only blanks. In a project that is not formatted yet it
  touches many lines, so ask first. `format --diff main.tex` shows the changes,
  and `format --check` lists the files.
- A file that the settings leave out is only reported or formatted if you name it.
- `% tex-ls skip RULE: reason` above a line keeps one report quiet.
