//! Command line. Every query prints `path:line:column: kind: text`, which people
//! and agents both read, and the same facts as JSON with `--json`.
mod show;

use serde_json::{Value, json};
use show::{Output, Paint};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use texls::config;
use texls::disk::{Disk, Settings};
use texls::format::Part;
use texls::installed::{Installed, Search};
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

  --root DIR                the project (default: the current directory)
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

Exit status: 0 nothing found wrong, 1 problems or no match, 2 wrong usage.";

struct Cli {
    project: Project,
    root: PathBuf,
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
        names
            .map(|name| rules::find(name.trim()).map(|rule| rule.id).ok_or(format!("there is no rule `{name}`")))
            .collect()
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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") || args == ["help"] {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if args == ["--version"] || args == ["-V"] {
        println!("tex-ls {}", env!("CARGO_PKG_VERSION"));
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
        ["explain"] => {
            for rule in rules::RULES {
                println!(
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
            let Some(rule) = rules::find(name) else {
                return fail(format!("there is no rule `{name}`"));
            };
            let state = if rule.on { "on" } else { "off, unless `select` in tex-ls.toml names it" };
            println!("{}: {}\n\nSeverity: {}. By default it is {state}.", rule.id, rule.about, rule.severity.name());
            if rule.id != "parse" {
                println!("To ignore it once, write `% tex-ls skip {}: reason` above the line.", rule.id);
            }
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let edits = flag("--fix") || !flag("--check") && !flag("--diff");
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
            parts.push(normal(&here.join(options.value("--stdin-filepath").unwrap_or(usual))));
            input = Some(text);
        }
        // Filters pipe a text into a formatter without telling it. That must
        // not change all files of the folder.
        ["format"] if edits => {
            return fail("name what to format: files, folders, `.` for the project or `-` for standard input");
        }
        ["check" | "format", ref paths @ ..] => {
            parts.extend(paths.iter().map(|path| normal(&here.join(path))));
            if let Some(missing) = parts.iter().find(|path| !path.exists()) {
                return fail(format!("{} does not exist", missing.display()));
            }
        }
        _ => {}
    }
    if let Some(other) = parts.iter().find(|path| !path.is_dir() && FileKind::of(path).is_none()) {
        return fail(format!("{} is not a LaTeX or BibTeX file", other.display()));
    }
    let mut root = normal(&here.join(options.value("--root").unwrap_or_default()));
    // What is outside of the project is a project of its own.
    if let Some(outside) = parts.iter().find(|path| !path.starts_with(&root)) {
        root = normal(&if outside.is_dir() { outside.clone() } else { outside.with_file_name("") });
    }
    if !root.exists() {
        return fail(format!("{} does not exist", root.display()));
    }
    let mut project = Project::new(vec![root.clone()]);
    let mut disk = Disk::new(settings, Search::default());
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
    let base = if root.is_file() { root.parent().unwrap_or(&root).to_owned() } else { root };
    let mut cli = Cli {
        project,
        root: base,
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
            eprintln!("{}:{}:{}: error: {message}", config.source.display(), line + 1, column + 1);
            wrong = true;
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
            return match input {
                Some(_) if edits => cli.format_input(&parts[0]),
                _ => cli.format(&parts, !edits, flag("--diff")),
            };
        }
        ["outline", file] => match cli.project.id(&normal(&here.join(file))) {
            Some(id) => cli.symbols(&cli.project.outline(id)),
            None => return fail(format!("{file} is not part of the project")),
        },
        ["symbols", query] => cli.symbols(&cli.project.symbols(query, 200)),
        ["def", name] => cli.definition(name),
        ["explain", name] => cli.explain(&name[1..]),
        ["refs", name] => cli.sites(name, |name| cli.project.references(name)),
        ["rename", old, new] => cli.rename(old, new, flag("--write")),
        _ => {
            eprintln!("{HELP}");
            return ExitCode::from(2);
        }
    };
    if wrong && status == ExitCode::SUCCESS { ExitCode::from(2) } else { status }
}

impl Cli {
    fn place(&self, id: FileId, start: u32, end: u32) -> (String, Value) {
        let file = self.project.file(id).expect("file of a result");
        let path = file.path.strip_prefix(&self.root).unwrap_or(&file.path);
        let at = |offset: u32| position(&file.text, &file.scan.lines, offset as usize, Encoding::Utf8);
        let (a, b) = (at(start), at(end));
        let path = slashed(path);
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
            println!("{}", Value::from(items));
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
                    println!(
                        "{}",
                        show::github(value["path"].as_str().unwrap_or_default(), at("line"), at("column"), &found)
                    );
                } else if !self.json {
                    println!("{}", self.paint.head(&place, &found));
                }
                if self.output == Output::Full {
                    println!(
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
                if let Some((id, start, end, about)) = found.related {
                    value["related"] = self.place(id, start, end).1;
                    value["related"]["message"] = about.into();
                }
                if let Some(fix) = found.fix {
                    let edits = fix.edits.iter().map(|(start, end, new)| {
                        let mut edit = self.place(id, *start, *end).1;
                        edit["newText"] = new.as_str().into();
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
        for id in self.chosen(parts) {
            let file = self.project.file(id).expect("just listed");
            let path = slashed(file.path.strip_prefix(&self.root).unwrap_or(&file.path));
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
            if !check && let Err(error) = replace(&file.path, &file.text, &apply(&file.text, &edits)) {
                eprintln!("{path}: left alone: {error}");
                refused += 1;
                continue;
            }
            changed += 1;
            if self.json {
                let mut item = json!({"path": path.to_string()});
                if show {
                    item["diff"] = diff(&path.to_string(), &file.text, &edits).into();
                }
                items.push(item);
            } else if show {
                print!("{}", self.paint.diff(&diff(&path.to_string(), &file.text, &edits)));
            } else {
                println!("{path}");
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
                print!("{}", apply(text, &edits));
                ExitCode::SUCCESS
            }
            Err(reason) => {
                print!("{text}");
                fail(reason)
            }
        }
    }

    /// Makes fixes until none is left. One can make another one possible.
    fn fix(&mut self, parts: &[PathBuf], unsafe_too: bool) -> Result<(), String> {
        for id in self.chosen(parts) {
            let file = self.project.file(id).expect("just listed");
            let (path, kind, old) = (file.path.clone(), file.kind, file.text.clone());
            let mut count = 0;
            for _ in 0..10 {
                let edits = self.project.fixes(id, unsafe_too);
                if edits.is_empty() {
                    break;
                }
                count += edits.len();
                let text = apply(&self.project.file(id).expect("just listed").text, &edits);
                let scan = scan_file(&text, kind, self.project.wrappers());
                self.project.set(&path, text, scan, None);
                self.project.join();
            }
            let new = &self.project.file(id).expect("just listed").text;
            if *new != old {
                replace(&path, &old, new).map_err(|error| format!("{}: {error}", path.display()))?;
                eprintln!("{}: {count} edits", slashed(path.strip_prefix(&self.root).unwrap_or(&path)));
            }
        }
        Ok(())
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
            println!(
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
            ["", ".sty", ".cls"].iter().find_map(|ending| installed.path(&format!("{word}{ending}")))
        };
        let Some((path, line)) = site.or_else(|| Some((package().filter(|_| word == spelling)?, 0))) else {
            return self.sites(spelling, own);
        };
        let text = std::fs::read(&path).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let text: String = text.lines().nth(line as usize).unwrap_or_default().trim().chars().take(160).collect();
        if !self.json {
            println!("{}:{}: definition: {text}", slashed(&path), line + 1);
        }
        self.print(vec![json!({"path": slashed(&path), "line": line + 1, "role": "definition", "text": text})]);
        ExitCode::SUCCESS
    }

    /// What an editor shows for a command.
    fn explain(&self, word: &str) -> ExitCode {
        let mut ids = self.project.files().map(|(id, _)| id);
        match ids.find_map(|id| self.project.manual(id, word, Space::Macro)) {
            Some(text) => {
                println!("{}", text.replace("```latex\n", "").replace("\n```", ""));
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
                println!("{place}: {role}: {text}");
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
        let mut items = Vec::new();
        for (site, new) in &sites {
            let (place, mut value) = self.place(site.file, site.start, site.end);
            if !self.json {
                println!("{place}: {}", if write { "renamed" } else { "would rename" });
            }
            value["newText"] = new.as_str().into();
            items.push(value);
        }
        self.print(items);
        if write {
            for group in sites.chunk_by(|(a, _), (b, _)| a.file == b.file) {
                let file = self.project.file(group[0].0.file).expect("file of a result");
                let mut text = file.text.clone();
                for (site, new) in group.iter().rev() {
                    text.replace_range(site.start as usize..site.end as usize, new);
                }
                if let Err(error) = replace(&file.path, &file.text, &text) {
                    eprintln!("tex-ls: {}: {error}", file.path.display());
                    return ExitCode::from(2);
                }
            }
        }
        ExitCode::SUCCESS
    }
}

/// Writes only if the file still has the bytes the edit was computed from.
fn replace(path: &Path, old: &str, new: &str) -> std::io::Result<()> {
    let now = std::fs::read(path)?;
    if now != old.as_bytes() {
        let utf8 = std::str::from_utf8(&now).is_ok();
        return Err(std::io::Error::other(if utf8 { "it was changed meanwhile" } else { "it is not in UTF-8" }));
    }
    std::fs::write(path, new)
}
