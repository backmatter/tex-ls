//! What the last run of TeX left behind: the numbers of labels in `.aux` files,
//! the messages in the `.log`, and those of BibTeX or Biber in the `.blg`. texe
//! writes `.diagnostics.json` next to the log, which knows more and is read
//! instead of it. TeX is never started.
use crate::hash::{HashedMap, hash};
use crate::project::{File, FileId, FileKind, Project, normal};
use crate::rules::{Diagnostic, Severity};
use crate::scan::{Fact, Kind};
use crate::session::Hints;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Numbered {
    pub number: String,
    pub page: String,
    pub title: String,
}

/// A part of a line in a file that TeX has read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    /// Empty if a message only names an entry.
    pub path: PathBuf,
    /// Counted from zero.
    pub line: u32,
    /// The first letter and the one behind the last, counted from zero. Without
    /// them it is the whole line.
    pub columns: Option<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub spot: Spot,
    /// The entry that the message is about, or nothing.
    pub key: String,
    pub severity: Severity,
    pub text: String,
    /// The last thing that TeX read, if it is a command, or what BibTeX names.
    pub word: String,
    /// The program that says so.
    pub source: &'static str,
    /// What kind of mistake it is, or nothing. texe and Shipout use the names
    /// of our rules.
    pub code: String,
    pub related: Vec<(Spot, String)>,
    /// Titles, places and new texts. Each of them repairs the mistake.
    pub fixes: Vec<(String, Spot, String)>,
}

impl Message {
    fn new(spot: Spot, severity: Severity, text: &str, word: &str, source: &'static str) -> Self {
        let (text, word) = (text.trim().to_owned(), word.to_owned());
        let (key, code, related, fixes) = Default::default();
        Self { spot, key, severity, text, word, source, code, related, fixes }
    }

    /// Whether BibTeX or Biber says it.
    pub fn is_cited(&self) -> bool {
        matches!(self.source, "bibtex" | "biber")
    }
}

#[derive(Default)]
pub struct Build {
    pub labels: HashedMap<Numbered>,
    /// The numbers of sections by the letters of their titles, in order.
    pub sections: HashedMap<Vec<String>>,
    pub messages: Vec<Message>,
    /// Files were changed since then.
    pub is_old: bool,
}

/// The contents of `{...}` at the start of a text, and what follows.
fn group(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix('{')?;
    let mut depth = 0usize;
    let mut escaped = false;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'{' => depth += 1,
            b'}' if depth == 0 => return Some((&text[..at], &text[at + 1..])),
            b'}' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Text without the commands that only TeX understands.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['\\', '{', '}', '~']) {
        out.push_str(&rest[..at]);
        let command = &rest[at..];
        if let Some(behind) = command.strip_prefix('\\') {
            let name = behind.bytes().take_while(u8::is_ascii_alphabetic).count();
            // `\relax `, `\protect ` and fonts vanish; `\&` is what it prints.
            let skip = if name == 0 { 1 } else { name + 1 };
            rest = if name == 0 { &command[skip..] } else { command[skip..].trim_start_matches(' ') };
            if name == 0
                && let Some(first) = rest.chars().next()
            {
                out.push(first);
                rest = &rest[first.len_utf8()..];
            }
        } else {
            out.push_str(if command.starts_with('~') { " " } else { "" });
            rest = &command[1..];
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

/// Identifies a title by what is printed of it, however it is written.
fn letters(title: &str) -> u64 {
    let letters: String = title.chars().filter(|letter| letter.is_alphanumeric()).collect();
    hash(letters.as_bytes())
}

/// Reads what TeX wrote while it built a main file. `read` gets texts of files.
pub fn read(log: &Path, root: &Path, read: impl Fn(&Path) -> Option<String>) -> Build {
    let mut made = Build::default();
    let mut pending = vec![log.with_extension("aux")];
    let mut seen = HashSet::new();
    let folder = log.parent().unwrap_or(log);
    while let Some(path) = pending.pop() {
        if seen.len() < 1000
            && seen.insert(path.clone())
            && let Some(text) = read(&path)
        {
            pending.extend(labels(&text, &mut made).iter().map(|name| folder.join(name)));
        }
    }
    let folder = root.parent().unwrap_or(root);
    made.messages = bibliography(&read(&log.with_extension("blg")).unwrap_or_default(), folder);
    let path = log.with_extension("diagnostics.json");
    let known = read(&path).and_then(|text| diagnostics(&text, path.parent()?, root));
    let mut others = known.unwrap_or_else(|| messages(&read(log).unwrap_or_default(), folder));
    others.retain(|other| {
        let same = |message: &Message| message.spot.path == other.spot.path && message.spot.line == other.spot.line;
        other.code != "generated-files" || !made.messages.iter().any(same)
    });
    others.append(&mut made.messages);
    made.messages = others;
    made
}

/// The folder of the project in which texe has written diagnostics.
pub fn project_of(text: &str, folder: &Path) -> Option<PathBuf> {
    let value: Value = serde_json::from_str(text).ok()?;
    Some(normal(&folder.join(value["root"].as_str()?)))
}

/// Reads the diagnostics that texe has written into a folder, or nothing if they
/// are something else. What is not known in them does not matter.
pub fn diagnostics(text: &str, folder: &Path, root: &Path) -> Option<Vec<Message>> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value["schema"] != "texe.diagnostics/v1" {
        return None;
    }
    let project = folder.join(value["root"].as_str()?);
    let spot = |place: &Value| {
        let number = |name: &str| Some(u32::try_from(place[name].as_u64()?).ok()?.saturating_sub(1));
        Some(Spot {
            path: normal(&project.join(place["file"].as_str()?)),
            line: number("line")?,
            columns: number("column").zip(number("end_column")).filter(|(start, end)| start <= end),
        })
    };
    let mut out = Vec::new();
    for item in value["diagnostics"].as_array()? {
        let list = |name: &str| item[name].as_array().into_iter().flatten();
        let string = |name: &str| item[name].as_str().unwrap_or_default();
        let code = string("code");
        let severity = match string("severity") {
            "error" => Severity::Error,
            "warning" => Severity::Warning,
            _ if code.starts_with("loose-") => Severity::Hint,
            _ => Severity::Information,
        };
        let text = string("message");
        if text.is_empty() {
            continue;
        }
        let related: Vec<(Spot, String)> =
            list("related").filter_map(|one| Some((spot(one)?, one["label"].as_str()?.to_owned()))).collect();
        let mut words = vec![text.to_owned()];
        // It says what the other places have to do with this one.
        words.extend((!related.is_empty()).then(|| string("label").to_owned()));
        words.extend(list("notes").filter_map(|note| Some(note.as_str()?.to_owned())));
        words.extend(item["similar"].as_u64().filter(|more| *more > 0).map(|more| format!("and {more} more like it")));
        words.push(string("help").to_owned());
        words.retain(|part| !part.is_empty());
        // What has no place is about the whole document.
        let top = Spot { path: root.to_owned(), line: 0, columns: None };
        let place = spot(item).unwrap_or(top);
        let word = quoted(text, '`').unwrap_or_default();
        let mut message = Message::new(place, severity, &words.join("\n"), word, "texe");
        code.clone_into(&mut message.code);
        for place in list("also_at").filter_map(spot) {
            out.push(Message { spot: place, ..message.clone() });
        }
        message.related = related;
        let fixes = list("fixes").filter_map(|fix| {
            let place = spot(fix).filter(|place| place.columns.is_some())?;
            Some((fix["title"].as_str()?.to_owned(), place, fix["replacement"].as_str()?.to_owned()))
        });
        message.fixes = fixes.collect();
        out.push(message);
    }
    Some(out)
}

/// Reads labels, and returns the `.aux` files that this one includes.
pub fn labels(text: &str, out: &mut Build) -> Vec<String> {
    let mut more = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("\\@input") {
            more.extend(group(rest).map(|(name, _)| name.to_owned()));
            continue;
        }
        if let Some(at) = line.find("\\contentsline {").filter(|_| line.starts_with("\\@writefile{toc}")) {
            // `\contentsline {section}{\numberline {1.2}Title}{7}..`
            let title = group(&line[at + 14..]).and_then(|(_, rest)| group(rest));
            let numbered = title.and_then(|(title, _)| group(title.strip_prefix("\\numberline ")?));
            if let Some((number, title)) = numbered {
                out.sections.entry(letters(&plain(title))).or_default().push(plain(number));
            }
            continue;
        }
        let Some((name, value)) = line.strip_prefix("\\newlabel").and_then(group) else {
            continue;
        };
        // `cleveref` and others keep more about a label below another name.
        let Some((value, _)) = group(value).filter(|_| !name.contains('@')) else {
            continue;
        };
        let mut parts = [""; 3];
        let mut rest = value;
        for part in &mut parts {
            let Some((found, after)) = group(rest) else {
                break;
            };
            (*part, rest) = (found, after);
        }
        let [number, page, title] = parts.map(plain);
        out.labels.insert(hash(name.as_bytes()), Numbered { number, page, title });
    }
    more
}

/// Lines as they were before TeX broke them at 79 characters.
fn lines(log: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in log.lines() {
        match out.last_mut().filter(|_| open) {
            Some(last) => last.push_str(line),
            None => out.push(line.to_owned()),
        }
        open = line.len() == 79 || line.chars().count() == 79;
    }
    out
}

/// A file name behind `(` in the log.
fn file_name(text: &str) -> Option<&str> {
    let text = match text.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => text.split([' ', '(', ')', '{', '[', '<']).next()?,
    };
    let (_, ending) = text.rsplit('/').next()?.rsplit_once('.')?;
    (!ending.is_empty() && ending.len() < 6 && ending.bytes().all(|byte| byte.is_ascii_alphanumeric())).then_some(text)
}

/// The number behind a word, such as `on input line 12.`
fn number_after(text: &str, word: &str) -> Option<u32> {
    let rest = &text[text.rfind(word)? + word.len()..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    rest[..digits].parse().ok()
}

/// `folder` is where TeX ran.
pub fn messages(log: &str, folder: &Path) -> Vec<Message> {
    let lines = lines(log);
    let mut out: Vec<Message> = Vec::new();
    // `None` for brackets that open something else.
    let mut files: Vec<Option<&str>> = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index].as_str();
        index += 1;
        let current = files.iter().rev().flatten().next().copied();
        let mut add = |file: Option<&str>, line: u32, severity: Severity, text: &str, word: &str| {
            let (Some(file), true) = (file, line > 0) else {
                return;
            };
            let spot = Spot { path: normal(&folder.join(file)), line: line - 1, columns: None };
            let message = Message::new(spot, severity, text, word, "tex");
            if !out.contains(&message) {
                out.push(message);
            }
        };
        // `! Undefined control sequence.`, or with `-file-line-error`
        // `./main.tex:12: Undefined control sequence.`
        let placed = || {
            let (head, text) = line.split_once(": ")?;
            let (file, number) = head.rsplit_once(':')?;
            Some((file_name(file).filter(|name| *name == file)?, number.parse::<u32>().ok()?, text))
        };
        let placed = placed();
        if let Some(text) = line.strip_prefix("! ").or(placed.map(|(_, _, text)| text)) {
            let mut text = text.trim_start_matches("LaTeX Error: ").to_owned();
            let mut place = placed.map(|(file, number, _)| (Some(file), number));
            let mut word = String::new();
            for (ahead, next) in lines[index..].iter().take(16).enumerate() {
                if next.starts_with("! ") {
                    break;
                }
                let rest = next.strip_prefix("l.").unwrap_or_default();
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                if digits > 0 {
                    place = place.or(Some((current, rest[..digits].parse().unwrap_or_default())));
                    let read = rest.trim_end();
                    let start = read.rfind('\\').unwrap_or(read.len());
                    if read[start..].bytes().skip(1).all(|byte| byte.is_ascii_alphabetic() || byte == b'@') {
                        word = read[start..].to_owned();
                    }
                    index += ahead + 1;
                    break;
                }
                // `<argument>` and the like show where TeX is, not what is wrong.
                if ahead == 0 && !text.ends_with(['.', '!', '?']) && !next.starts_with('<') && !next.trim().is_empty() {
                    text.push(' ');
                    text.push_str(next.trim());
                }
            }
            if text.starts_with("Undefined control sequence") && !word.is_empty() {
                text = format!("Undefined control sequence `{word}`");
            }
            if let Some((file, number)) = place {
                add(file, number, Severity::Error, &text, &word);
            }
            continue;
        }
        if let Some(at) = line.find(" Warning: ")
            && matches!(line.split(' ').next(), Some("LaTeX" | "Package" | "Class" | "pdfTeX" | "Module"))
            && at < 60
        {
            let source = line[..at].split(' ').nth(1).unwrap_or_default();
            let mut text = line[at + 10..].trim().to_owned();
            // Further lines start with the name in brackets.
            while let Some(next) = lines.get(index) {
                let more = next.strip_prefix('(').and_then(|next| next.strip_prefix(source)?.strip_prefix(')'));
                match more.filter(|_| !source.is_empty()) {
                    Some(more) => text.extend([" ", more.trim()]),
                    None if source.is_empty() && !text.ends_with('.') && !next.trim().is_empty() => {
                        text.extend([" ", next.trim()])
                    }
                    None => break,
                }
                index += 1;
            }
            // The server knows these without a run, and more recently.
            let ours =
                ["undefined on input", "undefined references", "Rerun", "rerun", "multiply", "undefined citations"];
            if let Some(number) = number_after(&text, "input line ")
                && !ours.iter().any(|known| text.contains(known))
            {
                let end = text.rfind(" on input line").unwrap_or(text.len());
                let named = if matches!(source, "" | "Font") { String::new() } else { format!("{source}: ") };
                add(current, number, Severity::Warning, &format!("{named}{}", &text[..end]), "");
            }
            continue;
        }
        if line.starts_with("Overfull \\") || line.starts_with("Underfull \\") {
            let number = number_after(line, "at lines ").or_else(|| number_after(line, "at line "));
            let end = line.find(" in ").or(line.find(" detected")).or(line.find(" has occurred")).unwrap_or(line.len());
            let severity = if line.starts_with('O') { Severity::Information } else { Severity::Hint };
            if let Some(number) = number {
                add(current, number, severity, &line[..end], "");
            }
            continue;
        }
        let mut rest = line;
        while let Some(at) = rest.find(['(', ')']) {
            let is_open = rest.as_bytes()[at] == b'(';
            rest = &rest[at + 1..];
            if is_open {
                files.push(file_name(rest));
            } else {
                files.pop();
            }
        }
    }
    out
}

/// What is between two quotation marks of a kind.
fn quoted(text: &str, mark: char) -> Option<&str> {
    text.split(mark).nth(1).filter(|inner| !inner.is_empty())
}

/// Messages of BibTeX or Biber. `folder` is where they ran.
pub fn bibliography(blg: &str, folder: &Path) -> Vec<Message> {
    let mut out: Vec<Message> = Vec::new();
    let mut add = |place: Result<(&str, u32), &str>, severity, text: &str, word: &str, source| {
        let (path, line, key) = match place {
            Ok((file, line)) if file.ends_with(".bib") => (normal(&folder.join(file)), line.saturating_sub(1), ""),
            Ok(_) => return,
            Err(key) => (PathBuf::new(), 0, key),
        };
        let mut message = Message::new(Spot { path, line, columns: None }, severity, text, word, source);
        key.clone_into(&mut message.key);
        if !out.contains(&message) {
            out.push(message);
        }
    };
    // `--line 4 of file refs.bib`
    let place_in = |text: &str| -> Option<(usize, String, u32)> {
        let at = text.find("--line ")?;
        let (number, file) = text[at + 7..].split_once(" of file ")?;
        Some((at, file.trim().to_owned(), number.parse().ok()?))
    };
    let mut file = String::new();
    let mut lines = blg.lines().peekable();
    let mut last = "";
    while let Some(line) = lines.next() {
        // `[309] Utils.pm:410> WARN - Duplicate entry key: 'x' in file ..`
        let level = [("WARN - ", Severity::Warning), ("ERROR - ", Severity::Error), ("INFO - ", Severity::Hint)];
        let found = level.iter().find_map(|(name, severity)| {
            let (head, text) = line.split_once(name)?;
            (head.is_empty() || head.ends_with("> ")).then_some((*severity, text))
        });
        if let Some((severity, text)) = found {
            if severity == Severity::Hint {
                if text.contains("data source") {
                    file = quoted(text, '\'').unwrap_or_default().to_owned();
                }
            } else if let Some(rest) = text.strip_prefix("BibTeX subsystem: ") {
                let parts = rest.split_once(", line ");
                let parts = parts.and_then(|(name, rest)| Some((name, rest.split_once(", ")?)));
                if let Some((name, (number, text))) = parts {
                    // Older ones name a copy of the file with the same lines.
                    let name = if name.ends_with(".bib") { name } else { &file };
                    let word = quoted(text, '"').unwrap_or_default();
                    add(Ok((name, number.parse().unwrap_or(1))), severity, text, word, "biber");
                }
            } else if let Some(key) = biber_key(text) {
                let text = text.trim_start_matches("Datamodel: ");
                // These are reported without a run.
                let ours = ["I didn't find a database entry", "Duplicate entry key", "but not created"];
                if !ours.iter().any(|part| text.contains(part)) {
                    let word = text.split_once("field '").and_then(|(_, rest)| rest.split('\'').next());
                    add(Err(key), severity, text, word.unwrap_or_default(), "biber");
                }
            }
            continue;
        }
        if let Some(text) = line.strip_prefix("Warning--") {
            if let Some((0, file, number)) = lines.peek().and_then(|next| place_in(next)) {
                add(Ok((&file, number)), Severity::Warning, text, quoted(text, '"').unwrap_or_default(), "bibtex");
            } else if let Some((what, key)) = text.rsplit_once(" in ").filter(|(_, key)| !key.contains(' ')) {
                let word = what.strip_prefix("empty ").unwrap_or_default();
                add(Err(key), Severity::Warning, text, word, "bibtex");
            }
        } else if let Some((at, file, number)) = place_in(line) {
            if at == 0 {
                // The place of a warning, or of an error in the line above it.
            } else if line.starts_with("while executing") {
                let key = last.rsplit_once(" for entry ").map(|(_, key)| key.trim());
                if let Some(key) = key.filter(|key| !key.is_empty() && !key.contains(' ')) {
                    add(Err(key), Severity::Error, last, "", "bibtex");
                }
            } else {
                add(Ok((&file, number)), Severity::Error, line[..at].trim_end_matches('-'), "", "bibtex");
            }
        }
        last = line;
    }
    out
}

/// The entry that a message of Biber is about.
fn biber_key(text: &str) -> Option<&str> {
    ["entry key: ", "ntry ", "in entry ", "entry for ", "key "].iter().find_map(|before| {
        let (_, rest) = text.split_once(before)?;
        let key = rest.strip_prefix(['\'', '"'])?.split(['\'', '"']).next()?;
        (!key.is_empty()).then_some(key)
    })
}

/// Where a part of a line is in a text.
fn place(file: &File, spot: &Spot, word: &str) -> Option<(u32, u32)> {
    let lines = &file.scan.lines;
    let start = *lines.get(spot.line as usize)? as usize;
    let end = lines.get(spot.line as usize + 1).map_or(file.text.len(), |&end| end as usize);
    let line = file.text[start..end].trim_end_matches(['\n', '\r']);
    let at = |count: u32| {
        let mut places = line.char_indices().map(|(at, _)| at).chain([line.len()]);
        places.nth(count as usize)
    };
    let columns = spot.columns.and_then(|(from, to)| at(from).zip(at(to)));
    let named = || line.find(word).filter(|_| !word.is_empty()).map(|at| (at, at + word.len()));
    let (from, to) = columns.or_else(named).unwrap_or_else(|| {
        let blank = line.len() - line.trim_start().len();
        (blank, line.trim_end().len().max(blank))
    });
    Some(((start + from) as u32, (start + to) as u32))
}

/// Whether the server says the same as a message, or knows an error that is the
/// reason for it.
fn is_told(message: &Message, found: &[Diagnostic], start: u32, end: u32) -> bool {
    let is_bib = message.is_cited();
    found.iter().filter(|found| start <= found.start && found.start < end).any(|found| match message.severity {
        Severity::Error => found.severity <= Severity::Warning,
        _ => {
            is_bib
                && (found.severity == Severity::Error
                    || !message.word.is_empty() && found.message.contains(&format!("`{}`", message.word)))
        }
    })
}

impl Build {
    /// Keeps only what is about some files. It also says whether BibTeX or Biber
    /// has read them.
    pub fn retain(&mut self, mut is_same: impl FnMut(&Path, bool) -> bool) {
        self.messages.retain_mut(|message| {
            let is_cited = message.is_cited();
            message.related.retain(|(spot, _)| is_same(&spot.path, is_cited));
            message.fixes.retain(|(_, spot, _)| is_same(&spot.path, is_cited));
            is_same(&message.spot.path, is_cited)
        });
    }

    /// Whether the reason for a message can be gone, because it is somewhere
    /// else. The server looks for these things in the texts of now.
    fn is_outdated(&self, message: &Message, project: &Project, root: &Path) -> bool {
        match message.code.as_str() {
            "undefined-reference" | "undefined-citation" | "duplicate-label" | "duplicate-entry" => self.is_old,
            "file-not-found" => {
                self.is_old || project.id(&normal(&root.with_file_name("").join(&message.word))).is_some()
            }
            _ => false,
        }
    }
}

/// A message of the last build with its place.
pub struct Placed<'a> {
    pub start: u32,
    pub end: u32,
    pub message: &'a Message,
    /// The server says the same.
    pub is_told: bool,
}

impl Project {
    /// Takes over what a run of TeX left behind for a main file.
    pub fn built(&mut self, root: &Path, build: Option<Build>) {
        match build {
            Some(build) => self.builds.insert(root.to_owned(), build),
            None => self.builds.remove(root),
        };
        if let Some(id) = self.id(root) {
            for file in self.siblings(id) {
                self.touch(file);
            }
        }
    }

    /// The messages of a file that is not the one TeX has read any more.
    pub fn forget_messages(&mut self, path: &Path) {
        let is_bib = self.kind(path) == Some(FileKind::Bib);
        for build in self.builds.values_mut() {
            build.is_old = true;
            build.retain(|other, _| other != path && !(is_bib && other.as_os_str().is_empty()));
        }
    }

    /// Paths of the main files of all documents with this file.
    pub fn roots_of(&self, id: FileId) -> impl Iterator<Item = &Path> {
        let documents = self.documents(id).iter();
        documents.filter_map(|&document| Some(self.file(*self.document_files(document).first()?)?.path.as_path()))
    }

    pub fn number(&self, id: FileId, label: u64) -> Option<&Numbered> {
        if self.builds.is_empty() {
            return None;
        }
        self.roots_of(id).find_map(|root| self.builds.get(root)?.labels.get(&label))
    }

    /// The number that a section had when the document was built.
    pub fn section_number(&self, id: FileId, fact: &Fact) -> Option<&str> {
        if self.builds.is_empty() {
            return None;
        }
        let file = self.file(id)?;
        let key = letters(&plain(file.str(fact)));
        let numbers = self.roots_of(id).find_map(|root| self.builds.get(root)?.sections.get(&key))?;
        if let [number] = &numbers[..] {
            return Some(number);
        }
        // Sections with one title are told apart by their order below the
        // section that they are in, if TeX saw as many of them there.
        let sections = || file.scan.facts.iter().filter(|one| one.kind == Kind::Section);
        let above = sections().take_while(|one| one.start < fact.start).filter(|one| one.level < fact.level).last();
        let above = above.and_then(|above| Some((above, self.section_number(id, above)?)));
        let (from, to) = above.map_or((0, u32::MAX), |(above, _)| {
            let next = sections().find(|one| one.start > above.start && one.level <= above.level);
            (above.start, next.map_or(u32::MAX, |next| next.start))
        });
        let inside = |number: &&String| {
            above.is_none_or(|(_, above)| number.strip_prefix(above).is_some_and(|rest| rest.starts_with('.')))
        };
        let same = || sections().filter(|one| one.hash == fact.hash && one.start > from && one.start < to);
        let place = same().position(|one| one.start == fact.start)?;
        (same().count() == numbers.iter().filter(inside).count())
            .then(|| numbers.iter().filter(inside).nth(place))?
            .map(String::as_str)
    }

    /// Messages about a file with their places.
    pub fn compiler_messages(&self, id: FileId, found: &[Diagnostic]) -> Vec<Placed<'_>> {
        let Some(file) = self.file(id).filter(|_| !self.builds.is_empty()) else {
            return Vec::new();
        };
        let config = self.config(&file.path);
        if !config.external.compiler {
            return Vec::new();
        }
        let is_shown = |message: &Message| {
            // What the user does not want to hear from us either. An error has
            // stopped the build all the same.
            (message.severity == Severity::Error || !config.ignore.contains(&message.code.as_str()))
                && config.external.severities.iter().any(|name| *name == message.severity.name())
        };
        let entry = |is_it: &dyn Fn(&Fact) -> bool| {
            let mut entries = file.scan.facts.iter().filter(|fact| fact.kind == Kind::Entry);
            entries.find(|fact| file.kind == FileKind::Bib && is_it(fact))
        };
        let mut out: Vec<Placed> = Vec::new();
        let builds = self.roots_of(id).filter_map(|root| Some((root, self.builds.get(root)?)));
        for (root, build, message) in
            builds.flat_map(|(root, build)| build.messages.iter().map(move |m| (root, build, m)))
        {
            if !is_shown(message)
                || out.iter().any(|known| known.message == message)
                || build.is_outdated(message, self, root)
            {
                continue;
            }
            let (start, end, is_told) = if !message.key.is_empty() {
                let Some(entry) = entry(&|fact| file.str(fact) == message.key) else { continue };
                (entry.start, entry.end, is_told(message, found, entry.from, entry.to))
            } else if message.spot.path != file.path {
                continue;
            } else {
                let Some((start, end)) = place(file, &message.spot, &message.word) else { continue };
                let is_told = if message.code.is_empty() {
                    let line = file.scan.lines[message.spot.line as usize];
                    let next = file.scan.lines.get(message.spot.line as usize + 1).copied();
                    // The error may be in the entry that ends there.
                    let entry = entry(&|fact| fact.from <= line && line < fact.to);
                    let from = entry.map_or(line, |entry| entry.from);
                    is_told(message, found, from, next.unwrap_or(file.text.len() as u32))
                } else {
                    let others = message.related.iter().map(|(spot, _)| spot);
                    let others = others.chain(message.fixes.iter().map(|(_, spot, _)| spot));
                    let others = others.filter(|spot| spot.path == file.path);
                    let others: Vec<_> = others.filter_map(|spot| place(file, spot, "")).collect();
                    let touches = |found: &Diagnostic, (start, end)| found.start <= end && start <= found.end;
                    found.iter().any(|found| {
                        // The server may find it where the reason is.
                        found.code == message.code
                            && (touches(found, (start, end)) || others.iter().any(|&other| touches(found, other)))
                            || found.severity == Severity::Error
                                && message.severity == Severity::Error
                                && touches(found, (start, end))
                    })
                };
                (start, end, is_told)
            };
            out.push(Placed { start, end, message, is_told });
        }
        out
    }

    /// Where a place of the last build is now, if its file has not changed.
    pub fn spot(&self, spot: &Spot) -> Option<(FileId, u32, u32)> {
        let id = self.id(&spot.path)?;
        let (start, end) = place(self.file(id)?, spot, "")?;
        Some((id, start, end))
    }

    /// Small texts behind labels and references, and whether they are from the
    /// last build.
    pub fn hints(&self, id: FileId, (start, end): (u32, u32), wanted: &Hints) -> Vec<(u32, String, bool)> {
        let Some(file) = self.file(id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for fact in file.scan.facts.iter().filter(|fact| start <= fact.end && fact.end <= end) {
            let definition = match fact.kind {
                Kind::Label if wanted.definitions => true,
                Kind::Ref if wanted.references => false,
                _ => continue,
            };
            let command = &file.text[fact.from as usize..fact.start as usize];
            let built = self.number(id, fact.hash).map(|label| {
                if !definition && command.contains("pageref") {
                    if wanted.pages { &label.page } else { "" }
                } else if !definition && command.contains("nameref") {
                    if wanted.names { &label.title } else { "" }
                } else {
                    &label.number
                }
            });
            let mut text = built.unwrap_or_default().to_owned();
            let from_build = !text.is_empty();
            if !from_build && definition && wanted.context {
                self.describe(file, fact, &mut text);
            }
            if text.is_empty() {
                continue;
            }
            if text.chars().count() > wanted.longest {
                text = text.chars().take(wanted.longest.saturating_sub(1)).chain(['…']).collect();
            }
            // Behind the brace, where it does not look like a part of the name.
            let brace = file.text[fact.end as usize..].starts_with('}');
            out.push((fact.end + u32::from(brace), text, from_build));
        }
        out
    }
}
