//! The command line, run as people and scripts run it.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("tex-ls-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    for (path, text) in files {
        let path = folder.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    folder
}

/// The status and what was printed.
fn run(program: &str, folder: &Path, words: &str, input: &str) -> (i32, String) {
    let mut command = Command::new(program);
    command.current_dir(folder).args(words.split_whitespace());
    command.env("XDG_CACHE_HOME", env!("CARGO_TARGET_TMPDIR"));
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // A program may end without reading any of it.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let done = child.wait_with_output().unwrap();
    (done.status.code().unwrap(), String::from_utf8(done.stdout).unwrap())
}

const NEW: &str = env!("CARGO_BIN_EXE_tex-ls");

#[test]
fn files_that_are_left_out_are_neither_reported_nor_changed() {
    let bad = "\\ref{nowhere}\n\\begin{itemize}\n\\item a\n\\end{itemize}\n";
    let folder = folder(
        "left-out",
        &[
            (
                "main.tex",
                "\\documentclass{article}\n\\begin{document}\n\\input{made/a}\\ref{made}\n\\input{b}\n\\end{document}\n",
            ),
            ("made/a.tex", &format!("\\label{{made}}{bad}")),
            ("b.tex", bad),
            ("tex-ls.toml", "exclude = [\"made/\"]\n"),
        ],
    );
    let run = |words: &str| run(NEW, &folder, words, "").1;
    let files =
        |shown: &str| -> Vec<String> { shown.lines().map(|line| line.split(':').next().unwrap().to_owned()).collect() };
    // Its label is known all the same.
    assert_eq!(files(&run("check --no-config")), ["b.tex", "made/a.tex"]);
    assert_eq!(files(&run("check")), ["b.tex"]);
    assert_eq!(files(&run("check made/a.tex")), ["made/a.tex"]);
    assert_eq!(files(&run("check --force-exclude made/a.tex b.tex")), ["b.tex"]);
    assert_eq!(files(&run("check --exclude b.tex")), [""; 0]);
    assert_eq!(run("format ."), "b.tex\n");
    assert!(std::fs::read_to_string(folder.join("made/a.tex")).unwrap().ends_with(bad));
    assert_eq!(run("format made/a.tex"), "made/a.tex\n");
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_file_that_a_document_prints_stays_as_it_is() {
    let code = "\\begin{a}\n   \\foo   ... \\ref{b}\n";
    let main = "\\documentclass{article}\n\\usepackage{listings}\n\\begin{document}\n\\lstinputlisting{code/a}\n\\end{document}\n";
    let folder = folder("printed", &[("main.tex", main), ("code/a.tex", code)]);
    let run = |words: &str| run(NEW, &folder, words, "");
    assert_eq!(run("check --all"), (0, String::new()));
    assert_eq!(run("check --all --fix"), (0, String::new()));
    assert_eq!(run("format --check ."), (0, String::new()));
    assert_eq!(run("format code/a.tex"), (1, String::new()));
    assert_eq!(std::fs::read_to_string(folder.join("code/a.tex")).unwrap(), code);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_text_can_have_any_ending() {
    let main = "\\documentclass{article}\n\\begin{document}\n\\input{a.pdf_tex}\\input{b.txt}\\input{c.txt}\n\\ref{a}\n\\end{document}\n";
    let other = "\\label{a}\n  \\begin{x}\n";
    let folder = folder("endings", &[("main.tex", main), ("a.pdf_tex", other), ("b.txt", "b")]);
    let shown = "main.tex:3:38: error: there is no file `c.txt` [file-not-found]\n";
    assert_eq!(run(NEW, &folder, "check", ""), (1, shown.into()));
    std::fs::write(folder.join("c.txt"), "c").unwrap();
    std::fs::write(folder.join("main.tex"), main.replace("ref{a}", "ref{a}\\ref{b}")).unwrap();
    let shown = "main.tex:4:13: warning: there is no label `b` [undefined-reference]\n";
    assert_eq!(run(NEW, &folder, "check", ""), (1, shown.into()));
    // Programs make such files, so they are left to them.
    assert_eq!(run(NEW, &folder, "format .", ""), (0, String::new()));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_file_in_another_encoding_is_left_alone() {
    let folder = folder("latin", &[]);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.tex"), b"\\begin{x}\n\xe9\n\\end{x}\n").unwrap();
    for words in ["format .", "format --check ."] {
        assert_eq!(run(NEW, &folder, words, ""), (1, String::new()), "{words}");
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn standard_input_can_be_a_file_of_the_project() {
    let main = "\\documentclass{article}\n\\begin{document}\n\\input{a}\\label{here}\n\\end{document}\n";
    let folder = folder("input", &[("main.tex", main), ("a.tex", "\\begin{x}\ny\n\\end{x}\n")]);
    let run = |words: &str, input: &str| run(NEW, &folder, words, input);
    let shown = run("check - --stdin-filepath a.tex", "\\ref{here}\\ref{nowhere}\n");
    assert_eq!(shown, (1, "a.tex:1:16: warning: there is no label `nowhere` [undefined-reference]\n".into()));
    assert_eq!(run("format -", "\\begin{x}\ny\n\\end{x}"), (0, "\\begin{x}\n  y\n\\end{x}\n".into()));
    assert_eq!(run("format - --stdin-filepath new.bib", "@a{b,c=1}").0, 0);
    // Some filters are called like this. It must not format the folder.
    assert_eq!(run("format", "\\begin{x}"), (2, String::new()));
    assert_eq!(std::fs::read_to_string(folder.join("a.tex")).unwrap(), "\\begin{x}\ny\n\\end{x}\n");
    std::fs::remove_dir_all(folder).unwrap();
}

/// Windows and macOS do not care about capitals. A link does the same elsewhere.
#[test]
fn a_file_with_two_names_is_one_file() {
    let main = "\\documentclass{article}\n\\begin{document}\n\\input{intro}\\ref{a}\n\\end{document}\n";
    let folder =
        folder("capitals", &[("main.tex", main), ("Intro.tex", "\\label{a}\\ref{b}\n"), (".gitignore", "intro.tex")]);
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink("Intro.tex", folder.join("intro.tex"));
    let run = |words: &str| run(NEW, &folder, words, "");
    assert_eq!(run("check"), (1, "Intro.tex:1:15: warning: there is no label `b` [undefined-reference]\n".into()));
    let (_, uses) = run("refs a");
    let places: Vec<&str> = uses.lines().filter_map(|line| line.split(':').next()).collect();
    assert_eq!(places, ["Intro.tex", "main.tex"], "{uses}");
    std::fs::remove_dir_all(folder).unwrap();
}

/// Git knows whether a difference is one.
#[test]
fn a_shown_difference_can_be_applied() {
    let item = "\\begin{itemize}\n\\item a\n\\end{itemize}\n";
    let texts = [
        format!("{item}{}{item}\n\n\n\nEnd", "a\nb\n".repeat(6)),
        format!("{item}a\nb\nc\nd\n{item}"),
        format!("\n\n\n{item}x"),
        "a  \nb\nc\nd\ne\nf\ng\nh  \n\n\n\n".to_owned(),
        "a  \r\nb\r\n\\begin{x}\r\nc\r\n\\end{x}".to_owned(),
        "x".to_owned(),
    ];
    let names: Vec<String> = (0..texts.len()).map(|index| format!("{index}.tex")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(String::as_str).zip(texts.iter().map(String::as_str)).collect();
    let folder = folder("difference", &files);
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("not checked: there is no git here");
        return;
    }
    let (status, shown) = run(NEW, &folder, "format --diff", "");
    assert_eq!(status, 1);
    let read = || names.iter().map(|name| std::fs::read_to_string(folder.join(name)).unwrap()).collect::<Vec<_>>();
    assert_eq!(read(), texts);
    assert_eq!(run("git", &folder, "-c core.autocrlf=false apply -p0 --whitespace=nowarn -", &shown).0, 0, "{shown}");
    let applied = read();
    for (name, text) in names.iter().zip(&texts) {
        std::fs::write(folder.join(name), text).unwrap();
    }
    run(NEW, &folder, "format .", "");
    assert_eq!(applied, read());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn answers_have_a_form_for_people_and_one_for_programs() {
    let main = "\\documentclass{article}\n\\begin{document}\n\\section{One}\\label{first}\nSee\t\\ref{frist}.\n\\end{document}\n";
    let folder = folder("output", &[("main.tex", main), ("latin.tex", "")]);
    let run = |words: &str| run(NEW, &folder, words, "");
    let (message, help) = ("there is no label `frist`", "did you mean `first`?");
    assert_eq!(run("check"), (1, format!("main.tex:4:10: warning: {message}; {help} [undefined-reference]\n")));
    let github = format!("::warning file=main.tex,line=4,col=10,title=undefined-reference::{message}%0A{help}\n");
    assert_eq!(run("check --output github"), (1, github));
    let (_, full) = run("check --output full --color always");
    assert!(full.contains("\u{1b}["), "{full}");
    let (_, full) = run("check --output full --color never");
    let lines: Vec<&str> = full.lines().collect();
    assert!(lines[0].starts_with("main.tex:4:10: warning: there is no label `frist` ["), "{full}");
    assert!(full.contains("= help: did you mean `first`?"), "{full}");
    let marks = lines.iter().position(|line| line.contains("^^")).expect("the place is marked");
    let column = |line: &str, part: &str| line.find(part).unwrap();
    assert_eq!(column(lines[marks], "^^"), column(lines[marks - 1], "frist}"), "{full}");
    let (_, json) = run("check --json");
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(json.to_string().contains("undefined-reference"));
    // Lines and commands that are not UTF-8 are not a reason to stop.
    std::fs::write(folder.join("latin.tex"), b"\\begin{a}\n\xe4\n\\end{a}\n").unwrap();
    std::fs::write(folder.join("more.tex"), "\\begin{a}\nb\n\\end{a}\n").unwrap();
    assert_eq!(run("format latin.tex more.tex"), (1, "more.tex\n".to_owned()));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn names_can_be_asked_for() {
    let main = "\\documentclass{article}\n% Marks a word.\n\\newcommand{\\mark}[1]{#1}\n\\begin{document}\n\\mark{a}\n\\end{document}\n";
    let folder = folder("asked", &[("main.tex", main)]);
    let run = |words: &str| run(NEW, &folder, words, "");
    assert_eq!(run("def \\mark"), (0, "main.tex:3:14: definition: \\newcommand{\\mark}[1]{#1}\n".to_owned()));
    assert_eq!(run("def \\gone").0, 1);
    assert_eq!(run("refs \\mark").1.lines().count(), 2);
    let (status, shown) = run("explain \\mark");
    assert!(status == 0 && shown.contains("Marks a word."), "{shown}");
    assert!(run("explain \\section").1.contains("\\section"));
    assert!(run("explain ellipsis").1.contains("\\dots"));
    assert_eq!(run("explain nothing-like-it").0, 2);
    assert_eq!(run("init").0, 0);
    assert_eq!(run("check --no-config").0, 0);
    assert_eq!(run("check").0, 0, "every setting that `init` writes is one");
    for words in ["explain", "explain ellipsis", "explain \\section", "def \\mark", "outline main.tex"] {
        let shown = run(&format!("{words} --json")).1;
        assert!(serde_json::from_str::<serde_json::Value>(&shown).is_ok_and(|shown| shown.is_array()), "{shown}");
    }
    let example = std::fs::read_to_string(folder.join("tex-ls.toml")).unwrap();
    std::fs::write(folder.join("tex-ls.toml"), example.replace("# root", "root").replace("main.tex", "gone.tex"))
        .unwrap();
    assert_eq!(run("check").0, 2, "the main file does not exist");
    assert_ne!(run("init").0, 0, "it does not replace settings");
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_wrong_command_says_what_is_right() {
    let told = |words: &[&str]| {
        let done = Command::new(NEW).args(words).output().unwrap();
        assert_eq!((done.status.code(), done.stdout.len()), (Some(2), 0));
        String::from_utf8(done.stderr).unwrap()
    };
    assert_eq!(told(&["chek", "."]), "tex-ls: there is no command `chek`; tex-ls --help lists them\n");
    assert_eq!(told(&["rename", "a"]), "tex-ls: usage: tex-ls rename OLD NEW [--write]\n");
    assert!(told(&[]).contains("check [PATH..]"));
}

#[test]
fn a_chapter_folder_belongs_to_the_project_above_it() {
    let main =
        "\\documentclass{article}\n\\begin{document}\n\\input{ch/a}\\ref{one}\\ref{elsewhere}\n\\end{document}\n";
    let files = [("main.tex", main), ("ch/a.tex", "\\label{one}\\ref{lost}\n"), ("ch/main.txt", "")];
    let folder = folder("above", &files);
    let run = |at: &str, words: &str| run(NEW, &folder.join(at), words, "");
    let lost = "warning: there is no label `lost` [undefined-reference]\n";
    let gone = "warning: there is no label `elsewhere` [undefined-reference]\n";
    assert_eq!(run("ch", "check"), (1, format!("a.tex:1:17: {lost}")));
    assert_eq!(run("ch", "check .."), (1, format!("a.tex:1:17: {lost}../main.tex:3:27: {gone}")));
    assert_eq!(run("ch", "check --root .."), (1, format!("a.tex:1:17: {lost}../main.tex:3:27: {gone}")));
    assert_eq!(run("ch", "check --root .. main.tex"), (1, format!("../main.tex:3:27: {gone}")));
    let renamed = "a.tex:1:8: renamed\n../main.tex:3:18: renamed\n";
    assert_eq!(run("ch", "rename one two --write"), (0, renamed.to_owned()));
    assert!(std::fs::read_to_string(folder.join("main.tex")).unwrap().contains("\\ref{two}"));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_letter_next_to_a_folder_is_not_its_project() {
    let letter = "\\documentclass{letter}\n\\begin{document}\n\\end{document}\n";
    let files = [("letter.tex", letter), ("notes/a.tex", "\\label{one}\n"), ("other/b.tex", "\\ref{one}\n")];
    let folder = folder("letter", &files);
    let sites = |at: &str| run(NEW, &folder.join(at), "refs one", "").1;
    assert_eq!(sites("notes"), "a.tex:1:8: definition: \\label{one}\n");
    assert_eq!(sites("."), "notes/a.tex:1:8: definition: \\label{one}\nother/b.tex:1:6: use: \\ref{one}\n");
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn files_of_several_projects_are_all_checked() {
    let bad = "\\documentclass{article}\n\\begin{document}\n\\ref{gone}\n\\end{document}\n";
    let folder = folder(
        "several",
        &[("here/a/main.tex", bad), ("here/main.tex", bad), ("there/main.tex", bad), ("clean/x.tex", "")],
    );
    let files = |words: &str| {
        let shown = run(NEW, &folder.join("here"), words, "").1;
        shown.lines().map(|line| line.split(':').next().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(files("check ../clean a"), ["a/main.tex"]);
    assert_eq!(files("check ../there"), ["../there/main.tex"]);
    assert_eq!(files("check ../there/main.tex a/main.tex"), ["a/main.tex", "../there/main.tex"]);
    assert_eq!(files("check --root ../there main.tex"), ["../there/main.tex"]);
    assert_eq!(files("check"), ["a/main.tex", "main.tex"]);
    std::fs::remove_dir_all(folder).unwrap();
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_no_clean_file() {
    use std::os::unix::fs::PermissionsExt;
    let folder = folder("closed", &[("a.tex", "a\n"), ("b.tex", "b\n")]);
    std::fs::set_permissions(folder.join("a.tex"), std::fs::Permissions::from_mode(0o0)).unwrap();
    if std::fs::read(folder.join("a.tex")).is_err() {
        for (words, status) in
            [("check", 1), ("check a.tex", 1), ("check b.tex", 0), ("format .", 1), ("format --check", 1)]
        {
            assert_eq!(run(NEW, &folder, words, "").0, status, "{words}");
        }
    }
    std::fs::remove_dir_all(folder).unwrap();
}

/// `tex-ls outline paper.tex | head -1`
#[cfg(unix)]
#[test]
fn nobody_has_to_read_everything() {
    let folder = folder("pipe", &[("a.tex", &"\\section{One}\n".repeat(20_000))]);
    let mut command = Command::new(NEW);
    let mut child = command
        .current_dir(&folder)
        .args(["outline", "a.tex"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    assert_eq!(String::from_utf8(child.wait_with_output().unwrap().stderr).unwrap(), "");
    std::fs::remove_dir_all(folder).unwrap();
}
