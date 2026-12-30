# Contributing

Install rustup and a native linker. `rust-toolchain.toml` pins the compiler, its
components and the target for web pages. There is nothing else to set up:

```sh
cargo run -- check path/to/project
cargo run -- lsp
```

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
```

The editor, exclusion and formatting tests share the core test binary to
avoid linking the language server library four times. Run one group with
`cargo test --test core editor::`, `exclude::` or `format::`.

One test formats and edits random texts. `ROUNDS=100000 cargo test --test core
arbitrary` runs it longer, and `ROUNDS=5000..9000` runs it on other texts.

The module for web pages needs Node and the version of wasm-bindgen that
`Cargo.lock` has:

```sh
cargo install --locked wasm-bindgen-cli --version 0.2.130
cargo build -p tex-ls-browser --profile browser --locked --target wasm32-unknown-unknown
wasm-bindgen --target nodejs --out-dir target/page target/wasm32-unknown-unknown/browser/tex_ls_browser.wasm
node browser/test.mjs target/page
```

`lab/` has what is not a test because it needs real documents, TeX or another
server. Each script says how it is used. `CORPUS` is a folder with one LaTeX
project per folder.

| Script | What it checks |
| --- | --- |
| `tidy.py` | Formatting twice changes nothing more, and the PDFs keep their pages. With `--fix`: TeX has no more errors after all safe repairs. |
| `plant.py` | How many mistakes are found that it puts into copies of real documents. |
| `answers.py` | What another server, such as TexLab, answers at the same places. |
| `tally.py` | How often each rule reports something. |
| `speed.py` | [How fast servers are](docs/development/performance.md). |
| `page.mjs` | The module in the worker of a web editor. |

## Changes

Use Conventional Commit PR titles, for example `feat: complete the options of a
class` or `fix: find labels in subfigures`. PRs are squash-merged, using the PR
title as the commit subject. Release-plz prepares versions and changelogs from
those commits. The server and the VS Code extension share one version. See
[distribution](docs/development/distribution.md) for releases.

Follow the [architecture](docs/development/architecture.md). Add a case for a bug
that you fix, and say how you checked the change. A test checks what somebody using
tex-ls would notice, not tables, getters or wording.

A new rule goes into `src/rules.rs`, or into `src/check.rs` if it needs more than
its own file, with a case in `tests/rules/cases.rs`. Then
`UPDATE=1 cargo test --test rules` writes the reference pages and the list of
rules in `tex-ls.schema.json`.

What LaTeX's own commands are for is in `data/latex.txt`, and what Shipout's packages
define in `data/shipout.txt`, both written by hand. Do not
copy descriptions from manuals or other projects. What the packages of TeX Live
define is in `data/packages.txt` and `data/catalog.txt`. To make them again from
an installation:

```sh
cargo run --release --example catalog -- /usr/share/tlpkg/texlive.tlpdb
```

`cargo deny check` looks at advisories, sources and licenses of dependencies.
Contributions use the project's MIT license.

VS Code client changes live in `editors/vscode`. See the
[extension development guide](docs/development/vscode.md).
