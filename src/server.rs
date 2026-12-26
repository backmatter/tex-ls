//! LSP over standard input and output.
//!
//! One thread reads, answers and writes. Requests finish faster than a thread
//! hand-off would take, so there are no snapshots, no cancellation and no
//! result that can be stale. A second thread reports problems shortly after an
//! edit, one file at a time, and lets every request go first.
use crate::disk::{self, Disk, Settings, pdf};
use crate::installed::{Installed, Search};
use crate::json::Json;
use crate::library;
use crate::project::{FileId, Project};
use crate::session::{Host, Session, Wishes, folders, read_folders, write_range};
use crate::text::{line_starts, position};
use crate::uri::{from_uri, to_uri};
use crate::viewer;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Edits closer together than this share a report.
const PAUSE: Duration = Duration::from_millis(3);

/// The file system.
pub struct Native;

impl Host for Native {
    fn list(&self, folder: &Path) -> Vec<(String, bool)> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let named = entries.filter_map(|entry| {
            // A link to a folder is one too.
            let is_folder = match entry.file_type().ok()? {
                kind if kind.is_symlink() => entry.path().is_dir(),
                kind => kind.is_dir(),
            };
            Some((entry.file_name().into_string().ok()?, is_folder))
        });
        named.collect()
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}

pub struct Server<W: Write> {
    out: W,
    session: Session<Native>,
    disk: Disk,
    /// The address and the list of diagnostics that the client shows.
    published: HashMap<FileId, (String, Vec<u8>)>,
    /// The same for settings files.
    noted: HashMap<PathBuf, Vec<u8>>,
    /// The memory of the last message, for the next one.
    spare: Vec<u8>,
    /// Requests to the client that something is worth asking for again.
    refresh: Vec<&'static str>,
    /// The installation has to be searched for.
    search: bool,
    /// Number of the last request to the client.
    asked: u32,
    /// The folders whose settings the client was asked for.
    scopes: Vec<PathBuf>,
    /// Where viewers find this server.
    meeting: Option<viewer::Meeting>,
}

struct Shared {
    server: Mutex<Server<File>>,
    /// A request is here, and the reporter should not take the lock.
    waiting: AtomicBool,
}

impl Shared {
    /// For requests.
    fn first(&self) -> MutexGuard<'_, Server<File>> {
        self.waiting.store(true, Ordering::Relaxed);
        let server = self.server.lock().unwrap_or_else(PoisonError::into_inner);
        self.waiting.store(false, Ordering::Relaxed);
        server
    }

    /// For work that can wait.
    fn later(&self) -> MutexGuard<'_, Server<File>> {
        while self.waiting.load(Ordering::Relaxed) {
            std::thread::yield_now();
        }
        self.server.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub fn read_message(input: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut length = None;
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().ok();
        }
    }
    let length: usize = length.ok_or_else(|| io::Error::other("message without Content-Length"))?;
    let mut body = Vec::new();
    input.take(length as u64).read_to_end(&mut body)?;
    Ok((body.len() == length).then_some(body))
}

/// The standard streams without the buffers of the standard library. Its output
/// is line buffered, which splits a message into two writes.
#[cfg(unix)]
fn streams() -> io::Result<(File, File)> {
    use std::os::fd::AsFd;
    let (input, output) = (io::stdin(), io::stdout());
    Ok((input.as_fd().try_clone_to_owned()?.into(), output.as_fd().try_clone_to_owned()?.into()))
}

#[cfg(windows)]
fn streams() -> io::Result<(File, File)> {
    use std::os::windows::io::AsHandle;
    let (input, output) = (io::stdin(), io::stdout());
    Ok((input.as_handle().try_clone_to_owned()?.into(), output.as_handle().try_clone_to_owned()?.into()))
}

#[cfg(not(any(unix, windows)))]
fn streams() -> io::Result<(File, File)> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Reports problems whenever something has changed.
fn report(shared: &Shared) -> io::Result<()> {
    std::thread::sleep(PAUSE);
    loop {
        let mut server = shared.later();
        server.session.project.join();
        // Packages are read here without keeping the requests waiting.
        if let Some((installed, names, known)) = server.session.project.unread() {
            drop(server);
            let files = library::read(&installed, names, &known);
            shared.later().session.project.learn(files);
        } else if !server.publish()? {
            return Ok(());
        }
    }
}

/// Finds out what TeX has, which takes longer than starting.
fn search(shared: Arc<Shared>, wake: SyncSender<()>) {
    std::thread::spawn(move || {
        let wanted = shared.later().session.wishes.search.clone();
        let installed = Installed::find(&wanted);
        let mut server = shared.later();
        if server.session.wishes.search != wanted {
            // The settings have changed, and another search is on its way.
            return;
        }
        let server = &mut *server;
        server.session.project.install(installed);
        server.disk.follow(&mut server.session.project);
        let _ = wake.try_send(());
    });
}

/// Lets PDF viewers find this server.
fn meet(shared: &Arc<Shared>) {
    let mut server = shared.later();
    if !server.session.client.shows_documents {
        return;
    }
    let (own, roots) = (server.session.wishes.meeting.clone(), server.session.project.roots.clone());
    let shared = shared.clone();
    let show = move |path: &Path, line: u32, column: u32| shared.later().show(path, line, column).is_ok();
    server.meeting = viewer::listen(own, &roots, show).ok();
}

/// Runs until `exit`. Returns whether the client shut down properly.
pub fn run(settings: Settings) -> io::Result<bool> {
    let (input, output) = streams()?;
    let mut input = io::BufReader::with_capacity(1 << 16, input);
    let shared =
        Arc::new(Shared { server: Mutex::new(Server::new(output, settings)), waiting: AtomicBool::new(false) });
    let (wake, woken) = sync_channel(1);
    let reporter = shared.clone();
    std::thread::spawn(move || while woken.recv().is_ok() && report(&reporter).is_ok() {});
    while let Some(body) = read_message(&mut input)? {
        let Ok(message) = serde_json::from_slice::<Value>(&body) else {
            continue;
        };
        let mut server = shared.first();
        let method = message["method"].as_str().unwrap_or_default();
        if method == "exit" {
            server.meeting = None;
            return Ok(server.session.shutdown);
        }
        server.handle(method, &message)?;
        if server.is_due() {
            // Full means that a report is due already.
            let _ = wake.try_send(());
        }
        if std::mem::take(&mut server.search) {
            search(shared.clone(), wake.clone());
        }
        if method == "initialized" {
            drop(server);
            meet(&shared);
        }
    }
    let mut server = shared.first();
    server.meeting = None;
    Ok(server.session.shutdown)
}

/// Room in front of a message for its header, which needs the length.
const HEAD: usize = 32;

const WATCH: &str = r#"{"registrations":[{
"id":"watch","method":"workspace/didChangeWatchedFiles","registerOptions":{"watchers":[
{"globPattern":"**/*.{tex,ltx,tikz,pgf,sty,cls,clo,def,cfg,bbx,cbx,lbx,ldf,lco,bib,log,aux,blg,diagnostics.json}"},
{"globPattern":"**/*.{pdf,png,jpg,jpeg,eps,svg}","kind":5},
{"globPattern":"**/{tex-ls.toml,.gitignore}"}]}}]}"#;

const INTERNAL: i32 = -32603;

/// One answer that fails must not end the session. Answers change nothing, so
/// the next one is as good as ever. The reason is on standard error.
fn survive<T>(answer: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(answer)).ok()
}

/// An empty message that uses the memory of the last one.
fn begin(spare: &mut Vec<u8>) -> Json {
    let mut bytes = std::mem::take(spare);
    bytes.clear();
    bytes.resize(HEAD, 0);
    Json(bytes)
}

fn is_artifact(path: &Path) -> bool {
    path.extension().is_some_and(|end| end == "log" || end == "aux" || end == "blg")
        || path.to_str().is_some_and(|path| path.ends_with(".diagnostics.json"))
}

impl<W: Write> Server<W> {
    fn new(out: W, settings: Settings) -> Self {
        Self {
            out,
            session: Session::new(Native),
            disk: Disk::new(settings, Search::default()),
            published: HashMap::new(),
            noted: HashMap::new(),
            spare: Vec::new(),
            refresh: Vec::new(),
            search: false,
            asked: 0,
            scopes: Vec::new(),
            meeting: None,
        }
    }

    fn project(&mut self) -> &mut Project {
        &mut self.session.project
    }

    fn is_due(&self) -> bool {
        self.session.project.is_changed() || self.disk.builds_due || !self.refresh.is_empty()
    }

    fn handle(&mut self, method: &str, message: &Value) -> io::Result<()> {
        let params = &message["params"];
        if method.is_empty() {
            // An answer of the client.
            if message["id"] == "settings"
                && let Some([window, folders @ ..]) = message["result"].as_array().map(Vec::as_slice)
                && window.as_object().is_some_and(|all| !all.is_empty())
            {
                self.settings(window, folders);
            }
            return Ok(());
        }
        let Some(id) = message.get("id") else {
            return self.notify(method, params);
        };
        let mut out = begin(&mut self.spare);
        out.raw("{\"jsonrpc\":\"2.0\",\"id\":").raw(&id.to_string());
        let head = out.0.len();
        out.raw(",\"result\":");
        if let Err((code, message)) = self.request(method, params, &mut out) {
            out.0.truncate(head);
            out.raw(",\"error\":{\"code\":").raw(&code.to_string());
            out.raw(",\"message\":").text(&message).raw("}");
        }
        out.raw("}");
        self.send(out)
    }

    fn request(&mut self, method: &str, params: &Value, out: &mut Json) -> Result<(), (i32, String)> {
        match method {
            "initialize" => {
                self.session.initialize(params);
                self.session.project.exists = disk::exists();
                self.disk = Disk::new(self.disk.settings.clone(), self.session.wishes.search.clone());
                self.disk.load(&mut self.session.project);
                out.raw("{\"capabilities\":");
                self.session.capabilities(out);
                out.raw(",\"serverInfo\":{\"name\":\"tex-ls\",\"version\":").text(env!("CARGO_PKG_VERSION")).raw("}}");
                Ok(())
            }
            "workspace/executeCommand" if params["command"] == "tex-ls.forwardSearch" && !self.session.shutdown => {
                self.forward(&params["arguments"][0], out);
                Ok(())
            }
            _ => {
                if !self.session.client.watches {
                    self.disk.refresh(&mut self.session.project);
                }
                self.disk.look_for_builds(&self.session.project);
                self.search |= self.disk.has_new_packages(&self.session.project);
                survive(|| self.session.request(method, params, out))
                    .unwrap_or_else(|| Err((INTERNAL, format!("{method} failed, please report it"))))
            }
        }
    }

    fn send(&mut self, Json(mut bytes): Json) -> io::Result<()> {
        // One write per message: a client never waits for the second half.
        let head = format!("Content-Length: {}\r\n\r\n", bytes.len() - HEAD);
        let start = HEAD - head.len();
        bytes[start..HEAD].copy_from_slice(head.as_bytes());
        self.out.write_all(&bytes[start..])?;
        // Large answers are rare, and their memory is worth more elsewhere.
        if bytes.capacity() <= 1 << 18 {
            self.spare = bytes;
        }
        Ok(())
    }

    /// Sends a request to the client. Only the one named `settings` has an
    /// answer that matters.
    fn ask(&mut self, id: &str, method: &str, params: &str) -> io::Result<()> {
        self.asked += 1;
        let id = if id.is_empty() { self.asked.to_string() } else { id.to_owned() };
        let mut out = begin(&mut self.spare);
        out.raw("{\"jsonrpc\":\"2.0\",\"id\":").text(&id).raw(",\"method\":").text(method);
        if !params.is_empty() {
            out.raw(",\"params\":").raw(params);
        }
        out.raw("}");
        self.send(out)
    }

    /// Asks for the settings of the window and of each folder in it. With one
    /// folder they are the same.
    fn ask_for_settings(&mut self) -> io::Result<()> {
        self.scopes = self.session.project.roots.clone();
        if self.scopes.len() < 2 {
            self.scopes.clear();
        }
        let mut items = Json::default();
        items.raw("{\"items\":[{\"section\":\"tex-ls\"}");
        for folder in &self.scopes {
            items.raw(",{\"section\":\"tex-ls\",\"scopeUri\":").text(&to_uri(folder)).raw("}");
        }
        items.raw("]}");
        self.ask("settings", "workspace/configuration", &String::from_utf8(items.0).unwrap_or_default())
    }

    fn settings(&mut self, value: &Value, folders: &[Value]) {
        let old = std::mem::take(&mut self.session.wishes);
        self.session.wishes = Wishes::read(value, &mut self.session.project);
        read_folders(&mut self.session.wishes, folders, &self.scopes, &mut self.session.project);
        self.search |= old.search != self.session.wishes.search;
        if old.hints != self.session.wishes.hints && self.session.client.refreshes_hints {
            self.refresh.push("workspace/inlayHint/refresh");
        }
        if old.compiler != self.session.wishes.compiler {
            let open: Vec<FileId> = self.published.keys().copied().collect();
            open.into_iter().for_each(|id| self.project().touch(id));
        }
    }

    fn notify(&mut self, method: &str, params: &Value) -> io::Result<()> {
        match method {
            "initialized" => {
                self.search = true;
                if self.session.client.watches {
                    self.ask("watch", "client/registerCapability", WATCH)?;
                }
                if self.session.client.settings && self.session.project.roots.len() > 1 {
                    self.ask_for_settings()?;
                }
                return Ok(());
            }
            "workspace/didChangeConfiguration" => {
                let settings = &params["settings"];
                let several = self.session.project.roots.len() > 1;
                if self.session.client.settings && (several || !settings.is_object()) {
                    self.ask_for_settings()?;
                } else if settings.is_object() {
                    self.settings(settings, &[]);
                }
                return Ok(());
            }
            "workspace/didChangeWorkspaceFolders" => {
                let event = &params["event"];
                let (added, removed) = (folders(&event["added"]).collect(), folders(&event["removed"]).collect());
                self.disk.change_folders(&mut self.session.project, added, removed);
                if self.session.client.settings {
                    self.ask_for_settings()?;
                }
                return Ok(());
            }
            // Not every client watches files.
            "workspace/didChangeWatchedFiles" | "workspace/didRenameFiles" => {
                let list = if method == "workspace/didRenameFiles" { "files" } else { "changes" };
                let changes = params[list].as_array().into_iter().flatten();
                let paths = changes.flat_map(|change| [&change["uri"], &change["oldUri"], &change["newUri"]]);
                let mut other = false;
                for path in paths.filter_map(|uri| from_uri(uri.as_str()?)) {
                    if is_artifact(&path) {
                        self.disk.builds_due = true;
                    } else if self.session.project.kind(&path).is_none()
                        && path.extension().is_some_and(|end| end != "toml")
                    {
                        other = true;
                    } else {
                        self.disk.reload(&mut self.session.project, &path);
                    }
                }
                if other {
                    self.session.project.look_again();
                }
                self.disk.follow(&mut self.session.project);
                return Ok(());
            }
            "textDocument/didOpen" => {
                if let Some(path) = params["textDocument"]["uri"].as_str().and_then(from_uri) {
                    self.disk.open(&mut self.session.project, &path);
                }
                self.disk.builds_due = true;
            }
            "textDocument/didSave" => self.disk.builds_due = true,
            _ => {}
        }
        let changed = self.session.notify(method, params);
        if method == "textDocument/didClose"
            && let Some(path) = changed.filter(|path| self.session.project.id(path).is_some())
        {
            // The unsaved text goes away with the window.
            self.disk.reload(&mut self.session.project, &path);
        }
        if self.session.project.is_stale() {
            self.disk.follow(&mut self.session.project);
        }
        Ok(())
    }

    /// Reports the next file. `false` if there is none.
    fn publish(&mut self) -> io::Result<bool> {
        if self.session.shutdown {
            return Ok(false);
        }
        if std::mem::take(&mut self.disk.builds_due) && self.disk.read_builds(&mut self.session.project) {
            if self.session.client.refreshes_hints {
                self.refresh.push("workspace/inlayHint/refresh");
            }
            return Ok(true);
        }
        if let Some(method) = self.refresh.pop() {
            self.ask("", method, "")?;
            return Ok(true);
        }
        self.publish_settings()?;
        self.project().join();
        if self.project().take_repainted() && self.session.client.refreshes_colors {
            self.refresh.push("workspace/semanticTokens/refresh");
        }
        if !self.session.client.takes_reports {
            self.project().take_dirty();
            return Ok(false);
        }
        let Some(id) = self.project().next_dirty() else {
            return Ok(false);
        };
        let mut items = Json::default();
        if survive(|| self.session.diagnostics(&mut items, id)).is_none() {
            items.0 = b"[]".to_vec();
        }
        let file = self.session.project.file(id);
        // Compared as sent, because positions also depend on the text. An open
        // file gets its first report even if there is nothing in it.
        let same = match self.published.get(&id) {
            Some((_, known)) => *known == items.0,
            None => items.0 == b"[]" && file.is_none_or(|file| file.open.is_none()),
        };
        if same {
            return Ok(true);
        }
        let uri = match file {
            Some(file) => file.uri.clone(),
            None => self.published.remove(&id).expect("differs from it").0,
        };
        let version = file.and_then(|file| file.open);
        let exists = file.is_some();
        self.send_report(&uri, version, &items.0)?;
        if exists {
            self.published.insert(id, (uri, items.0));
        }
        Ok(true)
    }

    fn send_report(&mut self, uri: &str, version: Option<i32>, items: &[u8]) -> io::Result<()> {
        let mut out = begin(&mut self.spare);
        out.raw("{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":").text(uri);
        if let Some(version) = version {
            out.raw(",\"version\":").raw(&version.to_string());
        }
        out.raw(",\"diagnostics\":");
        out.0.extend_from_slice(if items.is_empty() { b"[]" } else { items });
        out.raw("}}");
        self.send(out)
    }

    /// Reports the mistakes in `tex-ls.toml`.
    fn publish_settings(&mut self) -> io::Result<()> {
        let wrong = self.session.project.configs().iter().filter(|config| !config.mistakes.is_empty());
        let mut found: HashMap<PathBuf, Vec<u8>> = HashMap::new();
        for config in wrong {
            let lines = line_starts(config.text.as_bytes());
            let mut items = Json::default();
            items.list(&config.mistakes, |out, (place, message)| {
                let at = |offset| position(&config.text, &lines, offset, self.session.encoding);
                out.raw("{\"range\":");
                write_range(out, at(place.start), at(place.end));
                out.raw(",\"severity\":1,\"source\":\"tex-ls\",\"message\":").text(message).raw("}");
            });
            found.insert(config.source.clone(), items.0);
        }
        if found == self.noted {
            return Ok(());
        }
        let old = std::mem::take(&mut self.noted);
        for path in old.keys().filter(|path| !found.contains_key(*path)) {
            self.send_report(&to_uri(path), None, b"")?;
        }
        for (path, items) in found.iter().filter(|(path, items)| old.get(*path) != Some(items)) {
            self.send_report(&to_uri(path), None, items)?;
        }
        self.noted = found;
        Ok(())
    }

    /// Shows a place of the source in the PDF.
    fn forward(&self, params: &Value, out: &mut Json) {
        let project = &self.session.project;
        let outcome = |out: &mut Json, name: &str| {
            out.raw("{\"outcome\":").text(name);
        };
        let path = params["uri"].as_str().and_then(from_uri);
        let id = path.as_ref().and_then(|path| project.id(path));
        let (Some(source), Some(id)) = (path, id) else {
            outcome(out, "unsupportedSource");
            out.raw("}");
            return;
        };
        let config = project.config(&source);
        let mut roots: Vec<PathBuf> = match &config.build.root {
            Some(root) => vec![config.folder.join(root)],
            None => project.roots_of(id).map(Path::to_owned).collect(),
        };
        // A file that is a document itself is meant.
        if roots.contains(&source) {
            roots = vec![source.clone()];
        }
        let line = params["position"]["line"].as_u64().unwrap_or_default() as u32 + 1;
        if roots.len() != 1 {
            outcome(out, "ambiguousRoot");
            out.raw(",\"candidates\":").list(&roots, |out, root| {
                out.text(&root.to_string_lossy());
            });
        } else {
            let pdf = pdf(project, &roots[0]);
            match &self.session.wishes.viewer {
                None => outcome(out, "unconfigured"),
                Some(_) if !pdf.is_file() => {
                    outcome(out, "missingPdf");
                    out.raw(",\"path\":").text(&pdf.to_string_lossy());
                }
                Some((program, arguments)) => match viewer::show(program, arguments, &source, &pdf, line) {
                    Ok(()) => {
                        outcome(out, "launched");
                        out.raw(",\"source\":").text(&source.to_string_lossy());
                        out.raw(",\"pdf\":").text(&pdf.to_string_lossy());
                        out.raw(",\"line1\":").number(line);
                    }
                    Err(error) => {
                        outcome(out, "launchFailed");
                        out.raw(",\"message\":").text(&format!("{program}: {error}"));
                    }
                },
            }
        }
        out.raw("}");
    }

    /// Lets the editor show a line that a PDF viewer asks for.
    fn show(&mut self, path: &Path, line: u32, column: u32) -> io::Result<()> {
        let project = &self.session.project;
        let known = project.id(path).and_then(|id| project.file(id));
        // The viewer can know the same folder by another name.
        let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        let inside = || project.roots.iter().any(|root| real(path).starts_with(real(root)));
        if known.is_none() && !project.roots.is_empty() && !inside() {
            // It belongs in another editor.
            return Err(io::ErrorKind::NotFound.into());
        }
        let mut params = Json::default();
        params.raw("{\"uri\":").text(&known.map_or_else(|| to_uri(path), |file| file.uri.clone()));
        params.raw(",\"takeFocus\":true,\"selection\":");
        write_range(&mut params, (line, column), (line, column));
        params.raw("}");
        let params = String::from_utf8(params.0).unwrap_or_default();
        self.ask("", "window/showDocument", &params)
    }
}
