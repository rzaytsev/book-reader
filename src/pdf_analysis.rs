use super::{Chapter, Glyph, Outline, Text, raster, visit_text_pages};
use objc2::rc::Retained;
use objc2_foundation::{NSData, NSRange};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

unsafe extern "C" {
    fn book_recognize(pixels: *const u8, width: usize, height: usize) -> *mut NSData;
}

type Words = Vec<Vec<(String, [f32; 4])>>;
type Scan = Option<Arc<Text>>;

#[derive(Default)]
pub struct Recognition {
    cache: Mutex<VecDeque<(usize, Scan)>>,
    resume: Mutex<Option<Instant>>,
    worker: Mutex<()>,
    visible: AtomicUsize,
}

// Dropping a viewport task also releases its place ahead of background scans.
struct VisibleRequest<'a>(&'a AtomicUsize);

impl Drop for VisibleRequest<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Recognition {
    pub fn prioritize_visible(&self) -> impl Drop + '_ {
        self.visible.fetch_add(1, Ordering::Relaxed);
        VisibleRequest(&self.visible)
    }

    pub fn observe_scroll(&self, pages: f32, previous: Instant, now: Instant) {
        if pages > 4. * now.duration_since(previous).as_secs_f32() {
            *self.resume.lock().unwrap() = Some(now + Duration::from_millis(200));
        }
    }

    fn delay(&self, now: Instant) -> Duration {
        self.resume
            .lock()
            .unwrap()
            .map_or(Duration::ZERO, |deadline| {
                deadline.saturating_duration_since(now)
            })
    }

    // Only call after checking PDFKit's copy permission. Coalesce concurrent
    // requests from the visible page, chapter scan and Find.
    pub(super) fn page(
        &self,
        path: &Path,
        index: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<Arc<Text>> {
        while !cancelled() {
            if self.visible.load(Ordering::Relaxed) != 0 {
                std::thread::sleep(Duration::from_millis(40));
                continue;
            }
            match self.try_page(path, index) {
                Ok(text) => return text,
                Err(delay) => std::thread::sleep(delay),
            }
        }
        None
    }

    // Viewport tasks use an async timer on contention so a fast scroll cannot
    // fill the background pool with requests waiting for Vision.
    pub fn try_page(&self, path: &Path, index: usize) -> Result<Scan, Duration> {
        // A single Vision request per book bounds transient image and model
        // memory. Cache hits bypass the worker, even during a scroll pause.
        let cached = || {
            self.cache
                .lock()
                .ok()?
                .iter()
                .find(|(i, _)| *i == index)
                .map(|(_, text)| text.clone())
        };
        if let Some(text) = cached() {
            return Ok(text);
        }
        let delay = self.delay(Instant::now());
        if !delay.is_zero() {
            return Err(delay);
        }
        let _worker = match self.worker.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => return Err(Duration::from_millis(40)),
            Err(std::sync::TryLockError::Poisoned(_)) => return Ok(None),
        };
        if let Some(text) = cached() {
            return Ok(text);
        }
        let text = Self::recognize(path, index);
        let mut cache = self.cache.lock().unwrap();
        if cache.len() >= 16 {
            cache.pop_front();
        }
        cache.push_back((index, text.clone()));
        Ok(text)
    }

    fn recognize(path: &Path, index: usize) -> Scan {
        let picture = raster(path, index, 2048).ok()?.picture;
        let pixels = picture.image.as_bytes(0)?;
        let (w, h) = (picture.width as usize, picture.height as usize);
        if pixels.len() != w * h * 4 {
            return None;
        }
        // The synchronous bridge borrows this buffer and returns a +1 NSData.
        let data = unsafe { Retained::from_raw(book_recognize(pixels.as_ptr(), w, h)) }?;
        let lines: Words = serde_json::from_slice(&data.to_vec()).ok()?;
        words_to_text(lines).map(Arc::new)
    }
}

fn words_to_text(lines: Words) -> Option<Text> {
    let mut content = String::new();
    let mut glyphs = Vec::new();
    for line in lines {
        if !content.is_empty() {
            content.push('\n');
        }
        for (i, (word, [x, y, r, b])) in line.into_iter().enumerate() {
            if i != 0 {
                content.push(' ');
            }
            let step = (r - x) / word.chars().count().max(1) as f32;
            for (j, ch) in word.chars().enumerate() {
                let start = content.len();
                content.push(ch);
                let left = x + step * j as f32;
                glyphs.push(Glyph {
                    range: start..content.len(),
                    rect: [left, y, left + step, b],
                });
            }
        }
    }
    (!glyphs.is_empty()).then_some(Text {
        content,
        glyphs,
        direction: [1., 0.],
    })
}

struct Line {
    title: String,
    height: f32,
}

fn heading(lines: &[Line]) -> Option<String> {
    static PREFIX: OnceLock<regex::Regex> = OnceLock::new();
    let prefix = PREFIX.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?i)^(chapter|part|section|appendix|глава|часть|раздел|capítulo|chapitre|kapitel)",
            r"\s+[\p{L}\d]+\b|^(introduction|preface|conclusion|bibliography|references|введение|заключение)$"
        )).unwrap()
    });
    let mut heights = lines
        .iter()
        .map(|l| l.height)
        .filter(|h| *h > 0.)
        .collect::<Vec<_>>();
    heights.sort_by(f32::total_cmp);
    let median = *heights.get(heights.len() / 2)?;
    lines
        .iter()
        .take(6)
        .filter(|l| {
            let s = &l.title;
            (3..=105).contains(&s.chars().count())
                && s.chars().any(char::is_alphabetic)
                && !s.contains("...")
                && (prefix.is_match(s)
                    || (heights.len() >= 3
                        && l.height > median * 1.32
                        && !s.ends_with(['.', ',', ';'])))
        })
        .max_by(|a, b| a.height.total_cmp(&b.height))
        .map(|l| l.title.clone())
}

fn page_heading(
    page: &objc2_pdf_kit::PDFPage,
    path: &Path,
    index: usize,
    ocr: &Recognition,
    closed: &impl Fn() -> bool,
) -> Option<String> {
    let text = unsafe { page.string() }
        .map(|s| s.to_string())
        .unwrap_or_default();
    let mut lines = Vec::new();
    if text.trim().is_empty() {
        let text = ocr.page(path, index, closed)?;
        let mut offset = 0;
        for title in text.content.lines().take(16) {
            let slot = text.glyphs.partition_point(|g| g.range.start < offset);
            if let Some(g) = text.glyphs.get(slot) {
                lines.push(Line {
                    title: title.trim().into(),
                    height: g.rect[3] - g.rect[1],
                });
            }
            offset += title.len() + 1;
        }
    } else {
        let count = unsafe { page.numberOfCharacters() };
        let mut offset = 0;
        for line in text.split_inclusive(['\n', '\r']).take(24) {
            let title = line.trim();
            let start = offset;
            offset += line.encode_utf16().count();
            if title.is_empty() || offset > count {
                continue;
            }
            let range = NSRange::new(start, line.trim_end().encode_utf16().count());
            if let Some(sel) = unsafe { page.selectionForRange(range) } {
                let bounds = unsafe { sel.boundsForPage(page) };
                lines.push(Line {
                    title: title.into(),
                    height: bounds.size.height as f32,
                });
            }
        }
    }
    heading(&lines)
}

pub fn detect(path: &Path, ocr: &Recognition, closed: impl Fn() -> bool) -> Outline {
    let mut candidates = Vec::new();
    let mut counts = HashMap::new();
    if !visit_text_pages(path, |document, index| {
        if closed() {
            return false;
        }
        if let Some(page) = unsafe { document.pageAtIndex(index) }
            && let Some(title) = page_heading(&page, path, index, ocr, &closed)
        {
            *counts.entry(title.clone()).or_insert(0usize) += 1;
            candidates.push((index, title));
        }
        true
    }) {
        return Outline::default();
    }
    let chapters = candidates
        .into_iter()
        .filter(|(_, t)| counts[t] == 1)
        .map(|(page, title)| Chapter {
            page,
            title: title.into(),
            offset: 0.,
            depth: 0,
        })
        .collect::<Vec<_>>();
    if chapters.len() < 2 {
        return Outline::default();
    }
    Outline {
        by_position: (0..chapters.len()).collect(),
        chapters,
        generated: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelling_visible_work_releases_background_scan() {
        let ocr = Recognition::default();
        let first = ocr.prioritize_visible();
        let second = ocr.prioritize_visible();
        drop(first);
        assert_eq!(ocr.visible.load(Ordering::Relaxed), 1);
        drop(second);
        assert_eq!(ocr.visible.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn fast_scroll_delays_only_new_ocr_and_extends_pause() {
        let ocr = Recognition::default();
        let start = Instant::now();
        let step = Duration::from_millis(10);
        ocr.observe_scroll(0.015, start, start + step);
        assert!(ocr.delay(start + step).is_zero());
        ocr.observe_scroll(0.1, start + step, start + step * 2);
        ocr.observe_scroll(0.1, start + step * 2, start + step * 3);
        assert_eq!(ocr.delay(start + step * 22), step);
        assert!(ocr.delay(start + step * 23).is_zero());
        assert!(ocr.page(Path::new("unused"), 0, || true).is_none());
        assert!(ocr.cache.lock().unwrap().is_empty());
        ocr.cache.lock().unwrap().push_back((1, None));
        let _guard = ocr.worker.lock().unwrap();
        assert!(ocr.try_page(Path::new("unused"), 0).is_err());
        assert!(matches!(ocr.try_page(Path::new("unused"), 1), Ok(None)));
    }
    #[test]
    fn headings_require_evidence() {
        let lines = |name: &str, height| {
            [
                Line {
                    title: name.into(),
                    height,
                },
                Line {
                    title: "Simple body text.".into(),
                    height: 12.,
                },
                Line {
                    title: "Another sentence.".into(),
                    height: 12.,
                },
            ]
        };
        assert_eq!(
            heading(&lines("A New Beginning", 21.)).as_deref(),
            Some("A New Beginning")
        );
        assert!(heading(&lines("A sentence", 12.)).is_none());
        assert_eq!(heading(&lines("Глава 3", 12.)).as_deref(), Some("Глава 3"));
    }
    #[test]
    fn recognized_words_keep_utf8_offsets() {
        let text = words_to_text(vec![
            vec![("aé".into(), [0., 0., 1., 0.1])],
            vec![("字".into(), [0., 0.2, 0.2, 0.3])],
        ])
        .unwrap();
        assert_eq!(text.content, "aé\n字");
        assert_eq!(text.glyphs[1].range, 1..3);
        assert_eq!(text.glyphs[2].range, 4..7);
    }
}
