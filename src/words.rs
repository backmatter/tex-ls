//! LaTeX as somebody reads it: the words, without the commands around them. For
//! titles, captions and first lines, not for what TeX makes of a text.
//!
//! A formula stays as `$..$`, and a dollar that is one is `\$`.

/// A command of the project, to put what it stands for in its place.
pub struct Macro {
    pub arguments: usize,
    pub optional: Option<String>,
    pub body: String,
}

/// What words need to know about the rest of a project.
pub trait Known {
    /// A citation in words.
    fn cite(&self, _key: &str) -> Option<String> {
        None
    }
    fn command(&self, _name: &str) -> Option<Macro> {
        None
    }
}

/// Nothing is known: the answer depends on the text alone.
pub struct Alone;
impl Known for Alone {}

/// For each accent the letters that have it in one character, and the mark for others.
const ACCENTS: &[(&str, char, &str)] = &[
    ("\"", '\u{308}', "aäeëiïoöuüyÿAÄEËIÏOÖUÜ"),
    ("'", '\u{301}', "aáeéiíoóuúyýcćnńsśzźlĺrŕAÁEÉIÍOÓUÚYÝCĆNŃSŚZŹ"),
    ("`", '\u{300}', "aàeèiìoòuùAÀEÈIÌOÒUÙ"),
    ("^", '\u{302}', "aâeêiîoôuûcĉgĝhĥjĵsŝwŵAÂEÊIÎOÔUÛ"),
    ("~", '\u{303}', "aãnñoõiĩuũAÃNÑOÕ"),
    ("=", '\u{304}', "aāeēiīoōuūAĀEĒIĪOŌUŪ"),
    (".", '\u{307}', "eėzżcċgġEĖZŻIİ"),
    ("u", '\u{306}', "aăgğuŭeĕAĂGĞ"),
    ("v", '\u{30c}', "cčdďeěnňrřsštťzžCČDĎEĚNŇRŘSŠTŤZŽ"),
    ("H", '\u{30b}', "oőuűOŐUŰ"),
    ("c", '\u{327}', "cçsştţCÇSŞTŢ"),
    ("r", '\u{30a}', "aåuůAÅUŮ"),
    ("k", '\u{328}', "aąeęAĄEĘ"),
    ("d", '\u{323}', "sṣtṭaạoọ"),
    ("b", '\u{331}', ""),
];

const SIGNS: &str = "ss=ß o=ø O=Ø ae=æ AE=Æ oe=œ OE=Œ aa=å AA=Å l=ł L=Ł i=i j=j LaTeX=LaTeX LaTeXe=LaTeX2e TeX=TeX \
    BibTeX=BibTeX ldots=… dots=… textellipsis=… copyright=© textcopyright=© textregistered=® texttrademark=™ S=§ P=¶ \
    pounds=£ euro=€ texteuro=€ textdegree=° textmu=µ textpm=± texttimes=× textrightarrow=→ textleftarrow=← \
    textasciitilde=~ textasciicircum=^ textbackslash=\\ textunderscore=_ textless=< textgreater=> textbar=| \
    textendash=– textemdash=— textbullet=• textquoteleft=‘ textquoteright=’ textquotedblleft=“ textquotedblright=” \
    slash=/ quad= qquad= space= par= newline= linebreak= tabularnewline= item=•";

/// Commands whose groups say nothing to a reader, and how many they have.
const SILENT: &str = "label=1 index=1 vspace=1 hspace=1 footnote=1 footnotetext=1 footnotemark=0 thanks=1 todo=1 \
    color=1 rowcolor=1 cellcolor=1 columncolor=1 end=1 input=1 include=1 subfile=1 includegraphics=1 bibliography=1 \
    bibliographystyle=1 addbibresource=1 setlength=2 addtolength=2 setcounter=2 addtocounter=2 fontsize=2 \
    renewcommand=2 newcommand=2 captionsetup=1 pagestyle=1 thispagestyle=1 usetikzlibrary=1 nocite=1 rule=2 \
    addcontentsline=3 markboth=2 markright=1 phantomsection=0";

/// Commands that show their last group, and how many are before it.
const LAST: &str = "textcolor=1 colorbox=1 fcolorbox=2 href=1 hyperref=0 rotatebox=1 scalebox=1 resizebox=2 \
    raisebox=1 parbox=1 multicolumn=2 multirow=2 foreignlanguage=1 hyperlink=1 hypertarget=1 adjustbox=1 caption=0";

const UNITS: &str = "percent=% degree=° celsius=°C degreeCelsius=°C kelvin=K metre=m meter=m second=s minute=min \
    hour=h day=d gram=g tonne=t litre=l liter=l watt=W volt=V ampere=A joule=J newton=N pascal=Pa bar=bar hertz=Hz \
    ohm=Ω mole=mol byte=B bit=bit per=/ squared=² cubed=³ square=² cubic=³ nano=n micro=µ milli=m centi=c deci=d \
    kilo=k mega=M giga=G tera=T";

fn listed(list: &'static str, name: &str) -> Option<&'static str> {
    list.split_whitespace()
        .filter_map(|item| item.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

/// Where the group ends that `open` begins at `at`: behind its last letter.
pub fn group_end(text: &str, at: usize, open: u8, close: u8) -> usize {
    let bytes = text.as_bytes();
    let (mut depth, mut inner, mut index) = (0usize, 0usize, at);
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b'\\' => index += 1,
            _ if byte == open && inner == 0 => depth += 1,
            _ if byte == close && inner == 0 => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index + 1;
                }
            }
            // Braces protect a bracket.
            b'{' => inner += 1,
            b'}' => inner = inner.saturating_sub(1),
            _ => {}
        }
        index += 1;
    }
    text.len()
}

fn blanks(text: &str, at: usize) -> usize {
    at + text.as_bytes()[at.min(text.len())..].iter().take_while(|byte| byte.is_ascii_whitespace()).count()
}

/// The arguments of a command whose name ends at `at`: up to `wanted` groups and
/// the options before them. Returns where they end.
pub fn arguments(text: &str, at: usize, wanted: usize) -> (Vec<&str>, Vec<&str>, usize) {
    let bytes = text.as_bytes();
    let (mut options, mut groups) = (Vec::new(), Vec::new());
    let mut end = if bytes.get(at) == Some(&b'*') { at + 1 } else { at };
    loop {
        let next = blanks(text, end);
        let (list, open, close) = match bytes.get(next) {
            Some(b'[') if groups.is_empty() || groups.len() < wanted => (&mut options, b'[', b']'),
            Some(b'{') if groups.len() < wanted => (&mut groups, b'{', b'}'),
            _ => return (options, groups, end),
        };
        end = group_end(text, next, open, close);
        list.push(text.get(next + 1..(end - 1).max(next + 1)).unwrap_or_default());
    }
}

/// A text without its comments.
pub fn uncommented(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let bytes = line.as_bytes();
        let sign = (0..bytes.len()).find(|&at| {
            bytes[at] == b'%' && bytes[..at].iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 0
        });
        match sign {
            // A line that is only a comment is no empty line.
            Some(at) if !line[..at].trim().is_empty() => out.push_str(&line[..at]),
            Some(_) => {}
            None => out.push_str(line),
        }
    }
    out
}

impl Macro {
    /// Reads `\newcommand{\x}[2][y]{..}`, `\def\x#1{..}` and their relatives.
    pub fn read(source: &str) -> Option<Self> {
        let source = uncommented(source);
        let name_end = 1 + source.get(1..)?.bytes().take_while(u8::is_ascii_alphabetic).count();
        let command = &source[1..name_end];
        let rest = source[name_end..].trim_start_matches('*').trim_start();
        let rest = if rest.starts_with('{') {
            &rest[group_end(rest, 0, b'{', b'}')..]
        } else {
            &rest[1 + rest.get(1..)?.bytes().take_while(|byte| byte.is_ascii_alphabetic() || *byte == b'@').count()..]
        };
        let rest = rest.trim_start();
        if command.ends_with("def") {
            let open = rest.find('{')?;
            let arguments = rest[..open].bytes().filter(|&byte| byte == b'#').count();
            // Anything else between the arguments has to be there in the text as well.
            let plain = rest[..open].trim().len() == 2 * arguments;
            return plain.then(|| Self { arguments, optional: None, body: inside(&rest[open..]).to_owned() });
        }
        if command == "DeclareMathOperator" {
            let star = if source[name_end..].starts_with('*') { "*" } else { "" };
            let body = format!("\\operatorname{star}{{{}}}", inside(rest));
            return Some(Self { arguments: 0, optional: None, body });
        }
        if !command.ends_with("command") && !command.ends_with("cmd") && command != "DeclareRobustCommand"
            || command.contains("Document")
        {
            return None;
        }
        let (options, groups, _) = arguments(rest, 0, 1);
        let count = options.first().map_or(Some(0), |count| count.trim().parse().ok())?;
        let optional = options.get(1).map(|&value| value.to_owned());
        Some(Self { arguments: count, optional, body: (*groups.first()?).to_owned() })
    }

    /// What it stands for behind `at`, and where its arguments end.
    fn expand(&self, text: &str, at: usize) -> (String, usize) {
        let (mut values, mut end) = (Vec::new(), at);
        if let Some(default) = &self.optional {
            let next = blanks(text, end);
            if text.as_bytes().get(next) == Some(&b'[') {
                end = group_end(text, next, b'[', b']');
                values.push(&text[next + 1..end - 1]);
            } else {
                values.push(default);
            }
        }
        if self.arguments > values.len() {
            let found = arguments(text, end, self.arguments - values.len());
            values.extend(found.1);
            end = found.2;
        }
        let mut body = self.body.clone();
        for (index, value) in values.iter().enumerate() {
            body = body.replace(&format!("#{}", index + 1), value);
        }
        (body, end)
    }
}

/// What is in the group at the start.
fn inside(text: &str) -> &str {
    text.get(1..group_end(text, 0, b'{', b'}').max(2) - 1).unwrap_or_default()
}

struct Reader<'a> {
    known: &'a dyn Known,
    limit: usize,
    out: String,
}

/// The words of a text, up to about `limit` bytes of them.
pub fn words(text: &str, limit: usize, known: &dyn Known) -> String {
    let mut reader = Reader { known, limit, out: String::new() };
    reader.read(text, 0);
    tidy(&reader.out, limit)
}

/// Joins words by single spaces without the gaps that commands leave, and cuts
/// at a word.
fn tidy(text: &str, limit: usize) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if out.len() + word.len() > limit {
            let end = out.trim_end_matches(['.', ',', ';', ':', ' ', '(']).len();
            out.truncate(end);
            // Half a formula cannot be shown.
            if out.replace("\\$", "").matches('$').count() % 2 == 1 {
                let open = out.rfind('$').unwrap_or(end);
                out.truncate(out[..open].trim_end().len());
            }
            out.push('…');
            break;
        }
        let joins = word.starts_with([',', '.', ';', ':', '!', '?', ')', ']']) || out.ends_with(['(', '[']);
        if !out.is_empty() && !joins {
            out.push(' ');
        }
        out.push_str(word);
    }
    out.replace(" ()", "").replace(" []", "").trim_end().to_owned()
}

impl Reader<'_> {
    fn say(&mut self, words: &str) {
        for letter in words.chars() {
            if letter == '$' {
                self.out.push('\\');
            }
            self.out.push(letter);
        }
    }

    fn formula(&mut self, source: &str) {
        if !source.trim().is_empty() {
            let source: Vec<&str> = source.split_whitespace().collect();
            self.out.push_str(&format!("${}$", source.join(" ")));
        }
    }

    fn read(&mut self, text: &str, depth: usize) {
        let bytes = text.as_bytes();
        let mut at = 0;
        while at < bytes.len() && self.out.len() <= self.limit * 2 {
            let rest = &text[at..];
            match bytes[at] {
                b'%' => at = rest.find('\n').map_or(text.len(), |end| blanks(text, at + end + 1)),
                b'$' => {
                    let sign = if rest.starts_with("$$") { "$$" } else { "$" };
                    let from = at + sign.len();
                    let mut end = from;
                    while end < bytes.len() && !bytes[end..].starts_with(sign.as_bytes()) {
                        end += if bytes[end] == b'\\' { 2 } else { 1 };
                    }
                    let end = end.min(bytes.len());
                    self.formula(text.get(from..end).unwrap_or_default());
                    at = end + sign.len();
                }
                b'{' | b'}' => at += 1,
                b'~' => {
                    self.out.push(' ');
                    at += 1;
                }
                b'-' if rest.starts_with("--") => {
                    let long = rest.starts_with("---");
                    self.out.push(if long { '—' } else { '–' });
                    at += if long { 3 } else { 2 };
                }
                byte @ (b'`' | b'\'') => {
                    let double = bytes.get(at + 1) == Some(&byte);
                    self.out.push(match (byte, double) {
                        (b'`', true) => '“',
                        (b'`', false) => '‘',
                        (_, true) => '”',
                        _ => '’',
                    });
                    at += 1 + usize::from(double);
                }
                b'\\' => at = self.command(text, at, depth),
                _ => {
                    let special =
                        |byte: &u8| matches!(byte, b'%' | b'$' | b'{' | b'}' | b'~' | b'\\' | b'`' | b'\'' | b'-');
                    let end = bytes[at + 1..].iter().position(special).map_or(text.len(), |end| at + 1 + end);
                    self.out.push_str(&text[at..end]);
                    at = end;
                }
            }
        }
    }

    /// Reads the command at `at` and returns where the text goes on.
    fn command(&mut self, text: &str, at: usize, depth: usize) -> usize {
        let bytes = text.as_bytes();
        let length = bytes[at + 1..].iter().take_while(|byte| byte.is_ascii_alphabetic() || **byte == b'@').count();
        let behind = at + 1 + length;
        let name = &text[at + 1..behind];
        // TeX skips the blanks behind a word.
        let after = |end: usize| if bytes.get(end) == Some(&b'{') { end } else { blanks(text, end) };
        if name.is_empty() {
            let Some(sign) = text[at + 1..].chars().next() else { return text.len() };
            let next = at + 1 + sign.len_utf8();
            match sign {
                '(' | '[' => {
                    let close = if sign == '(' { "\\)" } else { "\\]" };
                    let end = text[next..].find(close).map_or(text.len(), |end| next + end);
                    self.formula(&text[next..end]);
                    return (end + 2).min(text.len());
                }
                '\\' => {
                    self.out.push(' ');
                    let next = next + usize::from(bytes.get(next) == Some(&b'*'));
                    return if bytes.get(next) == Some(&b'[') { group_end(text, next, b'[', b']') } else { next };
                }
                '&' | '%' | '_' | '#' | '$' | '{' | '}' => self.say(&sign.to_string()),
                ' ' | '\n' | '\t' | ',' | ';' | ':' => self.out.push(' '),
                _ if ACCENTS.iter().any(|(key, ..)| key.starts_with(sign)) => {
                    return self.accent(text, next, &text[at + 1..next]);
                }
                _ => {}
            }
            return next;
        }
        if depth < 6
            && let Some(own) = self.known.command(name)
        {
            let (body, end) = own.expand(text, behind);
            self.read(&body, depth + 1);
            // xspace keeps the blank that TeX skips.
            return if own.arguments > 0 || body.contains("\\xspace") { end } else { after(end) };
        }
        let take = |count: usize| arguments(text, behind, count);
        if matches!(name, "verb" | "lstinline" | "mintinline") {
            let from = if name == "mintinline" { take(1).2 } else { take(0).2 };
            let from = if name == "verb" { behind + usize::from(bytes.get(behind) == Some(&b'*')) } else { from };
            let Some(sign) = text.get(from..).and_then(|rest| rest.chars().next()) else { return text.len() };
            let start = from + sign.len_utf8();
            if sign == '{' {
                let end = group_end(text, from, b'{', b'}');
                self.say(&text[start..(end - 1).max(start)]);
                return end;
            }
            let end = text[start..].find(sign).map_or(text.len(), |end| start + end);
            self.say(&text[start..end]);
            return (end + sign.len_utf8()).min(text.len());
        }
        let letter = matches!(bytes.get(behind), Some(b'{' | b'\\')) || bytes.get(behind) == Some(&b' ') && length == 1;
        if letter && length == 1 && ACCENTS.iter().any(|(key, ..)| *key == name) {
            return self.accent(text, blanks(text, behind), name);
        }
        if let Some(sign) = listed(SIGNS, name) {
            let blank = sign.is_empty() || name == "item";
            self.out.push_str(if blank { " " } else { "" });
            self.say(sign);
            self.out.push_str(if blank { " " } else { "" });
            return after(behind);
        }
        if name == "begin" {
            let end = take(1).2;
            return if bytes.get(end) == Some(&b'[') { group_end(text, end, b'[', b']') } else { end };
        }
        let count = |list| listed(list, name).and_then(|count| count.parse().ok());
        if let Some(count) = count(SILENT) {
            return take(count).2;
        }
        if let Some(before) = count(LAST) {
            let (_, groups, end) = take(before + 1);
            self.read(groups.last().copied().unwrap_or_default(), depth + 1);
            return end;
        }
        match name {
            "texorpdfstring" => {
                let (_, groups, end) = take(2);
                self.read(groups.last().copied().unwrap_or_default(), depth + 1);
                return end;
            }
            "SI" | "qty" | "SIrange" | "qtyrange" => {
                let (_, groups, end) = take(if name.ends_with("range") { 3 } else { 2 });
                let (unit, numbers) =
                    groups.split_last().map_or((String::new(), &[][..]), |(unit, all)| (units(unit), all));
                let blank = if matches!(&*unit, "%" | "°") { "" } else { " " };
                self.say(&format!("{}{blank}{unit}", numbers.join("–")));
                return end;
            }
            "si" | "unit" => {
                let (_, groups, end) = take(1);
                self.say(&units(groups.first().copied().unwrap_or_default()));
                return end;
            }
            _ => {}
        }
        let role = crate::commands::table().role(crate::hash::hash(name.as_bytes()));
        if role == Some(crate::commands::Role::Cite) {
            let (_, groups, end) = take(1);
            let keys = groups.first().copied().unwrap_or_default().split(',').map(str::trim);
            let cited: Vec<String> = keys.filter_map(|key| self.known.cite(key)).collect();
            if !cited.is_empty() {
                // `\citet` is part of the sentence, and `\cite` stands beside it.
                let inline = ["text", "author", "citet", "Citet"].iter().any(|part| name.contains(part));
                let cited = cited.join(if inline { ", " } else { "; " });
                self.say(&if inline { cited } else { format!("({cited})") });
            }
            return end;
        }
        // What the command does to its words is not to be seen, but the words are.
        let star = behind + usize::from(bytes.get(behind) == Some(&b'*'));
        if bytes.get(star) == Some(&b'[') { group_end(text, star, b'[', b']') } else { after(star) }
    }

    fn accent(&mut self, text: &str, at: usize, accent: &str) -> usize {
        let group = text.as_bytes().get(at) == Some(&b'{');
        let from = at + usize::from(group);
        let rest = text.get(from..).unwrap_or_default();
        // `\'{\i}` is an i with the accent in place of its dot.
        let skip = usize::from(rest.starts_with("\\i") || rest.starts_with("\\j"));
        let Some(letter) = rest[skip..].chars().next().filter(|letter| letter.is_alphabetic()) else {
            return at;
        };
        if let Some((_, mark, letters)) = ACCENTS.iter().find(|(key, ..)| *key == accent) {
            let found = letters.chars().collect::<Vec<_>>();
            match found.chunks(2).find(|pair| pair[0] == letter) {
                Some(pair) => self.out.push(pair[1]),
                None => self.out.extend([letter, *mark]),
            }
        }
        // More letters in the group are read as words.
        from + skip + letter.len_utf8()
    }
}

fn units(source: &str) -> String {
    let mut out = String::new();
    for part in source.split('\\') {
        let end = part.bytes().take_while(u8::is_ascii_alphabetic).count();
        let (name, rest) = part.split_at(end);
        out.push_str(listed(UNITS, name).unwrap_or(name));
        out.extend(rest.chars().filter(|letter| !matches!(letter, '{' | '}' | '~' | ' ')));
    }
    out
}
