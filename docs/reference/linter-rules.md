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
| [`parse`](#parse) | error | on | unsafe |
| [`missing-file`](#missing-file) | error | on |  |
| [`unknown-package`](#unknown-package) | warning | on | unsafe |
| [`duplicate-label`](#duplicate-label) | warning | on |  |
| [`undefined-ref`](#undefined-ref) | warning | on | unsafe |
| [`unreferenced-label`](#unreferenced-label) | hint | off |  |
| [`undefined-citation`](#undefined-citation) | warning | on |  |
| [`undefined-term`](#undefined-term) | warning | on |  |
| [`unknown-command`](#unknown-command) | warning | on | unsafe |
| [`unknown-environment`](#unknown-environment) | warning | on | unsafe |
| [`duplicate-package`](#duplicate-package) | warning | on |  |
| [`unknown-option`](#unknown-option) | warning | on |  |
| [`sectioning-level-jump`](#sectioning-level-jump) | information | on |  |
| [`unclosed-math-delimiter`](#unclosed-math-delimiter) | error | on |  |
| [`dollar-display-math`](#dollar-display-math) | information | on | safe |
| [`obsolete-environment`](#obsolete-environment) | information | on | unsafe |
| [`math-operator-name`](#math-operator-name) | warning | on | unsafe |
| [`primitive-command`](#primitive-command) | information | on | safe |
| [`redundant-script-braces`](#redundant-script-braces) | hint | off | safe |
| [`missing-required-argument`](#missing-required-argument) | warning | on |  |
| [`extra-alignment-tab`](#extra-alignment-tab) | error | on |  |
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
| [`inert-suppression`](#inert-suppression) | warning | on |  |

## `parse`

Braces and environments that do not fit together.

```tex
\begin{a}\end{b}
```

> error: `\end{b}` closes `\begin{a}`

The fix, which is not safe, makes this of it:

```tex
\begin{a}\end{a}
```

## `missing-file`

A file, such as a chapter or a picture, that does not exist or that is not where TeX looks for it.

```tex
\input{gone}
```

> error: file `gone` was not found

Nothing is reported for:

```tex
\IfFileExists{gone}{\input{gone}}{}
```

## `unknown-package`

A package or class that is neither in the project nor installed.

```tex
\usepackage{amsmth}
```

> warning: `amsmth` is not in TeX Live, and there is no `amsmth.sty` here; did you mean `amsmath`?

The fix, which is not safe, makes this of it:

```tex
\usepackage{amsmath}
```

Nothing is reported for:

```tex
\usepackage{amsmath,own}
```

## `duplicate-label`

A label that is defined more than once in a document.

```tex
\label{a}\label{a}
```

> warning: label `a` is defined more than once

Nothing is reported for:

```tex
\label{a}\label{b}
```

## `undefined-ref`

A reference to a label that no document with this file defines.

```tex
\label{chapter}\ref{chaptre}
```

> warning: label `chaptre` is not defined; did you mean `chapter`?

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
\cite{a}
```

> warning: bibliography key `a` is not defined

Nothing is reported for:

```tex
\bibitem{a}\cite{a}

\nocite{*}
```

## `undefined-term`

A term or acronym that is used and not defined.

```tex
\newacronym{ab}{A}{b}\gls{ac}
```

> warning: term `ac` is not defined

Nothing is reported for:

```tex
\newacronym{ab}{A}{b}\gls{ab}

\gls{x}
```

## `unknown-command`

A command that neither the project, LaTeX nor a loaded package has. Silent if one of the packages cannot be read.

```tex
\usepackage{amsmath}\dfarc
```

> warning: `\dfarc` is not defined; did you mean `\dfrac`?

The fix, which is not safe, makes this of it:

```tex
\usepackage{amsmath}\dfrac
```

Nothing is reported for:

```tex
\usepackage{amsmath}\dfrac12

\usepackage{own}\mine

\csname usepackage\endcsname{own}\mine

\newcounter{abc}\theabc

\newif\ifabc\abctrue

\usepackage{amsmath}\ifEngine\Enginetrue

\usepackage{gone}\whatever
```

## `unknown-environment`

An environment that neither the project, LaTeX nor a loaded package has. Silent if one of the packages cannot be read.

```tex
\begin{itemze}\item a\end{itemze}
```

> warning: the environment `itemze` is not defined; did you mean `itemize`?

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
\ifx\a\b\usepackage{own}\else\usepackage{own}\fi
```

## `unknown-option`

An option that a package of this project does not declare.

```tex
\usepackage[b]{own}
```

> warning: `own` has no option `b`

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

## `unclosed-math-delimiter`

`$`, `\[`, `\(` or `\left` without its other half.

```tex
\[ \left( a \]
```

> error: `\left` without a `\right`

Nothing is reported for:

```tex
\[ \left( a \right) \]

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

\let\a\textbf

\newcommand{\a}{\textbf}

\usepackage[font={\textbf}]{own}
```

## `extra-alignment-tab`

A table row with more cells than the table has columns.

```tex
\begin{tabular}{ll}a&\multicolumn{2}{c}{b}\end{tabular}
```

> error: this row has more than 2 cells

Nothing is reported for:

```tex
\begin{tabular}{ll}\multicolumn{2}{c}{b}\\a&b\end{tabular}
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

## `verbatim-trailing-text`

Text behind `\end{verbatim}`, which TeX drops.

```tex
\begin{verbatim}
a
\end{verbatim} b
```

> warning: TeX drops the text behind `\end{verbatim}`

Nothing is reported for:

```tex
\begin{verbatim}
a
\end{verbatim}
b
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

\foreach \x in {1,...,5} {\x}

\strange 1,...,5

Name: .....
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
