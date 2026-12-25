//! What fits at the cursor, and what its place expects.
use crate::commands::{Role, table};
use crate::hash::hash;
use crate::installed::Installed;
use crate::known::{Item, Nature, arguments, known};
use crate::library::{NAMED, signature};
use crate::project::{File, FileId, FileKind, Project, Space};
use crate::query::contains;
use crate::scan::{Fact, Fault, Kind};
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Command,
    Environment,
    /// A label, a bibliography key or a term.
    Reference,
    Package,
    File,
    Folder,
    /// A setting or a field.
    Key,
    Value,
    Color,
}

/// A thing that fits at the cursor. Its description is made when it is written.
pub struct Completion<'a> {
    pub label: Cow<'a, str>,
    pub sort: Sort,
    /// What is typed instead of the label. `Some` with tab stops.
    pub snippet: Option<String>,
    /// A package that has to be loaded for it.
    pub needs: Option<&'a str>,
    /// The package that defines it, or nothing.
    pub package: &'a str,
    pub source: Source<'a>,
}

/// What describes a completion.
pub enum Source<'a> {
    None,
    Fact(&'a File, &'a Fact),
    Text(Cow<'a, str>),
}

/// Files that fit: the host looks for them, because this part reads no folders.
#[derive(Debug, PartialEq, Eq)]
pub struct Files {
    /// Endings without a dot.
    pub endings: &'static [&'static str],
    /// TeX adds the first ending itself.
    pub bare: bool,
}

pub struct Answer<'a> {
    /// Where the text starts that a completion replaces.
    pub start: usize,
    /// Behind the cursor, up to where it goes.
    pub end: usize,
    pub items: Vec<Completion<'a>>,
    pub files: Option<Files>,
}

const IMAGES: &[&str] = &["pdf", "png", "jpg", "jpeg", "eps", "svg", "mps", "bmp"];
const COLORS: &[&str] = &[
    "red",
    "green",
    "blue",
    "cyan",
    "magenta",
    "yellow",
    "black",
    "gray",
    "white",
    "darkgray",
    "lightgray",
    "brown",
    "lime",
    "olive",
    "orange",
    "pink",
    "purple",
    "teal",
    "violet",
];
const COUNTERS: &[&str] = &[
    "part",
    "chapter",
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
    "page",
    "figure",
    "table",
    "equation",
    "footnote",
    "enumi",
    "enumii",
    "enumiii",
    "secnumdepth",
    "tocdepth",
];

/// The argument that the cursor is in.
#[derive(Debug, PartialEq, Eq)]
pub struct Place<'a> {
    /// The command, or for `\begin{x}[..` the environment with `true`.
    pub command: &'a str,
    pub environment: bool,
    /// `[...]` and not `{...}`.
    pub optional: bool,
    /// Arguments in front of this one, optional ones included.
    pub before: Vec<&'a str>,
    /// How many of them are `{...}`.
    pub groups: usize,
    /// Where the argument starts.
    pub open: usize,
    /// Where the command starts.
    pub start: usize,
}

/// Finds the innermost argument around the end of `text`.
pub fn place(text: &str) -> Option<Place<'_>> {
    let bytes = text.as_bytes();
    let mut closed: Vec<u8> = Vec::new();
    let mut at = bytes.len();
    let limit = at.saturating_sub(4000);
    let escaped = |at: usize| bytes[..at].iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 1;
    while at > limit {
        at -= 1;
        let byte = bytes[at];
        match byte {
            b'}' | b']' if !escaped(at) => closed.push(if byte == b'}' { b'{' } else { b'[' }),
            b'{' | b'[' if !escaped(at) => {
                if closed.last() == Some(&byte) {
                    closed.pop();
                    continue;
                }
                // `[0,1)` in a formula opens nothing.
                if byte == b'[' && !closed.is_empty() {
                    continue;
                }
                match owner(text, at) {
                    Some(found) => return Some(found),
                    None if byte == b'[' => {}
                    None => return None,
                }
                closed.clear();
            }
            b'\n' if text[at + 1..].trim_start_matches([' ', '\t', '\r']).starts_with('\n') => return None,
            _ => {}
        }
    }
    None
}

/// The command in front of the bracket at `open`.
fn owner(text: &str, open: usize) -> Option<Place<'_>> {
    let optional = text.as_bytes()[open] == b'[';
    let (mut before, mut groups) = (Vec::new(), 0);
    let mut head = text[..open].trim_end();
    loop {
        let (close, start) = match head.as_bytes().last()? {
            b'}' => (b'}', b'{'),
            b']' => (b']', b'['),
            b'*' => {
                head = &head[..head.len() - 1];
                continue;
            }
            _ => break,
        };
        let mut depth = 0usize;
        let found = head.bytes().enumerate().rev().take(2000).find(|&(_, byte)| {
            depth += usize::from(byte == close);
            depth -= usize::from(byte == start);
            depth == 0
        });
        let (from, _) = found?;
        before.push(&head[from + 1..head.len() - 1]);
        groups += usize::from(close == b'}');
        head = head[..from].trim_end();
    }
    before.reverse();
    let word = head.bytes().rev().take_while(|byte| byte.is_ascii_alphabetic() || *byte == b'@').count();
    let start = head.len() - word;
    if word == 0 || !head[..start].ends_with('\\') {
        return None;
    }
    let (command, start) = (&head[start..], start - 1);
    let environment = command == "begin" && !before.is_empty();
    Some(Place {
        command: if environment { before.remove(0) } else { command },
        groups: groups - usize::from(environment),
        environment,
        optional,
        before,
        open: open + 1,
        start,
    })
}

/// Collects completions with what decides their order.
/// Class, distance from the start, how often it is used, length.
type Rank = (u8, u8, Reverse<u32>, usize);

struct List<'a> {
    typed: &'a str,
    items: Vec<(Rank, Completion<'a>)>,
    seen: HashSet<Cow<'a, str>>,
    /// How often this file uses a command.
    counts: HashMap<u32, u32>,
}

impl<'a> List<'a> {
    fn new(typed: &'a str) -> Self {
        Self { typed, items: Vec::new(), seen: HashSet::new(), counts: HashMap::new() }
    }

    /// How well a name fits, the best first.
    fn rank(&self, name: &str) -> Option<u8> {
        let start = name.as_bytes().get(..self.typed.len());
        if name.starts_with(self.typed) {
            Some(0)
        } else if start.is_some_and(|start| start.eq_ignore_ascii_case(self.typed.as_bytes())) {
            Some(1)
        } else {
            (self.typed.len() > 1 && contains(name, self.typed)).then_some(2)
        }
    }

    /// `class` puts whole groups in front of others.
    fn add(
        &mut self,
        class: u8,
        label: impl Into<Cow<'a, str>>,
        sort: Sort,
        source: Source<'a>,
    ) -> Option<&mut Completion<'a>> {
        let label = label.into();
        let rank = self.rank(&label)?;
        if !self.seen.insert(label.clone()) {
            return None;
        }
        let count = match self.counts.is_empty() {
            true => 0,
            false => self.counts.get(&(hash(label.as_bytes()) as u32)).copied().unwrap_or(0),
        };
        let item = Completion { label, sort, snippet: None, needs: None, package: "", source };
        self.items.push(((rank, class, Reverse(count), item.label.len()), item));
        self.items.last_mut().map(|(_, item)| item)
    }

    fn words<'b: 'a>(&mut self, words: impl IntoIterator<Item = &'b str>, sort: Sort) {
        for word in words {
            self.add(0, word, sort, Source::None);
        }
    }

    fn finish(mut self, limit: usize) -> Vec<Completion<'a>> {
        self.items.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.label.cmp(&y.label)));
        self.items.truncate(limit);
        self.items.into_iter().map(|(_, item)| item).collect()
    }
}

/// `{${1:name}}` for each argument that has to be there.
fn stops(signature: &str, from: usize) -> String {
    let needed = arguments(signature).filter(|argument| !argument.optional);
    let stops = needed.enumerate().map(|(index, argument)| match argument.name {
        "arg" => format!("{{${}}}", index + from),
        name => format!("{{${{{}:{name}}}}}", index + from),
    });
    stops.collect()
}

/// `graphicx` for `graphicx.sty`.
fn package_name(file: &str) -> &str {
    file.strip_suffix(".sty").or(file.strip_suffix(".cls")).unwrap_or(file)
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('$', "\\$").replace('}', "\\}")
}

/// Where a comment starts in a line.
fn comment(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let escaped = |at: usize| bytes[..at].iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 1;
    memchr::memchr_iter(b'%', bytes).find(|&at| !escaped(at))
}

impl Project {
    /// Candidates for the cursor. `ending` is what ends a line in snippets.
    pub fn complete(&self, id: FileId, offset: usize, limit: usize) -> Answer<'_> {
        let mut out = Answer { start: offset, end: offset, items: Vec::new(), files: None };
        let Some(file) = self.file(id) else {
            return out;
        };
        let text = file.unmargined();
        let (Some(before), Some(after)) = (text.get(..offset), text.get(offset..)) else {
            return out;
        };
        if file.kind == FileKind::Bib {
            self.complete_entry(id, file, offset, limit, &mut out);
            return out;
        }
        // What TeX reads as it is has no commands.
        let raw = file.scan.raw.partition_point(|range| range.1 < offset as u32);
        if file.scan.raw.get(raw).is_some_and(|range| (range.0 as usize) < offset && offset < range.1 as usize) {
            return out;
        }
        let line = before.rfind('\n').map_or(0, |at| at + 1);
        if let Some(at) = comment(&before[line..]) {
            if let Some((name, path)) = before[line + at + 1..].split_once('=')
                && name.trim().eq_ignore_ascii_case("!tex root")
            {
                out.start = offset - path.trim_start().len();
                out.files = Some(Files { endings: &["tex"], bare: false });
            }
            return out;
        }
        let word = before.bytes().rev().take_while(|byte| byte.is_ascii_alphabetic() || *byte == b'@').count();
        let word = offset - word;
        let slashes = before[..word].bytes().rev().take_while(|&byte| byte == b'\\').count();
        if slashes % 2 == 1 {
            out.start = word;
            out.items = self.commands(id, file, offset, &before[word..], after, limit);
            return out;
        }
        let from = offset.saturating_sub(6000);
        let from = (from..offset).find(|&at| before.is_char_boundary(at)).unwrap_or(offset);
        let Some(mut place) = place(&before[from..]) else {
            return out;
        };
        place.open += from;
        self.complete_argument(id, file, &place, offset, limit, &mut out);
        out
    }

    fn complete_argument<'a>(
        &'a self,
        id: FileId,
        file: &'a File,
        place: &Place,
        offset: usize,
        limit: usize,
        out: &mut Answer<'a>,
    ) {
        let inside = &file.text[place.open..offset];
        let part = inside.rfind(',').map_or(0, |at| at + 1);
        let blanks = inside[part..].len() - inside[part..].trim_start().len();
        let start = place.open + part + blanks;
        let typed = &file.text[start..offset];
        let whole = place.open + inside.len() - inside.trim_start().len();
        out.start = start;
        let role = table().role(hash(place.command.as_bytes())).filter(|_| !place.environment);
        if place.optional || self.takes_settings(place) {
            return self.settings(id, file, place, (start, offset), limit, out);
        }
        let first = place.groups == 0 || matches!(role, Some(Role::Cite));
        let files = |endings, bare| Some(Files { endings, bare });
        let key = hash(place.command.as_bytes());
        let mut wrappers = self.wrappers().get(&key).into_iter().flatten();
        let wrapper = wrappers.find(|wrapper| matches!(wrapper.kind, Kind::Ref | Kind::Cite | Kind::Gloss));
        if let Some(wrapper) = wrapper.filter(|wrapper| usize::from(wrapper.group) <= place.groups) {
            let space = Space::named_by(wrapper.kind).expect("a use has a space");
            out.items = self.names(id, space, typed, (&wrapper.prefix, &wrapper.suffix), limit);
            return;
        }
        let mut list = List::new(typed);
        match role {
            Some(Role::Ref | Role::RefList | Role::RefRange) => {
                out.items = self.names(id, Space::Label, typed, ("", ""), limit);
                return;
            }
            Some(Role::Cite) => {
                out.items = self.names(id, Space::Entry, typed, ("", ""), limit);
                return;
            }
            Some(Role::Gloss) if first => {
                out.items = self.names(id, Space::Term, typed, ("", ""), limit);
                return;
            }
            Some(Role::Begin | Role::End) if first => {
                let begins = role == Some(Role::Begin);
                return self.environments(id, file, typed, begins, offset, limit, out);
            }
            Some(role @ (Role::Package | Role::Class)) if first => {
                let ending = if role == Role::Package { ".sty" } else { ".cls" };
                for (_, own) in self.files() {
                    let name = own.path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
                    if let Some(name) = name.strip_suffix(ending) {
                        list.add(0, name, Sort::Package, Source::Text("in this project".into()));
                    }
                }
                let described = &known().packages;
                if let Some(installed) = self.installed() {
                    for name in installed.names(ending) {
                        let class = if described.contains(&name) { 1 } else { 2 };
                        list.add(class, name, Sort::Package, Source::None);
                    }
                    // Those that are here are in the list already.
                    for name in Installed::catalog().names(ending) {
                        list.add(3, name, Sort::Package, Source::Text("not installed here".into()));
                    }
                } else if role == Role::Package {
                    list.words(described.iter().copied(), Sort::Package);
                }
            }
            Some(Role::Library(number)) if first => {
                for (before, after) in NAMED[usize::from(number)] {
                    for name in self.installed().into_iter().flat_map(|installed| installed.names(after)) {
                        if let Some(name) = name.strip_prefix(before) {
                            list.add(0, name, Sort::Package, Source::None);
                        }
                    }
                }
            }
            Some(Role::Input | Role::OptionalInput | Role::IfFileExists | Role::ExternalDocument) if first => {
                (out.start, out.files) = (whole, files(&["tex", "tikz", "pgf", "ltx"], true));
            }
            Some(Role::Import(_)) => (out.start, out.files) = (whole, files(&["tex"], true)),
            Some(Role::BibList) if first => out.files = files(&["bib"], true),
            Some(Role::BibResource) if first => (out.start, out.files) = (whole, files(&["bib"], false)),
            Some(Role::Graphics) => (out.start, out.files) = (whole, files(IMAGES, true)),
            Some(Role::Listing) => (out.start, out.files) = (whole, files(&[], false)),
            _ => match place.command {
                "includesvg" | "includepdf" | "includestandalone" => {
                    (out.start, out.files) = (whole, files(IMAGES, false));
                }
                "graphicspath" => (out.start, out.files) = (whole, files(&["/"], false)),
                "pagestyle" | "thispagestyle" => {
                    list.words(["plain", "empty", "headings", "myheadings"], Sort::Value);
                    if self.loads(id, "fancyhdr") {
                        list.words(["fancy"], Sort::Value);
                    }
                }
                "definecolor" | "providecolor" | "definecolorset" if place.groups == 1 => {
                    list.words(["HTML", "RGB", "rgb", "cmyk", "gray", "named", "wave", "hsb"], Sort::Value);
                }
                "pagenumbering" => list.words(["arabic", "roman", "Roman", "alph", "Alph", "gobble"], Sort::Value),
                "color" | "textcolor" | "colorbox" | "pagecolor" | "cellcolor" | "rowcolor" | "columncolor"
                | "fcolorbox" | "colorlet"
                    if first || matches!(place.command, "fcolorbox" | "colorlet") =>
                {
                    self.colors(id, &mut list);
                }
                "setcounter" | "addtocounter" | "stepcounter" | "refstepcounter" | "value" | "arabic" | "roman"
                | "Roman" | "alph" | "Alph" | "counterwithin" | "counterwithout" | "numberwithin"
                    if first =>
                {
                    list.words(COUNTERS.iter().copied(), Sort::Value);
                }
                "selectlanguage" | "foreignlanguage" | "setdefaultlanguage" | "setmainlanguage"
                | "setotherlanguage"
                    if first =>
                {
                    let languages = known().settings("babel.sty");
                    list.words(languages.iter().filter(|key| !key.needs).map(|key| &*key.name), Sort::Value);
                }
                _ => {}
            },
        }
        out.items = list.finish(limit);
    }

    /// Labels, keys and terms, in the order of the files: the closest are not
    /// known, and an order that never changes is easy to learn.
    fn names(
        &self,
        id: FileId,
        space: Space,
        typed: &str,
        (prefix, suffix): (&str, &str),
        limit: usize,
    ) -> Vec<Completion<'_>> {
        let mut found: Vec<(u8, FileId, &File, &Fact)> = Vec::new();
        for id in self.siblings(id) {
            let Some(file) = self.file(id) else { continue };
            for fact in &file.scan.facts {
                if Space::defined_by(fact.kind) != Some(space) {
                    continue;
                }
                let name = file.name(fact);
                let Some(name) = name.strip_prefix(prefix).and_then(|name| name.strip_suffix(suffix)) else {
                    continue;
                };
                if name.starts_with(typed) {
                    found.push((0, id, file, fact));
                } else if contains(name, typed)
                    || (space != Space::Label && contains(&file.text[fact.end as usize..fact.to as usize], typed))
                {
                    found.push((1, id, file, fact));
                }
            }
        }
        if found.len() > limit {
            found.select_nth_unstable_by_key(limit, |(rank, id, _, fact)| (*rank, *id, fact.start));
            found.truncate(limit);
        }
        found.sort_unstable_by_key(|(rank, id, _, fact)| (*rank, *id, fact.start));
        let inner = |name: &str| {
            let name = name.strip_prefix(prefix).and_then(|name| name.strip_suffix(suffix));
            name.map(str::len)
        };
        let items = found.into_iter().map(|(_, _, file, fact)| {
            let label = match file.name(fact) {
                Cow::Borrowed(name) => {
                    let length = inner(name).unwrap_or(name.len());
                    Cow::Borrowed(&name[name.len() - length - suffix.len()..name.len() - suffix.len()])
                }
                Cow::Owned(name) => {
                    let length = inner(&name).unwrap_or(name.len());
                    Cow::Owned(name[name.len() - length - suffix.len()..name.len() - suffix.len()].to_owned())
                }
            };
            Completion {
                label,
                sort: Sort::Reference,
                snippet: None,
                needs: None,
                package: "",
                source: Source::Fact(file, fact),
            }
        });
        items.collect()
    }

    /// `after` is the text behind the cursor.
    fn commands<'a>(
        &'a self,
        id: FileId,
        file: &'a File,
        offset: usize,
        typed: &'a str,
        after: &str,
        limit: usize,
    ) -> Vec<Completion<'a>> {
        let mut list = List::new(typed);
        for &short in &file.scan.uses.hash {
            *list.counts.entry(short).or_default() += 1;
        }
        // Somebody who changes a name keeps its arguments.
        let bare = after.trim_start_matches(|letter: char| letter.is_ascii_alphabetic()).starts_with(['{', '[']);
        let snippet = |name: &str, signature: &str| {
            let stops = if bare { String::new() } else { stops(signature, 1) };
            (!stops.is_empty()).then(|| format!("{name}{stops}"))
        };
        let about = |item: &'static Item| Source::Text(item.about.into());
        for fact in &file.scan.facts {
            if fact.kind == Kind::Local && (fact.from as usize) < offset && offset <= fact.to as usize {
                list.add(0, file.str(fact), Sort::Command, Source::Text("variable of a loop".into()));
            }
        }
        for file in self.siblings(id).into_iter().filter_map(|id| self.file(id)) {
            for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::Macro) {
                let name = file.str(fact);
                if let Some(item) = list.add(0, name, Sort::Command, Source::Fact(file, fact)) {
                    let before = &file.text[fact.from as usize..fact.start as usize];
                    let source = &file.text[fact.start as usize..fact.to as usize];
                    item.snippet = snippet(name, &signature(before, source, name.len()));
                }
            }
        }
        for item in known().items.iter().filter(|item| item.nature.is_none() && self.loads(id, item.package)) {
            if let Some(found) = list.add(1, item.name, Sort::Command, about(item)) {
                found.snippet = snippet(item.name, item.signature);
                found.package = item.package;
            }
        }
        for summary in self.reaches(id).flat_map(|reach| &reach.files) {
            for item in summary.definitions.iter().filter(|item| !item.environment) {
                let name = summary.name(item);
                if (typed.is_empty() || typed.starts_with(|first: char| name.starts_with(first)))
                    && let Some(found) = list.add(2, name, Sort::Command, Source::None)
                {
                    found.snippet = snippet(name, summary.signature(item));
                    found.package = package_name(summary.file_name());
                }
            }
        }
        for item in known().items.iter().filter(|item| item.nature.is_none() && !item.package.is_empty()) {
            if let Some(found) = list.add(3, item.name, Sort::Command, about(item)) {
                found.snippet = snippet(item.name, item.signature);
                (found.needs, found.package) = (Some(item.package), item.package);
            }
        }
        list.finish(limit)
    }

    #[allow(clippy::too_many_arguments, reason = "all of it describes the cursor")]
    fn environments<'a>(
        &'a self,
        id: FileId,
        file: &'a File,
        typed: &'a str,
        begins: bool,
        offset: usize,
        limit: usize,
        out: &mut Answer<'a>,
    ) {
        let mut list = List::new(typed);
        if !begins {
            // Only one name closes what is open.
            let mut open: Vec<&Fact> = Vec::new();
            for fact in file.scan.facts.iter().take_while(|fact| (fact.start as usize) < out.start) {
                match fact.kind {
                    Kind::Begin => open.push(fact),
                    Kind::End => drop(open.pop()),
                    _ => {}
                }
            }
            if let Some(name) = open.last().map(|fact| file.str(fact)).filter(|name| name.starts_with(typed)) {
                list.add(0, name, Sort::Environment, Source::None);
                out.items = list.finish(limit);
                return;
            }
        }
        for file in self.siblings(id).into_iter().filter_map(|id| self.file(id)) {
            for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::EnvDef) {
                list.add(1, file.str(fact), Sort::Environment, Source::Fact(file, fact));
            }
        }
        for item in known().items.iter().filter(|item| item.nature.is_some()) {
            let loaded = self.loads(id, item.package);
            if let Some(found) =
                list.add(if loaded { 2 } else { 4 }, item.name, Sort::Environment, Source::Text(item.about.into()))
            {
                (found.needs, found.package) = ((!loaded).then_some(item.package), item.package);
            }
        }
        for summary in self.reaches(id).flat_map(|reach| &reach.files) {
            for item in summary.definitions.iter().filter(|item| item.environment) {
                if let Some(found) = list.add(3, summary.name(item), Sort::Environment, Source::None) {
                    found.package = package_name(summary.file_name());
                }
            }
        }
        out.items = list.finish(limit);
        // `\begin{ab|` or `\begin{ab|}`, where nothing closes it yet.
        let rest = &file.text[offset..];
        let line = rest.split('\n').next().unwrap_or_default().trim_end();
        let closed = file.scan.facts.iter().any(|fact| fact.kind == Kind::Begin && fact.start as usize == out.start)
            && !file
                .scan
                .problems
                .iter()
                .any(|problem| problem.start as usize == out.start && problem.fault == Fault::OpenEnvironment);
        if !begins || !matches!(line, "" | "}") || closed {
            return;
        }
        // A brace that is there closes the `\end`. Some editors insert at the
        // cursor and do not replace what is behind it.
        let brace = if line.is_empty() { "\\}" } else { "" };
        for item in &mut out.items {
            let (nature, stops) = self.shape(id, &item.label);
            let (inner, last) = match nature {
                Some(Nature::List) => ("\\\\item ", ""),
                _ => ("", ""),
            };
            let label = escape(&item.label);
            item.snippet = Some(format!("{label}\\}}{stops}\n\t{inner}$0{last}\n\\\\end{{{label}{brace}"));
        }
    }

    /// What an environment contains, and its arguments as tab stops.
    fn shape(&self, id: FileId, name: &str) -> (Option<Nature>, String) {
        let key = hash(name.as_bytes());
        if let Some((id, fact)) = self.definitions(Space::Environment, key, id).next()
            && let Some(file) = self.file(id)
        {
            let before = &file.text[fact.from as usize..fact.start as usize];
            let source = &file.text[fact.start as usize..fact.to as usize];
            return (None, stops(&signature(before, source, name.len()), 1));
        }
        if let Some(item) = known().environments(key).next() {
            return (item.nature, stops(item.signature, 1));
        }
        let found = self.reaches(id).find_map(|reach| reach.find(name, true));
        (None, found.map(|(file, item)| stops(file.signature(item), 1)).unwrap_or_default())
    }

    fn colors<'a>(&'a self, id: FileId, list: &mut List<'a>) {
        for file in self.siblings(id).into_iter().filter_map(|id| self.file(id)) {
            for color in crate::look::colors(&file.text) {
                list.add(0, color.name, Sort::Color, Source::Text(color.shown().into()));
            }
        }
        list.words(COLORS.iter().copied(), Sort::Color);
    }

    fn takes_settings(&self, place: &Place) -> bool {
        let name = format!("\\{}", place.command);
        !place.environment
            && (!known().settings(&name).is_empty()
                || self.configs().iter().any(|config| config.options.contains_key(place.command)))
            && place.before.is_empty()
            && !matches!(
                place.command,
                "includegraphics" | "includepdf" | "todo" | "addbibresource" | "lstinputlisting"
            )
            || place.command == "newglossaryentry" && place.before.len() == 1
    }

    /// Settings between commas, and their values.
    fn settings<'a>(
        &'a self,
        id: FileId,
        file: &'a File,
        place: &Place,
        (start, offset): (usize, usize),
        limit: usize,
        out: &mut Answer<'a>,
    ) {
        let typed = &file.text[start..offset];
        // `\usepackage[|]{name}`: the name is behind the cursor.
        let named = || {
            let rest = &file.text[offset..file.text.len()];
            let rest = rest.get(..500).unwrap_or(rest);
            let rest = rest.split_once(']')?.1.trim_start().strip_prefix('{')?;
            Some(rest.split(['}', ',']).next()?.trim())
        };
        let (name, package) = match place.command {
            "usepackage" | "RequirePackage" if place.optional => (format!("{}.sty", named().unwrap_or_default()), true),
            "documentclass" | "LoadClass" => {
                (format!("{}.cls", named().filter(|name| !name.is_empty()).unwrap_or("article")), true)
            }
            command if place.environment => (command.trim_end_matches('*').to_owned(), false),
            command => (format!("\\{command}"), false),
        };
        let title = match name.rsplit_once('.').filter(|_| package) {
            Some((name, "cls")) => format!("class:{name}"),
            Some((name, _)) => format!("package:{name}"),
            None => name.trim_start_matches('\\').to_owned(),
        };
        let own: Vec<_> = self.configs().iter().filter_map(|config| config.options.get(&title)).collect();
        let keys = known().settings(&name);
        if let Some((key, value)) = typed.split_once('=') {
            let key = key.trim();
            let value = value.trim_start().trim_start_matches('{');
            out.start = offset - value.len();
            let mut list = List::new(value);
            list.words(own.iter().filter_map(|keys| keys.get(key)).flatten().map(String::as_str), Sort::Value);
            for value in keys.iter().find(|found| found.name == key).into_iter().flat_map(|key| &key.values) {
                match &**value {
                    "@bool" => list.words(["true", "false"], Sort::Value),
                    "@color" => self.colors(id, &mut list),
                    "@length" => list.words(["\\textwidth", "\\linewidth", "\\columnwidth"], Sort::Value),
                    value => list.words([value], Sort::Value),
                }
            }
            out.items = list.finish(limit);
            return;
        }
        let mut list = List::new(typed);
        let mut add = |class: u8, name: &'a str, needs: bool| {
            if let Some(item) = list.add(class, name, Sort::Key, Source::None) {
                item.snippet = needs.then(|| format!("{}=$0", escape(name)));
            }
        };
        for (key, values) in own.into_iter().flatten() {
            add(0, key, !values.is_empty());
        }
        for key in keys {
            add(0, &key.name, key.needs);
        }
        if package {
            let ask = name.as_str();
            for summary in self.reaches(id).flat_map(|reach| &reach.files).filter(|summary| summary.file_name() == ask)
            {
                summary.options().for_each(|name| add(1, name, false));
            }
        }
        out.items = list.finish(limit);
    }

    /// Types, fields, strings and keys in a bibliography.
    fn complete_entry<'a>(&'a self, id: FileId, file: &'a File, offset: usize, limit: usize, out: &mut Answer<'a>) {
        let text = file.text.as_str();
        let word = text[..offset].bytes().rev();
        let word = word.take_while(|byte| byte.is_ascii_alphanumeric() || b"-_:.+/".contains(byte)).count();
        let start = offset - word;
        let typed = &text[start..offset];
        out.start = start;
        let mut list = List::new(typed);
        let before = text[..start].trim_end_matches([' ', '\t']);
        if before.ends_with('@') {
            for kind in &known().entries {
                let needed = kind.required.iter().map(|names| names[0]).enumerate();
                let fields: String = needed.map(|(at, name)| format!(",\n\t{name} = {{${}}}", at + 2)).collect();
                if let Some(item) = list.add(0, kind.name, Sort::Environment, Source::None)
                    && !text[offset..].trim_start().starts_with(['{', '('])
                {
                    item.snippet = Some(format!("{}{{$1{fields},\n}}", kind.name));
                }
            }
            for special in ["string", "comment", "preamble"] {
                list.add(1, special, Sort::Environment, Source::None);
            }
            out.items = list.finish(limit);
            return;
        }
        let entries = crate::bib::entries(text);
        let Some(entry) = entries.iter().rfind(|entry| entry.open <= start && offset <= entry.to) else {
            return;
        };
        let part = |(from, to): (usize, usize)| &text[from..to];
        if entry.key.0 <= start && offset <= entry.key.1 {
            return;
        }
        // The last comma or equals sign outside of braces decides.
        let (mut depth, mut quoted, mut value) = (0usize, false, None);
        for (at, byte) in text[entry.open..start].bytes().enumerate() {
            match byte {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                b'"' if depth == 0 => quoted = !quoted,
                b',' if depth == 0 && !quoted => value = None,
                b'=' if depth == 0 && !quoted => value = Some(entry.open + at),
                _ => {}
            }
        }
        let Some(equals) = value else {
            let used: Vec<String> = entry.fields.iter().map(|field| part(field.name).to_ascii_lowercase()).collect();
            let kind = known().entry(part(entry.kind));
            let first = kind.into_iter().flat_map(|kind| kind.required.iter().flatten().map(|name| (0, *name)));
            let common = kind.into_iter().flat_map(|kind| kind.common.iter().map(|name| (1, *name)));
            let equals = text[offset..].trim_start().starts_with('=');
            for (class, name) in first.chain(common).chain(known().fields.iter().map(|name| (2, *name))) {
                if (typed.eq_ignore_ascii_case(name) || !used.iter().any(|field| field == name))
                    && let Some(item) = list.add(class, name, Sort::Key, Source::None)
                    && !equals
                {
                    item.snippet = Some(format!("{name} = {{$1}},$0"));
                }
            }
            out.items = list.finish(limit);
            return;
        };
        let name = text[entry.open..equals].trim_end();
        let name = &name[name.trim_end_matches(|letter: char| letter.is_ascii_alphanumeric()).len()..];
        let name = name.to_ascii_lowercase();
        if matches!(name.as_str(), "crossref" | "xref" | "xdata" | "related" | "entryset") {
            out.items = self.names(id, Space::Entry, typed, ("", ""), limit);
        } else if depth == 0 && !quoted {
            for file in
                self.siblings(id).into_iter().filter_map(|id| self.file(id)).filter(|file| file.kind == FileKind::Bib)
            {
                let own = |(from, to): (usize, usize)| &file.text[from..to];
                for entry in crate::bib::entries(&file.text) {
                    if own(entry.kind).eq_ignore_ascii_case("string") {
                        for field in &entry.fields {
                            list.add(0, own(field.name), Sort::Value, Source::Text(own(field.value).into()));
                        }
                    }
                }
            }
            list.words(known().strings.iter().copied(), Sort::Value);
            out.items = list.finish(limit);
        }
    }
}
