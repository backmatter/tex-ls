//! Unresolved document commands, with optional spelling suggestions.
use super::{Example, Rule, RuleContext};
use crate::ast::{command_name, control_word_range};
use crate::linter::{Diagnostic, Severity};
use crate::project::{PackageEdgeKey, PackageKind, PackageTarget};
use crate::semantic::signature;
use crate::syntax::{SyntaxKind, SyntaxNode};
use std::collections::HashSet;

pub struct UnknownCommand;

impl Rule for UnknownCommand {
    fn id(&self) -> &'static str {
        "unknown-command"
    }
    fn description(&self) -> &'static str {
        "Report document commands absent from core or loaded-package metadata and scanned \
         definitions. This is a static check, not proof that TeX will reject the command. \
         It reports only when the whole document is known: the file belongs to one \
         document with a `\\documentclass`, every included file was read, and each loaded \
         class and package is either part of the bundled command metadata or a project \
         file. A fragment without its document, or a document that loads a package with \
         unknown commands, gets no findings. Package source files, definition bodies, and \
         carried code are skipped. Commands created dynamically by project packages may \
         require a `tex-ls skip unknown-command` comment. A unique close spelling gets a \
         suggestion; no automatic fix is offered."
    }
    fn examples(&self) -> &'static [Example] {
        &[Example {
            caption: "A misspelled list item:",
            source: "\\documentclass{article}\n\\begin{document}\n\\begin{itemize}\n\\tem First\n\\end{itemize}\n\\end{document}\n",
        }]
    }
    fn check_file(&self, ctx: &RuleContext<'_>, sink: &mut Vec<Diagnostic>) {
        if ctx.file_kind != crate::source::FileKind::Tex {
            return;
        }
        let contexts = tex_ls_parser::semantic::context::TokenListContexts::new(ctx.root);
        let sites = ctx.definition_sites();
        let commands: HashSet<_> = sites
            .iter()
            .filter(|site| site.kind == crate::semantic::DefSiteKind::Command)
            .map(|site| site.name.as_str())
            .collect();
        let edges = crate::project::package::collect_package_edges_with_roles(
            ctx.root,
            None,
            ctx.file_roles(),
        );
        let keys: Vec<_> = edges.iter().map(|edge| edge.key()).collect();
        let metadata = CommandMetadata::from_edges(&keys, |_| false);
        let mut ranges: Vec<_> = sites.iter().map(|site| site.range).collect();
        ranges.sort_by_key(|range| range.start());
        let mut index = 0;
        let mut definition_end = rowan::TextSize::new(0);
        for node in ctx
            .root
            .descendants()
            .filter(|node| node.kind() == SyntaxKind::COMMAND)
            .filter(|node| !contexts.contains(node.text_range()))
            .filter(|node| !ctx.is_operand_head(&node.clone().into()))
        {
            let inside_definition = node.text_range().end() <= definition_end;
            while index < ranges.len() && ranges[index].start() <= node.text_range().start() {
                definition_end = definition_end.max(ranges[index].end());
                index += 1;
            }
            if inside_definition {
                continue;
            }
            check_command(&node, ctx, &commands, &metadata, sink);
        }
    }
}

fn check_command(
    node: &SyntaxNode,
    ctx: &RuleContext<'_>,
    commands: &HashSet<&str>,
    metadata: &CommandMetadata,
    sink: &mut Vec<Diagnostic>,
) {
    let Some(name) = command_name(node) else {
        return;
    };
    if !name.bytes().all(|b| b.is_ascii_alphabetic())
        || commands.contains(name.as_str())
        || metadata.contains(&name)
        || ctx.user_definitions().command(&name).is_some()
        || is_carried_command(node)
    {
        return;
    }
    let Some(range) = control_word_range(node) else {
        return;
    };
    if ctx.in_expl3(usize::from(range.start())) {
        return;
    }
    let candidates: Vec<_> = [
        "item",
        "textbf",
        "textit",
        "emph",
        "section",
        "subsection",
        "begin",
        "end",
        "label",
        "ref",
        "cite",
        "documentclass",
        "usepackage",
        "include",
        "input",
        "author",
        "title",
        "date",
        "frac",
        "sqrt",
    ]
    .into_iter()
    .filter(|candidate| one_edit(&name, candidate))
    .collect();
    let suggestion = match candidates.as_slice() {
        [candidate] => format!("; did you mean `\\{candidate}`?"),
        _ => String::new(),
    };
    sink.push(Diagnostic {
        rule: "unknown-command",
        severity: Severity::Warning,
        path: Default::default(),
        start: range.start().into(),
        end: range.end().into(),
        message: format!("Unknown command `\\{name}`{suggestion}"),
        fix: None,
        related: Vec::new(),
    });
}

/// Completion metadata knows names from packages that a document may not load.
/// Keep that vocabulary separate from the names available to this lint check.
struct CommandMetadata {
    packages: HashSet<String>,
    /// Whether the loads name a document class and only packages whose commands
    /// are known. Without that, a name missing here may still be defined.
    complete: bool,
}

impl CommandMetadata {
    /// `is_source` tells whether a load target is a project file. Its definitions
    /// are scanned, so it needs no bundled vocabulary.
    fn from_edges<'a>(
        edges: impl IntoIterator<Item = &'a PackageEdgeKey>,
        is_source: impl Fn(&std::path::Path) -> bool,
    ) -> Self {
        let cwl = signature::cwl();
        let mut loaded = Vec::new();
        let mut complete = true;
        let mut has_class = false;
        for edge in edges {
            let key = match &edge.target {
                PackageTarget::Path(path) => path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(|stem| (path, stem)),
                PackageTarget::Dynamic => None,
            };
            let Some((path, stem)) = key else {
                complete = false;
                continue;
            };
            has_class |= edge.kind == PackageKind::DocumentClass;
            let key = match edge.kind {
                PackageKind::DocumentClass
                | PackageKind::LoadClass
                | PackageKind::LoadClassWithOptions => format!("class-{stem}"),
                PackageKind::UsePackage | PackageKind::RequirePackage => stem.to_owned(),
            };
            complete &= cwl.has_package(&key) || is_source(path);
            loaded.push(key);
        }
        Self {
            packages: cwl
                .available_packages(loaded.iter().map(String::as_str))
                .into_iter()
                .map(str::to_owned)
                .collect(),
            complete: complete && has_class,
        }
    }

    fn contains(&self, name: &str) -> bool {
        let providers = signature::cwl().command_packages(name);
        if !providers.is_empty() {
            return providers
                .iter()
                .any(|package| self.packages.contains(*package));
        }
        signature::builtin().command(name).is_some()
            || crate::semantic::math::command_glyph(name).is_some()
    }
}

/// Decide the findings against the package loads of the whole document.
///
/// A missing name is a finding only when nothing else could define it:
/// `whole_document` says that `edges` are the loads of the one document this
/// file belongs to and that every file it includes was read, and each loaded
/// package is either bundled vocabulary or a project file (`is_source`).
/// Otherwise the findings are dropped: this check makes no claim it cannot support.
pub fn suppress_from_packages<'a>(
    findings: &mut Vec<Diagnostic>,
    source: &str,
    edges: impl IntoIterator<Item = &'a PackageEdgeKey>,
    whole_document: bool,
    is_source: impl Fn(&std::path::Path) -> bool,
) {
    let metadata = CommandMetadata::from_edges(edges, is_source);
    let decidable = whole_document && metadata.complete;
    findings.retain(|d| {
        d.rule != "unknown-command"
            || (decidable
                && source
                    .get(d.start..d.end)
                    .and_then(|s| s.strip_prefix('\\'))
                    .is_none_or(|name| !metadata.contains(name)))
    });
}

fn is_carried_command(node: &SyntaxNode) -> bool {
    if node.ancestors().skip(1).any(|ancestor| {
        ancestor.kind() == SyntaxKind::COMMAND
            && command_name(&ancestor).is_some_and(|name| {
                crate::semantic::define::is_definition_command(&name)
                    || signature::builtin().command(&name).is_none()
            })
    }) {
        return true;
    }
    let mut previous = node.prev_sibling_or_token();
    while let Some(element) = previous {
        if !matches!(
            element.kind(),
            SyntaxKind::WHITESPACE | SyntaxKind::NEWLINE | SyntaxKind::COMMENT
        ) {
            return element
                .as_node()
                .and_then(command_name)
                .is_some_and(|name| {
                    matches!(
                        name.as_str(),
                        "string"
                            | "noexpand"
                            | "meaning"
                            | "show"
                            | "ifdefined"
                            | "let"
                            | "futurelet"
                    )
                });
        }
        previous = element.prev_sibling_or_token();
    }
    false
}

fn one_edit(left: &str, right: &str) -> bool {
    let (a, b) = (left.as_bytes(), right.as_bytes());
    if a.len().abs_diff(b.len()) > 1 || a == b {
        return false;
    }
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    if a.len() < b.len() {
        return a[prefix..] == b[prefix + 1..];
    }
    if a.len() > b.len() {
        return a[prefix + 1..] == b[prefix..];
    }
    a[prefix + 1..] == b[prefix + 1..]
        || (prefix + 1 < a.len()
            && a[prefix] == b[prefix + 1]
            && a[prefix + 1] == b[prefix]
            && a[prefix + 2..] == b[prefix + 2..])
}

/// A loaded source can define a name that was unknown in isolation.
/// Accepting extra names is conservative: this check makes no absence claims.
pub fn suppress_defined<'a>(
    findings: &mut Vec<Diagnostic>,
    source: &str,
    names: impl IntoIterator<Item = &'a str>,
) {
    let names: std::collections::HashSet<_> = names.into_iter().collect();
    findings.retain(|d| {
        d.rule != "unknown-command"
            || source
                .get(d.start..d.end)
                .and_then(|s| s.strip_prefix('\\'))
                .is_none_or(|name| !names.contains(name))
    });
}

#[cfg(test)]
mod common_documents;

#[cfg(test)]
mod tests {
    use super::*;
    fn findings(source: &str) -> Vec<Diagnostic> {
        crate::linter::check_document(
            std::path::Path::new("main.tex"),
            source,
            crate::parser::LatexFlavor::Document,
            &Default::default(),
        )
        .into_iter()
        .filter(|d| d.rule == "unknown-command")
        .collect()
    }
    /// The findings for `body` in a complete article.
    fn article(body: &str) -> Vec<Diagnostic> {
        findings(&format!("\\documentclass{{article}}\n{body}"))
    }
    #[test]
    fn typos_and_known_names() {
        assert_eq!(
            article("\\begin{itemize}\n\\tem First\n\\end{itemize}").len(),
            1
        );
        assert_eq!(article("\\textfb{hello}").len(), 1);
        assert!(article("\\item First \\emph{hello}").is_empty());
        assert_eq!(article("\\mycustommacro").len(), 1);
        assert_eq!(article("{\\tem First}").len(), 1);
        assert_eq!(article("\\firstunknown\\secondunknown").len(), 2);
        assert!(article("\\string\\tem").is_empty());
        assert!(article("\\newcommand{\\tem}{x}\n\\tem").is_empty());
        assert!(article("\\newcommand{\\foo}{\\tem}").is_empty());
        assert!(article("\\begin{verbatim}\n\\tem\n\\end{verbatim}").is_empty());
        assert!(article("% tex-ls-lint skip unknown-command: intentional\n\\tem").is_empty());
    }

    #[test]
    fn only_a_whole_document_with_known_vocabulary_is_judged() {
        for source in [
            // A fragment: its document, and so its packages, are not known.
            "\\tem",
            "\\section{Intro}\n\\tem",
            "\\usepackage{amsmath}\n\\tem",
            // Another file may define the name.
            "\\documentclass{article}\n\\input{macros}\n\\tem",
            "\\documentclass{article}\n\\include{chapter}\n\\tem",
            // The commands of this class or package are not bundled.
            "\\documentclass{somelocalclass}\n\\tem",
            "\\documentclass{article}\n\\usepackage{somelocalpackage}\n\\tem",
            "\\documentclass{article}\n\\usepackage{amsmath,somelocalpackage}\n\\tem",
            "\\documentclass{article}\n\\usepackage{\\chosenpackage}\n\\tem",
        ] {
            assert!(findings(source).is_empty(), "{source}");
        }
        assert_eq!(
            article("\\usepackage{amsmath,graphicx}\n\\tem").len(),
            1,
            "known packages keep the document decidable"
        );
    }

    #[test]
    fn project_packages_count_as_known_vocabulary() {
        let source = "\\documentclass{article}\n\\usepackage{house}\n\\tem";
        let edges =
            crate::project::collect_package_edge_keys(&crate::parser::parse(source).syntax(), None);
        let finding = article("\\tem");
        for (whole_document, is_source, kept) in
            [(true, true, 1), (true, false, 0), (false, true, 0)]
        {
            let mut result = finding.clone();
            // The finding's range is relative to `article("\\tem")`, which has
            // the same prefix length as a source without the package line.
            suppress_from_packages(
                &mut result,
                "\\documentclass{article}\n\\tem",
                &edges,
                whole_document,
                |path| is_source && path == std::path::Path::new("house.sty"),
            );
            assert_eq!(result.len(), kept, "{whole_document} {is_source}");
        }
    }

    #[test]
    fn a_package_provides_what_it_loads() {
        for source in [
            // amsmath loads amsbsy, amstext and amsopn.
            "\\documentclass{article}\n\\usepackage{amsmath}\n$\\boldsymbol{x} \\text{a} \\operatorname{f}$",
            // The beamer class loads its theme and overlay layers.
            "\\documentclass{beamer}\n\\usetheme{Madrid}\n\\usecolortheme{dove}\n\\usefonttheme{serif}\n\\useinnertheme{circles}\n\\useoutertheme{infolines}\n\\setbeamertemplate{navigation symbols}{}\n\\frametitle{T}\\pause",
            // Kernel commands kept from plain TeX and LaTeX 2.09.
            "\\documentclass{article}\n\\centerline{x} {\\bf b} {\\it i} {\\rm r} {\\tt t} {\\sc s}",
            // tikz loads pgffor and pgfkeys; libraries arrive by command.
            "\\documentclass{article}\n\\usepackage{tikz}\n\\usetikzlibrary{calc}\n\\foreach \\x in {1,2} {\\pgfkeys{/a=1}}\n\\tikzset{x/.style={}}",
            // An option may load another package.
            "\\documentclass{article}\n\\usepackage[table]{xcolor}\n\\rowcolor{red}",
            "\\documentclass{article}\n\\usepackage{subcaption}\n\\captionsetup{font=small}\n\\subcaption{a}",
            "\\documentclass{article}\n\\usepackage{subfiles}\n\\subfile{chapter}",
        ] {
            let found = findings(source);
            assert!(found.is_empty(), "{source}: {found:?}");
        }
    }

    #[test]
    fn cross_file_definition_suppresses_hint() {
        let source = "\\documentclass{article}\n\\tem";
        let mut result = findings(source);
        assert_eq!(result.len(), 1);
        suppress_defined(&mut result, source, ["tem"]);
        assert!(result.is_empty());
    }

    #[test]
    fn local_declarations_without_parser_signatures_are_known() {
        for source in [
            "\\newif\\iflocalflag\n\\localflagtrue\n\\localflagfalse\n",
            "\\let\\localalias=\\textbf\n\\localalias{x}\n",
            "\\newlength{\\locallength}\n\\locallength\n",
        ] {
            assert!(article(source).is_empty(), "{source}");
        }
    }

    #[test]
    fn literal_definition_bodies_are_skipped_without_hiding_later_unknown_commands() {
        for definer in [
            "csdef",
            "csgdef",
            "csedef",
            "csxdef",
            "protected@csedef",
            "protected@csxdef",
        ] {
            for parameters in ["#1", "#1#2", "#1stop", "#1 #2", "#1% comment\n#2"] {
                let source = format!(
                    "\\documentclass{{article}}\n\\usepackage{{etoolbox}}\n\\makeatletter\n\\{definer}{{defined}}{parameters}{{\\unknowninside}}\n\\defined{{x}}\n\\unknownoutside\n"
                );
                let diagnostics = findings(&source);
                assert_eq!(diagnostics.len(), 1, "{source}: {diagnostics:?}");
                assert_eq!(
                    &source[diagnostics[0].start..diagnostics[0].end],
                    "\\unknownoutside",
                    "{source}"
                );
            }
        }
    }

    #[test]
    fn completion_metadata_requires_a_loaded_provider() {
        for (name, package) in [
            ("ce", "mhchem"),
            ("SI", "siunitx"),
            ("cref", "cleveref"),
            ("includegraphics", "graphicx"),
            ("textcolor", "xcolor"),
            ("DeclareMathOperator", "amsmath"),
            ("text", "amsmath"),
            ("captionsetup", "caption"),
            ("pgfkeys", "tikz"),
            ("hdashline", "arydshln"),
        ] {
            let command = format!("\\{name}");
            assert_eq!(article(&command).len(), 1, "{command}");
            assert!(
                article(&format!("\\usepackage{{{package}}}\n{command}")).is_empty(),
                "{package}: {command}"
            );
            assert_eq!(
                article(&format!("\\usepackage{{xspace}}\n{command}")).len(),
                1,
                "unrelated package: {command}"
            );
        }
        assert!(findings("\\documentclass{beamer}\n\\frametitle{Title}\n\\pause").is_empty());
        for source in [
            "\\usepackage{% comment,ignored\n mhchem}\n\\ce{H2O}",
            "\\usepackage{mhchem% trailing\r\n}\n\\ce{H2O}",
            "\\usepackage{xspace,% between\n mhchem}\n\\ce{H2O}",
            "\\usepackage{mh% continued\n  chem}\n\\ce{H2O}",
        ] {
            assert!(article(source).is_empty(), "{source}");
        }
        assert_eq!(article("\\pause").len(), 1);
        assert!(
            findings("\\documentclass{book}\n\\frontmatter\n\\mainmatter\n\\backmatter").is_empty()
        );
        assert_eq!(
            article("\\frontmatter\n\\mainmatter\n\\backmatter").len(),
            3
        );
        assert!(article("\\ifx\\relax\\relax\\fi\n$\\alpha+\\beta$\n\\textbf{x}").is_empty());
    }

    #[test]
    fn local_definition_wins_over_unloaded_metadata() {
        assert!(article("\\newcommand{\\ce}[1]{#1}\n\\ce{x}").is_empty());
        let findings = article("\\DeclareMathOperator{\\localop}{value}\n$\\localop$\n");
        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains("\\DeclareMathOperator"));
    }
}
