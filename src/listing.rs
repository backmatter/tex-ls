//! Highlighting inside of code listings: comments, strings, numbers and
//! keywords, for the languages that documents show most.
use crate::look::Paint;
use std::collections::HashSet;

pub struct Language {
    /// What packages call it, in small letters.
    names: &'static str,
    line: &'static str,
    block: (&'static str, &'static str),
    quotes: &'static str,
    /// These can go over several lines.
    long: &'static str,
    keywords: &'static str,
}

const C: &str = "auto break case char const continue default do double else enum extern float for goto if inline int long register return short \
    signed sizeof static struct switch typedef union unsigned void volatile while";
const SLASHES: (&str, &str) = ("/*", "*/");
const NONE: (&str, &str) = ("", "");

const fn language(
    names: &'static str,
    line: &'static str,
    block: (&'static str, &'static str),
    quotes: &'static str,
    long: &'static str,
    keywords: &'static str,
) -> Language {
    Language { names, line, block, quotes, long, keywords }
}

/// The first ones have a grammar in Visual Studio Code.
const OFTEN: usize = 6;
const LANGUAGES: &[Language] = &[
    language("c ansic", "//", SLASHES, "\"'", "", C),
    language(
        "c++ cpp isoc++ cxx",
        "//",
        SLASHES,
        "\"'",
        "",
        "auto bool break case catch char class concept const consteval constexpr continue decltype default delete do double else enum explicit export \
        extern false final float for friend goto if inline int long mutable namespace new noexcept nullptr operator override private protected \
        public register requires return short signed sizeof static struct switch template this throw true try typedef typename union unsigned \
        using virtual void volatile while",
    ),
    language(
        "javascript js typescript ts jsx tsx es6",
        "//",
        SLASHES,
        "\"'",
        "`",
        "abstract any as async await boolean break case catch class const continue debugger default delete do else enum export extends false finally \
        for from function if implements import in instanceof interface let new null number of private public readonly return static string super \
        switch this throw true try type typeof undefined var void while yield",
    ),
    language("json", "", NONE, "\"", "", "true false null"),
    language("css", "", SLASHES, "\"'", "", "important media import"),
    language("html xml svg", "", ("<!--", "-->"), "\"", "", ""),
    language(
        "python py python3 pycon ipython sage",
        "#",
        NONE,
        "\"'",
        "\"\"\" '''",
        "and as assert async await break case class continue def del elif else except False finally for from global if import in is lambda match None \
        nonlocal not or pass raise return True try while with yield",
    ),
    language(
        "java",
        "//",
        SLASHES,
        "\"'",
        "\"\"\"",
        "abstract assert boolean break byte case catch char class const continue default do double else enum extends false final finally float for if \
        implements import instanceof int interface long native new null package private protected public record return short static super switch \
        synchronized this throw throws transient true try var void volatile while",
    ),
    language(
        "c# csharp [sharp]c cs",
        "//",
        SLASHES,
        "\"'",
        "",
        "abstract as async await base bool break byte case catch char class const continue decimal default delegate do double else enum event false \
        finally float for foreach get if in int interface internal is lock long namespace new null object out override params private protected \
        public readonly record ref return sealed set short static string struct switch this throw true try typeof uint using var virtual void while",
    ),
    language(
        "go golang",
        "//",
        SLASHES,
        "\"'",
        "`",
        "break case chan const continue default defer else fallthrough false for func go goto if import interface iota map nil package range return \
        select struct switch true type var",
    ),
    language(
        "rust rs",
        "//",
        SLASHES,
        "\"",
        "",
        "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self \
        static struct super trait true type unsafe use where while",
    ),
    language(
        "swift",
        "//",
        SLASHES,
        "\"",
        "\"\"\"",
        "as async await break case catch class continue default defer do else enum extension false fileprivate for func guard if import in init inout \
        internal is let nil private protocol public repeat return self static struct super switch throw throws true try var where while",
    ),
    language(
        "kotlin kt",
        "//",
        SLASHES,
        "\"'",
        "\"\"\"",
        "abstract as break by class companion const continue data do else enum false final for fun if import in init interface internal is lateinit \
        null object open override package private protected public return sealed super suspend this throw true try typealias val var when while",
    ),
    language(
        "scala",
        "//",
        SLASHES,
        "\"",
        "\"\"\"",
        "abstract case catch class def do else enum extends false final finally for given if implicit import lazy match new null object override \
        package private protected return sealed super then this throw trait true try type val var while with yield",
    ),
    language(
        "php",
        "//",
        SLASHES,
        "\"'",
        "",
        "abstract array as break case catch class clone const continue declare default do echo else elseif extends final finally fn for foreach \
        function global if implements interface match namespace new null private protected public readonly require return static switch this throw \
        trait try use var while yield true false",
    ),
    language(
        "bash sh shell zsh console shell-session ksh",
        "#",
        NONE,
        "\"'",
        "",
        "case do done elif else esac exit export fi for function if in local read return select set shift source then until while",
    ),
    language(
        "ruby rb",
        "#",
        NONE,
        "\"'",
        "",
        "and begin break case class def do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true \
        undef unless until when while yield",
    ),
    language(
        "perl pl",
        "#",
        NONE,
        "\"'",
        "",
        "and do else elsif eq for foreach if last local my ne next no not or our package return sub unless until use while",
    ),
    language(
        "r s splus",
        "#",
        NONE,
        "\"'",
        "",
        "break else FALSE for function if in Inf NA NaN next NULL repeat return TRUE while",
    ),
    language(
        "julia jl",
        "#",
        ("#=", "=#"),
        "\"",
        "\"\"\"",
        "abstract baremodule begin break catch const continue do else elseif end export false finally for function global if import in let local macro \
        module mutable nothing quote return struct true try using where while",
    ),
    language(
        "matlab octave",
        "%",
        ("%{", "%}"),
        "\"'",
        "",
        "break case catch classdef continue else elseif end endfunction for function global if methods otherwise parfor persistent properties return \
        switch true false try while",
    ),
    language(
        "lua",
        "--",
        ("--[[", "]]"),
        "\"'",
        "",
        "and break do else elseif end false for function goto if in local nil not or repeat return then true until while",
    ),
    language(
        "haskell hs",
        "--",
        ("{-", "-}"),
        "\"",
        "",
        "case class data default deriving do else forall if import in infix infixl infixr instance let module newtype of then type where",
    ),
    language(
        "sql mysql postgresql plsql",
        "--",
        SLASHES,
        "'\"",
        "",
        "ADD ALL ALTER AND AS ASC BEGIN BETWEEN BY CASE CHECK COLUMN COMMIT CONSTRAINT CREATE CROSS DATABASE DEFAULT DELETE DESC DISTINCT DROP ELSE END \
        EXISTS FALSE FOREIGN FROM FULL FUNCTION GROUP HAVING IF IN INDEX INNER INSERT INTO IS JOIN KEY LEFT LIKE LIMIT NOT NULL ON OR ORDER OUTER \
        PRIMARY REFERENCES RETURNING RIGHT ROLLBACK SELECT SET TABLE THEN TO TRANSACTION TRIGGER TRUE UNION UNIQUE UPDATE USING VALUES VIEW WHEN \
        WHERE WITH",
    ),
    language(
        "fortran f90 f95",
        "!",
        NONE,
        "\"'",
        "",
        "ALLOCATE ALLOCATABLE CALL CASE CHARACTER COMPLEX CONTAINS CYCLE DEALLOCATE DIMENSION DO ELSE ELSEIF END ENDDO ENDIF EXIT FUNCTION IF IMPLICIT \
        IN INTEGER INTENT LOGICAL MODULE NONE ONLY OUT PARAMETER PRINT PROGRAM READ REAL RESULT RETURN SELECT STOP SUBROUTINE THEN TYPE USE WHERE \
        WHILE WRITE",
    ),
    language("tex latex", "%", NONE, "", "", ""),
    language(
        "make makefile gnumake cmake",
        "#",
        NONE,
        "\"",
        "",
        "else endif export ifdef ifeq ifndef ifneq include define endef",
    ),
    language("yaml yml toml ini", "#", NONE, "\"'", "", "true false null yes no"),
];

/// Case does not matter for these.
fn folds(language: &Language) -> bool {
    matches!(language.names.split(' ').next(), Some("sql" | "fortran"))
}

/// A language by a name of `listings` or `minted`. `delegated` leaves out those
/// that an editor can do itself.
pub fn find(name: &str, delegated: bool) -> Option<&'static Language> {
    let name = name.trim_matches([' ', '{', '}']).to_ascii_lowercase();
    // `[LaTeX]TeX`: a dialect.
    let plain = name.rsplit(']').next().unwrap_or_default().trim();
    let skip = if delegated { OFTEN } else { 0 };
    let known =
        |name: &str| LANGUAGES[skip..].iter().find(|language| language.names.split(' ').any(|known| known == name));
    known(&name).or_else(|| known(plain).filter(|_| !name.contains("sharp")))
}

/// The language of a listing by its head: `\begin{minted}[..]{python}`,
/// `\begin{lstlisting}[language=C]`. `None` if it does not say.
pub fn named(head: &str) -> Option<&str> {
    let (name, rest) = head.strip_prefix("\\begin{")?.split_once('}')?;
    match name {
        "minted" | "minted*" => Some(rest.trim_end().strip_suffix('}')?.rsplit('{').next().unwrap_or_default()),
        "pycode" | "pyconsole" | "pyblock" | "sageblock" | "sagesilent" => Some("python"),
        "luacode" | "luacode*" => Some("lua"),
        "asy" | "asydef" => Some("cpp"),
        _ => option(rest).or(name.strip_suffix("code").filter(|name| !name.is_empty())),
    }
}

/// The value of `language=` in the options of `\lstset` or of a listing.
pub fn option(options: &str) -> Option<&str> {
    let mut rest = options;
    loop {
        let at = rest.find("language")?;
        let alone = !rest[..at].ends_with(|before: char| before.is_alphanumeric());
        rest = &rest[at + "language".len()..];
        if let Some(value) = rest.trim_start().strip_prefix('=').filter(|_| alone) {
            let value = value.trim_start();
            let end = match value.starts_with('{') {
                true => value.find('}')? + 1,
                // In `[Sharp]C`, the bracket is not the end of the options.
                false => {
                    let from = if value.starts_with('[') { value.find(']')? + 1 } else { 0 };
                    from + value[from..].find([',', ']', '}', '\n', '%']).unwrap_or(value.len() - from)
                }
            };
            return Some(value[..end].trim());
        }
    }
}

pub fn paint(language: &Language, text: &str, base: usize, push: &mut impl FnMut(u32, u32, Paint, u8)) {
    let bytes = text.as_bytes();
    let folds = folds(language);
    let keywords: HashSet<&str> = language.keywords.split_ascii_whitespace().collect();
    let line_end = |at: usize| memchr::memchr2(b'\n', b'\r', &bytes[at..]).map_or(bytes.len(), |end| at + end);
    // An editor may not show pieces of several lines.
    let mut push = |mut start: usize, end: usize, paint: Paint| {
        while start < end {
            let stop = line_end(start).min(end);
            push((base + start) as u32, (base + stop) as u32, paint, 0);
            start = stop + 1;
        }
    };
    let closed = |from: usize, close: &str| text[from..].find(close).map_or(text.len(), |at| from + at + close.len());
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let rest = &text[at..];
        let (open, close) = language.block;
        if !open.is_empty() && rest.starts_with(open) {
            at = closed(at + open.len(), close);
            push(start, at, Paint::Comment);
        } else if !language.line.is_empty() && rest.starts_with(language.line) {
            at = line_end(at);
            push(start, at, Paint::Comment);
        } else if let Some(quote) = language.long.split_ascii_whitespace().find(|quote| rest.starts_with(quote)) {
            at = closed(at + quote.len(), quote);
            push(start, at, Paint::String);
        } else if language.quotes.as_bytes().contains(&bytes[at]) {
            let end = line_end(at);
            at += 1;
            while at < end && bytes[at] != bytes[start] {
                at += if bytes[at] == b'\\' { 2 } else { 1 };
            }
            at = text.ceil_char_boundary((at + 1).min(end));
            push(start, at, Paint::String);
        } else if bytes[at].is_ascii_digit() {
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || matches!(bytes[at], b'.' | b'_')) {
                at += 1;
            }
            push(start, at, Paint::Number);
        } else if bytes[at].is_ascii_alphabetic() || bytes[at] == b'_' {
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                at += 1;
            }
            let word = &text[start..at];
            let known = if folds { keywords.contains(&*word.to_ascii_uppercase()) } else { keywords.contains(word) };
            if known {
                push(start, at, Paint::Keyword);
            } else if at - start > 1 && bytes.get(at) == Some(&b'\'') {
                // `a'` is another variable, and `don't` is a word. But `f'` starts a text.
                at += 1;
            }
        } else if bytes[at] == b'\\' && language.names.starts_with("tex") {
            at += 1;
            while at < bytes.len() && bytes[at].is_ascii_alphabetic() {
                at += 1;
            }
            push(start, at, Paint::Macro);
        } else {
            // The bytes of a wide character are none of the signs above.
            at += 1;
            while !text.is_char_boundary(at) {
                at += 1;
            }
        }
    }
}
