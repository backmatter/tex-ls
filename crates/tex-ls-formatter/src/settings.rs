//! Formatter input settings shared by native and embedded hosts.
use crate::formatter::{FormatStyle, ItemIndent, LineEnding, MathWrap, WrapMode};
use std::collections::BTreeMap;
const DEFAULT_LINE_WIDTH: u32 = 80;
const DEFAULT_INDENT_WIDTH: u32 = 2;

/// The paragraph policy when `wrap` is not configured. Formatting a document
/// must not rewrap prose nobody asked to rewrap: authored line breaks stay
/// unless the user chose a width to fill.
pub fn default_wrap(line_width_configured: bool) -> WrapMode {
    if line_width_configured {
        WrapMode::Reflow
    } else {
        WrapMode::Preserve
    }
}
fn default_indent_width() -> u32 {
    DEFAULT_INDENT_WIDTH
}
/// The `[format]` section of `tex-ls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "serde",
    serde(deny_unknown_fields, rename_all = "kebab-case")
)]
pub struct FormatConfig {
    /// The widest line the formatter produces, `80` when omitted. Setting it
    /// also asks for paragraphs to be filled to that width (`wrap = "reflow"`)
    /// unless `wrap` says otherwise.
    #[cfg_attr(feature = "serde", serde(default))]
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 1000)))]
    pub line_width: Option<u32>,
    #[cfg_attr(feature = "serde", serde(default = "default_indent_width"))]
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 1000)))]
    pub indent_width: u32,
    /// How continuation lines in list items are indented from the `\item`
    /// column. See [`ItemIndent`].
    #[cfg_attr(feature = "serde", serde(default))]
    pub item_indent: ItemIndent,
    /// The paragraph line-break policy. See [`WrapMode`]. When omitted, every
    /// file kind keeps its authored line breaks (`preserve`), or fills to
    /// `line-width` (`reflow`) when that is configured — see [`default_wrap`].
    /// The file's extension is not a layout input.
    #[cfg_attr(feature = "serde", serde(default))]
    pub wrap: Option<WrapMode>,
    /// The display-math line-break policy. See [`MathWrap`]. When omitted
    /// (or `auto`), it derives from the effective `wrap`: `preserve` keeps
    /// authored math breaks, every other wrap mode uses the amsmath-style
    /// breaker.
    #[cfg_attr(feature = "serde", serde(default))]
    pub math_wrap: Option<MathWrap>,
    /// How formatted line breaks are spelled. See [`LineEnding`]. When
    /// omitted (or `auto`), each file keeps the endings it was written with.
    #[cfg_attr(feature = "serde", serde(default))]
    pub line_ending: Option<LineEnding>,
    /// Document language (a BCP-47-style code, e.g. `en`, `de`, `pt-BR`), used by
    /// the `sentence`/`semantic` wrap modes to pick the sentence-boundary
    /// abbreviation profile. Unknown or absent languages fall back to English.
    /// (Auto-detection from babel/polyglossia is not yet implemented.)
    #[cfg_attr(feature = "serde", serde(default))]
    pub lang: Option<String>,
    /// User-supplied no-break abbreviations for the `sentence`/`semantic` wrap
    /// modes, keyed by language code or the literal `default` bucket (applied to
    /// every document). An abbreviation here never ends a sentence, so a line is
    /// not broken after it. Merged on top of the built-in per-language lists.
    #[cfg_attr(feature = "serde", serde(default))]
    pub no_break_abbreviations: BTreeMap<String, Vec<String>>,
}

impl Default for FormatConfig {
    fn default() -> Self {
        Self {
            line_width: None,
            indent_width: default_indent_width(),
            item_indent: ItemIndent::default(),
            wrap: None,
            math_wrap: None,
            line_ending: None,
            lang: None,
            no_break_abbreviations: BTreeMap::new(),
        }
    }
}

impl From<&FormatConfig> for FormatStyle {
    /// Maps the configured knobs; an omitted `wrap` resolves through
    /// [`FormatConfig::wrap_mode`]. A host with settings of its own (a CLI flag,
    /// an editor width) overrides the result.
    fn from(config: &FormatConfig) -> Self {
        FormatStyle {
            line_width: config.line_width.unwrap_or(DEFAULT_LINE_WIDTH) as usize,
            indent_width: config.indent_width as usize,
            item_indent: config.item_indent,
            wrap: config.wrap_mode(),
            // Unlike `wrap`, `math-wrap` has no per-file-kind default: the
            // configured value (or `Auto`) maps straight through, and `Auto`
            // resolves against the effective wrap inside the formatter.
            math_wrap: config.math_wrap.unwrap_or(MathWrap::Auto),
            // Also unlike `wrap`: the same for every file kind, and `Auto` is
            // resolved per document inside the formatter (from the endings the
            // source used).
            line_ending: config.line_ending.unwrap_or(LineEnding::Auto),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsError {
    pub field: &'static str,
    pub message: String,
}
impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}
impl std::error::Error for SettingsError {}
impl FormatConfig {
    pub fn resolve(&self) -> Result<ResolvedFormatSettings, SettingsError> {
        self.validate()?;
        let (language, no_break) = crate::formatter::sentence::resolve_owned(
            self.lang.as_deref(),
            &self.no_break_abbreviations,
        );
        Ok(ResolvedFormatSettings {
            style: FormatStyle::from(self),
            language,
            no_break,
        })
    }

    /// The paragraph policy these settings ask for.
    pub fn wrap_mode(&self) -> WrapMode {
        self.wrap
            .unwrap_or_else(|| default_wrap(self.line_width.is_some()))
    }

    pub fn validate(&self) -> Result<(), SettingsError> {
        for (field, value) in [
            ("line-width", self.line_width.unwrap_or(DEFAULT_LINE_WIDTH)),
            ("indent-width", self.indent_width),
        ] {
            if !(1..=1000).contains(&value) {
                return Err(SettingsError {
                    field,
                    message: format!("must be between 1 and 1000, got {value}"),
                });
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFormatSettings {
    pub style: FormatStyle,
    pub language: crate::formatter::sentence::SentenceLanguage,
    pub no_break: Vec<String>,
}
impl ResolvedFormatSettings {
    pub fn sentence_options(&self) -> crate::formatter::SentenceOptions<'_> {
        crate::formatter::SentenceOptions::from_resolved(self.language, &self.no_break)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraphs_keep_their_line_breaks_until_a_width_or_wrap_is_configured() {
        let wrap = |config: FormatConfig| config.resolve().unwrap().style.wrap;
        assert_eq!(wrap(FormatConfig::default()), WrapMode::Preserve);
        assert_eq!(
            wrap(FormatConfig {
                indent_width: 4,
                ..Default::default()
            }),
            WrapMode::Preserve
        );
        // Choosing a width asks for paragraphs filled to it.
        let filled = FormatConfig {
            line_width: Some(72),
            ..Default::default()
        };
        assert_eq!(wrap(filled.clone()), WrapMode::Reflow);
        assert_eq!(filled.resolve().unwrap().style.line_width, 72);
        // An explicit wrap always wins.
        assert_eq!(
            wrap(FormatConfig {
                wrap: Some(WrapMode::Preserve),
                ..filled
            }),
            WrapMode::Preserve
        );
        assert_eq!(
            wrap(FormatConfig {
                wrap: Some(WrapMode::Sentence),
                ..Default::default()
            }),
            WrapMode::Sentence
        );
        assert_eq!(
            FormatConfig::default().resolve().unwrap().style.line_width,
            80
        );
    }
}
