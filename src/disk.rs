//! The native host: finding, reading and re-reading files. Nothing here runs
//! while the server is idle.
use crate::build;
use crate::config::{Config, FILE_NAME};
use crate::exclude::Patterns;
use crate::installed::Search;
use crate::project::{FileId, FileKind, Project, normal, scan_file};
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

const SKIPPED: &[&str] = &["node_modules", "target", "__pycache__"];

/// What a folder is searched for. Files with more general endings, such as
/// `.cfg`, are read when a document names them.
const SOURCES: &[&str] = &["tex", "ltx", "sty", "cls", "bib", "tikz", "dtx"];

/// A folder that takes longer to search is not a project. What was found by
/// then stays, and files that known files load are still added. Who asks for
/// all of a folder gets it, however long it takes.
const LONGEST_SEARCH: Duration = Duration::from_secs(2);

fn is_source(path: &Path) -> bool {
    path.extension().is_some_and(|end| SOURCES.iter().any(|source| end.eq_ignore_ascii_case(source)))
}

/// Where settings come from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Settings {
    /// `tex-ls.toml` next to or above the files, or that of the user.
    #[default]
    Search,
    Off,
    File(PathBuf),
}

#[derive(Default)]
pub struct Disk {
    pub settings: Settings,
    pub search: Search,
    /// Searches folders to the end.
    pub thorough: bool,
    /// Patterns for files to leave out, besides those of the settings.
    pub exclude: Vec<String>,
    /// What the settings leave out, by root. Those below it add to that.
    patterns: Vec<(PathBuf, Patterns)>,
    seen: HashMap<PathBuf, Option<SystemTime>>,
    /// Files of the project that could not be read, and why.
    pub unreadable: BTreeMap<PathBuf, String>,
    checked: Option<Instant>,
    /// Roots that hold more than a project, such as a home directory.
    broad: Vec<PathBuf>,
    /// The log that was read for a main file, and when it was written.
    built: HashMap<PathBuf, Logs>,
    /// There may be a new one.
    pub builds_due: bool,
    /// When the installation was looked at.
    asked: Option<Instant>,
    looked: Option<Instant>,
}

/// What a run of TeX left behind.
#[derive(Clone, PartialEq, Eq)]
struct Logs {
    log: PathBuf,
    time: SystemTime,
    /// When BibTeX or Biber wrote theirs.
    cited: Option<SystemTime>,
    /// texe has written down what the log says.
    is_told: bool,
}

/// What a search found.
#[derive(Default)]
struct Found {
    files: Vec<PathBuf>,
    folders: Vec<PathBuf>,
    configs: Vec<Config>,
}

/// How the project asks for files that are no part of it. With `TEXINPUTS`,
/// they can be anywhere.
pub fn exists() -> Option<fn(&Path) -> bool> {
    std::env::var_os("TEXINPUTS").is_none_or(|paths| paths.is_empty()).then_some(|path: &Path| path.is_file())
}

/// A path in an environment variable, unless that is empty.
pub(crate) fn variable(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

pub(crate) fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

pub(crate) fn read(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    // Offsets are 32 bits wide, and Latin-1 sources still need navigation.
    if bytes.len() >= u32::MAX as usize {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => error.into_bytes().iter().map(|&byte| byte as char).collect(),
    })
}

fn read_config(path: &Path, folder: &Path) -> Option<Config> {
    let mut config = Config::parse(&read(path).ok()?, folder.to_owned());
    config.source = path.to_owned();
    if let Some(root) = config.build.root.as_ref().filter(|root| !folder.join(root).is_file()) {
        config.mistakes.push((config.build.root_place.clone(), format!("there is no file `{root}`")));
    }
    Some(config)
}

/// The folder of the project that a folder belongs to: the closest one at or
/// above it with settings or with a main file that loads something from it, but
/// no more than the repository.
pub fn project_root(folder: &Path) -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    let shared = std::env::temp_dir();
    let mut places: Vec<&Path> = Vec::new();
    let mut bounded = false;
    for place in folder.ancestors() {
        if place != folder && (home.starts_with(place) || place == shared) {
            break;
        }
        places.push(place);
        bounded = place.join(".git").exists();
        if bounded {
            break;
        }
    }
    if let Some(own) = places.iter().find(|place| place.join(FILE_NAME).is_file()) {
        return own.to_path_buf();
    }
    // Without a repository, the closest folders are all that is likely.
    places.truncate(if bounded { usize::MAX } else { 3 });
    places.into_iter().find(|place| has_document(place, folder)).unwrap_or(folder).to_owned()
}

/// Whether a folder has a main file, and names the folder `inner` if that is
/// another one. A chapter that TeX can also set alone is no main file.
fn has_document(folder: &Path, inner: &Path) -> bool {
    let is_main = |text: &String| {
        text.lines().map(str::trim_start).any(|line| {
            let class = line.starts_with("\\documentclass") || line.starts_with("\\documentstyle");
            class && !line.contains("{subfiles}") && !line.contains("{standalone}")
        })
    };
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let files = entries
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && matches!(FileKind::of(path), Some(FileKind::Document | FileKind::Package)));
    let texts: Vec<String> = files.filter_map(|path| read(&path).ok()).collect();
    let step = inner.strip_prefix(folder).ok().and_then(|path| path.components().next());
    let named = step.is_none_or(|step| {
        let name = step.as_os_str().to_string_lossy();
        let (path, whole) = (format!("{name}/"), format!("{{{name}}}"));
        texts.iter().any(|text| text.contains(&path) || text.contains(&whole))
    });
    named && texts.iter().any(is_main)
}

/// The settings of a user for projects without their own.
fn personal() -> Option<PathBuf> {
    let folders = [
        variable("XDG_CONFIG_HOME"),
        std::env::home_dir().map(|home| home.join(".config")),
        variable("APPDATA"),
        std::env::home_dir().map(|home| home.join("Library/Application Support")),
    ];
    let files = folders.into_iter().flatten().map(|folder| folder.join("tex-ls/config.toml"));
    variable("TEX_LS_CONFIG").or_else(|| files.into_iter().find(|file| file.is_file()))
}

/// Hidden files, and folders that hold no sources.
fn is_skipped(name: &OsStr, is_folder: bool) -> bool {
    name.as_encoded_bytes().starts_with(b".") || is_folder && SKIPPED.iter().any(|skipped| name == *skipped)
}

fn walk(folder: &Path, patterns: Patterns, settings: &Settings, thorough: bool) -> Found {
    let mut out = Found::default();
    let mut pending = vec![(folder.to_owned(), patterns)];
    let begun = Instant::now();
    while let Some((folder, mut patterns)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        let entries: Vec<_> = entries.flatten().map(|entry| (entry.file_name(), entry)).collect();
        // Both change what belongs to the project below this folder.
        if entries.iter().any(|(name, _)| name == ".gitignore") {
            patterns.read(&folder);
        }
        if *settings == Settings::Search && entries.iter().any(|(name, _)| name == FILE_NAME) {
            let config = read_config(&folder.join(FILE_NAME), &folder);
            patterns.add(&folder, config.iter().flat_map(|config| &config.exclude).map(String::as_str));
            out.configs.extend(config);
        }
        for (name, entry) in entries {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if is_skipped(&name, kind.is_dir()) {
                continue;
            }
            if kind.is_dir() {
                let path = entry.path();
                if !patterns.hides(&path, true) {
                    pending.push((path, patterns.clone()));
                }
            } else if is_source(Path::new(&name)) {
                let path = entry.path();
                if !patterns.hides(&path, false) {
                    out.files.push(path);
                }
            }
        }
        out.folders.push(folder);
        if !thorough && begun.elapsed() > LONGEST_SEARCH {
            break;
        }
    }
    out.files.sort_unstable();
    out
}

/// The main files of all documents that are open.
fn roots(project: &Project) -> HashSet<PathBuf> {
    let files = project.open_files().filter(|&id| project.file(id).is_some_and(|file| file.kind != FileKind::Package));
    files
        .flat_map(|id| project.roots_of(id))
        .filter(|root| matches!(FileKind::of(root), Some(FileKind::Document | FileKind::Source)))
        .map(Path::to_owned)
        .collect()
}

/// The newest file that TeX has made for a main file. Every tool has its own
/// folder for them.
fn newest(project: &Project, root: &Path, ending: &str) -> Option<(PathBuf, SystemTime)> {
    let build = &project.config(root).build;
    let folder = root.parent().unwrap_or(root);
    let stem = root.file_stem().unwrap_or_default().to_string_lossy();
    let name = build.job_name.as_deref().unwrap_or(&stem);
    let own = if ending == "pdf" { build.pdf_dir.as_ref().or(build.aux_dir.as_ref()) } else { build.aux_dir.as_ref() };
    let places = match own {
        Some(own) => vec![own.as_str()],
        None => vec!["", ".shipout", ".texe/build/output", "build", "out", "_build"],
    };
    let files = places.iter().map(|place| normal(&folder.join(place).join(format!("{name}.{ending}"))));
    files.filter_map(|path| modified(&path).map(|time| (path, time))).max_by_key(|(_, time)| *time)
}

/// What TeX and BibTeX wrote about a main file, and when.
fn logs(project: &Project, root: &Path) -> Option<Logs> {
    let log = newest(project, root, "log");
    let told = newest(project, root, "diagnostics.json");
    // Something else has run TeX if the log is newer.
    let told = told.filter(|(_, told)| log.as_ref().is_none_or(|(_, time)| time <= told));
    let is_told = told.is_some();
    let (log, time) = told.map(|(path, time)| (path.with_extension("").with_extension("log"), time)).or(log)?;
    let cited = modified(&log.with_extension("blg"));
    Some(Logs { log, time, cited, is_told })
}

/// Where the PDF of a main file is, or would be.
pub fn pdf(project: &Project, root: &Path) -> PathBuf {
    let build = &project.config(root).build;
    let folder = root.parent().unwrap_or(root).join(build.pdf_dir.as_deref().unwrap_or_default());
    if let Some(name) = &build.pdf_filename {
        let ending = if name.contains('.') { "" } else { ".pdf" };
        return normal(&folder.join(format!("{name}{ending}")));
    }
    let usual = || {
        let stem = root.file_stem().unwrap_or_default().to_string_lossy();
        normal(&folder.join(format!("{}.pdf", build.job_name.as_deref().unwrap_or(&stem))))
    };
    newest(project, root, "pdf").map_or_else(usual, |(path, _)| path)
}

/// The file that this path leads to as well, on disks where `Intro.tex` and
/// `intro.tex` are one file.
fn twin(project: &Project, path: &Path) -> Option<FileId> {
    let small = |path: &Path| path.to_string_lossy().to_lowercase();
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    let wanted = small(path);
    let mut files = project.files().filter(|(_, file)| small(&file.path) == wanted);
    files.find(|(_, file)| real(path).is_some_and(|path| real(&file.path) == Some(path))).map(|(id, _)| id)
}

impl Disk {
    pub fn new(settings: Settings, search: Search) -> Self {
        Self { settings, search, ..Self::default() }
    }

    /// Reads and scans files on all cores, then joins them in path order.
    fn add(&mut self, project: &mut Project, paths: &[PathBuf]) {
        let next = AtomicUsize::new(0);
        let shared = &*project;
        let wrappers = shared.wrappers();
        let work = || {
            let mut done = Vec::new();
            while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                let time = modified(path);
                let Some(kind) = shared.kind(path) else { continue };
                let text = read(path).map(|text| {
                    let scan = scan_file(&text, kind, wrappers);
                    (text, scan)
                });
                done.push((path, time, text));
            }
            done
        };
        // Finding out how many cores there are reads a dozen files.
        let cores = if paths.len() < 32 { 1 } else { std::thread::available_parallelism().map_or(1, usize::from) };
        let helpers = cores.min(paths.len() / 16).saturating_sub(1);
        let mut done = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..helpers).map(|_| scope.spawn(work)).collect();
            let mut done = work();
            for thread in threads {
                done.extend(thread.join().expect("scanning does not panic"));
            }
            done
        });
        done.sort_unstable_by_key(|(path, ..)| *path);
        for (path, time, text) in done {
            self.seen.insert(path.clone(), time);
            match text {
                Ok((text, scan)) => {
                    self.unreadable.remove(path);
                    project.set(path, text, scan, None);
                }
                Err(error) => {
                    self.unreadable.insert(path.clone(), error.to_string());
                }
            }
        }
    }

    /// Settings and patterns that hold for a folder because of those above it.
    fn above(&mut self, project: &mut Project, folder: &Path) -> Patterns {
        let mut patterns = self.settled(project, folder);
        patterns.add(folder, self.exclude.iter().map(String::as_str));
        patterns
    }

    fn settled(&mut self, project: &mut Project, folder: &Path) -> Patterns {
        let mut patterns = Patterns::default();
        let mut above: Vec<&Path> = Vec::new();
        // Without a repository, nothing says where a project starts.
        let mut repository = None;
        for folder in folder.ancestors() {
            above.push(folder);
            if folder.join(".git").exists() {
                repository = Some(folder);
                break;
            }
        }
        if let Some(top) = repository {
            if let Ok(text) = std::fs::read_to_string(top.join(".git/info/exclude")) {
                patterns.add(top, text.lines());
            }
            above[1..].iter().rev().for_each(|folder| patterns.read(folder));
        }
        let everywhere = folder.ancestors().last().unwrap_or(folder);
        let (config, base) = match &self.settings {
            Settings::Off => return patterns,
            Settings::File(file) => (read_config(file, everywhere), folder),
            Settings::Search => {
                let own = above.iter().find(|folder| folder.join(FILE_NAME).is_file());
                match own {
                    Some(own) => (read_config(&own.join(FILE_NAME), own), *own),
                    None => (personal().and_then(|file| read_config(&file, everywhere)), folder),
                }
            }
        };
        if let Some(config) = config {
            patterns.add(base, config.exclude.iter().map(String::as_str));
            self.adopt(project, config);
        }
        patterns
    }

    fn adopt(&mut self, project: &mut Project, config: Config) {
        self.seen.insert(config.source.clone(), modified(&config.source));
        let folder = config.folder.clone();
        project.configure(&folder, Some(config));
    }

    /// Takes over what a search found, and returns the files that are new.
    fn found(&mut self, project: &mut Project, found: Found) -> Vec<PathBuf> {
        for folder in found.folders {
            let time = modified(&folder);
            self.seen.insert(folder, time);
        }
        for config in found.configs {
            self.adopt(project, config);
        }
        let mut files = found.files;
        files.retain(|path| project.id(path).is_none());
        files
    }

    fn load_root(&mut self, project: &mut Project, root: PathBuf) {
        let folder = if root.is_file() { root.parent().unwrap_or(&root) } else { &root };
        let patterns = self.above(project, folder);
        let mut files = Vec::new();
        if root.is_file() {
            files.push(root);
        } else if std::env::home_dir().is_some_and(|home| home.starts_with(&root)) {
            self.broad.push(root);
        } else {
            self.patterns.push((root.clone(), patterns.clone()));
            files = self.found(project, walk(&root, patterns, &self.settings, self.thorough));
        }
        self.add(project, &files);
    }

    pub fn load(&mut self, project: &mut Project) {
        for root in project.roots.clone() {
            self.load_root(project, root);
        }
        self.follow(project);
        self.checked = Some(Instant::now());
    }

    /// Searches again after a change of the settings or of a `.gitignore`.
    fn reload_all(&mut self, project: &mut Project) {
        let folders: Vec<PathBuf> = project.configs().iter().map(|config| config.folder.clone()).collect();
        folders.iter().for_each(|folder| project.configure(folder, None));
        let mut kept: HashSet<PathBuf> = HashSet::new();
        self.patterns.clear();
        for root in project.roots.clone() {
            if root.is_dir() && !self.broad.contains(&root) {
                let patterns = self.above(project, &root);
                self.patterns.push((root.clone(), patterns.clone()));
                let found = walk(&root, patterns, &self.settings, self.thorough);
                kept.extend(found.files.iter().cloned());
                let files = self.found(project, found);
                self.add(project, &files);
            }
        }
        // Broad folders and files outside of all folders have settings as well.
        let open = project.open_files().filter_map(|id| project.file(id)).map(|file| &file.path);
        let others =
            open.chain(&project.roots).filter(|path| !self.patterns.iter().any(|(root, _)| path.starts_with(root)));
        for path in others.cloned().collect::<Vec<_>>() {
            self.above(project, &path);
        }
        let gone: Vec<PathBuf> = project
            .files()
            .filter(|(_, file)| file.open.is_none() && !kept.contains(&file.path))
            .filter(|(_, file)| project.roots.iter().any(|root| file.path.starts_with(root) && *root != file.path))
            .map(|(_, file)| file.path.clone())
            .collect();
        gone.iter().for_each(|path| project.remove(path));
        // Some of them are loaded by a document and come back here.
        self.follow(project);
    }

    /// Called when an editor opens a file. One outside of every project brings
    /// the files next to it and next to its folder, where its main file is.
    pub fn open(&mut self, project: &mut Project, path: &Path) {
        let inside = |root: &PathBuf| path.starts_with(root) && !self.broad.contains(root);
        if project.id(path).is_some() || project.roots.iter().any(inside) {
            return;
        }
        if let Some(folder) = path.parent() {
            self.above(project, folder);
        }
        for folder in path.ancestors().skip(1).take(2) {
            let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
            let mut files: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
            files.retain(|file| is_source(file) && file.is_file() && project.id(file).is_none());
            files.sort_unstable();
            self.add(project, &files);
        }
    }

    /// Follows the folders of an editor's window.
    pub fn change_folders(&mut self, project: &mut Project, added: Vec<PathBuf>, removed: Vec<PathBuf>) {
        project.roots.retain(|root| !removed.contains(root));
        self.patterns.retain(|(root, _)| !removed.contains(root));
        let gone = |path: &Path, project: &Project| {
            removed.iter().any(|root| path.starts_with(root))
                && !project.roots.iter().any(|root| path.starts_with(root))
        };
        let files = project.files().filter(|(_, file)| file.open.is_none() && gone(&file.path, project));
        let files: Vec<PathBuf> = files.map(|(_, file)| file.path.clone()).collect();
        files.iter().for_each(|path| project.remove(path));
        for root in added {
            if !project.roots.contains(&root) {
                project.roots.push(root.clone());
                self.load_root(project, root);
            }
        }
        self.follow(project);
    }

    /// Asks at most once per second whether TeX has run, because it writes to
    /// folders that editors do not watch.
    pub fn look_for_builds(&mut self, project: &Project) {
        if self.looked.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.looked = Some(Instant::now());
        let changed = |root: &PathBuf| logs(project, root).as_ref() != self.built.get(root);
        self.builds_due |= roots(project).iter().any(changed);
    }

    /// Asks at most every five seconds whether a package was installed.
    pub fn has_new_packages(&mut self, project: &Project) -> bool {
        if self.asked.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) {
            return false;
        }
        self.asked = Some(Instant::now());
        project.installed().is_some_and(|installed| installed.is_old())
    }

    /// Reads the results of TeX for the documents that are open. Returns
    /// whether there were new ones.
    pub fn read_builds(&mut self, project: &mut Project) -> bool {
        let mut new = false;
        for root in roots(project) {
            let found = logs(project, &root);
            if found.as_ref() == self.built.get(&root) {
                continue;
            }
            new = true;
            let Some(logs) = found else {
                self.built.remove(&root);
                project.built(&root, None);
                continue;
            };
            let is_wanted = |path: &Path| logs.is_told || path.extension().is_none_or(|end| end != "json");
            let mut made = build::read(&logs.log, &root, |path| read(path).ok().filter(|_| is_wanted(path)));
            // What was changed since then has other lines.
            let mut same: HashMap<PathBuf, bool> = HashMap::new();
            let is_same = |path: &Path, time: SystemTime| {
                let shown = project.id(path).and_then(|id| project.file(id)).filter(|file| file.open.is_some());
                modified(path).is_some_and(|changed| changed <= time)
                    && shown.is_none_or(|file| read(&file.path).is_ok_and(|text| text == file.text))
            };
            let files = project.id(&root).map_or(Vec::new(), |id| project.siblings(id));
            let files: Vec<_> = files.into_iter().filter_map(|id| project.file(id)).collect();
            made.is_old = !made.messages.is_empty() && !files.iter().all(|file| is_same(&file.path, logs.time));
            // Some messages name an entry, which can be in any bibliography.
            let entries = OnceCell::new();
            made.retain(|path, is_cited| {
                let time = logs.cited.filter(|_| is_cited).unwrap_or(logs.time);
                if path.as_os_str().is_empty() {
                    let mut files = files.iter().filter(|file| file.kind == FileKind::Bib);
                    return *entries.get_or_init(|| files.all(|file| is_same(&file.path, time)));
                }
                *same.entry(path.to_owned()).or_insert_with(|| is_same(path, time))
            });
            project.built(&root, Some(made));
            self.built.insert(root, logs);
        }
        new
    }

    /// Reads the installed packages that the documents load.
    pub fn learn(project: &mut Project) {
        while let Some((installed, names, known)) = project.unread() {
            project.learn(crate::library::read(&installed, names, &known));
        }
    }

    /// Adds files that someone names, whatever the patterns say.
    pub fn take(&mut self, project: &mut Project, paths: &[PathBuf]) {
        let new: Vec<PathBuf> =
            paths.iter().filter(|path| path.is_file() && project.id(path).is_none()).cloned().collect();
        self.add(project, &new);
        self.follow(project);
        paths.iter().for_each(|path| project.receive(path, false));
    }

    /// Whether the settings leave a file out. Files outside of all roots are
    /// there because someone wanted them.
    fn hides(&self, project: &Project, path: &Path) -> bool {
        let mut roots = self.patterns.iter().filter(|(root, _)| path.starts_with(root)).peekable();
        roots.peek().is_some()
            && roots.all(|(root, patterns)| {
                let mut patterns = patterns.clone();
                let mut place = root.clone();
                path.strip_prefix(root).into_iter().flatten().any(|name| {
                    patterns.read(&place);
                    let configs = project.configs().iter().filter(|config| config.folder == place);
                    configs.for_each(|config| patterns.add(&place, config.exclude.iter().map(String::as_str)));
                    place.push(name);
                    let is_folder = place != path;
                    is_skipped(name, is_folder) || patterns.hides(&place, is_folder)
                })
            })
    }

    /// Adds files that loaded files name, inside or outside the roots.
    pub fn follow(&mut self, project: &mut Project) {
        loop {
            project.join();
            let mut found: Vec<PathBuf> =
                project.wanted().filter(|path| project.kind(path).is_some() && path.is_file()).cloned().collect();
            let before = project.files().count();
            found.retain(|path| match twin(project, path) {
                Some(id) => {
                    project.alias(path.clone(), id);
                    false
                }
                None => true,
            });
            self.add(project, &found);
            for path in &found {
                // What has another ending was made by a program.
                project.receive(path, FileKind::of(path).is_none() || self.hides(project, path));
            }
            if project.files().count() == before {
                project.join();
                return;
            }
        }
    }

    pub fn reload(&mut self, project: &mut Project, path: &Path) {
        let path = normal(path);
        let name = path.file_name().unwrap_or_default();
        if name == FILE_NAME || name == ".gitignore" || project.configs().iter().any(|config| config.source == path) {
            return self.reload_all(project);
        }
        if project.id(&path).and_then(|id| project.file(id)).is_some_and(|file| file.open.is_some()) {
            return;
        }
        let known = project.id(&path).is_some() || is_source(&path) && !self.hides(project, &path);
        if known && project.kind(&path).is_some() && path.is_file() {
            self.add(project, &[path]);
        } else {
            self.seen.remove(&path);
            project.remove(&path);
        }
    }

    /// Finds outside changes when a client does not report them. A request pays
    /// for this at most once per second, and an idle server never does.
    pub fn refresh(&mut self, project: &mut Project) {
        if self.checked.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let changed: Vec<PathBuf> =
            self.seen.iter().filter(|(path, time)| modified(path) != **time).map(|(path, _)| path.clone()).collect();
        for path in changed {
            if project.kind(&path).is_some() || path.extension().is_some_and(|end| end == "toml") {
                self.seen.remove(&path);
                self.reload(project, &path);
                continue;
            }
            self.seen.remove(&path);
            let patterns = self.above(project, &path);
            let found = walk(&path, patterns, &self.settings, self.thorough);
            let mut files = self.found(project, found);
            files.retain(|file| !self.hides(project, file));
            self.add(project, &files);
        }
        self.follow(project);
        self.checked = Some(Instant::now());
    }
}
