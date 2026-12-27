//! Byte offsets to editor positions and back.
use memchr::{memchr_iter, memchr2_iter};
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16,
}

/// Start offset of every line. CR, LF and CRLF each end one line.
pub fn line_starts(text: &[u8]) -> Vec<u32> {
    let mut lines = Vec::with_capacity(text.len() / 48 + 1);
    lines.push(0);
    for at in memchr2_iter(b'\n', b'\r', text) {
        if text[at] == b'\n' || text.get(at + 1) != Some(&b'\n') {
            lines.push(at as u32 + 1);
        }
    }
    lines
}

/// Applies edits that are in ascending order and apart from each other.
pub fn apply(text: &str, edits: &[(u32, u32, String)]) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut done = 0;
    for (start, end, new) in edits {
        out.push_str(&text[done..*start as usize]);
        out.push_str(new);
        done = *end as usize;
    }
    out.push_str(&text[done..]);
    out
}

/// Edits as `diff -u` shows them.
pub fn diff(name: &str, old: &str, edits: &[(u32, u32, String)]) -> String {
    const AROUND: usize = 3;
    let lines: Vec<&str> = old.split_inclusive('\n').collect();
    // A lone carriage return ends no line for `diff`.
    let ends = memchr_iter(b'\n', old.as_bytes()).map(|at| at as u32 + 1);
    let starts: Vec<u32> = std::iter::once(0).chain(ends).collect();
    let line = |offset: u32| starts.partition_point(|&start| start <= offset) - 1;
    // Whole lines and what replaces them.
    let mut changes: Vec<(usize, usize, String)> = Vec::new();
    for part in edits.chunk_by(|a, b| line(a.1) >= line(b.0)) {
        let (mut first, mut end) = (line(part[0].0), (line(part[part.len() - 1].1) + 1).min(lines.len()));
        let from = starts[first];
        let text: String = lines[first..end].concat();
        let moved: Vec<_> = part.iter().map(|(start, end, new)| (start - from, end - from, new.clone())).collect();
        let text = apply(&text, &moved);
        let mut new: Vec<&str> = text.split_inclusive('\n').collect();
        while first < end && new.first() == Some(&lines[first]) {
            new.remove(0);
            first += 1;
        }
        while first < end && new.last() == Some(&lines[end - 1]) {
            new.pop();
            end -= 1;
        }
        changes.push((first, end, new.concat()));
    }
    let mut out = format!("--- {name}\n+++ {name}\n");
    let mut show = |sign: char, line: &str| {
        out.push(sign);
        out.push_str(line);
        if !line.ends_with('\n') {
            out.push_str("\n\\ No newline at end of file\n");
        }
    };
    let mut moved = 0isize;
    for hunk in changes.chunk_by(|a, b| a.1 + 2 * AROUND >= b.0) {
        let first = hunk[0].0.saturating_sub(AROUND);
        let end = (hunk[hunk.len() - 1].1 + AROUND).min(lines.len());
        let grown: isize = hunk.iter().map(|(a, b, new)| new.lines().count() as isize - (b - a) as isize).sum();
        let count = end - first;
        // A range without lines names the one before it.
        let place = |first: isize, count: isize| format!("{},{count}", first + isize::from(count > 0));
        let (was, is) = (place(first as isize, count as isize), place(first as isize + moved, count as isize + grown));
        show('@', &format!("@ -{was} +{is} @@\n"));
        moved += grown;
        let mut at = first;
        for (from, to, new) in hunk {
            lines[at..*from].iter().for_each(|line| show(' ', line));
            lines[*from..*to].iter().for_each(|line| show('-', line));
            new.split_inclusive('\n').for_each(|line| show('+', line));
            at = *to;
        }
        lines[at..end].iter().for_each(|line| show(' ', line));
    }
    out
}

/// The line of an offset. Questions come in source order, so the answer to the
/// last one is a good place to start.
fn line_of(lines: &[u32], offset: usize, near: &Cell<usize>) -> usize {
    let known = near.get();
    let line = match lines.get(known..) {
        Some([start, rest @ ..]) if *start as usize <= offset => {
            let close = rest.iter().take(8).position(|&start| start as usize > offset);
            match close {
                Some(ahead) => known + ahead,
                None => known + rest.partition_point(|&start| start as usize <= offset),
            }
        }
        _ => lines.partition_point(|&start| start as usize <= offset) - 1,
    };
    near.set(line);
    line
}

fn width(text: &str, encoding: Encoding) -> u32 {
    match encoding {
        Encoding::Utf16 if !text.is_ascii() => text.encode_utf16().count() as u32,
        _ => text.len() as u32,
    }
}

pub fn position(text: &str, lines: &[u32], offset: usize, encoding: Encoding) -> (u32, u32) {
    position_near(text, lines, offset, encoding, &Cell::new(0))
}

fn position_near(text: &str, lines: &[u32], offset: usize, encoding: Encoding, near: &Cell<usize>) -> (u32, u32) {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let line = line_of(lines, offset, near);
    (line as u32, width(&text[lines[line] as usize..offset], encoding))
}

/// Both ends of a range. Most are on one line, which saves a search.
pub fn range(
    text: &str,
    lines: &[u32],
    (start, end): (u32, u32),
    encoding: Encoding,
    near: &Cell<usize>,
) -> ((u32, u32), (u32, u32)) {
    let a = position_near(text, lines, start as usize, encoding, near);
    let same = start <= end && lines.get(a.0 as usize + 1).is_none_or(|&next| end < next);
    if same && let Some(between) = text.get(start as usize..end as usize) {
        return (a, (a.0, a.1 + width(between, encoding)));
    }
    let near = Cell::new(near.get());
    (a, position_near(text, lines, end as usize, encoding, &near))
}

/// Positions past the end of a line or file are clamped, as LSP requires.
pub fn offset(text: &str, lines: &[u32], line: u32, column: u32, encoding: Encoding) -> usize {
    let Some(&start) = lines.get(line as usize) else {
        return text.len();
    };
    let start = start as usize;
    let end = lines.get(line as usize + 1).map_or(text.len(), |&next| next as usize);
    let body = text[start..end].trim_end_matches(['\n', '\r']);
    let column = column as usize;
    if encoding == Encoding::Utf8 || body.is_ascii() {
        let mut at = column.min(body.len());
        while !body.is_char_boundary(at) {
            at -= 1;
        }
        return start + at;
    }
    let mut units = 0;
    for (at, character) in body.char_indices() {
        if units >= column {
            return start + at;
        }
        units += character.len_utf16();
    }
    start + body.len()
}

/// The contents of `{...}` at the start of a text, and what follows.
pub(crate) fn group(text: &str) -> Option<(&str, &str)> {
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

/// Whether the backslashes before a byte take its meaning: `\%` is a percent
/// sign, and behind `\\` a comment starts.
pub(crate) fn is_escaped(bytes: &[u8], at: usize) -> bool {
    bytes[..at].iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 1
}
