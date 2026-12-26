//! The reference of the rules in `docs`, made from the rules and their cases,
//! and the schema of `tex-ls.toml`. `UPDATE=1 cargo test --test rules` writes
//! them.
use crate::{cases, check};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use texls::config::Config;
use texls::rules::{RENAMED, RULES};

const LATEX: &str = "\
# Rules for LaTeX

What `tex-ls check` and the editor report in documents, packages and their
sources. Bibliographies have [their own rules](bib-linter-rules.md).
";

const BIBTEX: &str = "\
# Rules for bibliographies

What `tex-ls check` and the editor report in `.bib` files. Documents have
[their own rules](linter-rules.md).
";

const SETTINGS: &str = "
[Settings](configuration.md#lint) turn rules on and off, and
[comments](../guide/linting.md#comments) do so for a part of a file.
`tex-ls check --fix` applies the fixes marked as safe. They keep the printed
document as it is, or make it what was certainly meant. `--unsafe-fixes`
applies the others as well.
";

/// Compares a file of the repository with what it should be, or writes it.
fn compare(name: &str, text: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
    if std::env::var_os("UPDATE").is_some() {
        std::fs::write(&path, text).unwrap();
    }
    let found = std::fs::read_to_string(&path).unwrap();
    assert!(found == text, "{name} is out of date: UPDATE=1 cargo test --test rules");
}

fn page(intro: &str, bibliography: bool) -> String {
    let mut table = String::from("\n| Rule | Severity | Default | Fix |\n| --- | --- | --- | --- |\n");
    let mut rules = String::new();
    let find = |id: &str| cases::all().find(|(_, _, (rule, ..))| *rule == id).unwrap();
    let cases = RULES.iter().map(|rule| (rule, find(rule.id)));
    for (rule, (path, [head, tail], (id, wrong, fixed, right))) in
        cases.filter(|(_, (path, ..))| path.ends_with(".bib") == bibliography)
    {
        let found = check(path, &format!("{head}{wrong}{tail}"), &format!("[lint]\nselect = ['{id}']"));
        let fix = found[0].fix.as_ref().map_or("", |fix| if fix.safe { "safe" } else { "unsafe" });
        let state = if rule.on { "on" } else { "off" };
        let severity = rule.severity.name();
        writeln!(table, "| [`{id}`](#{id}) | {severity} | {state} | {fix} |").unwrap();
        let language = if bibliography { "bibtex" } else { "tex" };
        let block = |text: &str| format!("```{language}\n{}\n```\n", text.trim_end());
        let help = if found[0].help.is_empty() { "" } else { "\\\n> help: " };
        let message = format!("{}{help}{}", found[0].message, found[0].help);
        write!(rules, "\n## `{id}`\n\n{}\n\n{}\n> {severity}: {message}\n", rule.about, block(wrong)).unwrap();
        if !fixed.is_empty() {
            let title =
                if fix == "safe" { "The fix makes this of it" } else { "The fix, which is not safe, makes this of it" };
            write!(rules, "\n{title}:\n\n{}", block(fixed)).unwrap();
        }
        let right: Vec<&str> = right.iter().map(|text| text.trim_end()).filter(|text| text != fixed).collect();
        if !right.is_empty() {
            write!(rules, "\nNothing is reported for:\n\n{}", block(&right.join("\n\n"))).unwrap();
        }
    }
    format!("{intro}{SETTINGS}{table}{rules}")
}

#[test]
fn the_reference_shows_every_rule() {
    compare("docs/reference/linter-rules.md", &page(LATEX, false));
    compare("docs/reference/bib-linter-rules.md", &page(BIBTEX, true));
}

/// Something that fits a part of the schema.
fn example(schema: &Value) -> String {
    let first = |values: &Value| values[0].as_str().unwrap().to_owned();
    let quoted = |text: String| format!("'{text}'");
    match schema["type"].as_str() {
        _ if schema.get("$ref").is_some() => quoted("ellipsis".to_owned()),
        Some("integer") => "7".to_owned(),
        Some("array") => format!("[{}]", example(&schema["items"])),
        Some("string") if schema.get("enum").is_some() => quoted(first(&schema["enum"])),
        Some("string") => quoted("name".to_owned()),
        Some("object") => match &schema["additionalProperties"] {
            Value::Bool(false) => {
                let parts = schema["properties"].as_object().unwrap().iter();
                let parts = parts.map(|(name, part)| {
                    format!("{name} = {}", if name == "like" { quoted("NAME".to_owned()) } else { example(part) })
                });
                format!("{{ {} }}", parts.collect::<Vec<_>>().join(", "))
            }
            other => format!("{{ own = {} }}", example(other)),
        },
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_schema_knows_what_the_settings_know() {
    let name = "tex-ls.schema.json";
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap();
    let mut schema: Value = serde_json::from_str(&text).unwrap();
    let rules = RULES.iter().map(|rule| json!({"const": rule.id, "description": rule.about}));
    let old: Vec<&str> = RENAMED.iter().map(|(old, _)| *old).collect();
    let old = json!({"enum": old, "description": "The old name of a rule.", "deprecated": true});
    let rules: Vec<Value> = rules.chain([old]).collect();
    schema["definitions"]["rule"] = json!({"description": "A rule.", "oneOf": rules});
    compare(name, &format!("{}\n", serde_json::to_string_pretty(&schema).unwrap()));
    // A setting for every key, all of which must be accepted.
    let parts = schema["properties"].as_object().unwrap().iter();
    let lines: Vec<String> = parts
        .map(|(name, part)| {
            format!("{name} = {}", example(part).replace("NAME", if name == "commands" { "label" } else { "align" }))
        })
        .collect();
    let config = Config::parse(&lines.join("\n"), PathBuf::from("/p"));
    assert_eq!(config.mistakes, [], "{}", lines.join("\n"));
    // And every key that is accepted is one of them.
    let source = include_str!("../../src/config.rs");
    let source = &source[..source.find("/// What `init` writes").unwrap()];
    let words = source.lines().filter_map(|line| line.trim().strip_prefix('"')?.split_once("\" =>"));
    for word in words.flat_map(|(words, _)| words.split("\" | \"")) {
        assert!(text.contains(&format!("\"{word}\": {{")), "{word} is not in the schema");
    }
}
