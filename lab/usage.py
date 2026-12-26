#!/usr/bin/env python3
"""Count what documents use, for the order of completions in data/usage.txt.

    usage.py FOLDER.. > data/usage.txt

Each folder has a folder for every project, and each project counts once. What
nearly everybody needs is in front, because few projects have a talk or a
thesis in them.
"""
import collections, pathlib, re, sys

LOADS = {"package": r"\\(?:usepackage|RequirePackage)\s*(?:\[[^\]]*\])?\s*\{([^}]*)\}",
         "class": r"\\documentclass\s*(?:\[[^\]]*\])?\s*\{([^}]*)\}",
         "theme": r"\\usetheme\s*(?:\[[^\]]*\])?\s*\{([^}]*)\}",
         "library": r"\\usetikzlibrary\s*\{([^}]*)\}",
         "bibstyle": r"\\bibliographystyle\s*\{([^}]*)\}",
         "environment": r"\\begin\s*\{([a-zA-Z*]+)\}",
         "command": r"\\([a-zA-Z]{2,})"}
MOST = {"package": 150, "class": 40, "theme": 30, "library": 40, "bibstyle": 40, "environment": 120, "command": 500}
FIRST = {"package": "amsmath graphicx hyperref amssymb geometry babel booktabs xcolor tikz cleveref siunitx biblatex",
         "class": "article report book beamer letter scrartcl scrreprt scrbook memoir standalone IEEEtran",
         "theme": "Madrid metropolis Berlin Warsaw CambridgeUS Boadilla Copenhagen default Singapore Frankfurt AnnArbor Darmstadt",
         "library": "arrows.meta positioning calc shapes.geometric decorations.pathreplacing patterns backgrounds fit matrix intersections",
         "bibstyle": "plain plainnat unsrt unsrtnat IEEEtran alpha abbrv abbrvnat apalike elsarticle-num ACM-Reference-Format amsplain",
         "environment": "document itemize enumerate figure table tabular equation align center abstract description frame tikzpicture minipage",
         "command": "section subsection label ref cite item textbf textit emph includegraphics caption centering usepackage begin end subsubsection chapter "
                    "frac footnote newcommand renewcommand input include url href cref eqref paragraph texttt title author date maketitle tableofcontents "
                    "left right sum int sqrt alpha beta gamma delta epsilon lambda mu pi sigma theta omega partial infty times cdot leq geq mathbb mathbf "
                    "mathcal mathrm text hspace vspace newpage clearpage documentclass bibliography bibliographystyle printbibliography addbibresource"}
counts = {kind: collections.Counter() for kind in LOADS}
for project in (path for folder in sys.argv[1:] for path in sorted(pathlib.Path(folder).iterdir()) if path.is_dir()):
    seen = {kind: set() for kind in LOADS}
    for path in project.rglob("*.tex"):
        text = re.sub(r"(?<!\\)%.*", "", path.read_bytes().decode("utf-8", "replace"))
        own = set(re.findall(r"\\(?:re|provide)?(?:newcommand|def|let|DeclareMathOperator)\*?\s*\{?\\([a-zA-Z]+)", text))
        own |= set(re.findall(r"\\newtheorem\*?\{([^}]*)\}", text)) | set(re.findall(r"\\newenvironment\*?\{([^}]*)\}", text))
        for kind, pattern in LOADS.items():
            names = (name.strip() for found in re.findall(pattern, text) for name in found.split(","))
            seen[kind].update(name for name in names if re.fullmatch(r"[A-Za-z][\w.*-]*", name) and name not in own)
    for kind, names in seen.items():
        counts[kind].update(names)
print("# What documents use, the most common first, by lab/usage.py.")
for kind, count in counts.items():
    names = [name for name, number in sorted(count.items(), key=lambda pair: (-pair[1], pair[0])) if number > 1]
    names = list(dict.fromkeys(FIRST[kind].split() + names))
    print(f"{kind}: {' '.join(names[:MOST[kind]])}")
