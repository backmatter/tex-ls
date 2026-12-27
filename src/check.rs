//! Everything that is reported about a file. Checks of its text alone are in
//! `rules.rs`; here are those that need the other files of its documents.
use crate::bib::{self, Entry};
use crate::config::Config;
use crate::dtx;
use crate::effects::Effects;
use crate::hash::{Identity, hash};
use crate::known::known;
use crate::library::{Depth, Reach};
use crate::mistakes;
use crate::project::{File, FileId, FileKind, Project, Space, load_key, normal};
use crate::rules::{self, Diagnostic, Fix, Page, RULES, Rule, find, report};
use crate::scan::{Fact, Fault, Kind};
use crate::silence::Silence;
use crate::style;
use crate::tokens::{Tokens, tokens};
use memchr::memmem;
use std::cell::OnceCell;
use std::collections::hash_map::Entry as Slot;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::BuildHasherDefault;
use std::ops::Range;
use std::path::Path;
use std::sync::PoisonError;

/// Labels that packages define.
const PROVIDED: &[&str] = &["LastPage", "VeryLastPage", "TotPages"];

struct Used {
    names: HashSet<u64, BuildHasherDefault<Identity>>,
    /// Nobody can tell what another document uses.
    linked: bool,
    all_entries: bool,
}

impl Used {
    fn has(&self, key: u64) -> bool {
        self.linked || self.names.contains(&key)
    }

    fn has_one_of(&self, mut entries: impl Iterator<Item = u64>) -> bool {
        self.all_entries || entries.any(|name| self.has(Space::Entry.key(name)))
    }
}

/// How the words of packages are kept, for an environment with or without a
/// star.
fn word_of(environment: &str) -> u32 {
    hash(environment.trim_end_matches('*').as_bytes()) as u32
}

fn range(fact: &Fact) -> (u32, u32) {
    (fact.start, fact.end)
}

/// All keys of the entry with this one.
fn keys_of<'a>(file: &'a File, entry: &'a Fact) -> impl Iterator<Item = u64> + 'a {
    let facts = file.scan.facts.iter().filter(|fact| fact.kind == Kind::Entry && fact.from == entry.from);
    facts.map(|fact| fact.hash)
}

impl Project {
    pub fn tokens<'a>(&'a self, file: &'a File) -> Tokens<'a> {
        let package = file.kind == FileKind::Package;
        let natures = &self.config(&file.path).natures;
        tokens(file.prose(), &file.scan, package, self.wrappers(), natures)
    }

    pub fn diagnostics(&self, id: FileId) -> Vec<Diagnostic> {
        let Some(file) = self.file(id).filter(|file| !file.guest || file.open.is_some()) else {
            return Vec::new();
        };
        if self.is_shown(id) {
            return Vec::new();
        }
        let config = self.config(&file.path);
        let mut out = Vec::new();
        self.structure(id, file, &mut out);
        self.check_targets(id, file, config, &mut out);
        self.check_names(id, file, &mut out);
        if file.kind == FileKind::Bib {
            self.entries(id, file, config, &mut out);
        } else {
            // The variants of a package can each load what they need.
            if file.kind == FileKind::Source {
                out.extend(dtx::check(&file.text));
            } else {
                out.extend(rules::headings(&file.scan));
                out.extend(rules::packages(&file.text, &file.scan));
            }
            let unknown = ["undefined-command", "undefined-environment"];
            if file.kind != FileKind::Source
                && unknown.iter().any(|name| find(name).is_some_and(|rule| config.runs(rule)))
            {
                self.check_uses(id, file, &mut out);
            }
            if RULES.iter().any(|rule| rule.tokens && config.runs(rule)) {
                let own = |name: &str| self.is_own(name, id);
                let habits = self.habits(id);
                let loads = |package: &str| self.loads(id, package);
                let effects = Effects::new(self, id);
                let effect = |name: &str| effects.command(name);
                let nature = |name: &str| effects.environment(name);
                let prints = |name: &str| effects.prints(name);
                let has_bracket = |name: &str| effects.has_bracket(name);
                let remade = |name: &str| effects.is_remade(name);
                let column = |letter: char| effects.has_column(letter);
                let mentions = |word: &str| effects.mentions(word);
                let extension = file.path.extension().and_then(|end| end.to_str());
                let page = Page {
                    tokens: &self.tokens(file),
                    scan: &file.scan,
                    package: extension.filter(|end| matches!(*end, "sty" | "cls")).unwrap_or_default(),
                    own: &own,
                    loads: &loads,
                    effect: &effect,
                    nature: &nature,
                    remade: &remade,
                    prints: &prints,
                    has_bracket: &has_bracket,
                    column: &column,
                    mentions: &mentions,
                    catcodes: effects.changes_characters(),
                    whole: effects.sees_all(),
                    quotes: habits.quotes,
                    wide: !habits.narrow,
                };
                out.extend(rules::check(&page));
                if file.kind == FileKind::Document && !file.printed {
                    out.extend(style::check(&page));
                    out.extend(mistakes::check(&page));
                }
                for found in &mut out {
                    let package = found.fix.as_ref().map_or("", |fix| fix.package);
                    if !self.loads(id, package) && self.load_site(id, package).is_none() {
                        found.fix = None;
                    }
                }
            }
        }
        let silence = Silence::read(&file.text, &file.scan, file.kind == FileKind::Bib);
        if let Some(silence) = silence {
            // Of these rules it depends on the computer what they find.
            let elsewhere = [
                "file-not-found",
                "undefined-command",
                "undefined-environment",
                "package-not-found",
                "class-not-found",
            ];
            let whole = !self.is_reading()
                && !self.documents(id).is_empty()
                && self.documents(id).iter().all(|&document| self.documents[document as usize].has_class);
            let certain = |rule: &Rule| config.runs(rule) && whole && !elsewhere.contains(&rule.id);
            let unused = silence.unused(&out, certain);
            out.retain(|found| !silence.hides(found));
            out.extend(unused);
            out.extend(silence.inert);
        }
        // Documentation shows names of a package as they are.
        out.retain(|found| found.code != "makeat-macro" || file.kind != FileKind::Source);
        out.retain(|found| rules::is_fixed(found.code) || find(found.code).is_some_and(|rule| config.runs(rule)));
        out.sort_by_key(|found| (found.start, found.end));
        out
    }

    /// The edits of all fixes that can be made at once, in ascending order.
    /// The packages that they need can belong to another file. A fix that is in
    /// `tried` did not help, and is not made again.
    pub fn fixes(
        &self,
        id: FileId,
        unsafe_too: bool,
        tried: &mut HashSet<(u32, String)>,
    ) -> (Vec<(u32, u32, String)>, BTreeSet<&'static str>) {
        // Readers see the text of a file that a document prints.
        let found = if self.file(id).is_some_and(|file| file.printed) { Vec::new() } else { self.diagnostics(id) };
        let mut out: Vec<(u32, u32, String)> = Vec::new();
        let mut packages = BTreeSet::new();
        for found in &found {
            let Some(fix) = found.fix.as_ref().filter(|fix| fix.safe || unsafe_too) else { continue };
            // Two edits in one place depend on each other. The next round has
            // the second one, if it still applies.
            let free = fix.edits.iter().all(|(start, end, _)| out.iter().all(|(from, to, _)| end < from || to < start));
            if free && tried.insert((found.start, found.message.clone())) {
                out.extend(fix.edits.iter().cloned());
                packages.extend((!self.loads(id, fix.package)).then_some(fix.package));
            }
        }
        out.sort_unstable();
        (out, packages)
    }

    /// All that a fix changes, also in another file.
    pub fn edits(&self, id: FileId, fix: &Fix) -> Vec<(FileId, u32, u32, String)> {
        let load = if self.loads(id, fix.package) { None } else { self.load_site(id, fix.package) };
        let own = fix.edits.iter().map(|(start, end, new)| (id, *start, *end, new.clone()));
        let mut out: Vec<_> = load.map(|(file, at, new)| (file, at, at, new)).into_iter().chain(own).collect();
        out.sort_by_key(|(file, start, ..)| (*file, *start));
        out
    }

    /// Whether the project defines a command or environment that `id` can use.
    pub fn is_own(&self, name: &str, id: FileId) -> bool {
        let name = hash(name.as_bytes());
        [Space::Macro, Space::Environment].iter().any(|&space| self.defining(space, name, id).next().is_some())
    }

    /// Whether a document of this file has its bibliography made by Biber.
    pub(crate) fn uses_biblatex(&self, id: FileId) -> bool {
        let name = hash(b"biblatex");
        let is_load = |fact: &Fact| fact.kind == Kind::Package && fact.hash == name;
        self.loads(id, "biblatex")
            || self.siblings(id).iter().any(|&id| self.file(id).is_some_and(|file| file.scan.facts.iter().any(is_load)))
    }

    fn structure(&self, id: FileId, file: &File, out: &mut Vec<Diagnostic>) {
        for problem in &file.scan.problems {
            let part = |(start, end): (u32, u32)| file.text.get(start as usize..end as usize).unwrap_or_default();
            let name = part((problem.start, problem.end));
            let other = problem.other.map(part).unwrap_or_default();
            let (code, message, related, help) = match problem.fault {
                Fault::ExtraBrace => (
                    "unmatched-brace",
                    "this `}` closes nothing".to_owned(),
                    "",
                    "remove the `}`, or add the missing `{`".to_owned(),
                ),
                Fault::OpenBrace => (
                    "unclosed-brace",
                    "a `{` has no matching `}`".to_owned(),
                    "the enclosing environment ends here",
                    "add the missing `}`".to_owned(),
                ),
                Fault::ExtraEnd => (
                    "mismatched-environment",
                    format!("`\\end{{{name}}}` ends an environment that has not begun"),
                    "",
                    format!("remove it, or add `\\begin{{{name}}}` before it"),
                ),
                Fault::OpenEnvironment => {
                    let around = if other == "}" {
                        "the enclosing group ends here"
                    } else {
                        "the enclosing environment ends here"
                    };
                    let message = format!("the environment `{name}` is never closed");
                    ("unclosed-environment", message, around, format!("add `\\end{{{name}}}`"))
                }
                Fault::WrongEnd => (
                    "mismatched-environment",
                    format!("the environment `{other}` ends with `\\end{{{name}}}`"),
                    "it begins here",
                    format!("write `\\end{{{other}}}` here, or add the missing `\\begin` or `\\end` between them"),
                ),
                Fault::OpenVerbatim => (
                    "unclosed-environment",
                    format!("the environment `{name}` is never closed"),
                    "",
                    format!("add `\\end{{{name}}}`"),
                ),
                Fault::OpenVerb => (
                    "unclosed-verb",
                    "`\\verb` does not end on its line".to_owned(),
                    "",
                    format!("write a second `{name}` behind the text"),
                ),
                Fault::Again => (
                    "only-in-preamble",
                    format!("the {name} has begun already"),
                    "it begins here",
                    format!("remove this `\\begin{{{name}}}`"),
                ),
                // The halves of a documented package are not all of it.
                Fault::OpenFalse if file.kind == FileKind::Source => continue,
                Fault::OpenFalse => (
                    "unclosed-conditional",
                    "`\\iffalse` has no matching `\\fi`, so TeX skips the rest of the file".to_owned(),
                    "",
                    "add the missing `\\fi`".to_owned(),
                ),
                Fault::OpenEntry => {
                    ("broken-entry", format!("this `{name}` is never closed"), "", "add the missing `}`".to_owned())
                }
            };
            let mut place = (problem.start, problem.end);
            if matches!(problem.fault, Fault::ExtraEnd | Fault::OpenEnvironment | Fault::Again) {
                // All of `\begin{x}`, so that its repair is offered anywhere in it.
                place.0 = file.text[..place.0 as usize].rfind('\\').map_or(place.0, |at| at as u32);
                place.1 += u32::from(file.text[place.1 as usize..].starts_with('}'));
            }
            let mut found = report(code, place, message).help(help);
            found.related = problem.other.map(|(start, end)| (id, start, end, related));
            if problem.fault == Fault::WrongEnd {
                let is_known = |name: &str| {
                    let key = hash(name.as_bytes());
                    known().environments(key).next().is_some()
                        || self.defining(Space::Environment, key, id).next().is_some()
                };
                // The wrong one is the one that does not exist.
                match problem.other.filter(|_| is_known(name) && !is_known(other)) {
                    Some((start, end)) => {
                        let title = format!("Replace {other} with {name}");
                        found = found.edit(&title, vec![(start, end, name.to_owned())], false);
                    }
                    None => found = found.replace(other, false),
                }
            }
            // Nothing can go around the start of the document.
            let around =
                |fact: &Fact| fact.kind == Kind::Begin && fact.start > problem.start && file.str(fact) == "document";
            if problem.fault == Fault::OpenEnvironment && !file.scan.facts.iter().any(around) {
                // Before the end of what is around it, on a line of its own. An
                // empty line above it would end a formula.
                let outer = problem.other.and_then(|(start, _)| match other {
                    "}" => Some(start as usize),
                    _ => file.text[..start as usize].rfind("\\end"),
                });
                let at = outer.unwrap_or(file.text.len());
                let last = file.text[..at].trim_end().len();
                let begin = file.text[..problem.start as usize].rfind('\n').map_or(0, |line| line + 1);
                let blank = &file.text[begin..];
                let blank = &blank[..blank.len() - blank.trim_start_matches([' ', '\t']).len()];
                let (at, new) = match file.text[last..at].find('\n') {
                    // `\foo{\begin{x} text}`
                    None if other == "}" && begin == file.text[..at].rfind('\n').map_or(0, |line| line + 1) => {
                        (at, format!("\\end{{{name}}}"))
                    }
                    Some(end) => (last + end + 1, format!("{blank}\\end{{{name}}}\n")),
                    None => (at, format!("\n{blank}\\end{{{name}}}\n")),
                };
                let title = format!("Add missing \\end{{{name}}}");
                found = found.edit(&title, vec![(at as u32, at as u32, new)], false);
            }
            out.push(found);
        }
    }

    fn check_targets(&self, id: FileId, file: &File, config: &Config, out: &mut Vec<Diagnostic>) {
        let Some(installed) = &self.installed else {
            return;
        };
        let options = find("unknown-option").is_some_and(|rule| config.runs(rule));
        let missing = self.missing.range((id, 0)..=(id, u64::MAX)).next().is_some();
        let places = self.exists.zip(self.places(id, file));
        for (index, fact) in file.scan.facts.iter().enumerate() {
            let name = &*file.name(fact);
            if crate::scan::loads(fact.kind) && !self.is_clear(id, file, fact) {
                continue;
            }
            match fact.kind {
                Kind::Input | Kind::Bib if missing && self.missing.contains(&(id, load_key(file, index))) => {
                    let bib = if fact.kind == Kind::Bib { "bibliography" } else { "file" };
                    out.push(report("file-not-found", range(fact), format!("there is no {bib} `{name}`")));
                }
                Kind::Input | Kind::Bib | Kind::Graphics | Kind::Listing if fact.level == 0 => {
                    if let Some((exists, places)) = &places {
                        out.extend(self.misplaced(id, file, index, places, *exists));
                    }
                }
                Kind::Package | Kind::Class if missing && self.missing.contains(&(id, load_key(file, index))) => {
                    let (code, what) = match fact.kind {
                        Kind::Class => ("class-not-found", "document class"),
                        _ => ("package-not-found", "package"),
                    };
                    let mut found = report(code, range(fact), format!("there is no {what} `{name}`"));
                    if self.in_tex_live(fact.kind, name) {
                        found.message = format!("the {what} `{name}` is not installed here");
                        found.help = "it is part of TeX Live".to_owned();
                        out.push(found);
                        continue;
                    }
                    // Among all packages, there is one close to anything.
                    let common: Vec<&str> = match fact.kind {
                        Kind::Class => crate::catalog::classes().collect(),
                        _ => known().packages.clone(),
                    };
                    if !common.contains(&name)
                        && let Some(near) = closest(name, common.into_iter())
                    {
                        found = found.help(format!("did you mean `{near}`?")).replace(near, false);
                    } else {
                        let place = if installed.is_catalog() { "in TeX Live" } else { "in the TeX installation" };
                        found.help = format!("it is neither here nor {place}");
                    }
                    out.push(found);
                }
                Kind::Package if options => self.options(file, index, out),
                _ => {}
            }
        }
    }

    /// Whether what loads a file is a command of LaTeX, or one of the project
    /// that has a single definition here.
    fn is_clear(&self, id: FileId, file: &File, fact: &Fact) -> bool {
        let start = &file.text[fact.from as usize..];
        let Some(name) = start.strip_prefix('\\') else {
            return true;
        };
        let end = name.find(|letter: char| !letter.is_ascii_alphabetic() && letter != '@').unwrap_or(name.len());
        let key = hash(&name.as_bytes()[..end]);
        if crate::commands::table().role(key).is_some() {
            return true;
        }
        let mut files: Vec<FileId> = self.defining(Space::Macro, key, id).collect();
        files.sort_unstable();
        files.dedup();
        let scans = || files.iter().filter_map(|&id| self.file(id)).map(|file| &file.scan);
        let found = scans().flat_map(|scan| &scan.facts).filter(|fact| fact.kind == Kind::Macro && fact.hash == key);
        let mut wrappers = scans().flat_map(|scan| &scan.wrappers);
        found.count() == 1 && wrappers.any(|wrapper| wrapper.macro_hash == key && wrapper.kind == fact.kind)
    }

    /// The folders where TeX can look for what a chapter names, or `None` if
    /// something makes that a guess. People run TeX in the folder of the main
    /// file or in one above it.
    fn places(&self, id: FileId, file: &File) -> Option<Vec<&Path>> {
        let documents = self.documents(id);
        let judged = |&document: &u32| self.documents[document as usize].has_class;
        if file.kind != FileKind::Document || documents.is_empty() || !documents.iter().all(judged) {
            return None;
        }
        let mut files = self.siblings(id).into_iter().filter_map(|id| self.file(id));
        if files.any(|file| file.signs().hides_places) || self.is_own("includegraphics", id) {
            return None;
        }
        let mut out: Vec<&Path> = Vec::new();
        for base in self.bases(id) {
            for place in base.ancestors().take_while(|place| self.roots.iter().any(|root| place.starts_with(root))) {
                if !out.contains(&place) {
                    out.push(place);
                }
            }
            if !out.contains(&base) {
                out.push(base);
            }
        }
        Some(out)
    }

    /// Reports a file that is not where TeX looks for it.
    fn misplaced(
        &self,
        id: FileId,
        file: &File,
        index: usize,
        places: &[&Path],
        exists: fn(&Path) -> bool,
    ) -> Option<Diagnostic> {
        let fact = &file.scan.facts[index];
        let name = file.name(fact);
        let name = name.trim_matches('"');
        let loaded = matches!(fact.kind, Kind::Input | Kind::Bib);
        // `|cmd` runs a program, and the pictures of `mwe` are for examples.
        if name.is_empty() || name.contains(['|', '\'', '$', '~', '*']) || name.starts_with("example-") {
            return None;
        }
        let own = file.path.parent()?;
        let endings: &[&str] = if fact.kind == Kind::Bib { &["", ".bib"] } else { &["", ".tex"] };
        let ways = |place: &Path| -> Vec<std::path::PathBuf> {
            endings.iter().map(|ending| normal(&place.join(format!("{name}{ending}")))).collect()
        };
        let there = |path: &Path| self.id(path).is_some() || self.is_there(path, exists);
        let found = match loaded {
            true => places.iter().any(|place| ways(place).iter().any(|path| there(path))),
            false => self.paths_from(places.to_vec(), id, name, fact.kind).any(|path| there(&path)),
        };
        let installed = || {
            let installed = self.installed()?;
            let mut endings = crate::moves::PICTURES.iter().chain(&[".tex", ".bib"]);
            endings.find(|ending| installed.has(&format!("{name}{ending}")))
        };
        if found || !name.contains('/') && installed().is_some() {
            return None;
        }
        let beside = match loaded {
            true => ways(own).into_iter().find(|path| there(path)),
            false => self.paths_from(vec![own], id, name, fact.kind).find(|path| there(path)),
        };
        let Some(beside) = beside else {
            return (!loaded).then(|| report("file-not-found", range(fact), format!("there is no file `{name}`")));
        };
        let base = *self.bases(id).first()?;
        let new = crate::moves::spelled(base, &beside, name);
        let main = self.roots_of(id).next()?.file_name()?.to_string_lossy();
        let message = format!("there is no file `{name}` in the folder of `{main}`");
        let help = "TeX looks in the folder of the main file, and this one is in the folder of the chapter";
        let found = report("file-not-found", range(fact), message).help(help);
        let (prefix, suffix) = file.affixes(fact.start).unwrap_or_default();
        Some(match new.strip_prefix(prefix).and_then(|new| new.strip_suffix(suffix)) {
            Some(new) => found.replace(new.to_owned(), false),
            None => found,
        })
    }

    /// Options that a package of this project does not know.
    fn options(&self, file: &File, index: usize, out: &mut Vec<Diagnostic>) {
        let fact = &file.scan.facts[index];
        let Some(package) = self.target(file, index).ok().and_then(|id| self.file(id)) else {
            return;
        };
        let load = &file.text[fact.from as usize..fact.start as usize];
        let Some((open, close)) = load.find('[').zip(load.rfind(']')) else {
            return;
        };
        let source = &package.text;
        let open_set = [
            "\\DeclareOption*",
            "ProcessKeyOptions",
            "ProcessKeysOptions",
            "ProcessOptionsX",
            "ProcessPgfOptions",
            "ProcessKeyvalOptions",
            "\\CurrentOption",
            "\\input",
            "kvoptions",
            "xkeyval",
            "\\DeclareOptionX",
            "ProcessLocalKeyvalOptions",
            "\\DeclareStringOption",
            "\\DeclareBoolOption",
        ];
        if !source.contains("\\ProcessOptions") || open_set.iter().any(|sign| source.contains(sign)) {
            return;
        }
        let mut at = fact.from as usize + open + 1;
        for option in load[open + 1..close].split(',') {
            let name = option.trim();
            let start = at + option.len() - option.trim_start().len();
            at += option.len() + 1;
            let known = source.contains(&format!("\\DeclareOption{{{name}}}"));
            if !name.is_empty() && !known && !name.contains(['=', '\\', '%', '{']) {
                let place = (start as u32, (start + name.len()) as u32);
                let message = format!("the package `{}` has no option `{name}`", file.str(fact));
                out.push(report("unknown-option", place, message));
            }
        }
    }

    /// A file in several documents is judged by those with a class, and a name
    /// is undefined if it is missing from all of them.
    fn check_names(&self, id: FileId, file: &File, out: &mut Vec<Diagnostic>) {
        let mut judges = self
            .documents(id)
            .iter()
            .map(|&document| &self.documents[document as usize])
            .filter(|document| document.has_class)
            .peekable();
        let judged = judges.peek().is_some();
        let (mut labels, mut cites, mut terms) = (judged, judged, judged);
        for document in judges {
            labels &= document.whole(Space::Label);
            cites &= document.whole(Space::Entry);
            terms &= document.whole(Space::Term);
        }
        let config = self.config(&file.path);
        let runs = |rule: &str| find(rule).is_some_and(|rule| config.runs(rule));
        let unreferenced = labels && runs("unreferenced-label");
        let unused = file.kind == FileKind::Bib && judged && runs("unused-entry");
        let externals = if labels || cites { self.externals(id) } else { Vec::new() };
        let mut used = None;
        // Glossaries can come from other programs, such as bib2gls.
        let mut terms_exist = None;
        let mut guesses = 0;
        for fact in &file.scan.facts {
            let (space, code) = match fact.kind {
                Kind::Label => (Space::Label, "duplicate-label"),
                Kind::Entry => (Space::Entry, "duplicate-entry"),
                // The labels of a class can be in a file that TeX or BibTeX makes.
                Kind::Ref if labels && file.kind != FileKind::Package && !PROVIDED.contains(&file.str(fact)) => {
                    (Space::Label, "undefined-reference")
                }
                // Those in a bibliography are checked with their entries.
                Kind::Cite if cites && !matches!(file.kind, FileKind::Bib | FileKind::Package) => {
                    (Space::Entry, "undefined-citation")
                }
                Kind::Gloss if terms => {
                    let exist = *terms_exist.get_or_insert_with(|| {
                        let mut files = self.siblings(id).into_iter().filter_map(|id| self.file(id));
                        files.any(|file| file.scan.facts.iter().any(|fact| fact.kind == Kind::Term))
                    });
                    if !exist {
                        continue;
                    }
                    (Space::Term, "undefined-term")
                }
                _ => continue,
            };
            let name = &*file.name(fact);
            if matches!(fact.kind, Kind::Label | Kind::Entry) {
                if self.defining(space, fact.hash, id).nth(1).is_some()
                    && let Some((other, first)) = self.definitions(space, fact.hash, id).next()
                    && (other, first.start) != (id, fact.start)
                {
                    let (what, help) = match fact.kind {
                        Kind::Label => ("labels", "give one of them another name; references lead to the last one"),
                        _ => ("entries", "remove one of them, or give it another key"),
                    };
                    let message = format!("two {what} have the name `{name}`");
                    let mut found = report(code, range(fact), message).help(help);
                    found.related = Some((other, first.start, first.end, "the first one"));
                    out.push(found);
                } else if fact.kind == Kind::Label
                    && unreferenced
                    && !used.get_or_insert_with(|| self.used(id)).has(space.key(fact.hash))
                {
                    out.push(report("unreferenced-label", range(fact), format!("nothing refers to `{name}`")));
                } else if fact.kind == Kind::Entry
                    && unused
                    && fact.level == 0
                    && !used.get_or_insert_with(|| self.used(id)).has_one_of(keys_of(file, fact))
                {
                    out.push(report("unused-entry", range(fact), format!("no document cites `{name}`")));
                }
                continue;
            }
            let elsewhere = |external: &&crate::project::External| {
                name.strip_prefix(external.prefix.as_str()).is_some_and(|rest| {
                    external.document.is_none_or(|document| {
                        !self.documents[document as usize].whole(space)
                            || self.defined_in(space, hash(rest.as_bytes()), document)
                    })
                })
            };
            if self.defining(space, fact.hash, id).next().is_some() || externals.iter().any(elsewhere) {
                continue;
            }
            // A class can write a label to the file that TeX reads next time.
            let written = || {
                let label = format!("\\newlabel{{{name}}}");
                let mut files = self.siblings(id).into_iter().filter_map(|id| self.file(id));
                files.any(|file| file.kind == FileKind::Package && file.text.contains(&label))
            };
            if space == Space::Label && written() {
                continue;
            }
            // Comparing with every name is only affordable for some.
            guesses += 1;
            let near = if guesses <= 20 { self.nearest(space, name, id) } else { None };
            let message = match space {
                Space::Label => format!("there is no label `{name}`"),
                Space::Entry => format!("the bibliography has no entry `{name}`"),
                _ => format!("there is no term `{name}`"),
            };
            let mut found = report(code, range(fact), message);
            if let Some(near) = &near {
                found.help = format!("did you mean `{near}`?");
            }
            let (prefix, suffix) = file.affixes(fact.start).unwrap_or_default();
            if let Some(new) = near.and_then(|near| Some(near.strip_prefix(prefix)?.strip_suffix(suffix)?.to_owned())) {
                found = found.replace(new, false);
            }
            out.push(found);
        }
    }

    /// What the documents of a file refer to.
    fn used(&self, id: FileId) -> Used {
        let files = || self.siblings(id).into_iter().filter_map(|id| self.file(id));
        // Another document can use a name behind a prefix.
        let linked = self.documents(id).iter().any(|&document| self.reached_from(document).next().is_some());
        let names = if linked { HashSet::default() } else { files().flat_map(File::used).copied().collect() };
        Used { names, linked, all_entries: linked || files().any(|file| file.signs().cites_all) }
    }

    /// The defined name that is closest to a misspelled one.
    fn nearest(&self, space: Space, name: &str, from: FileId) -> Option<String> {
        let mut best = Nearest::new(name);
        for file in self.siblings(from).into_iter().filter_map(|id| self.file(id)) {
            let defines = |fact: &&Fact| Space::defined_by(fact.kind) == Some(space);
            for fact in file.scan.facts.iter().filter(defines) {
                best.offer(&file.name(fact));
            }
        }
        best.found
    }

    /// Commands and environments that nothing loaded has a word for.
    fn check_uses(&self, id: FileId, file: &File, out: &mut Vec<Diagnostic>) {
        let documents = self.documents(id).iter().map(|&document| &self.documents[document as usize]);
        let judges: Vec<_> = documents.filter(|document| document.has_class).collect();
        let whole = |document: &&crate::project::Document| !document.lacking && !document.incomplete;
        let depth = judges.iter().map(|document| document.reach.depth).min().unwrap_or_default();
        if depth == Depth::Exists || !judges.iter().all(whole) {
            return;
        }
        let mut reports: HashMap<&str, Option<Diagnostic>> = HashMap::new();
        for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::Begin && fact.level == 0) {
            let name = file.str(fact);
            let guess = reports.len() < 20;
            let found = reports.entry(name).or_insert_with(|| {
                let quiet = |document: &crate::project::Document| document.reach.packages_mention(word_of(name));
                self.unknown_environment(id, name, guess, &judges, quiet)
            });
            let Some(mut found) = found.clone() else { continue };
            (found.start, found.end) = range(fact);
            if let Some(fix) = found.fix.as_mut().filter(|fix| !fix.edits.is_empty()) {
                let new = fix.edits[0].2.clone();
                let places = self.twins(id, fact.start as usize).map_or(vec![range(fact)], |twins| twins.to_vec());
                fix.edits = places.into_iter().map(|(start, end)| (start, end, new.clone())).collect();
            }
            out.push(found);
        }
        let uses = &file.scan.uses;
        let guarded = OnceCell::new();
        let mut reports: HashMap<&str, Option<Diagnostic>> = HashMap::new();
        for (index, &short) in uses.hash.iter().enumerate() {
            if judges.iter().any(|document| document.reach.may_define(short)) {
                continue;
            }
            let start = uses.at[index] as usize + 1;
            let end = start + usize::from(uses.len[index]);
            let word = &file.text[start..end];
            // `\csname x\endcsname` may be about a name that does not exist.
            if !file.text[..start].ends_with('\\')
                || file.text[..start - 1].ends_with("\\string")
                || !(2..60).contains(&word.len())
                || !word.bytes().all(|byte| byte.is_ascii_alphabetic())
            {
                continue;
            }
            let guess = reports.len() < 20;
            let found = reports.entry(word).or_insert_with(|| self.unknown_command(id, word, guess));
            if let Some(mut found) = found.clone() {
                let ranges: &Vec<Range<usize>> = guarded.get_or_init(|| guarded_parts(file));
                if ranges.iter().any(|range| range.contains(&start)) {
                    continue;
                }
                (found.start, found.end) = (start as u32 - 1, end as u32);
                // A replacement is for the place of the first one.
                if let Some(edit) = found.fix.as_mut().and_then(|fix| fix.edits.first_mut())
                    && edit.0 < edit.1
                {
                    (edit.0, edit.1) = (found.start, found.end);
                }
                out.push(found);
            }
        }
    }

    /// `quiet` tells whether a document may have the environment for a reason
    /// that nobody can see.
    fn unknown_environment(
        &self,
        id: FileId,
        name: &str,
        guess: bool,
        judges: &[&crate::project::Document],
        quiet: impl Fn(&crate::project::Document) -> bool,
    ) -> Option<Diagnostic> {
        let base = name.strip_suffix('*').unwrap_or(name);
        if base.len() < 2 || !base.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            return None;
        }
        let key = hash(name.as_bytes());
        let mut items = known().environments(key).peekable();
        let package = items.peek().map(|item| item.package);
        // `\begin{x}` runs `\x`, whatever that is for.
        if items.chain(known().commands(key)).any(|item| self.loads(id, item.package))
            || self.is_own(name, id)
            || self.reaches(id).any(|reach| reach.find(name, true).or(reach.find(name, false)).is_some())
            || self.wrappers().contains_key(&Space::Environment.key(key))
            || self.can_define(name, id)
        {
            return None;
        }
        // Everybody has a word such as `equation`, but few have a star for it.
        let starred = package.is_some()
            && base.len() < name.len()
            && known().environments(hash(base.as_bytes())).any(|item| item.package.is_empty());
        if !starred
            && judges.iter().any(|document| match package {
                Some(_) => document.reach.may_define(word_of(name)),
                None => quiet(document),
            })
        {
            return None;
        }
        // The caller knows the place.
        let place = (0, 1);
        if let Some(package) = package {
            return Some(self.needs(
                id,
                report("undefined-environment", place, format!("there is no environment `{name}`")),
                package,
            ));
        }
        let near = if guess { self.nearest_environment(name, id) } else { None };
        let found = report("undefined-environment", place, format!("there is no environment `{name}`"));
        Some(match near {
            Some(near) => found.help(format!("did you mean `{near}`?")).replace(near, false),
            None => found,
        })
    }

    /// Says which package or class has a name.
    fn needs(&self, id: FileId, mut found: Diagnostic, package: &'static str) -> Diagnostic {
        if known().classes.contains(&package) {
            return found.help(format!("the class `{package}` defines it"));
        }
        found.help = format!("the package `{package}` defines it: add `\\usepackage{{{package}}}`");
        if self.load_site(id, package).is_some() {
            found = found.edit(&format!("Load {package}"), Vec::new(), false);
            found.fix.as_mut().expect("just made").package = package;
        }
        found
    }

    fn unknown_command(&self, id: FileId, word: &str, guess: bool) -> Option<Diagnostic> {
        let key = hash(word.as_bytes());
        let mut packages = known().commands(key).map(|item| item.package).peekable();
        if self.defining(Space::Macro, key, id).next().is_some()
            || self.wrappers().contains_key(&key)
            || known().commands(key).any(|item| self.loads(id, item.package))
            || self.can_define(word, id)
        {
            return None;
        }
        // The caller knows the place.
        let found = report("undefined-command", (0, 1), format!("`\\{word}` is not defined"));
        let Some(package) = packages.next() else {
            let near = if guess { self.nearest_command(word, id) } else { None };
            if let Some(near) = near {
                return Some(found.help(format!("did you mean `\\{near}`?")).replace(format!("\\{near}"), false));
            }
            // It can be a name of a package that is not loaded either.
            let others = || {
                let items = known().items.iter().filter(|item| item.nature.is_none() && !item.package.is_empty());
                items.filter(|item| !known().classes.contains(&item.package))
            };
            let near = closest(word, others().map(|item| item.name).filter(|_| guess));
            let near = near.and_then(|near| others().find(|item| item.name == near));
            let Some(near) = near.filter(|item| self.load_site(id, item.package).is_some()) else {
                return Some(found);
            };
            let (name, package) = (near.name, near.package);
            let mut found = found.help(format!("did you mean `\\{name}`? It needs the package `{package}`")).edit(
                &format!("Replace with \\{name} and load {package}"),
                vec![(0, 1, format!("\\{name}"))],
                false,
            );
            found.fix.as_mut().expect("just made").package = package;
            return Some(found);
        };
        Some(self.needs(id, found, package))
    }

    /// Where the document of a file loads one more package. For a chapter, that
    /// is in its main file.
    pub fn load_site(&self, id: FileId, package: &str) -> Option<(FileId, u32, String)> {
        // They change what others define, and want to come last.
        const LATE: [&str; 3] = ["hyperref", "bookmark", "cleveref"];
        if package.is_empty() || known().classes.contains(&package) {
            return None;
        }
        let class = |id: FileId| {
            let file = self.file(id)?;
            let class = file.scan.facts.iter().find(|fact| fact.kind == Kind::Class)?;
            (file.str(class) != "subfiles").then_some((id, file, class))
        };
        let mut mains = self.roots_of(id).filter_map(|path| class(self.id(path)?));
        let (id, file, class) = class(id).or_else(|| mains.next().filter(|_| mains.next().is_none()))?;
        let mut loads = file.scan.facts.iter().filter(|fact| fact.kind == Kind::Package);
        if !LATE.contains(&package)
            && let Some(late) = loads.clone().find(|fact| LATE.contains(&file.str(fact)))
        {
            return Some((id, late.from, format!("\\usepackage{{{package}}}\n")));
        }
        let end = loads.next_back().unwrap_or(class).to as usize;
        let line = file.text[end..].find('\n').map_or(file.text.len(), |at| end + at) as u32;
        Some((id, line, format!("\n\\usepackage{{{package}}}")))
    }

    /// Whether the project contains something that may define a command in a way
    /// the scanner does not follow.
    fn can_define(&self, word: &str, id: FileId) -> bool {
        // `\newcounter{x}` makes `\thex`, and `\newif\ifx` makes `\xtrue`. A
        // package can make `\ifx` of `x`, as `iftex` does.
        let mut stems = vec![word.to_owned()];
        stems.extend(
            ["the", "end", "if", "listof"].iter().filter_map(|start| Some(word.strip_prefix(start)?.to_owned())),
        );
        stems.extend(["true", "false"].iter().filter_map(|end| Some(format!("if{}", word.strip_suffix(end)?))));
        stems.extend(
            ["name", "font", "autorefname", "format"].iter().filter_map(|end| Some(word.strip_suffix(end)?.to_owned())),
        );
        stems.retain(|stem| stem.len() > 1);
        let short = |stem: &String| hash(stem.as_bytes()) as u32;
        // `\DeclareNewFootnote{A}`
        if word.starts_with("footnote") && self.is_own("DeclareNewFootnote", id) {
            return true;
        }
        // Packages that put names together from parts nobody can guess.
        const MADE: &[(&str, &str)] = &[("xy", "twocell")];
        if MADE.iter().any(|(package, end)| word.ends_with(end) && self.loads(id, package)) {
            return true;
        }
        // Of the languages, only the ones that are loaded have these.
        if ["captions", "date", "extras", "noextras"]
            .iter()
            .any(|start| word.strip_prefix(start).is_some_and(|language| !language.is_empty()))
            && (self.loads(id, "babel") || self.loads(id, "polyglossia"))
        {
            return true;
        }
        // Nobody has to guess about a command whose package is known.
        let made =
            |reach: &Reach| !reach.lacks(short(&stems[0])) && stems[1..].iter().any(|stem| reach.mentions(short(stem)));
        if self.reaches(id).any(made) {
            return true;
        }
        let files = self.siblings(id).into_iter().filter_map(|id| self.file(id));
        files.filter(|file| file.kind != FileKind::Bib).any(|file| {
            let mut makes = file.makes.lock().unwrap_or_else(PoisonError::into_inner);
            *makes
                .entry(hash(word.as_bytes()))
                .or_insert_with(|| stems.iter().any(|stem| defines_somehow(&file.text, stem, stem == word)))
        })
    }

    fn nearest_environment(&self, name: &str, id: FileId) -> Option<String> {
        let mut best = Nearest::new(name);
        for file in self.siblings(id).into_iter().filter_map(|id| self.file(id)) {
            for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::EnvDef) {
                best.offer(&file.name(fact));
            }
        }
        for item in known().items.iter().filter(|item| item.nature.is_some() && self.loads(id, item.package)) {
            best.offer(item.name);
        }
        for file in self.reaches(id).flat_map(|reach| &reach.files) {
            for item in file.definitions.iter().filter(|item| item.environment) {
                best.offer(file.name(item));
            }
        }
        best.found
    }

    fn nearest_command(&self, word: &str, id: FileId) -> Option<String> {
        let mut best = Nearest::new(word);
        for file in self.siblings(id).into_iter().filter_map(|id| self.file(id)) {
            for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::Macro) {
                best.offer(file.str(fact));
            }
        }
        for item in known().items.iter().filter(|item| item.nature.is_none() && self.loads(id, item.package)) {
            best.offer(item.name);
        }
        for file in self.reaches(id).flat_map(|reach| &reach.files) {
            for item in file.definitions.iter().filter(|item| !item.environment) {
                best.offer(file.name(item));
            }
        }
        best.found
    }

    fn entries(&self, id: FileId, file: &File, config: &Config, out: &mut Vec<Diagnostic>) {
        let text = file.text.as_str();
        let entries = bib::entries(text);
        let part = |(start, end): (usize, usize)| &text[start..end];
        let place = |(start, end): (usize, usize)| (start as u32, end as u32);
        let runs = |rule: &str| find(rule).is_some_and(|rule| config.runs(rule));
        let titles = runs("title-capitalization");
        let encoding = runs("encoding-hints");
        let (mut defined, mut used) = (Vec::new(), HashSet::new());
        for entry in &entries {
            let kind = part(entry.kind);
            if kind.eq_ignore_ascii_case("string") {
                defined.extend(entry.fields.iter().map(|field| field.name));
            }
            for field in &entry.fields {
                for word in bib::names(part(field.correct(text))) {
                    used.insert(part((field.value.0 + word.0, field.value.0 + word.1)).to_ascii_lowercase());
                }
            }
        }
        // Another file of the document can define a string before this one.
        let siblings = |test: &dyn Fn(&File) -> bool| {
            let files = self.siblings(id).into_iter().filter(|&other| other != id);
            files.filter_map(|id| self.file(id)).filter(|file| file.kind == FileKind::Bib).any(test)
        };
        let mut known_strings: HashSet<String> = known().strings.iter().map(|name| (*name).to_owned()).collect();
        known_strings.extend(defined.iter().map(|&name| part(name).to_ascii_lowercase()));
        for &name in &defined {
            let lower = part(name).to_ascii_lowercase();
            if !used.contains(&lower) && !siblings(&|file| file.text.to_ascii_lowercase().contains(&lower)) {
                out.push(report("unused-string", place(name), format!("nothing uses the string `{}`", part(name))));
            }
        }
        // What only one of the two programs accepts.
        let judged = self.documents(id).iter().any(|&document| self.documents[document as usize].has_class);
        let biblatex = self.uses_biblatex(id);
        let bibtex = judged && !self.is_reading() && !biblatex;
        let mut small: HashMap<String, (usize, usize)> = HashMap::new();
        for entry in &entries {
            let kind = part(entry.kind);
            let special = ["string", "preamble", "comment"].iter().any(|name| kind.eq_ignore_ascii_case(name));
            // One that is never closed is reported already.
            if !special && entry.close < entry.to {
                for mistake in bib::mistakes(text, entry).into_iter().filter(|mistake| bibtex || !mistake.old) {
                    let mut found = report("broken-entry", place(mistake.place), mistake.message);
                    if let Some((title, (start, end), new)) = mistake.fix {
                        found = found.edit(title, vec![(start as u32, end as u32, new.to_owned())], true);
                    }
                    out.push(found);
                }
            }
            if !special
                && known().entry(kind).is_none()
                && let Some(near) = closest(kind, known().entries.iter().map(|entry| entry.name))
            {
                let found =
                    report("unknown-entry-type", place(entry.kind), format!("there is no type of entry `@{kind}`"));
                out.push(found.help(format!("did you mean `@{near}`?")).replace(near, false));
            }
            if bibtex && !special && entry.key.0 < entry.key.1 {
                let key = part(entry.key);
                match small.entry(key.to_ascii_lowercase()) {
                    Slot::Vacant(slot) => drop(slot.insert(entry.key)),
                    Slot::Occupied(slot) if part(*slot.get()) != key => {
                        let (start, end) = place(*slot.get());
                        let message = format!("BibTeX does not tell the key `{key}` from `{}`", part(*slot.get()));
                        let mut found = report("duplicate-entry", place(entry.key), message);
                        found.related = Some((id, start, end, "the first one"));
                        out.push(found);
                    }
                    Slot::Occupied(_) => {}
                }
            }
            for field in &entry.fields {
                for word in bib::names(part(field.correct(text))) {
                    let word = (field.value.0 + word.0, field.value.0 + word.1);
                    let name = part(word);
                    let lower = name.to_ascii_lowercase();
                    let elsewhere = |file: &File| {
                        let mut all = bib::entries(&file.text).into_iter();
                        all.any(|entry| {
                            let own = |range: (usize, usize)| &file.text[range.0..range.1];
                            own(entry.kind).eq_ignore_ascii_case("string")
                                && entry.fields.iter().any(|field| own(field.name).eq_ignore_ascii_case(name))
                        })
                    };
                    if !known_strings.contains(&lower) && !siblings(&elsewhere) {
                        out.push(report("undefined-string", place(word), format!("there is no string `{name}`")));
                        // Once is enough for a name.
                        known_strings.insert(lower);
                    }
                }
            }
            if entry.key.0 < entry.key.1 && entry.complete {
                self.entry(id, text, entry, kind, biblatex, out);
                for field in &entry.fields {
                    let value = bib::bare(part(field.value));
                    if titles && part(field.name).to_ascii_lowercase().ends_with("title") {
                        capitals(value, value.as_ptr() as usize - text.as_ptr() as usize, out);
                    }
                    if encoding && let Some((at, letter)) = value.char_indices().find(|(_, letter)| !letter.is_ascii())
                    {
                        let at = value.as_ptr() as usize - text.as_ptr() as usize + at;
                        let message = format!("BibTeX sorts `{letter}` wrongly; Biber does not");
                        out.push(report("encoding-hints", (at as u32, (at + letter.len_utf8()) as u32), message));
                    }
                }
            }
        }
    }

    fn entry(&self, id: FileId, text: &str, entry: &Entry, kind: &str, biblatex: bool, out: &mut Vec<Diagnostic>) {
        let part = |(start, end): (usize, usize)| &text[start..end];
        let place = |(start, end): (usize, usize)| (start as u32, end as u32);
        let has = |name: &str| entry.fields.iter().any(|field| part(field.name).eq_ignore_ascii_case(name));
        let known = known();
        if let Some(kind) = known.entry(kind)
            && !["crossref", "xref", "xdata"].iter().any(|name| has(name))
        {
            let missing: Vec<String> = kind
                .required
                .iter()
                .filter(|names| !names.iter().any(|name| has(name)))
                .map(|names| format!("`{}`", kind.fitting(names, biblatex).join("` or `")))
                .collect();
            if !missing.is_empty() {
                let message = format!("this `{}` has no {}", kind.name, missing.join(", "));
                out.push(report("missing-required-field", place(entry.key), message));
            }
        }
        for (index, field) in entry.fields.iter().enumerate() {
            let name = part(field.name);
            let first = entry.fields[..index].iter().find(|other| part(other.name).eq_ignore_ascii_case(name));
            // From the comma before it, so that the entry stays correct.
            let start = text[..field.name.0].rfind(',').unwrap_or(field.name.0);
            let removal = vec![(start as u32, field.value.1 as u32, String::new())];
            if let Some(first) = first {
                let mut found =
                    report("duplicate-field", place(field.name), format!("`{name}` is in this entry twice"));
                if part(first.value) == part(field.value) {
                    found = found.edit("Remove the second one", removal, true);
                }
                out.push(found);
            } else if bib::bare(part(field.value)).trim().is_empty() {
                let range = (field.name.0 as u32, field.value.1 as u32);
                out.push(report("empty-field", range, format!("`{name}` is empty")).edit("Remove it", removal, true));
            }
            let lower = name.to_ascii_lowercase();
            if known.fields.binary_search(&lower.as_str()).is_err()
                && let Some(near) = closest(&lower, known.fields.iter().copied())
                // `_note` and `xnote` are fields that somebody turned off.
                && !lower.contains(near)
                && !has(near)
            {
                let found = report("unknown-field", place(field.name), format!("there is no field `{name}`"));
                out.push(found.help(format!("did you mean `{near}`?")).replace(near, false));
            }
            if bib::LINKS.contains(&lower.as_str()) {
                let value = bib::bare(part(field.value));
                let shift = value.as_ptr() as usize - text.as_ptr() as usize;
                let mut at = 0;
                for name in value.split(',') {
                    let key = name.trim();
                    let start = shift + at + name.len() - name.trim_start().len();
                    at += name.len() + 1;
                    let judged = self.documents(id).iter().any(|&document| {
                        let document = &self.documents[document as usize];
                        document.has_class && document.whole(Space::Entry)
                    });
                    // BibTeX does not tell capitals from small letters.
                    let is_it =
                        |file: &File, fact: &Fact| fact.kind == Kind::Entry && file.str(fact).eq_ignore_ascii_case(key);
                    let has_it = |file: &File| file.scan.facts.iter().any(|fact| is_it(file, fact));
                    let known = self.defining(Space::Entry, hash(key.as_bytes()), id).next().is_some()
                        || self.siblings(id).into_iter().filter_map(|id| self.file(id)).any(has_it);
                    if judged && !key.is_empty() && !known {
                        let range = (start as u32, (start + key.len()) as u32);
                        out.push(report("undefined-entry", range, format!("the bibliography has no entry `{key}`")));
                    }
                }
            }
        }
    }
}

/// The arguments of commands that ask what is loaded, where a name can be one
/// of something that is not, and those of `\regex_match:nn`, which have no
/// commands in them.
fn guarded_parts(file: &File) -> Vec<Range<usize>> {
    let uses = &file.scan.uses;
    let mut out = Vec::new();
    for (index, &at) in uses.at.iter().enumerate() {
        let end = at as usize + 1 + usize::from(uses.len[index]);
        let word = &file.text[at as usize + 1..end];
        let small = word.to_ascii_lowercase();
        let asks = small.trim_start_matches('@').starts_with("if")
            && ["undef", "loaded", "later", "def", "exist"].iter().any(|part| small.contains(part));
        if !asks && !word.starts_with("regex_") {
            continue;
        }
        let bytes = file.text.as_bytes();
        let (mut at, mut depth, mut groups) = (end, 0usize, 0);
        while let Some(&byte) = bytes.get(at) {
            match byte {
                b'\\' if depth == 0 && groups > 0 => break,
                // `\ifdef\x{..}{..}`
                b'\\' if depth == 0 => {
                    at +=
                        bytes[at + 1..].iter().take_while(|byte| byte.is_ascii_alphabetic() || **byte == b'@').count();
                }
                b'\\' => at += 1,
                b'%' => at += file.text[at..].find('\n').unwrap_or(bytes.len() - at),
                b'{' => depth += 1,
                b'}' if depth == 0 => break,
                b'}' => {
                    depth -= 1;
                    groups += usize::from(depth == 0);
                    if groups == 3 {
                        break;
                    }
                }
                _ if depth == 0 && !byte.is_ascii_whitespace() => break,
                _ => {}
            }
            at += 1;
        }
        out.push(end..at);
    }
    out
}

/// Whether a text has a word where a command can get its name from. `whole` is
/// for the name itself, which is then also looked for as a command.
fn defines_somehow(text: &str, word: &str, whole: bool) -> bool {
    const DEFINERS: &[&str] = &[
        "new", "declare", "def", "let", "set", "macro", "foreach", "font", "read", "csname", "write", "provide",
        "undefine", "save",
    ];
    memmem::find_iter(text.as_bytes(), word).any(|at| {
        let (before, after) = (&text[..at], &text[at + word.len()..]);
        let letter = |letter: char| letter.is_ascii_alphabetic();
        if before.ends_with(letter) || after.starts_with(letter) {
            return false;
        }
        let Some(before) = before.strip_suffix('\\') else {
            // `{word}` and `\csname word\endcsname`, but not prose.
            let uses = before.ends_with("\\begin{") || before.ends_with("\\end{");
            return !uses && (before.ends_with(['{', ',', '=']) || before.ends_with("name "));
        };
        if !whole {
            return true;
        }
        let before = before.trim_end_matches([' ', '{', '*']);
        // Its name was in the argument before.
        if before.ends_with('}') {
            return false;
        }
        let start = before.rfind('\\').map_or(before.len(), |at| at + 1);
        let command = before[start..].split(['[', '{', ' ']).next().unwrap_or_default();
        let command = command.to_ascii_lowercase();
        before.ends_with(['=', '/'])
            || after.trim_start().starts_with('=')
            || before.ends_with(" as")
            || !matches!(&*command, "newpage" | "newline") && DEFINERS.iter().any(|part| command.contains(part))
    })
}

/// `DNA` or `iPhone` outside of braces.
fn capitals(title: &str, shift: usize, out: &mut Vec<Diagnostic>) {
    let mut depth = 0usize;
    let mut start = 0;
    let bytes = title.as_bytes();
    for at in 0..=bytes.len() {
        let byte = bytes.get(at).copied().unwrap_or(b' ');
        if byte.is_ascii_alphanumeric() || !byte.is_ascii() {
            continue;
        }
        let word = title.get(start..at).unwrap_or_default();
        let upper = word.bytes().filter(u8::is_ascii_uppercase).count();
        let inner = word.bytes().skip(1).any(|byte| byte.is_ascii_uppercase());
        let name = word.starts_with("Mc") || word.starts_with("Mac") || word.starts_with("De");
        if depth == 0 && inner && upper > 0 && !name && !title[..start].ends_with('\\') {
            let range = ((shift + start) as u32, (shift + at) as u32);
            let found = report("title-capitalization", range, format!("some styles print `{word}` in small letters"));
            out.push(found.replace(format!("{{{word}}}"), false));
        }
        match byte {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        start = at + 1;
    }
}

/// Searches for the name that is closest to a misspelled one.
pub struct Nearest<'a> {
    name: &'a str,
    limit: usize,
    pub found: Option<String>,
}

impl<'a> Nearest<'a> {
    pub fn new(name: &'a str) -> Self {
        Self { name, limit: (name.len() / 4).min(3), found: None }
    }

    pub fn offer(&mut self, other: &str) {
        if self.limit > 0
            && self.name.len().abs_diff(other.len()) <= self.limit
            && let Some(found) = distance(self.name.as_bytes(), other.as_bytes(), self.limit)
        {
            self.limit = found.saturating_sub(1);
            self.found = Some(other.to_owned());
        }
    }
}

pub fn closest<'a>(name: &str, names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut search = Nearest::new(name);
    let mut found = None;
    for other in names {
        let limit = search.limit;
        search.offer(other);
        if search.limit < limit || limit > 0 && search.found.as_deref() == Some(other) {
            found = Some(other);
        }
    }
    found
}

/// Edits between two names, counting a swap of neighbours as one, or `None`
/// if there are more than `limit`.
fn distance(a: &[u8], b: &[u8], limit: usize) -> Option<usize> {
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for (row, &x) in a.iter().enumerate() {
        let mut next = vec![row + 1];
        for (column, &y) in b.iter().enumerate() {
            let mut cost = (last[column] + usize::from(!x.eq_ignore_ascii_case(&y)))
                .min(last[column + 1] + 1)
                .min(next[column] + 1);
            if row > 0 && column > 0 && x == b[column - 1] && a[row - 1] == y {
                cost = cost.min(before[column - 1] + 1);
            }
            next.push(cost);
        }
        if next.iter().min().is_some_and(|&least| least > limit) {
            return None;
        }
        before = std::mem::replace(&mut last, next);
    }
    last.last().copied().filter(|&found| found <= limit)
}
