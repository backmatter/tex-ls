//! The tokens of one file with what surrounds them, for everything that looks
//! at more than names: rules, colors, selections and formatting. They are made
//! when something asks for them and are not kept.
//!
//! The scanner has already decided what TeX reads as it is and how far command
//! names go, so both views of a file always agree.
use crate::commands::table;
use crate::hash::{HashedMap, hash};
use crate::known::{Argument, Holds, Nature, known};
use crate::project::Space;
use crate::scan::{Kind, LINES, Scan, Wrappers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mark {
    /// `\name`
    Word,
    /// A backslash and one other character.
    Symbol,
    Open,
    Close,
    /// `[`, which only opens something after a command that takes options.
    Left,
    Right,
    /// `$`, `$$`, `\(`, `\)`, `\[` or `\]`.
    Math,
    /// Up to the end of the line, without it.
    Comment,
    Space,
    /// Blanks with one line end.
    Line,
    /// Blanks with an empty line: a new paragraph.
    Break,
    Text,
    /// Read by TeX as it is.
    Raw,
    /// `&`
    Tab,
    /// `^` or `_`
    Script,
    /// `#1`
    Parameter,
    Tie,
}

impl Mark {
    pub fn is_blank(self) -> bool {
        matches!(self, Self::Space | Self::Line | Self::Break)
    }
}

pub const MATH: u8 = 1;
/// Certainly printed as running text.
pub const PROSE: u8 = 2;
/// Part of a definition or a program.
pub const CODE: u8 = 4;
/// A name, a length or a setting.
pub const NAME: u8 = 8;
/// Line ends or characters have another meaning here.
pub const KEEP: u8 = 16;

pub const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: u32,
    pub end: u32,
    /// The token that closes or opens this one, `NONE` without a partner. For
    /// environments these are the words `\begin` and `\end`.
    pub mate: u32,
    pub mark: Mark,
    pub flags: u8,
}

impl Token {
    pub fn is(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

pub struct Tokens<'a> {
    pub text: &'a str,
    pub all: Vec<Token>,
    /// Tokens that start a formula which does not end.
    pub open_math: Vec<u32>,
}

/// Environments that a configuration describes, by name.
pub type Natures = HashedMap<Nature>;

impl<'a> Tokens<'a> {
    pub fn str(&self, index: usize) -> &'a str {
        let token = &self.all[index];
        &self.text[token.start as usize..token.end as usize]
    }

    /// The name of a command without its backslash.
    pub fn word(&self, index: usize) -> Option<&'a str> {
        (self.all.get(index)?.mark == Mark::Word).then(|| &self.str(index)[1..])
    }

    /// The next token that is neither blank nor a comment.
    pub fn after(&self, index: usize) -> Option<usize> {
        let rest = self.all.get(index + 1..)?;
        let skip = |token: &Token| token.mark.is_blank() || token.mark == Mark::Comment;
        rest.iter().position(|token| !skip(token)).map(|found| index + 1 + found)
    }

    pub fn before(&self, index: usize) -> Option<usize> {
        let skip = |token: &Token| token.mark.is_blank() || token.mark == Mark::Comment;
        self.all[..index].iter().rposition(|token| !skip(token))
    }

    /// The arguments behind a command: opening and closing token.
    pub fn groups(&self, word: usize) -> impl Iterator<Item = (usize, usize)> {
        let mut at = word;
        std::iter::from_fn(move || {
            let mut next = self.after(at)?;
            if at == word && self.str(next) == "*" {
                next = self.after(next)?;
            }
            let token = &self.all[next];
            if !matches!(token.mark, Mark::Open | Mark::Left) || token.mate == NONE {
                return None;
            }
            at = token.mate as usize;
            Some((next, at))
        })
    }

    /// The first `{...}` behind a command, without the braces.
    pub fn argument(&self, word: usize) -> Option<(usize, usize)> {
        self.groups(word).find(|&(open, _)| self.all[open].mark == Mark::Open)
    }

    pub fn between(&self, (open, close): (usize, usize)) -> &'a str {
        &self.text[self.all[open].end as usize..self.all[close].start as usize]
    }

    /// The environment that a `\begin` or `\end` names.
    pub fn environment(&self, word: usize) -> Option<&'a str> {
        matches!(self.word(word)?, "begin" | "end").then(|| self.argument(word))?.map(|group| self.between(group))
    }

    /// The command whose argument starts here.
    pub fn owner(&self, open: usize) -> &'a str {
        let mut at = open;
        for _ in 0..12 {
            let Some(before) = self.before(at) else {
                return "";
            };
            let token = &self.all[before];
            match token.mark {
                // A group at the start of the text belongs to nothing.
                Mark::Word if self.environment(before) == Some("document") => return "",
                Mark::Word => return self.word(before).unwrap_or_default(),
                Mark::Close | Mark::Right if token.mate != NONE => at = token.mate as usize,
                Mark::Text if self.str(before) == "*" || self.str(before).starts_with('<') => at = before,
                _ => return "",
            }
        }
        ""
    }

    /// Commands that only name another command.
    pub fn is_named(&self, index: usize) -> bool {
        let before = self.before(index).and_then(|before| {
            let token = &self.all[before];
            if token.mark == Mark::Open {
                // Alone in a group, as in `\titleformat{\section}`.
                if self.after(index) == Some(token.mate as usize) && !self.owner(before).is_empty() {
                    return None;
                }
                self.before(before)
            } else {
                Some(before)
            }
        });
        if before.is_none() {
            return true;
        }
        let words = [
            "let",
            "def",
            "gdef",
            "edef",
            "xdef",
            "ifx",
            "expandafter",
            "string",
            "meaning",
            "show",
            "newcommand",
            "renewcommand",
            "providecommand",
            "DeclareRobustCommand",
            "noexpand",
            "DeclareOldFontCommand",
        ];
        let let_before = |at: usize| {
            let before = self.before(at)?;
            let before = if self.str(before) == "=" { self.before(self.before(before)?)? } else { before };
            Some(self.word(before)? == "let")
        };
        before.and_then(|before| self.word(before)).is_some_and(|word| words.contains(&word))
            || before.and_then(let_before) == Some(true)
            || let_before(index) == Some(true)
    }

    /// Tokens between two that are in no inner group or environment.
    pub fn direct(&self, from: usize, to: usize) -> impl Iterator<Item = usize> + use<'_, 'a> {
        let mut at = from;
        std::iter::from_fn(move || {
            if at >= to {
                return None;
            }
            let found = at;
            let mate = self.all[at].mate;
            at = if mate != NONE && mate as usize > at { mate as usize + 1 } else { at + 1 };
            Some(found)
        })
    }

    /// The token at an offset, or the one that ends there.
    pub fn at(&self, offset: usize) -> Option<usize> {
        self.all.partition_point(|token| (token.start as usize) <= offset).checked_sub(1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Group,
    Option,
    Environment(u64),
    Dollar,
    Dollars,
    Round,
    Square,
}

/// The arguments that may still follow a command.
#[derive(Clone, Copy)]
enum Expect {
    Nothing,
    Known(&'static [Argument<'static>]),
    /// Whatever follows a command that is not in the tables.
    Unknown,
    /// `*` and `[2pt]`, right behind `\\\\`.
    Length,
}

struct Open {
    frame: Frame,
    flags: u8,
    token: u32,
    /// What follows after this argument.
    then: Expect,
}

struct Lexer<'a> {
    text: &'a [u8],
    out: Vec<Token>,
    open: Vec<Open>,
    flags: u8,
    expect: Expect,
    open_math: Vec<u32>,
    wrappers: &'a Wrappers,
    natures: &'a Natures,
}

/// `package` is for files that contain definitions rather than text.
pub fn tokens<'a>(text: &'a str, scan: &Scan, package: bool, wrappers: &Wrappers, natures: &Natures) -> Tokens<'a> {
    let bytes = text.as_bytes();
    let table = table();
    let document = scan.facts.iter().find(|fact| fact.kind == Kind::Begin && fact.hash == table.document);
    let class = scan.facts.iter().any(|fact| fact.kind == Kind::Class);
    let mut lexer = Lexer {
        text: bytes,
        out: Vec::with_capacity(bytes.len() / 4),
        open: Vec::new(),
        flags: match (package, class) {
            (true, _) => CODE,
            // Text starts with the document.
            (_, true) => 0,
            _ => PROSE,
        },
        expect: Expect::Nothing,
        open_math: Vec::new(),
        wrappers,
        natures,
    };
    let mut raw = scan.raw.iter().copied().peekable();
    let mut code = scan.code.iter().copied().peekable();
    let mut words = 0;
    let mut at = 0;
    while at < bytes.len() {
        while raw.next_if(|range| range.1 as usize <= at).is_some() {}
        while code.next_if(|range| range.1 as usize <= at).is_some() {}
        let extra = match code.peek() {
            Some(range) if range.0 as usize <= at => CODE,
            _ => 0,
        };
        let limit = match raw.peek() {
            Some(&(start, end)) if start as usize <= at => {
                lexer.push(at, end as usize, Mark::Raw, extra);
                lexer.expect = Expect::Nothing;
                at = end as usize;
                continue;
            }
            Some(&(start, _)) => start as usize,
            None => bytes.len(),
        };
        let start = at;
        at += 1;
        match bytes[start] {
            b' ' | b'\t' | b'\r' | b'\n' => {
                while at < limit && matches!(bytes[at], b' ' | b'\t' | b'\r' | b'\n') {
                    at += 1;
                }
                let blank = &bytes[start..at];
                let mut ends = blank.iter().filter(|&&byte| byte == b'\n').count();
                if ends == 0 {
                    ends = blank.iter().filter(|&&byte| byte == b'\r').count();
                }
                let mark = match ends {
                    0 => Mark::Space,
                    1 => Mark::Line,
                    _ => Mark::Break,
                };
                lexer.push(start, at, mark, extra);
                if mark == Mark::Break {
                    lexer.expect = Expect::Nothing;
                    lexer.end_formula();
                }
            }
            b'%' => {
                let line = memchr::memchr2(b'\n', b'\r', &bytes[start..limit]);
                at = line.map_or(limit, |found| start + found);
                lexer.push(start, at, Mark::Comment, extra);
            }
            b'\\' => {
                while scan.uses.at.get(words).is_some_and(|&next| (next as usize) < start) {
                    words += 1;
                }
                let mut end = start + 1;
                if scan.uses.at.get(words) == Some(&(start as u32)) && scan.uses.len[words] < 255 {
                    end += scan.uses.len[words] as usize;
                } else {
                    while end < limit && bytes[end].is_ascii_alphabetic() {
                        end += 1;
                    }
                }
                if end > start + 1 {
                    at = end;
                    at = lexer.command(start, at, extra);
                    if document.is_some_and(|fact| fact.from as usize == start) && !package {
                        lexer.flags |= PROSE;
                    }
                    continue;
                }
                // One character, however many bytes it has.
                let line = bytes[start + 1..limit].starts_with(b"\r\n");
                end = (start + 2 + usize::from(line)).min(limit);
                while end < limit && bytes[end] & 0xC0 == 0x80 {
                    end += 1;
                }
                at = end;
                let frame = match bytes.get(start + 1) {
                    Some(b'(') => Some((Frame::Round, true)),
                    Some(b')') => Some((Frame::Round, false)),
                    Some(b'[') => Some((Frame::Square, true)),
                    Some(b']') => Some((Frame::Square, false)),
                    _ => None,
                };
                match frame {
                    Some((frame, true)) => lexer.begin_formula(start, at, frame, extra),
                    Some((frame, false)) if lexer.top() == Some(frame) => {
                        lexer.pop(start, at, Mark::Math, extra);
                    }
                    _ => lexer.push(start, at, Mark::Symbol, extra),
                }
                lexer.expect = if &bytes[start..at] == b"\\\\" { Expect::Length } else { Expect::Nothing };
            }
            b'{' => {
                let (holds, then) = lexer.argument(false);
                let flags = lexer.inside(holds) | extra;
                lexer.enter(Frame::Group, start, at, Mark::Open, flags, then);
            }
            b'}' => match lexer.open.iter().rposition(|open| open.frame == Frame::Group) {
                Some(index) => {
                    while lexer.open.len() > index + 1 {
                        lexer.abandon();
                    }
                    lexer.pop(start, at, Mark::Close, extra);
                }
                None => lexer.push(start, at, Mark::Close, extra),
            },
            b'[' if lexer.takes_option(start) => {
                let (holds, then) = lexer.argument(true);
                let flags = lexer.inside(holds) | extra;
                lexer.enter(Frame::Option, start, at, Mark::Left, flags, then);
            }
            b'[' => {
                lexer.push(start, at, Mark::Left, extra);
                lexer.expect = Expect::Nothing;
            }
            b']' if lexer.top() == Some(Frame::Option) => {
                lexer.pop(start, at, Mark::Right, extra);
            }
            b']' => {
                lexer.push(start, at, Mark::Right, extra);
                lexer.expect = Expect::Nothing;
            }
            b'$' => {
                let double = at < limit && bytes[at] == b'$';
                match lexer.top() {
                    Some(Frame::Dollar) => lexer.pop(start, at, Mark::Math, extra),
                    Some(Frame::Dollars) if double => {
                        at += 1;
                        lexer.pop(start, at, Mark::Math, extra);
                    }
                    _ => {
                        at += usize::from(double);
                        let frame = if double { Frame::Dollars } else { Frame::Dollar };
                        lexer.begin_formula(start, at, frame, extra);
                    }
                }
                lexer.expect = Expect::Nothing;
            }
            b'#' => {
                while at < limit && (bytes[at] == b'#' || bytes[at].is_ascii_digit()) {
                    at += 1;
                    if bytes[at - 1].is_ascii_digit() {
                        break;
                    }
                }
                lexer.simple(start, at, Mark::Parameter, extra);
            }
            b'&' => lexer.simple(start, at, Mark::Tab, extra),
            b'^' | b'_' => lexer.simple(start, at, Mark::Script, extra),
            b'~' => lexer.simple(start, at, Mark::Tie, extra),
            b'*' if lexer.follows_word(start) || matches!(lexer.expect, Expect::Length) => {
                lexer.push(start, at, Mark::Text, extra | NAME);
            }
            // The slides on which a command of beamer works.
            b'<' if lexer.follows_word(start)
                && let Some(end) = bytes[start..limit]
                    .iter()
                    .take(32)
                    .position(|byte| !byte.is_ascii_alphanumeric() && !b"<+-,.@|:!* ".contains(byte))
                    .filter(|&end| bytes[start + end] == b'>') =>
            {
                at = start + end + 1;
                lexer.push(start, at, Mark::Text, extra | NAME);
            }
            _ => {
                while at < limit
                    && !matches!(
                        bytes[at],
                        b' ' | b'\t'
                            | b'\r'
                            | b'\n'
                            | b'%'
                            | b'\\'
                            | b'{'
                            | b'}'
                            | b'['
                            | b']'
                            | b'$'
                            | b'#'
                            | b'&'
                            | b'^'
                            | b'_'
                            | b'~'
                    )
                {
                    at += 1;
                }
                lexer.simple(start, at, Mark::Text, extra);
            }
        }
    }
    while !lexer.open.is_empty() {
        lexer.abandon();
    }
    Tokens { text, all: lexer.out, open_math: lexer.open_math }
}

impl Lexer<'_> {
    fn push(&mut self, start: usize, end: usize, mark: Mark, extra: u8) {
        self.out.push(Token { start: start as u32, end: end as u32, mate: NONE, mark, flags: self.flags | extra });
    }

    fn simple(&mut self, start: usize, end: usize, mark: Mark, extra: u8) {
        self.push(start, end, mark, extra);
        self.expect = Expect::Nothing;
    }

    fn top(&self) -> Option<Frame> {
        self.open.last().map(|open| open.frame)
    }

    fn follows_word(&self, start: usize) -> bool {
        self.out.last().is_some_and(|last| last.mark == Mark::Word && last.end as usize == start)
    }

    fn inside(&self, holds: Holds) -> u8 {
        let kept = self.flags & (CODE | KEEP);
        match holds {
            Holds::Prose => kept | PROSE,
            Holds::Same => self.flags,
            Holds::Math => kept | MATH,
            Holds::Code => kept | CODE,
            Holds::Name => kept | NAME,
        }
    }

    /// What the next argument contains, and what follows it.
    fn argument(&mut self, optional: bool) -> (Holds, Expect) {
        match self.expect {
            Expect::Nothing => (Holds::Same, Expect::Nothing),
            // Formulas stay formulas, but nobody knows about text.
            Expect::Unknown if self.flags & MATH != 0 && !optional => (Holds::Same, Expect::Unknown),
            Expect::Unknown if self.flags & CODE != 0 => (Holds::Code, Expect::Unknown),
            Expect::Unknown => (Holds::Name, Expect::Unknown),
            Expect::Length => (if optional { Holds::Name } else { Holds::Same }, Expect::Nothing),
            Expect::Known(all) => {
                let mut index = 0;
                while index < all.len() && all[index].optional != optional {
                    index += 1;
                }
                match all.get(index) {
                    Some(found) => {
                        let rest = &all[index + 1..];
                        let then = if rest.is_empty() { Expect::Nothing } else { Expect::Known(rest) };
                        (found.holds, then)
                    }
                    None => (Holds::Same, Expect::Nothing),
                }
            }
        }
    }

    fn takes_option(&self, start: usize) -> bool {
        match self.expect {
            Expect::Nothing => false,
            Expect::Unknown => {
                let follows = |last: &Token| {
                    last.end as usize == start && matches!(last.mark, Mark::Word | Mark::Close | Mark::Right)
                };
                self.out.last().is_some_and(follows) && self.has_right(start)
            }
            Expect::Length => self.out.last().is_some_and(|last| last.end as usize == start),
            Expect::Known(all) => {
                all.iter().take_while(|argument| argument.optional).any(|argument| argument.name != "*")
            }
        }
    }

    /// Whether a `[` has a `]` before what is around it ends. `$\one[a, b)$`
    /// is an interval.
    fn has_right(&self, start: usize) -> bool {
        let mut depth = 0usize;
        let mut at = start + 1;
        // Longer than any option, and short enough to look for each time.
        while at < start + 8000
            && let Some(&byte) = self.text.get(at)
        {
            match byte {
                b'\\' if depth == 0 && matches!(self.text.get(at + 1), Some(b')' | b']')) => return false,
                b'\\' => at += 1,
                b'%' => at += memchr::memchr(b'\n', &self.text[at..]).unwrap_or(self.text.len()),
                b'{' => depth += 1,
                b'}' if depth == 0 => return false,
                b'}' => depth -= 1,
                b']' if depth == 0 => return true,
                b'$' if depth == 0 && self.flags & MATH != 0 => return false,
                b'\n' => {
                    let mut rest = self.text[at + 1..].iter();
                    if rest.find(|byte| !matches!(byte, b' ' | b'\t' | b'\r')) == Some(&b'\n') {
                        return false;
                    }
                }
                _ => {}
            }
            at += 1;
        }
        false
    }

    fn enter(&mut self, frame: Frame, start: usize, end: usize, mark: Mark, flags: u8, then: Expect) {
        let token = self.out.len() as u32;
        self.push(start, end, mark, 0);
        self.open.push(Open { frame, flags: self.flags, token, then });
        self.flags = flags;
        self.expect = Expect::Nothing;
    }

    fn begin_formula(&mut self, start: usize, end: usize, frame: Frame, extra: u8) {
        let flags = self.inside(Holds::Math) | extra;
        self.enter(frame, start, end, Mark::Math, flags, Expect::Nothing);
    }

    /// Closes the innermost frame with the token `start..end`.
    fn pop(&mut self, start: usize, end: usize, mark: Mark, extra: u8) {
        let open = self.open.pop().expect("checked by the caller");
        let index = self.out.len() as u32;
        self.flags = open.flags;
        self.push(start, end, mark, extra);
        self.out[index as usize].mate = open.token;
        self.out[open.token as usize].mate = index;
        self.expect = open.then;
    }

    /// Drops a frame that something else ended.
    fn abandon(&mut self) {
        let open = self.open.pop().expect("checked by the caller");
        self.flags = open.flags;
        let quiet = self.flags & (CODE | NAME | KEEP) != 0;
        if !quiet && matches!(open.frame, Frame::Dollar | Frame::Dollars | Frame::Round | Frame::Square) {
            self.open_math.push(open.token);
        }
    }

    /// An empty line ends every formula between `$`.
    fn end_formula(&mut self) {
        while matches!(self.top(), Some(Frame::Dollar | Frame::Dollars | Frame::Round | Frame::Square)) {
            self.abandon();
        }
    }

    /// Handles a command and returns where to go on.
    fn command(&mut self, start: usize, end: usize, extra: u8) -> usize {
        let key = hash(&self.text[start + 1..end]);
        let name = match &self.text[start + 1..end] {
            b"begin" | b"end" => self.environment_name(end),
            b"obeylines" | b"obeyspaces" | b"catcode" => {
                self.push(start, end, Mark::Word, extra);
                self.flags |= KEEP;
                self.expect = Expect::Nothing;
                return end;
            }
            _ => None,
        };
        let Some((from, to, after)) = name else {
            let mut stands = self.wrappers.get(&key).into_iter().flatten();
            let stands = stands.find(|wrapper| wrapper.level == 0 && matches!(wrapper.kind, Kind::Begin | Kind::End));
            if let Some(wrapper) = stands {
                let environment = hash(wrapper.prefix.as_bytes());
                self.delimit(start, end, extra, environment, wrapper.kind == Kind::Begin);
                if wrapper.list
                    && let Some(label) = known().commands(hash(b"label")).next()
                {
                    self.expect = Expect::Known(&label.arguments);
                }
                return end;
            }
            self.push(start, end, Mark::Word, extra);
            self.expect = match known().commands(key).next() {
                Some(item) if item.arguments.is_empty() => Expect::Nothing,
                Some(item) => Expect::Known(&item.arguments),
                None => Expect::Unknown,
            };
            return end;
        };
        let environment = hash(&self.text[from..to]);
        let begin = self.text[start + 1] == b'b';
        // The name is outside of the environment, so its tokens come first.
        let (flags, expect) = self.delimit(start, end, extra, environment, begin);
        if from - 1 > end {
            self.push(end, from - 1, Mark::Space, extra);
        }
        let open = self.out.len();
        self.push(from - 1, from, Mark::Open, extra);
        if from < to {
            self.push(from, to, Mark::Text, extra | NAME);
        }
        let close = self.out.len();
        self.push(to, after, Mark::Close, extra);
        self.out[open].mate = close as u32;
        self.out[close].mate = open as u32;
        for token in &mut self.out[open..=close] {
            token.flags = token.flags & NAME | flags | extra;
        }
        self.expect = expect;
        after
    }

    /// Opens or closes an environment with the command `start..end`. Returns the
    /// flags outside of it and what follows its name.
    fn delimit(&mut self, start: usize, end: usize, extra: u8, environment: u64, begin: bool) -> (u8, Expect) {
        self.expect = Expect::Nothing;
        if !begin {
            let frame = Frame::Environment(environment);
            let index = self.open.iter().rposition(|open| open.frame == frame);
            if let Some(index) = index {
                while self.open.len() > index + 1 {
                    self.abandon();
                }
                self.pop(start, end, Mark::Word, extra);
            } else {
                self.push(start, end, Mark::Word, extra);
            }
            return (self.flags, Expect::Nothing);
        }
        let token = self.out.len() as u32;
        self.push(start, end, Mark::Word, extra);
        let outside = self.flags;
        let known = known();
        let nature = self.natures.get(&environment).copied();
        let flags = match nature.or_else(|| known.nature(environment)) {
            Some(Nature::Math | Nature::Align) => self.inside(Holds::Math),
            Some(Nature::Code | Nature::Raw) => self.inside(Holds::Code),
            None if self.keeps_lines(environment) => self.flags | KEEP,
            _ => self.flags,
        };
        self.open.push(Open {
            frame: Frame::Environment(environment),
            flags: self.flags,
            token,
            then: Expect::Nothing,
        });
        self.flags = flags;
        self.expect = match known.environments(environment).next() {
            Some(item) if item.arguments.is_empty() => Expect::Nothing,
            Some(item) => Expect::Known(&item.arguments),
            None if environment == table().document => Expect::Nothing,
            None => Expect::Unknown,
        };
        (outside, self.expect)
    }

    /// Whether the ends of lines are printed in an environment of the project.
    fn keeps_lines(&self, environment: u64) -> bool {
        let known = self.wrappers.get(&Space::Environment.key(environment));
        known.into_iter().flatten().any(|wrapper| wrapper.kind == Kind::EnvDef && wrapper.level == LINES)
    }

    /// `{name}` right behind `\begin`: the name and the offset after it.
    fn environment_name(&self, end: usize) -> Option<(usize, usize, usize)> {
        let mut open = end;
        while matches!(self.text.get(open), Some(b' ' | b'\t')) {
            open += 1;
        }
        if self.text.get(open) != Some(&b'{') {
            return None;
        }
        let length = self.text[open + 1..]
            .iter()
            .take(64)
            .position(|byte| matches!(byte, b'}' | b'{' | b'\\' | b'\n' | b'%' | b'#'))?;
        let close = open + 1 + length;
        (self.text[close] == b'}').then_some((open + 1, close, close + 1))
    }
}
