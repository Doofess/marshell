//! What a tab's shell is told of its terminal's colours as it starts (#344): `TERMINAL_BACKGROUND`, the background as
//! `#rrggbb`, and `COLORFGBG`, whether it is dark or light. Only the window knows what a terminal draws (its palettes,
//! High contrast, an imported theme, a profile's override), so the core takes the value from it, keeps it with the tab,
//! and says nothing where it has none.

use marshell_protocol::api::ColorScheme;

/// Tool-neutral on purpose: the tools that read it name no terminal (the owner's decision of 2026-12-25 on #344).
pub(super) const BACKGROUND: &str = "TERMINAL_BACKGROUND";

/// The colours one shell starts with. A background in it is always a checked one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Colours {
    background: Option<String>,
    scheme: Option<ColorScheme>,
}

impl Colours {
    /// A new tab's, as its request says them. Without a scheme, it is the background's.
    pub(super) fn sent(background: Option<&str>, scheme: Option<ColorScheme>) -> Self {
        let background = background.and_then(checked);
        let scheme = scheme.or_else(|| background.as_deref().map(scheme_of));
        Self { background, scheme }
    }

    /// Those of a tab that starts again: `sent` is what the window draws at the click, and wins, since the theme may have
    /// changed since the tab's last shell; `saved`, what that shell started with, is for a caller that sends none. One
    /// sent that is no colour is no reason to take the saved one, which the window just said isn't it.
    pub(super) fn again(sent: Option<&str>, saved: Option<String>) -> Self {
        Self::sent(sent.or(saved.as_deref()), None)
    }

    pub(super) fn background(&self) -> Option<&str> {
        self.background.as_deref()
    }

    /// The variables, for the front of a shell's environment: the profile's own come after them and win.
    pub(super) fn env(&self) -> Vec<(String, String)> {
        let scheme = self
            .scheme
            .map(|scheme| ("COLORFGBG".to_string(), colorfgbg(scheme).to_string()));
        let background = self.background.clone().map(|value| (BACKGROUND.to_string(), value));
        scheme.into_iter().chain(background).collect()
    }
}

/// `value` as `#rrggbb` in lower case; None when it is anything but a `#` and six hex digits. The check is on what a
/// request or layout.json holds, so nothing else reaches a shell's environment, an administrator's included.
fn checked(value: &str) -> Option<String> {
    let digits = value.strip_prefix('#')?;
    let is_colour = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    is_colour.then(|| value.to_ascii_lowercase())
}

/// The scheme of a checked background, by the window's own rule (`schemeOfBackground` in
/// `src/features/terminal/terminalTheme.ts`), so a tab that starts again reads as its first shell did: dark when white
/// text has the better contrast on it.
fn scheme_of(background: &str) -> ColorScheme {
    let channel = |at: usize| {
        let v = f64::from(u8::from_str_radix(&background[at..at + 2], 16).unwrap_or(0)) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
    if luminance < 0.179 {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

/// The `COLORFGBG` value (foreground;background as ANSI palette numbers) for a terminal's scheme.
/// Some programs read it at start to choose a dark or light look.
fn colorfgbg(scheme: ColorScheme) -> &'static str {
    match scheme {
        ColorScheme::Dark => "15;0",
        ColorScheme::Light => "0;15",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorfgbg_values() {
        assert_eq!(colorfgbg(ColorScheme::Dark), "15;0");
        assert_eq!(colorfgbg(ColorScheme::Light), "0;15");
    }

    /// The default palettes, High contrast's, the two backgrounds `terminalTheme.test.ts` tries, and the greys on each
    /// side of where the window's rule turns.
    #[test]
    fn a_backgrounds_scheme_is_the_windows() {
        for dark in ["#242424", "#000000", "#002b36", "#757575"] {
            assert_eq!(scheme_of(dark), ColorScheme::Dark, "{dark}");
        }
        for light in ["#f6f5f3", "#ffffff", "#fdf6e3", "#767676"] {
            assert_eq!(scheme_of(light), ColorScheme::Light, "{light}");
        }
    }

    /// A request that says both is taken at its word, and one that says only the scheme gets no background made up.
    #[test]
    fn the_scheme_a_request_names_stands() {
        let var = |name: &str, value: &str| (name.to_string(), value.to_string());
        assert_eq!(
            Colours::sent(Some("#242424"), Some(ColorScheme::Light)).env(),
            vec![var("COLORFGBG", "0;15"), var("TERMINAL_BACKGROUND", "#242424")]
        );
        assert_eq!(
            Colours::sent(None, Some(ColorScheme::Dark)).env(),
            vec![var("COLORFGBG", "15;0")]
        );
        assert!(Colours::default().env().is_empty());
    }
}
