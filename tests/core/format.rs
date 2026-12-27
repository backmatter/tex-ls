use std::path::{Path, PathBuf};
use texls::config::Config;
use texls::format::Part;
use texls::project::{FileKind, Project, scan_file};

fn edited(path: &str, text: &str, config: &str, part: &Part) -> Result<String, String> {
    let mut project = Project::new(vec![PathBuf::from("/p")]);
    project.install(None);
    let mut config = Config::parse(config, PathBuf::from("/p"));
    config.source = PathBuf::from("/p/tex-ls.toml");
    project.configure(Path::new("/p"), Some(config));
    let path = Path::new(path);
    let scan = scan_file(text, FileKind::of(path).unwrap(), project.wrappers());
    project.set(path, text.to_owned(), scan, None);
    project.join();
    let id = project.id(path).unwrap();
    Ok(texls::text::apply(text, &project.format(id, None, part)?))
}

/// Formats a text, and checks that doing it again changes nothing.
#[track_caller]
fn becomes(text: &str, config: &str, wanted: &str) {
    let once = edited("/p/a.tex", text, config, &Part::All).unwrap();
    assert_eq!(once, wanted);
    assert_eq!(edited("/p/a.tex", &once, config, &Part::All).unwrap(), wanted, "a second pass");
}

#[test]
fn environments_items_and_groups_are_indented() {
    becomes(
        "\\section{One} Text   starts. \\begin{itemize} \\item one\ntwo \\item[x] three\n\\begin{center}\nfour\n\\end{center}\n\\end{itemize}\n\n\n\n{\\small\nfive\n}\n",
        "",
        "\\section{One}\nText starts.\n\\begin{itemize}\n  \\item one\n        two\n  \\item[x] three\n        \\begin{center}\n          four\n        \\end{center}\n\\end{itemize}\n\n{\\small\n  five\n}\n",
    );
    becomes(
        "\\begin{itemize}\n\\item one\ntwo\n\\end{itemize}\n",
        "[format]\nindent-width = 4\nitem-indent = \"none\"\n",
        "\\begin{itemize}\n    \\item one\n    two\n\\end{itemize}\n",
    );
}

#[test]
fn no_blank_appears_where_it_would_print() {
    // The missing blanks matter to TeX, and so do the ones after `%`.
    let text = "word\\begin{center}a\\end{center}word\\footnote{%\n  note}%\nword\n";
    let out = edited("/p/a.tex", text, "[format]\nwrap = \"reflow\"\n", &Part::All).unwrap();
    let squeezed = |text: &str| text.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(squeezed(&out), squeezed(text));
    assert!(out.contains("word\\begin{center}a\\end{center}word\\footnote{%\n"), "{out}");
}

#[test]
fn what_tex_reads_as_it_is_stays() {
    let text = "\\begin{verbatim}\n  a   b\n     c\n\\end{verbatim}\n\\verb|a   b| and\n% tex-ls-format off\na    b\n% tex-ls-format on\n";
    becomes(text, "", text);
    // A program keeps its shape and moves as a whole.
    becomes(
        "\\begin{center}\n\\begin{tikzpicture}\n      \\draw (0,0)\n         -- (1,1);\n\\end{tikzpicture}\n\\end{center}\n",
        "",
        "\\begin{center}\n  \\begin{tikzpicture}\n    \\draw (0,0)\n       -- (1,1);\n  \\end{tikzpicture}\n\\end{center}\n",
    );
}

#[test]
fn a_backslash_at_the_end_of_a_line_makes_no_empty_line() {
    for wrap in ["preserve", "reflow", "stable", "sentence", "semantic"] {
        let config = format!("[format]\nwrap = \"{wrap}\"\nline-width = 30\n");
        let text = "word word word word end \\\n  \\foo{figs/a-long-name.eps} x\n";
        becomes(text, &config, text);
        let text = "word \\\n\nword\n";
        becomes(text, &config, text);
    }
}

#[test]
fn a_line_that_wrapping_makes_is_the_same_the_next_time() {
    // `\own{..}` gets a line of its own, and the next run keeps it there.
    let text = "The estimate of the terms from one to two is the lemma proved in \\own{first}{second} with the other lemmas of this part and more of them.\n";
    for (wrap, width) in ["stable", "reflow"].into_iter().flat_map(|wrap| (20..60).map(move |width| (wrap, width))) {
        let config = format!("[format]\nwrap = \"{wrap}\"\nline-width = {width}\n");
        let once = edited("/p/a.tex", text, &config, &Part::All).unwrap();
        assert_eq!(edited("/p/a.tex", &once, &config, &Part::All).unwrap(), once, "{wrap} {width}");
    }
    let config = "[format]\nwrap = \"reflow\"\nline-width = 40\n";
    let text = "where {\\small\\begin{equation}a\n=b\n+c\n+ddddddddd\n+eeeeeeee\n\\end{equation}}\n";
    let once = edited("/p/a.tex", text, config, &Part::All).unwrap();
    assert_eq!(edited("/p/a.tex", &once, config, &Part::All).unwrap(), once);
}

#[test]
fn tables_line_up_if_they_fit() {
    becomes(
        "\\begin{tabular}{ll} \\hline\na&b\\\\ \\hline\nccc & d \\\\[2pt]\n\\multicolumn{2}{c}{long} \\\\\n\\end{tabular}\n",
        "",
        "\\begin{tabular}{ll}\n  \\hline\n  a   & b \\\\ \\hline\n  ccc & d \\\\[2pt]\n  \\multicolumn{2}{c}{long} \\\\\n\\end{tabular}\n",
    );
    becomes(
        "\\begin{align}\na&=b\\\\\nccc&=d+e\n\\end{align}\n",
        "",
        "\\begin{align}\n  a   &=b   \\\\\n  ccc &=d+e\n\\end{align}\n",
    );
    // A row that gets a line of its own can start with an empty cell.
    becomes("\\begin{align*}a&=b\\\\&c\\end{align*}\n", "", "\\begin{align*}\n  a &=b \\\\\n    &c\\end{align*}\n");
    // What follows a wide title lines up, if that fits.
    let table = |width: usize| {
        let title = "T".repeat(width);
        format!(
            "\\begin{{tabular}}{{lll}}\n  \\multicolumn{{2}}{{c}}{{{title}}} & x  \\\\\n  a & {} & yy \\\\\n\\end{{tabular}}\n",
            format_args!("{:<1$}", "b", width + 16)
        )
    };
    becomes(&table(20).replace("               ", ""), "", &table(20));
    becomes(&table(20), "", &table(20));
    let long = format!(
        "\\begin{{tabular}}{{lll}}\n  \\multicolumn{{2}}{{c}}{{{}}} & x \\\\\n  a & b & y \\\\\n\\end{{tabular}}\n",
        "T".repeat(75)
    );
    becomes(&long, "", &long);
    let wide = format!("\\begin{{tabular}}{{ll}}\n  a & {} \\\\\n  bbbb & c \\\\\n\\end{{tabular}}\n", "x".repeat(90));
    becomes(&wide, "", &wide);
}

#[test]
fn text_is_wrapped_in_the_way_that_was_asked_for() {
    let text = "One two three four. Five six\nseven, e.g. eight nine. Ten eleven\n\\cite{a} twelve.\n";
    let mode = |name: &str| format!("[format]\nwrap = \"{name}\"\nline-width = 30\n");
    becomes(text, &mode("preserve"), text);
    becomes(
        text,
        &mode("reflow"),
        "One two three four. Five six\nseven, e.g. eight nine. Ten\neleven \\cite{a} twelve.\n",
    );
    becomes(
        text,
        &mode("sentence"),
        "One two three four.\nFive six seven, e.g. eight nine.\nTen eleven \\cite{a} twelve.\n",
    );
    becomes(
        text,
        &mode("semantic"),
        "One two three four.\nFive six\nseven, e.g. eight nine.\nTen eleven\n\\cite{a} twelve.\n",
    );
    // Lines that fit stay, so that a small edit gives a small change.
    let steady = "One two three four five\nsix seven eight nine ten\neleven twelve.\n";
    becomes(steady, &mode("stable"), steady);
    becomes(
        "Das gilt z.B. Hier nicht. Ende\n",
        "[format]\nwrap = \"sentence\"\nlang = \"de\"\n",
        "Das gilt z.B. Hier nicht.\nEnde\n",
    );
    becomes(
        "Read Abk. Two is one. End\n",
        "[format]\nwrap = \"sentence\"\n[format.no-break-abbreviations]\ndefault = [\"Abk.\"]\n",
        "Read Abk. Two is one.\nEnd\n",
    );
    // `\citep` belongs to the sentence before it, and `\cite` to where it is.
    becomes(
        "One.\n\\citep{a} Two. \\cite{b} three.\n\\cite{c} four.\n",
        &mode("sentence"),
        "One. \\citep{a} Two. \\cite{b} three.\n\\cite{c} four.\n",
    );
    // A line with nothing but commands is no text.
    becomes("\\maketitle\n\\noindent\nWord\nword\n", &mode("reflow"), "\\maketitle\n\\noindent\nWord word\n");
    // Code within a line is a part of the text.
    let code = "a\n\\lstinline[b=c]|d| \\lstinline{e}\nf\n";
    becomes(code, &mode("reflow"), "a \\lstinline[b=c]|d|\n\\lstinline{e} f\n");
}

#[test]
fn long_formulas_break_before_a_relation() {
    let settings = |math: &str| format!("[format]\nline-width = 30\nwrap = \"reflow\"\nmath-wrap = \"{math}\"\n");
    let text = "\\begin{equation}\na = b + c\n+ dddddddddd + eeeeeeeeee\n+ f\n\\end{equation}\n";
    becomes(
        text,
        &settings("preserve"),
        "\\begin{equation}\n  a = b + c\n  + dddddddddd + eeeeeeeeee\n  + f\n\\end{equation}\n",
    );
    becomes(
        text,
        &settings("break"),
        "\\begin{equation}\n  a = b + c + dddddddddd\n  + eeeeeeeeee + f\n\\end{equation}\n",
    );
    becomes(
        text,
        &settings("single-line"),
        "\\begin{equation}\n  a = b + c + dddddddddd + eeeeeeeeee + f\n\\end{equation}\n",
    );
}

#[test]
fn line_ends_follow_the_file_or_the_settings() {
    becomes("a  b\r\nc\r\n", "", "a b\r\nc\r\n");
    becomes("a  b\r\nc", "[format]\nline-ending = \"lf\"\n", "a b\nc\n");
    becomes(
        "a\n\\begin{verbatim}\nb\n\\end{verbatim}\n",
        "[format]\nline-ending = \"crlf\"\n",
        "a\r\n\\begin{verbatim}\r\nb\r\n\\end{verbatim}\r\n",
    );
}

#[test]
fn only_the_wanted_lines_change() {
    let text = "a  b\nc  d\ne  f\n";
    assert_eq!(edited("/p/a.tex", text, "", &Part::Lines(vec![(6, 8)])).unwrap(), "a  b\nc d\ne  f\n");
    let typed = "\\begin{center}\n  a  b\n    \\end{center}\n";
    assert_eq!(edited("/p/a.tex", typed, "", &Part::Indent(38)).unwrap(), "\\begin{center}\n  a  b\n\\end{center}\n");
}

#[test]
fn broken_files_are_left_alone() {
    for text in ["\\begin{center}\na  b\n", "a  {b\n", "a  $b\n\nc\n"] {
        let error = edited("/p/a.tex", text, "", &Part::All).unwrap_err();
        assert!(error.starts_with("line "), "{error}");
    }
}

#[test]
fn entries_have_one_field_in_each_line() {
    let text = "@Article{b,Title={B\n  c},\nYEAR=2000}\n@string{x = \"y\"}\nA note.\n@book{a, title = {A},}\n";
    let wanted = "@article{b,\n  title = {B\n           c},\n  year  = 2000\n}\n@string{x = \"y\"}\nA note.\n@book{a,\n  title = {A},\n}\n";
    let once = edited("/p/a.bib", text, "", &Part::All).unwrap();
    assert_eq!(once, wanted);
    assert_eq!(edited("/p/a.bib", &once, "", &Part::All).unwrap(), wanted);
    // Only blanks change, also around a comma that should not be there.
    assert_eq!(edited("/p/a.bib", "@string{ ,x={y}}\n", "", &Part::All).unwrap(), "@string{,x = {y}}\n");
    // The blanks behind an entry that is not closed do not grow.
    let open = "@string{x = {y}\n\n@book{a,\n  title = {A},\n}\n";
    assert_eq!(edited("/p/a.bib", open, "", &Part::All).unwrap(), open);
}

#[test]
fn a_length_behind_a_row_belongs_to_its_end() {
    becomes(
        "\\begin{tabular}{ll}\na & b \\\\[2pt] ccc&d\\\\*[1em]\n[e]&f\n\\end{tabular}\n",
        "",
        "\\begin{tabular}{ll}\n  a   & b \\\\[2pt]\n  ccc & d \\\\*[1em]\n  [e] & f\n\\end{tabular}\n",
    );
    becomes("Street\\\\[1ex] City \\\\ [a]\n", "", "Street\\\\[1ex]\nCity \\\\\n[a]\n");
    // Every row has its line if one has.
    becomes(
        "\\[ f=\\begin{cases}1&x>0\\\\\n-1&x<0\\end{cases}\\]\n",
        "",
        "\\[\n  f=\\begin{cases}\n    1  &x>0 \\\\\n    -1 &x<0\\end{cases}\\]\n",
    );
}

#[test]
fn lists_within_a_line_stay_there() {
    let text = "{\\begin{itemize}\\item a \\item b \\end{itemize}}\n";
    becomes(text, "", text);
    let table = format!("\\begin{{tabular}}{{l}}\n  {}\\end{{tabular}}\n", text.replace('\n', " \\\\\n"));
    becomes(&table, "", &table);
}

#[test]
fn sentences_end_where_the_language_ends_them() {
    let one = |config: &str, text: &str, wanted: &str| {
        becomes(text, &format!("[format]\nwrap = \"sentence\"\n{config}"), wanted);
    };
    one("", "One. \\\\ Two, e. g. three. Four\n", "One. \\\\\nTwo, e. g. three.\nFour\n");
    let text = "Am 3. Oktober ist z. B. etwas. Und i. d. R. nicht. Ende u. U. hier\n";
    one("lang = \"de\"", text, "Am 3. Oktober ist z. B. etwas.\nUnd i. d. R. nicht.\nEnde u. U. hier\n");
    let german = "\\documentclass{article}\n\\usepackage[english, ngerman]{babel}\n\\begin{document}\n";
    one(
        "",
        &format!("{german}Am 3. Oktober usw. Hier\n\\end{{document}}\n"),
        &format!("{german}Am 3. Oktober usw. Hier\n\\end{{document}}\n"),
    );
    let other = german.replace("english, ngerman", "main=english, ngerman");
    one("", &format!("{other}At 3. Then\n\\end{{document}}\n"), &format!("{other}At 3.\nThen\n\\end{{document}}\n"));
}

#[test]
fn a_title_and_an_author_have_their_own_lines() {
    let text = "\\title{One}\n\\author{Two}\n\\frametitle{Three}\n\\framesubtitle{Four}\ntext\n";
    for wrap in ["reflow", "sentence", "semantic", "stable"] {
        becomes(text, &format!("[format]\nwrap = \"{wrap}\"\n"), text);
    }
}
