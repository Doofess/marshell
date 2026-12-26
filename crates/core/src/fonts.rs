//! The font families installed on this PC, for the terminal font's picker. The app reads them from the system
//! (`src-tauri/src/fonts.rs`, DirectWrite) and names that reader here at start; this module says what each family is
//! called and whether it is fixed-width.

use marshell_protocol::api::{InstalledFont, InstalledFonts};
use std::sync::OnceLock;

/// One installed family as the system tells of it.
#[derive(Debug, Clone)]
pub struct SystemFont {
    /// The family's names, each with its locale ("en-us").
    pub names: Vec<(String, String)>,
    /// The old Windows family names of its regular face, which some settings and apps still use.
    pub windows_names: Vec<String>,
    /// A font of pictures, as the system flags it: what it draws for a letter isn't that letter.
    pub symbol: bool,
    /// The advance width of each of `plain_characters` in the regular face, in order; None where it has no glyph.
    pub widths: Vec<Option<u32>>,
}

/// The plain letters, digits and signs, the space among them, whose widths tell a fixed-width family.
pub fn plain_characters() -> impl Iterator<Item = char> {
    ' '..='~'
}

/// Reads the installed families, newly installed ones too. Blocking. A family it can't read is left out; an `Err` is
/// for when none can be listed.
pub type FontReader = fn() -> Result<Vec<SystemFont>, String>;

static SYSTEM_READER: OnceLock<FontReader> = OnceLock::new();

/// The app names its reader once, before it starts the core. Nothing is read until the list is asked for. A core
/// whose app named none (the command line's, every test's) lists no fonts.
pub fn set_system_reader(reader: FontReader) {
    let _ = SYSTEM_READER.set(reader);
}

pub(crate) fn system_reader() -> Option<FontReader> {
    SYSTEM_READER.get().copied()
}

/// What `reader` gives, as the list the window shows. Blocking.
pub(crate) fn installed(reader: Option<FontReader>) -> InstalledFonts {
    let Some(reader) = reader else {
        return InstalledFonts::default();
    };
    match reader() {
        Ok(fonts) => {
            let mut families: Vec<InstalledFont> = fonts.into_iter().filter_map(family).collect();
            families.sort_by_cached_key(|f| f.name.to_lowercase());
            InstalledFonts { listed: true, families }
        }
        Err(err) => {
            tracing::warn!("could not list the installed fonts: {err}");
            InstalledFonts::default()
        }
    }
}

/// The row of one family, or None when the system gives it no name. It is called by its English (US) name, else by its
/// first: a Nerd Font's known name ("JetBrainsMono Nerd Font") is that one, beside a short one ("JetBrainsMono NF").
fn family(font: SystemFont) -> Option<InstalledFont> {
    let fixed_width = fixed_width(&font);
    let name = font
        .names
        .iter()
        .find(|(locale, _)| locale.eq_ignore_ascii_case("en-us"))
        .or_else(|| font.names.first())
        .map(|(_, name)| name.clone())?;
    let mut other_names: Vec<String> = Vec::new();
    for other in font.names.into_iter().map(|(_, name)| name).chain(font.windows_names) {
        if other != name && !other_names.contains(&other) {
            other_names.push(other);
        }
    }
    Some(InstalledFont {
        name,
        other_names,
        fixed_width,
    })
}

/// Told from the widths, never from the font's own fixed-pitch flag: a Nerd Font with wide icons is fixed-width, and
/// a font that lacks a plain character, or has only pictures, is not.
fn fixed_width(font: &SystemFont) -> bool {
    let Some(&Some(first)) = font.widths.first() else {
        return false;
    };
    !font.symbol
        && first > 0
        && font.widths.len() == plain_characters().count()
        && font.widths.iter().all(|width| *width == Some(first))
}
