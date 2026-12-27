# tex-ls

A language server, formatter, and linter for LaTeX and BibTeX.

- **Finds things.** Definitions, references, rename, outline and symbol search
  for labels, citations, commands, environments, glossary terms and files,
  across the whole project. Commands of your own that wrap `\label`, `\ref` or
  `\cite` are learned from their definition.
- **Helps while writing.** Completion knows what its place expects. It reads the
  packages your document loads, and knows TeX Live's packages without TeX, too.
  Hovering shows what a command or a package is.
- **Finds mistakes** in every file of the project, open or not, and repairs most
  of them. It stays quiet when it cannot be sure.
- **Formats** and changes nothing but blanks, so a file prints what it printed
  before.
- **Answers scripts and agents** on the command line with the same knowledge.

It opens a project of a thousand files in a few hundredths of a second, and most
answers take well under a millisecond. See
[the measurements](docs/development/performance.md).

[Editor setup](docs/guide/editor-setup.md) ·
[Formatting](docs/guide/formatting.md) ·
[Linting](docs/guide/linting.md) ·
[Configuration](docs/reference/configuration.md)

## Install

### Homebrew

On macOS or Linux:

```sh
brew install backmatter/tap/tex-ls
```

### Installer

On macOS or Linux:

```sh
curl -fsSL https://github.com/backmatter/tex-ls/releases/latest/download/install.sh | sh
```

On Windows, run in PowerShell:

```powershell
irm https://github.com/backmatter/tex-ls/releases/latest/download/install.ps1 | iex
```

The installers download a prebuilt executable, verify its checksum, and add its
installation directory to your shell configuration. Restart your terminal and editor
after installing. No Rust compiler or administrator access is needed.

### Neovim / Mason

Use the [Backmatter Mason registry](docs/guide/editor-setup.md#neovim), then run
`:MasonInstall tex-ls`.

### Direct download

[Download an executable](https://github.com/backmatter/tex-ls/releases/latest)
for Linux, macOS, or Windows. Intel/AMD and ARM64 builds are available for each.
Extract the archive and put `tex-ls` or `tex-ls.exe` on your `PATH`.

## In your editor

For VS Code, install [tex-ls from the Marketplace](https://marketplace.visualstudio.com/items?itemName=backmatter.tex-ls).
It includes the language server. See the [VS Code guide](editors/vscode/README.md)
for platform availability, installation, and settings.

Configure your editor's LSP client to run `tex-ls lsp`. The
[editor setup guide](docs/guide/editor-setup.md) includes Neovim configuration,
PDF forward and inverse search, and troubleshooting.

## On the command line

```sh
tex-ls check                  # report what is broken in this project
tex-ls check --fix            # and make the repairs that are certain
tex-ls format paper.tex       # indent, line up tables and tidy blanks
tex-ls format --diff .        # show what would change
tex-ls refs sec:intro         # every use of a label, key, command, ...
tex-ls rename old new --write # rename it everywhere
```

`tex-ls --help` lists the rest. Every result has a form for programs: `--json`,
or `--output github` for the lines of a pull request.

It needs no configuration. `tex-ls init` writes a `tex-ls.toml` with the common
settings, all commented out. See the
[configuration reference](docs/reference/configuration.md).

## For agents

`agent/` is a plugin for Claude Code: the language server, and a skill that says
which command answers which question.

```sh
claude --plugin-dir path/to/tex-ls/agent
```

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md) for builds and checks,
[architecture](docs/development/architecture.md) for how it works, and
[embedding](docs/development/embedding.md) for its use in a web page.

[MIT license](LICENSE).
