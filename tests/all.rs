//! Every integration test of this crate, linked into one binary: linking a
//! separate executable per file dominated test build time. `scaling` and
//! `lsp_memory_client` stay separate targets because they time work or install
//! a counting global allocator, which other tests in the process would distort.
//! `lsp` stays separate because it asserts on the server's process-wide source
//! read and compiler probe counters, which other tests in the process advance.

mod bib_lint;
mod bib_rule_docs;
mod cli_config;
mod cli_format;
mod cli_inverse_search;
mod cli_lint;
mod config_schema;
mod debug_format;
mod format_packages;
mod host_replay;
mod incremental;
mod lint;
mod logging;
mod package;
mod project;
mod rule_docs;
mod semantic;
