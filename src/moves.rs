//! What has to change in the text when files or folders get other names.
use crate::project::{File, FileId, Project, normal};
use crate::scan::{Fact, Kind};
use std::path::{Path, PathBuf};

/// Endings that TeX adds to the name of a picture.
pub const PICTURES: &[&str] = &["", ".pdf", ".png", ".jpg", ".jpeg", ".eps", ".svg", ".mps", ".bmp"];
/// The same without the dot, for completion.
pub(crate) const IMAGES: &[&str] = &["pdf", "png", "jpg", "jpeg", "eps", "svg", "mps", "bmp"];

/// Files or folders with their old and their new path.
struct Moves<'a>(&'a [(PathBuf, PathBuf)]);

impl Moves<'_> {
    fn renamed(&self, path: &Path) -> Option<PathBuf> {
        self.0.iter().find_map(|(old, new)| {
            let rest = path.strip_prefix(old).ok()?;
            Some(if rest.as_os_str().is_empty() { new.clone() } else { new.join(rest) })
        })
    }
}

/// How TeX names a file from a folder.
fn relative(base: &Path, path: &Path) -> String {
    let same = base.components().zip(path.components()).take_while(|(a, b)| a == b).count();
    let up = base.components().skip(same).map(|_| "..".to_owned());
    let down = path.components().skip(same).map(|part| part.as_os_str().to_string_lossy().into_owned());
    up.chain(down).collect::<Vec<_>>().join("/")
}

/// The same with or without the ending, as `old` has it.
pub fn spelled(base: &Path, path: &Path, old: &str) -> String {
    let mut new = relative(base, path);
    let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or_default();
    if !old.to_ascii_lowercase().ends_with(&format!(".{}", ending.to_ascii_lowercase())) {
        new.truncate(new.rfind('.').filter(|&dot| !new[dot..].contains('/')).unwrap_or(new.len()));
    }
    new
}

impl Project {
    /// The edits that keep everything loading the same files when files or
    /// folders move. `is_file` knows files that are not part of the project.
    pub fn move_files(
        &self,
        moves: &[(PathBuf, PathBuf)],
        is_file: impl Fn(&Path) -> bool,
    ) -> Vec<(FileId, u32, u32, String)> {
        let moves = Moves(moves);
        let mut out = Vec::new();
        for (id, file) in self.files() {
            self.moved_folders(id, file, &moves, &mut out);
            for (index, fact) in file.scan.facts.iter().enumerate() {
                use Kind::{Bib, Class, External, Graphics, Input, Listing, Only, Package};
                match fact.kind {
                    Input if fact.level == 2 && index > 0 => self.moved_import(id, file, index, &moves, &mut out),
                    Input | Only | Bib | Package | Class | External => {
                        let target = self.target(file, index).ok().and_then(|id| self.file(id));
                        if let Some(target) = target {
                            self.moved_load(id, file, fact, &target.path, &moves, &mut out);
                        }
                    }
                    Graphics | Listing => self.moved_picture(id, file, fact, &moves, &is_file, &mut out),
                    _ => {}
                }
            }
        }
        out
    }

    /// The folders above a file, which its names can start from.
    fn above<'a>(&'a self, file: &'a File) -> impl Iterator<Item = &'a Path> {
        let own = file.path.parent().unwrap_or(&file.path);
        own.ancestors().take_while(|base| self.roots.iter().any(|root| base.starts_with(root)))
    }

    /// Where the names of a file start from after the move.
    fn new_base(file: &File, base: &Path, moves: &Moves) -> PathBuf {
        let new = moves.renamed(&file.path).filter(|_| file.path.parent() == Some(base));
        new.and_then(|path| path.parent().map(Path::to_owned)).unwrap_or_else(|| base.to_owned())
    }

    fn moved_load(&self, id: FileId, file: &File, fact: &Fact, target: &Path, moves: &Moves, out: &mut Vec<Edit>) {
        let name = &*file.name(fact);
        let fits = |base: &&Path| {
            let path = normal(&base.join(name));
            path == target || path == target.with_extension("")
        };
        let Some(base) = self.above(file).find(fits) else { return };
        let new_base = Self::new_base(file, base, moves);
        let new_target = moves.renamed(target);
        if new_target.is_some() || new_base != base {
            let new = spelled(&new_base, new_target.as_deref().unwrap_or(target), name);
            replace(id, file, fact, name, new, out);
        }
    }

    /// `\import{folder/}{name}`
    fn moved_import(&self, id: FileId, file: &File, index: usize, moves: &Moves, out: &mut Vec<Edit>) {
        let (folder, fact) = (&file.scan.facts[index - 1], &file.scan.facts[index]);
        let Some(target) = self.target(file, index).ok().and_then(|id| self.file(id)) else { return };
        let (place, name) = (file.str(folder), file.str(fact));
        let fits = |base: &&Path| {
            let path = normal(&base.join(place).join(name));
            path == target.path || path == target.path.with_extension("")
        };
        let Some(base) = self.above(file).find(fits) else { return };
        let new_base = Self::new_base(file, base, moves);
        let old = normal(&base.join(place));
        let new_target = moves.renamed(&target.path);
        if new_target.is_none() && new_base == base {
            return;
        }
        let new_target = new_target.unwrap_or_else(|| target.path.clone());
        // The name keeps its folders if they are the same.
        let depth = target.path.strip_prefix(&old).map_or(1, |rest| rest.components().count());
        let new = new_target.ancestors().nth(depth).unwrap_or(&new_target);
        let mut new_place = relative(&new_base, new);
        new_place.push_str(if new_place.is_empty() { "./" } else { "/" });
        if normal(Path::new(place)) != normal(Path::new(&new_place)) {
            out.push((id, folder.start, folder.end, new_place));
        }
        replace(id, file, fact, name, spelled(new, &new_target, name), out);
    }

    fn moved_picture(
        &self,
        id: FileId,
        file: &File,
        fact: &Fact,
        moves: &Moves,
        is_file: impl Fn(&Path) -> bool,
        out: &mut Vec<Edit>,
    ) {
        let name = &*file.name(fact);
        let picture = fact.kind == Kind::Graphics;
        let endings = if picture { PICTURES } else { &PICTURES[..1] };
        let folders = || self.graphics_folders(id).filter(|_| picture).map(|(.., folder)| folder);
        for base in self.above(file) {
            let new_base = Self::new_base(file, base, moves);
            for folder in std::iter::once("").chain(folders()) {
                let place = normal(&base.join(folder));
                let path = normal(&place.join(name));
                let mut paths = endings.iter().map(|ending| PathBuf::from(format!("{}{ending}", path.display())));
                // Asking for files is slow, and most of them stay.
                let Some(target) =
                    paths.find(|path| (moves.renamed(path).is_some() || new_base != base) && is_file(path))
                else {
                    continue;
                };
                let new_target = moves.renamed(&target).unwrap_or(target);
                // The folder is renamed where it is set.
                let new_place =
                    if folder.is_empty() { new_base.clone() } else { moves.renamed(&place).unwrap_or(place) };
                let from = if new_target.starts_with(&new_place) { &new_place } else { &new_base };
                return replace(id, file, fact, name, spelled(from, &new_target, name), out);
            }
        }
    }

    /// `\graphicspath{{folder/}}`
    fn moved_folders(&self, id: FileId, file: &File, moves: &Moves, out: &mut Vec<Edit>) {
        for (start, folder) in crate::look::graphics_folders(&file.text) {
            let found = self.above(file).find_map(|base| {
                let new_base = Self::new_base(file, base, moves);
                let new = moves.renamed(&normal(&base.join(folder)))?;
                Some(relative(&new_base, &new))
            });
            if let Some(mut new) = found {
                new.push_str(if folder.ends_with('/') { "/" } else { "" });
                out.push((id, start as u32, (start + folder.len()) as u32, new));
            }
        }
    }
}

type Edit = (FileId, u32, u32, String);

fn replace(id: FileId, file: &File, fact: &Fact, old: &str, new: String, out: &mut Vec<Edit>) {
    if normal(Path::new(old)) == Path::new(&new) {
        return;
    }
    // A macro that adds its folder cannot name a file in another one.
    let (prefix, suffix) = file.affixes(fact.start).unwrap_or_default();
    if let Some(inner) = new.strip_prefix(prefix).and_then(|new| new.strip_suffix(suffix)) {
        out.push((id, fact.start, fact.end, inner.to_owned()));
    }
}
