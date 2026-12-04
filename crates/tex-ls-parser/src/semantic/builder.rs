//! Build the per-file label/reference model from the CST.
//!
//! A single whole-tree walk (mirror of `project::collect_include_edges`)
//! collects `\label{…}` definitions, literal `label` options from curated
//! environments, and the reference-command family, then a flat `resolve` pass
//! matches refs to defs by name. Labels live in one document-global namespace,
//! so there is no scope walk—resolution is a flat name match, not a scope-chain
//! resolution.

use std::collections::HashSet;

use smol_str::SmolStr;

use rowan::{NodeOrToken, TextRange, TextSize};

use crate::ast::{AstNode, Group, Optional, child, command_name, nth_group, nth_group_inner};
use crate::declarations::ResolvedDeclarations;
use crate::semantic::label::{CitationRef, ColorDef, GlossaryDef, LabelDef, LabelRef};
use crate::semantic::pkgmeta;
use crate::semantic::roles::*;
use crate::semantic::{SemanticModel, Signatures};
use crate::syntax::{SyntaxKind, SyntaxNode};

pub fn build(root: &SyntaxNode) -> SemanticModel {
    build_with_declarations(root, &ResolvedDeclarations::default())
}

/// Build the semantic model while honoring project-declared key aliases.
pub fn build_with_declarations(
    root: &SyntaxNode,
    declared: &ResolvedDeclarations,
) -> SemanticModel {
    build_with_declarations_and_sites(root, declared, &super::scan_definition_sites(root))
}

pub fn build_with_declarations_and_sites(
    root: &SyntaxNode,
    declared: &ResolvedDeclarations,
    sites: &[super::DefSite],
) -> SemanticModel {
    let operands = super::context::PrimitiveOperandContexts::from_definition_sites(root, sites);
    build_with_declarations_and_operands(root, declared, &operands)
}

pub fn build_with_declarations_and_operands(
    root: &SyntaxNode,
    declared: &ResolvedDeclarations,
    operands: &super::context::PrimitiveOperandContexts,
) -> SemanticModel {
    let mut model = SemanticModel::default();
    let signatures = Signatures::new(declared.as_db());
    let contexts = super::context::TokenListContexts::new(root);
    // Wrapper definitions whose meaning the declarations carry: their computed
    // key is explained by the uses, and an unbraced definition's head is no use.
    let wrappers: Vec<_> = if declared.command_names().next().is_some() {
        super::define::wrappers::scan_wrapper_definitions(root)
            .into_iter()
            .filter(|def| {
                def.decl.is_some() && declared.command_decl(&def.name) == def.decl.as_ref()
            })
            .collect()
    } else {
        Vec::new()
    };
    let explained: Vec<TextRange> = wrappers.iter().map(|def| def.body).collect();
    let ended = document_end(root);
    for node in root.descendants() {
        // TeX stops reading at `\end{document}`; nodes come in source order.
        if ended.is_some_and(|end| node.text_range().start() >= end) {
            break;
        }
        if contexts.contains(node.text_range()) {
            continue;
        }
        if node.kind() == SyntaxKind::BEGIN {
            if let Some(sig) = signatures.environment_at(&node)
                && sig.label_key
                && let Some(optional) = child::<Optional>(&node)
                && let Some(label) = option_label(&optional)
            {
                model.labels.push(label);
            }
            continue;
        }
        if node.kind() != SyntaxKind::COMMAND || operands.contains_head(&node) {
            continue;
        }
        let command = node;
        let Some(name) = command_name(&command) else {
            continue;
        };
        // Recorded before the key-collecting arms below, and independently of
        // them: an alias whose first group holds no extractable key still takes a
        // key argument, and the name-based gates must see it.
        if let Some(target) = declared.command_like(&name)
            && key_argument_command(target)
        {
            model
                .declared_key_commands
                .insert(SmolStr::new(name.as_str()));
        }

        if wrappers
            .iter()
            .any(|def| def.head == Some(command.text_range()))
        {
            continue;
        }
        if collect_key_command(&mut model, &command, &name, declared, &explained) {
            continue;
        } else if name == "hyperref" {
            collect_hyperref_target(&mut model, &command, &explained);
        } else if pkgmeta::provides_kind(&name).is_some() {
            // Package/class self-identification — first `\Provides…` wins (a file
            // identifies itself once).
            if model.provides.is_none()
                && let Some(decl) = pkgmeta::provides_from_command(&command)
            {
                model.provides = Some(decl);
            }
        } else if name == "NeedsTeXFormat" {
            if model.needs_format.is_none()
                && let Some(decl) = pkgmeta::needs_format_from_command(&command)
            {
                model.needs_format = Some(decl);
            }
        } else if name == "DeclareOption"
            && let Some(decl) = pkgmeta::option_from_command(&command)
        {
            model.options.push(decl);
        }
    }

    model.include_only = include_only(root);
    resolve(&mut model);
    model
}

/// Where TeX stops reading the file: after the first `\end{document}` that is
/// not inside a group (`\StopEventually{\end{document}}` or a definition
/// body only mention it). A file read by `\input` may end its parent's
/// document, so the `\begin` need not be in this file. A `.dtx` file is read
/// again by its driver's `\DocInput`, so its driver's `\end{document}` ends
/// nothing.
fn document_end(root: &SyntaxNode) -> Option<TextSize> {
    let end = root
        .descendants()
        .filter(|node| node.kind() == SyntaxKind::END)
        .find(|end| {
            crate::ast::environment_name(end).as_deref() == Some("document")
                && !end.ancestors().any(|node| node.kind() == SyntaxKind::GROUP)
        })?;
    let docstrip = root
        .descendants_with_tokens()
        .any(|element| matches!(element.kind(), SyntaxKind::DOC_MARGIN | SyntaxKind::GUARD));
    (!docstrip).then(|| end.text_range().end())
}

/// `\hyperref[key]{text}` links to a label like `\ref` does. The other form,
/// `\hyperref{url}{category}{name}{text}`, names no label.
fn collect_hyperref_target(
    model: &mut SemanticModel,
    command: &SyntaxNode,
    explained: &[TextRange],
) {
    let Some(optional) = command
        .children()
        .take_while(|node| node.kind() != SyntaxKind::GROUP)
        .find(|node| node.kind() == SyntaxKind::OPTIONAL)
    else {
        return;
    };
    let text = optional.text().to_string();
    let Some(inner) = text
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return;
    };
    let key = inner.trim();
    if key.is_empty() {
        return;
    }
    if key.contains(['#', '\\']) {
        if !explained
            .iter()
            .any(|body| body.contains_range(command.text_range()))
        {
            model.ref_patterns.push(SmolStr::new(key));
        }
        return;
    }
    let offset = 1 + (inner.len() - inner.trim_start().len());
    let start = optional.text_range().start() + TextSize::from(offset as u32);
    model.refs.push(LabelRef {
        name: SmolStr::new(key),
        command: crate::semantic::label::RefCommand::Ref,
        range: command.text_range(),
        key_range: TextRange::at(start, TextSize::from(key.len() as u32)),
        resolved: false,
    });
}

/// Extract semantic keys according to the shared role of each required argument.
fn collect_key_command(
    model: &mut SemanticModel,
    command: &SyntaxNode,
    name: &str,
    declared: &ResolvedDeclarations,
    explained: &[TextRange],
) -> bool {
    let mut recognized = false;
    for index in 0..command
        .children()
        .filter(|node| node.kind() == SyntaxKind::GROUP)
        .count()
    {
        let Some(kind) = declared.command_key_role(name, index) else {
            continue;
        };
        recognized = true;
        let Some((inner_range, inner)) = nth_group_inner(command, index) else {
            // The key is computed (`\label{#1}` in a macro body): keep it as
            // written, so a checker knows that not every key can be listed.
            if explained
                .iter()
                .any(|body| body.contains_range(command.text_range()))
            {
                continue;
            }
            let patterns = match kind {
                ArgumentRole::Label => &mut model.label_patterns,
                ArgumentRole::Reference(_) => &mut model.ref_patterns,
                _ => continue,
            };
            if let Some(group) = nth_group(command, index) {
                let text = group.text().to_string();
                let key = text.strip_prefix('{').unwrap_or(&text);
                patterns.push(SmolStr::new(key.strip_suffix('}').unwrap_or(key).trim()));
            }
            continue;
        };
        if matches!(kind, ArgumentRole::Citation(CiteCommand::Nocite))
            && inner.trim() == "*"
            && declared.command_key_prefix(name).is_empty()
        {
            model.nocite_all = true;
            continue;
        }

        let split = match kind {
            ArgumentRole::Reference(kind) => kind.is_key_list(),
            ArgumentRole::Citation(_) => true,
            _ => false,
        };
        for (key, key_range) in key_spans(&inner, inner_range, split) {
            let prefix = declared.command_key_prefix(name);
            if !prefix.is_empty() && !crate::declarations::is_literal_key_suffix(key) {
                // The wrapper builds a key this model cannot spell. Record it as
                // computed (the trailing `#` marks it so), so the document's
                // labels or references are not taken to be listed in full.
                match kind {
                    ArgumentRole::Label => {
                        model.label_patterns.push(format!("{prefix}{key}#").into())
                    }
                    ArgumentRole::Reference(_) => {
                        model.ref_patterns.push(format!("{prefix}{key}#").into())
                    }
                    _ => {}
                }
                continue;
            }
            let key = if prefix.is_empty() {
                SmolStr::new(key)
            } else {
                format!("{prefix}{key}").into()
            };
            let definition_range = nth_group(command, index).map_or_else(
                || command.text_range(),
                |group| TextRange::new(command.text_range().start(), group.text_range().end()),
            );
            match kind {
                ArgumentRole::BibliographyItem => model.bibitems.push(crate::semantic::BibItem {
                    name: key,
                    range: definition_range,
                    key_range,
                }),
                ArgumentRole::Label => model.labels.push(LabelDef {
                    name: key,
                    range: definition_range,
                    key_range,
                    referenced: false,
                }),
                ArgumentRole::Reference(command_kind) => model.refs.push(LabelRef {
                    name: key,
                    command: command_kind,
                    range: command.text_range(),
                    key_range,
                    resolved: false,
                }),
                ArgumentRole::GlossaryDefinition(kind) => model.glossary_defs.push(GlossaryDef {
                    key,
                    kind,
                    range: definition_range,
                    key_range,
                }),
                ArgumentRole::ColorDefinition(kind) => model.color_defs.push(ColorDef {
                    name: key,
                    kind,
                    range: definition_range,
                    key_range,
                }),
                ArgumentRole::GlossaryUse => {
                    model.glossary_uses.push(crate::semantic::GlossaryUse {
                        key,
                        range: command.text_range(),
                        key_range,
                    })
                }
                ArgumentRole::Citation(_) => model.citations.push(CitationRef {
                    name: key,
                    command: SmolStr::new(name),
                    range: command.text_range(),
                    key_range,
                }),
            }
        }
    }
    recognized
}

/// The final top-level `label` entry in an environment options bracket, when its
/// value is a flat literal. Key-value processors apply repeated keys in order, so
/// a later dynamic or empty `label` must also clear an earlier literal rather than
/// leave a definition the source no longer proves.
fn option_label(optional: &Optional) -> Option<LabelDef> {
    let syntax = optional.syntax();
    let base = usize::from(syntax.text_range().start());
    let source = syntax.text().to_string();
    let mut entry_start = base;
    let mut close = None;
    let mut boundaries = Vec::new();

    for element in syntax.children_with_tokens() {
        match element {
            NodeOrToken::Token(token) if token.kind() == SyntaxKind::L_BRACKET => {
                entry_start = usize::from(token.text_range().end());
            }
            NodeOrToken::Token(token) if token.kind() == SyntaxKind::R_BRACKET => {
                close = Some(usize::from(token.text_range().start()));
                break;
            }
            // Nested groups are child nodes, so commas in their text never reach
            // this direct-token stream. A control sequence is a child node too.
            NodeOrToken::Token(token) if token.kind() == SyntaxKind::WORD => {
                let token_start = usize::from(token.text_range().start());
                boundaries.extend(
                    token
                        .text()
                        .match_indices(',')
                        .map(|(i, _)| token_start + i),
                );
            }
            _ => {}
        }
    }

    let close = close?;
    let mut label = None;
    for entry_end in boundaries.into_iter().chain(std::iter::once(close)) {
        match option_label_entry(syntax, &source, base, entry_start, entry_end) {
            LabelEntry::Other => {}
            LabelEntry::Unknown => label = None,
            LabelEntry::Literal(found) => label = Some(found),
        }
        entry_start = entry_end + 1;
    }
    label
}

enum LabelEntry {
    Other,
    /// A `label` key whose value is empty, malformed, or not statically literal.
    Unknown,
    Literal(LabelDef),
}

/// Classify one top-level comma-delimited option entry. The source slices are
/// exact because every boundary comes from the `OPTIONAL` node's own direct token
/// stream; nested brace groups remain whole child nodes.
fn option_label_entry(
    optional: &SyntaxNode,
    source: &str,
    base: usize,
    start: usize,
    end: usize,
) -> LabelEntry {
    let Some((entry, entry_start, entry_end)) = trimmed_source(source, base, start, end) else {
        return LabelEntry::Other;
    };
    let equals = optional
        .children_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| token.kind() == SyntaxKind::WORD)
        .find_map(|token| {
            let token_start = usize::from(token.text_range().start());
            token
                .text()
                .match_indices('=')
                .map(|(i, _)| token_start + i)
                .find(|offset| entry_start <= *offset && *offset < entry_end)
        });
    let Some(equals) = equals else {
        return if entry.trim() == "label" {
            LabelEntry::Unknown
        } else {
            LabelEntry::Other
        };
    };
    if source_slice(source, base, entry_start, equals).trim() != "label" {
        return LabelEntry::Other;
    }
    let Some((_, value_start, value_end)) = trimmed_source(source, base, equals + 1, entry_end)
    else {
        return LabelEntry::Unknown;
    };
    let value_range = TextRange::new(
        TextSize::from(value_start as u32),
        TextSize::from(value_end as u32),
    );

    let mut nodes = optional
        .children()
        .filter(|node| ranges_overlap(node.text_range(), value_range));
    let first_node = nodes.next();
    if nodes.next().is_some() {
        return LabelEntry::Unknown;
    }
    let (name, key_range) = match first_node {
        Some(node) if node.text_range() == value_range => {
            let Some(group) = Group::cast(node) else {
                return LabelEntry::Unknown;
            };
            let Some((inner_range, inner)) = group.inner() else {
                return LabelEntry::Unknown;
            };
            let Some((key, key_range)) = key_spans(&inner, inner_range, false).into_iter().next()
            else {
                return LabelEntry::Unknown;
            };
            (SmolStr::from(key), key_range)
        }
        Some(_) => return LabelEntry::Unknown,
        None => {
            let dynamic = optional
                .children_with_tokens()
                .filter_map(NodeOrToken::into_token)
                .filter(|token| ranges_overlap(token.text_range(), value_range))
                .any(|token| matches!(token.kind(), SyntaxKind::COMMENT | SyntaxKind::HASH));
            if dynamic {
                return LabelEntry::Unknown;
            }
            (
                SmolStr::from(source_slice(source, base, value_start, value_end)),
                value_range,
            )
        }
    };

    LabelEntry::Literal(LabelDef {
        name,
        range: TextRange::new(
            TextSize::from(entry_start as u32),
            TextSize::from(entry_end as u32),
        ),
        key_range,
        referenced: false,
    })
}

fn source_slice(source: &str, base: usize, start: usize, end: usize) -> &str {
    &source[start - base..end - base]
}

/// Trim a source subrange and return its text plus absolute byte bounds.
fn trimmed_source(
    source: &str,
    base: usize,
    start: usize,
    end: usize,
) -> Option<(&str, usize, usize)> {
    let segment = source_slice(source, base, start, end);
    let (trimmed, lo, hi) = trimmed_span(segment)?;
    Some((trimmed, start + lo, start + hi))
}

fn ranges_overlap(left: TextRange, right: TextRange) -> bool {
    left.start() < right.end() && right.start() < left.end()
}

/// Whether `name` is a command whose arguments hold opaque keys, identifiers, or
/// text rather than typeset math — the `\label`/`\ref`/`\cite`/`\gls`/color
/// families plus `\tag` (amsmath, text content) and `\hyperref` (key plus link
/// text). The union of the family predicates above, kept here so the name sets
/// stay single-sourced; shared with the linter's key-argument gate
/// (`crate::linter::rules::in_key_argument`), which uses it to keep identifier
/// keys like `\label{eq:thing_max}` out of the math-shape rules' scope.
pub fn key_argument_command(name: &str) -> bool {
    key_argument_role(name, 0).is_some()
        || file_role(name).is_some()
        || matches!(name, "tag" | "hyperref")
        || ref_command(name).is_some()
        || cite_command(name).is_some()
        || is_glossary_ref_command(name)
        || glossary_definer(name).is_some()
        || color_definer(name).is_some()
}

/// Split a group's inner text into keys paired with their precise byte ranges in
/// the source. When `split` (key-list commands, citations), keys are comma-
/// separated; otherwise the whole inner is one key (`\label`, single-key refs).
/// Surrounding whitespace is trimmed (TeX ignores it around these keys) and empty
/// keys are dropped. `inner_range` is the byte span of `inner`, so each key's range
/// is sliced off it by byte offset, including multibyte whitespace.
fn key_spans(inner: &str, inner_range: TextRange, split: bool) -> Vec<(&str, TextRange)> {
    let base = inner_range.start();
    if split {
        return crate::syntax::comma_separated_spans(inner, base).collect();
    }
    let mut out = Vec::new();
    if let Some((key, lo, hi)) = trimmed_span(inner) {
        out.push((key, key_range(base, lo, hi)));
    }
    out
}

/// The trimmed key of `segment` with its start/end byte offsets *within* `segment`,
/// or `None` when the segment is empty after trimming.
fn trimmed_span(segment: &str) -> Option<(&str, usize, usize)> {
    let key = segment.trim();
    if key.is_empty() {
        return None;
    }
    let lo = segment.len() - segment.trim_start().len();
    Some((key, lo, lo + key.len()))
}

/// Build a [`TextRange`] from `base` plus byte offsets `lo`/`hi`.
fn key_range(base: TextSize, lo: usize, hi: usize) -> TextRange {
    TextRange::new(
        base + TextSize::from(lo as u32),
        base + TextSize::from(hi as u32),
    )
}

/// Flat name-match resolution, indexed by name so duplicate definitions and
/// references remain linear in their combined count.
fn resolve(model: &mut SemanticModel) {
    let label_names: HashSet<_> = model
        .labels
        .iter()
        .map(|label| label.name.clone())
        .collect();
    let mut referenced_names = HashSet::new();
    for reference in &mut model.refs {
        reference.resolved = label_names.contains(&reference.name);
        if reference.resolved {
            referenced_names.insert(reference.name.clone());
        }
    }
    for label in &mut model.labels {
        label.referenced = referenced_names.contains(&label.name);
    }
}

#[cfg(test)]
mod tests {
    use crate::parser::parse;
    use crate::syntax::SyntaxNode;

    use super::{CiteCommand, build, build_with_declarations, cite_command};

    fn model(src: &str) -> crate::semantic::SemanticModel {
        build(&SyntaxNode::new_root(parse(src).green))
    }

    #[test]
    fn declared_key_wrappers_keep_canonical_identities_and_source_suffix_spans() {
        let declared: crate::declarations::Declarations = serde_json::from_str(
            r#"{"commands":{
            "defkey":{"like":"label","argument-index":1,"prefix":"sec:"},
            "usekey":{"like":"cref","argument-index":1,"prefix":"sec:"},
            "defgloss":{"like":"newglossaryentry","argument-index":1,"prefix":"term:"},
            "usegloss":{"like":"gls","prefix":"term:"}
        }}"#,
        )
        .unwrap();
        let declared = declared.resolve().unwrap();
        let source = r"\defkey{ignored}{intro}\usekey{ignored}{intro, next}\defgloss{ignored}{word}\usegloss{word}\usekey{ignored}{\dynamic}\usekey{ignored}{active~}\usekey{ignored}{align&}\usekey{ignored}{escape^}\usekey{ignored}{$math$}";
        let root = crate::parser::parse(source).syntax();
        let model = build_with_declarations(&root, &declared);
        assert_eq!(model.labels()[0].name, "sec:intro");
        assert_eq!(
            &source[usize::from(model.labels()[0].key_range.start())
                ..usize::from(model.labels()[0].key_range.end())],
            "intro"
        );
        assert_eq!(
            &source[usize::from(model.labels()[0].range.start())
                ..usize::from(model.labels()[0].range.end())],
            r"\defkey{ignored}{intro}"
        );
        assert_eq!(
            model
                .refs()
                .iter()
                .map(|site| site.name.as_str())
                .collect::<Vec<_>>(),
            ["sec:intro", "sec:next"]
        );
        assert_eq!(model.glossary_defs()[0].key, "term:word");
        assert_eq!(model.glossary_uses()[0].key, "term:word");
        assert_eq!(
            crate::parser::parse_with_declarations(
                source,
                crate::parser::LexConfig::default(),
                &declared
            )
            .green,
            crate::parser::parse(source).green
        );
    }

    #[test]
    fn prefixed_nocite_star_is_a_literal_key_not_a_project_wildcard() {
        let declared: crate::declarations::Declarations = serde_json::from_str(
            r#"{"commands":{
            "localnocite":{"like":"nocite","prefix":"ns:"},
            "allnocite":{"like":"nocite"}
        }}"#,
        )
        .unwrap();
        let declared = declared.resolve().unwrap();
        let prefixed = build_with_declarations(
            &crate::parser::parse(r"\localnocite{*}").syntax(),
            &declared,
        );
        assert!(!prefixed.nocite_all);
        assert_eq!(prefixed.citations()[0].name, "ns:*");
        let wildcard =
            build_with_declarations(&crate::parser::parse(r"\allnocite{*}").syntax(), &declared);
        assert!(wildcard.nocite_all);
        assert!(wildcard.citations().is_empty());
    }

    #[test]
    fn primitive_operands_do_not_create_keys_but_leftover_groups_still_execute() {
        let source = concat!(
            "\\let\\copy\\label{fake-label}\\label{real-label}",
            "\\meaning\\ref{fake-ref}\\ref{real-ref}",
            "\\show\\cite{fake-cite}\\cite{real-cite}",
            "\\noexpand\\gls{fake-glossary}\\gls{real-glossary}",
            "\\let\\copy\\ref{\\ref{nested-ref}}",
            "\\ifx a\\ref{compared-ref}\\fi",
        );
        let model = model(source);
        assert_eq!(model.labels().len(), 1);
        assert_eq!(model.labels()[0].name, "real-label");
        assert_eq!(
            model
                .refs()
                .iter()
                .map(|site| site.name.as_str())
                .collect::<Vec<_>>(),
            ["real-ref", "nested-ref"]
        );
        assert_eq!(model.citations().len(), 1);
        assert_eq!(model.citations()[0].name, "real-cite");
        assert_eq!(model.glossary_uses().len(), 1);
        assert_eq!(model.glossary_uses()[0].key, "real-glossary");
    }

    #[test]
    fn nothing_after_the_document_end_is_collected() {
        let ended = model(
            "\\begin{document}\n\\label{a}\\ref{a}\n\\end{document}\n\
             Notes: \\label{a} quotes \\label{b} and \\ref{c}.\n",
        );
        let labels: Vec<_> = ended.labels.iter().map(|l| l.name.as_str()).collect();
        let refs: Vec<_> = ended.refs.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(labels, ["a"]);
        assert_eq!(refs, ["a"]);
        // Only a mention: `\StopEventually{\end{document}}` ends nothing.
        let mention = model("\\StopEventually{\\end{document}}\n\\label{a}\n");
        assert_eq!(mention.labels.len(), 1);
    }

    #[test]
    fn hyperref_with_a_label_is_a_reference() {
        let src = "\\label{a}\\hyperref[ a ]{Text} \\hyperref{url}{cat}{name}{Text}\n";
        let refs = model(src).refs;
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].name, "a");
        let start = usize::from(refs[0].key_range.start());
        assert_eq!(&src[start..usize::from(refs[0].key_range.end())], "a");
        // A computed target cannot be listed.
        let computed = model("\\hyperref[sec:#1]{Text}\n");
        assert!(computed.refs.is_empty());
        assert_eq!(computed.ref_patterns(), ["sec:#1"]);
    }

    #[test]
    fn label_key_range_excludes_command_and_braces() {
        let src = "\\label{ sec:intro }\n";
        let model = model(src);
        let def = &model.labels()[0];
        assert_eq!(def.name, "sec:intro");
        assert_eq!(&src[def.key_range], "sec:intro");
    }

    #[test]
    fn curated_environment_options_create_labels() {
        let src = "\\begin{lstlisting}[caption={A, B}, label = { lst:one }]\n\
                   x\n\
                   \\end{lstlisting}\n\
                   \\begin{frame}[fragile,label=frame:one]\n\
                   x\n\
                   \\end{frame}\n\
                   \\ref{lst:one}\\ref{frame:one}\n";
        let model = model(src);
        let labels: Vec<_> = model
            .labels()
            .iter()
            .map(|label| label.name.as_str())
            .collect();
        assert_eq!(labels, vec!["lst:one", "frame:one"]);
        assert!(model.labels().iter().all(|label| label.referenced));
        assert_eq!(&src[model.labels()[0].range], "label = { lst:one }");
        assert_eq!(&src[model.labels()[0].key_range], "lst:one");
        assert_eq!(&src[model.labels()[1].range], "label=frame:one");
        assert_eq!(&src[model.labels()[1].key_range], "frame:one");
    }

    #[test]
    fn only_top_level_literal_label_values_are_collected() {
        let model = model(
            "\\begin{tikzpicture}[label={not:a:latex:label}]\\end{tikzpicture}\n\
             \\begin{lstlisting}[other={label={nested}},label=\\dynamic]\n\
             x\n\
             \\end{lstlisting}\n\
             \\begin{lstlisting}[label={#1}]\n\
             x\n\
             \\end{lstlisting}\n",
        );
        assert!(model.labels().is_empty());
    }

    #[test]
    fn computed_keys_are_kept_as_patterns() {
        let model = model(
            "\\newcommand{\\figlabel}[1]{\\label{fig:#1}}\n\
             \\newcommand{\\figref}[1]{Figure~\\ref{fig:#1}}\n\
             \\label{sec:\\jobname}\\label{plain}\\ref{plain}\n",
        );
        assert_eq!(model.label_patterns(), ["fig:#1", "sec:\\jobname"]);
        assert_eq!(model.ref_patterns(), ["fig:#1"]);
        assert_eq!(model.labels().len(), 1);
        assert_eq!(model.refs().len(), 1);
    }

    #[test]
    fn final_valid_label_entry_wins() {
        let src = "\\begin{lstlisting}[label=first,label={second}]\n\
                   x\n\
                   \\end{lstlisting}\n";
        let model = model(src);
        assert_eq!(model.labels().len(), 1);
        assert_eq!(model.labels()[0].name, "second");
        assert_eq!(&src[model.labels()[0].range], "label={second}");
    }

    #[test]
    fn later_dynamic_label_clears_an_earlier_literal() {
        let model = model(
            "\\begin{lstlisting}[label=first,label=\\dynamic]\n\
             x\n\
             \\end{lstlisting}\n",
        );
        assert!(model.labels().is_empty());
    }

    #[test]
    fn parameter_template_keys_are_skipped() {
        let model = model("\\def\\foo#1{\\label{#1}\\eqref{##1}\\cite{#1}}\n");
        assert!(model.labels().is_empty());
        assert!(model.refs().is_empty());
        assert!(model.citations().is_empty());
    }

    #[test]
    fn cref_list_keys_get_isolated_ranges() {
        let src = "\\cref{a,b,c}\n";
        let model = model(src);
        let keys: Vec<_> = model
            .refs()
            .iter()
            .map(|r| (r.name.as_str(), &src[r.key_range]))
            .collect();
        assert_eq!(
            keys,
            vec![("a", "a"), ("b", "b"), ("c", "c")],
            "each key in a list command isolates its own span"
        );
    }

    #[test]
    fn newglossaryentry_key_scanned_with_range() {
        let src = "\\newglossaryentry{ex}{name={example},description={an example}}\n";
        let model = model(src);
        let def = &model.glossary_defs()[0];
        assert_eq!(def.key, "ex");
        assert_eq!(def.kind, crate::semantic::label::GlossaryDefKind::Entry);
        assert_eq!(&src[def.key_range], "ex");
    }

    #[test]
    fn newacronym_optional_arg_does_not_shift_key() {
        let src = "\\newacronym[longplural={frames}]{fps}{FPS}{frame rate}\n";
        let model = model(src);
        let def = &model.glossary_defs()[0];
        assert_eq!(def.key, "fps");
        assert_eq!(def.kind, crate::semantic::label::GlossaryDefKind::Acronym);
        assert_eq!(&src[def.key_range], "fps");
    }

    #[test]
    fn glossary_definer_family_scanned() {
        let src = "\\longnewglossaryentry{a}{name={a}}{desc}\n\\newabbreviation{b}{B}{bee}\n\\provideglossaryentry{c}{name={c}}\n";
        let model = model(src);
        let keys: Vec<_> = model
            .glossary_defs()
            .iter()
            .map(|d| d.key.as_str())
            .collect();
        assert_eq!(keys, vec!["a", "b", "c"]);
    }

    #[test]
    fn glossary_nested_macro_key_skipped() {
        let model = model("\\newacronym{\\foo}{F}{foo}\n");
        assert!(model.glossary_defs().is_empty());
    }

    #[test]
    fn gls_use_is_not_a_definition() {
        let model = model("\\gls{ex}\\acrshort{fps}\n");
        assert!(model.glossary_defs().is_empty());
    }

    #[test]
    fn color_definers_scanned_with_ranges() {
        let src = "\\definecolor{brandblue}{HTML}{0055AA}\n\\colorlet{accent}{brandblue}\n\\providecolor{muted}{gray}{0.5}\n";
        let model = model(src);
        let defs: Vec<_> = model
            .color_defs()
            .iter()
            .map(|d| (d.name.as_str(), d.kind, &src[d.key_range]))
            .collect();
        use crate::semantic::label::ColorDefKind::*;
        assert_eq!(
            defs,
            vec![
                ("brandblue", DefineColor, "brandblue"),
                ("accent", Colorlet, "accent"),
                ("muted", ProvideColor, "muted"),
            ]
        );
    }

    #[test]
    fn textcolor_use_is_not_a_color_definition() {
        let model = model("\\textcolor{red}{x}\\color{blue}\n");
        assert!(model.color_defs().is_empty());
    }

    #[test]
    fn cite_list_keys_get_isolated_ranges() {
        let src = "\\cite{ foo , bar }\n";
        let model = model(src);
        let keys: Vec<_> = model
            .citations()
            .iter()
            .map(|c| (c.name.as_str(), &src[c.key_range]))
            .collect();
        assert_eq!(keys, vec![("foo", "foo"), ("bar", "bar")]);
    }

    #[test]
    fn cite_prefixed_non_citation_commands_are_ignored() {
        let model = model(
            "\\citestyle{authoryear}\\citetext{see \\cite{real}}\\citebox{content}\\citecolor{blue}\n",
        );
        let names: Vec<_> = model
            .citations()
            .iter()
            .map(|citation| citation.name.as_str())
            .collect();
        assert_eq!(names, vec!["real"]);
    }

    #[test]
    fn citation_command_table_is_closed_and_shape_specific() {
        assert_eq!(cite_command("nocite"), Some(CiteCommand::Nocite));
        for name in [
            "cite",
            "Citep",
            "citenum",
            "citetalias",
            "Footcite",
            "Autocite",
            "Citetitle",
            "Pnotecite",
            "citefield",
        ] {
            assert_eq!(cite_command(name), Some(CiteCommand::Cite), "{name}");
        }
        for name in ["citestyle", "citetext", "citebox"] {
            assert_eq!(cite_command(name), None, "{name}");
        }
    }
}
