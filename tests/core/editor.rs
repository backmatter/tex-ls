//! What an editor asks for while someone writes, on files in memory. This is
//! also the way in which a web page uses the server.
use super::package;
use serde_json::{Value, json};
use std::path::Path;
use texls::browser::Browser;
use texls::build::{Build, bibliography, labels, messages};
use texls::library::KERNEL;

struct Editor(Browser);

fn uri(path: &str) -> String {
    format!("file:///project/{path}")
}

/// A text with `¦` where the cursor is.
fn cursor(text: &str) -> (String, Value) {
    let at = text.find('¦').expect("a cursor");
    let line = text[..at].matches('\n').count();
    let start = text[..at].rfind('\n').map_or(0, |found| found + 1);
    let column = text[start..at].encode_utf16().count();
    (text.replace('¦', ""), json!({"line": line, "character": column}))
}

fn labels_of(answer: &Value) -> Vec<&str> {
    let items = answer["items"].as_array().expect("completions").iter();
    items.map(|item| item["label"].as_str().unwrap()).collect()
}

impl Editor {
    fn with(options: Value, capabilities: Value) -> Self {
        let mut editor = Self(Browser::default());
        editor.ask(
            "initialize",
            json!({"rootUri": "file:///project/", "capabilities": capabilities, "initializationOptions": options}),
        );
        editor.ask("initialized", json!({}));
        editor
    }

    fn new() -> Self {
        Self::with(
            Value::Null,
            json!({"textDocument": {"completion": {"completionItem": {"snippetSupport": true}}, "diagnostic": {}}}),
        )
    }

    /// An installation with a kernel, a class and two packages.
    fn install(&mut self) {
        let project = &mut self.0.session.project;
        project.install(None);
        project.join();
        project.learn(vec![
            package(KERNEL, "\\def\\documentclass{}\\def\\section{}\\def\\textbf{}"),
            package("article.cls", ""),
            package("amsmath.sty", "% math\n\\newcommand{\\dfrac}[2]{}\n\\newenvironment{gather}{}{}"),
        ]);
    }

    fn try_ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let answer = self.0.dispatch(method, &params)?;
        Ok(serde_json::from_str(&answer).unwrap_or_else(|error| panic!("{method}: {error}: {answer}")))
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.try_ask(method, params).unwrap()
    }

    /// The kind and the text of each semantic token.
    fn painted(&mut self, path: &str, text: &str) -> Vec<(&'static str, String)> {
        let answer = self.about("semanticTokens/full", path, json!({}));
        let legend = &self.0.session.client.legend.types;
        let (mut line, mut column, mut out) = (0, 0, Vec::new());
        for piece in answer["data"].as_array().unwrap().chunks(5) {
            let [down, right, length, kind] = [0, 1, 2, 3].map(|index| piece[index].as_u64().unwrap() as usize);
            (line, column) = (line + down, if down > 0 { right } else { column + right });
            let shown = text.lines().nth(line).unwrap().chars().skip(column).take(length).collect();
            out.push((legend[kind], shown));
        }
        out
    }

    fn open(&mut self, path: &str, text: &str) {
        self.ask(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri(path), "languageId": "latex", "version": 1, "text": text}}),
        );
    }

    fn about(&mut self, method: &str, path: &str, more: Value) -> Value {
        let mut params = more;
        params["textDocument"] = json!({"uri": uri(path)});
        self.ask(&format!("textDocument/{method}"), params)
    }

    /// Opens a text and asks at its cursor.
    fn here(&mut self, method: &str, path: &str, text: &str) -> Value {
        let (text, position) = cursor(text);
        self.open(path, &text);
        self.about(method, path, json!({"position": position}))
    }

    fn codes(&mut self, path: &str) -> Vec<String> {
        let found = self.about("diagnostic", path, json!({}));
        let items = found["items"].as_array().unwrap().iter();
        items.map(|item| item["code"].as_str().unwrap().to_owned()).collect()
    }
}

fn apply(text: &str, edits: &Value) -> String {
    let starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1)).collect();
    let place = |position: &Value| {
        let line = &text[starts[position["line"].as_u64().unwrap() as usize]..];
        let mut left = position["character"].as_u64().unwrap() as usize;
        let size = line.char_indices().find(|(_, letter)| {
            let done = left == 0;
            left = left.saturating_sub(letter.len_utf16());
            done
        });
        text.len() - line.len() + size.map_or(line.len(), |(at, _)| at)
    };
    let edits = edits.as_array().unwrap().iter();
    let mut edits: Vec<_> = edits
        .map(|edit| (place(&edit["range"]["start"]), place(&edit["range"]["end"]), edit["newText"].as_str().unwrap()))
        .collect();
    edits.sort();
    let mut out = text.to_owned();
    for (start, end, new) in edits.into_iter().rev() {
        out.replace_range(start..end, new);
    }
    out
}

#[test]
fn completion_knows_what_its_place_expects() {
    let mut editor = Editor::new();
    editor.open(
        "refs.bib",
        "@string{acm = {ACM}}\n@book{knuth, title = {TeXbook}}\n@article{lamport, title = {LaTeX}}\n",
    );
    editor.open("parts/intro.tex", "\\section{Intro}\\label{sec:intro}\n");
    editor.ask("tex-ls/registerFile", json!({"uri": uri("img/plot.png")}));
    let head = "\\documentclass{article}\\usepackage{graphicx,xcolor}\\newcommand{\\mine}[1]{}\\newenvironment{remark}{}{}\\bibliography{refs}\\begin{document}\\input{parts/intro}\\label{eq:one}\n";
    for (text, some, none) in [
        ("\\mi¦", "mine", "input"),
        ("\\begin{rem¦", "remark", "mine"),
        ("\\begin{center}\\begin{rem}\\end{rem}\\end{¦", "center", "remark"),
        ("\\ref{in¦}", "sec:intro", "eq:one"),
        ("\\eqref{¦", "eq:one", "knuth"),
        ("\\cite{knuth,la¦", "lamport", "sec:intro"),
        ("\\input{parts/¦", "intro", "plot"),
        ("\\input{pa¦", "parts/", "refs.bib"),
        ("\\includegraphics{img/p¦", "plot", "intro"),
        ("\\begin{tabular}{l¦", "p", "X"),
        ("\\multicolumn{2}{¦", "c", "figure"),
        ("\\addcontentsline{¦", "lof", "section"),
        ("\\addcontentsline{toc}{sub¦", "subsection", "table"),
        ("\\bibliographystyle{pla¦", "plain", "article"),
        ("% !T¦", "!TeX root", "tex-ls"),
        ("\\includegraphics[wi¦", "width", "height"),
        ("\\textcolor{bl¦", "blue", "red"),
        ("\\usepackage{geom¦", "geometry", "graphicx"),
        ("\\documentclass[12¦", "12pt", "11pt"),
        ("$\\al¦", "alpha", "mine"),
    ] {
        let answer = editor.here("completion", "main.tex", &format!("{head}{text}"));
        let found = labels_of(&answer);
        assert!(found.contains(&some), "{text}: {some} is not in {found:?}");
        assert!(!found.contains(&none), "{text}: {none} is in {found:?}");
    }
    for (text, some, none) in [
        ("@art¦", "article", "book"),
        ("@book{a,\n  tit¦", "title", "author"),
        ("@book{a,\n  title = {A},\n  ¦", "author", "title"),
        ("@string{acm = {ACM}}\n@book{a, publisher = ac¦", "acm", "title"),
    ] {
        let answer = editor.here("completion", "refs.bib", text);
        let found = labels_of(&answer);
        assert!(found.contains(&some), "{text}: {some} is not in {found:?}");
        assert!(!found.contains(&none), "{text}: {none} is in {found:?}");
    }
    // Nothing helps in running text or in a comment.
    for text in ["wor¦", "% \\sec¦", "\\verb|\\sec¦|"] {
        assert_eq!(labels_of(&editor.here("completion", "main.tex", text)), [""; 0], "{text}");
    }
}

#[test]
fn a_completion_loads_its_package_and_describes_itself() {
    let mut editor = Editor::new();
    editor.open("main.tex", "\\documentclass{article}\n");
    editor.install();
    let text = "\\documentclass{article}\n\\begin{document}\n$\\eqr¦$\n\\end{document}\n";
    let answer = editor.here("completion", "main.tex", text);
    let item = answer["items"].as_array().unwrap().iter().find(|item| item["label"] == "eqref").expect("eqref");
    assert_eq!(item["insertTextFormat"], 2);
    assert_eq!(item["textEdit"]["newText"], "eqref{${1:label}}");
    let mut edits = item["additionalTextEdits"].as_array().unwrap().clone();
    edits.push(json!({"range": item["textEdit"]["range"], "newText": "eqref{}"}));
    let (plain, _) = cursor(text);
    assert_eq!(
        apply(&plain, &edits.into()),
        "\\documentclass{article}\n\\usepackage{amsmath}\n\\begin{document}\n$\\eqref{}$\n\\end{document}\n"
    );
    let resolved = editor.ask("completionItem/resolve", item.clone());
    assert!(resolved["documentation"]["value"].as_str().unwrap().contains("eqref"));

    // A client without snippets gets plain text.
    let mut plain = Editor::with(Value::Null, json!({}));
    let answer = plain.here("completion", "main.tex", "\\newcommand{\\mine}[1]{}\\mi¦");
    assert_eq!(answer["items"][0]["textEdit"]["newText"], "mine");
    assert_eq!(answer["items"][0]["insertTextFormat"], Value::Null);
}

#[test]
fn a_completion_names_its_package_and_fits_what_is_there() {
    let item = |answer: &Value, label: &str| {
        let items = answer["items"].as_array().unwrap();
        items.iter().find(|item| item["label"] == label).unwrap_or_else(|| panic!("no {label}")).clone()
    };
    let head = "\\documentclass{article}\\usepackage{graphicx}\\begin{document}\n";
    // Beside the description, where the editor has a place for it.
    let mut editor = Editor::new();
    let answer = editor.here("completion", "main.tex", &format!("{head}\\includeg¦"));
    assert_eq!(item(&answer, "includegraphics")["detail"], "Image — graphicx");
    let details = json!({"textDocument": {"completion": {"completionItem": {"labelDetailsSupport": true}}}});
    let mut editor = Editor::with(Value::Null, details);
    let answer = editor.here("completion", "main.tex", &format!("{head}\\includeg¦"));
    let found = item(&answer, "includegraphics");
    assert_eq!((&found["detail"], &found["labelDetails"]["description"]), (&json!("Image"), &json!("graphicx")));

    let head = "\\documentclass{article}\\begin{document}\n";
    let mut editor = Editor::new();
    editor.open("main.tex", head);
    // An editor may filter a whole answer by itself. It has to ask again when
    // there are more names, or some that it would not find.
    for (typed, more) in [("\\textb", false), ("\\sect", true), ("\\", true)] {
        let answer = editor.here("completion", "main.tex", &format!("{head}{typed}¦"));
        assert_eq!(answer["isIncomplete"], more, "{typed}");
    }

    // The brace that an editor adds by itself closes the `\end`.
    for text in ["\\begin{cent¦", "\\begin{cent¦}"] {
        let text = format!("{head}{text}\n\\end{{document}}\n");
        let answer = editor.here("completion", "main.tex", &text);
        let edit = &item(&answer, "center")["textEdit"];
        let new = edit["newText"].as_str().unwrap().replace("$0", "").replace("\\}", "}").replace("\\\\", "\\");
        let after = apply(&cursor(&text).0, &json!([{"range": edit["range"], "newText": new}]));
        assert_eq!(after.matches('}').count(), after.matches('{').count(), "{after}");
        assert!(after.contains("\\end{center}\n\\end{document}"), "{after}");
    }
}

#[test]
fn without_an_installation_the_catalog_says_what_exists() {
    let mut editor = Editor::new();
    for (text, codes) in [
        ("\\documentclass{article}\\begin{document}\\gone\\end{document}", &["undefined-command"][..]),
        ("\\documentclass{article}\\begin{document}\\includegraphics{a}\\end{document}", &["undefined-command"]),
        ("\\documentclass{article}\\usepackage{gone}", &["package-not-found"]),
        // A class that nobody knows can define anything.
        ("\\documentclass{gone}\\begin{document}\\gone\\end{document}", &["class-not-found"]),
        ("\\documentclass{article}\\begin{document}\\input{gone}\\end{document}", &["file-not-found"]),
        ("\\documentclass{article}\\begin{document}\\input{tikz}\\input{glyphtounicode}\\end{document}", &[]),
        ("\\documentclass{article}\\begin{document}\\cite{IEEEtran}\\bibliography{IEEEabrv}\\end{document}", &[]),
        // Names that packages make in a way of their own.
        ("\\documentclass{article}\\usepackage{ragged2e}\\begin{document}\\justify\\end{document}", &[]),
        ("\\documentclass{moderncv}\\begin{document}\\maincolumnwidth\\end{document}", &[]),
    ] {
        editor.open("main.tex", text);
        assert_eq!(editor.codes("main.tex"), codes, "{text}");
    }
}

#[test]
fn the_packages_of_shipout_exist_with_and_without_an_installation() {
    let deck = "\\documentclass{beamer}\\usepackage{shipout-motion,shipout-media}\\begin{document}\\begin{frame}\n\
                \\FlyIn<2->[id=a,from=left]{Text}\\ShipoutVideo[id=b,loop]{clip.webm}\n\\end{frame}\\end{document}";
    let mut editor = Editor::new();
    editor.open("main.tex", deck);
    assert_eq!(editor.codes("main.tex"), Vec::<String>::new());
    editor.open("main.tex", &deck.replace("shipout-motion,", ""));
    assert_eq!(editor.codes("main.tex"), ["undefined-command"]);
    editor.open("main.tex", deck);
    editor.install();
    assert!(!editor.codes("main.tex").iter().any(|code| code == "package-not-found"));
    let found = editor.here("hover", "main.tex", &deck.replace("shipout-mo", "shipout-m¦o"));
    assert!(found["contents"]["value"].as_str().unwrap().contains("comes with Shipout"), "{found}");
}

#[test]
fn hovers_signatures_and_definitions_reach_into_packages() {
    let mut editor = Editor::new();
    let head = "\\documentclass{article}\\usepackage{amsmath}\\newcommand{\\pair}[2][x]{(#1,#2)}\n\\begin{document}\n";
    editor.open("main.tex", head);
    editor.install();
    let found = editor.here("hover", "main.tex", &format!("{head}\\pa¦ir{{a}}"));
    assert!(found["contents"]["value"].as_str().unwrap().contains("\\newcommand{\\pair}[2][x]{(#1,#2)}"), "{found}");
    assert_eq!(found["range"], json!({"start": {"line": 2, "character": 0}, "end": {"line": 2, "character": 5}}));
    let found = editor.here("definition", "main.tex", &format!("{head}$\\df¦rac12$"));
    assert_eq!(found[0]["uri"], "file:///tex/amsmath.sty");
    assert_eq!(found[0]["range"]["start"]["line"], 1);

    let found = editor.here("signatureHelp", "main.tex", &format!("{head}\\pair[a]{{¦"));
    assert_eq!(found["signatures"][0]["parameters"].as_array().unwrap().len(), 2);
    assert_eq!(found["activeParameter"], 1);
    let label = found["signatures"][0]["label"].as_str().unwrap();
    let last = &found["signatures"][0]["parameters"][1]["label"];
    let part = &label[last[0].as_u64().unwrap() as usize..last[1].as_u64().unwrap() as usize];
    assert!(part.starts_with('{') && part.ends_with('}'), "{label}: {part}");
    assert_eq!(editor.here("signatureHelp", "main.tex", &format!("{head}\\pair[a]{{b}} ¦")), Value::Null);
}

#[test]
fn a_file_is_found_by_a_part_of_its_name() {
    let mut editor = Editor::new();
    for path in ["figures/deep/loss-curve.pdf", "figures/deep/old/my-loss.png", "img/a/loss.png", ".git/loss.png"] {
        editor.ask("tex-ls/registerFile", json!({"uri": uri(path)}));
    }
    editor.open("chapters/part/lossless.tex", "Text");
    let head = "\\documentclass{article}\\graphicspath{{img/}}\\begin{document}\n";
    let found = editor.here("completion", "main.tex", &format!("{head}\\includegraphics{{loss¦"));
    assert_eq!(labels_of(&found), ["a/loss", "figures/deep/loss-curve", "figures/deep/old/my-loss"]);
    let found = editor.here("completion", "main.tex", &format!("{head}\\input{{LESS¦"));
    assert_eq!(labels_of(&found), ["chapters/part/lossless"]);
    // Behind a folder, only what is in it.
    let found = editor.here("completion", "main.tex", &format!("{head}\\includegraphics{{figures/curve¦"));
    assert_eq!(labels_of(&found), ["deep/loss-curve"]);
    // An editor has to ask again once there is something to look for.
    let found = editor.here("completion", "main.tex", &format!("{head}\\includegraphics{{¦"));
    assert_eq!(found["isIncomplete"], true);
}

const THESIS: &str = r#"\documentclass{article}
\newcommand{\R}{\mathbb{R}}
\newcommand{\edp}{EDP\xspace}
\newcommand{\figref}[1]{Figure~\ref{fig:#1}}
\newtheorem{lem}{Lemma}
\graphicspath{{img/}}
\addbibresource{refs.bib}
\begin{document}
\section{Feature \emph{selection} for $\R^2$}\label{sec:x}
% A note for myself.
We \textbf{chose} from the \edp data~\cite{edp}, costs \SI{5}{\percent} \& more.
\begin{figure}\includegraphics{other}\end{figure}
\subsection{Next}
\begin{figure}[ht]
  \begin{subfigure}{.5\textwidth}\includegraphics{speed}\caption{Left}\label{fig:left}\end{subfigure}
  \includegraphics[width=3cm, page=2]{plan.pdf}
  \caption[Short]{Windspeed of \textit{all} turbines \citep{edp}.}\label{fig:wind}
\end{figure}
\begin{longtable}{l r}
  \caption{List of the 83 features \cite{none}.}\label{tab:all}\\
  \toprule Name & \textbf{Count} \\ \midrule \endfirsthead
  \toprule Name again & Count \\ \midrule \endhead
  \bottomrule \endfoot
  A \& B & 1 \\
  \multicolumn{2}{c}{Both} \\
  c & 2 \\ d & 3 \\ e & 4 \\ f & 5 \\ g & 6 \\ h & 7 \\
\end{longtable}
\begin{table}\input{data/small}\caption{Small}\label{tab:small}\end{table}
\begin{align}
  a &= b \label{eq:a} \\
  c &= d + \R \nonumber \\
    &= e \label{eq:c}
\end{align}
\begin{lem}[Zorn]\label{lem:zorn} Every chain has a \emph{bound} $x \in \R$.\end{lem}
\end{document}
"#;

fn thesis() -> Editor {
    let mut editor = Editor::new();
    for path in ["img/speed.png", "plan.pdf"] {
        editor.ask("tex-ls/registerFile", json!({"uri": uri(path)}));
    }
    editor.open(
        "refs.bib",
        "@string{ieee = {IEEE Access}}\n@article{edp, author = {Müller, J{\\\"o}rg and {EDP Inova\\c{c}\\~ao}}, \
         title = {{Wind} \\& Data}, date = {2018-03}, journal = ieee}\n",
    );
    editor.open("data/small.tex", "\\begin{tabular}{|c|}\\hline x \\\\ \\hline 1 \\\\ \\hline\\end{tabular}\n");
    editor.open("main.tex", THESIS);
    editor
}

impl Editor {
    fn label(&mut self, label: &str) -> Value {
        self.ask("tex-ls/about", json!({"textDocument": {"uri": uri("main.tex")}, "label": label}))
    }
}

#[test]
fn a_label_says_what_can_be_drawn_of_it() {
    let mut editor = thesis();
    let section = editor.label("sec:x");
    assert_eq!((&section["kind"], &section["word"]), (&json!("section"), &json!("Section")));
    assert_eq!(section["title"], "Feature selection for $\\R^2$");
    assert_eq!(section["macros"], json!({"\\R": "\\mathbb{R}"}));
    assert_eq!(section["text"], "We chose from the EDP data (Müller and Inovação 2018), costs 5% & more.");
    assert_eq!(section["location"]["range"]["start"]["line"], 8);

    let figure = editor.label("fig:wind");
    assert_eq!(figure["kind"], "figure");
    assert_eq!(figure["title"], "Windspeed of all turbines (Müller and Inovação 2018).");
    let pictures = json!([{"uri": uri("img/speed.png"), "page": 1}, {"uri": uri("plan.pdf"), "page": 2}]);
    assert_eq!(figure["pictures"], pictures);
    let part = editor.label("fig:left");
    assert_eq!((&part["title"], part["pictures"].as_array().unwrap().len()), (&json!("Left"), 1));

    let equation = editor.label("eq:a");
    assert_eq!(equation["source"], "\\begin{aligned}a &= b\\end{aligned}");
    let equation = editor.label("eq:c");
    assert_eq!(equation["source"], "\\begin{aligned}c &= d + \\R \\\\ &= e\\end{aligned}");
    assert_eq!(equation["macros"], json!({"\\R": "\\mathbb{R}"}));

    let lemma = editor.label("lem:zorn");
    assert_eq!((&lemma["word"], &lemma["title"]), (&json!("Lemma"), &json!("Zorn")));
    assert_eq!(lemma["text"], "Every chain has a bound $x \\in \\R$.");
    assert_eq!(editor.label("sec:none"), Value::Null);
}

#[test]
fn of_two_labels_with_one_name_the_last_counts() {
    let mut editor = thesis();
    let twice = "\\begin{equation}p\\label{eq:p}\\end{equation}\\begin{equation}q\\label{eq:p}\\end{equation}";
    editor.open("main.tex", &format!("\\documentclass{{a}}\\begin{{document}}{twice}\\ref{{eq:p}}\\end{{document}}"));
    assert_eq!(editor.label("eq:p")["source"], "q");
}

#[test]
fn a_section_shows_its_first_paragraph() {
    let mut editor = thesis();
    let mut text = |body: &str| {
        editor.open(
            "main.tex",
            &format!("\\documentclass{{a}}\\begin{{document}}\\section{{A}}\\label{{s}}{body}\\end{{document}}"),
        );
        editor.label("s")["text"].as_str().unwrap_or_default().to_owned()
    };
    assert_eq!(text("\n\nOne\ntwo.\n \nThree."), "One two.");
    assert_eq!(text("\nIt is\n\\begin{equation}x\\end{equation}\nand more."), "It is …");
    assert_eq!(text("\nIt is\\\\[2pt] this: \\[ x \\] and more."), "It is this: …");
    assert_eq!(
        text("\n\\begin{figure}\\caption{B}\\end{figure}\n$$x$$\nAfter it.\\begin{table}x\\end{table} More."),
        "After it."
    );
}

#[test]
fn a_table_has_its_first_rows() {
    let mut editor = thesis();
    let table = editor.label("tab:all");
    assert_eq!(table["title"], "List of the 83 features.");
    let row = |row: &Value| -> Vec<String> {
        row.as_array().unwrap().iter().map(|cell| cell["text"].as_str().unwrap().to_owned()).collect()
    };
    let shown = &table["table"];
    assert_eq!((&shown["rows"], &shown["columns"]), (&json!(8), &json!(2)));
    assert_eq!(row(&shown["header"][0]), ["Name", "Count"]);
    assert_eq!(shown["header"].as_array().unwrap().len(), 1);
    assert_eq!(shown["body"].as_array().unwrap().len(), 6);
    assert_eq!(row(&shown["body"][0]), ["A & B", "1"]);
    assert_eq!(shown["body"][0][1]["align"], "right");
    assert_eq!(shown["body"][1], json!([{"text": "Both", "columns": 2, "align": "center"}]));
    // It is in a file of its own.
    let small = &editor.label("tab:small")["table"];
    assert_eq!((row(&small["header"][0]), row(&small["body"][0])), (vec!["x".to_owned()], vec!["1".to_owned()]));
}

/// The titles with their levels, and the files that they are in.
fn titles(editor: &mut Editor, path: &str) -> Vec<String> {
    let found = editor.ask("tex-ls/outline", json!({"textDocument": {"uri": uri(path)}}));
    let line = |title: &Value| {
        let file = title["location"]["uri"].as_str().unwrap().rsplit('/').next().unwrap();
        format!("{} {} ({file})", title["level"], title["title"].as_str().unwrap())
    };
    found.as_array().unwrap().iter().map(line).collect()
}

#[test]
fn the_outline_of_a_document_goes_through_all_its_files() {
    let mut editor = Editor::new();
    editor.open(
        "main.tex",
        "\\documentclass{report}\n\\newcommand{\\R}{\\mathbb{R}}\n\\begin{document}\n\\chapter{One}\n\
         \\input{chapters/results}\n% \\input{chapters/old}\n\\chapter*{Last \\emph{words}}\n\\end{document}\n\\chapter{Notes}\n",
    );
    editor.open("chapters/old.tex", "\\section{Old}\n");
    editor
        .open("chapters/results.tex", "\\section{On $\\R$}\\label{sec:r}\n\\input{chapters/more}\n\\section{After}\n");
    // It loads what loads it.
    editor.open("chapters/more.tex", "\\subsection{Deep}\n\\input{chapters/results}\n");
    let whole = [
        "1 One (main.tex)",
        "2 On $\\R$ (results.tex)",
        "3 Deep (more.tex)",
        "2 After (results.tex)",
        "1 Last words (main.tex)",
    ];
    assert_eq!(titles(&mut editor, "main.tex"), whole);
    // From everywhere in it.
    assert_eq!(titles(&mut editor, "chapters/more.tex"), whole);
    let found = editor.ask("tex-ls/outline", json!({"textDocument": {"uri": uri("main.tex")}}));
    assert_eq!(found[1]["macros"], json!({"\\R": "\\mathbb{R}"}));
    assert_eq!((&found[0]["kind"], &found[0]["word"]), (&json!("section"), &json!("Chapter")));
    assert_eq!(found[3]["location"]["range"]["start"], json!({"line": 2, "character": 9}));

    // One that is loaded and is a document as well has its own.
    editor.open(
        "chapters/results.tex",
        "\\documentclass{article}\\begin{document}\n\\section{Alone}\n\\end{document}\n\\section{Notes}\n",
    );
    assert_eq!(titles(&mut editor, "chapters/results.tex"), ["2 Alone (results.tex)"]);
    let whole = ["1 One (main.tex)", "2 Alone (results.tex)", "1 Last words (main.tex)"];
    assert_eq!(titles(&mut editor, "main.tex"), whole);
}

#[test]
fn the_outline_of_a_talk_has_its_slides() {
    let mut editor = Editor::new();
    editor.open(
        "main.tex",
        "\\documentclass{beamer}\n\\begin{document}\n\\begin{frame}\\titlepage\\end{frame}\n\\section{Why}\n\
         \\begin{frame}{First}\\end{frame}\n\\begin{frame}\n\\frametitle{Second}\n\\end{frame}\n\\end{document}\n",
    );
    assert_eq!(
        titles(&mut editor, "main.tex"),
        ["7  (main.tex)", "2 Why (main.tex)", "7 First (main.tex)", "7 Second (main.tex)"]
    );
}

#[test]
fn what_is_under_the_cursor_is_clean_and_has_its_parts() {
    let mut editor = thesis();
    let ask = |editor: &mut Editor, method: &str, text: &str| {
        let (text, position) = cursor(&THESIS.replace("\\end{document}", text));
        editor.open("main.tex", &text);
        editor.ask(method, json!({"textDocument": {"uri": uri("main.tex")}, "position": position}))
    };
    // A macro stands for the reference.
    let found = ask(&mut editor, "tex-ls/about", "\\figref{wi¦nd}");
    assert_eq!((&found["name"], &found["kind"]), (&json!("fig:wind"), &json!("figure")));
    assert_eq!(found["range"]["start"]["character"], 8);
    let entry = ask(&mut editor, "tex-ls/about", "\\cite{none,ed¦p}");
    assert_eq!(entry["authors"], json!(["Jörg Müller", "EDP Inovação"]));
    assert_eq!(entry["title"], "Wind & Data");
    assert_eq!((&entry["year"], &entry["venue"]), (&json!("2018"), &json!("IEEE Access")));
    assert_eq!(entry["location"]["uri"], uri("refs.bib"));
    let picture = ask(&mut editor, "tex-ls/about", "\\includegraphics{sp¦eed}");
    assert_eq!(picture["pictures"][0]["uri"], uri("img/speed.png"));
    let file = ask(&mut editor, "tex-ls/about", "\\input{data/sm¦all}");
    assert_eq!((&file["kind"], &file["location"]["uri"]), (&json!("file"), &json!(uri("data/small.tex"))));
    assert!(file["source"].as_str().unwrap().starts_with("\\begin{tabular}"));
    assert_eq!(ask(&mut editor, "tex-ls/about", "\\tex¦tbf{a}"), Value::Null);

    let hover = |editor: &mut Editor, text: &str| {
        ask(editor, "textDocument/hover", text)["contents"]["value"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        hover(&mut editor, "\\cite{ed¦p}"),
        "`edp` — Jörg Müller, EDP Inovação · Wind & Data · IEEE Access · 2018"
    );
    let start = |text: String| text.lines().nth(1).unwrap().to_owned();
    assert_eq!(start(hover(&mut editor, "\\sec¦tion{A}")), "\\section[short]{title}");
    assert_eq!(start(hover(&mut editor, "\\sec¦tion*{A}")), "\\section*[short]{title}");
    let table = hover(&mut editor, "\\ref{tab:a¦ll}");
    assert!(
        table.starts_with("`tab:all` — table: List of the 83 features.\n\n| Name | Count |\n| --- | --- |\n"),
        "{table}"
    );
    let section = hover(&mut editor, "\\ref{sec¦:x}");
    assert!(section.starts_with("`sec:x` — section: Feature selection for $\\R^2$\n\nWe chose"), "{section}");
}

#[test]
fn actions_repair_silence_and_change() {
    let mut editor = Editor::new();
    let source = "\\begin{center}\n$$x$$ and...\n\\end{center}\n";
    editor.open("main.tex", source);
    let ask = |editor: &mut Editor, line: u32, column: u32, only: Value| {
        let place = json!({"line": line, "character": column});
        editor.about(
            "codeAction",
            "main.tex",
            json!({"range": {"start": place, "end": place}, "context": {"diagnostics": [], "only": only}}),
        )
    };
    let titles = |found: &Value| -> Vec<String> {
        found.as_array().unwrap().iter().map(|item| item["title"].as_str().unwrap().to_owned()).collect()
    };
    let result = |found: &Value, title: &str| {
        let item = found
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["title"] == title)
            .unwrap_or_else(|| panic!("{title}: {found}"));
        apply(source, &item["edit"]["changes"][uri("main.tex")])
    };
    let found = ask(&mut editor, 1, 1, Value::Null);
    let fix = found.as_array().unwrap().iter().find(|item| item["isPreferred"] == true).unwrap();
    assert_eq!(fix["diagnostics"][0]["code"], "dollar-display-math");
    assert_eq!(
        apply(source, &fix["edit"]["changes"][uri("main.tex")]),
        "\\begin{center}\n\\[x\\] and...\n\\end{center}\n"
    );
    assert_eq!(
        result(&found, "Ignore dollar-display-math here"),
        "\\begin{center}\n% tex-ls skip dollar-display-math\n$$x$$ and...\n\\end{center}\n"
    );
    assert!(
        result(&found, "Ignore dollar-display-math in this file")
            .starts_with("% tex-ls skip-file dollar-display-math\n\\begin")
    );

    let found = ask(&mut editor, 0, 8, Value::Null);
    assert_eq!(result(&found, "Change to flushleft"), source.replace("center", "flushleft"));
    // An editor that asks for one kind gets no other.
    let found = ask(&mut editor, 1, 1, json!(["source.fixAll"]));
    assert_eq!(titles(&found), ["Fix all that is certain"]);
    assert_eq!(titles(&ask(&mut editor, 1, 1, json!(["refactor.extract"]))), [""; 0]);
}

#[test]
fn a_table_gets_one_more_column() {
    let mut editor = Editor::new();
    let mut grown = |text: &str| {
        let (source, place) = cursor(text);
        editor.open("main.tex", &source);
        let found = editor.about(
            "codeAction",
            "main.tex",
            json!({"range": {"start": place, "end": place}, "context": {"diagnostics": []}}),
        );
        let item = found.as_array().unwrap().iter().find(|item| item["title"] == "Add column at end").cloned();
        item.map(|item| apply(&source, &item["edit"]["changes"][uri("main.tex")]))
    };
    let table = "\\begin{tabular}{@{}l|p{2cm}<{x}@{}}\n\\toprule\na & b¦ \\\\ \\hline\nshort \\\\\n\\multicolumn{2}{c}{b & c} % d\n\\\\[2pt]\n\\begin{x}&\\end{x} & \\\\ \\hline\n\\end{tabular}\n";
    let after = "\\begin{tabular}{@{}l|p{2cm}<{x}c@{}}\n\\toprule\na & b & \\\\ \\hline\nshort \\\\\n\\multicolumn{2}{c}{b & c} & % d\n\\\\[2pt]\n\\begin{x}&\\end{x} & & \\\\ \\hline\n\\end{tabular}\n";
    assert_eq!(grown(table).as_deref(), Some(after));
    // The last row needs no end, and lines around columns go on.
    assert_eq!(
        grown("$\\begin{array}{|c|c|}¦ a & b \\end{array}$").as_deref(),
        Some("$\\begin{array}{|c|c|c|} a & b & \\end{array}$")
    );
    assert_eq!(grown("\\begin{tabular}{L}¦ a \\end{tabular}"), None);
    assert_eq!(grown("a ¦ b"), None);
}

#[test]
fn colors_are_sent_whole_and_then_as_changes() {
    let mut editor = Editor::new();
    let text = "\\section{One} % note\n$a + \\alpha$ \\verb|x|\n\\ref{a} \\textbf{b}\n";
    editor.open("main.tex", text);
    let whole = editor.about("semanticTokens/full", "main.tex", json!({}));
    let mut data: Vec<Value> = whole["data"].as_array().unwrap().clone();
    assert!(!data.is_empty() && data.len().is_multiple_of(5));
    editor.ask(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri("main.tex"), "version": 2}, "contentChanges": [{"range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 0}}, "text": "\\label{b} "}]}),
    );
    let delta = editor.about("semanticTokens/full/delta", "main.tex", json!({"previousResultId": whole["resultId"]}));
    let edits = delta["edits"].as_array().unwrap();
    assert_eq!(edits.len(), 1);
    let start = edits[0]["start"].as_u64().unwrap() as usize;
    let gone = edits[0]["deleteCount"].as_u64().unwrap() as usize;
    data.splice(start..start + gone, edits[0]["data"].as_array().unwrap().iter().cloned());
    let again = editor.about("semanticTokens/full", "main.tex", json!({}));
    assert_eq!(again["data"], Value::from(data));
    // An unknown past gives everything.
    let whole = editor.about("semanticTokens/full/delta", "main.tex", json!({"previousResultId": "other"}));
    assert_eq!(whole["data"], again["data"]);
}

#[test]
fn the_outline_shows_what_the_settings_ask_for() {
    let text = "\\newtheorem{theorem}{Theorem}\\begin{document}\\section{A}\\begin{figure}\\caption{Plot}\\end{figure}\\begin{table}\\captionsetup{font=small}\\caption{Numbers}\\end{table}\\begin{figure}\\caption{\\captionfont Big}\\end{figure}\\begin{frame}<1->[fragile]{The \\textbf{x} case}\\end{frame}\\begin{theorem}[Main]\\end{theorem}\\begin{equation}\\label{e}\\end{equation}\\begin{itemize}\\item one\\end{itemize}\\begin{sidebar}\\end{sidebar}\\end{document}";
    fn names(symbols: &Value, out: &mut Vec<String>) {
        for symbol in symbols.as_array().unwrap() {
            out.push(
                format!("{} {}", symbol["name"].as_str().unwrap(), symbol["detail"].as_str().unwrap())
                    .trim()
                    .to_owned(),
            );
            names(&symbol["children"], out);
        }
    }
    let shown = |options: Value| {
        let mut editor = Editor::with(options, json!({}));
        editor.open("main.tex", text);
        let mut out = Vec::new();
        names(&editor.about("documentSymbol", "main.tex", json!({})), &mut out);
        out.join(" | ")
    };
    let usual = shown(Value::Null);
    assert!(
        usual.contains(
            "A | figure: Plot | table: Numbers | figure: \\captionfont Big | The \\textbf{x} case | Theorem: Main"
        ) && !usual.contains("one"),
        "{usual}"
    );
    let less = shown(json!({"outline": {"floats": false, "theorems": false, "items": true}}));
    assert!(!less.contains("Plot") && !less.contains("Main") && less.contains("one"), "{less}");
    let named = shown(json!({"outline": {"environments": true, "environmentNames": {"sidebar": "Side note"}}}));
    assert!(named.contains("Side note"), "{named}");
}

#[test]
fn blocks_fold_and_grow_and_change_their_names_together() {
    let mut editor = Editor::new();
    let text = "\\section{A}\n\\begin{center}\n  \\textbf{bo¦ld one}\n\\end{center}\n\\section{B}\n% a\n% b\ntext\n";
    let (plain, position) = cursor(text);
    editor.open("main.tex", &plain);
    let found = editor.about("selectionRange", "main.tex", json!({"positions": [position]}));
    let starts: Vec<usize> = std::iter::once(0).chain(plain.match_indices('\n').map(|(at, _)| at + 1)).collect();
    let mut parts = Vec::new();
    let mut next = &found[0];
    while next["range"].is_object() {
        let place = |end: &str| {
            starts[next["range"][end]["line"].as_u64().unwrap() as usize]
                + next["range"][end]["character"].as_u64().unwrap() as usize
        };
        parts.push(&plain[place("start")..place("end")]);
        next = &next["parent"];
    }
    assert_eq!(parts[..3], ["bold", "bold one", "{bold one}"]);
    assert!(parts.contains(&"\\begin{center}\n  \\textbf{bold one}\n\\end{center}"), "{parts:?}");
    assert_eq!(*parts.last().unwrap(), plain);
    assert!(parts.windows(2).all(|two| two[1].contains(two[0]) && two[1].len() > two[0].len()), "{parts:?}");

    let folds = editor.about("foldingRange", "main.tex", json!({}));
    let folds: Vec<(u64, u64)> = folds
        .as_array()
        .unwrap()
        .iter()
        .map(|fold| (fold["startLine"].as_u64().unwrap(), fold["endLine"].as_u64().unwrap()))
        .collect();
    for wanted in [(0, 3), (5, 6)] {
        assert!(folds.contains(&wanted), "{folds:?}");
    }
    // Two packages of one command are in one place.
    editor.open(
        "loads.tex",
        "\\documentclass{article}\n\\usepackage{amsmath,amsthm}\n\\usepackage{\n  graphicx,\n  xcolor,\n}\n",
    );
    let loads = editor.about("foldingRange", "loads.tex", json!({}));
    let loads: Vec<_> = loads.as_array().unwrap().iter().map(|fold| (&fold["startLine"], &fold["endLine"])).collect();
    assert_eq!(loads, [(&json!(1), &json!(5))]);
    let twins = editor.here("linkedEditingRange", "main.tex", &text.replace('¦', "").replacen("center", "cen¦ter", 1));
    let lines: Vec<&Value> = twins["ranges"].as_array().unwrap().iter().map(|range| &range["start"]["line"]).collect();
    assert_eq!(lines, [1, 3]);
}

#[test]
fn completion_knows_comments_delimiters_and_equations() {
    let mut editor = Editor::new();
    let head = "\\documentclass{article}\\begin{document}\n\\section{A}\\label{one}\n\\begin{align}\\label{two}x\\end{align}\\label{three}\n";
    for (typed, wanted) in [
        ("% !TeX ¦", "root"),
        ("% !TeX program = lua¦", "lualatex"),
        ("% tex-ls ¦", "skip"),
        ("% tex-ls skip ellipsis undefined-re¦", "undefined-reference"),
        ("$\\left\\la¦", "langle"),
        ("$\\bigl\\lb¦", "lbrace"),
        ("see \\eqref{¦", "two"),
        ("see \\ref{¦", "three"),
    ] {
        let found = editor.here("completion", "main.tex", &format!("{head}{typed}"));
        let labels = labels_of(&found);
        assert!(labels.iter().take(3).any(|label| *label == wanted), "{typed}: {labels:?}");
        if typed.contains("ref{") {
            assert_eq!(labels[0], wanted, "{typed}: {labels:?}");
        }
    }
    // A comment is a comment, and a reason is one too.
    for typed in ["% see the sk¦", "% tex-ls skip ellipsis: el¦"] {
        let found = editor.here("completion", "main.tex", &format!("{head}{typed}"));
        assert!(labels_of(&found).is_empty(), "{typed}: {found}");
    }
    for (typed, wanted) in [("title = {\\textb¦", "textbf"), ("langid = {germ¦", "german")] {
        let found = editor.here("completion", "refs.bib", &format!("@book{{a, {typed}}}}}\n"));
        assert!(labels_of(&found).contains(&wanted), "{typed}: {found}");
    }
}

#[test]
fn a_half_that_a_macro_makes_does_not_shift_the_other_pairs() {
    let mut editor = Editor::new();
    let head = "\\newcommand{\\be}{\\begin{equation}}\n\\newcommand{\\ee}{\\end{equation}}\n";
    let text = format!("{head}\\begin{{equation}}\n x \\ee\n\\begin{{center}}\n a\n\\end{{cen¦ter}}\n");
    let twins = editor.here("linkedEditingRange", "main.tex", &text);
    let lines: Vec<&Value> = twins["ranges"].as_array().unwrap().iter().map(|range| &range["start"]["line"]).collect();
    assert_eq!(lines, [4, 6]);
    // The names of a wrong pair do not change together.
    let twins = editor.here("linkedEditingRange", "main.tex", "\\begin{center}\n a\n\\end{qu¦ote}\n");
    assert!(twins.is_null(), "{twins}");
}

#[test]
fn colors_and_styles_lead_to_their_definitions() {
    let mut editor = Editor::new();
    editor.open("look.tex", "\\definecolor{sea}{HTML}{0055AA}\n\\tikzset{big box/.style={draw}}\n");
    let head = "\\documentclass{article}\\usepackage{tikz}\\begin{document}\\input{look}\n";
    for (use_, line, count) in [
        ("\\color{se¦a} the sea", 0, 2),
        ("\\tikz \\node[big box, fill=se¦a!20] {};", 0, 2),
        ("\\tikz \\node[fill=red, big b¦ox] {};", 1, 2),
    ] {
        let text = format!("{head}{use_}\n\\end{{document}}\n");
        let found = editor.here("definition", "main.tex", &text);
        assert_eq!((&found[0]["uri"], &found[0]["range"]["start"]["line"]), (&json!(uri("look.tex")), &json!(line)));
        let (_, position) = cursor(&text);
        let context = json!({"includeDeclaration": true});
        let found = editor.about("references", "main.tex", json!({"position": position, "context": context}));
        assert_eq!(found.as_array().unwrap().len(), count, "{use_}: {found}");
    }
    // The word in the text is no color, and nobody defines `red`.
    for use_ in ["the se¦a, a", "\\color{re¦d}"] {
        let found = editor.here("definition", "main.tex", &format!("{head}{use_}\n\\end{{document}}\n"));
        assert!(found.as_array().is_none_or(Vec::is_empty), "{use_}: {found}");
    }
}

#[test]
fn colors_can_be_picked() {
    let mut editor = Editor::new();
    let text = "\\definecolor{a}{HTML}{FF0000}\n\\definecolor{b}{gray}{0.5}\n\\definecolor{c}{rgb}{0,1,0}\n";
    editor.open("main.tex", text);
    let found = editor.about("documentColor", "main.tex", json!({}));
    assert_eq!(found[0]["color"], json!({"red": 1, "green": 0, "blue": 0, "alpha": 1}));
    assert_eq!(found.as_array().unwrap().len(), 3);
    let mut pick = |index: usize| {
        let color = json!({"red": 0.2, "green": 0.4, "blue": 1, "alpha": 1});
        let made =
            editor.about("colorPresentation", "main.tex", json!({"color": color, "range": found[index]["range"]}));
        let mut edits = vec![made[0]["textEdit"].clone()];
        edits.extend(made[0]["additionalTextEdits"].as_array().into_iter().flatten().cloned());
        apply(text, &edits.into()).lines().nth(index).unwrap().to_owned()
    };
    assert_eq!(pick(0), "\\definecolor{a}{HTML}{3366FF}");
    assert_eq!(pick(1), "\\definecolor{b}{rgb}{0.2,0.4,1}");
    assert_eq!(pick(2), "\\definecolor{c}{rgb}{0.2,0.4,1}");
}

#[test]
fn loads_follow_files_that_move() {
    let mut editor = Editor::new();
    let main = "\\input{parts/a}\\includegraphics{img/plot}\\bibliography{refs}\n";
    editor.open("main.tex", main);
    editor.open("parts/a.tex", "\\input{parts/b}\n");
    editor.open("parts/b.tex", "");
    editor.open("refs.bib", "");
    editor.ask("tex-ls/registerFile", json!({"uri": uri("img/plot.png")}));
    let mut moved = |from: &str, to: &str| {
        let edit =
            editor.ask("workspace/willRenameFiles", json!({"files": [{"oldUri": uri(from), "newUri": uri(to)}]}));
        edit["changes"].get(uri("main.tex")).map(|edits| apply(main, edits))
    };
    assert_eq!(moved("parts", "chapters").unwrap(), main.replace("parts/a", "chapters/a"));
    assert_eq!(moved("refs.bib", "bib/all.bib").unwrap(), main.replace("refs", "bib/all"));
    assert_eq!(moved("img/plot.png", "img/graph.png").unwrap(), main.replace("plot", "graph"));
    assert_eq!(moved("other.tex", "else.tex"), None);
}

#[test]
fn a_bibliography_outside_of_the_project_is_found() {
    let mut editor = Editor::new();
    editor.ask("tex-ls/registerFile", json!({"uri": uri("refs.bib")}));
    editor.open("main.tex", "\\bibliography{refs}\n");
    assert_eq!(editor.about("documentLink", "main.tex", json!({}))[0]["target"], uri("refs.bib"));
    let place = json!({"position": {"line": 0, "character": 16}});
    assert_eq!(editor.about("definition", "main.tex", place)[0]["uri"], uri("refs.bib"));
}

#[test]
fn own_macros_load_files() {
    let mut editor = Editor::new();
    let head = "\\documentclass{article}\\usepackage{graphicx}\n\\newcommand{\\chap}[1]{\\input{parts/#1}}\n\\newcommand{\\pic}[2][5cm]{\\includegraphics[width=#1]{img/#2.png}}\n\\begin{document}\n";
    let main = format!("{head}\\chap{{a}}\\pic[2cm]{{plot}}\\ref{{inside}}\n\\end{{document}}\n");
    editor.open("parts/a.tex", "\\section{A}\\label{inside}\n");
    editor.ask("tex-ls/registerFile", json!({"uri": uri("img/plot.png")}));
    editor.open("main.tex", &main);
    assert_eq!(editor.codes("main.tex"), [""; 0]);
    let place = |column: u32| json!({"position": {"line": 4, "character": column}});
    let to = editor.about("definition", "main.tex", place(6));
    assert!(to.to_string().contains("parts/a.tex"), "{to}");
    let shown = editor.about("hover", "main.tex", place(20))["contents"]["value"].as_str().unwrap().to_owned();
    assert!(shown.starts_with("![plot.png](<") && shown.contains("img/plot.png"), "{shown}");
    let mut moved = |from: &str, to: &str| {
        let files = json!({"files": [{"oldUri": uri(from), "newUri": uri(to)}]});
        let edits = editor.ask("workspace/willRenameFiles", files);
        edits["changes"].get(uri("main.tex")).map(|edits| apply(&main, edits))
    };
    assert_eq!(moved("parts/a.tex", "parts/b.tex").unwrap(), main.replace("\\chap{a}", "\\chap{b}"));
    assert_eq!(moved("img/plot.png", "img/graph.png").unwrap(), main.replace("{plot}", "{graph}"));
    // The macro cannot name a file somewhere else.
    assert_eq!(moved("parts/a.tex", "other/a.tex"), None);
    for (text, some) in [("\\chap{¦", "a"), ("\\pic{pl¦", "plot")] {
        let answer = editor.here("completion", "main.tex", &format!("{head}{text}"));
        assert_eq!(labels_of(&answer), [some], "{text}");
    }
}

#[test]
fn fields_and_units_explain_themselves() {
    let mut editor = Editor::new();
    let hover = editor.here("hover", "a.bib", "@book{a, publ¦isher = {B}}\n");
    assert!(hover["contents"]["value"].as_str().unwrap().contains("publish"), "{hover}");
    let head = "\\documentclass{article}\\usepackage{siunitx}\\DeclareSIUnit{\\turn}{tr}\n\\DeclareSIUnit\\atmosphere{\\text{atm}} % old\n\\begin{document}";
    for (text, some) in [
        ("\\qty{3}{\\kilo\\met¦re}", "m"),
        ("\\qty{3}{\\tu¦rn}", "tr"),
        ("\\qty{3}{\\atmo¦sphere}", "\\atmosphere{\\text{atm}}\n"),
    ] {
        let hover = editor.here("hover", "main.tex", &format!("{head}{text}"));
        assert!(hover["contents"]["value"].as_str().unwrap_or_default().contains(some), "{text}: {hover}");
    }
    let answer = editor.here("completion", "main.tex", &format!("{head}\\qty{{3}}{{\\met¦"));
    assert!(labels_of(&answer).contains(&"metre"), "{answer}");
}

#[test]
fn a_page_says_which_files_there_are() {
    let mut editor = Editor::new();
    editor.open("main.tex", "\\documentclass{article}\\begin{document}\\input{part}\\ref{x}\\end{document}\n");
    assert_eq!(editor.codes("main.tex"), ["file-not-found"]);
    let locate = |editor: &mut Editor, state: Value| {
        let token =
            editor.ask("tex-ls/beginExternalRefresh", json!({"uri": "file:///project/", "kind": "files"}))["token"]
                .clone();
        assert!(token.is_u64());
        let locations = json!([["/project/part.tex", {"kind": state, "directory": {"state": "unknown"}}]]);
        editor.ask(
            "tex-ls/applyExternalInputs",
            json!({"token": token, "inputs": {"kind": "files", "locations": locations}}),
        );
    };
    // It exists, and what it defines is not known: silence.
    locate(&mut editor, json!({"state": "present", "value": "file"}));
    assert_eq!(editor.codes("main.tex"), [""; 0]);
    let give = |editor: &mut Editor, text: &str| {
        editor.ask(
            "tex-ls/applyExternalInputs",
            json!({"token": 1, "inputs": {"kind": "files", "backing": [["/project/part.tex", text]]}}),
        )
    };
    give(&mut editor, "\\label{y}\n");
    assert_eq!(editor.codes("main.tex"), ["undefined-reference"]);
    editor.open("part.tex", "\\label{x}\n");
    give(&mut editor, "");
    assert_eq!(editor.codes("main.tex"), [""; 0], "the open text counts");
    editor.ask("textDocument/didClose", json!({"textDocument": {"uri": uri("part.tex")}}));
    locate(&mut editor, json!({"state": "absent"}));
    assert_eq!(editor.codes("main.tex"), ["file-not-found"]);
}

#[test]
fn formatting_follows_the_editor_and_its_settings() {
    let mut editor = Editor::new();
    let text = "\\begin{center}\none two three\nfour\n\\end{center}\n";
    editor.open("main.tex", text);
    let formatted = |editor: &mut Editor, tab: u32| {
        apply(text, &editor.about("formatting", "main.tex", json!({"options": {"tabSize": tab, "insertSpaces": true}})))
    };
    assert_eq!(formatted(&mut editor, 4), "\\begin{center}\n    one two three\n    four\n\\end{center}\n");
    let tabs = editor.about("formatting", "main.tex", json!({"options": {"tabSize": 8, "insertSpaces": false}}));
    assert_eq!(apply(text, &tabs), "\\begin{center}\n  one two three\n  four\n\\end{center}\n");
    let set = |editor: &mut Editor, table: Value| {
        editor.ask("tex-ls/updateSettings", json!({"settings": {"format": table}}))["applied"] == true
    };
    assert!(set(&mut editor, json!({"wrap": "reflow", "line-width": 12, "indent-width": 1})));
    assert_eq!(
        formatted(&mut editor, 2),
        "\\begin{center}\n  one two\n  three four\n\\end{center}\n",
        "the editor's own indentation goes first"
    );
    assert!(!set(&mut editor, json!({"wrap": "diagonal"})));
    assert!(set(&mut editor, json!({})));
    assert_eq!(formatted(&mut editor, 2), "\\begin{center}\n  one two three\n  four\n\\end{center}\n");
    editor.open("broken.tex", "\\begin{center}\n");
    let error = editor.try_ask(
        "textDocument/formatting",
        json!({"textDocument": {"uri": uri("broken.tex")}, "options": {"tabSize": 2}}),
    );
    assert_eq!(error.unwrap_err(), "line 1 has a brace or an environment without its other half");
}

#[test]
fn a_document_without_a_file_works_like_any_other() {
    let mut editor = Editor::new();
    let name = json!({"uri": "untitled:Untitled-1", "languageId": "latex", "version": 1, "text": "\\documentclass{article}\n\\label{a}\\ref{b}\n"});
    editor.ask("textDocument/didOpen", json!({"textDocument": name}));
    let found = editor.ask("textDocument/diagnostic", json!({"textDocument": {"uri": "untitled:Untitled-1"}}));
    assert_eq!(found["items"][0]["code"], "undefined-reference");
    let edit = editor.ask("textDocument/rename", json!({"textDocument": {"uri": "untitled:Untitled-1"}, "position": {"line": 1, "character": 8}, "newName": "c"}));
    assert!(edit["changes"]["untitled:Untitled-1"].is_array(), "{edit}");
    editor.ask("textDocument/didClose", json!({"textDocument": {"uri": "untitled:Untitled-1"}}));
    assert_eq!(editor.ask("workspace/symbol", json!({"query": "a"})), json!([]));
}

#[test]
fn documents_without_a_file_stay_apart() {
    let mut editor = Editor::new();
    let name = |number: u32| json!({"uri": format!("untitled:Untitled-{number}"), "languageId": "latex", "version": 1, "text": format!("\\section{{S{number}}}\n")});
    let mut tell =
        |method: &str, number| editor.ask(&format!("textDocument/{method}"), json!({"textDocument": name(number)}));
    tell("didOpen", 1);
    tell("didOpen", 2);
    tell("didClose", 1);
    tell("didOpen", 3);
    for number in [2, 3] {
        assert_eq!(tell("documentSymbol", number)[0]["name"], format!("S{number}"));
    }
}

#[test]
fn a_search_for_nothing_finds_everything() {
    let mut editor = Editor::new();
    editor.open("main.tex", &(0..400).map(|index| format!("\\section{{S{index}}}\n")).collect::<String>());
    editor.open("refs.bib", &(0..400).map(|index| format!("@misc{{k{index}, title = {{T}}}}\n")).collect::<String>());
    let found = editor.ask("workspace/symbol", json!({"query": ""}));
    let entries = found
        .as_array()
        .unwrap()
        .iter()
        .filter(|symbol| symbol["kind"] == 19 && symbol["location"]["uri"].as_str().unwrap().ends_with("refs.bib"));
    assert_eq!(entries.count(), 400);
}

#[test]
fn sections_with_one_title_are_numbered_by_their_order() {
    let mut editor = Editor::new();
    let text = "\\documentclass{book}\\begin{document}\n\\chapter{A}\n\\section{More}\n\\subsection{More}\n\\section{More}\n\\chapter{B}\n\\section{More}\n\\chapter{C}\n\\section{More}\n\\section{More}\n\\end{document}\n";
    editor.open("main.tex", text);
    let mut build = Build::default();
    // The last section was not there yet when TeX ran.
    let seen = [
        ("1", "A"),
        ("1.1", "More"),
        ("1.1.1", "More"),
        ("1.2", "More"),
        ("2", "B"),
        ("2.1", "More"),
        ("3", "C"),
        ("3.1", "More"),
    ];
    let aux = seen.map(|(number, title)| {
        format!("\\@writefile{{toc}}{{\\contentsline {{x}}{{\\numberline {{{number}}}{title}}}{{1}}{{x}}\\protected@file@percent }}\n")
    });
    labels(&aux.concat(), &mut build);
    editor.0.session.project.built(Path::new("/project/main.tex"), Some(build));
    fn names(symbols: &Value, out: &mut Vec<String>) {
        for symbol in symbols.as_array().into_iter().flatten() {
            out.push(symbol["name"].as_str().unwrap().to_owned());
            names(&symbol["children"], out);
        }
    }
    let mut shown = Vec::new();
    names(&editor.about("documentSymbol", "main.tex", json!({})), &mut shown);
    assert_eq!(shown, ["1 A", "1.1 More", "1.1.1 More", "1.2 More", "2 B", "2.1 More", "3 C", "More", "More"]);
}

#[test]
fn a_build_gives_numbers_and_messages() {
    let options = json!({"inlayHints": {"pages": true}});
    let mut editor = Editor::with(options, json!({"textDocument": {"diagnostic": {"markupMessageSupport": true}}}));
    // What tex-ls says itself is not shown twice, so it must not be sure here.
    let text = "\\documentclass{article}\\usepackage{gone}\\begin{document}\n\\section{One}\\label{s}\nSee~\\ref{s}. \\pageref{s} \\foo\n\\end{document}\n";
    editor.open("main.tex", text);
    let mut build = Build::default();
    labels("\\relax\n\\newlabel{s}{{1.2}{7}{One}{section.1}{}}\n", &mut build);
    let log = "This is pdfTeX\n(./main.tex\n! Undefined control sequence.\nl.3 See~\\ref{s}. \\pageref{s} \\foo\n                      \nThe control sequence\n\n)\n";
    build.messages = messages(log, Path::new("/project"));
    editor.0.session.project.built(Path::new("/project/main.tex"), Some(build));

    let range = json!({"start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0}});
    let hints = editor.about("inlayHint", "main.tex", json!({"range": range}));
    let shown: Vec<(u64, &str)> = hints
        .as_array()
        .unwrap()
        .iter()
        .map(|hint| (hint["position"]["line"].as_u64().unwrap(), hint["label"].as_str().unwrap()))
        .collect();
    assert_eq!(shown, [(1, "1.2"), (2, "1.2"), (2, "7")]);
    let hover = editor.about("hover", "main.tex", json!({"position": {"line": 2, "character": 10}}));
    assert!(hover["contents"]["value"].as_str().unwrap().contains("Number 1.2 on page 7 in the last build"), "{hover}");

    let from_tex = |editor: &mut Editor| {
        let found = editor.about("diagnostic", "main.tex", json!({}));
        let item = found["items"].as_array().unwrap().iter().find(|item| item["source"] == "tex").cloned();
        let item = item.expect("a message of TeX");
        assert_eq!(item["range"]["start"]["line"], 2);
        assert!(item["message"].as_str().unwrap().contains("Undefined control sequence"));
    };
    from_tex(&mut editor);
    // The text stays as TeX has read it if another file says what `\foo` is
    // like, and if its window is closed.
    editor.open("own.tex", "\\newcommand{\\foo}[1]{\\ref{#1}}\n");
    from_tex(&mut editor);
    editor.about("didClose", "main.tex", json!({}));
    from_tex(&mut editor);
}

#[test]
fn texe_says_more_than_the_log() {
    let mut editor = Editor::with(Value::Null, Value::Null);
    let main = "\\documentclass{article}\\usepackage{gone}\n\\newcommand{\\R}{\\mathbbb{R}}\n\\begin{document}\nÄ in $x \\in \\R$ \\ref{nope}\n\\input{a}\n\\end{document}\n";
    editor.open("main.tex", main);
    editor.open("a.tex", "One \\foo\n");
    let place = |file: &str, line: u32, column: u32, end: u32| json!({"file": file, "line": line, "column": column, "end_column": end});
    let with = |mut place: Value, more: Value| {
        place.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        place
    };
    let build = json!({"schema": "texe.diagnostics/v1", "root": "../../..", "status": "failure", "new": 1, "diagnostics": [
        with(place("main.tex", 4, 13, 15), json!({
            "severity": "error", "code": "undefined-command", "message": "`\\mathbbb` is not defined", "label": "`\\R` uses it",
            "related": [with(place("main.tex", 2, 17, 25), json!({"label": "in the definition of `\\R`"}))],
            "notes": [], "help": "did you mean `\\mathbb`?",
            "fixes": [with(place("main.tex", 2, 17, 25), json!({"title": "use `\\mathbb`", "replacement": "\\mathbb"}))],
            "also_at": [{"file": "a.tex", "line": 1}],
        })),
        with(place("main.tex", 4, 22, 26), json!({"severity": "warning", "code": "undefined-reference", "message": "there is no label `nope`", "help": null})),
        {"severity": "error", "code": "engine", "message": "the engine stopped", "file": null, "line": null, "column": null, "end_column": null},
        with(place("a.tex", 1, 1, 9), json!({"severity": "note", "code": "line-too-wide", "message": "the line is too wide"})),
    ]});
    let log = "(./main.tex\n! Undefined control sequence.\nl.4 $x \\in \\R\n\n)\n";
    let state = |text: &str| json!({"state": "present", "value": {"text": text}});
    let folder = "/project/.texe/build/output/main";
    let files = json!([
        [format!("{folder}.log"), state(log)],
        [format!("{folder}.diagnostics.json"), state(&build.to_string())],
    ]);
    editor.ask("tex-ls/applyExternalInputs", json!({"inputs": {"kind": "compiler", "artifacts": files}}));
    let said = |editor: &mut Editor, file: &str| {
        let found = editor.about("diagnostic", file, json!({}));
        let items = found["items"].as_array().unwrap().iter();
        items
            .map(|item| {
                let range = &item["range"];
                let (from, to) = (&range["start"], &range["end"]["character"]);
                format!(
                    "{} {}:{}-{to} {}",
                    item["source"].as_str().unwrap(),
                    from["line"],
                    from["character"],
                    item["code"].as_str().unwrap_or("?")
                )
            })
            .collect::<Vec<_>>()
    };
    // What tex-ls has found as well is said once.
    assert_eq!(
        said(&mut editor, "main.tex"),
        [
            "tex-ls 0:35-39 package-not-found",
            "tex-ls 3:21-25 undefined-reference",
            "texe 3:12-14 undefined-command",
            "texe 0:0-40 engine"
        ]
    );
    assert_eq!(said(&mut editor, "a.tex"), ["texe 0:0-8 undefined-command", "texe 0:0-8 line-too-wide"]);
    let range = json!({"start": {"line": 3, "character": 13}, "end": {"line": 3, "character": 13}});
    let context = json!({"only": ["quickfix"], "diagnostics": []});
    let ask = json!({"range": range, "context": context});
    let actions = editor.about("codeAction", "main.tex", ask.clone());
    let fix = actions.as_array().unwrap().iter().find(|action| action["title"] == "use `\\mathbb`").expect("a fix");
    let seen = &fix["diagnostics"][0];
    assert_eq!(seen["message"], "`\\mathbbb` is not defined\n`\\R` uses it\ndid you mean `\\mathbb`?");
    assert_eq!(seen["relatedInformation"][0]["location"]["range"]["start"], json!({"line": 1, "character": 16}));
    let edit = &fix["edit"]["changes"][uri("main.tex")][0];
    assert_eq!(edit["range"], json!({"start": {"line": 1, "character": 16}, "end": {"line": 1, "character": 24}}));
    // Places and repairs in a text that has changed are gone.
    editor.open("main.tex", &format!("\n{main}"));
    let actions = editor.about("codeAction", "main.tex", ask);
    assert!(!actions.to_string().contains("mathbb"), "{actions}");
    assert_eq!(said(&mut editor, "a.tex").len(), 2);
}

#[test]
fn bibtex_and_biber_speak_about_entries() {
    let bib = "@article{a, author={A, B, C, D}, title={T}, journal={J}, year=2000}\n@foo{b, title={T}}\n@article{c, author={A}, title={T}, journal={J}, date={20-13}}\n@article{d, author={A}}\n";
    let said = |blg: &str| {
        let mut editor = Editor::with(Value::Null, Value::Null);
        editor.open(
            "main.tex",
            "\\documentclass{article}\\begin{document}\\cite{a,b,c,d}\\bibliography{refs}\\end{document}",
        );
        editor.open("refs.bib", bib);
        let messages = bibliography(blg, Path::new("/project"));
        editor.0.session.project.built(Path::new("/project/main.tex"), Some(Build { messages, ..Build::default() }));
        let found = editor.about("diagnostic", "refs.bib", json!({}));
        let items = found["items"].as_array().unwrap().iter().filter(|item| item["source"] != "tex-ls");
        let line = |item: &Value| item["range"]["start"]["line"].as_u64().unwrap();
        items.map(|item| format!("{} {}", line(item), item["message"].as_str().unwrap())).collect::<Vec<_>>()
    };
    let bibtex = "Database file #1: refs.bib\nWarning--entry type for \"b\" isn't style-file defined\n--line 2 of file refs.bib\nWarning--I didn't find a database entry for \"x\"\nToo many commas in name 1 of \"A, B, C, D\" for entry a\nwhile executing---line 1049 of file plain.bst\nWarning--empty journal in d\n(There was 1 error message)\n";
    let expected = [
        "1 entry type for \"b\" isn't style-file defined",
        "0 Too many commas in name 1 of \"A, B, C, D\" for entry a",
    ];
    assert_eq!(said(bibtex), expected);
    let biber = "[9] bibtex.pm:1> INFO - Found BibTeX data source 'refs.bib'\n[9] Biber.pm:1> WARN - article entry 'c' (refs.bib): Invalid format '20-13' of date field 'date' - ignoring\n[9] Biber.pm:1> ERROR - BibTeX subsystem: /tmp/biber_tmp/x.utf8, line 2, syntax error: found \"b\"\n[9] Biber.pm:1> WARN - Duplicate entry key: 'd' in file 'refs.bib', skipping ...\n";
    let expected = [
        "2 article entry 'c' (refs.bib): Invalid format '20-13' of date field 'date' - ignoring",
        "1 syntax error: found \"b\"",
    ];
    assert_eq!(said(biber), expected);
}

#[test]
fn the_closest_labels_and_the_last_citations_come_first() {
    let mut editor = Editor::with(Value::Null, Value::Null);
    editor.open("refs.bib", "@misc{a}\n@misc{b}\n@misc{c}\n");
    editor.open("one.tex", "\\label{one}\\label{two}");
    editor.open("last.tex", "\\label{far}");
    let main = |typed: &str| {
        format!(
            "\\documentclass{{article}}\\begin{{document}}\\input{{one}}\\cite{{c}}\\cite{{b}}\\label{{x}}\\label{{y}}{typed}\\label{{z}}\\input{{last}}\\bibliography{{refs}}\\end{{document}}"
        )
    };
    let labels = editor.here("completion", "main.tex", &main("\\ref{¦}"));
    assert_eq!(labels_of(&labels), ["y", "x", "two", "one", "z", "far"]);
    let keys = editor.here("completion", "main.tex", &main("\\cite{¦}"));
    assert_eq!(labels_of(&keys), ["b", "c", "a"]);
}

#[test]
fn text_is_painted_by_what_it_is() {
    let kinds = json!({"textDocument": {"semanticTokens": {"tokenTypes": ["texText", "texLiteral", "texPath", "texMath"], "tokenModifiers": ["texBold", "texItalic"]}}});
    let mut editor = Editor::with(Value::Null, kinds);
    let text = "\\begin{customenv}\n\\newcommand{\\custom}{} \\custom \\tem \\item\n$\\alpha+\\unknown$ \\% % \\hidden\n\\verb|\\inline|\n\\usetheme{metropolis}\n\\usetikzlibrary{calc}\n\\bibliographystyle{plain}\n\\end{customenv}";
    for path in ["beamerthememetropolis.sty", "tikzlibrarycalc.code.tex", "plain.bst"] {
        editor.ask("tex-ls/registerFile", json!({"uri": uri(path)}));
    }
    editor.open("main.tex", text);
    let painted = editor.painted("main.tex", text);
    let of = |wanted: &str| {
        painted.iter().filter(|(kind, _)| *kind == wanted).map(|(_, text)| text.as_str()).collect::<Vec<_>>()
    };
    assert_eq!(
        of("macro"),
        [
            "\\begin",
            "\\newcommand",
            "\\custom",
            "\\custom",
            "\\tem",
            "\\item",
            "\\alpha",
            "\\unknown",
            "\\%",
            "\\verb",
            "\\usetheme",
            "\\usetikzlibrary",
            "\\bibliographystyle",
            "\\end"
        ]
    );
    assert_eq!(of("texLiteral"), ["\\inline"]);
    assert_eq!(of("namespace"), ["metropolis", "calc", "plain"]);
    for (line, column, target) in
        [(4, 12, "beamerthememetropolis.sty"), (5, 18, "tikzlibrarycalc.code.tex"), (6, 22, "plain.bst")]
    {
        let found = editor.about("definition", "main.tex", json!({"position": {"line": line, "character": column}}));
        assert_eq!(found[0]["uri"], uri(target).as_str());
    }
}

#[test]
fn one_end_of_a_block_leads_to_the_other() {
    let mut editor = Editor::new();
    let text = "\\begin{center}\n  \\begin{tabular}{l}a\\end{tabular}\n\\end{center}\n\\[ x \\]\n";
    editor.open("main.tex", text);
    let mut leads = |line: u32, column: u32| {
        let place = json!({"position": {"line": line, "character": column}});
        let found = editor.about("definition", "main.tex", place.clone());
        let hover = editor.about("hover", "main.tex", place);
        let start = &found[0]["range"]["start"];
        (
            start["line"].as_u64(),
            start["character"].as_u64(),
            hover["contents"]["value"].as_str().unwrap_or_default().to_owned(),
        )
    };
    let (line, column, hover) = leads(0, 2);
    assert_eq!((line, column), (Some(2), Some(5)));
    assert!(hover.contains("ends in line 3"), "{hover}");
    let (line, column, hover) = leads(2, 7);
    assert_eq!((line, column), (Some(0), Some(7)));
    assert!(hover.contains("begins in line 1") && hover.contains("\\begin{center}"), "{hover}");
}

#[test]
fn a_fix_for_all_changes_only_what_is_certain() {
    let mut editor = Editor::new();
    let text = "😀  one...  $$x$$ {\\bf bold}\n";
    editor.open("main.tex", text);
    let place = json!({"line": 0, "character": 0});
    let found = editor.about("codeAction", "main.tex", json!({"range": {"start": place, "end": place}, "context": {"diagnostics": [], "only": ["source.fixAll.tex-ls"]}}));
    assert_eq!(apply(text, &found[0]["edit"]["changes"][uri("main.tex")]), "😀  one\\dots{}  \\[x\\] {\\bf bold}\n");
}

#[test]
fn listings_have_the_colors_of_their_language() {
    let all = json!({"textDocument": {"semanticTokens": {"tokenTypes": ["keyword", "string", "comment", "number", "macro"]}}});
    let colors = |capabilities: &Value, text: &str| {
        let mut editor = Editor::with(Value::Null, capabilities.clone());
        editor.open("main.tex", text);
        let mut painted = editor.painted("main.tex", text);
        painted.retain(|(kind, _)| matches!(*kind, "keyword" | "string" | "comment" | "number"));
        painted.into_iter().map(|(kind, text)| format!("{kind}: {text}")).collect::<Vec<_>>()
    };
    let python = "\\begin{lstlisting}[language=Python]\nif don't == f'a\\'b': # é\n  \"\"\"x\n  y\"\"\" 0x1f\n\\end{lstlisting}\n";
    let wanted =
        ["keyword: if", "string: 'a\\'b'", "comment: # é", "string: \"\"\"x", "string:   y\"\"\"", "number: 0x1f"];
    assert_eq!(colors(&all, python), wanted);
    let sql = "\\begin{minted}[linenos]{sql}\nselect 'it' -- all\n\\end{minted}\n";
    assert_eq!(colors(&all, sql), ["keyword: select", "string: 'it'", "comment: -- all"]);
    let c =
        "\\lstset{basicstyle=\\small, language=[ISO]C++}\n\\begin{lstlisting}\nint x; /* a\nb */\n\\end{lstlisting}\n";
    assert_eq!(colors(&all, c), ["keyword: int", "comment: /* a", "comment: b */"]);
    let mut own = all;
    own["experimental"] = json!({"texEmbeddedHighlighting": true});
    assert_eq!(colors(&own, c), [""; 0]);
    assert_eq!(colors(&own, python), wanted);
}

#[test]
fn a_page_can_send_files_that_are_not_for_tex() {
    let mut editor = Editor::new();
    let file = json!({"uri": uri("tex-ls.toml"), "version": 1});
    editor.open("tex-ls.toml", "[lint]\n");
    let changes = json!([{"text": "[format]\n"}]);
    editor.ask("textDocument/didChange", json!({"textDocument": file, "contentChanges": changes}));
    assert_eq!(editor.codes("tex-ls.toml"), [""; 0]);
    assert_eq!(editor.about("formatting", "tex-ls.toml", json!({"options": {}})), Value::Null);
    editor.ask("textDocument/didClose", json!({"textDocument": file}));
    let unknown = json!({"textDocument": {"uri": uri("a.tex"), "version": 1}, "contentChanges": []});
    assert!(editor.try_ask("textDocument/didChange", unknown).is_err());
}

#[test]
fn a_page_can_tell_what_tex_has_written() {
    let mut editor = Editor::new();
    editor.open(
        "main.tex",
        "\\documentclass{article}\n\\begin{document}\n\\section{A}\\label{a}\n\\ref{a}\\input{part}\n\\end{document}\n",
    );
    assert_eq!(
        editor.ask("tex-ls/discoveryNeeds", json!({"uri": uri("main.tex")}))["files"],
        json!([uri("part"), uri("part.tex")])
    );
    let artifact = |state: Value| json!({"inputs": {"kind": "compiler", "artifacts": [["/project/main.aux", state]]}});
    let present = json!({"state": "present", "value": {"text": "\\newlabel{a}{{7}{3}}\n"}});
    editor.ask("tex-ls/applyExternalInputs", artifact(present));
    let hover = |editor: &mut Editor| {
        editor.about("hover", "main.tex", json!({"position": {"line": 3, "character": 6}})).to_string()
    };
    assert!(hover(&mut editor).contains("Number 7 on page 3"));
    editor.ask("tex-ls/applyExternalInputs", artifact(json!({"state": "absent"})));
    assert!(!hover(&mut editor).contains("Number 7"));
}

#[test]
fn a_page_sends_the_settings_of_a_project() {
    let mut editor = Editor::new();
    editor.open(
        "main.tex",
        "\\documentclass{article}\\newcommand{\\fig}[1]{}\\begin{document}\n\\section{One}\\fig{x}wait... $$a$$\n\\end{document}\n",
    );
    assert_eq!(editor.codes("main.tex"), ["ellipsis", "dollar-display-math"]);
    let mut set = |settings: Value| editor.ask("tex-ls/updateSettings", json!({ "settings": settings }));
    let wrong = set(json!({"lint": {"ignore": ["elipsis"]}, "outline": {"sections": false}}));
    assert_eq!(wrong, json!({"applied": false, "mistakes": ["there is no rule `elipsis`"]}));
    let right = json!({
        "lint": {"ignore": ["ellipsis"]}, "commands": {"fig": {"like": "ref"}}, "outline": {"sections": false, "macros": false},
        "format": {"wrap": "sentence"},
    });
    assert_eq!(set(right)["applied"], true);
    assert_eq!(editor.codes("main.tex"), ["undefined-reference", "dollar-display-math"]);
    assert_eq!(editor.about("documentSymbol", "main.tex", json!({})), json!([]));
    editor.ask("tex-ls/updateSettings", json!({"settings": {}}));
    assert_eq!(editor.codes("main.tex"), ["ellipsis", "dollar-display-math"], "what is absent has its default");
    editor.ask("tex-ls/updateSettings", json!({"settings": {"lint": {"extend-select": ["unreferenced-label"]}}}));
    editor.open(
        "main.tex",
        "\\documentclass{article}\\begin{document}\n\\section{One}\\label{a}wait...\n\\end{document}\n",
    );
    assert_eq!(editor.codes("main.tex"), ["unreferenced-label", "ellipsis"]);
}

/// What the first completion makes of the text at its cursor.
fn completed(editor: &mut Editor, path: &str, text: &str, label: &str) -> String {
    let answer = editor.here("completion", path, text);
    let items = answer["items"].as_array().unwrap();
    let item = items.iter().find(|item| item["label"] == label).unwrap_or_else(|| panic!("{label}: {answer}"));
    let edit = &item["textEdit"];
    let range = if edit["range"].is_null() { &edit["replace"] } else { &edit["range"] };
    apply(&text.replace('¦', ""), &json!([{"range": range, "newText": edit["newText"]}]))
}

#[test]
fn a_completion_replaces_the_name_that_it_is_in() {
    let mut editor = Editor::with(
        Value::Null,
        json!({"textDocument": {"completion": {"completionItem": {"snippetSupport": true, "insertReplaceSupport": true}}}}),
    );
    let label = "\\label{sec:intro}\\label{sec:end}\n";
    let mut made = |text: &str, wanted: &str| {
        completed(&mut editor, "a.tex", &format!("{label}{text}"), wanted)[label.len()..].to_owned()
    };
    assert_eq!(made("\\ref{sec:in¦tro}", "sec:intro"), "\\ref{sec:intro}");
    assert_eq!(made("\\ref{¦sec:intro}", "sec:end"), "\\ref{sec:end}");
    assert_eq!(made("\\cref{sec:e¦n,sec:intro}", "sec:end"), "\\cref{sec:end,sec:intro}");
    // Nothing closes the name, so what follows is text.
    assert_eq!(made("\\ref{sec:e¦ and more", "sec:end"), "\\ref{sec:end and more");
    assert_eq!(made("\\begin{eq¦uation}\n\\end{equation}", "equation"), "\\begin{equation}\n\\end{equation}");
    assert_eq!(made("\\includegraphics[wid¦th=3cm]{a}", "width"), "\\includegraphics[width=3cm]{a}");
    assert_eq!(made("\\includegraphics[wid¦]{a}", "width"), "\\includegraphics[width=$0]{a}");
    // Inside of a command, people choose.
    assert_eq!(made("\\sub¦sec{A}", "subsection"), "\\subsection{A}");
    let item = &editor.here("completion", "a.tex", "\\sub¦sec{A}")["items"][0]["textEdit"];
    assert_eq!([&item["insert"]["end"]["character"], &item["replace"]["end"]["character"]], [4, 7]);
    assert_eq!(completed(&mut editor, "a.bib", "@misc{a, ti¦tle = {b}}", "title"), "@misc{a, title = {b}}");
}

#[test]
fn a_figure_and_a_table_come_with_what_people_fill_in() {
    let mut editor = Editor::new();
    let figure = "\\begin{figure\\}[tbp]\n\t\\\\centering\n\t\\\\includegraphics[width=\\\\linewidth]{$1}\n\t\\\\caption{$2}\n\t\\\\label{fig:$3}$0\n\\\\end{figure";
    assert_eq!(completed(&mut editor, "a.tex", "\\begin{figu¦", "figure"), format!("{figure}\\}}"));
    assert_eq!(completed(&mut editor, "a.tex", "\\begin{figu¦}", "figure"), format!("{figure}}}"));
    let table = completed(&mut editor, "a.tex", "\\begin{tab¦", "table*");
    assert!(
        table.starts_with("\\begin{table*\\}[tbp]\n\t\\\\centering\n\t\\\\caption{${1}}\n\t\\\\label{tab:$2}\n"),
        "{table}"
    );
    assert!(table.contains("\\\\begin{tabular}{${3:lll}}") && table.ends_with("$0\n\\\\end{table*\\}"), "{table}");
    // Only the name, where an end is there already or the editor has no stops to fill in.
    let closed = "\\begin{figure}\n\\end{figure}";
    assert_eq!(completed(&mut editor, "a.tex", &closed.replacen("gure", "gu¦re", 1), "figure"), closed);
    let mut plain = Editor::with(Value::Null, json!({}));
    assert_eq!(completed(&mut plain, "a.tex", "\\begin{figu¦}", "figure"), "\\begin{figure}");
}

#[test]
fn only_a_name_is_offered_where_only_a_name_belongs() {
    let mut editor = Editor::new();
    let mut made = |text: &str| completed(&mut editor, "a.tex", text, "section");
    for text in [
        "\\renewcommand{\\sec¦}{x}",
        "\\renewcommand\\sec¦",
        "\\let\\old\\sec¦",
        "\\let\\sec¦\\x",
        "\\show\\sec¦",
        "\\ifx\\a\\sec¦",
    ] {
        assert_eq!(made(text), text.replace("sec¦", "section"));
    }
    for text in ["\\newcommand{\\a}{\\sec¦}", "\\newcommand\\a{\\sec¦}", "\\def\\a{}\\sec¦"] {
        assert_eq!(made(text), text.replace("sec¦", "section{${1:title}}"), "{text}");
    }
}

#[test]
fn what_people_use_most_comes_first() {
    let mut editor = Editor::new();
    editor.install();
    let head = "\\documentclass{article}\\usepackage{amsmath,graphicx}\\begin{document}\n";
    for (text, wanted) in [
        ("\\documentclass{¦}", &["article", "report", "book"][..]),
        ("\\begin{¦}", &["itemize", "enumerate", "figure"]),
        ("\\begin{it¦}", &["itemize"]),
        ("\\sec¦", &["section"]),
        ("\\inc¦", &["includegraphics", "include"]),
        ("\\frac¦", &["frac"]),
    ] {
        let answer = editor.here("completion", "a.tex", &format!("{head}{text}"));
        let found: Vec<&str> = labels_of(&answer).into_iter().filter(|name| *name != "document").collect();
        assert_eq!(found[..wanted.len()], *wanted, "{text}");
    }
}

#[test]
fn labels_and_terms_are_found_by_what_they_are_about() {
    let mut editor = Editor::new();
    let head = "\\section{Motivation of it}\\label{s:1}\\begin{figure}\\caption{A nice Plot}\\label{f:1}\\end{figure}\n\
        \\newacronym{lsp}{LSP}{Language Server Protocol}\\newglossaryentry{tex}{name={\\TeX}, description={A program, for text}}\n\
        \\longnewglossaryentry{long}{name=Long}{More text}\\acro{ctan}[CTAN]{Archive Network}\\DeclareAcronym{pdf}{\n  short = PDF,\n  long = Document Format}\n";
    let mut ask = |text: &str| {
        let answer = editor.here("completion", "a.tex", &format!("{head}{text}"));
        labels_of(&answer).join(" ")
    };
    assert_eq!(ask("\\ref{Motiv¦}"), "s:1");
    assert_eq!(ask("\\ref{plot¦}"), "f:1");
    assert_eq!(ask("\\gls{Protocol¦}"), "lsp");
    let mut hover = |name: &str| {
        let shown = editor.here("hover", "a.tex", &format!("{head}\\gls{{{name}¦}}"));
        shown["contents"]["value"].as_str().unwrap().to_owned()
    };
    assert_eq!(hover("lsp"), "`lsp` — LSP, Language Server Protocol");
    assert_eq!(hover("tex"), "`tex` — TeX, A program, for text");
    assert_eq!(hover("long"), "`long` — Long, More text");
    assert_eq!(hover("ctan"), "`ctan` — CTAN, Archive Network");
    assert_eq!(hover("pdf"), "`pdf` — PDF, Document Format");
}

#[test]
fn completion_knows_more_places() {
    let mut editor = Editor::new();
    editor.open("own.sty", "\\ProvidesPackage{own}\\DeclareOption{wide}{}\\DeclareOption{narrow}{}\\ProcessOptions");
    let head = "\\documentclass{article}\\usepackage{tikz,xcolor,siunitx,listings,own}\\newcounter{mine}\\newtheorem{lemma}{Lemma}\n\
        \\definecolor{brick}{HTML}{AA0000}\\colorlet{dim}{brick!50}\\lstdefinelanguage{mylang}{}\\lstdefinestyle{plain}{}\\DeclareSIUnit\\parsec{pc}\n\
        \\label{here}\\begin{document}\n";
    for (text, wanted) in [
        ("\\hyperref[he¦]{a}", "here"),
        ("\\AtBeginEnvironment{lem¦}{x}", "lemma"),
        ("\\renewenvironment{lem¦}{x}{y}", "lemma"),
        ("\\PassOptionsToPackage{x}{ow¦}", "own"),
        ("\\theoremstyle{def¦}", "definition"),
        ("\\rowcolors{1}{bri¦}{white}", "brick"),
        ("\\newgeometry{marg¦}", "margin"),
        ("\\lstset{language=myl¦}", "mylang"),
        ("\\lstset{language=Pyt¦}", "Python"),
        ("\\begin{lstlisting}[style=pl¦]", "plain"),
        ("\\begin{minted}{pyth¦}", "python"),
        ("\\draw[thi¦]", "thick"),
        ("\\node[draw, line wi¦]", "line width"),
        ("\\node[fill=red!20!bri¦]", "brick"),
        ("\\draw[bri¦]", "brick"),
        ("\\tikzset{ultra th¦}", "ultra thick"),
        ("\\textcolor{red!50!b¦}{a}", "blue"),
        ("\\textcolor{di¦}{a}", "dim"),
        ("\\usepackage[wi¦]{own}", "wide"),
        ("\\SI{3}{\\met¦}", "metre"),
        ("\\qty{3}{\\kilo\\pars¦}", "parsec"),
        ("\\setcounter{mi¦}{1}", "mine"),
        ("\\arabic{lem¦}", "lemma"),
        ("\\numberwithin{equation}{sec¦}", "section"),
        ("\\newtheorem{b}[lem¦]{B}", "lemma"),
    ] {
        let answer = editor.here("completion", "a.tex", &format!("{head}{text}"));
        assert!(labels_of(&answer).contains(&wanted), "{text}: {:?}", labels_of(&answer));
    }
    // A mix keeps its first color.
    let made = completed(&mut editor, "b.tex", "\\textcolor{red!50!b¦}{a}", "blue");
    assert_eq!(made, "\\textcolor{red!50!blue}{a}");
}

#[test]
fn a_bibliography_has_the_fields_of_its_program() {
    let fields = |head: &str| {
        let mut editor = Editor::new();
        editor
            .open("a.tex", &format!("\\documentclass{{article}}{head}\\begin{{document}}\\cite{{a}}\\end{{document}}"));
        let answer = editor.here("completion", "refs.bib", "@article{a, ¦}");
        let names = labels_of(&answer)[..8].join(" ");
        assert!(!names.contains('|'), "{names}");
        let kind = editor.here("completion", "refs.bib", "@artic¦");
        (names, kind["items"][0]["textEdit"]["newText"].as_str().unwrap().to_owned())
    };
    let (names, snippet) = fields("\\bibliography{refs}\\bibliographystyle{plain}");
    assert!(names.contains("journal ") && names.contains("year") && !names.contains("date"), "{names}");
    assert_eq!(snippet, "article{$1,\n\tauthor = {$2},\n\ttitle = {$3},\n\tjournal = {$4},\n\tyear = {$5},\n}");
    let (names, snippet) = fields("\\usepackage{biblatex}\\addbibresource{refs.bib}");
    assert!(names.contains("journaltitle") && names.contains("date"), "{names}");
    assert!(snippet.contains("journaltitle = {$4},\n\tdate"), "{snippet}");
}

#[test]
fn a_chapter_loads_packages_in_the_main_file() {
    let mut editor = Editor::new();
    editor.install();
    let main = "\\documentclass{article}\n\\usepackage{xcolor}\n\\begin{document}\n\\input{ch}\n\\end{document}\n";
    editor.open("main.tex", main);
    editor.open("ch.tex", "\\toprule\n");
    let found = editor.about("diagnostic", "ch.tex", json!({}));
    let found = &found["items"][0];
    assert!(found["message"].as_str().unwrap().contains("booktabs"), "{found}");
    let actions =
        editor.about("codeAction", "ch.tex", json!({"range": found["range"], "context": {"diagnostics": []}}));
    let load = actions.as_array().unwrap().iter().find(|action| action["title"].as_str().unwrap().contains("booktabs"));
    let edits = &load.expect("a way to load it")["edit"]["changes"][uri("main.tex")];
    assert_eq!(apply(main, edits), main.replace("{xcolor}\n", "{xcolor}\n\\usepackage{booktabs}\n"));
    // A class cannot be loaded like that.
    editor.open("ch.tex", "\\frametitle{a}\n");
    let found = editor.about("diagnostic", "ch.tex", json!({}));
    assert!(found["items"][0]["message"].as_str().unwrap().contains("class `beamer`"), "{found}");
}

#[test]
fn names_in_a_bibliography_lead_somewhere() {
    let mut editor = Editor::new();
    let bib = "@string{acm = {ACM Press}}\n@book{proc, title={P}, publisher=acm}\n@inbook{part, crossref={proc}, publisher = acm}\n";
    editor.open("refs.bib", bib);
    let mut at = |method: &str, line: u32, column: u32, mut more: Value| {
        more["position"] = json!({"line": line, "character": column});
        editor.about(method, "refs.bib", more)
    };
    assert_eq!(at("hover", 1, 34, json!({}))["contents"]["value"], "`acm` = ACM Press");
    assert_eq!(at("definition", 1, 34, json!({}))[0]["range"]["start"]["line"], 0);
    assert_eq!(at("references", 1, 34, json!({"context": {"includeDeclaration": true}})).as_array().unwrap().len(), 3);
    let edits = at("rename", 2, 24, json!({"newName": "whole"}));
    let made = apply(bib, &edits["changes"][uri("refs.bib")]);
    assert_eq!(made, bib.replace("proc", "whole"));
}

#[test]
fn a_counter_is_a_name() {
    let mut editor = Editor::new();
    let text = "\\newcounter{steps}\\setcounter{steps}{1}\\stepcounter{steps}\\arabic{steps}\\thesteps\n";
    editor.open("a.tex", text);
    let at = json!({"line": 0, "character": 14});
    let edits = editor.about("rename", "a.tex", json!({"position": at, "newName": "turns"}));
    assert_eq!(apply(text, &edits["changes"][uri("a.tex")]), text.replace("steps", "turns"));
}

#[test]
fn every_command_follows_its_file() {
    let mut editor = Editor::new();
    let text = "\\includeonly{ch/a,ch/b}\\include{ch/a}\\import{ch/}{a}\\lstinputlisting{ch/x.py}\\includepdf{ch/p}\\graphicspath{{ch/}}\n";
    editor.open("main.tex", text);
    editor.open("ch/a.tex", "a");
    editor.open("ch/b.tex", "b");
    for path in ["ch/x.py", "ch/p.pdf"] {
        editor.ask("tex-ls/registerFile", json!({"uri": uri(path)}));
    }
    let mut moved = |from: &str, to: &str| {
        let files = json!({"files": [{"oldUri": uri(from), "newUri": uri(to)}]});
        let edits = editor.ask("workspace/willRenameFiles", files);
        apply(text, &edits["changes"][uri("main.tex")])
    };
    assert_eq!(moved("ch/a.tex", "ch/c.tex"), text.replace("ch/a", "ch/c").replace("{a}", "{c}"));
    assert_eq!(moved("ch/x.py", "ch/y.py"), text.replace("x.py", "y.py"));
    assert_eq!(moved("ch", "parts"), text.replace("ch/", "parts/"));
}

#[test]
fn a_selection_grows_by_whole_commands() {
    let mut editor = Editor::new();
    let (text, position) = cursor("\\frac{¦b}{c} d\n");
    editor.open("a.tex", &text);
    let mut shown = Vec::new();
    let answer = editor.about("selectionRange", "a.tex", json!({"positions": [position]}));
    let mut range = &answer[0];
    while !range.is_null() {
        let column = |side: &str| range["range"][side]["character"].as_u64().unwrap() as usize;
        shown.push(if range["range"]["end"]["line"] == 0 { &text[column("start")..column("end")] } else { "all" });
        range = &range["parent"];
    }
    assert_eq!(shown, ["b", "{b}", "\\frac{b}{c}", "\\frac{b}{c} d", "all"]);

    // Each position has an answer, even where nothing can be selected.
    editor.open("empty.tex", "");
    let start = json!({"line": 0, "character": 0});
    let nothing = json!({"range": {"start": start, "end": start}});
    let answer = editor.about("selectionRange", "empty.tex", json!({"positions": [start, start]}));
    assert_eq!(answer, json!([nothing, nothing]));
    let wrong = json!({"textDocument": {"uri": uri("a.tex")}, "positions": [start, {}]});
    assert!(editor.try_ask("textDocument/selectionRange", wrong).is_err());
}

#[test]
fn an_editor_that_sorts_by_itself_keeps_the_order() {
    let mut editor = Editor::new();
    let head = "\\documentclass{article}\n\\begin{document}\n";
    for (typed, first) in
        [("\\cit¦", "cite"), ("$\\alp¦", "alpha"), ("\\sec¦", "section"), ("\\usepackage{amsm¦", "amsmath")]
    {
        let found = editor.here("completion", "main.tex", &format!("{head}{typed}"));
        assert_eq!(labels_of(&found)[0], first);
        let word = typed.trim_end_matches('¦').rsplit(['\\', '{']).next().unwrap();
        for item in found["items"].as_array().unwrap() {
            // What starts with the typed text, and is more than it, fits equally well.
            let text = item["filterText"].as_str().or(item["label"].as_str()).unwrap();
            assert!(text.starts_with(word) && text != word, "{typed}: {item}");
        }
    }
}

#[test]
fn a_completion_goes_on_in_an_argument_that_has_some() {
    let client = |more: Value| json!({"textDocument": {"completion": {"completionItem": {"snippetSupport": true}}}, "experimental": more});
    let head = "\\documentclass{article}\n\\newcommand{\\figref}[1]{\\ref{fig:#1}}\n\\begin{document}\n";
    let item = |more: Value, name: &str| {
        let mut editor = Editor::with(Value::Null, client(more));
        let found = editor.here("completion", "main.tex", &format!("{head}\\{name}¦"));
        let items = found["items"].as_array().unwrap();
        let item = items.iter().find(|item| item["label"] == name).unwrap();
        (item["textEdit"]["newText"].as_str().unwrap().to_owned(), item["command"]["command"].clone())
    };
    for (name, new) in [
        ("cite", "cite{$1}"),
        ("figref", "figref{$1}"),
        ("begin", "begin{$1}"),
        ("textcolor", "textcolor{$1}{${2:text}}"),
    ] {
        assert_eq!(
            item(json!({"texSuggestArguments": true}), name),
            (new.to_owned(), json!("editor.action.triggerSuggest"))
        );
    }
    // There is nothing to choose from, or nobody who would open a list.
    assert_eq!(item(json!({"texSuggestArguments": true}), "section"), ("section{${1:title}}".to_owned(), Value::Null));
    assert_eq!(item(json!({}), "cite"), ("cite{${1:keys}}".to_owned(), Value::Null));
}

#[test]
fn a_new_line_goes_on_with_the_list() {
    let mut editor = Editor::new();
    for (text, wanted) in [
        // The next item, and with a label if the last one has one.
        (
            "\\begin{itemize}\n  \\item a\n  ¦\n\\end{itemize}\n",
            "\\begin{itemize}\n  \\item a\n  \\item \n\\end{itemize}\n",
        ),
        (
            "\\begin{description}\n\\item[a] b\n¦\n\\end{description}\n",
            "\\begin{description}\n\\item[a] b\n\\item[\n\\end{description}\n",
        ),
        // An item without a text ends the list, except for the first.
        (
            "\\begin{itemize}\n  \\item a\n  \\item\n  ¦\n\\end{itemize}\n",
            "\\begin{itemize}\n  \\item a\n  \n\\end{itemize}\n",
        ),
        ("\\begin{itemize}\n  \\item\n  ¦\n\\end{itemize}\n", ""),
        // An item goes on, or is cut in two.
        ("\\begin{itemize}\n  \\item a\n  ¦\n  b\n\\end{itemize}\n", ""),
        ("\\begin{itemize}\n  \\item a\n  ¦b\n\\end{itemize}\n", ""),
        ("\\begin{itemize}\n  \\item a\n  b\n  ¦\n\\end{itemize}\n", ""),
        // No list, or a line that is no item.
        ("\\begin{center}\n  a\n  ¦\n\\end{center}\n", ""),
        ("\\begin{verbatim}\n\\item a\n¦\n\\end{verbatim}\n", ""),
        ("\\begin{itemize}\n  \\item a % b\n  ¦\n\\end{itemize}\n", ""),
        ("\\begin{itemize}\n  \\itemsep a\n  ¦\n\\end{itemize}\n", ""),
        // An environment that begins gets its end.
        ("\\begin{center}\n  ¦\nx\n", "\\begin{center}\n  \n\\end{center}\nx\n"),
        ("  \\begin{itemize}\n    ¦\n  x\n", "  \\begin{itemize}\n    \\item \n  \\end{itemize}\n  x\n"),
        ("\\begin{center}\n  ¦\n\\end{center}\n", ""),
    ] {
        let (plain, position) = cursor(text);
        editor.open("main.tex", &plain);
        let more = json!({"position": position, "ch": "\n", "options": {"tabSize": 2, "insertSpaces": true}});
        let edits = editor.about("onTypeFormatting", "main.tex", more);
        assert_eq!(apply(&plain, &edits), if wanted.is_empty() { &plain } else { wanted }, "{text}");
    }
}
