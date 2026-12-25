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
    /// `\\verb|x` without the second delimiter, which is what is reported.
    OpenVerb,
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
/// `\\newcommand{\\figref}[1]{Figure~\\ref{fig:#1}}`. One of the kind `Begin` or
/// `End` stands for the environment in `prefix`, and one of the kind `EnvDef` is
/// an environment that TeX does not read.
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

/// The level of a macro whose name is in [`Scan::made`].
pub const MADE: u8 = 1;

/// The parameters of the definition whose body is being scanned.
struct Parameters {
    macro_hash: u64,
    /// For each parameter the group that holds it, `None` for other kinds.
    groups: Vec<Option<u8>>,
}

struct Open {
    hash: u64,
    name: (u32, u32),
    braces: usize,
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
    /// A group ran to the end of the file, so later searches would as well.
    runaway: bool,
    /// Where the open region of `\\ExplSyntaxOn` starts.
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
        runaway: false,
        expl_start: None,
    };
    if let Some(short) = short {
        scanner.plain[usize::from(short)] = false;
    }
    scanner.run();
    scanner.finish(package)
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
                _ => {
                    let start = self.at;
                    self.at += 1;
                    self.delimited(start);
                }
            }
        }
    }

    fn finish(mut self, package: bool) -> Scan {
        if let Some(start) = self.expl_start {
            self.code(start as usize, self.text.len());
        }
        for (open, _) in std::mem::take(&mut self.split) {
            self.problem(Fault::OpenEnvironment, open.name, None);
        }
        for open in std::mem::take(&mut self.environments) {
            self.problem(Fault::OpenEnvironment, open.name, None);
        }
        if let Some(&brace) = self.braces.first() {
            self.problem(Fault::OpenBrace, (brace, brace + 1), None);
        }
        // Queries search backwards from a name.
        if !self.out.facts.is_sorted_by_key(|fact| fact.start) {
            self.out.facts.sort_by_key(|fact| fact.start);
        }
        let (package, conditional, catcodes) = (package, self.conditional, self.catcodes);
        self.out.problems.retain(|problem| match problem.fault {
            Fault::OpenVerbatim | Fault::OpenVerb => !package,
            Fault::ExtraBrace | Fault::OpenBrace => !(package || catcodes || conditional),
            _ => !(package || conditional),
        });
        self.out
    }

    fn problem(&mut self, fault: Fault, range: (u32, u32), other: Option<(u32, u32)>) {
        self.out.problems.push(Problem { fault, start: range.0, end: range.1, other });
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
        self.push(Kind::Macro, near, whole, MADE);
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
                b'%' => at = self.line_end(at),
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
            for &byte in &self.text[spec.0..spec.1] {
                match byte {
                    b'{' => depth += 1,
                    b'}' => depth = depth.saturating_sub(1),
                    b'm' if depth == 0 => {
                        groups.push(Some(count));
                        count += 1;
                    }
                    b's' | b'o' | b'O' if depth == 0 => groups.push(None),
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
        self.current = Some(Parameters { macro_hash: hash(&self.text[name.0..name.1]), groups });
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
        let useful = matches!(kind, Kind::Label | Kind::Ref | Kind::Cite | Kind::Section | Kind::Term | Kind::Gloss);
        if !useful || !(plain(prefix) && plain(suffix)) {
            return false;
        }
        let part = |part: &[u8]| String::from_utf8_lossy(part).into_owned();
        let macro_hash = current.macro_hash;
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
        for wrapper in wrappers {
            if matches!(wrapper.kind, Kind::Begin | Kind::End) {
                continue;
            }
            let Some(&(inside, after)) = groups.get(usize::from(wrapper.group)) else {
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

    /// Identifies a file name whether or not it is written with its extension.
    fn stem(&self, name: Range) -> u64 {
        let (start, end) = self.trim(name);
        let name = &self.text[start..end];
        hash(name.strip_suffix(b".tex").or(name.strip_suffix(b".bib")).or(name.strip_suffix(b".sty")).unwrap_or(name))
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
            let end = if split {
                memchr(b',', &self.text[start..list.1]).map_or(list.1, |found| start + found)
            } else {
                list.1
            };
            let name = self.trim((start, end));
            if name.0 < name.1 && &self.text[name.0..name.1] != b"*" {
                if self.literal(name) {
                    let load = matches!(kind, Kind::Input | Kind::Bib | Kind::Package | Kind::Class);
                    let optional = load && !self.optional.is_empty() && self.optional.contains(&self.stem(name));
                    self.push(kind, name, whole, if optional { 3 } else { 0 });
                } else if !self.learn(kind, name, 0, split) {
                    match kind {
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
        let key = hash(&text[name..end]);
        self.out.uses.hash.push(key as u32);
        self.out.uses.at.push(from as u32);
        self.out.uses.len.push((end - name).min(255) as u8);
        if from == self.defined {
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
                // `\let\ifa\ifb` names conditionals and starts none.
                let mut at = end;
                for _ in 0..2 {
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
                if let Some((name, after)) = self.group(end, false) {
                    let name = self.trim(name);
                    if name.0 < name.1 && self.literal(name) {
                        let word = String::from_utf8_lossy(&text[name.0..name.1]);
                        self.make(format!("the{word}"), name, (from, after));
                    }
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
                    self.stands_for(name, (after, done));
                }
            }
            Role::NewEnvironment => self.environment(from, self.star(end), 2),
            Role::DocumentEnvironment => self.environment(from, end, 3),
            Role::Theorem | Role::Box => self.environment(from, self.skip_options(self.star(end)), 0),
            Role::VerbatimEnvironment => {
                if let Some((name, _)) = self.group(self.skip_options(end), false) {
                    self.verbatim.push(hash(&text[name.0..name.1]));
                    self.out.wrappers.push(Wrapper::raw(&text[name.0..name.1]));
                }
                self.environment(from, self.skip_options(end), 2);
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
            Role::Package => {
                if let Some((list, after)) = self.group(self.skip_options(end), false) {
                    self.names(Kind::Package, list, (from, after), true);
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
                if let Some((path, after)) = self.group(self.skip_options(self.star(end)), false) {
                    self.names(Kind::Graphics, path, (from, after), false);
                }
            }
            Role::Listing => {
                if let Some((options, _)) = self.option(end) {
                    self.option_label(options);
                }
            }
            Role::Verb => {
                let start = end + usize::from(text.get(end) == Some(&b'*'));
                let is_name = [&b"\\string"[..], b"\\noexpand"].iter().any(|word| text[..from].ends_with(word));
                // Text about `{\\verb}` is likelier than one that needs `}`.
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

    fn cite(&mut self, from: usize, end: usize) {
        let mut at = self.star(end);
        if self.text.get(at) == Some(&b'<') {
            at = memchr(b'>', &self.text[at..]).map_or(at, |found| at + found + 1);
        }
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
        let raw = self.table.verbatim.contains(&key)
            || self.verbatim.contains(&key)
            || self.wrappers.contains_key(&Space::Environment.key(key));
        if matches!(&self.text[name.0..name.1], b"lstlisting" | b"frame" | b"tcolorbox")
            && let Some((options, _)) = self.option(after)
        {
            self.option_label(options);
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
        if !inside {
            let name = (name.0 as u32, name.1 as u32);
            self.environments.push(Open { hash: key, name, braces: self.braces.len() });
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
                for open in self.environments.drain(index + 1..).collect::<Vec<_>>() {
                    self.problem(Fault::OpenEnvironment, open.name, Some(range));
                }
                let open = self.environments.pop().expect("matched environment");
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
            None => match self.environments.last() {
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
            self.inert(after, self.text.len());
            self.at = self.text.len();
            self.braces.clear();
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
        let open = memchr(b'{', &self.text[after..limit]).map(|found| after + found);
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

    /// Learns short forms such as `\\newcommand{\\bea}{\\begin{eqnarray}}`.
    fn stands_for(&mut self, name: Range, (from, to): Range) {
        let body = &self.text[from..to];
        let Some(body) = body.strip_prefix(b"{").and_then(|body| body.strip_suffix(b"}")) else {
            return;
        };
        let body = body.trim_ascii();
        let (kind, start) = if body.starts_with(b"\\begin{") {
            (Kind::Begin, 7)
        } else if body.starts_with(b"\\end{") {
            (Kind::End, memmem::rfind(body, b"\\end{").unwrap_or_default() + 5)
        } else {
            return;
        };
        let Some(length) = memchr(b'}', &body[start..]) else {
            return;
        };
        // More than the environment, such as text, makes it something else.
        let rest = &body[start + length + 1..];
        if !(rest.is_empty() || rest.starts_with(b"\\begin{")) {
            return;
        }
        self.out.wrappers.push(Wrapper {
            macro_hash: hash(&self.text[name.0..name.1]),
            group: 0,
            kind,
            level: 0,
            list: false,
            prefix: String::from_utf8_lossy(&body[start..start + length]).into_owned(),
            suffix: String::new(),
        });
    }

    fn environment(&mut self, from: usize, at: usize, groups: usize) {
        if let Some((name, after)) = self.group(at, false) {
            let name = self.trim(name);
            let done = self.own_body(after, groups);
            if name.0 < name.1 && self.literal(name) {
                self.push(Kind::EnvDef, name, (from, done), 0);
            }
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
                    self.at = end;
                    return;
                }
                b"else" if depth == 0 => {
                    self.inert(self.at, start - 1);
                    self.at = end;
                    self.conditional = true;
                    return;
                }
                b"fi" => depth -= 1,
                b"iff" | b"ifthenelse" => {}
                name if name.starts_with(b"if") => depth += 1,
                _ => {}
            }
            at = end.max(start + 1).min(self.text.len());
        }
    }
}
