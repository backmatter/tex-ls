#!/usr/bin/env python3
"""Generate ``data/cwl_signatures.json`` from the TeXstudio CWL corpus.

CWL (Completion Word List) files are TeXstudio's per-package completion data. They
are a broad, low-precision source of command/environment **names** and **argument
arity** — exactly the bulk tier tex-ls wants *underneath* its hand-curated
``data/signatures.json`` (see ``src/semantic/signature.rs`` module docs). This script
ingests them into the *same* JSON schema.

What it extracts, limited to static metadata:

* command/environment **names**, and
* **argument shapes**: each top-level ``{…}`` → ``"req"``, ``[…]`` → ``"opt"``, and
* provider names and ``#include`` dependencies for editor name checks.

A package that loads another package provides that package's commands too, so the
vocabulary of every unconditional ``#include`` reached from the allowlist is
imported with it (``amsmath`` brings ``amsbsy``'s ``\\boldsymbol``). Imports guarded
by ``#ifOption`` and libraries loaded by a command (``\\usetikzlibrary``) are
recorded separately: they may be available, and are imported only when their file
is already part of the vocabulary. ``DEPENDENCY_ONLY`` files connect vocabularies
without contributing names.

Every behavior flag (``prose``/``collapse``/``inline``/``verbatim``/``verbatimBody``/
``sectioning``/``math``/``align``/…) is left at its default. CWL's classification
suffixes (``#V``, ``#\\math``, ``#L0``-``#L5``, ``#U``, …) are *reported* (``--report``)
so a human can promote a trustworthy one into the curated file by hand, but are never
applied automatically: this bulk tier is conservative by construction, so a wrong CWL
fact can only ever contribute arity, never flip a formatter/lexer behavior.

The corpus is **fetched from a pinned texstudio commit** at sync time; no GPL ``.cwl``
files are committed. Only mechanical facts (names, arity, providers and dependencies)
reach the output, never CWL source text — the same posture as ``gen_bib_fields.py``
versus biblatex's data model.

Usage::

    scripts/gen_cwl_signatures.py                 # check sync, exit 1 on drift
    scripts/gen_cwl_signatures.py --write         # regenerate the JSON in place
    scripts/gen_cwl_signatures.py --report        # also print observed classifications
    scripts/gen_cwl_signatures.py --source DIR    # use a local dir of .cwl files
    scripts/gen_cwl_signatures.py --selftest      # run offline unit checks
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tempfile
from collections import OrderedDict, defaultdict
from pathlib import Path

DATA_FILE = Path(__file__).resolve().parent.parent / "crates" / "tex-ls-parser" / "data" / "cwl_signatures.json"

# Pinned source: texstudio's completion/ directory at this commit. Bump deliberately
# (then `--write`); the SHA is echoed into the generated file's header comment.
TEXSTUDIO_REPO = "https://github.com/texstudio-org/texstudio.git"
TEXSTUDIO_REF = "dd992ba761e8f8861f09eda5f254ce538b21b423"

# Curated allowlist of `.cwl` basenames to ingest. The full corpus is ~4400 files /
# 117k commands (~560 KB gzipped, mostly obscure single-package symbols); a focused
# subset of widely-used packages keeps the embedded data and completion noise small
# while covering the long tail that actually shows up in documents. Expand freely —
# add a basename here and `python3 scripts/gen_cwl_signatures.py --write`.
# Where two packages disagree about a command's arguments, these win over
# EXTENDED and over the packages reached only through `#include`.
ALLOWLIST = frozenset(
    # base / core LaTeX
    "tex latex-document latex-dev standardsectioning textcomp latexsym"
    # math
    " amsmath amssymb amsthm amsfonts amsopn mathtools bm esint mathrsfs cancel physics"
    # graphics & color
    " graphicx graphics xcolor color"
    # page layout & sectioning
    " geometry fancyhdr titlesec titletoc tocloft appendix setspace parskip"
    # tables
    " array tabularx longtable booktabs multirow multicol makecell colortbl"
    # lists
    " enumitem paralist"
    # floats & captions
    " caption subcaption subfig float wrapfig rotating"
    # cross-references & links
    " hyperref url csquotes cleveref varioref nameref"
    # bibliography
    " biblatex natbib cite"
    # verbatim / code / boxes
    " listings minted fancyvrb verbatim tcolorbox mdframed framed"
    # fonts & language
    " fontspec babel inputenc fontenc microtype"
    # units
    " siunitx"
    # tikz / pgf
    " tikz pgfplots pgf"
    # presentation: beamer's authoring API is split across beamerbase* files that
    # class-beamer pulls in via #include (which we don't flatten), so list them.
    " class-beamer beamerbaseframe beamerbaselocalstructure beamerbaseoverlay"
    " beamerbasetemplates beamerbasetheorems beamerbasecolor beamerbasefont"
    " beamerbasetitle beamerbasesection beamerbasetoc beamerbasenotes beamerbaseboxes"
    # notes & markup
    " todonotes soul ulem"
    # algorithms
    " algorithm algorithm2e algorithmicx algpseudocode algorithmic"
    # programming utilities
    " etoolbox xparse xspace ifthen ifpdf calc environ nicefrac shortvrb"
    # glossaries & index
    " glossaries acronym nomencl makeidx imakeidx"
    # document inclusion
    " pdfpages standalone import subfiles"
    # common content helpers
    " lipsum blindtext mhchem chemfig datetime2 hyphenat enumerate".split()
)

# Further vocabularies: document classes and less central packages. A document
# that loads a package or class outside the vocabulary gets no unknown-command
# findings, so the common ones are worth listing even when small. They add names;
# they never change the arguments of a name an ALLOWLIST package defines.
EXTENDED = frozenset(
    # kernel commands kept for compatibility (\centerline, \bf, …)
    "latex-l2tabu"
    # document classes (the standard article class is latex-document itself)
    " class-book class-report class-letter class-slides class-proc class-standalone"
    " class-extarticle class-extreport class-extbook class-memoir"
    " class-scrartcl class-scrreprt class-scrbook class-scrlttr2"
    " class-amsart class-amsbook class-amsproc class-IEEEtran class-acmart"
    " class-elsarticle class-revtex4-2 class-llncs class-exam class-moderncv"
    " class-tufte-book class-tufte-handout"
    # further math
    " amscd amsxtra mathrsfs upgreek bbm dsfont bbold stmaryrd braket tensor mathdots empheq"
    " thmtools ntheorem cases extarrows esvect slashed accents mleftright nicematrix"
    " units gensymb eurosym xfrac"
    # further tables, floats and layout
    " tabu tabulary tabularray threeparttable ltablex xltabular hhline diagbox bigstrut"
    " bigdelim subfigure floatrow sidecap capt-of placeins afterpage changepage"
    " fullpage ragged2e paracol needspace flushend balance stfloats cuted lscape"
    " pdflscape typearea scrextend scrlayer-scrpage layout showframe sectsty titling"
    " abstract authblk tocbibind chngcntr footmisc footnote footnotehyper"
    " tablefootnote endnotes sidenotes marginnote lineno epigraph verse quoting"
    " hanging lettrine fancybox moreverb alltt comment listingsutf8 varwidth"
    # further references, bibliography and language
    " xr xr-hyper backref bookmark xurl fancyref hypcap zref bibentry chapterbib"
    " multibib apacite polyglossia xeCJK ctex CJK CJKutf8 acro index"
    # further graphics
    " tikz-cd circuitikz quantikz forest pgfgantt pgfplotstable pgffor xy svg overpic"
    " pict2e picture graphbox textpos eso-pic everypage background draftwatermark"
    " transparent contour epstopdf qrcode animate attachfile embedfile media9"
    # fonts and symbols
    " lmodern mathptmx mathpazo helvet newtxtext newtxmath newpxtext newpxmath txfonts"
    " pxfonts fourier eulervm libertine sourcesanspro sourcecodepro inconsolata zi4"
    " bera beramono tgtermes tgpagella tgheros pifont marvosym wasysym"
    # further programming utilities
    " iftex ifxetex ifluatex xkeyval kvoptions xifthen xargs xpatch"
    " letltxmacro suffix catchfile shellesc currfile doc relsize seqsplit arydshln"
    " fmtcount numprint isodate totcount csvsimple datatool chemformula bussproofs"
    " tipa kantlipsum mwe soulutf8 tagpdf".split()
)

# Vocabularies reached through `#include` whose names belong to the code layer
# rather than to documents. They connect packages without contributing names.
DEPENDENCY_ONLY = frozenset({"expl3-commands"})

# Loaders whose libraries arrive through a command (`\usetikzlibrary{…}`) instead
# of a package load. Library vocabularies count as optional imports of the loader.
LIBRARY_PREFIXES = {
    "tikz": "tikzlibrary",
    "pgfplots": "pgfplotslibrary",
    "tcolorbox": "tcolorboxlibrary",
}

# Packages whose users create commands from a name (`\SetKwInOut{Input}{…}`
# makes `\Input`). Their own names are imported, but a document that loads one
# is not judged: the names it creates are not modelled.
OPEN_VOCABULARY = frozenset({"algorithm2e"})

# Classes and packages without a CWL file that add no document commands to the
# kernel vocabulary: the standard classes covered by latex-document.cwl, PSNFSS
# font selection, and packages that only change existing behaviour.
KERNEL_VOCABULARY = frozenset(
    "class-article class-minimal times palatino courier charter bookman newcent"
    " avant chancery utopia indentfirst lastpage anyfontsize flafter fixltx2e"
    " a4wide".split()
)


# --- CWL line parsing ---------------------------------------------------------


def _split_classification(line: str) -> tuple[str, str]:
    """Split a CWL entry into ``(head, classification)`` at the first *unescaped*
    ``#`` (``\\#`` is the literal-hash command, not a separator). The classification
    is everything after it (without the ``#``); empty if there is none."""
    i = 0
    while i < len(line):
        c = line[i]
        if c == "\\":  # skip an escaped char (e.g. \# or \%)
            i += 2
            continue
        if c == "#":
            return line[:i], line[i + 1 :]
        i += 1
    return line, ""


def _classifier_flags(classification: str) -> str:
    """The leading run of single-letter classifiers, before any ``\\env`` alias,
    ``/env`` context, ``,`` list, or nested ``#``. E.g. ``"mS"`` from ``mS\\array``."""
    m = re.match(r"[A-Za-z0-9*]*", classification)
    return m.group(0) if m else ""


def _consume_group(s: str, i: int, open_ch: str, close_ch: str) -> int:
    """Given ``s[i] == open_ch``, return the index just past the matching close.
    Balances only on ``open_ch``/``close_ch`` (so ``[key={x}]`` closes correctly) and
    honors backslash escapes. Returns ``len(s)`` if unbalanced (tolerant)."""
    depth = 0
    while i < len(s):
        c = s[i]
        if c == "\\":
            i += 2
            continue
        if c == open_ch:
            depth += 1
        elif c == close_ch:
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    return len(s)


def _parse_arg_shape(rest: str) -> list:
    """Walk the contiguous leading argument groups of ``rest``: ``{…}`` → ``"req"``,
    ``[…]`` → ``"opt"``, in order. Stops at the first non-bracket, non-space character
    (e.g. ``(`` picture coords, ``*`` stars, ``|`` verb delimiters) — deliberately
    conservative: an uncounted trailing group stays ordinary content downstream.

    An optional whose placeholder carries CWL's ``%keyvals`` suffix
    (``\\begin{axis}[options%keyvals]``) is emitted in the object form
    ``{"kind": "opt", "content": "keyval"}``. Unlike the ``#V``/``#\\math``/``#L0``
    *classification* suffixes — behaviour claims this bulk tier deliberately refuses
    to trust — this is a mechanical per-argument fact, and it is the one thing that
    licenses the formatter to break a key list at a comma the author glued (see
    ``ContentKind::Keyval``).

    Still scoped to ``[…]``, but no longer for want of a consumer: a mandatory
    ``ContentKind::Keyval`` *is* read now (``lower_segmented_group``), and the
    curated tier opts the setters in by hand. What holds the mechanical tier back
    is the asymmetry in the cost of being wrong. A bad keyval claim on a bracket
    adds a space inside ``[…]``; on a mandatory group it adds one inside the
    ``{…}`` that is the ordinary home of typeset text. Lifting this means first
    measuring which names would gain the mark and running the textual ones
    through ``bash scripts/check_typeset_stability.sh``."""
    args: list = []
    i = 0
    while i < len(rest):
        c = rest[i]
        if c.isspace():
            i += 1
            continue
        if c == "{":
            i = _consume_group(rest, i, "{", "}")
            args.append("req")
        elif c == "[":
            end = _consume_group(rest, i, "[", "]")
            keyval = "%keyvals" in rest[i:end]
            i = end
            args.append({"kind": "opt", "content": "keyval"} if keyval else "opt")
        else:
            break
    return args


def _arg_kind(arg) -> str:
    """The ``"req"``/``"opt"`` kind of an arg entry in either shape."""
    return arg["kind"] if isinstance(arg, dict) else arg


def _arg_is_keyval(arg) -> bool:
    return isinstance(arg, dict) and arg.get("content") == "keyval"


# One parsed entry: kind in {"command", "environment"}, a name, and an arg shape.
class Entry:
    __slots__ = ("kind", "name", "args", "flags")

    def __init__(self, kind: str, name: str, args: list[str], flags: str):
        self.kind = kind
        self.name = name
        self.args = args
        self.flags = flags


def parse_line(line: str) -> Entry | None:
    """Parse a single CWL entry line into an :class:`Entry`, or ``None`` if the line
    is not a command/environment entry (blank, directive, comment, template)."""
    line = line.rstrip("\n").rstrip("\r")
    if not line.startswith("\\"):
        return None  # directives/comments start with '#', templates with '%'

    head, classification = _split_classification(line)
    head = head.rstrip()
    flags = _classifier_flags(classification)

    if head.startswith("\\begin{"):
        end = _consume_group(head, len("\\begin"), "{", "}")
        name = head[len("\\begin") + 1 : end - 1]
        if not name:
            return None
        return Entry("environment", name, _parse_arg_shape(head[end:]), flags)

    if head.startswith("\\end{"):
        return None  # \end entries carry no new signature

    # A command: control word (\section) or control symbol (\#, \,). Drop a trailing
    # '*' star — a starred variant maps to the same base name (the parser lexes the
    # star separately); its differing arity reconciles like any other variant.
    m = re.match(r"\\([a-zA-Z]+|.)", head)
    if not m:
        return None
    name = m.group(1)
    rest = head[m.end() :]
    if rest.startswith("*"):
        rest = rest[1:]
    return Entry("command", name, _parse_arg_shape(rest), flags)


# --- corpus -> database -------------------------------------------------------


def _reconcile(variants: list[list]) -> list:
    """Pick one canonical arg shape for a name seen with several arities. Bias to the
    fewest **mandatory** (``req``) slots, then to the shape carrying the most keyval
    marks, then fewest total, then lexicographically — deterministic, and
    conservative: under-attaching is lossless, over-attaching could glue following
    content into a phantom argument.

    The keyval term sits *below* the ``req`` bias so that safety property is
    untouched; it only breaks ties among equally-conservative shapes. Without it
    ``\\begin{axis}`` (declared both bare and with ``[options%keyvals]``) reconciles
    to no arguments at all, discarding the flag along with the arity — and an extra
    declared *optional* is harmless anyway, since slot matching skips an optional the
    document omitted."""

    def key(a: list) -> tuple:
        kinds = [_arg_kind(x) for x in a]
        return (
            kinds.count("req"),
            -sum(1 for x in a if _arg_is_keyval(x)),
            len(a),
            kinds,
        )

    return min(variants, key=key)


def _includes(text: str, optional: bool) -> list[str]:
    includes = set()
    conditional_depth = 0
    for line in text.splitlines():
        line = line.strip()
        if line.startswith("#ifOption:"):
            conditional_depth += 1
        elif line == "#endif":
            conditional_depth = max(0, conditional_depth - 1)
        elif (conditional_depth > 0) == optional and line.startswith("#include:"):
            name = line.removeprefix("#include:").strip()
            if re.fullmatch(r"[A-Za-z0-9_.-]+", name):
                includes.add(name)
    return sorted(includes)


_DEFINER = re.compile(r"\\([A-Za-z@]+)\*?(?:\[[^\]]*\])*\{([^}]*)\}[^#]*#([^#]*)$")


def defined_by(line: str) -> str | None:
    """The command of a CWL line that defines the command named by its first
    mandatory argument: the line carries the definition flag ``d`` and that
    argument is a command placeholder (``\\newcommand{cmd}{def}#d``)."""
    m = _DEFINER.match(line)
    if m is None or "d" not in m.group(3) or "S" in m.group(3):
        return None
    first = m.group(2)
    return m.group(1) if first in ("cmd", "command") or first.endswith("%cmd") else None


def package_includes(text: str) -> list[str]:
    """Read unconditional package dependencies, excluding option-only imports."""
    return _includes(text, optional=False)


def optional_includes(text: str) -> list[str]:
    """Read the imports a package performs only under some option."""
    return _includes(text, optional=True)


def library_files(stem: str, stems) -> list[str]:
    """The library vocabularies among ``stems`` that ``stem`` loads by command."""
    prefix = LIBRARY_PREFIXES.get(stem)
    return sorted(name for name in stems if prefix and name.startswith(prefix))


def build_db(files: dict[str, str], report: dict[str, set[str]] | None = None,
             signature_packages: frozenset[str] | None = None,
             primary: frozenset[str] | None = None) -> OrderedDict:
    """Parse every CWL file's text into the signature-DB JSON shape. ``report``, if
    given, collects ``flags -> {names}`` for observed classifications. Names come
    from ``signature_packages`` (default: every file); the argument shapes of the
    ``primary`` files (default: every file) win over those of the others."""
    commands: dict[str, list[list[str]]] = defaultdict(list)
    environments: dict[str, list[list[str]]] = defaultdict(list)
    secondary_commands: dict[str, list[list[str]]] = defaultdict(list)
    secondary_environments: dict[str, list[list[str]]] = defaultdict(list)
    command_packages: dict[str, set[str]] = defaultdict(set)
    environment_packages: dict[str, set[str]] = defaultdict(set)

    texts = {Path(filename).stem: text for filename, text in files.items()}
    stems = set(texts)
    definers: set[str] = set()
    for filename, text in files.items():
        if signature_packages is not None and Path(filename).stem not in signature_packages:
            continue
        in_keyvals = False
        for raw in text.splitlines():
            stripped = raw.lstrip()
            if definer := defined_by(stripped):
                definers.add(definer)
            if stripped.startswith("#keyvals:"):
                in_keyvals = True
                continue
            if stripped.startswith("#endkeyvals"):
                in_keyvals = False
                continue
            if in_keyvals or stripped.startswith("#") or not stripped:
                continue  # directives, comments, keyval bodies, blanks
            entry = parse_line(raw)
            if entry is None:
                continue
            if "S" in entry.flags:
                continue  # #S: hidden from completer — drop entirely
            if report is not None and entry.flags:
                report.setdefault(entry.flags, set()).add(entry.name)
            if primary is None or Path(filename).stem in primary:
                bucket = commands if entry.kind == "command" else environments
            else:
                bucket = secondary_commands if entry.kind == "command" else secondary_environments
            bucket[entry.name].append(entry.args)
            provenance = command_packages if entry.kind == "command" else environment_packages
            provenance[entry.name].add(Path(filename).stem)

    # Current ifpdf.sty loads iftex.sty, which creates \ifpdf through a helper.
    # The generated name is absent from the CWL vocabulary, so keep this
    # zero-argument provider fact explicit instead of declaring it core syntax.
    if "ifpdf.cwl" in files and (signature_packages is None or "ifpdf" in signature_packages):
        commands["ifpdf"].append([])
        command_packages["ifpdf"].update(("ifpdf", "iftex"))

    def emit(bucket: dict[str, list[list[str]]], secondary: dict[str, list[list[str]]]) -> OrderedDict:
        out: OrderedDict = OrderedDict()
        for name in sorted(bucket.keys() | secondary.keys()):
            args = _reconcile(bucket.get(name) or secondary[name])
            out[name] = {"args": args} if args else {}
        return out

    return OrderedDict(
        [
            (
                "_comment",
                "GENERATED by scripts/gen_cwl_signatures.py — do not edit by hand. "
                "Mechanical facts (command/environment names, argument arity, providers and dependencies) "
                "extracted from a curated package subset of the TeXstudio CWL corpus and the packages it loads, "
                "plus the source-verified ifpdf compatibility conditional, "
                f"at {TEXSTUDIO_REF}; no CWL source text is reproduced. Lower-precision "
                "tier consulted under the hand-curated data/signatures.json. Run "
                "`python3 scripts/gen_cwl_signatures.py --write` to regenerate (edit ALLOWLIST in the script to widen).",
            ),
            ("commands", emit(commands, secondary_commands)),
            ("environments", emit(environments, secondary_environments)),
            ("commandPackages", {name: sorted(command_packages[name]) for name in sorted(command_packages)}),
            ("environmentPackages", {name: sorted(environment_packages[name]) for name in sorted(environment_packages)}),
            ("packageIncludes", {Path(name).stem: includes for name, text in sorted(files.items())
                                 if (includes := package_includes(text))}),
            ("packageOptionIncludes", {stem: includes for stem in sorted(stems) if (includes := sorted(
                {name for name in optional_includes(texts[stem]) if name in stems}
                | set(library_files(stem, stems))))}),
            ("packages", sorted((stems | KERNEL_VOCABULARY) - OPEN_VOCABULARY)),
            ("curatedPackages", sorted(stem for stem in stems if primary is None or stem in primary)),
            ("definers", sorted(definers)),
        ]
    )


def _dump(db: OrderedDict) -> str:
    return json.dumps(db, indent=1, ensure_ascii=False) + "\n"


# --- source fetching ----------------------------------------------------------


def _read_cwl_dir(directory: Path) -> dict[str, str]:
    """Read the allowlisted ``*.cwl`` files from ``directory``. Warns about any
    allowlisted basename that is absent (an upstream rename or a typo here)."""
    out: dict[str, str] = {}
    for stem in sorted(ALLOWLIST | EXTENDED):
        f = directory / f"{stem}.cwl"
        if f.is_file():
            out[f.name] = f.read_text(encoding="utf-8", errors="replace")
        else:
            print(f"warning: allowlisted {stem}.cwl not found in corpus", file=sys.stderr)
    if not out:
        sys.exit(f"error: none of the {len(ALLOWLIST)} allowlisted .cwl files under {directory}")
    # A loader's libraries are optional imports; read them before following
    # dependencies so that their own imports are part of the vocabulary.
    for stem, prefix in LIBRARY_PREFIXES.items():
        if f"{stem}.cwl" in out:
            for f in sorted(directory.glob(f"{prefix}*.cwl")):
                out[f.name] = f.read_text(encoding="utf-8", errors="replace")
    # Whatever a listed package loads unconditionally is loaded with it.
    pending = list(out.values())
    while pending:
        for stem in package_includes(pending.pop()):
            path = directory / f"{stem}.cwl"
            if path.name not in out and path.is_file():
                text = path.read_text(encoding="utf-8", errors="replace")
                out[path.name] = text
                pending.append(text)
    return out


def vocabulary_packages(files: dict[str, str]) -> frozenset[str]:
    """The files whose names are imported: everything read except code-layer lists."""
    return frozenset(Path(name).stem for name in files) - DEPENDENCY_ONLY


def fetch_corpus(source: str | None, ref: str) -> dict[str, str]:
    """Return ``{filename: text}`` for every ``completion/*.cwl``. With ``--source`` use
    a local directory; otherwise sparse-fetch ``completion/`` at the pinned ``ref``."""
    if source is not None:
        return _read_cwl_dir(Path(source))
    with tempfile.TemporaryDirectory() as tmp:
        def git(*a: str) -> None:
            subprocess.run(["git", "-C", tmp, *a], check=True, capture_output=True, text=True)

        try:
            git("init", "-q")
            git("remote", "add", "origin", TEXSTUDIO_REPO)
            git("sparse-checkout", "init", "--cone")
            git("sparse-checkout", "set", "completion")
            git("fetch", "-q", "--depth", "1", "--filter=blob:none", "origin", ref)
            git("checkout", "-q", "FETCH_HEAD")
        except FileNotFoundError:
            sys.exit("error: git not found; install git or pass --source DIR")
        except subprocess.CalledProcessError as e:
            sys.exit(f"error: failed to fetch texstudio {ref}:\n{e.stderr}")
        return _read_cwl_dir(Path(tmp) / "completion")


# --- self-test ----------------------------------------------------------------


def _selftest() -> int:
    def eq(got, want, msg):
        assert got == want, f"{msg}: got {got!r}, want {want!r}"

    eq(_parse_arg_shape("{a}[b]{c}"), ["req", "opt", "req"], "mixed order")
    eq(_parse_arg_shape("{%<num%>}{%<den%>}"), ["req", "req"], "placeholders")
    eq(_parse_arg_shape("[opt={x}]{w}"), ["opt", "req"], "brace inside bracket")
    eq(_parse_arg_shape("(w,h){len}"), [], "stop at picture coords")
    kv = {"kind": "opt", "content": "keyval"}
    eq(_parse_arg_shape("[options%keyvals]"), [kv], "keyval optional")
    eq(_parse_arg_shape("[options%keyvals]{pkg}"), [kv, "req"], "keyval then req")
    # Only `[…]` carries the mark; a `%keyvals` brace stays a plain `req`.
    eq(_parse_arg_shape("{options%keyvals}"), ["req"], "keyval brace unmarked")
    eq(_parse_arg_shape("[short text%text]{text}"), ["opt", "req"], "textual optional")

    def pl(line: str) -> Entry:
        e = parse_line(line)
        assert e is not None, f"expected an entry from {line!r}"
        return e

    eq(pl("\\frac{num}{den}").args, ["req", "req"], "frac")
    eq(pl("\\begin{minipage}[pos]{width}").name, "minipage", "env name")
    eq(pl("\\begin{minipage}[pos]{width}").args, ["opt", "req"], "env args")
    eq(pl("\\section[short]{title}#L2").name, "section", "section name")
    eq(pl("\\Alph*#*").name, "Alph", "star stripped")
    eq(pl("\\Alph*#*").args, [], "starred no args")
    eq(pl("\\hidden{x}#S").flags, "S", "S flag parsed")
    eq(parse_line("\\end{foo}"), None, "end dropped")
    eq(parse_line("# a comment"), None, "comment dropped")
    eq(_reconcile([["opt", "req"], ["req"], ["opt", "opt", "req"]]), ["req"], "fewest req")
    # A keyval-bearing variant beats an equally-conservative bare one — the
    # `\begin{axis}` case, which otherwise reconciles to no arguments at all.
    eq(_reconcile([[], [kv], ["opt"]]), [kv], "keyval beats bare")
    # …but never at the cost of declaring a mandatory slot.
    eq(_reconcile([["req", kv], []]), [], "req bias still wins")

    db = build_db({"t.cwl": "\\foo{a}\n\\foo[b]{a}\n\\bar#S\n\\baz\n\\begin{env}{x}\n"})
    eq(db["commands"]["foo"], {"args": ["req"]}, "reconciled foo")
    eq("bar" in db["commands"], False, "hidden bar skipped")
    eq(db["commands"]["baz"], {}, "no-arg baz")
    eq(db["environments"]["env"], {"args": ["req"]}, "env emitted")
    kvdb = build_db({"t.cwl": "\\begin{axis}#/tikzpicture\n\\begin{axis}[options%keyvals]\n"})
    eq(kvdb["environments"]["axis"], {"args": [kv]}, "axis keeps its keyval optional")
    eq(package_includes("#include:base\n#ifOption:test\n#include:optional\n#endif\n#include:base\n"),
       ["base"], "dependencies exclude conditional imports and duplicates")
    deps = build_db({"a.cwl": "#include:b\n\\aaa\n", "b.cwl": "#include:c\n\\bbb\n"},
                    signature_packages=frozenset({"a"}))
    eq(deps["packageIncludes"], {"a": ["b"], "b": ["c"]}, "dependency-only files retain imports")
    eq(list(deps["commands"]), ["aaa"], "dependency-only files do not add signatures")
    eq(optional_includes("#include:base\n#ifOption:table\n#include:colortbl\n#endif\n"),
       ["colortbl"], "option imports are read separately")
    opts = build_db({"xcolor.cwl": "#ifOption:table\n#include:colortbl\n#include:absent\n#endif\n",
                     "colortbl.cwl": "\\rowcolor{c}\n", "tikz.cwl": "\\draw\n",
                     "tikzlibraryspy.cwl": "\\spy\n"})
    eq(opts["packageOptionIncludes"], {"tikz": ["tikzlibraryspy"], "xcolor": ["colortbl"]},
       "option imports keep known vocabularies and command-loaded libraries")
    eq("xcolor" in opts["packages"] and "class-article" in opts["packages"], True,
       "known packages include kernel-only vocabularies")
    eq(vocabulary_packages({"a.cwl": "", "expl3-commands.cwl": ""}), frozenset({"a"}),
       "code-layer lists stay dependency-only")
    eq(defined_by("\\DeclarePairedDelimiter{cmd}{left%formula}{right%formula}#nd"),
       "DeclarePairedDelimiter", "a flagged command placeholder defines")
    eq(defined_by("\\newfontfamily{command}[features%keyvals]{font}#*d"), "newfontfamily",
       "trailing arguments do not matter")
    eq(defined_by("\\pgfmathsetmacro{macro%cmd}{expression}#*d"), "pgfmathsetmacro", "typed placeholder")
    eq(defined_by("\\renewcommand{cmd}{def}"), None, "an unflagged line defines nothing new")
    eq(defined_by("\\StrLen{string}[cmd]#d"), None, "only the first mandatory argument counts")
    eq(build_db({"a.cwl": "\\mkcmd{cmd}{x}#d\n\\use{cmd}\n"})["definers"], ["mkcmd"],
       "definers are collected")
    eq(build_db({"main.cwl": "\\a{x}\n", "extra.cwl": "\\b{x}\n"},
                primary=frozenset({"main"}))["curatedPackages"], ["main"],
       "only the primary files are the curated packages")
    eq("algorithm2e" in build_db({"algorithm2e.cwl": "\\SetKw{csname}{x}\n"})["packages"], False,
       "open vocabularies are not judged")
    tiers = build_db({"main.cwl": "\\cmd{a}{b}\n", "extra.cwl": "\\cmd\n\\other{a}\n"},
                     primary=frozenset({"main"}))
    eq(tiers["commands"], {"cmd": {"args": ["req", "req"]}, "other": {"args": ["req"]}},
       "primary argument shapes win; other files add names")
    eq(tiers["commandPackages"]["cmd"], ["extra", "main"], "every provider is recorded")
    ifpdf = build_db({"ifpdf.cwl": "#include:iftex\n"})
    eq(ifpdf["commands"]["ifpdf"], {}, "ifpdf conditional has no arguments")
    eq(ifpdf["commandPackages"]["ifpdf"], ["ifpdf", "iftex"], "ifpdf provider")
    eq(_dump(build_db({"a": _dump(db)})) is not None, True, "dump runs")  # smoke
    print("selftest: ok")
    return 0


# --- main ---------------------------------------------------------------------


def main() -> int:
    ap = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    ap.add_argument("--write", action="store_true", help="regenerate the JSON in place")
    ap.add_argument("--report", action="store_true", help="print observed classifications")
    ap.add_argument("--source", metavar="DIR", help="local dir of .cwl files (skip fetch)")
    ap.add_argument("--ref", default=TEXSTUDIO_REF, help="texstudio commit to fetch")
    ap.add_argument("--selftest", action="store_true", help="run offline unit checks")
    args = ap.parse_args()

    if args.selftest:
        return _selftest()

    report: dict[str, set[str]] | None = {} if args.report else None
    files = fetch_corpus(args.source, args.ref)
    db = build_db(files, report, vocabulary_packages(files), ALLOWLIST)
    n_cmd, n_env = len(db["commands"]), len(db["environments"])

    if report is not None:
        print(f"observed classifications across {len(files)} files:", file=sys.stderr)
        for flags in sorted(report):
            names = sorted(report[flags])
            sample = ", ".join(names[:6]) + (" …" if len(names) > 6 else "")
            print(f"  #{flags}: {len(names)} ({sample})", file=sys.stderr)

    rendered = _dump(db)
    if args.write:
        DATA_FILE.write_text(rendered, encoding="utf-8")
        print(f"wrote {DATA_FILE.relative_to(Path(__file__).resolve().parent.parent)} ({n_cmd} commands, {n_env} environments)")
        return 0

    current = DATA_FILE.read_text(encoding="utf-8") if DATA_FILE.is_file() else ""
    if current == rendered:
        print(f"{DATA_FILE.name} is in sync ({n_cmd} commands, {n_env} environments)")
        return 0
    print(f"{DATA_FILE.name} is OUT OF SYNC with the CWL corpus at {args.ref}.", file=sys.stderr)
    print("run with --write to regenerate.", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
