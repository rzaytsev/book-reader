use std::{
    env, fs,
    io::{BufReader, BufWriter, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

pub const BOOK_FONT: &str = "Georgia";
pub const UI_FONT: &str = ".AppleSystemUIFont";
pub const CODE_FONT: &str = "Menlo";

pub const DEFAULT_SIDEBAR: f32 = 248.;
pub const MIN_SIDEBAR: f32 = 148.;
pub const MAX_SIDEBAR: f32 = 440.;

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Sepia,
    Dark,
}

impl Theme {
    pub const ALL: [Self; 3] = [Self::Light, Self::Sepia, Self::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Sepia => "Sepia",
            Self::Dark => "Dark",
        }
    }

    fn pick(self, light: u32, sepia: u32, dark: u32) -> u32 {
        match self {
            Self::Light => light,
            Self::Sepia => sepia,
            Self::Dark => dark,
        }
    }

    pub fn colors(self) -> Colors {
        self.resolve(None)
    }
}

type Overrides = std::collections::BTreeMap<String, String>;
type Palettes = std::collections::BTreeMap<Theme, Overrides>;

pub fn parse_color(value: &str) -> Option<u32> {
    let value = value.trim();
    let digits = value.strip_prefix('#').unwrap_or(value);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

pub struct ColorRole {
    pub group: &'static str,
    pub key: &'static str,
    pub label: &'static str,
    pub get: fn(&Colors) -> u32,
}

// Declare each editable field once. Component defaults follow their parent
// color until the user sets a separate override for that component.
macro_rules! palette {
    ($theme:ident; $($group:literal { $($field:ident $label:literal = $default:expr;)* })*) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub struct Colors {
            pub(crate) ui_size: u8,
            $($(pub $field: u32,)*)*
        }
        pub const COLOR_ROLES: &[ColorRole] = &[
            $($(ColorRole {group: $group, key: stringify!($field), label: $label, get: |c| c.$field},)*)*
        ];
        impl Theme {
            fn resolve($theme, overrides: Option<&Overrides>) -> Colors {
                $($(let $field = overrides.and_then(|m| m.get(stringify!($field)))
                    .and_then(|value| parse_color(value)).unwrap_or($default);)*)*
                Colors { ui_size: UI_SIZE, $($($field,)*)* }
            }
        }
    };
}

palette! { self;
    "Interface" {
        paper "Background" = self.pick(0xfdfcf8, 0xf5ebd6, 0x191e20);
        ink "Text and icons" = self.pick(0x202b27, 0x3e3022, 0xe9ede9);
        panel "Panels" = self.pick(0xf2f3ee, 0xede0c5, 0x21282a);
        border "Borders" = self.pick(0xe2e5de, 0xd9caad, 0x333e40);
        muted "Secondary text" = self.pick(0x647069, 0x6f5842, 0xa4b0af);
        accent "Accent" = self.pick(0x185a48, 0x64472c, 0x9cd7c0);
        active "Active items" = self.pick(0xdceae1, 0xe7d4b0, 0x2b463f);
        hover "Hover" = self.pick(0xe7ebe4, 0xead8b8, 0x303b3c);
        primary "Primary buttons" = self.pick(0x185a48, 0x64472c, 0x9dd7bf);
        primary_text "Button labels" = self.pick(0xffffff, 0xfff8ec, 0x1b2e20);
        error_background "Error background" = self.pick(0xf6e9e2, 0xefdbca, 0x4c302b);
        error_text "Error text" = self.pick(0x7d372a, 0x80362c, 0xf3c3b9);
        selection "Text selection" = self.pick(0xb5ddc9, 0xe2c37f, 0x396758);
        canvas "PDF and image canvas" = self.pick(0xe6e9e5, 0xe6d7bd, 0x111617);
        disabled "Disabled controls" = 0x91968e;
        backdrop "Dialog dimming" = 0x101c19;
    }
    "Navigation" {
        toolbar "Toolbar" = panel;
        toolbar_text "Toolbar text" = ink;
        tab "Active tab" = paper;
        tab_text "Active tab text" = ink;
        tab_inactive "Other tabs" = muted;
        study_bar "Study bar" = paper;
        study_text "Study tools" = ink;
        sidebar "Contents sidebar" = panel;
        sidebar_text "Contents text" = ink;
        chapter "Current chapter" = active;
        chapter_text "Current title" = accent;
        footer "Footer" = paper;
        footer_text "Page number" = muted;
        track "Progress track" = border;
        progress "Reading progress" = accent;
    }
    "Reading" {
        epub "Reflowable book background" = paper;
        body "Book text" = ink;
        heading "Headings" = body;
        quote "Quotations" = muted;
        caption "Captions" = muted;
        code "Code background" = panel;
        code_text "Code text" = body;
        inline_code "Inline code" = accent;
        table_header "Table headers" = panel;
        highlight "Saved highlights" = 0xe4b02e;
        pdf_selection "PDF selection" = 0x72b59c;
        pdf_link "PDF link hover" = 0x489cbd;
    }
    "Tools" {
        dialog "Dialog background" = paper;
        dialog_text "Dialog text" = ink;
        chat "Chat sidebar" = paper;
        chat_text "Chat text" = ink;
        question "Chat questions" = active;
        question_text "Question text" = chat_text;
    }
}

// Ignore malformed colors individually so a hand edit cannot reset the reader.
fn read_palettes<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Palettes, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let mut palettes = Palettes::new();
    for theme in Theme::ALL {
        if let Some(map) = value[theme.label().to_lowercase()].as_object() {
            for (key, value) in map {
                if let Some(value) = value.as_str().filter(|value| parse_color(value).is_some()) {
                    palettes
                        .entry(theme)
                        .or_default()
                        .insert(key.clone(), value.to_owned());
                }
            }
        }
    }
    Ok(palettes)
}

impl Colors {
    pub fn ui_px(&self, base: f32) -> gpui::Pixels {
        gpui::px(base * f32::from(self.ui_size) / f32::from(UI_SIZE))
    }
}

pub const UI_SIZE: u8 = 13;
pub const BOOK_SIZE: u8 = 19;
pub const CODE_SIZE: u8 = 15;
pub const BOOK_RANGE: std::ops::RangeInclusive<u8> = 12..=32;
pub const UI_RANGE: std::ops::RangeInclusive<u8> = 11..=17;
pub const CODE_RANGE: std::ops::RangeInclusive<u8> = 10..=28;
// Store spacing as a multiplier in JSON and step in tenths in the editor.
pub const SPACING_RANGE: std::ops::RangeInclusive<u8> = 11..=22;
pub const SPACING: u8 = 16;

fn read_size<'de, D: serde::Deserializer<'de>, const DEFAULT: u8>(d: D) -> Result<u8, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_f64()
        .map_or(DEFAULT, |v| v.round() as u8))
}
fn read_spacing<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_f64()
        .map_or(f32::from(SPACING) / 10., |v| v as f32))
}

impl Settings {
    pub fn colors(&self) -> Colors {
        self.palette(self.theme)
    }

    pub fn reset_color(&mut self, key: &str) {
        if let Some(map) = self.theme_colors.get_mut(&self.theme) {
            map.remove(key);
            if map.is_empty() {
                self.theme_colors.remove(&self.theme);
            }
        }
    }

    pub fn palette(&self, theme: Theme) -> Colors {
        Colors {
            ui_size: self.interface_font_size,
            ..theme.resolve(self.theme_colors.get(&theme))
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub shortcuts: crate::shortcuts::Overrides,
    pub models: crate::chatgpt::ModelPreferences,
    pub theme: Theme,
    #[serde(deserialize_with = "read_spacing")]
    pub book_line_spacing: f32,
    #[serde(deserialize_with = "read_size::<_, BOOK_SIZE>")]
    pub book_font_size: u8,
    pub book_font: gpui::SharedString,
    #[serde(deserialize_with = "read_size::<_, UI_SIZE>")]
    pub interface_font_size: u8,
    pub interface_font: gpui::SharedString,
    #[serde(deserialize_with = "read_size::<_, CODE_SIZE>")]
    pub code_font_size: u8,
    pub code_font: gpui::SharedString,
    #[serde(deserialize_with = "read_palettes")]
    pub theme_colors: Palettes,
    pub directories: Vec<PathBuf>,
    pub notes_dir: PathBuf,
    pub sidebar_width: f32,
    pub sidebar_visible: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let directories = env::home_dir()
            .map(|home| vec![home.join("Downloads"), home.join("Documents")])
            .unwrap_or_default();
        Self {
            shortcuts: Default::default(),
            models: Default::default(),
            theme: Theme::Light,
            book_line_spacing: f32::from(SPACING) / 10.,
            book_font_size: BOOK_SIZE,
            book_font: BOOK_FONT.into(),
            interface_font_size: UI_SIZE,
            interface_font: UI_FONT.into(),
            code_font_size: CODE_SIZE,
            code_font: CODE_FONT.into(),
            theme_colors: Palettes::new(),
            directories,
            notes_dir: env::home_dir().unwrap_or_default().join("notes/books"),
            sidebar_width: DEFAULT_SIDEBAR,
            sidebar_visible: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub index: usize,
    pub x: f32,
    pub y: f32,
    pub zoom: u16,
}

impl Default for Position {
    fn default() -> Self {
        Self {
            index: 0,
            x: 0.,
            y: 0.,
            zoom: 100,
        }
    }
}

#[derive(Clone)]
pub struct Storage(PathBuf);

impl Storage {
    pub fn local() -> Self {
        let directory = env::var_os("BOOK_READER_STATE_DIR")
            .map(PathBuf::from)
            .or_else(|| {
                env::home_dir().map(|home| home.join("Library/Application Support/Book Reader"))
            })
            .unwrap_or_else(|| PathBuf::from(".book-reader"));
        Self(directory)
    }

    pub fn settings_path(&self) -> PathBuf {
        self.0.join("settings.json")
    }

    pub fn settings(&self) -> Settings {
        let mut settings: Settings = read_json(&self.settings_path()).unwrap_or_default();
        settings.book_font_size = settings
            .book_font_size
            .clamp(*BOOK_RANGE.start(), *BOOK_RANGE.end());
        settings.interface_font_size = settings
            .interface_font_size
            .clamp(*UI_RANGE.start(), *UI_RANGE.end());
        settings.code_font_size = settings
            .code_font_size
            .clamp(*CODE_RANGE.start(), *CODE_RANGE.end());
        settings.book_line_spacing = settings.book_line_spacing.clamp(
            f32::from(*SPACING_RANGE.start()) / 10.,
            f32::from(*SPACING_RANGE.end()) / 10.,
        );
        crate::shortcuts::sanitize(&mut settings.shortcuts);
        if let Ok(tail) = settings.notes_dir.strip_prefix("~")
            && let Some(home) = env::home_dir()
        {
            settings.notes_dir = home.join(tail);
        }
        settings
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        write_json(&self.settings_path(), settings)
    }

    pub fn position(&self, book: &Path) -> Position {
        read_json(&self.position_path(book)).unwrap_or_default()
    }

    pub fn save_position(&self, book: &Path, position: Position) -> Result<()> {
        write_json(&self.position_path(book), &position)
    }

    fn position_path(&self, book: &Path) -> PathBuf {
        let key = Sha256::digest(book.as_os_str().as_bytes());
        self.0.join("positions").join(format!("{key:x}.json"))
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let file = fs::File::open(path).ok()?;
    serde_json::from_reader(BufReader::new(file)).ok()
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let directory = path.parent().context("Storage path has no parent")?;
    fs::create_dir_all(directory)?;
    let mut temporary = NamedTempFile::new_in(directory)?;
    {
        let mut writer = BufWriter::new(temporary.as_file_mut());
        serde_json::to_writer_pretty(&mut writer, value)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
    }
    temporary.persist(path)?;
    Ok(())
}

pub fn abbreviated(path: &Path) -> String {
    if let Some(home) = env::home_dir()
        && let Ok(relative) = path.strip_prefix(home)
    {
        return format!("~/{}", relative.display());
    }
    path.display().to_string()
}

impl Storage {
    pub fn session(&self) -> crate::session::Session {
        read_json(&self.0.join("session.json")).unwrap_or_default()
    }

    pub fn save_session(&self, session: &crate::session::Session) -> Result<()> {
        write_json(&self.0.join("session.json"), session)
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;
    use crate::session::Session;

    #[test]
    fn session_keeps_distinct_positions_for_two_views_and_history_when_closed() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage(temp.path().into());
        let session = serde_json::json!({
            "tabs": [
                ["example.epub", {"index": 1,"x": 0.0,"y": -40.0,"zoom": 110}],
                ["example.epub", {"index": 3,"x": 0.0,"y": 0.0,"zoom": 100}]
            ],
            "split": [0,1], "active": 1,
            "recent": ["example.epub","manual.pdf"], "window_size": [820.0,640.0]
        });
        let saved: Session = serde_json::from_value(session.clone()).unwrap();
        storage.save_session(&saved).unwrap();
        assert_eq!(serde_json::to_value(storage.session()).unwrap(), session);
        let empty: Session =
            serde_json::from_value(serde_json::json!({"recent":session["recent"]})).unwrap();
        storage.save_session(&empty).unwrap();
        let restored = serde_json::to_value(storage.session()).unwrap();
        assert_eq!(restored["recent"], session["recent"]);
        assert_eq!(restored["tabs"], serde_json::json!([]));
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::*;

    #[test]
    fn legacy_defaults_and_invalid_overrides_keep_other_preferences() {
        let old: Settings =
            serde_json::from_str(r#"{"theme":"sepia","sidebar_width":317}"#).unwrap();
        assert_eq!(old.colors().paper, 0xf5ebd6);
        assert_eq!(old.book_font.as_ref(), BOOK_FONT);
        assert_eq!(old.interface_font.as_ref(), UI_FONT);
        assert_eq!(old.code_font.as_ref(), CODE_FONT);
        let settings: Settings = serde_json::from_value(serde_json::json!({
            "theme":"dark", "sidebar_width":317,
            "theme_colors":{"dark":{"paper":"#Ab1234", "ink":"not hex","panel":7,"accent":"12345678"}}
        })).unwrap();
        assert_eq!(settings.sidebar_width, 317.);
        assert_eq!(settings.colors().paper, 0xab1234);
        assert_eq!(settings.colors().ink, Theme::Dark.colors().ink);
        assert_eq!(settings.colors().panel, Theme::Dark.colors().panel);
        assert_eq!(settings.colors().accent, Theme::Dark.colors().accent);
        assert_eq!(parse_color(" +12345"), None);
        assert_eq!(parse_color(" 0044bb "), Some(0x0044bb));
    }

    #[test]
    fn typography_round_trip_and_bounds() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = Storage(tmp.path().into());
        let defaults = storage.settings();
        assert_eq!(
            (
                defaults.book_font_size,
                defaults.code_font_size,
                defaults.interface_font_size,
                defaults.book_line_spacing
            ),
            (19, 15, 13, 1.6)
        );
        fs::write(storage.settings_path(),r#"{"theme":"dark","book_font_size":999,"code_font_size":-2,"interface_font_size":"bad","book_line_spacing":0}"#).unwrap();
        let mut s = storage.settings();
        assert!(s.theme == Theme::Dark);
        assert_eq!(
            (
                s.book_font_size,
                s.code_font_size,
                s.interface_font_size,
                s.book_line_spacing
            ),
            (32, 10, 13, 1.1)
        );
        s.book_font_size = 23;
        s.code_font_size = 17;
        s.interface_font_size = 14;
        s.book_line_spacing = 1.9;
        storage.save_settings(&s).unwrap();
        let s = storage.settings();
        assert_eq!(
            (
                s.book_font_size,
                s.code_font_size,
                s.colors().ui_px(13.),
                s.book_line_spacing
            ),
            (23, 17, gpui::px(14.), 1.9)
        );
    }

    #[test]
    fn theme_inheritance_resets_and_fonts_survive_reopening() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = Storage(tmp.path().into());
        let mut settings: Settings = serde_json::from_value(serde_json::json!({
            "book_font":"Palatino","interface_font":"Avenir","code_font":"Monaco",
            "theme_colors":{
                "light":{"panel":"#123456","sidebar":"#FFFFFF"},
                "dark":{"sidebar":"#001122"}
            },
            "sidebar_visible":false
        }))
        .unwrap();
        assert_eq!(settings.colors().sidebar, 0xffffff);
        assert_eq!(settings.colors().toolbar, 0x123456);
        settings.reset_color("sidebar");
        assert_eq!(settings.colors().sidebar, 0x123456);
        settings.theme = Theme::Dark;
        storage.save_settings(&settings).unwrap();
        let file: serde_json::Value = read_json(&storage.settings_path()).unwrap();
        assert_eq!(file["theme"], "dark");
        assert_eq!(
            file["theme_colors"]["light"],
            serde_json::json!({"panel":"#123456"})
        );
        assert_eq!(file["theme_colors"]["dark"]["sidebar"], "#001122");
        assert_eq!(file["book_font"], "Palatino");
        let mut restored = storage.settings();
        assert_eq!(restored.colors().sidebar, 0x001122);
        restored.theme = Theme::Light;
        assert_eq!(restored.colors().sidebar, 0x123456);
        assert_eq!(restored.book_font.as_ref(), "Palatino");
        assert_eq!(restored.interface_font.as_ref(), "Avenir");
        assert_eq!(restored.code_font.as_ref(), "Monaco");
        assert!(!restored.sidebar_visible);
        restored.theme_colors.remove(&Theme::Light);
        assert!(restored.colors() == Theme::Light.colors());
        assert_eq!(restored.palette(Theme::Dark).sidebar, 0x001122);
    }

    #[test]
    fn every_color_can_be_overridden_independently() {
        let mut settings = Settings::default();
        for role in COLOR_ROLES {
            settings
                .theme_colors
                .entry(settings.theme)
                .or_default()
                .insert(role.key.into(), "#00ABCD".into());
            assert_eq!((role.get)(&settings.colors()), 0xabcd, "{}", role.key);
            settings.reset_color(role.key);
            assert!(settings.theme_colors.is_empty());
        }
    }
}
