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
    Pdf {
        path: PathBuf,
        pages: pdf::Layout,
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

        match path.extension().and_then(|ext| ext.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("epub") => {
                let (epub, title, author) = Epub::open(path)?;
                let title = title.unwrap_or_else(|| file_name.into_owned().into());
                Ok((
                    Self::Epub(Box::new(epub)),
                    title,
                    author.unwrap_or_default(),
                ))
            }
            Some(ext) if ext.eq_ignore_ascii_case("pdf") => {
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
                    },
                    file_name.into_owned().into(),
                    "PDF".into(),
                ))
            }
            _ => bail!("Choose an EPUB or PDF file."),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Epub(book) => book.len(),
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
            Self::Pdf { .. } => format!("Page {}", index + 1).into(),
        }
    }

    pub fn load(&self, index: usize) -> Result<Content> {
        match self {
            Self::Epub(book) => book.load(index).map(Content::Epub),
            Self::Pdf { path, ocr, .. } => pdf::render(path, index, ocr).map(Content::Pdf),
        }
    }
}
