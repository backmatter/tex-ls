# Performance

Measured on 2026-12-26 with `lab/speed.py` on a 16-core Linux machine that was
also compiling other programs, with a load of 7 to 15. The servers take turns, so
that hits all of them. Compared are the official release binaries of Badness 1.0.0
and TexLab 5.26.0. *Time* is what passes between sending a message and having the
whole answer. *CPU* is the processor time per message, with everything the server
does afterwards. Both are in milliseconds. *Ratio* is the best other server
divided by tex-ls. Edits are followed by a request for a definition, so they
include processing the change.

| 12 files, 0.3 MB | tex-ls | Badness | TexLab | ratio, time | ratio, CPU |
|---|---:|---:|---:|---:|---:|
| start until a name in another file resolves | 5.0 | 38.8 | 32.7 | 6.6 | **1.1** |
| type a letter | 0.34 | 1.93 | 5.19 | 5.8 | 29 |
| change a label | 0.37 | 2.04 | 6.37 | 5.6 | 32 |
| completion | 0.21 | 2.15 | 1.39 | 6.8 | 12 |
| outline | 0.20 | 2.56 | 1.27 | 6.5 | 9.7 |
| symbol search | 0.10 | 4.99 | 3.79 | 38 | 47 |
| references | 0.07 | 0.82 | 0.62 | 8.7 | 9.6 |
| definition | 0.05 | 0.27 | 0.33 | 5.9 | 8.8 |
| *empty request* | 0.04 | 0.09 | 0.08 | 2.1 | 3.2 |
| memory, MB | 12 | 27 | 28 | **2.2** | |

| 1,000 files | tex-ls | Badness | ratio, time | ratio, CPU |
|---|---:|---:|---:|---:|
| **3 MB**: start | 22 | 952 | 43 | 6.4 |
| type a letter | 0.19 | 2.25 | 12 | 24 |
| change a label | 0.33 | 3.17 | 9.5 | 18 |
| completion | 0.15 | 4.64 | 31 | 33 |
| outline | 0.04 | 1.59 | 42 | 71 |
| symbol search | 0.82 | 45.2 | 55 | 64 |
| references | 0.16 | 0.99 | 6.2 | 6.1 |
| definition | 0.04 | 0.22 | 5.0 | 7.3 |
| memory, MB | 21 | 101 | **4.8** | |
| **20 MB**, 1 MB open, 20,000 entries: start | 80 | 2,087 | 26 | 10 |
| type a letter | 1.9 | 18.8 | 9.7 | 85 |
| change a label | 1.9 | 21.4 | 12 | 85 |
| completion | 0.9 | 124 | 135 | 170 |
| outline | 1.8 | 40.6 | 23 | 30 |
| symbol search | 3.1 | 213 | 69 | 66 |
| references | 0.37 | 3.88 | 11 | 12 |
| definition | 0.04 | 0.16 | **4.3** | 5.4 |
| memory, MB | 58 | 571 | 9.8 | |

Everything is at least five times faster except what is bold. On a quiet machine,
a definition takes 0.03 ms, which is close to an empty request, and the ratio is
smaller there.

* An empty request takes 0.04 ms. That is the way through two pipes and waking a
  process up, and it is all of the time of a definition and most of the time of
  references in the small project. A server cannot get below it.
* After the start, tex-ls reads the packages that the document loads, in
  the background. It needs them for completion, for hover and to report unknown
  commands. That is most of its processor time in the small project, and 5 of its
  12 MB.

## In a web page

Measured with `lab/page.mjs` in Node with the worker of Citet and the source of
the Ethereum yellow paper, six files. The table shows the median of three runs on
a busy machine.

| ms | tex-ls |
|---|---:|
| open the project | 32 |
| type a letter and complete | 3.6 |
| diagnostics | 13 |
| colors | 10 |
| folds | 0.3 |
| format | 26 |
| memory, MB | 4 |
| module, MB | 2.7 |
| module, compressed | 0.9 |

## How it is measured

* All servers run at the same time and take turns. The tables show the median of
  three runs, for the 20 MB of a single one.
* Other work on the machine can only make an answer later, never earlier. The
  time is therefore the one that the fastest quarter of the answers stays within.
* There is a pause after every edit, because nobody types without one.
  Without it, the other servers would be charged for work they do in the
  background.
* The answers are not always the same size. tex-ls returns at most 200
  completions and 256 symbols and asks to be called again. Badness returned up
  to 20,000 completions. In the small project both returned all 150, and TexLab
  24. TexLab returned nothing for the symbol search.
* The first completion after a change to the bibliography describes its entries
  and takes about 0.2 ms longer. The table shows the ones after that.
* The very first start on a machine also runs `kpsewhich` in the background, to
  learn where TeX keeps its files. That takes about 55 ms. Its answer is kept, so
  the table shows a start without it.
* TexLab did not finish the 1,000-file project within 40 seconds in an earlier
  run, so it is missing from the second table.
* Badness and tex-ls run with only the checks that both have. Badness finds names
  in other files only while the main file is open, so the script opens it.
* The projects are generated. They show scale and not the variety of real
  documents.

## Findings on real documents

100 projects with 29.5 MB of source, among them the Stacks Project and the Dart
specification.

| Planted mistakes that were found | tex-ls | Badness |
|---|---:|---:|
| undefined reference | 91 | 91 |
| undefined citation | 91 | 89 |
| duplicate label | 100 | 100 |
| environment without an end | 100 | 100 |

The nine documents without the first two lack files, which tex-ls reports
instead.

On the originals both report the same eight undefined references. Badness
reports 27,601 more, nearly all in the Stacks Project, which refers to other
documents with `xr`. It also reports four citations whose `\bibitem` is in the
same file. tex-ls reports no name that Badness does not.
