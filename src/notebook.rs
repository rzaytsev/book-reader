use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{selection::Selection, settings::Position};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Bookmark,
    Highlight,
    Note,
    Card,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bookmark => "Bookmark",
            Self::Highlight => "Highlight",
            Self::Note => "Note",
            Self::Card => "Flashcard",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Self::Bookmark => "bookmarks.md",
            Self::Highlight | Self::Note => "notes.md",
            Self::Card => "flashcards.md",
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Place {
    pub position: Position,
    pub selection: Option<Selection>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub kind: Kind,
    pub place: Place,
    #[serde(skip)]
    pub quote: String,
    #[serde(skip)]
    pub body: String,
    #[serde(skip)]
    pub review: Review,
}

#[derive(Default, Clone, Copy, Serialize, Deserialize)]
pub struct Review {
    id: u64,
    due: u64,
    days: u32,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Entry {
    pub fn new(kind: Kind, place: Place, quote: String, body: String) -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        Self {
            id,
            kind,
            place,
            quote,
            body,
            review: Review::default(),
        }
    }

    pub fn due(&self) -> bool {
        self.kind == Kind::Card && self.review.due <= now()
    }

    pub fn next_days(&self) -> u32 {
        (self.review.days.saturating_mul(2)).clamp(1, 180)
    }
}

const FILES: [&str; 3] = ["bookmarks.md", "notes.md", "flashcards.md"];

fn markdown(path: &Path) -> Result<String> {
    match fs::symlink_metadata(path) {
        Ok(info) => {
            ensure!(
                info.is_file(),
                "Expected a regular Markdown file at {}",
                path.display()
            );
            Ok(fs::read_to_string(path)?)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(err.into()),
    }
}

fn slug(path: &Path) -> String {
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let mut slug = String::new();
    for word in name
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|s| !s.is_empty())
    {
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(word);
    }
    slug.truncate(slug.floor_char_boundary(140));
    if slug.is_empty() { "book".into() } else { slug }
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Turn {
    pub question: String,
    pub excerpt: String,
    pub answer: String,
}

// No directory or file is created while opening or browsing a book.
#[derive(Clone)]
pub struct Notebook {
    root: PathBuf,
    slug: String,
    key: String,
    pub entries: Vec<Entry>,
}

impl Notebook {
    pub fn for_path(root: &Path, path: &Path) -> Self {
        Self {
            root: root.into(),
            slug: slug(path),
            key: format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes())),
            entries: Vec::new(),
        }
    }

    pub fn open(root: &Path, path: &Path) -> Result<Self> {
        let mut book = Self::for_path(root, path);
        let dir = book.directory()?;
        for file in FILES {
            book.read(&markdown(&dir.join(file))?);
        }
        book.entries.sort_by_key(|e| std::cmp::Reverse(e.id));
        Ok(book)
    }

    pub fn chat(&self) -> Result<Vec<Turn>> {
        let text = markdown(&self.directory()?.join("chat.md"))?;
        let decode = |s: &str| s.replace("&lt;!--", "<!--").replace("&amp;", "&");
        Ok(text
            .split("<!-- reader-turn -->\n")
            .skip(1)
            .filter_map(|block| {
                let (block, _) = block.split_once("\n<!-- /reader-turn -->")?;
                let (question, rest) = block
                    .strip_prefix("### You\n\n")?
                    .split_once("\n\n<!-- passage -->\n")?;
                let (excerpt, answer) = rest.split_once("\n\n### ChatGPT\n\n")?;
                Some(Turn {
                    question: decode(question),
                    excerpt: decode(excerpt)
                        .split('\n')
                        .map(|line| line.strip_prefix("> ").unwrap_or(line))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    answer: decode(answer),
                })
            })
            .collect())
    }

    pub fn save_turn(&self, title: &str, turn: &Turn) -> Result<()> {
        // A code sample or model reply can itself contain a reader delimiter.
        let escape = |s: &str| s.replace('&', "&amp;").replace("<!--", "&lt;!--");
        let question = escape(&turn.question);
        let answer = escape(&turn.answer);
        let excerpt = turn
            .excerpt
            .split('\n')
            .map(|s| format!("> {}", escape(s)))
            .collect::<Vec<_>>()
            .join("\n");
        self.append("chat.md", title, &format!(
            "\n<!-- reader-turn -->\n### You\n\n{question}\n\n<!-- passage -->\n{excerpt}\n\n### ChatGPT\n\n{answer}\n<!-- /reader-turn -->\n"
        ))
    }

    fn directory(&self) -> Result<PathBuf> {
        let mut dir = self.root.join(&self.slug);
        for attempt in 0..2 {
            if let Ok(meta) = fs::symlink_metadata(&dir) {
                ensure!(meta.is_dir(), "Invalid book directory {}", dir.display());
            }
            let mut conflict = false;
            for file in FILES.into_iter().chain(["chat.md"]) {
                let content = markdown(&dir.join(file))?;
                if let Some(key) = content.lines().find_map(|s| marker(s, "book")) {
                    conflict = key != self.key;
                    break;
                }
            }
            if !conflict {
                return Ok(dir);
            }
            ensure!(attempt == 0, "Book folder is already in use");
            dir = self.root.join(format!("{}-{}", self.slug, &self.key[..10]));
        }
        unreachable!()
    }

    fn read(&mut self, data: &str) {
        let mut current: Option<Entry> = None;
        for line in data.lines() {
            if let Some(meta) = marker(line, "entry") {
                current = serde_json::from_str(meta).ok();
            } else if line == "<!-- /reader -->" {
                if let Some(mut item) = current.take() {
                    item.quote.pop();
                    item.body = item.body.trim().to_owned();
                    self.entries.push(item);
                }
            } else if let Some(meta) = marker(line, "review") {
                if let Ok(review) = serde_json::from_str::<Review>(meta)
                    && let Some(item) = self.entries.iter_mut().rev().find(|e| e.id == review.id)
                {
                    item.review = review;
                }
            } else if let Some(item) = current.as_mut() {
                if let Some(body) = line
                    .strip_prefix("**Note** ")
                    .or_else(|| line.strip_prefix("**Question** "))
                {
                    item.body.push_str(body);
                    item.body.push('\n');
                } else if let Some(quote) = line.strip_prefix("> ") {
                    item.quote.push_str(quote);
                    item.quote.push('\n');
                } else {
                    item.body.push_str(line);
                    item.body.push('\n');
                }
            }
        }
    }

    fn append(&self, file: &str, title: &str, data: &str) -> Result<()> {
        let dir = self.directory()?;
        fs::create_dir_all(&dir).with_context(|| format!("Cannot create {}", dir.display()))?;
        let path = dir.join(file);
        let existing = markdown(&path)?;
        let mut addition = String::new();
        if existing.is_empty() {
            addition.push_str(&format!(
                "# {} · {}\n",
                title.replace(['\n', '\r'], " "),
                file.trim_end_matches(".md")
            ));
        }
        if !existing.lines().any(|line| marker(line, "book").is_some()) {
            addition.push_str(&format!("\n<!-- reader-book {} -->\n", self.key));
        }
        addition.push_str(data);
        let mut out = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
            .with_context(|| format!("Cannot write {}", path.display()))?;
        out.write_all(addition.as_bytes())?;
        out.sync_data()?;
        Ok(())
    }

    pub fn save(&mut self, entry: Entry, title: &str, location: &str) -> Result<()> {
        let mut block = format!(
            "\n## {} · {}\n\n<!-- reader-entry {} -->\n",
            entry.kind.label(),
            location.replace(['\n', '\r'], " "),
            serde_json::to_string(&entry)?
        );
        if !entry.body.is_empty() {
            block.push_str(&format!(
                "**{}** {}\n\n",
                if entry.kind == Kind::Card {
                    "Question"
                } else {
                    "Note"
                },
                entry
                    .body
                    .replace("<!--", "&lt;!--")
                    .replace(['\n', '\r'], " ")
            ));
        }
        if !entry.quote.is_empty() {
            for line in entry.quote.split('\n') {
                block.push_str(&format!("> {line}\n"));
            }
        }
        block.push_str("<!-- /reader -->\n");
        self.append(entry.kind.file(), title, &block)?;
        self.entries.insert(0, entry);
        Ok(())
    }

    pub fn grade(&mut self, id: u64, remembered: bool, title: &str) -> Result<()> {
        let item = self
            .entries
            .iter()
            .find(|e| e.id == id && e.kind == Kind::Card)
            .context("Card is unavailable")?;
        let days = if remembered { item.next_days() } else { 0 };
        let review = Review {
            id,
            days,
            due: now()
                + if remembered {
                    u64::from(days) * 86400
                } else {
                    600
                },
        };
        self.append(
            Kind::Card.file(),
            title,
            &format!(
                "\n<!-- reader-review {} -->\n",
                serde_json::to_string(&review)?
            ),
        )?;
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.review = review;
        }
        Ok(())
    }
}

fn marker<'a>(line: &'a str, tag: &str) -> Option<&'a str> {
    line.strip_prefix("<!-- reader-")?
        .strip_prefix(tag)?
        .strip_prefix(' ')?
        .strip_suffix(" -->")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::Location;

    #[test]
    fn chat_is_lazy_and_separate_from_notes_and_same_named_books() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("books");
        let path = Path::new("/a/Linux.pdf");
        let log = Notebook::for_path(&root, path);
        assert!(log.chat().unwrap().is_empty());
        assert!(!root.exists());
        let first = Turn {
            question: "What about π?".into(),
            excerpt: "First\n\n    let x = 1;\n<!-- reader-turn -->\n".into(),
            answer: "One.\n<!-- /reader-turn -->\nTwo. &lt;!--".into(),
        };
        let next = Turn {
            question: "Example?".into(),
            answer: "Here.".into(),
            ..Default::default()
        };
        log.save_turn("Linux", &first).unwrap();
        let file = root.join("linux/chat.md");
        assert!(file.is_file());
        assert!(!root.join("linux/notes.md").exists());
        let mut other = Notebook::open(&root, Path::new("/b/Linux.epub")).unwrap();
        assert!(other.chat().unwrap().is_empty());
        other.save(sample(Kind::Note), "Linux", "Page 1").unwrap();
        log.save_turn("Linux", &next).unwrap();
        let loaded = Notebook::open(&root, path).unwrap();
        assert!(loaded.entries.is_empty());
        assert_eq!(loaded.chat().unwrap(), vec![first, next]);
    }

    fn sample(kind: Kind) -> Entry {
        Entry::new(
            kind,
            Place {
                position: Position {
                    index: 3,
                    y: -128.,
                    ..Position::default()
                },
                selection: Some(Selection {
                    anchor: Location(2, 0),
                    end: Location(2, 5),
                }),
            },
            "π = 3\n\n    code".into(),
            "Why π?".into(),
        )
    }

    #[test]
    fn creates_files_only_on_save_and_preserves_manual_text() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("notes/books");
        let path = Path::new("/docs/The Book.epub");
        let mut book = Notebook::open(&root, path).unwrap();
        assert!(!root.exists());
        let dir = root.join("the-book");
        book.save(sample(Kind::Bookmark), "Book", "Section 4")
            .unwrap();
        assert!(dir.join("bookmarks.md").exists());
        assert!(!dir.join("notes.md").exists());
        assert!(!dir.join("flashcards.md").exists());
        fs::write(dir.join("notes.md"), "# Manual notes\n").unwrap();
        book.save(sample(Kind::Note), "Book", "Section 4").unwrap();
        book.save(sample(Kind::Highlight), "Book", "Section 4")
            .unwrap();
        assert!(
            fs::read_to_string(dir.join("notes.md"))
                .unwrap()
                .starts_with("# Manual notes\n")
        );
        let saved = Notebook::open(&root, path).unwrap();
        assert_eq!(saved.entries.len(), 3);
        assert_eq!(saved.entries[0].quote, "π = 3\n\n    code");
        assert_eq!(saved.entries[0].body, "Why π?");
        assert_eq!(saved.entries[0].place.position.y, -128.);
        assert!(saved.entries[0].place.selection.unwrap().end == Location(2, 5));
    }

    #[test]
    fn distinct_books_and_card_schedule_survive_reopening() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = Path::new("/a/Linux.pdf");
        let mut book = Notebook::open(root, path).unwrap();
        let other_path = Path::new("/b/Linux.epub");
        let mut other = Notebook::open(root, other_path).unwrap();
        let card = sample(Kind::Card);
        let id = card.id;
        assert!(card.due());
        book.save(card, "Linux", "Page 4").unwrap();
        other
            .save(sample(Kind::Note), "Linux", "Section 4")
            .unwrap();
        book.grade(id, true, "Linux").unwrap();
        let mut reopened = Notebook::open(root, path).unwrap();
        assert_eq!(reopened.entries.len(), 1);
        assert_eq!(
            Notebook::open(root, other_path).unwrap().entries[0].kind,
            Kind::Note
        );
        assert!(!reopened.entries[0].due());
        assert_eq!(reopened.entries[0].next_days(), 2);
        reopened.grade(id, false, "Linux").unwrap();
        let saved = Notebook::open(root, path).unwrap();
        assert_eq!(saved.entries[0].next_days(), 1);
        assert!(!saved.entries[0].due());
    }
}
