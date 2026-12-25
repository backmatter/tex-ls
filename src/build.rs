//! What the last run of TeX left behind: the numbers of labels in `.aux` files
//! and the messages in the `.log`. Both are read, TeX is never started.
use crate::hash::{HashedMap, hash};
use crate::project::{FileId, Project, normal};
use crate::rules::{Diagnostic, Severity};
use crate::scan::{Fact, Kind};
use crate::session::Hints;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Numbered {
    pub number: String,
    pub page: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub path: PathBuf,
    /// Counted from zero.
    pub line: u32,
    pub severity: Severity,
    pub text: String,
    /// The last thing that TeX read, if it is a command.
    pub word: String,
}

#[derive(Default)]
pub struct Build {
    pub labels: HashedMap<Numbered>,
    /// The numbers of sections by the letters of their titles, in order.
    pub sections: HashedMap<Vec<String>>,
    pub messages: Vec<Message>,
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
    made.messages = messages(&read(log).unwrap_or_default(), root.parent().unwrap_or(root));
    made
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
            let message = Message {
                path: normal(&folder.join(file)),
                line: line - 1,
                severity,
                text: text.trim().to_owned(),
                word: word.to_owned(),
            };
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
        for build in self.builds.values_mut() {
            build.messages.retain(|message| message.path != path);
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

    /// Messages about a file with their places, without those that say the
    /// same as a diagnostic of the server.
    pub fn compiler_messages(&self, id: FileId, found: &[Diagnostic]) -> Vec<(u32, u32, &Message)> {
        let Some(file) = self.file(id).filter(|_| !self.builds.is_empty()) else {
            return Vec::new();
        };
        let external = &self.config(&file.path).external;
        let lines = &file.scan.lines;
        let mut out: Vec<(u32, u32, &Message)> = Vec::new();
        for message in self.roots_of(id).filter_map(|root| self.builds.get(root)).flat_map(|build| &build.messages) {
            let shown = external.severities.iter().any(|name| *name == message.severity.name());
            let Some(&start) =
                lines.get(message.line as usize).filter(|_| message.path == file.path && shown && external.compiler)
            else {
                continue;
            };
            let end = lines.get(message.line as usize + 1).map_or(file.text.len(), |&end| end as usize);
            let same = |found: &&Diagnostic| {
                found.severity <= Severity::Warning && start <= found.start && (found.start as usize) < end
            };
            if message.severity == Severity::Error && found.iter().any(|found| same(&found)) {
                continue;
            }
            let line = &file.text[start as usize..end];
            let place = match line.find(&message.word).filter(|_| !message.word.is_empty()) {
                Some(at) => (start + at as u32, start + (at + message.word.len()) as u32),
                None => {
                    let blank = line.len() - line.trim_start().len();
                    (start + blank as u32, start + line.trim_end().len().max(blank) as u32)
                }
            };
            if !out.iter().any(|(.., known)| *known == message) {
                out.push((place.0, place.1, message));
            }
        }
        out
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
