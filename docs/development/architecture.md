# Architecture

    text -> scan -> facts -> project -> session -> server.rs   editors, agents
             |                 ^                -> browser.rs  web pages
             +-> tokens        |
                 rules         edits, disk, TeX installation, TeX's log
                 colors
                 formatting

## Scan the whole file on every edit

`scan.rs` goes over a file once and writes down facts: a name, its place, its
kind. It builds no syntax tree. One pass over a 1 MB file costs about as much as
the bookkeeping that would avoid it, so there is no incremental parser, no
query cache and nothing that can be stale.

Facts hold a hash and byte ranges, never copies of text. Command words are
stored in columns, so finding every use of a macro compares 32-bit numbers.

## Tokens when something needs them

Rules, highlighting, selections and formatting look at more than names.
`tokens.rs` turns a file into a flat list for them: each token knows its other
half and whether it is formula, prose, name or program. The list is made from
the scan, so both agree on what TeX reads as it is. Nobody keeps it, because
making it takes less time than looking after it.

## Only blanks change

The formatter decides a new length for each blank between two tokens and touches
nothing else. So it cannot damage a command that it does not know. A blank where
none was changes what TeX prints, so it adds none, except around the `&` of a
table. Programs, such as definitions and TikZ pictures, keep their shape and
move as a whole. A file with an unbalanced brace is left alone.

Two properties are checked on random texts and on real documents: a second pass
changes nothing, and the pages of the PDF stay the same.

## Packages say themselves what they define

`installed.rs` reads the file name databases of TeX, and `library.rs` the
packages that a document loads, with everything they load in turn. That gives
every command, environment and option with its arguments and its line. A command
is unknown only if all of that was read and none of it mentions the word.
`data/latex.txt` and its neighbours were written for this project. They add what a
package cannot say: what a command is for, and what values a setting takes.
`data/usage.txt` lists what real documents use most, so that a completion offers
that first. `lab/usage.py` counts it.

Without a TeX installation, `catalog.rs` takes its place: the names of all files in
TeX Live, and what about 900 packages and classes define. `lab/catalog.rs` makes
both from an installation. A package can make a name in a way of its own, so its
part also lists the names that it uses and nothing explains. With a package that is
not in the list, no command is called unknown. The packages of the engine Shipout
are in no TeX installation, so `data/shipout.txt` has them and they always exist.

A name that a package mentions is not a package that it loads. The kernel
mentions many and loads none, so a plain article reads about 50 files and not
600. Where TeX keeps its files is the answer of `kpsewhich`, which takes longer
than everything else at the start. `installed.rs` keeps it in the cache folder of
the user until the program, a `texmf.cnf` or the variables that `kpsewhich`
reads change. Nothing else is written there.

## Rules look at tokens, names at the project

A rule in `rules.rs` sees one file and its tokens. What needs other files is in
`check.rs`. Every rule has a case in `tests/rules/cases.rs` with a mistake, its
repair and a text that looks alike and is right. The pages in `docs/reference` are
made from the same cases, so an example there is one that works.

`style.rs` has the rules about spaces, punctuation and brackets. `mistakes.rs` finds
what stops TeX before TeX runs: `_` in a sentence, an `&` too many, a list that
starts without `\item`. All of that depends on what TeX is doing at the place, so one
pass keeps track of it, and `effects.rs` says for each command whether it can
change that. Behind a command that nobody can explain, the pass is quiet up to the
end of the paragraph or of the environment, or for the rest of the file.

A mistake has the same name and the same sentence as in texe, which finds it when it
runs. What to do about it is in `help`, so a program can show it in its own way.
`RENAMED` in `rules.rs` has the names of before, for settings and comments.

## TeX has the last word on a build

`build.rs` reads what the last run left: numbers from `.aux`, messages from the
log, and those of BibTeX and Biber from `.blg`. texe writes
`<name>.diagnostics.json` next to the log. It has exact places, related ones and
repairs, so it is read instead of the log unless something newer has written
that.

A message is only worth something for the text that TeX has read. If a file changes,
its messages, places and repairs go. What the reports of the server say as well is
not said twice: it is the same mistake if the name is the same and one of the
places is. A label that the last run did not find may be defined by now, so such a
message goes with the first change of any file.

## One session, several hosts

`session.rs` and `answers.rs` hold what a client opened and all answers. They
read no files and start no threads. A host tells them which files there are:
`server.rs` from the disk, `browser.rs` from what the page says. `main.rs` asks the
same project directly.

## A document is what one root reaches

A root has its own `\begin{document}`, or no other file loads it. A file can be
in many documents: the 118 chapters of the Stacks Project share one preamble.
Names are visible between files that share a document.

* A name is undefined if it is missing from every document that contains the
  file and that has a class.
* An incomplete document reports the missing file and no undefined names. A
  missing bibliography only leaves citations open. If all are missing, the `.bbl`
  file of the document is read instead.
* The ending of a file does not matter if `\input` loads it. A file with a foreign
  ending gives its names, but it is not reported or formatted.
* A file that a document prints, with `\verbatiminput` or `\lstinputlisting`, is a
  picture of code: no rule applies, and the formatter leaves it alone.
* A rename follows shared files until everything that must keep the same name is
  included.
* What the settings leave out still counts if a document loads it: its names are
  known. Nothing in it is reported or formatted unless someone opens or names it.
* Where the disk ignores capitals, `\input{intro}` loads `Intro.tex`. That stays
  one file with two names.

## Text that changes with a file name

`moves.rs` finds what has to change in the text when a file or folder gets another
name. A name keeps the way it was written: from the same folder, and with or
without its ending. Folders in `\graphicspath` and `\import` move too.

## A `.dtx` file is two files

`dtx.rs` makes two texts of one, the documentation and the code, each with blanks
where the other is. Each is scanned as what it is, and the facts are put
together. Offsets stay those of the file, so nothing else has to know. The
formatter works on the documentation, one block at a time and behind its `%`, and
leaves the code alone.

## An edit touches the files that can see it

The project maps each name to the files that define it. After an edit, the old
and new names of that file are compared. Files that use a changed name are
checked again and reported, open or not. Documents are rebuilt only if the edit
changed which files load each other.

`tests/core/main.rs` checks this with random series of edits. Afterwards the live
project must report the same as a fresh one, and every changed problem must have
been announced.

## Wrappers

A definition such as `\newcommand{\figref}[1]{Figure~\ref{fig:#1}}` teaches the
scanner that `\figref{x}` uses `fig:x`. If the set of wrappers changes, only
files that use one of them are scanned again. A name built from two arguments
is not predictable, so its document gets no undefined-label reports.

A macro can also stand for one half of an environment, as `\be` does for
`\begin{equation}`. The scanner opens and closes with it. If the macro does more
than that, or depends on a condition, only the nesting knows about it, and what it
leaves open or closes too often is not a mistake. Tokens and the formatter use a
half only if the macro is nothing else.

Macros that load a file count too: with
`\newcommand{\chapterfile}[1]{\input{chapters/#1}}`, a file is found, completed and
renamed as if `\input` were there. Such a wrapper has the text in front of the name
and behind it. A name that TeX has to make up leaves the document incomplete.

## What a name refers to

`about.rs` finds what a label, a key, a path or a term stands for, and gives its parts:
a kind, a title, a text, rows, paths of pictures. `words.rs` turns LaTeX into words and
`rows.rs` reads a table. The hover writes the parts as Markdown, and `tex-ls/about` gives
them to an editor that draws them itself. Neither parses anything of its own.
`tex-ls/outline` walks from the main file through all that it loads and gives the titles
of the whole document in the same way.

## Order of completions

What fits comes first, then what is close or usual. Labels are sorted by their
distance in the document, and those above go before those below. Citations start with
the ones that the text has used last. Commands follow
`data/usage.txt`, and those of the project come after the common ones.

A path is found by any part of a file's name in the folders below, too, nearest first.
The search stops after 400 folders, and the answer is then incomplete, as it is before
the first letter: the client has to ask again.

VS Code sorts again by how well the typed text fits, and prefers what is equal to
it. So every item says that it starts with the typed text and is longer, and our
order decides.

## Doubt means silence

A false report costs more trust than a missing one. Nesting is not checked in
packages, or where branches of a condition nest differently. Missing files are
reported only once it is known what the TeX installation has. `lab/plant.py`
guards the other direction, because silence looks like correctness.

## One thread answers

One thread reads a message, answers it and writes the answer. Handing a request
to another thread would take longer than answering it, so there are no snapshots
and no cancellation.

Three things happen elsewhere, because they would make an answer wait:

* reading files at the start
* asking TeX what it has, which takes longer than the start itself
* reporting problems, 3 ms after an edit. Edits closer together share a report.

What an answer costs beyond finding it is kept small too. JSON is written
directly into one buffer that is used again for the next message, and the buffer
goes out in one write. The standard output of Rust is line buffered and made two
writes of every message. Completions get their descriptions while they are
written, so nothing is described that is not sent. Editors ask for repairs at every
step of the cursor. They get them from the report that was sent last, unless a
change has made it due again.

An idle server does nothing. If the client does not report changed files, the
server looks for them when it gets a request, at most once per second.

A home folder is not a project and is not searched. Other searches end after two
seconds. A file opened on its own brings the files next to it and above it.

## Code in other languages

`listing.rs` colors listings. It knows the comments, strings and words of a language
and nothing else, which is what a reader needs to see a mistake in one. An editor
that has its own grammar for a language says so and keeps it.

## Boundaries

* The core has no IO, and threads only where a host asks for them. The exceptions
  are `disk.rs`, `exclude.rs`, `server.rs`, `viewer.rs`, `installed.rs`,
  `library.rs` and `main.rs`. `unsafe` code is forbidden.
* Dependencies are `memchr`, `serde_json` and `toml`, and `wasm-bindgen` in
  `browser/`.
* The command table in `commands.rs` holds only what the scanner needs to find
  names.
* A viewer finds its server through a file that only the user can read. The file
  has the port and a random word, and a message without the word is ignored.
