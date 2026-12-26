# Configuration

tex-ls needs no configuration. To change something, put a `tex-ls.toml` next to
your main file or into the folder of the repository. `tex-ls init` writes one that
shows every setting with its default.

```toml
[format]
wrap = "sentence"

[lint]
ignore = ["missing-nonbreaking-space"]
```

A key that is unknown or has a wrong value is reported where it is, in the
terminal and in the editor. Everything else in the file still applies.

## Which file applies

The nearest `tex-ls.toml` in the folder of a file or above it, up to the folder
with `.git`. It is for everything below it, and one further down replaces it.

If a project has none, tex-ls uses your own settings: the file that
`TEX_LS_CONFIG` names, or the first of these that exists.

1. `$XDG_CONFIG_HOME/tex-ls/config.toml`
2. `~/.config/tex-ls/config.toml`
3. `%APPDATA%\tex-ls\config.toml` on Windows, or
   `~/Library/Application Support/tex-ls/config.toml` on macOS

`--config FILE` uses another file, and `--no-config` none. Options such as
`--line-width` and `--select` take precedence for one run.

## Help from the editor

The [schema](../../tex-ls.schema.json) lets editors complete and check the file. An
editor that understands schema comments needs only this first line:

```toml
#:schema https://raw.githubusercontent.com/backmatter/tex-ls/main/tex-ls.schema.json
```

For VS Code with Even Better TOML:

```jsonc
{
  "evenBetterToml.schema.associations": {
    "^(.*/)?tex-ls\\.toml$": "https://raw.githubusercontent.com/backmatter/tex-ls/main/tex-ls.schema.json"
  }
}
```

## Top level

### `exclude`

What does not belong to the project, written as in `.gitignore`. What
`.gitignore` itself leaves out is left out as well, and so are hidden folders.

```toml
exclude = ["build/", "old-*.tex"]
```

A file that is left out still counts if a document loads it: its labels and
commands are known. But nothing in it is reported or formatted, unless you open or
name it. `--exclude PATTERN` adds a pattern for one run, and `--force-exclude`
applies the patterns to files that you name as well.

`extend-exclude` is another list of the same kind.

## `[format]`

### `line-width`

How long a line may be, from 1 to 1000. The default is 80. Setting it also fills
paragraphs to this width, unless [`wrap`](#wrap) says something else.

### `indent-width`

Spaces for each level, from 1 to 1000. The default is 2.

### `item-indent`

Where the lines below an `\item` start.

| Value | Meaning |
| --- | --- |
| `hang` | under the text of the item (default) |
| `indent` | one level further in than the `\item` |
| `none` | under the `\item` |

### `wrap`

What happens to line ends in paragraphs.

| Value | Meaning |
| --- | --- |
| `preserve` | they stay (default without `line-width`) |
| `reflow` | lines are filled (default with `line-width`) |
| `stable` | lines are filled, but line ends that are good enough stay, for small diffs |
| `sentence` | each sentence has a line of its own |
| `semantic` | each sentence starts a line, and the other line ends stay |

A sentence ends at a punctuation mark that does not belong to an abbreviation. See
[`lang`](#lang).

### `math-wrap`

The same for displayed formulas. Alignments such as `align` keep their rows.

| Value | Meaning |
| --- | --- |
| `auto` | `preserve` if `wrap` is `preserve`, otherwise `break` (default) |
| `preserve` | line ends stay |
| `single-line` | one line, however long it is |
| `break` | long formulas continue before a relation or an operator |

### `line-ending`

`auto` follows the first line of the file (default). `lf`, `crlf` and `native`
change all of them.

### `lang`

The language of the text, such as `en`, `de` or `pt-BR`. It decides which
abbreviations do not end a sentence. There are lists for English, German, French,
Spanish and Czech. The default is the language that the document sets with `babel`
or `polyglossia`, otherwise English.

### `no-break-abbreviations`

More abbreviations, by language. Those under `default` are for every language.

```toml
[format.no-break-abbreviations]
default = ["ibid."]
de = ["Abb."]
```

## `[lint]`

[LaTeX](linter-rules.md) and [bibliographies](bib-linter-rules.md) have rules, and
the reference says which are on.

### `select`

Only these rules run, also those that are off by default.

### `extend-select`

These rules run as well.

```toml
[lint]
extend-select = ["unreferenced-label", "unused-entry"]
```

### `ignore`

These rules do not run.

```toml
[lint]
ignore = ["times-variable", "missing-nonbreaking-space"]
```

### `[lint.external]`

An editor also shows what TeX wrote into its log during the last run, or what texe
wrote into its diagnostics. These are the
defaults. An empty list hides the messages.

```toml
[lint.external]
sources = ["compiler"]
severities = ["error", "warning", "information"]
```

## `[build]`

Where TeX leaves its files. tex-ls does not run TeX. It reads the numbers of
labels, the messages in the log or in the diagnostics of texe, and shows the PDF.

| Key | Meaning |
| --- | --- |
| `root` | The file that is compiled, relative to `tex-ls.toml`. Without it, tex-ls follows `\input` and its relatives, and `% !TeX root = ../main.tex`. |
| `aux-dir` | The folder of the `.aux`, `.log` and `.fls` files, relative to the main file. Without it, tex-ls takes the newest in the folder of the main file, `.shipout`, `.texe/build/output`, `build`, `out` and `_build`. |
| `pdf-dir` | The folder of the PDF, relative to the main file. |
| `pdf-filename` | The name of the PDF, if it is not named after the job. |
| `job-name` | TeX's `-jobname`, if there is one. |

```toml
[build]
root = "main.tex"
aux-dir = "out"
pdf-dir = "out"
```

## `[commands]`

Commands of your own that act like one that tex-ls knows. You rarely need this,
because it reads definitions such as
`\newcommand{\figref}[1]{Figure~\ref{fig:#1}}` itself. It is for those that it
cannot read.

```toml
[commands.projectcite]
like = "cite"

[commands.framelabel]
like = "label"
argument-index = 1
prefix = "frame:"
```

| Key | Meaning |
| --- | --- |
| `like` | A command that defines or uses a name, such as `label`, `ref`, `cref`, `cite`, `newacronym` or `gls`. |
| `argument-index` | Which argument in braces has the name, counted from 0. |
| `prefix` | What the command puts in front of the name. |

With the example, `\framelabel{Title}{intro}` defines `frame:intro`. Completion,
rename and all rules know about it.

## `[environments]`

Environments of your own, and commands that stand for a `\begin` or `\end`.

```toml
[environments.mycode]
like = "lstlisting"

[environments.eqnarray]
begin = ['\bea']
end = ['\eea']
```

| Key | Meaning |
| --- | --- |
| `like` | An environment that it works like: a formula, a table, a list, or text that TeX reads as it is. |
| `begin`, `end` | Commands that open and close it. Any of them fits any other, and `\begin` and `\end` as well. |

TOML takes backslashes as they are between single quotes.

## `[options]`

Keys that a command, an environment or a package of your own takes, for completion.
An empty list means that any value is possible.

```toml
[options.mygraphic]
width = []
mode = ["draft", "final"]

[options."package:mytheme"]
color = ["light", "dark"]
```

A class is `"class:name"`.
