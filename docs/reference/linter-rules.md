# Rules for LaTeX

What `tex-ls check` and the editor report in documents, packages and their
sources. Bibliographies have [their own rules](bib-linter-rules.md).

[Settings](configuration.md#lint) turn rules on and off, and
[comments](../guide/linting.md#comments) do so for a part of a file.
`tex-ls check --fix` applies the fixes marked as safe. They keep the printed
document as it is, or make it what was certainly meant. `--unsafe-fixes`
applies the others as well.

| Rule | Severity | Default | Fix |
| --- | --- | --- | --- |
| [`unclosed-brace`](#unclosed-brace) | error | on |  |
| [`unmatched-brace`](#unmatched-brace) | error | on |  |
| [`mismatched-environment`](#mismatched-environment) | error | on | unsafe |
| [`unclosed-environment`](#unclosed-environment) | error | on | unsafe |
| [`unclosed-verb`](#unclosed-verb) | error | on |  |
| [`unclosed-conditional`](#unclosed-conditional) | error | on |  |
| [`only-in-preamble`](#only-in-preamble) | error | on |  |
| [`file-not-found`](#file-not-found) | error | on | unsafe |
| [`package-not-found`](#package-not-found) | warning | on | unsafe |
| [`class-not-found`](#class-not-found) | warning | on | unsafe |
| [`duplicate-label`](#duplicate-label) | warning | on |  |
| [`undefined-reference`](#undefined-reference) | warning | on | unsafe |
| [`unreferenced-label`](#unreferenced-label) | hint | off |  |
| [`undefined-citation`](#undefined-citation) | warning | on | unsafe |
| [`undefined-term`](#undefined-term) | warning | on | unsafe |
| [`undefined-command`](#undefined-command) | warning | on | unsafe |
| [`undefined-environment`](#undefined-environment) | warning | on | unsafe |
| [`duplicate-package`](#duplicate-package) | warning | on |  |
| [`unknown-option`](#unknown-option) | warning | on |  |
| [`sectioning-level-jump`](#sectioning-level-jump) | information | on |  |
| [`unclosed-math`](#unclosed-math) | error | on |  |
| [`unmatched-delimiter`](#unmatched-delimiter) | error | on |  |
| [`dollar-display-math`](#dollar-display-math) | information | on | safe |
| [`obsolete-environment`](#obsolete-environment) | information | on | unsafe |
| [`math-operator-name`](#math-operator-name) | warning | on | unsafe |
| [`primitive-command`](#primitive-command) | information | on | safe |
| [`redundant-script-braces`](#redundant-script-braces) | hint | off | safe |
| [`missing-required-argument`](#missing-required-argument) | warning | on |  |
| [`too-many-columns`](#too-many-columns) | error | on |  |
| [`math-outside-math-mode`](#math-outside-math-mode) | error | on | unsafe |
| [`misplaced-ampersand`](#misplaced-ampersand) | error | on | unsafe |
| [`misplaced-parameter`](#misplaced-parameter) | error | on | unsafe |
| [`missing-left-brace`](#missing-left-brace) | error | on | safe, unsafe |
| [`double-script`](#double-script) | error | on |  |
| [`math-mode-mismatch`](#math-mode-mismatch) | error | on |  |
| [`missing-item`](#missing-item) | error | on |  |
| [`caption-outside-float`](#caption-outside-float) | error | on |  |
| [`verb-in-argument`](#verb-in-argument) | error | on | safe |
| [`unknown-column-type`](#unknown-column-type) | error | on | safe |
| [`misplaced-table-command`](#misplaced-table-command) | error | on | safe |
| [`no-line-to-end`](#no-line-to-end) | error | on |  |
| [`label-before-caption`](#label-before-caption) | warning | on | unsafe |
| [`verbatim-trailing-text`](#verbatim-trailing-text) | warning | on |  |
| [`blank-line-in-keyval`](#blank-line-in-keyval) | error | on | safe |
| [`blank-line-in-formula`](#blank-line-in-formula) | error | on | safe |
| [`blank-line-in-argument`](#blank-line-in-argument) | error | on |  |
| [`deprecated-command`](#deprecated-command) | information | on | unsafe |
| [`makeat-macro`](#makeat-macro) | warning | on |  |
| [`indented-docstrip-guard`](#indented-docstrip-guard) | warning | on |  |
| [`invalid-macrocode-frame`](#invalid-macrocode-frame) | error | on | safe |
| [`missing-provides`](#missing-provides) | hint | on |  |
| [`ellipsis`](#ellipsis) | information | on | safe |
| [`straight-quotes`](#straight-quotes) | information | on | unsafe |
| [`swallowed-space`](#swallowed-space) | warning | on | unsafe |
| [`hard-coded-reference`](#hard-coded-reference) | information | on |  |
| [`missing-nonbreaking-space`](#missing-nonbreaking-space) | hint | on | unsafe |
| [`space-before-command`](#space-before-command) | hint | on | unsafe |
| [`abbreviation-spacing`](#abbreviation-spacing) | hint | on | unsafe |
| [`times-variable`](#times-variable) | hint | on | unsafe |
| [`dash-length`](#dash-length) | hint | off | unsafe |
| [`unbraced-script`](#unbraced-script) | warning | on | unsafe |
| [`quote-direction`](#quote-direction) | information | on | unsafe |
| [`unmatched-bracket`](#unmatched-bracket) | information | on |  |
| [`space-before-punctuation`](#space-before-punctuation) | information | on | unsafe |
| [`space-beside-tie`](#space-beside-tie) | hint | on | unsafe |
| [`punctuation-in-formula`](#punctuation-in-formula) | hint | on | unsafe |
| [`punctuation-after-display`](#punctuation-after-display) | warning | on | unsafe |
| [`dotted-letter`](#dotted-letter) | hint | off | unsafe |
| [`inert-suppression`](#inert-suppression) | warning | on |  |

## `unclosed-brace`

A `{` without its `}`.

```tex
\begin{center}\textbf{a\end{center}
```

> error: a `{` has no matching `}`\
> help: add the missing `}`

Nothing is reported for:

```tex
\begin{center}\textbf{a}\end{center}
```

## `unmatched-brace`

A `}` that closes nothing.

```tex
a} b
```

> error: this `}` closes nothing\
> help: remove the `}`, or add the missing `{`

Nothing is reported for:

```tex
{a} b

a\} b
```

## `mismatched-environment`

An `\end` that does not belong to what is open.

```tex
\begin{a}\end{b}
```

> error: the environment `a` ends with `\end{b}`\
> help: write `\end{a}` here, or add the missing `\begin` or `\end` between them

The fix, which is not safe, makes this of it:

```tex
\begin{a}\end{a}
```

Nothing is reported for:

```tex
\begin{a}\verb|\end{b}|\end{a}

\newcommand{\eb}{\end{b}}
```

## `unclosed-environment`

A `\begin` without its `\end`.

```tex
\begin{center}a
```

> error: the environment `center` is never closed\
> help: add `\end{center}`

The fix, which is not safe, makes this of it:

```tex
\begin{center}a
\end{center}
```

Nothing is reported for:

```tex
\begin{center}a\end{center}
```

## `unclosed-verb`

`\verb` that does not end on its line.

```tex
\verb|a
```

> error: `\verb` does not end on its line\
> help: write a second `|` behind the text

Nothing is reported for:

```tex
\verb|a|
```

## `unclosed-conditional`

`\iffalse` without `\fi`.

```tex
\iffalse a
```

> error: `\iffalse` has no matching `\fi`, so TeX skips the rest of the file\
> help: add the missing `\fi`

Nothing is reported for:

```tex
\iffalse a\fi
```

## `only-in-preamble`

A second `\begin{document}`.

```tex
\begin{document}
```

> error: the document has begun already\
> help: remove this `\begin{document}`

Nothing is reported for:

```tex
\verb|\begin{document}|
```

## `file-not-found`

A file, such as a chapter or a picture, that does not exist or that is not where TeX looks for it.

```tex
\input{gone}
```

> error: there is no file `gone`

Nothing is reported for:

```tex
\IfFileExists{gone}{\input{gone}}{}
```

This is reported as well:

```tex
% chapters/one.tex
\input{two}
```

> error: there is no file `two` in the folder of `main.tex`\
> help: TeX looks in the folder of the main file, and this one is in the folder of the chapter

The fix, which is not safe, makes this of it:

```tex
% chapters/one.tex
\input{chapters/two}
```

## `package-not-found`

A package that is neither in the project nor installed.

```tex
\usepackage{amsmth}
```

> warning: there is no package `amsmth`\
> help: did you mean `amsmath`?

The fix, which is not safe, makes this of it:

```tex
\usepackage{amsmath}
```

Nothing is reported for:

```tex
\usepackage{amsmath,own}
```

## `class-not-found`

A document class that is neither in the project nor installed.

```tex
\documentclass{artcle}\begin{document}\end{document}
```

> warning: there is no document class `artcle`\
> help: did you mean `article`?

The fix, which is not safe, makes this of it:

```tex
\documentclass{article}\begin{document}\end{document}
```

Nothing is reported for:

```tex
% \documentclass{artcle}
\documentclass{article}\begin{document}\end{document}

\IfFileExists{artcle.cls}{\documentclass{artcle}}{\documentclass{article}}\begin{document}\end{document}
```

## `duplicate-label`

A label that is defined more than once in a document.

```tex
\label{a}\label{a}
```

> warning: two labels have the name `a`\
> help: give one of them another name; references lead to the last one

Nothing is reported for:

```tex
\label{a}\label{b}
```

## `undefined-reference`

A reference to a label that no document with this file defines.

```tex
\label{chapter}\ref{chaptre}
```

> warning: there is no label `chaptre`\
> help: did you mean `chapter`?

The fix, which is not safe, makes this of it:

```tex
\label{chapter}\ref{chapter}
```

Nothing is reported for:

```tex
\label{a}\ref{a}

\ref{LastPage}
```

## `unreferenced-label`

A label that nothing refers to.

```tex
\label{a}
```

> hint: nothing refers to `a`

Nothing is reported for:

```tex
\label{a}\ref{a}
```

## `undefined-citation`

A citation of a key that no bibliography of the document has.

```tex
\bibitem{knuth}\cite{knuht}
```

> warning: the bibliography has no entry `knuht`\
> help: did you mean `knuth`?

The fix, which is not safe, makes this of it:

```tex
\bibitem{knuth}\cite{knuth}
```

Nothing is reported for:

```tex
\nocite{*}
```

## `undefined-term`

A term or acronym that is used and not defined.

```tex
\newacronym{html}{A}{b}\gls{htlm}
```

> warning: there is no term `htlm`\
> help: did you mean `html`?

The fix, which is not safe, makes this of it:

```tex
\newacronym{html}{A}{b}\gls{html}
```

Nothing is reported for:

```tex
\gls{x}
```

## `undefined-command`

A command that neither the project, LaTeX nor a loaded package has. Silent if one of the packages cannot be read.

```tex
\usepackage{amsmath}\dfarc
```

> warning: `\dfarc` is not defined\
> help: did you mean `\dfrac`?

The fix, which is not safe, makes this of it:

```tex
\usepackage{amsmath}\dfrac
```

Nothing is reported for:

```tex
\usepackage{amsmath}\dfrac12

\makeatletter\@ifundefined{own}{}{\mine}

\string\mine

\usepackage{own}\mine

\csname usepackage\endcsname{own}\mine

\newcounter{abc}\theabc

\newif\ifabc\abctrue

\usepackage{amsmath}\ifEngine\Enginetrue

\usepackage{gone}\whatever
```

## `undefined-environment`

An environment that neither the project, LaTeX nor a loaded package has. Silent if one of the packages cannot be read.

```tex
\begin{itemze}\item a\end{itemze}
```

> warning: there is no environment `itemze`\
> help: did you mean `itemize`?

The fix, which is not safe, makes this of it:

```tex
\begin{itemize}\item a\end{itemize}
```

Nothing is reported for:

```tex
\newtheorem{thm}{T}\begin{thm}\end{thm}

\strangetheorem{thm}\begin{thm}\end{thm}

\newcommand{\small}{}\begin{small}\end{small}

\usepackage{amsmath}\begin{align*}a\end{align*}
```

## `duplicate-package`

A package that one file loads twice.

```tex
\usepackage{own}\usepackage{own}
```

> warning: `own` is loaded twice

Nothing is reported for:

```tex
\usepackage{own}\typeout{write \protect\usepackage{own}}

\ifx\a\b\usepackage{own}\else\usepackage{own}\fi
```

## `unknown-option`

An option that a package of this project does not declare.

```tex
\usepackage[b]{own}
```

> warning: the package `own` has no option `b`

Nothing is reported for:

```tex
\usepackage[a]{own}

\usepackage[b]{amsmath}
```

## `sectioning-level-jump`

A heading that skips a level, such as a subsubsection right below a section.

```tex
\section{a}\subsubsection{b}
```

> information: `\subsubsection` right below `\section` skips a level

Nothing is reported for:

```tex
\section{a}\subsection{b}\subsubsection{c}\section{d}
```

## `unclosed-math`

`$`, `\[` or `\(` without its other half.

```tex
a $x

b
```

> error: a formula begins, but does not end\
> help: close the formula in the same paragraph, or write `\$` for a dollar sign

Nothing is reported for:

```tex
a $x$

b

a \$x

b
```

## `unmatched-delimiter`

`\left` without `\right`, or the other way round.

```tex
\[ \left( a \]
```

> error: this `\left` has no `\right`\
> help: use `\right.` if nothing should show

Nothing is reported for:

```tex
\[ \left( a \right) \]

\newcommand{\one}{1}$\one[a, b)$

$\left<\bar{a}\right>$
```

## `dollar-display-math`

`$$` instead of `\[`: the space around it is wrong and `fleqn` does not work.

```tex
$$a$$
```

> information: `$$` is plain TeX; use `\[` and `\]`

The fix makes this of it:

```tex
\[a\]
```

Nothing is reported for:

```tex
$a$$b$
```

## `obsolete-environment`

`eqnarray` instead of `align`: its spacing is wrong.

```tex
\usepackage{amsmath}\begin{eqnarray*}a&=&b\\&&c\end{eqnarray*}
```

> information: `eqnarray*` has wrong spacing; use `align*` of `amsmath`

The fix, which is not safe, makes this of it:

```tex
\usepackage{amsmath}\begin{align*}a&=b\\&c\end{align*}
```

Nothing is reported for:

```tex
\begin{align}a\end{align}
```

## `math-operator-name`

`sin` instead of `\sin` in a formula, which prints s times i times n.

```tex
$sin(x)$
```

> warning: `sin` prints as a product of letters; use `\sin`

The fix, which is not safe, makes this of it:

```tex
$\sin(x)$
```

Nothing is reported for:

```tex
$x_{max}$

$\text{min}$

\newcommand{\n}[1]{\mathrm{#1}}$\n{max}$

sin
```

## `primitive-command`

Commands of plain TeX that LaTeX replaces, such as `\over`.

```tex
$a\sb b$
```

> information: `\sb` is a command of plain TeX; use `_`

The fix makes this of it:

```tex
$a_ b$
```

Nothing is reported for:

```tex
\newcommand{\sb}{}\sb
```

## `redundant-script-braces`

Braces around a single character in `x^{2}`.

```tex
$a^{2}$
```

> hint: `2` needs no braces

The fix makes this of it:

```tex
$a^2$
```

Nothing is reported for:

```tex
$a^{12}$

a\textsuperscript{2}
```

## `missing-required-argument`

A command without one of its arguments.

```tex
{\textbf}
```

> warning: `\textbf` needs its argument `{text}`

Nothing is reported for:

```tex
\textbf{a}

\textbf a

\usepackage{physics}$\dv{x}$

\let\a\textbf

\newcommand{\a}{\textbf}

\usepackage[font={\textbf}]{own}
```

## `too-many-columns`

A row of a table, `cases` or a matrix with more cells than there are columns.

```tex
\begin{tabular}{ll}a&\multicolumn{2}{c}{b}\end{tabular}
```

> error: this row has more cells than the table has columns, which are 2\
> help: remove an `&`, add a column where the table begins, or end the row before with `\\`

Nothing is reported for:

```tex
\begin{tabular}{ll}\multicolumn{2}{c}{b}\\a&b\end{tabular}
```

## `math-outside-math-mode`

`_`, `^` or a command such as `\alpha` outside of a formula, which stops TeX.

```tex
my_file
```

> error: `_` only works in a formula\
> help: write `\_` for the character itself

The fix, which is not safe, makes this of it:

```tex
my\_file
```

Nothing is reported for:

```tex
\label{a_b}

\begin{equation}a_b\end{equation}

\foo a_b

\newcommand{\f}[1]{$#1$}\f{a_b}

\texttt{\url{a_b}}
```

## `misplaced-ampersand`

`&` outside of a table, which stops TeX.

```tex
Q&A
```

> error: `&` only works in a table or a matrix\
> help: write `\&` for the character itself

The fix, which is not safe, makes this of it:

```tex
Q\&A
```

Nothing is reported for:

```tex
\begin{tabular}{ll}a&b\end{tabular}
```

## `misplaced-parameter`

`#` outside of a definition, which stops TeX.

```tex
No. #1
```

> error: `#` only works in the definition of a command\
> help: write `\#` for the character itself

The fix, which is not safe, makes this of it:

```tex
No. \#1
```

Nothing is reported for:

```tex
\newcommand{\f}[1]{#1}\f{a}
```

## `missing-left-brace`

A script such as `e^\sqrt{x}` without braces, which stops TeX because it takes only the first part of `\sqrt`.

```tex
$e^\sqrt[3]{x}$
```

> error: the script behind `^` starts with `\sqrt` and has no braces\
> help: write `^{\sqrt[3]{x}}`

The fix makes this of it:

```tex
$e^{\sqrt[3]{x}}$
```

Nothing is reported for:

```tex
$e^{\sqrt{x}}$

$e^\mathbf{x}$

$e^\frac12$

$e^\alpha$

\renewcommand{\hat}[1]{{#1}}$e^\hat{x}$
```

## `double-script`

`a^b^c` or `a_b_c`, which stops TeX because it can mean two things.

```tex
$a^b^c$
```

> error: two superscripts follow the same symbol\
> help: use braces to say what belongs together: `x^{a^b}` or `{x^a}^b`

Nothing is reported for:

```tex
$a^{b^c}$

${a^b}^c$

$a^b_c$

$a'^b$

$a^b{}^c$
```

## `math-mode-mismatch`

A formula that starts inside of another one, such as `$` in `equation`.

```tex
\begin{equation}$a$\end{equation}
```

> error: `$` stands in `equation`, which is a formula already\
> help: remove it, or end `equation` before it

Nothing is reported for:

```tex
\begin{equation}\mbox{$a$}\end{equation}
```

## `missing-item`

A list without `\item`, text before the first one, or an `\item` outside of a list.

```tex
\begin{itemize}a\item b\end{itemize}
```

> error: the `itemize` has something before its first `\item`\
> help: begin each entry with `\item`

Nothing is reported for:

```tex
\begin{itemize}\setlength{\itemsep}{0pt}\item b\end{itemize}

\begin{itemize}\own\end{itemize}
```

## `caption-outside-float`

A `\caption` outside of `figure`, `table` and their relatives.

```tex
\begin{center}\caption{a}\end{center}
```

> error: `\caption` needs a figure or a table\
> help: put it into `\begin{figure}...\end{figure}`, or use `\captionof{figure}{...}` of the package `caption`

Nothing is reported for:

```tex
\begin{figure}\caption{a}\end{figure}

\captionsetup{type=figure}\caption{a}

\usepackage{caption}\captionof{table}{a}
```

## `verb-in-argument`

`\verb` or a listing in a footnote, a heading or a frame that is not `fragile`.

```tex
\footnote{\verb|a|}
```

> error: `\verb` cannot stand in the argument of `\footnote`

Nothing is reported for:

```tex
{\bfseries\verb|a|}

\begin{minipage}{1cm}\verb|a|\end{minipage}
```

This is reported as well:

```tex
\begin{frame}{a}
\verb|a|
\end{frame}
```

> error: `\verb` cannot stand in a frame without the option `fragile`

The fix makes this of it:

```tex
\begin{frame}[fragile]{a}
\verb|a|
\end{frame}
```

Nothing is reported for:

```tex
\begin{frame}<1->[t,fragile]
\verb|a|
\end{frame}
```

## `unknown-column-type`

A letter in the columns of a table that is no type of column, or needs the package `array`.

```tex
\begin{tabular}{lz}a&b\end{tabular}
```

> error: there is no column type `z`\
> help: the usual types are `l`, `c`, `r` and `p{3cm}`

Nothing is reported for:

```tex
\newcolumntype{z}{l}\begin{tabular}{lz}a&b\end{tabular}

\begin{tabular}{l@{ z }l}a&b\end{tabular}

\begin{tabular}{\own}a&b\end{tabular}
```

This is reported as well:

```tex
\documentclass{article}
\begin{document}
\begin{tabular}{m{1cm}}a\end{tabular}
\end{document}
```

> error: there is no column type `m`\
> help: the package `array` defines it: add `\usepackage{array}`

The fix makes this of it:

```tex
\documentclass{article}
\usepackage{array}
\begin{document}
\begin{tabular}{m{1cm}}a\end{tabular}
\end{document}
```

## `misplaced-table-command`

`\hline` or `\midrule` inside of a row, because `\\` is missing before it.

```tex
\begin{tabular}{l}a\hline b\end{tabular}
```

> error: `\hline` must come directly after the end of a row\
> help: end the row before with `\\`

The fix makes this of it:

```tex
\begin{tabular}{l}a \\\hline b\end{tabular}
```

Nothing is reported for:

```tex
\begin{tabular}{l}\hline a\\[2pt] \hline b\end{tabular}

\begin{tabular}{l}a\own\hline b\end{tabular}
```

## `no-line-to-end`

`\\` where no line has started, such as after an empty line.

```tex
a

\\ b
```

> error: `\\` has no line to end\
> help: leave an empty line for a new paragraph, or use `\vspace` for space

Nothing is reported for:

```tex
a \\
 b

a \\ \\ b

\begin{tabular}{l}a\\ \\ b\end{tabular}
```

## `label-before-caption`

A `\label` before the `\caption` it should number: it refers to the section instead.

```tex
\begin{figure}\label{a}\caption{b}\end{figure}
```

> warning: `\label` before the `\caption` gets the number of the section

The fix, which is not safe, makes this of it:

```tex
\begin{figure}\caption{b}\label{a}\end{figure}
```

Nothing is reported for:

```tex
\begin{figure}\caption{a}\label{a}\caption{b}\label{b}\end{figure}

\begin{enumerate}\item a\label{a}\item b\end{enumerate}
```

## `verbatim-trailing-text`

Text behind `\end{verbatim}`, which the package `verbatim` drops.

```tex
\usepackage{verbatim}\begin{verbatim}
a
\end{verbatim} b
```

> warning: TeX drops the text behind `\end{verbatim}`

Nothing is reported for:

```tex
\usepackage{verbatim}\begin{verbatim}
a
\end{verbatim}
b

\begin{verbatim}
a
\end{verbatim} b
```

## `blank-line-in-keyval`

An empty line in a list of settings, which stops TeX.

```tex
\usepackage[a,

]{own}
```

> error: TeX stops at an empty line in a list of settings

The fix makes this of it:

```tex
\usepackage[a,
]{own}
```

Nothing is reported for:

```tex
\footnote{a

b}
```

## `blank-line-in-formula`

An empty line in a formula, which stops TeX.

```tex
\begin{equation}
a

\end{equation}
```

> error: TeX stops at an empty line in `equation`

The fix makes this of it:

```tex
\begin{equation}
a
\end{equation}
```

Nothing is reported for:

```tex
\begin{equation}
a
%
\end{equation}

\begin{equation}\mbox{a

b}\end{equation}
```

## `blank-line-in-argument`

An empty line in the argument of `\textbf` and its relatives, which stops TeX.

```tex
\textbf{a

b}
```

> error: TeX stops at an empty line in the argument of `\textbf`

Nothing is reported for:

```tex
\textbf{a
b}

\mbox{a

b}

\textbf{\parbox{1cm}{a

b}}
```

## `deprecated-command`

Font commands such as `\bf`, which `\bfseries` and `\textbf` replaced in 1994.

```tex
{\bf a}
```

> information: `\bf` is obsolete; use `\bfseries`

The fix, which is not safe, makes this of it:

```tex
{\bfseries a}
```

Nothing is reported for:

```tex
\newcommand{\bf}{b}\bf
```

## `makeat-macro`

A command with `@` outside of `\makeatletter`: TeX reads a shorter name.

```tex
\my@name
```

> warning: TeX reads `\my` here, not `\my@name`; use `\makeatletter`

Nothing is reported for:

```tex
\makeatletter\my@name\makeatother

\xymatrix@C=1cm{a}
```

## `indented-docstrip-guard`

A `%<...>` in a `.dtx` file that is not at the start of its line.

```tex
 %<*own>
%</own>
```

> warning: a guard only counts at the very start of a line; here it is a comment

Nothing is reported for:

```tex
%<*own>
%</own>

 % <a>
```

## `invalid-macrocode-frame`

An `\end{macrocode}` that does not end the code, because it is not behind `%` and four spaces.

```tex
%    \begin{macrocode}
\a
%  \end{macrocode}
```

> error: the code only ends at `%    \end{macrocode}`, with exactly four spaces

The fix makes this of it:

```tex
%    \begin{macrocode}
\a
%    \end{macrocode}
```

Nothing is reported for:

```tex
%  \begin{macrocode}
\a
%    \end{macrocode}
```

## `missing-provides`

A package or class that does not say its name and version.

```tex
\def\a{}
```

> hint: `\ProvidesPackage` is missing

Nothing is reported for:

```tex
\ProvidesPackage{own}
```

## `ellipsis`

`...` instead of `\dots`, which has the right spacing.

```tex
wait... no
```

> information: `...` has the wrong spacing; use `\dots`

The fix makes this of it:

```tex
wait\dots{} no
```

Nothing is reported for:

```tex
\verb|...|

\texttt{f(x, ...)}

\foreach \x in {1,...,5} {\x}

\strange 1,...,5

Name: .....

extra(where=...)

Interrupted(...)
```

## `straight-quotes`

`"` in text: it prints a closing quotation mark on both sides.

```tex
"a b"
```

> information: `"` prints the closing quotation mark on both sides; use ``..''

The fix, which is not safe, makes this of it:

```tex
``a b''
```

Nothing is reported for:

```tex
``a''

\usepackage[german]{babel}"a"

\url{"a"}

\texttt{"a"}

{\ttfamily "a"}
```

## `swallowed-space`

The space behind `\LaTeX` and its relatives, which TeX drops.

```tex
\LaTeX is
```

> warning: TeX drops the space behind `\LaTeX`

The fix, which is not safe, makes this of it:

```tex
\LaTeX{} is
```

Nothing is reported for:

```tex
\LaTeX\ is

\LaTeX, is
```

## `hard-coded-reference`

`Figure 3` typed by hand: it does not follow when the number changes.

```tex
See Figure 3.
```

> information: `Figure 3` is typed by hand; use `\label` and `\ref`

Nothing is reported for:

```tex
See Figure~\ref{a}\label{a}

Table 3 of the book
```

## `missing-nonbreaking-space`

A space before `\ref` or `\cite` where a line can end, instead of `~`.

```tex
Figure \ref{a}\label{a}
```

> hint: a line can end between `Figure` and `\ref`; use `~`

The fix, which is not safe, makes this of it:

```tex
Figure~\ref{a}\label{a}
```

Nothing is reported for:

```tex
$a$ \ref{a}\label{a}

in \cref{a}\label{a}
```

## `space-before-command`

A space before `\footnote` or `\index`, which is printed.

```tex
word \footnote{a}
```

> hint: the space before `\footnote` is printed

The fix, which is not safe, makes this of it:

```tex
word\footnote{a}
```

Nothing is reported for:

```tex
word \textbf{a}

word

\footnote{a}
```

## `abbreviation-spacing`

A space behind `e.g.` that is as wide as after a sentence.

```tex
e.g. this
```

> hint: the space behind `e.g.` is as wide as after a sentence; use `\ `

The fix, which is not safe, makes this of it:

```tex
e.g.\ this
```

Nothing is reported for:

```tex
\frenchspacing e.g. this
```

## `times-variable`

`640x200` instead of `$640\times200$`.

```tex
640x200 points
```

> hint: `x` between numbers; use `\times`

The fix, which is not safe, makes this of it:

```tex
640$\times$200 points
```

Nothing is reported for:

```tex
0x20

a3x4b
```

## `dash-length`

`5-10` instead of `5--10`.

```tex
pages 5-10
```

> hint: `5-10` is a range; use `--`

The fix, which is not safe, makes this of it:

```tex
pages 5--10
```

Nothing is reported for:

```tex
2020-10-11
```

## `unbraced-script`

`x^10`, which prints a 1 above the line and a 0 on it.

```tex
$x^10$
```

> warning: only `1` is a script here; use `^{10}`

The fix, which is not safe, makes this of it:

```tex
$x^{10}$
```

Nothing is reported for:

```tex
$x^1$

$x_1^2$

$\log_23$

\newcommand{\f}[1]{#1}$\f{x^10}$
```

## `quote-direction`

Quotation marks the wrong way round, as in `''word``.

```tex
''word''
```

> information: `''` ends a quotation; it starts with ``

The fix, which is not safe, makes this of it:

```tex
``word''
```

Nothing is reported for:

```tex
`a'

$f''$

the students' books and the '90s
```

## `unmatched-bracket`

A parenthesis without its other half in the paragraph.

```tex
one (two
```

> information: `(` is not closed in this paragraph

Nothing is reported for:

```tex
one (two)

a) one

(one $a)$

\newcommand{\f}{)}(a\f

\begin{itemize}\item 1) a\end{itemize}
```

## `space-before-punctuation`

`word ,` or `( word )`: the space is printed.

```tex
one , two
```

> information: the space before `,` is printed

The fix, which is not safe, makes this of it:

```tex
one, two
```

Nothing is reported for:

```tex
the \verb|a| .tex file

a ... b

\usepackage[french]{babel}\frenchspacing oui !
```

## `space-beside-tie`

A space next to `~`, which makes two of them.

```tex
in Section ~\ref{a}\label{a}
```

> hint: the space next to `~` is printed as well

The fix, which is not safe, makes this of it:

```tex
in Section~\ref{a}\label{a}
```

Nothing is reported for:

```tex
\\ ~ \\
```

## `punctuation-in-formula`

`$x,$` instead of `$x$,`: the space behind it is wrong, and no line can end there.

```tex
for $a,$ we
```

> hint: `,` belongs to the sentence and not to the formula

The fix, which is not safe, makes this of it:

```tex
for $a$, we
```

Nothing is reported for:

```tex
$a, b$ we

\[a,\]
```

## `punctuation-after-display`

A full stop or a comma behind `\]`, which starts the next line.

```tex
\[a\].
```

> warning: `.` behind a displayed formula starts the next line; it belongs into the formula

The fix, which is not safe, makes this of it:

```tex
\[a.\]
```

Nothing is reported for:

```tex
\[a\] b.

$a$.
```

## `dotted-letter`

`\bar{i}` instead of `\bar{\imath}`, which has no dot below the bar.

```tex
$\bar{i}$
```

> hint: the dot stays below the accent; use `\imath`

The fix, which is not safe, makes this of it:

```tex
$\bar{\imath}$
```

Nothing is reported for:

```tex
$\bar{k}$
```

## `inert-suppression`

A `% tex-ls` comment without an effect.

```tex
a % tex-ls skip nothing
```

> warning: there is no rule `nothing`; a reason goes behind a colon

Nothing is reported for:

```tex
\cite{a} % tex-ls skip undefined-citation
```
