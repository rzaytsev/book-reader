use std::{ffi::CString, ops::Range, os::unix::ffi::OsStrExt, path::Path, sync::Arc};

use anyhow::{Context as _, Result, ensure};
use image::RgbaImage;
use objc2::{AnyThread, rc::autoreleasepool};
use objc2_core_foundation::{CFRetained, CFURL, CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGPDFBox, CGPDFDocument,
    CGPDFPage,
};
use objc2_foundation::{NSRange, NSURL};
use objc2_pdf_kit::{PDFActionGoTo, PDFDisplayBox, PDFDocument, PDFOutline};

use crate::document::Picture;
#[path = "pdf_analysis.rs"]
mod analysis;
pub use analysis::{Recognition, detect};

#[derive(Clone)]
pub struct Page {
    pub picture: Picture,
    pub text: Option<Arc<Text>>,
    pub ready: bool,
    pub links: Arc<[Link]>,
    pub edge: u32,
    pub trim: Trim,
}

#[derive(Clone, Copy)]
pub struct Link {
    pub rect: [f32; 4],
    pub page: usize,
    pub offset: f32,
}

#[derive(Default)]
pub struct Details {
    pub text: Option<Arc<Text>>,
    pub links: Arc<[Link]>,
}

impl Page {
    pub fn set_details(&mut self, details: Details) {
        self.text = details.text;
        self.links = details.links;
        self.ready = true;
    }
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
    // PDFKit commonly inserts a newline at each visual wrap. Join nearby
    // lines unless a blank line, larger gap, or column change separates them.
    pub fn paragraph(&self, byte: usize) -> Option<Range<usize>> {
        let vertical = self.direction[1].abs() > self.direction[0].abs();
        let mut lines: Vec<(Range<usize>, [f32; 4])> = Vec::new();
        for glyph in &self.glyphs {
            let [x, y, r, b] = glyph.rect;
            let rect = if vertical { [y, x, b, r] } else { glyph.rect };
            if let Some((range, bounds)) = lines.last_mut()
                && !self.content[range.end..glyph.range.start].contains(['\r', '\n'])
                && rect[1].max(bounds[1]) < rect[3].min(bounds[3])
                && (rect[0] - bounds[2]).max(bounds[0] - rect[2]) < (rect[3] - rect[1]) * 2.5
            {
                range.end = glyph.range.end;
                bounds[0] = bounds[0].min(rect[0]);
                bounds[1] = bounds[1].min(rect[1]);
                bounds[2] = bounds[2].max(rect[2]);
                bounds[3] = bounds[3].max(rect[3]);
            } else {
                lines.push((glyph.range.clone(), rect));
            }
        }
        let current = lines
            .iter()
            .position(|(r, _)| r.start <= byte && byte <= r.end)?;
        let joins = |i: usize| {
            let (a, [l, t, r, b]) = &lines[i];
            let (next, [left, top, right, bottom]) = &lines[i + 1];
            let gap = &self.content[a.end..next.start];
            let height = (b - t).min(bottom - top);
            gap.replace("\r\n", "\n").matches(['\r', '\n']).count() == 1
                && l.max(*left) < r.min(*right)
                && (b - t).max(bottom - top) < height * 1.35
                && left - l < height * 0.9
                && (top - b).max(t - bottom) < height * 0.65
                && (top - t).abs() > height * 0.45
        };
        let (mut first, mut last) = (current, current);
        while first > 0 && joins(first - 1) {
            first -= 1;
        }
        while last + 1 < lines.len() && joins(last) {
            last += 1;
        }
        Some(lines[first].0.start..lines[last].0.end)
    }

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

// Prefix sums of page heights at unit width, excluding the fixed page gaps.
pub struct Layout(Vec<f64>);

impl Layout {
    pub fn len(&self) -> usize {
        self.0.len() - 1
    }

    pub fn top(&self, index: usize, width: f32) -> f32 {
        (self.0[index] * f64::from(width)) as f32 + 24. * index as f32
    }

    pub fn page_at(&self, y: f32, width: f32) -> usize {
        let (mut lo, mut hi) = (0, self.len());
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if self.top(mid, width) <= y {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

pub fn layout(path: &Path) -> Result<Layout> {
    let document = open(path)?;
    let count = CGPDFDocument::number_of_pages(Some(&document));
    ensure!(count > 0, "This PDF has no pages.");
    let mut heights = vec![0.];
    let mut total = 0.;
    for i in 1..=count {
        let page = CGPDFDocument::page(Some(&document), i);
        let page = page.as_deref();
        let size = CGPDFPage::box_rect(page, CGPDFBox::CropBox).size;
        let ratio = if CGPDFPage::rotation_angle(page).rem_euclid(180) == 90 {
            size.width / size.height
        } else {
            size.height / size.width
        };
        total += if ratio.is_finite() && ratio > 0. {
            ratio
        } else {
            1.
        };
        heights.push(total);
    }
    Ok(Layout(heights))
}

impl Layout {
    // Quantize widths to avoid rendering on every pixel of a resize.
    pub fn edge(&self, index: usize, width: f32) -> u32 {
        let aspect = (self.0[index + 1] - self.0[index]) as f32;
        let edge = width * aspect.max(1.);
        ((edge / 256.).ceil() as u32).clamp(3, 14) * 256
    }
}

#[derive(Clone, Copy, Default)]
pub struct Trim {
    pub left: f32,
    pub top: f32,
    pub removed: f32,
}

impl Trim {
    // Remove equal fractions along both axes so page positions and gaps
    // stay stable when a higher-resolution image arrives.
    fn detect(pixels: &RgbaImage) -> Self {
        let (w, h) = pixels.dimensions();
        let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
        for (x, y, color) in pixels.enumerate_pixels() {
            if color.0[..3].iter().any(|&v| v < 235) {
                l = l.min(x);
                t = t.min(y);
                r = r.max(x + 1);
                b = b.max(y + 1);
            }
        }
        if l >= r || t >= b {
            return Self::default();
        }
        let margin = |v: u32, total: u32| (v as f32 / total as f32 - 0.018).max(0.);
        let (left, right) = (margin(l, w), margin(w - r, w));
        let (top, bottom) = (margin(t, h), margin(h - b, h));
        let removed = (left + right).min(top + bottom).min(0.35);
        if removed < 0.025 {
            return Self::default();
        }
        Self {
            left: removed * left / (left + right),
            top: removed * top / (top + bottom),
            removed,
        }
    }
}

pub fn raster(path: &Path, index: usize, edge: u32) -> Result<Page> {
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
    let width = (page_width / largest * f64::from(edge)).round().max(1.) as u32;
    let height = (page_height / largest * f64::from(edge)).round().max(1.) as u32;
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
        trim: if edge > 300 {
            Trim::detect(&pixels)
        } else {
            Trim::default()
        },
        picture: Picture::from_rgba(pixels),
        text: None,
        ready: false,
        links: Arc::default(),
        edge,
    })
}

pub fn render(path: &Path, index: usize, ocr: &Recognition) -> Result<Page> {
    let mut page = raster(path, index, 1536)?;
    let (mut details, needs_ocr) = native_details(path, index);
    if needs_ocr {
        details.text = ocr.page(path, index, || false);
    }
    page.set_details(details);
    Ok(page)
}

// Drop both native documents before waiting for recognition.
pub fn native_details(path: &Path, index: usize) -> (Details, bool) {
    autoreleasepool(|_| page_details(path, index).unwrap_or_default())
}

fn page_details(path: &Path, index: usize) -> Option<(Details, bool)> {
    let document = open(path).ok()?;
    let page = CGPDFDocument::page(Some(&document), index + 1)?;
    let bounds = CGPDFPage::box_rect(Some(&page), CGPDFBox::CropBox);
    let mut size = bounds.size;
    if CGPDFPage::rotation_angle(Some(&page)).rem_euclid(180) == 90 {
        std::mem::swap(&mut size.width, &mut size.height);
    }
    let transform = CGPDFPage::drawing_transform(
        Some(&page),
        CGPDFBox::CropBox,
        CGRect::new(CGPoint::ZERO, size),
        0,
        true,
    );
    let kit = kit_document(path)?;
    let count = unsafe { kit.pageCount() };
    if index >= count {
        return None;
    }
    let kit_page = unsafe { kit.pageAtIndex(index) }?;
    let annotations = unsafe { kit_page.annotations() };
    let links = (0..annotations.count())
        .filter_map(|i| unsafe {
            let note = annotations.objectAtIndex(i);
            let dest = note.destination().or_else(|| {
                Some(
                    note.action()?
                        .downcast_ref::<PDFActionGoTo>()?
                        .destination(),
                )
            })?;
            let (page, offset) = local_destination(&kit, &dest, count)?;
            let rect = normalized_rect(note.bounds(), transform, size.width, size.height)?;
            Some(Link { rect, page, offset })
        })
        .collect();
    let allowed = unsafe { kit.allowsCopying() };
    let text = if allowed {
        read_text(&kit_page, transform, size.width, size.height).map(Arc::new)
    } else {
        None
    };
    let needs_ocr = allowed && text.is_none();
    Some((Details { text, links }, needs_ocr))
}

pub struct Chapter {
    pub title: gpui::SharedString,
    pub depth: usize,
    pub page: usize,
    // Vertical distance from the page top in units of rendered page width.
    pub offset: f32,
}

#[derive(Default)]
pub struct Outline {
    pub generated: bool,
    pub chapters: Vec<Chapter>,
    // Keep author order in the sidebar, even for out-of-order destinations.
    by_position: Vec<usize>,
}

impl Outline {
    pub fn current(&self, page: usize, y: f32, width: f32) -> Option<usize> {
        let end = self.by_position.partition_point(|&i| {
            let c = &self.chapters[i];
            c.page < page || (c.page == page && c.offset * width <= y + 1.)
        });
        end.checked_sub(1).map(|i| self.by_position[i])
    }
}

pub fn outline(path: &Path, count: usize) -> Outline {
    autoreleasepool(|_| {
        let mut outline = Outline::default();
        let Some(document) = kit_document(path) else {
            return outline;
        };
        let Some(root) = (unsafe { document.outlineRoot() }) else {
            return outline;
        };
        let mut remaining = 50_000;
        read_children(
            &document,
            &root,
            count,
            0,
            &mut remaining,
            &mut outline.chapters,
        );
        let chapters = &outline.chapters;
        outline.by_position = (0..chapters.len()).collect();
        outline.by_position.sort_by(|&a, &b| {
            let (a, b) = (&chapters[a], &chapters[b]);
            a.page
                .cmp(&b.page)
                .then_with(|| a.offset.total_cmp(&b.offset))
        });
        outline
    })
}

fn read_children(
    document: &PDFDocument,
    parent: &PDFOutline,
    count: usize,
    depth: usize,
    remaining: &mut usize,
    chapters: &mut Vec<Chapter>,
) {
    // Bound recursion and total work for malformed or cyclic outlines.
    if depth >= 64 {
        return;
    }
    for i in 0..unsafe { parent.numberOfChildren() } {
        if *remaining == 0 {
            break;
        }
        *remaining -= 1;
        let Some(child) = (unsafe { parent.childAtIndex(i) }) else {
            continue;
        };
        let title = unsafe { child.label() }
            .map(|s| {
                s.to_string()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let start = chapters.len();
        let target = destination(document, &child, count);
        read_children(document, &child, count, depth + 1, remaining, chapters);
        // Group headings without a destination open their first linked child.
        if !title.is_empty()
            && let Some((page, offset)) =
                target.or_else(|| chapters.get(start).map(|c| (c.page, c.offset)))
        {
            chapters.insert(
                start,
                Chapter {
                    title: title.into(),
                    depth,
                    page,
                    offset,
                },
            );
        }
    }
}

fn destination(document: &PDFDocument, item: &PDFOutline, count: usize) -> Option<(usize, f32)> {
    // Only resolve local page destinations. Never execute embedded actions.
    unsafe {
        let dest = item.destination().or_else(|| {
            let action = item.action()?;
            Some(action.downcast_ref::<PDFActionGoTo>()?.destination())
        })?;
        local_destination(document, &dest, count)
    }
}

fn local_destination(
    document: &PDFDocument,
    dest: &objc2_pdf_kit::PDFDestination,
    count: usize,
) -> Option<(usize, f32)> {
    unsafe {
        let page = dest.page()?;
        let index = document.indexForPage(&page);
        if index >= count {
            return None;
        }
        let bounds = page.boundsForBox(PDFDisplayBox::CropBox);
        let point = dest.point();
        let x = point.x - bounds.origin.x;
        let y = point.y - bounds.origin.y;
        let (w, h) = (bounds.size.width, bounds.size.height);
        let (top, width, height) = match page.rotation().rem_euclid(360) {
            90 => (x, h, w),
            180 => (y, w, h),
            270 => (w - x, h, w),
            _ => (h - y, w, h),
        };
        let offset = if width > 0. && (0.0..height).contains(&top) {
            (top / width) as f32
        } else {
            0.
        };
        Some((index, offset))
    }
}

fn kit_document(path: &Path) -> Option<objc2::rc::Retained<PDFDocument>> {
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
    unsafe { PDFDocument::initWithURL(PDFDocument::alloc(), &url) }
}

fn text_document(path: &Path) -> Option<objc2::rc::Retained<PDFDocument>> {
    let document = kit_document(path)?;
    unsafe { document.allowsCopying() }.then_some(document)
}

// PDFKit retains page analysis for the lifetime of its document. Reopen
// between batches to bound that working set, including during long searches.
fn visit_text_pages(path: &Path, mut visit: impl FnMut(&PDFDocument, usize) -> bool) -> bool {
    let mut start = 0;
    let mut total = None;
    loop {
        let Some(done) = autoreleasepool(|_| {
            let document = text_document(path)?;
            let count = unsafe { document.pageCount() };
            if *total.get_or_insert(count) != count {
                return None;
            }
            let end = (start + 64).min(count);
            for index in start..end {
                if !autoreleasepool(|_| visit(&document, index)) {
                    return None;
                }
            }
            start = end;
            Some(end == count)
        }) else {
            return false;
        };
        if done {
            return true;
        }
    }
}

pub fn search_text(path: &Path, ocr: &Recognition) -> Vec<String> {
    let mut pages = Vec::new();
    if visit_text_pages(path, |document, index| {
        let text = unsafe { document.pageAtIndex(index).and_then(|page| page.string()) }
            .map(|s| s.to_string())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| ocr.page(path, index, || false).map(|t| t.content.clone()))
            .unwrap_or_default();
        pages.push(text);
        true
    }) {
        pages
    } else {
        Vec::new()
    }
}

fn normalized_rect(
    bounds: CGRect,
    transform: CGAffineTransform,
    width: f64,
    height: f64,
) -> Option<[f32; 4]> {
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
    (left < right && top < bottom).then_some([left, top, right, bottom])
}

fn read_text(
    page: &objc2_pdf_kit::PDFPage,
    transform: CGAffineTransform,
    width: f64,
    height: f64,
) -> Option<Text> {
    autoreleasepool(|_| {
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
                let bounds = unsafe { selection.boundsForPage(page) };
                let rect = normalized_rect(bounds, transform, width, height)?;
                Some(Glyph {
                    range: start..start + ch.len_utf8(),
                    rect,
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

    fn sample_pdf(objects: &[&str]) -> tempfile::NamedTempFile {
        let size = objects.len() + 1;
        let mut pdf = String::from("%PDF-1.4\n");
        let mut xref = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for (index, object) in objects.iter().enumerate() {
            writeln!(xref, "{:010} 00000 n ", pdf.len()).unwrap();
            writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
        }
        let startxref = pdf.len();
        write!(
            pdf,
            "{xref}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{startxref}\n%%EOF"
        )
        .unwrap();

        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(pdf.as_bytes()).unwrap();
        file
    }

    #[test]
    fn search_and_headings_cross_document_batches() {
        let kids = (3..=67)
            .map(|i| format!("{i} 0 R"))
            .collect::<Vec<_>>()
            .join(" ");
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!("<< /Type /Pages /Kids [{kids}] /Count 65 >>"),
        ];
        for i in 68..=132 {
            objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 600] /Contents {i} 0 R /Resources << /Font << /F1 133 0 R >> >> >>"));
        }
        for i in 1..=65 {
            let text = format!("BT /F1 18 Tf 20 500 Td (Chapter {i}) Tj ET");
            objects.push(format!(
                "<< /Length {} >>\nstream\n{text}\nendstream",
                text.len()
            ));
        }
        objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
        let file = sample_pdf(&objects.iter().map(String::as_str).collect::<Vec<_>>());
        let ocr = Recognition::default();
        let pages = search_text(file.path(), &ocr);
        assert_eq!(pages.len(), 65);
        assert_eq!(pages[64].trim(), "Chapter 65");
        let outline = detect(file.path(), &ocr, || false);
        assert_eq!(outline.chapters.len(), 65);
        assert_eq!(outline.chapters[64].page, 64);
        assert!(detect(file.path(), &ocr, || true).chapters.is_empty());
    }

    #[test]
    fn reads_nested_destinations_and_skips_external_links() {
        let content = "BT /F1 20 Tf 20 525 Td (Footnote) Tj ET";
        let stream = format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        );
        let file = sample_pdf(&[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 600] /Annots [9 0 R] /Contents 10 0 R /Resources << /Font << /F1 11 0 R >> >> >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 600] >>",
            "<< /Type /Outlines /First 6 0 R /Last 8 0 R /Count 3 >>",
            "<< /Title (Part One) /Parent 5 0 R /Dest [4 0 R /Fit] /First 7 0 R /Last 7 0 R /Count 1 /Next 8 0 R >>",
            "<< /Title (A section) /Parent 6 0 R /A << /S /GoTo /D [4 0 R /XYZ 0 400 null] >> >>",
            "<< /Title (Website) /Prev 6 0 R /Parent 5 0 R /A << /S /URI /URI (https://example.org) >> >>",
            "<< /Type /Annot /Subtype /Link /Rect [20 520 80 550] /Dest [4 0 R /XYZ 0 400 null] >>",
            &stream,
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        ]);
        let (details, needs_ocr) = native_details(file.path(), 0);
        assert!(!needs_ocr);
        assert_eq!(details.text.as_ref().unwrap().content.trim(), "Footnote");
        assert_eq!(details.links.len(), 1);
        assert_eq!(details.links[0].page, 1);
        assert_eq!(details.links[0].offset, 0.5);
        assert_eq!(details.links[0].rect[0], 0.05);
        let toc = outline(file.path(), 2);
        assert_eq!(toc.chapters.len(), 2);
        assert_eq!(toc.chapters[0].title.as_ref(), "Part One");
        assert_eq!(toc.chapters[1].depth, 1);
        assert_eq!(toc.current(0, 0., 800.), None);
        assert_eq!(toc.current(1, 0., 800.), Some(0));
        assert_eq!(toc.current(1, 400., 800.), Some(1));
    }

    #[test]
    fn continuous_layout_preserves_mixed_page_sizes_and_gaps() {
        let layout = Layout(vec![0., 1.5, 2.]);
        assert_eq!(layout.edge(0, 800.), 1280);
        assert_eq!(layout.edge(1, 800.), 1024);
        assert_eq!(layout.edge(0, 4000.), 3584);
        assert_eq!(layout.top(2, 400.), 848.);
        assert_eq!(layout.page_at(623., 400.), 0);
        assert_eq!(layout.page_at(624., 400.), 1);
        assert_eq!(layout.page_at(624., 800.), 0);
    }

    #[test]
    fn trims_only_clear_margins_and_keeps_blank_pages() {
        let mut pixels = RgbaImage::from_pixel(100, 100, image::Rgba([255; 4]));
        assert_eq!(Trim::detect(&pixels).removed, 0.);
        for (x, y) in [(10, 20), (79, 89)] {
            pixels.put_pixel(x, y, image::Rgba([0; 4]));
        }
        let trim = Trim::detect(&pixels);
        assert!(trim.removed > 0.25 && trim.left < 0.1 && trim.top < 0.2);
        assert!(trim.removed - trim.left < 0.2 && trim.removed - trim.top < 0.1);
    }

    #[test]
    fn paragraph_stops_at_column_break() {
        let text = Text {
            content: "ab cd".into(),
            direction: [1., 0.],
            glyphs: [(0..2, 0.1), (3..5, 0.65)]
                .into_iter()
                .map(|(range, x)| Glyph {
                    range,
                    rect: [x, 0.2, x + 0.2, 0.22],
                })
                .collect(),
        };
        assert_eq!(text.paragraph(4), Some(3..5));
    }

    #[test]
    fn paragraph_joins_wrapped_utf8_lines_only() {
        let text = Text {
            content: "é\na\nb\n\nc".into(),
            direction: [1., 0.],
            glyphs: [(0..2, 0.), (3..4, 0.12), (5..6, 0.4), (8..9, 0.52)]
                .into_iter()
                .map(|(range, t)| Glyph {
                    range,
                    rect: [0., t, 0.8, t + 0.1],
                })
                .collect(),
        };
        assert_eq!(text.paragraph(4), Some(0..4));
        assert_eq!(text.paragraph(5), Some(5..6));
        assert_eq!(text.paragraph(8), Some(8..9));
    }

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
            let file = sample_pdf(&objects);
            assert!(outline(file.path(), 1).chapters.is_empty());
            let page = render(file.path(), 0, &Recognition::default()).unwrap();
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
                assert_eq!((width, height), (1536, 768));
                assert_eq!(pixel(10, 10), BLUE_BGRA);
                assert_eq!(pixel(width - 10, height - 10), RED_BGRA);
            } else {
                assert_eq!((width, height), (768, 1536));
                assert_eq!(pixel(10, 10), RED_BGRA);
                assert_eq!(pixel(width - 10, height - 10), BLUE_BGRA);
            }
        }
    }
}
