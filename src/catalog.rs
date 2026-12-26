//! What is known about packages where they are not installed: the names of all
//! files of TeX Live, and what the common ones define. `lab/catalog.rs` makes
//! both tables from the packages themselves.
use crate::library::Summary;
use std::collections::HashMap;
use std::sync::OnceLock;

/// `>` files that a file loads, `=` its options, `@` environments, and commands.
const FILES: &str = include_str!("../data/packages.txt");
/// Names below their ending.
const NAMES: &str = include_str!("../data/catalog.txt");

/// All files, by name.
pub fn names() -> impl Iterator<Item = String> {
    let sections = NAMES.split("\n\n").skip(1).filter_map(|section| section.split_once('\n'));
    sections.flat_map(|(ending, names)| names.split_ascii_whitespace().map(move |name| format!("{name}{ending}")))
}

/// The common document classes.
pub fn classes() -> impl Iterator<Item = &'static str> {
    FILES.lines().filter_map(|line| line.strip_prefix("# ")?.strip_suffix(".cls"))
}

/// What a file has for its users.
pub fn summary(name: &str) -> Option<Summary> {
    static PARTS: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    let parts = PARTS.get_or_init(|| {
        let parts = FILES.trim_end().split("\n\n# ").skip(1);
        parts.map(|part| part.split_once('\n').unwrap_or((part, ""))).collect()
    });
    Some(Summary::listed(name, parts.get(name)?))
}
