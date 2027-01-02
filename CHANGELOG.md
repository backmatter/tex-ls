# Changelog

## Unreleased

## [0.1.12](https://github.com/backmatter/tex-ls/compare/v0.1.11...v0.1.12) - 2027-01-02

### Documentation
- Remove the instructions for agents

## [0.1.11](https://github.com/backmatter/tex-ls/compare/v0.1.10...v0.1.11) - 2026-12-29

### Added
- Know the packages that come with Shipout ([#34](https://github.com/backmatter/tex-ls/pull/34))
- The outline of a whole document ([#33](https://github.com/backmatter/tex-ls/pull/33))

### Fixed
- Report a missing end of a table row once ([#36](https://github.com/backmatter/tex-ls/pull/36))
- Show the last of two labels with one name, and no star that is not there ([#31](https://github.com/backmatter/tex-ls/pull/31))

## [0.1.10](https://github.com/backmatter/tex-ls/compare/v0.1.9...v0.1.10) - 2026-12-27

### Added
- Show what a reference refers to, and find files in any folder ([#30](https://github.com/backmatter/tex-ls/pull/30))

### Fixed
- Repair the bugs found in the code audit and remove repeated code ([#28](https://github.com/backmatter/tex-ls/pull/28))

## [0.1.9](https://github.com/backmatter/tex-ls/compare/v0.1.8...v0.1.9) - 2026-12-26

### Added
- Find what stops TeX, and explain it like texe ([#24](https://github.com/backmatter/tex-ls/pull/24))
- Finish what you type in VS Code ([#25](https://github.com/backmatter/tex-ls/pull/25))

### Fixed
- Accept the best suggestion in VS Code: `\cit` inserted `\nocite`, and `$\alp` inserted `\Alph` ([#25](https://github.com/backmatter/tex-ls/pull/25))

## [0.1.8](https://github.com/backmatter/tex-ls/compare/v0.1.7...v0.1.8) - 2026-12-26

### Added
- Replace the core with our own language server ([#19](https://github.com/backmatter/tex-ls/pull/19))

### Documentation
- *(vscode)* Rewrite the store page and its search words ([#21](https://github.com/backmatter/tex-ls/pull/21))

### Fixed
- Correct what a review of the new engine found ([#22](https://github.com/backmatter/tex-ls/pull/22))

## [0.1.7](https://github.com/backmatter/tex-ls/compare/v0.1.6...v0.1.7) - 2026-12-05

### Fixed
- Improve command completion and primitive-command messages, stop flagging \bgroup/\egroup ([#17](https://github.com/backmatter/tex-ls/pull/17))
- Check references through label wrappers and xr, report CLI file diagnostics, clear audits ([#16](https://github.com/backmatter/tex-ls/pull/16))
- Correct editor diagnostics, completion and formatter defaults ([#14](https://github.com/backmatter/tex-ls/pull/14))

## [0.1.6](https://github.com/backmatter/tex-ls/compare/v0.1.5...v0.1.6) - 2026-11-04

### Added
- Find texe build artifacts without configuration

### Changed
- Keep automatic releases in tex-ls

### Fixed
- Look for texe output only in the nearest texe project

## [0.1.5](https://github.com/backmatter/tex-ls/compare/v0.1.4...v0.1.5) - 2026-10-28

### Fixed
- *(vscode)* Use secure publisher authentication dependencies
- Handle package installation without scanning generated sources

## [0.1.4](https://github.com/backmatter/tex-ls/compare/v0.1.3...v0.1.4) - 2026-10-16

### Fixed
- Handle closed macOS sockets and normalize citation origins
- Refresh restored packages and correct native path handling
- Harden language features and reorganize implementation
- Improve semantic highlighting and language server performance

- Reduce repeated parsing and project scans during completion, highlighting,
  diagnostics, navigation, formatting, and bulk edits. Bound retained request caches
  and reuse source facts after incremental updates.
- Improve lossless parsing and full/incremental equivalence for malformed input,
  macro definitions, docstrip sources, literal bodies, and embedded code.
- Distinguish prose, literal content, paths, and math in semantic highlighting.
  Add declaration and text-style modifiers, Python listing colors, and embedded
  grammar support for explicit C, C++, JavaScript, TypeScript, JSON, CSS, and HTML.
- Preserve comments and protected layout during formatting. Batch safe fixes and
  range edits without changing their meaning or splitting Unicode characters.
- Improve bibliography key and string navigation, completion, rename, and
  diagnostics across loaded resources, including literal entry dependencies and
  Biber aliases. Decline edits when resolution is ambiguous.
- Offer package-load quick fixes for supported commands in plain `article`,
  `report`, and `book` documents with verified installed package sources. Recognize
  `.clo` files and refresh package assistance after installation changes.
- Add semantic-token delta responses and extend native/browser parity coverage.
  Reject malformed requests safely and cancel stale native rename previews.
- Fix project discovery, source acquisition, watcher refresh, compiler diagnostics,
  source relocation, and cleanup across native and browser hosts.

## [0.1.3](https://github.com/backmatter/tex-ls/compare/v0.1.2...v0.1.3) - 2026-10-01

### Added
- Improve LaTeX editing and fix Salsa memory safety ([#4](https://github.com/backmatter/tex-ls/pull/4))

### Fixed
- Update vulnerable VS Code dependencies ([#7](https://github.com/backmatter/tex-ls/pull/7))

## [0.1.2](https://github.com/backmatter/tex-ls/compare/v0.1.0...v0.1.2) - 2026-09-14

- Support project-local TeX packages without requiring a system TeX installation.
- Refresh completions when packages are installed or removed.
- Track build outputs in editor-excluded directories.
- Allow build tools to provide compiler diagnostics without duplicates.
- Preserve editor formatting settings in build-only projects.

## 0.1.0

First release of tex-ls, a LaTeX and BibTeX language server, formatter, and
linter written in Rust.

- Native language server over stdio, with completion, navigation, rename,
  diagnostics, code actions, semantic highlighting, and document structure.
- Formatting and linting for LaTeX and BibTeX, with configuration, suppression
  comments, and safe lint fixes.
- Lossless parsing and incremental reparsing, with recovery for malformed and
  deeply nested input.
- Browser sessions through WebAssembly, sharing the native language engine.

Prebuilt executables are available for Linux, macOS, and Windows on x86-64 and
ARM64. Install with Homebrew, Mason, or the platform installer. See the
[README](README.md) for installation and editor setup.
