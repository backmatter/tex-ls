//! Formatting. Only blanks change: every blank between two tokens gets a new
//! length, and no other byte is touched. So a formatted file prints what it
//! printed before, whatever the commands in it mean.
use crate::config::{Format, ItemIndent, LineEnding, MathWrap, Wrap};
use crate::dtx::Block;
use crate::hash::hash;
use crate::known::{Nature, arguments, known};
use crate::project::{File, FileId, FileKind, Project};
use crate::scan::{Fault, Kind, Wrappers, scan_short};
use crate::silence::Silence;
use crate::tokens::{CODE, KEEP, MATH, Mark, NAME, NONE, Natures, PROSE, Token, Tokens, tokens};
use crate::{bib, commands};
use std::collections::HashMap;

/// What of a file is wanted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    All,
    /// Only lines that touch one of these ranges.
    Lines(Vec<(u32, u32)>),
    /// Only the indentation of the line with this offset, after `\end{..}`.
    Indent(u32),
}

type Edits = Vec<(u32, u32, String)>;

struct Style {
    width: usize,
    indent: usize,
    item: ItemIndent,
    wrap: Wrap,
    math: MathWrap,
    line_end: &'static str,
    abbreviations: Vec<String>,
    /// `3.` is the third.
    ordinals: bool,
}

/// How many columns a text takes.
fn width(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    // Chinese, Japanese and Korean letters are two columns wide.
    let wide = |letter: char| matches!(letter as u32, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0x1F300..=0x1FAFF | 0x20000..=0x3FFFD);
    let mark = |letter: char| matches!(letter as u32, 0x300..=0x36F | 0x200B..=0x200F);
    text.chars().map(|letter| if mark(letter) { 0 } else { 1 + usize::from(wide(letter)) }).sum()
}

/// Shortened words that a sentence goes on after.
const ABBREVIATIONS: &[(&str, &str)] = &[
    (
        "en",
        "e.g. i.e. cf. vs. etc. al. resp. approx. ca. viz. fig. figs. eq. eqs. sec. secs. ch. chap. chaps. app. no. nos. vol. \
        vols. p. pp. ed. eds. dr. prof. mr. mrs. ms. st. jr. sr. thm. lem. def. prop. cor. ref. refs. tab. alg. art. par. inc. ltd. co. \
        dept. univ. jan. feb. mar. apr. jun. jul. aug. sep. sept. oct. nov. dec.",
    ),
    (
        "de",
        "z.b. d.h. u.a. usw. bzw. ca. vgl. abb. tab. nr. s. bd. hrsg. kap. dr. prof. sog. ggf. evtl. inkl. exkl. etc. o.ä. u.ä. i.d.r. \
        z.t. z.b. d.h. abs. art. aufl. bspw. dipl. ebd. einschl. gl. ing. jh. max. min. mind. mio. mrd. s.o. s.u. st. str. u.u. v.a. zzgl. \
        jan. feb. mär. apr. jun. jul. aug. sep. sept. okt. nov. dez.",
    ),
    (
        "fr",
        "p.ex. c.-à-d. cf. etc. m. mm. mme. mlle. fig. chap. éd. env. p. pp. vol. n. no. art. dr. pr. av. apr. janv. févr. avr. juil. sept. \
        oct. nov. déc.",
    ),
    (
        "es",
        "p.ej. sr. sra. srta. dr. dra. etc. cap. caps. fig. figs. pág. págs. núm. ej. vol. ed. art. aprox. ee.uu. ud. uds. av. prof. profa.",
    ),
    (
        "cs",
        "např. tj. atd. apod. tzv. resp. č. str. obr. tab. kap. viz. mj. tzn. popř. cca. ing. mgr. dr. prof. doc. s. r. sv. ed. roč. event.",
    ),
];

/// Languages that write a number with a dot for the first, the second and so on.
const ORDINALS: &[&str] =
    &["de", "cs", "sk", "pl", "da", "nb", "nn", "no", "fi", "hu", "sl", "hr", "sr", "et", "lv", "is", "tr"];

/// Commands that say something about the document. Each has its own line.
const ALONE: &[&str] = &[
    "title",
    "subtitle",
    "author",
    "date",
    "institute",
    "affil",
    "affiliation",
    "address",
    "email",
    "keywords",
    "publishers",
    "dedication",
    "subject",
    "titlehead",
    "logo",
    "titlegraphic",
    "frametitle",
    "framesubtitle",
    "caption",
    "captionof",
    "subcaption",
    "bibliography",
    "bibliographystyle",
];

/// Commands behind the end of a sentence that still belong to it.
const ATTACHED: &[&str] = &[
    "newline",
    "linebreak",
    "label",
    "parencite",
    "citep",
    "citealp",
    "autocite",
    "footcite",
    "supercite",
    "smartcite",
    "footnote",
    "footnotemark",
    "cites",
    "parencites",
    "autocites",
    "footcites",
];

/// Lines between the rows of a table.
const RULES: &[&str] = &[
    "hline",
    "toprule",
    "midrule",
    "bottomrule",
    "cline",
    "cmidrule",
    "specialrule",
    "addlinespace",
    "morecmidrules",
    "hhline",
    "endhead",
    "endfirsthead",
    "endfoot",
    "endlastfoot",
    "noalign",
    "Xhline",
    "firsthline",
    "lasthline",
    "tabucline",
    "arrayrulecolor",
];

/// Where a long formula can go on in the next line.
const RELATIONS: &[&str] = &[
    "le",
    "leq",
    "leqslant",
    "ge",
    "geq",
    "geqslant",
    "ne",
    "neq",
    "approx",
    "sim",
    "simeq",
    "cong",
    "equiv",
    "propto",
    "in",
    "notin",
    "subset",
    "subseteq",
    "supset",
    "supseteq",
    "to",
    "rightarrow",
    "longrightarrow",
    "Rightarrow",
    "Longrightarrow",
    "implies",
    "iff",
    "Leftrightarrow",
    "coloneqq",
    "ll",
    "gg",
    "prec",
    "succ",
    "pm",
    "mp",
    "cup",
    "cap",
    "vee",
    "wedge",
    "lor",
    "land",
    "oplus",
    "otimes",
];

impl Project {
    fn style(&self, id: FileId, file: &File, tab: Option<usize>) -> Style {
        let config = self.config(&file.path);
        let own = &config.format;
        let base: &Format = if config.source.as_os_str().is_empty() { &self.defaults } else { own };
        let folders = self.widths.iter().filter(|(folder, _)| file.path.starts_with(folder));
        let nearest = folders.max_by_key(|(folder, _)| folder.as_os_str().len());
        let [line_width, indent] =
            nearest.map_or([self.defaults.line_width, self.defaults.indent_width], |(_, widths)| *widths);
        let line_width = own.line_width.or(line_width);
        let line_end = match base.line_ending {
            LineEnding::Lf => "\n",
            LineEnding::Crlf => "\r\n",
            LineEnding::Native if cfg!(windows) => "\r\n",
            LineEnding::Native => "\n",
            LineEnding::Auto => match file.text.find('\n') {
                Some(at) if file.text[..at].ends_with('\r') => "\r\n",
                _ => "\n",
            },
        };
        let wrap = own.wrap.or(self.defaults.wrap);
        let wrap = Format { wrap, line_width, ..Format::default() }.wrap();
        let language = base.lang.as_deref().unwrap_or_else(|| self.habits(id).language);
        let language = language.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
        let list = ABBREVIATIONS.iter().find(|(name, _)| *name == language).unwrap_or(&ABBREVIATIONS[0]);
        let mut abbreviations: Vec<String> = list.1.split_whitespace().map(str::to_owned).collect();
        for name in ["default", &language] {
            abbreviations.extend(base.abbreviations.get(name).into_iter().flatten().map(|word| word.to_lowercase()));
        }
        Style {
            width: line_width.unwrap_or(80),
            indent: own.indent_width.or(tab).or(indent).unwrap_or(2),
            item: base.item_indent,
            math: match base.math_wrap {
                MathWrap::Auto if wrap == Wrap::Preserve => MathWrap::Preserve,
                MathWrap::Auto => MathWrap::Break,
                other => other,
            },
            wrap,
            line_end,
            abbreviations,
            ordinals: ORDINALS.contains(&language.as_str()),
        }
    }

    /// The edits that format a file, or why it is better left alone. `tab` is
    /// the indentation that the editor uses.
    pub fn format(&self, id: FileId, tab: Option<usize>, part: &Part) -> Result<Edits, String> {
        let file = self.file(id).ok_or("the file is not part of the project")?;
        if file.printed {
            return Err("a document prints this file as it is".to_owned());
        }
        let text = file.text.as_str();
        let line = |offset: u32| file.scan.lines.partition_point(|&start| start <= offset);
        if let Some(problem) = file.scan.problems.first().filter(|_| file.kind != FileKind::Source) {
            return Err(format!("line {} has a brace or an environment without its other half", line(problem.start)));
        }
        let alone = |at: usize| text.as_bytes().get(at + 1) != Some(&b'\n');
        if let Some(at) = memchr::memchr_iter(b'\r', text.as_bytes()).find(|&at| alone(at)) {
            return Err(format!("line {} ends with a carriage return alone", line(at as u32)));
        }
        // Only a line that ends an environment moves while somebody types.
        let ends = |at: u32| {
            let words = text[file.scan.lines[line(at) - 1] as usize..at as usize].trim_start();
            words.starts_with("\\end{") && words.ends_with('}')
        };
        if matches!(part, Part::Indent(at) if !ends(*at)) {
            return Ok(Vec::new());
        }
        let style = self.style(id, file, tab);
        let silence = Silence::read(text, &file.scan, file.kind == FileKind::Bib);
        let keeps = |start: u32, end: u32| silence.as_ref().is_some_and(|silence| silence.keeps(start, end));
        let mut edits = if file.kind == FileKind::Bib {
            entries(text, &style, &keeps)
        } else if let Some(halves) = &file.halves {
            halves
                .blocks
                .iter()
                .flat_map(|&block| self.format_block(file, &Block::new(text, block), &style, &keeps))
                .collect()
        } else {
            let tokens = self.tokens(file);
            if let Some(&open) = tokens.open_math.first() {
                return Err(format!(
                    "line {} starts a formula that does not end",
                    line(tokens.all[open as usize].start)
                ));
            }
            let class = file.scan.facts.iter().any(|fact| fact.kind == Kind::Class);
            let natures = &self.config(&file.path).natures;
            Layout::new(&tokens, &style, natures, self.wrappers(), class, &keeps).run()
        };
        edits.retain(|(start, end, new)| text[*start as usize..*end as usize] != **new);
        match part {
            Part::All => {}
            Part::Lines(ranges) => {
                let ranges: Vec<(u32, u32)> =
                    ranges.iter().map(|&(start, end)| (file.scan.lines[line(start) - 1], end)).collect();
                edits.retain(|(start, end, _)| ranges.iter().any(|range| *start <= range.1 && range.0 <= *end));
            }
            Part::Indent(at) => {
                let start = file.scan.lines[line(*at) - 1] as usize;
                let typed = &text[start..*at as usize];
                let first = (*at as usize - typed.trim_start().len()) as u32;
                let found = edits.into_iter().find(|(_, end, _)| *end == first);
                let new = found.and_then(|(.., new)| new.rsplit('\n').next().map(str::to_owned));
                return Ok(new.map(|new| (start as u32, first, new)).into_iter().collect());
            }
        }
        Ok(edits)
    }

    /// Documentation in a `.dtx` file. Its code stays as it is, and so does the
    /// indentation outside of environments, which is a matter of taste there.
    fn format_block(&self, file: &File, block: &Block, style: &Style, keeps: &dyn Fn(u32, u32) -> bool) -> Edits {
        let scan = scan_short(&block.text, false, Some(b'|'), self.wrappers());
        let natures = &self.config(&file.path).natures;
        let tokens = tokens(&block.text, &scan, false, self.wrappers(), natures);
        // Environments can go on behind the code.
        let halved = |fault| matches!(fault, Fault::OpenEnvironment | Fault::ExtraEnd | Fault::WrongEnd);
        if !tokens.open_math.is_empty() || !scan.problems.iter().all(|problem| halved(problem.fault)) {
            return Edits::new();
        }
        let keeps = |start: u32, end: u32| keeps(block.place(start), block.place(end));
        let mut layout = Layout::new(&tokens, style, natures, self.wrappers(), false, &keeps);
        layout.loose = true;
        let edits =
            layout.run().into_iter().filter(|(start, end, new)| block.text[*start as usize..*end as usize] != **new);
        edits.map(|edit| block.edit(edit)).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gap {
    /// Stays as it is.
    Keep,
    Space,
    /// A blank in running text, where a line may end. `true` if one does.
    Soft(bool),
    Line,
    Break,
}

/// Something that lines are indented in.
struct Level {
    /// The token that ends it.
    close: usize,
    /// Indentation of the line that it starts in.
    outer: usize,
    inner: usize,
    environment: bool,
    /// Behind an `\item`.
    item: bool,
    /// A program: its lines keep their places relative to each other, and all
    /// move by the same distance.
    code: Option<Shift>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shift {
    By(isize),
    /// Known with the first line: it goes to the indentation of the level.
    First,
}

struct Layout<'a> {
    tokens: &'a Tokens<'a>,
    all: &'a [Token],
    style: &'a Style,
    natures: &'a Natures,
    wrappers: &'a Wrappers,
    /// The file has the preamble of its document.
    class: bool,
    /// Lines outside of everything keep their indentation, and so do the ends
    /// of the text.
    loose: bool,
    keeps: &'a dyn Fn(u32, u32) -> bool,
    gaps: Vec<Gap>,
    /// Environments that stay within their line.
    inline: Vec<usize>,
    /// Blanks with a length of their own, and blanks where none was.
    exact: HashMap<usize, String>,
    insert: HashMap<usize, String>,
    /// More indentation for a line that starts with an empty cell.
    lead: HashMap<usize, usize>,
    levels: Vec<Level>,
    /// Columns of the end of the current line and of its first word.
    column: usize,
    indent: usize,
}

impl<'a> Layout<'a> {
    fn new(
        tokens: &'a Tokens<'a>,
        style: &'a Style,
        natures: &'a Natures,
        wrappers: &'a Wrappers,
        class: bool,
        keeps: &'a dyn Fn(u32, u32) -> bool,
    ) -> Self {
        Self {
            tokens,
            all: &tokens.all,
            style,
            natures,
            wrappers,
            class,
            loose: false,
            keeps,
            gaps: vec![Gap::Keep; tokens.all.len()],
            inline: Vec::new(),
            exact: HashMap::new(),
            insert: HashMap::new(),
            lead: HashMap::new(),
            levels: Vec::new(),
            column: 0,
            indent: 0,
        }
    }

    /// The name of the environment that a token opens.
    fn environment(&self, index: usize) -> Option<&'a str> {
        let token = &self.all[index];
        if token.mark != Mark::Word || token.mate == NONE || (token.mate as usize) < index {
            return None;
        }
        self.tokens.environment(index).or_else(|| {
            let known = self.wrappers.get(&hash(self.tokens.word(index)?.as_bytes()))?;
            known.iter().find(|wrapper| wrapper.kind == Kind::Begin).map(|wrapper| wrapper.prefix.as_str())
        })
    }

    fn nature(&self, name: &str) -> Option<Nature> {
        let key = hash(name.as_bytes());
        self.natures.get(&key).copied().or_else(|| known().nature(key))
    }

    /// The last token of a `\begin` with its name and arguments.
    fn head(&self, begin: usize, name: &str) -> usize {
        let written = self.tokens.word(begin) == Some("begin");
        let mut last = begin;
        if written {
            last = self.tokens.argument(begin).map_or(begin, |(_, close)| close);
        }
        let item = known().environments(hash(name.as_bytes())).next();
        // Of an unknown one, only what is right behind it is an argument.
        let mut needed = item.map(|item| arguments(item.signature).filter(|argument| !argument.optional).count());
        while let Some(next) = self.tokens.after(last) {
            let token = &self.all[next];
            let near = token.start == self.all[last].end;
            let takes = match token.mark {
                // The label in `\beq{eq:one}`.
                Mark::Open if !written && near && self.all.get(next + 1).is_some_and(|name| name.is(NAME)) => true,
                Mark::Open => near && needed.is_none() || needed.is_some_and(|needed| needed > 0),
                Mark::Left => near || item.is_some_and(|item| item.signature.starts_with('[') && last < begin + 4),
                _ => near && token.is(NAME) && token.mark == Mark::Text,
            };
            if !takes || token.mark != Mark::Text && token.mate == NONE {
                break;
            }
            if token.mark == Mark::Open {
                needed = needed.map(|needed| needed.saturating_sub(1));
            }
            last = if token.mark == Mark::Text { next } else { token.mate as usize };
        }
        last
    }

    /// The last token of a command with its arguments.
    fn tail(&self, word: usize) -> usize {
        self.tokens.groups(word).last().map_or(word, |(_, close)| close)
    }

    fn has_line(&self, from: usize, to: usize) -> bool {
        self.all[from..to].iter().any(|token| matches!(token.mark, Mark::Line | Mark::Break))
    }

    fn before(&mut self, index: usize) {
        if index > 0 && matches!(self.gaps[index - 1], Gap::Space | Gap::Soft(_)) && self.all[index - 1].mark.is_blank()
        {
            self.gaps[index - 1] = Gap::Line;
        }
    }

    fn after(&mut self, index: usize) {
        let blank = index + 1;
        let comment = self.all.get(blank + 1).is_some_and(|next| next.mark == Mark::Comment);
        if blank < self.all.len()
            && self.all[blank].mark.is_blank()
            && matches!(self.gaps[blank], Gap::Space | Gap::Soft(_))
            && !comment
        {
            self.gaps[blank] = Gap::Line;
        }
    }

    fn natural(&self, index: usize, running: bool) -> Gap {
        let token = &self.all[index];
        let text = self.tokens.str(index);
        // `\` at the end of a line has the line end in it, and an empty line can
        // follow.
        let after_line =
            index > 0 && self.all[index - 1].mark == Mark::Symbol && self.tokens.str(index - 1).ends_with('\n');
        if token.is(KEEP) || after_line || (self.keeps)(token.start, token.end) {
            return Gap::Keep;
        }
        let comment =
            |at: Option<usize>| at.and_then(|at| self.all.get(at)).is_some_and(|token| token.mark == Mark::Comment);
        match token.mark {
            Mark::Break => Gap::Break,
            // At the start of a file, a line end is an empty line.
            Mark::Line if index == 0 || index + 1 == self.all.len() => Gap::Line,
            _ if index == 0 => Gap::Space,
            // `\lstinline |x|`
            Mark::Space if self.all.get(index + 1).is_some_and(|next| next.mark == Mark::Raw) => Gap::Keep,
            Mark::Line
                if token.flags & (CODE | NAME) != 0 || comment(index.checked_sub(1)) || comment(Some(index + 1)) =>
            {
                Gap::Line
            }
            Mark::Space if token.flags & (CODE | NAME) != 0 || comment(Some(index + 1)) => Gap::Keep,
            _ if running && self.style.wrap != Wrap::Preserve => Gap::Soft(token.mark == Mark::Line),
            Mark::Line => Gap::Line,
            // Spaces before the text can be there to line something up.
            _ if token.flags & (PROSE | MATH) == 0 && text.len() > 1 => Gap::Keep,
            _ => Gap::Space,
        }
    }

    /// Decides for each blank whether it is a line end.
    fn plan(&mut self) {
        let mut around: Vec<usize> = Vec::new();
        let sections = commands::table();
        let mut spots: Vec<(usize, Option<usize>)> = Vec::new();
        for index in 0..self.all.len() {
            let token = self.all[index];
            while around.last().is_some_and(|&open| self.all[open].mate as usize <= index) {
                around.pop();
            }
            if token.mark.is_blank() {
                // Formulas within a line are part of the text around them.
                let formula = around.iter().rfind(|&&open| self.all[open].mark == Mark::Math);
                let inline = formula
                    .is_some_and(|&open| matches!(self.tokens.str(open), "$" | "\\(") && self.all[open].is(PROSE));
                let cells = around.iter().rfind(|&&open| self.all[open].mark == Mark::Word);
                let cells =
                    cells.and_then(|&open| self.nature(self.environment(open)?)).is_some_and(Nature::has_columns);
                let inside = index > 0
                    && matches!(self.all[index - 1].mark, Mark::Open | Mark::Left)
                    && self.all[index - 1].mate != NONE
                    || self
                        .all
                        .get(index + 1)
                        .is_some_and(|next| matches!(next.mark, Mark::Close | Mark::Right) && next.mate != NONE);
                self.gaps[index] = match self.natural(index, !cells && (token.is(PROSE) || inline)) {
                    // A line end next to a brace makes a block of the group.
                    Gap::Soft(true) if inside => Gap::Line,
                    Gap::Soft(false) if inside => Gap::Space,
                    gap => gap,
                };
                continue;
            }
            let spot = match token.mark {
                Mark::Word => {
                    let word = &self.tokens.str(index)[1..];
                    token.mate != NONE
                        || word == "item"
                        || matches!(sections.role(hash(word.as_bytes())), Some(commands::Role::Section(_)))
                }
                Mark::Symbol => self.tokens.str(index) == "\\\\",
                Mark::Math => matches!(self.tokens.str(index), "\\[" | "$$"),
                _ => false,
            };
            if spot && !token.is(CODE) {
                spots.push((index, around.last().copied()));
            }
            if token.mate != NONE && token.mate as usize > index {
                around.push(index);
            }
        }
        if self.style.wrap != Wrap::Preserve {
            self.keep_commands_apart();
        }
        for (index, parent) in spots {
            self.place(index, parent);
        }
    }

    /// Whether tokens are nothing but commands, such as `\maketitle`.
    fn is_bare(&self, start: usize, end: usize) -> bool {
        use commands::Role::{Cite, Gloss, InlineCode, Ref, RefList, RefOption, Verb};
        let table = commands::table();
        let flows = |index: usize| {
            let word = &self.tokens.str(index)[1..];
            let key = hash(word.as_bytes());
            matches!(table.role(key), Some(Cite | Gloss | InlineCode(_) | Ref | RefList | RefOption | Verb))
                || known().commands(key).any(|item| item.symbol)
                || matches!(word, "LaTeX" | "TeX" | "footnote" | "ldots" | "dots" | "and")
        };
        let texty = |index: usize| {
            let token = &self.all[index];
            match token.mark {
                _ if token.is(MATH) => true,
                Mark::Text => token.is(PROSE) && !token.is(NAME),
                Mark::Math | Mark::Tie | Mark::Raw => true,
                Mark::Word => token.mate == NONE && flows(index),
                _ => false,
            }
        };
        // `\verb|` without its end takes what comes behind it in the line.
        let open = |index: usize| {
            let word = self.tokens.word(index).map(|word| table.role(hash(word.as_bytes())));
            matches!(word, Some(Some(Verb | InlineCode(_))))
                && self.all.get(index + 1).is_none_or(|next| next.mark != Mark::Raw)
        };
        start < end && (!(start..end).any(texty) || (start..end).any(open))
    }

    /// Whether a token is a command that has a line of its own if it is at the
    /// start or the end of one.
    fn is_alone(&self, index: usize) -> bool {
        self.tokens.word(index).is_some_and(|word| ALONE.contains(&word)) && !self.all[index].is(CODE | MATH)
    }

    /// Lines with nothing but commands stay lines.
    fn keep_commands_apart(&mut self) {
        let mut bare: Vec<(usize, usize)> = Vec::new();
        let mut start = 0;
        for index in 0..=self.all.len() {
            if self.all.get(index).is_none_or(|token| matches!(token.mark, Mark::Line | Mark::Break)) {
                if self.is_bare(start, index) {
                    bare.push((start, index));
                }
                start = index + 1;
            }
        }
        bare.extend(
            (0..self.all.len()).filter(|&index| self.is_alone(index)).map(|index| (index, self.tail(index) + 1)),
        );
        for (start, end) in bare {
            for gap in [start.checked_sub(1), Some(end)].into_iter().flatten() {
                if let Some(gap @ Gap::Soft(true)) = self.gaps.get_mut(gap) {
                    *gap = Gap::Line;
                }
            }
        }
    }

    /// Puts what deserves it on lines of its own, where a blank allows that.
    fn place(&mut self, index: usize, parent: Option<usize>) {
        let token = self.all[index];
        let word = self.tokens.str(index);
        let within = parent.is_some_and(|parent| self.inline.contains(&parent));
        let outside =
            !within && parent.is_none_or(|parent| self.all[parent].mark == Mark::Word && !self.all[index].is(MATH));
        if let Some(name) = self.environment(index) {
            let end = token.mate as usize;
            let nature = self.nature(name);
            let cell =
                parent.and_then(|parent| self.nature(self.environment(parent)?)).is_some_and(Nature::has_columns);
            if !self.has_line(index, end) && (!outside || cell) {
                self.inline.push(index);
                // With a line end in it, the next run would lay it out as a block.
                for gap in self.gaps[index..end].iter_mut().filter(|gap| matches!(gap, Gap::Soft(_))) {
                    *gap = Gap::Space;
                }
                return;
            }
            let closed = match self.tokens.word(end) {
                Some("end") => self.tokens.argument(end).map_or(end, |(_, close)| close),
                _ => end,
            };
            if outside && !cell {
                self.before(index);
                self.after(closed);
            }
            if nature != Some(Nature::Raw) {
                self.after(self.head(index, name));
                self.before(end);
            }
            return;
        }
        match word {
            "\\item" if within => {}
            "\\item" => self.before(index),
            "\\\\" => {
                let mut last = index;
                while let Some(next) = self.all.get(last + 1) {
                    let text = self.tokens.str(last + 1);
                    match next.mark {
                        Mark::Text if text == "*" => last += 1,
                        Mark::Left if next.mate != NONE => last = next.mate as usize,
                        _ => break,
                    }
                }
                let inline = within || parent.is_none_or(|parent| self.all[parent].mark != Mark::Word);
                let rule = self
                    .tokens
                    .after(last)
                    .and_then(|next| self.tokens.word(next))
                    .is_some_and(|word| RULES.contains(&word));
                if !(inline || rule && self.style.wrap == Wrap::Preserve) || parent.is_none() {
                    self.after(last);
                }
            }
            "\\[" | "$$" if token.mate != NONE && token.mate as usize > index => {
                let end = token.mate as usize;
                if outside {
                    self.before(index);
                    self.after(end);
                }
                if self.has_line(index, end) {
                    self.after(index);
                    self.before(end);
                }
            }
            _ if token.mate == NONE && outside && !word.starts_with("\\\\") && word != "\\[" => {
                self.before(index);
                let last = self.tail(index);
                if last > index && self.tokens.after(last).and_then(|next| self.tokens.word(next)) != Some("label") {
                    self.after(last);
                }
            }
            _ => {}
        }
    }

    fn run(mut self) -> Edits {
        let mut out = Edits::new();
        if self.all.iter().all(|token| token.mark.is_blank()) {
            return out;
        }
        self.plan();
        for index in 0..self.all.len() {
            let token = self.all[index];
            if !token.mark.is_blank() {
                self.enter(index);
                let text = self.tokens.str(index);
                match text.rfind('\n') {
                    Some(at) => {
                        self.column = width(&text[at + 1..]);
                        self.indent = text[at + 1..].len() - text[at + 1..].trim_start().len();
                        if self.style.line_end != "\n" || text.contains('\r') {
                            self.line_ends(token, &mut out);
                        }
                    }
                    None => self.column += width(text),
                }
                if let Some(new) = self.insert.remove(&index) {
                    match new.rfind('\n') {
                        Some(at) => {
                            self.column = new.len() - at - 1;
                            self.indent = self.column;
                        }
                        None => self.column += new.len(),
                    }
                    out.push((token.end, token.end, new));
                }
                continue;
            }
            if matches!(self.gaps[index], Gap::Soft(_)) {
                self.fill(index);
            }
            let new = self.blank(index);
            match new.rfind('\n') {
                Some(at) => {
                    self.column = new.len() - at - 1;
                    self.indent = self.column;
                }
                None => self.column += new.len(),
            }
            if index == 0 {
                self.indent = self.column;
            }
            out.push((token.start, token.end, new));
        }
        // TeX ends the last line itself, but other programs do not.
        if !self.loose
            && let Some(last) = self.all.last()
            && !last.mark.is_blank()
            && !self.tokens.str(self.all.len() - 1).ends_with('\n')
            && !(self.keeps)(last.start, last.end)
        {
            out.push((last.end, last.end, self.style.line_end.to_owned()));
        }
        out
    }

    /// Changes the line ends inside of a text that TeX reads as it is.
    fn line_ends(&self, token: Token, out: &mut Edits) {
        let text = &self.tokens.text[token.start as usize..token.end as usize];
        if (self.keeps)(token.start, token.end) {
            return;
        }
        for (at, _) in text.match_indices('\n') {
            let start = if text[..at].ends_with('\r') { at - 1 } else { at };
            out.push((token.start + start as u32, token.start + at as u32 + 1, self.style.line_end.to_owned()));
        }
    }

    /// The new text of a blank.
    fn blank(&self, index: usize) -> String {
        let old = self.tokens.str(index);
        if let Some(exact) = self.exact.get(&index) {
            return exact.clone();
        }
        let gap = self.gaps[index];
        let lines = match gap {
            Gap::Keep => return old.to_owned(),
            Gap::Space | Gap::Soft(_) | Gap::Line => 1,
            Gap::Break => 2,
        };
        if self.loose && (index == 0 || index + 1 == self.all.len()) {
            return old.to_owned();
        }
        // A paragraph that starts or ends with an included file has to stay.
        if index == 0 {
            return if self.class || gap == Gap::Space { String::new() } else { self.style.line_end.to_owned() };
        }
        if index + 1 == self.all.len() {
            return self.style.line_end.repeat(if self.class { 1 } else { lines });
        }
        if matches!(gap, Gap::Space | Gap::Soft(_)) {
            return " ".to_owned();
        }
        let mut new = self.style.line_end.repeat(lines);
        match self.indentation(index) {
            Some(columns) => new.push_str(&" ".repeat(columns + self.lead.get(&index).copied().unwrap_or(0))),
            None => new.push_str(&old[old.rfind('\n').map_or(0, |at| at + 1)..]),
        }
        new
    }

    /// Columns that a line starts at which a token begins, in the source.
    fn written(&self, start: u32) -> usize {
        let text = &self.tokens.text[..start as usize];
        let line = &text[text.rfind('\n').map_or(0, |at| at + 1)..];
        let blank = line.bytes().take_while(|byte| matches!(byte, b' ' | b'\t'));
        blank.map(|byte| if byte == b'\t' { self.style.indent } else { 1 }).sum()
    }

    /// Indentation of the line behind a blank, `None` to leave it.
    fn indentation(&self, blank: usize) -> Option<usize> {
        let next = blank + 1;
        if let Some(level) = self.levels.iter().find(|level| level.code.is_some()) {
            if level.close == next && level.environment {
                return Some(level.outer);
            }
            return match level.code {
                Some(Shift::By(0)) | None => None,
                Some(Shift::By(by)) => Some(self.written(self.all[next].start).saturating_add_signed(by)),
                Some(Shift::First) => Some(level.inner),
            };
        }
        if self.all[blank].is(CODE) {
            return None;
        }
        let Some(level) = self.levels.last() else {
            return if self.loose { None } else { Some(0) };
        };
        if level.close == next {
            return Some(level.outer);
        }
        let hang = match self.style.item {
            _ if !level.item || self.tokens.word(next) == Some("item") => 0,
            ItemIndent::Hang => 6,
            ItemIndent::Indent => self.style.indent,
            ItemIndent::None => 0,
        };
        Some(level.inner + hang)
    }

    /// Follows what a token opens or closes.
    fn enter(&mut self, index: usize) {
        while self.levels.last().is_some_and(|level| level.close <= index) {
            self.levels.pop();
        }
        // The first line of a program says how far all of it moves.
        if let Some(level) = self.levels.iter_mut().find(|level| level.code == Some(Shift::First))
            && index > 0
            && matches!(self.all[index - 1].mark, Mark::Line | Mark::Break)
        {
            let inner = level.inner as isize;
            let written = self.written(self.all[index].start) as isize;
            let level = self.levels.iter_mut().find(|level| level.code == Some(Shift::First)).expect("just found");
            level.code = Some(Shift::By(inner - written));
        }
        if self.levels.iter().any(|level| level.code.is_some()) {
            return;
        }
        let token = self.all[index];
        if self.tokens.word(index) == Some("item")
            && let Some(level) = self.levels.last_mut().filter(|level| level.environment)
        {
            level.item = true;
        }
        if token.mate == NONE || token.mate as usize <= index {
            return;
        }
        let close = token.mate as usize;
        let inner = self.indent + self.style.indent;
        let mut level = Level { close, outer: self.indent, inner, environment: false, item: false, code: None };
        match token.mark {
            Mark::Word => {
                let Some(name) = self.environment(index) else {
                    return;
                };
                level.environment = true;
                match self.nature(name) {
                    Some(Nature::Raw) => return,
                    Some(Nature::Code) => level.code = Some(Shift::First),
                    nature => {
                        if name == "document" {
                            level.inner = self.indent;
                        }
                        if nature.is_some_and(Nature::has_columns) && !self.inline.contains(&index) {
                            self.line_up(index, name, inner);
                        } else if nature == Some(Nature::Math) {
                            self.wrap_formula(self.head(index, name), close, inner);
                        }
                    }
                }
            }
            Mark::Math if matches!(self.tokens.str(index), "\\[" | "$$") => self.wrap_formula(index, close, inner),
            Mark::Open | Mark::Left => {
                let inside = &self.all[index + 1..=close];
                // One of the braces is alone in its line.
                let block = match inside {
                    [first, ..] if first.mark == Mark::Line => true,
                    [.., last, _] if matches!(last.mark, Mark::Line | Mark::Break) => true,
                    [first, second, ..] => first.mark == Mark::Comment && second.mark == Mark::Line,
                    _ => false,
                };
                if inside[0].is(CODE) && !token.is(CODE) {
                    let by = self.indent as isize - self.written(token.start) as isize;
                    level.code = Some(Shift::By(by));
                } else if !block && !inside[0].is(NAME) {
                    return;
                }
            }
            _ => return,
        }
        self.levels.push(level);
    }

    /// Width of the tokens `from..=to` on one line, `None` if they cannot be.
    fn span(&self, from: usize, to: usize) -> Option<usize> {
        let (sum, whole) = self.first_line(from, to);
        whole.then_some(sum)
    }

    /// Width of what is on the first line of some tokens, and whether that is
    /// all of them.
    fn first_line(&self, from: usize, to: usize) -> (usize, bool) {
        let mut sum = 0;
        for index in from..=to {
            let token = &self.all[index];
            sum += match self.gaps[index] {
                _ if token.mark == Mark::Comment => return (sum, false),
                _ if !token.mark.is_blank() => match self.tokens.str(index).split_once('\n') {
                    Some((start, _)) => return (sum + width(start), false),
                    None => width(self.tokens.str(index)),
                },
                Gap::Line | Gap::Break => return (sum, false),
                Gap::Keep if token.mark != Mark::Space => return (sum, false),
                Gap::Keep => (token.end - token.start) as usize,
                Gap::Space | Gap::Soft(_) => 1,
            };
        }
        (sum, true)
    }

    /// Chooses the line ends in running text from a soft blank to the next line
    /// end that is certain.
    fn fill(&mut self, first: usize) {
        let mut soft = vec![first];
        let mut widths = Vec::new();
        let mut last = first;
        let inner = self.indentation(first).unwrap_or(0) + self.style.indent;
        for index in first + 1..=self.all.len() {
            // How long a formula in a group is depends on its own line ends.
            if let Some(&Token { mate, .. }) = self.all.get(index)
                && mate != NONE
                && mate as usize > index
                && let Some(name) = self.environment(index)
                && self.nature(name) == Some(Nature::Math)
            {
                self.wrap_formula(self.head(index, name), mate as usize, inner);
            }
            let ends = match self.all.get(index) {
                None => true,
                Some(token) if token.mark.is_blank() => match self.gaps[index] {
                    Gap::Line | Gap::Break => true,
                    Gap::Keep => {
                        token.mark != Mark::Space
                            || self.all.get(index + 1).is_some_and(|next| next.mark == Mark::Comment)
                    }
                    Gap::Soft(_) => {
                        widths.push(self.first_line(last + 1, index - 1).0);
                        soft.push(index);
                        last = index;
                        false
                    }
                    Gap::Space => false,
                },
                Some(token) => {
                    token.mark == Mark::Comment
                        || matches!(token.mark, Mark::Raw | Mark::Symbol) && self.tokens.str(index).contains('\n')
                }
            };
            if ends {
                // The first line of what TeX reads as it is stands here as well.
                let raw = self.all.get(index).is_some_and(|token| matches!(token.mark, Mark::Raw | Mark::Symbol));
                widths.push(self.first_line(last + 1, if raw { index } else { index - 1 }).0);
                break;
            }
        }
        let indent = self.indentation(first).unwrap_or(0);
        let breaks: Vec<bool> = match self.style.wrap {
            Wrap::Sentence | Wrap::Semantic => {
                let stays = |gap: usize| self.style.wrap == Wrap::Semantic && self.gaps[gap] == Gap::Soft(true);
                soft.iter().map(|&gap| stays(gap) || self.ends_sentence(gap)).collect()
            }
            Wrap::Stable => {
                let old = soft.iter().map(|&gap| self.gaps[gap] == Gap::Soft(true)).collect();
                self.settled(&soft, &widths, old, indent)
            }
            _ => {
                let mut column = self.column;
                let next = |&word: &usize| {
                    let full = column + 1 + word > self.style.width && column > indent;
                    column = if full { indent } else { column + 1 } + word;
                    full
                };
                widths.iter().map(next).collect()
            }
        };
        for (gap, ends) in soft.into_iter().zip(breaks) {
            self.gaps[gap] = if ends { Gap::Line } else { Gap::Space };
        }
    }

    /// The line ends of [`Wrap::Stable`]. The next run keeps commands on lines
    /// of their own, so what that does to the lines around them is part of this.
    fn settled(&self, soft: &[usize], widths: &[usize], mut old: Vec<bool>, indent: usize) -> Vec<bool> {
        let mut certain = vec![false; soft.len()];
        loop {
            let (mut start, mut column) = (0, self.column);
            for end in 0..=soft.len() {
                if end < soft.len() && !certain[end] {
                    continue;
                }
                let new = stable(column, indent, &widths[start..end], &old[start..end], self.style.width);
                old[start..end].copy_from_slice(&new);
                if end < soft.len() {
                    (start, column) = (end + 1, indent + widths[end]);
                }
            }
            let ends_line = |index: usize| match soft.binary_search(&index) {
                Ok(at) => old[at],
                Err(_) if !self.all[index].mark.is_blank() => false,
                Err(_) => match self.gaps[index] {
                    Gap::Line | Gap::Break => true,
                    Gap::Keep => self.all[index].mark != Mark::Space,
                    Gap::Space | Gap::Soft(_) => false,
                },
            };
            let mut start = (0..soft[0]).rfind(|&index| ends_line(index)).map_or(0, |index| index + 1);
            let mut changed = false;
            while start <= soft[soft.len() - 1] + 1 {
                let end = (start..self.all.len()).find(|&index| ends_line(index)).unwrap_or(self.all.len());
                let bare = self.is_bare(start, end);
                let alone = |index: &usize| self.is_alone(*index);
                let first = bare || alone(&start);
                let last = bare || (start..end).filter(alone).any(|index| self.tail(index) + 1 == end);
                for gap in [if first { start.checked_sub(1) } else { None }, last.then_some(end)].into_iter().flatten()
                {
                    if let Ok(at) = soft.binary_search(&gap) {
                        changed |= !std::mem::replace(&mut certain[at], true);
                    }
                }
                start = end + 1;
            }
            if !changed {
                return old;
            }
        }
    }

    /// Whether a sentence ends at a blank.
    fn ends_sentence(&self, blank: usize) -> bool {
        if self.all[blank].is(MATH) {
            return false;
        }
        let mut last = blank;
        while last > 0 && self.all[last - 1].mark == Mark::Close {
            last -= 1;
        }
        let Some(before) = last.checked_sub(1).filter(|&before| self.all[before].mark == Mark::Text) else {
            return false;
        };
        let word = self.tokens.str(before).trim_end_matches([')', '\'', '"', '”', '’', '»', '“']);
        let ends = match word.chars().last() {
            Some('!' | '?' | '…' | '。') => true,
            Some('.') => {
                let word = word.trim_start_matches(['(', '`', '"', '„', '“', '«', '\'']);
                let short = self.style.abbreviations.iter().any(|known| word.to_lowercase() == *known);
                let letters = word.trim_end_matches('.');
                // `J. Smith` and `U.S.`, but also `z. B.` and `3. Oktober`.
                let single = letters.chars().count() == 1;
                let initial = single && letters.chars().all(char::is_uppercase) || letters.contains('.');
                let next = self.all.get(blank + 1).map_or("", |_| self.tokens.str(blank + 1));
                let pair =
                    single && next.chars().nth(1) == Some('.') && next.chars().all(|c| c == '.' || c.is_alphabetic());
                let ordinal = self.style.ordinals
                    && (letters.len() < 3 && letters.bytes().all(|byte| byte.is_ascii_digit())
                        || single && letters.chars().all(char::is_alphabetic));
                !short && !initial && !pair && !ordinal
            }
            _ => false,
        };
        let Some(next) = self.all.get(blank + 1).filter(|_| ends) else {
            return false;
        };
        let text = self.tokens.str(blank + 1);
        match next.mark {
            Mark::Word if text == "\\cite" => self.gaps[blank] == Gap::Soft(true),
            Mark::Word => !ATTACHED.contains(&text.trim_start_matches('\\')),
            Mark::Symbol => text != "\\\\",
            Mark::Text => !text.starts_with(char::is_lowercase),
            _ => true,
        }
    }

    /// Puts a formula on one line, or breaks it before relations.
    fn wrap_formula(&mut self, open: usize, close: usize, inner: usize) {
        if self.style.math == MathWrap::Preserve || close <= open + 1 {
            return;
        }
        let first = open + 1 + usize::from(self.all[open + 1].mark.is_blank());
        let last = close - 1 - usize::from(self.all[close - 1].mark.is_blank());
        let mut index = first;
        // Rows, comments and larger parts have lines for a reason.
        while index <= last {
            let token = &self.all[index];
            let text = self.tokens.str(index);
            let fixed = matches!(token.mark, Mark::Break | Mark::Comment | Mark::Tab) || text == "\\\\";
            if fixed
                || token.mark == Mark::Word
                    && token.mate != NONE
                    && self.has_line(index, close.min(token.mate.max(token.start) as usize))
            {
                return;
            }
            index += 1;
        }
        let mut depth = 0usize;
        let mut places = Vec::new();
        for index in first..=last {
            let token = &self.all[index];
            if token.mark.is_blank() {
                if self.gaps[index] != Gap::Keep {
                    self.gaps[index] = Gap::Space;
                }
                let next = self.tokens.str(index + 1);
                let relation = match next.strip_prefix('\\') {
                    Some(word) => RELATIONS.contains(&word),
                    None => next.starts_with(['=', '<', '>', '+', '-', ':']),
                };
                if depth == 0 && relation && self.gaps[index] == Gap::Space {
                    places.push(index);
                }
            } else if token.mate != NONE {
                depth = if token.mate as usize > index { depth + 1 } else { depth.saturating_sub(1) };
            } else {
                match self.tokens.str(index) {
                    "\\left" => depth += 1,
                    "\\right" => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
        }
        let fits = self.span(first, last).is_none_or(|width| inner + width <= self.style.width);
        if self.style.math == MathWrap::SingleLine || fits {
            return;
        }
        for blank in [open + 1, close - 1] {
            if self.all[blank].mark.is_blank() && self.gaps[blank] == Gap::Space {
                self.gaps[blank] = Gap::Line;
            }
        }
        let mut column = inner;
        let mut from = first;
        for (number, &place) in places.iter().enumerate() {
            let end = places.get(number + 1).map_or(last, |&next| next - 1);
            if number == 0 {
                column += self.span(from, place - 1).unwrap_or(0);
            }
            from = place + 1;
            let next = self.span(from, end).unwrap_or(0);
            if column + 1 + next > self.style.width && column > inner {
                self.gaps[place] = Gap::Line;
                column = inner + next;
            } else {
                column += 1 + next;
            }
        }
    }

    /// Gives the cells of a table or a formula the same width in all rows.
    fn line_up(&mut self, begin: usize, name: &str, inner: usize) {
        let end = self.all[begin].mate as usize;
        if (self.keeps)(self.all[begin].start, self.all[end].end) {
            return;
        }
        let is_table = self.nature(name) == Some(Nature::Table);
        let rows = self.rows(self.head(begin, name) + 1, end);
        let mut columns: Vec<usize> = Vec::new();
        let mut tight: Vec<bool> = Vec::new();
        for row in rows.iter().filter(|row| row.cells.len() > 1) {
            let mut column = 0;
            for (number, cell) in row.cells.iter().enumerate() {
                if columns.len() < column + cell.span {
                    columns.resize(column + cell.span, 0);
                    tight.resize(column + cell.span, !is_table);
                }
                if cell.span == 1 {
                    columns[column] = columns[column].max(cell.width);
                }
                if number > 0 && cell.first.is_some() {
                    let tab = row.cells[number - 1].tab.expect("a cell follows");
                    tight[column] &= !self.all[tab + 1].mark.is_blank();
                }
                column += cell.span;
            }
        }
        // `a &= b` is how people write equations, and `a & b` tables.
        let gap = |column: usize| if tight[column] { "" } else { " " };
        let total = |columns: &[usize]| inner + columns.iter().sum::<usize>() + columns.len() * 3;
        let fits = total(&columns) <= self.style.width;
        // What comes behind a wide `\multicolumn` lines up as well, if there is
        // room for it.
        let mut wide: Vec<(usize, usize, usize)> = Vec::new();
        for row in &rows {
            let mut column = 0;
            for cell in &row.cells {
                if cell.span > 1 && cell.tab.is_some() {
                    wide.push((cell.span, column, cell.width));
                }
                column += cell.span;
            }
        }
        if fits && !wide.is_empty() {
            wide.sort_unstable();
            let mut widened = columns.clone();
            for (span, column, width) in wide {
                let there = widened[column..column + span].iter().sum::<usize>() + (span - 1) * 3;
                widened[column + span - 1] += width.saturating_sub(there);
            }
            if total(&widened) <= self.style.width {
                columns = widened;
            }
        }
        // Rows start lines, or there would be nothing to line up.
        if fits && known().environments(hash(name.as_bytes())).next().is_some() {
            for row in rows.iter().filter(|row| row.cells.len() > 1) {
                let before = row.start - 1;
                let first = self.tokens.str(row.start);
                if !self.all[before].mark.is_blank()
                    && !(self.keeps)(self.all[before].start, self.all[row.start].end)
                    && !first.starts_with(['[', '*'])
                {
                    self.insert.insert(before, format!("{}{}", self.style.line_end, " ".repeat(inner)));
                }
            }
        }
        for row in rows.iter().filter(|row| row.cells.len() > 1 || row.end.is_some()) {
            if !fits {
                for index in row.start..row.end.unwrap_or(row.start) {
                    let near = |at: usize| self.all[at].mark == Mark::Tab || Some(at) == row.end;
                    if self.all[index].mark == Mark::Space && (near(index + 1) || index > 0 && near(index - 1)) {
                        self.gaps[index] = Gap::Keep;
                    }
                }
                continue;
            }
            let mut column = 0;
            for (number, cell) in row.cells.iter().enumerate() {
                let wanted = match columns.get(column..column + cell.span) {
                    Some(all) if row.cells.len() > 1 => all.iter().sum::<usize>() + (cell.span - 1) * 3,
                    _ => cell.width,
                };
                let next_column = column + cell.span;
                let is_last = number + 1 == row.cells.len();
                let full = next_column == columns.len();
                let padding = if is_last && !full { 0 } else { wanted.saturating_sub(cell.width) };
                let Some(stop) = cell.tab.or(row.end) else {
                    break;
                };
                let before = number.checked_sub(1).and_then(|before| row.cells[before].tab);
                match (cell.first, before) {
                    (Some((_, last)), _) => self.space(last, stop, " ".repeat(padding + 1)),
                    // An empty cell: one blank does for both of its sides.
                    (None, Some(tab)) => {
                        let empty = if wanted == 0 {
                            gap(column).to_owned()
                        } else {
                            format!("{}{} ", gap(column), " ".repeat(padding))
                        };
                        self.space(tab, stop, empty);
                    }
                    (None, None) if wanted > 0 && stop > 0 && self.gaps[stop - 1] == Gap::Line => {
                        self.lead.insert(stop - 1, wanted + 1);
                    }
                    _ => {}
                }
                if let Some(next) = row.cells.get(number + 1)
                    && let Some((first, _)) = next.first
                {
                    self.space(stop, first, gap(next_column.min(columns.len() - 1)).to_owned());
                }
                column = next_column;
            }
        }
    }

    /// Sets the blank between two tokens, whether there is one or not.
    fn space(&mut self, before: usize, after: usize, new: String) {
        if after == before + 1 {
            if !new.is_empty() {
                self.insert.insert(before, new);
            }
        } else if self.all[before + 1].mark == Mark::Space && self.gaps[before + 1] != Gap::Line {
            self.exact.insert(before + 1, new);
        }
    }

    /// The rows of a table that are each on one line.
    fn rows(&mut self, from: usize, end: usize) -> Vec<Row> {
        let mut out = Vec::new();
        let mut index = from;
        while index < end {
            // Lines between rows, and comments.
            loop {
                while index < end && (self.all[index].mark.is_blank() || self.all[index].mark == Mark::Comment) {
                    index += 1;
                }
                if index >= end || !self.tokens.word(index).is_some_and(|word| RULES.contains(&word)) {
                    break;
                }
                let mut last = index;
                while let Some(next) = self.all.get(last + 1) {
                    match next.mark {
                        Mark::Open | Mark::Left if next.mate != NONE => last = next.mate as usize,
                        Mark::Text => last += 1,
                        _ => break,
                    }
                }
                index = last + 1;
                let rule = self.tokens.after(last).and_then(|next| self.tokens.word(next));
                if !rule.is_some_and(|word| RULES.contains(&word)) {
                    self.after(last);
                }
            }
            if index >= end {
                break;
            }
            let mut row = Row { start: index, cells: Vec::new(), end: None };
            let mut good = true;
            let mut first: Option<(usize, usize)> = None;
            let mut cell = |first: Option<(usize, usize)>, tab: Option<usize>, layout: &Self| {
                let width = first.map_or(Some(0), |(first, last)| layout.span(first, last));
                good &= width.is_some();
                let span = first.map_or(1, |(first, _)| layout.columns(first));
                row.cells.push(Cell { first, tab, width: width.unwrap_or(0), span });
            };
            while index < end {
                let token = &self.all[index];
                let text = self.tokens.str(index);
                if token.mark == Mark::Tab {
                    cell(first.take(), Some(index), self);
                } else if text == "\\\\" || matches!(text, "\\tabularnewline" | "\\cr") {
                    break;
                } else if !token.mark.is_blank() {
                    let start = first.map_or(index, |(start, _)| start);
                    if token.mate != NONE && token.mate as usize > index {
                        index = token.mate as usize;
                        if self.tokens.word(index) == Some("end") {
                            index = self.tokens.argument(index).map_or(index, |(_, close)| close);
                        }
                    }
                    first = Some((start, index.min(end - 1)));
                }
                index += 1;
            }
            cell(first, None, self);
            // A blank with a line end next to `&` is one the author wants.
            let stop = index.min(end);
            let last = row.cells.last().and_then(|cell| cell.first).map_or(row.start, |(_, last)| last);
            good &= !self.has_line(row.start, last + 1);
            if index < end {
                good &= !self.has_line(row.start, stop);
                row.end = Some(index);
                index += 1;
                // `\\*[2pt]`
                while index < end {
                    let token = &self.all[index];
                    match token.mark {
                        Mark::Text if self.tokens.str(index) == "*" => index += 1,
                        Mark::Left if token.mate != NONE => index = token.mate as usize + 1,
                        _ => break,
                    }
                }
            }
            if good {
                out.push(row);
            }
        }
        out
    }

    /// `\multicolumn{3}` is as wide as three cells.
    fn columns(&self, first: usize) -> usize {
        if self.tokens.word(first) != Some("multicolumn") {
            return 1;
        }
        let number = self.tokens.argument(first).and_then(|group| self.tokens.between(group).trim().parse().ok());
        number.filter(|number| (1..100).contains(number)).unwrap_or(1)
    }
}

struct Row {
    start: usize,
    cells: Vec<Cell>,
    /// The `\\`.
    end: Option<usize>,
}

struct Cell {
    /// First and last token that is not blank.
    first: Option<(usize, usize)>,
    tab: Option<usize>,
    width: usize,
    span: usize,
}

/// Keeps line ends where the lines have a good length. Costs are, the most
/// important first: letters that stick out, letters missing to a good length,
/// and line ends that change.
fn stable(column: usize, indent: usize, widths: &[usize], old: &[bool], limit: usize) -> Vec<bool> {
    type Cost = (usize, usize, usize);
    let count = widths.len();
    let good = limit.saturating_sub(15);
    // The best way to end a line before each word, and where that line starts.
    let mut best: Vec<(Cost, usize)> = vec![((usize::MAX, 0, 0), 0); count + 1];
    let mut kept = vec![0; count + 1];
    for index in 0..count {
        kept[index + 1] = kept[index] + usize::from(old[index]);
    }
    for end in 0..=count {
        // Line starts at word `start`, 0 for what is there already.
        let mut length = 0;
        for start in (0..=end).rev() {
            length += if start == 0 { column } else { widths[start - 1] } + usize::from(start < end);
            let whole = if start == 0 { length } else { length + indent };
            let over = whole.saturating_sub(limit);
            if over > 0 && start < end && start > 0 {
                // Longer lines are only worse.
                let single = widths[start - 1] + indent > limit;
                if !single && whole > limit * 2 {
                    break;
                }
            }
            let short = if end == count { 0 } else { good.saturating_sub(whole) };
            // Changed line ends inside of the line, and the one at its start.
            let inside = kept[end] - kept[start];
            let (before, changed) = match start {
                0 => ((0, 0, 0), inside),
                _ => (best[start - 1].0, inside + usize::from(!old[start - 1])),
            };
            if before.0 == usize::MAX {
                continue;
            }
            let cost = (before.0 + over, before.1 + short, before.2 + changed);
            if cost < best[end].0 {
                best[end] = (cost, start);
            }
        }
    }
    let mut out = vec![false; count];
    let mut end = count;
    while best[end].1 > 0 {
        let start = best[end].1;
        out[start - 1] = true;
        end = start - 1;
    }
    out
}

/// Formats a bibliography: one field in each line, with the values lined up.
fn entries(text: &str, style: &Style, keeps: &dyn Fn(u32, u32) -> bool) -> Edits {
    let mut out = Edits::new();
    let mut push = |start: usize, end: usize, new: String| out.push((start as u32, end as u32, new));
    let entries = bib::entries(text);
    let line_end = style.line_end;
    let mut done = 0;
    for entry in &entries {
        let part = |(start, end): (usize, usize)| &text[start..end];
        let between = &text[done..entry.from];
        let kept = keeps(entry.from as u32, entry.to as u32);
        // Text between entries is a comment, which nobody reads but people.
        let blank = between.len() - between.trim_end().len();
        let tail = &between[between.len() - blank..];
        let start = entry.from - blank;
        if !kept && start > 0 {
            let lines = tail.matches('\n').count();
            let kind = part(entry.kind);
            let small = ["string", "comment", "preamble"].iter().any(|name| kind.eq_ignore_ascii_case(name));
            // Strings may stand together, and entries have an empty line between.
            let lines = if small || !between.trim().is_empty() { lines.clamp(1, 2) } else { 2 };
            push(start, entry.from, line_end.repeat(lines));
        } else if !kept {
            push(0, entry.from, String::new());
        }
        done = entry.to;
        let kind = part(entry.kind);
        // A key with a command in it is not meant as one.
        if kept
            || !entry.complete
            || part(entry.key).contains('\\')
            || kind.eq_ignore_ascii_case("comment")
            || kind.eq_ignore_ascii_case("preamble")
        {
            continue;
        }
        push(entry.kind.0, entry.kind.1, kind.to_ascii_lowercase());
        let inner = text[entry.kind.1..entry.open].trim_end_matches(['{', '(']);
        push(entry.kind.1, entry.kind.1 + inner.len(), String::new());
        let is_string = kind.eq_ignore_ascii_case("string");
        let mut before = entry.open;
        if !is_string {
            push(entry.open, entry.key.0, String::new());
            before = entry.key.1;
        }
        let longest = entry.fields.iter().map(|field| field.name.1 - field.name.0).max().unwrap_or(0);
        for (index, field) in entry.fields.iter().enumerate() {
            // From the last value over the comma to the name.
            let gap = &text[before..field.name.0];
            let extra = gap.trim();
            if !extra.strip_prefix(',').unwrap_or(extra).trim().is_empty() {
                // Something that should not be there stays where it is.
                before = field.value.1;
                continue;
            }
            let comma = gap.find(',').map_or("", |_| ",");
            let first = is_string && index == 0;
            let new = if first { String::new() } else { format!("{comma}{line_end}{}", " ".repeat(style.indent)) };
            push(before, field.name.0, new);
            push(field.name.0, field.name.1, part(field.name).to_ascii_lowercase());
            let padding = if is_string { 0 } else { longest - (field.name.1 - field.name.0) };
            push(field.name.1, field.value.0, format!("{} = ", " ".repeat(padding)));
            // Further lines of a value start below its first letter.
            let value = part(field.value);
            let column = if is_string { 0 } else { style.indent + longest + 4 };
            let mut at = field.value.0;
            for line in value.split_inclusive('\n').skip(1) {
                let _ = line;
                at += text[at..].find('\n').map_or(0, |found| found + 1);
                let rest = &text[at..field.value.1];
                let blank = rest.len() - rest.trim_start_matches([' ', '\t']).len();
                let is_empty = rest[blank..].starts_with(['\n', '\r']);
                push(at, at + blank, " ".repeat(if is_empty { 0 } else { column }));
            }
            before = field.value.1;
        }
        let rest = &text[before..entry.close];
        let extra = rest.trim();
        if matches!(extra, "" | ",") {
            let comma = extra;
            let new =
                if is_string || entry.fields.is_empty() { comma.to_owned() } else { format!("{comma}{line_end}") };
            push(before, entry.close, new);
        }
    }
    let rest = &text[done..];
    if rest.trim().is_empty() && (done > 0 || !rest.is_empty()) {
        push(done, text.len(), if done > 0 { line_end.to_owned() } else { String::new() });
    }
    // Of two edits in one place, the second would be lost.
    out.retain(|(start, end, new)| start != end || !new.is_empty());
    out
}
