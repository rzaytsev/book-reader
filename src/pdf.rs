use std::{ffi::CString, ops::Range, os::unix::ffi::OsStrExt, path::Path};

use anyhow::{Context as _, Result, ensure};
use image::RgbaImage;
use objc2::{AnyThread, rc::autoreleasepool};
use objc2_core_foundation::{CFRetained, CFURL, CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGPDFBox, CGPDFDocument,
    CGPDFPage,
};
use objc2_foundation::{NSRange, NSURL};
use objc2_pdf_kit::PDFDocument;

use crate::document::Picture;

pub struct Page {
    pub picture: Picture,
    pub text: Option<Text>,
}

pub struct Text {
    pub content: String,
    pub glyphs: Vec<Glyph>,
    pub direction: [f32; 2],
}

pub struct Glyph {
    pub range: Range<usize>,
    pub rect: [f32; 4],
}

impl Text {
    pub fn selection_rectangles(
        &self,
        range: Range<usize>,
        page_width: f32,
        page_height: f32,
    ) -> Vec<[f32; 4]> {
        let vertical = self.direction[1].abs() > self.direction[0].abs();
        let to_axes = |[x, y, right, bottom]: [f32; 4]| {
            if vertical {
                [y, x, bottom, right]
            } else {
                [x, y, right, bottom]
            }
        };
        let (along, across) = if vertical {
            (page_height, page_width)
        } else {
            (page_width, page_height)
        };
        let mut lines = Vec::new();
        let mut line: Option<([f32; 4], usize)> = None;
        let first = self
            .glyphs
            .partition_point(|glyph| glyph.range.end <= range.start);

        for glyph in self.glyphs[first..]
            .iter()
            .take_while(|glyph| glyph.range.start < range.end)
        {
            let rect = to_axes(glyph.rect);
            if let Some((current, end)) = &mut line {
                let gap = (rect[0].max(current[0]) - rect[2].min(current[2])).max(0.);
                let overlap = rect[3].min(current[3]) - rect[1].max(current[1]);
                let height = (rect[3] - rect[1]).min(current[3] - current[1]);
                let same_line = !self.content[*end..glyph.range.start].contains(['\n', '\r']);
                if same_line && overlap >= height * 0.5 && gap * along <= height * across * 1.5 {
                    *current = [
                        current[0].min(rect[0]),
                        current[1].min(rect[1]),
                        current[2].max(rect[2]),
                        current[3].max(rect[3]),
                    ];
                    *end = glyph.range.end;
                    continue;
                }
                lines.push(to_axes(*current));
            }
            line = Some((rect, glyph.range.end));
        }
        if let Some((last, _)) = line {
            lines.push(to_axes(last));
        }
        lines
    }
}

fn open(path: &Path) -> Result<CFRetained<CGPDFDocument>> {
    let url = CFURL::from_file_path(path).context("The PDF path is invalid.")?;
    let document = CGPDFDocument::with_url(Some(&url)).context("Could not read this PDF.")?;
    ensure!(
        !CGPDFDocument::is_encrypted(Some(&document))
            || CGPDFDocument::is_unlocked(Some(&document)),
        "This PDF requires a password."
    );
    Ok(document)
}

pub fn page_count(path: &Path) -> Result<usize> {
    let document = open(path)?;
    let count = CGPDFDocument::number_of_pages(Some(&document));
    ensure!(count > 0, "This PDF has no pages.");
    Ok(count)
}

pub fn render(path: &Path, index: usize) -> Result<Page> {
    let document = open(path)?;
    let page = CGPDFDocument::page(Some(&document), index + 1).context("Page is missing.")?;
    let page = Some(&*page);
    let bounds = CGPDFPage::box_rect(page, CGPDFBox::CropBox);
    let (mut page_width, mut page_height) = (bounds.size.width, bounds.size.height);
    ensure!(
        page_width.is_finite() && page_height.is_finite() && page_width > 0. && page_height > 0.,
        "This page has invalid dimensions."
    );

    if CGPDFPage::rotation_angle(page).rem_euclid(180) == 90 {
        std::mem::swap(&mut page_width, &mut page_height);
    }
    let largest = page_width.max(page_height);
    let width = (page_width / largest * 2600.).round().max(1.) as u32;
    let height = (page_height / largest * 2600.).round().max(1.) as u32;
    let row_bytes = width as usize * 4;
    let color_space =
        CGColorSpace::new_device_rgb().context("Could not create PDF color space.")?;
    let mut pixels = RgbaImage::new(width, height);
    let target = CGRect::new(CGPoint::ZERO, CGSize::new(page_width, page_height));
    let transform = CGPDFPage::drawing_transform(page, CGPDFBox::CropBox, target, 0, true);

    // Core Graphics borrows this buffer. Drop the context before reading or moving it.
    {
        let context = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                width as usize,
                height as usize,
                8,
                row_bytes,
                Some(&color_space),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
        }
        .context("Could not allocate a bitmap for this page.")?;
        let context = Some(&*context);
        let target = CGRect::new(CGPoint::ZERO, CGSize::new(width.into(), height.into()));
        CGContext::set_rgb_fill_color(context, 1., 1., 1., 1.);
        CGContext::fill_rect(context, target);
        // The PDF drawing transform caps enlargement at 1×. Apply the raster scale separately.
        CGContext::scale_ctm(
            context,
            f64::from(width) / page_width,
            f64::from(height) / page_height,
        );
        CGContext::concat_ctm(context, transform);
        CGContext::clip_to_rect(context, bounds);
        CGContext::draw_pdf_page(context, page);
    }

    Ok(Page {
        picture: Picture::from_rgba(pixels),
        text: read_text(path, index, transform, page_width, page_height),
    })
}

fn text_document(path: &Path) -> Option<objc2::rc::Retained<PDFDocument>> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // The URL uses a live NUL-terminated path, and the PDFKit objects stay in
    // this autorelease pool on the thread that opened the document.
    let url = unsafe {
        NSURL::fileURLWithFileSystemRepresentation_isDirectory_relativeToURL(
            std::ptr::NonNull::new(path.as_ptr().cast_mut())?,
            false,
            None,
        )
    };
    let document = unsafe { PDFDocument::initWithURL(PDFDocument::alloc(), &url) }?;
    unsafe { document.allowsCopying() }.then_some(document)
}

pub fn search_text(path: &Path) -> Vec<String> {
    autoreleasepool(|_| {
        let Some(document) = text_document(path) else {
            return Vec::new();
        };
        // Page strings are copied into Rust before draining each page's pool.
        (0..unsafe { document.pageCount() })
            .map(|index| {
                autoreleasepool(|_| {
                    unsafe { document.pageAtIndex(index).and_then(|page| page.string()) }
                        .map(|s| s.to_string())
                        .unwrap_or_default()
                })
            })
            .collect()
    })
}

fn read_text(
    path: &Path,
    index: usize,
    transform: CGAffineTransform,
    width: f64,
    height: f64,
) -> Option<Text> {
    autoreleasepool(|_| {
        let document = text_document(path)?;
        if index >= unsafe { document.pageCount() } {
            return None;
        }
        let page = unsafe { document.pageAtIndex(index) }?;
        let text = unsafe { page.string() }?.to_string();
        let count = unsafe { page.numberOfCharacters() };
        let uses_utf16 = count == text.encode_utf16().count();
        let glyphs = text
            .char_indices()
            .scan(0, |character_index, (start, ch)| {
                let i = *character_index;
                let length = if uses_utf16 { ch.len_utf16() } else { 1 };
                *character_index += length;
                (*character_index <= count).then_some((NSRange::new(i, length), start, ch))
            })
            .filter_map(|(range, start, ch)| {
                if matches!(ch, '\r' | '\n') {
                    return None;
                }
                // Use the same text ranges for copied characters and highlight geometry.
                // PDFKit's character bounds can omit inserted line breaks from its indices.
                let selection = unsafe { page.selectionForRange(range) }?;
                let bounds = unsafe { selection.boundsForPage(&page) };
                let (x, y) = (bounds.origin.x, bounds.origin.y);
                let mapped = [
                    (x, y),
                    (x + bounds.size.width, y),
                    (x, y + bounds.size.height),
                    (x + bounds.size.width, y + bounds.size.height),
                ]
                .map(|(x, y)| {
                    let u = (transform.a * x + transform.c * y + transform.tx) / width;
                    let v = 1. - (transform.b * x + transform.d * y + transform.ty) / height;
                    (u, v)
                });
                let span = |axis: fn((f64, f64)) -> f64| {
                    let min = mapped.into_iter().map(axis).fold(f64::INFINITY, f64::min);
                    let max = mapped
                        .into_iter()
                        .map(axis)
                        .fold(f64::NEG_INFINITY, f64::max);
                    (min.clamp(0., 1.) as f32, max.clamp(0., 1.) as f32)
                };
                let (left, right) = span(|(x, _)| x);
                let (top, bottom) = span(|(_, y)| y);
                (left < right && top < bottom).then_some(Glyph {
                    range: start..start + ch.len_utf8(),
                    rect: [left, top, right, bottom],
                })
            })
            .collect::<Vec<_>>();
        (!glyphs.is_empty()).then_some(Text {
            content: text,
            glyphs,
            direction: [transform.a as f32, -transform.b as f32],
        })
    })
}

#[cfg(test)]
mod tests {
    use std::{fmt::Write as _, io::Write as _};

    use super::*;

    #[test]
    fn selection_fills_spaces_and_breaks_at_line_ends() {
        for rotated in [false, true] {
            let orient = |[x, y, r, b]: [f32; 4]| {
                if rotated { [y, x, b, r] } else { [x, y, r, b] }
            };
            let text = Text {
                content: "a b\nc".into(),
                direction: if rotated { [0., 1.] } else { [1., 0.] },
                glyphs: vec![
                    Glyph {
                        range: 0..1,
                        rect: orient([0.1, 0.1, 0.2, 0.2]),
                    },
                    Glyph {
                        range: 2..3,
                        rect: orient([0.25, 0.1, 0.35, 0.2]),
                    },
                    Glyph {
                        range: 4..5,
                        rect: orient([0.1, 0.25, 0.2, 0.35]),
                    },
                ],
            };

            assert_eq!(
                text.selection_rectangles(0..5, 800., 800.),
                [
                    orient([0.1, 0.1, 0.35, 0.2]),
                    orient([0.1, 0.25, 0.2, 0.35]),
                ]
            );
            assert_eq!(
                text.selection_rectangles(2..3, 800., 800.),
                [orient([0.25, 0.1, 0.35, 0.2]),]
            );
        }
    }

    #[test]
    fn fills_the_bitmap_and_respects_the_crop_box_and_rotation() {
        for rotation in [0, 90] {
            let page = format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 160] \
                /CropBox [20 30 180 110] /Rotate {rotation} \
                /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>"
            );
            let content = "1 0 0 rg 20 30 160 40 re f 0 0 1 rg 20 70 160 40 re f \
                0 0 0 rg BT /F1 9 Tf 40 85 Td (First line) Tj 0 -20 Td (Second line) Tj ET";
            let stream = format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            );
            let objects = [
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                &page,
                &stream,
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            ];
            let mut pdf = String::from("%PDF-1.4\n");
            let mut xref = String::from("xref\n0 6\n0000000000 65535 f \n");
            for (index, object) in objects.iter().enumerate() {
                writeln!(xref, "{:010} 00000 n ", pdf.len()).unwrap();
                writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
            }
            let startxref = pdf.len();
            write!(
                pdf,
                "{xref}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{startxref}\n%%EOF"
            )
            .unwrap();

            let mut file = tempfile::NamedTempFile::new().unwrap();
            file.write_all(pdf.as_bytes()).unwrap();
            let page = render(file.path(), 0).unwrap();
            let text = page.text.unwrap();
            let first = text.content.find("First line").unwrap();
            let second = text.content.find("Second line").unwrap();
            let axis = usize::from(rotation != 0);
            let starts_at = |start| {
                text.glyphs
                    .iter()
                    .find(|glyph| glyph.range.start == start)
                    .unwrap()
                    .rect[axis]
            };
            assert!((starts_at(first) - starts_at(second)).abs() < 0.002);
            let picture = page.picture;
            let (width, height) = (picture.width as usize, picture.height as usize);
            let pixels = picture.image.as_bytes(0).unwrap();
            let pixel = |x, y| {
                let offset = 4 * (y * width + x);
                &pixels[offset..offset + 4]
            };
            const RED_BGRA: &[u8] = &[0, 0, 255, 255];
            const BLUE_BGRA: &[u8] = &[255, 0, 0, 255];
            if rotation == 0 {
                assert_eq!((width, height), (2600, 1300));
                assert_eq!(pixel(10, 10), BLUE_BGRA);
                assert_eq!(pixel(width - 10, height - 10), RED_BGRA);
            } else {
                assert_eq!((width, height), (1300, 2600));
                assert_eq!(pixel(10, 10), RED_BGRA);
                assert_eq!(pixel(width - 10, height - 10), BLUE_BGRA);
            }
        }
    }
}
