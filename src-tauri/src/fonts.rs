//! Reads the installed font families from DirectWrite for the core's font list (`stackade_core::fonts`): the core has
//! no COM interfaces, the app has.

use stackade_core::fonts::{SystemFont, plain_characters};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_GLYPH_METRICS, DWRITE_INFORMATIONAL_STRING_WIN32_FAMILY_NAMES, DWriteCreateFactory, IDWriteFactory,
    IDWriteFont, IDWriteFontCollection, IDWriteLocalizedStrings,
};
use windows::core::{BOOL, Result as Answer};

/// Every installed family, newly installed ones among them. Blocking, and slow on some PCs.
pub fn read() -> Result<Vec<SystemFont>, String> {
    let collection = installed().map_err(|e| format!("DirectWrite gave no font collection: {e}"))?;
    // SAFETY: a call on the live collection, with no argument.
    let count = unsafe { collection.GetFontFamilyCount() };
    readable(count, |index| family(&collection, index))
}

/// The system's fonts as they are now: asked to look for changes, so one installed a moment ago is there.
fn installed() -> Answer<IDWriteFontCollection> {
    let mut collection = None;
    // SAFETY: the factory is made here, and `collection` is a place for one interface, alive across the call.
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        factory.GetSystemFontCollection(&mut collection, true)?;
    }
    collection.ok_or_else(windows::core::Error::empty)
}

/// What one family says of itself, measured in its regular face.
fn family(collection: &IDWriteFontCollection, index: u32) -> Answer<SystemFont> {
    // SAFETY: COM calls on live interfaces; `index` is below the collection's count.
    let (names, font) = unsafe {
        let family = collection.GetFontFamily(index)?;
        let font = family.GetFirstMatchingFont(
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
        )?;
        (strings(&family.GetFamilyNames()?)?, font)
    };
    Ok(SystemFont {
        names,
        windows_names: windows_names(&font)?,
        // SAFETY: a call on the live font, with no argument.
        symbol: unsafe { font.IsSymbolFont() }.as_bool(),
        widths: widths(&font)?,
    })
}

/// The advance width of each plain character, None for one the face has no glyph for.
fn widths(font: &IDWriteFont) -> Answer<Vec<Option<u32>>> {
    let points: Vec<u32> = plain_characters().map(u32::from).collect();
    let count = points.len() as u32;
    let mut glyphs = vec![0u16; points.len()];
    let mut metrics = vec![DWRITE_GLYPH_METRICS::default(); points.len()];
    // SAFETY: `points`, `glyphs` and `metrics` each hold `count` items, which is what both calls are told.
    unsafe {
        let face = font.CreateFontFace()?;
        face.GetGlyphIndices(points.as_ptr(), count, glyphs.as_mut_ptr())?;
        face.GetDesignGlyphMetrics(glyphs.as_ptr(), count, metrics.as_mut_ptr(), false)?;
    }
    // Glyph 0 is the face's "no such character" box.
    Ok(glyphs
        .iter()
        .zip(&metrics)
        .map(|(glyph, metric)| (*glyph != 0).then_some(metric.advanceWidth))
        .collect())
}

/// The old Windows family names of a face ("OCR A Extended" for "OCR A"), if it has any.
fn windows_names(font: &IDWriteFont) -> Answer<Vec<String>> {
    let mut list = None;
    let mut there = BOOL(0);
    // SAFETY: a call on the live font; both places outlive it.
    unsafe {
        font.GetInformationalStrings(DWRITE_INFORMATIONAL_STRING_WIN32_FAMILY_NAMES, &mut list, &mut there)?;
    }
    match list {
        Some(list) => Ok(strings(&list)?.into_iter().map(|(_, name)| name).collect()),
        None => Ok(Vec::new()),
    }
}

/// A list of names as (locale, name).
fn strings(list: &IDWriteLocalizedStrings) -> Answer<Vec<(String, String)>> {
    // SAFETY: calls on the live list with an index below its count; each buffer is as long as the list says the
    // string is, plus its ending zero.
    unsafe {
        (0..list.GetCount())
            .map(|index| {
                let mut locale = vec![0u16; list.GetLocaleNameLength(index)? as usize + 1];
                list.GetLocaleName(index, &mut locale)?;
                let mut name = vec![0u16; list.GetStringLength(index)? as usize + 1];
                list.GetString(index, &mut name)?;
                Ok((text(&locale), text(&name)))
            })
            .collect()
    }
}

/// A zero-ended UTF-16 buffer as text.
fn text(wide: &[u16]) -> String {
    String::from_utf16_lossy(wide.split(|c| *c == 0).next().unwrap_or_default())
}

/// Each of `count` families that reads. One that doesn't (a broken font file) costs its own row, not the list; when
/// none reads, that is a failure.
fn readable(count: u32, family: impl Fn(u32) -> Answer<SystemFont>) -> Result<Vec<SystemFont>, String> {
    let mut fonts = Vec::new();
    let mut refused = None;
    for index in 0..count {
        match family(index) {
            Ok(font) => fonts.push(font),
            Err(e) => {
                eprintln!("StackADE: a font family can't be read and is left out of the list: {e}");
                refused = Some(e);
            }
        }
    }
    match refused {
        Some(e) if fonts.is_empty() => Err(format!("no font family can be read: {e}")),
        _ => Ok(fonts),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font(name: &str) -> SystemFont {
        SystemFont {
            names: vec![("en-us".into(), name.into())],
            windows_names: Vec::new(),
            symbol: false,
            widths: Vec::new(),
        }
    }

    fn broken() -> windows::core::Error {
        windows::core::Error::from_hresult(windows::core::HRESULT(0x8898_5000_u32 as i32))
    }

    #[test]
    fn a_family_that_cant_be_read_costs_its_own_row() {
        let fonts = readable(3, |i| {
            if i == 1 {
                Err(broken())
            } else {
                Ok(font(&i.to_string()))
            }
        })
        .unwrap();
        let names: Vec<&str> = fonts.iter().map(|f| f.names[0].1.as_str()).collect();
        assert_eq!(names, ["0", "2"]);
    }

    #[test]
    fn no_family_that_reads_is_a_failure() {
        assert!(readable(2, |_| Err(broken())).is_err());
        assert!(readable(0, |_| Err(broken())).unwrap().is_empty());
    }

    /// Every Windows has families of both kinds, so this names none.
    #[test]
    fn the_systems_families_come_with_their_names_and_widths() {
        let fonts = read().unwrap();
        let widths = stackade_core::fonts::plain_characters().count();
        assert!(fonts.iter().all(|f| !f.names.is_empty() && f.widths.len() == widths));
        let same = |f: &&SystemFont| f.widths.iter().all(|w| w.is_some() && *w == f.widths[0]);
        let even = fonts.iter().filter(same).count();
        assert!(even > 0 && even < fonts.len(), "{even} of {}", fonts.len());
    }
}
