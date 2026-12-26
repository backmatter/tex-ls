//! What the scanner has to know about a command to find names and boundaries.
//! Everything else about commands is presentation and lives above the scanner.
use crate::hash::hash;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Section(u8),
    Label,
    Ref,
    RefList,
    RefRange,
    RefOption,
    Cite,
    Begin,
    End,
    NewCommand,
    Def,
    Let,
    /// `\newif\ifx`, which also makes `\xtrue` and `\xfalse`.
    NewIf,
    /// `\newcounter{x}[y]`, which makes `\thex`.
    Counter,
    /// Uses counters: `\setcounter{x}{1}`, or two of them.
    Count(u8),
    /// Defines a command whose name is an argument, as `\csdef{x}` does.
    NamedDef,
    /// Uses one: `\csuse{x}`.
    NamedUse,
    /// `\foreach \x in {1,2} {..}`, where `\x` is known until the end.
    Loop,
    DocumentCommand,
    Operator,
    NewEnvironment,
    DocumentEnvironment,
    Theorem,
    Box,
    /// `\newtcbtheorem{x}{Title}{..}{thm}`, whose third argument is a label.
    BoxTheorem,
    VerbatimEnvironment,
    /// `\newminted{python}{..}` and its relatives, which make up a name.
    Minted,
    Input,
    OptionalInput,
    IfFileExists,
    Import(bool),
    Package,
    Class,
    BibList,
    BibResource,
    BibItem,
    /// `\includeonly{a,b}`
    Only,
    Graphics,
    /// Prints a file as it is. The number is that of the groups before it.
    Listing(u8),
    Verb,
    InlineCode(bool),
    RawArgument,
    IfFalse,
    Conditional,
    Catcode,
    ShortVerb(bool),
    AtLetter(bool),
    Expl(bool),
    ExternalDocument,
    /// Defines a term of a glossary or an acronym.
    Term,
    /// Uses one.
    Gloss,
    /// Terms that are defined where nobody can see them.
    OpenTerms,
    /// Loads a part of a package; the number says which file it is.
    Library(u8),
}

use Role::*;

#[rustfmt::skip]
const ROLES: &[(Role, &str)] = &[
    (Section(0), "part"), (Section(1), "chapter"), (Section(2), "section"),
    (Section(3), "subsection"), (Section(4), "subsubsection"),
    (Section(5), "paragraph"), (Section(6), "subparagraph"),
    (Label, "label"),
    (Ref, "ref eqref pageref autoref nameref vref Vref vpageref subref autopageref titleref prettyref fref Fref sref thref"),
    (RefList, "cref Cref cpageref Cpageref namecref nameCref namecrefs nameCrefs lcnamecref lcnamecrefs labelcref labelcpageref zcref zcpageref"),
    (RefRange, "crefrange Crefrange cpagerefrange Cpagerefrange vrefrange vpagerefrange"),
    (RefOption, "hyperref"),
    (Cite, "cite citep citet citealt citealp citeauthor citeyear citeyearpar citetext citenum Citet Citep Citealt Citealp Citeauthor \
        nocite parencite Parencite textcite Textcite footcite footcitetext autocite Autocite smartcite Smartcite supercite fullcite footfullcite \
        citetitle citedate citeurl notecite pnotecite fnotecite cites Cites parencites Parencites textcites Textcites footcites footcitetexts \
        smartcites Smartcites autocites Autocites supercites onlinecite shortcite citeA citeNP bibentry"),
    (Begin, "begin"), (End, "end"),
    (NewCommand, "newcommand renewcommand providecommand DeclareRobustCommand newrobustcmd renewrobustcmd providerobustcmd \
        newcommandx renewcommandx providecommandx DeclareRobustCommandx"),
    (Def, "def gdef edef xdef"),
    (Let, "let futurelet newcount newdimen newskip newmuskip newtoks newbox newinsert newread newwrite newfam newlanguage newlength newsavebox newfont \
        chardef mathchardef countdef dimendef skipdef toksdef font NewCommandCopy RenewCommandCopy DeclareCommandCopy ProvideCommandCopy"),
    (NewIf, "newif"), (Counter, "newcounter"),
    (Count(1), "setcounter addtocounter stepcounter refstepcounter value arabic roman Roman alph Alph fnsymbol usecounter"),
    (Count(2), "counterwithin counterwithout numberwithin"),
    (NamedDef, "csdef csgdef csedef csxdef protected@csedef protected@csxdef cslet csletcs csgappto @namedef @xnamedef \
        SetKw SetKwData SetKwFunction SetKwInput SetKwInOut SetKwBlock SetKwFor SetKwRepeat SetKwProg SetKwComment SetKwIF SetKwSwitch"),
    (Loop, "foreach"), (NamedUse, "csname csuse nameuse @nameuse"),
    (DocumentCommand, "NewDocumentCommand RenewDocumentCommand ProvideDocumentCommand DeclareDocumentCommand \
        NewExpandableDocumentCommand RenewExpandableDocumentCommand DeclareExpandableDocumentCommand"),
    (Operator, "pgfmathsetmacro pgfmathsetlengthmacro pgfmathtruncatemacro DeclareMathOperator DeclarePairedDelimiter DeclarePairedDelimiterX DeclarePairedDelimiterXPP DeclareMathSymbol DeclareMathAccent \
        DeclareMathDelimiter DeclareMathAlphabet DeclareSymbolFontAlphabet DeclareTextFontCommand DeclareOldFontCommand"),
    (NewEnvironment, "newenvironment renewenvironment newenvironmentx renewenvironmentx NewEnviron RenewEnviron"),
    (DocumentEnvironment, "NewDocumentEnvironment RenewDocumentEnvironment ProvideDocumentEnvironment DeclareDocumentEnvironment"),
    (Theorem, "newtheorem declaretheorem spnewtheorem newproof newdefinition newsiamthm newsiamremark newlist newmdenv newmdtheoremenv newfloat DeclareFloatingEnvironment"),
    (Box, "newtcolorbox renewtcolorbox NewTColorBox RenewTColorBox ProvideTColorBox DeclareTColorBox"),
    (BoxTheorem, "newtcbtheorem renewtcbtheorem NewTcbTheorem RenewTcbTheorem ProvideTcbTheorem DeclareTcbTheorem"),
    (VerbatimEnvironment, "lstnewenvironment DefineVerbatimEnvironment RecustomVerbatimEnvironment CustomVerbatimEnvironment \
        newtcblisting renewtcblisting NewTCBListing RenewTCBListing ProvideTCBListing DeclareTCBListing newverbatim"),
    (Minted, "newminted newmintinline newmintedfile"),
    (Input, "input include subfile subfileinclude loadglsentries"), (OptionalInput, "InputIfFileExists"), (IfFileExists, "IfFileExists"),
    (Import(true), "import includefrom"), (Import(false), "subimport subincludefrom"),
    (Package, "usepackage RequirePackage"),
    (Class, "documentclass LoadClass"),
    (BibList, "bibliography"), (BibResource, "addbibresource addglobalbib addsectionbib"),
    (BibItem, "bibitem bib"),
    (Only, "includeonly"),
    (Graphics, "includegraphics includepdf includesvg"),
    (Listing(0), "lstinputlisting verbatiminput VerbatimInput BVerbatimInput LVerbatimInput includestandalone"), (Listing(1), "inputminted"),
    (Verb, "verb"),
    (InlineCode(false), "lstinline Verb"), (InlineCode(true), "mintinline SaveVerb"),
    (RawArgument, "url path nolinkurl href detokenize"),
    (IfFalse, "iffalse"),
    (Conditional, "else fi or"),
    (Catcode, "catcode lccode"),
    (ShortVerb(true), "MakeShortVerb lstMakeShortInline DefineShortVerb"), (ShortVerb(false), "DeleteShortVerb lstDeleteShortInline UndefineShortVerb"),
    (AtLetter(true), "makeatletter"), (AtLetter(false), "makeatother"),
    (Expl(true), "ExplSyntaxOn ProvidesExplPackage ProvidesExplClass ProvidesExplFile"), (Expl(false), "ExplSyntaxOff"),
    (ExternalDocument, "externaldocument externalcitedocument"),
    (Term, "newglossaryentry longnewglossaryentry provideglossaryentry newacronym newabbreviation newterm newsym newnum acro acrodef DeclareAcronym newacro \
        glsxtrnewsymbol glsxtrnewnumber"),
    (OpenTerms, "newgidx loadgidx GlsXtrLoadResources"),
    (Library(0), "usetikzlibrary"), (Library(1), "usepgflibrary usepgfmodule"), (Library(2), "usepgfplotslibrary"),
    (Library(3), "tcbuselibrary"), (Library(4), "usetheme"), (Library(5), "usecolortheme"),
    (Library(6), "usefonttheme"), (Library(7), "useinnertheme"), (Library(8), "useoutertheme"), (Library(9), "bibliographystyle"),
    (Gloss, "gls Gls GLS glspl Glspl GLSpl glsdisp glslink glstext glsfirst glsname glssymbol glsdesc glsentryshort glsentrylong glsentryname glsentrytext \
        glsentrydesc glsentrysymbol glsadd glsreset glsunset acrshort Acrshort acrlong Acrlong acrfull Acrfull acrshortpl acrlongpl acrfullpl \
        glsxtrshort glsxtrlong glsxtrfull ac Ac acp Acp acs Acs acsp acl Acl aclp acf Acf acfp aca acused iac Iac"),
];

const VERBATIM: &str = "verbatim verbatim* Verbatim Verbatim* BVerbatim BVerbatim* LVerbatim LVerbatim* SaveVerbatim VerbatimOut \
    VerbatimWrite verbatimwrite boxedverbatim verbatimtab verbatimtab* listingcont listingcont* lstlisting minted minted* comment \
    filecontents filecontents* tcblisting tcblisting* tcboutputlisting tcbverbatimwrite alltt luacode luacode* pycode pyconsole \
    pyblock pyverbatim sagesilent sageblock sageverbatim sagecommandline asy asydef dot2tex spverbatim oldcomments gnuplot \
    plantuml scontents";

const SLOTS: usize = 1024;

pub struct Table {
    slots: Vec<(u64, Option<Role>)>,
    pub verbatim: Vec<u64>,
    pub document: u64,
    pub filecontents: [u64; 2],
}

impl Table {
    pub fn role(&self, key: u64) -> Option<Role> {
        let mut slot = key as usize % SLOTS;
        loop {
            let (stored, role) = self.slots[slot];
            if role.is_none() || stored == key {
                return role;
            }
            slot = (slot + 1) % SLOTS;
        }
    }
}

pub fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut slots = vec![(0, None); SLOTS];
        for (role, names) in ROLES {
            for name in names.split_whitespace() {
                let key = hash(name.as_bytes());
                let mut slot = key as usize % SLOTS;
                while slots[slot].1.is_some() {
                    assert_ne!(slots[slot].0, key, "duplicate command {name}");
                    slot = (slot + 1) % SLOTS;
                }
                slots[slot] = (key, Some(*role));
            }
        }
        Table {
            slots,
            verbatim: VERBATIM.split_whitespace().map(|name| hash(name.as_bytes())).collect(),
            document: hash(b"document"),
            filecontents: [hash(b"filecontents"), hash(b"filecontents*")],
        }
    })
}
