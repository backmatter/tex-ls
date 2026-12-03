//! `undefined-ref`: a `\ref`-family key that matches no label definition in its
//! document's label namespace.
//!
//! This is the one cross-file rule that needs a soundness gate. Flagging "defined
//! nowhere" is only safe when the analyzed namespace is **complete**: adding a
//! file can only *define* more keys, so a false positive arises exactly when a
//! defining file is missing. Two gates close that gap (both from
//! [`ResolvedLabels`]):
//!
//! - **closed** — every include in the namespace resolves to an analyzed member
//!   (no dynamic `\input{#1}`, no `\input` of a file outside the set), so no
//!   opaque file could hold the label.
//! - **rooted** — the namespace contains a document root (`\documentclass` /
//!   `\begin{document}`). A bare chapter fragment opened on its own, whose labels
//!   live in the main document, is therefore never flagged.
//!
//! Inert when no [`ResolvedLabels`] is available (stdin, or the language server
//! today). Labels defined by packages/classes are still out of reach and remain a
//! known false-positive source; `Severity::Warning` keeps that conservative.
//!
//! [`ResolvedLabels`]: crate::project::ResolvedLabels

use std::path::PathBuf;

use crate::linter::diagnostic::{Diagnostic, Severity};

use super::{Example, Rule, RuleContext};

const EXAMPLES: &[Example] = &[Example {
    caption: "A reference to a label defined nowhere in the document:",
    source: "\\ref{sec:intro}\n",
}];

/// Labels that packages define at the end of the document: `lastpage` and
/// `pageslts` (`\pageref{LastPage}` for "page 3 of 12"), `totpages`. The
/// loading class or package is often not the document itself, so these keys
/// are never judged.
const PACKAGE_LABELS: &[&str] = &["LastPage", "LastPages", "TotPages", "VeryLastPage"];

pub struct UndefinedRef;

impl Rule for UndefinedRef {
    fn id(&self) -> &'static str {
        "undefined-ref"
    }

    fn default_severity(&self) -> Severity {
        Severity::Warning
    }

    fn description(&self) -> &'static str {
        "Report references to labels absent from the document. The rule requires a rooted project \
         with every include resolved to an analyzed file, and labels that are written out: a \
         macro that passes its argument on to `\\label` defines labels the rule cannot list, so \
         nothing is reported for such a document. It is inactive for stdin or without \
         cross-file label resolution. No automatic fix is offered."
    }

    fn examples(&self) -> &'static [Example] {
        EXAMPLES
    }

    fn check_file(&self, ctx: &RuleContext<'_>, sink: &mut Vec<Diagnostic>) {
        // No project view, or an incomplete namespace (open, or rootless): a
        // missing key may simply live in a file we never analyzed, so stay quiet.
        let Some(resolution) = ctx.resolution else {
            return;
        };
        if !resolution.is_closed(ctx.path)
            || !resolution.is_root_component(ctx.path)
            || !resolution.lists_every_label(ctx.path)
        {
            return;
        }

        sink.extend(
            ctx.model
                .refs()
                .iter()
                .filter(|reference| !PACKAGE_LABELS.contains(&reference.name.as_str()))
                .filter(|reference| !resolution.is_defined(ctx.path, &reference.name))
                .map(|reference| Diagnostic {
                    rule: self.id(),
                    severity: self.default_severity(),
                    path: PathBuf::new(),
                    start: usize::from(reference.range.start()),
                    end: usize::from(reference.range.end()),
                    message: format!("reference to undefined label `{}`", reference.name),
                    fix: None,
                    related: Vec::new(),
                }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;
    use crate::project::ResolvedLabels;
    use crate::project::graph::{FileFacts, IncludeGraph};
    use crate::semantic::SemanticModel;
    use crate::syntax::SyntaxNode;
    use smol_str::SmolStr;

    const DOC: &str = "doc.tex";

    /// A single-file, no-includes namespace defining `labels`, optionally rooted.
    fn resolution(labels: &[&str], rooted: bool) -> ResolvedLabels {
        let graph = IncludeGraph::build(
            &[FileFacts {
                include_only: Default::default(),
                path: PathBuf::from(DOC),
                include_edges: Vec::new(),
            }],
            None,
        );
        ResolvedLabels::build(
            &[(
                PathBuf::from(DOC),
                labels.iter().map(SmolStr::new).collect(),
                Vec::new(),
                rooted,
            )],
            &graph,
        )
    }

    fn findings(src: &str, resolution: Option<&ResolvedLabels>) -> Vec<Diagnostic> {
        let root = SyntaxNode::new_root(parse(src).green);
        let model = SemanticModel::build(&root);
        let ctx = RuleContext::new(
            std::path::Path::new(DOC),
            &root,
            &model,
            resolution,
            None,
            None,
        );
        let mut out = Vec::new();
        UndefinedRef.check_file(&ctx, &mut out);
        out
    }

    #[test]
    fn flags_ref_with_no_matching_label() {
        let r = resolution(&[], true);
        let out = findings("\\ref{missing}\n", Some(&r));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].rule, "undefined-ref");
        assert!(out[0].message.contains("missing"));
    }

    #[test]
    fn defined_label_is_fine() {
        let r = resolution(&["here"], true);
        assert!(findings("\\label{here}\\ref{here}\n", Some(&r)).is_empty());
    }

    #[test]
    fn inert_without_resolution() {
        assert!(findings("\\ref{missing}\n", None).is_empty());
    }

    #[test]
    fn rootless_namespace_does_not_fire() {
        // A bare fragment: the label may live in the (unanalyzed) main document.
        let r = resolution(&[], false);
        assert!(findings("\\ref{missing}\n", Some(&r)).is_empty());
    }

    #[test]
    fn parameter_template_ref_is_not_flagged() {
        // Issue #104: `\eqref{##1}` inside an expl3 definition body is a
        // macro-parameter template, not a reference to a label named `##1`.
        let r = resolution(&[], true);
        let src = "\\cs_new_protected:Npn \\__multiref_set:n #1\n\
                   { \\clist_map_inline:nn {#1} { \\eqref{##1} } }\n";
        assert!(findings(src, Some(&r)).is_empty());
    }

    #[test]
    fn cref_list_flags_each_undefined_key() {
        let r = resolution(&["a"], true);
        // `a` resolves, `b` does not.
        let out = findings("\\label{a}\\cref{a,b}\n", Some(&r));
        assert_eq!(out.len(), 1);
        assert!(out[0].message.contains('b'));
    }

    #[test]
    fn labels_defined_through_a_macro_are_not_judged() {
        let undefined = |preamble: &str, body: &str| {
            crate::linter::docs::demo_diagnostics(&format!(
                "\\documentclass{{article}}\n{preamble}\\begin{{document}}\n{body}\n\\end{{document}}\n"
            ))
            .iter()
            .filter(|finding| finding.rule == "undefined-ref")
            .count()
        };
        assert_eq!(undefined("", "\\ref{fig:plot} \\ref{intro}"), 2);
        // `\figlabel{plot}` defines `fig:plot`; which keys such calls produce is
        // not something this rule reads.
        assert_eq!(
            undefined(
                "\\newcommand{\\figlabel}[1]{\\label{fig:#1}}\n",
                "\\figlabel{plot} \\ref{fig:plot} \\ref{intro}"
            ),
            0
        );
        // The last page is labelled by a package, often loaded by the class.
        assert_eq!(undefined("", "\\pageref{LastPage} of \\pageref{intro}"), 1);
    }

    #[test]
    fn labels_imported_from_another_document_are_not_judged() {
        let undefined = |source: &str| {
            crate::linter::docs::demo_diagnostics(source)
                .iter()
                .filter(|finding| finding.rule == "undefined-ref")
                .count()
        };
        let body = "\\begin{document}\n\\ref{A-sec:intro} \\ref{local}\n\\end{document}\n";
        assert_eq!(undefined(&format!("\\documentclass{{article}}\n{body}")), 2);
        // xr defines `A-sec:intro` from `other.aux`; which labels that file
        // holds is not something the sources say.
        assert_eq!(
            undefined(&format!(
                "\\documentclass{{article}}\n\\usepackage{{xr}}\n\\externaldocument[A-]{{other}}\n{body}"
            )),
            0
        );
    }
}
