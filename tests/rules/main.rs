//! Every rule on a mistake, on its fix, and on text that only looks like one.
mod cases;
mod reference;

use cases::{HEAD, TAIL};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use texls::config::Config;
use texls::library::{KERNEL, Summary};
use texls::project::{FileId, FileKind, Project, scan_file};
use texls::rules::{Diagnostic, RULES};
use texls::text::apply;

fn read(path: &str, text: &str, config: &str) -> (Project, FileId) {
    let mut project = Project::new(vec![PathBuf::from("/p")]);
    project.exists = Some(|_| false);
    project.configure(Path::new("/p"), Some(Config::parse(config, PathBuf::from("/p"))));
    let mut files = vec![(path, text.to_owned())];
    match path {
        "/p/refs.bib" => files.push(("/p/main.tex", format!("{HEAD}\\cite{{used}}\\bibliography{{refs}}{TAIL}"))),
        "/p/chapters/one.tex" => files.extend([
            ("/p/main.tex", format!("{HEAD}\\input{{chapters/one}}{TAIL}")),
            ("/p/chapters/two.tex", String::new()),
        ]),
        _ => {}
    }
    if path != "/p/own.sty" {
        files.push((
            "/p/own.sty",
            "\\ProvidesPackage{own}\\DeclareOption{a}{}\\ProcessOptions\\newcommand{\\mine}{}".to_owned(),
        ));
    }
    for (path, text) in &files {
        let path = Path::new(path);
        let scan = scan_file(text, FileKind::of(path).unwrap(), project.wrappers());
        project.set(path, text.clone(), scan, None);
    }
    project.install(None);
    project.join();
    let kernel = "\\def\\documentclass{}\\def\\begin{}\\def\\end{}\\def\\section{}\\def\\label{}\\def\\ref{}\\def\\input{}\\def\\usepackage{}\\def\\textbf{}\\def\\newif{}\\def\\ifx{}\\def\\newcounter{}";
    let summary = |name: &str, text: &str| (name.to_owned(), Some(Summary::of(Path::new(name), text)));
    let mut known = vec![
        summary(KERNEL, kernel),
        summary("amsmath.sty", "\\newcommand{\\dfrac}[2]{}\\make{Engine}"),
        summary("article.cls", ""),
        summary("beamer.cls", ""),
    ];
    known.extend(["own.sty", "input.tex", "gone.tex", "gone"].map(|name| (name.to_owned(), None)));
    project.learn(known);
    let id = project.id(Path::new(path)).unwrap();
    (project, id)
}

fn check(path: &str, text: &str, config: &str) -> Vec<Diagnostic> {
    let (project, id) = read(path, text, config);
    project.diagnostics(id)
}

#[test]
fn every_rule_finds_its_mistake_and_nothing_else() {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut failures = Vec::new();
    for (path, [head, tail], (rule, wrong, fixed, right)) in cases::all() {
        seen.insert(rule);
        // Alone, so that rules which are off by default run as well.
        let config = format!("[lint]\nselect = ['{rule}']");
        let text = format!("{head}{wrong}{tail}");
        let (project, id) = read(path, &text, &config);
        let found = project.diagnostics(id);
        let codes: Vec<_> = found.iter().map(|item| item.code).collect();
        if codes != [*rule] {
            failures.push(format!("{wrong}: {codes:?}, not {rule}"));
            continue;
        }
        let edits = found[0].fix.iter().flat_map(|fix| project.edits(id, fix));
        let edits: Vec<_> = edits.map(|(_, start, end, new)| (start, end, new)).collect();
        let result = if edits.is_empty() { String::new() } else { apply(&text, &edits) };
        let wanted = if fixed.is_empty() { String::new() } else { format!("{head}{fixed}{tail}") };
        if result != wanted {
            failures.push(format!("the fix of {rule} makes {result}"));
        }
        for right in right.iter().chain((!fixed.is_empty()).then_some(fixed)) {
            let found = check(path, &format!("{head}{right}{tail}"), &config);
            failures.extend(found.first().map(|item| format!("{rule} in {right}: {}", item.message)));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let all: BTreeSet<&str> = RULES.iter().map(|rule| rule.id).collect();
    assert_eq!(seen, all, "every rule has a case");
}

#[test]
fn a_missing_end_of_a_row_is_one_mistake() {
    let codes = |rows: &str, config: &str| {
        let text = format!("{HEAD}\\begin{{tabular}}{{ll}}{rows}\\end{{tabular}}{TAIL}");
        check("/p/main.tex", &text, config).into_iter().map(|item| item.code).collect::<Vec<_>>()
    };
    assert_eq!(codes("a & b \\hline c & d", ""), ["misplaced-table-command"]);
    assert_eq!(codes("a & b \\hline c & d & e", ""), ["misplaced-table-command", "too-many-columns"]);
    let only = "[lint]\nselect = ['too-many-columns']";
    assert_eq!(codes("a & b \\hline c & d", only), ["too-many-columns"]);
}

#[test]
fn comments_and_settings_turn_rules_off() {
    let codes = |text: &str, config: &str| {
        let found = check("/p/main.tex", &format!("{HEAD}{text}{TAIL}"), config);
        found.into_iter().map(|item| item.code).collect::<Vec<_>>()
    };
    let wrong = "$$a$$";
    assert_eq!(codes(wrong, ""), ["dollar-display-math"]);
    assert_eq!(codes(wrong, "[lint]\nignore = ['dollar-display-math']"), [""; 0]);
    assert_eq!(codes(&format!("% tex-ls skip dollar-display-math: old\n{wrong}\n"), ""), [""; 0]);
    assert_eq!(codes(&format!("% tex-ls skip ellipsis\n{wrong}...\n"), ""), ["dollar-display-math"]);
    assert_eq!(
        codes(&format!("% tex-ls skip\n\\begin{{center}}\n{wrong}\n\\end{{center}}\n{wrong}"), ""),
        ["dollar-display-math"]
    );
    assert_eq!(codes(&format!("% tex-ls-lint off\n{wrong}\n% tex-ls-lint on\n{wrong}"), ""), ["dollar-display-math"]);
    assert_eq!(codes(&format!("% tex-ls-format skip-file\n{wrong}"), ""), ["dollar-display-math"]);
    for list in ["ellipsis dollar-display-math", "ellipsis,dollar-display-math", "ellipsis, dollar-display-math: so"] {
        assert_eq!(codes(&format!("% tex-ls skip {list}\n{wrong}...\n"), ""), [""; 0], "{list}");
        // One of them has nothing to do.
        assert_eq!(codes(&format!("% tex-ls skip {list}\n{wrong}\n"), ""), ["inert-suppression"], "{list}");
    }
    // `\\` ends a line, and `\%` is a percent sign.
    assert_eq!(codes(&format!("{wrong}\\\\% tex-ls skip dollar-display-math"), ""), [""; 0]);
    assert_eq!(codes(&format!("{wrong}\\% tex-ls skip dollar-display-math"), ""), ["dollar-display-math"]);
    // Settings and comments from before a rule had its name.
    assert_eq!(codes("% tex-ls skip unclosed-math-delimiter\n\\[ \\left( a \\]", ""), [""; 0]);
    let old = "[lint]\nselect = ['missing-file', 'unclosed-math-delimiter']";
    assert_eq!(codes("$$a$$ \\input{gone} \\[ \\left( a \\]", old), ["file-not-found", "unmatched-delimiter"]);
    assert_eq!(codes("% tex-ls skip-file\n{", ""), ["unclosed-brace"], "what is broken is always shown");
}

#[test]
fn settings_that_are_wrong_are_reported_and_the_others_apply() {
    let settings = "[lint]\nignore = ['ellipsis', 'elipsis']\nselct = 1\n[format]\nline-width = 'a'\nwrap = 'sentence'\n[commands.fig]\nlike = 'ref'\nprefix = 'fig:'\n[commands.other]\nlike = 'textbf'\n[environments.code]\nlike = 'lstlisting'\n[environments.eqn]\nlike = 'equation'\nbegin = ['beq']\nend = ['eeq']\n[build]\nroot =";
    let config = Config::parse(settings, PathBuf::from("/p"));
    let places: Vec<&str> = config.mistakes.iter().map(|(place, _)| &settings[place.clone()]).collect();
    assert_eq!(places, ["'elipsis'", "selct", "'a'", "'textbf'", ""], "{:?}", config.mistakes);
    assert_eq!(config.ignore, ["ellipsis"]);
    assert_eq!(config.format.wrap(), texls::config::Wrap::Sentence);
    let text = "\\label{fig:a}\\fig{a}\\fig{b}\\begin{code}{\\end{code}\\beq sin \\eeq";
    let found = check("/p/main.tex", &format!("{HEAD}{text}{TAIL}"), settings);
    let codes: Vec<_> = found.iter().map(|item| (item.code, item.message.as_str())).collect();
    assert_eq!(
        codes,
        [
            ("undefined-reference", "there is no label `fig:b`"),
            ("math-operator-name", "`sin` prints as a product of letters; use `\\sin`")
        ]
    );
}
