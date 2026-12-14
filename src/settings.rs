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

pub const DEFAULT_SIDEBAR: f32 = 248.;
pub const MIN_SIDEBAR: f32 = 148.;
pub const MAX_SIDEBAR: f32 = 440.;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Sepia,
    Dark,
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub paper: u32,
    pub panel: u32,
    pub border: u32,
    pub ink: u32,
    pub muted: u32,
    pub accent: u32,
    pub active: u32,
    pub hover: u32,
    pub canvas: u32,
    pub selection: u32,
    pub primary: u32,
    pub primary_text: u32,
    pub error_background: u32,
    pub error_text: u32,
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

    pub fn colors(self) -> Colors {
        match self {
            Self::Light => Colors {
                paper: 0xfdfcf8,
                panel: 0xf2f3ee,
                border: 0xe2e5de,
                ink: 0x202b27,
                muted: 0x647069,
                accent: 0x185a48,
                active: 0xdceae1,
                hover: 0xe7ebe4,
                canvas: 0xe6e9e5,
                selection: 0xb5ddc9,
                primary: 0x185a48,
                primary_text: 0xffffff,
                error_background: 0xf6e9e2,
                error_text: 0x7d372a,
            },
            Self::Sepia => Colors {
                paper: 0xf5ebd6,
                panel: 0xede0c5,
                border: 0xd9caad,
                ink: 0x3e3022,
                muted: 0x6f5842,
                accent: 0x64472c,
                active: 0xe7d4b0,
                hover: 0xead8b8,
                canvas: 0xe6d7bd,
                selection: 0xe2c37f,
                primary: 0x64472c,
                primary_text: 0xfff8ec,
                error_background: 0xefdbca,
                error_text: 0x80362c,
            },
            Self::Dark => Colors {
                paper: 0x191e20,
                panel: 0x21282a,
                border: 0x333e40,
                ink: 0xe9ede9,
                muted: 0xa4b0af,
                accent: 0x9cd7c0,
                active: 0x2b463f,
                hover: 0x303b3c,
                canvas: 0x111617,
                selection: 0x396758,
                primary: 0x9dd7bf,
                primary_text: 0x1b2e20,
                error_background: 0x4c302b,
                error_text: 0xf3c3b9,
            },
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub shortcuts: crate::shortcuts::Overrides,
    pub models: crate::chatgpt::ModelPreferences,
    pub theme: Theme,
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

    pub fn settings(&self) -> Settings {
        let mut settings: Settings = read_json(&self.0.join("settings.json")).unwrap_or_default();
        crate::shortcuts::sanitize(&mut settings.shortcuts);
        if let Ok(tail) = settings.notes_dir.strip_prefix("~")
            && let Some(home) = env::home_dir()
        {
            settings.notes_dir = home.join(tail);
        }
        settings
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        write_json(&self.0.join("settings.json"), settings)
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
