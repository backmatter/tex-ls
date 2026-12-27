//! Questions about a project. All of them work by name as well as by position,
//! because an agent knows what a thing is called but not in which column it is.
use crate::bib;
use crate::complete::{Completion, Source};
use crate::hash::hash;
use crate::known::{Nature, known};
use crate::project::{File, FileId, FileKind, Project, Space};
use crate::scan::{Fact, Kind, MADE};
use crate::text::{group, is_escaped};
use crate::words::{Alone, words};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::PoisonError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Site {
    pub file: FileId,
    pub start: u32,
    pub end: u32,
    pub definition: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name {
    pub space: Space,
    pub hash: u64,
    pub file: FileId,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol<'a> {
    pub file: FileId,
    pub name: Cow<'a, str>,
    pub kind: Kind,
    pub detail: String,
    pub start: u32,
    pub end: u32,
    pub from: u32,
    pub to: u32,
    pub children: Vec<Symbol<'a>>,
}

const FLOATS: &[&str] = &[
    "figure",
    "figure*",
    "table",
    "table*",
    "algorithm",
    "algorithm*",
    "listing",
    "listing*",
    "wrapfigure",
    "wraptable",
    "sidewaysfigure",
    "sidewaystable",
];

/// What an outline contains.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outline {
    pub sections: bool,
    pub frames: bool,
    pub floats: bool,
    pub theorems: bool,
    pub labels: bool,
    pub macros: bool,
    pub environments: bool,
    pub labelled_equations: bool,
    pub unlabelled_equations: bool,
    pub items: bool,
    /// Titles for environments that are not part of it otherwise.
    pub names: HashMap<String, String>,
}

impl Default for Outline {
    fn default() -> Self {
        Self {
            sections: true,
            frames: true,
            floats: true,
            theorems: true,
            labels: true,
            macros: true,
            environments: true,
            labelled_equations: true,
            unlabelled_equations: false,
            items: false,
            names: HashMap::new(),
        }
    }
}

const FROM_ANOTHER: &str = "this name is made from another one, which has to be renamed instead";

fn squash(text: &str, limit: usize) -> String {
    let mut out = String::with_capacity(text.len().min(limit + 4));
    squash_into(&mut out, text, limit, false);
    out
}

/// The inside of the environment that a fact begins.
pub(crate) fn body(file: &File, begin: usize) -> (usize, usize) {
    let mut depth = 0usize;
    for fact in &file.scan.facts[begin + 1..] {
        match fact.kind {
            Kind::Begin => depth += 1,
            Kind::End if depth > 0 => depth -= 1,
            Kind::End => return (file.scan.facts[begin].to as usize, fact.from as usize),
            _ => {}
        }
    }
    (file.scan.facts[begin].to as usize, file.text.len())
}

/// The caption inside of the environment that a fact begins, and not that of a
/// part of it, unless only a part has one.
pub(crate) fn caption(file: &File, begin: usize) -> Option<&str> {
    let (start, end) = body(file, begin);
    let text = file.text.get(start..end)?;
    let captions = || {
        let found = text.match_indices("\\caption").map(|(at, _)| at);
        found.filter(|at| text[at + 8..].trim_start_matches('*').trim_start().starts_with(['{', '[']))
    };
    let is_part = |at: &usize| {
        let place = (start + at) as u32;
        let before = file.scan.facts[begin + 1..].iter().take_while(|fact| fact.start < place);
        before.fold(0i32, |depth, fact| depth + i32::from(fact.kind == Kind::Begin) - i32::from(fact.kind == Kind::End))
            > 0
    };
    let at = captions().find(|at| !is_part(at)).or_else(|| captions().next())?;
    let mut rest = text[at + 8..].trim_start_matches('*').trim_start();
    if rest.starts_with('[') {
        rest = &rest[rest.find(']')? + 1..];
    }
    group(rest.trim_start()).map(|(caption, _)| caption)
}

/// Whether squashing would leave the text as it is.
fn is_simple(text: &str, limit: usize, unbrace: bool) -> bool {
    let mut last = 0;
    let mut simple = text.len() <= limit;
    for &byte in text.as_bytes() {
        simple &= byte >= b' ' && (byte != b' ' || last != b' ') && !(unbrace && matches!(byte, b'{' | b'}'));
        last = byte;
    }
    simple
}

/// Joins the words of a text by single spaces, up to a length.
pub(crate) fn squash_into(out: &mut String, text: &str, limit: usize, unbrace: bool) {
    let start = out.len();
    if is_simple(text, limit, unbrace) {
        out.push_str(text.trim_ascii());
        return;
    }
    for word in text.split_whitespace() {
        if out.len() - start + word.len() > limit {
            out.push('…');
            break;
        }
        if out.len() > start {
            out.push(' ');
        }
        if unbrace && word.contains(['{', '}']) {
            out.extend(word.chars().filter(|character| !matches!(character, '{' | '}')));
        } else {
            out.push_str(word);
        }
    }
}

impl Project {
    /// The name under the cursor. A cursor right after a name still selects it.
    pub fn name_at(&self, id: FileId, offset: usize) -> Option<Name> {
        let file = self.file(id)?;
        let offset = offset as u32;
        // Names overlap when one is inside a title. No title has more in it.
        let before = file.scan.facts.partition_point(|fact| fact.start <= offset);
        let facts = file.scan.facts[..before].iter().rev().take(64);
        let facts = facts.filter(|fact| offset <= fact.end);
        let named = facts
            .filter_map(|fact| Some((Space::named_by(fact.kind)?, fact)))
            .min_by_key(|(_, fact)| (fact.kind == Kind::Macro && fact.level == MADE, fact.end - fact.start));
        if let Some((space, fact)) = named {
            return Some(Name { space, hash: fact.hash, file: id, start: fact.start, end: fact.end });
        }
        if file.kind == FileKind::Bib {
            let bytes = file.text.as_bytes();
            let word = |byte: &&u8| byte.is_ascii_alphabetic();
            let start = offset as usize - bytes[..offset as usize].iter().rev().take_while(word).count();
            if file.text[..start].ends_with('\\') && bytes.get(start).is_some_and(u8::is_ascii_alphabetic) {
                let end = start + bytes[start..].iter().take_while(word).count();
                let (hash, start, end) = (hash(&bytes[start..end]), start as u32, end as u32);
                return Some(Name { space: Space::Macro, hash, file: id, start, end });
            }
            let near = |found: &bib::Mention| found.start as u32 <= offset && offset <= found.end as u32;
            let found = bib::mentions(&file.text).into_iter().find(near)?;
            let word = file.text[found.start..found.end].to_ascii_lowercase();
            let (start, end) = (found.start as u32, found.end as u32);
            return Some(Name { space: Space::String, hash: hash(word.as_bytes()), file: id, start, end });
        }
        let uses = &file.scan.uses;
        let index = uses.at.partition_point(|&at| at <= offset).checked_sub(1)?;
        let start = uses.at[index] + 1;
        let end = start + u32::from(uses.len[index]);
        let word = file.text.get(start as usize..end as usize)?;
        (offset <= end).then(|| Name { space: Space::Macro, hash: hash(word.as_bytes()), file: id, start, end })
    }

    /// Resolves what a person would type: `sec:intro`, `knuth84` or `\norm`.
    pub fn name_of(&self, spelling: &str) -> Vec<Name> {
        let (word, spaces) = match spelling.strip_prefix('\\') {
            Some(word) => (word, &[Space::Macro][..]),
            None => (spelling, &[Space::Label, Space::Entry, Space::Environment, Space::Term, Space::Counter][..]),
        };
        let wanted = hash(word.as_bytes());
        let mut found: Vec<(Name, Option<Site>)> = Vec::new();
        for (id, file) in self.files() {
            for fact in file.scan.facts.iter().filter(|fact| fact.hash == wanted) {
                // A name that is only used still has uses to show.
                let Some(space) = Space::named_by(fact.kind).filter(|space| spaces.contains(space)) else {
                    continue;
                };
                if found.iter().any(|(name, _)| name.space == space && self.share(name.file, id)) {
                    continue;
                }
                let name = Name { space, hash: wanted, file: id, start: fact.start, end: fact.end };
                let definition = self.definition(&name).into_iter().next();
                if definition.is_none() || !found.iter().any(|(_, known)| *known == definition) {
                    found.push((name, definition));
                }
            }
        }
        if found.is_empty() && !spelling.starts_with('\\') {
            let same = |found: &bib::Mention, text: &str| text[found.start..found.end].eq_ignore_ascii_case(word);
            return self
                .files()
                .filter(|(_, file)| file.kind == FileKind::Bib)
                .find_map(|(id, file)| {
                    let found = bib::mentions(&file.text).into_iter().find(|found| same(found, &file.text))?;
                    self.name_at(id, found.start)
                })
                .into_iter()
                .collect();
        }
        found.into_iter().map(|(name, _)| name).collect()
    }

    /// Where the bibliographies next to a file have a string, in any spelling.
    fn strings(&self, id: FileId, word: &str) -> Vec<Site> {
        let mut out = Vec::new();
        for id in self.siblings(id) {
            let Some(file) = self.file(id).filter(|file| file.kind == FileKind::Bib) else { continue };
            for found in bib::mentions(&file.text) {
                if file.text[found.start..found.end].eq_ignore_ascii_case(word) {
                    let (start, end) = (found.start as u32, found.end as u32);
                    out.push(Site { file: id, start, end, definition: found.value.is_some() });
                }
            }
        }
        out.sort_unstable();
        out
    }

    /// What a string stands for.
    pub(crate) fn string_value(&self, site: &Site) -> Option<&str> {
        let text = &self.file(site.file)?.text;
        let found = bib::mentions(text).into_iter().find(|found| found.start as u32 == site.start)?;
        found.value.map(|(start, end)| &text[start..end])
    }

    /// The text of a name without a prefix that leads to another document, and
    /// the file to look for its definition from.
    pub(crate) fn resolved(&self, name: &Name) -> (String, FileId) {
        let file = self.file(name.file);
        let made = |file: &'_ File| {
            file.scan
                .made
                .iter()
                .find(|made| name.space == Space::Macro && (made.0, made.1) == (name.start, name.hash))
                .map(|made| made.2.clone())
        };
        let word = file
            .map(|file| made(file).map_or_else(|| file.name_in(name.start, name.end), Cow::Owned))
            .unwrap_or_default();
        let (from, prefix) = self.resolve(name.space, &word, name.file);
        (word[prefix..].to_owned(), from)
    }

    /// The loop that defines the macro here, and where the loop does it.
    fn loop_of(&self, name: &Name) -> Option<&Fact> {
        let facts = &self.file(name.file)?.scan.facts;
        let around = |fact: &&Fact| {
            fact.kind == Kind::Local && fact.hash == name.hash && fact.from <= name.start && name.end <= fact.to
        };
        facts.iter().rfind(around).filter(|_| name.space == Space::Macro)
    }

    pub fn definition(&self, name: &Name) -> Vec<Site> {
        if let Some(fact) = self.loop_of(name) {
            return vec![Site { file: name.file, start: fact.start, end: fact.end, definition: true }];
        }
        let (word, from) = self.resolved(name);
        if name.space == Space::String {
            let mut sites = self.strings(from, &word);
            sites.retain(|site| site.definition);
            return sites;
        }
        self.definitions(name.space, hash(word.as_bytes()), from)
            .map(|(file, fact)| Site { file, start: fact.start, end: fact.end, definition: true })
            .collect()
    }

    /// Uses in the documents that contain a definition, and in documents that
    /// link to them.
    pub fn references(&self, name: &Name) -> Vec<Site> {
        self.sites(name, false)
    }

    /// With `closed`, follows files shared between documents until the result
    /// contains everything that has to keep the same name.
    fn sites(&self, name: &Name, closed: bool) -> Vec<Site> {
        let (word, from) = self.resolved(name);
        if name.space == Space::String {
            return self.strings(from, &word);
        }
        let key = hash(word.as_bytes());
        if let Some(fact) = self.loop_of(name) {
            let mut sites = Vec::new();
            self.sites_in(name.file, name.space, key, &word, 0, &mut sites);
            sites.retain(|site| fact.from <= site.start && site.end <= fact.to);
            for site in &mut sites {
                site.definition = site.start == fact.start;
            }
            return sites;
        }
        let mut fresh: Vec<FileId> = self.defining(name.space, key, from).collect();
        if fresh.is_empty() {
            fresh.push(from);
        }
        let (mut sites, mut documents) = (Vec::new(), Vec::new());
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = fresh.pop() {
            for &document in self.documents(id) {
                if documents.contains(&document) {
                    continue;
                }
                documents.push(document);
                for &id in self.document_files(document) {
                    let before = sites.len();
                    if seen.insert(id) {
                        self.sites_in(id, name.space, key, &word, 0, &mut sites);
                    }
                    if closed && sites.len() > before {
                        fresh.push(id);
                    }
                }
            }
        }
        if matches!(name.space, Space::Label | Space::Entry) {
            for &document in &documents {
                for (prefix, files) in self.reached_from(document) {
                    let word = format!("{prefix}{word}");
                    let key = hash(word.as_bytes());
                    for id in files {
                        if !(prefix.is_empty() && seen.contains(&id))
                            && self.defining(name.space, key, id).next().is_none()
                        {
                            self.sites_in(id, name.space, key, &word, prefix.len() as u32, &mut sites);
                        }
                    }
                }
            }
        }
        // A definition is listed once, although its command word is a use too.
        sites.sort_unstable_by_key(|site| (site.file, site.start, !site.definition));
        sites.dedup_by_key(|site| (site.file, site.start));
        sites
    }

    fn sites_in(&self, id: FileId, space: Space, key: u64, word: &str, skip: u32, sites: &mut Vec<Site>) {
        let Some(file) = self.file(id) else { return };
        if file.mentions(space, key) {
            for fact in file.scan.facts.iter().filter(|fact| fact.hash == key) {
                if Space::named_by(fact.kind) == Some(space) {
                    let definition = Space::defined_by(fact.kind).is_some();
                    // The prefix of another document can be part of a wrapper.
                    let skip =
                        skip.saturating_sub(file.affixes(fact.start).map_or(0, |(prefix, _)| prefix.len() as u32));
                    sites.push(Site { file: id, start: fact.start + skip, end: fact.end, definition });
                }
            }
        }
        if space == Space::Macro && file.kind == FileKind::Bib {
            let ends = |end: usize| !file.text.as_bytes().get(end).is_some_and(u8::is_ascii_alphabetic);
            for (at, _) in file.text.match_indices(&format!("\\{word}")) {
                let end = at + 1 + word.len();
                if ends(end) && !is_escaped(file.text.as_bytes(), at) {
                    sites.push(Site { file: id, start: at as u32 + 1, end: end as u32, definition: false });
                }
            }
        } else if space == Space::Macro {
            let uses = &file.scan.uses;
            for (index, _) in uses.hash.iter().enumerate().filter(|(_, short)| **short == key as u32) {
                let start = uses.at[index] + 1;
                let end = start + word.len() as u32;
                let same = file.text.get(start as usize..end as usize) == Some(word);
                if same && uses.len[index] as usize == word.len().min(255) {
                    sites.push(Site { file: id, start, end, definition: false });
                }
            }
        }
    }

    /// Whether LaTeX or a package has a name already, and where.
    fn taken(&self, id: FileId, space: Space, name: &str) -> Option<String> {
        let own = [Space::Macro, Space::Environment];
        if !own.contains(&space) {
            return None;
        }
        // An environment is a command as well.
        let key = hash(name.as_bytes());
        if own.iter().any(|&space| self.defining(space, key, id).next().is_some()) {
            return Some("in this project".to_owned());
        }
        let known = known();
        let mut items = known.commands(key).chain(known.environments(key));
        if let Some(item) = items.find(|item| self.loads(id, item.package)) {
            let package = if item.package.is_empty() { "LaTeX" } else { item.package };
            return Some(format!("in {package}"));
        }
        // LaTeX only uses these within its own files.
        const LOCAL: &str = "E I T x Ll Lt Lu Pe Pf body dec euc hang load next parse proclaim reserved temp zap";
        if LOCAL.split(' ').any(|local| local == name)
            && let mut found = self.reaches(id).flat_map(|reach| reach.find_all(name, space == Space::Environment))
            && found.all(|(file, _)| file.file_name() == crate::library::KERNEL)
        {
            return None;
        }
        let format = crate::catalog::summary(crate::library::KERNEL)?;
        if format.definitions.iter().any(|item| format.name(item) == name) {
            return Some("in LaTeX".to_owned());
        }
        let mut found =
            own.iter().filter_map(|&space| self.installed_definition(id, name, space == Space::Environment));
        found.next().map(|(file, _)| format!("in {}", file.file_name()))
    }

    /// The whole name for what somebody typed over the text of `name`: in
    /// `\figref{x}`, an editor shows `x` and not `fig:x`.
    pub fn completed<'a>(&self, name: &Name, new: &'a str) -> Cow<'a, str> {
        match self.file(name.file).and_then(|file| file.affixes(name.start)) {
            Some((prefix, suffix)) if !(new.starts_with(prefix) && new.ends_with(suffix)) => {
                format!("{prefix}{new}{suffix}").into()
            }
            _ => new.into(),
        }
    }

    /// The edits of a rename, or why it would change the meaning of the document.
    pub fn rename(&self, name: &Name, new: &str) -> Result<Vec<(Site, String)>, String> {
        let new = if name.space == Space::Macro { new.strip_prefix('\\').unwrap_or(new) } else { new };
        let (old, _) = self.resolved(name);
        if name.space == Space::Macro && new.contains('@') && !old.contains('@') {
            return Err("`@` is only a letter in packages".to_owned());
        }
        let valid = !new.is_empty()
            && match name.space {
                Space::Macro => {
                    let expl = old.contains(['_', ':']);
                    new.bytes()
                        .all(|byte| byte.is_ascii_alphabetic() || byte == b'@' || expl && matches!(byte, b'_' | b':'))
                }
                Space::String => new.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte)),
                _ => {
                    !new.contains(|c: char| {
                        c.is_whitespace() && c != ' ' || matches!(c, '{' | '}' | '\\' | '%' | '#' | ',')
                    }) && new.trim() == new
                }
            };
        if !valid {
            return Err(format!("`{new}` cannot be used as a name here"));
        }
        let sites = self.sites(name, true);
        let mut definitions = sites.iter().filter(|site| site.definition).peekable();
        if definitions.peek().is_none() {
            return Err("the definition is not part of this project".to_owned());
        }
        let made = |site: &Site| {
            let facts = self.file(site.file).map_or(&[][..], |file| &file.scan.facts);
            facts.iter().any(|fact| fact.start == site.start && fact.kind == Kind::EnvDef && fact.level == MADE)
        };
        if name.space == Space::Environment && definitions.any(made) {
            return Err(FROM_ANOTHER.to_owned());
        }
        if self.is_changed_only(name.space, &old, &sites) {
            return Err(format!("`{old}` belongs to LaTeX or a package, and is only changed here"));
        }
        let wanted = hash(new.as_bytes());
        let mut files: Vec<FileId> = sites.iter().map(|site| site.file).collect();
        files.dedup();
        let string = |id: &FileId| name.space == Space::String && !self.strings(*id, new).is_empty();
        if files.iter().any(|&id| self.defining(name.space, wanted, id).next().is_some() || string(&id)) {
            return Err(format!("`{new}` is already defined"));
        }
        if let Some(place) = files.iter().find_map(|&id| self.taken(id, name.space, new)) {
            return Err(format!("`{new}` is already defined {place}"));
        }
        if name.space == Space::Macro {
            return self.rename_macro(sites, new);
        }
        let mut sites = sites;
        // `\newtheorem{x}` makes a counter, and every counter makes `\thex`.
        let mut made = Vec::new();
        if matches!(name.space, Space::Counter | Space::Environment) {
            let word = format!("the{old}");
            for id in files.iter().flat_map(|&id| self.siblings(id)).collect::<std::collections::BTreeSet<_>>() {
                self.sites_in(id, Space::Macro, hash(word.as_bytes()), &word, 0, &mut made);
                if name.space == Space::Environment
                    && self.definitions(Space::Counter, hash(old.as_bytes()), id).next().is_none()
                {
                    self.sites_in(id, Space::Counter, hash(old.as_bytes()), &old, 0, &mut sites);
                }
            }
            // The definition is at the name of the counter.
            made.retain(|site| !site.definition);
        }
        let edit = |site: Site| {
            let (prefix, suffix) = self.file(site.file).and_then(|file| file.affixes(site.start)).unwrap_or_default();
            match new.strip_prefix(prefix).and_then(|rest| rest.strip_suffix(suffix)) {
                Some(rest) if !rest.is_empty() => Ok((site, rest.to_owned())),
                _ => Err(format!("a macro used with this name only makes names of the form `{prefix}…{suffix}`")),
            }
        };
        let mut out: Vec<(Site, String)> = sites.into_iter().map(edit).collect::<Result<_, String>>()?;
        out.extend(made.into_iter().map(|site| (site, format!("the{new}"))));
        out.sort_unstable_by_key(|(site, _)| (site.file, site.start));
        out.dedup_by_key(|(site, _)| (site.file, site.start));
        Ok(out)
    }

    /// Whether all definitions of a name change one that LaTeX or a package has
    /// made and uses itself, such as `\renewcommand{\arraystretch}{1.2}`.
    fn is_changed_only(&self, space: Space, name: &str, sites: &[Site]) -> bool {
        let known = known();
        let key = hash(name.as_bytes());
        let is_known = |id: FileId| known.commands(key).any(|item| self.loads(id, item.package));
        matches!(space, Space::Macro | Space::Environment)
            && sites.iter().filter(|site| site.definition).all(|site| {
                let Some(file) = self.file(site.file) else { return false };
                let fact = file.scan.facts.iter().find(|fact| {
                    fact.start == site.start && matches!(fact.kind, Kind::Macro | Kind::EnvDef) && fact.level != MADE
                });
                fact.is_some_and(|fact| {
                    let command = &file.text[fact.from as usize..];
                    let changes = ["\\renew", "\\Renew"].iter().any(|start| command.starts_with(start));
                    changes || command.starts_with("\\def") && is_known(site.file)
                })
            })
    }

    /// A macro takes along what TeX makes from its name: `\ifx` has `\xtrue`.
    fn rename_macro(&self, sites: Vec<Site>, new: &str) -> Result<Vec<(Site, String)>, String> {
        let mut out: Vec<(Site, String)> = Vec::new();
        for site in &sites {
            let Some(file) = self.file(site.file) else { continue };
            let old = file.text.get(site.start as usize..site.end as usize).unwrap_or_default();
            for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::Macro && fact.level == MADE) {
                if site.definition && fact.start == site.start {
                    return Err(FROM_ANOTHER.to_owned());
                }
                if site.start < fact.from || fact.to < site.end {
                    continue;
                }
                let made = file.str(fact);
                let renamed = if fact.start < site.end {
                    let (before, core) = old.split_at((fact.start - site.start) as usize);
                    new.strip_prefix(before).zip(made.strip_prefix(core)).map(|(new, rest)| format!("{new}{rest}"))
                } else {
                    // A function of expl3 keeps its arguments.
                    let (old, new) = (old.split_once(':'), new.split_once(':'));
                    let same = old.zip(new).filter(|((_, old), (_, new))| old == new);
                    same.and_then(|((old, _), (new, _))| Some(format!("{new}{}", made.strip_prefix(old)?)))
                };
                let Some(renamed) = renamed else {
                    return Err(format!("`\\{made}` is made from this name, so it cannot become `{new}`"));
                };
                let name =
                    Name { space: Space::Macro, hash: fact.hash, file: site.file, start: fact.start, end: fact.end };
                let uses = self.sites(&name, true).into_iter().filter(|site| !site.definition);
                out.extend(uses.map(|site| (site, renamed.clone())));
            }
        }
        out.extend(sites.into_iter().map(|site| (site, new.to_owned())));
        out.sort_unstable_by_key(|(site, _)| (site.file, site.start));
        out.dedup_by_key(|(site, _)| (site.file, site.start));
        Ok(out)
    }

    /// The section or float that a label numbers.
    fn labelled(&self, file: &File, label: &Fact, out: &mut String) {
        let mut closed = 0usize;
        let before = file.scan.facts.partition_point(|fact| fact.start < label.start);
        for (index, fact) in file.scan.facts[..before].iter().enumerate().rev() {
            match fact.kind {
                Kind::End => closed += 1,
                Kind::Begin if closed > 0 => closed -= 1,
                Kind::Begin if !matches!(file.str(fact), "document" | "center" | "subequations") => {
                    out.push_str(file.str(fact));
                    if let Some(caption) = caption(file, index) {
                        out.push_str(": ");
                        out.push_str(&words(caption, 80, &Alone));
                    }
                    return;
                }
                Kind::Section if closed == 0 => {
                    out.push_str("section: ");
                    return out.push_str(&words(file.str(fact), 80, &Alone));
                }
                _ => {}
            }
        }
    }

    fn describe_entry(&self, file: &File, fact: &Fact, out: &mut String) {
        if file.kind != FileKind::Bib {
            return;
        }
        let mut parts = [None; 3];
        bib::fields(&file.text, fact, |name, value| {
            let part = match name.len() {
                4 if name.eq_ignore_ascii_case("year") || name.eq_ignore_ascii_case("date") => 2,
                5 if name.eq_ignore_ascii_case("title") => 1,
                6 if name.eq_ignore_ascii_case("author") || name.eq_ignore_ascii_case("editor") => 0,
                _ => return true,
            };
            parts[part].get_or_insert(value);
            parts.contains(&None)
        });
        for (index, value) in parts.into_iter().flatten().enumerate() {
            out.push_str(if index > 0 { " · " } else { "" });
            out.push_str(&words(value, 120, &Alone));
        }
    }

    /// What a definition is, in a few words.
    pub fn describe(&self, file: &File, fact: &Fact, out: &mut String) {
        match Space::defined_by(fact.kind) {
            Some(Space::Label) => self.labelled(file, fact, out),
            Some(Space::Entry) => self.describe_entry(file, fact, out),
            Some(Space::Term) => {
                for (index, part) in term(&file.text, fact.end as usize).iter().enumerate() {
                    out.push_str(if index > 0 { ", " } else { "" });
                    squash_into(out, part, 160, true);
                }
            }
            _ => {}
        }
    }

    pub fn describe_completion(&self, item: &Completion, out: &mut String) {
        let (file, fact) = match &item.source {
            Source::Fact(file, fact) => (*file, *fact),
            Source::Text(text) => return out.push_str(text),
            Source::None => return,
        };
        let mut described = file.described.lock().unwrap_or_else(PoisonError::into_inner);
        out.push_str(described.entry(fact.start).or_insert_with(|| {
            let mut new = String::new();
            if fact.kind == Kind::Macro {
                let source = &file.text[fact.from as usize..fact.to as usize];
                squash_into(&mut new, source, 100, false);
            } else {
                self.describe(file, fact, &mut new);
            }
            new
        }));
    }

    fn symbol<'a>(&'a self, id: FileId, file: &'a File, fact: &Fact) -> Symbol<'a> {
        let mut detail = String::new();
        self.describe(file, fact, &mut detail);
        let name = match fact.kind {
            Kind::Macro => format!("\\{}", file.str(fact)).into(),
            Kind::Section if let Some(number) = self.section_number(id, fact) => {
                format!("{number} {}", squash(file.str(fact), 120)).into()
            }
            _ => match file.name(fact) {
                Cow::Borrowed(name) if is_simple(name, 120, false) => Cow::Borrowed(name.trim_ascii()),
                name => squash(&name, 120).into(),
            },
        };
        Symbol {
            file: id,
            name,
            kind: fact.kind,
            detail,
            start: fact.start,
            end: fact.end,
            from: fact.from,
            to: fact.to,
            children: Vec::new(),
        }
    }

    /// Whether an environment is part of the outline, and its title there.
    fn outlined(&self, id: FileId, file: &File, index: usize) -> Option<Cow<'_, str>> {
        let shown = &self.shown;
        let begin = &file.scan.facts[index];
        let name = file.str(begin);
        if let Some(title) = shown.names.get(name) {
            return Some(title.as_str().into());
        }
        if name == "frame" {
            // `\begin{frame}<1->[fragile]{Title}`
            let mut rest = file.text[begin.to as usize..].trim_start();
            while let Some(end) = match rest.as_bytes().first() {
                Some(b'<') => rest.find('>'),
                Some(b'[') => rest.find(']'),
                _ => None,
            } {
                rest = rest[end + 1..].trim_start();
            }
            return shown.frames.then(|| group(rest).map_or("frame".into(), |(title, _)| squash(title, 120).into()));
        }
        if FLOATS.contains(&name) {
            return shown.floats.then(|| match caption(file, index) {
                Some(caption) => format!("{name}: {}", squash(caption, 120)).into(),
                None => name.to_owned().into(),
            });
        }
        if known().nature(begin.hash).is_some_and(Nature::is_math) {
            return shown.unlabelled_equations.then(|| name.to_owned().into());
        }
        let (title, note) = self.theorem(id, file, index).filter(|_| shown.theorems)?;
        Some(match note {
            Some(note) => format!("{title}: {}", squash(note, 100)).into(),
            None => title.to_owned().into(),
        })
    }

    /// What a theorem of the project is called, and the note behind its beginning.
    pub(crate) fn theorem<'a>(
        &'a self,
        id: FileId,
        file: &'a File,
        index: usize,
    ) -> Option<(&'a str, Option<&'a str>)> {
        let begin = &file.scan.facts[index];
        let name = file.str(begin);
        let (id, fact) = self.definitions(Space::Environment, begin.hash, id).next()?;
        let source = &self.file(id)?.text[fact.from as usize..];
        let commands = ["newtheorem", "declaretheorem", "spnewtheorem", "newproof", "newdefinition", "newsiam"];
        if !source.strip_prefix('\\').is_some_and(|rest| commands.iter().any(|name| rest.starts_with(name))) {
            return None;
        }
        // `\begin{theorem}[Pythagoras]`
        let note = file.text[begin.to as usize..].strip_prefix('[').and_then(|rest| rest.split(']').next());
        // `{lemma}[theorem]{Lemma}`, or settings instead of the title.
        let rest = source[(fact.end - fact.from) as usize..].strip_prefix('}').unwrap_or_default().trim_start();
        let rest =
            rest.strip_prefix('[').and_then(|rest| rest.split_once(']')).map_or(rest, |(_, rest)| rest.trim_start());
        let title = rest.strip_prefix('{').and_then(|title| title.split('}').next()).unwrap_or(name);
        Some((if title.is_empty() || title.contains(['=', '\\']) { name } else { title }, note))
    }

    pub fn outline(&self, id: FileId) -> Vec<Symbol<'_>> {
        let Some(file) = self.file(id) else {
            return Vec::new();
        };
        const INNER: u8 = 100;
        let shown = &self.shown;
        let mut stack: Vec<(u8, u64, Symbol<'_>)> = Vec::new();
        let mut roots = Vec::new();
        fn close<'a>(stack: &mut Vec<(u8, u64, Symbol<'a>)>, roots: &mut Vec<Symbol<'a>>, end: u32) {
            if let Some((.., mut done)) = stack.pop() {
                done.to = done.to.max(end);
                add(stack, roots, done);
            }
        }
        fn add<'a>(stack: &mut [(u8, u64, Symbol<'a>)], roots: &mut Vec<Symbol<'a>>, symbol: Symbol<'a>) {
            match stack.last_mut() {
                Some((.., parent)) => parent.children.push(symbol),
                None => roots.push(symbol),
            }
        }
        let mut formulas = 0usize;
        let mut items = self.items(file).into_iter().filter(|_| shown.items).peekable();
        for (index, fact) in file.scan.facts.iter().enumerate() {
            while let Some(item) = items.next_if(|item: &Fact| item.start < fact.start) {
                let name = squash(file.str(&item), 80);
                add(&mut stack, &mut roots, Symbol { name: name.into(), ..self.symbol(id, file, &item) });
            }
            match fact.kind {
                Kind::Section if shown.sections => {
                    while stack.last().is_some_and(|(level, ..)| *level >= fact.level) {
                        close(&mut stack, &mut roots, fact.from);
                    }
                    stack.push((fact.level, 0, self.symbol(id, file, fact)));
                }
                Kind::Begin if fact.level == 0 => {
                    formulas += usize::from(known().nature(fact.hash).is_some_and(Nature::is_math));
                    if let Some(name) = self.outlined(id, file, index) {
                        stack.push((INNER, fact.hash, Symbol { name, ..self.symbol(id, file, fact) }));
                    }
                }
                Kind::End if fact.level == 0 => {
                    formulas = formulas.saturating_sub(known().nature(fact.hash).is_some_and(Nature::is_math).into());
                    if stack.last().is_some_and(|(level, hash, _)| (*level, *hash) == (INNER, fact.hash)) {
                        close(&mut stack, &mut roots, fact.to);
                    }
                }
                Kind::Label if formulas > 0 && !shown.labelled_equations || !shown.labels && formulas == 0 => {}
                Kind::Macro if !shown.macros || fact.level == MADE => {}
                Kind::EnvDef if !shown.environments => {}
                Kind::Entry if fact.level == bib::ALIAS => {}
                Kind::Label | Kind::Macro | Kind::EnvDef | Kind::Entry => {
                    let symbol = self.symbol(id, file, fact);
                    add(&mut stack, &mut roots, symbol);
                }
                _ => {}
            }
        }
        while !stack.is_empty() {
            close(&mut stack, &mut roots, file.text.len() as u32);
        }
        roots
    }

    /// Every `\item` with the start of its text, as a section below all others.
    fn items(&self, file: &File) -> Vec<Fact> {
        if !self.shown.items {
            return Vec::new();
        }
        let uses = &file.scan.uses;
        let item = hash(b"item");
        let places = uses.hash.iter().zip(&uses.at).filter(|(short, _)| **short == item as u32);
        let facts = places.map(|(_, &at)| {
            let start = at + 5;
            let rest = &file.text[start as usize..];
            let end = start + rest.trim_end().find('\n').unwrap_or(rest.len()) as u32;
            Fact { hash: item, start, end, from: at, to: end, kind: Kind::Section, level: u8::MAX }
        });
        facts.collect()
    }

    /// Symbols whose name contains every word of the query, best match first.
    pub fn symbols(&self, query: &str, limit: usize) -> Vec<Symbol<'_>> {
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().map(|word| word.trim_start_matches('\\')).collect();
        let mut found: Vec<(u8, FileId, &File, &Fact)> = Vec::new();
        for (id, file) in self.files() {
            for fact in &file.scan.facts {
                if !(fact.kind == Kind::Section || Space::defined_by(fact.kind).is_some()) {
                    continue;
                }
                let name = &*file.name(fact);
                if words.iter().all(|word| contains(name, word)) {
                    let rank = match words.first() {
                        Some(word) if name.eq_ignore_ascii_case(word) => 0,
                        Some(word) if name.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word)) => 1,
                        _ => 2,
                    };
                    found.push((rank, id, file, fact));
                }
            }
        }
        found.sort_by_key(|(rank, id, _, fact)| (*rank, *id, fact.start));
        found.truncate(limit);
        found.into_iter().map(|(_, id, file, fact)| self.symbol(id, file, fact)).collect()
    }
}

/// What the definition of a term says behind its name: `{short}{long}`,
/// `[short]{long}` or `{name=..,description=..}`.
pub(crate) fn term(text: &str, name_end: usize) -> Vec<&str> {
    let end = (name_end + 4000).min(text.len());
    let end = (end..=text.len()).find(|&at| text.is_char_boundary(at)).unwrap_or(text.len());
    let mut rest = text.get(name_end..end).and_then(|rest| rest.split_once('}')).map_or("", |(_, rest)| rest);
    let mut groups: Vec<&str> = Vec::new();
    while groups.len() < 2 {
        // The end of a line does not end the arguments, but an empty line does.
        rest = rest.trim_start_matches([' ', '\t', '%']);
        rest = rest.strip_prefix("\r\n").or(rest.strip_prefix('\n')).unwrap_or(rest).trim_start_matches([' ', '\t']);
        let close = match rest.bytes().next() {
            Some(b'{') => b'}',
            Some(b'[') => b']',
            _ => break,
        };
        let mut depth = 0usize;
        let found = rest.bytes().enumerate().skip(1).find(|&(_, byte)| {
            if byte == close && depth == 0 {
                return true;
            }
            depth += usize::from(byte == b'{');
            depth = depth.saturating_sub(usize::from(byte == b'}'));
            false
        });
        let Some((end, _)) = found else { break };
        groups.push(rest[1..end].trim());
        rest = &rest[end + 1..];
    }
    let Some(settings) = groups.first().filter(|group| {
        let key = group.split('=').next().unwrap_or_default().trim_start_matches(['%', ' ', '\n', '\r', '\t']);
        group.contains('=') && key.trim_end().bytes().all(|byte| byte.is_ascii_alphabetic() || byte == b'-')
    }) else {
        return groups;
    };
    let mut values = [""; 5];
    let mut depth = 0usize;
    let parts = settings.split(|letter: char| {
        depth += usize::from(letter == '{');
        depth = depth.saturating_sub(usize::from(letter == '}'));
        letter == ',' && depth == 0
    });
    for (key, value) in parts.filter_map(|part| part.split_once('=')) {
        let key = key.rsplit('\n').next().unwrap_or(key).trim();
        if let Some(at) = ["short", "name", "text", "long", "description"].iter().position(|known| *known == key) {
            values[at] = bib::bare(value);
        }
    }
    let first = values[..3].iter().find(|value| !value.is_empty());
    let mut out: Vec<&str> = first.copied().into_iter().collect();
    let long = values[3..].iter().find(|value| !value.is_empty()).copied();
    // `\longnewglossaryentry{key}{name=..}{description}`
    out.extend(long.or(groups.get(1).copied()));
    out
}

/// Case-insensitive for ASCII, which is what keys and most titles are.
pub(crate) fn contains(text: &str, word: &str) -> bool {
    let (text, word) = (text.as_bytes(), word.as_bytes());
    let Some(&first) = word.first() else {
        return true;
    };
    let (low, high) = (first.to_ascii_lowercase(), first.to_ascii_uppercase());
    memchr::memchr2_iter(low, high, text)
        .any(|at| text.get(at..at + word.len()).is_some_and(|found| found.eq_ignore_ascii_case(word)))
}
