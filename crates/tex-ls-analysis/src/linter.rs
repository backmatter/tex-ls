//! Linter: diagnostics over the lossless CST.
//!
//! Beyond surfacing **parse diagnostics** (the parser's byte-range error side
//! channel), the linter owns a small set of rules of its own ([`rules`]),
//! comment suppression (`% tex-ls-lint skip` style — [`suppression`]), a driver
//! ([`check::lint_document`]) that both the CLI and the language server call, and
//! an autofix engine ([`fix::apply_fixes`]) backing `lint --fix`.

pub mod check;
pub(crate) mod conditional;
pub mod diagnostic;
pub mod docs;
pub mod fix;
pub mod rules;
pub mod settings;
pub mod suppression;
pub(crate) mod suppression_meta;

pub use check::{
    check_document, check_document_fixable, lint_document, lint_document_with_kind,
    lint_document_with_missing_files,
};
pub use diagnostic::{Applicability, Diagnostic, Edit, Fix, RelatedInfo, Severity};
pub use fix::{FixOutcome, MultiFixOutcome, apply_fixes, apply_fixes_multi};
pub use rules::RuleSelection;

pub mod render;
pub use render::{OutputMode, render_findings, render_json};

#[cfg(test)]
pub(crate) mod test_support;
