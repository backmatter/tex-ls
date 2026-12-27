//! What is known about LaTeX and BibTeX without looking at an installation:
//! the tables in `data/`, written for this project.
use crate::hash::{HashedMap, ShortSet, hash};
use std::collections::HashMap;
use std::sync::OnceLock;

/// What the argument of a command contains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    /// Text that is printed as text, whatever is around the command.
    Prose,
    /// The same as around the command.
    Same,
    Math,
    /// Definitions and programs.
    Code,
    /// Names, lengths and settings.
    Name,
}

impl Holds {
    fn of(argument: &str) -> Self {
        match argument {
            "text" | "title" | "short" | "caption" | "tag" | "even" | "condition" => Self::Prose,
            "body" | "num" | "den" | "top" | "bottom" | "base" | "radicand" | "index" => Self::Same,
            "math" => Self::Math,
            "definition" | "code" | "block" | "then" | "else" | "begin" | "end" | "expression" | "formula" => {
                Self::Code
            }
            _ => Self::Name,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Argument<'a> {
    pub optional: bool,
    /// `*` for a star.
    pub name: &'a str,
    pub holds: Holds,
}

/// The arguments in a signature such as `*[short]{title}`.
pub fn arguments(signature: &str) -> impl Iterator<Item = Argument<'_>> {
    let mut rest = signature;
    std::iter::from_fn(move || {
        let close = match rest.chars().next()? {
            '*' => {
                rest = &rest[1..];
                let (name, holds) = ("*", Holds::Name);
                return Some(Argument { optional: true, name, holds });
            }
            '[' => ']',
            _ => '}',
        };
        let end = rest.find(close)?;
        let name = &rest[1..end];
        rest = &rest[end + 1..];
        Some(Argument { optional: close == ']', name, holds: Holds::of(name) })
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nature {
    Text,
    List,
    Float,
    Table,
    Math,
    /// Math with columns.
    Align,
    /// A drawing or a program: neither text nor formulas.
    Code,
    /// Text that TeX does not read.
    Raw,
}

impl Nature {
    pub fn is_math(self) -> bool {
        matches!(self, Self::Math | Self::Align)
    }

    /// Whether `&` separates columns that can be lined up.
    pub fn has_columns(self) -> bool {
        matches!(self, Self::Table | Self::Align)
    }
}

#[derive(Debug)]
pub struct Item {
    pub name: &'static str,
    pub signature: &'static str,
    /// A description, or the character that a symbol prints.
    pub about: &'static str,
    /// Empty for LaTeX itself.
    pub package: &'static str,
    pub symbol: bool,
    /// TeX stops if it is outside of a formula.
    pub math: bool,
    /// `None` for commands.
    pub nature: Option<Nature>,
    pub arguments: Vec<Argument<'static>>,
}

impl Item {
    /// The arguments that have to be there.
    pub fn needed(&self) -> impl Iterator<Item = &Argument<'static>> {
        self.arguments.iter().filter(|argument| !argument.optional)
    }
}

pub struct EntryType {
    pub name: &'static str,
    /// Each with its alternatives.
    pub required: Vec<Vec<&'static str>>,
    pub common: Vec<Vec<&'static str>>,
}

/// Fields that have another name in biblatex, which comes first.
const RENAMED: [(&str, &str); 4] =
    [("journaltitle", "journal"), ("date", "year"), ("location", "address"), ("institution", "school")];

impl EntryType {
    /// Alternatives without the names that people do not use for this type with
    /// biblatex, or with BibTeX.
    pub fn fitting(&self, names: &[&'static str], biblatex: bool) -> Vec<&'static str> {
        let mut out = names.to_vec();
        for (new, old) in RENAMED {
            if names.contains(&new) && names.contains(&old) {
                // BibTeX has both, each for its types.
                let new_one = biblatex || old == "school" && !self.name.ends_with("thesis");
                out.retain(|name| *name != if new_one { old } else { new });
            }
        }
        out
    }

    /// Whether BibTeX has this type, too.
    pub fn is_classic(&self) -> bool {
        const CLASSIC: &[&str] = &[
            "article",
            "book",
            "booklet",
            "conference",
            "inbook",
            "incollection",
            "inproceedings",
            "manual",
            "mastersthesis",
            "misc",
            "phdthesis",
            "proceedings",
            "techreport",
            "unpublished",
        ];
        CLASSIC.contains(&self.name)
    }
}

/// A setting between commas.
pub struct Key {
    pub name: String,
    /// It means nothing without a value.
    pub needs: bool,
    pub values: Vec<String>,
}

/// What people use most, the most common first.
#[derive(Default)]
pub struct Usage {
    pub packages: HashedMap<u16>,
    pub classes: HashedMap<u16>,
    pub themes: HashedMap<u16>,
    pub libraries: HashedMap<u16>,
    /// Of BibTeX.
    pub styles: HashedMap<u16>,
    pub environments: HashedMap<u16>,
    pub commands: HashedMap<u16>,
}

pub struct Known {
    pub usage: Usage,
    settings: HashMap<&'static str, Vec<Key>>,
    pub items: Vec<Item>,
    pub packages: Vec<&'static str>,
    /// Names of the items' packages that are classes.
    pub classes: Vec<&'static str>,
    commands: HashedMap<Vec<u16>>,
    /// The first half of the hashes of commands and environments that only
    /// packages have.
    pub foreign: ShortSet,
    environments: HashedMap<Vec<u16>>,
    pub entries: Vec<EntryType>,
    pub fields: Vec<&'static str>,
    /// What people write into them.
    about: HashMap<&'static str, &'static str>,
    pub strings: Vec<&'static str>,
}

impl Known {
    fn find<'a>(&'a self, map: &'a HashedMap<Vec<u16>>, name: u64) -> impl Iterator<Item = &'a Item> {
        let found = map.get(&name).map_or(&[][..], Vec::as_slice);
        found.iter().map(|&index| &self.items[index as usize])
    }

    /// A name can be in several packages.
    pub fn commands(&self, name: u64) -> impl Iterator<Item = &Item> {
        self.find(&self.commands, name)
    }

    pub fn environments(&self, name: u64) -> impl Iterator<Item = &Item> {
        self.find(&self.environments, name)
    }

    pub fn nature(&self, environment: u64) -> Option<Nature> {
        self.environments(environment).next()?.nature
    }

    /// What people write into a field of a bibliography.
    pub fn about_field(&self, name: &str) -> Option<&'static str> {
        self.about.get(name.to_ascii_lowercase().as_str()).copied()
    }

    /// The settings of a command, an environment, or a file such as `babel.sty`.
    pub fn settings(&self, name: &str) -> &[Key] {
        self.settings.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn entry(&self, name: &str) -> Option<&EntryType> {
        self.entries.iter().find(|entry| entry.name.eq_ignore_ascii_case(name))
    }
}

pub fn known() -> &'static Known {
    static KNOWN: OnceLock<Known> = OnceLock::new();
    KNOWN.get_or_init(|| {
        let mut out = Known {
            usage: usage(include_str!("../data/usage.txt")),
            settings: HashMap::new(),
            items: Vec::new(),
            packages: Vec::new(),
            classes: Vec::new(),
            commands: HashedMap::default(),
            foreign: ShortSet::default(),
            environments: HashedMap::default(),
            entries: Vec::new(),
            fields: Vec::new(),
            about: HashMap::new(),
            strings: Vec::new(),
        };
        latex(include_str!("../data/latex.txt"), &mut out);
        bibtex(include_str!("../data/bib.txt"), &mut out);
        settings(include_str!("../data/options.txt"), &mut out);
        out
    })
}

fn usage(table: &str) -> Usage {
    let mut out = Usage::default();
    for (kind, names) in table.lines().filter_map(|line| line.split_once(": ")) {
        let places = names.split(' ').map(|name| hash(name.as_bytes())).zip(0..).collect();
        match kind {
            "package" => out.packages = places,
            "class" => out.classes = places,
            "theme" => out.themes = places,
            "library" => out.libraries = places,
            "bibstyle" => out.styles = places,
            "environment" => out.environments = places,
            "command" => out.commands = places,
            _ => {}
        }
    }
    out
}

fn latex(table: &'static str, out: &mut Known) {
    let mut package = "";
    let mut add = |item: Item| {
        let map = match item.nature {
            Some(_) => &mut out.environments,
            None => &mut out.commands,
        };
        map.entry(hash(item.name.as_bytes())).or_default().push(out.items.len() as u16);
        out.items.push(item);
    };
    for line in table.lines().filter(|line| !line.starts_with('#')) {
        if let Some(name) = line.strip_prefix('[') {
            package = name.trim_end_matches(']');
            match package.strip_suffix(".cls") {
                Some(class) => {
                    package = class;
                    out.classes.push(class);
                }
                None if !package.is_empty() => out.packages.push(package),
                None => {}
            }
        } else if let Some(symbols) = line.strip_prefix("= ").or(line.strip_prefix("$ ")) {
            let math = line.starts_with('$');
            let mut words = symbols.split(' ');
            while let (Some(name), Some(about)) = (words.next(), words.next()) {
                let arguments = Vec::new();
                add(Item { name, signature: "", about, package, symbol: true, math, nature: None, arguments });
            }
        } else if let Some((head, about)) = line.split_once("  ") {
            let (head, math) = head.strip_prefix('$').map_or((head, false), |head| (head, true));
            let (head, nature) = match head.strip_prefix('@') {
                Some(head) => {
                    let (head, nature) = head.rsplit_once(' ').expect("an environment has a kind");
                    let nature = match nature {
                        "list" => Nature::List,
                        "float" => Nature::Float,
                        "table" => Nature::Table,
                        "math" => Nature::Math,
                        "align" => Nature::Align,
                        "code" => Nature::Code,
                        "raw" => Nature::Raw,
                        _ => Nature::Text,
                    };
                    (head, Some(nature))
                }
                None => (head, None),
            };
            // The star of `align*` belongs to the name, that of `\section*` not.
            let ends: &[char] = if nature.is_some() { &['[', '{'] } else { &['*', '[', '{'] };
            let (name, signature) = head.split_at(head.find(ends).unwrap_or(head.len()));
            add(Item {
                name,
                signature,
                about,
                package,
                symbol: false,
                math,
                nature,
                arguments: arguments(signature).collect(),
            });
        }
    }
    // `align*` is as foreign as `align`, and every environment is a command.
    let name = |item: &Item| hash(item.name.trim_end_matches('*').as_bytes()) as u32;
    let own: ShortSet = out.items.iter().filter(|item| item.package.is_empty()).map(name).collect();
    out.foreign = out.items.iter().map(name).filter(|name| !own.contains(name)).collect();
}

fn settings(table: &'static str, out: &mut Known) {
    for line in table.lines().filter(|line| !line.starts_with('#')) {
        let Some((name, rest)) = line.split_once(": ") else {
            continue;
        };
        let rest = match rest.strip_prefix('=') {
            // The same as those of a command.
            Some(other) => {
                let same = table.lines().find_map(|line| line.strip_prefix(other)?.strip_prefix(": "));
                same.expect("a command in the table")
            }
            None => rest,
        };
        // `\ ` is a blank inside of a name.
        let rest = rest.replace("\\ ", "\0");
        let keys = rest.split(' ').map(|word| {
            let word = word.replace('\0', " ");
            let (name, values) = match word[1..].find('=') {
                Some(at) => (&word[..=at], Some(&word[at + 2..])),
                None => (&word[..], None),
            };
            Key {
                name: name.to_owned(),
                needs: values.is_some(),
                values: values
                    .into_iter()
                    .flat_map(|all| all.split('|'))
                    .filter(|one| !one.is_empty())
                    .map(str::to_owned)
                    .collect(),
            }
        });
        out.settings.insert(name, keys.collect());
    }
}

fn bibtex(table: &'static str, out: &mut Known) {
    for line in table.lines().filter(|line| !line.starts_with('#')) {
        if let Some((name, about)) = line.strip_prefix("? ").and_then(|line| line.split_once("  ")) {
            out.about.insert(name, about);
            continue;
        }
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        match name {
            "fields" => out.fields.extend(rest.split_whitespace()),
            "strings" => out.strings.extend(rest.split_whitespace()),
            _ => {
                let (required, common) = rest.split_once(';').unwrap_or((rest, ""));
                let required: Vec<Vec<&str>> =
                    required.split_whitespace().map(|field| field.split('|').collect()).collect();
                let common: Vec<Vec<&str>> =
                    common.split_whitespace().map(|field| field.split('|').collect()).collect();
                out.fields.extend(required.iter().chain(&common).flatten());
                out.entries.push(EntryType { name, required, common });
            }
        }
    }
    out.fields.sort_unstable();
    out.fields.dedup();
}
