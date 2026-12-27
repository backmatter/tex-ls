//! What TeX prints without an error and nobody wants to read: spaces and
//! punctuation in the wrong place, quotation marks the wrong way round,
//! brackets without a partner and scripts that end too early.
use crate::known::Nature;
use crate::rules::{Diagnostic, Page, report};
use crate::tokens::{CODE, KEEP, MATH, Mark, NAME, NONE, PROSE, Token, Tokens};

/// Commands with a way of their own to read scripts, as in chemistry.
const READERS: &[&str] = &["ce", "cee", "cf", "ch", "chemfig", "si", "SI", "qty", "unit", "num", "ang", "tag"];
/// Words that people use as scripts, and that are no products of letters.
const NAMES: &[&str] = &["max", "min", "eff", "tot", "ref", "opt", "avg", "out", "init", "total"];

struct Around<'a> {
    owner: &'a str,
    end: usize,
    /// In typewriter, where everything prints as it is.
    typed: bool,
}

/// A bracket of the paragraph that has no partner so far.
struct Bracket {
    token: usize,
    place: u32,
    sign: char,
}

struct Reader<'a> {
    page: &'a Page<'a>,
    t: &'a Tokens<'a>,
    out: Vec<Diagnostic>,
    around: Vec<Around<'a>>,
    brackets: Vec<Bracket>,
    /// The paragraph has something that can hide a bracket.
    hidden: bool,
    /// Where a `'` has opened something in this paragraph.
    quote: Option<(usize, u32)>,
}

pub fn check(page: &Page) -> Vec<Diagnostic> {
    let t = page.tokens;
    let mut reader =
        Reader { page, t, out: Vec::new(), around: Vec::new(), brackets: Vec::new(), hidden: false, quote: None };
    for index in 0..t.all.len() {
        reader.token(index);
    }
    reader.paragraph();
    reader.out
}

impl<'a> Reader<'a> {
    fn mark(&self, index: usize) -> Option<Mark> {
        Some(self.t.all.get(index)?.mark)
    }

    /// The text of a token, or nothing if it is no text.
    fn text(&self, index: usize) -> &'a str {
        if self.mark(index) == Some(Mark::Text) { self.t.str(index) } else { "" }
    }

    fn add(&mut self, code: &'static str, place: (u32, u32), message: &str, title: &str, edits: Vec<Edit>) {
        self.out.push(report(code, place, message).edit(title, edits, false));
    }

    fn token(&mut self, index: usize) {
        let t = self.t;
        let token = t.all[index];
        while self.around.last().is_some_and(|around| around.end <= index) {
            self.around.pop();
        }
        let prose = is_prose(&token) && !self.around.iter().any(|around| around.typed);
        match token.mark {
            Mark::Break => self.paragraph(),
            Mark::Open | Mark::Left if token.mate != NONE && token.mate as usize > index => {
                let owner = t.owner(index);
                let typed = matches!(owner, "texttt" | "url" | "path" | "code" | "href" | "nolinkurl");
                self.around.push(Around { owner, end: token.mate as usize, typed });
            }
            Mark::Word => self.word(index, prose),
            Mark::Math if token.mate != NONE && !token.is(CODE | KEEP | NAME) => {
                if token.mate as usize > index {
                    if matches!(t.str(index), "$" | "\\(") {
                        self.end_of_formula(index, token.mate as usize);
                    }
                } else if matches!(t.str(index), "\\]" | "$$") {
                    self.behind_display(index, token.start, index + 1);
                }
            }
            Mark::Raw => self.hidden = true,
            Mark::Text if prose => {
                self.brackets(index);
                self.punctuation(index);
                if !self.page.quotes {
                    self.quotes(index);
                }
            }
            Mark::Text if token.is(MATH) && !token.is(CODE | KEEP | NAME) => {
                self.brackets(index);
                self.script(index);
            }
            Mark::Tie if prose => self.tie(index),
            _ => {}
        }
    }

    // Scripts.

    /// `x^10`, where only the 1 is above the line.
    fn script(&mut self, index: usize) {
        let t = self.t;
        let special = |around: &Around| {
            let own = !around.owner.is_empty() && (self.page.own)(around.owner);
            own || READERS.contains(&around.owner)
        };
        if index == 0 || self.mark(index - 1) != Some(Mark::Script) || self.around.iter().any(special) {
            return;
        }
        // `\\log_23` is the logarithm of 3.
        if index > 1 && matches!(t.word(index - 2), Some("log" | "lg")) {
            return;
        }
        let text = t.str(index);
        let sign = usize::from(text.starts_with(['-', '+']));
        let digits = text[sign..].bytes().take_while(u8::is_ascii_digit).count();
        let word = text.bytes().take_while(u8::is_ascii_alphabetic).count();
        let length = if sign + digits > 1 && digits > 0 {
            sign + digits
        } else if NAMES.contains(&&text[..word]) {
            word
        } else {
            return;
        };
        let (script, part) = (t.str(index - 1), &text[..length]);
        let start = t.all[index].start;
        let message = format!("only `{}` is a script here; use `{script}{{{part}}}`", &text[..1]);
        let place = (start, start + length as u32);
        self.out.push(report("unbraced-script", place, message).replace(format!("{{{part}}}"), false));
    }

    // Punctuation and spaces.

    /// `$x,$`
    fn end_of_formula(&mut self, open: usize, close: usize) {
        let t = self.t;
        let last = close - 1;
        let Some(sign) = self.text(last).chars().next_back().filter(|sign| ",.;".contains(*sign)) else { return };
        let text = t.str(last);
        let follows = matches!(self.mark(close + 1), Some(Mark::Space | Mark::Line | Mark::Break));
        let alone = last == open + 1 && text.len() == 1;
        if !follows || alone || text.ends_with("..") || !is_prose(&self.outside(open)) {
            return;
        }
        let (at, end) = (t.all[last].end - 1, t.all[close].end);
        let message = format!("`{sign}` belongs to the sentence and not to the formula");
        let edits = vec![(at, at + 1, String::new()), (end, end, sign.to_string())];
        self.add("punctuation-in-formula", (at, at + 1), &message, "Move it out of the formula", edits);
    }

    /// The closest token in front of a formula, for what is around it.
    fn outside(&self, open: usize) -> Token {
        let before = open.checked_sub(1).map(|before| self.t.all[before]);
        before.unwrap_or(self.t.all[open])
    }

    /// Punctuation behind a formula on lines of its own starts the next line.
    fn behind_display(&mut self, last: usize, end: u32, mut next: usize) {
        let t = self.t;
        while matches!(self.mark(next), Some(Mark::Space | Mark::Line)) {
            next += 1;
        }
        let Some(sign) = self.text(next).chars().next().filter(|sign| ",.;:".contains(*sign)) else { return };
        let token = t.all[next];
        if !is_prose(&token) || self.text(next).starts_with("..") {
            return;
        }
        let place = (token.start, token.start + 1);
        let message = format!("`{sign}` behind a displayed formula starts the next line; it belongs into the formula");
        let inside = last.checked_sub(1).and_then(|before| {
            let blank = t.all[before].mark.is_blank();
            let before = if blank { before.checked_sub(1)? } else { before };
            (t.all[before].mark != Mark::Comment).then_some(if blank { t.all[before].end } else { end })
        });
        match inside {
            Some(at) => {
                let edits = vec![(at, at, sign.to_string()), (place.0, place.1, String::new())];
                self.add("punctuation-after-display", place, &message, "Move it into the formula", edits);
            }
            None => self.out.push(report("punctuation-after-display", place, message)),
        }
    }

    /// `word ,` and `( word )`
    fn punctuation(&mut self, index: usize) {
        let t = self.t;
        let text = t.str(index);
        let token = t.all[index];
        let space = |at: Option<usize>| {
            let found = t.all.get(at?)?;
            (found.mark == Mark::Space && is_prose(found)).then_some((found.start, found.end))
        };
        // The end of a line is a space as well.
        let line = index.checked_sub(1).map(|before| &t.all[before]);
        let line = line.filter(|line| line.mark == Mark::Line && is_prose(line) && text.starts_with([',', '.']));
        let before = space(index.checked_sub(1)).or(line.map(|line| (line.start, line.end)));
        let after_word = index > 1 && {
            let last = t.all[index - 2];
            match last.mark {
                Mark::Text => {
                    last.is(PROSE) && t.str(index - 2).ends_with(|last: char| last.is_alphanumeric() || last == ')')
                }
                Mark::Math => last.mate != NONE && (last.mate as usize) < index,
                Mark::Close => true,
                _ => false,
            }
        };
        if let Some(place) = before.filter(|_| after_word) {
            // French has a space before these, which `babel` makes narrow.
            let signs: &[char] = if self.page.wide { &[',', '.', ';', '!', '?'] } else { &[',', '.'] };
            let mut letters = text.chars();
            let sign = letters.next().filter(|sign| signs.contains(sign));
            // `.tex` is a name and `...` is no end of a sentence.
            let ends = letters.next().is_none_or(|next| ")'”".contains(next));
            // `and ? a` shows the sign itself.
            let shown = matches!(sign, Some('?' | '!')) && self.text(index + 2).starts_with(char::is_lowercase);
            if let Some(sign) = sign.filter(|_| ends && !shown && self.goes_on(index)) {
                let message = format!("the space before `{sign}` is printed");
                self.add(
                    "space-before-punctuation",
                    place,
                    &message,
                    "Remove the space",
                    vec![(place.0, place.1, String::new())],
                );
            } else if text.starts_with(')') && !text.starts_with("):") {
                self.bracket_space(place, ')');
            }
        }
        if text.ends_with('(')
            && (text.len() == 1 || text.ends_with("(("))
            && let Some(place) = space(Some(index + 1))
            && !matches!(self.mark(index + 2), Some(Mark::Comment) | None)
            && token.is(PROSE)
        {
            self.bracket_space(place, '(');
        }
    }

    fn bracket_space(&mut self, place: (u32, u32), sign: char) {
        let side = if sign == '(' { "behind" } else { "before" };
        let message = format!("the space {side} `{sign}` is printed");
        self.add(
            "space-before-punctuation",
            place,
            &message,
            "Remove the space",
            vec![(place.0, place.1, String::new())],
        );
    }

    /// Whether the text goes on or ends as usual behind a token.
    fn goes_on(&self, index: usize) -> bool {
        matches!(self.mark(index + 1), None | Some(Mark::Space | Mark::Line | Mark::Break | Mark::Close | Mark::Word))
    }

    /// `Figure ~3`
    fn tie(&mut self, index: usize) {
        let t = self.t;
        let word = |index: Option<usize>| {
            let text = index.map_or("", |index| self.text(index));
            text.ends_with(|last: char| last.is_alphanumeric() || ".,)".contains(last))
        };
        let next = self.mark(index + 1);
        let goes_on = matches!(next, Some(Mark::Text | Mark::Word | Mark::Math));
        let space = if index > 1
            && matches!(self.mark(index - 1), Some(Mark::Space))
            && word(index.checked_sub(2))
            && goes_on
        {
            index - 1
        } else if next == Some(Mark::Space)
            && word(index.checked_sub(1))
            && self.text(index + 2).starts_with(char::is_alphanumeric)
        {
            index + 1
        } else {
            return;
        };
        let place = (t.all[space].start, t.all[space].end);
        let edits = vec![(place.0, place.1, String::new())];
        self.add("space-beside-tie", place, "the space next to `~` is printed as well", "Remove the space", edits);
    }

    // Quotation marks.

    fn quotes(&mut self, index: usize) {
        let t = self.t;
        let text = t.str(index);
        if !text.contains(['\'', '`', '´']) {
            return;
        }
        let start = t.all[index].start;
        let before = index.checked_sub(1).and_then(|before| self.mark(before));
        let first = before.is_none_or(|mark| mark.is_blank() || matches!(mark, Mark::Open | Mark::Tie));
        let next = self.mark(index + 1);
        let last = next.is_none_or(|mark| mark.is_blank() || matches!(mark, Mark::Close | Mark::Tie));
        let core = text.trim_start_matches(['(', '[']);
        let lead = (text.len() - core.len()) as u32;
        let is_word = |rest: &str| rest.starts_with(char::is_alphabetic);
        if first && core.strip_prefix("''").is_some_and(is_word) {
            let found =
                report("quote-direction", (start + lead, start + lead + 2), "`''` ends a quotation; it starts with ``");
            self.out.push(found.replace("``", false));
        }
        let tail = text.trim_end_matches(['.', ',', ';', ':', ')', ']', '?', '!']);
        if last && tail.strip_suffix("``").is_some_and(|rest| rest.ends_with(char::is_alphabetic)) {
            let end = start + tail.len() as u32;
            let found = report("quote-direction", (end - 2, end), "`` starts a quotation; it ends with `''`");
            self.out.push(found.replace("''", false));
        }
        // `don´t`
        if let Some(at) = text.find('´') {
            let place = (start + at as u32, start + (at + '´'.len_utf8()) as u32);
            self.out.push(
                report("quote-direction", place, "`´` is an accent and no apostrophe; use `'`").replace("'", false),
            );
        }
        // `'word'`. Some words start with an apostrophe, but then none ends it.
        if self.page.wide && first && core.strip_prefix('\'').is_some_and(is_word) {
            self.quote = Some((index, start + lead));
        }
        if let Some((from, place)) = self.quote
            && last
            && tail.ends_with('\'')
            && !tail.ends_with("''")
            && (index == from && tail.len() > lead as usize + 2
                || index > from && index - from < 12 && !tail.ends_with("s'"))
        {
            self.quote = None;
            let message = "`'` ends a quotation; it starts with `` ` ``";
            self.out.push(report("quote-direction", (place, place + 1), message).replace("`", false));
        }
    }

    // Brackets.

    fn brackets(&mut self, index: usize) {
        let t = self.t;
        let start = t.all[index].start;
        for (at, sign) in t.str(index).char_indices() {
            match sign {
                '(' | '[' => self.brackets.push(Bracket { token: index, place: start + at as u32, sign }),
                ')' | ']' => {
                    let other = if sign == ')' { '(' } else { '[' };
                    match self.brackets.iter().rposition(|open| open.sign == other) {
                        Some(open) => drop(self.brackets.remove(open)),
                        None => self.brackets.push(Bracket { token: index, place: start + at as u32, sign }),
                    }
                }
                _ => {}
            }
        }
    }

    /// Reports the bracket without a partner at the end of a paragraph.
    fn paragraph(&mut self) {
        let brackets = std::mem::take(&mut self.brackets);
        self.quote = None;
        if std::mem::take(&mut self.hidden) {
            return;
        }
        // `a)` and `1)` are numbers, and `[0, 1)` is an interval.
        let is_number = |bracket: &Bracket| {
            let token = &self.t.all[bracket.token];
            let before = &self.t.str(bracket.token)[..(bracket.place - token.start) as usize];
            let short = before.len() <= 4 && before.chars().all(char::is_alphanumeric);
            bracket.sign == ')' && (short || before.ends_with([':', ';', '-']))
        };
        let [bracket] = &brackets[..] else { return };
        if bracket.sign == '[' || bracket.sign == ']' || is_number(bracket) || !is_prose(&self.t.all[bracket.token]) {
            return;
        }
        let what = if bracket.sign == '(' { "is not closed" } else { "closes nothing" };
        let message = format!("`{}` {what} in this paragraph", bracket.sign);
        self.out.push(report("unmatched-bracket", (bracket.place, bracket.place + 1), message));
    }

    // Commands.

    fn word(&mut self, index: usize, prose: bool) {
        let t = self.t;
        let name = t.word(index).unwrap_or_default();
        match name {
            "begin" | "end" => {
                self.environment(index, name);
                return;
            }
            "ttfamily" | "tt" => {
                if let Some(around) = self.around.last_mut() {
                    around.typed = true;
                }
                return;
            }
            "item" | "par" => self.paragraph(),
            _ => {}
        }
        if !(self.page.own)(name) {
            self.accent(index, name);
            return;
        }
        // It can print anything.
        self.hidden |= self.page.effects.has_bracket(name);
        let follows = self.text(index + 2).starts_with(char::is_alphanumeric) && t.all[index + 2].is(PROSE);
        if prose
            && follows
            && matches!(self.mark(index + 1), Some(Mark::Space | Mark::Line))
            && self.page.effects.prints(name)
        {
            let token = t.all[index];
            let message = format!("TeX drops the space behind `\\{name}`");
            let found = report("swallowed-space", (token.start, token.end), message);
            self.out.push(found.replace(format!("\\{name}{{}}"), false));
        }
    }

    /// `\\bar{i}`, where the dot stays below the bar.
    fn accent(&mut self, index: usize, name: &str) {
        const ACCENTS: &[&str] = &["bar", "hat", "tilde", "vec", "dot", "ddot", "acute", "grave", "breve", "check"];
        let t = self.t;
        let token = t.all[index];
        if !ACCENTS.contains(&name) || !token.is(MATH) || token.is(CODE | KEEP | NAME) {
            return;
        }
        let Some((open, close)) = t.argument(index) else { return };
        let new = match t.between((open, close)).trim() {
            "i" => "\\imath",
            "j" => "\\jmath",
            _ => return,
        };
        let place = (t.all[open].end, t.all[close].start);
        let message = format!("the dot stays below the accent; use `{new}`");
        self.out.push(report("dotted-letter", place, message).replace(new, false));
    }

    fn environment(&mut self, index: usize, word: &str) {
        let t = self.t;
        let Some(name) = t.environment(index) else { return };
        let nature = self.page.effects.environment(name);
        // Rows and pictures have their own rules.
        match nature {
            Some(Nature::Math | Nature::Align) => {}
            Some(Nature::Text | Nature::List) => return self.paragraph(),
            _ => {
                self.hidden = true;
                return self.paragraph();
            }
        }
        let display = matches!(
            name.trim_end_matches('*'),
            "equation" | "displaymath" | "align" | "gather" | "multline" | "flalign" | "alignat" | "eqnarray"
        );
        if word == "end"
            && display
            && let Some((_, close)) = t.argument(index)
        {
            self.behind_display(index, t.all[index].start, close + 1);
        }
    }
}

/// What replaces a part of the text.
type Edit = (u32, u32, String);

fn is_prose(token: &Token) -> bool {
    token.is(PROSE) && !token.is(CODE | KEEP | NAME | MATH)
}
