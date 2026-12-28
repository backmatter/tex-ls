# Agent instructions

- Read `docs/development/architecture.md` first. Keep it and the guides current
  with your changes.
- Doubt means silence: a report, fix or rename needs proof. If a file, package or
  definition cannot be read, say nothing about what depends on it.
- The formatter changes only blanks, and a second pass changes nothing. Fix wrong
  results in the scanner or the tokens and not in the formatter or a rule.
- The core has no IO, starts no threads and compiles for web pages. `disk.rs`,
  `exclude.rs`, `server.rs`, `viewer.rs`, `installed.rs`, `library.rs` and
  `main.rs` are the exceptions.
- No syntax tree, no incremental parser, no query cache. If something is slow,
  measure it with `lab/speed.py` and make it faster where it is.
- Every rule has a case in `tests/rules/cases.rs`: a mistake, its repair, and a
  text that looks alike and is right. The reference is made from them:
  `UPDATE=1 cargo test --test rules`.
- `data/latex.txt` and `data/shipout.txt` are written by hand, in our own words. `data/packages.txt` and
  `data/catalog.txt` are made by `lab/catalog.rs`.
- A test checks what somebody using tex-ls would notice. No tests of tables,
  getters or wording.
- Before handing off code changes: `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets --locked -- -D warnings`,
  `cargo test --locked`. After changes to `browser.rs`, `session.rs` or
  `answers.rs`, build and run the module for web pages as well (see
  `browser/test.mjs`). After changes to the scanner or the formatter, run
  `lab/tidy.py` on real documents.
- Use plain Cargo, rustup, Python and Node commands. Do not add a task runner,
  environment manager, bootstrap wrapper, release system or documentation
  framework.
