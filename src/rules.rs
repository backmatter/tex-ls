//! What can be reported, and the checks that look at the text of one file.
//! Checks that need other files are in `check.rs`.
use crate::effects::Effect;
use crate::known::{Nature, known};
use crate::project::FileId;
use crate::scan::{Fact, Kind, Scan};
use crate::text::group;
use crate::tokens::{CODE, KEEP, MATH, Mark, NAME, NONE, PROSE, Tokens};
use std::cell::LazyCell;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Information => "information",
            Self::Hint => "hint",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub title: String,
    /// Ranges of the file and what replaces them, ascending.
    pub edits: Vec<(u32, u32, String)>,
    /// The printed document stays the same, or is what was certainly meant.
    pub safe: bool,
    /// A package that has to be loaded as well, or nothing. Its place can be in
    /// another file, see [`crate::project::Project::load_site`].
    pub package: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub start: u32,
    pub end: u32,
    pub severity: Severity,
    pub code: &'static str,
    /// One sentence that can stand alone.
    pub message: String,
    /// What to do about it, or nothing.
    pub help: String,
    pub related: Option<(FileId, u32, u32, &'static str)>,
    pub fix: Option<Fix>,
}

pub struct Rule {
    pub id: &'static str,
    pub on: bool,
    pub severity: Severity,
    pub about: &'static str,
    /// Looks at tokens, which other rules do not need.
    pub tokens: bool,
}

use Severity::{Error, Hint, Information, Warning};

#[rustfmt::skip]
pub const RULES: &[Rule] = &[
    // Structure, which cannot be turned off.
    rule("unclosed-brace", true, Error, false, "A `{` without its `}`."),
    rule("unmatched-brace", true, Error, false, "A `}` that closes nothing."),
    rule("mismatched-environment", true, Error, false, "An `\\end` that does not belong to what is open."),
    rule("unclosed-environment", true, Error, false, "A `\\begin` without its `\\end`."),
    rule("unclosed-verb", true, Error, false, "`\\verb` that does not end on its line."),
    rule("unclosed-conditional", true, Error, false, "`\\iffalse` without `\\fi`."),
    rule("only-in-preamble", true, Error, false, "A second `\\begin{document}`."),
    rule("broken-entry", true, Error, false, "An entry of a bibliography that BibTeX cannot read."),
    // Names.
    rule("file-not-found", true, Error, false, "A file, such as a chapter or a picture, that does not exist or that is not where TeX looks for it."),
    rule("package-not-found", true, Warning, false, "A package that is neither in the project nor installed."),
    rule("class-not-found", true, Warning, false, "A document class that is neither in the project nor installed."),
    rule("duplicate-label", true, Warning, false, "A label that is defined more than once in a document."),
    rule("undefined-reference", true, Warning, false, "A reference to a label that no document with this file defines."),
    rule("unreferenced-label", false, Hint, false, "A label that nothing refers to."),
    rule("undefined-citation", true, Warning, false, "A citation of a key that no bibliography of the document has."),
    rule("undefined-term", true, Warning, false, "A term or acronym that is used and not defined."),
    rule("undefined-command", true, Warning, false, "A command that neither the project, LaTeX nor a loaded package has. Silent if one of the packages cannot be read."),
    rule("undefined-environment", true, Warning, false, "An environment that neither the project, LaTeX nor a loaded package has. Silent if one of the packages cannot be read."),
    rule("duplicate-package", true, Warning, false, "A package that one file loads twice."),
    rule("unknown-option", true, Warning, false, "An option that a package of this project does not declare."),
    rule("sectioning-level-jump", true, Information, false, "A heading that skips a level, such as a subsubsection right below a section."),
    // Formulas.
    rule("unclosed-math", true, Error, true, "`$`, `\\[` or `\\(` without its other half."),
    rule("unmatched-delimiter", true, Error, true, "`\\left` without `\\right`, or the other way round."),
    rule("dollar-display-math", true, Information, true, "`$$` instead of `\\[`: the space around it is wrong and `fleqn` does not work."),
    rule("obsolete-environment", true, Information, true, "`eqnarray` instead of `align`: its spacing is wrong."),
    rule("math-operator-name", true, Warning, true, "`sin` instead of `\\sin` in a formula, which prints s times i times n."),
    rule("primitive-command", true, Information, true, "Commands of plain TeX that LaTeX replaces, such as `\\over`."),
    rule("redundant-script-braces", false, Hint, true, "Braces around a single character in `x^{2}`."),
    // Structure of the text.
    rule("missing-required-argument", true, Warning, true, "A command without one of its arguments."),
    rule("too-many-columns", true, Error, true, "A row of a table, `cases` or a matrix with more cells than there are columns."),
    rule("math-outside-math-mode", true, Error, true, "`_`, `^` or a command such as `\\alpha` outside of a formula, which stops TeX."),
    rule("misplaced-ampersand", true, Error, true, "`&` outside of a table, which stops TeX."),
    rule("misplaced-parameter", true, Error, true, "`#` outside of a definition, which stops TeX."),
    rule("missing-left-brace", true, Error, true, "A script such as `e^\\sqrt{x}` without braces, which stops TeX because it takes only the first part of `\\sqrt`."),
    rule("double-script", true, Error, true, "`a^b^c` or `a_b_c`, which stops TeX because it can mean two things."),
    rule("math-mode-mismatch", true, Error, true, "A formula that starts inside of another one, such as `$` in `equation`."),
    rule("missing-item", true, Error, true, "A list without `\\item`, text before the first one, or an `\\item` outside of a list."),
    rule("caption-outside-float", true, Error, true, "A `\\caption` outside of `figure`, `table` and their relatives."),
    rule("verb-in-argument", true, Error, true, "`\\verb` or a listing in a footnote, a heading or a frame that is not `fragile`."),
    rule("unknown-column-type", true, Error, true, "A letter in the columns of a table that is no type of column, or needs the package `array`."),
    rule("misplaced-table-command", true, Error, true, "`\\hline` or `\\midrule` inside of a row, because `\\\\` is missing before it."),
    rule("no-line-to-end", true, Error, true, "`\\\\` where no line has started, such as after an empty line."),
    rule("label-before-caption", true, Warning, true, "A `\\label` before the `\\caption` it should number: it refers to the section instead."),
    rule("verbatim-trailing-text", true, Warning, true, "Text behind `\\end{verbatim}`, which the package `verbatim` drops."),
    rule("blank-line-in-keyval", true, Error, true, "An empty line in a list of settings, which stops TeX."),
    rule("blank-line-in-formula", true, Error, true, "An empty line in a formula, which stops TeX."),
    rule("blank-line-in-argument", true, Error, true, "An empty line in the argument of `\\textbf` and its relatives, which stops TeX."),
    rule("deprecated-command", true, Information, true, "Font commands such as `\\bf`, which `\\bfseries` and `\\textbf` replaced in 1994."),
    rule("makeat-macro", true, Warning, true, "A command with `@` outside of `\\makeatletter`: TeX reads a shorter name."),
    rule("indented-docstrip-guard", true, Warning, false, "A `%<...>` in a `.dtx` file that is not at the start of its line."),
    rule("invalid-macrocode-frame", true, Error, false, "An `\\end{macrocode}` that does not end the code, because it is not behind `%` and four spaces."),
    rule("missing-provides", true, Hint, true, "A package or class that does not say its name and version."),
    // Typography.
    rule("ellipsis", true, Information, true, "`...` instead of `\\dots`, which has the right spacing."),
    rule("straight-quotes", true, Information, true, "`\"` in text: it prints a closing quotation mark on both sides."),
    rule("swallowed-space", true, Warning, true, "The space behind `\\LaTeX` and its relatives, which TeX drops."),
    rule("hard-coded-reference", true, Information, true, "`Figure 3` typed by hand: it does not follow when the number changes."),
    rule("missing-nonbreaking-space", true, Hint, true, "A space before `\\ref` or `\\cite` where a line can end, instead of `~`."),
    rule("space-before-command", true, Hint, true, "A space before `\\footnote` or `\\index`, which is printed."),
    rule("abbreviation-spacing", true, Hint, true, "A space behind `e.g.` that is as wide as after a sentence."),
    rule("times-variable", true, Hint, true, "`640x200` instead of `$640\\times200$`."),
    rule("dash-length", false, Hint, true, "`5-10` instead of `5--10`."),
    rule("unbraced-script", true, Warning, true, "`x^10`, which prints a 1 above the line and a 0 on it."),
    rule("quote-direction", true, Information, true, "Quotation marks the wrong way round, as in `''word``."),
    rule("unmatched-bracket", true, Information, true, "A parenthesis without its other half in the paragraph."),
    rule("space-before-punctuation", true, Information, true, "`word ,` or `( word )`: the space is printed."),
    rule("space-beside-tie", true, Hint, true, "A space next to `~`, which makes two of them."),
    rule("punctuation-in-formula", true, Hint, true, "`$x,$` instead of `$x$,`: the space behind it is wrong, and no line can end there."),
    rule("punctuation-after-display", true, Warning, true, "A full stop or a comma behind `\\]`, which starts the next line."),
    rule("dotted-letter", false, Hint, true, "`\\bar{i}` instead of `\\bar{\\imath}`, which has no dot below the bar."),
    // Bibliographies.
    rule("duplicate-entry", true, Warning, false, "A bibliography key that is defined more than once in a document."),
    rule("unknown-entry-type", true, Warning, false, "A type of entry that looks like a misspelled one."),
    rule("missing-required-field", true, Warning, false, "An entry without a field that its type needs."),
    rule("unknown-field", true, Warning, false, "A field that looks like a misspelled one."),
    rule("empty-field", true, Hint, false, "A field without a value."),
    rule("duplicate-field", true, Warning, false, "A field that an entry has twice."),
    rule("undefined-string", true, Warning, false, "A name without quotes that no `@string` defines."),
    rule("unused-string", true, Hint, false, "A `@string` that nothing uses."),
    rule("undefined-entry", true, Warning, false, "A `crossref` to an entry that does not exist."),
    rule("unused-entry", false, Hint, false, "An entry that no document cites."),
    rule("title-capitalization", false, Hint, false, "Capitals in a title without braces, which some styles make small."),
    rule("encoding-hints", false, Hint, false, "Characters that BibTeX sorts wrongly. Biber has no such problem."),
    // Comments for tex-ls.
    rule("inert-suppression", true, Warning, false, "A `% tex-ls` comment without an effect."),
];

const fn rule(id: &'static str, on: bool, severity: Severity, tokens: bool, about: &'static str) -> Rule {
    Rule { id, on, severity, about, tokens }
}

/// What is broken is always shown.
const ALWAYS: &[&str] = &[
    "unclosed-brace",
    "unmatched-brace",
    "mismatched-environment",
    "unclosed-environment",
    "unclosed-verb",
    "unclosed-conditional",
    "only-in-preamble",
    "broken-entry",
];

/// Names that rules had before they got those of texe. Settings and comments
/// may still have them.
pub const RENAMED: &[(&str, &[&str])] = &[
    ("parse", ALWAYS),
    ("missing-file", &["file-not-found"]),
    ("unknown-package", &["package-not-found", "class-not-found"]),
    ("undefined-ref", &["undefined-reference"]),
    ("unknown-command", &["undefined-command"]),
    ("unknown-environment", &["undefined-environment"]),
    ("unclosed-math-delimiter", &["unclosed-math", "unmatched-delimiter"]),
    ("extra-alignment-tab", &["too-many-columns"]),
    ("duplicate-key", &["duplicate-entry"]),
];

pub fn find(id: &str) -> Option<&'static Rule> {
    RULES.iter().find(|rule| rule.id == id)
}

/// The rules with a name, which can be an old one.
pub fn named(name: &str) -> Vec<&'static Rule> {
    match RENAMED.iter().find(|(old, _)| *old == name) {
        Some((_, new)) => new.iter().filter_map(|id| find(id)).collect(),
        None => find(name).into_iter().collect(),
    }
}

/// Whether nothing hides the reports of a rule.
pub fn is_fixed(id: &str) -> bool {
    ALWAYS.contains(&id)
}

/// A finding with the severity of its rule.
pub fn report(code: &'static str, range: (u32, u32), message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        start: range.0,
        end: range.1,
        severity: find(code).expect("a rule from the table").severity,
        code,
        message: message.into(),
        help: String::new(),
        related: None,
        fix: None,
    }
}

impl Diagnostic {
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = help.into();
        self
    }

    /// The message with the help below it, for those who only show one text.
    pub fn text(&self) -> String {
        let line = if self.help.is_empty() { "" } else { "\n" };
        format!("{}{line}{}", self.message, self.help)
    }

    pub fn replace(mut self, new: impl Into<String>, safe: bool) -> Self {
        let new = new.into();
        let edits = vec![(self.start, self.end, new.clone())];
        self.fix = Some(Fix { title: format!("Replace with {new}"), edits, safe, package: "" });
        self
    }

    pub fn edit(mut self, title: &str, edits: Vec<(u32, u32, String)>, safe: bool) -> Self {
        self.fix = Some(Fix { title: title.to_owned(), edits, safe, package: "" });
        self
    }
}

/// Everything the checks of one file need.
pub struct Page<'a> {
    pub tokens: &'a Tokens<'a>,
    pub scan: &'a Scan,
    /// `sty` or `cls`, empty for documents.
    pub package: &'a str,
    /// Whether the project defines a command, so that its usual meaning is gone.
    pub own: &'a dyn Fn(&str) -> bool,
    /// Whether the document loads a package.
    pub loads: &'a dyn Fn(&str) -> bool,
    /// What a command does to the text behind it.
    pub effect: &'a dyn Fn(&str) -> Effect,
    /// What is in an environment, or `None` if nobody can tell.
    pub nature: &'a dyn Fn(&str) -> Option<Nature>,
    /// Whether a package may have changed a command.
    pub remade: &'a dyn Fn(&str) -> bool,
    /// Whether a letter can be a type of column.
    pub column: &'a dyn Fn(char) -> bool,
    /// Whether a command of the project prints something and ends with it, so
    /// that a space behind it is missing.
    pub prints: &'a dyn Fn(&str) -> bool,
    /// Whether a command of the project may print a bracket.
    pub has_bracket: &'a dyn Fn(&str) -> bool,
    /// Whether a word is anywhere in the documents of this file.
    pub mentions: &'a dyn Fn(&str) -> bool,
    /// Characters such as `_` can have another meaning.
    pub catcodes: bool,
    /// Everything that the document loads is known.
    pub whole: bool,
    /// `"` can be a command, as in German.
    pub quotes: bool,
    /// Sentences end with a wider space, as in English.
    pub wide: bool,
}

/// A group, formula or environment around the current token.
struct Around<'a> {
    /// The command or environment it belongs to.
    owner: &'a str,
    token: usize,
    end: usize,
    /// `\left` without `\right` so far.
    lefts: Vec<usize>,
    /// Everything here is in typewriter, where `"` prints as it is.
    typed: bool,
}

/// Commands and environments in which a `$$` starts no formula of its own, or
/// that nobody knows.
fn is_page(owner: &str) -> bool {
    use Nature::{Float, List, Text};
    let nature = || known().nature(crate::hash::hash(owner.as_bytes()));
    matches!(owner, "" | "document" | "footnote" | "parbox") || matches!(nature(), Some(Text | List | Float))
}

const REFERENCES: &[&str] = &["ref", "eqref", "pageref", "cite", "citep", "parencite"];
const NUMBERED: &[&str] = &[
    "Figure",
    "Fig.",
    "Table",
    "Section",
    "Sec.",
    "Chapter",
    "Equation",
    "Eq.",
    "Algorithm",
    "Listing",
    "Theorem",
    "Lemma",
];
const OPERATORS: &[&str] = &[
    "arccos", "arcsin", "arctan", "cos", "cosh", "cot", "coth", "csc", "det", "dim", "exp", "gcd", "inf", "ker", "lim",
    "liminf", "limsup", "ln", "log", "max", "min", "sec", "sin", "sinh", "sup", "tan", "tanh",
];
const LOGOS: &[&str] =
    &["LaTeX", "LaTeXe", "TeX", "BibTeX", "XeTeX", "XeLaTeX", "LuaTeX", "LuaLaTeX", "pdfLaTeX", "eTeX"];
/// Arguments in which letters are a word and no product.
const WORDS: &[&str] = &[
    "mathrm",
    "mathsf",
    "mathtt",
    "mathit",
    "mathbf",
    "operatorname",
    "text",
    "textrm",
    "mbox",
    "label",
    "tag",
    "DeclareMathOperator",
    "ce",
    "unit",
    "qty",
    "si",
    "SI",
    "color",
    "mathop",
];

impl<'a> Around<'a> {
    fn new(owner: &'a str, token: usize, end: usize) -> Self {
        Self { owner, token, end, lefts: Vec::new(), typed: false }
    }
}

struct Checker<'a> {
    page: &'a Page<'a>,
    t: &'a Tokens<'a>,
    out: Vec<Diagnostic>,
    around: Vec<Around<'a>>,
}

pub fn check(page: &Page) -> Vec<Diagnostic> {
    let mut checker = Checker { page, t: page.tokens, out: Vec::new(), around: Vec::new() };
    checker.run();
    checker.out
}

fn ends_with_letter(text: &str) -> bool {
    text.chars().next_back().is_some_and(char::is_alphabetic)
}

impl<'a> Checker<'a> {
    fn add(&mut self, code: &'static str, token: usize, message: impl Into<String>) -> &mut Diagnostic {
        let token = &self.t.all[token];
        let found = report(code, (token.start, token.end), message);
        self.out.push(found);
        self.out.last_mut().expect("just added")
    }

    fn fixed(&mut self, code: &'static str, token: usize, message: impl Into<String>, new: &str, safe: bool) {
        let found = self.add(code, token, message);
        *found = found.clone().replace(new, safe);
    }

    fn mark(&self, index: usize) -> Option<Mark> {
        Some(self.t.all.get(index)?.mark)
    }

    fn run(&mut self) {
        let t = self.t;
        for &open in &t.open_math {
            self.add("unclosed-math", open as usize, "a formula begins, but does not end").help =
                "close the formula in the same paragraph, or write `\\$` for a dollar sign".to_owned();
        }
        let mut quote = None;
        for index in 0..t.all.len() {
            let token = t.all[index];
            while self.around.last().is_some_and(|around| around.end <= index) {
                self.leave();
            }
            let prose = token.is(PROSE) && !token.is(CODE | KEEP | NAME | MATH);
            match token.mark {
                Mark::Word => self.word(index, prose),
                Mark::Symbol if t.str(index) == "\\@" && !token.is(CODE) => {
                    if self.mark(index + 1) == Some(Mark::Text)
                        && t.str(index + 1).starts_with(|first: char| first.is_ascii_alphabetic())
                    {
                        self.add("makeat-macro", index, "`@` is not part of a command name here; use `\\makeatletter`");
                    }
                }
                Mark::Open | Mark::Left if token.mate != NONE => {
                    if token.mark == Mark::Open && index > 0 && self.mark(index - 1) == Some(Mark::Script) {
                        self.script(index);
                    }
                    let owner = self.t.owner(index);
                    let mut around = Around::new(owner, index, token.mate as usize);
                    around.typed = matches!(owner, "texttt" | "url" | "path");
                    self.around.push(around);
                }
                Mark::Math if token.mate != NONE && token.mate as usize > index => {
                    if t.str(index) == "$$" && !token.is(CODE) {
                        self.dollars(index, token.mate as usize);
                    }
                    self.around.push(Around::new("", index, token.mate as usize));
                }
                Mark::Break => {
                    quote = None;
                    self.blank_line(index);
                }
                Mark::Text if prose => {
                    self.text(index);
                    if !self.page.quotes {
                        self.quotes(index, &mut quote);
                    }
                }
                Mark::Text if token.is(MATH) && !token.is(CODE | NAME | KEEP) => self.formula(index),
                _ => {}
            }
        }
        while !self.around.is_empty() {
            self.leave();
        }
        let wanted = match self.page.package {
            "sty" => &["ProvidesPackage", "ProvidesExplPackage"][..],
            "cls" => &["ProvidesClass", "ProvidesExplClass"],
            _ => &[],
        };
        let mut words = (0..t.all.len()).filter_map(|index| t.word(index));
        if !wanted.is_empty() && !words.any(|word| wanted.contains(&word)) {
            let end = t.text.find('\n').unwrap_or(t.text.len()) as u32;
            self.out.push(report("missing-provides", (0, end), format!("`\\{}` is missing", wanted[0])));
        }
    }

    fn dollars(&mut self, open: usize, close: usize) {
        let t = self.t;
        // The number of `\eqno` cannot be inside of `\[`.
        let numbered = (open..close).any(|index| matches!(t.word(index), Some("eqno" | "leqno")));
        // In a line, such as in an `\mbox`, `$$` is an empty formula.
        let safe = self.around.iter().all(|around| is_page(around.owner));
        let found = self.add("dollar-display-math", open, "`$$` is plain TeX; use `\\[` and `\\]`");
        if !numbered {
            let edits = [(open, "\\["), (close, "\\]")];
            let edits = edits.map(|(index, new)| (t.all[index].start, t.all[index].end, new.to_owned()));
            *found = found.clone().edit("Replace with \\[ and \\]", edits.to_vec(), safe);
        }
    }

    fn leave(&mut self) {
        let around = self.around.pop().expect("checked by the caller");
        for left in around.lefts {
            self.add("unmatched-delimiter", left, "this `\\left` has no `\\right`").help =
                "use `\\right.` if nothing should show".to_owned();
        }
    }

    fn word(&mut self, index: usize, prose: bool) {
        let t = self.t;
        let token = t.all[index];
        let name = t.word(index).expect("a word");
        match name {
            "begin" => return self.begin(index),
            "end" => return,
            "left" if !token.is(CODE) => {
                if let Some(around) = self.around.last_mut() {
                    around.lefts.push(index);
                }
                return;
            }
            "ttfamily" | "tt" => {
                if let Some(around) = self.around.last_mut() {
                    around.typed = true;
                }
            }
            "right" if !token.is(CODE) => {
                let found = self.around.last_mut().and_then(|around| around.lefts.pop());
                if found.is_none() && token.is(MATH) {
                    self.add("unmatched-delimiter", index, "this `\\right` has no `\\left`").help =
                        "use `\\left.` if nothing should show".to_owned();
                }
                return;
            }
            _ => {}
        }
        if token.is(CODE | KEEP) {
            return;
        }
        // `\my@command` outside of `\makeatletter`. Some commands take an `@`.
        if !name.starts_with("xy")
            && self.mark(index + 1) == Some(Mark::Text)
            && let Some(rest) = t.str(index + 1).strip_prefix('@')
            && rest.starts_with(|first: char| first.is_ascii_alphabetic())
        {
            let letters = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
            let message =
                format!("TeX reads `\\{name}` here, not `\\{name}@{}`; use `\\makeatletter`", &rest[..letters]);
            self.add("makeat-macro", index, message);
            return;
        }
        let new = match name {
            "bf" => "bfseries",
            "it" => "itshape",
            "rm" => "rmfamily",
            "sf" => "sffamily",
            "tt" => "ttfamily",
            "sc" => "scshape",
            "sl" => "slshape",
            _ => "",
        };
        if !new.is_empty() && !(self.page.own)(name) && !self.t.is_named(index) {
            if token.is(MATH) {
                self.add("deprecated-command", index, format!("`\\{name}` is obsolete; use `\\math{name}{{..}}`"));
            } else {
                let message = format!("`\\{name}` is obsolete; use `\\{new}`");
                self.fixed("deprecated-command", index, message, &format!("\\{new}"), false);
            }
            return;
        }
        let instead = match name {
            "over" => "`\\frac{..}{..}`",
            "atop" | "above" => "`\\genfrac`",
            "choose" => "`\\binom{..}{..}`",
            "eqno" | "leqno" => "an `equation` environment",
            "centerline" => "`\\centering` or a `center` environment",
            "sb" => "`_`",
            "sp" => "`^`",
            _ => "",
        };
        if !instead.is_empty() && !(self.page.own)(name) && !self.t.is_named(index) {
            let message = format!("`\\{name}` is a command of plain TeX; use {instead}");
            match name {
                "sb" => self.fixed("primitive-command", index, message, "_", true),
                "sp" => self.fixed("primitive-command", index, message, "^", true),
                _ => drop(self.add("primitive-command", index, message)),
            }
            return;
        }
        if !token.is(NAME) {
            self.missing_argument(index, name);
        }
        if !prose {
            return;
        }
        if LOGOS.contains(&name)
            && matches!(self.mark(index + 1), Some(Mark::Space | Mark::Line))
            && self.mark(index + 2) == Some(Mark::Text)
            && t.str(index + 2).starts_with(char::is_alphanumeric)
            && !(self.page.own)(name)
        {
            let message = format!("TeX drops the space behind `\\{name}`");
            self.fixed("swallowed-space", index, message, &format!("\\{name}{{}}"), false);
        }
        let after_word = index >= 2
            && self.mark(index - 1) == Some(Mark::Space)
            && self.mark(index - 2) == Some(Mark::Text)
            && t.all[index - 2].is(PROSE);
        if !after_word {
            return;
        }
        let space = t.all[index - 1];
        if REFERENCES.contains(&name) && ends_with_letter(t.str(index - 2)) {
            let message = format!("a line can end between `{}` and `\\{name}`; use `~`", t.str(index - 2));
            let found = report("missing-nonbreaking-space", (space.start, space.end), message);
            self.out.push(found.replace("~", false));
        } else if matches!(name, "footnote" | "footnotemark" | "index") {
            let message = format!("the space before `\\{name}` is printed");
            let edits = vec![(space.start, space.end, String::new())];
            let mut found = report("space-before-command", (space.start, space.end), message);
            // Without the space, the words around an invisible command must not meet.
            let after = t.argument(index).map(|(_, close)| close + 1);
            if name != "index" || after.is_some_and(|after| self.mark(after).is_none_or(Mark::is_blank)) {
                found = found.edit("Remove the space", edits, false);
            }
            self.out.push(found);
        }
    }

    /// Reports a command whose argument cannot come any more. TeX takes any next
    /// token as an argument, so only a hard end counts.
    fn missing_argument(&mut self, index: usize, name: &str) {
        let t = self.t;
        let mut items =
            known().commands(crate::hash::hash(name.as_bytes())).filter(|item| (self.page.loads)(item.package));
        let Some(item) = items.next() else { return };
        // Packages disagree about some names.
        let same = |other: &crate::known::Item| {
            let count = |item: &crate::known::Item| item.arguments.iter().filter(|argument| !argument.optional).count();
            count(other) == count(item)
        };
        let required = item.arguments.iter().filter(|argument| !argument.optional).count();
        // The arguments of `physics` are in braces and can still be left out.
        if required == 0
            || item.package == "physics"
            || !items.all(same)
            || (self.page.own)(name)
            || self.t.is_named(index)
        {
            return;
        }
        let mut at = index;
        let mut found = 0;
        while found < required {
            let Some(next) = t.after(at) else { break };
            let token = &t.all[next];
            let blank = t.all[at + 1..next].iter().any(|token| token.mark == Mark::Break);
            let ends = match token.mark {
                Mark::Close | Mark::Tab | Mark::Right => true,
                Mark::Math => token.mate != NONE && (token.mate as usize) < next,
                Mark::Symbol => t.str(next) == "\\\\",
                Mark::Word => t.word(next) == Some("end"),
                _ => false,
            };
            if ends || blank {
                // `[font={\textbf}]` hands the command on.
                let value = token.mark == Mark::Close
                    && token.mate != NONE
                    && t.before(token.mate as usize).is_some_and(|before| t.str(before).ends_with('='));
                if token.mark == Mark::Right || value {
                    return;
                }
                break;
            }
            match token.mark {
                Mark::Open if token.mate != NONE => {
                    found += 1;
                    at = token.mate as usize;
                }
                Mark::Left if token.mate != NONE => at = token.mate as usize,
                Mark::Text if t.str(next) == "*" || t.str(next).starts_with('<') => at = next,
                // A single character, or something only TeX can follow.
                _ => return,
            }
        }
        if found < required {
            let missing = item
                .arguments
                .iter()
                .filter(|argument| !argument.optional)
                .nth(found)
                .map_or("", |argument| argument.name);
            self.add("missing-required-argument", index, format!("`\\{name}` needs its argument `{{{missing}}}`"));
        }
    }

    fn begin(&mut self, index: usize) {
        let t = self.t;
        let token = t.all[index];
        let name = t.environment(index).unwrap_or_default();
        if token.mate == NONE {
            return;
        }
        let end = token.mate as usize;
        self.around.push(Around::new(name, index, end));
        if token.is(CODE | KEEP) {
            return;
        }
        let nature = known().nature(crate::hash::hash(name.as_bytes()));
        match name {
            "eqnarray" | "eqnarray*" if !(self.page.own)(name) => {
                if let Some((_, first)) = t.argument(index) {
                    self.cells(first + 1, end, 3, name);
                }
                let new = name.replace("eqnarray", "align");
                let message = format!("`{name}` has wrong spacing; use `{new}` of `amsmath`");
                if let (Some(from), Some(to)) = (t.argument(index), t.argument(end)) {
                    let place = |(open, _): (usize, usize)| (t.all[open].end, t.all[open].end + name.len() as u32);
                    let ((a, b), (c, d)) = (place(from), place(to));
                    let mut edits = vec![(a, b, new.clone())];
                    // `align` has one `&` where `eqnarray` has two.
                    let mut tabs = 0;
                    for inner in t.direct(from.1 + 1, end) {
                        match t.all[inner].mark {
                            Mark::Tab => tabs += 1,
                            Mark::Symbol if t.str(inner) == "\\\\" => tabs = 0,
                            _ => {}
                        }
                        if t.all[inner].mark == Mark::Tab && tabs == 2 {
                            edits.push((t.all[inner].start, t.all[inner].end, String::new()));
                        }
                    }
                    edits.push((c, d, new.clone()));
                    let title = format!("Replace with {new}");
                    let mut found = report("obsolete-environment", (a, b), message).edit(&title, edits, false);
                    found.fix.as_mut().expect("just made").package = "amsmath";
                    self.out.push(found);
                }
            }
            "tabular" | "tabular*" | "array" => self.columns(index, end),
            _ if self.fixed_columns(index, name).is_some() => {
                let (count, start) = self.fixed_columns(index, name).expect("just checked");
                self.cells(start, end, count, name);
            }
            // Without the package, LaTeX reads on.
            "verbatim" | "verbatim*" | "comment" if (self.page.loads)("verbatim") || (self.page.loads)("comment") => {
                let text = t.argument(end).and_then(|(_, close)| {
                    let space = usize::from(self.mark(close + 1) == Some(Mark::Space));
                    let next = close + 1 + space;
                    (!matches!(self.mark(next)?, Mark::Line | Mark::Break | Mark::Comment)).then_some(next)
                });
                if let Some(text) = text {
                    self.add("verbatim-trailing-text", text, format!("TeX drops the text behind `\\end{{{name}}}`"));
                }
            }
            "enumerate" => self.early_label(index, end, "item"),
            _ if nature == Some(Nature::Float) => self.early_label(index, end, "caption"),
            _ => {}
        }
    }

    fn early_label(&mut self, begin: usize, end: usize, number: &str) {
        let t = self.t;
        let mut label = None;
        for index in t.direct(begin + 1, end) {
            match t.word(index) {
                Some("label") if label.is_none() => label = Some(index),
                Some(word) if word == number => {
                    let Some(label) = label else { return };
                    let Some((open, close)) = t.argument(label) else { return };
                    let what = if number == "item" { "first `\\item`" } else { "`\\caption`" };
                    let message = format!("`\\label` before the {what} gets the number of the section");
                    let after = match number {
                        "item" => Some(t.groups(index).last().map_or(index, |(_, close)| close)),
                        _ => t.argument(index).map(|(_, close)| close),
                    };
                    let place = t.all[label].start;
                    let mut found = report("label-before-caption", (place, t.all[close].end), message);
                    if let Some(after) = after {
                        // The line of the label goes with it.
                        let from = match self.mark(label - 1) {
                            Some(Mark::Line | Mark::Space) => t.all[label - 1].start,
                            _ => place,
                        };
                        let new = format!("\\label{{{}}}", t.between((open, close)));
                        let new = if number == "item" { format!(" {new}") } else { new };
                        let after = t.all[after].end;
                        let edits = vec![(from, t.all[close].end, String::new()), (after, after, new)];
                        found = found.edit(&format!("Move behind the {what}"), edits, false);
                    }
                    self.out.push(found);
                    return;
                }
                _ => {}
            }
        }
    }

    fn columns(&mut self, begin: usize, end: usize) {
        let t = self.t;
        let mut groups = t.groups(begin);
        groups.next();
        let Some(columns) = groups.filter(|&(open, _)| t.all[open].mark == Mark::Open).last() else {
            return;
        };
        let (start, spec) = (columns.1 + 1, t.between(columns));
        let Some((count, _)) = read_columns(spec) else { return };
        self.cells(start, end, count, "");
    }

    /// The number of columns of environments that do not name them, and where
    /// their first row starts.
    fn fixed_columns(&self, begin: usize, name: &str) -> Option<(usize, usize)> {
        let t = self.t;
        let first = t.argument(begin)?.1 + 1;
        let count = match name.trim_end_matches('*') {
            _ if (self.page.own)(name) => return None,
            "gather" | "multline" | "gathered" => 1,
            "cases" | "dcases" | "rcases" | "split" => 2,
            "matrix" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix" => 10,
            "alignat" | "alignedat" => {
                let count = t.groups(begin).filter(|&(open, _)| t.all[open].mark == Mark::Open).nth(1)?;
                return Some((2 * t.between(count).trim().parse::<usize>().ok()?, count.1 + 1));
            }
            _ => return None,
        };
        (self.page.loads)("amsmath").then_some((count, first))
    }

    /// Reports rows with more cells than there are columns.
    fn cells(&mut self, start: usize, end: usize, count: usize, name: &str) {
        let t = self.t;
        let mut message = format!("this row has more cells than the table has columns, which are {count}");
        let mut help = "remove an `&`, add a column where the table begins, or end the row before with `\\\\`";
        if name.contains("matrix") {
            if (self.page.mentions)("MaxMatrixCols") {
                return;
            }
            message = format!("this row has more than {count} cells");
            help = "`\\setcounter{MaxMatrixCols}{20}` allows more";
        } else if count == 1 {
            message = format!("`{name}` has no columns that `&` could separate");
            help = "use `align`, or remove the `&`";
        } else if !name.is_empty() {
            message = format!("this row has more than the {count} cells of `{name}`");
            help = "remove an `&`, or end the row before with `\\\\`";
        }
        let mut cells = 1;
        let mut reported = false;
        for index in t.direct(start, end) {
            match t.all[index].mark {
                Mark::Tab => {
                    cells += 1;
                    if cells > count && !reported {
                        reported = true;
                        self.add("too-many-columns", index, message.clone()).help = help.to_owned();
                    }
                }
                Mark::Symbol if t.str(index) == "\\\\" => (cells, reported) = (1, false),
                Mark::Word => match t.word(index) {
                    Some("tabularnewline" | "cr") => (cells, reported) = (1, false),
                    Some("multicolumn" | "hdotsfor") => {
                        let span = t.argument(index).and_then(|group| t.between(group).trim().parse::<usize>().ok());
                        match span {
                            Some(span) => cells += span.saturating_sub(1),
                            None => return,
                        }
                        if cells > count && !reported {
                            reported = true;
                            self.add("too-many-columns", index, message.clone()).help = help.to_owned();
                        }
                    }
                    // A project command can contain cells.
                    Some(word) if (self.page.own)(word) => return,
                    _ => {}
                },
                _ => {}
            }
        }
    }

    fn blank_line(&mut self, index: usize) {
        let Some(around) = self.around.last() else { return };
        let mark = self.mark(around.token);
        if mark == Some(Mark::Word) {
            return self.blank_formula(index);
        }
        // This one reads an empty line without an error.
        let settings = around.owner != "sisetup"
            && mark == Some(Mark::Open)
            && known().commands(crate::hash::hash(around.owner.as_bytes())).next().is_some_and(|item| {
                let mut needed = item.arguments.iter().filter(|argument| !argument.optional);
                needed.next().is_some_and(|argument| argument.name == "options") && needed.next().is_none()
            });
        let bracket = mark == Some(Mark::Left);
        let (last, code) = (around.end, self.t.all[index].is(CODE));
        const SHORT: &[&str] = &[
            "textbf",
            "textit",
            "textsl",
            "textsc",
            "texttt",
            "textsf",
            "textrm",
            "textmd",
            "textup",
            "emph",
            "textcolor",
        ];
        if mark == Some(Mark::Open) && SHORT.contains(&around.owner) && !code && !(self.page.own)(around.owner) {
            let message = format!("TeX stops at an empty line in the argument of `\\{}`", around.owner);
            self.add("blank-line-in-argument", index, message);
            return;
        }
        if (settings || bracket) && !code && index < last {
            let blank = self.t.str(index);
            let new = format!("\n{}", &blank[blank.rfind(['\n', '\r']).map_or(0, |at| at + 1)..]);
            let found = self.add("blank-line-in-keyval", index, "TeX stops at an empty line in a list of settings");
            let edits = vec![(found.start, found.end, new)];
            *found = found.clone().edit("Remove the empty line", edits, true);
        }
    }

    /// An empty line in an environment that is a formula.
    fn blank_formula(&mut self, index: usize) {
        // The others may have one between two rows.
        const FORMULAS: &[&str] = &[
            "equation",
            "displaymath",
            "math",
            "align",
            "alignat",
            "flalign",
            "gather",
            "multline",
            "eqnarray",
            "split",
            "aligned",
            "gathered",
            "alignedat",
            "tikzcd",
        ];
        let Some(around) = self.around.last() else { return };
        let owner = around.owner;
        if !FORMULAS.contains(&owner.trim_end_matches('*')) || self.t.all[index].is(CODE) || (self.page.own)(owner) {
            return;
        }
        let blank = self.t.str(index);
        let new = format!("\n{}", &blank[blank.rfind(['\n', '\r']).map_or(0, |at| at + 1)..]);
        let found = self.add("blank-line-in-formula", index, format!("TeX stops at an empty line in `{owner}`"));
        let edits = vec![(found.start, found.end, new)];
        *found = found.clone().edit("Remove the empty line", edits, true);
    }

    fn script(&mut self, open: usize) {
        let t = self.t;
        let close = t.all[open].mate as usize;
        if close != open + 2 || t.all[open].is(CODE | NAME) || !t.all[open].is(MATH) {
            return;
        }
        let inside = t.str(open + 1);
        let next = t.all.get(close + 1).map(|token| token.mark);
        let single = match t.all[open + 1].mark {
            Mark::Text => inside.chars().count() == 1,
            Mark::Word => {
                let mut items = known().commands(crate::hash::hash(&inside.as_bytes()[1..]));
                items.next().is_some_and(|item| item.symbol) && next != Some(Mark::Text)
            }
            _ => false,
        };
        if single {
            let (a, b) = (t.all[open], t.all[close]);
            let edits = vec![(a.start, a.end, String::new()), (b.start, b.end, String::new())];
            let found = report("redundant-script-braces", (a.start, b.end), format!("`{inside}` needs no braces"));
            self.out.push(found.edit("Remove the braces", edits, true));
        }
    }

    fn quotes(&mut self, index: usize, quote: &mut Option<u32>) {
        let token = self.t.all[index];
        if classes(self.t.str(index)) & QUOTE == 0 || self.around.iter().any(|around| around.typed) {
            return;
        }
        for (at, _) in self.t.str(index).match_indices('"') {
            let place = token.start + at as u32;
            match quote.take() {
                None => *quote = Some(place),
                Some(first) => {
                    let edits = vec![(first, first + 1, "``".to_owned()), (place, place + 1, "''".to_owned())];
                    let message = "`\"` prints the closing quotation mark on both sides; use ``..''";
                    let found = report("straight-quotes", (first, first + 1), message);
                    let mut found = found.edit("Replace the quotation marks", edits, false);
                    found.end = place + 1;
                    self.out.push(found);
                }
            }
        }
    }

    fn text(&mut self, index: usize) {
        let t = self.t;
        let (token, word) = (t.all[index], t.str(index));
        let class = classes(word);
        // `\texttt{f(...)}` shows a program, where the dots are three.
        if class & DOT != 0
            && !self.around.iter().any(|around| around.typed)
            && let Some(at) = word.find("...")
        {
            let dots = word[at..].bytes().take_while(|&byte| byte == b'.').count();
            let start = token.start + at as u32;
            let rest = &word[at + dots..];
            // `{1,...,5}` is a list for a command, and `.....` a line to fill.
            // `f(x=...)` and `f(...)` are code, even in a sentence.
            let call = word[..at].ends_with('(') && at > 1 && rest.starts_with(')');
            if dots > 4 || word[..at].ends_with('=') || call || word[..at].ends_with(',') && rest.starts_with(',') {
                return;
            }
            // `\dots` eats a space, and a letter would become part of its name.
            let new = if dots == 4 {
                "\\dots."
            } else if rest.starts_with(|first: char| first.is_ascii_alphabetic())
                || rest.is_empty() && matches!(self.mark(index + 1), Some(Mark::Space | Mark::Line))
            {
                "\\dots{}"
            } else {
                "\\dots"
            };
            let found = report("ellipsis", (start, start + dots as u32), "`...` has the wrong spacing; use `\\dots`");
            self.out.push(found.replace(new, true));
        }
        let next = self.mark(index + 1);
        let after = |offset: usize| {
            let token = t.all.get(index + offset)?;
            (token.mark == Mark::Text).then(|| t.str(index + offset))
        };
        let bare = word.trim_start_matches(['(', '[']);
        if matches!(next, Some(Mark::Space | Mark::Tie))
            && bare.starts_with(|first: char| first.is_ascii_uppercase())
            && NUMBERED.contains(&bare)
            && let Some(number) = after(2)
        {
            let digits = number.trim_end_matches([')', ',', '.', ';', ':']);
            let is_number = digits.starts_with(|first: char| first.is_ascii_digit())
                && digits.split('.').all(|part| {
                    let part = part.trim_end_matches(|last: char| last.is_ascii_lowercase());
                    !part.is_empty() && part.len() < 4 && part.bytes().all(|byte| byte.is_ascii_digit())
                });
            // Chapter 3 of another book has no label here.
            if is_number && !matches!((digits == number, after(4)), (true, Some("of" | "in"))) {
                let end = t.all[index + 2].start + digits.len() as u32;
                let message = format!("`{bare} {digits}` is typed by hand; use `\\label` and `\\ref`");
                self.out.push(report("hard-coded-reference", (token.start, end), message));
            }
        }
        if self.page.wide && class & DOT != 0 && matches!(next, Some(Mark::Space)) {
            let lower = bare.to_ascii_lowercase();
            let short =
                matches!(lower.as_str(), "e.g." | "i.e." | "cf." | "vs." | "al." | "etc." | "resp." | "approx.");
            let follows = after(2).unwrap_or_default();
            let space = t.all[index + 1];
            if short && follows.starts_with(char::is_lowercase) {
                let message = format!("the space behind `{bare}` is as wide as after a sentence; use `\\ `");
                let found = report("abbreviation-spacing", (space.start, space.end), message);
                self.out.push(found.replace("\\ ", false));
            } else if let Some(name) = word.strip_suffix('.')
                && name.len() > 1
                && name.bytes().all(|byte| byte.is_ascii_uppercase())
                && follows.starts_with(char::is_uppercase)
            {
                let dot = token.end - 1;
                let message = format!("the space behind `{word}` is as narrow as inside of a sentence; use `\\@.`");
                self.out.push(report("abbreviation-spacing", (dot, dot + 1), message).replace("\\@.", false));
            }
        }
        if class & (DIGIT | CROSS) == DIGIT | CROSS {
            self.times(index);
        }
        if class & (DIGIT | DASH) == DIGIT | DASH {
            self.dashes(index);
        }
    }

    /// `640x200`
    fn times(&mut self, index: usize) {
        let (token, word) = (self.t.all[index], self.t.str(index));
        let bytes = word.as_bytes();
        for (at, _) in word.match_indices('x') {
            let before = bytes[..at].iter().rev().take_while(|byte| byte.is_ascii_digit()).count();
            let after = bytes[at + 1..].iter().take_while(|byte| byte.is_ascii_digit()).count();
            let start = at - before;
            let free = start == 0 || matches!(bytes[start - 1], b'(' | b'~' | b'=');
            let stop = bytes.get(at + 1 + after).is_none_or(|byte| byte.is_ascii_punctuation());
            if before > 0 && after > 0 && free && stop && &bytes[start..at] != b"0" {
                let place = token.start + at as u32;
                let new = if token.is(MATH) { "\\times " } else { "$\\times$" };
                let found = report("times-variable", (place, place + 1), "`x` between numbers; use `\\times`");
                self.out.push(found.replace(new, false));
                return;
            }
        }
    }

    fn dashes(&mut self, index: usize) {
        let (token, word) = (self.t.all[index], self.t.str(index));
        let word = word.trim_end_matches(['.', ',', ';', ':', ')']).trim_start_matches('(');
        let Some((from, to)) = word.split_once('-') else { return };
        let digits = |text: &str| (1..=4).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit());
        if digits(from) && digits(to) {
            let start = token.start + (self.t.str(index).find('-').unwrap_or_default()) as u32;
            let message = format!("`{word}` is a range; use `--`");
            self.out.push(report("dash-length", (start, start + 1), message).replace("--", false));
        }
    }

    fn formula(&mut self, index: usize) {
        let t = self.t;
        let (token, text) = (t.all[index], t.str(index));
        let class = classes(text);
        if class & DOT != 0
            && let Some(at) = text.find("...")
        {
            let before = text[..at].chars().next_back();
            let near = before.is_none_or(|last| "+-=<>*".contains(last))
                && (at > 0
                    || t.before(index).is_none_or(|before| {
                        t.all[before].mark != Mark::Text || t.str(before).ends_with(['+', '-', '=', '<', '>', '*'])
                    }));
            let new = if near && !text[..at].ends_with(',') { "\\cdots " } else { "\\ldots " };
            let start = token.start + at as u32;
            let found =
                report("ellipsis", (start, start + 3), "`...` has the wrong spacing; use `\\ldots` or `\\cdots`");
            self.out.push(found.replace(new, false));
        }
        if class & (DIGIT | CROSS) == DIGIT | CROSS {
            self.times(index);
        }
        if text.len() < 2 {
            return;
        }
        let scripted = index > 0 && self.mark(index - 1) == Some(Mark::Script);
        let wordy = self.around.iter().any(|around| {
            WORDS.contains(&around.owner)
                || self.mark(around.token) == Some(Mark::Open) && (self.page.own)(around.owner)
                || around.token > 0
                    && self.mark(around.token) == Some(Mark::Open)
                    && self.mark(around.token - 1) == Some(Mark::Script)
        });
        if scripted || wordy {
            return;
        }
        let mut at = 0;
        let other = |letter: char| !letter.is_ascii_alphabetic();
        for piece in text.split_inclusive(other) {
            let word = piece.trim_end_matches(other);
            if (2..=6).contains(&word.len()) && OPERATORS.contains(&word) {
                let start = token.start + at as u32;
                let end = start + word.len() as u32;
                let message = format!("`{word}` prints as a product of letters; use `\\{word}`");
                self.out.push(report("math-operator-name", (start, end), message).replace(format!("\\{word}"), false));
            }
            at += piece.len();
        }
    }
}

const DOT: u8 = 1;
const DIGIT: u8 = 2;
const CROSS: u8 = 4;
const DASH: u8 = 8;
const QUOTE: u8 = 16;

/// What a word contains, so that most words need no closer look.
fn classes(word: &str) -> u8 {
    const CLASS: [u8; 256] = {
        let mut table = [0; 256];
        table[b'.' as usize] = DOT;
        table[b'x' as usize] = CROSS;
        table[b'-' as usize] = DASH;
        table[b'"' as usize] = QUOTE;
        let mut digit = b'0';
        while digit <= b'9' {
            table[digit as usize] = DIGIT;
            digit += 1;
        }
        table
    };
    word.bytes().fold(0, |all, byte| all | CLASS[usize::from(byte)])
}

/// Gives the table around an offset one more column.
pub fn new_column(t: &Tokens, offset: usize) -> Option<Vec<(u32, u32, String)>> {
    let around = (0..t.all.len()).take_while(|&index| t.all[index].start as usize <= offset).filter(|&index| {
        let mate = t.all[index].mate;
        mate != NONE
            && t.all[mate as usize].end as usize >= offset
            && matches!(t.environment(index), Some("tabular" | "tabular*" | "array" | "tabularx" | "longtable"))
    });
    let begin = around.last()?;
    let end = t.all[begin].mate as usize;
    let mut groups = t.groups(begin);
    groups.next();
    let columns = groups.filter(|&(open, _)| t.all[open].mark == Mark::Open).last()?;
    let spec = t.between(columns);
    let (count, last) = read_columns(spec)?;
    let line = spec[last..].trim_start().starts_with('|');
    let place = t.all[columns.0].end + last as u32;
    let mut edits = vec![(place, place, if line { "|c" } else { "c" }.to_owned())];
    let mut cells = 1;
    for index in t.direct(columns.1 + 1, end + 1) {
        let ends = index == end || t.str(index) == "\\\\" || matches!(t.word(index), Some("tabularnewline" | "cr"));
        match t.word(index) {
            _ if t.all[index].mark == Mark::Tab => cells += 1,
            Some("multicolumn") => {
                cells += t.between(t.argument(index)?).trim().parse::<usize>().ok()?.saturating_sub(1)
            }
            _ => {}
        }
        if ends {
            // A shorter row may stay short. What follows the last row are lines.
            let last = t.before(index).filter(|_| cells == count && (index != end || cells > 1));
            if let Some(last) = last {
                edits.push((t.all[last].end, t.all[last].end, " &".to_owned()));
            }
            cells = 1;
        }
    }
    Some(edits)
}

/// The number of columns in `{l|p{3cm}*{2}{c}}` and where the last one ends, or
/// `None` if the project or a package defined some of them.
pub(crate) fn read_columns(spec: &str) -> Option<(usize, usize)> {
    let (mut count, mut end) = (0, 0);
    let mut rest = spec;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        match letter {
            ' ' | '\n' | '\t' | '\r' | '|' | ':' => {}
            'l' | 'c' | 'r' | 'X' => count += 1,
            'p' | 'm' | 'b' | 'w' | 'W' => {
                count += 1;
                rest = group(rest.trim_start())?.1;
                if matches!(letter, 'w' | 'W') {
                    rest = group(rest.trim_start())?.1;
                }
            }
            '@' | '!' | '>' => rest = group(rest.trim_start())?.1,
            '<' => {
                rest = group(rest.trim_start())?.1;
                end = spec.len() - rest.len();
            }
            '*' => {
                let (times, after) = group(rest.trim_start())?;
                let (columns, after) = group(after.trim_start())?;
                count += times.trim().parse::<usize>().ok()?.min(1000) * read_columns(columns)?.0;
                rest = after;
            }
            _ => return None,
        }
        if letter.is_ascii_alphabetic() || letter == '*' {
            end = spec.len() - rest.len();
        }
    }
    Some((count, end))
}

/// Checks that need the headings of one file.
pub fn headings(scan: &Scan) -> Vec<Diagnostic> {
    const NAMES: [&str; 5] = ["part", "chapter", "section", "subsection", "subsubsection"];
    let mut out = Vec::new();
    let mut last: Option<u8> = None;
    let sections = scan.facts.iter().filter(|fact| fact.kind == Kind::Section && fact.level <= 4);
    let chapters = scan.facts.iter().any(|fact| fact.kind == Kind::Section && fact.level == 1);
    for fact in sections {
        if let Some(last) = last
            && fact.level > last + 1
            && !(last == 0 && fact.level == 2 && !chapters)
        {
            let message =
                format!("`\\{}` right below `\\{}` skips a level", NAMES[fact.level as usize], NAMES[last as usize]);
            out.push(report("sectioning-level-jump", (fact.start, fact.end), message));
        }
        last = Some(fact.level);
    }
    out
}

/// Where conditions are. Only one of two loads may happen there.
fn conditions(text: &str, scan: &Scan) -> Vec<(usize, usize)> {
    let (mut open, mut out) = (Vec::new(), Vec::new());
    let (mut names, mut last) = (0, 0);
    for (&at, &len) in scan.uses.at.iter().zip(&scan.uses.len) {
        let (from, end) = (at as usize, at as usize + 1 + usize::from(len));
        let word = &text[from + 1..end];
        // `\newif\ifa` and `\let\ifa=\ifb` only name them.
        let is_name = names > 0 && text[last..from].bytes().all(|byte| byte == b'=' || byte.is_ascii_whitespace());
        names = match word {
            _ if is_name => names - 1,
            "newif" => 1,
            "let" => 2,
            _ => 0,
        };
        last = end;
        if is_name || word == "iff" {
            continue;
        }
        if word == "fi" {
            out.extend(open.pop().map(|(start, _)| (start, from)));
        } else if word.starts_with("if") {
            open.push((from, end));
        }
    }
    // `\iftoggle{a}{b}{c}` has arguments and no `\fi`.
    open.retain(|&(_, end)| !text[end..].trim_start().starts_with('{'));
    out.extend(open.into_iter().map(|(from, _)| (from, text.len())));
    out
}

/// Whether braces are open at the end of a text.
fn is_open(text: &str) -> bool {
    let (mut depth, mut escaped, mut comment) = (0i32, false, false);
    for byte in text.bytes() {
        match byte {
            _ if comment => comment = byte != b'\n',
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'%' => comment = true,
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
    }
    depth > 0
}

/// Packages that one file loads twice, apart from those in conditions, in
/// definitions and in the arguments of commands.
pub fn packages(text: &str, scan: &Scan) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut seen: HashMap<u64, &Fact> = HashMap::new();
    let conditions = LazyCell::new(|| conditions(text, scan));
    let certain = |fact: &Fact| {
        let at = fact.from as usize;
        !conditions.iter().any(|&(from, to)| from < at && at < to) && !is_open(&text[..at])
    };
    for fact in scan.facts.iter().filter(|fact| fact.kind == Kind::Package) {
        let first = *seen.entry(fact.hash).or_insert(fact);
        if first.start != fact.start && certain(first) && certain(fact) {
            let name = &text[fact.start as usize..fact.end as usize];
            let message = format!("`{name}` is loaded twice");
            out.push(report("duplicate-package", (fact.start, fact.end), message));
        }
    }
    out
}
