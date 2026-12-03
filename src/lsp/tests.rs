use crate::{
    file_discovery::collect_lint_files,
    formatter::{FormatStyle, WrapMode},
    incremental::IncrementalDatabase,
    lsp::{
        client_requests::handle_client_response,
        event_loop::forward_outbound,
        inverse_search::ipc_channel,
        messages::{Outbound, WorkerJob},
        responses,
        settings::{DiagnosticSettings, EditorSettings},
        state::{Document, GlobalState},
        synchronization::{on_notification, on_watched_files_change, request_configuration},
        worker::{DispatchAction, decide, seed_bibliographies_with},
    },
    text::{PositionEncoding, TextBuffer},
};
use crossbeam_channel::unbounded;
use lsp_server::{Connection, ErrorCode, Message, Notification, RequestId, Response};
use lsp_types::{DidChangeWatchedFilesParams, FileChangeType, Uri};
use std::{
    collections::HashMap,
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::Arc,
};
use tex_ls_protocol::convert::path_to_uri;

#[cfg(unix)]
#[test]
fn response_serialization_failure_returns_an_error_instead_of_panicking() {
    use std::os::unix::ffi::OsStringExt;
    let path = PathBuf::from(std::ffi::OsString::from_vec(b"/source\xff.tex".to_vec()));
    for diagnostic in [false, true] {
        let (out_tx, out_rx) = crossbeam_channel::unbounded();
        let id = RequestId::from(55);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if diagnostic {
                responses::respond_diagnostic(id.clone(), &out_tx, || path.clone());
            } else {
                responses::respond(id.clone(), &out_tx, || path.clone());
            }
        }));
        assert!(result.is_ok(), "serialization must complete the request");
        let Outbound::Response(response) = out_rx.try_recv().unwrap() else {
            panic!("one response");
        };
        assert_eq!(response.id, id);
        assert_eq!(
            response.response_result.unwrap_err().code,
            ErrorCode::InternalError as i32
        );
        assert!(out_rx.try_recv().is_err());
    }
}

#[test]
fn bibliography_seeding_publishes_external_path_alias() {
    let project = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let main_path = project.path().join("main.tex");
    let actual_bib = external.path().join("shared.bib");
    std::fs::write(&actual_bib, "@article{present, title={Present}}\n").unwrap();

    let mut db = IncrementalDatabase::default();
    db.upsert_file(
        &main_path,
        "\\documentclass{article}\n\\bibliography{shared}\n\\cite{present}\n".to_string(),
    );
    let requested = project.path().join("shared.bib");
    let mut lookups = HashMap::new();
    let project_id = db.project_id();
    let grew = seed_bibliographies_with(&mut db, project_id, &mut lookups, |path, base| {
        assert_eq!(path, requested);
        assert_eq!(base, Some(project.path()));
        Some(actual_bib.clone())
    });

    assert!(grew);
    let citations = db.resolve_citations();
    assert!(citations.is_defined(&main_path, "present"));
    assert!(citations.is_closed(&main_path));
    assert_eq!(citations.bib_definers(&main_path), &[actual_bib]);

    assert!(!seed_bibliographies_with(
        &mut db,
        project_id,
        &mut lookups,
        |_, _| panic!("a published alias must not be looked up again")
    ));
}

fn uri(s: &str) -> Uri {
    s.parse().unwrap()
}

#[test]
fn disabled_ipc_receiver_stays_pending() {
    let (_ipc, rx) = ipc_channel(false, &EditorSettings::default(), Vec::new());
    assert!(matches!(
        rx.try_recv(),
        Err(crossbeam_channel::TryRecvError::Empty)
    ));
}

#[test]
fn decide_starts_when_idle() {
    let mut pending = HashMap::new();
    pending.insert(uri("file:///a.tex"), 1);
    assert_eq!(
        decide(None, &pending),
        DispatchAction::Start(uri("file:///a.tex"))
    );
}

#[test]
fn decide_waits_when_idle_and_empty() {
    assert_eq!(decide(None, &HashMap::new()), DispatchAction::Wait);
}

#[test]
fn decide_supersedes_only_on_newer_same_uri() {
    let a = uri("file:///a.tex");
    let mut pending = HashMap::new();
    pending.insert(a.clone(), 5);
    assert_eq!(
        decide(Some((&a, 3)), &pending),
        DispatchAction::SupersedeAndStart(a.clone())
    );
    // Same version (not strictly newer): wait.
    assert_eq!(decide(Some((&a, 5)), &pending), DispatchAction::Wait);
}

#[test]
fn decide_never_cancels_inflight_for_a_different_uri() {
    let a = uri("file:///a.tex");
    let b = uri("file:///b.tex");
    let mut pending = HashMap::new();
    pending.insert(b, 9);
    // A's analyze is in flight; only B is queued → wait, never cancel A.
    assert_eq!(decide(Some((&a, 1)), &pending), DispatchAction::Wait);
}

#[test]
fn editor_settings_namespaced_and_bare() {
    let bare = serde_json::json!({ "lineWidth": 100, "indentWidth": 4 });
    let s = EditorSettings::from_client_value(&bare).unwrap();
    assert_eq!(s.line_width, Some(100));
    assert_eq!(s.indent_width, Some(4));
    let style = s.to_format_style();
    assert_eq!(style.line_width, 100);
    assert_eq!(style.indent_width, 4);

    let namespaced = serde_json::json!({ "tex-ls": { "lineWidth": 72 } });
    let s = EditorSettings::from_client_value(&namespaced).unwrap();
    assert_eq!(s.line_width, Some(72));
    assert_eq!(s.indent_width, None);
}

#[test]
fn editor_settings_texmf() {
    let value = serde_json::json!({
        "texmf": { "enabled": false, "roots": ["/opt/texmf"], "useKpsewhich": false }
    });
    let s = EditorSettings::from_client_value(&value).unwrap();
    assert!(!s.texmf.config().enabled);
    assert!(!s.texmf.config().use_kpsewhich);
    assert_eq!(s.texmf.config().roots, vec![PathBuf::from("/opt/texmf")]);
    // Omitted entirely: the defaults (enabled, kpsewhich discovery).
    let s = EditorSettings::from_client_value(&serde_json::json!({ "lineWidth": 80 })).unwrap();
    assert!(s.texmf.config().enabled);
    assert!(s.texmf.config().use_kpsewhich);
    assert!(s.texmf.config().roots.is_empty());
}

/// A bare [`GlobalState`] with the given editor settings and an empty cache, for
/// exercising [`GlobalState::resolve_settings`].
fn state_with_editor(editor: EditorSettings) -> GlobalState {
    GlobalState {
        refreshes: Default::default(),
        diagnostic_stamp: 0,
        discovery_stamp: 0,
        active_path: None,
        supports_inlay_refresh: false,
        documents: HashMap::new(),
        editor_settings: editor,
        config_cache: HashMap::new(),
        config_errors: HashMap::new(),
        config_messages: Vec::new(),
        declarations: HashMap::new(),
        supports_pull_diagnostics: false,
        supports_diagnostic_refresh: false,
        supports_dynamic_watchers: false,
        next_request_id: 1,
        watcher_acknowledged: false,
        artifact_watches: HashMap::new(),
        artifact_watch_counts: HashMap::new(),
        scoped_editor_settings: HashMap::new(),
        pending_configuration: HashMap::new(),
        configuration_generation: 0,
        position_encoding: PositionEncoding::Utf16,
        workspace_roots: Vec::new(),
    }
}

/// A `file://` URI for `main.tex` inside `dir`.
fn file_uri_in(dir: &Path) -> Uri {
    // Go through `path_to_uri` so the URI is well-formed on Windows too,
    // where `dir.display()` yields `C:\…` (backslashes, no leading slash).
    path_to_uri(&dir.join("main.tex")).expect("file uri")
}

#[test]
fn watched_open_compiler_artifacts_invalidate_edit_context() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("main.tex");
    let paths: Vec<_> = [
        "main.aux",
        "main.log",
        "main.fls",
        "generated.tex",
        "payload.bin",
    ]
    .into_iter()
    .map(|name| dir.path().join(name))
    .collect();
    let mut state = state_with_editor(EditorSettings::default());
    for path in &paths {
        state.documents.insert(
            path_to_uri(path).unwrap(),
            Document {
                text: Arc::new(TextBuffer::new("Unsaved overlay", PositionEncoding::Utf16)),
                version: 7,
            },
        );
    }
    let (connection, _client) = Connection::memory();
    let (jobs, received) = unbounded();
    forward_outbound(
        &connection,
        &connection,
        &mut state,
        &jobs,
        Outbound::WatchArtifacts {
            source,
            paths: paths.clone(),
        },
    );
    for kind in [
        FileChangeType::Created,
        FileChangeType::Changed,
        FileChangeType::Deleted,
    ] {
        for path in &paths {
            let captured = state.diagnostic_stamp;
            on_watched_files_change(
                &connection,
                &mut state,
                &jobs,
                DidChangeWatchedFilesParams {
                    changes: vec![lsp_types::FileEvent {
                        uri: path_to_uri(path).unwrap(),
                        kind,
                    }],
                },
            );
            assert_eq!(
                state.diagnostic_stamp,
                captured + 1,
                "compiler facts use backing bytes despite an open overlay: {path:?}"
            );
            assert!(
                matches!(received.try_recv().unwrap(), WorkerJob::WatchedChange { path: changed, .. } if changed == *path)
            );
        }
    }
}

#[test]
fn artifact_guard_ownership_survives_shared_scope_and_retires_replacements() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("main.tex");
    let other = dir.path().join("other.tex");
    let shared = dir.path().join("generated.tex");
    let retired = dir.path().join("retired.tex");
    let mut state = state_with_editor(EditorSettings::default());
    for path in [&shared, &retired] {
        state.documents.insert(
            path_to_uri(path).unwrap(),
            Document {
                text: Arc::new(TextBuffer::new("Unsaved", PositionEncoding::Utf16)),
                version: 1,
            },
        );
    }
    let (connection, _client) = Connection::memory();
    let (jobs, received) = unbounded();
    let replace = |state: &mut GlobalState, source: PathBuf, paths| {
        forward_outbound(
            &connection,
            &connection,
            state,
            &jobs,
            Outbound::WatchArtifacts { source, paths },
        );
    };
    let observe = |state: &mut GlobalState, path: &Path, invalidates| {
        let captured = state.diagnostic_stamp;
        on_watched_files_change(
            &connection,
            state,
            &jobs,
            DidChangeWatchedFilesParams {
                changes: vec![lsp_types::FileEvent {
                    uri: path_to_uri(path).unwrap(),
                    kind: FileChangeType::Changed,
                }],
            },
        );
        assert_eq!(
            state.diagnostic_stamp != captured,
            invalidates,
            "ownership for {path:?}"
        );
        received.try_recv().unwrap();
    };
    replace(
        &mut state,
        source.clone(),
        vec![shared.clone(), retired.clone(), shared.clone()],
    );
    replace(&mut state, other.clone(), vec![shared.clone()]);
    observe(&mut state, &shared, true);
    replace(&mut state, source.clone(), vec![shared.clone()]);
    replace(&mut state, source.clone(), vec![shared.clone()]);
    observe(&mut state, &retired, false);
    replace(&mut state, source, vec![]);
    observe(&mut state, &shared, true);
    replace(&mut state, other, vec![]);
    observe(&mut state, &shared, false);
    assert!(state.artifact_watches.is_empty());
    assert!(state.artifact_watch_counts.is_empty());
}

#[test]
fn artifact_guard_index_retires_rename_and_removed_workspace_scopes() {
    for rename in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("main.tex");
        let artifact = dir.path().join("main.aux");
        let mut state = state_with_editor(EditorSettings::default());
        state.workspace_roots = vec![dir.path().to_owned()];
        let (connection, _client) = Connection::memory();
        let (jobs, _received) = unbounded();
        forward_outbound(
            &connection,
            &connection,
            &mut state,
            &jobs,
            Outbound::WatchArtifacts {
                source: source.clone(),
                paths: vec![artifact.clone()],
            },
        );
        assert_eq!(state.artifact_watch_counts.get(&artifact), Some(&1));
        let notification = if rename {
            Notification::new(
                "workspace/didRenameFiles".into(),
                serde_json::json!({"files": [{"oldUri": path_to_uri(&source).unwrap(), "newUri": path_to_uri(&dir.path().join("renamed.tex")).unwrap()}]}),
            )
        } else {
            Notification::new(
                "workspace/didChangeWorkspaceFolders".into(),
                serde_json::json!({"event": {"added": [], "removed": [{"uri": path_to_uri(dir.path()).unwrap(), "name": "root"}]}}),
            )
        };
        on_notification(&connection, &mut state, &jobs, notification);
        assert!(state.artifact_watches.is_empty());
        assert!(
            state.artifact_watch_counts.is_empty(),
            "no orphan refs after scope removal"
        );
    }
}

#[test]
fn artifact_guard_index_keeps_open_source_when_workspace_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("main.tex");
    let closed = dir.path().join("closed.tex");
    let artifact = dir.path().join("shared.aux");
    let mut state = state_with_editor(EditorSettings::default());
    state.workspace_roots = vec![dir.path().to_owned()];
    state.documents.insert(
        path_to_uri(&source).unwrap(),
        Document {
            text: Arc::new(TextBuffer::new("Open", PositionEncoding::Utf16)),
            version: 1,
        },
    );
    let (connection, _client) = Connection::memory();
    let (jobs, _received) = unbounded();
    for owner in [&source, &closed] {
        forward_outbound(
            &connection,
            &connection,
            &mut state,
            &jobs,
            Outbound::WatchArtifacts {
                source: owner.clone(),
                paths: vec![artifact.clone()],
            },
        );
    }
    on_notification(
        &connection,
        &mut state,
        &jobs,
        Notification::new(
            "workspace/didChangeWorkspaceFolders".into(),
            serde_json::json!({"event": {"added": [], "removed": [{"uri": path_to_uri(dir.path()).unwrap(), "name": "root"}]}}),
        ),
    );
    assert_eq!(state.artifact_watches.len(), 1);
    assert!(state.artifact_watches.contains_key(&source));
    assert_eq!(state.artifact_watch_counts.get(&artifact), Some(&1));
}

#[test]
fn installation_events_are_ignored_but_real_deleted_sources_still_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = state_with_editor(EditorSettings::default());
    let (connection, _client) = Connection::memory();
    let (jobs, received) = unbounded();
    let stamp = state.diagnostic_stamp;
    let change = |path: &std::path::Path| lsp_types::FileEvent {
        uri: path_to_uri(path).unwrap(),
        kind: FileChangeType::Deleted,
    };
    on_watched_files_change(
        &connection,
        &mut state,
        &jobs,
        DidChangeWatchedFilesParams {
            changes: vec![
                change(
                    &dir.path()
                        .join(".texmf.pqty-install/stage/tex/latex/foo.sty"),
                ),
                change(
                    &dir.path()
                        .join(".texmf.pqty-stage-123.456.0/tex/generic/config/tex-ls.toml"),
                ),
            ],
        },
    );
    assert_eq!(state.diagnostic_stamp, stamp);
    assert!(state.config_messages.is_empty());
    assert!(received.try_recv().is_err());
    let source = dir.path().join("removed/include.tex");
    on_watched_files_change(
        &connection,
        &mut state,
        &jobs,
        DidChangeWatchedFilesParams {
            changes: vec![change(&source)],
        },
    );
    assert!(
        state.config_messages.is_empty(),
        "a deleted parent is not a broken config"
    );
    assert!(
        matches!(received.try_recv().unwrap(), WorkerJob::WatchedChange { path, deleted: true, .. } if path == source)
    );
    assert_eq!(state.diagnostic_stamp, stamp + 1);
}

#[test]
fn watched_backing_preserves_open_edit_context_and_invalidates_closed_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let uri = file_uri_in(dir.path());
    let mut state = state_with_editor(EditorSettings::default());
    state.documents.insert(
        uri.clone(),
        Document {
            text: Arc::new(TextBuffer::new("Unsaved overlay", PositionEncoding::Utf16)),
            version: 7,
        },
    );
    let (connection, _client) = Connection::memory();
    let (jobs, received) = unbounded();
    let observe = |state: &mut GlobalState, uri: Uri, kind| {
        on_watched_files_change(
            &connection,
            state,
            &jobs,
            DidChangeWatchedFilesParams {
                changes: vec![lsp_types::FileEvent { uri, kind }],
            },
        );
    };
    for kind in [
        FileChangeType::Created,
        FileChangeType::Changed,
        FileChangeType::Deleted,
    ] {
        let captured = state.diagnostic_stamp;
        observe(&mut state, uri.clone(), kind);
        assert_eq!(
            state.diagnostic_stamp, captured,
            "an authoritative overlay protects pending edits"
        );
        assert!(
            matches!(received.try_recv().unwrap(), WorkerJob::WatchedChange { path, deleted, .. }
            if path == dir.path().join("main.tex") && deleted == (kind == FileChangeType::Deleted)),
            "backing still refreshes so close can restore current disk contents"
        );
    }
    for path in ["sibling.tex", "physical-alias.tex", "new.aux"] {
        let captured = state.diagnostic_stamp;
        observe(
            &mut state,
            path_to_uri(&dir.path().join(path)).unwrap(),
            FileChangeType::Created,
        );
        assert_eq!(
            state.diagnostic_stamp,
            captured + 1,
            "closed and alias inputs invalidate edits before refresh"
        );
        received.try_recv().unwrap();
    }
    let config = path_to_uri(&dir.path().join("tex-ls.toml")).unwrap();
    state.documents.insert(
        config.clone(),
        Document {
            text: Arc::new(TextBuffer::new("", PositionEncoding::Utf16)),
            version: 1,
        },
    );
    let captured = state.diagnostic_stamp;
    observe(&mut state, config, FileChangeType::Changed);
    assert!(
        state.diagnostic_stamp > captured,
        "disk configuration remains authoritative"
    );
}

#[test]
fn resolve_settings_prefers_file_config_over_editor() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("tex-ls.toml"),
        "[format]\nline-width = 100\nindent-width = 8\n",
    )
    .expect("write config");
    let mut state = state_with_editor(EditorSettings {
        line_width: Some(40),
        indent_width: Some(3),
        ..Default::default()
    });
    let resolved = state.resolve_settings(&file_uri_in(dir.path()));
    assert!(resolved.indent_width_configured);
    assert_eq!(resolved.style.line_width, 100);
    assert_eq!(resolved.style.indent_width, 8);
}

#[test]
fn resolve_settings_falls_back_to_editor_without_config() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut state = state_with_editor(EditorSettings {
        line_width: Some(40),
        indent_width: None,
        ..Default::default()
    });
    let resolved = state.resolve_settings(&file_uri_in(dir.path()));
    assert!(!resolved.indent_width_configured);
    assert_eq!(resolved.style.line_width, 40);
    // Unset editor knob keeps the built-in default.
    assert_eq!(
        resolved.style.indent_width,
        FormatStyle::default().indent_width
    );
    // A width chosen in the editor asks for paragraphs filled to it.
    assert_eq!(resolved.wrap, WrapMode::Reflow);
}

#[test]
fn authored_line_breaks_are_kept_until_a_width_or_wrap_is_configured() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut state = state_with_editor(EditorSettings::default());
    let resolved = state.resolve_settings(&file_uri_in(dir.path()));
    assert_eq!(resolved.wrap, WrapMode::Preserve);
    assert_eq!(resolved.format_style(4).wrap, WrapMode::Preserve);

    // A config file that says nothing about layout changes nothing.
    std::fs::write(
        dir.path().join("tex-ls.toml"),
        "[lint]
ignore = []
",
    )
    .expect("write config");
    let mut state = state_with_editor(EditorSettings::default());
    let resolved = state.resolve_settings(&file_uri_in(dir.path()));
    assert_eq!(resolved.wrap, WrapMode::Preserve);

    std::fs::write(
        dir.path().join("tex-ls.toml"),
        "[format]
line-width = 72
",
    )
    .expect("write config");
    let mut state = state_with_editor(EditorSettings::default());
    let resolved = state.resolve_settings(&file_uri_in(dir.path()));
    assert_eq!(resolved.wrap, WrapMode::Reflow);
    assert_eq!(resolved.style.line_width, 72);
}

#[test]
fn resolve_settings_wrap_override_from_config() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("tex-ls.toml"),
        "[format]\nwrap = \"preserve\"\n",
    )
    .expect("write config");
    let mut state = state_with_editor(EditorSettings::default());
    let resolved = state.resolve_settings(&file_uri_in(dir.path()));
    assert_eq!(resolved.wrap, WrapMode::Preserve);
}

#[test]
fn resolve_settings_stable_wrap_from_config() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("tex-ls.toml"),
        "[format]\nline-width = 100\nwrap = \"stable\"\n",
    )
    .expect("write config");
    let mut state = state_with_editor(EditorSettings::default());
    let resolved = state.resolve_settings(&file_uri_in(dir.path()));
    assert_eq!(resolved.wrap, WrapMode::Stable);
}

#[test]
fn resolve_settings_applies_lint_selection() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("tex-ls.toml"),
        "[lint]\nselect = [\"duplicate-label\"]\n",
    )
    .expect("write config");
    let mut state = state_with_editor(EditorSettings::default());
    let rules = state
        .resolve_settings(&file_uri_in(dir.path()))
        .rule_selection();
    assert!(rules.is_active("duplicate-label"));
    assert!(!rules.is_active("deprecated-command"));
    // Parse diagnostics are never filtered out.
    assert!(rules.is_active("parse"));
}

#[test]
fn resolve_settings_builds_exclude_filter_for_sibling_discovery() {
    // The resolved exclude filter is what `Worker::seed_dir` feeds to
    // `collect_lint_files`, so verify it prunes a configured directory while
    // keeping a normal sibling — the whole point of plumbing config into the
    // worker.
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("tex-ls.toml"), "exclude = [\"vendor/\"]\n")
        .expect("write config");
    std::fs::write(dir.path().join("main.tex"), "").expect("write main");
    std::fs::create_dir(dir.path().join("vendor")).expect("mkdir vendor");
    std::fs::write(dir.path().join("vendor").join("lib.tex"), "").expect("write lib");

    let mut state = state_with_editor(EditorSettings::default());
    let resolved = state.resolve_settings(&file_uri_in(dir.path()));

    let files =
        collect_lint_files(&[dir.path().to_path_buf()], &resolved.exclude).expect("collect");
    let names: Vec<_> = files
        .iter()
        .map(|(p, _)| p.strip_prefix(dir.path()).unwrap_or(p).to_path_buf())
        .collect();
    assert!(names.contains(&PathBuf::from("main.tex")));
    assert!(
        !names.iter().any(|p| p.starts_with("vendor")),
        "excluded sibling should be pruned, got {names:?}"
    );
}

#[test]
fn resolve_settings_without_config_excludes_nothing() {
    // The editor-fallback path keeps the historical unfiltered walk: a
    // `vendor/` sibling is still discovered when no `tex-ls.toml` governs.
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("main.tex"), "").expect("write main");
    std::fs::create_dir(dir.path().join("vendor")).expect("mkdir vendor");
    std::fs::write(dir.path().join("vendor").join("lib.tex"), "").expect("write lib");

    let mut state = state_with_editor(EditorSettings::default());
    let resolved = state.resolve_settings(&file_uri_in(dir.path()));
    assert!(!resolved.indent_width_configured);

    let files =
        collect_lint_files(&[dir.path().to_path_buf()], &resolved.exclude).expect("collect");
    let names: Vec<_> = files
        .iter()
        .map(|(p, _)| p.strip_prefix(dir.path()).unwrap_or(p).to_path_buf())
        .collect();
    assert!(names.contains(&PathBuf::from("main.tex")));
    assert!(names.contains(&PathBuf::from("vendor/lib.tex")));
}

#[test]
fn resolve_settings_caches_by_anchor_until_cleared() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut state = state_with_editor(EditorSettings {
        line_width: Some(40),
        indent_width: None,
        ..Default::default()
    });
    let uri = file_uri_in(dir.path());
    assert_eq!(state.resolve_settings(&uri).style.line_width, 40);
    // A later editor change is masked by the cache until it is cleared (the
    // `didChangeConfiguration` handler clears it).
    state.editor_settings.line_width = Some(72);
    assert_eq!(state.resolve_settings(&uri).style.line_width, 40);
    state.config_cache.clear();
    assert_eq!(state.resolve_settings(&uri).style.line_width, 72);
}

#[test]
fn resolve_settings_detects_nearer_config_creation_and_deletion() {
    let repo = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(repo.path().join(".git")).expect("create git boundary");
    std::fs::write(
        repo.path().join("tex-ls.toml"),
        "[format]\nline-width = 60\n",
    )
    .expect("write root config");
    let nested = repo.path().join("chapters");
    std::fs::create_dir(&nested).expect("create nested dir");
    let uri = file_uri_in(&nested);
    let mut state = state_with_editor(EditorSettings::default());

    assert_eq!(state.resolve_settings(&uri).style.line_width, 60);

    let nearer = nested.join("tex-ls.toml");
    std::fs::write(&nearer, "[format]\nline-width = 40\n").expect("write nearer config");
    assert_eq!(state.resolve_settings(&uri).style.line_width, 40);

    std::fs::remove_file(nearer).expect("remove nearer config");
    assert_eq!(state.resolve_settings(&uri).style.line_width, 60);
}

#[test]
fn invalid_configuration_keeps_last_good_settings_until_repaired() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tex-ls.toml");
    let uri = file_uri_in(dir.path());
    let mut state = state_with_editor(EditorSettings::default());
    std::fs::write(
        &path,
        "[format]\nline-width = 61\n[environments.code]\nlike = 'lstlisting'\n",
    )
    .unwrap();
    let valid = state.resolve_settings(&uri);
    std::fs::write(&path, "[format]\nline-width = 0\n").unwrap();
    state.invalidate_settings();
    let retained = state.resolve_settings(&uri);
    assert_eq!(retained.style, valid.style);
    assert_eq!(retained.declarations, valid.declarations);
    assert_eq!(state.config_messages.len(), 1);
    state.resolve_settings(&uri);
    assert_eq!(
        state.config_messages.len(),
        1,
        "unchanged errors are reported once"
    );
    std::fs::write(&path, "[format]\nline-width = 73\n").unwrap();
    assert_eq!(state.resolve_settings(&uri).style.line_width, 73);
    assert!(state.config_errors.is_empty());
}

#[test]
fn invalid_editor_settings_report_an_error() {
    assert!(EditorSettings::from_client_value(&serde_json::json!({"lineWidth": 0})).is_err());
    assert!(EditorSettings::from_client_value(&serde_json::json!({"lineWidth": "wide"})).is_err());
}

#[test]
fn resolve_settings_untitled_uses_editor_fallback_uncached() {
    let mut state = state_with_editor(EditorSettings {
        line_width: Some(55),
        indent_width: None,
        ..Default::default()
    });
    let resolved = state.resolve_settings(&uri("untitled:Untitled-1"));
    assert!(!resolved.indent_width_configured);
    assert_eq!(resolved.style.line_width, 55);
    // A non-file buffer never joins the anchor-dir cache.
    assert!(state.config_cache.is_empty());
}

#[test]
fn scoped_client_settings_use_the_most_specific_folder() {
    let mut state = state_with_editor(EditorSettings::default());
    let directory = tempfile::tempdir().unwrap();
    for (path, width) in [("project", 30), ("project/child", 50)] {
        state.scoped_editor_settings.insert(
            directory.path().join(path),
            EditorSettings {
                line_width: Some(width),
                ..Default::default()
            },
        );
    }
    assert_eq!(
        state
            .client_settings(
                &tex_ls_protocol::path_to_uri(&directory.path().join("project/main.tex")).unwrap()
            )
            .line_width,
        Some(30)
    );
    assert_eq!(
        state
            .client_settings(
                &tex_ls_protocol::path_to_uri(&directory.path().join("project/child/main.tex"))
                    .unwrap()
            )
            .line_width,
        Some(50)
    );
    assert_eq!(
        state
            .client_settings(
                &tex_ls_protocol::path_to_uri(&directory.path().join("project-other/main.tex"))
                    .unwrap()
            )
            .line_width,
        None
    );
}

#[test]
fn client_configuration_is_atomic_scoped_and_ignores_replaced_requests() {
    let mut state = state_with_editor(EditorSettings::default());
    let directory = tempfile::tempdir().unwrap();
    state.workspace_roots = vec![directory.path().join("p"), directory.path().join("q")];
    let (server, client) = Connection::memory();
    let (jobs, _) = unbounded();
    let request = |state: &mut GlobalState| {
        request_configuration(&server, state);
        let Message::Request(request) = client.receiver.recv().unwrap() else {
            panic!("request");
        };
        assert_eq!(
            request.params["items"][0]["scopeUri"],
            tex_ls_protocol::path_to_uri(&directory.path().join("p"))
                .unwrap()
                .as_str()
        );
        request.id
    };
    let id = request(&mut state);
    handle_client_response(
        &server,
        &mut state,
        &jobs,
        "workspace/configuration",
        Response::new_ok(id, serde_json::json!([{"lineWidth":30},{"lineWidth":40}])),
    );
    let old = request(&mut state);
    let current = request(&mut state);
    handle_client_response(
        &server,
        &mut state,
        &jobs,
        "workspace/configuration",
        Response::new_ok(old, serde_json::json!([{"lineWidth":60},{"lineWidth":60}])),
    );
    handle_client_response(
        &server,
        &mut state,
        &jobs,
        "workspace/configuration",
        Response::new_ok(
            current,
            serde_json::json!([{"lineWidth":70},{"lineWidth":0}]),
        ),
    );
    for (path, width) in [("p/a.tex", 30), ("q/a.tex", 40)] {
        assert_eq!(
            state
                .client_settings(
                    &tex_ls_protocol::path_to_uri(&directory.path().join(path)).unwrap()
                )
                .line_width,
            Some(width)
        );
    }
    assert_eq!(state.config_messages.len(), 1);
}

#[test]
fn server_acknowledgements_track_registration_and_refusal() {
    let mut state = state_with_editor(EditorSettings::default());
    let (server, _client) = Connection::memory();
    let (jobs, _) = unbounded();
    for (result, expected) in [
        (Ok(serde_json::Value::Null), true),
        (Ok(serde_json::json!({})), false),
    ] {
        handle_client_response(
            &server,
            &mut state,
            &jobs,
            "client/registerCapability",
            Response {
                id: RequestId::from(1),
                response_result: result,
            },
        );
        assert_eq!(state.watcher_acknowledged, expected);
    }
    handle_client_response(
        &server,
        &mut state,
        &jobs,
        "client/registerCapability",
        Response::new_err(RequestId::from(1), -32603, "refused".into()),
    );
    assert!(!state.watcher_acknowledged);
}

#[test]
fn build_only_configuration_preserves_editor_formatting_and_diagnostic_policy() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("tex-ls.toml");
    std::fs::write(&config, "[build]\naux-dir = 'out'\n").unwrap();
    let mut state = state_with_editor(EditorSettings {
        line_width: Some(97),
        indent_width: Some(7),
        diagnostics: DiagnosticSettings { compiler: false },
        ..Default::default()
    });
    let uri = file_uri_in(dir.path());
    let resolved = state.resolve_settings(&uri);
    assert_eq!(resolved.style.line_width, 97);
    assert_eq!(resolved.style.indent_width, 7);
    assert!(!resolved.indent_width_configured);
    assert!(resolved.rules.external.sources.is_empty());
    assert_eq!(resolved.build.aux_dir, Some("out".into()));
    // Explicitly setting even the default value must override the editor.
    std::fs::write(&config, "[format]\nline-width = 80\n").unwrap();
    state.invalidate_settings();
    let resolved = state.resolve_settings(&uri);
    assert_eq!(resolved.style.line_width, 80);
    assert_eq!(resolved.style.indent_width, 7);
    assert!(!resolved.indent_width_configured);
    std::fs::write(&config, "[format]\nindent-width = 2\n").unwrap();
    state.invalidate_settings();
    let resolved = state.resolve_settings(&uri);
    assert_eq!(resolved.style.line_width, 97);
    assert_eq!(resolved.style.indent_width, 2);
    assert!(resolved.indent_width_configured);
}

#[test]
fn relative_texmf_roots_are_scoped_and_ambiguous_roots_are_rejected() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let settings = EditorSettings::from_client_value(&serde_json::json!({
        "texmf": {"roots": ["packages"], "explicitOnly": true}
    }))
    .unwrap();
    let one = settings
        .clone()
        .with_workspace_roots(&[first.path().into()])
        .unwrap();
    let two = settings
        .clone()
        .with_workspace_roots(&[second.path().into()])
        .unwrap();
    assert_eq!(
        one.texmf.config().roots,
        vec![first.path().join("packages")]
    );
    assert_eq!(
        two.texmf.config().roots,
        vec![second.path().join("packages")]
    );
    assert!(settings.clone().with_workspace_roots(&[]).is_err());
    assert!(
        settings
            .with_workspace_roots(&[first.path().into(), second.path().into()])
            .is_err()
    );
}

mod propagated_cancellation {
    use super::*;
    use salsa::Setter;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    #[salsa::db]
    trait QueryDb: salsa::Database {
        fn pause_query(&self);
    }

    #[salsa::db]
    #[derive(Clone)]
    struct Database {
        storage: salsa::Storage<Self>,
        entered: crossbeam_channel::Sender<()>,
        release: crossbeam_channel::Receiver<()>,
        genuine_panic: bool,
    }

    #[salsa::db]
    impl salsa::Database for Database {}

    #[salsa::db]
    impl QueryDb for Database {
        fn pause_query(&self) {
            self.entered.send(()).unwrap();
            self.release.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(!self.genuine_panic, "fixture query panic");
        }
    }

    #[salsa::input]
    struct Input {
        value: u32,
    }

    #[salsa::tracked]
    fn query(db: &dyn QueryDb, input: Input) -> u32 {
        let value = *input.value(db);
        db.pause_query();
        db.unwind_if_revision_cancelled();
        value
    }

    fn observe_propagation(db: &Database, input: Input, observed: &AtomicBool) -> u32 {
        let payload = std::panic::catch_unwind(AssertUnwindSafe(|| query(db, input)))
            .expect_err("the waiting query must fail with the producer");
        observed.store(
            matches!(
                payload.downcast_ref::<salsa::Cancelled>(),
                Some(salsa::Cancelled::PropagatedPanic)
            ),
            Ordering::Relaxed,
        );
        std::panic::resume_unwind(payload)
    }

    struct QueryResponse<'a> {
        db: &'a Database,
        input: Input,
        observed: &'a AtomicBool,
    }

    impl serde::Serialize for QueryResponse<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.serialize_u32(observe_propagation(self.db, self.input, self.observed))
        }
    }

    fn response_after_query_failure(
        pending_write: bool,
        diagnostic: bool,
        during_serialization: bool,
    ) -> (Response, usize) {
        let (entered_tx, entered_rx) = crossbeam_channel::unbounded();
        let (release_tx, release_rx) = crossbeam_channel::unbounded();
        let (blocked_tx, blocked_rx) = crossbeam_channel::unbounded();
        let (cancelled_tx, cancelled_rx) = crossbeam_channel::unbounded();
        let mut db = Database {
            storage: salsa::Storage::new(Some(Box::new(move |event| match event.kind {
                salsa::EventKind::WillBlockOn { .. } => {
                    blocked_tx.send(()).unwrap();
                }
                salsa::EventKind::DidSetCancellationFlag => {
                    let _ = cancelled_tx.send(());
                }
                _ => {}
            }))),
            entered: entered_tx,
            release: release_rx,
            genuine_panic: !pending_write,
        };
        let input = Input::new(&db, 1);
        let owner_db = db.clone();
        let owner = std::thread::spawn(move || {
            std::panic::catch_unwind(AssertUnwindSafe(|| query(&owner_db, input)))
                .expect_err("the query owner must cancel or panic")
        });
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();

        let waiter_db = db.clone();
        let observed = Arc::new(AtomicBool::new(false));
        let checks = Arc::new(AtomicUsize::new(0));
        let waiter_observed = observed.clone();
        let waiter_checks = checks.clone();
        let (out_tx, out_rx) = crossbeam_channel::unbounded();
        let id = RequestId::from(700);
        let request_id = id.clone();
        let waiter = std::thread::spawn(move || {
            let check = || {
                waiter_checks.fetch_add(1, Ordering::Relaxed);
                salsa::Database::unwind_if_revision_cancelled(&waiter_db);
            };
            if during_serialization {
                let compute = || QueryResponse {
                    db: &waiter_db,
                    input,
                    observed: &waiter_observed,
                };
                if diagnostic {
                    responses::respond_diagnostic_with_cancellation_check(
                        request_id, &out_tx, check, compute,
                    );
                } else {
                    responses::respond_with_cancellation_check(request_id, &out_tx, check, compute);
                }
            } else {
                let compute = || observe_propagation(&waiter_db, input, &waiter_observed);
                if diagnostic {
                    responses::respond_diagnostic_with_cancellation_check(
                        request_id, &out_tx, check, compute,
                    );
                } else {
                    responses::respond_with_cancellation_check(request_id, &out_tx, check, compute);
                }
            }
        });
        blocked_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let writer = if pending_write {
            Some(std::thread::spawn(move || {
                input.set_value(&mut db).to(2);
            }))
        } else {
            drop(db);
            None
        };
        if pending_write {
            cancelled_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        release_tx.send(()).unwrap();
        let owner_payload = owner.join().unwrap();
        waiter.join().unwrap();
        if let Some(writer) = writer {
            writer.join().unwrap();
        }
        // Check semantic/race premises after all handles retire, so a failing
        // response assertion never strands a writer waiting on its snapshots.
        if pending_write {
            assert!(matches!(
                owner_payload.downcast_ref::<salsa::Cancelled>(),
                Some(salsa::Cancelled::PendingWrite)
            ));
        } else {
            assert_eq!(
                owner_payload
                    .downcast_ref::<&'static str>()
                    .copied()
                    .or_else(|| owner_payload.downcast_ref::<String>().map(String::as_str)),
                Some("fixture query panic")
            );
        }
        assert!(
            observed.load(Ordering::Relaxed),
            "the waiter must observe actual propagated cancellation"
        );
        let Outbound::Response(response) = out_rx.try_recv().unwrap() else {
            panic!("one response");
        };
        assert_eq!(response.id, id);
        assert!(out_rx.try_recv().is_err(), "one terminal response");
        (response, checks.load(Ordering::Relaxed))
    }

    #[test]
    fn propagated_write_cancellation_requests_diagnostic_retry() {
        let (response, checks) = response_after_query_failure(true, true, false);
        let error = response.response_result.unwrap_err();
        assert_eq!(error.code, ErrorCode::ServerCancelled as i32);
        assert_eq!(
            error.data,
            Some(serde_json::json!({"retriggerRequest": true}))
        );
        assert_eq!(checks, 1);
    }

    #[test]
    fn propagated_write_cancellation_invalidates_regular_reads() {
        let (response, checks) = response_after_query_failure(true, false, false);
        let error = response.response_result.unwrap_err();
        assert_eq!(error.code, ErrorCode::ContentModified as i32);
        assert!(error.data.is_none());
        assert_eq!(checks, 1);
    }

    #[test]
    fn propagated_write_cancellation_during_serialization_requests_retry() {
        let (response, checks) = response_after_query_failure(true, true, true);
        let error = response.response_result.unwrap_err();
        assert_eq!(error.code, ErrorCode::ServerCancelled as i32);
        assert_eq!(
            error.data,
            Some(serde_json::json!({"retriggerRequest": true}))
        );
        assert_eq!(checks, 1);
    }

    #[test]
    fn propagated_genuine_query_panic_remains_an_internal_error() {
        for diagnostic in [false, true] {
            for during_serialization in [false, true] {
                let (response, checks) =
                    response_after_query_failure(false, diagnostic, during_serialization);
                let error = response.response_result.unwrap_err();
                assert_eq!(error.code, ErrorCode::InternalError as i32);
                assert!(error.data.is_none());
                assert_eq!(checks, 1);
            }
        }
    }
}
