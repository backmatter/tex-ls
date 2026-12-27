//! `tex-ls.toml`. Mistakes in it are reported where they are, and everything
//! that is right still applies.
use crate::commands::{Role, table};
use crate::hash::hash;
use crate::known::{Nature, known};
use crate::project::Space;
use crate::rules::{Rule, named};
use crate::scan::{Kind, Wrapper};
use crate::tokens::Natures;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;
use toml::Spanned;
use toml::de::{DeTable, DeValue};

pub const FILE_NAME: &str = "tex-ls.toml";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wrap {
    /// Lines stay as they are.
    #[default]
    Preserve,
    /// Fills lines.
    Reflow,
    /// Fills lines, but keeps line ends where they are good enough.
    Stable,
    /// One sentence per line.
    Sentence,
    /// Like `Sentence`, and line ends stay.
    Semantic,
}

impl Wrap {
    pub const NAMES: [(&str, Self); 5] = [
        ("preserve", Self::Preserve),
        ("reflow", Self::Reflow),
        ("stable", Self::Stable),
        ("sentence", Self::Sentence),
        ("semantic", Self::Semantic),
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemIndent {
    #[default]
    Hang,
    Indent,
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MathWrap {
    #[default]
    Auto,
    Preserve,
    SingleLine,
    Break,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnding {
    #[default]
    Auto,
    Lf,
    Crlf,
    Native,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Format {
    pub line_width: Option<usize>,
    pub indent_width: Option<usize>,
    pub item_indent: ItemIndent,
    pub wrap: Option<Wrap>,
    pub math_wrap: MathWrap,
    pub line_ending: LineEnding,
    pub lang: Option<String>,
    pub abbreviations: BTreeMap<String, Vec<String>>,
}

impl Format {
    pub fn width(&self) -> usize {
        self.line_width.unwrap_or(80)
    }

    pub fn indent(&self) -> usize {
        self.indent_width.unwrap_or(2)
    }

    /// Changes what the lines of a `[format]` table name.
    pub fn change(&mut self, lines: &str) -> Result<(), String> {
        let text = format!("[format]\n{lines}");
        let table = DeTable::parse(&text).map_err(|error| error.message().to_owned())?;
        let mut read = Reader(Vec::new());
        read.format(&table.get_ref()["format"], self);
        match read.0.into_iter().next() {
            Some((place, message)) => Err(format!("{}: {message}", &text[place])),
            None => Ok(()),
        }
    }

    /// Whoever sets a width wants lines of that width.
    pub fn wrap(&self) -> Wrap {
        self.wrap.unwrap_or(match self.line_width {
            Some(_) => Wrap::Reflow,
            None => Wrap::Preserve,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Build {
    pub root: Option<String>,
    /// Where the settings name it.
    pub root_place: Range<usize>,
    pub aux_dir: Option<String>,
    pub pdf_dir: Option<String>,
    pub pdf_filename: Option<String>,
    pub job_name: Option<String>,
}

/// Which messages of the compiler are shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct External {
    pub compiler: bool,
    pub severities: Vec<String>,
}

impl Default for External {
    fn default() -> Self {
        Self { compiler: true, severities: ["error", "warning", "information"].map(str::to_owned).to_vec() }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    /// Where relative paths start.
    pub folder: PathBuf,
    /// The file, and what is in it.
    pub source: PathBuf,
    pub text: String,
    pub exclude: Vec<String>,
    pub format: Format,
    pub select: Option<Vec<&'static str>>,
    /// Rules that run on top of those.
    pub extend_select: Vec<&'static str>,
    pub ignore: Vec<&'static str>,
    pub external: External,
    pub build: Build,
    /// Commands and environments that act like known ones.
    pub wrappers: Vec<Wrapper>,
    pub natures: Natures,
    /// Keys and their values, by command or by `package:name`.
    pub options: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    pub mistakes: Vec<(Range<usize>, String)>,
}

impl Config {
    pub fn runs(&self, rule: &Rule) -> bool {
        let chosen = match &self.select {
            Some(select) => select.contains(&rule.id),
            None => rule.on,
        };
        (chosen || self.extend_select.contains(&rule.id)) && !self.ignore.contains(&rule.id)
    }

    pub fn parse(text: &str, folder: PathBuf) -> Self {
        let mut out = Self { folder, text: text.to_owned(), ..Self::default() };
        let (table, errors) = DeTable::parse_recoverable(text);
        for error in errors {
            let place = error.span().unwrap_or(0..0);
            out.mistakes.push((place, error.message().to_owned()));
        }
        let mut read = Reader(std::mem::take(&mut out.mistakes));
        for (key, value) in table.get_ref() {
            match key.get_ref().as_ref() {
                "exclude" | "extend-exclude" => out.exclude.extend(read.strings(value)),
                "format" => read.format(value, &mut out.format),
                "lint" => read.lint(value, &mut out),
                "build" => {
                    let build = &mut out.build;
                    for (key, value) in read.table(value) {
                        let place = match key.get_ref().as_ref() {
                            "root" => {
                                build.root_place = value.span();
                                &mut build.root
                            }
                            "aux-dir" => &mut build.aux_dir,
                            "pdf-dir" => &mut build.pdf_dir,
                            "pdf-filename" => &mut build.pdf_filename,
                            "job-name" => &mut build.job_name,
                            _ => {
                                read.unknown(key);
                                continue;
                            }
                        };
                        *place = read.string(value).map(str::to_owned);
                    }
                }
                "commands" => {
                    for (name, value) in read.table(value) {
                        out.wrappers.extend(read.command(name, value));
                    }
                }
                "environments" => {
                    for (name, value) in read.table(value) {
                        read.environment(name, value, &mut out);
                    }
                }
                "options" => {
                    for (name, value) in read.table(value) {
                        let keys = read.table(value);
                        let keys = keys.map(|(key, value)| (key.get_ref().to_string(), read.strings(value))).collect();
                        out.options.insert(name.get_ref().to_string(), keys);
                    }
                }
                // What is left of a line that is no TOML has been reported.
                "" if !read.0.is_empty() => {}
                _ => read.unknown(key),
            }
        }
        out.mistakes = read.0;
        out.mistakes.sort_by_key(|(place, _)| place.start);
        out
    }
}

struct Reader(Vec<(Range<usize>, String)>);

type Key<'a> = Spanned<std::borrow::Cow<'a, str>>;
type Value<'a> = Spanned<DeValue<'a>>;

impl Reader {
    fn wrong(&mut self, place: Range<usize>, message: impl Into<String>) {
        self.0.push((place, message.into()));
    }

    fn unknown(&mut self, key: &Key) {
        self.wrong(key.span(), format!("unknown key `{}`", key.get_ref()));
    }

    fn string<'a>(&mut self, value: &'a Value) -> Option<&'a str> {
        let found = value.get_ref().as_str();
        if found.is_none() {
            self.wrong(value.span(), "expected a string");
        }
        found
    }

    fn table<'a, 'b>(
        &mut self,
        value: &'b Value<'a>,
    ) -> impl Iterator<Item = (&'b Key<'a>, &'b Value<'a>)> + use<'a, 'b> {
        let found = value.get_ref().as_table();
        if found.is_none() {
            self.wrong(value.span(), "expected a table");
        }
        found.into_iter().flatten()
    }

    fn strings(&mut self, value: &Value) -> Vec<String> {
        let Some(items) = value.get_ref().as_array() else {
            self.wrong(value.span(), "expected a list of strings");
            return Vec::new();
        };
        let items = items.iter();
        items.filter_map(|item| self.string(item).map(str::to_owned)).collect()
    }

    fn number(&mut self, value: &Value) -> Option<usize> {
        let found = value.get_ref().as_integer();
        let found = found.and_then(|number| number.as_str().parse().ok());
        let found = found.filter(|number| (1..=1000).contains(number));
        if found.is_none() {
            self.wrong(value.span(), "expected a number from 1 to 1000");
        }
        found
    }

    fn choice<T: Copy>(&mut self, value: &Value, choices: &[(&str, T)]) -> Option<T> {
        let word = self.string(value)?;
        let found = choices.iter().find(|(name, _)| *name == word);
        if found.is_none() {
            let names: Vec<String> = choices.iter().map(|(name, _)| format!("`{name}`")).collect();
            self.wrong(value.span(), format!("expected one of {}", names.join(", ")));
        }
        found.map(|(_, choice)| *choice)
    }

    fn rules(&mut self, value: &Value) -> Vec<&'static str> {
        let Some(items) = value.get_ref().as_array() else {
            self.wrong(value.span(), "expected a list of rules");
            return Vec::new();
        };
        let mut out = Vec::new();
        for item in items.iter() {
            let Some(name) = self.string(item) else {
                continue;
            };
            let rules = named(name);
            if rules.is_empty() {
                self.wrong(item.span(), format!("there is no rule `{name}`"));
            }
            out.extend(rules.iter().map(|rule| rule.id));
        }
        out
    }

    fn format(&mut self, value: &Value, out: &mut Format) {
        for (key, value) in self.table(value) {
            match key.get_ref().as_ref() {
                "line-width" => out.line_width = self.number(value),
                "indent-width" => out.indent_width = self.number(value),
                "item-indent" => {
                    let choices =
                        [("hang", ItemIndent::Hang), ("indent", ItemIndent::Indent), ("none", ItemIndent::None)];
                    out.item_indent = self.choice(value, &choices).unwrap_or_default();
                }
                "wrap" => out.wrap = self.choice(value, &Wrap::NAMES),
                "math-wrap" => {
                    let choices = [
                        ("auto", MathWrap::Auto),
                        ("preserve", MathWrap::Preserve),
                        ("single-line", MathWrap::SingleLine),
                        ("break", MathWrap::Break),
                    ];
                    out.math_wrap = self.choice(value, &choices).unwrap_or_default();
                }
                "line-ending" => {
                    let choices = [
                        ("auto", LineEnding::Auto),
                        ("lf", LineEnding::Lf),
                        ("crlf", LineEnding::Crlf),
                        ("native", LineEnding::Native),
                    ];
                    out.line_ending = self.choice(value, &choices).unwrap_or_default();
                }
                "lang" => out.lang = self.string(value).map(str::to_owned),
                "no-break-abbreviations" => {
                    let table = self.table(value);
                    out.abbreviations =
                        table.map(|(language, value)| (language.get_ref().to_string(), self.strings(value))).collect();
                }
                _ => self.unknown(key),
            }
        }
    }

    fn lint(&mut self, value: &Value, out: &mut Config) {
        for (key, value) in self.table(value) {
            match key.get_ref().as_ref() {
                "select" => out.select = Some(self.rules(value)),
                "extend-select" => out.extend_select = self.rules(value),
                "ignore" => out.ignore = self.rules(value),
                "external" => {
                    for (key, value) in self.table(value) {
                        match key.get_ref().as_ref() {
                            "sources" => {
                                let sources = self.strings(value);
                                out.external.compiler = sources.iter().any(|source| source == "compiler");
                            }
                            "severities" => out.external.severities = self.strings(value),
                            _ => self.unknown(key),
                        }
                    }
                }
                _ => self.unknown(key),
            }
        }
    }

    fn command(&mut self, name: &Key, value: &Value) -> Option<Wrapper> {
        let (mut like, mut group, mut prefix) = (None, None, String::new());
        for (key, value) in self.table(value) {
            match key.get_ref().as_ref() {
                "like" => like = self.string(value).map(|word| (word, value.span())),
                "argument-index" => {
                    let found = value.get_ref().as_integer();
                    group = found.and_then(|number| number.as_str().parse().ok());
                    if group.is_none() {
                        self.wrong(value.span(), "expected a number from 0 to 255");
                    }
                }
                "prefix" => prefix = self.string(value).unwrap_or_default().to_owned(),
                _ => self.unknown(key),
            }
        }
        let Some((like, place)) = like else {
            self.wrong(name.span(), "`like` is missing");
            return None;
        };
        let like = like.trim_start_matches('\\');
        let (kind, list) = match table().role(hash(like.as_bytes())) {
            Some(Role::Label) => (Kind::Label, false),
            Some(Role::Ref) => (Kind::Ref, false),
            Some(Role::RefList) => (Kind::Ref, true),
            Some(Role::Cite) => (Kind::Cite, true),
            Some(Role::Term) => (Kind::Term, false),
            Some(Role::Gloss) => (Kind::Gloss, false),
            _ => {
                let message = format!("`{like}` neither defines nor uses a name");
                self.wrong(place, message);
                return None;
            }
        };
        let name = name.get_ref().trim_start_matches('\\');
        Some(Wrapper {
            macro_hash: hash(name.as_bytes()),
            group: group.unwrap_or_default(),
            kind,
            level: 0,
            list,
            prefix,
            suffix: String::new(),
        })
    }

    fn environment(&mut self, name: &Key, value: &Value, out: &mut Config) {
        let name = name.get_ref().to_string();
        for (key, value) in self.table(value) {
            match key.get_ref().as_ref() {
                "like" => {
                    let Some(like) = self.string(value) else {
                        continue;
                    };
                    let Some(nature) = known().nature(hash(like.as_bytes())) else {
                        self.wrong(value.span(), format!("there is no environment `{like}`"));
                        continue;
                    };
                    out.natures.insert(hash(name.as_bytes()), nature);
                    if nature == Nature::Raw {
                        out.wrappers.push(Wrapper::raw(name.as_bytes()));
                    }
                }
                "begin" | "end" => {
                    for command in self.strings(value) {
                        let command = command.trim_start_matches('\\');
                        if command.is_empty() || !command.bytes().all(|byte| byte.is_ascii_alphabetic()) {
                            self.wrong(value.span(), format!("`\\{command}` is not a command"));
                            continue;
                        }
                        out.wrappers.push(Wrapper {
                            macro_hash: hash(command.as_bytes()),
                            kind: if key.get_ref() == "begin" { Kind::Begin } else { Kind::End },
                            prefix: name.clone(),
                            ..Wrapper::raw(b"")
                        });
                    }
                }
                _ => self.unknown(key),
            }
        }
    }
}

impl Wrapper {
    /// An environment whose body TeX does not read, for all files of a project.
    pub fn raw(name: &[u8]) -> Self {
        Self {
            macro_hash: Space::Environment.key(hash(name)),
            group: 0,
            kind: Kind::EnvDef,
            level: 0,
            list: false,
            prefix: String::new(),
            suffix: String::new(),
        }
    }
}

/// What `init` writes: the common settings, all commented out.
pub const EXAMPLE: &str = r#"# Settings of tex-ls. Everything here is optional.

# Folders and files that are not part of the project, as in .gitignore.
# exclude = ["build/"]

[format]                   # These are the defaults.
# line-width = 80          # Setting this fills paragraphs to the width.
# indent-width = 2
# item-indent = "hang"     # hang, indent, none
# wrap = "preserve"        # preserve, reflow, stable, sentence, semantic
# math-wrap = "auto"       # auto, preserve, single-line, break
# line-ending = "auto"     # auto, lf, crlf, native
# lang = "en"              # For the ends of sentences: en, de, fr, es, cs (default: that of babel)

[lint]
# select = ["undefined-reference"]             # Only these rules, instead of the usual ones.
# extend-select = ["unreferenced-label"] # These rules as well.
# ignore = ["straight-quotes"]           # Rules that do not run.

[build]
# root = "main.tex"
# aux-dir = "build"
# pdf-dir = "build"
# job-name = "main"

# [commands.figlabel]      # A command that acts like a known one.
# like = "label"
# prefix = "fig:"

# [environments.code]      # An environment that acts like a known one.
# like = "lstlisting"
"#;
