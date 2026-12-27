//! Scan-and-index core for LaTeX and BibTeX language services.
//!
//! [`scan`](scan::scan) turns a file into facts, [`Project`](project::Project)
//! keeps the facts of all files joined, and queries read both directly. The core
//! does no IO and starts no threads. See `architecture.md`.
#![forbid(unsafe_code)]

pub mod about;
pub mod answers;
pub mod bib;
pub mod browser;
pub mod build;
pub mod catalog;
pub mod check;
pub mod commands;
pub mod complete;
pub mod config;
pub mod disk;
pub mod dtx;
mod effects;
pub mod exclude;
pub mod format;
pub mod hash;
pub mod help;
pub mod installed;
pub mod json;
pub mod known;
pub mod library;
pub mod listing;
pub mod look;
mod mistakes;
pub mod moves;
pub mod project;
pub mod query;
pub mod rows;
pub mod rules;
pub mod scan;
pub mod server;
pub mod session;
pub mod silence;
mod style;
pub mod text;
pub mod tokens;
pub mod uri;
pub mod viewer;
pub mod words;
