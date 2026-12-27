//! What a name refers to, in parts that a program can draw: the picture of a
//! figure, the rows of a table, the first lines of a section.
use crate::hash::hash;
use crate::known::{Nature, known};
use crate::project::{File, FileId, FileKind, Project, Space};
use crate::query::{Site, body, caption, term};
use crate::rows::{Rows, is_table, rows};
use crate::scan::{Fact, Kind};
use crate::words::{Alone, Known, Macro, arguments, group_end, uncommented, words};
use std::collections::BTreeMap;
use std::ops::Range;

/// Everything that is not known or does not apply is empty.
#[derive(Default)]
pub struct About {
    /// `figure`, `table`, `section`, `equation`, `theorem`, `listing`, `algorithm`,
    /// `item`, `slide`, `entry`, `term`, `file` or `picture`.
    pub kind: &'static str,
    /// The kind as the document calls it, such as `Lemma` or `Chapter`.
    pub word: String,
    pub name: String,
    pub site: Option<Site>,
    /// Titles and texts are as [`words`] makes them, with formulas in `$..$`.
    pub title: String,
    pub text: String,
    /// The formula on its own, or the first lines of a program or a file.
    pub source: String,
    /// The commands of the project that the formulas use.
    pub macros: BTreeMap<String, String>,
    /// The facts that load the pictures.
    pub pictures: Vec<(FileId, usize)>,
    pub table: Option<Rows>,
    pub authors: Vec<String>,
    pub year: String,
    pub venue: String,
}

const TITLE: usize = 400;
const TEXT: usize = 320;
const LINES: usize = 10;
const PICTURES: usize = 12;
/// How often a document loads a file, for those that load each other again and again.
const FILES: usize = 4000;

/// Environments that only arrange what is in them.
const PLACES: &str = "document center subequations minipage flushleft flushright landscape threeparttable adjustbox \
    measuredfigure multicols spacing small footnotesize scriptsize samepage appendices abstract column columns";

const THEOREMS: &str = "theorem lemma proposition corollary definition remark example proof claim conjecture assumption \
    axiom property hypothesis observation note exercise problem question fact notation";

const SECTIONS: [&str; 7] = ["Part", "Chapter", "Section", "Subsection", "Subsubsection", "Paragraph", "Subparagraph"];

/// What a text of one file can know about the project.
struct Around<'a>(&'a Project, FileId);

impl Known for Around<'_> {
    fn cite(&self, key: &str) -> Option<String> {
        let (id, fact) = self.0.definitions(Space::Entry, hash(key.as_bytes()), self.1).next()?;
        let about = self.0.about_entry(self.0.file(id).filter(|file| file.kind == FileKind::Bib)?, fact);
        let last = |name: &String| name.rsplit(' ').next().unwrap_or(name).to_owned();
        let authors = match &about.authors[..] {
            [] => return None,
            [one] => last(one),
            [one, two] => format!("{} and {}", last(one), last(two)),
            [first, ..] => format!("{} et al.", last(first)),
        };
        Some(format!("{authors} {}", about.year).trim_end().to_owned())
    }

    fn command(&self, name: &str) -> Option<Macro> {
        let (id, fact) = self.0.definitions(Space::Macro, hash(name.as_bytes()), self.1).next()?;
        let file = self.0.file(id)?;
        Macro::read(file.text.get(fact.from as usize..fact.to as usize)?)
    }
}

fn listed(list: &str, name: &str) -> bool {
    list.split_whitespace().any(|one| one == name)
}

/// Whether an environment holds sentences, and no picture, table or formula.
fn is_running_text(file: &File, begin: &Fact) -> bool {
    let name = file.str(begin);
    matches!(known().nature(begin.hash), None | Some(Nature::Text | Nature::List))
        && !is_table(name)
        && !name.contains("figure")
        && !name.contains("table")
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map(|first| first.to_uppercase().collect::<String>() + letters.as_str()).unwrap_or_default()
}

/// The first lines that say something.
fn first_lines(text: &str, comments: bool) -> String {
    let said = |line: &&str| !line.trim().is_empty() && (comments || !line.trim_start().starts_with('%'));
    let lines: Vec<&str> = text.lines().skip_while(|line| !said(line)).filter(|line| comments || said(line)).collect();
    let indent = |line: &&str| line.len() - line.trim_start().len();
    let least = lines.iter().take(LINES).filter(|line| !line.trim().is_empty()).map(indent).min().unwrap_or(0);
    let shown = lines.iter().take(LINES).map(|line| {
        let line = line.get(least..).unwrap_or_default().trim_end();
        let end = line.char_indices().nth(160).map_or(line.len(), |(at, _)| at);
        &line[..end]
    });
    let mut out = shown.collect::<Vec<_>>().join("\n").trim_end().to_owned();
    if lines[lines.len().min(LINES)..].iter().any(|line| !line.trim().is_empty()) {
        out.push_str("\n…");
    }
    out
}

impl About {
    /// Markdown for a hover.
    pub fn shown(&self) -> String {
        let mut out = format!("`{}`", self.name);
        let parts: Vec<&str> = match self.kind {
            "entry" => vec![&self.title, &self.venue, &self.year, &self.text],
            "term" => vec![&self.title, &self.text],
            _ => vec![&self.title],
        };
        let authors = self.authors.join(", ");
        let parts = std::iter::once(&*authors).chain(parts).filter(|part| !part.is_empty()).collect::<Vec<_>>();
        let word = self.word.to_lowercase();
        let colon = if word.is_empty() || parts.is_empty() { "" } else { ": " };
        let parts = parts.join(if self.kind == "term" { ", " } else { " · " });
        if !word.is_empty() || !parts.is_empty() {
            out.push_str(&format!(" — {word}{colon}{parts}"));
        }
        if !self.text.is_empty() && !matches!(self.kind, "entry" | "term") {
            // Lines stay lines.
            out.push_str(&format!("\n\n{}", self.text.replace('\n', "  \n")));
        }
        if !self.source.is_empty() {
            let language = if self.kind == "equation" { "latex" } else { "" };
            out.push_str(&format!("\n\n```{language}\n{}\n```", self.source));
        }
        if let Some(table) = &self.table {
            let columns = table.columns.min(8);
            let line = |cells: &[crate::rows::Cell]| {
                let mut line = String::from("|");
                let mut width = 0;
                for cell in cells {
                    line.push_str(&format!(" {} {}", cell.text.replace('|', "\\|"), "|".repeat(cell.columns)));
                    width += cell.columns;
                }
                line + &" |".repeat(columns.saturating_sub(width))
            };
            let mut lines: Vec<String> = table.header.iter().take(1).map(|row| line(row)).collect();
            if lines.is_empty() {
                lines.push(line(&[]));
            }
            lines.push(format!("|{}", " --- |".repeat(columns)));
            lines.extend(table.header.iter().skip(1).chain(&table.body).map(|row| line(row)));
            out.push_str(&format!("\n\n{}", lines.join("\n")));
            if table.rows > table.body.len() {
                out.push_str(&format!("\n\n{} of {} rows", table.body.len(), table.rows));
            }
        }
        out
    }
}

impl Project {
    /// What the name under the cursor refers to, and its range.
    pub fn about(&self, id: FileId, offset: usize) -> Option<(About, u32, u32)> {
        if let Some((file, index, fact)) = self.load_at(id, offset) {
            return Some((self.about_load(id, file, index)?, fact.start, fact.end));
        }
        let name = self.name_at(id, offset)?;
        if !matches!(name.space, Space::Label | Space::Entry | Space::Term) {
            return None;
        }
        let (word, from) = self.resolved(&name);
        Some((self.about_name(name.space, hash(word.as_bytes()), from)?, name.start, name.end))
    }

    /// The same for a label, a key of a bibliography or a term by its hash.
    pub fn about_name(&self, space: Space, name: u64, from: FileId) -> Option<About> {
        let mut found = self.definitions(space, name, from);
        let (id, mut fact) = found.next()?;
        // Of labels with one name, the last counts. Which file comes last is not known here.
        if space == Space::Label {
            fact = found.take_while(|(other, _)| *other == id).last().map_or(fact, |(_, last)| last);
        }
        let file = self.file(id)?;
        let mut about = match space {
            Space::Label => self.about_label(id, file, fact),
            Space::Entry if file.kind == FileKind::Bib => self.about_entry(file, fact),
            Space::Entry => {
                let rest = &file.text[fact.end as usize..];
                let rest = rest.split_once('}').map_or(rest, |(_, rest)| rest);
                let ends = ["\\bibitem", "\\end{"].iter().filter_map(|end| rest.find(end)).min();
                let text = words(&rest[..ends.unwrap_or(rest.len())], TITLE, &Around(self, id));
                About { kind: "entry", text, ..About::default() }
            }
            Space::Term => {
                let mut parts =
                    term(&file.text, fact.end as usize).into_iter().map(|part| words(part, TITLE, &Around(self, id)));
                let (title, text) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
                About { kind: "term", title, text, ..About::default() }
            }
            _ => return None,
        };
        about.name = file.name(fact).into_owned();
        about.site = Some(Site { file: id, start: fact.start, end: fact.end, definition: true });
        self.add_macros(id, &mut about);
        Some(about)
    }

    fn about_load(&self, id: FileId, file: &File, index: usize) -> Option<About> {
        let fact = &file.scan.facts[index];
        let name = file.name(fact).into_owned();
        if fact.kind == Kind::Graphics {
            return Some(About { kind: "picture", name, pictures: vec![(id, index)], ..About::default() });
        }
        if matches!(fact.kind, Kind::Package | Kind::Class | Kind::Library) {
            return None;
        }
        let target = self.target(file, index).ok()?;
        let source = first_lines(&self.file(target)?.text, fact.kind == Kind::Listing);
        let site = Some(Site { file: target, start: 0, end: 0, definition: true });
        Some(About { kind: "file", name, site, source, ..About::default() })
    }

    /// The titles of the whole document around a file with their levels, in reading
    /// order: those of a file that is loaded stand where it is loaded. Slides are below
    /// all sections.
    pub fn headings(&self, id: FileId) -> Vec<(u8, About)> {
        let mut roots = self.documents(id).iter().filter_map(|&document| self.document_files(document).first());
        // A chapter can have a document of its own, and another one that loads it.
        let root = match self.documents(id).iter().any(|&one| self.document_files(one).first() == Some(&id)) {
            true => id,
            false => roots.next().copied().unwrap_or(id),
        };
        let mut out = Vec::new();
        let mut reading = vec![(root, 0usize)];
        let mut files = 1usize;
        while let Some((id, index)) = reading.last_mut() {
            let id = *id;
            let Some((file, fact)) = self.file(id).and_then(|file| Some((file, file.scan.facts.get(*index)?))) else {
                reading.pop();
                continue;
            };
            let at = *index;
            *index += 1;
            let found = match fact.kind {
                Kind::Section => About {
                    title: words(file.str(fact), TITLE, &Around(self, id)),
                    word: SECTIONS[usize::from(fact.level).min(6)].to_owned(),
                    kind: "section",
                    ..About::default()
                },
                Kind::Begin if file.str(fact) == "frame" => match self.about_environment(id, file, at, fact) {
                    Some(about) => about,
                    None => continue,
                },
                Kind::Input if files < FILES => {
                    // A file that loads itself is not read again.
                    let target = self.target(file, at).ok().filter(|to| reading.iter().all(|(open, _)| open != to));
                    files += usize::from(target.is_some());
                    reading.extend(target.map(|target| (target, 0)));
                    continue;
                }
                // Nothing behind it is read.
                Kind::End if file.str(fact) == "document" => {
                    reading.pop();
                    continue;
                }
                _ => continue,
            };
            let level = if found.kind == "section" { fact.level.min(6) } else { SECTIONS.len() as u8 };
            let site = Some(Site { file: id, start: fact.start, end: fact.end, definition: true });
            let mut about = About { name: file.name(fact).into_owned(), site, ..found };
            self.add_macros(id, &mut about);
            out.push((level, about));
        }
        out
    }

    /// The environments around a place that are open since the last title, from
    /// the inside out, and the title.
    fn open_at(file: &File, start: u32) -> (Vec<usize>, Option<usize>) {
        let before = file.scan.facts.partition_point(|fact| fact.start < start);
        let (mut closed, mut open) = (0usize, Vec::new());
        for (index, fact) in file.scan.facts[..before].iter().enumerate().rev() {
            match fact.kind {
                Kind::End => closed += 1,
                Kind::Begin if closed > 0 => closed -= 1,
                Kind::Begin => open.push(index),
                Kind::Section if closed == 0 => return (open, Some(index)),
                _ => {}
            }
        }
        (open, None)
    }

    fn about_label(&self, id: FileId, file: &File, label: &Fact) -> About {
        let (open, title) = Self::open_at(file, label.start);
        let is_math = |index: usize| known().nature(file.scan.facts[index].hash).is_some_and(Nature::is_math);
        for (place, &index) in open.iter().enumerate() {
            if is_math(index) {
                // `split` is a part of the `equation` around it.
                let whole = open[place..].iter().take_while(|&&index| is_math(index)).last().copied();
                return self.about_equation(file, whole.unwrap_or(index), label);
            }
            if let Some(about) = self.about_environment(id, file, index, label) {
                return about;
            }
        }
        match title {
            Some(index) => self.about_section(id, file, index),
            None => About { kind: "label", ..About::default() },
        }
    }

    fn about_section(&self, id: FileId, file: &File, index: usize) -> About {
        let fact = &file.scan.facts[index];
        let end = |file: &File, from: usize| {
            let next = file.scan.facts[from..].iter().find(|fact| fact.kind == Kind::Section);
            next.map_or(file.text.len(), |fact| fact.from as usize)
        };
        let mut text = self.first_paragraph(id, file, fact.to as usize..end(file, index + 1));
        // `\section{One}\input{one}`
        if text.is_empty() {
            let inputs = file.scan.facts[index + 1..].iter().take_while(|fact| fact.kind != Kind::Section);
            let input = inputs.enumerate().find(|(_, fact)| fact.kind == Kind::Input).map(|(at, _)| index + 1 + at);
            if let Some(target) = input.and_then(|input| self.target(file, input).ok())
                && let Some(file) = self.file(target)
            {
                text = self.first_paragraph(target, file, 0..end(file, 0));
            }
        }
        About {
            kind: "section",
            word: SECTIONS[usize::from(fact.level).min(6)].to_owned(),
            title: words(file.str(fact), TITLE, &Around(self, id)),
            text,
            ..About::default()
        }
    }

    /// The first paragraph with words in it, up to a float or a formula of its own.
    fn first_paragraph(&self, id: FileId, file: &File, range: Range<usize>) -> String {
        let mut at = range.start;
        while at < range.end {
            let rest = &file.text[at..range.end];
            let blank = rest.match_indices('\n').map(|(line, _)| line + 1).find(|line| {
                let next = rest[*line..].trim_start_matches([' ', '\t', '\r']);
                next.starts_with('\n')
            });
            let formula = [("\\[", "\\]"), ("$$", "$$")].iter().filter_map(|(open, close)| {
                let mut opened = rest.match_indices(open).map(|(from, _)| from);
                // `\\[2pt]` is a line break.
                let from = opened.find(|from| !rest[..*from].ends_with('\\'))?;
                Some((from, rest[from + 2..].find(close).map_or(rest.len(), |to| from + to + 4)))
            });
            let place =
                file.scan.facts.iter().enumerate().find(|(_, fact)| {
                    fact.kind == Kind::Begin && fact.from as usize >= at && !is_running_text(file, fact)
                });
            let place = place.filter(|(_, fact)| (fact.from as usize) < range.end).map(|(index, fact)| {
                let (_, end) = body(file, index);
                let end = file.text[end..].find('}').map_or(end, |close| end + close + 1);
                let is_math = known().nature(fact.hash).is_some_and(Nature::is_math);
                (fact.from as usize - at, end.max(at) - at, is_math)
            });
            let stops = blank.map(|line| (line, line, false)).into_iter().chain(place);
            let stops = stops.chain(formula.map(|(from, to)| (from, to, true)));
            let (stop, next, is_math) = stops.min().unwrap_or((rest.len(), rest.len(), false));
            let text = self.prose(id, file, at..at + stop);
            if !text.is_empty() {
                return if is_math && !text.ends_with('…') { text + " …" } else { text };
            }
            at += next.max(1);
        }
        String::new()
    }

    /// The first words of a part of a file, without what is no sentence there.
    fn prose(&self, id: FileId, file: &File, range: Range<usize>) -> String {
        let (mut out, mut at) = (String::new(), range.start);
        for (index, fact) in file.scan.facts.iter().enumerate() {
            let from = fact.from as usize;
            if from < at || fact.kind != Kind::Begin {
                continue;
            }
            if from >= range.end || out.len() > 8 * TEXT {
                break;
            }
            if is_running_text(file, fact) {
                continue;
            }
            let nature = known().nature(fact.hash);
            let (start, end) = body(file, index);
            let whole = nature == Some(Nature::Math) && !file.text[start..end].contains(['&', '\n']);
            out.push_str(&file.text[at..from]);
            if whole {
                out.push_str(&format!("${}$", formula_of(&uncommented(&file.text[start..end]))));
            } else if nature.is_some_and(Nature::is_math) {
                out.push('…');
            }
            let close = file.text[end..].find('}').map_or(end, |close| end + close + 1);
            at = close.min(range.end);
        }
        out.push_str(
            file.text.get(at..range.end.min(at + 8 * TEXT)).or(file.text.get(at..range.end)).unwrap_or_default(),
        );
        words(&out, TEXT, &Around(self, id))
    }

    fn about_environment(&self, id: FileId, file: &File, index: usize, label: &Fact) -> Option<About> {
        let begin = &file.scan.facts[index];
        let name = file.str(begin);
        let plain = name.trim_end_matches('*');
        if listed(PLACES, plain) {
            return None;
        }
        let nature = known().nature(begin.hash);
        let (start, end) = body(file, index);
        let text = file.text.get(start..end)?;
        let title = caption(file, index).map(|caption| words(caption, TITLE, &Around(self, id))).unwrap_or_default();
        if nature == Some(Nature::List) || matches!(plain, "enumerate" | "itemize" | "description") {
            let at = (label.start as usize).saturating_sub(start).min(text.len());
            let from = text[..at].rfind("\\item").map_or(0, |at| at + 5);
            let to = text[at..].find("\\item").map_or(end, |to| start + at + to);
            let text = self.prose(id, file, start + from..to);
            return Some(About { kind: "item", word: "Item".to_owned(), text, ..About::default() });
        }
        if plain == "frame" {
            let rest = text.trim_start();
            let rest = if rest.starts_with('[') { &rest[group_end(rest, 0, b'[', b']')..] } else { rest };
            let titled = text.find("\\frametitle").map(|at| &text[at + 11..]);
            let title = titled
                .or(rest.starts_with('{').then_some(rest))
                .and_then(|rest| arguments(rest, 0, 1).1.first().copied());
            let title = words(title.unwrap_or_default(), TITLE, &Around(self, id));
            return Some(About { kind: "slide", word: "Slide".to_owned(), title, ..About::default() });
        }
        if let Some((word, note)) = self.theorem(id, file, index) {
            return Some(self.about_theorem(id, file, index, word, note));
        }
        if listed(THEOREMS, plain) {
            let note = text.strip_prefix('[').and_then(|rest| rest.split(']').next());
            return Some(self.about_theorem(id, file, index, plain, note));
        }
        if plain.starts_with("algorithm") {
            // Its caption is the title.
            let said =
                |line: &&str| !line.trim_start().starts_with("\\caption") && !line.trim_start().starts_with("\\label");
            let source = first_lines(&text.lines().filter(said).collect::<Vec<_>>().join("\n"), false);
            return Some(About { kind: "algorithm", word: "Algorithm".to_owned(), title, source, ..About::default() });
        }
        if nature == Some(Nature::Raw) || plain == "listing" {
            return Some(self.about_listing(id, file, index, title));
        }
        let itself = is_table(name);
        let is_table = itself || plain.contains("table");
        if !is_table && !plain.to_ascii_lowercase().contains("figure") && nature != Some(Nature::Float) {
            return None;
        }
        // Tables are often in a file of their own.
        let inside = |fact: &&Fact| start <= fact.from as usize && (fact.from as usize) < end;
        let facts = || file.scan.facts.iter().enumerate().filter(|(_, fact)| inside(fact));
        let around = Around(self, id);
        let own = if itself {
            let close = file.text[end..].find('}').map_or(end, |close| end + close + 1);
            rows(&uncommented(&file.text[begin.from as usize..close]), &around)
        } else {
            rows(&uncommented(text), &around)
        };
        let table = own.or_else(|| {
            facts().filter(|(_, fact)| fact.kind == Kind::Input).find_map(|(index, _)| {
                let target = self.target(file, index).ok()?;
                rows(&uncommented(&self.file(target)?.text), &Around(self, target))
            })
        });
        let pictures = facts().filter(|(_, fact)| fact.kind == Kind::Graphics).map(|(index, _)| (id, index));
        let (kind, word) = if is_table { ("table", "Table") } else { ("figure", "Figure") };
        let pictures = pictures.take(PICTURES).collect();
        Some(About { kind, word: word.to_owned(), title, pictures, table, ..About::default() })
    }

    fn about_theorem(&self, id: FileId, file: &File, index: usize, word: &str, note: Option<&str>) -> About {
        let (start, end) = body(file, index);
        let skip = note.map_or(0, |note| note.len() + 2);
        About {
            kind: "theorem",
            word: capital(word),
            title: words(note.unwrap_or_default(), TITLE, &Around(self, id)),
            text: self.prose(id, file, start + skip..end),
            ..About::default()
        }
    }

    fn about_listing(&self, id: FileId, file: &File, index: usize, title: String) -> About {
        // `listing` has a caption and the program in an environment of its own.
        let inner = file.scan.facts[index + 1..].iter().take_while(|fact| fact.kind != Kind::End);
        let inner = inner.enumerate().find(|(_, fact)| fact.kind == Kind::Begin).map(|(at, _)| index + 1 + at);
        let (start, end) = body(file, inner.unwrap_or(index));
        let text = file.text.get(start..end).unwrap_or_default();
        // The settings and the language of minted are on the first line.
        let line = text.find('\n').unwrap_or(text.len());
        let (options, _, behind) = arguments(text, 0, usize::from(text[..line].contains('{')));
        let settings = options.first().copied().unwrap_or_default();
        let named = settings.find("caption").and_then(|at| settings[at + 7..].trim_start().strip_prefix('='));
        let named = named.map(|value| {
            let value = value.trim_start();
            let group = arguments(value, 0, usize::from(value.starts_with('{'))).1.first().copied();
            group.or(value.split(',').next()).unwrap_or(value)
        });
        let title = if title.is_empty() { words(named.unwrap_or_default(), TITLE, &Around(self, id)) } else { title };
        let behind = if behind > line && options.is_empty() { 0 } else { behind };
        let source = first_lines(&text[behind..], true);
        About { kind: "listing", word: "Listing".to_owned(), title, source, ..About::default() }
    }

    /// The formula that a label numbers: the whole, or its line.
    fn about_equation(&self, file: &File, index: usize, label: &Fact) -> About {
        let (start, end) = body(file, index);
        let at = (label.start as usize).clamp(start, end);
        let name = file.str(&file.scan.facts[index]);
        let plain = name.trim_end_matches('*');
        let text = file.text.get(start..end).unwrap_or_default();
        let one = matches!(plain, "equation" | "displaymath" | "math" | "multline" | "dmath");
        let (from, to) = if one { (0, text.len()) } else { line_of(text, at - start) };
        let line = uncommented(&text[from..to]);
        // `\begin{alignat}{2}`
        let line = if from == 0 && plain.ends_with("alignat") { &line[arguments(&line, 0, 1).2..] } else { &line };
        let line = formula_of(line);
        let source = match plain {
            "multline" | "gather" if line.contains("\\\\") => format!("\\begin{{gathered}}{line}\\end{{gathered}}"),
            "eqnarray" => format!("\\begin{{array}}{{rcl}}{line}\\end{{array}}"),
            "align" | "flalign" | "alignat" | "xalignat" => format!("\\begin{{aligned}}{line}\\end{{aligned}}"),
            _ => line,
        };
        About { kind: "equation", word: "Equation".to_owned(), source, ..About::default() }
    }

    fn about_entry(&self, file: &File, fact: &Fact) -> About {
        let mut about = About { kind: "entry", ..About::default() };
        // In the order of what says most about where it appeared.
        const VENUES: [&str; 10] = [
            "journaltitle",
            "journal",
            "booktitle",
            "maintitle",
            "school",
            "institution",
            "publisher",
            "organization",
            "howpublished",
            "eprinttype",
        ];
        let mut venue = VENUES.len();
        let (mut authors, mut editors) = (Vec::new(), Vec::new());
        crate::bib::fields(&file.text, fact, |name, value| {
            // `journal = acm`, with `@string{acm = {..}}`
            let is_word = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
            let string = is_word.then(|| hash(value.to_ascii_lowercase().as_bytes()));
            let string = string.and_then(|key| {
                let same = |found: &crate::bib::Mention| {
                    hash(file.text[found.start..found.end].to_ascii_lowercase().as_bytes()) == key
                };
                let found =
                    crate::bib::mentions(&file.text).into_iter().find(|found| found.value.is_some() && same(found))?;
                found.value.and_then(|(start, end)| file.text.get(start..end)).map(crate::bib::bare)
            });
            let value = string.unwrap_or(value);
            let said = || words(value, TITLE, &Alone);
            let name = name.to_ascii_lowercase();
            match &*name {
                "title" => about.title = said(),
                "author" => authors = people(value),
                "editor" => editors = people(value),
                "year" => about.year = said(),
                "date" if about.year.is_empty() => {
                    about.year = value.chars().take_while(char::is_ascii_digit).collect()
                }
                _ => {
                    if let Some(rank) = VENUES.iter().position(|one| *one == name).filter(|rank| *rank < venue) {
                        venue = rank;
                        about.venue = said();
                    }
                }
            }
            true
        });
        about.authors = if authors.is_empty() { editors } else { authors };
        about
    }

    /// The commands of the project that the formulas of an answer use, and those
    /// that they use in turn.
    fn add_macros(&self, id: FileId, about: &mut About) {
        let around = Around(self, id);
        let mut texts: Vec<String> = Vec::new();
        texts.push(about.source.clone());
        texts.extend([&about.title, &about.text].into_iter().filter(|text| text.contains('$')).cloned());
        if let Some(table) = &about.table {
            let cells = table.header.iter().chain(&table.body).flatten();
            texts.extend(cells.filter(|cell| cell.text.contains('$')).map(|cell| cell.text.clone()));
        }
        if matches!(about.kind, "listing" | "algorithm" | "file") {
            texts.remove(0);
        }
        while let Some(text) = texts.pop() {
            for (at, _) in text.match_indices('\\') {
                let length = text[at + 1..].bytes().take_while(u8::is_ascii_alphabetic).count();
                let name = &text[at + 1..at + 1 + length];
                if length == 0 || about.macros.len() >= 64 || about.macros.contains_key(name) {
                    continue;
                }
                // Nobody who draws formulas knows of arguments with a default.
                if let Some(own) = around.command(name).filter(|own| own.optional.is_none()) {
                    texts.push(own.body.clone());
                    about.macros.insert(name.to_owned(), own.body);
                }
            }
        }
    }
}

/// `Knuth, Donald and others` as `Donald Knuth`.
fn people(value: &str) -> Vec<String> {
    let (mut out, mut part) = (Vec::new(), Vec::new());
    let mut depth = 0i32;
    let mut end = |part: &mut Vec<&str>| {
        let name = part.join(" ");
        part.clear();
        // Braces keep the name of an institution together.
        let institution = name.starts_with('{') && group_end(&name, 0, b'{', b'}') == name.len();
        let name = match name.split_once(',') {
            Some((last, first)) if !institution => {
                let first = first.rsplit(',').next().unwrap_or(first);
                format!("{} {last}", first.trim())
            }
            _ => name,
        };
        let name = words(&name, 80, &Alone);
        if !name.is_empty() {
            out.push(if name == "others" { "et al.".to_owned() } else { name });
        }
    };
    for word in value.split_whitespace() {
        if word.eq_ignore_ascii_case("and") && depth == 0 {
            end(&mut part);
            continue;
        }
        depth += word.matches('{').count() as i32 - word.matches('}').count() as i32;
        part.push(word);
    }
    end(&mut part);
    out
}

/// A formula without its labels and numbers, on one line.
fn formula_of(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        let command = &rest[at + 1..];
        let length = command.bytes().take_while(u8::is_ascii_alphabetic).count();
        match &command[..length] {
            "label" => rest = &command[arguments(command, length, 1).2..],
            "nonumber" | "notag" => rest = &command[length..],
            _ => {
                let end = length.max(command.chars().next().map_or(0, char::len_utf8));
                out.push_str(&rest[at..at + 1 + end]);
                rest = &command[end..];
            }
        }
    }
    out.push_str(rest);
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    out.trim_end_matches("\\\\").trim().to_owned()
}

/// The line of an `align` that a place is in, with those above that have no number.
fn line_of(text: &str, at: usize) -> (usize, usize) {
    let bytes = text.as_bytes();
    let (mut from, mut index, mut depth) = (0, 0, 0i32);
    let mut unnumbered = false;
    let mut kept = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => index += text[index..].find('\n').unwrap_or(text.len() - index - 1),
            b'{' => index = group_end(text, index, b'{', b'}') - 1,
            b'\\' => {
                let rest = &text[index..];
                if rest.starts_with("\\begin{") {
                    depth += 1;
                } else if rest.starts_with("\\end{") {
                    depth -= 1;
                } else if rest.starts_with("\\nonumber") || rest.starts_with("\\notag") {
                    unnumbered = true;
                } else if rest.starts_with("\\\\") && depth == 0 {
                    if at < index {
                        return (kept, index);
                    }
                    from = index + 2;
                    if !unnumbered {
                        kept = from;
                    }
                    unnumbered = false;
                }
                index += 1;
            }
            _ => {}
        }
        index += 1;
    }
    (kept.min(from), text.len())
}
