#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
output=target/host-parity
mkdir -p "$output"
# Parity compares behaviour, not speed, so dev builds suffice and rebuild faster.
cargo build --locked -p tex-ls
cargo build --locked -p tex-ls-browser --target wasm32-unknown-unknown
"${WASM_BINDGEN:-wasm-bindgen}" target/wasm32-unknown-unknown/debug/tex_ls_browser.wasm \
  --target nodejs --out-dir "$output/bindings"
node scripts/test_browser_bridge.mjs "$output/bindings/tex_ls_browser.js"
for transcript in tests/transcripts/*.json; do
  node scripts/replay_language_hosts.mjs target/debug/tex-ls \
    "$output/bindings/tex_ls_browser.js" "$transcript" \
    "$output/$(basename "$transcript")"
done
