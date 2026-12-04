//! Label and reference **wrappers**: project macros that pass one of their
//! arguments on to `\label` or a `\ref`-family command.
//!
//! `\newcommand{\figlabel}[1]{\label{fig:#1}}` makes every `\figlabel{plot}`
//! define the label `fig:plot`, and `\newcommand{\figref}[1]{Figure~\ref{fig:#1}}`
//! makes `\figref{plot}` reference it. Such a definition is read as the
//! [`CommandDecl`] a project could have written by hand (`like = "label"`,
//! `prefix = "fig:"`), so its uses become ordinary label definitions and
//! references in the semantic model.
//!
//! Only one shape is analysed: a command definition (`\newcommand` family,
//! `\def`/`\gdef` with undelimited parameters, or an xparse command whose
//! argument spec uses only `m`, `o`, `O{…}` and `s`) whose body holds exactly one
//! computed key, written `<literal prefix>#<n>` with `#<n>` a mandatory brace
//! argument. Anything else (a suffix, two computed keys, a key list behind a
//! prefix, a nested definition, an environment) is reported as an unanalysable
//! definition, and its computed key keeps the document's label namespace open
//! exactly as before.

use std::collections::BTreeMap;

use super::*;
use crate::declarations::CommandDecl;
use crate::semantic::roles::{ArgumentRole, key_argument_role, ref_command};

/// One definition whose body passes an argument on to a label or reference
/// command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrapperDef {
    /// The defined command, without its backslash.
    pub name: SmolStr,
    /// What a use of the command means, or `None` when the definition has a
    /// shape this module does not analyse.
    pub decl: Option<CommandDecl>,
    /// The replacement text, whose computed key the declaration explains.
    pub body: TextRange,
    /// The defined command's own node in the unbraced form
    /// (`\newcommand\figlabel[1]{…}`), which carries the body as an argument and
    /// is not a use.
    pub head: Option<TextRange>,
}

/// Every wrapper definition in `root`, in source order.
pub fn scan_wrapper_definitions(root: &SyntaxNode) -> Vec<WrapperDef> {
    let contexts = crate::semantic::context::TokenListContexts::new(root);
    let mut defs = Vec::new();
    for command in root
        .descendants()
        .filter(|node| node.kind() == SyntaxKind::COMMAND)
        .filter(|node| !contexts.contains(node.text_range()))
    {
        let Some(name) = command_name(&command) else {
            continue;
        };
        let Some(definition) = (match DefKind::of(&name) {
            Some(DefKind::Command) => latex2e_definition(&command),
            Some(DefKind::Def) => def_definition(&command, matches!(name.as_str(), "def" | "gdef")),
            Some(DefKind::XparseCommand) => xparse_definition(&command),
            _ => None,
        }) else {
            continue;
        };
        let Some(decl) = definition.wrapper() else {
            continue;
        };
        if crate::declarations::is_builtin_command(&definition.name) {
            continue;
        }
        defs.push(WrapperDef {
            name: definition.name,
            decl,
            body: definition.body.text_range(),
            head: definition.head.map(|head| head.text_range()),
        });
    }
    defs
}

/// The wrapper facts of one file: each wrapper name once, sorted, with `None`
/// when the file defines it in a shape that is not analysed or in two
/// different ways.
pub fn file_wrappers(root: &SyntaxNode) -> Vec<(SmolStr, Option<CommandDecl>)> {
    merge(
        scan_wrapper_definitions(root)
            .into_iter()
            .map(|def| (def.name, def.decl)),
    )
    .into_iter()
    .collect()
}

/// The wrappers every definition agrees on. A name defined in an unanalysed
/// shape anywhere, or defined twice with different meanings, is left out: which
/// definition TeX uses depends on load order.
pub fn agreed_wrappers<'a>(
    facts: impl IntoIterator<Item = &'a (SmolStr, Option<CommandDecl>)>,
) -> BTreeMap<SmolStr, CommandDecl> {
    merge(facts.into_iter().cloned())
        .into_iter()
        .filter_map(|(name, decl)| Some((name, decl?)))
        .collect()
}

fn merge(
    facts: impl IntoIterator<Item = (SmolStr, Option<CommandDecl>)>,
) -> BTreeMap<SmolStr, Option<CommandDecl>> {
    let mut merged: BTreeMap<SmolStr, Option<CommandDecl>> = BTreeMap::new();
    for (name, decl) in facts {
        match merged.get_mut(&name) {
            Some(known) => {
                if *known != decl {
                    *known = None;
                }
            }
            None => {
                merged.insert(name, decl);
            }
        }
    }
    merged
}

/// Where a definition's `#<n>` parameters land at a use site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// The `index`-th `{…}` group of the use.
    Group(usize),
    /// An optional argument or a star: no `{…}` group carries it.
    Other,
}

struct Definition {
    name: SmolStr,
    /// `None` when the parameter text could not be read.
    slots: Option<Vec<Slot>>,
    body: SyntaxNode,
    head: Option<SyntaxNode>,
}

impl Definition {
    /// `None` when the body computes no key, `Some(None)` when it does so in a
    /// shape this module does not analyse.
    fn wrapper(&self) -> Option<Option<CommandDecl>> {
        let computed: Vec<(SmolStr, String)> = self
            .body
            .descendants()
            .filter(|node| node.kind() == SyntaxKind::COMMAND)
            .filter_map(|node| {
                let name = command_name(&node)?;
                Some((node, name))
            })
            .flat_map(|(node, name)| {
                (0..2)
                    .filter(|&index| {
                        matches!(
                            key_argument_role(&name, index),
                            Some(ArgumentRole::Label | ArgumentRole::Reference(_))
                        )
                    })
                    .filter_map(|index| nth_group(&node, index))
                    .map(|group| group_inner_source(&group))
                    .filter(|key| key.contains('#'))
                    .map(|key| (name.clone(), key))
                    .collect::<Vec<_>>()
            })
            .collect();
        let [(target, key)] = computed.as_slice() else {
            return (!computed.is_empty()).then_some(None);
        };
        Some(self.decl(target, key.trim()))
    }

    fn decl(&self, target: &str, key: &str) -> Option<CommandDecl> {
        let (prefix, parameter) = key.split_once('#')?;
        let number: usize = parameter.parse().ok().filter(|n| (1..=9).contains(n))?;
        if parameter.len() != 1 || !is_literal_prefix(prefix) {
            return None;
        }
        // `\cref{fig:#1}` given `a,b` references `fig:a` and `b`: the prefix
        // reaches only the first key of a list.
        if !prefix.is_empty() && ref_command(target).is_some_and(|kind| kind.is_key_list()) {
            return None;
        }
        let Slot::Group(index) = *self.slots.as_ref()?.get(number - 1)? else {
            return None;
        };
        Some(CommandDecl {
            like: Some(SmolStr::new(target)),
            argument_index: Some(index),
            prefix: SmolStr::new(prefix),
        })
    }
}

/// Text a declaration may prepend to a key: the characters a declared
/// `prefix` accepts.
fn is_literal_prefix(prefix: &str) -> bool {
    !prefix.chars().any(|ch| {
        ch.is_control()
            || ch.is_whitespace()
            || matches!(
                ch,
                ',' | '{' | '}' | '[' | ']' | '\\' | '%' | '#' | '"' | '$' | '&' | '~' | '^'
            )
    })
}

/// Number the brace groups among `slots` in order.
fn numbered(slots: impl IntoIterator<Item = bool>) -> Vec<Slot> {
    let mut groups = 0;
    slots
        .into_iter()
        .map(|group| {
            if group {
                groups += 1;
                Slot::Group(groups - 1)
            } else {
                Slot::Other
            }
        })
        .collect()
}

/// `\newcommand{\name}[n][default]{body}` and its unbraced form.
fn latex2e_definition(command: &SyntaxNode) -> Option<Definition> {
    let def = resolve_command_def(command)?;
    let (arity, first_optional) = newcommand_arity(&def.host);
    let body = nth_group(&def.host, def.first_arg_group)?;
    Some(Definition {
        slots: Some(numbered((0..arity).map(|i| !(i == 0 && first_optional)))),
        body,
        head: (def.host != *command).then_some(def.host),
        name: def.name,
    })
}

/// `\def\name#1#2{body}`. Delimited parameter text and the expanding variants
/// leave the slots unknown.
fn def_definition(command: &SyntaxNode, plain: bool) -> Option<Definition> {
    let name_node = adjacent_sibling_command(command)?;
    let name = command_name(&name_node)?;
    if let Some(body) = nth_group(&name_node, 0) {
        return Some(Definition {
            name,
            slots: plain.then(Vec::new),
            body,
            head: Some(name_node),
        });
    }
    let mut arity = 0usize;
    let mut undelimited = plain;
    let mut expect_digit = false;
    let mut next = name_node.next_sibling_or_token();
    while let Some(element) = next {
        match element {
            NodeOrToken::Node(node) if node.kind() == SyntaxKind::GROUP => {
                return Some(Definition {
                    name,
                    slots: (undelimited && !expect_digit)
                        .then(|| numbered((0..arity).map(|_| true))),
                    body: node,
                    head: None,
                });
            }
            NodeOrToken::Token(token) if token.kind() == SyntaxKind::HASH && !expect_digit => {
                expect_digit = true;
                next = token.next_sibling_or_token();
            }
            NodeOrToken::Token(token)
                if token.kind() == SyntaxKind::WORD
                    && expect_digit
                    && token.text() == (arity + 1).to_string() =>
            {
                arity += 1;
                expect_digit = false;
                next = token.next_sibling_or_token();
            }
            NodeOrToken::Token(token) if definition_trivia(token.kind()) => {
                undelimited = false;
                next = token.next_sibling_or_token();
            }
            NodeOrToken::Token(token) if token.kind() == SyntaxKind::WORD => {
                undelimited = false;
                next = token.next_sibling_or_token();
            }
            _ => return None,
        }
    }
    None
}

/// `\NewDocumentCommand{\name}{spec}{body}` and its unbraced form.
fn xparse_definition(command: &SyntaxNode) -> Option<Definition> {
    let def = resolve_command_def(command)?;
    let spec = nth_group(&def.host, def.first_arg_group)?;
    let body = nth_group(&def.host, def.first_arg_group + 1)?;
    Some(Definition {
        slots: xparse_slots(&group_inner_source(&spec)),
        body,
        head: (def.host != *command).then_some(def.host),
        name: def.name,
    })
}

/// The slots of an xparse spec made of `m`, `o`, `O{default}` and `s`, or `None`
/// for any other argument type.
fn xparse_slots(spec: &str) -> Option<Vec<Slot>> {
    let mut groups = Vec::new();
    let mut chars = spec.chars();
    while let Some(ch) = chars.next() {
        match ch {
            ch if ch.is_whitespace() => {}
            '+' | '!' => {}
            'm' => groups.push(true),
            'o' | 's' => groups.push(false),
            'O' => {
                // Skip the balanced `{default}`.
                let mut depth = 0usize;
                for ch in chars.by_ref() {
                    match ch {
                        '{' => depth += 1,
                        '}' if depth == 1 => break,
                        '}' => depth = depth.checked_sub(1)?,
                        _ if depth == 0 && !ch.is_whitespace() => return None,
                        _ => {}
                    }
                }
                groups.push(false);
            }
            _ => return None,
        }
    }
    Some(numbered(groups))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    fn wrappers(source: &str) -> Vec<(SmolStr, Option<CommandDecl>)> {
        file_wrappers(&SyntaxNode::new_root(parse(source).green))
    }

    fn decl(like: &str, index: usize, prefix: &str) -> Option<CommandDecl> {
        Some(CommandDecl {
            like: Some(like.into()),
            argument_index: Some(index),
            prefix: prefix.into(),
        })
    }

    #[test]
    fn reads_label_and_reference_wrappers() {
        for (source, name, expected) in [
            (
                r"\newcommand{\figlabel}[1]{\label{fig:#1}}",
                "figlabel",
                decl("label", 0, "fig:"),
            ),
            (
                r"\newcommand\figref[1]{Figure~\ref{fig:#1}}",
                "figref",
                decl("ref", 0, "fig:"),
            ),
            (
                r"\newcommand{\fig}[3]{\includegraphics{#1}\caption{#2}\label{fig:#3}}",
                "fig",
                decl("label", 2, "fig:"),
            ),
            (
                r"\newcommand{\sref}[2][see]{#1~\ref{#2}}",
                "sref",
                decl("ref", 0, ""),
            ),
            (r"\def\eq#1{(\eqref{eq:#1})}", "eq", decl("eqref", 0, "eq:")),
            (r"\def\two#1#2{\label{#2}}", "two", decl("label", 1, "")),
            (
                r"\NewDocumentCommand{\thm}{s o m}{\label{thm:#3}}",
                "thm",
                decl("label", 0, "thm:"),
            ),
            (
                r"\newcommand{\refs}[1]{\cref{#1}}",
                "refs",
                decl("cref", 0, ""),
            ),
        ] {
            assert_eq!(
                wrappers(source),
                [(SmolStr::new(name), expected)],
                "{source}"
            );
        }
    }

    #[test]
    fn other_shapes_are_reported_unanalysed() {
        for source in [
            // A suffix, an optional argument, two computed keys.
            r"\newcommand{\a}[1]{\label{#1:fig}}",
            r"\newcommand{\a}[2][x]{\label{#1}}",
            r"\newcommand{\a}[1]{\label{#1}\ref{#1}}",
            // A key list behind a prefix.
            r"\newcommand{\a}[1]{\cref{fig:#1}}",
            // Delimited and expanding definitions, an unknown xparse type.
            r"\def\a#1.{\label{#1}}",
            r"\edef\a#1{\label{#1}}",
            r"\NewDocumentCommand{\a}{g}{\label{#1}}",
            // A parameter of an inner definition.
            r"\newcommand{\a}{\def\b##1{\label{##1}}}",
        ] {
            let found = wrappers(source);
            assert_eq!(found.len(), 1, "{source}: {found:?}");
            assert_eq!(found[0].1, None, "{source}");
        }
        // No computed key: not a wrapper at all.
        assert!(wrappers(r"\newcommand{\a}[1]{\label{fixed}#1}").is_empty());
        // A built-in name is never inferred.
        assert!(wrappers(r"\renewcommand{\ref}[1]{\autoref{#1}}").is_empty());
    }

    #[test]
    fn definitions_must_agree() {
        let one = (SmolStr::new("x"), decl("label", 0, "a:"));
        let two = (SmolStr::new("x"), decl("label", 0, "b:"));
        let three = (SmolStr::new("y"), None);
        assert_eq!(agreed_wrappers([&one, &one]).len(), 1);
        assert!(agreed_wrappers([&one, &two]).is_empty());
        assert!(agreed_wrappers([&three]).is_empty());
    }
}
