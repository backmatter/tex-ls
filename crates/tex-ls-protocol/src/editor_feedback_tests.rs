//! What a person editing a document sees first: the completion list, the
//! quick-fix menu and the text of a diagnostic.
use crate::{
    actions::compute_code_actions, completion::compute_completion, convert::path_to_uri,
    response_policy::ResponsePolicy,
};
use lsp_types::{CodeActionKind, CodeActionResponse, CompletionItem, Position, Range};
use serde_json::{Value, json};
use std::path::PathBuf;
use tex_ls_analysis::{
    incremental::IncrementalDatabase,
    linter::RuleSelection,
    source::FileKind,
    text::{LineIndex, PositionEncoding},
};

const ENC: PositionEncoding = PositionEncoding::Utf16;

/// A one-file project holding `marked` with its `|` cursor removed.
fn document(marked: &str) -> (IncrementalDatabase, PathBuf, String, Position) {
    let cursor = marked.find('|').expect("a `|` cursor");
    let source = marked.replacen('|', "", 1);
    let path = PathBuf::from(fixture_path!("/feedback/main.tex"));
    let mut db = IncrementalDatabase::default();
    db.apply_change(&path, source.as_str(), None);
    let (line, character) = LineIndex::with_encoding(&source, ENC).position(cursor);
    (db, path, source, Position::new(line, character))
}

fn completions(marked: &str) -> Vec<CompletionItem> {
    let (db, path, _, position) = document(marked);
    compute_completion(
        &db.snapshot(),
        &path_to_uri(&path).unwrap(),
        &path,
        ENC,
        position,
    )
    .items
}

fn new_text(item: &CompletionItem) -> String {
    match item.text_edit.as_ref().expect("a text edit") {
        lsp_types::CompletionItemTextEdit::TextEdit(edit) => edit.new_text.clone(),
        lsp_types::CompletionItemTextEdit::InsertReplaceEdit(edit) => edit.new_text.clone(),
    }
}

fn actions(marked: &str, only: Option<&[CodeActionKind]>) -> (String, Vec<lsp_types::CodeAction>) {
    let (db, path, source, position) = document(marked);
    let actions = compute_code_actions(
        &db.snapshot(),
        &path_to_uri(&path).unwrap(),
        &path,
        FileKind::Tex,
        Range::new(position, position),
        only,
        &RuleSelection::resolve(None, &[]).0,
        ENC,
    )
    .into_iter()
    .filter_map(|action| match action {
        CodeActionResponse::CodeAction(action) => Some(action),
        CodeActionResponse::Command(_) => None,
    })
    .collect();
    (source, actions)
}

fn apply(source: &str, action: &lsp_types::CodeAction) -> String {
    let index = LineIndex::with_encoding(source, ENC);
    let mut edits: Vec<_> = action
        .edit
        .as_ref()
        .and_then(|edit| edit.changes.as_ref())
        .expect("changes")
        .values()
        .flatten()
        .map(|edit| {
            (
                index.offset_at(edit.range.start.line, edit.range.start.character),
                index.offset_at(edit.range.end.line, edit.range.end.character),
                edit.new_text.as_str(),
            )
        })
        .collect();
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.0));
    let mut result = source.to_owned();
    for (start, end, text) in edits {
        result.replace_range(start..end, text);
    }
    result
}

#[test]
fn a_short_prefix_keeps_the_names_that_start_with_it() {
    // Many loaded packages contribute names that merely contain s, e, c in
    // order; none of them may push `\section` or the project's macro out.
    let items = completions(
        "\\documentclass{article}\n\\usepackage{amsmath,amssymb,graphicx,hyperref,tikz,pgfplots,biblatex,siunitx,listings,xcolor,booktabs,cleveref}\n\\newcommand{\\secref}[1]{Section~\\ref{#1}}\n\\begin{document}\n\\sec|\n\\end{document}\n",
    );
    assert_eq!(items.len(), crate::completion::rank::RESULT_LIMIT);
    let labels: Vec<_> = items.iter().map(|item| item.label.as_str()).collect();
    let prefixed = labels
        .iter()
        .take_while(|label| label.to_lowercase().starts_with("sec"))
        .count();
    assert!(
        labels[prefixed..]
            .iter()
            .all(|label| !label.to_lowercase().starts_with("sec")),
        "every name starting with the prefix precedes every looser match: {labels:?}"
    );
    for wanted in ["section", "secref", "sectionmark"] {
        assert!(labels[..prefixed].contains(&wanted), "{wanted}: {labels:?}");
    }
    // The exact name, then what the document defines and loads, then the kernel.
    assert_eq!(labels[0], "sec");
    let position = |name| labels.iter().position(|label| *label == name).unwrap();
    assert!(position("secref") < position("section"), "{labels:?}");
    assert!(position("section") < 12, "{labels:?}");
}

#[test]
fn a_backslash_before_a_line_break_space_or_symbol_offers_commands() {
    // A `\` typed at the end of a line, or before a space or punctuation, lexes
    // as the first half of a control symbol. It still opens the command list.
    for marked in [
        "\\documentclass{article}\n\\begin{document}\n\\|\n\\end{document}\n",
        "\\documentclass{article}\r\n\\begin{document}\r\n\\|\r\n\\end{document}\r\n",
        "\\documentclass{article}\n\\begin{document}\nSee \\| here.\n\\end{document}\n",
        "\\documentclass{article}\n\\begin{document}\nSee \\|, here.\n\\end{document}\n",
    ] {
        let (db, path, _, position) = document(marked);
        let list = compute_completion(
            &db.snapshot(),
            &path_to_uri(&path).unwrap(),
            &path,
            ENC,
            position,
        );
        // More names exist than one reply carries, so the editor asks again
        // as the name grows.
        assert!(list.is_incomplete, "{marked:?}");
        assert_eq!(
            list.items.len(),
            crate::completion::rank::RESULT_LIMIT,
            "{marked:?}"
        );
        for item in &list.items {
            assert_eq!(
                item.kind,
                Some(lsp_types::CompletionItemKind::Function),
                "{marked:?}: {}",
                item.label
            );
            // The name goes in at the cursor and keeps what follows the `\`.
            let Some(lsp_types::CompletionItemTextEdit::TextEdit(edit)) = &item.text_edit else {
                panic!("{marked:?}: {} has no text edit", item.label);
            };
            assert_eq!(
                edit.range,
                Range::new(position, position),
                "{marked:?}: {}",
                item.label
            );
        }
    }
}

#[test]
fn a_bare_backslash_lists_the_kernel_without_imported_or_observed_detours() {
    // Nothing is loaded or defined, so the list is the kernel's names in order.
    // The vocabularies the kernel imports (tagpdf, the PDF management) are part
    // of it, not packages the document chose.
    let document = "\\documentclass{article}\n\\begin{document}\n\\|\n\\end{document}\n";
    let items = completions(document);
    assert_eq!(items.len(), crate::completion::rank::RESULT_LIMIT);
    let labels: Vec<_> = items.iter().map(|item| item.label.to_lowercase()).collect();
    assert!(labels.is_sorted(), "{labels:?}");
    let items = completions(&document.replace("\\|", "\\hrefp|"));
    let item = items.iter().find(|item| item.label == "hrefpdf").unwrap();
    assert_eq!(item.detail, None, "the article class does not provide it");
    // A document that already uses `\begin` still gets it as a kernel command,
    // not as an undeclared name ranked after every other.
    let items = completions(&document.replace("\\|", "\\b|"));
    let begin = items
        .iter()
        .find(|item| item.label == "begin")
        .expect("`\\begin` is offered");
    assert_eq!(begin.detail, None);
}

#[test]
fn format_definitions_rank_as_kernel_and_split_names_last() {
    use tex_ls_analysis::external::{
        ExternalInputKind, ExternalInputs, InstalledMetadata, Observation,
    };
    use tex_ls_analysis::project::texmf::TexmfIndex;
    // The document's macros, then the kernel the format defines, then the
    // names the lexer splits at the cursor: the document's before the format's.
    // `@` is a letter under `\makeatletter` until `\makeatother` or the end of
    // the group, and `_` and `:` are letters in expl3 code.
    let template = "\\documentclass{article}\n\\newcommand{\\zzdoc}{}\n\\makeatletter\n\\def\\zz@mine{}\nA\n\\makeatother\n\\ExplSyntaxOn\n\\cs_new:Npn \\zz_mine:n #1 {}\nB\n\\ExplSyntaxOff\n\\begingroup\\makeatletter\\endgroup\n\\begin{document}\nC\n\\end{document}\n";
    for (cursor, expected) in [
        (
            "A",
            ["zz@mine", "zzdoc", "zz@internal", "zzformat", "zz_mine:n"],
        ),
        (
            "B",
            ["zz_mine:n", "zzdoc", "zzformat", "zz@mine", "zz@internal"],
        ),
        (
            "C",
            ["zzdoc", "zzformat", "zz@mine", "zz_mine:n", "zz@internal"],
        ),
    ] {
        let marked = ["A", "B", "C"]
            .into_iter()
            .fold(template.to_owned(), |marked, place| {
                marked.replace(
                    &format!("\n{place}\n"),
                    if place == cursor { "\n\\zz|\n" } else { "\n" },
                )
            });
        let (mut db, path, _, position) = document(&marked);
        let format = path.parent().unwrap().join("texmf/latex.ltx");
        let token = db
            .begin_external_refresh(db.project_id(), ExternalInputKind::Installed)
            .unwrap();
        db.apply_external_inputs(
            token,
            ExternalInputs::Installed(Observation::Present(InstalledMetadata {
                toolchain: "test".into(),
                index: TexmfIndex::from_files([("latex.ltx".into(), format.clone())].into()),
            })),
        )
        .unwrap();
        db.apply_change(
            &format,
            "\\def\\zz@internal{}\n\\def\\zzformat{}\n\\def\\@author{}\n\\def\\@date{}\n",
            None,
        );
        let snapshot = db.snapshot();
        let uri = path_to_uri(&path).unwrap();
        let labels: Vec<_> = compute_completion(&snapshot, &uri, &path, ENC, position)
            .items
            .into_iter()
            .map(|item| item.label)
            .collect();
        assert_eq!(labels[..expected.len()], expected, "at {cursor}");
        if cursor == "C" {
            // A bare `\` opens on names the document can type, not on kernel
            // internals.
            let bare = Position::new(position.line, position.character - 2);
            let items = compute_completion(&snapshot, &uri, &path, ENC, bare).items;
            assert!(
                items
                    .iter()
                    .all(|item| item.label.len() == 1 || !item.label.contains(['@', '_', ':'])),
                "{:?}",
                items.iter().map(|item| &item.label).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn completion_names_the_package_that_provides_a_command() {
    let source = "\\documentclass{beamer}\n\\usepackage{amsmath,graphicx}\n\\begin{document}\n\\|\n\\end{document}\n";
    for (prefix, label, detail) in [
        ("bolds", "boldsymbol", Some("amsmath")),
        ("includeg", "includegraphics", Some("graphicx")),
        ("framet", "frametitle", Some("beamer class")),
        ("usethe", "usetheme", Some("beamer class")),
        // Not loaded here: the packages that define it.
        ("toprul", "toprule", Some("booktabs")),
        // The kernel needs no attribution.
        ("sectio", "section", None),
    ] {
        let items = completions(&source.replace("\\|", &format!("\\{prefix}|")));
        let item = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("{label} is offered"));
        assert_eq!(item.detail.as_deref(), detail, "{label}");
    }
    let items = completions(
        "\\documentclass{article}\n\\usepackage{amsmath}\n\\begin{document}\n\\begin{ali|\n\\end{document}\n",
    );
    let align = items.iter().find(|item| item.label == "align").unwrap();
    assert_eq!(align.detail.as_deref(), Some("amsmath"));
}

#[test]
fn completion_offers_argument_snippets() {
    let document = "\\documentclass{article}\n\\usepackage{amsmath,graphicx}\n\\newcommand{\\pair}[2]{(#1, #2)}\n\\begin{document}\n\\|\n\\end{document}\n";
    for (prefix, label, text) in [
        ("fra", "frac", "frac{$1}{$2}"),
        ("includeg", "includegraphics", "includegraphics[$1]{$2}"),
        // A short title is the exception, not the call.
        ("sectio", "section", "section{$1}"),
        ("textb", "textbf", "textbf{$1}"),
        ("pai", "pair", "pair{$1}{$2}"),
    ] {
        let items = completions(&document.replace("\\|", &format!("\\{prefix}|")));
        let item = items.iter().find(|item| item.label == label).unwrap();
        assert_eq!(new_text(item), text, "{label}");
        assert_eq!(
            item.insert_text_format,
            Some(lsp_types::InsertTextFormat::Snippet),
            "{label}"
        );
    }
    // No arguments: plain text. Arguments already written: the name alone.
    let items = completions(&document.replace("\\|", "\\maketi|"));
    let item = items.iter().find(|item| item.label == "maketitle").unwrap();
    assert_eq!(new_text(item), "maketitle");
    assert_eq!(item.insert_text_format, None);
    let items = completions(&document.replace("\\|", "\\textb|{bold}"));
    let item = items.iter().find(|item| item.label == "textbf").unwrap();
    assert_eq!(new_text(item), "textbf");

    // An environment arrives with its `\end` and its mandatory arguments.
    let items = completions("\\documentclass{article}\n\\begin{document}\n\\begin{tabula|\n");
    let item = items.iter().find(|item| item.label == "tabular").unwrap();
    assert_eq!(new_text(item), "tabular}{$1}\n\t$0\n\\\\end{tabular}");
    let items = completions("\\documentclass{article}\n\\begin{document}\n\\begin{itemi|\n");
    let item = items.iter().find(|item| item.label == "itemize").unwrap();
    assert_eq!(new_text(item), "itemize}\n\t$0\n\\\\end{itemize}");

    // A client without snippet support gets the plain name.
    let items = completions(&document.replace("\\|", "\\fra|"));
    let mut value =
        serde_json::to_value(items.iter().find(|item| item.label == "frac").unwrap()).unwrap();
    ResponsePolicy::new(&json!({"capabilities":{}})).response(
        "completionItem/resolve",
        None,
        &mut value,
    );
    assert_eq!(value["textEdit"]["newText"], "frac");
    assert_eq!(value["insertTextFormat"], 1);
}

#[test]
fn an_unclosed_environment_gets_a_preferred_fix_and_no_rewrite_menu() {
    for (marked, fixed) in [
        (
            "\\begin{document}\n  \\begin{itemize}|\n    \\item a\n\n\\end{document}\n",
            "\\begin{document}\n  \\begin{itemize}\n    \\item a\n  \\end{itemize}\n\n\\end{document}\n",
        ),
        (
            "\\begin{document}\nText.\n|\\begin{center}\nmore",
            "\\begin{document}\nText.\n\\begin{center}\nmore\n\\end{center}",
        ),
    ] {
        let (source, actions) = actions(marked, None);
        let fixes: Vec<_> = actions
            .iter()
            .filter(|action| action.title.starts_with("Add missing \\end{"))
            .collect();
        assert_eq!(fixes.len(), 1, "{marked}: {actions:?}");
        assert_eq!(fixes[0].kind, Some(CodeActionKind::QuickFix));
        assert_eq!(fixes[0].is_preferred, Some(true));
        assert!(
            fixes[0].diagnostics.as_ref().is_some_and(|d| d.len() == 1),
            "the fix names the parse error it resolves"
        );
        let repaired = apply(&source, fixes[0]);
        assert!(repaired.starts_with(fixed), "{repaired:?}");
        assert!(
            !actions
                .iter()
                .any(|action| action.kind
                    == Some(CodeActionKind::from("refactor.rewrite.environment"))),
            "{marked}: an unclosed environment is not offered a rename of its parent"
        );
    }
    // A closed environment has nothing to add.
    let (_, actions) = actions("\\begin{center}|\nx\n\\end{center}\n", None);
    assert!(
        !actions
            .iter()
            .any(|action| action.title.starts_with("Add missing"))
    );
}

#[test]
fn the_environment_menu_is_short_and_starts_with_the_closest_choice() {
    let kind = CodeActionKind::from("refactor.rewrite.environment");
    let titles = |marked: &str| -> Vec<String> {
        actions(marked, Some(std::slice::from_ref(&kind)))
            .1
            .into_iter()
            .map(|action| action.title)
            .collect()
    };
    let equation = titles(
        "\\documentclass{article}\n\\usepackage{amsmath}\n\\begin{document}\n\\begin{equ|ation}\nx\n\\end{equation}\n\\end{document}\n",
    );
    assert!(!equation.is_empty() && equation.len() <= 8, "{equation:?}");
    assert_eq!(equation[0], "Change environment to equation*");
    let center = titles("\\begin{document}\n\\begin{cen|ter}\nx\n\\end{center}\n\\end{document}\n");
    assert!(!center.is_empty() && center.len() <= 8, "{center:?}");
    assert!(!center.iter().any(|title| title.ends_with(" document")));
    // The document environment itself is never renamed.
    assert!(titles("\\begin{document}\n|x\n\\end{document}\n").is_empty());
}

#[test]
fn diagnostics_and_titles_reach_a_plain_client_without_markdown() {
    let (db, path, _, _) = document(
        "\\documentclass{article}\n\\begin{document}\n{\\bf bold} \\tem|\n\\end{document}\n",
    );
    let snapshot = db.snapshot();
    let diagnostics = crate::diagnostics::analyze_tex(
        &snapshot,
        &path,
        &RuleSelection::resolve(None, &[]).0,
        ENC,
    )
    .unwrap();
    let mut report = json!({"kind":"full","items":diagnostics});
    let policy = ResponsePolicy::new(&json!({"capabilities":{"textDocument":{
        "diagnostic":{}, "codeAction":{"codeActionLiteralSupport":{}}
    }}}));
    policy.response("textDocument/diagnostic", None, &mut report);
    let messages: Vec<_> = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["message"].as_str().expect("a plain string").to_owned())
        .collect();
    assert!(
        messages
            .iter()
            .any(|m| m.starts_with("Unknown command ‘\\tem’")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m.starts_with("‘\\bf’ is deprecated")),
        "{messages:?}"
    );
    assert!(
        messages.iter().all(|message| !message.contains('`')),
        "{messages:?}"
    );

    let uri = path_to_uri(&path).unwrap();
    let whole = Range::new(Position::new(0, 0), Position::new(4, 0));
    let mut actions = serde_json::to_value(compute_code_actions(
        &snapshot,
        &uri,
        &path,
        FileKind::Tex,
        whole,
        None,
        &RuleSelection::resolve(None, &[]).0,
        ENC,
    ))
    .unwrap();
    policy.response("textDocument/codeAction", None, &mut actions);
    let titles: Vec<_> = actions
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|action| action["title"].as_str())
        .collect();
    assert!(!titles.is_empty());
    assert!(
        titles.iter().all(|title| !title.contains('`')),
        "{titles:?}"
    );
    fn messages_in(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(object) => {
                if let Some(message) = object.get("message").and_then(Value::as_str) {
                    out.push(message.to_owned());
                }
                object.values().for_each(|value| messages_in(value, out));
            }
            Value::Array(items) => items.iter().for_each(|value| messages_in(value, out)),
            _ => {}
        }
    }
    let mut echoed = Vec::new();
    messages_in(&actions, &mut echoed);
    assert!(
        echoed.iter().all(|message| !message.contains('`')),
        "{echoed:?}"
    );
}

#[test]
fn a_labelled_equation_is_one_outline_entry() {
    let (db, path, _, _) = document(
        "\\documentclass{article}\n\\begin{document}\n\\section{Results}\n\\begin{equation}\n  E = mc^2 \\label{eq:energy}\n\\end{equation}\n\\begin{figure}\n\\caption{A}\\label{fig:a}\n\\end{figure}|\n\\end{document}\n",
    );
    let symbols = crate::symbols::compute_symbols(
        &db.snapshot(),
        &path,
        ENC,
        &crate::presentation::OutlineOptions::default(),
    );
    fn names(items: &[lsp_types::DocumentSymbol], depth: usize, out: &mut Vec<String>) {
        for item in items {
            out.push(format!("{}{}", "  ".repeat(depth), item.name));
            names(item.children.as_deref().unwrap_or_default(), depth + 1, out);
        }
    }
    let mut outline = Vec::new();
    names(&symbols, 0, &mut outline);
    assert_eq!(
        outline,
        ["Results", "  Equation: eq:energy", "  figure", "    fig:a"]
    );
}
