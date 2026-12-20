use crate::{
    Book, Displayed, Reader, Source,
    document::Content,
    pdf,
    selection::{Location, Selection},
};
use gpui::{AppContext, Context, Pixels, Point, Window, point, px};
use std::sync::Arc;

enum PageWork {
    Raster(anyhow::Result<pdf::Page>),
    Text(pdf::Details),
}

impl Book {
    pub fn selection_text(&self, selection: Selection) -> String {
        let Ok(content) = &self.displayed.content else {
            return String::new();
        };
        if !self.source.is_pdf() || selection.last_block() == 0 {
            return selection.text(content);
        }
        let mut parts = Vec::new();
        for offset in 0..=selection.last_block() {
            let Some(Ok(Content::Pdf(page))) =
                self.page(self.displayed.index + offset).map(|p| &p.content)
            else {
                return String::new();
            };
            let Some(text) = &page.text else {
                return String::new();
            };
            let range = selection.range(offset, text.content.len());
            let Some(part) = text.content.get(range) else {
                return String::new();
            };
            if !part.is_empty() {
                parts.push(part);
            }
        }
        parts.join("\n")
    }

    pub fn link_at(&self, point: Point<Pixels>) -> Option<pdf::Link> {
        let index = self.pdf_hit(point)?;
        let bounds = self.geometry.pdf.get(&index)?.get()?;
        let x = f32::from(point.x - bounds.left()) / f32::from(bounds.size.width);
        let y = f32::from(point.y - bounds.top()) / f32::from(bounds.size.height);
        let Content::Pdf(page) = self.page(index)?.content.as_ref().ok()? else {
            return None;
        };
        page.links.iter().copied().find(|link| {
            let [l, t, r, b] = link.rect;
            (l..=r).contains(&x) && (t..=b).contains(&y)
        })
    }

    pub fn pdf_hit(&self, point: Point<Pixels>) -> Option<usize> {
        self.geometry
            .pdf
            .iter()
            .find(|(i, b)| {
                b.get().is_some_and(|b| {
                    let trim = self.trim_for(**i);
                    let top = b.top() + b.size.height * trim.top;
                    b.contains(&point)
                        && point.y >= top
                        && point.y <= top + b.size.height * (1. - trim.removed)
                })
            })
            .map(|(i, _)| *i)
    }

    fn pdf_mut(&mut self, index: usize) -> Option<&mut pdf::Page> {
        let displayed = if self.displayed.index == index {
            &mut self.displayed
        } else {
            self.cache.iter_mut().find(|p| p.index == index)?
        };
        match &mut displayed.content {
            Ok(Content::Pdf(p)) => Some(p),
            _ => None,
        }
    }

    fn put_raster(
        &mut self,
        index: usize,
        result: anyhow::Result<pdf::Page>,
        window: &mut Window,
        cx: &mut Context<Reader>,
    ) {
        if let Some(old) = self.pdf_mut(index) {
            match result {
                Ok(mut new) => {
                    // Preserve crop bounds across resolution changes.
                    new.trim = old.trim;
                    if old.ready {
                        new.text = old.text.clone();
                        new.links = old.links.clone();
                        new.ready = true;
                    }
                    let previous = std::mem::replace(old, new);
                    cx.drop_image(previous.picture.image, Some(window));
                }
                Err(_) => old.edge = 0,
            }
        } else if self.page(index).is_none() {
            self.cache.push(Displayed {
                index,
                content: result.map(Content::Pdf),
            });
        }
    }

    pub fn trim_for(&self, index: usize) -> pdf::Trim {
        if self.trim
            && let Some(Ok(Content::Pdf(p))) = self.page(index).map(|p| &p.content)
        {
            return p.trim;
        }
        pdf::Trim::default()
    }

    // History and notebooks always use the full page coordinate system.
    fn trimmed_y(&self, y: f32) -> f32 {
        let index = self.displayed.index;
        let trim = self.trim_for(index);
        let height = self.page_height(index);
        ((y - trim.top * height) / (1. - trim.removed)).clamp(0., height)
    }

    pub fn set_trim(&mut self, enabled: bool) {
        let offset = self.scroll.offset();
        let original = self.original_pdf_y();
        self.trim = enabled;
        self.scroll.set_offset(point(
            offset.x,
            -px(self.pdf_top() + self.trimmed_y(original)),
        ));
    }

    fn page_height(&self, index: usize) -> f32 {
        if let Source::Pdf { pages, .. } = self.source.as_ref() {
            return (pages.top(index + 1, self.pdf_width) - pages.top(index, self.pdf_width) - 24.)
                .max(0.);
        }
        0.
    }

    pub fn original_pdf_y(&self) -> f32 {
        let i = self.displayed.index;
        let trim = self.trim_for(i);
        let y = (-f32::from(self.scroll.offset().y) - self.pdf_top()).max(0.);
        if y == 0. || trim.removed == 0. {
            return y;
        }
        y * (1. - trim.removed) + trim.top * self.page_height(i)
    }

    pub fn pdf_top(&self) -> f32 {
        match self.source.as_ref() {
            Source::Pdf { pages, .. } if self.pdf_width > 0. => {
                pages.top(self.displayed.index, self.pdf_width)
            }
            _ => 0.,
        }
    }

    pub fn layout_pdf(&mut self, width: f32) {
        let width = width * f32::from(self.zoom) / 100.;
        if self.pdf_width == width {
            return;
        }
        let offset = self.scroll.offset();
        let scale = if self.pdf_width > 0. {
            width / self.pdf_width
        } else {
            1.
        };
        let initial = self.pdf_width == 0.;
        let mut local = offset.y + px(self.pdf_top());
        self.pdf_width = width;
        if initial && self.trim {
            local = -px(self.trimmed_y(-f32::from(local)));
        }
        self.scroll
            .set_offset(point(offset.x * scale, local * scale - px(self.pdf_top())));
    }

    pub fn page(&self, index: usize) -> Option<&Displayed> {
        if self.displayed.index == index {
            Some(&self.displayed)
        } else {
            self.cache.iter().find(|p| p.index == index)
        }
    }

    pub fn activate_cached(&mut self, index: usize) -> bool {
        let Some(page) = self.cache.iter_mut().find(|p| p.index == index) else {
            return false;
        };
        std::mem::swap(&mut self.displayed, page);
        true
    }
}

impl Reader {
    fn focus_pdf(&mut self, tab: usize, index: usize) {
        if self.tabs[tab].activate_cached(index) && tab == self.active_tab {
            self.clear_selection();
        }
    }

    fn detect_chapters(&mut self, tab: usize, cx: &mut Context<Self>) {
        let book = &mut self.tabs[tab];
        if let Source::Pdf {
            path, outline, ocr, ..
        } = book.source.as_ref()
            && outline.get().is_none()
            && !book.sidebar.detecting
        {
            book.sidebar.detecting = true;
            let source = Arc::downgrade(&book.source);
            let path = path.clone();
            let ocr = ocr.clone();
            let weak = source.clone();
            let load = cx.background_spawn(async move {
                pdf::detect(&path, &ocr, || weak.strong_count() == 0)
            });
            cx.spawn(async move |reader, cx| {
                let result = load.await;
                reader
                    .update(cx, |reader, cx| {
                        let Some(source) = source.upgrade() else {
                            return;
                        };
                        if let Some(book) = reader
                            .tabs
                            .iter_mut()
                            .find(|b| Arc::ptr_eq(&b.source, &source))
                            && let Source::Pdf { outline, .. } = source.as_ref()
                        {
                            let _ = outline.set(result);
                            book.sidebar.detecting = false;
                            book.contents_row = None;
                            cx.notify();
                        }
                    })
                    .ok();
            })
            .detach();
        }
    }

    pub fn prepare_pdf(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.detect_chapters(tab, cx);
        let book = &self.tabs[tab];
        let Source::Pdf { pages, .. } = book.source.as_ref() else {
            return;
        };
        let y = -f32::from(book.scroll.offset().y);
        let frame_height = f32::from(book.scroll.bounds().size.height);
        let height = if frame_height > 0. {
            frame_height
        } else {
            f32::from(window.viewport_size().height)
        };
        let first = pages.page_at(y, book.pdf_width);
        let last = pages.page_at(y + height, book.pdf_width);
        let visible = first..=last;
        let selected = tab == self.active_tab
            && self.selection.is_some_and(|s| {
                book.displayed.index <= last && book.displayed.index + s.last_block() >= first
            });
        // The last page may be shorter than the viewport.
        let current = if y > 0. && y + height >= pages.top(pages.len(), book.pdf_width) - 1. {
            pages.len() - 1
        } else {
            pages.page_at(y + 1., book.pdf_width)
        };
        if !selected && !book.loading && book.reveal.is_none() && current != book.displayed.index {
            self.focus_pdf(tab, current);
        }
        let book = &self.tabs[tab];
        let Source::Pdf { pages, .. } = book.source.as_ref() else {
            return;
        };
        let pixels = book.pdf_width * window.scale_factor();
        let forward = if y == book.last_pdf_y {
            book.pdf_forward
        } else {
            y > book.last_pdf_y
        };
        let mut wanted = visible.clone().collect::<Vec<_>>();
        if selected && let Some(s) = self.selection {
            for i in book.displayed.index..=book.displayed.index + s.last_block() {
                if !wanted.contains(&i) {
                    wanted.push(i);
                }
            }
        }
        let required = wanted.len();
        let mut budget = 64 * 1024 * 1024usize;
        let edge = |i| pages.edge(i, pixels / (1. - book.trim_for(i).removed));
        let cost = |i| (edge(i) as usize).pow(2) * 4;
        for i in visible.clone() {
            budget = budget.saturating_sub(cost(i));
        }
        let neighbors = if forward { [1, -1, 2] } else { [-1, 1, -2] };
        for direction in neighbors {
            let from = if direction > 0 { last } else { first };
            if let Some(i) = from
                .checked_add_signed(direction)
                .filter(|&i| i < pages.len())
            {
                // A smaller preview is sufficient until the page enters view.
                let bytes = cost(i).min(1280 * 1280 * 4);
                if budget >= bytes && !wanted.contains(&i) {
                    wanted.push(i);
                    budget -= bytes;
                }
            }
        }
        let work = wanted
            .iter()
            .map(|&i| {
                (
                    i,
                    if visible.contains(&i) {
                        edge(i)
                    } else {
                        edge(i).min(1280)
                    },
                )
            })
            .collect::<Vec<_>>();
        let book = &mut self.tabs[tab];
        let now = std::time::Instant::now();
        if let Some(previous) = book.pdf_frame.replace(now)
            && let Source::Pdf { pages, ocr, .. } = book.source.as_ref()
        {
            let stride = pages.top(first + 1, book.pdf_width) - pages.top(first, book.pdf_width);
            ocr.observe_scroll((y - book.last_pdf_y).abs() / stride, previous, now);
        }
        book.last_pdf_y = y;
        book.pdf_forward = forward;
        for old in book.cache.extract_if(.., |p| !wanted.contains(&p.index)) {
            old.release(window, cx);
        }
        // Dropping the task cancels queued work and discards late results.
        book.pending.retain(|&(i, size), _| {
            if size == 0 {
                wanted[..required].contains(&i)
            } else {
                work.contains(&(i, size))
            }
        });
        // Keep all three bitmap slots available even when Vision is busy.
        // Schedule visible pages before previews, then extract text and links.
        let mut rasters = book.pending.keys().filter(|(_, size)| *size != 0).count();
        for &(index, size) in &work {
            let book = &self.tabs[tab];
            if rasters >= 3 {
                break;
            }
            let page = match book.page(index) {
                Some(Displayed {
                    content: Ok(Content::Pdf(p)),
                    ..
                }) => Some(p),
                Some(_) => continue,
                None => None,
            };
            if page.is_some_and(|p| p.edge == 0 || p.edge == size)
                || book.pending.contains_key(&(index, size))
            {
                continue;
            }
            if let Some(shared) = self.tabs.iter().enumerate().find_map(|(other, b)| {
                if other == tab || b.path != book.path {
                    return None;
                }
                match &b.page(index)?.content {
                    Ok(Content::Pdf(p)) if p.edge == size => Some(p.clone()),
                    _ => None,
                }
            }) {
                self.tabs[tab].put_raster(index, Ok(shared), window, cx);
                cx.notify();
                continue;
            }
            self.request_pdf(tab, index, size, window, cx);
            rasters += 1;
        }
        let mut details = self.tabs[tab].pending.len() - rasters;
        for &index in &wanted[..required] {
            if details >= 2 {
                break;
            }
            let book = &self.tabs[tab];
            if !book.pending.contains_key(&(index, 0))
                && matches!(book.page(index).map(|p| &p.content), Some(Ok(Content::Pdf(p))) if !p.ready)
            {
                self.request_pdf(tab, index, 0, window, cx);
                details += 1;
            }
        }
    }

    fn request_pdf(
        &mut self,
        tab: usize,
        index: usize,
        size: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let book = &self.tabs[tab];
        let source = book.source.clone();
        let Source::Pdf { path, ocr, .. } = source.as_ref() else {
            return;
        };
        let ocr = ocr.clone();
        let path = path.clone();
        let executor = cx.background_executor().clone();
        let load = cx.background_spawn(async move {
            if size == 0 {
                let (mut details, needs_ocr) = pdf::native_details(&path, index);
                if needs_ocr {
                    let _priority = ocr.prioritize_visible();
                    details.text = loop {
                        match ocr.try_page(&path, index) {
                            Ok(text) => break text,
                            Err(delay) => executor.timer(delay).await,
                        }
                    };
                }
                PageWork::Text(details)
            } else {
                PageWork::Raster(pdf::raster(&path, index, size))
            }
        });
        let task = cx.spawn_in(window, async move |reader, cx| {
            let result = load.await;
            reader
                .update_in(cx, |reader, window, cx| {
                    let Some(book) = reader
                        .tabs
                        .iter_mut()
                        .find(|b| Arc::ptr_eq(&b.source, &source))
                    else {
                        return;
                    };
                    book.pending.remove(&(index, size));
                    match result {
                        PageWork::Raster(page) => book.put_raster(index, page, window, cx),
                        PageWork::Text(text) => {
                            if let Some(page) = book.pdf_mut(index) {
                                page.set_details(text);
                            }
                        }
                    }
                    cx.notify();
                })
                .ok();
        });
        self.tabs[tab].pending.insert((index, size), task);
    }

    pub fn extend_pdf(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(book) = self.book().filter(|b| b.source.is_pdf()) else {
            return false;
        };
        let Some(selection) = self.selection else {
            return false;
        };
        let anchor = book.displayed.index + selection.anchor.0;
        let index = book
            .pdf_hit(point)
            .unwrap_or(book.displayed.index + selection.end.0);
        let Some(Ok(Content::Pdf(page))) = book.page(index).map(|p| &p.content) else {
            return true;
        };
        let Some(end) = page
            .text
            .as_ref()
            .and_then(|text| book.geometry.pdf_location(index, text, point, true))
        else {
            return true;
        };
        let first = index.min(anchor);
        if first != book.displayed.index && !self.tabs[self.active_tab].activate_cached(first) {
            return true;
        }
        self.selection = Some(Selection {
            anchor: Location(anchor - first, selection.anchor.1),
            end: Location(index - first, end.1),
        });
        self.selecting = true;
        cx.notify();
        true
    }

    pub fn pdf_click(
        &mut self,
        tab: usize,
        position: Point<Pixels>,
        double: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.tabs[tab].pdf_hit(position) {
            self.focus_pdf(tab, index);
        }
        if double {
            self.clear_selection();
            let book = &self.tabs[tab];
            if let Ok(Content::Pdf(page)) = &book.displayed.content
                && let Some(text) = &page.text
                && let Some(Location(_, byte)) =
                    book.geometry
                        .pdf_location(book.displayed.index, text, position, false)
                && let Some(range) = text.paragraph(byte)
            {
                self.selection = Some(Selection {
                    anchor: Location(0, range.start),
                    end: Location(0, range.end),
                });
            }
            cx.notify();
        }
    }
}
