//! What commands and environments of a project do to the text behind them, as
//! far as their definitions tell. `mistakes.rs` relies on it: whoever cannot
//! follow a definition cannot say what TeX does behind it.
use crate::hash::hash;
use crate::known::{Nature, known};
use crate::project::{FileId, FileKind, Project, Space};
use std::cell::RefCell;
use std::collections::HashMap;

/// What a command does to the text behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effect {
    /// Nothing: it prints or sets something.
    None,
    /// It may start or end a formula, which ends with the paragraph.
    Paragraph,
    /// It may begin or end anything.
    Rest,
}

/// Commands that can do anything in the definition of another one.
const MAKERS: &[&str] = &[
    "aftergroup",
    "afterassignment",
    "begingroup",
    "bgroup",
    "catcode",
    "def",
    "edef",
    "egroup",
    "endgroup",
    "everymath",
    "everypar",
    "gdef",
    "let",
    "lccode",
    "newcommand",
    "renewcommand",
    "scantokens",
    "xdef",
];

/// Commands behind which something else can follow than text.
const TRICKS: &[&str] = &[
    "char",
    "csname",
    "detokenize",
    "else",
    "expandafter",
    "fi",
    "futurelet",
    "input",
    "mathcode",
    "message",
    "obeylines",
    "or",
    "special",
    "string",
    "write",
];

pub(crate) struct Effects<'a> {
    project: &'a Project,
    id: FileId,
    commands: RefCell<HashMap<String, Effect>>,
    environments: RefCell<HashMap<String, Option<Nature>>>,
}

/// The effect of a command of LaTeX itself.
fn builtin(name: &str) -> Effect {
    match name {
        "halign" | "ialign" | "valign" | "settabs" => Effect::Rest,
        _ if TRICKS.contains(&name) || name.starts_with("if") && name != "iff" => Effect::Paragraph,
        _ => Effect::None,
    }
}

impl<'a> Effects<'a> {
    pub(crate) fn new(project: &'a Project, id: FileId) -> Self {
        Self { project, id, commands: RefCell::default(), environments: RefCell::default() }
    }

    pub(crate) fn command(&self, name: &str) -> Effect {
        self.command_in(name, 0)
    }

    fn command_in(&self, name: &str, depth: usize) -> Effect {
        if let Some(&found) = self.commands.borrow().get(name) {
            return found;
        }
        let key = hash(name.as_bytes());
        let is_usual = known().commands(key).any(|item| self.project.loads(self.id, item.package));
        let mut own = self.project.definitions(Space::Macro, key, self.id).peekable();
        let found = if own.peek().is_some() {
            own.map(|(id, fact)| {
                let file = self.project.file(id).expect("a file with definitions");
                match file.text.get(fact.end as usize..fact.to as usize) {
                    // A style changes how `\\section` looks, and not what it is.
                    _ if file.kind == FileKind::Package && is_usual => builtin(name),
                    Some(body) if file.kind == FileKind::Package => program(body).min(self.text(body, depth)),
                    Some(_) if depth >= 4 => Effect::Rest,
                    // Some people write their style into the document.
                    Some(body) if is_program(body) && is_usual => builtin(name),
                    Some(body) if is_program(body) => program(body),
                    Some(body) => self.text(body, depth),
                    None => Effect::Rest,
                }
            })
            .max()
            .unwrap_or(Effect::Rest)
        } else if is_usual {
            builtin(name)
        } else {
            // Packages have commands that start a formula, but hardly any that
            // begin an environment.
            Effect::Paragraph
        };
        self.commands.borrow_mut().insert(name.to_owned(), found);
        found
    }

    /// The effect of the text of a definition.
    fn text(&self, body: &str, depth: usize) -> Effect {
        let count = |sign: &str| body.matches(sign).count();
        if has_half(body) || is_program(body) {
            return Effect::Rest;
        }
        // `$#1$` is a whole formula, and `$` alone is half of one.
        let dollars = count("$") - count("\\$");
        let mut out = if dollars % 2 == 0 { Effect::None } else { Effect::Paragraph };
        for name in words(body) {
            let effect = match name {
                "begin" | "end" => Effect::None,
                _ if MAKERS.contains(&name) => Effect::Rest,
                _ => self.command_in(name, depth + 1),
            };
            out = out.max(effect);
        }
        out
    }

    /// What is in an environment, or `None` if nobody can tell.
    pub(crate) fn environment(&self, name: &str) -> Option<Nature> {
        if let Some(&found) = self.environments.borrow().get(name) {
            return found;
        }
        let found = self.nature(name);
        self.environments.borrow_mut().insert(name.to_owned(), found);
        found
    }

    fn nature(&self, name: &str) -> Option<Nature> {
        let key = hash(name.as_bytes());
        let mut own = self.project.definitions(Space::Environment, key, self.id).peekable();
        let mut items = known().environments(key).filter(|item| self.project.loads(self.id, item.package));
        let usual = items.next().and_then(|item| item.nature);
        let usual = usual.filter(|_| items.all(|item| item.nature == usual));
        let of_package = |id| self.project.file(id).is_some_and(|file| file.kind == FileKind::Package);
        if own.peek().is_some() {
            // A style changes how `figure` looks, and not what it is.
            let mut all = own.map(|(id, fact)| {
                if self.is_text(id, fact.from, fact.to) { Some(Nature::Text) } else { usual.filter(|_| of_package(id)) }
            });
            let first = all.next()??;
            return all.all(|nature| nature == Some(first)).then_some(first);
        }
        if !self.project.defining(Space::Macro, key, self.id).all(of_package) {
            return None;
        }
        usual
    }

    /// Whether a definition certainly makes an environment with text.
    fn is_text(&self, id: FileId, from: u32, to: u32) -> bool {
        let file = self.project.file(id).expect("a file with definitions");
        let Some(source) = file.text.get(from as usize..to as usize) else { return false };
        let maker = words(source).next().unwrap_or_default();
        if matches!(maker, "newtheorem" | "spnewtheorem" | "declaretheorem") {
            return true;
        }
        let Some(brace) = source.find('}') else { return false };
        let body = &source[brace..];
        let mut begins = body.split("\\begin{").skip(1).map(|rest| rest.split('}').next().unwrap_or_default());
        matches!(maker, "newenvironment" | "renewenvironment")
            && begins.all(|name| known().nature(hash(name.as_bytes())) == Some(Nature::Text))
            && self.text(body, 1) != Effect::Rest
            && !body.contains(['$', '&'])
    }

    /// The definitions of a command, without its name.
    fn bodies(&self, name: &str) -> Vec<&'a str> {
        let project = self.project;
        let facts = project.definitions(Space::Macro, hash(name.as_bytes()), self.id);
        facts.filter_map(|(id, fact)| project.file(id)?.text.get(fact.end as usize..fact.to as usize)).collect()
    }

    /// Whether a command may print a bracket.
    pub(crate) fn has_bracket(&self, name: &str) -> bool {
        self.bodies(name).iter().any(|body| body.contains(['(', ')']))
    }

    /// Whether a command has no arguments and certainly ends with text, so that
    /// TeX drops the space behind it.
    pub(crate) fn prints(&self, name: &str) -> bool {
        let is_text = |body: &&str| {
            // `\newcommand{\name}{..}` or `\def\name{..}`
            let body = body.trim_start().trim_start_matches('}').trim_start();
            let Some(inner) = body.strip_prefix('{').and_then(|body| body.trim_end().strip_suffix('}')) else {
                return false;
            };
            const STYLES: &[&str] =
                &["textbf", "textit", "textsc", "texttt", "textsf", "textrm", "emph", "mbox", "ensuremath"];
            let inner = inner.trim_end();
            if inner.contains(['#', '%']) {
                return false;
            }
            if let Some(formula) = inner.strip_prefix('$') {
                return formula.strip_suffix('$').is_some_and(|formula| !formula.is_empty() && !formula.contains('$'));
            }
            let words: Vec<&str> = words(inner).collect();
            let styled = inner.starts_with('\\') && words.len() == 1 && inner.ends_with('}') && !inner.ends_with("{}");
            let ends = inner.ends_with(|last: char| last.is_alphanumeric() || last == '.') && !is_open(inner);
            words.iter().all(|word| STYLES.contains(word)) && (ends || styled)
        };
        let bodies = self.bodies(name);
        !bodies.is_empty() && bodies.iter().all(is_text)
    }

    /// Whether a package may have made a command that works outside of formulas
    /// as well, as `alphabeta` does with `\\alpha`.
    pub(crate) fn is_remade(&self, name: &str) -> bool {
        /// Those that define some of the usual commands as usual.
        const USUAL: &[&str] = &[
            "amsmath.sty",
            "amsopn.sty",
            "amsbsy.sty",
            "amsgen.sty",
            "amstext.sty",
            "amsfonts.sty",
            "amssymb.sty",
            "mathtools.sty",
            "bm.sty",
            "latexsym.sty",
            // Only in the bookmarks of `hyperref`.
            "psdextra.def",
        ];
        const MAKERS: &[&str] = &[
            "alphabeta",
            "textalpha",
            "hep-math-font",
            "pm-isomath",
            "chemist",
            "chemtimes",
            "breqn",
            "flexisym",
            "oz",
        ];
        MAKERS.iter().any(|package| self.project.loads(self.id, package))
            || self.project.reaches(self.id).any(|reach| {
                reach.find_all(name, false).any(|(file, _)| {
                    let file = file.file_name();
                    !USUAL.contains(&file) && !file.ends_with(".ltx") && !file.ends_with(".code.tex")
                })
            })
    }

    /// Whether something can have made a letter a type of column.
    pub(crate) fn has_column(&self, letter: char) -> bool {
        /// Files that define types, and which. `X` only works in `tabularx`.
        const TYPES: &[(&str, &str)] = &[
            ("array.sty", ""),
            ("tabularx.sty", ""),
            ("siunitx.sty", "Ss"),
            ("siunitx-v2.sty", "SsC"),
            ("dcolumn.sty", "D"),
            ("tabulary.sty", "LCRJ"),
            ("numprint.sty", "nN"),
            ("ctable.sty", "XY"),
            ("revtex4-2.cls", "d"),
            ("revtex4-1.cls", "d"),
            ("revtex4.cls", "d"),
            ("mnras.cls", "d.,"),
        ];
        const MAKERS: &[&str] = &["newcolumntype", "NewColumnType"];
        let project = self.project;
        let but = TYPES.iter().map(|(file, _)| *file).collect::<Vec<_>>();
        let loads = |file: &str| project.loads(self.id, &file[..file.len() - 4]);
        let files = project.siblings(self.id).into_iter().chain([self.id]);
        let own = files.filter_map(|id| project.file(id)).any(|file| {
            let made = MAKERS.iter().flat_map(|name| file.text.split(name).skip(1));
            // `\newcolumntype{L}` or `\newcolumntype L`. Anything else is made by
            // a program.
            made.map(|rest| rest.trim_start_matches(['s', '{', ' ']))
                .any(|rest| rest.starts_with(|made: char| made == letter || !made.is_alphanumeric()))
        });
        let used = |name: &&str| {
            let word = hash(name.as_bytes()) as u32;
            project.reaches(self.id).any(|reach| reach.others_mention(word, &but))
        };
        TYPES.iter().any(|(file, types)| types.contains(letter) && loads(file))
            || own
            || MAKERS.iter().any(used)
            || project.is_own("NC@list", self.id)
    }

    /// Whether a word is anywhere in the documents.
    pub(crate) fn mentions(&self, word: &str) -> bool {
        let mut files = self.project.siblings(self.id).into_iter().chain([self.id]);
        files.any(|id| self.project.file(id).is_some_and(|file| file.text.contains(word)))
    }

    /// Whether everything that the documents load was found and read.
    pub(crate) fn sees_all(&self) -> bool {
        let documents = self.project.documents(self.id);
        !self.project.is_reading()
            && !documents.is_empty()
            && documents.iter().all(|&document| {
                let document = &self.project.documents[document as usize];
                document.has_class && !document.lacking && !document.incomplete
            })
    }

    /// Whether `_` and its relatives may have another meaning than usual.
    pub(crate) fn changes_characters(&self) -> bool {
        const SIGNS: [&str; 4] = ["MakeShortVerb", "DefineShortVerb", "lstMakeShortInline", "activate"];
        let words = SIGNS.map(|name| hash(name.as_bytes()) as u32);
        let changes = |rest: &str| {
            // `\catcode`\@=11` is all that most people do with it.
            let sign = rest.trim_start().strip_prefix('`').map(|rest| rest.trim_start_matches('\\'));
            sign.is_none_or(|rest| !rest.starts_with(['@', ':', '"', '*', '!']))
        };
        let files = self.project.siblings(self.id).into_iter().chain([self.id]);
        files.filter_map(|id| self.project.file(id)).any(|file| {
            file.scan.uses.hash.iter().any(|word| words.contains(word))
                || file.text.split("\\catcode").skip(1).any(changes)
        })
    }
}

/// Whether a text ends with the name of a command.
fn is_open(text: &str) -> bool {
    let rest = text.trim_end_matches(|letter: char| letter.is_ascii_alphabetic());
    rest.ends_with('\\')
}

/// The effect of a definition that only programmers understand. One that begins
/// something without its end does so for others.
fn program(body: &str) -> Effect {
    let halign = words(body).any(|name| name == "halign");
    if halign || has_half(body) || body.contains("$$") { Effect::Rest } else { Effect::Paragraph }
}

/// Whether a formula or an environment begins or ends elsewhere.
fn has_half(body: &str) -> bool {
    let count = |sign: &str| body.matches(sign).count();
    let words = |word: &str| words(body).filter(|name| *name == word).count();
    words("begin") != words("end") || count("\\[") != count("\\]") || count("\\(") != count("\\)")
}

/// Whether a definition has commands with `@`, `_` or `:` in their names.
fn is_program(body: &str) -> bool {
    let names = body.split('\\').skip(1);
    names.map(|rest| rest.trim_start_matches(|letter: char| letter.is_ascii_alphabetic())).any(|rest| {
        let mut letters = rest.chars();
        match letters.next() {
            Some('@') => true,
            // `\x_1` is a formula, and `\tl_set:Nn` is a command.
            Some('_' | ':') => letters.next().is_some_and(|next| next.is_ascii_alphabetic()) && rest.contains(':'),
            _ => false,
        }
    })
}

/// The names of the commands in a text.
fn words(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        loop {
            rest = &rest[rest.find('\\')? + 1..];
            let length = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
            let (name, after) = rest.split_at(length);
            rest = after;
            if !name.is_empty() {
                return Some(name);
            }
            // `\\begin` is a line end and a word.
            let mut letters = rest.chars();
            letters.next();
            rest = letters.as_str();
        }
    })
}
