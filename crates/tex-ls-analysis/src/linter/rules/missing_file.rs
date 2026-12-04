//! `unknown-package` and `missing-file`: a `\usepackage`/`\documentclass` or an
//! `\input`/`\include`/`\subfile` whose target provably does not exist.
//!
//! Both rules report a proof, never a guess. The host tells the analysis which
//! files exist ([`crate::external::Observation`]); a target is missing only
//! when every place TeX would look in the project is *known* to hold no such
//! file. A directory nobody has listed, or listed incompletely, proves nothing,
//! so a session without a file list reports nothing. A name that could come
//! from the TeX installation is judged against the host's installed index and
//! the bundled TeX Live name lists, and is missing only when neither knows it.
//!
//! A load that is written to tolerate absence is left alone: anything inside
//! `\IfFileExists`, `\InputIfFileExists`, or an `\if…\fi` branch.

use std::path::{Path, PathBuf};

use rowan::{TextRange, TextSize};

use crate::external::links::{FileReference, ReferenceKind};
use crate::linter::diagnostic::{Diagnostic, Severity};
use crate::syntax::SyntaxKind;

use super::{Example, Rule, RuleContext};

/// A file argument proven to name nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingReference {
    pub range: TextRange,
    pub kind: ReferenceKind,
}

/// The references among `references` that provably name nothing. `no_file`
/// answers whether a project path is known not to be a file; `installed`
/// whether the host's installation provides `stem` under one of the extensions.
pub fn missing_references(
    references: &[FileReference],
    no_file: impl Fn(&Path) -> bool,
    installed: impl Fn(&str, &[&str]) -> bool,
) -> Vec<MissingReference> {
    use tex_ls_parser::semantic::completion::{
        is_distributed_class, is_distributed_input, is_distributed_package,
    };
    let cwl = tex_ls_parser::semantic::signature::cwl();
    let mut missing: Vec<MissingReference> = Vec::new();
    let mut found = std::collections::HashSet::new();
    for reference in references {
        let candidates = &reference.candidates;
        let judged = match reference.kind {
            ReferenceKind::Other => continue,
            // Only an authored `.tex` source is judged: other inputs (`.bbl`,
            // `.pgf`, a listing) are often written by the build itself. TeX
            // also accepts the name without the extension it appends.
            ReferenceKind::Source => candidates.local.iter().all(|path| {
                path.extension().is_some_and(|extension| extension == "tex")
                    && no_file(&path.with_extension(""))
            }),
            ReferenceKind::Package | ReferenceKind::Class => true,
        };
        let absent = judged
            && !candidates.local.is_empty()
            && candidates.local.iter().all(|path| no_file(path))
            && candidates
                .installed
                .as_ref()
                .is_none_or(|(stem, extensions)| {
                    let extensions: Vec<_> = extensions.iter().map(String::as_str).collect();
                    let distributed = match reference.kind {
                        ReferenceKind::Package => {
                            is_distributed_package(stem) || cwl.has_package(stem)
                        }
                        ReferenceKind::Class => {
                            is_distributed_class(stem) || cwl.has_package(&format!("class-{stem}"))
                        }
                        _ => is_distributed_input(stem),
                    };
                    !distributed && !installed(stem, &extensions)
                });
        if !absent {
            found.insert(reference.range);
        } else if !missing.iter().any(|known| known.range == reference.range) {
            missing.push(MissingReference {
                range: reference.range,
                kind: reference.kind,
            });
        }
    }
    // A file shared by several documents is judged only where all of them agree.
    missing.retain(|reference| !found.contains(&reference.range));
    missing
}

/// Whether the load at `offset` is written to survive a missing file.
fn tolerates_absence(ctx: &RuleContext<'_>, offset: TextSize) -> bool {
    if !ctx.conditional_path_at(usize::from(offset)).is_empty() {
        return true;
    }
    ctx.root
        .token_at_offset(offset)
        .right_biased()
        .into_iter()
        .flat_map(|token| token.parent_ancestors())
        .filter(|node| node.kind() == SyntaxKind::COMMAND)
        .filter_map(|node| tex_ls_parser::ast::command_name(&node))
        .any(|name| matches!(name.as_str(), "IfFileExists" | "InputIfFileExists"))
}

fn report(
    ctx: &RuleContext<'_>,
    rule: &'static str,
    severity: Severity,
    wanted: impl Fn(ReferenceKind) -> Option<&'static str>,
    sink: &mut Vec<Diagnostic>,
) {
    for reference in &ctx.missing_files {
        let Some(what) = wanted(reference.kind) else {
            continue;
        };
        if tolerates_absence(ctx, reference.range.start()) {
            continue;
        }
        let name = ctx.root.text().slice(reference.range).to_string();
        sink.push(Diagnostic {
            rule,
            severity,
            path: PathBuf::new(),
            start: usize::from(reference.range.start()),
            end: usize::from(reference.range.end()),
            message: match reference.kind {
                ReferenceKind::Source => format!("{what} `{name}` does not exist"),
                _ => format!(
                    "{what} `{name}` is not in the project and is not a TeX Live {}",
                    what.to_lowercase()
                ),
            },
            fix: None,
            related: Vec::new(),
        });
    }
}

pub struct UnknownPackage;

impl Rule for UnknownPackage {
    fn id(&self) -> &'static str {
        "unknown-package"
    }

    fn default_severity(&self) -> Severity {
        Severity::Warning
    }

    fn description(&self) -> &'static str {
        "Report a `\\usepackage`, `\\RequirePackage`, `\\documentclass`, or `\\LoadClass` whose \
         package or class is neither a file of the project nor a name the TeX installation or \
         TeX Live provides. The rule needs to know which files the project contains: the \
         language server reports it once the editor has supplied a complete listing of the \
         directories TeX would search, and stays silent otherwise. The CLI reads the file \
         system for files it lints from disk, and accepts any name TeX's own search \
         (`TEXINPUTS`, `kpsewhich`) finds. Loads inside `\\IfFileExists` or a conditional \
         branch are not checked."
    }

    fn examples(&self) -> &'static [Example] {
        &[Example {
            caption: "A misspelled package name:",
            source: "\\documentclass{article}\n\\usepackage{amsmth}\n",
        }]
    }

    fn check_file(&self, ctx: &RuleContext<'_>, sink: &mut Vec<Diagnostic>) {
        report(
            ctx,
            self.id(),
            self.default_severity(),
            |kind| match kind {
                ReferenceKind::Package => Some("Package"),
                ReferenceKind::Class => Some("Class"),
                _ => None,
            },
            sink,
        );
    }
}

pub struct MissingFile;

impl Rule for MissingFile {
    fn id(&self) -> &'static str {
        "missing-file"
    }

    fn default_severity(&self) -> Severity {
        Severity::Warning
    }

    fn description(&self) -> &'static str {
        "Report an `\\input`, `\\include`, `\\subfile`, or `\\import` whose `.tex` file does not \
         exist. The rule needs to know which files the project contains: the language server \
         reports it once the editor has supplied a complete listing of the directories TeX \
         would search, and stays silent otherwise. The CLI reads the file system for files it \
         lints from disk, and accepts any file TeX's own search (`TEXINPUTS`, `kpsewhich`) \
         finds. Files with another extension are not \
         checked, since the build often writes them itself; neither are `\\InputIfFileExists`, \
         loads inside `\\IfFileExists` or a conditional branch, and documents that change \
         `\\input@path`."
    }

    fn examples(&self) -> &'static [Example] {
        &[Example {
            caption: "A chapter that was never written:",
            source: "\\documentclass{book}\n\\begin{document}\n\\include{chapters/results}\n\\end{document}\n",
        }]
    }

    fn check_file(&self, ctx: &RuleContext<'_>, sink: &mut Vec<Diagnostic>) {
        report(
            ctx,
            self.id(),
            self.default_severity(),
            |kind| (kind == ReferenceKind::Source).then_some("Input file"),
            sink,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linter::docs::demo_diagnostics_with;

    /// Lint `source` as `main.tex` in a project that holds exactly `files`.
    fn findings(source: &str, files: &[(&str, &str)]) -> Vec<(&'static str, String)> {
        demo_diagnostics_with(Path::new("main.tex"), source, files)
            .into_iter()
            .filter(|finding| matches!(finding.rule, "unknown-package" | "missing-file"))
            .map(|finding| (finding.rule, finding.message))
            .collect()
    }

    #[test]
    fn a_name_nobody_provides_is_reported() {
        assert_eq!(
            findings(
                "\\documentclass{artcle}\n\\usepackage{amsmath,amsmth}\n\\input{intor}\n\\include{chapters/one}\n\\subfile{sub/part}\n",
                &[("intro.tex", ""), ("mine.sty", "")],
            ),
            [
                (
                    "unknown-package",
                    "Class `artcle` is not in the project and is not a TeX Live class".to_owned()
                ),
                (
                    "unknown-package",
                    "Package `amsmth` is not in the project and is not a TeX Live package"
                        .to_owned()
                ),
                (
                    "missing-file",
                    "Input file `intor` does not exist".to_owned()
                ),
                (
                    "missing-file",
                    "Input file `chapters/one` does not exist".to_owned()
                ),
                (
                    "missing-file",
                    "Input file `sub/part` does not exist".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn project_files_and_distributed_names_are_found() {
        assert_eq!(
            findings(
                "\\documentclass{scrartcl}\n\\usepackage{mine,tikz,siunitx}\n\\usepackage{styles/house}\n\\input{intro}\n\\input{intro.tex}\n\\input{glyphtounicode}\n\\include{chapters/one}\n",
                &[
                    ("intro.tex", ""),
                    ("mine.sty", ""),
                    ("styles/house.sty", ""),
                    ("chapters/one.tex", "")
                ],
            ),
            []
        );
    }

    #[test]
    fn loads_written_to_tolerate_absence_and_build_outputs_are_not_judged() {
        assert_eq!(
            findings(
                "\\documentclass{article}\n\\IfFileExists{local.sty}{\\usepackage{local}}{}\n\\InputIfFileExists{draft}{}{}\n\\iftrue\\input{maybe}\\fi\n\\input{main.bbl}\n\\input{plots/figure.pgf}\n\\input{\\jobname.ind}\n\\includegraphics{nowhere}\n\\bibliography{refs}\n",
                &[],
            ),
            []
        );
    }
}
