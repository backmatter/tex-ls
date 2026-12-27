//! What one client has opened, can show and wants, around one project. Nothing
//! here reads files or starts threads, so every host can use it: `server.rs` is
//! the one for editors, and `browser/` runs in a web page.
use crate::config::Config;
use crate::installed::Search;
use crate::json::Json;
use crate::look::Paint;
use crate::project::{FileId, Project, normal, scan_file};
use crate::query::Outline;
use crate::rules::Diagnostic;
use crate::text::{self, Encoding};
use crate::uri::from_uri;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What answers need to know about files that are not part of the project.
pub trait Host {
    /// Names in a folder, and whether each is a folder itself.
    fn list(&self, folder: &Path) -> Vec<(String, bool)>;
    fn is_file(&self, path: &Path) -> bool;
}

/// Colors and fonts have names, and a client says which ones it knows.
#[derive(Default)]
pub struct Legend {
    pub types: Vec<&'static str>,
    pub modifiers: Vec<&'static str>,
    /// The number for each [`Paint`], if the client has a name for it.
    pub numbers: [Option<u32>; 14],
}

/// The name of each [`Paint`], and one that every client knows.
const PAINTS: [(&str, &str); 14] = [
    ("macro", ""),
    ("keyword", ""),
    ("type", ""),
    ("variable", ""),
    ("property", ""),
    ("namespace", ""),
    ("number", ""),
    ("comment", ""),
    ("parameter", ""),
    ("string", ""),
    ("texText", ""),
    ("texLiteral", ""),
    ("texPath", "string"),
    ("texMath", "operator"),
];

impl Legend {
    fn of(client: &Value) -> Self {
        let has = |list: &str, name: &str| {
            let names = client[list].as_array();
            names.is_some_and(|names| names.iter().any(|known| known == name))
        };
        let mut out = Self::default();
        for (index, (name, other)) in PAINTS.into_iter().enumerate() {
            let own = index >= Paint::Text as usize;
            let name = if !own || has("tokenTypes", name) { name } else { other };
            if name.is_empty() {
                continue;
            }
            let known = out.types.iter().position(|known| *known == name);
            out.numbers[index] = Some(known.unwrap_or(out.types.len()) as u32);
            if known.is_none() {
                out.types.push(name);
            }
        }
        out.modifiers.push("declaration");
        if has("tokenModifiers", "texBold") && has("tokenModifiers", "texItalic") {
            out.modifiers.extend(["texBold", "texItalic"]);
        }
        out
    }
}

/// What the client can do.
#[derive(Default)]
pub struct Client {
    pub links: bool,
    pub shared_range: bool,
    pub snippets: bool,
    /// People choose whether a completion replaces the rest of a word.
    pub replaces: bool,
    /// It shows a package next to a name.
    pub label_details: bool,
    /// It takes diagnostics from the server instead of asking for them.
    pub takes_reports: bool,
    pub shows_documents: bool,
    pub watches: bool,
    pub settings: bool,
    pub refreshes_hints: bool,
    pub refreshes_colors: bool,
    /// Shows Markdown in messages.
    pub markup: bool,
    /// Makes a link of the name of a rule.
    pub follows_codes: bool,
    pub legend: Legend,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hints {
    pub definitions: bool,
    pub references: bool,
    pub context: bool,
    pub pages: bool,
    pub names: bool,
    pub longest: usize,
}

impl Default for Hints {
    fn default() -> Self {
        Self { definitions: true, references: true, context: false, pages: false, names: false, longest: 32 }
    }
}

/// Settings of the editor that are not about the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wishes {
    pub search: Search,
    pub hints: Hints,
    /// Show what the compiler wrote into its log.
    pub compiler: bool,
    /// Program and arguments that show a place in the PDF.
    pub viewer: Option<(String, Vec<String>)>,
    /// Where viewers find this server.
    pub meeting: Option<PathBuf>,
}

impl Default for Wishes {
    fn default() -> Self {
        Self { search: Search::default(), hints: Hints::default(), compiler: true, viewer: None, meeting: None }
    }
}

impl Wishes {
    /// Reads the settings, which are always complete: what is absent has its
    /// default. They come bare or below the name of the server.
    pub fn read(value: &Value, project: &mut Project) -> Self {
        let value = if value["tex-ls"].is_object() { &value["tex-ls"] } else { value };
        let flag = |value: &Value, default: bool| value.as_bool().unwrap_or(default);
        let words = |value: &Value| -> Vec<String> {
            let words = value.as_array().into_iter().flatten();
            words.filter_map(|word| word.as_str().map(str::to_owned)).collect()
        };
        let number =
            |value: &Value| value.as_u64().filter(|number| (1..=1000).contains(number)).map(|number| number as usize);
        project.defaults.line_width = number(&value["lineWidth"]);
        project.defaults.indent_width = number(&value["indentWidth"]);
        let shown = &value["outline"];
        let names = shown["environmentNames"].as_object().into_iter().flatten();
        let names = names.filter_map(|(name, title)| Some((name.clone(), title.as_str()?.to_owned())));
        let all = Outline::default();
        project.shown = Outline {
            sections: flag(&shown["sections"], all.sections),
            frames: flag(&shown["frames"], all.frames),
            floats: flag(&shown["floats"], all.floats),
            theorems: flag(&shown["theorems"], all.theorems),
            labels: flag(&shown["labels"], all.labels),
            macros: flag(&shown["macros"], all.macros),
            environments: flag(&shown["environments"], all.environments),
            labelled_equations: flag(&shown["labelledEquations"], all.labelled_equations),
            unlabelled_equations: flag(&shown["unlabelledEquations"], all.unlabelled_equations),
            items: flag(&shown["items"], all.items),
            names: names.collect(),
        };
        let (texmf, hints, viewer) = (&value["texmf"], &value["inlayHints"], &value["forwardSearch"]);
        let base = project.roots.first().cloned().unwrap_or_default();
        let only = flag(&texmf["explicitOnly"], false);
        Self {
            search: Search {
                enabled: flag(&texmf["enabled"], true),
                roots: words(&texmf["roots"]).iter().map(|root| normal(&base.join(root))).collect(),
                ask: flag(&texmf["useKpsewhich"], true) && !only,
                only,
                owners: Vec::new(),
            },
            hints: Hints {
                definitions: flag(&hints["definitions"], true),
                references: flag(&hints["references"], true),
                context: flag(&hints["sourceContext"], false),
                pages: flag(&hints["pages"], false),
                names: flag(&hints["names"], false),
                longest: number(&hints["maxLength"]).unwrap_or(32),
            },
            compiler: flag(&value["diagnostics"]["compiler"], true),
            viewer: viewer["executable"]
                .as_str()
                .filter(|name| !name.is_empty())
                .map(|name| (name.to_owned(), words(&viewer["args"]))),
            meeting: viewer["ipcDir"].as_str().map(PathBuf::from),
        }
    }
}

/// What single folders of an editor's window want, in the order of `roots`.
/// Everything else is the same for the whole window.
pub fn read_folders(wishes: &mut Wishes, values: &[Value], roots: &[PathBuf], project: &mut Project) {
    let number =
        |value: &Value| value.as_u64().filter(|number| (1..=1000).contains(number)).map(|number| number as usize);
    project.widths.clear();
    let mut search = Search { enabled: false, roots: Vec::new(), ask: false, only: true, owners: Vec::new() };
    for (value, root) in values.iter().zip(roots).filter(|(value, _)| value.is_object()) {
        project.widths.push((root.clone(), [number(&value["lineWidth"]), number(&value["indentWidth"])]));
        let texmf = &value["texmf"];
        if texmf["enabled"] == false {
            continue;
        }
        let only = texmf["explicitOnly"] == true;
        search.enabled = true;
        search.only &= only;
        search.ask |= !only && texmf["useKpsewhich"] != false;
        for tree in texmf["roots"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let tree = normal(&root.join(tree));
            if tree.starts_with(root) && !search.owners.contains(root) {
                search.owners.push(root.clone());
            }
            if !search.roots.contains(&tree) {
                search.roots.push(tree);
            }
        }
    }
    if !project.widths.is_empty() {
        wishes.search = search;
    }
}

pub struct Session<H: Host> {
    pub project: Project,
    pub host: H,
    pub encoding: Encoding,
    pub client: Client,
    pub wishes: Wishes,
    pub shutdown: bool,
    /// Documents without a file, such as `untitled:Untitled-1`, and the paths
    /// that stand for them.
    unsaved: HashMap<String, PathBuf>,
    /// How many of them there have been, so that no two share a path.
    numbered: usize,
    /// The file and line of the last position that was sent.
    near: Cell<(FileId, usize)>,
    /// The last highlighting of each open file, to send only what changed.
    pub(crate) painted: RefCell<HashMap<FileId, (u32, Vec<u32>)>>,
    /// What was reported for each open file. An editor asks for repairs at every
    /// step of the cursor.
    pub(crate) reported: RefCell<HashMap<FileId, Arc<Vec<Diagnostic>>>>,
    /// Where the last completion was, for more about one of its items.
    pub(crate) completed: Cell<FileId>,
}

pub type Reply = Result<(), (i32, String)>;

impl<H: Host> Session<H> {
    pub fn new(host: H) -> Self {
        Self {
            project: Project::default(),
            host,
            encoding: Encoding::Utf16,
            client: Client::default(),
            wishes: Wishes::default(),
            shutdown: false,
            unsaved: HashMap::new(),
            numbered: 0,
            near: Cell::default(),
            painted: RefCell::default(),
            reported: RefCell::default(),
            completed: Cell::default(),
        }
    }

    /// Takes over what the client says about itself. Its project is empty
    /// until the host fills it.
    pub fn initialize(&mut self, params: &Value) {
        let mut roots: Vec<PathBuf> = folders(&params["workspaceFolders"]).collect();
        if roots.is_empty() {
            roots.extend(params["rootUri"].as_str().and_then(from_uri));
        }
        let client = &params["capabilities"];
        let has = |value: &Value, word: &str| value.as_array().is_some_and(|all| all.iter().any(|one| one == word));
        let (text, workspace) = (&client["textDocument"], &client["workspace"]);
        self.encoding = match has(&client["general"]["positionEncodings"], "utf-8") {
            true => Encoding::Utf8,
            false => Encoding::Utf16,
        };
        let reports = &text[if text["diagnostic"].is_null() { "publishDiagnostics" } else { "diagnostic" }];
        self.client = Client {
            links: text["definition"]["linkSupport"] == true,
            shared_range: has(&text["completion"]["completionList"]["itemDefaults"], "editRange"),
            snippets: text["completion"]["completionItem"]["snippetSupport"] == true,
            replaces: text["completion"]["completionItem"]["insertReplaceSupport"] == true,
            label_details: text["completion"]["completionItem"]["labelDetailsSupport"] == true,
            takes_reports: !text["publishDiagnostics"].is_null() || text["diagnostic"].is_null(),
            shows_documents: client["window"]["showDocument"]["support"] == true,
            watches: workspace["didChangeWatchedFiles"]["dynamicRegistration"] == true,
            settings: workspace["configuration"] == true,
            refreshes_hints: workspace["inlayHint"]["refreshSupport"] == true,
            refreshes_colors: workspace["semanticTokens"]["refreshSupport"] == true,
            markup: reports["markupMessageSupport"] == true,
            follows_codes: reports["codeDescriptionSupport"] == true,
            legend: Legend::of(&text["semanticTokens"]),
        };
        self.project = Project::new(roots);
        self.project.delegates = client["experimental"]["texEmbeddedHighlighting"] == true;
        self.project.continues = client["experimental"]["texSuggestArguments"] == true;
        self.wishes = Wishes::read(&params["initializationOptions"], &mut self.project);
    }

    pub fn capabilities(&self, out: &mut Json) {
        let encoding = match self.encoding {
            Encoding::Utf8 => "utf-8",
            Encoding::Utf16 => "utf-16",
        };
        out.raw("{\"positionEncoding\":").text(encoding).raw(",").raw(CAPABILITIES);
        if !self.client.takes_reports {
            out.raw(",\"diagnosticProvider\":{\"identifier\":\"tex-ls\",\"interFileDependencies\":true,\"workspaceDiagnostics\":true}");
        }
        out.raw(",\"semanticTokensProvider\":{\"full\":{\"delta\":true},\"range\":true,\"legend\":{\"tokenTypes\":");
        out.list(&self.client.legend.types, |out, name| {
            out.text(name);
        });
        out.raw(",\"tokenModifiers\":").list(&self.client.legend.modifiers, |out, name| {
            out.text(name);
        });
        out.raw("}}}");
    }

    /// The path for an address. Documents without a file have one that nothing
    /// can load.
    pub fn path(&self, uri: &str) -> Option<PathBuf> {
        from_uri(uri).or_else(|| self.unsaved.get(uri).cloned())
    }

    pub fn document(&self, params: &Value) -> Option<FileId> {
        self.project.id(&self.path(params["textDocument"]["uri"].as_str()?)?)
    }

    pub fn offset(&self, id: FileId, position: &Value) -> Option<usize> {
        let file = self.project.file(id)?;
        place(&file.text, &file.scan.lines, position, self.encoding)
    }

    pub fn set(&mut self, path: &Path, text: String, open: Option<i32>) -> Option<FileId> {
        let kind = self.project.kind(path)?;
        let scan = scan_file(&text, kind, self.project.wrappers());
        self.project.set(path, text, scan, open)
    }

    /// Follows what the editor does with its documents, and returns the path of
    /// the one that changed.
    pub fn notify(&mut self, method: &str, params: &Value) -> Option<PathBuf> {
        let document = &params["textDocument"];
        let uri = document["uri"].as_str()?;
        let version = document["version"].as_i64().unwrap_or_default() as i32;
        match method {
            "textDocument/didOpen" => {
                let text = document["text"].as_str()?;
                let path = match from_uri(uri) {
                    Some(path) => path,
                    None => {
                        let ending = if document["languageId"] == "bibtex" { "bib" } else { "tex" };
                        let path = PathBuf::from(format!("/untitled/{}/text.{ending}", self.numbered));
                        self.numbered += 1;
                        self.unsaved.entry(uri.to_owned()).or_insert(path).clone()
                    }
                };
                let id = self.set(&path, text.to_owned(), Some(version))?;
                self.project.spell(id, uri);
                Some(path)
            }
            "textDocument/didChange" => {
                let path = self.path(uri)?;
                let id = self.project.id(&path)?;
                let (mut text, mut lines) = self.project.take_text(id)?;
                for (index, change) in params["contentChanges"].as_array().into_iter().flatten().enumerate() {
                    let new = change["text"].as_str().unwrap_or_default();
                    if index > 0 {
                        lines = text::line_starts(text.as_bytes());
                    }
                    let place = |position: &Value| place(&text, &lines, position, self.encoding);
                    match (place(&change["range"]["start"]), place(&change["range"]["end"])) {
                        (Some(start), Some(end)) => text.replace_range(start..end.max(start), new),
                        _ => text = new.to_owned(),
                    }
                }
                self.project.forget_messages(&path);
                self.set(&path, text, Some(version));
                Some(path)
            }
            "textDocument/didClose" => {
                let path = self.path(uri)?;
                let id = self.project.id(&path)?;
                self.painted.get_mut().remove(&id);
                self.reported.get_mut().remove(&id);
                if self.unsaved.remove(uri).is_some() {
                    self.project.remove(&path);
                } else {
                    let text = self.project.file(id)?.text.clone();
                    self.set(&path, text, None);
                }
                Some(path)
            }
            _ => None,
        }
    }

    /// Takes over the settings of a page, all at once: what `tex-ls.toml` can
    /// have, `outline` and `inlayHints`. Returns what is wrong with them.
    pub fn page_settings(&mut self, settings: &Value) -> Vec<String> {
        let folder = self.project.roots.first().cloned().unwrap_or_default();
        let read = |only_format: bool| {
            let mut text = String::new();
            for (key, value) in settings.as_object().into_iter().flatten() {
                if (key == "format") == only_format && !matches!(key.as_str(), "outline" | "inlayHints") {
                    text.push_str(&Value::from(key.as_str()).to_string());
                    text.push('=');
                    toml(value, &mut text);
                    text.push('\n');
                }
            }
            Config::parse(&text, folder.clone())
        };
        let (format, rest) = (read(true), read(false));
        let mistakes: Vec<String> =
            format.mistakes.into_iter().chain(rest.mistakes.clone()).map(|(_, message)| message).collect();
        if mistakes.is_empty() {
            self.wishes = Wishes::read(settings, &mut self.project);
            self.project.defaults = format.format;
            // The formatter's are sent with every request to format.
            let known = self.project.configs().iter().find(|config| config.folder == folder);
            if known.map_or("", |config| &config.text) != rest.text {
                self.project.configure(&folder, (!rest.text.is_empty()).then_some(rest));
            }
        }
        mistakes
    }

    pub fn range(&self, out: &mut Json, id: FileId, start: u32, end: u32) {
        let Some(file) = self.project.file(id) else {
            return out.null();
        };
        let (known, line) = self.near.get();
        let near = Cell::new(if known == id { line } else { 0 });
        let (a, b) = text::range(&file.text, &file.scan.lines, (start, end), self.encoding, &near);
        self.near.set((id, near.get()));
        write_range(out, a, b);
    }

    pub fn uri(&self, out: &mut Json, id: FileId) {
        // Quotes and backslashes are percent-encoded, so nothing needs escapes.
        let uri = self.project.file(id).map_or("", |file| file.uri.as_str());
        out.raw("\"").raw(uri).raw("\"");
    }

    pub fn location(&self, out: &mut Json, id: FileId, start: u32, end: u32) {
        out.raw("{\"uri\":");
        self.uri(out, id);
        out.raw(",\"range\":");
        self.range(out, id, start, end);
        out.raw("}");
    }
}

pub fn write_range(out: &mut Json, a: (u32, u32), b: (u32, u32)) {
    out.raw("{\"start\":{\"line\":").number(a.0);
    out.raw(",\"character\":").number(a.1);
    out.raw("},\"end\":{\"line\":").number(b.0);
    out.raw(",\"character\":").number(b.1).raw("}}");
}

pub fn folders(list: &Value) -> impl Iterator<Item = PathBuf> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(|folder| from_uri(folder["uri"].as_str()?))
}

fn place(text: &str, lines: &[u32], position: &Value, encoding: Encoding) -> Option<usize> {
    let number = |value: &Value| Some(value.as_u64()?.min(u32::MAX.into()) as u32);
    let (line, column) = (number(&position["line"])?, number(&position["character"])?);
    Some(text::offset(text, lines, line, column, encoding))
}

/// The same value in the notation of `tex-ls.toml`.
fn toml(value: &Value, out: &mut String) {
    match value {
        Value::Object(items) => {
            out.push('{');
            for (index, (key, value)) in items.iter().enumerate() {
                out.push_str(if index > 0 { "," } else { "" });
                out.push_str(&Value::from(key.as_str()).to_string());
                out.push('=');
                toml(value, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for item in items {
                toml(item, out);
                out.push(',');
            }
            out.push(']');
        }
        Value::Null => out.push_str("{}"),
        other => out.push_str(&other.to_string()),
    }
}

const CAPABILITIES: &str = r#""textDocumentSync":{"openClose":true,"change":2,"save":{"includeText":false}},
"definitionProvider":true,"referencesProvider":true,"hoverProvider":true,"documentHighlightProvider":true,
"documentSymbolProvider":true,"workspaceSymbolProvider":true,"foldingRangeProvider":true,"documentLinkProvider":{},
"renameProvider":{"prepareProvider":true},
"codeActionProvider":{"codeActionKinds":["quickfix","refactor.rewrite","source.fixAll.tex-ls"]},
"completionProvider":{"triggerCharacters":["\\","{","[",",","=","/","@"],"resolveProvider":true},
"signatureHelpProvider":{"triggerCharacters":["{","["],"retriggerCharacters":["}","]"]},
"colorProvider":true,"selectionRangeProvider":true,"linkedEditingRangeProvider":true,"inlayHintProvider":true,
"documentFormattingProvider":true,"documentRangeFormattingProvider":{"rangesSupport":true},
"documentOnTypeFormattingProvider":{"firstTriggerCharacter":"}","moreTriggerCharacter":["\n"]},
"executeCommandProvider":{"commands":["tex-ls.forwardSearch","tex-ls.inspectProject"]},
"workspace":{"workspaceFolders":{"supported":true,"changeNotifications":true},
"fileOperations":{"willRename":{"filters":[{"scheme":"file","pattern":{"glob":"**/*"}}]},"didRename":{"filters":[{"scheme":"file","pattern":{"glob":"**/*"}}]}}}"#;
