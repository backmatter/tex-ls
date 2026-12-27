mod editor;
mod exclude;
mod format;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use texls::config::Wrap;
use texls::format::Part;
use texls::library::{KERNEL, PROGRAMMING, Summary};
use texls::project::{File, FileKind, Project, scan_file};
use texls::scan::{Fault, Kind, Wrappers, scan};
use texls::text::{Encoding, line_starts, offset, position};

fn names(text: &str, kind: Kind) -> Vec<&str> {
    let found = scan(text, false, &Wrappers::default());
    found
        .facts
        .iter()
        .filter(|fact| fact.kind == kind)
        .map(|fact| &text[fact.start as usize..fact.end as usize])
        .collect()
}

fn faults(text: &str) -> Vec<(Fault, &str)> {
    let found = scan(text, false, &Wrappers::default());
    found.problems.iter().map(|problem| (problem.fault, &text[problem.start as usize..problem.end as usize])).collect()
}

fn put(project: &mut Project, path: &str, text: &str) {
    let path = Path::new(path);
    let scan = scan_file(text, FileKind::of(path).unwrap(), project.wrappers());
    project.set(path, text.to_owned(), scan, None);
}

fn project(files: &[(&str, &str)]) -> Project {
    let mut project = Project::new(vec![PathBuf::from("/p")]);
    project.install(None);
    for (path, text) in files {
        put(&mut project, path, text);
    }
    project.join();
    project
}

fn messages(project: &Project) -> Vec<String> {
    let found =
        project.files().flat_map(|(id, file)| project.diagnostics(id).into_iter().map(move |item| (file, item)));
    let name = |file: &File| file.path.file_name().unwrap().display().to_string();
    found.map(|(file, item)| format!("{}:{} {}", name(file), item.start, item.text().replace('\n', "; "))).collect()
}

#[test]
fn names_are_found_where_tex_reads_them() {
    assert_eq!(names("\\label{a} % \\label{b}\n\\verb|\\label{c}| \\label {d}", Kind::Label), ["a", "d"]);
    assert_eq!(names("\\begin{verbatim}\\label{a}\\end{verbatim}\\label{b}", Kind::Label), ["b"]);
    assert_eq!(names("\\iffalse \\ifx a\\label{a}\\fi \\label{b}\\fi\\label{c}", Kind::Label), ["c"]);
    assert_eq!(
        names("\\cite[see][p.~1]{a, b,%\n c}\\cites{d}[x]{e}\\nocite{*}", Kind::Cite),
        ["a", "b", "c", "d", "e"]
    );
    assert_eq!(
        names("\\cref{a,b}\\ref{c,d}\\hyperref[e]{x}\\crefrange{f}{g}", Kind::Ref),
        ["a", "b", "c,d", "e", "f", "g"]
    );
    assert_eq!(names("\\url{x%y}\\label{a}\\href{http://b%c}{\\label{d}}", Kind::Label), ["a", "d"]);
    assert_eq!(
        names("\\begin{lstlisting}[caption={a,b}, label={lst:x}]\n{\n\\end{lstlisting}", Kind::Label),
        ["lst:x"]
    );
    assert_eq!(names("\\begin{enumerate}[label=(\\alph*)]\\end{enumerate}", Kind::Label), [""; 0]);
    assert_eq!(names("\\input chapter \\input{a}\\include{b}", Kind::Input), ["chapter", "a", "b"]);
}

#[test]
fn a_short_verb_character_makes_text_literal_until_it_is_deleted() {
    let text = "|\\label{a}|\\MakeShortVerb{\\|}|\\label{b}{|\\label{c}\\DeleteShortVerb{\\|}|\\label{d}|";
    assert_eq!(names(text, Kind::Label), ["a", "c", "d"]);
    assert_eq!(faults(text), []);
}

#[test]
fn definitions_are_found_and_their_bodies_are_inert() {
    let text = "\\newcommand*{\\a}[1]{\\begin{x}}\\def\\b#1{\\end{x}}\\NewDocumentCommand\\c{m}{\\label{#1}}\\let\\d=\\a\\newenvironment{e}{\\begin{y}}{\\end{y}}";
    assert_eq!(names(text, Kind::Macro), ["a", "b", "c", "d"]);
    assert_eq!(names(text, Kind::EnvDef), ["e"]);
    assert_eq!(faults(text), []);
    let found = scan(text, false, &Wrappers::default());
    let labels = found.wrappers.iter().filter(|wrapper| wrapper.kind == Kind::Label);
    assert!(labels.count() == 1 && !found.open_labels);
    assert!(scan("\\newcommand{\\a}[2]{\\label{#1#2}}", false, &Wrappers::default()).open_labels);
    // A command that is defined is not used.
    let text = "\\NewDocumentCommand\\autoref{s}{x}\\renewcommand\\label[1]{y}\\def\\cite{z}\\ref{a}";
    assert_eq!(names(text, Kind::Ref), ["a"]);
    assert_eq!((names(text, Kind::Label), names(text, Kind::Cite)), (vec![], vec![]));
}

#[test]
fn one_mistake_gives_one_report() {
    assert_eq!(faults("\\begin{a}\\begin{b}\\end{a}"), [(Fault::OpenEnvironment, "b")]);
    assert_eq!(faults("\\begin{a}{\\end{a}\\begin{c}\\end{c}"), [(Fault::OpenBrace, "{")]);
    assert_eq!(faults("\\begin{a}\\end{b}"), [(Fault::WrongEnd, "b")]);
    assert_eq!(faults("a}b"), [(Fault::ExtraBrace, "}")]);
    assert_eq!(faults("\\{ \\} {\\}}"), []);
    assert_eq!(faults("\\begin{document}\\end{document} } \\begin{x}"), []);
    assert_eq!(faults("\\pretitle{\\begin{a}}\\posttitle{\\end{a}}"), []);
    assert_eq!(faults("\\pretitle{\\begin{a}}\\posttitle{}"), [(Fault::OpenEnvironment, "a")]);
    assert_eq!(faults("x{\\begin{a}}\\end{a}"), [(Fault::ExtraBrace, "}")]);
    assert_eq!(faults("\\verb|a| \\verb+b\n+"), [(Fault::OpenVerb, "+")]);
    assert_eq!(faults("\\let\\v\\verb\n\\cs{verb} {\\verb} \\string\\verb+ \\newcommand{\\w}{\\verb+}"), []);
}

#[test]
fn a_condition_hides_problems_only_if_its_branches_nest_differently() {
    assert_eq!(faults("\\ifx\\a\\b x\\else{y}\\fi\\begin{a}"), [(Fault::OpenEnvironment, "a")]);
    assert_eq!(faults("\\ifdraft\\begin{a}\\else\\begin{b}\\fi\\end{a}"), []);
    assert_eq!(
        faults("\\newif\\ifdraft\\let\\ifa\\iftrue\\ifa\\fi\\ifthenelse{a}{b}{c}\\begin{a}"),
        [(Fault::OpenEnvironment, "a")]
    );
    assert_eq!(faults("\\newcommand{\\a}{\\ifb\\begin{x}\\fi}\\begin{a}"), [(Fault::OpenEnvironment, "a")]);
}

#[test]
fn a_macro_can_stand_for_one_half_of_an_environment() {
    let found = |definitions: &str, text: &str| {
        let main = format!("\\documentclass{{article}}{definitions}\\begin{{document}}\n{text}\n\\end{{document}}");
        let project = project(&[("/p/main.tex", &main)]);
        messages(&project)
    };
    let none = [""; 0];
    let short = "\\newcommand{\\be}{\\begin{equation}}\\newcommand{\\ee}{\\end{equation}}";
    for text in ["\\be a\\ee", "\\begin{equation}a\\ee", "\\be a\\end{equation}"] {
        assert_eq!(found(short, text), none, "{text}");
    }
    let proof = "\\newcommand{\\prf}[1]{\\begin{quote}[Proof of #1]}\\def\\next{\\end{quote}\\begin{quote}}";
    assert_eq!(found(proof, "\\prf{A}a\\next b\\end{quote}"), none);
    // What the macros do not explain is still a mistake.
    assert_eq!(found(short, "\\be a\\ee\\end{equation}").len(), 1);
    assert_eq!(found(short, "\\be\\begin{array}{c}a\\ee").len(), 1);
    assert_eq!(found(proof, "\\prf{A}a\\end{quote}\\begin{quote}").len(), 1);
    // In another file, the name can have another meaning.
    let other = "\\newcommand{\\ee}{e}\\begin{document}\\begin{equation}\\ee\\end{equation}\\end{document}";
    let files = [("/p/a.tex", short), ("/p/b.tex", other)];
    assert_eq!(messages(&project(&files)), none);
}

#[test]
fn a_new_length_does_not_take_the_next_command() {
    for start in ["\\newlength{\\a}", "\\newlength\\a", "\\newsavebox\\a", "\\newcount\\a"] {
        assert_eq!(faults(&format!("{start}\n\\begin{{b}}\\end{{b}}")), [], "{start}");
    }
}

fn fields<'a>(text: &'a str, entry: &texls::scan::Fact) -> Vec<(&'a str, &'a str)> {
    let mut found = Vec::new();
    texls::bib::fields(text, entry, |name, value| {
        found.push((name, value));
        true
    });
    found
}

#[test]
fn bibliography_entries_survive_broken_neighbours() {
    let text =
        "@article{a, title={A {B} @ c}, year=2000}\n@string{x={y}}\n@book{b, title={open\n@misc{c, note=\"x, y\"}";
    let found = texls::bib::scan(text);
    let keys: Vec<_> = found.facts.iter().map(|fact| &text[fact.start as usize..fact.end as usize]).collect();
    assert_eq!(keys, ["a", "b", "c"]);
    assert_eq!(found.problems.len(), 1);
    assert_eq!(fields(text, &found.facts[0]), [("title", "A {B} @ c"), ("year", "2000")]);
    assert_eq!(fields(text, &found.facts[2]), [("note", "x, y")]);
}

#[test]
fn positions_round_trip_in_both_encodings() {
    let text = "aé\r\n𝒳b\rc\n";
    let lines = line_starts(text.as_bytes());
    assert_eq!(lines, [0, 5, 11, 13]);
    assert_eq!(position(text, &lines, 9, Encoding::Utf16), (1, 2));
    assert_eq!(position(text, &lines, 9, Encoding::Utf8), (1, 4));
    for encoding in [Encoding::Utf8, Encoding::Utf16] {
        for (at, character) in text.char_indices().filter(|(_, character)| !matches!(character, '\r' | '\n')) {
            let (line, column) = position(text, &lines, at, encoding);
            assert_eq!(offset(text, &lines, line, column, encoding), at, "{character}");
        }
    }
    assert_eq!(offset(text, &lines, 0, 99, Encoding::Utf16), 3);
}

#[test]
fn remembering_the_last_line_does_not_change_positions() {
    let text = "a\n\né𝒳 b\r\n".repeat(40) + "end";
    let lines = line_starts(text.as_bytes());
    let ends: Vec<u32> = text.char_indices().map(|(at, _)| at as u32).collect();
    let near = std::cell::Cell::new(0);
    let mut seed = 7u64;
    for round in 0..4000 {
        seed = seed.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
        let first = if round % 3 == 0 { (seed >> 40) as usize } else { round / 8 } % ends.len();
        let last = (first + (seed >> 33) as usize % 30).min(ends.len() - 1);
        let range = (ends[first], ends[last]);
        for encoding in [Encoding::Utf8, Encoding::Utf16] {
            let found = texls::text::range(&text, &lines, range, encoding, &near);
            let at = |offset: u32| position(&text, &lines, offset as usize, encoding);
            assert_eq!(found, (at(range.0), at(range.1)), "{range:?}");
        }
    }
}

#[test]
fn documents_are_judged_apart_and_only_when_complete() {
    let class = "\\documentclass{article}";
    let one = project(&[
        ("/p/a/main.tex", &format!("{class}\\input{{part}}\\ref{{x}}\\ref{{y}}")),
        ("/p/a/part.tex", "\\label{x}"),
        ("/p/b/main.tex", &format!("{class}\\label{{x}}\\label{{y}}\\ref{{x}}")),
        ("/p/notes.tex", "\\ref{nowhere}"),
    ]);
    assert_eq!(messages(&one), ["main.tex:47 there is no label `y`"]);
    let gap = project(&[("/p/main.tex", &format!("{class}\\input{{gone}}\\ref{{x}}"))]);
    assert_eq!(messages(&gap), ["main.tex:30 there is no file `gone`"]);
    let twice = project(&[("/p/main.tex", &format!("{class}\\label{{x}}\\label{{x}}"))]);
    assert_eq!(
        messages(&twice),
        ["main.tex:39 two labels have the name `x`; give one of them another name; references lead to the last one"]
    );
}

#[test]
fn a_comment_in_a_list_of_names_is_none_of_them() {
    let text = "\\cite{a,b%, c\n  ,d%\n}\\label{e%\n}";
    assert_eq!((names(text, Kind::Cite), names(text, Kind::Label)), (vec!["a", "b", "d"], vec!["e"]));
}

#[test]
fn a_paper_without_its_bibliography_has_the_one_that_was_made() {
    let main = "\\documentclass{article}\\begin{document}\\cite{a}\\cite{b}\\ref{c}\\bibliography{gone}\\end{document}";
    let mut project = project(&[("/p/main.tex", main)]);
    // Without a bibliography, nobody knows about citations.
    let label = "main.tex:60 there is no label `c`";
    let gone = "main.tex:76 there is no bibliography `gone`";
    assert_eq!(messages(&project), [label, gone]);
    let path = Path::new("/p/main.bbl");
    let text = "\\begin{thebibliography}{1}\\bibitem[A(1)]{a}\\end{thebibliography}";
    let scan = scan_file(text, project.kind(path).unwrap(), project.wrappers());
    project.set(path, text.to_owned(), scan, None);
    project.join();
    assert_eq!(messages(&project), ["main.tex:53 the bibliography has no entry `b`", label, gone]);
}

#[test]
fn a_rename_reaches_every_use_and_refuses_collisions() {
    let made = project(&[
        ("/p/main.tex", "\\documentclass{article}\\newcommand{\\n}[1]{#1}\\input{a}\\label{x}\\label{y}"),
        ("/p/a.tex", "\\n{1}\\nn \\cref{y,x} % \\ref{x}"),
    ]);
    let label = made.name_of("x");
    assert_eq!(made.rename(&label[0], "z").unwrap().len(), 2);
    assert!(made.rename(&label[0], "y").is_err());
    assert!(made.rename(&label[0], "a b}").is_err());
    let word = made.name_of("\\n");
    assert_eq!(made.references(&word[0]).len(), 2, "`\\nn` is another macro");
    // A bibliography can use it as well, and nobody can rename what LaTeX uses.
    let text = "\\documentclass{article}\\newcommand{\\jrnl}{J}\\renewcommand{\\arraystretch}{2}\\bibliography{b}";
    let made = project(&[("/p/main.tex", text), ("/p/b.bib", "@article{a, journal = {\\jrnl}, note = {\\jrnls}}")]);
    assert_eq!(made.rename(&made.name_of("\\jrnl")[0], "\\new").unwrap().len(), 2);
    assert!(made.rename(&made.name_of("\\arraystretch")[0], "\\new").is_err());
}

#[test]
fn files_shared_by_documents_do_not_join_them() {
    let begin = "\\input{shared}\\begin{document}";
    let made = project(&[
        ("/p/shared.tex", "\\documentclass{article}\\newcommand{\\n}{}\\ref{x}\\ref{only-a}\\ref{none}"),
        ("/p/a.tex", &format!("{begin}\\label{{x}}\\label{{only-a}}\\n\\ref{{only-b}}\\end{{document}}")),
        ("/p/b.tex", &format!("{begin}\\label{{x}}\\label{{only-b}}\\n\\end{{document}}")),
    ]);
    assert_eq!(
        messages(&made),
        ["shared.tex:64 there is no label `none`", "a.tex:60 there is no label `only-b`; did you mean `only-a`?"]
    );
    let label = made.name_of("x");
    assert_eq!(label.len(), 1, "the shared use sees both");
    assert_eq!(made.references(&label[0]).len(), 3);
    let own = made.name_at(1, 37).unwrap();
    assert_eq!(made.references(&own).len(), 2, "the other document has its own label");
    assert_eq!(made.rename(&own, "z").unwrap().len(), 3, "the shared use ties both together");
    assert_eq!(made.references(&made.name_of("\\n")[0]).len(), 3);
}

#[test]
fn a_part_with_its_own_document_still_belongs_to_the_whole() {
    let made = project(&[
        ("/p/main.tex", "\\documentclass{book}\\begin{document}\\subfile{one}\\subfile{two}\\end{document}"),
        ("/p/one.tex", "\\documentclass[main]{subfiles}\\begin{document}\\label{a}\\ref{b}\\end{document}"),
        ("/p/two.tex", "\\documentclass[main.tex]{subfiles}\\begin{document}\\label{b}\\ref{a}\\ref{c}\\end{document}"),
        ("/p/pic.tex", "\\documentclass{standalone}\\begin{document}\\ref{a}\\end{document}"),
    ]);
    assert_eq!(messages(&made), ["two.tex:71 there is no label `c`", "pic.tex:47 there is no label `a`"]);
}

#[test]
fn names_of_other_documents_are_found_behind_their_prefix() {
    let class = "\\documentclass{article}\\begin{document}";
    let mut made = project(&[
        (
            "/p/a.tex",
            &format!(
                "\\usepackage{{xr}}\\externaldocument[b-]{{b}}\\externaldocument[c:]{{gone}}{class}\\ref{{b-x}}\\ref{{b-y}}\\ref{{c:x}}\\ref{{x}}\\end{{document}}"
            ),
        ),
        ("/p/b.tex", &format!("{class}\\label{{x}}\\ref{{x}}\\end{{document}}")),
    ]);
    assert_eq!(messages(&made), ["a.tex:119 there is no label `b-y`", "a.tex:137 there is no label `x`"]);
    let uses = made.name_of("b-x");
    assert_eq!(made.definition(&uses[0])[0].file, 1);
    let sites = made.references(&uses[0]);
    assert_eq!(sites, made.references(&made.name_at(1, 46).unwrap()));
    let text = |site: &texls::query::Site| {
        made.file(site.file).unwrap().text[site.start as usize..site.end as usize].to_owned()
    };
    assert_eq!(sites.iter().map(text).collect::<Vec<_>>(), ["x", "x", "x"], "a rename keeps the prefix");
    made.take_dirty();
    put(&mut made, "/p/b.tex", &format!("{class}\\label{{y}}\\end{{document}}"));
    assert!(made.take_dirty().contains(&0));
    assert_eq!(messages(&made)[0], "a.tex:110 there is no label `b-x`");
}

#[test]
fn macros_that_wrap_names_are_learned_from_their_definition() {
    let made = project(&[
        (
            "/p/main.tex",
            "\\documentclass{book}\\input{macros}\\sect{One}{one}\\secref{one}\\ref{sec:one}\\both{x, y}\\label{y}\\secref{oen}\\newsec{two}",
        ),
        (
            "/p/macros.tex",
            "\\usepackage{cleveref}\\newcommand{\\sect}[2]{\\section{#1}\\label{sec:#2}}\\newcommand*\\secref[2][Section]{#1~\\ref{sec:#2}}\\NewDocumentCommand{\\both}{s m}{\\cref{#2}}\\newcommand{\\newsec}[1]{\\sect{New}{new-#1}}",
        ),
    ]);
    assert_eq!(
        messages(&made),
        ["main.tex:80 there is no label `x`", "main.tex:102 there is no label `sec:oen`; did you mean `sec:one`?"]
    );
    let label = made.name_of("sec:one");
    let text = |edits: Vec<(texls::query::Site, String)>| edits.into_iter().map(|(_, new)| new).collect::<Vec<_>>();
    assert_eq!(text(made.rename(&label[0], "sec:first").unwrap()), ["first", "first", "sec:first"]);
    assert!(made.rename(&label[0], "first").is_err(), "the wrapper always adds `sec:`");
    assert!(!made.definition(&made.name_of("sec:new-two")[0]).is_empty());
    assert_eq!(made.outline(0)[0].name, "One");
    let text = &made.file(0).unwrap().text;
    let found = made.complete(0, text.find("\\secref{").unwrap() + 8, 9).items;
    assert_eq!(found.iter().map(|item| &*item.label).collect::<Vec<_>>(), ["one", "new-two"]);
}

#[test]
fn kept_descriptions_follow_the_files() {
    let main = "\\documentclass{a}\\newcommand{\\sec}[2]{\\section{#1}\\label{#2}}\\begin{document}\\section{Old}\\label{x}\\ref{}\\cite{}\\bibliography{r}\\end{document}";
    let mut made =
        project(&[("/p/m.tex", main), ("/p/r.bib", "@book{k, author = {Ann}, title = \"{T}wo, words\", year = 1999}")]);
    let shown = |made: &Project| {
        let text = &made.file(0).unwrap().text;
        ["\\ref{", "\\cite{"].map(|command| {
            let at = text.find(command).unwrap() + command.len();
            let found = made.complete(0, at, 9).items;
            let mut out = String::new();
            found.iter().for_each(|item| made.describe_completion(item, &mut out));
            out
        })
    };
    for _ in 0..2 {
        assert_eq!(shown(&made), ["section: Old", "Ann · Two, words · 1999"]);
    }
    put(&mut made, "/p/r.bib", "@book{k, year = {2001}, editor = {Bob}}");
    put(&mut made, "/p/m.tex", &main.replace("Old", "New"));
    made.join();
    assert_eq!(shown(&made), ["section: New", "Bob · 2001"]);
}

/// The claim that carries the design: an index kept through edits equals one
/// built from the final text, and every changed diagnostic was announced.
#[test]
fn edits_leave_the_same_state_as_a_fresh_start() {
    const PIECES: &[&str] = &[
        "\\label{a}",
        "\\label{b}",
        "\\label{a}\\label{a}",
        "\\ref{a}",
        "\\cref{a,b}",
        "\\cite{k}",
        "\\bibitem{k}",
        "\\documentclass{article}",
        "\\input{one}",
        "\\input{two}",
        "\\input{gone}",
        "\\bibliography{refs}",
        "{",
        "}",
        "\\begin{x}",
        "\\end{x}",
        "%",
        "\n",
        "text é ",
        "\\newcommand{\\m}{",
        "\\label{#1}",
        "\\newcommand{\\w}[1]{\\label{p-#1}}",
        "\\newcommand{\\v}[2][]{\\w{#2}}",
        "\\w{a}",
        "\\v{b}",
        "\\externaldocument{one}",
        "\\externaldocument[p-]{two}",
        "\\externaldocument[q]{o}",
        "\\ref{p-a}",
        "\\begin{document}",
        "\\input{main}",
        "\\documentclass[main]{subfiles}",
        "\\begin{verbatim}",
        "\\end{verbatim}",
        "@article{k, title={T}}",
        "\\end{document}",
    ];
    let mut seed = 0x1234_5678_9ABC_DEF1u64;
    let mut pick = |limit: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % limit as u64) as usize
    };
    let paths = ["/p/main.tex", "/p/one.tex", "/p/sub/two.tex", "/p/two.tex", "/p/refs.bib"];
    for _ in 0..300 {
        let mut live = Project::new(vec![PathBuf::from("/p")]);
        live.install(None);
        let mut texts: BTreeMap<&str, String> = BTreeMap::new();
        let mut shown = BTreeMap::new();
        for _ in 0..25 {
            let path = paths[pick(paths.len())];
            if pick(12) == 0 {
                texts.remove(path);
                live.remove(Path::new(path));
            } else {
                let text = texts.entry(path).or_default();
                let cut = (0..=text.len())
                    .filter(|&at| text.is_char_boundary(at))
                    .nth(pick(text.chars().count() + 1))
                    .unwrap();
                match pick(3) {
                    0 => text.truncate(cut),
                    _ => text.insert_str(cut, PIECES[pick(PIECES.len())]),
                }
                put(&mut live, path, text);
            }
            for id in live.take_dirty() {
                shown.remove(&id);
                if live.file(id).is_some() {
                    shown.insert(id, live.diagnostics(id));
                }
            }
        }
        let mut fresh = Project::new(vec![PathBuf::from("/p")]);
        fresh.install(None);
        for (path, text) in &texts {
            put(&mut fresh, path, text);
        }
        fresh.join();
        let strip = |project: &Project, id| {
            let mut found: Vec<_> = project
                .diagnostics(id)
                .into_iter()
                .map(|item| (item.start, item.end, item.code, item.message))
                .collect();
            found.sort();
            found
        };
        for path in texts.keys() {
            let (a, b) = (live.id(Path::new(path)).unwrap(), fresh.id(Path::new(path)).unwrap());
            assert_eq!(shown[&a], live.diagnostics(a), "{path} changed without notice: {texts:#?}");
            let code = |found: &Vec<(u32, u32, &'static str, String)>| {
                found
                    .iter()
                    .filter(|item| item.2 != "duplicate-label" && item.2 != "duplicate-entry")
                    .cloned()
                    .collect::<Vec<_>>()
            };
            assert_eq!(code(&strip(&live, a)), code(&strip(&fresh, b)), "{path}: {texts:#?}");
        }
    }
}

/// Any input must end in finite time with ranges inside the text.
#[test]
fn arbitrary_input_is_safe() {
    let alphabet: Vec<char> = "\\\\{{}}[]%%$ \n\rabel*@=,|é#$&_~<".chars().collect();
    let words = [
        "\\label",
        "\\begin{",
        "\\end{",
        "verbatim}",
        "\\verb",
        "\\iffalse",
        "\\fi",
        "\\def\\x",
        "\\cite[",
        "\\newcommand",
        "@a{",
        "\\input",
        "\\url{",
        "\\lstinline",
        "\\end{document}",
        "\\ExplSyntaxOn",
        "\\ExplSyntaxOff",
        "\\[",
        "\\)",
        "\\frac",
        "\\begin{align}",
        "\n% ",
        "\n%    \\begin{macrocode}\n",
        "\n%    \\end{macrocode}\n",
        "\n%<*driver>",
        "^^A",
    ];
    let check = |round: usize| {
        let mut seed = 99 + round as u64 * 0x9E37_79B9;
        let mut text = String::new();
        for _ in 0..round % 40 {
            seed = seed.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
            let pick = (seed >> 33) as usize;
            if pick.is_multiple_of(3) {
                text.push_str(words[pick / 3 % words.len()])
            } else {
                text.push(alphabet[pick / 3 % alphabet.len()])
            }
        }
        for found in [
            scan(&text, false, &Wrappers::default()),
            scan(&text, true, &Wrappers::default()),
            texls::bib::scan(&text),
            texls::dtx::scan_halves(&text, &Wrappers::default()),
        ] {
            for fact in &found.facts {
                assert!(
                    text.get(fact.start as usize..fact.end as usize).is_some()
                        && fact.from <= fact.start
                        && fact.end <= fact.to,
                    "{text:?} {fact:?}"
                );
            }
            assert!(
                found.problems.iter().all(|problem| text.get(problem.start as usize..problem.end as usize).is_some()),
                "{text:?}"
            );
            let tokens =
                texls::tokens::tokens(&text, &found, round.is_multiple_of(2), &Default::default(), &Default::default());
            let mut at = 0;
            for (index, token) in tokens.all.iter().enumerate() {
                assert!(token.start == at && token.end > at, "{text:?} {token:?}");
                assert!(text.is_char_boundary(token.end as usize), "{text:?} {token:?}");
                if token.mate != texls::tokens::NONE {
                    let mate = tokens.all[token.mate as usize];
                    assert_eq!(mate.mate as usize, index, "{text:?} {token:?}");
                }
                at = token.end;
            }
            assert_eq!(at as usize, text.len(), "{text:?}");
        }
        let made = project(&[("/p/a.tex", &text), ("/p/b.bib", &text)]);
        for at in (0..=text.len()).filter(|at| (at + round).is_multiple_of(8)) {
            made.complete(0, at, 5);
            if let Some(name) = made.name_at(0, at) {
                made.references(&name);
            }
            made.hover(0, at);
            made.targets(0, at);
            made.signature(0, at);
            made.twins(0, at);
            for pair in made.around(0, at).windows(2) {
                assert!(pair[1].0 <= pair[0].0 && pair[0].1 <= pair[1].1, "{text:?} {pair:?}");
            }
        }
        made.complete(1, text.len() / 2, 5);
        made.outline(0);
        for id in [0, 1] {
            made.folds(id);
            for pair in made.paint(id).windows(2) {
                assert!(pair[0].end <= pair[1].start, "{text:?} {pair:?}");
            }
            formats_well(&format!("{text}\n"), ["/p/a.tex", "/p/a.bib"][id as usize]);
        }
        formats_well(&format!("% {}\n", text.replace('\n', "\n% ")), "/p/a.dtx");
    };
    each_round("4000", check);
}

/// Formatting changes nothing but blanks, and nothing the second time.
fn formats_well(text: &str, path: &str) {
    // Reading what LaTeX defines takes longer than formatting a short text, so
    // all of them are edits of one project.
    let mut made = project(&[(path, text)]);
    let mut once = |text: &str, wrap: Wrap| {
        put(&mut made, path, text);
        made.join();
        made.defaults.wrap = Some(wrap);
        made.defaults.line_width = Some(30);
        let edits = made.format(0, None, &Part::All).ok()?;
        for pair in edits.windows(2) {
            assert!(pair[0].1 <= pair[1].0, "{text:?} {pair:?}");
        }
        Some(texls::text::apply(text, &edits))
    };
    let solid = |text: &str| {
        // In a `.dtx` file, a new line comes with a margin.
        let text = if path.ends_with(".dtx") { text.replace("\n%", "\n") } else { text.to_owned() };
        text.replace([' ', '\t', '\r', '\n'], "").to_lowercase()
    };
    for wrap in [Wrap::Preserve, Wrap::Reflow, Wrap::Stable, Wrap::Sentence, Wrap::Semantic] {
        let Some(new) = once(text, wrap) else { return };
        assert_eq!(solid(text), solid(&new), "{text:?}");
        let again = once(&new, wrap);
        assert_eq!(again.as_ref(), Some(&new), "{wrap:?} {text:?}");
    }
}

fn view(text: &str) -> Vec<(texls::tokens::Mark, String, u8)> {
    let found = scan(text, false, &Wrappers::default());
    let tokens = texls::tokens::tokens(text, &found, false, &Default::default(), &Default::default());
    (0..tokens.all.len())
        .map(|index| {
            let token = tokens.all[index];
            (token.mark, tokens.str(index).to_owned(), token.flags)
        })
        .collect()
}

#[test]
fn tokens_know_what_surrounds_them() {
    use texls::tokens::{CODE, MATH, NAME, PROSE};
    let flags = |text: &str, wanted: &str| {
        let found = view(text);
        let token = found.iter().find(|(_, text, _)| text == wanted);
        token.unwrap_or_else(|| panic!("{wanted} in {found:?}")).2
    };
    assert_eq!(flags("word", "word"), PROSE);
    assert_eq!(flags("$a$ b", "a"), MATH);
    assert_eq!(flags("$a$ b", "b"), PROSE);
    assert_eq!(flags("\\begin{align} a \\end{align}", "a"), MATH);
    assert_eq!(flags("$x \\text{ if $y$ } z$", "if"), PROSE);
    assert_eq!(flags("$x \\text{ if $y$ } z$", "y"), MATH);
    assert_eq!(flags("$x \\text{ if $y$ } z$", "z"), MATH);
    assert_eq!(flags("\\ref{key} b", "key"), NAME);
    assert_eq!(flags("\\ref{key} b", "b"), PROSE);
    assert_eq!(flags("\\includegraphics[width=1cm]{a}", "width=1cm"), NAME);
    assert_eq!(flags("\\section*[a]{b}", "b"), PROSE);
    assert_eq!(flags("\\mystery{b} c", "b"), NAME);
    assert_eq!(flags("$\\mystery{b}$", "b"), MATH);
    assert_eq!(flags("\\newcommand{\\a}[1]{b} c", "b") & CODE, CODE);
    assert_eq!(flags("\\newcommand{\\a}[1]{b} c", "c"), PROSE);
    assert_eq!(flags("\\begin{tikzpicture}a\\end{tikzpicture}b", "a"), CODE);
    assert_eq!(flags("\\begin{tikzpicture}a\\end{tikzpicture}b", "b"), PROSE);
    let class = "\\documentclass{article} a \\title{b} \\begin{document} c \\end{document} d";
    assert_eq!(flags(class, "a"), 0);
    assert_eq!(flags(class, "b"), PROSE);
    assert_eq!(flags(class, "c"), PROSE);
    let inert = "\\verb|$ {| \\verb +$+ \\begin{verbatim} $ \\end{verbatim} \\url{a%b} c";
    assert_eq!(flags(inert, "c"), PROSE);
    assert_eq!(flags(inert, "a%b"), NAME);
}

#[test]
fn a_package_that_is_installed_later_is_noticed() {
    use texls::installed::{Installed, Search};
    let folder = std::env::temp_dir().join(format!("tex-ls-tree-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("tex/latex")).unwrap();
    std::fs::write(folder.join("tex/latex/article.cls"), "").unwrap();
    std::fs::write(folder.join("tex/latex/one.sty"), "\\newcommand{\\one}{}").unwrap();
    let search = Search { roots: vec![folder.clone()], ask: false, only: true, ..Search::default() };
    let mut project = project(&[("/p/a.tex", "\\documentclass{article}\\usepackage{one,two}\\two\n")]);
    let learn = |project: &mut Project| {
        project.install(Installed::find(&search));
        project.join();
        texls::disk::Disk::learn(project);
    };
    learn(&mut project);
    let wrong = "a.tex:39 there is no package `two`";
    assert!(messages(&project).iter().any(|message| message.starts_with(wrong)), "{:?}", messages(&project));
    assert!(!project.installed().unwrap().is_old());
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(folder.join("tex/latex/two.sty"), "\\newcommand{\\two}{}").unwrap();
    assert!(project.installed().unwrap().is_old());
    learn(&mut project);
    assert_eq!(messages(&project), [""; 0]);
    let id = project.id(Path::new("/p/a.tex")).unwrap();
    assert!(project.reaches(id).any(|reach| reach.find("two", false).is_some()));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_package_says_what_it_is_and_whether_it_is_here() {
    use texls::installed::{Installed, Search};
    let folder = std::env::temp_dir().join(format!("tex-ls-about-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
    write("article.cls", "\\ProvidesClass{article}\n    [2025/01/22 v1.4n\n Standard class]\n");
    write("array.sty", "% \\x\n\\ProvidesPackage{array}\n  [2025/09/25 v2.6n Tables (FMi)]\n");
    write("fontspec.sty", "\\ProvidesExplPackage{fontspec}%\n  {2025/09/29}{2.9g}{Fonts for LuaLaTeX}\n");
    write("graphicx.sty", "\\ProvidesPackage{graphicx}[\\filedate\\space(Some One)]\n");
    let text = "\\documentclass{article}\n\\usepackage{array,fontspec,graphicx,booktabs,own-thing}\n";
    let mut project = project(&[("/p/a.tex", text)]);
    let search = Search { roots: vec![folder.clone()], ask: false, only: true, ..Search::default() };
    project.install(Installed::find(&search));
    project.join();
    let about = |name: &str| project.hover(0, text.find(name).unwrap()).map(|(about, ..)| about);
    for (name, words) in [("article", "Standard class\n"), ("array", "Tables\n"), ("fontspec", "Fonts for LuaLaTeX\n")]
    {
        let about = about(name).unwrap();
        assert!(about.starts_with(words) && about.contains(&format!("texdoc.org/pkg/{name}")), "{about}");
    }
    assert!(about("graphicx").unwrap().starts_with('`'));
    assert!(about("booktabs").unwrap().contains("not installed here"));
    assert_eq!(about("own-thing"), None);
    let found = messages(&project);
    assert!(found.iter().any(|message| message.contains("`booktabs` is not installed here")), "{found:?}");
    assert!(found.iter().any(|message| message.contains("there is no package `own-thing`")), "{found:?}");
    let names = |typed: &str| {
        let at = text.find(typed).unwrap() + typed.len();
        project.complete(0, at, 5).items.iter().map(|item| item.label.to_string()).collect::<Vec<_>>()
    };
    assert_eq!(names("arra")[0], "array");
    assert_eq!(names("bookt")[0], "booktabs");
    std::fs::remove_dir_all(folder).unwrap();
}

/// The documentation is behind `%` and the code is not, and neither is judged
/// by what the other one leaves open.
#[test]
fn a_dtx_file_is_text_and_code() {
    let text = "% \\iffalse\n%<*driver>\n\\documentclass{ltxdoc}\n%</driver>\n% \\fi\n% \\section{Use}\\label{use}\n\
        % Type |\\foo{| for 50% ^^A not \\ref{this}\n%    \\begin{macrocode}\n%<*package>\n\\newcommand\\foo[1]{%\n\\label{#1}\n\
        %    \\end{macrocode}\n% See~\\ref{use} and~\\ref{gone}.\n%    \\begin{macrocode}\n}\n%   \\end{macrocode}\n %</package>\n\\foo{made}\n";
    let mut project = project(&[
        ("/p/a.dtx", text),
        ("/p/main.tex", "\\documentclass{x}\\begin{document}\\ref{made}\\end{document}"),
    ]);
    let id = project.id(Path::new("/p/a.dtx")).unwrap();
    assert_eq!(project.outline(id).iter().map(|symbol| symbol.name.as_ref()).collect::<Vec<_>>(), ["Use"]);
    assert_eq!(project.definition(&project.name_of("\\foo")[0]).len(), 1);
    assert_eq!(project.references(&project.name_of("use")[0]).len(), 2);
    let found: Vec<&str> = project.diagnostics(id).iter().map(|found| found.code).collect();
    assert_eq!(found, ["invalid-macrocode-frame", "indented-docstrip-guard"]);
    let edits = project.format(id, None, &Part::All).unwrap();
    assert!(edits.is_empty(), "{edits:?}");
    let old = "% \\begin{itemize}\n% \\item a%\n%\n%\n% \\item b\n% \\end{itemize}\n%    \\begin{macrocode}\n \\x  {\n%    \\end{macrocode}\n";
    let new = "% \\begin{itemize}\n%   \\item a%\n%\n%   \\item b\n% \\end{itemize}\n%    \\begin{macrocode}\n \\x  {\n%    \\end{macrocode}\n";
    let other = self::project(&[("/p/b.dtx", old)]);
    assert_eq!(texls::text::apply(old, &other.format(0, None, &Part::All).unwrap()), new);
    // The `%` in front of the text is no comment.
    let at = |project: &mut Project, line: &str| {
        put(project, "/p/a.dtx", line);
        project.join();
        project.complete(id, line.trim_end().len(), 5).items.len()
    };
    assert_ne!(at(&mut project, "% \\sect\n"), 0);
    assert_eq!(at(&mut project, "% ^^A \\sect\n"), 0);
    let halves = texls::dtx::halves(text);
    assert!([halves.text, halves.code, halves.whole].iter().all(|half| half.len() == text.len()));
}

#[test]
fn packages_are_known_without_tex() {
    let text = "\\documentclass{beamer}\\usepackage[sq]{natbib}\\usepackage{newer}\\citep{}\\citeauthro \\hskip\\frobnicate\\begin{colum}";
    let made =
        project(&[("/p/a.tex", text), ("/p/b.tex", &text.replace("\\usepackage{newer}", "\\usepackage{natbbi}"))]);
    assert_eq!(messages(&made).iter().filter(|text| text.contains("natbib")).count(), 1, "{:?}", messages(&made));
    let offered = |place: &str| {
        let at = text.find(place).unwrap() + place.len();
        made.complete(0, at, 500).items.into_iter().map(|item| item.label.to_string()).collect::<Vec<_>>()
    };
    assert!(offered("\\citeau").contains(&"citeauthor".to_owned()));
    assert!(offered("\\frobni").is_empty() && offered("\\begin{colum").contains(&"columns".to_owned()));
    assert!(offered("[s").contains(&"square".to_owned()) && offered("{natb").contains(&"natbib".to_owned()));
    let made = project(&[("/p/a.tex", &text.replace("\\usepackage{newer}", ""))]);
    let found = messages(&made);
    assert!(found.iter().any(|text| text.contains("did you mean `\\citeauthor`?")), "{found:?}");
    assert!(found.iter().any(|text| text.contains("`\\frobnicate` is not defined")), "{found:?}");
    assert!(!found.iter().any(|text| text.contains("hskip")), "{found:?}");
    let made = project(&[("/p/a.tex", "\\documentclass{article}\n\\begin{document}$\\mathbbb{R}$\\end{document}")]);
    let found = made.diagnostics(0);
    assert_eq!(found[0].help, "did you mean `\\mathbb`? It needs the package `amssymb`");
    let edits = made.edits(0, found[0].fix.as_ref().unwrap());
    let new: Vec<_> = edits.iter().map(|(_, _, _, new)| new.as_str()).collect();
    assert_eq!(new, ["\n\\usepackage{amssymb}", "\\mathbb"]);
}

/// What the name at `|` of the first file is defined as, and its uses.
fn meets(files: &[(&str, &str)]) -> (Vec<String>, usize) {
    let at = files[0].1.find('|').unwrap();
    let text = files[0].1.replacen('|', "", 1);
    let mut all = vec![(files[0].0, text.as_str())];
    all.extend(&files[1..]);
    let made = project(&all);
    let name = made.name_at(0, at).expect("a name");
    let lines = made.definition(&name).into_iter().map(|site| {
        let file = made.file(site.file).unwrap();
        file.text[site.start as usize..].to_owned()
    });
    (lines.collect(), made.references(&name).len())
}

#[test]
fn definitions_are_found_however_they_are_made() {
    let cases: &[(&str, &str, usize)] = &[
        // Names that TeX puts together.
        ("\\expandafter\\def\\csname one\\endcsname{}\\o|ne", "one\\endcsname", 2),
        ("\\newif\\ifgood\\goo|dtrue", "good\\goodt", 2),
        ("\\newcounter{part}\\thep|art", "part}\\thepar", 2),
        ("\\SetKwFunction{Find}{find}\\Fi|nd{x}", "Find}{find}\\", 2),
        ("\\SetKwIF{If}{Else}{End}{a}{b}{c}{d}{e}\\El|se{}", "Else}{End}{a", 2),
        ("\\DeclareMathOperator{\\rank}{rank}$\\ra|nk$", "rank}{rank}$", 2),
        ("\\let\\old\\ref\\ol|d{}", "old\\ref\\old", 2),
        // The variable of a loop is another one behind it.
        ("\\foreach \\x in {1,2} {\\x|\\x}\\x", "x in {1,2} {", 3),
    ];
    for (text, start, uses) in cases {
        let (found, count) = meets(&[("/p/main.tex", text)]);
        assert!(found.first().is_some_and(|found| found.starts_with(start)), "{text}: {found:?}");
        assert_eq!(count, *uses, "{text}");
    }
    let files = [("/p/main.tex", "\\cite{o|ld}\\bibliography{r}"), ("/p/r.bib", "@book{new, ids = {older, old}}")];
    assert_eq!(meets(&files), (vec!["old}}".to_owned()], 2), "another key of an entry");
}

#[test]
fn a_package_keeps_its_inner_commands_for_who_asks() {
    use texls::library::Summary;
    let text = "\\ProvidesPackage{own}\n\\def\\own@inner#1{#1}\n\\cs_new:Npn \\own_do:n #1 {}\n\\newcommand\\open{\\own@inner x}\n";
    let folder = std::env::temp_dir().join(format!("tex-ls-inner-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("own.sty"), text).unwrap();
    let summary = Summary::read(&folder.join("own.sty")).unwrap();
    let line = |word: &str| summary.inner(word).map(|(line, _)| line);
    assert_eq!([line("own@inner"), line("own_do:n"), line("own@"), line("open@")], [Some(1), Some(2), None, None]);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn folders_of_a_window_do_not_see_the_trees_of_each_other() {
    use texls::installed::{Installed, Search};
    let folder = std::env::temp_dir().join(format!("tex-ls-trees-{}", std::process::id()));
    let folders = ["one", "two", "all"].map(|name| folder.join(name));
    for (root, names) in folders.iter().zip([&["same.sty", "first.sty"][..], &["same.sty"], &["common.sty"]]) {
        std::fs::create_dir_all(root).unwrap();
        names.iter().for_each(|name| std::fs::write(root.join(name), "").unwrap());
    }
    let owners = folders[..2].to_vec();
    let search = Search { enabled: true, roots: folders.to_vec(), ask: false, only: true, owners };
    let installed = Installed::find(&search).unwrap();
    let paths = |name: &str| folders.each_ref().map(|from| installed.path_from(&from.join("main.tex"), name));
    let [one, two, all] = folders.each_ref().map(|root| root.clone());
    assert_eq!(paths("same.sty"), [Some(one.join("same.sty")), Some(two.join("same.sty")), None]);
    assert_eq!(paths("first.sty"), [Some(one.join("first.sty")), None, None]);
    assert!(paths("common.sty").iter().all(|path| *path == Some(all.join("common.sty"))));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn code_stays_code_however_it_is_made() {
    let same = [
        "\\newminted{python}{}\\begin{pythoncode}\n  a:\n    b  = $\n\\end{pythoncode}\n",
        "\\DefineVerbatimEnvironment{out}{Verbatim}{}\\begin{out}\n  a $ {\n\\end{out}\n",
        "\\newenvironment{raw}{\\VerbatimEnvironment\\begin{Verbatim}}{\\end{Verbatim}}\\begin{raw}\n  a $ {\n\\end{raw}\n",
        "\\newtcblisting{box}{}\\begin{box}\n  a $ {\n\\end{box}\n",
        "\\newenvironment{lines}{\\obeylines}{}\\begin{lines}\na\n  b\n\\end{lines}\n",
        "\\NewDocumentCommand{\\code}{v}{\\texttt{#1}}\\code{50 % of  $ \\x}\\code|{|\n",
        "\\newmintinline{c}{}\\cinline|a  { $|\n",
    ];
    for text in same {
        let made = project(&[("/p/a.tex", text)]);
        assert_eq!(messages(&made), [""; 0], "{text}");
        let edits = made.format(0, None, &Part::All).unwrap();
        let new = texls::text::apply(text, &edits);
        let body = |text: &str| {
            text[text.find("\\begin{").or(text.find("\\code{")).or(text.find("\\cinline")).unwrap()..].to_owned()
        };
        let inner = text.find("\n").unwrap();
        assert!(new.ends_with(&text[inner..]) || body(&new) == body(text), "{new}");
    }
    let fine = [
        "\\foreach \\x in {1,...,5} {\\x}\n",
        "\\begin{grammar}\n<a> ::= `{' <b> \\alt \"$\" | `\\'' `x\n\\end{grammar}\n",
    ];
    for text in fine {
        assert_eq!(messages(&project(&[("/p/a.tex", text)])), [""; 0], "{text}");
    }
}

#[test]
fn files_are_looked_for_where_tex_looks() {
    let head = "\\documentclass{article}\\usepackage{graphicx}\\graphicspath{{img/}}\\begin{document}";
    let main = format!(
        "{head}\\input{{ch/a}}\\includegraphics{{plot}}\\includegraphics{{photo}}\\includegraphics{{gone}}\\end{{document}}"
    );
    let mut made = project(&[
        ("/p/main.tex", &main),
        ("/p/ch/a.tex", "\\input{b}\\input{ch/b}\\includegraphics{near}\\includegraphics<1->[a]{example-image}"),
        ("/p/ch/b.tex", "b"),
    ]);
    assert_eq!(messages(&made).len(), 0, "nobody knows which files there are");
    made.exists = Some(|path| {
        let there = ["/p/img/plot.pdf", "/p/img/photo.bmp", "/p/ch/near.png"];
        there.iter().any(|there| path == Path::new(there))
    });
    let found = messages(&made);
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found.iter().any(|text| text.contains("there is no file `gone`")), "{found:?}");
    for name in ["b", "near"] {
        assert!(
            found.iter().any(|text| text.contains(&format!("there is no file `{name}` in the folder of"))),
            "{found:?}"
        );
    }
}

#[test]
fn files_of_own_macros_are_looked_for_as_well() {
    let head = "\\documentclass{article}\\usepackage{graphicx}\\newcommand{\\pic}[1]{\\includegraphics{img/#1}}";
    let said = |more: &str| {
        let text = format!("{head}{more}\\begin{{document}}\\pic{{plot}}\\pic{{gone}}\\end{{document}}");
        let mut made = project(&[("/p/main.tex", &text)]);
        made.exists = Some(|path| path == Path::new("/p/img/plot.pdf"));
        messages(&made)
    };
    let found = said("");
    assert!(found.len() == 1 && found[0].contains("`img/gone`"), "{found:?}");
    // Nobody knows which definition holds.
    assert_eq!(said("\\renewcommand{\\pic}[1]{\\fbox{#1}}"), [""; 0]);
    assert_eq!(said("\\renewcommand{\\pic}[1]{\\includegraphics{old/#1}}"), [""; 0]);
}

#[test]
fn a_definition_is_the_one_people_mean() {
    let mut made = project(&[("/p/a.tex", "\\documentclass{article}\\usepackage{links}\n")]);
    made.install(None);
    let read = |name: &str, text: &str| (name.to_owned(), Some(Summary::of(Path::new(&format!("/tex/{name}")), text)));
    made.learn(vec![
        read(KERNEL, "\\def\\ref{}\n\\def\\itemize{}\n"),
        read("article.cls", "\n\\newcommand\\newblock{\\hskip 1em}\n"),
        read("links.sty", "\\let\\ref\\relax\n"),
    ]);
    made.join();
    let site = |word: &str, environment: bool| {
        let (path, line) = made.installed_site(0, word, environment)?;
        Some((path.file_name()?.to_str()?.to_owned(), line))
    };
    assert_eq!(site("ref", false), Some((KERNEL.to_owned(), 0)));
    assert_eq!(site("itemize", true), Some((KERNEL.to_owned(), 1)));
    assert_eq!(site("newblock", false), Some(("article.cls".to_owned(), 1)));
    assert_eq!(site("hskip", false), None);
}

/// A package may name a command of another one without having it.
#[test]
fn a_name_in_a_package_is_not_always_a_definition() {
    let uses =
        "\\begin{align}\\end{align}\\begin{landscape}\\end{landscape}\\toggletrue{a}\\titleformat{a}{b}{c}{d}{e}";
    let said = |package: &str| {
        let text =
            format!("\\documentclass{{article}}\\usepackage{{tensor}}\\begin{{document}}{uses}\\end{{document}}\n");
        let mut made = project(&[("/p/a.tex", &text)]);
        made.install(None);
        let read =
            |name: &str, text: &str| (name.to_owned(), Some(Summary::of(Path::new(&format!("/tex/{name}")), text)));
        made.learn(vec![
            read(KERNEL, "\\def\\ref{}\\def\\title{}\\newenvironment{document}{}{}\n"),
            read("article.cls", "\\DeclareOption{landscape}{}\n"),
            read("tensor.sty", package),
            read("etoolbox.sty", "\\newrobustcmd*{\\toggletrue}[1]{}\n"),
            read(PROGRAMMING, ""),
        ]);
        made.join();
        let found = messages(&made);
        ["align", "landscape", "toggletrue", "titleformat"].map(|name| found.iter().any(|text| text.contains(name)))
    };
    assert_eq!(said(""), [true; 4]);
    let mentions = "\\define@key{Field}{align}{}\\@ifpackageloaded{landscape}{}\n% \\toggletrue\n\\PackageInfo{a}{we align text}\n";
    assert_eq!(said(mentions), [true; 4]);
    assert_eq!(
        said("\\DeclareOption{align}{}\n\\@for\\x:=gather, align\\do{\\@namedef{landscape}{}}\n"),
        [false, false, true, true]
    );
    let early = "\\ifx\\a\\b\n\\endinput\\fi\n\\RequirePackage{etoolbox}\n\\let\\titleformat\\relax\n";
    assert_eq!(said(early), [true, true, false, false]);
}

#[test]
fn what_goes_on_to_the_end_is_the_only_mistake() {
    let faults = |text: &str| faults(text).into_iter().map(|(fault, _)| fault).collect::<Vec<_>>();
    let document =
        |inner: &str| format!("\\begin{{document}}{{\\begin{{center}}\n{inner}\n\\end{{center}}}}\\end{{document}}\n");
    assert_eq!(faults(&document("")), []);
    assert_eq!(faults(&document("\\iffalse")), [Fault::OpenFalse]);
    assert_eq!(faults(&document("\\iffalse \\iftoggle{x}{a}{b} \\fi")), []);
    assert_eq!(faults(&document("\\begin{verbatim}")), [Fault::OpenVerbatim]);
    assert_eq!(faults(&document("\\begin{document}")), [Fault::Again]);
    assert_eq!(faults(&format!("{}\\iffalse", document(""))), []);
}

#[test]
fn a_missing_end_goes_where_the_environment_has_to_end() {
    let fixed = |text: &str| {
        let made = project(&[("/p/a.tex", text)]);
        texls::text::apply(text, &made.fixes(0, true, &mut HashSet::new()).0)
    };
    assert_eq!(fixed("\\emph{\\begin{center} a} b\n"), "\\emph{\\begin{center} a\\end{center}} b\n");
    assert_eq!(
        fixed("\\emph{\n  \\begin{center}\n  a\n} b\n"),
        "\\emph{\n  \\begin{center}\n  a\n  \\end{center}\n} b\n"
    );
    let before = "\\begin{document}\n\\begin{center}\na\n\\end{document}\nnot read\n";
    assert_eq!(fixed(before), before.replace("a\n", "a\n\\end{center}\n"));
    assert_eq!(
        fixed("\\begin{center}\n\\begin{document}\n\\end{document}\n"),
        "\\begin{center}\n\\begin{document}\n\\end{document}\n"
    );
}

/// Documents of all commands that tex-ls knows, in any order and with mistakes.
/// Whatever is asked, the answer has to fit the text, and all fixes together
/// have to come to an end.
#[test]
fn answers_fit_any_document() {
    let items = &texls::known::known().items;
    let snippets = [
        "text",
        "a_1",
        "50\\%",
        "é",
        "\n",
        "\n\n",
        " ",
        "{",
        "}",
        "$",
        "\\[",
        "\\]",
        "&",
        "\\\\",
        "\\\\[2pt]",
        "% note\n",
        "one",
        "ch/b",
        "a.png",
        "2cm",
        "red!50",
        "key = {value}",
        "#1",
        "\\label{one}",
        "\\ref{one}",
        "\\ref{two}",
        "\\cite{knuth, lost}",
        "\\newcommand{\\mine}[1]{x #1}",
        "\\mine{one}",
        "\\input{ch/b}",
        "\\graphicspath{{ch/}}",
        "\\iffalse",
        "\\fi",
        "\\verb|{|",
        "% tex-ls: ignore undefined-reference",
        "...",
        "\"a\"",
        "e.g. ",
        "\\newtheorem{claim}{Claim}",
        "\\newglossaryentry{t}{name={T}, description={d}}",
        "\\DeclareMathOperator{\\tr}{tr}",
        "\\makeatletter",
        "\\begin{grammar}<a> ::= `$' \\end{grammar}",
        "\\newminted{c}{}",
        "\\begin{ccode}",
        "\\end{ccode}",
    ];
    let check = |round: usize| {
        let mut seed = 7 + round as u64 * 0x9E37_79B9;
        let mut pick = |below: usize| {
            seed = seed.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
            (seed >> 33) as usize % below
        };
        let mut body = |out: &mut String| {
            for _ in 0..pick(25) {
                if pick(3) == 0 {
                    out.push_str(snippets[pick(snippets.len())]);
                    continue;
                }
                let item = &items[pick(items.len())];
                match item.nature {
                    Some(_) => out.push_str(&format!("\\begin{{{}}}", item.name)),
                    None => out.push_str(&format!("\\{}", item.name)),
                }
                for argument in item.arguments.iter().filter(|argument| argument.name != "*") {
                    let (open, close) = if argument.optional { ('[', ']') } else { ('{', '}') };
                    let inner = snippets[pick(snippets.len())];
                    match pick(8) {
                        0 => {}
                        1 => out.push_str(&format!("{open}{inner}")),
                        _ => out.push_str(&format!("{open}{inner}{close}")),
                    }
                }
                if item.nature.is_some() {
                    out.push_str(snippets[pick(snippets.len())]);
                    if pick(8) > 0 {
                        out.push_str(&format!("\\end{{{}}}", item.name));
                    }
                }
            }
        };
        let mut main = "\\documentclass{article}\n\\usepackage{amsmath}\n\\begin{document}\n".to_owned();
        body(&mut main);
        main.push_str("\n\\bibliography{r}\n\\end{document}\n");
        let mut chapter = String::new();
        body(&mut chapter);
        let bib = "@article{knuth,\n  title = {A {TeX} book}\n  year = 1984,,\n  journal = jan # \"x\"\n}\n@bok{two, title = 1}\n";
        let paths = ["/p/a.tex", "/p/ch/b.tex", "/p/r.bib"];
        let mut made = project(&[(paths[0], &main), (paths[1], &chapter), (paths[2], bib)]);
        let story = format!("round {round}: {main:?} {chapter:?}");
        let fits = |made: &Project, id: u32, start: u32, end: u32, what: &str| {
            let text = &made.file(id).unwrap().text;
            let inside = start <= end && text.get(start as usize..end as usize).is_some();
            assert!(inside, "{what} {start}..{end} of file {id}, {story}");
        };
        for id in 0..3u32 {
            for found in made.diagnostics(id) {
                fits(&made, id, found.start, found.end, found.code);
                if let Some((file, start, end, _)) = found.related {
                    fits(&made, file, start, end, "related");
                }
                for (file, start, end, _) in found.fix.iter().flat_map(|fix| made.edits(id, fix)) {
                    fits(&made, file, start, end, "fix");
                }
            }
            made.outline(id).iter().for_each(|symbol| fits(&made, id, symbol.start, symbol.end, "outline"));
            let lines = made.file(id).unwrap().text.split('\n').count() as u32;
            assert!(made.folds(id).iter().all(|fold| fold.0 < fold.1 && fold.1 < lines), "folds of {id}, {story}");
            let facts = made.file(id).unwrap().scan.facts.len();
            (0..facts).for_each(|index| drop(made.load(id, index)));
            let length = made.file(id).unwrap().text.len();
            let text = made.file(id).unwrap().text.clone();
            for at in (round % 7..=length).step_by(7).filter(|&at| text.is_char_boundary(at)) {
                let answer = made.complete(id, at, 5);
                fits(&made, id, answer.start as u32, answer.end as u32, "completion");
                if let Some((_, start, end)) = made.hover(id, at) {
                    fits(&made, id, start, end, "hover");
                }
                if let Some((start, end, _)) = made.targets(id, at) {
                    fits(&made, id, start, end, "target");
                }
                made.load_at(id, at);
                made.signature(id, at);
                let Some(name) = made.name_at(id, at) else { continue };
                made.references(&name).iter().for_each(|site| fits(&made, site.file, site.start, site.end, "use"));
                let edits = made.rename(&name, "renamed").unwrap_or_default();
                edits.iter().for_each(|(site, _)| fits(&made, site.file, site.start, site.end, "rename"));
                for pair in edits.windows(2) {
                    let (first, next) = (&pair[0].0, &pair[1].0);
                    assert!((first.file, first.end) <= (next.file, next.start), "rename of {name:?} {story}");
                }
            }
        }
        made.symbols("a", 50);
        formats_well(&main, "/p/a.tex");
        formats_well(&chapter, "/p/a.tex");
        let moves = [(PathBuf::from("/p/ch"), PathBuf::from("/p/parts/one"))];
        for (id, start, end, _) in made.move_files(&moves, |_| true) {
            fits(&made, id, start, end, "move");
        }
        for (id, path) in paths.iter().enumerate() {
            let (mut texts, mut tried) = (Vec::new(), HashSet::new());
            loop {
                let (edits, _) = made.fixes(id as u32, true, &mut tried);
                if edits.is_empty() {
                    break;
                }
                for pair in edits.windows(2) {
                    assert!(pair[0].1 <= pair[1].0, "{pair:?} {story}");
                }
                let text = made.file(id as u32).unwrap().text.clone();
                let new = texls::text::apply(&text, &edits);
                assert!(new != text && !texts.contains(&new) && texts.len() < 30, "{edits:?} go in circles, {story}");
                texts.push(text);
                put(&mut made, path, &new);
                made.join();
            }
        }
    };
    each_round("1500", check);
}

/// More of them with `ROUNDS=100000`, or others with `ROUNDS=5000..9000`.
fn each_round(usual: &str, check: impl Fn(usize) + Sync) {
    let rounds = std::env::var("ROUNDS").unwrap_or_else(|_| usual.to_owned());
    let (from, to) = rounds.split_once("..").unwrap_or(("0", &rounds));
    let (from, to): (usize, usize) = (from.parse().unwrap(), to.parse().unwrap());
    std::thread::scope(|scope| {
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        for part in 0..threads {
            let check = &check;
            scope.spawn(move || (from + part..to).step_by(threads).for_each(check));
        }
    });
}
