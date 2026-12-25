//! Questions about a project. All of them work by name as well as by position,
//! because an agent knows what a thing is called but not in which column it is.
use crate::bib;
use crate::complete::{Completion, Source};
use crate::hash::hash;
use crate::known::{Nature, known};
use crate::project::{File, FileId, FileKind, Project, Space, normal};
use crate::scan::{Fact, Kind, MADE};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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

fn squash(text: &str, limit: usize) -> String {
    let mut out = String::with_capacity(text.len().min(limit + 4));
    squash_into(&mut out, text, limit, false);
    out
}

/// The caption inside of the environment that a fact begins.
fn caption(file: &File, begin: usize) -> Option<&str> {
    let start = file.scan.facts[begin].to as usize;
    let mut depth = 0usize;
    let mut end = file.text.len();
    for fact in &file.scan.facts[begin + 1..] {
        match fact.kind {
            Kind::Begin => depth += 1,
            Kind::End if depth > 0 => depth -= 1,
            Kind::End => {
                end = fact.from as usize;
                break;
            }
            _ => {}
        }
    }
    let body = file.text.get(start..end)?;
    let mut rest = body[body.find("\\caption")? + 8..].trim_start_matches('*');
    if rest.starts_with('[') {
        rest = &rest[rest.find(']')? + 1..];
    }
    let rest = rest.trim_start().strip_prefix('{')?;
    let mut depth = 1;
    let close = rest.bytes().position(|byte| {
        depth += i32::from(byte == b'{') - i32::from(byte == b'}');
        depth == 0
    });
    close.map(|close| &rest[..close])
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
            None => (spelling, &[Space::Label, Space::Entry, Space::Environment, Space::Term][..]),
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
        found.into_iter().map(|(name, _)| name).collect()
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
        if space == Space::Macro {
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

    /// The edits of a rename, or why it would change the meaning of the document.
    pub fn rename(&self, name: &Name, new: &str) -> Result<Vec<(Site, String)>, String> {
        let new = if name.space == Space::Macro { new.strip_prefix('\\').unwrap_or(new) } else { new };
        let valid = !new.is_empty()
            && match name.space {
                Space::Macro => {
                    let old = self.resolved(name).0;
                    let expl = old.contains(['_', ':']);
                    new.bytes()
                        .all(|byte| byte.is_ascii_alphabetic() || byte == b'@' || expl && matches!(byte, b'_' | b':'))
                }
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
        if !sites.iter().any(|site| site.definition) {
            return Err("the definition is not part of this project".to_owned());
        }
        let wanted = hash(new.as_bytes());
        let mut files: Vec<FileId> = sites.iter().map(|site| site.file).collect();
        files.dedup();
        if files.iter().any(|&id| self.defining(name.space, wanted, id).next().is_some()) {
            return Err(format!("`{new}` is already defined"));
        }
        if name.space == Space::Macro {
            return self.rename_macro(sites, new);
        }
        let edit = |site: Site| {
            let (prefix, suffix) = self.file(site.file).and_then(|file| file.affixes(site.start)).unwrap_or_default();
            match new.strip_prefix(prefix).and_then(|rest| rest.strip_suffix(suffix)) {
                Some(rest) if !rest.is_empty() => Ok((site, rest.to_owned())),
                _ => Err(format!("a macro used with this name only makes names of the form `{prefix}…{suffix}`")),
            }
        };
        sites.into_iter().map(edit).collect()
    }

    /// A macro takes along what TeX makes from its name: `\ifx` has `\xtrue`.
    fn rename_macro(&self, sites: Vec<Site>, new: &str) -> Result<Vec<(Site, String)>, String> {
        let mut out: Vec<(Site, String)> = Vec::new();
        for site in &sites {
            let Some(file) = self.file(site.file) else { continue };
            let old = file.text.get(site.start as usize..site.end as usize).unwrap_or_default();
            for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::Macro && fact.level == MADE) {
                if site.definition && fact.start == site.start {
                    return Err("this name is made from another one, which has to be renamed instead".to_owned());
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

    /// The edits that keep everything loading the same files when files or
    /// folders move. `is_file` knows files that are not part of the project.
    pub fn move_files(
        &self,
        moves: &[(PathBuf, PathBuf)],
        is_file: impl Fn(&Path) -> bool,
    ) -> Vec<(FileId, u32, u32, String)> {
        let moved = |path: &Path| -> Option<PathBuf> {
            moves.iter().find_map(|(old, new)| {
                let rest = path.strip_prefix(old).ok()?;
                Some(if rest.as_os_str().is_empty() { new.clone() } else { new.join(rest) })
            })
        };
        let mut out = Vec::new();
        for (id, file) in self.files() {
            let own = file.path.parent().unwrap_or(&file.path);
            let new_own = moved(&file.path).and_then(|path| path.parent().map(Path::to_owned));
            for (index, fact) in file.scan.facts.iter().enumerate() {
                use Kind::{Bib, Class, External, Graphics, Input, Package};
                if !matches!(fact.kind, Input | Bib | Package | Class | External | Graphics) || fact.level == 2 {
                    continue;
                }
                let name = file.str(fact);
                let target = match fact.kind {
                    Graphics => None,
                    _ => self.target(file, index).ok().and_then(|id| Some(self.file(id)?.path.clone())),
                };
                // The folder that the name starts from, and what it names.
                let found = own
                    .ancestors()
                    .take_while(|base| self.roots.iter().any(|root| base.starts_with(root)))
                    .find_map(|base| {
                        let path = normal(&base.join(name));
                        if let Some(target) = &target {
                            return (path == *target || path == target.with_extension(""))
                                .then(|| (base, target.clone()));
                        }
                        let mut endings = ["", ".pdf", ".png", ".jpg", ".jpeg", ".eps", ".svg"].iter();
                        let mut with =
                            endings.by_ref().map(|ending| PathBuf::from(format!("{}{ending}", path.display())));
                        with.find(|path| (moved(path).is_some() || new_own.is_some()) && is_file(path))
                            .map(|path| (base, path))
                    });
                let Some((base, target)) = found else {
                    continue;
                };
                let new_target = moved(&target);
                if new_target.is_none() && new_own.is_none() {
                    continue;
                }
                let new_base = if base == own { new_own.as_deref().unwrap_or(own) } else { base };
                let mut new = relative(new_base, new_target.as_deref().unwrap_or(&target));
                let ending = target.extension().and_then(|ending| ending.to_str()).unwrap_or_default();
                if !name.ends_with(&format!(".{ending}")) {
                    new.truncate(new.rfind('.').filter(|&dot| !new[dot..].contains('/')).unwrap_or(new.len()));
                }
                if normal(Path::new(name)) != Path::new(&new) {
                    out.push((id, fact.start, fact.end, new));
                }
            }
        }
        out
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
                        squash_into(out, caption, 80, false);
                    }
                    return;
                }
                Kind::Section if closed == 0 => {
                    out.push_str("section: ");
                    return squash_into(out, file.str(fact), 80, false);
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
            squash_into(out, value, 120, true);
        }
    }

    /// What a definition is, in a few words.
    pub fn describe(&self, file: &File, fact: &Fact, out: &mut String) {
        match Space::defined_by(fact.kind) {
            Some(Space::Label) => self.labelled(file, fact, out),
            Some(Space::Entry) => self.describe_entry(file, fact, out),
            Some(Space::Term) => {
                // `\newacronym{key}{short}{long}` or `{key}{name=..,description=..}`
                let rest = file.text.get(fact.end as usize..fact.to as usize).unwrap_or_default();
                squash_into(out, rest.trim_matches(['{', '}', '\n', ' ', '%']), 160, true);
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
            let rest = file.text[begin.to as usize..].trim_start();
            let title = rest.strip_prefix('{').and_then(|rest| rest.split('}').next());
            return shown.frames.then(|| title.map_or("frame".into(), |title| squash(title, 120).into()));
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
        let (id, fact) = self.definitions(Space::Environment, begin.hash, id).next()?;
        let source = &self.file(id)?.text[fact.from as usize..];
        let theorem = source.starts_with("\\newtheorem") || source.starts_with("\\declaretheorem");
        if !theorem || !shown.theorems {
            return None;
        }
        // `\begin{theorem}[Pythagoras]`
        let note = file.text[begin.to as usize..].strip_prefix('[').and_then(|rest| rest.split(']').next());
        // `{lemma}[theorem]{Lemma}`, or settings instead of the title.
        let rest = source[(fact.end - fact.from) as usize..].strip_prefix('}').unwrap_or_default().trim_start();
        let rest =
            rest.strip_prefix('[').and_then(|rest| rest.split_once(']')).map_or(rest, |(_, rest)| rest.trim_start());
        let title = rest.strip_prefix('{').and_then(|title| title.split('}').next()).unwrap_or(name);
        let title = if title.is_empty() || title.contains(['=', '\\']) { name } else { title };
        Some(match note {
            Some(note) => format!("{title}: {}", squash(note, 100)).into(),
            None => title.to_owned().into(),
        })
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

/// How TeX names a file from a folder.
fn relative(base: &Path, path: &Path) -> String {
    let same = base.components().zip(path.components()).take_while(|(a, b)| a == b).count();
    let up = base.components().skip(same).map(|_| "..".to_owned());
    let down = path.components().skip(same).map(|part| part.as_os_str().to_string_lossy().into_owned());
    up.chain(down).collect::<Vec<_>>().join("/")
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
