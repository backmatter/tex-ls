# Rules for bibliographies

What `tex-ls check` and the editor report in `.bib` files. Documents have
[their own rules](linter-rules.md).

[Settings](configuration.md#lint) turn rules on and off, and
[comments](../guide/linting.md#comments) do so for a part of a file.
`tex-ls check --fix` applies the fixes marked as safe. They keep the printed
document as it is, or make it what was certainly meant. `--unsafe-fixes`
applies the others as well.

| Rule | Severity | Default | Fix |
| --- | --- | --- | --- |
| [`broken-entry`](#broken-entry) | error | on | safe |
| [`duplicate-entry`](#duplicate-entry) | warning | on |  |
| [`unknown-entry-type`](#unknown-entry-type) | warning | on | unsafe |
| [`missing-required-field`](#missing-required-field) | warning | on |  |
| [`unknown-field`](#unknown-field) | warning | on | unsafe |
| [`empty-field`](#empty-field) | hint | on | safe |
| [`duplicate-field`](#duplicate-field) | warning | on | safe |
| [`undefined-string`](#undefined-string) | warning | on |  |
| [`unused-string`](#unused-string) | hint | on |  |
| [`undefined-entry`](#undefined-entry) | warning | on |  |
| [`unused-entry`](#unused-entry) | hint | off |  |
| [`title-capitalization`](#title-capitalization) | hint | off | unsafe |
| [`encoding-hints`](#encoding-hints) | hint | off |  |

## `broken-entry`

An entry of a bibliography that BibTeX cannot read.

```bibtex
@misc{used title={A}}
```

> error: a `,` is missing behind the key `used`

The fix makes this of it:

```bibtex
@misc{used, title={A}}
```

Nothing is reported for:

```bibtex
@misc{used}

@misc{used,}

@misc( used , title = {A} , )
```

## `duplicate-entry`

A bibliography key that is defined more than once in a document.

```bibtex
@misc{used}@misc{Used}
```

> warning: BibTeX does not tell the key `Used` from `used`

## `unknown-entry-type`

A type of entry that looks like a misspelled one.

```bibtex
@arcticle{used, title={a}}
```

> warning: there is no type of entry `@arcticle`\
> help: did you mean `@article`?

The fix, which is not safe, makes this of it:

```bibtex
@article{used, title={a}}
```

Nothing is reported for:

```bibtex
@dataset{used}

@mytype{used}
```

## `missing-required-field`

An entry without a field that its type needs.

```bibtex
@inbook{used, title={A}, year=1}
```

> warning: this `inbook` has no `author` or `editor`, `booktitle` or `chapter` or `pages`

Nothing is reported for:

```bibtex
@inbook{used, title={A}, year=1, editor={B}, chapter=2}

@manual{used, title={A}}
```

## `unknown-field`

A field that looks like a misspelled one.

```bibtex
@misc{used, auhtor={a}}
```

> warning: there is no field `auhtor`\
> help: did you mean `author`?

The fix, which is not safe, makes this of it:

```bibtex
@misc{used, author={a}}
```

Nothing is reported for:

```bibtex
@misc{used, abstract={a}, my-notes={b}, _author={c}}
```

## `empty-field`

A field without a value.

```bibtex
@misc{used, note={}, year=1}
```

> hint: `note` is empty

The fix makes this of it:

```bibtex
@misc{used, year=1}
```

Nothing is reported for:

```bibtex
@misc{used, note={a}}
```

## `duplicate-field`

A field that an entry has twice.

```bibtex
@misc{used, note={a}, note={a}}
```

> warning: `note` is in this entry twice

The fix makes this of it:

```bibtex
@misc{used, note={a}}
```

Nothing is reported for:

```bibtex
@misc{used, note={a}, title={a}}
```

## `undefined-string`

A name without quotes that no `@string` defines.

```bibtex
@misc{used, month=jam}
```

> warning: there is no string `jam`

Nothing is reported for:

```bibtex
@misc{used, month=jan # " 1"}

@string{jam={J}}@misc{used, month=JAM}
```

## `unused-string`

A `@string` that nothing uses.

```bibtex
@string{jam={J}}
```

> hint: nothing uses the string `jam`

Nothing is reported for:

```bibtex
@string{jam={J}}@misc{used, note=jam}
```

## `undefined-entry`

A `crossref` to an entry that does not exist.

```bibtex
@misc{used, crossref={gone}}
```

> warning: the bibliography has no entry `gone`

Nothing is reported for:

```bibtex
@misc{used, crossref={Other}}@misc{other}
```

## `unused-entry`

An entry that no document cites.

```bibtex
@misc{other}
```

> hint: no document cites `other`

Nothing is reported for:

```bibtex
@misc{used}
```

## `title-capitalization`

Capitals in a title without braces, which some styles make small.

```bibtex
@misc{used, title={The DNA test}}
```

> hint: some styles print `DNA` in small letters

The fix, which is not safe, makes this of it:

```bibtex
@misc{used, title={The {DNA} test}}
```

Nothing is reported for:

```bibtex
@misc{used, title={The {DNA} Test}}
```

## `encoding-hints`

Characters that BibTeX sorts wrongly. Biber has no such problem.

```bibtex
@misc{used, title={é}}
```

> hint: BibTeX sorts `é` wrongly; Biber does not

Nothing is reported for:

```bibtex
@misc{used, title={{\'e}}}
```
