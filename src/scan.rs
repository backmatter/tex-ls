//! One pass over a LaTeX file. The result holds positions and name hashes only,
//! so scanning allocates a few vectors per file and copies no source text.
//!
//! The scanner does not execute TeX. It knows how far a command reads, which
//! bodies are inert, and which names a command defines or uses. Where TeX could
//! change that at run time, it records that the file is uncertain instead.
use crate::commands::{Role, Table, table};
use crate::hash::{HashedMap, hash};
use crate::project::Space;
use crate::text::line_starts;
use memchr::{memchr, memmem};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Kind {
    Section,
    Label,
    Ref,
    Cite,
    Macro,
    EnvDef,
    Begin,
    End,
    ImportDir,
    Input,
    Package,
    Class,
    Bib,
    Graphics,
    /// A file that is printed as it is, such as a program.
    Listing,
    /// A name in `\includeonly`.
    Only,
    Entry,
    /// Prefix of the names that the following `External` brings in.
    Prefix,
    /// Another document whose names can be used here (`xr`).
    External,
    /// A file that the document writes itself with `filecontents`.
    Written,
    /// Definition and use of a term or an acronym.
    Term,
    Gloss,
    /// A part of a package, such as a library of TikZ.
    Library,
    /// The variable of a loop. `from..to` is where it is known.
    Local,
    /// Definition and use of a counter.
    Counter,
    Count,
    /// Only of a [`Wrapper`]: an argument that TeX reads as it is.
    Literal,
}

/// A name in the source. `start..end` is the name, `from..to` the construct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fact {
    pub hash: u64,
    pub start: u32,
    pub end: u32,
    pub from: u32,
    pub to: u32,
    pub kind: Kind,
    /// Section depth. For environments, one means "inside a definition body".
    /// For loads, two means "relative to the preceding `ImportDir`" and three
    /// that the file may be absent. An entry has one if it is another key of the
    /// entry around it, and a macro as in [`MADE`].
    pub level: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    ExtraBrace,
    OpenBrace,
    ExtraEnd,
    OpenEnvironment,
    WrongEnd,
    OpenVerbatim,
    /// `\verb|x` without the second delimiter, which is what is reported.
    OpenVerb,
    /// `\iffalse` without `\fi`.
    OpenFalse,
    /// A second `\begin{document}`.
    Again,
    OpenEntry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Problem {
    pub fault: Fault,
    pub start: u32,
    pub end: u32,
    /// The other half of a broken pair.
    pub other: Option<(u32, u32)>,
}

/// Every control word in the file, as columns: queries compare hashes only.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Uses {
    pub hash: Vec<u32>,
    pub at: Vec<u32>,
    pub len: Vec<u8>,
}

/// A macro that passes an argument on as a name, learned from its definition:
/// `\newcommand{\figref}[1]{Figure~\ref{fig:#1}}`. One of the kind `Begin` or
/// `End` stands for the environment in `prefix`, or with the level [`MORE`] does
/// that among other things, in the order of the groups; `list` says that its
/// argument is a label. One of the kind `EnvDef`
/// is an environment that TeX does not read, or with the level [`LINES`] one in
/// which the ends of lines are printed. Environments can also have an argument
/// that is a label, or a setting that is one, with [`SETTING`] as the group.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Wrapper {
    pub macro_hash: u64,
    /// Which `{...}` after the macro holds the name.
    pub group: u8,
    pub kind: Kind,
    pub level: u8,
    pub list: bool,
    pub prefix: String,
    pub suffix: String,
}

/// Whether a macro that passes on such a name loads a file.
pub(crate) fn loads(kind: Kind) -> bool {
    matches!(kind, Kind::Input | Kind::Bib | Kind::Graphics | Kind::Listing)
}

pub type Wrappers = HashedMap<Vec<Wrapper>>;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Scan {
    pub lines: Vec<u32>,
    pub facts: Vec<Fact>,
    pub uses: Uses,
    pub problems: Vec<Problem>,
    /// A label is built from a macro argument.
    pub open_labels: bool,
    pub open_cites: bool,
    pub open_terms: bool,
    pub open_inputs: bool,
    pub wrappers: Vec<Wrapper>,
    /// What wrappers add to the names at these offsets.
    pub affixes: Vec<(u32, String, String)>,
    /// Names that TeX puts together when something else is defined, by the start
    /// and the hash of their facts.
    pub made: Vec<(u32, u64, String)>,
    /// What TeX reads as it is, ascending and apart from each other.
    pub raw: Vec<(u32, u32)>,
    /// Definitions and programs, ascending.
    pub code: Vec<(u32, u32)>,
}

const PLAIN: [bool; 256] = {
    let mut table = [true; 256];
    table[b'\\' as usize] = false;
    table[b'%' as usize] = false;
    table[b'{' as usize] = false;
    table[b'}' as usize] = false;
    table
};

type Range = (usize, usize);

/// The group of a [`Wrapper`] for `\begin{x}[label=..]`.
pub const SETTING: u8 = u8::MAX;

/// The level of a definition whose name is in [`Scan::made`].
pub const MADE: u8 = 1;

/// The level of a [`Wrapper`] for an environment with `\obeylines`.
pub const LINES: u8 = 1;

/// The level of a [`Wrapper`] for a macro that begins or ends an environment
/// and does more than that. Without a name, nobody knows which one.
pub const MORE: u8 = 1;

/// The parameters of the definition whose body is being scanned.
struct Parameters {
    macro_hash: u64,
    /// Where the name of the macro is.
    at: usize,
    /// For each parameter the group that holds it, `None` for other kinds.
    groups: Vec<Option<u8>>,
}

struct Open {
    hash: u64,
    name: (u32, u32),
    braces: usize,
    /// By a macro that stands for `\begin{x}`.
    made: bool,
    /// The macro is from another file, and could have another meaning here.
    guessed: bool,
}

struct Scanner<'a> {
    text: &'a [u8],
    at: usize,
    table: &'static Table,
    out: Scan,
    braces: Vec<u32>,
    environments: Vec<Open>,
    /// Environments whose group ended first, and where it ended.
    split: Vec<(Open, u32)>,
    /// Environments of which a macro from another file is one half and the
    /// source the other. Nothing is said about them.
    mixed: Vec<u64>,
    wrappers: &'a Wrappers,
    current: Option<Parameters>,
    /// Files whose absence the source handles.
    optional: Vec<u64>,
    verbatim: Vec<u64>,
    /// End of the definition body being scanned. Its environments may be halves.
    body: usize,
    /// Where the command stands that is being defined and not used.
    defined: usize,
    at_letter: bool,
    expl: bool,
    /// Bytes without a meaning of their own at the moment.
    plain: [bool; 256],
    /// Nesting at the start of each open conditional.
    branches: Vec<(usize, usize, usize)>,
    /// A branch opens or closes something, so nesting depends on a condition.
    conditional: bool,
    catcodes: bool,
    package: bool,
    /// Inside a grammar of the package `syntax`.
    quotes: bool,
    /// A group ran to the end of the file, so later searches would as well.
    runaway: bool,
    /// Where the open region of `\ExplSyntaxOn` starts.
    expl_start: Option<u32>,
}

/// `package` files start with `@` as a letter and get no structure problems.
pub fn scan(text: &str, package: bool, wrappers: &Wrappers) -> Scan {
    scan_short(text, package, None, wrappers)
}

/// The same for a text in which one more character stands around what TeX reads
/// as it is.
pub fn scan_short(text: &str, package: bool, short: Option<u8>, wrappers: &Wrappers) -> Scan {
    let bytes = text.as_bytes();
    let mut scanner = Scanner {
        text: bytes,
        at: 0,
        table: table(),
        out: Scan { lines: line_starts(bytes), ..Scan::default() },
        braces: Vec::new(),
        environments: Vec::new(),
        split: Vec::new(),
        mixed: Vec::new(),
        wrappers,
        current: None,
        optional: Vec::new(),
        verbatim: Vec::new(),
        body: 0,
        defined: usize::MAX,
        at_letter: package,
        expl: false,
        plain: PLAIN,
        branches: Vec::new(),
        conditional: false,
        catcodes: false,
        package,
        quotes: false,
        runaway: false,
        expl_start: None,
    };
    if let Some(short) = short {
        scanner.plain[usize::from(short)] = false;
    }
    scanner.run();
    scanner.finish()
}

impl Scanner<'_> {
    fn run(&mut self) {
        let text = self.text;
        while let Some(&byte) = text.get(self.at) {
            if self.plain[byte as usize] {
                self.at += 1;
                while text.get(self.at).is_some_and(|&byte| self.plain[byte as usize]) {
                    self.at += 1;
                }
                continue;
            }
            match byte {
                b'%' => self.at = self.line_end(self.at),
                b'{' => {
                    self.braces.push(self.at as u32);
                    self.at += 1;
                }
                b'}' => {
                    self.close_brace();
                    self.at += 1;
                }
                b'\\' => self.command(),
                b'`' | b'"' if self.quotes => self.quoted(if byte == b'`' { b'\'' } else { b'"' }),
                _ => {
                    let start = self.at;
                    self.at += 1;
                    self.delimited(start);
                }
            }
        }
    }

    fn finish(mut self) -> Scan {
        if let Some(start) = self.expl_start {
            self.code(start as usize, self.text.len());
        }
        // Something that TeX does not read goes on to the end, and what would
        // close the others is in it.
        let cut = matches!(self.out.problems.last(), Some(last) if matches!(last.fault, Fault::OpenVerbatim | Fault::OpenFalse));
        if !cut {
            for (open, brace) in std::mem::take(&mut self.split) {
                self.unclosed(&open, Some((brace, brace + 1)));
            }
            for open in std::mem::take(&mut self.environments) {
                self.unclosed(&open, None);
            }
            if let Some(&brace) = self.braces.first() {
                self.problem(Fault::OpenBrace, (brace, brace + 1), None);
            }
        }
        // Queries search backwards from a name.
        if !self.out.facts.is_sorted_by_key(|fact| fact.start) {
            self.out.facts.sort_by_key(|fact| fact.start);
        }
        let (package, conditional, catcodes) = (self.package, self.conditional, self.catcodes);
        let (text, mixed) = (self.text, self.mixed);
        let is_mixed = |problem: &Problem| {
            !mixed.is_empty() && mixed.contains(&hash(&text[problem.start as usize..problem.end as usize]))
        };
        self.out.problems.retain(|problem| match problem.fault {
            Fault::ExtraEnd | Fault::WrongEnd | Fault::OpenEnvironment if is_mixed(problem) => false,
            Fault::OpenVerbatim | Fault::OpenVerb | Fault::OpenFalse => !package,
            Fault::ExtraBrace | Fault::OpenBrace => !(package || catcodes || conditional),
            _ => !(package || conditional),
        });
        self.out
    }

    fn problem(&mut self, fault: Fault, range: (u32, u32), other: Option<(u32, u32)>) {
        self.out.problems.push(Problem { fault, start: range.0, end: range.1, other });
    }

    /// Reports an environment without an end, unless a macro began it.
    fn unclosed(&mut self, open: &Open, other: Option<(u32, u32)>) {
        if !open.made {
            self.problem(Fault::OpenEnvironment, open.name, other);
        }
    }

    fn inert(&mut self, start: usize, end: usize) {
        if start < end && self.out.raw.last().is_none_or(|last| last.1 as usize <= start) {
            self.out.raw.push((start as u32, end as u32));
        }
    }

    fn code(&mut self, start: usize, end: usize) {
        let (start, end) = (start as u32, end as u32);
        while self.out.code.pop_if(|last| last.0 >= start).is_some() {}
        match self.out.code.last_mut() {
            Some(last) if last.1 >= start => last.1 = last.1.max(end),
            _ => self.out.code.push((start, end)),
        }
    }

    fn depth(&self) -> (usize, usize, usize) {
        (self.braces.len(), self.environments.len(), self.split.len())
    }

    fn close_brace(&mut self) {
        let floor = self.environments.last().map_or(0, |open| open.braces);
        if self.braces.len() > floor {
            self.braces.pop();
        } else if self.braces.pop().is_some() {
            // An argument that opens an environment for a later argument to
            // close, as in `\pretitle{\begin{center}}\posttitle{\end{center}}`.
            let depth = self.braces.len();
            while let Some(open) = self.environments.pop_if(|open| open.braces > depth) {
                self.split.push((open, self.at as u32));
            }
        } else if self.at >= self.body {
            self.problem(Fault::ExtraBrace, (self.at as u32, self.at as u32 + 1), None);
        }
    }

    fn letter(&self, byte: u8) -> bool {
        byte.is_ascii_alphabetic() || (byte == b'@' && self.at_letter) || (matches!(byte, b'_' | b':') && self.expl)
    }

    fn line_end(&self, from: usize) -> usize {
        memchr(b'\n', &self.text[from..]).map_or(self.text.len(), |found| from + found + 1)
    }

    fn push(&mut self, kind: Kind, name: Range, whole: Range, level: u8) {
        self.out.facts.push(Fact {
            hash: hash(&self.text[name.0..name.1]),
            start: name.0 as u32,
            end: name.1 as u32,
            from: whole.0 as u32,
            to: whole.1 as u32,
            kind,
            level,
        });
    }

    /// Notes a command that is defined along with something else.
    fn make(&mut self, name: String, near: Range, whole: Range) {
        self.make_as(Kind::Macro, name, near, whole);
    }

    fn make_as(&mut self, kind: Kind, name: String, near: Range, whole: Range) {
        self.push(kind, near, whole, MADE);
        let made = hash(name.as_bytes());
        self.out.facts.last_mut().expect("just pushed").hash = made;
        self.out.made.push((near.0 as u32, made, name));
    }

    /// Skips blanks, comments and one line end, as TeX does between arguments.
    fn blanks(&self, mut at: usize) -> usize {
        let mut lines = 0;
        while let Some(&byte) = self.text.get(at) {
            match byte {
                b' ' | b'\t' | b'\r' => at += 1,
                b'\n' if lines == 0 => {
                    lines += 1;
                    at += 1;
                }
                // A comment ends with its line, so an empty one is the next.
                b'%' => {
                    lines = 1;
                    at = self.line_end(at);
                }
                _ => break,
            }
        }
        at
    }

    fn star(&self, at: usize) -> usize {
        let next = self.blanks(at);
        if self.text.get(next) == Some(&b'*') { next + 1 } else { at }
    }

    /// The inside of a `{...}` argument and the offset after it. A short
    /// argument ends at a blank line, so a missing brace costs one paragraph.
    fn group(&self, at: usize, long: bool) -> Option<(Range, usize)> {
        let open = self.blanks(at);
        if self.text.get(open) != Some(&b'{') {
            return None;
        }
        let end = self.balanced(open + 1, b'}', long)?;
        Some(((open + 1, end), end + 1))
    }

    fn option(&self, at: usize) -> Option<(Range, usize)> {
        let open = self.blanks(at);
        if self.text.get(open) != Some(&b'[') {
            return None;
        }
        let end = self.balanced(open + 1, b']', false)?;
        Some(((open + 1, end), end + 1))
    }

    /// Whether an empty line follows this end of a line.
    fn ends_paragraph(&self, at: usize) -> bool {
        let mut rest = self.text[at + 1..].iter();
        rest.find(|byte| !matches!(byte, b' ' | b'\t' | b'\r')).is_none_or(|&byte| byte == b'\n')
    }

    fn balanced(&self, mut at: usize, close: u8, long: bool) -> Option<usize> {
        let text = self.text;
        let mut depth = 0usize;
        while let Some(&byte) = text.get(at) {
            match byte {
                b'\\' => at += 1,
                b'%' => {
                    at = self.line_end(at);
                    continue;
                }
                b'{' => depth += 1,
                _ if byte == close && depth == 0 => return Some(at),
                b'}' => depth = depth.checked_sub(1)?,
                b'\n' if !long && self.ends_paragraph(at) => return None,
                _ => {}
            }
            at += 1;
        }
        None
    }

    fn skip_options(&self, mut at: usize) -> usize {
        while let Some((_, after)) = self.option(at) {
            at = after;
        }
        at
    }

    fn trim(&self, (mut start, mut end): Range) -> Range {
        while start < end && self.text[start].is_ascii_whitespace() {
            start += 1;
        }
        if self.text.get(start) == Some(&b'%') && start < end {
            return self.trim((self.line_end(start).min(end), end));
        }
        while start < end && self.text[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        (start, end)
    }

    /// A name is literal when no macro has to run to know it.
    fn literal(&self, (start, end): Range) -> bool {
        !self.text[start..end].iter().any(|byte| matches!(byte, b'#' | b'\\'))
    }

    /// Records how the parameters of the macro defined at `at` are passed.
    fn parameters(&mut self, at: usize, specified: bool) {
        self.current = None;
        let Some((name, after)) = self.control_word(at) else {
            return;
        };
        let mut groups = Vec::new();
        if specified {
            let Some((spec, _)) = self.group(after, false) else {
                return;
            };
            let (mut count, mut depth) = (0, 0usize);
            let macro_hash = hash(&self.text[name.0..name.1]);
            for &byte in &self.text[spec.0..spec.1] {
                match byte {
                    b'{' => depth += 1,
                    b'}' => depth = depth.saturating_sub(1),
                    b'm' if depth == 0 => {
                        groups.push(Some(count));
                        count += 1;
                    }
                    b's' | b'o' | b'O' if depth == 0 => groups.push(None),
                    b'v' if depth == 0 => {
                        let found = Wrapper { macro_hash, group: count, kind: Kind::Literal, ..Wrapper::raw(b"") };
                        self.out.wrappers.push(found);
                        return;
                    }
                    b'+' | b' ' => {}
                    _ if depth > 0 => {}
                    _ => return,
                }
            }
        } else if let Some((count, after)) = self.option(after) {
            let count = self.text[count.0..count.1].first().map_or(0, |digit| digit.wrapping_sub(b'0'));
            let first = u8::from(self.option(after).is_some());
            groups = (0..count.min(9)).map(|index| index.checked_sub(first)).collect();
        }
        self.current = Some(Parameters { macro_hash: hash(&self.text[name.0..name.1]), at: name.0, groups });
    }

    /// Notes that the macro being defined makes a name from an argument.
    /// Fails if the name depends on more than one argument.
    fn learn(&mut self, kind: Kind, name: Range, level: u8, list: bool) -> bool {
        let text = &self.text[name.0..name.1];
        let Some(current) = self.current.as_ref().filter(|_| name.0 < self.body) else {
            return false;
        };
        let Some(hash) = memchr(b'#', text) else {
            return false;
        };
        let digit = text.get(hash + 1).map_or(0, |digit| digit.wrapping_sub(b'0'));
        let Some(&Some(group)) = usize::from(digit).checked_sub(1).and_then(|index| current.groups.get(index)) else {
            return false;
        };
        let (prefix, suffix) = (&text[..hash], &text[hash + 2..]);
        let plain = |part: &[u8]| !part.iter().any(|byte| matches!(byte, b'#' | b'\\' | b'{' | b'}' | b','));
        let useful = matches!(
            kind,
            Kind::Label | Kind::Ref | Kind::Cite | Kind::Entry | Kind::Section | Kind::Term | Kind::Gloss
        ) || loads(kind);
        if !useful || !(plain(prefix) && plain(suffix)) {
            return false;
        }
        let part = |part: &[u8]| String::from_utf8_lossy(part).into_owned();
        let macro_hash = current.macro_hash;
        // It may do without the file, as with `\ifdraft`.
        let before = &self.text[current.at..name.0];
        let depends =
            loads(kind) && [&b"\\if"[..], b"\\If", b"\\@if"].iter().any(|word| memmem::find(before, word).is_some());
        let level = if depends { 3 } else { level };
        self.out.wrappers.push(Wrapper {
            macro_hash,
            group,
            kind,
            level,
            list,
            prefix: part(prefix),
            suffix: part(suffix),
        });
        true
    }

    /// Reads the names in the arguments of a macro learned earlier.
    fn unwrap(&mut self, wrappers: &[Wrapper], from: usize, end: usize) {
        let mut at = self.skip_options(self.star(end));
        if let Some(literal) = wrappers.iter().find(|wrapper| wrapper.kind == Kind::Literal) {
            for _ in 0..literal.group {
                let Some((_, after)) = self.group(at, false) else { return };
                at = self.skip_options(after);
            }
            match self.text.get(at) {
                Some(b'{') => self.raw(at),
                Some(byte) if byte.is_ascii_punctuation() && !b"}\\%".contains(byte) => drop(self.delimited(at)),
                _ => {}
            }
            return;
        }
        let mut groups = Vec::new();
        while groups.len() < 9
            && let Some((inside, after)) = self.group(at, false)
        {
            groups.push((inside, after));
            at = after;
            // Only what follows directly is an argument.
            if self.text.get(at) != Some(&b'{') {
                break;
            }
        }
        for wrapper in wrappers.iter().filter(|wrapper| !matches!(wrapper.kind, Kind::Begin | Kind::End)) {
            let argument = groups.get(usize::from(wrapper.group)).copied();
            if loads(wrapper.kind) {
                self.load_with(wrappers, wrapper, argument, from);
                continue;
            }
            let Some((inside, after)) = argument else {
                continue;
            };
            if wrapper.prefix.is_empty() && wrapper.suffix.is_empty() {
                if wrapper.kind == Kind::Section {
                    let title = self.trim(inside);
                    if from >= self.body {
                        self.push(Kind::Section, title, (from, after), wrapper.level);
                    }
                } else {
                    self.names(wrapper.kind, inside, (from, after), wrapper.list);
                }
                continue;
            }
            let name = self.trim(inside);
            if name.0 >= name.1 || wrapper.kind == Kind::Section {
                continue;
            }
            if self.literal(name) {
                let inner = String::from_utf8_lossy(&self.text[name.0..name.1]);
                let whole = format!("{}{inner}{}", wrapper.prefix, wrapper.suffix);
                self.push(wrapper.kind, name, (from, after), 0);
                self.out.facts.last_mut().expect("just pushed").hash = hash(whole.as_bytes());
                self.out.affixes.push((name.0 as u32, wrapper.prefix.clone(), wrapper.suffix.clone()));
            } else if self.learn(wrapper.kind, name, 0, wrapper.list) {
                let outer = self.out.wrappers.last_mut().expect("just learned");
                outer.prefix.insert_str(0, &wrapper.prefix);
                outer.suffix.push_str(&wrapper.suffix);
            } else {
                match wrapper.kind {
                    Kind::Label => self.out.open_labels = true,
                    Kind::Term => self.out.open_terms = true,
                    _ => self.out.open_cites |= wrapper.kind == Kind::Entry,
                }
            }
        }
    }

    /// What a macro loads that makes the name of the file, such as
    /// `\newcommand{\chapterfile}[1]{\input{chapters/#1}}`.
    fn load_with(&mut self, all: &[Wrapper], wrapper: &Wrapper, argument: Option<(Range, usize)>, from: usize) {
        // One that loads two files, or is defined twice, says too little.
        let single = !all.iter().any(|other| loads(other.kind) && other != wrapper);
        let name = argument.map(|(inside, after)| (self.trim(inside), after)).filter(|(name, _)| name.0 < name.1);
        if let Some((name, after)) = name.filter(|_| single) {
            if self.literal(name) && !self.text[name.0..name.1].contains(&b'%') {
                let inner = String::from_utf8_lossy(&self.text[name.0..name.1]);
                let whole = format!("{}{inner}{}", wrapper.prefix, wrapper.suffix);
                self.push(wrapper.kind, name, (from, after), wrapper.level);
                self.out.facts.last_mut().expect("just pushed").hash = hash(whole.as_bytes());
                if whole.len() > name.1 - name.0 {
                    self.out.affixes.push((name.0 as u32, wrapper.prefix.clone(), wrapper.suffix.clone()));
                }
                return;
            }
            if self.learn(wrapper.kind, name, wrapper.level, false) {
                let outer = self.out.wrappers.last_mut().expect("just learned");
                outer.prefix.insert_str(0, &wrapper.prefix);
                outer.suffix.push_str(&wrapper.suffix);
                return;
            }
        }
        match wrapper.kind {
            Kind::Input => self.out.open_inputs = true,
            Kind::Bib => self.out.open_cites = true,
            _ => {}
        }
    }

    /// Identifies a file name whether or not it is written with its extension.
    fn stem(&self, name: Range) -> u64 {
        let (start, end) = self.trim(name);
        let name = &self.text[start..end];
        let endings = [&b".tex"[..], b".bib", b".sty", b".pdf", b".png", b".jpg", b".eps"];
        hash(endings.iter().find_map(|ending| name.strip_suffix(*ending)).unwrap_or(name))
    }

    /// `\begin{filecontents}[..]{name}` provides a file, and often the
    /// bibliography of an example.
    fn written(&mut self, from: usize, at: usize, end: usize) {
        let Some((name, after)) = self.group(self.skip_options(at), false).filter(|(_, after)| *after <= end) else {
            return;
        };
        let name = self.trim(name);
        if name.0 >= name.1 || !self.literal(name) {
            return;
        }
        self.push(Kind::Written, name, (from, end), 0);
        if !self.text[name.0..name.1].ends_with(b".bib") {
            self.out.open_labels = true;
            return;
        }
        let Ok(body) = std::str::from_utf8(&self.text[after..end]) else {
            return;
        };
        let shift = after as u32;
        self.out.facts.extend(crate::bib::scan(body).facts.into_iter().map(|fact| Fact {
            start: fact.start + shift,
            end: fact.end + shift,
            from: fact.from + shift,
            to: fact.to + shift,
            ..fact
        }));
    }

    fn names(&mut self, kind: Kind, list: Range, whole: Range, split: bool) {
        let mut start = list.0;
        loop {
            let mut end = start;
            while end < list.1 && !(split && self.text[end] == b',') {
                end = if self.text[end] == b'%' { self.line_end(end).min(list.1) } else { end + 1 };
            }
            let mut name = self.trim((start, end));
            // Two halves of a name can only have a comment between them.
            let mut whole_name = true;
            if let Some(found) = memchr(b'%', &self.text[name.0..name.1])
                && self.literal((name.0, name.0 + found))
            {
                let rest = self.trim((name.0 + found, name.1));
                whole_name = rest.0 >= rest.1;
                name = self.trim((name.0, name.0 + found));
            }
            if name.0 < name.1 && &self.text[name.0..name.1] != b"*" {
                if whole_name && self.literal(name) {
                    let load = loads(kind) || matches!(kind, Kind::Package | Kind::Class);
                    let optional = load && !self.optional.is_empty() && self.optional.contains(&self.stem(name));
                    self.push(kind, name, whole, if optional { 3 } else { 0 });
                // `\includestandalone` loads more than it says.
                } else if self.text[whole.0..].starts_with(b"\\includestandalone") || !self.learn(kind, name, 0, split)
                {
                    // A name that a package makes for itself, such as
                    // `\label{\the\changes}`, is none that somebody types.
                    let private = self.package && memchr(b'#', &self.text[name.0..name.1]).is_none();
                    match kind {
                        Kind::Label | Kind::Entry if private => {}
                        Kind::Label => self.out.open_labels = true,
                        Kind::Entry | Kind::Bib => self.out.open_cites = true,
                        Kind::Term => self.out.open_terms = true,
                        Kind::Input => self.out.open_inputs = true,
                        _ => {}
                    }
                }
            }
            if end >= list.1 {
                break;
            }
            start = end + 1;
        }
    }

    /// Notes a command and returns the hash of its name.
    fn used(&mut self, from: usize, end: usize) -> u64 {
        let key = hash(&self.text[from + 1..end]);
        self.out.uses.hash.push(key as u32);
        self.out.uses.at.push(from as u32);
        self.out.uses.len.push((end - from - 1).min(255) as u8);
        key
    }

    fn command(&mut self) {
        let text = self.text;
        let from = self.at;
        let name = from + 1;
        let mut end = name;
        while text.get(end).is_some_and(|&byte| self.letter(byte)) {
            end += 1;
        }
        if end == name {
            // A control symbol owns one character, which keeps `\{` out of the
            // brace count. Later bytes of a wide character are plain text.
            self.at = (name + 1).min(text.len());
            return;
        }
        self.at = end;
        let key = self.used(from, end);
        // `\string\label` prints the name of a command.
        if from == self.defined || text[..from].ends_with(b"\\string") {
            return;
        }
        let mut role = self.table.role(key);
        // Written so that a program that looks for packages misses it.
        if role == Some(Role::NamedUse)
            && let Some((word, after)) = self.spelled_out(from)
            && self.table.role(hash(&text[word.0..word.1])) == Some(Role::Package)
        {
            (role, end) = (Some(Role::Package), after);
        }
        let Some(role) = role else {
            // Followed by `{` it is a macro such as `\ifthenelse`, without a `\fi`.
            if let Some(wrappers) = self.wrappers.get(&key).filter(|_| !self.wrappers.is_empty()) {
                self.stand_in(wrappers, from, end);
                return self.unwrap(wrappers, from, end);
            }
            let word = &text[name..end];
            if self.expl && word.contains(&b':') {
                return self.expl_definition(from, (name, end));
            }
            if word.starts_with(b"if")
                && word != b"iff"
                && from >= self.body
                && text.get(self.blanks(end)) != Some(&b'{')
            {
                self.branches.push(self.depth());
            }
            return;
        };
        match role {
            Role::Section(level) => {
                let after = self.skip_options(self.star(end));
                if let Some((title, after)) = self.group(after, false) {
                    let title = self.trim(title);
                    if from >= self.body {
                        self.push(Kind::Section, title, (from, after), level);
                    } else if !self.literal(title) {
                        self.learn(Kind::Section, title, level, false);
                    }
                }
            }
            Role::Label => {
                if let Some((list, after)) = self.group(self.skip_options(end), false) {
                    self.names(Kind::Label, list, (from, after), false);
                }
            }
            Role::Ref | Role::RefList => {
                if let Some((list, after)) = self.group(self.skip_options(self.star(end)), false) {
                    self.names(Kind::Ref, list, (from, after), role == Role::RefList);
                }
            }
            Role::RefRange => {
                let mut at = self.star(end);
                for _ in 0..2 {
                    let Some((list, after)) = self.group(at, false) else {
                        break;
                    };
                    self.names(Kind::Ref, list, (from, after), false);
                    at = after;
                }
            }
            Role::RefOption => {
                if let Some((list, after)) = self.option(end) {
                    self.names(Kind::Ref, list, (from, after), false);
                }
            }
            Role::Cite => self.cite(from, end),
            Role::Begin => self.begin(from, end),
            Role::End => self.end(from, end),
            Role::Term | Role::Gloss => {
                if let Some((name, after)) = self.group(self.skip_options(self.star(end)), false) {
                    let kind = if role == Role::Term { Kind::Term } else { Kind::Gloss };
                    self.names(kind, name, (from, after), false);
                }
            }
            Role::OpenTerms => self.out.open_terms = true,
            Role::Library(number) => {
                if let Some((list, after)) = self.group(self.skip_options(end), false) {
                    let first = self.out.facts.len();
                    self.names(Kind::Library, list, (from, after), true);
                    for fact in &mut self.out.facts[first..] {
                        fact.level = number;
                    }
                }
            }
            Role::NewCommand => {
                self.define(from, self.star(end), 1);
                self.parameters(self.star(end), false);
            }
            Role::DocumentCommand => {
                self.define(from, end, 2);
                self.parameters(end, true);
            }
            Role::Operator => self.define(from, self.star(end), 1),
            Role::Let => {
                self.define(from, end, 0);
                // `\let\ifa\ifb` names conditionals and starts none. What
                // follows `\newlength\x` is already something else.
                let word = &text[name..end];
                let copies = word.ends_with(b"let") || word.ends_with(b"CommandCopy");
                let mut at = end;
                for _ in 0..1 + usize::from(copies) {
                    if let Some((_, after)) = self.control_word(at) {
                        self.body = self.body.max(after);
                        at = self.blanks(after);
                        at += usize::from(text.get(at) == Some(&b'='));
                    }
                }
            }
            Role::NewIf => {
                self.define(from, end, 0);
                if let Some(((start, stop), after)) = self.control_word(end) {
                    self.body = self.body.max(after);
                    if text[start..stop].starts_with(b"if") && stop > start + 2 {
                        let word = String::from_utf8_lossy(&text[start + 2..stop]);
                        self.make(format!("{word}true"), (start + 2, stop), (from, after));
                        self.make(format!("{word}false"), (start + 2, stop), (from, after));
                    }
                }
            }
            Role::Counter => {
                if let Some((outer, after)) = self.group(end, false).and_then(|(_, after)| self.option(after)) {
                    self.names(Kind::Count, outer, (from, after), false);
                }
                if let Some((name, after)) = self.group(end, false) {
                    self.names(Kind::Counter, name, (from, after), false);
                    let name = self.trim(name);
                    if name.0 < name.1 && self.literal(name) {
                        let word = String::from_utf8_lossy(&text[name.0..name.1]);
                        self.make(format!("the{word}"), name, (from, after));
                    }
                }
            }
            Role::Count(count) => {
                let mut at = self.star(end);
                for _ in 0..count {
                    let Some((name, after)) = self.group(at, false) else { break };
                    self.names(Kind::Count, name, (from, after), false);
                    at = after;
                }
            }
            Role::NamedDef => {
                // Two commands of algorithm2e define three names.
                let count = if matches!(&text[name..end], b"SetKwIF" | b"SetKwSwitch") { 3 } else { 1 };
                let mut at = end;
                for _ in 0..count {
                    let Some((name, after)) = self.group(at, false) else { break };
                    let name = self.trim(name);
                    if name.0 < name.1 && self.literal(name) {
                        let done = self.next_body(after);
                        self.push(Kind::Macro, name, (from, done), 0);
                    }
                    at = after;
                }
            }
            Role::NamedUse => {
                let found = match &text[name..end] == b"csname" {
                    true => self.spelled_out(from),
                    false => self.group(end, false),
                };
                if let Some((name, _)) = found
                    && name.0 < name.1
                    && self.literal(name)
                {
                    self.out.uses.hash.push(hash(&text[name.0..name.1]) as u32);
                    self.out.uses.at.push(name.0 as u32 - 1);
                    self.out.uses.len.push((name.1 - name.0).min(255) as u8);
                }
            }
            Role::Loop => self.loop_variables(end),
            Role::Def => {
                if let Some((name, after)) = self.control_word(end) {
                    self.defined = name.0 - 1;
                    let done = self.next_body(after);
                    self.code(after, done);
                    self.push(Kind::Macro, name, (from, done), 0);
                    let open = memchr(b'{', &text[after..done]).map_or(done, |found| after + found);
                    self.stands_for(name, (open, done));
                }
            }
            Role::NewEnvironment => self.environment(from, self.star(end), 2),
            Role::DocumentEnvironment => self.environment(from, end, 3),
            Role::Theorem | Role::Box | Role::BoxTheorem => {
                let at = self.skip_options(self.star(end));
                self.environment(from, at, 0);
                if role != Role::Theorem || &text[name..end] == b"declaretheorem" {
                    self.labelled(at, role == Role::BoxTheorem);
                }
            }
            Role::VerbatimEnvironment => {
                if let Some((name, _)) = self.group(self.skip_options(end), false) {
                    self.verbatim(&text[name.0..name.1]);
                }
                self.environment(from, self.skip_options(end), 2);
            }
            Role::Minted => {
                let option = self.option(end);
                let Some((language, after)) = self.group(option.map_or(end, |(_, after)| after), false) else {
                    return;
                };
                let (place, ending) = match (option, &text[name..end]) {
                    (Some((own, _)), _) => (self.trim(own), ""),
                    (_, b"newminted") => (self.trim(language), "code"),
                    (_, b"newmintinline") => (self.trim(language), "inline"),
                    _ => (self.trim(language), "file"),
                };
                let whole = (from, self.own_body(after, 1));
                if place.0 >= place.1 || !self.literal(place) {
                    return;
                }
                let made = format!("{}{ending}", String::from_utf8_lossy(&text[place.0..place.1]));
                if &text[name..end] == b"newminted" {
                    self.verbatim(made.as_bytes());
                    self.verbatim(format!("{made}*").as_bytes());
                    return self.make_as(Kind::EnvDef, made, place, whole);
                }
                let kind = if &text[name..end] == b"newmintinline" { Kind::Literal } else { Kind::Listing };
                self.out.wrappers.push(Wrapper { macro_hash: hash(made.as_bytes()), kind, ..Wrapper::raw(b"") });
                self.make(made, place, whole);
            }
            Role::Input => {
                if let Some((path, after)) = self.group(end, false) {
                    self.names(Kind::Input, path, (from, after), false);
                } else {
                    let start = self.blanks(end);
                    let stop = text[start..]
                        .iter()
                        .position(|byte| byte.is_ascii_whitespace() || matches!(byte, b'\\' | b'{' | b'}' | b'%'))
                        .map_or(text.len(), |found| start + found);
                    if start < stop && start > end {
                        self.names(Kind::Input, (start, stop), (from, stop), false);
                    } else {
                        self.out.open_inputs = true;
                    }
                }
            }
            Role::Import(rooted) => {
                if let Some((directory, after)) = self.group(self.star(end), false)
                    && let Some((path, after)) = self.group(after, false)
                {
                    let (directory, path) = (self.trim(directory), self.trim(path));
                    if self.literal(directory) && self.literal(path) {
                        self.push(Kind::ImportDir, directory, (from, after), u8::from(rooted));
                        self.push(Kind::Input, path, (from, after), 2);
                    } else {
                        self.out.open_inputs = true;
                    }
                }
            }
            // The advice in an error message.
            Role::Package if text[..from].ends_with(b"\\protect") => {}
            Role::Package => {
                if let Some((list, after)) = self.group(self.skip_options(end), false) {
                    self.names(Kind::Package, list, (from, after), true);
                    // Elsewhere, a `listing` is a float.
                    if memmem::find(&text[list.0..list.1], b"moreverb").is_some() {
                        self.verbatim(b"listing");
                    }
                }
            }
            Role::Class => {
                let options = self.option(end);
                if let Some((class, after)) = self.group(options.map_or(end, |(_, after)| after), false) {
                    self.names(Kind::Class, class, (from, after), false);
                    if &text[class.0..class.1] == b"subfiles"
                        && let Some((main, _)) = options
                    {
                        self.names(Kind::Input, main, (from, after), false);
                    }
                }
            }
            Role::OptionalInput => {
                if let Some((path, after)) = self.group(end, false) {
                    self.optional.push(self.stem(path));
                    self.names(Kind::Input, path, (from, after), false);
                }
            }
            Role::IfFileExists => {
                if let Some((path, _)) = self.group(end, false) {
                    self.optional.push(self.stem(path));
                }
            }
            Role::BibList | Role::BibResource => {
                if self
                    .option(end)
                    .is_some_and(|((start, stop), _)| memmem::find(&text[start..stop], b"remote").is_some())
                {
                    self.out.open_cites = true;
                    return;
                }
                if let Some((list, after)) = self.group(self.skip_options(end), false) {
                    self.names(Kind::Bib, list, (from, after), role == Role::BibList);
                }
            }
            Role::BibItem => {
                if let Some((key, after)) = self.group(self.skip_options(end), false) {
                    self.names(Kind::Entry, key, (from, after), false);
                }
            }
            Role::Graphics => {
                let at = self.slides(self.star(end));
                if let Some((path, after)) = self.group(self.skip_options(at), false) {
                    self.names(Kind::Graphics, path, (from, after), false);
                }
            }
            Role::Only => {
                if let Some((list, after)) = self.group(end, false) {
                    self.names(Kind::Only, list, (from, after), true);
                }
            }
            Role::Listing(count) => {
                let options = self.option(end);
                if let Some((options, _)) = options {
                    self.option_label(options);
                }
                let mut at = options.map_or(end, |(_, after)| after);
                for _ in 0..count {
                    at = self.group(at, false).map_or(at, |(_, after)| after);
                }
                if let Some((path, after)) = self.group(at, false) {
                    self.names(Kind::Listing, path, (from, after), false);
                }
            }
            Role::Verb => {
                let start = end + usize::from(text.get(end) == Some(&b'*'));
                let is_name = [&b"\\string"[..], b"\\noexpand"].iter().any(|word| text[..from].ends_with(word));
                // Text about `{\verb}` is likelier than one that needs `}`.
                let is_name = is_name || text.get(start) == Some(&b'}');
                if !is_name
                    && let Some(open) = self.delimited(start)
                    && from >= self.body
                    && !b"\\{#%&$@".contains(&text[open])
                {
                    self.problem(Fault::OpenVerb, (open as u32, open as u32 + 1), None);
                }
            }
            Role::InlineCode(language) => {
                let mut at = self.option(end).map_or(end, |(_, after)| after);
                if language && let Some((_, after)) = self.group(at, false) {
                    at = after;
                }
                if text.get(at) == Some(&b'{') {
                    self.raw(at)
                } else {
                    self.delimited(at);
                }
            }
            Role::RawArgument => {
                let at = self.option(end).map_or(end, |(_, after)| after);
                if text.get(at) == Some(&b'{') {
                    self.raw(at);
                }
            }
            Role::IfFalse => self.skip_false(),
            Role::Conditional if from >= self.body => {
                let start = if &text[name..end] == b"fi" { self.branches.pop() } else { self.branches.last().copied() };
                self.conditional |= start != Some(self.depth());
            }
            Role::Conditional => {}
            Role::Catcode => self.catcodes = true,
            Role::ShortVerb(on) => {
                // `\MakeShortVerb{\|}` or `\lstMakeShortInline[..]|`
                let mut at = self.blanks(self.skip_options(self.star(end)));
                at += usize::from(text.get(at) == Some(&b'{'));
                at += usize::from(text.get(at) == Some(&b'\\'));
                if let Some(byte) = text.get(at).filter(|byte| byte.is_ascii_punctuation() && !b"\\{}%".contains(byte))
                {
                    self.plain[*byte as usize] = !on;
                    self.at = at + 1;
                    self.at += usize::from(text.get(self.at) == Some(&b'}'));
                }
            }
            Role::AtLetter(on) => self.at_letter = on,
            Role::Expl(on) => {
                self.expl = on;
                if on {
                    self.expl_start.get_or_insert(end as u32);
                } else if let Some(start) = self.expl_start.take() {
                    self.code(start as usize, from);
                }
            }
            Role::ExternalDocument => {
                let prefix = self.option(end);
                let at = self.skip_options(prefix.map_or(end, |(_, after)| after));
                match self.group(at, false) {
                    Some((path, after)) if self.literal(self.trim(path)) => {
                        if let Some((prefix, _)) = prefix {
                            self.push(Kind::Prefix, self.trim(prefix), (from, after), 0);
                        }
                        self.push(Kind::External, self.trim(path), (from, after), u8::from(prefix.is_some()));
                    }
                    _ => {
                        self.out.open_labels = true;
                        self.out.open_cites = true;
                    }
                }
            }
        }
    }

    /// Skips `<1-2>`, the slides of beamer on which a command works.
    fn slides(&self, at: usize) -> usize {
        match self.text.get(at) {
            Some(b'<') => memchr(b'>', &self.text[at..]).map_or(at, |found| at + found + 1),
            _ => at,
        }
    }

    fn cite(&mut self, from: usize, end: usize) {
        let mut at = self.slides(self.star(end));
        // `\cites` takes any number of `[..][..]{key}` groups on one line.
        while let Some((list, after)) = self.group(self.skip_options(at), false) {
            self.names(Kind::Cite, list, (from, after), true);
            at = after;
            if !matches!(self.text.get(at), Some(b'[' | b'{')) {
                break;
            }
        }
    }

    fn begin(&mut self, from: usize, end: usize) {
        let Some((name, after)) = self.group(end, false) else {
            return;
        };
        if !self.literal(name) {
            return;
        }
        let key = hash(&self.text[name.0..name.1]);
        let inside = from < self.body;
        self.push(Kind::Begin, name, (from, after), u8::from(inside));
        let wrappers = self.wrappers.get(&Space::Environment.key(key)).map_or(&[][..], Vec::as_slice);
        let raw = self.table.verbatim.contains(&key)
            || self.verbatim.contains(&key)
            || wrappers.iter().any(|wrapper| wrapper.kind == Kind::EnvDef && wrapper.level != LINES);
        let labels = matches!(&self.text[name.0..name.1], b"lstlisting" | b"frame" | b"tcolorbox")
            || wrappers.iter().any(|wrapper| wrapper.group == SETTING);
        if labels && let Some((options, _)) = self.option(after) {
            self.option_label(options);
        }
        if !raw && !wrappers.is_empty() {
            self.unwrap(wrappers, from, after);
        }
        if raw && !inside {
            let mut closer = Vec::with_capacity(name.1 - name.0 + 6);
            closer.extend_from_slice(b"\\end{");
            closer.extend_from_slice(&self.text[name.0..=name.1]);
            match memmem::find(&self.text[after..], &closer) {
                Some(found) => {
                    let start = after + found;
                    self.inert(after, start);
                    if self.table.filecontents.contains(&key) {
                        self.written(from, after, start);
                    }
                    self.at = start + closer.len();
                    self.push(Kind::End, (start + 5, self.at - 1), (start, self.at), 0);
                }
                None => {
                    self.problem(Fault::OpenVerbatim, (name.0 as u32, name.1 as u32), None);
                    self.inert(after, self.text.len());
                    self.at = self.text.len();
                }
            }
            return;
        }
        self.at = after;
        self.grammar(name, true);
        if !inside {
            let name = (name.0 as u32, name.1 as u32);
            let first = self.environments.iter().find(|open| open.hash == key && key == self.table.document);
            if let Some(first) = first.map(|open| open.name) {
                return self.problem(Fault::Again, name, Some(first));
            }
            self.environments.push(Open { hash: key, name, braces: self.braces.len(), made: false, guessed: false });
        }
    }

    fn grammar(&mut self, name: Range, on: bool) {
        if matches!(&self.text[name.0..name.1], b"grammar" | b"syntdiag" | b"syntdiag*") {
            self.quotes = on;
            self.plain[usize::from(b'`')] = !on;
            self.plain[usize::from(b'"')] = !on;
        }
    }

    fn end(&mut self, from: usize, end: usize) {
        let Some((name, after)) = self.group(end, false) else {
            return;
        };
        if !self.literal(name) {
            return;
        }
        self.at = after;
        self.grammar(name, false);
        let inside = from < self.body;
        self.push(Kind::End, name, (from, after), u8::from(inside));
        if inside {
            return;
        }
        let key = hash(&self.text[name.0..name.1]);
        let range = (name.0 as u32, name.1 as u32);
        match self.environments.iter().rposition(|open| open.hash == key) {
            Some(index) => {
                // Everything opened later was not closed. Continue after the pair
                // that does match, so one mistake gives one report.
                for open in self.environments.split_off(index + 1) {
                    self.unclosed(&open, Some(range));
                }
                let open = self.environments.pop().expect("matched environment");
                if open.guessed {
                    self.mixed.push(key);
                }
                if self.braces.len() > open.braces {
                    let brace = self.braces[open.braces];
                    self.problem(Fault::OpenBrace, (brace, brace + 1), Some(range));
                    self.braces.truncate(open.braces);
                }
            }
            None if self.split.iter().any(|(open, _)| open.hash == key) => {
                let index = self.split.iter().rposition(|(open, _)| open.hash == key).expect("found above");
                let (open, brace) = self.split.remove(index);
                if self.braces.len() < open.braces {
                    self.problem(Fault::ExtraBrace, (brace, brace + 1), Some(range));
                }
            }
            None if self.mixed.contains(&key) => {}
            None => match self.environments.last() {
                Some(open) if open.made => {}
                Some(open) if open.hash != self.table.document => {
                    let other = Some(open.name);
                    self.environments.pop();
                    self.problem(Fault::WrongEnd, range, other);
                }
                _ => self.problem(Fault::ExtraEnd, range, None),
            },
        }
        if key == self.table.document {
            // TeX stops reading here.
            for open in std::mem::take(&mut self.environments) {
                self.unclosed(&open, Some(range));
            }
            self.inert(after, self.text.len());
            self.at = self.text.len();
            self.braces.clear();
        }
    }

    /// Begins and ends the environments that a macro stands for.
    fn stand_in(&mut self, wrappers: &[Wrapper], from: usize, end: usize) {
        if from < self.body {
            return;
        }
        let mut halves: Vec<&Wrapper> = Vec::new();
        for wrapper in wrappers.iter().filter(|wrapper| matches!(wrapper.kind, Kind::Begin | Kind::End)) {
            let known = halves.last().filter(|last| last.group == wrapper.group);
            // Two files of the project disagree about it, or its own definition
            // depends on something.
            if wrapper.prefix.is_empty()
                || known.is_some_and(|known| (known.kind, &known.prefix) != (wrapper.kind, &wrapper.prefix))
            {
                self.conditional = true;
                return;
            }
            if known.is_none() {
                halves.push(wrapper);
            }
        }
        let guessed = halves.first().is_some_and(|half| {
            !self.out.wrappers.iter().any(|own| (own.macro_hash, own.kind) == (half.macro_hash, half.kind))
        });
        for wrapper in halves {
            let (key, name) = (hash(wrapper.prefix.as_bytes()), (from as u32, end as u32));
            if wrapper.kind == Kind::End {
                self.end_made(key, name, guessed);
            } else {
                self.environments.push(Open { hash: key, name, braces: self.braces.len(), made: true, guessed });
            }
        }
    }

    /// Ends an environment with a macro, if that fits what is open.
    fn end_made(&mut self, key: u64, range: (u32, u32), guessed: bool) {
        if let Some(index) = self.split.iter().rposition(|(open, _)| open.hash == key) {
            self.split.remove(index);
            self.mixed.extend(guessed.then_some(key));
            return;
        }
        let Some(index) = self.environments.iter().rposition(|open| open.hash == key) else {
            return;
        };
        let open = &self.environments[index];
        let doubtful = guessed && !open.made;
        if doubtful {
            self.mixed.push(key);
        }
        if open.braces == self.braces.len() && !(doubtful && index + 1 < self.environments.len()) {
            for open in self.environments.split_off(index).drain(1..) {
                self.unclosed(&open, Some(range));
            }
        }
    }

    /// The name in `\csname x\endcsname` and the offset after it.
    fn spelled_out(&self, at: usize) -> Option<(Range, usize)> {
        self.text[at..].strip_prefix(b"\\csname")?;
        let start = self.blanks(at + b"\\csname".len());
        let line = &self.text[start..self.line_end(start)];
        let length = memmem::find(line, b"\\endcsname")?;
        let name = self.trim((start, start + length));
        Some((name, start + length + b"\\endcsname".len()))
    }

    /// `\foreach \x/\y [count=\i] in {1/a,2/b} {..}`, or up to a semicolon.
    fn loop_variables(&mut self, at: usize) {
        let limit = (at + 400).min(self.text.len());
        // Not the one in `using int(\x)`.
        let whole = |found: &usize| self.text.get(at + found + 3).is_some_and(|byte| !byte.is_ascii_alphabetic());
        let Some(found) = memmem::find_iter(&self.text[at..limit], b" in").find(whole) else {
            return;
        };
        let head = (at, at + found);
        let mut end = self.blanks(head.1 + 3);
        end = match self.control_word(end) {
            Some((_, after)) => after,
            None => self.group(end, true).map_or(end, |(_, after)| after),
        };
        // In `{1,...,5}`, the dots are no text.
        self.code(at, end);
        end = match self.group(end, true) {
            Some((_, after)) => after,
            None => {
                let rest = &self.text[end..(end + 4000).min(self.text.len())];
                end + memchr(b';', rest).unwrap_or_default()
            }
        };
        let mut start = head.0;
        while let Some(slash) = memchr(b'\\', &self.text[start..head.1]).map(|found| start + found) {
            start = slash + 1;
            while self.text.get(start).is_some_and(|&byte| self.letter(byte)) {
                start += 1;
            }
            // In `[evaluate=\x as \y]` only the second one is new.
            let before = self.text[head.0..slash].trim_ascii_end();
            let used = before.ends_with(b"=") && !before.ends_with(b"count=")
                || [&b"{"[..], b"(", b"using"].iter().any(|end| before.ends_with(end));
            if start > slash + 1 && !used {
                self.push(Kind::Local, (slash + 1, start), (slash, end), 0);
            }
        }
    }

    /// Skips the parameters of a definition and marks its body.
    fn next_body(&mut self, after: usize) -> usize {
        let limit = (after + 256).min(self.text.len());
        let near = &self.text[after..limit];
        // Parameters do not go over an empty line.
        let found = memchr::memchr2_iter(b'{', b'\n', near)
            .take_while(|&at| near[at] == b'{' || !self.ends_paragraph(after + at))
            .find(|&at| near[at] == b'{');
        let open = found.map(|found| after + found);
        open.map_or(after, |open| self.own_body(open, 1))
    }

    /// What `\cs_new:Npn \my_thing:n #1 {..}`, `\tl_new:N \l_my_tl` and the
    /// like define. Their names follow rules, so there is no list of them.
    fn expl_definition(&mut self, from: usize, (start, end): Range) {
        let text = self.text;
        let word = &text[start..end];
        let colon = memchr(b':', word).unwrap_or(word.len() - 1);
        let (verb, types) = (&word[..colon], &word[colon + 1..]);
        let ends = |tail: &[u8]| verb.ends_with(tail);
        let function = verb.starts_with(b"cs_")
            && [&b"cs_new"[..], b"cs_set", b"cs_gset"].iter().any(|start| verb.starts_with(start));
        let condition = verb.starts_with(b"prg_") && ends(b"_conditional") && !ends(b"_eq_conditional");
        let variant = verb == b"cs_generate_variant";
        if !(function || condition || variant || ends(b"_new") || ends(b"_const")) {
            return;
        }
        let named = match types.first() {
            Some(b'N') => self.control_word(end),
            Some(b'c') => self.group(end, false).map(|(name, after)| (self.trim(name), after)),
            _ => None,
        };
        let Some((name, after)) = named.filter(|(name, _)| name.0 < name.1 && self.literal(*name)) else {
            return;
        };
        if types.starts_with(b"N") {
            self.defined = name.0 - 1;
        }
        if !(condition || variant) {
            let has_body = function && types.len() > 1 && !ends(b"_eq");
            let done = if has_body { self.next_body(after) } else { after };
            return self.push(Kind::Macro, name, (from, done), 0);
        }
        // `\cs_generate_variant:Nn \a_b:nn { V , x }` makes `\a_b:Vn` and
        // `\a_b:xn`, and a condition with `{ p , TF }` makes `\a_b_p:nn` and
        // `\a_b:nnTF`.
        let limit = (after + 256).min(text.len());
        let Some(((mut at, close), done)) =
            memchr(b'{', &text[after..limit]).and_then(|open| self.group(after + open, false))
        else {
            return;
        };
        let whole = String::from_utf8_lossy(&text[name.0..name.1]).into_owned();
        let Some((base, types)) = whole.split_once(':') else {
            return;
        };
        while at < close {
            let stop = memchr(b',', &text[at..close]).map_or(close, |found| at + found);
            let place = self.trim((at, stop));
            at = stop + 1;
            let form = String::from_utf8_lossy(&text[place.0..place.1]);
            if form.is_empty() || !form.bytes().all(|byte| byte.is_ascii_alphabetic()) {
                continue;
            }
            let made = match (variant, &*form) {
                (true, _) => format!("{base}:{form}{}", types.get(form.len()..).unwrap_or_default()),
                (false, "p") => format!("{base}_p:{types}"),
                (false, _) => format!("{whole}{form}"),
            };
            self.make(made, place, (from, done));
        }
    }

    /// `\foo` or `{\foo}`: the name without its backslash and the offset after
    /// it. Also `\csname foo\endcsname`, which is another way to write it.
    fn control_word(&self, at: usize) -> Option<(Range, usize)> {
        let mut start = self.blanks(at);
        if self.text[start..].starts_with(b"\\csname") {
            return self.spelled_out(start).filter(|(name, _)| name.0 < name.1 && self.literal(*name));
        }
        let braced = self.text.get(start) == Some(&b'{');
        if braced {
            start = self.blanks(start + 1);
        }
        if self.text.get(start) != Some(&b'\\') {
            return None;
        }
        let mut end = start + 1;
        while self.text.get(end).is_some_and(|&byte| self.letter(byte)) {
            end += 1;
        }
        if end == start + 1 {
            return None;
        }
        let mut after = end;
        if braced {
            after = self.blanks(after);
            if self.text.get(after) != Some(&b'}') {
                return None;
            }
            after += 1;
        }
        Some(((start + 1, end), after))
    }

    /// Marks up to `count` groups as definition text and returns where they end.
    fn own_body(&mut self, mut at: usize, count: usize) -> usize {
        let start = at;
        for _ in 0..count {
            at = self.skip_options(at);
            if self.runaway {
                break;
            }
            match self.group(at, true) {
                Some((_, after)) => at = after,
                None => {
                    self.runaway = self.text.get(self.blanks(at)) == Some(&b'{');
                    break;
                }
            }
        }
        self.body = self.body.max(at);
        self.code(start, at);
        at
    }

    fn define(&mut self, from: usize, at: usize, groups: usize) {
        if let Some((name, after)) = self.control_word(at) {
            self.defined = name.0 - 1;
            let done = if groups == 0 { after } else { self.own_body(after, groups) };
            self.stands_for(name, (after, done));
            self.push(Kind::Macro, name, (from, done), 0);
        }
    }

    /// Learns short forms such as `\newcommand{\bea}{\begin{eqnarray}}`.
    fn stands_for(&mut self, name: Range, (from, to): Range) {
        let whole = &self.text[from..to];
        let bare = whole.strip_prefix(b"{").and_then(|body| body.strip_suffix(b"}")).unwrap_or_default().trim_ascii();
        // `\newcommand{\code}{\lstinline[..]}` takes what follows as it is.
        let inline = ["\\lstinline", "\\mintinline", "\\verb", "\\Verb"].iter().any(|start| {
            bare.strip_prefix(start.as_bytes()).is_some_and(|rest| {
                rest.is_empty()
                    || rest.starts_with(b"[") && rest.ends_with(b"]")
                    || *start == "\\mintinline" && rest.ends_with(b"}")
            })
        });
        if inline {
            let macro_hash = hash(&self.text[name.0..name.1]);
            return self.out.wrappers.push(Wrapper { macro_hash, kind: Kind::Literal, ..Wrapper::raw(b"") });
        }
        if memmem::find(whole, b"\\begin").or_else(|| memmem::find(whole, b"\\end")).is_none() {
            return;
        }
        // The body is the last group, behind the parameters.
        let (mut body, mut at) = ((to, to), from);
        while let Some((inside, after)) = self.group(self.skip_options(at), true).filter(|(_, after)| *after <= to) {
            (body, at) = (inside, after);
        }
        let Some((ends, begins)) = self.halves(body) else {
            return self.halve(name, Kind::Begin, 0, MORE, (to, to));
        };
        // More than the environment, such as text, makes it something else.
        let only = |start: &str, last: Range, stop: usize| {
            bare.starts_with(start.as_bytes()) && self.text[last.1 + 1..stop].trim_ascii().is_empty()
        };
        // `\newcommand{\beq}[1]{\begin{equation}\label{#1}}`
        let labels = begins.len() == 1 && ends.is_empty() && bare.starts_with(b"\\begin{") && {
            let rest = self.text[begins[0].1 + 1..body.1].trim_ascii();
            let name = rest.strip_prefix(b"\\label{").and_then(|rest| rest.strip_suffix(b"}"));
            name.is_some_and(|name| {
                memchr::memchr_iter(b'#', name).count() == 1 && !name.iter().any(|byte| b"{}\\".contains(byte))
            })
        };
        let main = if labels {
            Some(0)
        } else if let [first, rest @ ..] = &begins[..]
            && ends.is_empty()
            && (only("\\begin{", *first, rest.first().map_or(body.1, |next| next.0 - b"\\begin{".len())))
        {
            Some(0)
        } else {
            ends.last().filter(|last| begins.is_empty() && only("\\end{", **last, body.1)).map(|_| ends.len() - 1)
        };
        let all = ends.iter().map(|name| (Kind::End, *name)).chain(begins.iter().map(|name| (Kind::Begin, *name)));
        for (index, (kind, environment)) in all.enumerate().take(9) {
            let level = if main == Some(index) { 0 } else { MORE };
            self.halve(name, kind, index as u8, level, environment);
            self.out.wrappers.last_mut().expect("just added").list = labels;
        }
    }

    /// The environments that a definition body ends and begins without the
    /// other half. `None` if that depends on something.
    fn halves(&self, (mut at, to): Range) -> Option<(Vec<Range>, Vec<Range>)> {
        let (mut ends, mut begins): (Vec<Range>, Vec<Range>) = Default::default();
        let mut depends = false;
        while let Some(found) = memchr::memchr2(b'\\', b'%', &self.text[at..to]) {
            let start = at + found + 1;
            if self.text[start - 1] == b'%' {
                at = self.line_end(start - 1).min(to);
                continue;
            }
            let mut end = start;
            while end < to && self.letter(self.text[end]) {
                end += 1;
            }
            at = end.max(start + 1).min(to);
            let word = &self.text[start..end];
            depends |= word != b"iff" && [&b"if"[..], b"If", b"else"].iter().any(|start| word.starts_with(start));
            if !matches!(word, b"begin" | b"end") {
                continue;
            }
            let Some((name, after)) = self.group(end, false) else { continue };
            at = after;
            if word == b"begin" {
                begins.push(name);
            } else if let Some(open) = begins.pop() {
                depends |= self.text[open.0..open.1] != self.text[name.0..name.1];
            } else {
                ends.push(name);
            }
        }
        let mut all = ends.iter().chain(&begins).peekable();
        depends &= all.peek().is_some();
        (!depends && all.all(|name| self.literal(*name))).then_some((ends, begins))
    }

    /// Notes a macro that begins or ends an environment.
    fn halve(&mut self, name: Range, kind: Kind, group: u8, level: u8, environment: Range) {
        self.out.wrappers.push(Wrapper {
            macro_hash: hash(&self.text[name.0..name.1]),
            group,
            kind,
            level,
            list: false,
            prefix: String::from_utf8_lossy(&self.text[environment.0..environment.1]).into_owned(),
            suffix: String::new(),
        });
    }

    /// Notes an environment that TeX does not read.
    fn verbatim(&mut self, name: &[u8]) {
        self.verbatim.push(hash(name));
        self.out.wrappers.push(Wrapper::raw(name));
    }

    /// Learns from the definition of an environment whether TeX reads what is
    /// in it, as in `\newenvironment{code}{\verbatim}{\endverbatim}`.
    fn reads(&mut self, name: Range, definition: Range) {
        let (mut at, mut lines) = (definition.0, false);
        while let Some(found) = memchr(b'\\', &self.text[at..definition.1]) {
            let start = at + found + 1;
            let mut end = start;
            while end < definition.1 && self.letter(self.text[end]) {
                end += 1;
            }
            at = end.max(start + 1).min(definition.1);
            let mut word = &self.text[start..end];
            if word == b"begin"
                && let Some((inner, _)) = self.group(end, false)
            {
                word = &self.text[inner.0..inner.1];
            }
            let key = hash(word);
            let known = self.wrappers.get(&Space::Environment.key(key)).into_iter().flatten();
            if word == b"VerbatimEnvironment"
                || self.table.verbatim.contains(&key)
                || self.verbatim.contains(&key)
                || known.clone().any(|wrapper| wrapper.kind == Kind::EnvDef && wrapper.level != LINES)
            {
                return self.verbatim(&self.text[name.0..name.1]);
            }
            lines |= matches!(word, b"obeylines" | b"obeyspaces" | b"obeycr");
        }
        if lines {
            self.out.wrappers.push(Wrapper { level: LINES, ..Wrapper::raw(&self.text[name.0..name.1]) });
        }
    }

    fn environment(&mut self, from: usize, at: usize, groups: usize) {
        if let Some((name, after)) = self.group(at, false) {
            let name = self.trim(name);
            let done = self.own_body(after, groups);
            if groups > 0 {
                self.reads(name, (after, done));
            }
            if name.0 < name.1 && self.literal(name) {
                self.push(Kind::EnvDef, name, (from, done), 0);
            }
        }
    }

    /// Remembers that the environment named at `at` can have a label. That of
    /// `\newtcbtheorem{x}{Title}{settings}{thm}` is `thm:` and an argument.
    fn labelled(&mut self, at: usize, theorem: bool) {
        let Some((name, mut at)) = self.group(at, false).filter(|(name, _)| self.literal(*name)) else {
            return;
        };
        let mut found = Wrapper { group: SETTING, kind: Kind::Label, ..Wrapper::raw(&self.text[name.0..name.1]) };
        self.out.wrappers.push(found.clone());
        let mut groups = [(0, 0); 3];
        for group in groups.iter_mut().filter(|_| theorem) {
            let Some((inside, after)) = self.group(at, false) else {
                return;
            };
            (*group, at) = (inside, after);
        }
        let [_, settings, prefix] = groups.map(|(start, end)| &self.text[start..end]);
        if !theorem || prefix.is_empty() {
        } else if self.literal(groups[2]) && memmem::find(settings, b"separator").is_none() {
            found.group = 1;
            found.prefix = format!("{}:", String::from_utf8_lossy(prefix.trim_ascii()));
            self.out.wrappers.push(found);
        } else {
            self.out.open_labels = true;
        }
    }

    fn option_label(&mut self, options: Range) {
        let mut start = options.0;
        while start < options.1 {
            let mut end = start;
            let mut depth = 0usize;
            while end < options.1 && (depth > 0 || self.text[end] != b',') {
                match self.text[end] {
                    b'{' => depth += 1,
                    b'}' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                end += 1;
            }
            let item = self.trim((start, end));
            if self.text[item.0..item.1].starts_with(b"label")
                && let Some(equals) = memchr(b'=', &self.text[item.0..item.1])
                && self.text[item.0 + 5..item.0 + equals].iter().all(u8::is_ascii_whitespace)
            {
                let mut value = self.trim((item.0 + equals + 1, item.1));
                if value.1 > value.0 + 1 && self.text[value.0] == b'{' && self.text[value.1 - 1] == b'}' {
                    value = self.trim((value.0 + 1, value.1 - 1));
                }
                self.names(Kind::Label, value, item, false);
            }
            start = end + 1;
        }
    }

    /// Returns where the first delimiter is if there is no second one.
    fn delimited(&mut self, mut start: usize) -> Option<usize> {
        while matches!(self.text.get(start), Some(b' ' | b'\t')) {
            start += 1;
        }
        let delimiter = *self.text.get(start)?;
        if delimiter.is_ascii_whitespace() || !delimiter.is_ascii() {
            return None;
        }
        let line = self.line_end(start);
        let Some(found) = memchr(delimiter, &self.text[start + 1..line]) else {
            return Some(start);
        };
        self.at = start + found + 2;
        self.inert(start, self.at);
        None
    }

    /// A symbol in a grammar, such as `` `$' `` or `"{"`. Only `\` keeps its
    /// meaning in it.
    fn quoted(&mut self, close: u8) {
        let start = self.at;
        let line = &self.text[start..self.line_end(start)];
        let mut end = 1;
        while end < line.len() && line[end] != close {
            end += if line[end] == b'\\' { 2 } else { 1 };
        }
        self.at += 1;
        if end < line.len() {
            self.at = start + end + 1;
            self.inert(start, self.at);
        }
    }

    /// An argument in which `%` and `\` are ordinary characters.
    fn raw(&mut self, open: usize) {
        let mut depth = 0usize;
        for (index, byte) in self.text[open..].iter().enumerate() {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        self.at = open + index + 1;
                        self.inert(open + 1, open + index);
                        return;
                    }
                }
                b'\n' if self.ends_paragraph(open + index) => return,
                _ => {}
            }
        }
    }

    fn skip_false(&mut self) {
        let mut depth = 0usize;
        let mut closed = false;
        let mut at = self.at;
        while let Some(found) = memchr::memchr2(b'\\', b'%', &self.text[at..]) {
            at += found;
            if self.text[at] == b'%' {
                at = self.line_end(at);
                continue;
            }
            let start = at + 1;
            let mut end = start;
            while self.text.get(end).is_some_and(|&byte| self.letter(byte)) {
                end += 1;
            }
            match &self.text[start..end] {
                b"fi" if depth == 0 => {
                    self.inert(self.at, start - 1);
                    self.used(start - 1, end);
                    self.at = end;
                    return;
                }
                b"else" if depth == 0 => {
                    self.inert(self.at, start - 1);
                    self.at = end;
                    self.conditional = true;
                    return;
                }
                b"fi" => {
                    depth -= 1;
                    closed = true;
                }
                b"iff" | b"ifthenelse" => {}
                name if name.starts_with(b"if") => depth += 1,
                _ => {}
            }
            at = end.max(start + 1).min(self.text.len());
        }
        // With a `\fi`, one of the names may just look like a condition.
        if !closed {
            let start = self.at - b"\\iffalse".len();
            self.problem(Fault::OpenFalse, (start as u32, self.at as u32), None);
            self.inert(self.at, self.text.len());
            self.at = self.text.len();
        }
    }
}
