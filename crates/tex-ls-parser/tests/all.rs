//! Every integration test of this crate, linked into one binary: linking a
//! separate executable per file dominated test build time.

/// Helpers several test modules share, loaded once.
mod support {
    pub mod bib_skeleton;
    pub mod compat;
    pub mod parse_skeleton;
    pub mod reparse_harness;
}

mod argument_roles;
mod bib_lexer_snapshots;
mod bib_parse_compat;
mod bib_parse_oracle;
mod bib_parser;
mod bib_reparse;
mod bib_roundtrip;
mod bib_semantic;
mod documentary_operands;
mod dtx;
mod dynamic_listing_settings;
mod embedded;
mod incremental_reparse;
mod lexer_snapshots;
mod literal_declarations;
mod nesting;
mod parse_compat;
mod parse_oracle;
mod parser;
mod property_losslessness;
mod raw_environment_overrides;
mod reparse_corpus_sweep;
mod roundtrip;
mod source_reader_profiles;
