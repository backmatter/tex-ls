//! `primitive-command`: TeX primitives and plain-TeX commands discouraged in
//! LaTeX documents, reported with the LaTeX construct that supersedes them
//! (ChkTeX 41, lacheck, l2tabu). A sibling of
//! [`deprecated_command`](super::deprecated_command): that rule handles the
//! obsolete two-letter font *switches*, this one the TeX primitives, plain-TeX
//! macros and plain-TeX aliases people should not reach for in LaTeX source.
//! The message says which of the three a command is.
//!
//! Most entries are **report-only**: their LaTeX replacement *restructures
//! arguments* (`a \over b` becomes `\frac{a}{b}`, `\centerline{x}` becomes a
//! `\centering` declaration or a `center` environment), so no textual edit set
//! can rewrite them correctly by construction — a fix would have to decide
//! where the surrounding operands begin and end and move them, which is
//! layout, not our job (tenet 1). We still report the finding.
//!
//! A few entries carry a **`Safe` fix**: a 1:1 control-word swap for an alias
//! whose LaTeX form is a single, tex-ls-identical token (`\sb`/`\sp`, the
//! plain-TeX subscript/superscript aliases, become `_`/`^`). The swap replaces exactly
//! the `CONTROL_WORD` token, leaving operands untouched, so it is correct by
//! construction and stays lossless.
//!
//! The implicit braces `\bgroup`/`\egroup` are not listed. They exist for groups
//! that explicit braces cannot express, such as one a definition opens and
//! another closes, so `{`/`}` is no replacement for them.
//!
//! The table lives here, not in `data/signatures.json`: "this command is
//! discouraged in LaTeX" is a lint judgment, not the structural arity/verbatim
//! fact the signature DB carries.

use std::path::PathBuf;

use crate::ast::{command_name, control_word_range};
use crate::linter::diagnostic::{Diagnostic, Fix, Severity};
use crate::syntax::{SyntaxElement, SyntaxKind};

use super::{Example, Rule, RuleContext, in_reference_position};

/// What a discouraged command is, as its message states it.
#[derive(Clone, Copy)]
enum Origin {
    /// Built into TeX (`\over`, `\eqno`).
    Primitive,
    /// A plain-TeX macro that LaTeX keeps for compatibility (`\choose`).
    PlainMacro,
    /// A plain-TeX `\let` alias of a character token (`\let\sb=_`).
    PlainAlias,
}

impl Origin {
    fn phrase(self) -> &'static str {
        match self {
            Self::Primitive => "a TeX primitive",
            Self::PlainMacro => "a plain-TeX macro",
            Self::PlainAlias => "a plain-TeX alias",
        }
    }
}

/// A discouraged command: its control word (backslash stripped), what it is,
/// the LaTeX construct named in the message, and — where a 1:1 tex-ls-identical
/// replacement exists — the swap text for a `Safe` control-word fix.
struct PlainCommand {
    /// Control word without the leading backslash (e.g. `"over"`).
    name: &'static str,
    /// What the command is, as the message states it.
    origin: Origin,
    /// LaTeX replacement named in the diagnostic message (markdown, already
    /// wrapped in backticks where it is a code span).
    suggest: &'static str,
    /// The replacement text for a `Safe` control-word swap (e.g. `"_"`), or
    /// `None` for report-only commands whose LaTeX equivalent restructures
    /// arguments and so cannot be fixed by a single textual edit.
    swap: Option<&'static str>,
}

/// The discouraged-command table. Report-only rows leave `swap: None`; the
/// argument-restructuring replacements (`\over`, `\centerline`, …) can only be
/// suggested, not mechanically applied (tenet 1).
const PLAIN_COMMANDS: &[PlainCommand] = &[
    PlainCommand {
        name: "over",
        origin: Origin::Primitive,
        suggest: "`\\frac{...}{...}`",
        swap: None,
    },
    PlainCommand {
        name: "atop",
        origin: Origin::Primitive,
        suggest: "`\\genfrac` or `\\substack`",
        swap: None,
    },
    PlainCommand {
        name: "choose",
        origin: Origin::PlainMacro,
        suggest: "`\\binom{...}{...}`",
        swap: None,
    },
    PlainCommand {
        name: "above",
        origin: Origin::Primitive,
        suggest: "`\\genfrac`",
        swap: None,
    },
    PlainCommand {
        name: "centerline",
        origin: Origin::PlainMacro,
        suggest: "`\\centering` or the `center` environment",
        swap: None,
    },
    PlainCommand {
        name: "eqno",
        origin: Origin::Primitive,
        suggest: "`amsmath` equation numbering",
        swap: None,
    },
    PlainCommand {
        name: "leqno",
        origin: Origin::Primitive,
        suggest: "`amsmath`'s `leqno` option or `\\tag`",
        swap: None,
    },
    PlainCommand {
        name: "sb",
        origin: Origin::PlainAlias,
        suggest: "`_`",
        swap: Some("_"),
    },
    PlainCommand {
        name: "sp",
        origin: Origin::PlainAlias,
        suggest: "`^`",
        swap: Some("^"),
    },
];

const EXAMPLES: &[Example] = &[
    Example {
        caption: "A TeX fraction primitive (report-only; the LaTeX form restructures its operands):",
        source: "$a \\over b$\n",
    },
    Example {
        caption: "A plain-TeX macro that LaTeX keeps for compatibility (report-only):",
        source: "\\centerline{Results}\n",
    },
    Example {
        caption: "The plain-TeX subscript alias, carrying a safe swap to `_`:",
        source: "$x\\sb2$\n",
    },
];

pub struct PrimitiveCommand;

impl Rule for PrimitiveCommand {
    fn id(&self) -> &'static str {
        "primitive-command"
    }

    fn emits_fix(&self) -> bool {
        true
    }

    fn default_severity(&self) -> Severity {
        Severity::Warning
    }

    fn description(&self) -> &'static str {
        "Report TeX primitives and plain-TeX commands that LaTeX supersedes: the primitives \
         `\\over`, `\\atop`, `\\above`, `\\eqno`, and `\\leqno`; the macros `\\choose` and \
         `\\centerline`; and the aliases `\\sb` and `\\sp`. Most replacements restructure \
         arguments, such as `\\over` becoming `\\frac`, so no automatic fix is offered. `\\sb` \
         and `\\sp` have safe fixes to `_` and `^`. Locally redefined names are excluded, and \
         commands referenced by `\\let` or `\\ifx` receive no fix."
    }

    fn examples(&self) -> &'static [Example] {
        EXAMPLES
    }

    fn interests(&self) -> &'static [SyntaxKind] {
        &[SyntaxKind::COMMAND]
    }

    fn check(&self, el: &SyntaxElement, ctx: &RuleContext<'_>, sink: &mut Vec<Diagnostic>) {
        let Some(command) = el.as_node() else {
            return;
        };
        let Some(name) = command_name(command) else {
            return;
        };
        let Some(entry) = PLAIN_COMMANDS.iter().find(|entry| entry.name == name) else {
            return;
        };
        // A name the file redefines (`\renewcommand\sp{\mathrm{sp}}`, `\def\sp{…}`)
        // is the user's macro, not the plain-TeX one, at *every* occurrence — including
        // the definition site, whose `\sp` must never become `^`. Suppress the
        // finding entirely; the reference-only `\let`/`\ifx` forms fall through and
        // are handled by the fix-withholding gate below.
        if ctx.user_definitions().command(&name).is_some() {
            return;
        }
        // Underline just the control word, not any greedily-attached group, so
        // the caret sits tightly on the command.
        let control_word = control_word_range(command);
        let range = control_word.unwrap_or_else(|| command.text_range());
        // A Safe fix only when the table gives a 1:1 swap *and* we can isolate
        // the control word: the span covers exactly the `CONTROL_WORD` token, the
        // replacement is a single tex-ls-identical token, so it is correct by
        // construction (tenet 1). It is withheld for report-only commands
        // (argument-restructuring replacements) and in a *reference* position
        // (`\let\x\sp`, `\ifx\sp\y`), where the swap would rewrite `\sp` to a bare
        // `^`/`_` that TeX cannot bind or compare. The finding still stands.
        let fix = entry
            .swap
            .zip(control_word)
            .filter(|_| !in_reference_position(command))
            .map(|(swap, r)| {
                Fix::safe(
                    usize::from(r.start()),
                    usize::from(r.end()),
                    swap.to_string(),
                    format!("Replace `\\{name}` with `{swap}`"),
                )
            });
        sink.push(Diagnostic {
            rule: self.id(),
            severity: self.default_severity(),
            path: PathBuf::new(),
            start: usize::from(range.start()),
            end: usize::from(range.end()),
            message: format!(
                "`\\{name}` is {}; use {}",
                entry.origin.phrase(),
                entry.suggest
            ),
            fix,
            related: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn findings(src: &str) -> Vec<Diagnostic> {
        crate::linter::test_support::with_context(src, |root, ctx| {
            let mut out = Vec::new();
            for el in root.descendants_with_tokens() {
                if PrimitiveCommand.interests().contains(&el.kind()) {
                    PrimitiveCommand.check(&el, ctx, &mut out);
                }
            }
            out
        })
    }

    #[test]
    fn flags_report_only_primitive() {
        let out = findings("$a \\over b$\n");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].rule, "primitive-command");
        assert!(out[0].message.contains("\\frac"), "got: {}", out[0].message);
        // Report-only: the LaTeX form restructures operands.
        assert!(out[0].fix.is_none());
        // Caret covers just `\over` (bytes 3..8), not the operands.
        assert_eq!((out[0].start, out[0].end), (3, 8));
    }

    #[test]
    fn message_states_what_each_command_is() {
        // Only `\over`, `\atop`, `\above`, `\eqno` and `\leqno` are TeX
        // primitives. `\choose` and `\centerline` are plain-TeX macros, and `\sb`
        // and `\sp` are plain-TeX aliases of `_` and `^`.
        let cases = [
            (
                "$a\\over b$\n",
                "`\\over` is a TeX primitive; use `\\frac{...}{...}`",
            ),
            (
                "$a\\atop b$\n",
                "`\\atop` is a TeX primitive; use `\\genfrac` or `\\substack`",
            ),
            (
                "$a\\above1pt b$\n",
                "`\\above` is a TeX primitive; use `\\genfrac`",
            ),
            (
                "$$x\\eqno(1)$$\n",
                "`\\eqno` is a TeX primitive; use `amsmath` equation numbering",
            ),
            (
                "$$x\\leqno(1)$$\n",
                "`\\leqno` is a TeX primitive; use `amsmath`'s `leqno` option or `\\tag`",
            ),
            (
                "${n\\choose k}$\n",
                "`\\choose` is a plain-TeX macro; use `\\binom{...}{...}`",
            ),
            (
                "\\centerline{Title}\n",
                "`\\centerline` is a plain-TeX macro; use `\\centering` or the `center` environment",
            ),
            ("$x\\sb2$\n", "`\\sb` is a plain-TeX alias; use `_`"),
            ("$x\\sp2$\n", "`\\sp` is a plain-TeX alias; use `^`"),
        ];
        for (src, message) in cases {
            let out = findings(src);
            assert_eq!(out.len(), 1, "{src:?}");
            assert_eq!(out[0].message, message, "{src:?}");
        }
        assert_eq!(cases.len(), PLAIN_COMMANDS.len(), "every row is checked");
    }

    #[test]
    fn implicit_braces_are_not_reported() {
        // `\bgroup` and `\egroup` open and close groups that braces cannot, such
        // as one a definition opens and another closes. Writing `{` and `}`
        // there would leave each definition with an unbalanced brace.
        for src in [
            "\\newenvironment{boxed}{\\setbox0\\hbox\\bgroup}{\\egroup\\usebox0}\n",
            "\\newcommand\\startbox{\\hbox\\bgroup}\\newcommand\\stopbox{\\egroup}\n",
            "\\bgroup\\itshape text\\egroup\n",
        ] {
            assert!(findings(src).is_empty(), "{src:?}");
        }
    }

    #[test]
    fn latex_constructs_are_fine() {
        assert!(findings("\\frac{a}{b}\\binom{n}{k}\n").is_empty());
    }

    #[test]
    fn flags_each_occurrence() {
        assert_eq!(findings("$a\\over b$ $c\\atop d$\n").len(), 2);
    }

    #[test]
    fn carries_safe_swap_fix() {
        use crate::linter::diagnostic::Applicability;
        use crate::linter::fix::apply_fixes;

        let src = "$x\\sb2$\n";
        let out = findings(src);
        assert_eq!(out.len(), 1);
        let fix = out[0].fix.as_ref().expect("should carry a fix");
        assert_eq!(fix.applicability, Applicability::Safe);
        // The fix spans just the `\sb` control word (bytes 2..5), swapping it for
        // the LaTeX subscript token while leaving the operand untouched.
        assert_eq!((fix.edits[0].start, fix.edits[0].end), (2, 5));
        assert_eq!(fix.edits[0].content, "_");
        assert_eq!(
            apply_fixes(src, std::slice::from_ref(fix), false).output,
            "$x_2$\n"
        );
    }

    #[test]
    fn superscript_alias_swaps_to_caret() {
        let out = findings("$x\\sp2$\n");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].fix.as_ref().unwrap().edits[0].content, "^");
    }

    #[test]
    fn reference_position_reports_without_a_fix() {
        // In `\let\x\sp` and `\ifx\sp\y` the primitive is aliased or compared, not
        // executed, so the swap `\sp`→`^` would produce a bare superscript TeX cannot
        // bind or compare. `\let`/`\ifx` carry no body, so `scan_definitions` does not
        // record them: the finding stands, but the harmful Safe fix is withheld.
        for src in [
            "\\let\\x\\sp\n",
            "\\ifx\\sp\\foo\\fi\n",
            "\\ifx\\foo\\sp\\fi\n",
        ] {
            let out = findings(src);
            assert_eq!(out.len(), 1, "still reports: {src:?}");
            assert!(
                out[0].fix.is_none(),
                "no fix in reference position: {src:?}"
            );
        }
    }

    #[test]
    fn redefinition_is_fully_suppressed() {
        // A name the file redefines with a body is the user's macro, not the
        // primitive, at every occurrence — including the definition site and later
        // uses. No finding anywhere.
        for src in [
            "\\renewcommand\\sp{\\mathrm{sp}}\n$\\sp(n)$\n",
            "\\renewcommand{\\sp}{\\mathrm{sp}}\n$\\sp(n)$\n",
            "\\def\\sp{\\mathrm{sp}}\n$\\sp(n)$\n",
        ] {
            assert!(findings(src).is_empty(), "should be suppressed: {src:?}");
        }
    }

    #[test]
    fn redefined_definee_is_not_rewritten_even_unsafe() {
        // Regression: with `--unsafe-fixes`, the `\sp` definee must not become `^`
        // (`\renewcommand^{…}` is broken source). Suppression removes the finding, so
        // there is no fix to apply.
        use crate::linter::fix::apply_fixes;

        let src = "\\renewcommand\\sp{\\mathrm{sp}}\n$\\sp(n)$\n";
        let out = findings(src);
        assert!(out.is_empty());
        let fixes: Vec<_> = out.into_iter().filter_map(|d| d.fix).collect();
        assert_eq!(apply_fixes(src, &fixes, true).output, src);
    }
}
