//! Small documents built from the well-known commands of common classes and
//! packages. None of them may produce an `unknown-…` finding: a false one is
//! the first thing a new user sees.
use crate::linter::check_document;

const DOCUMENTS: &[(&str, &str)] = &[
    (
        "article kernel",
        r#"\documentclass[11pt,a4paper]{article}
\title{T}\author{A \and B\thanks{x}}\date{\today}
\newcommand{\R}{\mathbb{R}}
\renewcommand{\abstractname}{Summary}
\newcounter{example}[section]
\newenvironment{example}{\refstepcounter{example}\par\textbf{Example \theexample.}}{\par}
\newlength{\mylen}\setlength{\mylen}{2cm}\addtolength{\parskip}{1ex}
\setcounter{secnumdepth}{2}\pagestyle{plain}\pagenumbering{roman}
\begin{document}
\maketitle\tableofcontents\listoffigures\listoftables
\begin{abstract}Text.\end{abstract}
\section{One}\label{sec:one}\subsection{Two}\subsubsection{Three}\paragraph{Four}\subparagraph{Five}
Text \emph{a} \textbf{b} \textit{c} \texttt{d} \textsc{e} \textsf{f} \textrm{g} \textsl{h} \underline{i}
{\small s} {\large l} {\Large L} {\huge h} {\footnotesize f} {\tiny t} {\normalsize n} {\bfseries b} {\itshape i}
\footnote{n} \ref{sec:one} \pageref{sec:one} \cite{k} \nocite{*} \LaTeX\ \TeX\ \ldots \dots \quad \qquad \hfill \vfill
\noindent \par \newline \linebreak \pagebreak \newpage \clearpage \cleardoublepage \bigskip \medskip \smallskip
\hspace{1cm} \vspace*{1cm} \hrule \vskip 1em \hskip 1em \centering \raggedright \raggedleft \centerline{x}
\mbox{x} \makebox[1cm]{x} \fbox{x} \framebox[1cm]{x} \parbox{1cm}{x} \raisebox{1pt}{x} \rule{1cm}{1pt}
\begin{itemize}\item a\end{itemize}\begin{enumerate}\item a\end{enumerate}
\begin{description}\item[a] b\end{description}
\begin{center}c\end{center}\begin{flushleft}l\end{flushleft}\begin{quote}q\end{quote}\begin{verbatim}v\end{verbatim}
\begin{figure}[htbp]\centering\caption{c}\label{fig:a}\end{figure}
\begin{table}\begin{tabular}{l|c}\hline a & b \\ \cline{1-2} \multicolumn{2}{c}{x} \\ \end{tabular}\end{table}
\begin{minipage}{0.5\textwidth}x\end{minipage} \linewidth \columnwidth \textheight \paperwidth \baselineskip
\begin{equation}a^2 + \frac{1}{2} = \sqrt{x} \sum_{i=1}^n \int_0^1 \alpha \beta \leq \infty \cdot \times \to \mathbf{x} \mathrm{d} \mathcal{L} \left( x \right)\end{equation}
\begin{displaymath}x\end{displaymath} \[ x \] $\lim_{x\to 0} \sin x \log x \max \min \ne \approx \in \subset \cup \cap \forall \exists \partial \nabla \hat{x} \bar{x} \vec{x} \tilde{x} \dot{x} \overline{x}$
\stepcounter{example}\addtocounter{example}{1}\arabic{example}\roman{example}\alph{example}\thesection\thepage
\bibliographystyle{plain}\bibliography{refs}
\appendix\section{A}
\begin{thebibliography}{9}\bibitem{k} K.\end{thebibliography}
\end{document}
"#,
    ),
    (
        "report and book",
        r#"\documentclass[twoside,openright]{book}
\begin{document}
\frontmatter\tableofcontents\mainmatter
\part{P}\chapter{C}\chapter*{D}\addcontentsline{toc}{chapter}{D}\markboth{a}{b}\section{S}
\appendix\chapter{A}\backmatter\chaptername\contentsname\bibname\indexname\thechapter
\end{document}
"#,
    ),
    (
        "report",
        r#"\documentclass{report}
\begin{document}
\begin{titlepage}T\end{titlepage}\chapter{C}\thechapter\begin{abstract}a\end{abstract}
\end{document}
"#,
    ),
    (
        "amsmath family",
        r#"\documentclass{article}
\usepackage{amsmath,amssymb,amsthm,amsfonts,mathtools,mathrsfs,bm}
\newtheorem{theorem}{Theorem}[section]
\newtheorem{lemma}[theorem]{Lemma}
\theoremstyle{definition}\newtheorem*{remark}{Remark}
\DeclareMathOperator{\argmax}{arg\,max}\DeclareMathOperator*{\esssup}{ess\,sup}
\DeclarePairedDelimiter{\abs}{\lvert}{\rvert}
\numberwithin{equation}{section}
\begin{document}
\begin{theorem}\label{t} $\boldsymbol{x} \in \mathbb{R}^n$, $\bm{y}$, $\mathfrak{g}$, $\mathscr{A}$ \end{theorem}
\begin{proof} By \eqref{e}. \qedhere \end{proof}
\begin{align}\label{e} a &= b \tag{1} \\ c &= d \notag \\ e &= f \nonumber \end{align}
\begin{align*} \argmax_x \abs{x} &\coloneqq \text{value} \intertext{and} \operatorname{tr} A \end{align*}
\begin{gather} x \end{gather}\begin{multline} x \end{multline}\begin{equation*}\begin{split} a &= b \end{split}\end{equation*}
\[ \begin{pmatrix} 1 & 2 \end{pmatrix} \begin{bmatrix} 1 \end{bmatrix} \begin{cases} 1 & x \\ 0 & y \end{cases} \begin{aligned} a \end{aligned} \]
$\dfrac{1}{2} \tfrac{1}{2} \binom{n}{k} \overset{a}{=} \underset{b}{=} \xrightarrow{f} \substack{a \\ b} \iint \iiint \dots \dotsc \lVert x \rVert \tfrac12 \mathbb{E} \leqslant \geqslant \nexists \varnothing \therefore \implies \iff \smash{x} \mathclap{x} \prescript{a}{b}{c}$
\end{document}
"#,
    ),
    (
        "graphics, colour and links",
        r#"\documentclass{article}
\usepackage[utf8]{inputenc}\usepackage[T1]{fontenc}\usepackage{lmodern}
\usepackage[margin=1in]{geometry}\usepackage{graphicx}\usepackage[dvipsnames,table]{xcolor}
\usepackage[colorlinks=true]{hyperref}\usepackage{url}\usepackage{microtype}
\graphicspath{{img/}}\definecolor{mine}{RGB}{1,2,3}\hypersetup{linkcolor=blue}\geometry{left=2cm}
\begin{document}
\newgeometry{margin=1cm}\restoregeometry
\includegraphics[width=\linewidth]{a} \scalebox{2}{x} \rotatebox{90}{x} \resizebox{1cm}{!}{x} \reflectbox{x}
\textcolor{red}{x} \color{blue} \colorbox{mine}{x} \fcolorbox{red}{blue}{x} \pagecolor{white} \rowcolor{gray} \cellcolor{red} \rowcolors{1}{white}{gray}
\href{https://example.org}{x} \url{https://example.org} \nolinkurl{x} \hyperref[a]{x} \autoref{a} \nameref{a} \hypertarget{a}{b} \hyperlink{a}{b} \texorpdfstring{a}{b} \phantomsection \pdfbookmark{a}{b}
\end{document}
"#,
    ),
    (
        "bibliography and references",
        r#"\documentclass{article}
\usepackage[backend=biber,style=authoryear]{biblatex}\usepackage{csquotes}\usepackage{cleveref}
\addbibresource{refs.bib}
\begin{document}
\cite{a} \parencite[12]{a} \textcite{a} \autocite{a} \footcite{a} \citeauthor{a} \citeyear{a} \citetitle{a} \fullcite{a} \nocite{*} \cites{a}{b}
\enquote{x} \textquote{x} \blockquote{x}
\cref{a} \Cref{a} \crefrange{a}{b} \cpageref{a} \namecref{a} \labelcref{a} \crefname{figure}{fig.}{figs.}
\printbibliography[heading=bibintoc] \defbibheading{a}{b}
\end{document}
"#,
    ),
    (
        "natbib",
        r#"\documentclass{article}
\usepackage[numbers,sort&compress]{natbib}
\begin{document}
\citet{a} \citep{a} \citep[see][p.~2]{a} \citealt{a} \citealp{a} \citeauthor{a} \citeyear{a} \citeyearpar{a} \Citet{a} \citetext{x} \setcitestyle{square} \bibpunct{(}{)}{;}{a}{,}{,}
\bibliographystyle{plainnat}\bibliography{refs}
\end{document}
"#,
    ),
    (
        "tables",
        r#"\documentclass{article}
\usepackage{booktabs,tabularx,longtable,multirow,array,colortbl,hhline,makecell,threeparttable,siunitx}
\newcolumntype{Y}{>{\centering\arraybackslash}X}
\sisetup{detect-all}
\begin{document}
\begin{tabularx}{\textwidth}{lYS[table-format=2.1]}\toprule a & b & c \\ \midrule \multirow{2}{*}{x} & \makecell{a \\ b} & 1.2 \\ \cmidrule(lr){1-2} \addlinespace \bottomrule \end{tabularx}
\begin{longtable}{ll} a & b \endhead c & d \endfoot \caption{x} \\ \end{longtable}
\begin{threeparttable}\begin{tablenotes}\item[a] x\end{tablenotes}\end{threeparttable}
\SI{10}{\metre\per\second} \si{\kilo\gram} \num{1e3} \qty{5}{\milli\litre} \unit{\hertz} \ang{30} \numrange{1}{2} \SIrange{1}{2}{\volt} \DeclareSIUnit{\foo}{f} \tablenum{3}
\thead{a} \arraystretch \tabcolsep \extrarowheight \specialrule{1pt}{0pt}{0pt} \heavyrulewidth \hhline{--}
\end{document}
"#,
    ),
    (
        "tikz and pgfplots",
        r#"\documentclass{article}
\usepackage{tikz,pgfplots}
\usetikzlibrary{arrows.meta,calc,positioning,shapes.geometric,decorations.pathmorphing,patterns,backgrounds,fit,matrix}
\pgfplotsset{compat=1.18}
\tikzset{box/.style={draw, rectangle}}
\tikzstyle{old}=[draw]
\begin{document}
\begin{tikzpicture}[scale=2]
\draw[->, thick] (0,0) -- (1,1) node[above] {$x$};
\node[box] (a) at (0,0) {A}; \path (a) edge (1,1); \fill (0,0) circle (1pt); \filldraw (0,0) rectangle (1,1);
\coordinate (b) at ($(a)+(1,0)$); \clip (0,0) rectangle (1,1); \shade (0,0) circle (1); \matrix (m) {\node {a}; \\};
\foreach \x/\y in {0/1, 1/2} { \draw (\x,0) -- (\y,1); }
\foreach \name [count=\column] in {a,b} \node at (\column,0) {\name};
\pgfmathsetmacro{\radius}{2} \draw (0,0) circle (\radius);
\begin{scope}[shift={(1,1)}] \draw (0,0) grid (2,2); \end{scope}
\begin{axis}[xlabel=$x$, ylabel=$y$]\addplot[blue] coordinates {(0,0) (1,1)}; \addplot table {data.dat}; \addlegendentry{a} \legend{a,b} \addplot3 {x*y}; \end{axis}
\end{tikzpicture}
\tikz \draw (0,0) -- (1,1);
\end{document}
"#,
    ),
    (
        "language and fonts",
        r#"\documentclass{article}
\usepackage[english,ngerman]{babel}\usepackage[T1]{fontenc}\usepackage[utf8]{inputenc}\usepackage{textcomp}
\begin{document}
\selectlanguage{english} \foreignlanguage{ngerman}{x} \begin{otherlanguage}{english}x\end{otherlanguage} \languagename \today \textdegree \texteuro \textbackslash \textasciitilde \textgreater \guillemotleft \glqq \grqq \ss \ae \o \aa \l \"a \'e \`e \^o \~n \c{c} \v{s} \H{o}
\end{document}
"#,
    ),
    (
        "code listings",
        r#"\documentclass{article}
\usepackage{listings,xcolor,algorithm,algpseudocode,verbatim,fancyvrb}
\lstset{basicstyle=\ttfamily\small, language=Python, numbers=left}
\lstdefinestyle{mine}{keywordstyle=\color{blue}}
\begin{document}
\begin{lstlisting}[caption=x]
print(1)
\end{lstlisting}
\lstinline|x| \lstinputlisting{a.py} \lstlistoflistings \lstlistingname
\begin{algorithm}\caption{a}\begin{algorithmic}[1]\Require $x$ \Ensure $y$ \State $x \gets 1$ \If{$x$} \State y \ElsIf{$z$} \Else \EndIf \For{$i$} \EndFor \While{$x$} \EndWhile \Procedure{P}{$a$} \Return $x$ \EndProcedure \Function{F}{$a$} \EndFunction \Comment{c} \Call{P}{x}\end{algorithmic}\end{algorithm}
\begin{Verbatim}[frame=single]
x
\end{Verbatim}
\verbatiminput{a.txt}
\end{document}
"#,
    ),
    (
        "floats and lists",
        r#"\documentclass{article}
\usepackage{caption,subcaption,float,wrapfig,rotating,enumitem,placeins,multicol,pdfpages,afterpage}
\captionsetup{font=small,labelfont=bf}\captionsetup[figure]{skip=2pt}\DeclareCaptionFormat{a}{#1#2#3}
\setlist{nosep}\setlist[itemize]{leftmargin=*}\newlist{steps}{enumerate}{2}\setlist[steps]{label=\arabic*.}
\begin{document}
\begin{figure}[H]\begin{subfigure}{0.5\textwidth}\caption{a}\end{subfigure}\subcaptionbox{x}{y}\caption*{z}\end{figure}
\begin{wrapfigure}{r}{2cm}x\end{wrapfigure}\begin{sidewaysfigure}x\end{sidewaysfigure}\begin{sidewaystable}x\end{sidewaystable}
\begin{enumerate}[label=(\alph*), start=2, resume]\item a\end{enumerate}\begin{steps}\item a\end{steps}
\begin{multicols}{2}x\columnbreak y\end{multicols}\FloatBarrier\includepdf[pages=-]{a.pdf}\afterpage{\clearpage}\captionof{figure}{x}\floatstyle{plain}\restylefloat{table}\newfloat{scheme}{htbp}{los}
\end{document}
"#,
    ),
    (
        "page layout",
        r#"\documentclass{article}
\usepackage{fancyhdr,titlesec,titling,setspace,parskip,lastpage,tocloft,appendix,indentfirst,changepage,lipsum,blindtext,xspace,soul,ulem,todonotes,footmisc,hyphenat,ragged2e}
\pagestyle{fancy}\fancyhf{}\fancyhead[L]{\leftmark}\fancyfoot[C]{\thepage\ of \pageref{LastPage}}\lhead{a}\rhead{b}\cfoot{c}\renewcommand{\headrulewidth}{0.4pt}\fancypagestyle{plain}{\fancyhf{}}
\titleformat{\section}{\large\bfseries}{\thesection}{1em}{}\titlespacing*{\section}{0pt}{1ex}{1ex}\titlelabel{\thetitle}
\onehalfspacing\doublespacing\singlespacing\setstretch{1.2}
\begin{document}
\begin{spacing}{1.5}x\end{spacing}\begin{appendices}\section{A}\end{appendices}\begin{adjustwidth}{1cm}{1cm}x\end{adjustwidth}
\lipsum[1-2] \blindtext \xspace \hl{x} \ul{x} \st{x} \so{x} \uline{x} \sout{x} \uwave{x} \todo{x} \todo[inline]{x} \listoftodos \missingfigure{x} \justifying \Centering \RaggedRight \thetitle \theauthor \droptitle
\end{document}
"#,
    ),
    (
        "boxes, glossaries and science",
        r#"\documentclass{article}
\usepackage{tcolorbox,mdframed,framed,glossaries,physics,mhchem,chemfig,cancel,nicefrac,units,esint,stmaryrd,wasysym,pifont,marvosym,eurosym,gensymb,upgreek,dsfont,bbm,braket,tensor,empheq,thmtools,xparse,etoolbox,ifthen,calc,xstring,pgffor}
\tcbuselibrary{skins,breakable}\newtcolorbox{mybox}{colback=red!5}\makeglossaries
\newglossaryentry{a}{name=a,description={b}}\newacronym{b}{B}{bee}
\NewDocumentCommand{\foo}{m o}{#1}\newtoggle{t}\toggletrue{t}
\begin{document}
\begin{tcolorbox}[title=T]x\end{tcolorbox}\begin{mybox}x\end{mybox}\begin{mdframed}x\end{mdframed}\begin{framed}x\end{framed}\tcbox{x}
\gls{a} \Gls{a} \glspl{a} \acrshort{b} \acrlong{b} \acrfull{b} \printglossaries \printglossary[type=\acronymtype]
$\dv{x}{t} \pdv{f}{x} \qty(x) \abs{x} \norm{x} \bra{a} \ket{b} \braket{a}{b} \vb{x} \grad \div \curl \cancel{x} \nicefrac{1}{2} \oint \llbracket x \rrbracket \upalpha \mathds{1} \mathbbm{1} \degree \celsius$
\ce{H2O} \chemfig{A-B} \ding{51} \euro \foo{a} \ifthenelse{\equal{a}{b}}{c}{d} \iftoggle{t}{a}{b} \ifdef{\foo}{a}{b} \setlength{\parindent}{\widthof{x}} \IfStrEq{a}{b}{c}{d} \foreach \n in {1,2} {\n}
\begin{empheq}[box=\fbox]{align} a \end{empheq}
\end{document}
"#,
    ),
    (
        "beamer",
        r#"\documentclass[aspectratio=169]{beamer}
\usetheme{Madrid}\usecolortheme{dove}\usefonttheme{serif}\useinnertheme{circles}\useoutertheme{infolines}
\setbeamertemplate{navigation symbols}{}\setbeamercolor{title}{fg=blue}\setbeamerfont{title}{size=\large}\setbeamercovered{transparent}
\title[Short]{Long}\subtitle{S}\author{A}\institute{I}\date{\today}\logo{L}\titlegraphic{G}
\AtBeginSection[]{\begin{frame}\tableofcontents[currentsection]\end{frame}}
\begin{document}
\begin{frame}\titlepage\end{frame}\frame{\titlepage}
\section{S}
\begin{frame}[fragile]{Title}{Subtitle}\frametitle{T}\framesubtitle{S}
\begin{itemize}[<+->]\item<1-> a \item<2> b\end{itemize}\pause
\only<1>{x}\onslide<2->{y}\uncover<3>{z}\visible<1>{a}\invisible<2>{b}\alert{c}\alt<1>{a}{b}\temporal<2>{a}{b}{c}\structure{s}
\begin{block}{B}x\end{block}\begin{alertblock}{A}x\end{alertblock}\begin{exampleblock}{E}x\end{exampleblock}
\begin{columns}[T]\begin{column}{0.5\textwidth}x\end{column}\column{0.5\textwidth}\end{columns}
\begin{theorem}x\end{theorem}\begin{definition}x\end{definition}\begin{example}x\end{example}\begin{proof}x\end{proof}
\includegraphics<2>[width=1cm]{a}\insertframenumber\inserttotalframenumber\insertshorttitle\insertsection\note{n}\transfade\hyperlink{a}{\beamerbutton{b}}
\end{frame}
\appendix\begin{frame}[allowframebreaks]{Refs}\framebreak\end{frame}
\end{document}
"#,
    ),
    (
        "KOMA-Script",
        r#"\documentclass[paper=a4,fontsize=11pt,parskip=half]{scrartcl}
\KOMAoptions{headings=small}\setkomafont{section}{\rmfamily}\addtokomafont{caption}{\small}
\subject{S}\title{T}\subtitle{U}\author{A}\publishers{P}\titlehead{H}
\begin{document}
\maketitle\section{S}\addsec{A}\minisec{M}\captionabove{a}\captionbelow{b}\deffootnote{1em}{1em}{x}\setcapindent{1em}\recalctypearea\areaset{10cm}{20cm}
\end{document}
"#,
    ),
    (
        "KOMA-Script report and book",
        r#"\documentclass{scrreprt}
\begin{document}
\chapter{C}\addchap{A}\setchapterpreamble{x}\dictum[a]{b}\thechapter
\end{document}
"#,
    ),
    (
        "IEEEtran",
        r#"\documentclass[conference]{IEEEtran}
\usepackage{cite,amsmath,graphicx}
\begin{document}
\title{T}\author{\IEEEauthorblockN{A}\IEEEauthorblockA{B}\and\IEEEauthorblockN{C}}\maketitle
\begin{abstract}a\end{abstract}\begin{IEEEkeywords}k\end{IEEEkeywords}\IEEEpeerreviewmaketitle
\section{S}\IEEEPARstart{T}{his} \IEEEpubid{x} \IEEEoverridecommandlockouts \IEEEauthorrefmark{1} \IEEEmembership{M} \IEEEtriggeratref{3}
\begin{IEEEeqnarray}{rCl} a & = & b \IEEEnonumber \end{IEEEeqnarray}\begin{IEEEproof}p\end{IEEEproof}
\begin{IEEEbiography}{N}b\end{IEEEbiography}\begin{IEEEbiographynophoto}{N}b\end{IEEEbiographynophoto}\appendices
\bibliographystyle{IEEEtran}\bibliography{IEEEabrv,refs}
\end{document}
"#,
    ),
    (
        "acmart",
        r#"\documentclass[sigconf,review]{acmart}
\setcopyright{acmlicensed}\copyrightyear{2024}\acmYear{2024}\acmDOI{10.1/1}\acmConference[C]{Conf}{June}{City}\acmISBN{1}\acmBooktitle{B}
\begin{document}
\title{T}\subtitle{S}\author{A}\orcid{0}\affiliation{\institution{I}\city{C}\country{D}\department{E}\streetaddress{F}\state{G}\postcode{H}}\email{a@b.c}\authornote{n}\renewcommand{\shortauthors}{A et al.}
\begin{abstract}a\end{abstract}\begin{CCSXML}x\end{CCSXML}\ccsdesc[500]{a}\keywords{k}\received{d}\maketitle
\begin{teaserfigure}x\Description{d}\end{teaserfigure}\begin{acks}a\end{acks}\citestyle{acmauthoryear}
\bibliographystyle{ACM-Reference-Format}\bibliography{refs}
\end{document}
"#,
    ),
    (
        "other classes",
        r#"\documentclass{letter}
\signature{S}\address{A}
\begin{document}
\begin{letter}{R}\opening{Dear}\closing{Yours}\ps{P}\cc{C}\encl{E}\end{letter}
\end{document}
"#,
    ),
    (
        "memoir",
        r#"\documentclass{memoir}
\chapterstyle{veelo}\setsecnumdepth{subsection}\settocdepth{section}\setlrmarginsandblock{2cm}{2cm}{*}\checkandfixthelayout\makepagestyle{mine}\makeevenhead{mine}{a}{b}{c}
\begin{document}
\frontmatter\mainmatter\chapter{C}\epigraph{a}{b}\begin{vplace}x\end{vplace}\backmatter
\end{document}
"#,
    ),
    (
        "amsart",
        r#"\documentclass{amsart}
\newtheorem{thm}{Theorem}
\begin{document}
\title{T}\author{A}\address{B}\email{c}\thanks{d}\subjclass[2020]{11A11}\keywords{k}\dedicatory{x}\date{d}
\begin{abstract}a\end{abstract}\maketitle\begin{thm}x\end{thm}\begin{proof}p\end{proof}\specialsection{S}
\end{document}
"#,
    ),
    (
        "elsarticle and llncs",
        r#"\documentclass[review]{elsarticle}
\journal{J}
\begin{document}
\begin{frontmatter}\title{T}\author[1]{A\corref{c}}\ead{a@b.c}\cortext[c]{x}\address[1]{B}\affiliation[1]{organization={O}}\begin{abstract}a\end{abstract}\begin{keyword}a \sep b \MSC 1\end{keyword}\end{frontmatter}
\section{S}\biboptions{numbers}
\end{document}
"#,
    ),
    (
        "llncs",
        r#"\documentclass[runningheads]{llncs}
\begin{document}
\title{T}\titlerunning{t}\author{A\inst{1}\orcidID{0}}\authorrunning{a}\institute{I \email{a@b.c}}\maketitle
\begin{abstract}a \keywords{k \and l}\end{abstract}\begin{theorem}x\end{theorem}\begin{proof}p\end{proof}\begin{credits}\ackname\ x\end{credits}
\end{document}
"#,
    ),
    (
        "exam and moderncv",
        r#"\documentclass[addpoints]{exam}
\begin{document}
\begin{questions}\question[5] Q \begin{parts}\part P \begin{subparts}\subpart S\end{subparts}\end{parts}\begin{solution}s\end{solution}\begin{choices}\choice a \CorrectChoice b\end{choices}\fillin[x] \vspace{\stretch{1}}\end{questions}\numquestions\numpoints\gradetable[h]\printanswers
\end{document}
"#,
    ),
    (
        "moderncv",
        r#"\documentclass[11pt,a4paper]{moderncv}
\moderncvstyle{classic}\moderncvcolor{blue}\name{A}{B}\title{T}\address{a}{b}{c}\phone[mobile]{1}\email{a@b.c}\homepage{x}\social[github]{x}\photo{p}
\begin{document}
\makecvtitle\section{S}\cventry{a}{b}{c}{d}{e}{f}\cvitem{a}{b}\cvitemwithcomment{a}{b}{c}\cvdoubleitem{a}{b}{c}{d}\cvlistitem{a}\cvlistdoubleitem{a}{b}\recipient{a}{b}\opening{o}\closing{c}\makelettertitle\makeletterclosing
\end{document}
"#,
    ),
];

#[test]
fn common_classes_and_packages_produce_no_unknown_findings() {
    let mut failures = Vec::new();
    for (name, source) in DOCUMENTS {
        for finding in check_document(
            std::path::Path::new("main.tex"),
            source,
            crate::parser::LatexFlavor::Document,
            &Default::default(),
        ) {
            if finding.rule.starts_with("unknown-") || finding.rule == "parse" {
                failures.push(format!(
                    "{name}: [{}] {} at `{}`",
                    finding.rule,
                    finding.message,
                    &source[finding.start..finding.end.min(source.len())]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The documents above must be judged at all: each stays decidable, so a
/// misspelled command in any of them is still reported.
#[test]
fn common_documents_stay_decidable() {
    for (name, source) in DOCUMENTS {
        // `\input`/`\include` reach files this single-file check cannot read.
        if source.contains("\\input{") || source.contains("\\include{") {
            continue;
        }
        let source = source.replace(
            "\\begin{document}",
            "\\begin{document}\\certainlynotacommand ",
        );
        let found = check_document(
            std::path::Path::new("main.tex"),
            &source,
            crate::parser::LatexFlavor::Document,
            &Default::default(),
        )
        .into_iter()
        .any(|finding| {
            finding.rule == "unknown-command" && finding.message.contains("certainlynotacommand")
        });
        assert!(found, "{name}: a misspelled command must still be reported");
    }
}
