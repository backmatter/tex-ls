//! Cross-file label resolution: union the per-file label definitions across the
//! inclusion graph so a `\ref` can be resolved against the whole document, and
//! a key defined in two files of one document can be flagged as a duplicate.
//!
//! Layered like [`crate::project::graph`]: [`ResolvedLabels::build`] is the
//! **pure** algorithm (no salsa, no disk), and `crate::project::resolved_labels`
//! is a thin tracked wrapper. The CLI calls the pure builder directly (one-shot,
//! no salsa); the language server (eventually) uses the query. Both feed the same
//! data into the linter, so results match.
//!
//! Namespaces follow directed document roots. Shared includes participate in
//! separate views; a shared child's default view never merges its parent roots.
use crate::incremental::ProjectInput;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use smol_str::SmolStr;

use crate::ast::{command_name, environment_name};
use crate::incremental::{
    IncrementalDb, QueryKind, QueryLogEntry, file_is_document_root, file_labels, file_refs,
};
use crate::project::graph::IncludeGraph;
use crate::semantic::SemanticModel;
use crate::syntax::{SyntaxKind, SyntaxNode};

/// Whether a key is computed rather than written out: it holds a macro
/// parameter or a command (`fig:#1`, `sec:\jobname`). Such a key stands for
/// labels that cannot be listed, and never names one itself.
pub fn is_key_pattern(name: &str) -> bool {
    name.contains(['#', '\\'])
}

/// Whether macros of a package or class source may create labels or references.
fn is_package_source(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension, "sty" | "cls"))
}

/// The distinct label names defined in `model`, sorted and deduped, followed in
/// the same order by its computed keys ([`is_key_pattern`])—the per-file
/// label input to [`ResolvedLabels::build`]. Shared by the CLI
/// (one-shot, non-salsa) and the `crate::incremental::file_labels` firewall so
/// both feed identical data into the resolver.
pub fn document_label_names(model: &SemanticModel) -> Vec<SmolStr> {
    let mut names: Vec<SmolStr> = model
        .labels()
        .iter()
        .map(|label| label.name.clone())
        .chain(model.label_patterns().iter().cloned())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// The distinct `\ref`-family key names *used* in `model`, sorted and deduped —
/// the per-file reference input to [`ResolvedLabels::build`], the mirror image of
/// [`document_label_names`]. A `\cref{a,b}` contributes both `a` and `b` (the
/// model already splits key lists). Feeds the cross-file `unreferenced-label`
/// lint, which asks whether a label definition is targeted *anywhere* in the
/// namespace.
pub fn document_ref_names(model: &SemanticModel) -> Vec<SmolStr> {
    let mut names: Vec<SmolStr> = model
        .refs()
        .iter()
        .map(|r| r.name.clone())
        .chain(model.ref_patterns().iter().cloned())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// The distinct glossary/acronym keys defined in `model`
/// (`\newglossaryentry`/`\newacronym`/…), sorted and deduped — the per-file input
/// to the `crate::incremental::file_glossary_keys` firewall, the glossary
/// analog of [`document_label_names`].
pub fn document_glossary_keys(model: &SemanticModel) -> Vec<SmolStr> {
    let mut keys: Vec<SmolStr> = model
        .glossary_defs()
        .iter()
        .map(|def| def.key.clone())
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// One xr import, `\externaldocument[prefix]{file}`: the labels of `file`'s
/// document, each under `prefix`, become labels of this document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LabelImport {
    /// The literal prefix, empty without one. A computed prefix is recorded as
    /// an empty prefix with an unknown target, so every key may be imported.
    pub prefix: SmolStr,
    /// The imported document's source, or `None` when the name is computed.
    pub target: Option<PathBuf>,
}

/// The xr label imports in `root` (`\externaldocument`, `\zexternaldocument`),
/// with targets resolved against `base_dir` like an `\input`.
pub fn document_label_imports(root: &SyntaxNode, base_dir: Option<&Path>) -> Vec<LabelImport> {
    let literal = |text: &str| !text.contains(['\\', '#', '{', '}']);
    let mut imports: Vec<LabelImport> = root
        .descendants()
        .filter(|node| node.kind() == SyntaxKind::COMMAND)
        .filter(|node| {
            command_name(node).is_some_and(|name| {
                matches!(name.as_str(), "externaldocument" | "zexternaldocument")
            })
        })
        .map(|command| {
            let prefix = command
                .children()
                .find(|node| node.kind() == SyntaxKind::OPTIONAL)
                .map(|optional| {
                    let text = optional.text().to_string();
                    let inner = text.strip_prefix('[').unwrap_or(&text);
                    inner.strip_suffix(']').unwrap_or(inner).trim().to_owned()
                })
                .unwrap_or_default();
            let target = tex_ls_parser::ast::nth_group_text(&command, 0)
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty() && literal(name))
                .map(|name| super::include::resolve_tex(PathBuf::from(name), base_dir));
            if literal(&prefix) {
                LabelImport {
                    prefix: prefix.into(),
                    target,
                }
            } else {
                LabelImport {
                    prefix: SmolStr::default(),
                    target: None,
                }
            }
        })
        .collect();
    imports.sort_by(|a, b| (&a.prefix, &a.target).cmp(&(&b.prefix, &b.target)));
    imports.dedup();
    imports
}

/// Whether `root` carries a `\documentclass` or a `\begin{document}` — the
/// document-root signal gating the `undefined-ref` lint (see [`ResolvedLabels`]).
/// Shared by the CLI and the `crate::incremental::file_is_document_root`
/// firewall.
pub fn is_document_root(root: &SyntaxNode) -> bool {
    root.descendants().any(|node| match node.kind() {
        SyntaxKind::COMMAND => command_name(&node).as_deref() == Some("documentclass"),
        // The `document` environment's name lives on its `\begin{document}`.
        SyntaxKind::BEGIN => environment_name(&node).as_deref() == Some("document"),
        _ => false,
    })
}

/// One directed document namespace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Component {
    /// Label name → the files in this component that define it, sorted & deduped.
    defs: HashMap<SmolStr, Vec<PathBuf>>,
    /// Every `\ref`-family key *used* by any file in the component. Membership
    /// only (order-free), so a `HashSet`: `unreferenced-label` asks "is this
    /// label referenced somewhere in the namespace?", the mirror of `defs`.
    refs: HashSet<SmolStr>,
    /// Whether every include in the component resolves to an analyzed member: no
    /// dynamic and no external (out-of-set) targets. Only then is "defined
    /// nowhere" trustworthy enough to drive `undefined-ref`.
    closed: bool,
    /// Whether any member is a document root (`\documentclass` /
    /// `\begin{document}`). `undefined-ref` fires only inside a rooted namespace.
    rooted: bool,
    /// Whether a member defines labels through computed keys
    /// ([`is_key_pattern`]), so `defs` is not every label of the document.
    label_patterns: bool,
    /// The same for references and `refs`.
    ref_patterns: bool,
}

impl Component {
    fn define(&mut self, name: &SmolStr, path: &Path) {
        if is_key_pattern(name) {
            self.label_patterns = true;
        } else {
            self.defs
                .entry(name.clone())
                .or_default()
                .push(path.to_path_buf());
        }
    }

    fn reference(&mut self, name: &SmolStr) {
        if is_key_pattern(name) {
            self.ref_patterns = true;
        } else {
            self.refs.insert(name.clone());
        }
    }
}

/// The resolved cross-file label model over a set of analyzed files.
///
/// Built by [`ResolvedLabels::build`], with value equality for query reuse.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ResolvedLabels {
    /// File path → index into [`components`](Self::components).
    component_of: HashMap<PathBuf, usize>,
    scopes: Vec<Vec<PathBuf>>,
    roots: HashMap<PathBuf, Vec<PathBuf>>,
    components: Vec<Arc<Component>>,
    /// Whether a package or class source of the project computes label keys,
    /// and whether one computes reference keys. Any document may load it.
    package_patterns: (bool, bool),
    /// Per component, its xr imports: the prefix and the imported document's
    /// component, `None` when that document is not analysed.
    imports: Vec<Vec<(SmolStr, Option<usize>)>>,
    /// Per component, the prefixes it is imported under, each with the
    /// importing components.
    importers: Vec<Vec<(SmolStr, Vec<usize>)>>,
}

impl ResolvedLabels {
    /// Resolve labels for `files` — each a `(path, distinct sorted label names,
    /// distinct sorted `\ref` key names, is_document_root)` tuple — partitioned by
    /// the inclusion `graph`.
    ///
    /// Pure and deterministic: components are assigned in sorted-path order and
    /// every definer list is sorted, so the output never depends on `HashMap`
    /// iteration order. (The per-component reference set is queried by membership
    /// only, so its iteration order never reaches the output.)
    pub fn build(
        files: &[(PathBuf, Vec<SmolStr>, Vec<SmolStr>, bool)],
        graph: &IncludeGraph,
    ) -> Self {
        let partition = super::root_views::RootViews::build(
            files.iter().map(|(path, _, _, _)| path.as_path()),
            graph,
            files
                .iter()
                .filter(|(_, _, _, root)| *root)
                .map(|(path, _, _, _)| path.as_path()),
        );
        Self::build_in_components(files, graph, &partition)
    }

    fn build_in_components(
        files: &[(PathBuf, Vec<SmolStr>, Vec<SmolStr>, bool)],
        _graph: &IncludeGraph,
        partition: &super::root_views::RootViews,
    ) -> Self {
        let component_of = partition.component_of.clone();
        let mut components: Vec<Component> = (0..partition.count)
            .map(|_| Component {
                closed: true,
                ..Component::default()
            })
            .collect();

        // Index definitions, references, and the rooted flag per component.
        for (path, names, refs, is_root) in files {
            for (id, scope) in partition.scopes.iter().enumerate() {
                if !scope.contains(path) {
                    continue;
                }
                let comp = &mut components[id];
                comp.rooted |= *is_root;
                for name in names {
                    comp.define(name, path);
                }
                for name in refs {
                    comp.reference(name);
                }
            }
        }
        let package_patterns = files
            .iter()
            .filter(|(path, _, _, _)| is_package_source(path))
            .fold((false, false), |found, (_, names, refs, _)| {
                (
                    found.0 || names.iter().any(|name| is_key_pattern(name)),
                    found.1 || refs.iter().any(|name| is_key_pattern(name)),
                )
            });

        // An unresolved include (dynamic or out-of-set) opens its component: the
        // real label universe may be larger than what we analyzed.
        for (id, closed) in partition.closed.iter().enumerate() {
            components[id].closed &= closed;
        }

        // Canonicalize definer lists (a file appears at most once per name —
        // `file_labels` is already deduped — but distinct files arrive unordered).
        for comp in &mut components {
            for definers in comp.defs.values_mut() {
                definers.sort_unstable();
                definers.dedup();
            }
        }

        Self {
            component_of,
            scopes: partition.scopes.clone(),
            roots: partition.roots.clone(),
            components: components.into_iter().map(Arc::new).collect(),
            package_patterns,
            imports: Vec::new(),
            importers: Vec::new(),
        }
    }

    /// Add the xr imports each file makes ([`document_label_imports`]). They
    /// count for every namespace the file belongs to.
    pub fn with_imports<'a>(
        mut self,
        files: impl IntoIterator<Item = (&'a Path, &'a [LabelImport])>,
    ) -> Self {
        let mut views: HashMap<&Path, Vec<usize>> = HashMap::new();
        for (id, scope) in self.scopes.iter().enumerate() {
            for path in scope {
                views.entry(path.as_path()).or_default().push(id);
            }
        }
        let mut imports = vec![Vec::new(); self.components.len()];
        for (path, list) in files {
            for &id in views.get(path).map_or(&[][..], Vec::as_slice) {
                for import in list {
                    let target = import
                        .target
                        .as_ref()
                        .and_then(|target| self.component_of.get(target).copied());
                    imports[id].push((import.prefix.clone(), target));
                }
            }
        }
        self.set_imports(imports);
        self
    }

    fn set_imports(&mut self, mut imports: Vec<Vec<(SmolStr, Option<usize>)>>) {
        let mut importers: Vec<std::collections::BTreeMap<SmolStr, Vec<usize>>> =
            vec![Default::default(); self.components.len()];
        for (id, list) in imports.iter_mut().enumerate() {
            list.sort_unstable();
            list.dedup();
            for (prefix, target) in list.iter() {
                if let Some(target) = target {
                    importers[*target]
                        .entry(prefix.clone())
                        .or_default()
                        .push(id);
                }
            }
        }
        self.imports = imports;
        self.importers = importers
            .into_iter()
            .map(|by_prefix| by_prefix.into_iter().collect())
            .collect();
    }

    /// Whether `name` may be a label an xr import brings into `file`'s
    /// namespace: its prefix matches and the imported document defines the
    /// rest, or that document's labels cannot all be listed.
    pub fn is_imported(&self, file: &Path, name: &str) -> bool {
        let Some(&id) = self.component_of.get(file) else {
            return false;
        };
        self.imports.get(id).is_some_and(|imports| {
            imports.iter().any(|(prefix, target)| {
                let Some(rest) = name.strip_prefix(prefix.as_str()) else {
                    return false;
                };
                let Some(target) = *target else {
                    return true;
                };
                let component = &self.components[target];
                !component.closed
                    || component.label_patterns
                    || self.package_patterns.0
                    || component.defs.contains_key(rest)
            })
        })
    }

    /// Candidate document roots in deterministic order. Multiple roots require
    /// explicit selection for root-dependent edits.
    pub fn candidate_roots(&self, file: &Path) -> &[PathBuf] {
        self.roots.get(file).map_or(&[], Vec::as_slice)
    }

    pub fn has_unique_root(&self, file: &Path) -> bool {
        self.candidate_roots(file).len() <= 1
    }

    /// Files in `file`'s namespace that define `name`, sorted. Empty when `file`
    /// is unknown or `name` is undefined in its component. Includes `file` itself
    /// when it defines `name`; callers wanting *other* definers filter it out.
    pub fn definers(&self, file: &Path, name: &str) -> &[PathBuf] {
        self.component_of
            .get(file)
            .and_then(|&id| self.components[id].defs.get(name))
            .map_or(&[], Vec::as_slice)
    }

    /// Distinct label names in this file's include-connected namespace.
    /// Order is unspecified; callers choose their presentation order.
    pub fn label_names<'a>(&'a self, file: &Path) -> impl Iterator<Item = &'a str> + 'a {
        self.component_of
            .get(file)
            .map(|&id| &self.components[id])
            .into_iter()
            .flat_map(|component| component.defs.keys().map(SmolStr::as_str))
    }

    /// Whether `name` is defined anywhere in `file`'s namespace.
    pub fn is_defined(&self, file: &Path, name: &str) -> bool {
        !self.definers(file, name).is_empty()
    }

    /// Whether `name` is targeted by a `\ref`-family command anywhere in `file`'s
    /// namespace. The mirror of [`is_defined`](Self::is_defined): `undefined-ref`
    /// asks whether a *reference* has a definition, `unreferenced-label` asks
    /// whether a *definition* has a reference. Both are trustworthy only over a
    /// closed, rooted namespace (see [`is_closed`](Self::is_closed) /
    /// [`is_root_component`](Self::is_root_component)).
    pub fn is_referenced(&self, file: &Path, name: &str) -> bool {
        self.component_of.get(file).is_some_and(|&id| {
            self.components[id].refs.contains(name)
                || self.importers.get(id).is_some_and(|importers| {
                    importers.iter().any(|(prefix, importers)| {
                        let key = format!("{prefix}{name}");
                        importers
                            .iter()
                            .any(|importer| self.components[*importer].refs.contains(key.as_str()))
                    })
                })
        })
    }

    /// All member files sharing `file`'s namespace (its connected component),
    /// sorted; empty when `file` is unknown. Includes `file` itself. Unlike
    /// [`definers`](Self::definers) (which files *define* a name) this is every
    /// file in the namespace — the search set for find-references, which must scan
    /// each member for `\ref` use sites.
    pub fn namespace_members(&self, file: &Path) -> Vec<&Path> {
        let Some(&id) = self.component_of.get(file) else {
            return Vec::new();
        };
        self.scopes[id].iter().map(PathBuf::as_path).collect()
    }

    /// Whether `file`'s namespace is closed — every include resolves to an
    /// analyzed member. Gates `undefined-ref` (an open namespace may define the
    /// key in a file we never saw).
    pub fn is_closed(&self, file: &Path) -> bool {
        self.component_of
            .get(file)
            .is_some_and(|&id| self.components[id].closed)
    }

    /// Whether every label of `file`'s document is written out. A macro that
    /// passes its argument on to `\label`, in the document or in a package or
    /// class of the project, defines labels that cannot be listed; then a key
    /// defined nowhere proves nothing. Gates `undefined-ref`.
    pub fn lists_every_label(&self, file: &Path) -> bool {
        !self.package_patterns.0
            && self
                .component_of
                .get(file)
                .is_some_and(|&id| !self.components[id].label_patterns)
    }

    /// The mirror of [`lists_every_label`](Self::lists_every_label) for
    /// references (`\newcommand{\figref}[1]{Figure~\ref{fig:#1}}`). Gates
    /// `unreferenced-label`.
    pub fn lists_every_reference(&self, file: &Path) -> bool {
        !self.package_patterns.1
            && self.component_of.get(file).is_some_and(|&id| {
                !self.components[id].ref_patterns
                    && self.importers.get(id).is_none_or(|importers| {
                        importers
                            .iter()
                            .flat_map(|(_, importers)| importers)
                            .all(|importer| !self.components[*importer].ref_patterns)
                    })
            })
    }

    /// Whether `file`'s namespace contains a document root. Gates `undefined-ref`
    /// so a bare fragment opened standalone is never flagged.
    pub fn is_root_component(&self, file: &Path) -> bool {
        self.component_of
            .get(file)
            .is_some_and(|&id| self.components[id].rooted)
    }
}

/// The cross-file label resolution for `project`, built from the per-file
/// [`file_labels`] firewall and the [`crate::project::project_graph`].
///
/// Range-free input projections and value equality preserve unchanged answers.
#[salsa::tracked(returns(ref))]
pub(crate) fn resolved_labels(db: &dyn IncrementalDb, context: ProjectInput) -> ResolvedLabels {
    db.record_query(QueryLogEntry {
        kind: QueryKind::ResolvedLabels,
        file: None,
    });

    let representatives = super::root_views::representatives(db, context);
    let package_patterns = representatives
        .iter()
        .flat_map(|&representative| super::root_views::members(db, representative))
        .filter(|member| is_package_source(member.path(db)))
        .fold((false, false), |found, member| {
            (
                found.0
                    || file_labels(db, *member)
                        .iter()
                        .any(|name| is_key_pattern(name)),
                found.1
                    || file_refs(db, *member)
                        .iter()
                        .any(|name| is_key_pattern(name)),
            )
        });
    let mut resolved = ResolvedLabels {
        package_patterns,
        imports: Vec::new(),
        importers: Vec::new(),
        scopes: super::root_views::include_components(db, context)
            .scopes
            .clone(),
        roots: super::root_views::include_components(db, context)
            .roots
            .clone(),
        component_of: super::root_views::include_components(db, context)
            .component_of
            .clone(),
        components: representatives
            .iter()
            .map(|&representative| component_labels(db, representative).clone())
            .collect(),
    };
    let imports = representatives
        .iter()
        .map(|&representative| {
            let mut imports = Vec::new();
            for &member in super::root_views::members(db, representative) {
                for import in crate::incremental::file_label_imports(db, member) {
                    let target = import
                        .target
                        .as_ref()
                        .and_then(|target| resolved.component_of.get(target).copied());
                    imports.push((import.prefix.clone(), target));
                }
            }
            imports
        })
        .collect();
    resolved.set_imports(imports);
    resolved
}

#[salsa::tracked(returns(ref))]
fn component_labels(
    db: &dyn IncrementalDb,
    representative: crate::incremental::SourceInput,
) -> Arc<Component> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::ComponentLabels,
        file: Some(*representative.identity(db)),
    });
    let mut component = Component {
        closed: *super::root_views::closed(db, representative),
        ..Default::default()
    };
    for &member in super::root_views::members(db, representative) {
        component.rooted |= *file_is_document_root(db, member);
        for name in file_labels(db, member) {
            component.define(name, member.path(db));
        }
        for name in file_refs(db, member) {
            component.reference(name);
        }
    }
    Arc::new(component)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::graph::FileFacts;
    use crate::project::include::{IncludeEdgeKey, IncludeKind, IncludeTarget};

    /// Build an `IncludeGraph` from `(path, [(kind, target)])` tuples.
    fn graph(files: &[(&str, &[(IncludeKind, &str)])]) -> IncludeGraph {
        let facts: Vec<FileFacts> = files
            .iter()
            .map(|(path, edges)| FileFacts {
                include_only: Default::default(),
                path: PathBuf::from(path),
                include_edges: edges
                    .iter()
                    .map(|(kind, target)| IncludeEdgeKey {
                        literal: None,
                        build_participation: Some(true),
                        kind: *kind,
                        target: IncludeTarget::Path(PathBuf::from(target)),
                    })
                    .collect(),
            })
            .collect();
        IncludeGraph::build(&facts, None)
    }

    fn names(list: &[&str]) -> Vec<SmolStr> {
        list.iter().map(SmolStr::new).collect()
    }

    #[test]
    fn shared_include_keeps_independent_root_views() {
        let g = graph(&[
            ("/p/a.tex", &[(IncludeKind::Input, "/p/shared.tex")]),
            ("/p/b.tex", &[(IncludeKind::Input, "/p/shared.tex")]),
            ("/p/shared.tex", &[]),
        ]);
        let r = ResolvedLabels::build(
            &[
                ("/p/a.tex".into(), names(&["same", "a"]), names(&[]), true),
                ("/p/b.tex".into(), names(&["same", "b"]), names(&[]), true),
                (
                    "/p/shared.tex".into(),
                    names(&["shared"]),
                    names(&[]),
                    false,
                ),
            ],
            &g,
        );
        assert_eq!(
            r.definers(Path::new("/p/a.tex"), "same"),
            &[PathBuf::from("/p/a.tex")]
        );
        assert!(!r.is_defined(Path::new("/p/a.tex"), "b"));
        assert!(r.is_defined(Path::new("/p/a.tex"), "shared"));
        assert!(r.is_defined(Path::new("/p/b.tex"), "shared"));
        assert_eq!(
            r.candidate_roots(Path::new("/p/shared.tex")),
            &[PathBuf::from("/p/a.tex"), PathBuf::from("/p/b.tex")]
        );
        assert!(!r.has_unique_root(Path::new("/p/shared.tex")));
        assert!(!r.is_defined(Path::new("/p/shared.tex"), "same"));
    }

    #[test]
    fn lone_file_is_its_own_component() {
        let g = graph(&[("/p/a.tex", &[])]);
        let r = ResolvedLabels::build(
            &[(PathBuf::from("/p/a.tex"), names(&["x"]), names(&[]), false)],
            &g,
        );
        assert!(r.is_defined(Path::new("/p/a.tex"), "x"));
        assert!(!r.is_defined(Path::new("/p/a.tex"), "y"));
        // No other file defines `x`.
        assert_eq!(
            r.definers(Path::new("/p/a.tex"), "x"),
            &[PathBuf::from("/p/a.tex")]
        );
    }

    #[test]
    fn input_chain_shares_one_namespace() {
        let g = graph(&[
            ("/p/main.tex", &[(IncludeKind::Input, "/p/chap.tex")]),
            ("/p/chap.tex", &[]),
        ]);
        let r = ResolvedLabels::build(
            &[
                (
                    PathBuf::from("/p/main.tex"),
                    names(&[]),
                    names(&["a"]),
                    true,
                ),
                (
                    PathBuf::from("/p/chap.tex"),
                    names(&["a"]),
                    names(&[]),
                    false,
                ),
            ],
            &g,
        );
        // A label in the chapter is visible from the main file's namespace.
        assert!(r.is_defined(Path::new("/p/main.tex"), "a"));
        assert!(r.is_root_component(Path::new("/p/chap.tex")));
        assert!(r.is_closed(Path::new("/p/main.tex")));
        // The chapter's `\label{a}` is referenced cross-file (from main), visible
        // when the whole namespace is queried from either member.
        assert!(r.is_referenced(Path::new("/p/chap.tex"), "a"));
        assert!(!r.is_referenced(Path::new("/p/chap.tex"), "b"));
    }

    #[test]
    fn diamond_merges_all_four() {
        let g = graph(&[
            (
                "/p/main.tex",
                &[
                    (IncludeKind::Input, "/p/a.tex"),
                    (IncludeKind::Input, "/p/b.tex"),
                ],
            ),
            ("/p/a.tex", &[(IncludeKind::Input, "/p/shared.tex")]),
            ("/p/b.tex", &[(IncludeKind::Input, "/p/shared.tex")]),
            ("/p/shared.tex", &[]),
        ]);
        let r = ResolvedLabels::build(
            &[
                (PathBuf::from("/p/main.tex"), names(&[]), names(&[]), true),
                (PathBuf::from("/p/a.tex"), names(&["k"]), names(&[]), false),
                (PathBuf::from("/p/b.tex"), names(&["k"]), names(&[]), false),
                (
                    PathBuf::from("/p/shared.tex"),
                    names(&[]),
                    names(&[]),
                    false,
                ),
            ],
            &g,
        );
        // `k` defined in both a and b → both are cross-file definers, sorted.
        assert_eq!(
            r.definers(Path::new("/p/a.tex"), "k"),
            &[PathBuf::from("/p/a.tex"), PathBuf::from("/p/b.tex")]
        );
        // The whole diamond is one namespace: every member is a reference-search
        // target, regardless of whether it defines anything.
        assert_eq!(
            r.namespace_members(Path::new("/p/shared.tex")),
            &[
                Path::new("/p/a.tex"),
                Path::new("/p/b.tex"),
                Path::new("/p/main.tex"),
                Path::new("/p/shared.tex"),
            ]
        );
    }

    #[test]
    fn namespace_members_isolates_independent_documents() {
        let g = graph(&[("/p/one.tex", &[]), ("/p/two.tex", &[])]);
        let r = ResolvedLabels::build(
            &[
                (PathBuf::from("/p/one.tex"), names(&["x"]), names(&[]), true),
                (PathBuf::from("/p/two.tex"), names(&["x"]), names(&[]), true),
            ],
            &g,
        );
        assert_eq!(
            r.namespace_members(Path::new("/p/one.tex")),
            &[Path::new("/p/one.tex")]
        );
        assert!(r.namespace_members(Path::new("/p/missing.tex")).is_empty());
    }

    #[test]
    fn independent_documents_do_not_share_labels() {
        let g = graph(&[("/p/one.tex", &[]), ("/p/two.tex", &[])]);
        let r = ResolvedLabels::build(
            &[
                (
                    PathBuf::from("/p/one.tex"),
                    names(&["intro"]),
                    names(&[]),
                    true,
                ),
                (
                    PathBuf::from("/p/two.tex"),
                    names(&["intro"]),
                    names(&[]),
                    true,
                ),
            ],
            &g,
        );
        // Same key in two unrelated docs is NOT a cross-file duplicate.
        assert_eq!(
            r.definers(Path::new("/p/one.tex"), "intro"),
            &[PathBuf::from("/p/one.tex")]
        );
        assert_eq!(
            r.definers(Path::new("/p/two.tex"), "intro"),
            &[PathBuf::from("/p/two.tex")]
        );
    }

    #[test]
    fn computed_keys_leave_a_document_unlisted() {
        let files = |package: &[&str]| {
            let g = graph(&[
                ("/p/one.tex", &[]),
                ("/p/two.tex", &[]),
                ("/p/house.sty", &[]),
            ]);
            ResolvedLabels::build(
                &[
                    (
                        PathBuf::from("/p/one.tex"),
                        names(&["fig:#1", "intro"]),
                        names(&["intro"]),
                        true,
                    ),
                    (
                        PathBuf::from("/p/two.tex"),
                        names(&["intro"]),
                        names(&["sec:\\name"]),
                        true,
                    ),
                    (
                        PathBuf::from("/p/house.sty"),
                        names(package),
                        names(&[]),
                        false,
                    ),
                ],
                &g,
            )
        };
        let (one, two) = (Path::new("/p/one.tex"), Path::new("/p/two.tex"));
        let r = files(&[]);
        // A computed key opens only the document that holds it, and is never a
        // label or a reference itself.
        assert!(!r.lists_every_label(one) && r.lists_every_reference(one));
        assert!(r.lists_every_label(two) && !r.lists_every_reference(two));
        assert!(r.is_defined(one, "intro") && !r.is_defined(one, "fig:#1"));
        assert!(!r.is_referenced(two, "sec:\\name"));
        assert_eq!(r.label_names(one).collect::<Vec<_>>(), ["intro"]);
        // A project package may be loaded by any document.
        let r = files(&["#1"]);
        assert!(!r.lists_every_label(one) && !r.lists_every_label(two));
        assert!(r.lists_every_reference(one));
    }

    #[test]
    fn xr_imports_resolve_against_the_imported_document() {
        let g = graph(&[("/p/a.tex", &[]), ("/p/b.tex", &[])]);
        let imports = [LabelImport {
            prefix: "B-".into(),
            target: Some(PathBuf::from("/p/b.tex")),
        }];
        let r = ResolvedLabels::build(
            &[
                (
                    "/p/a.tex".into(),
                    names(&["here"]),
                    names(&["B-there", "B-gone"]),
                    true,
                ),
                (
                    "/p/b.tex".into(),
                    names(&["there", "unused"]),
                    names(&[]),
                    true,
                ),
            ],
            &g,
        )
        .with_imports([(Path::new("/p/a.tex"), &imports[..])]);
        let (a, b) = (Path::new("/p/a.tex"), Path::new("/p/b.tex"));
        assert!(r.is_imported(a, "B-there"));
        assert!(!r.is_imported(a, "B-gone"));
        assert!(!r.is_imported(a, "here") && !r.is_imported(b, "B-there"));
        // The importing document's references reach the imported labels.
        assert!(r.is_referenced(b, "there"));
        assert!(!r.is_referenced(b, "unused"));
        assert!(r.lists_every_reference(b));
        // An import of a document that is not analysed may bring any key.
        let unknown = [LabelImport {
            prefix: "C-".into(),
            target: Some(PathBuf::from("/p/c.tex")),
        }];
        let r = ResolvedLabels::build(
            &[("/p/a.tex".into(), names(&[]), names(&[]), true)],
            &graph(&[("/p/a.tex", &[])]),
        )
        .with_imports([(a, &unknown[..])]);
        assert!(r.is_imported(a, "C-anything") && !r.is_imported(a, "other"));
    }

    #[test]
    fn cycle_is_one_component() {
        let g = graph(&[
            ("/p/a.tex", &[(IncludeKind::Input, "/p/b.tex")]),
            ("/p/b.tex", &[(IncludeKind::Input, "/p/a.tex")]),
        ]);
        let r = ResolvedLabels::build(
            &[
                (PathBuf::from("/p/a.tex"), names(&["x"]), names(&[]), false),
                (PathBuf::from("/p/b.tex"), names(&[]), names(&[]), false),
            ],
            &g,
        );
        assert!(r.is_defined(Path::new("/p/b.tex"), "x"));
    }

    #[test]
    fn dynamic_include_opens_the_component() {
        let g = {
            let facts = vec![FileFacts {
                include_only: Default::default(),
                path: PathBuf::from("/p/main.tex"),
                include_edges: vec![IncludeEdgeKey {
                    literal: None,
                    build_participation: Some(true),
                    kind: IncludeKind::Input,
                    target: IncludeTarget::Dynamic,
                }],
            }];
            IncludeGraph::build(&facts, None)
        };
        let r = ResolvedLabels::build(
            &[(PathBuf::from("/p/main.tex"), names(&[]), names(&[]), true)],
            &g,
        );
        assert!(!r.is_closed(Path::new("/p/main.tex")));
    }

    #[test]
    fn external_include_opens_the_component() {
        // `/p/missing.tex` is not an analyzed member → unresolved → open.
        let g = graph(&[("/p/main.tex", &[(IncludeKind::Input, "/p/missing.tex")])]);
        let r = ResolvedLabels::build(
            &[(PathBuf::from("/p/main.tex"), names(&[]), names(&[]), true)],
            &g,
        );
        assert!(!r.is_closed(Path::new("/p/main.tex")));
    }

    #[test]
    fn rootless_component_reports_no_root() {
        let g = graph(&[("/p/frag.tex", &[])]);
        let r = ResolvedLabels::build(
            &[(
                PathBuf::from("/p/frag.tex"),
                names(&["x"]),
                names(&[]),
                false,
            )],
            &g,
        );
        assert!(!r.is_root_component(Path::new("/p/frag.tex")));
        assert!(r.is_closed(Path::new("/p/frag.tex")));
    }

    #[test]
    fn is_referenced_tracks_the_component_reference_union() {
        // One namespace: `a` is defined and referenced (in-file), `b` is defined
        // but never referenced anywhere, `c` is referenced but undefined.
        let g = graph(&[("/p/a.tex", &[])]);
        let r = ResolvedLabels::build(
            &[(
                PathBuf::from("/p/a.tex"),
                names(&["a", "b"]),
                names(&["a", "c"]),
                true,
            )],
            &g,
        );
        assert!(r.is_referenced(Path::new("/p/a.tex"), "a"));
        assert!(!r.is_referenced(Path::new("/p/a.tex"), "b"));
        // A referenced-but-undefined key still reads as referenced (that is
        // `undefined-ref`'s concern, not this method's).
        assert!(r.is_referenced(Path::new("/p/a.tex"), "c"));
        // An unknown file has an empty reference set.
        assert!(!r.is_referenced(Path::new("/p/missing.tex"), "a"));
    }
}
