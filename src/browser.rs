//! The host in a web page. It has no disk: the page says which files there are
//! and opens the ones whose text it has.
use crate::build;
use crate::json::Json;
use crate::project::{FileKind, normal};
use crate::session::{Host, Session};
use crate::uri::{from_uri, to_uri};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Files and folders that the page has named, `true` for folders.
#[derive(Default)]
pub struct Paths(BTreeMap<PathBuf, bool>);

impl Host for Paths {
    fn list(&self, folder: &Path) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = Vec::new();
        for (path, &is_folder) in self.0.range(folder.to_path_buf()..) {
            let Ok(rest) = path.strip_prefix(folder) else {
                break;
            };
            let mut parts = rest.iter();
            let Some(name) = parts.next().and_then(|name| name.to_str()) else {
                continue;
            };
            let is_folder = is_folder || parts.next().is_some();
            match out.last_mut() {
                Some(last) if last.0 == name => last.1 |= is_folder,
                _ => out.push((name.to_owned(), is_folder)),
            }
        }
        out
    }

    fn is_file(&self, path: &Path) -> bool {
        self.0.get(path) == Some(&false)
    }
}

pub struct Browser {
    pub session: Session<Paths>,
    refreshes: u32,
    /// What TeX wrote, by path.
    outputs: BTreeMap<PathBuf, String>,
}

impl Default for Browser {
    fn default() -> Self {
        Self { session: Session::new(Paths::default()), refreshes: 0, outputs: BTreeMap::new() }
    }
}

impl Browser {
    /// Answers one message of the protocol. Notifications give `null`.
    pub fn dispatch(&mut self, method: &str, params: &Value) -> Result<String, String> {
        let mut out = Json::default();
        match method {
            "initialize" => {
                self.session.initialize(params);
                // A page has no TeX, only the catalog.
                self.session.project.install(None);
                out.raw("{\"capabilities\":");
                self.session.capabilities(&mut out);
                out.raw("}");
            }
            // The page may ask for its list of files to be checked for age. All
            // calls come one after the other, so none is ever too old.
            "tex-ls/beginExternalRefresh" => {
                self.refreshes += 1;
                out.raw("{\"token\":").number(self.refreshes).raw("}");
            }
            "tex-ls/applyExternalInputs" => {
                // Texts of files that nobody has opened.
                for file in params["inputs"]["backing"].as_array().into_iter().flatten() {
                    let Some((path, text)) = file[0].as_str().zip(file[1].as_str()) else {
                        continue;
                    };
                    let path = normal(Path::new(path));
                    let open = |id| self.session.project.file(id).is_some_and(|file| file.open.is_some());
                    if !self.session.project.id(&path).is_some_and(open) {
                        self.session.set(&path, text.to_owned(), None);
                    }
                    self.session.host.0.insert(path, false);
                }
                let list = params["inputs"]["locations"].as_array().into_iter().flatten();
                for location in list {
                    if let Some(path) = location[0].as_str() {
                        self.locate(&normal(Path::new(path)), &location[1]["kind"]);
                    }
                }
                self.announce();
                let list = params["inputs"]["artifacts"].as_array().into_iter().flatten();
                self.built(list.filter_map(|item| Some((item[0].as_str()?, item[1]["value"]["text"].as_str()))));
                out.raw("{\"applied\":true}");
            }
            // What documents load and the page has not named yet.
            "tex-ls/discoveryNeeds" => {
                self.session.project.join();
                let installed = self.session.project.installed();
                let comes = |path: &&PathBuf| {
                    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
                    ["", ".sty", ".cls"]
                        .iter()
                        .any(|ending| installed.is_some_and(|installed| installed.has(&format!("{name}{ending}"))))
                };
                let files =
                    self.session.project.wanted().filter(|path| !self.session.host.is_file(path) && !comes(path));
                out.raw("{\"files\":").list(files, |out, path| {
                    out.text(&to_uri(path));
                });
                out.raw("}");
            }
            "tex-ls/registerFile" => {
                let path = params["uri"].as_str().and_then(from_uri).ok_or("the address is not valid")?;
                self.session.host.0.insert(path, false);
                self.announce();
                out.null();
            }
            "initialized" | "exit" | "textDocument/didSave" | "$/cancelRequest" | "$/setTrace" => out.null(),
            "textDocument/didOpen" | "textDocument/didChange" | "textDocument/didClose" => {
                // A page also sends files that are not for TeX, such as `tex-ls.toml`.
                let path = params["textDocument"]["uri"].as_str().and_then(from_uri);
                let other = path.filter(|path| FileKind::of(path).is_none());
                if method != "textDocument/didOpen" && other.is_none() && self.session.document(params).is_none() {
                    return Err("the document is not open".to_owned());
                }
                let path = self.session.notify(method, params).or(other);
                if let Some(path) = path.filter(|_| method == "textDocument/didOpen") {
                    self.session.host.0.insert(path, false);
                }
                out.null();
            }
            _ => self.session.request(method, params, &mut out).map_err(|(_, message)| message)?,
        }
        String::from_utf8(out.0).map_err(|_| "the answer is not valid UTF-8".to_owned())
    }

    fn locate(&mut self, path: &Path, kind: &Value) {
        let paths = &mut self.session.host.0;
        match kind["state"].as_str() {
            Some("present") => {
                paths.insert(path.to_owned(), kind["value"] == "directory");
            }
            Some("absent") => {
                paths.remove(path);
                let open = |id| self.session.project.file(id).is_some_and(|file| file.open.is_some());
                if self.session.project.id(path).is_some_and(|id| !open(id)) {
                    self.session.project.remove(path);
                }
            }
            _ => {}
        }
    }

    /// Takes over logs, `.blg`, `.aux` and `.diagnostics.json` files, or forgets
    /// those without a text.
    fn built<'a>(&mut self, files: impl Iterator<Item = (&'a str, Option<&'a str>)>) {
        let mut roots = BTreeMap::new();
        for (path, text) in files {
            let path = normal(Path::new(path));
            let old = match text {
                Some(text) => self.outputs.insert(path.clone(), text.to_owned()),
                None => self.outputs.remove(&path),
            };
            match path.to_str().and_then(|path| path.strip_suffix(".diagnostics.json")) {
                // It says itself where its project is.
                Some(stem) => {
                    let stem = Path::new(stem);
                    let project = text.or(old.as_deref()).zip(path.parent());
                    let project = project.and_then(|(text, folder)| build::project_of(text, folder));
                    if let Some((project, name)) = project.zip(stem.file_name()) {
                        let name = format!("{}.tex", name.to_string_lossy());
                        roots.insert(project.join(name), PathBuf::from(format!("{}.log", stem.display())));
                    }
                }
                None => drop(roots.entry(path.with_extension("tex")).or_insert(path.with_extension("log"))),
            }
        }
        for (root, log) in roots {
            let known = ["log", "aux", "blg", "diagnostics.json"];
            let known = known.iter().any(|ending| self.outputs.contains_key(&log.with_extension(ending)));
            let build = known.then(|| build::read(&log, &root, |path| self.outputs.get(path).cloned()));
            self.session.project.built(&root, build);
        }
    }

    fn announce(&mut self) {
        let files = self.session.host.0.iter().filter(|(_, is_folder)| !**is_folder);
        let present: BTreeSet<PathBuf> = files.map(|(path, _)| path.clone()).collect();
        self.session.project.announce(present);
    }
}
