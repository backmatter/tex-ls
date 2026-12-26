//! Command line. Every query prints `path:line:column: kind: text`, which people
//! and agents both read, and the same facts as JSON with `--json`.
mod show;

/// A line of the result.
macro_rules! say {
    ($($part:tt)*) => { say(&(format!($($part)*) + "\n")) };
}

use serde_json::{Value, json};
use show::{Output, Paint};
use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use texls::config;
use texls::disk::{self, Disk, Settings};
use texls::format::Part;
use texls::installed::{Installed, Search};
use texls::known::known;
use texls::project::{FileId, FileKind, Project, Space, normal, scan_file};
use texls::query::{Name, Site, Symbol};
use texls::rules::{self, Severity};
use texls::text::{Encoding, apply, diff, line_starts, position};
use texls::uri::slashed;

const HELP: &str = "\
tex-ls: LaTeX language server and project queries

  lsp                       serve an editor or agent over stdio
  check [PATH..]            report problems of the project, or of parts of it
  format PATH..             indent, line up tables and tidy blanks
  outline FILE              sections, floats, labels and definitions of a file
  symbols QUERY             find sections, labels, keys, macros by part of a name
  def NAME                  where a name is defined, also in installed packages
  refs NAME                 where a name is defined and used
  rename OLD NEW [--write]  show the edits, or make them
  explain [NAME]            what a rule or a \\command is about, or all rules
  init [--force]            write a tex-ls.toml that shows every setting
  inverse-search --input FILE --line1 N
                            for PDF viewers: show a line in the editor that has
                            the project open; --line0 and --character count
                            from zero

NAME is a label (sec:intro), a bibliography key (knuth84), an environment or a
macro (\\norm). PATH `-` is standard input for `check` and `format`.

  --root DIR                the project (default: that of the current folder,
                            see below)
  --output KIND             full: with the lines of the source, as in a terminal;
                            concise: a line for each; json; github: annotations
  --json                    the same as --output json
  --color WHEN              auto, always or never
  --config FILE, --no-config
  -q, --quiet               no summary
  --exclude PATTERN         leave files out, as a line of a .gitignore would
  --force-exclude           also those that are named on the command line
  --stdin-filepath PATH     treat standard input as this file of the project
  check: --all              also remarks and hints about style
         --select RULE,..   only these rules
         --ignore RULE,..   not these rules
         --fix              make the fixes that change nothing but the mistake
         --unsafe-fixes     with --fix: also those that change what is printed
  format: --check           change nothing, only list the files that would change
          --diff            change nothing, show what would change
          --line-width N, --indent-width N, --item-indent hang|indent|none,
          --wrap preserve|reflow|stable|sentence|semantic,
          --math-wrap auto|preserve|single-line|break,
          --line-ending auto|lf|crlf|native

Without --root, the project is the closest folder at or above the current one that
has a tex-ls.toml or else a main file, within the repository. Without a PATH,
`check` and `format --check` are for the current folder and what is below it.

Exit status: 0 nothing found wrong, 1 problems or no match, 2 wrong usage.";

/// Writes to standard output. Whoever reads it can have seen enough, as `head`
/// has, and that is no mistake.
fn say(text: &str) {
    if std::io::stdout().write_all(text.as_bytes()).is_err() {
        std::process::exit(141);
    }
}

/// A path as people would write it in the folder `here`.
fn relative(path: &Path, here: &Path) -> String {
    let same = path.components().zip(here.components()).take_while(|(a, b)| a == b).count();
    let shared: PathBuf = here.components().take(same).collect();
    // From the top of the disk, every path is short.
    if shared.parent().is_none() && here.parent().is_some() {
        return slashed(path);
    }
    let up = here.components().skip(same).map(|_| "..");
    let down: PathBuf = up.map(PathBuf::from).chain([path.components().skip(same).collect()]).collect();
    slashed(&down)
}

struct Cli {
    project: Project,
    /// The folder that paths start in.
    here: PathBuf,
    json: bool,
    output: Output,
    paint: Paint,
    /// Rules named by `--select` are shown whatever their severity is.
    all: bool,
    quiet: bool,
}

/// Words and options of the command line.
#[derive(Default)]
struct Options {
    words: Vec<String>,
    flags: Vec<&'static str>,
    values: Vec<(&'static str, String)>,
}

const FLAGS: &[&str] = &[
    "--check",
    "--diff",
    "--json",
    "--write",
    "--no-config",
    "--all",
    "--fix",
    "--unsafe-fixes",
    "--quiet",
    "--force-exclude",
    "--force",
];

/// The keys of `[format]` that are options too.
const STYLE: &[&str] = &["--line-width", "--indent-width", "--item-indent", "--wrap", "--math-wrap", "--line-ending"];

const VALUES: &[&str] = &[
    "--root",
    "--config",
    "--select",
    "--ignore",
    "--exclude",
    "--stdin-filepath",
    "--output",
    "--color",
    "--input",
    "--line0",
    "--line1",
    "--character",
    "--ipc-dir",
];

impl Options {
    fn read(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut out = Self::default();
        while let Some(arg) = args.next() {
            if arg == "-" || !arg.starts_with('-') {
                out.words.push(arg);
                continue;
            }
            let (name, value) = match arg.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (arg.as_str(), None),
            };
            let name = match name {
                "-q" => "--quiet",
                "-i" => "--input",
                name => name,
            };
            let known = |list: &[&'static str]| list.iter().copied().find(|known| *known == name);
            if let (Some(flag), None) = (known(FLAGS), &value) {
                out.flags.push(flag);
            } else if let Some(option) = known(VALUES).or(known(STYLE)) {
                let value = value.or_else(|| args.next()).ok_or(format!("{name} needs a value"))?;
                out.values.push((option, value));
            } else {
                return Err(format!("unknown option {arg}"));
            }
        }
        Ok(out)
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.values.iter().filter(move |(known, _)| *known == name).map(|(_, value)| value.as_str())
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.values.iter().rfind(|(known, _)| *known == name).map(|(_, value)| value.as_str())
    }

    /// The rules in the lists of an option.
    fn rules(&self, name: &str) -> Result<Vec<&'static str>, String> {
        let names = self.all(name).flat_map(|list| list.split(','));
        let mut out = Vec::new();
        for name in names {
            let rules = rules::named(name.trim());
            if rules.is_empty() {
                return Err(format!("there is no rule `{name}`"));
            }
            out.extend(rules.iter().map(|rule| rule.id));
        }
        Ok(out)
    }

    /// The style of the command line, as the settings would write it.
    fn style(&self) -> String {
        let given = self.values.iter().filter(|(name, _)| STYLE.contains(name));
        let lines = given.map(|(name, value)| {
            let quoted = if value.parse::<u32>().is_ok() { value.clone() } else { format!("{value:?}") };
            format!("{} = {quoted}\n", &name[2..])
        });
        lines.collect()
    }
}

fn fail(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("tex-ls: {message}");
    ExitCode::from(2)
}

/// What was wrong with a command that is none, or that lacks its words.
fn usage(command: Option<&str>) -> ExitCode {
    let Some(command) = command else {
        eprintln!("{HELP}");
        return ExitCode::from(2);
    };
    let line =
        HELP.lines().find(|line| line.strip_prefix("  ").and_then(|line| line.split(' ').next()) == Some(command));
    match line.and_then(|line| line.trim_start().split("  ").next()) {
        Some(line) => fail(format!("usage: tex-ls {line}")),
        None => fail(format!("there is no command `{command}`; tex-ls --help lists them")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") || args == ["help"] {
        say!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if args == ["--version"] || args == ["-V"] {
        say!("tex-ls {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let options = match Options::read(args.into_iter()) {
        Ok(options) => options,
        Err(message) => return fail(message),
    };
    let words: Vec<&str> = options.words.iter().map(String::as_str).collect();
    let flag = |name: &str| options.flags.contains(&name);
    let here = std::env::current_dir().unwrap_or_default();
    let settings = match options.value("--config") {
        Some(file) if here.join(file).is_file() => Settings::File(here.join(file)),
        Some(file) => return fail(format!("{file} does not exist")),
        None if flag("--no-config") => Settings::Off,
        None => Settings::Search,
    };
    let (output, paint) =
        match (Output::of(options.value("--output"), flag("--json")), Paint::of(options.value("--color"))) {
            (Ok(output), Ok(paint)) => (output, paint),
            (Err(message), _) | (_, Err(message)) => return fail(message),
        };
    match words[..] {
        ["lsp"] => {
            return match texls::server::run(settings) {
                Ok(true) => ExitCode::SUCCESS,
                _ => ExitCode::FAILURE,
            };
        }
        ["init"] => {
            let mut how = std::fs::OpenOptions::new();
            how.write(true).truncate(true).create(flag("--force")).create_new(!flag("--force"));
            let made = how.open(here.join(config::FILE_NAME));
            return match made.and_then(|mut file| file.write_all(config::EXAMPLE.as_bytes())) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    fail(format!("there is a {}; --force replaces it", config::FILE_NAME))
                }
                Err(error) => fail(format!("{}: {error}", config::FILE_NAME)),
            };
        }
        ["inverse-search"] => {
            let number = |name: &str| options.value(name).map(str::parse::<u32>);
            let line = match (number("--line0"), number("--line1")) {
                (Some(Ok(line)), None) => line,
                (None, Some(Ok(line))) => line.saturating_sub(1),
                _ => return fail("inverse-search needs --line0 N or --line1 N"),
            };
            let Some(input) = options.value("--input") else {
                return fail("inverse-search needs --input FILE");
            };
            let Ok(column) = options.value("--character").map_or(Ok(0), str::parse) else {
                return fail("--character needs a number");
            };
            let folder = options.value("--ipc-dir").map(|folder| here.join(folder));
            return match texls::viewer::find(folder, &normal(&here.join(input)), line, column) {
                Ok(()) => ExitCode::SUCCESS,
                Err(message) => {
                    eprintln!("tex-ls: {message}");
                    ExitCode::FAILURE
                }
            };
        }
        ["explain", ..] if output == Output::Json && !words.get(1).is_some_and(|name| name.starts_with('\\')) => {
            let chosen = words.get(1).map(|name| rules::named(name));
            let rules = chosen.unwrap_or_else(|| rules::RULES.iter().collect()).into_iter();
            let rules: Vec<Value> = rules.map(|rule| json!({"rule": rule.id, "severity": rule.severity.name(), "on": rule.on, "about": rule.about})).collect();
            if rules.is_empty() {
                return fail(format!("there is no rule `{}`", words[1]));
            }
            say!("{}", Value::from(rules));
            return ExitCode::SUCCESS;
        }
        ["explain"] => {
            for rule in rules::RULES {
                say!(
                    "{:26} {:12} {}{}",
                    rule.id,
                    rule.severity.name(),
                    rule.about,
                    if rule.on { "" } else { " (off)" }
                );
            }
            return ExitCode::SUCCESS;
        }
        ["explain", name] if !name.starts_with('\\') => {
            let rules = rules::named(name);
            if rules.is_empty() {
                return fail(format!("there is no rule `{name}`"));
            }
            if rules.iter().any(|rule| rule.id != name) {
                let names: Vec<String> = rules.iter().map(|rule| format!("`{}`", rule.id)).collect();
                say!("`{name}` is the old name of {}.\n", names.join(", "));
                if rules.len() > 1 {
                    return ExitCode::SUCCESS;
                }
            }
            let rule = rules[0];
            let state = if rule.on { "on" } else { "off, unless `select` in tex-ls.toml names it" };
            say!("{}: {}\n\nSeverity: {}. By default it is {state}.", rule.id, rule.about, rule.severity.name());
            if !rules::is_fixed(rule.id) {
                say!("To ignore it once, write `% tex-ls skip {}: reason` above the line.", rule.id);
            }
            return ExitCode::SUCCESS;
        }
        ["check" | "format", ..] | ["outline" | "symbols" | "def" | "refs" | "explain", _] | ["rename", _, _] => {}
        _ => return usage(words.first().copied()),
    }
    if flag("--unsafe-fixes") && !flag("--fix") {
        return fail("--unsafe-fixes needs --fix");
    }
    let edits = flag("--fix") || !flag("--check") && !flag("--diff");
    let given = options.value("--root").map(|root| normal(&here.join(root)));
    // Paths are those of the current folder, or of the project that was named.
    let locate = |path: &str| {
        let within = given.as_ref().map(|root| normal(&root.join(path))).filter(|path| path.exists());
        within.unwrap_or_else(|| normal(&here.join(path)))
    };
    let mut input = None;
    let mut parts = Vec::new();
    match words[..] {
        ["check" | "format", "-"] => {
            if flag("--fix") {
                return fail("--fix changes files, and standard input is none");
            }
            let mut text = String::new();
            if let Err(error) = std::io::stdin().read_to_string(&mut text) {
                return fail(format!("standard input: {error}"));
            }
            // An entry starts with `@`, and no document does.
            let usual = if text.trim_start().starts_with('@') { "stdin.bib" } else { "stdin.tex" };
            parts.push(locate(options.value("--stdin-filepath").unwrap_or(usual)));
            input = Some(text);
        }
        // Filters pipe a text into a formatter without telling it. That must
        // not change all files of the folder.
        ["format"] if edits => {
            return fail("name what to format: files, folders, `.` for the project or `-` for standard input");
        }
        ["check" | "format", ref paths @ ..] | ["outline", ref paths @ ..] => {
            parts.extend(paths.iter().map(|path| locate(path)));
            if let Some(missing) = parts.iter().find(|path| !path.exists()) {
                return fail(format!("{} does not exist", missing.display()));
            }
            if paths.is_empty() && given.is_none() {
                parts.push(here.clone());
            }
        }
        _ => {}
    }
    if let Some(other) = parts.iter().find(|path| !path.is_dir() && FileKind::of(path).is_none()) {
        return fail(format!("{} is not a LaTeX or BibTeX file", other.display()));
    }
    let root = given.unwrap_or_else(|| disk::project_root(&here));
    if !root.exists() {
        return fail(format!("{} does not exist", root.display()));
    }
    // What is outside of the project belongs to one of its own.
    let mut roots = Vec::new();
    if parts.is_empty() || parts.iter().any(|path| path.starts_with(&root)) {
        roots.push(root);
    }
    for path in &parts {
        if !roots.iter().any(|root| path.starts_with(root)) {
            let folder = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
            let root = disk::project_root(folder);
            roots.retain(|inner| !inner.starts_with(&root));
            roots.push(root);
        }
    }
    let mut project = Project::new(roots);
    project.exists = disk::exists();
    let mut disk = Disk::new(settings, Search::default());
    disk.thorough =
        parts.iter().any(|path| path.is_dir()) || matches!(words[..], ["refs" | "rename", ..] | ["check" | "format"]);
    disk.exclude = options.all("--exclude").map(str::to_owned).collect();
    // Asking for the installation takes longer than reading most projects.
    let asks = matches!(words[..], ["check" | "def" | "explain", ..]);
    let installed = asks.then(|| std::thread::spawn(|| Installed::find(&Search::default())));
    disk.load(&mut project);
    if let Some(text) = &input {
        let scan = scan_file(text, FileKind::of(&parts[0]).expect("checked above"), project.wrappers());
        project.set(&parts[0], text.clone(), scan, None);
    } else if !flag("--force-exclude") {
        disk.take(&mut project, &parts);
    }
    project.join();
    if let Some(installed) = installed {
        project.install(installed.join().unwrap_or_default());
        project.join();
        Disk::learn(&mut project);
    }
    let mut cli = Cli {
        project,
        here: here.clone(),
        json: output == Output::Json,
        output,
        paint,
        all: flag("--all") || options.value("--select").is_some(),
        quiet: flag("--quiet"),
    };
    let mut wrong = false;
    for config in cli.project.configs() {
        for (place, message) in &config.mistakes {
            let lines = line_starts(config.text.as_bytes());
            let (line, column) = position(&config.text, &lines, place.start, Encoding::Utf8);
            eprintln!("{}:{}:{}: error: {message}", cli.shown(&config.source), line + 1, column + 1);
            wrong = true;
        }
    }
    let mut unread = false;
    for (path, error) in &disk.unreadable {
        if parts.is_empty() || parts.iter().any(|part| path.starts_with(part)) {
            eprintln!("{}: cannot be read: {error}", cli.shown(path));
            unread = true;
        }
    }
    let status = match words[..] {
        ["check", ..] => {
            let (select, ignore) = match (options.rules("--select"), options.rules("--ignore")) {
                (Ok(select), Ok(ignore)) => (select, ignore),
                (Err(message), _) | (_, Err(message)) => return fail(message),
            };
            cli.project.narrow((!select.is_empty()).then_some(select), ignore);
            if flag("--fix")
                && let Err(message) = cli.fix(&parts, flag("--unsafe-fixes"))
            {
                return fail(message);
            }
            cli.check(&parts)
        }
        ["format", ..] => {
            if let Err(message) = cli.project.restyle(&options.style()) {
                return fail(message);
            }
            let status = match input {
                Some(_) if edits => cli.format_input(&parts[0]),
                _ => cli.format(&parts, !edits, flag("--diff")),
            };
            return if unread && status == ExitCode::SUCCESS { ExitCode::FAILURE } else { status };
        }
        ["outline", file] => match cli.project.id(&parts[0]) {
            Some(id) => cli.symbols(&cli.project.outline(id)),
            None => return fail(format!("{file} is not part of the project")),
        },
        ["symbols", query] => cli.symbols(&cli.project.symbols(query, 200)),
        ["def", name] => cli.definition(name),
        ["explain", name] => cli.explain(&name[1..]),
        ["refs", name] => cli.sites(name, |name| cli.project.references(name)),
        ["rename", old, new] => cli.rename(old, new, flag("--write")),
        _ => unreachable!("only commands get here"),
    };
    match status == ExitCode::SUCCESS {
        true if wrong => ExitCode::from(2),
        true if unread && words[0] == "check" => ExitCode::FAILURE,
        _ => status,
    }
}

impl Cli {
    fn place(&self, id: FileId, start: u32, end: u32) -> (String, Value) {
        let file = self.project.file(id).expect("file of a result");
        let path = self.shown(&file.path);
        let at = |offset: u32| position(&file.text, &file.scan.lines, offset as usize, Encoding::Utf8);
        let (a, b) = (at(start), at(end));
        let shown = format!("{path}:{}:{}", a.0 + 1, a.1 + 1);
        let value = json!({"path": path, "line": a.0 + 1, "column": a.1 + 1, "endLine": b.0 + 1, "endColumn": b.1 + 1});
        (shown, value)
    }

    fn line(&self, id: FileId, offset: u32) -> String {
        let file = self.project.file(id).expect("file of a result");
        let line = file.scan.lines.partition_point(|&start| start <= offset) - 1;
        let text = file.text[file.scan.lines[line] as usize..].lines().next().unwrap_or_default().trim();
        text.chars().take(160).collect()
    }

    fn print(&self, items: Vec<Value>) {
        if self.json {
            say!("{}", Value::from(items));
        }
    }

    /// The files at or below some paths, or all, in the order of their paths.
    fn chosen(&self, parts: &[PathBuf]) -> Vec<FileId> {
        let files = self.project.files();
        let within = |path: &Path| parts.is_empty() || parts.iter().any(|part| path.starts_with(part));
        let mut out: Vec<_> = files.filter(|(_, file)| !file.guest && within(&file.path)).collect();
        out.sort_unstable_by_key(|(_, file)| &file.path);
        out.into_iter().map(|(id, _)| id).collect()
    }

    /// Those without the ones that a document prints as they are. Somebody who
    /// names one of them hears why it is left alone.
    fn editable(&self, parts: &[PathBuf]) -> Vec<FileId> {
        let mut out = self.chosen(parts);
        out.retain(|&id| self.project.file(id).is_some_and(|file| !file.printed || parts.contains(&file.path)));
        out
    }

    fn check(&self, parts: &[PathBuf]) -> ExitCode {
        let ids = self.chosen(parts);
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let found = self.project.all_diagnostics(&ids, cores.min(8));
        let mut items = Vec::new();
        let mut counts = [0usize; 4];
        for (id, found) in ids.into_iter().zip(found) {
            for found in found {
                counts[found.severity as usize] += 1;
                if !self.all && found.severity > Severity::Warning {
                    continue;
                }
                let (place, mut value) = self.place(id, found.start, found.end);
                let severity = found.severity.name();
                if self.output == Output::Github {
                    let at = |name: &str| value[name].as_u64().unwrap_or(1) as u32;
                    say!(
                        "{}",
                        show::github(value["path"].as_str().unwrap_or_default(), at("line"), at("column"), &found)
                    );
                } else if !self.json {
                    say!("{}", self.paint.head(&place, &found, self.output == Output::Concise));
                }
                if self.output == Output::Full {
                    say!(
                        "{}",
                        self.paint.body(&self.project, id, &found, |id, start, end| self.place(id, start, end).0)
                    );
                }
                if !self.json {
                    continue;
                }
                value["severity"] = severity.into();
                value["code"] = found.code.into();
                value["message"] = found.message.into();
                if !found.help.is_empty() {
                    value["help"] = found.help.into();
                }
                if let Some((id, start, end, about)) = found.related {
                    value["related"] = self.place(id, start, end).1;
                    value["related"]["message"] = about.into();
                }
                if let Some(fix) = found.fix {
                    let edits = self.project.edits(id, &fix).into_iter().map(|(id, start, end, new)| {
                        let mut edit = self.place(id, start, end).1;
                        edit["newText"] = new.into();
                        edit
                    });
                    value["fix"] = json!({"title": fix.title, "safe": fix.safe, "edits": edits.collect::<Vec<_>>()});
                }
                items.push(value);
            }
        }
        self.print(items);
        let [errors, warnings, remarks, hints] = counts;
        let hidden = if self.all { 0 } else { remarks + hints };
        if hidden > 0 && !self.json && !self.quiet {
            let count = |count: usize, word: &str| format!("{count} {word}{}", if count == 1 { "" } else { "s" });
            eprintln!(
                "{}, {}; --all shows {} about style",
                count(errors, "error"),
                count(warnings, "warning"),
                count(hidden, "remark")
            );
        }
        let shown = errors + warnings + remarks + hints - hidden;
        ExitCode::from(u8::from(shown > 0))
    }

    fn format(&self, parts: &[PathBuf], check: bool, show: bool) -> ExitCode {
        let (mut changed, mut refused, mut items) = (0, 0, Vec::new());
        for id in self.editable(parts) {
            let file = self.project.file(id).expect("just listed");
            let path = self.shown(&file.path);
            let edits = match self.project.format(id, None, &Part::All) {
                Ok(edits) => edits,
                Err(reason) => {
                    eprintln!("{path}: left alone: {reason}");
                    refused += 1;
                    continue;
                }
            };
            if edits.is_empty() {
                continue;
            }
            if check && std::fs::read(&file.path).is_ok_and(|now| std::str::from_utf8(&now).is_err()) {
                eprintln!("{path}: left alone: {NOT_UTF8}");
                refused += 1;
                continue;
            }
            if !check && let Err(error) = replace(&file.path, &file.text, &apply(&file.text, &edits)) {
                eprintln!("{path}: left alone: {error}");
                refused += 1;
                continue;
            }
            changed += 1;
            if self.json {
                let mut item = json!({"path": path});
                if show {
                    item["diff"] = diff(&path, &file.text, &edits).into();
                }
                items.push(item);
            } else if show {
                say(&self.paint.diff(&diff(&path, &file.text, &edits)));
            } else {
                say!("{path}");
            }
        }
        self.print(items);
        let what = if check { "would change" } else { "formatted" };
        let files = if changed == 1 { "file" } else { "files" };
        if !self.quiet {
            eprintln!(
                "{changed} {files} {what}{}",
                if refused > 0 { format!(", {refused} left alone") } else { String::new() }
            );
        }
        ExitCode::from(u8::from(refused > 0 || check && changed > 0))
    }

    /// Prints how standard input looks after formatting.
    fn format_input(&self, path: &Path) -> ExitCode {
        let id = self.project.id(path).expect("just added");
        let text = &self.project.file(id).expect("just added").text;
        match self.project.format(id, None, &Part::All) {
            Ok(edits) => {
                say(&apply(text, &edits));
                ExitCode::SUCCESS
            }
            Err(reason) => {
                say(text);
                fail(reason)
            }
        }
    }

    /// Makes fixes until none is left. One can make another one possible.
    fn fix(&mut self, parts: &[PathBuf], unsafe_too: bool) -> Result<(), String> {
        // The text before, and how many edits were made.
        let mut changed: BTreeMap<FileId, (String, usize)> = BTreeMap::new();
        for id in self.editable(parts) {
            let mut tried = HashSet::new();
            for _ in 0..10 {
                let (mut edits, packages) = self.project.fixes(id, unsafe_too, &mut tried);
                for package in packages {
                    match self.project.load_site(id, package) {
                        Some((file, at, new)) if file == id => edits.push((at, at, new)),
                        Some((file, at, new)) => self.change(file, &[(at, at, new)], &mut changed),
                        None => {}
                    }
                }
                edits.sort_unstable();
                self.change(id, &edits, &mut changed);
                self.project.join();
                Disk::learn(&mut self.project);
                if edits.is_empty() {
                    break;
                }
            }
        }
        for (id, (old, count)) in changed {
            let file = self.project.file(id).expect("just changed");
            replace(&file.path, &old, &file.text)
                .map_err(|error| format!("{}: {error}", relative(&file.path, &self.here)))?;
            eprintln!("{}: {count} edits", self.shown(&file.path));
        }
        Ok(())
    }

    fn change(&mut self, id: FileId, edits: &[(u32, u32, String)], changed: &mut BTreeMap<FileId, (String, usize)>) {
        if edits.is_empty() {
            return;
        }
        let file = self.project.file(id).expect("a file of the project");
        let (path, kind, text) = (file.path.clone(), file.kind, apply(&file.text, edits));
        changed.entry(id).or_insert_with(|| (file.text.clone(), 0)).1 += edits.len();
        let scan = scan_file(&text, kind, self.project.wrappers());
        self.project.set(&path, text, scan, None);
    }

    fn shown(&self, path: &Path) -> String {
        relative(path, &self.here)
    }

    fn symbols(&self, symbols: &[Symbol]) -> ExitCode {
        fn value(cli: &Cli, symbol: &Symbol) -> Value {
            let mut out = cli.place(symbol.file, symbol.start, symbol.end).1;
            out["kind"] = kind(symbol).into();
            out["name"] = (*symbol.name).into();
            out["detail"] = symbol.detail.as_str().into();
            if !symbol.children.is_empty() {
                out["children"] = symbol.children.iter().map(|child| value(cli, child)).collect();
            }
            out
        }
        fn kind(symbol: &Symbol) -> String {
            format!("{:?}", symbol.kind).to_lowercase().replace("envdef", "environment").replace("begin", "float")
        }
        fn show(cli: &Cli, symbol: &Symbol, depth: usize) {
            let detail = if symbol.detail.is_empty() { String::new() } else { format!(" ({})", symbol.detail) };
            say!(
                "{}{}: {}: {}{detail}",
                "  ".repeat(depth),
                cli.place(symbol.file, symbol.start, symbol.end).0,
                kind(symbol),
                symbol.name
            );
            symbol.children.iter().for_each(|child| show(cli, child, depth + 1));
        }
        if self.json {
            self.print(symbols.iter().map(|symbol| value(self, symbol)).collect());
        } else {
            symbols.iter().for_each(|symbol| show(self, symbol, 0));
        }
        if symbols.is_empty() { ExitCode::from(1) } else { ExitCode::SUCCESS }
    }

    /// A name of the project, a command of a package, or a package.
    fn definition(&self, spelling: &str) -> ExitCode {
        let own = |name: &Name| self.project.definition(name);
        let names = self.project.name_of(spelling);
        if names.iter().any(|name| !own(name).is_empty()) {
            return self.sites(spelling, own);
        }
        let word = spelling.trim_start_matches('\\');
        let mut ids = self.project.files().map(|(id, _)| id);
        let site = ids.find_map(|id| self.project.installed_site(id, word, word == spelling));
        let package = || {
            let installed = self.project.installed()?;
            let is_class = !known().settings(&format!("{word}.cls")).is_empty();
            let endings = if is_class { ["", ".cls", ".sty"] } else { ["", ".sty", ".cls"] };
            endings.iter().find_map(|ending| installed.path(&format!("{word}{ending}")))
        };
        let Some((path, line)) = site.or_else(|| Some((package().filter(|_| word == spelling)?, 0))) else {
            return self.sites(spelling, own);
        };
        let text = std::fs::read(&path).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let text: String = text.lines().nth(line as usize).unwrap_or_default().trim().chars().take(160).collect();
        if !self.json {
            say!("{}:{}: definition: {text}", slashed(&path), line + 1);
        }
        self.print(vec![json!({"path": slashed(&path), "line": line + 1, "role": "definition", "text": text})]);
        ExitCode::SUCCESS
    }

    /// What an editor shows for a command.
    fn explain(&self, word: &str) -> ExitCode {
        let mut ids = self.project.files().map(|(id, _)| id);
        match ids.find_map(|id| self.project.manual(id, word, Space::Macro)) {
            Some(text) => {
                let text = text.replace("```latex\n", "").replace("\n```", "");
                if !self.json {
                    say!("{text}");
                }
                self.print(vec![json!({"name": format!("\\{word}"), "about": text})]);
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("tex-ls: `\\{word}` was not found");
                ExitCode::from(1)
            }
        }
    }

    fn sites(&self, spelling: &str, find: impl Fn(&Name) -> Vec<Site>) -> ExitCode {
        let mut items = Vec::new();
        for site in self.project.name_of(spelling).iter().flat_map(find) {
            let (place, mut value) = self.place(site.file, site.start, site.end);
            let (role, text) = (if site.definition { "definition" } else { "use" }, self.line(site.file, site.start));
            if !self.json {
                say!("{place}: {role}: {text}");
            }
            value["role"] = role.into();
            value["text"] = text.into();
            items.push(value);
        }
        let none = items.is_empty();
        self.print(items);
        if none {
            eprintln!("tex-ls: `{spelling}` was not found");
            return ExitCode::from(1);
        }
        ExitCode::SUCCESS
    }

    fn rename(&self, old: &str, new: &str, write: bool) -> ExitCode {
        let names = self.project.name_of(old);
        let [name] = &names[..] else {
            eprintln!(
                "tex-ls: `{old}` {}",
                if names.is_empty() { "was not found" } else { "names more than one thing" }
            );
            return ExitCode::from(1);
        };
        let sites = match self.project.rename(name, new) {
            Ok(sites) => sites,
            Err(reason) => {
                eprintln!("tex-ls: {reason}");
                return ExitCode::from(1);
            }
        };
        if write {
            for group in sites.chunk_by(|(a, _), (b, _)| a.file == b.file) {
                let file = self.project.file(group[0].0.file).expect("file of a result");
                let mut text = file.text.clone();
                for (site, new) in group.iter().rev() {
                    text.replace_range(site.start as usize..site.end as usize, new);
                }
                if let Err(error) = replace(&file.path, &file.text, &text) {
                    eprintln!("tex-ls: {}: {error}", self.shown(&file.path));
                    return ExitCode::from(2);
                }
            }
        }
        let mut items = Vec::new();
        for (site, new) in &sites {
            let (place, mut value) = self.place(site.file, site.start, site.end);
            if !self.json {
                say!("{place}: {}", if write { "renamed" } else { "would rename" });
            }
            value["newText"] = new.as_str().into();
            items.push(value);
        }
        self.print(items);
        ExitCode::SUCCESS
    }
}

const NOT_UTF8: &str = "it is not in UTF-8";

/// Writes only if the file still has the bytes the edit was computed from.
fn replace(path: &Path, old: &str, new: &str) -> std::io::Result<()> {
    let now = std::fs::read(path)?;
    if now != old.as_bytes() {
        let utf8 = std::str::from_utf8(&now).is_ok();
        return Err(std::io::Error::other(if utf8 { "it was changed meanwhile" } else { NOT_UTF8 }));
    }
    std::fs::write(path, new)
}
