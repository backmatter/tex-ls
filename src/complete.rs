//! What fits at the cursor, and what its place expects.
use crate::commands::{Role, table};
use crate::hash::{HashedMap, hash};
use crate::installed::Installed;
use crate::known::{EntryType, Item, Nature, arguments, known};
use crate::library::{NAMED, signature};
use crate::project::{File, FileId, FileKind, Project, Space};
use crate::query::contains;
use crate::rules::{RULES, is_fixed};
use crate::scan::{Fact, Fault, Kind};
use std::borrow::Cow;
use std::cmp::{Ordering as Order, Reverse};
use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Command,
    Environment,
    /// A label, a bibliography key or a term.
    Reference,
    Package,
    File,
    Folder,
    /// A setting or a field.
    Key,
    Value,
    Color,
}

/// A thing that fits at the cursor. Its description is made when it is written.
pub struct Completion<'a> {
    pub label: Cow<'a, str>,
    pub sort: Sort,
    /// What is typed instead of the label. `Some` with tab stops.
    pub snippet: Option<String>,
    /// A package that has to be loaded for it.
    pub needs: Option<&'a str>,
    /// The package that defines it, or nothing.
    pub package: &'a str,
    pub source: Source<'a>,
}

/// What describes a completion.
pub enum Source<'a> {
    None,
    Fact(&'a File, &'a Fact),
    Text(Cow<'a, str>),
}

/// Files that fit: the host looks for them, because this part reads no folders.
#[derive(Debug, PartialEq, Eq)]
pub struct Files {
    /// Endings without a dot.
    pub endings: &'static [&'static str],
    /// TeX adds the first ending itself.
    pub bare: bool,
    /// What a macro of the project puts in front, such as `figures/`.
    pub prefix: String,
}

pub struct Answer<'a> {
    /// Where the text starts that a completion replaces.
    pub start: usize,
    /// Behind the cursor, up to where it goes.
    pub end: usize,
    /// The same if the editor replaces a word and does not insert into it.
    pub last: usize,
    pub items: Vec<Completion<'a>>,
    pub files: Option<Files>,
}

const IMAGES: &[&str] = &["pdf", "png", "jpg", "jpeg", "eps", "svg", "mps", "bmp"];
const COLORS: &[&str] = &[
    "red",
    "green",
    "blue",
    "cyan",
    "magenta",
    "yellow",
    "black",
    "gray",
    "white",
    "darkgray",
    "lightgray",
    "brown",
    "lime",
    "olive",
    "orange",
    "pink",
    "purple",
    "teal",
    "violet",
];
/// Languages of Pygments, for `minted`.
const MINTED: &str = "python c cpp java javascript typescript bash html css json yaml xml sql r julia matlab go rust \
    ruby php perl haskell scala kotlin swift csharp fortran octave lua latex text make docker diff console toml ini";

/// For `% !TeX program = `.
const PROGRAMS: [&str; 6] = ["pdflatex", "lualatex", "xelatex", "latexmk", "tectonic", "arara"];

/// What `\left` and `\big` stand in front of.
const DELIMITERS: &str = "langle rangle lbrace rbrace lvert rvert lVert rVert lfloor rfloor lceil rceil vert Vert \
    lbrack rbrack uparrow downarrow updownarrow Uparrow Downarrow Updownarrow backslash lgroup rgroup";

/// Commands that make the delimiter behind them larger.
const SIZES: &[&str] = &[
    "left", "right", "middle", "big", "Big", "bigg", "Bigg", "bigl", "Bigl", "biggl", "Biggl", "bigr", "Bigr", "biggr",
    "Biggr", "bigm", "Bigm", "biggm", "Biggm",
];

/// Values of `pubstate` in biblatex.
const STATES: [&str; 5] = ["inpreparation", "submitted", "forthcoming", "inpress", "prepublished"];

/// Units and prefixes of `siunitx`, with what they print.
pub(crate) const UNITS: &str = "metre=m meter=m kilogram=kg second=s ampere=A kelvin=K mole=mol candela=cd gram=g litre=L liter=L newton=N \
    joule=J watt=W pascal=Pa hertz=Hz volt=V ohm=Ω farad=F coulomb=C tesla=T weber=Wb henry=H siemens=S \
    becquerel=Bq gray=Gy sievert=Sv lumen=lm lux=lx radian=rad steradian=sr degree=° degreeCelsius=°C celsius=°C \
    percent=% minute=min hour=h day=d hectare=ha tonne=t bar=bar electronvolt=eV dalton=Da astronomicalunit=au \
    bit=bit byte=B decibel=dB arcminute=′ arcsecond=″ katal=kat per=/ squared=² square=² cubed=³ cubic=³ tothe \
    raiseto of kilo=k milli=m centi=c micro=µ nano=n pico=p femto=f atto=a deci=d deca=da hecto=h mega=M giga=G \
    tera=T peta=P exa=E kibi=Ki mebi=Mi gibi=Gi km=km cm=cm mm=mm um=µm nm=nm pm=pm kg=kg mg=mg ug=µg ms=ms \
    us=µs ns=ns eV=eV keV=keV MeV=MeV GeV=GeV TeV=TeV kW=kW MW=MW mV=mV kV=kV mA=mA kHz=kHz MHz=MHz GHz=GHz \
    mL=mL kJ=kJ MJ=MJ";

/// Commands with units in one of their arguments.
const MEASURES: &[&str] = &[
    "si",
    "SI",
    "unit",
    "qty",
    "qtylist",
    "qtyproduct",
    "qtyrange",
    "SIlist",
    "SIrange",
    "DeclareSIUnit",
    "DeclareSIPrefix",
    "sisetup",
    "complexqty",
];

/// Commands behind which only the name of a command belongs, without arguments.
const NAMING: &[&str] = &[
    "newcommand",
    "renewcommand",
    "providecommand",
    "DeclareRobustCommand",
    "NewDocumentCommand",
    "RenewDocumentCommand",
    "ProvideDocumentCommand",
    "DeclareDocumentCommand",
    "NewExpandableDocumentCommand",
    "RenewExpandableDocumentCommand",
    "newcommandx",
    "renewcommandx",
    "DeclareMathOperator",
    "DeclarePairedDelimiter",
    "def",
    "gdef",
    "edef",
    "xdef",
    "show",
    "meaning",
    "ifdefined",
    "ifundef",
    "ifdef",
    "undef",
    "robustify",
    "string",
    "noexpand",
    "ShowCommand",
    "apptocmd",
    "pretocmd",
    "patchcmd",
    "xapptocmd",
    "xpretocmd",
    "xpatchcmd",
    "DeclareTextFontCommand",
    "DeclareMathSymbol",
    "let",
    "LetLtxMacro",
    "ifx",
    "NewCommandCopy",
    "RenewCommandCopy",
    "DeclareCommandCopy",
];
/// Of those, the ones that take two.
const NAMING_TWO: &[&str] = &["let", "LetLtxMacro", "ifx", "NewCommandCopy", "RenewCommandCopy", "DeclareCommandCopy"];

/// Whether only a name belongs behind a text, as in `\let\old\|`.
fn wants_name(before: &str) -> bool {
    fn last(text: &str) -> (&str, &str) {
        let text = text.trim_end_matches([' ', '{', '}', '*', '=']);
        let start = text.trim_end_matches(|letter: char| letter.is_ascii_alphabetic() || letter == '@').len();
        match text[..start].strip_suffix('\\') {
            Some(rest) => (rest, &text[start..]),
            None => ("", ""),
        }
    }
    let line = &before[before.rfind('\n').map_or(0, |at| at + 1)..];
    let (rest, word) = last(line);
    NAMING.contains(&word) && !line.trim_end().ends_with('}') || {
        let within = line.trim_end().strip_suffix('{').unwrap_or(line).trim_end();
        let first = last(rest).1;
        NAMING_TWO.contains(&first) && (!line.trim_end().ends_with('{') || within.ends_with('}'))
    }
}

/// The length of what is left of a name, if something closes it.
fn rest_of_name(after: &str) -> usize {
    let ends = |letter: char| letter.is_whitespace() || "},{\\][%$~\"#=".contains(letter);
    let end = after.find(ends).unwrap_or(after.len());
    let next = after[end..].trim_start_matches([' ', '\t']);
    if next.starts_with(['}', ',', ']', '=']) { end } else { 0 }
}

/// What people fill in between `\begin{figure}` and `\end{figure}`, the file first.
const FIGURE: &str =
    "\\\\centering\n\t\\\\includegraphics[width=\\\\linewidth]{$1}\n\t\\\\caption{$2}\n\t\\\\label{fig:$3}$0";
/// The caption is `${1}`, because an editor opens the list of names in a `{$1}`.
const TABLE: &str = "\\\\centering\n\t\\\\caption{${1}}\n\t\\\\label{tab:$2}\n\t\\\\begin{tabular}{${3:lll}}\n\t\t\\\\hline\n\t\t$4 &  &  \\\\\\\\\n\t\t\\\\hline\n\t\\\\end{tabular}$0";

const COUNTERS: &[&str] = &[
    "part",
    "chapter",
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
    "page",
    "figure",
    "table",
    "equation",
    "footnote",
    "enumi",
    "enumii",
    "enumiii",
    "secnumdepth",
    "tocdepth",
];

/// The argument that the cursor is in.
#[derive(Debug, PartialEq, Eq)]
pub struct Place<'a> {
    /// The command, or for `\begin{x}[..` the environment with `true`.
    pub command: &'a str,
    pub environment: bool,
    /// `[...]` and not `{...}`.
    pub optional: bool,
    /// Arguments in front of this one, optional ones included.
    pub before: Vec<&'a str>,
    /// How many of them are `{...}`.
    pub groups: usize,
    /// Where the argument starts.
    pub open: usize,
    /// Where the command starts.
    pub start: usize,
}

/// Commands that take the name of an environment that exists, apart from
/// `\begin` and `\end`.
const ENVIRONMENTS: &[&str] = &[
    "renewenvironment",
    "RenewDocumentEnvironment",
    "AtBeginEnvironment",
    "AtEndEnvironment",
    "BeforeBeginEnvironment",
    "AfterEndEnvironment",
];

/// Finds the innermost argument around the end of `text`.
pub fn place(text: &str) -> Option<Place<'_>> {
    let bytes = text.as_bytes();
    let mut closed: Vec<u8> = Vec::new();
    let mut at = bytes.len();
    let limit = at.saturating_sub(4000);
    let escaped = |at: usize| bytes[..at].iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 1;
    while at > limit {
        at -= 1;
        let byte = bytes[at];
        match byte {
            b'}' | b']' if !escaped(at) => closed.push(if byte == b'}' { b'{' } else { b'[' }),
            b'{' | b'[' if !escaped(at) => {
                if closed.last() == Some(&byte) {
                    closed.pop();
                    continue;
                }
                // `[0,1)` in a formula opens nothing.
                if byte == b'[' && !closed.is_empty() {
                    continue;
                }
                match owner(text, at) {
                    Some(found) => return Some(found),
                    None if byte == b'[' => {}
                    None => return None,
                }
                closed.clear();
            }
            b'\n' if text[at + 1..].trim_start_matches([' ', '\t', '\r']).starts_with('\n') => return None,
            _ => {}
        }
    }
    None
}

/// The command in front of the bracket at `open`.
fn owner(text: &str, open: usize) -> Option<Place<'_>> {
    let optional = text.as_bytes()[open] == b'[';
    let (mut before, mut groups) = (Vec::new(), 0);
    let mut head = text[..open].trim_end();
    loop {
        let (close, start) = match head.as_bytes().last()? {
            b'}' => (b'}', b'{'),
            b']' => (b']', b'['),
            b'*' => {
                head = &head[..head.len() - 1];
                continue;
            }
            _ => break,
        };
        let mut depth = 0usize;
        let found = head.bytes().enumerate().rev().take(2000).find(|&(_, byte)| {
            depth += usize::from(byte == close);
            depth -= usize::from(byte == start);
            depth == 0
        });
        let (from, _) = found?;
        before.push(&head[from + 1..head.len() - 1]);
        groups += usize::from(close == b'}');
        head = head[..from].trim_end();
    }
    before.reverse();
    let word = head.bytes().rev().take_while(|byte| byte.is_ascii_alphabetic() || *byte == b'@').count();
    let start = head.len() - word;
    if word == 0 || !head[..start].ends_with('\\') {
        return None;
    }
    let (command, start) = (&head[start..], start - 1);
    let environment = command == "begin" && !before.is_empty();
    Some(Place {
        command: if environment { before.remove(0) } else { command },
        groups: groups - usize::from(environment),
        environment,
        optional,
        before,
        open: open + 1,
        start,
    })
}

/// Collects completions with what decides their order.
/// Distance from the start, class, how often this file and others use it, length.
type Rank = (u8, u8, Reverse<u32>, u16, usize);

struct List<'a> {
    typed: &'a str,
    items: Vec<(Rank, Completion<'a>)>,
    seen: HashSet<Cow<'a, str>>,
    /// How often this file uses a command.
    counts: HashMap<u32, u32>,
    /// What people use most.
    usage: Option<&'static HashedMap<u16>>,
}

impl<'a> List<'a> {
    fn new(typed: &'a str) -> Self {
        Self { typed, items: Vec::new(), seen: HashSet::new(), counts: HashMap::new(), usage: None }
    }

    fn by_usage(mut self, usage: &'static HashedMap<u16>) -> Self {
        self.usage = Some(usage);
        self
    }

    /// How well a name fits, the best first.
    fn rank(&self, name: &str) -> Option<u8> {
        let start = name.as_bytes().get(..self.typed.len());
        if name.starts_with(self.typed) {
            Some(0)
        } else if start.is_some_and(|start| start.eq_ignore_ascii_case(self.typed.as_bytes())) {
            Some(1)
        } else {
            (self.typed.len() > 1 && contains(name, self.typed)).then_some(2)
        }
    }

    /// `class` puts whole groups in front of others.
    fn add(
        &mut self,
        class: u8,
        label: impl Into<Cow<'a, str>>,
        sort: Sort,
        source: Source<'a>,
    ) -> Option<&mut Completion<'a>> {
        let label = label.into();
        let rank = self.rank(&label)?;
        if !self.seen.insert(label.clone()) {
            return None;
        }
        let count = match self.counts.is_empty() {
            true => 0,
            false => self.counts.get(&(hash(label.as_bytes()) as u32)).copied().unwrap_or(0),
        };
        let place = self.usage.and_then(|usage| usage.get(&hash(label.as_bytes()))).copied().unwrap_or(u16::MAX);
        let item = Completion { label, sort, snippet: None, needs: None, package: "", source };
        self.items.push(((rank, class, Reverse(count), place, item.label.len()), item));
        self.items.last_mut().map(|(_, item)| item)
    }

    fn words<'b: 'a>(&mut self, words: impl IntoIterator<Item = &'b str>, sort: Sort) {
        for word in words {
            self.add(0, word, sort, Source::None);
        }
    }

    fn finish(mut self, limit: usize) -> Vec<Completion<'a>> {
        self.items.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.label.cmp(&y.label)));
        self.items.truncate(limit);
        self.items.into_iter().map(|(_, item)| item).collect()
    }
}

/// `{${1:name}}` for each argument that has to be there. Those that `is_bare`
/// chooses have no name in them.
fn stops(signature: &str, from: usize, is_bare: impl Fn(usize, &str) -> bool) -> String {
    let needed = arguments(signature).filter(|argument| !argument.optional);
    let stops = needed.enumerate().map(|(index, argument)| match argument.name {
        name if name == "arg" || is_bare(index, name) => format!("{{${}}}", index + from),
        name => format!("{{${{{}:{name}}}}}", index + from),
    });
    stops.collect()
}

/// `graphicx` for `graphicx.sty`.
fn package_name(file: &str) -> &str {
    file.strip_suffix(".sty").or(file.strip_suffix(".cls")).unwrap_or(file)
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('$', "\\$").replace('}', "\\}")
}

/// Where a comment starts in a line.
fn comment(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let escaped = |at: usize| bytes[..at].iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 1;
    memchr::memchr_iter(b'%', bytes).find(|&at| !escaped(at))
}

impl Project {
    /// Candidates for the cursor. `ending` is what ends a line in snippets.
    pub fn complete(&self, id: FileId, offset: usize, limit: usize) -> Answer<'_> {
        let mut out = Answer { start: offset, end: offset, last: offset, items: Vec::new(), files: None };
        let Some(file) = self.file(id) else {
            return out;
        };
        let text = file.unmargined();
        let (Some(before), Some(after)) = (text.get(..offset), text.get(offset..)) else {
            return out;
        };
        if file.kind == FileKind::Bib {
            self.complete_entry(id, file, offset, limit, &mut out);
            out.end = offset + rest_of_name(after);
            out.last = out.end;
            return out;
        }
        // What TeX reads as it is has no commands.
        let raw = file.scan.raw.partition_point(|range| range.1 < offset as u32);
        if let Some(range) =
            file.scan.raw.get(raw).filter(|range| (range.0 as usize) < offset && offset < range.1 as usize)
        {
            // Except for the settings of a listing: `\begin{lstlisting}[|`
            let inside = &text[range.0 as usize..offset];
            let owner = text[..range.0 as usize].rsplit_once("\\begin{").map_or("", |(_, name)| name);
            let own = inside.rsplit_once(']').map_or(inside, |(_, rest)| rest);
            let settings = (own.starts_with('[') || own.starts_with('{') && !own.contains('}'))
                && !known().settings(owner.strip_suffix('}').unwrap_or_default()).is_empty();
            if !settings {
                return out;
            }
        }
        let line = before.rfind('\n').map_or(0, |at| at + 1);
        if let Some(at) = comment(&before[line..]) {
            self.complete_comment(&before[line + at + 1..], offset, limit, &mut out);
            return out;
        }
        let word = before.bytes().rev().take_while(|byte| byte.is_ascii_alphabetic() || *byte == b'@').count();
        let word = offset - word;
        let slashes = before[..word].bytes().rev().take_while(|&byte| byte == b'\\').count();
        if slashes % 2 == 1 {
            out.start = word;
            let letter = |letter: char| letter.is_ascii_alphabetic() || letter == '@';
            out.last = offset + after.len() - after.trim_start_matches(letter).len();
            out.items = self.commands(id, file, offset, (&before[..word - 1], &before[word..], after), limit);
            return out;
        }
        let from = offset.saturating_sub(6000);
        let from = (from..offset).find(|&at| before.is_char_boundary(at)).unwrap_or(offset);
        let Some(mut place) = place(&before[from..]) else {
            return out;
        };
        place.open += from;
        out.end = offset + rest_of_name(after);
        out.last = out.end;
        self.complete_argument(id, file, &place, offset, limit, &mut out);
        out
    }

    /// Comments that mean something: `% !TeX root = ..` and `% tex-ls skip rule`.
    fn complete_comment<'a>(&self, text: &'a str, offset: usize, limit: usize, out: &mut Answer<'a>) {
        let text = text.trim_start_matches(['%', ' ', '\t']);
        if let Some((name, value)) = text.split_once('=') {
            let value = value.trim_start();
            out.start = offset - value.len();
            let mut list = List::new(value);
            match name.trim().to_ascii_lowercase().as_str() {
                "!tex root" => out.files = Some(Files { endings: &["tex"], bare: false, prefix: String::new() }),
                "!tex program" | "!tex ts-program" => list.words(PROGRAMS, Sort::Value),
                _ => {}
            }
            out.items = list.finish(limit);
            return;
        }
        let word = &text[text.rfind([' ', '\t', ',']).map_or(0, |at| at + 1)..];
        out.start = offset - word.len();
        let mut list = List::new(word);
        let words: Vec<&str> =
            text[..text.len() - word.len()].split([' ', '\t', ',']).filter(|word| !word.is_empty()).collect();
        match words[..] {
            [] if word.starts_with('!') => {
                for name in ["root", "program", "encoding", "spellcheck"] {
                    if let Some(item) = list.add(0, format!("!TeX {name}"), Sort::Key, Source::None) {
                        item.snippet = Some(format!("!TeX {name} = "));
                    }
                }
            }
            [magic] if magic.eq_ignore_ascii_case("!tex") => {
                for name in ["root", "program", "encoding", "spellcheck"] {
                    if let Some(item) = list.add(0, name, Sort::Key, Source::None) {
                        item.snippet = Some(format!("{name} = "));
                    }
                }
            }
            ["tex-ls" | "tex-ls-lint" | "tex-ls-format"] => {
                list.words(["skip", "off", "on", "skip-file"], Sort::Value);
            }
            ["tex-ls" | "tex-ls-lint", "skip" | "off" | "on" | "skip-file", ..] if !text.contains(':') => {
                for rule in RULES.iter().filter(|rule| !is_fixed(rule.id) && !words.contains(&rule.id)) {
                    list.add(0, rule.id, Sort::Value, Source::Text(rule.about.into()));
                }
            }
            _ => {}
        }
        out.items = list.finish(limit);
    }

    fn complete_argument<'a>(
        &'a self,
        id: FileId,
        file: &'a File,
        place: &Place,
        offset: usize,
        limit: usize,
        out: &mut Answer<'a>,
    ) {
        let inside = &file.text[place.open..offset];
        let part = inside.rfind(',').map_or(0, |at| at + 1);
        let blanks = inside[part..].len() - inside[part..].trim_start().len();
        let start = place.open + part + blanks;
        let typed = &file.text[start..offset];
        let whole = place.open + inside.len() - inside.trim_start().len();
        out.start = start;
        let role = table().role(hash(place.command.as_bytes())).filter(|_| !place.environment);
        if place.optional && place.before.is_empty() && role == Some(Role::RefOption) {
            out.items = self.names(id, offset, Space::Label, typed, ("", ""), limit);
            return;
        }
        // `\newtheorem{lemma}[theorem]{Lemma}[section]`
        if place.optional && matches!(place.command, "newtheorem" | "newcounter") {
            let mut list = List::new(typed);
            self.counters(id, &mut list);
            out.items = list.finish(limit);
            return;
        }
        if place.optional || self.takes_settings(place) {
            return self.settings(id, file, place, (start, offset), limit, out);
        }
        let first = place.groups == 0 || matches!(role, Some(Role::Cite));
        let files = |endings, bare| Some(Files { endings, bare, prefix: String::new() });
        let key = hash(place.command.as_bytes());
        let mut wrappers = self.wrappers().get(&key).into_iter().flatten();
        let mut loads = wrappers.clone().filter(|wrapper| usize::from(wrapper.group) == place.groups);
        if let Some(wrapper) = loads.find(|wrapper| crate::scan::loads(wrapper.kind)) {
            let endings: &'static [&'static str] = match wrapper.kind {
                Kind::Input => &["tex", "tikz", "pgf", "ltx"],
                Kind::Bib => &["bib"],
                Kind::Graphics => IMAGES,
                _ => &[],
            };
            let bare = !wrapper.suffix.is_empty() || matches!(wrapper.kind, Kind::Input | Kind::Graphics);
            (out.start, out.files) = (whole, Some(Files { endings, bare, prefix: wrapper.prefix.clone() }));
            return;
        }
        let wrapper = wrappers.find(|wrapper| matches!(wrapper.kind, Kind::Ref | Kind::Cite | Kind::Gloss));
        if let Some(wrapper) = wrapper.filter(|wrapper| usize::from(wrapper.group) <= place.groups) {
            let space = Space::named_by(wrapper.kind).expect("a use has a space");
            out.items = self.names(id, offset, space, typed, (&wrapper.prefix, &wrapper.suffix), limit);
            return;
        }
        let mut list = List::new(typed);
        if self.is_columns(place) {
            out.start = offset;
            list = List::new("");
            self.column_types(id, &mut list);
            out.items = list.finish(limit);
            return;
        }
        let packages = match place.command {
            "RequirePackageWithOptions" | "IfPackageLoadedTF" if first => Some(Role::Package),
            "PassOptionsToPackage" if place.groups == 1 => Some(Role::Package),
            "LoadClassWithOptions" | "IfClassLoadedTF" if first => Some(Role::Class),
            "PassOptionsToClass" if place.groups == 1 => Some(Role::Class),
            _ => role.filter(|role| first && matches!(role, Role::Package | Role::Class)),
        };
        match role {
            Some(Role::Ref | Role::RefList | Role::RefRange) => {
                out.items = self.names(id, offset, Space::Label, typed, ("", ""), limit);
                if place.command == "eqref" {
                    out.items.sort_by_key(|item| !self.is_equation(item));
                }
                return;
            }
            Some(Role::Cite) => {
                out.items = self.names(id, offset, Space::Entry, typed, ("", ""), limit);
                return;
            }
            Some(Role::Gloss) if first => {
                out.items = self.names(id, offset, Space::Term, typed, ("", ""), limit);
                return;
            }
            Some(Role::Begin | Role::End) if first => {
                return self.environments(id, file, typed, role, offset, limit, out);
            }
            _ if place.groups == 0 && ENVIRONMENTS.contains(&place.command) => {
                return self.environments(id, file, typed, None, offset, limit, out);
            }
            _ if packages.is_some() => {
                let role = packages.unwrap_or(Role::Package);
                let ending = if role == Role::Package { ".sty" } else { ".cls" };
                let usage = &known().usage;
                list = list.by_usage(if role == Role::Package { &usage.packages } else { &usage.classes });
                for (_, own) in self.files() {
                    let name = own.path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
                    if let Some(name) = name.strip_suffix(ending) {
                        list.add(0, name, Sort::Package, Source::Text("in this project".into()));
                    }
                }
                let described = &known().packages;
                if let Some(installed) = self.installed() {
                    for name in installed.names(ending) {
                        let common = list.usage.is_some_and(|usage| usage.contains_key(&hash(name.as_bytes())));
                        let class = if common || described.contains(&name) { 1 } else { 2 };
                        list.add(class, name, Sort::Package, Source::None);
                    }
                    // Those that are here are in the list already.
                    for name in Installed::catalog().names(ending) {
                        list.add(3, name, Sort::Package, Source::Text("not installed here".into()));
                    }
                } else if role == Role::Package {
                    list.words(described.iter().copied(), Sort::Package);
                }
            }
            Some(Role::Library(number)) if first => {
                let usage = &known().usage;
                list = list.by_usage(match number {
                    4 => &usage.themes,
                    9 => &usage.styles,
                    _ => &usage.libraries,
                });
                for (before, after) in NAMED[usize::from(number)] {
                    for name in self.installed().into_iter().flat_map(|installed| installed.names(after)) {
                        if let Some(name) = name.strip_prefix(before) {
                            list.add(0, name, Sort::Package, Source::None);
                        }
                    }
                }
            }
            Some(Role::Input | Role::OptionalInput | Role::IfFileExists | Role::ExternalDocument) if first => {
                (out.start, out.files) = (whole, files(&["tex", "tikz", "pgf", "ltx"], true));
            }
            Some(Role::Import(_)) => (out.start, out.files) = (whole, files(&["tex"], true)),
            Some(Role::BibList) if first => out.files = files(&["bib"], true),
            Some(Role::BibResource) if first => (out.start, out.files) = (whole, files(&["bib"], false)),
            Some(Role::Graphics) => {
                let endings = match place.command {
                    "includepdf" => &IMAGES[..1],
                    "includesvg" => &["svg"],
                    _ => IMAGES,
                };
                (out.start, out.files) = (whole, files(endings, true));
            }
            Some(Role::Listing(groups)) if place.groups == usize::from(groups) => {
                let endings: &[&str] = if place.command == "includestandalone" { &["tex", "pdf"] } else { &[] };
                (out.start, out.files) = (whole, files(endings, !endings.is_empty()));
            }
            Some(Role::Only) => out.files = files(&["tex"], true),
            _ => match place.command {
                "minted" | "mint" | "mintinline" | "inputminted" | "newminted" | "newmintinline"
                    if place.groups == 0 =>
                {
                    list.words(MINTED.split_whitespace(), Sort::Value);
                }
                "addcontentsline" | "addtocontents" if first => {
                    for (name, about) in [("toc", "contents"), ("lof", "figures"), ("lot", "tables")] {
                        list.add(0, name, Sort::Value, Source::Text(format!("list of the {about}").into()));
                    }
                }
                "addcontentsline" if place.groups == 1 => {
                    let list_of = place.before.last().map_or("", |name| name.trim());
                    list.words(
                        match list_of {
                            "lof" => &["figure"][..],
                            "lot" => &["table"],
                            _ => &["part", "chapter", "section", "subsection", "subsubsection", "paragraph"],
                        }
                        .iter()
                        .copied(),
                        Sort::Value,
                    );
                }
                "graphicspath" => (out.start, out.files) = (whole, files(&["/"], false)),
                "pagestyle" | "thispagestyle" => {
                    list.words(["plain", "empty", "headings", "myheadings"], Sort::Value);
                    if self.loads(id, "fancyhdr") {
                        list.words(["fancy"], Sort::Value);
                    }
                    self.named_by(id, "\\fancypagestyle", &mut list);
                }
                "definecolor" | "providecolor" | "definecolorset" if place.groups == 1 => {
                    list.words(["HTML", "RGB", "rgb", "cmyk", "gray", "named", "wave", "hsb"], Sort::Value);
                }
                "theoremstyle" if first => {
                    list.words(["plain", "definition", "remark"], Sort::Value);
                    self.named_by(id, "\\newtheoremstyle", &mut list);
                    self.named_by(id, "\\declaretheoremstyle", &mut list);
                }
                "urlstyle" if first => list.words(["tt", "rm", "sf", "same"], Sort::Value),
                "floatstyle" if first => list.words(["plain", "plaintop", "boxed", "ruled"], Sort::Value),
                "rowcolors" if matches!(place.groups, 1 | 2) => out.start = self.colors(id, start, &mut list),
                "pagenumbering" => list.words(["arabic", "roman", "Roman", "alph", "Alph", "gobble"], Sort::Value),
                "color" | "textcolor" | "colorbox" | "pagecolor" | "cellcolor" | "rowcolor" | "columncolor"
                | "sethlcolor" | "setulcolor" | "setstcolor" | "fcolorbox" | "colorlet"
                    if first || matches!(place.command, "fcolorbox" | "colorlet") =>
                {
                    out.start = self.colors(id, start, &mut list);
                }
                "setcounter" | "addtocounter" | "stepcounter" | "refstepcounter" | "value" | "arabic" | "roman"
                | "Roman" | "alph" | "Alph" | "fnsymbol" | "usecounter" | "counterwithin" | "counterwithout"
                | "numberwithin"
                    if first || matches!(place.command, "counterwithin" | "counterwithout" | "numberwithin") =>
                {
                    self.counters(id, &mut list);
                }
                "selectlanguage" | "foreignlanguage" | "setdefaultlanguage" | "setmainlanguage"
                | "setotherlanguage"
                    if first =>
                {
                    let languages = known().settings("babel.sty");
                    list.words(languages.iter().filter(|key| !key.needs).map(|key| &*key.name), Sort::Value);
                }
                _ => {}
            },
        }
        out.items = list.finish(limit);
    }

    /// Whether there is something to choose from in an argument of a command, by
    /// the name of the argument.
    fn suggests(&self, command: &str, index: usize, argument: &str) -> bool {
        // Commands that make something new, or only say something about it.
        let is_new = || {
            let starts = ["new", "New", "Provides", "define", "Declare", "acro", "lstdefine", "babelprovide"];
            let ends = ["Error", "Warning", "WarningNoLine", "Info"];
            starts.iter().any(|start| command.starts_with(start)) || ends.iter().any(|end| command.ends_with(end))
        };
        match argument {
            "environment" => matches!(command, "begin" | "end") || ENVIRONMENTS.contains(&command),
            "options" => {
                let place = Place {
                    command,
                    environment: false,
                    optional: false,
                    before: Vec::new(),
                    groups: 0,
                    open: 0,
                    start: 0,
                };
                index == 0 && self.takes_settings(&place)
            }
            "style" => matches!(command, "bibliographystyle" | "theoremstyle" | "urlstyle" | "floatstyle"),
            "keys" | "counter" | "term" | "color" | "language" | "file" | "class" | "package" => {
                !is_new() && command != "addplottable"
            }
            "label" => !matches!(command, "label" | "makelabel"),
            "labels" | "files" | "image" | "bibfile" | "listing" | "directory" | "pagestyle" | "within"
            | "numbering" | "tikzlibrary" | "library" | "theme" | "colortheme" | "fonttheme" | "innertheme"
            | "outertheme" => command != "fancypagestyle",
            "list" => command.starts_with("addcontents") || command == "addtocontents",
            _ => false,
        }
    }

    /// Goes on with a list behind the line that has just ended, or ends the
    /// environment that begins in it. `at` is in the new line. An item without a
    /// text ends the list.
    pub fn after_line(&self, id: FileId, at: usize) -> Vec<(u32, u32, String)> {
        self.next_line(id, at).unwrap_or_default()
    }

    fn next_line(&self, id: FileId, at: usize) -> Option<Vec<(u32, u32, String)>> {
        let file = self.file(id).filter(|file| file.kind != FileKind::Bib)?;
        let text = file.text.as_str();
        let (before, after) = (text.get(..at)?, text.get(at..)?);
        let (above, margin) = before.rsplit_once('\n')?;
        let (rest, below) = after.split_once('\n').unwrap_or((after, ""));
        let start = above.rfind('\n').map_or(0, |at| at + 1);
        let line = above[start..].trim_end();
        let own = line.trim_start();
        let is_raw = file.scan.raw.iter().any(|range| (range.0 as usize) < at && start < range.1 as usize);
        if !margin.trim().is_empty() || !rest.trim().is_empty() || is_raw || comment(line).is_some() {
            return None;
        }
        // What is open here, and whether something was said in it already.
        let mut open: Vec<&Fact> = Vec::new();
        for fact in file.scan.facts.iter().take_while(|fact| (fact.start as usize) < at) {
            match fact.kind {
                Kind::Begin if fact.level == 0 => open.push(fact),
                Kind::End if fact.level == 0 => {
                    let same = open.iter().rposition(|begin| begin.hash == fact.hash);
                    open.truncate(same.unwrap_or(open.len()));
                }
                _ => {}
            }
        }
        let begin = open.last()?;
        let name = file.str(begin);
        let is_list = self.shape(id, name).0 == Some(Nature::List) && name != "thebibliography";
        if begin.start as usize >= start {
            // `\begin{center}` without an end.
            let is_open = |problem: &crate::scan::Problem| {
                problem.fault == Fault::OpenEnvironment && (begin.from..=begin.to).contains(&problem.start)
            };
            if name == "document" || !file.scan.problems.iter().any(is_open) || after.len() == rest.len() {
                return None;
            }
            // In front of the next line, so that the cursor stays in this one.
            let next = (at + rest.len() + 1) as u32;
            let outer = &line[..line.len() - own.len()];
            let mut edits = vec![(next, next, format!("{outer}\\end{{{name}}}\n"))];
            if is_list {
                edits.insert(0, (at as u32, at as u32, "\\item ".to_owned()));
            }
            return Some(edits);
        }
        let item =
            own.strip_prefix("\\item").filter(|rest| !rest.starts_with(|letter: char| letter.is_alphabetic()))?;
        let next = below.trim_start();
        if !is_list || !(next.is_empty() || next.starts_with("\\item") || next.starts_with("\\end{")) {
            return None;
        }
        if !item.trim().is_empty() {
            let new = if item.starts_with('[') { "\\item[" } else { "\\item " };
            return Some(vec![(at as u32, at as u32, new.to_owned())]);
        }
        let first = &text[begin.end as usize..start];
        let from = start + line.len() - own.len();
        first.contains("\\item").then(|| vec![(from as u32, at as u32, String::new())])
    }

    /// Whether an argument lists the columns of a table.
    fn is_columns(&self, place: &Place) -> bool {
        if place.optional {
            return false;
        }
        let key = hash(place.command.as_bytes());
        let mut items: Box<dyn Iterator<Item = &Item>> = match place.environment {
            true => Box::new(known().environments(key)),
            false => Box::new(known().commands(key).filter(|item| item.name == "multicolumn")),
        };
        items.any(|item| {
            let mut needed = arguments(item.signature).filter(|argument| !argument.optional);
            needed.nth(place.groups).is_some_and(|argument| argument.name == "columns")
        }) || place.command == "newcolumntype" && place.groups == 1
    }

    /// The letters for columns that work in a document.
    fn column_types<'a>(&'a self, id: FileId, list: &mut List<'a>) {
        const TYPES: &[(&str, &str, &str, &str)] = &[
            ("", "l", "", "left"),
            ("", "c", "", "centered"),
            ("", "r", "", "right"),
            ("", "p", "p{${1:width}}", "paragraph, first line on the line of the row"),
            ("array", "m", "m{${1:width}}", "paragraph, in the middle"),
            ("array", "b", "b{${1:width}}", "paragraph, last line on the line of the row"),
            ("array", ">", ">{${1:code}}", "what comes before each cell of the next column"),
            ("array", "<", "<{${1:code}}", "what comes behind each cell of the last column"),
            ("tabularx", "X", "", "takes the width that is left"),
            ("tabulary", "L", "", "left, as wide as its text asks for"),
            ("tabulary", "C", "", "centered, as wide as its text asks for"),
            ("tabulary", "R", "", "right, as wide as its text asks for"),
            ("tabulary", "J", "", "justified, as wide as its text asks for"),
            ("siunitx", "S", "", "numbers, lined up at the decimal marker"),
            ("dcolumn", "D", "D{${1:.}}{${2:.}}{${3:-1}}", "numbers, lined up at a character"),
            ("", "|", "", "vertical line"),
            ("", "@", "@{${1:text}}", "text in place of the space between columns"),
            ("", "*", "*{${1:count}}{${2:columns}}", "repeats columns"),
        ];
        for name in ["\\newcolumntype", "\\NewColumnType"] {
            for name in self.names_after(id, name) {
                list.add(0, name, Sort::Value, Source::Text("column type of this project".into()));
            }
        }
        // `tabularx` and others load `array`.
        let loads = |package: &&(&str, &str, &str, &str)| self.loads(id, package.0);
        for (order, (_, letter, stops, about)) in (1..).zip(TYPES.iter().filter(loads)) {
            if let Some(item) = list.add(order, *letter, Sort::Value, Source::Text((*about).into())) {
                item.snippet = (!stops.is_empty()).then(|| (*stops).to_owned());
            }
        }
    }

    /// Whether a label is in an environment for formulas.
    fn is_equation(&self, item: &Completion) -> bool {
        let Source::Fact(file, label) = item.source else { return false };
        let about = self.described(file, label);
        let name = about.split(':').next().unwrap_or_default();
        known().nature(hash(name.as_bytes())).is_some_and(Nature::is_math)
    }

    /// Labels, keys and terms, the closest first. People refer to what they have
    /// just written about, so what is in front of the cursor comes before what is
    /// behind it, and keys that were cited there before all others.
    fn names(
        &self,
        id: FileId,
        offset: usize,
        space: Space,
        typed: &str,
        (prefix, suffix): (&str, &str),
        limit: usize,
    ) -> Vec<Completion<'_>> {
        // What a label or a term is about, for those who do not know its name.
        let about = |file: &File, fact: &Fact| {
            typed.len() > 1
                && match space {
                    Space::Label | Space::Term => contains(&self.described(file, fact), typed),
                    _ => contains(&file.text[fact.end as usize..fact.to as usize], typed),
                }
        };
        let mut used: HashMap<u64, usize> = HashMap::new();
        if space != Space::Label {
            let facts = self.file(id).map_or(&[][..], |file| &file.scan.facts);
            let named = |fact: &&Fact| Space::named_by(fact.kind) == Some(space) && (fact.end as usize) < offset;
            used.extend(facts.iter().filter(named).map(|fact| (fact.hash, offset - fact.end as usize)));
        }
        // Files are in reading order.
        let files = self.siblings(id);
        let here = files.iter().position(|&other| other == id).unwrap_or_default();
        // What this file loads is read where it loads it, with all that is behind
        // it in that order.
        let mut loaded: Vec<(usize, u32)> = Vec::new();
        if let Some(file) = self.file(id).filter(|_| space == Space::Label) {
            for (index, fact) in file.scan.facts.iter().enumerate().filter(|(_, fact)| fact.kind == Kind::Input) {
                let target = self.target(file, index).ok();
                let place = target.and_then(|target| files.iter().position(|&other| other == target));
                loaded.extend(place.map(|place| (place, fact.start)));
            }
            loaded.sort_unstable();
        }
        let distance = |index: usize, fact: &Fact| {
            if let Some(&distance) = used.get(&fact.hash) {
                return (0, 0, distance);
            }
            let start = fact.start as usize;
            match (space, index.cmp(&here)) {
                (Space::Label, Order::Less) => (1, files.len() + here - index, usize::MAX - start),
                (Space::Label, Order::Equal) if start < offset => (1, 0, offset - start),
                (Space::Label, Order::Greater) => {
                    let load = loaded.partition_point(|(place, _)| *place <= index).checked_sub(1);
                    match load.is_some_and(|load| (loaded[load].1 as usize) < offset) {
                        true => (1, files.len() - index, usize::MAX - start),
                        false => (2, index, start),
                    }
                }
                _ => (2, index, start),
            }
        };
        let mut found: Vec<((u8, _), &File, &Fact)> = Vec::new();
        for (index, &id) in files.iter().enumerate() {
            let Some(file) = self.file(id) else { continue };
            for fact in &file.scan.facts {
                if Space::defined_by(fact.kind) != Some(space) {
                    continue;
                }
                let name = file.name(fact);
                let Some(name) = name.strip_prefix(prefix).and_then(|name| name.strip_suffix(suffix)) else {
                    continue;
                };
                if name.starts_with(typed) {
                    found.push(((0, distance(index, fact)), file, fact));
                } else if contains(name, typed) {
                    found.push(((1, distance(index, fact)), file, fact));
                } else if about(file, fact) {
                    found.push(((2, distance(index, fact)), file, fact));
                }
            }
        }
        if found.len() > limit {
            found.select_nth_unstable_by_key(limit, |(rank, ..)| *rank);
            found.truncate(limit);
        }
        found.sort_unstable_by_key(|(rank, ..)| *rank);
        let inner = |name: &str| {
            let name = name.strip_prefix(prefix).and_then(|name| name.strip_suffix(suffix));
            name.map(str::len)
        };
        let items = found.into_iter().map(|(_, file, fact)| {
            let label = match file.name(fact) {
                Cow::Borrowed(name) => {
                    let length = inner(name).unwrap_or(name.len());
                    Cow::Borrowed(&name[name.len() - length - suffix.len()..name.len() - suffix.len()])
                }
                Cow::Owned(name) => {
                    let length = inner(&name).unwrap_or(name.len());
                    Cow::Owned(name[name.len() - length - suffix.len()..name.len() - suffix.len()].to_owned())
                }
            };
            Completion {
                label,
                sort: Sort::Reference,
                snippet: None,
                needs: None,
                package: "",
                source: Source::Fact(file, fact),
            }
        });
        items.collect()
    }

    /// What is in front of the command, what is typed of it, and what is behind
    /// the cursor.
    fn commands<'a>(
        &'a self,
        id: FileId,
        file: &'a File,
        offset: usize,
        (before, typed, after): (&str, &'a str, &str),
        limit: usize,
    ) -> Vec<Completion<'a>> {
        let mut list = List::new(typed).by_usage(&known().usage.commands);
        for &short in &file.scan.uses.hash {
            *list.counts.entry(short).or_default() += 1;
        }
        // Without the one that is being typed.
        if let Some(count) = list.counts.get_mut(&(hash(typed.as_bytes()) as u32)) {
            *count = count.saturating_sub(1);
        }
        // Somebody who changes a name keeps its arguments.
        let bare = after.trim_start_matches(|letter: char| letter.is_ascii_alphabetic()).starts_with(['{', '['])
            || wants_name(before);
        let snippet = |name: &str, signature: &str| {
            let is_bare = |index: usize, argument: &str| self.continues && self.suggests(name, index, argument);
            let stops = if bare { String::new() } else { stops(signature, 1, is_bare) };
            (!stops.is_empty()).then(|| format!("{name}{stops}"))
        };
        let about = |item: &'static Item| Source::Text(item.about.into());
        for fact in &file.scan.facts {
            if fact.kind == Kind::Local && (fact.from as usize) < offset && offset <= fact.to as usize {
                list.add(0, file.str(fact), Sort::Command, Source::Text("variable of a loop".into()));
            }
        }
        let sized = before.trim_end();
        if sized.rsplit_once('\\').is_some_and(|(_, word)| SIZES.contains(&word)) {
            let macros = self.siblings(id).into_iter().filter_map(|id| self.file(id));
            let own = |name: &&str| {
                !macros
                    .clone()
                    .any(|file| file.scan.facts.iter().any(|fact| fact.kind == Kind::Macro && file.str(fact) == *name))
            };
            list.words(DELIMITERS.split_whitespace().filter(own), Sort::Command);
        }
        let start = (before.len().saturating_sub(300)..).find(|&at| before.is_char_boundary(at)).unwrap_or_default();
        if self.loads(id, "siunitx") && place(&before[start..]).is_some_and(|place| MEASURES.contains(&place.command)) {
            for name in self.names_after(id, "\\DeclareSIUnit") {
                list.add(0, name.trim_start_matches('\\'), Sort::Command, Source::Text("unit of this project".into()));
            }
            for unit in UNITS.split_whitespace().filter_map(|unit| unit.split('=').next()) {
                if let Some(item) = list.add(0, unit, Sort::Command, Source::Text("unit".into())) {
                    item.package = "siunitx";
                }
            }
        }
        for file in self.siblings(id).into_iter().filter_map(|id| self.file(id)) {
            for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::Macro) {
                let name = file.str(fact);
                let before = &file.text[fact.from as usize..fact.start as usize];
                // `\renewcommand{\labelenumi}` makes nothing new.
                let class = u8::from(before.contains("renew") || before.contains("Renew"));
                if let Some(item) = list.add(class, name, Sort::Command, Source::Fact(file, fact)) {
                    let source = &file.text[fact.start as usize..fact.to as usize];
                    item.snippet = snippet(name, &signature(before, source, name.len()));
                }
            }
        }
        for item in known().items.iter().filter(|item| item.nature.is_none() && self.loads(id, item.package)) {
            if let Some(found) = list.add(1, item.name, Sort::Command, about(item)) {
                found.snippet = snippet(item.name, item.signature);
                found.package = item.package;
            }
        }
        for summary in self.reaches(id).flat_map(|reach| &reach.files) {
            for item in summary.definitions.iter().filter(|item| !item.environment) {
                let name = summary.name(item);
                if (typed.is_empty() || typed.starts_with(|first: char| name.starts_with(first)))
                    && let Some(found) = list.add(2, name, Sort::Command, Source::None)
                {
                    // A definition does not always show its arguments.
                    let own = summary.signature(item);
                    let known = || known().commands(hash(name.as_bytes())).map(|item| item.signature).next();
                    found.snippet = snippet(name, if own.is_empty() { known().unwrap_or(own) } else { own });
                    found.package = package_name(summary.file_name());
                }
            }
        }
        for item in known().items.iter().filter(|item| item.nature.is_none() && !item.package.is_empty()) {
            if let Some(found) = list.add(3, item.name, Sort::Command, about(item)) {
                found.snippet = snippet(item.name, item.signature);
                (found.needs, found.package) = (Some(item.package), item.package);
            }
        }
        list.finish(limit)
    }

    #[allow(clippy::too_many_arguments, reason = "all of it describes the cursor")]
    fn environments<'a>(
        &'a self,
        id: FileId,
        file: &'a File,
        typed: &'a str,
        role: Option<Role>,
        offset: usize,
        limit: usize,
        out: &mut Answer<'a>,
    ) {
        let mut list = List::new(typed).by_usage(&known().usage.environments);
        if role == Some(Role::End) {
            // Only one name closes what is open.
            let mut open: Vec<&Fact> = Vec::new();
            for fact in file.scan.facts.iter().take_while(|fact| (fact.start as usize) < out.start) {
                match fact.kind {
                    Kind::Begin if fact.level == 0 => open.push(fact),
                    Kind::End if fact.level == 0 => {
                        let same = open.iter().rposition(|begin| begin.hash == fact.hash);
                        open.truncate(same.unwrap_or(open.len()));
                    }
                    _ => {}
                }
            }
            if let Some(name) = open.last().map(|fact| file.str(fact)).filter(|name| name.starts_with(typed)) {
                list.add(0, name, Sort::Environment, Source::None);
                out.items = list.finish(limit);
                return;
            }
        }
        for file in self.siblings(id).into_iter().filter_map(|id| self.file(id)) {
            for fact in file.scan.facts.iter().filter(|fact| fact.kind == Kind::EnvDef) {
                list.add(1, file.str(fact), Sort::Environment, Source::Fact(file, fact));
            }
        }
        for item in known().items.iter().filter(|item| item.nature.is_some()) {
            let loaded = self.loads(id, item.package);
            if let Some(found) =
                list.add(if loaded { 2 } else { 4 }, item.name, Sort::Environment, Source::Text(item.about.into()))
            {
                (found.needs, found.package) = ((!loaded).then_some(item.package), item.package);
            }
        }
        for summary in self.reaches(id).flat_map(|reach| &reach.files) {
            for item in summary.definitions.iter().filter(|item| item.environment) {
                if let Some(found) = list.add(3, summary.name(item), Sort::Environment, Source::None) {
                    found.package = package_name(summary.file_name());
                }
            }
        }
        out.items = list.finish(limit);
        // `\begin{ab|` or `\begin{ab|}`, where nothing closes it yet.
        let rest = &file.text[offset..];
        let line = rest.split('\n').next().unwrap_or_default().trim_end();
        let closed = file.scan.facts.iter().any(|fact| fact.kind == Kind::Begin && fact.start as usize == out.start)
            && !file
                .scan
                .problems
                .iter()
                .any(|problem| problem.start as usize == out.start && problem.fault == Fault::OpenEnvironment);
        if role != Some(Role::Begin) || !matches!(line, "" | "}") || closed {
            return;
        }
        // A brace that is there closes the `\end`. Some editors insert at the
        // cursor and do not replace what is behind it.
        let brace = if line.is_empty() { "\\}" } else { "" };
        for item in &mut out.items {
            let (nature, stops) = self.shape(id, &item.label);
            let (stops, body) = match (nature, &*item.label) {
                (Some(Nature::List), _) => (&*stops, "\\\\item $0"),
                (_, "figure" | "figure*") => ("[tbp]", FIGURE),
                (_, "table" | "table*") => ("[tbp]", TABLE),
                _ => (&*stops, "$0"),
            };
            let label = escape(&item.label);
            item.snippet = Some(format!("{label}\\}}{stops}\n\t{body}\n\\\\end{{{label}{brace}"));
        }
    }

    /// What an environment contains, and its arguments as tab stops.
    fn shape(&self, id: FileId, name: &str) -> (Option<Nature>, String) {
        let key = hash(name.as_bytes());
        if let Some((id, fact)) = self.definitions(Space::Environment, key, id).next()
            && let Some(file) = self.file(id)
        {
            let before = &file.text[fact.from as usize..fact.start as usize];
            let source = &file.text[fact.start as usize..fact.to as usize];
            return (None, stops(&signature(before, source, name.len()), 1, |_, _| false));
        }
        if let Some(item) = known().environments(key).next() {
            return (item.nature, stops(item.signature, 1, |_, _| false));
        }
        let found = self.reaches(id).find_map(|reach| reach.find(name, true));
        (None, found.map(|(file, item)| stops(file.signature(item), 1, |_, _| false)).unwrap_or_default())
    }

    /// What a definition is about, from the last time if it has not changed.
    pub(crate) fn described(&self, file: &File, fact: &Fact) -> String {
        let mut known = file.described.lock().unwrap_or_else(PoisonError::into_inner);
        let new = || {
            let mut new = String::new();
            self.describe(file, fact, &mut new);
            new
        };
        known.entry(fact.start).or_insert_with(new).clone()
    }

    /// Names behind a command of the project's files, as in
    /// `\lstdefinestyle{name}` or `\DeclareSIUnit\name`.
    fn names_after<'a>(&'a self, id: FileId, command: &str) -> Vec<&'a str> {
        let mut out = Vec::new();
        for file in self.siblings(id).into_iter().filter_map(|id| self.file(id)) {
            for at in memchr::memmem::find_iter(file.text.as_bytes(), command) {
                let rest = file.text[at + command.len()..].trim_start_matches('*');
                let rest = match rest.strip_prefix('[') {
                    Some(rest) => rest.split_once(']').map_or("", |(_, rest)| rest),
                    None => rest,
                };
                let name = match rest.strip_prefix('{') {
                    Some(rest) => rest.split('}').next().unwrap_or_default(),
                    None if rest.starts_with('\\') => {
                        let end = rest[1..].find(|letter: char| !letter.is_ascii_alphabetic());
                        &rest[..end.map_or(rest.len(), |end| end + 1)]
                    }
                    None => "",
                };
                if !name.is_empty() && name.len() < 60 && !name.contains('#') {
                    out.push(name);
                }
            }
        }
        out
    }

    fn named_by<'a>(&'a self, id: FileId, command: &str, list: &mut List<'a>) {
        for name in self.names_after(id, command) {
            list.add(0, name, Sort::Value, Source::Text("in this project".into()));
        }
    }

    fn counters<'a>(&'a self, id: FileId, list: &mut List<'a>) {
        for file in self.siblings(id).into_iter().filter_map(|id| self.file(id)) {
            for fact in &file.scan.facts {
                let theorem = || {
                    let source = &file.text[fact.from as usize..];
                    source.starts_with("\\newtheorem") || source.starts_with("\\declaretheorem")
                };
                if fact.kind == Kind::Counter || fact.kind == Kind::EnvDef && theorem() {
                    list.add(0, file.str(fact), Sort::Value, Source::Fact(file, fact));
                }
            }
        }
        for name in COUNTERS {
            list.add(1, *name, Sort::Value, Source::None);
        }
    }

    /// Colors at `start`, which has what is typed in the list. In `red!50!blue`
    /// only the last part counts. Returns where that starts.
    fn colors<'a>(&'a self, id: FileId, start: usize, list: &mut List<'a>) -> usize {
        let mixed = list.typed.rfind('!').map_or(0, |at| at + 1);
        list.typed = &list.typed[mixed..];
        if mixed > 0 && list.typed.is_empty() {
            return start + mixed;
        }
        for file in self.siblings(id).into_iter().filter_map(|id| self.file(id)) {
            for color in crate::look::colors(&file.text) {
                list.add(0, color.name, Sort::Color, Source::Text(color.shown().into()));
            }
        }
        for name in self.names_after(id, "\\colorlet") {
            list.add(0, name, Sort::Color, Source::None);
        }
        for name in COLORS {
            list.add(1, *name, Sort::Color, Source::None);
        }
        start + mixed
    }

    fn takes_settings(&self, place: &Place) -> bool {
        let name = format!("\\{}", place.command);
        !place.environment
            && (!known().settings(&name).is_empty()
                || self.configs().iter().any(|config| config.options.contains_key(place.command)))
            && place.before.is_empty()
            && !matches!(
                place.command,
                "includegraphics" | "includepdf" | "todo" | "addbibresource" | "lstinputlisting"
            )
            || place.command == "newglossaryentry" && place.before.len() == 1
    }

    /// Settings between commas, and their values.
    fn settings<'a>(
        &'a self,
        id: FileId,
        file: &'a File,
        place: &Place,
        (start, offset): (usize, usize),
        limit: usize,
        out: &mut Answer<'a>,
    ) {
        let typed = &file.text[start..offset];
        // `\usepackage[|]{name}`: the name is behind the cursor.
        let named = || {
            let rest = &file.text[offset..file.text.len()];
            let rest = rest.get(..500).unwrap_or(rest);
            let rest = rest.split_once(']')?.1.trim_start().strip_prefix('{')?;
            Some(rest.split(['}', ',']).next()?.trim())
        };
        let (name, package) = match place.command {
            "usepackage" | "RequirePackage" if place.optional => (format!("{}.sty", named().unwrap_or_default()), true),
            "documentclass" | "LoadClass" => {
                (format!("{}.cls", named().filter(|name| !name.is_empty()).unwrap_or("article")), true)
            }
            command if place.environment => (command.trim_end_matches('*').to_owned(), false),
            command => (format!("\\{command}"), false),
        };
        let title = match name.rsplit_once('.').filter(|_| package) {
            Some((name, "cls")) => format!("class:{name}"),
            Some((name, _)) => format!("package:{name}"),
            None => name.trim_start_matches('\\').to_owned(),
        };
        let own: Vec<_> = self.configs().iter().filter_map(|config| config.options.get(&title)).collect();
        let keys = known().settings(&name);
        if let Some((key, value)) = typed.split_once('=') {
            let key = key.trim();
            let value = value.trim_start().trim_start_matches('{');
            out.start = offset - value.len();
            let mut list = List::new(value);
            list.words(own.iter().filter_map(|keys| keys.get(key)).flatten().map(String::as_str), Sort::Value);
            let start = out.start;
            for value in keys.iter().find(|found| found.name == key).into_iter().flat_map(|key| &key.values) {
                match &**value {
                    "@bool" => list.words(["true", "false"], Sort::Value),
                    "@color" => out.start = self.colors(id, start, &mut list),
                    "@languages" => self.named_by(id, "\\lstdefinelanguage", &mut list),
                    "@styles" => self.named_by(id, "\\lstdefinestyle", &mut list),
                    "@length" => list.words(["\\textwidth", "\\linewidth", "\\columnwidth"], Sort::Value),
                    value => list.words([value], Sort::Value),
                }
            }
            out.items = list.finish(limit);
            return;
        }
        let mut list = List::new(typed);
        let followed = file.text[out.end..].trim_start().starts_with('=');
        let mut add = |class: u8, name: Cow<'a, str>, needs: bool| {
            let snippet = (needs && !followed).then(|| format!("{}=$0", escape(&name)));
            if let Some(item) = list.add(class, name, Sort::Key, Source::None) {
                item.snippet = snippet;
            }
        };
        for (key, values) in own.into_iter().flatten() {
            add(0, key.as_str().into(), !values.is_empty());
        }
        for key in keys.iter().filter(|key| key.name != "@color") {
            add(0, key.name.as_str().into(), key.needs);
        }
        if package {
            let mut files = self.files();
            let found = files.find(|(_, file)| file.path.file_name().is_some_and(|found| found == name.as_str()));
            for name in found.map(|(_, file)| crate::library::options_of(&file.text)).into_iter().flatten() {
                add(0, name.into(), false);
            }
            let ask = name.as_str();
            for summary in self.reaches(id).flat_map(|reach| &reach.files).filter(|summary| summary.file_name() == ask)
            {
                summary.options().for_each(|name| add(1, name.into(), false));
            }
        }
        if keys.iter().any(|key| key.name == "@color") {
            let from = self.colors(id, start, &mut list);
            if from > start {
                out.start = from;
            }
        }
        out.items = list.finish(limit);
    }

    /// Types, fields, strings and keys in a bibliography.
    fn complete_entry<'a>(&'a self, id: FileId, file: &'a File, offset: usize, limit: usize, out: &mut Answer<'a>) {
        let text = file.text.as_str();
        let word = text[..offset].bytes().rev();
        let word = word.take_while(|byte| byte.is_ascii_alphanumeric() || b"-_:.+/".contains(byte)).count();
        let start = offset - word;
        let typed = &text[start..offset];
        out.start = start;
        let slashes = |at: usize| text[..at].bytes().rev().take_while(|&byte| byte == b'\\').count();
        let command = offset - text[..offset].bytes().rev().take_while(u8::is_ascii_alphabetic).count();
        if slashes(command) % 2 == 1 {
            out.start = command;
            out.items =
                self.commands(id, file, offset, (&text[..command - 1], &text[command..offset], &text[offset..]), limit);
            return;
        }
        let mut list = List::new(typed);
        let before = text[..start].trim_end_matches([' ', '\t']);
        let biblatex = self.uses_biblatex(id);
        if before.ends_with('@') {
            for kind in &known().entries {
                let needed = kind.required.iter().map(|names| kind.fitting(names, biblatex)[0]).enumerate();
                let fields: String = needed.map(|(at, name)| format!(",\n\t{name} = {{${}}}", at + 2)).collect();
                let class = u8::from(!biblatex && !kind.is_classic());
                if let Some(item) = list.add(class, kind.name, Sort::Environment, Source::None)
                    && !text[offset..].trim_start().starts_with(['{', '('])
                {
                    item.snippet = Some(format!("{}{{$1{fields},\n}}", kind.name));
                }
            }
            for special in ["string", "comment", "preamble"] {
                list.add(1, special, Sort::Environment, Source::None);
            }
            out.items = list.finish(limit);
            return;
        }
        let entries = crate::bib::entries(text);
        let Some(entry) = entries.iter().rfind(|entry| entry.open <= start && offset <= entry.to) else {
            return;
        };
        let part = |(from, to): (usize, usize)| &text[from..to];
        if entry.key.0 <= start && offset <= entry.key.1 {
            return;
        }
        // The last comma or equals sign outside of braces decides.
        let (mut depth, mut quoted, mut value) = (0usize, false, None);
        for (at, byte) in text[entry.open..start].bytes().enumerate() {
            match byte {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                b'"' if depth == 0 => quoted = !quoted,
                b',' if depth == 0 && !quoted => value = None,
                b'=' if depth == 0 && !quoted => value = Some(entry.open + at),
                _ => {}
            }
        }
        let Some(equals) = value else {
            let others = entry.fields.iter().filter(|field| field.name.0 != start);
            let used: Vec<String> = others.map(|field| part(field.name).to_ascii_lowercase()).collect();
            let kind = known().entry(part(entry.kind));
            let fitting = |all: fn(&'static EntryType) -> &'static [Vec<&'static str>]| {
                kind.into_iter()
                    .flat_map(move |kind| all(kind).iter().flat_map(move |names| kind.fitting(names, biblatex)))
            };
            let first = fitting(|kind| &kind.required).map(|name| (0, name));
            let common = fitting(|kind| &kind.common).map(|name| (1, name));
            let rest = &text[offset..];
            let equals = rest[rest_of_name(rest)..].trim_start().starts_with('=');
            for (class, name) in first.chain(common).chain(known().fields.iter().map(|name| (2, *name))) {
                if (typed.eq_ignore_ascii_case(name) || !used.iter().any(|field| field == name))
                    && let Some(item) = list.add(
                        class,
                        name,
                        Sort::Key,
                        known().about_field(name).map_or(Source::None, |about| Source::Text(about.into())),
                    )
                    && !equals
                {
                    item.snippet = Some(format!("{name} = {{$1}},$0"));
                }
            }
            out.items = list.finish(limit);
            return;
        };
        let name = text[entry.open..equals].trim_end();
        let name = &name[name.trim_end_matches(|letter: char| letter.is_ascii_alphanumeric()).len()..];
        let name = name.to_ascii_lowercase();
        if crate::bib::LINKS.contains(&name.as_str()) {
            out.items = self.names(id, offset, Space::Entry, typed, ("", ""), limit);
        } else if matches!(name.as_str(), "langid" | "pubstate") {
            let languages = known().settings("babel.sty").iter().filter(|key| !key.needs).map(|key| &*key.name);
            match name.as_str() {
                "langid" => list.words(languages, Sort::Value),
                _ => list.words(STATES, Sort::Value),
            }
            out.items = list.finish(limit);
        } else if depth == 0 && !quoted {
            for file in
                self.siblings(id).into_iter().filter_map(|id| self.file(id)).filter(|file| file.kind == FileKind::Bib)
            {
                let own = |(from, to): (usize, usize)| &file.text[from..to];
                for entry in crate::bib::entries(&file.text) {
                    if own(entry.kind).eq_ignore_ascii_case("string") {
                        for field in &entry.fields {
                            list.add(0, own(field.name), Sort::Value, Source::Text(own(field.value).into()));
                        }
                    }
                }
            }
            list.words(known().strings.iter().copied(), Sort::Value);
            out.items = list.finish(limit);
        }
    }
}
