//! The first rows of a table, for somebody who looks at it from elsewhere.
use crate::words::{Known, arguments, group_end, words};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Cell {
    pub text: String,
    pub columns: usize,
    pub align: Align,
}

pub struct Rows {
    pub header: Vec<Vec<Cell>>,
    pub body: Vec<Vec<Cell>>,
    /// All rows below the header, and all columns.
    pub rows: usize,
    pub columns: usize,
}

const SHOWN_ROWS: usize = 6;
const SHOWN_COLUMNS: usize = 8;
const CELL: usize = 120;

/// Environments with rows, and how many groups are before the one with the columns.
const TABLES: &[(&str, usize)] = &[
    ("tabular", 0),
    ("tabular*", 1),
    ("tabularx", 1),
    ("tabulary", 1),
    ("longtable", 0),
    ("longtable*", 0),
    ("xltabular", 1),
    ("supertabular", 0),
    ("xtabular", 0),
    ("tabu", 0),
    ("longtabu", 0),
    ("tblr", 0),
    ("longtblr", 0),
];

pub fn is_table(name: &str) -> bool {
    TABLES.iter().any(|(table, _)| *table == name)
}

/// Lines and the like, which stand between rows: how many groups they have, and
/// whether they part the rows.
const BETWEEN: &[(&str, usize, bool)] = &[
    ("hline", 0, true),
    ("toprule", 0, true),
    ("midrule", 0, true),
    ("bottomrule", 0, true),
    ("firsthline", 0, true),
    ("lasthline", 0, true),
    ("hhline", 1, true),
    ("specialrule", 3, true),
    ("cmidrule", 1, false),
    ("cline", 1, false),
    ("addlinespace", 0, false),
    ("morecmidrules", 0, false),
    ("rowcolor", 1, false),
    ("arrayrulecolor", 1, false),
    ("noalign", 1, false),
    ("pagebreak", 0, false),
    ("nopagebreak", 0, false),
    ("newpage", 0, false),
    ("caption", 1, false),
    ("label", 1, false),
];

fn columns(spec: &str) -> Vec<Align> {
    let bytes = spec.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    // The next group, and where it ends.
    let group = |at: usize| match spec[at..].find('{') {
        Some(open) => {
            let end = group_end(spec, at + open, b'{', b'}');
            (&spec[at + open + 1..(end - 1).max(at + open + 1)], end)
        }
        None => ("", spec.len()),
    };
    while at < bytes.len() && out.len() < 200 {
        match bytes[at] {
            b'*' => {
                let (times, end) = group(at);
                let (inner, end) = group(end);
                let inner = columns(inner);
                for _ in 0..times.trim().parse().unwrap_or(0).min(100) {
                    out.extend(&inner);
                }
                at = end;
            }
            b'@' | b'!' | b'>' | b'<' => at = group(at).1,
            b'[' => at = group_end(spec, at, b'[', b']'),
            letter if letter.is_ascii_alphabetic() => {
                out.push(match letter {
                    b'c' | b'C' => Align::Center,
                    b'r' | b'R' | b'S' => Align::Right,
                    _ => Align::Left,
                });
                at += 1;
                if bytes.get(at) == Some(&b'[') {
                    at = group_end(spec, at, b'[', b']');
                }
                if bytes.get(at) == Some(&b'{') {
                    at = group(at).1;
                }
            }
            _ => at += 1,
        }
    }
    out
}

/// Cuts at the ends of rows, or else at `&`, where no group or environment is open.
fn cut(text: &str, rows: bool) -> Vec<&str> {
    let bytes = text.as_bytes();
    let (mut out, mut from, mut at, mut depth) = (Vec::new(), 0, 0, 0i32);
    while at < bytes.len() {
        match bytes[at] {
            b'{' => at = group_end(text, at, b'{', b'}') - 1,
            b'&' if !rows && depth == 0 => {
                out.push(&text[from..at]);
                from = at + 1;
            }
            b'\\' => {
                let rest = &text[at..];
                let ends = if rest.starts_with("\\\\") {
                    2
                } else if rest.starts_with("\\tabularnewline") {
                    15
                } else {
                    0
                };
                if rest.starts_with("\\begin{") {
                    depth += 1;
                } else if rest.starts_with("\\end{") {
                    depth -= 1;
                } else if ends > 0 && rows && depth == 0 {
                    out.push(&text[from..at]);
                    at += ends;
                    at += usize::from(bytes.get(at) == Some(&b'*'));
                    if bytes.get(at) == Some(&b'[') {
                        at = group_end(text, at, b'[', b']');
                    }
                    from = at;
                    continue;
                }
                at += 1;
            }
            _ => {}
        }
        at += 1;
    }
    out.push(text.get(from..).unwrap_or_default());
    out
}

struct Row<'a> {
    source: &'a str,
    /// A line is above it.
    ruled: bool,
}

/// The first table in a text without comments.
pub fn rows(text: &str, known: &dyn Known) -> Option<Rows> {
    let (at, name, before) = text.match_indices("\\begin{").find_map(|(at, _)| {
        let name = text[at + 7..].split('}').next()?;
        TABLES.iter().find(|(table, _)| *table == name).map(|(_, before)| (at, name, *before))
    })?;
    let (_, groups, start) = arguments(text, at + 8 + name.len(), before + 1);
    let end = text[start..].find(&format!("\\end{{{name}}}")).map_or(text.len(), |end| start + end);
    let spec = groups.last().copied().unwrap_or_default();
    // tabularray also names them: `colspec = {lcr}`.
    let named = spec.find("colspec").and_then(|at| spec[at..].find('{').map(|open| at + open));
    let aligned = columns(named.map_or(spec, |open| &spec[open + 1..group_end(spec, open, b'{', b'}') - 1]));

    let (mut all, mut first, mut head): (Vec<Row<'_>>, _, _) = (Vec::new(), None, None);
    for piece in cut(&text[start..end], true) {
        let (mut rest, mut ruled) = (piece.trim_start(), false);
        while let Some(command) = rest.strip_prefix('\\') {
            let length = command.bytes().take_while(u8::is_ascii_alphabetic).count();
            let name = &command[..length];
            if let Some(part) =
                ["endfirsthead", "endhead", "endfoot", "endlastfoot"].iter().position(|one| *one == name)
            {
                let part_of = std::mem::take(&mut all);
                match part {
                    0 => first = Some(part_of),
                    1 => head = Some(part_of),
                    _ => {}
                }
                ruled = false;
                rest = command[length..].trim_start();
                continue;
            }
            let Some((_, groups, line)) = BETWEEN.iter().find(|(one, ..)| *one == name) else { break };
            ruled |= line;
            // `\cmidrule(lr){1-2}`
            let round = command[length..].starts_with('(').then(|| command[length..].find(')')).flatten();
            let after = arguments(command, length + round.map_or(0, |end| end + 1), *groups).2;
            rest = command[after..].trim_start();
        }
        all.push(Row { source: rest.trim_end(), ruled });
    }
    let filled = |rows: &Vec<Row<'_>>| rows.iter().any(|row| !row.source.is_empty());
    let mut header = first.filter(filled).or(head).unwrap_or_default();
    if header.is_empty()
        && let Some(line) = all.iter().enumerate().position(|(index, row)| index > 0 && row.ruled)
        && line <= 3
        && all[line..].iter().any(|row| !row.source.is_empty())
    {
        let body = all.split_off(line);
        header = std::mem::replace(&mut all, body);
    }
    header.retain(|row| !row.source.is_empty());
    all.retain(|row| !row.source.is_empty());

    let mut widest = aligned.len();
    let mut cells = |row: &Row<'_>| {
        let (mut out, mut column) = (Vec::new(), 0);
        for piece in cut(row.source, false) {
            let wide = piece.trim_start().strip_prefix("\\multicolumn");
            let (_, groups, _) = wide.map_or_else(Default::default, |rest| arguments(rest, 0, 3));
            let count = groups.first().and_then(|count| count.trim().parse().ok()).unwrap_or(1).clamp(1, 100);
            let own = groups.get(1).and_then(|spec| columns(spec).first().copied());
            let align = own.or(aligned.get(column).copied()).unwrap_or(Align::Left);
            if column < SHOWN_COLUMNS {
                let text = words(groups.get(2).copied().unwrap_or(piece), CELL, known);
                out.push(Cell { text, columns: count.min(SHOWN_COLUMNS - column), align });
            }
            column += count;
        }
        widest = widest.max(column);
        out
    };
    let shown = Rows {
        header: header.iter().take(3).map(&mut cells).collect(),
        body: all.iter().take(SHOWN_ROWS).map(&mut cells).collect(),
        rows: all.len(),
        columns: 0,
    };
    (!shown.header.is_empty() || !shown.body.is_empty()).then_some(Rows { columns: widest, ..shown })
}
