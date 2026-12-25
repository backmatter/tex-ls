//! Makes the tables of `src/catalog.rs` from the packages themselves:
//! `cargo run --release --example catalog -- TEXLIVE_TLPDB [TEXMF_TREE...]`.
//! The trees are for packages of `lab/packages.txt` that are not installed.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use texls::hash::hash;
use texls::installed::{Installed, Search};
use texls::known::known;
use texls::library::{KERNEL, NAMED, Summary};

const ENDINGS: [&str; 9] = [".bib", ".sty", ".cls", ".bst", ".bbx", ".cbx", ".lbx", ".ldf", "enc.def"];

fn names(database: &str) -> String {
    let mut found: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let libraries: Vec<&str> = NAMED
        .iter()
        .flat_map(|group| group.iter())
        .filter(|(_, after)| *after == ".code.tex")
        .map(|(before, _)| *before)
        .collect();
    for line in database.lines().filter_map(|line| line.strip_prefix(" RELOC/").or(line.strip_prefix(" texmf-dist/"))) {
        let path = line.split(' ').next().unwrap_or_default();
        let name = path.rsplit('/').next().unwrap_or_default();
        if !["tex/", "bibtex/bst/", "bibtex/bib/"].iter().any(|start| path.starts_with(start))
            || !name.is_ascii()
            || path.starts_with("tex/plain/") && !path.ends_with(".tex")
        {
            continue;
        }
        if let Some((ending, name)) = ENDINGS.iter().find_map(|ending| Some((*ending, name.strip_suffix(ending)?))) {
            found.entry(ending).or_default().insert(name);
        } else if let Some(library) =
            name.strip_suffix(".code.tex").filter(|name| libraries.iter().any(|before| name.starts_with(before)))
        {
            found.entry(".code.tex").or_default().insert(library);
        } else if let Some(name) = name.strip_suffix(".tex")
            && ["generic", "latex", "lualatex", "luatex", "plain", "xelatex"]
                .contains(&path.split('/').nth(1).unwrap_or_default())
        {
            found.entry(".tex").or_default().insert(name);
        }
    }
    let release = database.lines().find_map(|line| line.strip_prefix("depend release/")).unwrap_or("?");
    let mut out = format!("The files of TeX Live {release}, by lab/catalog.rs\n");
    for (ending, names) in found {
        write!(out, "\n{ending}").unwrap();
        let mut width = usize::MAX;
        for name in names {
            let separator = if width > 150 { '\n' } else { ' ' };
            width = if separator == '\n' { name.len() } else { width + name.len() + 1 };
            write!(out, "{separator}{name}").unwrap();
        }
        out.push('\n');
    }
    out
}

/// The files behind one, up to those in the list.
fn reach(
    name: &str,
    listed: &HashSet<String>,
    files: &mut HashMap<String, Option<Summary>>,
    installed: &Installed,
) -> (Vec<String>, BTreeSet<String>) {
    let (mut seen, mut loads) = (vec![name.to_owned()], BTreeSet::new());
    let mut at = 0;
    while at < seen.len() {
        let file = seen[at].clone();
        at += 1;
        let summary =
            files.entry(file).or_insert_with_key(|name| installed.path(name).and_then(|path| Summary::read(&path)));
        for load in summary.as_ref().map_or(&[][..], |summary| summary.loads()) {
            if listed.contains(load) {
                loads.insert(load.clone());
            } else if installed.has(load) && !seen.contains(load) {
                seen.push(load.clone());
            }
        }
    }
    loads.remove(name);
    (seen, loads)
}

/// What a file and those that only it loads define.
fn describe(
    name: &str,
    seen: &[String],
    loads: &BTreeSet<String>,
    files: &HashMap<String, Option<Summary>>,
    format: &HashSet<String>,
) -> String {
    let mut commands: BTreeMap<String, String> = BTreeMap::new();
    for summary in seen.iter().filter_map(|file| files[file].as_ref()) {
        for item in &summary.definitions {
            let (word, signature) = (summary.name(item), summary.signature(item).replace("arg", ""));
            let letters = word
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic() || item.environment && (byte.is_ascii_digit() || byte == b'*'));
            let key = hash(word.as_bytes());
            let described = match item.environment {
                true => known().environments(key).any(|item| item.package.is_empty()),
                false => known().commands(key).any(|item| item.package.is_empty()),
            };
            let word = if item.environment { format!("@{word}") } else { word.to_owned() };
            if letters && word.len() < 40 && !described && !format.contains(&word) {
                commands.entry(word).or_insert(signature);
            }
        }
    }
    let line = |sign: char, names: Vec<&str>| {
        if names.is_empty() { String::new() } else { format!("{sign}{}\n", names.join(",")) }
    };
    let mut out = line('>', loads.iter().map(String::as_str).collect());
    out += &line('=', files[name].iter().flat_map(|summary| summary.options()).collect());
    for (word, signature) in commands {
        let separator = if signature.is_empty() { "" } else { " " };
        writeln!(out, "{word}{separator}{signature}").unwrap();
    }
    out
}

/// Commands that a file and those behind it use, with nothing to tell where they
/// come from. Packages have many ways to define a name.
fn unexplained(
    seen: &[String],
    files: &HashMap<String, Option<Summary>>,
    installed: &Installed,
    explained: &HashSet<String>,
) -> BTreeSet<String> {
    let beside = seen.iter().filter_map(|file| files[file].as_ref()).flat_map(|summary| summary.beside());
    let mut out = BTreeSet::new();
    for path in seen.iter().chain(beside).filter_map(|name| installed.path(name)) {
        let Ok(text) = std::fs::read(path) else {
            continue;
        };
        for line in String::from_utf8_lossy(&text).lines() {
            for word in line.split('%').next().unwrap_or_default().split('\\').skip(1) {
                let end = word.find(|letter: char| !letter.is_ascii_alphabetic()).unwrap_or(word.len());
                let inner = word[end..].starts_with(['@', '_', ':']);
                if (2..40).contains(&end) && !inner && !explained.contains(&word[..end]) {
                    out.insert(word[..end].to_owned());
                }
            }
        }
    }
    out
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let database = arguments.next().expect("the path of texlive.tlpdb");
    let roots = arguments.map(Into::into).collect();
    let installed = Installed::find(&Search { roots, ..Search::default() }).expect("an installation of TeX");
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/data");
    let mut listed: HashSet<String> =
        include_str!("packages.txt").split_ascii_whitespace().map(str::to_owned).collect();
    let mut files = HashMap::new();
    for name in listed.iter().filter(|name| !installed.has(name)) {
        eprintln!("{name} is not installed");
    }
    listed.retain(|name| installed.has(name));
    // What several of them load is told once.
    let mut count: HashMap<String, usize> = HashMap::new();
    for name in &listed {
        for file in reach(name, &HashSet::new(), &mut files, &installed).0 {
            *count.entry(file).or_default() += 1;
        }
    }
    listed.extend(count.into_iter().filter(|(_, count)| *count > 1).map(|(name, _)| name));
    let (seen, loads) = reach(KERNEL, &listed, &mut files, &installed);
    let mut text = describe(KERNEL, &seen, &loads, &files, &HashSet::new());
    // The kernel has a list of what TeX itself can do.
    let source =
        installed.path("expl3-code.tex").and_then(|path| std::fs::read_to_string(path).ok()).expect("the kernel");
    for line in source.lines().filter_map(|line| line.trim().strip_prefix("\\__kernel_primitive:NN \\")) {
        let name = line.split(' ').next().unwrap_or_default();
        let known = known().commands(hash(name.as_bytes())).next().is_some();
        if name.len() > 1 && name.bytes().all(|byte| byte.is_ascii_alphabetic()) && !known {
            writeln!(text, "{name}").unwrap();
        }
    }
    let format: HashSet<String> = text.lines().filter_map(|line| line.split(' ').next()).map(str::to_owned).collect();
    let mut parts = BTreeMap::from([(KERNEL.to_owned(), text)]);
    for name in listed.iter().filter(|name| *name != KERNEL) {
        let (seen, loads) = reach(name, &listed, &mut files, &installed);
        parts.insert(name.clone(), describe(name, &seen, &loads, &files, &format));
    }
    let mut explained: HashSet<String> = known().items.iter().map(|item| item.name.to_owned()).collect();
    let words = parts.values().flat_map(|text| text.lines()).filter(|line| !line.starts_with(['>', '=']));
    explained.extend(words.filter_map(|line| line.trim_start_matches('@').split(' ').next()).map(str::to_owned));
    for (name, text) in &mut parts {
        let seen = reach(name, &listed, &mut files, &installed).0;
        let words: Vec<String> = unexplained(&seen, &files, &installed, &explained).into_iter().collect();
        if !words.is_empty() {
            writeln!(text, "?{}", words.join(",")).unwrap();
        }
    }
    let mut out = "What common packages define, by lab/catalog.rs\n".to_owned();
    for (name, text) in parts {
        write!(out, "\n# {name}\n{text}").unwrap();
    }
    std::fs::write(format!("{folder}/packages.txt"), out).expect("writing");
    let database = std::fs::read_to_string(database).expect("the database");
    std::fs::write(format!("{folder}/catalog.txt"), names(&database)).expect("writing");
}
