//! Comments that turn rules or the formatter off:
//! `% tex-ls skip rule: reason`, `% tex-ls off rule` to `% tex-ls on rule`, and
//! `% tex-ls skip-file rule`. Without a rule they are for everything, and there
//! can be several, with blanks or commas between them. With
//! `tex-ls-lint` or `tex-ls-format` they are for one of the two. A bibliography
//! has them in `@comment{..}`.
use crate::bib;
use crate::rules::{Diagnostic, Rule, is_fixed, named, report};
use crate::scan::{Kind, Scan};
use crate::text::is_escaped;
use memchr::memmem;

pub struct Silence {
    lint: Vec<Hidden>,
    format: Vec<(u32, u32)>,
    /// Comments without an effect.
    pub inert: Vec<Diagnostic>,
}

struct Hidden {
    start: u32,
    end: u32,
    /// The rules that one name stands for. Without any it is for all of them.
    rules: Vec<&'static Rule>,
    /// The comment.
    place: (u32, u32),
}

struct Order<'a> {
    start: u32,
    end: u32,
    what: &'a str,
    rules: Vec<&'a str>,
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
    let mut words = rest.split([' ', '\t', ',']).filter(|word| !word.is_empty());
    let what = words.next().unwrap_or_default();
    let rules: Vec<&str> = words.collect();
    let format = format && (rules.is_empty() || !lint);
    Some(Order {
        start: start as u32,
        end: end as u32,
        what,
        rules,
        lint,
        // Naming a rule is only about that rule.
        format,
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
                let escaped = is_escaped(text.as_bytes(), start);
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
            let mut rules = Vec::new();
            for name in found.rules.iter().filter(|_| found.lint) {
                match &named(name)[..] {
                    [] => wrong(format!("there is no rule `{name}`; a reason goes behind a colon")),
                    [first, ..] if is_fixed(first.id) => wrong(format!("`{name}` is always shown")),
                    all => rules.push(all.to_vec()),
                }
            }
            if found.lint && rules.is_empty() && !found.rules.is_empty() {
                continue;
            }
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
                            && (order.lint, order.format, &order.rules) == (found.lint, found.format, &found.rules)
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
            if found.lint && rules.is_empty() {
                rules.push(Vec::new());
            }
            let hidden = |rules| Hidden { start: range.0, end: range.1, rules, place };
            out.lint.extend(rules.into_iter().map(hidden));
            if found.format {
                out.format.push(range);
            }
        }
        Some(out)
    }

    pub fn hides(&self, found: &Diagnostic) -> bool {
        !is_fixed(found.code) && self.lint.iter().any(|hidden| hidden.has(found))
    }

    /// Comments for a rule that finds nothing there. `certain` says of which
    /// rules that is known.
    pub fn unused(&self, found: &[Diagnostic], certain: impl Fn(&Rule) -> bool) -> Vec<Diagnostic> {
        let idle = self.lint.iter().filter(|hidden| !found.iter().any(|found| hidden.has(found)));
        let idle = idle.filter(|hidden| !hidden.rules.is_empty() && hidden.rules.iter().all(|rule| certain(rule)));
        idle.map(|hidden| {
            let names: Vec<_> = hidden.rules.iter().map(|rule| format!("`{}`", rule.id)).collect();
            let finds = if names.len() == 1 { "finds" } else { "find" };
            report("inert-suppression", hidden.place, format!("{} {finds} nothing here", names.join(" and ")))
        })
        .collect()
    }

    /// Whether the formatter leaves a range alone.
    pub fn keeps(&self, start: u32, end: u32) -> bool {
        self.format.iter().any(|&(from, to)| from < end && start < to)
    }
}

impl Hidden {
    fn has(&self, found: &Diagnostic) -> bool {
        self.start <= found.start
            && found.start < self.end.max(self.start + 1)
            && (self.rules.is_empty() || self.rules.iter().any(|rule| rule.id == found.code))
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
