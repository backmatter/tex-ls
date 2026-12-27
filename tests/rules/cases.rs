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
    ("mismatched-environment", "\\begin{a}\\end{b}", "\\begin{a}\\end{a}", &["\\begin{a}\\verb|\\end{b}|\\end{a}", "\\newcommand{\\eb}{\\end{b}}"]),
    ("unclosed-brace", "\\begin{center}\\textbf{a\\end{center}", "", &["\\begin{center}\\textbf{a}\\end{center}"]),
    ("unmatched-brace", "a} b", "", &["{a} b", "a\\} b"]),
    ("unclosed-environment", "\\begin{center}a", "\\begin{center}a\n\\end{center}", &["\\begin{center}a\\end{center}"]),
    ("unclosed-verb", "\\verb|a\n", "", &["\\verb|a|"]),
    ("unclosed-conditional", "\\iffalse a", "", &["\\iffalse a\\fi"]),
    ("only-in-preamble", "\\begin{document}", "", &["\\verb|\\begin{document}|"]),
    ("unclosed-math", "a $x\n\nb", "", &["a $x$\n\nb", "a \\$x\n\nb"]),
    ("file-not-found", "\\input{gone}", "", &["\\IfFileExists{gone}{\\input{gone}}{}"]),
    ("package-not-found", "\\usepackage{amsmth}", "\\usepackage{amsmath}", &["\\usepackage{amsmath,own}"]),
    ("duplicate-label", "\\label{a}\\label{a}", "", &["\\label{a}\\label{b}"]),
    ("undefined-reference", "\\label{chapter}\\ref{chaptre}", "\\label{chapter}\\ref{chapter}", &["\\label{a}\\ref{a}", "\\ref{LastPage}"]),
    ("unreferenced-label", "\\label{a}", "", &["\\label{a}\\ref{a}"]),
    ("undefined-citation", "\\bibitem{knuth}\\cite{knuht}", "\\bibitem{knuth}\\cite{knuth}", &["\\nocite{*}"]),
    ("undefined-citation", "\\cite{a}", "", &[]),
    ("undefined-term", "\\newacronym{html}{A}{b}\\gls{htlm}", "\\newacronym{html}{A}{b}\\gls{html}", &["\\gls{x}"]),
    ("undefined-term", "\\newacronym{ab}{A}{b}\\gls{ac}", "", &[]),
    ("undefined-command", "\\usepackage{amsmath}\\dfarc", "\\usepackage{amsmath}\\dfrac", &["\\usepackage{amsmath}\\dfrac12", "\\makeatletter\\@ifundefined{own}{}{\\mine}", "\\string\\mine", "\\usepackage{own}\\mine", "\\csname usepackage\\endcsname{own}\\mine", "\\newcounter{abc}\\theabc", "\\newif\\ifabc\\abctrue", "\\usepackage{amsmath}\\ifEngine\\Enginetrue", "\\usepackage{gone}\\whatever"]),
    ("undefined-environment", "\\begin{itemze}\\item a\\end{itemze}", "\\begin{itemize}\\item a\\end{itemize}", &["\\newtheorem{thm}{T}\\begin{thm}\\end{thm}", "\\strangetheorem{thm}\\begin{thm}\\end{thm}", "\\newcommand{\\small}{}\\begin{small}\\end{small}", "\\usepackage{amsmath}\\begin{align*}a\\end{align*}"]),
    ("duplicate-package", "\\usepackage{own}\\usepackage{own}", "", &["\\usepackage{own}\\typeout{write \\protect\\usepackage{own}}", "\\ifx\\a\\b\\usepackage{own}\\else\\usepackage{own}\\fi"]),
    ("duplicate-package", "\\usepackage{own,own}", "", &[]),
    ("duplicate-package", "\\newif\\ifabc\\usepackage{own}\\usepackage{own}", "", &["\\newif\\ifabc\\ifabc\\usepackage{own}\\else\\usepackage{own}\\fi"]),
    ("duplicate-package", "\\let\\ifa=\\ifb\\usepackage{own}\\usepackage{own}", "", &["\\let\\a b\\ifx\\a\\b\\usepackage{own}\\else\\usepackage{own}\\fi"]),
    ("duplicate-package", "\\iftoggle{a}{b}{c}\\usepackage{own}\\usepackage{own}", "", &["\\iftoggle{a}%\n  {\\usepackage{own}}%\n  {\\usepackage{own}}", "\\ifabc{\\usepackage{own}}\\else{\\usepackage{own}}\\fi", "\\newcommand{\\a}{\\usepackage{own}}\\newcommand{\\b}{\\usepackage{own}}"]),
    ("duplicate-package", "\\string\\let\\csname1x\\endcsname\\usepackage{own}\\usepackage{own}", "", &[]),
    ("duplicate-package", "\\iffalse a\\fi\\usepackage{own}\\usepackage{own}", "", &["\\iffalse a\\else\\usepackage{own}\\fi\\usepackage{own}"]),
    ("unknown-option", "\\usepackage[b]{own}", "", &["\\usepackage[a]{own}", "\\usepackage[b]{amsmath}"]),
    ("sectioning-level-jump", "\\section{a}\\subsubsection{b}", "", &["\\section{a}\\subsection{b}\\subsubsection{c}\\section{d}"]),
    ("unmatched-delimiter", "\\[ \\left( a \\]", "", &["\\[ \\left( a \\right) \\]", "\\newcommand{\\one}{1}$\\one[a, b)$", "$\\left<\\bar{a}\\right>$"]),
    ("dollar-display-math", "$$a$$", "\\[a\\]", &["$a$$b$"]),
    ("dollar-display-math", "$$a\\eqno(1)$$", "", &["\\[a\\]"]),
    ("obsolete-environment", "\\usepackage{amsmath}\\begin{eqnarray*}a&=&b\\\\&&c\\end{eqnarray*}", "\\usepackage{amsmath}\\begin{align*}a&=b\\\\&c\\end{align*}", &["\\begin{align}a\\end{align}"]),
    ("math-operator-name", "$sin(x)$", "$\\sin(x)$", &["$x_{max}$", "$\\text{min}$", "\\newcommand{\\n}[1]{\\mathrm{#1}}$\\n{max}$", "sin"]),
    ("math-operator-name", "$x≤max(a)$", "$x≤\\max(a)$", &[]),
    ("math-operator-name", "$∑∑log x$", "$∑∑\\log x$", &[]),
    ("primitive-command", "$a\\sb b$", "$a_ b$", &["\\newcommand{\\sb}{}\\sb"]),
    ("redundant-script-braces", "$a^{2}$", "$a^2$", &["$a^{12}$", "a\\textsuperscript{2}"]),
    ("missing-required-argument", "{\\textbf}", "", &["\\textbf{a}", "\\textbf a", "\\usepackage{physics}$\\dv{x}$", "\\let\\a\\textbf", "\\newcommand{\\a}{\\textbf}", "\\usepackage[font={\\textbf}]{own}"]),
    ("too-many-columns", "\\begin{tabular}{ll}a&\\multicolumn{2}{c}{b}\\end{tabular}", "", &["\\begin{tabular}{ll}\\multicolumn{2}{c}{b}\\\\a&b\\end{tabular}"]),
    ("too-many-columns", "\\begin{tabular}{lp{1cm}}a&b&c\\end{tabular}", "", &["\\begin{tabular}{*{3}{c}}a&b&c\\end{tabular}", "\\begin{tabular}{ll}a&\\begin{tabular}{l}b\\end{tabular}\\\\a&b\\end{tabular}"]),
    ("too-many-columns", "\\begin{tabular}{>{$\\{}c<{\\}$}l}a&b&c\\end{tabular}", "", &["\\begin{tabular}{>{$\\{}c<{\\}$}l}a&b\\end{tabular}"]),
    ("too-many-columns", "\\usepackage{amsmath}$\\begin{cases}a&b&c\\end{cases}$", "", &["\\usepackage{amsmath}$\\begin{cases}a&b\\\\c&d\\end{cases}$"]),
    ("too-many-columns", "\\usepackage{amsmath}\\begin{gather}a&b\\end{gather}", "", &["\\usepackage{amsmath}\\begin{gather}\\begin{aligned}a&b\\end{aligned}\\end{gather}"]),
    ("math-outside-math-mode", "my_file", "my\\_file", &["\\label{a_b}", "\\begin{equation}a_b\\end{equation}", "\\foo a_b", "\\newcommand{\\f}[1]{$#1$}\\f{a_b}", "\\texttt{\\url{a_b}}"]),
    ("math-outside-math-mode", "\\'a_1", "\\'a\\_1", &[]),
    ("too-many-columns", "\\begin{eqnarray}a&b&c&d\\end{eqnarray}", "", &["\\begin{eqnarray}a&=&c\\\\&&d\\end{eqnarray}"]),
    ("math-outside-math-mode", "of x_{12} and", "of $x_{12}$ and", &["\\char`_"]),
    ("misplaced-ampersand", "Q&A", "Q\\&A", &["\\begin{tabular}{ll}a&b\\end{tabular}"]),
    ("misplaced-ampersand", "\\[a &= b\\]", "", &["\\usepackage{amsmath}\\[\\begin{aligned}a &= b\\end{aligned}\\]", "$\\matrix{a&b}$"]),
    ("misplaced-parameter", "No. #1", "No. \\#1", &["\\newcommand{\\f}[1]{#1}\\f{a}"]),
    ("math-outside-math-mode", "The \\alpha_1 is", "The $\\alpha_1$ is", &["\\ensuremath{\\alpha}", "\\newcommand{\\alpha}{a}\\alpha", "\\ldots"]),
    ("math-outside-math-mode", "\\frac{1}{2}", "", &["$\\frac{1}{2}$"]),
    ("math-outside-math-mode", "\\begin{array}{l}a\\end{array}", "", &["$\\begin{array}{l}a\\end{array}$"]),
    ("missing-left-brace", "$e^\\sqrt[3]{x}$", "$e^{\\sqrt[3]{x}}$", &["$e^{\\sqrt{x}}$", "$e^\\mathbf{x}$", "$e^\\frac12$", "$e^\\alpha$", "\\renewcommand{\\hat}[1]{{#1}}$e^\\hat{x}$"]),
    ("missing-left-brace", "\\usepackage{amsmath}$e^\\dfrac12x$", "\\usepackage{amsmath}$e^{\\dfrac12}x$", &[]),
    ("missing-left-brace", "$x_\\max$", "$x_{\\max}$", &[]),
    ("missing-left-brace", "$x_\\bar xy$", "$x_{\\bar x}y$", &[]),
    ("missing-left-brace", "$e^\\left(x\\right)$", "", &["$e^{\\left(x\\right)}$"]),
    ("double-script", "$a^b^c$", "", &["$a^{b^c}$", "${a^b}^c$", "$a^b_c$", "$a'^b$", "$a^b{}^c$"]),
    ("double-script", "$a^\\mathbf{x}^c$", "", &["$a^\\mathbf{x}_c$", "$a^{\\frac12}{}^c$"]),
    ("too-many-columns", "\\usepackage{amsmath}$\\substack{a&b}$", "", &["\\usepackage{amsmath}$\\substack{a\\\\b}$"]),
    ("double-script", "$a^2'$", "", &["$a'^2$"]),
    ("math-mode-mismatch", "\\begin{equation}$a$\\end{equation}", "", &["\\begin{equation}\\mbox{$a$}\\end{equation}"]),
    ("math-mode-mismatch", "\\[\\begin{equation}a\\end{equation}\\]", "", &["\\usepackage{amsmath}\\begin{gather}\\begin{align}a\\end{align}\\end{gather}"]),
    ("missing-item", "\\begin{itemize}a\\item b\\end{itemize}", "", &["\\begin{itemize}\\setlength{\\itemsep}{0pt}\\item b\\end{itemize}", "\\begin{itemize}\\own\\end{itemize}"]),
    ("missing-item", "\\begin{enumerate}\\end{enumerate}", "", &["\\begin{enumerate}\\item\\end{enumerate}", "\\begin{enumerate}\\input{a}\\end{enumerate}"]),
    ("missing-item", "\\item a", "", &["\\begin{quote}\\item a\\end{quote}"]),
    ("caption-outside-float", "\\begin{center}\\caption{a}\\end{center}", "", &["\\begin{figure}\\caption{a}\\end{figure}", "\\captionsetup{type=figure}\\caption{a}", "\\usepackage{caption}\\captionof{table}{a}"]),
    ("verb-in-argument", "\\footnote{\\verb|a|}", "", &["{\\bfseries\\verb|a|}", "\\begin{minipage}{1cm}\\verb|a|\\end{minipage}"]),
    ("unknown-column-type", "\\begin{tabular}{lz}a&b\\end{tabular}", "", &["\\newcolumntype{z}{l}\\begin{tabular}{lz}a&b\\end{tabular}", "\\begin{tabular}{l@{ z }l}a&b\\end{tabular}", "\\begin{tabular}{\\own}a&b\\end{tabular}"]),
    ("misplaced-table-command", "\\begin{tabular}{l}a\\hline b\\end{tabular}", "\\begin{tabular}{l}a \\\\\\hline b\\end{tabular}", &["\\begin{tabular}{l}\\hline a\\\\[2pt] \\hline b\\end{tabular}", "\\begin{tabular}{l}a\\own\\hline b\\end{tabular}"]),
    ("no-line-to-end", "a\n\n\\\\ b", "", &["a \\\\\n b", "a \\\\ \\\\ b", "\\begin{tabular}{l}a\\\\ \\\\ b\\end{tabular}"]),
    ("no-line-to-end", "\\section{a}\\\\ b", "", &["\\begin{center}{a}\\\\ b\\end{center}"]),
    ("label-before-caption", "\\begin{figure}\\label{a}\\caption{b}\\end{figure}", "\\begin{figure}\\caption{b}\\label{a}\\end{figure}", &["\\begin{figure}\\caption{a}\\label{a}\\caption{b}\\label{b}\\end{figure}", "\\begin{enumerate}\\item a\\label{a}\\item b\\end{enumerate}"]),
    ("label-before-caption", "\\begin{enumerate}\\label{a}\\item b\\end{enumerate}", "\\begin{enumerate}\\item \\label{a} b\\end{enumerate}", &[]),
    ("label-before-caption", "\\begin{enumerate}\\label{a}\\item$x$\\end{enumerate}", "\\begin{enumerate}\\item \\label{a}$x$\\end{enumerate}", &[]),
    ("label-before-caption", "\\begin{enumerate}\\label{a}\\item[a]é\\end{enumerate}", "\\begin{enumerate}\\item[a] \\label{a}é\\end{enumerate}", &[]),
    ("verbatim-trailing-text", "\\usepackage{verbatim}\\begin{verbatim}\na\n\\end{verbatim} b", "", &["\\usepackage{verbatim}\\begin{verbatim}\na\n\\end{verbatim}\nb", "\\begin{verbatim}\na\n\\end{verbatim} b"]),
    ("blank-line-in-keyval", "\\usepackage[a,\n\n]{own}", "\\usepackage[a,\n]{own}", &["\\footnote{a\n\nb}"]),
    ("blank-line-in-keyval", "\\hypersetup{a,\n\nb}", "\\hypersetup{a,\nb}", &["\\sisetup{a,\n\nb}"]),
    ("blank-line-in-formula", "\\begin{equation}\na\n\n\\end{equation}", "\\begin{equation}\na\n\\end{equation}", &["\\begin{equation}\na\n%\n\\end{equation}", "\\begin{equation}\\mbox{a\n\nb}\\end{equation}"]),
    ("blank-line-in-argument", "\\textbf{a\n\nb}", "", &["\\textbf{a\nb}", "\\mbox{a\n\nb}", "\\textbf{\\parbox{1cm}{a\n\nb}}"]),
    ("deprecated-command", "{\\bf a}", "{\\bfseries a}", &["\\newcommand{\\bf}{b}\\bf"]),
    ("makeat-macro", "\\my@name", "", &["\\makeatletter\\my@name\\makeatother", "\\xymatrix@C=1cm{a}"]),
    ("ellipsis", "wait... no", "wait\\dots{} no", &["\\verb|...|", "\\texttt{f(x, ...)}", "\\foreach \\x in {1,...,5} {\\x}", "\\strange 1,...,5", "Name: .....", "extra(where=...)", "Interrupted(...)"]),
    ("ellipsis", "the end.... Next", "the end\\dots. Next", &[]),
    ("straight-quotes", "\"a b\"", "``a b''", &["``a''", "\\usepackage[german]{babel}\"a\"", "\\url{\"a\"}", "\\texttt{\"a\"}", "{\\ttfamily \"a\"}"]),
    ("swallowed-space", "\\LaTeX is", "\\LaTeX{} is", &["\\LaTeX\\ is", "\\LaTeX, is"]),
    ("hard-coded-reference", "See Figure 3.", "", &["See Figure~\\ref{a}\\label{a}", "Table 3 of the book"]),
    ("missing-nonbreaking-space", "Figure \\ref{a}\\label{a}", "Figure~\\ref{a}\\label{a}", &["$a$ \\ref{a}\\label{a}", "in \\cref{a}\\label{a}"]),
    ("space-before-command", "word \\footnote{a}", "word\\footnote{a}", &["word \\textbf{a}", "word\n\n\\footnote{a}"]),
    ("space-before-command", "word \\index{a} word", "word\\index{a} word", &[]),
    ("space-before-command", "word \\index{a}word", "", &[]),
    ("abbreviation-spacing", "e.g. this", "e.g.\\ this", &["\\frenchspacing e.g. this"]),
    ("times-variable", "640x200 points", "640$\\times$200 points", &["0x20", "a3x4b"]),
    ("dash-length", "pages 5-10", "pages 5--10", &["2020-10-11"]),
    ("unbraced-script", "$x^10$", "$x^{10}$", &["$x^1$", "$x_1^2$", "$\\log_23$", "\\newcommand{\\f}[1]{#1}$\\f{x^10}$"]),
    ("unbraced-script", "$10^-3$", "$10^{-3}$", &["$10^-$"]),
    ("quote-direction", "''word''", "``word''", &["`a'", "$f''$", "the students' books and the '90s"]),
    ("quote-direction", "a 'word' b", "a `word' b", &["\\usepackage[german]{babel}a 'word' b", "\\texttt{'a'}"]),
    ("unmatched-bracket", "one (two", "", &["one (two)", "a) one", "(one $a)$", "\\newcommand{\\f}{)}(a\\f", "\\begin{itemize}\\item 1) a\\end{itemize}"]),
    ("space-before-punctuation", "one , two", "one, two", &["the \\verb|a| .tex file", "a ... b", "\\usepackage[french]{babel}\\frenchspacing oui !"]),
    ("space-before-punctuation", "( one)", "(one)", &[]),
    ("space-beside-tie", "in Section ~\\ref{a}\\label{a}", "in Section~\\ref{a}\\label{a}", &["\\\\ ~ \\\\"]),
    ("punctuation-in-formula", "for $a,$ we", "for $a$, we", &["$a, b$ we", "\\[a,\\]"]),
    ("punctuation-after-display", "\\[a\\].", "\\[a.\\]", &["\\[a\\] b.", "$a$."]),
    ("punctuation-after-display", "\\begin{equation}\na\n\\end{equation}, b", "\\begin{equation}\na,\n\\end{equation} b", &[]),
    ("dotted-letter", "$\\bar{i}$", "$\\bar{\\imath}$", &["$\\bar{k}$"]),
    ("swallowed-space", "\\newcommand{\\name}{\\textsc{Tool}}\\name is", "\\newcommand{\\name}{\\textsc{Tool}}\\name{} is", &["\\newcommand{\\name}{Tool\\xspace}\\name is", "\\newcommand{\\name}{\\itshape}\\name is", "\\newcommand{\\name}[1]{a}\\name is"]),
    ("inert-suppression", "a % tex-ls skip nothing", "", &["\\cite{a} % tex-ls skip undefined-citation"]),
];

#[rustfmt::skip]
const DOCUMENTS: &[Case] = &[
    ("class-not-found", "\\documentclass{artcle}\\begin{document}\\end{document}", "\\documentclass{article}\\begin{document}\\end{document}", &["% \\documentclass{artcle}\n\\documentclass{article}\\begin{document}\\end{document}", "\\IfFileExists{artcle.cls}{\\documentclass{artcle}}{\\documentclass{article}}\\begin{document}\\end{document}"]),
    ("unknown-column-type", "\\documentclass{article}\n\\begin{document}\n\\begin{tabular}{m{1cm}}a\\end{tabular}\n\\end{document}", "\\documentclass{article}\n\\usepackage{array}\n\\begin{document}\n\\begin{tabular}{m{1cm}}a\\end{tabular}\n\\end{document}", &[]),
];

/// A chapter with another one beside it, and the main file in the folder above.
#[rustfmt::skip]
const CHAPTERS: &[Case] = &[
    ("file-not-found", "% chapters/one.tex\n\\input{two}", "% chapters/one.tex\n\\input{chapters/two}", &[]),
];

/// A presentation.
pub const SLIDES: [&str; 2] = ["\\documentclass{beamer}\\begin{document}\n", "\n\\end{document}"];

#[rustfmt::skip]
const FRAMES: &[Case] = &[
    ("verb-in-argument", "\\begin{frame}{a}\n\\verb|a|\n\\end{frame}", "\\begin{frame}[fragile]{a}\n\\verb|a|\n\\end{frame}", &["\\begin{frame}<1->[t,fragile]\n\\verb|a|\n\\end{frame}"]),
    ("verb-in-argument", "\\begin{frame}[fragile]\n\\verb|a|\\end{frame}", "\\begin{frame}[fragile]\n\\verb|a|\n\\end{frame}", &["\\begin{frame}\na\\end{frame}"]),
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
    ("broken-entry", "@misc{used title={A}}", "@misc{used, title={A}}", &["@misc{used}", "@misc{used,}", "@misc( used , title = {A} , )"]),
    ("broken-entry", "@misc{used, author={A} title={B}}", "@misc{used, author={A}, title={B}}", &["@misc{used, note={a} # \"b\"#jan}", "@misc{used, note=\"a {\"} b\"}"]),
    ("broken-entry", "@misc{used, note={A},, title={B}}", "@misc{used, note={A}, title={B}}", &["@misc{used, note={A,,}, title={B}}"]),
    ("broken-entry", "@misc{used, title={A}, year 2000}", "", &["@misc{used, a.b:c={A}, bdsk-url-1={B}}"]),
    ("broken-entry", "@misc{used, title={A}B}", "", &["@misc{used, title={{A}B}}"]),
    ("broken-entry", "@misc{used, title={A},\n% note={b}\n}", "", &["% @misc{used, note={a}}"]),
    ("broken-entry", "@misc{two words, title={A}}", "", &[]),
    ("broken-entry", "@misc{title={A}}", "", &[]),
    ("duplicate-entry", "@misc{used}@misc{Used}", "", &[]),
    ("duplicate-entry", "@misc{used}@misc{used}", "", &["@misc{used}@misc{other}"]),
    ("unknown-entry-type", "@arcticle{used, title={a}}", "@article{used, title={a}}", &["@dataset{used}", "@mytype{used}"]),
    ("missing-required-field", "@inbook{used, title={A}, year=1}", "", &["@inbook{used, title={A}, year=1, editor={B}, chapter=2}", "@manual{used, title={A}}"]),
    ("missing-required-field", "@book{used, title={A}, year=1}", "", &["@book{used, title={A}, year=1, editor={B}, publisher={C}}", "@book{used, crossref={used}}"]),
    ("unknown-field", "@misc{used, auhtor={a}}", "@misc{used, author={a}}", &["@misc{used, abstract={a}, my-notes={b}, _author={c}}"]),
    ("empty-field", "@misc{used, note={}, year=1}", "@misc{used, year=1}", &["@misc{used, note={a}}"]),
    ("duplicate-field", "@misc{used, note={a}, note={a}}", "@misc{used, note={a}}", &["@misc{used, note={a}, title={a}}"]),
    ("undefined-string", "@misc{used, month=jam}", "", &["@misc{used, month=jan # \" 1\"}", "@string{jam={J}}@misc{used, month=JAM}"]),
    ("unused-string", "@string{jam={J}}", "", &["@string{jam={J}}@misc{used, note=jam}"]),
    ("undefined-entry", "@misc{used, crossref={gone}}", "", &["@misc{used, crossref={Other}}@misc{other}"]),
    ("undefined-entry", "@misc{used, crossref={ab2}}@misc{ab1}", "", &["@misc{used, crossref={AB1}}@misc{ab1}", "@misc{used, crossref={Smith2020a}}@misc{smith2020b}@misc{smith2020a}"]),
    ("unused-entry", "@misc{other}", "", &["@misc{used}"]),
    ("unused-entry", "@misc{other, crossref={used}}", "", &["@misc{used, CrossRef={other}}@misc{other}"]),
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
        .chain(list("/p/main.tex", [""; 2], DOCUMENTS))
        .chain(list("/p/chapters/one.tex", [""; 2], CHAPTERS))
        .chain(list("/p/main.tex", SLIDES, FRAMES))
        .chain(list("/p/own.sty", [""; 2], PACKAGES))
        .chain(list("/p/own.dtx", [""; 2], SOURCES))
        .chain(list("/p/refs.bib", [""; 2], BIBLIOGRAPHIES))
}
