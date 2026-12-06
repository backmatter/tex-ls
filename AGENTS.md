# Agent instructions

- For LSP implementation work, follow `docs/development/architecture.md` and
  keep the architecture and user-facing documentation current with changes.
- Fix syntax errors in the parser, not in formatter or linter workarounds.
- Parsing must preserve every input byte and make progress on malformed input.
  Parse shape depends only on source text and explicit project declarations.
- Incremental reparsing must match a full parse in tree and errors. Fall back
  to full parsing when equivalence cannot be proved.
- Formatting changes trivia only and must be idempotent. Preserve protected
  bodies and comments except configured line endings. A consumed space versus
  single newline must not decide layout.
- Safe lint fixes must preserve semantics without relying on later formatting.
- Keep filesystem access, threads, and processes in the native host. Shared
  parser, formatter, analysis, and protocol runtime code must remain wasm-compatible.
- Iterate with targeted runs: `cargo test -p <crate> --test all <module>::`
  (each crate links its integration tests into one `all` binary) or a test-name
  filter. Build dev profiles; use `--release` only when the release binary
  itself is checked.
- Run commands that take over a minute in the background and wait for their
  completion notification. Keep one cargo command per checkout running at a
  time, and stop the background jobs you started before handing off.
- Before handing off substantial code changes, run the full gate once at the
  end: `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`,
  `cargo test --workspace --all-features --locked`, and
  `python3 scripts/check_architecture.py`. Build `tex-ls-browser`, `tex-ls-parser`
  and `tex-ls-formatter` for `wasm32-unknown-unknown` with all features.
- Run `bash scripts/check_host_parity.sh` when changing shared language or host code.
  Build the release executable and run `bash scripts/check_typeset_stability.sh`
  when changing keyval signatures or optional-argument lowering.
- Use native Cargo, rustup, Python and Node commands. Do not add a task runner,
  environment manager, bootstrap wrapper, release system or documentation framework.
