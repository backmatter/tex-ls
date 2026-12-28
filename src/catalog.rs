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

/// The same for the packages that come with the engine Shipout, which are not in
/// TeX Live. A TeX installation does not have them, and they still work.
const SHIPOUT: &str = include_str!("../data/shipout.txt");

/// The packages of Shipout.
pub fn shipout() -> impl Iterator<Item = &'static str> {
    SHIPOUT.lines().filter_map(|line| line.strip_prefix("# "))
}

/// All files, by name.
pub fn names() -> impl Iterator<Item = String> {
    let sections = NAMES.split("\n\n").skip(1).filter_map(|section| section.split_once('\n'));
    sections
        .flat_map(|(ending, names)| names.split_ascii_whitespace().map(move |name| format!("{name}{ending}")))
        .chain(shipout().map(str::to_owned))
}

/// The common document classes.
pub fn classes() -> impl Iterator<Item = &'static str> {
    FILES.lines().filter_map(|line| line.strip_prefix("# ")?.strip_suffix(".cls"))
}

/// What a file has for its users.
pub fn summary(name: &str) -> Option<Summary> {
    static PARTS: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    let parts = PARTS.get_or_init(|| {
        let parts = [FILES, SHIPOUT].into_iter().flat_map(|files| files.trim_end().split("\n\n# ").skip(1));
        parts.map(|part| part.split_once('\n').unwrap_or((part, ""))).collect()
    });
    Some(Summary::listed(name, parts.get(name)?))
}
