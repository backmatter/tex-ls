//! How results look in a terminal and in the log of a program.
use std::fmt::Display;
use std::io::IsTerminal;
use texls::project::{FileId, Project};
use texls::rules::{Diagnostic, Severity};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// With the lines of the source.
    Full,
    /// A line for each.
    Concise,
    Json,
    /// Notes beside the lines of a pull request.
    Github,
}

impl Output {
    pub fn of(given: Option<&str>, json: bool) -> Result<Self, String> {
        Ok(match given {
            _ if json => Self::Json,
            Some("full") => Self::Full,
            Some("concise") => Self::Concise,
            Some("json") => Self::Json,
            Some("github") => Self::Github,
            Some(other) => return Err(format!("--output is full, concise, json or github, not `{other}`")),
            None if std::io::stdout().is_terminal() => Self::Full,
            None => Self::Concise,
        })
    }
}

const BOLD: &str = "1";
const FAINT: &str = "2";
const RED: &str = "31";
const GREEN: &str = "32";
const CYAN: &str = "36";

/// Writes colors if it may.
#[derive(Clone, Copy)]
pub struct Paint(bool);

impl Paint {
    pub fn of(given: Option<&str>) -> Result<Self, String> {
        let quiet = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        Ok(Self(match given {
            None | Some("auto") => std::io::stdout().is_terminal() && !quiet,
            Some("always") => true,
            Some("never") => false,
            Some(other) => return Err(format!("--color is auto, always or never, not `{other}`")),
        }))
    }

    fn text(self, style: &str, text: impl Display) -> String {
        if self.0 { format!("\x1b[{style}m{text}\x1b[0m") } else { text.to_string() }
    }

    fn severity(self, severity: Severity) -> &'static str {
        match severity {
            Severity::Error => "1;31",
            Severity::Warning => "1;33",
            _ => "1;34",
        }
    }

    pub fn diff(self, diff: &str) -> String {
        if !self.0 {
            return diff.to_owned();
        }
        let line = |line: &str| {
            let style = match line.as_bytes() {
                [b'-', b'-', b'-', ..] | [b'+', b'+', b'+', ..] => BOLD,
                [b'-', ..] => RED,
                [b'+', ..] => GREEN,
                [b'@', ..] => CYAN,
                _ => return line.to_owned(),
            };
            let bare = line.trim_end_matches(['\r', '\n']);
            self.text(style, bare) + &line[bare.len()..]
        };
        diff.split_inclusive('\n').map(line).collect()
    }

    /// The first line of a finding.
    pub fn head(self, place: &str, found: &Diagnostic, whole: bool) -> String {
        // Alone in its line, it says what to do as well.
        let message = if whole { found.text().replace('\n', "; ") } else { found.message.clone() };
        let severity = self.text(self.severity(found.severity), found.severity.name());
        format!("{}: {severity}: {} {}", self.text(BOLD, place), message, self.text(FAINT, format!("[{}]", found.code)))
    }

    /// The source below it, and what else is known.
    pub fn body(
        self,
        project: &Project,
        id: FileId,
        found: &Diagnostic,
        place: impl Fn(FileId, u32, u32) -> String,
    ) -> String {
        let file = project.file(id).expect("file of a result");
        let line = file.scan.lines.partition_point(|&start| start <= found.start) - 1;
        let start = file.scan.lines[line] as usize;
        let source = file.text[start..].lines().next().unwrap_or_default();
        let at = (found.start as usize - start).min(source.len());
        let end = (found.end as usize - start).clamp(at, source.len());
        // A line of a paragraph can be as long as the paragraph.
        let shown = |text: &str| text.replace('\t', " ");
        let (mut before, mut after) = (shown(&source[..at]), shown(&source[end..]));
        let long = before.chars().count().saturating_sub(60);
        if long > 0 {
            before = "…".to_owned() + &before.chars().skip(long + 1).collect::<String>();
        }
        if after.chars().count() > 40 {
            after = after.chars().take(39).collect::<String>() + "…";
        }
        let middle = shown(&source[at..end]);
        let number = (line + 1).to_string();
        let edge = |number: &str| self.text(FAINT, format!("{number:>5} |"));
        let marks = "^".repeat(middle.chars().count().max(1));
        let mut out = format!("{} {before}{middle}{after}\n", edge(&number));
        let blank = " ".repeat(before.chars().count());
        out += &format!("{} {blank}{}\n", edge(""), self.text(self.severity(found.severity), marks));
        let mut note = |text: String| out += &format!("{} {text}\n", self.text(FAINT, "      ="));
        if !found.help.is_empty() {
            note(format!("help: {}", found.help));
        }
        if let Some((other, start, end, about)) = found.related {
            note(format!("{}: {about}", place(other, start, end)));
        }
        if let Some(fix) = &found.fix {
            note(format!("{}: {}", if fix.safe { "fix" } else { "possible fix" }, fix.title));
        }
        out
    }
}

/// A command for GitHub Actions.
pub fn github(path: &str, line: u32, column: u32, found: &Diagnostic) -> String {
    let level = match found.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        _ => "notice",
    };
    let plain = |text: &str| text.replace('%', "%25").replace('\r', "%0D").replace('\n', "%0A");
    let path = plain(path).replace(':', "%3A").replace(',', "%2C");
    format!("::{level} file={path},line={line},col={column},title={}::{}", found.code, plain(&found.text()))
}
