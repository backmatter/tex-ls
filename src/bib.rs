//! One pass over a BibTeX file, and the parts of its entries on demand.
use crate::hash::hash;
use crate::scan::{Fact, Fault, Kind, Problem, Scan};
use crate::text::line_starts;
use memchr::{memchr, memmem};

type Range = (usize, usize);

/// The level of a key from the field `ids`, which biblatex has for old names.
pub const ALIAS: u8 = 1;

/// `@kind{...}` as it is in the file.
struct Item {
    from: usize,
    kind: Range,
    /// After the opening brace.
    open: usize,
    to: usize,
    closed: bool,
}

fn items(bytes: &[u8]) -> impl Iterator<Item = Item> {
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let from = at + memchr(b'@', bytes.get(at..)?)?;
            let kind = (from + 1, run(bytes, from + 1, |byte| byte.is_ascii_alphabetic()));
            let open = run(bytes, kind.1, |byte| byte.is_ascii_whitespace());
            at = from + 1;
            let close = match bytes.get(open) {
                Some(b'{') => b'}',
                Some(b'(') => b')',
                _ => continue,
            };
            if kind.0 == kind.1 {
                continue;
            }
            let (to, closed) = entry_end(bytes, open + 1, close);
            at = to;
            return Some(Item { from, kind, open: open + 1, to, closed });
        }
    })
}

fn key(bytes: &[u8], open: usize) -> Range {
    let start = run(bytes, open, |byte| byte.is_ascii_whitespace());
    let end = run(bytes, start, |byte| !byte.is_ascii_whitespace() && !matches!(byte, b',' | b'}' | b'=' | b'@'));
    (start, end)
}

fn is_entry(kind: &[u8]) -> bool {
    let special: [&[u8]; 3] = [b"comment", b"preamble", b"string"];
    !special.iter().any(|name| kind.eq_ignore_ascii_case(name))
}

pub fn scan(text: &str) -> Scan {
    let bytes = text.as_bytes();
    let mut out = Scan { lines: line_starts(bytes), ..Scan::default() };
    let ids = memmem::Finder::new(b"ids");
    for item in items(bytes) {
        if !is_entry(&bytes[item.kind.0..item.kind.1]) {
            continue;
        }
        let (start, end) = key(bytes, item.open);
        if start < end {
            out.facts.push(Fact {
                hash: hash(&bytes[start..end]),
                start: start as u32,
                end: end as u32,
                from: item.from as u32,
                to: item.to as u32,
                kind: Kind::Entry,
                level: 0,
            });
            if ids.find(&bytes[end..item.to]).is_some() {
                aliases(bytes, &item, end, &mut out.facts);
            }
        }
        if !item.closed {
            out.problems.push(Problem {
                fault: Fault::OpenEntry,
                start: item.from as u32,
                end: item.kind.1 as u32,
                other: None,
            });
        }
    }
    out
}

fn aliases(bytes: &[u8], item: &Item, key_end: usize, out: &mut Vec<Fact>) {
    pairs(&bytes[..item.to], key_end, |name, value| {
        if !bytes[name.0..name.1].eq_ignore_ascii_case(b"ids") {
            return true;
        }
        let plain = |byte: u8| !byte.is_ascii_whitespace() && !matches!(byte, b',' | b'{' | b'}' | b'"');
        let mut at = value.0;
        while at < value.1 {
            let end = run(&bytes[..value.1], at, plain);
            if at < end {
                out.push(Fact {
                    hash: hash(&bytes[at..end]),
                    start: at as u32,
                    end: end as u32,
                    from: item.from as u32,
                    to: item.to as u32,
                    kind: Kind::Entry,
                    level: ALIAS,
                });
            }
            at = end + 1;
        }
        false
    });
}

fn run(bytes: &[u8], mut at: usize, accept: impl Fn(u8) -> bool) -> usize {
    while bytes.get(at).is_some_and(|&byte| accept(byte)) {
        at += 1;
    }
    at
}

/// An entry that is never closed ends where the next one starts a line.
fn entry_end(bytes: &[u8], mut at: usize, close: u8) -> (usize, bool) {
    let mut depth = 0usize;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\\' => at += 1,
            b'{' => depth += 1,
            _ if byte == close && depth == 0 => return (at + 1, true),
            b'}' => depth = depth.saturating_sub(1),
            b'@' if at > 0 && bytes[at - 1] == b'\n' => {
                let word = run(bytes, at + 1, |byte| byte.is_ascii_alphabetic());
                if word > at + 1 && bytes.get(word) == Some(&b'{') {
                    return (at, false);
                }
            }
            _ => {}
        }
        at += 1;
    }
    (bytes.len(), false)
}

const BLANK: u8 = 1;
const NAME: u8 = 2;
/// Has no meaning inside a value.
const PLAIN: u8 = 4;

/// What a byte can be part of. Fields are read again for every answer, and one
/// look-up is faster than a comparison with each of the characters.
const CLASS: [u8; 256] = {
    let mut table = [0; 256];
    let mut at = 0;
    while at < 256 {
        let byte = at as u8;
        if byte.is_ascii_whitespace() {
            table[at] |= BLANK;
        }
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') {
            table[at] |= NAME;
        }
        if !matches!(byte, b'\\' | b'{' | b'}' | b'"' | b',') {
            table[at] |= PLAIN;
        }
        at += 1;
    }
    table
};

/// The end of the bytes of one class.
fn skip(bytes: &[u8], at: usize, class: u8) -> usize {
    let rest = bytes.get(at..).unwrap_or_default();
    let other = rest.iter().position(|&byte| CLASS[usize::from(byte)] & class == 0);
    at + other.unwrap_or(rest.len())
}

/// Hands over where names and values are, in source order, until `take` returns
/// `false`. Returns where it stopped, which is the closing brace of an entry
/// without mistakes.
fn pairs(bytes: &[u8], mut at: usize, mut take: impl FnMut(Range, Range) -> bool) -> usize {
    while at < bytes.len() {
        let mut start = skip(bytes, at, BLANK);
        while bytes.get(start) == Some(&b',') {
            start = skip(bytes, start + 1, BLANK);
        }
        let end = skip(bytes, start, NAME);
        let equals = skip(bytes, end, BLANK);
        if start == end || bytes.get(equals) != Some(&b'=') {
            return start;
        }
        let value = skip(bytes, equals + 1, BLANK);
        let (mut depth, mut quoted, mut stop) = (0usize, false, value);
        loop {
            stop = skip(bytes, stop, PLAIN);
            match bytes.get(stop) {
                Some(b'\\') => stop += 1,
                Some(b'{') => depth += 1,
                Some(b'}') if depth == 0 => break,
                Some(b'}') => depth -= 1,
                Some(b'"') if depth == 0 => quoted = !quoted,
                Some(b',') if depth == 0 && !quoted => break,
                Some(_) => {}
                None => break,
            }
            stop += 1;
        }
        let stop = stop.min(bytes.len());
        if !take((start, end), (value, stop)) {
            return stop;
        }
        at = stop;
    }
    at
}

/// A value without the delimiters around it.
pub fn bare(value: &str) -> &str {
    let value = value.trim_ascii();
    [('{', '}'), ('"', '"')]
        .iter()
        .find_map(|&(open, close)| value.strip_prefix(open)?.strip_suffix(close))
        .unwrap_or(value)
}

/// Hands over field names and their values without delimiters, in source
/// order, until `take` returns `false`.
pub fn fields<'a>(text: &'a str, entry: &Fact, mut take: impl FnMut(&'a str, &'a str) -> bool) {
    let bytes = &text.as_bytes()[..(entry.to as usize).min(text.len())];
    let start = match entry.level {
        ALIAS => bytes[entry.from as usize..]
            .iter()
            .position(|byte| matches!(byte, b'{' | b'('))
            .map_or(0, |open| key(bytes, entry.from as usize + open + 1).1),
        _ => entry.end as usize,
    };
    pairs(bytes, start, |name, value| match (text.get(name.0..name.1), text.get(value.0..value.1)) {
        (Some(name), Some(value)) => take(name, bare(value)),
        _ => true,
    });
}

pub struct Field {
    pub name: Range,
    /// With its delimiters, without blanks around it.
    pub value: Range,
}

/// An entry, or one of `@string`, `@preamble` and `@comment`.
pub struct Entry {
    pub from: usize,
    pub kind: Range,
    pub open: usize,
    pub key: Range,
    /// Those of `@string` are its names.
    pub fields: Vec<Field>,
    /// The closing brace.
    pub close: usize,
    pub to: usize,
    /// The whole inside was understood.
    pub complete: bool,
}

pub fn entries(text: &str) -> Vec<Entry> {
    let bytes = text.as_bytes();
    let read = |item: Item| {
        let kind = &bytes[item.kind.0..item.kind.1];
        let close = item.to - usize::from(item.closed);
        let (mut fields, mut end) = (Vec::new(), close);
        let mut name = (item.open, item.open);
        let string = kind.eq_ignore_ascii_case(b"string");
        if string || is_entry(kind) {
            if !string {
                name = key(bytes, item.open);
            }
            end = pairs(&bytes[..close], name.1, |name, value| {
                let blanks = bytes[value.0..value.1].trim_ascii_end().len();
                fields.push(Field { name, value: (value.0, value.0 + blanks) });
                true
            });
        }
        Entry {
            from: item.from,
            kind: item.kind,
            open: item.open,
            key: name,
            fields,
            close,
            to: item.to,
            complete: item.closed && end == close,
        }
    };
    items(bytes).map(read).collect()
}

/// Web addresses in the fields of entries, and where they are.
pub fn links(text: &str) -> Vec<((u32, u32), String)> {
    let mut out = Vec::new();
    for entry in entries(text) {
        for field in &entry.fields {
            let name = &text[field.name.0..field.name.1];
            let value = bare(&text[field.value.0..field.value.1]);
            let start = value.as_ptr() as usize - text.as_ptr() as usize;
            let address = match name.to_ascii_lowercase().as_str() {
                "url" | "howpublished" | "note" if !value.contains([' ', '{', '\\']) && value.starts_with("http") => {
                    value.to_owned()
                }
                "doi" if value.starts_with("http") => value.to_owned(),
                "doi" if value.starts_with("10.") => format!("https://doi.org/{}", value.replace('\\', "")),
                "eprint" if value.contains(['.', '/']) && !value.contains([' ', ':']) => {
                    format!("https://arxiv.org/abs/{value}")
                }
                _ => continue,
            };
            out.push(((start as u32, (start + value.len()) as u32), address));
        }
    }
    out
}
