//! What the TeX installation provides, read from its own file name databases.
use crate::catalog;
use crate::hash::hash;
use crate::library::{Depth, Summary};
use memchr::memchr_iter;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

/// Where to look, as an editor can set it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Search {
    pub enabled: bool,
    /// More folders like `~/texmf`.
    pub roots: Vec<PathBuf>,
    /// Ask TeX for its own folders.
    pub ask: bool,
    /// Look nowhere but in `roots`.
    pub only: bool,
    /// Folders of a window with trees of their own, which the others do not see.
    pub owners: Vec<PathBuf>,
}

impl Default for Search {
    fn default() -> Self {
        Self { enabled: true, roots: Vec::new(), ask: true, only: false, owners: Vec::new() }
    }
}

struct Entry {
    hash: u64,
    folder: u32,
    name: u32,
    length: u8,
}

/// The files that TeX and its relatives can load, by name.
#[derive(Default)]
pub struct Installed {
    folders: Vec<PathBuf>,
    names: String,
    /// Sorted by hash. Of two files with one name, TeX takes the first.
    entries: Vec<Entry>,
    /// What was read, and when it was changed before that.
    seen: Vec<(PathBuf, Option<SystemTime>)>,
    /// Nothing is here, and these are the names of what exists elsewhere.
    catalog: bool,
    owners: Vec<PathBuf>,
}

const ENDINGS: &[&str] = &[
    "tex", "ltx", "sty", "cls", "clo", "bib", "def", "cfg", "tikz", "bst", "bbx", "cbx", "lbx", "ldf", "fd", "pdf",
    "png", "jpg", "eps",
];

/// The folders with lists of files, the one of the user, and those with settings.
const QUESTIONS: [&str; 3] = ["--show-path=ls-R", "--var-value=TEXMFHOME", "--show-path=cnf"];

/// Where `kpsewhich` is, which knows the folders of TeX.
fn program() -> Option<PathBuf> {
    let paths = std::env::var_os("PATH").unwrap_or_default();
    // Programs that macOS starts from the desktop do not know the last one.
    let folders = std::env::split_paths(&paths).chain([PathBuf::from("/Library/TeX/texbin")]);
    let mut files = folders.map(|folder| folder.join(format!("kpsewhich{}", std::env::consts::EXE_SUFFIX)));
    files.find(|file| file.is_absolute() && file.is_file())
}

fn ask(program: &Path, question: &str) -> Option<String> {
    let mut command = Command::new(program);
    let output = command.arg(question).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
}

/// When the settings of TeX were changed.
fn stamps(folders: &str) -> String {
    let files = std::env::split_paths(folders).map(|folder| folder.join("texmf.cnf"));
    files.map(|file| format!(" {:?}", modified(&file))).collect()
}

/// What `kpsewhich` answers. It reads the names of all files first, which takes
/// longer than everything else here. So the answers are kept until the program,
/// the settings of TeX or the environment change.
fn answers() -> Option<[String; 3]> {
    let program = program()?;
    let mut key = format!("{program:?} {:?}", modified(&program));
    let mut variables: Vec<_> =
        std::env::vars_os().filter(|(name, _)| name == "HOME" || name.to_string_lossy().starts_with("TEXMF")).collect();
    variables.sort_unstable();
    key.push_str(&format!("{variables:?}"));
    let variable = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let cache = variable("XDG_CACHE_HOME")
        .or_else(|| variable("LOCALAPPDATA"))
        .or_else(|| Some(std::env::home_dir()?.join(".cache")));
    let kept = cache.map(|folder| folder.join("tex-ls").join(format!("tex-{:016x}", hash(key.as_bytes()))));
    let known = kept.as_ref().and_then(|file| std::fs::read_to_string(file).ok()).and_then(|text| {
        let lines: Vec<&str> = text.lines().collect();
        let [trees, home, settings, times] = lines[..] else {
            return None;
        };
        (times == stamps(settings)).then(|| [trees, home, settings].map(str::to_owned))
    });
    if known.is_some() {
        return known;
    }
    let found = std::thread::scope(|scope| {
        let asked = QUESTIONS.map(|question| scope.spawn(|| ask(&program, question)));
        asked.map(|answer| answer.join().ok().flatten().unwrap_or_default())
    });
    if let Some(file) = kept.filter(|_| !found[0].is_empty()) {
        // Two servers can start at once, so nobody may see half of it.
        let part = file.with_extension(std::process::id().to_string());
        let text = format!("{}\n{}\n", found.join("\n"), stamps(&found[2]));
        let written = file.parent().is_some_and(|folder| std::fs::create_dir_all(folder).is_ok())
            && std::fs::write(&part, text).is_ok();
        if !written || std::fs::rename(&part, &file).is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }
    Some(found)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Where TeX is when nobody may be asked.
fn usual() -> Vec<PathBuf> {
    let years = if cfg!(windows) { "C:/texlive" } else { "/usr/local/texlive" };
    let years = std::fs::read_dir(years).into_iter().flatten().flatten();
    let mut years: Vec<PathBuf> = years.map(|year| year.path().join("texmf-dist")).collect();
    years.sort_unstable();
    let fixed = ["/usr/share/texmf-dist", "/usr/share/texlive/texmf-dist", "/Library/TeX/Root/texmf-dist"];
    fixed.iter().map(PathBuf::from).chain(years.pop()).collect()
}

impl Installed {
    /// `None` without a TeX installation: then nothing is known to be absent.
    pub fn find(search: &Search) -> Option<Self> {
        if !search.enabled {
            return None;
        }
        let mut out = Self { owners: search.owners.clone(), ..Self::default() };
        let mut home = None;
        if search.ask {
            let [trees, own, _] = answers()?;
            home = Some(own);
            for tree in std::env::split_paths(&trees) {
                let tree = tree.to_string_lossy();
                out.tree(Path::new(tree.trim_start_matches("!!")));
            }
            if out.entries.is_empty() {
                return None;
            }
        }
        if !search.ask && !search.only && search.roots.is_empty() {
            for tree in usual() {
                out.tree(&tree);
            }
        }
        let homes = home.iter().flat_map(std::env::split_paths);
        for root in search.roots.iter().cloned().chain(homes) {
            out.walk(&root, 0);
        }
        let inputs = std::env::var_os("TEXINPUTS").filter(|_| !search.only).unwrap_or_default();
        for path in std::env::split_paths(&inputs) {
            let path = path.to_string_lossy();
            let folder = Path::new(path.trim_end_matches('/'));
            if folder.is_absolute() {
                let depth = if path.ends_with("//") { 0 } else { usize::MAX };
                out.walk(folder, depth);
            }
        }
        out.entries.sort_by_key(|entry| entry.hash);
        if out.owners.is_empty() {
            out.entries.dedup_by_key(|entry| entry.hash);
        }
        out.entries.shrink_to_fit();
        (!out.entries.is_empty()).then_some(out)
    }

    /// What TeX Live has, for computers without it.
    pub fn catalog() -> &'static Arc<Self> {
        static CATALOG: OnceLock<Arc<Installed>> = OnceLock::new();
        let make = || {
            let mut out = Self { catalog: true, ..Self::default() };
            catalog::names().for_each(|name| out.add(0, &name));
            out.entries.sort_by_key(|entry| entry.hash);
            Arc::new(out)
        };
        CATALOG.get_or_init(make)
    }

    pub fn is_catalog(&self) -> bool {
        self.catalog
    }

    /// What is in a file, from the catalog if it is not here.
    pub fn read(&self, name: &str) -> Option<Summary> {
        let here = self.path(name).and_then(|path| Summary::read(&path));
        let listed = || catalog::summary(name);
        let named = || (self.catalog && self.has(name)).then(|| Summary::empty(Path::new(name), Depth::Exists));
        here.or_else(listed).or_else(named)
    }

    /// Whether something was installed or removed since the search.
    pub fn is_old(&self) -> bool {
        self.seen.iter().any(|(path, time)| modified(path) != *time)
    }

    fn tree(&mut self, tree: &Path) {
        let list = tree.join("ls-R");
        self.seen.push((list.clone(), modified(&list)));
        if let Ok(list) = std::fs::read(list) {
            self.list(tree, &list);
        }
    }

    /// `depth` is where the folder is; behind the limit, it has no inner ones.
    fn walk(&mut self, folder: &Path, depth: usize) {
        self.seen.push((folder.to_owned(), modified(folder)));
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        self.folders.push(folder.to_owned());
        let number = self.folders.len() - 1;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) else {
                continue;
            };
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if depth < 12 {
                    self.walk(&entry.path(), depth + 1);
                }
            } else {
                self.add(number, name);
            }
        }
    }

    fn add(&mut self, folder: usize, name: &str) {
        let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
        if name.len() < 256 && ENDINGS.contains(&ending) {
            self.entries.push(Entry {
                hash: hash(name.as_bytes()),
                folder: folder as u32,
                name: self.names.len() as u32,
                length: name.len() as u8,
            });
            self.names.push_str(name);
        }
    }

    /// Reads a file made by `mktexlsr`: folders with the names in them.
    fn list(&mut self, tree: &Path, list: &[u8]) {
        let mut start = 0;
        let mut folder = None;
        let mut path: &str = "";
        for end in memchr_iter(b'\n', list) {
            let line = &list[start..end];
            start = end + 1;
            if let [b'.', b'/', name @ .., b':'] = line {
                // Everything else is documentation, fonts and sources.
                let loaded = name.starts_with(b"tex/") || name.starts_with(b"bibtex/");
                path = std::str::from_utf8(name).unwrap_or_default();
                folder = None;
                if !loaded {
                    path = "";
                }
            } else if !path.is_empty()
                && memchr::memrchr(b'.', line).is_some_and(|dot| line.len() - dot <= 5)
                && let Ok(name) = std::str::from_utf8(line)
            {
                let number = *folder.get_or_insert_with(|| {
                    self.folders.push(tree.join(path));
                    self.folders.len() - 1
                });
                self.add(number, name);
            }
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.entry(name).is_some()
    }

    fn entry(&self, name: &str) -> Option<&Entry> {
        let hash = hash(name.as_bytes());
        let index = self.entries.partition_point(|entry| entry.hash < hash);
        self.entries.get(index).filter(|entry| entry.hash == hash)
    }

    pub fn path(&self, name: &str) -> Option<PathBuf> {
        let entry = self.entry(name).filter(|_| !self.catalog)?;
        Some(self.folders[entry.folder as usize].join(name))
    }

    /// The same as a file of the project sees it.
    pub fn path_from(&self, from: &Path, name: &str) -> Option<PathBuf> {
        if self.owners.is_empty() {
            return self.path(name);
        }
        let hash = hash(name.as_bytes());
        let index = self.entries.partition_point(|entry| entry.hash < hash);
        let entries = self.entries[index..].iter().take_while(|entry| entry.hash == hash);
        let mut paths = entries.map(|entry| self.folders[entry.folder as usize].join(name));
        paths.find(|path| self.owners.iter().all(|owner| from.starts_with(owner) || !path.starts_with(owner)))
    }

    pub fn has_from(&self, from: &Path, name: &str) -> bool {
        self.has(name) && (self.owners.is_empty() || self.path_from(from, name).is_some())
    }

    /// Everything in the folder of a file.
    pub fn beside(&self, name: &str) -> Vec<String> {
        let Some(folder) = self.entry(name).map(|entry| entry.folder) else {
            return Vec::new();
        };
        let near = self.entries.iter().filter(|entry| entry.folder == folder);
        near.map(|entry| self.name(entry).to_owned()).collect()
    }

    fn name(&self, entry: &Entry) -> &str {
        &self.names[entry.name as usize..][..usize::from(entry.length)]
    }

    /// Names with an ending such as `.sty`, without it, in no order.
    pub fn names<'a>(&'a self, ending: &'a str) -> impl Iterator<Item = &'a str> {
        self.entries.iter().filter_map(move |entry| self.name(entry).strip_suffix(ending))
    }
}
