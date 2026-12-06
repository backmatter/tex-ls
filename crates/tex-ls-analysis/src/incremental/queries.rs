//! Queries for incremental analysis.
use super::*;

#[salsa::tracked(returns(ref), no_eq, unsafe(non_salsa_values))]
pub fn parsed_document(db: &dyn IncrementalDb, file: SourceInput) -> ParsedDocument {
    db.record_query(QueryLogEntry {
        kind: QueryKind::ParsedDocument,
        file: Some(*file.identity(db)),
    });

    // Parse with the config implied by the file's extension: a `.sty`/`.cls` is
    // loaded under an implicit `\makeatletter` (`LatexFlavor::Package`), so `@` is
    // a letter throughout, and a `.dtx` runs the docstrip mode.
    // `file_kind_or_tex` reads only the path name.
    let config = file_kind_or_tex(file.path(db)).lex_config();
    // The project's declarations seed the parse context, so a declared `\bea`
    // pairs here exactly as it does on the CLI's `parse_with_declarations` path.
    // Reading them registers a `HIGH`-durability dependency on the *parse-facing*
    // half: editing `[environments]` reparses every file, and nothing else does —
    // a `[commands]` edit backdates at the firewall.
    let declared = parse_declarations_of(db, file);
    let text = file.text(db);

    // The side channel (see `IncrementalDb::reparse_prev`). Everything below is a
    // hint: each branch produces exactly what a full parse of `text` would, so a
    // cold or stale cache costs a parse and nothing else.
    let state = db.reparse_state(file);
    let staged = state.pending;
    let prev = state.prev;

    if let Some(prev) = prev
        .as_ref()
        .filter(|prev| prev.is_current(text, config, declared))
    {
        return prev.clone();
    }
    let reparsed = prev
        .as_ref()
        .filter(|prev| prev.config == config && prev.declared.as_ref() == declared)
        .and_then(|prev| reparse_edits(&prev.as_reparse_base(declared), &staged, text));
    let (green, errors, ctx, declared) = match reparsed {
        Some(parsed) => {
            let prev = prev.as_ref().unwrap();
            (
                parsed.green,
                parsed.errors,
                parsed.ctx.map_or_else(|| prev.ctx.clone(), Arc::new),
                prev.declared.clone(),
            )
        }
        None => {
            let (parsed, ctx) = parse_with_declarations_resolved(text, config, declared);
            let declared = prev
                .as_ref()
                .filter(|prev| prev.declared.as_ref() == declared)
                .map_or_else(|| Arc::new(declared.clone()), |prev| prev.declared.clone());
            (parsed.green, parsed.errors, Arc::new(ctx), declared)
        }
    };
    let artifact = Arc::new(PrevParse {
        text: text.clone(),
        green,
        errors,
        ctx,
        config,
        declared,
    });
    db.reparse_store(file, artifact.clone(), staged.len(), state.generation);
    artifact
}

/// The parse diagnostics for `file` (empty when the file parses cleanly).
pub fn parse_diagnostics(db: &dyn IncrementalDb, file: SourceInput) -> &[ParseDiagnosticData] {
    &parsed_document(db, file).errors
}

/// Materialize the cached parse for `file` as a fresh `SyntaxNode` cursor.
pub fn parsed_tree_root(db: &dyn IncrementalDb, file: SourceInput) -> SyntaxNode {
    SyntaxNode::new_root(parsed_document(db, file).green.clone())
}

/// The per-file label/reference model, built on the cached parse tree.
///
/// Unlike [`parsed_document`], this query is **not** `no_eq`: [`SemanticModel`]
/// *is* `Eq`, so salsa compares outputs and **backdates** when an edit leaves
/// the model unchanged (e.g. a prose edit that touches no `\label`/`\ref`),
/// keeping any downstream query from re-running. (`parsed_document` must be
/// `no_eq` only because its `GreenNode` is neither `Eq` nor `salsa::SalsaValue`, so
/// salsa cannot compare parses and falls back to text-input change detection.)
/// Cross-file label resolution reuses these facts after unrelated prose edits.
#[salsa::tracked(returns(ref))]
pub fn semantic_model(db: &dyn IncrementalDb, file: SourceInput) -> SemanticModel {
    db.record_query(QueryLogEntry {
        kind: QueryKind::SemanticModel,
        file: Some(*file.identity(db)),
    });
    SemanticModel::build_with_declarations_and_operands(
        &parsed_tree_root(db, file),
        semantic_declarations_of(db, file),
        file_operand_contexts(db, file),
    )
}

/// Label display contexts are built lazily once per source revision, including
/// the first occurrence of a duplicate name even when its context is absent.
#[salsa::tracked(returns(ref))]
pub fn file_label_contexts(db: &dyn IncrementalDb, file: SourceInput) -> FileLabelContexts {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileLabelContexts,
        file: Some(*file.identity(db)),
    });
    let model = semantic_model(db, file);
    let mut contexts = FileLabelContexts::default();
    if model.labels().is_empty() {
        return contexts;
    }
    let root = parsed_tree_root(db, file);
    let index = tex_ls_parser::semantic::outline::LabelContextIndex::build_with_operands(
        &root,
        file_operand_contexts(db, file),
    );
    for label in model.labels() {
        if contexts.labels.contains_key(&label.name) {
            continue;
        }
        let source = index.context_source_at(&root, label.key_range.start());
        if let Some(source) = source {
            contexts.contexts.entry(source).or_insert_with(|| {
                index
                    .context_at(&root, label.key_range.start())
                    .expect("context source must classify")
            });
        }
        contexts.labels.insert(label.name.clone(), source);
    }
    contexts
}

/// Operand ownership is shared by source signatures and language consumers.
#[salsa::tracked(returns(ref))]
pub fn file_operand_contexts(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> tex_ls_parser::semantic::context::PrimitiveOperandContexts {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileOperands,
        file: Some(*file.identity(db)),
    });
    tex_ls_parser::semantic::context::PrimitiveOperandContexts::from_definition_sites(
        &parsed_tree_root(db, file),
        definition_sites(db, file),
    )
}

/// The file's scanned user-definition signatures — `\newcommand`,
/// `\newenvironment`, and the xparse `\NewDocument…` family
/// ([`crate::semantic::scan_definitions`]) — built on the cached parse tree.
///
/// Like [`semantic_model`] (and unlike [`parsed_document`]) this is **not**
/// `no_eq`: [`SignatureDb`] is `Eq`, so salsa backdates when an edit defines no
/// new command/environment (e.g. a prose or `\ref` edit), keeping completion's
/// consumer from re-running. Its first consumer is the language server's
/// completion request, which unions these scanned names with the built-in DB.
#[salsa::tracked(returns(ref))]
pub fn document_signatures(db: &dyn IncrementalDb, file: SourceInput) -> SignatureDb {
    db.record_query(QueryLogEntry {
        kind: QueryKind::DocumentSignatures,
        file: Some(*file.identity(db)),
    });
    tex_ls_parser::semantic::define::scan_definitions_with_operands(
        &parsed_tree_root(db, file),
        file_operand_contexts(db, file),
    )
}

/// Source modes are shared by highlighting and completion, and rebuilt only
/// when their source tree or source signatures change.
#[salsa::tracked(returns(ref))]
pub fn file_modes(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> tex_ls_parser::semantic::mode::ModeIndex {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileModes,
        file: Some(*file.identity(db)),
    });
    tex_ls_parser::semantic::mode::ModeIndex::build_with_signatures_and_operands(
        &parsed_tree_root(db, file),
        &tex_ls_parser::semantic::Signatures::new(document_signatures(db, file)),
        file_operand_contexts(db, file),
    )
}

/// The file's merged **signature scope**: the scanned definitions of every package
/// it transitively loads (local `.sty`/`.cls` members of `project`), unioned in
/// load order, with the file's *own* [`document_signatures`] overlaid on top so a
/// document redefinition wins over any package. Built from the cross-file
/// [`package_graph`](crate::project::package_graph) and the per-file
/// [`document_signatures`] firewall, with the project's declarations
/// on the source input folded in last.
///
/// Like [`document_signatures`] this is **not** `no_eq`: [`SignatureDb`] is `Eq`,
/// so it backdates when no definition-relevant edit occurred anywhere in the
/// loaded set. Its consumers are the formatter (package-defined arities/verbatim)
/// and completion. A name like `amsmath` with no sibling `amsmath.sty` simply
/// contributes nothing — resolution is local-only.
#[salsa::tracked(returns(ref))]
pub fn scope_signatures(db: &dyn IncrementalDb, file: SourceInput) -> SignatureDb {
    db.record_query(QueryLogEntry {
        kind: QueryKind::ScopeSignatures,
        file: Some(*file.identity(db)),
    });

    let context = db.project_input(*file.project(db));
    let graph = package_graph(db, context);
    let by_path = crate::project::root_views::project_sources(db, context);

    let mut merged = SignatureDb::default();
    for loaded in graph.transitively_loaded(file.path(db)) {
        if let Some(&member) = by_path.get(loaded.as_path()) {
            // Tag each merged name with the package's file stem, so hover can
            // name the defining package (mirrors `semantic::load`).
            match loaded.file_stem().and_then(|s| s.to_str()) {
                Some(origin) => {
                    merged.merge_from(document_signatures(db, member), Some(origin));
                }
                None => merged.merge_from(document_signatures(db, member), None),
            }
        }
    }
    // The document's own definitions are applied last, so they win over packages
    // (and clear any package origin for a shadowed name).
    merged.merge_from(document_signatures(db, file), None);
    // Except the project's declarations, the top tier: a declaration is the user
    // explicitly correcting an inference. Same order as the disk-backed
    // `collect_package_signatures`, so the two scope builders cannot disagree.
    // The parse-facing half is the whole of it here: `merge_declarations` reads
    // only the signature tier, so a `[commands]` edit must not rebuild a scope.
    merged.merge_declarations(parse_declarations_of(db, file));
    merged
}

/// The file's `.dtx` documentation↔code associations
/// ([`crate::semantic::doc_associations`]) — each documented `macro`/`environment`
/// or `\DescribeMacro`/`\DescribeEnv` paired with the `macrocode` it brackets.
///
/// Like [`semantic_model`] (and unlike [`parsed_document`]) this is **not** `no_eq`:
/// `Vec<DocAssociation>` is `Eq`, so salsa backdates when an edit changes no
/// documented construct. The query runs on any file; a non-`.dtx` source simply
/// carries none of the ltxdoc vocabulary, so the result is empty.
#[salsa::tracked(returns(ref))]
pub fn doc_associations(db: &dyn IncrementalDb, file: SourceInput) -> Vec<DocAssociation> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::DocAssociations,
        file: Some(*file.identity(db)),
    });
    tex_ls_parser::semantic::doc::doc_associations_with_context(
        &parsed_tree_root(db, file),
        file_operand_contexts(db, file),
    )
}

#[salsa::tracked(returns(ref), unsafe(non_salsa_values))]
pub fn file_role_contexts(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> crate::external::links::FileRoleContext {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileRoles,
        file: Some(*file.identity(db)),
    });
    file_roles(db, file, &parsed_tree_root(db, file))
}

/// Exact content identity, independent of source path, installed provenance,
/// editor overlay ownership, parser shape, and source-effect inference.
#[salsa::tracked]
pub fn installed_source_identity(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Option<crate::project::installed_source::InstalledSourceId> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::InstalledSourceIdentity,
        file: Some(*file.identity(db)),
    });
    crate::project::installed_source::identify_source(file.text(db))
}

fn file_roles(
    db: &dyn IncrementalDb,
    file: SourceInput,
    root: &SyntaxNode,
) -> crate::external::links::FileRoleContext {
    crate::external::links::FileRoleContext::from_definition_sites_and_operands(
        root,
        definition_sites(db, file),
        file_operand_contexts(db, file),
    )
}

/// The file's inclusion edges, range-free
/// ([`crate::project::collect_include_edge_keys`]), as a tracked query. Resolves
/// relative targets against the file's own directory (`path.parent()`); the path
/// is an input field set once, so this re-runs only on a text edit and backdates
/// when the edges are unchanged — the firewall that keeps a body edit from
/// rebuilding the cross-file [`crate::project::project_graph`].
#[salsa::tracked(returns(ref))]
pub fn include_edges(db: &dyn IncrementalDb, file: SourceInput) -> Vec<IncludeEdgeKey> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::IncludeEdges,
        file: Some(*file.identity(db)),
    });
    let root = parsed_tree_root(db, file);
    let roles = file_role_contexts(db, file);
    crate::project::include::collect_include_edges_with_roles(&root, file.path(db).parent(), roles)
        .iter()
        .map(crate::project::IncludeEdge::key)
        .collect()
}

/// The file's package/class load edges, range-free
/// ([`crate::project::collect_package_edge_keys`]), as a tracked query — the
/// load-graph analog of [`include_edges`]. Resolves relative `.sty`/`.cls` targets
/// against the file's own directory; backdates when the load edges are unchanged,
/// the firewall that keeps a body edit from rebuilding
/// [`crate::project::package_graph`].
#[salsa::tracked(returns(ref))]
pub fn package_edges(db: &dyn IncrementalDb, file: SourceInput) -> Vec<PackageEdgeKey> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::PackageEdges,
        file: Some(*file.identity(db)),
    });
    let root = parsed_tree_root(db, file);
    let roles = file_role_contexts(db, file);
    crate::project::package::collect_package_edges_with_roles(&root, file.path(db).parent(), roles)
        .into_iter()
        .map(|edge| edge.key())
        .collect()
}

/// The file's distinct `\label` names, sorted — a range-free, ref-free
/// projection of [`semantic_model`].
///
/// This is the per-file firewall the cross-file
/// [`crate::project::resolved_labels`] resolver consumes. Stripping ranges and
/// refs means a prose edit, or a
/// `\ref` edit, or a body edit that shifts a `\label`'s offset, leaves this
/// `Vec` *equal* — salsa backdates and the project-level union is not rebuilt.
/// Unlike [`project_graph`](crate::project::project_graph) it is **not** `no_eq`:
/// `Vec<SmolStr>` is `Eq`, which is exactly what makes the firewall hold (same
/// reasoning as [`semantic_model`]).
#[salsa::tracked(returns(ref))]
pub fn file_labels(db: &dyn IncrementalDb, file: SourceInput) -> Vec<SmolStr> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileLabels,
        file: Some(*file.identity(db)),
    });
    document_label_names(semantic_model(db, file))
}

/// The file's xr label imports ([`crate::project::labels::document_label_imports`]),
/// resolved against its directory like its includes.
#[salsa::tracked(returns(ref))]
pub fn file_label_imports(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Vec<crate::project::labels::LabelImport> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileLabelImports,
        file: Some(*file.identity(db)),
    });
    crate::project::labels::document_label_imports(
        &parsed_tree_root(db, file),
        file.path(db).parent(),
    )
}

/// The label and reference wrappers a file defines
/// ([`tex_ls_parser::semantic::define::wrappers`]). Equal values backdate, so
/// prose edits leave every other file's semantic model standing.
#[salsa::tracked(returns(ref))]
pub fn file_key_wrappers(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Vec<(SmolStr, Option<tex_ls_parser::declarations::CommandDecl>)> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileKeyWrappers,
        file: Some(*file.identity(db)),
    });
    if !file_kind_or_tex(file.path(db)).is_latex() {
        return Vec::new();
    }
    tex_ls_parser::semantic::define::wrappers::file_wrappers(&parsed_tree_root(db, file))
}

/// The wrappers every definition in the project agrees on.
#[salsa::tracked(returns(ref))]
pub fn project_key_wrappers(
    db: &dyn IncrementalDb,
    project: ProjectInput,
) -> std::collections::BTreeMap<SmolStr, tex_ls_parser::declarations::CommandDecl> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::ProjectKeyWrappers,
        file: None,
    });
    let mut sources: Vec<_> = crate::project::root_views::project_sources(db, project)
        .iter()
        .filter(|(path, _)| file_kind_or_tex(path).is_latex())
        .collect();
    sources.sort_by(|a, b| a.0.cmp(b.0));
    tex_ls_parser::semantic::define::wrappers::agreed_wrappers(
        sources
            .into_iter()
            .flat_map(|(_, source)| file_key_wrappers(db, *source)),
    )
}

/// Command names a file uses with a brace argument that no built-in owns, and
/// the wrappers it defines: the names a project wrapper could give meaning to.
#[salsa::tracked(returns(ref))]
pub(super) fn file_wrapper_candidates(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> std::collections::BTreeSet<SmolStr> {
    let root = parsed_tree_root(db, file);
    let mut names: std::collections::BTreeSet<SmolStr> = root
        .descendants()
        .filter(|node| node.kind() == crate::syntax::SyntaxKind::COMMAND)
        .filter(|node| {
            node.children()
                .any(|child| child.kind() == crate::syntax::SyntaxKind::GROUP)
        })
        .filter_map(|node| tex_ls_parser::ast::command_name(&node))
        .filter(|name| !tex_ls_parser::declarations::is_builtin_command_name(name))
        .collect();
    names.extend(
        file_key_wrappers(db, file)
            .iter()
            .map(|(name, _)| name.clone()),
    );
    names
}

/// The file's distinct `\ref`-family key names, sorted — a range-free projection
/// of [`semantic_model`], the reference mirror of [`file_labels`].
///
/// This is the per-file firewall the cross-file
/// [`crate::project::resolved_labels`] resolver consumes for `unreferenced-label`
/// (a label with no reference anywhere in its namespace). Stripping ranges means
/// a prose edit, or a body edit that only shifts a `\ref`'s offset, leaves this
/// `Vec` *equal* — salsa backdates and the project union is not rebuilt. Adding or
/// removing a `\ref` key *does* change it, so the resolution rebuilds (that is
/// exactly the dependency `unreferenced-label` needs). `Eq` for the same firewall
/// reason as [`file_labels`].
#[salsa::tracked(returns(ref))]
pub fn file_refs(db: &dyn IncrementalDb, file: SourceInput) -> Vec<SmolStr> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileRefs,
        file: Some(*file.identity(db)),
    });
    document_ref_names(semantic_model(db, file))
}

/// The file's distinct glossary/acronym keys, sorted — a range-free projection
/// of [`semantic_model`], the glossary analog of [`file_labels`].
///
/// The per-file firewall glossary key completion consumes: a prose or `\gls`
/// edit leaves this `Vec` *equal*, so salsa backdates and the completion path's
/// per-member reads stay memoized. Cross-file union needs no dedicated resolver —
/// the namespace is the same include-graph component
/// [`crate::project::resolved_labels`] already computes, so the LSP layer walks
/// `namespace_members` and unions these per-file sets directly.
#[salsa::tracked(returns(ref))]
pub fn file_glossary_keys(db: &dyn IncrementalDb, file: SourceInput) -> Vec<SmolStr> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileGlossaryKeys,
        file: Some(*file.identity(db)),
    });
    document_glossary_keys(semantic_model(db, file))
}

/// Whether `file` looks like a document *root* — it carries a `\documentclass`
/// or a `\begin{document}`. The cross-file `undefined-ref` lint only fires
/// inside a namespace that contains a root, so a bare chapter fragment opened
/// alone (whose labels live in the main document) is never flagged.
///
/// A cheap `bool` projection of the parse tree, `Eq` for the same firewall
/// reason as [`file_labels`]: it changes only when a `\documentclass` /
/// `\begin{document}` is added or removed, so ordinary edits backdate.
#[salsa::tracked(returns(ref))]
pub fn file_is_document_root(db: &dyn IncrementalDb, file: SourceInput) -> bool {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileIsDocumentRoot,
        file: Some(*file.identity(db)),
    });
    // Root discovery also visits bibliography members. They cannot be TeX
    // compilation roots, even when a field contains a literal documentclass.
    // Do not build a second, unrelated TeX tree for a large bibliography.
    file_kind_or_tex(file.path(db)).is_latex() && is_document_root(&parsed_tree_root(db, file))
}

/// A `.sty` file's statically-declared option surface
/// ([`crate::project::package_option_facts`]), or `None` for any other file
/// kind — the per-file firewall the cross-file package-option resolver
/// consumes. `Eq` for the same reason as [`file_labels`]: a body edit that
/// leaves the `\DeclareOption` set and the dynamic-processor signals unchanged
/// backdates, and the project-level model is not rebuilt.
#[salsa::tracked(returns(ref))]
pub fn file_package_option_facts(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Option<PackageOptionFacts> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FilePackageOptionFacts,
        file: Some(*file.identity(db)),
    });
    // The pure extractor returns None for every non-.sty path. Check before
    // demanding its tree/model so a package-options pull does not parse all TeX.
    if file_kind_or_tex(file.path(db)) != crate::source::FileKind::Sty {
        return None;
    }
    package_option_facts(
        file.path(db),
        &parsed_tree_root(db, file),
        semantic_model(db, file),
    )
}

/// Raw findings shared by diagnostics and code actions. Selection is applied by
/// callers afterwards, so changing selected rules does not rerun the traversal.
/// The value contains only owned diagnostics, not Salsa handles.
#[salsa::tracked(returns(ref), unsafe(non_salsa_values))]
pub fn latex_lint_findings(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Vec<crate::linter::Diagnostic> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::LatexLintFindings,
        file: Some(*file.identity(db)),
    });
    let root = parsed_tree_root(db, file);
    let model = semantic_model(db, file);
    // Cross-file rules inspect these local sites before consulting resolution.
    // Keep dependency demand aligned with those rules, including declared aliases.
    let labels = (!model.labels().is_empty() || !model.refs().is_empty())
        .then(|| resolved_labels(db, db.project_input(*file.project(db))));
    let citations = (!model.citations().is_empty())
        .then(|| resolved_citations(db, db.project_input(*file.project(db))));
    let ctx = crate::linter::rules::RuleContext::new(
        file.path(db),
        &root,
        model,
        labels,
        citations,
        Some(resolved_package_options(
            db,
            db.project_input(*file.project(db)),
        )),
    )
    .with_source_facts(definition_sites(db, file), file_operand_contexts(db, file))
    .with_missing_files(missing_files(db, file));
    let mut findings = crate::linter::check::lint_document_context(&ctx);
    if findings.iter().any(|d| d.rule == "unknown-command") {
        crate::linter::rules::unknown_command::suppress_defined(
            &mut findings,
            file.text(db),
            editor_symbols(db, file).commands.iter().map(String::as_str),
        );
        let project = db.project_input(*file.project(db));
        let scope = command_scope(db, file);
        let path = file.path(db);
        crate::linter::rules::unknown_command::suppress_from_packages(
            &mut findings,
            file.text(db),
            scope.iter().flat_map(|source| package_edges(db, *source)),
            crate::project::root_views::candidate_roots(db, project, path).len() == 1
                && crate::project::root_views::is_closed(db, project, path),
            |target| scope.iter().any(|source| source.path(db) == target),
        );
    }
    findings
}

/// File arguments the host's observations prove missing; see
/// [`crate::linter::rules::missing_file`]. An unobserved location is never proof.
fn missing_files(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Vec<crate::linter::rules::missing_file::MissingReference> {
    use crate::external::{LocationKind, Observation};
    let project = db.project_input(*file.project(db));
    // Nothing can be proven absent before the host has described a location,
    // and resolving a file's references is cross-file work.
    if project.locations(db).is_empty() {
        return Vec::new();
    }
    let mut missing = crate::linter::rules::missing_file::missing_references(
        file_references(db, file),
        |path| {
            matches!(
                super::external_inputs::observed_location_kind(db, project, path),
                Observation::Absent | Observation::Present(LocationKind::Directory)
            )
        },
        |stem, extensions| match project.installed(db).as_ref() {
            Observation::Present(metadata) => metadata.index.resolve(stem, extensions).is_some(),
            _ => false,
        },
    );
    // `\input@path` moves the search to places this analysis does not model.
    if !missing.is_empty()
        && command_scope(db, file)
            .iter()
            .chain(std::iter::once(&file))
            .any(|source| source.text(db).contains("input@path"))
    {
        missing.clear();
    }
    missing
}

/// BibTeX's current rules depend only on the local syntax and semantic model.
#[salsa::tracked(returns(ref), unsafe(non_salsa_values))]
pub fn bib_lint_findings(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Vec<crate::linter::Diagnostic> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::BibLintFindings,
        file: Some(*file.identity(db)),
    });
    let context = db.project_input(*file.project(db));
    let sources = crate::project::root_views::project_sources(db, context);
    let project = crate::bib::linter::project::ProjectFacts::build(
        file.path(db),
        crate::project::resolved_citations(db, context),
        sources
            .iter()
            .filter(|(path, _)| {
                crate::source::lint_file_kind(path).is_some_and(|kind| kind.is_latex())
            })
            .map(|(path, source)| (path.as_path(), semantic_model(db, *source))),
        sources
            .iter()
            .filter(|(path, _)| {
                crate::source::lint_file_kind(path) == Some(crate::source::FileKind::Bib)
            })
            .map(|(path, source)| (path.as_path(), bib_semantic_model(db, *source))),
    );
    crate::bib::linter::check::lint_document_with_project_and_source(
        file.path(db),
        &parsed_bib_tree_root(db, file),
        bib_semantic_model(db, file),
        Some(&project),
        file.text(db),
    )
}

/// A `.bib` file's cached parse: the green tree plus parse diagnostics. The bib
/// analog of [`parsed_document`].
///
/// `no_eq, unsafe(non_salsa_values)` for the same reason — `GreenNode` is neither
/// `Eq` nor `salsa::SalsaValue`, so salsa never compares parses and relies on
/// text-input change detection. The same [`SourceInput`] input feeds both this and
/// [`parsed_document`]: queries dispatch on the function, not the path, so a
/// buffer's `.bib`-ness is decided by which query the caller runs, not by the
/// input's synthetic extension.
#[salsa::tracked(returns(ref), no_eq, unsafe(non_salsa_values))]
pub fn parsed_bib_document(db: &dyn IncrementalDb, file: SourceInput) -> ParsedBibDocument {
    db.record_query(QueryLogEntry {
        kind: QueryKind::ParsedBibDocument,
        file: Some(*file.identity(db)),
    });

    let text = file.text(db);
    let state = db.reparse_state(file);
    let staged = state.pending;
    let prev = state.bib_prev;
    let reparsed = prev.as_ref().and_then(|prev| {
        if prev.text == *text {
            return Some(prev.parsed.clone());
        }
        if let [edit] = staged.as_slice() {
            return crate::bib::reparse::reparse(&prev.text, &prev.parsed, edit, text);
        }
        let edit = crate::parser::edit::coalesce_touching_edits(&prev.text, &staged)?;
        crate::bib::reparse::reparse(&prev.text, &prev.parsed, &edit, text)
    });
    let parsed = reparsed.unwrap_or_else(|| crate::bib::parse(text));
    let artifact = Arc::new(PrevBibParse {
        text: text.clone(),
        parsed,
    });
    db.reparse_bib_store(file, artifact.clone(), staged.len(), state.generation);
    artifact
}

/// The `.bib` parse diagnostics for `file` (empty when it parses cleanly).
pub fn bib_parse_diagnostics(db: &dyn IncrementalDb, file: SourceInput) -> &[ParseDiagnosticData] {
    &parsed_bib_document(db, file).parsed.errors
}

/// Materialize the cached `.bib` parse for `file` as a fresh bib `SyntaxNode`.
pub fn parsed_bib_tree_root(db: &dyn IncrementalDb, file: SourceInput) -> BibSyntaxNode {
    BibSyntaxNode::new_root(parsed_bib_document(db, file).parsed.green.clone())
}

/// The per-file bib model (entries, `@string` defs/uses), built on the cached
/// `.bib` parse.
///
/// Like [`semantic_model`] and unlike [`parsed_bib_document`] this is **not**
/// `no_eq`: [`crate::bib::semantic::Model`] is `Eq`, so salsa backdates when an
/// edit leaves the model unchanged.
#[salsa::tracked(returns(ref))]
pub fn bib_semantic_model(db: &dyn IncrementalDb, file: SourceInput) -> BibModel {
    db.record_query(QueryLogEntry {
        kind: QueryKind::BibSemanticModel,
        file: Some(*file.identity(db)),
    });
    BibModel::build(&parsed_bib_tree_root(db, file))
}

/// A `.bib` file's distinct cite keys, sorted — a range-free projection of
/// [`bib_semantic_model`].
///
/// The per-file firewall the cross-file [`crate::project::resolved_citations`]
/// resolver consumes (the bib analog of [`file_labels`]). Stripping ranges means
/// an edit that shifts a `@entry`'s offset, or touches a field but not a key,
/// leaves this `Vec` *equal* — salsa backdates and the project-level union is not
/// rebuilt. Like [`file_labels`] it is **not** `no_eq`: `Vec<SmolStr>` is `Eq`,
/// which is what makes the firewall hold.
#[salsa::tracked(returns(ref))]
pub fn file_cite_names(db: &dyn IncrementalDb, file: SourceInput) -> Vec<SmolStr> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileCiteNames,
        file: Some(*file.identity(db)),
    });
    document_cite_names(bib_semantic_model(db, file))
}

#[salsa::tracked(returns(ref))]
pub fn file_cite_alias_names(db: &dyn IncrementalDb, file: SourceInput) -> Vec<SmolStr> {
    crate::project::citations::document_cite_alias_names(bib_semantic_model(db, file))
}

#[salsa::tracked(returns(ref))]
pub fn bib_identity_complete(db: &dyn IncrementalDb, file: SourceInput) -> bool {
    crate::project::citations::document_cite_identity_complete(bib_semantic_model(db, file))
}

/// Searchable glossary source fields are bounded and collected once per revision.
#[salsa::tracked(returns(ref))]
pub fn glossary_search_fields(db: &dyn IncrementalDb, file: SourceInput) -> Vec<(SmolStr, String)> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::GlossarySearchFields,
        file: Some(*file.identity(db)),
    });
    let root = parsed_tree_root(db, file);
    semantic_model(db, file)
        .glossary_defs()
        .iter()
        .map(|entry| {
            let mut search = entry.key.to_string();
            if let Some(command) =
                tex_ls_parser::syntax::token_at_offset(&root, entry.key_range.start())
                    .right_biased()
                    .and_then(|token| {
                        token
                            .parent_ancestors()
                            .find(|node| node.kind() == crate::syntax::SyntaxKind::COMMAND)
                    })
            {
                'groups: for group in command.children().filter(|node| {
                    node.kind() == crate::syntax::SyntaxKind::GROUP
                        && node.text_range().start() > entry.key_range.start()
                }) {
                    if search.len() >= entry.key.len() + 2048 {
                        break 'groups;
                    }
                    search.push(' ');
                    for token in group
                        .descendants_with_tokens()
                        .filter_map(rowan::NodeOrToken::into_token)
                    {
                        for ch in token.text().chars() {
                            if search.len() >= entry.key.len() + 2048 {
                                break 'groups;
                            }
                            search.push(ch);
                        }
                    }
                }
            }
            (entry.key.clone(), search)
        })
        .collect()
}

/// Cached full search fields; changing a query does not rerender the bibliography.
#[salsa::tracked(returns(ref))]
pub fn bib_search_fields(db: &dyn IncrementalDb, file: SourceInput) -> Vec<(SmolStr, String)> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::BibSearchFields,
        file: Some(*file.identity(db)),
    });
    let root = parsed_bib_tree_root(db, file);
    bib_semantic_model(db, file)
        .entries()
        .iter()
        .flat_map(|entry| {
            let search = crate::bib::render::search_text(entry, &root);
            let mut fields = Vec::new();
            for alias in entry
                .dependencies
                .iter()
                .filter(|dependency| dependency.field == "ids")
                .filter_map(|dependency| dependency.key.as_ref())
            {
                fields.push((alias.clone(), format!("{alias} {search}")));
            }
            fields.insert(0, (entry.key.clone(), search));
            fields
        })
        .collect()
}

/// A `.tex` file's citation facts: its bibliography-resource targets
/// (`\bibliography`/`\addbibresource`) and whether it carries a `\nocite{*}`
/// wildcard. The per-file firewall feeding `crate::project::resolved_citations`
/// on the `.tex` side (the document-root flag reuses `file_is_document_root`).
///
/// `Eq` for the same firewall reason as `file_labels`: a prose or `\cite` edit
/// changes neither the resource targets nor the wildcard, so it backdates and the
/// cross-file resolution memo holds. Resolves relative targets against the file's
/// own directory (`path.parent()`), like `include_edges`.
#[derive(Debug, Clone, PartialEq, Eq, salsa::SalsaValue)]
pub struct FileCiteFacts {
    pub case_sensitive: Option<bool>,
    pub bib_targets: Vec<BibTarget>,
    pub manual_keys: Vec<SmolStr>,
    pub nocite_all: bool,
}

/// Literal bibliography acquisition targets without manual citation semantics.
#[salsa::tracked(returns(ref))]
pub fn file_bibliography_targets(db: &dyn IncrementalDb, file: SourceInput) -> Vec<BibTarget> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileBibliographyTargets,
        file: Some(*file.identity(db)),
    });
    crate::project::include::collect_bib_resource_targets_with_roles(
        &parsed_tree_root(db, file),
        None,
        file_role_contexts(db, file),
    )
}

#[salsa::tracked(returns(ref))]
pub fn file_cite_facts(db: &dyn IncrementalDb, file: SourceInput) -> FileCiteFacts {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileCiteFacts,
        file: Some(*file.identity(db)),
    });
    let root = parsed_tree_root(db, file);
    FileCiteFacts {
        case_sensitive: crate::project::citations::citation_case_sensitive(&root),
        bib_targets: file_bibliography_targets(db, file).clone(),
        manual_keys: semantic_model(db, file)
            .bibitems()
            .iter()
            .map(|item| item.name.clone())
            .collect(),
        nocite_all: semantic_model(db, file).has_wildcard_nocite(),
    }
}

/// Source boundaries for manual bibliography excerpts. Names and item-head
/// ranges already live in the semantic model; cache this sorted end index so
/// hover, completion and resolution do not rescan/sort the CST on each pull.
#[salsa::tracked(returns(ref))]
pub fn manual_bib_body_ends(db: &dyn IncrementalDb, file: SourceInput) -> Vec<rowan::TextSize> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::ManualBibBodyEnds,
        file: Some(*file.identity(db)),
    });
    let mut ends: Vec<_> = semantic_model(db, file)
        .bibitems()
        .iter()
        .map(|item| item.range.start())
        .chain(
            parsed_tree_root(db, file)
                .descendants()
                .filter(|node| {
                    node.kind() == crate::syntax::SyntaxKind::END
                        && crate::ast::environment_name(node)
                            .is_some_and(|name| name == "thebibliography")
                })
                .map(|node| node.text_range().start()),
        )
        .collect();
    ends.sort_unstable();
    ends
}

/// Current definition spans are shared by navigation, references, and rename.
#[salsa::tracked(returns(ref))]
pub fn definition_sites(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Vec<crate::semantic::DefSite> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::DefinitionSites,
        file: Some(*file.identity(db)),
    });
    crate::semantic::scan_definition_sites(&parsed_tree_root(db, file))
}

#[salsa::tracked(returns(ref))]
pub fn file_outline(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Vec<crate::semantic::OutlineItem> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::Outline,
        file: Some(*file.identity(db)),
    });
    tex_ls_parser::semantic::outline::outline_with_operands(
        &parsed_tree_root(db, file),
        file_operand_contexts(db, file),
    )
}

#[salsa::tracked(returns(ref))]
pub fn file_references(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Vec<crate::external::links::FileReference> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::FileReferences,
        file: Some(*file.identity(db)),
    });
    let Some(context) = crate::project::root_views::file_context(db, file) else {
        return Vec::new();
    };
    file_references_in_context(db, file, context)
}

fn file_references_in_context(
    db: &dyn IncrementalDb,
    file: SourceInput,
    context: &crate::external::FilePathContext,
) -> Vec<crate::external::links::FileReference> {
    let root = parsed_tree_root(db, file);
    let roles = file_role_contexts(db, file);
    let mut references: Vec<crate::external::links::FileReference> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for base in &context.bases {
        for reference in crate::external::links::file_references_with_roles(
            &root,
            Some(base),
            Some(&context.root_directory),
            &context.graphics,
            roles,
        ) {
            if seen.insert(reference.clone()) {
                references.push(reference);
            }
        }
    }
    references
}

/// A root request can resolve a shared source using that root's import context.
/// Standalone requests keep the conservative default for ambiguous sources.
fn file_references_from_root(
    db: &dyn IncrementalDb,
    file: SourceInput,
    root: &std::path::Path,
) -> Vec<crate::external::links::FileReference> {
    let project = db.project_input(*file.project(db));
    let Some(bases) = crate::project::root_views::contexts(db, project, root)
        .and_then(|contexts| contexts.get(file.path(db)))
    else {
        return file_references(db, file).clone();
    };
    let root_directory = root.parent().unwrap_or(std::path::Path::new(""));
    let context = crate::external::FilePathContext {
        root_directory: root_directory.to_owned(),
        bases: bases.clone(),
        graphics: crate::project::root_views::project_sources(db, project)
            .get(root)
            .map(|root_file| root_graphics(db, *root_file).clone())
            .unwrap_or_default(),
    };
    file_references_in_context(db, file, &context)
}

#[salsa::tracked(returns(ref))]
pub(crate) fn root_graphics(db: &dyn IncrementalDb, file: SourceInput) -> Vec<PathBuf> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::RootGraphics,
        file: Some(*file.identity(db)),
    });
    let root = parsed_tree_root(db, file);
    if !crate::external::has_graphics_path(&root) {
        return Vec::new();
    }
    crate::external::inherited_graphics_with_roles(
        &root,
        file.path(db).parent().unwrap_or(Path::new("")),
        file_role_contexts(db, file),
    )
}

/// Acquisition may observe all candidate roots without selecting one for links.
#[salsa::tracked(returns(ref))]
pub fn file_discovery_references(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Vec<crate::external::links::FileReference> {
    let project = db.project_input(*file.project(db));
    let roots = crate::project::root_views::candidate_roots(db, project, file.path(db));
    if roots.len() <= 1 {
        return file_references(db, file).clone();
    }
    let mut references = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for root in roots {
        for reference in file_references_from_root(db, file, root) {
            if seen.insert(reference.clone()) {
                references.push(reference);
            }
        }
    }
    references
}

#[salsa::tracked(returns(ref))]
pub fn name_occurrences(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> crate::name_refs::NameOccurrences {
    db.record_query(QueryLogEntry {
        kind: QueryKind::NameOccurrences,
        file: Some(*file.identity(db)),
    });
    crate::name_refs::NameOccurrences::build(&parsed_tree_root(db, file))
}

/// Source membership for command lookup, including resolved installed dependencies.
#[salsa::tracked(returns(ref))]
pub(super) fn command_scope(db: &dyn IncrementalDb, origin: SourceInput) -> Vec<SourceInput> {
    let project = db.project_input(*origin.project(db));
    let members: std::collections::BTreeMap<_, _> = project
        .files(db)
        .iter()
        .filter(|input| file_kind_or_tex(input.path(db)).is_latex())
        .map(|input| (input.path(db).clone(), *input))
        .collect();
    let mut pending = crate::name_refs::macro_namespace(
        resolved_labels(db, project),
        package_graph(db, project),
        origin.path(db),
    );
    let roots = crate::name_refs::macro_roots(
        resolved_labels(db, project),
        package_graph(db, project),
        origin.path(db),
    );
    let root = if roots.len() == 1 {
        roots.first().unwrap().as_path()
    } else {
        origin.path(db).as_path()
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut result = Vec::new();
    while let Some(path) = pending.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let path = super::inputs::file_alias_target(db, project, &path).unwrap_or(&path);
        let Some(file) = members.get(path) else {
            continue;
        };
        result.push(*file);
        for reference in file_references_from_root(db, *file, root)
            .into_iter()
            .filter(|reference| reference.loads_commands)
        {
            if let crate::external::Observation::Present(path) =
                super::host::external_inputs::resolve_candidates(db, project, &reference.candidates)
                    .target
            {
                pending.push(path);
            }
        }
    }
    result
}

/// Names and signatures shared by editor features, independent of formatting.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct EditorSymbols {
    pub signatures: SignatureDb,
    pub commands: rustc_hash::FxHashSet<String>,
    pub environments: rustc_hash::FxHashSet<String>,
    /// The commands and environments last defined by the format (`latex.ltx`):
    /// the kernel, which the document and its loads have not redefined.
    pub format_commands: rustc_hash::FxHashSet<String>,
    pub format_environments: rustc_hash::FxHashSet<String>,
}

#[salsa::tracked(returns(ref))]
fn editor_declarations(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> Vec<crate::semantic::define::editor::EditorDeclaration> {
    crate::semantic::define::editor::editor_declarations_with_operands(
        &parsed_tree_root(db, file),
        file_operand_contexts(db, file),
    )
}

/// Commands whose rename would leave a literal alias source or generated name
/// unchanged. Keep this range-free projection cached independently of offsets.
#[salsa::tracked(returns(ref))]
pub fn uneditable_command_names(
    db: &dyn IncrementalDb,
    file: SourceInput,
) -> std::collections::BTreeSet<SmolStr> {
    let mut names = std::collections::BTreeSet::new();
    for declaration in editor_declarations(db, file) {
        if declaration.alias_is_name_text
            && let Some(alias) = &declaration.alias
        {
            names.insert(alias.clone());
        }
        let site = &declaration.site;
        if site.kind == crate::semantic::DefSiteKind::Command {
            let spelling = file.text(db)[site.name_range].strip_prefix('\\');
            if spelling != Some(site.name.as_str()) {
                // A later direct redefinition does not make this generated or
                // name-text declaration safe to omit from the rename edits.
                names.insert(site.name.clone());
                if let Some(spelling) = spelling {
                    names.insert(spelling.into());
                }
            }
        }
    }
    names
}

/// Preserve declaration/include order without retaining offsets. Prose edits
/// can then reuse the root's merged symbols even when every later range moves.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EditorEvent {
    Include(PathBuf),
    Declaration {
        name: SmolStr,
        kind: crate::semantic::DefSiteKind,
        signatures: Box<SignatureDb>,
        alias: Option<SmolStr>,
    },
}

#[salsa::tracked(returns(ref))]
fn editor_events(db: &dyn IncrementalDb, file: SourceInput, root: SourceInput) -> Vec<EditorEvent> {
    db.record_query(QueryLogEntry {
        kind: QueryKind::EditorEvents,
        file: Some(*file.identity(db)),
    });
    let project = db.project_input(*file.project(db));
    let mut events: Vec<_> = editor_declarations(db, file)
        .iter()
        .map(|declaration| {
            (
                declaration.site.range.start(),
                EditorEvent::Declaration {
                    name: declaration.site.name.clone(),
                    kind: declaration.site.kind,
                    signatures: Box::new(declaration.signatures.clone()),
                    alias: declaration.alias.clone(),
                },
            )
        })
        .collect();
    for reference in file_references_from_root(db, file, root.path(db))
        .into_iter()
        .filter(|reference| reference.loads_commands)
    {
        if let crate::external::Observation::Present(path) =
            super::host::external_inputs::resolve_candidates(db, project, &reference.candidates)
                .target
        {
            events.push((reference.range.start(), EditorEvent::Include(path)));
        }
    }
    events.sort_by_key(|(offset, _)| *offset);
    events.into_iter().map(|(_, event)| event).collect()
}

/// Kernel and root declarations are visited in source order, following includes.
/// Cycle guards and supplied observations keep this host-independent.
#[salsa::tracked(returns(ref))]
pub fn editor_symbols(db: &dyn IncrementalDb, origin: SourceInput) -> EditorSymbols {
    use crate::external::Observation;
    db.record_query(QueryLogEntry {
        kind: QueryKind::EditorSymbols,
        file: Some(*origin.identity(db)),
    });
    let project = db.project_input(*origin.project(db));
    let members: std::collections::BTreeMap<_, _> = project
        .files(db)
        .iter()
        .filter(|file| file_kind_or_tex(file.path(db)).is_latex())
        .map(|file| (file.path(db).clone(), *file))
        .collect();
    let mut roots = Vec::new();
    let mut format = None;
    if let Observation::Present(metadata) = project.installed(db).as_ref()
        && let Some(path) = metadata.index.by_name.get("latex.ltx")
    {
        let actual = super::inputs::file_alias_target(db, project, path).unwrap_or(path);
        format = members.get(actual).copied();
        roots.push(path.clone());
    }
    let loaders = crate::name_refs::macro_roots(
        resolved_labels(db, project),
        package_graph(db, project),
        origin.path(db),
    );
    roots.push(if loaders.len() == 1 {
        loaders.first().unwrap().clone()
    } else {
        origin.path(db).clone()
    });
    enum Work {
        File {
            path: std::path::PathBuf,
            root: SourceInput,
        },
        Declaration(SourceInput, SourceInput, usize),
    }
    let mut pending: Vec<_> = roots
        .into_iter()
        .rev()
        .filter_map(|path| {
            let actual = super::inputs::file_alias_target(db, project, &path).unwrap_or(&path);
            members
                .get(actual)
                .map(|root| Work::File { root: *root, path })
        })
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut ordered = Vec::new();
    while let Some(work) = pending.pop() {
        match work {
            Work::Declaration(file, root, index) => ordered.push((file, root, index)),
            Work::File { path, root } => {
                let path = super::inputs::file_alias_target(db, project, &path).unwrap_or(&path);
                let Some(file) = members.get(path) else {
                    continue;
                };
                if !seen.insert(path.to_path_buf()) {
                    continue;
                }
                pending.extend(editor_events(db, *file, root).iter().enumerate().rev().map(
                    |(index, event)| match event {
                        EditorEvent::Include(path) => Work::File {
                            path: path.clone(),
                            root,
                        },
                        EditorEvent::Declaration { .. } => Work::Declaration(*file, root, index),
                    },
                ));
            }
        }
    }
    let mut result = EditorSymbols::default();
    for (file, root, index) in ordered {
        let EditorEvent::Declaration {
            name,
            kind,
            signatures,
            alias,
        } = &editor_events(db, file, root)[index]
        else {
            unreachable!("only declarations are collected")
        };
        let from_format = Some(root) == format;
        if *kind == crate::semantic::DefSiteKind::Command {
            if from_format {
                result.format_commands.insert(name.to_string());
            } else {
                result.format_commands.remove(name.as_str());
            }
            let signature = alias.as_ref().and_then(|target| {
                result.signatures.command(target).cloned().or_else(|| {
                    (!result.commands.contains(target.as_str()))
                        .then(|| {
                            crate::hover::lookup_command(&result.signatures, target)
                                .map(|(sig, _)| sig.clone())
                        })
                        .flatten()
                })
            });
            result.commands.insert(name.to_string());
            result.signatures.remove_command(name);
            result.signatures.merge_from(
                signatures,
                if file == origin {
                    None
                } else {
                    file.path(db).file_stem().and_then(|s| s.to_str())
                },
            );
            if let Some(signature) = signature {
                result.signatures.insert_command(name.clone(), signature);
            }
        } else {
            if from_format {
                result.format_environments.insert(name.to_string());
            } else {
                result.format_environments.remove(name.as_str());
            }
            result.environments.insert(name.to_string());
            result.signatures.remove_environment(name);
            result.signatures.merge_from(
                signatures,
                if file == origin {
                    None
                } else {
                    file.path(db).file_stem().and_then(|s| s.to_str())
                },
            );
        }
    }
    result
        .signatures
        .merge_declarations(parse_declarations_of(db, origin));
    result
        .commands
        .extend(origin.declarations(db).command_names().map(str::to_owned));
    result
        .environments
        .extend(result.signatures.environment_names().map(str::to_owned));
    result
}
