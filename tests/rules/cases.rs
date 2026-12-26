//! A mistake for each rule, its fix, and texts that only look like it. The
//! reference in `docs` is made from them.

/// What is around the text of a document.
pub const HEAD: &str = "\\documentclass{article}\\begin{document}\n";
pub const TAIL: &str = "\n\\end{document}";

/// Rule, text with the mistake, text after the fix or nothing if there is none,
/// and texts without the mistake.
pub type Case = (&'static str, &'static str, &'static str, &'static [&'static str]);

#[rustfmt::skip]
const TEXTS: &[Case] = &[
    ("parse", "\\begin{a}\\end{b}", "\\begin{a}\\end{a}", &["\\begin{a}\\end{a}"]),
    ("missing-file", "\\input{gone}", "", &["\\IfFileExists{gone}{\\input{gone}}{}"]),
    ("unknown-package", "\\usepackage{amsmth}", "\\usepackage{amsmath}", &["\\usepackage{amsmath,own}"]),
    ("duplicate-label", "\\label{a}\\label{a}", "", &["\\label{a}\\label{b}"]),
    ("undefined-ref", "\\label{chapter}\\ref{chaptre}", "\\label{chapter}\\ref{chapter}", &["\\label{a}\\ref{a}", "\\ref{LastPage}"]),
    ("unreferenced-label", "\\label{a}", "", &["\\label{a}\\ref{a}"]),
    ("undefined-citation", "\\cite{a}", "", &["\\bibitem{a}\\cite{a}", "\\nocite{*}"]),
    ("undefined-term", "\\newacronym{ab}{A}{b}\\gls{ac}", "", &["\\newacronym{ab}{A}{b}\\gls{ab}", "\\gls{x}"]),
    ("unknown-command", "\\usepackage{amsmath}\\dfarc", "\\usepackage{amsmath}\\dfrac", &["\\usepackage{amsmath}\\dfrac12", "\\usepackage{own}\\mine", "\\csname usepackage\\endcsname{own}\\mine", "\\newcounter{abc}\\theabc", "\\newif\\ifabc\\abctrue", "\\usepackage{amsmath}\\ifEngine\\Enginetrue", "\\usepackage{gone}\\whatever"]),
    ("unknown-environment", "\\begin{itemze}\\item a\\end{itemze}", "\\begin{itemize}\\item a\\end{itemize}", &["\\begin{itemize}\\item a\\end{itemize}", "\\newtheorem{thm}{T}\\begin{thm}\\end{thm}", "\\strangetheorem{thm}\\begin{thm}\\end{thm}", "\\newcommand{\\small}{}\\begin{small}\\end{small}", "\\usepackage{amsmath}\\begin{align*}a\\end{align*}"]),
    ("duplicate-package", "\\usepackage{own}\\usepackage{own}", "", &["\\ifx\\a\\b\\usepackage{own}\\else\\usepackage{own}\\fi"]),
    ("unknown-option", "\\usepackage[b]{own}", "", &["\\usepackage[a]{own}", "\\usepackage[b]{amsmath}"]),
    ("sectioning-level-jump", "\\section{a}\\subsubsection{b}", "", &["\\section{a}\\subsection{b}\\subsubsection{c}\\section{d}"]),
    ("unclosed-math-delimiter", "\\[ \\left( a \\]", "", &["\\[ \\left( a \\right) \\]", "$\\left<\\bar{a}\\right>$"]),
    ("dollar-display-math", "$$a$$", "\\[a\\]", &["$a$$b$"]),
    ("dollar-display-math", "$$a\\eqno(1)$$", "", &["\\[a\\]"]),
    ("obsolete-environment", "\\usepackage{amsmath}\\begin{eqnarray*}a&=&b\\\\&&c\\end{eqnarray*}", "\\usepackage{amsmath}\\begin{align*}a&=b\\\\&c\\end{align*}", &["\\begin{align}a\\end{align}"]),
    ("math-operator-name", "$sin(x)$", "$\\sin(x)$", &["$\\sin(x)$", "$x_{max}$", "$\\text{min}$", "sin"]),
    ("primitive-command", "$a\\sb b$", "$a_ b$", &["\\newcommand{\\sb}{}\\sb"]),
    ("redundant-script-braces", "$a^{2}$", "$a^2$", &["$a^{12}$", "a\\textsuperscript{2}"]),
    ("missing-required-argument", "{\\textbf}", "", &["\\textbf{a}", "\\textbf a", "\\let\\a\\textbf", "\\newcommand{\\a}{\\textbf}", "\\usepackage[font={\\textbf}]{own}"]),
    ("extra-alignment-tab", "\\begin{tabular}{ll}a&\\multicolumn{2}{c}{b}\\end{tabular}", "", &["\\begin{tabular}{ll}\\multicolumn{2}{c}{b}\\\\a&b\\end{tabular}"]),
    ("extra-alignment-tab", "\\begin{tabular}{lp{1cm}}a&b&c\\end{tabular}", "", &["\\begin{tabular}{*{3}{c}}a&b&c\\end{tabular}", "\\begin{tabular}{ll}a&\\begin{tabular}{l}b\\end{tabular}\\\\a&b\\end{tabular}"]),
    ("label-before-caption", "\\begin{figure}\\label{a}\\caption{b}\\end{figure}", "\\begin{figure}\\caption{b}\\label{a}\\end{figure}", &["\\begin{figure}\\caption{b}\\label{a}\\end{figure}"]),
    ("verbatim-trailing-text", "\\begin{verbatim}\na\n\\end{verbatim} b", "", &["\\begin{verbatim}\na\n\\end{verbatim}\nb"]),
    ("blank-line-in-keyval", "\\usepackage[a,\n\n]{own}", "\\usepackage[a,\n]{own}", &["\\usepackage[a,\n]{own}", "\\footnote{a\n\nb}"]),
    ("blank-line-in-keyval", "\\hypersetup{a,\n\nb}", "\\hypersetup{a,\nb}", &["\\hypersetup{a,\nb}", "\\sisetup{a,\n\nb}"]),
    ("blank-line-in-formula", "\\begin{equation}\na\n\n\\end{equation}", "\\begin{equation}\na\n\\end{equation}", &["\\begin{equation}\na\n%\n\\end{equation}", "\\begin{equation}\\mbox{a\n\nb}\\end{equation}"]),
    ("blank-line-in-argument", "\\textbf{a\n\nb}", "", &["\\textbf{a\nb}", "\\mbox{a\n\nb}", "\\textbf{\\parbox{1cm}{a\n\nb}}"]),
    ("deprecated-command", "{\\bf a}", "{\\bfseries a}", &["{\\bfseries a}", "\\newcommand{\\bf}{b}\\bf"]),
    ("makeat-macro", "\\my@name", "", &["\\makeatletter\\my@name\\makeatother", "\\xymatrix@C=1cm{a}"]),
    ("ellipsis", "wait... no", "wait\\dots{} no", &["wait\\dots{} no", "\\verb|...|", "\\foreach \\x in {1,...,5} {\\x}", "\\strange 1,...,5", "Name: ....."]),
    ("ellipsis", "the end.... Next", "the end\\dots. Next", &[]),
    ("straight-quotes", "\"a b\"", "``a b''", &["``a''", "\\usepackage[german]{babel}\"a\"", "\\url{\"a\"}", "\\texttt{\"a\"}", "{\\ttfamily \"a\"}"]),
    ("swallowed-space", "\\LaTeX is", "\\LaTeX{} is", &["\\LaTeX{} is", "\\LaTeX\\ is", "\\LaTeX, is"]),
    ("hard-coded-reference", "See Figure 3.", "", &["See Figure~\\ref{a}\\label{a}", "Table 3 of the book"]),
    ("missing-nonbreaking-space", "Figure \\ref{a}\\label{a}", "Figure~\\ref{a}\\label{a}", &["Figure~\\ref{a}\\label{a}", "$a$ \\ref{a}\\label{a}", "in \\cref{a}\\label{a}"]),
    ("space-before-command", "word \\footnote{a}", "word\\footnote{a}", &["word\\footnote{a}"]),
    ("abbreviation-spacing", "e.g. this", "e.g.\\ this", &["e.g.\\ this", "\\frenchspacing e.g. this"]),
    ("times-variable", "640x200 points", "640$\\times$200 points", &["0x20", "a3x4b"]),
    ("dash-length", "pages 5-10", "pages 5--10", &["pages 5--10", "2020-10-11"]),
    ("inert-suppression", "a % tex-ls skip nothing", "", &["\\cite{a} % tex-ls skip undefined-citation"]),
];

#[rustfmt::skip]
const SOURCES: &[Case] = &[
    ("indented-docstrip-guard", " %<*own>\n%</own>", "", &["%<*own>\n%</own>", " % <a>"]),
    (
        "invalid-macrocode-frame",
        "%    \\begin{macrocode}\n\\a\n%  \\end{macrocode}\n",
        "%    \\begin{macrocode}\n\\a\n%    \\end{macrocode}\n",
        &["%  \\begin{macrocode}\n\\a\n%    \\end{macrocode}\n"],
    ),
];

#[rustfmt::skip]
const BIBLIOGRAPHIES: &[Case] = &[
    ("parse", "@misc{used title={A}}", "@misc{used, title={A}}", &["@misc{used}", "@misc{used,}", "@misc( used , title = {A} , )"]),
    ("parse", "@misc{used, author={A} title={B}}", "@misc{used, author={A}, title={B}}", &["@misc{used, note={a} # \"b\"#jan}", "@misc{used, note=\"a {\"} b\"}"]),
    ("parse", "@misc{used, note={A},, title={B}}", "@misc{used, note={A}, title={B}}", &["@misc{used, note={A,,}, title={B}}"]),
    ("parse", "@misc{used, title={A}, year 2000}", "", &["@misc{used, a.b:c={A}, bdsk-url-1={B}}"]),
    ("parse", "@misc{used, title={A}B}", "", &["@misc{used, title={{A}B}}"]),
    ("parse", "@misc{used, title={A},\n% note={b}\n}", "", &["% @misc{used, note={a}}"]),
    ("parse", "@misc{two words, title={A}}", "", &[]),
    ("parse", "@misc{title={A}}", "", &[]),
    ("duplicate-key", "@misc{used}@misc{Used}", "", &[]),
    ("duplicate-key", "@misc{used}@misc{used}", "", &["@misc{used}@misc{other}"]),
    ("unknown-entry-type", "@arcticle{used, title={a}}", "@article{used, title={a}}", &["@dataset{used}", "@mytype{used}"]),
    ("missing-required-field", "@inbook{used, title={A}, year=1}", "", &["@inbook{used, title={A}, year=1, editor={B}, chapter=2}", "@manual{used, title={A}}"]),
    ("missing-required-field", "@book{used, title={A}, year=1}", "", &["@book{used, title={A}, year=1, editor={B}, publisher={C}}", "@book{used, crossref={used}}"]),
    ("unknown-field", "@misc{used, auhtor={a}}", "@misc{used, author={a}}", &["@misc{used, abstract={a}, my-notes={b}, _author={c}}"]),
    ("empty-field", "@misc{used, note={}, year=1}", "@misc{used, year=1}", &["@misc{used, note={a}}"]),
    ("duplicate-field", "@misc{used, note={a}, note={a}}", "@misc{used, note={a}}", &["@misc{used, note={a}, title={a}}"]),
    ("undefined-string", "@misc{used, month=jam}", "", &["@misc{used, month=jan # \" 1\"}", "@string{jam={J}}@misc{used, month=JAM}"]),
    ("unused-string", "@string{jam={J}}", "", &["@string{jam={J}}@misc{used, note=jam}"]),
    ("undefined-entry", "@misc{used, crossref={gone}}", "", &["@misc{used, crossref={Other}}@misc{other}"]),
    ("unused-entry", "@misc{other}", "", &["@misc{used}"]),
    ("title-capitalization", "@misc{used, title={The DNA test}}", "@misc{used, title={The {DNA} test}}", &["@misc{used, title={The {DNA} Test}}"]),
    ("encoding-hints", "@misc{used, title={é}}", "", &["@misc{used, title={{\\'e}}}"]),
];

#[rustfmt::skip]
const PACKAGES: &[Case] = &[("missing-provides", "\\def\\a{}", "", &["\\ProvidesPackage{own}"])];

/// Every case with its file, and what is around its text there.
pub fn all() -> impl Iterator<Item = (&'static str, [&'static str; 2], &'static Case)> {
    let list = |path: &'static str, around: [&'static str; 2], cases: &'static [Case]| {
        cases.iter().map(move |case| (path, around, case))
    };
    list("/p/main.tex", [HEAD, TAIL], TEXTS)
        .chain(list("/p/own.sty", [""; 2], PACKAGES))
        .chain(list("/p/own.dtx", [""; 2], SOURCES))
        .chain(list("/p/refs.bib", [""; 2], BIBLIOGRAPHIES))
}
