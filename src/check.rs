//! Everything that is reported about a file. Checks of its text alone are in
//! `rules.rs`; here are those that need the other files of its documents.
use crate::bib::{self, Entry};
use crate::config::Config;
use crate::dtx;
use crate::hash::hash;
use crate::known::known;
use crate::library::Depth;
use crate::project::{File, FileId, FileKind, Project, Space, load_key};
use crate::rules::{self, Diagnostic, Page, RULES, find, report};
use crate::scan::{Fact, Fault, Kind};
use crate::silence::Silence;
use crate::tokens::{Tokens, tokens};
use memchr::memmem;
use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;

/// Labels that packages define.
const PROVIDED: &[&str] = &["LastPage", "VeryLastPage", "TotPages"];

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
            if file.kind != FileKind::Source && find("unknown-command").is_some_and(|rule| config.runs(rule)) {
                self.check_commands(id, file, &mut out);
            }
            if RULES.iter().any(|rule| rule.tokens && config.runs(rule)) {
                let own = |name: &str| self.is_own(name, id);
                let habits = self.habits(id);
                let loads = |package: &str| self.loads(id, package);
                let extension = file.path.extension().and_then(|end| end.to_str());
                let page = Page {
                    tokens: &self.tokens(file),
                    scan: &file.scan,
                    package: extension.filter(|end| matches!(*end, "sty" | "cls")).unwrap_or_default(),
                    own: &own,
                    loads: &loads,
                    quotes: habits.quotes,
                    wide: !habits.narrow,
                };
                out.extend(rules::check(&page));
            }
        }
        let silence = Silence::read(&file.text, &file.scan, file.kind == FileKind::Bib);
        if let Some(silence) = silence {
            out.retain(|found| !silence.hides(found));
            out.extend(silence.inert);
        }
        // Documentation shows names of a package as they are.
        out.retain(|found| found.code != "makeat-macro" || file.kind != FileKind::Source);
        out.retain(|found| found.code == "parse" || find(found.code).is_some_and(|rule| config.runs(rule)));
        out.sort_by_key(|found| (found.start, found.end));
        out
    }

    /// The edits of all fixes that can be made at once, in ascending order.
    pub fn fixes(&self, id: FileId, unsafe_too: bool) -> Vec<(u32, u32, String)> {
        let found = self.diagnostics(id);
        let fixes = found.iter().filter_map(|found| found.fix.as_ref());
        let mut out: Vec<(u32, u32, String)> = Vec::new();
        for fix in fixes.filter(|fix| fix.safe || unsafe_too) {
            // Two edits in one place depend on each other. The next round has
            // the second one, if it still applies.
            let free = fix.edits.iter().all(|(start, end, _)| out.iter().all(|(from, to, _)| end < from || to < start));
            if free {
                out.extend(fix.edits.iter().cloned());
            }
        }
        out.sort_unstable();
        out
    }

    /// Whether the project defines a command or environment that `id` can use.
    pub fn is_own(&self, name: &str, id: FileId) -> bool {
        let name = hash(name.as_bytes());
        [Space::Macro, Space::Environment].iter().any(|&space| self.defining(space, name, id).next().is_some())
    }

    fn structure(&self, id: FileId, file: &File, out: &mut Vec<Diagnostic>) {
        for problem in &file.scan.problems {
            let part = |(start, end): (u32, u32)| file.text.get(start as usize..end as usize).unwrap_or_default();
            let name = part((problem.start, problem.end));
            let other = problem.other.map(part).unwrap_or_default();
            let (message, related) = match problem.fault {
                Fault::ExtraBrace => ("`}` without an opening `{`".to_owned(), ""),
                Fault::OpenBrace => ("`{` is never closed".to_owned(), "the enclosing environment ends here"),
                Fault::ExtraEnd => (format!("`\\end{{{name}}}` without a `\\begin{{{name}}}`"), ""),
                Fault::OpenEnvironment => {
                    (format!("`\\begin{{{name}}}` is never closed"), "the enclosing environment ends here")
                }
                Fault::WrongEnd => (format!("`\\end{{{name}}}` closes `\\begin{{{other}}}`"), "opened here"),
                Fault::OpenVerbatim => (format!("`\\begin{{{name}}}` has no `\\end{{{name}}}`"), ""),
                Fault::OpenVerb => (format!("this `\\verb` needs a second `{name}` in the same line"), ""),
                Fault::OpenEntry => (format!("`{name}` entry is never closed"), ""),
            };
            let mut place = (problem.start, problem.end);
            if matches!(problem.fault, Fault::ExtraEnd | Fault::OpenEnvironment) {
                // All of `\begin{x}`, so that its repair is offered anywhere in it.
                place.0 = file.text[..place.0 as usize].rfind('\\').map_or(place.0, |at| at as u32);
                place.1 += u32::from(file.text[place.1 as usize..].starts_with('}'));
            }
            let mut found = report("parse", place, message);
            found.related = problem.other.map(|(start, end)| (id, start, end, related));
            if problem.fault == Fault::WrongEnd {
                found = found.replace(other, false);
            }
            if problem.fault == Fault::OpenEnvironment {
                // Before the end of what is around it, on a line of its own. An
                // empty line above it would end a formula.
                let outer = problem.other.and_then(|(start, _)| file.text[..start as usize].rfind("\\end"));
                let at = outer.unwrap_or(file.text.len());
                let last = file.text[..at].trim_end().len();
                let begin = file.text[..problem.start as usize].rfind('\n').map_or(0, |line| line + 1);
                let blank = &file.text[begin..];
                let blank = &blank[..blank.len() - blank.trim_start_matches([' ', '\t']).len()];
                let (at, new) = match file.text[last..at].find('\n') {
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
        for (index, fact) in file.scan.facts.iter().enumerate() {
            let name = file.str(fact);
            match fact.kind {
                Kind::Input | Kind::Bib if missing && self.missing.contains(&(id, load_key(file, index))) => {
                    out.push(report("missing-file", range(fact), format!("file `{name}` was not found")));
                }
                Kind::Package | Kind::Class if missing && self.missing.contains(&(id, load_key(file, index))) => {
                    let place = if installed.is_catalog() { "in TeX Live" } else { "installed" };
                    let ending = if fact.kind == Kind::Class { "cls" } else { "sty" };
                    let message = format!("`{name}` is not {place}, and there is no `{name}.{ending}` here");
                    let mut found = report("unknown-package", range(fact), message);
                    if self.in_tex_live(fact.kind, name) {
                        found.message = format!("`{name}` is part of TeX Live, but it is not installed here");
                        out.push(found);
                        continue;
                    }
                    let packages = &known().packages;
                    // Among all packages, there is one close to anything.
                    if !packages.contains(&name)
                        && let Some(near) = closest(name, packages.iter().copied())
                    {
                        found.message.push_str(&format!("; did you mean `{near}`?"));
                        found = found.replace(near, false);
                    }
                    out.push(found);
                }
                Kind::Package if options => self.options(file, index, out),
                _ => {}
            }
        }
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
                let message = format!("`{}` has no option `{name}`", file.str(fact));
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
        // Glossaries can come from other programs, such as bib2gls.
        let mut terms_exist = None;
        let mut guesses = 0;
        for fact in &file.scan.facts {
            let (space, code, what) = match fact.kind {
                Kind::Label => (Space::Label, "duplicate-label", "label"),
                Kind::Entry => (Space::Entry, "duplicate-key", "bibliography key"),
                Kind::Ref if labels && !PROVIDED.contains(&file.str(fact)) => (Space::Label, "undefined-ref", "label"),
                Kind::Cite if cites => (Space::Entry, "undefined-citation", "bibliography key"),
                Kind::Gloss if terms => {
                    let exist = *terms_exist.get_or_insert_with(|| {
                        let mut files = self.siblings(id).into_iter().filter_map(|id| self.file(id));
                        files.any(|file| file.scan.facts.iter().any(|fact| fact.kind == Kind::Term))
                    });
                    if !exist {
                        continue;
                    }
                    (Space::Term, "undefined-term", "term")
                }
                _ => continue,
            };
            let name = &*file.name(fact);
            if matches!(fact.kind, Kind::Label | Kind::Entry) {
                if self.defining(space, fact.hash, id).nth(1).is_some()
                    && let Some((other, first)) = self.definitions(space, fact.hash, id).next()
                    && (other, first.start) != (id, fact.start)
                {
                    let mut found = report(code, range(fact), format!("{what} `{name}` is defined more than once"));
                    found.related = Some((other, first.start, first.end, "first defined here"));
                    out.push(found);
                } else if fact.kind == Kind::Label && unreferenced && !self.is_used(space, fact.hash, id) {
                    out.push(report("unreferenced-label", range(fact), format!("nothing refers to `{name}`")));
                } else if fact.kind == Kind::Entry
                    && unused
                    && fact.level == 0
                    && !keys_of(file, fact).any(|key| self.is_used(space, key, id))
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
            // Comparing with every name is only affordable for some.
            guesses += 1;
            let near = if guesses <= 20 { self.nearest(space, name, id) } else { None };
            let hint = near.as_ref().map(|near| format!("; did you mean `{near}`?"));
            let message = format!("{what} `{name}` is not defined{}", hint.unwrap_or_default());
            let mut found = report(code, range(fact), message);
            let (prefix, suffix) = file.affixes(fact.start).unwrap_or_default();
            if let Some(new) = near.and_then(|near| Some(near.strip_prefix(prefix)?.strip_suffix(suffix)?.to_owned())) {
                found = found.replace(new, false);
            }
            out.push(found);
        }
    }

    fn is_used(&self, space: Space, name: u64, id: FileId) -> bool {
        let key = space.key(name);
        // Another document can use it behind a prefix, or all entries at once.
        let linked = self.documents(id).iter().any(|&document| self.reached_from(document).next().is_some());
        linked
            || self
                .siblings(id)
                .into_iter()
                .filter_map(|id| self.file(id))
                .any(|file| file.uses(key) || space == Space::Entry && file.text.contains("\\nocite{*}"))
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

    /// Commands that nothing loaded has a word for.
    fn check_commands(&self, id: FileId, file: &File, out: &mut Vec<Diagnostic>) {
        let documents = self.documents(id).iter().map(|&document| &self.documents[document as usize]);
        let judges: Vec<_> = documents.filter(|document| document.has_class).collect();
        let whole = |document: &&crate::project::Document| !document.lacking && !document.incomplete;
        let depth = judges.iter().map(|document| document.reach.depth).min().unwrap_or_default();
        if depth == Depth::Exists || !judges.iter().all(whole) {
            return;
        }
        let uses = &file.scan.uses;
        let mut reports: HashMap<&str, Option<Diagnostic>> = HashMap::new();
        for (index, &short) in uses.hash.iter().enumerate() {
            if judges.iter().any(|document| document.reach.mentions(short)) {
                continue;
            }
            let start = uses.at[index] as usize + 1;
            let end = start + usize::from(uses.len[index]);
            let word = &file.text[start..end];
            // `\csname x\endcsname` may be about a name that does not exist.
            if !file.text[..start].ends_with('\\')
                || !(2..60).contains(&word.len())
                || !word.bytes().all(|byte| byte.is_ascii_alphabetic())
            {
                continue;
            }
            let guess = reports.len() < 20;
            let found = reports.entry(word).or_insert_with(|| self.unknown_command(id, word, guess));
            if let Some(mut found) = found.clone() {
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
        let place = (0, 1);
        let Some(package) = packages.next() else {
            let near = if guess { self.nearest_command(word, id) } else { None };
            return Some(match near {
                Some(near) => {
                    let message = format!("`\\{word}` is not defined; did you mean `\\{near}`?");
                    report("unknown-command", place, message).replace(format!("\\{near}"), false)
                }
                None => report("unknown-command", place, format!("`\\{word}` is not defined")),
            });
        };
        let found = report("unknown-command", place, format!("`\\{word}` needs the package `{package}`"));
        Some(match self.load_edit(id, package) {
            Some((line, new)) => found.edit(&format!("Load {package}"), vec![(line, line, new)], false),
            None => found,
        })
    }

    /// Where a file with a preamble loads one more package.
    pub fn load_edit(&self, id: FileId, package: &str) -> Option<(u32, String)> {
        let file = self.file(id)?;
        let class = file.scan.facts.iter().find(|fact| fact.kind == Kind::Class)?;
        let last = file.scan.facts.iter().rfind(|fact| fact.kind == Kind::Package);
        let end = last.unwrap_or(class).to as usize;
        let line = file.text[end..].find('\n').map_or(file.text.len(), |at| end + at) as u32;
        Some((line, format!("\n\\usepackage{{{package}}}")))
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
        // Packages that put names together from parts nobody can guess.
        const MADE: &[(&str, &str)] = &[("xy", "twocell")];
        if MADE.iter().any(|(package, end)| word.ends_with(end) && self.loads(id, package)) {
            return true;
        }
        if stems[1..].iter().any(|stem| self.reaches(id).any(|reach| reach.mentions(short(stem)))) {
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
                for word in strings(part(field.value)) {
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
        for entry in &entries {
            let kind = part(entry.kind);
            for field in &entry.fields {
                for word in strings(part(field.value)) {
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
                        out.push(report(
                            "undefined-string",
                            place(word),
                            format!("the string `{name}` is not defined"),
                        ));
                        // Once is enough for a name.
                        known_strings.insert(lower);
                    }
                }
            }
            if entry.key.0 < entry.key.1 && entry.complete {
                self.entry(id, text, entry, kind, out);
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

    fn entry(&self, id: FileId, text: &str, entry: &Entry, kind: &str, out: &mut Vec<Diagnostic>) {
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
                .map(|names| format!("`{}`", names.join("` or `")))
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
                let message = format!("`{name}` is not a field; did you mean `{near}`?");
                out.push(report("unknown-field", place(field.name), message).replace(near, false));
            }
            if matches!(lower.as_str(), "crossref" | "xref" | "xdata" | "related" | "entryset") {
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
                    let known = self.defining(Space::Entry, hash(key.as_bytes()), id).next().is_some()
                        // BibTeX does not tell capitals from small letters.
                        || self.nearest(Space::Entry, key, id).is_some_and(|near| near.eq_ignore_ascii_case(key));
                    if judged && !key.is_empty() && !known {
                        let range = (start as u32, (start + key.len()) as u32);
                        out.push(report("undefined-entry", range, format!("there is no entry `{key}`")));
                    }
                }
            }
        }
    }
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
            return before.ends_with(['{', ',', '=']) || before.ends_with("name ");
        };
        if !whole {
            return true;
        }
        let before = before.trim_end_matches([' ', '{', '*']);
        let start = before.rfind('\\').map_or(before.len(), |at| at + 1);
        let command = before[start..].split(['[', '{', ' ']).next().unwrap_or_default();
        let command = command.to_ascii_lowercase();
        before.ends_with(['=', '/'])
            || after.trim_start().starts_with('=')
            || before.ends_with(" as")
            || DEFINERS.iter().any(|part| command.contains(part))
    })
}

/// The names of strings in a value such as `jan # "~1"`.
fn strings(value: &str) -> impl Iterator<Item = (usize, usize)> {
    let bytes = value.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        let (mut depth, mut quoted) = (0usize, false);
        while at < bytes.len() {
            match bytes[at] {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                b'"' if depth == 0 => quoted = !quoted,
                byte if depth == 0 && !quoted && (byte.is_ascii_alphabetic()) => {
                    let start = at;
                    while at < bytes.len() && !bytes[at].is_ascii_whitespace() && !b"#,{}\"".contains(&bytes[at]) {
                        at += 1;
                    }
                    return Some((start, at));
                }
                _ => {}
            }
            at += 1;
        }
        None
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
