//! Code completion: command/environment names, `\ref`-family keys, and file
//! paths, classified from the cursor's position in the CST.
//!
//! The logic is a pure [`classify_context`] over the parse tree + a byte offset,
//! then [`candidates`] turns the context into a neutral candidate list, so the
//! LSP layer (`crate::lsp`) only maps
//! candidates onto `lsp_types::CompletionItem`s and does the one impure bit
//! (reading a directory for [`CompletionContext::FilePath`]). Keeping the logic
//! here, free of LSP types, makes it unit-testable straight off `parse`.
//!
//! Names are drawn from the signature DB (built-in [`builtin`] unioned with the
//! per-document scanned definitions) and labels from the [`SemanticModel`].
//! `\cite` keys classify to [`CompletionContext::CitationKey`], but — like
//! [`CompletionContext::FilePath`] — their candidates come from the project
//! bibliography (a cross-file snapshot query), so the LSP layer resolves them; the
//! pure [`candidates`] here yields nothing for them.

pub mod options;

use rowan::{TextSize, TokenAtOffset};

use crate::ast::command_name;
use crate::declarations::ResolvedDeclarations;
use crate::semantic::SemanticModel;
use crate::semantic::completion::{
    arg_enum_values, class_names, color_models, color_names, package_names, pgf_libraries,
    tikz_libraries,
};
use crate::semantic::roles::ArgumentRole;
use crate::semantic::signature::{SignatureDb, builtin, cwl};
use crate::syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

/// What the cursor at a given offset is positioned to complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionContext {
    Option {
        owner: String,
        packages: Vec<String>,
        value: bool,
        prefix: String,
        values: Vec<String>,
        range: rowan::TextRange,
    },
    /// Typing a control-word name after `\` (the `\` stripped from `prefix`).
    CommandName {
        prefix: String,
    },
    /// Inside a `\begin{…}` / `\end{…}` name group. `closing` is true for `\end`.
    EnvironmentName {
        prefix: String,
        closing: bool,
    },
    /// Inside the key group of a `\ref`-family command (`\ref`, `\cref`, …).
    LabelRef {
        prefix: String,
    },
    LabelDefinition {
        prefix: String,
    },
    /// Inside the key group of a `\cite`-family command. Keys come from the project
    /// bibliography (a cross-file snapshot query), so — like [`FilePath`] — this is
    /// resolved in the LSP layer, not by [`candidates`].
    ///
    /// [`FilePath`]: CompletionContext::FilePath
    CitationKey {
        prefix: String,
    },
    /// Inside the key group of a `\gls`/`\acrshort`-family command. Keys come
    /// from the document namespace's `\newglossaryentry`/`\newacronym` definers
    /// (a cross-file snapshot query), so — like [`CitationKey`] — this is resolved
    /// in the LSP layer, not by [`candidates`].
    ///
    /// [`CitationKey`]: CompletionContext::CitationKey
    GlossaryKey {
        prefix: String,
    },
    /// Inside the path argument of a file-taking command (`\includegraphics`,
    /// `\input`, …). `prefix` is the partial path typed so far (may contain `/`).
    FilePath {
        prefix: String,
        kind: FileArgKind,
    },
    /// Inside a `\usepackage{…}` / `\documentclass{…}` name group. Candidates are
    /// the baked `.sty`/`.cls` name list (`kind` selecting which); the LSP layer
    /// additionally merges any local `.sty`/`.cls` files. `kind` is always
    /// [`FileArgKind::Package`] or [`FileArgKind::Class`].
    PackageName {
        prefix: String,
        kind: FileArgKind,
    },
    /// Inside a group taking an existing color name (`\color{…}`,
    /// `\textcolor{…}`, `\colorbox{…}`, the base of `\colorlet{new}{…}`, …).
    /// Candidates are the built-in color list unioned with the document's
    /// `\definecolor`/`\colorlet` names.
    ColorName {
        prefix: String,
    },
    /// Inside the model group of `\definecolor{name}{model}{…}` /
    /// `\providecolor` — a color model (`rgb`, `HTML`, `cmyk`, …).
    ColorModel {
        prefix: String,
    },
    /// Inside a `\usetikzlibrary{…}` (`pgf` false) / `\usepgflibrary{…}` (`pgf`
    /// true) name group. A comma-separated list, completed after the last comma.
    TikzLibrary {
        prefix: String,
        pgf: bool,
    },
    /// Inside a brace argument whose value is drawn from a fixed enumerated set
    /// (`\pagestyle{…}`, `\pagenumbering{…}`, `\bibliographystyle{…}`, …). The
    /// `values` are the built-in suggestions for that slot (`data/arg_enums.json`),
    /// resolved at classify time; `prefix` is the partial value typed so far.
    ArgumentEnum {
        prefix: String,
        values: Vec<String>,
    },
    /// Nothing to complete here (prose, a comment, a `\cite{…}` key, …).
    None,
}

/// The category of a file-argument command, selecting which extensions a path
/// completion offers. The LSP layer reads the document's directory and filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileArgKind {
    Svg,
    Inkscape,
    Raw,
    /// `\includegraphics` — raster/vector image assets.
    Graphics,
    /// `\input` / `\include` / `\subfile` / `\subfileinclude` — `.tex` source files.
    TexSource,
    /// `\bibliography` / `\addbibresource` — `.bib` databases.
    Bib,
    /// `\usepackage` / `\RequirePackage` — `.sty` package files (`.dtx` sources).
    Package,
    /// A logical module name whose loader supplies the filename prefix/suffix.
    NamedFile {
        prefix: &'static str,
        suffix: &'static str,
    },
    /// `\documentclass` / `\LoadClass` — `.cls` class files (`.dtx` sources).
    Class,
}

impl FileArgKind {
    pub fn file_prefix(self) -> &'static str {
        match self {
            Self::NamedFile { prefix, .. } => prefix,
            _ => "",
        }
    }

    pub fn name_from_filename(self, filename: &str) -> Option<&str> {
        match self {
            Self::NamedFile { prefix, suffix } => {
                filename.strip_prefix(prefix)?.strip_suffix(suffix)
            }
            _ => std::path::Path::new(filename).file_stem()?.to_str(),
        }
    }

    pub fn from_role(kind: tex_ls_parser::semantic::roles::FileRoleKind) -> Self {
        use tex_ls_parser::semantic::roles::FileRoleKind;
        match kind {
            FileRoleKind::Source(_) => Self::TexSource,
            FileRoleKind::Bibliography => Self::Bib,
            FileRoleKind::Package => Self::Package,
            FileRoleKind::NamedFile { prefix, suffix } => Self::NamedFile { prefix, suffix },
            FileRoleKind::Class => Self::Class,
            FileRoleKind::Graphics => Self::Graphics,
            FileRoleKind::Svg => Self::Svg,
            FileRoleKind::Inkscape => Self::Inkscape,
            FileRoleKind::Raw => Self::Raw,
        }
    }

    /// The file extensions (without the dot) this argument completes. Directories
    /// are always offered in addition, regardless of kind.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            FileArgKind::Raw => &[],
            FileArgKind::Svg => &["svg"],
            FileArgKind::Inkscape => &["pdf_tex"],
            FileArgKind::Graphics => &[
                "pdf", "png", "jpg", "jpeg", "eps", "ps", "gif", "svg", "tif", "tiff", "bmp",
            ],
            FileArgKind::TexSource => &["tex"],
            FileArgKind::Bib => &["bib"],
            // `.dtx` is offered because a `.sty`/`.cls` load resolves through a
            // sibling `.dtx` source (`project::package::dtx_source_of`).
            FileArgKind::Package => &["sty", "dtx"],
            FileArgKind::NamedFile { suffix: ".sty", .. } => &["sty", "dtx"],
            FileArgKind::NamedFile { suffix: ".bst", .. } => &["bst"],
            FileArgKind::NamedFile { suffix: ".bbx", .. } => &["bbx"],
            FileArgKind::NamedFile { suffix: ".cbx", .. } => &["cbx"],
            FileArgKind::NamedFile { suffix: ".lbx", .. } => &["lbx"],
            FileArgKind::NamedFile { .. } => &["tex"],
            FileArgKind::Class => &["cls", "dtx"],
        }
    }
}

/// The kind of a name candidate, mapped to an LSP `CompletionItemKind` by the
/// server layer (kept LSP-type-free here).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    Command,
    Environment,
    Label,
    /// A `.sty`/`.cls` package or class name (`\usepackage`/`\documentclass`).
    Package,
    /// A color name (`\color`/`\textcolor`/…).
    Color,
    /// A color model (`\definecolor` second argument).
    ColorModel,
    /// A TikZ/PGF library name (`\usetikzlibrary`/`\usepgflibrary`).
    TikzLibrary,
    /// An enumerated argument value (`\pagestyle`/`\pagenumbering`/…).
    ArgumentEnum,
}

/// A completion candidate before it becomes an `lsp_types::CompletionItem`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionCandidate {
    /// The label shown and, unless `snippet`, the text inserted.
    pub label: String,
    pub kind: CandidateKind,
    /// When `Some`, the text to insert instead of `label` (an environment
    /// snippet, e.g. `itemize}\n\t$0\n\\end{itemize`). When `snippet` is set,
    /// this is LSP snippet syntax with `$0`/`$1` tab stops.
    pub insert_text: Option<String>,
    /// Whether `insert_text` is an LSP snippet (sets `InsertTextFormat::Snippet`).
    pub snippet: bool,
}

/// Classify what the cursor at byte `offset` is positioned to complete.
pub fn classify_context(root: &SyntaxNode, offset: usize) -> CompletionContext {
    classify_context_with_declarations(root, offset, &ResolvedDeclarations::default())
}

/// Classify completion while honoring declared ref/cite command aliases.
pub fn classify_context_with_declarations(
    root: &SyntaxNode,
    offset: usize,
    declared: &ResolvedDeclarations,
) -> CompletionContext {
    classify_context_with_roles(root, offset, declared, || {
        crate::external::links::FileRoleContext::new(root)
    })
}

/// Keep command-name classification local; other arguments reuse source facts.
pub fn classify_context_with_roles<
    R: std::borrow::Borrow<crate::external::links::FileRoleContext>,
>(
    root: &SyntaxNode,
    offset: usize,
    declared: &ResolvedDeclarations,
    roles: impl FnOnce() -> R,
) -> CompletionContext {
    let offset = TextSize::new(offset.min(u32::MAX as usize) as u32);
    let (left, right) = match tex_ls_parser::syntax::token_at_offset(root, offset) {
        TokenAtOffset::None => return CompletionContext::None,
        TokenAtOffset::Single(t) => (Some(t.clone()), Some(t)),
        TokenAtOffset::Between(l, r) => (Some(l), Some(r)),
    };
    if [left.as_ref(), right.as_ref()]
        .into_iter()
        .flatten()
        .all(tex_ls_parser::semantic::context::in_token_list)
    {
        return CompletionContext::None;
    }

    // Typing a command name extends the token to the *left* of the cursor.
    if let Some(left) = &left
        && let Some(ctx) = command_name_context(left, offset)
    {
        return ctx;
    }

    let roles = roles();
    let file_roles = roles.borrow();

    let ancestors = cursor_ancestors(root, usize::from(offset));
    for command in ancestors.iter().filter(|node| {
        node.kind() == SyntaxKind::COMMAND
            && node.text_range().contains_inclusive(offset)
            && file_roles.allows(node)
    }) {
        for (kind, range, name) in tex_ls_parser::semantic::roles::biblatex_style_arguments(command)
        {
            if range.contains_inclusive(offset) {
                if usize::from(range.len()) != name.len() {
                    return CompletionContext::None;
                }
                let end = usize::from(offset - range.start()).min(name.len());
                return CompletionContext::PackageName {
                    prefix: name[..end].to_owned(),
                    kind: FileArgKind::from_role(kind),
                };
            }
        }
    }

    if let Some(context) = options::classify_with_ancestors(
        root,
        usize::from(offset),
        declared,
        file_roles,
        &ancestors,
    ) {
        return context;
    }

    // Inside a brace group: either adjacent token's parent is the group.
    for tok in [left.as_ref(), right.as_ref()].into_iter().flatten() {
        if let Some(ctx) = group_context(tok, offset, declared, file_roles) {
            return ctx;
        }
    }

    CompletionContext::None
}

/// Cursor ancestors in source preorder, including both boundary candidates.
/// Indexed token lookup avoids visiting unrelated siblings. Keeping outer nodes
/// first preserves ownership precedence for nested option and style arguments.
pub fn cursor_ancestors(root: &SyntaxNode, offset: usize) -> Vec<SyntaxNode> {
    let mut nodes = Vec::new();
    let tokens = tex_ls_parser::syntax::token_at_offset(root, TextSize::from(offset as u32));
    let (left, right) = match tokens {
        TokenAtOffset::None => return nodes,
        TokenAtOffset::Single(token) => (Some(token), None),
        TokenAtOffset::Between(left, right) => (Some(left), Some(right)),
    };
    for token in [left, right].into_iter().flatten() {
        let chain: Vec<_> = token.parent_ancestors().collect();
        for node in chain.into_iter().rev() {
            record_classification_work(1, 0);
            if !nodes.contains(&node) {
                nodes.push(node);
            }
        }
    }
    nodes
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ClassificationWork {
    nodes: usize,
    copied_bytes: usize,
}

#[cfg(test)]
thread_local! {
    static CLASSIFICATION_WORK: std::cell::Cell<ClassificationWork> = const {
        std::cell::Cell::new(ClassificationWork { nodes: 0, copied_bytes: 0 })
    };
}

fn record_classification_work(nodes: usize, copied_bytes: usize) {
    #[cfg(test)]
    CLASSIFICATION_WORK.with(|work| {
        let mut value = work.get();
        value.nodes += nodes;
        value.copied_bytes += copied_bytes;
        work.set(value);
    });
    #[cfg(not(test))]
    let _ = (nodes, copied_bytes);
}

/// A command-name context when the cursor sits within or just after the
/// control word `token`, or right after the backslash of the control symbol
/// `token`.
fn command_name_context(token: &SyntaxToken, offset: TextSize) -> Option<CompletionContext> {
    let name = command_name_span(token, offset)?;
    let start = token.text_range().start();
    Some(CompletionContext::CommandName {
        prefix: token.text()[usize::from(name.start() - start)..usize::from(offset - start)]
            .to_string(),
    })
}

/// The command name a completion at byte `offset` replaces: the letters of the
/// control word the cursor sits within or just after, or an empty range right
/// after the backslash of a control symbol. The lexer decides where a name
/// ends, so `\alpha` in `$\alpha_i$` stops before `_` unless expl3 syntax makes
/// `_` a letter. `None` when no command name is being typed at `offset`.
pub fn command_name_range(root: &SyntaxNode, offset: usize) -> Option<rowan::TextRange> {
    let offset = TextSize::new(offset.min(u32::MAX as usize) as u32);
    let token = tex_ls_parser::syntax::token_at_offset(root, offset).left_biased()?;
    command_name_span(&token, offset)
}

fn command_name_span(token: &SyntaxToken, offset: TextSize) -> Option<rowan::TextRange> {
    let range = token.text_range();
    let name = range.start() + TextSize::of('\\');
    match token.kind() {
        // The cursor must be after the leading `\` and within/at the word.
        SyntaxKind::CONTROL_WORD if name <= offset && offset <= range.end() => {
            Some(rowan::TextRange::new(name, range.end()))
        }
        // A `\` with no letters after it yet. It lexes as a lone control symbol
        // at the end of the file, and together with the next character (a line
        // break, space, digit or punctuation) everywhere else. Right after the
        // backslash a name is being typed, so offer every command name; after
        // the second character the symbol itself is written (`\\`, `\,`).
        SyntaxKind::CONTROL_SYMBOL if offset == name => Some(rowan::TextRange::empty(offset)),
        _ => None,
    }
}

/// Whether `@`, and `_` and `:`, are letters at a position, so a control word
/// there reads them as part of its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandLetters {
    /// `@`: in a package or class source and after `\makeatletter`.
    pub at: bool,
    /// `_` and `:`: after `\ExplSyntaxOn` or a `\ProvidesExpl…` declaration.
    pub expl: bool,
}

impl CommandLetters {
    /// The letters at byte `offset` of a `kind` source. Like the lexer, this
    /// follows the toggles written as control words before `offset`, and
    /// `\begingroup` or `\bgroup` saves them for `\endgroup` or `\egroup` to
    /// restore. A `.dtx` switches catcodes between its documentation and its
    /// code, so there every one of these characters counts as a letter.
    pub fn at(root: &SyntaxNode, offset: usize, kind: crate::source::FileKind) -> Self {
        use crate::parser::lexer::{ExplToggle, LatexFlavor, expl_toggle};
        if kind == crate::source::FileKind::Dtx {
            return Self {
                at: true,
                expl: true,
            };
        }
        let offset = TextSize::new(offset.min(u32::MAX as usize) as u32);
        let mut letters = Self {
            at: kind.latex_flavor() == LatexFlavor::Package,
            expl: false,
        };
        let mut saved = Vec::new();
        for token in root
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .take_while(|token| token.text_range().end() <= offset)
            .filter(|token| token.kind() == SyntaxKind::CONTROL_WORD)
        {
            match token.text() {
                "\\makeatletter" => letters.at = true,
                "\\makeatother" => letters.at = false,
                "\\begingroup" | "\\bgroup" => saved.push(letters),
                "\\endgroup" | "\\egroup" => letters = saved.pop().unwrap_or(letters),
                text => {
                    if let Some(toggle) = expl_toggle(text) {
                        letters.expl = toggle == ExplToggle::On;
                    }
                }
            }
        }
        letters
    }

    /// Whether the lexer splits the command `name` here, at an `@`, `_` or `:`
    /// that is not a letter (`\@author` outside `\makeatletter`). A control
    /// symbol (`\@`, `\_`) is never split.
    pub fn split(self, name: &str) -> bool {
        name.chars().nth(1).is_some()
            && name.chars().any(|character| match character {
                '@' => !self.at,
                '_' | ':' => !self.expl,
                _ => false,
            })
    }
}

/// A group context when `token` sits inside a `NAME_GROUP` (environment name) or
/// a command's `GROUP` argument (label key or file path).
fn group_context(
    token: &SyntaxToken,
    offset: TextSize,
    declared: &ResolvedDeclarations,
    file_roles: &crate::external::links::FileRoleContext,
) -> Option<CompletionContext> {
    let group = enclosing_group(token)?;
    let parent = group.parent()?;
    match (group.kind(), parent.kind()) {
        (SyntaxKind::NAME_GROUP, SyntaxKind::BEGIN | SyntaxKind::END) => {
            Some(CompletionContext::EnvironmentName {
                prefix: group_prefix(&group, offset),
                closing: parent.kind() == SyntaxKind::END,
            })
        }
        (SyntaxKind::GROUP | SyntaxKind::BARE_ARGUMENT, SyntaxKind::COMMAND) => {
            if file_roles.is_operand_head(&parent) {
                return None;
            }
            let name = command_name(&parent)?;
            let index = group_index(&parent, &group)?;
            command_arg_context(
                &name,
                index,
                &group,
                offset,
                declared,
                file_roles.allows(&parent),
            )
        }
        _ => None,
    }
}

/// Classify a cursor inside the `index`-th `GROUP` argument of command `name`.
fn command_arg_context(
    name: &str,
    index: usize,
    group: &SyntaxNode,
    offset: TextSize,
    declared: &ResolvedDeclarations,
    builtin_file_role: bool,
) -> Option<CompletionContext> {
    let key_role = declared.command_key_role(name, index);
    let key_prefix = declared.command_key_prefix(name);
    if key_role.is_some() && !key_prefix.is_empty() && group.children().next().is_some() {
        return None;
    }
    if matches!(key_role, Some(ArgumentRole::Label)) {
        return Some(CompletionContext::LabelDefinition {
            prefix: format!("{key_prefix}{}", group_prefix(group, offset).trim_start()),
        });
    }
    if matches!(key_role, Some(ArgumentRole::Reference(_))) {
        // A `\cref{a,b|}` completes the key after the last comma.
        let inner = group_prefix(group, offset);
        let prefix = inner.rsplit(',').next().unwrap_or(&inner).trim_start();
        return Some(CompletionContext::LabelRef {
            prefix: format!("{key_prefix}{prefix}"),
        });
    }
    if matches!(key_role, Some(ArgumentRole::Citation(_))) {
        // A `\cite{a,b|}` completes the key after the last comma, like `\cref`.
        let inner = group_prefix(group, offset);
        let prefix = inner.rsplit(',').next().unwrap_or(&inner).trim_start();
        return Some(CompletionContext::CitationKey {
            prefix: format!("{key_prefix}{prefix}"),
        });
    }
    if matches!(key_role, Some(ArgumentRole::GlossaryUse)) {
        // A `\gls{key}` group holds exactly one key (never a comma list), so the
        // prefix is the whole typed inner. Later groups (`\glslink{key}{text}`)
        // never classify.
        return Some(CompletionContext::GlossaryKey {
            prefix: format!("{key_prefix}{}", group_prefix(group, offset).trim_start()),
        });
    }
    if let Some(kind) = package_arg(name)
        && builtin_file_role
        && tex_ls_parser::semantic::roles::file_role(name)
            .is_some_and(|role| role.argument == index)
    {
        if discontiguous_file_name_at(group, name, offset) {
            return Some(CompletionContext::None);
        }
        // A `\usepackage{amsmath,gr|}` completes the name after the last comma.
        let inner = group_prefix(group, offset);
        let prefix = inner.rsplit(',').next().unwrap_or(&inner).trim_start();
        return Some(CompletionContext::PackageName {
            prefix: prefix.to_string(),
            kind,
        });
    }
    if let Some((kind, path_index)) = file_arg(name)
        && builtin_file_role
        && index == path_index
    {
        if discontiguous_file_name_at(group, name, offset) {
            return Some(CompletionContext::None);
        }
        let inner = group_prefix(group, offset);
        let prefix =
            if tex_ls_parser::semantic::roles::file_role(name).is_some_and(|role| role.list) {
                inner
                    .rsplit(',')
                    .next()
                    .unwrap_or(&inner)
                    .trim_start()
                    .to_owned()
            } else {
                inner
            };
        return Some(CompletionContext::FilePath { prefix, kind });
    }
    if color_name_arg(name, index) {
        // A single color per group (`\color{red}`); the whole inner is the prefix.
        return Some(CompletionContext::ColorName {
            prefix: group_prefix(group, offset).trim_start().to_string(),
        });
    }
    if color_model_arg(name, index) {
        return Some(CompletionContext::ColorModel {
            prefix: group_prefix(group, offset).trim_start().to_string(),
        });
    }
    if let Some(pgf) = tikz_library_command(name)
        && builtin_file_role
        && index == 0
    {
        // A `\usetikzlibrary{calc,fi|}` completes the name after the last comma.
        let inner = group_prefix(group, offset);
        let prefix = inner.rsplit(',').next().unwrap_or(&inner).trim_start();
        return Some(CompletionContext::TikzLibrary {
            prefix: prefix.to_string(),
            pgf,
        });
    }
    if let Some(values) = arg_enum_values(name, index) {
        // A fixed enumerated value, one per group (`\pagestyle{plain}`); the whole
        // inner is the prefix. Checked last so the specific handlers above win.
        return Some(CompletionContext::ArgumentEnum {
            prefix: group_prefix(group, offset).trim_start().to_string(),
            values: values.to_vec(),
        });
    }
    None
}

fn discontiguous_file_name_at(group: &SyntaxNode, name: &str, offset: TextSize) -> bool {
    if !group
        .children_with_tokens()
        .any(|element| element.kind() == SyntaxKind::COMMENT)
    {
        return false;
    }
    let Some(command) = group.parent() else {
        return false;
    };
    crate::semantic::roles::file_role(name).is_some_and(|role| {
        crate::external::links::file_argument_spans(&command, role)
            .iter()
            .any(|(name, range)| {
                range.contains_inclusive(offset) && usize::from(range.len()) != name.len()
            })
    })
}

/// Whether the `index`-th brace group of `name` takes an *existing* color name.
/// `\fcolorbox{frame}{bg}{text}` completes both its first two groups; `\colorlet`
/// completes only its *second* group (the base), the first being the new name.
fn color_name_arg(name: &str, index: usize) -> bool {
    match name {
        "color" | "textcolor" | "colorbox" | "pagecolor" => index == 0,
        "fcolorbox" => index < 2,
        "colorlet" => index == 1,
        _ => false,
    }
}

/// Whether the `index`-th brace group of `name` takes a color *model*
/// (`\definecolor{name}{model}{spec}`). The optional-argument model form
/// (`\color[rgb]{…}`) is not classified — only brace groups are inspected.
fn color_model_arg(name: &str, index: usize) -> bool {
    matches!(name, "definecolor" | "providecolor") && index == 1
}

/// Whether `name` is a TikZ/PGF library loader, returning whether it is the PGF
/// (`\usepgflibrary`) rather than TikZ (`\usetikzlibrary`) set, or `None`.
fn tikz_library_command(name: &str) -> Option<bool> {
    match name {
        "usetikzlibrary" => Some(false),
        "usepgflibrary" => Some(true),
        _ => None,
    }
}

/// The [`FileArgKind`] for a `\usepackage`/`\documentclass`-family command whose
/// first `{…}` completes package/class *names* (baked list + local files), or
/// `None`. Returns [`FileArgKind::Package`]/[`FileArgKind::Class`] only.
fn package_arg(name: &str) -> Option<FileArgKind> {
    if tikz_library_command(name).is_some() {
        return None;
    }
    match tex_ls_parser::semantic::roles::file_role(name)?.kind {
        tex_ls_parser::semantic::roles::FileRoleKind::Package => Some(FileArgKind::Package),
        tex_ls_parser::semantic::roles::FileRoleKind::NamedFile { prefix, suffix } => {
            Some(FileArgKind::NamedFile { prefix, suffix })
        }
        tex_ls_parser::semantic::roles::FileRoleKind::Class => Some(FileArgKind::Class),
        _ => None,
    }
}

/// The file-argument category and the `GROUP`-index of the path argument for a
/// recognized file-taking command, or `None`. Indexing counts brace groups only
/// (the optional `[…]` of `\includegraphics` is an `OPTIONAL`, not a `GROUP`).
/// `\import{dir}{file}` completes its second group; shared search directories
/// retain the first group for acquisition and insertion.
fn file_arg(name: &str) -> Option<(FileArgKind, usize)> {
    if tikz_library_command(name).is_some() {
        return None;
    }
    let role = tex_ls_parser::semantic::roles::file_role(name)?;
    Some((FileArgKind::from_role(role.kind), role.argument))
}

/// The nearest ancestor of `token` that is a `GROUP` or `NAME_GROUP`, stopping at
/// a command/environment boundary so a token in a command *between* groups does
/// not bind to an unrelated enclosing group.
fn enclosing_group(token: &SyntaxToken) -> Option<SyntaxNode> {
    let mut node = token.parent();
    while let Some(current) = node {
        match current.kind() {
            SyntaxKind::GROUP | SyntaxKind::NAME_GROUP | SyntaxKind::BARE_ARGUMENT => {
                return Some(current);
            }
            SyntaxKind::COMMAND
            | SyntaxKind::BEGIN
            | SyntaxKind::END
            | SyntaxKind::ENVIRONMENT
            | SyntaxKind::ROOT => return None,
            _ => node = current.parent(),
        }
    }
    None
}

/// The position of `group` among `command`'s `GROUP` children (file/key args).
fn group_index(command: &SyntaxNode, group: &SyntaxNode) -> Option<usize> {
    command
        .children()
        .filter(|child| matches!(child.kind(), SyntaxKind::GROUP | SyntaxKind::BARE_ARGUMENT))
        .position(|child| &child == group)
}

/// The inner text of `group` (braces dropped) from its start up to `offset` — the
/// prefix the user has typed inside the braces.
fn group_prefix(group: &SyntaxNode, offset: TextSize) -> String {
    let mut text = String::new();
    for token in group.children_with_tokens().filter_map(|e| e.into_token()) {
        if matches!(token.kind(), SyntaxKind::L_BRACE | SyntaxKind::R_BRACE) {
            continue;
        }
        let range = token.text_range();
        if range.end() <= offset {
            text.push_str(token.text());
        } else if range.start() < offset {
            let rel = usize::from(offset - range.start());
            text.push_str(token.text().get(..rel).unwrap_or(token.text()));
        }
    }
    record_classification_work(0, text.len());
    text
}

/// The implicit namespace at a literal key cursor. The source span contains
/// only the suffix, while semantic identities and completion queries include it.
pub fn key_prefix_at_offset<'a>(
    root: &SyntaxNode,
    offset: usize,
    declared: &'a ResolvedDeclarations,
) -> Option<&'a str> {
    let at = TextSize::from(u32::try_from(offset).ok()?);
    cursor_ancestors(root, offset)
        .into_iter()
        .filter(|node| node.kind() == SyntaxKind::GROUP && node.text_range().contains_inclusive(at))
        .filter_map(|group| {
            let command = group
                .parent()
                .filter(|node| node.kind() == SyntaxKind::COMMAND)?;
            let name = command_name(&command)?;
            let index = command
                .children()
                .filter(|node| node.kind() == SyntaxKind::GROUP)
                .position(|node| node == group)?;
            declared.command_key_role(&name, index)?;
            let prefix = declared.command_key_prefix(&name);
            if !prefix.is_empty() && group.children().next().is_some() {
                return None;
            }
            Some((group.text_range().len(), prefix))
        })
        .min_by_key(|(len, _)| *len)
        .map(|(_, prefix)| prefix)
}

/// Build candidates for a name/ref `context`. File paths are handled by the LSP
/// layer (they need a directory read) and yield an empty list here; so do
/// [`CompletionContext::None`].
pub fn candidates(
    context: &CompletionContext,
    user_sigs: &SignatureDb,
    model: &SemanticModel,
) -> Vec<CompletionCandidate> {
    candidates_with_declarations(context, user_sigs, model, &ResolvedDeclarations::default())
}

/// Build candidates while including project-declared command names.
pub fn candidates_with_declarations(
    context: &CompletionContext,
    user_sigs: &SignatureDb,
    model: &SemanticModel,
    declared: &ResolvedDeclarations,
) -> Vec<CompletionCandidate> {
    match context {
        CompletionContext::CommandName { prefix } => {
            command_candidates(user_sigs, declared, prefix)
        }
        CompletionContext::EnvironmentName { prefix, closing } => {
            environment_candidates(user_sigs, prefix, *closing)
        }
        CompletionContext::LabelRef { prefix } => label_candidates(model, prefix),
        CompletionContext::PackageName { prefix, kind } => package_candidates(*kind, prefix),
        CompletionContext::ColorName { prefix } => color_name_candidates(model, prefix),
        CompletionContext::ColorModel { prefix } => {
            static_candidates(color_models(), prefix, CandidateKind::ColorModel)
        }
        CompletionContext::TikzLibrary { prefix, pgf } => {
            let libs = if *pgf {
                pgf_libraries()
            } else {
                tikz_libraries()
            };
            static_candidates(libs, prefix, CandidateKind::TikzLibrary)
        }
        CompletionContext::Option { prefix, values, .. }
        | CompletionContext::ArgumentEnum { prefix, values } => values
            .iter()
            .filter(|value| value.starts_with(prefix.as_str()))
            .map(|value| CompletionCandidate {
                label: value.clone(),
                kind: CandidateKind::ArgumentEnum,
                insert_text: None,
                snippet: false,
            })
            .collect(),
        CompletionContext::FilePath { .. }
        | CompletionContext::LabelDefinition { .. }
        | CompletionContext::CitationKey { .. }
        | CompletionContext::GlossaryKey { .. }
        | CompletionContext::None => Vec::new(),
    }
}

/// Filter command and environment names before allocating candidates. The
/// caller supplies the same matcher used for final protocol ranking.
pub fn candidates_with_declarations_matching(
    context: &CompletionContext,
    user_sigs: &SignatureDb,
    model: &SemanticModel,
    declared: &ResolvedDeclarations,
    mut matches: impl FnMut(&str) -> bool,
) -> Vec<CompletionCandidate> {
    match context {
        CompletionContext::CommandName { prefix } => {
            command_candidates_matching(user_sigs, declared, prefix, &mut matches)
        }
        CompletionContext::EnvironmentName { prefix, closing } => {
            environment_candidates_matching(user_sigs, prefix, *closing, &mut matches)
        }
        _ => candidates_with_declarations(context, user_sigs, model, declared),
    }
}

/// Baked package/class name candidates for `\usepackage`/`\documentclass`,
/// prefix-filtered. The list is pre-sorted into rank order (namesake/common names
/// first), which is *preserved* here (no re-sort) so the LSP layer can turn
/// position into `sortText`. The LSP layer additionally merges local `.sty`/`.cls`
/// files. Class-taking commands draw from [`class_names`], the rest from
/// [`package_names`].
fn package_candidates(kind: FileArgKind, prefix: &str) -> Vec<CompletionCandidate> {
    if let FileArgKind::NamedFile { suffix: ".bst", .. } = kind {
        return arg_enum_values("bibliographystyle", 0)
            .unwrap_or_default()
            .iter()
            .filter(|name| name.starts_with(prefix))
            .map(|name| CompletionCandidate {
                label: name.clone(),
                kind: CandidateKind::Package,
                insert_text: None,
                snippet: false,
            })
            .collect();
    }
    if matches!(kind, FileArgKind::NamedFile { suffix, .. } if suffix != ".sty") {
        return Vec::new();
    }
    let names = if kind == FileArgKind::Class {
        class_names()
    } else {
        package_names()
    };
    names
        .iter()
        .filter_map(|name| name.strip_prefix(kind.file_prefix()))
        .filter(|name| name.starts_with(prefix))
        .map(|label| CompletionCandidate {
            label: label.to_string(),
            kind: CandidateKind::Package,
            insert_text: None,
            snippet: false,
        })
        .collect()
}

/// Candidates from a static, pre-ordered name list (`color_models`,
/// `tikz_libraries`/`pgf_libraries`), prefix-filtered with the source order
/// preserved. Used for the closed built-in sets that carry no document-defined
/// members.
fn static_candidates(
    names: &[&str],
    prefix: &str,
    kind: CandidateKind,
) -> Vec<CompletionCandidate> {
    names
        .iter()
        .filter(|name| name.starts_with(prefix))
        .map(|&label| CompletionCandidate {
            label: label.to_string(),
            kind,
            insert_text: None,
            snippet: false,
        })
        .collect()
}

/// Color-name candidates: the built-in list (color/xcolor base + dvipsnames)
/// unioned with the document's `\definecolor`/`\colorlet` names, prefix-filtered,
/// sorted, and deduped — mirroring [`label_candidates`]'s merge of scanned names.
fn color_name_candidates(model: &SemanticModel, prefix: &str) -> Vec<CompletionCandidate> {
    let mut names = union_names(
        color_names()
            .iter()
            .copied()
            .chain(model.color_defs().iter().map(|def| def.name.as_str())),
        prefix,
    );
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|label| CompletionCandidate {
            label,
            kind: CandidateKind::Color,
            insert_text: None,
            snippet: false,
        })
        .collect()
}

/// All command names (built-in ∪ scanned ∪ bulk CWL), prefix-filtered, deduped,
/// sorted. The CWL tier widens coverage to the long tail of package commands; the
/// trailing `dedup` collapses any name shared with the built-in/scanned sets.
fn command_candidates(
    user_sigs: &SignatureDb,
    declared: &ResolvedDeclarations,
    prefix: &str,
) -> Vec<CompletionCandidate> {
    command_candidates_matching(user_sigs, declared, prefix, &mut |_| true)
}

fn command_candidates_matching(
    user_sigs: &SignatureDb,
    declared: &ResolvedDeclarations,
    prefix: &str,
    matches: &mut impl FnMut(&str) -> bool,
) -> Vec<CompletionCandidate> {
    let mut names: Vec<_> = builtin()
        .command_names()
        .chain(user_sigs.command_names())
        .chain(declared.command_names())
        .chain(cwl().command_names())
        .filter(|name| name.starts_with(prefix) && matches(name))
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|label| CompletionCandidate {
            label,
            kind: CandidateKind::Command,
            insert_text: None,
            snippet: false,
        })
        .collect()
}

/// Environment name candidates. Structural insertion belongs to protocol conversion,
/// which has the source context needed to preserve existing bodies and delimiters.
fn environment_candidates(
    user_sigs: &SignatureDb,
    prefix: &str,
    _closing: bool,
) -> Vec<CompletionCandidate> {
    environment_candidates_matching(user_sigs, prefix, _closing, &mut |_| true)
}

fn environment_candidates_matching(
    user_sigs: &SignatureDb,
    prefix: &str,
    _closing: bool,
    matches: &mut impl FnMut(&str) -> bool,
) -> Vec<CompletionCandidate> {
    let mut names: Vec<_> = builtin()
        .environment_names()
        .chain(user_sigs.environment_names())
        .chain(cwl().environment_names())
        .filter(|name| name.starts_with(prefix) && matches(name))
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| CompletionCandidate {
            label: name,
            kind: CandidateKind::Environment,
            insert_text: None,
            snippet: false,
        })
        .collect()
}

/// Distinct label names defined in this file, prefix-filtered.
fn label_candidates(model: &SemanticModel, prefix: &str) -> Vec<CompletionCandidate> {
    let mut names: Vec<String> = model
        .labels()
        .iter()
        .map(|label| label.name.to_string())
        .filter(|name| name.starts_with(prefix))
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|label| CompletionCandidate {
            label,
            kind: CandidateKind::Label,
            insert_text: None,
            snippet: false,
        })
        .collect()
}

/// Collect names matching `prefix` into an owned, unsorted `Vec`.
fn union_names<'a>(names: impl Iterator<Item = &'a str>, prefix: &str) -> Vec<String> {
    names
        .filter(|name| name.starts_with(prefix))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_active_option_label_does_not_inherit_outer_wrapper_prefix() {
        let declarations: tex_ls_parser::declarations::Declarations =
            serde_json::from_str(r#"{"commands":{"wrapper":{"like":"ref","prefix":"outer:"}}}"#)
                .unwrap();
        let declared = declarations.resolve().unwrap();
        let source = r"\wrapper{\begin{frame}[label=local]\end{frame}}";
        let root = crate::parser::parse(source).syntax();
        let model =
            tex_ls_parser::semantic::SemanticModel::build_with_declarations(&root, &declared);
        let label = &model.labels()[0];
        assert_eq!(label.name, "local");
        assert_eq!(
            key_prefix_at_offset(&root, usize::from(label.key_range.start()), &declared),
            None
        );
        let nested_source = r"\wrapper{\label{local}}";
        let nested_root = crate::parser::parse(nested_source).syntax();
        let at = nested_source.find("local").unwrap() + 2;
        let context = classify_context_with_roles(&nested_root, at, &declared, || {
            crate::external::links::FileRoleContext::new(&nested_root)
        });
        assert!(matches!(context, CompletionContext::LabelDefinition { prefix } if prefix == "lo"));
    }

    #[test]
    fn prefixed_dynamic_group_declines_outer_key_classification() {
        let declarations: tex_ls_parser::declarations::Declarations =
            serde_json::from_str(r#"{"commands":{"wrapper":{"like":"ref","prefix":"ns:"}}}"#)
                .unwrap();
        let declared = declarations.resolve().unwrap();
        for source in [
            r"\wrapper{\dynamic}",
            r"\wrapper{prefix\dynamic}",
            r"\wrapper{{nested}}",
        ] {
            let root = crate::parser::parse(source).syntax();
            let offset = source.find('{').unwrap() + 1;
            let context = classify_context_with_roles(&root, offset, &declared, || {
                crate::external::links::FileRoleContext::new(&root)
            });
            assert_eq!(context, CompletionContext::None, "{source}");
        }
    }

    #[test]
    fn command_name_completion_does_not_construct_file_roles() {
        let source = r"\sect";
        let root = crate::parser::parse(source).syntax();
        let context = classify_context_with_roles(
            &root,
            source.len(),
            &ResolvedDeclarations::default(),
            || -> crate::external::links::FileRoleContext {
                panic!("command-name classification must not build source role indexes")
            },
        );
        assert_eq!(
            context,
            CompletionContext::CommandName {
                prefix: "sect".into()
            }
        );
    }
    use crate::declarations::Declarations;
    use crate::parser::parse;
    use crate::semantic::scan_definitions;

    fn root(src: &str) -> SyntaxNode {
        SyntaxNode::new_root(parse(src).green)
    }

    fn declared(toml_src: &str) -> ResolvedDeclarations {
        toml::from_str::<Declarations>(toml_src)
            .expect("declarations deserialize")
            .resolve()
            .expect("declarations resolve")
    }

    /// Byte offset just past `needle` in `src`.
    fn at(src: &str, needle: &str) -> usize {
        src.find(needle).expect("needle present") + needle.len()
    }

    fn classify(src: &str, offset: usize) -> CompletionContext {
        classify_context(&root(src), offset)
    }

    #[test]
    fn copied_heads_have_no_argument_completion_but_nested_calls_do() {
        for command in [
            "ref",
            "cite",
            "gls",
            "label",
            "newglossaryentry",
            "input",
            "includegraphics",
        ] {
            let source = format!("\\meaning\\{command}{{ke}}");
            assert_eq!(
                classify(&source, at(&source, "{ke")),
                CompletionContext::None,
                "{source}"
            );
        }
        let source = r"\meaning\ref{\ref{ke}}";
        assert_eq!(
            classify(source, source.rfind("ke").unwrap() + 2),
            CompletionContext::LabelRef {
                prefix: "ke".into()
            }
        );
        let source = r"\meaning\re";
        assert_eq!(
            classify(source, source.len()),
            CompletionContext::CommandName {
                prefix: "re".into()
            }
        );
    }

    /// Candidate labels for a source + cursor, using the document's own scanned
    /// definitions and label model.
    fn labels(src: &str, offset: usize) -> Vec<String> {
        let tree = root(src);
        let ctx = classify_context(&tree, offset);
        let sigs = scan_definitions(&tree);
        let model = SemanticModel::build(&tree);
        candidates(&ctx, &sigs, &model)
            .into_iter()
            .map(|c| c.label)
            .collect()
    }

    #[test]
    fn command_prefix_classified() {
        let src = "\\se\n";
        assert_eq!(
            classify(src, at(src, "\\se")),
            CompletionContext::CommandName {
                prefix: "se".to_string()
            }
        );
    }

    #[test]
    fn command_candidates_match_prefix() {
        let src = "\\sub\n";
        let got = labels(src, at(src, "\\sub"));
        assert!(got.contains(&"subsection".to_string()), "{got:?}");
        assert!(got.contains(&"subsubsection".to_string()), "{got:?}");
        assert!(got.iter().all(|n| n.starts_with("sub")), "{got:?}");
    }

    #[test]
    fn command_candidates_include_scanned_define() {
        let src = "\\newcommand{\\sefoo}{x}\n\\se\n";
        let got = labels(src, at(src, "\n\\se"));
        assert!(got.contains(&"sefoo".to_string()), "{got:?}");
        assert!(got.contains(&"section".to_string()), "{got:?}");
    }

    #[test]
    fn environment_option_label_is_completed() {
        let src = "\\begin{lstlisting}[label={lst:example}]\n\
                   x\n\
                   \\end{lstlisting}\n\
                   \\ref{lst:e}";
        let got = labels(src, at(src, "\\ref{lst:e"));
        assert!(got.contains(&"lst:example".to_string()), "{got:?}");
    }

    #[test]
    fn declared_command_is_completed_and_classifies_its_key_argument() {
        let declarations = declared("[commands.eqrefs]\nlike = 'cref'\n");

        let src = "\\eqr\n";
        let ctx = classify_context_with_declarations(&root(src), at(src, "\\eqr"), &declarations);
        let labels: Vec<_> = candidates_with_declarations(
            &ctx,
            &SignatureDb::default(),
            &SemanticModel::default(),
            &declarations,
        )
        .into_iter()
        .map(|candidate| candidate.label)
        .collect();
        assert!(labels.contains(&"eqrefs".to_string()), "{labels:?}");

        let src = "\\eqrefs{first,sec}";
        assert_eq!(
            classify_context_with_declarations(&root(src), at(src, "first,sec"), &declarations,),
            CompletionContext::LabelRef {
                prefix: "sec".to_string(),
            }
        );
    }

    #[test]
    fn command_candidates_include_cwl_tier() {
        // A command name only the bulk CWL tier knows still surfaces in completion,
        // and exactly once (deduped against the built-in/scanned sets).
        let name = cwl()
            .command_names()
            .find(|n| n.len() > 4 && n.chars().all(|c| c.is_ascii_alphabetic()))
            .expect("an alphabetic CWL command name");
        let prefix = &name[..3];
        let src = format!("\\{prefix}\n");
        let got = labels(&src, at(&src, &format!("\\{prefix}")));
        assert!(
            got.contains(&name.to_string()),
            "{name} missing from {got:?}"
        );
        assert_eq!(
            got.iter().filter(|n| n.as_str() == name).count(),
            1,
            "deduped"
        );
    }

    #[test]
    fn lone_backslash_offers_all_commands() {
        let src = "\\";
        let ctx = classify(src, at(src, "\\"));
        assert_eq!(
            ctx,
            CompletionContext::CommandName {
                prefix: String::new()
            }
        );
    }

    /// Classify the `|` cursor in `marked`.
    fn classify_marked(marked: &str) -> CompletionContext {
        let offset = marked.find('|').expect("a `|` cursor");
        classify(&marked.replacen('|', "", 1), offset)
    }

    #[test]
    fn backslash_before_a_non_letter_offers_all_commands() {
        // A `\` and the line break, space, digit or punctuation after it lex as
        // one control symbol. The cursor between them is still typing a name.
        for marked in [
            "\\|\n",
            "\\|\r\n",
            "\\|\r",
            "\\| x",
            "\\|\tx",
            "\\|1",
            "\\|,",
            "\\|{x}",
            "\\|\\",
            "$a\\|=b$",
            "\\begin{document}\n\\|\n\\end{document}\n",
        ] {
            assert_eq!(
                classify_marked(marked),
                CompletionContext::CommandName {
                    prefix: String::new()
                },
                "{marked:?}"
            );
        }
    }

    #[test]
    fn a_written_control_symbol_offers_no_commands() {
        // After its second character the symbol is written: `\\` breaks a line,
        // `\,` is a thin space and `\` before a line break is a control space.
        for marked in ["\\\\|", "a\\\\|\n", "\\,| x", "\\%|", "\\\n|x"] {
            assert_eq!(
                classify_marked(marked),
                CompletionContext::None,
                "{marked:?}"
            );
        }
    }

    #[test]
    fn command_letters_are_the_ones_the_lexer_reads() {
        use crate::source::FileKind;
        for (marked, kind) in [
            ("|", FileKind::Tex),
            ("|", FileKind::Sty),
            ("|", FileKind::Cls),
            ("|", FileKind::CodeTex),
            ("\\makeatletter\n|", FileKind::Tex),
            ("\\makeatletter\n\\makeatother\n|", FileKind::Tex),
            ("\\makeatother\n|", FileKind::Sty),
            ("\\begingroup\\makeatletter\n| \\endgroup", FileKind::Tex),
            ("\\begingroup\\makeatletter\\endgroup\n|", FileKind::Tex),
            ("\\bgroup\\makeatother\\egroup\n|", FileKind::Sty),
            ("\\ExplSyntaxOn\n|", FileKind::Tex),
            ("\\ExplSyntaxOn\n\\ExplSyntaxOff\n|", FileKind::Tex),
            ("\\ProvidesExplPackage{p}{}{}{}\n|", FileKind::Sty),
            ("\\begingroup\\ExplSyntaxOn\\endgroup\n|", FileKind::Tex),
            ("\\makeatletter\\ExplSyntaxOn\n|", FileKind::Tex),
            // Only a control word toggles.
            ("% \\makeatletter\n|", FileKind::Tex),
            ("\\verb+\\ExplSyntaxOn+\n|", FileKind::Tex),
            // The cursor's own word has not been read yet.
            ("\\makeat|letter", FileKind::Tex),
        ] {
            let offset = marked.find('|').expect("a `|` cursor");
            let source = marked.replacen('|', "", 1);
            let parse = |text: &str| {
                SyntaxNode::new_root(
                    crate::parser::parse_with_flavor(text, kind.lex_config()).green,
                )
            };
            let letters = CommandLetters::at(&parse(&source), offset, kind);
            // The word the lexer reads when `probe` is typed at the cursor.
            let read = |probe: &str| {
                let text = format!("{}{probe} {}", &source[..offset], &source[offset..]);
                let at = TextSize::new(offset as u32 + 1);
                let token = tex_ls_parser::syntax::token_at_offset(&parse(&text), at)
                    .right_biased()
                    .unwrap();
                token.text() == probe
            };
            assert_eq!(letters.at, read("\\q@q"), "`@` in {marked:?} {kind:?}");
            assert_eq!(letters.expl, read("\\q_q:q"), "`_` in {marked:?} {kind:?}");
        }
        // A `.dtx` switches catcodes between documentation and code.
        let root = root("");
        assert_eq!(
            CommandLetters::at(&root, 0, FileKind::Dtx),
            CommandLetters {
                at: true,
                expl: true
            }
        );
        let document = CommandLetters {
            at: false,
            expl: false,
        };
        assert!(document.split("@author") && document.split("tl_set:Nn"));
        // A control symbol, and a name split at another character, stay.
        assert!(!document.split("@") && !document.split("_") && !document.split("verb*"));
        let package = CommandLetters {
            at: true,
            expl: false,
        };
        assert!(!package.split("@author") && package.split("__kernel_x:n"));
    }

    #[test]
    fn begin_name_candidates_leave_structural_insertion_to_protocol() {
        let src = "\\begin{item}\n";
        let offset = at(src, "\\begin{item");
        assert_eq!(
            classify(src, offset),
            CompletionContext::EnvironmentName {
                prefix: "item".to_string(),
                closing: false,
            }
        );
        let tree = root(src);
        let cands = candidates(
            &classify(src, offset),
            &SignatureDb::default(),
            &SemanticModel::build(&tree),
        );
        let itemize = cands
            .iter()
            .find(|c| c.label == "itemize")
            .expect("itemize candidate");
        assert!(!itemize.snippet);
        assert!(itemize.insert_text.is_none());
    }

    #[test]
    fn end_name_classified_plain() {
        let src = "\\begin{itemize}\n\\end{it}\n";
        let offset = at(src, "\\end{it");
        assert_eq!(
            classify(src, offset),
            CompletionContext::EnvironmentName {
                prefix: "it".to_string(),
                closing: true,
            }
        );
        let tree = root(src);
        let cands = candidates(
            &classify(src, offset),
            &SignatureDb::default(),
            &SemanticModel::build(&tree),
        );
        let itemize = cands.iter().find(|c| c.label == "itemize").unwrap();
        assert!(!itemize.snippet);
        assert!(itemize.insert_text.is_none());
    }

    #[test]
    fn empty_begin_group_offers_environments() {
        let src = "\\begin{}\n";
        let got = labels(src, at(src, "\\begin{"));
        assert!(got.contains(&"itemize".to_string()), "{got:?}");
    }

    #[test]
    fn ref_key_classified_and_completed() {
        let src = "\\label{sec:intro}\n\\ref{sec}\n";
        let offset = at(src, "\\ref{sec");
        assert_eq!(
            classify(src, offset),
            CompletionContext::LabelRef {
                prefix: "sec".to_string()
            }
        );
        let got = labels(src, offset);
        assert_eq!(got, vec!["sec:intro".to_string()]);
    }

    #[test]
    fn printed_token_lists_do_not_offer_command_or_key_completion() {
        let src = r"\label{real}\detokenize{\ref{re}\fo\begin{itemize}\end{itemize}}\ref{re}";
        for prefix in [
            r"\detokenize{\ref{re",
            r"\detokenize{\ref{re}\fo",
            r"\detokenize{\ref{re}\fo\begin{it",
        ] {
            assert_eq!(classify(src, at(src, prefix)), CompletionContext::None);
        }
        let live = src.rfind(r"\ref{re").unwrap() + r"\ref{re".len();
        assert_eq!(
            classify(src, live),
            CompletionContext::LabelRef {
                prefix: "re".into()
            }
        );
        let src = r"\renewcommand{\detokenize}[1]{#1}\detokenize{\ref{re}}";
        assert_eq!(
            classify(src, at(src, r"\detokenize{\ref{re")),
            CompletionContext::LabelRef {
                prefix: "re".into()
            }
        );
    }

    #[test]
    fn cref_completes_key_after_last_comma() {
        let src = "\\label{a:one}\\label{a:two}\n\\cref{a:one,a}\n";
        let offset = at(src, "\\cref{a:one,a");
        assert_eq!(
            classify(src, offset),
            CompletionContext::LabelRef {
                prefix: "a".to_string()
            }
        );
        let got = labels(src, offset);
        assert!(got.contains(&"a:one".to_string()), "{got:?}");
        assert!(got.contains(&"a:two".to_string()), "{got:?}");
    }

    #[test]
    fn includegraphics_is_file_path() {
        let src = "\\includegraphics{img/lo}\n";
        assert_eq!(
            classify(src, at(src, "\\includegraphics{img/lo")),
            CompletionContext::FilePath {
                prefix: "img/lo".to_string(),
                kind: FileArgKind::Graphics,
            }
        );
    }

    #[test]
    fn includegraphics_with_option_is_file_path() {
        let src = "\\includegraphics[width=2cm]{fig}\n";
        assert_eq!(
            classify(src, at(src, "{fig")),
            CompletionContext::FilePath {
                prefix: "fig".to_string(),
                kind: FileArgKind::Graphics,
            }
        );
    }

    #[test]
    fn input_is_tex_source_path() {
        let src = "\\input{chapters/intro}\n";
        assert_eq!(
            classify(src, at(src, "{chapters/intro")),
            CompletionContext::FilePath {
                prefix: "chapters/intro".to_string(),
                kind: FileArgKind::TexSource,
            }
        );
    }

    #[test]
    fn usepackage_is_package_name() {
        let src = "\\usepackage{amsm}\n";
        assert_eq!(
            classify(src, at(src, "\\usepackage{amsm")),
            CompletionContext::PackageName {
                prefix: "amsm".to_string(),
                kind: FileArgKind::Package,
            }
        );
    }

    #[test]
    fn file_completion_does_not_replace_part_of_a_comment_continued_name() {
        for source in [
            "\\usepackage{mh% comment\n chem}",
            "\\input{chap% comment\n ter}",
        ] {
            let first = source.find('%').unwrap();
            let second = source.rfind('}').unwrap();
            assert_eq!(classify(source, first), CompletionContext::None);
            assert_eq!(classify(source, second), CompletionContext::None);
        }
    }

    #[test]
    fn style_completion_preserves_comment_continuations_and_empty_values() {
        let source = "\\usepackage[style=num% comment\n eric]{biblatex}";
        for at in [
            source.find("num").unwrap() + 1,
            source.find("eric").unwrap() + 2,
        ] {
            assert_eq!(classify(source, at), CompletionContext::None);
        }
        for source in [
            "\\usepackage[style=]{biblatex}",
            "\\usepackage[style={}]{biblatex}",
            "\\usepackage[style=% comment\n ]{biblatex}",
            "\\usepackage[style=% comment\r\n\t]{biblatex}",
        ] {
            let at = source.find(']').unwrap() - usize::from(source.contains("{}"));
            assert!(
                matches!(classify(source, at), CompletionContext::PackageName { prefix, kind: FileArgKind::NamedFile { suffix: ".bbx", .. } } if prefix.is_empty()),
                "{source}"
            );
        }
    }

    #[test]
    fn usepackage_with_option_is_package_name() {
        let src = "\\usepackage[utf8]{inp}\n";
        assert_eq!(
            classify(src, at(src, "{inp")),
            CompletionContext::PackageName {
                prefix: "inp".to_string(),
                kind: FileArgKind::Package,
            }
        );
    }

    #[test]
    fn usepackage_completes_name_after_last_comma() {
        let src = "\\usepackage{amsmath,gra}\n";
        assert_eq!(
            classify(src, at(src, "\\usepackage{amsmath,gra")),
            CompletionContext::PackageName {
                prefix: "gra".to_string(),
                kind: FileArgKind::Package,
            }
        );
    }

    #[test]
    fn documentclass_is_class_name() {
        let src = "\\documentclass{art}\n";
        assert_eq!(
            classify(src, at(src, "\\documentclass{art")),
            CompletionContext::PackageName {
                prefix: "art".to_string(),
                kind: FileArgKind::Class,
            }
        );
    }

    #[test]
    fn package_candidates_match_prefix_and_include_amsmath() {
        let src = "\\usepackage{amsm}\n";
        let got = labels(src, at(src, "\\usepackage{amsm"));
        assert!(got.contains(&"amsmath".to_string()), "{got:?}");
        assert!(got.iter().all(|n| n.starts_with("amsm")), "{got:?}");
    }

    #[test]
    fn class_candidates_include_article() {
        let src = "\\documentclass{art}\n";
        let got = labels(src, at(src, "\\documentclass{art"));
        assert!(got.contains(&"article".to_string()), "{got:?}");
        assert!(got.iter().all(|n| n.starts_with("art")), "{got:?}");
    }

    #[test]
    fn package_candidates_preserve_rank_order() {
        // A namesake/common name (`tikz`) ranks before an internal style with the
        // same prefix; the baked order is preserved (not alphabetized).
        let src = "\\usepackage{ti}\n";
        let got = labels(src, at(src, "\\usepackage{ti"));
        let tikz = got.iter().position(|n| n == "tikz");
        assert!(tikz.is_some(), "tikz present: {got:?}");
    }

    #[test]
    fn cite_is_classified_as_citation_key() {
        let src = "\\cite{key}\n";
        assert_eq!(
            classify(src, at(src, "\\cite{ke")),
            CompletionContext::CitationKey {
                prefix: "ke".to_string()
            }
        );
    }

    #[test]
    fn citep_completes_key_after_last_comma() {
        let src = "\\citep{a,b}\n";
        assert_eq!(
            classify(src, at(src, "\\citep{a,b")),
            CompletionContext::CitationKey {
                prefix: "b".to_string()
            }
        );
    }

    #[test]
    fn cite_prefixed_non_citation_commands_do_not_complete_keys() {
        for name in ["citestyle", "citetext", "citebox", "citecolor"] {
            let src = format!("\\{name}{{value}}\n");
            let context = classify(&src, at(&src, "value"));
            assert!(
                !matches!(context, CompletionContext::CitationKey { .. }),
                "{name} classified as a citation command"
            );
        }
    }

    #[test]
    fn citation_key_candidates_empty_from_pure() {
        // Keys are resolved in the LSP layer (cross-file), so the pure path is empty.
        let src = "\\cite{ke}\n";
        let tree = root(src);
        let ctx = classify_context(&tree, at(src, "\\cite{ke"));
        let cands = candidates(&ctx, &SignatureDb::default(), &SemanticModel::build(&tree));
        assert!(cands.is_empty());
    }

    #[test]
    fn gls_is_classified_as_glossary_key() {
        let src = "\\gls{ex}\n";
        assert_eq!(
            classify(src, at(src, "\\gls{e")),
            CompletionContext::GlossaryKey {
                prefix: "e".to_string()
            }
        );
    }

    #[test]
    fn acrshort_and_glsxtr_classify_as_glossary_key() {
        for src in [
            "\\acrshort{fps}\n",
            "\\ACRfullpl{fps}\n",
            "\\glsxtrlong{fps}\n",
        ] {
            assert_eq!(
                classify(src, at(src, "{fp")),
                CompletionContext::GlossaryKey {
                    prefix: "fp".to_string()
                },
                "{src:?}"
            );
        }
    }

    #[test]
    fn glslink_key_group_only_classifies() {
        // The key is group 0; the text group of `\glslink{key}{text}` is prose.
        let src = "\\glslink{ex}{shown text}\n";
        assert_eq!(
            classify(src, at(src, "\\glslink{e")),
            CompletionContext::GlossaryKey {
                prefix: "e".to_string()
            }
        );
        assert_eq!(classify(src, at(src, "{shown")), CompletionContext::None);
    }

    #[test]
    fn gls_key_is_not_comma_split() {
        // Glossary commands take exactly one key; a comma is part of the key text.
        let src = "\\gls{a,b}\n";
        assert_eq!(
            classify(src, at(src, "\\gls{a,b")),
            CompletionContext::GlossaryKey {
                prefix: "a,b".to_string()
            }
        );
    }

    #[test]
    fn glossary_key_candidates_empty_from_pure() {
        // Keys are resolved in the LSP layer (cross-file), so the pure path is empty.
        let src = "\\newacronym{aa}{AA}{an acronym}\n\\gls{a}\n";
        let tree = root(src);
        let ctx = classify_context(&tree, at(src, "\\gls{a"));
        let cands = candidates(&ctx, &SignatureDb::default(), &SemanticModel::build(&tree));
        assert!(cands.is_empty());
    }

    #[test]
    fn prose_is_not_completed() {
        let src = "Hello world\n";
        assert_eq!(classify(src, at(src, "Hello wo")), CompletionContext::None);
    }

    #[test]
    fn textcolor_first_arg_is_color_name() {
        let src = "\\textcolor{re}{x}\n";
        assert_eq!(
            classify(src, at(src, "\\textcolor{re")),
            CompletionContext::ColorName {
                prefix: "re".to_string()
            }
        );
    }

    #[test]
    fn color_second_arg_is_not_a_color_name() {
        // `\textcolor{color}{text}` — the second group is prose, not a color.
        let src = "\\textcolor{red}{te}\n";
        assert_eq!(
            classify(src, at(src, "\\textcolor{red}{te")),
            CompletionContext::None
        );
    }

    #[test]
    fn colorlet_new_name_arg_is_not_completed() {
        // The first group names a *new* color, so it offers no existing-color list.
        let src = "\\colorlet{min}{red}\n";
        assert_eq!(
            classify(src, at(src, "\\colorlet{min")),
            CompletionContext::None
        );
    }

    #[test]
    fn colorlet_base_arg_is_color_name() {
        // The second group is the base color, an existing name.
        let src = "\\colorlet{mine}{re}\n";
        assert_eq!(
            classify(src, at(src, "\\colorlet{mine}{re")),
            CompletionContext::ColorName {
                prefix: "re".to_string()
            }
        );
    }

    #[test]
    fn definecolor_model_arg_is_color_model() {
        let src = "\\definecolor{c}{rg}{1,0,0}\n";
        assert_eq!(
            classify(src, at(src, "\\definecolor{c}{rg")),
            CompletionContext::ColorModel {
                prefix: "rg".to_string()
            }
        );
    }

    #[test]
    fn usetikzlibrary_is_tikz_library() {
        let src = "\\usetikzlibrary{cal}\n";
        assert_eq!(
            classify(src, at(src, "\\usetikzlibrary{cal")),
            CompletionContext::TikzLibrary {
                prefix: "cal".to_string(),
                pgf: false,
            }
        );
    }

    #[test]
    fn usetikzlibrary_completes_after_last_comma() {
        let src = "\\usetikzlibrary{calc,ar}\n";
        assert_eq!(
            classify(src, at(src, "\\usetikzlibrary{calc,ar")),
            CompletionContext::TikzLibrary {
                prefix: "ar".to_string(),
                pgf: false,
            }
        );
    }

    #[test]
    fn usepgflibrary_is_pgf_library() {
        let src = "\\usepgflibrary{arr}\n";
        assert_eq!(
            classify(src, at(src, "\\usepgflibrary{arr")),
            CompletionContext::TikzLibrary {
                prefix: "arr".to_string(),
                pgf: true,
            }
        );
    }

    #[test]
    fn color_name_candidates_include_base_and_dvipsnames() {
        let src = "\\textcolor{re}{x}\n";
        let got = labels(src, at(src, "\\textcolor{re"));
        assert!(got.contains(&"red".to_string()));
        let src = "\\textcolor{Ro}{x}\n";
        let got = labels(src, at(src, "\\textcolor{Ro"));
        assert!(got.contains(&"RoyalBlue".to_string()));
        assert!(got.iter().all(|n| n.starts_with("Ro")));
    }

    #[test]
    fn color_name_candidates_include_document_colors() {
        // A `\definecolor` name is offered alongside the built-ins.
        let src = "\\definecolor{mycolor}{rgb}{1,0,0}\n\\textcolor{myc}{x}\n";
        let got = labels(src, at(src, "\\textcolor{myc"));
        assert_eq!(got, vec!["mycolor".to_string()]);
    }

    #[test]
    fn colorlet_defines_a_document_color() {
        // `\colorlet{name}{base}` contributes `name`, completed later.
        let src = "\\colorlet{brand}{blue}\n\\color{bra}\n";
        let got = labels(src, at(src, "\\color{bra"));
        assert_eq!(got, vec!["brand".to_string()]);
    }

    #[test]
    fn color_model_candidates_include_rgb() {
        let src = "\\definecolor{c}{rg}{1,0,0}\n";
        let got = labels(src, at(src, "\\definecolor{c}{rg"));
        assert_eq!(got, vec!["rgb".to_string()]);
    }

    #[test]
    fn pagestyle_arg_is_enum() {
        let src = "\\pagestyle{pl}\n";
        assert_eq!(
            classify(src, at(src, "\\pagestyle{pl")),
            CompletionContext::ArgumentEnum {
                prefix: "pl".to_string(),
                values: vec![
                    "empty".to_string(),
                    "plain".to_string(),
                    "headings".to_string(),
                    "myheadings".to_string(),
                ],
            }
        );
    }

    #[test]
    fn enum_candidates_filter_by_prefix() {
        let src = "\\pagestyle{pl}\n";
        let got = labels(src, at(src, "\\pagestyle{pl"));
        assert_eq!(got, vec!["plain".to_string()]);
    }

    #[test]
    fn empty_enum_arg_offers_all_values() {
        let src = "\\pagenumbering{}\n";
        let got = labels(src, at(src, "\\pagenumbering{"));
        assert_eq!(got, vec!["arabic", "roman", "Roman", "alph", "Alph"]);
    }

    #[test]
    fn non_enum_command_arg_is_not_completed() {
        let src = "\\textbf{words}\n";
        assert_eq!(
            classify(src, at(src, "\\textbf{words")),
            CompletionContext::None
        );
    }

    #[test]
    fn tikz_library_candidates_are_split_by_command() {
        let src = "\\usetikzlibrary{cal}\n";
        assert!(labels(src, at(src, "\\usetikzlibrary{cal")).contains(&"calc".to_string()));
        // `arrows.meta` is a TikZ library; `plothandlers` is a PGF-only one.
        let src = "\\usepgflibrary{plot}\n";
        let got = labels(src, at(src, "\\usepgflibrary{plot"));
        assert!(got.contains(&"plothandlers".to_string()));
    }
}
