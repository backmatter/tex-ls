//! What an editor says about the thing under the cursor, and where it leads.
use crate::complete::{UNITS, place};
use crate::hash::hash;
use crate::installed::Installed;
use crate::known::{Item, arguments, known};
use crate::library::{Definition, Depth, KERNEL, Summary, signature};
use crate::project::{File, FileId, FileKind, Project, Space};
use crate::query::Site;
use crate::scan::{Fact, Kind};
use crate::text::group;
use std::path::{Path, PathBuf};

/// Where something is defined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Site(Site),
    /// A file, and a line in it.
    Installed(PathBuf, u32),
    /// A file that the host has to look for: names that it can have.
    Path(Vec<String>),
}

pub struct Signature {
    pub label: String,
    pub about: String,
    /// Byte ranges of the label.
    pub arguments: Vec<(u32, u32)>,
    pub active: Option<u32>,
}

/// Whether a word is between the signs that stand around colors and styles:
/// `\color{x}`, `[fill=x!20, y]` or `y/.style`.
fn is_style(text: &str, start: usize, end: usize) -> bool {
    let (before, after) = (text[..start].trim_end(), text[end..].trim_start());
    let opens = match before.chars().next_back() {
        Some('[' | ',' | '=' | '!') => true,
        Some('{') => {
            let rest = before.trim_end_matches('{');
            let name = &rest[rest.rfind('\\').unwrap_or(rest.len())..];
            rest.ends_with(['}', '=', ']'])
                || name.contains("color")
                || name.ends_with("set")
                || name.ends_with("style")
        }
        _ => false,
    };
    opens && (after.starts_with([']', '}', ',', '=', '!']) || after.starts_with("/."))
}

/// `\frac{num}{den}` or `\begin{tabular}[pos]{cols}`.
fn written(name: &str, environment: bool, signature: &str) -> String {
    if environment { format!("\\begin{{{name}}}{signature}") } else { format!("\\{name}{signature}") }
}

/// What a package or class says that it is, without date and version:
/// `\ProvidesPackage{array}[2025/09/25 v2.6n Tabular extension package (FMi)]`.
fn purpose(text: &str) -> Option<String> {
    let at = ["Package{", "Class{", "ExplPackage{", "ExplClass{", "Package\n", "Class\n"];
    let at = at.iter().filter_map(|end| text.find(&format!("\\Provides{end}"))).min()?;
    let source: Vec<&str> = text[at..].lines().take(8).map(|line| line.split('%').next().unwrap_or(line)).collect();
    let source = source.join(" ");
    let rest = &source[source.find('{')?..];
    let words = if source.starts_with("\\ProvidesExpl") {
        rest.split('{').nth(4)?.split('}').next()?
    } else {
        rest.split_once('}')?.1.trim_start().strip_prefix('[')?.split_once(']')?.0
    };
    let version = |word: &&str| word.contains(|one: char| one == '\\' || one.is_ascii_digit()) || *word == "version";
    let words: Vec<&str> = words.split_whitespace().skip_while(version).collect();
    // Initials of the author.
    let end = words.last().is_some_and(|word| word.starts_with('(') && word.ends_with(')'));
    let words = words[..words.len() - usize::from(end)].join(" ");
    let count = |sign| words.matches(sign).count();
    (!words.is_empty() && !words.contains('\\') && words.len() < 300 && count('(') == count(')')).then_some(words)
}

/// Comment lines right above a definition.
fn comment(text: &str, start: usize) -> String {
    let mut lines = Vec::new();
    let mut above = text[..start].rsplit('\n');
    if above.next().is_none_or(|line| !line.trim().is_empty()) {
        return String::new();
    }
    for line in above.take(8) {
        match line.trim().strip_prefix('%') {
            Some(words) if words.contains(char::is_alphanumeric) => lines.push(words.trim_matches(['%', ' '])),
            _ => break,
        }
    }
    lines.reverse();
    lines.join(" ")
}

fn names_file(kind: Kind) -> bool {
    use Kind::{Bib, Class, External, Graphics, Input, Library, Listing, Only, Package};
    matches!(kind, Input | Only | Package | Class | Bib | Graphics | Listing | External | Library)
}

impl Project {
    /// The definition in an installed file.
    pub(crate) fn installed_definition(
        &self,
        id: FileId,
        word: &str,
        environment: bool,
    ) -> Option<(&Summary, &Definition)> {
        let Some(home) = self.item(id, word, environment).map(|item| item.package) else {
            return self.reaches(id).find_map(|reach| reach.find(word, environment));
        };
        // Many packages change `\ref`, but what people look for is the command
        // of LaTeX.
        let rank = |file: &Summary| match (home, file.file_name()) {
            ("", KERNEL) => 0,
            ("", name) if name.ends_with(".cls") => 1,
            (home, name)
                if !home.is_empty() && name.strip_suffix(".sty").or(name.strip_suffix(".cls")) == Some(home) =>
            {
                0
            }
            _ => 2,
        };
        // `\begin{itemize}` runs `\itemize`.
        let named = self.reaches(id).flat_map(|reach| reach.find_all(word, environment));
        let others = self.reaches(id).filter(|_| environment).flat_map(|reach| reach.find_all(word, false));
        named.chain(others).min_by_key(|(file, _)| rank(file))
    }

    /// The same for a command that is not for users.
    fn inner_definition(&self, id: FileId, word: &str) -> Option<(&Path, u32, String)> {
        let mut files = self.reaches(id).flat_map(|reach| &reach.files);
        files.find_map(|file| file.inner(word).map(|(line, signature)| (file.path.as_path(), line, signature)))
    }

    /// Where the packages of a document define a command or an environment.
    pub fn installed_site(&self, id: FileId, word: &str, environment: bool) -> Option<(PathBuf, u32)> {
        let public =
            self.installed_definition(id, word, environment).filter(|(summary, _)| summary.depth == Depth::Words);
        let public = public.map(|(summary, item)| (summary.path.clone(), item.line));
        let inner = || self.inner_definition(id, word).filter(|_| !environment);
        public.or_else(|| inner().map(|(path, line, _)| (path.to_owned(), line)))
    }

    /// The table's entry whose package is loaded, or else any.
    fn item(&self, id: FileId, word: &str, environment: bool) -> Option<&'static Item> {
        let key = hash(word.as_bytes());
        let all = || -> Box<dyn Iterator<Item = &'static Item>> {
            match environment {
                true => Box::new(known().environments(key)),
                false => Box::new(known().commands(key)),
            }
        };
        all().find(|item| self.loads(id, item.package)).or_else(|| all().next())
    }

    /// The load under the cursor, such as a package or a file.
    pub fn load_at(&self, id: FileId, offset: usize) -> Option<(&File, usize, &Fact)> {
        let file = self.file(id)?;
        let before = file.scan.facts.partition_point(|fact| fact.start as usize <= offset);
        let near = file.scan.facts[..before].iter().enumerate().rev().take(64);
        let mut loads = near.filter(|(_, fact)| offset <= fact.end as usize && names_file(fact.kind));
        loads.next().map(|(index, fact)| (file, index, fact))
    }

    fn installed_load(&self, file: &File, fact: &Fact) -> Option<PathBuf> {
        let installed = self.installed()?;
        let mut names = Vec::new();
        crate::library::names_of(fact.kind, fact.level, &file.name(fact), &mut names);
        names.iter().find_map(|name| installed.path_from(&file.path, name))
    }

    /// What a fact loads, if it loads something.
    pub fn load(&self, id: FileId, index: usize) -> Option<Target> {
        use Kind::{Graphics, Library, Listing};
        let file = self.file(id)?;
        let fact = &file.scan.facts[index];
        if !names_file(fact.kind) {
            return None;
        }
        if !matches!(fact.kind, Graphics | Library | Listing)
            && let Ok(target) = self.target(file, index)
        {
            return Some(Target::Site(Site { file: target, start: 0, end: 0, definition: true }));
        }
        Some(match self.installed_load(file, fact) {
            Some(path) => Target::Installed(path, 0),
            None if fact.kind == Library => {
                let mut names = Vec::new();
                crate::library::names_of(fact.kind, fact.level, file.str(fact), &mut names);
                Target::Path(names)
            }
            None => Target::Path(vec![file.name(fact).into_owned()]),
        })
    }

    /// The `\begin` or `\end` around the cursor, and its other half.
    fn halves(&self, id: FileId, offset: usize) -> Option<(&Fact, &Fact)> {
        let file = self.file(id)?;
        let here = |fact: &Fact| fact.from as usize <= offset && offset <= fact.end as usize;
        file.pairs().into_iter().find_map(|(begin, end)| match (here(begin), here(end)) {
            (true, _) => Some((begin, end)),
            (_, true) => Some((end, begin)),
            _ => None,
        })
    }

    /// The range of what is under the cursor, and where it leads.
    pub fn targets(&self, id: FileId, offset: usize) -> Option<(u32, u32, Vec<Target>)> {
        if let Some((here, there)) = self.halves(id, offset) {
            let on_name = here.start as usize <= offset;
            if !on_name || self.definitions(Space::Environment, here.hash, id).next().is_none() {
                let site = Site { file: id, start: there.start, end: there.end, definition: true };
                let (start, end) = if on_name { (here.start, here.end) } else { (here.from, here.start - 1) };
                return Some((start, end, vec![Target::Site(site)]));
            }
        }
        if let Some((_, index, fact)) = self.load_at(id, offset) {
            return Some((fact.start, fact.end, self.load(id, index).into_iter().collect()));
        }
        let Some(name) = self.name_at(id, offset) else {
            let (start, end) = self.style_at(id, offset)?;
            let sites = self.style_sites(id, (start, end)).into_iter().filter(|site| site.definition);
            return Some((start, end, sites.map(Target::Site).collect()));
        };
        let sites = self.definition(&name);
        let mut targets: Vec<Target> = sites.into_iter().map(Target::Site).collect();
        if targets.is_empty() && matches!(name.space, Space::Macro | Space::Environment) {
            let (word, _) = self.resolved(&name);
            let found = self.installed_site(id, &word, name.space == Space::Environment);
            targets.extend(found.map(|(path, line)| Target::Installed(path, line)));
        }
        Some((name.start, name.end, targets))
    }

    /// The color or the style of TikZ under the cursor, if the project defines
    /// it. They are words between commas, which only a definition explains.
    pub fn style_at(&self, id: FileId, offset: usize) -> Option<(u32, u32)> {
        let file = self.file(id).filter(|file| file.kind != FileKind::Bib)?;
        let ends = |byte: &u8| b"{}[],=!()%\\\n&;#$/".contains(byte);
        let bytes = file.text.as_bytes();
        let start = bytes[..offset].iter().rposition(ends).map_or(0, |at| at + 1);
        let end = bytes[offset..].iter().position(ends).map_or(bytes.len(), |at| offset + at);
        let word = &file.text[start..end];
        let start = start + word.len() - word.trim_start().len();
        let end = start + word.trim().len();
        let place = (start as u32, end as u32);
        let raw = file.scan.raw.iter().any(|raw| raw.0 <= place.0 && place.1 <= raw.1);
        if raw || end - start > 60 || start > offset || !is_style(&file.text, start, end) {
            return None;
        }
        self.style_sites(id, place).iter().any(|site| site.definition).then_some(place)
    }

    /// Where the documents of a file define and use a color or a style.
    pub fn style_sites(&self, id: FileId, (start, end): (u32, u32)) -> Vec<Site> {
        let mut out = Vec::new();
        let Some(file) = self.file(id) else { return out };
        let word = &file.text[start as usize..end as usize];
        for id in self.siblings(id) {
            let Some(file) = self.file(id).filter(|file| file.kind != FileKind::Bib && !word.is_empty()) else {
                continue;
            };
            for start in memchr::memmem::find_iter(file.text.as_bytes(), word) {
                let end = start + word.len();
                let line = file.text[..start].rfind('\n').map_or(0, |at| at + 1);
                if file.text[line..start].trim_start().starts_with('%') || !is_style(&file.text, start, end) {
                    continue;
                }
                let before = file.text[..start].trim_end_matches('{');
                let colors = ["\\definecolor", "\\providecolor", "\\colorlet"];
                let styles = ["/.style", "/.code", "/.pic", "/.append style"];
                let definition = colors.iter().any(|command| before.ends_with(command))
                    || styles.iter().any(|key| file.text[end..].starts_with(key));
                out.push(Site { file: id, start: start as u32, end: end as u32, definition });
            }
        }
        out
    }

    /// Markdown for the thing under the cursor, and its range.
    pub fn hover(&self, id: FileId, offset: usize) -> Option<(String, u32, u32)> {
        if let Some((file, index, fact)) = self.load_at(id, offset) {
            return Some((self.hover_load(file, index)?, fact.start, fact.end));
        }
        if let Some((here, there)) = self.halves(id, offset) {
            let file = self.file(id)?;
            let name = file.str(here);
            let line = file.scan.lines.partition_point(|&start| start <= there.from);
            let mut out = self.hover_defined(id, id, name, true).unwrap_or_default();
            out.push_str(if out.is_empty() { "" } else { "\n\n" });
            if here.kind == Kind::Begin {
                out.push_str(&format!("This `{name}` ends in line {line}"));
            } else {
                let source = file.text[there.from as usize..].lines().next().unwrap_or_default();
                out.push_str(&format!("This `{name}` begins in line {line}:\n```latex\n{}\n```", source.trim_end()));
            }
            let on_name = here.start as usize <= offset;
            let (start, end) = if on_name { (here.start, here.end) } else { (here.from, here.start - 1) };
            return Some((out, start, end));
        }
        let Some(name) = self.name_at(id, offset) else {
            return self.hover_entry(id, offset);
        };
        let (word, from) = self.resolved(&name);
        let text = match name.space {
            Space::Macro => {
                let shown = self.hover_defined(id, from, &word, false).or_else(|| self.hover_unit(id, &word));
                // The form with a star is another command: it is there only where the star is.
                let starred = self.file(id)?.text[name.end as usize..].starts_with('*');
                let star = format!("```latex\n\\{word}*");
                shown.map(|text| match text.strip_prefix(&star) {
                    Some(rest) if !starred => format!("```latex\n\\{word}{rest}"),
                    _ => text,
                })
            }
            Space::Environment => self.hover_defined(id, from, &word, true),
            Space::String => {
                let value = self.definition(&name).first().and_then(|site| self.string_value(site));
                let month = known().strings.contains(&&*word.to_ascii_lowercase());
                let shown = |value: &str| {
                    if value.contains('#') { value.to_owned() } else { crate::bib::bare(value).to_owned() }
                };
                value
                    .map(|value| format!("`{word}` = {}", shown(value)))
                    .or(month.then(|| format!("`{word}` is a month")))
            }
            _ => {
                let about = self.about_name(name.space, hash(word.as_bytes()), from)?;
                let mut out = about.shown();
                let id = about.site?.file;
                if let Some(label) =
                    self.number(id, hash(about.name.as_bytes())).filter(|label| !label.number.is_empty())
                {
                    out.push_str(&format!("\n\nNumber {} on page {} in the last build", label.number, label.page));
                }
                Some(out)
            }
        };
        let slash = name.space == Space::Macro && self.file(id)?.text[..name.start as usize].ends_with('\\');
        text.map(|text| (text, name.start - u32::from(slash), name.end))
    }

    /// The file behind a name, and what it says about itself.
    fn hover_load(&self, file: &File, index: usize) -> Option<String> {
        let fact = &file.scan.facts[index];
        if !matches!(fact.kind, Kind::Graphics | Kind::Listing)
            && let Ok(target) = self.target(file, index)
        {
            return Some(format!("`{}`", self.file(target)?.path.display()));
        }
        let path = self.installed_load(file, fact);
        if !matches!(fact.kind, Kind::Package | Kind::Class) {
            return Some(format!("`{}`", path?.display()));
        }
        let name = file.str(fact);
        let mut out = match path {
            Some(path) => {
                let purpose = crate::disk::read(&path).ok().and_then(|text| purpose(&text));
                format!("{}`{}`", purpose.map_or(String::new(), |words| format!("{words}\n\n")), path.display())
            }
            None if crate::catalog::shipout().any(|own| own.strip_suffix(".sty") == Some(name)) => {
                return Some(format!("`{name}` comes with Shipout"));
            }
            None if !self.in_tex_live(fact.kind, name) => return None,
            None if self.installed()?.is_catalog() => format!("`{name}` is part of TeX Live"),
            None => format!("`{name}` is part of TeX Live, but not installed here"),
        };
        out.push_str(&format!("\n\n[Documentation](https://texdoc.org/pkg/{name})"));
        Some(out)
    }

    /// Whether TeX Live has a package or class, installed here or not.
    pub(crate) fn in_tex_live(&self, kind: Kind, name: &str) -> bool {
        Installed::catalog().has(&format!("{name}.{}", if kind == Kind::Class { "cls" } else { "sty" }))
    }

    /// The same for a command or environment by its name.
    pub fn manual(&self, id: FileId, word: &str, space: Space) -> Option<String> {
        self.hover_defined(id, id, word, space == Space::Environment)
    }

    fn hover_defined(&self, id: FileId, from: FileId, word: &str, environment: bool) -> Option<String> {
        let space = if environment { Space::Environment } else { Space::Macro };
        if let Some((id, fact)) = self.definitions(space, hash(word.as_bytes()), from).next() {
            let file = self.file(id)?;
            let source = &file.text[fact.from as usize..fact.to as usize];
            let shown: Vec<&str> = source.lines().take(12).collect();
            let more = if source.lines().nth(12).is_some() { "\n…" } else { "" };
            let mut out = format!("```latex\n{}{more}\n```", shown.join("\n"));
            let about = comment(&file.text, fact.from as usize);
            if !about.is_empty() {
                out.push_str(&format!("\n{about}"));
            }
            return Some(out);
        }
        let item = self.item(id, word, environment);
        let found = self.installed_definition(id, word, environment);
        let signature = item.map(|item| item.signature).filter(|signature| !signature.is_empty());
        let signature = signature.or(found.map(|(summary, item)| summary.signature(item))).unwrap_or_default();
        if item.is_none() && found.is_none() {
            let (path, line, signature) = self.inner_definition(id, word).filter(|_| !environment)?;
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            return Some(format!(
                "```latex\n{}\n```\nDefined in `{file}`, line {}",
                written(word, false, &signature),
                line + 1
            ));
        }
        let mut out = format!("```latex\n{}\n```", written(word, environment, signature));
        if let Some(item) = item {
            out.push_str(&format!("\n{}", item.about));
            if !item.package.is_empty() {
                let loaded = self.loads(id, item.package);
                out.push_str(&format!(" — `{}`{}", item.package, if loaded { "" } else { ", which is not loaded" }));
            }
        } else if let Some((summary, item)) = found {
            out.push_str(&format!("\nDefined in `{}`", summary.file_name()));
            if summary.depth == Depth::Words {
                out.push_str(&format!(", line {}", item.line + 1));
            }
        }
        Some(out)
    }

    /// Units of `siunitx`, which are no commands anywhere else.
    fn hover_unit(&self, id: FileId, word: &str) -> Option<String> {
        if !self.loads(id, "siunitx") {
            return None;
        }
        let command = format!("\\{word}");
        for file in self.beside(id) {
            let made = file.text.split("\\DeclareSIUnit").skip(1).find_map(|rest| {
                let rest = rest.split('\n').next()?.trim_end();
                let after = rest.split_once(&command)?.1;
                let own = !after.starts_with(|next: char| next.is_ascii_alphabetic());
                let (_, behind) = group(&after[after.find('{')?..])?;
                own.then(|| &rest[..rest.len() - behind.len()])
            });
            if let Some(made) = made {
                return Some(format!("```latex\n\\DeclareSIUnit{made}\n```"));
            }
        }
        let mut units = UNITS.split_whitespace().map(|unit| unit.split_once('=').unwrap_or((unit, "")));
        let (_, shown) = units.find(|(name, _)| *name == word)?;
        let shown = if shown.is_empty() { String::new() } else { format!(": {shown}") };
        Some(format!("Unit or prefix of `siunitx`{shown}"))
    }

    /// Types and fields of a bibliography.
    fn hover_entry(&self, id: FileId, offset: usize) -> Option<(String, u32, u32)> {
        let file = self.file(id).filter(|file| file.kind == FileKind::Bib)?;
        let entries = crate::bib::entries(&file.text);
        let on = |place: (usize, usize)| place.0 <= offset && offset <= place.1;
        if let Some(field) = entries.iter().flat_map(|entry| &entry.fields).find(|field| on(field.name)) {
            let name = &file.text[field.name.0..field.name.1];
            let text = format!("**{}**\n\n{}", name.to_ascii_lowercase(), known().about_field(name)?);
            return Some((text, field.name.0 as u32, field.name.1 as u32));
        }
        let entry = entries.iter().find(|entry| on(entry.kind))?;
        let kind = known().entry(&file.text[entry.kind.0..entry.kind.1])?;
        let biblatex = self.uses_biblatex(id);
        let shown = |all: &[Vec<&'static str>]| -> String {
            all.iter().map(|names| kind.fitting(names, biblatex).join(" or ")).collect::<Vec<_>>().join(", ")
        };
        let mut text = format!("**{}**", kind.name);
        if !kind.required.is_empty() {
            text += &format!(" needs {}", shown(&kind.required));
        }
        if !kind.common.is_empty() {
            text += &format!("\n\nOften also: {}", shown(&kind.common));
        }
        Some((text, entry.kind.0 as u32, entry.kind.1 as u32))
    }

    pub fn signature(&self, id: FileId, offset: usize) -> Option<Signature> {
        let file = self.file(id).filter(|file| file.kind != FileKind::Bib)?;
        let from = offset.saturating_sub(4000);
        let from = (from..=offset).find(|&at| file.text.is_char_boundary(at))?;
        let place = place(file.text.get(from..offset)?)?;
        let word = place.command;
        let space = if place.environment { Space::Environment } else { Space::Macro };
        let own = self.definitions(space, hash(word.as_bytes()), id).next();
        let own = own.and_then(|(id, fact)| Some((self.file(id)?, fact)));
        let (shape, about) = if let Some((file, fact)) = own {
            let before = &file.text[fact.from as usize..fact.start as usize];
            let source = &file.text[fact.start as usize..fact.to as usize];
            (signature(before, source, word.len()), comment(&file.text, fact.from as usize))
        } else if let Some(item) = self.item(id, word, place.environment).filter(|item| !item.signature.is_empty()) {
            (item.signature.to_owned(), item.about.to_owned())
        } else {
            let (summary, item) = self.installed_definition(id, word, place.environment)?;
            (summary.signature(item).to_owned(), format!("Defined in `{}`", summary.file_name()))
        };
        if shape.is_empty() {
            return None;
        }
        let label = written(word, place.environment, &shape);
        let mut at = (label.len() - shape.len()) as u32;
        let (mut ranges, mut active, mut needed, mut optional) = (Vec::new(), None, 0, 0);
        let count = file.text[from..offset].get(place.start..place.open).unwrap_or_default();
        let (braces, brackets) = groups(count);
        for argument in arguments(&shape) {
            let length = if argument.name == "*" { 1 } else { argument.name.len() as u32 + 2 };
            if argument.name != "*" {
                let turn = if argument.optional { optional == brackets } else { needed == braces };
                if active.is_none() && argument.optional == place.optional && turn {
                    active = Some(ranges.len() as u32);
                }
                if argument.optional {
                    optional += 1;
                } else {
                    needed += 1;
                }
                ranges.push((at, at + length));
            }
            at += length;
        }
        Some(Signature { label, about, arguments: ranges, active })
    }
}

/// How many `{..}` and `[..]` are closed in the text between a command and the
/// argument with the cursor.
fn groups(text: &str) -> (usize, usize) {
    let (mut depth, mut braces, mut brackets) = (0usize, 0usize, 0);
    let named = text.starts_with("\\begin{");
    for byte in text.bytes() {
        match byte {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    *(if byte == b'}' { &mut braces } else { &mut brackets }) += 1;
                }
            }
            _ => {}
        }
    }
    (braces.saturating_sub(named.into()), brackets)
}
