//! `.dtx` files, which hold a package and its documentation. Lines behind a `%`
//! are text, and what is between them is code. Both are scanned on their own,
//! with blanks where the other one is, so that every offset is one of the file.
use crate::rules::{Diagnostic, report};
use crate::scan::{Scan, Wrappers, scan, scan_short};

pub struct Halves {
    /// The documentation, and the document that prints it.
    pub text: String,
    pub code: String,
    /// Both, without margins and guards: what a line means where it is.
    pub whole: String,
    /// Lines of documentation that follow each other.
    pub blocks: Vec<(usize, usize)>,
}

/// One of them without its margin, as a text of its own.
pub struct Block {
    pub text: String,
    /// Where its lines start there, and where they start in the file.
    lines: Vec<(usize, usize)>,
}

impl Block {
    pub fn new(file: &str, (start, end): (usize, usize)) -> Self {
        let (mut text, mut lines, mut at) = (String::new(), Vec::new(), start);
        for line in file[start..end].split_inclusive('\n') {
            lines.push((text.len(), at + 1));
            // A `%` prints nothing here, and what is behind it is text. But it
            // is mostly the last one of its line, and it has to stay.
            text.push_str(&line[1..].replacen("^^A", "%^A", 1));
            at += line.len();
        }
        Self { text, lines }
    }

    /// The offset in the file.
    pub fn place(&self, offset: u32) -> u32 {
        let offset = offset as usize;
        let (here, there) = self.lines[self.lines.partition_point(|line| line.0 <= offset) - 1];
        // Behind the last line is no other margin.
        (there + offset - here) as u32
    }

    /// An edit of the block as one of the file.
    pub fn edit(&self, (start, end, new): (u32, u32, String)) -> (u32, u32, String) {
        let mut new = new.replace('\n', "\n%");
        if end as usize == self.text.len() && new.ends_with("\n%") {
            new.pop();
        }
        (self.place(start), self.place(end), new)
    }
}

/// `\end{macrocode}` behind a margin, and the blanks before it.
fn frame(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('%')?;
    let end = rest.trim_start_matches([' ', '\t']);
    let name = end.strip_prefix("\\end{macrocode")?;
    (name.starts_with('}') || name.starts_with("*}")).then(|| &rest[..rest.len() - end.len()])
}

/// The length of `%<...>` at the start of a line, which says for which files
/// the rest is.
fn guard(line: &str) -> Option<usize> {
    let rest = line.strip_prefix("%<")?;
    let end = rest.find(['>', '\n'])?;
    rest[end..].starts_with('>').then_some(end + 3)
}

pub fn halves(text: &str) -> Halves {
    let new = || String::with_capacity(text.len());
    let mut out = Halves { text: new(), code: new(), whole: new(), blocks: Vec::new() };
    let blank = |out: &mut String, part: &str| {
        out.extend(part.bytes().map(|byte| if matches!(byte, b'\n' | b'\r') { byte as char } else { ' ' }));
    };
    let mut is_code = false;
    // Inside of `%<*driver>`: the document.
    let mut is_driver = false;
    for line in text.split_inclusive('\n') {
        let ends = is_code && frame(line).is_some();
        let guard = guard(line);
        let is_text = ends || !is_code && guard.is_none() && line.starts_with('%') && !line.starts_with("%%");
        if is_text {
            let at = out.whole.len();
            match out.blocks.last_mut() {
                Some(last) if last.1 == at => last.1 = at + line.len(),
                _ => out.blocks.push((at, at + line.len())),
            }
        }
        // `%%` is a comment for both.
        let margin = guard.unwrap_or(usize::from(is_text));
        // In the text, `^^A` is what `%` is elsewhere, and `%` is nothing.
        let mut rest = line[margin..].to_owned();
        if is_text {
            let bytes = &line.as_bytes()[margin..];
            let escaped = |at: usize| bytes[..at].iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 1;
            for at in memchr::memchr_iter(b'%', bytes).filter(|&at| !escaped(at)) {
                rest.replace_range(at..=at, " ");
            }
            if let Some(at) = rest.find("^^A") {
                rest.replace_range(at..=at, "%");
            }
        }
        let (shown, hidden) = match is_text || is_driver && !is_code {
            true => (&mut out.text, &mut out.code),
            false => (&mut out.code, &mut out.text),
        };
        blank(hidden, line);
        for target in [shown, &mut out.whole] {
            blank(target, &line[..margin]);
            target.push_str(&rest);
        }
        if let Some(name) = guard.and_then(|end| line[..end].strip_prefix("%<*")) {
            is_driver |= name.contains("driver");
        }
        is_driver &= !line.starts_with("%</");
        is_code = !ends && (is_code || is_text && rest.trim_start().starts_with("\\begin{macrocode"));
    }
    out
}

pub fn scan_halves(text: &str, wrappers: &Wrappers) -> Scan {
    let halves = halves(text);
    // `ltxdoc` makes `|` such a character.
    let mut out = scan_short(&halves.text, false, Some(b'|'), wrappers);
    let code = scan(&halves.code, true, wrappers);
    out.facts.extend(code.facts);
    out.facts.sort_by_key(|fact| fact.start);
    let uses = [&out.uses, &code.uses].into_iter();
    let mut words: Vec<_> = uses
        .flat_map(|uses| (0..uses.at.len()).map(|index| (uses.at[index], uses.hash[index], uses.len[index])))
        .collect();
    words.sort_unstable();
    out.uses.at = words.iter().map(|word| word.0).collect();
    out.uses.hash = words.iter().map(|word| word.1).collect();
    out.uses.len = words.iter().map(|word| word.2).collect();
    out.open_labels |= code.open_labels;
    out.open_cites |= code.open_cites;
    out.open_terms |= code.open_terms;
    out.wrappers.extend(code.wrappers);
    out.affixes.extend(code.affixes);
    out.affixes.sort();
    out.made.extend(code.made);
    out
}

/// Lines that look like something to a reader and like nothing to `docstrip`.
pub fn check(text: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut at = 0;
    let mut is_code = false;
    for line in text.split_inclusive('\n') {
        let found = line.trim_start_matches([' ', '\t']);
        let start = (at + line.len() - found.len()) as u32;
        if start as usize > at
            && let Some(length) = guard(found)
        {
            let message = "a guard only counts at the very start of a line; here it is a comment";
            out.push(report("indented-docstrip-guard", (start, start + length as u32), message));
        }
        if is_code && let Some(blanks) = frame(line) {
            is_code = false;
            if blanks != "    " {
                let place = (at as u32 + 1, (at + 1 + blanks.len()) as u32);
                let message = "the code only ends at `%    \\end{macrocode}`, with exactly four spaces";
                let found =
                    report("invalid-macrocode-frame", (at as u32, at as u32 + 1 + blanks.len() as u32), message);
                out.push(found.edit("Use four spaces", vec![(place.0, place.1, "    ".to_owned())], true));
            }
        } else if line.strip_prefix('%').is_some_and(|rest| rest.trim_start().starts_with("\\begin{macrocode")) {
            is_code = true;
        }
        at += line.len();
    }
    out
}
