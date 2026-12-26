//! What the packages of a project define. Their files are read once and only a
//! summary is kept: public names, options, what else they load, and the hashes
//! of all words. A command whose word occurs in none of them is certainly
//! unknown, however strange the ways are in which packages define commands.
use crate::commands::{Role, table};
use crate::hash::{Identity, ShortSet, hash};
use crate::installed::Installed;
use crate::known::known;
use crate::project::{FileKind, scan_file};
use crate::scan::{Kind, MADE, Scan, Wrappers};
use crate::text::line_starts;
use memchr::memmem;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::BuildHasherDefault;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Files behind the names in commands such as `\usetikzlibrary{calc}`, in the
/// order of the numbers in [`Role::Library`].
pub const NAMED: [&[(&str, &str)]; 10] = [
    &[("tikzlibrary", ".code.tex"), ("pgflibrary", ".code.tex")],
    &[("pgflibrary", ".code.tex"), ("pgfmodule", ".code.tex")],
    &[("tikzlibrarypgfplots.", ".code.tex"), ("pgflibrarypgfplots.", ".code.tex")],
    &[("tcb", ".code.tex")],
    &[("beamertheme", ".sty")],
    &[("beamercolortheme", ".sty")],
    &[("beamerfonttheme", ".sty")],
    &[("beamerinnertheme", ".sty")],
    &[("beameroutertheme", ".sty")],
    &[("", ".bst")],
];
/// Styles are for BibTeX, and TeX never reads them.
const STYLE: u8 = 9;

const BOXES: &str = "skins breakable theorems listings minted xparse hooks fitting external magazine vignette poster raster documentation";

/// What `\newcount` and its relatives make.
const REGISTERS: &[&str] =
    &["count", "dimen", "skip", "muskip", "toks", "box", "read", "write", "insert", "length", "savebox", "robustcmd"];

/// The start of everything: the format itself.
pub const KERNEL: &str = "latex.ltx";
/// The other half of the format.
pub const PROGRAMMING: &str = "expl3-code.tex";
/// What `\DocumentMetadata` loads.
const METADATA: &str = "documentmetadata-support.ltx";

/// Files that are read when the format is made. They can load packages for a
/// document, but do so only when it asks for them.
fn is_format(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    name.ends_with(".ltx") && name != METADATA
        || matches!(name, PROGRAMMING | "hyphen.cfg" | "luababel.def" | "xebabel.def" | "tuenc.def")
}

/// Old files are in Latin-1.
pub(crate) fn read_text(path: &Path) -> Option<String> {
    let latin = |bytes: Vec<u8>| bytes.iter().map(|&byte| byte as char).collect();
    Some(String::from_utf8(std::fs::read(path).ok()?).unwrap_or_else(|error| latin(error.into_bytes())))
}

type Part = (u32, u32);

pub struct Definition {
    name: Part,
    signature: Part,
    pub line: u32,
    pub environment: bool,
}

/// How much is known about files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Depth {
    #[default]
    Exists,
    /// What they define for their users.
    Public,
    /// All words in them.
    Words,
}

/// What a file loads by names that are made while TeX runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Dynamic {
    package: bool,
    class: bool,
    /// Drivers and settings, by `\input`.
    other: bool,
}

impl Dynamic {
    fn fits(self, name: &str) -> bool {
        match name.rsplit('.').next() {
            Some("sty") => self.package,
            Some("cls") => self.class,
            _ => self.other,
        }
    }
}

/// One installed file.
pub struct Summary {
    pub depth: Depth,
    pub path: PathBuf,
    strings: String,
    pub definitions: Vec<Definition>,
    options: Vec<Part>,
    /// Sorted.
    words: Vec<u32>,
    /// Those that are names in packages we know, and stand alone. In
    /// `\cref@label`, `cref` is only a part of a name.
    whole: Vec<u32>,
    /// Those that the file defines.
    defined: Vec<u32>,
    /// File names of what this one can load.
    loads: Vec<String>,
    /// It loads files whose names are made while TeX runs.
    dynamic: Dynamic,
    /// Files next to a dynamic one, as it may load any of them.
    beside: Vec<String>,
}

impl Summary {
    fn part(&self, part: Part) -> &str {
        &self.strings[part.0 as usize..part.1 as usize]
    }

    pub fn name(&self, item: &Definition) -> &str {
        self.part(item.name)
    }

    pub fn signature(&self, item: &Definition) -> &str {
        self.part(item.signature)
    }

    pub fn options(&self) -> impl Iterator<Item = &str> {
        self.options.iter().map(|&part| self.part(part))
    }

    pub fn file_name(&self) -> &str {
        self.path.file_name().and_then(|name| name.to_str()).unwrap_or_default()
    }

    pub fn read(path: &Path) -> Option<Self> {
        Some(Self::of(path, &read_text(path)?))
    }

    pub fn empty(path: &Path, depth: Depth) -> Self {
        Self {
            depth,
            path: path.to_owned(),
            strings: String::new(),
            definitions: Vec::new(),
            options: Vec::new(),
            words: Vec::new(),
            whole: Vec::new(),
            defined: Vec::new(),
            loads: Vec::new(),
            dynamic: Dynamic::default(),
            beside: Vec::new(),
        }
    }

    /// A file that is not here, from its part of the [`crate::catalog`].
    pub fn listed(name: &str, text: &str) -> Self {
        let mut out = Self::empty(Path::new(name), Depth::Public);
        for line in text.lines() {
            if let Some(names) = line.strip_prefix('>') {
                out.loads.extend(names.split(',').map(str::to_owned));
            } else if let Some(names) = line.strip_prefix('=') {
                for name in names.split(',') {
                    let part = out.keep(name);
                    out.options.push(part);
                }
            } else if let Some(names) = line.strip_prefix('?') {
                out.words.extend(names.split(',').map(|name| hash(name.as_bytes()) as u32));
            } else {
                let environment = line.starts_with('@');
                let (name, signature) =
                    line.trim_start_matches('@').split_once(' ').unwrap_or((line.trim_start_matches('@'), ""));
                let signature = signature.replace("[]", "[arg]").replace("{}", "{arg}");
                // `\begin{x}` is `\x`, which works as well.
                out.words.push(hash(name.as_bytes()) as u32);
                let item = Definition { name: out.keep(name), signature: out.keep(&signature), line: 0, environment };
                out.definitions.push(item);
            }
        }
        out.words.sort_unstable();
        out.defined = out.words.iter().copied().filter(|word| known().foreign.contains(word)).collect();
        out
    }

    /// Names of files that this one can load.
    pub fn loads(&self) -> &[String] {
        &self.loads
    }

    /// Names of files that it may load, too.
    pub fn beside(&self) -> &[String] {
        &self.beside
    }

    pub fn of(path: &Path, text: &str) -> Self {
        let mut out = Self::empty(path, Depth::Words);
        let scan = scan_file(text, FileKind::Package, &Wrappers::default());
        let lines = line_starts(text.as_bytes());
        let mut seen = HashSet::new();
        for fact in &scan.facts {
            if !matches!(fact.kind, Kind::Macro | Kind::EnvDef) {
                continue;
            }
            let made = || scan.made.iter().find(|made| (made.0, made.1) == (fact.start, fact.hash));
            let name = match fact.level == MADE {
                true => made().map_or("", |made| &made.2),
                false => &text[fact.start as usize..fact.end as usize],
            };
            let public = !name.is_empty() && !name.contains(['@', '_', ':', '#', '\\', '!']) && name.is_ascii();
            if public && seen.insert((fact.kind, fact.hash)) {
                let source = &text[fact.start as usize..fact.to as usize];
                let signature = signature(&text[fact.from as usize..fact.start as usize], source, name.len());
                let item = Definition {
                    name: out.keep(name),
                    signature: out.keep(&signature),
                    line: lines.partition_point(|&start| start <= fact.start) as u32 - 1,
                    environment: fact.kind == Kind::EnvDef,
                };
                out.definitions.push(item);
            }
        }
        out.collect_options(text);
        out.collect_words(text);
        if is_format(path) {
            out.loads.retain(|name| !name.ends_with(".sty") && !name.ends_with(".cls") && name != METADATA);
            out.dynamic = Dynamic::default();
        }
        let defined = out.definitions.iter().map(|item| hash(out.name(item).as_bytes()) as u32);
        out.defined = defined.filter(|word| known().foreign.contains(word)).collect();
        out.strings.shrink_to_fit();
        out.definitions.shrink_to_fit();
        out
    }

    /// The line and the arguments of a command that is not for users, which
    /// only the file itself still has.
    pub fn inner(&self, word: &str) -> Option<(u32, String)> {
        let mut parts = word.split(|letter: char| !letter.is_ascii_alphabetic()).filter(|part| part.len() > 1);
        if self.depth < Depth::Words
            || !parts.all(|part| self.words.binary_search(&(hash(part.as_bytes()) as u32)).is_ok())
        {
            return None;
        }
        let text = read_text(&self.path)?;
        let mut copied = None;
        for at in memmem::find_iter(text.as_bytes(), &format!("\\{word}")) {
            let after = &text[at + 1 + word.len()..];
            let (before, last) = (&text[..at], &text[text[..at].rfind('\n').map_or(0, |end| end + 1)..at]);
            if after.starts_with(|next: char| next.is_ascii_alphabetic() || matches!(next, '@' | '_' | ':'))
                || last.trim_start().starts_with('%')
            {
                continue;
            }
            // `\def\x`, `\newcommand*{\x}`, `\cs_new:Npn \x`
            let before = before.trim_end_matches([' ', '\t', '{', '*']);
            let command = before.rfind('\\').map_or("", |start| &before[start + 1..]);
            let defines = ["def", "Declare", "cs_new", "cs_set", "cs_gset", "const", "command", "Command", "newif"]
                .iter()
                .any(|part| command.contains(part))
                || command.strip_prefix("new").is_some_and(|kind| REGISTERS.contains(&kind.trim_start_matches('@')));
            let plain = command.bytes().all(|byte| byte.is_ascii_alphabetic() || matches!(byte, b'@' | b'_' | b':'));
            if plain && !command.starts_with("tex_") && (defines || command == "let") {
                let line = text[..at].matches('\n').count() as u32;
                let source = &after[..after.find('{').map_or(0, |end| end + 1)];
                let found = (line, signature(command, &format!("{word}{source}"), word.len()));
                if defines {
                    return Some(found);
                }
                copied.get_or_insert(found);
            }
        }
        copied
    }

    fn keep(&mut self, text: &str) -> Part {
        let start = self.strings.len() as u32;
        self.strings.push_str(text);
        (start, self.strings.len() as u32)
    }

    fn collect_options(&mut self, text: &str) {
        let mut found: Vec<&str> = Vec::new();
        for command in [
            "\\DeclareOption",
            "\\DeclareOptionX",
            "\\DeclareBoolOption",
            "\\DeclareStringOption",
            "\\DeclareVoidOption",
            "\\DeclareComplementaryOption",
        ] {
            for at in memmem::find_iter(text.as_bytes(), command) {
                let mut rest = &text[at + command.len()..];
                if rest.starts_with('[') {
                    rest = rest.split_once(']').map_or("", |(_, rest)| rest);
                }
                let name = rest.strip_prefix('{').and_then(|rest| rest.split_once('}'));
                found.extend(name.map(|(name, _)| name));
            }
        }
        for at in memmem::find_iter(text.as_bytes(), "\\define@key{") {
            let mut groups = text[at..].split(['{', '}']);
            found.extend(groups.nth(3));
        }
        // `name .code = ..` and `name .bool_set:N = ..`
        let mut done = 0;
        for at in memmem::find_iter(text.as_bytes(), " .") {
            // Only the first one in a line has the name before it.
            if at < done {
                continue;
            }
            let start = text[done..at].rfind('\n').map_or(done, |found| done + found + 1);
            let end = text[at..].find('\n').map_or(text.len(), |found| at + found);
            let (name, property) = (text[start..at].trim(), &text[at + 2..end.max(at + 2)]);
            done = end;
            if !name.is_empty()
                && property.starts_with(|first: char| first.is_ascii_lowercase())
                && property.contains(['=', ':'])
            {
                found.push(name);
            }
        }
        let plain = |name: &&str| {
            let letter = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b' ' | b'_');
            name.len() < 40 && name.starts_with(|first: char| first.is_ascii_alphanumeric()) && name.bytes().all(letter)
        };
        found.retain(plain);
        found.sort_unstable();
        found.dedup();
        for name in found {
            let part = self.keep(name);
            self.options.push(part);
        }
    }

    fn collect_words(&mut self, text: &str) {
        let bytes = text.as_bytes();
        let mut at = 0;
        let inner = |byte: Option<&u8>| matches!(byte, Some(b'@' | b'_' | b':'));
        // Most words are repeated soon.
        let mut recent = [0u32; 1024];
        while at < bytes.len() {
            match bytes[at] {
                b'%' if at == 0 || bytes[at - 1] != b'\\' => {
                    at = memchr::memchr(b'\n', &bytes[at..]).map_or(bytes.len(), |found| at + found);
                }
                byte if byte.is_ascii_alphabetic() => {
                    let start = at;
                    while at < bytes.len() && bytes[at].is_ascii_alphabetic() {
                        at += 1;
                    }
                    let command = start > 0 && bytes[start - 1] == b'\\';
                    if !command && at - start < 2 {
                        continue;
                    }
                    let word = &text[start..at];
                    let short = hash(word.as_bytes()) as u32;
                    let whole = !inner(bytes.get(at)) && !(start > 0 && inner(bytes.get(start - 1)));
                    let seen = if whole { short } else { !short };
                    if std::mem::replace(&mut recent[short as usize % 1024], seen) != seen {
                        self.words.push(short);
                        if whole && known().foreign.contains(&short) {
                            if command || could_be_defined(&text[..start], &text[at..]) {
                                self.whole.push(short);
                            } else {
                                // The next one may be the definition.
                                recent[short as usize % 1024] = !short;
                            }
                        }
                    }
                    // It may be in a condition, but only text follows the last one.
                    let code = ["\\fi", "\\def", "\\let", "\\newcommand", "\\RequirePackage"];
                    if command
                        && word == "endinput"
                        && (start < 2 || bytes[start - 2] == b'\n')
                        && !code.iter().any(|code| text[at..].contains(code))
                    {
                        break;
                    }
                    if command {
                        self.load(word, &text[at..]);
                    } else if word == "input" && text[..start].ends_with("\\file_") {
                        self.load(word, text[at..].trim_start_matches(":n"));
                    }
                }
                _ => at += 1,
            }
        }
        self.words.sort_unstable();
        self.words.dedup();
        self.words.shrink_to_fit();
        self.loads.sort_unstable();
        self.loads.dedup();
    }

    /// Finds what a command loads, also in bodies that may never run.
    fn load(&mut self, word: &str, rest: &str) {
        let role = match word {
            "RequirePackageWithOptions" => Some(Role::Package),
            "LoadClassWithOptions" => Some(Role::Class),
            _ => table().role(hash(word.as_bytes())),
        };
        let Some(role) = role.filter(|role| {
            use Role::{Class, Input, Library, OptionalInput, Package};
            matches!(role, Package | Class | Input | OptionalInput | Library(_))
        }) else {
            return;
        };
        let mut rest = rest.trim_start_matches([' ', '\n', '\t', '\r', '%', '*']);
        if rest.starts_with('[') {
            rest = rest.split_once(']').map_or("", |(_, rest)| rest).trim_start();
        }
        let list = match rest.strip_prefix('{') {
            Some(rest) => rest.split('}').next().unwrap_or_default(),
            None if role == Role::Input => rest
                .split(|letter: char| letter.is_whitespace() || matches!(letter, '\\' | '}' | '{'))
                .next()
                .unwrap_or_default(),
            None => return,
        };
        if list.contains(['#', '\\']) {
            match role {
                Role::Package => self.dynamic.package = true,
                Role::Class => self.dynamic.class = true,
                _ => self.dynamic.other = true,
            }
        }
        if list.len() < 2000 {
            for name in list.split(',') {
                files(role, name.trim(), &mut self.loads);
            }
        }
    }
}

/// The files that a name in a loading command can mean.
fn files(role: Role, name: &str, out: &mut Vec<String>) {
    if name.is_empty() || name.contains(['#', '\\', '{', '"', '\n']) {
        return;
    }
    match role {
        Role::Package => out.push(format!("{name}.sty")),
        Role::Class => out.push(format!("{name}.cls")),
        Role::Library(number) => {
            let group = NAMED[usize::from(number)];
            if group[0].0 == "tcb" && matches!(name, "most" | "many" | "all") {
                out.extend(BOXES.split(' ').map(|name| format!("tcb{name}.code.tex")));
            }
            out.extend(group.iter().map(|(before, after)| format!("{before}{name}{after}")));
        }
        _ => {
            out.push(format!("{name}.tex"));
            out.push(name.to_owned());
        }
    }
}

/// File names behind the name in a fact.
pub fn names_of(kind: Kind, level: u8, name: &str, out: &mut Vec<String>) {
    match kind {
        Kind::Package => files(Role::Package, name, out),
        Kind::Class => files(Role::Class, name, out),
        Kind::Input => files(Role::Input, name, out),
        Kind::Library => files(Role::Library(level), name, out),
        Kind::Bib => out.extend([format!("{name}.bib"), name.to_owned()]),
        _ => {}
    }
}

/// The installed files that a file of the project asks for by name.
pub fn wanted(text: &str, scan: &Scan) -> Vec<String> {
    let mut out = Vec::new();
    if scan.uses.hash.contains(&(hash(b"DocumentMetadata") as u32)) {
        out.push(METADATA.to_owned());
    }
    for fact in &scan.facts {
        if !matches!(fact.kind, Kind::Package | Kind::Class | Kind::Input | Kind::Library)
            || (fact.kind, fact.level) == (Kind::Library, STYLE)
        {
            continue;
        }
        // With what a macro of the project adds to it, it is none of these.
        if scan.affixes.binary_search_by_key(&fact.start, |(at, ..)| *at).is_ok() {
            continue;
        }
        let name = &text[fact.start as usize..fact.end as usize];
        names_of(fact.kind, fact.level, name, &mut out);
        // Some options stand for files as well.
        let ending: &[&str] = match (fact.kind, name) {
            (Kind::Package, "babel") => &[".ldf"],
            (Kind::Package, "biblatex") => &[".bbx", ".cbx", ".lbx"],
            (Kind::Package, "fontenc") => &["enc.def"],
            _ => continue,
        };
        let load = &text[fact.from as usize..fact.start as usize];
        for option in load.split(['[', ',', ']', '=', '{']).skip(1) {
            let option = option.trim();
            let option = if name == "fontenc" { option.to_ascii_lowercase() } else { option.to_owned() };
            if !option.is_empty() && option.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
                out.extend(ending.iter().map(|ending| format!("{option}{ending}")));
            }
        }
    }
    out
}

/// Everything that a document loads from the installation.
#[derive(Default)]
pub struct Reach {
    /// In the order in which they were found: closest first.
    pub files: Vec<Arc<Summary>>,
    words: ShortSet,
    /// Commands of packages that are not in the files, except in other names.
    absent: ShortSet,
    /// Names of the packages and classes among the files, without endings.
    names: HashSet<u64, BuildHasherDefault<Identity>>,
    /// The least that is known about one of the files.
    pub depth: Depth,
    /// Files next to those that load others by names made while TeX runs.
    beside: Vec<Arc<Summary>>,
}

impl Reach {
    /// Whether a word is in one of the files besides the format. That defines
    /// its environments in ways that are easy to see.
    pub fn packages_mention(&self, word: u32) -> bool {
        let files = self.files.iter().chain(&self.beside);
        files.filter(|file| !is_format(&file.path)).any(|file| file.words.binary_search(&word).is_ok())
    }

    /// Whether a word is in a file besides those of some names.
    pub fn others_mention(&self, word: u32, but: &[&str]) -> bool {
        let files = self.files.iter().chain(&self.beside);
        files.filter(|other| !but.contains(&other.file_name())).any(|other| other.words.binary_search(&word).is_ok())
    }

    /// Whether a word is anywhere in the loaded files.
    pub fn mentions(&self, word: u32) -> bool {
        self.words.contains(&word)
    }

    /// Whether a loaded file could define a command.
    pub fn may_define(&self, word: u32) -> bool {
        self.mentions(word) && !self.lacks(word)
    }

    /// Whether a command belongs to a package that is not loaded, and to no
    /// other.
    pub fn lacks(&self, word: u32) -> bool {
        self.absent.contains(&word)
    }

    pub fn has_package(&self, name: &str) -> bool {
        name.is_empty() || self.names.contains(&hash(name.as_bytes()))
    }

    /// The definition of a command or an environment.
    pub fn find(&self, name: &str, environment: bool) -> Option<(&Summary, &Definition)> {
        self.find_all(name, environment).next()
    }

    /// The first definition in each file.
    pub fn find_all(&self, name: &str, environment: bool) -> impl Iterator<Item = (&Summary, &Definition)> {
        self.files.iter().filter_map(move |file| {
            let mut all = file.definitions.iter();
            let found = all.find(|item| item.environment == environment && file.name(item) == name)?;
            Some((&**file, found))
        })
    }
}

/// Reads files and everything they load, a round for each step away from them.
pub fn read(installed: &Installed, names: Vec<String>, known: &HashSet<String>) -> Vec<(String, Option<Summary>)> {
    let mut out: Vec<(String, Option<Summary>)> = Vec::new();
    let mut seen = known.clone();
    let mut next = names;
    if next.iter().any(|name| name == KERNEL) {
        // The kernel will ask for it, and it takes as long to read.
        next.push(PROGRAMMING.to_owned());
    }
    let mut beside: Vec<String> = Vec::new();
    loop {
        next.retain(|name| seen.insert(name.clone()));
        // What may not be loaded at all is read at the end and not followed.
        let last = next.is_empty();
        if last {
            next = std::mem::take(&mut beside);
            next.retain(|name| seen.insert(name.clone()));
        }
        if next.is_empty() {
            return out;
        }
        let at = AtomicUsize::new(0);
        let work = || {
            let mut done = Vec::new();
            while let Some(name) = next.get(at.fetch_add(1, Ordering::Relaxed)) {
                let mut summary = installed.read(name);
                if let Some(summary) = summary.as_mut().filter(|summary| summary.dynamic != Dynamic::default()) {
                    let near = installed.beside(name);
                    // More than this is a collection, and no package.
                    if near.len() <= 90 {
                        summary.beside = near.into_iter().filter(|name| summary.dynamic.fits(name)).collect();
                    }
                }
                done.push((name.clone(), summary));
            }
            done
        };
        let round = std::thread::scope(|scope| {
            // A page has no threads, and what is not installed is read at once.
            let helpers = if installed.is_catalog() { 0 } else { next.len().min(8) / 2 };
            let helpers: Vec<_> = (0..helpers).map(|_| scope.spawn(work)).collect();
            let mut done = work();
            done.extend(helpers.into_iter().flat_map(|helper| helper.join().expect("reading does not panic")));
            done
        });
        next.clear();
        if !last {
            for file in round.iter().filter_map(|(_, file)| file.as_ref()) {
                next.extend(file.loads.iter().cloned());
                beside.extend(file.beside.iter().cloned());
            }
        }
        out.extend(round);
    }
}

/// The summaries of installed files, by name.
#[derive(Default)]
pub struct Library {
    files: HashMap<String, Option<Arc<Summary>>>,
}

impl Library {
    pub fn known(&self) -> HashSet<String> {
        self.files.keys().cloned().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Forgets files that are not where they were, and all that were absent.
    pub fn check(&mut self, path: impl Fn(&str) -> Option<PathBuf>) {
        self.files.retain(|name, file| file.as_ref().is_some_and(|file| path(name).as_ref() == Some(&file.path)));
    }

    /// `None` is for files that do not exist.
    pub fn add(&mut self, name: String, summary: Option<Summary>) {
        self.files.insert(name, summary.map(Arc::new));
    }

    /// Follows loads from `names`. Files that are not known yet go to `missing`.
    pub fn reach(&self, names: &[String], missing: &mut Vec<String>) -> Reach {
        let mut out = Reach { depth: Depth::Words, absent: known().foreign.clone(), ..Reach::default() };
        // The format is a single program, and all that it defines is easy to
        // find. In a package, a name alone may be a definition.
        let add = |out: &mut Reach, file: &Summary, format: bool| {
            out.words.extend(&file.words);
            let mentioned = if format || is_format(&file.path) { &[][..] } else { &file.whole };
            for word in mentioned.iter().chain(&file.defined) {
                out.absent.remove(word);
            }
        };
        let mut seen: HashSet<&str> = HashSet::new();
        let mut beside: Vec<&str> = Vec::new();
        let mut next: VecDeque<&str> = names.iter().map(String::as_str).collect();
        let mut format = false;
        while let Some(name) = next.pop_front().or_else(|| (!std::mem::replace(&mut format, true)).then_some(KERNEL)) {
            if !seen.insert(name) {
                continue;
            }
            match self.files.get(name) {
                Some(Some(file)) => {
                    if let Some(name) = name.strip_suffix(".sty").or(name.strip_suffix(".cls")) {
                        out.names.insert(hash(name.as_bytes()));
                    }
                    add(&mut out, file, format);
                    out.depth = out.depth.min(file.depth);
                    out.files.push(file.clone());
                    next.extend(file.loads.iter().map(String::as_str));
                    beside.extend(file.beside.iter().map(String::as_str));
                }
                Some(None) => {}
                None => {
                    out.depth = Depth::Exists;
                    missing.push(name.to_owned());
                }
            }
        }
        // Only the words count of what may not be loaded at all.
        for name in beside {
            if seen.insert(name) {
                match self.files.get(name) {
                    Some(Some(file)) => {
                        add(&mut out, file, false);
                        out.beside.push(file.clone());
                    }
                    Some(None) => {}
                    None => out.depth = Depth::Exists,
                }
            }
        }
        out
    }
}

/// Whether a name without a backslash may be the one of a definition, as in
/// `\newenvironment{align}` or `\@for\x:=align,gather\do`. It is not in
/// `\DeclareOption{landscape}`, and not in the middle of a sentence.
fn could_be_defined(before: &str, after: &str) -> bool {
    if !after.trim_start_matches([' ', '*', '\n']).starts_with(['}', ',', '\\']) {
        return false;
    }
    let front = before.trim_end();
    if front.ends_with("csname") || front.ends_with([',', '=']) {
        return true;
    }
    // The command whose argument it is.
    const OTHER: [&str; 12] = [
        "DeclareOption",
        "define@key",
        "@ifpackageloaded",
        "@ifclassloaded",
        "@ifpackagelater",
        "@ifundefined",
        "ProvidesPackage",
        "RequirePackage",
        "usepackage",
        "PassOptionsToPackage",
        "PackageError",
        "PackageWarning",
    ];
    let line = &before[before.rfind('\n').map_or(0, |at| at + 1)..];
    let command = line.rfind('\\').map_or("", |at| &line[at + 1..]);
    front.ends_with('{')
        && !OTHER.iter().any(|other| command.strip_prefix(other).is_some_and(|rest| rest.starts_with(['{', '['])))
}

/// The options that a package of a project declares.
pub fn options_of(text: &str) -> Vec<String> {
    let mut summary = Summary::empty(Path::new(""), Depth::Public);
    summary.collect_options(text);
    summary.options().map(str::to_owned).collect()
}

/// The arguments of a definition, as in `*[arg]{arg}`. `source` starts with the
/// name, and `before` is what is in front of it.
pub fn signature(before: &str, source: &str, name: usize) -> String {
    let command = before.trim_start_matches('\\');
    let rest = source.get(name..).unwrap_or_default().trim_start_matches(['}', ' ', '\n', '\t', '\r']);
    if command.contains("Document") {
        let Some(spec) = rest.strip_prefix('{') else {
            return String::new();
        };
        return document_signature(spec);
    }
    if command.contains("def") {
        // Only plain parameters can be shown as arguments.
        let head = rest.split('{').next().unwrap_or_default().trim_end();
        let mut out = String::new();
        let mut rest = head;
        while !rest.is_empty() {
            let (form, length) = match rest.as_bytes() {
                [b'#', digit, ..] if digit.is_ascii_digit() => ("{arg}", 2),
                [b'[', b'#', digit, b']', ..] if digit.is_ascii_digit() => ("[arg]", 4),
                _ => return String::new(),
            };
            out.push_str(form);
            rest = &rest[length..];
        }
        return out;
    }
    let Some((count, rest)) = rest.strip_prefix('[').and_then(|rest| rest.split_once(']')) else {
        return String::new();
    };
    let count: usize = count.trim().parse().unwrap_or(0).min(9);
    let optional = usize::from(rest.trim_start().starts_with('[') && count > 0);
    "[arg]".repeat(optional) + &"{arg}".repeat(count - optional)
}

fn document_signature(spec: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for letter in spec.chars() {
        match letter {
            '{' => depth += 1,
            '}' if depth == 0 => break,
            '}' => depth -= 1,
            _ if depth > 0 => {}
            'm' | 'v' | 'b' => out.push_str("{arg}"),
            'o' | 'O' => out.push_str("[arg]"),
            's' => out.push('*'),
            _ => {}
        }
    }
    out
}
