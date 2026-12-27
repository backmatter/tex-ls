//! Files, the documents they form, and which diagnostics an edit can change.
use crate::build::Build;
use crate::commands;
use crate::config::{Config, Format};
use crate::dtx::{self, Halves};
use crate::hash::{HashedMap, hash};
use crate::installed::Installed;
use crate::library::{self, Depth, Library, Reach, Summary};
use crate::moves::PICTURES;
use crate::query::Outline;
use crate::rules::Diagnostic;
use crate::scan::{Fact, Fault, Kind, MADE, Scan, Wrapper, Wrappers};
use crate::uri::to_uri;
use crate::{bib, scan};
use std::borrow::Cow;
use std::cmp::Ordering as Order;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

pub type FileId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Document,
    Package,
    /// A package together with its documentation.
    Source,
    Bib,
}

impl FileKind {
    pub fn of(path: &Path) -> Option<Self> {
        Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "tex" | "ltx" | "tikz" | "pgf" => Self::Document,
            "sty" | "cls" | "clo" | "def" | "cfg" | "bbx" | "cbx" | "lbx" | "ldf" | "lco" | "ins" => Self::Package,
            "dtx" => Self::Source,
            "bib" | "bibtex" => Self::Bib,
            _ => return None,
        })
    }
}

/// Which table a name belongs to. Equal spellings in two spaces stay apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Space {
    Label,
    Entry,
    Macro,
    Environment,
    Term,
    Counter,
    /// `@string` in a bibliography. Small letters and capitals are the same, and
    /// only [`crate::bib`] knows where they are.
    String,
}

impl Space {
    pub fn key(self, name: u64) -> u64 {
        const SIGNS: [u64; 7] = [
            0,
            0x517C_C1B7_2722_0A95,
            0x2545_F491_4F6C_DD1D,
            0x6C62_272E_07BB_0142,
            0x3C6E_F372_FE94_F82B,
            0x9216_D5D9_8979_FB1B,
            0x452E_EC27_9C1D_8E3F,
        ];
        name ^ SIGNS[self as usize]
    }

    pub fn defined_by(kind: Kind) -> Option<Self> {
        Some(match kind {
            Kind::Label => Self::Label,
            Kind::Entry => Self::Entry,
            Kind::Macro => Self::Macro,
            Kind::EnvDef => Self::Environment,
            Kind::Term => Self::Term,
            Kind::Counter => Self::Counter,
            _ => return None,
        })
    }

    pub fn named_by(kind: Kind) -> Option<Self> {
        Some(match kind {
            Kind::Ref => Self::Label,
            Kind::Cite => Self::Entry,
            Kind::Begin | Kind::End => Self::Environment,
            Kind::Gloss => Self::Term,
            Kind::Count => Self::Counter,
            _ => return Self::defined_by(kind),
        })
    }
}

pub struct File {
    pub path: PathBuf,
    pub uri: String,
    pub kind: FileKind,
    pub text: String,
    /// What is text and what is code, if only a part of it is either.
    pub(crate) halves: Option<Box<Halves>>,
    pub scan: Scan,
    /// The editor's version while it owns the text.
    pub open: Option<i32>,
    /// Belongs to a document although the settings leave it out. It counts for
    /// names, but nothing is reported or formatted unless it is open.
    pub guest: bool,
    /// Whether a document prints the text of this file, as `\lstinputlisting`
    /// does. Its line ends and blanks are what readers see.
    pub printed: bool,
    /// Sorted keys of labels, entries, macros and environments defined here.
    defs: Vec<u64>,
    /// Sorted keys of labels and entries used here.
    uses: Vec<u64>,
    /// Everything that can change how files join, reduced to one value.
    links: u64,
    /// Has its own `\begin{document}`, so it is a document even if another
    /// file loads it as well.
    own_document: bool,
    /// The document that a comment such as `% !TeX root = ../main.tex` names.
    root: Option<PathBuf>,
    habits: Habits,
    /// Names of installed files that this one can load.
    asks: Vec<String>,
    /// Documents that contain this file, ascending.
    documents: Vec<u32>,
    externals: Vec<External>,
    /// Descriptions that completion has shown, by the start of the name. Every
    /// key typed asks for them again. A changed file is a new one without any.
    pub(crate) described: Mutex<HashMap<u32, String>>,
    /// Whether a command may be defined here in an unusual way, by its hash.
    pub(crate) makes: Mutex<HashedMap<bool>>,
    signs: OnceLock<Signs>,
}

/// What the whole text of a file says about the documents with it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Signs {
    /// It changes where TeX looks for files, in a way that nobody can follow.
    pub hides_places: bool,
    /// It cites all that is in the bibliography.
    pub cites_all: bool,
}

/// Commands that change where TeX looks for files.
const HIDDEN_PLACES: &[&str] =
    &["input@path", "Ginput@path", "inputpath", "DeclareGraphicsExtensions", "DeclareGraphicsRule"];

impl File {
    /// The part that TeX sets as text, with blanks instead of the rest.
    pub fn prose(&self) -> &str {
        self.halves.as_ref().map_or(&self.text, |halves| &halves.text)
    }

    /// The text without the `%` in front of the documentation of a package.
    pub fn unmargined(&self) -> &str {
        self.halves.as_ref().map_or(&self.text, |halves| &halves.whole)
    }

    pub fn str(&self, fact: &Fact) -> &str {
        if let Some(made) = self.made(fact) {
            return made;
        }
        self.text.get(fact.start as usize..fact.end as usize).unwrap_or_default()
    }

    /// The name of a definition that TeX puts together, such as `\thex`.
    fn made(&self, fact: &Fact) -> Option<&str> {
        let is_made = matches!(fact.kind, Kind::Macro | Kind::EnvDef) && fact.level == MADE;
        let found =
            is_made.then(|| self.scan.made.iter().find(|(at, key, _)| (*at, *key) == (fact.start, fact.hash)))?;
        found.map(|(.., name)| name.as_str())
    }

    /// The whole name, where a wrapper such as `\figref{x}` adds `fig:`.
    pub fn name(&self, fact: &Fact) -> Cow<'_, str> {
        match self.made(fact) {
            Some(made) => made.into(),
            None => self.name_in(fact.start, fact.end),
        }
    }

    pub fn name_in(&self, start: u32, end: u32) -> Cow<'_, str> {
        let inner = self.text.get(start as usize..end as usize).unwrap_or_default();
        match self.affixes(start) {
            Some((prefix, suffix)) => Cow::Owned(format!("{prefix}{inner}{suffix}")),
            None => Cow::Borrowed(inner),
        }
    }

    pub fn affixes(&self, start: u32) -> Option<(&str, &str)> {
        let index = self.scan.affixes.binary_search_by_key(&start, |(at, ..)| *at).ok()?;
        let (_, prefix, suffix) = &self.scan.affixes[index];
        Some((prefix, suffix))
    }

    /// Each `\begin` with its `\end`. A half that only a macro can explain is
    /// left out, and so are the names of a wrong pair.
    pub(crate) fn pairs(&self) -> Vec<(&Fact, &Fact)> {
        let mut out = Vec::new();
        let mut open: Vec<&Fact> = Vec::new();
        for fact in &self.scan.facts {
            if fact.kind == Kind::Begin {
                open.push(fact);
            } else if fact.kind == Kind::End {
                let same = |begin: &&Fact| (begin.hash, begin.level) == (fact.hash, fact.level);
                if let Some(at) = open.iter().rposition(same) {
                    out.push((open[at], fact));
                    open.truncate(at);
                } else if self
                    .scan
                    .problems
                    .iter()
                    .any(|problem| problem.fault == Fault::WrongEnd && problem.start == fact.start)
                {
                    open.pop();
                }
            }
        }
        out
    }

    fn shares(&self, other: &File) -> bool {
        let (mut a, mut b) = (self.documents.iter().peekable(), other.documents.iter().peekable());
        while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
            match x.cmp(y) {
                Order::Equal => return true,
                Order::Less => drop(a.next()),
                Order::Greater => drop(b.next()),
            }
        }
        false
    }

    /// Whether a name can occur here. Environments are used without being
    /// indexed, because every file is full of them.
    pub fn mentions(&self, space: Space, name: u64) -> bool {
        let key = space.key(name);
        matches!(space, Space::Macro | Space::Environment) || self.uses(key) || self.defines(key)
    }

    pub(crate) fn signs(&self) -> Signs {
        *self.signs.get_or_init(|| {
            // Every edit asks for this, and the scan knows the commands.
            let used = |name: &str| self.scan.uses.hash.contains(&(hash(name.as_bytes()) as u32));
            let hidden = HIDDEN_PLACES.iter().map(|name| hash(name.as_bytes())).collect::<Vec<_>>();
            let of_kind = |kinds: &[Kind]| self.scan.facts.iter().any(|fact| kinds.contains(&fact.kind));
            let defined = |fact: &Fact| fact.kind == Kind::Macro && hidden.contains(&fact.hash);
            let guessed = |(_, folder): (_, &str)| folder.contains(['\\', '#']);
            let hides_places = self.kind != FileKind::Bib
                && (of_kind(&[Kind::ImportDir])
                    || HIDDEN_PLACES.iter().any(|name| used(name))
                    || self.scan.facts.iter().any(defined)
                    || (used("input") || used("Ginput")) && self.text.contains("input@path")
                    || of_kind(&[Kind::Class, Kind::Package])
                        && (self.text.contains("[demo]") || self.text.contains("TEXINPUTS"))
                    || used("graphicspath") && crate::look::graphics_folders(&self.text).any(guessed));
            Signs { hides_places, cites_all: used("nocite") && self.text.contains("\\nocite{*}") }
        })
    }

    pub(crate) fn used(&self) -> &[u64] {
        &self.uses
    }

    pub(crate) fn uses(&self, key: u64) -> bool {
        self.uses.binary_search(&key).is_ok()
    }

    fn defines(&self, key: u64) -> bool {
        self.defs.binary_search(&key).is_ok()
    }
}

/// Names of another document, usable behind a prefix.
pub(crate) struct External {
    pub(crate) prefix: String,
    /// `None` if the project does not have that document.
    pub(crate) document: Option<u32>,
}

/// Everything one root loads. Names are shared within a document, and a file
/// such as a common preamble can be part of many.
#[derive(Default)]
pub(crate) struct Document {
    /// In reading order, the root first.
    files: Vec<FileId>,
    pub(crate) has_class: bool,
    open_labels: bool,
    open_cites: bool,
    open_terms: bool,
    /// Some part was not found, so absence of a name proves nothing.
    pub(crate) incomplete: bool,
    /// A package was not found, so any command can exist.
    pub(crate) lacking: bool,
    asks: Vec<String>,
    pub(crate) reach: Arc<Reach>,
    pub(crate) habits: Habits,
}

/// What the languages and settings of a document change about its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Habits {
    /// `"` can be a command.
    pub quotes: bool,
    /// The space after a sentence is like any other.
    pub narrow: bool,
    /// The code of the main language, if the document names one.
    pub language: &'static str,
}

/// Languages of `babel` and `polyglossia`: code, whether `"` starts short forms
/// such as `"=`, and names.
const LANGUAGES: &[(&str, bool, &str)] = &[
    ("en", false, "english american british usenglish ukenglish canadian australian newzealand"),
    ("de", true, "german ngerman germanb austrian naustrian swissgerman nswissgerman"),
    ("nl", true, "dutch"),
    ("af", true, "afrikaans"),
    ("fi", true, "finnish"),
    ("sv", true, "swedish"),
    ("nb", true, "norsk norwegian"),
    ("nn", true, "nynorsk"),
    ("da", true, "danish"),
    ("pl", true, "polish"),
    ("cs", true, "czech"),
    ("sk", true, "slovak"),
    ("ru", true, "russian"),
    ("uk", true, "ukrainian"),
    ("bg", true, "bulgarian"),
    ("be", true, "belarusian"),
    ("sl", true, "slovene slovenian"),
    ("et", true, "estonian"),
    ("gl", true, "galician"),
    ("is", true, "icelandic"),
    ("eu", true, "basque"),
    ("ca", true, "catalan"),
    ("hr", true, "croatian"),
    ("sr", true, "serbian"),
    ("hu", true, "hungarian magyar"),
    ("fr", false, "french francais acadian canadien"),
    ("it", false, "italian"),
    ("es", false, "spanish"),
    ("pt", false, "portuguese brazil brazilian portuges"),
    ("el", false, "greek"),
    ("tr", false, "turkish"),
    ("ro", false, "romanian"),
    ("la", false, "latin"),
    ("vi", false, "vietnamese"),
];

fn language(name: &str) -> Option<&'static (&'static str, bool, &'static str)> {
    LANGUAGES.iter().find(|(.., names)| names.split(' ').any(|known| known == name))
}

impl Habits {
    fn join(&mut self, other: Self) {
        self.quotes |= other.quotes;
        self.narrow |= other.narrow;
        if self.language.is_empty() {
            self.language = other.language;
        }
    }

    fn of(text: &str, scan: &Scan) -> Self {
        let mut out = Self::default();
        for fact in &scan.facts {
            if !matches!(fact.kind, Kind::Package | Kind::Class) {
                continue;
            }
            let load = &text[fact.from as usize..fact.end as usize];
            let is_babel = fact.kind == Kind::Package && load.ends_with("babel");
            let mut main = false;
            for word in load.split(|letter: char| !(letter.is_ascii_alphanumeric() || letter == '=')) {
                let known = language(word.strip_prefix("main=").unwrap_or(word));
                let Some((code, quotes, _)) = known else { continue };
                out.quotes |= quotes;
                out.narrow |= *code != "en";
                // The last one counts, unless another is called the main one.
                if (is_babel || fact.kind == Kind::Class) && !main {
                    out.language = code;
                }
                main |= word.starts_with("main=");
            }
        }
        for command in ["\\setdefaultlanguage", "\\setmainlanguage"] {
            let Some(at) = memchr::memmem::find(text.as_bytes(), command.as_bytes()) else { continue };
            let rest = &text[at..];
            let name = rest.find('{').and_then(|open| rest[open + 1..].split('}').next());
            if let Some((code, ..)) = name.and_then(|name| language(name.trim())) {
                out.language = code;
            }
        }
        for (words, flag) in [
            (&["MakeOuterQuote", "useshorthands", "setdefaultlanguage", "setmainlanguage"][..], &mut out.quotes),
            (&["frenchspacing", "setdefaultlanguage", "setmainlanguage"], &mut out.narrow),
        ] {
            let keys: Vec<u32> = words.iter().map(|word| hash(word.as_bytes()) as u32).collect();
            *flag |= scan.uses.hash.iter().any(|word| keys.contains(word));
        }
        out
    }
}

impl Document {
    /// Whether a name that is not defined here is certainly undefined.
    pub(crate) fn whole(&self, space: Space) -> bool {
        !self.incomplete
            && match space {
                Space::Label => !self.open_labels,
                Space::Entry => !self.open_cites,
                Space::Term => !self.open_terms,
                _ => false,
            }
    }
}

#[derive(Default)]
pub struct Project {
    pub roots: Vec<PathBuf>,
    files: Vec<Option<File>>,
    by_path: HashMap<PathBuf, FileId>,
    defs: HashedMap<Vec<FileId>>,
    pub(crate) documents: Vec<Document>,
    /// Files with links to other documents.
    linking: Vec<FileId>,
    /// Loads without a target, by name: positions move with every edit.
    pub(crate) missing: BTreeSet<(FileId, u64)>,
    wanted: BTreeSet<PathBuf>,
    /// Files that are there and whose text nobody has given.
    present: BTreeSet<PathBuf>,
    /// Files that TeX reads as a part of a document, whatever their ending.
    parts: BTreeSet<PathBuf>,
    /// Files that `\import` loads, which look for others next to themselves.
    imported: BTreeSet<FileId>,
    /// Whether a file exists that is no part of the project, such as a picture.
    /// `None` if nobody can tell, or if TeX looks in more places than that.
    pub exists: Option<fn(&Path) -> bool>,
    /// Files that `exists` has found, because every report asks for them.
    there: Mutex<HashSet<PathBuf>>,
    /// `None` until the host has looked, `Some(None)` without TeX.
    pub(crate) installed: Option<Arc<Installed>>,
    /// The editor highlights the most common languages in listings itself.
    pub delegates: bool,
    /// The editor opens its list of suggestions where a completion ends in an
    /// argument that has some.
    pub continues: bool,
    library: Library,
    /// Installed files that were not read yet.
    unread: Vec<String>,
    /// Macros that wrap `\label` and its relatives, from all files.
    wrappers: Wrappers,
    rewrapped: bool,
    /// Whether an open file means something else since a definition elsewhere
    /// has changed.
    repainted: bool,
    stale: bool,
    dirty: BTreeSet<FileId>,
    /// Files that an editor shows.
    open: BTreeSet<FileId>,
    /// Ascending by folder, so that the last one that fits is the closest.
    configs: Vec<Config>,
    /// What the editor wants where no file says it.
    pub defaults: Format,
    /// Width of lines and of indentation where a folder has its own, in an
    /// editor with several of them.
    pub widths: Vec<(PathBuf, [Option<usize>; 2])>,
    /// What an outline contains.
    pub shown: Outline,
    /// What TeX left behind, by the path of the main file.
    pub(crate) builds: HashMap<PathBuf, Build>,
}

pub fn scan_file(text: &str, kind: FileKind, wrappers: &Wrappers) -> Scan {
    match kind {
        FileKind::Bib => bib::scan(text),
        FileKind::Document => scan::scan(text, false, wrappers),
        FileKind::Package => scan::scan(text, true, wrappers),
        FileKind::Source => dtx::scan_halves(text, wrappers),
    }
}

impl Project {
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self { roots: roots.iter().map(|root| normal(root)).collect(), ..Self::default() }
    }

    /// The settings for a file: those in the closest folder above it.
    pub fn config(&self, path: &Path) -> &Config {
        static DEFAULT: OnceLock<Config> = OnceLock::new();
        let mut configs = self.configs.iter().rev();
        configs.find(|config| path.starts_with(&config.folder)).unwrap_or_else(|| DEFAULT.get_or_init(Config::default))
    }

    pub fn configs(&self) -> &[Config] {
        &self.configs
    }

    /// Replaces the settings of a folder, or drops them.
    pub fn configure(&mut self, folder: &Path, config: Option<Config>) {
        self.configs.retain(|known| known.folder != folder);
        self.configs.extend(config);
        self.configs.sort_by(|a, b| a.folder.cmp(&b.folder));
        self.rewrapped = true;
        self.stale = true;
    }

    /// Chooses rules for this run on top of what the settings say.
    pub fn narrow(&mut self, select: Option<Vec<&'static str>>, ignore: Vec<&'static str>) {
        if select.is_none() && ignore.is_empty() {
            return;
        }
        if self.configs.is_empty() || self.configs[0].folder.parent().is_some() {
            let top = self.roots.first().and_then(|root| root.ancestors().last());
            let folder = top.unwrap_or(Path::new("/")).to_owned();
            self.configs.insert(0, Config { folder, ..Config::default() });
        }
        for config in &mut self.configs {
            if select.is_some() {
                config.select.clone_from(&select);
                config.extend_select.clear();
                config.ignore.clear();
            }
            config.ignore.extend(&ignore);
        }
    }

    /// Changes the style for this run, whatever the settings say.
    pub fn restyle(&mut self, table: &str) -> Result<(), String> {
        let formats = self.configs.iter_mut().map(|config| &mut config.format);
        formats.chain([&mut self.defaults]).try_for_each(|format| format.change(table))
    }

    /// How to read a file. TeX does not care about the endings of what
    /// `\input` names, so a document says it for the unusual ones.
    pub fn kind(&self, path: &Path) -> Option<FileKind> {
        FileKind::of(path).or_else(|| self.parts.contains(path).then_some(FileKind::Document))
    }

    pub fn id(&self, path: &Path) -> Option<FileId> {
        self.by_path.get(path).copied()
    }

    pub fn file(&self, id: FileId) -> Option<&File> {
        self.files.get(id as usize)?.as_ref()
    }

    pub fn files(&self) -> impl Iterator<Item = (FileId, &File)> {
        self.files.iter().enumerate().filter_map(|(id, file)| Some((id as FileId, file.as_ref()?)))
    }

    /// Files that share a document with this one, itself included.
    pub fn siblings(&self, id: FileId) -> Vec<FileId> {
        let documents = self.file(id).map_or(&[][..], |file| &file.documents);
        let mut files: Vec<FileId> =
            documents.iter().flat_map(|&document| &self.documents[document as usize].files).copied().collect();
        if documents.len() > 1 {
            files.sort_unstable();
            files.dedup();
        }
        files
    }

    pub fn share(&self, a: FileId, b: FileId) -> bool {
        self.file(a).zip(self.file(b)).is_some_and(|(a, b)| a.shares(b))
    }

    pub fn wrappers(&self) -> &Wrappers {
        &self.wrappers
    }

    /// Replaces or adds a file. `scan` must be the scan of `text` with
    /// [`Self::wrappers`].
    pub fn set(&mut self, path: &Path, text: String, scan: Scan, open: Option<i32>) -> Option<FileId> {
        let kind = self.kind(path)?;
        if self.id(path).and_then(|id| self.file(id)).is_some_and(|file| file.text != text) {
            self.forget_messages(path);
        }
        let (mut defs, mut uses) = (Vec::new(), Vec::new());
        let mut links = [scan.open_labels, scan.open_cites, scan.open_terms, scan.open_inputs]
            .iter()
            .fold(1, |bits, &flag| bits << 1 | u64::from(flag));
        let (mut own_document, mut part) = (false, false);
        for fact in &scan.facts {
            own_document |= fact.kind == Kind::Begin && fact.level == 0 && fact.hash == commands::table().document;
            part |= fact.kind == Kind::Class && &text[fact.start as usize..fact.end as usize] == "subfiles";
            if let Some(space) = Space::defined_by(fact.kind) {
                defs.push(space.key(fact.hash));
            } else if matches!(fact.kind, Kind::Ref | Kind::Cite | Kind::Gloss | Kind::Count) {
                uses.extend(Space::named_by(fact.kind).map(|space| space.key(fact.hash)));
            }
            if matches!(
                fact.kind,
                Kind::ImportDir
                    | Kind::Input
                    | Kind::Bib
                    | Kind::Package
                    | Kind::Class
                    | Kind::Prefix
                    | Kind::External
                    | Kind::Written
                    | Kind::Library
                    | Kind::Listing
            ) {
                if matches!(&text[fact.start as usize..fact.end as usize], "babel" | "biblatex" | "fontenc") {
                    links ^= hash(&text.as_bytes()[fact.from as usize..fact.start as usize]);
                }
                links =
                    hash(&(links ^ fact.hash).to_le_bytes()).rotate_left(fact.kind as u32 + u32::from(fact.level) * 8);
            }
        }
        own_document &= !part;
        let root = if own_document || kind != FileKind::Document { None } else { named_root(path, &text) };
        if let Some(root) = &root {
            links ^= hash(root.as_os_str().as_encoded_bytes());
        }
        let habits = match kind {
            FileKind::Bib => Habits::default(),
            _ => Habits::of(&text, &scan),
        };
        links ^= hash(habits.language.as_bytes());
        links =
            [own_document, habits.quotes, habits.narrow].iter().fold(links, |bits, &flag| bits << 1 | u64::from(flag));
        defs.sort_unstable();
        uses.sort_unstable();
        let id = match self.by_path.get(path) {
            Some(&id) => id,
            None => {
                let id = self.files.len() as FileId;
                self.files.push(None);
                self.by_path.insert(path.to_owned(), id);
                id
            }
        };
        let old = self.files[id as usize].take();
        self.stale |= old.as_ref().is_none_or(|file| file.links != links);
        self.rewrapped |= old.as_ref().map_or(&[][..], |file| &file.scan.wrappers) != scan.wrappers;
        let asks = match &old {
            Some(file) if file.links == links => file.asks.clone(),
            _ => library::wanted(&text, &scan),
        };
        let guest = old.as_ref().is_some_and(|file| file.guest);
        let printed = old.as_ref().is_some_and(|file| file.printed);
        let (path, uri, old, documents, externals) = match old {
            Some(file) => (file.path, file.uri, file.defs, file.documents, file.externals),
            None => (path.to_owned(), to_uri(path), Vec::new(), Vec::new(), Vec::new()),
        };
        self.rename_defs(id, &old, &defs, &documents);
        self.dirty.insert(id);
        match open {
            Some(_) => self.open.insert(id),
            None => self.open.remove(&id),
        };
        self.files[id as usize] = Some(File {
            path,
            uri,
            kind,
            halves: (kind == FileKind::Source).then(|| Box::new(dtx::halves(&text))),
            text,
            scan,
            open,
            guest,
            printed,
            defs,
            uses,
            links,
            own_document,
            root,
            habits,
            asks,
            documents,
            externals,
            described: Mutex::default(),
            makes: Mutex::default(),
            signs: OnceLock::new(),
        });
        Some(id)
    }

    /// Says whether the settings leave a file out.
    pub fn receive(&mut self, path: &Path, guest: bool) {
        if let Some(id) = self.id(path)
            && let Some(file) = self.files[id as usize].as_mut()
        {
            file.guest = guest;
        }
    }

    /// Another path of a file. Some disks do not care about capitals.
    pub fn alias(&mut self, path: PathBuf, id: FileId) {
        self.by_path.insert(path, id);
        self.stale = true;
    }

    pub fn remove(&mut self, path: &Path) {
        let Some(id) = self.by_path.remove(path) else {
            return;
        };
        self.stale = true;
        if self.file(id).is_some_and(|file| file.path != path) {
            // Only another name of the file is gone.
            return;
        }
        self.by_path.retain(|_, known| *known != id);
        if let Some(old) = self.files[id as usize].take() {
            self.rename_defs(id, &old.defs, &[], &old.documents);
            self.dirty.insert(id);
            self.open.remove(&id);
            self.rewrapped |= !old.scan.wrappers.is_empty();
        }
    }

    /// The diagnostics of many files, made on several cores.
    pub fn all_diagnostics(&self, ids: &[FileId], threads: usize) -> Vec<Vec<Diagnostic>> {
        let next = AtomicUsize::new(0);
        let work = || {
            let mut done = Vec::new();
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                match ids.get(index) {
                    Some(&id) => done.push((index, self.diagnostics(id))),
                    None => return done,
                }
            }
        };
        let mut all = std::thread::scope(|scope| {
            let helpers: Vec<_> = (1..threads.min(ids.len())).map(|_| scope.spawn(work)).collect();
            let mut done = work();
            done.extend(helpers.into_iter().flat_map(|helper| helper.join().expect("a check does not panic")));
            done
        });
        all.sort_unstable_by_key(|(index, _)| *index);
        all.into_iter().map(|(_, found)| found).collect()
    }

    /// Hands the text out for editing without a copy. Follow with [`Self::set`].
    pub fn take_text(&mut self, id: FileId) -> Option<(String, Vec<u32>)> {
        let file = self.files.get_mut(id as usize)?.as_mut()?;
        Some((std::mem::take(&mut file.text), std::mem::take(&mut file.scan.lines)))
    }

    /// Applies the difference of two sorted key lists, and marks the files that
    /// define or use a key whose number of definitions changed.
    fn rename_defs(&mut self, id: FileId, old: &[u64], new: &[u64], documents: &[u32]) {
        let (mut a, mut b) = (0, 0);
        let mut changed = Vec::new();
        while a < old.len() || b < new.len() {
            match (old.get(a), new.get(b)) {
                (Some(x), Some(y)) if x == y => {
                    a += 1;
                    b += 1;
                }
                (Some(&x), y) if y.is_none_or(|&y| x < y) => {
                    if let Some(files) = self.defs.get_mut(&x) {
                        if let Some(at) = files.iter().position(|&file| file == id) {
                            files.swap_remove(at);
                        }
                        if files.is_empty() {
                            self.defs.remove(&x);
                        }
                    }
                    changed.push(x);
                    a += 1;
                }
                (_, Some(&y)) => {
                    self.defs.entry(y).or_default().push(id);
                    changed.push(y);
                    b += 1;
                }
                _ => unreachable!("one list has a next key"),
            }
        }
        if changed.is_empty() || self.stale {
            return;
        }
        let mut near: Vec<FileId> = Vec::new();
        for &document in documents {
            near.extend(&self.documents[document as usize].files);
        }
        near.retain(|&other| {
            self.file(other).is_some_and(|file| changed.iter().any(|&key| file.uses(key) || file.defines(key)))
        });
        // Names behind a prefix have other keys, so all their users are checked.
        for (linking, file) in self.files() {
            if file
                .externals
                .iter()
                .any(|external| external.document.is_some_and(|document| documents.contains(&document)))
            {
                near.extend(self.siblings(linking));
            }
        }
        self.dirty.extend(near);
    }

    /// Files defining a name that share a document with `from`.
    pub fn defining(&self, space: Space, name: u64, from: FileId) -> impl Iterator<Item = FileId> {
        let own = self.file(from);
        let files = self.defs.get(&space.key(name)).map_or(&[][..], Vec::as_slice);
        files
            .iter()
            .copied()
            .filter(move |&id| id == from || own.zip(self.file(id)).is_some_and(|(own, file)| own.shares(file)))
    }

    /// Links to other documents that hold for `from`.
    pub(crate) fn externals(&self, from: FileId) -> Vec<&External> {
        let linking = self.linking.iter().filter(|&&id| self.share(id, from));
        linking.filter_map(|&id| self.file(id)).flat_map(|file| &file.externals).collect()
    }

    pub(crate) fn defined_in(&self, space: Space, name: u64, document: u32) -> bool {
        let files = self.defs.get(&space.key(name)).map_or(&[][..], Vec::as_slice);
        files.iter().any(|&id| self.file(id).is_some_and(|file| file.documents.binary_search(&document).is_ok()))
    }

    /// Where the definition of a name is to be looked for: the file to look
    /// from and the length of the prefix that leads to another document.
    pub fn resolve(&self, space: Space, name: &str, from: FileId) -> (FileId, usize) {
        if !matches!(space, Space::Label | Space::Entry)
            || self.linking.is_empty()
            || self.defining(space, hash(name.as_bytes()), from).next().is_some()
        {
            return (from, 0);
        }
        let found = self.externals(from).into_iter().find_map(|external| {
            let (document, rest) = (external.document?, name.strip_prefix(external.prefix.as_str())?);
            let root = self.documents[document as usize].files[0];
            self.defined_in(space, hash(rest.as_bytes()), document).then_some((root, external.prefix.len()))
        });
        found.unwrap_or((from, 0))
    }

    /// Prefixes by which other documents reach the names of `document`, with
    /// the files that can use them.
    pub fn reached_from(&self, document: u32) -> impl Iterator<Item = (&str, Vec<FileId>)> {
        self.linking.iter().filter_map(|&id| Some((id, self.file(id)?))).flat_map(move |(id, file)| {
            let to = file.externals.iter().filter(move |external| external.document == Some(document));
            to.map(move |external| (external.prefix.as_str(), self.siblings(id)))
        })
    }

    /// What holds for the text of a file, whichever document prints it.
    pub(crate) fn habits(&self, id: FileId) -> Habits {
        let mut out = self.file(id).map_or(Habits::default(), |file| file.habits);
        for &document in self.documents(id) {
            let habits = self.documents[document as usize].habits;
            out.join(habits);
        }
        out
    }

    pub fn documents(&self, id: FileId) -> &[u32] {
        self.file(id).map_or(&[], |file| &file.documents)
    }

    pub fn document_files(&self, document: u32) -> &[FileId] {
        &self.documents[document as usize].files
    }

    /// Tells the project what TeX can load besides its own files. Without TeX,
    /// this is what it could load elsewhere.
    pub fn install(&mut self, installed: Option<Installed>) {
        let installed = installed.map_or_else(|| Installed::catalog().clone(), Arc::new);
        self.library.check(|name| installed.path(name));
        self.there.get_mut().unwrap_or_else(PoisonError::into_inner).clear();
        self.installed = Some(installed);
        self.stale = true;
    }

    /// Whether more is known soon: the host still looks for or reads packages.
    pub fn is_reading(&self) -> bool {
        self.installed.is_none() || !self.unread.is_empty()
    }

    pub fn installed(&self) -> Option<&Arc<Installed>> {
        self.installed.as_ref()
    }

    /// Installed files that the documents load and the host has not read yet,
    /// with the names of those it has. The host answers with [`Self::learn`].
    pub fn unread(&self) -> Option<(Arc<Installed>, Vec<String>, HashSet<String>)> {
        let installed = self.installed().filter(|_| !self.unread.is_empty())?;
        Some((installed.clone(), self.unread.clone(), self.library.known()))
    }

    pub fn learn(&mut self, files: Vec<(String, Option<Summary>)>) {
        for (name, summary) in files {
            self.library.add(name, summary);
        }
        self.settle();
    }

    /// Finds out what each document loads from the installation.
    fn settle(&mut self) {
        self.unread.clear();
        if self.installed().is_none() {
            return;
        }
        // The catalog is part of the program, so no host has to read it.
        if self.installed().is_some_and(|installed| installed.is_catalog()) {
            let asks: BTreeSet<&String> = self.documents.iter().flat_map(|document| &document.asks).collect();
            let known = self.library.known();
            let names =
                asks.into_iter().filter(|name| !known.contains(*name)).cloned().chain([library::KERNEL.to_owned()]);
            let files = library::read(self.installed().expect("just checked"), names.collect(), &known);
            for (name, summary) in files {
                self.library.add(name, summary);
            }
        }
        let mut done: HashMap<&[String], Arc<Reach>> = HashMap::new();
        let mut unread = Vec::new();
        for document in &mut self.documents {
            let library = &self.library;
            let reach =
                done.entry(&document.asks).or_insert_with(|| Arc::new(library.reach(&document.asks, &mut unread)));
            if reach.depth >= Depth::Public {
                self.dirty.extend(&document.files);
            }
            document.reach = reach.clone();
        }
        drop(done);
        unread.sort_unstable();
        unread.dedup();
        self.unread = unread;
    }

    /// What a file can use from the installation: all of what the documents
    /// with it load.
    pub fn reaches(&self, id: FileId) -> impl Iterator<Item = &Reach> {
        self.documents(id).iter().map(|&document| &*self.documents[document as usize].reach)
    }

    /// Whether a document with this file loads a package, itself or through
    /// another one.
    pub fn loads(&self, id: FileId, package: &str) -> bool {
        let named = |ask: &String| ask.rsplit_once('.').is_some_and(|(name, _)| name == package);
        package.is_empty()
            || self.documents(id).iter().any(|&document| {
                let document = &self.documents[document as usize];
                document.asks.iter().any(named) || document.reach.has_package(package)
            })
    }

    fn is_installed(&self, from: &Path, candidates: &[PathBuf]) -> bool {
        let mut names = candidates.iter().filter_map(|path| path.file_name()?.to_str());
        self.installed().is_some_and(|installed| names.any(|name| installed.has_from(from, name)))
    }

    /// Paths that a file loads and the project does not have. The host adds
    /// those that exist and calls [`Self::join`] again.
    pub fn wanted(&self) -> impl Iterator<Item = &PathBuf> {
        self.wanted.iter()
    }

    /// Sets the files that exist without a known text, for hosts that cannot
    /// read what they are asked for.
    pub fn announce(&mut self, present: BTreeSet<PathBuf>) {
        if self.present != present {
            self.present = present;
            self.stale = true;
        }
    }

    /// Where a loaded name can be, most likely first.
    fn candidates(&self, file: &File, name: &str, kind: Kind, import: Option<(&str, bool)>) -> Vec<PathBuf> {
        let suffix = match kind {
            Kind::Input | Kind::External | Kind::Only => ".tex",
            Kind::Bib => ".bib",
            Kind::Package => ".sty",
            _ => ".cls",
        };
        let complete = Path::new(name).extension().is_some_and(|ext| {
            matches!(kind, Kind::Input | Kind::External | Kind::Only) && FileKind::of(Path::new(name)).is_some()
                || ext == &suffix[1..]
        });
        let names = if complete { vec![name.to_owned()] } else { vec![format!("{name}{suffix}"), name.to_owned()] };
        let own = file.path.parent().unwrap_or(Path::new("/"));
        let root = self.roots.iter().filter(|root| own.starts_with(root)).max_by_key(|root| root.as_os_str().len());
        let mut bases: Vec<PathBuf> = match import {
            Some((directory, _)) => vec![own.join(directory)],
            None => vec![own.to_owned()],
        };
        if let Some(root) = root {
            for base in own.ancestors().skip(1).take_while(|base| base.starts_with(root)) {
                bases.push(import.map_or_else(|| base.to_owned(), |(directory, _)| base.join(directory)));
            }
        }
        bases.iter().flat_map(|base| names.iter().map(|name| normal(&base.join(name)))).collect()
    }

    /// The folders from which TeX looks for what a file names: those of the
    /// main files. A chapter's own folder is not one of them, unless something
    /// makes it so.
    pub fn bases(&self, id: FileId) -> Vec<&Path> {
        let Some(file) = self.file(id) else {
            return Vec::new();
        };
        let own = file.scan.facts.iter().any(|fact| fact.kind == Kind::Class) || self.imported.contains(&id);
        let mut out: Vec<&Path> = self.roots_of(id).chain(own.then_some(file.path.as_path())).collect();
        if out.is_empty() {
            out.push(&file.path);
        }
        out.iter_mut().for_each(|path| *path = path.parent().unwrap_or(path));
        let mut seen = HashSet::new();
        out.retain(|path| seen.insert(*path));
        out
    }

    /// Whether a file exists that is no part of the project.
    pub(crate) fn is_there(&self, path: &Path, exists: fn(&Path) -> bool) -> bool {
        let known = || self.there.lock().unwrap_or_else(PoisonError::into_inner);
        if known().contains(path) {
            return true;
        }
        let found = exists(path);
        if found {
            known().insert(path.to_owned());
        }
        found
    }

    /// Asks again for all files that are no part of the project.
    pub fn look_again(&mut self) {
        self.there.get_mut().unwrap_or_else(PoisonError::into_inner).clear();
        let prints = |fact: &Fact| matches!(fact.kind, Kind::Graphics | Kind::Listing);
        let with: Vec<FileId> =
            self.files().filter(|(_, file)| file.scan.facts.iter().any(prints)).map(|(id, _)| id).collect();
        self.dirty.extend(with);
    }

    /// Where a file can be that TeX prints as it is, such as a picture.
    pub fn paths<'a>(&'a self, id: FileId, name: &'a str, kind: Kind) -> impl Iterator<Item = PathBuf> + 'a {
        self.paths_from(self.bases(id), id, name, kind)
    }

    pub(crate) fn paths_from<'a>(
        &'a self,
        bases: Vec<&'a Path>,
        id: FileId,
        name: &'a str,
        kind: Kind,
    ) -> impl Iterator<Item = PathBuf> + 'a {
        let picture = kind == Kind::Graphics;
        let endings: &[&str] = match kind {
            Kind::Graphics => PICTURES,
            Kind::Library => &PICTURES[..1],
            Kind::Listing => &["", ".tex", ".pdf"],
            Kind::Bib => &["", ".bib"],
            _ => &["", ".tex"],
        };
        let mut folders = vec![""];
        if picture {
            folders.extend(self.graphics_folders(id).map(|(.., folder)| folder));
        }
        bases.into_iter().flat_map(move |base| {
            let places: Vec<PathBuf> = folders.iter().map(|folder| base.join(folder)).collect();
            places
                .into_iter()
                .flat_map(move |place| endings.iter().map(move |ending| normal(&place.join(format!("{name}{ending}")))))
        })
    }

    /// The file a loading fact resolves to.
    pub fn target(&self, file: &File, index: usize) -> Result<FileId, Vec<PathBuf>> {
        let fact = &file.scan.facts[index];
        let import = (fact.level == 2 && index > 0).then(|| {
            let directory = &file.scan.facts[index - 1];
            (file.str(directory), directory.level == 1)
        });
        let candidates = self.candidates(file, &file.name(fact), fact.kind, import);
        candidates.iter().find_map(|path| self.id(path)).ok_or(candidates)
    }

    /// Collects the wrappers of all files and scans the files that use one
    /// again. A wrapper of a wrapper needs another round.
    fn rewrap(&mut self) {
        for _ in 0..4 {
            if !std::mem::take(&mut self.rewrapped) {
                return;
            }
            let mut found: Vec<Wrapper> = self
                .files()
                .flat_map(|(_, file)| &file.scan.wrappers)
                .chain(self.configs.iter().flat_map(|config| &config.wrappers))
                .cloned()
                .collect();
            found.sort_unstable();
            found.dedup();
            let mut wrappers = Wrappers::default();
            for wrapper in found {
                wrappers.entry(wrapper.macro_hash).or_default().push(wrapper);
            }
            let old = std::mem::replace(&mut self.wrappers, wrappers);
            let changed: Vec<u64> = old
                .keys()
                .chain(self.wrappers.keys())
                .filter(|key| old.get(key) != self.wrappers.get(key))
                .copied()
                .collect();
            let used = |scan: &Scan| {
                let environment =
                    |fact: &Fact| fact.kind == Kind::Begin && changed.contains(&Space::Environment.key(fact.hash));
                let mut words = scan.uses.hash.iter();
                words.any(|&word| changed.iter().any(|&key| key as u32 == word)) || scan.facts.iter().any(environment)
            };
            for id in 0..self.files.len() {
                if self.files[id].as_ref().is_some_and(|file| file.kind != FileKind::Bib && used(&file.scan)) {
                    let file = self.files[id].as_ref().expect("just seen");
                    let (path, text, open) = (file.path.clone(), file.text.clone(), file.open);
                    let scan = scan_file(&text, file.kind, &self.wrappers);
                    self.repainted |= open.is_some();
                    self.set(&path, text, scan, open);
                }
            }
        }
    }

    /// Rebuilds the documents if an edit changed how files load each other.
    pub fn join(&mut self) {
        self.rewrap();
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let count = self.files.len();
        let (mut loads, mut loaded) = (vec![Vec::new(); count], vec![false; count]);
        let mut links: Vec<(FileId, String, Option<FileId>)> = Vec::new();
        let (mut missing, mut wanted) = (BTreeSet::new(), BTreeSet::new());
        let (mut incomplete, mut foreign, mut parts) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        // A text that nobody can read hides labels, a bibliography only keys.
        let mut unread = |kind: Kind, id: FileId| match kind {
            Kind::Bib => foreign.insert(id),
            _ => incomplete.insert(id),
        };
        let mut lacking = BTreeSet::new();
        let mut written = BTreeSet::new();
        for (_, file) in self.files() {
            for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::Written) {
                written.insert(normal(&file.path.with_file_name(file.str(fact))));
            }
        }
        let mut imported = BTreeSet::new();
        for (id, file) in self.files() {
            match file.root.as_ref().map(|root| self.id(root).ok_or(root)) {
                Some(Ok(root)) if root != id => {
                    loads[root as usize].push(id);
                    loaded[id as usize] = true;
                }
                Some(Err(root)) => drop(wanted.insert(root.clone())),
                _ => {}
            }
            for (index, fact) in file.scan.facts.iter().enumerate() {
                if !matches!(fact.kind, Kind::Input | Kind::Bib | Kind::Package | Kind::Class | Kind::External) {
                    continue;
                }
                let target = self.target(file, index);
                if fact.level == 2 {
                    imported.extend(target.as_ref().ok());
                }
                if fact.kind == Kind::External {
                    let prefix =
                        if fact.level == 1 { file.str(&file.scan.facts[index - 1]).to_owned() } else { String::new() };
                    links.push((id, prefix, target.as_ref().ok().copied()));
                }
                if fact.kind == Kind::Input {
                    let paths = match &target {
                        Ok(target) => vec![self.files[*target as usize].as_ref().expect("a known file").path.clone()],
                        Err(candidates) => candidates.clone(),
                    };
                    parts.extend(paths.into_iter().filter(|path| FileKind::of(path).is_none()));
                }
                match target {
                    Ok(target) if fact.kind != Kind::External && target != id => {
                        loads[id as usize].push(target);
                        loaded[target as usize] = true;
                    }
                    Err(candidates) => {
                        // Packages load files that only exist in some setups.
                        if matches!(fact.kind, Kind::Package | Kind::Class)
                            && !self.is_installed(&file.path, &candidates)
                        {
                            lacking.insert(id);
                        }
                        let expected =
                            fact.kind != Kind::External && fact.level != 3 && file.kind == FileKind::Document;
                        if !expected || written.contains(&candidates[0]) {
                        } else if candidates.iter().any(|path| self.present.contains(path))
                            || self
                                .exists
                                .is_some_and(|exists| candidates.iter().any(|path| self.is_there(path, exists)))
                        {
                            unread(fact.kind, id);
                        } else if !file.name(fact).contains('/') && self.is_installed(&file.path, &candidates) {
                            if fact.kind == Kind::Bib {
                                unread(fact.kind, id);
                            }
                        } else {
                            missing.insert((id, load_key(file, index)));
                            let made = self.made_bibliography(file, fact.kind);
                            if let Some(made) = &made {
                                parts.insert(made.clone());
                                wanted.insert(made.clone());
                            }
                            // It has all keys that TeX knows, if it is one of
                            // BibTeX.
                            let made = made.and_then(|path| self.id(&path)).filter(|&made| {
                                let file = self.files[made as usize].as_ref().expect("a known file");
                                file.scan.facts.iter().any(|fact| fact.kind == Kind::Entry)
                            });
                            if let Some(made) = made {
                                loads[id as usize].push(made);
                                loaded[made as usize] = true;
                            } else if matches!(fact.kind, Kind::Input | Kind::Bib) {
                                unread(fact.kind, id);
                            }
                        }
                        wanted.extend(candidates);
                    }
                    _ => {}
                }
            }
        }
        let mut documents: Vec<Document> = Vec::new();
        let mut last_seen = vec![u32::MAX; count];
        for file in self.files.iter_mut().flatten() {
            file.documents.clear();
            file.externals.clear();
        }
        let mut stack = Vec::new();
        // The second round picks up files that only load each other.
        for round in 0..2 {
            for (root, &loaded) in loaded.iter().enumerate() {
                let Some(file) = &self.files[root] else {
                    continue;
                };
                if !(if round == 0 { file.own_document || !loaded } else { file.documents.is_empty() }) {
                    continue;
                }
                let number = documents.len() as u32;
                let mut document = Document::default();
                stack.push(root as FileId);
                while let Some(id) = stack.pop() {
                    if std::mem::replace(&mut last_seen[id as usize], number) == number {
                        continue;
                    }
                    let file = self.files[id as usize].as_mut().expect("loads point to files");
                    file.documents.push(number);
                    document.files.push(id);
                    document.has_class |= file.scan.facts.iter().any(|fact| fact.kind == Kind::Class);
                    document.open_labels |= file.scan.open_labels;
                    document.open_cites |= file.scan.open_cites || foreign.contains(&id);
                    document.open_terms |= file.scan.open_terms;
                    document.habits.join(file.habits);
                    document.incomplete |=
                        file.scan.open_inputs && file.kind == FileKind::Document || incomplete.contains(&id);
                    document.lacking |= lacking.contains(&id);
                    document.asks.extend(file.asks.iter().cloned());
                    stack.extend(loads[id as usize].iter().rev());
                }
                document.asks.sort_unstable();
                document.asks.dedup();
                documents.push(document);
            }
        }
        self.linking.clear();
        for (id, prefix, target) in links {
            let document = target.and_then(|target| {
                let all = &self.file(target)?.documents;
                all.iter().find(|&&document| documents[document as usize].files[0] == target).or(all.first()).copied()
            });
            self.files[id as usize].as_mut().expect("scanned above").externals.push(External { prefix, document });
            if self.linking.last() != Some(&id) {
                self.linking.push(id);
            }
        }
        self.missing = missing;
        self.parts = parts;
        self.imported = imported;
        self.wanted = wanted;
        self.documents = documents;
        self.find_printed();
        self.settle();
        self.dirty.extend((0..count as FileId).filter(|&id| self.files[id as usize].is_some()));
    }

    /// The `.bbl` next to a main file, which is all that TeX needs when none of
    /// its bibliographies is there. Papers are published that way.
    fn made_bibliography(&self, file: &File, kind: Kind) -> Option<PathBuf> {
        let mut bibs = file.scan.facts.iter().enumerate().filter(|(_, fact)| fact.kind == Kind::Bib);
        let without =
            kind == Kind::Bib && file.own_document && bibs.all(|(index, _)| self.target(file, index).is_err());
        without.then(|| file.path.with_extension("bbl"))
    }

    /// Finds the files of the project that a document prints as they are.
    fn find_printed(&mut self) {
        let mut printed = HashSet::new();
        for (id, file) in self.files() {
            for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::Listing) {
                // `\includestandalone` sets what is in the file.
                if !file.text[fact.from as usize..].starts_with("\\includestandalone") {
                    printed.extend(self.paths(id, &file.name(fact), Kind::Listing).find_map(|path| self.id(&path)));
                }
            }
        }
        for (id, file) in self.files.iter_mut().enumerate() {
            if let Some(file) = file {
                file.printed = printed.contains(&(id as FileId));
            }
        }
    }

    /// Whether a file is only there to be printed, so that it is no part of a
    /// document and nothing in it is a mistake.
    pub(crate) fn is_shown(&self, id: FileId) -> bool {
        self.file(id).is_some_and(|file| {
            let own = |fact: &Fact| fact.kind == Kind::Class;
            file.printed && self.roots_of(id).all(|root| root == file.path) && !file.scan.facts.iter().any(own)
        })
    }

    /// Whether files may load others than before.
    pub fn is_stale(&self) -> bool {
        self.stale || self.rewrapped
    }

    /// Whether an editor should ask again how its files are highlighted.
    pub fn take_repainted(&mut self) -> bool {
        std::mem::take(&mut self.repainted)
    }

    /// Whether [`Self::take_dirty`] has something to return.
    pub fn is_changed(&self) -> bool {
        self.is_stale() || !self.dirty.is_empty()
    }

    /// Files whose diagnostics may have changed since the last call.
    pub fn take_dirty(&mut self) -> BTreeSet<FileId> {
        self.join();
        std::mem::take(&mut self.dirty)
    }

    /// One of those files. What somebody is looking at comes first.
    pub fn next_dirty(&mut self) -> Option<FileId> {
        self.join();
        let open = self.open.iter().find(|id| self.dirty.contains(id)).copied();
        let id = open.or_else(|| self.dirty.first().copied())?;
        self.dirty.remove(&id);
        Some(id)
    }

    /// Whether nothing has changed the diagnostics of a file since
    /// [`Self::next_dirty`] has named it.
    pub fn is_settled(&self, id: FileId) -> bool {
        !self.is_stale() && !self.dirty.contains(&id)
    }

    /// Lets the diagnostics of a file be made again.
    pub fn touch(&mut self, id: FileId) {
        self.dirty.insert(id);
    }

    pub fn open_files(&self) -> impl Iterator<Item = FileId> {
        self.open.iter().copied()
    }

    /// Uses the address of a file as the editor writes it.
    pub fn spell(&mut self, id: FileId, uri: &str) {
        if let Some(Some(file)) = self.files.get_mut(id as usize)
            && !uri.contains(|letter: char| matches!(letter, '"' | '\\') || letter.is_control())
        {
            uri.clone_into(&mut file.uri);
        }
    }

    /// Packages, classes and other installed files of a document.
    pub fn packages(&self, document: u32) -> impl Iterator<Item = &str> {
        self.documents[document as usize].reach.files.iter().map(|file| file.file_name())
    }

    /// Names that a document loads and nobody has.
    pub fn not_found(&self, document: u32) -> Vec<String> {
        let mut out = Vec::new();
        for &id in self.document_files(document) {
            let Some(file) = self.file(id) else { continue };
            for (index, fact) in file.scan.facts.iter().enumerate() {
                if self.missing.contains(&(id, load_key(file, index))) {
                    out.push(file.name(fact).into_owned());
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Definitions of a name in file and source order.
    pub fn definitions(&self, space: Space, name: u64, from: FileId) -> impl Iterator<Item = (FileId, &Fact)> {
        let mut files: Vec<FileId> = self.defining(space, name, from).collect();
        files.sort_unstable();
        files.dedup();
        files.into_iter().flat_map(move |id| {
            let facts = self.file(id).map_or(&[][..], |file| &file.scan.facts);
            facts
                .iter()
                .filter(move |fact| fact.hash == name && Space::defined_by(fact.kind) == Some(space))
                .map(move |fact| (id, fact))
        })
    }
}

/// The document in `% !TeX root = ../main.tex`, which has to be close to the
/// start of a file.
fn named_root(path: &Path, text: &str) -> Option<PathBuf> {
    let name = text.lines().take(10).find_map(|line| {
        let (key, value) = line.trim_start().strip_prefix('%')?.split_once('=')?;
        key.trim().eq_ignore_ascii_case("!tex root").then(|| value.trim())
    })?;
    let root = normal(&path.with_file_name("").join(name));
    let root = if root.extension().is_none() { root.with_extension("tex") } else { root };
    (!name.is_empty() && root != path && FileKind::of(&root).is_some()).then_some(root)
}

/// Identifies a load within its file: the name, its kind and its directory.
pub(crate) fn load_key(file: &File, index: usize) -> u64 {
    let fact = &file.scan.facts[index];
    let directory = if fact.level == 2 && index > 0 { file.scan.facts[index - 1].hash } else { 0 };
    fact.hash ^ directory.rotate_left(7) ^ (fact.kind as u64) << 1
}

/// Removes `.` and `..` without asking the file system.
pub fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}
