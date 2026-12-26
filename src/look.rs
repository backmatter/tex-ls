//! What an editor shows besides text: highlighting, colors, and what belongs
//! together when something is selected.
use crate::bib;
use crate::listing::{self, Language};
use crate::project::{FileId, FileKind, Project};
use crate::scan::{Fact, Kind, MADE};
use crate::tokens::{MATH, Mark, NAME, NONE, PROSE, Tokens};
use memchr::memmem;

/// What a piece of text is. The order is that of the legend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Paint {
    Macro,
    Keyword,
    Type,
    Variable,
    Property,
    Namespace,
    Number,
    Comment,
    Parameter,
    String,
    /// These four have names of their own in editors that know them.
    Text,
    Literal,
    Path,
    Math,
}

pub const DECLARATION: u8 = 1;
pub const BOLD: u8 = 2;
pub const ITALIC: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Painted {
    pub start: u32,
    pub end: u32,
    pub paint: Paint,
    pub flags: u8,
}

/// A color that a document defines.
pub struct Color<'a> {
    pub name: &'a str,
    pub model: &'a str,
    pub value: &'a str,
    /// Where the value starts.
    pub start: usize,
}

/// `\definecolor{name}{model}{value}`
pub fn colors(text: &str) -> impl Iterator<Item = Color<'_>> {
    let finder = memmem::find_iter(text.as_bytes(), "color{");
    finder.filter_map(|at| {
        let command = &text[..at + 5];
        if !command.ends_with("\\definecolor") && !command.ends_with("\\providecolor") {
            return None;
        }
        let mut at = at + 6;
        let mut parts = [""; 3];
        let mut start = 0;
        for (index, part) in parts.iter_mut().enumerate() {
            let rest = &text[at..];
            let end = rest.find('}')?;
            *part = rest[..end].trim();
            start = at + rest[..end].len() - rest[..end].trim_start().len();
            if index < 2 {
                let next = &rest[end + 1..];
                at += end + 1 + next.len() - next.trim_start().len() + 1;
                if !next.trim_start().starts_with('{') {
                    return None;
                }
            }
        }
        let [name, model, value] = parts;
        Some(Color { name, model, value, start })
    })
}

impl Color<'_> {
    /// Red, green and blue from 0 to 1.
    pub fn parts(&self) -> Option<[f64; 3]> {
        let numbers = || {
            let parts: Option<Vec<f64>> = self.value.split(',').map(|part| part.trim().parse().ok()).collect();
            parts.filter(|parts| parts.iter().all(|part| *part >= 0.0))
        };
        match self.model {
            "HTML" if self.value.len() == 6 => {
                let value = u32::from_str_radix(self.value, 16).ok()?;
                Some([16, 8, 0].map(|shift| f64::from(value >> shift & 255) / 255.0))
            }
            "rgb" => numbers()?.try_into().ok().filter(|parts: &[f64; 3]| parts.iter().all(|part| *part <= 1.0)),
            "RGB" => {
                let parts: [f64; 3] = numbers()?.try_into().ok()?;
                parts.iter().all(|part| *part <= 255.0).then(|| parts.map(|part| part / 255.0))
            }
            "gray" => match numbers()?[..] {
                [gray] if gray <= 1.0 => Some([gray; 3]),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn shown(&self) -> String {
        match self.parts() {
            Some(parts) => format!("#{}", html(parts)),
            None => format!("{} {}", self.model, self.value),
        }
    }
}

pub fn html(parts: [f64; 3]) -> String {
    parts.map(|part| format!("{:02X}", (part * 255.0).round() as u8)).concat()
}

/// Names have their paint from the scanner, in one piece.
fn named(fact: &Fact) -> Option<(Paint, u8)> {
    Some(match fact.kind {
        Kind::Label | Kind::Entry | Kind::Term => (Paint::Variable, DECLARATION),
        Kind::Ref | Kind::Cite | Kind::Gloss | Kind::Prefix => (Paint::Variable, 0),
        Kind::EnvDef => (Paint::Type, DECLARATION),
        Kind::Begin | Kind::End => (Paint::Type, 0),
        Kind::Package | Kind::Class | Kind::Library => (Paint::Namespace, 0),
        Kind::Input | Kind::Only | Kind::Bib | Kind::Graphics | Kind::Listing => (Paint::Path, 0),
        Kind::ImportDir | Kind::External | Kind::Written => (Paint::Path, 0),
        Kind::Counter => (Paint::Variable, DECLARATION),
        Kind::Count => (Paint::Variable, 0),
        Kind::Macro | Kind::Local | Kind::Section | Kind::Literal => return None,
    })
}

impl Project {
    /// The highlighting of a file, ascending and without overlaps. Words of
    /// running text are only in it if they are bold or italic.
    pub fn paint(&self, id: FileId) -> Vec<Painted> {
        let Some(file) = self.file(id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut push = |start: u32, end: u32, paint: Paint, flags: u8| {
            if start < end {
                out.push(Painted { start, end, paint, flags });
            }
        };
        if file.kind == FileKind::Bib {
            for entry in bib::entries(&file.text) {
                push(entry.from as u32, entry.kind.1 as u32, Paint::Keyword, 0);
                push(entry.key.0 as u32, entry.key.1 as u32, Paint::Variable, DECLARATION);
                for field in &entry.fields {
                    push(field.name.0 as u32, field.name.1 as u32, Paint::Property, 0);
                    let value = &file.text[field.value.0..field.value.1];
                    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
                        push(field.value.0 as u32, field.value.1 as u32, Paint::Number, 0);
                    }
                }
            }
            return out;
        }
        let tokens = self.tokens(file);
        let mut facts = file.scan.facts.iter().filter_map(|fact| Some((fact, named(fact)?))).peekable();
        // Ends of the groups that are bold or italic.
        let mut fonts: Vec<(usize, u8)> = Vec::new();
        let mut done = 0;
        for index in 0..tokens.all.len() {
            let token = tokens.all[index];
            while facts.next_if(|(fact, _)| fact.end <= token.start.max(done)).is_some() {}
            if let Some((fact, (paint, flags))) = facts.peek()
                && fact.start < token.end
            {
                let (start, end) = (fact.start.max(done), fact.end);
                push(start, end, *paint, *flags);
                done = done.max(end);
            }
            while fonts.last().is_some_and(|&(end, _)| end <= index) {
                fonts.pop();
            }
            if token.start < done {
                continue;
            }
            let word = tokens.str(index);
            match token.mark {
                Mark::Word => {
                    push(token.start, token.end, Paint::Macro, 0);
                    let font = match &word[1..] {
                        "textbf" | "section" | "subsection" | "subsubsection" | "chapter" | "part" | "paragraph"
                        | "title" => BOLD,
                        "emph" | "textit" | "textsl" => ITALIC,
                        _ => 0,
                    };
                    if font != 0
                        && let Some((_, close)) = tokens.argument(index)
                    {
                        let around = fonts.last().map_or(0, |&(_, flags)| flags);
                        fonts.push((close, font | around));
                    }
                }
                Mark::Symbol => {
                    let math = word == "\\\\";
                    push(token.start, token.end, if math { Paint::Math } else { Paint::Macro }, 0);
                }
                Mark::Math | Mark::Tab => push(token.start, token.end, Paint::Math, 0),
                Mark::Script if token.is(MATH) => push(token.start, token.end, Paint::Math, 0),
                Mark::Comment => push(token.start, token.end, Paint::Comment, 0),
                Mark::Parameter => push(token.start, token.end, Paint::Parameter, 0),
                Mark::Raw if word.contains(['\n', '\r']) => {
                    if let Some((language, from)) = self.language(id, &file.text, token.start as usize, word) {
                        listing::paint(language, &word[from..], token.start as usize + from, &mut push);
                    }
                }
                Mark::Raw if !word.contains(['\n', '\r']) => {
                    // The signs around it are not part of `\verb|text|`.
                    let framed = tokens.word(index.wrapping_sub(1)).is_some() && word.len() > 1;
                    let frame = if framed { word.chars().next().map_or(0, char::len_utf8) as u32 } else { 0 };
                    push(token.start + frame, token.end - frame, Paint::Literal, 0);
                }
                Mark::Text if token.is(NAME) => setting(word, token.start, &mut push),
                Mark::Text if token.is(PROSE) => {
                    if let Some(&(_, flags)) = fonts.last() {
                        push(token.start, token.end, Paint::Text, flags);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The language of a listing, and where its code starts in the text that TeX
    /// does not read.
    fn language(&self, id: FileId, text: &str, start: usize, raw: &str) -> Option<(&'static Language, usize)> {
        let before = &text[..start];
        let from = before.rfind("\\begin{").filter(|from| start - from < 2000)?;
        // Options in the first line of what is not read.
        let first = raw.find(['\n', '\r']).unwrap_or(raw.len());
        let own = if raw.trim_start().starts_with(['[', '{']) { first } else { 0 };
        let head = &text[from..start + own];
        let name = listing::named(head).or_else(|| {
            let mut files = self.siblings(id).into_iter().filter_map(|id| self.file(id));
            files.find_map(|file| {
                let at = memmem::rfind(file.text.as_bytes(), b"\\lstset{")?;
                listing::option(file.text[at..].split("\n\n").next()?)
            })
        })?;
        Some((listing::find(name, self.delegates)?, own))
    }

    /// Folders in `\graphicspath{{figures/}}` of the documents with a file, and
    /// where they are.
    pub fn graphics_folders(&self, id: FileId) -> impl Iterator<Item = (FileId, usize, &str)> {
        let files = self.siblings(id).into_iter().filter_map(|id| Some((id, self.file(id)?)));
        files.flat_map(|(id, file)| graphics_folders(&file.text).map(move |(start, folder)| (id, start, folder)))
    }

    /// What can be selected around an offset, from the inside to the outside.
    pub fn around(&self, id: FileId, offset: usize) -> Vec<(u32, u32)> {
        let Some(file) = self.file(id) else {
            return Vec::new();
        };
        let at = offset as u32;
        let mut out: Vec<(u32, u32)> = Vec::new();
        if file.kind == FileKind::Bib {
            for entry in bib::entries(&file.text).iter().filter(|entry| entry.from <= offset && offset <= entry.to) {
                for field in &entry.fields {
                    out.extend([field.value, (field.name.0, field.value.1)].map(|(from, to)| (from as u32, to as u32)));
                }
                out.push((entry.from as u32, entry.to as u32));
            }
        } else {
            let tokens = self.tokens(file);
            pairs(&tokens, at, &mut out);
            let headings = file.scan.facts.iter().filter(|fact| fact.kind == Kind::Section);
            for heading in headings.clone().filter(|fact| fact.from <= at) {
                let next = headings.clone().find(|fact| fact.from > heading.from && fact.level <= heading.level);
                out.push((heading.from, next.map_or(file.text.len() as u32, |fact| fact.from)));
            }
        }
        out.push((0, file.text.len() as u32));
        out.retain(|(from, to)| *from <= at && at <= *to && from < to);
        out.sort_unstable_by_key(|(from, to)| (to - from, *from));
        // Each one has to contain the one before.
        let mut kept: Vec<(u32, u32)> = Vec::new();
        for range in out {
            if kept.last().is_none_or(|last| range.0 <= last.0 && last.1 <= range.1 && range != *last) {
                kept.push(range);
            }
        }
        kept
    }

    /// Both names of the environment whose name is under the cursor.
    pub fn twins(&self, id: FileId, offset: usize) -> Option<[(u32, u32); 2]> {
        let file = self.file(id)?;
        let mut open: Vec<&Fact> = Vec::new();
        let here = |fact: &Fact| fact.start as usize <= offset && offset <= fact.end as usize;
        for fact in &file.scan.facts {
            match fact.kind {
                Kind::Begin => open.push(fact),
                Kind::End => {
                    let begin = open.pop()?;
                    if here(begin) || here(fact) {
                        let same = begin.hash == fact.hash;
                        return same.then_some([(begin.start, begin.end), (fact.start, fact.end)]);
                    }
                }
                _ => {}
            }
        }
        None
    }
}

pub fn graphics_folders(text: &str) -> impl Iterator<Item = (usize, &str)> {
    memmem::find_iter(text.as_bytes(), "\\graphicspath").flat_map(move |at| {
        let rest = text[at + 13..].split("}}").next().unwrap_or_default();
        let folders = rest.split(['{', '}']).map(str::trim).filter(|folder| !folder.is_empty());
        folders.map(move |folder| (folder.as_ptr() as usize - text.as_ptr() as usize, folder))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    Region,
    Comment,
    /// Commands that load packages.
    Loads,
}

impl Project {
    /// First and last line of what an editor can hide: environments, sections,
    /// arguments over several lines, comments, and entries of a bibliography.
    pub fn folds(&self, id: FileId) -> Vec<(u32, u32, Fold)> {
        let Some(file) = self.file(id) else {
            return Vec::new();
        };
        let text = file.text.as_str();
        let line = |offset: u32| file.scan.lines.partition_point(|&start| start <= offset) as u32 - 1;
        let mut found = Vec::new();
        // The last line stays if it closes what the first one opens.
        let mut fold = |start: u32, end: u32, back: u32, kind: Fold| {
            let (start, end) = (line(start), line(end).saturating_sub(back));
            if end > start {
                found.push((start, end, kind));
            }
        };
        let mut open: Vec<&Fact> = Vec::new();
        let mut sections: Vec<&Fact> = Vec::new();
        let mut loads: Option<(u32, u32)> = None;
        for fact in &file.scan.facts {
            match fact.kind {
                Kind::Begin if fact.level == 0 => open.push(fact),
                Kind::End if fact.level == 0 => {
                    if let Some(at) = open.iter().rposition(|begin| begin.hash == fact.hash) {
                        fold(open[at].from, fact.from, 1, Fold::Region);
                        open.truncate(at);
                    }
                    if fact.hash == crate::commands::table().document {
                        while let Some(section) = sections.pop() {
                            fold(section.from, fact.from, 1, Fold::Region);
                        }
                    }
                }
                Kind::Section => {
                    while let Some(section) = sections.pop_if(|section| section.level >= fact.level) {
                        fold(section.from, fact.from, 1, Fold::Region);
                    }
                    sections.push(fact);
                }
                Kind::Entry if fact.level == 0 => fold(fact.from, fact.to.saturating_sub(1), 0, Fold::Region),
                Kind::Package => {
                    loads = match loads {
                        // One command can load several.
                        Some((start, end))
                            if text.get(end as usize..fact.from as usize).is_none_or(|gap| gap.trim().is_empty()) =>
                        {
                            Some((start, end.max(fact.to)))
                        }
                        other => {
                            if let Some((start, end)) = other {
                                fold(start, end, 0, Fold::Loads);
                            }
                            Some((fact.from, fact.to))
                        }
                    };
                }
                Kind::Macro if fact.level == MADE => {}
                Kind::Macro | Kind::EnvDef => fold(fact.from, fact.to.saturating_sub(1), 1, Fold::Region),
                _ => {}
            }
        }
        if let Some((start, end)) = loads {
            fold(start, end, 0, Fold::Loads);
        }
        for section in sections {
            fold(section.from, text.trim_end().len() as u32, 0, Fold::Region);
        }
        let mut comment: Option<(u32, u32)> = None;
        let whole = file.unmargined();
        for &start in &file.scan.lines {
            if whole[start as usize..].trim_start_matches([' ', '\t']).starts_with('%') && file.kind != FileKind::Bib {
                comment = Some((comment.map_or(start, |(first, _)| first), start));
            } else if let Some((first, last)) = comment.take() {
                fold(first, last, 0, Fold::Comment);
            }
        }
        found.sort_unstable_by_key(|&(start, end, _)| (start, std::cmp::Reverse(end)));
        found.dedup_by_key(|(start, ..)| *start);
        found
    }
}

/// `width=3cm`: names and numbers in a list of settings.
fn setting(word: &str, start: u32, push: &mut impl FnMut(u32, u32, Paint, u8)) {
    let mut at = start;
    for part in word.split_inclusive([',', '=']) {
        let name = part.trim_end_matches([',', '=']);
        let end = at + name.len() as u32;
        if part.ends_with('=') {
            push(at, end, Paint::Property, 0);
        } else if name.starts_with(|first: char| first.is_ascii_digit()) {
            push(at, end, Paint::Number, 0);
        }
        at += part.len() as u32;
    }
}

/// The word, the paragraph, and all groups, formulas and environments.
fn pairs(tokens: &Tokens, at: u32, out: &mut Vec<(u32, u32)>) {
    let Some(here) = tokens.at(at as usize) else {
        return;
    };
    let all = &tokens.all;
    if !all[here].mark.is_blank() {
        out.push((all[here].start, all[here].end));
    }
    let before = all[..here].iter().rposition(|token| token.mark == Mark::Break);
    let after = all[here..].iter().position(|token| token.mark == Mark::Break);
    let first = before.map_or(0, |index| all[index].end);
    out.push((first, after.map_or(tokens.text.trim_end().len() as u32, |index| all[here + index].start)));
    for (index, token) in all[..=here].iter().enumerate() {
        if token.mate == NONE || token.mate as usize <= index || all[token.mate as usize].end < at {
            continue;
        }
        let mate = token.mate as usize;
        let (mut from, mut to) = (index, mate);
        let mut whole = false;
        if token.mark == Mark::Word {
            // `\begin{name}` and `\end{name}` with their braces.
            let name = tokens.argument(index).map_or(index, |(_, close)| close);
            to = tokens.argument(mate).map_or(mate, |(_, close)| close);
            out.push((all[name].end, all[mate].start));
        } else {
            out.push((token.end, all[mate].start));
            out.push((token.start, all[mate].end));
            // The command that the argument belongs to.
            let mut start = index;
            while let Some(before) = tokens.before(start) {
                match all[before].mark {
                    Mark::Close | Mark::Right if all[before].mate != NONE => start = all[before].mate as usize,
                    Mark::Word => {
                        from = before;
                        whole = true;
                        break;
                    }
                    _ => break,
                }
            }
        }
        // All of its arguments: `\frac{a}` alone is nothing.
        if whole && let Some((_, last)) = tokens.groups(from).last() {
            to = to.max(last);
        }
        out.push((all[from].start, all[to].end));
    }
}
