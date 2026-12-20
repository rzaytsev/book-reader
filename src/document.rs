use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Result, bail};
use gpui::{RenderImage, SharedString};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

use crate::{epub_reader::Epub, pdf};

pub enum Content {
    Epub(Vec<Block>),
    Pdf(pdf::Page),
}

pub enum Block {
    Text {
        kind: TextKind,
        text: SharedString,
        emphasis: Vec<(std::ops::Range<usize>, Emphasis)>,
        list: Option<ListPlacement>,
        line_numbers: Option<SharedString>,
    },
    Picture(Picture, Option<ListPlacement>),
    Table(Table, Option<ListPlacement>),
    Rule,
}

impl Block {
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text { text, .. } => Some(text),
            Self::Table(table, _) => Some(&table.text),
            _ => None,
        }
    }

    pub fn release(self, window: &mut gpui::Window, cx: &mut gpui::App) {
        match self {
            Self::Picture(picture, _) => cx.drop_image(picture.image, Some(window)),
            Self::Table(table, _) => {
                for cell in table.cells {
                    for block in cell.blocks {
                        block.release(window, cx);
                    }
                }
            }
            _ => {}
        }
    }
}

pub struct Table {
    pub columns: u16,
    pub cells: Vec<TableCell>,
    // Row-major clipboard representation. Selection offsets refer to this string.
    pub text: String,
}

pub struct TableCell {
    pub row: std::ops::Range<i16>,
    pub column: std::ops::Range<i16>,
    pub header: bool,
    pub offset: usize,
    pub blocks: Vec<Block>,
}

pub struct ListPlacement {
    pub depth: usize,
    pub marker: Option<SharedString>,
    pub ordered: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    Paragraph,
    Heading(u8),
    Quote,
    Caption,
    Preformatted,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Emphasis {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
}

impl Picture {
    pub fn from_rgba(mut pixels: RgbaImage) -> Self {
        let (width, height) = pixels.dimensions();
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Self {
            image: Arc::new(RenderImage::new(smallvec![Frame::new(pixels)])),
            width: width as f32,
            height: height as f32,
        }
    }
}

pub enum Source {
    Epub(Box<Epub>),
    Text(crate::text_book::TextBook),
    Pdf {
        path: PathBuf,
        pages: pdf::Layout,
        _temporary: Option<tempfile::TempPath>,
        outline: std::sync::OnceLock<pdf::Outline>,
        ocr: Arc<pdf::Recognition>,
    },
}

impl Source {
    pub fn open(path: &Path) -> Result<(Self, SharedString, SharedString)> {
        let file_name = path
            .file_stem()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default();

        match crate::formats::format(path) {
            Some("EPUB") => {
                let (epub, title, author) = Epub::open(path)?;
                let title = title.unwrap_or_else(|| file_name.into_owned().into());
                Ok((
                    Self::Epub(Box::new(epub)),
                    title,
                    author.unwrap_or_default(),
                ))
            }
            Some(kind @ ("Markdown" | "TXT")) => {
                let book = crate::text_book::TextBook::from_text(
                    &std::fs::read(path)?,
                    kind == "Markdown",
                )?;
                Ok((Self::Text(book), file_name.into_owned().into(), kind.into()))
            }
            Some(kind @ ("FB2" | "FB2.ZIP")) => {
                let (bytes, name) = if kind == "FB2.ZIP" {
                    (
                        crate::formats::archived_fb2(path)?,
                        &file_name[..file_name.len() - 4],
                    )
                } else {
                    (std::fs::read(path)?, file_name.as_ref())
                };
                let (book, title, author) = crate::text_book::TextBook::from_fb2(&bytes)?;
                Ok((
                    Self::Text(book),
                    title.unwrap_or_else(|| name.to_owned().into()),
                    author,
                ))
            }
            Some(kind @ ("PDF" | "DjVu")) => {
                let temporary = (kind == "DjVu")
                    .then(|| crate::formats::djvu(path))
                    .transpose()?;
                let path = temporary.as_deref().unwrap_or(path);
                let pages = pdf::layout(path)?;
                Ok((
                    Self::Pdf {
                        path: path.into(),
                        outline: {
                            let embedded = pdf::outline(path, pages.len());
                            if embedded.chapters.is_empty() {
                                Default::default()
                            } else {
                                embedded.into()
                            }
                        },
                        ocr: Arc::default(),
                        pages,
                        _temporary: temporary,
                    },
                    file_name.into_owned().into(),
                    kind.into(),
                ))
            }
            _ => bail!("Choose an EPUB, FB2, FB2.ZIP, PDF, DjVu, MD, or TXT file."),
        }
    }

    pub fn cover(&self) -> Option<&Picture> {
        match self {
            Self::Epub(book) => book.cover.as_ref(),
            Self::Text(book) => book.cover.as_ref(),
            Self::Pdf { .. } => None,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Epub(book) => book.len(),
            Self::Text(book) => book.sections.len(),
            Self::Pdf { pages, .. } => pages.len(),
        }
    }

    pub fn outline(&self) -> Option<&pdf::Outline> {
        match self {
            Self::Pdf { outline, .. } => outline.get().filter(|o| !o.chapters.is_empty()),
            _ => None,
        }
    }

    pub fn is_pdf(&self) -> bool {
        matches!(self, Self::Pdf { .. })
    }

    pub fn label(&self, index: usize) -> SharedString {
        match self {
            Self::Epub(book) => book.label(index),
            Self::Text(book) => book.sections[index].0.clone(),
            Self::Pdf { .. } => format!("Page {}", index + 1).into(),
        }
    }

    pub fn load(&self, index: usize) -> Result<Content> {
        match self {
            Self::Text(book) => book.blocks(index, false).map(Content::Epub),
            Self::Epub(book) => book.load(index).map(Content::Epub),
            Self::Pdf { path, ocr, .. } => pdf::render(path, index, ocr).map(Content::Pdf),
        }
    }
}
