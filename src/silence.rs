//! Comments that turn rules or the formatter off:
//! `% tex-ls skip rule: reason`, `% tex-ls off rule` to `% tex-ls on rule`, and
//! `% tex-ls skip-file rule`. Without a rule they are for everything. With
//! `tex-ls-lint` or `tex-ls-format` they are for one of the two. A bibliography
//! has them in `@comment{..}`.
use crate::bib;
use crate::rules::{Diagnostic, find, report};
use crate::scan::{Kind, Scan};
use memchr::memmem;

pub struct Silence {
    /// Range and rule. Without a rule it is for all of them.
    lint: Vec<(u32, u32, Option<&'static str>)>,
    format: Vec<(u32, u32)>,
    /// Comments without an effect.
    pub inert: Vec<Diagnostic>,
}

struct Order<'a> {
    start: u32,
    end: u32,
    what: &'a str,
    rule: Option<&'a str>,
    lint: bool,
    format: bool,
}

fn order(text: &str, start: usize, end: usize) -> Option<Order<'_>> {
    let body = text.get(start..end)?.trim_start_matches(['%', ' ', '\t']).trim_end();
    let (head, rest) = body.split_once([' ', '\t'])?;
    let (lint, format) = match head {
        "tex-ls" => (true, true),
        "tex-ls-lint" => (true, false),
        "tex-ls-format" => (false, true),
        _ => return None,
    };
    let rest = rest.split(':').next().unwrap_or_default();
    let mut words = rest.split_whitespace();
    let what = words.next().unwrap_or_default();
    let rule = words.next();
    Some(Order {
        start: start as u32,
        end: end as u32,
        what,
        rule,
        lint,
        // Naming a rule is only about that rule.
        format: format && (rule.is_none() || !lint),
    })
}

impl Silence {
    /// `None` for the many files without such a comment.
    pub fn read(text: &str, scan: &Scan, is_bib: bool) -> Option<Self> {
        memmem::find(text.as_bytes(), b"tex-ls")?;
        let mut orders = Vec::new();
        if is_bib {
            for entry in bib::entries(text) {
                if text[entry.kind.0..entry.kind.1].eq_ignore_ascii_case("comment") {
                    orders.extend(order(text, entry.open, entry.close).map(|order| Order {
                        start: entry.from as u32,
                        end: entry.to as u32,
                        ..order
                    }));
                }
            }
        } else {
            for found in memmem::find_iter(text.as_bytes(), b"tex-ls") {
                let line = text[..found].rfind('\n').map_or(0, |at| at + 1);
                let Some(percent) = text[line..found].rfind('%') else {
                    continue;
                };
                let start = line + percent;
                let raw = scan.raw.iter().any(|&(from, to)| (from as usize) <= start && start < to as usize);
                let escaped = text[..start].ends_with('\\');
                if raw || escaped || !text[start..found].trim_start_matches('%').trim().is_empty() {
                    continue;
                }
                let end = text[found..].find(['\n', '\r']).map_or(text.len(), |at| found + at);
                orders.extend(order(text, start, end));
            }
        }
        let mut out = Self { lint: Vec::new(), format: Vec::new(), inert: Vec::new() };
        let whole = text.len() as u32;
        let mut used = vec![false; orders.len()];
        for index in 0..orders.len() {
            let found = &orders[index];
            let place = (found.start, found.end);
            let mut wrong = |message: String| out.inert.push(report("inert-suppression", place, message));
            let rule = match found.rule {
                Some(name) if found.lint => match find(name) {
                    Some(rule) => Some(rule.id),
                    None => {
                        wrong(format!("there is no rule `{name}`"));
                        continue;
                    }
                },
                _ => None,
            };
            if is_bib && found.format && !found.lint {
                wrong("bibliographies have no format comments".to_owned());
                continue;
            }
            let range = match found.what {
                "skip-file" => (0, whole),
                "skip" => match next(text, scan, found, is_bib) {
                    Some(range) => range,
                    None => {
                        wrong("nothing follows this comment".to_owned());
                        continue;
                    }
                },
                "off" => {
                    let same = |order: &Order| {
                        order.what == "on"
                            && (order.lint, order.format, order.rule) == (found.lint, found.format, found.rule)
                    };
                    match (index + 1..orders.len()).find(|&later| same(&orders[later]) && !used[later]) {
                        Some(on) => {
                            used[on] = true;
                            (found.end, orders[on].start)
                        }
                        None => {
                            wrong("`off` without `on` holds to the end of the file; use `skip-file`".to_owned());
                            (found.end, whole)
                        }
                    }
                }
                "on" if used[index] => continue,
                "on" => {
                    wrong("`on` without `off`".to_owned());
                    continue;
                }
                other => {
                    wrong(format!("`{other}` is not known; use `skip`, `off`, `on` or `skip-file`"));
                    continue;
                }
            };
            if found.lint {
                out.lint.push((range.0, range.1, rule));
            }
            if found.format {
                out.format.push(range);
            }
        }
        Some(out)
    }

    pub fn hides(&self, found: &Diagnostic) -> bool {
        found.code != "parse"
            && self.lint.iter().any(|&(start, end, rule)| {
                start <= found.start && found.start < end.max(start + 1) && rule.is_none_or(|rule| rule == found.code)
            })
    }

    /// Whether the formatter leaves a range alone.
    pub fn keeps(&self, start: u32, end: u32) -> bool {
        self.format.iter().any(|&(from, to)| from < end && start < to)
    }
}

/// What `skip` is for: the rest of its line if text is before it, and otherwise
/// the next line, or the whole environment or entry that starts there.
fn next(text: &str, scan: &Scan, order: &Order, is_bib: bool) -> Option<(u32, u32)> {
    let (start, end) = (order.start as usize, order.end as usize);
    if is_bib {
        let entry = scan.facts.iter().find(|fact| fact.kind == Kind::Entry && fact.from as usize >= end)?;
        return Some((entry.from, entry.to));
    }
    let line = text[..start].rfind('\n').map_or(0, |at| at + 1);
    if !text[line..start].trim().is_empty() {
        return Some((line as u32, start as u32));
    }
    let mut at = end;
    loop {
        at += text[at..].len() - text[at..].trim_start().len();
        if !text[at..].starts_with('%') {
            break;
        }
        at += text[at..].find('\n')?;
    }
    if at >= text.len() {
        return None;
    }
    let line = text[at..].find('\n').map_or(text.len(), |found| at + found);
    // Everything that starts in this line and ends later belongs to it.
    let mut open = 0usize;
    let mut last = line;
    for fact in scan.facts.iter().filter(|fact| fact.from as usize >= at && fact.level == 0) {
        match fact.kind {
            Kind::Begin if open > 0 || (fact.from as usize) < line => open += 1,
            Kind::End if open > 0 => {
                open -= 1;
                if open == 0 {
                    last = last.max(fact.to as usize);
                    break;
                }
            }
            _ => {}
        }
    }
    Some((at as u32, last as u32))
}
