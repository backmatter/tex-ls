//! Patterns of `.gitignore` files and of `exclude`: which files are not part of
//! a project. The last pattern that fits decides.
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct Pattern {
    /// Fits below this folder only.
    folder: PathBuf,
    /// Without its marks: `!` in front and slashes around.
    glob: String,
    negated: bool,
    folders_only: bool,
    /// Starts at the folder. Others fit a name at any depth.
    anchored: bool,
}

#[derive(Clone, Default)]
pub struct Patterns(Vec<Arc<Pattern>>);

impl Patterns {
    pub fn add<'a>(&mut self, folder: &Path, lines: impl IntoIterator<Item = &'a str>) {
        for line in lines {
            let line = line.strip_suffix('\r').unwrap_or(line);
            // A blank at the end counts only behind a backslash.
            let mut glob = line.trim_end_matches(' ');
            if glob.ends_with('\\') && glob.len() < line.len() {
                glob = &line[..=glob.len()];
            }
            let negated = glob.starts_with('!');
            glob = &glob[usize::from(negated)..];
            if glob.is_empty() || glob.starts_with('#') && !negated {
                continue;
            }
            let folders_only = glob.ends_with('/');
            glob = glob.strip_suffix('/').unwrap_or(glob);
            let anchored = glob.contains('/');
            glob = glob.strip_prefix('/').unwrap_or(glob);
            if !glob.is_empty() {
                self.0.push(Arc::new(Pattern {
                    folder: folder.to_owned(),
                    glob: glob.to_owned(),
                    negated,
                    folders_only,
                    anchored,
                }));
            }
        }
    }

    /// Reads the `.gitignore` of a folder.
    pub fn read(&mut self, folder: &Path) {
        if let Ok(text) = std::fs::read_to_string(folder.join(".gitignore")) {
            self.add(folder, text.split('\n'));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether a path is left out. Its folders are asked first, because nothing
    /// brings back what is below a folder that is left out.
    pub fn hides(&self, path: &Path, is_folder: bool) -> bool {
        let last = self.0.iter().rev().find(|pattern| {
            let Some(inner) = path.strip_prefix(&pattern.folder).ok().and_then(Path::to_str) else {
                return false;
            };
            let inner = if cfg!(windows) { inner.replace('\\', "/") } else { inner.to_owned() };
            let name = inner.rsplit('/').next().unwrap_or_default();
            let tried = if pattern.anchored { &inner } else { name };
            (is_folder || !pattern.folders_only) && !inner.is_empty() && fits(pattern.glob.as_bytes(), tried.as_bytes())
        });
        last.is_some_and(|pattern| !pattern.negated)
    }

    /// The same for a file whose folders were not asked.
    pub fn hides_file(&self, path: &Path) -> bool {
        let mut above: Vec<&Path> = path.ancestors().skip(1).collect();
        above.reverse();
        !self.is_empty() && (above.iter().any(|folder| self.hides(folder, true)) || self.hides(path, false))
    }
}

/// `*` and `?` do not cross slashes, and `**` does between slashes.
fn fits(glob: &[u8], text: &[u8]) -> bool {
    match glob {
        [] => text.is_empty(),
        b"**" => !text.is_empty(),
        [b'*', b'*', b'/', rest @ ..] => {
            fits(rest, text) || (0..text.len()).any(|at| text[at] == b'/' && fits(rest, &text[at + 1..]))
        }
        [b'/', b'*', b'*'] => text.len() > 1 && text[0] == b'/',
        [b'/', b'*', b'*', rest @ ..] if rest.starts_with(b"/") => {
            fits(rest, text) || (1..text.len()).any(|at| text[at] == b'/' && text[0] == b'/' && fits(rest, &text[at..]))
        }
        [b'*', rest @ ..] => {
            let end = text.iter().position(|&byte| byte == b'/').unwrap_or(text.len());
            (0..=end).any(|at| fits(rest, &text[at..]))
        }
        [b'?', rest @ ..] => text.first().is_some_and(|&byte| byte != b'/') && fits(rest, &text[1..]),
        [b'[', rest @ ..] => match (set(rest), text) {
            (Some((accepts, rest)), [byte, text @ ..]) => *byte != b'/' && accepts(*byte) && fits(rest, text),
            _ => false,
        },
        [b'\\', byte, rest @ ..] | [byte, rest @ ..] => text.first() == Some(byte) && fits(rest, &text[1..]),
    }
}

/// `a-z]` or `!abc]`: what it accepts, and the pattern behind it.
fn set(glob: &[u8]) -> Option<(impl Fn(u8) -> bool, &[u8])> {
    let negated = matches!(glob.first(), Some(b'!' | b'^'));
    let inner = &glob[usize::from(negated)..];
    // A bracket in the first place is an ordinary character.
    let end = 1 + inner.get(1..)?.iter().position(|&byte| byte == b']')?;
    let (inner, rest) = (&inner[..end], &inner[end + 1..]);
    let accepts = move |byte: u8| {
        let mut at = 0;
        let mut found = false;
        while at < inner.len() {
            if at + 2 < inner.len() && inner[at + 1] == b'-' {
                found |= (inner[at]..=inner[at + 2]).contains(&byte);
                at += 3;
            } else {
                found |= inner[at] == byte;
                at += 1;
            }
        }
        found != negated
    };
    Some((accepts, rest))
}
