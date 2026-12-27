//! The reference of the rules in `docs`, made from the rules and their cases,
//! and the schema of `tex-ls.toml`. `UPDATE=1 cargo test --test rules` writes
//! them.
use crate::{cases, check};
use serde_json::{Value, json};
use std::collections::BTreeSet;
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
    let language = if bibliography { "bibtex" } else { "tex" };
    let block = |text: &str| format!("```{language}\n{}\n```\n", text.trim_end());
    for rule in RULES {
        let id = rule.id;
        let cases = cases::all().filter(|(path, _, case)| case.0 == id && path.ends_with(".bib") == bibliography);
        let mut fixes = BTreeSet::new();
        let mut shown = Vec::new();
        for (path, [head, tail], case) in cases {
            let found =
                check(path, &format!("{head}{}{tail}", case.1), &format!("[lint]\nselect = ['{id}']")).remove(0);
            let fix = found.fix.as_ref().map_or("", |fix| if fix.safe { "safe" } else { "unsafe" });
            // The first case, and the first one with a fix.
            if shown.is_empty() || fixes.is_empty() && !fix.is_empty() {
                let intro = if shown.is_empty() { "" } else { "\nThis is reported as well:\n" };
                shown.push((intro, case, found, fix));
            }
            fixes.extend((!fix.is_empty()).then_some(fix));
        }
        if shown.is_empty() {
            continue;
        }
        let state = if rule.on { "on" } else { "off" };
        let severity = rule.severity.name();
        let fixes = Vec::from_iter(fixes).join(", ");
        writeln!(table, "| [`{id}`](#{id}) | {severity} | {state} | {fixes} |").unwrap();
        write!(rules, "\n## `{id}`\n\n{}\n", rule.about).unwrap();
        for (intro, (_, wrong, fixed, right), found, fix) in shown {
            let help = if found.help.is_empty() { "" } else { "\\\n> help: " };
            write!(rules, "{intro}\n{}\n> {severity}: {}{help}{}\n", block(wrong), found.message, found.help).unwrap();
            if !fixed.is_empty() {
                let safe = if fix == "safe" { "" } else { ", which is not safe," };
                write!(rules, "\nThe fix{safe} makes this of it:\n\n{}", block(fixed)).unwrap();
            }
            if !right.is_empty() {
                let right: Vec<&str> = right.iter().map(|text| text.trim_end()).collect();
                write!(rules, "\nNothing is reported for:\n\n{}", block(&right.join("\n\n"))).unwrap();
            }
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
    let words = source.lines().filter_map(|line| line.trim().strip_prefix('"')?.split_once("\" =>"));
    let words: BTreeSet<&str> = words.flat_map(|(words, _)| words.split("\" | \"")).collect();
    let mut tables = vec![(String::new(), &schema)];
    while let Some((name, table)) = tables.pop() {
        let inner = |key: &str| if name.is_empty() { key.to_owned() } else { format!("{name}.{key}") };
        if table["additionalProperties"].is_object() {
            tables.push((inner("own"), &table["additionalProperties"]));
        }
        let Some(keys) = table["properties"].as_object() else { continue };
        tables.extend(keys.iter().map(|(key, part)| (inner(key), part)));
        for word in &words {
            let config = Config::parse(&format!("{}=0", inner(word)), PathBuf::from("/p"));
            let known = !config.mistakes.iter().any(|(_, message)| message.starts_with("unknown key"));
            assert_eq!(known, keys.contains_key(*word), "{}", inner(word));
        }
    }
}
