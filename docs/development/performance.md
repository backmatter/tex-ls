# Performance

Measured on 2026-12-25 with `lab/speed.py` on an otherwise quiet 16-core Linux
machine. Compared are the official release binaries of Badness 1.0.0 and TexLab
5.26.0. *Time* is what passes between sending a message and having the whole
answer. *CPU* is the processor time per message, with everything the server does
afterwards. Both are in milliseconds. *Ratio* is the best other server divided
by tex-ls. Edits are followed by a request for a definition, so they
include processing the change.

| 12 files, 0.3 MB | tex-ls | Badness | TexLab | ratio, time | ratio, CPU |
|---|---:|---:|---:|---:|---:|
| start until a name in another file resolves | 3.6 | 28.3 | 24.5 | 6.8 | **1.0** |
| type a letter | 0.31 | 1.69 | 4.46 | 5.5 | 34 |
| change a label | 0.30 | 2.15 | 5.72 | 7.1 | 32 |
| completion | 0.10 | 0.83 | 0.61 | 6.4 | 13 |
| outline | 0.08 | 1.10 | 0.54 | 6.9 | 11 |
| symbol search | 0.06 | 2.68 | 2.02 | 37 | 44 |
| references | 0.05 | 0.43 | 0.26 | **4.8** | 7.9 |
| definition | 0.03 | 0.13 | 0.12 | **3.6** | **4.8** |
| *empty request* | 0.04 | 0.11 | 0.09 | 2.2 | 2.8 |
| memory, MB | 11 | 27 | 28 | **2.5** | |

| 1,000 files | tex-ls | Badness | ratio, time | ratio, CPU |
|---|---:|---:|---:|---:|
| **3 MB**: start | 13 | 533 | 42 | 6.9 |
| type a letter | 0.19 | 1.85 | 9.9 | 19 |
| change a label | 0.35 | 3.27 | 9.4 | 19 |
| completion | 0.23 | 4.10 | 18 | 27 |
| outline | 0.09 | 1.57 | 18 | 43 |
| symbol search | 0.67 | 32.3 | 48 | 54 |
| references | 0.11 | 1.02 | 8.9 | 8.3 |
| definition | 0.08 | 0.11 | **1.5** | **3.8** |
| memory, MB | 19 | 101 | 5.5 | |
| **20 MB**, 1 MB open, 20,000 entries: start | 54 | 1,712 | 32 | 10 |
| type a letter | 1.5 | 16.2 | 11 | 87 |
| change a label | 1.7 | 19.9 | 12 | 74 |
| completion | 0.9 | 98.3 | 112 | 127 |
| outline | 1.4 | 16.4 | 12 | 17 |
| symbol search | 2.7 | 154 | 57 | 62 |
| references | 0.34 | 3.40 | 9.9 | 11 |
| definition | 0.04 | 0.12 | **3.1** | **4.0** |
| memory, MB | 56 | 575 | 10 | |

Everything is at least five times faster except what is bold. Repeated while
other work kept the machine busy, with a load of 19, all servers were slower, and
the ratio in time was between 4 and 139 for everything but the empty request.

* An empty request takes 0.04 ms. That is the way through two pipes and waking a
  process up, and it is all of the time of a definition and most of the time of
  references in the small project. A server cannot get below it.
* After the start, tex-ls reads the packages that the document loads, in
  the background. It needs them for completion, for hover and to report unknown
  commands. In the small project that is 38 of its 44 ms of processor time and 5
  of its 11 MB. On a machine without TeX, it takes 8 ms and 6 MB.

tex-ls 0.1.7, the current release, needs 159 ms to start on the small project,
21 ms for a letter, 2.6 ms for completion and 29 MB. tex-ls answers between
9 and 70 times faster in every row but the empty request, with less
than a thirteenth of the processor time. It takes a third of the memory.

## In a web page

Measured with `lab/page.mjs` in Node with the worker of Citet and the source of
the Ethereum yellow paper, six files. The table shows the median of three runs on
a busy machine.

| ms | tex-ls | tex-ls 0.1.7 |
|---|---:|---:|
| open the project | 32 | 38 |
| type a letter and complete | 3.6 | 314 |
| diagnostics | 13 | **3.8** |
| colors | 10 | 77 |
| folds | 0.3 | 11 |
| format | 26 | 241 |
| memory, MB | 4 | 5 |
| module, MB | 2.7 | 7.7 |
| module, compressed | 0.9 | 2.5 |

## How it is measured

* All servers run at the same time and take turns. The small project was measured
  three times and shows the median of the runs, the others once.
* Other work on the machine can only make an answer later, never earlier. The
  time is therefore the one that the fastest quarter of the answers stays within.
* There is a pause after every edit, because nobody types without one. An
  earlier version of the script had no pauses and looked for the end of the start
  only every 20 ms. That charged the other servers for work they do in the
  background, and the first numbers in this file were too good because of it.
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
* Badness and tex-ls 0.1.7 run with only the checks that all have. Badness finds
  names in other files only while the main file is open, so the script opens it.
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
