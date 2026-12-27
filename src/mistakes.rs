//! What stops TeX and can be seen without running it: characters and commands
//! that only work in formulas, lists without items, lines between rows.
//!
//! All of this depends on what TeX is doing at that place. So one pass keeps
//! track of it, and is quiet behind everything that could change it: commands
//! that nobody knows, and those of the project that begin something.
use crate::effects::Effect;
use crate::hash::hash;
use crate::known::{Nature, known};
use crate::rules::{Diagnostic, Page, read_columns, report};
use crate::tokens::{CODE, KEEP, MATH, Mark, NAME, NONE, PROSE, Tokens};

/// Commands that need braces to be a script, with the number of their arguments.
const BARE: &[(&str, usize)] = &[
    ("sqrt", 1),
    ("hat", 1),
    ("check", 1),
    ("breve", 1),
    ("acute", 1),
    ("grave", 1),
    ("tilde", 1),
    ("bar", 1),
    ("vec", 1),
    ("dot", 1),
    ("ddot", 1),
    ("mathring", 1),
    ("widehat", 1),
    ("widetilde", 1),
    ("overline", 1),
    ("underline", 1),
    ("overbrace", 1),
    ("underbrace", 1),
    ("overrightarrow", 1),
    ("overleftarrow", 1),
    ("mbox", 1),
    ("boldsymbol", 1),
    ("operatorname", 1),
    ("dfrac", 2),
    ("tfrac", 2),
    ("binom", 2),
    ("substack", 1),
    ("left", 0),
];
/// Names of functions, which need them as well.
const FUNCTIONS: &[&str] = &[
    "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "coth", "csc", "deg", "det", "dim", "exp", "gcd", "hom",
    "inf", "ker", "lg", "lim", "liminf", "limsup", "ln", "log", "max", "min", "Pr", "sec", "sin", "sinh", "sup", "tan",
    "tanh",
];
/// Commands that make one symbol of their arguments, with the number of them.
const ATOMS: &[(&str, usize)] = &[
    ("frac", 2),
    ("mathbf", 1),
    ("mathrm", 1),
    ("mathit", 1),
    ("mathsf", 1),
    ("mathtt", 1),
    ("mathcal", 1),
    ("text", 1),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Document,
    /// An environment with text.
    Text,
    List,
    Float,
    /// A table whose cells are text.
    Table,
    /// `$`, `\[` or an environment with a formula in one piece.
    Formula,
    /// A formula with columns.
    Columns,
    /// The argument of a command.
    Argument,
    /// Braces that belong to nothing.
    Group,
}

struct Level<'a> {
    sort: Sort,
    /// The command or the environment.
    name: &'a str,
    token: usize,
    end: usize,
    /// Nobody knows what TeX does in here.
    doubt: bool,
}

/// Formulas that stand on their own and cannot be in another one.
const DISPLAYS: &[&str] =
    &["equation", "displaymath", "align", "gather", "multline", "flalign", "alignat", "eqnarray", "math"];
/// Those of them in one piece, where `&` has no meaning.
const WHOLE: &[&str] = &["equation", "displaymath", "math"];
/// Environments for the inside of a formula.
const PARTS: &[&str] = &[
    "aligned",
    "alignedat",
    "gathered",
    "split",
    "cases",
    "dcases",
    "rcases",
    "matrix",
    "pmatrix",
    "bmatrix",
    "Bmatrix",
    "vmatrix",
    "Vmatrix",
    "smallmatrix",
    "array",
];
/// Lines between the rows of a table.
const PRIME: &str = "a prime and `^` follow the same symbol";
const PRIME_FIRST: &str = "put the prime first, as in `a'^b`";
const LINES: &[&str] = &["hline", "toprule", "midrule", "bottomrule", "cmidrule", "cline"];
/// Commands that have read their argument before `\verb` can change how.
const READERS: &[&str] = &[
    "textbf",
    "textit",
    "textsl",
    "textsc",
    "texttt",
    "textsf",
    "textrm",
    "emph",
    "underline",
    "footnote",
    "footnotetext",
    "caption",
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
    "chapter",
    "title",
    "mbox",
    "makebox",
    "fbox",
    "framebox",
    "parbox",
    "textcolor",
    "marginpar",
];
/// Commands behind which TeX has no line that `\\` could end.
const ENDERS: &[&str] = &[
    "par",
    "maketitle",
    "tableofcontents",
    "newpage",
    "clearpage",
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
    "chapter",
    "part",
];
/// Environments that end the line before them.
const STARTS: &[&str] = &[
    "center",
    "flushleft",
    "flushright",
    "quote",
    "quotation",
    "verse",
    "minipage",
    "figure",
    "figure*",
    "table",
    "table*",
    "titlepage",
    "abstract",
    "proof",
];

/// What replaces a part of the text.
type Edit = (u32, u32, String);

struct Reader<'a> {
    page: &'a Page<'a>,
    t: &'a Tokens<'a>,
    out: Vec<Diagnostic>,
    levels: Vec<Level<'a>>,
    /// Until the end of the paragraph nobody knows what TeX does.
    doubt: bool,
    /// Scripts before this token were looked at with an earlier one.
    done: usize,
    /// A chapter without a document of its own that is certainly running text.
    chapter: bool,
    underscore: bool,
    circumflex: bool,
}

pub fn check(page: &Page) -> Vec<Diagnostic> {
    let t = page.tokens;
    // After a brace or a formula that does not end, everything is in doubt.
    if !page.whole || !page.scan.problems.is_empty() || !t.open_math.is_empty() {
        return Vec::new();
    }
    use crate::scan::Kind;
    let has = |kind: Kind| page.scan.facts.iter().any(|fact| fact.kind == kind);
    let document = (0..t.all.len()).any(|index| t.environment(index) == Some("document"));
    let mut reader = Reader {
        page,
        t,
        out: Vec::new(),
        levels: Vec::new(),
        doubt: false,
        done: 0,
        chapter: !document && !has(Kind::Class) && has(Kind::Section),
        underscore: !page.catcodes && !(page.loads)("underscore"),
        circumflex: !page.catcodes && !t.text.contains("esperanto"),
    };
    reader.run();
    reader.out
}

impl<'a> Reader<'a> {
    fn add(&mut self, code: &'static str, token: usize, message: impl Into<String>) -> &mut Diagnostic {
        let token = &self.t.all[token];
        self.out.push(report(code, (token.start, token.end), message));
        self.out.last_mut().expect("just added")
    }

    fn fixed(&mut self, code: &'static str, token: usize, message: impl Into<String>, new: &str) {
        let found = self.add(code, token, message);
        *found = found.clone().help(format!("write `{new}` for the character itself")).replace(new, false);
    }

    fn mark(&self, index: usize) -> Option<Mark> {
        Some(self.t.all.get(index)?.mark)
    }

    fn certain(&self) -> bool {
        !self.doubt && !self.levels.iter().any(|level| level.doubt)
    }

    /// Whether TeX certainly sets running text at a token.
    fn is_text(&self, index: usize) -> bool {
        let token = &self.t.all[index];
        token.is(PROSE)
            && !token.is(CODE | KEEP | NAME | MATH)
            && self.certain()
            && (self.chapter
                || self
                    .levels
                    .iter()
                    .any(|level| level.sort == Sort::Document || level.sort == Sort::Argument && level.name == "title"))
    }

    /// Whether TeX certainly sets a formula at a token.
    fn is_formula(&self, index: usize) -> bool {
        let token = &self.t.all[index];
        token.is(MATH) && !token.is(CODE | KEEP | NAME) && self.certain()
    }

    /// The innermost level besides braces.
    fn top(&self) -> Option<&Level<'a>> {
        self.levels.iter().rfind(|level| level.sort != Sort::Group)
    }

    fn run(&mut self) {
        let t = self.t;
        for index in 0..t.all.len() {
            while self.levels.last().is_some_and(|level| level.end <= index) {
                self.levels.pop();
            }
            let token = t.all[index];
            let opens = token.mate != NONE && token.mate as usize > index;
            match token.mark {
                Mark::Break if !token.is(MATH) => self.doubt = false,
                Mark::Open | Mark::Left if opens => self.group(index),
                Mark::Math if opens => {
                    self.nested(index);
                    self.enter(Sort::Formula, "", index, false);
                }
                Mark::Word if opens => self.begin(index),
                Mark::Word => self.word(index),
                Mark::Symbol if t.str(index) == "\\\\" => self.line_end(index),
                Mark::Script => self.script(index),
                Mark::Tab => self.tab(index),
                Mark::Parameter if self.is_text(index) || self.is_formula(index) => {
                    let message = "`#` only works in the definition of a command";
                    let start = token.start;
                    let found = report("misplaced-parameter", (start, start + 1), message);
                    self.out.push(found.help("write `\\#` for the character itself").replace("\\#", false));
                }
                _ => {}
            }
        }
    }

    fn enter(&mut self, sort: Sort, name: &'a str, token: usize, doubt: bool) {
        self.levels.push(Level { sort, name, token, end: self.t.all[token].mate as usize, doubt });
    }

    /// A known command that has its usual meaning.
    fn is_usual(&self, name: &str) -> bool {
        let mut items = known().commands(hash(name.as_bytes()));
        !(self.page.own)(name) && items.any(|item| (self.page.loads)(item.package))
    }

    fn group(&mut self, index: usize) {
        let owner = self.t.owner(index);
        match owner {
            "" => self.enter(Sort::Group, "", index, false),
            "begin" | "end" => self.enter(Sort::Argument, "", index, false),
            // Its text is a formula in an `array`.
            "multicolumn" if self.levels.iter().any(|level| level.sort == Sort::Columns) => {
                self.enter(Sort::Argument, owner, index, true);
            }
            _ => {
                let doubt = (self.page.own)(owner) || self.page.effects.command(owner) != Effect::None;
                self.enter(Sort::Argument, owner, index, doubt);
            }
        }
    }

    fn begin(&mut self, index: usize) {
        let t = self.t;
        let Some(name) = t.environment(index) else {
            // A command that stands for `\begin{x}`.
            let doubt = !t.all.get(index + 1).is_some_and(|next| next.is(MATH));
            return self.enter(Sort::Columns, "", index, doubt);
        };
        if name == "document" {
            self.doubt = false;
            return self.enter(Sort::Document, name, index, false);
        }
        if name == "frame" {
            self.frame(index);
        }
        let base = name.trim_end_matches('*');
        if DISPLAYS.contains(&base) || PARTS.contains(&base) {
            self.misplaced(index, name, base);
        }
        let Some(nature) = self.page.effects.environment(name) else {
            return self.enter(Sort::Text, name, index, true);
        };
        let sort = match nature {
            Nature::Text => Sort::Text,
            Nature::List => Sort::List,
            Nature::Float => Sort::Float,
            Nature::Table => Sort::Table,
            Nature::Math if WHOLE.contains(&base) => Sort::Formula,
            Nature::Math | Nature::Align => Sort::Columns,
            Nature::Code | Nature::Raw => {
                if matches!(base, "verbatim" | "Verbatim" | "lstlisting" | "minted") {
                    self.verbatim(index, name);
                }
                return self.enter(Sort::Text, name, index, true);
            }
        };
        let doubt = match sort {
            Sort::Table => !self.table(index, name),
            Sort::Columns => {
                self.rows(index, name);
                false
            }
            Sort::List if matches!(name, "itemize" | "enumerate" | "description") => {
                self.list(index, name);
                false
            }
            _ => false,
        };
        self.enter(sort, name, index, doubt);
    }

    /// The last token of `\begin{x}` with its arguments.
    fn head(&self, begin: usize, name: &str) -> usize {
        let needed = known().environments(hash(name.as_bytes())).next();
        let needed = needed.map_or(0, |item| item.arguments.iter().filter(|argument| !argument.optional).count());
        let mut left = needed + 1;
        let mut last = begin;
        for (open, close) in self.t.groups(begin) {
            if self.mark(open) == Some(Mark::Open) {
                if left == 0 {
                    break;
                }
                left -= 1;
            }
            last = close;
        }
        last
    }

    /// The command that takes the group which a token closes as an argument.
    fn taker(&self, close: usize) -> Option<usize> {
        let t = self.t;
        let mut word = t.all[close].mate as usize;
        while !matches!(self.mark(word)?, Mark::Word) {
            word = word.checked_sub(1)?;
            if matches!(self.mark(word)?, Mark::Close | Mark::Right) {
                word = t.all[word].mate as usize;
            }
        }
        let name = t.word(word)?;
        let last = match t.environment(word) {
            Some(name) if t.word(word) == Some("begin") => self.head(word, name),
            Some(_) => t.argument(word)?.1,
            None => {
                let item = known().commands(hash(name.as_bytes())).next()?;
                let braces = item.arguments.iter().any(|argument| !argument.optional);
                if braces { t.argument(word)?.1 } else { t.groups(word).next()?.1 }
            }
        };
        let is_brace = self.mark(close) == Some(Mark::Close);
        (close <= last && !(is_brace && name == "item")).then_some(word)
    }

    // Formulas.

    /// `$` and its relatives inside of a formula.
    fn nested(&mut self, index: usize) {
        if !self.is_formula(index) {
            return;
        }
        let around = self.levels.iter().rfind(|level| matches!(level.sort, Sort::Formula | Sort::Columns));
        let Some(around) = around else { return };
        let what = if around.name.is_empty() { "a formula".to_owned() } else { format!("`{}`", around.name) };
        let shown = self.t.str(index);
        self.add("math-mode-mismatch", index, format!("`{shown}` stands in {what}, which is a formula already")).help =
            format!("remove it, or end {what} before it");
    }

    /// `align` inside of a formula, or `aligned` outside of one.
    fn misplaced(&mut self, index: usize, name: &str, base: &str) {
        if (self.page.own)(name) {
            return;
        }
        let Some((open, close)) = self.t.argument(index) else { return };
        let place = (self.t.all[open].end, self.t.all[close].start);
        if PARTS.contains(&base) {
            if self.is_text(index) && self.page.effects.environment(name).is_some() {
                let found = report("math-outside-math-mode", place, format!("`{name}` only works in a formula"));
                self.out.push(found.help("put it between `\\[` and `\\]`"));
            }
        } else if self.is_formula(index)
            // `gather` can have an `align` in it.
            && let Some(around) = self.top()
            && around.sort == Sort::Formula
        {
            let what = if around.name.is_empty() { "a formula".to_owned() } else { format!("`{}`", around.name) };
            let message = format!("`{name}` is a formula of its own and cannot stand in {what}");
            let mut found = report("math-mode-mismatch", place, message);
            if matches!(base, "align" | "gather" | "alignat") {
                found.help = format!("use `{base}ed` in a formula");
            }
            self.out.push(found);
        }
    }

    /// The token and the offset where the scripts of a formula end that starts
    /// at a token. `None` if only TeX can tell.
    fn piece(&self, start: usize) -> Option<(usize, u32)> {
        let t = self.t;
        let (mut last, mut end) = (start, t.all[start].end);
        while self.mark(last + 1) == Some(Mark::Script) {
            let next = last + 2;
            match self.mark(next)? {
                Mark::Open if t.all[next].mate != NONE => last = t.all[next].mate as usize,
                Mark::Text => {
                    let text = t.str(next);
                    let first = text.chars().next()?.len_utf8();
                    let rest = &text[first..];
                    if rest.starts_with(char::is_alphanumeric) {
                        return None;
                    }
                    if !rest.is_empty() {
                        return Some((next, t.all[next].start + first as u32));
                    }
                    last = next;
                }
                Mark::Word if known().commands(hash(t.word(next)?.as_bytes())).any(|item| item.symbol) => last = next,
                _ => return None,
            }
            end = t.all[last].end;
        }
        Some((last, end))
    }

    fn script(&mut self, index: usize) {
        let t = self.t;
        if self.is_formula(index) {
            return self.scripts(index);
        }
        let sign = t.str(index);
        if index < self.done || !self.is_text(index) || !(if sign == "_" { self.underscore } else { self.circumflex }) {
            return;
        }
        // The number of a character, as in `\char`_`.
        let start = t.all[index].start as usize;
        if t.text[..start].ends_with('`') {
            return;
        }
        let message = format!("`{sign}` only works in a formula");
        // `a_1` was meant as a formula, and `my_file` was not.
        let before =
            index.checked_sub(1).filter(|&before| self.mark(before) == Some(Mark::Text)).map(|index| t.str(index));
        let word = before.map_or("", |text| &text[text.trim_end_matches(char::is_alphanumeric).len()..]);
        if word.chars().count() == 1
            && word.starts_with(char::is_alphabetic)
            && !self.is_taken(index - 1)
            && let Some((last, end)) = self.piece(index - 1)
        {
            let from = start - word.len();
            let new = format!("${}$", &t.text[from..end as usize]);
            let found = report("math-outside-math-mode", (from as u32, end), message);
            self.out.push(found.help(format!("write `{new}`")).replace(new, false));
            self.done = last + 1;
        } else if sign == "_" {
            self.fixed("math-outside-math-mode", index, message, "\\_");
        } else {
            self.add("math-outside-math-mode", index, message).help =
                "put the formula between `$` and `$`, or write `\\^{}` for the character itself".to_owned();
        }
    }

    /// Whether a command in front of a text takes its first letter, as in `\'a`.
    fn is_taken(&self, index: usize) -> bool {
        let t = self.t;
        let mut before = index;
        while before > 0 {
            before -= 1;
            return match t.all[before].mark {
                Mark::Space | Mark::Line => continue,
                Mark::Symbol => t.str(before).ends_with(['\'', '`', '^', '"', '~', '=', '.']),
                Mark::Word => {
                    let mut items = known().commands(hash(t.word(before).unwrap_or_default().as_bytes()));
                    items.any(|item| !item.symbol && !item.arguments.is_empty())
                }
                _ => false,
            };
        }
        false
    }

    /// `a^b^c`, starting at the first script.
    fn scripts(&mut self, index: usize) {
        if index < self.done {
            return;
        }
        let t = self.t;
        let (mut above, mut below) = (false, false);
        // `a'` is short for `a^{\prime}`, and goes together with a `^` behind it.
        let primed = index > 0 && self.mark(index - 1) == Some(Mark::Text) && t.str(index - 1).ends_with('\'');
        if primed && t.str(index) == "_" {
            above = true;
        }
        let mut at = Some(index);
        while let Some(index) = at {
            let token = t.all[index];
            let twice = match token.mark {
                Mark::Script if t.str(index) == "^" => std::mem::replace(&mut above, true),
                Mark::Script => std::mem::replace(&mut below, true),
                Mark::Text if t.str(index).starts_with('\'') => {
                    if above {
                        let place = (token.start, token.start + 1);
                        self.out.push(report("double-script", place, PRIME).help(PRIME_FIRST));
                    }
                    self.done = index + 1;
                    return;
                }
                Mark::Word if matches!(t.word(index), Some("limits" | "nolimits")) => {
                    at = t.after(index);
                    continue;
                }
                _ => return,
            };
            if twice {
                let sign = t.str(index);
                let kind = if sign == "^" { "superscripts" } else { "subscripts" };
                self.add("double-script", index, format!("two {kind} follow the same symbol")).help =
                    format!("use braces to say what belongs together: `x{sign}{{a{sign}b}}` or `{{x{sign}a}}{sign}b`");
                self.done = index + 1;
                return;
            }
            self.done = index + 1;
            let Some(next) = t.after(index) else { return };
            at = match t.all[next].mark {
                Mark::Open if t.all[next].mate != NONE => t.after(t.all[next].mate as usize),
                Mark::Text => {
                    let text = t.str(next);
                    let first = text.chars().next().map_or(0, char::len_utf8);
                    if text[first..].starts_with('\'') && above {
                        let place = t.all[next].start + first as u32;
                        self.out.push(report("double-script", (place, place + 1), PRIME).help(PRIME_FIRST));
                        return;
                    }
                    if text.len() > first {
                        return;
                    }
                    t.after(next)
                }
                Mark::Word => {
                    let name = t.word(next).unwrap_or_default();
                    let mut items = known().commands(hash(name.as_bytes()));
                    if (self.page.own)(name) {
                        return;
                    }
                    if self.needs_braces(index, next, name) {
                        self.done = next + 1;
                        return;
                    }
                    match ATOMS.iter().find(|(atom, _)| *atom == name) {
                        Some((_, count)) => self.behind_arguments(next, *count),
                        None if items.any(|item| item.symbol) => t.after(next),
                        None => return,
                    }
                }
                _ => return,
            };
        }
    }

    /// Reports a command that cannot be a script without braces.
    fn needs_braces(&mut self, script: usize, command: usize, name: &str) -> bool {
        let t = self.t;
        let items = || known().commands(hash(name.as_bytes()));
        if !items().any(|item| item.package.is_empty() || (self.page.loads)(item.package)) {
            return false;
        }
        let is_function = FUNCTIONS.contains(&name) && !(self.page.loads)("breqn");
        let count = BARE.iter().find(|(bare, _)| *bare == name).map(|(_, count)| *count);
        let Some(count) = count.or(is_function.then_some(0)) else { return false };
        // These are primitives there.
        if count == 2 && (self.page.loads)("unicode-math") {
            return false;
        }
        let start = t.all[command].start;
        let end = if name == "left" { None } else { self.end_of_arguments(command, count) };
        let part = |end: u32| &t.text[start as usize..end as usize];
        let sign = t.str(script);
        let shown = part(end.unwrap_or(t.all[command].end));
        let message =
            format!("the script behind `{sign}` starts with `{}` and has no braces", part(t.all[command].end));
        let found = report("missing-left-brace", (start, end.unwrap_or(t.all[command].end)), message);
        self.out.push(match end {
            // Whether `e^\sin x` ends behind the `x`, only the author knows.
            Some(_) => found.help(format!("write `{sign}{{{shown}}}`")).replace(format!("{{{shown}}}"), !is_function),
            None => found.help(format!("put all of it between `{sign}{{` and `}}`")),
        });
        true
    }

    /// Where the arguments of a command end, if all are in braces or one letter.
    fn end_of_arguments(&self, command: usize, count: usize) -> Option<u32> {
        let t = self.t;
        let (mut at, mut end) = (command, t.all[command].end);
        for left in (1..=count).rev() {
            at = t.after(at)?;
            // `\sqrt[3]{x}`
            if t.all[at].mark == Mark::Left && t.all[at].mate != NONE {
                at = t.after(t.all[at].mate as usize)?;
            }
            let token = t.all[at];
            match token.mark {
                Mark::Open if token.mate != NONE => at = token.mate as usize,
                // `\bar xy` and `\dfrac12x` take what they need.
                Mark::Text => {
                    let mut letters = t.str(at).char_indices().take(left);
                    let taken = letters.by_ref().filter(|(_, letter)| letter.is_alphanumeric()).count();
                    let size = t.str(at).char_indices().nth(left).map_or(t.str(at).len(), |(size, _)| size);
                    return (taken == left).then_some(token.start + size as u32);
                }
                Mark::Word if known().commands(hash(t.word(at)?.as_bytes())).any(|item| item.symbol) => {}
                _ => return None,
            }
            end = t.all[at].end;
        }
        Some(end)
    }

    /// What follows a command and its arguments in braces or of one letter.
    fn behind_arguments(&self, command: usize, mut count: usize) -> Option<usize> {
        let t = self.t;
        let mut next = t.after(command)?;
        while count > 0 {
            let token = t.all[next];
            count = match token.mark {
                Mark::Open if token.mate != NONE => {
                    next = token.mate as usize;
                    count - 1
                }
                // `\frac12`
                Mark::Text => count.checked_sub(t.str(next).chars().count())?,
                _ => return None,
            };
            next = t.after(next)?;
        }
        Some(next)
    }

    /// Whether an `&` is directly in the braces of `\substack`.
    fn is_in_stack(&self, index: usize) -> bool {
        let t = self.t;
        let mut at = index;
        while let Some(before) = at.checked_sub(1) {
            let token = t.all[before];
            at = match token.mark {
                Mark::Close if token.mate != NONE => token.mate as usize,
                Mark::Open => {
                    let command = before.checked_sub(1).and_then(|command| t.word(command));
                    return command == Some("substack") && !(self.page.own)("substack") && (self.page.loads)("amsmath");
                }
                // Each is asked for itself, so this never goes far.
                Mark::Tab | Mark::Close => return false,
                _ => before,
            };
        }
        false
    }

    fn tab(&mut self, index: usize) {
        if self.is_in_stack(index) {
            self.add("too-many-columns", index, "`\\substack` has a single column").help =
                "use `subarray` or a matrix for more".to_owned();
            return;
        }
        let inside = self.levels.iter().any(|level| matches!(level.sort, Sort::Table | Sort::Columns));
        if inside {
            return;
        }
        let whole = self.top().is_some_and(|level| level.sort == Sort::Formula) && self.is_formula(index);
        if whole {
            self.add("misplaced-ampersand", index, "`&` only works in a table or a matrix").help =
                "use `align`, or `aligned` in a formula".to_owned();
        } else if !self.page.catcodes && self.is_text(index) {
            self.fixed("misplaced-ampersand", index, "`&` only works in a table or a matrix", "\\&");
        }
    }

    // Commands.

    fn word(&mut self, index: usize) {
        let t = self.t;
        let name = t.word(index).expect("a word");
        // A command that stands for `\\end{x}` is known by its other half.
        if name == "end" || t.all[index].mate != NONE {
            return;
        }
        if t.all[index].is(CODE | KEEP) {
            return;
        }
        match name {
            "item" => self.item(index),
            "caption" => self.caption(index),
            "verb" => self.verbatim(index, name),
            "par" => self.doubt = false,
            _ => {}
        }
        let own = (self.page.own)(name);
        if !own
            && !matches!(name, "over" | "atop" | "choose" | "sb" | "sp")
            && self.is_text(index)
            && self.is_math_only(name)
            && !t.is_named(index)
        {
            let message = format!("`\\{name}` only works in a formula");
            let place = &t.all[index];
            let symbol = known().commands(hash(name.as_bytes())).all(|item| item.symbol);
            let mut found = report("math-outside-math-mode", (place.start, place.end), message);
            found.help = "put the formula between `$` and `$`, or `\\[` and `\\]`".to_owned();
            if symbol && let Some((last, end)) = self.piece(index) {
                let new = format!("${}$", &t.text[place.start as usize..end as usize]);
                found.end = end;
                found = found.replace(new, false);
                self.done = last + 1;
            }
            self.out.push(found);
            return;
        }
        let effect = self.page.effects.command(name);
        match (effect, self.levels.last_mut()) {
            (Effect::None, _) => {}
            (Effect::Rest, Some(level)) => level.doubt = true,
            _ => self.doubt = true,
        }
    }

    fn is_math_only(&self, name: &str) -> bool {
        let items = || known().commands(hash(name.as_bytes()));
        items().all(|item| item.math)
            && items().any(|item| (self.page.loads)(item.package))
            && !self.page.effects.is_remade(name)
    }

    fn item(&mut self, index: usize) {
        // Some environments with text, such as `quote`, are lists for TeX.
        let alone = self.levels.iter().all(|level| level.sort == Sort::Document);
        if alone && self.is_text(index) && !self.t.is_named(index) && !(self.page.own)("item") {
            self.add("missing-item", index, "this `\\item` is in no list").help =
                "put it into `\\begin{itemize}...\\end{itemize}`".to_owned();
        }
    }

    fn caption(&mut self, index: usize) {
        // The last two do not say themselves what is counted.
        const PLAIN: &[&str] = &["center", "minipage", "flushleft", "flushright", "quote", "subfigure", "subtable"];
        let fits = |level: &Level| level.sort == Sort::Document || PLAIN.contains(&level.name);
        let set =
            ["@captype", "captionsetup{type", "captionsetup{ type"].iter().any(|sign| self.page.effects.mentions(sign));
        if self.levels.iter().all(fits)
            && self.is_text(index)
            && !set
            && !(self.page.own)("caption")
            && !self.t.is_named(index)
        {
            self.add("caption-outside-float", index, "`\\caption` needs a figure or a table").help = "put it into `\\begin{figure}...\\end{figure}`, or use `\\captionof{figure}{...}` of the package `caption`"
                .to_owned();
        }
    }

    /// `\verb` or a listing in something that TeX has read already.
    fn verbatim(&mut self, index: usize, name: &str) {
        if (self.page.own)(name) || self.page.effects.mentions("VerbatimFootnotes") || (self.page.loads)("cprotect") {
            return;
        }
        let shown = if name == "verb" { "`\\verb`".to_owned() } else { format!("`{name}`") };
        let usual = |level: &&Level| !(self.page.own)(level.name);
        let reader = self.levels.iter().filter(usual).find(|level| {
            level.sort == Sort::Argument && READERS.contains(&level.name)
                || matches!(level.name, "tabularx" | "align" | "align*" | "gather" | "gather*")
        });
        if let Some(reader) = reader {
            let around = if reader.sort == Sort::Argument { "the argument of `\\" } else { "`" };
            let message = format!("{shown} cannot stand in {around}{}`", reader.name);
            self.add("verb-in-argument", index, message);
            return;
        }
        let frame = self.levels.iter().filter(usual).find(|level| level.name == "frame");
        let Some(frame) = frame.filter(|_| (self.page.loads)("beamer")).map(|frame| frame.token) else {
            return;
        };
        let Some((settings, place)) = self.frame_options(frame) else { return };
        if settings.is_some_and(|settings| settings.contains("fragile") || settings.contains("containsverbatim")) {
            return;
        }
        let new = if settings.is_some() { "fragile," } else { "[fragile]" };
        let mut edits = vec![(place, place, new.to_owned())];
        if let Some((_, ends)) = self.crowded_end(frame) {
            edits.extend(ends);
        }
        let message = format!("{shown} cannot stand in a frame without the option `fragile`");
        let found = self.add("verb-in-argument", index, message);
        *found = found.clone().edit("Make the frame fragile", edits, true);
    }

    /// The settings behind `\\begin{frame}` and where they start, or would.
    /// Slides such as `<1->` and `[<+->]` come first.
    fn frame_options(&self, frame: usize) -> Option<(Option<&'a str>, u32)> {
        let t = self.t;
        let (_, close) = t.argument(frame)?;
        let mut at = t.all[close].end as usize;
        loop {
            let rest = &t.text[at..];
            let inner = rest.trim_start();
            let start = at + rest.len() - inner.len();
            let end = match inner.chars().next() {
                Some('<') => inner.find('>')?,
                Some('[') if inner[1..].trim_start().starts_with('<') => inner.find(']')?,
                Some('[') => {
                    let mut depth = 0;
                    let end = inner.find(|letter| {
                        depth += i32::from(letter == '{') - i32::from(letter == '}');
                        letter == ']' && depth == 0
                    })?;
                    return Some((Some(&inner[1..end]), start as u32 + 1));
                }
                _ => return Some((None, at as u32)),
            };
            at = start + end + 1;
        }
    }

    /// The end of a frame that has something else in its line, and the line
    /// ends that it needs.
    fn crowded_end(&self, frame: usize) -> Option<((u32, u32), Vec<Edit>)> {
        let t = self.t;
        let word = t.all[frame].mate as usize;
        let (_, close) = t.argument(word)?;
        let place = (t.all[word].start, t.all[close].end);
        let before = t.text[..place.0 as usize].rsplit('\n').next()?;
        let after = t.text[place.1 as usize..].split('\n').next()?;
        let mut edits = Vec::new();
        if !before.trim().is_empty() {
            edits.push((place.0, place.0, "\n".to_owned()));
        }
        if !after.trim().is_empty() {
            edits.push((place.1, place.1, "\n".to_owned()));
        }
        (!edits.is_empty()).then_some((place, edits))
    }

    /// Beamer looks for the end of a fragile frame in a line of its own.
    fn frame(&mut self, index: usize) {
        let t = self.t;
        if !(self.page.loads)("beamer") || (self.page.own)("frame") || t.all[index].is(CODE | KEEP) {
            return;
        }
        let is_fragile = |settings: &str| settings.split(',').any(|word| word.trim() == "fragile");
        if !self.frame_options(index).and_then(|options| options.0).is_some_and(is_fragile) {
            return;
        }
        if let Some((place, edits)) = self.crowded_end(index) {
            let message = "the `\\end{frame}` of a fragile frame has to be alone in its line";
            self.out.push(report("verb-in-argument", place, message).edit("Give it a line of its own", edits, true));
        }
    }

    // Lines, lists and tables.

    /// `\\` where there is no line to end.
    fn line_end(&mut self, index: usize) {
        let t = self.t;
        let page = |level: &Level| matches!(level.sort, Sort::Document | Sort::Text | Sort::List | Sort::Float);
        if !self.is_text(index) || !self.levels.iter().all(page) {
            return;
        }
        let mut at = index;
        let empty = loop {
            let Some(before) = at.checked_sub(1) else { break false };
            at = before;
            match t.all[at].mark {
                Mark::Space | Mark::Line | Mark::Comment => {}
                Mark::Break => break true,
                Mark::Word if matches!(t.word(at), Some("centering" | "raggedright" | "raggedleft")) => {}
                Mark::Word => {
                    let name = t.word(at).unwrap_or_default();
                    break (name == "item" || ENDERS.contains(&name)) && !(self.page.own)(name);
                }
                Mark::Close | Mark::Right if t.all[at].mate != NONE => {
                    let Some(word) = self.taker(at) else { break false };
                    let name = t.word(word).unwrap_or_default();
                    match name {
                        _ if (self.page.own)(name) => break false,
                        "label" => at = word,
                        // The start of what is around it.
                        "begin" => break self.top().is_some_and(|level| STARTS.contains(&level.name)),
                        "end" => {
                            let ended = t.environment(word).unwrap_or_default();
                            break matches!(ended, "itemize" | "enumerate" | "description" | "center");
                        }
                        _ => break name == "item" || ENDERS.contains(&name),
                    }
                }
                _ => break false,
            }
        };
        if empty && !(self.page.own)("\\") {
            self.add("no-line-to-end", index, "`\\\\` has no line to end").help =
                "leave an empty line for a new paragraph, or use `\\vspace` for space".to_owned();
        }
    }

    /// Text in a list in front of its first item.
    fn list(&mut self, begin: usize, name: &str) {
        let t = self.t;
        if !self.certain() || (self.page.own)(name) || t.all[begin].is(CODE | KEEP | NAME) {
            return;
        }
        let end = t.all[begin].mate as usize;
        let Some(first) = t.after(self.head(begin, name)) else { return };
        let token = &t.all[first];
        let is_text = match token.mark {
            // `<+->` and `[..]` are settings of packages.
            Mark::Text => !token.is(NAME) && !t.str(first).starts_with(['<', '[', '(']),
            Mark::Math => true,
            Mark::Word => matches!(t.word(first), Some("textbf" | "emph" | "textit" | "ref" | "cite")),
            _ => false,
        };
        if first == end {
            if let Some((open, close)) = t.argument(begin) {
                let place = (t.all[begin].start, t.all[close].end);
                let shown = t.between((open, close));
                let found = report("missing-item", place, format!("the `{shown}` has no `\\item`"));
                self.out.push(found.help("begin each entry with `\\item`"));
            }
        } else if first < end && is_text {
            self.add("missing-item", first, format!("the `{name}` has something before its first `\\item`")).help =
                "begin each entry with `\\item`".to_owned();
        }
    }

    /// Looks at the columns and rows of a table. Returns whether its cells are
    /// certainly text.
    fn table(&mut self, begin: usize, name: &str) -> bool {
        if (self.page.own)(name) {
            return false;
        }
        self.rows(begin, name);
        let t = self.t;
        if !matches!(name, "tabular" | "tabular*" | "tabularx" | "longtable") {
            return false;
        }
        let head = self.head(begin, name);
        if t.all[head].mark != Mark::Close || t.all[head].mate == NONE {
            return false;
        }
        let columns = (t.all[head].mate as usize, head);
        self.columns(columns, name);
        let spec = t.between(columns);
        read_columns(spec).is_some() && !spec.contains('>')
    }

    /// Letters that are no type of column.
    fn columns(&mut self, columns: (usize, usize), name: &str) {
        let t = self.t;
        if !self.certain() || t.all[columns.0].is(CODE) {
            return;
        }
        let spec = t.between(columns);
        let start = t.all[columns.0].end;
        let mut depth = 0usize;
        for (at, letter) in spec.char_indices() {
            match letter {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                '\\' | '#' | '%' => return,
                _ if depth > 0 => {}
                'l' | 'c' | 'r' | 'p' | '|' | '@' | '*' => {}
                'X' if name == "tabularx" => {}
                _ if letter.is_whitespace() => {}
                _ => {
                    let place = (start + at as u32, start + (at + letter.len_utf8()) as u32);
                    let array = matches!(letter, 'm' | 'b' | 'w' | 'W' | '>' | '<' | '!');
                    if array {
                        if !(self.page.loads)("array") && !self.page.effects.has_column(letter) {
                            let mut found =
                                report("unknown-column-type", place, format!("there is no column type `{letter}`"))
                                    .help("the package `array` defines it: add `\\usepackage{array}`");
                            found = found.edit("Load array", Vec::new(), true);
                            found.fix.as_mut().expect("just made").package = "array";
                            self.out.push(found);
                            return;
                        }
                    } else if !self.page.effects.has_column(letter) {
                        if letter == 'X' && (self.page.loads)("tabularx") {
                            let found =
                                report("unknown-column-type", place, format!("`{name}` has no column type `X`"));
                            self.out.push(found.help("use `tabularx`"));
                            return;
                        }
                        let found = report("unknown-column-type", place, format!("there is no column type `{letter}`"));
                        self.out.push(found.help("the usual types are `l`, `c`, `r` and `p{3cm}`"));
                        return;
                    }
                }
            }
        }
    }

    /// Lines such as `\hline` that are not between two rows.
    fn rows(&mut self, begin: usize, name: &str) {
        let t = self.t;
        if !self.certain() || t.all[begin].is(CODE | KEEP | NAME) || (self.page.own)(name) {
            return;
        }
        #[derive(PartialEq)]
        enum State {
            /// At the start of a row.
            Start,
            /// Behind a line or the end of a row, where arguments may follow.
            Arguments,
            Cell,
            Unknown,
        }
        let mut state = State::Start;
        let mut last = begin;
        let end = t.all[begin].mate as usize;
        let head = self.head(begin, name);
        let inside: Vec<usize> = t.direct(head + 1, end).collect();
        for index in inside {
            let token = t.all[index];
            match token.mark {
                Mark::Space | Mark::Line | Mark::Break | Mark::Comment => {
                    if state == State::Arguments {
                        state = State::Start;
                    }
                    continue;
                }
                Mark::Symbol if t.str(index) == "\\\\" => state = State::Arguments,
                Mark::Word => {
                    let word = t.word(index).expect("a word");
                    if LINES.contains(&word) && !(self.page.own)(word) {
                        if state == State::Cell && !token.is(CODE) {
                            let message = format!("`\\{word}` must come directly after the end of a row");
                            let place = t.all[last].end;
                            let found = self.add("misplaced-table-command", index, message);
                            let help = "end the row before with `\\\\`";
                            *found = found.clone().help(help).edit(
                                "End the row",
                                vec![(place, place, " \\\\".to_owned())],
                                true,
                            );
                        }
                        state = State::Arguments;
                    } else if matches!(word, "tabularnewline" | "cr" | "crcr") {
                        state = State::Arguments;
                    } else if state != State::Cell {
                        // It could belong between the rows, or be a cell.
                        let prints = known().commands(hash(word.as_bytes())).any(|item| item.symbol)
                            || matches!(
                                word,
                                "textbf" | "textit" | "emph" | "texttt" | "multicolumn" | "multirow" | "frac"
                            );
                        state = if prints && !(self.page.own)(word) { State::Cell } else { State::Unknown };
                    } else if (self.page.own)(word) || !self.is_usual(word) {
                        state = State::Unknown;
                    }
                }
                Mark::Open | Mark::Left if state == State::Arguments => {}
                // `\\cmidrule(lr)`
                Mark::Text if state == State::Arguments && t.str(index).starts_with(['(', '[', '*', '<']) => {}
                Mark::Open | Mark::Left if state == State::Unknown => {}
                Mark::Open | Mark::Left => state = if state == State::Cell { State::Cell } else { State::Unknown },
                Mark::Tab | Mark::Text | Mark::Math | Mark::Tie => state = State::Cell,
                _ => {}
            }
            last = if token.mate != NONE && token.mate as usize > index { token.mate as usize } else { index };
        }
    }
}
