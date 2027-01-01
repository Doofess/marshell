//! `~/.stackade/settings.json`: how the app looks. A missing, broken or newer-version file
//! means the defaults, and a broken file is left alone until the next save moves it aside.

use crate::store::{self, Versioned};
use serde::{Deserialize, Serialize};
use stackade_protocol::api::{
    Appearance, BrowserSettings, ChangesSettings, CookieRule, FilesSettings, NotifySettings, QuietHours, Settings,
    TreePosition,
};
use std::collections::HashSet;
use std::path::Path;

#[derive(Serialize, Deserialize, Default)]
struct FileDoc {
    #[serde(default)]
    appearance: Appearance,
    #[serde(default)]
    pause_warned: bool,
    #[serde(default)]
    onboarded: bool,
    #[serde(default)]
    close_to_tray: Option<bool>,
    #[serde(default)]
    status_off: Vec<String>,
    /// Absent in a file written before notifications had settings. A hand-edited block that does not read
    /// falls back on its own, so it cannot take the rest of the file with it.
    #[serde(default, deserialize_with = "lenient_notifications")]
    notifications: Option<NotifySettings>,
    /// None (a file from before the switch) means on.
    #[serde(default)]
    history_import: Option<bool>,
    /// None is no size limit. A value off the list of choices reads as none.
    #[serde(default)]
    history_limit_gb: Option<u32>,
    /// None keeps images forever. A value off the list of choices reads as none.
    #[serde(default)]
    history_limit_days: Option<u32>,
    /// None is no backup. The folder is checked when it is saved and again at every copy.
    #[serde(default)]
    history_backup_dir: Option<String>,
    /// None is StackADE's own folder. A value that is not text, is blank, relative or a share reads as none.
    #[serde(default, deserialize_with = "lenient_default_folder")]
    default_folder: Option<String>,
    /// True once the one-time default-folder question was answered. Absent is not yet.
    #[serde(default)]
    default_folder_asked: bool,
    /// Each value that does not read falls back on its own default.
    #[serde(default, deserialize_with = "lenient_browser")]
    browser: BrowserSettings,
    /// Each value that does not read falls back on its own default.
    #[serde(default, deserialize_with = "lenient_files")]
    files: FilesSettings,
    /// True in a file saved since word wrap started on. Without it a stored `files.word_wrap: false` is the
    /// old default and reads as on.
    #[serde(default)]
    wrap_default_on: bool,
    /// Each value that does not read falls back on its own default.
    #[serde(default, deserialize_with = "lenient_changes")]
    changes: ChangesSettings,
    /// Absent is off. A value that is not a boolean reads as absent.
    #[serde(
        default,
        deserialize_with = "lenient_right_click_pastes",
        skip_serializing_if = "Option::is_none"
    )]
    right_click_pastes: Option<bool>,
    /// Read only, to migrate an older file; never written.
    #[serde(default, skip_serializing)]
    sound_off: bool,
}

/// The browser block, one field at a time: a value of the wrong type reads as its default, and only the field's
/// name is logged.
fn lenient_browser<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BrowserSettings, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let mut out = BrowserSettings::default();
    let Some(fields) = value.as_object() else {
        if !value.is_null() {
            tracing::warn!("settings file has an invalid browser block, using the defaults");
        }
        return Ok(out);
    };
    for (name, slot) in [
        ("terminal_links", &mut out.terminal_links),
        ("open_agent_html", &mut out.open_agent_html),
    ] {
        match fields.get(name) {
            None => {}
            Some(serde_json::Value::Bool(b)) => *slot = *b,
            Some(_) => tracing::warn!("settings file has an invalid browser.{name}, using the default"),
        }
    }
    if let Some(v) = fields.get("cookies") {
        match serde_json::from_value::<CookieRule>(v.clone()) {
            Ok(rule) => out.cookies = rule,
            Err(_) => tracing::warn!("settings file has an invalid browser.cookies, using the default"),
        }
    }
    Ok(out)
}

/// The files block, one field at a time like the browser block: a value of the wrong type, a `tab_size` other than
/// 2, 4 or 8, or an unknown position reads as its default. Only the field's name is logged.
fn lenient_files<'de, D: serde::Deserializer<'de>>(d: D) -> Result<FilesSettings, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let mut out = FilesSettings::default();
    let Some(fields) = value.as_object() else {
        if !value.is_null() {
            tracing::warn!("settings file has an invalid files block, using the defaults");
        }
        return Ok(out);
    };
    for (name, slot) in [
        ("preview_tabs", &mut out.preview_tabs),
        ("auto_save", &mut out.auto_save),
        ("tab_indents", &mut out.tab_indents),
        ("word_wrap", &mut out.word_wrap),
        ("indent_guides", &mut out.indent_guides),
        ("whitespace", &mut out.whitespace),
        ("scroll_past_end", &mut out.scroll_past_end),
    ] {
        match fields.get(name) {
            None => {}
            Some(serde_json::Value::Bool(b)) => *slot = *b,
            Some(_) => tracing::warn!("settings file has an invalid files.{name}, using the default"),
        }
    }
    if let Some(v) = fields.get("tab_size") {
        match v.as_u64() {
            Some(n @ (2 | 4 | 8)) => out.tab_size = n as u8,
            _ => tracing::warn!("settings file has an invalid files.tab_size, using the default"),
        }
    }
    if let Some(v) = fields.get("tree_position") {
        match serde_json::from_value::<TreePosition>(v.clone()) {
            Ok(p) => out.tree_position = p,
            Err(_) => tracing::warn!("settings file has an invalid files.tree_position, using the default"),
        }
    }
    Ok(out)
}

/// The changes block, one field at a time like the browser block: a value of the wrong type reads as its default, and
/// only the field's name is logged.
fn lenient_changes<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ChangesSettings, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let mut out = ChangesSettings::default();
    let Some(fields) = value.as_object() else {
        if !value.is_null() {
            tracing::warn!("settings file has an invalid changes block, using the defaults");
        }
        return Ok(out);
    };
    for (name, slot) in [
        ("hide_whitespace", &mut out.hide_whitespace),
        ("wrap", &mut out.wrap),
        ("pull_requests", &mut out.pull_requests),
        ("resolved_comments", &mut out.resolved_comments),
    ] {
        match fields.get(name) {
            None => {}
            Some(serde_json::Value::Bool(b)) => *slot = *b,
            Some(_) => tracing::warn!("settings file has an invalid changes.{name}, using the default"),
        }
    }
    Ok(out)
}

/// A text value, or none when the value is anything else (a number, an object, `null`). Only the field's name is logged.
fn lenient_default_folder<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => Ok(Some(s)),
        serde_json::Value::Null => Ok(None),
        _ => {
            tracing::warn!("settings file has an invalid default_folder, using StackADE's own folder");
            Ok(None)
        }
    }
}

/// A boolean, or none when the value is anything else. Only the field's name is logged.
fn lenient_right_click_pastes<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Bool(on) => Ok(Some(on)),
        serde_json::Value::Null => Ok(None),
        _ => {
            tracing::warn!("settings file has an invalid right_click_pastes, leaving it off");
            Ok(None)
        }
    }
}

/// The notifications block, or the defaults when it is not one (a wrong type or `null` where a value goes).
fn lenient_notifications<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<NotifySettings>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_value(value).unwrap_or_else(|err| {
        tracing::warn!("settings file has an invalid notifications block, using the defaults: {err}");
        NotifySettings::default()
    })))
}

impl Versioned for FileDoc {
    const VERSION: u32 = 1;
}

/// Terminal themes that are always there; any other value must be an imported theme's id.
const BUILT_IN_TERMINAL_THEMES: [&str; 3] = ["follow-app", "dark", "light"];

/// The size limits on images, in GB. Anything else is refused.
pub const LIMIT_GB_CHOICES: [u32; 6] = [1, 2, 5, 10, 20, 50];

/// The age limits on images, in days. Anything else is refused.
pub const LIMIT_DAY_CHOICES: [u32; 4] = [30, 90, 180, 365];

/// Checks a pair of retention limits against the choices the app offers.
pub fn check_limits(limit_gb: Option<u32>, limit_days: Option<u32>) -> Result<(), String> {
    if limit_gb.is_some_and(|gb| !LIMIT_GB_CHOICES.contains(&gb)) {
        return Err("The size limit must be 1, 2, 5, 10, 20 or 50 GB.".into());
    }
    if limit_days.is_some_and(|days| !LIMIT_DAY_CHOICES.contains(&days)) {
        return Err("The age limit must be 30, 90, 180 or 365 days.".into());
    }
    Ok(())
}

pub const FOLDER_NOT_FULL: &str = "Choose a full folder path.";
pub const FOLDER_NOT_LOCAL: &str = "Choose a folder on this PC.";
/// What a save of a new default folder says when no folder is there. The core never makes a chosen folder.
pub const FOLDER_MISSING: &str = "That folder isn't there.";

/// Whether `dir` may be the default folder, without looking at the disk: a full path, and not a network share.
pub fn check_default_folder(dir: &str) -> Result<(), String> {
    if dir.trim().is_empty() {
        return Err(FOLDER_NOT_FULL.into());
    }
    let is_slash = |c: char| c == '\\' || c == '/';
    let mut chars = dir.chars();
    let starts_with_two_slashes = chars.next().is_some_and(is_slash) && chars.next().is_some_and(is_slash);
    // The verbatim form of a drive path (`\\?\C:\x`) is local; every other `\\` start is a share or a device.
    let verbatim_rest = dir
        .strip_prefix("\\\\?\\")
        .or_else(|| dir.strip_prefix("//?/"))
        .or_else(|| dir.strip_prefix("\\\\?/"))
        .or_else(|| dir.strip_prefix("//?\\"));
    let verbatim_drive = verbatim_rest.is_some_and(|rest| {
        let b = rest.as_bytes();
        b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
    });
    if starts_with_two_slashes && !verbatim_drive {
        return Err(FOLDER_NOT_LOCAL.into());
    }
    let plain = verbatim_rest.unwrap_or(dir);
    if !Path::new(plain).is_absolute() {
        return Err(FOLDER_NOT_FULL.into());
    }
    Ok(())
}

/// A missing, broken or newer-version file means the defaults. The file itself is not touched.
pub fn load(home: &Path) -> Settings {
    let doc = store::read::<FileDoc>(&crate::paths::settings_file(home)).unwrap_or_else(|err| {
        tracing::warn!("ignoring settings file, using defaults: {err:#}");
        None
    });
    let doc = doc.unwrap_or_default();
    let (mut appearance, pause_warned, onboarded) = (doc.appearance, doc.pause_warned, doc.onboarded);
    let status_off = clean_status_off(doc.status_off);
    // A hand-edited value that fails validation would make every later save fail, so it gives way to its default.
    let replaced = repair(&mut appearance);
    if !replaced.is_empty() {
        tracing::warn!(
            "settings file has invalid values, using the defaults for: {}",
            replaced.join(", ")
        );
    }
    let mut notifications = doc.notifications.unwrap_or_else(|| {
        let mut n = NotifySettings::default();
        n.needs_you.sound = !doc.sound_off;
        n
    });
    if parse_hhmm(&notifications.quiet_hours.start).is_none() || parse_hhmm(&notifications.quiet_hours.end).is_none() {
        tracing::warn!("settings file has invalid quiet hours, using the defaults");
        notifications.quiet_hours = QuietHours::default();
    }
    // A hand-edited limit off the list would make every later save fail, so it reads as no limit.
    let (history_limit_gb, history_limit_days) = (
        doc.history_limit_gb.filter(|gb| LIMIT_GB_CHOICES.contains(gb)),
        doc.history_limit_days.filter(|days| LIMIT_DAY_CHOICES.contains(days)),
    );
    // A hand-edited folder that is blank, relative or a share would make every later save fail, so it reads as none.
    let default_folder = doc.default_folder.filter(|dir| {
        let ok = !dir.trim().is_empty() && check_default_folder(dir).is_ok();
        if !ok {
            tracing::warn!("settings file has an invalid default_folder, using StackADE's own folder");
        }
        ok
    });
    let mut files = doc.files;
    if !doc.wrap_default_on {
        files.word_wrap = true;
    }
    Settings {
        appearance,
        pause_warned,
        onboarded,
        close_to_tray: doc.close_to_tray,
        status_off,
        notifications,
        history_import: doc.history_import.unwrap_or(true),
        history_limit_gb,
        history_limit_days,
        history_backup_dir: doc.history_backup_dir.filter(|dir| !dir.trim().is_empty()),
        default_folder,
        default_folder_asked: doc.default_folder_asked,
        browser: doc.browser,
        files,
        changes: doc.changes,
        right_click_pastes: doc.right_click_pastes,
    }
}

/// "HH:MM" on a 24-hour clock as minutes since midnight. None for anything else.
pub fn parse_hhmm(s: &str) -> Option<u16> {
    let b = s.as_bytes();
    if b.len() != 5 || b[2] != b':' || ![0, 1, 3, 4].iter().all(|&i| b[i].is_ascii_digit()) {
        return None;
    }
    let hours = u16::from(b[0] - b'0') * 10 + u16::from(b[1] - b'0');
    let minutes = u16::from(b[3] - b'0') * 10 + u16::from(b[4] - b'0');
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

/// Agent ids, without empty entries or repeats, in the order they were written.
fn clean_status_off(ids: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.into_iter()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty() && seen.insert(id.clone()))
        .collect()
}

/// Writes the settings. A file that is not valid JSON is first copied to `settings.json.broken`,
/// because `store::write` only keeps a `.bak` of a file that parses.
pub fn save(home: &Path, s: &Settings) -> anyhow::Result<()> {
    let path = crate::paths::settings_file(home);
    if let Ok(old) = std::fs::read(&path)
        && serde_json::from_slice::<serde_json::Value>(&old).is_err()
    {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".broken");
        std::fs::copy(&path, path.with_file_name(name))?;
    }
    store::write(
        &path,
        &FileDoc {
            appearance: s.appearance.clone(),
            pause_warned: s.pause_warned,
            onboarded: s.onboarded,
            close_to_tray: s.close_to_tray,
            status_off: clean_status_off(s.status_off.clone()),
            notifications: Some(s.notifications.clone()),
            history_import: Some(s.history_import),
            history_limit_gb: s.history_limit_gb,
            history_limit_days: s.history_limit_days,
            history_backup_dir: s.history_backup_dir.clone(),
            default_folder: s.default_folder.clone(),
            default_folder_asked: s.default_folder_asked,
            browser: s.browser.clone(),
            files: s.files.clone(),
            wrap_default_on: true,
            changes: s.changes.clone(),
            right_click_pastes: s.right_click_pastes,
            sound_off: false,
        },
    )
}

/// `#rrggbb`, lower case.
fn is_hex_colour(text: &str) -> bool {
    text.len() == 7
        && text.starts_with('#')
        && text[1..]
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

fn check_font_size(a: &Appearance) -> Result<(), String> {
    if !(8..=32).contains(&a.terminal_font.size) {
        return Err("The terminal font size must be between 8 and 32.".into());
    }
    Ok(())
}

fn check_imported_themes(a: &Appearance) -> Result<(), String> {
    let mut ids = HashSet::new();
    for theme in &a.imported_themes {
        if !ids.insert(theme.id.as_str()) {
            return Err(format!("Two imported themes share the id \"{}\".", theme.id));
        }
        let c = &theme.colors;
        if c.ansi.len() != 16 {
            return Err(format!(
                "Theme \"{}\" needs 16 ANSI colours, but has {}.",
                theme.name,
                c.ansi.len()
            ));
        }
        let named = [
            ("foreground", &c.foreground),
            ("background", &c.background),
            ("cursor", &c.cursor),
            ("selection", &c.selection),
        ];
        let ansi = c.ansi.iter().map(|v| ("ansi", v));
        for (which, colour) in named.into_iter().chain(ansi) {
            if !is_hex_colour(colour) {
                return Err(format!(
                    "Theme \"{}\" has a {which} colour \"{colour}\" that is not #rrggbb.",
                    theme.name
                ));
            }
        }
    }
    Ok(())
}

/// Assumes the imported themes are valid, so their ids are unique.
fn check_terminal_theme(a: &Appearance) -> Result<(), String> {
    let terminal_theme = a.terminal_theme.as_str();
    let imported = a.imported_themes.iter().any(|t| t.id == terminal_theme);
    if !BUILT_IN_TERMINAL_THEMES.contains(&terminal_theme) && !imported {
        return Err(format!(
            "The terminal theme \"{terminal_theme}\" is not built in or imported."
        ));
    }
    Ok(())
}

pub fn validate(s: &Settings) -> Result<(), String> {
    let a = &s.appearance;
    check_font_size(a)?;
    check_imported_themes(a)?;
    check_terminal_theme(a)?;
    check_limits(s.history_limit_gb, s.history_limit_days)?;
    if let Some(dir) = &s.default_folder {
        check_default_folder(dir)?;
    }
    if !matches!(s.files.tab_size, 2 | 4 | 8) {
        return Err("files.tab_size must be 2, 4 or 8".into());
    }
    Ok(())
}

/// Puts the default in place of every field that fails its check, and returns the names of those
/// fields. The themes are checked before the terminal theme, which may point at one of them.
fn repair(a: &mut Appearance) -> Vec<&'static str> {
    let defaults = Appearance::default();
    let mut replaced = Vec::new();
    if check_font_size(a).is_err() {
        a.terminal_font.size = defaults.terminal_font.size;
        replaced.push("terminal font size");
    }
    if check_imported_themes(a).is_err() {
        a.imported_themes = defaults.imported_themes;
        replaced.push("imported themes");
    }
    if check_terminal_theme(a).is_err() {
        a.terminal_theme = defaults.terminal_theme;
        replaced.push("terminal theme");
    }
    replaced
}

#[cfg(test)]
mod tests {
    use super::*;
    use stackade_protocol::api::{BrowserSettings, CookieRule, ImportedTheme, NotifyChannel, TerminalColors};
    #[test]
    fn files_settings_default_to_the_reference_choices() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            load(home.path()).files,
            FilesSettings {
                preview_tabs: true,
                auto_save: false,
                tab_indents: true,
                word_wrap: true,
                indent_guides: true,
                whitespace: false,
                scroll_past_end: false,
                tab_size: 4,
                tree_position: TreePosition::Automatic,
            }
        );
    }

    const OLD_WRAP_FILE: &str = r#"{"version": 1, "sound_off": true, "files": {"word_wrap": false, "tab_size": 2}}"#;

    #[test]
    fn a_settings_file_from_before_wrap_started_on_reads_wrap_on() {
        let home = tempfile::tempdir().unwrap();
        write_settings(home.path(), OLD_WRAP_FILE);
        let file = crate::paths::settings_file(home.path());
        let before = std::fs::read(&file).unwrap();
        for _ in 0..2 {
            let s = load(home.path());
            assert!(s.files.word_wrap);
            assert_eq!(s.files.tab_size, 2);
            assert!(!s.notifications.needs_you.sound);
        }
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }

    #[test]
    fn wrap_turned_off_after_the_switch_stays_off() {
        let home = tempfile::tempdir().unwrap();
        write_settings(home.path(), OLD_WRAP_FILE);
        let mut s = load(home.path());
        s.files.word_wrap = false;
        save(home.path(), &s).unwrap();
        assert!(!load(home.path()).files.word_wrap);
        let text = std::fs::read_to_string(crate::paths::settings_file(home.path())).unwrap();
        assert!(text.contains("\"wrap_default_on\": true"), "{text}");
    }

    #[test]
    fn a_file_with_no_files_block_or_a_broken_one_reads_wrap_on() {
        for body in [r#"{"version": 1}"#, r#"{"version": 1, "files": 3}"#] {
            let home = tempfile::tempdir().unwrap();
            write_settings(home.path(), body);
            assert!(load(home.path()).files.word_wrap, "{body}");
        }
    }

    #[test]
    fn files_settings_round_trip() {
        let home = tempfile::tempdir().unwrap();
        let s = Settings {
            files: FilesSettings {
                preview_tabs: false,
                auto_save: true,
                tab_indents: false,
                word_wrap: false,
                indent_guides: false,
                whitespace: true,
                scroll_past_end: true,
                tab_size: 8,
                tree_position: TreePosition::Right,
            },
            ..Settings::default()
        };
        save(home.path(), &s).unwrap();
        assert_eq!(load(home.path()).files, s.files);
    }

    #[test]
    fn one_unreadable_files_value_reads_as_its_default_and_the_rest_is_kept() {
        let home = tempfile::tempdir().unwrap();
        write_settings(
            home.path(),
            r#"{"files": {"auto_save": true, "tab_size": 3, "tree_position": "top", "word_wrap": "yes"}}"#,
        );
        assert_eq!(
            load(home.path()).files,
            FilesSettings {
                auto_save: true,
                ..FilesSettings::default()
            }
        );
    }

    #[test]
    fn validate_refuses_a_tab_size_other_than_2_4_or_8() {
        let mut s = Settings::default();
        s.files.tab_size = 3;
        assert_eq!(validate(&s), Err("files.tab_size must be 2, 4 or 8".to_string()));
        s.files.tab_size = 2;
        assert!(validate(&s).is_ok());
    }

    #[test]
    fn changes_settings_default_off_and_lenient() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(load(home.path()).changes, ChangesSettings::default());
        write_settings(home.path(), r#"{"changes": {"wrap": "yes"}}"#);
        let changes = load(home.path()).changes;
        assert!(!changes.wrap);
        assert!(!changes.hide_whitespace);
        assert!(changes.pull_requests);
        write_settings(
            home.path(),
            r#"{"changes": {"wrap": true, "hide_whitespace": 3, "pull_requests": "no"}}"#,
        );
        assert_eq!(
            load(home.path()).changes,
            ChangesSettings {
                hide_whitespace: false,
                wrap: true,
                pull_requests: true,
                resolved_comments: false,
            }
        );
        let s = Settings {
            changes: ChangesSettings {
                hide_whitespace: true,
                wrap: true,
                pull_requests: false,
                resolved_comments: true,
            },
            ..Settings::default()
        };
        save(home.path(), &s).unwrap();
        assert_eq!(load(home.path()).changes, s.changes);
    }

    #[test]
    fn resolved_comments_is_off_unless_a_boolean_turns_it_on() {
        let home = tempfile::tempdir().unwrap();
        write_settings(home.path(), r#"{"changes": {"wrap": true}}"#);
        assert!(!load(home.path()).changes.resolved_comments);
        write_settings(home.path(), r#"{"changes": {"resolved_comments": true}}"#);
        assert!(load(home.path()).changes.resolved_comments);
        write_settings(
            home.path(),
            r#"{"changes": {"resolved_comments": "yes", "wrap": true}}"#,
        );
        let changes = load(home.path()).changes;
        assert!(!changes.resolved_comments && changes.wrap);
    }

    #[test]
    fn a_settings_file_without_pull_requests_reads_it_as_on() {
        let home = tempfile::tempdir().unwrap();
        write_settings(home.path(), r#"{"changes": {"wrap": true, "hide_whitespace": true}}"#);
        let changes = load(home.path()).changes;
        assert!(changes.pull_requests);
        assert!(changes.wrap && changes.hide_whitespace);
    }

    fn write_settings(home: &Path, json: &str) {
        std::fs::write(crate::paths::settings_file(home), json).unwrap();
    }

    #[test]
    fn browser_settings_default_to_links_here_auto_open_and_cookies_kept() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            load(home.path()).browser,
            BrowserSettings {
                terminal_links: true,
                open_agent_html: true,
                cookies: CookieRule::Always
            }
        );
    }

    #[test]
    fn browser_settings_round_trip() {
        let home = tempfile::tempdir().unwrap();
        let s = Settings {
            browser: BrowserSettings {
                terminal_links: false,
                open_agent_html: false,
                cookies: CookieRule::UntilQuit,
            },
            ..Settings::default()
        };
        save(home.path(), &s).unwrap();
        assert_eq!(load(home.path()).browser, s.browser);
    }

    #[test]
    fn one_unreadable_browser_value_reads_as_its_default_and_the_rest_is_kept() {
        let home = tempfile::tempdir().unwrap();
        write_settings(
            home.path(),
            r#"{"browser": {"terminal_links": false, "open_agent_html": "yes", "cookies": "nevr"}}"#,
        );
        assert_eq!(
            load(home.path()).browser,
            BrowserSettings {
                terminal_links: false,
                open_agent_html: true,
                cookies: CookieRule::Always
            }
        );
    }

    fn colors() -> TerminalColors {
        TerminalColors {
            foreground: "#cccccc".into(),
            background: "#1e1e1e".into(),
            cursor: "#ffffff".into(),
            selection: "#264f78".into(),
            ansi: (0..16)
                .map(|i| format!("#{:02x}{:02x}{:02x}", i * 16, i * 8, i * 4))
                .collect(),
        }
    }

    fn theme(id: &str) -> ImportedTheme {
        ImportedTheme {
            id: id.into(),
            name: "Campbell".into(),
            source: "windows-terminal".into(),
            colors: colors(),
        }
    }

    #[test]
    fn missing_file_gives_defaults() {
        let home = tempfile::tempdir().unwrap();
        let s = load(home.path());
        assert_eq!(s, Settings::default());
        assert_eq!(s.appearance.terminal_font.size, 13);
    }

    #[test]
    fn a_settings_file_without_close_to_tray_reads_none() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        for json in [r#"{"version":1}"#, r#"{"version":1,"close_to_tray":null}"#] {
            std::fs::write(&file, json).unwrap();
            assert_eq!(load(home.path()).close_to_tray, None);
        }
    }

    #[test]
    fn history_import_defaults_to_on() {
        let home = tempfile::tempdir().unwrap();
        assert!(Settings::default().history_import);
        assert!(load(home.path()).history_import);
        let file = crate::paths::settings_file(home.path());
        std::fs::write(&file, r#"{"version":1}"#).unwrap();
        assert!(load(home.path()).history_import);
        for on in [false, true] {
            let s = Settings {
                history_import: on,
                ..Settings::default()
            };
            save(home.path(), &s).unwrap();
            assert_eq!(load(home.path()).history_import, on);
        }
    }

    #[test]
    fn retention_limits_accept_only_the_listed_values_and_round_trip() {
        for (gb, days) in [
            (Some(3), None),
            (None, Some(7)),
            (Some(3), Some(7)),
            (Some(0), None),
            (None, Some(0)),
        ] {
            let s = Settings {
                history_limit_gb: gb,
                history_limit_days: days,
                ..Settings::default()
            };
            assert!(validate(&s).is_err(), "{gb:?} {days:?}");
        }
        let home = tempfile::tempdir().unwrap();
        let s = Settings {
            history_limit_gb: Some(5),
            history_limit_days: Some(90),
            ..Settings::default()
        };
        assert!(validate(&s).is_ok());
        save(home.path(), &s).unwrap();
        let back = load(home.path());
        assert_eq!((back.history_limit_gb, back.history_limit_days), (Some(5), Some(90)));
        // An old file has no limits; a hand-edited value off the list reads as none.
        let file = crate::paths::settings_file(home.path());
        std::fs::write(&file, r#"{"version":1}"#).unwrap();
        assert_eq!(load(home.path()).history_limit_gb, None);
        std::fs::write(&file, r#"{"version":1,"history_limit_gb":3,"history_limit_days":90}"#).unwrap();
        let back = load(home.path());
        assert_eq!((back.history_limit_gb, back.history_limit_days), (None, Some(90)));
    }

    #[test]
    fn the_backup_folder_round_trips_and_a_blank_one_reads_as_none() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(load(home.path()).history_backup_dir, None);
        let s = Settings {
            history_backup_dir: Some("D:/Backups".into()),
            ..Settings::default()
        };
        assert!(validate(&s).is_ok());
        save(home.path(), &s).unwrap();
        assert_eq!(load(home.path()).history_backup_dir.as_deref(), Some("D:/Backups"));
        let file = crate::paths::settings_file(home.path());
        std::fs::write(&file, r#"{"version":1,"history_backup_dir":"  "}"#).unwrap();
        assert_eq!(load(home.path()).history_backup_dir, None);
    }

    #[test]
    fn default_folder_round_trips() {
        let home = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_string_lossy().into_owned();
        let s = Settings {
            default_folder: Some(path.clone()),
            ..Settings::default()
        };
        save(home.path(), &s).unwrap();
        assert_eq!(load(home.path()).default_folder.as_deref(), Some(path.as_str()));
        save(home.path(), &Settings::default()).unwrap();
        assert_eq!(load(home.path()).default_folder, None);
    }

    #[test]
    fn the_default_folder_question_is_remembered_and_starts_unanswered() {
        let home = tempfile::tempdir().unwrap();
        assert!(!load(home.path()).default_folder_asked);
        let s = Settings {
            default_folder_asked: true,
            ..Settings::default()
        };
        save(home.path(), &s).unwrap();
        assert!(load(home.path()).default_folder_asked);
        std::fs::write(
            crate::paths::settings_file(home.path()),
            r#"{"version":1,"onboarded":true}"#,
        )
        .unwrap();
        assert!(!load(home.path()).default_folder_asked);
    }

    #[test]
    fn a_default_folder_that_does_not_read_is_dropped_alone() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        for bad in ["7", r#""  ""#, r#""relative/path""#, r#""\\\\server\\share\\x""#] {
            std::fs::write(
                &file,
                format!(r#"{{"version":1,"default_folder":{bad},"onboarded":true}}"#),
            )
            .unwrap();
            let back = load(home.path());
            assert_eq!(back.default_folder, None, "{bad}");
            assert!(back.onboarded, "{bad}");
        }
    }

    #[test]
    fn check_default_folder_wants_a_full_local_path() {
        for text in ["", "  ", "work", "..\\x"] {
            assert_eq!(check_default_folder(text), Err(FOLDER_NOT_FULL.to_string()), "{text:?}");
        }
        for text in [
            "\\\\server\\share",
            "//server/share",
            "\\\\?\\UNC\\server\\share",
            "\\\\wsl.localhost\\Ubuntu\\home\\u",
        ] {
            assert_eq!(
                check_default_folder(text),
                Err(FOLDER_NOT_LOCAL.to_string()),
                "{text:?}"
            );
        }
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(check_default_folder(&dir.path().to_string_lossy()), Ok(()));
        #[cfg(windows)]
        assert_eq!(check_default_folder("\\\\?\\C:\\Users\\x"), Ok(()));
    }

    #[test]
    fn validate_refuses_a_default_folder_that_is_not_full() {
        let bad = Settings {
            default_folder: Some("work".into()),
            ..Settings::default()
        };
        assert_eq!(validate(&bad), Err(FOLDER_NOT_FULL.to_string()));
        assert!(validate(&Settings::default()).is_ok());
    }

    #[test]
    fn close_to_tray_round_trips_through_save_and_load() {
        let home = tempfile::tempdir().unwrap();
        for close_to_tray in [Some(true), Some(false), None] {
            let s = Settings {
                close_to_tray,
                ..Settings::default()
            };
            save(home.path(), &s).unwrap();
            assert_eq!(load(home.path()).close_to_tray, close_to_tray);
        }
    }

    /// #607: a file from a development build that held the switch "Allow StackADE to Input" (`allow_input`), whatever its
    /// value, loads as it does without it. The next save writes every other setting back and leaves the switch out.
    #[test]
    fn a_file_with_the_old_input_switch_loses_nothing_but_the_switch() {
        let home = tempfile::tempdir().unwrap();
        let mut s = Settings {
            onboarded: true,
            pause_warned: true,
            close_to_tray: Some(true),
            status_off: vec!["codex".into()],
            history_import: false,
            default_folder_asked: true,
            ..Settings::default()
        };
        s.appearance.theme = stackade_protocol::api::AppTheme::Dark;
        s.browser.open_agent_html = !s.browser.open_agent_html;
        s.files.word_wrap = !s.files.word_wrap;
        save(home.path(), &s).unwrap();
        let file = crate::paths::settings_file(home.path());
        let plain: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        for switch in [serde_json::json!(true), serde_json::json!("yes")] {
            let mut old = plain.clone();
            old["allow_input"] = switch.clone();
            write_settings(home.path(), &old.to_string());
            assert_eq!(load(home.path()), s, "{switch}");
            save(home.path(), &load(home.path())).unwrap();
            let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(saved, plain, "{switch}");
        }
    }

    /// #720: whether a right-click pastes is off until the file turns it on. A file written before the setting says
    /// nothing about it, and neither does a save that doesn't set it.
    #[test]
    fn right_click_pastes_is_off_unless_the_file_turns_it_on() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        assert_eq!(load(home.path()).right_click_pastes, None);
        write_settings(home.path(), r#"{"version":1,"onboarded":true}"#);
        let old = load(home.path());
        assert_eq!(old.right_click_pastes, None);
        save(home.path(), &old).unwrap();
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(!saved.contains("right_click_pastes"), "{saved}");
        let wire = serde_json::to_value(&old).unwrap();
        assert!(wire.get("right_click_pastes").is_none(), "{wire}");
        for on in [Some(true), Some(false)] {
            let s = Settings {
                right_click_pastes: on,
                ..Settings::default()
            };
            save(home.path(), &s).unwrap();
            assert_eq!(load(home.path()).right_click_pastes, on);
        }
    }

    #[test]
    fn a_right_click_pastes_that_is_not_a_boolean_is_dropped_alone() {
        let home = tempfile::tempdir().unwrap();
        for bad in [r#""yes""#, "1", "{}"] {
            write_settings(
                home.path(),
                &format!(r#"{{"version":1,"right_click_pastes":{bad},"onboarded":true}}"#),
            );
            let back = load(home.path());
            assert_eq!(back.right_click_pastes, None, "{bad}");
            assert!(back.onboarded, "{bad}");
        }
    }

    #[test]
    fn save_then_load_round_trips() {
        let home = tempfile::tempdir().unwrap();
        let mut s = Settings::default();
        s.appearance.theme = stackade_protocol::api::AppTheme::Dark;
        s.appearance.imported_themes.push(theme("campbell"));
        save(home.path(), &s).unwrap();
        assert_eq!(load(home.path()), s);
    }

    #[test]
    fn load_broken_file_gives_defaults() {
        let home = tempfile::tempdir().unwrap();
        let path = crate::paths::settings_file(home.path());
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(load(home.path()), Settings::default());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");
    }

    #[test]
    fn save_keeps_a_broken_file_aside() {
        let home = tempfile::tempdir().unwrap();
        let path = crate::paths::settings_file(home.path());
        std::fs::write(&path, "{not json").unwrap();
        save(home.path(), &Settings::default()).unwrap();
        let aside = home.path().join("settings.json.broken");
        assert_eq!(std::fs::read_to_string(aside).unwrap(), "{not json");
        assert_eq!(load(home.path()), Settings::default());
    }

    #[test]
    fn missing_fields_take_defaults() {
        let home = tempfile::tempdir().unwrap();
        let path = crate::paths::settings_file(home.path());
        std::fs::write(&path, r#"{"version":1,"appearance":{"theme":"dark"}}"#).unwrap();
        let s = load(home.path());
        assert_eq!(s.appearance.theme, stackade_protocol::api::AppTheme::Dark);
        assert_eq!(s.appearance.terminal_theme, "follow-app");
    }

    #[test]
    fn an_old_accent_is_read_past_and_left_out_of_the_next_save() {
        let home = tempfile::tempdir().unwrap();
        let path = crate::paths::settings_file(home.path());
        let old = r#"{"version":1,"appearance":{"theme":"dark","accent":"teal"}}"#;
        std::fs::write(&path, old).unwrap();
        let s = load(home.path());
        assert_eq!(s.appearance.theme, stackade_protocol::api::AppTheme::Dark);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            old,
            "load must not rewrite the file"
        );
        save(home.path(), &s).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["appearance"]["theme"], "dark");
        assert!(saved["appearance"].get("accent").is_none(), "{saved}");
    }

    #[test]
    fn repair_does_not_name_an_old_accent() {
        let mut a: Appearance = serde_json::from_str(r#"{"accent":"pink","terminal_font":{"size":40}}"#).unwrap();
        assert_eq!(repair(&mut a), vec!["terminal font size"]);
        assert_eq!(a.terminal_font.size, 13);
    }

    #[test]
    fn load_replaces_invalid_values_with_defaults_and_keeps_the_rest() {
        let home = tempfile::tempdir().unwrap();
        let path = crate::paths::settings_file(home.path());
        std::fs::write(
            &path,
            r#"{"version":1,"appearance":{"theme":"dark","terminal_font":{"family":"Fira Code","size":40}}}"#,
        )
        .unwrap();
        let a = load(home.path()).appearance;
        assert_eq!(a.terminal_font.size, 13);
        assert_eq!(a.theme, stackade_protocol::api::AppTheme::Dark);
        assert_eq!(a.terminal_font.family.as_deref(), Some("Fira Code"));
        // What load returns can be saved again: it no longer fails validation.
        assert!(
            validate(&Settings {
                appearance: a,
                ..Settings::default()
            })
            .is_ok()
        );
    }

    /// A file from before #710 still holds `contrast_protection`. Set either way it is read past, every other setting
    /// is as it was, and the next save leaves it out.
    #[test]
    fn an_old_contrast_protection_switch_is_read_past_and_every_other_setting_stays() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        let mut s = Settings {
            onboarded: true,
            pause_warned: true,
            close_to_tray: Some(true),
            status_off: vec!["codex".into()],
            history_import: false,
            default_folder_asked: true,
            ..Settings::default()
        };
        s.appearance.theme = stackade_protocol::api::AppTheme::Dark;
        s.appearance.contrast = stackade_protocol::api::ContrastMode::On;
        s.appearance.terminal_font.size = 17;
        s.appearance.imported_themes.push(theme("campbell"));
        s.appearance.terminal_theme = "campbell".into();
        s.browser.open_agent_html = !s.browser.open_agent_html;
        s.files.word_wrap = !s.files.word_wrap;
        save(home.path(), &s).unwrap();
        let plain: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        for switch in [true, false] {
            let mut old = plain.clone();
            old["appearance"]["contrast_protection"] = serde_json::json!(switch);
            write_settings(home.path(), &old.to_string());
            assert_eq!(load(home.path()), s, "{switch}");
            save(home.path(), &load(home.path())).unwrap();
            let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert!(
                saved["appearance"].get("contrast_protection").is_none(),
                "{switch}: {saved}"
            );
            assert_eq!(saved, plain, "{switch}");
        }
    }

    #[test]
    fn pause_warned_round_trips_and_an_old_file_loads_false() {
        let home = tempfile::tempdir().unwrap();
        let s = Settings {
            pause_warned: true,
            ..Settings::default()
        };
        save(home.path(), &s).unwrap();
        assert!(load(home.path()).pause_warned);

        let file = crate::paths::settings_file(home.path());
        std::fs::write(&file, r#"{"version":1,"appearance":{}}"#).unwrap();
        assert!(!load(home.path()).pause_warned);
    }

    #[test]
    fn onboarded_round_trips_and_defaults_false() {
        let home = tempfile::tempdir().unwrap();
        let s = Settings {
            onboarded: true,
            ..Settings::default()
        };
        save(home.path(), &s).unwrap();
        assert!(load(home.path()).onboarded);

        let file = crate::paths::settings_file(home.path());
        std::fs::write(&file, r#"{"version":1,"appearance":{}}"#).unwrap();
        assert!(!load(home.path()).onboarded);
    }

    #[test]
    fn status_off_round_trips_without_repeats_and_defaults_empty() {
        let home = tempfile::tempdir().unwrap();
        let s = Settings {
            status_off: vec!["claude".into(), " ".into(), "claude".into(), "codex".into()],
            ..Settings::default()
        };
        save(home.path(), &s).unwrap();
        assert_eq!(load(home.path()).status_off, vec!["claude", "codex"]);

        let file = crate::paths::settings_file(home.path());
        std::fs::write(
            &file,
            r#"{"version":1,"appearance":{},"status_off":["claude","","claude"]}"#,
        )
        .unwrap();
        assert_eq!(load(home.path()).status_off, vec!["claude"]);
        std::fs::write(&file, r#"{"version":1,"appearance":{}}"#).unwrap();
        assert!(load(home.path()).status_off.is_empty());
    }

    #[test]
    fn settings_default_notifications() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        std::fs::write(&file, r#"{"version":1,"appearance":{}}"#).unwrap();
        assert_eq!(load(home.path()).notifications, NotifySettings::default());
        let mut s = Settings::default();
        s.notifications.done.banner = false;
        save(home.path(), &s).unwrap();
        assert_eq!(load(home.path()), s);
    }

    /// #472: a file saved while there was a switch for subagent sounds loads as before, and nothing else in it is lost.
    #[test]
    fn a_file_with_the_old_subagent_sound_switch_loses_nothing() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        std::fs::write(
            &file,
            r#"{"version":1,"appearance":{},"onboarded":true,"notifications":{"needs_you":{"banner":false,"sound":true},"done":{"banner":true,"sound":false},"error":{"banner":false,"sound":false},"subagent_sound":true,"quiet_hours":{"enabled":true,"start":"23:00","end":"07:00"},"terminal_alerts":false}}"#,
        )
        .unwrap();
        let s = load(home.path());
        let channel = |banner, sound| NotifyChannel { banner, sound };
        let expected = NotifySettings {
            needs_you: channel(false, true),
            done: channel(true, false),
            error: channel(false, false),
            quiet_hours: QuietHours {
                enabled: true,
                start: "23:00".into(),
                end: "07:00".into(),
            },
            terminal_alerts: false,
        };
        assert_eq!(s.notifications, expected);
        assert!(s.onboarded);
        save(home.path(), &s).unwrap();
        assert_eq!(load(home.path()), s);
    }

    #[test]
    fn notify_settings_without_terminal_alerts_reads_true() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        std::fs::write(
            &file,
            r#"{"version":1,"appearance":{},"notifications":{"done":{"banner":false,"sound":true},"subagent_sound":true}}"#,
        )
        .unwrap();
        let s = load(home.path());
        assert!(s.notifications.terminal_alerts);
        assert!(!s.notifications.done.banner);
    }

    #[test]
    fn legacy_sound_off_maps_to_needs_you_sound() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        std::fs::write(&file, r#"{"version":1,"appearance":{},"sound_off":true}"#).unwrap();
        let s = load(home.path());
        let mut expected = NotifySettings::default();
        expected.needs_you.sound = false;
        assert_eq!(s.notifications, expected);
        save(home.path(), &s).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"notifications\""), "{text}");
        assert!(!text.contains("sound_off"), "{text}");
        assert_eq!(load(home.path()), s);
    }

    #[test]
    fn bad_quiet_hours_fall_back() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        std::fs::write(
            &file,
            r#"{"version":1,"appearance":{},"onboarded":true,"notifications":{"done":{"banner":false,"sound":true},"quiet_hours":{"enabled":true,"start":"25:00","end":"08:00"}}}"#,
        )
        .unwrap();
        let s = load(home.path());
        assert_eq!(s.notifications.quiet_hours, QuietHours::default());
        assert!(!s.notifications.done.banner);
        assert!(s.onboarded);
    }

    #[test]
    fn a_notifications_block_missing_a_field_keeps_the_rest() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        std::fs::write(
            &file,
            r#"{"version":1,"appearance":{},"onboarded":true,"notifications":{"done":{"banner":false},"quiet_hours":{"enabled":true,"start":"23:00"}}}"#,
        )
        .unwrap();
        let s = load(home.path());
        assert!(s.onboarded);
        assert!(!s.notifications.done.banner);
        assert!(s.notifications.done.sound);
        let q = &s.notifications.quiet_hours;
        assert_eq!((q.enabled, q.start.as_str(), q.end.as_str()), (true, "23:00", "08:00"));
    }

    #[test]
    fn a_notifications_block_of_the_wrong_type_falls_back_alone() {
        let home = tempfile::tempdir().unwrap();
        let file = crate::paths::settings_file(home.path());
        std::fs::write(
            &file,
            r#"{"version":1,"appearance":{"theme":"dark"},"onboarded":true,"notifications":{"done":{"banner":false,"sound":true},"quiet_hours":{"enabled":true,"start":2200,"end":null}}}"#,
        )
        .unwrap();
        let s = load(home.path());
        assert!(s.onboarded);
        assert_eq!(s.appearance.theme, stackade_protocol::api::AppTheme::Dark);
        assert_eq!(s.notifications, NotifySettings::default());
    }

    #[test]
    fn parse_hhmm_reads_24_hour_times() {
        assert_eq!(parse_hhmm("00:00"), Some(0));
        assert_eq!(parse_hhmm("08:00"), Some(480));
        assert_eq!(parse_hhmm("23:59"), Some(1439));
        for bad in ["24:00", "8:00", "08:60", "", "08:0", "ab:cd", "08-00", "+8:00"] {
            assert_eq!(parse_hhmm(bad), None, "{bad}");
        }
    }

    #[test]
    fn load_drops_a_terminal_theme_whose_import_is_invalid() {
        let home = tempfile::tempdir().unwrap();
        let mut s = Settings::default();
        let mut bad = theme("campbell");
        bad.colors.cursor = "red".into();
        s.appearance.imported_themes.push(bad);
        s.appearance.terminal_theme = "campbell".into();
        save(home.path(), &s).unwrap();
        let a = load(home.path()).appearance;
        assert!(a.imported_themes.is_empty());
        assert_eq!(a.terminal_theme, "follow-app");
    }

    #[test]
    fn validate_accepts_the_defaults_and_an_imported_terminal_theme() {
        assert!(validate(&Settings::default()).is_ok());
        let mut s = Settings::default();
        s.appearance.imported_themes.push(theme("campbell"));
        s.appearance.terminal_theme = "campbell".into();
        assert!(validate(&s).is_ok());
    }

    /// Applies `change` to the default settings and returns the error `validate` gives.
    fn error_after(change: impl FnOnce(&mut Settings)) -> String {
        let mut s = Settings::default();
        change(&mut s);
        validate(&s).unwrap_err()
    }

    #[test]
    fn validate_rejects_bad_values() {
        assert!(error_after(|s| s.appearance.terminal_font.size = 7).contains("font size"));
        assert!(error_after(|s| s.appearance.terminal_font.size = 33).contains("font size"));
        assert!(error_after(|s| s.appearance.terminal_theme = "nope".into()).contains("terminal theme"));

        let mut short = theme("a");
        short.colors.ansi.pop();
        assert!(error_after(|s| s.appearance.imported_themes.push(short)).contains("16"));

        let mut red = theme("a");
        red.colors.cursor = "red".into();
        assert!(error_after(|s| s.appearance.imported_themes.push(red)).contains("#rrggbb"));

        let twice = error_after(|s| {
            s.appearance.imported_themes.push(theme("a"));
            s.appearance.imported_themes.push(theme("a"));
        });
        assert!(twice.contains("id"));
    }
}
