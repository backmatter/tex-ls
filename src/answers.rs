//! Answers to the requests of an editor, written straight as JSON.
use crate::build::Placed;
use crate::complete::{Answer, Completion, Files, Sort, Source};
use crate::format::Part;
use crate::hash::hash;
use crate::help::Target;
use crate::json::Json;
use crate::look::{BOLD, ITALIC, Painted, colors, html};
use crate::project::{FileId, FileKind, Project, Space, normal};
use crate::query::{Name, Site, Symbol};
use crate::rows::{Align, Cell};
use crate::rules::{self, Diagnostic, Severity};
use crate::scan::Kind;
use crate::session::{Host, Reply, Session, write_range};
use crate::text::position;
use crate::uri::{from_uri, slashed, to_uri};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

const INVALID: i32 = -32602;
const FAILED: i32 = -32803;
/// Lets VS Code open its list, and say nothing if there is nothing in it.
const CONTINUE: &str =
    r#","command":{"title":"","command":"editor.action.triggerSuggest","arguments":[{"auto":true}]}"#;

fn symbol_kind(symbol: &Symbol) -> u32 {
    match symbol.kind {
        Kind::Section => 2,
        Kind::Label => 14,
        Kind::Macro => 12,
        Kind::EnvDef => 5,
        // Citet finds the entries of a bibliography by this kind.
        _ => 19,
    }
}

/// Other names for an environment, and where both of its names are.
struct Others {
    places: [(u32, u32); 2],
    names: Vec<&'static str>,
}

fn wants(params: &Value, kind: &str) -> bool {
    let only = params["context"]["only"].as_array();
    only.is_some_and(|only| {
        let mut only = only.iter().filter_map(Value::as_str);
        only.any(|only| kind.strip_prefix(only).is_some_and(|rest| rest.is_empty() || rest.starts_with('.')))
    })
}

impl<H: Host> Session<H> {
    /// Writes the answer to a request, whatever host it came through.
    pub fn request(&mut self, method: &str, params: &Value, out: &mut Json) -> Reply {
        match method {
            "shutdown" => {
                self.shutdown = true;
                out.null();
                return Ok(());
            }
            _ if self.shutdown => return Err((-32600, "the session is shutting down".to_owned())),
            "tex-ls/updateSettings" => {
                let mistakes = self.page_settings(&params["settings"]);
                out.raw(if mistakes.is_empty() { "{\"applied\":true" } else { "{\"applied\":false" });
                out.raw(",\"mistakes\":").list(&mistakes, |out, mistake| {
                    out.text(mistake);
                });
                out.raw("}");
                return Ok(());
            }
            _ => {}
        }
        self.project.join();
        self.answer(method, params, out)
    }

    fn answer(&self, method: &str, params: &Value, out: &mut Json) -> Reply {
        match method {
            "workspace/symbol" => {
                self.workspace_symbols(params["query"].as_str().unwrap_or_default(), out);
                return Ok(());
            }
            "workspace/diagnostic" => {
                out.raw("{\"items\":").list(self.project.files(), |out, (id, file)| {
                    out.raw("{\"kind\":\"full\",\"version\":");
                    match file.open {
                        Some(version) => out.raw(&version.to_string()),
                        None => out.raw("null"),
                    };
                    out.raw(",\"uri\":");
                    self.uri(out, id);
                    out.raw(",\"items\":");
                    self.diagnostics(out, id);
                    out.raw("}");
                });
                out.raw("}");
                return Ok(());
            }
            "workspace/willRenameFiles" => {
                self.move_files(params, out);
                return Ok(());
            }
            "workspace/executeCommand" if params["command"] == "tex-ls.inspectProject" => {
                return self.inspect(&params["arguments"][0], out);
            }
            "completionItem/resolve" => {
                self.resolve(params, out);
                return Ok(());
            }
            _ => {}
        }
        let answer: fn(&Self, FileId, usize, &Value, &mut Json) -> Reply = match method {
            "textDocument/documentSymbol" => |session, id, _, _, out| {
                out.list(&session.project.outline(id), |out, symbol| session.document_symbol(out, symbol));
                Ok(())
            },
            "textDocument/diagnostic" => |session, id, _, _, out| {
                out.raw("{\"kind\":\"full\",\"items\":");
                session.diagnostics(out, id);
                out.raw("}");
                Ok(())
            },
            "textDocument/foldingRange" => Self::folding,
            "textDocument/documentLink" => Self::document_links,
            "textDocument/codeAction" => Self::actions,
            "textDocument/completion" => Self::completion,
            "textDocument/definition" => Self::definition,
            "textDocument/references" => |session, id, at, params, out| {
                let all = params["context"]["includeDeclaration"] != false;
                match session.sites(id, at) {
                    Some(sites) => {
                        let sites = sites.iter().filter(|site| all || !site.definition);
                        out.list(sites, |out, site| session.location(out, site.file, site.start, site.end));
                    }
                    None => out.null(),
                }
                Ok(())
            },
            "textDocument/documentHighlight" => |session, id, at, _, out| {
                match session.sites(id, at) {
                    Some(sites) => {
                        out.list(sites.iter().filter(|site| site.file == id), |out, site| {
                            out.raw(if site.definition { "{\"kind\":3,\"range\":" } else { "{\"kind\":2,\"range\":" });
                            session.range(out, id, site.start, site.end);
                            out.raw("}");
                        });
                    }
                    None => {
                        out.null();
                    }
                }
                Ok(())
            },
            "textDocument/hover" => |session, id, at, _, out| {
                let found = session.preview(id, at).or_else(|| session.project.hover(id, at));
                match found {
                    Some((text, start, end)) => {
                        out.raw("{\"contents\":{\"kind\":\"markdown\",\"value\":").text(&text).raw("},\"range\":");
                        session.range(out, id, start, end);
                        out.raw("}");
                    }
                    None => out.null(),
                }
                Ok(())
            },
            "tex-ls/about" => Self::about,
            "textDocument/signatureHelp" => Self::signature,
            "textDocument/prepareRename" => |session, id, at, _, out| {
                session.named(id, at, out, |name, out| match session.project.definition(name).is_empty() {
                    true => out.null(),
                    false => session.range(out, id, name.start, name.end),
                });
                Ok(())
            },
            "textDocument/rename" => Self::rename,
            "textDocument/formatting" => |session, id, _, params, out| session.format(id, params, out, |_| Part::All),
            "textDocument/rangeFormatting" => |session, id, _, params, out| {
                session.format(id, params, out, |params| session.part(id, &params["range"]))
            },
            "textDocument/rangesFormatting" => |session, id, _, params, out| {
                session.format(id, params, out, |params| {
                    let ranges = params["ranges"].as_array().into_iter().flatten();
                    let ranges = ranges.filter_map(|range| match session.part(id, range) {
                        Part::Lines(lines) => lines.into_iter().next(),
                        _ => None,
                    });
                    Part::Lines(ranges.collect())
                })
            },
            "textDocument/onTypeFormatting" => |session, id, at, params, out| {
                if params["ch"] == "\n" {
                    let edits = session.project.after_line(id, at);
                    out.list(&edits, |out, (start, end, new)| session.edit(out, id, (*start, *end), new));
                    return Ok(());
                }
                session.format(id, params, out, |_| Part::Indent(at as u32))
            },
            "textDocument/semanticTokens/full" => |session, id, _, _, out| {
                session.paint(id, None, out);
                Ok(())
            },
            "textDocument/semanticTokens/full/delta" => |session, id, _, params, out| {
                session.paint(id, params["previousResultId"].as_str(), out);
                Ok(())
            },
            "textDocument/semanticTokens/range" => |session, id, _, params, out| {
                let range = &params["range"];
                let ends = (session.offset(id, &range["start"]), session.offset(id, &range["end"]));
                let (Some(start), Some(end)) = ends else {
                    return Err((INVALID, "range is not valid".to_owned()));
                };
                let mut painted = session.project.paint(id);
                painted.retain(|one| (one.start as usize) < end && start < one.end as usize);
                let numbers = session.numbers(id, &painted);
                out.raw("{\"data\":").list(numbers, |out, number| {
                    out.number(number);
                });
                out.raw("}");
                Ok(())
            },
            "textDocument/inlayHint" => Self::hints,
            "textDocument/documentColor" => Self::document_colors,
            "textDocument/colorPresentation" => Self::color_texts,
            "textDocument/selectionRange" => Self::selections,
            "textDocument/linkedEditingRange" => |session, id, at, _, out| {
                match session.project.twins(id, at) {
                    Some(twins) => {
                        out.raw("{\"ranges\":").list(twins, |out, (start, end)| session.range(out, id, start, end));
                        out.raw("}");
                    }
                    None => out.null(),
                }
                Ok(())
            },
            _ => return Err((-32601, format!("unknown request {method}"))),
        };
        let Some(id) = self.document(params) else {
            // The only answer that has to be more than nothing.
            out.raw(if method == "textDocument/diagnostic" { "{\"kind\":\"full\",\"items\":[]}" } else { "null" });
            return Ok(());
        };
        let position = match &params["position"] {
            Value::Null => Some(0),
            position => self.offset(id, position),
        };
        let position = position.ok_or((INVALID, "position is not valid".to_owned()))?;
        answer(self, id, position, params, out)
    }

    /// Answers `null` where the cursor is not on a name.
    /// Everything with the name under the cursor.
    fn sites(&self, id: FileId, at: usize) -> Option<Vec<Site>> {
        let name = self.project.name_at(id, at).map(|name| self.project.references(&name));
        name.or_else(|| Some(self.project.style_sites(id, self.project.style_at(id, at)?)))
    }

    fn named(&self, id: FileId, at: usize, out: &mut Json, answer: impl Fn(&Name, &mut Json)) {
        match self.project.name_at(id, at) {
            Some(name) => answer(&name, out),
            None => out.null(),
        }
    }

    pub fn diagnostics(&self, out: &mut Json, id: FileId) {
        self.reported.borrow_mut().remove(&id);
        let found = Arc::new(self.project.diagnostics(id));
        let is_open = self.project.file(id).is_some_and(|file| file.open.is_some());
        self.reports(out, id, &found, is_open);
        // Whoever asks for reports does not take note of what has changed.
        if is_open && self.client.takes_reports {
            self.reported.borrow_mut().insert(id, found);
        }
    }

    /// What was reported last, if it still holds.
    fn known_diagnostics(&self, id: FileId) -> Arc<Vec<Diagnostic>> {
        let known = self.reported.borrow().get(&id).cloned();
        known.filter(|_| self.project.is_settled(id)).unwrap_or_else(|| Arc::new(self.project.diagnostics(id)))
    }

    /// Remarks about style are only worth their room in files that are open.
    pub fn reports(&self, out: &mut Json, id: FileId, found: &[Diagnostic], all: bool) {
        let own = found.iter().filter(|found| all || found.severity <= Severity::Warning);
        out.raw("[");
        let mut first = true;
        let mut next = |out: &mut Json| {
            out.raw(if first { "" } else { "," });
            first = false;
        };
        for found in own {
            next(out);
            self.diagnostic(out, id, found);
        }
        if self.wishes.compiler {
            for item in self.project.compiler_messages(id, found).iter().filter(|item| !item.is_told) {
                next(out);
                self.compiler_message(out, id, item);
            }
        }
        out.raw("]");
    }

    fn compiler_message(&self, out: &mut Json, id: FileId, item: &Placed) {
        let message = item.message;
        out.raw("{\"range\":");
        self.range(out, id, item.start, item.end);
        out.raw(",\"severity\":").number(message.severity as u32 + 1);
        out.raw(",\"source\":").text(message.source);
        if message.code.is_empty() {
            // It is no Markdown.
            out.raw(",\"message\":").text(&message.text);
        } else {
            out.raw(",\"code\":").text(&message.code);
            self.words(out, &message.text);
        }
        let related: Vec<_> =
            message.related.iter().filter_map(|(spot, label)| Some((self.project.spot(spot)?, label))).collect();
        if !related.is_empty() {
            out.raw(",\"relatedInformation\":").list(&related, |out, ((file, start, end), label)| {
                out.raw("{\"location\":");
                self.location(out, *file, *start, *end);
                out.raw(",\"message\":").text(label).raw("}");
            });
        }
        out.raw("}");
    }

    /// A message whose names are in backquotes.
    fn words(&self, out: &mut Json, text: &str) {
        out.raw(",\"message\":");
        match self.client.markup {
            // In Markdown, a line end alone is a blank.
            true => out.raw("{\"kind\":\"markdown\",\"value\":").text(&text.replace('\n', "\n\n")).raw("}"),
            false => out.text(text),
        };
    }

    fn diagnostic(&self, out: &mut Json, id: FileId, item: &Diagnostic) {
        out.raw("{\"range\":");
        self.range(out, id, item.start, item.end);
        out.raw(",\"severity\":").number(item.severity as u32 + 1);
        out.raw(",\"source\":\"tex-ls\",\"code\":").text(item.code);
        // This one has no page.
        if self.client.follows_codes && item.code != "undefined-term" {
            let is_bib = self.project.file(id).is_some_and(|file| file.kind == FileKind::Bib);
            let page = if is_bib { "bib-linter-rules" } else { "linter-rules" };
            let address =
                format!("https://github.com/backmatter/tex-ls/blob/main/docs/reference/{page}.md#{}", item.code);
            out.raw(",\"codeDescription\":{\"href\":").text(&address).raw("}");
        }
        self.words(out, &item.text());
        if let Some((file, start, end, message)) = item.related {
            out.raw(",\"relatedInformation\":[{\"location\":");
            self.location(out, file, start, end);
            out.raw(",\"message\":").text(message).raw("}]");
        }
        match item.code {
            "deprecated-command" | "primitive-command" | "obsolete-environment" => out.raw(",\"tags\":[2]"),
            "unused-string" | "unused-entry" | "unreferenced-label" => out.raw(",\"tags\":[1]"),
            _ => out.raw(""),
        };
        out.raw("}");
    }

    fn workspace_symbols(&self, query: &str, out: &mut Json) {
        // An editor asks for everything once to search in it by itself. It cannot
        // be told that something is missing.
        let limit = if query.trim().is_empty() { 20_000 } else { 256 };
        out.list(&self.project.symbols(query, limit), |out, symbol| {
            out.raw("{\"name\":").text(&symbol.name);
            out.raw(",\"kind\":").number(symbol_kind(symbol));
            out.raw(",\"containerName\":").text(&symbol.detail);
            out.raw(",\"location\":");
            self.location(out, symbol.file, symbol.start, symbol.end);
            out.raw("}");
        });
    }

    fn document_symbol(&self, out: &mut Json, symbol: &Symbol<'_>) {
        out.raw("{\"name\":").text(if symbol.name.is_empty() { "(untitled)" } else { &symbol.name });
        out.raw(",\"detail\":").text(&symbol.detail);
        out.raw(",\"kind\":").number(symbol_kind(symbol)).raw(",\"range\":");
        self.range(out, symbol.file, symbol.from, symbol.to);
        out.raw(",\"selectionRange\":");
        self.range(out, symbol.file, symbol.start, symbol.end);
        out.raw(",\"children\":");
        out.list(&symbol.children, |out, child| self.document_symbol(out, child)).raw("}");
    }

    fn completion(&self, id: FileId, at: usize, _: &Value, out: &mut Json) -> Reply {
        self.completed.set(id);
        const LIMIT: usize = 200;
        let mut answer = self.project.complete(id, at, LIMIT);
        let files = answer.files.take();
        let all_files = files.as_ref().is_none_or(|files| self.complete_files(id, files, at, &mut answer));
        let mut range = Json::default();
        self.range(&mut range, id, answer.start as u32, answer.end as u32);
        // With two ranges, the editor knows whether it inserts or replaces.
        let two = self.client.replaces && answer.last != answer.end;
        let mut both = Json::default();
        if two {
            both.raw("\"insert\":").raw(std::str::from_utf8(&range.0).unwrap_or_default()).raw(",\"replace\":");
            self.range(&mut both, id, answer.start as u32, answer.last as u32);
        } else {
            both.raw("\"range\":").raw(std::str::from_utf8(&range.0).unwrap_or_default());
        }
        let both = std::str::from_utf8(&both.0).unwrap_or_default();
        let range = std::str::from_utf8(&range.0).unwrap_or_default();
        let file = self.project.file(id);
        let typed = file.and_then(|file| file.text.get(answer.start..at)).unwrap_or_default();
        // An editor may go on by itself with all names that start like this. It
        // cannot find the ones that match in the middle.
        let whole = answer.items.len() < LIMIT
            && all_files
            && typed.len() != 1
            && answer.items.iter().all(|item| item.label.starts_with(typed))
            && !self.project.is_reading();
        out.raw("{\"isIncomplete\":").raw(if whole { "false," } else { "true," });
        if self.client.shared_range {
            out.raw("\"itemDefaults\":{\"editRange\":");
            out.raw(if two { "{" } else { "" }).raw(if two { both } else { range }).raw(if two { "}}," } else { "}," });
        }
        let mut detail = String::new();
        out.raw("\"items\":").list(answer.items.iter().zip(10_000..), |out, (item, order)| {
            out.raw("{\"label\":").text(&item.label).raw(",\"kind\":").number(match item.sort {
                Sort::Command => 3,
                Sort::Environment => 7,
                Sort::Package => 9,
                Sort::Key => 10,
                Sort::Value => 12,
                Sort::Color => 16,
                Sort::File => 17,
                Sort::Reference => 18,
                Sort::Folder => 19,
            });
            detail.clear();
            self.project.describe_completion(item, &mut detail);
            if self.client.label_details && !item.package.is_empty() {
                out.raw(",\"labelDetails\":{\"description\":").text(item.package).raw("}");
            } else if item.needs.is_none() && !item.package.is_empty() {
                detail.push_str(if detail.is_empty() { "" } else { " — " });
                detail.push_str(item.package);
            }
            if let Some(package) = item.needs {
                detail.push_str(if detail.is_empty() { "needs " } else { " — needs " });
                detail.push_str(package);
            }
            if !detail.is_empty() {
                out.raw(",\"detail\":").text(&detail);
            }
            out.raw(",\"sortText\":\"").number(order).raw("\"");
            if item.label == typed || !item.label.starts_with(typed) {
                // Editors sort by how well what is typed fits, and by our order
                // only where that is the same. So all fit in the same way: at the
                // start, and none of them is just what is typed.
                out.raw(",\"filterText\":").text(&format!("{typed}{}", item.label));
            }
            let snippet = item.snippet.as_deref().filter(|_| self.client.snippets);
            if snippet.is_some() {
                out.raw(",\"insertTextFormat\":2");
            }
            let new = snippet.unwrap_or(&item.label);
            if !self.client.shared_range {
                out.raw(",\"textEdit\":{").raw(both).raw(",\"newText\":").text(new).raw("}");
            } else if new != item.label {
                out.raw(",\"textEditText\":").text(new);
            }
            // The next thing to choose is in the first argument, or in the folder.
            if self.project.continues && (item.sort == Sort::Folder || new.contains("{$1}")) {
                out.raw(CONTINUE);
            }
            // An editor changes only this file along with it.
            let load = item.needs.and_then(|package| self.project.load_site(id, package));
            if let Some((_, line, new)) = load.filter(|(file, ..)| *file == id) {
                out.raw(",\"additionalTextEdits\":[");
                self.edit(out, id, (line, line), &new);
                out.raw("]");
            }
            out.raw("}");
        });
        out.raw("}");
        Ok(())
    }

    /// Files in the folders that TeX searches, below what is typed already.
    /// Adds the files that fit, and says whether more letters cannot bring others.
    fn complete_files(&self, id: FileId, files: &Files, at: usize, answer: &mut Answer) -> bool {
        let Some(file) = self.project.file(id) else {
            return true;
        };
        let typed = file.text.get(answer.start..at).unwrap_or_default();
        let whole = format!("{}{typed}", files.prefix);
        let (folder, start) = whole.rsplit_once('/').map_or(("", &*whole), |(folder, start)| (folder, start));
        // A prefix can end within the name of a file.
        let given = start.len().saturating_sub(typed.len());
        answer.start = at - (start.len() - given);
        let mut bases = Vec::new();
        for base in self.project.bases(id) {
            bases.push(base.to_owned());
            if files.endings.contains(&"png") {
                bases.extend(self.project.graphics_folders(id).map(|(.., folder)| base.join(folder)));
            }
        }
        let named = |name: String| -> Option<String> {
            let (stem, ending) = name.rsplit_once('.')?;
            let ending = ending.to_ascii_lowercase();
            let fits = files.endings.is_empty() || files.endings.contains(&&*ending);
            let bare = files.bare && !matches!(&*ending, "tikz" | "pgf" | "ltx");
            fits.then(|| if bare { stem } else { &name }.to_owned())
        };
        let mut found: Vec<(bool, String)> = Vec::new();
        for (index, base) in bases.iter().enumerate() {
            if bases[..index].contains(base) {
                continue;
            }
            for (name, is_folder) in self.host.list(&normal(&base.join(folder))) {
                if is_folder {
                    found.push((true, name + "/"));
                } else {
                    found.extend(named(name).map(|name| (false, name)));
                }
            }
        }
        found.retain(|(_, name)| {
            !name.starts_with('.') && name.get(..start.len()).is_some_and(|own| own.eq_ignore_ascii_case(start))
        });
        for (_, name) in &mut found {
            name.replace_range(..given, "");
        }
        found.sort_unstable();
        found.dedup();
        answer.items.extend(found.into_iter().map(|(is_folder, name)| Completion {
            label: name.into(),
            sort: if is_folder { Sort::Folder } else { Sort::File },
            snippet: None,
            needs: None,
            package: "",
            source: Source::None,
        }));
        // A macro that puts something in front of a name says where the file is.
        if start.is_empty() || !files.prefix.is_empty() {
            return !start.is_empty();
        }
        let folders: Vec<PathBuf> = bases.iter().map(|base| normal(&base.join(folder))).collect();
        let (deep, all) = self.files_below(&folders, start, named);
        answer.items.extend(deep.into_iter().map(|name| Completion {
            label: name.into(),
            sort: Sort::File,
            snippet: None,
            needs: None,
            package: "",
            source: Source::None,
        }));
        all
    }

    /// Files in folders below these with a text in their names, nearest first, and
    /// whether these are all of them. Large projects have more folders than somebody
    /// who types wants to wait for.
    fn files_below(
        &self,
        folders: &[PathBuf],
        part: &str,
        named: impl Fn(String) -> Option<String>,
    ) -> (Vec<String>, bool) {
        const FOLDERS: usize = 400;
        const NAMES: usize = 20_000;
        const FOUND: usize = 50;
        let part = part.to_lowercase();
        let mut queue: VecDeque<(PathBuf, String)> = folders.iter().map(|path| (path.clone(), String::new())).collect();
        // From a folder of `\graphicspath` the same file has a shorter name.
        let mut found: BTreeMap<PathBuf, String> = BTreeMap::new();
        let (mut seen, mut names) = (0, 0);
        while let Some((folder, before)) = queue.pop_front() {
            seen += 1;
            if seen > FOLDERS || names > NAMES {
                return (nearest(found, &part, FOUND), false);
            }
            for (name, is_folder) in self.host.list(&folder) {
                names += 1;
                if name.starts_with('.') || matches!(&*name, "node_modules" | "target") {
                    continue;
                }
                let path = folder.join(&name);
                if is_folder {
                    queue.push_back((path, format!("{before}{name}/")));
                } else if !before.is_empty()
                    && name.to_lowercase().contains(&part)
                    && let Some(name) = named(name).filter(|name| name.to_lowercase().contains(&part))
                {
                    let name = format!("{before}{name}");
                    let known = found.entry(path).or_insert_with(|| name.clone());
                    if name.len() < known.len() {
                        *known = name;
                    }
                }
            }
        }
        let all = found.len() <= FOUND;
        (nearest(found, &part, FOUND), all)
    }

    /// The same item with everything that is known about it.
    fn resolve(&self, item: &Value, out: &mut Json) {
        let id = self.completed.get();
        let label = item["label"].as_str().unwrap_or_default();
        let space = match item["kind"].as_u64() {
            Some(3) => Some(Space::Macro),
            Some(7) => Some(Space::Environment),
            _ => None,
        };
        let text = space.and_then(|space| self.project.manual(id, label, space));
        let Some(text) = text else {
            out.raw(&item.to_string());
            return;
        };
        let mut item = item.clone();
        item["documentation"] = serde_json::json!({"kind": "markdown", "value": text});
        out.raw(&item.to_string());
    }

    fn signature(&self, id: FileId, at: usize, _: &Value, out: &mut Json) -> Reply {
        let Some(found) = self.project.signature(id, at) else {
            out.null();
            return Ok(());
        };
        out.raw("{\"signatures\":[{\"label\":").text(&found.label);
        if !found.about.is_empty() {
            out.raw(",\"documentation\":").text(&found.about);
        }
        out.raw(",\"parameters\":").list(&found.arguments, |out, (start, end)| {
            // Columns of a label are UTF-16 whatever the client asked for.
            let column = |at: u32| found.label[..at as usize].encode_utf16().count() as u32;
            out.raw("{\"label\":[").number(column(*start)).raw(",").number(column(*end)).raw("]}");
        });
        out.raw("}],\"activeSignature\":0,\"activeParameter\":");
        // One past the end is the way to say that none is.
        out.number(found.active.unwrap_or(found.arguments.len() as u32)).raw("}");
        Ok(())
    }

    fn rename(&self, id: FileId, at: usize, params: &Value, out: &mut Json) -> Reply {
        let Some(name) = self.project.name_at(id, at) else {
            return Err((FAILED, "there is no name here".to_owned()));
        };
        let new = params["newName"].as_str().unwrap_or_default();
        let sites =
            self.project.rename(&name, &self.project.completed(&name, new)).map_err(|reason| (FAILED, reason))?;
        out.raw("{\"changes\":{");
        for (index, group) in sites.chunk_by(|(a, _), (b, _)| a.file == b.file).enumerate() {
            out.raw(if index > 0 { "," } else { "" });
            self.uri(out, group[0].0.file);
            out.raw(":").list(group, |out, (site, new)| self.edit(out, site.file, (site.start, site.end), new));
        }
        out.raw("}}");
        Ok(())
    }

    fn edit(&self, out: &mut Json, id: FileId, range: (u32, u32), new: &str) {
        out.raw("{\"range\":");
        self.range(out, id, range.0, range.1);
        out.raw(",\"newText\":").text(new).raw("}");
    }

    fn edits(&self, out: &mut Json, id: FileId, edits: &[(u32, u32, String)]) {
        out.raw("\"edit\":{\"changes\":{");
        self.uri(out, id);
        out.raw(":").list(edits, |out, (start, end, new)| self.edit(out, id, (*start, *end), new));
        out.raw("}}");
    }

    fn actions(&self, id: FileId, _: usize, params: &Value, out: &mut Json) -> Reply {
        let range = &params["range"];
        let (Some(start), Some(end)) = (self.offset(id, &range["start"]), self.offset(id, &range["end"])) else {
            return Err((INVALID, "range is not valid".to_owned()));
        };
        let free = params["context"]["only"].as_array().is_none_or(Vec::is_empty);
        out.raw("[");
        let mut first = true;
        let mut next = |out: &mut Json, title: &str, kind: &str| {
            out.raw(if first { "{\"title\":" } else { ",{\"title\":" });
            out.text(title).raw(",\"kind\":\"").raw(kind).raw("\",");
            first = false;
        };
        if wants(params, "source.fixAll.tex-ls") {
            let (edits, _) = self.project.fixes(id, false, &mut Default::default());
            if !edits.is_empty() {
                next(out, "Fix all that is certain", "source.fixAll.tex-ls");
                self.edits(out, id, &edits);
                out.raw("}");
            }
        }
        if free || wants(params, "quickfix") {
            let found = self.known_diagnostics(id);
            let near = |item: &&Diagnostic| item.start as usize <= end && start <= item.end as usize;
            let near: Vec<&Diagnostic> = found.iter().filter(near).collect();
            for (item, fix) in near.iter().filter_map(|item| Some((item, item.fix.as_ref()?))) {
                next(out, &fix.title, "quickfix");
                out.raw("\"isPreferred\":true,\"diagnostics\":[");
                self.diagnostic(out, id, item);
                out.raw("],\"edit\":{\"changes\":{");
                let edits = self.project.edits(id, fix);
                for (index, group) in edits.chunk_by(|(a, ..), (b, ..)| a == b).enumerate() {
                    out.raw(if index > 0 { "," } else { "" });
                    self.uri(out, group[0].0);
                    out.raw(":").list(group, |out, (id, start, end, new)| self.edit(out, *id, (*start, *end), new));
                }
                out.raw("}}}");
            }
            // What texe suggests, if there is nothing of our own.
            let told = if self.wishes.compiler { self.project.compiler_messages(id, &found) } else { Vec::new() };
            for item in told.iter().filter(|item| item.start as usize <= end && start <= item.end as usize) {
                if item.is_told && near.iter().any(|near| near.code == item.message.code && near.fix.is_some()) {
                    continue;
                }
                for (title, spot, new) in &item.message.fixes {
                    let Some((file, from, to)) = self.project.spot(spot) else { continue };
                    next(out, title, "quickfix");
                    out.raw("\"diagnostics\":[");
                    match near.iter().find(|near| item.is_told && near.code == item.message.code) {
                        Some(near) => self.diagnostic(out, id, near),
                        None => self.compiler_message(out, id, item),
                    }
                    out.raw("],");
                    self.edits(out, file, &[(from, to, new.clone())]);
                    out.raw("}");
                }
            }
            let mut rules: Vec<&str> = Vec::new();
            for item in near.iter().filter(|item| !rules::is_fixed(item.code) && item.code != "inert-suppression") {
                if rules.len() == 8 || rules.contains(&item.code) {
                    continue;
                }
                rules.push(item.code);
                for (whole, title) in [(false, "here"), (true, "in this file")] {
                    let Some(edit) = self.project.ignore(id, item, whole) else {
                        continue;
                    };
                    next(out, &format!("Ignore {} {title}", item.code), "quickfix");
                    out.raw("\"diagnostics\":[");
                    self.diagnostic(out, id, item);
                    out.raw("],");
                    self.edits(out, id, &[edit]);
                    out.raw("}");
                }
            }
        }
        let others = self.project.other_environments(id, start);
        if (free || wants(params, "refactor.rewrite"))
            && let Some(Others { places, names }) = others
        {
            for name in names {
                next(out, &format!("Change to {name}"), "refactor.rewrite");
                self.edits(out, id, &places.map(|(from, to)| (from, to, name.to_owned())));
                out.raw("}");
            }
        }
        if (free || wants(params, "refactor.rewrite"))
            && let Some(file) = self.project.file(id).filter(|file| file.kind != FileKind::Bib)
            && let Some(edits) = rules::new_column(&self.project.tokens(file), start)
        {
            next(out, "Add column at end", "refactor.rewrite");
            self.edits(out, id, &edits);
            out.raw("}");
        }
        out.raw("]");
        Ok(())
    }

    fn document_links(&self, id: FileId, _: usize, _: &Value, out: &mut Json) -> Reply {
        let Some(file) = self.project.file(id) else {
            out.null();
            return Ok(());
        };
        let facts = file.scan.facts.iter().enumerate();
        let links = facts.filter_map(|(index, fact)| Some(((fact.start, fact.end), self.file_of(id, index)?)));
        let pages = if file.kind == FileKind::Bib { crate::bib::links(&file.text) } else { Vec::new() };
        out.list(links.chain(pages), |out, ((start, end), target)| {
            out.raw("{\"range\":");
            self.range(out, id, start, end);
            out.raw(",\"target\":").text(&target).raw("}");
        });
        Ok(())
    }

    /// The address of the file that a load finds.
    fn file_of(&self, id: FileId, index: usize) -> Option<String> {
        let file = self.project.file(id)?;
        let fact = &file.scan.facts[index];
        if let Some(target) = self.project.load(id, index) {
            return match target {
                Target::Site(site) => Some(self.project.file(site.file)?.uri.clone()),
                Target::Installed(path, _) => Some(to_uri(&path)),
                Target::Path(names) => {
                    names.iter().find_map(|name| self.look_for(id, name, fact.kind)).map(|path| to_uri(&path))
                }
            };
        }
        None
    }

    /// The picture under the cursor, for editors that show some in a text.
    fn preview(&self, id: FileId, at: usize) -> Option<(String, u32, u32)> {
        let (file, index, fact) = self.project.load_at(id, at).filter(|(_, _, fact)| fact.kind == Kind::Graphics)?;
        let path = self.look_for(id, &file.name(fact), fact.kind)?;
        let (name, address) = (path.file_name()?.to_string_lossy(), self.file_of(id, index)?);
        let ending = path.extension()?.to_string_lossy().to_ascii_lowercase();
        let shown = ["png", "jpg", "jpeg", "gif", "svg", "webp", "bmp"].contains(&&*ending);
        let sign = if shown { "!" } else { "" };
        Some((format!("{sign}[{name}](<{address}>)\n\n`{}`", path.display()), fact.start, fact.end))
    }

    /// What a name refers to, in parts: that under the cursor, or a label by its name.
    fn about(&self, id: FileId, at: usize, params: &Value, out: &mut Json) -> Reply {
        let found = match params["label"].as_str() {
            Some(label) => self.project.about_name(Space::Label, hash(label.as_bytes()), id).map(|about| (about, None)),
            None => self.project.about(id, at).map(|(about, start, end)| (about, Some((start, end)))),
        };
        let Some((about, range)) = found else {
            out.null();
            return Ok(());
        };
        out.raw("{\"kind\":").text(about.kind).raw(",\"name\":").text(&about.name);
        if let Some((start, end)) = range {
            out.raw(",\"range\":");
            self.range(out, id, start, end);
        }
        if let Some(site) = about.site {
            out.raw(",\"location\":");
            self.location(out, site.file, site.start, site.end);
        }
        let texts = [
            ("word", &about.word),
            ("title", &about.title),
            ("text", &about.text),
            ("source", &about.source),
            ("year", &about.year),
            ("venue", &about.venue),
        ];
        for (key, text) in texts.iter().filter(|(_, text)| !text.is_empty()) {
            out.raw(",").text(key).raw(":").text(text);
        }
        if !about.authors.is_empty() {
            out.raw(",\"authors\":").list(&about.authors, |out, author| {
                out.text(author);
            });
        }
        if !about.macros.is_empty() {
            out.raw(",\"macros\":{");
            for (index, (name, body)) in about.macros.iter().enumerate() {
                out.raw(if index > 0 { "," } else { "" }).texts(&["\\", name]).raw(":").text(body);
            }
            out.raw("}");
        }
        let pictures = about.pictures.iter().filter_map(|&(id, index)| {
            let file = self.project.file(id)?;
            let fact = &file.scan.facts[index];
            let path = self.look_for(id, &file.name(fact), fact.kind)?;
            Some((to_uri(&path), page(&file.text[fact.from as usize..fact.start as usize])))
        });
        let pictures: Vec<(String, u32)> = pictures.collect();
        if !pictures.is_empty() {
            out.raw(",\"pictures\":").list(&pictures, |out, (uri, page)| {
                out.raw("{\"uri\":").text(uri).raw(",\"page\":").number(*page).raw("}");
            });
        }
        if let Some(table) = &about.table {
            let rows = |out: &mut Json, rows: &[Vec<Cell>]| {
                out.list(rows, |out, row| {
                    out.list(row, |out, cell| {
                        let align = match cell.align {
                            Align::Left => "left",
                            Align::Center => "center",
                            Align::Right => "right",
                        };
                        out.raw("{\"text\":").text(&cell.text).raw(",\"columns\":").number(cell.columns as u32);
                        out.raw(",\"align\":").text(align).raw("}");
                    });
                });
            };
            out.raw(",\"table\":{\"header\":");
            rows(out, &table.header);
            out.raw(",\"body\":");
            rows(out, &table.body);
            out.raw(",\"rows\":").number(table.rows as u32).raw(",\"columns\":").number(table.columns as u32);
            out.raw("}");
        }
        out.raw("}");
        Ok(())
    }

    /// Finds a file that is not part of the project, such as a picture.
    fn look_for(&self, id: FileId, name: &str, kind: Kind) -> Option<PathBuf> {
        self.project.paths(id, name, kind).find(|path| self.host.is_file(path))
    }

    fn definition(&self, id: FileId, at: usize, _: &Value, out: &mut Json) -> Reply {
        let Some((start, end, targets)) = self.project.targets(id, at) else {
            out.null();
            return Ok(());
        };
        let kind = self.project.load_at(id, at).map_or(Kind::Input, |(_, _, fact)| fact.kind);
        let targets = targets.into_iter().filter_map(|target| match target {
            Target::Path(names) => {
                names.iter().find_map(|name| self.look_for(id, name, kind)).map(|path| Target::Installed(path, 0))
            }
            target => Some(target),
        });
        out.list(targets, |out, target| {
            if self.client.links {
                out.raw("{\"originSelectionRange\":");
                self.range(out, id, start, end);
                out.raw(",\"targetUri\":");
            } else {
                out.raw("{\"uri\":");
            }
            match target {
                Target::Site(site) => {
                    self.uri(out, site.file);
                    if self.client.links {
                        let facts = self.project.file(site.file).map_or(&[][..], |file| &file.scan.facts);
                        let fact = facts.iter().find(|fact| fact.start == site.start && site.end > 0);
                        let (from, to) = fact.map_or((site.start, site.end), |fact| (fact.from, fact.to));
                        out.raw(",\"targetRange\":");
                        self.range(out, site.file, from, to);
                        out.raw(",\"targetSelectionRange\":");
                    } else {
                        out.raw(",\"range\":");
                    }
                    self.range(out, site.file, site.start, site.end);
                }
                Target::Installed(path, line) => {
                    out.text(&to_uri(&path));
                    if self.client.links {
                        out.raw(",\"targetRange\":");
                        write_range(out, (line, 0), (line, 0));
                        out.raw(",\"targetSelectionRange\":");
                    } else {
                        out.raw(",\"range\":");
                    }
                    write_range(out, (line, 0), (line, 0));
                }
                Target::Path(_) => unreachable!("looked for above"),
            }
            out.raw("}");
        });
        Ok(())
    }

    fn folding(&self, id: FileId, _: usize, _: &Value, out: &mut Json) -> Reply {
        let found = self.project.folds(id);
        out.list(found, |out, (start, end, kind)| {
            out.raw("{\"startLine\":").number(start).raw(",\"endLine\":").number(end);
            out.raw(match kind {
                crate::look::Fold::Region => "}",
                crate::look::Fold::Comment => ",\"kind\":\"comment\"}",
                crate::look::Fold::Loads => ",\"kind\":\"imports\"}",
            });
        });
        Ok(())
    }

    /// Lines of a range that is to be formatted.
    fn part(&self, id: FileId, range: &Value) -> Part {
        match (self.offset(id, &range["start"]), self.offset(id, &range["end"])) {
            (Some(start), Some(end)) => Part::Lines(vec![(start as u32, end as u32)]),
            _ => Part::Lines(Vec::new()),
        }
    }

    fn format(&self, id: FileId, params: &Value, out: &mut Json, part: impl Fn(&Value) -> Part) -> Reply {
        // Where a line is indented with tabs, their size is how wide they look
        // and says nothing about spaces.
        let options = &params["options"];
        let spaces = options["insertSpaces"] != false;
        let tab = options["tabSize"].as_u64().filter(|size| spaces && (1..=1000).contains(size));
        match self.project.format(id, tab.map(|size| size as usize), &part(params)) {
            Ok(edits) => {
                out.list(&edits, |out, (start, end, new)| self.edit(out, id, (*start, *end), new));
                Ok(())
            }
            // Typing goes on in a file that is broken for the moment.
            Err(_) if matches!(part(params), Part::Indent(_)) => {
                out.raw("[]");
                Ok(())
            }
            Err(reason) => Err((FAILED, reason)),
        }
    }

    /// Five numbers for each piece, relative to the one before.
    fn numbers(&self, id: FileId, painted: &[Painted]) -> Vec<u32> {
        let Some(file) = self.project.file(id) else {
            return Vec::new();
        };
        let near = std::cell::Cell::new(0);
        let mut out = Vec::with_capacity(painted.len() * 5);
        let mut last = (0, 0);
        for one in painted {
            let Some(number) = self.client.legend.numbers[one.paint as usize] else {
                continue;
            };
            let range = crate::text::range(&file.text, &file.scan.lines, (one.start, one.end), self.encoding, &near);
            let (start, end) = range;
            if start.0 != end.0 || end.1 == start.1 {
                continue;
            }
            let fonts = if self.client.legend.modifiers.len() > 1 { BOLD | ITALIC } else { 0 };
            let flags = one.flags & (crate::look::DECLARATION | fonts);
            let column = if start.0 == last.0 { start.1 - last.1 } else { start.1 };
            out.extend([start.0 - last.0, column, end.1 - start.1, number, flags.into()]);
            last = start;
        }
        out
    }

    fn paint(&self, id: FileId, before: Option<&str>, out: &mut Json) {
        let new = self.numbers(id, &self.project.paint(id));
        let mut painted = self.painted.borrow_mut();
        let old = painted.remove(&id);
        let number = old.as_ref().map_or(0, |(number, _)| number + 1);
        out.raw("{\"resultId\":\"").number(number).raw("\",");
        let known = old.filter(|(number, _)| before == Some(&number.to_string()));
        let list = |out: &mut Json, numbers: &[u32]| {
            out.list(numbers, |out, number| {
                out.number(*number);
            });
        };
        match known {
            Some((_, old)) => {
                let same = |(a, b): &(&[u32], &[u32])| a == b;
                let start = old.chunks(5).zip(new.chunks(5)).take_while(same).count() * 5;
                let (a, b) = (&old[start..], &new[start..]);
                let end = a.rchunks(5).zip(b.rchunks(5)).take_while(same).count() * 5;
                let (gone, added) = (a.len() - end, &b[..b.len() - end]);
                out.raw("\"edits\":[");
                if gone > 0 || !added.is_empty() {
                    out.raw("{\"start\":").number(start as u32).raw(",\"deleteCount\":").number(gone as u32);
                    out.raw(",\"data\":");
                    list(out, added);
                    out.raw("}");
                }
                out.raw("]");
            }
            None => {
                out.raw("\"data\":");
                list(out, &new);
            }
        }
        out.raw("}");
        // Only an open file is asked for again.
        if self.project.file(id).is_some_and(|file| file.open.is_some()) {
            painted.insert(id, (number, new));
        }
    }

    fn hints(&self, id: FileId, _: usize, params: &Value, out: &mut Json) -> Reply {
        let range = &params["range"];
        let start = self.offset(id, &range["start"]).unwrap_or_default() as u32;
        let end = self.offset(id, &range["end"]).map_or(u32::MAX, |end| end as u32);
        let Some(file) = self.project.file(id) else {
            out.null();
            return Ok(());
        };
        let found = self.project.hints(id, (start, end), &self.wishes.hints);
        out.list(found, |out, (at, text, built)| {
            let (line, column) = position(&file.text, &file.scan.lines, at as usize, self.encoding);
            out.raw("{\"position\":{\"line\":").number(line).raw(",\"character\":").number(column);
            out.raw("},\"paddingLeft\":true,\"label\":").text(&text);
            if built {
                out.raw(",\"tooltip\":\"From the last build\"");
            }
            out.raw("}");
        });
        Ok(())
    }

    fn document_colors(&self, id: FileId, _: usize, _: &Value, out: &mut Json) -> Reply {
        let text = self.project.file(id).map_or("", |file| &file.text);
        let found = colors(text).filter_map(|color| Some((color.parts()?, color)));
        out.list(found, |out, (parts, color)| {
            out.raw("{\"range\":");
            self.range(out, id, color.start as u32, (color.start + color.value.len()) as u32);
            let [red, green, blue] = parts;
            out.raw(&format!(",\"color\":{{\"red\":{red},\"green\":{green},\"blue\":{blue},\"alpha\":1}}}}"));
        });
        Ok(())
    }

    fn color_texts(&self, id: FileId, _: usize, params: &Value, out: &mut Json) -> Reply {
        let part = |name: &str| params["color"][name].as_f64().unwrap_or_default().clamp(0.0, 1.0);
        let parts = ["red", "green", "blue"].map(part);
        let text = self.project.file(id).map_or("", |file| &file.text);
        let place = |name: &str| self.offset(id, &params["range"][name]);
        let known = colors(text).find(|color| Some(color.start) == place("start"));
        let Some(color) = known else {
            out.raw("[]");
            return Ok(());
        };
        let short = |value: f64| format!("{}", (value * 1000.0).round() / 1000.0);
        let gray = parts.iter().all(|part| (part - parts[0]).abs() < 0.001);
        // The model of a gray cannot say what a real color is.
        let model = if color.model == "gray" && !gray { "rgb" } else { color.model };
        let new = match model {
            "HTML" => html(parts),
            "RGB" => parts.map(|part| ((part * 255.0).round() as u8).to_string()).join(","),
            "gray" => short(parts[0]),
            _ => parts.map(short).join(","),
        };
        out.raw("[{\"label\":").text(&new).raw(",\"textEdit\":");
        let end = color.start + color.value.len();
        self.edit(out, id, (color.start as u32, end as u32), &new);
        if model != color.model {
            let before = &text[..color.start];
            let start = before.rfind("gray").unwrap_or(color.start) as u32;
            out.raw(",\"additionalTextEdits\":[");
            self.edit(out, id, (start, start + 4), model);
            out.raw("]");
        }
        out.raw("}]");
        Ok(())
    }

    fn selections(&self, id: FileId, _: usize, params: &Value, out: &mut Json) -> Reply {
        let positions = params["positions"].as_array().into_iter().flatten();
        out.list(positions, |out, position| {
            let ranges = self.offset(id, position).map(|at| self.project.around(id, at)).unwrap_or_default();
            for (index, &(start, end)) in ranges.iter().enumerate() {
                out.raw(if index > 0 { ",\"parent\":{\"range\":" } else { "{\"range\":" });
                self.range(out, id, start, end);
            }
            ranges.iter().for_each(|_| {
                out.raw("}");
            });
        });
        Ok(())
    }

    /// The edits that keep all loads working when files move.
    fn move_files(&self, params: &Value, out: &mut Json) {
        let files = params["files"].as_array().into_iter().flatten();
        let moves: Vec<(PathBuf, PathBuf)> = files
            .filter_map(|file| Some((from_uri(file["oldUri"].as_str()?)?, from_uri(file["newUri"].as_str()?)?)))
            .collect();
        let edits = self.project.move_files(&moves, |path| self.host.is_file(path));
        if edits.is_empty() {
            return out.null();
        }
        out.raw("{\"changes\":{");
        for (index, group) in edits.chunk_by(|(a, ..), (b, ..)| a == b).enumerate() {
            out.raw(if index > 0 { "," } else { "" });
            self.uri(out, group[0].0);
            out.raw(":").list(group, |out, (id, start, end, new)| self.edit(out, *id, (*start, *end), new));
        }
        out.raw("}}");
    }

    /// What the server knows about the documents of a file, for people who
    /// wonder why something is not found.
    fn inspect(&self, params: &Value, out: &mut Json) -> Reply {
        let path = params["uri"].as_str().and_then(|uri| self.path(uri));
        let Some(id) = path.and_then(|path| self.project.id(&path)) else {
            return Err((FAILED, "the file is not part of a project".to_owned()));
        };
        let file = self.project.file(id).expect("just found");
        out.raw("{\"path\":").text(&slashed(&file.path));
        let config = self.project.config(&file.path);
        out.raw(",\"settings\":");
        match config.source.as_os_str().is_empty() {
            true => out.null(),
            false => drop(out.text(&slashed(&config.source)).raw("")),
        }
        out.raw(",\"installation\":").raw(match &self.project.installed {
            None => "\"searching\"",
            Some(installed) if installed.is_catalog() => "\"none\"",
            Some(_) => "\"found\"",
        });
        let roots = self.project.roots_of(id).map(slashed);
        out.raw(",\"candidateRoots\":").list(roots, |out, root| {
            out.text(&root);
        });
        let mut files: Vec<FileId> = Vec::new();
        for &document in self.project.documents(id) {
            files.extend(self.project.document_files(document));
        }
        files.sort_unstable();
        files.dedup();
        let edges = files.iter().filter_map(|&id| Some((id, self.project.file(id)?))).flat_map(|(from, file)| {
            (0..file.scan.facts.len()).filter_map(move |index| match self.project.load(from, index)? {
                Target::Site(site) => Some((file, self.project.file(site.file)?)),
                _ => None,
            })
        });
        out.raw(",\"edges\":").list(edges, |out, (from, to)| {
            out.raw("{\"from\":").text(&slashed(&from.path)).raw(",\"to\":").text(&slashed(&to.path)).raw("}");
        });
        out.raw(",\"documents\":").list(self.project.documents(id), |out, &document| {
            let files = self.project.document_files(document);
            let paths = files.iter().filter_map(|&id| self.project.file(id)).map(|file| slashed(&file.path));
            out.raw("{\"root\":").text(&paths.clone().next().unwrap_or_default());
            out.raw(",\"files\":").list(paths, |out, path| {
                out.text(&path);
            });
            let summaries = self.project.packages(document);
            out.raw(",\"packages\":").list(summaries, |out, name| {
                out.text(name);
            });
            out.raw(",\"notFound\":").list(self.project.not_found(document), |out, name| {
                out.text(&name);
            });
            out.raw("}");
        });
        out.raw("}");
        Ok(())
    }
}

impl Project {
    /// The comment that keeps a rule quiet, as an edit.
    fn ignore(&self, id: FileId, item: &Diagnostic, whole: bool) -> Option<(u32, u32, String)> {
        let file = self.file(id)?;
        let is_bib = file.kind == FileKind::Bib;
        let order = |what: &str| match is_bib {
            true => format!("@comment{{tex-ls {what} {}}}", item.code),
            false => format!("% tex-ls {what} {}", item.code),
        };
        if whole {
            return Some((0, 0, order("skip-file") + "\n"));
        }
        let mut at = item.start as usize;
        if is_bib {
            let mut entries = file.scan.facts.iter().filter(|fact| fact.kind == Kind::Entry);
            at = entries.find(|fact| fact.from as usize <= at && at <= fact.to as usize)?.from as usize;
        }
        let line = file.text[..at].rfind('\n').map_or(0, |at| at + 1);
        // A comment cannot start inside of what TeX reads as it is.
        let raw = |&(from, to): &(u32, u32)| (from as usize) < line && line < to as usize;
        if file.scan.raw.iter().any(raw) {
            return None;
        }
        let rest = &file.text[line..];
        let blank = &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()];
        Some((line as u32, line as u32, format!("{blank}{}\n", order("skip"))))
    }

    /// Names that the environment under the cursor could have as well, and
    /// where its name is.
    fn other_environments(&self, id: FileId, at: usize) -> Option<Others> {
        use crate::known::known;
        let places = self.twins(id, at)?;
        let file = self.file(id)?;
        let name = &file.text[places[0].0 as usize..places[0].1 as usize];
        let own = known().environments(crate::hash::hash(name.as_bytes())).next()?;
        if name == "document" {
            return None;
        }
        let bare = |name: &str| name.trim_end_matches('*').to_owned();
        let alike = |item: &&crate::known::Item| {
            item.nature == own.nature
                && item.signature == own.signature
                && item.name != name
                && self.loads(id, item.package)
        };
        let mut found: Vec<&str> = known().items.iter().filter(alike).map(|item| item.name).collect();
        found.sort_by_key(|other| bare(other) != bare(name));
        found.dedup();
        found.truncate(8);
        Some(Others { places, names: found })
    }
}

fn nearest(found: BTreeMap<PathBuf, String>, part: &str, limit: usize) -> Vec<String> {
    let mut names: Vec<String> = found.into_values().collect();
    names.sort_by_cached_key(|path| {
        let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
        (!name.starts_with(part), path.matches('/').count(), path.clone())
    });
    names.dedup();
    names.truncate(limit);
    names
}

/// The page in `\includegraphics[page=3]{..}`.
fn page(command: &str) -> u32 {
    let options = command.split_once('[').map_or("", |(_, options)| options);
    let value =
        options.split([',', ']']).filter_map(|option| option.split_once('=')).find(|(key, _)| key.trim() == "page");
    value.and_then(|(_, page)| page.trim().parse().ok()).filter(|page| *page > 0).unwrap_or(1)
}
